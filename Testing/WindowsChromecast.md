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
- 双模式与交互：语音输入页「语音键模式」支持 `toggle`（默认：第一次点按锁存、第二次点按结束）与 `hold`（按住说话、松开结束）；设置持久化，语音会话中拒绝切换；向导第⑥步按 Chromecast 当前模式切换点按/按住文案。按键页透明遥控器图不再拦截卡片点击，按下高亮合并为单层橙色边框/浅橙底；型号切换加载映射带序列号避免异步串档。

## 代码评审修复（2026-12-24）

- 小米 RC001/RC003：`request_microphone_close` 恢复原有总是发送 `MIC_CLOSE` 的语义（此前 Chromecast 的 `host_microphone_opened` 条件误伤了报告层直接 `0x04` 的 RC003 路径）；collector Chromecast 路由改为先于目标过滤观察并在新 `ConnectionComplete` 清除句柄复用残留，避免误吞后来连上的小米发现/报告；ETW 管线在 Chromecast 未激活时不再因其它 BLE 小通知跳过 owner/D2 状态更新，退出时仅在 Chromecast 激活过才释放 ETW 来源。
- 映射配置隔离：profile 切换读盘失败回落空映射而不是保留旧型号映射；保存/重置/个性化配置导入导出/组合动作删除与引用检查按当前激活 profile 处理（删除组合动作同时清理两份 profile，未激活 Chromecast 配置损坏不阻断小米）；Mac 个性化配置导入补齐 YouTube/Netflix/输入源按键；Android/iOS 手机/小程序共用按键标题读取路径未改接口与协议。
- 语音行为：Chromecast `MIC_OPEN` 成功写下即记录宿主流 0x00，断连/超时/中止在远端回 `AUDIO_START` 前也能按精确 id 关闭；中继截断通知保留 `expected_value_len` 供诊断。
- 自动化 `passed`：`cargo fmt --all -- --check`；`sayall-windows` lib 859 passed / 24 ignored；`sayall-core` 117 passed；`sayall-bth-etw-collector` 10 passed；`sayall-windows-app` lib 255 passed / 2 ignored；前端 `pnpm test` 1019 passed、`pnpm build` passed；`cargo check --workspace` 与 `cargo check -p sayall-windows-app --features runtime-simulation` passed。真机复验（按住模式、点击/高亮、onboarding 文案、小米回归）`deferred`。

## 自动化与真机证据（2026-12-24）

- 自动化 `passed`：`sayall-windows` lib 856 passed / 24 ignored（含 Chromecast 点按锁存状态机与定时/防抖/重试单测）；`sayall-core` 116 passed；collector 10 passed；Tauri 设置隔离测试 passed；前端定向 vitest（ButtonsPage/OnboardingPage/ConnectionPage/bridge/ipc-contract/styles/i18n）passed；`vue-tsc --noEmit`、`vite build` passed。完整前端 `pnpm test` 仅 `ReflectionsPage` 单测在并行负载下超时（单独运行 36/36 passed，与本改动无关）。
- 真机 `passed`（隔离 identifier 的 debug 便携版，`SAYALL_RC003_ETW=1` 进程内 ETW，服务暂停）：预置选中 Chromecast 后自动恢复连接（`cast_keys action=activate`、`bind conn=513`）；12 个普通键逐键 `cast_key edge` → `map_edges` → `map_fire`（Enter/Tab/Up/Down/Left/Right/Home/M/Y/N/I/P）→ `map_inject result=queued`，松开成对；语音 `voice_attempt session=9` → `chord_press result=ok` → `audio_pump` → `chord_release result=ok`，无 `suppressor_stats`、无 `0C`/`0D` GATT 写入；`0E 09`（MIC_EXTEND）正常。
- 真机验证（隔离 debug 便携版，进程内 ETW）：14 个普通键全部逐键 `cast_key edge` → `map_fire`（含音量±）+ 语音会话通过。
- 生产采集器/中继路径真机验证 `passed`：临时替换 SayAllService 目录的 `sayall-bth-etw-collector.exe` 为本次构建并把 `relay.allow` 指向隔离 debug 版（测后完整还原），同一 debug 版以普通权限运行，日志确认 `relay_accept ok`、`bthport_etw_relay result=attached`、`cast_keys notice=discovery` + `bind source=discovery`；14 个普通键（含音量±）与语音（broker_alt）全部通过。期间修复两处问题：RC003 attach 看门狗对 Chromecast 误触发软刷新/重连（现跳过非 RC003 型号）；ATVV 小通知过滤误杀 8 字节 Home/Back（0x0A/0x0B）厂商通知（已按长度区分并补测试）。
- **点按开关与语音时长真机验证 `passed`（2026-12-24，隔离 debug 版构建 `be0bfd68` + 服务虚拟 HID 中继 `broker_alt`，用户确认语音条出现并输入成功）**：
  - 根因修复：① 旧实现没有点按锁存（松键即结束），新增 `chromecast_voice.rs` 实现第一次点按锁存持续流、第二次点按结束；② `MIC_CLOSE` 后遥控器的 `AUDIO_STOP reason=0x00` 关闭确认曾被误判为异常停流（30ms 收尾），现仅物理松键 `reason=0x02` 改变点按状态，`0x00/0x04/0x08` 等非物理停流一律忽略。
  - 第一次点按：`cast_voice action=latch phase=pending` → `mic_open result=passed`（`0C 01`）→ `latch phase=granted stream=0`，随后 `audio_pump` 持续；第二次点按：`second_tap phase=sustain` → `stop reason=toggle_second_tap`，物理流与宿主流按精确 id 成对 `MIC_CLOSE`，`chord_press/chord_release` 走 `broker_alt` 成对。
  - **快速会话**：`11:10:06.3 → 11:10:17.2`，`voice_level samples=166720`（约 10.4s），正常收尾。
  - **长时会话（覆盖 15s / 60s 上限）**：`11:10:22.334 → 11:12:11.132`，`voice_level samples=1,738,560`（约 **108.66s@16k**，从首次点按到第二次点按约 110s）；期间 `MIC_EXTEND 0E 00` 每 2.5s 成功续期共 **43 次**，音频连续、无中途断开、无 15s/60s 截断；结束关流与快捷键释放成对。
  - 结论：应用侧无 15s/60s 语音时长上限；唯一自动收尾为 8s 无音频帧静默看门狗，实测长时间持续推帧不触发。
- **NSIS 安装包/正式安装流程**：修复前 2.0.10 包已安装并验证 14 键与基础连接；含点按修复的 2.0.10 本地包已构建（SHA-256 `02f5d6c2…`），本机因并行会话安装 2.0.11 触发降级守卫未覆盖安装，修复后在安装版上的端到端复验 `deferred`；HID 流主机上的 D2 抑制/原生回注、RC001/RC003 真机回归仍 `deferred`。

## 新款 A3 / FW 26.5 补充（2026-12-28）

- **身份/协议差异**：本机新款为 `Chromecast Remote`，A3 / FW 26.5 / SW 26.5-GLOBAL / HW CR PVT/MP、HID 0x0110；GATT 11 个服务（多出 HOGP HID 0x1812）。`CAPS_RESP` 为 10 字节 `0B 01 00 02 03 00 F0 01 00 1A`（frame=240，高半字节优先 ADPCM 16 kHz）；`D343BFC5` 等 Google vendor 特征为 WriteWithoutResponse，不能作为按键通知来源；按住说话固件约 15s 硬上限（`00 02` 收流，`MIC_EXTEND` 无效），点按/主机 `MIC_OPEN(0C 01)` 捕获模式可长流（回复 `04 03 02 <id>`）。
- **普通键统一 ETW**：新款不再使用 Raw Input 解码（已移除 `raw_input_windows` 的 Chromecast 分支）。意图管道握手升级为 v3：`d2=<D2 改绑目标/空>` 与 `cast=<Chromecast 连接过滤目标/空>`；采集器按 `cast=` 地址用 `ConnectionComplete` 标记目标 Chromecast 连接，并转发该连接上 ≤16 字节的 ATT 通知（A3 HOGP HID 消费页 3 字节报告 `01 <code> 00`）；`CastDiscovery`/旧 A0 8 字节厂商通知路径保留；应用管线按目标地址 `ConnectionComplete` 或首个通知绑定，`CastKeyTracker` 统一解码派发 `InputSource::Etw`。A3 主页键实测会在 ~16ms 内发两组按下/松开，`CastKeyTracker` 增加 60ms 同键防抖合并为单次动作。
- **语音流**：`audio_epoch` 在切流（`SustainedSecondPress`/`DuplicatePhysical`/`HostStreamGranted`）、正常停流和中止时递增，工作线程丢弃旧代次迟到音频包，避免旧流破坏新流 ADPCM 状态；`atvv_audio_notify` 记录回调通知数/字节数/末帧年龄用于区分“回调未收到/被限流”与“处理丢弃”。A3 音频通知为 240 字节（>16），不进入 ETW 转发通道；`is_atvv_control_payload` 把 10 字节 `0x0B` CAPS 识别为控制通知。
- **验证边界**：自动化 `passed`（`sayall-windows` 900 passed / 24 ignored，collector 11 passed；含意图 v3 解析、cast 目标路由与 60ms 防抖单测）；真机安装版 ETW 绑定/14 键（含音量−）/旧 A0 回归与 A3 长语音/点按 `deferred`。外部协议参考见 `ATTRIBUTION.md`。
- **2.0.16 安装版真机日志定位（2026-12-29）**：
  - 普通键无响应根因：Windows HOGP 让 A3 的 LE 链路常驻，升级/重启服务或应用后采集器没有看到该连接的 `ConnectionComplete`，`by_connection` 为空导致所有 `CastNotification` 被丢弃（应用日志只有 `cast_keys action=activate`，无 `bind`）。修复：`cast_target` 已声明且连接没有地址映射时，采集器仅兜底放行 A3 报告形态 `[0x01, code, 0x00]`（按下/松开）的小通知，应用走既有 `cast_keys action=bind source=first_notification`；已知地址不匹配的连接与其它形态/截断通知仍丢弃。自动化覆盖 `cast_routing_falls_back_for_unmapped_a3_hid_reports`。
  - 语音无输出根因：A3 物理松键时遥控器已上报 `AUDIO_STOP 00 02`，应用随后又对物理流补发 `MIC_CLOSE`，并且第二次物理按下（HTT 流进行中）时锁存定时器补发 `MIC_OPEN`，导致后续捕获流无音频（`atvv_audio_notify callback_count` 只有 67/25 帧）。修复（仅 frame_size=240 的 A3 固件）：物理流已由遥控器结束时不补发 `MIC_CLOSE`；物理手势进行中延后 `MIC_OPEN` 锁存写入；宿主捕获流结束时仍按精确 id 关闭。探针对照：A3 `MIC_OPEN 0C 01` 捕获流约 33fps/240B（GET_CAPS、throughput 连接参数、`MIC_EXTEND 0E` 均不影响）；物理 HTT 流按人声门控只推人声帧，静默期为 0 帧属固件正常行为。
  - 2.0.17 安装版上的 A3 普通键/语音与旧 A0 回归真机复验 `deferred`。
  - **2.0.18 真机按键与原生抑制（2026-12-29）**：A3 HOGP 通知值实测为不带 Report ID 的 2 字节 `[code, 00]`（Windows Raw Input 才补成 `[01, code, 00]`），采集器兜底已兼容 2–5 字节解码器认可布局，按键恢复（方向/返回/音量+/静音/OK/YouTube/Netflix/Power 均 `cast_key edge → map_edges`）。A3 的 HID 消费页同时会让 Windows 生成原生 VK（Home→`0xAC` Browser Home、Back→`0xA6`、方向→`0x25-0x28`、静音/音量→`0xAD-0xAF`），造成“映射 + 原生”双发（主页会同时触发原生 Browser Home）。修复：Raw Input 收到 A3 `[01 code 00]` 报告时按映射短暂武装对应原生 VK，key_host 门控钩子只吞掉命中武装的原生边沿（配对防粘键；物理键盘同名键仍透传；`active_remote_model` 非 Chromecast 不启用）。真机复验页面交互与 `VolumeDown` 是否上报 `deferred`。
  - **2.0.21 收尾（2026-12-29）**：Windows 把 A3 HID 消费键转出的原生 VK 标为 `LLKHF_INJECTED`，旧门控对注入事件一律放行导致主页仍双发；2.0.21 为本应用 SendInput 注入加 `dwExtraInfo` 标记并扩展 key_host `kind=gate ... extra=` 协议，门控放行自家注入、对 A3 注入型原生键执行吞键。用户确认主页恢复单响应。音量−：受控测试 Raw HID 17 次、映射 17 次、系统音量实际变化 17 次（1:1）；用户退出无线麦后仍“重按才行、轻按/快按无反应”，判定为遥控器音量− 侧键硬件/固件接触问题，非软件吞键。全新机器未重启时 BthPort ETW 脱敏对 Chromecast onboarding 的影响仍为已知 `deferred` 重启边界（ETW 单源下不因原生吞键引入）。

## 向导连接入口（2026-12-26，对齐 Mac）

- 参考 Mac 远端 `HD838A/remote-mic-app` `origin/main` `64924ffc`：`OnboardingFlow.swift`（控制来源列表含 `.chromecastRemote`）、`OnboardingView.swift`（`physicalRemotePairingGuide` 的 Chromecast 首次配对指引）、`BridgeAppModel.swift`（连接后对应 control source 与自动连接）。仅参考行为与文案结构，未复制 Swift 代码。
- Windows 入口：设置页「重新运行向导」或首次启动向导 →「选择控制设备」→ 第三张卡「Chromecast 语音遥控器」（副标题：支持按住说话或按一次说话）→ 继续进入「连接遥控器」。
- 连接页行为：显示「首次连接 Chromecast 语音遥控器」专属 4 步（准备遥控器 → 打开 Windows 蓝牙设置 → 同时长按「返回」+「主页」选择 `Chromecast Remote` → 返回扫描/连接）与独立重置指引；扫描按所选型号只列 Chromecast（型号未知记录保留），无配对或全部被过滤时给 Chromecast 专属提示；未连接且只有一个 Chromecast 候选时自动连接（不要求 Raw Input HID 在位）。运行中已连接 Chromecast、尚未显式选择来源时，控制设备页自动预选 Chromecast。
- 小米隔离：选择小米 2 / 2 Pro 时仍显示原 5 步小米配对流程与小米文案，不出现 Chromecast 步骤；私有扩展移动端入口仍排在三个内置遥控器之后。
- 验证：前端全量 `pnpm test` 68 文件 1090 passed；`vue-tsc --noEmit`、`vite build`、`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` 均通过；浏览器预览（Vite + Chrome 无头 1066×800）走查控制设备页 Chromecast 卡片与 Chromecast 连接页，截图确认文字/配对步骤/设备行/右栏真机图显示正常。安装版真机全流程（真实蓝牙配对 → 自动连接 → 语音）`deferred`。

## A3 / FW 26.0 遥控器配对恢复：Windows「驱动程序错误」（2026-12-31）

- **现象**：A3 / FW 26.0 的 `Chromecast Remote` 在 Windows 11 配对后，蓝牙设置里显示「驱动程序错误」；对应 HOGP 子设备（`00001812`）为 `CM_PROB_FAILED_START`（Code 10，`0xC00000E5`）。此时没有 HID/Raw Input/原生 VK 输出，BthPort ETW 也收不到按键通知（Windows HOGP 未完成订阅）；但 ATVV 语音仍能连接，`GET_CAPS` 正常返回 10 字节（frame=240），只有普通键不可用。仅删除/重配 Windows 侧设备、重启 HOGP 设备或重启电脑都不能恢复。
- **原因**：遥控器端残留旧配对导致 BLE 认证无法建立（HOGP 启动阶段 ATT 返回 `0x05 Insufficient Authentication`，随后 HCI `Authentication Failure`），Windows HOGP 驱动启动失败。
- **真机验证有效的恢复步骤**（用户确认执行后 Windows 不再报驱动错误，HOGP 子设备与「符合 HID 标准的用户控制设备」正常出现）：
  1. 取出两节电池，等 5 分钟。
  2. 按住遥控器的「主页」键不放，同时装回电池，继续按住「主页」直到指示灯开始闪烁（清除遥控器端旧配对）。
  3. 在 Windows 设置里删除 `Chromecast Remote`；然后遥控器同时长按「返回」+「主页」约 3 秒重新进入配对，Windows 添加设备选 `Chromecast Remote`；配对中和完成后多按几下方向键/OK 保持唤醒。

## A3 / FW 26.0（G9N9N V4a，1 字节短报告）按键与语音增益（2026-12-31）

- **身份**：`Chromecast Remote`，Model `A3` / FW 26.0 / SW 26.0 / HW `CR PVT/MP`，PnP `18D1:9450` HID `0x0110`；与旧款 A3（FW 26.5）同型号不同固件批次。
- **普通键**：HOGP 恢复后 Raw Input 仍无报告、LL 钩子无原生 VK（Windows 因描述符声明 3B 与实际 1B 短包不匹配未上送）；BthPort ETW 实测通知在 `handle=0x0046` 为 1 字节短包：按下 `03/04/05/06/07/0B/0A/0C/0D/08/0E/0F/11`（上/下/左/右/OK/返回/主页/音量+/音量−/静音/YouTube/Netflix/输入源，`01` 电源同表），松开 `00`；该批次无原生 VK，不需要原生键抑制。实现：`chromecast.rs` 解码 1 字节 `[code]` 并新增 `is_ambiguous_atvv_key_payload([0x08])`；`[0x08]` 与 ATVV `MicrophoneOpenRequested` 同形，ETW 管线按属性句柄角色记录 `key_report_handle`，未知句柄上的 `[0x08]` 先跳过不标角色，确认按键句柄后才按静音处理（`[0x00, 0x00]` 不用于标按键句柄）；采集器放行已认可 1 字节键码（含 `[0x08]`，拒绝电池等 1 字节噪声），未映射目标兜底扩为 1–5 字节。
- **语音**：`GET_CAPS` = `0B 01 00 02 03 00 F0 01 00 1A`（240 字节帧，与 26.5 一致）；物理短按直接发 `04 03 02 <id>` 后推 240 字节音频、松键 `00 02`，与现有 ATVV 管线兼容。
- **低灵敏度麦克风增益**：FW 26.0 新批次原始底噪约 -50 dBFS（旧款 A3 热麦约 -20 dBFS 且带 33 Hz 嗡声，首帧 rms 约 4000–7700，新批次首帧约 260）；同一 12 dB 用户增益下电平过低（实测 `voice_level peak -29 / rms -48 dBFS`，语音工具几乎收不到）。A3 240B 帧按首帧原始 rms <1500 判为低灵敏度批次，使用 `用户增益 +12 dB` 并封顶 24 dB（当前 12 dB 设置实际 24 dB）；旧款热麦保持用户增益不变。
- **自动化 `passed`**：`cargo fmt --all -- --check`；`cargo test -p sayall-core -p sayall-bth-etw-collector -p sayall-windows --lib`（`sayall-core` 121、collector 12、`sayall-windows` 913 passed / 26 ignored）、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`；新增 `decodes_single_byte_a3_fw26_short_reports`、`tracker_handles_single_byte_press_release_pairs`、`cast_notification_classification_handles_short_reports_and_atvv_ambiguity`、`a3_quiet_fw26_frames_boost_but_hot_microphone_keeps_user_gain` 与采集器 1 字节路由用例。真机 ETW payload 抓包 `passed`；同一套 Chromecast 修正在 2.0.23 本地包（基于多遥控器基底）真机确认按键与语音出字正常；本分支独立本地包与旧款 A0 / RC001 / RC003 真机回归 `deferred`。


## 旧款 A3 语音稀疏/收尾多按（2027-01-02，2.0.45 → 2.0.46 真机与探针定位）

- **症状**：旧款 A3（热麦 240B 批次）语音 6~7 帧/秒（`voice_audio_rate degraded ~3000Hz`），说完整句不上屏；按一次后语音条不随松键收起，常需再补按；A0/新款 A3 正常。
- **2.0.44 的旧判断已证伪**：当时把 6~7 帧/秒归因于物理流未按精确 id 关闭，并据此在 2.0.45 移除 240B 物理关闭豁免；2.0.45 真机日志显示精确 `MIC_CLOSE(stream=0x21/0x36)` 已发送成功，旧款 A3 仍 `rate_hz=3087/3111`。精确 `MIC_CLOSE` 仍保留（对齐 Mac 状态机、避免收尾多按），但不是帧率根因。
- **决定性 A/B（2.0.45 诊断包，应用内合成开流，不按实体键）**：
  - 旧款 A3 在 `05:06:15.274` 开流；前约 0.4 秒连接参数仍是默认 `10/79/1000`，音频泵 `position_ms=170`（经过 183ms，接近满速）；`05:06:15.669` Windows 发出实际参数变更事件 `conn_params source=changed interval=12 latency=0 timeout=200 dev=6785aab5` 后，随后每秒 `position_ms` 仅增加 180~210ms（约 6.6 帧/秒）。全程 69 回调/9.6s、`rate_hz=3447`。
  - 同包同流程 A0（`03ffc2f0`）439 回调 / 9.65s、`rate_hz=14527` 满速；新款 A3（`946345d5`）在默认参数 `16/10/1000` 下探针 255 回调 / 7.9s 满速；旧款 A3 默认参数探针 233~266 回调 / 8s 满速。
  - 独立探针排除：四台遥控器同时在线且全部 `12/0/200`、150 秒空闲订阅、GET_CAPS、电量/型号读取均不导致掉速；只有应用持久的 ThroughputOptimized 偏好实际落地后旧款 A3 掉速。
- **根因**：Windows 把连接建立时申请的 `ThroughputOptimized` 实际应用为 `12/0/200`（15ms / latency 0）后，旧款 A3 固件把音频通知压到约 6.6 帧/秒；新款 A3/A0 不受影响。Mac 端（CoreBluetooth）从不请求该偏好，默认参数即可满速；Windows 此前对所有遥控器统一请求该参数。
- **修复**：Chromecast 保持设备默认连接参数（日志 `conn_params phase=skipped reason=policy_managed`），避免旧款 A3 在 `12/0/200` 下掉到约 6.6 帧/秒；小米 RC001/RC003 由跨设备策略常驻持有 `ThroughputOptimized`（`RemoteThroughputPolicy`），仅在任一 Chromecast 语音（物理按下到停流）期间释放、结束后立即重新申请，避免常驻 `12/0/200` 与 Chromecast 语音同时抢适配器调度（详情与探针证据见 `WindowsBluetoothMouseCoexistence.md`）。`chromecast_voice` 状态机与物理流精确关闭逻辑不变。

## 新款 A3 结束语音条偶尔要按多次（2027-01-02，2.0.49 真机日志）

- **现象**：新款 A3 结束语音输入时偶尔按一次语音键停不掉语音条，需要再按。2.0.49 日志两次（08:20:30、08:22:08~12）：停止按压后远端音频立即停止，但 `AUDIO_STOP(00 02)` 通知未收到（`voice_session action=abort reason=audio_stall ... note=stop_not_received`），旧 8 秒看门狗才收尾；期间 `DuplicatePhysical` 分支还会重置 `last_voice_audio_at`，反复按会继续延长语音条。
- **对照参考实现（2027-01-02）**：
  - Mac 端 SayAll（`ChromecastAudioClient` / `BridgeAppModel`）与 Remote Buddy 都在「音频排空完成后」才松开按住说话快捷键，Remote Buddy 还在松键前追加约 160ms 尾静音，避免说完立刻结束时输入法截尾或改走剪贴板。
  - Remote Buddy 的音频静默看门狗默认 **2 秒**（Mac/Windows 同值）；触发后走正常停流（发送 MIC_CLOSE、结束会话），不是失败式中止；其 G9N9N/A3 智能切换模式在第二次按下 `AUDIO_START(0x03)` 时直接进入关闭流程，不依赖 `AUDIO_STOP`。
  - Mac 端与 Remote Buddy 均不申请 Windows 的 `ThroughputOptimized` 连接参数，因此没有 Windows 专属的四链路抢占问题；Windows 仍由 `RemoteThroughputPolicy` 处理。
- **修复**：
  - `voice_audio_stall_timeout` 按模型分流：Chromecast 进入流式后首帧前 1.8s、收到过音频后 1.0s 无音频即触发；**点按锁存等待期（`has_pending_latch`）宽限 2.0s**——2.0.50 真机旧款 A3 首按后约 1.3s 才收到锁存确认（`[04 03 02 56]`），1s 超时会在协商完成前误收尾，2s 宽限与 Remote Buddy 默认值一致；`DuplicatePhysical` 不再重置 `last_voice_audio_at`；小米/其他型号保持 8s 窗口。
  - 静默超时不再走失败式 abort：`ChromecastVoiceRuntime::prepare_silence_stop` 合成合法物理松键，`handle_control(&[0x00, 0x02])` 走正常 Stop 收尾（精确关流、释放按键、回眸存档、正常 `voice_stopped`），对齐 Remote Buddy 的「看门狗触发正常停流」。
  - `PipelineOutput::StreamStopped` 改为排空队列音频（并在停流前追加 160ms 尾静音）后才释放快捷键；日志顺序变为 `audio_session finish completed` 之后才 `chord_release`。
  - 新增单测 `chromecast_stall_timeout_shortens_after_audio_starts`、`silence_stop_arms_normal_toggle_stop_without_physical_release`；真机复验 deferred。

## 旧款 A3 按下即预写持久流试验结论（2027-01-02，2.0.52 真机失败并回退）

- **试验**：慢链路 Chromecast 点按首次按下（`latency_events >= 60`，旧款 A3=79）立即预写 `MIC_OPEN(0C 01)`，其余路径不变。
- **真机日志**：三次旧款 A3 语音均出现 `cast_voice action=preopen phase=written result=passed latency_events=79`；远端未回 `MIC_OPEN_ERROR`，也未提前授予宿主持续流；松键后仍经 3 次 `MIC_OPEN` 重试、约 1.1 秒才 `latch phase=granted`（与 2.0.51 相同），首字缺口未缩短。且 `atvv_audio_notify` 仅 72/82/55 回调（`voice_audio_rate degraded rate_hz=5154/5268/4904`，此前 2.0.51 同名流程为 `full rate_hz=12282+`），grant 后紧跟多个 `AUDIO_START`（如 stream 51→52→53）额外换流；三次均未上屏。
- **结论**：旧款 A3 固件不采纳物理流进行中的 `MIC_OPEN` 预写，且该操作导致音频明显稀疏；`2.0.52` 的预写（`aa257005`）已由 `6a64065b` 回退，恢复 2.0.51 行为（2.0.53）。首字缺口仍为旧款 A3 固件/链路唤醒延迟，只能通过按住说话规避或等固件支持 On-request。
- **同次真机旁证**：A0 语音 `atvv_audio_notify` 373 回调、`voice_audio_rate full rate_hz=14361`，结束后 `voice_clipboard_fallback outcome=skipped target=external reason=auto_paste_disabled`（外部输入法剪贴板收尾，按产品要求不自动粘贴）；新款 A3 两次掉线分别记录为 HCI `remote_user_terminated`（空闲约 11 分 46 秒后遥控器侧断开，之后不广播导致 3 次重连 `target_absent` 预算暂停）与 `connection_timeout`（手动连接 30 秒后超时，约 5 秒内自动重连成功），两者均未经过预写分支。

## 旧款 A3 点按会话卡住/键盘被占用根因与修复（2027-01-02，2.0.53 日志 → 2.0.54）

- **现象**：旧款 A3 点按一次后语音会话长期不结束，Vokie 的 `RightAlt+V` 持续被按下约 47–67 秒，键盘无法输入；期间新款 A3 / A0 / 小米语音都被 `other_remote_streaming` 拒绝，只能退出 App 清理释放快捷键。
- **根因 1（并发 `MIC_OPEN` 造成多条持续流）**：旧款 A3 默认 `10/79/1000` 下 `MIC_OPEN` 响应实测约 0.8–1.1 秒，而 Windows 固定 0.4 秒重试，最多 3 次；多条 `MIC_OPEN` 被固件分别兑现成多条 `AUDIO_START`（如 stream 41 → 42，间隔约 25 ms）。第一条被当作宿主流确认；第二条 `04 03 02 <id>` 落在 `latch` 之后，被 `on_stream_start` 误判为第二次物理点按（`cast_voice action=second_tap phase=sustain`），生成不存在真实按键的假手势，并覆盖 `physical_stream_id`；后续 `0E` 续期与 `0D` 关流指向错误流，状态机错位，真实第二下按键可能被当成 `duplicate`，会话长期保持收音。
- **根因 2（慢链路提前判失败）**：同一 0.4 秒超时导致旧款 A3 单次锁存经常连发 3 次 `MIC_OPEN` 后 `latch phase=failed reason=no_response`，用户反复补按；第三次终于锁存成功后，已进入持续流态，用户以为仍失败而等待/尝试其他遥控器，进一步放大卡住时间。
- **修复**：
  - 慢链路判定：仅当按下时连接参数 `latency_events >= 60`（旧款 A3=79；新款 A3=10、A0=49 不命中）时，`MIC_OPEN` 响应等待改为 1.5 秒（与 `HOST_STREAM_GRANT_WINDOW` 一致），避免在旧款 A3 响应到达前并发重发。快速设备仍保持原 0.4 秒重试节奏。
  - 宿主流建立后 0.6 秒窗口内（`HOST_STREAM_REPLACEMENT_WINDOW`），同 `reason=0x03` 的额外 `AUDIO_START` 走 `try_replace_host_stream`：切换为最新宿主流、记录旧流待关，不生成第二次点按手势；停止/清理时把所有旧宿主流按精确 id 一并 `MIC_CLOSE`。
  - 旧款 A3 保持点按开关模式（不改为只能按住说话）；`chromecast_voice_modes` 临时 scoped hold 试验撤销。
- **自动化 `passed`**：`cargo fmt --all -- --check`；`cargo test -p sayall-windows --lib` 978 passed / 0 failed / 26 ignored（新增 `slow_link_latch_waits_longer_before_mic_open_retry`、`extra_host_stream_after_grant_replaces_host_stream_without_second_tap`、`extra_host_stream_outside_replacement_window_is_real_second_tap`、`slow_chromecast_latency_matches_only_old_a3_default_link`）；`cargo check -p sayall-windows-app --features runtime-simulation` passed。
- **真机结果**：待 2.0.54 验证（旧款 A3 点按锁存只发一次 `MIC_OPEN`、`host_stream_replaced` 不再出现 `second_tap` 假手势；第二下点按能正常停流并释放快捷键；新款 A3 / A0 / 小米回归）。
