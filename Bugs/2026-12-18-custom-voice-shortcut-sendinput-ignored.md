# 自定义语音组合键在某输入法下不弹语音条

- 发现日期：2026-12-18
- 状态：等待真机验证
- 影响范围：2.0.0 本地注入包（build 71a08ff9）；Windows 11 26300；某输入法 1.1.3.7；实体遥控器
- 功能点：连接页「其他工具」自定义按住说话快捷键注入
- 现象：把某输入法长按语音快捷键改为「左 Alt + 左 Shift + L」并在无线麦保存后，按遥控器语音键音频会话正常，但该输入法不拉起语音条。
- 复现条件：
  1. 某输入法长按模式设为「左 Alt + 左 Shift + L」；
  2. 无线麦「其他工具」自定义组合键录入并保存为同一组合；
  3. 前台停在可输入文本处，按遥控器语音键并说话。
- 正常预期：按住期间该输入法显示语音条并收音，松开后上屏。
- 证据：
  - 私有注入包诊断日志 2026-12-18T15:59:15Z/15:59:19Z/16:00:44Z（session 105/106/107）：`voice_attempt ... tool=other path=send_input`，随后 `chord_press result=ok ... gap_ms=80`、`chord_release result=ok`，音频时长正常；同一进程此前默认右 Alt 会话（session 104）走 `path=broker_alt`。
  - 启动日志 `service_inject result=attached`，服务虚拟键盘通道存在。
  - 独立输入框探针（2026-12-19）：该输入法为当前输入法；单键 `L` 经 SendInput 可进入其拼音候选，证明合成事件能到达输入法；但「左 Alt + 左 Shift + L」用扫描码（间隔 80ms/0ms）、虚拟键（间隔 80ms）、`keybd_event`（间隔 20ms）及正反修饰键序注入，按住期间截图均不出现语音条。
  - HIDMaestro 虚拟键盘探针（2026-12-19）：同一组合经 `SubmitKeyboard(LeftAlt|LeftShift, [L])`（与 SayAllService 虚拟键盘提交路径一致）按住期间，该输入法底部出现黑色语音波形条，任务栏麦克风占用图标亮起；证明设备级 HID 路径可触发其语音。
- 根因：该输入法不响应带注入标记的 SendInput 合成事件来触发语音快捷键（正常字符仍可进入输入法），设备级虚拟 HID 可正常触发；应用此前只对「其他工具 + 单 Alt」（broker_alt）或管理员前台（service_hold）使用设备级虚拟 HID，自定义多键组合走 SendInput，因此被忽略。输入法内部检测实现未读取（遵守第三方边界）。
- 修复：`crates/sayall-windows/src/ble.rs` 的 `voice_hold_via_service` 增加工具与服务可用性参数：其他工具的自定义组合键在 `service_inject::available()` 为真时优先由 SYSTEM 服务虚拟 HID 按住，失败仍回退 SendInput；`phone_voice.rs` 同步传参。新增单元测试 `other_custom_chord_prefers_service_hold_for_medium_target`，并更新既有升级判据测试。
- 验证：
  - `cargo fmt --all -- --check`：passed
  - `cargo test -p sayall-windows` / `cargo test --workspace` / `cargo check --workspace` / `cargo check -p sayall-windows-app --features runtime-simulation`：passed
  - HIDMaestro 虚拟键盘组合键触发输入法语音条探针：passed（按住期间语音波形条 + 麦克风占用图标）
  - 2.0.0 本地注入包 build `7af0a027` 已构建并安装，启动日志确认 `ver=2.0.0 build=7af0a027306c` 且 `service_inject result=attached`
  - 真实遥控器 + 该输入法在新包上的语音条拉起：deferred（待按遥控器语音键复测）
- 隐私检查：未记录个人路径、蓝牙地址、HID 路径、语音内容或凭据；仅使用会话号与相对时间。
