//! 动作注入的 SYSTEM 服务通道（2026-12-13，D2 × UIPI）。
//!
//! 背景：D2 改绑后映射动作由 App 注入复现；App 为 medium 完整性，管理员窗口
//! 前台时 UIPI 静默丢弃 SendInput（见 docs/investigations/2026-12-13-d2-uipi-action-injection-service.md）。
//! 本模块让 App 在“回声缺失 + 目标高完整性/未知”时，把和弦交给 SYSTEM 服务
//! （PhoneHidBroker）经 HIDMaestro 虚拟 HID 键盘提交——与物理键盘等价，不受 UIPI。
//!
//! 传输沿用手机语音中继的信任模型：App 创建 `SayAll.ActionInject.v1.<pid>`
//! 管道（DACL 仅本用户 + SYSTEM + Administrators），服务按 relay.allow
//! （路径 + SHA-256）校验属主后反连，出示 `H` + 32 字节 relay.token hello。
//! 之后每条请求：
//!
//! ```text
//! T mods:1 hold_ms:1 count:1 usages[count]:1   （App → 服务）
//! K | E                                        （服务 → App 的单字节应答）
//! ```
//!
//! usages 为 HID Keyboard/Keypad 页 usage；`sayall-phone-voice` profile 的
//! 描述符只覆盖 0x00–0x65，媒体/音量键（Consumer 页）不在可注入范围——这类
//! 和弦返回 `usage_unsupported`，调用方维持现状（SendInput）。

use crate::relay_common::{create_pipe_instance, read_token, PipeSecurity, TOKEN_HELLO, TOKEN_LEN};
use crate::send_input::{KeyChord, KeyCode};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, DisconnectNamedPipe, GetNamedPipeClientProcessId, PeekNamedPipe,
};

pub const PIPE_PREFIX: &str = r"\\.\pipe\SayAll.ActionInject.v1.";
const PROTOCOL_TAP: u8 = b'T';
const ACK_OK: u8 = b'K';
const ACK_ERR: u8 = b'E';
pub const MAX_USAGES: usize = 6;
pub const MAX_HOLD_MS: u8 = 200;
pub const DEFAULT_HOLD_MS: u8 = 40;
/// 单次请求（写请求 + 读应答）的有界等待；超时即判定链路失效并回收。
const HOP_TIMEOUT: Duration = Duration::from_millis(1500);
const LINK_PROBE: Duration = Duration::from_secs(5);

/// 服务端可提交的一次“按下→保持→释放”。`hold_ms` 在应用侧夹紧，
/// 服务端另有独立上限（双端各自防御）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TapRequest {
    pub modifiers: u8,
    pub hold_ms: u8,
    pub usages: [u8; MAX_USAGES],
    pub count: u8,
}

impl TapRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.count as usize);
        out.push(PROTOCOL_TAP);
        out.push(self.modifiers);
        out.push(self.hold_ms.min(MAX_HOLD_MS));
        out.push(self.count.min(MAX_USAGES as u8));
        out.extend_from_slice(&self.usages[..self.count.min(MAX_USAGES as u8) as usize]);
        out
    }
}

/// KeyCode → HID Keyboard/Keypad usage。`None` = 本 profile 描述符不覆盖
/// （媒体键/音量键在 Consumer 页），调用方保持 SendInput 路径。
pub fn key_usage(key: KeyCode) -> Option<u8> {
    Some(match key {
        KeyCode::A => 0x04,
        KeyCode::B => 0x05,
        KeyCode::C => 0x06,
        KeyCode::D => 0x07,
        KeyCode::E => 0x08,
        KeyCode::F => 0x09,
        KeyCode::G => 0x0A,
        KeyCode::H => 0x0B,
        KeyCode::I => 0x0C,
        KeyCode::J => 0x0D,
        KeyCode::K => 0x0E,
        KeyCode::L => 0x0F,
        KeyCode::M => 0x10,
        KeyCode::N => 0x11,
        KeyCode::O => 0x12,
        KeyCode::P => 0x13,
        KeyCode::Q => 0x14,
        KeyCode::R => 0x15,
        KeyCode::S => 0x16,
        KeyCode::T => 0x17,
        KeyCode::U => 0x18,
        KeyCode::V => 0x19,
        KeyCode::W => 0x1A,
        KeyCode::X => 0x1B,
        KeyCode::Y => 0x1C,
        KeyCode::Z => 0x1D,
        KeyCode::Digit1 => 0x1E,
        KeyCode::Digit2 => 0x1F,
        KeyCode::Digit3 => 0x20,
        KeyCode::Digit4 => 0x21,
        KeyCode::Digit5 => 0x22,
        KeyCode::Digit6 => 0x23,
        KeyCode::Digit7 => 0x24,
        KeyCode::Digit8 => 0x25,
        KeyCode::Digit9 => 0x26,
        KeyCode::Digit0 => 0x27,
        KeyCode::Enter => 0x28,
        KeyCode::Escape => 0x29,
        KeyCode::Backspace => 0x2A,
        KeyCode::Tab => 0x2B,
        KeyCode::Space => 0x2C,
        KeyCode::OemMinus => 0x2D,
        KeyCode::OemPlus => 0x2E,
        KeyCode::Oem4 => 0x2F,
        KeyCode::Oem6 => 0x30,
        KeyCode::Oem5 => 0x31,
        KeyCode::Oem1 => 0x33,
        KeyCode::Oem7 => 0x34,
        KeyCode::Oem3 => 0x35,
        KeyCode::OemComma => 0x36,
        KeyCode::OemPeriod => 0x37,
        KeyCode::Oem2 => 0x38,
        KeyCode::F1 => 0x3A,
        KeyCode::F2 => 0x3B,
        KeyCode::F3 => 0x3C,
        KeyCode::F4 => 0x3D,
        KeyCode::F5 => 0x3E,
        KeyCode::F6 => 0x3F,
        KeyCode::F7 => 0x40,
        KeyCode::F8 => 0x41,
        KeyCode::F9 => 0x42,
        KeyCode::F10 => 0x43,
        KeyCode::F11 => 0x44,
        KeyCode::F12 => 0x45,
        KeyCode::Insert => 0x49,
        KeyCode::Home => 0x4A,
        KeyCode::PageUp => 0x4B,
        KeyCode::Delete => 0x4C,
        KeyCode::End => 0x4D,
        KeyCode::PageDown => 0x4E,
        KeyCode::Right => 0x4F,
        KeyCode::Left => 0x50,
        KeyCode::Down => 0x51,
        KeyCode::Up => 0x52,
        KeyCode::NumLock => 0x53,
        KeyCode::NumpadDivide => 0x54,
        KeyCode::NumpadMultiply => 0x55,
        KeyCode::NumpadSubtract => 0x56,
        KeyCode::NumpadAdd => 0x57,
        KeyCode::Numpad1 => 0x59,
        KeyCode::Numpad2 => 0x5A,
        KeyCode::Numpad3 => 0x5B,
        KeyCode::Numpad4 => 0x5C,
        KeyCode::Numpad5 => 0x5D,
        KeyCode::Numpad6 => 0x5E,
        KeyCode::Numpad7 => 0x5F,
        KeyCode::Numpad8 => 0x60,
        KeyCode::Numpad9 => 0x61,
        KeyCode::Numpad0 => 0x62,
        KeyCode::NumpadDecimal => 0x63,
        KeyCode::Oem102 => 0x64,
        KeyCode::Apps => 0x65,
        // 修饰键由 chord_to_tap 归入 modifiers，不会走到这里；媒体/音量键
        // （Consumer 页）超出本 profile 描述符范围。
        KeyCode::Control
        | KeyCode::LeftControl
        | KeyCode::RightControl
        | KeyCode::Shift
        | KeyCode::LeftShift
        | KeyCode::RightShift
        | KeyCode::Alt
        | KeyCode::LeftAlt
        | KeyCode::RightAlt
        | KeyCode::LeftWindows
        | KeyCode::RightWindows
        | KeyCode::VolumeMute
        | KeyCode::VolumeDown
        | KeyCode::VolumeUp
        | KeyCode::MediaPrev
        | KeyCode::MediaNext
        | KeyCode::MediaPlayPause => return None,
    })
}

/// KeyCode 中修饰键的 HID modifier 位（HMKeyModifiers 同构：E0–E7 顺序）。
fn modifier_bit(key: KeyCode) -> Option<u8> {
    Some(match key {
        KeyCode::Control | KeyCode::LeftControl => 0x01,
        KeyCode::Shift | KeyCode::LeftShift => 0x02,
        KeyCode::Alt | KeyCode::LeftAlt => 0x04,
        KeyCode::LeftWindows => 0x08,
        KeyCode::RightControl => 0x10,
        KeyCode::RightShift => 0x20,
        KeyCode::RightAlt => 0x40,
        KeyCode::RightWindows => 0x80,
        _ => return None,
    })
}

/// 和弦 → 服务提交请求。任一非修饰键不在 profile 覆盖范围返回 `None`
/// （调用方维持 SendInput）；修饰键归入 modifiers，其余按序进 usages。
pub fn chord_to_tap(chord: &KeyChord) -> Option<TapRequest> {
    let mut modifiers = 0u8;
    let mut usages = [0u8; MAX_USAGES];
    let mut count = 0usize;
    for key in &chord.keys {
        if let Some(bit) = modifier_bit(*key) {
            modifiers |= bit;
            continue;
        }
        let usage = key_usage(*key)?;
        if count == MAX_USAGES {
            return None;
        }
        usages[count] = usage;
        count += 1;
    }
    if modifiers == 0 && count == 0 {
        return None;
    }
    Some(TapRequest {
        modifiers,
        hold_ms: DEFAULT_HOLD_MS,
        usages,
        count: count as u8,
    })
}

/// 升级判定（纯函数）：SendInput 无回声时是否值得交给服务。
/// - 目标完整性 `high`/`system`：明确更高完整性，SendInput 必然被 UIPI 丢弃；
/// - `unknown` 且键门控线程存活：Qoder 等读不到令牌的提权目标；门控存活
///   说明回声计数在工作，`echo=0` 不是"钩子未运行"造成的读数假象。
///
/// 2026-12-13 真机修正：此前用 `hook_calls_total>0` 当代理，重启后钩子尚未
/// 累计任何按键时恒为 0，Qoder 首轮按键全部错过升级（真机日志 fg_integrity=
/// unknown / hook_calls_total=0 / result=queued）。改用门控线程存活性判断。
pub fn should_escalate(integrity: &str, gate_alive: bool) -> bool {
    match integrity {
        "high" | "system" => true,
        "unknown" => gate_alive,
        _ => false,
    }
}

enum Wire {
    Tap {
        request: TapRequest,
        reply: mpsc::SyncSender<Result<(), &'static str>>,
    },
}

static LINK_ACTIVE: AtomicBool = AtomicBool::new(false);
static LINK_SENDER: Mutex<Option<mpsc::Sender<Wire>>> = Mutex::new(None);
static SHARED_HOST: OnceLock<Option<Arc<ServiceInjectHost>>> = OnceLock::new();

#[derive(Debug)]
pub struct ServiceInjectHost;

impl ServiceInjectHost {
    /// 进程级单例；缺少 token（服务未安装）或非 x64 时返回 `None`。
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
                        crate::ble::gatt_note(
                            "service_inject result=disabled reason=pipe_security".to_owned(),
                        );
                        return None;
                    }
                };
                let host = Arc::new(Self);
                thread::Builder::new()
                    .name("service-inject-host".into())
                    .spawn(move || accept_and_serve(token, security))
                    .ok()?;
                crate::ble::gatt_note(format!(
                    "service_inject result=host_started pid={}",
                    std::process::id()
                ));
                Some(host)
            })
            .clone()
    }

    pub fn ready(&self) -> bool {
        LINK_ACTIVE.load(Ordering::SeqCst)
    }
}

/// 服务通道是否已附着（快速探针，供诊断与判定日志使用）。
pub fn available() -> bool {
    LINK_ACTIVE.load(Ordering::SeqCst)
}

/// 把一条和弦交给服务提交；失败时返回稳定原因串，调用方回退现状。
pub fn tap_chord(chord: &KeyChord) -> Result<(), &'static str> {
    let request = chord_to_tap(chord).ok_or("usage_unsupported")?;
    tap(request)
}

fn tap(request: TapRequest) -> Result<(), &'static str> {
    let sender = {
        let slot = LINK_SENDER.lock().map_err(|_| "relay_state_poisoned")?;
        slot.as_ref().cloned().ok_or("relay_unavailable")?
    };
    let (reply, wait) = mpsc::sync_channel(1);
    sender
        .send(Wire::Tap { request, reply })
        .map_err(|_| "relay_unavailable")?;
    match wait.recv_timeout(HOP_TIMEOUT + Duration::from_millis(500)) {
        Ok(outcome) => outcome,
        Err(_) => Err("relay_ack_timeout"),
    }
}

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

/// 等待服务反连并校验 token hello，随后把引擎线程的请求搬运到管道。
fn accept_and_serve(token: [u8; TOKEN_LEN], security: PipeSecurity) {
    loop {
        let name = format!("{}{}", PIPE_PREFIX, std::process::id());
        let pipe = match create_pipe_instance(&name, &security) {
            Ok(pipe) => pipe,
            Err(error) => {
                crate::ble::gatt_note(format!("service_inject accept=err reason={error}"));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let connected = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle() as _), None) };
        let error = std::io::Error::last_os_error();
        let already = error.raw_os_error() == Some(535); // ERROR_PIPE_CONNECTED
        if connected.is_err() && !already {
            crate::ble::gatt_note(format!("service_inject accept=err reason={error}"));
            thread::sleep(Duration::from_millis(200));
            continue;
        }
        let mut peer_pid = 0u32;
        unsafe {
            let _ = GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle() as _), &mut peer_pid);
        }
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
            crate::ble::gatt_note(format!(
                "service_inject accept=err reason=token_rejected peer={peer_pid}"
            ));
            unsafe {
                let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
            }
            continue;
        }
        crate::ble::gatt_note(format!("service_inject result=attached peer={peer_pid}"));
        LINK_ACTIVE.store(true, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel::<Wire>();
        if let Ok(mut slot) = LINK_SENDER.lock() {
            *slot = Some(sender);
        }
        'serve: loop {
            let wire = match receiver.recv_timeout(LINK_PROBE) {
                Ok(wire) => wire,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let handle = HANDLE(pipe.as_raw_handle() as _);
                    let mut available = 0u32;
                    if unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) }
                        .is_err()
                    {
                        crate::ble::gatt_note("service_inject link=idle-dead".to_owned());
                        break 'serve;
                    }
                    continue 'serve;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break 'serve,
            };
            let Wire::Tap { request, reply } = wire;
            let deadline = Instant::now() + HOP_TIMEOUT;
            let outcome = (|| -> Result<(), &'static str> {
                let mut file = &pipe;
                file.write_all(&request.encode())
                    .map_err(|_| "relay_write_failed")?;
                match read_byte_deadline(&pipe, deadline) {
                    Some(ACK_OK) => Ok(()),
                    Some(ACK_ERR) => Err("service_rejected"),
                    Some(_) => Err("relay_ack_mismatch"),
                    None => Err("relay_ack_timeout"),
                }
            })();
            let failed = outcome.is_err();
            let _ = reply.send(outcome);
            if failed {
                break 'serve;
            }
        }
        LINK_ACTIVE.store(false, Ordering::SeqCst);
        if let Ok(mut slot) = LINK_SENDER.lock() {
            *slot = None;
        }
        unsafe {
            let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
        }
        crate::ble::gatt_note("service_inject result=detached".to_owned());
        thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(keys: &[KeyCode]) -> KeyChord {
        KeyChord {
            keys: keys.to_vec(),
        }
    }

    #[test]
    fn chord_to_tap_splits_modifiers_and_usages() {
        let tap = chord_to_tap(&chord(&[
            KeyCode::LeftControl,
            KeyCode::LeftShift,
            KeyCode::T,
        ]))
        .expect("supported");
        assert_eq!(tap.modifiers, 0x01 | 0x02);
        assert_eq!(tap.count, 1);
        assert_eq!(tap.usages[0], 0x17);
        assert_eq!(tap.hold_ms, DEFAULT_HOLD_MS);
    }

    #[test]
    fn chord_to_tap_maps_keyboard_page_boundaries() {
        for (key, usage) in [
            (KeyCode::A, 0x04),
            (KeyCode::Z, 0x1D),
            (KeyCode::Digit1, 0x1E),
            (KeyCode::Digit0, 0x27),
            (KeyCode::Escape, 0x29),
            (KeyCode::F12, 0x45),
            (KeyCode::Up, 0x52),
            (KeyCode::Numpad0, 0x62),
            (KeyCode::Oem102, 0x64),
            (KeyCode::Apps, 0x65),
        ] {
            assert_eq!(key_usage(key), Some(usage), "{key:?}");
        }
    }

    #[test]
    fn chord_to_tap_rejects_media_and_volume_keys() {
        for key in [
            KeyCode::MediaPlayPause,
            KeyCode::MediaNext,
            KeyCode::MediaPrev,
            KeyCode::VolumeUp,
            KeyCode::VolumeDown,
            KeyCode::VolumeMute,
        ] {
            assert_eq!(key_usage(key), None, "{key:?}");
            assert!(chord_to_tap(&chord(&[key])).is_none(), "{key:?}");
        }
    }

    #[test]
    fn chord_to_tap_keeps_modifier_only_and_rejects_empty() {
        let tap = chord_to_tap(&chord(&[KeyCode::RightAlt])).expect("modifier-only tap");
        assert_eq!(tap.modifiers, 0x40);
        assert_eq!(tap.count, 0);
        assert!(chord_to_tap(&chord(&[])).is_none());
    }

    #[test]
    fn chord_to_tap_caps_at_six_usages() {
        let keys = [
            KeyCode::A,
            KeyCode::B,
            KeyCode::C,
            KeyCode::D,
            KeyCode::E,
            KeyCode::F,
            KeyCode::G,
        ];
        assert!(chord_to_tap(&chord(&keys)).is_none());
        assert!(chord_to_tap(&chord(&keys[..MAX_USAGES])).is_some());
    }

    #[test]
    fn tap_request_encoding_is_stable() {
        let request = TapRequest {
            modifiers: 0x03,
            hold_ms: 40,
            usages: [0x17, 0x06, 0, 0, 0, 0],
            count: 2,
        };
        assert_eq!(
            request.encode(),
            vec![PROTOCOL_TAP, 0x03, 40, 2, 0x17, 0x06]
        );
    }

    #[test]
    fn escalate_rules_cover_high_unknown_and_medium() {
        assert!(should_escalate("high", false));
        assert!(should_escalate("system", false));
        // Qoder 现场：完整性读不到 + 门控线程存活 → 走服务。
        assert!(should_escalate("unknown", true));
        // 门控未运行：回声计数不可信，维持现状避免双发。
        assert!(!should_escalate("unknown", false));
        // 同级/更低完整性：SendInput 正常路径。
        assert!(!should_escalate("medium", true));
        assert!(!should_escalate("low", true));
    }
}
