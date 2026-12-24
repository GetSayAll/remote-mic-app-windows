# Chromecast 语音遥控器（Windows）接入与验证

日期：2026-12-24。设备：Chromecast 语音遥控器（Google，BLE 18D1:9450，名称 `Chromecast Remote`；2A24 型号 `A3` 不参与识别）。

## 协议与传输实测

- **语音**：ATVV v1.0、codec 0x02、interaction 0x03（HTT）、16 kHz、帧长 **160**（现有管道按 GET_CAPS 动态读取）；按下顺序 `04 03 02 <id>` → `08` → `0A…` → 松开 `00 02` → 宿主补 `MIC_CLOSE(精确 id)` 后远端回 `00 00` 关闭确认。**点按开关（对齐 macOS 默认 toggle）**：第一次点按按下即开始识别，松键后宿主立即用精确 stream id 发 `MIC_CLOSE`，等待约 250ms 后发 `MIC_OPEN(0C 01)` 锁存持续流（重试 3 次、每次 0.4s）；远端换流（固件可能仍报 `04 03 02 <新 id>`）后持续推送音频，宿主每 2.5s 用 `MIC_EXTEND(0E 00)` 续期；第二次点按（超过 0.6s 连按防抖）松键结束识别，并分别用精确 id 关闭物理流与宿主持续流。`AUDIO_STOP reason=0x00`（关闭确认）/`0x04`（换流）等非物理松键停流不得结束识别。静默按住 11.6 秒期间音频帧仍连续到达（~50 帧/秒），不会误触 8s 静默看门狗。
- **普通键**：测试主机上 HID Raw Input 收到 0 报文，WinRT 订阅 Google 键服务 `D343BFC5` 收到 0 通知（服务发现范围 0x2C–0x37，但实际按键通知在 handle 0x0029）；BthPort ETW 可完整收到每个按键的 8 字节通知（首字节键码，`0` = 释放），与按键同时出现 ATVV CONTROL 的 `[00 02]`。
- **键码表**（legacy index，与厂商通知首字节同表）：`01 Power / 03 Up / 04 Down / 05 Left / 06 Right / 07 OK / 08 Mute / 0A Home / 0B Back / 0C Volume+ / 0D Volume- / 0E YouTube / 0F Netflix / 11 Input`。音量 +/- 位于遥控器侧面（正面产品照不可见），按键页显示音量卡；2026-12-24 真机补按实测通过：`VolumeUp → F11`、`VolumeDown → F12`（松开成对）。
- **解形态**：8 字节 `[code,0…]`、padded report 1（`01 code 00` / `code 00` / `01 code 00 00 00` / `code 00 00 00`，高位必须为 0）、消费页 `02 u16le`；未知布局计数并节流记 `cast_keys notice=layout_unrecognized`，不猜映射。

## 实现结构

- `crates/sayall-windows/src/chromecast.rs`：纯解码/单键翻转状态机/`is_atvv_control_payload`。
- `bthport_etw.rs`：新增 `CastDiscovery`（Google 键服务 `D343BFC0` 发现）与 `CastNotification`（≤16 字节小通知）；`bthport_etw_relay.rs` 新增 `G`/`N` 记录。
- `sayall-bth-etw-collector`：只对发现过 Google 键服务的连接转发 Chromecast 通知；该连接上的 AB5E 发现/0x0064 报告不再交给 RC003 绑定/D2；剔除 ATVV CONTROL 小通知与 1/7 字节噪声。
- `rc003_etw_pipeline.rs`：按 `ble::active_remote_model()` 在 Chromecast / 小米间切换来源；Chromecast 边沿以 `InputSource::Etw` 进入映射引擎，断连/型号切换补抬起并 `ReleaseSource(Etw)`；Chromecast 激活时 RC003 owner 置 disabled、D2 回退 fail-open。
- `ble.rs` / `chromecast_voice.rs`：Chromecast 语音键默认点按开关（第一次点按锁存持续流、第二次点按结束）；不武装 F5 抑制器；`MIC_OPEN`/`MIC_CLOSE`/`MIC_EXTEND` 只按跟踪到的精确 stream id 或宿主流 0x00 发送，断连/退出/中止成对关闭；普通小米遥控器保持原有按住说话路径。
- 配置/UI：`RemoteModel::Chromecast` 贯通 Rust/IPC/前端；Chromecast 按键使用独立 `button-mappings-chromecast.json`，型号切换自动切换 profile；新增 YouTube/Netflix/输入源按键与 Chromecast 布局/示意图。

## 自动化与真机证据（2026-12-24）

- 自动化 `passed`：`sayall-windows` lib 856 passed / 24 ignored（含 Chromecast 点按锁存状态机与定时/防抖/重试单测）；`sayall-core` 116 passed；collector 10 passed；Tauri 设置隔离测试 passed；前端定向 vitest（ButtonsPage/OnboardingPage/ConnectionPage/bridge/ipc-contract/styles/i18n）passed；`vue-tsc --noEmit`、`vite build` passed。完整前端 `pnpm test` 仅 `ReflectionsPage` 单测在并行负载下超时（单独运行 36/36 passed，与本改动无关）。
- 真机 `passed`（隔离 identifier 的 debug 便携版，`SAYALL_RC003_ETW=1` 进程内 ETW，服务暂停）：预置选中 Chromecast 后自动恢复连接（`cast_keys action=activate`、`bind conn=513`）；12 个普通键逐键 `cast_key edge` → `map_edges` → `map_fire`（Enter/Tab/Up/Down/Left/Right/Home/M/Y/N/I/P）→ `map_inject result=queued`，松开成对；语音 `voice_attempt session=9` → `chord_press result=ok` → `audio_pump` → `chord_release result=ok`，无 `suppressor_stats`、无 `0C`/`0D` GATT 写入；`0E 09`（MIC_EXTEND）正常。
- 真机验证（隔离 debug 便携版，进程内 ETW）：14 个普通键全部逐键 `cast_key edge` → `map_fire`（含音量±）+ 语音会话通过。
- 生产采集器/中继路径真机验证 `passed`：临时替换 SayAllService 目录的 `sayall-bth-etw-collector.exe` 为本次构建并把 `relay.allow` 指向隔离 debug 版（测后完整还原），同一 debug 版以普通权限运行，日志确认 `relay_accept ok`、`bthport_etw_relay result=attached`、`cast_keys notice=discovery` + `bind source=discovery`；14 个普通键（含音量±）与语音（broker_alt）全部通过。期间修复两处问题：RC003 attach 看门狗对 Chromecast 误触发软刷新/重连（现跳过非 RC003 型号）；ATVV 小通知过滤误杀 8 字节 Home/Back（0x0A/0x0B）厂商通知（已按长度区分并补测试）。
- **待验证测试点（Chromecast 点按）**：
  - 点按第一次：松开后 `AUDIO_STOP 0x00` 不得结束会话，日志应出现 `cast_voice ... latch phase=pending` → `cast_voice action=mic_open result=passed` → `cast_voice action=latch phase=granted stream=…`，随后音频持续进入 `audio_pump`。
  - 点按第二次：日志 `cast_voice action=second_tap phase=sustain` → `cast_voice action=stop reason=toggle_second_tap`，并成对 `MIC_CLOSE` 物理流与宿主流精确 id，`chord_release` 成对。
  - **语音时长上限**：点按锁存后分别保持 **15 秒、60 秒**再第二次点按结束；确认持续流不提前中断（`MIC_EXTEND` 每 2.5s 续期）、采样连续、`voice_level` 的时长/样本与按键时长一致；记录第三方工具或远端是否存在更短上限。
- **NSIS 安装包/正式安装流程未构建安装，端到端复验 `deferred`**；HID 流主机上的 D2 抑制/原生回注、RC001/RC003 真机回归仍 `deferred`。
