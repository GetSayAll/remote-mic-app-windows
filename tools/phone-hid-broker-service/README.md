# phone-hid-broker-service

显式启用的 Windows x64 内部测试服务（SYSTEM），以真实 SCM 宿主拉起 `PhoneHidBroker.exe --relay auto --service`。SayAll 与管道持有者保持标准用户；正式 NSIS 安装器尚不安装此组件，产品化继续由 Issue #479 跟踪。

## 安装与回滚

使用 Windows PowerShell 5.1；构建需要 .NET 10 SDK。先松开手机语音键，再在管理员 PowerShell 中运行：

```powershell
.\tools\phone-hid-broker-service\install-service.ps1 -DotnetExe dotnet
```

也可用 `-SourceDir <完整发布目录>` 安装已有的 broker + service 自包含 win-x64 合并载荷。仅有两个 EXE 不够，依赖、运行时、profiles 与完整 licenses 必须齐全。

- 默认位置：`%ProgramFiles%\SayAllPhoneVoiceTest`；令牌和日志在 `%ProgramData%\SayAllPhoneVoiceTest`。
- 顺序：源预检 → 同盘 stage → 文件数/逐文件哈希核对 → stage 复检 → 停服务 → 目录切换 → 启动并核对本轮 `session-lock watchers=ready`。
- 已有服务的命令行和 SYSTEM 账户必须与预期一致；已有注册、令牌内容和 ACL 保留。初始化日志只证明执行者初始化，不证明 holder 鉴权、按键效果或豆包上屏。
- 回滚：将支持同一 `--relay auto` 和初始化日志契约的完整旧载荷传给 `-SourceDir`。候选启动失败时恢复旧目录及先前运行状态；恢复失败会明确报告备份位置。
- 停止超时不替换载荷，不强杀主程序。旧版服务宿主曾有 `StopPending` 死锁；一次性迁移须先确认没有按住，再由获授权维护者核对服务/PID/路径后恢复，安装脚本不会自动强杀它。
- `previous-*`、`failed-*` 和未激活的 stage 保留，清理前核对并移动到回收站。`-Uninstall` 只移除服务、保留文件与令牌；不要用 `-PurgeData` 清理证据或共享驱动。
- 安装后仍需标准用户启动 holder，再用 `SAYALL_TEST_PHONE_HID_PID=<holderPID>` 启动 SayAll；不是普通用户零工装交付。

## 固定驱动校验

固定 HIDMaestro 2.3.0（MIT）及内嵌 usbip-win2 0.9.8.1 x64（BSD-2），保留完整第三方声明。未修改的上游微软签名驱动无需自行重新签名；SayAll 应用/安装器签名另行处理。

```powershell
.\tools\phone-hid-broker-service\install-service.ps1 -SourceDir <完整发布目录> -VerifyOnly
.\tools\phone-hid-broker-service\verify-driver-package.ps1 -SourceDir <完整发布目录> -VerifyKernelSignature
```

`-VerifyOnly` 无需管理员，校验依赖、固定 SDK/许可/驱动哈希和 CAT 系统信任。`-VerifyKernelSignature` 额外要求 Windows SDK 的 x64 `signtool.exe`（可用 `-SignTool` 指定），检查 SYS/INF 的内核策略和目录成员关系。仅解出临时验证文件，不安装驱动、不添加证书。脚本使用 .NET Framework reflection-only API，不适用于 PowerShell 7。

## 回归验证

```powershell
.\tools\phone-hid-broker-service\test-install-service.ps1
.\tools\phone-hid-broker-service\test-driver-package.ps1 -SourceDir <完整发布目录>
dotnet run --project tools/phone-hid-broker-tests -c Release
.\tools\phone-hid-broker-service\test-service-lifecycle.ps1 -ServiceSource <服务发布目录> -FixtureSource <测试程序发布目录>
```

最后一条加 `-Scm` 需管理员，仅注册唯一命名的无 HID 夹具服务，验证三轮启停和子进程退出；不操作现有语音服务。安装状态机矩阵的 SCM 接口是模拟的，不能代替现有服务换版测试。

服务当前有锁屏观察、睡眠事件订阅和断链释放；多用户/RDP、纯不锁屏待机及第三方输入法效果须分别验收。具体本机证据与未覆盖项见 [WindowsPhoneDoubao](../../Testing/WindowsPhoneDoubao.md)。

## 动作注入通道（D2 × UIPI，2026-12-13）

`PhoneHidBroker.exe` 在 `--relay` 模式下并行维护第二条通道：应用创建
`\\.\pipe\SayAll.ActionInject.v1.<pid>`，broker 按同一个 `relay.allow`
（路径 + SHA-256）校验属主、反连并出示 `relay.token` hello，随后把
`T` + mods/hold/usages 请求经 HIDMaestro 虚拟键盘提交为“按下 → 保持 → 释放”。

- 用途：D2 改绑后映射动作由应用注入复现；应用为普通权限时，管理员窗口前台的
  SendInput 会被 UIPI 静默丢弃，本通道与物理键盘等价、不受 UIPI 限制。
- 与语音 hold 共用键盘槽位：语音按住期间注入请求最多等 400ms，超时回 `E`
  （busy，不排队、不打断语音）；注入 always-release，崩溃不挂键。
- 协议与边界见 `docs/investigations/2026-12-13-d2-uipi-action-injection-service.md`，
  单测在 `tools/phone-hid-broker-tests`（Action injection protocol tests）。
