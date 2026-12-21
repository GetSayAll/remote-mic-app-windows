# 自定义 Ctrl+Shift 语音键触发输入法切换与自动恢复过早导致上屏失败

- 发现日期：2026-12-21
- 状态：已修复（自动化 passed；真实遥控器与真实输入法现场复验 deferred）
- 影响范围：2.0.0 本地测试包 `0e4eb5c3`、Windows 11 26200、RC003、其他工具自定义语音快捷键（如 `左 Shift + 左 Ctrl + K`）+ 自动切换输入法开启恢复原输入法
- 功能点：语音快捷键注入、自动切换输入法恢复
- 现象：按住自定义语音键说话结束松手时，当前输入法被系统切回另一个输入法；部分会话中文字没有直接上屏，而是进入剪贴板并提示「已复制 · 粘贴即可使用」，偶发文字不完整或重复。
- 复现条件：
  1. 系统安装两个输入法，自动切换输入法的目标设为语音工具使用的那个，并开启「语音输入结束后恢复原输入法」；
  2. 在「其他工具」中把按住说话快捷键设为同时含 `Ctrl + Shift`（或 `Alt + Shift`）的组合；
  3. 在另一个输入法为当前输入法时按住语音键说话并松开，或手动切到目标输入法后再说一次。
- 正常预期：按住/松开语音快捷键只触发语音工具，不改变当前输入法；语音识别结果提交完成后按设置恢复原输入法；连续语音会话都能直接上屏。
- 证据：
  - 应用日志（2026-12-21 03:37）：自动切换先 `begin outcome=switched` 切到目标输入法，会话结束约 1.5 秒后 `restore outcome=restored` 切回原输入法；随后目标输入法在约 3.1 秒后才开始流式写文字，只写入 1 个字符后焦点变为 Pane，页面出现「已复制 · 粘贴即可使用」提示。下一次 `begin outcome=already_active`（未武装恢复）的会话在松键约 3.7 秒后正常连续上屏 14 个字符。
  - 应用日志（2026-12-21 03:41–03:45）：自定义组合键为 `LeftShift+LeftControl+K` 的多轮会话中，`begin outcome=switched` 后约 1.5 秒的恢复检查均报 `skipped reason=user_changed`；此时用户未手动切换，当前输入法已被系统切走。
  - 本机探针（2026-12-21，中等完整性输入框 + 虚拟键盘/TSH 读回）：目标输入法激活时，`Ctrl+Shift+K` 无论单次清空、先松主键再松修饰键、或长按 0.5–2 秒，松开后都会切到另一个输入法；同结构但非输入法快捷键的 `Ctrl+Shift+L` 不切换；在主键松开前或松开后插入一次中性键（`F8`/`F9`/`F12`）则可保持目标输入法不变。说明 `K` 被当前输入法自身快捷键消费，Windows 只看到 `Ctrl+Shift` 松键而触发切换。
- 根因：
  1. 自定义语音键同时包含 Shift 与 Ctrl/Alt，其中主键被当前输入法快捷键消费时（如 `Ctrl+Shift+K`），系统只看到修饰键松键，触发输入法切换；语音工具提交文字前当前输入法已被切走。
  2. 自动切换恢复使用固定 1500ms 提交窗口，而云识别/流式输入法常在松键后数秒才提交文字，提前恢复会切走目标输入法导致提交失败并回退剪贴板。
- 修复：
  - `crates/sayall-windows/src/send_input.rs`、`send_input_windows.rs`：SendInput 按住释放与映射点按路径识别 Shift+Ctrl/Alt 组合，先释放普通键，保留修饰键插入一次 `VK_NONAME` 中性键点击，再释放修饰键；新增规划函数与单测。
  - SERVICE 虚拟键盘按住/点按：`tools/phone-hid-broker/ActionInjection.cs` 对含 `Shift + Ctrl/Alt` 的组合，先提交一次仅保留修饰键的报告，再以按住的修饰键点一次 F8 中性键（`usage 0x41`，间隔 80ms），最后清空报告释放修饰键；点按与按住共用同一释放守卫，异常/锁屏释放路径保持直接清空。不再做释放后 TSF 回切，也不在客户端清空前预注入中性键。
  - `crates/sayall-windows/src/ime_switch.rs`：恢复原输入法不再依赖固定 1.5 秒窗口；通过 UIA `TextChanged` 事件观察前台焦点控件（只订阅事件、不读取文字内容），最后一次文字变化稳定 900ms 后恢复；无提交活动 12 秒、总等待 30 秒为上限；UIA 观察器不可用时退回 1.5 秒兜底窗口；新会话/设置变更/立即中止会取消旧观察。测试框场景（无线麦自身 WebView2 前台）同样观察焦点输入框，避免测试框内慢速云识别被 1.5 秒兜底提前切走。
- 验证：
  - 本机中等完整性探针（passed）：从目标输入法激活开始，`Ctrl+Shift+K` 无中性键时切换到另一输入法；`Ctrl+Shift+L` 不切换；松开主键前/后插入 F8/F9/F12 中性键后保持目标输入法。
  - 已安装 2.0.0 构建 `18196554` + 运行中的 SayAllService（passed）：以高完整性窗口为前台，通过组合动作测试发送 `Ctrl+Shift+K`，日志确认 `map_macro_step_detail action=send_shortcut delivery=via_service ... integrity=high`、服务 `inject=ok mods=0x03 count=1 hold_ms=40`，连续两次执行前后 TSF 读回的当前输入法均为目标输入法（未再切换）；修复前同一路径会切到另一输入法。
  - `cargo test -p sayall-windows --lib language_switch_guard`、`guarded_key_up`、`guarded_tap`、`commit_wait_decision`：passed。
  - `dotnet run --project tools/phone-hid-broker-tests/ProtocolTests.csproj -c Release`（含 Ctrl+Shift 点按/按住主键先释放 + F8 中性键守卫）：passed。
  - RC001/RC003 真机、真实第三方云输入法慢速提交、连续会话与跨应用恢复：deferred（需重新出包后现场验收）。
- 隐私检查：未记录输入法私有配置、输入法显示名、用户文字、设备地址或个人路径；文档与测试代码使用中性名称。
