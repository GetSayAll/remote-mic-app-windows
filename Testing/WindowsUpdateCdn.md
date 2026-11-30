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

结果：`passed`，90 tests / 90 passed。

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

## 部署后在线验收（deferred）

以下项目在 Worker 部署和首次 `Sync Windows update feeds` 之前不能声明通过：

1. `HEAD https://download.sayall.app/windows/channels/stable/latest.json` 返回 200、`application/json`、`no-cache`；preview 同。staging 只核对清单字节与 URL 契约；安装包 HEAD 只在 production 执行，避免首次部署时 production Worker 路由尚未上线造成假失败。
2. stable 清单只指向 GitHub 最新正式 Release 对应 tag；preview 清单指向最高语义版本；两份清单 URL 均为 `download.sayall.app/windows/releases/...`。
3. 安装器、`.sig`、`latest.json` 的 CDN 下载与 GitHub 固定 Tag 字节一致；HEAD、Range 206、条件请求正常。
4. 未同步 R2 时 Worker 代理 GitHub 仍可用；同步 R2 后跳转 `assets.sayall.app/sha256/<sha>/windows/releases/...`，字节与摘要一致。
5. Windows 真机：安装当前公开版本 → 启用预览/关闭预览分别检查 → 发现新版本 → 下载 → minisign 验签 → NSIS passive 安装 → 自动重启；观察 `updater.check.*` 日志的 `source=preview-cdn|stable|preview-github` 与实际分支一致。
6. 断网、CDN 404、CDN 清单损坏三种失败路径分别回退/报错，不出现“静默停在旧版本”以外的错误行为；陈旧清单的发布同步风险由发布流程核对。
7. RC001/RC003 连接态执行更新：`install.before_exit disconnect=ok`，安装后重新连接正常。
8. 中国大陆不同运营商、冷缓存首下载与二次下载；记录 CDN/代理命中与耗时，不记录设备身份或语音内容。

## 失败判定

- 清单 URL 或安装器 URL 回到未认证 GitHub API（不是固定 Release 资产）。
- stable 指向 Pre-release，preview 指向更低语义版本，或两份清单版本不一致却无发布同步记录。
- 清单签名与 `.sig` 不一致、安装器 SHA-256 与 GitHub 资产不一致。
- Worker 允许任意仓库/路径、未知资产、查询参数或写请求。
- 客户端在 CDN 请求真实失败时没有回退 GitHub，或回退后错误地显示“已经是最新版本”。
