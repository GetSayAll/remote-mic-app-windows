# 设备级语音 Alt 释放丢失导致键盘字母变 Alt 组合（A 触发截图）

- 发现日期：2026-12-14
- 状态：根因已由问题机实测确认；修复已提交；装包复测与 service.log 取证 deferred
- 影响范围：1.9.90（设备级虚拟键盘通道，「其他工具 + 单个 Alt」）
- 功能点：实体语音的设备级 Alt 按下/释放（SayAllService / PhoneHidBroker）
- 现象：客户反馈按键盘字母 A 触发截图、其他字母触发各种快捷键，质疑
  「不是说不会影响键盘吗」。视频为有线机械键盘打字；截图 A→截图 与
  Alt+A（微信默认截图）一致，其余字母为各种 Alt 组合。
- 复现条件：进行过一次设备级语音会话（日志中为 12 秒长按，右 Alt），
  释放后系统仍认为 Alt 处于按下状态。
- 正常预期：语音会话结束后 Alt 必须回到抬起状态，物理键盘所有按键保持原义。

## 证据（客户 1.9.90 build 0172e206 日志）

- 语音会话 47：`voice_begin 03:26:26` → `voice_finish 03:26:38`（11888 ms），
  `chord_press result=ok path=broker_alt usage=0x00E6`、
  `chord_release result=ok source=broker_alt reason=stream_stopped`。
- 应用侧 press/release 全部成对且 `result=ok`——但该结果只证明**中继字节
  往返成功**，不证明设备级虚拟键盘的 Alt-UP 真正到达系统。
- 之后（03:27:47–03:28:06）客户连续触发多个遥控器按键映射（含
  `map_fire button=Power chord=LeftControl+LeftAlt+Digit6`），与"键盘字母
  被 Alt 修饰"的投诉时间吻合。
- 映射引擎侧无物理键盘输入：`shortcut_capture` 心跳 `unmapped_seen=0`，
  映射仅见遥控器边沿（`map_edges detail=Power`），排除"字母被映射"。

## 根因

- 已确认（2026-12-14 问题机实测）：现象是**修饰键卡住**，不是映射引擎
  响应物理键盘。客户截图工具为**微信（默认 Alt+A）**；按一次物理 Alt
  再按 A 恢复正常 → 确认粘住的是 **Alt**，来源即设备级虚拟键盘的
  Alt 按下（语音长按）后 **UP 未到达系统**。应用侧只看到中继 echo，
  无法感知系统键态；`shortcut_capture` 心跳 `unmapped_seen=0` 也证明
  物理键盘未被映射引擎消费。
- 具体丢失点（2026-12-14 客户回传 service.log 后收窄）：broker 侧**每次都
  提交了 `right_alt=up`**（11 次 down / 13 次 up，多出的两次是锁屏/恢复的
  防御性补发），全程无异常、无提交失败。丢失发生在 **HID 提交之后**
  （设备报告未生效或与 service-inject 的并发报告交错），而不是"没发"。
  同一日志还显示 service-inject（`inject=ok mods=0x05 ...`）与语音按住
  共用同一虚拟键盘设备，存在交错窗口（待后续在服务端串行化提交）。

## 修复（本提交）

- `crates/sayall-windows/src/ble.rs`：`BrokerAltHold` 携带 usage 与代次；
  每次释放（停止/中止/断连/退出/替换）后做**解粘保险**：
  - 等待 80 ms 让设备端 UP 到达；
  - 仅当没有更新一代按下（`BROKER_ALT_EPOCH` 未变）且
    `GetAsyncKeyState` 仍显示该侧 Alt 按下时，补发一次 Alt-UP（SendInput）；
  - 正常路径零动作；补发时落 `stuck_modifier source=broker_alt
    key=right_alt action=release_insurance sent=…` 结构化日志。
- 只处理左右 Alt（usage 0x00E2/0x00E6），左右分开判断，不用通用 VK_MENU。
- 取舍：若用户恰好物理按住 Alt，补发 UP 会提前结束那次按住——概率极低
  且释放幂等，与既有 F5 解粘保险同一取舍。
- 服务端加固（同一轮）：`tools/phone-hid-broker/SubmitGate.cs` 把**所有**
  虚拟键盘报告提交串行化——语音按住/松开、动作注入（D2 × UIPI，service-inject）
  与锁屏恢复的补发不再并发交错（service.log 显示三者共用同一虚拟键盘设备）。
- 通用修饰键解粘保险（同一轮，`crates/sayall-windows/src/modifier_insurance.rs`）：
  - **点按型**：遥控器映射动作、组合动作、`service_inject` 回放的完整点按；
    注入前记录修饰键（Ctrl/Shift/Alt/Win，左右与泛型）的按下基线，注入后
    异步校验，只补发"注入前未按下、注入后仍粘住"的键；代次保证快速连按
    不误放新和弦。
  - **按住型**：语音快捷键（SendInput 按住路径）与应用切换器的 Alt 按住；
    成对"按下→释放"才校验，释放后仍按下的修饰键补发 UP。
  - 异步执行（60 ms 后判定），不增加注入延迟；基线已按下的键（用户物理
    按住、设备级会话持有）一律不动。

## 验证

- 自动化：`cargo test -p sayall-windows` 726 passed（含新增
  `release_insurance_targets_specific_alt_and_latest_epoch`）；
  `cargo check -p sayall-windows-app --features runtime-simulation` 通过；
  服务端 `dotnet run --project tools/phone-hid-broker-tests -c Release`
  全绿（新增 `Submit gate serialization tests passed`，并发提交不重叠），
  `dotnet build tools/phone-hid-broker -c Release` 0 警告 0 错误。
- 问题机定性：**passed**（2026-12-14）。客户确认截图来自微信（Alt+A），
  物理按放 Alt 后按 A 恢复正常 → 粘住的是设备级 Alt。
- 问题机装包含本修复后复测：**deferred**。预期长按语音后键盘字母保持原义；
  若再发生丢失，日志会出现 `stuck_modifier source=broker_alt ... sent=1`。
- service.log 取证：**passed**（2026-12-14 客户回传）。所有 `right_alt`
  按下都有对应的 `up submitted`，无异常；丢失点在 HID 提交之后。

## 隐私检查

- 本文不含用户名、设备地址、语音内容或凭据。
