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
//! T mods:1 hold_ms:1 count:1 usages[count]:1   （点按，App → 服务）
//! D mods:1 count:1 usages[count]:1             （按住，直到 U：语音快捷键等长按）
//! M mods:1 hold_ms:1 count:1 usages[count]:1   （按住期间叠加点按：应用切换器）
//! K | U                                        （按住保活 / 释放）
//! K | B | E                                    （服务 → App：成功 / busy / 失败断开）
//! ```
//!
//! usages 为 HID usage：`< 0xE0` 走 Keyboard/Keypad 页（`sayall-phone-voice`
//! 的键盘集合，0x00–0x73）；`≥ 0xE0` 为 Consumer 页（音量/静音键
//! 0xE9/0xEA/0xE2，描述符的 Consumer Control 集合，服务经 HIDMaestro
//! `SubmitConsumer` 提交，与物理媒体键等价）。未覆盖的媒体播放控制键返回
//! `usage_unsupported`，调用方维持现状（SendInput）。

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
const PROTOCOL_DOWN: u8 = b'D';
const PROTOCOL_KEEPALIVE: u8 = b'K';
const PROTOCOL_UP: u8 = b'U';
const PROTOCOL_MERGED: u8 = b'M';
const ACK_OK: u8 = b'K';
const ACK_BUSY: u8 = b'B';
const ACK_ERR: u8 = b'E';
pub const MAX_USAGES: usize = 6;
/// usage 值 ≥ 该阈值为 Consumer 页（服务端按同一阈值分流到 HIDMaestro
/// `SubmitConsumer`；目前映射 0xE2 静音 / 0xE9 音量+ / 0xEA 音量−）。
pub const CONSUMER_USAGE_MIN: u8 = 0xE0;
pub const MIN_HOLD_MS: u8 = 10;
pub const MAX_HOLD_MS: u8 = 200;
pub const DEFAULT_HOLD_MS: u8 = 40;
/// 单次请求（写请求 + 读应答）的有界等待；超时即判定链路失效并回收。
const HOP_TIMEOUT: Duration = Duration::from_millis(1500);
const LINK_PROBE: Duration = Duration::from_secs(5);
/// 按住期间保活间隔（服务端空闲 10s 无帧即自动释放，必须小于它）。
const HOLD_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);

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
        self.encode_as(PROTOCOL_TAP)
    }

    /// 按住期间叠加的点按帧（`M`）：载荷与 `T` 相同，由服务与基和弦合成。
    pub fn encode_merged(&self) -> Vec<u8> {
        self.encode_as(PROTOCOL_MERGED)
    }

    fn encode_as(&self, marker: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.count as usize);
        out.push(marker);
        out.push(self.modifiers);
        out.push(self.hold_ms.min(MAX_HOLD_MS));
        out.push(self.count.min(MAX_USAGES as u8));
        out.extend_from_slice(&self.usages[..self.count.min(MAX_USAGES as u8) as usize]);
        out
    }

    /// 按住帧（`D`）：不带 hold_ms，按下后由 `U` 或断链/超时释放。
    pub fn encode_down(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(3 + self.count as usize);
        out.push(PROTOCOL_DOWN);
        out.push(self.modifiers);
        out.push(self.count.min(MAX_USAGES as u8));
        out.extend_from_slice(&self.usages[..self.count.min(MAX_USAGES as u8) as usize]);
        out
    }
}

/// KeyCode → HID usage。`v < CONSUMER_USAGE_MIN` 为 Keyboard/Keypad 页 usage；
/// `v >= CONSUMER_USAGE_MIN` 为 Consumer 页 usage（音量 0xE9/0xEA、静音 0xE2）。
/// `None` = profile 未覆盖（媒体播放控制键），调用方保持 SendInput 路径。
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
        // 修饰键由 chord_to_tap 归入 modifiers，不会走到这里；音量/静音键走
        // Consumer 页（见上），其余媒体播放控制键超出本 profile 覆盖范围。
        KeyCode::VolumeMute => 0xE2,
        KeyCode::VolumeUp => 0xE9,
        KeyCode::VolumeDown => 0xEA,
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
    chord_to_request(chord, DEFAULT_HOLD_MS)
}

fn chord_to_request(chord: &KeyChord, hold_ms: u8) -> Option<TapRequest> {
    let mut modifiers = 0u8;
    let mut usages = [0u8; MAX_USAGES];
    let mut count = 0usize;
    for key in &chord.keys {
        if let Some(bit) = modifier_bit(*key) {
            modifiers |= bit;
            continue;
        }
        let usage = key_usage(*key)?;
        // Consumer 页（音量键）只支持单键无修饰：与系统音量键语义一致，避免把
        // 组合快捷键误提交成系统音量/静音动作。
        if usage >= CONSUMER_USAGE_MIN && (modifiers != 0 || count > 0 || chord.keys.len() != 1) {
            return None;
        }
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
        hold_ms,
        usages,
        count: count as u8,
    })
}

/// 本和弦是否可由服务虚拟键盘提交（决定是否值得尝试兜底）。
pub fn chord_supported(chord: &KeyChord) -> bool {
    chord_to_tap(chord).is_some()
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
    MergedTap {
        request: TapRequest,
        reply: mpsc::SyncSender<Result<(), &'static str>>,
    },
    HoldStart {
        request: TapRequest,
        reply: mpsc::SyncSender<Result<(), &'static str>>,
    },
    HoldKeepalive {
        reply: mpsc::SyncSender<Result<(), &'static str>>,
    },
    HoldRelease {
        reply: mpsc::SyncSender<Result<(), &'static str>>,
    },
}

static LINK_ACTIVE: AtomicBool = AtomicBool::new(false);
static LINK_SENDER: Mutex<Option<mpsc::Sender<Wire>>> = Mutex::new(None);
/// 服务端同一时刻只允许一个按住会话（虚拟键盘状态是全局的）。
static HOLD_TAKEN: AtomicBool = AtomicBool::new(false);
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

/// 与 [`tap_chord`] 相同，但可指定按住时长（Typeless 点按需要 120ms）。
pub fn tap_chord_with_hold(chord: &KeyChord, hold_ms: u16) -> Result<(), &'static str> {
    let hold = hold_ms.clamp(MIN_HOLD_MS as u16, MAX_HOLD_MS as u16) as u8;
    let request = chord_to_request(chord, hold).ok_or("usage_unsupported")?;
    tap(request)
}

/// 管理员窗口前台时的点按路由（Typeless 等无回声校验的短按）：
/// `None` = 走常规 SendInput；`Some(Ok)` = 服务虚拟键盘已提交；
/// `Some(Err(reason))` = 尝试失败，调用方回退 SendInput。
pub fn elevated_tap_chord(chord: &KeyChord, hold_ms: u16) -> Option<Result<(), &'static str>> {
    if !chord_supported(chord) {
        return None;
    }
    let target = crate::input_target::probe_captured(crate::input_target::capture_target());
    let gate_alive = crate::key_gate::is_gate_thread_alive();
    if !should_escalate(target.integrity, gate_alive) {
        return None;
    }
    Some(tap_chord_with_hold(chord, hold_ms))
}

/// 在服务虚拟键盘按住期间叠加一次点按（`M` 帧，如应用切换器的 Tab/Shift+Tab）。
/// 仅当 [`hold_chord`] 持有会话时有效；服务会把点按与基和弦合成后恢复按住。
pub fn tap_merged_chord(chord: &KeyChord) -> Result<(), &'static str> {
    let request = chord_to_tap(chord).ok_or("usage_unsupported")?;
    let sender = current_sender()?;
    hold_exchange(&sender, |reply| Wire::MergedTap { request, reply })
}

/// 服务虚拟键盘上的一条按住会话（管理员窗口前台的语音快捷键和弦等）。
///
/// 释放必须配对：显式 [`ServiceHold::release`] 等待服务确认；Drop 兜底发送
/// 停止信号让工作线程补发 `U`。服务端在断链、10s 无保活或锁屏/睡眠时也会
/// 自行释放，绝不让虚拟键盘停在按下态。
#[derive(Debug)]
pub struct ServiceHold {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<Result<(), &'static str>>>,
}

impl ServiceHold {
    pub fn release(mut self) -> Result<(), &'static str> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        match self.worker.take() {
            Some(worker) => worker.join().map_err(|_| "relay_worker_stopped")?,
            None => Ok(()),
        }
    }
}

impl Drop for ServiceHold {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        // 不在这里 join：Drop 可能落在 BLE/引擎线程；工作线程收到停止信号
        // （或发送端断开）后仍会补发 U 释放按住。
        self.worker.take();
    }
}

impl crate::phone_voice::VirtualHidHold for ServiceHold {
    fn release(self: Box<Self>) -> Result<(), String> {
        ServiceHold::release(*self).map_err(|reason| reason.to_string())
    }
}

/// 在服务虚拟键盘上按住一条和弦，直到返回的 [`ServiceHold`] 被 release/drop。
/// 服务不可用、忙、和弦超出 profile 时返回稳定原因串，调用方回退 SendInput。
pub fn hold_chord(chord: &KeyChord) -> Result<ServiceHold, &'static str> {
    let request = chord_to_tap(chord).ok_or("usage_unsupported")?;
    if !claim_hold() {
        return Err("relay_busy");
    }
    let sender = match current_sender() {
        Ok(sender) => sender,
        Err(reason) => {
            HOLD_TAKEN.store(false, Ordering::SeqCst);
            return Err(reason);
        }
    };
    let (ready, ready_wait) = mpsc::sync_channel(1);
    let (stop, stop_wait) = mpsc::channel();
    struct HoldClaimGuard;
    impl Drop for HoldClaimGuard {
        fn drop(&mut self) {
            HOLD_TAKEN.store(false, Ordering::SeqCst);
        }
    }
    let worker = match thread::Builder::new()
        .name("service-hold".into())
        .spawn(move || {
            let _claim = HoldClaimGuard;
            hold_worker(sender, request, ready, stop_wait)
        }) {
        Ok(worker) => worker,
        Err(_) => {
            HOLD_TAKEN.store(false, Ordering::SeqCst);
            return Err("relay_worker_unavailable");
        }
    };
    match ready_wait.recv_timeout(HOP_TIMEOUT + Duration::from_millis(500)) {
        Ok(Ok(())) => Ok(ServiceHold {
            stop: Some(stop),
            worker: Some(worker),
        }),
        Ok(Err(reason)) => {
            let _ = worker.join();
            Err(reason)
        }
        Err(_) => {
            let _ = stop.send(());
            let _ = worker.join();
            Err("relay_ack_timeout")
        }
    }
}

fn current_sender() -> Result<mpsc::Sender<Wire>, &'static str> {
    let slot = LINK_SENDER.lock().map_err(|_| "relay_state_poisoned")?;
    slot.as_ref().cloned().ok_or("relay_unavailable")
}

/// 取得按住会话的全局名额。上一次释放常由异步线程完成（release ack ~ms），
/// 快速连按时短暂等待它收尾，避免把紧接着的按住误判成 busy。
fn claim_hold() -> bool {
    let deadline = Instant::now() + Duration::from_millis(150);
    loop {
        if HOLD_TAKEN
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(3));
    }
}

fn hold_exchange(
    sender: &mpsc::Sender<Wire>,
    make: impl FnOnce(mpsc::SyncSender<Result<(), &'static str>>) -> Wire,
) -> Result<(), &'static str> {
    let (reply, wait) = mpsc::sync_channel(1);
    sender.send(make(reply)).map_err(|_| "relay_unavailable")?;
    match wait.recv_timeout(HOP_TIMEOUT + Duration::from_millis(500)) {
        Ok(outcome) => outcome,
        Err(_) => Err("relay_ack_timeout"),
    }
}

fn hold_worker(
    sender: mpsc::Sender<Wire>,
    request: TapRequest,
    ready: mpsc::SyncSender<Result<(), &'static str>>,
    stop_wait: mpsc::Receiver<()>,
) -> Result<(), &'static str> {
    if let Err(reason) = hold_exchange(&sender, |reply| Wire::HoldStart { request, reply }) {
        let _ = ready.send(Err(reason));
        return Err(reason);
    }
    if ready.send(Ok(())).is_err() {
        // 等待方已放弃：直接释放。
        let _ = hold_exchange(&sender, |reply| Wire::HoldRelease { reply });
        return Err("relay_caller_dropped");
    }
    while let Err(mpsc::RecvTimeoutError::Timeout) = stop_wait.recv_timeout(HOLD_KEEPALIVE_INTERVAL)
    {
        if hold_exchange(&sender, |reply| Wire::HoldKeepalive { reply }).is_err() {
            // 保活失败：链路多半已断，尽力补发释放后退出；服务端另有
            // 断链/10s 无保活释放兜底。
            let _ = hold_exchange(&sender, |reply| Wire::HoldRelease { reply });
            return Err("relay_keepalive_failed");
        }
    }
    hold_exchange(&sender, |reply| Wire::HoldRelease { reply })
}

fn tap(request: TapRequest) -> Result<(), &'static str> {
    let sender = current_sender()?;
    hold_exchange(&sender, |reply| Wire::Tap { request, reply })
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
            let (bytes, reply) = match wire {
                Wire::Tap { request, reply } => (request.encode(), reply),
                Wire::MergedTap { request, reply } => (request.encode_merged(), reply),
                Wire::HoldStart { request, reply } => (request.encode_down(), reply),
                Wire::HoldKeepalive { reply } => (vec![PROTOCOL_KEEPALIVE], reply),
                Wire::HoldRelease { reply } => (vec![PROTOCOL_UP], reply),
            };
            let deadline = Instant::now() + HOP_TIMEOUT;
            let mut fatal = false;
            let outcome = (|| -> Result<(), &'static str> {
                let mut file = &pipe;
                file.write_all(&bytes).map_err(|_| {
                    fatal = true;
                    "relay_write_failed"
                })?;
                match read_byte_deadline(&pipe, deadline) {
                    Some(ACK_OK) => Ok(()),
                    // busy = 服务端槽位被语音按住等占用，链路仍然同步，不重连。
                    Some(ACK_BUSY) => Err("service_busy"),
                    Some(ACK_ERR) => {
                        fatal = true;
                        Err("service_rejected")
                    }
                    Some(_) => {
                        fatal = true;
                        Err("relay_ack_mismatch")
                    }
                    None => {
                        fatal = true;
                        Err("relay_ack_timeout")
                    }
                }
            })();
            let _ = reply.send(outcome);
            if fatal {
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
    fn chord_to_tap_maps_volume_keys_to_consumer_page() {
        for (key, usage) in [
            (KeyCode::VolumeMute, 0xE2),
            (KeyCode::VolumeUp, 0xE9),
            (KeyCode::VolumeDown, 0xEA),
        ] {
            assert_eq!(key_usage(key), Some(usage), "{key:?}");
            let tap = chord_to_tap(&chord(&[key])).expect("consumer tap");
            assert_eq!(tap.modifiers, 0);
            assert_eq!(tap.count, 1);
            assert_eq!(tap.usages[0], usage);
        }
        // 媒体播放控制键仍不在本 profile 覆盖范围。
        for key in [
            KeyCode::MediaPlayPause,
            KeyCode::MediaNext,
            KeyCode::MediaPrev,
        ] {
            assert_eq!(key_usage(key), None, "{key:?}");
            assert!(chord_to_tap(&chord(&[key])).is_none(), "{key:?}");
        }
    }

    #[test]
    fn chord_to_tap_rejects_consumer_keys_in_combinations() {
        assert!(chord_to_tap(&chord(&[KeyCode::LeftControl, KeyCode::VolumeUp])).is_none());
        assert!(chord_to_tap(&chord(&[KeyCode::VolumeUp, KeyCode::VolumeDown])).is_none());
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
        assert_eq!(
            request.encode_down(),
            vec![PROTOCOL_DOWN, 0x03, 2, 0x17, 0x06]
        );
        assert_eq!(
            request.encode_merged(),
            vec![PROTOCOL_MERGED, 0x03, 40, 2, 0x17, 0x06]
        );
    }

    #[test]
    fn hold_chord_requests_keep_requested_hold_within_bounds() {
        let voice = chord(&[KeyCode::LeftControl, KeyCode::LeftWindows]);
        let request = chord_to_request(&voice, 120).expect("supported");
        assert_eq!(request.modifiers, 0x01 | 0x08);
        assert_eq!(request.count, 0);
        assert_eq!(request.hold_ms, 120);
        assert_eq!(
            TapRequest {
                hold_ms: 255,
                ..request
            }
            .encode()[2],
            MAX_HOLD_MS
        );
        assert!(chord_supported(&voice));
        assert!(chord_supported(&chord(&[KeyCode::VolumeUp])));
        assert!(!chord_supported(&chord(&[KeyCode::MediaPlayPause])));
    }

    #[test]
    fn hold_and_merged_frames_roundtrip_over_relay_channel() {
        let (sender, receiver) = mpsc::channel::<Wire>();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_fake = Arc::clone(&seen);
        let fake = thread::spawn(move || {
            while let Ok(wire) = receiver.recv() {
                match wire {
                    Wire::HoldStart { request, reply } => {
                        seen_fake
                            .lock()
                            .unwrap()
                            .push(format!("start:0x{:02X}", request.modifiers));
                        let _ = reply.send(Ok(()));
                    }
                    Wire::MergedTap { request, reply } => {
                        seen_fake.lock().unwrap().push(format!(
                            "merged:0x{:02X}:{}",
                            request.modifiers, request.usages[0]
                        ));
                        let _ = reply.send(Ok(()));
                    }
                    Wire::HoldKeepalive { reply } => {
                        seen_fake.lock().unwrap().push("keepalive".to_owned());
                        let _ = reply.send(Ok(()));
                    }
                    Wire::HoldRelease { reply } => {
                        seen_fake.lock().unwrap().push("release".to_owned());
                        let _ = reply.send(Ok(()));
                        break;
                    }
                    Wire::Tap { reply, .. } => {
                        let _ = reply.send(Ok(()));
                    }
                }
            }
        });
        *LINK_SENDER.lock().unwrap() = Some(sender);
        let hold = hold_chord(&chord(&[KeyCode::LeftControl, KeyCode::LeftWindows]))
            .expect("service hold");
        assert!(HOLD_TAKEN.load(Ordering::SeqCst));
        tap_merged_chord(&chord(&[KeyCode::LeftShift, KeyCode::Tab])).expect("merged tap");
        hold.release().expect("release");
        fake.join().unwrap();
        *LINK_SENDER.lock().unwrap() = None;
        assert_eq!(
            &*seen.lock().unwrap(),
            &[
                "start:0x09".to_owned(),
                "merged:0x02:43".to_owned(),
                "release".to_owned()
            ]
        );
        assert!(!HOLD_TAKEN.load(Ordering::SeqCst));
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
