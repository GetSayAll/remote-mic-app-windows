//! In-app relay host (2026-12-04, M2.5): the app itself is the medium-integrity relay
//! server. The elevated service (`tools/phone-hid-broker-service`, `--relay auto`)
//! discovers `\\.\pipe\SayAll.PhoneDoubaoRelay.v1.<pid>`, verifies this executable against
//! the installer-pinned `relay.allow` (path + SHA-256), connects OUT, presents the shared
//! token and serves framed sessions: the app writes START/END/ABORT plus command bytes
//! (D/K/U), the service echoes every command and submits the device-level Alt.
//!
//! 1B（实体遥控器语音）：左 Alt 在 D 之前先发 `X` + 选择器（1=左 Alt / 2=右 Alt），
//! 服务端回显两者即表示该会话使用所选键。右 Alt 不带 `X`，未升级的服务端也能
//! 继续工作；未知选择器由服务端拒回声、客户端短超时回落（fail-closed）。
//!
//! This replaces the env-var test broker (`SAYALL_TEST_PHONE_HID_PID`) and the separate
//! medium holder process. One hop (write + echo read) is bounded so an expired executor
//! lease recycles the link instead of parking a session forever; the service re-attaches
//! automatically.

use crate::phone_voice::{VirtualHidHold, VirtualHidTrigger};
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    PeekNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const RELAY_PIPE_PREFIX: &str = r"\\.\pipe\SayAll.PhoneDoubaoRelay.v1.";
const DEFAULT_TOKEN_PATH: &str = r"C:\ProgramData\SayAllPhoneVoiceTest\relay.token";
const FRAME_START: u8 = b'S';
const FRAME_END: u8 = b'E';
const FRAME_ABORT: u8 = b'A';
/// 会话键选择帧（1B）：`X` + 选择器。服务端回显两者才开始 hold。
const FRAME_KEY: u8 = b'X';
const KEY_LEFT_ALT: u8 = 1;
const KEY_RIGHT_ALT: u8 = 2;
const TOKEN_HELLO: u8 = b'H';
const TOKEN_LEN: usize = 32;
/// Upper bound for one hop (a command write plus its echo read). Mirrors the holder's
/// bounded echo; an expiry aborts the session and recycles the link.
const HOP_TIMEOUT: Duration = Duration::from_secs(10);
/// 键选择交换只用于确认服务端认识 `X`。旧服务会把 `X` 当协议违规并立刻结束
/// 会话；短超时让客户端在 preflight 阶段就回落，而不是等满 `HOP_TIMEOUT`。
const KEY_HOP_TIMEOUT: Duration = Duration::from_millis(1500);
const KEEPALIVE: Duration = Duration::from_secs(2);
/// While idle the serve thread must periodically check that the client end still exists.
/// A dead client (service stopped/lock recycle) leaves this instance parked in the
/// connected state; every re-attach then fails with pipe-busy and the relay stays deaf
/// until the app restarts. A Peek on this interval turns that into a bounded recycle.
const LINK_PROBE: Duration = Duration::from_secs(5);
const FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;

/// Token file: 32 raw bytes or 64 hex characters (installer-provisioned).
pub(crate) fn parse_token(raw: &[u8]) -> Option<[u8; TOKEN_LEN]> {
    if raw.len() == TOKEN_LEN {
        let mut token = [0u8; TOKEN_LEN];
        token.copy_from_slice(raw);
        return Some(token);
    }
    let text = std::str::from_utf8(raw).ok()?.trim();
    if text.len() != TOKEN_LEN * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut token = [0u8; TOKEN_LEN];
    for (index, slot) in token.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(token)
}

fn read_token() -> Option<[u8; TOKEN_LEN]> {
    parse_token(&std::fs::read(DEFAULT_TOKEN_PATH).ok()?)
}

/// Current user SID string for the pipe DACL (`0x12019F` grants the creator
/// FILE_CREATE_PIPE_INSTANCE plus data access, attributes, read control and synchronize).
fn current_user_sid_string() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut size = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut size);
        let mut buffer = vec![0u8; size as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut _),
            size,
            &mut size,
        );
        let _ = CloseHandle(token);
        ok.ok()?;
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let value = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0 as *mut _)));
        value
    }
}

struct PipeSecurity {
    descriptor: *mut core::ffi::c_void,
}

unsafe impl Send for PipeSecurity {}

impl PipeSecurity {
    fn build() -> Option<Self> {
        let sid = current_user_sid_string()?;
        let sddl = format!("D:P(D;;GA;;;NU)(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x12019F;;;{sid})");
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut descriptor = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR::from_raw(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
            .ok()?;
        }
        Some(Self {
            descriptor: descriptor.0,
        })
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        if !self.descriptor.is_null() {
            unsafe { LocalFree(Some(HLOCAL(self.descriptor))) };
        }
    }
}

fn create_relay_instance(security: &PipeSecurity) -> std::io::Result<std::fs::File> {
    let name: Vec<u16> = format!("{}{}", RELAY_PIPE_PREFIX, std::process::id())
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.descriptor,
        bInheritHandle: false.into(),
    };
    unsafe {
        let handle = CreateNamedPipeW(
            PCWSTR::from_raw(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAGS_AND_ATTRIBUTES(FIRST_PIPE_INSTANCE),
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            2,
            64,
            64,
            0,
            Some(&attributes),
        );
        if handle.is_invalid() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(std::fs::File::from_raw_handle(handle.0 as _))
    }
}

enum Wire {
    Frame(u8),
    Exchange {
        byte: u8,
        reply: mpsc::SyncSender<Result<(), String>>,
    },
}

/// Reads one byte from a blocking pipe handle, polling with a deadline so a silent peer
/// cannot park the link thread forever. `None` on timeout or end-of-stream.
fn read_byte_deadline(pipe: &std::fs::File, deadline: Instant) -> Option<u8> {
    let handle = HANDLE(pipe.as_raw_handle() as _);
    let mut buffer = [0u8; 1];
    loop {
        let mut available = 0u32;
        let ok = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) };
        if ok.is_err() {
            return None;
        }
        if available > 0 {
            let mut file = pipe;
            return match file.read(&mut buffer) {
                Ok(1) => Some(buffer[0]),
                _ => None,
            };
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn write_byte(pipe: &std::fs::File, byte: u8) -> Result<(), String> {
    let mut file = pipe;
    file.write_all(&[byte])
        .map_err(|_| "relay_write_failed".to_string())
}

/// Waits for the service to attach, authenticates the token hello, then serves the framed
/// session commands. Any link failure drops the instance and waits for a re-attach.
fn accept_and_serve(token: [u8; TOKEN_LEN], security: PipeSecurity) {
    loop {
        let pipe = match create_relay_instance(&security) {
            Ok(pipe) => pipe,
            Err(error) => {
                // A squatter may hold the name (ERROR_ACCESS_DENIED with FIRST_PIPE_INSTANCE).
                crate::gatt_note(format!("relay_accept result=err reason={error}"));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let connected = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle() as _), None) };
        let error = std::io::Error::last_os_error();
        let already = error.raw_os_error() == Some(535); // ERROR_PIPE_CONNECTED
        if connected.is_err() && !already {
            crate::gatt_note(format!("relay_accept result=err reason={error}"));
            thread::sleep(Duration::from_millis(200));
            continue;
        }
        let mut peer_pid = 0u32;
        unsafe {
            let _ = GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle() as _), &mut peer_pid);
        }
        // Authenticate the hello frame: 'H' + 32-byte session token.
        let deadline = Instant::now() + HOP_TIMEOUT;
        let hello_ok = (|| {
            if read_byte_deadline(&pipe, deadline)? != TOKEN_HELLO {
                return None;
            }
            for expected in token {
                if read_byte_deadline(&pipe, deadline)? != expected {
                    return None;
                }
            }
            Some(())
        })()
        .is_some();
        if !hello_ok {
            crate::gatt_note(format!(
                "relay_accept result=err reason=token_rejected peer={peer_pid}"
            ));
            unsafe {
                let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
            }
            continue;
        }
        crate::gatt_note(format!("relay_accept result=ok peer={peer_pid}"));
        LINK_ACTIVE.store(true, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel::<Wire>();
        if let Ok(mut slot) = LINK_SENDER.lock() {
            *slot = Some(sender);
        }
        'serve: loop {
            let wire = match receiver.recv_timeout(LINK_PROBE) {
                Ok(wire) => wire,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // Idle window: only a broken client may end the session here. Peek
                    // succeeds on a healthy idle link and fails once the client end is
                    // closed, so a dead peer is detected within LINK_PROBE.
                    let handle = HANDLE(pipe.as_raw_handle() as _);
                    let mut available = 0u32;
                    if unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) }
                        .is_err()
                    {
                        crate::gatt_note("relay_link result=idle-dead".to_string());
                        break 'serve;
                    }
                    continue 'serve;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break 'serve,
            };
            match wire {
                Wire::Frame(frame) => {
                    if write_byte(&pipe, frame).is_err() {
                        break 'serve;
                    }
                }
                Wire::Exchange { byte, reply } => {
                    let deadline = Instant::now() + HOP_TIMEOUT;
                    let outcome = if write_byte(&pipe, byte).is_err() {
                        Err("relay_write_failed".to_string())
                    } else {
                        match read_byte_deadline(&pipe, deadline) {
                            Some(echo) if echo == byte => Ok(()),
                            Some(_) => Err("relay_echo_mismatch".to_string()),
                            None => Err("relay_echo_timeout".to_string()),
                        }
                    };
                    let failed = outcome.is_err();
                    let _ = reply.send(outcome);
                    if failed {
                        break 'serve;
                    }
                }
            }
        }
        LINK_ACTIVE.store(false, Ordering::SeqCst);
        if let Ok(mut slot) = LINK_SENDER.lock() {
            *slot = None;
        }
        unsafe {
            let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
        }
        crate::gatt_note("relay_link result=lost".to_string());
        thread::sleep(Duration::from_millis(200));
    }
}

static LINK_ACTIVE: AtomicBool = AtomicBool::new(false);
static LINK_SENDER: Mutex<Option<mpsc::Sender<Wire>>> = Mutex::new(None);
static SHARED_HOST: OnceLock<Option<Arc<PhoneRelayHost>>> = OnceLock::new();

#[derive(Debug)]
pub struct PhoneRelayHost;

impl PhoneRelayHost {
    /// Starts the in-app relay host once per process. `None` when the token is missing
    /// (service not installed) or on non-x64 builds, mirroring the old broker gating.
    pub fn shared() -> Option<Arc<Self>> {
        SHARED_HOST
            .get_or_init(|| {
                if !cfg!(target_arch = "x86_64") {
                    return None;
                }
                let token = read_token()?;
                let security = match PipeSecurity::build() {
                    Some(security) => security,
                    None => {
                        crate::gatt_note(
                            "relay_host result=disabled reason=pipe_security".to_string(),
                        );
                        return None;
                    }
                };
                let host = Arc::new(Self);
                let pid = std::process::id();
                thread::Builder::new()
                    .name("phone-relay-host".into())
                    .spawn(move || accept_and_serve(token, security))
                    .ok()?;
                crate::gatt_note(format!("relay_host result=started pid={pid}"));
                Some(host)
            })
            .clone()
    }

    /// Whether the elevated service is currently attached and authenticated.
    pub fn ready(&self) -> bool {
        LINK_ACTIVE.load(Ordering::SeqCst)
    }

    fn connected(&self) -> bool {
        LINK_ACTIVE.load(Ordering::SeqCst)
    }

    fn sender(&self) -> Result<mpsc::Sender<Wire>, String> {
        let slot = LINK_SENDER.lock().map_err(|_| "relay_state_poisoned")?;
        slot.as_ref()
            .map(Clone::clone)
            .ok_or_else(|| "relay_unavailable".to_string())
    }

    fn exchange(&self, byte: u8) -> Result<(), String> {
        let sender = self.sender()?;
        let (reply, wait) = mpsc::sync_channel(1);
        sender
            .send(Wire::Exchange { byte, reply })
            .map_err(|_| "relay_unavailable".to_string())?;
        match wait.recv_timeout(HOP_TIMEOUT + Duration::from_secs(1)) {
            Ok(outcome) => outcome,
            Err(_) => Err("relay_echo_timeout".to_string()),
        }
    }

    fn frame(&self, frame: u8) -> Result<(), String> {
        self.sender()?
            .send(Wire::Frame(frame))
            .map_err(|_| "relay_unavailable".to_string())
    }
}

static HOLD_TAKEN: AtomicBool = AtomicBool::new(false);

/// HID usage → 线路选择器。白名单与 `rc003_bridge::VOICE_SYNTHABLE_USAGES`
/// 相同（0x00E2 左 Alt / 0x00E6 右 Alt）；其他键一律不派发。
pub(crate) fn alt_key_selector(usage: u16) -> Option<u8> {
    match usage {
        0x00E2 => Some(KEY_LEFT_ALT),
        0x00E6 => Some(KEY_RIGHT_ALT),
        _ => None,
    }
}

impl VirtualHidTrigger for PhoneRelayHost {
    fn available(&self) -> bool {
        self.connected()
    }

    fn press(&self) -> Result<Box<dyn VirtualHidHold>, String> {
        self.press_selector(None)
    }

    fn press_alt(&self, usage: u16) -> Result<Box<dyn VirtualHidHold>, String> {
        let selector =
            alt_key_selector(usage).ok_or_else(|| "relay_key_not_whitelisted".to_string())?;
        // 右 Alt 走既有序列（不带 X），未升级的服务端继续可用；左 Alt 才需要
        // 选择帧，服务端不认时短超时回落，绝不静默换成右 Alt。
        self.press_selector((selector != KEY_RIGHT_ALT).then_some(selector))
    }
}

impl PhoneRelayHost {
    fn press_selector(&self, selector: Option<u8>) -> Result<Box<dyn VirtualHidHold>, String> {
        if !self.connected() {
            return Err("relay_unavailable".into());
        }
        if HOLD_TAKEN.swap(true, Ordering::SeqCst) {
            return Err("relay_busy".into());
        }
        let host = match PhoneRelayHost::shared() {
            Some(host) if host.sender().is_ok() => host,
            _ => {
                HOLD_TAKEN.store(false, Ordering::SeqCst);
                return Err("relay_unavailable".into());
            }
        };
        let (ready, pressed) = mpsc::sync_channel(1);
        let (stop, stopped) = mpsc::channel();
        let worker = match thread::Builder::new()
            .name("phone-relay-hold".into())
            .spawn(move || {
                let outcome = (|| -> Result<(), String> {
                    host.frame(FRAME_START)?;
                    if let Some(selector) = selector {
                        host.exchange_quick(FRAME_KEY)?;
                        host.exchange_quick(selector)?;
                    }
                    host.exchange(b'D')?;
                    if ready.send(()).is_err() {
                        return Ok(());
                    }
                    loop {
                        match stopped.recv_timeout(KEEPALIVE) {
                            Err(mpsc::RecvTimeoutError::Timeout) => host.exchange(b'K')?,
                            _ => break,
                        }
                    }
                    host.exchange(b'U')?;
                    host.frame(FRAME_END)
                        .map_err(|_| "relay_end_lost".to_string())
                })();
                HOLD_TAKEN.store(false, Ordering::SeqCst);
                if outcome.is_err() {
                    let _ = host.frame(FRAME_ABORT);
                }
                outcome
            }) {
            Ok(worker) => worker,
            Err(_) => {
                HOLD_TAKEN.store(false, Ordering::SeqCst);
                return Err("relay_worker_unavailable".into());
            }
        };
        match pressed.recv_timeout(HOP_TIMEOUT + Duration::from_secs(1)) {
            Ok(()) => Ok(Box::new(RelayHold { stop, worker })),
            Err(_) => {
                let _ = stop.send(());
                let failure = worker
                    .join()
                    .ok()
                    .and_then(Result::err)
                    .unwrap_or_else(|| "relay_worker_stopped".to_string());
                Err(failure)
            }
        }
    }

    fn exchange_quick(&self, byte: u8) -> Result<(), String> {
        let sender = self.sender()?;
        let (reply, wait) = mpsc::sync_channel(1);
        sender
            .send(Wire::Exchange { byte, reply })
            .map_err(|_| "relay_unavailable".to_string())?;
        match wait.recv_timeout(KEY_HOP_TIMEOUT) {
            Ok(outcome) => outcome,
            Err(_) => Err("relay_echo_timeout".to_string()),
        }
    }
}

#[derive(Debug)]
struct RelayHold {
    stop: mpsc::Sender<()>,
    worker: thread::JoinHandle<Result<(), String>>,
}

impl VirtualHidHold for RelayHold {
    fn release(self: Box<Self>) -> Result<(), String> {
        let _ = self.stop.send(());
        self.worker
            .join()
            .map_err(|_| "relay_worker_stopped".to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_accepts_hex_and_raw_forms() {
        let hex = "ab".repeat(TOKEN_LEN);
        assert_eq!(parse_token(hex.as_bytes()), Some([0xab; TOKEN_LEN]));
        let raw = vec![7u8; TOKEN_LEN];
        assert_eq!(parse_token(&raw), Some([7u8; TOKEN_LEN]));
        assert_eq!(parse_token(b"deadbeef"), None);
        assert_eq!(parse_token(b""), None);
        assert_eq!(parse_token("zz".repeat(TOKEN_LEN).as_bytes()), None);
    }

    #[test]
    fn alt_selector_whitelists_left_and_right_alt_only() {
        assert_eq!(alt_key_selector(0x00E2), Some(KEY_LEFT_ALT));
        assert_eq!(alt_key_selector(0x00E6), Some(KEY_RIGHT_ALT));
        assert_eq!(alt_key_selector(0x003E), None);
        assert_eq!(alt_key_selector(0x0004), None);
    }
}
