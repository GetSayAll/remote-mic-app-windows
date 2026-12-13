# 连接耗时偏长：按键后握手 2.8 秒、启动首轮空转 7.7 秒

- 发现日期：2026-12-13
- 状态：握手段已优化（自动化 passed；真机链接触发 **deferred**，等待 RC001 实测）
- 影响范围：1.11.0，Windows 10 19041，RC001
- 功能点：BLE 连接握手（服务发现 / 特征查询 / 电量与型号读取）
- 现象：用户原话「这次连接用了好久，优化到 3 秒以内能连上」。
- 正常预期：从遥控器出现在空口（用户按键唤醒）到界面「就绪」不超过 3 秒。

## 证据（应用诊断日志，UTC；本地 +8）

本次现场 `2026-12-13T03:56:14Z ~ 03:56:45Z`（本地 11:56:14 ~ 11:56:45）：

```text
03:56:15.545  app start → ble_connect attempt=0（reconnecting=true, resumed_from_sleep=false）
03:56:16.812  ble_service_path requested（link_status_before=disconnected）
03:56:24.506  service_path failed elapsed_ms=7694 gatt_status=1（gatt_unreachable）
03:56:24.515  ble_reconnect scheduled attempt=1 delay_ms=2000 cap_ms=30000
03:56:26.5 ~ 03:56:42.9  16 轮 target_absent_gate（900 ms 扫描/轮），目标 0 条广告
03:56:42.895  ble_adv requested（第 17 轮）
03:56:43.094  ble_adv completed reason=target_seen elapsed_ms=198   ← 用户按键唤醒
03:56:45.689  ble_connect completed passed elapsed_ms=2795
```

拆成三段：

| 段 | 耗时 | 归因 |
| --- | --- | --- |
| 启动首轮盲连 | 8.97 s | `link_status=disconnected` 时直接做 Uncached 服务发现，等到 GATT 超时才失败（7.69 s） |
| 等遥控器广播 | 18.4 s | 遥控器休眠时不广播，只能等用户按键（应用侧不可压缩） |
| 按键后握手 | **2.80 s** | 见下方分段，本次优化对象 |

握手段逐阶段（`ble_connect_stage elapsed_ms`）：

```text
device_from_address        136 ms
service_discovery         1058 ms   ├ service_ready (GetGattServices Uncached) 341 ms
                                    └ characteristic_probe (transmit 单查 Uncached) 712 ms
characteristic_audio       147 ms   ← 又一次 GetCharacteristicsForUuid(Uncached)
characteristic_control     145 ms   ← 再一次
subscribe_audio             22 ms
subscribe_control           24 ms
capabilities_request         2 ms
（battery 订阅 + 初读）     ~920 ms  ← find_battery_service(Uncached) + 特征(Uncached) + CCCD
（型号 0x2A24 读取）        ~103 ms
```

## 根因

1. 三个 ATVV 特征各自发一次 **Uncached** 特征查询，每次约 145 ms；`transmit` 那一次
   还落在服务发现路径的探测里，共 3 次往返。
2. 电量是 best-effort 增强项，却在 `BleSession::connect` 返回前同步做了两次
   **Uncached** 服务/特征查询（约 0.8 s），直接推迟 `ble_connect completed`
   与界面就绪。
3. 启动首轮没有先做广播探测，在断链设备上直接 Uncached 服务发现，白等 7.7 s
   才失败（此段本轮**未改**，见「未覆盖边界」）。

## 修复

- **一次枚举取回三个 ATVV 特征**：`enumerate_atvv_characteristics` 用
  `GetCharacteristicsWithCacheModeAsync(Uncached)` 一次拿全，按 UUID 分派
  transmit/audio/control。仍保留 Uncached（缓存命中不能证明 ATT 可达）。
  `characteristic_audio` / `characteristic_control` 阶段日志保留，耗时降为 0 ms。
- **电量查询改 Cached**：`find_battery_service` 与 battery 特征均走缓存；
  BAS/0x2A19 是静态声明，缓存可靠；取不到照旧回退 60 秒缓存轮询。
- 新增日志 `ble_atvv_characteristics phase=enumerated ... count= transmit= audio= control= elapsed_ms=`，
  一次成败可直接定位到枚举环节。

## 验证

- `cargo check -p sayall-windows --all-targets` → **passed**
- `cargo test -p sayall-windows --lib` → **passed**（780 passed / 0 failed / 26 ignored，
  新增 `atvv_service_uuid_maps_to_exactly_one_role`，更新
  `production_selection_requires_transmit_probe_before_marking_path_passed` 契约）
- `rustfmt --edition 2021 --check ble.rs ble/gatt_discovery.rs` → **passed**
- 真机「按键 → 就绪 ≤ 3 秒」→ **deferred**（需 RC001 实测；下一轮日志看
  `ble_atvv_characteristics elapsed_ms` 与 `remote_battery` 段是否如预期塌缩）
- 本地测试包 1.11.1 → `passed`：`无线麦 SayAll_1.11.1_x64-setup.exe`
  48,042,467 B，SHA256 `425bfd5179bde9230e55a4eae5191a7c7cb6e5c252e147d539379e85aa93c9e1`；
  FileVersion/ProductVersion 1.11.1、21 个前端资源全嵌入、许可页 PASS、frida/helper 0；
  静默安装 exit 0，安装版 `C:\Program Files\无线麦 SayAll` 版本 1.11.1。
  未做 updater 签名（本机测试密钥不存在，`.sig` 缺失，与历次本地测试包一致）。

## 未覆盖边界

- 启动首轮 7.7 s 空转未改：`link_status=disconnected` 时先扫描再开门，会在
  「遥控器已被 Windows 连上、因此不广播」的场景里被缺席门误判，最长 40 秒不建链。
  该权衡见 `should_skip_absent_connect` 的现场注释，需另案评估。
- 遥控器休眠期间不广播的等待（本次 18.4 s）应用侧无法压缩，只能靠连接页提示
  引导用户按键。
