# RC003 普通键全死：D2 安全门把「枚举到键盘」误判为「原生在交付」

- 发现日期：2026-12-11
- 状态：已修复（自动化 passed；真机复测 deferred）
- 影响范围：1.9.89（`d6dcfb6c`）起的 D2 生产路径；RC003（2 Pro）实测，RC001 同架构未验；
  Windows 11
- 功能点：普通键（D2：键盘子设备改绑 + BthPort ETW + SayAllService）

## 现象

用户反馈遥控器普通按键全部无响应；关闭电脑蓝牙再打开后短暂恢复，按几次后再次全部失效。
用户诊断日志与录屏（15:43 本地，应用显示已连接）一致：方向/OK/主页/菜单/TV 不响应，
返回/音量/电源正常。

## 证据

- 用户诊断日志（1.9.89，12-11 06:36:53–06:37:48Z，导出时间 06:37:57Z 记录到
  `about feature=open_log_directory`）：
  - 8 个原生效果键的 ETW 边沿**全部**被安全门跳过：
    `etw_ordinary skip ... reason=gate raw_phase=Ready matched_device_count=1`；
  - 同一时段引擎侧无任何 `map_edges`（raw 路径不交付这 8 键），raw 监听器全程
    零 `report_flow`（整个日志从未收到遥控器键盘报文）；
  - 非门控键不受影响：`Back/VolumeUp/VolumeDown/Power` 继续经 ETW
    `map_fire`/`map_native_replay` 正常工作；
  - `raw_input scan` 在 06:31–06:37 之间每 10–30s 在
    `remote_paths=0（unbound）` 与 `remote_paths=1（matched=1, 键盘仍被枚举）`
    之间翻转；安全门只在后者窗口关闭，正好对上「按几次又全不能按」。
  - 安全门放行的短窗口（unbound）里方向键立即恢复：06:31:55–59
    `map_fire Up/Down/Right` + `map_native_replay`。
- 本机对照（健康 D2，1.9.90，同型号 RC003）：
  - 改绑生效期间 raw 扫描 `matched_device_count=0`，全过程零键盘报文；
  - 原生窗口（锁屏恢复）才出现 `raw_input report_flow`（键盘报文到达）；
  - 说明「遥控器键盘报文是否到达」能可靠区分原生交付 / D2 改绑两态，
    而「设备是否被枚举」不能（过渡态枚举在、交付已死）。

## 根因

旧安全门 `ordinary_dispatch_allowed` 用 Raw Input 枚举结果推断原生交付：
`phase == Awaiting && matched_device_count == 0` 才允许 ETW 派发。该前提在
D2 改绑/重连过渡后不成立——设备节点仍被枚举（Ready/matched=1），但原生
键盘交付已经停止；ETW 边沿因此全被跳过，8 个原生效果键全死，而返回/音量
（不经安全门）正常。设备枚举是缓存状态，不是交付证据。

## 修复

`crates/sayall-windows/src/rc003_etw_pipeline.rs`：

- 安全门改为「遥控器键盘报文活性」：`RawInputSnapshot.last_keyboard_report_at`
  （`raw_input_windows.rs` 在收到遥控器键盘报文时更新；路径失配但确属遥控器的
  键盘报文同样更新）。ETW 边沿处理时回看 1000ms 窗口——同一次按压若走了原生
  路径，其 raw 键盘报文必然先到（Raw Input 即刻投递，ETW 经 SYSTEM 服务批量
  刷写 ~100ms）。窗口内 → 本次按压已原生交付，ETW 跳过；窗口外 → ETW 派发。
- DOWN/UP 配对：DOWN 被活性门跳过时其 UP 一并丢弃（不投孤立释放沿）；已派发
  DOWN 的 UP 必须派发（即使按住中途原生报文恢复），避免粘键。统计丢失、
  断连、owner 回退时清空配对状态。
- 新日志：`etw_ordinary skip reason=raw_keyboard_live raw_age_ms=… raw_phase=…
  matched_device_count=…` 与 `etw_ordinary skip reason=unpaired_up`；
  启动行改为 `etw_ordinary requested=1 gate=raw_keyboard_report_liveness window_ms=1000`。

## 验证

- `cargo test -p sayall-windows --lib`：769 passed（含 7 例新单测，其中两例经真实
  `send_edges` 回放现场状态：`zombie_enumeration_without_keyboard_reports_still_dispatches`
  ——枚举 Ready/1 且无键盘报文时必须派发；`native_delivery_suppresses_etw_for_the_same_press`
  ——键盘报文刚到达时同一次按压必须全部跳过）。
- `cargo test -p sayall-windows`（IPC 契约）、`cargo check --workspace`、
  `cargo check -p sayall-windows-app --features runtime-simulation`、
  `cargo fmt --all -- --check`：passed。
- 真机复测 `deferred`（装上含本修复的本地测试包后需覆盖：冷唤醒后连按 8 键、
  D2 下返回/音量、原生模式无双发、蓝牙关开后恢复）。

## 边界与未确认

- 用户侧服务日志（`d2.log`/`service.log`）未提供，无法确认 raw 枚举翻转窗口内
  驱动实际绑定是 Native 还是 Generic。本修复不依赖该答案——两种状态下 8 键都
  能工作（原生在交付时由 raw 报文抑制 ETW；不在交付时由 ETW 回放）。
- 意图管道在 BLE 断连/重连时 `addr=` 握手变化会触发采集器 restore+rebind
  往返（`d2_tick` 的目标变化分支）；「短时断连给宽限、避免反复驱动安装」列为
  后续优化，本轮未动（fail-open 语义需真机验证）。
- 多遥控器同时使用时，另一支的键盘报文也可能加热活性窗（≤1s），v1 单遥控器
  假设下的既有边界，未扩大。
- 极端竞态：若 ETW 边沿**先于** raw 报文到达（raw 监听线程被调度饿住 >100ms，
  正常路径不会发生），该次按压会先由 ETW 派发、随后 raw 到达被合并去重；
  自定义动作仍单响应，无动作键在释放时可能原生+回放各一次。概率极低，
  未额外加延迟缓冲（会引入确定性的首按延迟，收益不成比例）。
- 过渡窗口丢按：若 D2 改绑恰好落在用户上一次原生按键后 1s 内，活性窗尚未
  过期，这几次按压会被跳过（原生已死、ETW 未发），随后自动恢复（下次按压
  前 >1s 即走 ETW）。窗口取 1s 是为覆盖 SYSTEM 服务中继的批量刷写抖动；
  相比修复前的“永久死键”属有界退化，真机复测时观察是否可感知。

## 隐私检查

已脱敏：未包含个人路径、蓝牙地址、设备实例 ID、语音内容或凭据。
