# SYSTEM 令牌跨会话拉起的 ETW 采集器秒退时看守不回落用户令牌（issue #603）

- 发现日期：2026-12-19（上游 issue #603）；修复 2026-12-26
- 状态：已修复（自动化 passed；受影响机器真机复测 deferred，需新包）
- 影响范围：v1.9.95（`042a8630`）～ 2.0.5 及此前 main（`Program.cs`/`UserSessionLauncher.cs` 自 1.9.95 起未改）；Windows 11 Build 26300；上游报告为 RC001（三键 ETW 采集器链路同 RC003）；上游环境含火绒安全
- 功能点：SayAllService ETW 采集器看守（`tools/phone-hid-broker-service`）
- 现象：服务以 SYSTEM 令牌跨会话（session 0 → 1）拉起 `sayall-bth-etw-collector.exe` 成功（launcher 日志有 `started ... token=system`），但子进程在写 `sayall-bth-etw.log` 前即退出；看守每 5 秒无限重试 SYSTEM 令牌，`sayall-etw-launcher.log` 累积到 1.2 MB；返回 / 音量+ / 音量− 三键无响应。
- 复现条件：上游机器 Windows 11 `10.0.26300` + Realtek 蓝牙 + 火绒安全；同 build 的本机（2.0.25）SYSTEM 令牌启动正常，无法复现。
- 正常预期：SYSTEM 令牌路不可用时看守自动回落用户提权令牌（上游实测管理员提权令牌手动运行采集器可稳定工作并即时恢复三键）；重试与日志有界。

## 证据（来自 issue #603）

```text
sayall-etw-launcher.log（每 5 秒循环）:
started pid=... session=1 token=system
...

主程序日志:
three_key_etw result=started mode=service gate=production
three_key_owner from=disabled to=legacy epoch=0 reason=legacy_fallback
three_key_etw action=release reason=owner_legacy

关机停止日志:
logman stop SayAllBthPortEtw -ets → exit=-2144337918 (0x80300002，会话从未创建)
```

## 根因

已确认（代码缺陷，v1.9.95 → 2.0.5 未变）：

1. `EtwSupervisorLoop` 只要 `CreateProcessAsUserW` 成功就视为拉起成功，之后只查存活，不记录退出码与存活时长；
2. 回落用户令牌只发生在 `CreateProcessAsUserW` 直接失败时（`TryStart` 内部）；子进程「创建成功但秒退」时永久按 SYSTEM 令牌每 5 秒重试，不会改道用户令牌；
3. `sayall-etw-launcher.log` 每次 `Note` 直接追加，无轮转/限流。

仍未知：该机器上 SYSTEM 令牌子进程在 `main()` 前退出的具体环境原因（上游未提供退出码 / WER；本机同 build 正常，无法复现）。本次在 launcher 日志补充 `child-exit ... code=... lived_ms=...`，复现机器升级后可直接读到退出码。

## 修复

1. `tools/phone-hid-broker-service/EtwTokenPolicy.cs`（新增）：连续秒退（存活 < 10s）两次即翻转令牌模式（SYSTEM ↔ 用户），活过观察窗清零计数；连续秒退退避 5s→10s→20s→40s→60s 封顶。
2. `tools/phone-hid-broker-service/Program.cs`：`EtwSupervisorLoop` 接入策略；退出时把退出码与存活时长记入 launcher 日志；`TryStart` 报告实际使用的令牌（含内部回落）。
3. `tools/phone-hid-broker-service/UserSessionLauncher.cs`：`Note` 可被看守调用并按 512 KiB 轮转到 `sayall-etw-launcher.log.1`；用户令牌启动行补 `token=user`。
4. `tools/phone-hid-broker-tests`：链接策略文件并补策略用例。

## 验证

- `D:/Apps/dotnet10/dotnet.exe build tools/phone-hid-broker-service -c Release` → passed（0 warnings / 0 errors）
- `D:/Apps/dotnet10/dotnet.exe run --project tools/phone-hid-broker-tests` → passed（含新增 `Etw token policy tests passed`）
- 受影响机器（火绒 + Realtek + Build 26300）升级新包后三键恢复 → **deferred**（需含本修复的构建）

## 隐私检查

仅保留上游 issue 的通用环境信息与日志字段；无个人路径、设备身份或凭据。
