# Windows 正式版灰度放量测试手册（2026-12-29）

对齐 Mac Sparkle `sparkle:phasedRolloutInterval` 语义。实现：本仓 `src-tauri/src/updater.rs`、
`scripts/generate-updater-manifest.ps1`、`.github/workflows/windows-release.yml`；官网侧校验：
`sayall-private-platform` 的 `apps/official-sites/sayall-app/scripts/prepare-windows-update-feeds.mjs`。

## 行为契约

- `latest.json` 可选字段 `phased_rollout_interval`（秒，`1..9007199254740991`）：固定 7 组，
  组 0 在 `pub_date` 即可见，之后每组晚一个间隔，约 6 倍间隔全量；缺失或 `0` = 立即全量。
- 仅正式版**后台检查**（启动静默、每 24 小时自动、设置页信息查询）受灰度约束；手动
  “检查更新”传 `userInitiated=true` 绕过；预览通道不参与（Windows 预览用户同样会自动检查）。
- 正式版手动发现更新后，在同一进程内复查同一版本，设置页信息查询及每日自动检查均应
  返回可安装，并记录 `reason=previous_manual`。换版本时重新判定灰度。确认无更新、切换
  通道或取走安装候选后再次检查，不能沿用上一次手动放行。
- 发布入口：`generate-updater-manifest.ps1` 默认 `86400`，`-PhasedRolloutInterval 0`
  省略字段；`windows-release.yml` 按「workflow_dispatch 输入 > annotated tag 注释
  `Phased-Rollout-Interval: <秒>` > 默认 `86400`」解析组间隔。
- 分组标识 `<app_config>/update-rollout.json`（随机、永不上传），与候选版本哈希取模；
  版本变化重新分组；文件损坏或不可写时重新生成，不影响更新可达性。
- 客户端对非法字段值（0 以外非正整数、超安全整数、字符串等）fail-open 立即放行；
  发布脚本与官网 feed 脚本在发布前拒绝。
- 诊断日志：`updater.check.rollout.deferred source=… version=… group=… interval_s=…
  eligible_in_s=…`、`updater.check.rollout.bypass … reason=user_initiated|preview_channel`、
  `updater.check.ok source=… available=false reason=phased_rollout`、写状态失败
  `updater.check.rollout.state_write result=failed`。

## 发布清单回归

`cargo test -p sayall-windows-app generated_manifest_preserves_rollout_for_tauri` 使用与发布相同的
PowerShell 7（`pwsh`）生成默认清单。测试使用合成安装器和签名，要求 Tauri 能读到发布时间，
且客户端从原始 JSON 读到整数 `86400`。旧夹具只比较转换后的数值，不能证明 JSON 类型正确。

## 自动化验证（已执行，2026-12-29）

- `cargo test -p sayall-windows-app updater::tests`：17 passed / 1 ignored（新增
  `phased_rollout_interval_accepts_only_positive_safe_integers`、
  `phased_rollout_group_is_stable_and_reassigns_per_version`、
  `phased_rollout_defers_until_group_window_opens`、
  `rollout_bypass_applies_to_manual_checks_and_preview_channel`、
  `rollout_client_id_persists_and_recovers_from_invalid_state`）。
- `pnpm exec vitest run src/lib/app-update.test.ts`：30 passed（新增“仅手动检查传
  `userInitiated=true` 绕过灰度，后台与信息检查不绕过”）。
- `pnpm test`：68 文件 1092 passed；`pnpm exec vue-tsc --noEmit`、`cargo fmt --all -- --check` 通过。
- `generate-updater-manifest.ps1`（PS 5.1 + BOM 副本夹具）：默认写 `86400`、显式 `43200`、
  `0` 省略字段、`abc / -1 / 1.5 / 01 / 9007199254740992 / 99999999999999999` 拒绝。
- tag 注释解析夹具（PS 5.1 + 真实临时 git 仓库，7/7）：annotated `0`、带空格 `43200`、
  无注释默认 `86400`、轻量 tag 默认 `86400`、非法注解原样交给发布脚本拒绝、dispatch
  输入覆盖注释、dispatch 留空跟随注释。
- 官网私有仓 `node --test apps/official-sites/sayall-app/scripts/prepare-windows-update-feeds.test.mjs`：
  12/12 passed（字段原样透传到 stable/preview 清单，非法值拒绝发布）。

## 本地更新测试实例 E2E（passed，2026-12-29）

测试对象：本分支（宿主 `edf5142a`）public-only release 测试实例
（`pnpm tauri build --no-bundle --ci --config src-tauri/tauri.updater-test.conf.json`；
临时 config 仅本机使用：允许 http 更新端点 + `additionalBrowserArgs=--remote-debugging-port=9222`，
version 2.0.6；复用主检出 release 热缓存，构建 2m56s；二进制含 `phased_rollout_interval` 标记）。
本地 feed：`127.0.0.1:8787` 静态 `latest.json`（version 2.0.7，`SAYALL_UPDATER_ENDPOINT` 覆盖端点），
`SAYALL_GATT_LOG` 指向独立证据文件；CDP 直连主 WebView 调 `window.__TAURI_INTERNALS__.invoke`。
测试后优雅退出测试实例，`%APPDATA%\app.getsayall.remote-mic.windows` 按备份还原
（`settings.json`/`launch-state.json` 哈希一致、删除测试新建 `update-rollout.json`），
重新启动已装 2.0.22 应用；已装目录未改动。脚本与证据：私有仓 `.build/rollout-e2e-20261229/`。

| 场景 | 操作 | 结果 |
| --- | --- | --- |
| 首次无状态文件启动 | 清单 `phased_rollout_interval=86400`、`pub_date=now` | 新建 `update-rollout.json`（随机 clientId，哈希算得 group=0），`check.ok available=true`（组 0 发布即见） |
| 受控 group 6 后台检查 | 写入 `clientId=e167febb…`，CDP `check_app_update {userInitiated:false}` | `available=false`；`rollout.deferred version=2.0.7 group=6 interval_s=86400 eligible_in_s=518399`（≈6×86400） |
| 手动检查绕过 | CDP `{userInitiated:true}` | `available=true version=2.0.7`；`rollout.bypass reason=user_initiated` |
| 预览通道绕过 | 开启预览偏好后 `{userInitiated:false}` | `available=true`；`rollout.bypass reason=preview_channel` |
| 关闭预览恢复约束 | 关闭预览偏好后 `{userInitiated:false}` | 重新 deferred（`eligible_in_s=518374`） |
| `pub_date` 已过 2 天 | 清单 `now-172800` | deferred，`eligible_in_s=345600`（=4×86400，已扣已过时间） |
| 已达本组放量时间 | 清单 `now-518520`（过 6 天+120s） | `available=true`，无 bypass/deferred 日志 |
| 字段缺失 / 字面 `0` | 清单省略字段 / `phased_rollout_interval: 0` | 均 `available=true`、无灰度日志（fail-open） |
| 重启持久化 | 优雅退出后重新启动（同状态文件、新清单 `pub_date=now`） | 新 pid 启动自动检查 `rollout.deferred group=6 eligible_in_s=518392`，状态文件未重写 |

已覆盖路径：真实前端启动自动检查（`checkAppUpdate(false)` → IPC 参数契约）、真实 Rust 更新器
请求本地清单、日志落盘、状态文件创建与持久化。边界：public-only 测试实例（非五组件安装包）、
本地端点（非真实 CDN/GitHub）、未真实点击设置页手动按钮（前端 purpose→`userInitiated` 由 vitest
覆盖；本 E2E 直接以 CDP invoke 同一 command）。

## 真机验收（deferred）

1. 五组件注入安装包（本分支合入并出包后）安装后复跑本手册场景 1–5，并真实点击设置页
   “检查更新”按钮验证手动绕过。
2. 真实正式版发布后核对：新 Release `latest.json` 含 `phased_rollout_interval: 86400`
   （`workflow_dispatch` 传 `0` 或 tag 注释 `Phased-Rollout-Interval: 0` 时不含）、
   官网 stable/preview feed 原样保留该字段，并观察真实 7 天逐组放量。
3. 真机状态文件损坏自愈（损坏/删除 `update-rollout.json` 后后台检查自动重建）与
   `settings.json` 不受影响。
