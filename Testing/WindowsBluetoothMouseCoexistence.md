# 蓝牙鼠标与遥控器共存验收

本手册用于判定 MX Anywhere 3 蓝牙模式卡住是否已随自动关开蓝牙机制的移除而消失。脚本与步骤是验收方法，未执行的用例标为 `deferred`。

## 环境记录

- 记录应用版本、`source_revision`、Windows build、笔记本蓝牙适配器型号、鼠标模式、遥控器型号（RC001 / RC003）。归档时脱敏设备身份和路径。
- 保留 `%LOCALAPPDATA%\SayAll\Logs\sayall-diagnostic.log` 的故障前后时间段。日志中的 UTC 时间与用户报障的本地时间需换算后对齐。
- 启动日志应有 `ble_recovery_policy mode=retry_only radio_cycle=disabled`。缺失时先确认安装的构建，不能把旧包当新版验收。

## 原场景复测

1. 用蓝牙连接 MX Anywhere 3。保持遥控器已在 SayAll 中连接。记录开始时间。
2. 正常移动和点击鼠标，覆盖原报告的空闲与使用节奏。持续时间至少覆盖原先一次卡住的间隔；若间隔未知，先观察 90 分钟。
3. 出现卡住时，立即记录本地时间和持续时间。先观察指针及点击是否同时失效，再按原反馈的晃动加点击动作确认是否恢复。不要以这一步代替事件日志。
4. 退出 SayAll，确认鼠标是否恢复。再以同一鼠标的 USB 接收器模式运行同样时长作为对照。
5. RC001、RC003 分别执行；每种型号至少验证一次闲置后首按、连续语音、快速按放、断连恢复与睡眠恢复。记录语音会话结果及送达率，不能只看连接成功。

## 日志判读

| 日志或事件 | 可以证明 | 不能证明 |
| --- | --- | --- |
| `radio_cycle=disabled` | 本构建的应用不调用旧自动无线电恢复 | Windows 驱动或其他程序不会重置蓝牙 |
| `conn_params terminal_result=submitted` | Windows 接受参数请求 | 遥控器或鼠标的实际参数已经改变 |
| `conn_params terminal_result=observed` | 读到了遥控器链路的实际参数 | 鼠标链路状态或鼠标卡住原因 |
| `ble_link status=Disconnected` | 遥控器连接状态变化 | 鼠标也已断连 |
| `conn_params ... stale_callback` | 旧连接的迟到事件已被隔离 | 当前鼠标链路异常 |
| `conn_params ... no_active_session` | 同代次回调到达时遥控器会话已不存在 | 回调来自旧连接 |

若新版仍复现，先按故障时刻对齐应用日志与 Windows 蓝牙设备事件，再对连接参数做单变量 A/B。`conn_params` 的数值单位：连接间隔单位为 1.25 ms，链路超时单位为 10 ms，延迟单位为连接事件数。日志不记录鼠标身份或输入报告。

## 多遥控器 HOGP 误入语音优先预设（2027-01-02，A0 语音不稳定）

- **现象**：新款 A3、小米 RC003、旧款 A3 语音满速正常；A0 多次语音只有约 8～9k 样本/秒（`voice_audio_rate degraded`），偶尔出字、偶尔不出或需重试。
- **日志分界（2.0.46 真机会话）**：
  - 启动时 `voice_priority ... hid_count=3` 并 3 次 `apply preset=throughput`；当时这 3 个“BLE HID 设备”其实是**未在应用内连接、但系统 HOGP 仍在线**的遥控器（旧款 A3、A0、小米），不是鼠标键盘。它们与 ATVV 语音共用同一条 BLE 链路，因此被连带切到 `12/0/200`。
  - A0 于 06:20:27 连接时应用日志虽为 `conn_params phase=skipped reason=chromecast_default`，Windows 读回仍是 `12/0/200`；随后 5 次 A0 语音全部 `rate_hz=8258~9607` degraded。
  - 06:23:26 四支遥控器均已在应用内连接后，`voice_priority ... hid_count=0` 触发 3 次 `restore`；A0 实测连接参数回到默认 `12/32/500`，06:24:04 下一次 A0 语音立刻 `rate_hz=14836` full（452 帧 / 9.75s）。
- **根因（第一层）**：`voice_priority::connected_hid_devices` 只按 `remote_target::addresses()` 排除已在应用内连接的遥控器地址；尚未在应用内连接的遥控器 HOGP HID 接口会被当成普通 BLE 键鼠，应用 ThroughputOptimized 预设并污染其语音链路。
- **2.0.47 复测与第二层根因**：排除遥控器 HOGP 后 A0 仍 `rate_hz=7754/6080/7630/7011` degraded，此时 A0 已是默认 `12/32/500`、`voice_priority` 候选为 0；同一时段小米常驻 `12/0/200`。四链路探针复现：
  - 小米 `12/0/200`：A0 206 帧 / 7.59s（约 27 帧/秒、8.7k samples/s）degraded；给 A0 请求 `Balanced` 也只 211 帧。
  - 小米默认 `10/49/500`：其余三支不变，A0 381 帧 / 7.59s（约 50 帧/秒、16k samples/s）full；旧款 A3 同步恢复满速。
  - 结论：**小米持久持有 `ThroughputOptimized` 会在四链路共存时抢走 A0/旧款 A3 的适配器调度**；2.0.46 日志里 Xiaomi 被 restore 回默认 `10/49/500` 后 A0 立刻 14.8k full 也是同一现象。
- **修复**：
  - `connected_hid_devices` 按 Windows BLE 设备名排除全部已知遥控器（`is_supported_remote_name` 或 `remote_model_from_name != Unknown`，覆盖 Chromecast Remote / 小米遥控器 2 / 2 Pro / ARN9，并补 `BluetoothLEDevice.Name` 兜底）；只对真正的非遥控器 BLE 键鼠保留语音优先逻辑。
  - 连接建立阶段不再为任何遥控器持久申请 `ThroughputOptimized`（记录 `conn_params phase=skipped reason=voice_scoped_default`）；Chromecast 始终默认参数；小米在 ATVV 语音开流（`StreamStarted`/`MicrophoneOpened`）期间临时 `request_voice_throughput` 并持有，`StreamStopped`/中止/清理时 `release_voice_throughput` Close 回默认。
- **影响边界**：ChromeCast 语音处理、D2、按键映射不变；小米语音期间仍用 `12/0/200`，空闲用系统默认 `10/49/500`；`SAYALL_BLE_THROUGHPUT=0` 仍可禁用语音期请求做 A/B。新增单测 `voice_priority_skips_all_remote_hid_names`、`voice_throughput_request_is_limited_to_non_chromecast`。
