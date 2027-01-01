//! 前台置前中继：高完整性/SYSTEM 前台窗口存在时，应用进程无法
//! SetForegroundWindow。SYSTEM 会话中的 ETW 采集器提供一条受控置前管道：
//! 应用发送目标 HWND，采集器调用 SetForegroundWindow 并回执。

use crate::relay_common::{create_pipe_instance, PipeSecurity};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, DisconnectNamedPipe, GetNamedPipeClientProcessId, PeekNamedPipe,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VK_MENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, PeekMessageW,
    SetForegroundWindow, SwitchToThisWindow, MSG, PM_NOREMOVE,
};

pub const PIPE_NAME: &str = r"\\.\pipe\SayAll.ForegroundRelay.v1";
const FRAME_REQUEST: u8 = b'F';
const ACK_OK: u8 = b'K';
const ACK_ERR: u8 = b'E';
const ACK_NO_FOREGROUND: u8 = b'0';
const ACK_ATTACH_FAILED: u8 = b'A';
const ACK_SETFG_REJECTED: u8 = b'C';
const ACK_MISMATCH: u8 = b'D';
const CONNECT_TIMEOUT: Duration = Duration::from_millis(350);
const ACK_TIMEOUT: Duration = Duration::from_millis(450);

/// 应用侧：请求 SYSTEM 会话中的采集器把 `hwnd` 置前。采集器未运行时快速失败。
pub fn request_foreground(hwnd: isize) -> Result<(), &'static str> {
    request_foreground_on(PIPE_NAME, hwnd)
}

fn request_foreground_on(name: &str, hwnd: isize) -> Result<(), &'static str> {
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let pipe = loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(name)
        {
            Ok(pipe) => break pipe,
            Err(error) => {
                let code = error.raw_os_error();
                if code == Some(2) || code == Some(3) {
                    return Err("host_unavailable");
                }
                if Instant::now() >= deadline {
                    return Err("connect_timeout");
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    };
    let mut frame = [0u8; 9];
    frame[0] = FRAME_REQUEST;
    frame[1..9].copy_from_slice(&(hwnd as u64).to_le_bytes());
    let mut writer = &pipe;
    writer.write_all(&frame).map_err(|_| "write_failed")?;
    let handle = HANDLE(pipe.as_raw_handle() as _);
    let deadline = Instant::now() + ACK_TIMEOUT;
    loop {
        let mut available = 0u32;
        let ok = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) };
        if ok.is_err() {
            return Err("pipe_failed");
        }
        if available > 0 {
            let mut byte = [0u8; 1];
            let mut reader = &pipe;
            if reader.read(&mut byte).ok() != Some(1) {
                return Err("ack_read_failed");
            }
            return match byte[0] {
                ACK_OK => Ok(()),
                ACK_NO_FOREGROUND => Err("host_no_foreground"),
                ACK_ATTACH_FAILED => Err("attach_failed"),
                ACK_SETFG_REJECTED => Err("setfg_rejected"),
                ACK_MISMATCH => Err("fg_mismatch"),
                _ => Err("foreground_denied"),
            };
        }
        if Instant::now() >= deadline {
            return Err("ack_timeout");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn tap_alt_unlock() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MENU,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe {
        SendInput(
            &[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

/// 采集器侧（SYSTEM 用户会话）：启动置前服务线程。`verify_client` 必须校验
/// 连接方进程（路径 + SHA-256），不信任管道内的任何自报身份。
pub fn spawn_host(verify_client: impl Fn(u32) -> bool + Send + 'static) -> bool {
    spawn_host_on(PIPE_NAME, verify_client)
}

fn spawn_host_on(name: &'static str, verify_client: impl Fn(u32) -> bool + Send + 'static) -> bool {
    thread::Builder::new()
        .name("foreground-host".to_owned())
        .spawn(move || {
            let Some(security) = PipeSecurity::build_authenticated() else {
                return;
            };
            let security = Arc::new(security);
            loop {
                let pipe = match create_pipe_instance(name, &security) {
                    Ok(pipe) => pipe,
                    Err(_) => {
                        thread::sleep(Duration::from_millis(500));
                        continue;
                    }
                };
                let connected =
                    unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle() as _), None) };
                let error = std::io::Error::last_os_error();
                let already = error.raw_os_error() == Some(535);
                if connected.is_err() && !already {
                    thread::sleep(Duration::from_millis(200));
                    continue;
                }
                let mut pid = 0u32;
                let pid_result = unsafe {
                    GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle() as _), &mut pid)
                };
                let verified = pid_result.is_ok() && verify_client(pid);
                if verified {
                    let mut frame = [0u8; 9];
                    let mut reader = &pipe;
                    if reader.read_exact(&mut frame).is_ok() && frame[0] == FRAME_REQUEST {
                        let raw =
                            u64::from_le_bytes(frame[1..9].try_into().unwrap_or([0; 8])) as isize;
                        let target =
                            windows::Win32::Foundation::HWND(raw as *mut core::ffi::c_void);
                        // SYSTEM 服务进程不是前台进程；挂接前台线程输入队列后
                        // SetForegroundWindow 才能跨完整性把目标窗口置前。
                        let mut message = MSG::default();
                        let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
                        let foreground = unsafe { GetForegroundWindow() };
                        let foreground_thread =
                            unsafe { GetWindowThreadProcessId(foreground, None) };
                        let current_thread = unsafe { GetCurrentThreadId() };
                        let attached = foreground_thread != 0
                            && foreground_thread != current_thread
                            && unsafe {
                                AttachThreadInput(foreground_thread, current_thread, true)
                            }
                            .as_bool();
                        tap_alt_unlock();
                        let mut set_ok = unsafe { SetForegroundWindow(target) }.as_bool();
                        if !set_ok {
                            let _ = unsafe { BringWindowToTop(target) };
                            set_ok = unsafe { SetForegroundWindow(target) }.as_bool();
                        }
                        let mut ok = set_ok;
                        if attached {
                            let _ = unsafe {
                                AttachThreadInput(foreground_thread, current_thread, false)
                            };
                        }
                        if !set_ok {
                            unsafe { SwitchToThisWindow(target, true) };
                        }
                        for _ in 0..8 {
                            if unsafe { GetForegroundWindow() } == target {
                                ok = true;
                                break;
                            }
                            thread::sleep(Duration::from_millis(20));
                        }
                        let ack = [if ok {
                            ACK_OK
                        } else if foreground.0.is_null() {
                            ACK_NO_FOREGROUND
                        } else if !attached {
                            ACK_ATTACH_FAILED
                        } else if !set_ok {
                            ACK_SETFG_REJECTED
                        } else {
                            ACK_MISMATCH
                        }];
                        let mut writer = &pipe;
                        let _ = writer.write_all(&ack);
                        let _ = unsafe {
                            windows::Win32::Storage::FileSystem::FlushFileBuffers(HANDLE(
                                pipe.as_raw_handle() as _,
                            ))
                        };
                    }
                }
                unsafe {
                    let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
                }
            }
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, ShowWindow, SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE,
    };

    #[test]
    fn host_and_client_roundtrip() {
        let name = Box::leak(
            format!(
                r"\\.\pipe\SayAll.ForegroundRelay.test.{}",
                std::process::id()
            )
            .into_boxed_str(),
        );
        assert!(spawn_host_on(name, |_| true));
        let target = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("SayAllForegroundRelayTest"),
                WINDOW_STYLE(0x9000_0000),
                20,
                20,
                200,
                120,
                None,
                None,
                None,
                None,
            )
        }
        .expect("create target window");
        unsafe {
            let _ = ShowWindow(target, SW_SHOW);
        }
        let mut outcome = Err("not_run");
        for _ in 0..20 {
            outcome = request_foreground_on(name, target.0 as isize);
            if outcome.is_ok() {
                break;
            }
            if outcome == Err("host_unavailable") {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            break;
        }
        unsafe {
            let _ = DestroyWindow(target);
        }
        assert_eq!(outcome, Ok(()), "foreground relay failed: {outcome:?}");
    }
}
