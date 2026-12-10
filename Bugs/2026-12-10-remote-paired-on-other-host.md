# 遥控器在别的电脑上配对后，本机无限重连且只提示「连接出现问题」

- 发现日期：2026-12-10（用户现场；日志取证窗口 2026-12-10T01:33Z–01:54Z，取这份快照时
  重连仍在继续，`ble_connect` 最后一次失败在 01:58Z）
- 状态：已修复；**根因与恢复路径真机 `passed`（RC001，2026-12-10T03:13Z）**；
  RC003 未验证（`deferred`）；排查卡 UI 仅自动化覆盖（见「验证」）
- 影响范围：1.9.19（`3914a31c`）；Windows 10.0.19041 x64；RC001 真机；连接页
  （非首次设置向导）
- 功能点：连接页状态文案与长时间重连排查提示
- 现象：遥控器拿到另一台电脑上配对过，拿回本机后应用持续自动重连但不恢复，
  连接页状态行一直是「连接出现问题，请稍后重试。」，用户无法判断要删配对还是继续等
- 复现条件：同一支遥控器在别的主机上完成配对（遥控器侧的绑定关系被新主机覆盖），
  回到本机、本机仍保留旧配对记录时启动应用
- 正常预期：持续重连的同时给出可执行步骤；提示「如果最近在别的电脑上配对过，
  需要删除本机配对后重新配对」

## 证据

同一份 `sayall-diagnostic.log`（`pid=10896`，1.9.19，UTC）：

| 事实 | 日志 |
| --- | --- |
| 系统从休眠恢复，随即开始重连 | `01:33:03 resource_probe reason=system_resume` → `ble_connect phase=requested reconnecting=true attempt=0` |
| 配对记录仍在、设备对象可创建 | `01:33:07 ble_device phase=access … is_paired=yes is_enabled=no`；`ble_device phase=created link_status=disconnected` |
| **链路一次都没建立** | 整段 `ble_link phase=observer` 只有 `registered`/`released`，`ble_link phase=observed` **0 条** |
| 服务发现失败 | `01:33:15 ble_service_path … terminal_result=failed error_code=gatt_unreachable gatt_status=1`；`raw_error=发现 ATVV 服务返回状态 1` |
| 目标不在空口广播 | `01:34:27 ble_adv phase=completed reason=target_absent seen=no target_advertisements=0 total_advertisements=29`（同一窗口内其它设备 29 条广告 → 无线电正常） |
| 遥控器按键通道不在场 | `01:33:12 raw_input scan … remote_paths=0 matched_device_count=0 target_known=yes reason=no_remote_hid` |
| 规模 | 01:33:15–01:54:23 共 **39 次**重连失败（截至取证快照；此后继续失败），全部 `error_code=gatt_unreachable`，无一次成功 |
| 用户重启过一次应用 | `01:34:28 pid=9724 app_lifecycle event=process_start` → `single_instance … result=failed`（已有实例在跑，重启没生效） |

对照：2026-12-07 同一支遥控器的健康恢复是 `ble_device phase=created link_status=connected`
（遥控器自己连回 Windows），本段从来没有出现过这种形态。

## 根因

已确认：本机保留的配对记录指向的绑定关系在遥控器一侧已被另一台主机覆盖。Windows 仍能
用旧地址创建 `BluetoothLEDevice`（`is_paired=yes`），但链路层永远连不上——遥控器不再
以可连接状态面向本机（`target_absent`），所以既没有 `connected` 也没有断链事件。
这种情况下任何重试都不可能成功，必须在遥控器进入配对模式时重新做一次配对交换。

已确认（应用侧）：即便这种情况已经持续 25 分钟（取证快照时仍在继续），连接页仍只显示
`连接出现问题，请稍后重试。`（`src/pages/ConnectionPage.vue` 的 `phaseDetail` 只要
`lastError` 非空就返回这一句），既没有说明状态，也没有给出删除配对的步骤。
首次设置向导第②步早已有同类排查卡（含「在 Windows 蓝牙设置里删除这支遥控器」），
缺的只是连接页这一份。

仍未知 / 不可判定：本机无法区分「遥控器在别处配对过」与「遥控器休眠、没电或超出范围」
——两者在应用侧都表现为「配对记录在、链路从未建立、HID 不在场、目标不广播」。
因此提示文案把删除配对写在「如果最近在别的电脑、手机或电视上配对过」的条件分支里，
第一步固定是「按一下遥控器任意键唤醒」，避免遥控器只是睡着时让用户删掉有效配对记录。

## 修复

- 新增 `src/lib/reconnect-repair-hint.ts`：排查卡判据
  （`reconnecting && reconnectAttempt >= 5 && rawInput.phase === "awaiting" &&
  matchedDeviceCount === 0`，与向导重连排查卡同一阈值 ≈ 60 秒）、标题/说明/两步文案，
  以及 `repair_hint` 曝光与忽略事件（只落稳定 token）。
- `src/pages/ConnectionPage.vue`：
  - 连接页新增排查卡（新旧两套布局都渲染）：标题「遥控器没有响应这台电脑」，
    说明「如果这支遥控器最近在别的电脑、手机或电视上配对过……」，按钮「打开蓝牙设置」
    （`openWindowsSettings("bluetooth")`，只传固定枚举），步骤 ①按键唤醒 ②在 Windows 里
    先删除这支遥控器 → 同时长按「主页」+「菜单」重置蓝牙、重新配对连接（2026-12-10 用户
    指定顺序，不再要求按「TV」键）；鼠标/外接适配器那句 USB 2.0 建议作为最后一行小字保留。
  - 重连期间 `phaseDetail` 不再返回「连接出现问题，请稍后重试。」，改为
    「正在寻找遥控器（第 N 次自动重试）…」；其他失败相位保持原样。
  - 原来独立的「可以换一个 USB 接口再试」提示卡（2026-11-26）不再单独渲染：
    判据与排查卡相同，并排出现是两张互相竞争的提示；那句话并入了排查卡最后一行。
- `src/lib/i18n/en/connection.ts`：新增 5 条英文文案（含占位符 `{attempt}`）。
- `src/styles.css`：`.reconnect-repair-hint` 样式（动作在长说明之前，仿向导卡片）。
- 未改后端、未改重连节奏、未新增提权或自动删除配对的动作。

## 验证

- `vitest run src/lib/reconnect-repair-hint.test.ts`：`passed`（6 例：判据四态、
  「第一步不含删除」「删除只出现在条件分支」、英文翻译齐全）
- `vitest run src/pages/ConnectionPage.test.ts`：`passed`（58 例，含新增 3 例：
  按键通道缺席时卡片与步骤出现且状态行不再是无信息量文案、通道就绪不打扰、忽略后消失）
- 全量前端：`vitest run` → `passed`（57 个测试文件 / 770 通过 / 10 跳过；基线为
  同步 main 1.9.86 之后的版本）
- `vue-tsc --noEmit`：`passed`（退出码 0，无输出）

### 真机（2026-12-10T03:12–03:13Z，RC001，`pid=10896`）

用户按「删除配对 → 重新配对」操作，日志给出完整前后对照：

| 时间 | 事实 |
| --- | --- |
| 01:33–03:12 | 重连继续失败；`ble_device phase=access … is_paired=yes`（03:12:31 之前一直是 yes） |
| 03:12:31.689 | **`is_paired=no`** —— 本机配对记录已被删除（此前的候选清单里从未出现过这个值） |
| 03:12:39.972 | 删除后的最后一次失败：`attempt=10 error_code=gatt_unreachable`（旧地址仍在重试） |
| 03:12:58.693 | 连接页扫描：`ble_scan filter total_paired_count=1 supported_count=1` / `found_count=1` —— **重新配对已生效** |
| 03:12:59.904 | `raw_input scan … matched_device_count=1 target_known=yes reason=matched` + `device_change action=device_arrived phase=ready` —— 遥控器按键通道回来了 |
| 03:13:00.124 | `ble_connect_stage stage=device_from_address passed`；`ble_device phase=created link_status=connected`；`is_paired=yes` |
| 03:13:01.140 | `ble_service_path … characteristic_probe terminal_result=passed` |
| 03:13:02.267 | **`ble_connect phase=completed terminal_result=passed attempt=0`** |
| 03:13:36–03:13:38 | `remote_battery level=59 connection_generation=589`、`map_edges`/`map_fire button=Back`、`map_inject echo_delta=2` —— 按键与映射恢复正常 |

结论：**根因判定 `passed`**（旧配对记录失效 → 删除并重新配对即恢复），与 01:33 段落里
「`is_paired=yes` 但 `ble_link observed` 全段为 0、`ble_adv target_absent`」的判据闭合。
`attempt=0` 且 `reconnecting=false` 说明这次是用户主动连接成功，不是重连自愈——与
「没有纯软件恢复路径」的判断一致。

- 排查卡 UI：`deferred` —— 本次是用户直接按经验操作，没等到第 5 次重连（60 秒）观察卡片
  是否出现，界面部分仍只有自动化覆盖（`ConnectionPage.test.ts` 的 3 例 + 优先级 1 例）。
- RC003：`deferred` —— 未做同一实验（需要第二支遥控器在另一台主机上配对）。

## 未做（下一步候选）

- 应用内「一键重新配对」：`DeviceInformation.Pairing.UnpairAsync()` + 扫描 +
  `PairAsync()`（ConfirmOnly）。可省掉用户去 Windows 设置里找设备，但删除配对不可逆，
  且遥控器必须先进入配对模式——必须由用户显式点击，不能自动执行。
- 自动恢复：没有可行路径。BLE 绑定是双向的，遥控器侧的长期密钥已被另一台主机替换，
  本机没有对方的密钥，也没有任何公开 API 能在设备不进入配对模式时重建绑定。
