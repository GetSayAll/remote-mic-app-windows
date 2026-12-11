# BthPort ETW 三键采集 Spike（2026-12-04，RC003 / Windows 11 26200）

对应计划 Phase 0 的 ETW spike：验证 RC003 返回/音量± 的 ATT 报告能否通过
BthPort ETW（Event 402）读到，以及载荷是否完整。

## 结论：RC003 通过

| 检查项 | 结果 |
|---|---|
| Provider / Event / Keyword | `8a1f9517-3a8c-4a9e-a018-4f17a200f277` / 402 / `0x8000000000000000`（HCIRAW）有效 |
| 事件量 | 120 秒 170 条 Event 402（重启后版本） |
| 0x0064 三键报告 | **40 条完整 8 字节通知**：`00 00 F1 …` 返回 ×15、`00 00 80 …` 音量+ ×2、`00 00 81 …` 音量− ×2、全零松开 ×20 |
| 额外发现 | `00 00 3E …`（F5，语音键）×1 同样走 0x0064——语音键边沿也能从 ETW 读到 |
| 载荷完整性 | **完整**（需系统重启使 `EtwLogSensitiveData=1` 生效；仅适配器重启不够） |
| ACL 绑定 | **可行**：严格重叠的「GATT 探针 + 采集」中，同一条连接（句柄 0x0200）上同时出现（a）服务发现响应（Read By Group Type 0x11 / Read By Type 0x09，含 AB5E01 服务 0x0300–0x0308 与 8A7A 供应商服务 0x0500–0x050D 的 UUID）与（b）0x0064 通知；出站 ACL（type=4）本机也可见 |
| 报告形状 | 与上游一致：头两字节修饰/保留位为零，后续为 6 字节 usage 槽 |

## 现场记录

- 两轮采集（重启前/后）对照：
  - 重启前：5647 条事件；0x0064 通知被**脱敏**为 3 字节 ATT 头（`1b 64 00`，
    l2capLength=11），与用户按放时间对应 → 机制可见、载荷不可读。
  - 重启后：170 条事件；0x0064 通知带完整 8 字节值 → 机制与载荷均可用。
- 注册表：`HKLM\SYSTEM\CurrentControlSet\Services\BthPort\Parameters`
  `EtwLogSensitiveData=1`、`MaxEtwBytes=1024`、`EtwDropLargeEvents=0`（原值全缺失，
  备份 `C:\ProgramData\SayAll\etw-spike\backup-20261204-185119.json`）。
- 适配器：MediaTek Bluetooth Adapter（`USB\VID_0E8D&PID_7920&MI_00\6&1E2E9C7&1&0000`）。
  `Disable-PnpDevice` 报"不支持"但会留下 **Code 22 禁用**状态，重启后需
  `pnputil /enable-device` 恢复；`Enable-PnpDevice`/`Restart-PnpDevice` 在该
  PowerShell 版本不可用。适配器级重启不能让配置生效（`pnputil /restart-device`
  返回 3010）——本机必须重启系统。
- RC003 为 **BLE HOGP** 形态（HID 子设备 InstanceId 前缀 `HID\{00001812-...}`），
  0x0064 不在 WinRT 可见 GATT 表中（HID 服务由系统占用，报告经 kbdhid 的
  CCCD 订阅流入），与上游结论一致。
  - **2026-12-09 注（已真机判定）**：「经 kbdhid 的 CCCD 订阅」是对现象的
    间接描述，不是订阅者归属结论。当日 Phase 1b/2 把键盘子设备改绑为
    `HID-compliant device`（null service）后，ETW 仍收到 0x0064 的全部 8 键/
    三键/语音报告；订阅由 HOGP 传输层维持，不依赖 `kbdhid`。详见
    `2026-12-09-rc003-double-fire-prior-art.md` §4.1/§4.2。

## 待办（关闭 spike 前）

1. ~~系统重启后复采确认 8 字节报告~~ ✅（2026-12-04 19:04–19:06）。
2. ~~采一次「GATT 探针 + 三键」组合，验证地址→ACL 句柄绑定~~ ✅（第 6 轮：
   同句柄 0x0200 上同时有 AB5E/8A7A 服务发现响应与 0x0064 通知；type=4 出站可见）。
   注意 0x0064 不在 WinRT 可见服务内（隐藏在系统占用的 HID 服务段，HOGP），
   绑定应使用「发现响应中的已知 UUID + 同句柄通知」而非直接订阅 0x0064。
3. RC001 判定：**deferred**（2026-12-04 用户决定跳过；下次需要重新 `-Enable`
   并重启系统后验证）。
4. ~~验证完成后按备份恢复注册表~~ ✅（2026-12-04 19:12，`-Restore`：
   三项值均回到缺失态，`configured=False`）。注意：注册表已恢复，但内核
   已加载的敏感日志配置在下一次系统重启后才真正卸载。

## 工具

- `tools/etw-spike/read-bthport-etw.ps1`：状态/启用/恢复/采集/解析。
- `tools/etw-spike/BthPortGattProbe`：WinRT GATT 枚举与连接探针（构建后需 .NET 10 运行时）。

隐私说明：本记录只保留结论与脱敏片段；完整 .etl / XML 不入库（含机器级 BLE 载荷）。
