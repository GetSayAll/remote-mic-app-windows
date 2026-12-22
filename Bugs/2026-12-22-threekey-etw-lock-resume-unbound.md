# 锁屏休眠唤醒后返回 / 音量± 三键失效（ETW 绑定丢失后不再恢复）

- 发现日期：2026-12-22
- 状态：已修复（自动化 passed；重启恢复真机 passed；锁屏/休眠回归需新包，deferred）
- 影响范围：2.0.2（宿主 `e3939942`）；`6d2233cf`（锁屏暂停门）起的所有版本，Windows 11 26300，RC003
- 功能点：RC003 三键 ETW 采集暂停门（`crates/sayall-bth-etw-collector`）、三键绑定看门狗（`crates/sayall-windows/src/lib.rs`）
- 现象：锁屏休眠唤醒后，返回 / 音量+ / 音量− 三键完全无响应；其余 8 键与语音正常，重启应用后恢复。
- 复现条件：RC003 已绑定 ETW → 锁屏并进入睡眠（短时唤醒一次）→ 唤醒/解锁后三键失效。
- 正常预期：唤醒解锁后三键无需重启应用即可继续使用。

## 证据（应用诊断日志 + 采集器日志，UTC）

```text
09:10:53 three_key_etw result=relay_host_started / started gate=production
09:10:56 three_key_etw bound conn=512 epoch=2
09:10:56 three_key_owner from=legacy to=etw epoch=1 reason=etw_ready
（三键正常：09:11 / 09:25 返回键 map_fire ... chord=Backspace）

09:50:58 d2-lock=set session=1                    ← 锁屏；采集器 d2_guard phase=pause reason=session_lock
09:51:10 three_key_etw untrusted reason=stats_stale
09:51:10 three_key_owner from=etw to=legacy epoch=2 reason=legacy_fallback
09:51:10 d2_intent hold=off owner=legacy
09:51:12 three_key_etw notice=hci_disconnect conn=512 hci_reason=0x16 cause=local_host_terminated
09:51:12 three_key_etw action=release reason=hci_disconnected
（此后整个会话再无 three_key_etw bound / three_key_owner）

13:06:18 system_resume；采集器仍处于锁屏暂停窗口（frames_paused=true）
13:06:19 raw_input device_change action=device_arrived（遥控器 HOGP 重连）
13:06:22 ble_connect completed model=Rc003
13:06:23 gatt_refresh result=passed services=9   ← 空口发现响应在暂停窗口内被采集器丢弃
13:06:26 d2-lock=reset session=1；13:06:28 采集器 d2_guard phase=resume
13:06:25~13:20 仅原生 8 键有 map_edges；返回 / 音量± 零事件

13:29:02 应用重启 → 13:29:05 three_key_etw bound conn=512 epoch=2
13:29:05 three_key_owner from=legacy to=etw epoch=2 reason=etw_ready（恢复）
```

## 根因

返回 / 音量± 没有系统原生键效果，只能靠 BthPort ETW 通道投递；其余 8 键走原生键盘
（D2 fail-open 已恢复原生），因此只有三键失效。

1. **锁屏暂停门丢弃全部帧**：采集器 `frames_paused` 生效期间对所有 ETW 帧直接
   `return`，把连接完成 / 断开 / 发现响应也一起丢掉。17:50 锁屏休眠、17:51 短暂唤醒
   时 `stats_stale` 使 owner 退回 legacy，D2 恢复原生触发 HCI 断开（`0x16`）清空绑定；
   21:06 唤醒时遥控器 HOGP 重连的 ConnectionComplete 与 Ready 后 `gatt_refresh` 产生的
   发现响应都落在暂停窗口内被丢。解锁后蓝牙服务缓存命中、不再重新发现，绑定一直为空。
2. **看门狗不常驻**：`etw_rebind_watchdog` 只在中继 attach 时拉起一次，绑定成功即
   `return`。绑定丢失后（同一 attach 会话内）没有任何再触发路径，三键失效直到应用
   重启（重新 attach 才再走软刷新 / rediscover）。

## 修复

1. `crates/sayall-bth-etw-collector/src/main.rs`：新增 `paused_drops_frame`，锁屏暂停
   只丢 `KeyReport`（按键报告，避免与原生双发）；ConnectionComplete / Disconnected /
   Discovery 继续转发，保持 ETW 绑定连续。
2. `crates/sayall-windows/src/lib.rs`：`etw_rebind_watchdog` 常驻化。
   - 首轮 attach 补偿保持 2026-12-12 语义（Ready 起算宽限 3s → 软刷新 → 2s 后拆链）。
   - 绑定成功后线程继续低频监视；绑定丢失且满足「意图开启 + RC003 + Ready/Streaming」
     时重走宽限 → 软刷新 → 兜底拆链（日志 `three_key_etw rebind action=…`）。
   - 拆链指数退避 30s→60s→120s→240s→300s 封顶，绑定恢复即清零；RC001 不触发。
   - `etw_on_attach` 用 `attach_watchdog_started` 保证看门狗线程只拉起一次。

## 验证

- `cargo test -p sayall-bth-etw-collector` → passed（8 passed，含新增
  `pause_gate_drops_only_key_reports`）
- `cargo test -p sayall-windows --lib` → passed（837 passed / 0 failed / 24 ignored，
  含新增 `etw_rebind_monitor_only_targets_rc003_ready_link`、
  `etw_rebind_monitor_rearms_after_binding_loss`、`etw_rebind_cooldown_backs_off_with_a_cap`）
- `cargo test --workspace` → passed；`cargo fmt --all -- --check` → passed
- `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`
  → passed
- 本机真机恢复（2.0.2）：重启 SayAll 后 `three_key_etw bound` →
  `three_key_owner from=legacy to=etw`、`d2_intent hold=on owner=etw`、
  采集器 `d2_guard phase=rebind result=ok`，收到完整 0x0064 按键报告 → passed
- 修复后「锁屏/休眠再唤醒三键免重启恢复」真实 RC003 复测 → **deferred**（需含本修复的新包）

## 残余边界（未在本次修复内）

- 绑定句柄陈旧：若中继断开 / ETW 丢帧窗口内恰好错过 Disconnected 与重连的
  ConnectionComplete，`binding` 会停留在旧连接句柄（`bound=true`），新连接的
  KeyReport / 发现帧被「非绑定连接」过滤，看门狗也不会介入。现场无证据，本次
  不扩大修改范围；后续可在发现帧到达时补陈旧句柄检测。

## 隐私检查

仅保留脱敏时间线、版本与计数；无蓝牙地址、HID 路径、个人路径、语音内容或凭据。
