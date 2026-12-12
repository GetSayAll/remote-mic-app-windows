# 旧 perUser 版 `.sayall` 关联残留在 HKCU，双击文件无反应

- 发现日期：2026-12-13
- 状态：已修复（安装器钩子 + 契约测试；待下次安装包真机复验）
- 影响范围：从 perUser 版升级到 perMachine 版、且 HKCU 仍留有旧关联的机器；`.sayall` 双击打开键位方案导入
- 功能点：`.sayall` 文件关联（键位方案导入入口）
- 现象：双击 `.sayall` 文件没有任何反应：应用不启动/不置前，键位方案页不打开
- 证据：
  - `HKCU\Software\Classes\.sayall` 默认值 = `SayAll 键位方案`，其 `shell\open\command` = `"C:\Users\<user>\AppData\Local\无线麦 SayAll\sayall-windows-app.exe" "%1"`；该 exe 已随旧 perUser 安装被删除
  - `HKLM\Software\Classes\.sayall` 指向正式安装 `C:\Program Files\无线麦 SayAll\sayall-windows-app.exe`
  - HKCU 的旧卸载键已被 `SayAllRemoveLegacyPerUserInstall` 清掉，旧关联因此成为孤儿
- 根因：Explorer 解析文件关联时 **HKCU 优先于 HKLM**。旧 perUser 安装器把关联写在 HKCU；切换到 perMachine 后，卸载/清理只按自己的 SHCTX 处理 HKLM，HKCU 旧关联无人清理。删除 HKCU 残留后双击立即恢复；应用侧接收链路（pending 文件 + 第二实例命名事件）本身正常
- 修复：
  - `installer-hooks.nsh` 新增 `SayAllRemoveLegacyUserFileAssociation`：仅当 HKCU `.sayall` 的打开命令逐字等于 `"<LOCALAPPDATA>\<产品名>\sayall-windows-app.exe" "%1"` 时删除该 ProgID 与默认值；用户自定义关联、指向当前安装的关联不动。只对 `perMachine` 构建生效（perUser 安装的有效关联不能被误删）。用 `ReadEnvStr LOCALAPPDATA` 取真实用户目录，规避 `SetShellVarContext all` 把 `$LOCALAPPDATA` 解析成 `C:\ProgramData` 的问题。调用点在 `NSIS_HOOK_POSTINSTALL` 的旧 perUser 清理之后
  - `scripts/test-windows-installer-file-association.ps1`：用 makensis 把真实 `installer-hooks.nsh` 编成只执行该宏的安装器夹具，断言「旧残留删除 / 其他 App 关联不动 / 无关联空操作 / perUser 构建不清理 / POSTINSTALL 已挂接且排在旧清理之后」。夹具按真实 `installer.nsi` 的 include→`!define` 顺序编译，同时证明宏体内的 `!if` 在插入期求值
- 验证：脚本全部 11 项断言 PASS（连续两轮）；测试后 HKCU 无残留、HKLM 关联不变
- 未覆盖边界：
  - 提权安装器只能清理当前提权用户的 HKCU；同一台机器上其他系统账户各自的旧关联无法在安装时清理（需该户重装或后续做应用侧自愈，未实现）
  - `Explorer\FileExts\.sayall\UserChoice` 若被用户显式固定过，会覆盖 Software\Classes 的默认值；本用例不处理 UserChoice（Windows 对其有哈希保护，删除属非常规操作）
  - 当前配置为 `installMode: perMachine`；如未来切到 `both`，本清理的编译期守卫会使其不执行，需按运行期 MultiUser 选择补判断
