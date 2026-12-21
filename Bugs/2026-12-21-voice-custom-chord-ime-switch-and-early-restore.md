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
  - 本机探针（2026-12-21）：先切换到目标输入法，再注入 `Ctrl+Shift+K`；按住期间输入法保持目标，松开后约 300ms 内系统切到另一个输入法。单独注入 `Ctrl+Shift` 同样触发切换；把 `Ctrl+Shift` 的松开顺序改成其他顺序或在主键松开后、修饰键松开前注入一次中性键（`VK_NONAME` / `F24` / `Pause`）后，输入法保持目标输入法不变。
- 根因：
  1. 自定义语音键同时包含 Shift 与 Ctrl/Alt，松键序列被 Windows 当作输入法切换热键（`Ctrl+Shift` / `Alt+Shift`）处理，在语音工具提交文字前就把当前输入法切走。
  2. 自动切换恢复使用固定 1500ms 提交窗口，而云识别/流式输入法常在松键后数秒才提交文字，提前恢复会切走目标输入法导致提交失败并回退剪贴板。
- 修复：
  - `crates/sayall-windows/src/send_input.rs`、`send_input_windows.rs`：按住释放与映射点按路径都识别 Shift+Ctrl/Alt 组合，先释放普通键，保留修饰键插入一次 `VK_NONAME` 中性键点击，再释放修饰键；新增规划函数与单测。
  - `tools/phone-hid-broker/ActionInjection.cs`：虚拟 HID 按住/点按释放在 Shift+Ctrl/Alt 组合下先释放普通键，保留修饰键点按一次普通功能键 `F12`（usage `0x45`；`Pause` 0x48 在实机 SERVICE 路径未能打断系统切换）中性键再清空报告；补 C# 协议测试。
  - `crates/sayall-windows/src/ime_switch.rs`、`ble.rs`：按住和弦（SERVICE 虚拟 HID / SendInput）释放完成后复查当前输入法；若 Windows 仍把它切回上一个输入法，先切回目标输入法保证提交窗口，再按原逻辑恢复。
  - `crates/sayall-windows/src/ime_switch.rs`：恢复原输入法不再依赖固定 1.5 秒窗口；通过 UIA `TextChanged` 事件观察前台焦点控件（只订阅事件、不读取文字内容），最后一次文字变化稳定 900ms 后恢复；无提交活动 12 秒、总等待 30 秒为上限；UIA 观察器不可用时退回 1.5 秒兜底窗口；新会话/设置变更/立即中止会取消旧观察。测试框场景（无线麦自身 WebView2 前台）同样观察焦点输入框，避免测试框内慢速云识别被 1.5 秒兜底提前切走。
- 验证：
  - 探针实验（本机，passed）：`Ctrl+Shift` 松键触发输入法切换；`VK_NONAME` / `F24` / `Pause` 中性键可阻止切换。
  - `cargo test -p sayall-windows --lib language_switch_guard`、`guarded_key_up`、`commit_wait_decision`：passed。
  - `dotnet run --project tools/phone-hid-broker-tests/ProtocolTests.csproj -c Release`（含 Ctrl+Shift 点按/按住中性键守卫）：passed。
  - RC001/RC003 真机、真实第三方云输入法慢速提交、连续会话与跨应用恢复：deferred（需重新出包后现场验收）。
- 隐私检查：未记录输入法私有配置、输入法显示名、用户文字、设备地址或个人路径；文档与测试代码使用中性名称。
