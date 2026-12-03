# 全按键支持关闭后助手残留仍改写语音键（豆包“关着也能用”）

- 发现日期：2026-12-03
- 状态：已修复（自动化通过；RC003 + 豆包真机 `deferred`）
- 影响范围：Windows 11 x64；RC003；运行包 1.9.19（`source_revision=3914a31c`）；
  输入工具 = 豆包输入法。RC001 不走报告层合成，不受影响。
- 功能点：按键页「全按键支持」/ 连接页「支持更多输入工具」→ RC003 报告层语音键合成
- 现象：开关显示关闭，豆包仍能收到遥控器语音键；应用同时走 `SendInput`，形成双路径。
- 复现条件：
  1. 曾经开启全按键支持，助手仍在运行；
  2. 关闭开关，或应用在开关关闭状态下重启（助手在桥接断连宽限期内存活并重连）；
  3. 选择豆包输入法，按住遥控器语音键。
- 正常预期：开关关闭时报告层合成必须关闭（`S -`），豆包收不到设备层右 Alt；
  只保留 `SendInput` 回退（豆包按设计忽略模拟键），与安装文档“只有打开它才能用豆包”一致。
- 证据（本地时间 2026-12-03）：
  - 持久化设置：`rc003_capture_enabled=false`、`voice_input_tool=doubao`。
  - 08:02:30、08:03:35 两次遥控器语音：
    - 应用：`voice_attempt ... tool=doubao path=send_input synth=0x00E6 synth_confirmed=false`；
    - 助手：`[AGENT] msg=synth:frame seen mode=clear lease=1 ...` 与
      `[AGENT] msg=synth:frame replace ok to=0xe6`；
    - 应用同时记录 `chord_press result=ok`。
  - 解读：报告层仍把语音键 `0x003E` 改写为 `0x00E6`，豆包收到的是设备级右 Alt；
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
  - 真机 RC003 + 豆包：`deferred`。需安装本地测试包后在开关关闭状态确认助手退出、
    豆包不出字；再打开开关确认报告层路径恢复。步骤见
    `Testing/WindowsRC003EnhancedCapture.md` §12。
  - 发布沟通：升级后“开关关闭时豆包仍可用”的残留状态会消失；发布说明或连接页
    需要明确“豆包需要开启支持更多输入工具”，避免用户误判为回归。
- 隐私检查：未包含蓝牙地址、HID 路径、令牌、个人目录、语音内容或凭据；
  只保留本地时间、稳定事件名与计数。
