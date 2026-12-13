# 全按键支持关闭后助手残留仍改写语音键（输入法 A“关着也能用”）

- 发现日期：2026-12-03
- 状态：已修复（自动化通过；RC003 关闭/打开路径通过；输入法 A界面出字待确认；
  reap 存活助手场景 `deferred`）
- 影响范围：Windows 11 x64；RC003；运行包 1.9.19（`source_revision=3914a31c`）；
  输入工具 = 指定输入法 A。RC001 不走报告层合成，不受影响。
- 功能点：按键页「全按键支持」/ 连接页「支持更多输入工具」→ RC003 报告层语音键合成
- 现象：开关显示关闭，输入法 A仍能收到遥控器语音键；应用同时走 `SendInput`，形成双路径。
- 复现条件：
  1. 曾经开启全按键支持，助手仍在运行；
  2. 关闭开关，或应用在开关关闭状态下重启（助手在桥接断连宽限期内存活并重连）；
  3. 选择指定输入法 A，按住遥控器语音键。
- 正常预期：开关关闭时报告层合成必须关闭（`S -`），输入法 A收不到设备层右 Alt；
  只保留 `SendInput` 回退（输入法 A按设计忽略模拟键），与安装文档“只有打开它才能用输入法 A”一致。
- 证据（本地时间 2026-12-03）：
  - 持久化设置：`rc003_capture_enabled=false`、`voice_input_tool=imea`。
  - 08:02:30、08:03:35 两次遥控器语音：
    - 应用：`voice_attempt ... tool=imea path=send_input synth=0x00E6 synth_confirmed=false`；
    - 助手：`[AGENT] msg=synth:frame seen mode=clear lease=1 ...` 与
      `[AGENT] msg=synth:frame replace ok to=0xe6`；
    - 应用同时记录 `chord_press result=ok`。
  - 解读：报告层仍把语音键 `0x003E` 改写为 `0x00E6`，输入法 A收到的是设备级右 Alt；
    应用侧门禁因 `owned_usages=0` 认为合成未生效，又额外注入了一次 `SendInput`。
- 根因：
  - `apply_enhanced_capture_state(false)` 只清捕获目标，不清语音合成；
  - `set_voice_hold_hotkey` / `refresh_voice_synth_for_tool` /
    `apply_shortcut_capture_suspension` 只按快捷键/工具重算合成目标，不检查开关；
  - 助手带 `--follow-app`，应用快速重启时会在桥接断连宽限期内存活并重连；
    启动路径在开关关闭时没有停掉遗留助手。
- 修复：
  - `desired_voice_synth` 增加“开关开 + 未暂停”门控；
  - `apply_enhanced_capture_state` 关闭时先关合成、再清目标，开启时按当前
    快捷键/工具恢复；
  - `ENHANCED_CAPTURE_POLICY_LOCK` 串行化“读开关/暂停状态 → 计算 → 下发”，
    防止并发保存路径用旧读值把关闭/暂停后的 `None` 覆盖回 `Some`；同一把锁
    也覆盖 `set_button_mappings` 的捕获目标下发；
  - 启动时开关关闭写停用信号（`reap_residual_helper`），先用独立
    `trigger=startup_reap` 补发一次合成键抬起再停助手；开关为开时清残留
    停用信号，且把“文件不存在”与“删除失败”分开记录；
  - 回归测试：`enhanced_capture_enable_pushes_targets_and_disable_clears`、
    `capture_off_or_suspended_disables_report_layer_voice_synthesis`、
    `enhanced_capture_policy_writes_are_serialized`、
    `startup_capture_signal_policy_is_wired`、
    `stop_signal_write_creates_parent_and_is_idempotent`。
- 验证：
  - `cargo test -p sayall-windows --lib`：720 passed / 25 ignored（`passed`）。
  - `cargo test -p sayall-windows-app --lib`：242 passed / 2 ignored（`passed`）。
  - `cargo test -p sayall-windows-app stop_signal_write_creates_parent_and_is_idempotent`：
    passed（真实文件副作用：父目录创建、内容、重复写、清理幂等、删除失败报错）。
  - `cargo test --workspace`：passed（exit 0）。
  - `cargo check -p sayall-windows-app --features runtime-simulation`：passed（exit 0）。
  - `cargo fmt --all -- --check`：passed（exit 0）。
  - 真机 RC003 + 输入法 A（2026-12-03，本地测试包 `source_revision=a3544d43`，已安装运行）：
    - **开关关闭**：11:18:49 / 11:18:54 两次有效尝试（`fg_self=false`）均为
      `voice_attempt path=send_input synth_confirmed=false`，并有
      `voice_path fallback reason=report_layer_inactive note=tool_ignores_injected_keys`；
      `voice_verify` 在 800 ms / 2500 ms 均为 `verdict=not_reacted`。同一窗口没有
      `synth:frame replace`。11:18:35 旧助手已由安装器 `[STOP-SIGNAL]` 停止。
    - **开关打开**：11:19:09 开启后 `voice_synth_policy enabled=true suspended=false
      tool=imea target=0x00E6`；11:19:15 / 11:19:25 两次
      `voice_attempt path=report_layer synth_confirmed=true`，`voice_effect=replaced`，
      助手 `synth:frame replace ok to=0xe6`，应用 `chord_press skipped
      reason=report_layer_synth_active`；随后 11:39–11:52 的正常会话继续走
      `report_layer`。
    - **迟到判定**：上述两次 on 状态 `voice_verify` 在 2.5 s 仍报 `not_reacted`，
      但 `voice_heal` 记录 `skipped=reacted_late`；因此“输入法 A界面实际出字”仍需用户
      目视确认，不能仅凭 `voice_verify` 判定。
    - **启动清理**：11:18:40 `action=reap_residual_helper … terminal_result=passed`；
      但安装器已在 11:18:35 停掉旧助手，本次没有“存活助手被 reap 停掉”的现场，
      该子场景仍为 `deferred`。
    - **开关打开时启动**：11:37:31 `action=clear_stop_signal … terminal_result=passed
      removed=false`，助手重连后继续 `report_layer`，无回归。
  - 发布沟通：升级后“开关关闭时输入法 A仍可用”的残留状态会消失；发布说明或连接页
    需要明确“输入法 A需要开启支持更多输入工具”，避免用户误判为回归。
- 隐私检查：未包含蓝牙地址、HID 路径、令牌、个人目录、语音内容或凭据；
  只保留本地时间、稳定事件名与计数。
