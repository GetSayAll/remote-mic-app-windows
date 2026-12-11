# Windows 应用内更新 CDN 测试手册（2026-11-30）

## 适用范围

- 客户端：Windows 更新器 stable/preview 通道。
- 服务端：官网私有仓库 `sayall-private-platform` 的 `sayall-download` Cloudflare Worker 与 R2 `sayall-public-releases`。
- 相关实现：本仓 `src-tauri/src/updater.rs`、`src-tauri/tauri.conf.json`；官网仓 `scripts/prepare-windows-update-feeds.mjs`、`scripts/prepare-channel-feeds.mjs`、`worker/download-proxy.js`、`scripts/publish-release-assets.mjs`、`.github/workflows/sync-windows-update-feeds.yml`。

## URL 契约

| 用途 | URL |
| --- | --- |
| stable 清单 | `https://download.sayall.app/windows/channels/stable/latest.json` |
| preview 清单 | `https://download.sayall.app/windows/channels/preview/latest.json` |
| 版本化资产 | `https://download.sayall.app/windows/releases/<tag>/SayAll-Windows-<version>-x64-setup.exe` |
| 签名 | 同目录 `.sig`（清单内嵌签名内容，不单独请求） |
| GitHub 回退（stable） | `https://github.com/GetSayAll/remote-mic-app-windows/releases/latest/download/latest.json` |
| GitHub 回退（preview） | Atom feed 选最高 SemVer 后读取固定 tag 的 `latest.json` |

stable 只选择正式 Release；preview 清单选择所有已发布版本（含正式版）中语义版本最高者，保持“开关表示包含预览版”的既有语义。

## 自动化验证（已执行）

### 官网仓

命令（在 `apps/official-sites/sayall-app`）：

```sh
node --test worker/download-proxy.test.mjs \
  scripts/publish-release-assets.test.mjs \
  scripts/prepare-channel-feeds.test.mjs \
  scripts/prepare-windows-update-feeds.test.mjs
```

结果：`passed`，92 tests / 92 passed（2026-11-30 最新；新增 Mac/Windows expected tag 隔离与 Windows-only R2 发布用例）。

覆盖：

- stable/preview 选择、草稿排除、版本不匹配拒绝、签名与 GitHub SHA-256 校验；
- 清单安装包 URL 改写为同域 CDN；
- static 清单的 `Content-Type: application/json`、`Cache-Control: no-cache`、`X-SayAll-Feed-SHA256`；
- Worker 只代理白名单 Windows 资产（`latest.json`、安装器、`.sig`、`SHA256SUMS.txt`），HEAD/Range、immutable 缓存、R2 摘要镜像与回退；
- R2 发布脚本同时上传 Mac 与 Windows 资产，拒绝私有/未知文件；
- Mac 与 Windows feed 共用 `_headers` 且互不覆盖；
- 同步工作流 main-only、staging → production、快照可复现。

### 本仓

命令：

```powershell
pnpm test
cargo fmt --all -- --check
cargo test -p sayall-windows-app updater::tests
cargo test --workspace
cargo check --workspace
cargo check -p sayall-windows-app --features runtime-simulation
```

结果：`passed`。

- `pnpm test`：53 files passed；811 passed / 10 skipped。
- `updater::tests`：11 passed / 1 ignored（`live_github_preview_channel_resolves_a_signed_manifest_endpoint` 需要在线访问 GitHub）。
- `cargo test --workspace`：核心与平台层全部通过；`sayall-windows` 709 passed / 25 ignored，应用 240 passed / 2 ignored。
- 新增断言：stable 配置端点顺序为 CDN → GitHub；preview 使用固定 CDN 端点；回退日志分类稳定。

### 真实 GitHub 清单生成

- 2026-11-30 单独运行 `node scripts/prepare-windows-update-feeds.mjs`：`passed`，从已发布的 `v1.9.9` 生成 stable/preview 两份清单，安装包 URL 为 `download.sayall.app`，签名与 `.sig` 一致。
- 同一次会话随后运行 Mac + Windows 组合构建：`failed`（本机到 `github.com` 连接超时/重置，Mac appcast 与 Windows `latest.json` 下载均失败）。这是网络环境失败，不是清单契约失败；构建按设计在写文件前停止。

## 线上验收（2026-11-30）

[Run 46409592750](https://github.com/GetSayAll/sayall-private-platform/actions/runs/46409592750) 已完成 staging → production 部署与首次 `Sync Windows update feeds`。

已 `passed`：

1. `HEAD` stable/preview 清单返回 200、`application/json`、`no-cache`。
2. stable 指向 1.9.7，preview 指向 1.9.9；两份清单 URL 均为 `download.sayall.app/windows/releases/...`。
3. 安装包 302 → `assets.sayall.app/sha256/<sha>/windows/releases/...`，目标 HEAD 200；v1.9.7 为 19,576,001 bytes，v1.9.9 为 20,225,108 bytes；Range 请求返回 206；`.sig` 返回 302 且 R2 manifest 存在对应 key。
4. 同步 R2 后跳转 `assets.sayall.app/sha256/<sha>/windows/releases/...`，R2 manifest 含 8 个 Windows key；发布脚本已按 GitHub 资产 SHA-256 校验。

仍 `deferred`：

5. Windows 真机：安装 1.9.12+ CDN 版本 → 启用预览/关闭预览分别检查 → 发现更新版本 → 下载 → minisign 验签 → NSIS passive 安装 → 自动重启；观察 `updater.check.*` 日志的 `source=preview-cdn|stable|preview-github` 与实际分支一致。
6. 断网、CDN 404、CDN 清单损坏三种失败路径分别回退/报错，不出现“静默停在旧版本”以外的错误行为；陈旧清单的发布同步风险由发布流程核对。
7. RC001/RC003 连接态执行更新：`install.before_exit disconnect=ok`，安装后重新连接正常。
8. 中国大陆不同运营商、冷缓存首下载与二次下载；记录 CDN/代理命中与耗时，不记录设备身份或语音内容。

补充缺口：

- **Bootstrap**：当前公开 1.9.7/1.9.9 不含 CDN updater，仍走 GitHub；测试 CDN 更新必须先安装 1.9.12+ 本地构建，并发布 1.9.13+。不能按“安装当前公开版本”直接测 CDN。
- **条件请求**：安装包 HEAD/302/206 已通过，304 条件请求尚未单独取证。
- **Worker 代理回退**：未镜像资产的 GitHub 代理当前返回 502（Mac preview 2.0.15 已复现）；Windows 发布必须先完成 R2 镜像，不能把代理回退当作可用兜底。

## 本地 CDN 构建验证（2026-11-30）

- 构建源：`origin/main` `1c42168`；版本 1.9.12；使用本机测试密钥签名（与生产 pubkey 不匹配，**产物不可发布**）。
- 安装包：`target/release/bundle/nsis/无线麦 SayAll_1.9.12_x64-setup.exe`，SHA-256 `f133354c6448d65e029337647005a9efaba6564c7ed075d78ff7511ebd67f8d7`。
- 嵌入校验：21 个前端资源全部嵌入；静默安装后 app exe 与构建 exe 差 3 bytes（UNK→NSS），helper / gadget / MCP 哈希一致。
- 启动日志：`updater.check.start source=command channel=preview feed=cdn` → `updater.check.ok source=preview-cdn available=false took_ms=306`。当前 stable 1.9.7 / preview 1.9.9 均低于 1.9.12，因此无更新；真正的更新下载/安装需要发布 1.9.13+。
- 界面截图确认版本 1.9.12、正常应用界面，无更新错误提示。

## 失败判定

- 清单 URL 或安装器 URL 回到未认证 GitHub API（不是固定 Release 资产）。
- stable 指向 Pre-release，preview 指向更低语义版本，或两份清单版本不一致却无发布同步记录。
- 清单签名与 `.sig` 不一致、安装器 SHA-256 与 GitHub 资产不一致。
- Worker 允许任意仓库/路径、未知资产、查询参数或写请求。
- 客户端在 CDN 请求真实失败时没有回退 GitHub，或回退后错误地显示“已经是最新版本”。
