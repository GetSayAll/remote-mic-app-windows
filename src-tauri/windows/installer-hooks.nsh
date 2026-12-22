!include WinVer.nsh

!define SAYALL_MINIMUM_WINDOWS_BUILD 17763
!define SAYALL_DOWNGRADE_ERROR_LEVEL 1638
!define SAYALL_VB_CABLE_SERVICE_KEY "SYSTEM\CurrentControlSet\Services\VBAudioVACMME"
!define SAYALL_VB_CABLE_DOWNLOAD_URL "https://vb-audio.com/Cable/"

; ── 安装器许可页正文（2026-12-03）──────────────────────────────────────
;
; 正文是 Mac PKG 安装器许可页所用隐私政策的逐字快照，按安装器语言选择：
;   zh-Hans.txt ← remote-mic-app origin/main
;                 packaging/virtual-mic-driver/distribution/Resources/zh-Hans.lproj/License.txt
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

; ── 服务目录跟随安装目录（2026-12-14）────────────────────────────────
;
; 应用装在默认 Program Files 位置时，服务保持历史路径
; "<Program Files>\SayAllService"，老用户升级零变化；应用装在用户自选目录
; （例如 D 盘）时，服务放到 "$INSTDIR\service" 跟随应用所在盘。
; 自选目录只允许本地固定磁盘：网络盘/移动盘在开机时不可用，
; LocalSystem 服务会起不来。
LangString SAYALL_INSTALL_DIR_FIXED_DRIVE_ONLY 2052 "无线麦 SayAll 需要安装在电脑的本地硬盘上（例如 C 盘或 D 盘）。$\r$\n网络位置、U 盘和移动硬盘在开机时不可用，语音和按键服务会无法启动。请选择本地硬盘上的文件夹。"
LangString SAYALL_INSTALL_DIR_FIXED_DRIVE_ONLY 1033 "Install SayAll on a local fixed disk (for example C: or D:).$\r$\nNetwork locations and removable drives are unavailable at startup, so the voice and key service cannot run. Please choose a folder on a local disk."

; 默认安装目录（与 installer.nsi .onInit 的默认值逐字一致）。结果写入调用方
; 指定的变量；展开点在 Section 内，此时 ${PRODUCTNAME} 已定义。
!macro SayAllResolveDefaultAppDir _out
  Push $0
  !if "${ARCH}" == "x64"
    StrCpy ${_out} "$PROGRAMFILES64\${PRODUCTNAME}"
  !else if "${ARCH}" == "arm64"
    StrCpy ${_out} "$PROGRAMFILES64\${PRODUCTNAME}"
  !else
    StrCpy ${_out} "$PROGRAMFILES\${PRODUCTNAME}"
  !endif
  ${IfNot} ${RunningX64}
    StrCpy ${_out} "$PROGRAMFILES\${PRODUCTNAME}"
  ${EndIf}
  Pop $0
!macroend

; 目录选择页的离开校验（交互安装）：自选目录必须是本地固定磁盘。
; 默认目录位于系统盘，无需检查。
!macro SayAllValidateInstallDir
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $0
  !define SayAllDirChk_lbl lbl_sayall_dir_${__COUNTER__}
  !insertmacro SayAllResolveDefaultAppDir $R5
  ${If} $INSTDIR == $R5
  ${OrIf} $INSTDIR == "$R5\"
    Goto ${SayAllDirChk_lbl}
  ${EndIf}
  ; 盘符根（"D:\"）；UNC 路径第一位是反斜杠，直接拒绝。
  StrCpy $R4 $INSTDIR 3
  StrCpy $R3 $R4 1
  ${If} $R3 == "\"
    StrCpy $R2 0
  ${Else}
    System::Call 'kernel32::GetDriveTypeW(w "$R4") i .R2'
  ${EndIf}
  ; DRIVE_FIXED = 3。
  ${If} $R2 != 3
    MessageBox MB_ICONEXCLAMATION|MB_OK "$(SAYALL_INSTALL_DIR_FIXED_DRIVE_ONLY)"
    Abort
  ${EndIf}
  ${SayAllDirChk_lbl}:
  !undef SayAllDirChk_lbl
  Pop $0
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
!macroend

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
; ...\sayall-mcp.exe”。MCP 已下线为只返回删除配置提示的墓碑 Helper，旧版
; Codex / Claude Code 配置仍可能短暂持有它；它不由主程序退出信号管理。
;
; 它只做 stdio 提示，不持有 BLE、音频或按键会话，关闭不会造成主程序那种链路残留。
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
    DetailPrint "Stopping retired SayAll MCP helper before updating ${SAYALL_MCP_IMAGE}..."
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
          MessageBox MB_ICONSTOP|MB_OK "SayAll 的旧 MCP 配套程序仍被其他程序占用，安装器无法更新它。$\r$\n请关闭仍在使用它的旧客户端后，再点“重试”。$\r$\n$\r$\nThe retired SayAll MCP helper is still in use. Close the program using it, then retry."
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
  ; 已下线的 MCP 墓碑 Helper 可能被旧客户端配置持有，不在主程序退出链路内；
  ; 不先结束它会锁住 sayall-mcp.exe，升级停在这一步。
  !insertmacro SayAllStopMcp install 1
  ; 2026-12-10：Frida Helper 增强轨已退役。拷贝新文件前先停掉旧助手并删除
  ; 计划任务（阶段一）；宿主驱逐与旧载荷删除在 POSTINSTALL（阶段二）。
  !insertmacro SayAllStopLegacyHelper install
  !insertmacro SayAllUserScopeEnd
!macroend

; 2026-12-10：Frida Helper 退役的两阶段清理。
;
; 阶段一（PREINSTALL，拷贝文件前）：发现旧痕迹才停用旧助手（停用信号 +
; schtasks /end + 有界等待 + 提权 taskkill 兜底），删除计划任务与退役信号。
; 阶段二（POSTINSTALL / PREUNINSTALL，新包文件已就位）：无条件调用随包采集器
; `--cleanup-frida-host` 驱逐仍映射 frida-gadget*.dll 的 WUDFHost（只触碰真正
; 加载了旧 Gadget 的宿主；新机器零命中），随后删除运行目录（含历史 .old 墓碑）
; 与 $INSTDIR 下四个旧载荷（占用时 Delete /REBOOTOK 登记下次重启删除）。
;
; 为什么必须驱逐宿主：只删文件不会卸载 WUDFHost 里已映射的 Frida Gadget，
; 注入的 agent 仍在运行；覆盖安装/应用内升级后必须让宿主进程重建。
!define SAYALL_HELPER_IMAGE "sayall-helper.exe"
!define SAYALL_HELPER_IMAGE_ARM64 "sayall-helper-arm64.exe"
!define SAYALL_GADGET_IMAGE "frida-gadget.dll"
!define SAYALL_GADGET_IMAGE_ARM64 "frida-gadget-arm64.dll"
!define SAYALL_LEGACY_HELPER_EXIT_MAX_WAIT_MS 8000
!define SAYALL_LEGACY_HELPER_EXIT_POLL_MS 250

; 探测旧 Helper 痕迹：计划任务文件 / 运行目录（含 .old 墓碑）/ 四个安装目录载荷。
; 结果放 $R8（"1" = 有痕迹）；$R7 为 ProgramData。调用方负责 Push/Pop。
!macro SayAllDetectLegacyHelper _uid
  StrCpy $R8 "0"
  IfFileExists "$WINDIR\System32\Tasks\SayAll RC003 Helper" 0 sayall_legacy_task_absent_${_uid}
    StrCpy $R8 "1"
  sayall_legacy_task_absent_${_uid}:
  ${If} $R7 != ""
    IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_legacy_dir_absent_${_uid}
      StrCpy $R8 "1"
    sayall_legacy_dir_absent_${_uid}:
    IfFileExists "$R7\SayAll\rc003-helper.old\*.*" 0 sayall_legacy_old_absent_${_uid}
      StrCpy $R8 "1"
    sayall_legacy_old_absent_${_uid}:
  ${EndIf}
  IfFileExists "$INSTDIR\${SAYALL_HELPER_IMAGE}" 0 sayall_legacy_img_x64_absent_${_uid}
    StrCpy $R8 "1"
  sayall_legacy_img_x64_absent_${_uid}:
  IfFileExists "$INSTDIR\${SAYALL_HELPER_IMAGE_ARM64}" 0 sayall_legacy_img_arm64_absent_${_uid}
    StrCpy $R8 "1"
  sayall_legacy_img_arm64_absent_${_uid}:
  IfFileExists "$INSTDIR\${SAYALL_GADGET_IMAGE}" 0 sayall_legacy_gadget_x64_absent_${_uid}
    StrCpy $R8 "1"
  sayall_legacy_gadget_x64_absent_${_uid}:
  IfFileExists "$INSTDIR\${SAYALL_GADGET_IMAGE_ARM64}" 0 sayall_legacy_gadget_arm64_absent_${_uid}
    StrCpy $R8 "1"
  sayall_legacy_gadget_arm64_absent_${_uid}:
!macroend

; 阶段一：让旧助手退出并删除计划任务（不删文件/目录，交给阶段二）。
!macro SayAllStopLegacyHelper _uid
  Push $R7
  Push $R8
  Push $R9
  Push $0
  ReadEnvStr $R7 "ProgramData"
  !insertmacro SayAllDetectLegacyHelper ${_uid}

  ${If} $R8 == "1"
    ; 停用信号（与旧 rc003_task.rs 逐字符同路径）+ 调度器 /end。
    CreateDirectory "$LOCALAPPDATA\SayAll"
    FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-capture-stop" w
    ${If} $0 != 0
      FileWrite $0 "stop"
      FileClose $0
    ${EndIf}
    nsExec::Exec 'schtasks /end /tn "SayAll RC003 Helper"'
    Pop $0
    StrCpy $R9 ${SAYALL_LEGACY_HELPER_EXIT_MAX_WAIT_MS}
    sayall_legacy_helper_wait_${_uid}:
      nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE}"
      Pop $R8
      ${If} $R8 != 0
        nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE_ARM64}"
        Pop $R8
      ${EndIf}
      ${If} $R8 != 0
        Goto sayall_legacy_helper_stopped_${_uid}
      ${EndIf}
      Sleep ${SAYALL_LEGACY_HELPER_EXIT_POLL_MS}
      IntOp $R9 $R9 - ${SAYALL_LEGACY_HELPER_EXIT_POLL_MS}
      ${If} $R9 > 0
        Goto sayall_legacy_helper_wait_${_uid}
      ${EndIf}
    sayall_legacy_helper_stopped_${_uid}:
    ; 旧版本可能不认停用信号（2026-09-24 真机：跑了一天的实例锁住 exe）。
    ; 安装器已提权，这里强停我们自己的退役组件是安全且有界的；主程序仍按
    ; 优雅退出流程处理，绝不在此强杀应用本身。
    nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE}"
    Pop $R8
    ${If} $R8 = 0
      nsExec::Exec 'taskkill /F /IM "${SAYALL_HELPER_IMAGE}"'
      Pop $0
    ${EndIf}
    nsis_tauri_utils::FindProcessCurrentUser "${SAYALL_HELPER_IMAGE_ARM64}"
    Pop $R8
    ${If} $R8 = 0
      nsExec::Exec 'taskkill /F /IM "${SAYALL_HELPER_IMAGE_ARM64}"'
      Pop $0
    ${EndIf}
    nsExec::Exec 'schtasks /delete /tn "SayAll RC003 Helper" /f'
    Pop $0
  ${EndIf}
  ; 旧桥接描述文件（含一次性令牌）与退役授权流程遗留信号：不再有消费者。
  Delete "$LOCALAPPDATA\SayAll\rc003-bridge.ini"
  Delete "$LOCALAPPDATA\SayAll\rc003-upgrade-cleanup"
  Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-cleanup"
  Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-pending"
  Delete "$LOCALAPPDATA\SayAll\rc003-reauth-required"
  Pop $0
  Pop $R9
  Pop $R8
  Pop $R7
!macroend

; 阶段二：驱逐 Frida 宿主并删除所有旧载荷/运行目录（升级完成与卸载共用）。
!macro SayAllRemoveLegacyHelper _uid
  Push $R7
  Push $R8
  Push $R9
  Push $0
  Push $1
  ReadEnvStr $R7 "ProgramData"

  !insertmacro SayAllDetectLegacyHelper ${_uid}2
  ${If} $R8 == "1"
    ; 1) 任务/进程兜底（幂等：阶段一可能已处理）。必须先确保旧助手已死，
    ;    否则它可能在宿主被终止后再次尝试注入；杀进程后再删任务。
    nsExec::Exec 'taskkill /F /IM "${SAYALL_HELPER_IMAGE}"'
    Pop $0
    nsExec::Exec 'taskkill /F /IM "${SAYALL_HELPER_IMAGE_ARM64}"'
    Pop $0
    nsExec::Exec 'schtasks /delete /tn "SayAll RC003 Helper" /f'
    Pop $0
  ${EndIf}

  ; 2) 驱逐仍加载旧 Frida Gadget 的 WUDFHost。无条件执行：完全没命中时只是一次
  ;    进程/模块枚举；命中才会终止宿主（PnP 随后按需重建）。
  IfFileExists "$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" 0 sayall_frida_host_skip_${_uid}
    nsExec::ExecToStack '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-frida-host'
    Pop $0
    Pop $1
    DetailPrint "Frida host cleanup exit=$0"
  sayall_frida_host_skip_${_uid}:

  ${If} $R8 == "1"
    ; 3) 运行目录与历史墓碑：直接删；删不动的交给随包采集器改名 + 重启删除。
    ${If} $R7 != ""
      RMDir /r "$R7\SayAll\rc003-helper"
      IfFileExists "$R7\SayAll\rc003-helper\*.*" 0 sayall_legacy_runtime_x64_clean_${_uid}
        nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-helper "$R7\SayAll\rc003-helper"'
        Pop $0
        DetailPrint "Legacy helper runtime cleanup exit=$0"
      sayall_legacy_runtime_x64_clean_${_uid}:
      RMDir /r "$R7\SayAll\rc003-helper.old"
      IfFileExists "$R7\SayAll\rc003-helper.old\*.*" 0 sayall_legacy_runtime_old_clean_${_uid}
        nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-helper "$R7\SayAll\rc003-helper.old"'
        Pop $0
        DetailPrint "Legacy helper tombstone cleanup exit=$0"
      sayall_legacy_runtime_old_clean_${_uid}:
      RMDir "$R7\SayAll"
    ${EndIf}
    ; 4) 安装目录载荷：立即删除；仍被映射/占用的登记到下次重启删除。
    Delete /REBOOTOK "$INSTDIR\${SAYALL_HELPER_IMAGE}"
    Delete /REBOOTOK "$INSTDIR\${SAYALL_HELPER_IMAGE_ARM64}"
    Delete /REBOOTOK "$INSTDIR\${SAYALL_GADGET_IMAGE}"
    Delete /REBOOTOK "$INSTDIR\${SAYALL_GADGET_IMAGE_ARM64}"
    DetailPrint "Legacy Frida Helper payload removed (locked images scheduled for reboot)."
  ${EndIf}

  ; 退役信号/描述文件：任何场景都不再保留。
  Delete "$LOCALAPPDATA\SayAll\rc003-capture-stop"
  Delete "$LOCALAPPDATA\SayAll\rc003-bridge.ini"
  Delete "$LOCALAPPDATA\SayAll\rc003-upgrade-cleanup"
  Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-cleanup"
  Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-pending"
  Delete "$LOCALAPPDATA\SayAll\rc003-reauth-required"
  Pop $1
  Pop $0
  Pop $R9
  Pop $R8
  Pop $R7
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; 同 PREINSTALL：信号/标记文件必须落在用户作用域。
  !insertmacro SayAllUserScopeBegin
  ; 卸载同样不得强杀正在连接的应用（AGENTS.md 同一条规则）。
  !insertmacro SayAllRequestGracefulExit uninstall
  ; MCP 是外部工具持有的只读服务；先停它，才能删除/覆盖 sayall-mcp.exe。
  !insertmacro SayAllStopMcp uninstall 0
  ; 2026-12-10：退役的 Frida Helper 载荷/任务/运行目录条件清理（新机器零动作）。
  ; 放在手机语音服务之前：运行目录兜底清理要用随包采集器。
  !insertmacro SayAllRemoveLegacyHelper uninstall
  ; 手机语音服务：停服 + 注销 + 清数据目录（共享 USB/IP 驱动保留）。
  !insertmacro SayAllRemovePhoneService

  ; ── 登录自启动项（HKCU）：卸载后不能留 ──────────────────────────────
  ; 留着就是一个指向已删 exe 的启动项。HKCU 无需提权。
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SayAll"

  ; ── 三键 ETW 配置随卸载撤销（2026-12-05）──────────────────────────
  ; 安装器写入的 BthPort 敏感日志配置在卸载时删除，恢复系统默认（关闭）。
  ; 2026-12-14：只在**真卸载**时撤销（$EXEDIR != $INSTDIR）。升级/维护重装
  ; 的原位调用（$EXEDIR == $INSTDIR）若删掉三项，紧接着的 POSTINSTALL 会
  ; 把“读到缺失”当成首次配置而落下重启标记——按键其实一直被蓝牙栈用着、
  ; 配置值也没变，造成“按键能用却提示重启”的误报。
  ${If} $EXEDIR != $INSTDIR
    DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwLogSensitiveData"
    DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "MaxEtwBytes"
    DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwDropLargeEvents"
  ${EndIf}
  !insertmacro SayAllUserScopeEnd
!macroend

; ── 手机语音服务运行状态复查（2026-12-22）────────────────────────────────
; 部署完成后独立复查服务状态：$R7=1/0（是否运行），$R8=RUNNING/STOPPED/MISSING。
; 所有命令都走 $SYSDIR 绝对路径：安装器进程可能继承被改写过的 PATH——2026-12-22
; 现场里 Git/MSYS 的 find.exe 排在 System32 前面，裸 `find "RUNNING"` 恒失败退出 1，
; 正在运行的服务被误判成 STOPPED，新版应用据此误报「上次安装没有完成」。
; `cmd /c` 后整条命令外层多包一对引号，cmd 才会剥掉最外层引号、保留各可执行文件
; 自己的引号（否则带引号的首个程序名会被 cmd 解析错）。
!macro SayAllQueryPhoneServiceRunning _service
  nsExec::ExecToStack '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query ${_service} | "$SYSDIR\find.exe" "RUNNING""'
  Pop $2
  Pop $3
  ${If} $2 = 0
    StrCpy $R7 "1"
    StrCpy $R8 "RUNNING"
  ${Else}
    nsExec::ExecToStack '"$SYSDIR\sc.exe" query ${_service}'
    Pop $2
    Pop $3
    ${If} $2 = 0
      StrCpy $R8 "STOPPED"
    ${Else}
      StrCpy $R8 "MISSING"
    ${EndIf}
  ${EndIf}
!macroend

; ── 手机语音服务随安装包部署（第 6 项，2026-12-04）────────────────────
; 载荷随包分发到 $INSTDIR\phone-service（payload/ 自包含发布 + install-service.ps1）。
; 安装器此时已提权：直接以 -SourceDir 模式部署——注册/换新服务、
; relay.allow 重钉到安装版 exe 的路径 + SHA-256（每次换版自动更新，不再需要
; 手工重钉）、驱动确保（幂等，已装即跳过）。
; 服务目录（2026-12-14）：默认安装位置沿用历史路径（老用户零变化）；
; 自选安装目录时服务跟随到 "$INSTDIR\service"（部署脚本负责受保护 ACL 与
; 旧目录迁移；迁移失败会回退旧服务，语音/按键不中断）。
; 失败**不回滚应用安装**：手机语音不可用时应用其余能力正常，连接页会给出
; 可行动提示（产品化第 5 项）；日志留在安装输出里供排查。
!macro SayAllEnsurePhoneService
  Push $0
  Push $1
  Push $2
  Push $3
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  Push $R8
  Push $R9
  StrCpy $R7 "0"        ; service running: 1/0
  StrCpy $R8 "MISSING"  ; sc state label for the persisted log
  StrCpy $R9 "failed"   ; setup outcome: ok / failed / absent
  StrCpy $R0 ""
  StrCpy $1 ""
  StrCpy $R6 ""
  StrCpy $R1 "programfiles"
  IfFileExists "$INSTDIR\phone-service\payload\PhoneHidBroker.exe" 0 sayall_phone_service_absent
    DetailPrint "Setting up the phone voice service..."
    !insertmacro SayAllResolveDefaultAppDir $R5
    ${If} $INSTDIR != $R5
    ${AndIf} $INSTDIR != "$R5\"
      ; 应用装在自选目录：服务跟随应用所在盘。
      StrCpy $R1 "app"
      StrCpy $R6 "$INSTDIR\service"
      StrCpy $R4 $INSTDIR 3
      StrCpy $R3 $R4 1
      StrCpy $R2 0
      ${If} $R3 != "\"
        System::Call 'kernel32::GetDriveTypeW(w "$R4") i .R2'
      ${EndIf}
      ${If} $R2 != 3
        ; 静默升级遇到不可用盘符：不失败、不碰既有服务，只留可见状态。
        StrCpy $R1 "unsupported"
        StrCpy $0 "skip"
        DetailPrint "Install location is not on a local fixed disk; phone voice service setup skipped."
      ${EndIf}
    ${EndIf}
    ; skip 路径不执行部署命令，但同样落部署日志与服务状态（便于一次日志定位）。
    ${If} $0 != "skip"
      StrCpy $R0 'powershell -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\phone-service\install-service.ps1" -SourceDir "$INSTDIR\phone-service\payload" -RelayServerAllow "$INSTDIR\sayall-windows-app.exe"'
      ${If} $R6 != ""
        StrCpy $R0 "$R0 -ServiceDir $\"$R6$\""
      ${EndIf}
      nsExec::ExecToStack '$R0'
      Pop $0 ; exit code
      Pop $1 ; captured output
    ${EndIf}
    ; 2026-12-13 客户现场：脚本 exit=1 只说明"部署失败"，看不出失败在哪一步或
    ; 服务是否真的起来了。这里独立复查服务状态（sc 的状态名不随系统语言变化），
    ; 并把结果同时写进机器日志和用户可读状态文件。
    !insertmacro SayAllQueryPhoneServiceRunning "SayAllService"
    ${If} $0 = 0
    ${AndIf} $R7 = "1"
      StrCpy $R9 "ok"
    ${EndIf}
    ; 持久化部署日志：静默安装没有可控的可见输出，服务部署失败时必须能从磁盘
    ; 还原现场（部署脚本的完整输出 + 退出码 + 服务状态 + 服务目录模式）。不含任何机密。
    Push $R4
    Push $R5
    ReadEnvStr $R4 "ProgramData"
    ${If} $R4 != ""
      CreateDirectory "$R4\SayAllService"
      FileOpen $R5 "$R4\SayAllService\install.log" w
      ${If} $R5 != 0
        FileWrite $R5 "phone-service setup exit=$0$\r$\n"
        FileWrite $R5 "service_dir=$R1$\r$\n"
        FileWrite $R5 "service state=$R8 running=$R7$\r$\n"
        FileWrite $R5 $1
        FileClose $R5
      ${EndIf}
    ${EndIf}
    Pop $R5
    Pop $R4
    ; 固定盘校验不通过时静默跳过（不误报失败，也不碰既有服务）。
    ${If} $0 == "skip"
      Goto sayall_phone_service_status
    ${EndIf}
    ${If} $0 != 0
      DetailPrint "Phone voice service setup did not finish (exit $0). The app stays installed; phone voice remains off until it is set up."
    ${ElseIf} $R7 != "1"
      DetailPrint "Phone voice service setup finished but the service is not running. The app stays installed; phone voice remains off."
    ${Else}
      DetailPrint "Phone voice service is ready."
    ${EndIf}
    Goto sayall_phone_service_status
  sayall_phone_service_absent:
    StrCpy $R9 "absent"
    StrCpy $R1 "absent"
    StrCpy $0 "none"
    DetailPrint "Phone voice service payload is not bundled; skipped."
  sayall_phone_service_status:
    ; 用户可读的状态副本：应用启动时读入诊断日志，语音键没反应时一眼归因。
    ; perMachine 下 $LOCALAPPDATA 会解析成 ProgramData，必须用环境变量取用户目录。
    Push $R4
    Push $R5
    ReadEnvStr $R4 "LOCALAPPDATA"
    ${If} $R4 != ""
      CreateDirectory "$R4\SayAll"
      FileOpen $R5 "$R4\SayAll\phone-service-status.txt" w
      ${If} $R5 != 0
        FileWrite $R5 "setup=$R9$\r$\n"
        FileWrite $R5 "exit=$0$\r$\n"
        FileWrite $R5 "service=$R8$\r$\n"
        FileWrite $R5 "dir=$R1$\r$\n"
        FileClose $R5
      ${EndIf}
    ${EndIf}
    Pop $R5
    Pop $R4
  sayall_phone_service_done:
  Pop $R9
  Pop $R8
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $3
  Pop $2
  Pop $1
  Pop $0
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
    ; 2026-12-14: the executor child can hold its runtime DLLs for a moment
    ; after sc delete; a single RMDir silently keeps those files. Retry once,
    ; then hand the directory to the bundled collector (rename + delete-on-reboot).
    RMDir /r "$INSTDIR\service"
    IfFileExists "$INSTDIR\service\*.*" 0 sayall_app_service_dir_clean
      Sleep 1500
      RMDir /r "$INSTDIR\service"
    IfFileExists "$INSTDIR\service\*.*" 0 sayall_app_service_dir_clean
      IfFileExists "$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" 0 sayall_app_service_dir_clean
        nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-helper "$INSTDIR\service"'
        Pop $0
        DetailPrint "Service payload cleanup exit=$0"
    sayall_app_service_dir_clean:
    RMDir /r "$PROGRAMFILES64\SayAllService"
    IfFileExists "$PROGRAMFILES64\SayAllService\*.*" 0 sayall_legacy_service_dir_clean
      Sleep 1500
      RMDir /r "$PROGRAMFILES64\SayAllService"
    IfFileExists "$PROGRAMFILES64\SayAllService\*.*" 0 sayall_legacy_service_dir_clean
      IfFileExists "$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" 0 sayall_legacy_service_dir_clean
        nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-helper "$PROGRAMFILES64\SayAllService"'
        Pop $0
        DetailPrint "Legacy service payload cleanup exit=$0"
    sayall_legacy_service_dir_clean:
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
      Delete "$R7\SayAllService\legacy-frida-cleanup.log"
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

; 过渡清理（2026-12-04，2026-12-13 加固）：旧的 perUser 安装与 perMachine 是
; 两套独立安装；切换后旧条目/目录会残留。安装完成时用旧卸载器静默卸载一次
; （其静默卸载不勾选删除应用数据，用户设置保留），再兜底清目录与注册项。
;
; 2026-12-13 客户现场：旧 perUser 的 HKCU 卸载项已缺失，只剩安装目录；
; 升级后旧 exe 仍能被快捷方式启动，并反复触发同一次升级。现在即使没有
; 注册项、只要默认目录里存在旧主程序，也按同一套流程清理。结果写入
; %ProgramData%\SayAll\install-migration.log（只记固定标记，不含用户路径）。
; 失败一律非致命：清理只是整洁性问题，不能回滚已经成功的安装。
!macro SayAllRemoveLegacyPerUserInstall
  ; 只在 perMachine 构建生效：currentUser 构建的 HKCU 卸载项就是安装器自己
  ; 刚写入的那一个，无门控会在安装过程中把当前安装当成"旧版"清理掉。
  !if "${INSTALLMODE}" == "perMachine"
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  Push $R8
  StrCpy $R3 "none"    ; 来源：uninstaller / directory / none
  StrCpy $R4 "absent"  ; 结果：removed / failed / absent
  ReadEnvStr $R5 "LOCALAPPDATA"
  ; 2026-12-14：先记录清理前的用户可见入口，供清理后按原状态恢复。
  ; 应用内更新（/P /UPDATE）会跳过快捷方式创建，旧卸载器又会删掉旧快捷方式
  ; 和开始菜单文件夹——perUser→perMachine 升级后用户没有任何可见入口
  ;（桌面、开始菜单、搜索都找不到，现场表现为"应用把自己卸载了"）。
  StrCpy $R6 0 ; 清理前桌面快捷方式是否存在
  StrCpy $R7 0 ; 清理前自启动值是否存在
  SetShellVarContext current
  ${If} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
    StrCpy $R6 1
  ${EndIf}
  ReadRegStr $R8 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SayAll"
  ${If} $R8 != ""
    StrCpy $R7 1
  ${EndIf}
  SetShellVarContext ${SAYALL_INSTALLER_SHELL_CONTEXT}

  ReadRegStr $R1 HKCU "${UNINSTKEY}" "UninstallString"
  ${If} $R1 != ""
    StrCpy $R3 "uninstaller"
    ; UninstallString is stored quote-wrapped ('"C:\...\uninstall.exe"');
    ; strip the surrounding quotes before the file check (2026-12-04 real
    ; machine: the quoted value made IfFileExists miss and only the registry
    ; entry was removed while the old directory stayed behind).
    StrCpy $R2 $R1 1
    ${If} $R2 == '"'
      StrCpy $R1 $R1 "" 1
    ${EndIf}
    StrCpy $R2 $R1 1 -1
    ${If} $R2 == '"'
      StrCpy $R1 $R1 -1
    ${EndIf}
    IfFileExists "$R1" 0 sayall_legacy_no_uninstaller
      DetailPrint "Removing the previous per-user installation..."
      ExecWait '"$R1" /S' $R0
      GetFullPathName $R2 "$R1\.."
      Goto sayall_legacy_remove_dir
    sayall_legacy_no_uninstaller:
      DetailPrint "Previous per-user uninstaller is missing; removing the directory when present."
      ${If} $R5 != ""
        StrCpy $R2 "$R5\${PRODUCTNAME}"
        IfFileExists "$R2\${MAINBINARYNAME}.exe" 0 sayall_legacy_registry
        StrCpy $R3 "directory"
        Goto sayall_legacy_remove_dir
      ${EndIf}
      Goto sayall_legacy_registry
  ${EndIf}

  ; 没有注册项：按默认安装目录兜底（旧版 currentUser 安装位置固定）。
  ${If} $R5 != ""
    StrCpy $R2 "$R5\${PRODUCTNAME}"
    IfFileExists "$R2\${MAINBINARYNAME}.exe" 0 sayall_legacy_registry
    StrCpy $R3 "directory"
    DetailPrint "Removing an orphaned per-user installation directory..."
    Goto sayall_legacy_remove_dir
  ${EndIf}
  Goto sayall_legacy_registry

  sayall_legacy_remove_dir:
  RMDir /r "$R2"
  ; 2026-12-10：旧 perUser 目录里也可能有 frida/helper 载荷；仍被占用时
  ; 交给随包采集器改名 + MoveFileEx 登记，保证升级后不再残留。
  IfFileExists "$R2\*.*" 0 sayall_legacy_removed
    IfFileExists "$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" 0 sayall_legacy_removed
      nsExec::Exec '"$INSTDIR\phone-service\payload\sayall-bth-etw-collector.exe" --cleanup-helper "$R2"'
      Pop $R0
      DetailPrint "Legacy per-user directory cleanup exit=$R0"
  sayall_legacy_removed:
  StrCpy $R4 "removed"
  IfFileExists "$R2\*.*" 0 sayall_legacy_user_scope
    StrCpy $R4 "failed"
  sayall_legacy_user_scope:
  ; 旧 perUser 的自启动与快捷方式同样是死链，一并移除（用户作用域；
  ; perMachine 下 $SMPROGRAMS/$DESKTOP 指向 ProgramData，必须显式切回）。
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SayAll"
  SetShellVarContext current
  RMDir /r "$SMPROGRAMS\${PRODUCTNAME}"
  Delete "$DESKTOP\${PRODUCTNAME}.lnk"
  SetShellVarContext ${SAYALL_INSTALLER_SHELL_CONTEXT}
  Goto sayall_legacy_registry

  sayall_legacy_registry:
  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegKey /ifempty HKCU "${MANUKEY}"
  ; 迁移结果留痕：一次日志拉取即可判断旧安装是否真的清干净了。
  Push $R0
  ReadEnvStr $R0 "ProgramData"
  ${If} $R0 != ""
    CreateDirectory "$R0\SayAll"
    FileOpen $R1 "$R0\SayAll\install-migration.log" a
    ${If} $R1 != 0
      FileWrite $R1 "legacy_peruser=$R4 source=$R3$\r$\n"
      FileClose $R1
    ${EndIf}
  ${EndIf}
  Pop $R0
  ; 2026-12-14：确有旧安装被清理时，仅在应用内更新（/P /UPDATE）路径重建入口。
  ; 交互/静默安装由模板在 Section 里自己创建入口（全机作用域）；更新模式下
  ; 模板跳过创建，旧入口又被旧卸载器删除。重建必须落在与模板相同的全机作用域，
  ; 否则卸载器（全机作用域）清不掉，会留下死链；非更新流程重建还会产生双份入口。
  ${If} $R3 != "none"
  ${AndIf} $UpdateMode = 1
    ; $R0-$R3 会被快捷方式辅助宏占用，$UpdateMode 只能走栈保存。
    Push $UpdateMode
    StrCpy $UpdateMode 0 ; 模板函数在更新模式会直接返回，这里临时关闭
    StrCpy $AppStartMenuFolder "${STARTMENUFOLDER}"
    SetShellVarContext ${SAYALL_INSTALLER_SHELL_CONTEXT}
    Call CreateOrUpdateStartMenuShortcut
    ${If} $R6 = 1
      Call CreateOrUpdateDesktopShortcut
    ${EndIf}
    Pop $UpdateMode
    ${If} $R7 = 1
      WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "SayAll" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
    ${EndIf}
    DetailPrint "Rebuilt the app entry points after the per-user cleanup."
  ${ElseIf} $UpdateMode = 1
    ; 自愈：应用内更新且开始菜单入口已缺失（2026-12-14 现场：perUser→perMachine
    ; 升级后旧入口被删、新入口被 /UPDATE 跳过，开始菜单搜索不到应用）。存在性
    ; 与创建都在全机作用域判断（模板入口就在全机作用域，用户作用域会误判缺失
    ; 并制造重复入口）；桌面图标不主动恢复，避免和用户的明确选择对抗。
    SetShellVarContext ${SAYALL_INSTALLER_SHELL_CONTEXT}
    ${IfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}\${PRODUCTNAME}.lnk"
    ${AndIfNot} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      Push $UpdateMode
      StrCpy $UpdateMode 0
      StrCpy $AppStartMenuFolder "${STARTMENUFOLDER}"
      Call CreateOrUpdateStartMenuShortcut
      Pop $UpdateMode
      DetailPrint "Restored the missing Start Menu shortcut after the update."
    ${EndIf}
  ${EndIf}
  Pop $R8
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
  !endif
!macroend

; ── 旧 perUser 版 `.sayall` 关联残留清理（2026-12-13）──────────────────────
;
; perUser 版安装器的文件关联写在 HKCU；切换到 perMachine 后正式关联写在 HKLM。
; Explorer 解析双击时 HKCU 优先，旧命令指向已被删除的 `%LOCALAPPDATA%` 旧 exe，
; 用户双击 `.sayall` 毫无反应（2026-12-13 现场：HKCU 指向已删除的
; `%LOCALAPPDATA%\无线麦 SayAll\sayall-windows-app.exe`，盖住 HKLM 的正式关联）。
; 只在命令与 perUser 默认安装路径逐字一致时删除；用户自定义关联、指向当前
; 安装的关联一律不动。只对 perMachine 构建生效：perUser 安装的 $INSTDIR 本身
; 就在 `%LOCALAPPDATA%`，无差别清理会把用户自己的有效关联删掉。
;
; 注意：本宏用 `ReadEnvStr LOCALAPPDATA` 而不是 `$LOCALAPPDATA`——perMachine
; 安装器运行在 `SetShellVarContext all` 下，NSIS 会把 `$LOCALAPPDATA` 解析成
; `C:\ProgramData`（见 installer.nsi 的 SayAllUserScopeBegin 注释）。
!macro SayAllRemoveLegacyUserFileAssociation
  !if "${INSTALLMODE}" == "perMachine"
    Push $R1
    Push $R2
    Push $R3
    ReadEnvStr $R3 "LOCALAPPDATA"
    ReadRegStr $R1 HKCU "Software\Classes\.sayall" ""
    ${If} $R1 != ""
      ReadRegStr $R2 HKCU "Software\Classes\$R1\shell\open\command" ""
      StrCmpS $R2 "$\"$R3\${PRODUCTNAME}\${MAINBINARYNAME}.exe$\" $\"%1$\"" sayall_stale_assoc_hit sayall_stale_assoc_done
    sayall_stale_assoc_hit:
      DetailPrint "Removing a stale per-user .sayall file association..."
      DeleteRegKey HKCU "Software\Classes\$R1"
      DeleteRegValue HKCU "Software\Classes\.sayall" ""
      DeleteRegValue HKCU "Software\Classes\.sayall" "$R1_backup"
      DeleteRegKey /ifempty HKCU "Software\Classes\.sayall"
    sayall_stale_assoc_done:
    ${EndIf}
    Pop $R3
    Pop $R2
    Pop $R1
  !endif
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; 旧 perUser 残留（升级过渡）；先清理再部署服务，避免两套安装并存。
  !insertmacro SayAllRemoveLegacyPerUserInstall
  ; 2026-12-13：旧 perUser 版在 HKCU 残留的 `.sayall` 关联会盖住 HKLM 正式关联。
  !insertmacro SayAllRemoveLegacyUserFileAssociation
  ; 2026-12-10：新包文件已就位——用随包采集器驱逐仍映射旧 Frida Gadget 的
  ; WUDFHost，并删除旧运行目录/安装目录载荷（覆盖升级与应用内升级同路径）。
  !insertmacro SayAllRemoveLegacyHelper install
  ; 手机语音服务：普通权限用户零介入（服务注册、allow 重钉、驱动确保一次完成）。
  !insertmacro SayAllEnsurePhoneService
  ; ── 三键默认开启（2026-12-05 产品决定）────────────────────────────
  ; 三键（返回 / 音量±）走 ETW 旁路采集：这三个键本来就被 Windows 丢弃，
  ; 开启不改变系统或其他应用的行为。安装授权（本次提权）即视为同意，直接
  ; 写入 BthPort 敏感日志配置；蓝牙栈开机时读取，重启后生效，重复安装幂等。
  ; 与语音/普通键映射路径相互独立；重复安装幂等。
  Push $R9
  Push $R6
  Push $R5
  ; 先置 -1：任何一项缺失都要按“配置不全”落重启标记（三项齐全且正确才跳过）。
  StrCpy $R9 -1
  StrCpy $R6 -1
  StrCpy $R5 -1
  ReadRegDWORD $R9 HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwLogSensitiveData"
  ReadRegDWORD $R6 HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "MaxEtwBytes"
  ReadRegDWORD $R5 HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwDropLargeEvents"
  WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwLogSensitiveData" 1
  WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "MaxEtwBytes" 1024
  WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "EtwDropLargeEvents" 0
  ; 三项中任一项原本不满足/缺失：蓝牙栈要等下次开机才读到，落标记让应用提示重启一次。
  ; 只查 EtwLogSensitiveData 会漏掉“另外两项被清理/还原”但仍需重启的情况
  ; （App 的 RegistryState::configured 要求三项同时满足）；ReadRegDWORD 缺失时
  ; 可能把变量置空，所以空值也要显式按“不全”处理。
  ${If} $R9 != 1
  ${OrIf} $R6 == ""
  ${OrIf} $R6 < 1024
  ${OrIf} $R5 == ""
  ${OrIf} $R5 != 0
    Push $R7
    Push $R8
    ReadEnvStr $R7 "ProgramData"
    ${If} $R7 != ""
      CreateDirectory "$R7\SayAllService"
      FileOpen $R8 "$R7\SayAllService\etw-reboot-pending" w
      ${If} $R8 != 0
        FileWrite $R8 "pending"
        FileClose $R8
      ${EndIf}
    ${EndIf}
    Pop $R8
    Pop $R7
  ${EndIf}
  Pop $R5
  Pop $R6
  Pop $R9
  Push $R8
  ReadRegStr $R8 HKLM "${SAYALL_VB_CABLE_SERVICE_KEY}" "DisplayName"
  ${If} $R8 == ""
    ${IfNot} ${Silent}
      MessageBox MB_ICONINFORMATION|MB_YESNO "无线麦需要 VB-CABLE 把遥控器语音传给输入法和语音软件。VB-CABLE 由 VB-Audio 提供，属于 Donationware，安装需要管理员权限，完成后必须重启 Windows。如果现在就安装，这一次重启也会让遥控器按键一并生效，之后不用再为按键重启。$\r$\n$\r$\n是否现在打开 VB-CABLE 官方下载页面？$\r$\n$\r$\nSayAll requires VB-CABLE for speech input. VB-CABLE is provided by VB-Audio (Donationware). Installation requires administrator permission and a Windows restart. If you install it now, that same restart will also make the remote buttons work; no second restart is needed for them. Open the official download page now?" IDYES sayall_vb_cable_open IDNO sayall_vb_cable_done
sayall_vb_cable_open:
      ExecShell "open" "${SAYALL_VB_CABLE_DOWNLOAD_URL}"
sayall_vb_cable_done:
    ${EndIf}
  ${EndIf}
  Pop $R8
!macroend
