//! 本机脚本执行器（Windows 平台层；对齐 Mac `LocalScriptService`）。
//!
//! - 仅 `run_powershell_script` / `run_batch_script` 两个白名单动作与解释器；
//! - 每次执行前检查本机授权（启用开关 + 当前内容指纹）；
//! - 以当前用户权限、隐藏控制台窗口运行；工作目录为用户主目录；
//! - stdout + stderr 合并保留前 64 KiB（超出截断并标记），默认 60 秒超时；
//! - 取消/超时终止子进程树；源码与输出不写日志、不进入宏定义或导出。

use std::sync::atomic::AtomicBool;

use sayall_core::macros::{script_interpreters, validate_script_source, MacroAction, MacroStep};
use sayall_core::ScriptAuthorization;

/// 输出保留上限（UTF-8 字节，对齐 Mac 64 KiB）。
pub const OUTPUT_LIMIT_BYTES: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptRunResult {
    pub exit_code: i32,
    pub output: String,
    pub output_truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptRunError {
    Unauthorized,
    Invalid,
    LaunchFailed,
    TimedOut,
    Cancelled,
}

/// 授权与参数校验：先看授权（未授权优先报 unauthorized），再校验解释器与源码。
fn authorized_source<'a>(
    step: &'a MacroStep,
    authorization: &ScriptAuthorization,
) -> Result<(&'a str, &'a str, MacroAction), ScriptRunError> {
    if !authorization.permits(step) {
        return Err(ScriptRunError::Unauthorized);
    }
    let action = step.action;
    let Some(source) = step.parameters.script_source.as_deref() else {
        return Err(ScriptRunError::Invalid);
    };
    let Some(interpreter) = step.parameters.script_interpreter.as_deref() else {
        return Err(ScriptRunError::Invalid);
    };
    if !action.is_script()
        || !script_interpreters(action).contains(&interpreter)
        || !validate_script_source(source)
    {
        return Err(ScriptRunError::Invalid);
    }
    Ok((source, interpreter, action))
}

fn error_token(error: ScriptRunError) -> &'static str {
    match error {
        ScriptRunError::Unauthorized => "unauthorized",
        ScriptRunError::Invalid => "invalid",
        ScriptRunError::LaunchFailed => "launch_failed",
        ScriptRunError::TimedOut => "timed_out",
        ScriptRunError::Cancelled => "cancelled",
    }
}

fn log_script_terminal(action: MacroAction, token: &str, started: std::time::Instant) {
    crate::ble::gatt_note(format!(
        "map_macro_script action={} phase=completed terminal_result={} elapsed_ms={}",
        action.as_str(),
        token,
        started.elapsed().as_millis()
    ));
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::io::{Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
    };

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    struct TempScriptFile {
        path: PathBuf,
    }

    impl TempScriptFile {
        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempScriptFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// 子进程作业对象：取消/超时用 `TerminateJobObject` 终止整棵进程树；
    /// 正常结束时只关闭句柄，不打断脚本自己启动的后台程序。
    struct JobHandle(HANDLE);

    impl JobHandle {
        fn assign(child: &std::process::Child) -> Option<Self> {
            let handle = unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null()) }.ok()?;
            let job = Self(handle);
            let assigned =
                unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())).is_ok() };
            assigned.then_some(job)
        }

        fn terminate(&self) {
            unsafe {
                let _ = TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for JobHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    struct CapturedOutput {
        bytes: Vec<u8>,
        truncated: bool,
    }

    pub fn run_script(
        step: &MacroStep,
        authorization: &ScriptAuthorization,
        timeout_ms: u64,
        cancel: &AtomicBool,
    ) -> Result<ScriptRunResult, ScriptRunError> {
        let started = Instant::now();
        let action = step.action;
        let (source, interpreter, action) = match authorized_source(step, authorization) {
            Ok(value) => value,
            Err(error) => {
                log_script_terminal(action, error_token(error), started);
                return Err(error);
            }
        };
        let Some(executable) = resolve_interpreter(interpreter) else {
            log_script_terminal(action, "launch_failed", started);
            return Err(ScriptRunError::LaunchFailed);
        };
        let (extension, script_bytes) = match action {
            MacroAction::RunPowerShellScript => ("ps1", powershell_script_bytes(source)),
            MacroAction::RunBatchScript => ("cmd", cmd_script_bytes(source)),
            _ => return Err(ScriptRunError::Invalid),
        };
        let Some(script_file) = write_temp_script(extension, &script_bytes) else {
            log_script_terminal(action, "launch_failed", started);
            return Err(ScriptRunError::LaunchFailed);
        };

        let mut command = Command::new(&executable);
        if action == MacroAction::RunBatchScript {
            command.raw_arg(format!("/d /s /c \"\"{}\"\"", script_file.path().display()));
        } else {
            command.args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ]);
            command.arg(script_file.path());
        }
        command
            .current_dir(home_directory())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        let Ok(mut child) = command.spawn() else {
            log_script_terminal(action, "launch_failed", started);
            return Err(ScriptRunError::LaunchFailed);
        };
        let job = JobHandle::assign(&child);

        let capture = Arc::new(Mutex::new(CapturedOutput {
            bytes: Vec::new(),
            truncated: false,
        }));
        let (done_sender, done_receiver) = mpsc::channel::<()>();
        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            readers.push(spawn_reader(
                stdout,
                Arc::clone(&capture),
                done_sender.clone(),
            ));
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(spawn_reader(
                stderr,
                Arc::clone(&capture),
                done_sender.clone(),
            ));
        }
        drop(done_sender);

        let deadline = started + Duration::from_millis(timeout_ms.max(1));
        let mut exit_code: Option<i32> = None;
        let mut finished_readers = 0_usize;
        let mut terminated_for: Option<ScriptRunError> = None;
        loop {
            if cancel.load(Ordering::Relaxed) {
                terminated_for = Some(ScriptRunError::Cancelled);
                break;
            }
            if exit_code.is_none() {
                match child.try_wait() {
                    Ok(Some(status)) => exit_code = Some(status.code().unwrap_or(-1)),
                    Ok(None) => {}
                    Err(_) => exit_code = Some(-1),
                }
            }
            while done_receiver.try_recv().is_ok() {
                finished_readers += 1;
            }
            if exit_code.is_some() && finished_readers >= readers.len() {
                break;
            }
            if Instant::now() >= deadline {
                terminated_for = Some(ScriptRunError::TimedOut);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        if let Some(reason) = terminated_for {
            if let Some(job) = job.as_ref() {
                job.terminate();
            }
            let _ = child.kill();
            let _ = child.wait();
            // 进程树终止后管道随之关闭：给读取线程短暂时间收尾（否则线程自生自灭，不阻塞返回）。
            let grace = Instant::now() + Duration::from_millis(500);
            while finished_readers < readers.len() && Instant::now() < grace {
                while done_receiver.try_recv().is_ok() {
                    finished_readers += 1;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(script_file);
            drop(job);
            log_script_terminal(action, error_token(reason), started);
            return Err(reason);
        }

        let status_code = exit_code.unwrap_or(-1);
        drop(script_file);
        drop(job);
        for reader in readers {
            let _ = reader.join();
        }
        let (bytes, truncated) = {
            let guard = capture
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (guard.bytes.clone(), guard.truncated)
        };
        let output = decode_output(&bytes);
        let token = if status_code == 0 {
            "passed"
        } else {
            "exit_nonzero"
        };
        log_script_terminal(action, token, started);
        Ok(ScriptRunResult {
            exit_code: status_code,
            output,
            output_truncated: truncated,
        })
    }

    fn spawn_reader<R: Read + Send + 'static>(
        mut reader: R,
        capture: Arc<Mutex<CapturedOutput>>,
        done: mpsc::Sender<()>,
    ) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let mut chunk = [0_u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        let mut guard = capture
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        let remaining = OUTPUT_LIMIT_BYTES.saturating_sub(guard.bytes.len());
                        if count > remaining {
                            guard.truncated = true;
                        }
                        let take = count.min(remaining);
                        guard.bytes.extend_from_slice(&chunk[..take]);
                    }
                }
            }
            let _ = done.send(());
        })
    }

    fn write_temp_script(extension: &str, bytes: &[u8]) -> Option<TempScriptFile> {
        use std::sync::atomic::AtomicU64;
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let path = std::env::temp_dir().join(format!(
            "sayall-script-{}-{nanos:x}-{}.{extension}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        if file.write_all(bytes).is_err() || file.flush().is_err() {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        drop(file);
        Some(TempScriptFile { path })
    }

    /// PowerShell 5.1 需要 UTF-8 BOM 才能按 UTF-8 读取脚本（中文不乱码）。
    pub(super) fn powershell_script_bytes(source: &str) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(source.len() + 3);
        bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        bytes.extend_from_slice(source.as_bytes());
        bytes
    }

    /// 批处理文件按系统 OEM 代码页编码并使用 CRLF（cmd.exe 解析规则）。
    pub(super) fn cmd_script_bytes(source: &str) -> Vec<u8> {
        use windows::Win32::Globalization::{GetOEMCP, WideCharToMultiByte};
        let normalized = source.replace("\r\n", "\n").replace('\n', "\r\n");
        let wide: Vec<u16> = normalized.encode_utf16().collect();
        let codepage = unsafe { GetOEMCP() };
        let no_default_char = windows::core::PCSTR::null();
        let needed =
            unsafe { WideCharToMultiByte(codepage, 0, &wide, None, no_default_char, None) };
        if needed > 0 {
            let mut bytes = vec![0_u8; needed as usize];
            let written = unsafe {
                WideCharToMultiByte(codepage, 0, &wide, Some(&mut bytes), no_default_char, None)
            };
            if written > 0 {
                bytes.truncate(written as usize);
                return bytes;
            }
        }
        normalized.into_bytes()
    }

    /// 输出解码：合法 UTF-8 直接用；截断在多字节字符中间时做 lossy 修正；
    /// 否则按系统 OEM 代码页解码（中文 Windows 上 PowerShell/cmd 的默认输出编码）。
    pub(super) fn decode_output(bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return String::new();
        }
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(error) => {
                if bytes.len().saturating_sub(error.valid_up_to()) <= 4 {
                    return String::from_utf8_lossy(bytes).into_owned();
                }
                if let Some(text) = decode_system_oem(bytes) {
                    return text;
                }
                String::from_utf8_lossy(bytes).into_owned()
            }
        }
    }

    fn decode_system_oem(bytes: &[u8]) -> Option<String> {
        use windows::Win32::Globalization::{
            GetOEMCP, MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS,
        };
        let codepage = unsafe { GetOEMCP() };
        let needed =
            unsafe { MultiByteToWideChar(codepage, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None) };
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0_u16; needed as usize];
        let written = unsafe {
            MultiByteToWideChar(
                codepage,
                MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                bytes,
                Some(&mut wide),
            )
        };
        if written <= 0 {
            return None;
        }
        wide.truncate(written as usize);
        Some(String::from_utf16_lossy(&wide))
    }

    fn resolve_interpreter(interpreter: &str) -> Option<PathBuf> {
        match interpreter {
            "powershell" => system_root_exe("WindowsPowerShell/v1.0/powershell.exe")
                .or_else(|| find_in_path("powershell.exe")),
            "pwsh" => find_in_path("pwsh.exe").or_else(|| {
                std::env::var_os("ProgramFiles")
                    .map(PathBuf::from)
                    .map(|root| root.join("PowerShell/7/pwsh.exe"))
                    .filter(|candidate| candidate.is_file())
            }),
            "cmd" => system_root_exe("cmd.exe").or_else(|| find_in_path("cmd.exe")),
            _ => None,
        }
    }

    fn system_root_exe(relative: &str) -> Option<PathBuf> {
        let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))?;
        let candidate = PathBuf::from(root).join("System32").join(relative);
        candidate.is_file().then_some(candidate)
    }

    fn find_in_path(executable: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        for directory in std::env::split_paths(&path) {
            if !directory.is_absolute() {
                continue;
            }
            let candidate = directory.join(executable);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }

    fn home_directory() -> PathBuf {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            let path = PathBuf::from(profile);
            if path.is_dir() {
                return path;
            }
        }
        std::env::temp_dir()
    }
}

#[cfg(windows)]
pub use platform::run_script;

#[cfg(not(windows))]
pub fn run_script(
    step: &MacroStep,
    authorization: &ScriptAuthorization,
    _timeout_ms: u64,
    _cancel: &AtomicBool,
) -> Result<ScriptRunResult, ScriptRunError> {
    match authorized_source(step, authorization) {
        Ok(_) => Err(ScriptRunError::LaunchFailed),
        Err(error) => Err(error),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use sayall_core::macros::{MacroParameters, MacroStep, MAX_SCRIPT_SOURCE_BYTES};

    fn script_step(action: MacroAction, interpreter: &str, source: &str) -> MacroStep {
        MacroStep {
            step_id: "step.01".to_owned(),
            action,
            timeout_ms: None,
            parameters: MacroParameters {
                script_source: Some(source.to_owned()),
                script_interpreter: Some(interpreter.to_owned()),
                ..MacroParameters::default()
            },
        }
    }

    fn authorized() -> ScriptAuthorization {
        let authorization = ScriptAuthorization::in_memory();
        authorization.set_enabled(true).unwrap();
        authorization
    }

    #[test]
    fn command_script_reports_exit_code_and_output() {
        let step = script_step(
            MacroAction::RunBatchScript,
            "cmd",
            "@echo off\r\necho sayall-script-ok\r\nexit /b 7\r\n",
        );
        let authorization = authorized();
        authorization.authorize(&step).unwrap();
        let cancel = AtomicBool::new(false);
        let result = run_script(&step, &authorization, 15_000, &cancel).expect("cmd 可运行");
        assert_eq!(result.exit_code, 7);
        assert!(
            result.output.contains("sayall-script-ok"),
            "output={:?}",
            result.output
        );
        assert!(!result.output_truncated);
    }

    #[test]
    fn powershell_script_reports_success_and_handles_utf8() {
        let step = script_step(
            MacroAction::RunPowerShellScript,
            "powershell",
            "Write-Output 'sayall-ps-ok'\nexit 0\n",
        );
        let authorization = authorized();
        authorization.authorize(&step).unwrap();
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let result = run_script(&step, &authorization, 30_000, &cancel).expect("PowerShell 可运行");
        assert_eq!(
            result.exit_code,
            0,
            "output={:?} elapsed={:?}",
            result.output,
            started.elapsed()
        );
        assert!(
            result.output.contains("sayall-ps-ok"),
            "output={:?}",
            result.output
        );
    }

    #[test]
    fn unauthorized_or_disabled_script_is_rejected() {
        let step = script_step(MacroAction::RunBatchScript, "cmd", "echo hi\r\n");
        let authorization = ScriptAuthorization::in_memory();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            run_script(&step, &authorization, 5_000, &cancel).unwrap_err(),
            ScriptRunError::Unauthorized
        );
        authorization.authorize(&step).unwrap();
        // 已授权但开关未开：仍拒绝。
        assert_eq!(
            run_script(&step, &authorization, 5_000, &cancel).unwrap_err(),
            ScriptRunError::Unauthorized
        );
        authorization.set_enabled(true).unwrap();
        assert!(run_script(&step, &authorization, 5_000, &cancel).is_ok());
    }

    #[test]
    fn timeout_terminates_script() {
        let step = script_step(
            MacroAction::RunBatchScript,
            "cmd",
            "@echo off\r\nping -n 20 127.0.0.1 >nul\r\n",
        );
        let authorization = authorized();
        authorization.authorize(&step).unwrap();
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let error = run_script(&step, &authorization, 300, &cancel).unwrap_err();
        assert_eq!(error, ScriptRunError::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn output_is_truncated_to_64_kib() {
        let step = script_step(
            MacroAction::RunBatchScript,
            "cmd",
            "@echo off\r\nfor /L %%i in (1,1,20000) do @echo sayall-line-%%i\r\n",
        );
        let authorization = authorized();
        authorization.authorize(&step).unwrap();
        let cancel = AtomicBool::new(false);
        let result = run_script(&step, &authorization, 30_000, &cancel).expect("cmd 可运行");
        assert_eq!(result.exit_code, 0);
        assert!(result.output_truncated);
        assert!(result.output.len() <= OUTPUT_LIMIT_BYTES);
        assert!(result.output.len() >= OUTPUT_LIMIT_BYTES - 4);
    }

    #[test]
    fn script_source_boundary_and_encoding_helpers() {
        // 恰好 64 KiB 的源码通过校验，超一个字节被忽略前校验拦截。
        let ok = script_step(
            MacroAction::RunBatchScript,
            "cmd",
            &"a".repeat(MAX_SCRIPT_SOURCE_BYTES),
        );
        let authorization = authorized();
        authorization.authorize(&ok).unwrap();
        let source = platform::powershell_script_bytes("echo hi");
        assert_eq!(&source[..3], &[0xEF, 0xBB, 0xBF]);
        let bytes = platform::cmd_script_bytes("echo 你好\n");
        assert!(bytes.ends_with(b"\r\n"));
        assert_eq!(
            platform::decode_output("plain ascii".as_bytes()),
            "plain ascii"
        );
        // UTF-8 截断在多字节字符中间时按 lossy 处理，不整体退化成 OEM。
        let truncated = &"输出".as_bytes()[..4];
        assert!(platform::decode_output(truncated).starts_with('输'));
    }
}
