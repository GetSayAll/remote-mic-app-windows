!include WinVer.nsh

!define SAYALL_MINIMUM_WINDOWS_BUILD 17763
!define SAYALL_DOWNGRADE_ERROR_LEVEL 1638
!define SAYALL_VB_CABLE_SERVICE_KEY "SYSTEM\CurrentControlSet\Services\VBAudioVACMME"
!define SAYALL_VB_CABLE_DOWNLOAD_URL "https://vb-audio.com/Cable/"

; ── 安装器许可页正文（2026-12-03）──────────────────────────────────────
;
; 正文是 Mac PKG 安装器许可页所用隐私政策的逐字快照，按安装器语言选择：
;   zh-Hans.txt ← remote-mic-app origin/main
;                 packaging/doubao-driver/distribution/Resources/zh-Hans.lproj/License.txt
;   en.txt      ← 同上 en.lproj/License.txt
; 更新日期、SHA-256 与来源提交见 license/license.lock.json。不要手工改写正文；
; 官网政策更新后重新从 Mac 仓库同步，并按 RELEASING.md 的安装器许可页节校验。
; ${__FILEDIR__} 是 NSIS 3 的“当前包含文件所在目录”，因此这里不依赖 makensis 的工作目录。
!define SAYALL_LICENSE_ZH "${__FILEDIR__}\license\zh-Hans.txt"
!define SAYALL_LICENSE_EN "${__FILEDIR__}\license\en.txt"
; 语言 ID 直接写数值，避免依赖 MUI_LANGUAGE 的加载顺序：
; 2052 = LANG_SIMPCHINESE，1033 = LANG_ENGLISH。
LicenseLangString SAYALL_LICENSE 2052 "${SAYALL_LICENSE_ZH}"
LicenseLangString SAYALL_LICENSE 1033 "${SAYALL_LICENSE_EN}"

; ── 部署前先请应用优雅退出（2026-09-16）───────────────────────────────
;
; 背景：Tauri 默认模板的 `CheckIfAppIsRunning`（utils.nsh）在检测到应用正在
; 运行时不会给应用任何退出机会，而是直接强杀。**本仓库构建产物的实际分支**
; （原文见 `target/release/nsis/x64/utils.nsh`，构建时生成）：
;
;   nsis_tauri_utils::FindProcessCurrentUser → $R0 = 0 表示有实例在跑
;     IfSilent kill_...              ; 静默安装（/S）：不提示，直接杀
;     ${IfThen} $PassiveMode != 1 ${|} MessageBox MB_OKCANCEL ... ${|}
;         kill_...:  KillProcessCurrentUser + Sleep 500   ; 交互点"确定" → 强杀
;         cancel_...: Abort $R1                            ; 交互点"取消" → 安装中止
;
; 弹窗文案取自 SimpChinese.nsh：`{{product_name}} 正在运行！$\n点击确定以终止运行。`
; 也就是说：**交互安装时用户手里本来就有一次"安全选择"（取消 = 什么都不装、
; 不碰应用），只有点"确定"才会强杀**；静默/被动模式则没有这个选择。
;
; 而应用在持有活动 BLE GATT 会话时被强杀，会留下未正常关闭的会话，使系统
; 蓝牙栈进入僵死态：此后所有 WinRT 入口（`GetRadiosAsync`、设备查询、
; `FromBluetoothAddressAsync`）一律返回 `0x80070008`；应用内全部自动恢复手段
; （普通重连 / 无线电 Off/On / 提权 PnP 重启）与睡眠都无效，**只有重启电脑能恢复**
; （2026-09-16 现场逐项实测，见 Bugs/2026-09-16-ble-stack-resource-exhaustion-recovery-ineffective.md）。
; AGENTS.md 已把这条列为「部署不得强杀正在连接的应用」（2026-09-05 实证）。
;
; 注意（升级 CLI 时必须复核）：tauri `dev` 分支已把该宏改成走 Restart Manager
; （`RSTRTMGR::RmShutdown` + `RmForceShutdown`，交互取消同样是 `Abort`）。两种实现
; 都**不会**请求应用自行退出，因此本钩子对两者都成立；但升级 `@tauri-apps/cli` 后
; 必须重新查看生成的 `utils.nsh` 并重跑契约测试与端到端测试。
;
; 本宏在 `NSIS_HOOK_PREINSTALL` / `NSIS_HOOK_PREUNINSTALL` 中执行，而 Tauri 的
; `CheckIfAppIsRunning` 在 `Section Install` 里**紧随其后**才跑。因此应用只要能
; 在这段宽限期内自行退出，后续检测自然落空、连弹窗都不会出现；超时才落回原有行为。
;
; 信号用**会话内**命名事件：非提权进程没有 `SeCreateGlobalPrivilege`，无法创建
; `Global\` 命名对象；而安装器与应用同处一个登录会话，`Local\` 命名空间对两者
; 都可见。事件由应用在启动时创建（只有运行中的实例才持有句柄），因此
; `OpenEventW` 打不开 + 进程确实在跑 = 运行的是没有监听线程的旧版。
; 事件名必须与 crates/sayall-windows/src/graceful_exit.rs 的常量一致。
;
; 三种结局：
;   1. 没有实例在跑 → 零等待直接返回（最常见，也是应用内更新路径的常态）；
;   2. 有实例且能打开事件 → 置位 + 轮询等到它退出，`CheckIfAppIsRunning` 落空，
;      连弹窗都不会出现；
;   3. 有实例但打不开事件（旧版）→ 不杀也不装，中止并引导走应用内更新
;      （见宏内说明）。
!define SAYALL_GRACEFUL_EXIT_EVENT "Local\SayAll-GracefulExit"
!define SAYALL_GRACEFUL_EXIT_SETTLE_MS 1500
!define SAYALL_GRACEFUL_EXIT_POLL_INTERVAL_MS 500
; 轮询总预算必须 ≥ 应用侧 GRACEFUL_EXIT_TIMEOUT（5s）+ 退出开销，否则进程还没
; 退干净就轮到 Tauri 的 CheckIfAppIsRunning，弹窗必然出现（2026-09-16 实测）。
!define SAYALL_GRACEFUL_EXIT_MAX_WAIT_MS 20000
!define SAYALL_EVENT_MODIFY_STATE 0x0002
; 旧版（无监听线程）正在运行时的退出码：不装、不杀，交给应用内更新。
!define SAYALL_LEGACY_RUNNING_ERROR_LEVEL 1639

!macro SayAllRequestGracefulExit _uid
  Push $R8
  Push $R9
  ; 先确认是否真有实例在跑。`FindProcessCurrentUser` 的返回值语义由实测确定
  ; （0 = 在跑，1 = 不在跑；用 makensis 编译的最小探针跑出来的 ground truth，
  ; 见 artifacts/nsis-probe/）。**旧实现把这里写成 `!= 0`，语义正好反了**：
  ; 进程已退出时白等 6.5s，而进程还在跑（BLE 关闭最多要 5s）时反而不等，
  ; 直接落到 Tauri 的强杀弹窗——2026-09-16 用户现场看到的弹窗就是这个原因，
  ; 与"运行的是不是旧版本"无关。
  ; **必须传裸进程名，不能传全路径**：实测传 `"$INSTDIR\xxx.exe"` 时插件永远
  ; 返回 1（当作"没有在跑"），整个等待逻辑会被静默跳过（2026-09-16 探针实测，
  ; 见 artifacts/nsis-probe/sayall-findproc-probe2-result.txt）。Tauri 自己的
  ; `CheckIfAppIsRunning` 也是传裸名（installer.nsi 第 638 行）。
  nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
  Pop $R9
  ${If} $R9 = 0
    ; **寄存器大小写决定写进哪个变量**：`.R8` 写 `$R8`，`.r8` 写 `$8`（2026-09-16
    ; 探针实测，见 artifacts/nsis-probe/sayall-probe3-result.txt）。旧实现用 `.r8`
    ; 却判断 `$R8`，后者永远是空值，而空值 `!= 0` 在 NSIS 里为真——于是"事件存在"
    ; 这个分支恒真，旧版检测从来没生效过。事件不存在时输出的是字面 `0`。
    ; 句柄返回值必须用 p（指针宽度）；用 i 在 x64 上会截断。
    System::Call 'kernel32::OpenEventW(i ${SAYALL_EVENT_MODIFY_STATE}, i 0, w "${SAYALL_GRACEFUL_EXIT_EVENT}") p .R8'
    ${If} $R8 != 0
      System::Call 'kernel32::SetEvent(p R8) i .R9'
      System::Call 'kernel32::CloseHandle(p R8)'
      ; 先固定静默一段时间，让应用关闭 GATT 会话并等 `ble_session_cleanup` 落盘。
      Sleep ${SAYALL_GRACEFUL_EXIT_SETTLE_MS}
      ; 之后轮询到进程真正消失为止（预算耗尽才放弃），不再用"睡固定时长"。
      ; 标签后缀由调用方传入：`${__LINE__}` 在安装器与卸载器两次汇编中会展开成
      ; `752.2.16` 这类复合 token，导致卸载段标签解析失败（2026-09-16 构建实测）。
      StrCpy $R9 ${SAYALL_GRACEFUL_EXIT_MAX_WAIT_MS}
      sayall_wait_${_uid}:
        nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
        Pop $R8
        ${If} $R8 != 0
          Goto sayall_done_${_uid}
        ${EndIf}
        Sleep ${SAYALL_GRACEFUL_EXIT_POLL_INTERVAL_MS}
        IntOp $R9 $R9 - ${SAYALL_GRACEFUL_EXIT_POLL_INTERVAL_MS}
        ${If} $R9 > 0
          Goto sayall_wait_${_uid}
        ${EndIf}
      sayall_done_${_uid}:
    ${Else}
      ; 进程在跑但事件打不开 = 运行的是没有监听线程的旧版（0.2.10 及更早）。
      ; 两条路都不能走：
      ;   强杀 → 残留未关闭的 GATT 会话，蓝牙栈僵死，只有重启 Windows 能恢复
      ;           （2026-09-16 逐项实测，见 Bugs/2026-09-16-ble-stack-*.md）；
      ;   装下去 → 旧进程仍占着蓝牙链路，新版本连不上。
      ; 因此主动中止并引导走应用内更新：旧版的 `on_before_exit` 会先断开 BLE
      ; 再拉起安装器（tauri-plugin-updater 的 install_inner：on_before_exit 在
      ; ShellExecuteW 之前执行），既不重启也不需要用户手动退出应用。
      ${If} ${Silent}
        SetErrorLevel ${SAYALL_LEGACY_RUNNING_ERROR_LEVEL}
      ${Else}
        MessageBox MB_ICONINFORMATION|MB_OK "正在运行的无线麦是较早的版本，直接覆盖安装会中断蓝牙链路。$\r$\n请打开无线麦，在「设置」里点「检查更新」完成升级（应用会自己断开蓝牙并重启）。$\r$\n$\r$\nSayAll is running an older build. Please upgrade from Settings → Check for updates inside the app."
      ${EndIf}
      Abort
    ${EndIf}
  ${EndIf}
  Pop $R9
  Pop $R8
!macroend

; ── 停止 sayall-mcp.exe（2026-11-14 用户现场）────────────────────────────
;
; 现象：从 1.9.1 升级到 1.9.2 时停在“无法打开要写入的文件：
; ...\sayall-mcp.exe”。MCP 是 Codex / Claude Code 等本机工具持有的只读记录
; 服务，不由主程序退出信号管理；安装器覆盖它时被占用。
;
; 它是只读服务，不持有 BLE、音频或按键会话，关闭不会造成主程序那种链路残留。
; 升级/卸载前只结束当前用户下这个明确命名的进程，再轮询确认文件锁释放；
; 这样用户不需要手动找进程或点 Ignore。主程序仍按上面的优雅退出流程处理。
!define SAYALL_MCP_IMAGE "sayall-mcp.exe"
!define SAYALL_MCP_STOP_RETRIES 12
!define SAYALL_MCP_STOP_INTERVAL_MS 250

!macro SayAllStopMcp _uid _show_message
  Push $R8
  Push $R9
  nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_MCP_IMAGE}"
  Pop $R8
  ${If} $R8 = 0
    DetailPrint "Stopping SayAll MCP server before updating ${SAYALL_MCP_IMAGE}..."
    nsExec::Exec 'taskkill /F /IM "${SAYALL_MCP_IMAGE}"'
    Pop $R9
    StrCpy $R8 ${SAYALL_MCP_STOP_RETRIES}
    sayall_mcp_wait_${_uid}:
      nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_MCP_IMAGE}"
      Pop $R9
      ${If} $R9 != 0
        Goto sayall_mcp_done_${_uid}
      ${EndIf}
      Sleep ${SAYALL_MCP_STOP_INTERVAL_MS}
      IntOp $R8 $R8 - 1
      ${If} $R8 > 0
        Goto sayall_mcp_wait_${_uid}
      ${EndIf}
      !if "${_show_message}" == "1"
        ${IfNot} ${Silent}
          MessageBox MB_ICONSTOP|MB_OK "本机记录服务仍被其他程序占用，安装器无法更新它。$\r$\n请关闭正在使用 SayAll 记录服务的程序（如 Codex、Claude Code 等），再点“重试”。$\r$\n$\r$\nThe local SayAll record service is still in use. Close the program using it, then retry."
        ${EndIf}
      !endif
      SetErrorLevel 1640
      Abort
    sayall_mcp_done_${_uid}:
  ${EndIf}
  Pop $R9
  Pop $R8
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; perMachine 下 $LOCALAPPDATA 会解析成 ProgramData；下面的信号/标记必须
  ; 落在用户作用域（见 installer.nsi 的 SayAllUserScopeBegin 说明）。
  !insertmacro SayAllUserScopeBegin
  ${IfNot} ${AtLeastBuild} ${SAYALL_MINIMUM_WINDOWS_BUILD}
    MessageBox MB_ICONSTOP|MB_OK "无线麦 SayAll 需要 Windows 10 1809（内部版本 17763）或更高版本。$\r$\nSayAll requires Windows 10 1809 (build 17763) or later."
    SetErrorLevel 1633
    Quit
  ${EndIf}

  Push $R8
  Push $R9
  ReadRegStr $R8 SHCTX "${UNINSTKEY}" "DisplayVersion"
  ${If} $R8 != ""
    nsis_tauri_utils::SemverCompare "${VERSION}" $R8
    Pop $R9
    ${If} $R9 = -1
      ${IfNot} ${Silent}
        MessageBox MB_ICONSTOP|MB_OK "已安装较新版本的无线麦 SayAll，不能用此旧版本覆盖。$\r$\nA newer version of SayAll is already installed. This older installer cannot replace it."
      ${EndIf}
      SetErrorLevel ${SAYALL_DOWNGRADE_ERROR_LEVEL}
      Quit
    ${EndIf}
  ${EndIf}
  Pop $R9
  Pop $R8

  ; 版本校验通过后才请正在运行的实例优雅退出：升级路径的关键一步。
  !insertmacro SayAllRequestGracefulExit install
  ; MCP 服务由 Codex / Claude Code 等外部工具持有，不在主程序退出链路内；
  ; 不先结束它会锁住 sayall-mcp.exe，升级停在这一步。
  !insertmacro SayAllStopMcp install 1
  ; 升级覆盖写 sayall-helper.exe 前，必须让旧助手退出——否则
  ; 「无法打开要写入的文件」（2026-09-24 真机复现：跑了一天的旧助手
  ; 锁住 exe，主程序的优雅退出对它无效）。
  !insertmacro SayAllStopHelper install 0

  ; 覆盖升级清理标记（2026-11-26 现场）：覆盖安装不走卸载清理，旧
  ; %PROGRAMDATA%\SayAll\rc003-helper 与 WUDFHost 里的旧 Gadget 会被保留，
  ; 新助手一直 attach 到旧 tap（no_authenticated_agent），全键支持起不来。
  ; 新助手第一次正常启动时消费这个标记：释放旧宿主/设备环、删旧运行时目录，
  ; 再按全新安装路径重新注入。路径与 upgrade_cleanup_signal_path() 逐字符一致。
  Push $0
  CreateDirectory "$LOCALAPPDATA\SayAll"
  FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-upgrade-cleanup" w
  ${If} $0 != 0
    FileWrite $0 "cleanup"
    FileClose $0
  ${EndIf}
  Pop $0
  ; ── 授权语义（2026-09-28 Andy 拍板；同日二次定稿补维护模式）──────────
  ; 开关的持久化意图在 AppSettings（app_config_dir），跨升级/重装幸存；
  ; 授权本体是提权创建的计划任务（普通权限删不掉，跨安装幸存）。撤销的
  ; 唯一凭证是真卸载时写下的重授权标记——因此本钩子对标记的删除必须
  ; **有条件**（见 SayAllClearFreshReauthMarker）：
  ;
  ;   * 真卸载（Windows「设置 → 应用」/ 双击 uninstall.exe / /S）：卸载器
  ;     被拷进临时目录（$EXEDIR != $INSTDIR），直接写 `uninstalled=<tick>`。
  ;     卸载后重装（任意时距）：标记一律**保留**——应用启动对账据此把
  ;     开关回落为关闭，重开时强制重装任务（必弹 UAC）。
  ;   * 原位卸载（双击安装包 → 已安装页选「卸载」）：旧卸载器被
  ;     `_?=$INSTDIR` 原位调用，删除任务与运行时目录、只留待决文件；
  ;     向导随即继续重装（PageLeaveReinstall 成功路径不退出），走到本钩子
  ;     由 SayAllResolveUninstallPending 裁决：待决文件存在 → 写撤销凭证
  ;     （**不分版本**——卸载器已经删了任务，版本号不能推翻这一事实；
  ;     2026-12-05 真机修正，见该宏说明）。
  ;   * 过渡清理（只针对旧版卸载器）：877a3c5 时代及更早的卸载器没有
  ;     $EXEDIR 判断，升级路径也会写标记（裸 tick / 旧格式 reauth）——
  ;     fresh（≤120s）或 legacy 才删除，否则升级会把开关打回关闭。
  ;     残留风险（过渡期，TODO.md 同步）：旧版卸载器**真卸载**后 120 秒内
  ;     重装，裸 tick 标记会被误判为升级产物而删除、授权被保留；旧格式
  ;     reauth 标记无论时距都会被清理（升级语义优先）。换装一次本修复后
  ;     的安装包，两类旧格式即从现场消失。
  !insertmacro SayAllResolveUninstallPending install
  !insertmacro SayAllClearFreshReauthMarker install
  ; 计划任务由提权进程创建，普通权限安装器删不掉它（删除命令静默失败，
  ; 任务本来就跨升级幸存）——升级恰恰要靠幸存的任务承载授权，helper 与
  ; 主程序同路径覆盖更新，幸存的任务指向的路径依然有效。安装路径不得
  ; 删任务。
  !insertmacro SayAllUserScopeEnd
!macroend

; ── 停止增强捕获助手并等它真正退出（2026-09-24）──────────────────────
;
; 为什么不能直接杀：助手是提权进程，普通权限安装器的 taskkill 必被拒；
; 唯一通道是让它自愿退出——schtasks /end（调度器有权终止任务实例）+
; 停用信号文件（路径必须与 rc003_task.rs 的 stop_signal_path 逐字符一致，
; 新助手每 50ms 轮询一次）。**跑了一整天以上的旧助手两种都不认识**
; （真机：up=27.8h 的实例锁住 exe，升级写文件必然失败），等待超时后
; 只能中止安装并请用户以管理员运行 helper 目录里的 stop-helper.cmd。
!define SAYALL_HELPER_EXIT_MAX_WAIT_MS 8000
!define SAYALL_HELPER_EXIT_POLL_MS 250

; ── 双载荷助手：两个进程名（2026-10-07 issue206）─────────────────────
; 安装包同时携带两份助手：x64 机器上跑 `sayall-helper.exe`，Windows 11 ARM64 上跑
; `sayall-helper-arm64.exe`（只有原生架构的助手才能注入原生 WUDFHost.exe，见
; docs/decisions/0003-arm64-enhanced-capture-scope.md）。因此"还在不在跑"与
; "映像有没有被写锁"两类判据都必须**同时覆盖两个名字**：只认 x64 那份时，
; ARM64 机器上正在运行的助手会被整段逻辑漏掉——安装器照样去覆盖写它，直接撞上
; "无法打开要写入的文件"（与 2026-09-24 真机记录同一失败模式）。
; 名字是冻结的接口名（见 RELEASING.md），不要在这里改名。
; 判定语义沿用实测结论：`FindProcessCurrentUser` 返回 0 = 在跑，非 0 = 没在跑
; （见 SayAllRequestGracefulExit 内注释）；先查 x64，只有它没在跑时才查 arm64，
; 等待预算与轮询节奏与旧实现完全一致。
!define SAYALL_HELPER_IMAGE "sayall-helper.exe"
!define SAYALL_HELPER_IMAGE_ARM64 "sayall-helper-arm64.exe"

; ── 重授权标记的新鲜度窗口（2026-09-28）────────────────────────────
; 升级钩子（旧卸载器完成 → PREINSTALL）的真实时距是秒级、最坏约 40s
; （优雅退出 20s + 助手退出等待 8s + 文件清理）；窗口取 2 倍以上余量。
; 卸载后超过窗口的重装会把标记保留下来 → 撤销生效。
!define SAYALL_REAUTH_MARKER_FRESH_MS 120000

; 读取重授权标记的年龄。结果放在 $R9（**会覆盖 $R9**，调用方若需保留请自行
; Push/Pop），$R8 由本宏保存恢复。输出取值：
;   "revoked" —— 标记在且内容是新格式 `uninstalled=<tick>`（2026-09-28 起，
;                真卸载的撤销凭证；升级路径根本不会写下它）——**任何安装都
;                不得删除**，应用启动据此把开关回落为关闭；
;   "fresh"   —— 标记在且内容是裸 tick、年龄在 [0, FRESH_MS] 内（只能是
;                877a3c5 时代旧版卸载器刚在升级路径写下的过渡产物）；
;   "stale"   —— 标记在但已过期 / 跨重启（撤销生效，不得删除）；
;   "legacy"  —— 标记在但内容是旧格式字面 `reauth`（main/codex 时代卸载器
;                所写，只可能出现在本次升级的旧卸载段）；
;   "absent"  —— 标记不存在。
!macro SayAllReauthMarkerAge _uid
  Push $R8
  ClearErrors
  FileOpen $R8 "$LOCALAPPDATA\SayAll\rc003-reauth-required" r
  ${If} ${Errors}
    StrCpy $R9 "absent"
    Goto sayall_age_done_${_uid}
  ${EndIf}
  FileRead $R8 $R9
  FileClose $R8
  ${If} $R9 == "reauth"
    StrCpy $R9 "legacy"
    Goto sayall_age_done_${_uid}
  ${EndIf}
  ; 新格式 `uninstalled=<tick>`（2026-09-28）：真卸载的撤销凭证——无论距离
  ; 卸载多久，安装器一律不得删除。按固定长度前缀判断，不依赖 IntOp 对
  ; 非数字内容的隐式归零（"uninstalled=…" 被当 0 会「碰巧」得到 stale，
  ; 但那种巧合撑不起撤销语义）。
  StrCpy $R8 $R9 12
  ${If} $R8 == "uninstalled="
    StrCpy $R9 "revoked"
    Goto sayall_age_done_${_uid}
  ${EndIf}
  ; 裸 tick（877a3c5 时代格式）：IntOp 是带符号 32 位，跨重启 / tick 回绕
  ; 都会算出负年龄 → stale（撤销生效），方向安全。
  System::Call "kernel32::GetTickCount() i .R8"
  IntOp $R8 $R8 - $R9
  ${If} $R8 >= 0
  ${AndIf} $R8 <= ${SAYALL_REAUTH_MARKER_FRESH_MS}
    StrCpy $R9 "fresh"
  ${Else}
    StrCpy $R9 "stale"
  ${EndIf}
  sayall_age_done_${_uid}:
  Pop $R8
!macroend

; 升级路径专用的**过渡清理**：只删除旧版卸载器在升级路径写下的标记——
; 裸 tick 且新鲜（877a3c5 时代）或旧格式 reauth（main/codex 时代）。
; 新格式 revoked（真卸载凭证）与 stale 一律不动。
!macro SayAllClearFreshReauthMarker _uid
  Push $R9
  !insertmacro SayAllReauthMarkerAge ${_uid}clear
  ${If} $R9 == "fresh"
  ${OrIf} $R9 == "legacy"
    Delete "$LOCALAPPDATA\SayAll\rc003-reauth-required"
  ${EndIf}
  Pop $R9
!macroend

; ── 原位卸载的裁决（2026-09-28 立；2026-12-05 修正跨版本语义）──────────
; 原位调用（`_?=$INSTDIR`）的旧卸载器只会留下待决文件（见 SayAllStopHelper
; 的 Else 分支），本宏在 PREINSTALL 里裁决——能走到安装节 = 本轮安装必然
; 继续，「卸载后向导被取消」的场景不会进入这里（待决文件留到下一次安装裁决）：
;   * 待决文件不存在（静默升级、全新安装、「不卸载」的升级/修复）→ 无操作；
;   * 待决文件存在 → 原位卸载器已按卸载语义执行（删除任务与运行时目录、
;     停用助手）；无论其版本号与本次安装是否相同，都写撤销凭证
;     `uninstalled=<tick>`（新格式，任何安装不得删除），应用启动据此要求
;     重新确认授权，重开开关时必弹 UAC 重建任务。
; 2026-12-05 真机修正：旧裁决把「不同版本」当作升级并「授权保留」，但原位
; 卸载器在两种版本下都删除了计划任务——1.9.41 维护卸载 → 装 1.9.43 后出现
; task_missing 且没有重授权凭证的半状态。版本号不能推翻「任务已删」这一
; 既成事实，故不再按版本分流。
; 待决文件无论哪条出路都会被删除——它只是「原位卸载刚发生」的瞬时信号，
; 不承载跨安装语义（跨安装凭证只有 uninstalled= 标记）。本宏必须先于
; SayAllClearFreshReauthMarker 执行：裁决写下的凭证是 revoked 新格式，
; 过渡清理不会碰它，顺序即语义。
!macro SayAllResolveUninstallPending _uid
  Push $R8
  Push $0
  ClearErrors
  FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-uninstall-pending" r
  ${If} ${Errors}
    Goto sayall_pending_done_${_uid}
  ${EndIf}
  FileClose $0
  ; 待决文件存在 = 原位卸载已删除计划任务：写撤销凭证（与真卸载同一格式）。
  CreateDirectory "$LOCALAPPDATA\SayAll"
  System::Call "kernel32::GetTickCount() i .R8"
  FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-reauth-required" w
  ${If} $0 != 0
    FileWrite $0 "uninstalled=$R8"
    FileClose $0
  ${EndIf}
  Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-pending"
  sayall_pending_done_${_uid}:
  Pop $0
  Pop $R8
!macroend

!macro SayAllStopHelper _uid _revoke_auth
  Push $R8
  Push $R9
  Push $0
  nsExec::Exec 'schtasks /end /f /tn "SayAll RC003 Helper"'
  CreateDirectory "$LOCALAPPDATA\SayAll"
  FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-capture-stop" w
  ${If} $0 != 0
    FileWrite $0 "stop"
    FileClose $0
  ${EndIf}
  StrCpy $R9 ${SAYALL_HELPER_EXIT_MAX_WAIT_MS}
  sayall_helper_wait_${_uid}:
    nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE}"
    Pop $R8
    ${If} $R8 != 0
      ; x64 那份没在跑 → 再看 arm64 那份（ARM64 机器上跑的是它）
      nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE_ARM64}"
      Pop $R8
    ${EndIf}
    ${If} $R8 != 0
      Goto sayall_helper_done_${_uid}
    ${EndIf}
    Sleep ${SAYALL_HELPER_EXIT_POLL_MS}
    IntOp $R9 $R9 - ${SAYALL_HELPER_EXIT_POLL_MS}
    ${If} $R9 > 0
      Goto sayall_helper_wait_${_uid}
    ${EndIf}
  sayall_helper_done_${_uid}:
  ; 超时仍在跑（旧版助手不认识停用信号）：中止并给出可操作的出路。
  nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE}"
  Pop $R8
  ${If} $R8 != 0
    nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE_ARM64}"
    Pop $R8
  ${EndIf}
  ${If} $R8 = 0
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "增强捕获助手仍在运行且无法自动停止（可能是较早版本）。请以管理员身份运行安装目录旁 helper 目录中的 stop-helper.cmd，然后重新执行安装/卸载。$\r$\n$\r$\nThe RC003 helper is still running and cannot be stopped automatically. Run stop-helper.cmd as administrator, then retry."
    ${EndIf}
    Abort
  ${EndIf}
  ; `FindProcessCurrentUser` 在普通权限安装器里可能看不到提升权限的 Helper。
  ; 进程枚举只能作快速判据，覆盖前还要直接探测目标映像的写锁；这与 NSIS
  ; 随后的 File 指令面对的是同一个外部事实。首次安装文件不存在时直接跳过，
  ; 避免 FileOpen 的 append 模式为了探测而创建空文件。
  ;
  ; 两份载荷各探一次（2026-10-07 issue206）：ARM64 机器上运行的是
  ; `sayall-helper-arm64.exe`，只探 x64 那份会把它漏掉，覆盖安装照样撞上
  ; "无法打开要写入的文件"。顺序 x64 → arm64，各自沿用同一个 8s 预算与
  ; 250ms 轮询节奏；任一份在预算内没释放就中止（与旧实现的差别仅为现在也
  ; 看得见 arm64 那份）。两份都不存在（首次安装 / 单载荷包）时零等待跳过。
  ;
  ; 这里刻意写成两段字面代码而不是复用一个宏：src-tauri/src/lib.rs 的
  ; installer_waits_for_helper_image_lock_before_overwrite 断言了下面
  ; `IfFileExists "$INSTDIR\sayall-helper.exe"` 与 `FileOpen $0 "$INSTDIR\sayall-helper.exe" a`
  ; 两行**字面文本**，改成宏会让该契约测试失效；测试文件不在本改动范围内。
  IfFileExists "$INSTDIR\sayall-helper.exe" 0 sayall_helper_image_arm64_${_uid}
  StrCpy $R9 ${SAYALL_HELPER_EXIT_MAX_WAIT_MS}
  sayall_helper_image_wait_${_uid}:
    ClearErrors
    FileOpen $0 "$INSTDIR\sayall-helper.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      Goto sayall_helper_image_arm64_${_uid}
    ${EndIf}
    Sleep ${SAYALL_HELPER_EXIT_POLL_MS}
    IntOp $R9 $R9 - ${SAYALL_HELPER_EXIT_POLL_MS}
    ${If} $R9 > 0
      Goto sayall_helper_image_wait_${_uid}
    ${EndIf}
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "增强捕获助手的程序文件仍被占用，安装器无法安全覆盖。请以管理员身份运行安装目录旁 helper 目录中的 stop-helper.cmd，然后重新执行安装/卸载。$\r$\n$\r$\nThe RC003 helper image is still locked. Run stop-helper.cmd as administrator, then retry."
    ${EndIf}
    Abort
  ; arm64 那份：同样的存在性前置判据 + 同样的预算与节奏（理由见上）。
  sayall_helper_image_arm64_${_uid}:
  IfFileExists "$INSTDIR\sayall-helper-arm64.exe" 0 sayall_helper_image_unlocked_${_uid}
  StrCpy $R9 ${SAYALL_HELPER_EXIT_MAX_WAIT_MS}
  sayall_helper_image_wait_arm64_${_uid}:
    ClearErrors
    FileOpen $0 "$INSTDIR\sayall-helper-arm64.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      Goto sayall_helper_image_unlocked_${_uid}
    ${EndIf}
    Sleep ${SAYALL_HELPER_EXIT_POLL_MS}
    IntOp $R9 $R9 - ${SAYALL_HELPER_EXIT_POLL_MS}
    ${If} $R9 > 0
      Goto sayall_helper_image_wait_arm64_${_uid}
    ${EndIf}
    ${IfNot} ${Silent}
      MessageBox MB_ICONSTOP|MB_OK "增强捕获助手的程序文件仍被占用，安装器无法安全覆盖。请以管理员身份运行安装目录旁 helper 目录中的 stop-helper.cmd，然后重新执行安装/卸载。$\r$\n$\r$\nThe RC003 helper image is still locked. Run stop-helper.cmd as administrator, then retry."
    ${EndIf}
    Abort
  sayall_helper_image_unlocked_${_uid}:
  ; 写「需重新授权」标记 / 待决文件（**仅卸载路径**，_revoke_auth=1）：
  ; 提权任务普通权限删不掉（真机实测），卸载时这是「授权已应撤销」的唯一
  ; 可靠凭证；应用启动据此回落开关，下次开启强制重装任务（必弹 UAC）。
  ; 升级路径（_revoke_auth=0）**不得**写标记。卸载器的两种调用形态
  ; （2026-09-28 真机复测 + 同日维护模式二次修正）：
  ;
  ;   * 真卸载（$EXEDIR != $INSTDIR）：NSIS 把卸载器拷进 %TEMP%\~nsu*.tmp
  ;     再跑——Windows「设置 → 应用」、双击 uninstall.exe、uninstall.exe /S
  ;     都走这条。直接写新格式 `uninstalled=<tick>`（撤销凭证，任何安装
  ;     不得删除），并清掉可能残留的待决文件（被撤销凭证取代）。
  ;   * 原位调用（$EXEDIR == $INSTDIR）：安装器以 `_?=$INSTDIR` 调旧卸载器
  ;     （生成的 installer.nsi 的 reinst_uninstall 段）。**两种意图共用此
  ;     形态且此刻不可区分**：升级（旧版本 → 新安装器接续安装）与维护模式
  ;     卸载（同版本 → PageLeaveReinstall 卸载成功后**不退出**，继续走目录
  ;     页与安装节重装）。因此这里只写**待决文件**
  ;     `pending-uninstall=${VERSION}`，把裁决推迟到 PREINSTALL（见
  ;     SayAllResolveUninstallPending）：同版本 = 维护卸载 → 撤销；不同
  ;     版本 = 升级 → 授权保留。若此处直接写标记，升级会把授权打回关闭；
  ;     若什么都不写，维护卸载的撤销会丢失（Andy 2026-09-28 现场报告：
  ;     「设置 → 应用」卸载已生效，维护模式卸载不行）。
  !if ${_revoke_auth} == 1
    ${If} $EXEDIR != $INSTDIR
      ; 真卸载：撤销凭证 + 清掉残留的待决文件（被本凭证取代）
      CreateDirectory "$LOCALAPPDATA\SayAll"
      System::Call "kernel32::GetTickCount() i .R8"
      FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-reauth-required" w
      ${If} $0 != 0
        FileWrite $0 "uninstalled=$R8"
        FileClose $0
      ${EndIf}
      Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-pending"
    ${Else}
      ; 原位调用（升级卸载 / 维护模式卸载共用形态）：写待决文件，
      ; 由 PREINSTALL 的 SayAllResolveUninstallPending 按版本裁决
      CreateDirectory "$LOCALAPPDATA\SayAll"
      FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-uninstall-pending" w
      ${If} $0 != 0
        FileWrite $0 "pending-uninstall=${VERSION}"
        FileClose $0
      ${EndIf}
    ${EndIf}
  !endif
  Pop $0
  Pop $R9
  Pop $R8
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; 同 PREINSTALL：信号/标记文件必须落在用户作用域。
  !insertmacro SayAllUserScopeBegin
  ; 卸载同样不得强杀正在连接的应用（AGENTS.md 同一条规则）。
  !insertmacro SayAllRequestGracefulExit uninstall
  ; MCP 是外部工具持有的只读服务；先停它，才能删除/覆盖 sayall-mcp.exe。
  !insertmacro SayAllStopMcp uninstall 0
  ; 手机语音服务：停服 + 注销 + 清数据目录（共享 USB/IP 驱动保留）。
  !insertmacro SayAllRemovePhoneService

  ; ── 卸载清理标记：必须在停助手**之前**写 ────────────────────────────
  ; 运行时目录（%PROGRAMDATA%\SayAll\rc003-helper）是提权进程建的：ACL 只给普通用户
  ; 「读 + 在目录内新建」，不给删已有文件，所以非提权的卸载器删不掉它
  ; （2026-10-07 实测：234 MB / 11 个文件，含 Gadget 与令牌）。
  ; 助手本身就是提权进程——先写标记，它见到停用信号时顺手把目录删干净，
  ; 这条路径不需要再弹一次 UAC。路径与助手侧 uninstall_cleanup_signal_path() 逐字符一致。
  CreateDirectory "$LOCALAPPDATA\SayAll"
  FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-uninstall-cleanup" w
  FileWrite $0 "cleanup"
  FileClose $0

  ; 卸载也要先停助手，再删它的文件与授权。
  !insertmacro SayAllStopHelper uninstall 1

  ; ── 登录自启动项（HKCU）：卸载后不能留 ──────────────────────────────
  ; 留着就是一个指向已删 exe 的启动项（应用只在用户关掉开关时才删它）。
  ; HKCU 无需提权。
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SayAll"

  ; ── 运行时目录兜底清理 ────────────────────────────────────────────
  ; 助手自清过（上面那条路径）时这里已经没了，零开销跳过。
  ; 还在的话：先做一次非提权删除（管用就免费），仍留下时——交互式卸载用 runas
  ; 拉起安装目录里的助手做一次提权清理（含需要时的设备环）；静默安装在无人应答 UAC 的环境里跳过提权，
  ; 只保留非提权尝试（CI 的静默卸载正是这一支）。
  ;
  ; 注意：`$PROGRAMDATA` **不是** NSIS 变量（makensis 只会警告然后把它当字面量，
  ; 结果是去删相对路径——2026-10-07 探针编译抓到）。必须从环境变量读。
  Push $R7
  ReadEnvStr $R7 "ProgramData"
  IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_runtime_cleanup_tidy_uninstall
  RMDir /r "$R7\SayAll\rc003-helper"
  IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_runtime_cleanup_tidy_uninstall
  ${IfNot} ${Silent}
    ; 清理与架构无关：优先 x64 那份（ARM64 上它以仿真运行），缺了再用 arm64 那份。
    IfFileExists "$INSTDIR\sayall-helper.exe" 0 sayall_runtime_cleanup_arm64_uninstall
    ExecShell "runas" "$INSTDIR\sayall-helper.exe" "--uninstall-cleanup"
    Goto sayall_runtime_cleanup_wait_uninstall
    sayall_runtime_cleanup_arm64_uninstall:
    IfFileExists "$INSTDIR\sayall-helper-arm64.exe" 0 sayall_runtime_cleanup_tidy_uninstall
    ExecShell "runas" "$INSTDIR\sayall-helper-arm64.exe" "--uninstall-cleanup"
    sayall_runtime_cleanup_wait_uninstall:
    ; ExecShell 拿不到子进程退出码，所以按"目录是否消失"等待，预算 20s。
    ; 提权助手这一趟会：删能删的 → 对遥控器设备做禁用→启用（放掉映射着 Gadget 的
    ; 宿主进程，方案 B）→ 再删一次 → 仍删不掉才安排到重启删除。整趟通常 <10s。
    StrCpy $R9 20000
    sayall_runtime_cleanup_wait_loop_uninstall:
      Sleep 250
      IntOp $R9 $R9 - 250
      IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_runtime_cleanup_tidy_uninstall
      ${If} $R9 > 0
        Goto sayall_runtime_cleanup_wait_loop_uninstall
      ${EndIf}
  ${EndIf}
  sayall_runtime_cleanup_tidy_uninstall:
  ; 目录空了就把父目录也收掉（非递归，只有真的空才成功）。
  RMDir "$R7\SayAll"
  ; 2026-10-08 产品决定（用户明确）：**卸载不再弹窗**。删不掉的东西由助手先做设备环
  ; 释放锁、再删；仍删不掉的一律安排到重启后自动删除——用户既不需要先断开遥控器，
  ; 也不需要读一个"未能立即全部删除"的提示。助手那一趟的结论落在诊断日志的
  ; `[CLEANUP]` 行里（日志目录在 LOCALAPPDATA，卸载不会删它，便于事后核对）。
  Pop $R7

  ; 两个信号文件都是"投递用"的：助手在跑就被它取走（take_stop_signal 取走即删），
  ; 没在跑就会留在这里。卸载完不该留下它们——残留的停用信号会让重装后的助手一启动就退出。
  Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-cleanup"
  Delete "$LOCALAPPDATA\SayAll\rc003-capture-stop"
  ; 覆盖升级标记同样是一次性投递文件：卸载后不得留给下一次安装。
  Delete "$LOCALAPPDATA\SayAll\rc003-upgrade-cleanup"

  ; ── 授权不跨卸载保留（2026-09-24 产品决策）────────────────────────
  ; 卸载即撤销增强捕获的授权：删除计划任务，重装/升级后打开开关需要
  ; 重新走一次 UAC。任务由同用户的提权进程创建（owner=该用户），
  ; 非提权删除自己的任务通常被允许；即便个别环境拒绝，应用启动侧
  ; 还有"设置说开着但任务不存在 → 回落关闭"的对账兜底。
  nsExec::Exec 'schtasks /delete /f /tn "SayAll RC003 Helper"'
  ; ── 三键 ETW 配置随卸载撤销（2026-12-05）──────────────────────────
  ; 安装器写入的 BthPort 敏感日志配置在卸载时删除，恢复系统默认（关闭）；
  ; 升级/维护重装的下一步 POSTINSTALL 会重新写入（幂等）。
  DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwLogSensitiveData"
  DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "MaxEtwBytes"
  DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwDropLargeEvents"
  !insertmacro SayAllUserScopeEnd
!macroend

; ── 手机语音服务随安装包部署（第 6 项，2026-12-04）────────────────────
; 载荷随包分发到 $INSTDIR\phone-service（payload/ 自包含发布 + install-service.ps1）。
; 安装器此时已提权：直接以 -SourceDir 模式部署——注册/换新服务、
; relay.allow 重钉到安装版 exe 的路径 + SHA-256（每次换版自动更新，不再需要
; 手工重钉）、驱动确保（幂等，已装即跳过）。
; 失败**不回滚应用安装**：手机语音不可用时应用其余能力正常，连接页会给出
; 可行动提示（产品化第 5 项）；日志留在安装输出里供排查。
!macro SayAllEnsurePhoneService
  IfFileExists "$INSTDIR\phone-service\payload\PhoneHidBroker.exe" 0 sayall_phone_service_absent
    DetailPrint "Setting up the phone voice service..."
    nsExec::ExecToStack 'powershell -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\phone-service\install-service.ps1" -SourceDir "$INSTDIR\phone-service\payload" -RelayServerAllow "$INSTDIR\sayall-windows-app.exe"'
    Pop $0 ; exit code
    Pop $1 ; captured output
    ; 持久化部署日志：静默安装没有可控的可见输出，服务部署失败时必须能从磁盘
    ; 还原现场（部署脚本的完整输出 + 退出码）。产品诊断用途，不含任何机密。
    Push $R7
    Push $R9
    ReadEnvStr $R7 "ProgramData"
    ${If} $R7 != ""
      CreateDirectory "$R7\SayAllService"
      FileOpen $R9 "$R7\SayAllService\install.log" w
      ${If} $R9 != 0
        FileWrite $R9 "phone-service setup exit=$0$\r$\n"
        FileWrite $R9 $1
        FileClose $R9
      ${EndIf}
    ${EndIf}
    Pop $R9
    Pop $R7
    ${If} $0 != 0
      DetailPrint "Phone voice service setup did not finish (exit $0). The app stays installed; phone voice remains off until it is set up."
    ${Else}
      DetailPrint "Phone voice service is ready."
    ${EndIf}
    Goto sayall_phone_service_done
  sayall_phone_service_absent:
    DetailPrint "Phone voice service payload is not bundled; skipped."
  sayall_phone_service_done:
!macroend

; 卸载：移除手机语音服务本体与数据（令牌 / 允许清单 / 诊断日志）。
; **只在真卸载时移除**（$EXEDIR != $INSTDIR：Windows「设置 → 应用」/双击
; uninstall.exe 都走临时目录副本）；原位调用（升级 / 维护模式卸载后重装）
; 独占安装目录——此时删服务与令牌只会制造删除竞态并让 POSTINSTALL 重建，
; 保留下一步 install-service 的换新更稳（2026-12-04 真机实证）。
; **保留共享的 USB/IP 驱动**——其他 HIDMaestro 使用方可能依赖；
; 全机移除需要单独设计与授权（-RemoveDriver，deferred）。
!macro SayAllRemovePhoneService
  ${If} $EXEDIR != $INSTDIR
    ; 2026-12-09 rename: remove both the new identity and the legacy one.
    nsExec::Exec 'sc.exe query SayAllService'
    Pop $0
    ${If} $0 = 0
      nsExec::Exec 'sc.exe stop SayAllService'
      Pop $0
      StrCpy $R8 20
      sayall_service_delete:
        nsExec::Exec 'sc.exe delete SayAllService'
        Pop $0
        ${If} $0 = 0
          Goto sayall_service_delete_done
        ${EndIf}
        Sleep 500
        IntOp $R8 $R8 - 1
        ${If} $R8 > 0
          Goto sayall_service_delete
        ${EndIf}
      sayall_service_delete_done:
    ${EndIf}
    nsExec::Exec 'sc.exe query SayAllPhoneVoiceTestSvc'
    Pop $0
    ${If} $0 = 0
      nsExec::Exec 'sc.exe stop SayAllPhoneVoiceTestSvc'
      Pop $0
      StrCpy $R8 20
      sayall_legacy_service_delete:
        nsExec::Exec 'sc.exe delete SayAllPhoneVoiceTestSvc'
        Pop $0
        ${If} $0 = 0
          Goto sayall_legacy_service_delete_done
        ${EndIf}
        Sleep 500
        IntOp $R8 $R8 - 1
        ${If} $R8 > 0
          Goto sayall_legacy_service_delete
        ${EndIf}
      sayall_legacy_service_delete_done:
    ${EndIf}
    ; D2 fail-open: if the service was already stopped while the remote stayed
    ; on the HID-compliant binding, restore the normal keyboard driver before
    ; the payload goes away. The uninstaller is elevated; keep the state marker
    ; when the remote is absent so a later reinstall still restores it.
    IfFileExists "$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" 0 sayall_d2_restore_absent
      nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --d2-restore'
      Pop $0
      DetailPrint "D2 keyboard restore exit=$0"
      ${If} $0 = 0
        Delete "$LOCALAPPDATA\SayAll\d2.state"
      ${EndIf}
    sayall_d2_restore_absent:
    Delete "$LOCALAPPDATA\SayAll\d2.intent"
    RMDir /r "$PROGRAMFILES64\SayAllService"
    RMDir /r "$PROGRAMFILES64\SayAllPhoneVoiceTest"
    Push $R7
    ReadEnvStr $R7 "ProgramData"
    ${If} $R7 != ""
      Delete "$R7\SayAllService\relay.token"
      Delete "$R7\SayAllService\relay.allow"
      Delete "$R7\SayAllService\service.log"
      Delete "$R7\SayAllService\install.log"
      Delete "$R7\SayAllService\d2.state"
      Delete "$R7\SayAllService\d2.log"
      Delete "$R7\SayAllService\etw-reboot-pending"
      RMDir "$R7\SayAllService"
      Delete "$R7\SayAllPhoneVoiceTest\relay.token"
      Delete "$R7\SayAllPhoneVoiceTest\relay.allow"
      Delete "$R7\SayAllPhoneVoiceTest\service.log"
      Delete "$R7\SayAllPhoneVoiceTest\install.log"
      Delete "$R7\SayAllPhoneVoiceTest\d2.state"
      Delete "$R7\SayAllPhoneVoiceTest\d2.log"
      Delete "$R7\SayAllPhoneVoiceTest\etw-reboot-pending"
      RMDir "$R7\SayAllPhoneVoiceTest"
    ${EndIf}
    Pop $R7
  ${EndIf}
!macroend

; 过渡清理（2026-12-04）：旧的 perUser 安装（HKCU 卸载项）与 perMachine 是
; 两套独立安装；切换后旧条目/目录会残留。安装完成时用旧卸载器静默卸载一次
; （其静默卸载不勾选删除应用数据，用户设置保留），再兜底清目录与注册项。
; 失败一律非致命：清理只是整洁性问题，不能回滚已经成功的安装。
!macro SayAllRemoveLegacyPerUserInstall
  ReadRegStr $R1 HKCU "${UNINSTKEY}" "UninstallString"
  ${If} $R1 != ""
    ; UninstallString is stored quote-wrapped ('"C:\...\uninstall.exe"');
    ; strip the surrounding quotes before the file check (2026-12-04 real
    ; machine: the quoted value made IfFileExists miss and only the registry
    ; entry was removed while the old directory stayed behind).
    StrCpy $R3 $R1 1
    ${If} $R3 == '"'
      StrCpy $R1 $R1 "" 1
    ${EndIf}
    StrCpy $R3 $R1 1 -1
    ${If} $R3 == '"'
      StrCpy $R1 $R1 -1
    ${EndIf}
    IfFileExists "$R1" 0 sayall_legacy_registry_only
      DetailPrint "Removing the previous per-user installation..."
      ExecWait '"$R1" /S' $0
      GetFullPathName $R2 "$R1\.."
      RMDir /r "$R2"
      Goto sayall_legacy_registry
    sayall_legacy_registry_only:
      DetailPrint "Previous per-user uninstaller is missing; removing its registry entry only."
    sayall_legacy_registry:
    DeleteRegKey HKCU "${UNINSTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
  ${EndIf}
!macroend

; v1（2026-12-09）：Helper 按键路径退役——升级安装时清掉旧计划任务与运行目录。
; 先探测是否存在旧 Helper 痕迹（计划任务文件 / 运行目录）：都没有就完全跳过，
; 不在新机器上做任何多余动作。任务文件位置与 rc003_task 的注册路径一致。
!macro SayAllRemoveLegacyHelper
  Push $R7
  Push $R8
  Push $R9
  ReadEnvStr $R7 "ProgramData"
  StrCpy $R8 "0" ; 发现任一痕迹即置 1
  StrCpy $R9 "0" ; 是否存在计划任务
  IfFileExists "$WINDIR\System32\Tasks\SayAll RC003 Helper" 0 sayall_legacy_helper_task_absent
    StrCpy $R8 "1"
    StrCpy $R9 "1"
  sayall_legacy_helper_task_absent:
  ${If} $R7 != ""
    IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_legacy_helper_dir_absent
      StrCpy $R8 "1"
    sayall_legacy_helper_dir_absent:
  ${EndIf}
  ${If} $R8 == "1"
    ${If} $R9 == "1"
      nsExec::Exec 'schtasks /end /tn "SayAll RC003 Helper"'
      Pop $0
      nsExec::Exec 'schtasks /delete /tn "SayAll RC003 Helper" /f'
      Pop $0
      Sleep 800
    ${EndIf}
    ${If} $R7 != ""
      RMDir /r "$R7\SayAll\rc003-helper"
      ; 旧宿主可能仍映射 frida-gadget.dll（管理员也删不掉）：改名并登记重启删除。
      IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_legacy_helper_clean
        nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-helper "$R7\SayAll\rc003-helper"'
        Pop $0
        DetailPrint "Legacy helper cleanup exit=$0"
      sayall_legacy_helper_clean:
    ${EndIf}
  ${EndIf}
  Pop $R9
  Pop $R8
  Pop $R7
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; 旧 perUser 残留（升级过渡）；先清理再部署服务，避免两套安装并存。
  !insertmacro SayAllRemoveLegacyPerUserInstall
  ; v1（2026-12-09）：Helper 按键路径退役，升级安装清掉旧计划任务与运行目录。
  !insertmacro SayAllRemoveLegacyHelper
  ; 手机语音服务：普通权限用户零介入（服务注册、allow 重钉、驱动确保一次完成）。
  !insertmacro SayAllEnsurePhoneService
  ; ── 三键默认开启（2026-12-05 产品决定）────────────────────────────
  ; 三键（返回 / 音量±）走 ETW 旁路采集：这三个键本来就被 Windows 丢弃，
  ; 开启不改变系统或其他应用的行为。安装授权（本次提权）即视为同意，直接
  ; 写入 BthPort 敏感日志配置；蓝牙栈开机时读取，重启后生效，重复安装幂等。
  ; 与「全按键支持」开关（Helper 报告层，有副作用的增强捕获）相互独立。
  Push $R9
  ReadRegDWORD $R9 HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwLogSensitiveData"
  WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwLogSensitiveData" 1
  WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "MaxEtwBytes" 1024
  WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwDropLargeEvents" 0
  ; 首次写入（原本不是 1）：蓝牙栈要等下次开机才读到，落标记让应用提示重启一次。
  ${If} $R9 != 1
    Push $R7
    ReadEnvStr $R7 "ProgramData"
    ${If} $R7 != ""
      CreateDirectory "$R7\SayAllService"
      FileOpen $R8 "$R7\SayAllService\etw-reboot-pending" w
      ${If} $R8 != 0
        FileWrite $R8 "pending"
        FileClose $R8
      ${EndIf}
    ${EndIf}
    Pop $R7
  ${EndIf}
  Pop $R9
  Push $R8
  ReadRegStr $R8 HKLM "${SAYALL_VB_CABLE_SERVICE_KEY}" "DisplayName"
  ${If} $R8 == ""
    ${IfNot} ${Silent}
      MessageBox MB_ICONINFORMATION|MB_YESNO "无线麦需要 VB-CABLE 把遥控器语音传给输入法和语音软件。VB-CABLE 由 VB-Audio 提供，属于 Donationware，安装需要管理员权限，完成后必须重启 Windows。$\r$\n$\r$\n是否现在打开 VB-CABLE 官方下载页面？$\r$\n$\r$\nSayAll requires VB-CABLE for speech input. Installation requires administrator permission and a Windows restart. Open the official download page now?" IDYES sayall_vb_cable_open IDNO sayall_vb_cable_done
sayall_vb_cable_open:
      ExecShell "open" "${SAYALL_VB_CABLE_DOWNLOAD_URL}"
sayall_vb_cable_done:
    ${EndIf}
  ${EndIf}
  Pop $R8
!macroend
