# 1.9.89 豆包语音失效：手机语音服务部署在驱动确保步骤崩溃

- 发现日期：2026-12-13
- 状态：调查中（根因步骤已确认；崩溃原因待完整堆栈）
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
- 未确认：`PhoneHidBroker.exe --install-driver` 在该机器上以 CLR 致命错误
  退出的具体原因（HIDMaestro v2.3.0 usbip 驱动安装在全新机器上的路径；
  该组合此前只在 Windows 11 真机验收，Win10 客户端为 deferred）。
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
- 迁移加固：旧 perUser 安装在 HKCU 卸载项缺失时按默认目录兜底清理，
  并移除旧自启动与快捷方式；结果写入
  `%ProgramData%\SayAll\install-migration.log`（固定标记，不含用户路径）。
- 向导：豆包在设备级语音通道未就绪时，工具步骤直接阻断
  （`tool.service_not_ready`）；语音尝试新增
  `voice.service_not_ready` 终态，优先于「检测到键盘输入」，文案指向
  重新运行安装包；应用启动时把安装器状态落一行诊断日志
  （`phone_voice_service installer_status=...`）。

## 验证

- 自动化：前端单测（语音尝试分类 / 门禁 / 文案）、Rust 契约测试
  （安装器宏与部署脚本的取证件）、`cargo test/fmt/check`：见提交内命令结果。
- 真机：**deferred**。需要一台 Windows 10 19045（或问题机）复跑
  1.9.19→1.9.89 应用内升级 + 向导语音，并用新的完整输出定位驱动崩溃。

## 隐私检查

- 本文不含用户名、蓝牙地址、语音内容或凭据；安装目录路径已脱敏为
  `<INSTDIR>`。安装器新增日志只写固定标记与退出码。
