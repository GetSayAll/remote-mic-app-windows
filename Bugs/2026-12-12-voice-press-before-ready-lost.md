# 唤醒后第一次按语音键没反应（那一下落在语音通道就绪之前）

- 发现日期：2026-12-12
- 状态：部分修复（提示已加，自动化 passed；「第一次按键就出字」受协议限制 **deferred**）
- 影响范围：1.9.99，Windows 10 19041，RC001；睡眠 38.5 分钟后唤醒
- 功能点：睡眠恢复重连、ATVV 语音通道建立、连接页就绪文案
- 现象：唤醒后按语音键，界面长时间无变化；连按数次后恢复。用户原话：
  「这次按了好几次语音键才连上，还没有之前的体验好」。
- 正常预期：第一次按键就该有明确结果（要么开始说话，要么告诉用户已经就绪）。

## 证据（应用诊断日志，UTC；本地 +8）

```text
13:57:16.255 唤醒（睡眠 12:30:08 → 13:57:16，87 分钟）
13:57:16–13:57:30  连续 12 轮 target_absent_gate（900 ms 扫描/轮），目标 0 条广告
13:57:31.728 ble_adv reason=target_seen（遥控器出现）
13:57:31.884 raw_input device_change action=device_arrived（HID 接口就绪）
13:57:32.737 ble_service_path phase=service_ready
13:57:32.847 suppressor_ask dir=down swallow=1 link_guard=1 session=0   ← 用户按语音键
13:57:32.981 voice_key_etw seen=down
13:57:32.998 suppressor_ask dir=up   （短按 150 ms）
13:57:33.163 subscribe_audio 完成                                        ← TX 订阅才生效
13:57:34.122 ble_connect phase=completed passed（capabilities 就绪）
13:57:34.127 voice_f5_guard active=false
13:58:35.934 chord_press session=83                                      ← 一分钟后再按才成功
```

## 根因

一次按键要变成语音，需要三件事同时成立：链路、TX 订阅、capabilities。而这三件
在唤醒后按固定顺序完成，用户按键落在哪一段就丢在哪一段：

1. **按下时刻早于 TX 订阅**（本次 32.847 vs 33.163）：遥控器发的 `MIC_OPEN`
   我们还没订阅，直接错过。
2. **订阅之后、capabilities 之前**：`PipelineOutput::MicrophoneOpenRequested`
   在 `capabilities()` 为 `None` 时直接 `return`，同样丢。
3. `MIC_OPEN` 是**遥控器 → 主机**的请求（主机只能回 `MIC_OPEN` 回执，见
   `request_microphone_open`），不是双向命令 —— 所以链路建好后**无法补发**，
   那一下的声音永远拿不到。

换言之：**用语音键唤醒遥控器时，这一按在物理上不可能同时产生语音**。这不是
应用漏处理，而是「按键发生时音频通道还不存在」。

## 修复

1. **不再沉默**（本次）：链路就绪时若 4 秒内见过真实语音键，快照置
   `voicePressReadyHint`，连接页把「已就绪」改成
   「刚才那一下没赶上连接建立，现在已经就绪，再按一次语音键即可。」
   语音会话真正开始或下一次尝试时清零。
2. **恢复链不再跳过开连接门**（2026-12-12 18:26 现场）：这支遥控器的唤醒路径是
   **静默重连**（全程零广告，`device_arrived` 先到），扫描看不见；旧逻辑在缺席时
   跳过开门，唤醒后前约 40 秒没有任何连接请求在等它。改为 `resumed_from_sleep`
   一律不跳过，广播只用来「提前」、不用来「否决」。

## 验证

- `cargo test -p sayall-windows --lib` → **passed**（779 passed，新增
  `resume_never_skips_the_absent_gate`）。
- `cargo test -p sayall-windows --test ipc_contract` → **passed**。
- 前端 `vitest run`（71 项）与 `vue-tsc --noEmit` → **passed**。
- 真机：第一次按键仍只会唤醒；预期第二次按键立即可用，且首次唤醒后界面直接
  提示「再按一次」→ **deferred**，需下一次睡眠验证。

## 已知边界

- 按住不放跨过就绪窗口时，部分样本能起会话（08:05 现场第三次按住即成功）；
  但本次是 150 ms 短按，落在就绪前 1.3 秒，无法救回。
- 若遥控器醒来时就已广播（13:57:31 这类），扫描可在 1 秒内接住，不受本文影响。

## 2026-12-13 00:39 复现（1.10.0，睡 115 分钟）：第三次按才出字

```text
16:39:03.345 唤醒；attempt 0 直接开门（跳门判据生效，全程无 skipped）
16:39:14.044 attempt 0 失败 gatt_unreachable（空等 10.7 秒，目标还没出现）
16:39:16.061 attempt 1；16:39:17.360 device_arrived；19.046 建链
16:39:19.513 按下 → link_guard=1 session=0（吞）
16:39:20.037 按住 → armed=1 → latch_only=1（吞）
16:39:20.593 ready（arrival→ready = 3.2 秒）
16:39:22.288 遥控器自发 0x04 STREAM_START → session 84 成功
```

两次按键都落在 `arrival→ready` 的 3.2 秒里；建立期守卫吞下按下沿后，按住锁存会把
整段按住一起吞（防粘键）。界面在这段时间没有任何变化，用户只能反复按。

### 追加修复（1.10.1）

- `key_suppressor::voice_press_swallowed_within(window)`：暴露「最近是否吞过语音键
  按下沿」，只读，不改裁决。
- `connection_snapshot()` 读取时叠加：最近 2 秒吞过按下沿 → `voicePressReadyHint=true`。
  不改持久状态，只影响返回给界面的副本。
- 连接页连接快照轮询 1000ms → **250ms**（音频快照仍 1s）；提示分两句：
  未就绪「正在连接，刚才按下的那一下没赶上；稍等一下再按语音键。」、
  已就绪「刚才那一下没赶上连接建立，现在已经就绪，再按一次语音键即可。」

### 未做，且为何

「恢复链短开门」被放弃：16:39 实测 attempt 0 的 10.7 秒里目标尚未出现，真正接住
目标的是 attempt 1（17.36 出现 → 19.05 建链），缩短 attempt 0 不会更早。
改动最大的那条没有可验证收益，不做。
