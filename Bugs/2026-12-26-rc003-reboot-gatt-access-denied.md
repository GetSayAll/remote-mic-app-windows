# 重启后 ATVV 特征枚举持续 gatt_access_denied（issue #621）

- 发现日期：2026-12-22（issue #621 报告）；2026-12-26 处理
- 状态：调查中（根因未最终确认）；应用侧已加排查卡与取证日志
- 影响范围：1.9.95；Windows 11 22H2（22621）；RC003-MS；通用 USB 蓝牙适配器
  （`USB\VID_10D7&PID_B012`，`bth.inf` 10.0.22621.4111）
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
- 根因：未确认。已确定故障在 Windows 对该设备的 GATT 访问层——同一版本重配即好、
  重启才坏；服务发现成功而特征枚举被拒，不是链路/遥控器离线或应用路径选择。候选：
  ① Windows 重启后该设备的配对/GATT 状态半失效（适配器/驱动相关）；
  ② 开机自启抢跑（启动早期 `FromBluetoothAddressAsync` 失败，可能与应用在蓝牙栈
  就绪前建链有关）。待 issue 作者配合区分：实验 A（关闭「登录时自动启动」，重启后
  等 1~2 分钟再手动启动 SayAll）/ 实验 B（坏态下关开一次 Windows 蓝牙开关，不删配对），
  以及完整诊断日志（`ble_device phase=access`、各路径 `gatt_status`、`ble_adapter`）。
- 修复（应用侧低风险部分，2026-12-26）：
  - `ConnectionSnapshot` 新增 `gatt_access_denied`（前端 `gattAccessDenied`）；失败归类
    写回并在 `observed` / `cleared` 翻转时落 `ble_access_denied` 取证行；
  - 连接页在第 5 次重连后、按键通道就绪（Raw Input `ready` 且匹配到设备）且最近失败为
    访问被拒时显示「语音键无法使用」排查卡（说明原因、打开蓝牙设置、删除配对重配步骤、
    忽略），与通用重连排查卡互斥，曝光/忽略落 `frontend event=access_denied_hint`
    （带 `hid_<phase>_matched_<count>`）。
- 验证：自动化 `passed`（明细见 TODO.md 2026-12-26 条目）；用户侧真机复验 `deferred`
  （等作者实验与完整日志；应用内恢复手段取决于根因结论）。
- 隐私检查：无设备地址、个人路径、语音内容或凭据。
