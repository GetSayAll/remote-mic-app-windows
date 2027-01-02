use crate::button_mapping::EngineMessage;
use crate::chromecast::CastKeyTracker;
use crate::key_gate;
use crate::raw_input::{
    button_for_usage, decode_report_usages, normalize_device_path, parse_raw_hid_body,
    remote_address_from_path, DevicePathError, InputSource, RawInputPhase, RawInputSnapshot,
    RawKeyboardEvent, RemoteButton,
};
use crate::PlatformError;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, RegisterRawInputDevices,
    HRAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICELIST, RAWINPUTHEADER, RAWKEYBOARD, RIDEV_DEVNOTIFY,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICENAME, RID_INPUT, RIM_TYPEHID, RIM_TYPEKEYBOARD,
    RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
    PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, TranslateMessage, UnregisterClassW,
    HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_INPUT,
    WM_INPUT_DEVICE_CHANGE, WM_TIMER, WNDCLASSW,
};

const START_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_TIMEOUT: Duration = Duration::from_secs(2);
/// WM_INPUT_DEVICE_CHANGE 的 wParam 取值（windows crate 未导出）：
/// GIDC_ARRIVAL=1（设备接入）、GIDC_REMOVAL=2（设备移除）。
const GIDC_ARRIVAL: u32 = 1;
const GIDC_REMOVAL: u32 = 2;
/// 绑定审计定时器的 ID 与周期（2026-09-18）。
///
/// 为什么需要主动审计：`WM_INPUT_DEVICE_CHANGE` 只在设备**确实**被插拔时到达。
/// 2026-09-18 现场出现过遥控器 HID 接口消失、但应用**没收到 GIDC_REMOVAL** 的情况
/// ——监听器就一直停在 `Ready` 并绑定着一个已不存在的路径，按键永久失效，
/// 而日志里连一条相关记录都没有（`raw_event_count` 不涨是因为报文根本没到）。
/// 定时审计以"当前枚举结果是否仍包含绑定路径"为判据，弥补通知的漏失。
const BINDING_AUDIT_TIMER_ID: usize = 0x5A11;
const BINDING_AUDIT_INTERVAL_MS: u32 = 10_000;
/// 报告流日志的间隔阈值：只有首条或距上一条 ≥ 5 秒时才记一行。
///
/// 设备在位（`binding_present=true`）不等于报告还在到。2026-11-15 现场首次
/// 语音后设备节点仍在枚举里，但 `raw_event_count` 永不增长；这一行是下一次
/// 拉日志时区分“用户没按键”与“报告流停了 N 秒后恢复/从未恢复”的直接证据。
const REPORT_FLOW_LOG_GAP: Duration = Duration::from_secs(5);
/// 遥控器 HID 接口缺失时给用户看的说明（启动路径与审计路径共用同一份文案，
/// 避免两处各写一份而逐渐不一致）。
const AWAITING_DEVICE_MESSAGE: &str =
    "未找到小米遥控器 HID 接口（Windows 侧 HOGP 链路尚未就绪，常见于断连、\
     睡眠唤醒或蓝牙栈僵死）。监听已就位，系统恢复该接口后会自动重新绑定，\
     无需手动重连或重启应用。";
static CLASS_SEQUENCE: AtomicU64 = AtomicU64::new(1);
/// "目标地址兜底路径"是否已经记过日志（每次监听器启动重置；2026-10-13）。
static TARGET_PATH_ACCEPT_LOGGED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static THREAD_CONTEXT: RefCell<Option<ListenerContext>> = const { RefCell::new(None) };
}

#[derive(Debug)]
pub struct RawInputRuntime {
    snapshot: Arc<Mutex<RawInputSnapshot>>,
    engine: Mutex<Option<Sender<EngineMessage>>>,
    control: Mutex<Option<ListenerControl>>,
}

impl RawInputRuntime {
    pub fn new(snapshot: Arc<Mutex<RawInputSnapshot>>, engine: Sender<EngineMessage>) -> Self {
        // 监听器把语义事件交给映射引擎，被 key_gate 吞掉的键盘边沿由钩子线程
        // 直接投递（见 docs/investigations/2026-09-05-ll-swallow-vs-raw-input.md）。
        Self {
            snapshot,
            engine: Mutex::new(Some(engine)),
            control: Mutex::new(None),
        }
    }

    pub fn snapshot(&self) -> RawInputSnapshot {
        self.snapshot.lock().unwrap().clone()
    }

    pub fn start(&self) -> Result<RawInputSnapshot, PlatformError> {
        crate::ble::gatt_note("raw_input_listener action=start phase=requested".to_owned());
        let mut control_slot = self.control.lock().unwrap();
        if let Some(control) = control_slot.as_mut() {
            if !control.join.as_ref().is_some_and(JoinHandle::is_finished) {
                return Err(PlatformError::RawInput(
                    "Raw Input listener is already running".to_owned(),
                ));
            }
            let mut finished = control_slot.take().unwrap();
            if let Some(join) = finished.join.take() {
                let _ = join.join();
            }
        }

        {
            let mut snapshot = self.snapshot.lock().unwrap();
            snapshot.phase = RawInputPhase::Starting;
            snapshot.matched_device_count = 0;
            snapshot.last_error = None;
        }

        let stop_requested = Arc::new(AtomicBool::new(false));
        let hwnd = Arc::new(AtomicIsize::new(0));
        let (ready_sender, ready_receiver) = mpsc::sync_channel(1);
        let snapshot = Arc::clone(&self.snapshot);
        let thread_stop = Arc::clone(&stop_requested);
        let thread_hwnd = Arc::clone(&hwnd);
        let engine = self
            .engine
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| mpsc::channel().0);
        let join = thread::Builder::new()
            .name("sayall-raw-input".to_owned())
            .spawn(move || {
                listener_thread(snapshot, engine, thread_stop, thread_hwnd, ready_sender)
            })
            .map_err(|error| PlatformError::RawInput(error.to_string()))?;
        let mut control = ListenerControl {
            stop_requested,
            hwnd,
            join: Some(join),
        };

        match ready_receiver.recv_timeout(START_TIMEOUT) {
            Ok(Ok(())) => {
                *control_slot = Some(control);
                let snapshot = self.snapshot();
                // 门控只有在真正绑定到唯一遥控器 HID 设备时才具备归因来源（HID 报文
                // 武装）。Awaiting 期间设备不在位，必须保持关闭——否则钩子会在没有
                // 归因来源时仍按“监听器运行中”判定；接口恢复重绑时再打开。
                key_gate::set_listener_active(snapshot.phase == RawInputPhase::Ready);
                let awaiting = snapshot.phase == RawInputPhase::Awaiting;
                crate::ble::gatt_note(format!(
                    "raw_input_listener action=start phase=completed terminal_result=passed matched_device_count={} awaiting_remote_hid_interface={}",
                    snapshot.matched_device_count, awaiting
                ));
                Ok(snapshot)
            }
            Ok(Err(error)) => {
                wait_for_thread(&mut control, STOP_TIMEOUT);
                record_failure(&self.snapshot, error.clone());
                crate::ble::gatt_note(
                    "raw_input_listener action=start phase=completed terminal_result=failed error_domain=raw_input error_code=listener_start_failed retryable=true"
                        .to_owned(),
                );
                Err(PlatformError::RawInput(error))
            }
            Err(_) => {
                request_stop(&control);
                if wait_for_thread(&mut control, STOP_TIMEOUT) {
                    let error = "Raw Input listener did not become ready within 5 seconds";
                    record_failure(&self.snapshot, error.to_owned());
                    crate::ble::gatt_note(
                        "raw_input_listener action=start phase=completed terminal_result=failed error_domain=raw_input error_code=start_timeout retryable=true thread_alive=false"
                            .to_owned(),
                    );
                    Err(PlatformError::RawInput(error.to_owned()))
                } else {
                    let error =
                        "Raw Input listener startup timed out and its thread is still alive";
                    record_failure(&self.snapshot, error.to_owned());
                    *control_slot = Some(control);
                    crate::ble::gatt_note(
                        "raw_input_listener action=start phase=completed terminal_result=failed error_domain=raw_input error_code=start_timeout retryable=true thread_alive=true"
                            .to_owned(),
                    );
                    Err(PlatformError::RawInput(error.to_owned()))
                }
            }
        }
    }

    pub fn stop(&self) -> Result<RawInputSnapshot, PlatformError> {
        let mut control_slot = self.control.lock().unwrap();
        let Some(mut control) = control_slot.take() else {
            let mut snapshot = self.snapshot.lock().unwrap();
            if snapshot.phase != RawInputPhase::Unsupported {
                snapshot.phase = RawInputPhase::Stopped;
            }
            key_gate::set_listener_active(false);
            return Ok(snapshot.clone());
        };

        request_stop(&control);
        if !wait_for_thread(&mut control, STOP_TIMEOUT) {
            let error = "Raw Input listener thread did not stop within 2 seconds".to_owned();
            record_failure(&self.snapshot, error.clone());
            *control_slot = Some(control);
            return Err(PlatformError::RawInput(error));
        }
        key_gate::set_listener_active(false);
        Ok(self.snapshot())
    }
}

impl Default for RawInputRuntime {
    fn default() -> Self {
        Self::new(
            Arc::new(Mutex::new(RawInputSnapshot::default())),
            mpsc::channel().0,
        )
    }
}

impl Drop for RawInputRuntime {
    fn drop(&mut self) {
        if let Ok(slot) = self.control.get_mut() {
            if let Some(control) = slot.as_ref() {
                request_stop(control);
            }
        }
    }
}

#[derive(Debug)]
struct ListenerControl {
    stop_requested: Arc<AtomicBool>,
    hwnd: Arc<AtomicIsize>,
    join: Option<JoinHandle<()>>,
}

fn request_stop(control: &ListenerControl) {
    control.stop_requested.store(true, Ordering::Release);
    let raw_hwnd = control.hwnd.load(Ordering::Acquire);
    if raw_hwnd != 0 {
        let hwnd = HWND(raw_hwnd as *mut c_void);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

fn wait_for_thread(control: &mut ListenerControl, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while !control.join.as_ref().is_some_and(JoinHandle::is_finished) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    if control.join.as_ref().is_some_and(JoinHandle::is_finished) {
        if let Some(join) = control.join.take() {
            let _ = join.join();
        }
        true
    } else {
        false
    }
}

struct ListenerContext {
    selected_path: String,
    snapshot: Arc<Mutex<RawInputSnapshot>>,
    engine: Sender<EngineMessage>,
    remote_voice_f5_pressed: bool,
    /// 上次审计时绑定设备是否仍枚举得到（2026-09-18）。
    ///
    /// 只用于把日志压成**边沿**（设备一直在位就静默），避免 10 秒一次的审计把
    /// 诊断日志刷满（LOGGING.md「状态未变化不重复刷」）。
    binding_present: bool,
    /// 最近一条**被接受**的遥控器报告时刻（2026-11-15）。
    ///
    /// 只用于报告流诊断：设备节点在位不代表报告还在到。`None` = 监听器启动后
    /// 还没收到过报告；间隔 ≥ `REPORT_FLOW_LOG_GAP` 时落一行。
    last_report_at: Option<Instant>,
    last_scan: Option<RawInputScanSignature>,
    /// 多 Chromecast：按设备 token 独立维护 HID 报告边沿解码状态。
    cast_keys: BTreeMap<String, CastKeyTracker>,
    /// 多小米（RC003）：按设备记录最近一次键盘按下时刻，过滤自动重复沿。
    xiaomi_keyboard_down: BTreeMap<String, BTreeMap<RemoteButton, Instant>>,
    /// 多小米：按设备记录上一份 HID usage 集合，用于计算按下/松开沿。
    xiaomi_hid_usages: BTreeMap<String, BTreeSet<u16>>,
    /// 暂停恢复辅助：记录每台设备最近一次按下的键盘键与时刻，过滤自动重复沿。
    wake_keys_down: BTreeMap<String, BTreeMap<u32, Instant>>,
    /// 暂停恢复辅助：每台设备最近一次按键唤醒时刻（防止连按/重复报告灌队列）。
    last_activity_wake: BTreeMap<String, Instant>,
    /// 暂停恢复辅助：按设备记录上一份 HID usage 集合，只在新按下沿唤醒。
    wake_hid_usages: BTreeMap<String, BTreeSet<u16>>,
}

const REMOTE_ACTIVITY_WAKE_COOLDOWN: Duration = Duration::from_secs(1);

fn notify_remote_activity_wake(
    context: &mut ListenerContext,
    wake_address: Option<u64>,
    wake_key: &str,
    now: Instant,
) {
    if context
        .last_activity_wake
        .get(wake_key)
        .is_some_and(|last| now.saturating_duration_since(*last) < REMOTE_ACTIVITY_WAKE_COOLDOWN)
    {
        return;
    }
    context.last_activity_wake.insert(wake_key.to_owned(), now);
    crate::key_suppressor::notify_remote_hid_activity_for(wake_address);
}

fn track_remote_wake_key(
    context: &mut ListenerContext,
    wake_address: Option<u64>,
    wake_key: &str,
    key_id: u32,
    pressed: bool,
    now: Instant,
) {
    if pressed {
        let new_down = {
            let keys = context
                .wake_keys_down
                .entry(wake_key.to_owned())
                .or_default();
            let new_down = keys.get(&key_id).map_or(true, |last| {
                now.saturating_duration_since(*last) >= REMOTE_ACTIVITY_WAKE_COOLDOWN
            });
            keys.insert(key_id, now);
            new_down
        };
        if new_down {
            notify_remote_activity_wake(context, wake_address, wake_key, now);
        }
    } else {
        let now_empty = context
            .wake_keys_down
            .get_mut(wake_key)
            .is_some_and(|keys| {
                keys.remove(&key_id);
                keys.is_empty()
            });
        if now_empty {
            context.wake_keys_down.remove(wake_key);
        }
    }
}

fn track_remote_hid_wake(
    context: &mut ListenerContext,
    wake_address: Option<u64>,
    wake_key: &str,
    report: &[u8],
    native_vk: Option<u32>,
    now: Instant,
) {
    if wake_address.is_none() {
        return;
    }
    let wake_on_report = if native_vk.is_some() {
        true
    } else {
        decode_report_usages(report).ok().is_some_and(|usages| {
            let previous = context
                .wake_hid_usages
                .insert(wake_key.to_owned(), usages.clone())
                .unwrap_or_default();
            usages
                .iter()
                .any(|usage| button_for_usage(*usage).is_some() && !previous.contains(usage))
        })
    };
    if wake_on_report {
        notify_remote_activity_wake(context, wake_address, wake_key, now);
    }
}

fn voice_f5_wake_edge(was_pressed: bool, is_pressed: bool) -> bool {
    is_pressed && !was_pressed
}

/// 从过滤后的遥控器候选里选监听器的绑定路径（`selected_path`）。
///
/// 单遥控器（地址未知）沿用 fail-closed 的旧选择（多候选拒绝盲选，`Ambiguous`）；
/// 多遥控器（2026-12-24：目标地址集合已知）时所有候选都属于已连接遥控器——
/// 不是歧义，优先沿用旧绑定，否则取第一路（报文接受按地址集合判定，见
/// `report_path_accepted_for_targets`）。
fn select_listener_path(
    paths: &[String],
    previous: &str,
    targets_known: bool,
) -> Result<String, crate::raw_input::DevicePathError> {
    if paths.is_empty() {
        return Err(crate::raw_input::DevicePathError::Missing);
    }
    if targets_known {
        let previous = normalize_device_path(previous);
        let preferred = paths
            .iter()
            .map(|path| normalize_device_path(path))
            .find(|path| *path == previous);
        return Ok(preferred.unwrap_or_else(|| normalize_device_path(&paths[0])));
    }
    crate::raw_input::select_single_device_path_preferring(paths, previous)
}

fn listener_thread(
    snapshot: Arc<Mutex<RawInputSnapshot>>,
    engine: Sender<EngineMessage>,
    stop_requested: Arc<AtomicBool>,
    hwnd_slot: Arc<AtomicIsize>,
    ready: mpsc::SyncSender<Result<(), String>>,
) {
    let result = run_listener(
        Arc::clone(&snapshot),
        engine.clone(),
        Arc::clone(&stop_requested),
        Arc::clone(&hwnd_slot),
        &ready,
    );
    if let Err(error) = &result {
        let _ = ready.try_send(Err(error.clone()));
    }
    hwnd_slot.store(0, Ordering::Release);
    THREAD_CONTEXT.with(|slot| {
        if let Some(context) = slot.borrow_mut().take() {
            // 监听器退出：引擎释放全部按住状态（取消手势计时，不触发动作）。
            let _ = context.engine.send(EngineMessage::ListenerStopped);
        }
    });

    let mut state = snapshot.lock().unwrap();
    match result {
        Ok(()) if stop_requested.load(Ordering::Acquire) => {
            state.phase = RawInputPhase::Stopped;
        }
        Ok(()) => {
            state.phase = RawInputPhase::Failed;
            state.last_error = Some("Raw Input message loop exited unexpectedly".to_owned());
        }
        Err(error) => {
            state.phase = RawInputPhase::Failed;
            state.last_error = Some(error);
        }
    }
    state.active_buttons.clear();
    key_gate::set_listener_active(false);
}

fn run_listener(
    snapshot: Arc<Mutex<RawInputSnapshot>>,
    engine: Sender<EngineMessage>,
    stop_requested: Arc<AtomicBool>,
    hwnd_slot: Arc<AtomicIsize>,
    ready: &mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    // 先枚举当前在位设备，但**不**以“找不到”作为失败退出：设备缺失时仍要建窗 +
    // 注册 RIDEV_DEVNOTIFY，从而能收到 WM_INPUT_DEVICE_CHANGE（GIDC_ARRIVAL），
    // 待系统 HOGP 接口恢复时立即重绑，而非靠上层 10s 轮询重启。
    let scan = scan_raw_input_devices()?;
    let paths = &scan.paths;
    {
        let mut snapshot = snapshot.lock().unwrap();
        snapshot.matched_device_count = paths.len() as u32;
    }

    let module = unsafe { GetModuleHandleW(None) }.map_err(|error| error.to_string())?;
    let instance = HINSTANCE(module.0);
    let class_name = format!(
        "SayAllRawInput-{}-{}",
        std::process::id(),
        CLASS_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    let class_name_wide: Vec<u16> = class_name.encode_utf16().chain(Some(0)).collect();
    let class_name_ptr = PCWSTR(class_name_wide.as_ptr());
    let window_class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        lpszClassName: class_name_ptr,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err("RegisterClassW failed for Raw Input listener".to_owned());
    }

    let window = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name_ptr,
            class_name_ptr,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )
    } {
        Ok(window) => window,
        Err(error) => {
            let _ = unsafe { UnregisterClassW(class_name_ptr, Some(instance)) };
            return Err(format!(
                "CreateWindowExW failed for Raw Input listener: {error}"
            ));
        }
    };
    hwnd_slot.store(window.0 as isize, Ordering::Release);

    let devices = [
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x06,
            dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
            hwndTarget: window,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x0C,
            usUsage: 0x01,
            dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
            hwndTarget: window,
        },
    ];
    if let Err(error) =
        unsafe { RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32) }
    {
        let _ = unsafe { DestroyWindow(window) };
        let _ = unsafe { UnregisterClassW(class_name_ptr, Some(instance)) };
        return Err(format!("RegisterRawInputDevices failed: {error}"));
    }

    // 设备选择：缺失（系统 HOGP 接口缺失/遥控器未连接）不视为失败，进入 Awaiting；
    // 多候选（两支同型号遥控器同时在线，或同一支换过实例、旧实例还在枚举里）**不再判失败**
    // ——2026-10-13 现场：此时判失败会让监听器每 10 秒重启一次（日志里连续 listener_start_failed），
    // 这 10 秒 | 更长窗口内按键完全不可用，而且失败与用户看到的现象毫无关联。候选只决定
    // "从哪一路开始听"；真正的归属由「应用正在用的那支」（`remote_target`）在枚举过滤
    // （`filter_paths_for_target`）、绑定审计与报文接受（同地址的其他实例路径也接受）三处收窄。
    // 多遥控器（2026-12-24）：目标地址集合已知时候选按集合收窄，多支同时在用不再算歧义。
    let selected_path =
        match select_listener_path(paths, "", !crate::remote_target::addresses().is_empty()) {
            Ok(path) => normalize_device_path(&path),
            Err(DevicePathError::Missing) => String::new(),
            Err(DevicePathError::Ambiguous(count)) => {
                let first =
                    normalize_device_path(paths.first().map(String::as_str).unwrap_or_default());
                // 不打印候选路径：HID 路径含设备实例身份（LOGGING.md 隐私红线）。
                crate::ble::gatt_note(format!(
                    "raw_input binding_initial action=ambiguous_pick matched_device_count={count}"
                ));
                first
            }
        };
    THREAD_CONTEXT.with(|slot| {
        *slot.borrow_mut() = Some(ListenerContext {
            selected_path: selected_path.clone(),
            snapshot: Arc::clone(&snapshot),
            engine,
            remote_voice_f5_pressed: false,
            // 启动时就绑定成功 = 设备此刻在位；空路径是 Awaiting，等接口出现。
            binding_present: !selected_path.is_empty(),
            last_report_at: None,
            last_scan: Some(scan.signature()),
            cast_keys: BTreeMap::new(),
            xiaomi_keyboard_down: BTreeMap::new(),
            xiaomi_hid_usages: BTreeMap::new(),
            wake_keys_down: BTreeMap::new(),
            last_activity_wake: BTreeMap::new(),
            wake_hid_usages: BTreeMap::new(),
        });
    });
    // 每次监听器启动重置"目标兜底路径"的日志标记（2026-10-13）。
    TARGET_PATH_ACCEPT_LOGGED.store(false, Ordering::Relaxed);

    {
        let mut state = snapshot.lock().unwrap();
        if selected_path.is_empty() {
            state.phase = RawInputPhase::Awaiting;
            state.last_error = Some(AWAITING_DEVICE_MESSAGE.to_owned());
        } else {
            state.phase = RawInputPhase::Ready;
            state.last_error = None;
        }
    }
    // 启动时的绑定结论要留痕：后续所有 binding_audit 记录都以此为基准，
    // 没有这一条就无法判断"是从未绑上"还是"绑上后掉了"（2026-09-18）。
    // 只记数量与相位；路径含设备实例身份，按 LOGGING.md 不落盘。
    crate::ble::gatt_note(raw_input_scan_note(&scan));
    crate::ble::gatt_note(format!(
        "raw_input binding_initial matched_device_count={} phase={}",
        paths.len(),
        if selected_path.is_empty() {
            "awaiting"
        } else {
            "ready"
        }
    ));
    let _ = ready.send(Ok(()));

    // 绑定审计定时器：见 BINDING_AUDIT_TIMER_ID 的说明。
    // 用 WM_TIMER 而不是把 `GetMessageW` 改写成带超时的等待循环——消息循环保持
    // 原样，改动面最小，定时器消息会照常被 DispatchMessage 派发到 window_proc。
    match unsafe {
        SetTimer(
            Some(window),
            BINDING_AUDIT_TIMER_ID,
            BINDING_AUDIT_INTERVAL_MS,
            None,
        )
    } {
        0 => {
            // 定时器没建起来 = 绑定审计永不运行，退化成"只能靠 WM_INPUT_DEVICE_CHANGE"
            // 的老行为。这是能力缺失，必须留痕，否则现场会以为审计在工作（2026-09-18）。
            crate::ble::gatt_note(format!(
                "raw_input binding_audit action=timer_arm_failed error={}",
                std::io::Error::last_os_error()
            ));
        }
        _ => {
            crate::ble::gatt_note(format!(
                "raw_input binding_audit action=timer_armed interval_ms={BINDING_AUDIT_INTERVAL_MS} \
                 binding_present={}",
                !selected_path.is_empty()
            ));
        }
    }

    if stop_requested.load(Ordering::Acquire) {
        let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    let mut message = MSG::default();
    let loop_error = loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
        if result == -1 {
            break Some("GetMessageW failed for Raw Input listener".to_owned());
        }
        if result == 0 {
            break None;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    };

    let removals = [
        RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x06,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND::default(),
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x0C,
            usUsage: 0x01,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: HWND::default(),
        },
    ];
    let unregister_result =
        unsafe { RegisterRawInputDevices(&removals, size_of::<RAWINPUTDEVICE>() as u32) };
    let _ = unsafe { UnregisterClassW(class_name_ptr, Some(instance)) };

    if let Some(error) = loop_error {
        return Err(error);
    }
    unregister_result.map_err(|error| format!("unregistering Raw Input devices failed: {error}"))
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_INPUT => {
            if let Err(error) = handle_raw_input(HRAWINPUT(lparam.0 as *mut c_void)) {
                THREAD_CONTEXT.with(|slot| {
                    if let Some(context) = slot.borrow().as_ref() {
                        context.snapshot.lock().unwrap().last_error = Some(error);
                    }
                });
            }
            LRESULT(0)
        }
        WM_INPUT_DEVICE_CHANGE => {
            // 设备热插拔通知（RIDEV_DEVNOTIFY）：遥控器断连/睡眠会让 HID 设备
            // 接口消失，按住中的按键不会再有释放报文——通知引擎强制释放；
            // 接口恢复（GIDC_ARRIVAL）则由监听器立即重新绑定，无需重启。
            if wparam.0 as u32 == GIDC_REMOVAL || wparam.0 as u32 == GIDC_ARRIVAL {
                handle_device_change(HRAWINPUT(lparam.0 as *mut c_void), wparam.0 as u32);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            // 只认自己的定时器 ID：窗口是 message-only，本不该有别的定时器，
            // 但显式比对可避免将来新增定时器时互相误触。
            if wparam.0 == BINDING_AUDIT_TIMER_ID {
                // THREAD_CONTEXT 已被清空 = 监听器正在收尾。此时审计会因为拿不到
                // context 而静默返回，从日志上看与"设备一直在位"无法区分——
                // 记一条，避免把这个空转当成正常静默（2026-09-18）。
                if !THREAD_CONTEXT.with(|slot| slot.borrow().is_some()) {
                    crate::ble::gatt_note(
                        "raw_input binding_audit action=skipped reason=context_gone".to_owned(),
                    );
                    return LRESULT(0);
                }
                audit_binding();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            // 先杀定时器再退出：顺序反了会在收尾期间继续收到 WM_TIMER，
            // 那些 tick 会因为 context 已被清空而空转。
            match unsafe { KillTimer(Some(hwnd), BINDING_AUDIT_TIMER_ID) } {
                Ok(()) => crate::ble::gatt_note(
                    "raw_input binding_audit action=timer_disarmed".to_owned(),
                ),
                Err(error) => crate::ble::gatt_note(format!(
                    "raw_input binding_audit action=timer_disarm_failed error={error}"
                )),
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// 遥控器 HID 接口重新出现的通知回调（lib.rs 接线到
/// `BleRuntime::notify_remote_device_arrived`）。
///
/// 存在的理由：`GIDC_ARRIVAL` 是本机能拿到的最早、最可靠的"遥控器已回到
/// 无线电上"信号。2026-09-22 实测 6 个唤醒后故障 episode 的恢复时刻**全部**
/// 紧跟 `device_arrived`（05:14:26/27/28/43 arrived → 05:15:05 连接成功；
/// 01:19:38 arrived → 01:19:39 成功），而此前 ble 侧只能等退避到期才重试，
/// 最长空转一个退避周期（30s）。
///
/// 这是纯增益信号：它只把重连**提前**，从不延后或门控任何已排定的重连。
static DEVICE_ARRIVED_NOTIFY: OnceLock<Box<dyn Fn(Option<u64>) + Send + Sync>> = OnceLock::new();

/// 注册遥控器 HID 接口出现回调（lib.rs 启动时接线；重复注册保持首个）。
pub(crate) fn set_device_arrived_notify(callback: Box<dyn Fn(Option<u64>) + Send + Sync>) {
    let _ = DEVICE_ARRIVED_NOTIFY.set(callback);
}

fn notify_device_arrived(address: Option<u64>) {
    if let Some(callback) = DEVICE_ARRIVED_NOTIFY.get() {
        callback(address);
    }
}

fn handle_device_change(handle: HRAWINPUT, event: u32) {
    let device_path = match get_device_name(windows::Win32::Foundation::HANDLE(handle.0)) {
        Ok(path) => normalize_device_path(&path),
        Err(_) => return,
    };
    let is_remote = crate::raw_input::device_path_matches_xiaomi_remote(&device_path);
    THREAD_CONTEXT.with(|slot| {
        let mut borrowed = slot.borrow_mut();
        let context = match borrowed.as_mut() {
            Some(context) => context,
            None => return,
        };
        // 非遥控器设备的插拔也会改变“系统里到底有没有 HID”这个事实；
        // 只在枚举签名变化时落一行，设备稳定时不刷屏。
        if !is_remote {
            if let Ok(scan) = scan_raw_input_devices() {
                let _ = log_scan_if_changed(context, &scan);
            }
        }
        if event == GIDC_ARRIVAL {
            // 遥控器 HID 接口恢复（或首次出现）：重新枚举并绑定，无需重启监听器。
            if is_remote || context.selected_path.is_empty() {
                let was_unbound = context.selected_path.is_empty();
                let scan = match scan_raw_input_devices() {
                    Ok(scan) => scan,
                    Err(_) => return,
                };
                let _ = log_scan_if_changed(context, &scan);
                let paths = &scan.paths;
                if let Ok(found) = select_listener_path(
                    paths,
                    &context.selected_path,
                    !crate::remote_target::addresses().is_empty(),
                ) {
                    context.selected_path = normalize_device_path(&found);
                    // 绑定成功即在位：与 `set_listener_active(true)` / 审计的
                    // `binding_present` 保持同一事实（2026-12-20：此前到达不置
                    // 这一位，后续审计缺失分支会提前 return，把 listener_active
                    // 永远留在 true）。
                    context.binding_present = true;
                    let mut state = context.snapshot.lock().unwrap();
                    state.phase = RawInputPhase::Ready;
                    state.matched_device_count = paths.len() as u32;
                    state.last_error = None;
                    if was_unbound {
                        state.raw_event_count = 0;
                    }
                    crate::ble::gatt_note(format!(
                        "raw_input device_change action=device_arrived phase=ready matched_device_count={}",
                        paths.len()
                    ));
                    // 重新绑定到唯一设备后，门控重新具备归因来源。
                    key_gate::set_listener_active(true);
                    // 遥控器 HID 接口已回到无线电上：通知 ble 立即重试，
                    // 不必等退避到期（只提前，不延后/不门控）。
                    // 只在确实绑定到遥控器时发出——`paths` 已由
                    // `scan_raw_input_devices` 过滤为匹配设备。
                    // 离线/暂停设备不在已连接地址集合里，必须从热插拔路径本身解析地址，
                    // 否则只能退回活动设备，无法唤醒对应历史遥控器。
                    let arrived_address = remote_address_from_path(&device_path)
                        .or_else(|| remote_address_from_path(&found));
                    notify_device_arrived(arrived_address);
                } else if was_unbound && is_remote {
                    // 此前未绑定、遥控器接口已出现但暂未选出唯一路径：保持等待。
                    let mut state = context.snapshot.lock().unwrap();
                    state.phase = RawInputPhase::Awaiting;
                }
                // 已绑定且本次选择变歧义：保留既有绑定，不回退。
            }
        } else if event == GIDC_REMOVAL {
            if device_path == context.selected_path {
                // 多遥控器（2026-12-24）：移除的可能是其中一支——先看还有没有别的
                // 可用遥控器路径；仍有则改绑到它并保持 Ready，否则照旧转等待。
                let remaining = match scan_raw_input_devices() {
                    Ok(scan) => {
                        let _ = log_scan_if_changed(context, &scan);
                        scan.paths
                    }
                    Err(_) => Vec::new(),
                };
                if let Ok(found) = select_listener_path(
                    &remaining,
                    "",
                    !crate::remote_target::addresses().is_empty(),
                ) {
                    context.selected_path = normalize_device_path(&found);
                    context.binding_present = true;
                    let mut state = context.snapshot.lock().unwrap();
                    state.phase = RawInputPhase::Ready;
                    state.matched_device_count = remaining.len() as u32;
                    state.last_error = None;
                    drop(state);
                    // 被移除的设备可能留下按住状态：只重置这台设备的手势通道，
                    // 其他仍在线设备的按住/手势不受影响（多遥控器 2026-12-24）。
                    match crate::remote_target::match_token(&device_path) {
                        Some(device) => {
                            let _ = context
                                .engine
                                .send(EngineMessage::DeviceRemovedFrom { device });
                        }
                        None => {
                            let _ = context.engine.send(EngineMessage::DeviceRemoved);
                        }
                    }
                    crate::ble::gatt_note(
                        "raw_input device_change action=device_removed phase=ready reason=other_remote_present"
                            .to_owned(),
                    );
                } else {
                    context.selected_path.clear();
                    context.binding_present = false;
                    let mut state = context.snapshot.lock().unwrap();
                    state.phase = RawInputPhase::Awaiting;
                    state.last_error = Some(
                        "小米遥控器 HID 接口已移除（断连/睡眠），等待重新连接后自动恢复".to_owned(),
                    );
                    drop(state);
                    let _ = context.engine.send(EngineMessage::DeviceRemoved);
                    // 解绑即失去归因来源：关闭门控并清空武装宽限，避免按住中的键在
                    // 接口恢复重绑后仍带着旧武装状态被吞。
                    key_gate::set_listener_active(false);
                    crate::ble::gatt_note(
                        "raw_input device_change action=device_removed phase=awaiting".to_owned(),
                    );
                }
            }
        }
    });
}

/// 定期核对"绑定的设备是否仍在位"（2026-09-18）。
///
/// 存在的理由：`WM_INPUT_DEVICE_CHANGE` 通知可能漏失。2026-09-18 现场就是
/// 遥控器 HID 接口已从系统消失（PnP 查得 `IsPresent=False`），应用却仍停在
/// `Ready` 并绑着一个不存在的路径——按键永久失效，而且**日志里连一条相关记录
/// 都没有**（`raw_event_count` 不涨是因为报文根本没到，不是被过滤）。
/// 本函数以"当前枚举结果是否仍包含绑定路径"为准定期复核，按需重绑或转入等待。
///
/// 只在状态**变化**时写日志：设备一直在位就静默返回，避免 10 秒一次的审计刷屏
/// （LOGGING.md「状态未变化不重复刷」）。
fn audit_binding() {
    THREAD_CONTEXT.with(|slot| {
        let mut borrowed = slot.borrow_mut();
        let context = match borrowed.as_mut() {
            Some(context) => context,
            None => return,
        };
        let scan = match scan_raw_input_devices() {
            Ok(scan) => scan,
            Err(error) => {
                // 枚举本身失败（系统级错误）：保留现有绑定，只在边沿记录一次，
                // 不用一次探测失败去推翻一个可能仍然有效的绑定。
                if context.binding_present {
                    context.binding_present = false;
                    crate::ble::gatt_note(format!(
                        "raw_input binding_audit action=probe_failed error={error}"
                    ));
                }
                return;
            }
        };
        let _ = log_scan_if_changed(context, &scan);
        let paths = &scan.paths;
        let still_bound = !context.selected_path.is_empty()
            && paths
                .iter()
                .any(|path| normalize_device_path(path) == context.selected_path);
        if still_bound {
            if !context.binding_present {
                context.binding_present = true;
                let mut state = context.snapshot.lock().unwrap();
                // 在位状态归位：此前可能因探测失败/缺失审计停在
                // `Awaiting`/`matched_device_count=0`，只清 last_error 会留下
                // 「快照等待但设备在位」的不一致（2026-12-20 评审）。
                state.phase = RawInputPhase::Ready;
                state.matched_device_count = paths.len() as u32;
                state.last_error = None;
                drop(state);
                crate::ble::gatt_note(format!(
                    "raw_input binding_audit action=present matched_device_count={}",
                    paths.len()
                ));
            }
            // 仍绑定 = 归因来源在位：幂等同步，修复任何漏关/漏开。
            key_gate::set_listener_active(true);
            return;
        }
        // 绑定已失效（或从未建立）：按当前枚举结果决定重绑还是转入等待。
        //
        // 传 `preferred` 是必须的（2026-09-18 接线）：审计的触发条件正是"旧绑定
        // 不在枚举结果里"，但"数量 >1"这一支如果不带偏好，就会在多个等价候选之间
        // 盲选——选中哪个由枚举顺序决定，每次审计可能不同。换绑会让按住中的按键
        // 永远等不到释放边沿（粘键），代价远高于沿用旧绑定。旧路径确实还在候选里时
        // 沿用它是无代价的；真换了设备/实例（旧路径不在候选里）才退回 Ambiguous。
        // 多遥控器（2026-12-24）：目标地址集合已知时，过滤后的多路候选都属于已连接
        // 遥控器，不是歧义（`select_listener_path` 优先沿用旧绑定，否则取第一路）。
        let candidate_count = paths.len();
        match select_listener_path(
            &paths,
            &context.selected_path,
            !crate::remote_target::addresses().is_empty(),
        ) {
            Ok(path) => {
                let rebound_path = normalize_device_path(&path);
                // 换了还是没换？前者说明设备/实例真的变了，后者说明多候选里沿用了
                // 旧绑定。两者的诊断含义完全不同，所以分开记（2026-09-18）。
                // `had_previous` 必须赶在赋值前取：unbound 分支会清空 selected_path，
                // 之后同一路径重新出现时 `kept_previous` 也是 false。只看 kept_previous
                // 会把“同一实例掉线又回来”误记成“实例变了”（2026-11-15 评审）。
                let had_previous = !context.selected_path.is_empty();
                let kept_previous = rebound_path == context.selected_path;
                let path_changed = had_previous && !kept_previous;
                context.selected_path = rebound_path;
                context.binding_present = true;
                let stale_remote_event_count = {
                    let mut state = context.snapshot.lock().unwrap();
                    state.phase = RawInputPhase::Ready;
                    state.matched_device_count = candidate_count as u32;
                    state.last_error = None;
                    state.stale_remote_event_count
                };
                // 重新绑定后门控才重新具备归因来源。
                key_gate::set_listener_active(true);
                // 不打印路径：HID 路径含设备实例身份（LOGGING.md 隐私红线）。
                // 三个布尔值保留排障所需的分流能力：
                // - binding_changed = 这次重新绑定的路径与审计前不同（含“之前没有绑定”）；
                // - previous_binding_present = 审计前是否有过绑定；
                // - path_changed = 之前有绑定且路径真的换了（同一实例掉线又回来为 false）。
                crate::ble::gatt_note(format!(
                    "raw_input binding_audit action=rebound kept_previous={kept_previous} \
                     binding_changed={} previous_binding_present={had_previous} \
                     path_changed={path_changed} matched_device_count={candidate_count} \
                     stale_remote_event_count={stale_remote_event_count}",
                    !kept_previous
                ));
            }
            Err(crate::raw_input::DevicePathError::Missing) => {
                // 快照必须先归位：服务/采集器重启会让设备瞬态重枚举，审计此前
                // 可能已 unbound（binding_present=false）而 phase 仍停在 Ready，
                // 提前返回会让 D2 安全门永久关闭（按键全死，直到重启应用）。
                let stale_remote_event_count = {
                    let mut state = context.snapshot.lock().unwrap();
                    state.phase = RawInputPhase::Awaiting;
                    state.matched_device_count = 0;
                    state.last_error = Some(AWAITING_DEVICE_MESSAGE.to_owned());
                    state.stale_remote_event_count
                };
                // 设备缺失：无论 binding_present 此前是否已为 false，都要把
                // listener_active 同步为 false（2026-12-20：提前 return 会把它
                // 留在上一轮到达的 true，让「HID 在位」状态失真）。
                key_gate::set_listener_active(false);
                if !context.binding_present {
                    // 已经处于等待态：状态已对齐，不重复处理、不重复写日志。
                    return;
                }
                context.binding_present = false;
                context.selected_path.clear();
                // 接口消失：让引擎释放按住状态，避免留下永远等不到配对的按下边沿。
                let _ = context.engine.send(EngineMessage::DeviceRemoved);
                // 带上陈旧报文计数：这是判断"按键失效是接口消失还是报文被路径过滤
                // 丢弃"的关键数字（2026-09-18）。不打印丢失路径（LOGGING.md 隐私红线）。
                crate::ble::gatt_note(format!(
                    "raw_input binding_audit action=unbound reason=device_missing \
                     stale_remote_event_count={stale_remote_event_count}"
                ));
            }
            Err(crate::raw_input::DevicePathError::Ambiguous(count)) => {
                // 多候选且旧绑定已不在其中：不猜，保持现状并报告。
                // 换绑会让按住中的按键丢失释放边沿（粘键），代价高于等下一次审计。
                // 歧义 = 没有唯一绑定：无条件关闭归因来源（即使 binding_present
                // 此前已为 false，也要同步 listener_active，避免残留 true）。
                key_gate::set_listener_active(false);
                if context.binding_present {
                    context.binding_present = false;
                    let stale_remote_event_count =
                        context.snapshot.lock().unwrap().stale_remote_event_count;
                    crate::ble::gatt_note(format!(
                        "raw_input binding_audit action=ambiguous candidate_count={count} \
                         stale_remote_event_count={stale_remote_event_count}"
                    ));
                }
            }
        }
    });
}

fn handle_raw_input(handle: HRAWINPUT) -> Result<(), String> {
    let mut size = 0u32;
    let header_size = size_of::<RAWINPUTHEADER>() as u32;
    let first = unsafe { GetRawInputData(handle, RID_INPUT, None, &mut size, header_size) };
    if first == u32::MAX || size < header_size {
        return Err("GetRawInputData size query failed".to_owned());
    }
    let mut bytes = vec![0u8; size as usize];
    let written = unsafe {
        GetRawInputData(
            handle,
            RID_INPUT,
            Some(bytes.as_mut_ptr().cast()),
            &mut size,
            header_size,
        )
    };
    if written == u32::MAX || written as usize != bytes.len() {
        return Err("GetRawInputData returned an incomplete packet".to_owned());
    }
    let header = unsafe { bytes.as_ptr().cast::<RAWINPUTHEADER>().read_unaligned() };
    // 注入事件（hDevice 为空）不属于任何遥控器设备：静默忽略，
    // 避免把 GetRawInputDeviceInfoW(NULL) 的错误写入诊断快照。
    if header.hDevice.is_invalid() || header.hDevice.0.is_null() {
        return Ok(());
    }
    // 鼠标事件不属于遥控器，直接忽略。
    if header.dwType == RIM_TYPEMOUSE.0 {
        return Ok(());
    }
    let device_path = get_device_name(header.hDevice)?;
    let body = &bytes[header_size as usize..];

    THREAD_CONTEXT.with(|slot| {
        let mut borrowed = slot.borrow_mut();
        let context = borrowed
            .as_mut()
            .ok_or_else(|| "Raw Input listener context is unavailable".to_owned())?;
        let normalized = normalize_device_path(&device_path);
        // 接受判据（2026-10-13 现场，纯逻辑在 `raw_input::report_path_accepted`）：
        // 有目标地址时**只认目标地址**（绑定路径或同地址的其他实例）；多遥控器
        // （2026-12-24）时任一已连接遥控器地址都接受；还没有目标时沿用旧行为
        // （只认绑定路径）。现场教训：只看"报文路径 == 绑定路径"，会在启动抢绑或
        // 换机时把**另一支遥控器**的按键当成本机按键（用户连的是 2 Pro、按 2
        // 却让②步通过了）。
        let targets = crate::remote_target::addresses();
        let accepted = crate::raw_input::report_path_accepted_for_targets(
            &context.selected_path,
            &targets,
            &normalized,
        );
        if !accepted {
            // 绑定失配或"不是当前那一支"：报文可能来自别的设备（物理键盘等），也可能是
            // 遥控器的 HID 接口换了实例而本地绑定还没跟上。只有后者值得计数——它是"绑定失效"
            // 的直接证据，也是把「设备根本没发报文」与「报文被路径过滤丢弃」
            // 区分开的唯一线索（2026-09-18 现场正是无法区分这两者才迟迟定不了位）。
            if crate::raw_input::device_path_matches_xiaomi_remote(&normalized) {
                // 失配报文不进入映射引擎，但仍可作为对应离线设备的真实按键
                // 唤醒信号（另一支在线时，休眠历史遥控器的 HID 节点可能仍在）。
                let wake_address = remote_address_from_path(&normalized);
                let wake_key = wake_address
                    .map(crate::remote_target::address_token)
                    .unwrap_or_else(|| normalized.clone());
                let wake_now = Instant::now();
                if header.dwType == RIM_TYPEKEYBOARD.0 && body.len() >= size_of::<RAWKEYBOARD>() {
                    let keyboard = unsafe { body.as_ptr().cast::<RAWKEYBOARD>().read_unaligned() };
                    let event = RawKeyboardEvent {
                        make_code: keyboard.MakeCode,
                        flags: keyboard.Flags,
                        virtual_key: keyboard.VKey,
                        message: keyboard.Message,
                    };
                    let key_id = (u32::from(event.make_code) << 16) | u32::from(event.virtual_key);
                    track_remote_wake_key(
                        context,
                        wake_address,
                        &wake_key,
                        key_id,
                        event.is_pressed(),
                        wake_now,
                    );
                } else if header.dwType == RIM_TYPEHID.0 {
                    if let Ok(reports) = parse_raw_hid_body(body) {
                        for report in reports {
                            let native_vk = crate::chromecast::native_vk_for_hid_report(report);
                            track_remote_hid_wake(
                                context,
                                wake_address,
                                &wake_key,
                                report,
                                native_vk,
                                wake_now,
                            );
                        }
                    }
                }
                let (count, first) = {
                    let mut state = context.snapshot.lock().unwrap();
                    state.stale_remote_event_count += 1;
                    // 路径失配但确实是遥控器键盘：原生交付仍在发生，D2 安全门
                    // 同样据此让行（归因失败不等于系统没收到键）。
                    if header.dwType == RIM_TYPEKEYBOARD.0 {
                        state.last_keyboard_report_at = Some(Instant::now());
                    }
                    (
                        state.stale_remote_event_count,
                        state.stale_remote_event_count == 1,
                    )
                };
                // 只在第一次失配时写日志（计数的**开始时刻**才是定位线索；
                // 后续每条都写会把诊断日志刷满，而这批报文的真实来源靠计数即可）。
                // 不打印路径：HID 路径含设备实例身份（LOGGING.md 隐私红线）。
                if first {
                    let binding_present = context.binding_present;
                    let phase = context.snapshot.lock().unwrap().phase;
                    // 路径不能进日志；用两个布尔值保留同样的分流能力：
                    // target_known=false 说明还没连任何一支，无法按地址判断；
                    // target_known=true + address_matches_target=false = 报文来自另一支。
                    let addresses = crate::remote_target::addresses();
                    let address_matches_target = crate::remote_target::matches_any(&normalized);
                    crate::ble::gatt_note(format!(
                        "raw_input stale_remote_event first_seen binding_present={binding_present} \
                         phase={phase:?} target_known={} \
                         address_matches_target={address_matches_target} \
                         hint=遥控器仍在发报文但路径与绑定不符（多候选时期最可能），\
                         或绑定被审计清空后报文仍到达",
                        !addresses.is_empty()
                    ));
                }
                let _ = count;
            }
            return Ok(());
        }
        if normalized != context.selected_path {
            // 走的是新增的"目标地址"兜底路径：旧绑定没跟上实例变化，但输入没受影响。
            // 只记第一次（无设备身份、无路径），下一次现场看这条就知道兜底在工作。
            if !TARGET_PATH_ACCEPT_LOGGED.swap(true, Ordering::Relaxed) {
                crate::ble::gatt_note(
                    "raw_input target_path_accept first_seen path_matches_bound=false".to_owned(),
                );
            }
        }
        // 多遥控器（2026-12-24，对齐 Mac「操作实体遥控器时页面自动切到对应设备」）：
        // 报文来自集合里的哪一支，哪一支就成为当前活动设备（界面/按键页跟随），
        // 同时作为按键边沿的设备标识（手势状态按设备隔离）。
        let matched_address = crate::remote_target::activate_matching(&normalized);
        let device = matched_address.map(crate::remote_target::address_token);
        // 离线/暂停设备不在已连接地址集合里：唤醒归因直接从设备路径解析地址。
        let wake_address = matched_address.or_else(|| remote_address_from_path(&normalized));
        let wake_key = wake_address
            .map(crate::remote_target::address_token)
            .unwrap_or_else(|| normalized.clone());
        let is_chromecast_device = matched_address.is_some_and(|address| {
            crate::ble::remote_model_for_address(address) == Some(crate::RemoteModel::Chromecast)
        });
        let now = Instant::now();
        let raw_event_count = {
            let mut state = context.snapshot.lock().unwrap();
            state.raw_event_count += 1;
            if header.dwType == RIM_TYPEKEYBOARD.0 {
                state.record_keyboard_report(device.as_deref(), now);
            }
            state.raw_event_count
        };
        // 报告流活性（2026-11-15）：设备节点在位不代表报告还在到。首条报告或
        // 距上一条 ≥ REPORT_FLOW_LOG_GAP 时落一行，下一次拉日志就能把
        // “用户没按键 / 报告流停了 N 秒后才恢复 / 从来没恢复”分开。
        if let Some(gap_ms) =
            crate::raw_input::report_flow_gap_ms(context.last_report_at, now, REPORT_FLOW_LOG_GAP)
        {
            crate::ble::gatt_note(format!(
                "raw_input report_flow first={} gap_ms={gap_ms} raw_event_count={raw_event_count}",
                gap_ms == 0
            ));
        }
        context.last_report_at = Some(now);

        if header.dwType == RIM_TYPEKEYBOARD.0 {
            if body.len() < size_of::<RAWKEYBOARD>() {
                return Err("RAWKEYBOARD packet is truncated".to_owned());
            }
            let keyboard = unsafe { body.as_ptr().cast::<RAWKEYBOARD>().read_unaligned() };
            let event = RawKeyboardEvent {
                make_code: keyboard.MakeCode,
                flags: keyboard.Flags,
                virtual_key: keyboard.VKey,
                message: keyboard.Message,
            };
            // Raw Input 在同一进程内每种设备类只能注册一个接收窗口；由本
            // 主监听器统一把已归因的小米遥控器语音 F5 转发给抑制器与
            // BLE 立即重连逻辑，避免第二个注册窗口相互覆盖。
            // 任意已归因的遥控器按下沿都刷新「遥控器此刻在工作」证据（2026-12-13：
            // 用户按 OK 键唤醒，提示写的却是「按任意键」）。普通键只在新按下沿
            // 按地址触发唤醒并带冷却，过滤长按 typematic 重复沿。
            if event.is_pressed() {
                crate::key_suppressor::observe_remote_key();
            }
            if event.virtual_key == 0x74 {
                let pressed = event.is_pressed();
                let wake_reconnect = voice_f5_wake_edge(context.remote_voice_f5_pressed, pressed);
                context.remote_voice_f5_pressed = pressed;
                crate::key_suppressor::observe_remote_voice_f5_for(wake_reconnect, wake_address);
            } else {
                let key_id = (u32::from(event.make_code) << 16) | u32::from(event.virtual_key);
                track_remote_wake_key(
                    context,
                    wake_address,
                    &wake_key,
                    key_id,
                    event.is_pressed(),
                    now,
                );
            }
            // 设备已归因的键盘事件交给引擎（additive：普通键的映射投递
            // 只走本通道，钩子不再按 VK 吞键）。
            if let Some(token) = device.as_deref().filter(|_| !is_chromecast_device) {
                if let Some(button) = event.button() {
                    if event.is_pressed() {
                        let repeats = context
                            .xiaomi_keyboard_down
                            .get(token)
                            .and_then(|pressed| pressed.get(&button))
                            .is_some_and(|at| {
                                now.saturating_duration_since(*at) < Duration::from_secs(1)
                            });
                        if repeats {
                            if let Some(pressed) = context
                                .xiaomi_keyboard_down
                                .get_mut(token)
                                .and_then(|pressed| pressed.get_mut(&button))
                            {
                                *pressed = now;
                            }
                        } else {
                            context
                                .xiaomi_keyboard_down
                                .entry(token.to_owned())
                                .or_default()
                                .insert(button, now);
                            crate::raw_input::note_recent_remote_edge(token, button, true, now);
                        }
                    } else {
                        let was_down = context
                            .xiaomi_keyboard_down
                            .get_mut(token)
                            .is_some_and(|pressed| pressed.remove(&button).is_some());
                        if was_down {
                            crate::raw_input::note_recent_remote_edge(token, button, false, now);
                        }
                    }
                }
            }
            match device {
                Some(device) => {
                    let _ = context.engine.send(EngineMessage::KeyboardFrom {
                        device,
                        event,
                        at: now,
                    });
                }
                None => {
                    let _ = context
                        .engine
                        .send(EngineMessage::Keyboard { event, at: now });
                }
            }
        } else if header.dwType == RIM_TYPEHID.0 {
            for report in parse_raw_hid_body(body).map_err(|error| error.to_string())? {
                let native_vk = crate::chromecast::native_vk_for_hid_report(report);
                if let Some(vk) = native_vk {
                    crate::key_gate::arm_chromecast_native(vk);
                }
                track_remote_hid_wake(context, wake_address, &wake_key, report, native_vk, now);
                if is_chromecast_device {
                    // 多 Chromecast：Raw Input 路径自带精确设备地址 token；A3 的
                    // HOGP 报告优先从这里进入按键引擎，ETW 同边沿由共享表吸收。
                    if let Some(token) = device.as_deref() {
                        let tracker = context.cast_keys.entry(token.to_owned()).or_default();
                        let (_, edges) = tracker.edges_for_at(report, now);
                        for edge in edges {
                            if crate::chromecast::recent_etw_cast_edge(
                                edge,
                                Duration::from_millis(300),
                            ) {
                                continue;
                            }
                            crate::chromecast::note_raw_cast_edge(token, edge, now);
                            crate::ble::gatt_note(format!(
                                "cast_key edge button={:?} down={} source=hid",
                                edge.button, edge.is_pressed
                            ));
                            let _ = context.engine.send(EngineMessage::SourceEdgeFrom {
                                source: InputSource::RawInput,
                                device: token.to_owned(),
                                edge,
                                at: now,
                            });
                        }
                    }
                    continue;
                }
                if native_vk.is_some() {
                    continue;
                }
                let usages = decode_report_usages(report).map_err(|error| error.to_string())?;
                if let Some(token) = device.as_deref().filter(|_| !is_chromecast_device) {
                    let previous = context
                        .xiaomi_hid_usages
                        .insert(token.to_owned(), usages.clone())
                        .unwrap_or_default();
                    for usage in previous.difference(&usages) {
                        if let Some(button) = button_for_usage(*usage) {
                            crate::raw_input::note_recent_remote_edge(token, button, false, now);
                        }
                    }
                    for usage in usages.difference(&previous) {
                        if let Some(button) = button_for_usage(*usage) {
                            crate::raw_input::note_recent_remote_edge(token, button, true, now);
                        }
                    }
                }
                match &device {
                    Some(device) => {
                        let _ = context.engine.send(EngineMessage::HidUsagesFrom {
                            device: device.clone(),
                            usages,
                            at: now,
                        });
                    }
                    None => {
                        let _ = context
                            .engine
                            .send(EngineMessage::HidUsages { usages, at: now });
                    }
                }
            }
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawInputScanSignature {
    total_devices: usize,
    keyboard_devices: usize,
    hid_devices: usize,
    name_failures: usize,
    remote_paths: usize,
    matched_paths: usize,
    target_known: bool,
}

/// 一次 Raw Input 设备枚举的只读统计（2026-11-25，issue #104）。
///
/// `matched_device_count=0` 只说明“没有匹配到遥控器 HID”。本统计补上
/// `total_devices` / `hid_devices` / `name_failures` / `remote_paths`，用于区分
/// “系统里一个 HID 都没有”“HID 枚举正常但遥控器接口不在”“遥控器接口在但被
/// 目标地址过滤掉”三种完全不同的现场。只记录数量，不记录路径、名称、VID/PID。
#[derive(Debug)]
struct RawInputDeviceScan {
    total_devices: usize,
    keyboard_devices: usize,
    hid_devices: usize,
    name_failures: usize,
    remote_paths: usize,
    target_known: bool,
    paths: Vec<String>,
}

impl RawInputDeviceScan {
    fn empty() -> Self {
        Self {
            total_devices: 0,
            keyboard_devices: 0,
            hid_devices: 0,
            name_failures: 0,
            remote_paths: 0,
            target_known: !crate::remote_target::addresses().is_empty(),
            paths: Vec::new(),
        }
    }

    fn signature(&self) -> RawInputScanSignature {
        RawInputScanSignature {
            total_devices: self.total_devices,
            keyboard_devices: self.keyboard_devices,
            hid_devices: self.hid_devices,
            name_failures: self.name_failures,
            remote_paths: self.remote_paths,
            matched_paths: self.paths.len(),
            target_known: self.target_known,
        }
    }
}

fn raw_input_scan_note(scan: &RawInputDeviceScan) -> String {
    let reason = if scan.total_devices == 0 {
        "no_devices"
    } else if scan.remote_paths == 0 {
        "no_remote_hid"
    } else if scan.paths.is_empty() && scan.target_known {
        "target_filtered"
    } else if scan.paths.len() > 1 && !scan.target_known {
        "ambiguous"
    } else if scan.paths.len() > 1 {
        // 多遥控器（2026-12-24）：目标地址集合已知时多路候选是正常的（每支一路）。
        "matched_multi"
    } else {
        "matched"
    };
    format!(
        "raw_input scan phase=completed total_devices={} keyboard_devices={} hid_devices={} \
         name_failures={} remote_paths={} matched_device_count={} target_known={} reason={reason}",
        scan.total_devices,
        scan.keyboard_devices,
        scan.hid_devices,
        scan.name_failures,
        scan.remote_paths,
        scan.paths.len(),
        if scan.target_known { "yes" } else { "no" }
    )
}

/// 只在枚举签名变化时落一行，避免 10 秒一次的审计刷屏（LOGGING.md）。
fn log_scan_if_changed(context: &mut ListenerContext, scan: &RawInputDeviceScan) -> bool {
    let signature = scan.signature();
    if context.last_scan == Some(signature) {
        return false;
    }
    context.last_scan = Some(signature);
    crate::ble::gatt_note(raw_input_scan_note(scan));
    true
}

fn scan_raw_input_devices() -> Result<RawInputDeviceScan, String> {
    let mut count = 0u32;
    let list_size = size_of::<RAWINPUTDEVICELIST>() as u32;
    let first = unsafe { GetRawInputDeviceList(None, &mut count, list_size) };
    if first == u32::MAX {
        return Err("GetRawInputDeviceList size query failed".to_owned());
    }
    if count == 0 {
        return Ok(RawInputDeviceScan::empty());
    }
    let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
    let written =
        unsafe { GetRawInputDeviceList(Some(devices.as_mut_ptr()), &mut count, list_size) };
    if written == u32::MAX {
        return Err("GetRawInputDeviceList enumeration failed".to_owned());
    }

    let mut total_devices = 0usize;
    let mut keyboard_devices = 0usize;
    let mut hid_devices = 0usize;
    let mut name_failures = 0usize;
    let mut remote_paths = Vec::new();
    for device in devices.into_iter().take(written as usize) {
        total_devices += 1;
        if device.dwType == RIM_TYPEKEYBOARD {
            keyboard_devices += 1;
        } else if device.dwType == RIM_TYPEHID {
            hid_devices += 1;
        } else {
            continue;
        }
        match get_device_name(device.hDevice) {
            Ok(path) => {
                if crate::raw_input::device_path_matches_xiaomi_remote(&path) {
                    remote_paths.push(path);
                }
            }
            Err(_) => name_failures += 1,
        }
    }
    // 两台同型号遥控器同时在线时按「应用正在用的那支」收窄候选（2026-10-13）；
    // 多遥控器（2026-12-24）按**全部已连接遥控器地址**收窄，多支同时在用时
    // 各保留一路候选。地址未知时这一行是恒等变换（行为与过去完全一致）。
    let targets = crate::remote_target::addresses();
    let target_known = !targets.is_empty();
    let paths = crate::raw_input::filter_paths_for_targets(&remote_paths, &targets);
    let remote_paths = remote_paths.len();
    Ok(RawInputDeviceScan {
        total_devices,
        keyboard_devices,
        hid_devices,
        name_failures,
        remote_paths,
        target_known,
        paths,
    })
}

fn get_device_name(device: windows::Win32::Foundation::HANDLE) -> Result<String, String> {
    let mut characters = 0u32;
    let first =
        unsafe { GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, None, &mut characters) };
    if first == u32::MAX || characters == 0 {
        return Err("GetRawInputDeviceInfoW size query failed".to_owned());
    }
    let mut buffer = vec![0u16; characters as usize];
    let written = unsafe {
        GetRawInputDeviceInfoW(
            Some(device),
            RIDI_DEVICENAME,
            Some(buffer.as_mut_ptr().cast()),
            &mut characters,
        )
    };
    if written == u32::MAX {
        return Err("GetRawInputDeviceInfoW name query failed".to_owned());
    }
    let length = buffer
        .iter()
        .position(|character| *character == 0)
        .unwrap_or(buffer.len());
    Ok(String::from_utf16_lossy(&buffer[..length]))
}

fn record_failure(snapshot: &Arc<Mutex<RawInputSnapshot>>, error: String) {
    let mut state = snapshot.lock().unwrap();
    state.phase = RawInputPhase::Failed;
    state.last_error = Some(error);
}

#[cfg(test)]
mod tests {
    use super::{
        raw_input_scan_note, select_listener_path, voice_f5_wake_edge, RawInputDeviceScan,
    };

    fn scan(
        total_devices: usize,
        keyboard_devices: usize,
        hid_devices: usize,
        name_failures: usize,
        remote_paths: usize,
        matched_paths: usize,
        target_known: bool,
    ) -> RawInputDeviceScan {
        RawInputDeviceScan {
            total_devices,
            keyboard_devices,
            hid_devices,
            name_failures,
            remote_paths,
            target_known,
            paths: vec!["private-device-path".to_owned(); matched_paths],
        }
    }

    #[test]
    fn scan_note_distinguishes_absent_hid_from_filtered_target() {
        let no_hid = raw_input_scan_note(&scan(4, 2, 1, 0, 0, 0, false));
        assert!(
            no_hid.starts_with("raw_input scan phase=completed"),
            "{no_hid}"
        );
        assert!(no_hid.contains("total_devices=4"), "{no_hid}");
        assert!(no_hid.contains("keyboard_devices=2"), "{no_hid}");
        assert!(no_hid.contains("hid_devices=1"), "{no_hid}");
        assert!(no_hid.contains("remote_paths=0"), "{no_hid}");
        assert!(no_hid.contains("matched_device_count=0"), "{no_hid}");
        assert!(no_hid.contains("target_known=no"), "{no_hid}");
        assert!(no_hid.contains("reason=no_remote_hid"), "{no_hid}");

        let filtered = raw_input_scan_note(&scan(4, 1, 2, 0, 1, 0, true));
        assert!(filtered.contains("target_known=yes"), "{filtered}");
        assert!(filtered.contains("reason=target_filtered"), "{filtered}");

        let empty = raw_input_scan_note(&scan(0, 0, 0, 0, 0, 0, false));
        assert!(empty.contains("reason=no_devices"), "{empty}");

        let matched = raw_input_scan_note(&scan(3, 1, 2, 0, 1, 1, true));
        assert!(matched.contains("reason=matched"), "{matched}");

        let ambiguous = raw_input_scan_note(&scan(3, 1, 2, 0, 2, 2, false));
        assert!(ambiguous.contains("reason=ambiguous"), "{ambiguous}");

        // 多遥控器（2026-12-24）：目标地址已知时多路候选 = 多支各一路，不是歧义。
        let matched_multi = raw_input_scan_note(&scan(3, 1, 2, 0, 2, 2, true));
        assert!(
            matched_multi.contains("reason=matched_multi"),
            "{matched_multi}"
        );
    }

    #[test]
    fn scan_note_never_leaks_device_paths() {
        let note = raw_input_scan_note(&scan(2, 1, 1, 1, 1, 1, true));
        assert!(!note.contains("private-device-path"), "{note}");
        assert!(!note.contains("vid_"), "{note}");
        assert!(!note.contains("pid_"), "{note}");
    }

    #[test]
    fn voice_f5_wakes_reconnect_once_per_physical_hold() {
        assert!(voice_f5_wake_edge(false, true));
        assert!(!voice_f5_wake_edge(true, true));
        assert!(!voice_f5_wake_edge(true, false));
        assert!(voice_f5_wake_edge(false, true));
    }

    /// 多遥控器（2026-12-24）：目标地址已知时，过滤后的多路候选不是歧义——
    /// 优先沿用旧绑定、否则取第一路；地址未知时保持旧的 fail-closed。
    #[test]
    fn select_listener_path_handles_multi_target_and_legacy_modes() {
        let first = r"\\?\hid#vid_2717&pid_32b8#one".to_owned();
        let second = r"\\?\hid#vid_2717&pid_32b8#two".to_owned();
        let paths = vec![first.clone(), second.clone()];

        assert_eq!(
            select_listener_path(&paths, &first, true),
            Ok(first.clone())
        );
        assert_eq!(
            select_listener_path(&paths, &second.to_uppercase(), true),
            Ok(second.clone())
        );
        // 旧绑定不在候选里：取第一路，不判失败（多支遥控器都算有效来源）。
        assert_eq!(
            select_listener_path(&paths, r"\\?\hid#vid_2717&pid_32b8#gone", true),
            Ok(first.clone())
        );
        assert!(select_listener_path(&[], "whatever", true).is_err());

        // 地址未知（单设备旧语义）：多候选仍然 fail-closed，单候选正常。
        assert_eq!(
            select_listener_path(&paths, "", false),
            Err(crate::raw_input::DevicePathError::Ambiguous(2))
        );
        assert_eq!(
            select_listener_path(&paths[..1], "", false),
            Ok(first.clone())
        );
    }
}
