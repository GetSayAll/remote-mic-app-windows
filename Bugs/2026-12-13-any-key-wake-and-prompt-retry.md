# 提示「按任意键唤醒」，但只有语音键算数；按键落在开门期要白等一整轮

- 发现日期：2026-12-13
- 状态：已修（自动化 passed；真机 **deferred**）
- 影响范围：1.11.2，Windows 10 19041，RC001；睡眠恢复后的重连
- 功能点：缺席门例外判据、失败后的重试节奏、连接页唤醒提示
- 现象：睡眠唤醒后界面提示「没找到遥控器，按一下遥控器任意键唤醒。」，用户按的是
  **OK 键**，按了好多次，74 秒后才连上。用户原话：「不是说按任意键可以唤醒吗？」
- 正常预期：提示说「任意键」，实现就该认任意键；用户已经按键时不应再等退避。

## 证据（应用诊断日志，UTC；本地 +8）

```text
09:21:16.238  ble_connect attempt=0 resumed_from_sleep=true
09:21:18.3    raw_input scan ×3 → remote_paths=0 reason=no_remote_hid
09:21:19.034  ble_adv target_absent（周围 10 条他人广告，目标 0 条）
09:21:19.236  frontend remote_absent_hint phase=shown
09:21:28.804  attempt=0 failed（盲开门 12.5 s，gatt_unreachable）
… attempt 1–5：每轮 0.9 s 扫描 + 8.7 s 开门超时 + 3 s 退避 ≈ 12 s …
09:22:30.750  raw_input device_arrived matched_device_count=1     ← 遥控器醒了
09:22:30.898  suppressor_ask dir=down swallow=1 link_guard=1
09:22:31.250  etw_ordinary button=Ok reason=raw_keyboard_live      ← 确认是 OK 键
09:22:32.540  attempt=6 passed elapsed_ms=2943
```

`09:21:19`–`09:22:30` 这 74 秒里**没有任何按键事件**：遥控器没把按键传给 Windows
（无 HID 报告、无广播），不是应用吞掉的。最后那一下 OK 键才真正唤醒了它。

## 根因

1. **判据与文案不一致**：开门例外只看「最近 3 秒内见过**语音键**」
   （`key_suppressor::remote_voice_activity_within`）。非恢复链上，广播缺席时
   按 OK 键仍被 `should_skip_absent_connect` 跳过。
2. **失败后没有「用户在场就再试一次」**：恢复链每轮约 12 秒，用户的按键若落在
   8.7 秒的开门期里，就要白等一整轮。

## 修复（对齐 macOS 的做法，2026-12-13）

macOS 端（`HD838A/remote-mic-app`）的同题结论是「普通按键只唤醒 HID，不会重建
BLE 语音桥」，因此它不靠按键触发重连，而是靠**用户在场时的一轮免预算恢复 +
失败后 2 秒重试一次**（`Bugs/2026-12-06-voice-key-first-press-after-wake.md`）。
Windows 侧对应实现：

1. **任意按键都算在场证据**：`key_suppressor::observe_remote_key()` 记录已归因
   遥控器键盘的**按下沿**（任意键），`remote_key_activity_within(window)` 供判据使用。
   不唤醒重连（语音 F5 的唤醒仍走 `observe_remote_voice_f5`，避免方向键 typematic
   灌满重连消息队列）。`attempt_connection` 的 `remote_active_recently` 改为
   语音键 **或** 任意键。
2. **失败后立即重试**：`FailureFollowUp::{PromptRetry, AbsentScan, Backoff}`；
   15 秒内见过按键 → `schedule_prompt_retry`（300 ms 后重试）。
   **不推进退避、不计一次失败**，因此不会把「删除配对」排查卡提前触发。
   `take_gate_skipped()` 照常消费，避免标记残留到下一轮。

## 第二轮（1.11.4，2026-12-14 18:30 现场）—— 恢复链也走缺席门

1.11.3 装上后仍出现「按了好几次语音键没连上，OK 键也按了，过了好久才连上」：

```text
10:30:35.574  attempt=0 resumed_from_sleep=true（HID 不在）
10:30:38.162  扫描 2500ms → target_absent（13 条他人广告，目标 0 条）
10:30:46.512  attempt 0 失败 10.9 s
… attempt 1–6：900ms 扫描 + 8.7 s 盲开门 + 3 s 退避 ≈ 12 s/轮 …
10:32:03.181  HID 出现
10:32:03.238  report_flow gap_ms=76,445,670   ← 21.2 小时无任何按键报告
10:32:03.926  attempt 7 passed（按键后 0.745 s）
```

88.4 秒、7 轮，全部 `target_advertisements=0`，期间**零按键报告**。

### 根因（修正上一版的结论）

不能从「日志没有事件」推出「语音键唤不醒」——那只证明应用没观察到。真正的形状是：
**语音键能唤醒，但唤醒后的可连接窗口很短，而每轮那 8.7 秒盲开门把蓝牙栈占着**
（等一个注定失败的 GATT 请求），短广播落进去就被吞；按第二次、第三次恰好撞进
0.9 秒扫描窗口或退避空档才成功——与用户「第三次按语音键拉起连接」的经历一致。

`resumed_from_sleep` 一律不跳过开门（2026-12-12 为静默重连引入）正是放大器。

### 修复

`should_skip_absent_connect` 不再对恢复链豁免：恢复链与非恢复链同一判据——
扫描确认缺席且无按键 → 跳过盲开门，进入 `schedule_absent_scan`（900 ms 扫描 +
150 ms 间隔 ≈ 1 秒一轮）。两条兜底保证不退化：

1. **任意按键活动**（语音键 / OK / 方向键）→ 当轮立刻开门；
2. 连续跳过 `GATE_MAX_SKIPS_BEFORE_DOOR` 次（≈40 秒）→ 强制开门一次，覆盖
   「静默重连、扫描看不见」的场景。

预期：按键唤醒后 ≤1 秒就有一次开门，加握手 2.7 秒（1.11.2 实测）≈ **3–4 秒**。

验证：`cargo check --all-targets` **passed**；`--lib` **781 passed / 0 failed / 26 ignored**
（原 `resume_never_skips_the_absent_gate` 改写为
`absent_gate_skips_blind_doors_but_any_key_activity_opens_it`，逐档断言
「缺席无按键跳过 / 任意键开门 / 兜底次数强制开门」）；rustfmt **passed**。
真机「按任意键 → 3 秒内连上」**deferred**。

## 验证

- `cargo check -p sayall-windows --all-targets` → **passed**
- `cargo test -p sayall-windows --lib` → 780 passed / 1 failed / 26 ignored；
  失败项是 `button_mapping::app_switcher_session_owns_controls_and_releases_alt_on_confirm`
  的并发偶发失败（本次改动前后都出现过，单独重跑 **passed**，与本改动无关）。
  新增 `key_activity_prompt_retry_wins_over_gate_and_backoff` **passed**。
- `rustfmt --edition 2021 --check`（ble.rs / key_suppressor.rs / raw_input_windows.rs）→ **passed**
- 真机「按 OK 键即可唤醒并连上」→ **deferred**：判据是日志里出现
  `ble_reconnect phase=scheduled ... reason_code=key_activity_prompt_retry`。

## 明确不做

- 不缩短服务发现超时：断链设备上的 `GetGattServicesForUuid(Uncached)` 要等
  5.7 秒建链 + 7.7 秒超时，缩短会误杀慢建链。
- 不做「按键排队补语音会话」：与 macOS 同结论——音频必须由遥控器 ATVV 流提供，
  主机伪造 `MIC_OPEN` 会在用户没按住时开麦。

## 第三轮（2026-12-14 晚，真机复位回归）—— 恢复后的第 1 轮必须开门

第二轮上线后真机休眠复位出现回归：唤醒后 34 秒全在「900 ms 扫描 → target_absent
→ 跳过开门」，零连接请求；用户按键才触发 `key_activity_prompt_retry` 连上。
对照旧包（`7eb79884`，恢复链不跳过）：2026-12-13 两次恢复都是「探测 2.5 s →
target_absent → **仍开门** → `ble_connect completed passed elapsed_ms=3431/4168`」，
全程零广告靠静默重连自动连上。

结论：静默重连（零广告）必须靠恢复链开门接住，不能只靠 40 秒兜底；而第二轮的
按键唤醒问题只发生在后续轮次的 8.7 秒盲开门上。折中修复：

- `should_skip_absent_connect` 恢复 `resumed_from_sleep` 参数：`resumed && attempt == 0`
  **不跳过**（照旧开门，接住静默重连）；attempt ≥ 1 仍按缺席门「先扫描、见到才开门」，
  保留任意按键活动当轮开门与 40 秒强制开门兜底。
- 测试 `absent_gate_skips_blind_doors_but_any_key_activity_opens_it` 补两档：
  「恢复 attempt 0 必须开门」「恢复 attempt ≥ 1 缺席且无按键要跳过」。

