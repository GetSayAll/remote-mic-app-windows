# 2.0.1 升级后误报「按键和语音还没有安装好」：安装器服务状态复查依赖 PATH

- 发现日期：2026-12-22
- 状态：已修复（自动化 passed）；重新出包后的应用内升级真机复验 deferred
- 影响范围：2.0.1 应用内升级；Windows 11；RC001 / RC003 不限；安装器进程继承的
  PATH 被第三方工具改写（Git for Windows / MSYS 的 `find.exe` 排在 System32 前面）
  的机器
- 功能点：安装器 POSTINSTALL 手机语音服务部署（`SayAllEnsurePhoneService`）与
  应用顶部「按键和语音还没有安装好」修复提示
- 现象：应用内升级到 2.0.1 后，顶部横幅和「无线麦已更新」弹窗同时提示
  「上次安装没有完成，遥控器按键和“语音输入工具”的语音暂时不能用。请点『修复』
  重新安装一次……」，但 `SayAllService` 实际在运行、中继也已连上当前应用。
- 复现条件：运行中应用的进程环境里，PATH 的 MSYS/Git `usr\bin`（自带 `find.exe`）
  排在 `C:\Windows\System32` 之前；此时执行应用内更新，安装器 POSTINSTALL 的
  服务状态复查误判。
- 正常预期：部署脚本成功后复查到 `SayAllService = RUNNING`，写
  `setup=ok / service=RUNNING`，应用不显示修复提示。
- 证据：
  - `%LOCALAPPDATA%\SayAll\phone-service-status.txt`（安装器 15:40:42 写入）：
    `setup=failed / exit=0 / service=STOPPED / dir=app`。
  - `%ProgramData%\SayAllService\install.log`：`phone-service setup exit=0`、
    `[deploy] completed backup=<应用目录>\service.previous-…`；部署脚本步骤日志
    `service_start attempt=1 result=ok`、`result=ok step=done`。
  - 服务进程自 15:40:38 启动后持续 `RUNNING`；`service.log` 有
    `relay-client=ready holder=<应用 PID>`，说明服务与中继实际正常。
  - 读取运行中应用进程环境：PATH 中 Git/MSYS 的 `mingw64\bin`、`usr\bin` 排在
    `C:\Windows\System32` 前面。
  - 复现实验（同一条复查命令）：干净 PATH（System32 在前）返回 0 并输出
    `STATE : 4 RUNNING`；Git `usr\bin` 在前时 `find` 命中 MSYS `find.exe`，报
    `find: 'RUNNING': No such file or directory` 并以 1 退出。
- 根因：`installer-hooks.nsh` 的 `SayAllEnsurePhoneService` 原先用裸命令
  `cmd /c sc.exe query SayAllService | find "RUNNING"` 复查服务状态，`cmd` /
  `sc.exe` / `find` 全部走 PATH 查找。PATH 被改写后 `find` 恒失败退出 1，安装器
  落入“存在但未运行”分支（`sc query` 自身返回 0），把正在运行的服务写成
  `STOPPED`，且脚本退出码为 0，于是状态文件为 `setup=failed / exit=0`。新版应用
  启动早期（中继尚未握手）读取该文件，`phone_service_repair_required` 为真，
  横幅与更新完成弹窗都带上了修复提示。
- 修复：
  - `src-tauri/windows/installer-hooks.nsh`：提取
    `SayAllQueryPhoneServiceRunning _service` 宏，`cmd.exe` / `sc.exe` /
    `find.exe` 全部改为 `$SYSDIR` 绝对路径（`cmd /c` 整条命令外层多包一对引号），
    不再依赖 PATH；`SayAllEnsurePhoneService` 改为
    `!insertmacro SayAllQueryPhoneServiceRunning "SayAllService"`。状态文件与
    `install.log` 的字段格式不变。
  - `src-tauri/src/lib.rs`：契约测试
    `installer_owns_phone_voice_service_lifecycle` 断言复查宏只使用 `$SYSDIR`
    绝对路径、禁止裸 `sc.exe query … | find`，并断言 `SayAllEnsurePhoneService`
    已挂接该宏。
  - `scripts/test-windows-installer-service-status-check.ps1`：用 `makensis` 把
    真实 `installer-hooks.nsh` 编进只执行复查宏的最小安装器；在 PATH 首位放三个
    恒 `exit 1` 的假 `cmd.exe` / `sc.exe` / `find.exe`，对正在运行的 `EventLog`
    复查，断言仍得到 `running=1 / state=RUNNING`。
  - `Bugs/2026-12-22-installer-service-status-check-path.md`：本记录。
- 验证：
  - Rust 契约测试 `cargo test -p sayall-windows-app --lib installer_owns_phone_voice_service_lifecycle`：
    修复前 FAILED（缺少复查宏），修复后 ok（passed）。
  - NSIS 夹具 `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/test-windows-installer-service-status-check.ps1`：
    修复前失败（宏不存在），修复后 10 项断言全部 PASS——基线 PATH 与坏 PATH 下
    均为 `running=1 / state=RUNNING`（passed）。
  - `cargo fmt --all -- --check`：passed。
  - 重新出包后的应用内升级（1.x/2.0.0 → 修复版）真机复验：deferred。
- 隐私检查：本文不含个人路径、用户名、蓝牙地址、语音内容或凭据；日志与路径
  均以环境变量占位符脱敏。
