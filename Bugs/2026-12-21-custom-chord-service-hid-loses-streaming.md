# 其他工具自定义组合键走服务虚拟键盘时失去实时转写

- 发现日期：2026-12-21
- 状态：已修复（本地对照验证 passed；真实遥控器/RC001/RC003 复测 deferred）
- 影响范围：2.0.0 本地注入包 `145ccc0c` 及之后的 PR #602 分支；Windows 11 26300；RC003；其他工具 + 自定义组合键
- 功能点：其他工具自定义「按住说话」组合键的注入路径
- 现象：同一套语音链路下，`Ctrl+Win` 实时出字；`Ctrl+Shift+K` 按住期间不出字，松开后才把识别结果贴出来。
- 复现条件：
  1. 输入法支持按住说话实时转写，已通过 SayAll 自动切换为当前输入法；
  2. 语音输入工具选「其他工具」，自定义快捷键为 `Ctrl+Shift+K`；
  3. 前台停在可输入文本处，按遥控器语音键并说话。
- 正常预期：按住期间识别文本逐步进入输入框，与 `Ctrl+Win` 一致。
- 证据：
  - 分支日志 session 44–48（`145ccc0c`）：`voice_attempt ... path=service_hold`、`chord_press ... keys=LeftControl+LeftShift+K`，松开后才出现 `voice_clipboard_fallback outcome=pasted target=external delivery=service`，期间无直接插入。
  - 对照组：同机同类输入法 active 时，用 SendInput 注入 `Ctrl+Shift+K`，在 Chrome、Vue v-model 输入与 SayAll WebView2 输入框中均观察到 `你 → 你好 → 你好， → 你好，世 → 你好，世界` 的逐段实时更新；松开使用 F24 守卫后剪贴板不变。
  - 探测：该输入法响应 SendInput 后会立即打开录音会话（状态由 inactive 变 active，实测 K 按下后约 2ms）；不响应注入事件的输入法不会打开录音会话。
  - 主分支临时构建（未含本 PR 的服务强制路由）session 52–57 走 `path=send_input`，前台 Qoder 直接插入，无剪贴板兜底。
- 根因：PR #602 为兼容忽略注入事件的输入法，把「其他工具 + 自定义组合键」在服务可用时一律改成服务虚拟键盘按住；支持 SendInput 的实时转写输入法经该路径不进入实时上屏流程，只在结束后写剪贴板，导致必须等我们的兜底粘贴。
- 修复：
  - `crates/sayall-windows/src/ime_capture_probe.rs`：通过公开 WASAPI 会话枚举，对比按下前后的外部活跃录音会话，判断输入法是否真正响应。
  - `crates/sayall-windows/src/ble.rs`、`phone_voice.rs`：其他工具自定义组合键在普通前台先走 SendInput（保留实时转写），150ms 内无新录音会话时才释放 SendInput、回退服务虚拟键盘；管理员/未知完整性目标仍直接走服务。
  - 日志新增 `voice_ime_probe session=... outcome=accepted|unresponsive|... elapsed_ms=...`；回退成功时 `chord_press ... path=service_hold note=ime_probe_fallback`。
- 验证：
  - 单元测试：`cargo test -p sayall-windows --lib physical_voice_path_tests`（6 passed）、`ime_capture_probe`（1 passed）。
  - 生产探测模块对照：输入法 active 时 `wait_for_new_active_capture` 在 4ms 返回 `Some(true)`；无响应路径超时返回 `Some(false)`。
  - 真实遥控器 + RC001/RC003 上分别复测 `Ctrl+Shift+K` 与忽略注入输入法回退：deferred（需重新出包后真机确认）。
- 隐私检查：仅使用会话号、相对时间、状态与布尔结果；未包含个人路径、设备身份、语音内容或凭据。
- 2026-12-25 追加：150ms 预算按暖态实测设定，闲置数秒后的冷态会误判为不响应并把一次长按拆成两次按下/释放（issue #634）；预算已改为 1200ms 并按组合键记忆“忽略 SendInput”结论，详见 `Bugs/2026-12-25-voice-ime-probe-cold-start-split.md`。
