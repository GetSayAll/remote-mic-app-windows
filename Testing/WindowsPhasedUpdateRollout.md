# Windows 正式版灰度放量测试手册（2026-12-29）

对齐 Mac Sparkle `sparkle:phasedRolloutInterval` 语义。实现：本仓 `src-tauri/src/updater.rs`、
`scripts/generate-updater-manifest.ps1`、`.github/workflows/windows-release.yml`；官网侧校验：
`sayall-private-platform` 的 `apps/official-sites/sayall-app/scripts/prepare-windows-update-feeds.mjs`。

## 行为契约

- `latest.json` 可选字段 `phased_rollout_interval`（秒，`1..9007199254740991`）：固定 7 组，
  组 0 在 `pub_date` 即可见，之后每组晚一个间隔，约 6 倍间隔全量；缺失或 `0` = 立即全量。
- 仅正式版**后台检查**（启动静默、每 24 小时自动、设置页信息查询）受灰度约束；手动
  “检查更新”传 `userInitiated=true` 绕过；预览通道不参与（Windows 预览用户同样会自动检查）。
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

## 自动化验证（已执行，2026-12-29）

- `cargo test -p sayall-windows-app updater::tests`：17 passed / 1 ignored（新增
  `phased_rollout_interval_accepts_only_positive_safe_integers`、
  `phased_rollout_group_is_stable_and_reassigns_per_version`、
  `phased_rollout_defers_until_group_window_opens`、
  `rollout_bypass_applies_only_to_manual_checks_and_preview_channel`、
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

## 真机验收（deferred）

需在安装版配合本地/测试 feed 或测试 Release（manifest 含 `phased_rollout_interval`）执行；
单元测试或构建不能代替：

1. 本地 feed（`SAYALL_UPDATER_ENDPOINT` 指向 dev 构建可用的 http 清单，
   `phased_rollout_interval: 86400`、`pub_date` 为当前时间）：启动静默检查后，未到本组
   时间的机器显示“已是最新”，日志出现 `updater.check.rollout.deferred`（含 group 与
   eligible_in_s）；把 `pub_date` 调旧或调小 interval 后同机发现更新。
2. 同机点击“检查更新”（手动）：立即发现更新，日志
   `updater.check.rollout.bypass … reason=user_initiated`；重开应用后自动检查重新受约束。
3. 打开预览开关：预览清单带该字段也立即看到，日志 `reason=preview_channel`。
4. 清单去掉字段或写 `0`（重新生成）：所有组立即发现更新。
5. `<app_config>/update-rollout.json` 损坏后自动重建；`settings.json` 不受影响。
6. 真实正式版发布后核对：新 Release `latest.json` 含 `phased_rollout_interval: 86400`
   （`workflow_dispatch` 传 `0` 时不含）、官网 stable/preview feed 原样保留该字段。
