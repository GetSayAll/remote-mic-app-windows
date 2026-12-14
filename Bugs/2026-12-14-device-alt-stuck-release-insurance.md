# 设备级语音 Alt 释放丢失导致键盘字母变 Alt 组合（A 触发截图）

- 发现日期：2026-12-14
- 状态：根因已确认（HID 提交后丢失）；修复已合入 main 并随 1.9.91 交付；
  客户 1.9.91 日志显示保险运行、无卡键证据（第二现场见下）；前台解锁
  Alt 的补充保险待随下一版交付；装包复测 deferred
- 影响范围：1.9.90 及更早（设备级虚拟键盘通道与前台解锁路径）；
  1.9.91 起有解粘保险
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

- 自动化：`cargo test -p sayall-windows` 730 passed（含设备级 Alt
  与 `modifier_insurance` 的点按/按住解粘用例）；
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

## 第二现场（2026-12-14「B 键、F 键失灵」）与前台解锁保险

- 客户换装 1.9.91 后回报「键盘失灵又出现，可能是 B/F 键，记不清」。
  日志（sayall-diagnostic(15)：1.9.90 段 03:34–04:33Z，1.9.91 段
  04:33–08:08Z，build c115fe7e）判读：
  - 1.9.91 段：19/19 次设备级 Alt 按下/释放全部配对、`stuck_modifier`=0
    （保险运行且从未发现残留）；快捷键录制仅活跃 3 秒（51 个边沿为录入
    所需）且正常停止；`unmapped_seen=0`；前台解锁读回
    `physical_alt_held=false`。**修复后的区间无任何卡键/吞键证据。**
  - 1.9.90 段：三次前台解锁读回 `physical_alt_held=true`
    （03:27:55 / 03:49:55 / 04:19:54）——系统真实键态显示 Alt 按下，
    分别紧邻 Ctrl+Alt+6 注入或极短语音会话（04:19:39 那次点按仅 124 ms，
    属于无 SubmitGate 版本的并发提交风险面）。04:19:54 距客户换装
    1.9.91 仅 13 分钟；B/F「没反应」与粘 Alt 后的 Alt+B/Alt+F 表现一致。
    判断失灵发生在 1.9.90（修复前），已有修复覆盖。
  - 日志在 08:08:58 截断，之后若再出现需客户当场复现并重新取证：deferred。
- 新增保险（同类缺口，`app_launcher::win_impl::with_alt_foreground_unlock`）：
  打开/激活已装应用时的前台解锁 Alt 对此前只有 SendInput 成败判断，没有
  系统键态校验；现与映射和弦共用 `modifier_insurance` 代次保险——注入前
  采集按下基线，释放后 60 ms 异步校验，仍粘住则补发 UP 并记
  `stuck_modifier source=foreground_unlock key=0x12 action=release_insurance sent=…`。
  物理 Alt 已按住时严格跳过（不放掉用户自己的按住）。
- 应用切换器的 Alt 按住/释放已由按住型保险覆盖（`SendInputRuntime::press/
  release` 走 `begin_hold`/`end_hold` + `insure_hold_released_async`）；
  会话级的 5/10 ms 读回重试保留为第二道，未再加重复层级。

## 卡键观测日志（2026-12-14，替代反复打扰客户）

客户对失灵经过的描述不可靠（时间改口到 1.9.91、键位记不清），后续不再
依赖客户口述与现场实验，由产品自己记录证据：

- 新增 `modifier_watch`（`crates/sayall-windows/src/modifier_watch.rs`）：
  每 2 秒采样左右 Alt/Ctrl/Win 的系统键态，**只观测、不改键态**；
  - `held_long`：连续按住 ≥25 s（设备级语音会话持有右 Alt 期间豁免）——
    正常按键不会按住修饰键半分钟；恢复时落 `cleared` 带总时长；
  - `phantom`：系统认为按下、但本进程从未见过该键的真实按下沿（别的程序
    注入后 UP 丢失 / 上游钩子吞掉边沿）持续 ≥3 s；
  - 每行带 `tracked` 掩码、`broker_hold`、`keys_total`，一次拉日志即可区分
    「我们注入的键没放掉」「语音会话仍持有」「键盘事件根本没到钩子」。
- 自动释放暂不做：先靠观测日志拿到现场证据，避免误放用户自己按住的键
  （如长按 Alt 的菜单/拖拽操作）。

## 隐私检查

- 本文不含用户名、设备地址、语音内容或凭据。
