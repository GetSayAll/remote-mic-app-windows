# WASAPI PCM 队列溢出：端点停止排空还是 worker 阻塞

- 发现日期：2026-10-21
- 状态：已修复（2026-12-10 丢最旧 + 消息通道不中止 + 端点时钟诊断），1.9.91 真机复验 passed（2026-12-11）
- 影响范围：SayAll Windows 当前构建、RC003、VB-CABLE；长语音会话或 CABLE 下游停读时可能触发
- 功能点：WASAPI PCM 队列与 `AudioSink::pump`（`crates/sayall-windows/src/audio.rs`）
- 现象：界面报 `WASAPI PCM queue exceeded its bounded capacity`，日志为 `error_code=queue_overflow`；旧构建随后永久停在 `endpoint_not_selected`
- 复现条件：长语音会话期间 CABLE 渲染端/下游消费端停止排空，或音频客户端已失效但 worker 未及时发现。尚未稳定复现
- 正常预期：失效时立即以 `device_invalidated` 收尾并在下一次按键重开；短暂停读时可从 1 秒进度日志判断是“无可写空间”还是“worker 未运行”

## 证据

- 2026-10-21 12:55:56.318Z（旧构建 `1f42dfd`）：12 秒会话 `queued_samples=31884`、`submitted_samples=32196`，`error_code=queue_overflow`；随后两次 `endpoint_not_selected`（`elapsed_ms=0`）。
- 同一构建 19 秒健康会话提交 295680 个样本，说明 2 秒队列上限本身不是固定不足。
- 2026-10-21 安装版 `66b8821`：重启 Audiosrv 触发 `event=disconnected reason=server_shutdown`，下一次按键 `action=recover ... passed`（66 ms），`begin`/`finish` 均 passed；说明失效恢复路径本身可用。
- 方案 A（切走豆包麦克风）没有复现；方案 B（禁用/启用端点）没有让旧客户端失效，禁用窗口内仍提交 95520 个样本。两者不能作为稳定的队列溢出复现手段。

## 根因

尚未确认，候选按优先级：

1. **端点停止排空**：`get_available_space_in_frames` 持续为 0，队列增长到 2 秒上限；下游 CABLE Output 消费端可能停止读取。
2. **worker 被阻塞**：`pump` 调用间隙变大，`pump_calls` 不增长；可疑点是 `ensure_session_unmuted` 的 COM 枚举/静音检查。
3. **失效事件未及时处理**：旧构建没有 `IAudioSessionEvents`；客户端已失效但 `get_available_space` 仍返回 0 或错误来得太晚。

## 修复

- `AudioSink::pump` 在入口检查 `OnSessionDisconnected` 标记；已失效立即返回 `AudioDeviceInvalidated`，不再等队列涨到 2 秒才报 `queue_overflow`。日志记 `audio_pump event=invalidated reason=...`。
- `AudioSink` 增加 `pump_calls` / `zero_space_polls` / `last_pump_progress`，每 1 秒输出 `audio_pump phase=progress available_frames=... queued_samples=... pump_calls=... zero_space_polls=... stream_started=... draining=...`。
- 不改队列上限和丢弃策略；`queue_overflow` 仍按原逻辑失败，下一次按键由 #276 的自动重开恢复。

## 验证

- `cargo fmt --all -- --check`：passed。
- `cargo test -p sayall-windows`：423 passed / 14 ignored / 0 failed。
- `cargo test -p sayall-windows audio::tests -- --include-ignored`（本机 VB-CABLE）：22 passed / 0 failed，包含新增 `invalidated_sink_pump_fails_before_prebuffer`。
- 现场日志验证（1 秒进度、端点停止排空 vs worker 阻塞）：**deferred**，需要一次真实 `queue_overflow` 或长会话停读场景；当前本机健康会话不触发。

## 隐私检查

未包含用户名、主机名、蓝牙地址、HID 路径、端点 GUID、语音内容或凭据。

## 2026-12-10：现场复现与根因

用户报告「豆包语音输入自己断开」。`sayall-diagnostic.log`（1.9.89，豆包，`path=broker_alt`）
现场：长按 9.16 s，`error_code=queue_overflow queued_samples=31968 submitted_samples=109152`，
随后 `voice_level reason=aborted_audio_failure` + `chord_release reason=session_aborted`。

定量：输入 15.4k 样本/s、端点只接受 11.9k/s（缺口 23%）；`pump` 每次把可用空间写满，
队列全程有数千样本，因此「写入量 = 端点接受量」。溢出时间 ≈ `32000 / 3500 ≈ 9.1 s`，
与实测 9.16 s 吻合 ⇒ **按下那一刻端点就已经在掉速**。

独立探针 `crates/sayall-windows/examples/cable_drain_probe.rs`（与 App 同参数）六组实测：

| 组 | 条件 | written_hz | 端点时钟 |
|---|---|---|---|
| 1 | 无捕获客户端 | 15977 | 满速 |
| 2 | 捕获端实时读 | 15992 | 满速 |
| 3 | 捕获端只读 75% | 15930 | 满速 |
| 4 | +3/4 线程 CPU 满载 | 14801–15251 | 掉到 11.4–11.9k/s |
| 5 | 同一 client 复用 5 轮后再测 | 15988 | 满速 |

结论：**慢读的下游不会堵虚拟线**（引擎对慢客户端直接丢弃）、**无消费端也满速**、
**client 复用不退化**；唯一能复现现场签名的是 **CPU 争用导致端点播放时钟掉速**。
真机复现：8 线程打满 4 核后按住语音键，5.3 s 即 `queue_overflow`（队列 2958→29360）。

## 修复（2026-12-10）

- `enqueue_samples` 超 2 s 上限时**丢最旧、保留最近 2 s**，会话继续；
  落 `audio_queue_dropped dropped_samples=… kept_samples=32000 drop_policy=oldest reason=endpoint_slow`（每秒最多一条）。
- `audio_pump phase=progress` 追加 `position_hz` / `position_ms`（`IAudioClock`，单位是字节率）。
- 入队失败拆成 `aborted_enqueue_overflow` / `aborted_enqueue_mismatch` / `aborted_enqueue_rejected`。
- 单测：`pcm_queue_drops_the_oldest_when_the_endpoint_falls_behind`。
- 现场验证：**deferred** —— 需在 CPU 满载下再按住 20 s，确认只丢开头、不再中止。

## 1.9.90 真机复验（2026-12-10 22:26）与第二个队列

8 线程打满 4 核、按住 33.2 s：PCM 队列峰值稳定在 **32000**（丢最旧生效，共丢 203250 样本），
但会话仍在 22:27:22 中止，新 reason 为 `aborted_enqueue_overflow`。

定位：**不是 PCM 队列**（峰值 32000 没超），是 `AudioRuntime::enqueue_samples` 的
32 深 **同步消息通道**满了 —— worker 被 CPU 争用压住时，一帧 15 ms 的消息积压
0.5 s 就会满。`audio_pump` 新增的 `position_hz` 在同一段里为 16000（burn 结束后），
说明端点时钟正常，问题在调度而不是端点。

修复（1.9.91）：

- 消息通道 32 → **256**（≈3.8 s）；
- 满时**丢这一帧**并落 `audio_frame_dropped dropped_samples=… reason=worker_busy`（每秒最多一条），
  不再返回 `AudioQueueOverflow` 中止会话。

## 1.9.91 真机复验：passed（2026-12-11 09:41）

同一实验（8 线程打满 4 核、豆包、`path=broker_alt`），按住 **28.09 s**：

```
01:41:20  voice_attempt session=43
01:41:29  audio_queue_dropped dropped_samples=38118 kept_samples=32000   ← 每秒一条共 13 条
          position_hz=7499 / 8675 / 5766 / 7421 / 9095 / 7498            ← 端点时钟只有 ~50% 实时
01:41:46  chord_release reason=stream_stopped                             ← 正常松手，不是中止
01:41:48  voice_audio_rate result=full samples=397920 duration_ms=28090
01:41:48  voice_level session=43 reason=stopped frames=1658
```

- `aborted_*` / `queue_overflow` / `audio_frame_dropped` 计数均为 **0**；消息通道 256 深全程没满。
- 代价：本次共丢 181506 样本（≈11.3 s，占 28 s 的 40%）——8 线程满载把端点时钟压到 7.5k/s，
  是极端工况；19:56 现场是 11.9k/s（74%），同等时长只会丢 1–2 s。
- `position_hz` 在这段里首次给出端点时钟的直接读数，机制不再是推断。

已知边界：端点时钟 <50% 实时时，丢最旧只能保证"会话不断"，识别质量必然下降；
若将来需要"宁可断也不残缺"，应改成用户可选项而不是默认。
