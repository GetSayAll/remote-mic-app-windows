# 重启后 ATVV 特征枚举持续 gatt_access_denied（issue #621）

- 发现日期：2026-12-22（issue #621 报告）；2026-12-26 处理；2026-12-29 完成实验归因
- 状态：根因已定位到 Windows 侧（本次开机的配对/GATT 记录失效），应用无公开 API 可清除；
  应用侧已完善提示（连接页排查卡 + 按键页入口）与取证日志
- 影响范围：1.9.95 / 2.0.6 预览；Windows 11 22H2（22621）；RC003-MS；绿联 CM591
  通用 USB 蓝牙适配器（`USB\VID_10D7&PID_B012`，`bth.inf` 10.0.22621.4111）
- 功能点：BLE ATVV 语音服务发现 / 连接页排查提示 / 诊断日志
- 现象：完整重启 Windows 后，链路 `connected`、普通按键正常、语音服务发现
  （Uncached）成功（`gatt_status=0`，`service_count=1`），但语音特征枚举持续返回
  `gatt_access_denied`（`gatt_status=3`）；删配对重配后立刻恢复（枚举出 3 个特征），
  重启后再次复现。
- 复现条件：见 issue #621（完整重启、Fast Startup 关闭；作者称重新配对仅临时恢复）。
- 正常预期：重启后已配对遥控器的语音通道自动可用，不需要重新配对。
- 证据：issue #621 脱敏日志片段：
  - `ble_service_path phase=service_ready path=device_uuid_uncached gatt_status=0 service_count=1 link_status_after=connected`
  - `ble_service_path phase=characteristic_probe ... error_code=gatt_access_denied gatt_status=3 ... link_status_after=connected`
  - `ble_service_discovery phase=completed terminal_result=failed paths_attempted=5 paths_failed=5 primary_error_code=gatt_access_denied gatt_status=3`
  - 重配后同一版本：`ble_atvv_characteristics phase=enumerated terminal_result=passed count=3 transmit=true audio=true control=true`
  - 启动早期出现过 `device_from_address` 的 `windows_api_failed` 与短暂 `gatt_unreachable`；
    作者开启了「登录时自动启动」。
- 根因：**Windows 侧本次开机的配对/GATT 记录失效**（非应用、非遥控器硬件）。
  - 实验 A（关自启、重启后延迟 2 分钟手动启动）失败：启动时适配器健康，仍状态 3
    → 排除开机自启时序。
  - 实验 B（坏态下关开一次 Windows 蓝牙开关 10 秒）失败：仍状态 3
    → 排除运行中的蓝牙无线电/栈状态。
  - 实验 C（2.0.6 预览，`pnputil /remove-device` + `/scan-devices` 移除并重扫适配器，
    不删配对）失败：11:46:19 `raw_input … unbound device_missing` → 11:46:25 `device_arrived`，
    之后完整发现仍全部是 4 条 GATT 路径 `gatt_status=3` + 第 5 条 selector
    `GattDeviceService::FromIdAsync 以 HRESULT 0 结束但没有服务对象`（整段日志 54/54 次）
    → 排除适配器设备节点状态；坏状态只随删配对重配（或部分重启）清除。
  - 2.0.6 新逻辑在同一日志中运行正常：断链首轮调用 10.0s 有界超时 `operation_timed_out`
    干净放弃、无挂起；`ble_access_denied observed` 2 条（首次 + 手动重连重计），无 `cleared`。
  - 仅 `is_paired=yes access_status=allowed`、`is_enabled=no` 与既有样本一致；
    Windows 内部为何把该记录弄坏（疑与 CM591 通用 `bth.inf` 驱动开机初始化相关）
    需微软/芯片厂商层面确认，应用侧无法进一步取证。
- 修复（应用侧低风险部分，2026-12-26）：
  - `ConnectionSnapshot` 新增 `gatt_access_denied`（前端 `gattAccessDenied`）；失败归类
    写回并在 `observed` / `cleared` 翻转时落 `ble_access_denied` 取证行；
  - 连接页在第 5 次重连后、按键通道就绪（Raw Input `ready` 且匹配到设备）且最近失败为
    访问被拒时显示「语音键无法使用」排查卡（说明原因、打开蓝牙设置、删除配对重配步骤、
    忽略），与通用重连排查卡互斥，曝光/忽略落 `frontend event=access_denied_hint`
    （带 `hid_<phase>_matched_<count>`）。
- 复核补强（2026-12-29，实验 C 日志暴露的两个缺口）：
  - 用户测试期间一直停留在按键页，排查卡只在连接页显示 → 按键页头部在同一条件下把
    遥控器卡片状态行换成「语音键无法使用，查看解决方法」入口（点击跳转连接页，不插行、
    不改变卡片高度），曝光记 `frontend event=access_denied_hint … detail=buttons_page`；
  - 打开连接页时卡片条件已满足不会补记曝光（`watch` 缺 `immediate`）→ 连接页通用排查卡
    与访问被拒排查卡的曝光监听都改为 `immediate: true`。
- GATT 服务对象生命周期加固（2026-12-29，非本 issue 起因）：公开同类样本
  （Microsoft Q&A #909251：未 `Close()` 的 128-bit `GattDeviceService` 被 Windows 记为
  in use，后续特征查询返回 AccessDenied；bleak #1291 / universal_ble #400：OS 独占服务
  AccessDenied）提示服务对象未释放可能诱发同类现象；审计发现三处只 drop 未 Close：
  `gatt_discovery::service_from_all_services` 不匹配的服务、`voice_priority::connected_hid_devices`
  判断 HID UUID 后的服务、`spawn_uncached_service_refresh` 的辅助 `BluetoothLEDevice`。
  三处均补显式 `Close()`。本 issue 首次失败发生在新进程的 path1、早于这些路径执行，
  因此不是 #621 的根因，仅作加固。
- 验证：自动化 `passed`（明细见 TODO.md 2026-12-26 与 2026-12-29 条目）；用户侧
  已按 2.0.6 预览完成实验 A/B/C；应用内排查卡在真实安装包/按键页的视觉复核 `deferred`。
- 隐私检查：无设备地址、个人路径、语音内容或凭据。
