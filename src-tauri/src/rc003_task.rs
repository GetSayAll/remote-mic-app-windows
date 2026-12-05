//! RC003 三键助手：计划任务的检测 / 授权 / 触发 / 停止。
//!
//! 产品流程（2026-10-03 Andy 定稿：**每次开启都重新弹窗 + 重新授权**）：
//! * 打开：每次都重走一次 UAC、重新注册任务（用户点了「是」才算重新授权），
//!   然后触发助手；
//! * 关闭：结束当前助手进程；**任务保留在系统里**——提权进程创建的任务普通
//!   权限删不掉（真机实测），"取消授权"只能以「下次开启强制重装任务」落地，
//!   所以关闭后授权即视为作废，下次开启必然再弹一次 UAC；
//! * 主程序每次启动：若开关仍开着（设置里 enabled），自动触发一次 —— 这是
//!   "开着开关的用户重启应用后无需再授权即恢复"的既有语义，不在"每次打开"
//!   的范围里（"打开"指用户拨动开关这个动作）。
//!
//! 任务名必须与助手侧一致：`hardware/RC003/helper/src/main.rs` 的
//! `SCHEDULED_TASK_NAME`。两侧各有一份常量，靠 `--selftest` 与本文件的
//! 测试分别钉住字面值；改任何一边都要同步另一边。

use std::sync::atomic::{AtomicBool, Ordering};

/// 与助手侧 `SCHEDULED_TASK_NAME` 必须逐字符一致。
pub const SCHEDULED_TASK_NAME: &str = "SayAll RC003 Helper";

/// 开关状态。`installed` = 任务在系统里（**不等于**授权有效：2026-10-03 起
/// 每次开启都重新授权，任务在不在都不影响下次开启必弹 UAC）；
/// `enabled` = 用户意图（持久化在设置里，默认关闭）。
/// 两者是**不同的状态**：关闭开关只结束助手、任务保留，
/// 所以开关显示读 `enabled`，绝不能读 `installed`。
///
/// `authorization_required` = **这次打开开关会触发系统授权（UAC）**。
/// 2026-10-03 起恒为 true（见 [`AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE`]）：
/// 每次开启都重新授权。字段保留给诊断与 IPC 兼容，前端弹窗判据已不依赖它
/// （每次开启都弹确认弹窗，只有关闭方向直接执行）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStatus {
    pub installed: bool,
    pub authorization_required: bool,
    pub enabled: bool,
    pub helper_path: Option<String>,
    pub last_error: Option<String>,
}

/// 「这次打开开关会触发系统授权（UAC）」的唯一判据。
///
/// 2026-10-03 Andy 定稿：**每次开启都重新弹窗 + 重新授权**——开关从关到开的
/// 每一次都要重走一次 UAC，所以这里恒为 true（此前是「任务未注册或重授权
/// 标记在」才要授权）。`status()` 与 `enable_capture` 共用本判据，防止两处漂移；
/// 改回旧语义前，必须同步前端弹窗文案（EnhancedCaptureConfirmDialog）与
/// ButtonsPage / ConnectionPage 的「每次开启都先弹确认」测试。
const AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE: bool = true;

/// 定位助手 exe。按序尝试：
/// 1. 环境变量覆盖（验收 / 非标准安装位置）；
/// 2. 与主程序同目录（产品化布局：安装器把两者放在一起）——文件名按**本机原生架构**取
///    （x64 = `sayall-helper.exe`，arm64 = `sayall-helper-arm64.exe`，见 ADR 0003）；
/// 3. 开发布局：`target/debug/sayall-windows-app.exe` 向上找到仓库根，再进
///    `hardware/RC003/helper/target/[<triple>/]release/sayall-helper.exe`
///    （cargo 产物名恒为包名，arm64 只多一层 triple 目录）。
///
/// 架构由 [`sayall_windows::os_arch::native_arch`] 判定，**不**用编译期常量或
/// `PROCESSOR_ARCHITECTURE`——x64 主程序在 ARM64 上运行时那两者都报 x64（Issue #206）。
pub fn locate_helper_exe() -> Option<std::path::PathBuf> {
    locate_helper_exe_for(sayall_windows::os_arch::native_arch())
}

pub fn locate_helper_exe_for(
    arch: sayall_windows::os_arch::NativeArch,
) -> Option<std::path::PathBuf> {
    if let Ok(path) = std::env::var("SAYALL_RC003_HELPER") {
        let path = std::path::PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    if let Some(dir) = exe.parent() {
        let candidate = dir.join(arch.helper_file_name());
        if candidate.is_file() {
            return Some(candidate);
        }
        // 开发布局：沿着父目录向上找仓库根。
        let mut dir = dir.to_path_buf();
        for _ in 0..4 {
            dir = dir.parent()?.to_path_buf();
            let mut candidate = dir
                .join("hardware")
                .join("RC003")
                .join("helper")
                .join("target");
            if let Some(triple) = dev_target_triple(arch) {
                candidate = candidate.join(triple);
            }
            let candidate = candidate.join("release").join("sayall-helper.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 该架构的 cargo `--target` 目录名。x64 用默认 target 目录（无 triple），
/// arm64 必须显式 `--target aarch64-pc-windows-msvc`（交叉编译），因此多一层。
fn dev_target_triple(arch: sayall_windows::os_arch::NativeArch) -> Option<&'static str> {
    match arch {
        sayall_windows::os_arch::NativeArch::Arm64 => Some("aarch64-pc-windows-msvc"),
        _ => None,
    }
}

/// 增强捕获在本机的可用性（IPC `get_capture_support` 的返回体）。
///
/// 为什么要有它：ARM64 上"打开开关 → 永远停在正在启动"曾经没有任何解释（Issue #206），
/// 用户与排查者都只能看到 25 秒后的一条失败日志。这里把结论前移：本机架构有没有对应的
/// 助手 / Gadget，界面据此置灰并说明原因。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSupport {
    /// 本机**原生**架构：`x64` / `arm64` / `unknown`（探测失败或不受支持的原生架构）。
    pub native_arch: String,
    /// 本架构应当存在的助手文件名（诊断用；界面不显示）。
    pub helper_expected: String,
    pub available: bool,
    /// `arch_unsupported` = 本机原生架构不属于 x64 / arm64；
    /// `helper_missing` = 架构对得上，但安装包里没有对应的助手（载荷缺失）；
    /// `admin_required` = 当前登录账号是标准用户：提权要输别的管理员凭据，
    /// 而任务按 `InteractiveToken` 绑定被提权账户，那个账户不在当前会话里，
    /// 任务起不来（2026-11-26，见 Bugs/2026-11-26-fullkey-uac-credential-input-blocked.md）。
    pub reason: Option<String>,
}

/// 可用性判定（纯函数，便于单测覆盖三种不可用原因）。
pub(crate) fn capture_support_decision(
    arch: sayall_windows::os_arch::NativeArch,
    helper_found: bool,
    authorization_allowed: bool,
) -> (bool, Option<&'static str>) {
    if arch.is_explicitly_unsupported() {
        return (false, Some("arch_unsupported"));
    }
    if !helper_found {
        return (false, Some("helper_missing"));
    }
    if !authorization_allowed {
        return (false, Some("admin_required"));
    }
    (true, None)
}

/// 本机增强捕获的可用性。探测失败（`unknown`）时沿用 x64 路径与既有行为：
/// 一次探测失败不足以把功能判死。
pub fn capture_support() -> CaptureSupport {
    let arch = sayall_windows::os_arch::native_arch();
    let helper_found = locate_helper_exe_for(arch).is_some();
    let elevation = sayall_windows::user_account::elevation_kind();
    let authorization_allowed =
        sayall_windows::user_account::allows_capture_authorization(elevation);
    let (available, reason) = capture_support_decision(arch, helper_found, authorization_allowed);
    CaptureSupport {
        native_arch: arch.as_str().to_string(),
        helper_expected: arch.helper_file_name().to_string(),
        available,
        reason: reason.map(|value| value.to_string()),
    }
}

#[cfg(test)]
thread_local! {
    /// 测试专用覆盖：只替换**本线程**读到的任务文件路径，不碰 SystemRoot
    /// 或其他进程级环境变量。生产构建编译期就删掉。
    static TASK_FILE_OVERRIDE: std::cell::RefCell<Option<std::path::PathBuf>> =
        std::cell::RefCell::new(None);
}

/// 计划任务 XML 的路径。任务文件是否存在与 `schtasks /query` 的成功/失败
/// 是同一件事，但前者不需要启动子进程。
fn task_file_path() -> std::path::PathBuf {
    #[cfg(test)]
    {
        if let Some(path) = TASK_FILE_OVERRIDE.with(|slot| slot.borrow().clone()) {
            return path;
        }
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    std::path::Path::new(&root)
        .join("System32")
        .join("Tasks")
        .join(SCHEDULED_TASK_NAME)
}

/// 任务文件是否存在。`None` = 判断不了（权限 / IO 错误），不是"不存在"。
///
/// 为什么不用 `Path::is_file()`：它把"无权限"和"不存在"都压成 `false`，
/// 让调用方无法区分「明确不存在」与「需要回退查询」。
fn task_file_present_at(path: &std::path::Path) -> Option<bool> {
    match std::fs::metadata(path) {
        Ok(metadata) => Some(metadata.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

fn task_file_present() -> Option<bool> {
    task_file_present_at(&task_file_path())
}

/// 任务是否已注册（= 用户已授权）。只看退出码，不解析 GBK 输出。
///
/// 保留 `schtasks /query` 语义，供**启动对账与一次性操作**使用（任务文件存在
/// 但调度器不可用时，这里仍应返回 false）。**每秒轮询的 `status()` 不调用
/// 本函数**：系统关机时新进程初始化会失败（`0xc0000142`），`schtasks.exe`
/// 会弹系统错误框并阻塞关机——2026-11-10 用户反馈的关机弹窗即由此产生。
pub fn task_installed() -> bool {
    schtasks(&["/query", "/tn", SCHEDULED_TASK_NAME])
        .map(|ok| ok)
        .unwrap_or(false)
}

/// 触发助手（免提权）。助手带 `--follow-app`，会在主程序关闭后自行退出。
pub fn task_trigger() -> Result<(), String> {
    run_schtasks(&["/run", "/tn", SCHEDULED_TASK_NAME], "触发")
}

/// 结束助手（免提权尝试；被拒时由调用方走提权路径）。
/// **不移除任务**——授权保留，这是"只弹一次 UAC"的一部分。
pub fn task_stop() -> Result<(), String> {
    // 任务不存在时 `schtasks /end` 以「系统找不到指定的文件」失败，会把
    // 本就达成的关闭误报成失败（2026-12-05 真机：维护卸载后任务已删，
    // 开关关闭因此弹「关闭没有完成，仍是开启状态」）。没有任务 = 没有
    // 助手可停；存在但未运行的任务 /end 按 schtasks 语义直接成功。
    if schtasks(&["/query", "/tn", SCHEDULED_TASK_NAME]) == Some(false) {
        return Ok(());
    }
    run_schtasks(&["/end", "/tn", SCHEDULED_TASK_NAME], "停止")
}

/// 注册任务：弹**一次** UAC（PowerShell `Start-Process -Verb RunAs` 等到装完），
/// GUI 子系统的主程序没有自己的控制台，而 `schtasks` / `powershell` 都是
/// 控制台程序——不加这个标志，每次调用都会分配一个新控制台窗口并立刻
/// 消失（按键页每秒轮询任务状态 = **每秒闪一次黑窗**，2026-09-24 真机复现）。
/// dev 模式看不出来：那时主程序带着父控制台，子进程直接继承。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn silent_command(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// 弹一次 UAC 完成任务注册：**直接 ShellExecuteExW(runas) 助手本体**，
/// 不再经由 PowerShell。
///
/// 为什么必须换掉 PowerShell（2026-09-24 两轮真机证伪）：PowerShell 5.1
/// 对「UAC 被取消」的报错是**非终止性错误**，`-Command` 退出码 0——
/// 连 `-ErrorAction Stop` 都可能不产生预期效果（两次 passed 且任务
/// Date 未变）。「用户拒绝」与「用户允许」从此无法区分。
/// ShellExecuteExW 则给出操作系统级的确定信号：
///   用户点否 / 叉掉 UAC 窗口 → 返回 FALSE + GetLastError = ERROR_CANCELLED
///   用户允许 → hProcess 有效，等助手退出码（0 = 安装成功）
pub fn task_install_elevated(helper: &std::path::Path) -> Result<(), String> {
    if system_is_shutting_down() {
        return Err("系统正在关机，已取消计划任务授权。".to_string());
    }
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };

    let file: Vec<u16> = std::ffi::OsStr::new(helper)
        .encode_wide()
        .chain(Some(0))
        .collect();
    // lpParameters 是单个字符串；助手自 2026-10-04 起是 **GUI 子系统**程序：
    // 提权 / 计划任务拉起时不创建任何控制台窗口。`--hide-window` 保留为兼容
    // 参数（旧版助手用它隐藏自己的黑框；新版接受但无窗口可隐藏）。
    let parameters: Vec<u16> = "--install-task --hide-window"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();

    let mut sei = SHELLEXECUTEINFOW::default();
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    // NOCLOSEPROCESS：要 hProcess 等助手退出码；FLAG_NO_UI：失败不要
    // Shell 自己弹 UI，错误归我们表达。
    sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    sei.lpVerb = PCWSTR(verb.as_ptr());
    sei.lpFile = PCWSTR(file.as_ptr());
    sei.lpParameters = PCWSTR(parameters.as_ptr());
    // SW_HIDE 双保险：新版助手本就没有窗口；万一拉起的是尚未升级的旧版
    // 控制台助手，也让它隐藏启动，而不是闪一下黑框。
    sei.nShow = 0;

    if let Err(error) = unsafe { ShellExecuteExW(&mut sei) } {
        // 用户点「否」或叉掉 UAC 窗口都走这里：ERROR_CANCELLED (1223)。
        let cancelled = error.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0);
        sayall_windows::gatt_note(format!(
            "rc003 feature=enhanced-capture action=elevated_install outcome={} hresult={:?}",
            if cancelled {
                "cancelled_by_user"
            } else {
                "shell_execute_failed"
            },
            error.code()
        ));
        return Err(if cancelled {
            "授权未完成（UAC 被取消）。三键捕获保持关闭，可再次打开重试。".to_string()
        } else {
            format!("提权安装失败：{error}")
        });
    }
    let process = sei.hProcess;
    if process.is_invalid() || process == HANDLE::default() {
        return Err("提权流程没有返回助手进程句柄（安装未执行）".to_string());
    }
    unsafe {
        let _ = WaitForSingleObject(process, INFINITE);
    }
    let mut exit_code = 0u32;
    let _ = unsafe { GetExitCodeProcess(process, &mut exit_code) };
    // 退出码分流（2026-10-13，issue #206 第三轮报障人建议）：
    // 14 = 助手在`/rl highest` 任务路径上仍拿不到 SeDebugPrivilege（见助手
    // `enable_se_debug` 的退出码 14）——"再试一次"通常无效，日志里必须能一步分流。
    // 注意边界：捕获运行的退出码走计划任务，应用看不到；这里能覆盖的是应用直接
    // 等到的那些次数（--install-task 等）。
    if exit_code != 0 {
        let reason = if exit_code == 14 {
            "se_debug_unavailable"
        } else {
            "task_install_failed"
        };
        sayall_windows::gatt_note(format!(
            "rc003 feature=enhanced-capture action=elevated_install outcome=helper_exit exit_code={exit_code} reason={reason} retryable={}",
            exit_code != 14
        ));
    } else {
        sayall_windows::gatt_note(
            "rc003 feature=enhanced-capture action=elevated_install outcome=helper_exit exit_code=0"
                .to_owned(),
        );
    }
    if exit_code != 0 {
        return Err(if exit_code == 14 {
            // 原文只进诊断日志；界面把含"授权"的句子映射成用户语言。
            "系统授权没有生效（助手没有获得所需权限）。".to_string()
        } else {
            format!("授权未完成（助手注册计划任务失败，退出码 {exit_code}）。可再次打开重试。")
        });
    }
    Ok(())
}

/// 开关打开：**每次都重新授权**（弹一次 UAC 重装任务），然后触发。
/// 失败原样返回（调用方保持开关原状态）。
pub fn enable_capture() -> Result<(), String> {
    // 本机没有对应架构的载荷时直接拒绝（界面已按 `get_capture_support` 置灰，这里是兜底）：
    // 放它走下去只会白弹一次系统授权窗口，然后必然连不上（Issue #206）。
    let support = capture_support();
    if !support.available {
        sayall_windows::gatt_note(format!(
            "rc003 feature=enhanced-capture action=enable phase=completed terminal_result=failed \
             reason={} native_arch={} helper_expected={} retryable=false",
            support.reason.as_deref().unwrap_or("unavailable"),
            support.native_arch,
            support.helper_expected
        ));
        return Err(match support.reason.as_deref() {
            Some("arch_unsupported") => "这台电脑暂不支持全按键支持。".to_string(),
            Some("admin_required") => {
                "这台电脑需要管理员账户登录后才能开启全按键支持。基础语音和其他按键不受影响。"
                    .to_string()
            }
            _ => "安装包缺少本机需要的组件，全按键支持暂不可用；请重新安装本版本。".to_string(),
        });
    }
    // 清掉可能残留的停用信号：否则"关开关（没助手在跑）→ 立刻再开"时，
    // 新助手一启动就见到信号当场退出，开关开着却永远连不上。
    clear_stop_signal()?;
    let helper = locate_helper_exe().ok_or_else(|| {
        format!(
            "找不到 {}（检查安装布局，或设置 SAYALL_RC003_HELPER 指向它）",
            support.helper_expected
        )
    })?;
    // 2026-10-03 Andy 定稿：每次开启都重新授权——无条件重装任务，于是每次
    // 开启都会走一次 UAC（用户点了「是」才算这次授权）。为什么不是"关闭时
    // 删除任务"：提权进程创建的任务普通权限删不掉（真机实测），撤销只能以
    // "下次开启强制重装"落地。判据与 `status()` 同源（同一个常量）。
    if AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE {
        // 重授权成功的判据**不能是退出码**：PowerShell 5.1 对 UAC 取消的
        // 非终止性错误即使加了 -ErrorAction Stop 也可能退出 0（真机实测
        // 两次 passed 且任务 Date 未变）。硬判据是「任务的注册时间真的
        // 变了」——/create /f 会重写任务 XML 的 <Date>。
        let before = task_registered_at();
        task_install_elevated(&helper)?;
        let after = task_registered_at();
        let verified = match (before.as_deref(), after.as_deref()) {
            (_, None) => true,       // 基准/事后都读不到任务文件（罕见 ACL）：退回信任退出码
            (None, Some(_)) => true, // 之前无任务、之后有了 = 新建成功
            (Some(b), Some(a)) => b != a,
            (None, None) => true,
        };
        if !verified {
            return Err(
                "授权未完成（UAC 未被确认，任务没有重新注册）。三键捕获保持关闭，可再次打开重试。"
                    .to_string(),
            );
        }
    }
    let result = task_trigger();
    if result.is_ok() {
        clear_reauth_marker();
    }
    result
}

/// 开关关闭：结束助手，**不移除任务**（提权任务普通权限删不掉；授权视为作废，
/// 下次开启必弹 UAC——见 [`AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE`]）。
///
/// 主程序是普通权限，**杀不掉提权助手**；`schtasks /end` 只能停"当前任务
/// 实例"——若实例已换（任务重装、改名后旧进程挂着），它完全落空，
/// 旧助手就继续映射（2026-09-24 真机复现）。所以真正的停止通道是**文件
/// 信号**：写一个助手可见的标记，助手轮询到就自行退出（它有权限删自己）。
/// task_stop 保留为兜底（对恰好还是当前实例的任务有效）。
pub fn disable_capture() -> Result<(), String> {
    write_stop_signal_to(&stop_signal_path())?;
    task_stop()
}

/// 应用启动且开关为关时，清掉上一轮可能仍存活的助手。
///
/// 2026-12-03 现场：助手带 `--follow-app`，应用快速重启时桥接在宽限期内重连，
/// 旧助手会继续存活；而语音键报告层合成不随捕获目标清除，豆包在“开关关闭”
/// 状态下仍能收到合成右 Alt（见 `Bugs/2026-12-03-switch-off-residual-voice-synth.md`）。
///
/// 这里只写文件停止信号，不跑 `schtasks /end`：启动时没有用户动作，不应为了
/// 一个可能不存在的实例去启动 `schtasks.exe`。幂等——没有助手时只留下一个
/// 标记，`enable_capture` 会在下次开启前清掉它。
///
/// 边界：文件信号只对带 `--follow-app` 的助手生效（计划任务固定带该参数）。
/// 旧版/手动启动的实例不读信号，需要走 `disable_capture` 的 `task_stop` 兜底。
pub fn reap_residual_helper() -> Result<(), String> {
    write_stop_signal_to(&stop_signal_path())
}

/// 清掉停用信号；返回是否真的删除了文件。
///
/// 启动时开关为开会用到：上一次“开关为关”的启动清理可能留下信号，如果本次
/// 直接触发助手，助手一启动就会自行退出。开启路径本身也会清，但启动自动
/// 拉起不经过 `enable_capture`，所以这里必须补一次。
///
/// `Err` 只表示删除失败（权限 / 文件被占用等），不包含路径；`Ok(false)` 表示
/// 文件本来就不存在。两者必须区分：前者会让助手启动后立刻退出，不能静默。
pub fn clear_stop_signal() -> Result<bool, String> {
    clear_stop_signal_to(&stop_signal_path())
}

/// 写停用信号并确保父目录存在。抽成独立函数便于测试真实文件副作用。
fn write_stop_signal_to(path: &std::path::Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(path, b"stop").map_err(|error| format!("写停用信号失败：{error}"))
}

fn clear_stop_signal_to(path: &std::path::Path) -> Result<bool, String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("清理停用信号失败：{error}")),
    }
}

/// 停用信号文件：`%LOCALAPPDATA%\SayAll\rc003-capture-stop`。
/// 与助手侧 `app_stop_signal_path()` 的路径约定**必须逐字符一致**
/// （两侧各有一份常量，靠测试钉住——见 rc003_task 测试与助手自检）。
fn stop_signal_path() -> std::path::PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
        format!("{home}\\AppData\\Local")
    });
    std::path::PathBuf::from(base)
        .join("SayAll")
        .join("rc003-capture-stop")
}

/// 重授权标记：`%LOCALAPPDATA%\SayAll\rc003-reauth-required`。
///
/// **为什么需要**：授权（计划任务）由提权进程创建，普通权限的卸载器
/// **删不掉它**（真机实测：schtasks /delete 静默失败）——卸载时
/// 只能写这个标记作为「授权已应撤销」的凭证。应用启动见到标记就把
/// 开关回落为关闭；用户重新打开时 enable 强制重装任务（必弹 UAC），
/// 成功后清除标记。
///
/// 内容与写入时机（2026-09-28 修订）：**只有真卸载**（NSIS 把卸载器
/// 拷进临时目录跑，`$EXEDIR != $INSTDIR`）才写，内容为
/// `uninstalled=<卸载时刻 GetTickCount>`；升级安装原位调用旧卸载器
/// 不写。带 `uninstalled=` 前缀的新格式**任何安装都不删**（重装凭证）；
/// 旧格式（裸 tick / 字面 `reauth`）是历史版本卸载器产物，安装器侧
/// 只做过渡清理。与安装器侧写入的路径**必须逐字符一致**。
pub fn reauth_marker_path() -> std::path::PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
        format!("{home}\\AppData\\Local")
    });
    std::path::PathBuf::from(base)
        .join("SayAll")
        .join("rc003-reauth-required")
}

/// 是否处于「需重新授权」状态（安装/升级后的首次开启前）。
pub fn reauth_required() -> bool {
    reauth_marker_path().exists()
}

fn clear_reauth_marker() {
    let _ = std::fs::remove_file(reauth_marker_path());
}

/// 计划任务 XML 原文（UTF-16LE，带 BOM）。读不到就返回 `None`：任务缺失、被删除
/// 或当前用户没有读权限都走这一条。
fn task_xml() -> Option<String> {
    let bytes = std::fs::read(task_file_path()).ok()?;
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

/// 任务的注册时间（任务 XML 的 `<Date>`），作为「任务真的被重装过」的硬判据。
fn task_registered_at() -> Option<String> {
    extract_task_date(&task_xml()?)
}

fn extract_task_date(xml: &str) -> Option<String> {
    let start = xml.find("<Date>")? + "<Date>".len();
    let end = xml[start..].find("</Date>")? + start;
    Some(xml[start..end].to_string())
}

/// 任务注册的完整命令路径（`<Exec><Command>`）。
///
/// 完整路径只用于**本机判据**（文件是否存在、是否指向当前助手），
/// **不进日志**：日志只记录布尔结果。
fn extract_task_command_path(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = xml[start..].find("</Command>")? + start;
    // 先反转义再剥引号：`&quot;C:\...\helper.exe&quot;` 也是合法写法。
    let raw = unescape_xml_text(xml[start..end].trim());
    let raw = raw.trim().trim_matches('"').trim();
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

/// 任务注册的可执行文件名（`<Command>` 的最后一段路径）。
/// **只取文件名**：完整路径是个人路径，不进日志。
fn extract_task_command(xml: &str) -> Option<String> {
    let path = extract_task_command_path(xml)?;
    let name = path.rsplit(|c| c == '\\' || c == '/').next()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// 反转义任务 XML 里的文本实体（助手写任务时用 `xml_escape` 转义过路径）。
fn unescape_xml_text(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Windows 路径比较的规范化：引号、正斜杠、大小写、`\\?\` 前缀与尾随分隔符。
fn normalize_task_path(value: &str) -> String {
    let trimmed = value.trim().trim_matches('"').trim();
    let without_prefix = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    without_prefix
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// 计划任务指向的助手是不是**本架构**那一份（纯函数，便于单测）。
/// `None` = 拿不到命令：那属于"任务缺失"另一条判据，这里不表态。
pub(crate) fn task_target_verdict(command: Option<&str>, expected: &str) -> Option<bool> {
    Some(command?.trim().eq_ignore_ascii_case(expected))
}

/// 读取任务 XML 里的文本元素（纯函数）。`None` = 元素缺失或值为空。
fn extract_task_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let value = xml[start..end].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// 读取任务 XML 里的布尔设置项（纯函数）。`None` = 元素缺失或不是 true/false。
fn extract_task_bool(xml: &str, tag: &str) -> Option<bool> {
    match extract_task_text(xml, tag)?.to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// 任务级 `<Settings>` 片段。不能直接在整份 XML 里找 `<Enabled>`：
/// 触发器的 `<Enabled>` 可能先出现，读错一个就会把正常任务误判为停用。
fn task_settings(xml: &str) -> Option<&str> {
    let start = xml.find("<Settings>")? + "<Settings>".len();
    let end = xml[start..].find("</Settings>")? + start;
    Some(&xml[start..end])
}

fn task_enabled_verdict(xml: &str) -> Option<bool> {
    extract_task_bool(task_settings(xml)?, "Enabled")
}

/// 任务电源策略判据（纯函数）：`DisallowStartIfOnBatteries` 与
/// `StopIfGoingOnBatteries` 两项都为 false 才算通过。任一项缺失 → `None`
/// （不表态，交给别的判据）。
///
/// **为什么需要**（2026-10-13，issue #206 第三轮报障人实测）：旧版助手用
/// `schtasks /create` 的命令行形态注册任务，它会**固定**写出这两项为 true，
/// 而命令行没有任何开关能改。电池供电时调度器**静默拦截**任务动作：
/// LastRunTime 照更新、上次结果 0、进程不出现——助手从此起不来，应用只能看到
/// "助手没连上"并无限重试（报障人用对照实验定位：同一命令手写、不带电源策略的
/// 任务立刻能跑）。新版本改用 XML 注册、两项显式置 false（见助手 `task_xml`）；
/// 本判据供启动对账发现"旧形态任务"，回落开关等用户拨一次重建。
pub(crate) fn task_power_policy_verdict(xml: &str) -> Option<bool> {
    let disallow = extract_task_bool(xml, "DisallowStartIfOnBatteries")?;
    let stop = extract_task_bool(xml, "StopIfGoingOnBatteries")?;
    Some(!disallow && !stop)
}

/// 计划任务形态的完整快照（2026-11-25）。
///
/// 为什么需要：`schtasks /run` 只证明"调度器受理了"，不证明助手会启动。
/// 用户现场（保留数据升级）里任务存在、目标文件名也对，但 `<Command>` 指向
/// 一个已经不存在的旧安装路径；旧判据只比文件名，于是启动照常触发，助手
/// 连 `[ENV]` 都没有。快照把**能解释"为什么起不来"的字段**一次读齐：
/// 完整命令路径是否存在、是否指向当前助手、任务是否 Enabled、登录类型与
/// 运行级别是否仍是助手注册时的形态、电池策略是否通过。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub command_present: bool,
    pub command_exists: bool,
    pub command_matches: Option<bool>,
    pub target_file_matches: Option<bool>,
    pub enabled: Option<bool>,
    pub logon_type: Option<String>,
    pub run_level: Option<String>,
    pub power_policy: Option<bool>,
}

/// 任务不可用的具体原因（只进日志；界面统一显示"系统授权需要重新确认"）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskIssue {
    CommandMissing,
    CommandInvalid,
    Disabled,
    LogonTypeMismatch,
    RunLevelMismatch,
}

impl TaskIssue {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CommandMissing => "task_command_missing",
            Self::CommandInvalid => "task_command_invalid",
            Self::Disabled => "task_disabled",
            Self::LogonTypeMismatch => "task_logon_type_mismatch",
            Self::RunLevelMismatch => "task_run_level_mismatch",
        }
    }
}

impl TaskSnapshot {
    /// 返回第一个**明确**会让助手起不来的原因；`None` = 现有字段都正常
    /// （或字段缺失、不足以表态——缺失时不贸然回落）。
    pub fn issue(&self) -> Option<TaskIssue> {
        if !self.command_present {
            return Some(TaskIssue::CommandMissing);
        }
        if !self.command_exists || self.command_matches == Some(false) {
            return Some(TaskIssue::CommandInvalid);
        }
        if self.enabled == Some(false) {
            return Some(TaskIssue::Disabled);
        }
        if self.logon_type.as_deref().map_or(false, |value| {
            let value = value.trim().to_ascii_lowercase();
            value != "interactivetoken" && value != "interactivetokenorpassword"
        }) {
            return Some(TaskIssue::LogonTypeMismatch);
        }
        if self.run_level.as_deref().map_or(false, |value| {
            let value = value.trim().to_ascii_lowercase();
            value != "highestavailable" && value != "highest"
        }) {
            return Some(TaskIssue::RunLevelMismatch);
        }
        None
    }
}

pub(crate) fn task_snapshot_from_xml(
    xml: &str,
    expected_helper: &std::path::Path,
    helper_file_name: &str,
) -> TaskSnapshot {
    let command_path = extract_task_command_path(xml);
    let command_present = command_path.is_some();
    let command_exists = command_path
        .as_deref()
        .map_or(false, |path| std::path::Path::new(path).is_file());
    let expected = normalize_task_path(&expected_helper.display().to_string());
    let command_matches = command_path
        .as_deref()
        .map(|path| normalize_task_path(path) == expected);
    let target_file_matches =
        task_target_verdict(extract_task_command(xml).as_deref(), helper_file_name);
    TaskSnapshot {
        command_present,
        command_exists,
        command_matches,
        target_file_matches,
        enabled: task_enabled_verdict(xml),
        logon_type: extract_task_text(xml, "LogonType"),
        run_level: extract_task_text(xml, "RunLevel"),
        power_policy: task_power_policy_verdict(xml),
    }
}

/// 读取当前任务快照。任务不存在/任务 XML 读不到 → `None`（由
/// `task_installed` / `reauth_required` 那条判据处理，这里不重复表态）。
pub fn task_snapshot(
    expected_helper: &std::path::Path,
    helper_file_name: &str,
    installed: bool,
) -> Option<TaskSnapshot> {
    if !installed {
        return None;
    }
    Some(task_snapshot_from_xml(
        &task_xml()?,
        expected_helper,
        helper_file_name,
    ))
}

/// `enabled` 来自持久化的用户意图（AppSettings.rc003_capture_enabled），
/// **不是**"任务是否存在"——两者是不同的状态（见 TaskStatus 注释）。
pub fn status(enabled: bool) -> TaskStatus {
    // 本函数由按键页 / 连接页每秒调用一次（`get_rc003_task_status`）。
    // **绝不能启动 schtasks.exe**：系统关机时子进程初始化会失败
    // （`0xc0000142`），每次失败都弹一个系统错误框，关机被拖住 8–11 秒
    // （2026-11-10 用户反馈）。任务文件读不到时按"未安装"处理；界面开关
    // 读的是 `enabled`，`installed` 只用于诊断，不参与开关状态。
    let installed = task_file_present().unwrap_or(false);
    TaskStatus {
        installed,
        // 每次开启都会触发系统授权（UAC）——2026-10-03 起恒为 true，
        // 与 enable_capture 的强制重装同源（同一个常量）。
        authorization_required: AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE,
        enabled,
        helper_path: locate_helper_exe().map(|p| p.display().to_string()),
        last_error: None,
    }
}

/// `WM_QUERYENDSESSION` 观测到的关机/注销意图。
///
/// 为什么不能只依赖 `SM_SHUTTINGDOWN`：helper 可能在系统置位该指标之前就被
/// 结束，常驻对账先醒来就会抢跑一次 `schtasks /run`。窗口过程在
/// `WM_QUERYENDSESSION` 时置位本标志，`run_schtasks` 就能更早拒绝子进程。
/// 关机被取消时由 `WM_ENDSESSION(wParam=FALSE)` 清除，否则对账会一直被误拦。
static QUERY_END_SESSION: AtomicBool = AtomicBool::new(false);

/// 窗口过程收到 `WM_QUERYENDSESSION` 时调用。
pub(crate) fn note_query_end_session() {
    QUERY_END_SESSION.store(true, Ordering::Release);
}

/// 窗口过程收到 `WM_ENDSESSION(wParam=FALSE)`（关机被取消）时调用。
pub(crate) fn clear_query_end_session() {
    QUERY_END_SESSION.store(false, Ordering::Release);
}

/// 当前会话是否正在关机 / 重启。
///
/// 先看窗口过程观测到的 `WM_QUERYENDSESSION`，再兜底系统指标
/// `SM_SHUTTINGDOWN`。关机阶段系统会拒绝新进程初始化，`schtasks.exe`
/// 起不来时由系统弹出「应用程序无法正常启动(0xc0000142)」错误框；每个框
/// 都会拖住关机。任何后台线程（如常驻对账）都必须先问这里，不能再尝试
/// 拉起子进程。
fn system_is_shutting_down() -> bool {
    if QUERY_END_SESSION.load(Ordering::Acquire) {
        return true;
    }
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
    // SAFETY: GetSystemMetrics 只读取当前会话的系统指标，无副作用。
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

fn run_schtasks(args: &[&str], label: &str) -> Result<(), String> {
    if system_is_shutting_down() {
        return Err("系统正在关机，已跳过计划任务操作。".to_string());
    }
    let output = silent_command("schtasks")
        .args(args)
        .output()
        .map_err(|error| format!("无法执行 schtasks（{label}）：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Err(format!(
        "schtasks {label}失败：{}",
        if stderr.is_empty() { stdout } else { stderr }
    ))
}

/// `schtasks /query` 的成功/失败就是"存在/不存在"，不需要碰输出编码。
fn schtasks(args: &[&str]) -> Option<bool> {
    if system_is_shutting_down() {
        return None;
    }
    silent_command("schtasks")
        .args(args)
        .output()
        .ok()
        .map(|output| output.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_name_matches_helper_side() {
        // 与助手侧的常量逐字符一致。助手 --selftest 钉住它那一边，
        // 这里钉住这一边；两边任何一个改名而另一个没跟上，这条就会红。
        assert_eq!(SCHEDULED_TASK_NAME, "SayAll RC003 Helper");
    }

    #[test]
    fn trigger_args_use_task_name_verbatim() {
        // schtasks 的 /tn 值含空格，靠 Command 参数数组传递（不拼字符串），
        // 因此这里断言"一个参数就是完整任务名"，防止有人改成拼接后再踩编码坑。
        let name = SCHEDULED_TASK_NAME;
        assert!(name.contains(' '));
        assert!(!name.starts_with('"') && !name.ends_with('"'));
    }

    #[test]
    fn stop_signal_path_matches_helper_side() {
        // 停用信号路径与助手侧 app_stop_signal_path() 逐字符一致。
        // 这条路径错一个字符，停用就静默失效（旧助手继续映射）——
        // 2026-09-24 的"开关关了还能映射"正是停止通道不可靠的结果。
        let path = stop_signal_path();
        assert!(path.ends_with(std::path::Path::new("SayAll").join("rc003-capture-stop")));
    }

    #[test]
    fn stop_signal_write_creates_parent_and_is_idempotent() {
        // 2026-12-03：启动清理与显式关闭共用同一条写信号路径。这里验证真实
        // 文件副作用（父目录创建 + 内容），不启动助手。
        let dir = std::env::temp_dir().join(format!(
            "sayall-rc003-stop-signal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        let path = dir.join("nested").join("rc003-capture-stop");
        write_stop_signal_to(&path).expect("第一次写停用信号");
        assert_eq!(std::fs::read(&path).expect("读取停用信号"), b"stop");
        write_stop_signal_to(&path).expect("重复写停用信号必须幂等");
        assert_eq!(std::fs::read(&path).expect("再次读取停用信号"), b"stop");
        assert_eq!(
            clear_stop_signal_to(&path),
            Ok(true),
            "存在信号时必须报告已删除"
        );
        assert!(!path.exists(), "清理后停用信号不得残留");
        assert_eq!(
            clear_stop_signal_to(&path),
            Ok(false),
            "没有信号时清理必须幂等"
        );
        // 删除失败必须返回 Err，不能和“文件不存在”混成同一个 false：
        // 启动时若残留信号删不掉，助手会启动后立即退出。
        let dir_path = dir.join("not-a-file");
        std::fs::create_dir_all(&dir_path).expect("创建目录占位");
        assert!(
            clear_stop_signal_to(&dir_path).is_err(),
            "删除目录必须报错而不是静默成功"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reauth_marker_path_matches_installer_side() {
        // 重授权标记路径与安装器钩子写入的路径逐字符一致
        // （installer-hooks.nsh：$LOCALAPPDATA\SayAll\rc003-reauth-required）。
        // 错一个字符，"升级后需重新授权"就静默失效。
        let path = reauth_marker_path();
        assert!(path.ends_with(std::path::Path::new("SayAll").join("rc003-reauth-required")));
    }

    #[test]
    fn extracts_task_registration_date() {
        // 重授权成功判据 = 任务 XML 的 <Date> 变化。解析错了，
        // "UAC 取消被误判成功"那一整类问题就会回来。
        let xml = "<?xml version=\"1.0\"?><Task><RegistrationInfo><Date>2026-09-24T20:27:20</Date>\
                   <Author>SAYALL\\hd838</Author></RegistrationInfo></Task>";
        assert_eq!(
            extract_task_date(xml),
            Some("2026-09-24T20:27:20".to_string())
        );
        assert_eq!(extract_task_date("<Task></Task>"), None);
    }

    #[test]
    fn extracts_task_command_file_name_without_paths() {
        // 真实任务 XML 的形态：<Command> 是完整路径（可能带引号），参数在 <Arguments> 里。
        // 这里只允许取文件名——完整路径是个人路径，不能进日志。
        let xml = r#"<?xml version="1.0"?><Task><Actions><Exec>
            <Command>"C:\Users\someone\AppData\Local\无线麦 SayAll\sayall-helper.exe"</Command>
            <Arguments>--follow-app</Arguments></Exec></Actions></Task>"#;
        assert_eq!(
            extract_task_command(xml).as_deref(),
            Some("sayall-helper.exe")
        );
        // 不带引号 / 正斜杠 / 尾随空白都要能吃下
        assert_eq!(
            extract_task_command("<Command>C:/x/sayall-helper-arm64.exe </Command>").as_deref(),
            Some("sayall-helper-arm64.exe")
        );
        // 没有 <Command> 或值为空 → None（交给"任务缺失"那条判据）
        assert_eq!(extract_task_command("<Task></Task>"), None);
        assert_eq!(extract_task_command("<Command>   </Command>"), None);
    }

    #[test]
    fn task_target_verdict_flags_the_other_arch_helper() {
        // 2026-10-07 报障人现场：ARM64 机器上任务仍指向 x64 助手（覆盖安装保留了旧任务）
        assert_eq!(
            task_target_verdict(Some("sayall-helper.exe"), "sayall-helper-arm64.exe"),
            Some(false)
        );
        assert_eq!(
            task_target_verdict(Some("sayall-helper-arm64.exe"), "sayall-helper-arm64.exe"),
            Some(true)
        );
        // Windows 路径大小写不敏感
        assert_eq!(
            task_target_verdict(Some("SAYALL-HELPER-ARM64.EXE"), "sayall-helper-arm64.exe"),
            Some(true)
        );
        // 拿不到命令 → 不表态
        assert_eq!(task_target_verdict(None, "sayall-helper.exe"), None);
    }

    #[test]
    fn power_policy_verdict_reads_both_battery_flags() {
        // 2026-10-13 报障人现场形态：`schtasks /create` 命令行注册的任务
        // 两个电池策略都是 true → 电池供电下助手被静默拦下。
        let cli_style = r#"<?xml version="1.0"?><Task><Settings>
            <DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries>
            <StopIfGoingOnBatteries>true</StopIfGoingOnBatteries>
            </Settings></Task>"#;
        assert_eq!(task_power_policy_verdict(cli_style), Some(false));

        // 本版本 XML 注册的形态：两项都为 false。
        let xml_style = r#"<?xml version="1.0"?><Task><Settings>
            <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
            <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
            </Settings></Task>"#;
        assert_eq!(task_power_policy_verdict(xml_style), Some(true));

        // 半为真也算不通过（保守：宁可回落一次重建，也不让静默趴窝存在）。
        let half = r#"<Task><Settings>
            <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
            <StopIfGoingOnBatteries>true</StopIfGoingOnBatteries>
            </Settings></Task>"#;
        assert_eq!(task_power_policy_verdict(half), Some(false));

        // 任一项读不到 → 不表态（任务缺失/格式变化由其它判据处理）。
        assert_eq!(task_power_policy_verdict("<Task></Task>"), None);
        assert_eq!(
            task_power_policy_verdict(
                "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"
            ),
            None
        );
    }

    fn task_xml_with(command: &str, enabled: &str, logon_type: &str, run_level: &str) -> String {
        format!(
            r#"<?xml version="1.0"?><Task>
              <Principals><Principal id="Author">
                <LogonType>{logon_type}</LogonType>
                <RunLevel>{run_level}</RunLevel>
              </Principal></Principals>
              <Settings>
                <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
                <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
                {enabled}
              </Settings>
              <Actions Context="Author"><Exec>
                <Command>{command}</Command>
                <Arguments>--follow-app</Arguments>
              </Exec></Actions>
            </Task>"#
        )
    }

    fn current_exe_and_name() -> (std::path::PathBuf, String) {
        let exe = std::env::current_exe().expect("取当前测试程序路径");
        let name = exe
            .file_name()
            .expect("测试程序有文件名")
            .to_string_lossy()
            .to_string();
        (exe, name)
    }

    #[test]
    fn task_snapshot_accepts_a_healthy_task() {
        // 2026-11-25 现场：任务存在、文件名也对，但 <Command> 指向的旧路径
        // 已不存在；旧检查只比文件名，于是启动照常 /run，助手永远起不来。
        // 快照必须把完整路径、Enabled、登录类型与运行级别一起读出来。
        let (exe, name) = current_exe_and_name();
        let command = exe.display().to_string().replace('&', "&amp;");
        let xml = task_xml_with(
            &command,
            "<Enabled>true</Enabled>",
            "InteractiveToken",
            "HighestAvailable",
        );
        let snapshot = task_snapshot_from_xml(&xml, &exe, &name);
        assert!(snapshot.command_present);
        assert!(snapshot.command_exists);
        assert_eq!(snapshot.command_matches, Some(true));
        assert_eq!(snapshot.target_file_matches, Some(true));
        assert_eq!(snapshot.enabled, Some(true));
        assert_eq!(snapshot.power_policy, Some(true));
        assert_eq!(snapshot.issue(), None);
    }

    #[test]
    fn task_snapshot_flags_stale_missing_or_disabled_tasks() {
        let (exe, name) = current_exe_and_name();

        let stale = task_xml_with(
            r"C:\Definitely-Missing-SayAll\sayall-helper.exe",
            "<Enabled>true</Enabled>",
            "InteractiveToken",
            "HighestAvailable",
        );
        let snapshot = task_snapshot_from_xml(&stale, &exe, &name);
        assert!(!snapshot.command_exists);
        assert_eq!(snapshot.command_matches, Some(false));
        assert_eq!(snapshot.issue(), Some(TaskIssue::CommandInvalid));

        let missing = task_xml_with(
            "",
            "<Enabled>true</Enabled>",
            "InteractiveToken",
            "HighestAvailable",
        );
        assert_eq!(
            task_snapshot_from_xml(&missing, &exe, &name).issue(),
            Some(TaskIssue::CommandMissing)
        );

        let command = exe.display().to_string().replace('&', "&amp;");
        let disabled = task_xml_with(
            &command,
            "<Enabled>false</Enabled>",
            "InteractiveToken",
            "HighestAvailable",
        );
        assert_eq!(
            task_snapshot_from_xml(&disabled, &exe, &name).issue(),
            Some(TaskIssue::Disabled)
        );
    }

    #[test]
    fn task_snapshot_flags_principal_and_run_level_drift() {
        let (exe, name) = current_exe_and_name();
        let command = exe.display().to_string().replace('&', "&amp;");

        let password = task_xml_with(
            &command,
            "<Enabled>true</Enabled>",
            "Password",
            "HighestAvailable",
        );
        assert_eq!(
            task_snapshot_from_xml(&password, &exe, &name).issue(),
            Some(TaskIssue::LogonTypeMismatch)
        );

        let least = task_xml_with(
            &command,
            "<Enabled>true</Enabled>",
            "InteractiveToken",
            "LeastPrivilege",
        );
        assert_eq!(
            task_snapshot_from_xml(&least, &exe, &name).issue(),
            Some(TaskIssue::RunLevelMismatch)
        );
    }

    #[test]
    fn task_snapshot_reads_the_task_level_enabled_flag() {
        // <Enabled> 也出现在触发器里；读错一个就会把正常任务误判为停用。
        let (exe, name) = current_exe_and_name();
        let command = exe.display().to_string().replace('&', "&amp;");
        let xml = format!(
            r#"<Task><Triggers><Trigger><Enabled>false</Enabled></Trigger></Triggers>
               <Settings><Enabled>true</Enabled></Settings>
               <Actions><Exec><Command>{command}</Command></Exec></Actions></Task>"#
        );
        let snapshot = task_snapshot_from_xml(&xml, &exe, &name);
        assert_eq!(snapshot.enabled, Some(true));
        assert_eq!(snapshot.issue(), None);
    }

    #[test]
    fn task_snapshot_does_not_guess_missing_enabled_flag() {
        // 旧任务可能没有 <Enabled>；缺失时不表态，避免启动时误回落。
        let (exe, name) = current_exe_and_name();
        let command = exe.display().to_string().replace('&', "&amp;");
        let xml = task_xml_with(&command, "", "InteractiveToken", "HighestAvailable");
        let snapshot = task_snapshot_from_xml(&xml, &exe, &name);
        assert_eq!(snapshot.enabled, None);
        assert_eq!(snapshot.issue(), None);
    }

    #[test]
    fn task_command_path_is_unescaped_before_comparison() {
        let xml = r#"<Task><Actions><Exec>
            <Command>"C:\a&amp;b\sayall-helper.exe"</Command>
        </Exec></Actions></Task>"#;
        assert_eq!(
            extract_task_command_path(xml).as_deref(),
            Some(r"C:\a&b\sayall-helper.exe")
        );
    }

    #[test]
    fn every_enable_requires_reauthorization() {
        // 2026-10-03 Andy 定稿：每次打开开关都要重新弹窗 + 重新授权（每次都会
        // 弹 Windows 授权窗口）。这条一旦改回「任务在就不授权」，必须同步：
        // ① 前端弹窗（EnhancedCaptureConfirmDialog）文案与
        // ② ButtonsPage / ConnectionPage 的「每次开启都先弹确认」测试。
        assert!(AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE);
    }

    #[test]
    fn capture_support_reasons_are_stable_strings() {
        use sayall_windows::os_arch::NativeArch;
        // 不受支持的原生架构（如 32 位 ARM）：无论助手在不在，都判不可用且原因固定
        assert_eq!(
            capture_support_decision(NativeArch::Other, true, true),
            (false, Some("arch_unsupported"))
        );
        assert_eq!(
            capture_support_decision(NativeArch::Other, false, true),
            (false, Some("arch_unsupported"))
        );
        // 架构对得上但载荷缺失：只有这一种情况算 helper_missing
        assert_eq!(
            capture_support_decision(NativeArch::X64, false, true),
            (false, Some("helper_missing"))
        );
        assert_eq!(
            capture_support_decision(NativeArch::Arm64, false, true),
            (false, Some("helper_missing"))
        );
        // 标准用户：架构与载荷都正常也不能开（2026-11-26）
        assert_eq!(
            capture_support_decision(NativeArch::X64, true, false),
            (false, Some("admin_required"))
        );
        assert_eq!(
            capture_support_decision(NativeArch::Arm64, true, false),
            (false, Some("admin_required"))
        );
        // 优先报架构/载荷问题：用户先要换机器/重装，不是先换账号
        assert_eq!(
            capture_support_decision(NativeArch::Other, false, false).1,
            Some("arch_unsupported")
        );
        assert_eq!(
            capture_support_decision(NativeArch::X64, false, false).1,
            Some("helper_missing")
        );
        // 正常与"探测失败"都必须可用：探测失败不改既有行为
        assert_eq!(
            capture_support_decision(NativeArch::X64, true, true),
            (true, None)
        );
        assert_eq!(
            capture_support_decision(NativeArch::Arm64, true, true),
            (true, None)
        );
        assert_eq!(
            capture_support_decision(NativeArch::Unknown, true, true),
            (true, None)
        );
        // 这三条字符串是前端契约（`reason` 字段），改名即破坏界面判据
        assert_eq!(
            capture_support_decision(NativeArch::Other, false, true).1,
            Some("arch_unsupported")
        );
        assert_eq!(
            capture_support_decision(NativeArch::X64, true, false).1,
            Some("admin_required")
        );
    }

    #[test]
    fn helper_file_name_follows_the_native_arch() {
        use sayall_windows::os_arch::NativeArch;
        // 安装目录里的文件名按架构分（ADR 0003）；开发布局里 cargo 产物名不变，
        // 只多一层 triple 目录。
        assert_eq!(NativeArch::X64.helper_file_name(), "sayall-helper.exe");
        assert_eq!(
            NativeArch::Arm64.helper_file_name(),
            "sayall-helper-arm64.exe"
        );
        assert_eq!(
            dev_target_triple(NativeArch::Arm64),
            Some("aarch64-pc-windows-msvc")
        );
        assert_eq!(dev_target_triple(NativeArch::X64), None);
        assert_eq!(dev_target_triple(NativeArch::Unknown), None);
    }

    #[test]
    fn capture_support_reports_a_consistent_shape() {
        // 本机是 x64 且仓库里就有助手产物（开发布局）——这依赖环境，故只断言形状不变量：
        // 字段命名是前端契约，available 与 reason 必须自洽。
        let support = capture_support();
        assert!(matches!(
            support.native_arch.as_str(),
            "x64" | "arm64" | "unknown"
        ));
        assert!(support.helper_expected.ends_with(".exe"));
        assert_eq!(support.available, support.reason.is_none());
    }

    struct TaskFileGuard {
        previous: Option<std::path::PathBuf>,
        dir: std::path::PathBuf,
        path: std::path::PathBuf,
    }

    impl TaskFileGuard {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "sayall-rc003-status-{}-{label}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("创建临时目录");
            let path = dir.join(SCHEDULED_TASK_NAME);
            let previous = TASK_FILE_OVERRIDE.with(|slot| slot.replace(Some(path.clone())));
            Self {
                previous,
                dir,
                path,
            }
        }
    }

    impl Drop for TaskFileGuard {
        fn drop(&mut self) {
            TASK_FILE_OVERRIDE.with(|slot| *slot.borrow_mut() = self.previous.take());
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn status_reads_task_file_when_present() {
        // 2026-11-10 关机弹窗回归：`status()` 每秒被界面调用，绝不能启动
        // `schtasks.exe`。任务文件存在时应直接判 installed=true。
        //
        // 本测试与下一条合起来是"先红后绿"的回归：
        // * 机器上有真实任务时，缺文件那条在旧实现下会返回 true；
        // * 机器上没有真实任务时，有文件那条在旧实现下会返回 false。
        let guard = TaskFileGuard::new("present");
        std::fs::write(&guard.path, "<Task/>").expect("写临时任务文件");
        assert!(status(false).installed);
    }

    #[test]
    fn status_reports_not_installed_when_task_file_is_missing() {
        let _guard = TaskFileGuard::new("missing");
        assert!(!status(false).installed);
    }

    #[test]
    fn query_end_session_flag_blocks_until_cancelled() {
        // 窗口过程在 WM_QUERYENDSESSION 置位后，run_schtasks 必须立即拒绝；
        // 关机被取消（WM_ENDSESSION false）后要恢复，否则对账会一直被误拦。
        clear_query_end_session();
        assert!(!system_is_shutting_down());
        note_query_end_session();
        assert!(system_is_shutting_down());
        clear_query_end_session();
        assert!(!system_is_shutting_down());
    }
}
