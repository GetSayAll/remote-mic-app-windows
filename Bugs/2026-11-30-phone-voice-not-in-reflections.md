# 手机遥控语音没有进入回眸

- 时间：2026-11-30
- 状态：代码与自动化验证完成；真实 iPhone / 微信小程序语音捕获与原始录音待真机验收
- 影响范围：回眸（文字与原始录音）；实体遥控器路径不变
- 功能点：iOS App、微信小程序经手机遥控通道按住说话

## 现象

用户在 Windows 端通过 iOS App 连接后按住说话，语音能在目标输入框正常上屏，但回眸页没有新增记录。同一时段用实体遥控器说话，回眸能正常记录。

## 现场证据

Windows 诊断日志（安装包 `1.9.12`，源码 `6f0116d`，私有组件 `00237284`）：

- `2026-11-30T03:58:46.275Z chord_press result=skipped source=phone session=3 reason=virtual_hid_unavailable tool=imea`：输入法 A路径按预期失败。
- `2026-11-30T03:58:59.991Z chord_press result=ok source=phone session=4 gap_ms=80`：切到指定输入法 B后手机语音成功。
- `2026-11-30T04:01:11.165Z chord_press result=ok source=phone session=5 gap_ms=80`：再次手机语音成功。
- 这两段手机语音期间没有 `transcript_capture action=baseline|finish|save`。
- `2026-11-30T04:01:50.593Z voice_attempt session=106` 之后出现 `transcript_capture action=baseline`、`finish`、`save`；那是实体遥控器语音。
- 回眸归档 `transcripts/v1/DimAgent-c72031d1ca66a99f/2026-11-30.json` 中所有记录的 `source` 都是 `bluetooth_remote`。

## 根因

`sayall-windows` 的回眸捕获是独立状态机 `TranscriptCaptureRuntime`，由实体遥控器的 BLE 事件驱动：

- `MicrophoneOpenRequested` → `begin_pending`（注入前取基线）
- `StreamStarted` → `bind_session` + `start_audio_recording`
- 每帧音频 → `append_audio`
- `StreamStopped` → `finish_session` + `finish_audio`

手机遥控复用 `phone_voice::press/release` 注入语音键和打开音频会话，但这条路径完全没有调用捕获状态机。结果：

- 没有基线，就不会观察目标输入框；
- 没有会话号，不会形成回眸记录；
- 没有录音写入；
- 只有实体遥控器路径会出现在回眸。

这不是 UIA 读不到文字，也不是输入法没有上屏：同一输入法、同一前台应用下实体遥控器可以记录。

## 修复

- `TranscriptCaptureRuntime` 增加按来源开始捕获：`begin_pending_with_source`；`CapturedTranscript` 使用会话自己的来源，不再固定成 `bluetooth_remote`。
- `sayall-core::TranscriptSource` 增加 `PhoneRemote`（`phone_remote`），旧数据仍按 `unknown` / `bluetooth_remote` 读取。
- `PhoneVoiceAccess` 新增 `begin_transcript` / `bind_transcript` / `append_transcript_audio` / `finish_transcript`，与手机语音会话成对调用：
  - 注入语音键之前取基线；
  - 注入成功后绑定会话号，并按「回眸 + 保存原始录音」开关开始 WAV；
  - 手机 PCM 帧进入原始录音；
  - 松手后结束文字稳定窗口与录音。
- 私有 `hook.rs` 在 `start_voice_output` 前开始捕获，在 `stop_voice_output` 收尾；按键或音频失败不会形成记录。
- iOS App 与微信小程序共用该下游，所以两条手机通道一起生效。

## 验证

已执行：

- `cargo test -p sayall-core --lib transcripts`：17 passed。
- `cargo test -p sayall-windows --lib phone_voice::tests`：5 passed，含 `phone_voice_writes_a_phone_remote_transcript`。
- `cargo test -p sayall-windows --lib transcript_capture::tests`：14 passed，含 `keeps_the_phone_remote_source_for_phone_voice_sessions`。
- Rust 全量 `cargo test -p sayall-windows --lib`：702 passed / 25 ignored。
- `cargo test -p sayall-windows-remote --lib`：118 passed。
- 前端全量 `vitest run`：804 passed / 10 skipped；`vue-tsc --noEmit` passed。
- 手工组合公开宿主 + 私有组件后 `cargo check -p sayall-windows-app`：passed。
- `cargo fmt --all -- --check`：passed。

未执行（`deferred`）：

- 真实 iPhone / 微信小程序按住说话 → 回眸文字记录、原始录音、仅录音条目。
- 真实 UIA 目标（微信 4.x 等不暴露文本的应用）仍需按既有回眸口径静默跳过。
- 断连、松手前取消、连续语音、回眸开关中途关闭的真机行为。

## 边界

- 不改变实体遥控器捕获口径。
- 不保存输入框全文、窗口标题、URL 或音频以外的设备身份。
- 手机语音与实体遥控器同时按住仍不支持；音频会话本来只允许一个持有者。
