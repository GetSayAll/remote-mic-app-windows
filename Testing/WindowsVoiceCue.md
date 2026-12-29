# Windows 语音开始/结束提示音（issue #652，2026-12-29）

## 行为定义

- 连接页「语音设备」卡提供「语音提示音」开关（默认**关闭/不勾选**）与音量滑块（0–100%，默认 70%，后端按平方曲线缩放）；两条滑块与「增益」共用同一三列网格、左右边界对齐。旧配置（schema < 9，仅开发期测试包写过该字段）一次性迁移为关闭 + 默认音量。
- 开始音：上行滑音（D5 587 Hz → A5 880 Hz，150 ms，首尾淡出）。
- 结束音：下行滑音（A5 880 Hz → D5 587 Hz，150 ms，首尾淡出）。
- 触发（`crates/sayall-windows/src/voice_cue.rs`，ATVV 事件驱动，`CueMachine` 配对）：
  - 开始：`PipelineOutput::StreamStarted` 且 `audio.begin_session(generation)` 成功之后（真正开始收音且音频输出就绪）。
  - 结束：`PipelineOutput::StreamStopped`（松手）立即响；会话中止（`abort_voice_session`）、连接失效/睡眠重连清理（`invalidate_connection`）与退出清理在语音仍处于进行中时也补结束音；排空完成（`DrainCompleted`）不重复响。
- 输出：系统默认播放端点；默认端点是虚拟声卡（`CABLE Input` / `CABLE-A Input` / `VB-Audio Virtual Cable` 等）时跳过并记 `reason=default_output_virtual_cable`，避免提示音进入 `CABLE Output` 被输入法转写。
- 蓝牙端点（按 `PKEY_Device_EnumeratorName` 识别 `BTHENUM` / `BTHHFENUM`）：播放前加 **350ms 静音预热 + 150ms 静音尾**；2026-12-29 AirPods Pro 实测（播报时间线探针）：无预热或仅 150ms 预热时提示音/流开头被蓝牙唤醒吞掉，250/350/500ms 预热两轮都完整听到；扬声器与有线耳机（`HDAUDIO`/`INTELAUDIO` 等）保持零预热零延迟。日志 `output_kind=bluetooth|speakers|virtual_cable` 与 `preroll_ms` / `tail_ms` 可核对实际路径。
- 播放隔离：独立工作线程（`sayall-voice-cue`）；播放中收到新提示音会截断当前正在播的那一条，队列里尚未播的命令逐条处理、不丢弃（2026-12-29 验收修复：旧实现合并积压时吞掉过一次开始音）；每次开流播放、播完即停流关闭，单条硬预算 3 s；任何失败只记日志（`voice_cue action=play … result=failed/skipped`），不影响语音主链路。

## 自动化

- Rust：`cargo test -p sayall-windows --lib voice_cue`（10 例：上行/下行方向、首尾静音与幅度上限、平方音量曲线与钳制、配对状态机去重/中止、虚拟声卡判定与日志分类、蓝牙端点识别与 350/150ms 预热/尾、预热包裹样本、双声道交织字节布局、队列命令逐条处理不丢弃）；`cargo test -p sayall-core settings`（默认关闭 + 0.7、schema 9 迁移重置旧测试值、越界/NaN 钳制、往返）；`cargo test -p sayall-windows-app voice_cue_settings`（默认关闭落盘、只改单字段、钳制与读回、legacy schema 8 迁移）。
- 前端：`vitest run src/pages/ConnectionPage.test.ts`（新增 `connection page voice cue` 6 例：默认不勾选、读取渲染、开关保存回显、滑块只在 change 保存、滑块失败回退、开关失败回退；英文界面文案无中文残留）；`src/lib/i18n.test.ts`。
- 仿真：`src/runtime-simulation.ts` 新增提示音默认不勾选、开关打开/音量经真实 IPC 落盘与重新进入连接页后的恢复断言。

## 真机验收（deferred）

1. RC001/RC003 各一轮：确认「语音提示音」默认不勾选；勾选后按住语音键说话，开始与松开时分别听到上行/下行短音；连续多句、快速短按（<150 ms）与按住 >10 s 均成对。
2. 取消勾选「语音提示音」后不再响；音量 0% 不再响；拖动音量（如 20%/100%）听感变化明显且不刺耳，重启应用后读数保持。
3. 系统默认播放设备分别为：扬声器（零预热即时）、蓝牙耳机（应能听到，提示音起始约晚 350ms；空闲冷态与播放音乐时都应可靠）、`CABLE Input`（应静音跳过，日志 `reason=default_output_virtual_cable`）。
4. 提示音不污染转写：默认输出设为扬声器时，`CABLE Output` 回录中不应包含提示音（可用 `examples/cable_level_probe.rs` 或输入法上屏核对）。
5. 中止路径：语音中强制断连（遥控器拿远/关蓝牙）、合盖或退出应用，应听到结束音且不重复；日志出现 `voice_cue action=dispatch kind=start/stop result=queued` 与 `voice_cue action=play kind=… result=passed output_kind=…`。
