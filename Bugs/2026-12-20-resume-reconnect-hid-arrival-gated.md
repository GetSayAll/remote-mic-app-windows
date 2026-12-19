# 合盖唤醒后首次按键未连上：缺席门不认 HID 在位，空扫 6 轮等第二次按键（19.5 秒）

- 发现日期：2026-12-20
- 状态：已修复（自动化 passed；真机合盖复验 **deferred**）
- 影响范围：2.0.0（build `191ba3d2`，当前安装 `8eaace5a` 同线），Windows 10.0.26300，RC003；
  合盖待机后唤醒（恢复链 attempt 0 失败、遥控器 HID 回到在位之后）
- 功能点：睡眠恢复重连、缺席门（`target_absent_gate`）、Raw Input HID 在位状态
- 现象：合盖唤醒后遥控器连接没有很快连上：唤醒 19.5 秒后才就绪，且需要按第二下键；
  第一下按键（HID 接口回到在位）没有触发连接。
- 复现条件：合盖待机（Lid 进入新型待机 1～2 分钟）→ 开盖唤醒；唤醒时遥控器已休眠
  （BLE 链路 `disconnected`、不在广播）；用户按遥控器任意键唤醒它。
- 正常预期：遥控器 HID 接口一回到在位（首次按键 / Windows 重新连回 HID），下一轮
  连接尝试就应开门，≤3 秒连上；不应等用户再按一次。
- 证据（应用诊断日志 UTC；本地时间 +8）：
  - 待机前会话：`16:31:57.280 resource_probe reason=system_suspend`（系统 506 Lid）
  - 唤醒：`16:33:49.459 resource_probe reason=system_resume`（系统 507 Lid）
  - `16:33:49.461 ble_connect phase=requested reconnecting=true attempt=0 resumed_from_sleep=true`
  - `16:33:51.587 raw_input scan … remote_paths=0 reason=no_remote_hid`
    （审计已把 phase 置 `Awaiting`，但当时 `key_gate::listener_active()` 仍残留为 true）
  - `16:33:51.973 ble_adv … window_ms=2500 … reason=target_absent seen=no target_advertisements=0 total_advertisements=66`
  - `16:33:52.000 frontend event=remote_absent_hint phase=shown reason=scope_connection_attempt_0`
  - `16:33:52.028 ble_device phase=created connection_generation=11 attempt=0 link_status=disconnected`
  - `16:33:59.785 ble_service_path … device_uuid_uncached … terminal_result=failed error_code=gatt_unreachable gatt_status=1 elapsed_ms=7756`
  - `16:33:59.792 ble_connect phase=completed terminal_result=failed reconnecting=true attempt=0 error_code=gatt_unreachable elapsed_ms=10330`
  - `16:33:59.793 ble_reconnect phase=scheduled attempt=1 delay_ms=2000 cap_ms=3000 reason_code=connection_failed`
  - `16:34:01.614 raw_input scan … remote_paths=1 matched_device_count=1 reason=matched`
  - `16:34:01.616 raw_input device_change action=device_arrived phase=ready matched_device_count=1`
  - `16:34:01.616 wake_reconnect skipped reason=post_attempt_quiet_window trigger=device_arrived suppressed_total=1`
  - `16:34:01.795 ble_connect phase=requested reconnecting=true attempt=1 resumed_from_sleep=true`
  - `16:34:02.701`～`16:34:08.028` 连续 6 轮 `ble_adv` 900 ms `target_absent` →
    `ble_connect phase=skipped reason=target_absent_gate attempt=1`（每轮约 1.05 秒）
  - `16:34:07.274 raw_input report_flow first=true` / `map_edges count=1`（用户第二次按键）
  - `16:34:08.031 ble_reconnect phase=scheduled attempt=1 delay_ms=300 cap_ms=300 reason_code=key_activity_prompt_retry`
  - `16:34:08.671 ble_connect phase=completed terminal_result=passed reconnecting=true attempt=1 elapsed_ms=337`
  - `16:34:08.985 PUBLIC_EVENT … component=remote action=connection phase=completed result=connected reason=ready`
  - 对照：13 分钟后再次合盖（`16:37:11` 待机 → `16:37:33` 唤醒）时链路仍 `connected`，
    静默重连 attempt 0 3.5 秒就绪；再前一次唤醒（`16:14:18`）4.3 秒就绪。
- 根因：
  1. **缺席门的「在场」判据没有包含真实状态「遥控器 HID 接口在位」。** 遥控器醒着、
     已由 Windows 连上 HID 后不再广播，被动扫描必然 `target_absent`；门只认
     「最近 3 秒任意按键报告」/ 扫描见到广告 / 40 秒到点兜底。于是 HID 已回来
     （遥控器已回到无线电上、首次按键已把它唤醒）仍被当作缺席，连续 6 轮跳过开门，
     直到用户再按一次产生 HID 报告才 `key_activity_prompt_retry` 开门、1.7 秒后连上。
  2. **为什么之前没用 HID 在位：** `key_gate::listener_active()`（Raw Input 是否绑定
     着遥控器 HID）的在位状态维护有断点：
     - `GIDC_ARRIVAL` 绑定成功没有置 `binding_present = true`；
     - 审计 `Missing` 分支在 `binding_present == false` 时提前 return，跳过
       `set_listener_active(false)`（连同 `selected_path.clear()`）；
     - `GIDC_REMOVAL` 不清 `binding_present`。
     结果：到达过一次之后再掉线，`listener_active` 可长期残留 true（本次现场
     16:31:58 到达 → 16:33:51 审计已置 phase `Awaiting`，但 `listener_active`
     仍为 true）。历史上「HID 在场但 GATT 不可达」（08:05）的判读很可能来自这个
     残留状态，导致修复 H 放弃 HID 在位判据、改用「最近按键」+ 40 秒到点兜底。
  3. 合盖唤醒 attempt 0 的 10.3 秒（2.5 秒探测 + 7.7 秒 GATT 超时）是「遥控器真的
     睡着、`link_status=disconnected`」时的固有尝试成本（按设计 attempt 0 必须开门
     接住静默重连）；本次不靠缩短它。
- 修复（根因：按真实在位状态判定，不新增时间窗口、不依赖到点放行）：
  - `crates/sayall-windows/src/raw_input_windows.rs`：修在位状态一致性——
    `GIDC_ARRIVAL` 绑定成功置 `binding_present = true`；`GIDC_REMOVAL` 清
    `binding_present = false`；审计 `still_bound` 幂等同步
    `set_listener_active(true)`；审计 `Missing` 在提前 return **之前**同步
    `set_listener_active(false)`；审计 `Ambiguous` 清 `binding_present` 时同步
    `set_listener_active(false)`。`key_gate::listener_active()` 此后始终等于
    「Raw Input 正绑定唯一遥控器 HID」。
  - `crates/sayall-windows/src/ble.rs`：`should_skip_absent_connect` 新增
    `remote_hid_present` 参数（`reconnecting && key_gate::listener_active()`）——
    HID 在位 = 遥控器醒着、在无线电上 = 在场，即便扫描 `target_absent` 也**不跳过**
    开门；命中时落 `ble_connect evidence=remote_hid_present attempt=… gate_open=true`。
    原 40 秒 `GATE_MAX_SKIPS_BEFORE_DOOR` 仅保留为所有在场信号都缺失时的最后保险，
    本次修复不依赖它。
  - 边界：HID 在位但 GATT 确实不可达时，门会按既有退避节奏（恢复链 cap 3 s /
    普通 30 s）重试，而不是退回「无视 HID 在位」；失败走 Backoff，不进 1 秒级
    `AbsentScan`，不会形成盲开门循环。
- 验证：
  - 先改 `absent_gate_skips_blind_doors_but_any_key_activity_opens_it` 增加
    「HID 在位（任意 attempt，含恢复链）不跳过」断言，确认实现前失败；实现后 **passed**。
  - `cargo test -p sayall-windows --lib` → **passed**（795 passed / 0 failed / 24 ignored）。
  - `cargo test --workspace` → **passed**（含 sayall-core、app 等，0 failed）。
  - `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` → **passed**。
  - `cargo fmt --all -- --check` → **passed**。
  - 真机合盖唤醒复验 → **deferred**（需在机器旁合盖；预期日志：`raw_input device_change
    action=device_arrived` 后下一轮出现 `ble_connect evidence=remote_hid_present
    attempt=… gate_open=true` 并 `ble_connect phase=completed terminal_result=passed`，
    不再出现连续 `target_absent_gate` 等第二次按键；HID 掉线后
    `raw_input binding_audit action=unbound reason=device_missing` 之后不应再出现
    `remote_hid_present` 证据）。
- 未覆盖边界：恢复链 attempt 0 在 `link_status=disconnected` 上仍会等满 7.7 秒 GATT
  超时（本轮未改；见 TODO「连接握手耗时」未覆盖项）；唤醒到遥控器 HID 回到在位的
  12 秒由遥控器/系统 BT 决定，应用无法压缩。
- 隐私检查：未含蓝牙地址、设备名、HID 路径、语音内容、个人目录或凭据；时间统一为
  UTC（证据段）并注明本地 +8。
