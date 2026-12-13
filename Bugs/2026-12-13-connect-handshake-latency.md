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

## 第二轮（1.11.1 实测，2026-12-13 13:14/13:16）

1.11.1 装上后两次启动即连（`attempt=0`，链路已 connected）实测：

```text
05:14:55.866 attempt=0
05:14:56.916 device_from_address            1049 ms   ← 变慢（原 136 ms）
05:14:57.356 service_ready                   342 ms
05:14:58.059 ble_atvv_characteristics        702 ms   （三特征一次枚举，passed count=3）
05:14:58.064 characteristic_audio/control      0 ms   ← 优化生效
05:14:58.713 subscribe_audio                 648 ms   ← 变慢（原 22 ms）
05:14:58.737 subscribe_control                23 ms
05:14:59.425 remote_battery passed           681 ms   ← 改 Cached 后仍然慢
05:14:59.545 ble_model                       120 ms
05:14:59.546 ble_connect completed          3798 ms
```

第二次启动同形：`device_from_address 1946 / 枚举 718 / subscribe_audio 624 / 合计 4552`。

**结论：特征查询确实省了 292 ms（147+145 → 0），但总时长反而从 2.80 s 涨到
3.80 s。** 新增瓶颈有两条：

- `subscribe_audio` 648 ms：这是本会话**第一次 CCCD 写**。`subscribe_control`
  紧随其后只要 23 ms，说明不是订阅本身慢，而是「新特征/新服务的首次 ATT
  交互」在冷链路上要等若干连接事件。把三次查询合并后，这段等待从「被查询
  吸收」变成「暴露在订阅上」。
- `remote_battery` 681 ms：改 Cached 只省掉了服务发现，CCCD 写仍要 ~0.6 s ——
  它和 audio 订阅是同一笔「首次交互」成本，且电量纯属展示信息。

## 第二轮修复（1.11.2）

电量订阅与型号枚举**移出握手关键路径**：`BleSession::connect` 只发
`capabilities_request` 就返回，并置 `enrich_at = now + ENRICHMENT_DELAY(500ms)`；
worker 主循环把 `enrich_at` 并入 `nearest_deadline`，到期调用
`BleSession::run_enrichment`（先 battery notify，失败回落 60s 缓存轮询，再补型号）。
新增日志 `connection_enrichment phase=requested|completed ... battery_notify= elapsed_ms=`。

预期：`ble_connect completed` 从 3798 ms 降到 ~3000 ms（去掉 681+120 ms），
且「就绪」不再等电量；电量最多晚 0.5 s 出现。

## 第三轮（1.11.2 真机，2026-12-13 13:44）—— 目标达成

用户装 1.11.2 后启动应用并按语音键，日志（`attempt=0`，链路已 connected）：

```text
05:44:32.914 attempt=0
05:44:33.343 device_from_address     304 ms   （此前两次 1049/1946，本次回落）
05:44:34.227 service_ready            860 ms
05:44:34.930 ble_atvv_characteristics 702 ms
05:44:35.574 subscribe_audio          638 ms   （仍是首次 ATT 的固有成本）
05:44:35.597 subscribe_control         22 ms
05:44:35.603 capabilities_request       2 ms
05:44:35.604 ble_connect completed   2690 ms   ← 目标 ≤3000，passed
05:44:36.108 connection_enrichment requested（+500ms，就绪之后）
05:44:36.428 电量 level=60（notify + initial_read 6ms）
05:44:36.614 connection_enrichment completed elapsed_ms=505 battery_notify=true
```

语音侧同时确认 `passed`：`45.023 voice_begin source=stream_start` →
`45.072 chord_press ok session=89` → `49.877 audio_session finish`，
75,840 samples / 4,854 ms / `voice_audio_rate result=full rate_hz=15624`。

结论：**握手 2690 ms 达标**，电量与型号不再参与关键路径（合计 505 ms 挪到就绪之后）。
仍存在的固有成本是 `subscribe_audio` 的 ~0.6 s 首次 ATT 交互；若以后还要更短，
下一步只能动它或进程启动本身（启动→attempt 开始约 1.3 s，属 Tauri 初始化）。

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
- 1.11.2（enrich 延后）：`cargo check --all-targets` **passed**、
  `cargo test -p sayall-windows --lib` **passed**（780 passed / 0 failed / 26 ignored；
  首轮跑出现一次 `button_mapping::app_switcher_...` 并发偶发失败，单独跑与重跑全量均
  passed，与本次改动无关）、`rustfmt --check ble.rs` **passed**。
- 本地测试包 1.11.2 → `passed`：48,013,329 B，SHA256
  `42092afb100c070a944d4526a149c8c3503a4e3a6e377187640fe5141d35517f`；
  FileVersion 1.11.2、21 资源全嵌入、许可页 PASS、frida/helper 0；静默安装 exit 0，
  安装版版本 1.11.2。
- 真机「按键 → 就绪 ≤ 3 秒」→ **passed**（1.11.2，`ble_connect completed elapsed_ms=2690`；
  语音同次 `passed`：7,5840 samples / full rate）。

## 未覆盖边界

- 启动首轮 7.7 s 空转未改：`link_status=disconnected` 时先扫描再开门，会在
  「遥控器已被 Windows 连上、因此不广播」的场景里被缺席门误判，最长 40 秒不建链。
  该权衡见 `should_skip_absent_connect` 的现场注释，需另案评估。
- 遥控器休眠期间不广播的等待（本次 18.4 s）应用侧无法压缩，只能靠连接页提示
  引导用户按键。
