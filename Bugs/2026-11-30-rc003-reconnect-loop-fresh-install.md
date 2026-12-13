# 1.9.9 RC003 语音使用期间反复重连（2026-11-30 现场）

- 发现日期：2026-11-30
- 状态：调查中（应用侧未发现主动断开；失败段遥控器不在空口，环境侧原因未确认）
- 影响范围：SayAll 1.9.9（`source_revision=0dec1ac…`）、Windows build 10.0.26300 x64、
  RC003、内置蓝牙（日志 `bus_type=usb`，但不能区分内置/外接）、全按键支持开启、
  输入法 A语音输入
- 功能点：BLE ATVV 连接与自动重连、语音键会话、首次设置向导
- 现象：语音输入过程中界面反复显示重连；47 分钟内 18 次连上、15 次断开、
  73 次重连失败
- 正常预期：链路稳定；断链后按 2/4/8/16/30 秒退避自动恢复，不把休眠中的遥控器
  当作可持续重连的对象反复尝试
- 证据：用户提供的 `sayall-diagnostic(26).log`（2026-11-30T11:07:34Z–
  11:54:37Z；本地时间 = UTC+8）

## 证据摘要

### 1. 断开由系统先报告，不是应用主动清理

- 15 次 `ble_link phase=changed … status=BluetoothConnectionStatus(0)`，
  全部先于 `ble_session_cleanup`。
- 断开后 `ble_session_cleanup phase=completed` 在毫秒级（约 4–5 ms）完成；
  `notify_disable_skipped reason=link_disconnected` 正常出现——1.8.0
  「断链清理等满 10 秒、关闭设备对象时把刚恢复的链路一起拆掉」的缺陷
  （`Bugs/2026-11-01-ble-reconnect-cleanup-and-model-probe.md`）没有复现。
- 同一时刻 `raw_input` 显示 `remote_paths=0 matched_device_count=0
  reason=no_remote_hid`，遥控器的 HID 接口从 Windows 消失。

### 2. 断开不只在语音时发生

- 本段 16 次 `voice_begin`；15 次断开中只有 6 次落在语音结束前后 0–5 秒
  （3 次 `phase=streaming`、3 次 `phase=ready`），另外 9 次是空闲掉链。
- 单次会话时长从 4.8 秒到 363.6 秒不等，不存在固定周期。
- 两次 `ble_disconnect_loop phase=detected short_sessions=3 window_s=900
  session_max_s=90 boot_type=full fast_startup_enabled=true action=log_only`
  （11:20:41、11:46:38），说明 15 分钟窗口内确实有多次短会话。

### 3. 失败段遥控器不在空口

- 47 分钟内 73 次连接失败：`gatt_unreachable` 70 次、
  `operation_timed_out` 2 次、`windows_api_failed` 1 次；失败阶段全部在
  `service_discovery`，且 `link_status=disconnected`。
- 两次达到阈值后的被动空口探测都是目标缺席：

  ```text
  11:23:37.621Z ble_adv phase=completed terminal_result=passed attempt=5
    reason=target_absent seen=no target_advertisements=0 total_advertisements=1
    connectable=unknown advertisement_type=unknown rssi_dbm=unknown
  ```

  ```text
  11:26:49.127Z ble_adv phase=completed terminal_result=passed attempt=10
    reason=target_absent seen=no target_advertisements=0 total_advertisements=1
  ```

- 同期 `ble_adapter … radio_state=on bus_type=usb power_state=d2`；适配器仍能
  收到其它广告（`total_advertisements=1`）。`power_state=d2` 是最近一次电源
  状态，不能单独证明此刻被挂起。`bus_type=usb` 只是 PnP 枚举器名；内置蓝牙
  模块常以内部 USB 设备枚举，**不能据此判断是外接适配器**。
- 结论：失败发生在链路/对端，不是 ATVV 服务路径选择、权限或应用清理。

### 4. 与同一目录历史日志的对照

| 日志时段 | 版本 | 语音会话 | 成功连接 | 断开 | 失败 |
| --- | --- | ---: | ---: | ---: | ---: |
| 11-23 → 11-25 | 1.9.3 | 563 | 6 | 0 | 29 |
| 11-26 | 1.9.8 | 50 | 12 | 2 | 3 |
| 11-27 | 1.9.9 | 79 | 4 | 0 | 5 |
| 11-30 本段 | 1.9.9 | 16 | 18 | 15 | 73 |

- 同一版本 1.9.9 在 11-27 的 79 次语音中 0 次断开；本段是明显异常样本。
- 本段是 `onboarding migration source=fresh_install`，启动时
  `total_paired_count=0`，11:13 才重新配对；Windows build 26300（历史日志为
  26200），HID 设备数 15/16（历史为 22/23）。更像换了机器、重装系统或重新
  配对，而不是 1.9.9 的代码回归。
- 因此「1.9.9 语音输入时反复重连」不能直接归因到版本；现有证据不支持
  GATT 路径回归、清理竞态、资源耗尽、无线电关闭或系统睡眠。

## 根因

已确认：

1. 15 次断开都由 Windows 先报告 `BluetoothConnectionStatus(0)`，应用没有主动
   断开；清理路径快速且正确。
2. 失败段遥控器不在本机空口（`target_absent`），同时适配器仍在工作。
3. 语音不是唯一触发条件；空闲掉链同样存在。

未确认：

1. 遥控器为何在数秒到数分钟内反复掉链且不再广播。候选包括：
   - 同一支遥控器仍被另一台主机（旧电脑、电视、手机）占用；BLE 外设同一时刻
     只能连接一个 central，被占用时不会广播；
   - 内置蓝牙适配器/驱动的链路、电源管理或驱动问题（`bus_type=usb` 不能区分
     内置/外接，不能据此推 USB 口或 USB 3.0 干扰）；
   - 遥控器电池在语音发射时瞬时压降、或遥控器固件/硬件异常。
2. 本段是新机器/重装系统后的首次配对，缺少与旧机器的同条件对照。

## 为什么这次没有定位到根因

1. **Windows 只给“断开”这个终态**：`ConnectionStatusChanged` 只报 `BluetoothConnectionStatus(0)`，
   没有原因码；应用只能看到“链路没了”，看不到是遥控器主动断、超时、被其它主机抢走，
   还是适配器/驱动把链路拆掉。
2. **空口探测只能回答“在不在广播”**：本段两次 `ble_adv target_absent` 证明失败时目标
   不广播，但“休眠”“被另一台主机占用”“没电/固件挂死”都会表现为不广播；探测本身
   分不出这三者。
3. **断开瞬间没有链路活跃度**：原日志只有 `session_ms`，不知道断开前最后一次音频/控制
   通知是 100 ms 前还是 10 秒前，因此无法区分“空闲掉链”与“语音流中掉链”。
4. **没有 Windows 侧的 GATT 会话错误**：没有注册 `GattSessionStatusChanged`，拿不到
   `BluetoothError`（`DeviceNotConnected` / `RadioNotAvailable` / `ResourceInUse` 等）。
5. **没有断开瞬间的连接参数**：`conn_params` 只在变化时记录，不知道掉链时 15 ms / 2 s
   是否仍生效。
6. **HID 接口在场与否靠 10 秒轮询**：`raw_input binding_audit` 不是断开瞬间的采样。
7. **现场是 fresh install / 新机器**：1.9.9 在 11-27 的 79 次语音 0 次断开，本段
   build 26300、设备数也更少；历史对照被环境差异污染。
8. **遥控器是黑盒**：没有固件日志、电池电压、当前连接主机列表；应用只能从空口和
   HID 边沿间接推断。

## 本次新增的日志（2026-11-30）

1. **断链上下文**（所有运行，当前代断链时一行）：
   `ble_link phase=context ... last_notify_age_ms=… notify_seen=… interval_units=…
   latency_events=… timeout_units=… params_status=… voice_state=… battery_level=…
   reconnect_attempt=… system_suspended=…`。
   判读：`last_notify_age_ms` 很大 ⇒ 空闲后掉链；很小且在 `voice_state=streaming`
   ⇒ 语音流中掉链；`interval_units=12 timeout_units=200` ⇒ 掉链时 15 ms/2 s 仍生效。
2. **Windows GATT 会话状态**（B 运行，`SAYALL_BLE_MAINTAIN=1`）：
   `ble_session_status connection_generation=… status=active|closed error=<BluetoothError token>`。
   `radio_not_available` / `resource_in_use` / `device_not_connected` / `other_error`
   可直接把范围缩到适配器、资源、对端或未知。
3. 两者都只读、fail-open；不改变重连、语音或参数决策。新增纯函数 token 单测 3 个
   （`gatt_session_status_and_bluetooth_error_tokens_are_stable`、
   `voice_state_tokens_are_stable`、
   `connection_params_context_marks_observed_unavailable_and_not_connected`）。

## 建议的验证（按顺序）

1. 关闭或移走附近其它主机：旧电脑、电视、手机；在它们的蓝牙设置中删除这支
   遥控器的配对，只保留当前 PC，再观察 10 分钟。
2. 检查内置蓝牙适配器的驱动与电源管理（设备管理器 → 蓝牙 → 属性 → 电源管理；
   必要时更新/回滚厂商蓝牙驱动），并运行 `scripts/collect-bluetooth-adapter.ps1`
   回传输出。该脚本的 `bus=usb` 同样不能区分内置/外接；若后续确认是外接适配器，
   再考虑换 USB 2.0 接口；内置模块不适用“换 USB 口”。
3. 换一支 RC003/RC001 在同机测试，或把这支遥控器拿到之前稳定的机器上测试；
   三条 A/B 可区分遥控器、主机/适配器、另一台主机占用。
4. 若仍复现，再取一份日志并对照 Windows `Microsoft-Windows-Bluetooth-BthLEEnum`
   Operational 事件。

## 应用侧候选改进

1. **已实现为可选诊断开关（2026-11-30，默认不改变行为）**：见下节 A/B 诊断包。
2. 连接页当前只要 `lastError` 就显示「连接出现问题，请稍后重试。」；在
   `ble_adv target_absent` 已证明目标不在空口时，可复用既有文案
   「暂时没有找到小米语音遥控器（它可能还在休眠），正在自动等待它恢复。」
   并提示「按一下遥控器按键可加快唤醒」，避免用户把正常休眠看成死循环。
   本轮未改 UI。
3. `device_arrived` 在 2 秒安静窗后清零退避；本段 85 次 HID arrival 触发
   91 次连接尝试。可在 `target_absent` 后降低后台重试频率，同时保留按键
   arrival 的立即重试。任何降速都必须真机 A/B，不能降低唤醒后的恢复成功率。
   本轮未改重连节奏。

## 2026-11-30 A/B 诊断包（已构建，真机未执行）

基线是当前 `main` 的 1.9.12（`source_revision=8d20221…`），不是 1.9.9 tag；
1.9.9 只用于本现场日志。包内默认行为与既有版本一致，两个开关都不设置时
不改变链路参数，也不创建额外 GATT 会话。用户说明这是**内置蓝牙**；A/B 只改
连接参数和 GATT 会话维持，不依赖适配器是内置还是外接。

### 开关

| 变量 | 默认 | 作用 |
| --- | --- | --- |
| `SAYALL_BLE_THROUGHPUT=0\|false\|off\|no` | 请求 `ThroughputOptimized` | 跳过 15 ms / 2 s 超时请求，改用 Windows/设备默认参数 |
| `SAYALL_BLE_MAINTAIN=1\|true\|on\|yes` | 不维持额外 GATT 会话 | 对本次会话打开 `GattSession.MaintainConnection=true`；失败 fail-open |

- 每个 BLE 工作线程启动写一行
  `ble_diag_policy throughput=default|disabled_by_env maintain=default|enabled_by_env source=env_or_default`。
- 关闭吞吐请求时每次连接写
  `conn_params phase=skipped reason=disabled_by_env mode=throughput_optimized`。
- 打开维持会话时写
  `ble_maintain phase=completed terminal_result=passed enabled=true …`；
  `BluetoothDeviceId`、`FromDeviceIdAsync`、`SetMaintainConnection` 任一步失败只写
  `terminal_result=failed reason=…`，不阻断语音。
- 每次当前代断链写一行只读上下文：
  `ble_link phase=context … last_notify_age_ms=… notify_seen=… interval_units=…
  latency_events=… timeout_units=… params_status=… voice_state=… battery_level=…
  reconnect_attempt=… system_suspended=…`。
- B 运行注册 `GattSessionStatusChanged`，写
  `ble_session_status connection_generation=… status=active|closed error=<BluetoothError token>`；
  `error` 取 Windows `BluetoothError`，是本次现场最接近“为什么断开”的判据。
- `GattSession` 与 `BleSession`/`PendingBleConnection` 成对创建和关闭：连接失败、
  断链清理、应用退出都会 `SetMaintainConnection(false)` + `Close()`。

### 代码与测试

- `crates/sayall-windows/src/ble.rs`：
  - 两个环境变量的纯解析函数与 `ble_diag_policy` 行；
  - 吞吐请求改为可跳过；
  - `establish_maintain_session` + `BleSession`/`PendingBleConnection` 的配对清理；
  - 断链上下文（`last_notify_at`、连接参数读回、语音/电量/重连状态）；
  - B 运行的 `GattSessionStatusChanged` → `ble_session_status`。
- `cargo fmt --all -- --check`：passed。
- `cargo test -p sayall-windows --lib`：**708 passed / 25 ignored / 0 failed**；
  新增 6 个纯函数用例（两个开关解析、策略行、GATT 状态/错误 token、语音状态 token、
  连接参数上下文 token）。
- `cargo test --workspace`：**passed**（sayall-windows 708 passed / 25 ignored；
  sayall-windows-app 237 passed / 2 ignored；其余 crate 与文档测试 0 failed）。
- `cargo check -p sayall-windows-app --features runtime-simulation`：passed。
- `cargo check --workspace`：passed。
- 前端嵌入校验：`scripts/verify-frontend-embedded.ps1` 对
  `target/release/sayall-windows-app.exe` 返回 **20/20 嵌入**。
- 本机运行时探针（2026-11-30，非 RC003 真机）：用最终 `target/release/sayall-windows-app.exe`
  + `SAYALL_GATT_LOG` + `SAYALL_BLE_THROUGHPUT=0` + `SAYALL_BLE_MAINTAIN=1` 启动，
  8 s 后发送 `Local\SayAll-GracefulExit` 优雅退出（exit 0）。实际日志：
  - `ble_diag_policy throughput=disabled_by_env maintain=enabled_by_env source=env_or_default`
  - `ble_session_status phase=observer terminal_result=passed connection_generation=1`
  - `ble_maintain phase=completed terminal_result=passed enabled=true connection_generation=1 source=env`
  - `conn_params phase=skipped reason=disabled_by_env mode=throughput_optimized connection_generation=1`
  - `ble_maintain phase=released terminal_result=passed connection_generation=1`
  这说明两个开关、GATT 状态观察者、`GattSession` 创建/释放和退出收尾可运行。
  探针 8 s 内没有发生断链，所以 `ble_link phase=context` 与
  `ble_session_status status=closed` 的现场形态仍需 RC003 真机日志确认。
- 本地测试包（**基于 1.9.12，不可发布**）：
  `artifacts/local-test/2026-11-30-ble-ab/无线麦 SayAll_1.9.12_x64-setup.exe`
  - 14,247,471 字节
  - SHA-256 `B22087085076A7057F91F11F6746C7D810AAA8DDD348A2238B5502913205110A`
  - 内嵌 `diagnostic-ble-ab` 与 `8d20221`；本地测试签名与 CI updater pubkey
    不匹配，属预期，该包与 `.sig` 不可发布。
- 真机 A/B：**deferred**。需要 RC003 用户在故障机依次跑
  `launch-baseline.ps1` → `launch-a-no-throughput.ps1` → `launch-b-maintain.ps1`，
  每次 5–10 次语音并回传日志；判据见包内 `README.md`。
- 安装/升级与真实遥控器行为：**deferred**（本轮未在本机安装，也没有 RC003 现场）。

## 隐私检查

只使用时间戳、事件名、计数、错误码和型号枚举；未包含蓝牙地址、HID 路径、
设备实例、用户名、语音内容或凭据。用户日志附件未入库。
