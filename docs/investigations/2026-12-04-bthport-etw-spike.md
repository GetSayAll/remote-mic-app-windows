# BthPort ETW 三键采集 Spike（2026-12-04，RC003 / Windows 11 26200）

对应计划 Phase 0 的 ETW spike：验证 RC003 返回/音量± 的 ATT 报告能否通过
BthPort ETW（Event 402）读到，以及载荷是否完整。

## 结论

| 检查项 | 结果 |
|---|---|
| Provider / Event / Keyword | `8a1f9517-3a8c-4a9e-a018-4f17a200f277` / 402 / `0x8000000000000000`（HCIRAW）有效 |
| 事件量 | 120 秒 5647 条 Event 402（LE Meta 4419、ACL 1228） |
| RC003 三键报告 | **可见**：24 条 ATT 通知 `1b 64 00`（句柄 0x0064），与用户 6 次按放（12 组边沿）时间精确对应 |
| 载荷完整性 | **仍脱敏**：8 字节报告被截为 3 字节 ATT 头（l2capLength=11，值被剥离）；`EtwLogSensitiveData=1` 已写入但 BthPort 需重启系统才生效（`pnputil /restart-device` 返回 3010） |
| ACL 绑定 | 本轮连接句柄 0x0022；地址→句柄绑定（GATT 探针）待 Phase 2 实现时另行验证 |
| 其他观察 | 另有 0x001F（6 字节值脱敏，周期约 1s）与 0x0030（电量 1 字节，未脱敏）通知 |

## 现场记录

- 采集：`tools/etw-spike/read-bthport-etw.ps1 -Capture -Seconds 120`（提权 logman 实时会话 + tracerpt 解析）。
- 注册表：`HKLM\SYSTEM\CurrentControlSet\Services\BthPort\Parameters`
  `EtwLogSensitiveData=1`、`MaxEtwBytes=1024`、`EtwDropLargeEvents=0`（原值全缺失，
  备份 `C:\ProgramData\SayAll\etw-spike\backup-20261204-185119.json`）。
- 适配器：MediaTek Bluetooth Adapter（`USB\VID_0E8D&PID_7920&MI_00\6&1E2E9C7&1&0000`）；
  `Disable-PnpDevice` 不支持，`pnputil /restart-device` 返回 3010（需重启）。
- RC003 为 **BLE HOGP** 形态（HID 子设备 InstanceId 前缀 `HID\{00001812-...}`），
  0x0064 不在 WinRT 可见 GATT 表中（HID 服务由系统占用，报告经 kbdhid 的
  CCCD 订阅流入），与上游结论一致。
- 预期报告（上游实测）：按下 `00 00 F1/80/81 00 00 00 00 00`，松开全零；
  待重启后复采确认本机同构。

## 待办（关闭 spike 前）

1. 系统重启后再次 `-Capture`，确认 0x0064 值为完整 8 字节且 F1/80/81/全零可辨。
2. 采一次「GATT 探针 + 三键」组合，验证地址→ACL 句柄绑定与 0x0064 归属。
3. RC001 同项判定（至少记录是否可用）。
4. 验证完成后按备份恢复注册表原值（`-Restore <backup.json>`），并记录恢复结果。

## 工具

- `tools/etw-spike/read-bthport-etw.ps1`：状态/启用/恢复/采集/解析。
- `tools/etw-spike/BthPortGattProbe`：WinRT GATT 枚举与连接探针（构建后需 .NET 10 运行时）。

隐私说明：本记录只保留结论与脱敏片段；完整 .etl / XML 不入库（含机器级 BLE 载荷）。
