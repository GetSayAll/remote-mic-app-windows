# perMachine 安装器把用户作用域信号文件写进 ProgramData，升级被 RC003 助手卡死

- 发现日期：2026-12-04
- 状态：已修复（待安装器换版真机复验）
- 影响范围：perMachine 安装模式（#488 起）的 1.9.28+ 安装器；升级自 perUser 版本或任何安装了 RC003 助手的机器；静默与交互安装均受影响
- 功能点：安装器 hooks（停助手 / 升级清理 / 重授权凭证 / 维护卸载待决）
- 现象：1.9.27（perUser）静默升级到 1.9.28（perMachine）时安装器以退出码 2 中止；`C:\Program Files\无线麦 SayAll` 只剩空目录；注册表无新条目
- 复现条件：RC003 助手（sayall-helper.exe --follow-app）在跑 → 对 1.9.28 perMachine setup 执行 `/S`
- 正常预期：安装器写 `%LOCALAPPDATA%\SayAll\rc003-capture-stop`，助手 ≤2s 内退出，安装继续
- 证据：
  - `C:\ProgramData\SayAll\rc003-capture-stop`（4 字节 "stop"，2026-12-04 14:26:54）——位置错误实锤
  - 助手诊断日志（`%LOCALAPPDATA%\SayAll\Logs\login-diagnostic-2.log`）该时段无 `[STOP-SIGNAL]`；助手循环每 ~2s 轮询用户路径
  - 计划任务 `SayAll RC003 Helper` 的 Action 为 `...sayall-helper.exe --follow-app`（会轮询该信号）
- 根因：perMachine 安装器在 `SetShellVarContext all` 作用下运行，NSIS 会把 `$LOCALAPPDATA` 解析为 `C:\ProgramData`。`installer-hooks.nsh` 里的全部用户作用域文件（rc003-capture-stop / rc003-upgrade-cleanup / rc003-reauth-required / rc003-uninstall-pending / rc003-uninstall-cleanup）因此写/读到错误目录；助手与应用按真实用户路径读写，双方永远看不到对方。助手不退出 → `SayAllStopHelper` 8s 预算耗尽 → 裸 `Abort`（静默退出码 2）
- 修复：`installer.nsi` 定义 `SayAllUserScopeBegin/End`（进入 current、按 INSTALLMODE 恢复）；`NSIS_HOOK_PREINSTALL` / `NSIS_HOOK_PREUNINSTALL` 整体包裹。路径字面量不变，助手/应用侧零改动。契约测试 12 项通过
- 未覆盖边界：perMachine 下从"无旧安装"的全新安装路径未单独复验；`-RemoveDriver` 等卸载扩展仍为 deferred
