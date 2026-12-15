# 睡眠唤醒后重连空等到按键才成功（131 秒）

- 发现日期：2026-12-11
- 状态：已修复（自动化 passed；真机 4 小时 15 分睡眠复现 **passed**：唤醒→连上 31.9 秒）
- 影响范围：1.9.90，Windows 10 19041，RC001；长期睡眠（本次 7 小时 34 分）后唤醒
- 功能点：BLE 重连退避、空口探测、连接页「按一下任意键」提示
- 现象：早上唤醒电脑后连接断开并持续重连，按普通键无任何反应；用语音键后才恢复。
  用户侧感受是「要等很久」「只有语音键能连上」。
- 复现条件：遥控器长时间闲置（电量保持、未主动按键）→ 电脑睡眠 → 电源键唤醒。
- 正常预期：唤醒后 ≤15 秒恢复；若遥控器在休眠，应用应在 10 秒内明确提示按键唤醒。

## 证据（应用诊断日志 + 系统日志，均为本地时间）

- 系统：`Power-Troubleshooter` 事件 1 —— 睡眠 01:25:45，唤醒 08:59:23，唤醒源=电源按钮；
  `BTHUSB` 事件 18 于 08:59:24 记录无线电恢复。
- 08:59:23.4 → 08:59:38.7：`ble_session_cleanup` 收尾睡眠前旧会话，两次
  `async_wait label=gatt_disable_notify ... reason=timeout timeout_ms=5000`（串行，15.5 秒纯等待）。
- 08:59:38.7 起 5 轮连接全部失败，每轮 `ble_service_path path=device_uuid_uncached`
  耗时 7687–7692 ms 后 `gatt_status=1`，其余 4 条服务发现路径以 `reason=link_disconnected`
  跳过；退避 2/4/8/16/30 秒。
- 09:00:48：`frontend event=repair_hint phase=shown reason=scope_connection_attempt_5_hid_awaiting`
  —— 弹出「遥控器没有响应这台电脑」排查卡（第 2 步指导删除配对）。
- 09:01:17.9 第 6 轮：`ble_adv phase=completed ... reason=target_absent seen=no
  target_advertisements=0 total_advertisements=28` —— 无线电正常，目标一次都没广播。
- 09:01:26.741 `ble_link phase=observed status=connected`（第 6 轮在 09:01:20.5 打开的
  连接请求挂到此刻成功）；09:01:28.1 首个 HID 报告；09:01:30.174 首个语音键边沿
  `chord_press ... usage=0x00E6`。**建链早于语音键 3.4 秒**。
- 附带排除：`commit_kb/commit_limit_kb = 0.475`（内存失盲判据阈值 0.5 以下）、
  磁盘可用 12.9 GB、`ble_adapter radio_state=on low_energy=yes` —— 与本仓库已知的
  提交水位失盲无关，也与 `2026-12-10-remote-paired-on-other-host.md`（目标长期缺席 21 分钟）不同源。

## 根因

1. 遥控器睡了一夜，处于「不广播」状态；能建链的前提是它被**一次按键**唤醒
   （本次触发键在日志里不可见：链路建立前的按键没有任何 HID 通路，系统与应用都收不到）。
2. 应用每轮只把连接请求「开」7.7–7.8 秒（Windows 对不可达 BLE 设备的固定放弃窗口），
   随后按 2/4/8/16/30 秒退避关闭。**成功率完全取决于按键时刻是否落在开门窗口内**。
   第 6 轮成功只是因为它在 6 秒窗口内撞上了按键。
3. 「按普通键没用」是上述机制的直接后果，不是普通键不支持：断连期间
   `raw_input scan ... remote_paths=0 reason=no_remote_hid` 全程成立，按键不产生任何事件。
4. 提示时序：空口探测只在第 5 次尝试（约 102 秒）触发，「按一下任意键」提示出现 6 秒后链路即建立，
   前 100 秒用户没有任何可执行信息；第 85 秒先出现的是会让用户删除有效配对的排查卡。
   （压短退避后该卡提前到约 53 秒，仍比按键提示晚 43 秒——见「未包含」第 1 条。）

## 修复（最小改动）

- `crates/sayall-windows/src/reconnect.rs`：`ReconnectBackoff::schedule_next_capped(cap)`；
  原 `schedule_next()` 委托给它，序列行为不变。
- `crates/sayall-windows/src/ble.rs`：
  - 新增 `RECONNECT_ABSENT_MAX_DELAY = 3s`；`schedule_reconnect` 读快照 `remote_absent`，
    缺席态把退避上限压到 3 秒（每轮 7.8 秒开门 + 3 秒关门，按键才可能落在窗口内），
    日志追加 `cap_ms=`。目标在场时序列保持 2/4/8/16/30 秒不变。
  - `ADVERTISEMENT_PROBE_FIRST_ATTEMPT` 5 → 1：第 1 次失败（约 10 秒）就出「不在广播」结论，
    界面据此在 10 秒内显示「按一下遥控器任意键」；`attempt 0` 仍不探测，
    不给正常首连凭空加 2.5 秒扫描。

**修复 C（同一现场，2026-12-11 追加）**：

- `crates/sayall-windows/src/lib.rs`：快照新增 `resumed_from_sleep`（`serde(default)`，
  默认 `false`）。该标记只在重连链上存在——`SystemResumed` 重建快照时置 `true`，
  `attempt_connection` 仅在 `reconnecting` 时沿用，连接成功与主动连接都回到默认 `false`。
- `crates/sayall-windows/src/ble.rs`：`ble_connect phase=requested` 日志追加
  `resumed_from_sleep=`，使「这一轮是不是睡醒引发的」可从日志直接判读。
- `src/lib/reconnect-repair-hint.ts`：`RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME = 20`，
  睡眠恢复发起时排查卡门槛从第 5 次提到第 20 次（缺席态 3 秒退避下约 3.6 分钟）。
  非睡眠恢复与没有该字段的老快照仍是第 5 次。
- 契约同步：`contracts/ipc/windows-runtime.json`、`src/lib/bridge.ts`、
  `crates/sayall-windows/tests/ipc_contract.rs`、`src/lib/ipc-contract.test.ts`。

**修复 D（同日 20:15 真机现场追加）**：

真机 4 小时 15 分睡眠复现后，唤醒→连上从 131 秒降到 **31.9 秒**，但其中 21 秒仍是空转：
第 1 轮盲开连接门 13.4 秒（5.7 秒建链 + 7.7 秒服务发现超时）→ 2 秒等待 → 第 2 轮先扫描
2.5 秒才得出 `target_absent`。因此「按一下遥控器任意键」直到 **18.0 秒**才出现。

- `ble.rs::should_probe_advertisement` 新增 `resumed_from_sleep` 参数：睡眠恢复的第 1 轮
  （attempt 0）也先做空口探测，2.5 秒内就能给出「在不在广播」的结论。
- `advertisement_probe::probe` / `probe_with_timeout` 新增 `stop_on_target_seen`：
  恢复链第 1 轮见到目标广告即提前结束扫描（遥控器清醒时整套恢复仍约 3 秒），
  其余探测保持扫满 2.5 秒窗口（诊断需要总广告数）。日志追加 `stop_on_seen=`。
- `schedule_reconnect` 的 3 秒上限条件从「仅 `remote_absent`」扩为
  「`remote_absent` 或 `resumed_from_sleep`」：睡醒链路的第一次调度不再等探测结论
  （真机第 1 次调度仍是 `cap_ms=30000`，第 2 次才压到 3000）。

**修复 E（同日 21:40 真机现场追加）**：

第二次真机睡眠（20 分钟）显示修复 D 生效（提示 3.0 秒、第一次调度即 `cap_ms=3000`、
唤醒→连上 21.9 秒），但剩下的 21.9 秒仍是「探测 2.5 秒 + 盲开连接门 10.7 秒」：
探测已经证明目标不在广播，却照样开门，这一轮必然空转。

- `ble.rs::probe_due_now`：缺席态**每一轮**都先扫描（其余轮次沿用原节律），
  这一轮的扫描结论决定开不开门。
- `attempt_connection`：本轮探测结论为 `target_absent` 时**直接跳过开门**
  （日志 `ble_connect phase=skipped reason=target_absent_gate`），返回可重试的
  `GattUnreachable`，由调用方按 3 秒上限排下一轮；探测失败（拿不到结论）仍开门兜底，
  避免扫描不可用导致死循环。
- 见到目标广告时不跳过，继续正常连接流程——门在 0.1 秒内打开。

**修复 F（同日 22:51 真机现场追加）**：

第三次真机睡眠（18.4 分钟）显示修复 E 生效：两轮 `ble_connect phase=skipped
reason=target_absent_gate`，唤醒→连上 12.2 秒、→就绪 14.4 秒。但每轮之间仍按 2/3 秒退避
空等，用户按键最多要多等一个完整周期。

- `advertisement_probe` 新增 `PROBE_WINDOW_ABSENT = 900ms`，缺席态用短窗口扫描；
  `AdvertisementProbe` 增加 `window_ms` 字段，日志能区分两种窗口。
- `attempt_connection` 的扫描门跳过会置 `GATE_SKIPPED` 标记；worker 据此走
  `schedule_absent_scan`：**150 ms 后立即重扫**，不再退避空等。每 6 次短扫描折算一次
  「重连次数」（约 6.3 秒，与旧的 2.5s 扫描 + 3s 退避同一尺度），保证「删除配对」排查卡
  的 attempt 门槛不因扫描变快而提前触发。

**修复 G（同日 14:26 P0 回归修复）**：

13 小时睡眠后回来，应用持续显示「暂时没找到遥控器」，按语音键与其他键全部无反应。
日志：`skipped reason=target_absent_gate` 158 轮，同期 `suppressor_ask` 347 条且全部
`remote_present=1` —— **遥控器的 HID 一直在场**。

根因：遥控器被 Windows 自己连上后就不再广播；修复 E 的「见到广播才开门」只看广播，
于是永远判定缺席、永远不开门，而 `link_guard` 又把按键全部吞掉 —— 死锁。修复 E 当时只
验证了「遥控器在睡」的正例，没有覆盖「遥控器已被系统连上」的反例。

- 跳过开门的条件加 `!key_gate::listener_active()`：Raw Input 仍绑定着遥控器 HID 就是
  「它在场」的直接证据，这条路径必须继续开门。
- 再加时间兜底：连续跳过达到 `GATE_MAX_SKIPS_BEFORE_DOOR`（约 40 秒）后恢复开门，
  避免 HID 判据也失效时永久卡死。

**修复 H（同日 16:06 现场，判据细化）**：

68 分钟睡眠后回来，按到第 3 次语音键才恢复（第 1 次唤醒了遥控器并采到了广播，
但建链 + 订阅要 2.2 秒，期间第 2 次按键被守卫吞掉，第 3 次按住跨过就绪才成会话）。
同时发现修复 G 的判据太粗：08:05 那一轮 `key_gate::listener_active()` 为真
（HID 节点在）但 `gatt_unreachable`，白白空转 **10.9 秒**的盲开门。

- `key_suppressor` 新增 `remote_voice_activity_within(window)`：记录最近一次
  Raw Input 观察到语音键的时刻；「遥控器确实在工作」用它判，不用 HID 节点存在。
- `attempt_connection`：命中「最近 3 秒有语音键」时**跳过扫描直接开门**（用户已在按，
  缺的是链路不是证据）；否则照常扫描，缺席且无按键活动才跳过开门。
  HID 节点残留不再触发盲开门，也不再让扫描被判成「在场」。

**未包含在本修复内**（后续）：① 恢复期两次 5 秒清理超时并行化；② 恢复期内的语音键仍会被
`link_guard` 吞掉（真机 13:40:51.8 与 52.0 两次按下全部 `swallow=1 session=0`，且无任何提示）。
自动补一次会话在协议上不成立——遥控器的 ATVV `start` 只在本机已建立控制通道时才发出，
按键发生在链路建立之前时该报文根本不存在，链路就绪后无法重放；因此这一项只能做
「不再静默」的反馈，落点待产品决定。

## 验证

- `cargo test -p sayall-windows --lib` → **passed**（765 passed / 0 failed / 26 ignored），
  含新增 `reconnect::tests::absent_target_cap_keeps_the_next_attempt_short`、
  `ble::tests::absent_target_caps_the_reconnect_wait_to_seconds`、
  `ble::tests::advertisement_probe_runs_from_the_first_failure_onward`。
- `cargo test --workspace` → **passed**（0 失败；含 `tests/ipc_contract` 与 kebab-case 字段校验）。
- `cargo check --workspace` 与 `cargo check -p sayall-windows-app --features runtime-simulation` → **passed**。
- 前端 `vitest run` → **passed**（59 文件 / 791 passed / 10 skipped），含新增
  `reconnect-repair-hint.test.ts` 睡眠恢复 3 例与 `ConnectionPage.test.ts` 第 6/第 20 次尝试两例；
  `vue-tsc --noEmit` → **passed**。
- 改动文件 `rustfmt --edition 2021 --check` → **passed**（仓库整体 fmt 仍有既存漂移，
  在未跟踪文件 `crates/sayall-windows/examples/cable_drain_probe.rs`，与本次无关）。
- 真机复现（2026-12-11 20:15，4 小时 15 分睡眠）→ **passed（部分）**：`resumed_from_sleep=true`
  从 attempt 0 起、全程无「删除配对」卡（第 20 次门槛生效）、唤醒→连上 **31.9 秒**（原 131 秒）。
  仍不合格的两点：`cap_ms=3000` 到 attempt 2 才生效、「按一下任意键」18.0 秒才出现 →
  已由修复 D 处理，**待下一次睡眠窗口复验**（目标：提示 ≤3 秒、唤醒→连上 ≤15 秒）。
- 修复 D 的自动化：`cargo test -p sayall-windows --lib -- probe` → **passed**（25 passed），
  含新增 `resume_probes_before_the_first_blind_connect`；
  `cargo test -p sayall-windows --lib -- reconnect` → **passed**（13 passed），
  含新增 `resume_caps_the_first_reconnect_wait_without_waiting_for_a_probe`；
  `cargo test -p sayall-windows --lib` → **passed**（767 passed / 0 failed / 26 ignored）。

## 隐私检查

- 未记录蓝牙地址、设备名、HID 路径、语音内容、个人目录或凭据；时间已统一为本地时间。
