//! 按键/语音后台部署状态与“一键修复”（2026-12-19）。
//!
//! 安装器 POSTINSTALL 把部署结果写到 `%LOCALAPPDATA%\SayAll\phone-service-status.txt`：
//! `setup=ok|failed|absent`、`exit=...`、`service=RUNNING|STOPPED|MISSING`、
//! `dir=programfiles|app`。应用只读这份文件判断是否提示“按键和语音还没有安装好”；
//! 当它为 failed / 服务未运行时，界面提供「修复」按钮。
//!
//! 修复 = 提权（UAC 一次）运行安装目录里随包的 `phone-service\install-service.ps1`，
//! 等价于安装器 POSTINSTALL 的部署，不需要用户重新下载安装包。修复结束后应用按
//! 安装器同一口径回写状态文件，下一次启动/轮询保持一致。
//!
//! 日志只落固定 token（dir/exit/service/阶段），不落路径、用户名或设备身份。

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PhoneServiceSetup {
    Ok,
    Failed,
    Absent,
    #[default]
    Unknown,
}

impl PhoneServiceSetup {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Absent => "absent",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PhoneServiceRuntime {
    Running,
    Stopped,
    Missing,
    #[default]
    Unknown,
}

impl PhoneServiceRuntime {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "RUNNING",
            Self::Stopped => "STOPPED",
            Self::Missing => "MISSING",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhoneServiceStatus {
    pub setup: PhoneServiceSetup,
    pub service: PhoneServiceRuntime,
    pub exit_code: Option<i32>,
}

impl PhoneServiceStatus {
    /// 部署没完成（setup=failed，或服务没在跑）且不是“本包不带该组件”的 absent。
    pub fn repair_required(&self) -> bool {
        if matches!(self.setup, PhoneServiceSetup::Absent) {
            return false;
        }
        if matches!(self.setup, PhoneServiceSetup::Failed) {
            return true;
        }
        matches!(
            self.service,
            PhoneServiceRuntime::Stopped | PhoneServiceRuntime::Missing
        )
    }
}

pub fn parse_status(raw: &str) -> PhoneServiceStatus {
    let mut status = PhoneServiceStatus::default();
    for line in raw.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "setup" => {
                status.setup = match value {
                    "ok" => PhoneServiceSetup::Ok,
                    "failed" => PhoneServiceSetup::Failed,
                    "absent" => PhoneServiceSetup::Absent,
                    _ => PhoneServiceSetup::Unknown,
                };
            }
            "service" => {
                status.service = match value {
                    "RUNNING" => PhoneServiceRuntime::Running,
                    "STOPPED" => PhoneServiceRuntime::Stopped,
                    "MISSING" => PhoneServiceRuntime::Missing,
                    _ => PhoneServiceRuntime::Unknown,
                };
            }
            "exit" => {
                status.exit_code = value.parse::<i32>().ok();
            }
            _ => {}
        }
    }
    status
}

pub fn status_file_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(
        PathBuf::from(local)
            .join("SayAll")
            .join("phone-service-status.txt"),
    )
}

pub fn read_status() -> PhoneServiceStatus {
    let Some(path) = status_file_path() else {
        return PhoneServiceStatus::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return PhoneServiceStatus::default();
    };
    parse_status(&raw)
}

fn render_status_file(setup: &str, exit_code: Option<i32>, service: &str, dir: &str) -> String {
    let exit = exit_code.map_or_else(|| "none".to_owned(), |code| code.to_string());
    format!("setup={setup}\nexit={exit}\nservice={service}\ndir={dir}\n")
}

fn write_status_file(setup: &str, exit_code: Option<i32>, service: &str, dir: &str) {
    let Some(path) = status_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, render_status_file(setup, exit_code, service, dir));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairPlan {
    pub script: PathBuf,
    pub payload_dir: PathBuf,
    pub relay_allow: PathBuf,
    pub service_dir: Option<PathBuf>,
    pub dir_token: &'static str,
}

/// 与安装器 `SayAllEnsurePhoneService` 同口径：默认安装目录用机器级服务目录；
/// 自选目录时服务跟随应用目录（`<INSTDIR>\service`）。
pub fn build_repair_plan(exe_path: &Path, default_app_dir: &Path) -> RepairPlan {
    let install_dir = exe_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let phone_service = install_dir.join("phone-service");
    let service_dir = if same_path(&install_dir, default_app_dir) {
        None
    } else {
        Some(install_dir.join("service"))
    };
    RepairPlan {
        script: phone_service.join("install-service.ps1"),
        payload_dir: phone_service.join("payload"),
        relay_allow: exe_path.to_path_buf(),
        dir_token: if service_dir.is_some() {
            "app"
        } else {
            "programfiles"
        },
        service_dir,
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

impl RepairPlan {
    pub fn is_present(&self) -> bool {
        self.script.is_file()
            && self
                .script
                .with_file_name("verify-driver-package.ps1")
                .is_file()
            && self.relay_allow.is_file()
            && self.payload_dir.join("PhoneHidBroker.exe").is_file()
    }

    pub fn script_arguments(&self) -> String {
        let mut args = vec![
            "-NoProfile".to_owned(),
            "-ExecutionPolicy".to_owned(),
            "Bypass".to_owned(),
            "-File".to_owned(),
            quote_path(&self.script),
            "-SourceDir".to_owned(),
            quote_path(&self.payload_dir),
            "-RelayServerAllow".to_owned(),
            quote_path(&self.relay_allow),
        ];
        if let Some(service_dir) = &self.service_dir {
            args.push("-ServiceDir".to_owned());
            args.push(quote_path(service_dir));
        }
        args.join(" ")
    }
}

fn quote_path(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

fn default_app_dir() -> Option<PathBuf> {
    let base = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from)?;
    Some(base.join("无线麦 SayAll"))
}

fn windows_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

fn system32_exe(name: &str) -> PathBuf {
    windows_root().join("System32").join(name)
}

fn powershell_exe() -> PathBuf {
    windows_root().join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PhoneServiceRepairResult {
    pub ok: bool,
    pub cancelled: bool,
    pub exit_code: Option<i32>,
    pub repair_required: bool,
    /// 应用启动时若缺少 relay token，进程内的中继宿主不会启动（OnceLock 缓存 None），
    /// 修复后需要重新打开应用才能让服务连上中继。
    pub restart_required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairError {
    Unavailable,
    LaunchFailed(u32),
    Timeout,
    TaskFailed,
}

impl RepairError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "repair_unavailable",
            Self::LaunchFailed(_) => "repair_launch_failed",
            Self::Timeout => "repair_timeout",
            Self::TaskFailed => "repair_task_failed",
        }
    }
}

pub fn repair_from_running_app() -> Result<PhoneServiceRepairResult, RepairError> {
    let exe = std::env::current_exe().map_err(|_| RepairError::Unavailable)?;
    let default_dir = default_app_dir().ok_or(RepairError::Unavailable)?;
    let plan = build_repair_plan(&exe, &default_dir);
    if !plan.is_present() {
        crate::ble::gatt_note(
            "phone_service_repair action=completed terminal_result=failed reason=payload_missing"
                .to_owned(),
        );
        return Err(RepairError::Unavailable);
    }
    crate::ble::gatt_note(format!(
        "phone_service_repair action=start dir={}",
        plan.dir_token
    ));
    run_plan_elevated(&plan)
}

fn query_service_state_token() -> &'static str {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(output) = std::process::Command::new(system32_exe("sc.exe"))
            .args(["query", "SayAllService"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        else {
            return "UNKNOWN";
        };
        let text = String::from_utf8_lossy(&output.stdout);
        if text.contains("RUNNING") {
            return "RUNNING";
        }
        if !output.status.success() {
            return "MISSING";
        }
        "STOPPED"
    }
    #[cfg(not(windows))]
    {
        "UNKNOWN"
    }
}

#[cfg(windows)]
enum ElevatedOutcome {
    Cancelled,
    Exited(i32),
}

#[cfg(windows)]
fn run_plan_elevated(plan: &RepairPlan) -> Result<PhoneServiceRepairResult, RepairError> {
    let program = powershell_exe();
    let arguments = plan.script_arguments();
    let workdir = plan
        .relay_allow
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let dir_token = plan.dir_token;
    match run_elevated(program, arguments, workdir) {
        Ok(ElevatedOutcome::Cancelled) => {
            let status = read_status();
            crate::ble::gatt_note(format!(
                "phone_service_repair action=completed terminal_result=cancelled dir={dir_token}"
            ));
            Ok(PhoneServiceRepairResult {
                ok: false,
                cancelled: true,
                exit_code: None,
                repair_required: status.repair_required(),
                restart_required: false,
            })
        }
        Ok(ElevatedOutcome::Exited(code)) => {
            let service = query_service_state_token();
            let ok = code == 0 && service == "RUNNING";
            write_status_file(
                if ok { "ok" } else { "failed" },
                Some(code),
                service,
                dir_token,
            );
            let status = read_status();
            let repair_required = status.repair_required();
            let restart_required = ok && crate::phone_hid::PhoneRelayHost::shared().is_none();
            crate::ble::gatt_note(format!(
                "phone_service_repair action=completed terminal_result={} exit={} service={} dir={} restart_required={}",
                if ok { "passed" } else { "failed" },
                code,
                service,
                dir_token,
                restart_required
            ));
            Ok(PhoneServiceRepairResult {
                ok: ok && !repair_required,
                cancelled: false,
                exit_code: Some(code),
                repair_required,
                restart_required,
            })
        }
        Err(error) => {
            crate::ble::gatt_note(format!(
                "phone_service_repair action=completed terminal_result=failed reason={} dir={dir_token}",
                error.code()
            ));
            Err(error)
        }
    }
}

#[cfg(not(windows))]
fn run_plan_elevated(_plan: &RepairPlan) -> Result<PhoneServiceRepairResult, RepairError> {
    Err(RepairError::Unavailable)
}

#[cfg(windows)]
fn run_elevated(
    program: PathBuf,
    arguments: String,
    workdir: PathBuf,
) -> Result<ElevatedOutcome, RepairError> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED, WAIT_TIMEOUT};
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let to_wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
    let verb = to_wide("runas");
    let file = to_wide(&program.to_string_lossy());
    let params = to_wide(&arguments);
    let dir = to_wide(&workdir.to_string_lossy());
    std::thread::Builder::new()
        .name("sayall-phone-service-repair".to_owned())
        .spawn(move || -> Result<ElevatedOutcome, RepairError> {
            struct Com(bool);
            impl Drop for Com {
                fn drop(&mut self) {
                    if self.0 {
                        unsafe {
                            CoUninitialize();
                        }
                    }
                }
            }
            let com = Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() });
            let _com = com;
            let mut info = SHELLEXECUTEINFOW {
                cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
                lpVerb: PCWSTR(verb.as_ptr()),
                lpFile: PCWSTR(file.as_ptr()),
                lpParameters: PCWSTR(params.as_ptr()),
                lpDirectory: PCWSTR(dir.as_ptr()),
                nShow: SW_HIDE.0,
                ..Default::default()
            };
            if let Err(error) = unsafe { ShellExecuteExW(&mut info) } {
                let last = unsafe { GetLastError() };
                if last == ERROR_CANCELLED || error.code().0 == (0x8007_04C7u32 as i32) {
                    return Ok(ElevatedOutcome::Cancelled);
                }
                return Err(RepairError::LaunchFailed(last.0));
            }
            let process = info.hProcess;
            if process.is_invalid() {
                return Err(RepairError::LaunchFailed(0));
            }
            let wait = unsafe { WaitForSingleObject(process, 180_000) };
            if wait == WAIT_TIMEOUT {
                let _ = unsafe { CloseHandle(process) };
                return Err(RepairError::Timeout);
            }
            let mut code = 0_u32;
            let got = unsafe { GetExitCodeProcess(process, &mut code) };
            let _ = unsafe { CloseHandle(process) };
            if got.is_err() {
                return Err(RepairError::TaskFailed);
            }
            Ok(ElevatedOutcome::Exited(code as i32))
        })
        .map_err(|_| RepairError::TaskFailed)?
        .join()
        .map_err(|_| RepairError::TaskFailed)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_failed_installer_status_requires_repair() {
        let status = parse_status("setup=failed\nexit=1\nservice=MISSING\ndir=programfiles\n");
        assert_eq!(status.setup, PhoneServiceSetup::Failed);
        assert_eq!(status.service, PhoneServiceRuntime::Missing);
        assert_eq!(status.exit_code, Some(1));
        assert!(status.repair_required());
    }

    #[test]
    fn parse_ok_running_status_does_not_require_repair() {
        let status = parse_status("setup=ok\nexit=0\nservice=RUNNING\ndir=programfiles\n");
        assert_eq!(status.setup, PhoneServiceSetup::Ok);
        assert_eq!(status.service, PhoneServiceRuntime::Running);
        assert!(!status.repair_required());
    }

    #[test]
    fn stopped_or_missing_service_requires_repair_even_when_setup_is_ok() {
        for service in ["STOPPED", "MISSING"] {
            let status = parse_status(&format!("setup=ok\nexit=0\nservice={service}\ndir=app\n"));
            assert!(status.repair_required(), "{service}");
        }
    }

    #[test]
    fn absent_or_unknown_status_does_not_trigger_repair() {
        assert!(
            !parse_status("setup=absent\nexit=none\nservice=MISSING\ndir=absent\n")
                .repair_required()
        );
        assert!(!parse_status("").repair_required());
        assert!(!parse_status("garbage").repair_required());
    }

    #[test]
    fn repair_plan_matches_installer_service_dir_rules() {
        let default_app = Path::new(r"C:\Program Files\无线麦 SayAll");
        let default_plan =
            build_repair_plan(&default_app.join("sayall-windows-app.exe"), default_app);
        assert_eq!(default_plan.service_dir, None);
        assert_eq!(default_plan.dir_token, "programfiles");
        let args = default_plan.script_arguments();
        assert!(args.contains(
            "-File \"C:\\Program Files\\无线麦 SayAll\\phone-service\\install-service.ps1\""
        ));
        assert!(args.contains(
            "-RelayServerAllow \"C:\\Program Files\\无线麦 SayAll\\sayall-windows-app.exe\""
        ));
        assert!(!args.contains("-ServiceDir"));

        let custom_app = Path::new(r"D:\Apps\SayAll");
        let custom_plan =
            build_repair_plan(&custom_app.join("sayall-windows-app.exe"), default_app);
        assert_eq!(custom_plan.service_dir, Some(custom_app.join("service")));
        assert_eq!(custom_plan.dir_token, "app");
        let args = custom_plan.script_arguments();
        assert!(args.contains("-SourceDir \"D:\\Apps\\SayAll\\phone-service\\payload\""));
        assert!(args.contains("-ServiceDir \"D:\\Apps\\SayAll\\service\""));
    }

    #[test]
    fn repair_plan_requires_script_verify_payload_and_exe() {
        let root =
            std::env::temp_dir().join(format!("sayall-phone-service-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let app = root.join("app");
        std::fs::create_dir_all(app.join("phone-service").join("payload")).unwrap();
        let exe = app.join("sayall-windows-app.exe");
        std::fs::write(&exe, b"x").unwrap();
        let plan = build_repair_plan(&exe, Path::new(r"C:\Program Files\无线麦 SayAll"));
        assert!(!plan.is_present());
        std::fs::write(app.join("phone-service").join("install-service.ps1"), b"x").unwrap();
        assert!(!plan.is_present());
        std::fs::write(
            app.join("phone-service").join("verify-driver-package.ps1"),
            b"x",
        )
        .unwrap();
        assert!(!plan.is_present());
        std::fs::write(
            app.join("phone-service")
                .join("payload")
                .join("PhoneHidBroker.exe"),
            b"x",
        )
        .unwrap();
        assert!(plan.is_present());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn status_file_render_round_trips_through_parser() {
        let raw = render_status_file("ok", Some(0), "RUNNING", "app");
        let parsed = parse_status(&raw);
        assert_eq!(parsed.setup, PhoneServiceSetup::Ok);
        assert_eq!(parsed.service, PhoneServiceRuntime::Running);
        assert_eq!(parsed.exit_code, Some(0));
        assert!(!parsed.repair_required());
        let failed = parse_status(&render_status_file("failed", Some(2), "MISSING", "app"));
        assert!(failed.repair_required());
    }
}
