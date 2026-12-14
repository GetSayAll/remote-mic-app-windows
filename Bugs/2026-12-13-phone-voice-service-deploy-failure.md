# 1.9.89 豆包语音失效：手机语音服务部署在驱动确保步骤崩溃

- 发现日期：2026-12-13
- 状态：已修复；Windows 10 问题机覆盖安装后客户确认语音与按键恢复正常（2026-12-14）
- 影响范围：1.9.89 Preview；Windows 10 22H2（19045）；RC001；豆包输入法
- 功能点：手机语音服务部署（SayAllService / PhoneHidBroker）与向导语音测试
- 现象：1.9.89 首次设置向导在语音测试步骤无法上屏，豆包语音条不出现；
  键盘输入正常。应用日志每次按键都是
  `voice_path unavailable reason=no_legacy_no_broker action=abort`。
- 复现条件：客户机从 1.9.19（per-user）升级到 1.9.89（per-machine）后，
  安装器 POSTINSTALL 的手机语音服务部署未成功；此后每次按语音键都会被
  明确中止。
- 正常预期：安装器在本机注册 SayAllService 并启动；应用启动时服务反连
  `SayAll.PhoneDoubaoRelay.v1.<pid>` 管道（`relay_accept result=ok`），
  豆包语音键经设备级虚拟键盘触发。

## 证据

- 应用日志（1.9.89，pid 20656/15224）：`relay_host result=started` 存在，
  但全程 0 条 `relay_accept result=ok`；voice session 20–39 全部
  `no_legacy_no_broker`，会话时长 25–33 ms。
- 升级前（1.9.19，12-11 02:30Z）豆包语音走 Frida 报告层合成：
  `voice_attempt ... path=report_layer synth_confirmed=true`。
- 客户回传的 `C:\ProgramData\SayAllService\install.log`（脱敏）：
  ```text
  phone-service setup exit=1
  [env] ... installDir=C:\Program Files\SayAllService
  [driver] PASS HIDMaestro=2.3.0 usbip=0.9.8.1 arch=x64 pinned=true ...
  [token] preserving existing content and ACL
  [allow] relay server pinned to <INSTDIR>\sayall-windows-app.exe
  PhoneHidBroker.exe : Fatal error.
      位置 <INSTDIR>\phone-service\install-service.ps1:333 字符: 15
      + $output = & $ExecutorExe --install-driver 2>&1 | Out-String
  ```
- 客户回传的 `sc query SayAllService`：1060（服务未安装）；
  `service.log` 不存在；`C:\Program Files\SayAllService` 不存在。
- 结论：部署脚本在 `Invoke-DriverEnsure`（`--install-driver`）一步中止，
  服务注册从未发生；`Fatal error.` 是 .NET 运行时级致命错误横幅，
  完整堆栈被安装器 nsExec 的捕获上限截断（约 1 KB），本次不可见。

## 根因

- 已确认：手机语音服务未部署成功 → 语音中继无人连接 → 1.9.89 退役 Frida
  合成后豆包语音彻底不可用（这是 frida-free 发布后的设计依赖）。
- 已确认（2026-12-14 客户复跑取证）：`PhoneHidBroker.exe --install-driver`
  不是驱动逻辑崩溃，而是 **.NET 10 apphost 的 CET 启动检查**。客户机
  Windows 10 22H2（19045）CPU 支持 CET，但系统不完整支持用户态影子栈，
  CoreCLR 直接 fail-fast：
  ```text
  exit=-2146233082 (0x80131506)
  Fatal error.
  Your Windows doesn't fully support CET. Please install all available Windows updates.
  ```
  `dumpbin -headers` 复核官方 1.9.89 载荷：`extended DLL characteristics
  00000001 / CET compatible`。与服务 shim 同因——即使驱动装上，
  `phone-hid-broker-service.exe` 也会在 SCM 启动时同样崩溃。
  官方口径与关闭方式：dotnet/runtime#108589（jkotas：非全补丁系统可关闭
  CET 支持）、dotnet/docs#42600（`<CETCompat>false</CETCompat>` 或系统
  exploit-protection 排除）；社区复现确认该开关有效。
- 关联但独立：同一台机器 12-13 17:52 有手动卸载/重装（`fresh_install`），
  配置目录被卸载器的「删除应用数据」勾选清空；与语音失效无因果关系，
  但同属 1.9.19 → 1.9.89 升级窗口。旧 per-user 1.9.19 未被清掉并在
  升级后又被启动 3 次（两套安装并存），已纳入本次迁移加固。

## 修复（本提交）

- 安装器：服务部署后独立复查 `sc query SayAllService`，把
  `setup/exit/service` 结果写入用户可读的
  `%LOCALAPPDATA%\SayAll\phone-service-status.txt`，并写入机器侧
  `install.log`；脚本成功但服务未运行时也给出可见失败。
- 安装脚本：自建 `install-service.log`（步骤 + 结果）；驱动确保改为
  `Start-Process -RedirectStandardOutput/-RedirectStandardError`，
  完整保留崩溃输出（`driver-install.out.txt` / `.err.txt`）；
  失败时记录 `result=failed step=<step>`；崩溃后自动重试一次（HIDMaestro
  支持从"已注册设备但驱动未装"的中断态续装）。
- **主修复**：`PhoneHidBroker.csproj` 与 `phone-hid-broker-service.csproj`
  按官方方式加 `<CETCompat>false</CETCompat>`，产物 apphost 不再带 CET
  标记，Windows 10 上不再触发 CoreCLR 的 CET fail-fast。
- 迁移加固：旧 perUser 安装在 HKCU 卸载项缺失时按默认目录兜底清理，
  并移除旧自启动与快捷方式；结果写入
  `%ProgramData%\SayAll\install-migration.log`（固定标记，不含用户路径）。
- 向导：豆包在设备级语音通道未就绪时，工具步骤直接阻断
  （`tool.service_not_ready`）；语音尝试新增
  `voice.service_not_ready` 终态，优先于「检测到键盘输入」，文案指向
  重新运行安装包；应用启动时把安装器状态落一行诊断日志
  （`phone_voice_service installer_status=...`）。

## 验证

- 产物：本地用 portable SDK 10.0.404 重新 publish 两个服务程序，
  `dumpbin -headers` 复查 `extended DLL characteristics = 00000000`
  （CET 标记已清除）；改动前为 `00000001 / CET compatible`。
- 自动化：前端单测（语音尝试分类 / 门禁 / 文案）、Rust 契约测试
  （安装器宏、部署脚本取证、两个 csproj 的 CETCompat 开关）、
  `cargo test/fmt/check`：见提交内命令结果。
- 问题机（Windows 10 22H2 19045）：**passed**（2026-12-14 客户确认语音与
  按键恢复正常）。客户侧日志（1.9.90 build `0172e206`）证据：
  `phone_voice_service installer_status="setup=ok exit=0 service=RUNNING"`
  （服务部署成功）、`relay_accept result=ok`（中继已连上）、向导语音测试
  `voice_attempt result=passed`、真实会话 `path=broker_alt voice_owner=broker`
  + `chord_press result=ok usage=0x00E6`（设备级右 Alt 注入成功）、
  `map_fire` 正常触发按键映射；1.9.90 运行段无 Fatal/relay 错误/语音中止。

## 隐私检查

- 本文不含用户名、蓝牙地址、语音内容或凭据；安装目录路径已脱敏为
  `<INSTDIR>`。安装器新增日志只写固定标记与退出码。
