# 登录自启后首次连接失败或长时间挂起，重启应用才恢复（issue #618）

- 发现日期：2026-12-22（GitHub issue #618 报告）
- 状态：已修复（自动化 passed；真机登录自启复验 passed，2026-12-26，2.0.29 本地五组件注入测试包）
- 影响范围：issue 报告的 v1.9.95（build `042a863019ba`），Windows 11 build 22000，
  RC003（小米蓝牙语音遥控器 2 Pro），开启「登录时自动启动」；根因在 v2.0.5 及之前
  的 `main` 仍存在（2.0.3 起已有 HID 在位开门修复，只覆盖「重试被缺席门跳过」一段）
- 功能点：BLE 连接首连（启动恢复 attempt 0）、断链 GATT 服务发现、重连触发
- 现象：登录自启拉起的实例连不上遥控器（界面一直未连接/正在连接），必须关掉 SayAll
  重新启动才恢复（新进程 1–2 秒连上）；失败重试反复被 `target_absent_gate` 跳过；
  请求挂起后即使 `ble_link observed connected` 也不再继续
  `service_discovery → ble_connect completed → awaiting_capabilities`
- 复现条件：登录自启（`Restore` → `reconnecting=true attempt=0`）时 Windows 侧 BLE
  链路还没连上（遥控器休眠/在无线电外）；或断链上发出的 GATT 服务发现请求长时间
  不返回。正常对照：新进程启动时链路已 `connected`，0.8–2.4 秒完成发现与连接
- 正常预期：首连失败或挂起后应用自动退避/短扫描重试；链路连上（HID 到达）后自动
  重做一次完整连接，不需要重启进程
- 证据（issue #618 脱敏日志，UTC）：
  - 12-18：首轮 `ble_service_path phase=requested … link_status_before=disconnected`
    → 8.7 秒后 `gatt_unreachable gatt_status=1` 失败 → 重试被
    `ble_connect phase=skipped reason=target_absent_gate` 循环跳过
  - 12-19/12-22：`ble_service_path phase=requested path=device_uuid_uncached` 之后再无
    `ble_service_discovery / ble_connect` 完成行；挂起 19.4 秒 / 2.7 小时 / 10.8 小时，
    期间 `ble_link phase=observed status=connected` 照常出现、`raw_input` 已 match，
    会话仍不继续
  - `v1.9.95..v2.0.5` 的 `ble/gatt_discovery.rs` 完全未变（`GATT_DISCOVERY_TIMEOUT=10s`
    与 `wait_async` 已在 1.9.95 存在，但日志仍会挂死）
- 根因（代码定位）：
  1. **断链上盲发 Uncached 服务发现**：启动首轮（attempt 0、非睡眠恢复）不做任何
     在场校验，`ble_device phase=created link_status=disconnected` 后照样调用
     `GetGattServicesForUuidWithCacheModeAsync(Uncached)`。正常时 Windows 对不可达
     设备白等约 7.7 秒返回状态 1；异常时该调用长时间不返回。
  2. **`wait_async` 的超时并不兜底同步阻塞**：`recv_timeout` 只兜「异步操作不完成」；
     超时分支里 `operation.Cancel()` 是同步调用且排在超时日志之前——`Cancel()` 自己
     长时间不返回时连 `async_wait … timeout` 行都写不出，单线程 BLE worker 永久停在
     发现路径里；同步启动调用同样不受 10 秒超时约束。
  3. **链路恢复信号没有接到重连**：设备对象创建后注册的 `ConnectionStatusChanged`
     观察器只落诊断日志、不发 worker 消息；worker 卡死或退避等待中看到链路
     connected 也不会自动重做一次完整连接。
- 修复（最小改动，文件：`crates/sayall-windows/src/ble.rs`、
  `ble/gatt_discovery.rs`、`ble/advertisement_probe.rs`）：
  1. `run_winrt_call_bounded`：服务发现每条路径调用（`try_service_path`）与特征探测
     （`validate_service`）放进可放弃的短生命周期 MTA 线程执行，worker 等待有硬上限
     （`path_call_guard_timeout` = 内部 10s × 串行等待数 + 3s 余量）；超时返回
     `OperationTimedOut`，按既有「超时即停止叠加路径」语义进入退避重试，被放弃线程
     的迟到结果丢弃。上层会以新的设备对象/代次重建会话。仍挂在后台线程里的调用
     （被放弃的有界调用 + 迟迟不返回的取消线程）统一计入 `STUCK_WINRT_CALLS` 并封顶
     `MAX_STUCK_WINRT_CALLS=3`：到上限后新的有界调用快速失败（`reason=pending_stuck_cap`）、
     新的异步取消跳过（`async_wait_cancel action=skipped reason=stuck_calls_cap`），
     避免重复重试累积线程与设备对象引用（2026-09-16 资源耗尽教训）；挂起调用真正
     返回后计数回落、自动恢复。
  2. `wait_async` 超时分支先落日志（`action=cancel_async`）再用独立线程发出
     `Cancel()`（`cancel_winrt_operation_async`，运行期间计入上述挂起上限），不再
     同步卡住调用线程。
  3. 断链缺席门 `disconnected_link_requires_probe`：`BleSession::connect` 创建
     `BluetoothLEDevice` 后若链路仍 `disconnected`、本轮此前没有探测结论、且缺席门
     在假设缺席时会跳过，则先做 2.5 秒被动扫描（`trigger=link_disconnected`）：
     确证目标缺席 → 跳过本轮并落 `ble_connect phase=skipped
     reason=link_disconnected_target_absent`（走缺席态 900ms 短扫描重试）；见到目标 →
     `ble_connect evidence=link_disconnected_target_seen gate_open=true` 照旧开门；
     探测无结论按原行为开门兜底。HID 在位 / 刚有按键 / 睡眠恢复首轮 / 到兜底上限
     的开门语义不变；链路已 connected 的快速路径零额外延迟。
  4. 早期链路观察器在状态变为 connected 时发送 `WorkerMessage::LinkConnectedObserved`
     → `advance_reconnect(…, "link_connected")`，与 `RemoteDeviceArrived` 同一套
     「只提前、不门控」判定，自动重做一次完整连接。
- 验证：
  - 新增单测 `ble::tests::disconnected_link_probes_before_blind_gatt_discovery`（断链
    探测门全分支）、`ble::tests::bounded_winrt_call_returns_result_and_gives_up_on_blocked_call`
    （快速返回 / 阻塞超时放弃 / 调用线程异常退出 / 挂起封顶快速失败与计数回落恢复）、
    `ble::gatt_discovery::tests::path_guard_timeout_covers_every_serial_wait`（选择器
    路径两次串行等待不被误杀）均 passed；既有缺席门/发现契约测试仍 passed。
  - `cargo fmt --all -- --check` passed；`cargo test -p sayall-windows --lib`
    857 passed / 24 ignored / 0 failed；`cargo test -p sayall-windows-app --lib`
    252 passed / 2 ignored / 0 failed（首轮唯一失败
    `settings::tests::focus_strategy_survives_save_and_reload_without_payload` 系
    既有 `%TEMP%/button-mappings.json` 并行共享路径偶发，复跑 passed，与本改动无关）；
    `sayall-core` 114 passed；`cargo check --workspace`、`cargo check -p
    sayall-windows-app --features runtime-simulation` passed。本机并行会话同时
    构建导致内存紧张，完整 `cargo test --workspace` 的 app 库变体重编曾两次 LLVM OOM；
    已跑到全部测试二进制（除上述偶发项外全 passed）。
  - 真机登录自启复验 **passed**（2026-12-26，2.0.29 本地五组件注入测试包，含本 PR 修复
    与最新 `main`；本机 Windows 11 build 26300，RC003）：把遥控器移出范围后注销→重新
    登录，登录自启新会话（16:19:10 本地）命中失败前提：`raw_input … remote_paths=0
    reason=no_remote_hid`、`ble_device phase=created link_status=disconnected`。随后
    `ble_adv phase=requested attempt=0 window_ms=2500 scan_mode=passive
    trigger=link_disconnected stop_on_seen=true` → `reason=target_absent` →
    `ble_connect phase=skipped reason=link_disconnected_target_absent attempt=0` →
    `ble_connect phase=completed failed error_code=gatt_unreachable elapsed_ms=2606`；
    全程未对 `disconnected` 链路发 `ble_service_path phase=requested`。之后进入 900ms
    缺席短扫描循环（attempt 0–5 被 `target_absent_gate` 跳过）；attempt 6 起按原有兜底
    上限开门，断链上每次约 7.75 秒返回 `gatt_unreachable` 干净失败；全程
    `winrt_call_guard` 0 次、无挂起；期间三键 ETW 触发的 `gatt_refresh_services` 5 秒
    超时走 `async_wait … action=cancel_async` 并继续循环。遥控器放回按任意键后
    `raw_input … reason=matched`（`device_arrived`），进行中的 attempt 10 立即
    `ble_service_path phase=completed passed … link_status_before=disconnected
    link_status_after=connected`（2025ms）→ `ble_connect phase=completed
    terminal_result=passed attempt=10 elapsed_ms=3027 next_phase=awaiting_capabilities`
    → `PUBLIC_EVENT connection completed result=connected`；同一自启进程未重启。
    正常对照：同日两轮登录时 Windows 已自动连回遥控器（`link_status=connected`），
    走快速路径 1.035 秒 / 0.620 秒连上，无回归。
- 未覆盖边界：启动首轮若链路已 connected 但 GATT 栈半死，单次路径调用仍由外层守卫
  兜底（最多等 13 秒/路径）而不是零等待；清理阶段（`PendingBleConnection::cleanup`
  的 `Close` 等同步调用）未额外加壳；连续缺席到 `GATE_MAX_SKIPS_BEFORE_DOOR`（6 轮）
  后仍按原兜底语义在断链上尝试发现（每次约 7.75 秒 `gatt_unreachable` 或外层守卫
  超时，不再无限挂起）。
- 隐私检查：本文与新增日志均不含蓝牙地址、设备名、HID 路径、语音内容、个人目录或凭据。
