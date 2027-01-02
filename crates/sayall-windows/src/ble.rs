use crate::{
    audio::AudioRuntime,
    chromecast_voice::{
        ChromecastOpenWriteOutcome, ChromecastStartOutcome, ChromecastStopOutcome,
        ChromecastTimerAction, ChromecastVoiceRuntime,
    },
    disconnect_loop::{DisconnectCause, DisconnectLoopDetector, LoopReport},
    power::PowerNotifications,
    reconnect::{ReconnectBackoff, RecoveryBudget},
    remote_model_from_model_number, remote_model_from_name,
    send_input::{KeyChord, KeyCode},
    send_input_windows::SendInputRuntime,
    typeless_tap::{
        TypelessTap, TypelessTapPhase, TypelessTapStage, TypelessTapStep, TYPELESS_TAP_HOLD,
    },
    ConnectionPhase, ConnectionSnapshot, PlatformError, RemoteModel, UsageCounters,
    VoiceAudioHealth,
};
use sayall_core::settings::{ChromecastVoiceMode, VoiceInputTool};
use sayall_core::{AtvvCommand, AtvvVoicePipeline, PipelineOutput, VoiceSessionState};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering},
    mpsc::{self, Receiver, Sender},
    Arc, Mutex, MutexGuard, OnceLock,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{Interface, GUID, HSTRING, PCWSTR};
use windows::Devices::Bluetooth::GenericAttributeProfile::{
    GattCharacteristic, GattCharacteristicProperties,
    GattClientCharacteristicConfigurationDescriptorValue, GattCommunicationStatus,
    GattDeviceService, GattSession, GattSessionStatusChangedEventArgs, GattValueChangedEventArgs,
    GattWriteOption,
};
use windows::Devices::Bluetooth::{
    BluetoothAdapter, BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice,
    BluetoothLEPreferredConnectionParameters, BluetoothLEPreferredConnectionParametersRequest,
};
use windows::Devices::Enumeration::{DeviceAccessStatus, DeviceInformation};
use windows::Devices::Radios::RadioState;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Storage::Streams::{DataReader, DataWriter, IBuffer};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_NORMAL, CR_BUFFER_SMALL,
    CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_EnumeratorName, DEVPKEY_Device_PowerData, DEVPROPTYPE, DEVPROP_TYPE_BINARY,
    DEVPROP_TYPE_STRING,
};
use windows::Win32::Foundation::DEVPROPKEY;
use windows::Win32::System::Power::CM_POWER_DATA;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_future::{AsyncOperationCompletedHandler, AsyncStatus, IAsyncOperation};

mod advertisement_probe;
mod gatt_discovery;

const SERVICE_UUID: GUID = GUID::from_u128(0xab5e00015a214f05bc7daf01f617b664);
const TRANSMIT_UUID: GUID = GUID::from_u128(0xab5e00025a214f05bc7daf01f617b664);
const AUDIO_UUID: GUID = GUID::from_u128(0xab5e00035a214f05bc7daf01f617b664);
const CONTROL_UUID: GUID = GUID::from_u128(0xab5e00045a214f05bc7daf01f617b664);
const DEVICE_INFORMATION_SERVICE_UUID: GUID = GUID::from_u128(0x0000180a00001000800000805f9b34fb);
const MODEL_NUMBER_UUID: GUID = GUID::from_u128(0x00002a2400001000800000805f9b34fb);
/// 标准 Battery Service（0x180F）与 Battery Level（0x2A19）。真机证据：RC003
/// 0x2A19 props=read|notify，订阅后 0.5s 内即推送当前电量
/// （hardware/RC003/evidence/gatt-probe-listen1.log）。
const BATTERY_SERVICE_UUID: GUID = GUID::from_u128(0x0000180f00001000800000805f9b34fb);
const BATTERY_LEVEL_UUID: GUID = GUID::from_u128(0x00002a1900001000800000805f9b34fb);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CAPABILITIES_TIMEOUT: Duration = Duration::from_secs(10);
const ADAPTER_QUERY_TIMEOUT: Duration = Duration::from_secs(2);
/// 连续失败后的空口探测节流：第 1 次失败（约 10 秒）就做第一次结论，
/// 之后每 10 次做一次。只读探测；不改变重连/GATT 决策。
///
/// 2026-12-11 现场把首次探测从第 5 次（约 102 秒）提前到第 1 次：那次链路在
/// 「按一下任意键」提示出现 6 秒后就建立了，用户在此之前 100 秒没有任何
/// 可执行信息。首次连接（attempt 0）仍不探测——不给正常首连凭空加 2.5 秒扫描。
const ADVERTISEMENT_PROBE_FIRST_ATTEMPT: u32 = 1;
const ADVERTISEMENT_PROBE_INTERVAL: u32 = 10;
/// WinRT 异步操作的硬上限（2026-10-21 现场）：旧的半死链路上
/// `BluetoothLEDevice` 已经拿到、`Name()` 也能读，但随后的 GATT 查询
/// 永不返回，工作线程被 `block_on` 永久占住——UI 一直停在「正在连接遥控器」，
/// 自愈逻辑也没有机会执行。所有连接关键路径的 WinRT 异步调用都必须有界。
const DEVICE_CREATE_TIMEOUT: Duration = Duration::from_secs(10);
const GATT_ASYNC_TIMEOUT: Duration = Duration::from_secs(5);
/// 服务/特征发现的上限。Windows 对不可达 BLE 设备的 GATT 连接尝试要等
/// **约 7.7 秒**才由系统自己放弃（2026-09-22 实测 7689/7697/7698 ms，见
/// `docs/plan/2026-09-22-atvv-connection-fix-priority.md` P0-3）。5 秒超时
/// 会在系统放弃前 `Cancel`，把未完成的系统队列项留给紧接着的重连；
/// 2026-11-01 用户日志里每次重连都先耗 5 秒再失败，随后快速
/// `gatt_unreachable`。10 秒覆盖系统自身的失败窗口，同时仍能兜住
/// 2026-10-21 那种永不返回的调用。
const GATT_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);
/// 包在可放弃线程之外的 GATT 调用安全余量（issue #618）。
///
/// `wait_async` 的上限只兜住「异步操作一直不完成」，兜不住同步启动调用或
/// 超时后的 `Cancel()` 自己长时间阻塞；外层等待比内部超时多留这段余量，
/// 让正常超时先按既有语义返回，只有真的卡死才由外层放弃线程。
const GATT_CALL_GUARD_GRACE: Duration = Duration::from_secs(3);
/// 连接成功后就绪，电量订阅与型号枚举延后这么久再执行（2026-12-13）。
///
/// 这两项各带一次「新特征/新服务的首次 ATT 交互」，冷链路实测约 0.6 s + 0.1 s；
/// 放在握手关键路径上会直接推迟界面「就绪」。延后到就绪之后再补：
/// 电量与型号都是展示信息，晚一秒显示不可见；这段时间也让 capabilities
/// 交换先完成，避免和语音首包抢 ATT 队列。
const ENRICHMENT_DELAY: Duration = Duration::from_millis(500);
const RECONNECT_BASE_DELAY: Duration = Duration::from_secs(2);
const RECONNECT_MAX_DELAY: Duration = Duration::from_secs(30);
/// 自动恢复预算（对齐 Mac）：每设备每个 60 秒窗口最多 3 次握手，耗尽后暂停；
/// 真实按键/HID 出现/手动连接可重新开启一个有限窗口。
const AUTO_RECOVERY_WINDOW: Duration = Duration::from_secs(60);
const AUTO_RECOVERY_MAX_ATTEMPTS: u32 = 3;
const AUTO_RECOVERY_ASSIST_COOLDOWN: Duration = Duration::from_secs(5);
/// 当前活动设备离线后等待重连的宽限期；到期仍离线则回退到在线设备。
const ACTIVE_OFFLINE_FALLBACK_GRACE: Duration = Duration::from_secs(5);
/// 已确认「无线电正常、遥控器不在广播」时的退避上限（2026-12-11 现场）。
///
/// 遥控器睡了一夜、只在按键瞬间醒一下时，失败与链路/驱动无关，唯一变量是
/// 用户何时按键；此时 30 秒空档占掉了 131 秒恢复时间里的大部分，而第 6 轮能
/// 成功只是因为它恰好与按键重叠。压到 3 秒后连接请求近乎常开：每轮 7.8 秒
/// 开门 + 3 秒关门，按一次键就能撞上，同时仍留出等待、不退化成忙循环。
const RECONNECT_ABSENT_MAX_DELAY: Duration = Duration::from_secs(3);
/// 提前重连的安静窗下限（2026-10-13，issue #206 第三轮报障人真机实测）：
/// 失败尝试**本身**会引发一条新的 HID arrival（`device_arrived`），而 arrival
/// 每次都会清零退避——不加下限时两者互相喂养，形成 ~2 次/秒、18 分钟 2317 次
/// 的重试风暴。取基础退避值：提前可以，但不得比基础节奏更快。
const PROMOTION_QUIET_WINDOW: Duration = RECONNECT_BASE_DELAY;
/// 失败后判定「用户刚按过遥控器」的窗口（2026-12-13，对齐 macOS 的「用户在场再试一次」）。
///
/// 一轮盲开门的实测成本约 12 秒（0.9s 扫描 + 8.7s 开门超时 + 退避）；用户的按键若
/// 正好落在开门期，就要白等一整轮。失败时刻距离那次按键可能已过去 8 秒以上，
/// 所以窗口必须覆盖一整轮，取 15 秒。
const KEY_ACTIVITY_RETRY_WINDOW: Duration = Duration::from_secs(15);
/// 命中按键活动时的重试延迟：只把下一轮提前，不推进退避、不计一次失败。
const PROMPT_RETRY_DELAY: Duration = Duration::from_millis(300);
/// 「遥控器此刻确实在工作」的按键活动窗口（2026-12-13 起任意按键都算）。
const REMOTE_ACTIVITY_WINDOW: Duration = Duration::from_secs(3);

/// 最近 `window` 内是否见过遥控器真实按键（任意键，含语音键）。
fn remote_activity_within(window: Duration) -> bool {
    crate::key_suppressor::remote_voice_activity_within(window)
        || crate::key_suppressor::remote_key_activity_within(window)
}

/// 一次失败之后走哪条后续路径（纯判定，单测覆盖）。
///
/// `PromptRetry` 优先于缺席门：真实按键说明遥控器刚醒、链路很可能已就绪，
/// 这时再按缺席态的节奏等没有收益。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureFollowUp {
    /// 15 秒内见过遥控器按键：立即重试，不改失败计数与退避序列。
    PromptRetry,
    /// 扫描门跳过的缺席轮：连续短扫描。
    AbsentScan,
    /// 其余失败：按退避排下一轮。
    Backoff,
}

fn failure_follow_up(key_activity: bool, gate_skipped: bool) -> FailureFollowUp {
    if key_activity {
        FailureFollowUp::PromptRetry
    } else if gate_skipped {
        FailureFollowUp::AbsentScan
    } else {
        FailureFollowUp::Backoff
    }
}
/// ATVV 麦克风会话延长节拍：遥控器固件对未续期的会话只推约 5-6 秒音频
/// （2026-09-04 RC003 实测：两次长按 12.95s/8.32s 各只解码 ~5.7s，
/// 恰为免费窗口；RC001 短按从不触窗）。宿主须周期发送 MIC_EXTEND(0x0E)
/// 续期，2.5s 间隔留足余量。
const MICROPHONE_EXTEND_INTERVAL: Duration = Duration::from_millis(2500);
/// 语音流静默上限（2026-10-21 真机卡死事故）：ATVV 在按住期间持续推流，
/// 即使不说话也有编码帧；若超过该时长一帧都没有，说明松手通知（`00`）
/// 丢失或链路已半死。此时必须主动收尾并释放「按住说话」快捷键，
/// 否则 UI 会永久停在「正在接收语音」，修饰键也会一直粘住。
///
/// 取 8 秒而不是 5 秒：覆盖冷启动后首个音频帧到达较慢的现场，同时仍能在
/// 用户明显感到“卡住”之前释放键盘。正常会话的首帧在 1 秒内到达。
const VOICE_AUDIO_STALL_TIMEOUT: Duration = Duration::from_secs(8);
/// Chromecast 语音流已开始推流后的静默上限：遥控器停流但 `AUDIO_STOP(00 02)`
/// 通知丢失时（新款 A3 2.0.49 真机 08:20:30 / 08:22:12 两次只停音频不发停止包），
/// 1 秒无音频即收尾，避免语音条停在界面上逼用户反复按语音键。
const CHROMECAST_VOICE_SILENCE_STALL_TIMEOUT: Duration = Duration::from_millis(1000);
/// Chromecast 冷启动后到首帧音频的宽限（独立于上面的静默上限，避免开流慢误杀）。
const CHROMECAST_VOICE_START_STALL_TIMEOUT: Duration = Duration::from_millis(1800);
/// Chromecast 点按锁存等待期宽限：旧款 A3 松键后要先经约 1.3 秒的
/// `MIC_OPEN` 锁存协商才恢复音频（2.0.49 实测 `[04 03 02 56]` 在首按后 1.34s
/// 到达）；期间只有零散物理流帧，不能按普通静默 1 秒超时误杀。
const CHROMECAST_VOICE_LATCH_STALL_TIMEOUT: Duration = Duration::from_millis(2000);
/// 旧款 A3 默认链路 `10/79/1000`（latency_events=79），松键后 `MIC_OPEN` 要等
/// 约 1.0–1.2 秒；新款 A3 `16/10/1000`、A0 `10/49/500`、小米 RC003 不在范围内。
/// 仅对达到该阈值的 Chromecast 点按会话试验“按下即预写 MIC_OPEN”。
const PRESS_PREOPEN_MIN_LATENCY_EVENTS: u16 = 60;

fn connection_latency_events(device: &BluetoothLEDevice) -> Option<u16> {
    match read_connection_parameters(device) {
        ConnectionParametersObservation::Observed { latency_events, .. } => Some(latency_events),
        _ => None,
    }
}

fn press_preopen_eligible(
    model: RemoteModel,
    mode: ChromecastVoiceMode,
    latency_events: Option<u16>,
) -> bool {
    model == RemoteModel::Chromecast
        && mode == ChromecastVoiceMode::Toggle
        && latency_events.is_some_and(|latency| latency >= PRESS_PREOPEN_MIN_LATENCY_EVENTS)
}

fn voice_audio_stall_timeout(
    model: Option<RemoteModel>,
    has_audio: bool,
    chromecast_latch_pending: bool,
) -> Duration {
    if model == Some(RemoteModel::Chromecast) {
        if chromecast_latch_pending {
            CHROMECAST_VOICE_LATCH_STALL_TIMEOUT
        } else if has_audio {
            CHROMECAST_VOICE_SILENCE_STALL_TIMEOUT
        } else {
            CHROMECAST_VOICE_START_STALL_TIMEOUT
        }
    } else {
        VOICE_AUDIO_STALL_TIMEOUT
    }
}
/// 本次按下将走的注入路径（与下方 `chord_press` 分支条件严格同源；供日志与单测，
/// 避免日志判据与分支判据各写一遍后漂移）。
fn press_path(has_hotkey: bool) -> &'static str {
    if has_hotkey {
        "send_input"
    } else {
        "none"
    }
}

/// 等待输入法打开录音会话的响应预算。
///
/// 2026-12-25 issue #634：微信输入法暖态约 15–20ms 打开录音，但闲置数秒后的
/// 冷态首按实测约 700ms 才出现活跃录音会话。原先 150ms 按暖态实测 2ms 设定，
/// 会把冷态误判为“不响应”，在一次长按中途释放 SendInput 和弦并用服务虚拟键盘
/// 重按。放宽到覆盖冷态启动；响应出现即提前返回，不拖慢暖态。
pub(crate) const IME_CAPTURE_PROBE_TIMEOUT: std::time::Duration =
    std::time::Duration::from_millis(1200);

/// 按住说话和弦由 SYSTEM 服务虚拟键盘承担的判定（纯函数，单测覆盖）：
/// - 管理员窗口前台：medium 的 SendInput 会被 UIPI 静默丢弃，必须升级；
/// - 和弦必须可由服务 profile 提交；服务未连接或同级前台维持 SendInput。
pub(crate) fn voice_hold_via_service(
    hotkey: Option<&KeyChord>,
    target_integrity: &str,
    gate_alive: bool,
) -> bool {
    hotkey.is_some_and(crate::service_inject::chord_supported)
        && crate::service_inject::should_escalate(target_integrity, gate_alive)
}

/// 其他工具自定义组合键在普通前台先走 SendInput；只有观察到输入法
/// 打开录音会话才保持该路径（可保留实时转写），否则回退服务虚拟键盘。
pub(crate) fn voice_capture_probe_needed(
    tool: Option<VoiceInputTool>,
    hotkey: Option<&KeyChord>,
    target_integrity: &str,
    gate_alive: bool,
    service_ready: bool,
) -> bool {
    matches!(tool, Some(VoiceInputTool::Other))
        && hotkey.is_some_and(crate::service_inject::chord_supported)
        && service_ready
        && !crate::service_inject::should_escalate(target_integrity, gate_alive)
}

pub(crate) fn chord_token(chord: &KeyChord) -> String {
    chord
        .keys
        .iter()
        .map(|key| format!("{key:?}"))
        .collect::<Vec<_>>()
        .join("+")
}

/// 实体遥控器「设备级语音」配置：其他工具 + 单 Alt（左/右）。返回应由虚拟键盘
/// 发出的 HID usage（0x00E2 = 左 Alt，0x00E6 = 右 Alt）。
pub(crate) fn custom_alt_usage(
    tool: Option<VoiceInputTool>,
    hotkey: Option<&KeyChord>,
) -> Option<u16> {
    if !matches!(tool, Some(VoiceInputTool::Other)) {
        return None;
    }
    let chord = hotkey?;
    if chord.keys.len() != 1 {
        return None;
    }
    match chord.keys[0].hid_usage()? {
        0x00E2 | 0x00E6 => chord.keys[0].hid_usage(),
        _ => None,
    }
}

pub(crate) fn physical_voice_path(
    tool: Option<VoiceInputTool>,
    hotkey: Option<&KeyChord>,
    broker_ready: bool,
) -> Option<u16> {
    if broker_ready {
        custom_alt_usage(tool, hotkey)
    } else {
        None
    }
}

/// 虚拟键盘按住释放后的解粘保险目标：设备级单 Alt（broker）或按住的任意和弦（服务）。
enum VirtualHoldUnstick {
    Alt { usage: u16, epoch: u64 },
    Chord { chord: KeyChord, epoch: u64 },
}

impl VirtualHoldUnstick {
    fn source_label(&self) -> &'static str {
        match self {
            Self::Alt { .. } => "broker_alt",
            Self::Chord { .. } => "service_hold",
        }
    }
}

/// 虚拟键盘按住的手势：关联解粘保险参数与释放后的 Alt 菜单取消键。
struct VoiceVirtualHold {
    hold: Box<dyn crate::phone_voice::VirtualHidHold>,
    unstick: VirtualHoldUnstick,
    cancel_key: Option<KeyCode>,
}

/// 通过 SendInput 按住的说话和弦：同时记住释放后是否补点另一侧 Alt。
#[derive(Debug, Clone)]
struct HeldVoiceHotkey {
    chord: KeyChord,
    cancel_key: Option<KeyCode>,
}

/// 每次成功按下设备级 Alt 递增；释放后的保险只在"没有更新一代按下"时补发 UP，
/// 避免把新会话自己的 Alt 放掉（`press_replaces_hold` 场景）。
static BROKER_ALT_EPOCH: AtomicU64 = AtomicU64::new(0);

/// 设备级虚拟键盘当前是否由语音会话持有（卡键观测据此区分"语音长按"与"残留按键"）。
static VOICE_VIRTUAL_HOLD_ACTIVE: AtomicBool = AtomicBool::new(false);

/// 卡键观测用：语音会话是否正持有设备级虚拟键盘（Alt 或服务和弦）。
pub(crate) fn voice_virtual_hold_active() -> bool {
    VOICE_VIRTUAL_HOLD_ACTIVE.load(Ordering::Relaxed)
}

/// 设备级 Alt 的 usage → 具体 VK（左/右分开，不能用通用 VK_MENU 判断）。
fn alt_vk_for_usage(
    usage: u16,
) -> Option<windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LMENU, VK_RMENU};
    match usage {
        0x00E2 => Some(VK_LMENU),
        0x00E6 => Some(VK_RMENU),
        _ => None,
    }
}

fn alt_key_label(usage: u16) -> &'static str {
    if usage == 0x00E6 {
        "right_alt"
    } else {
        "left_alt"
    }
}

/// 解粘保险放行判定（纯函数，单测覆盖）：只有"刚释放的是最新一代按下"才补发。
fn alt_release_insurance_allowed(captured_epoch: u64, current_epoch: u64) -> bool {
    captured_epoch == current_epoch
}

fn alt_key_down_now(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

fn send_alt_key_up(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY,
    };
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk.0),
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// 解粘保险（2026-12-14 客户现场：设备级右 Alt 的 UP 未到达系统，之后所有
/// 键盘字母都变成 Alt 组合——按 A 触发微信截图）。
///
/// 只在我们刚刚释放过同一代设备级 Alt、且系统仍认为该键按下时补发一次 UP。
/// 给设备端 UP 留一个短到达窗口，正常路径零动作、零日志噪音。若用户恰好
/// 物理按住 Alt，补发的 UP 会提前结束那次按住——概率极低且释放幂等，
/// 与 F5 解粘保险同一取舍。
fn insure_broker_alt_released(usage: u16, epoch: u64, source: &'static str) {
    let Some(vk) = alt_vk_for_usage(usage) else {
        return;
    };
    thread::sleep(Duration::from_millis(80));
    if !alt_release_insurance_allowed(epoch, BROKER_ALT_EPOCH.load(Ordering::SeqCst)) {
        return;
    }
    if !alt_key_down_now(vk) {
        return;
    }
    let sent = send_alt_key_up(vk);
    gatt_note(format!(
        "stuck_modifier source=broker_alt key={} action=release_insurance sent={} reason={source} epoch={epoch}",
        alt_key_label(usage),
        sent as u8
    ));
}

/// 语音快捷键含 Alt 时，按下期间会让前台 Chromium/WebView2（无线麦自身测试框）
/// 进入 Alt 菜单模式：释放后 Ctrl+V / Ctrl+A / Shift+Insert 等编辑加速键会被
/// 吞掉，直到点击页面或再按一次 Alt（2026-12-22 现场：Vokie 在测试框不上屏、
/// Qoder 正常）。释放后若前台仍是本应用，轻点一次**不在快捷键中的另一侧 Alt**
/// 退出该模式。
///
/// 不能用 Esc：Vokie 在松键后等待云端识别终态期间会把 Esc 注册为「取消转写」
/// 全局键（key-monitor `kind: 'voiceCancel', combo: 'Escape'`），注入的 Esc 会
/// 取消转写并弹出「转写已取消」（2026-12-22 07:49/07:54 现场）。
pub(crate) fn alt_menu_cancel_key(chord: &KeyChord) -> Option<KeyCode> {
    let has_alt = chord
        .keys
        .iter()
        .any(|key| matches!(key, KeyCode::Alt | KeyCode::LeftAlt | KeyCode::RightAlt));
    if !has_alt {
        return None;
    }
    let has_left = chord.keys.contains(&KeyCode::LeftAlt);
    let has_right = chord.keys.contains(&KeyCode::RightAlt);
    if has_left && !has_right {
        Some(KeyCode::RightAlt)
    } else {
        Some(KeyCode::LeftAlt)
    }
}

/// 语音键释放后是否要补点另一侧 Alt，退出前台 WebView2 的 Alt 菜单模式。
///
/// 「语音输入工具」（Other）是输入法语音入口（豆包输入法 / 微信输入法等）：
/// 这类工具通常在全局快捷键钩子里消费触发键，前台 WebView2 根本不会进入
/// Alt 菜单模式；释放后再点另一侧 Alt 反而会把测试框切进菜单模式，并打断
/// 输入法正在进行的 TSF composition/提交，留下下划线预编辑、吞掉后续 Ctrl+V
/// （2026-12-22 虚拟 HID + TTS 复现）。因此 Other 的任意快捷键（单侧 Alt 或
/// 自定义含 Alt 和弦）都不补点。
/// Vokie / Typeless 等独立语音工具不消费 Alt，含 Alt 的和弦（如右 Alt + V）
/// 仍按旧规则取快捷键不含的另一侧 Alt。
pub(crate) fn voice_hold_cancel_key(
    tool: Option<VoiceInputTool>,
    chord: &KeyChord,
) -> Option<KeyCode> {
    match tool {
        Some(VoiceInputTool::Other) => None,
        _ => alt_menu_cancel_key(chord),
    }
}

fn should_cancel_own_webview_alt_menu_mode(
    cancel_key: Option<KeyCode>,
    foreground_is_self: bool,
) -> bool {
    cancel_key.is_some() && foreground_is_self
}

fn cancel_alt_key_label(key: KeyCode) -> &'static str {
    if key == KeyCode::RightAlt {
        "right_alt"
    } else {
        "left_alt"
    }
}

pub(crate) fn cancel_own_webview_alt_menu_mode(
    send_input: &SendInputRuntime,
    cancel_key: Option<KeyCode>,
    foreground_is_self: bool,
    source: &'static str,
) {
    if !should_cancel_own_webview_alt_menu_mode(cancel_key, foreground_is_self) {
        return;
    }
    let Some(key) = cancel_key else {
        return;
    };
    let tap = KeyChord { keys: vec![key] };
    let result = send_input.tap(tap);
    gatt_note(format!(
        "voice_alt_menu_cancel result={} source={source} key={} reason=own_webview_alt_menu_mode",
        if result.is_ok() { "ok" } else { "err" },
        cancel_alt_key_label(key)
    ));
}

/// 释放虚拟键盘按住（异步：hold 的释放会 join 中继线程，链路异常时
/// 最长等一个 echo 超时；BLE 工作线程不能被它卡住）。进程被杀时由服务端
/// 看门狗（keepalive 超时/断链）兜底释放。释放收尾后做一次解粘保险。
fn release_virtual_hid_hold_async(held: &mut Option<VoiceVirtualHold>, source: &'static str) {
    let Some(held) = held.take() else {
        return;
    };
    VOICE_VIRTUAL_HOLD_ACTIVE.store(false, Ordering::Relaxed);
    let VoiceVirtualHold {
        hold,
        unstick,
        cancel_key,
    } = held;
    let label = unstick.source_label();
    // 按住型和弦的代次在释放瞬间同步消费（必须早于下一次按下 begin_hold）。
    let chord_epoch = match &unstick {
        VirtualHoldUnstick::Chord { epoch, .. } => {
            Some(crate::modifier_insurance::end_hold().unwrap_or(*epoch))
        }
        VirtualHoldUnstick::Alt { .. } => None,
    };
    let _ = thread::Builder::new()
        .name("voice-virtual-hold-release".into())
        .spawn(move || {
            match hold.release() {
                Ok(()) => gatt_note(format!(
                    "chord_release result=ok source={label} reason={source}"
                )),
                Err(error) => gatt_note(format!(
                    "chord_release result=err source={label} reason={source} error={error}"
                )),
            }
            match unstick {
                VirtualHoldUnstick::Alt { usage, epoch } => {
                    insure_broker_alt_released(usage, epoch, source);
                }
                VirtualHoldUnstick::Chord { chord, .. } => {
                    if let Some(epoch) = chord_epoch {
                        crate::modifier_insurance::insure_hold_released_async(
                            &chord,
                            epoch,
                            "voice_chord_service",
                        );
                    }
                }
            }
            if cancel_key.is_some() && crate::ime::foreground_is_self() {
                let runtime = SendInputRuntime::new();
                cancel_own_webview_alt_menu_mode(&runtime, cancel_key, true, label);
            }
        });
}

/// 「按下生效判定」的检查延迟（毫秒）。
///
/// 证据在本地环路即时产生：这个延迟只留足"应用先看到按下、帧结果随后到"的
/// 竞态余量；再长只会推迟判据可见性。
/// ATVV 满速音频的样本率（与 `AtvvCapabilities` 的 codec 0x02 一致）。
const VOICE_EXPECTED_SAMPLE_RATE_HZ: u32 = 16_000;
/// 低于该样本率即视为音频不完整（约为满速的 3/4）。
///
/// 2026-10-24 现场：正常会话 14,900–15,800 /s，蓝牙共存时 4,600–5,500 /s；
/// 阈值取 12,000 留出短会话的抖动余量，又不放过 1/3 速率的明显降级。
const VOICE_DEGRADED_SAMPLE_RATE_HZ: u32 = 12_000;
/// 太短的会话不判定：起停抖动会把 0.2–0.5 秒的会话算成异常。
const VOICE_RATE_MIN_DURATION_MS: u64 = 800;

/// 语音会话音频完整度判定（纯函数，单测覆盖）。
///
/// 输入是**已解码并送入音频队列**的样本数与 `StreamStarted → StreamStopped`
/// 的时长。返回 `None` = 不判定（太短或没有样本），界面与日志都不得据此提示。
fn classify_voice_audio_rate(samples: u64, duration_ms: u64) -> Option<(u32, VoiceAudioHealth)> {
    if samples == 0 || duration_ms < VOICE_RATE_MIN_DURATION_MS {
        return None;
    }
    let rate_hz = (samples.saturating_mul(1_000) / duration_ms).min(u32::MAX as u64) as u32;
    let health = if rate_hz >= VOICE_DEGRADED_SAMPLE_RATE_HZ {
        VoiceAudioHealth::Full
    } else {
        VoiceAudioHealth::Degraded
    };
    Some((rate_hz, health))
}

fn voice_audio_health_token(health: VoiceAudioHealth) -> &'static str {
    match health {
        VoiceAudioHealth::Unknown => "unknown",
        VoiceAudioHealth::Full => "full",
        VoiceAudioHealth::Degraded => "degraded",
    }
}

#[cfg(test)]
mod voice_audio_rate_tests {
    use super::{
        classify_voice_audio_rate, voice_audio_health_token, VoiceAudioHealth,
        VOICE_DEGRADED_SAMPLE_RATE_HZ,
    };

    #[test]
    fn full_rate_sessions_are_full() {
        // 2026-10-24 19:49 真机会话：2.32 s / 35,040 samples。
        assert_eq!(
            classify_voice_audio_rate(35_040, 2_320),
            Some((15_103, VoiceAudioHealth::Full))
        );
        assert_eq!(
            classify_voice_audio_rate(24_000, 1_610),
            Some((14_906, VoiceAudioHealth::Full))
        );
    }

    #[test]
    fn one_third_rate_sessions_are_degraded() {
        // 2026-10-24 19:30 真机会话：2.426 s / 13,200 samples。
        assert_eq!(
            classify_voice_audio_rate(13_200, 2_426),
            Some((5_441, VoiceAudioHealth::Degraded))
        );
    }

    #[test]
    fn threshold_is_inclusive_and_short_or_empty_sessions_are_not_judged() {
        assert_eq!(
            classify_voice_audio_rate(u64::from(VOICE_DEGRADED_SAMPLE_RATE_HZ), 1_000),
            Some((12_000, VoiceAudioHealth::Full))
        );
        assert_eq!(
            classify_voice_audio_rate(u64::from(VOICE_DEGRADED_SAMPLE_RATE_HZ) - 1, 1_000),
            Some((11_999, VoiceAudioHealth::Degraded))
        );
        assert_eq!(classify_voice_audio_rate(20_000, 799), None);
        assert_eq!(classify_voice_audio_rate(0, 2_000), None);
    }

    #[test]
    fn health_tokens_are_stable_for_logs_and_ui() {
        assert_eq!(
            voice_audio_health_token(VoiceAudioHealth::Unknown),
            "unknown"
        );
        assert_eq!(voice_audio_health_token(VoiceAudioHealth::Full), "full");
        assert_eq!(
            voice_audio_health_token(VoiceAudioHealth::Degraded),
            "degraded"
        );
    }
}

/// 每次语音会话的音频电平统计（2026-10-27）。
///
/// 只记数字，不碰音频内容：峰值 / 均方根 / 削波样本数。
#[derive(Default)]
struct VoiceLevelMeter {
    frames: u64,
    samples: u64,
    /// 绝对值峰值（最小 0，最大 32768——`i16::MIN` 的绝对值）。
    peak: i32,
    /// 落在满幅上的样本数（>= 32767）：持续非零说明增益过大或离麦克风太近。
    clipped: u64,
    /// 平方和，用于算 RMS。
    sum_squares: u64,
}

impl VoiceLevelMeter {
    fn observe(&mut self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        self.frames += 1;
        self.samples += samples.len() as u64;
        for &sample in samples {
            let value = sample as i32;
            let magnitude = value.unsigned_abs() as i32;
            if magnitude > self.peak {
                self.peak = magnitude;
            }
            if magnitude >= 32767 {
                self.clipped += 1;
            }
            let widened = value as i64;
            self.sum_squares = self.sum_squares.saturating_add((widened * widened) as u64);
        }
    }

    /// 取走本轮统计并清空（会话结束即复位，下一轮从零开始）。
    fn take(&mut self) -> VoiceLevelSummary {
        let summary = VoiceLevelSummary {
            frames: self.frames,
            samples: self.samples,
            peak_dbfs: dbfs_from_magnitude(self.peak as f64),
            rms_dbfs: if self.samples == 0 {
                None
            } else {
                let mean = self.sum_squares as f64 / self.samples as f64;
                Some(dbfs_from_magnitude(mean.sqrt()))
            },
            clipped: self.clipped,
        };
        *self = Self::default();
        summary
    }

    /// 会话收尾时落一行（`reason` 区分正常结束与异常中止）。
    ///
    /// 会话里一帧音频都没到时不写：那种情况时长/`samples=0` 已经能说明问题，
    /// 再写一行 `peak=-120` 只会把日志搅浑。
    fn log_and_reset(&mut self, session: &str, reason: &str) {
        let summary = self.take();
        if summary.frames == 0 {
            return;
        }
        gatt_note(format!(
            "voice_level session={session} reason={reason} frames={} samples={} peak_dbfs={:.1} rms_dbfs={} clipped={}",
            summary.frames,
            summary.samples,
            summary.peak_dbfs,
            summary
                .rms_dbfs
                .map(|value| format!("{value:.1}"))
                .unwrap_or_else(|| "none".to_owned()),
            summary.clipped,
        ));
    }
}

struct VoiceLevelSummary {
    frames: u64,
    samples: u64,
    peak_dbfs: f32,
    rms_dbfs: Option<f32>,
    clipped: u64,
}

/// 幅度（以 32768 为满幅）换算 dBFS；0 幅度落到 -120 表示"静音"，不返回 -inf。
fn dbfs_from_magnitude(magnitude: f64) -> f32 {
    if magnitude < 1.0 {
        return -120.0;
    }
    (20.0 * (magnitude / 32768.0).log10()) as f32
}

#[cfg(test)]
mod voice_attempt_tests {
    use super::press_path;

    #[test]
    fn attempt_path_mirrors_branch_precedence() {
        assert_eq!(press_path(true), "send_input");
        assert_eq!(press_path(false), "none");
    }
}

/// 实体语音来源裁决（§5.11，1B）：legacy 优先持续、broker 只在旧路径完全
/// 未配置时接管、两者都没有则明确不可用（不得静默 SendInput）。
#[cfg(test)]
mod physical_voice_path_tests {
    use super::{
        alt_key_label, alt_release_insurance_allowed, alt_vk_for_usage, custom_alt_usage,
        physical_voice_path, voice_capture_probe_needed, voice_hold_via_service,
    };
    use crate::send_input::{KeyChord, KeyCode};
    use sayall_core::settings::VoiceInputTool;

    fn single(key: KeyCode) -> Option<KeyChord> {
        Some(KeyChord { keys: vec![key] })
    }

    #[test]
    fn only_custom_single_alt_enters_device_level_path() {
        let right = single(KeyCode::RightAlt);
        assert_eq!(
            custom_alt_usage(Some(VoiceInputTool::Other), right.as_ref()),
            Some(0x00E6)
        );
        let left = single(KeyCode::LeftAlt);
        assert_eq!(
            custom_alt_usage(Some(VoiceInputTool::Other), left.as_ref()),
            Some(0x00E2)
        );
        // 其他工具 / 和弦 / 未配置快捷键：都不走设备级路径（维持既有分支）。
        assert_eq!(
            custom_alt_usage(Some(VoiceInputTool::Vokie), right.as_ref()),
            None
        );
        let chord = Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::LeftWindows],
        });
        assert_eq!(
            custom_alt_usage(Some(VoiceInputTool::Other), chord.as_ref()),
            None
        );
        assert_eq!(custom_alt_usage(Some(VoiceInputTool::Other), None), None);
    }

    #[test]
    fn broker_takes_over_when_available() {
        let right = single(KeyCode::RightAlt);
        assert_eq!(
            physical_voice_path(Some(VoiceInputTool::Other), right.as_ref(), true),
            Some(0x00E6)
        );
        // 左 Alt 同样可交给 broker（真机需确认语音输入工具接受）。
        let left = single(KeyCode::LeftAlt);
        assert_eq!(
            physical_voice_path(Some(VoiceInputTool::Other), left.as_ref(), true),
            Some(0x00E2)
        );
    }

    #[test]
    fn no_broker_uses_standard_shortcut() {
        let right = single(KeyCode::RightAlt);
        assert_eq!(
            physical_voice_path(Some(VoiceInputTool::Other), right.as_ref(), false),
            None
        );
    }

    #[test]
    fn elevated_foreground_voice_chord_uses_service_hold() {
        let chord = Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::LeftWindows],
        });
        assert!(voice_hold_via_service(chord.as_ref(), "high", false));
        assert!(voice_hold_via_service(chord.as_ref(), "system", false));
        // Qoder 类读不到令牌：门控存活时才升级。
        assert!(voice_hold_via_service(chord.as_ref(), "unknown", true));
        assert!(!voice_hold_via_service(chord.as_ref(), "unknown", false));
        // 同级/更低完整性、未配置、profile 不支持的键：维持 SendInput。
        assert!(!voice_hold_via_service(chord.as_ref(), "medium", true));
        assert!(!voice_hold_via_service(chord.as_ref(), "low", true));
        assert!(!voice_hold_via_service(None, "high", true));
        let media = Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::VolumeUp],
        });
        assert!(!voice_hold_via_service(media.as_ref(), "high", true));
    }

    /// 其他工具的自定义组合键在普通前台先走 SendInput 并探测录音会话：
    /// 响应的输入法（可实时转写）保持 SendInput；忽略合成事件的输入法
    /// 未打开录音会话，再回退设备级虚拟键盘。
    #[test]
    fn other_custom_chord_probes_ime_response_before_service_fallback() {
        let custom = Some(KeyChord {
            keys: vec![KeyCode::LeftShift, KeyCode::LeftAlt, KeyCode::L],
        });
        let other = Some(VoiceInputTool::Other);
        assert!(!voice_hold_via_service(custom.as_ref(), "medium", false));
        assert!(!voice_hold_via_service(custom.as_ref(), "low", true));
        assert!(voice_capture_probe_needed(
            other,
            custom.as_ref(),
            "medium",
            false,
            true
        ));
        assert!(voice_capture_probe_needed(
            other,
            custom.as_ref(),
            "low",
            true,
            true
        ));
        // 服务未连接：无可回退目标，直接维持 SendInput。
        assert!(!voice_capture_probe_needed(
            other,
            custom.as_ref(),
            "medium",
            true,
            false
        ));
        // 高完整性目标直接走服务，不需要探测。
        assert!(!voice_capture_probe_needed(
            other,
            custom.as_ref(),
            "high",
            true,
            true
        ));
        // 非其他工具维持原判据。
        assert!(!voice_capture_probe_needed(
            Some(VoiceInputTool::Vokie),
            custom.as_ref(),
            "medium",
            true,
            true
        ));
        // 不按键或 profile 不支持的键仍不探测。
        assert!(!voice_capture_probe_needed(
            other, None, "medium", true, true
        ));
        let media = Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::VolumeUp],
        });
        assert!(!voice_capture_probe_needed(
            other,
            media.as_ref(),
            "medium",
            true,
            true
        ));
    }

    /// 2026-12-14 客户现场：设备级右 Alt 的 UP 未到达系统 → 之后键盘字母
    /// 全部变成 Alt 组合（按 A 触发微信截图）。解粘保险只处理左右 Alt、
    /// 且只允许最新一代按下释放后补发。
    #[test]
    fn release_insurance_targets_specific_alt_and_latest_epoch() {
        assert_eq!(alt_vk_for_usage(0x00E2).map(|vk| vk.0), Some(0xA4)); // VK_LMENU
        assert_eq!(alt_vk_for_usage(0x00E6).map(|vk| vk.0), Some(0xA5)); // VK_RMENU
        assert_eq!(alt_vk_for_usage(0x0004).map(|vk| vk.0), None);
        assert_eq!(alt_key_label(0x00E6), "right_alt");
        assert_eq!(alt_key_label(0x00E2), "left_alt");
        assert!(alt_release_insurance_allowed(7, 7));
        assert!(!alt_release_insurance_allowed(7, 8));
    }
}

/// 电平统计的边界（2026-10-27）：静音不能被记成"有信号"，满幅必须计入削波。
///
/// 这几条决定 `voice_level` 行能不能用来判断"是声音太小、太大、还是根本没进来"，
/// 判错的代价就是下次照样只能靠耳朵猜。
#[cfg(test)]
mod voice_level_tests {
    use super::VoiceLevelMeter;

    #[test]
    fn empty_and_silent_frames_are_distinguishable() {
        let mut meter = VoiceLevelMeter::default();
        // 没有音频帧 → 完全无记录（`log_and_reset` 会跳过这一行）。
        meter.observe(&[]);
        let summary = meter.take();
        assert_eq!(summary.frames, 0);
        assert_eq!(summary.samples, 0);
        assert!(summary.rms_dbfs.is_none());

        // 有帧但全是 0 → 有记录、读数是静音（-120），不是"没有数据"。
        meter.observe(&[0, 0, 0, 0]);
        let summary = meter.take();
        assert_eq!(summary.frames, 1);
        assert_eq!(summary.samples, 4);
        assert_eq!(summary.peak_dbfs, -120.0);
        assert_eq!(summary.rms_dbfs, Some(-120.0));
        assert_eq!(summary.clipped, 0);
    }

    #[test]
    fn full_scale_reads_zero_dbfs_and_counts_clipping() {
        let mut meter = VoiceLevelMeter::default();
        // 32767 与 i16::MIN 都是满幅；后者只能通过 `unsigned_abs` 正确处理。
        meter.observe(&[32767, i16::MIN, 32767, i16::MIN]);
        let summary = meter.take();
        assert!(
            summary.peak_dbfs.abs() < 0.01,
            "满幅应读 0 dBFS，实际 {}",
            summary.peak_dbfs
        );
        assert_eq!(summary.clipped, 4);
        // 方波：RMS 峰值相同。
        assert!(summary.rms_dbfs.expect("有样本").abs() < 0.01);
    }

    #[test]
    fn half_scale_reads_minus_six_db() {
        let mut meter = VoiceLevelMeter::default();
        meter.observe(&[16384, 16384, 16384, 16384]);
        let summary = meter.take();
        assert!(
            (summary.peak_dbfs + 6.02).abs() < 0.05,
            "半幅应读 -6.02 dBFS，实际 {}",
            summary.peak_dbfs
        );
        assert_eq!(summary.clipped, 0);
    }

    #[test]
    fn take_clears_state_for_the_next_session() {
        let mut meter = VoiceLevelMeter::default();
        meter.observe(&[1000, -2000]);
        let first = meter.take();
        assert_eq!(first.samples, 2);
        assert!(first.peak_dbfs > -120.0);

        let second = meter.take();
        assert_eq!(second.frames, 0);
        assert_eq!(second.samples, 0);
    }
}

/// 多遥控器（2026-12-24，对齐 Mac 单 `bluetoothVoiceActive`）：
/// 同一时间只允许一路遥控器语音。各设备的 link 在语音开始前抢占，结束时释放；
/// 占用方状态已不在语音（Streaming/Draining）且超过抢占宽限的陈旧占用可被接管
/// （自愈：异常路径漏释放不会永久堵死另一支）。
pub(crate) struct VoiceArbiter {
    owner: Mutex<Option<VoiceClaim>>,
}

struct VoiceClaim {
    key: String,
    state: Arc<Mutex<ConnectionSnapshot>>,
    claimed_at: Instant,
}

impl VoiceArbiter {
    /// 抢占宽限：抢占后刚开始的语音可能还没来得及把快照写成 Streaming。
    const CLAIM_GRACE: Duration = Duration::from_secs(3);

    fn new() -> Self {
        Self {
            owner: Mutex::new(None),
        }
    }

    /// 尝试成为语音 owner（同一设备重复调用保持成功）。
    fn try_begin(&self, key: &str, state: &Arc<Mutex<ConnectionSnapshot>>) -> bool {
        self.try_begin_with_grace(key, state, Self::CLAIM_GRACE)
    }

    fn try_begin_with_grace(
        &self,
        key: &str,
        state: &Arc<Mutex<ConnectionSnapshot>>,
        grace: Duration,
    ) -> bool {
        let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(claim) = owner.as_ref() {
            if claim.key == key {
                return true;
            }
            let other_busy = {
                let snapshot = claim.state.lock().unwrap_or_else(|p| p.into_inner());
                matches!(
                    snapshot.voice_state,
                    VoiceSessionState::Streaming | VoiceSessionState::Draining
                )
            };
            if other_busy || claim.claimed_at.elapsed() < grace {
                return false;
            }
        }
        *owner = Some(VoiceClaim {
            key: key.to_owned(),
            state: Arc::clone(state),
            claimed_at: Instant::now(),
        });
        true
    }

    fn release(&self, key: &str) {
        let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        if owner.as_ref().is_some_and(|claim| claim.key == key) {
            *owner = None;
        }
    }

    fn owns(&self, key: &str) -> bool {
        self.owner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .is_some_and(|claim| claim.key == key)
    }

    fn other_busy(&self, key: &str) -> bool {
        let owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        let Some(claim) = owner.as_ref() else {
            return false;
        };
        if claim.key == key {
            return false;
        }
        let snapshot = claim.state.lock().unwrap_or_else(|p| p.into_inner());
        matches!(
            snapshot.voice_state,
            VoiceSessionState::Streaming | VoiceSessionState::Draining
        ) || claim.claimed_at.elapsed() < Self::CLAIM_GRACE
    }
}

#[cfg(test)]
mod voice_arbiter_tests {
    use super::*;

    fn state_with(voice_state: VoiceSessionState) -> Arc<Mutex<ConnectionSnapshot>> {
        Arc::new(Mutex::new(ConnectionSnapshot {
            voice_state,
            ..ConnectionSnapshot::default()
        }))
    }

    fn set_voice_state(state: &Arc<Mutex<ConnectionSnapshot>>, voice_state: VoiceSessionState) {
        state.lock().unwrap().voice_state = voice_state;
    }

    #[test]
    fn first_device_holds_voice_and_second_is_rejected_until_release() {
        let arbiter = VoiceArbiter::new();
        let first = state_with(VoiceSessionState::Idle);
        let second = state_with(VoiceSessionState::Idle);

        assert!(arbiter.try_begin("a", &first));
        assert!(arbiter.owns("a"));
        assert!(!arbiter.owns("b"));
        // 另一支在抢占宽限内被拒（即使占用方快照暂未写成 Streaming）。
        assert!(!arbiter.try_begin("b", &second));
        // 同一支重复开始保持成功（MIC_OPEN 与 STREAM_START 两次判断）。
        assert!(arbiter.try_begin("a", &first));

        // 释放后另一支立即可开始。
        arbiter.release("a");
        assert!(!arbiter.owns("a"));
        assert!(arbiter.try_begin("b", &second));
        assert!(arbiter.owns("b"));
        // 非占用方释放不影响当前占用。
        arbiter.release("a");
        assert!(arbiter.owns("b"));
        assert!(!arbiter.try_begin("a", &first));
    }

    #[test]
    fn busy_owner_keeps_voice_past_grace_and_stale_claim_is_taken_over() {
        let arbiter = VoiceArbiter::new();
        let first = state_with(VoiceSessionState::Idle);
        let second = state_with(VoiceSessionState::Idle);
        assert!(arbiter.try_begin_with_grace("a", &first, Duration::ZERO));

        // 占用方仍在 Streaming：即使宽限为 0 也不得抢占。
        set_voice_state(&first, VoiceSessionState::Streaming);
        assert!(!arbiter.try_begin_with_grace("b", &second, Duration::ZERO));

        // 占用方已不在语音（异常路径漏释放）：超过宽限后由下一支接管（自愈）。
        set_voice_state(&first, VoiceSessionState::Idle);
        assert!(arbiter.try_begin_with_grace("b", &second, Duration::ZERO));
        // 接管后 B 正在语音：A 仍被拒。
        set_voice_state(&second, VoiceSessionState::Streaming);
        assert!(!arbiter.try_begin_with_grace("a", &first, Duration::ZERO));
    }

    /// 门控/保护/会话活跃态按「任一设备」聚合；移除一支后按剩余设备重算。
    #[test]
    fn aggregate_flags_are_any_true_across_links() {
        let mut links = BTreeMap::new();
        links.insert(
            "a".to_owned(),
            LinkFlags {
                gate_connected: true,
                link_guard: false,
                session_active: true,
            },
        );
        let only_a = aggregate_flags(&links);
        assert!(only_a.gate_connected && only_a.session_active && !only_a.link_guard);

        links.insert(
            "b".to_owned(),
            LinkFlags {
                gate_connected: false,
                link_guard: true,
                session_active: false,
            },
        );
        let both = aggregate_flags(&links);
        assert!(both.gate_connected && both.link_guard && both.session_active);

        links.remove("a");
        let only_b = aggregate_flags(&links);
        assert!(!only_b.gate_connected && only_b.link_guard && !only_b.session_active);
    }

    #[test]
    fn other_busy_excludes_self_and_respects_claim_grace() {
        let arbiter = VoiceArbiter::new();
        let first = state_with(VoiceSessionState::Idle);
        let second = state_with(VoiceSessionState::Idle);
        assert!(!arbiter.other_busy("a"));
        assert!(arbiter.try_begin_with_grace("a", &first, Duration::ZERO));
        set_voice_state(&first, VoiceSessionState::Streaming);
        assert!(!arbiter.other_busy("a"));
        assert!(arbiter.other_busy("b"));
        assert!(!arbiter.try_begin_with_grace("b", &second, Duration::ZERO));
    }

    #[test]
    fn remote_throughput_policy_tracks_and_clears_chromecast_voice() {
        let policy = RemoteThroughputPolicy::new();
        assert!(!policy.any_chromecast_voice_active());
        policy.set_chromecast_voice_active("cast-a", true);
        assert!(policy.any_chromecast_voice_active());
        policy.set_chromecast_voice_active("cast-b", true);
        policy.set_chromecast_voice_active("cast-a", false);
        assert!(policy.any_chromecast_voice_active());
        policy.clear_chromecast_voice("cast-b");
        assert!(!policy.any_chromecast_voice_active());
    }
}

/// 多遥控器（2026-12-24）：普通按键门控 / 语音 F5 保护 / 会话活跃态是
/// 「任一遥控器在线」的聚合，而不是最后一个写全局的 worker 说了算。
/// 每个设备 link 上报自己的相位；聚合结果变化时才写全局。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct LinkFlags {
    gate_connected: bool,
    link_guard: bool,
    session_active: bool,
}

#[derive(Debug, Default)]
struct AggregateInner {
    links: BTreeMap<String, LinkFlags>,
    dispatched: LinkFlags,
}

struct ConnectionAggregate {
    inner: Mutex<AggregateInner>,
}

impl ConnectionAggregate {
    fn new() -> Self {
        Self {
            inner: Mutex::new(AggregateInner::default()),
        }
    }

    fn set_phase(&self, key: &str, phase: ConnectionPhase) {
        let (dispatch, previous, next) = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let flags = inner.links.entry(key.to_owned()).or_default();
            flags.gate_connected = gate_remote_connected(phase);
            flags.link_guard = voice_link_guard_active(phase);
            let next = aggregate_flags(&inner.links);
            let previous = inner.dispatched;
            inner.dispatched = next;
            (next != previous, previous, next)
        };
        if dispatch {
            dispatch_aggregate(previous, next);
        }
    }

    fn set_session_active(&self, key: &str, active: bool) {
        let (dispatch, previous, next) = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let flags = inner.links.entry(key.to_owned()).or_default();
            flags.session_active = active;
            let next = aggregate_flags(&inner.links);
            let previous = inner.dispatched;
            inner.dispatched = next;
            (next != previous, previous, next)
        };
        if dispatch {
            dispatch_aggregate(previous, next);
        }
    }

    fn remove(&self, key: &str) {
        let (dispatch, previous, next) = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if inner.links.remove(key).is_none() {
                return;
            }
            let next = aggregate_flags(&inner.links);
            let previous = inner.dispatched;
            inner.dispatched = next;
            (next != previous, previous, next)
        };
        if dispatch {
            dispatch_aggregate(previous, next);
        }
    }
}

fn aggregate_flags(links: &BTreeMap<String, LinkFlags>) -> LinkFlags {
    LinkFlags {
        gate_connected: links.values().any(|flags| flags.gate_connected),
        link_guard: links.values().any(|flags| flags.link_guard),
        session_active: links.values().any(|flags| flags.session_active),
    }
}

/// 只派发**真正变化**的那一个全局回调。
/// 评审发现：旧实现任一标志变化就重发全部三个；`note_session_active(true)`
/// 会 `recognizer.release_all()`，会在另一支遥控器在线且正做手势时把它的
/// 挂起手势（双击等待/长按）清掉——必须按标志逐个去重。
fn dispatch_aggregate(previous: LinkFlags, next: LinkFlags) {
    if next.gate_connected != previous.gate_connected {
        crate::key_gate::set_remote_connected(next.gate_connected);
    }
    if next.link_guard != previous.link_guard {
        crate::key_suppressor::set_link_guard_active(next.link_guard);
    }
    if next.session_active != previous.session_active {
        crate::button_mapping::note_session_active(next.session_active);
    }
}

/// 跨遥控器连接参数协调（2027-01-02）：Chromecast 语音期间必须让小米这类
/// 非 Chromecast 遥控器释放常驻 `ThroughputOptimized`（12/0/200），否则
/// 四链路共存时 A0/旧款 A3 会被抢走调度掉到约 27 帧/秒；Chromecast 语音
/// 结束后立即恢复小米的高吞吐请求。每个 worker 注册自己的 sender，策略
/// 变化时广播 Refresh，让拥有 WinRT 请求的 worker 线程自己申请/释放。
#[derive(Default)]
struct RemoteThroughputPolicyInner {
    chromecast_voice_keys: BTreeSet<String>,
    senders: BTreeMap<String, Sender<WorkerMessage>>,
}

struct RemoteThroughputPolicy {
    inner: Mutex<RemoteThroughputPolicyInner>,
}

impl RemoteThroughputPolicy {
    fn new() -> Self {
        Self {
            inner: Mutex::new(RemoteThroughputPolicyInner::default()),
        }
    }

    fn register_sender(&self, key: &str, sender: &Sender<WorkerMessage>) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .senders
            .insert(key.to_owned(), sender.clone());
    }

    fn unregister(&self, key: &str) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.senders.remove(key);
        inner.chromecast_voice_keys.remove(key);
    }

    fn any_chromecast_voice_active(&self) -> bool {
        !self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .chromecast_voice_keys
            .is_empty()
    }

    fn set_chromecast_voice_active(&self, key: &str, active: bool) {
        let senders = {
            let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let changed = if active {
                inner.chromecast_voice_keys.insert(key.to_owned())
            } else {
                inner.chromecast_voice_keys.remove(key)
            };
            if !changed {
                return;
            }
            inner.senders.values().cloned().collect::<Vec<_>>()
        };
        gatt_note(format!(
            "conn_params phase=policy source=chromecast_voice active={active} dev={key}"
        ));
        for sender in senders {
            let _ = sender.send(WorkerMessage::RemoteThroughputPolicyChanged);
        }
    }

    fn clear_chromecast_voice(&self, key: &str) {
        self.set_chromecast_voice_active(key, false);
    }
}

/// 当前 BLE worker 线程的 link 上下文（线程局部）：让散落各处的
/// `apply_input_connection_phase` / `note_session_active` 能按设备聚合，
/// 不把 link key 穿过几十个函数签名。测试/非 worker 线程没有上下文时
/// 退回旧的全局直写行为（单设备等价）。
struct LinkContext {
    key: String,
    aggregate: Arc<ConnectionAggregate>,
    voice_arbiter: Arc<VoiceArbiter>,
    throughput_policy: Arc<RemoteThroughputPolicy>,
}

thread_local! {
    static LINK_CONTEXT: RefCell<Option<LinkContext>> = RefCell::new(None);
}

fn current_link_context<R>(project: impl FnOnce(&LinkContext) -> R) -> Option<R> {
    LINK_CONTEXT.with(|slot| slot.borrow().as_ref().map(project))
}

/// worker 退出（含提前 return / panic 展开）时摘掉本设备在聚合里的登记并释放语音占用。
struct LinkContextGuard;

impl Drop for LinkContextGuard {
    fn drop(&mut self) {
        LINK_CONTEXT.with(|slot| {
            if let Some(context) = slot.borrow_mut().take() {
                context.aggregate.remove(&context.key);
                context.voice_arbiter.release(&context.key);
                context.throughput_policy.unregister(&context.key);
            }
        });
    }
}

fn voice_begin_allowed(state: &Arc<Mutex<ConnectionSnapshot>>) -> bool {
    current_link_context(|context| context.voice_arbiter.try_begin(&context.key, state))
        .unwrap_or(true)
}

fn voice_release() {
    current_link_context(|context| context.voice_arbiter.release(&context.key));
}

/// 共享语音资源（音频会话、输入法恢复、剪贴板粘贴、使用统计）只属于当前
/// 语音 owner。非 owner 设备的断连/重连不得清理它们：多遥控器分支里每个
/// 离线设备 worker 每隔几秒重试连接，每次 `attempt_connection` 都会走
/// `invalidate_connection`，无差别中断会让另一支正在说话的语音在约 1 秒内
/// 被截断（只有 9120/153120 个样本送入虚拟麦克风，识别无文字）。
fn voice_owned_here() -> bool {
    current_link_context(|context| context.voice_arbiter.owns(&context.key)).unwrap_or(true)
}

fn note_link_session_active(active: bool) {
    if current_link_context(|context| context.aggregate.set_session_active(&context.key, active))
        .is_some()
    {
        return;
    }
    crate::button_mapping::note_session_active(active);
}

/// 把本 link 的 Chromecast 语音占用发布给跨设备连接参数策略。
/// 只在状态真正变化时广播，其他 worker 收到 Refresh 后各自在所属线程上
/// 申请/释放 WinRT 请求对象。
fn sync_chromecast_voice_policy(session: &Option<BleSession>) {
    let Some((key, policy, other_busy)) = current_link_context(|context| {
        (
            context.key.clone(),
            Arc::clone(&context.throughput_policy),
            context.voice_arbiter.other_busy(&context.key),
        )
    }) else {
        return;
    };
    let active = session.as_ref().is_some_and(|connected| {
        if connected.model != RemoteModel::Chromecast {
            return false;
        }
        if connected.chromecast_voice.is_managed_interaction() {
            connected.chromecast_voice.recognition_open()
        } else {
            connected.microphone_opened || connected.chromecast_voice.recognition_open()
        }
    }) && !other_busy;
    policy.set_chromecast_voice_active(&key, active);
}

/// 非 Chromecast 遥控器（小米 RC001/RC003）：Chromecast 语音期间释放常驻
/// 高吞吐请求，空闲/自身语音期间恢复持有。连接建立后也调用这里。
fn apply_remote_throughput_policy(session: &mut Option<BleSession>) {
    let Some(policy) = current_link_context(|context| Arc::clone(&context.throughput_policy))
    else {
        return;
    };
    let Some(active) = session.as_mut() else {
        return;
    };
    if !voice_throughput_applies_to_model(active.model) {
        return;
    }
    if policy.any_chromecast_voice_active() {
        active.release_voice_throughput("chromecast_voice");
    } else {
        active.request_voice_throughput("chromecast_idle");
    }
}

/// 每个设备 link 共享的进程级依赖（clone 即共享同一个 Arc）。
#[derive(Clone)]
struct DeviceLinkShared {
    audio: Arc<AudioRuntime>,
    usage: Arc<UsageCounters>,
    send_input: Arc<SendInputRuntime>,
    voice_hold_hotkey: Arc<Mutex<Option<KeyChord>>>,
    voice_input_tool: Arc<Mutex<Option<VoiceInputTool>>>,
    chromecast_voice_mode: Arc<Mutex<ChromecastVoiceMode>>,
    chromecast_voice_modes: Arc<Mutex<BTreeMap<String, ChromecastVoiceMode>>>,
    gain_db: Arc<Mutex<f32>>,
    transcript_capture: Arc<crate::transcript_capture::TranscriptCaptureRuntime>,
    virtual_hid: Option<Arc<dyn crate::phone_voice::VirtualHidTrigger>>,
    throughput_policy: Arc<RemoteThroughputPolicy>,
}

fn chromecast_mode_for(
    link_key: &str,
    modes: &Arc<Mutex<BTreeMap<String, ChromecastVoiceMode>>>,
    fallback: &Arc<Mutex<ChromecastVoiceMode>>,
) -> ChromecastVoiceMode {
    lock(modes)
        .get(link_key)
        .copied()
        .unwrap_or_else(|| *lock(fallback))
}

pub(crate) struct DeviceLink {
    sender: Sender<WorkerMessage>,
    state: Arc<Mutex<ConnectionSnapshot>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    power_notifications: Mutex<Option<PowerNotifications>>,
}

impl DeviceLink {
    fn new(
        key: String,
        shared: DeviceLinkShared,
        voice_arbiter: Arc<VoiceArbiter>,
        aggregate: Arc<ConnectionAggregate>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        shared.throughput_policy.register_sender(&key, &sender);
        let state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let worker_state = Arc::clone(&state);
        let worker_sender = sender.clone();
        let thread_name = format!("sayall-ble-{key}");
        let worker = thread::Builder::new().name(thread_name).spawn(move || {
            worker_loop(
                receiver,
                worker_sender,
                worker_state,
                shared,
                key,
                voice_arbiter,
                aggregate,
            )
        });

        match worker {
            Ok(worker) => {
                let power_notifications = PowerNotifications::register(sender.clone()).ok();
                Self {
                    sender,
                    state,
                    worker: Mutex::new(Some(worker)),
                    power_notifications: Mutex::new(power_notifications),
                }
            }
            Err(error) => {
                *lock(&state) = failed_snapshot(format!("无法启动 BLE 工作线程：{error}"));
                Self {
                    sender,
                    state,
                    worker: Mutex::new(None),
                    power_notifications: Mutex::new(None),
                }
            }
        }
    }

    fn snapshot(&self) -> ConnectionSnapshot {
        self.decorate_snapshot(lock(&self.state).clone())
    }

    fn connect(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        self.request(|reply| WorkerMessage::Connect { device_id, reply })
    }

    fn disconnect(&self) -> Result<ConnectionSnapshot, PlatformError> {
        self.request(|reply| WorkerMessage::Disconnect { reply })
    }

    fn restore(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        self.request(|reply| WorkerMessage::Restore { device_id, reply })
    }

    /// 遥控器 HID 活动触发的立即重连（断连状态下遥控器醒来按键时，
    /// 由 key_suppressor 归因回调调用；尽力而为，队列满即丢弃）。
    pub fn wake_reconnect(&self) {
        let _ = self.sender.send(WorkerMessage::WakeReconnect);
    }

    /// 强制重建一次 BLE 链路（语音空闲时）：采集器晚于首连就位后补做
    /// Uncached 服务发现，供 RC003 ETW 绑定使用（§5.4）。尽力而为。
    pub fn rediscover_now(&self) {
        let _ = self.sender.send(WorkerMessage::RediscoverNow);
    }

    /// 遥控器 HID 接口在 PnP 中重新出现触发的立即重连（`WM_INPUT_DEVICE_CHANGE`
    /// / `GIDC_ARRIVAL`，由 raw_input 消息线程调用；尽力而为，队列满即丢弃）。
    ///
    /// 与 `wake_reconnect` 同源同理——HID 侧先于 GATT 可达（2026-09-22 实测：
    /// 6 个唤醒后故障 episode 的恢复时刻都紧跟 `device_arrived`，
    /// 05:14:26/27/28/43 arrived → 05:15:05 连接成功；01:19:38 arrived →
    /// 01:19:39 成功）。此前只能等退避到期才重试，最长空转一个退避周期（30s）。
    ///
    /// 只"提前"、不"门控"：本信号缺失时重连行为与改造前完全一致，仍照常
    /// 退避重连（用户侧零介入）。
    pub fn notify_remote_device_arrived(&self) {
        let _ = self.sender.send(WorkerMessage::RemoteDeviceArrived);
    }

    /// Chromecast ETW 按键活动触发的立即重连：A3（FW 26.0）按键只走 BthPort
    /// ETW、不产生 Raw Input/HID arrival，恢复预算耗尽后这是唯一能在用户按键
    /// 时唤醒 GATT 链路的信号（2027-01-01 真机：新款 A3 停在“未连接”）。
    pub fn wake_cast_activity(&self) {
        if !cast_activity_should_wake(lock(&self.state).phase) {
            return;
        }
        let _ = self.sender.send(WorkerMessage::CastActivityReconnect);
    }

    /// 退出前的优雅关闭（2026-09-16）：请求工作线程关闭会话，并在**有界时间**内
    /// 等待其完成（`ble_session_cleanup` 落盘）后才返回。
    ///
    /// 为什么不能只靠 `Drop`：Tauri v2 的 `App::run()` 结束时会直接
    /// `std::process::exit`（`tauri/src/app.rs` 文档原文："the process is exited
    /// directly using `std::process::exit`"），而它**不执行 Rust 析构**——所以
    /// `Drop` 里的 `Shutdown` 从不出现在进程结束路径上（现场证据：全日志 21 条
    /// `ble_session_cleanup` 无一条位于进程结束处）。退出路径必须显式调用本方法。
    ///
    /// 有界等待（AGENTS.md「归因线程、钩子线程等后台机制的偶发迟到要按必然事件
    /// 设计」）：超时是常态路径之一而非错误路径——超时只落日志并让调用方继续
    /// 退出，绝不无限等待。
    pub fn shutdown_blocking(&self, timeout: Duration) -> Result<(), PlatformError> {
        let started = Instant::now();
        gatt_note(format!(
            "app_exit ble_session_shutdown phase=requested timeout_ms={}",
            timeout.as_millis()
        ));
        let (ack_sender, ack_receiver) = mpsc::channel();
        let sent = self.sender.send(WorkerMessage::Shutdown {
            ack: Some(ack_sender),
        });
        let outcome = if sent.is_err() {
            Err(PlatformError::WorkerUnavailable)
        } else {
            match ack_receiver.recv_timeout(timeout) {
                Ok(()) => Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => Err(PlatformError::OperationTimedOut),
                Err(mpsc::RecvTimeoutError::Disconnected) => Err(PlatformError::WorkerUnavailable),
            }
        };
        gatt_note(format!(
            "app_exit ble_session_shutdown phase=completed terminal_result={} error_code={} elapsed_ms={}",
            if outcome.is_ok() { "passed" } else { "failed" },
            match &outcome {
                Ok(()) => "none",
                Err(PlatformError::OperationTimedOut) => "shutdown_timeout",
                Err(_) => "worker_unavailable",
            },
            started.elapsed().as_millis()
        ));
        outcome
    }

    fn request(
        &self,
        make_message: impl FnOnce(Sender<Result<ConnectionSnapshot, PlatformError>>) -> WorkerMessage,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        let (reply, response) = mpsc::channel();
        self.sender
            .send(make_message(reply))
            .map_err(|_| PlatformError::WorkerUnavailable)?;
        let snapshot = response
            .recv_timeout(REQUEST_TIMEOUT)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => PlatformError::OperationTimedOut,
                mpsc::RecvTimeoutError::Disconnected => PlatformError::WorkerUnavailable,
            })??;
        Ok(self.decorate_snapshot(snapshot))
    }

    fn decorate_snapshot(&self, mut snapshot: ConnectionSnapshot) -> ConnectionSnapshot {
        snapshot.power_notifications_available = lock(&self.power_notifications).is_some();
        if !crate::battery::phase_accepts_battery(snapshot.phase) {
            snapshot.battery_level = None;
        }
        snapshot
    }
}

impl Drop for DeviceLink {
    fn drop(&mut self) {
        lock(&self.power_notifications).take();
        // ack: None —— 析构路径不阻塞等待（可能根本不会被执行：见 shutdown_blocking）。
        let _ = self.sender.send(WorkerMessage::Shutdown { ack: None });
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
    }
}

/// 多遥控器（2026-12-24，对齐 Mac 多只遥控器同时在线）：BLE 运行时 hub。
///
/// 每个已连接/已记住的遥控器一个独立的 [`DeviceLink`]（各自 worker、状态快照、
/// 重连退避与电源通知订阅）；hub 负责：
/// - 活动设备（最近连接/按键/语音操作的那支）；
/// - 跨设备聚合快照（`state_handle` 给语音优先、ETW 看门狗等单消费者用）；
/// - 语音互斥（[`VoiceArbiter`]）与门控聚合（[`ConnectionAggregate`]）。
pub struct BleRuntime {
    links: Arc<Mutex<BTreeMap<String, Arc<DeviceLink>>>>,
    /// link key → 最近一次使用的 device id（界面/断连/活动同步需要；key 是 device_token）。
    devices: Arc<Mutex<BTreeMap<String, String>>>,
    active_key: Arc<Mutex<Option<String>>>,
    /// 用户手动选中的离线设备（例如浏览离线 Chromecast 画布）：不参与 5 秒回退。
    manual_offline_key: Arc<Mutex<Option<String>>>,
    aggregate_state: Arc<Mutex<ConnectionSnapshot>>,
    aggregate: Arc<ConnectionAggregate>,
    voice_arbiter: Arc<VoiceArbiter>,
    throughput_policy: Arc<RemoteThroughputPolicy>,
    shared: DeviceLinkShared,
    housekeeping: Mutex<Option<JoinHandle<()>>>,
    stopping: Arc<AtomicBool>,
}

impl BleRuntime {
    pub fn new(
        audio: Arc<AudioRuntime>,
        usage: Arc<UsageCounters>,
        send_input: Arc<SendInputRuntime>,
        voice_hold_hotkey: Arc<Mutex<Option<KeyChord>>>,
        voice_input_tool: Arc<Mutex<Option<VoiceInputTool>>>,
        chromecast_voice_mode: Arc<Mutex<ChromecastVoiceMode>>,
        chromecast_voice_modes: Arc<Mutex<BTreeMap<String, ChromecastVoiceMode>>>,
        gain_db: Arc<Mutex<f32>>,
        transcript_capture: Arc<crate::transcript_capture::TranscriptCaptureRuntime>,
        virtual_hid: Option<Arc<dyn crate::phone_voice::VirtualHidTrigger>>,
    ) -> Self {
        // 进程启动先清「正在用的遥控器」：地址只在会话真的建立后才有意义，
        // 上一轮的残留会把 Raw Input 绑定与助手选宿主的过滤条件带偏（2026-10-13）。
        crate::remote_target::set(None);
        let links: Arc<Mutex<BTreeMap<String, Arc<DeviceLink>>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let active_key: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let aggregate_state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let aggregate = Arc::new(ConnectionAggregate::new());
        let voice_arbiter = Arc::new(VoiceArbiter::new());
        let throughput_policy = Arc::new(RemoteThroughputPolicy::new());
        let stopping = Arc::new(AtomicBool::new(false));

        let devices: Arc<Mutex<BTreeMap<String, String>>> = Arc::new(Mutex::new(BTreeMap::new()));
        let manual_offline_key: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let housekeeping_links = Arc::clone(&links);
        let housekeeping_active = Arc::clone(&active_key);
        let housekeeping_devices = Arc::clone(&devices);
        let housekeeping_manual_offline = Arc::clone(&manual_offline_key);
        let housekeeping_state = Arc::clone(&aggregate_state);
        let housekeeping_stopping = Arc::clone(&stopping);
        let housekeeping = thread::Builder::new()
            .name("sayall-ble-hub".to_owned())
            .spawn(move || {
                let mut active_offline_since: Option<(String, Instant)> = None;
                while !housekeeping_stopping.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(120));
                    // 多遥控器（2026-12-24，对齐 Mac「操作实体遥控器时页面自动切到对应设备」）：
                    // 物理操作（Raw Input 报文 / ETW 三键）经 `remote_target::activate_matching`
                    // 换活动地址；这里把 hub 的「当前设备」同步过去，界面卡片、按设备
                    // 按键映射与活动设备持久化才会一起跟随。
                    sync_active_from_remote_target(
                        &housekeeping_links,
                        &housekeeping_devices,
                        &housekeeping_active,
                        &housekeeping_manual_offline,
                    );
                    // 活动设备离线后留 5 秒重连窗；仍未回来且有在线设备时自动回退，
                    // 避免画布/映射继续绑定离线设备。用户手动选中的离线卡片不自动跳走。
                    let active = lock(&housekeeping_active).clone();
                    if let Some(active_key) = active {
                        let manual_offline = lock(&housekeeping_manual_offline).as_deref()
                            == Some(active_key.as_str());
                        let (active_online, candidate) = {
                            let links = lock(&housekeeping_links);
                            let devices = lock(&housekeeping_devices);
                            let active_online = links
                                .get(&active_key)
                                .map(|link| phase_is_online_for_active(link.snapshot().phase))
                                .unwrap_or(false);
                            let candidate = if active_online || manual_offline {
                                None
                            } else {
                                choose_online_fallback(&links, &devices, &active_key)
                            };
                            (active_online, candidate)
                        };
                        if active_online || manual_offline {
                            active_offline_since = None;
                            if active_online && manual_offline {
                                *lock(&housekeeping_manual_offline) = None;
                            }
                        } else if active_offline_since
                            .as_ref()
                            .is_some_and(|(key, _)| key == &active_key)
                        {
                            let expired = active_offline_since.as_ref().is_some_and(|(_, since)| {
                                since.elapsed() >= ACTIVE_OFFLINE_FALLBACK_GRACE
                            });
                            if expired {
                                if let Some((next_key, next_address)) = candidate {
                                    *lock(&housekeeping_active) = Some(next_key);
                                    crate::remote_target::set_active(next_address);
                                    *lock(&housekeeping_manual_offline) = None;
                                    active_offline_since = None;
                                    gatt_note(
                                        "ble_active_fallback phase=completed trigger=offline_grace_expired result=switched"
                                            .to_owned(),
                                    );
                                }
                            }
                        } else {
                            active_offline_since = Some((active_key, Instant::now()));
                        }
                    } else {
                        active_offline_since = None;
                    }
                    let snapshot =
                        aggregate_link_snapshots(&housekeeping_links, &housekeeping_active);
                    let mut current = lock(&housekeeping_state);
                    if *current != snapshot {
                        *current = snapshot;
                    }
                }
            })
            .ok();

        Self {
            links,
            devices,
            active_key,
            manual_offline_key,
            aggregate_state,
            aggregate,
            voice_arbiter,
            throughput_policy: Arc::clone(&throughput_policy),
            shared: DeviceLinkShared {
                audio,
                usage,
                send_input,
                voice_hold_hotkey,
                voice_input_tool,
                chromecast_voice_mode,
                chromecast_voice_modes,
                gain_db,
                transcript_capture,
                virtual_hid,
                throughput_policy,
            },
            housekeeping: Mutex::new(housekeeping),
            stopping,
        }
    }

    pub fn snapshot(&self) -> ConnectionSnapshot {
        let active = lock(&self.active_key).clone();
        if let Some(key) = active {
            let link = lock(&self.links).get(&key).cloned();
            if let Some(link) = link {
                return link.snapshot();
            }
        }
        ConnectionSnapshot::default()
    }

    /// 供「语音优先」/ETW 看门狗等单消费者只读判断是否有遥控器在线：
    /// 多设备聚合快照（任一在线即在线；Streaming 优先于 Ready）。
    pub(crate) fn state_handle(&self) -> Arc<Mutex<ConnectionSnapshot>> {
        Arc::clone(&self.aggregate_state)
    }

    fn ensure_link(&self, key: &str, device_id: &str) -> Arc<DeviceLink> {
        lock(&self.devices).insert(key.to_owned(), device_id.to_owned());
        if let Some(address) = bluetooth_address_from_device_id(device_id) {
            note_remembered_remote_address(address);
        }
        let mut links = lock(&self.links);
        if let Some(link) = links.get(key) {
            return Arc::clone(link);
        }
        let link = Arc::new(DeviceLink::new(
            key.to_owned(),
            self.shared.clone(),
            Arc::clone(&self.voice_arbiter),
            Arc::clone(&self.aggregate),
        ));
        links.insert(key.to_owned(), Arc::clone(&link));
        link
    }

    /// 连接指定设备（多设备并存：不再断开其他设备）。该设备成为活动设备。
    pub fn connect(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        let key = crate::device_token(&device_id);
        let link = self.ensure_link(&key, &device_id);
        *lock(&self.active_key) = Some(key);
        *lock(&self.manual_offline_key) = None;
        link.connect(device_id)
    }

    /// 断开指定设备（`None` = 当前活动设备）。其他设备不受影响。
    pub fn disconnect(
        &self,
        device_id: Option<String>,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        let key = match device_id {
            Some(device_id) => Some(crate::device_token(&device_id)),
            None => lock(&self.active_key).clone(),
        };
        let Some(key) = key else {
            return Ok(ConnectionSnapshot::default());
        };
        let link = lock(&self.links).get(&key).cloned();
        let Some(link) = link else {
            return Ok(ConnectionSnapshot::default());
        };
        let result = link.disconnect();
        if result.is_ok() {
            if lock(&self.manual_offline_key).as_deref() == Some(key.as_str()) {
                *lock(&self.manual_offline_key) = None;
            }
            // 显式断开即使当前没有活跃 BleSession（连接中/失败态残留）也要从
            // 已连接地址集合移除，Raw Input 与 ETW 都不再接受这台设备。
            let disconnected_address = lock(&self.devices)
                .get(&key)
                .and_then(|device_id| crate::bluetooth_address_from_device_id(device_id));
            if let Some(address) = disconnected_address {
                crate::remote_target::remove_connected(address);
            }
            let was_active = {
                let active = lock(&self.active_key);
                active.as_deref() == Some(key.as_str())
            };
            if was_active {
                let next_active = {
                    let mut active = lock(&self.active_key);
                    if active.as_deref() == Some(key.as_str()) {
                        let candidates: Vec<(String, ConnectionPhase)> = {
                            let links = lock(&self.links);
                            links
                                .iter()
                                .filter(|(other, _)| other.as_str() != key.as_str())
                                .map(|(other, link)| (other.clone(), link.snapshot().phase))
                                .collect()
                        };
                        let chosen = candidates
                            .iter()
                            .find(|(_, phase)| {
                                !matches!(
                                    phase,
                                    ConnectionPhase::Disconnected
                                        | ConnectionPhase::Idle
                                        | ConnectionPhase::Failed
                                        | ConnectionPhase::Suspended
                                )
                            })
                            .map(|(other, _)| other.clone());
                        *active = chosen;
                    }
                    active.clone()
                };
                // 断开当前活动设备后把 remote_target 的活动地址切到新的活动设备：
                // 否则 housekeeping 的 sync_active_from_remote_target 会把 hub 的
                // active_key 又同步回已断开的旧设备（界面活动卡片/映射来回跳）。
                let next_address = next_active.as_deref().and_then(|next_key| {
                    lock(&self.devices)
                        .get(next_key)
                        .and_then(|device_id| crate::bluetooth_address_from_device_id(device_id))
                });
                *lock(&self.manual_offline_key) = None;
                crate::remote_target::set_active(next_address);
            }
        }
        result
    }

    pub fn restore(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        let key = crate::device_token(&device_id);
        let link = self.ensure_link(&key, &device_id);
        let mut active = lock(&self.active_key);
        if active.is_none() {
            *active = Some(key);
        }
        drop(active);
        link.restore(device_id)
    }

    /// 多遥控器（2026-12-24）：手动切换当前活动设备（连接页点卡片 / 按键页切换条）。
    pub fn set_active_device(
        &self,
        device_id: String,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        self.set_active_device_inner(device_id, true)
    }

    /// 启动恢复初始活动设备：不改写“用户手动选中离线设备”的免回退标记，
    /// 让上次选中在 5 秒重连窗口后仍可回退到在线设备。
    pub fn set_active_device_initial(
        &self,
        device_id: String,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        self.set_active_device_inner(device_id, false)
    }

    fn set_active_device_inner(
        &self,
        device_id: String,
        manual: bool,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        let key = crate::device_token(&device_id);
        let link = lock(&self.links).get(&key).cloned();
        let Some(link) = link else {
            return Err(PlatformError::Gatt("未知的遥控器设备".to_owned()));
        };
        let snapshot = link.snapshot();
        *lock(&self.active_key) = Some(key.clone());
        if manual {
            *lock(&self.manual_offline_key) = if phase_is_online_for_active(snapshot.phase) {
                None
            } else {
                Some(key)
            };
        }
        Ok(snapshot)
    }

    /// 多遥控器（2026-12-24）：当前所有已记住/已连接的设备快照（界面多设备卡片）。
    pub fn device_snapshots(&self) -> Vec<crate::RemoteDeviceSnapshot> {
        let links: Vec<(String, Arc<DeviceLink>)> = lock(&self.links)
            .iter()
            .map(|(key, link)| (key.clone(), Arc::clone(link)))
            .collect();
        let devices = lock(&self.devices).clone();
        let active = lock(&self.active_key).clone();
        let mut snapshots: Vec<crate::RemoteDeviceSnapshot> = links
            .into_iter()
            .map(|(key, link)| {
                let is_active = active.as_deref() == Some(key.as_str());
                let device_id = devices.get(&key).cloned().unwrap_or_default();
                let mut connection = link.snapshot();
                if let Some(address) = bluetooth_address_from_device_id(&device_id) {
                    if connection.remote_model == RemoteModel::Unknown {
                        if let Some(model) = remote_model_for_address(address) {
                            connection.remote_model = model;
                        }
                    }
                    if connection.remote_name.is_none() {
                        connection.remote_name = remote_name_for_address(address);
                    }
                }
                crate::RemoteDeviceSnapshot {
                    device_id,
                    token: key,
                    active: is_active,
                    connection,
                }
            })
            .collect();
        snapshots.sort_by(|left, right| left.device_id.cmp(&right.device_id));
        snapshots
    }

    fn link_key_for_address(&self, address: Option<u64>) -> Option<String> {
        if address.is_some() {
            let links = lock(&self.links);
            let devices = lock(&self.devices);
            let key = key_for_address_in(&devices, None, address)?;
            return links.contains_key(&key).then_some(key);
        }
        lock(&self.active_key).clone()
    }

    /// 按归因地址唤醒对应设备；地址未知时退回当前活动设备，避免旧设备按错唤醒。
    pub fn wake_reconnect_for(&self, address: Option<u64>) {
        let Some(key) = self.link_key_for_address(address) else {
            return;
        };
        let link = lock(&self.links).get(&key).cloned();
        if let Some(link) = link {
            link.wake_reconnect();
        }
    }

    pub fn wake_reconnect(&self) {
        self.wake_reconnect_for(None);
    }

    /// Chromecast ETW 按键活动唤醒：有明确地址时唤醒对应链路；连接句柄没有
    /// 地址证据（HOGP 常驻链路重启后收不到 ConnectionComplete）时唤醒所有
    /// 暂时离线的 Chromecast 链路。在线链路由 `DeviceLink::wake_cast_activity`
    /// 自行跳过，避免每条通知都入队。
    pub fn wake_cast_activity_for(&self, address: Option<u64>) {
        if let Some(address) = address {
            if let Some(key) = self.link_key_for_address(Some(address)) {
                if let Some(link) = lock(&self.links).get(&key).cloned() {
                    link.wake_cast_activity();
                    return;
                }
            }
        }
        let devices = lock(&self.devices).clone();
        for (key, link) in lock(&self.links).iter() {
            let Some(device_id) = devices.get(key) else {
                continue;
            };
            let Some(address) = bluetooth_address_from_device_id(device_id) else {
                continue;
            };
            if remote_model_for_address(address) != Some(RemoteModel::Chromecast) {
                continue;
            }
            link.wake_cast_activity();
        }
    }

    pub fn rediscover_now(&self) {
        for link in lock(&self.links).values() {
            link.rediscover_now();
        }
    }

    /// 按归因地址通知 HID 接口出现；地址未知时退回当前活动设备。
    pub fn notify_remote_device_arrived_for(&self, address: Option<u64>) {
        let Some(key) = self.link_key_for_address(address) else {
            return;
        };
        let link = lock(&self.links).get(&key).cloned();
        if let Some(link) = link {
            link.notify_remote_device_arrived();
        }
    }

    pub fn notify_remote_device_arrived(&self) {
        self.notify_remote_device_arrived_for(None);
    }

    pub fn shutdown_blocking(&self, timeout: Duration) -> Result<(), PlatformError> {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(housekeeping) = lock(&self.housekeeping).take() {
            let _ = housekeeping.join();
        }
        let started = Instant::now();
        gatt_note(format!(
            "app_exit ble_session_shutdown phase=requested timeout_ms={} devices={}",
            timeout.as_millis(),
            lock(&self.links).len()
        ));
        let links: Vec<Arc<DeviceLink>> = lock(&self.links).values().cloned().collect();
        let mut outcome: Result<(), PlatformError> = Ok(());
        for link in links {
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                outcome = Err(PlatformError::OperationTimedOut);
                break;
            }
            if let Err(error) = link.shutdown_blocking(remaining) {
                outcome = Err(error);
                break;
            }
        }
        gatt_note(format!(
            "app_exit ble_session_shutdown phase=completed terminal_result={} error_code={} elapsed_ms={}",
            if outcome.is_ok() { "passed" } else { "failed" },
            match &outcome {
                Ok(()) => "none",
                Err(PlatformError::OperationTimedOut) => "shutdown_timeout",
                Err(_) => "worker_unavailable",
            },
            started.elapsed().as_millis()
        ));
        outcome
    }
}

impl Drop for BleRuntime {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        if let Some(housekeeping) = lock(&self.housekeeping).take() {
            let _ = housekeeping.join();
        }
    }
}

fn key_for_address_in(
    devices: &BTreeMap<String, String>,
    active_key: Option<&str>,
    address: Option<u64>,
) -> Option<String> {
    if let Some(address) = address {
        return devices.iter().find_map(|(key, device_id)| {
            crate::bluetooth_address_from_device_id(device_id)
                .is_some_and(|candidate| candidate == address)
                .then(|| key.clone())
        });
    }
    active_key.map(str::to_owned)
}

/// 当前活动设备是否仍算「在线/建链中」而不触发离线回退。
fn phase_is_online_for_active(phase: ConnectionPhase) -> bool {
    matches!(
        phase,
        ConnectionPhase::Connecting
            | ConnectionPhase::Discovering
            | ConnectionPhase::AwaitingCapabilities
            | ConnectionPhase::Ready
            | ConnectionPhase::Streaming
            | ConnectionPhase::Draining
    )
}

/// Chromecast ETW 按键活动是否需要唤醒该链路：在线或已在重连中时不重复入队。
fn cast_activity_should_wake(phase: ConnectionPhase) -> bool {
    !phase_is_online_for_active(phase) && phase != ConnectionPhase::Reconnecting
}

fn phase_is_connected_for_fallback(phase: ConnectionPhase) -> bool {
    matches!(
        phase,
        ConnectionPhase::AwaitingCapabilities
            | ConnectionPhase::Ready
            | ConnectionPhase::Streaming
            | ConnectionPhase::Draining
    )
}

fn active_fallback_family_order(model: RemoteModel) -> u8 {
    match model {
        RemoteModel::Rc001 | RemoteModel::Rc003 => 0,
        RemoteModel::Chromecast => 2,
        RemoteModel::Unknown => 3,
    }
}

/// 活动设备离线宽限到期后选一台在线设备（小米优先，其次 Chromecast/未知；
/// 同组按连接相位与稳定 key 排序，对齐 Mac fallbackSelection）。
fn choose_online_fallback_from(
    mut candidates: Vec<(RemoteModel, ConnectionPhase, String, Option<u64>)>,
) -> Option<(String, Option<u64>)> {
    candidates.retain(|(_, phase, _, _)| phase_is_connected_for_fallback(*phase));
    candidates.sort_by(|left, right| {
        (
            active_fallback_family_order(left.0),
            connection_phase_priority(left.1),
            &left.2,
        )
            .cmp(&(
                active_fallback_family_order(right.0),
                connection_phase_priority(right.1),
                &right.2,
            ))
    });
    candidates
        .into_iter()
        .next()
        .map(|(_, _, key, address)| (key, address))
}

/// 活动设备离线宽限到期后选一台在线设备（小米优先，其次 Chromecast/未知；
/// 同组按连接相位与稳定 key 排序，对齐 Mac fallbackSelection）。
fn choose_online_fallback(
    links: &BTreeMap<String, Arc<DeviceLink>>,
    devices: &BTreeMap<String, String>,
    active_key: &str,
) -> Option<(String, Option<u64>)> {
    let candidates = links
        .iter()
        .filter(|(key, _)| key.as_str() != active_key)
        .filter_map(|(key, link)| {
            let snapshot = link.snapshot();
            if !phase_is_connected_for_fallback(snapshot.phase) {
                return None;
            }
            let address = devices
                .get(key)
                .and_then(|device_id| crate::bluetooth_address_from_device_id(device_id));
            Some((snapshot.remote_model, snapshot.phase, key.clone(), address))
        })
        .collect();
    choose_online_fallback_from(candidates)
}

/// 多遥控器（2026-12-24）：把 `remote_target` 的活动地址（物理操作切换）同步到
/// hub 的 active_key——按 device_id 解析出的蓝牙地址匹配对应 link。
fn sync_active_from_remote_target(
    links: &Arc<Mutex<BTreeMap<String, Arc<DeviceLink>>>>,
    devices: &Arc<Mutex<BTreeMap<String, String>>>,
    active_key: &Arc<Mutex<Option<String>>>,
    manual_offline_key: &Arc<Mutex<Option<String>>>,
) {
    let Some(address) = crate::remote_target::get() else {
        return;
    };
    let matched_key = {
        let links = lock(links);
        let devices = lock(devices);
        links
            .keys()
            .find(|key| {
                devices
                    .get(*key)
                    .and_then(|device_id| crate::bluetooth_address_from_device_id(device_id))
                    .is_some_and(|candidate| candidate == address)
            })
            .cloned()
    };
    let Some(key) = matched_key else {
        return;
    };
    let mut active = lock(active_key);
    if active.as_deref() != Some(key.as_str()) {
        *active = Some(key.clone());
        if lock(manual_offline_key).as_deref() != Some(key.as_str()) {
            *lock(manual_offline_key) = None;
        }
    }
}

/// 聚合快照：任一设备在线即在线；按相位优先级（Streaming > Draining > Ready >
/// 建链/重连中 > 失败/空闲）取最活跃的一支；同优先级优先当前活动设备。
fn aggregate_link_snapshots(
    links: &Arc<Mutex<BTreeMap<String, Arc<DeviceLink>>>>,
    active_key: &Arc<Mutex<Option<String>>>,
) -> ConnectionSnapshot {
    let active = lock(active_key).clone();
    let mut ordered: Vec<(String, Arc<DeviceLink>)> = lock(links)
        .iter()
        .map(|(key, link)| (key.clone(), Arc::clone(link)))
        .collect();
    if let Some(active) = active.as_ref() {
        ordered.sort_by_key(|(key, _)| key != active);
    }
    let mut best: Option<(u8, ConnectionSnapshot)> = None;
    for (_, link) in ordered {
        let snapshot = link.snapshot();
        let priority = connection_phase_priority(snapshot.phase);
        let better = match &best {
            None => true,
            Some((best_priority, _)) => priority < *best_priority,
        };
        if better {
            best = Some((priority, snapshot));
        }
    }
    best.map(|(_, snapshot)| snapshot).unwrap_or_default()
}

fn connection_phase_priority(phase: ConnectionPhase) -> u8 {
    match phase {
        ConnectionPhase::Streaming => 0,
        ConnectionPhase::Draining => 1,
        ConnectionPhase::Ready => 2,
        ConnectionPhase::AwaitingCapabilities => 3,
        ConnectionPhase::Discovering => 4,
        ConnectionPhase::Connecting => 5,
        ConnectionPhase::Reconnecting => 6,
        ConnectionPhase::Suspended => 7,
        ConnectionPhase::Failed => 8,
        ConnectionPhase::Disconnected => 9,
        ConnectionPhase::Idle => 10,
    }
}

pub(crate) enum WorkerMessage {
    Connect {
        device_id: String,
        reply: Sender<Result<ConnectionSnapshot, PlatformError>>,
    },
    Disconnect {
        reply: Sender<Result<ConnectionSnapshot, PlatformError>>,
    },
    Restore {
        device_id: String,
        reply: Sender<Result<ConnectionSnapshot, PlatformError>>,
    },
    /// 遥控器 HID 活动观察（key_suppressor 归因线程回调）：断连状态下
    /// 遥控器醒来按键时，其 HID 事件先于 GATT 可达——立即触发重连
    /// （清零退避），把"按下→应用恢复"的空窗从最长一个退避周期
    /// （30s）压到立即（2026-09-05 实证：遥控器沉睡 52 分钟后首按，
    /// GATT 重连耗 3 秒，期间按键全部无响应）。
    WakeReconnect,
    /// 遥控器 HID 接口重新出现（raw_input 消息线程的 `GIDC_ARRIVAL`）：
    /// 与 `WakeReconnect` 共用同一套提前重连判定——设备一回到无线电上
    /// 就立即重试，把"遥控器上线 → 应用重连"的空窗从最长一个退避周期
    /// （30s）压到立即。
    ///
    /// 只提前、不门控：本信号缺失时重连行为与改造前完全一致。
    RemoteDeviceArrived,
    /// 设备对象创建后注册的链路观察器看到 `ConnectionStatus` 变为 connected
    /// （issue #618：自启首连请求挂起或失败后，链路恢复应自动重做一次完整
    /// 连接，而不是等重启进程）。与 `RemoteDeviceArrived` 同一套提前重连判定。
    LinkConnectedObserved,
    /// Chromecast ETW 按键报告表明遥控器正在活动：暂停的 Chromecast 链路
    /// 立即进入一次有冷却的受控恢复窗口（A3 FW 26.0 没有 Raw Input wake）。
    CastActivityReconnect,
    /// 强制重建 BLE 链路（§5.4 绑定前提）：采集器/中继晚于首连就位时，
    /// 断开重连让 Uncached 服务发现重新上线，绑定状态机才能拿到证据。
    /// 仅在语音空闲时执行（按住会话不被打断）。
    RediscoverNow,
    BatteryRead {
        connection_generation: u64,
        reading: crate::battery::BatteryReading,
    },
    Control {
        connection_generation: u64,
        bytes: Vec<u8>,
    },
    Audio {
        connection_generation: u64,
        epoch: u64,
        bytes: Vec<u8>,
    },
    ConnectionChanged {
        connection_generation: u64,
        status: BluetoothConnectionStatus,
    },
    ConnectionParametersChanged {
        connection_generation: u64,
        observation: ConnectionParametersObservation,
    },
    /// 其他遥控器的语音占用变化导致连接参数策略变化（Chromecast 开始/结束语音）：
    /// 本设备重新核对是否应持有/释放高吞吐参数请求。
    RemoteThroughputPolicyChanged,
    CallbackError {
        connection_generation: u64,
        error: String,
    },
    SystemSuspended,
    SystemResumed,
    /// 关闭工作线程。`ack` 用于让退出路径**有界等待**会话清理真正完成
    /// （2026-09-16）：`Drop` 里的收尾走 `ack: None`（不阻塞析构），
    /// 应用退出路径走 `Some(..)` 以便落日志并确认 `ble_session_cleanup` 已执行。
    Shutdown {
        ack: Option<Sender<()>>,
    },
}

/// 以"一次重连尝试"为粒度驱动资源探针（2026-09-16）：进入资源耗尽轮次、
/// 持续中抽样、恢复收尾各落一条 `resource_probe` 行，用于判定
/// `0x80070008` 的成因是本进程泄漏还是系统/内核资源被占满。
fn attempt_probe(
    probe: &mut crate::resource_probe::ResourceProbe,
    attempt: u32,
    result: &Result<ConnectionSnapshot, PlatformError>,
) -> Option<String> {
    match result {
        Ok(_) => probe.on_success(attempt),
        Err(error) => probe.on_failure(ble_error_code(error), attempt),
    }
}

fn worker_loop(
    receiver: Receiver<WorkerMessage>,
    sender: Sender<WorkerMessage>,
    state: Arc<Mutex<ConnectionSnapshot>>,
    shared: DeviceLinkShared,
    link_key: String,
    voice_arbiter: Arc<VoiceArbiter>,
    aggregate: Arc<ConnectionAggregate>,
) {
    // 多遥控器（2026-12-24）：本线程的 link 上下文——门控/语音仲裁按设备聚合，
    // 退出（含提前 return）时由 guard 摘掉登记并释放语音占用。
    LINK_CONTEXT.with(|slot| {
        *slot.borrow_mut() = Some(LinkContext {
            key: link_key.clone(),
            aggregate,
            voice_arbiter,
            throughput_policy: Arc::clone(&shared.throughput_policy),
        });
    });
    let _link_scope = LinkContextGuard;
    let DeviceLinkShared {
        audio,
        usage,
        send_input,
        voice_hold_hotkey,
        voice_input_tool,
        chromecast_voice_mode,
        chromecast_voice_modes,
        gain_db,
        transcript_capture,
        virtual_hid,
        throughput_policy: _,
    } = shared;
    // 进程级资源基线（2026-09-16）：与后续 episode_start / system_resume 对比，
    // 区分"资源由本进程累积"与"进程一启动系统即已被占满"。
    gatt_note(crate::resource_probe::resource_probe_note(
        "worker_start",
        "checkpoint=ble_worker",
    ));
    gatt_note("ble_recovery_policy mode=retry_only radio_cycle=disabled".to_owned());
    gatt_note(ble_diagnostic_policy_note());
    if let Err(error) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
        *lock(&state) = failed_snapshot(format!("WinRT 初始化失败：{error}"));
        return;
    }
    let _apartment = WinRtApartment;
    // 多遥控器（2026-12-24）：每个设备一个 worker，适配器能力探针是进程级诊断，
    // 只在首个 worker 启动时做一次（否则 N 支遥控器启动会重复 N 次探针日志）。
    static STARTUP_PROBE_ONCE: OnceLock<()> = OnceLock::new();
    if STARTUP_PROBE_ONCE.set(()).is_ok() {
        spawn_adapter_capability_probe(AdapterProbeTrigger::Startup);
    }
    let mut session: Option<BleSession> = None;
    let mut pipeline = AtvvVoicePipeline::default();
    let mut active_voice_samples = 0_u64;
    // 本轮语音会话的音频电平（2026-10-27）：会话结束时落一行 `voice_level`。
    let mut voice_level = VoiceLevelMeter::default();
    // 音频完整度判定的会话起点（2026-10-24）：只在 StreamStarted → StreamStopped
    // 之间有效；太短的会话在判据里直接跳过。
    let mut voice_stream_started_at: Option<Instant> = None;
    let mut voice_gain_log: Option<(u64, f32)> = None;
    let mut connection_generation = 0_u64;
    let mut capabilities_deadline: Option<Instant> = None;
    let mut reconnect_deadline: Option<Instant> = None;
    let mut preferred_device_id: Option<String> = None;
    let mut system_suspended = false;
    // 睡眠前是否处于已连接/建链会话：决定唤醒是否开启新的有限恢复窗口。
    let mut suspended_was_connected = false;
    let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
    let mut recovery = RecoveryBudget::new(
        AUTO_RECOVERY_WINDOW,
        AUTO_RECOVERY_MAX_ATTEMPTS,
        AUTO_RECOVERY_ASSIST_COOLDOWN,
    );
    // 缺席态连续短扫描的计数（每 N 次折算一次「重连次数」，见 `schedule_absent_scan`）。
    let mut gate_scans: u32 = 0;
    let mut held_hotkey: Option<HeldVoiceHotkey> = None;
    // 设备级虚拟键盘（broker）持有的本轮语音手势；与 held_hotkey 一样必须
    // 在停止/中止/断连/退出路径成对释放（§5.11 的来源隔离）。
    let mut held_virtual_hid: Option<VoiceVirtualHold> = None;
    // 本轮语音会话的自动切换输入法恢复代次（0 = 未切换/无需恢复）。
    let mut active_ime_epoch = 0_u64;
    // Typeless「点按」会话：只有选中 Typeless 时进入非 Idle 阶段。
    let mut typeless_tap = TypelessTap::new();
    let mut extend_deadline: Option<Instant> = None;
    // 回眸：MIC_OPEN 先到就提前取基线；RC003 直接 0x04 时在 StreamStarted 兜底。
    let mut transcript_pending_started = false;
    // 最近一帧 ATVV 音频的到达时刻（2026-10-21）：STOP 丢失时用它判定
    // 链路已静默，主动收尾并释放按住说话快捷键。只在 Streaming 期间有意义。
    let mut last_voice_audio_at: Option<Instant> = None;
    // 提前重连的状态（2026-10-13，issue #206）：上次连接尝试结束的时刻，
    // 供安静窗判定；以及被安静窗抑制的触发累计数（折叠日志；成功提前或成功连上即清零，
    // 保证"首条"日志按 episode 计，不被上一轮的大数字吞掉）。
    let mut last_attempt_finished: Option<Instant> = None;
    let mut suppressed_promotions: u64 = 0;
    let voice_session_epoch: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    // 资源探针（2026-09-16）：判定 0x80070008 成因的必要证据，见
    // resource_probe 模块头部的判读方法。
    let mut resource_probe = crate::resource_probe::ResourceProbe::default();
    // 断连循环检测（2026-10-20）：只识别并落日志，不做任何系统级恢复——
    // 现场（Win10 + 快速启动 + Realtek 8852）的循环根因在 OS/驱动层，
    // 应用侧重连改不了它，但需要能一次日志拉取就认出这个形状。
    let mut disconnect_loop = DisconnectLoopDetector::new();

    loop {
        let chromecast_latch_pending = session.as_ref().is_some_and(|active| {
            active.model == RemoteModel::Chromecast && active.chromecast_voice.has_pending_latch()
        });
        let stall_timeout = voice_audio_stall_timeout(
            session.as_ref().map(|active| active.model),
            active_voice_samples > 0,
            chromecast_latch_pending,
        );
        let voice_stall_deadline = if pipeline.state() == VoiceSessionState::Streaming {
            last_voice_audio_at.map(|last| last + stall_timeout)
        } else {
            None
        };
        // 连接成功后的增益步骤（电量/型号）由这里定时触发，而不是卡在握手里面。
        let enrichment_deadline = session.as_ref().and_then(|session| session.enrich_at);
        let chromecast_deadline = session
            .as_ref()
            .and_then(|active| active.chromecast_voice.next_deadline());
        let deadline = nearest_deadline(
            nearest_deadline(
                nearest_deadline(capabilities_deadline, reconnect_deadline),
                nearest_deadline(extend_deadline, voice_stall_deadline),
            ),
            nearest_deadline(
                typeless_tap.next_deadline(),
                nearest_deadline(enrichment_deadline, chromecast_deadline),
            ),
        );
        let message = match deadline {
            Some(deadline) => {
                match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(message) => message,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let now = Instant::now();
                        if typeless_tap
                            .next_deadline()
                            .is_some_and(|deadline| deadline <= now)
                        {
                            let steps = typeless_tap.poll(now);
                            if let Err(error) =
                                drive_typeless_steps(&mut typeless_tap, steps, &send_input, &audio)
                            {
                                let failed_session = pipeline.session_id();
                                abort_voice_session(
                                    &mut session,
                                    &mut pipeline,
                                    &state,
                                    &audio,
                                    &send_input,
                                    &mut typeless_tap,
                                    &mut held_hotkey,
                                    &mut held_virtual_hid,
                                    &mut active_voice_samples,
                                    failed_session,
                                    error,
                                    "audio_incomplete",
                                    &usage,
                                );
                            }
                            continue;
                        }
                        if capabilities_deadline.is_some_and(|deadline| deadline <= now) {
                            capabilities_deadline = None;
                            if let Err(error) = invalidate_connection(
                                &mut session,
                                &mut pipeline,
                                &audio,
                                &send_input,
                                &mut typeless_tap,
                                &mut held_hotkey,
                                &mut held_virtual_hid,
                                &mut connection_generation,
                                &usage,
                            ) {
                                keep_reconnecting_after_cleanup_failure(
                                    &state,
                                    &mut preferred_device_id,
                                    &mut backoff,
                                    &mut recovery,
                                    &mut reconnect_deadline,
                                    &error,
                                );
                                continue;
                            }
                            if preferred_device_id.is_some() && !system_suspended {
                                schedule_reconnect(
                                    &state,
                                    &mut backoff,
                                    &mut recovery,
                                    &mut reconnect_deadline,
                                    "等待小米语音遥控器返回 ATVV 能力超时",
                                );
                            } else {
                                *lock(&state) = failed_snapshot(
                                    "等待小米语音遥控器返回 ATVV 能力超时".to_owned(),
                                );
                            }
                        } else if reconnect_deadline.is_some_and(|deadline| deadline <= now) {
                            reconnect_deadline = None;
                            if let Some(device_id) = preferred_device_id.as_deref() {
                                let attempt = lock(&state).reconnect_attempt;
                                let result = attempt_connection(
                                    device_id,
                                    true,
                                    attempt,
                                    &sender,
                                    &state,
                                    &audio,
                                    &send_input,
                                    &mut typeless_tap,
                                    &mut held_hotkey,
                                    &mut held_virtual_hid,
                                    &mut session,
                                    &mut pipeline,
                                    &mut connection_generation,
                                    &mut capabilities_deadline,
                                    &usage,
                                );
                                last_attempt_finished = Some(Instant::now());
                                let gate_skipped = take_gate_skipped();
                                if !gate_skipped {
                                    recovery.record_attempt(Instant::now());
                                }
                                if result.is_ok() {
                                    // 连上了：抑制计数按 episode 收口（自审 2026-10-13）。
                                    suppressed_promotions = 0;
                                    disconnect_loop.on_connected(Instant::now());
                                }
                                if let Some(note) =
                                    attempt_probe(&mut resource_probe, attempt, &result)
                                {
                                    gatt_note(note);
                                }
                                if let Err(error) = result {
                                    connection_generation = connection_generation.wrapping_add(1);
                                    if matches!(error, PlatformError::BleCleanup(_)) {
                                        keep_reconnecting_after_cleanup_failure(
                                            &state,
                                            &mut preferred_device_id,
                                            &mut backoff,
                                            &mut recovery,
                                            &mut reconnect_deadline,
                                            &error,
                                        );
                                    } else {
                                        // 15 秒内见过遥控器按键 → 立刻重试（2026-12-13：
                                        // 用户按 OK 键唤醒时，按键可能落在 8.7 秒的开门
                                        // 期里，等退避就要白等一整轮）。`take_gate_skipped`
                                        // 必须照常消费，避免标记残留到下一轮。
                                        let key_activity =
                                            crate::key_suppressor::remote_key_activity_within(
                                                KEY_ACTIVITY_RETRY_WINDOW,
                                            );
                                        match failure_follow_up(key_activity, gate_skipped) {
                                            FailureFollowUp::PromptRetry => schedule_prompt_retry(
                                                &state,
                                                &mut recovery,
                                                &mut reconnect_deadline,
                                            ),
                                            FailureFollowUp::AbsentScan => {
                                                // 扫描门跳过：连续短扫描，不退避空等。
                                                schedule_absent_scan(
                                                    &state,
                                                    &mut backoff,
                                                    &mut recovery,
                                                    &mut reconnect_deadline,
                                                    &mut gate_scans,
                                                );
                                            }
                                            FailureFollowUp::Backoff => {
                                                schedule_reconnect(
                                                    &state,
                                                    &mut backoff,
                                                    &mut recovery,
                                                    &mut reconnect_deadline,
                                                    &user_facing_connection_error(&error, true),
                                                );
                                                // 2026-10-14 产品决策：已移除"连续失败后关开蓝牙
                                                // 无线电"的自动恢复——它会一次断开用户全部蓝牙
                                                // 设备（报障现象：「整个蓝牙周期性中断」），而历史
                                                // A/B（ATTRIBUTION.md「2026-09-16 A/B 对照」）
                                                // 从未证明其收益。僵死态与普通失败一样只按既有
                                                // 退避持续重连；僵死态的用户文案在
                                                // `user_facing_connection_error` 内分流（见下）。
                                                let error_code = ble_error_code(&error);
                                                if crate::bluetooth_radio::is_stack_exhausted(
                                                    error_code,
                                                ) {
                                                    gatt_note(format!(
                                                        "ble_failure_class action=persistent_retry reason=stack_exhausted error_code={error_code} consecutive_failures={}",
                                                        backoff.attempt()
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                    record_connection_failure_kind(
                                        &state,
                                        &error,
                                        connection_generation,
                                    );
                                }
                            }
                        } else if voice_stream_stalled(
                            pipeline.state(),
                            last_voice_audio_at,
                            now,
                            stall_timeout,
                        ) {
                            let session_id = pipeline.session_id();
                            let samples = active_voice_samples;
                            let silent_ms = last_voice_audio_at
                                .map_or(0, |last| now.saturating_duration_since(last).as_millis());
                            let prepared_chromecast_stop = session
                                .as_ref()
                                .is_some_and(|active| active.model == RemoteModel::Chromecast)
                                && session.as_mut().is_some_and(|active| {
                                    active.chromecast_voice.prepare_silence_stop()
                                });
                            if prepared_chromecast_stop {
                                // Remote Buddy 在静默超时时走正常停流；Mac/Remote Buddy 都在
                                // 音频排空后才松开语音快捷键。这里合成一次物理松键收尾，
                                // 保留回眸存档、流关闭与 UI 正常完成（不再 abort/failed）。
                                let was_streaming =
                                    pipeline.state() == VoiceSessionState::Streaming;
                                let level_session = session_id
                                    .map_or_else(|| "unknown".to_owned(), |id| id.to_string());
                                gatt_note(format!(
                                    "voice_session action=stop phase=completed terminal_result=passed reason=audio_stall session={level_session} samples={samples} silent_ms={silent_ms} note=stop_not_received"
                                ));
                                handle_control(
                                    &link_key,
                                    &mut session,
                                    &mut pipeline,
                                    &state,
                                    &audio,
                                    &send_input,
                                    &voice_hold_hotkey,
                                    &voice_input_tool,
                                    &mut typeless_tap,
                                    &mut held_hotkey,
                                    &mut held_virtual_hid,
                                    virtual_hid.as_deref(),
                                    &usage,
                                    &mut active_voice_samples,
                                    &mut extend_deadline,
                                    &mut last_voice_audio_at,
                                    &mut voice_stream_started_at,
                                    &mut active_ime_epoch,
                                    &sender,
                                    &voice_session_epoch,
                                    &transcript_capture,
                                    &mut transcript_pending_started,
                                    &mut voice_level,
                                    &[0x00, 0x02],
                                );
                                if was_streaming && pipeline.state() != VoiceSessionState::Streaming
                                {
                                    voice_level.log_and_reset(&level_session, "stopped");
                                }
                                capabilities_deadline = None;
                                extend_deadline = None;
                                last_voice_audio_at = None;
                            } else {
                                // 非 Chromecast 或状态无法准备正常停流：维持中止兜底。
                                transcript_capture.cancel_audio();
                                abort_voice_session(
                                    &mut session,
                                    &mut pipeline,
                                    &state,
                                    &audio,
                                    &send_input,
                                    &mut typeless_tap,
                                    &mut held_hotkey,
                                    &mut held_virtual_hid,
                                    &mut active_voice_samples,
                                    session_id,
                                    "语音流已静默但未收到松开通知，已自动结束本次语音".to_owned(),
                                    "audio_incomplete",
                                    &usage,
                                );
                                extend_deadline = None;
                                last_voice_audio_at = None;
                            }
                        } else if chromecast_deadline.is_some_and(|deadline| deadline <= now) {
                            if let Some(active) = session.as_mut() {
                                if active.model == RemoteModel::Chromecast {
                                    active.chromecast_voice.set_mode(chromecast_mode_for(
                                        &link_key,
                                        &chromecast_voice_modes,
                                        &chromecast_voice_mode,
                                    ));
                                }
                            }
                            let action = session
                                .as_mut()
                                .and_then(|active| active.chromecast_voice.poll_due(now));
                            match action {
                                Some(ChromecastTimerAction::WriteMicrophoneOpen) => {
                                    let capabilities = pipeline.capabilities().cloned();
                                    let result = match (session.as_mut(), capabilities) {
                                        (Some(active), Some(capabilities)) => active
                                            .request_chromecast_microphone_open(
                                                capabilities.version,
                                                capabilities.selected_codec,
                                            ),
                                        _ => Err(PlatformError::Protocol(
                                            "Chromecast 能力未确认".to_owned(),
                                        )),
                                    };
                                    let success = result.is_ok();
                                    let outcome = session.as_mut().map(|active| {
                                        active.chromecast_voice.on_open_write_result(now, success)
                                    });
                                    gatt_note(format!(
                                        "cast_voice action=mic_open result={} dev={link_key}",
                                        if success { "passed" } else { "failed" }
                                    ));
                                    if outcome == Some(ChromecastOpenWriteOutcome::Failed) {
                                        gatt_note(format!(
                                            "cast_voice action=latch phase=failed reason=mic_open_write_failed dev={link_key}"
                                        ));
                                        let failed_session = pipeline.session_id();
                                        transcript_capture.cancel_audio();
                                        abort_voice_session(
                                            &mut session,
                                            &mut pipeline,
                                            &state,
                                            &audio,
                                            &send_input,
                                            &mut typeless_tap,
                                            &mut held_hotkey,
                                            &mut held_virtual_hid,
                                            &mut active_voice_samples,
                                            failed_session,
                                            "Chromecast 持续收音请求失败，已结束本次语音"
                                                .to_owned(),
                                            "stream_open_failed",
                                            &usage,
                                        );
                                    }
                                }
                                Some(ChromecastTimerAction::LatchFailed) => {
                                    gatt_note(format!(
                                        "cast_voice action=latch phase=failed reason=no_response dev={link_key}"
                                    ));
                                    let failed_session = pipeline.session_id();
                                    transcript_capture.cancel_audio();
                                    abort_voice_session(
                                        &mut session,
                                        &mut pipeline,
                                        &state,
                                        &audio,
                                        &send_input,
                                        &mut typeless_tap,
                                        &mut held_hotkey,
                                        &mut held_virtual_hid,
                                        &mut active_voice_samples,
                                        failed_session,
                                        "Chromecast 持续收音未收到响应，已结束本次语音".to_owned(),
                                        "stream_open_failed",
                                        &usage,
                                    );
                                }
                                None => {}
                            }
                        } else if extend_deadline.is_some_and(|deadline| deadline <= now) {
                            extend_deadline = None;
                            // MIC_EXTEND 续期：仅在流式会话进行中发送；编码失败
                            // （协议版本 <0x0100 不支持延长）则不再排期，避免空转。
                            if pipeline.state() == VoiceSessionState::Streaming {
                                if let (Some(capabilities), Some(session_id)) =
                                    (pipeline.capabilities(), pipeline.session_id())
                                {
                                    let extend_stream_id =
                                        session.as_ref().map_or(session_id, |active| {
                                            active.chromecast_voice.keepalive_stream_id(session_id)
                                        });
                                    if let Some(command) = (AtvvCommand::MicrophoneExtend {
                                        version: capabilities.version,
                                        session_id: extend_stream_id,
                                    })
                                    .encode()
                                    {
                                        let Some(connected) = session.as_ref() else {
                                            continue;
                                        };
                                        match connected.write(&command) {
                                            Ok(()) => {
                                                extend_deadline =
                                                    Some(now + MICROPHONE_EXTEND_INTERVAL);
                                            }
                                            Err(error) => {
                                                lock(&state).last_error =
                                                    Some(format!("发送 MIC_EXTEND 失败：{error}"));
                                            }
                                        }
                                    }
                                }
                            }
                        } else if enrichment_deadline.is_some_and(|deadline| deadline <= now) {
                            // 就绪之后的增益步骤：电量订阅 / 型号枚举。只做一次，失败
                            // 一律 best-effort，不把已就绪的会话降级。
                            if let Some(active) = session.as_mut() {
                                active.enrich_at = None;
                                active.run_enrichment(sender.clone(), &state);
                            }
                        }
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match receiver.recv() {
                Ok(message) => message,
                Err(_) => break,
            },
        };

        match message {
            WorkerMessage::Connect { device_id, reply } => {
                // 换遥控器：先把上一支**显式断开**（2026-10-13 现场要求：同时有多支遥控器时，
                // 连接另一支之前应先把之前那支断开——同屏只保持一条遥控器链路，旧链路的状态、
                // 语音订阅、按住键与门控归因都随之释放）。
                // 幂等：真正的资源释放在 `invalidate_connection`；这里只是把它提前，并让状态先
                // 回到"未连接"，使"先断开、再连新的"在状态与日志上都成立。
                // 同一支（id 相同）不算换机，保持原行为（内部照常 invalidate 后重连）。
                if preferred_device_id
                    .as_deref()
                    .is_some_and(|current| current != device_id)
                {
                    match invalidate_connection(
                        &mut session,
                        &mut pipeline,
                        &audio,
                        &send_input,
                        &mut typeless_tap,
                        &mut held_hotkey,
                        &mut held_virtual_hid,
                        &mut connection_generation,
                        &usage,
                    ) {
                        Ok(()) => {
                            let snapshot = ConnectionSnapshot::default();
                            *lock(&state) = snapshot.clone();
                            apply_input_connection_phase(snapshot.phase);
                            gatt_note(
                                "ble_switch action=disconnect_previous terminal_result=passed"
                                    .to_owned(),
                            );
                        }
                        Err(error) => {
                            // 清理失败不阻断本次连接：`attempt_connection` 会再清一次（幂等），
                            // 真失败会在那里以 BleCleanup 上报给界面（沿用 2026-09-05 口径）。
                            gatt_note(format!(
                                "ble_switch action=disconnect_previous terminal_result=failed error_domain=bluetooth error_code={} retryable=true",
                                ble_error_code(&error)
                            ));
                        }
                    }
                    reconnect_deadline = None;
                    capabilities_deadline = None;
                    backoff.reset();
                }
                preferred_device_id = Some(device_id.clone());
                system_suspended = false;
                reconnect_deadline = None;
                capabilities_deadline = None;
                backoff.reset();
                recovery.start_episode(Instant::now());
                let result = attempt_connection(
                    &device_id,
                    false,
                    0,
                    &sender,
                    &state,
                    &audio,
                    &send_input,
                    &mut typeless_tap,
                    &mut held_hotkey,
                    &mut held_virtual_hid,
                    &mut session,
                    &mut pipeline,
                    &mut connection_generation,
                    &mut capabilities_deadline,
                    &usage,
                );
                last_attempt_finished = Some(Instant::now());
                let connect_gate_skipped = take_gate_skipped();
                if !connect_gate_skipped {
                    recovery.record_attempt(Instant::now());
                }
                if result.is_ok() {
                    // 连上了：抑制计数按 episode 收口（自审 2026-10-13）。
                    suppressed_promotions = 0;
                    disconnect_loop.on_connected(Instant::now());
                }
                if let Some(note) = attempt_probe(&mut resource_probe, 0, &result) {
                    gatt_note(note);
                }
                if let Err(error) = &result {
                    connection_generation = connection_generation.wrapping_add(1);
                    if matches!(error, PlatformError::BleCleanup(_)) {
                        keep_reconnecting_after_cleanup_failure(
                            &state,
                            &mut preferred_device_id,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            error,
                        );
                    } else {
                        schedule_reconnect(
                            &state,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            &user_facing_connection_error(error, false),
                        );
                    }
                    record_connection_failure_kind(&state, error, connection_generation);
                }
                let _ = reply.send(result);
            }
            WorkerMessage::Disconnect { reply } => {
                preferred_device_id = None;
                system_suspended = false;
                let _ = disconnect_loop.on_disconnected(Instant::now(), DisconnectCause::Shutdown);
                reconnect_deadline = None;
                capabilities_deadline = None;
                backoff.reset();
                recovery.reset();
                // 回眸捕获是共享资源：只有当前语音 owner 断开才收尾；断开另一支
                // 遥控器（例如 RC001 未在说话却被用户断开）不得取消正在说话的
                // 遥控器的回眸基线/录音。
                if voice_owned_here() {
                    transcript_capture.cancel("disconnected");
                    transcript_pending_started = false;
                }
                let result = invalidate_connection(
                    &mut session,
                    &mut pipeline,
                    &audio,
                    &send_input,
                    &mut typeless_tap,
                    &mut held_hotkey,
                    &mut held_virtual_hid,
                    &mut connection_generation,
                    &usage,
                );
                match result {
                    Ok(()) => {
                        let previous = lock(&state).clone();
                        let mut snapshot = ConnectionSnapshot::default();
                        // 主动断开后保留设备身份（型号/名称/令牌），离线设备卡片
                        // 仍显示正确型号而不是退回「小米遥控器/系统名称未知」。
                        snapshot.remote_name = previous.remote_name;
                        snapshot.remote_model = previous.remote_model;
                        snapshot.remote_token = previous.remote_token;
                        *lock(&state) = snapshot.clone();
                        apply_input_connection_phase(snapshot.phase);
                        let _ = reply.send(Ok(snapshot));
                    }
                    Err(error) => {
                        keep_reconnecting_after_cleanup_failure(
                            &state,
                            &mut preferred_device_id,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            &error,
                        );
                        let _ = reply.send(Err(error));
                    }
                }
            }
            WorkerMessage::Restore { device_id, reply } => {
                // 令牌在这里就带上（2026-10-13 现场：启动恢复时如果等到"连接成功"才设，
                // 中途任何一次快照重建都会把它丢掉，界面就一直标不出"已连接"那一行）。
                let remote_token = Some(crate::device_token(&device_id));
                preferred_device_id = Some(device_id);
                backoff.reset();
                reconnect_deadline = None;
                if system_suspended {
                    recovery.reset();
                } else {
                    recovery.start_episode(Instant::now());
                }
                let snapshot = if system_suspended {
                    ConnectionSnapshot {
                        phase: ConnectionPhase::Suspended,
                        remote_token,
                        last_error: Some(
                            "Windows 当前处于睡眠状态，恢复后将重新连接小米语音遥控器".to_owned(),
                        ),
                        ..ConnectionSnapshot::default()
                    }
                } else {
                    reconnect_deadline = Some(Instant::now());
                    ConnectionSnapshot {
                        phase: ConnectionPhase::Reconnecting,
                        remote_token,
                        last_error: Some("正在恢复上次选择的小米语音遥控器".to_owned()),
                        ..ConnectionSnapshot::default()
                    }
                };
                *lock(&state) = snapshot.clone();
                apply_input_connection_phase(snapshot.phase);
                let _ = reply.send(Ok(snapshot));
            }
            WorkerMessage::RediscoverNow => {
                // 语音空闲才重建链路：采集器晚就位时补做一次 Uncached 发现（§5.4）。
                if recovery.is_paused() {
                    gatt_note("ble_rediscover action=skipped reason=budget_paused".to_owned());
                } else if pipeline.state() == VoiceSessionState::Idle
                    && preferred_device_id.is_some()
                {
                    if let Err(error) = invalidate_connection(
                        &mut session,
                        &mut pipeline,
                        &audio,
                        &send_input,
                        &mut typeless_tap,
                        &mut held_hotkey,
                        &mut held_virtual_hid,
                        &mut connection_generation,
                        &usage,
                    ) {
                        gatt_note(format!(
                            "ble_rediscover action=teardown terminal_result=failed reason={error}"
                        ));
                    }
                    backoff.reset();
                    reconnect_deadline = Some(Instant::now());
                    gatt_note("ble_rediscover action=teardown terminal_result=passed".to_owned());
                } else {
                    gatt_note(
                        "ble_rediscover action=skipped reason=voice_busy_or_idle_link".to_owned(),
                    );
                }
            }
            WorkerMessage::WakeReconnect => {
                // 遥控器 HID 活动（正在按键）：仅当无活动会话、有首选设备、
                // 未挂起、且已过安静窗时立即重试连接；清零退避让下一次尝试马上发生。
                if !assist_paused_reconnect(
                    &session,
                    &preferred_device_id,
                    system_suspended,
                    &mut recovery,
                    &mut backoff,
                    &mut reconnect_deadline,
                    &state,
                    last_attempt_finished,
                    "hidi",
                ) {
                    advance_reconnect(
                        &session,
                        &preferred_device_id,
                        system_suspended,
                        &mut backoff,
                        &mut reconnect_deadline,
                        &state,
                        last_attempt_finished,
                        &mut suppressed_promotions,
                        "hidi",
                    );
                }
            }
            WorkerMessage::RemoteDeviceArrived => {
                // 遥控器 HID 接口重新出现：判定与 `WakeReconnect` 完全一致——
                // 两者都是"HID 侧先于 GATT 可达"的上线前兆，区别只在日志来源。
                if !assist_paused_reconnect(
                    &session,
                    &preferred_device_id,
                    system_suspended,
                    &mut recovery,
                    &mut backoff,
                    &mut reconnect_deadline,
                    &state,
                    last_attempt_finished,
                    "device_arrived",
                ) {
                    advance_reconnect(
                        &session,
                        &preferred_device_id,
                        system_suspended,
                        &mut backoff,
                        &mut reconnect_deadline,
                        &state,
                        last_attempt_finished,
                        &mut suppressed_promotions,
                        "device_arrived",
                    );
                }
            }
            WorkerMessage::LinkConnectedObserved => {
                // 链路从 disconnected 变为 connected（尝试期外的恢复信号）：
                // 与设备到达同一判定——只提前，不门控、不新增等待。
                if !assist_paused_reconnect(
                    &session,
                    &preferred_device_id,
                    system_suspended,
                    &mut recovery,
                    &mut backoff,
                    &mut reconnect_deadline,
                    &state,
                    last_attempt_finished,
                    "link_connected",
                ) {
                    advance_reconnect(
                        &session,
                        &preferred_device_id,
                        system_suspended,
                        &mut backoff,
                        &mut reconnect_deadline,
                        &state,
                        last_attempt_finished,
                        &mut suppressed_promotions,
                        "link_connected",
                    );
                }
            }
            WorkerMessage::CastActivityReconnect => {
                // Chromecast ETW 按键活动：与真实按键同源（非自身诱发的 arrival），
                // 暂停中的链路立即恢复一个有限窗口；未暂停时同样可提前退避。
                if !assist_paused_reconnect(
                    &session,
                    &preferred_device_id,
                    system_suspended,
                    &mut recovery,
                    &mut backoff,
                    &mut reconnect_deadline,
                    &state,
                    last_attempt_finished,
                    "cast_etw",
                ) {
                    advance_reconnect(
                        &session,
                        &preferred_device_id,
                        system_suspended,
                        &mut backoff,
                        &mut reconnect_deadline,
                        &state,
                        last_attempt_finished,
                        &mut suppressed_promotions,
                        "cast_etw",
                    );
                }
            }
            WorkerMessage::Control {
                connection_generation: message_generation,
                bytes,
            } => {
                if message_generation == connection_generation {
                    if let Some(active) = session.as_mut() {
                        if active.model == RemoteModel::Chromecast {
                            active.chromecast_voice.set_mode(chromecast_mode_for(
                                &link_key,
                                &chromecast_voice_modes,
                                &chromecast_voice_mode,
                            ));
                        }
                    }
                    let was_streaming = pipeline.state() == VoiceSessionState::Streaming;
                    // 会话号要在处理 STOP 之前取：收尾会把它清掉。
                    let level_session = pipeline
                        .session_id()
                        .map_or_else(|| "unknown".to_owned(), |id| id.to_string());
                    handle_control(
                        &link_key,
                        &mut session,
                        &mut pipeline,
                        &state,
                        &audio,
                        &send_input,
                        &voice_hold_hotkey,
                        &voice_input_tool,
                        &mut typeless_tap,
                        &mut held_hotkey,
                        &mut held_virtual_hid,
                        virtual_hid.as_deref(),
                        &usage,
                        &mut active_voice_samples,
                        &mut extend_deadline,
                        &mut last_voice_audio_at,
                        &mut voice_stream_started_at,
                        &mut active_ime_epoch,
                        &sender,
                        &voice_session_epoch,
                        &transcript_capture,
                        &mut transcript_pending_started,
                        &mut voice_level,
                        &bytes,
                    );
                    // 正常收尾（StreamStopped 等）：本轮电平在此落盘。
                    if was_streaming && pipeline.state() != VoiceSessionState::Streaming {
                        voice_level.log_and_reset(&level_session, "stopped");
                    }
                    let phase = lock(&state).phase;
                    if phase != ConnectionPhase::AwaitingCapabilities {
                        capabilities_deadline = None;
                    }
                    if phase == ConnectionPhase::Ready {
                        backoff.reset();
                        lock(&state).reconnect_attempt = 0;
                        recovery.note_connected(Instant::now());
                    }
                    if phase == ConnectionPhase::Failed {
                        let error = lock(&state)
                            .last_error
                            .clone()
                            .unwrap_or_else(|| "ATVV 能力确认失败".to_owned());
                        if let Err(cleanup_error) = invalidate_connection(
                            &mut session,
                            &mut pipeline,
                            &audio,
                            &send_input,
                            &mut typeless_tap,
                            &mut held_hotkey,
                            &mut held_virtual_hid,
                            &mut connection_generation,
                            &usage,
                        ) {
                            keep_reconnecting_after_cleanup_failure(
                                &state,
                                &mut preferred_device_id,
                                &mut backoff,
                                &mut recovery,
                                &mut reconnect_deadline,
                                &cleanup_error,
                            );
                            continue;
                        }
                        recovery.note_disconnected(Instant::now());
                        if preferred_device_id.is_some() && !system_suspended {
                            schedule_reconnect(
                                &state,
                                &mut backoff,
                                &mut recovery,
                                &mut reconnect_deadline,
                                &error,
                            );
                        }
                    }
                }
                sync_chromecast_voice_policy(&session);
            }
            WorkerMessage::Audio {
                connection_generation: message_generation,
                epoch,
                bytes,
            } => {
                if message_generation == connection_generation
                    && session
                        .as_ref()
                        .is_some_and(|active| active.audio_epoch.load(Ordering::Acquire) == epoch)
                {
                    handle_audio(
                        &mut session,
                        &mut pipeline,
                        &state,
                        &audio,
                        &send_input,
                        &mut typeless_tap,
                        &mut held_hotkey,
                        &mut held_virtual_hid,
                        &mut active_voice_samples,
                        &gain_db,
                        &mut voice_gain_log,
                        &mut last_voice_audio_at,
                        &bytes,
                        &usage,
                        &transcript_capture,
                        &mut voice_level,
                    );
                }
            }
            WorkerMessage::ConnectionChanged {
                connection_generation: message_generation,
                status,
            } => {
                let now = Instant::now();
                let session_ms = disconnect_loop.session_elapsed(now);
                let phase = lock(&state).phase;
                gatt_note(format!(
                    "ble_link phase=changed connection_generation={message_generation} status={status:?} stale={} session_ms={} phase={}",
                    message_generation != connection_generation,
                    session_ms.map_or_else(
                        || "unknown".to_owned(),
                        |duration| duration.as_millis().to_string()
                    ),
                    connection_phase_label(phase)
                ));
                if message_generation == connection_generation
                    && status == BluetoothConnectionStatus::Disconnected
                {
                    log_link_context(
                        &session,
                        &state,
                        now,
                        connection_generation,
                        system_suspended,
                    );
                    capabilities_deadline = None;
                    // 设备侧掉链才进入循环判定（睡眠/退出走各自分支清零）。
                    // 这里只计数与落日志，不改变任何恢复行为。
                    if let Some(report) =
                        disconnect_loop.on_disconnected(now, DisconnectCause::LinkLost)
                    {
                        note_disconnect_loop(report);
                    }
                    if let Err(error) = invalidate_connection(
                        &mut session,
                        &mut pipeline,
                        &audio,
                        &send_input,
                        &mut typeless_tap,
                        &mut held_hotkey,
                        &mut held_virtual_hid,
                        &mut connection_generation,
                        &usage,
                    ) {
                        keep_reconnecting_after_cleanup_failure(
                            &state,
                            &mut preferred_device_id,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            &error,
                        );
                        continue;
                    }
                    recovery.note_disconnected(now);
                    if preferred_device_id.is_some() && !system_suspended {
                        schedule_reconnect(
                            &state,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            "小米语音遥控器蓝牙连接已断开",
                        );
                    } else {
                        let mut snapshot = lock(&state);
                        snapshot.phase = ConnectionPhase::Disconnected;
                        apply_input_connection_phase(snapshot.phase);
                        snapshot.voice_state = VoiceSessionState::Idle;
                        snapshot.last_error = Some("小米语音遥控器蓝牙连接已断开".to_owned());
                    }
                }
            }
            WorkerMessage::ConnectionParametersChanged {
                connection_generation: message_generation,
                observation,
            } => {
                gatt_note(format!(
                    "{} dev={link_key}",
                    connection_params_event_note(
                        message_generation,
                        connection_generation,
                        session.is_some(),
                        observation,
                    )
                ));
            }
            WorkerMessage::RemoteThroughputPolicyChanged => {
                apply_remote_throughput_policy(&mut session);
                sync_chromecast_voice_policy(&session);
            }
            WorkerMessage::CallbackError {
                connection_generation: message_generation,
                error,
            } => {
                if message_generation == connection_generation {
                    capabilities_deadline = None;
                    // 回调链读取失败同样意味着这一代会话结束（下面会 invalidate
                    // 并重连），按设备侧掉链计入循环判据——否则"只以 GATT 回调
                    // 失败形式表现的掉线"永远不进统计。`on_disconnected` 会取走
                    // 连接起点，紧随其后的 `ConnectionStatusChanged` 不会重复计数。
                    if let Some(report) =
                        disconnect_loop.on_disconnected(Instant::now(), DisconnectCause::LinkLost)
                    {
                        note_disconnect_loop(report);
                    }
                    if let Err(cleanup_error) = invalidate_connection(
                        &mut session,
                        &mut pipeline,
                        &audio,
                        &send_input,
                        &mut typeless_tap,
                        &mut held_hotkey,
                        &mut held_virtual_hid,
                        &mut connection_generation,
                        &usage,
                    ) {
                        keep_reconnecting_after_cleanup_failure(
                            &state,
                            &mut preferred_device_id,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            &cleanup_error,
                        );
                        continue;
                    }
                    recovery.note_disconnected(Instant::now());
                    if preferred_device_id.is_some() && !system_suspended {
                        // `error` 是回调链里的字符串（GATT 通知读取失败），
                        // 属于链路异常而非用户可操作事项，统一附"正在自动重试"。
                        schedule_reconnect(
                            &state,
                            &mut backoff,
                            &mut recovery,
                            &mut reconnect_deadline,
                            &format!("{error}；正在自动重试…"),
                        );
                    } else {
                        *lock(&state) = failed_snapshot(error);
                        apply_input_connection_phase(ConnectionPhase::Failed);
                    }
                }
            }
            WorkerMessage::BatteryRead {
                connection_generation: message_generation,
                reading,
            } => {
                if !crate::battery::apply_reading(
                    &mut lock(&state),
                    connection_generation,
                    message_generation,
                    reading,
                ) {
                    gatt_note(
                        "remote_battery phase=apply result=ignored reason=stale_connection"
                            .to_owned(),
                    );
                }
            }
            WorkerMessage::SystemSuspended => {
                // 睡眠/唤醒此前在诊断日志里完全不可见，而 2026-09-15 实测
                // 到"S3 恢复后 1 秒内出现 windows_resource_exhausted"的高相关
                // 现象（8 次 S3 中有 2 次紧邻爆发起点）。这里落一条带资源
                // 采样的记录，使"复发点 vs 系统唤醒"可从应用日志直接对齐。
                gatt_note(crate::resource_probe::resource_probe_note(
                    "system_suspend",
                    "action=entering_sleep",
                ));
                system_suspended = true;
                suspended_was_connected = session.is_some()
                    || matches!(
                        lock(&state).phase,
                        ConnectionPhase::AwaitingCapabilities
                            | ConnectionPhase::Ready
                            | ConnectionPhase::Streaming
                            | ConnectionPhase::Draining
                    );
                // 睡眠是预期断开：清零循环计数（不能让"睡一晚"污染判据）。
                let _ = disconnect_loop.on_disconnected(Instant::now(), DisconnectCause::Suspended);
                capabilities_deadline = None;
                reconnect_deadline = None;
                transcript_capture.cancel("system_suspended");
                transcript_pending_started = false;
                if let Err(error) = invalidate_connection(
                    &mut session,
                    &mut pipeline,
                    &audio,
                    &send_input,
                    &mut typeless_tap,
                    &mut held_hotkey,
                    &mut held_virtual_hid,
                    &mut connection_generation,
                    &usage,
                ) {
                    keep_reconnecting_after_cleanup_failure(
                        &state,
                        &mut preferred_device_id,
                        &mut backoff,
                        &mut recovery,
                        &mut reconnect_deadline,
                        &error,
                    );
                    continue;
                }
                let previous = lock(&state).clone();
                *lock(&state) = ConnectionSnapshot {
                    phase: ConnectionPhase::Suspended,
                    remote_name: previous.remote_name,
                    remote_model: previous.remote_model,
                    remote_token: previous.remote_token,
                    last_error: Some("Windows 已进入睡眠，小米语音遥控器资源已释放".to_owned()),
                    ..ConnectionSnapshot::default()
                };
                apply_input_connection_phase(ConnectionPhase::Suspended);
            }
            WorkerMessage::SystemResumed => {
                // 无条件记录本次唤醒（含"未配对到 suspend"的情形，如应用在
                // 睡眠期间被拉起）：唤醒时刻的进程/系统资源快照是判断
                // "0x80070008 是否由睡眠周期引入"的关键对照。
                gatt_note(crate::resource_probe::resource_probe_note(
                    "system_resume",
                    &format!("tracked_suspend={system_suspended}"),
                ));
                if !system_suspended {
                    continue;
                }
                system_suspended = false;
                backoff.reset();
                let was_connected = std::mem::take(&mut suspended_was_connected);
                if preferred_device_id.is_some() {
                    let now = Instant::now();
                    if was_connected {
                        recovery.start_episode(now);
                    } else {
                        // 对齐 Mac：系统唤醒是生命周期事件而非失败握手，即使自动
                        // 恢复预算已耗尽（paused）也必须给一次新的有限恢复窗口。
                        recovery.resume_after_suspend(now);
                    }
                    reconnect_deadline = Some(now);
                    let previous = lock(&state).clone();
                    *lock(&state) = ConnectionSnapshot {
                        phase: ConnectionPhase::Reconnecting,
                        remote_name: previous.remote_name,
                        remote_model: previous.remote_model,
                        remote_token: previous.remote_token,
                        // 这一轮重连的成因是睡眠恢复：界面据此把「删除配对」
                        // 推到更晚（遥控器多半只是睡着了），见
                        // `RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME`。
                        resumed_from_sleep: true,
                        last_error: Some("Windows 已恢复，正在重新连接小米语音遥控器".to_owned()),
                        ..ConnectionSnapshot::default()
                    };
                    apply_input_connection_phase(ConnectionPhase::Reconnecting);
                } else {
                    *lock(&state) = ConnectionSnapshot::default();
                    apply_input_connection_phase(ConnectionPhase::Idle);
                }
            }
            WorkerMessage::Shutdown { ack } => {
                let _ = disconnect_loop.on_disconnected(Instant::now(), DisconnectCause::Shutdown);
                release_voice_hold_hotkey(&send_input, &mut held_hotkey);
                release_virtual_hid_hold_async(&mut held_virtual_hid, "shutdown");
                crate::ime_switch::finish_active_voice_session();
                // Typeless 第一次点按成功后可能仍在录音，退出前必须补第二次点按。
                abort_typeless_tap(&mut typeless_tap, &send_input, &audio);
                usage.finish_voice_session();
                let _ = audio.interrupt_session();
                let _ = close_session(&mut session);
                pipeline.interrupt();
                // 回执放在清理之后：退出路径据此确认 `ble_session_cleanup` 已落盘。
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
                break;
            }
        }
    }
}

/// 断连循环的结构化取证行（2026-10-20）：同一轮循环只落一条。
///
/// 字段刻意带上同一次开机的 `boot_type` / `fast_startup_enabled`：现场故障只在
/// hiberboot 开机出现，但"只在"这个结论必须靠完整启动的**对照样本**才能成立，
/// 所以两类开机都要记录，而不是识别到 hiberboot 才记。
fn note_disconnect_loop(report: LoopReport) {
    gatt_note(format!(
        "ble_disconnect_loop phase=detected short_sessions={} window_s={} session_max_s={} {} action=log_only",
        report.short_sessions,
        report.window.as_secs(),
        crate::disconnect_loop::SHORT_SESSION_MAX.as_secs(),
        crate::boot_type::boot_context_fields(),
    ));
}

/// 连接相位 → 门控"遥控器在线"判定：常驻抑制键（Home/TV"遥控器优先"，
/// key_gate.rs）仅在线时接管原生输入；离线（含 Connecting/Discovering 建
/// 链途中、Failed、Disconnected、Suspended）恢复物理键盘原生透传。
/// Reconnecting 视为在线：短暂断链期间保持接管稳定，避免遥控器按压在
/// 重连间隙退回双响应（2026-09-07 方案 C 落地决策）。
fn gate_remote_connected(phase: ConnectionPhase) -> bool {
    matches!(
        phase,
        ConnectionPhase::AwaitingCapabilities
            | ConnectionPhase::Ready
            | ConnectionPhase::Streaming
            | ConnectionPhase::Draining
            | ConnectionPhase::Reconnecting
    )
}

/// 同步连接相位到普通按键门控与语音 F5 保护。语音保护只覆盖可能收到
/// 遥控器原生 F5、但 ATVV 会话尚未就绪的短暂建链窗口；稳定在线后继续由
/// GATT 0x04 前置信号精确武装，失败/挂起/主动断开时不占用实体键盘 F5。
///
/// 多遥控器（2026-12-24）：worker 线程按设备聚合「任一在线即在线」，
/// 不再由单个设备的相位直接覆盖全局；没有 link 上下文（测试/直接调用）时
/// 保持旧的全局直写。
fn apply_input_connection_phase(phase: ConnectionPhase) {
    if current_link_context(|context| context.aggregate.set_phase(&context.key, phase)).is_some() {
        return;
    }
    crate::key_gate::set_remote_connected(gate_remote_connected(phase));
    crate::key_suppressor::set_link_guard_active(voice_link_guard_active(phase));
}

fn voice_link_guard_active(phase: ConnectionPhase) -> bool {
    matches!(
        phase,
        ConnectionPhase::Connecting
            | ConnectionPhase::Discovering
            | ConnectionPhase::AwaitingCapabilities
            | ConnectionPhase::Reconnecting
    )
}

fn nearest_deadline(left: Option<Instant>, right: Option<Instant>) -> Option<Instant> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(deadline), None) | (None, Some(deadline)) => Some(deadline),
        (None, None) => None,
    }
}

/// 语音流是否已静默到必须收尾（纯判定，供单测与超时分支共用）。
///
/// `last_audio_at == None` 仍判 true：进入 Streaming 后一帧音频都没到，
/// 说明开麦/链路从未真正工作，继续等 STOP 只会让 UI 和修饰键永久卡住。
fn voice_stream_stalled(
    state: VoiceSessionState,
    last_audio_at: Option<Instant>,
    now: Instant,
    timeout: Duration,
) -> bool {
    state == VoiceSessionState::Streaming
        && last_audio_at.map_or(true, |last| now.saturating_duration_since(last) >= timeout)
}

/// ATVV 的流开始控制帧（`04 ...`）。用于在收到新的按下时识别
/// “上一轮 STOP 已丢失、用户又按了一次”的场景。
fn is_stream_start(bytes: &[u8]) -> bool {
    bytes.first() == Some(&0x04)
}

/// 连续失败后是否做一次空口探测（纯逻辑，单测覆盖）。
///
/// 第 1 次重连（约 10 秒）就出第一次结论，之后每 10 次采样一次，避免每次失败
/// 都扫无线电（2026-12-11：原第 5 次约 102 秒才提示，用户前 100 秒无信息）。
///
/// **睡眠恢复的第 1 轮（attempt 0）也要探测**（2026-12-11 20:15 现场）：第 1 轮
/// 不探测时，13.4 秒的盲连 + 2 秒等待 + 第 2 轮的 2.5 秒扫描，让「按一下任意键」
/// 拖到唤醒后 18 秒；先扫描则 2.5～3 秒就能出结论（见到目标时提前收敛）。
fn should_probe_advertisement(
    reconnecting: bool,
    reconnect_attempt: u32,
    resumed_from_sleep: bool,
) -> bool {
    if !reconnecting {
        return false;
    }
    if resumed_from_sleep && reconnect_attempt == 0 {
        return true;
    }
    reconnect_attempt == ADVERTISEMENT_PROBE_FIRST_ATTEMPT
        || (reconnect_attempt > ADVERTISEMENT_PROBE_FIRST_ATTEMPT
            && reconnect_attempt % ADVERTISEMENT_PROBE_INTERVAL == 0)
}

/// 本轮是否必须先扫描（纯逻辑，单测覆盖）。
///
/// 缺席态下**每一轮**都要有本轮的扫描结论：结论决定这一轮开不开门
/// （见 `attempt_connection` 的 `target_absent_gate`）。没有结论就开门会退回
/// 13.4 秒的盲开门空转；其余轮次沿用 `should_probe_advertisement` 的节律。
fn probe_due_now(
    reconnecting: bool,
    reconnect_attempt: u32,
    resumed_from_sleep: bool,
    absent_known: bool,
) -> bool {
    reconnecting
        && (absent_known
            || should_probe_advertisement(reconnecting, reconnect_attempt, resumed_from_sleep))
}

/// 下一次尝试是否维持「遥控器不在空口」标记（纯判定，单测覆盖）。
///
/// 本次探测给出结论就以探测为准（看到目标、或无线电全静默，都会清掉旧标记——
/// 后者指向适配器而不是遥控器休眠）；本次没探测则沿用旧结论，直到连接成功
/// （快照按默认值重建）或新的探测改写它。
fn next_remote_absent(probe: Option<bool>, previous: Option<&ConnectionSnapshot>) -> bool {
    probe.unwrap_or_else(|| previous.is_some_and(|snapshot| snapshot.remote_absent))
}

/// 重连尝试开始时是否沿用上一轮的「Windows 拒绝访问」标记（纯判定，单测覆盖）。
///
/// 每次尝试都会按默认值重建快照；若这里不沿用，排查卡会在每次重试（数秒）
/// 期间反复消失又出现。连接成功后快照正常重建（`false`），本轮失败的具体
/// 错误再经 [`record_connection_failure_kind`] 改写它。
fn next_gatt_access_denied(previous: Option<&ConnectionSnapshot>, reconnecting: bool) -> bool {
    reconnecting && previous.is_some_and(|snapshot| snapshot.gatt_access_denied)
}

/// 把本轮失败的类别写回快照，并在「Windows 拒绝访问」状态翻转时落取证行。
///
/// 现场（issue #621）：完整重启后链路 connected、普通按键正常、ATVV 服务发现
/// 成功，但特征枚举持续返回 `gatt_access_denied`（status 3），5 条访问路径
/// 全部失败，删配对重配才恢复。`observed` / `cleared` 两行用于日志里直接
/// 定位这段状态从何时开始、被什么错误打断。
fn record_connection_failure_kind(
    state: &Arc<Mutex<ConnectionSnapshot>>,
    error: &PlatformError,
    connection_generation: u64,
) {
    let denied = matches!(error, PlatformError::GattAccessDenied(_));
    let mut snapshot = lock(state);
    let previous = snapshot.gatt_access_denied;
    snapshot.gatt_access_denied = denied;
    let attempt = snapshot.reconnect_attempt;
    drop(snapshot);
    if denied && !previous {
        gatt_note(format!(
            "ble_access_denied phase=observed connection_generation={connection_generation} attempt={attempt} error_domain=bluetooth error_code=gatt_access_denied retryable=true"
        ));
    } else if !denied && previous {
        gatt_note(format!(
            "ble_access_denied phase=cleared connection_generation={connection_generation} attempt={attempt} next_error_code={}",
            ble_error_code(error)
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn attempt_connection(
    device_id: &str,
    reconnecting: bool,
    reconnect_attempt: u32,
    sender: &Sender<WorkerMessage>,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    audio: &AudioRuntime,
    send_input: &SendInputRuntime,
    typeless_tap: &mut TypelessTap,
    held_hotkey: &mut Option<HeldVoiceHotkey>,
    held_virtual_hid: &mut Option<VoiceVirtualHold>,
    session: &mut Option<BleSession>,
    pipeline: &mut AtvvVoicePipeline,
    connection_generation: &mut u64,
    capabilities_deadline: &mut Option<Instant>,
    usage: &Arc<UsageCounters>,
) -> Result<ConnectionSnapshot, PlatformError> {
    let attempt_started = Instant::now();
    // 成因只在重连链上沿用：主动连接（`reconnecting=false`）一律按非睡眠恢复处理，
    // 否则一次睡醒之后的所有后续断连都会用更高的排查门槛。
    let resumed_from_sleep = reconnecting && lock(state).resumed_from_sleep;
    gatt_note(format!(
        "ble_connect phase=requested reconnecting={reconnecting} attempt={reconnect_attempt} resumed_from_sleep={resumed_from_sleep}"
    ));
    // 连续失败达到诊断阈值时做一次被动空口扫描（2026-11-25）：只读，不改变
    // 重连/GATT 决策；用于区分「遥控器不在空口」与「在空口但 Windows 连不上」。
    // 探测结论同时写进快照（2026-12-09），界面据此显示“按一下遥控器任意键”的唤醒提示。
    //
    // **扫描必须排在 `invalidate_connection` 之前**（2026-12-12 00:42 现场）：
    // 缺席态是每秒一轮的连续扫描，若先清理会话，每一轮都会落一条
    // `audio_session action=interrupt` 并重建链路对象——纯扫描轮次不该碰会话状态。
    let mut probed_remote_absent: Option<bool> = None;
    // 睡眠恢复的第 1 轮：见到目标就立刻收敛，别为了凑满窗口多等 2 秒。
    let stop_probe_on_target = resumed_from_sleep && reconnect_attempt == 0;
    // 已确认缺席时每轮都要重新扫描（2026-12-11 20:15 现场）：这一轮的扫描结论
    // 决定「要不要开门」——没有新结论就不能开门，否则又退回盲开。
    let absent_known = reconnecting && lock(state).remote_absent;
    // 「遥控器此刻确实在工作」：最近 3 秒内 Raw Input 真的见到遥控器按键。比
    // `key_gate::listener_active()`（HID 设备节点是否绑定）严格——遥控器睡着时
    // 节点仍可能在，那时开门只会空转 10.9 秒（2026-12-12 08:05 现场）。
    // 命中时不做扫描直接开门：用户已经在按了，缺的是链路而不是证据。
    //
    // 2026-12-13 起**任意按键**都算（原先只认语音键）：用户按的是 OK 键，而界面
    // 提示写的是「按一下遥控器任意键唤醒」，两者必须一致，否则这句话在非恢复链上
    // 失效——广播缺席时按 OK 键仍被缺席门跳过。
    let remote_active_recently = remote_activity_within(REMOTE_ACTIVITY_WINDOW);
    if !remote_active_recently
        && probe_due_now(
            reconnecting,
            reconnect_attempt,
            resumed_from_sleep,
            absent_known,
        )
    {
        spawn_adapter_capability_probe(AdapterProbeTrigger::FailureStreak {
            attempt: reconnect_attempt,
        });
        if let Some(address) = bluetooth_address_from_device_id(device_id) {
            // 缺席态用短窗口：这一轮本来就不开门，扫描只为「见到广告立即连」。
            let probe_window = if absent_known {
                advertisement_probe::PROBE_WINDOW_ABSENT
            } else {
                advertisement_probe::PROBE_WINDOW
            };
            match advertisement_probe::probe_with_timeout(
                reconnect_attempt,
                address,
                stop_probe_on_target || absent_known,
                probe_window,
                "failure_streak",
            ) {
                Ok(observation) => {
                    probed_remote_absent = Some(observation.target_absent());
                    gatt_note(advertisement_probe::probe_note(&observation));
                }
                Err(failure) => {
                    gatt_note(advertisement_probe::probe_failure_note(
                        reconnect_attempt,
                        failure,
                    ));
                }
            }
        } else {
            gatt_note(advertisement_probe::probe_skipped_note(reconnect_attempt));
        }
    }
    // 探测已证明「无线电在工作、遥控器不在广播」时**不再开门**（2026-12-11 20:15）。
    //
    // 一轮盲开门的实测成本是 13.4 秒（5.7 秒建链 + 7.7 秒服务发现超时），而目标
    // 不在广播时这一轮必定空转；用户按键唤醒遥控器的那一刻，我们只要在扫描里
    // 见到它的广告就能在 0.1 秒内把门打开。因此缺席态改为「先扫描、见到才开门」。
    // 探测失败（拿不到结论）时保持旧行为，开门兜底，避免扫描不可用导致死循环。
    //
    // **例外：遥控器刚有真实按键时不许跳过**（2026-12-12 14:26 现场，P0 回归）：
    // 遥控器被 Windows 自己连上后就不再广播，扫描必然一直报 `target_absent`；
    // 此时跳过开门会永远连不上，而 `link_guard` 又把用户按键全部吞掉。
    // 判据最初用「最近 3 秒内见过语音键」而不是 HID 节点存在，因为当时以为
    // `key_gate::listener_active()` 会残留（08:05 现场读成「HID 在场但 GATT
    // 不可达，开门 10.9 秒全空转」）。**2026-12-20 根因修正**：残留是
    // raw_input 在位状态维护的断点造成的（到达不置 `binding_present`、审计缺失
    // 分支提前 return 漏关 `listener_active`），修好后方可把 HID 在位当作
    // 「遥控器醒着」的真实状态——它不再广播时只有这个状态能把醒着判成在场，
    // 不能等用户按第二次键。08:05 类场景改由失败后的退避节奏兜住。
    //
    // 另外保留一条时间兜底（仅最后保险，本次修复不依赖它）：连续跳过超过
    // `GATE_MAX_SKIPS_BEFORE_DOOR` 后恢复开门，避免所有在场信号都缺失时永久卡死。
    //
    // 2026-12-14：恢复链的后续轮次（attempt ≥ 1）也走缺席门——8.7 秒盲开门会把
    // 按键唤醒的短广播一起吞掉。但恢复后的第 1 轮（attempt 0）必须照旧开门：
    // 2026-12-14 晚真机复位实测，34 秒全部跳过、零连接请求，遥控器的**静默重连**
    // （全程零广告）没有门可接，只能按键；旧包同样场景 3.4 秒自动连上。
    // 详见 `should_skip_absent_connect` 的注释。
    // HID 接口此刻在位 = 遥控器在无线电上（Raw Input 绑定着唯一遥控器 HID），
    // 是状态不是时间窗：在缺席门里直接否决跳过（2026-12-20 现场：合盖唤醒后
    // 缺席门把 HID 已回来的遥控器判成缺席，空扫 6 轮等第二次按键，共 19.5 秒）。
    let remote_hid_present = reconnecting && crate::key_gate::listener_active();
    let would_skip_without_hid = should_skip_absent_connect(
        reconnecting,
        probed_remote_absent,
        remote_active_recently,
        false,
        resumed_from_sleep,
        reconnect_attempt,
    );
    let skip_absent_gate = should_skip_absent_connect(
        reconnecting,
        probed_remote_absent,
        remote_active_recently,
        remote_hid_present,
        resumed_from_sleep,
        reconnect_attempt,
    );
    if would_skip_without_hid && remote_hid_present {
        gatt_note(format!(
            "ble_connect evidence=remote_hid_present attempt={reconnect_attempt} gate_open=true"
        ));
    }
    if skip_absent_gate {
        let skip_error =
            PlatformError::GattUnreachable("遥控器当前不在空口广播，本轮跳过开连接门".to_owned());
        gatt_note(format!(
            "ble_connect phase=skipped reason=target_absent_gate attempt={reconnect_attempt} elapsed_ms={}",
            attempt_started.elapsed().as_millis()
        ));
        // 标记「这次失败是扫描门跳过的，不是真的连不上」：调用方据此改用短间隔
        // 连续扫描，而不是按 2/3 秒退避空等（2026-12-11 22:51 现场）。
        GATE_SKIPPED.store(true, std::sync::atomic::Ordering::Relaxed);
        return Err(skip_error);
    }
    invalidate_connection(
        session,
        pipeline,
        audio,
        send_input,
        typeless_tap,
        held_hotkey,
        held_virtual_hid,
        connection_generation,
        usage,
    )?;
    let previous = reconnecting.then(|| lock(state).clone());
    *lock(state) = ConnectionSnapshot {
        phase: if reconnecting {
            ConnectionPhase::Reconnecting
        } else {
            ConnectionPhase::Connecting
        },
        remote_name: previous
            .as_ref()
            .and_then(|snapshot| snapshot.remote_name.clone()),
        remote_model: previous
            .as_ref()
            .map_or(RemoteModel::Unknown, |snapshot| snapshot.remote_model),
        // 令牌在**每一次尝试建立连接时**都重新带上（2026-10-13 现场）：它只由目标设备 id
        // 决定，与连接阶段无关；重建快照时若不带，界面就认不出"已连接那一支"是哪一行。
        remote_token: Some(crate::device_token(device_id)),
        reconnect_attempt,
        remote_absent: next_remote_absent(probed_remote_absent, previous.as_ref()),
        resumed_from_sleep,
        gatt_access_denied: next_gatt_access_denied(previous.as_ref(), reconnecting),
        ..ConnectionSnapshot::default()
    };
    apply_input_connection_phase(if reconnecting {
        ConnectionPhase::Reconnecting
    } else {
        ConnectionPhase::Connecting
    });

    let connected = match BleSession::connect(
        device_id,
        sender.clone(),
        state,
        *connection_generation,
        reconnecting,
        reconnect_attempt,
        probed_remote_absent,
    ) {
        Ok(connected) => connected,
        Err(error) => {
            gatt_note(format!(
                "ble_connect phase=completed terminal_result=failed reconnecting={reconnecting} attempt={reconnect_attempt} error_domain=bluetooth error_code={} retryable=true elapsed_ms={}",
                ble_error_code(&error),
                attempt_started.elapsed().as_millis()
            ));
            return Err(error);
        }
    };
    let snapshot = ConnectionSnapshot {
        phase: ConnectionPhase::AwaitingCapabilities,
        remote_name: Some(connected.name.clone()),
        remote_model: connected.model,
        remote_token: Some(crate::device_token(device_id)),
        reconnect_attempt,
        ..ConnectionSnapshot::default()
    };
    *lock(state) = snapshot.clone();
    apply_input_connection_phase(snapshot.phase);
    *session = Some(connected);
    apply_remote_throughput_policy(session);
    sync_chromecast_voice_policy(session);
    *capabilities_deadline = Some(Instant::now() + CAPABILITIES_TIMEOUT);
    gatt_note(format!(
        "ble_connect phase=completed terminal_result=passed reconnecting={reconnecting} attempt={reconnect_attempt} next_phase=awaiting_capabilities elapsed_ms={}",
        attempt_started.elapsed().as_millis()
    ));
    Ok(snapshot)
}

fn ble_error_code(error: &PlatformError) -> &'static str {
    match error {
        PlatformError::WindowsApi(message)
            if message.contains("内存资源不足")
                || message
                    .to_ascii_lowercase()
                    .contains("not enough memory resources") =>
        {
            "windows_resource_exhausted"
        }
        // E_ABORT（0x80004004）：与资源耗尽是同一僵死态的另一种出口
        // （2026-09-16 现场：两者交替出现，恢复手段同样无效——见
        // ATTRIBUTION.md「2026-09-16 A/B 对照」与
        // Testing/WindowsBleResourceRecovery.md）。
        PlatformError::WindowsApi(message)
            if message.contains("已中止操作")
                || message.to_ascii_lowercase().contains("aborted") =>
        {
            "winrt_operation_aborted"
        }
        PlatformError::WindowsApi(_) => "windows_api_failed",
        PlatformError::VoiceServiceMissing => "service_missing",
        PlatformError::VoiceCharacteristicMissing(_) => "characteristic_missing",
        // 2026-09-22：GATT 状态按语义细分，不再一律压成 gatt_status_failed。
        // 状态 1（Unreachable，遥控器不在线）与状态 3（AccessDenied，权限层）
        // 是完全不同的故障层，必须能在日志里区分（P0-1）。
        PlatformError::GattUnreachable(_) => "gatt_unreachable",
        PlatformError::GattProtocolError(_) => "gatt_protocol_error",
        PlatformError::GattAccessDenied(_) => "gatt_access_denied",
        PlatformError::Gatt(_) => "gatt_status_failed",
        PlatformError::Protocol(_) => "protocol_failed",
        PlatformError::BleCleanup(_) => "cleanup_failed",
        PlatformError::OperationTimedOut => "operation_timed_out",
        _ => "platform_failed",
    }
}

/// `ConnectionStatus` 的稳定日志 token（issue #104，2026-11-19）。
///
/// `gatt_status=1` 只说明对端不可达；要区分"Windows 自己认为链路还在，但 GATT
/// 服务发现失败"与"链路根本不在"，必须在失败瞬间记录系统侧的链路状态。
/// 读不到状态时写 `unknown`，不猜测。
fn link_status_token(status: Option<BluetoothConnectionStatus>) -> &'static str {
    match status {
        Some(BluetoothConnectionStatus::Connected) => "connected",
        Some(BluetoothConnectionStatus::Disconnected) => "disconnected",
        _ => "unknown",
    }
}

/// `ConnectionPhase` 的稳定日志 token（不随 Debug 格式变化）。
fn connection_phase_label(phase: ConnectionPhase) -> &'static str {
    match phase {
        ConnectionPhase::Idle => "idle",
        ConnectionPhase::Connecting => "connecting",
        ConnectionPhase::Discovering => "discovering",
        ConnectionPhase::AwaitingCapabilities => "awaiting_capabilities",
        ConnectionPhase::Ready => "ready",
        ConnectionPhase::Streaming => "streaming",
        ConnectionPhase::Draining => "draining",
        ConnectionPhase::Reconnecting => "reconnecting",
        ConnectionPhase::Suspended => "suspended",
        ConnectionPhase::Disconnected => "disconnected",
        ConnectionPhase::Failed => "failed",
    }
}

/// `VoiceSessionState` 的稳定日志 token。
fn voice_state_token(state: VoiceSessionState) -> &'static str {
    match state {
        VoiceSessionState::Idle => "idle",
        VoiceSessionState::Streaming => "streaming",
        VoiceSessionState::Draining => "draining",
    }
}

/// 断链现场的连接参数片段：只读回最后生效值，不改变链路。
fn connection_params_context_token(observation: ConnectionParametersObservation) -> String {
    match observation {
        ConnectionParametersObservation::Observed {
            interval_units,
            latency_events,
            timeout_units,
        } => format!(
            "interval_units={interval_units} latency_events={latency_events} timeout_units={timeout_units} params_status=observed"
        ),
        ConnectionParametersObservation::Unavailable(hresult) => {
            format!("params_status=unavailable hresult=0x{hresult:08X}")
        }
        ConnectionParametersObservation::NotConnected => {
            "params_status=not_connected".to_owned()
        }
    }
}

/// 断链瞬间的只读上下文（2026-11-30）：回答“断开前链路是否还在传数据、
/// 当时生效的连接参数、语音状态、电量”，不参与任何恢复决策。
fn log_link_context(
    session: &Option<BleSession>,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    now: Instant,
    connection_generation: u64,
    system_suspended: bool,
) {
    let (last_notify_age, params) = match session.as_ref() {
        Some(active) => (
            active
                .last_notify_at
                .map(|at| now.saturating_duration_since(at).as_millis()),
            connection_params_context_token(read_connection_parameters(&active.device)),
        ),
        None => (None, "params_status=session_missing".to_owned()),
    };
    let snapshot = lock(state);
    gatt_note(format!(
        "ble_link phase=context connection_generation={connection_generation} \
         last_notify_age_ms={} notify_seen={} {params} voice_state={} battery_level={} \
         reconnect_attempt={} system_suspended={system_suspended}",
        last_notify_age.map_or_else(|| "none".to_owned(), |age| age.to_string()),
        if last_notify_age.is_some() {
            "yes"
        } else {
            "no"
        },
        voice_state_token(snapshot.voice_state),
        snapshot
            .battery_level
            .map_or_else(|| "unknown".to_owned(), |level| level.to_string()),
        snapshot.reconnect_attempt
    ));
}

/// 可选布尔能力的稳定日志 token。
fn capability_token(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

/// 蓝牙 Radio 状态的稳定日志 token；不记录 Radio 名称或适配器地址。
fn radio_state_token(state: Option<RadioState>) -> &'static str {
    match state {
        Some(RadioState::On) => "on",
        Some(RadioState::Off) => "off",
        Some(RadioState::Disabled) => "disabled",
        _ => "unknown",
    }
}

/// 适配器能力行。只记录 BLE/角色能力与 Radio 状态；不含适配器名称、地址、
/// 设备 ID 或驱动路径（LOGGING.md 隐私红线）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AdapterProbeTrigger {
    Startup,
    FailureStreak { attempt: u32 },
}

impl AdapterProbeTrigger {
    fn label(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::FailureStreak { .. } => "failure_streak",
        }
    }

    fn attempt(self) -> Option<u32> {
        match self {
            Self::Startup => None,
            Self::FailureStreak { attempt } => Some(attempt),
        }
    }
}

fn adapter_capability_note(
    trigger: AdapterProbeTrigger,
    low_energy: Option<bool>,
    central_role: Option<bool>,
    peripheral_role: Option<bool>,
    classic: Option<bool>,
    radio_state: Option<RadioState>,
    bus_type: &str,
    power_state: &str,
) -> String {
    let attempt = trigger
        .attempt()
        .map_or_else(|| "none".to_owned(), |attempt| attempt.to_string());
    format!(
        "ble_adapter phase=observed trigger={} attempt={} low_energy={} central_role={} \
         peripheral_role={} classic={} radio_state={} bus_type={bus_type} \
         power_state={power_state}",
        trigger.label(),
        attempt,
        capability_token(low_energy),
        capability_token(central_role),
        capability_token(peripheral_role),
        capability_token(classic),
        radio_state_token(radio_state)
    )
}

/// 适配器 PnP 事实：只用枚举器名与最近电源状态，不读取/记录设备实例 ID、
/// 名称、地址或驱动路径。`BluetoothAdapter.DeviceId` 只在本函数内用于定位
/// 设备节点，查询失败一律 `unknown`。
fn adapter_pnp_facts(adapter: &BluetoothAdapter) -> (String, String) {
    let Ok(device_id) = adapter.DeviceId() else {
        return ("unknown".to_owned(), "unknown".to_owned());
    };
    let Some(devinst) = devnode_from_interface_path(&device_id.to_string()) else {
        return ("unknown".to_owned(), "unknown".to_owned());
    };
    let bus_type = pnp_string_property(devinst, &DEVPKEY_Device_EnumeratorName)
        .map(|value| bus_type_token(&value).to_owned())
        .unwrap_or_else(|| "unknown".to_owned());
    let power_state = pnp_power_state(devinst).unwrap_or_else(|| "unknown".to_owned());
    (bus_type, power_state)
}

/// `BluetoothAdapter.DeviceId` 是设备接口路径（`\\?\USB#VID_...#...#{GUID}`），
/// `CM_Locate_DevNodeW` 需要实例 ID（`USB\VID_...#...`）。这里只在本地做格式
/// 转换，不记录原始路径；解析失败返回 `None`。
fn devnode_from_interface_path(interface_path: &str) -> Option<u32> {
    let stripped = interface_path
        .strip_prefix(r"\\?\")
        .unwrap_or(interface_path);
    let instance_id = adapter_instance_id(interface_path);
    for candidate in instance_id
        .iter()
        .map(String::as_str)
        .chain(std::iter::once(stripped))
    {
        let mut wide: Vec<u16> = candidate.encode_utf16().collect();
        wide.push(0);
        let mut devinst = 0u32;
        let status = unsafe {
            CM_Locate_DevNodeW(
                &mut devinst,
                PCWSTR(wide.as_ptr()),
                CM_LOCATE_DEVNODE_NORMAL,
            )
        };
        if status.0 == CR_SUCCESS.0 {
            return Some(devinst);
        }
    }
    None
}

fn adapter_instance_id(interface_path: &str) -> Option<String> {
    let stripped = interface_path
        .strip_prefix(r"\\?\")
        .unwrap_or(interface_path);
    let normalized = stripped.replace('#', "\\");
    let components: Vec<&str> = normalized
        .split('\\')
        .filter(|part| !part.is_empty())
        .collect();
    (components.len() >= 2).then(|| {
        components
            .iter()
            .take(3)
            .copied()
            .collect::<Vec<_>>()
            .join("\\")
    })
}

fn pnp_property(devinst: u32, key: &DEVPROPKEY) -> Option<(DEVPROPTYPE, Vec<u8>)> {
    let mut property_type = DEVPROPTYPE(0);
    let mut size = 0u32;
    let status =
        unsafe { CM_Get_DevNode_PropertyW(devinst, key, &mut property_type, None, &mut size, 0) };
    if (status.0 != CR_SUCCESS.0 && status.0 != CR_BUFFER_SMALL.0) || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    let status = unsafe {
        CM_Get_DevNode_PropertyW(
            devinst,
            key,
            &mut property_type,
            Some(buffer.as_mut_ptr()),
            &mut size,
            0,
        )
    };
    if status.0 != CR_SUCCESS.0 {
        return None;
    }
    buffer.truncate(size as usize);
    Some((property_type, buffer))
}

fn pnp_string_property(devinst: u32, key: &DEVPROPKEY) -> Option<String> {
    let (property_type, bytes) = pnp_property(devinst, key)?;
    if property_type.0 != DEVPROP_TYPE_STRING.0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect();
    let length = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    Some(String::from_utf16_lossy(&units[..length]))
}

fn pnp_power_state(devinst: u32) -> Option<String> {
    let (property_type, bytes) = pnp_property(devinst, &DEVPKEY_Device_PowerData)?;
    if property_type.0 != DEVPROP_TYPE_BINARY.0 || bytes.len() < size_of::<CM_POWER_DATA>() {
        return None;
    }
    let data = unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<CM_POWER_DATA>()) };
    Some(power_state_token(Some(data.PD_MostRecentPowerState.0)).to_owned())
}

fn bus_type_token(enumerator: &str) -> &'static str {
    match enumerator.trim().to_ascii_lowercase().as_str() {
        "usb" => "usb",
        "pci" | "acpi" => "internal",
        "bth" => "bth_stack",
        "sdio" => "sdio",
        _ => "unknown",
    }
}

fn power_state_token(value: Option<i32>) -> &'static str {
    match value {
        Some(1) => "d0",
        Some(2) => "d1",
        Some(3) => "d2",
        Some(4) => "d3",
        _ => "unknown",
    }
}

/// 设备访问状态的稳定 token。
fn access_status_token(status: Option<DeviceAccessStatus>) -> &'static str {
    match status {
        Some(DeviceAccessStatus::Allowed) => "allowed",
        Some(DeviceAccessStatus::DeniedByUser) => "denied_by_user",
        Some(DeviceAccessStatus::DeniedBySystem) => "denied_by_system",
        Some(DeviceAccessStatus::Unspecified) => "unspecified",
        _ => "unknown",
    }
}

/// 从 `DeviceInformation.Properties` 读取 AEP 布尔属性。AEP 在部分 Windows
/// 版本/适配器上不返回该键，调用方按 `unknown` 记录，不猜测在场状态。
fn aep_boolean(information: &DeviceInformation, key: &str) -> Option<bool> {
    let properties = information.Properties().ok()?;
    let value = properties.Lookup(&HSTRING::from(key)).ok()?;
    let value: IPropertyValue = value.cast().ok()?;
    value.GetBoolean().ok()
}

/// 每次连接尝试的访问/配对/在场快照。用于区分"只有配对记录"、"权限被拒"、
/// "设备不在场"与"链路已建立"；只记录布尔/枚举 token，不记录设备名、地址
/// 或设备 ID。
fn device_access_note(
    connection_generation: u64,
    attempt: u32,
    access_status: Option<DeviceAccessStatus>,
    is_paired: Option<bool>,
    is_present: Option<bool>,
    is_connected: Option<bool>,
    is_enabled: Option<bool>,
) -> String {
    format!(
        "ble_device phase=access connection_generation={connection_generation} attempt={attempt} access_status={} is_paired={} is_present={} is_connected={} is_enabled={}",
        access_status_token(access_status),
        capability_token(is_paired),
        capability_token(is_present),
        capability_token(is_connected),
        capability_token(is_enabled)
    )
}

/// 失败尝试期间的链路状态变化行。该观察器在设备对象创建后立即注册，
/// 早于 `service_discovery`，因此能看到 Windows 是否曾在尝试中短暂连上。
fn link_observed_note(
    connection_generation: u64,
    attempt: u32,
    status: Option<BluetoothConnectionStatus>,
    elapsed_ms: u128,
) -> String {
    format!(
        "ble_link phase=observed status={} connection_generation={connection_generation} attempt={attempt} elapsed_ms={elapsed_ms}",
        link_status_token(status)
    )
}

/// 进程启动时落一次适配器能力，不参与连接决策。
///
/// issue #104 的 1.9.5 日志只能看到“配对成功但服务发现失败”，无法判断 USB
/// 适配器是否具备 BLE 主机角色。这里只记录能力布尔与 Radio 状态；查询失败
/// 写 `unknown`，不把原始错误或适配器身份写进日志。
fn log_adapter_capabilities(trigger: AdapterProbeTrigger) {
    let observation = (|| -> Result<_, PlatformError> {
        let operation = BluetoothAdapter::GetDefaultAsync().map_err(windows_error)?;
        let adapter = wait_async(
            operation,
            ADAPTER_QUERY_TIMEOUT,
            "bluetooth_adapter_default",
        )?;
        let radio_state = adapter
            .GetRadioAsync()
            .ok()
            .and_then(|operation| {
                wait_async(operation, ADAPTER_QUERY_TIMEOUT, "bluetooth_adapter_radio").ok()
            })
            .and_then(|radio| radio.State().ok());
        let (bus_type, power_state) = adapter_pnp_facts(&adapter);
        Ok((
            adapter.IsLowEnergySupported().ok(),
            adapter.IsCentralRoleSupported().ok(),
            adapter.IsPeripheralRoleSupported().ok(),
            adapter.IsClassicSupported().ok(),
            radio_state,
            bus_type,
            power_state,
        ))
    })();
    match observation {
        Ok((
            low_energy,
            central_role,
            peripheral_role,
            classic,
            radio_state,
            bus_type,
            power_state,
        )) => {
            gatt_note(adapter_capability_note(
                trigger,
                low_energy,
                central_role,
                peripheral_role,
                classic,
                radio_state,
                &bus_type,
                &power_state,
            ));
        }
        Err(error) => gatt_note(format!(
            "ble_adapter phase=observed trigger={} attempt={} terminal_result=unavailable \
             error_domain=bluetooth error_code={} reason=adapter_unavailable",
            trigger.label(),
            trigger
                .attempt()
                .map_or_else(|| "none".to_owned(), |attempt| attempt.to_string()),
            ble_error_code(&error)
        )),
    }
}

/// 适配器能力查询放到独立短生命周期线程，避免 WinRT 卡住时拖慢 BLE
/// 工作线程的首个连接尝试。查询失败只落一条 unavailable，不影响主路径。
fn spawn_adapter_capability_probe(trigger: AdapterProbeTrigger) {
    let spawned = thread::Builder::new()
        .name("sayall-ble-adapter-log".to_owned())
        .spawn(move || {
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            if initialized {
                log_adapter_capabilities(trigger);
                unsafe { RoUninitialize() };
            } else {
                gatt_note(format!(
                    "ble_adapter phase=observed trigger={} attempt={} terminal_result=unavailable \
                     reason=winrt_init_failed",
                    trigger.label(),
                    trigger
                        .attempt()
                        .map_or_else(|| "none".to_owned(), |attempt| attempt.to_string())
                ));
            }
        });
    if spawned.is_err() {
        gatt_note(format!(
            "ble_adapter phase=observed trigger={} attempt={} terminal_result=unavailable \
             reason=probe_thread_failed",
            trigger.label(),
            trigger
                .attempt()
                .map_or_else(|| "none".to_owned(), |attempt| attempt.to_string())
        ));
    }
}

/// 多遥控器（2026-12-31）：枚举 Windows 当前已配对的蓝牙 LE 设备（不按名称过滤）。
/// 只在蓝牙无线电处于 On 时返回 `Some`；蓝牙关闭或查询失败返回 `None`，避免把
/// "蓝牙暂时关闭"误判成"用户删除了所有配对"。只写数量日志，不落地址或名称。
pub(crate) fn paired_bluetooth_devices() -> Option<BTreeMap<String, crate::PairedBluetoothDevice>> {
    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
        return None;
    }
    let _apartment = WinRtApartment;
    let result =
        (|| -> Result<Option<BTreeMap<String, crate::PairedBluetoothDevice>>, PlatformError> {
            let adapter = wait_async(
                BluetoothAdapter::GetDefaultAsync().map_err(windows_error)?,
                ADAPTER_QUERY_TIMEOUT,
                "paired_devices_adapter",
            )?;
            let radio_state = wait_async(
                adapter.GetRadioAsync().map_err(windows_error)?,
                ADAPTER_QUERY_TIMEOUT,
                "paired_devices_radio",
            )
            .ok()
            .and_then(|radio| radio.State().ok());
            if radio_state != Some(RadioState::On) {
                return Ok(None);
            }
            let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
                .map_err(windows_error)?;
            let operation =
                DeviceInformation::FindAllAsyncAqsFilter(&selector).map_err(windows_error)?;
            let devices = wait_async(
                operation,
                Duration::from_secs(3),
                "paired_devices_enumeration",
            )?;
            let count = devices.Size().map_err(windows_error)?;
            let mut paired = BTreeMap::new();
            for index in 0..count {
                let Ok(device) = devices.GetAt(index) else {
                    continue;
                };
                let Ok(id) = device.Id() else {
                    continue;
                };
                let name = device
                    .Name()
                    .map(|value| value.to_string())
                    .unwrap_or_default();
                let name = name.trim().to_owned();
                let model = remote_model_from_name(&name);
                paired.insert(
                    crate::device_token(&id.to_string()),
                    crate::PairedBluetoothDevice { model, name },
                );
            }
            gatt_note(format!(
            "ble_paired_devices action=enumerate phase=completed terminal_result=passed count={}",
            paired.len()
        ));
            Ok(Some(paired))
        })();
    result.ok().flatten()
}

/// 在设备对象创建后、服务发现前记录访问/配对状态。
fn log_device_access(device: &BluetoothLEDevice, connection_generation: u64, attempt: u32) {
    let access_status = device
        .DeviceAccessInformation()
        .ok()
        .and_then(|information| information.CurrentStatus().ok());
    let information = device.DeviceInformation().ok();
    let is_paired = information
        .as_ref()
        .and_then(|information| information.Pairing().ok())
        .and_then(|pairing| pairing.IsPaired().ok());
    let is_present = information
        .as_ref()
        .and_then(|information| aep_boolean(information, "System.Devices.Aep.IsPresent"));
    let is_connected = information
        .as_ref()
        .and_then(|information| aep_boolean(information, "System.Devices.Aep.IsConnected"));
    let is_enabled = information
        .as_ref()
        .and_then(|information| information.IsEnabled().ok());
    gatt_note(device_access_note(
        connection_generation,
        attempt,
        access_status,
        is_paired,
        is_present,
        is_connected,
        is_enabled,
    ));
}

/// 注册早期链路观察器。
///
/// `ConnectionStatusChanged` 的功能性订阅目前要等 `service_discovery` 和特征
/// 订阅成功后才建立；失败的尝试因此看不到 Windows 是否短暂连上。这里在
/// 设备对象创建后立刻注册：每次状态变化落一条 `gatt_note`，并在链路变为
/// connected 时向 worker 发 `LinkConnectedObserved` 提前重连（issue #618：
/// 首连请求挂起/失败后链路恢复，应自动重做一次完整连接，而不是等重启进程）。
/// 它不改状态机、不新增等待：`LinkConnectedObserved` 只走 `advance_reconnect`
/// 的“提前重连”路径。成功路径在 `finish` 前释放，失败路径由
/// `PendingBleConnection::cleanup` 释放，保持注册/释放配对。
fn register_link_observer(
    pending: &mut PendingBleConnection,
    connection_generation: u64,
    attempt: u32,
    sender: Sender<WorkerMessage>,
) {
    let started = Instant::now();
    let handler = TypedEventHandler::<BluetoothLEDevice, windows::core::IInspectable>::new(
        move |device, _| {
            if let Some(device) = device.as_ref() {
                let status = device.ConnectionStatus().ok();
                gatt_note(link_observed_note(
                    connection_generation,
                    attempt,
                    status,
                    started.elapsed().as_millis(),
                ));
                if status == Some(BluetoothConnectionStatus::Connected) {
                    let _ = sender.send(WorkerMessage::LinkConnectedObserved);
                }
            }
            Ok(())
        },
    );
    match pending.device().ConnectionStatusChanged(&handler) {
        Ok(token) => {
            pending.diagnostic_connection_token = Some(token);
            gatt_note(format!(
                "ble_link phase=observer terminal_result=registered connection_generation={connection_generation} attempt={attempt}"
            ));
        }
        Err(error) => gatt_note(format!(
            "ble_link phase=observer terminal_result=unavailable connection_generation={connection_generation} attempt={attempt} error_domain=bluetooth error_code=subscribe_failed hresult=0x{:08X}",
            error.code().0 as u32
        )),
    }
}

/// 连接阶段失败时的链路状态日志行。
///
/// 只含阶段、世代、尝试次数、链路状态与稳定错误码；不写设备地址、设备 ID、
/// 设备名称或原始错误文本（LOGGING.md 隐私红线）。
fn connect_link_state_note(
    stage: &'static str,
    connection_generation: u64,
    attempt: u32,
    status: Option<BluetoothConnectionStatus>,
    error: &PlatformError,
) -> String {
    format!(
        "ble_connect_link phase=failure stage={stage} connection_generation={connection_generation} attempt={attempt} link_status={} error_domain=bluetooth error_code={}",
        link_status_token(status),
        ble_error_code(error)
    )
}

fn connect_stage<T>(
    reconnecting: bool,
    attempt: u32,
    stage: &'static str,
    operation: impl FnOnce() -> Result<T, PlatformError>,
) -> Result<T, PlatformError> {
    let started = Instant::now();
    gatt_note(format!(
        "ble_connect_stage phase=requested reconnecting={reconnecting} attempt={attempt} stage={stage}"
    ));
    let result = operation();
    // `gatt_status=N` 在 GATT 状态类失败时随行落盘（2026-09-22，P0-1）：
    // 用户报"状态 3"时，直接 grep 数值即可定位，不必再读 raw_error 原文。
    let gatt_status_suffix = result
        .as_ref()
        .err()
        .and_then(gatt_status_code)
        .map(|code| format!(" gatt_status={code}"))
        .unwrap_or_default();
    gatt_note(format!(
        "ble_connect_stage phase=completed terminal_result={} reconnecting={reconnecting} attempt={attempt} stage={stage} error_domain={} error_code={} retryable={} elapsed_ms={}{gatt_status_suffix}",
        if result.is_ok() { "passed" } else { "failed" },
        if result.is_ok() { "none" } else { "bluetooth" },
        result.as_ref().err().map(ble_error_code).unwrap_or("none"),
        result.is_err(),
        started.elapsed().as_millis()
    ));
    if let Err(error) = result.as_ref() {
        // 保真落盘原始错误（含 WinRT HRESULT）。此前只落分类后的
        // `error_code`，把 0x80070008 / 0x80004004 / 其他码压成同一串，
        // 无法区分故障层——这是 2026-09-16 根因分析的首要盲区。
        gatt_note(format!(
            "ble_connect_stage phase=failure_detail stage={stage} attempt={attempt} raw_error={}",
            raw_error_text(error)
        ));
    }
    result
}

/// 失败的原始文本。平台错误文本只含 WinRT/Win32 错误描述与 HRESULT，
/// 不含设备身份、路径或用户内容（与 LOGGING.md 隐私红线一致）。
///
/// GATT 状态类错误在这里还原成稳定的技术描述：状态分类已由
/// `error_code` 与 `gatt_status=` 两个结构化字段承载，`raw_error` 只需
/// 保持历史格式 `{操作}返回状态 {N}`，跨版本对比历史日志的文本匹配才不失效。
fn raw_error_text(error: &PlatformError) -> String {
    match error {
        PlatformError::WindowsApi(message) => message.clone(),
        PlatformError::Gatt(message)
        | PlatformError::GattUnreachable(message)
        | PlatformError::GattProtocolError(message)
        | PlatformError::GattAccessDenied(message) => message.clone(),
        other => other.to_string(),
    }
}

fn invalidate_connection(
    session: &mut Option<BleSession>,
    pipeline: &mut AtvvVoicePipeline,
    audio: &AudioRuntime,
    send_input: &SendInputRuntime,
    typeless_tap: &mut TypelessTap,
    held_hotkey: &mut Option<HeldVoiceHotkey>,
    held_virtual_hid: &mut Option<VoiceVirtualHold>,
    connection_generation: &mut u64,
    usage: &UsageCounters,
) -> Result<(), PlatformError> {
    let owns_voice = voice_owned_here();
    if owns_voice {
        crate::voice_clipboard_paste::cancel();
        crate::ime_switch::finish_active_voice_session();
        // 断连 / 睡眠 / 重连：Typeless 的第一次点按若已成功，必须补第二次点按，
        // 否则它会一直占用麦克风录音，后续语音输入全部失效。
        abort_typeless_tap(typeless_tap, send_input, audio);
        usage.finish_voice_session();
    }
    *connection_generation = connection_generation.wrapping_add(1);
    release_voice_hold_hotkey(send_input, held_hotkey);
    release_virtual_hid_hold_async(held_virtual_hid, "connection_reset");
    let mut cleanup_errors = Vec::new();
    if owns_voice {
        if let Err(error) = audio.interrupt_session() {
            cleanup_errors.push(format!("音频中断：{error}"));
        }
    }
    if let Err(error) = close_session(session) {
        cleanup_errors.push(error.to_string());
    }
    pipeline.interrupt();
    *pipeline = AtvvVoicePipeline::default();
    if let Some((key, policy)) = current_link_context(|context| {
        (context.key.clone(), Arc::clone(&context.throughput_policy))
    }) {
        policy.clear_chromecast_voice(&key);
    }
    // 多遥控器（2026-12-24）：断连/切换的重置路径释放本设备的语音互斥占用。
    voice_release();
    if cleanup_errors.is_empty() {
        Ok(())
    } else {
        Err(PlatformError::BleCleanup(cleanup_errors.join("；")))
    }
}

/// 清理旧会话失败时的处理（2026-09-05 修正：旧实现直接清空首选设备并
/// **停止自动重连**，提示"本次运行已停止自动重连"——把"清理失败"升级成
/// "必须重启应用"，违反用户侧零介入原则（AGENTS.md 运维与自愈节）。
/// RC003 真机实证：链路掉线后清理失败时应用彻底躺平，直到人工重启进程
/// 才恢复）。新行为：记录清理错误并照常排定重连——下次重连的
/// invalidate_connection 会再次尝试清理（幂等），叠加清理的风险远小于
/// "停止重连=确定性人工介入"的损失。
fn pause_auto_recovery(
    state: &Arc<Mutex<ConnectionSnapshot>>,
    reconnect_deadline: &mut Option<Instant>,
    recovery: &mut RecoveryBudget,
    reason: &str,
) {
    let attempts = recovery.attempts_in_window(Instant::now());
    *reconnect_deadline = None;
    recovery.pause();
    let mut snapshot = lock(state);
    snapshot.phase = ConnectionPhase::Disconnected;
    apply_input_connection_phase(snapshot.phase);
    snapshot.capabilities = None;
    snapshot.voice_state = VoiceSessionState::Idle;
    snapshot.generation = 0;
    snapshot.remote_absent = false;
    snapshot.last_error = Some(format!("{reason}；自动连接已暂停，点击「连接」可重试"));
    gatt_note(format!(
        "ble_recovery phase=paused attempts={attempts} window_ms={} reason_code=budget_exhausted",
        AUTO_RECOVERY_WINDOW.as_millis()
    ));
}

fn keep_reconnecting_after_cleanup_failure(
    state: &Arc<Mutex<ConnectionSnapshot>>,
    preferred_device_id: &mut Option<String>,
    backoff: &mut ReconnectBackoff,
    recovery: &mut RecoveryBudget,
    reconnect_deadline: &mut Option<Instant>,
    error: &PlatformError,
) {
    if preferred_device_id.is_some() {
        schedule_reconnect(
            state,
            backoff,
            recovery,
            reconnect_deadline,
            // 清理失败必须保留"旧连接没清干净、下次会再清一次"这条诊断——
            // 它是排查链路残留唯一的一手信息（2026-09-05 修正的初衷）。
            // 这里显式拼接而不是交给 `user_facing_connection_error` 的通用后缀，
            // 避免 P0-2 的分流文案把这条信息吞掉。
            &format!(
                "{}；旧会话清理失败，将继续重试并再次清理",
                user_facing_connection_error(error, true)
            ),
        );
    } else {
        *reconnect_deadline = None;
        *lock(state) = failed_snapshot(user_facing_connection_error(error, false));
        apply_input_connection_phase(ConnectionPhase::Failed);
    }
}

/// 连接失败 → **用户可见文案**（2026-09-22，P0-2）。
///
/// 此前 `schedule_reconnect` 直接把 `error.to_string()` 拼进界面：
///
/// > `Xiaomi voice remote GATT operation failed: 发现 ATVV 服务返回状态 1；将在 4 秒后进行第 2 次重连`
///
/// 这句话对用户不可操作：它把"遥控器睡着了、链路还没起来"说成了
/// "GATT 操作失败"，用户既不知道要不要动手，也不知道该动什么手；
/// 状态 3（权限层故障）更是和链路故障共用同一句话。
///
/// 分流原则（AGENTS.md 运维与自愈节）：
/// - **能自愈的必须自愈**，文案只陈述状态并说明应用仍在自动重试，
///   不得把"重连、重开蓝牙、重启电脑"作为解法推给用户；
/// - 只有确实需要用户动作的场景（如设备被禁用）才给**可操作指引**，
///   且必须说明原因与预期效果。
///
/// 返回半句话（不含重试计划），由 `schedule_reconnect` 追加
/// "；将在 N 秒后进行第 N 次重连"。
fn user_facing_connection_error(error: &PlatformError, reconnecting: bool) -> String {
    // 蓝牙栈僵死态（2026-09-16 判定；2026-10-14 起不再有任何自动恢复动作，
    // 与普通失败一样只按退避持续重连）：文案只陈述状态，不承诺"重启蓝牙/
    // 重启电脑"，也不把系统级动作推给用户。
    if reconnecting && crate::bluetooth_radio::is_stack_exhausted(ble_error_code(error)) {
        return "蓝牙链路暂时不可用，正在持续重试…".to_owned();
    }
    // 按 GATT 状态语义分流。未带分类标记的 `PlatformError::Gatt`
    // （如"特征不支持 Notify 或 Indicate"）走默认分支，保留技术描述。
    if let Some(kind) = gatt_status_kind(error) {
        return match kind {
            GattStatusKind::Unreachable => {
                // 实测（2026-09-22）：这类失败集中在系统唤醒后，遥控器尚未回到
                // 无线电上，链路一通同路径 173ms 即通过。属于可自愈场景，
                // 文案重点是让用户知道"不用管"。
                if reconnecting {
                    "暂时没找到小米语音遥控器（它可能还在休眠），正在自动等待它恢复…".to_owned()
                } else {
                    "暂时没有找到小米语音遥控器，正在重试。如果它就在附近，按一下遥控器任意键可以加快唤醒。"
                        .to_owned()
                }
            }
            GattStatusKind::AccessDenied => {
                // 权限层故障：与链路无关，自动恢复手段通常无效，需要用户动作。
                // 本机先例：普通用户 pnputil /restart-device 得「拒绝访问」；
                // FromIdAsync 在非 UI 线程返回 E_ABORT（Bugs/2026-09-07）。
                "无法访问小米语音遥控器的蓝牙服务（系统拒绝了访问）。请确认它在 Windows 蓝牙设置中处于已连接且未被禁用，然后应用会自动重试。"
                    .to_owned()
            }
            GattStatusKind::ProtocolError => {
                "与小米语音遥控器的蓝牙通信出现协议错误，正在自动重试…".to_owned()
            }
            GattStatusKind::Unknown | GattStatusKind::Success => {
                default_connection_error_text(error, reconnecting)
            }
        };
    }
    default_connection_error_text(error, reconnecting)
}

/// 非 GATT 状态类失败的兜底文案：保留可读的技术描述，并统一附上
/// "正在自动重试"的安定信息（用户侧零介入）。
fn default_connection_error_text(error: &PlatformError, reconnecting: bool) -> String {
    match error {
        PlatformError::VoiceServiceMissing | PlatformError::VoiceCharacteristicMissing(_) => {
            "小米语音遥控器的语音服务不完整。请在应用中断开重连一次遥控器；若仍失败，可能需要在 Windows 设置中移除配对后重新配对。"
                .to_owned()
        }
        PlatformError::OperationTimedOut => {
            "连接小米语音遥控器的操作超时，正在自动重试…".to_owned()
        }
        _ if reconnecting => {
            format!("{error}；正在自动重试…")
        }
        _ => error.to_string(),
    }
}

/// 本轮失败是「扫描门跳过」而不是真的连不上（见 `attempt_connection` 的
/// `target_absent_gate`）。只有一个 BLE worker 线程读写它。
static GATE_SKIPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn take_gate_skipped() -> bool {
    GATE_SKIPPED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// 缺席态连续扫描的重试间隔。扫描本身已经占满窗口，这里只留一点让无线电喘息；
/// 与 `PROBE_WINDOW_ABSENT` 合起来一轮约 1 秒（2026-12-11 22:51 现场：
/// 原来一轮 = 2.5 秒扫描 + 2/3 秒退避，用户按键最多要多等 5 秒）。
const GATE_RETRY_DELAY: Duration = Duration::from_millis(150);
/// 每 N 次短扫描推进一次「重连次数」。保持与旧节奏（约 5.5 秒一轮）同一时间尺度，
/// 这样「删除配对」排查卡的 attempt 门槛不会因为扫描变快而提前触发。
const GATE_SCANS_PER_ATTEMPT: u32 = 6;

/// 连续跳过开门的最大 attempt 数（约 6 次扫描 × 6 = 36 次扫描 ≈ 40 秒）。
/// 超过就恢复开门兜底：HID 判据与广播都看不见时，不能永久卡在「等广播」。
const GATE_MAX_SKIPS_BEFORE_DOOR: u32 = 6;

/// 缺席态是否跳过开连接门（纯逻辑，单测覆盖）。
///
/// **2026-12-14 改口：恢复链也走缺席门。** 之前（2026-12-12 18:26 现场）怕「静默
/// 重连」被漏掉，让 `resumed_from_sleep` 一律不跳过。代价是每轮 0.9 s 扫描 +
/// **8.7 s 盲开门 + 3 s 退避 ≈ 12 s**，而 8.7 s 里蓝牙栈被一个注定失败的 GATT
/// 请求占着：用户按语音键唤醒遥控器时那一下**短广播**正好落在占用期，就被吞掉。
/// 2026-12-14 现场 88 秒 7 轮全部如此，用户连按 20 多次语音键一次都没接住。
///
/// **2026-12-14 晚回调：恢复后的第 1 轮（attempt 0）不跳过。** 真机复位实测：
/// 恢复后 34 秒全部跳过、零连接请求，遥控器的静默重连（全程零广告）没有门可接，
/// 只能等按键；旧包同场景（探测 target_absent 仍开门）3.4 秒自动连上（2026-12-13
/// 两次恢复实测 3431 ms / 4168 ms）。折中：
/// ① 恢复后的 attempt 0 照旧开门，接住静默重连；
/// ② attempt ≥ 1 采用「先扫描、见到才开门」——一轮约 1 秒，按键唤醒后最多 1 秒
///    就有一次开门；任意按键活动（含 OK/方向键）当轮立即开门；
/// ③ 连续跳过 `GATE_MAX_SKIPS_BEFORE_DOOR` 次后强制开门（≈40 秒）兜底。
///
/// **2026-12-20 根因：HID 在位是真实在场状态。** 遥控器醒着、已由 Windows 连上
/// HID 时不再广播（扫描必然 `target_absent`）；只认按键活动会把醒着的遥控器判成
/// 缺席并跳过开门，直到用户按第二次键（合盖唤醒实测 19.5 秒）。
/// `remote_hid_present` 取 Raw Input 监听器的真实绑定状态（`key_gate::listener_active()`，
/// 到达/移除/审计各路径与真实绑定保持一致）：在位即否决跳过，不靠时间窗或到点兜底。
fn should_skip_absent_connect(
    reconnecting: bool,
    probed_absent: Option<bool>,
    remote_active_recently: bool,
    remote_hid_present: bool,
    resumed_from_sleep: bool,
    reconnect_attempt: u32,
) -> bool {
    reconnecting
        && probed_absent == Some(true)
        && !remote_active_recently
        && !remote_hid_present
        && !(resumed_from_sleep && reconnect_attempt == 0)
        && reconnect_attempt < GATE_MAX_SKIPS_BEFORE_DOOR
}

/// 断链上的连接尝试是否要先做一次被动扫描（纯判定，单测覆盖）。
///
/// issue #618（2026-12-22 现场）：登录自启时遥控器还在休眠、Windows 侧链路
/// 还没连上。启动首轮此前不做任何校验，链路 `disconnected` 也直接盲发
/// Uncached 服务发现——Windows 对不可达设备白等约 7.7 秒才返回状态 1，
/// 严重时 WinRT 调用本身长时间不返回，把单线程的 BLE worker 永久卡住
/// （现场 19.4 秒 / 2.7 小时 / 10.8 小时，只有重启进程才恢复）。
///
/// 现在只要满足「重连链 × 链路未连接 × 本轮此前没有探测结论 × 缺席门在
/// 假设缺席时会跳过」，就由调用方先做一次被动扫描：见到目标照旧开门，
/// 探测无结论按原行为开门兜底，只有确证目标缺席才跳过本轮（走缺席态短
/// 扫描重试，等广播/按键/HID 到达再开门）。睡眠恢复首轮（attempt 0）与
/// 第 `GATE_MAX_SKIPS_BEFORE_DOOR` 轮起的兜底开门语义保持不变。
fn disconnected_link_requires_probe(
    reconnecting: bool,
    link_status: Option<BluetoothConnectionStatus>,
    probed_absent: Option<bool>,
    remote_active_recently: bool,
    remote_hid_present: bool,
    resumed_from_sleep: bool,
    reconnect_attempt: u32,
) -> bool {
    reconnecting
        && link_status == Some(BluetoothConnectionStatus::Disconnected)
        && probed_absent.is_none()
        && should_skip_absent_connect(
            reconnecting,
            Some(true),
            remote_active_recently,
            remote_hid_present,
            resumed_from_sleep,
            reconnect_attempt,
        )
}

/// 缺席态的下一轮：短间隔连续扫描，不计一次「真正的失败」。
fn schedule_absent_scan(
    state: &Arc<Mutex<ConnectionSnapshot>>,
    backoff: &mut ReconnectBackoff,
    recovery: &mut RecoveryBudget,
    reconnect_deadline: &mut Option<Instant>,
    gate_scans: &mut u32,
) {
    if !recovery.can_schedule(Instant::now(), GATE_RETRY_DELAY) {
        pause_auto_recovery(
            state,
            reconnect_deadline,
            recovery,
            "暂时没找到小米语音遥控器",
        );
        return;
    }
    *gate_scans = gate_scans.saturating_add(1);
    let attempt = if *gate_scans >= GATE_SCANS_PER_ATTEMPT {
        *gate_scans = 0;
        backoff.schedule_next_capped(RECONNECT_ABSENT_MAX_DELAY).0
    } else {
        lock(state).reconnect_attempt
    };
    *reconnect_deadline = Some(Instant::now() + GATE_RETRY_DELAY);
    let mut snapshot = lock(state);
    snapshot.phase = ConnectionPhase::Reconnecting;
    apply_input_connection_phase(snapshot.phase);
    snapshot.remote_absent = true;
    snapshot.reconnect_attempt = attempt;
    snapshot.last_error = Some(
        "暂时没找到小米语音遥控器（它可能还在休眠）。按一下遥控器任意键即可立即唤醒。".to_owned(),
    );
}

/// 15 秒内见过遥控器真实按键时的下一轮：立刻重试，不推进退避也不计失败。
///
/// 与 `schedule_reconnect` 的区别就在这里——退避序列、`reconnect_attempt` 都不动，
/// 因此不会把「删除配对」排查卡提前触发；只是把这一轮从 2–3 秒拉到 0.3 秒。
fn schedule_prompt_retry(
    state: &Arc<Mutex<ConnectionSnapshot>>,
    recovery: &mut RecoveryBudget,
    reconnect_deadline: &mut Option<Instant>,
) {
    if !recovery.can_schedule(Instant::now(), PROMPT_RETRY_DELAY) {
        pause_auto_recovery(
            state,
            reconnect_deadline,
            recovery,
            "小米语音遥控器连接失败",
        );
        return;
    }
    *reconnect_deadline = Some(Instant::now() + PROMPT_RETRY_DELAY);
    let mut snapshot = lock(state);
    snapshot.phase = ConnectionPhase::Reconnecting;
    apply_input_connection_phase(snapshot.phase);
    snapshot.capabilities = None;
    snapshot.voice_state = VoiceSessionState::Idle;
    snapshot.generation = 0;
    gatt_note(format!(
        "ble_reconnect phase=scheduled attempt={} delay_ms={} cap_ms={} reason_code=key_activity_prompt_retry",
        snapshot.reconnect_attempt,
        PROMPT_RETRY_DELAY.as_millis(),
        PROMPT_RETRY_DELAY.as_millis()
    ));
}

fn schedule_reconnect(
    state: &Arc<Mutex<ConnectionSnapshot>>,
    backoff: &mut ReconnectBackoff,
    recovery: &mut RecoveryBudget,
    reconnect_deadline: &mut Option<Instant>,
    reason: &str,
) {
    // 空口探测已经证明「无线电在工作、遥控器不在广播」时，唯一的出路是用户
    // 按键唤醒它，等待没有收益——把上限压到秒级，让连接请求近乎常开
    // （2026-12-11 现场，见 `RECONNECT_ABSENT_MAX_DELAY`）。
    //
    // 睡眠恢复这一轮同样直接压到秒级：整条恢复链由一次睡醒发起时，遥控器大概率
    // 也一起睡了，等探测结论再压上限会白白多等一轮 2～30 秒（2026-12-11 20:15：
    // 第 1 次调度仍是 `cap_ms=30000`）。
    let cap = {
        let snapshot = lock(state);
        if snapshot.remote_absent || snapshot.resumed_from_sleep {
            RECONNECT_ABSENT_MAX_DELAY
        } else {
            RECONNECT_MAX_DELAY
        }
    };
    let (attempt, delay) = backoff.schedule_next_capped(cap);
    if !recovery.can_schedule(Instant::now(), delay) {
        pause_auto_recovery(state, reconnect_deadline, recovery, reason);
        return;
    }
    gatt_note(format!(
        "ble_reconnect phase=scheduled attempt={attempt} delay_ms={} cap_ms={} reason_code=connection_failed",
        delay.as_millis(),
        cap.as_millis()
    ));
    *reconnect_deadline = Some(Instant::now() + delay);
    let mut snapshot = lock(state);
    snapshot.phase = ConnectionPhase::Reconnecting;
    apply_input_connection_phase(snapshot.phase);
    snapshot.capabilities = None;
    snapshot.voice_state = VoiceSessionState::Idle;
    snapshot.generation = 0;
    snapshot.reconnect_attempt = attempt;
    snapshot.last_error = Some(format!(
        "{reason}；将在 {} 秒后进行第 {attempt} 次重连",
        delay.as_secs()
    ));
}

/// 是否应当把下一次重连**立即提前**（纯判定，只判结构条件）。
///
/// 抽成纯函数是因为 worker 循环本身无法在单测里驱动，而这条判定是
/// `WakeReconnect`（用户按键）与 `RemoteDeviceArrived`（HID 接口出现）
/// 共用的唯一分岔点——两种触发源的语义完全一致，若各自内联，改一处
/// 漏一处就会让"设备上线立即重连"在某个路径上静默失效。
///
/// "距离上次尝试是否已过安静窗"由 [`quiet_window_elapsed`] 单独判定
/// （2026-10-13，issue #206：自激 arrival 风暴需要时间下限）。
fn should_advance_reconnect(
    session: &Option<BleSession>,
    preferred_device_id: &Option<String>,
    system_suspended: bool,
    reconnect_deadline: Option<Instant>,
) -> bool {
    // 有活动会话（已连接）→ 无需重连；无首选设备 → 无处可连；
    // 挂起中 → 恢复时另有 `SystemResumed` 处理；无 deadline → 不在重连等待中。
    session.is_none()
        && preferred_device_id.is_some()
        && !system_suspended
        && reconnect_deadline.is_some()
}

/// 安静窗是否已过：上次连接尝试结束后至少 `PROMOTION_QUIET_WINDOW` 才允许提前。
///
/// 为什么需要（2026-10-13，issue #206 第三轮）：报障人真机日志显示
/// `wake_reconnect triggered=device_arrived backoff_reset=true` 以约 2 次/秒的
/// 节奏反复出现——失败尝试本身会引发新的 HID arrival，每一条 arrival 都把退避
/// 清零一次，于是"提前"变成了"风暴"（18 分钟 2317 次尝试），还会把无线电恢复
/// 窗口挡在门外（连续失败计数被不断清零，到不了阈值）。
/// 本下限只限制提前的**频率**，不新增等待、不门控：真实唤醒的 arrival 多数
/// 不受影响；落在窗内的最坏代价是多等一个基础退避间隔（2s，远小于改造前的 30s）。
fn quiet_window_elapsed(last_attempt_finished: Option<Instant>, now: Instant) -> bool {
    last_attempt_finished.map_or(true, |finished| {
        now.saturating_duration_since(finished) >= PROMOTION_QUIET_WINDOW
    })
}

/// 执行"提前重连"：清零退避并把 deadline 拉到当下。返回是否真的提前了。
///
/// 只提前、不新增等待：本函数从不延后任何已排定的重连，因此不可能降低
/// 成功率（AGENTS.md 2026-09-05 晚要求"延迟优化不得降低成功率"）。
///
/// 2026-10-13（issue #206 第三轮）追加**安静窗**：上次尝试结束后不足
/// `PROMOTION_QUIET_WINDOW` 的触发一律不提前；被抑制的触发只落折叠日志
/// （首次与每 100 次一条，`suppressed_total` 计数），避免把诊断日志反向刷爆。
#[allow(clippy::too_many_arguments)]
fn advance_reconnect(
    session: &Option<BleSession>,
    preferred_device_id: &Option<String>,
    system_suspended: bool,
    backoff: &mut ReconnectBackoff,
    reconnect_deadline: &mut Option<Instant>,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    last_attempt_finished: Option<Instant>,
    suppressed_total: &mut u64,
    reason: &str,
) -> bool {
    if !should_advance_reconnect(
        session,
        preferred_device_id,
        system_suspended,
        *reconnect_deadline,
    ) {
        return false;
    }
    let now = Instant::now();
    if !quiet_window_elapsed(last_attempt_finished, now) {
        *suppressed_total = suppressed_total.saturating_add(1);
        if *suppressed_total == 1 || *suppressed_total % 100 == 0 {
            gatt_note(format!(
                "wake_reconnect skipped reason=post_attempt_quiet_window trigger={reason} suppressed_total={suppressed_total}"
            ));
        }
        return false;
    }
    gatt_note(format!(
        "wake_reconnect triggered={reason} backoff_reset=true since_attempt_ms={}",
        last_attempt_finished
            .map(|finished| now
                .saturating_duration_since(finished)
                .as_millis()
                .to_string())
            .unwrap_or_else(|| "none".to_owned())
    ));
    backoff.reset();
    *reconnect_deadline = Some(Instant::now());
    *suppressed_total = 0;
    let mut snapshot = lock(state);
    if snapshot.phase == ConnectionPhase::Reconnecting {
        snapshot.reconnect_attempt = 0;
    }
    // 注：不在此处做 voice 预热点火（曾基于"钩子休眠"假设加入，
    // 2026-09-05 晚证伪：首按失败实为 20ms 和弦间隔回归（cef24d3），
    // 已回退 80ms；且唤醒瞬间 cycle 存在和弦撞上配置切换重绑窗口的
    // 自伤风险，已移除）。
    true
}

/// 暂停状态收到真实按键/HID 出现/链路恢复观察：给一次有冷却的有限恢复窗口，
/// 避免历史离线设备永远无法被用户唤醒，同时防住 arrival 风暴。
#[allow(clippy::too_many_arguments)]
fn assist_paused_reconnect(
    session: &Option<BleSession>,
    preferred_device_id: &Option<String>,
    system_suspended: bool,
    recovery: &mut RecoveryBudget,
    backoff: &mut ReconnectBackoff,
    reconnect_deadline: &mut Option<Instant>,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    last_attempt_finished: Option<Instant>,
    trigger: &str,
) -> bool {
    if !recovery.is_paused()
        || session.is_some()
        || preferred_device_id.is_none()
        || system_suspended
    {
        return false;
    }
    let now = Instant::now();
    // 失败尝试本身会诱发 HID arrival（issue #206）：刚结束的尝试后立即到达
    // 不能当作真实唤醒，否则暂停后会被自己的 arrival 无限复活。真实按键
    // （hidi）不在此列，用户刚暂停后按遥控器应立即尝试恢复。
    let self_induced = matches!(trigger, "device_arrived" | "link_connected");
    if self_induced
        && last_attempt_finished.is_some_and(|finished| {
            now.saturating_duration_since(finished) < AUTO_RECOVERY_ASSIST_COOLDOWN
        })
    {
        gatt_note(format!(
            "ble_recovery phase=skipped reason=post_attempt_quiet_window trigger={trigger}"
        ));
        return true;
    }
    if !recovery.start_assisted(now) {
        gatt_note(format!(
            "ble_recovery phase=skipped reason=assist_cooldown trigger={trigger}"
        ));
        return true;
    }
    backoff.reset();
    *reconnect_deadline = Some(now);
    let mut snapshot = lock(state);
    snapshot.phase = ConnectionPhase::Reconnecting;
    apply_input_connection_phase(snapshot.phase);
    snapshot.capabilities = None;
    snapshot.voice_state = VoiceSessionState::Idle;
    snapshot.generation = 0;
    snapshot.remote_absent = false;
    snapshot.reconnect_attempt = 0;
    snapshot.last_error = Some("检测到遥控器活动，正在重新连接…".to_owned());
    gatt_note(format!(
        "ble_recovery phase=started trigger={trigger} window_ms={} max_attempts={}",
        AUTO_RECOVERY_WINDOW.as_millis(),
        AUTO_RECOVERY_MAX_ATTEMPTS
    ));
    true
}

/// `ThroughputOptimized` 连接参数请求的失败分层（P1-1，2026-09-22）。
///
/// 此前两层共用**同一行**日志，分不出是哪一层：
/// - 预设构造在旧版 Windows 失败 —— 版本门禁，重试无意义；
/// - 预设构造在 Windows 11 失败 —— 保留 HRESULT，不能误报成版本门禁；
/// - `RequestPreferredConnectionParameters` 调用失败 —— API 可用但被拒，
///   这才是需要换路径（连接后延迟申请 / UI 线程申请）的信号。
///
/// 本机实测（2026-09-22）：Windows 10 Pro build 19041，`>= 22000` 为假，
/// 所以日志里每次都出现的 `conn_params result=unavailable` **是版本门禁所致**，
/// 不是 MTA 线程也不是设备限制。连带结论：09-07 那次"送达率 52%→98%"
/// 不可能来自这条优化——它从未生效过，需重新归因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConnParamsFailure {
    /// 构造失败：宿主不满足 Windows 11 22000+。
    Unsupported { build: u32, hresult: u32 },
    /// Windows 11 上构造失败：保留原始 HRESULT。
    PresetFailed { build: u32, hresult: u32 },
    /// 构造成功但请求被拒：API 可用，需另行排查。
    RequestFailed { hresult: u32 },
}

/// 仅记录连接参数数值或 HRESULT。请求被接受不代表链路已经采用这些数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionParametersObservation {
    Observed {
        interval_units: u16,
        latency_events: u16,
        timeout_units: u16,
    },
    Unavailable(u32),
    NotConnected,
}

fn read_connection_parameters(device: &BluetoothLEDevice) -> ConnectionParametersObservation {
    let result = (|| {
        let parameters = device.GetConnectionParameters()?;
        Ok::<_, windows::core::Error>((
            parameters.ConnectionInterval()?,
            parameters.ConnectionLatency()?,
            parameters.LinkTimeout()?,
        ))
    })();
    match result {
        Ok((0, 0, 0)) => ConnectionParametersObservation::NotConnected,
        Ok((interval_units, latency_events, timeout_units)) => {
            ConnectionParametersObservation::Observed {
                interval_units,
                latency_events,
                timeout_units,
            }
        }
        Err(error) => ConnectionParametersObservation::Unavailable(error.code().0 as u32),
    }
}

/// 语音开流/宿主持续流时只读连接参数留痕，不再重发偏好请求。
///
/// 2027-01-02 真机 A/B：旧款 A3 掉到 ~6.6 帧/秒的根因是 Windows 实际切到
/// ThroughputOptimized（12/0/200）——应用内合成开流前约 0.4 秒仍为默认
/// 10/79/1000 时接近满速，窗口事件切到 12/0/200 后立刻掉速；探针下默认参数
/// 也满速。Chromecast 始终保持设备默认参数；小米 RC001/RC003 由跨设备策略
/// 常驻持有该偏好，仅在 Chromecast 语音期间释放（见 `RemoteThroughputPolicy`）。
/// 此日志只做只读观察；不要为低速率再重发或 Close 参数请求。
fn log_voice_connection_parameters(session: &Option<BleSession>, trigger: &'static str, dev: &str) {
    let Some(active) = session.as_ref() else {
        return;
    };
    let params = connection_parameters_short(read_connection_parameters(&active.device));
    gatt_note(format!(
        "conn_params phase=observed source=voice_trigger trigger={trigger} dev={dev} params={params} connection_generation={}",
        active.connection_generation
    ));
}

fn connection_parameters_short(observation: ConnectionParametersObservation) -> String {
    match observation {
        ConnectionParametersObservation::Observed {
            interval_units,
            latency_events,
            timeout_units,
        } => format!("{interval_units}/{latency_events}/{timeout_units}"),
        ConnectionParametersObservation::Unavailable(hresult) => {
            format!("unavailable:0x{hresult:08X}")
        }
        ConnectionParametersObservation::NotConnected => "not_connected".to_owned(),
    }
}

/// 连接参数 A/B 诊断开关（2026-11-30 现场；2027-01-02 起控制语音期临时请求）：
/// 默认在小米语音开流期间申请 `ThroughputOptimized`；设为 `0|false|off|no`
/// 时跳过该申请，改用 Windows/遥控器默认参数。
const BLE_THROUGHPUT_ENV: &str = "SAYALL_BLE_THROUGHPUT";
/// GATT 会话维持 A/B 诊断开关：默认关闭；设为 `1|true|on|yes` 时对本次
/// ATVV 会话打开 `GattSession.MaintainConnection`，验证空闲断链是否由
/// Windows 主动断开引起。失败只记日志，不阻断基础语音路径。
const BLE_MAINTAIN_ENV: &str = "SAYALL_BLE_MAINTAIN";

fn env_switch_disabled(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("0" | "false" | "off" | "no")
    )
}

fn env_switch_enabled(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim).map(str::to_ascii_lowercase).as_deref(),
        Some("1" | "true" | "on" | "yes")
    )
}

fn throughput_request_enabled_from(value: Option<&str>) -> bool {
    !env_switch_disabled(value)
}

fn maintain_connection_enabled_from(value: Option<&str>) -> bool {
    env_switch_enabled(value)
}

fn throughput_request_enabled() -> bool {
    throughput_request_enabled_from(std::env::var(BLE_THROUGHPUT_ENV).ok().as_deref())
}

fn maintain_connection_enabled() -> bool {
    maintain_connection_enabled_from(std::env::var(BLE_MAINTAIN_ENV).ok().as_deref())
}

/// 每个 BLE 工作线程只落一条，A/B 时可直接确认两个开关的实际取值。
fn ble_diagnostic_policy_note() -> String {
    format!(
        "ble_diag_policy throughput={} maintain={} source=env_or_default",
        if throughput_request_enabled() {
            "default"
        } else {
            "disabled_by_env"
        },
        if maintain_connection_enabled() {
            "enabled_by_env"
        } else {
            "default"
        }
    )
}

fn voice_throughput_applies_to_model(model: RemoteModel) -> bool {
    model != RemoteModel::Chromecast
}

fn connection_params_request_note(connection_generation: u64) -> String {
    format!(
        "conn_params phase=completed terminal_result=submitted mode=throughput_optimized connection_generation={connection_generation} effective=unknown"
    )
}

fn connection_params_observation_note(
    connection_generation: u64,
    source: &str,
    observation: ConnectionParametersObservation,
) -> String {
    match observation {
        ConnectionParametersObservation::Observed {
            interval_units,
            latency_events,
            timeout_units,
        } => format!(
            "conn_params phase=observed terminal_result=observed source={source} connection_generation={connection_generation} interval_units={interval_units} latency_events={latency_events} timeout_units={timeout_units}"
        ),
        ConnectionParametersObservation::Unavailable(hresult) => format!(
            "conn_params phase=observed terminal_result=unknown source={source} connection_generation={connection_generation} error_domain=bluetooth error_code=readback_unavailable hresult=0x{hresult:08X}"
        ),
        ConnectionParametersObservation::NotConnected => format!(
            "conn_params phase=observed terminal_result=unknown source={source} connection_generation={connection_generation} reason=not_connected"
        ),
    }
}

fn connection_params_event_note(
    message_generation: u64,
    current_generation: u64,
    has_session: bool,
    observation: ConnectionParametersObservation,
) -> String {
    if message_generation != current_generation {
        format!(
            "conn_params phase=observed terminal_result=ignored source=changed connection_generation={message_generation} reason=stale_callback"
        )
    } else if !has_session {
        format!(
            "conn_params phase=observed terminal_result=ignored source=changed connection_generation={message_generation} reason=no_active_session"
        )
    } else {
        connection_params_observation_note(message_generation, "changed", observation)
    }
}

/// 各失败原因的日志行。区分要点：
/// - `os_build` / `requires_build`：让日志**自证**版本，下次不必再向用户追问；
/// - `hresult`：请求被拒时保留原始错误码（09-17 起的 HRESULT 保真手法）；
/// - `retryable`：版本不足重试无意义（false），API 被拒可重试（true）。
fn conn_params_failure_note(failure: ConnParamsFailure) -> String {
    match failure {
        ConnParamsFailure::Unsupported { build, hresult } => format!(
            "conn_params phase=completed terminal_result=unavailable result=unavailable error_domain=bluetooth error_code=unsupported_os reason=throughput_optimized_unsupported os_build={build} requires_build=22000 hresult=0x{hresult:08X} retryable=false mode=throughput_optimized"
        ),
        ConnParamsFailure::PresetFailed { build, hresult } => format!(
            "conn_params phase=completed terminal_result=unavailable result=unavailable error_domain=bluetooth error_code=preset_failed reason=preset_failed os_build={build} hresult=0x{hresult:08X} retryable=true mode=throughput_optimized"
        ),
        ConnParamsFailure::RequestFailed { hresult } => format!(
            "conn_params phase=completed terminal_result=unavailable result=unavailable error_domain=bluetooth error_code=request_failed reason=request_failed hresult=0x{hresult:08X} retryable=true mode=throughput_optimized"
        ),
    }
}

/// 回眸记录时间：本机墙上时间（毫秒）。会话计时仍用 `Instant`，两者用途不同。
fn voice_timestamp_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

fn is_typeless_tool(tool: Option<VoiceInputTool>) -> bool {
    matches!(tool, Some(VoiceInputTool::Typeless))
}

fn typeless_phase_label(phase: TypelessTapPhase) -> &'static str {
    match phase {
        TypelessTapPhase::Idle => "idle",
        TypelessTapPhase::AwaitingStart => "awaiting_start",
        TypelessTapPhase::Active => "active",
        TypelessTapPhase::Draining => "draining",
        TypelessTapPhase::Stopping => "stopping",
    }
}

/// 注入一次 Typeless 快捷键点按：按下、保持、抬起。使用当前会话的快捷键
/// （默认 Right Alt，Vokie / Typeless 常用快捷键可选其他组合）。
///
/// 不能使用 `SendInputRuntime::tap()` 的零间隔批次：Typeless 与语音输入工具一样
/// 需要真实的按住时长（Mac 侧 Fn 点按为 120 ms）。任何一步失败都必须
/// 补发一次抬起，避免修饰键粘在 OS 键态；同键的 `release` 是幂等的。
fn send_typeless_tap(
    send_input: &SendInputRuntime,
    generation: u64,
    stage: TypelessTapStage,
    chord: &KeyChord,
) -> Result<(), String> {
    let keys_label = if *chord == TypelessTapStage::Start.chord() {
        stage.keys_label().to_owned()
    } else {
        chord_token(chord)
    };
    let still_down = |chord: &KeyChord| {
        chord
            .keys
            .iter()
            .any(|key| crate::send_input_windows::key_down(*key))
    };
    // 管理员窗口前台：SendInput 点按会被 UIPI 静默丢弃 → 服务虚拟键盘点按
    // （仍保留 Typeless 需要的 120ms 按住时长）。
    match crate::service_inject::elevated_tap_chord(chord, TYPELESS_TAP_HOLD.as_millis() as u16) {
        Some(Ok(())) => {
            let still_down = still_down(chord);
            gatt_note(format!(
                "typeless_tap action={}_tap generation={generation} keys={keys_label} hold_ms={} result=passed route=service_hold still_down={still_down}",
                stage.label(),
                TYPELESS_TAP_HOLD.as_millis(),
            ));
            return Ok(());
        }
        Some(Err(reason)) => {
            gatt_note(format!(
                "typeless_tap action={}_tap generation={generation} keys={keys_label} route=service_err reason={reason} fallback=send_input",
                stage.label(),
            ));
        }
        None => {}
    }
    let result = (|| {
        send_input
            .press(chord)
            .map_err(|error| format!("按下 {keys_label} 失败：{error}"))?;
        thread::sleep(TYPELESS_TAP_HOLD);
        send_input
            .release(chord)
            .map_err(|error| format!("抬起 {keys_label} 失败：{error}"))
    })();
    if result.is_err() {
        // 第一次补发抬起失败（例如 UIPI 丢事件）时再给一次机会；仍失败就在
        // 日志里留下 OS 键态读回，用户/诊断摘要能直接看到修饰键是否粘住。
        thread::sleep(Duration::from_millis(20));
        let _ = send_input.release(chord);
    }
    let still_down = still_down(chord);
    gatt_note(format!(
        "typeless_tap action={}_tap generation={generation} keys={keys_label} hold_ms={} result={} still_down={still_down}",
        stage.label(),
        TYPELESS_TAP_HOLD.as_millis(),
        if result.is_ok() { "passed" } else { "failed" }
    ));
    result.map(|_| ())
}

/// 执行状态机给出的步骤，直到没有后续步骤。
///
/// 步骤之间可能级联（第一次点按成功 → 放行 pre-roll → 排空 → 第二次点按），
/// 因此用循环消费；`audio.finish_session` 本身有界（`DRAIN_TIMEOUT`）。
/// 返回第一个错误，但**先执行完**所有必须的收尾动作（尤其是 StopTap），
/// 不允许因为排空失败把 Typeless 留在录音状态。
fn drive_typeless_steps(
    tap: &mut TypelessTap,
    mut steps: Vec<TypelessTapStep>,
    send_input: &SendInputRuntime,
    audio: &AudioRuntime,
) -> Result<(), String> {
    let mut first_error: Option<String> = None;
    let mut rounds = 0_u8;
    while !steps.is_empty() && rounds < 8 {
        rounds += 1;
        let mut next = Vec::new();
        for step in steps.drain(..) {
            let generation = tap.generation().unwrap_or(0);
            let chord = tap.chord();
            match step {
                TypelessTapStep::StartTap => {
                    match send_typeless_tap(send_input, generation, TypelessTapStage::Start, &chord)
                    {
                        Ok(()) => next.extend(tap.on_start_tap_succeeded(Instant::now())),
                        Err(error) => {
                            tap.on_start_tap_failed();
                            return Err(error);
                        }
                    }
                }
                TypelessTapStep::Enqueue {
                    generation,
                    samples,
                } => {
                    let sample_count = samples.len();
                    if let Err(error) = audio.enqueue_samples(generation, samples) {
                        gatt_note(format!(
                            "typeless_tap action=enqueue_preroll generation={generation} samples={sample_count} result=failed error_domain=audio error_code=enqueue_failed retryable=true"
                        ));
                        first_error
                            .get_or_insert_with(|| format!("Typeless 前导音频写入失败：{error}"));
                    } else {
                        gatt_note(format!(
                            "typeless_tap action=enqueue_preroll generation={generation} samples={sample_count} result=passed"
                        ));
                    }
                }
                TypelessTapStep::Drain { generation } => {
                    let drain = audio.finish_session(generation);
                    gatt_note(format!(
                        "typeless_tap action=drain generation={generation} result={}",
                        if drain.is_ok() { "passed" } else { "failed" }
                    ));
                    if let Err(error) = drain {
                        first_error
                            .get_or_insert_with(|| format!("Typeless 音频排空失败：{error}"));
                    }
                    next.extend(tap.on_drain_finished());
                }
                TypelessTapStep::StopTap => {
                    if let Some(not_before) = tap.stop_tap_not_before() {
                        let now = Instant::now();
                        if not_before > now {
                            thread::sleep(not_before - now);
                        }
                    }
                    if let Err(error) =
                        send_typeless_tap(send_input, generation, TypelessTapStage::Stop, &chord)
                    {
                        first_error.get_or_insert(error);
                    }
                    tap.on_stop_tap_finished();
                }
            }
        }
        steps = next;
    }
    if rounds >= 8 {
        gatt_note("typeless_tap action=step_loop result=failed reason=too_many_rounds".to_owned());
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// 断连 / 睡眠 / 退出前关闭可能仍在进行的 Typeless 会话。
///
/// 返回值只用于日志：调用方的主清理流程不得因为点按注入失败而中断。
fn abort_typeless_tap(tap: &mut TypelessTap, send_input: &SendInputRuntime, audio: &AudioRuntime) {
    let steps = tap.abort();
    if steps.is_empty() {
        return;
    }
    if let Err(error) = drive_typeless_steps(tap, steps, send_input, audio) {
        gatt_note(format!(
            "typeless_tap action=abort result=failed reason={} phase_after={}",
            error.replace(' ', "_"),
            typeless_phase_label(tap.phase())
        ));
    }
}

fn stream_id_token(id: Option<u8>) -> String {
    id.map_or_else(|| "none".to_owned(), |id| format!("0x{id:02X}"))
}

/// 遥控器自行结束的物理流（HTT/PTT）必须用精确 stream id 补 `MIC_CLOSE`
/// （对齐 Mac 端 ChromecastAudioClient 的 physical_close）：
/// - 固件只认精确 stream id；漏发会让远端停在“助手键已按下”状态，
///   下一次 `MIC_OPEN` 可能被静默忽略，并出现收尾要多按几次。
/// - 2.0.16 曾因「物理流关闭 + 手势进行中补发 MIC_OPEN」组合导致无音频，改为
///   对 240B 帧跳过关闭；现在 `poll_due` 已保证物理手势进行中延后 `MIC_OPEN`，
///   关闭本身必须恢复，不能再按帧长跳过。
/// - 旧款 A3 2.0.44 的 6~7 帧/秒掉速曾被误归因于此；2027-01-02 A/B 证实
///   真正原因是 ThroughputOptimized（12/0/200）偏好；Chromecast 已不请求，
///   小米仅在语音期间临时申请。
fn close_chromecast_streams(
    session: &mut Option<BleSession>,
    pipeline: &AtvvVoicePipeline,
    stream_ids: Vec<u8>,
) {
    let Some(capabilities) = pipeline.capabilities() else {
        return;
    };
    let version = capabilities.version;
    let Some(active) = session.as_mut() else {
        return;
    };
    for stream_id in stream_ids {
        let Some(command) = AtvvCommand::MicrophoneClose {
            version,
            session_id: stream_id,
        }
        .encode() else {
            gatt_note(format!(
                "cast_voice action=mic_close stream={stream_id} result=unsupported"
            ));
            continue;
        };
        let result = active.write(&command);
        gatt_note(format!(
            "cast_voice action=mic_close stream={stream_id} result={}",
            if result.is_ok() { "passed" } else { "failed" }
        ));
    }
}

fn handle_control(
    link_key: &str,
    session: &mut Option<BleSession>,
    pipeline: &mut AtvvVoicePipeline,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    audio: &AudioRuntime,
    send_input: &Arc<SendInputRuntime>,
    voice_hold_hotkey: &Mutex<Option<KeyChord>>,
    voice_input_tool: &Mutex<Option<VoiceInputTool>>,
    typeless_tap: &mut TypelessTap,
    held_hotkey: &mut Option<HeldVoiceHotkey>,
    held_virtual_hid: &mut Option<VoiceVirtualHold>,
    virtual_hid: Option<&dyn crate::phone_voice::VirtualHidTrigger>,
    usage: &UsageCounters,
    active_voice_samples: &mut u64,
    extend_deadline: &mut Option<Instant>,
    last_voice_audio_at: &mut Option<Instant>,
    voice_stream_started_at: &mut Option<Instant>,
    active_ime_epoch: &mut u64,
    sender: &Sender<WorkerMessage>,
    voice_session_epoch: &Arc<AtomicU64>,
    transcript_capture: &crate::transcript_capture::TranscriptCaptureRuntime,
    transcript_pending_started: &mut bool,
    voice_level: &mut VoiceLevelMeter,
    bytes: &[u8],
) {
    if let Some(active) = session.as_mut() {
        active.last_notify_at = Some(Instant::now());
    }
    if bytes.first() == Some(&0x00) && pipeline.state() == VoiceSessionState::Idle {
        return;
    }
    let chromecast_voice_managed = session.as_ref().is_some_and(|active| {
        active.model == RemoteModel::Chromecast && active.chromecast_voice.is_managed_interaction()
    });
    if chromecast_voice_managed {
        let now = Instant::now();
        if is_stream_start(bytes) {
            let reason = bytes.get(1).copied().unwrap_or(0);
            let stream_id = bytes.get(3).copied().unwrap_or(0);
            let outcome = session
                .as_mut()
                .map_or(ChromecastStartOutcome::Unsupported, |active| {
                    if active
                        .chromecast_voice
                        .try_consume_host_stream_grant(now, stream_id)
                    {
                        ChromecastStartOutcome::HostStreamGranted
                    } else {
                        active
                            .chromecast_voice
                            .on_stream_start(now, reason, stream_id)
                    }
                });
            match outcome {
                ChromecastStartOutcome::BeginFirstPress => {
                    log_voice_connection_parameters(session, "cast_voice_start", link_key);
                    let mode = session
                        .as_ref()
                        .map(|active| active.chromecast_voice.mode().log_token())
                        .unwrap_or("unknown");
                    gatt_note(format!(
                        "cast_voice action=physical_down stream={stream_id} mode={mode} dev={link_key}"
                    ));
                    sync_chromecast_voice_policy(session);
                    let preopen_latency = session.as_ref().and_then(|active| {
                        let latency = connection_latency_events(&active.device);
                        press_preopen_eligible(
                            active.model,
                            active.chromecast_voice.mode(),
                            latency,
                        )
                        .then_some(latency)
                        .flatten()
                    });
                    if let Some(latency_events) = preopen_latency {
                        if session
                            .as_mut()
                            .is_some_and(|active| active.chromecast_voice.begin_press_preopen())
                        {
                            let capabilities = pipeline.capabilities().cloned();
                            let result = match (session.as_mut(), capabilities) {
                                (Some(active), Some(capabilities)) => active
                                    .write_chromecast_microphone_open_probe(
                                        capabilities.version,
                                        capabilities.selected_codec,
                                    ),
                                _ => {
                                    Err(PlatformError::Protocol("Chromecast 能力未确认".to_owned()))
                                }
                            };
                            if result.is_err() {
                                if let Some(active) = session.as_mut() {
                                    active.chromecast_voice.cancel_press_preopen();
                                }
                            }
                            gatt_note(format!(
                                "cast_voice action=preopen phase=written result={} latency_events={latency_events} dev={link_key}",
                                if result.is_ok() { "passed" } else { "failed" }
                            ));
                        }
                    }
                }
                ChromecastStartOutcome::SustainedSecondPress => {
                    if let Err(error) = pipeline.switch_stream(stream_id) {
                        lock(state).last_error = Some(error.to_string());
                    } else {
                        if let Some(active) = session.as_mut() {
                            active.audio_epoch.fetch_add(1, Ordering::AcqRel);
                        }
                        *last_voice_audio_at = Some(now);
                        *extend_deadline = Some(now + MICROPHONE_EXTEND_INTERVAL);
                        gatt_note(format!(
                            "cast_voice action=second_tap phase=sustain stream={stream_id} dev={link_key}"
                        ));
                    }
                    return;
                }
                ChromecastStartOutcome::DuplicatePhysical => {
                    let _ = pipeline.switch_stream(stream_id);
                    if let Some(active) = session.as_mut() {
                        active.audio_epoch.fetch_add(1, Ordering::AcqRel);
                    }
                    // 不再重置 last_voice_audio_at：若上一轮 STOP 丢失后用户反复
                    // 按语音键，每次重复按压不能无限推迟静默收尾。
                    *extend_deadline = Some(now + MICROPHONE_EXTEND_INTERVAL);
                    gatt_note(format!(
                        "cast_voice action=physical_down phase=duplicate stream={stream_id} dev={link_key}"
                    ));
                    return;
                }
                ChromecastStartOutcome::HostStreamGranted => {
                    log_voice_connection_parameters(session, "cast_host_stream", link_key);
                    if let Err(error) = pipeline.switch_stream(stream_id) {
                        lock(state).last_error = Some(error.to_string());
                    } else {
                        if let Some(active) = session.as_mut() {
                            active.audio_epoch.fetch_add(1, Ordering::AcqRel);
                        }
                        *last_voice_audio_at = Some(now);
                        *extend_deadline = Some(now + MICROPHONE_EXTEND_INTERVAL);
                        gatt_note(format!(
                            "cast_voice action=latch phase=granted stream={stream_id} callbacks={} dev={link_key}",
                            AUDIO_NOTIFY_COUNT.load(Ordering::Relaxed)
                        ));
                        sync_chromecast_voice_policy(session);
                    }
                    return;
                }
                ChromecastStartOutcome::BounceIgnored => {
                    gatt_note(format!(
                        "cast_voice action=bounce_ignored stream={stream_id} dev={link_key}"
                    ));
                    return;
                }
                ChromecastStartOutcome::Unsupported => {}
            }
        } else if bytes.first() == Some(&0x00) {
            let reason = bytes.get(1).copied().unwrap_or(0);
            let outcome = session
                .as_mut()
                .map(|active| active.chromecast_voice.on_stream_stopped(now, reason))
                .unwrap_or(ChromecastStopOutcome::Ignore);
            let duration_ms = session
                .as_ref()
                .and_then(|active| active.chromecast_voice.last_gesture_duration())
                .map(|duration| duration.as_millis())
                .unwrap_or(0);
            match outcome {
                ChromecastStopOutcome::Ignore => return,
                ChromecastStopOutcome::Latch { close_physical } => {
                    close_chromecast_streams(
                        session,
                        pipeline,
                        close_physical.into_iter().collect(),
                    );
                    *extend_deadline = None;
                    gatt_note(format!(
                        "cast_voice action=latch phase=pending reason=first_tap_release duration_ms={duration_ms} close_physical={} callbacks={} dev={link_key}",
                        stream_id_token(close_physical),
                        AUDIO_NOTIFY_COUNT.load(Ordering::Relaxed)
                    ));
                    return;
                }
                ChromecastStopOutcome::Debounced { close_physical } => {
                    close_chromecast_streams(
                        session,
                        pipeline,
                        close_physical.into_iter().collect(),
                    );
                    let host_open = session
                        .as_ref()
                        .is_some_and(|active| active.chromecast_voice.host_stream_is_open());
                    if host_open {
                        *extend_deadline = Some(now + MICROPHONE_EXTEND_INTERVAL);
                    } else {
                        *extend_deadline = None;
                    }
                    gatt_note(format!(
                        "cast_voice action=debounce reason=rapid_second_tap duration_ms={duration_ms} close_physical={} dev={link_key}",
                        stream_id_token(close_physical)
                    ));
                    return;
                }
                ChromecastStopOutcome::Stop {
                    close_physical,
                    close_host,
                    end,
                } => {
                    close_chromecast_streams(
                        session,
                        pipeline,
                        [close_physical, close_host].into_iter().flatten().collect(),
                    );
                    gatt_note(format!(
                        "cast_voice action=stop reason={} duration_ms={duration_ms} close_physical={} close_host={} dev={link_key}",
                        end.log_token(),
                        stream_id_token(close_physical),
                        stream_id_token(close_host)
                    ));
                    // 物理松键/第二击已结束本次 Chromecast 语音：立刻放开小米的
                    // 吞吐参数限制并恢复其常驻高吞吐请求，别等音频排空尾部。
                    sync_chromecast_voice_policy(session);
                }
            }
        } else if bytes.first() == Some(&0x0C) {
            let preopen_rejected = session.as_mut().is_some_and(|active| {
                active
                    .chromecast_voice
                    .absorb_press_preopen_microphone_open_error()
            });
            if preopen_rejected {
                gatt_note(format!(
                    "cast_voice action=preopen phase=rejected reason=mic_open_error dev={link_key}"
                ));
                return;
            }
            let close_streams = session
                .as_mut()
                .map(|active| active.chromecast_voice.on_microphone_open_error())
                .unwrap_or_default();
            close_chromecast_streams(session, pipeline, close_streams);
            gatt_note("cast_voice action=latch phase=failed reason=mic_open_error".to_owned());
            let level_session = pipeline
                .session_id()
                .map_or_else(|| "unknown".to_owned(), |id| id.to_string());
            transcript_capture.cancel_audio();
            voice_level.log_and_reset(&level_session, "aborted_mic_open_error");
            let failed_session = pipeline.session_id();
            abort_voice_session(
                session,
                pipeline,
                state,
                audio,
                send_input,
                typeless_tap,
                held_hotkey,
                held_virtual_hid,
                active_voice_samples,
                failed_session,
                "Chromecast 持续收音请求被遥控器拒绝".to_owned(),
                "stream_open_failed",
                usage,
            );
            return;
        }
    }
    // 上一轮 STOP 丢失后用户又按了一次：先收尾旧会话（释放旧和弦、音频与
    // MIC_CLOSE），再让新会话走正常开始路径。否则 pipeline 会以 AlreadyActive
    // 拒绝新开始，用户看到的就是“语音键彻底没反应”。
    if is_stream_start(bytes) && pipeline.state() != VoiceSessionState::Idle {
        let stale_session = pipeline.session_id();
        let samples = *active_voice_samples;
        gatt_note(format!(
            "voice_session action=abort phase=completed terminal_result=failed reason=stream_replaced session={} samples={samples} note=previous_stop_missing",
            stale_session.map_or_else(|| "unknown".to_owned(), |id| id.to_string()),
        ));
        transcript_capture.cancel_audio();
        abort_voice_session(
            session,
            pipeline,
            state,
            audio,
            send_input,
            typeless_tap,
            held_hotkey,
            held_virtual_hid,
            active_voice_samples,
            stale_session,
            "上一轮语音未收到松开通知，已自动结束并接受新的按下".to_owned(),
            "audio_incomplete",
            usage,
        );
        *last_voice_audio_at = None;
    }
    let output = match pipeline.handle_control(bytes) {
        Ok(output) => output,
        Err(error) => {
            let mut snapshot = lock(state);
            snapshot.last_error = Some(error.to_string());
            if snapshot.phase == ConnectionPhase::AwaitingCapabilities {
                snapshot.phase = ConnectionPhase::Failed;
                apply_input_connection_phase(ConnectionPhase::Failed);
                snapshot.voice_state = VoiceSessionState::Idle;
            }
            return;
        }
    };

    match output {
        PipelineOutput::Ready(capabilities) => {
            // 会话真的建立了：把「应用正在用的遥控器」发布出去（2026-10-13）。
            // 两台同型号遥控器同时在线时，Raw Input 绑定与增强捕获助手都靠它消歧；
            // 发布在 Ready 而不是连接握手更早的时刻——此时的地址确实已经在用。
            // 多遥控器（2026-12-24）：加入已连接集合（不再覆盖其他设备的地址）。
            if let Some(session) = session.as_ref() {
                crate::remote_target::add_connected(session.address);
                note_link_session_active(true);
                // 多遥控器（2026-12-24）：把该设备型号告诉按键引擎（手势时间桶按设备型号）。
                crate::button_mapping::note_device_model(
                    crate::remote_target::address_token(session.address),
                    session.model,
                );
                session.log_connection_parameters("ready");
                // §5.4 绑定证据：主路径的 Uncached UUID 查询可能被 Windows
                // 以 PnP 服务缓存直接应答（不上线路由）。这里用一个独立
                // `BluetoothLEDevice` 做一次全服务枚举——实测会产生带 UUID 的
                // ATT 发现响应，供 RC003 ETW 绑定（best-effort、异步、不阻塞）。
                spawn_uncached_service_refresh(session.address);
            }
            let capability_version = capabilities.version;
            let capability_interaction = capabilities.interaction;
            if let Some(active) = session.as_mut() {
                active
                    .chromecast_voice
                    .capabilities_ready(capability_version, capability_interaction);
            }
            let mut snapshot = lock(state);
            snapshot.phase = ConnectionPhase::Ready;
            apply_input_connection_phase(snapshot.phase);
            snapshot.capabilities = Some(capabilities);
            snapshot.voice_state = VoiceSessionState::Idle;
            // 2026-10-13 现场：②步"下面写着已连接、上面两行都没标出来"这类归因，一眼要看
            // 出"Ready 那一刻令牌在不在"。只记布尔，不记身份（与脱敏口径一致）。
            gatt_note(format!(
                "ble_identity action=ready token_present={} reconnect_attempt={}",
                snapshot.remote_token.is_some(),
                snapshot.reconnect_attempt,
            ));
            snapshot.last_error = None;
        }
        PipelineOutput::MicrophoneOpenRequested => {
            if pipeline.state() != VoiceSessionState::Idle {
                return;
            }
            // Chromecast 固件在按下时同时发 0x04（AUDIO_START）与 0x08（START_SEARCH）；
            // 旧固件只发 0x08 也不该由宿主补 MIC_OPEN：HTT/远端发起的流由遥控器自己
            // 开关麦克风，补发 MIC_OPEN 会把正在推送的流切到 stream 0 导致零音频
            //（Mac 2026-09-15 真机根因）。等后续 0x04 走 StreamStarted 正常起会话。
            if session
                .as_ref()
                .is_some_and(|active| active.model == RemoteModel::Chromecast)
            {
                return;
            }
            let Some(capabilities) = pipeline.capabilities() else {
                return;
            };
            // 多遥控器（2026-12-24，对齐 Mac 单 bluetoothVoiceActive）：同一时间只允许
            // 一路遥控器语音。已有另一支在语音时直接拒绝（不发送 MIC_OPEN，不触碰
            // 快捷键/统计/回眸——它们属于正在说话的那一支）。
            if !voice_begin_allowed(state) {
                gatt_note(
                    "voice_session action=rejected phase=microphone_open terminal_result=failed reason=other_remote_streaming source=bluetooth"
                        .to_owned(),
                );
                return;
            }
            // 操作哪支切到哪支（对齐 Mac：语音开始自动选中该设备）。
            if let Some(active_session) = session.as_ref() {
                crate::remote_target::set_active(Some(active_session.address));
            }
            // 语音键开始：应用切换器（Alt+Tab）会话必须释放 Alt，否则按住说话
            // 快捷键会带着按住的 Alt 进入输入法（对齐 Mac：语音开始取消切换器）。
            crate::button_mapping::note_voice_session_started();
            // 个人中心统计：以 MIC_OPEN 请求作为语音键按下的可观测时刻。不能用
            // HID F5 代替——普通键盘 F5 也会被误计。
            usage.begin_voice_session(crate::foreground::foreground_application_name());
            // 回眸基线：MIC_OPEN 比 StreamStarted 早，趁注入前先把目标输入框文字取下来。
            // 同一次会话重复收到 MIC_OPEN 时不要重置刚取到的基线。
            if !*transcript_pending_started {
                transcript_capture.begin_pending(voice_timestamp_ms());
                *transcript_pending_started = true;
            }
            if let Some(session) = session {
                if let Err(error) = session
                    .request_microphone_open(capabilities.version, capabilities.selected_codec)
                {
                    // MIC_OPEN 写入走 GATT，可能返回 Unreachable/AccessDenied 等
                    // 状态码；用户文案同样按语义分流（P0-2）。
                    lock(state).last_error = Some(user_facing_connection_error(&error, true));
                    // 收不到 STREAM_START 就不会有 STREAM_STOP；这里清掉本轮
                    // pending 标记，否则下一次按键会误以为基线已经取过。
                    transcript_capture.cancel("microphone_open_failed");
                    *transcript_pending_started = false;
                }
            }
        }
        PipelineOutput::StreamStarted {
            session_id,
            generation,
            ..
        } => {
            // 多遥控器（2026-12-24，对齐 Mac 单 bluetoothVoiceActive）：报告层直接
            // 0x04 STREAM_START 不经过 MIC_OPEN，这里再判一次。已有另一支在语音时
            // 中断本设备的 pipeline 并请求遥控器关闭麦克风；不触碰音频/快捷键/
            // 统计/回眸（它们属于正在说话的那一支）。
            if !voice_begin_allowed(state) {
                pipeline.interrupt();
                if let (Some(connected), Some(capabilities)) =
                    (session.as_mut(), pipeline.capabilities())
                {
                    let _ = connected.request_microphone_close(capabilities.version, session_id);
                    if connected.model == RemoteModel::Chromecast {
                        connected.chromecast_voice.reset_stream_state();
                    }
                }
                let mut snapshot = lock(state);
                snapshot.voice_state = VoiceSessionState::Idle;
                gatt_note(format!(
                    "voice_session action=rejected terminal_result=failed reason=other_remote_streaming source=bluetooth session={session_id}"
                ));
                sync_chromecast_voice_policy(session);
                return;
            }
            // 操作哪支切到哪支（对齐 Mac：语音开始自动选中该设备）。
            if let Some(active_session) = session.as_ref() {
                crate::remote_target::set_active(Some(active_session.address));
            }
            AUDIO_NOTIFY_COUNT.store(0, Ordering::Relaxed);
            AUDIO_NOTIFY_BYTES.store(0, Ordering::Relaxed);
            // 报告层语音路径可能不经过 MIC_OPEN：这里再发一次取消（幂等）。
            crate::button_mapping::note_voice_session_started();
            // RC003 的报告层语音路径实测直接发 0x04 STREAM_START，不经过
            // MIC_OPEN；这里兜底开始统计。若 MIC_OPEN 已先记过，方法幂等。
            usage.ensure_voice_session_started(crate::foreground::foreground_application_name());
            // 回眸：直接 0x04 的路径没有 MIC_OPEN 提前量，这里补一次基线；
            // 已有 pending 时不重复 begin（否则会把刚取到的基线丢掉）。
            if !*transcript_pending_started {
                transcript_capture.begin_pending(voice_timestamp_ms());
            }
            let transcript_session_id = crate::transcript_capture::new_session_id();
            transcript_capture.bind_session(transcript_session_id.clone());
            // 录音关闭时不要为 manifest 白白读取前台应用身份。
            let recording_application = if transcript_capture.is_audio_recording_enabled() {
                crate::transcript_capture_windows::foreground_application_identity()
            } else {
                None
            };
            transcript_capture.start_audio_recording(
                &transcript_session_id,
                voice_timestamp_ms(),
                recording_application,
            );
            *transcript_pending_started = false;
            // 流开始即视为有活动；若之后连一帧音频都收不到，看门狗会收尾。
            *last_voice_audio_at = Some(Instant::now());
            let epoch = voice_session_epoch.fetch_add(1, Ordering::SeqCst) + 1;
            *active_voice_samples = 0;
            *voice_stream_started_at = Some(Instant::now());
            let chromecast_session = session
                .as_ref()
                .is_some_and(|active| active.model == RemoteModel::Chromecast);
            if let Some(active_session) = session.as_mut() {
                active_session.microphone_opened = true;
            }
            sync_chromecast_voice_policy(session);
            // 排定 MIC_EXTEND 续期节拍：遥控器固件只给约 5-6 秒免费音频窗口，
            // 未续期即停止推流（RC003 长按实测掐断，RC001 短按不触窗）。
            *extend_deadline = Some(Instant::now() + MICROPHONE_EXTEND_INTERVAL);
            // 小米遥控器语音键同时以 HID 键盘 F5 上报（Chromecast 没有 HID 语音
            // 报文），会话期间才需要武装 F5 抑制器与 F5 解粘保险。Chromecast 若也
            // 武装，会话期间会误吞实体键盘 F5。
            if !chromecast_session {
                crate::key_suppressor::set_session_active(true);
                // F5 解粘保险（2026-09-05 21:08 实证链路）：断连重连场景下
                // 首个 F5 D 在 0x04 之前泄漏进 OS（重连需 ~3s，武装不可能
                // 提前），其 UP 沿若丢失则 OS 键态 F5 永久按下——后续和弦
                // 全部变成 F5+Ctrl+Win 三键被拒。注入一个 F5 UP 清理：
                // 干净场景（本抑制器全吞）下该 UP 也会被吞（配对规则），
                // 仅在确有泄漏时放行到 OS——恰好只在需要时生效。
                send_input.release_stuck_f5();
                std::thread::sleep(Duration::from_millis(20));
            }
            // 按住说话快捷键：实体语音（其他工具 + 单 Alt）走设备级虚拟键盘（broker）；
            // 其他工具自定义组合键或管理员窗口前台的和弦走 SYSTEM 服务按住，
            // 其余普通前台走 SendInput。
            let attempt_tool = *lock(voice_input_tool);
            let typeless_tool = is_typeless_tool(attempt_tool);
            let attempt_hotkey = lock(voice_hold_hotkey).clone();
            let broker_ready = virtual_hid
                .as_ref()
                .is_some_and(|trigger| trigger.available());
            let physical_path = if typeless_tool {
                None
            } else {
                physical_voice_path(attempt_tool, attempt_hotkey.as_ref(), broker_ready)
            };
            // 管理员窗口前台：medium 的 SendInput 会被 UIPI 丢弃，改由 SYSTEM 服务
            // 虚拟键盘按住（与 broker_alt 同为设备级输入）。其他工具自定义组合键
            // 先走 SendInput，再按录音会话探测是否被输入法接受；未接受才回退服务。
            let target = crate::input_target::probe_captured(crate::input_target::capture_target());
            let gate_alive = crate::key_gate::is_gate_thread_alive();
            let service_ready = crate::service_inject::available();
            let probe_candidate =
                if typeless_tool || physical_path.is_some() || attempt_hotkey.is_none() {
                    false
                } else {
                    voice_capture_probe_needed(
                        attempt_tool,
                        attempt_hotkey.as_ref(),
                        target.integrity,
                        gate_alive,
                        service_ready,
                    )
                };
            let remembered_unresponsive = probe_candidate
                && attempt_hotkey.as_ref().is_some_and(|chord| {
                    crate::ime_capture_probe::is_remembered_unresponsive(&chord_token(chord))
                });
            let service_hold_planned = remembered_unresponsive
                || if typeless_tool || physical_path.is_some() || attempt_hotkey.is_none() {
                    false
                } else {
                    voice_hold_via_service(attempt_hotkey.as_ref(), target.integrity, gate_alive)
                };
            let ime_response_probe = probe_candidate && !remembered_unresponsive;
            let fg_probe = crate::ime::foreground_probe();
            // `path=` 必须反映本轮真实派发路由（实体语音走 broker 时不能报成
            // send_input）；`voice_owner=` 再给出 §5.11 的来源归属。
            let attempt_path = if typeless_tool {
                "tap".to_owned()
            } else if physical_path.is_some() {
                "broker_alt".to_owned()
            } else if service_hold_planned {
                "service_hold".to_owned()
            } else {
                press_path(attempt_hotkey.is_some()).to_owned()
            };
            gatt_note(format!(
                "voice_attempt session={session_id} tool={} path={} voice_owner={} fg_self={} fg_pid={} fg_class={} fg_hkl={:#010X} fg_focus={} since_tool_select_ms={} since_hotkey_change_ms={} dev={link_key}",
                crate::ime::tool_label(attempt_tool),
                attempt_path,
                if physical_path.is_some() {
                    "broker"
                } else if service_hold_planned {
                    "service"
                } else {
                    "existing"
                },
                crate::ime::foreground_is_self(),
                fg_probe.pid,
                fg_probe.class_token,
                fg_probe.hkl,
                fg_probe.focus_class,
                crate::ime::age_label(crate::ime::tool_select_age_ms()),
                crate::ime::age_label(crate::ime::hotkey_change_age_ms()),
            ));
            if remembered_unresponsive {
                gatt_note(format!(
                    "voice_ime_probe session={session_id} outcome=remembered_unresponsive action=service_hold"
                ));
            }
            // 输入法的「自动检测」跟的是**系统默认录音设备**；它若不是 CABLE Output，
            // 识别就会落到内置麦克风阵列或「立体声混音」上——按键链路、语音会话、
            // 录音时长全都正常，只有识别结果对不上（2026-10-27 现场，用户改设备后
            // 立刻恢复）。这行日志就是"下次一眼定位"的那条证据。
            if let Some((default_capture, is_cable_output)) =
                crate::audio::capture_input_diagnosis()
            {
                gatt_note(format!(
                    "voice_capture_input default=\"{default_capture}\" is_cable_output={is_cable_output}"
                ));
            }

            // 2026-12-07：兜底路径对所有工具都留痕。
            // 必须与下面的派发链同构：Typeless 走点按路径（即使残留了按住快捷键
            // 设置也不经过 SendInput 和弦），不能记成兜底。
            if !typeless_tool
                && press_path(attempt_hotkey.is_some()) == "send_input"
                && physical_path.is_none()
                && !service_hold_planned
            {
                gatt_note(format!(
                    "voice_path fallback session={session_id} tool={} reason=send_input_path note=send_input_fallback",
                    crate::ime::tool_label(attempt_tool)
                ));
            }
            // 自动切换输入法（对齐 Mac）：仅在「语音输入工具」且配置了快捷键时触发；
            // 先切输入法并确认选中再注入语音键。未选目标/目标不可用/切换未确认时
            // 必须阻断本次语音键（不得静默继续）。
            *active_ime_epoch = 0;
            if !typeless_tool
                && matches!(attempt_tool, Some(VoiceInputTool::Other))
                && attempt_hotkey.is_some()
            {
                match crate::ime_switch::begin_voice_session() {
                    Ok(epoch) => *active_ime_epoch = epoch,
                    Err(reason) => {
                        transcript_capture.cancel_audio();
                        voice_level
                            .log_and_reset(&session_id.to_string(), "aborted_ime_switch_blocked");
                        abort_voice_session(
                            session,
                            pipeline,
                            state,
                            audio,
                            send_input,
                            typeless_tap,
                            held_hotkey,
                            held_virtual_hid,
                            active_voice_samples,
                            Some(session_id),
                            crate::ime_switch::switch_block_user_message(reason).to_owned(),
                            "ime_switch_blocked",
                            usage,
                        );
                        return;
                    }
                }
            }
            if typeless_tool {
                // Typeless 是「按一下开始、再按一下结束」：走两次点按路径。
                let now = Instant::now();
                let typeless_chord = attempt_hotkey
                    .clone()
                    .unwrap_or_else(|| TypelessTapStage::Start.chord());
                typeless_tap.begin_with_chord(generation, now, typeless_chord);
                gatt_note(format!(
                    "typeless_tap action=session_start session={session_id} generation={generation} phase={} start_delay_ms={} note=two_taps",
                    typeless_phase_label(typeless_tap.phase()),
                    crate::typeless_tap::TYPELESS_START_DELAY.as_millis(),
                ));
            } else if let Some(alt_usage) = physical_path {
                let trigger = virtual_hid
                    .as_ref()
                    .expect("broker path requires a virtual HID trigger");
                let mut hold_slot: Option<Box<dyn crate::phone_voice::VirtualHidHold>> = None;
                let mut press_error: Option<String> = None;
                match trigger.press_alt(alt_usage) {
                    Ok(hold) => hold_slot = Some(hold),
                    Err(error) => press_error = Some(error),
                }
                if let Some(hold) = hold_slot {
                    // 防御：正常路径下上一轮已在停止/中止时释放；若仍有残留
                    // owner，先交还再覆盖，避免直接 drop 丢失释放线程。
                    release_virtual_hid_hold_async(held_virtual_hid, "press_replaces_hold");
                    // 新一次成功按下 = 新代次；上一代释放后的解粘保险据此让位，
                    // 避免把本次会话自己的 Alt 放掉（2026-12-14 现场）。
                    let hold_epoch = BROKER_ALT_EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
                    *held_virtual_hid = Some(VoiceVirtualHold {
                        hold,
                        unstick: VirtualHoldUnstick::Alt {
                            usage: alt_usage,
                            epoch: hold_epoch,
                        },
                        // 单侧 Alt 只用于 Other（输入法语音入口），消费触发键且不补点。
                        cancel_key: None,
                    });
                    VOICE_VIRTUAL_HOLD_ACTIVE.store(true, Ordering::Relaxed);
                    gatt_note(format!(
                        "chord_press result=ok path=broker_alt session={session_id} usage=0x{alt_usage:04X} epoch={epoch} note=device_level_key"
                    ));
                } else {
                    let error = press_error.unwrap_or_else(|| "relay_press_failed".to_owned());
                    gatt_note(format!(
                        "chord_press result=err path=broker_alt session={session_id} usage=0x{alt_usage:04X} reason={error} fallback=unavailable"
                    ));
                    transcript_capture.cancel_audio();
                    voice_level
                        .log_and_reset(&session_id.to_string(), "aborted_broker_press_failed");
                    abort_voice_session(
                        session,
                        pipeline,
                        state,
                        audio,
                        send_input,
                        typeless_tap,
                        held_hotkey,
                        held_virtual_hid,
                        active_voice_samples,
                        Some(session_id),
                        "语音支持未能按下语音键。请重新运行无线麦 SayAll 安装包修复后再试。"
                            .to_owned(),
                        "voice_key_press_failed",
                        usage,
                    );
                    return;
                }
            } else if let Some(chord) = lock(voice_hold_hotkey).clone() {
                let mut held_via_service = false;
                let mut send_input_error: Option<PlatformError> = None;
                if service_hold_planned {
                    release_virtual_hid_hold_async(held_virtual_hid, "press_replaces_hold");
                    match crate::service_inject::hold_chord(&chord) {
                        Ok(hold) => {
                            let hold_epoch = crate::modifier_insurance::begin_hold(&chord);
                            *held_virtual_hid = Some(VoiceVirtualHold {
                                hold: Box::new(hold),
                                unstick: VirtualHoldUnstick::Chord {
                                    chord: chord.clone(),
                                    epoch: hold_epoch,
                                },
                                cancel_key: voice_hold_cancel_key(attempt_tool, &chord),
                            });
                            VOICE_VIRTUAL_HOLD_ACTIVE.store(true, Ordering::Relaxed);
                            held_via_service = true;
                            gatt_note(format!(
                                "chord_press result=ok path=service_hold session={session_id} keys={} epoch={hold_epoch} note=device_level_key",
                                chord_token(&chord)
                            ));
                        }
                        Err(reason) => gatt_note(format!(
                            "chord_press result=fallback path=service_hold session={session_id} reason={reason} fallback=send_input"
                        )),
                    }
                }
                if !held_via_service {
                    let probe_baseline = if ime_response_probe {
                        crate::ime_capture_probe::active_external_capture_sessions()
                    } else {
                        None
                    };
                    match send_input.press(&chord) {
                        Ok(_) => {
                            let mut accepted = true;
                            let mut probe_elapsed_ms = 0u128;
                            if ime_response_probe {
                                let started = Instant::now();
                                match probe_baseline.as_deref() {
                                    Some(baseline) => match crate::ime_capture_probe::wait_for_new_active_capture(
                                        baseline,
                                        IME_CAPTURE_PROBE_TIMEOUT,
                                    ) {
                                        Some(result) => {
                                            accepted = result;
                                            probe_elapsed_ms = started.elapsed().as_millis();
                                        }
                                        None => gatt_note(format!(
                                            "voice_ime_probe session={session_id} outcome=unavailable"
                                        )),
                                    },
                                    None => gatt_note(format!(
                                        "voice_ime_probe session={session_id} outcome=baseline_unavailable"
                                    )),
                                }
                            }
                            if accepted {
                                // 功能点日志：成功按下（含会话号，与 C 04 行对齐即可归因）。
                                gatt_note(format!(
                                    "chord_press result=ok session={session_id} gap_ms={}",
                                    crate::send_input::HOLD_CHORD_EVENT_GAP.as_millis(),
                                ));
                                if ime_response_probe {
                                    gatt_note(format!(
                                        "voice_ime_probe session={session_id} outcome=accepted elapsed_ms={probe_elapsed_ms}"
                                    ));
                                    crate::ime_capture_probe::remember_responsive(&chord_token(
                                        &chord,
                                    ));
                                }
                                let cancel_key = voice_hold_cancel_key(attempt_tool, &chord);
                                *held_hotkey = Some(HeldVoiceHotkey { chord, cancel_key });
                            } else {
                                gatt_note(format!(
                                    "voice_ime_probe session={session_id} outcome=unresponsive elapsed_ms={probe_elapsed_ms} action=service_fallback"
                                ));
                                crate::ime_capture_probe::remember_unresponsive(&chord_token(
                                    &chord,
                                ));
                                *held_hotkey = Some(HeldVoiceHotkey {
                                    chord: chord.clone(),
                                    cancel_key: voice_hold_cancel_key(attempt_tool, &chord),
                                });
                                release_voice_hold_hotkey(send_input, held_hotkey);
                                release_virtual_hid_hold_async(
                                    held_virtual_hid,
                                    "press_replaces_hold",
                                );
                                let mut service_ok = false;
                                match crate::service_inject::hold_chord(&chord) {
                                    Ok(hold) => {
                                        let hold_epoch =
                                            crate::modifier_insurance::begin_hold(&chord);
                                        *held_virtual_hid = Some(VoiceVirtualHold {
                                            hold: Box::new(hold),
                                            unstick: VirtualHoldUnstick::Chord {
                                                chord: chord.clone(),
                                                epoch: hold_epoch,
                                            },
                                            cancel_key: voice_hold_cancel_key(attempt_tool, &chord),
                                        });
                                        VOICE_VIRTUAL_HOLD_ACTIVE.store(true, Ordering::Relaxed);
                                        service_ok = true;
                                        gatt_note(format!(
                                            "chord_press result=ok path=service_hold session={session_id} keys={} epoch={hold_epoch} note=ime_probe_fallback",
                                            chord_token(&chord)
                                        ));
                                    }
                                    Err(reason) => gatt_note(format!(
                                        "chord_press result=fallback path=service_hold session={session_id} reason={reason} fallback=send_input"
                                    )),
                                }
                                if !service_ok {
                                    match send_input.press(&chord) {
                                        Ok(_) => {
                                            gatt_note(format!(
                                                "chord_press result=ok session={session_id} gap_ms={}",
                                                crate::send_input::HOLD_CHORD_EVENT_GAP.as_millis(),
                                            ));
                                            let cancel_key =
                                                voice_hold_cancel_key(attempt_tool, &chord);
                                            *held_hotkey =
                                                Some(HeldVoiceHotkey { chord, cancel_key });
                                        }
                                        Err(error) => send_input_error = Some(error),
                                    }
                                }
                            }
                        }
                        Err(error) => send_input_error = Some(error),
                    }
                }
                if let Some(error) = send_input_error {
                    gatt_note(format!(
                        "chord_press result=err session={session_id} error_domain=send_input error_code=press_failed reason=injection_failed retryable=true"
                    ));
                    transcript_capture.cancel_audio();
                    // 注入失败会中止会话：本轮电平同样要落一行，否则"连音频都没进来"
                    // 与"音频正常但键没注入"在日志里长得一样。
                    voice_level.log_and_reset(&session_id.to_string(), "aborted_press_failed");
                    abort_voice_session(
                        session,
                        pipeline,
                        state,
                        audio,
                        send_input,
                        typeless_tap,
                        held_hotkey,
                        held_virtual_hid,
                        active_voice_samples,
                        Some(session_id),
                        format!("按住说话快捷键注入失败：{error}"),
                        "voice_key_press_failed",
                        usage,
                    );
                    return;
                }
            } else {
                // 功能点日志：会话开始但未配置按住说话快捷键（无注入环节）。
                gatt_note(format!(
                    "chord_press result=skipped session={session_id} reason=no_hotkey"
                ));
            }
            crate::voice_clipboard_paste::begin(
                matches!(attempt_tool, Some(VoiceInputTool::Other))
                    && !typeless_tool
                    && attempt_hotkey.is_some(),
            );
            if let Err(error) = audio.begin_session(generation) {
                gatt_note(format!(
                    "audio_begin result=err session={session_id} error_domain=audio error_code=begin_failed reason=wasapi_rejected retryable=true"
                ));
                transcript_capture.cancel_audio();
                abort_voice_session(
                    session,
                    pipeline,
                    state,
                    audio,
                    send_input,
                    typeless_tap,
                    held_hotkey,
                    held_virtual_hid,
                    active_voice_samples,
                    Some(session_id),
                    error.to_string(),
                    "audio_output_unavailable",
                    usage,
                );
                return;
            }
            let mut snapshot = lock(state);
            snapshot.phase = ConnectionPhase::Streaming;
            apply_input_connection_phase(ConnectionPhase::Streaming);
            snapshot.voice_state = VoiceSessionState::Streaming;
            snapshot.generation = generation;
            snapshot.last_error = None;
        }
        PipelineOutput::StreamStopped {
            generation,
            session_id,
            ..
        } => {
            let last_audio_age_ms = last_voice_audio_at
                .map(|at| at.elapsed().as_millis() as u64)
                .unwrap_or(u64::MAX);
            gatt_note(format!(
                "atvv_audio_notify session={session_id} callback_count={} callback_bytes={} last_audio_age_ms={last_audio_age_ms} generation={generation}",
                AUDIO_NOTIFY_COUNT.load(Ordering::Relaxed),
                AUDIO_NOTIFY_BYTES.load(Ordering::Relaxed)
            ));
            *last_voice_audio_at = None;
            // 回眸：先记结束时刻，文字稳定等待与音频排空互不影响。
            let transcript_ended_at = voice_timestamp_ms();
            transcript_capture.finish_session(transcript_ended_at);
            transcript_capture.finish_audio(transcript_ended_at);
            *transcript_pending_started = false;
            if let Some(active_session) = session.as_mut() {
                active_session.microphone_opened = false;
                active_session.host_microphone_opened = false;
                active_session.audio_epoch.fetch_add(1, Ordering::AcqRel);
                if active_session.model == RemoteModel::Chromecast {
                    active_session.chromecast_voice.reset_stream_state();
                }
            }
            sync_chromecast_voice_policy(session);
            // 会话结束：取消 MIC_EXTEND 续期节拍（中止路径的过期节拍会在触发时
            // 自行检查会话状态并清除，无需逐处清理）。
            *extend_deadline = None;
            {
                let mut snapshot = lock(state);
                snapshot.phase = ConnectionPhase::Draining;
                apply_input_connection_phase(ConnectionPhase::Draining);
                snapshot.voice_state = VoiceSessionState::Draining;
            }
            let typeless_steps = if typeless_tap.is_tracking(generation) {
                gatt_note(format!(
                    "typeless_tap action=remote_release generation={generation} phase={}",
                    typeless_phase_label(typeless_tap.phase())
                ));
                Some(typeless_tap.on_stream_stopped())
            } else {
                None
            };
            if let Some(steps) = typeless_steps {
                // Typeless 的顺序是「排空音频 → 第二次点按」：先让 CABLE 里的
                // 尾音播完，再让 Typeless 停止录音，避免最后一个词被截断。
                if let Err(error) = drive_typeless_steps(typeless_tap, steps, send_input, audio) {
                    abort_voice_session(
                        session,
                        pipeline,
                        state,
                        audio,
                        send_input,
                        typeless_tap,
                        held_hotkey,
                        held_virtual_hid,
                        active_voice_samples,
                        None,
                        error,
                        "audio_incomplete",
                        usage,
                    );
                    return;
                }
            } else if let Err(error) = audio.finish_session(generation) {
                abort_voice_session(
                    session,
                    pipeline,
                    state,
                    audio,
                    send_input,
                    typeless_tap,
                    held_hotkey,
                    held_virtual_hid,
                    active_voice_samples,
                    None,
                    error.to_string(),
                    "audio_incomplete",
                    usage,
                );
                return;
            }
            // 对齐 Mac / Remote Buddy：按住的语音快捷键必须等到排队尾音真正排空
            // 之后才松开，避免“说完立刻结束”时输入法提前收尾、截掉尾字或改走剪贴板。
            // 排空失败路径由 abort_voice_session 负责释放，避免重复按键边沿。
            release_voice_hold_hotkey(send_input, held_hotkey);
            release_virtual_hid_hold_async(held_virtual_hid, "stream_stopped");
            if let Err(error) = pipeline.complete_drain(generation) {
                lock(state).last_error = Some(error.to_string());
                crate::ime_switch::finish_voice_session_now(*active_ime_epoch);
                *active_ime_epoch = 0;
                return;
            }
            let duration_ms = voice_stream_started_at
                .take()
                .map(|started| started.elapsed().as_millis() as u64)
                .unwrap_or(0);
            let samples = *active_voice_samples;
            if let Some((rate_hz, health)) = classify_voice_audio_rate(samples, duration_ms) {
                gatt_note(format!(
                    "voice_audio_rate result={} rate_hz={rate_hz} samples={samples} duration_ms={duration_ms} expected_hz={VOICE_EXPECTED_SAMPLE_RATE_HZ} dev={link_key}",
                    voice_audio_health_token(health)
                ));
                let mut snapshot = lock(state);
                snapshot.voice_audio_health = health;
                snapshot.voice_audio_rate_hz = Some(rate_hz);
            }
            usage.record_voice_session(*active_voice_samples);
            usage.finish_voice_session();
            *active_voice_samples = 0;
            {
                let mut snapshot = lock(state);
                snapshot.phase = ConnectionPhase::Ready;
                apply_input_connection_phase(snapshot.phase);
                snapshot.voice_state = VoiceSessionState::Idle;
            }
            // 自动切换输入法：音频尾部排空且会话结束后才进入有界提交窗口并恢复原输入法。
            crate::ime_switch::finish_voice_session(*active_ime_epoch);
            *active_ime_epoch = 0;
            crate::voice_clipboard_paste::finish();
            // 多遥控器（2026-12-24）：本支语音彻底结束，释放语音互斥占用。
            voice_release();
        }
        PipelineOutput::DecoderSynchronized { .. }
        | PipelineOutput::UnknownControl { .. }
        | PipelineOutput::MicrophoneOpenError { .. }
        | PipelineOutput::Samples { .. } => {}
    }
}

/// 每会话生效增益的日志去重（2026-10-04）：返回 true 表示这一批音频的
/// `(generation, gain_db)` 组合还没记过，需要写一条 `audio_gain action=apply`。
///
/// 为什么要有它：用户报"增益好像没效果"时，日志必须能直接回答"这一轮说话用的
/// 是多少 dB"，而不是从 IPC 保存记录反推（会话和保存的时间关系肉眼不可靠）。
fn should_log_voice_gain(previous: Option<(u64, f32)>, generation: u64, gain_db: f32) -> bool {
    previous != Some((generation, gain_db))
}

fn handle_audio(
    session: &mut Option<BleSession>,
    pipeline: &mut AtvvVoicePipeline,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    audio: &AudioRuntime,
    send_input: &SendInputRuntime,
    typeless_tap: &mut TypelessTap,
    held_hotkey: &mut Option<HeldVoiceHotkey>,
    held_virtual_hid: &mut Option<VoiceVirtualHold>,
    active_voice_samples: &mut u64,
    gain_db: &Mutex<f32>,
    voice_gain_log: &mut Option<(u64, f32)>,
    last_voice_audio_at: &mut Option<Instant>,
    bytes: &[u8],
    usage: &UsageCounters,
    transcript_capture: &crate::transcript_capture::TranscriptCaptureRuntime,
    voice_level: &mut VoiceLevelMeter,
) {
    if pipeline.state() != VoiceSessionState::Streaming {
        return;
    }
    if let Some(active) = session.as_mut() {
        active.last_notify_at = Some(Instant::now());
    }
    // 收到任何音频字节都算链路仍然活着（即使解码失败，也不该误判为静默）。
    *last_voice_audio_at = Some(Instant::now());
    // 增益逐批刷新（对齐 Mac 每帧读 settings.gainDB 的语义）：用户在滑块上改动后，
    // 下一批音频立即按新值处理，不需要重开会话；重连后的新管道也因此拿到当前值。
    let effective_gain_db = *lock(gain_db);
    pipeline.set_gain_db(effective_gain_db);
    let generation = pipeline.generation();
    if should_log_voice_gain(*voice_gain_log, generation, effective_gain_db) {
        *voice_gain_log = Some((generation, effective_gain_db));
        gatt_note(format!(
            "audio_gain action=apply phase=completed terminal_result=passed generation={generation} gain_db={effective_gain_db}"
        ));
    }
    if let Some(error) = audio.failure() {
        transcript_capture.cancel_audio();
        let level_session = pipeline
            .session_id()
            .map_or_else(|| "unknown".to_owned(), |id| id.to_string());
        voice_level.log_and_reset(&level_session, "aborted_audio_failure");
        abort_voice_session(
            session,
            pipeline,
            state,
            audio,
            send_input,
            typeless_tap,
            held_hotkey,
            held_virtual_hid,
            active_voice_samples,
            pipeline.session_id(),
            error,
            "audio_capture_retry_exhausted",
            usage,
        );
        return;
    }
    match pipeline.handle_audio(bytes) {
        Ok(PipelineOutput::Samples {
            generation,
            samples,
        }) => {
            let sample_count = samples.len();
            transcript_capture.append_audio(&samples);
            // 电平统计在增益之后：它反映的是真正送进虚拟线的信号。
            voice_level.observe(&samples);
            // Typeless 在第一次点按完成前只缓存 pre-roll；其余工具保持原样直通。
            let queued = if typeless_tap.is_tracking(generation) {
                typeless_tap.audio(generation, samples)
            } else {
                Some(samples)
            };
            if let Some(samples) = queued {
                if let Err(error) = audio.enqueue_samples(generation, samples) {
                    transcript_capture.cancel_audio();
                    let level_session = pipeline
                        .session_id()
                        .map_or_else(|| "unknown".to_owned(), |id| id.to_string());
                    // 2026-12-10：原来两种失败共用 `aborted_enqueue_rejected`，现场分不出
                    // 「队列满」与「代次/状态不匹配」，只能靠猜。这里按 error 拆开。
                    let reason = match &error {
                        PlatformError::AudioQueueOverflow => "aborted_enqueue_overflow",
                        PlatformError::AudioSessionMismatch => "aborted_enqueue_mismatch",
                        _ => "aborted_enqueue_rejected",
                    };
                    voice_level.log_and_reset(&level_session, reason);
                    abort_voice_session(
                        session,
                        pipeline,
                        state,
                        audio,
                        send_input,
                        typeless_tap,
                        held_hotkey,
                        held_virtual_hid,
                        active_voice_samples,
                        pipeline.session_id(),
                        error.to_string(),
                        "audio_incomplete",
                        usage,
                    );
                    return;
                }
            }
            let mut snapshot = lock(state);
            snapshot.decoded_samples = snapshot.decoded_samples.saturating_add(sample_count as u64);
            snapshot.generation = generation;
            *active_voice_samples = (*active_voice_samples).saturating_add(sample_count as u64);
        }
        Ok(_) => {}
        Err(error) => {
            lock(state).last_error = Some(error.to_string());
        }
    }
}

fn abort_voice_session(
    session: &mut Option<BleSession>,
    pipeline: &mut AtvvVoicePipeline,
    state: &Arc<Mutex<ConnectionSnapshot>>,
    audio: &AudioRuntime,
    send_input: &SendInputRuntime,
    typeless_tap: &mut TypelessTap,
    held_hotkey: &mut Option<HeldVoiceHotkey>,
    held_virtual_hid: &mut Option<VoiceVirtualHold>,
    active_voice_samples: &mut u64,
    session_id: Option<u8>,
    error: String,
    terminal_reason: &'static str,
    usage: &UsageCounters,
) {
    note_voice_terminal_failure(terminal_reason, *active_voice_samples);
    crate::voice_clipboard_paste::cancel();
    release_voice_hold_hotkey(send_input, held_hotkey);
    release_virtual_hid_hold_async(held_virtual_hid, "session_aborted");
    crate::ime_switch::finish_active_voice_session();
    // Typeless 只要第一次点按成功就已经在录音：中止路径必须补第二次点按。
    // 点按失败只记录，不阻断后续音频 / 管道清理（用户仍能重新按一次右 Alt 收尾）。
    abort_typeless_tap(typeless_tap, send_input, audio);
    usage.finish_voice_session();
    if let (Some(connected), Some(capabilities), Some(session_id)) =
        (session.as_mut(), pipeline.capabilities(), session_id)
    {
        let _ = connected.request_microphone_close(capabilities.version, session_id);
    }
    if let Some(connected) = session.as_mut() {
        connected.audio_epoch.fetch_add(1, Ordering::AcqRel);
        connected.microphone_opened = false;
        connected.host_microphone_opened = false;
        if connected.model == RemoteModel::Chromecast {
            connected.chromecast_voice.reset_stream_state();
        }
    }
    sync_chromecast_voice_policy(session);
    let _ = audio.interrupt_session();
    pipeline.interrupt();
    *active_voice_samples = 0;
    let mut snapshot = lock(state);
    snapshot.phase = if snapshot.capabilities.is_some() {
        ConnectionPhase::Ready
    } else {
        ConnectionPhase::Failed
    };
    apply_input_connection_phase(snapshot.phase);
    snapshot.voice_state = VoiceSessionState::Idle;
    snapshot.last_error = Some(error);
    drop(snapshot);
    // 多遥控器（2026-12-24）：中止即释放语音互斥占用，另一支可立即开始语音。
    voice_release();
}

/// 统一释放按住说话快捷键：只在当前持有和弦时发送一次反向 UP 边沿，
/// 并立即清除持有状态，保证断连、睡眠、中止和退出路径不会留下粘住的按键。
/// 释放失败会记录在 SendInput 快照的 last_error 中，由诊断摘要呈现。
/// 同时解除语音键 F5 抑制器的会话武装（覆盖停止/中止/断连/退出全部路径）。
fn release_voice_hold_hotkey(
    send_input: &SendInputRuntime,
    held_hotkey: &mut Option<HeldVoiceHotkey>,
) {
    // F5 抑制器是全局开关：非语音 owner 设备（例如离线重连中的 RC001）
    // 的失效清理不得关闭正在使用 RC003 语音那一支的抑制器，否则语音期间
    // 原生 F5 会泄漏到前台。释放本设备的 held_hotkey 仍是逐 link 局部状态。
    if voice_owned_here() {
        crate::key_suppressor::set_session_active(false);
    }
    if let Some(HeldVoiceHotkey { chord, cancel_key }) = held_hotkey.take() {
        // 功能点日志：释放结果（与 chord_press 成对，粘键排查的另一半）。
        let result = send_input.release(&chord);
        let released = result.is_ok();
        gatt_note(format!(
            "chord_release result={} error_domain={} error_code={} reason={} retryable={}",
            if released { "ok" } else { "err" },
            if released { "none" } else { "send_input" },
            if released { "none" } else { "release_failed" },
            if released {
                "released"
            } else {
                "backend_rejected"
            },
            result.is_err(),
        ));
        if released {
            cancel_own_webview_alt_menu_mode(
                send_input,
                cancel_key,
                crate::ime::foreground_is_self(),
                "send_input",
            );
        }
    }
}

/// 测试覆盖：含 Alt 快捷键的取消键选择（取另一侧 Alt，避开 Vokie 的 Esc 取消键）
/// 与"仅本应用前台才轻点"门槛（纯函数）。
#[cfg(test)]
mod alt_menu_mode_cancel_tests {
    use super::{
        alt_menu_cancel_key, should_cancel_own_webview_alt_menu_mode, voice_hold_cancel_key,
    };
    use crate::send_input::{KeyChord, KeyCode};
    use sayall_core::settings::VoiceInputTool;

    fn chord(keys: &[KeyCode]) -> KeyChord {
        KeyChord {
            keys: keys.to_vec(),
        }
    }

    #[test]
    fn cancel_key_taps_the_other_alt_and_never_escape() {
        // 右 Alt + V（Vokie 默认）→ 点左 Alt；左 Alt → 点右 Alt。
        assert_eq!(
            alt_menu_cancel_key(&chord(&[KeyCode::RightAlt, KeyCode::V])),
            Some(KeyCode::LeftAlt)
        );
        assert_eq!(
            alt_menu_cancel_key(&chord(&[KeyCode::LeftAlt])),
            Some(KeyCode::RightAlt)
        );
        assert_eq!(
            alt_menu_cancel_key(&chord(&[KeyCode::Alt, KeyCode::T])),
            Some(KeyCode::LeftAlt)
        );
        // 不含 Alt：无需取消，更不会点 Esc。
        assert_eq!(
            alt_menu_cancel_key(&chord(&[KeyCode::LeftControl, KeyCode::LeftShift])),
            None
        );
        assert_eq!(alt_menu_cancel_key(&chord(&[])), None);
    }

    #[test]
    fn cancel_only_when_alt_held_and_foreground_is_own_webview() {
        assert!(should_cancel_own_webview_alt_menu_mode(
            Some(KeyCode::LeftAlt),
            true
        ));
        assert!(!should_cancel_own_webview_alt_menu_mode(
            Some(KeyCode::LeftAlt),
            false
        ));
        assert!(!should_cancel_own_webview_alt_menu_mode(None, true));
        assert!(!should_cancel_own_webview_alt_menu_mode(None, false));
    }

    #[test]
    fn other_tool_never_taps_another_alt() {
        // 豆包/微信等输入法（语音输入工具 Other）会消费触发键：单侧 Alt 或自定义
        // 含 Alt 和弦都不补点，否则进入 WebView2 菜单模式并打断 IME 提交。
        assert_eq!(
            voice_hold_cancel_key(Some(VoiceInputTool::Other), &chord(&[KeyCode::RightAlt])),
            None
        );
        assert_eq!(
            voice_hold_cancel_key(
                Some(VoiceInputTool::Other),
                &chord(&[KeyCode::RightAlt, KeyCode::V])
            ),
            None
        );
        assert_eq!(
            voice_hold_cancel_key(
                Some(VoiceInputTool::Other),
                &chord(&[KeyCode::LeftAlt, KeyCode::Space])
            ),
            None
        );
        // Vokie / Typeless 是独立语音工具（不消费 Alt），含 Alt 和弦仍取消菜单模式。
        let vokie_chord = chord(&[KeyCode::RightAlt, KeyCode::V]);
        assert_eq!(
            voice_hold_cancel_key(Some(VoiceInputTool::Vokie), &vokie_chord),
            Some(KeyCode::LeftAlt)
        );
        assert_eq!(
            voice_hold_cancel_key(Some(VoiceInputTool::Typeless), &chord(&[KeyCode::LeftAlt])),
            Some(KeyCode::RightAlt)
        );
        // 不含 Alt 的和弦无需取消。
        assert_eq!(
            voice_hold_cancel_key(
                Some(VoiceInputTool::Vokie),
                &chord(&[KeyCode::LeftControl, KeyCode::LeftShift])
            ),
            None
        );
    }
}

fn close_session(session: &mut Option<BleSession>) -> Result<(), PlatformError> {
    if let Some(connected) = session.as_mut() {
        connected.close()?;
        session.take();
    }
    Ok(())
}

struct BleSession {
    connection_generation: u64,
    battery_monitor: Option<crate::battery::BatteryMonitor>,
    name: String,
    model: RemoteModel,
    /// 对端蓝牙地址（2026-10-13）：连接建立时发布给 `remote_target`，用来在两支
    /// 同型号遥控器同时在线时消歧（Raw Input 绑定 + 增强捕获助手选宿主）。
    /// 只走进程内与本地文件，**不进日志**。
    address: u64,
    device: BluetoothLEDevice,
    service: GattDeviceService,
    transmit: GattCharacteristic,
    audio: GattCharacteristic,
    control: GattCharacteristic,
    audio_token: i64,
    control_token: i64,
    connection_token: i64,
    params_token: Option<i64>,
    /// GATT 电量订阅（0x180F/0x2A19，可选增强）：订阅成功时持有三件套并在
    /// cleanup 成对释放；失败或设备无 BAS 时为 None，由 60s 缓存轮询兜底。
    battery_service: Option<GattDeviceService>,
    battery_characteristic: Option<GattCharacteristic>,
    battery_token: Option<i64>,
    battery_service_closed: bool,
    /// 音频通知流代号：切流/停流后递增，工作线程丢弃旧代次迟到音频包，
    /// 避免旧流尾部帧破坏新流的 ADPCM 解码状态。
    audio_epoch: Arc<AtomicU64>,
    /// ThroughputOptimized 连接参数请求（2026-09-07 新增）：持有以维持偏好
    /// 生效；Windows 11 前的宿主上请求失败时为 None（降级默认参数）。
    params_request: Option<BluetoothLEPreferredConnectionParametersRequest>,
    /// 诊断开关 `SAYALL_BLE_MAINTAIN` 打开时持有的 GATT 会话；用于验证
    /// Windows 是否在空闲时主动断开链路。默认 None，不影响既有路径。
    maintain_session: Option<GattSession>,
    /// 最近一次收到音频/控制通知的单调时刻（2026-11-30 断链上下文）：
    /// 断开时用它区分“链路空闲后掉”与“语音/控制仍在流时掉”。
    last_notify_at: Option<Instant>,
    /// 电量订阅与型号读取的延后执行时刻（2026-12-13）。
    ///
    /// 这两项都是锦上添花，却各带一次「新特征/新服务的首次 ATT 交互」，
    /// 冷链路上实测 ~0.6 s + ~0.1 s。放在 `BleSession::connect` 里会把
    /// `ble_connect completed`（以及界面的「就绪」）整体推后。
    /// 改为连接返回后由 worker 在此时刻执行：语音主路径先就绪，电量随后补上。
    enrich_at: Option<Instant>,
    microphone_opened: bool,
    /// 宿主真的写过 ATVV `MIC_OPEN`（宿主发起的流才需要宿主再发 `MIC_CLOSE`）。
    /// Chromecast HTT 由遥控器自己开流/停流：收到 0x04 后再来的 0x08 不得补发
    /// `MIC_OPEN`，清理时也不得发 `MIC_CLOSE`（远端流只由远端 `AUDIO_STOP` 结束）。
    host_microphone_opened: bool,
    /// Chromecast 点按开关的语音会话状态与锁存定时器（其它型号保持默认不使用）。
    chromecast_voice: ChromecastVoiceRuntime,
    cleanup_started: bool,
    service_closed: bool,
    device_closed: bool,
    closed: bool,
}

/// Owns every WinRT object acquired while a BLE connection is still being
/// assembled. Any early `?` drops this guard and explicitly closes the partial
/// graph instead of relying on COM reference release to tear down the radio
/// session. Repeated discovery failures otherwise leave Windows BLE resources
/// behind and can eventually make every new WinRT request fail with
/// ERROR_NOT_ENOUGH_MEMORY (0x80070008).
struct PendingBleConnection {
    /// 与 [`BleSession::address`] 同值：装配阶段就带着，`finish` 时交给会话。
    address: u64,
    connection_generation: u64,
    device: Option<BluetoothLEDevice>,
    service: Option<GattDeviceService>,
    transmit: Option<GattCharacteristic>,
    audio: Option<GattCharacteristic>,
    control: Option<GattCharacteristic>,
    audio_token: Option<i64>,
    control_token: Option<i64>,
    connection_token: Option<i64>,
    diagnostic_connection_token: Option<i64>,
    params_token: Option<i64>,
    params_request: Option<BluetoothLEPreferredConnectionParametersRequest>,
    maintain_session: Option<GattSession>,
    audio_epoch: Arc<AtomicU64>,
}

impl PendingBleConnection {
    fn new(device: BluetoothLEDevice, address: u64, connection_generation: u64) -> Self {
        Self {
            address,
            audio_epoch: Arc::new(AtomicU64::new(0)),
            connection_generation,
            device: Some(device),
            service: None,
            transmit: None,
            audio: None,
            control: None,
            audio_token: None,
            control_token: None,
            connection_token: None,
            diagnostic_connection_token: None,
            params_token: None,
            params_request: None,
            maintain_session: None,
        }
    }

    fn device(&self) -> &BluetoothLEDevice {
        self.device.as_ref().expect("pending BLE device is owned")
    }

    fn audio(&self) -> &GattCharacteristic {
        self.audio
            .as_ref()
            .expect("pending audio characteristic is owned")
    }

    fn control(&self) -> &GattCharacteristic {
        self.control
            .as_ref()
            .expect("pending control characteristic is owned")
    }

    fn release_diagnostic_link_observer(&mut self, source: &'static str) {
        if let (Some(device), Some(token)) = (
            self.device.as_ref(),
            self.diagnostic_connection_token.take(),
        ) {
            match device.RemoveConnectionStatusChanged(token) {
                Ok(()) => gatt_note(format!(
                    "ble_link phase=observer terminal_result=released source={source} connection_generation={}",
                    self.connection_generation
                )),
                Err(error) => gatt_note(format!(
                    "ble_link phase=observer terminal_result=release_failed source={source} connection_generation={} error_domain=bluetooth error_code=unsubscribe_failed hresult=0x{:08X}",
                    self.connection_generation,
                    error.code().0 as u32
                )),
            }
        }
    }

    fn finish(mut self, name: String, model: RemoteModel) -> BleSession {
        self.release_diagnostic_link_observer("success");
        set_active_remote_address(self.address, self.connection_generation, model);
        BleSession {
            connection_generation: self.connection_generation,
            battery_monitor: None,
            name,
            model,
            address: self.address,
            device: self.device.take().expect("pending BLE device is owned"),
            service: self.service.take().expect("pending GATT service is owned"),
            battery_service: None,
            battery_characteristic: None,
            battery_token: None,
            battery_service_closed: false,
            audio_epoch: Arc::clone(&self.audio_epoch),
            transmit: self
                .transmit
                .take()
                .expect("pending transmit characteristic is owned"),
            audio: self
                .audio
                .take()
                .expect("pending audio characteristic is owned"),
            control: self
                .control
                .take()
                .expect("pending control characteristic is owned"),
            audio_token: self
                .audio_token
                .take()
                .expect("pending audio subscription is owned"),
            control_token: self
                .control_token
                .take()
                .expect("pending control subscription is owned"),
            connection_token: self
                .connection_token
                .take()
                .expect("pending connection subscription is owned"),
            params_token: self.params_token.take(),
            params_request: self.params_request.take(),
            maintain_session: self.maintain_session.take(),
            last_notify_at: None,
            enrich_at: None,
            microphone_opened: false,
            host_microphone_opened: false,
            chromecast_voice: ChromecastVoiceRuntime::default(),
            cleanup_started: false,
            service_closed: false,
            device_closed: false,
            closed: false,
        }
    }

    fn cleanup(&mut self) {
        if self.device.is_none() {
            return;
        }

        let mut attempted = 0u32;
        let mut failures = 0u32;
        if let (Some(audio), Some(token)) = (self.audio.as_ref(), self.audio_token.take()) {
            attempted += 1;
            if audio.RemoveValueChanged(token).is_err() {
                failures += 1;
            }
        }
        if let (Some(control), Some(token)) = (self.control.as_ref(), self.control_token.take()) {
            attempted += 1;
            if control.RemoveValueChanged(token).is_err() {
                failures += 1;
            }
        }
        if let (Some(device), Some(token)) = (self.device.as_ref(), self.connection_token.take()) {
            attempted += 1;
            if device.RemoveConnectionStatusChanged(token).is_err() {
                failures += 1;
            }
        }
        if let (Some(device), Some(token)) = (
            self.device.as_ref(),
            self.diagnostic_connection_token.take(),
        ) {
            attempted += 1;
            match device.RemoveConnectionStatusChanged(token) {
                Ok(()) => gatt_note(format!(
                    "ble_link phase=observer terminal_result=released source=cleanup connection_generation={}",
                    self.connection_generation
                )),
                Err(error) => {
                    failures += 1;
                    gatt_note(format!(
                        "ble_link phase=observer terminal_result=release_failed source=cleanup connection_generation={} error_domain=bluetooth error_code=unsubscribe_failed hresult=0x{:08X}",
                        self.connection_generation,
                        error.code().0 as u32
                    ));
                }
            }
        }
        if let (Some(device), Some(token)) = (self.device.as_ref(), self.params_token.take()) {
            attempted += 1;
            match device.RemoveConnectionParametersChanged(token) {
                Ok(()) => gatt_note(format!(
                    "conn_params phase=monitor_closed terminal_result=passed source=partial_cleanup connection_generation={}",
                    self.connection_generation
                )),
                Err(error) => {
                    failures += 1;
                    gatt_note(format!(
                        "conn_params phase=monitor_closed terminal_result=failed source=partial_cleanup connection_generation={} error_domain=bluetooth error_code=unsubscribe_failed hresult=0x{:08X}",
                        self.connection_generation,
                        error.code().0 as u32
                    ));
                }
            }
        }
        if let Some(audio) = self.audio.as_ref() {
            attempted += 1;
            if disable_notifications(audio).is_err() {
                failures += 1;
            }
        }
        if let Some(control) = self.control.as_ref() {
            attempted += 1;
            if disable_notifications(control).is_err() {
                failures += 1;
            }
        }
        if let Some(request) = self.params_request.take() {
            attempted += 1;
            match request.Close() {
                Ok(()) => gatt_note(format!(
                    "conn_params phase=released terminal_result=submitted source=partial_cleanup connection_generation={} effective=unknown",
                    self.connection_generation
                )),
                Err(error) => {
                    failures += 1;
                    gatt_note(format!(
                        "conn_params phase=released terminal_result=failed source=partial_cleanup connection_generation={} error_domain=bluetooth error_code=close_failed hresult=0x{:08X}",
                        self.connection_generation,
                        error.code().0 as u32
                    ));
                }
            }
        }
        if let Some(session) = self.maintain_session.take() {
            attempted += 1;
            let _ = session.SetMaintainConnection(false);
            if session.Close().is_err() {
                failures += 1;
            }
        }
        if let Some(service) = self.service.take() {
            attempted += 1;
            if service.Close().is_err() {
                failures += 1;
            }
        }
        if let Some(device) = self.device.take() {
            attempted += 1;
            if device.Close().is_err() {
                failures += 1;
            }
        }

        gatt_note(format!(
            "ble_partial_cleanup result={} attempted={} failures={} reason=connect_stage_failed retryable=true",
            if failures == 0 { "ok" } else { "partial" },
            attempted,
            failures,
        ));
    }
}

impl Drop for PendingBleConnection {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn gatt_session_status_token(status: i32) -> &'static str {
    match status {
        0 => "closed",
        1 => "active",
        _ => "unknown",
    }
}

/// `Windows.Devices.Bluetooth.BluetoothError` 的稳定 token。
/// 只在 B 诊断运行（`SAYALL_BLE_MAINTAIN=1`）的 `GattSessionStatusChanged`
/// 里落日志，用来回答“Windows 认为链路为什么结束”。
fn bluetooth_error_token(error: i32) -> &'static str {
    match error {
        0 => "success",
        1 => "radio_not_available",
        2 => "resource_in_use",
        3 => "device_not_connected",
        4 => "other_error",
        5 => "disabled_by_policy",
        6 => "not_supported",
        7 => "disabled_by_user",
        8 => "consent_required",
        9 => "transport_not_supported",
        _ => "unknown",
    }
}

/// A/B 诊断（2026-11-30）：`SAYALL_BLE_MAINTAIN=1` 时打开
/// `GattSession.MaintainConnection`，验证 Windows 是否在空闲时主动断开链路。
/// 失败一律 fail-open：只写结构化日志，不影响 ATVV 语音主路径。
fn establish_maintain_session(
    device: &BluetoothLEDevice,
    connection_generation: u64,
) -> Option<GattSession> {
    if !maintain_connection_enabled() {
        return None;
    }
    let device_id = match device.BluetoothDeviceId() {
        Ok(device_id) => device_id,
        Err(error) => {
            gatt_note(format!(
                "ble_maintain phase=completed terminal_result=failed reason=device_id_failed connection_generation={connection_generation} error_domain=bluetooth error_code=session_device_id_failed hresult=0x{:08X}",
                error.code().0 as u32
            ));
            return None;
        }
    };
    let operation = match GattSession::FromDeviceIdAsync(&device_id) {
        Ok(operation) => operation,
        Err(error) => {
            gatt_note(format!(
                "ble_maintain phase=completed terminal_result=failed reason=session_create_failed connection_generation={connection_generation} error_domain=bluetooth error_code=session_create_failed hresult=0x{:08X}",
                error.code().0 as u32
            ));
            return None;
        }
    };
    let session = match wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_session_maintain") {
        Ok(session) => session,
        Err(_) => {
            gatt_note(format!(
                "ble_maintain phase=completed terminal_result=failed reason=session_await_failed connection_generation={connection_generation} error_domain=bluetooth error_code=session_await_failed"
            ));
            return None;
        }
    };
    match session.SetMaintainConnection(true) {
        Ok(()) => {
            let status_generation = connection_generation;
            let status_handler =
                TypedEventHandler::<GattSession, GattSessionStatusChangedEventArgs>::new(
                    move |_, args| {
                        if let Some(args) = args.as_ref() {
                            let status = args.Status().map(|value| value.0).unwrap_or(-1);
                            let error = args.Error().map(|value| value.0).unwrap_or(-1);
                            gatt_note(format!(
                        "ble_session_status connection_generation={status_generation} status={} error={}",
                        gatt_session_status_token(status),
                        bluetooth_error_token(error)
                    ));
                        }
                        Ok(())
                    },
                );
            match session.SessionStatusChanged(&status_handler) {
                Ok(_) => gatt_note(format!(
                    "ble_session_status phase=observer terminal_result=passed connection_generation={connection_generation}"
                )),
                Err(error) => gatt_note(format!(
                    "ble_session_status phase=observer terminal_result=failed connection_generation={connection_generation} error_domain=bluetooth error_code=subscribe_failed hresult=0x{:08X}",
                    error.code().0 as u32
                )),
            }
            gatt_note(format!(
                "ble_maintain phase=completed terminal_result=passed enabled=true connection_generation={connection_generation} source=env"
            ));
            Some(session)
        }
        Err(error) => {
            let _ = session.Close();
            gatt_note(format!(
                "ble_maintain phase=completed terminal_result=failed reason=set_failed connection_generation={connection_generation} error_domain=bluetooth error_code=session_set_failed hresult=0x{:08X}",
                error.code().0 as u32
            ));
            None
        }
    }
}

impl BleSession {
    fn close_params_monitor(&mut self, retrying: bool) -> bool {
        let Some(token) = self.params_token else {
            return false;
        };
        match self.device.RemoveConnectionParametersChanged(token) {
            Ok(()) => {
                self.params_token = None;
                gatt_note(format!(
                    "conn_params phase=monitor_closed terminal_result=passed source=session_cleanup connection_generation={} retrying={retrying}",
                    self.connection_generation
                ));
                false
            }
            Err(error) => {
                gatt_note(format!(
                    "conn_params phase=monitor_closed terminal_result=failed source=session_cleanup connection_generation={} retrying={retrying} error_domain=bluetooth error_code=unsubscribe_failed hresult=0x{:08X}",
                    self.connection_generation,
                    error.code().0 as u32
                ));
                true
            }
        }
    }

    fn log_connection_parameters(&self, source: &str) {
        gatt_note(connection_params_observation_note(
            self.connection_generation,
            source,
            read_connection_parameters(&self.device),
        ));
    }

    /// 由跨设备策略申请/维持 ThroughputOptimized（只用于非 Chromecast，如小米）。
    /// 小米默认参数（10/49/500）下语音只有约 8–11k 样本/秒；持有 12/0/200 才满速。
    /// Chromecast 语音期间必须由协调器释放，否则四链路共存时 A0/旧款 A3 会被
    /// 抢走适配器调度（2027-01-02 四链路探针：A0 50→27 帧/秒）。
    /// 语音结束/中止不再释放；只有 Chromecast 语音开始/结束或清理才会切换。
    fn request_voice_throughput(&mut self, trigger: &'static str) {
        if !voice_throughput_applies_to_model(self.model) || self.params_request.is_some() {
            return;
        }
        if !throughput_request_enabled() {
            gatt_note(format!(
                "conn_params phase=skipped reason=disabled_by_env mode=throughput_optimized trigger={trigger} connection_generation={}",
                self.connection_generation
            ));
            return;
        }
        let generation = self.connection_generation;
        match BluetoothLEPreferredConnectionParameters::ThroughputOptimized() {
            Ok(parameters) => match self
                .device
                .RequestPreferredConnectionParameters(&parameters)
            {
                Ok(request) => {
                    let ok = matches!(
                        request.Status(),
                        Ok(windows::Devices::Bluetooth::BluetoothLEPreferredConnectionParametersRequestStatus::Success)
                    );
                    if ok {
                        self.params_request = Some(request);
                        gatt_note(format!(
                            "conn_params phase=requested mode=throughput_optimized trigger={trigger} connection_generation={generation}"
                        ));
                        gatt_note(connection_params_request_note(generation));
                    } else {
                        let _ = request.Close();
                        gatt_note(format!(
                            "conn_params phase=completed terminal_result=unavailable result=unavailable error_domain=bluetooth error_code=request_failed reason=request_status trigger={trigger} connection_generation={generation} retryable=true mode=throughput_optimized"
                        ));
                    }
                }
                Err(error) => {
                    gatt_note(format!(
                        "{} trigger={trigger} connection_generation={generation}",
                        conn_params_failure_note(ConnParamsFailure::RequestFailed {
                            hresult: error.code().0 as u32,
                        })
                    ));
                }
            },
            Err(error) => {
                let build = windows_version::OsVersion::current().build;
                let hresult = error.code().0 as u32;
                let failure = if build < 22000 {
                    ConnParamsFailure::Unsupported { build, hresult }
                } else {
                    ConnParamsFailure::PresetFailed { build, hresult }
                };
                gatt_note(format!(
                    "{} trigger={trigger} connection_generation={generation}",
                    conn_params_failure_note(failure)
                ));
            }
        }
    }

    fn release_voice_throughput(&mut self, trigger: &'static str) {
        if !voice_throughput_applies_to_model(self.model) {
            return;
        }
        let Some(request) = self.params_request.take() else {
            return;
        };
        match request.Close() {
            Ok(()) => gatt_note(format!(
                "conn_params phase=released terminal_result=submitted source={trigger} connection_generation={} effective=unknown",
                self.connection_generation
            )),
            Err(error) => gatt_note(format!(
                "conn_params phase=released terminal_result=failed source={trigger} connection_generation={} error_domain=bluetooth error_code=close_failed hresult=0x{:08X}",
                self.connection_generation,
                error.code().0 as u32
            )),
        }
    }

    fn connect(
        device_id: &str,
        sender: Sender<WorkerMessage>,
        state: &Arc<Mutex<ConnectionSnapshot>>,
        connection_generation: u64,
        reconnecting: bool,
        reconnect_attempt: u32,
        probed_remote_absent: Option<bool>,
    ) -> Result<Self, PlatformError> {
        // FromIdAsync 官方要求从 UI 线程调用，因为它可能触发访问授权；本工作
        // 线程是 MTA，现场偶发 ERROR_NOT_ENOUGH_MEMORY，随后 WinRT 请求卡住，
        // 令自动恢复无法继续。配对 AssociationEndpoint ID 含本机和对端地址，
        // 取最后一个（对端）并走不要求 UI 线程的地址重建入口。
        let address = bluetooth_address_from_device_id(device_id).ok_or_else(|| {
            PlatformError::WindowsApi(
                "paired Bluetooth LE device identifier has no peer address".to_owned(),
            )
        })?;
        let device = connect_stage(
            reconnecting,
            reconnect_attempt,
            "device_from_address",
            || {
                let operation =
                    BluetoothLEDevice::FromBluetoothAddressAsync(address).map_err(windows_error)?;
                wait_async(
                    operation,
                    DEVICE_CREATE_TIMEOUT,
                    "bluetooth_device_from_address",
                )
            },
        )?;
        let mut pending = PendingBleConnection::new(device, address, connection_generation);
        let link_status_at_create = pending.device().ConnectionStatus().ok();
        gatt_note(format!(
            "ble_device phase=created connection_generation={connection_generation} attempt={reconnect_attempt} link_status={}",
            link_status_token(link_status_at_create)
        ));
        // issue #618：断链上不盲发 GATT 发现。登录自启时遥控器还在休眠，
        // 链路 disconnected 时直接做 Uncached 服务发现要么白等系统约 7.7 秒
        // 失败，要么 WinRT 调用同步阻塞把单线程 worker 永久卡住。这里按真实
        // 状态补一次缺席门：HID 在位 / 刚有按键 / 恢复首轮 / 到兜底上限时
        // 直接开门；否则先被动扫描，确证目标缺席才跳过本轮（走缺席态短扫描
        // 重试，等广播/按键/HID 到达再开门），见到目标或探测无结论照旧开门。
        if disconnected_link_requires_probe(
            reconnecting,
            link_status_at_create,
            probed_remote_absent,
            remote_activity_within(REMOTE_ACTIVITY_WINDOW),
            crate::key_gate::listener_active(),
            lock(state).resumed_from_sleep,
            reconnect_attempt,
        ) {
            match advertisement_probe::probe_with_timeout(
                reconnect_attempt,
                address,
                true,
                advertisement_probe::PROBE_WINDOW,
                "link_disconnected",
            ) {
                Ok(observation) if observation.target_absent() => {
                    gatt_note(advertisement_probe::probe_note(&observation));
                    gatt_note(format!(
                        "ble_connect phase=skipped reason=link_disconnected_target_absent attempt={reconnect_attempt}"
                    ));
                    GATE_SKIPPED.store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err(PlatformError::GattUnreachable(
                        "链路尚未连接且遥控器不在空口广播，本轮跳过开连接门".to_owned(),
                    ));
                }
                Ok(observation) => {
                    gatt_note(advertisement_probe::probe_note(&observation));
                    gatt_note(format!(
                        "ble_connect evidence=link_disconnected_target_seen attempt={reconnect_attempt} gate_open=true"
                    ));
                }
                Err(failure) => {
                    gatt_note(advertisement_probe::probe_failure_note(
                        reconnect_attempt,
                        failure,
                    ));
                }
            }
        }
        log_device_access(pending.device(), connection_generation, reconnect_attempt);
        register_link_observer(
            &mut pending,
            connection_generation,
            reconnect_attempt,
            sender.clone(),
        );
        pending.maintain_session =
            establish_maintain_session(pending.device(), connection_generation);
        let parameters_sender = sender.clone();
        let parameters_handler =
            TypedEventHandler::<BluetoothLEDevice, windows::core::IInspectable>::new(
                move |device, _| {
                    if let Some(device) = device.as_ref() {
                        let _ =
                            parameters_sender.send(WorkerMessage::ConnectionParametersChanged {
                                connection_generation,
                                observation: read_connection_parameters(device),
                            });
                    }
                    Ok(())
                },
            );
        match pending
            .device()
            .ConnectionParametersChanged(&parameters_handler)
        {
            Ok(token) => {
                pending.params_token = Some(token);
                gatt_note(format!(
                    "conn_params phase=monitor terminal_result=passed connection_generation={connection_generation}"
                ));
            }
            Err(error) => gatt_note(format!(
                "conn_params phase=monitor terminal_result=unavailable connection_generation={connection_generation} error_domain=bluetooth error_code=subscribe_failed hresult=0x{:08X}",
                error.code().0 as u32
            )),
        }
        let name = connect_stage(reconnecting, reconnect_attempt, "device_properties", || {
            pending
                .device()
                .Name()
                .map_err(windows_error)
                .map(|name| name.to_string())
        })?;
        let inferred_model = remote_model_from_name(&name);
        gatt_note(format!(
            "ble_device phase=properties connection_generation={connection_generation} attempt={reconnect_attempt} name_present={} inferred_model={inferred_model:?} link_status={}",
            !name.is_empty(),
            link_status_token(pending.device().ConnectionStatus().ok())
        ));
        // 连接参数统一由跨遥控器策略收敛（`apply_remote_throughput_policy`）：
        // Chromecast 保持设备默认（ThroughputOptimized 会让旧款 A3 掉到 ~6.6 帧/秒）；
        // 小米 RC001/RC003 常驻持有 ThroughputOptimized（12/0/200，保证语音满速），
        // 仅在 Chromecast 语音期间由协调器临时释放，结束后立即重新申请。
        gatt_note(format!(
            "conn_params phase=skipped reason=policy_managed inferred_model={inferred_model:?} connection_generation={connection_generation}"
        ));
        pending.params_request = None;
        // 型号只用于界面显示：**不在 `service_discovery` 之前做 GATT 查询**。
        // 2026-11-01 用户日志：断链状态下 Namespace 0x180A 的查询每次都要等满
        // 5 秒超时，取消后紧接着发现 ATVV 服务，导致每次重连先白耗 5 秒，
        // 更容易错过遥控器刚醒来的短窗口。型号改为 ATVV 会话完整建立后再
        // best-effort 读取（见本函数末尾）。
        let model = inferred_model;
        // 多遥控器（2026-12-24）：早于会话就绪发布设备型号，ETW 管线按地址区分
        // Chromecast 普通键与 RC003 三键（避免共享 ATVV 服务时互相误绑）。
        note_remote_model(address, model);
        note_remote_name(address, &name);
        {
            let mut snapshot = lock(state);
            snapshot.phase = ConnectionPhase::Discovering;
            apply_input_connection_phase(snapshot.phase);
            snapshot.remote_name = Some(name.clone());
            snapshot.remote_model = model;
            // 界面靠这个令牌把"已连接"标到扫描列表里正确的那一行（2026-10-13 现场：
            // 两支遥控器同名，且连接可能是启动时恢复的、界面并没有"我点过连接"的记录）。
            snapshot.remote_token = Some(crate::device_token(device_id));
            snapshot.last_error = None;
        }
        // 一次枚举取回 transmit/audio/control 三个特征（2026-12-13 现场：逐 UUID
        // 的 Uncached 查询每次约 145ms，三次串起来把「见到广告 → 可用」拖到 2.8 秒）。
        // 探测语义不变：枚举本身走 Uncached，仍是对 ATT 可达性的真实验证。
        let service_result =
            connect_stage(reconnecting, reconnect_attempt, "service_discovery", || {
                gatt_discovery::discover_atvv_service(
                    pending.device(),
                    address,
                    SERVICE_UUID,
                    connection_generation,
                    reconnect_attempt,
                    enumerate_atvv_characteristics,
                )
            });
        if let Err(error) = &service_result {
            // issue #104（2026-11-19）：失败瞬间记录 Windows 自己认为的链路状态。
            // 这一步必须发生在 `?` 释放 `PendingBleConnection` 之前。
            gatt_note(connect_link_state_note(
                "service_discovery",
                connection_generation,
                reconnect_attempt,
                pending.device().ConnectionStatus().ok(),
                error,
            ));
        }
        let (service, characteristics) = service_result?;
        pending.service = Some(service);
        pending.transmit = Some(characteristics.transmit);
        // 下面的两步仍保留独立阶段日志（诊断口径不变），但特征已在枚举里取回，
        // 不再各发一次 Uncached 查询。
        let audio_result = connect_stage(
            reconnecting,
            reconnect_attempt,
            "characteristic_audio",
            || Ok::<_, PlatformError>(characteristics.audio),
        );
        if let Err(error) = &audio_result {
            gatt_note(connect_link_state_note(
                "characteristic_audio",
                connection_generation,
                reconnect_attempt,
                pending.device().ConnectionStatus().ok(),
                error,
            ));
        }
        pending.audio = Some(audio_result?);
        let control_result = connect_stage(
            reconnecting,
            reconnect_attempt,
            "characteristic_control",
            || Ok::<_, PlatformError>(characteristics.control),
        );
        if let Err(error) = &control_result {
            gatt_note(connect_link_state_note(
                "characteristic_control",
                connection_generation,
                reconnect_attempt,
                pending.device().ConnectionStatus().ok(),
                error,
            ));
        }
        pending.control = Some(control_result?);

        pending.audio_token = Some(connect_stage(
            reconnecting,
            reconnect_attempt,
            "subscribe_audio",
            || {
                subscribe(
                    pending.audio(),
                    sender.clone(),
                    WorkerChannel::Audio,
                    connection_generation,
                    Some(Arc::clone(&pending.audio_epoch)),
                )
            },
        )?);
        pending.control_token = Some(connect_stage(
            reconnecting,
            reconnect_attempt,
            "subscribe_control",
            || {
                subscribe(
                    pending.control(),
                    sender.clone(),
                    WorkerChannel::Control,
                    connection_generation,
                    None,
                )
            },
        )?);
        let connection_handler =
            TypedEventHandler::<BluetoothLEDevice, windows::core::IInspectable>::new(
                move |device, _| {
                    if let Some(device) = device.as_ref() {
                        if let Ok(status) = device.ConnectionStatus() {
                            let _ = sender.send(WorkerMessage::ConnectionChanged {
                                connection_generation,
                                status,
                            });
                        }
                    }
                    Ok(())
                },
            );
        pending.connection_token = Some(connect_stage(
            reconnecting,
            reconnect_attempt,
            "connection_status_handler",
            || {
                pending
                    .device()
                    .ConnectionStatusChanged(&connection_handler)
                    .map_err(windows_error)
            },
        )?);

        let mut connected = pending.finish(name, model);
        connect_stage(
            reconnecting,
            reconnect_attempt,
            "capabilities_request",
            || {
                connected.write(
                    &AtvvCommand::GetCapabilitiesV10
                        .encode()
                        .expect("capabilities command is always encoded"),
                )
            },
        )?;
        // 型号仍在关键路径上读（2026-12-13 用户现场）：界面用型号名做标题，
        // 若延后到 Ready 之后，就绪那一刻只拿到广播短名（RC001 在空口叫
        // "MI RC"），标题会先跳一次短名再跳回完整型号名。它只是一次 Cached
        // 查询（实测 ~0.12 s），比"名字跳一下"便宜得多。
        let link_status = connected.device.ConnectionStatus().ok();
        if connected.model == RemoteModel::Chromecast
            && link_status == Some(BluetoothConnectionStatus::Connected)
        {
            note_chromecast_hardware_model(connected.address, &connected.device);
        }
        if should_read_model_number(connected.model, link_status) {
            match read_remote_model(&connected.device) {
                Some(model) => {
                    connected.model = model;
                    lock(state).remote_model = model;
                    // 连接建立时（finish）先按广播短名登记了 Unknown，型号补齐后必须
                    // 同步到在线会话表，否则 active_remote_model() 仍为 Unknown，
                    // D2 改绑会误判“活动设备不是 RC003”而永久 fail-open（原生键泄漏）。
                    note_remote_model(connected.address, model);
                    set_active_remote_address(
                        connected.address,
                        connected.connection_generation,
                        model,
                    );
                    gatt_note(format!(
                        "ble_model phase=completed terminal_result=passed source=gatt_2a24 model={model:?} connection_generation={connection_generation}"
                    ));
                }
                None => gatt_note(format!(
                    "ble_model phase=completed terminal_result=unavailable source=gatt_2a24 retryable=false connection_generation={connection_generation}"
                )),
            }
        } else if connected.model == RemoteModel::Unknown {
            gatt_note(format!(
                "ble_model phase=skipped reason=link_not_connected status={link_status:?} retryable=false connection_generation={connection_generation}"
            ));
        }
        // 电量延后到 Ready 之后（2026-12-13）：它带一次「新服务的首次 ATT 交互」，
        // 冷链路上实测约 0.6 s，且纯属展示信息。同步放在这里会把
        // `ble_connect completed` 与界面「就绪」整体推后；改为返回后由 worker
        // 在 `enrich_at` 到期时补做（见 `run_enrichment`）。
        connected.enrich_at = Some(Instant::now() + ENRICHMENT_DELAY);
        Ok(connected)
    }

    /// 连接成功后的增益步骤：电量订阅优先、型号枚举补齐。
    ///
    /// 只由 worker 在 `enrich_at` 到期时调用一次；失败一律 best-effort，
    /// 绝不把已就绪的会话降级。
    fn run_enrichment(
        &mut self,
        sender: Sender<WorkerMessage>,
        state: &Arc<Mutex<ConnectionSnapshot>>,
    ) {
        let generation = self.connection_generation;
        gatt_note(format!(
            "connection_enrichment phase=requested connection_generation={generation}"
        ));
        let started = Instant::now();
        // 电量数据路径：GATT 0x2A19 notify 实时订阅优先（best-effort，内部
        // 已含完整回滚与日志）；订阅失败或设备无 BAS 时回退 60 秒 Windows
        // 属性缓存轮询兜底（use_cache_monitor 决策，battery.rs 单测覆盖）。
        let battery_notify_ready = self.setup_battery_notify(sender.clone(), generation);
        if crate::battery::use_cache_monitor(battery_notify_ready) {
            self.battery_monitor =
                crate::battery::BatteryMonitor::start(self.address, sender.clone(), generation);
        }
        // 型号只在 ATVV 会话完整建立后读取（2026-11-01）：纯展示信息。断链时跳过；
        // 失败保持 Unknown，不影响语音与后续重连。日志只记录型号枚举。
        let link_status = self.device.ConnectionStatus().ok();
        if self.model == RemoteModel::Chromecast
            && link_status == Some(BluetoothConnectionStatus::Connected)
            && remote_hardware_model(self.address).is_none()
        {
            note_chromecast_hardware_model(self.address, &self.device);
        }
        if should_read_model_number(self.model, link_status) {
            match read_remote_model(&self.device) {
                Some(model) => {
                    self.model = model;
                    lock(state).remote_model = model;
                    note_remote_model(self.address, model);
                    set_active_remote_address(self.address, self.connection_generation, model);
                    gatt_note(format!(
                        "ble_model phase=completed terminal_result=passed source=gatt_2a24 model={model:?} connection_generation={generation}"
                    ));
                }
                None => gatt_note(format!(
                    "ble_model phase=completed terminal_result=unavailable source=gatt_2a24 retryable=false connection_generation={generation}"
                )),
            }
        } else if self.model == RemoteModel::Unknown {
            gatt_note(format!(
                "ble_model phase=skipped reason=link_not_connected status={link_status:?} retryable=false connection_generation={generation}"
            ));
        }
        gatt_note(format!(
            "connection_enrichment phase=completed terminal_result=passed connection_generation={generation} battery_notify={battery_notify_ready} elapsed_ms={}",
            started.elapsed().as_millis()
        ));
    }

    fn write(&self, bytes: &[u8]) -> Result<(), PlatformError> {
        gatt_log("T", bytes);
        let writer = DataWriter::new().map_err(windows_error)?;
        writer.WriteBytes(bytes).map_err(windows_error)?;
        let buffer = writer.DetachBuffer().map_err(windows_error)?;
        let _ = writer.Close();
        let properties = self
            .transmit
            .CharacteristicProperties()
            .map_err(windows_error)?;
        let operation = if has_property(
            properties,
            GattCharacteristicProperties::WriteWithoutResponse,
        ) {
            self.transmit
                .WriteValueWithOptionAsync(&buffer, GattWriteOption::WriteWithoutResponse)
        } else {
            self.transmit.WriteValueAsync(&buffer)
        }
        .map_err(windows_error)?;
        require_success(
            wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_write_control")?,
            "写入 ATVV 控制命令",
        )
    }

    /// 订阅 GATT Battery Service（0x180F/0x2A19）电量通知。可选增强、
    /// best-effort：任何一步失败都清理本函数已获取的对象并返回 false，
    /// 由调用方回退到 60 秒 Windows 缓存轮询；绝不向上传播错误——电量
    /// 是锦上添花，不能影响语音主路径（AGENTS.md 架构边界）。
    fn setup_battery_notify(
        &mut self,
        sender: Sender<WorkerMessage>,
        connection_generation: u64,
    ) -> bool {
        gatt_note("remote_battery phase=gatt_subscribe_start".to_owned());
        let Some(service) = find_battery_service(&self.device) else {
            gatt_note(
                "remote_battery phase=gatt_subscribe result=fallback reason=battery_service_missing"
                    .to_owned(),
            );
            return false;
        };
        // 电量是 best-effort 增强项：服务与特征都走缓存查询（静态描述符，缓存可靠）。
        // 2026-12-13 现场：两次 Uncached 查询在连接建立瞬间要 ~0.8 秒，把「可用」
        // 拖到 2.8 秒；缓存命中后这段降到毫秒级，取不到则照旧回退 60 秒轮询。
        let characteristic = match find_characteristic(
            &service,
            BATTERY_LEVEL_UUID,
            "battery_level",
            BluetoothCacheMode::Cached,
        ) {
            Ok(characteristic) => characteristic,
            Err(error) => {
                let _ = service.Close();
                gatt_note(format!(
                        "remote_battery phase=gatt_subscribe result=fallback reason=characteristic_missing error={error}"
                    ));
                return false;
            }
        };
        let token = match subscribe(
            &characteristic,
            sender.clone(),
            WorkerChannel::Battery,
            connection_generation,
            None,
        ) {
            Ok(token) => token,
            Err(error) => {
                let _ = service.Close();
                gatt_note(format!(
                    "remote_battery phase=gatt_subscribe result=fallback reason=subscribe_failed error={error}"
                ));
                return false;
            }
        };
        self.battery_service = Some(service);
        self.battery_characteristic = Some(characteristic);
        self.battery_token = Some(token);
        // 订阅成功后立即读一次初始值：多数设备订阅时也会推一次，重复到达
        // 无害（同一电量幂等覆盖）；个别设备只在变化时推送，这一读保证 UI
        // 不必等到第一次变化才显示电量。
        read_battery_level_initial(
            self.battery_characteristic
                .as_ref()
                .expect("battery characteristic is owned"),
            &sender,
            connection_generation,
        );
        gatt_note(
            "remote_battery phase=gatt_subscribe result=passed source=gatt_notify".to_owned(),
        );
        true
    }

    fn request_microphone_open(&mut self, version: u16, codec: u8) -> Result<(), PlatformError> {
        if self.microphone_opened {
            return Ok(());
        }
        let command = AtvvCommand::MicrophoneOpen { version, codec }
            .encode()
            .ok_or_else(|| PlatformError::Protocol("无法编码 MIC_OPEN".to_owned()))?;
        self.write(&command)?;
        self.microphone_opened = true;
        self.host_microphone_opened = true;
        Ok(())
    }

    fn request_chromecast_microphone_open(
        &mut self,
        version: u16,
        codec: u8,
    ) -> Result<(), PlatformError> {
        let command = AtvvCommand::MicrophoneOpenCapture { version, codec }
            .encode()
            .ok_or_else(|| PlatformError::Protocol("无法编码 Chromecast MIC_OPEN".to_owned()))?;
        self.write(&command)?;
        self.microphone_opened = true;
        self.host_microphone_opened = true;
        Ok(())
    }

    fn write_chromecast_microphone_open_probe(
        &self,
        version: u16,
        codec: u8,
    ) -> Result<(), PlatformError> {
        let command = AtvvCommand::MicrophoneOpenCapture { version, codec }
            .encode()
            .ok_or_else(|| PlatformError::Protocol("无法编码 Chromecast MIC_OPEN".to_owned()))?;
        self.write(&command)
    }

    fn request_microphone_close(
        &mut self,
        version: u16,
        session_id: u8,
    ) -> Result<(), PlatformError> {
        if self.model == RemoteModel::Chromecast {
            let mut ids = self.chromecast_voice.take_streams_for_close();
            if ids.is_empty() && self.host_microphone_opened {
                ids.push(session_id);
            }
            let mut first_error = None;
            for id in ids {
                if let Some(command) = (AtvvCommand::MicrophoneClose {
                    version,
                    session_id: id,
                })
                .encode()
                {
                    if let Err(error) = self.write(&command) {
                        if first_error.is_none() {
                            first_error = Some(error);
                        }
                    }
                }
            }
            self.microphone_opened = false;
            self.host_microphone_opened = false;
            return match first_error {
                Some(error) => Err(error),
                None => Ok(()),
            };
        }
        // 小米 RC001/RC003 保持原有行为：即使流由远端发起（报告层直接 0x04），
        // 结束时仍由宿主补发 MIC_CLOSE，不能因 Chromecast 的配对规则改变清理语义。
        let command = AtvvCommand::MicrophoneClose {
            version,
            session_id,
        }
        .encode()
        .ok_or_else(|| PlatformError::Protocol("无法编码 MIC_CLOSE".to_owned()))?;
        self.write(&command)?;
        self.microphone_opened = false;
        self.host_microphone_opened = false;
        Ok(())
    }

    fn close(&mut self) -> Result<(), PlatformError> {
        if self.closed {
            return Ok(());
        }
        let retrying = self.cleanup_started;
        gatt_note(format!(
            "ble_session_cleanup phase=requested retrying={retrying} service_closed={} device_closed={}",
            self.service_closed, self.device_closed
        ));
        if !self.cleanup_started {
            self.cleanup_started = true;
            // 断开/切换：旧遥控器的迟到按键不得再触发映射动作。
            // 多遥控器（2026-12-24）：按设备聚合，其他仍在线设备不受影响。
            note_link_session_active(false);
            // 连接集合同步移除：Raw Input 过滤与 ETW 派发只认仍连接的设备，
            // 否则断开后的遥控器（Chromecast HOGP 链路仍在）按键还会生效。
            crate::remote_target::remove_connected(self.address);
            self.battery_monitor.take();
            let mut best_effort_failures = 0u32;
            let link_status = self.device.ConnectionStatus().ok();
            let link_connected = should_disable_notifications(link_status);
            if self.model == RemoteModel::Chromecast {
                let version = self.chromecast_voice.version().unwrap_or(0x0100);
                let ids = self.chromecast_voice.take_streams_for_close();
                if link_connected && !ids.is_empty() {
                    for id in ids {
                        if let Some(command) = (AtvvCommand::MicrophoneClose {
                            version,
                            session_id: id,
                        })
                        .encode()
                        {
                            if self.write(&command).is_ok() {
                                gatt_note(format!(
                                    "cast_voice action=cleanup_close stream={id} result=passed"
                                ));
                            } else {
                                gatt_note(format!(
                                    "cast_voice action=cleanup_close stream={id} result=failed"
                                ));
                            }
                        }
                    }
                }
                self.chromecast_voice.reset_stream_state();
            }
            if !link_connected {
                gatt_note(format!(
                    "ble_session_cleanup phase=notify_disable_skipped reason=link_disconnected status={link_status:?} connection_generation={}",
                    self.connection_generation
                ));
            }
            if let Some(token) = self.battery_token.take() {
                if let Some(characteristic) = &self.battery_characteristic {
                    if characteristic.RemoveValueChanged(token).is_err() {
                        best_effort_failures += 1;
                    }
                }
            }
            if link_connected {
                if let Some(characteristic) = &self.battery_characteristic {
                    if disable_notifications(characteristic).is_err() {
                        best_effort_failures += 1;
                    }
                }
            }
            if let Some(service) = self.battery_service.take() {
                match service.Close() {
                    Ok(()) => self.battery_service_closed = true,
                    Err(_) => best_effort_failures += 1,
                }
            }
            if self.audio.RemoveValueChanged(self.audio_token).is_err() {
                best_effort_failures += 1;
            }
            if self.control.RemoveValueChanged(self.control_token).is_err() {
                best_effort_failures += 1;
            }
            if self
                .device
                .RemoveConnectionStatusChanged(self.connection_token)
                .is_err()
            {
                best_effort_failures += 1;
            }
            if self.close_params_monitor(false) {
                best_effort_failures += 1;
            }
            // 物理断开后 CCCD 写不进去（2026-11-01 用户日志：这一步让清理
            // 多等两个 5 秒超时，并把未完成的写入留给系统队列）。Handler
            // 退订与对象 Close 才是所有权边界；只在链路仍 Connected 时写
            // CCCD 关闭通知。
            if link_connected {
                if disable_notifications(&self.audio).is_err() {
                    best_effort_failures += 1;
                }
                if disable_notifications(&self.control).is_err() {
                    best_effort_failures += 1;
                }
            }
            if let Some(request) = self.params_request.take() {
                match request.Close() {
                    Ok(()) => gatt_note(format!(
                        "conn_params phase=released terminal_result=submitted source=session_cleanup connection_generation={} effective=unknown",
                        self.connection_generation
                    )),
                    Err(error) => {
                        best_effort_failures += 1;
                        gatt_note(format!(
                            "conn_params phase=released terminal_result=failed source=session_cleanup connection_generation={} error_domain=bluetooth error_code=close_failed hresult=0x{:08X}",
                            self.connection_generation,
                            error.code().0 as u32
                        ));
                    }
                }
            }
            if let Some(session) = self.maintain_session.take() {
                let _ = session.SetMaintainConnection(false);
                match session.Close() {
                    Ok(()) => gatt_note(format!(
                        "ble_maintain phase=released terminal_result=passed connection_generation={}",
                        self.connection_generation
                    )),
                    Err(error) => {
                        best_effort_failures += 1;
                        gatt_note(format!(
                            "ble_maintain phase=released terminal_result=failed connection_generation={} error_domain=bluetooth error_code=close_failed hresult=0x{:08X}",
                            self.connection_generation,
                            error.code().0 as u32
                        ));
                    }
                }
            }
            gatt_note(format!(
                "ble_session_cleanup phase=local_release terminal_result={} failures={best_effort_failures}",
                if best_effort_failures == 0 {
                    "passed"
                } else {
                    "partial"
                }
            ));
        } else if !self.device_closed {
            // 退订失败时保留 token，在设备对象仍未关闭的下一轮真正重试。
            self.close_params_monitor(true);
        }

        let mut errors = Vec::new();
        if !self.service_closed {
            match self.service.Close() {
                Ok(()) => self.service_closed = true,
                Err(error) => errors.push(format!("关闭 GATT service：{error}")),
            }
        }
        if !self.device_closed {
            match self.device.Close() {
                Ok(()) => {
                    self.device_closed = true;
                    if self.params_token.take().is_some() {
                        gatt_note(format!(
                            "conn_params phase=monitor_closed terminal_result=unknown source=device_close connection_generation={} reason=unsubscribe_failed_device_closed",
                            self.connection_generation
                        ));
                    }
                }
                Err(error) => errors.push(format!("关闭蓝牙设备：{error}")),
            }
        }
        self.closed = self.service_closed && self.device_closed;
        if errors.is_empty() {
            gatt_note(format!(
                "ble_session_cleanup phase=completed terminal_result=passed retrying={retrying} battery_service_closed={}",
                self.battery_service_closed
            ));
            Ok(())
        } else {
            let error = errors.join("；");
            gatt_note(format!(
                "ble_session_cleanup phase=completed terminal_result=failed retrying={retrying} service_closed={} device_closed={} battery_service_closed={} retryable=true",
                self.service_closed, self.device_closed, self.battery_service_closed
            ));
            Err(PlatformError::BleCleanup(error))
        }
    }
}

/// 从配对设备 id 里取出**对端**蓝牙地址（id 里同时含本机与对端地址，取最后一个）。
///
/// `pub(crate)`：2026-10-13 起 `WindowsPlatform::connect_remote` / `restore_remote`
/// 也用它——用户选/换遥控器的一刻就发布目标地址给 `remote_target`，不必等
/// BLE 会话 Ready（否则"应用刚启动/刚点连接"那段时间两支遥控器同时在线仍会歧义）。
pub(crate) fn bluetooth_address_from_device_id(device_id: &str) -> Option<u64> {
    device_id
        .as_bytes()
        .windows(17)
        .filter_map(|candidate| {
            let mut address = 0u64;
            for index in 0..6 {
                let offset = index * 3;
                let high = hex_value(candidate[offset])?;
                let low = hex_value(candidate[offset + 1])?;
                if index < 5 && candidate[offset + 2] != b':' {
                    return None;
                }
                address = (address << 8) | u64::from((high << 4) | low);
            }
            Some(address)
        })
        .last()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

impl Drop for BleSession {
    fn drop(&mut self) {
        let _ = self.close();
        clear_active_remote_address(self.address, self.connection_generation);
    }
}

#[derive(Clone, Copy)]
enum WorkerChannel {
    Audio,
    Control,
    /// GATT Battery Service 0x2A19 电量通知：回调内解析为百分比后复用
    /// BatteryRead 消息（纪元 + phase 校验与缓存轮询路径完全一致）。
    Battery,
}

#[derive(Debug, Clone)]
pub struct DiagnosticLogMetadata {
    pub app_version: String,
    pub app_build: String,
    pub source_revision: String,
    pub build_channel: String,
    pub release_tag: String,
}

/// 当前在线（已建立会话）的遥控器 BLE 地址集合与各自代次（低 48 位）。
/// 意图通道用它定向 D2 改绑（多台小米遥控器共享同一 VID/PID，不能按第一个匹配）。
///
/// 与 [`crate::remote_target`] 刻意分开：remote_target 在会话 Ready 发布、
/// 断开后保留上次值（供 Raw Input/助手消歧）；D2 意图要求“应用已断开 ⇒ 不保持
/// 改绑”，因此这里以 BleSession 生命周期为准（finish 写入、Drop 严格清除）。
/// 多遥控器（2026-12-24）：所有在线（已建立会话）的遥控器（地址 + 代次 + 型号）。
/// 意图通道用它定向 D2 改绑（多台同型号共享 VID/PID，不能按第一个匹配）；
/// 管线按各连接的型号区分 Chromecast 普通键 / RC003 三键。
///
/// 与 [`crate::remote_target`] 刻意分开：remote_target 在会话 Ready 发布、
/// 断开后保留上次值（供 Raw Input/助手消歧）；D2 意图要求“应用已断开 ⇒ 不保持
/// 改绑”，因此这里以 BleSession 生命周期为准（finish 写入、Drop 严格清除）。
#[derive(Debug, Clone, Copy)]
struct LiveRemoteSession {
    address: u64,
    generation: u64,
    model: RemoteModel,
}

/// 诊断：GATT 回调线程收到的音频通知数/字节数（与工作线程解码计数对照，
/// 区分“回调没收到/被限流”与“工作线程积压或丢弃”）。不含音频内容。
static AUDIO_NOTIFY_COUNT: AtomicU64 = AtomicU64::new(0);
static AUDIO_NOTIFY_BYTES: AtomicU64 = AtomicU64::new(0);

static LIVE_REMOTE_ADDRESSES: Mutex<Vec<LiveRemoteSession>> = Mutex::new(Vec::new());

/// 本次运行已建立/恢复过链路的遥控器地址（含启动恢复但 GATT 暂时失败的设备）。
/// Chromecast 连接归属解析需要把“暂时离线的已记住遥控器”算作候选，否则两条
/// A3 在线时会漏掉休眠的那条并把按键错绑到另一条（2027-01-01 真机：新款 A3
/// 未连接时按键落到旧款映射）。
static REMEMBERED_REMOTE_ADDRESSES: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// 设备地址 → 型号（连接建立早期写入；供 ETW 管线按连接区分 Chromecast/RC003）。
static KNOWN_REMOTE_MODELS: Mutex<Vec<(u64, RemoteModel)>> = Mutex::new(Vec::new());
/// 设备地址 → 最近一次读到的蓝牙名（离线卡片/重启恢复时仍能显示系统名）。
static KNOWN_REMOTE_NAMES: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());
/// 设备地址 → DIS 2A24 硬件型号（如 A3 / A0 / RC003）。用于多 Chromecast 时区分
/// 固件代际（A3 HOGP 走 Raw Input 的精确设备 token，A0 走 ETW 8 字节通知）。
static KNOWN_HARDWARE_MODELS: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

fn note_remote_hardware_model(address: u64, model: &str) {
    let address = address & 0xFFFF_FFFF_FFFF;
    let model = model.trim().to_ascii_uppercase();
    if model.is_empty() {
        return;
    }
    let mut models = KNOWN_HARDWARE_MODELS
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = models.iter_mut().find(|(known, _)| *known == address) {
        entry.1 = model;
    } else {
        models.push((address, model));
    }
}

pub fn remote_hardware_model(address: u64) -> Option<String> {
    let address = address & 0xFFFF_FFFF_FFFF;
    KNOWN_HARDWARE_MODELS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|(known, _)| *known == address)
        .map(|(_, model)| model.clone())
}

/// 多遥控器（2026-12-24）：连接早期记录设备型号（按 BLE 地址）。
pub fn note_remote_model(address: u64, model: RemoteModel) {
    let address = address & 0xFFFF_FFFF_FFFF;
    let mut models = KNOWN_REMOTE_MODELS
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = models.iter_mut().find(|(known, _)| *known == address) {
        entry.1 = model;
    } else {
        models.push((address, model));
    }
}

/// 按 BLE 地址查设备型号（在线会话优先，其次连接早期记录的型号）。
pub fn remote_model_for_address(address: u64) -> Option<RemoteModel> {
    let address = address & 0xFFFF_FFFF_FFFF;
    {
        let live = LIVE_REMOTE_ADDRESSES
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(session) = live
            .iter()
            .find(|session| session.address == address && session.model != RemoteModel::Unknown)
        {
            return Some(session.model);
        }
    }
    KNOWN_REMOTE_MODELS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|(known, _)| *known == address)
        .map(|(_, model)| *model)
}

pub fn note_remote_name(address: u64, name: &str) {
    let address = address & 0xFFFF_FFFF_FFFF;
    let name = name.trim();
    if name.is_empty() {
        return;
    }
    let mut names = KNOWN_REMOTE_NAMES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = names.iter_mut().find(|(known, _)| *known == address) {
        entry.1 = name.to_owned();
    } else {
        names.push((address, name.to_owned()));
    }
}

pub fn remote_name_for_address(address: u64) -> Option<String> {
    let address = address & 0xFFFF_FFFF_FFFF;
    KNOWN_REMOTE_NAMES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|(known, _)| *known == address)
        .map(|(_, name)| name.clone())
}

fn active_address_from(live: &[LiveRemoteSession]) -> Option<u64> {
    if live.is_empty() {
        return None;
    }
    if let Some(target) = crate::remote_target::get() {
        if live.iter().any(|session| session.address == target) {
            return Some(target);
        }
    }
    live.first().map(|session| session.address)
}

/// 当前活动在线遥控器的地址：目标 = remote_target 的当前活动设备（若它在线），
/// 否则任一在线设备。
pub fn active_remote_address() -> Option<u64> {
    let live = LIVE_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    active_address_from(live.as_slice())
}

/// 当前活动在线遥控器的型号（多遥控器：优先活动地址；否则第一支在线）。
pub fn active_remote_model() -> Option<RemoteModel> {
    let live = LIVE_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let active = active_address_from(live.as_slice())?;
    live.iter()
        .find(|session| session.address == active)
        .map(|session| session.model)
}

/// 多遥控器（2026-12-24）：全部在线会话的（地址, 型号）——管线按连接分别处理
/// Chromecast 普通键与 RC003 三键。
pub fn live_remote_sessions() -> Vec<(u64, RemoteModel)> {
    LIVE_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|session| (session.address, session.model))
        .collect()
}

/// D2 改绑目标：不能随「语音开始切活动设备」在 Chromecast 与唯一 RC003 之间
/// 反复恢复/改绑（D2 改绑实测约 1.3–1.8 秒，期间首按合成的 RightAlt 会丢失，
/// 表现为小米语音第一次拉不起）。活动设备是 Chromecast/RC001 时，只要在线
/// RC003 恰好一支，就继续把它作为 D2 目标保持稳定；多支 RC003 无法唯一确定
/// 时仍 fail-open。
pub(crate) fn d2_rebind_target_from(
    active_address: Option<u64>,
    active_model: Option<RemoteModel>,
    live: &[(u64, RemoteModel)],
) -> Option<u64> {
    match active_model {
        Some(RemoteModel::Rc003) => active_address,
        Some(RemoteModel::Chromecast) | Some(RemoteModel::Rc001) => {
            let mut rc003 = live
                .iter()
                .filter(|(_, model)| *model == RemoteModel::Rc003)
                .map(|(address, _)| *address);
            let first = rc003.next()?;
            rc003.next().is_none().then_some(first)
        }
        Some(RemoteModel::Unknown) | None => active_address,
    }
}

pub fn d2_rebind_target_address() -> Option<u64> {
    let live = LIVE_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let active_address = active_address_from(live.as_slice());
    let active_model = active_address.and_then(|address| {
        live.iter()
            .find(|session| session.address == address)
            .map(|session| session.model)
    });
    let sessions: Vec<(u64, RemoteModel)> = live
        .iter()
        .map(|session| (session.address, session.model))
        .collect();
    drop(live);
    d2_rebind_target_from(active_address, active_model, &sessions)
}

fn note_remembered_remote_address(address: u64) {
    let address = address & 0xFFFF_FFFF_FFFF;
    if address == 0 {
        return;
    }
    let mut addresses = REMEMBERED_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if !addresses.contains(&address) {
        addresses.push(address);
    }
}

/// 已记住/在线的全部 Chromecast 地址（含 GATT 暂时未连接的已记住设备）。
/// 供 ETW 按键归属把休眠的 A3 也视为候选，避免它在场时把连接猜给另一支。
pub fn remembered_cast_addresses() -> Vec<u64> {
    let mut addresses = REMEMBERED_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    for (address, model) in live_remote_sessions() {
        if model == RemoteModel::Chromecast && !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    addresses.retain(|address| remote_model_for_address(*address) == Some(RemoteModel::Chromecast));
    addresses.sort_unstable();
    addresses
}

fn set_active_remote_address(address: u64, generation: u64, model: RemoteModel) {
    let address = address & 0xFFFF_FFFF_FFFF;
    let generation = generation.max(1);
    let mut live = LIVE_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = live.iter_mut().find(|session| session.address == address) {
        entry.generation = generation;
        entry.model = model;
    } else {
        live.push(LiveRemoteSession {
            address,
            generation,
            model,
        });
    }
}

fn clear_active_remote_address(address: u64, generation: u64) {
    let address = address & 0xFFFF_FFFF_FFFF;
    let generation = generation.max(1);
    let mut live = LIVE_REMOTE_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // 仅当该地址的代次仍是该会话的代次时移除（旧会话迟到 Drop 不得清掉新会话）。
    live.retain(|session| !(session.address == address && session.generation == generation));
}

static DIAGNOSTIC_LOG_PATH: OnceLock<std::path::PathBuf> = OnceLock::new();
static DIAGNOSTIC_LOG_METADATA: OnceLock<DiagnosticLogMetadata> = OnceLock::new();
/// 最近一次中止语音会话的稳定原因。诊断服务在语音回到 Idle 时取走它，
/// 把「有采样但被中止」和「正常说完」区分开；取走后清空，避免串到下一次会话。
/// 中止语音会话的稳定原因队列。每次中止带采样数入队，诊断服务在下一次
/// 运行态观测时全部取走；不能只保留一个值，否则快速连续中止会丢前一条。
static VOICE_TERMINAL_FAILURES: Mutex<VecDeque<VoiceTerminalFailure>> = Mutex::new(VecDeque::new());
const MAX_VOICE_TERMINAL_FAILURES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceTerminalFailure {
    pub reason: &'static str,
    pub samples: u64,
}

pub fn note_voice_terminal_failure(reason: &'static str, samples: u64) {
    if let Ok(mut failures) = VOICE_TERMINAL_FAILURES.lock() {
        if failures.len() >= MAX_VOICE_TERMINAL_FAILURES {
            failures.pop_front();
        }
        failures.push_back(VoiceTerminalFailure { reason, samples });
    }
}

/// 兼容旧的单原因调用方；没有采样数的调用按 0 记录。
pub fn note_voice_terminal_reason(reason: &'static str) {
    note_voice_terminal_failure(reason, 0);
}

pub fn take_voice_terminal_failures() -> Vec<VoiceTerminalFailure> {
    VOICE_TERMINAL_FAILURES
        .lock()
        .map(|mut failures| failures.drain(..).collect())
        .unwrap_or_default()
}

/// 兼容旧的单原因测试/调用方：取走最早的一条原因。
pub fn take_voice_terminal_reason() -> Option<&'static str> {
    VOICE_TERMINAL_FAILURES
        .lock()
        .ok()
        .and_then(|mut failures| failures.pop_front().map(|failure| failure.reason))
}

pub fn clear_voice_terminal_reason() {
    if let Ok(mut failures) = VOICE_TERMINAL_FAILURES.lock() {
        failures.clear();
    }
}

/// 在任何功能组件启动前配置生产诊断日志。环境变量仍可覆盖路径，方便受控取证；
/// 但落在产品根目录 `%LOCALAPPDATA%\SayAll`（而非其下的 `Logs`）的覆盖会归一到
/// `Logs\<原文件名>`，避免历史测试变量把日志和「打开日志目录」带到上一层。
/// 正式应用由宿主传入 LocalAppData 下的固定路径，日志内容绝不打印该路径。
pub fn initialize_diagnostic_log(
    default_path: std::path::PathBuf,
    metadata: DiagnosticLogMetadata,
) -> bool {
    let override_path = std::env::var_os("SAYALL_GATT_LOG").map(std::path::PathBuf::from);
    let path = crate::diagnostic_log::resolve_log_path(default_path, override_path.clone());
    let parent_ready = path
        .parent()
        .map(|parent| std::fs::create_dir_all(parent).is_ok())
        .unwrap_or(false);
    let _ = DIAGNOSTIC_LOG_PATH.set(path.clone());
    let _ = DIAGNOSTIC_LOG_METADATA.set(metadata);
    if override_path
        .as_ref()
        .is_some_and(|original| original != &path)
    {
        gatt_note("diagnostic_log path_normalized reason=override_outside_logs".to_owned());
    }
    parent_ready
        && diagnostic_log_path()
            .map(|path| crate::diagnostic_log::probe(&path))
            .unwrap_or(false)
}

/// 诊断日志实际落盘目录（供"打开日志目录"入口定位）。
///
/// 与 `gatt_sink()` 取同一路径来源，因此 `SAYALL_GATT_LOG` 覆盖时也返回真实目录，
/// 不会指错地方。注意隐私边界：该路径只允许回给本机 UI，**不得写入日志内容**
/// （日志条目里出现用户路径违反 AGENTS.md 的隐私规则）。
pub fn diagnostic_log_directory() -> Option<std::path::PathBuf> {
    diagnostic_log_path()?
        .parent()
        .map(std::path::Path::to_path_buf)
}

/// 诊断日志的实际文件路径（含 `SAYALL_GATT_LOG` 覆盖）。
///
/// 用途仅限**同一用户范围内的进程间约定**：桥接描述文件把该路径交给提权助手，
/// 让助手的日志与主程序写进同一个文件（2026-10-01 用户要求：报障一次只拉一份
/// 日志）。与 `diagnostic_log_directory` 同理，**不得**把该路径写进日志正文。
pub fn diagnostic_log_path() -> Option<std::path::PathBuf> {
    DIAGNOSTIC_LOG_PATH
        .get()
        .cloned()
        .or_else(|| std::env::var_os("SAYALL_GATT_LOG").map(std::path::PathBuf::from))
}

/// ATVV 诊断日志（宿主默认写入 LocalAppData；SAYALL_GATT_LOG 可覆盖路径）。
/// 控制通知与 TRANSMIT 写入保留长度及有限预览用于协议取证；音频通知不在这里
/// 逐包落盘，防止泄露语音内容并避免高频刷盘，改由音频会话终态聚合记录。
///
/// 2026-10-08 起改为**每次写入重新打开文件**（`diagnostic_log::append_line`），原因有二：
///
/// ① 轮转：单个文件超过 10 MB 就换新文件；主程序与提权助手共用同一份日志，
///    任何长句柄都会在**对方**轮转之后继续写给已被改名的旧文件，导致新文件缺行；
/// ② 自愈：旧实现用 `OnceLock` 钉住句柄，首次调用若没有 env/路径就把"无 sink"
///    永久冻结（2026-10-04 修订为延迟判定；2026-10-05 评审把"同进程内先后设置
///    SAYALL_GATT_LOG 的测试互不绑定"钉进了回归）。每次重开的语义天然满足这条回归。
fn diagnostic_log_append(line: &str) -> bool {
    let Some(path) = DIAGNOSTIC_LOG_PATH
        .get()
        .cloned()
        .or_else(|| std::env::var_os("SAYALL_GATT_LOG").map(std::path::PathBuf::from))
    else {
        return false;
    };
    crate::diagnostic_log::append_line(&path, line)
}

/// 把已经通过公开白名单的 `PUBLIC_EVENT` 同时写入本地诊断日志。
///
/// Mac `AppLogger.record` 会把公开事件写进加密日志；Windows 也保持同一行为，
/// 便于支持侧只拿 `.rmlog` 就能看到用户主动发送过的同一批事件。失败不影响
/// 内存事件和上传。
pub fn record_public_diagnostic_line(line: &str) -> bool {
    diagnostic_log_append(line)
}

fn gatt_log(kind: &str, bytes: &[u8]) {
    // 原始音频包既是高频数据又可能承载语音内容，生产诊断日志绝不落盘。
    // 会话级音频统计由 audio.rs 在开始、排空、失败时聚合记录。
    if kind == "A" {
        return;
    }
    let timestamp = utc_timestamp();
    let metadata = DIAGNOSTIC_LOG_METADATA.get();
    let preview: String = bytes
        .iter()
        .take(24)
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let _ = diagnostic_log_append(&format!(
        "{timestamp} pid={} ver={} build={} component=gatt event=packet direction={kind} byte_count={} preview=[{preview}]",
        std::process::id(),
        metadata
            .map(|value| value.app_version.as_str())
            .unwrap_or("unknown"),
        metadata
            .map(|value| value.app_build.as_str())
            .unwrap_or("unknown"),
        bytes.len()
    ));
}

/// 功能点结构化诊断标记（同 SAYALL_GATT_LOG 开关；AGENTS.md"功能点必须自带
/// 日志"规范）：语音链路的分支决策、外部调用结果与关键耗时以 "N" 标记
/// 行落盘，报障后一次日志拉取即可定位环节。格式与 gatt_log 对齐：
/// `N <墙钟ms> len=  0 note=<结构化键值>`。
/// 2026-09-05 起对 src-tauri 应用层公开（应用内更新流程等非 GATT 功能点
/// 复用同一日志载体与格式），保持"一次日志拉取"覆盖全部功能点。
pub fn gatt_note(note: String) {
    let timestamp = utc_timestamp();
    let metadata = DIAGNOSTIC_LOG_METADATA.get();
    let _ = diagnostic_log_append(&format!(
        "{timestamp} pid={} ver={} build={} source_revision={} build_channel={} release_tag={} {note}",
        std::process::id(),
        metadata.map(|value| value.app_version.as_str()).unwrap_or("unknown"),
        metadata.map(|value| value.app_build.as_str()).unwrap_or("unknown"),
        metadata.map(|value| value.source_revision.as_str()).unwrap_or("unknown"),
        metadata.map(|value| value.build_channel.as_str()).unwrap_or("unknown"),
        metadata.map(|value| value.release_tag.as_str()).unwrap_or("unknown"),
    ));
}

/// 轮转文件名用的紧凑 UTC 时间戳（形如 `20261008T063158984Z`）：只保留 ASCII
/// 字母数字——既可做 Windows 文件名，也可按字典序当时间序（`diagnostic_log::prune`
/// 依赖这一点）。
pub(crate) fn utc_stamp_compact() -> String {
    utc_timestamp()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

fn utc_timestamp() -> String {
    let duration = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format_utc_timestamp(duration)
}

fn format_utc_timestamp(duration: std::time::Duration) -> String {
    let total_seconds = duration.as_secs() as i64;
    let days = total_seconds.div_euclid(86_400);
    let seconds_of_day = total_seconds.rem_euclid(86_400);
    // Howard Hinnant 的 civil_from_days 算法；避免为日志时间戳引入运行时依赖。
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{:03}Z",
        duration.subsec_millis()
    )
}

fn subscribe(
    characteristic: &GattCharacteristic,
    sender: Sender<WorkerMessage>,
    channel: WorkerChannel,
    connection_generation: u64,
    audio_epoch: Option<Arc<AtomicU64>>,
) -> Result<i64, PlatformError> {
    let callback_sender = sender.clone();
    let handler_audio_epoch = audio_epoch;
    let handler = TypedEventHandler::<GattCharacteristic, GattValueChangedEventArgs>::new(
        move |_, args| {
            let result = args
                .ok()
                .and_then(|args| args.CharacteristicValue())
                .and_then(|buffer| buffer_to_vec(&buffer));
            match result {
                Ok(bytes) => {
                    // 电量通知低频且单字节，走结构化 note，不落原始包。
                    if !matches!(channel, WorkerChannel::Battery) {
                        gatt_log(
                            match channel {
                                WorkerChannel::Audio => "A",
                                WorkerChannel::Control => "C",
                                WorkerChannel::Battery => unreachable!(),
                            },
                            &bytes,
                        );
                    }
                    if matches!(channel, WorkerChannel::Audio) {
                        AUDIO_NOTIFY_COUNT.fetch_add(1, Ordering::Relaxed);
                        AUDIO_NOTIFY_BYTES.fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    }
                    // 控制通知（遥控器按键活动，含语音会话 0x04）：在此刻
                    // ——GATT 回调线程，刚被事件唤醒、不经工作线程队列——
                    // 直接武装 F5 抑制宽限。遥控器闲置后首按时应用自身被
                    // 后台节流，工作线程的 set_session_active 可拖 ~120ms，
                    // F5 的 60ms 有界等待等不到它而泄漏（2026-09-05 21:08
                    // 实证：F5 D 泄漏 3ms 后和弦注入 → 三键拒绝 → 首按
                    // 失败）。HID F5 正常比 0x04 晚 60-90ms 到达，落在
                    // 250ms 宽限内被即时吞下。
                    if matches!(channel, WorkerChannel::Control) {
                        crate::key_suppressor::arm_grace();
                    }
                    let epoch = handler_audio_epoch
                        .as_ref()
                        .map_or(0, |value| value.load(Ordering::Relaxed));
                    let message = match channel {
                        WorkerChannel::Audio => WorkerMessage::Audio {
                            connection_generation,
                            epoch,
                            bytes,
                        },
                        WorkerChannel::Control => WorkerMessage::Control {
                            connection_generation,
                            bytes,
                        },
                        WorkerChannel::Battery => {
                            let reading = crate::battery::gatt_level_reading(&bytes, "gatt_notify");
                            gatt_note(format!(
                                "remote_battery phase=notify source={} reason={} level={} connection_generation={}",
                                reading.source,
                                reading.reason,
                                reading
                                    .level
                                    .map_or_else(|| "unknown".to_owned(), |level| level.to_string()),
                                connection_generation,
                            ));
                            WorkerMessage::BatteryRead {
                                connection_generation,
                                reading,
                            }
                        }
                    };
                    let _ = callback_sender.send(message);
                }
                Err(error) => {
                    let _ = callback_sender.send(WorkerMessage::CallbackError {
                        connection_generation,
                        error: format!("读取 GATT 通知失败：{error}"),
                    });
                }
            }
            Ok(())
        },
    );
    let token = characteristic
        .ValueChanged(&handler)
        .map_err(windows_error)?;
    let enable_result = (|| -> Result<(), PlatformError> {
        let properties = characteristic
            .CharacteristicProperties()
            .map_err(windows_error)?;
        let descriptor = if has_property(properties, GattCharacteristicProperties::Notify) {
            GattClientCharacteristicConfigurationDescriptorValue::Notify
        } else if has_property(properties, GattCharacteristicProperties::Indicate) {
            GattClientCharacteristicConfigurationDescriptorValue::Indicate
        } else {
            return Err(PlatformError::Gatt(
                "特征不支持 Notify 或 Indicate".to_owned(),
            ));
        };
        let operation = characteristic
            .WriteClientCharacteristicConfigurationDescriptorAsync(descriptor)
            .map_err(windows_error)?;
        let status = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_enable_notify")?;
        require_success(status, "订阅 GATT 通知")
    })();
    if let Err(error) = enable_result {
        // ValueChanged is registered before CCCD setup. Every later failure must
        // roll that edge back here because the outer partial-session guard only
        // receives a token after this function succeeds.
        let _ = characteristic.RemoveValueChanged(token);
        let _ = disable_notifications(characteristic);
        gatt_note(
            "ble_subscription_rollback result=completed reason=subscription_setup_failed retryable=true"
                .to_owned(),
        );
        return Err(error);
    }
    Ok(token)
}

fn disable_notifications(characteristic: &GattCharacteristic) -> Result<(), PlatformError> {
    let operation = characteristic
        .WriteClientCharacteristicConfigurationDescriptorAsync(
            GattClientCharacteristicConfigurationDescriptorValue::None,
        )
        .map_err(windows_error)?;
    let status = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_disable_notify")?;
    require_success(status, "取消 GATT 通知")
}

/// best-effort 定位标准 Battery Service（0x180F）。设备固件没有 BAS、
/// 服务数量异常或查询失败都返回 None，由调用方回退缓存轮询。
///
/// 走 Cached：BAS 是静态服务声明，缓存命中即够；Uncached 在连接建立瞬间
/// 会再走一次 ATT 服务发现（约 0.7 秒），不值得为电量拖慢「可用」。
fn find_battery_service(device: &BluetoothLEDevice) -> Option<GattDeviceService> {
    let operation = device
        .GetGattServicesForUuidWithCacheModeAsync(BATTERY_SERVICE_UUID, BluetoothCacheMode::Cached)
        .ok()?;
    let result = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_find_battery_service").ok()?;
    if result.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let services = result.Services().ok()?;
    if services.Size().ok()? != 1 {
        return None;
    }
    services.GetAt(0).ok()
}

/// 订阅成功后读一次当前电量作为初始值（best-effort，失败仅记录）。
fn read_battery_level_initial(
    characteristic: &GattCharacteristic,
    sender: &Sender<WorkerMessage>,
    connection_generation: u64,
) {
    let started = Instant::now();
    let outcome = (|| -> Option<crate::battery::BatteryReading> {
        let operation = characteristic.ReadValueAsync().ok()?;
        let result = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_read_battery").ok()?;
        if result.Status().ok()? != GattCommunicationStatus::Success {
            return None;
        }
        let bytes = buffer_to_vec(&result.Value().ok()?).ok()?;
        Some(crate::battery::gatt_level_reading(&bytes, "gatt_read"))
    })();
    match outcome {
        Some(reading) => {
            gatt_note(format!(
                "remote_battery phase=initial_read source={} reason={} level={} elapsed_ms={} connection_generation={}",
                reading.source,
                reading.reason,
                reading
                    .level
                    .map_or_else(|| "unknown".to_owned(), |level| level.to_string()),
                started.elapsed().as_millis(),
                connection_generation,
            ));
            let _ = sender.send(WorkerMessage::BatteryRead {
                connection_generation,
                reading,
            });
        }
        None => gatt_note(format!(
            "remote_battery phase=initial_read result=failed elapsed_ms={} connection_generation={}",
            started.elapsed().as_millis(),
            connection_generation,
        )),
    }
}

/// ATVV 服务的三个特征。一次枚举取回，连接路径不再为每个 UUID 各发一次
/// Uncached 查询（2026-12-13 现场：三次查询串起来约 1 秒）。
struct AtvvCharacteristics {
    transmit: GattCharacteristic,
    audio: GattCharacteristic,
    control: GattCharacteristic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AtvvCharacteristicRole {
    Transmit,
    Audio,
    Control,
}

/// ATVV 服务里每个 UUID 的角色（纯映射，单测覆盖）。
fn atvv_role_for_uuid(uuid: GUID) -> Option<AtvvCharacteristicRole> {
    if uuid == TRANSMIT_UUID {
        Some(AtvvCharacteristicRole::Transmit)
    } else if uuid == AUDIO_UUID {
        Some(AtvvCharacteristicRole::Audio)
    } else if uuid == CONTROL_UUID {
        Some(AtvvCharacteristicRole::Control)
    } else {
        None
    }
}

/// 一次 Uncached 枚举取回 ATVV 三个特征。
///
/// 保留 Uncached：这一步同时承担「服务对象真的可达」的探测职责（`gatt_discovery`
/// 的 cached 路径曾出现 `service_count=1` 但特征全部 `gatt_unreachable`）。
fn enumerate_atvv_characteristics(
    service: &GattDeviceService,
) -> Result<AtvvCharacteristics, PlatformError> {
    let started = Instant::now();
    let operation = service
        .GetCharacteristicsWithCacheModeAsync(BluetoothCacheMode::Uncached)
        .map_err(windows_error)?;
    let result = wait_async(
        operation,
        GATT_DISCOVERY_TIMEOUT,
        "gatt_find_atvv_characteristics",
    )?;
    require_success(result.Status().map_err(windows_error)?, "发现 ATVV 特征")?;
    let characteristics = result.Characteristics().map_err(windows_error)?;
    let count = characteristics.Size().map_err(windows_error)?;
    let mut transmit = None;
    let mut audio = None;
    let mut control = None;
    for index in 0..count {
        let Ok(characteristic) = characteristics.GetAt(index) else {
            continue;
        };
        let Ok(uuid) = characteristic.Uuid() else {
            continue;
        };
        match atvv_role_for_uuid(uuid) {
            Some(AtvvCharacteristicRole::Transmit) if transmit.is_none() => {
                transmit = Some(characteristic);
            }
            Some(AtvvCharacteristicRole::Audio) if audio.is_none() => {
                audio = Some(characteristic);
            }
            Some(AtvvCharacteristicRole::Control) if control.is_none() => {
                control = Some(characteristic);
            }
            _ => {}
        }
    }
    gatt_note(format!(
        "ble_atvv_characteristics phase=enumerated terminal_result={} count={count} transmit={} audio={} control={} elapsed_ms={}",
        if transmit.is_some() && audio.is_some() && control.is_some() {
            "passed"
        } else {
            "failed"
        },
        transmit.is_some(),
        audio.is_some(),
        control.is_some(),
        started.elapsed().as_millis()
    ));
    Ok(AtvvCharacteristics {
        transmit: transmit.ok_or(PlatformError::VoiceCharacteristicMissing("transmit"))?,
        audio: audio.ok_or(PlatformError::VoiceCharacteristicMissing("audio"))?,
        control: control.ok_or(PlatformError::VoiceCharacteristicMissing("control"))?,
    })
}

/// 按 UUID 取特征。`cache` 由调用方决定：ATVV 主路径必须 Uncached（缓存命中
/// 不代表 ATT 可达），电量这类 best-effort 增强项可用 Cached。
fn find_characteristic(
    service: &GattDeviceService,
    uuid: GUID,
    label: &'static str,
    cache: BluetoothCacheMode,
) -> Result<GattCharacteristic, PlatformError> {
    let operation = service
        .GetCharacteristicsForUuidWithCacheModeAsync(uuid, cache)
        .map_err(windows_error)?;
    let result = wait_async(
        operation,
        GATT_DISCOVERY_TIMEOUT,
        "gatt_find_atvv_characteristic",
    )?;
    require_success(result.Status().map_err(windows_error)?, "发现 ATVV 特征")?;
    let characteristics = result.Characteristics().map_err(windows_error)?;
    if characteristics.Size().map_err(windows_error)? != 1 {
        return Err(PlatformError::VoiceCharacteristicMissing(label));
    }
    characteristics.GetAt(0).map_err(windows_error)
}

/// 是否需要读取 2A24 型号（纯判定，便于单测）。
///
/// 型号只用于界面展示；只有名称无法区分型号**且链路已经 Connected** 时才值得
/// 发起 GATT 查询。断链时查询会等到超时，2026-11-01 用户日志里正是它把每次
/// 重连额外拖长 5 秒。
fn should_read_model_number(
    inferred: RemoteModel,
    link_status: Option<BluetoothConnectionStatus>,
) -> bool {
    inferred == RemoteModel::Unknown && link_status == Some(BluetoothConnectionStatus::Connected)
}

/// 断链后是否还值得写 CCCD 关闭通知（纯判定）。
///
/// 物理断开后 CCCD 写不进去；继续尝试只会让清理多等两个 5 秒超时，并把
/// 未完成的写入留给系统队列。只在链路仍 Connected 时写，其余情况直接
/// 退订本地事件并 Close。
fn should_disable_notifications(link_status: Option<BluetoothConnectionStatus>) -> bool {
    link_status == Some(BluetoothConnectionStatus::Connected)
}

fn read_remote_model(device: &BluetoothLEDevice) -> Option<RemoteModel> {
    // 型号只用于界面显示，绝不能阻塞语音主路径（2026-10-21 现场：设备名是
    // 通用“小米蓝牙语音遥控器”，这里在旧的半死链路上无限等待，工作线程
    // 连 `service_discovery` 都没走到）。Device Information 是静态数据，
    // 用缓存查询；缓存缺失就回退 Unknown。
    let operation = device
        .GetGattServicesForUuidWithCacheModeAsync(
            DEVICE_INFORMATION_SERVICE_UUID,
            BluetoothCacheMode::Cached,
        )
        .ok()?;
    let result = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_remote_model_service").ok()?;
    if result.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let services = result.Services().ok()?;
    if services.Size().ok()? != 1 {
        return None;
    }
    let service = services.GetAt(0).ok()?;
    let model = read_model_number(&service);
    let _ = service.Close();
    model
}

fn read_model_number_string(service: &GattDeviceService) -> Option<String> {
    let operation = service
        .GetCharacteristicsForUuidWithCacheModeAsync(MODEL_NUMBER_UUID, BluetoothCacheMode::Cached)
        .ok()?;
    let result = wait_async(
        operation,
        GATT_ASYNC_TIMEOUT,
        "gatt_remote_model_characteristic",
    )
    .ok()?;
    if result.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let characteristics = result.Characteristics().ok()?;
    if characteristics.Size().ok()? != 1 {
        return None;
    }
    let characteristic = characteristics.GetAt(0).ok()?;
    let operation = characteristic
        .ReadValueWithCacheModeAsync(BluetoothCacheMode::Cached)
        .ok()?;
    let value = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_remote_model_read").ok()?;
    if value.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let bytes = buffer_to_vec(&value.Value().ok()?).ok()?;
    String::from_utf8(bytes)
        .ok()
        .map(|value| value.trim().to_owned())
}

fn read_model_number(service: &GattDeviceService) -> Option<RemoteModel> {
    read_model_number_string(service).and_then(|model| remote_model_from_model_number(&model))
}

fn read_device_model_string(device: &BluetoothLEDevice) -> Option<String> {
    let operation = device
        .GetGattServicesForUuidWithCacheModeAsync(
            DEVICE_INFORMATION_SERVICE_UUID,
            BluetoothCacheMode::Cached,
        )
        .ok()?;
    let result = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_hw_model_service").ok()?;
    if result.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let services = result.Services().ok()?;
    if services.Size().ok()? != 1 {
        return None;
    }
    let service = services.GetAt(0).ok()?;
    let model = read_model_number_string(&service);
    let _ = service.Close();
    model
}

fn note_chromecast_hardware_model(address: u64, device: &BluetoothLEDevice) {
    let Some(hw) = read_device_model_string(device) else {
        return;
    };
    let hw = hw.trim().to_ascii_uppercase();
    if hw.is_empty() {
        return;
    }
    note_remote_hardware_model(address, &hw);
    let kind = if hw.contains("A3") {
        "a3"
    } else if hw.contains("A0") {
        "a0"
    } else {
        "other"
    };
    gatt_note(format!(
        "ble_hw_model phase=completed terminal_result=passed source=gatt_2a24 firmware={kind}"
    ));
}

fn buffer_to_vec(buffer: &IBuffer) -> windows::core::Result<Vec<u8>> {
    let mut bytes = vec![0; buffer.Length()? as usize];
    let reader = DataReader::FromBuffer(buffer)?;
    reader.ReadBytes(&mut bytes)?;
    let _ = reader.Close();
    Ok(bytes)
}

/// 无缓存服务刷新与归因探测串行化：同一时刻只允许一次 GATT 发现请求，
/// 这样 ETW 观察到的发现响应连接可以唯一对应到本次刷新的目标地址。
static GATT_REFRESH_LOCK: Mutex<()> = Mutex::new(());
static GATT_ATTRIBUTION_PROBE: Mutex<Option<GattAttributionProbe>> = Mutex::new(None);
/// Chromecast 专用归因探测：无缓存刷新串行且等静默窗后再挂标，给重启后
/// 没有 ConnectionComplete 的 HOGP 常驻连接一个精确的「地址 ↔ 连接句柄」证据。
static CAST_ATTRIBUTION_PROBE: Mutex<Option<GattAttributionProbe>> = Mutex::new(None);
/// 上一次无缓存刷新完成时刻：探测挂标前要等它在 ETW 中继里的迟到发现帧落地。
static GATT_REFRESH_LAST_DONE: Mutex<Option<Instant>> = Mutex::new(None);
const GATT_ATTRIBUTION_PROBE_LINGER: Duration = Duration::from_millis(900);
const GATT_ATTRIBUTION_PROBE_WINDOW: Duration = Duration::from_millis(1500);
/// 探测挂标前的静默窗：发现帧经 ETW/SYSTEM 服务中继约有 100–300ms 批量延迟，
/// 必须覆盖上一次刷新（如 BLE 会话 Ready 触发的无缓存刷新）的迟到帧。否则
/// 探测标记先于这些帧生效，会把上一支遥控器的连接误绑成探测目标
/// （2026-12-31 真机：两支小米连接归属互换，按 Home 同时打开无线麦与 Chrome）。
const GATT_ATTRIBUTION_SETTLE: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, Copy)]
struct GattAttributionProbe {
    address: u64,
    active: bool,
    updated_at: Instant,
}

fn probe_address_in(slot: &Mutex<Option<GattAttributionProbe>>) -> Option<u64> {
    let probe = *slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let probe = probe?;
    (probe.active || probe.updated_at.elapsed() <= GATT_ATTRIBUTION_PROBE_WINDOW)
        .then_some(probe.address)
}

fn clear_probe_in(slot: &Mutex<Option<GattAttributionProbe>>, address: u64) {
    let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if slot.is_some_and(|probe| probe.address == address) {
        *slot = None;
    }
}

fn begin_probe_in(slot: &Mutex<Option<GattAttributionProbe>>, address: u64) {
    let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(GattAttributionProbe {
        address,
        active: true,
        updated_at: Instant::now(),
    });
}

/// 刷新完成：仅在标记仍属于本次探测时转入「等待中继送达」；若发现帧已
/// 提前绑定并清掉标记，不得重新挂回旧地址。
fn finish_probe_in(slot: &Mutex<Option<GattAttributionProbe>>, address: u64) {
    let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(probe) = slot.as_mut() {
        if probe.address == address {
            probe.active = false;
            probe.updated_at = Instant::now();
        }
    }
}

/// 当前归因探测目标地址（正在进行，或刚结束仍在等待 ETW 中继送达发现响应）。
pub(crate) fn attribution_probe_address() -> Option<u64> {
    probe_address_in(&GATT_ATTRIBUTION_PROBE)
}

/// 探测已成功绑定连接：立即撤掉标记，避免迟到发现帧串到下一支。
pub(crate) fn clear_attribution_probe(address: u64) {
    clear_probe_in(&GATT_ATTRIBUTION_PROBE, address);
}

fn begin_attribution_probe(address: u64) {
    begin_probe_in(&GATT_ATTRIBUTION_PROBE, address);
}

fn finish_attribution_probe(address: u64) {
    finish_probe_in(&GATT_ATTRIBUTION_PROBE, address);
}

pub(crate) fn cast_attribution_probe_address() -> Option<u64> {
    probe_address_in(&CAST_ATTRIBUTION_PROBE)
}

pub(crate) fn clear_cast_attribution_probe(address: u64) {
    clear_probe_in(&CAST_ATTRIBUTION_PROBE, address);
}

fn begin_cast_attribution_probe(address: u64) {
    begin_probe_in(&CAST_ATTRIBUTION_PROBE, address);
}

fn finish_cast_attribution_probe(address: u64) {
    finish_probe_in(&CAST_ATTRIBUTION_PROBE, address);
}

fn note_gatt_refresh_done() {
    let mut slot = GATT_REFRESH_LAST_DONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(Instant::now());
}

fn last_gatt_refresh_done() -> Option<Instant> {
    *GATT_REFRESH_LAST_DONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 探测挂标前还需等待的剩余静默时长（上一次刷新完成未满静默窗时）。
fn attribution_probe_settle_wait(last_done: Option<Instant>, now: Instant) -> Option<Duration> {
    let last_done = last_done?;
    let elapsed = now.saturating_duration_since(last_done);
    (elapsed < GATT_ATTRIBUTION_SETTLE).then(|| GATT_ATTRIBUTION_SETTLE - elapsed)
}

fn perform_uncached_service_refresh(address: u64) -> Result<usize, PlatformError> {
    let operation = BluetoothLEDevice::FromBluetoothAddressAsync(address).map_err(windows_error)?;
    let device = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_refresh_device")?;
    let count = (|| -> Result<usize, PlatformError> {
        let operation = device
            .GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)
            .map_err(windows_error)?;
        let result = wait_async(operation, GATT_ASYNC_TIMEOUT, "gatt_refresh_services")?;
        let status = result.Status().map_err(windows_error)?;
        require_success(status, "刷新 GATT 服务列表")?;
        let count = result
            .Services()
            .ok()
            .and_then(|list| list.Size().ok())
            .unwrap_or(0);
        Ok(count as usize)
    })();
    // 辅助设备对象用完即关，避免长期占用同一对端设备的服务句柄。
    let _ = device.Close();
    count
}

fn log_uncached_service_refresh(outcome: Result<usize, PlatformError>) {
    match outcome {
        Ok(count) => gatt_note(format!("gatt_refresh result=passed services={count}")),
        Err(error) => gatt_note(format!("gatt_refresh result=failed reason={error}")),
    }
}

/// 独立设备的一次 Uncached 全服务枚举（§5.4 绑定证据，fire-and-forget）。
///
/// 应用主路径的 `GetGattServicesForUuidAsync(Uncached)` 可能被 Windows 直接
/// 以 PnP 服务缓存应答（毫秒级、无线上流量）；EM 观测不到发现响应，RC003
/// 绑定因此拿不到"地址/服务 UUID ↔ ACL 句柄"的证据。这里用新设备对象做
/// 一次全枚举，实测会产生 Read By Group/Type 的线上响应（spike 轮 6）。
pub(crate) fn spawn_uncached_service_refresh(address: u64) {
    let is_cast = remote_model_for_address(address) == Some(RemoteModel::Chromecast);
    let _ = thread::Builder::new()
        .name("gatt-refresh".to_owned())
        .spawn(move || {
            let _serial = GATT_REFRESH_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !is_cast {
                let outcome = perform_uncached_service_refresh(address);
                note_gatt_refresh_done();
                log_uncached_service_refresh(outcome);
                return;
            }
            // Chromecast：串行刷新前先等上一次刷新的迟到发现帧落地，再挂本次
            // 地址的探测标记；刷新产生的 CastDiscovery 只能归属到这台遥控器。
            if let Some(wait) =
                attribution_probe_settle_wait(last_gatt_refresh_done(), Instant::now())
            {
                thread::sleep(wait);
            }
            begin_cast_attribution_probe(address);
            let outcome = perform_uncached_service_refresh(address);
            note_gatt_refresh_done();
            log_uncached_service_refresh(outcome);
            finish_cast_attribution_probe(address);
            thread::sleep(GATT_ATTRIBUTION_PROBE_LINGER);
            clear_cast_attribution_probe(address);
        });
}

/// 多支小米同时在线且连接句柄尚无地址证据时，按地址串行发起一次无缓存 GATT
/// 刷新；该次刷新产生的发现响应会命中 `attribution_probe_address()`，应用侧据此
/// 把连接句柄精确绑定到该地址（不猜、不复用其它连接的 token）。
pub(crate) fn spawn_gatt_attribution_probe(address: u64) {
    let _ = thread::Builder::new()
        .name("gatt-attribution-probe".to_owned())
        .spawn(move || {
            let _serial = GATT_REFRESH_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            // 锁已持有（不会再有新刷新），但上一次刷新的发现帧仍可能在 ETW
            // 中继里批量排队；等它们落地后再挂探测标记，避免误绑上一支连接。
            if let Some(wait) =
                attribution_probe_settle_wait(last_gatt_refresh_done(), Instant::now())
            {
                thread::sleep(wait);
            }
            begin_attribution_probe(address);
            let outcome = perform_uncached_service_refresh(address);
            note_gatt_refresh_done();
            log_uncached_service_refresh(outcome);
            // 刷新返回后 ETW 中继仍可能有约 100–300ms 的批量延迟：保留标记等待
            // 发现帧送达；发现帧绑定成功时会被 clear_attribution_probe 提前清掉。
            finish_attribution_probe(address);
            thread::sleep(GATT_ATTRIBUTION_PROBE_LINGER);
            clear_attribution_probe(address);
        });
}

/// 仍挂在辅助后台线程里、还没返回的 WinRT 调用数（issue #618）：包括「超时被
/// 放弃的有界调用」和「迟迟不返回的异步取消线程」。
///
/// 这些线程会继续持有设备/服务/操作对象引用；重试若无上限累积，重复失败会把
/// Windows BLE 资源耗尽（2026-09-16 的 `0x80070008` 教训）。达到上限后新的
/// 有界调用快速失败、新的异步取消直接跳过，等挂起调用真正返回后计数回落再恢复。
static STUCK_WINRT_CALLS: AtomicUsize = AtomicUsize::new(0);
/// 同时挂起的 WinRT 辅助调用上限。
const MAX_STUCK_WINRT_CALLS: usize = 3;

/// 超时后的 `IAsyncOperation::Cancel()` 交给独立线程发出。
///
/// issue #618（2026-12-22 现场）：Bluetooth GATT 栈半死状态下 `Cancel()` 自己
/// 可能长时间不返回；旧实现把它同步放在超时分支里、且排在超时日志之前，结果
/// 连 `async_wait` 超时行都没有出现，单线程 BLE worker 永久卡在超时分支。
/// 放到独立线程后超时分支立即返回 `OperationTimedOut`，取消迟到与否都不影响
/// worker 继续清理、退避和响应链路/设备到达事件。取消线程运行期间计入
/// [`STUCK_WINRT_CALLS`]，到上限后不再创建新线程（直接丢弃 operation 引用）。
fn cancel_winrt_operation_async<T>(operation: IAsyncOperation<T>)
where
    T: windows::core::RuntimeType + 'static,
{
    let pending_stuck = STUCK_WINRT_CALLS.load(Ordering::Acquire);
    if pending_stuck >= MAX_STUCK_WINRT_CALLS {
        gatt_note(format!(
            "async_wait_cancel action=skipped reason=stuck_calls_cap pending_stuck={pending_stuck} cap={MAX_STUCK_WINRT_CALLS}"
        ));
        return;
    }
    STUCK_WINRT_CALLS.fetch_add(1, Ordering::AcqRel);
    let spawned = thread::Builder::new()
        .name("sayall-winrt-cancel".to_owned())
        .spawn(move || {
            struct StuckCallGuard;
            impl Drop for StuckCallGuard {
                fn drop(&mut self) {
                    STUCK_WINRT_CALLS.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let _guard = StuckCallGuard;
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            let _ = operation.Cancel();
            if initialized {
                unsafe { RoUninitialize() };
            }
        });
    if spawned.is_err() {
        STUCK_WINRT_CALLS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 一次有界调用的生命周期：`done` 由辅助线程收尾（含 panic 展开）置位，
/// `abandoned` 由外层超时置位；只有「超时放弃且调用仍在跑」才计入挂起数，
/// 两者在同一把锁下更新，避免计数与状态竞态。
struct BoundedCallSlot {
    done: bool,
    abandoned: bool,
}

struct BoundedCallFinishGuard {
    slot: Arc<Mutex<BoundedCallSlot>>,
}

impl Drop for BoundedCallFinishGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            slot.done = true;
            if slot.abandoned {
                slot.abandoned = false;
                STUCK_WINRT_CALLS.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

/// 在可放弃的短生命周期 MTA 线程里执行一段可能同步阻塞的 WinRT 调用，
/// 并对结果做有界等待（与 `advertisement_probe::probe_with_timeout` 同一模式）。
///
/// issue #618：登录自启首连时链路还未建立，断链上的 GATT 服务发现启动调用与
/// 超时后的取消都可能长时间不返回（现场 19.4 秒 / 2.7 小时 / 10.8 小时），
/// 单线程的 BLE worker 一旦卡在里面就再也不会重试、处理设备到达或继续初始化，
/// 只有重启进程才恢复。调用方的等待有硬上限：超时返回 `OperationTimedOut`
/// （上层按既有超时语义停止叠加路径、进入退避重试），被放弃线程的迟到结果丢弃。
/// 仍挂起的调用数封顶见 [`MAX_STUCK_WINRT_CALLS`]。
fn run_winrt_call_bounded<T>(
    label: &'static str,
    timeout: Duration,
    call: impl FnOnce() -> T + Send + 'static,
) -> Result<T, PlatformError>
where
    T: Send + 'static,
{
    let pending_stuck = STUCK_WINRT_CALLS.load(Ordering::Acquire);
    if pending_stuck >= MAX_STUCK_WINRT_CALLS {
        gatt_note(format!(
            "winrt_call_guard label={label} phase=completed terminal_result=failed reason=pending_stuck_cap pending_stuck={pending_stuck} cap={MAX_STUCK_WINRT_CALLS}"
        ));
        return Err(PlatformError::OperationTimedOut);
    }
    let started = Instant::now();
    let (sender, receiver) = mpsc::channel();
    let slot = Arc::new(Mutex::new(BoundedCallSlot {
        done: false,
        abandoned: false,
    }));
    let slot_for_call = Arc::clone(&slot);
    let spawned = thread::Builder::new()
        .name("sayall-ble-call".to_owned())
        .spawn(move || {
            let _finish = BoundedCallFinishGuard {
                slot: slot_for_call,
            };
            let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
            let result = if initialized {
                let result = call();
                unsafe { RoUninitialize() };
                Some(result)
            } else {
                None
            };
            if let Some(result) = result {
                let _ = sender.send(result);
            }
        });
    if spawned.is_err() {
        // 线程没起来：slot 随本函数返回直接释放，不计入挂起数。
        gatt_note(format!(
            "winrt_call_guard label={label} phase=completed terminal_result=failed reason=thread_spawn_failed"
        ));
        return Err(PlatformError::WindowsApi(
            "WinRT 调用辅助线程创建失败".to_owned(),
        ));
    }
    match receiver.recv_timeout(timeout) {
        Ok(result) => Ok(result),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            if let Ok(mut guard) = slot.lock() {
                if !guard.done && !guard.abandoned {
                    guard.abandoned = true;
                    // 在锁内计数：辅助线程收尾也先拿同一把锁，避免先减后加下溢。
                    STUCK_WINRT_CALLS.fetch_add(1, Ordering::AcqRel);
                }
            }
            gatt_note(format!(
                "winrt_call_guard label={label} phase=completed terminal_result=failed reason=call_blocked_abandoned timeout_ms={} elapsed_ms={} pending_stuck={}",
                timeout.as_millis(),
                started.elapsed().as_millis(),
                STUCK_WINRT_CALLS.load(Ordering::Acquire)
            ));
            Err(PlatformError::OperationTimedOut)
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            gatt_note(format!(
                "winrt_call_guard label={label} phase=completed terminal_result=failed reason=call_thread_exited elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Err(PlatformError::WindowsApi(
                "WinRT 调用辅助线程未返回结果".to_owned(),
            ))
        }
    }
}

/// 有界等待 WinRT `IAsyncOperation`。
///
/// 连接关键路径统一走本函数。超时后调用 `Cancel`，并把
/// `PlatformError::OperationTimedOut` 交给上层——上层会释放本代会话、
/// 进入重连退避，而不是让工作线程永久卡在一个 GATT 调用里。
fn wait_async<T>(
    operation: IAsyncOperation<T>,
    timeout: Duration,
    label: &'static str,
) -> Result<T, PlatformError>
where
    T: windows::core::RuntimeType + 'static,
{
    let (sender, receiver) = mpsc::channel();
    let handler = AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = sender.send(());
        Ok(())
    });
    operation.SetCompleted(&handler).map_err(windows_error)?;
    match receiver.recv_timeout(timeout) {
        Ok(()) => match operation.Status().map_err(windows_error)? {
            AsyncStatus::Completed => operation.GetResults().map_err(windows_error),
            status => Err(PlatformError::WindowsApi(format!(
                "{label} 异步操作未完成：{status:?}"
            ))),
        },
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // 先落日志再异步取消（issue #618）：`Cancel()` 自己可能阻塞，
            // 放在日志前会让超时行都写不出来。
            gatt_note(format!(
                "async_wait label={label} phase=completed terminal_result=failed reason=timeout timeout_ms={} action=cancel_async",
                timeout.as_millis()
            ));
            cancel_winrt_operation_async(operation);
            Err(PlatformError::OperationTimedOut)
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(PlatformError::WindowsApi(format!(
            "{label} 异步完成回调通道已关闭"
        ))),
    }
}

fn has_property(
    properties: GattCharacteristicProperties,
    expected: GattCharacteristicProperties,
) -> bool {
    properties.0 & expected.0 != 0
}

/// `GattCommunicationStatus` 的语义分类（2026-09-22）。
///
/// 此前 `require_success` 只把状态码拼进中文错误串，`ble_error_code` 又把所有
/// `PlatformError::Gatt` 一律归成 `gatt_status_failed`——结果是
/// **Unreachable(1) / ProtocolError(2) / AccessDenied(3) 在结构化日志里完全
/// 无法区分**，用户报"状态 3"时只能靠肉眼读 raw_error 才认得出来。
/// 这违反 AGENTS.md「一次报障 + 一次日志拉取 = 定位到具体环节」的判据。
///
/// 现在分类在构造点确定，不靠事后解析字符串：状态码既要落进日志
/// （`gatt_status=N`），也要能驱动 UI 文案与后续恢复分流。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GattStatusKind {
    /// 0：成功，不会进入错误路径。
    Success,
    /// 1：设备不可达——链路没建立，通常是遥控器不在无线电上/深度睡眠。
    /// 与"GATT 表损坏"无关，开关无线电对"对端不在广播"通常无益。
    Unreachable,
    /// 2：协议错误——链路在但 GATT 交互出错。
    ProtocolError,
    /// 3：访问被拒绝——权限层故障（节点/句柄被拒、设备被禁用、策略限制），
    /// 与链路问题完全不同的故障层。
    AccessDenied,
    /// 未识别的状态码：保留原始数值，不猜测语义。
    Unknown,
}

impl GattStatusKind {
    fn from_status(status: GattCommunicationStatus) -> Self {
        // 数值来自 windows-0.62.2 绑定：
        // Success=0 / Unreachable=1 / ProtocolError=2 / AccessDenied=3。
        match status.0 {
            0 => Self::Success,
            1 => Self::Unreachable,
            2 => Self::ProtocolError,
            3 => Self::AccessDenied,
            _ => Self::Unknown,
        }
    }
}

fn require_success(
    status: GattCommunicationStatus,
    operation: &'static str,
) -> Result<(), PlatformError> {
    if status == GattCommunicationStatus::Success {
        Ok(())
    } else {
        Err(gatt_status_error(status, operation))
    }
}

/// 构造带语义分类的 GATT 状态错误（2026-09-22）。
///
/// 每个 `GattCommunicationStatus` 用一个**具名错误变体**承载，不再把状态码
/// 格式化成文本再解析回来。这样做的原因有两层：
///
/// 1. **正确性**：曾用「`{操作}返回状态 {N}` + 末尾数字」反解状态码，但
///    `{操作}` 本身可能以数字结尾（如"写入 ATVV 控制命令C4"），反解会静默
///    取到错误数值。结构化字段不能靠解析自由文本得到。
/// 2. **契约**：`PlatformError` 对 `sayall-core` 与 Tauri 层是稳定契约，
///    新增变体而不是改形状，才能保持跨 crate 兼容。
///
/// 错误自带的 `Display` 文本刻意保持历史格式 `{操作}返回状态 {N}`，
/// 因此日志里的 `raw_error` 与升级前逐字一致，跨版本对比不受影响。
fn gatt_status_error(status: GattCommunicationStatus, operation: &'static str) -> PlatformError {
    let message = format!("{operation}返回状态 {}", status.0);
    match GattStatusKind::from_status(status) {
        GattStatusKind::Success => PlatformError::Gatt(message),
        GattStatusKind::Unreachable => PlatformError::GattUnreachable(message),
        GattStatusKind::ProtocolError => PlatformError::GattProtocolError(message),
        GattStatusKind::AccessDenied => PlatformError::GattAccessDenied(message),
        GattStatusKind::Unknown => PlatformError::Gatt(message),
    }
}

/// 状态分类（2026-09-22）。
///
/// 分类直接来自 `PlatformError` 的**具名变体**，不再从错误文本里反解状态码。
fn gatt_status_kind(error: &PlatformError) -> Option<GattStatusKind> {
    match error {
        PlatformError::GattUnreachable(_) => Some(GattStatusKind::Unreachable),
        PlatformError::GattProtocolError(_) => Some(GattStatusKind::ProtocolError),
        PlatformError::GattAccessDenied(_) => Some(GattStatusKind::AccessDenied),
        _ => None,
    }
}

/// 提取 `GattCommunicationStatus` 的原始数值，供 `gatt_status=N` 落盘。
///
/// 分类与数值是一一对应的（见 `GattStatusKind::from_status`），因此由分类
/// 反查数值即可，不需要解析文本——这正是不再回读文本的原因。
fn gatt_status_code(error: &PlatformError) -> Option<i32> {
    match error {
        PlatformError::GattUnreachable(_) => Some(1),
        PlatformError::GattProtocolError(_) => Some(2),
        PlatformError::GattAccessDenied(_) => Some(3),
        _ => None,
    }
}

fn windows_error(error: windows::core::Error) -> PlatformError {
    PlatformError::WindowsApi(error.to_string())
}

fn failed_snapshot(error: String) -> ConnectionSnapshot {
    ConnectionSnapshot {
        phase: ConnectionPhase::Failed,
        last_error: Some(error),
        ..ConnectionSnapshot::default()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct WinRtApartment;

impl Drop for WinRtApartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d2_rebind_target_stays_on_sole_rc003_when_active_switches_to_cast() {
        let cast = 0xAAAA_0000_0001;
        let rc003 = 0xBBBB_0000_0002;
        let rc001 = 0xCCCC_0000_0003;
        let live = vec![
            (cast, RemoteModel::Chromecast),
            (rc003, RemoteModel::Rc003),
            (rc001, RemoteModel::Rc001),
        ];
        assert_eq!(
            d2_rebind_target_from(Some(cast), Some(RemoteModel::Chromecast), &live),
            Some(rc003)
        );
        assert_eq!(
            d2_rebind_target_from(Some(rc003), Some(RemoteModel::Rc003), &live),
            Some(rc003)
        );
        assert_eq!(
            d2_rebind_target_from(Some(rc001), Some(RemoteModel::Rc001), &live),
            Some(rc003)
        );
        let only_cast = vec![(cast, RemoteModel::Chromecast)];
        assert_eq!(
            d2_rebind_target_from(Some(cast), Some(RemoteModel::Chromecast), &only_cast),
            None
        );
        let two_rc003 = vec![
            (cast, RemoteModel::Chromecast),
            (rc003, RemoteModel::Rc003),
            (0xDDDD_0000_0004, RemoteModel::Rc003),
        ];
        assert_eq!(
            d2_rebind_target_from(Some(cast), Some(RemoteModel::Chromecast), &two_rc003),
            None
        );
        assert_eq!(
            d2_rebind_target_from(None, None, &[(rc003, RemoteModel::Unknown)]),
            None
        );
        assert_eq!(
            d2_rebind_target_from(Some(cast), Some(RemoteModel::Unknown), &live),
            Some(cast)
        );
    }

    #[test]
    fn voice_gain_logs_once_per_session_and_on_value_changes() {
        // 每会话首次音频记一条；同一会话同一值不再重复；会话内改值再记一条；
        // 新会话（generation +1）即使值相同也要重新记（对应"这一轮说话"的判读）。
        assert!(should_log_voice_gain(None, 1, 0.0));
        assert!(!should_log_voice_gain(Some((1, 0.0)), 1, 0.0));
        assert!(should_log_voice_gain(Some((1, 0.0)), 1, 24.0));
        assert!(!should_log_voice_gain(Some((1, 24.0)), 1, 24.0));
        assert!(should_log_voice_gain(Some((1, 24.0)), 2, 24.0));
    }

    #[test]
    fn key_activity_prompt_retry_wins_over_gate_and_backoff() {
        // 2026-12-13：用户按 OK 键唤醒时，按键可能落在 8.7 秒的开门期里；
        // 真实按键优先于缺席门与退避，立即重试。
        assert_eq!(failure_follow_up(true, true), FailureFollowUp::PromptRetry);
        assert_eq!(failure_follow_up(true, false), FailureFollowUp::PromptRetry);
        assert_eq!(failure_follow_up(false, true), FailureFollowUp::AbsentScan);
        assert_eq!(failure_follow_up(false, false), FailureFollowUp::Backoff);
    }

    #[test]
    fn atvv_service_uuid_maps_to_exactly_one_role() {
        // 一次枚举后按 UUID 分派；三个 ATVV 特征必须互斥，其他特征不参与。
        assert_eq!(
            atvv_role_for_uuid(TRANSMIT_UUID),
            Some(AtvvCharacteristicRole::Transmit)
        );
        assert_eq!(
            atvv_role_for_uuid(AUDIO_UUID),
            Some(AtvvCharacteristicRole::Audio)
        );
        assert_eq!(
            atvv_role_for_uuid(CONTROL_UUID),
            Some(AtvvCharacteristicRole::Control)
        );
        assert_eq!(atvv_role_for_uuid(SERVICE_UUID), None);
        assert_eq!(atvv_role_for_uuid(BATTERY_LEVEL_UUID), None);
    }

    #[test]
    fn model_number_is_only_read_after_the_link_is_connected() {
        // 2026-11-01 用户日志：断链时 0x180A 查询每次等满 5 秒，随后取消并
        // 立刻做 ATVV 发现。型号是纯展示信息，只允许在 Connected 后读。
        assert!(should_read_model_number(
            RemoteModel::Unknown,
            Some(BluetoothConnectionStatus::Connected)
        ));
        assert!(!should_read_model_number(
            RemoteModel::Unknown,
            Some(BluetoothConnectionStatus::Disconnected)
        ));
        assert!(!should_read_model_number(RemoteModel::Unknown, None));
        assert!(!should_read_model_number(
            RemoteModel::Rc001,
            Some(BluetoothConnectionStatus::Connected)
        ));
        assert!(!should_read_model_number(
            RemoteModel::Rc003,
            Some(BluetoothConnectionStatus::Connected)
        ));
    }

    #[test]
    fn cccd_disable_is_skipped_once_the_link_is_down() {
        // 物理断开后写 CCCD 只会等到 5 秒超时；本地退订与 Close 仍是必需步骤。
        assert!(should_disable_notifications(Some(
            BluetoothConnectionStatus::Connected
        )));
        assert!(!should_disable_notifications(Some(
            BluetoothConnectionStatus::Disconnected
        )));
        assert!(!should_disable_notifications(None));
    }

    #[test]
    fn paired_device_id_uses_the_last_embedded_address_as_the_peer() {
        let device_id = "BluetoothLE#BluetoothLE00:11:22:33:44:55-66:77:88:99:AA:BB";
        assert_eq!(
            bluetooth_address_from_device_id(device_id),
            Some(0x6677_8899_AABB)
        );
        assert_eq!(
            bluetooth_address_from_device_id("prefix-aa:bb:cc:dd:ee:ff-suffix"),
            Some(0xAABB_CCDD_EEFF)
        );
        assert_eq!(bluetooth_address_from_device_id("opaque-device-id"), None);
    }

    #[test]
    fn resource_exhaustion_error_has_a_stable_diagnostic_code() {
        assert_eq!(
            ble_error_code(&PlatformError::WindowsApi(
                "内存资源不足，无法处理此命令。".to_owned()
            )),
            "windows_resource_exhausted"
        );
        assert_eq!(
            ble_error_code(&PlatformError::WindowsApi("Access denied".to_owned())),
            "windows_api_failed"
        );
    }

    /// 僵死态有两个出口：`0x80070008`（资源耗尽）和 `0x80004004`（已中止操作）。
    /// 两者必须都落到同一条分流支路上，否则只有一半的僵死事件会被识别，
    /// Off/On 会在另一半上继续空转。
    #[test]
    fn aborted_operation_is_classified_as_the_same_wedged_state() {
        let aborted_cases = [
            "已中止操作。 (0x80004004)",
            "The operation was aborted. (0x80004004)",
            "Operation Aborted",
        ];
        for message in aborted_cases {
            let code = ble_error_code(&PlatformError::WindowsApi(message.to_owned()));
            assert_eq!(code, "winrt_operation_aborted", "输入：{message}");
            assert!(
                crate::bluetooth_radio::is_stack_exhausted(code),
                "僵死码 {code} 必须命中分流"
            );
        }

        // 非僵死码不能被误伤——否则普通故障会失去兜底恢复。
        for message in ["Access denied", "句柄无效。", "设备未就绪"] {
            let code = ble_error_code(&PlatformError::WindowsApi(message.to_owned()));
            assert!(
                !crate::bluetooth_radio::is_stack_exhausted(code),
                "{message} 不应判定为僵死态"
            );
        }
    }

    #[test]
    fn gatt_status_codes_map_to_distinct_error_codes() {
        // P0-1（2026-09-22）：状态 1/2/3 此前全部压成 `gatt_status_failed`，
        // 导致用户报"状态 3"时无法从结构化日志区分故障层。这里锁定分类边界。
        //
        // 校验走完整的 `gatt_status_error` → `ble_error_code` 链路，而不是
        // 单独测分类枚举：错误码必须真的从构造点流到日志判据上。
        for (status, kind, code) in [
            (1_i32, GattStatusKind::Unreachable, "gatt_unreachable"),
            (2, GattStatusKind::ProtocolError, "gatt_protocol_error"),
            (3, GattStatusKind::AccessDenied, "gatt_access_denied"),
        ] {
            let raw = GattCommunicationStatus(status);
            assert_eq!(
                GattStatusKind::from_status(raw),
                kind,
                "状态码 {status} 分类错误"
            );
            let error = gatt_status_error(raw, "发现 ATVV 服务");
            assert_eq!(ble_error_code(&error), code, "状态码 {status} 的错误码错误");
        }
        // 未识别的状态码必须安全退化，不能被归成某个具体故障层。
        for unknown in [7_i32, 99] {
            let raw = GattCommunicationStatus(unknown);
            assert_eq!(GattStatusKind::from_status(raw), GattStatusKind::Unknown);
            let error = gatt_status_error(raw, "发现 ATVV 服务");
            assert_eq!(
                ble_error_code(&error),
                "gatt_status_failed",
                "状态码 {unknown}"
            );
            assert_eq!(gatt_status_kind(&error), None, "状态码 {unknown}");
        }
    }

    #[test]
    fn gatt_status_survives_the_error_round_trip() {
        // 状态码与分类必须能从错误值里读回来——日志的 `gatt_status=N` 字段
        // 与 `error_code` 都依赖这条往返，不能只靠人工读 raw_error。
        for (raw, kind, code) in [
            (1_i32, GattStatusKind::Unreachable, "gatt_unreachable"),
            (2, GattStatusKind::ProtocolError, "gatt_protocol_error"),
            (3, GattStatusKind::AccessDenied, "gatt_access_denied"),
        ] {
            let error = gatt_status_error(GattCommunicationStatus(raw), "发现 ATVV 服务");
            assert_eq!(gatt_status_kind(&error), Some(kind), "状态 {raw}");
            assert_eq!(gatt_status_code(&error), Some(raw), "状态 {raw}");
            assert_eq!(ble_error_code(&error), code, "状态 {raw}");
        }
    }

    #[test]
    fn raw_error_text_keeps_the_historic_shape() {
        // raw_error 的历史格式必须保持 `{操作}返回状态 {N}`：跨版本对比日志
        // 靠它，内部分类信息不能泄漏进去（分类由 error_code/gatt_status 承载）。
        let error = gatt_status_error(GattCommunicationStatus(1), "发现 ATVV 服务");
        let text = raw_error_text(&error);
        assert_eq!(text, "发现 ATVV 服务返回状态 1");
        assert!(
            !text.contains("gatt_"),
            "raw_error 不应含内部错误码：{text}"
        );
    }

    #[test]
    fn connect_failure_records_the_windows_link_state() {
        // issue #104（2026-11-19）：`gatt_status=1` 只能说明对端不可达，无法区分
        // "Windows 自己认为链路还在" 与 "链路根本不在"。失败瞬间的
        // `ConnectionStatus` 必须落盘，且不得包含设备身份或错误原文。
        let error = gatt_status_error(GattCommunicationStatus(1), "发现 ATVV 服务");
        let note = connect_link_state_note(
            "service_discovery",
            67,
            5,
            Some(BluetoothConnectionStatus::Disconnected),
            &error,
        );
        assert!(note.contains("phase=failure"), "{note}");
        assert!(note.contains("stage=service_discovery"), "{note}");
        assert!(note.contains("connection_generation=67"), "{note}");
        assert!(note.contains("attempt=5"), "{note}");
        assert!(note.contains("link_status=disconnected"), "{note}");
        assert!(note.contains("error_code=gatt_unreachable"), "{note}");
        assert!(!note.contains("发现 ATVV 服务"), "不得落 raw_error：{note}");

        assert_eq!(
            link_status_token(Some(BluetoothConnectionStatus::Connected)),
            "connected"
        );
        assert_eq!(
            link_status_token(Some(BluetoothConnectionStatus::Disconnected)),
            "disconnected"
        );
        assert_eq!(link_status_token(None), "unknown");
    }

    #[test]
    fn advertisement_probe_runs_from_the_first_failure_onward() {
        // 2026-12-11 现场：提示「按一下遥控器任意键」在第 5 次尝试（约 102 秒）
        // 才出现，而链路在提示出现 6 秒后就建立——用户在前 100 秒没有任何
        // 可执行信息。改为第 1 次失败（约 10 秒）就探测一次。
        // 普通重连的 attempt 0 仍不探测：不给正常首连凭空加 2.5 秒扫描。
        assert!(!should_probe_advertisement(false, 1, false));
        assert!(!should_probe_advertisement(true, 0, false));
        assert!(
            should_probe_advertisement(true, 1, false),
            "第 1 次失败就要出结论"
        );
        for attempt in [2, 3, 4, 5, 6, 9] {
            assert!(
                !should_probe_advertisement(true, attempt, false),
                "attempt {attempt} 不该重复探测"
            );
        }
        for attempt in [10, 20, 30, 40] {
            assert!(
                should_probe_advertisement(true, attempt, false),
                "attempt {attempt} 应该探测"
            );
        }
        for attempt in [7, 8, 11, 15, 25] {
            assert!(
                !should_probe_advertisement(true, attempt, false),
                "attempt {attempt} 不该探测"
            );
        }
    }

    #[test]
    fn absent_scan_cadence_keeps_the_repair_card_timing() {
        // 短扫描不能让「删除配对」排查卡提前触发：6 次短扫描 ≈ 6.3 秒，
        // 与旧的 2.5 秒扫描 + 3 秒退避同一时间尺度（2026-12-11 22:51 现场）。
        let per_round = advertisement_probe::PROBE_WINDOW_ABSENT + GATE_RETRY_DELAY;
        let cadence = per_round * GATE_SCANS_PER_ATTEMPT;
        assert!(
            cadence >= Duration::from_secs(3) && cadence <= Duration::from_secs(9),
            "折算节奏 {cadence:?} 偏离旧节奏太多"
        );
        assert!(
            GATE_RETRY_DELAY >= Duration::from_millis(50),
            "仍须留出间隔，不能退化成忙循环"
        );
        assert!(
            advertisement_probe::PROBE_WINDOW_ABSENT < advertisement_probe::PROBE_WINDOW,
            "缺席态窗口必须短于常规探测窗口"
        );
    }

    #[test]
    fn absent_state_scans_every_round_before_opening_the_door() {
        // 2026-12-11 20:15 现场：缺席态仍盲开 13.4 秒的连接门，两轮才建链。
        // 缺席时每一轮都必须先拿到本轮的扫描结论，再决定开不开门。
        for attempt in [0, 1, 2, 3, 7, 8, 11, 25] {
            assert!(
                probe_due_now(true, attempt, false, true),
                "attempt {attempt} 缺席态必须扫描"
            );
            assert!(
                probe_due_now(true, attempt, true, true),
                "attempt {attempt} 恢复链缺席态同样必须扫描"
            );
        }
        // 非缺席时回到原节律：非恢复链 attempt 0 不扫，attempt 1 扫。
        assert!(!probe_due_now(true, 0, false, false));
        assert!(probe_due_now(true, 1, false, false));
        assert!(!probe_due_now(true, 3, false, false));
        // 主动连接永不扫描（与 `should_probe_advertisement` 同口径）。
        assert!(!probe_due_now(false, 0, false, true));
    }

    #[test]
    fn absent_gate_skips_blind_doors_but_any_key_activity_opens_it() {
        // 2026-12-14 现场：恢复链每轮 0.9 s 扫描 + 8.7 s 盲开门 + 3 s 退避 ≈ 12 s，
        // 8.7 s 占用期间用户按语音键唤醒的短广播被吞，88 秒按 20 多次一次没接住。
        // 两条链同一判据：缺席且无按键 → 跳过（约 1 秒一轮，不白等盲开门）；
        // 任意按键活动（语音键 / OK / 方向键）→ 当轮立刻开门。
        for attempt in [0u32, 1, 5] {
            assert!(
                should_skip_absent_connect(true, Some(true), false, false, false, attempt),
                "缺席且无按键必须跳过盲开门 attempt={attempt}"
            );
            assert!(
                !should_skip_absent_connect(true, Some(true), true, false, false, attempt),
                "任意按键活动必须开门 attempt={attempt}"
            );
        }
        // 2026-12-20 现场：遥控器醒着、已由 Windows 连上 HID（不再广播，扫描
        // target_absent）时，HID 在位就是「它在场」的真实状态 → 不许跳过开门，
        // 不靠「再按一次键」或 40 秒到点兜底。
        for attempt in [0u32, 1, 5] {
            assert!(
                !should_skip_absent_connect(true, Some(true), false, true, false, attempt),
                "HID 在位必须开门 attempt={attempt}"
            );
            assert!(
                !should_skip_absent_connect(true, Some(true), false, true, true, attempt),
                "恢复链 HID 在位同样必须开门 attempt={attempt}"
            );
        }
        // 2026-12-14 晚现场：恢复后的第 1 轮不能跳过——静默重连（零广告）要靠这轮
        // 开门接住（旧包同场景 3.4 秒自动连上）；恢复链 attempt ≥ 1 才走缺席门。
        assert!(
            !should_skip_absent_connect(true, Some(true), false, false, true, 0),
            "恢复后的 attempt 0 必须开门接住静默重连"
        );
        for attempt in [1u32, 5] {
            assert!(
                should_skip_absent_connect(true, Some(true), false, false, true, attempt),
                "恢复链 attempt≥1 缺席且无按键要跳过 attempt={attempt}"
            );
        }
        // 连续跳过到兜底次数 → 强制开门（静默重连不至于 40 秒没有请求）。
        assert!(!should_skip_absent_connect(
            true,
            Some(true),
            false,
            false,
            false,
            GATE_MAX_SKIPS_BEFORE_DOOR
        ));
        // 未确认缺席 / 没做探测 / 不是重连 → 都开门。
        assert!(!should_skip_absent_connect(
            true,
            Some(false),
            false,
            false,
            false,
            0
        ));
        assert!(!should_skip_absent_connect(
            true, None, false, false, false, 0
        ));
        assert!(!should_skip_absent_connect(
            false,
            Some(true),
            false,
            false,
            false,
            0
        ));
    }

    #[test]
    fn disconnected_link_probes_before_blind_gatt_discovery() {
        // issue #618：登录自启首轮（attempt 0，此前没探测）链路 disconnected、
        // 无任何在场证据 → 必须先探测再决定开不开门（不盲发 GATT 发现）。
        assert!(disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            None,
            false,
            false,
            false,
            0
        ));
        // 链路已 connected → 直接走发现（不引入 2.5 秒扫描延迟）。
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Connected),
            None,
            false,
            false,
            false,
            0
        ));
        // 本轮此前已有探测结论（见到或缺席）→ 交给上层缺席门，不重复扫。
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            Some(true),
            false,
            false,
            false,
            0
        ));
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            Some(false),
            false,
            false,
            false,
            0
        ));
        // 已有在场证据（刚按键 / HID 在位）→ 直接开门。
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            None,
            true,
            false,
            false,
            0
        ));
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            None,
            false,
            true,
            false,
            0
        ));
        // 睡眠恢复首轮 / 到兜底上限 / 主动连接 / 链路状态未知 → 不额外探测。
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            None,
            false,
            false,
            true,
            0
        ));
        assert!(!disconnected_link_requires_probe(
            true,
            Some(BluetoothConnectionStatus::Disconnected),
            None,
            false,
            false,
            false,
            GATE_MAX_SKIPS_BEFORE_DOOR
        ));
        assert!(!disconnected_link_requires_probe(
            false,
            Some(BluetoothConnectionStatus::Disconnected),
            None,
            false,
            false,
            false,
            0
        ));
        assert!(!disconnected_link_requires_probe(
            true, None, None, false, false, false, 0
        ));
    }

    #[test]
    fn bounded_winrt_call_returns_result_and_gives_up_on_blocked_call() {
        let wait_for_pending_to_drain = || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && STUCK_WINRT_CALLS.load(Ordering::Acquire) > 0 {
                thread::sleep(Duration::from_millis(10));
            }
            STUCK_WINRT_CALLS.load(Ordering::Acquire)
        };

        // 快速调用原样返回结果。
        let fast: Result<u32, PlatformError> =
            run_winrt_call_bounded("test_fast", Duration::from_millis(500), || 7);
        assert_eq!(fast.ok(), Some(7));

        // 同步阻塞超过上限：按 OperationTimedOut 返回，不跟调用方一起卡死
        // （issue #618：断链 GATT 调用的启动/取消失去响应时 worker 必须能脱身）。
        let started = Instant::now();
        let blocked: Result<u32, PlatformError> =
            run_winrt_call_bounded("test_blocked", Duration::from_millis(30), || {
                thread::sleep(Duration::from_millis(400));
                7
            });
        assert!(matches!(blocked, Err(PlatformError::OperationTimedOut)));
        assert!(
            started.elapsed() < Duration::from_millis(300),
            "外层等待必须按上限返回，不能等阻塞调用自己结束"
        );
        // 被放弃的真实调用返回后，挂起计数回落。
        assert_eq!(wait_for_pending_to_drain(), 0);

        // 调用线程异常退出（如 panic）→ 返回错误而不是 panic 传染 worker。
        let panicked: Result<u32, PlatformError> =
            run_winrt_call_bounded("test_panic", Duration::from_millis(500), || {
                panic!("simulated blocked winrt call failure")
            });
        assert!(matches!(panicked, Err(PlatformError::WindowsApi(_))));
        assert_eq!(wait_for_pending_to_drain(), 0);

        // 被放弃调用数封顶：挂起达到上限后，新的有界调用快速失败，不再累积
        // 线程与设备对象引用（2026-09-16 资源耗尽教训）；挂起调用返回后恢复。
        for _ in 0..MAX_STUCK_WINRT_CALLS {
            let blocked: Result<u32, PlatformError> =
                run_winrt_call_bounded("test_cap_blocked", Duration::from_millis(20), || {
                    thread::sleep(Duration::from_millis(1200));
                    7
                });
            assert!(matches!(blocked, Err(PlatformError::OperationTimedOut)));
        }
        assert_eq!(
            STUCK_WINRT_CALLS.load(Ordering::Acquire),
            MAX_STUCK_WINRT_CALLS
        );
        let fail_fast_started = Instant::now();
        let at_cap: Result<u32, PlatformError> =
            run_winrt_call_bounded("test_cap_fail_fast", Duration::from_millis(500), || 7);
        assert!(matches!(at_cap, Err(PlatformError::OperationTimedOut)));
        assert!(
            fail_fast_started.elapsed() < Duration::from_millis(300),
            "达到挂起上限后必须立即失败，不再创建新线程"
        );
        assert_eq!(wait_for_pending_to_drain(), 0);
        let recovered: Result<u32, PlatformError> =
            run_winrt_call_bounded("test_recovered", Duration::from_millis(500), || 7);
        assert_eq!(recovered.ok(), Some(7));
    }

    #[test]
    fn resume_probes_before_the_first_blind_connect() {
        // 2026-12-11 20:15 现场：唤醒后第 1 轮不探测，13.4 秒盲连 + 2 秒等待 +
        // 第 2 轮扫描，提示拖到 18 秒才出现。睡眠恢复的第 1 轮必须先扫描。
        assert!(
            should_probe_advertisement(true, 0, true),
            "睡醒第 1 轮要先出「在不在广播」的结论"
        );
        assert!(
            !should_probe_advertisement(false, 0, true),
            "主动连接不是恢复链，不该扫"
        );
        // 恢复链的后续轮次仍按原节律，不在每轮都扫。
        assert!(
            !should_probe_advertisement(true, 3, true),
            "恢复链第 4 轮不该重复扫描"
        );
        assert!(should_probe_advertisement(true, 10, true));
    }

    #[test]
    fn connection_phase_labels_are_stable_tokens() {
        assert_eq!(
            connection_phase_label(ConnectionPhase::AwaitingCapabilities),
            "awaiting_capabilities"
        );
        assert_eq!(connection_phase_label(ConnectionPhase::Ready), "ready");
        assert_eq!(
            connection_phase_label(ConnectionPhase::Streaming),
            "streaming"
        );
        for phase in [
            ConnectionPhase::Idle,
            ConnectionPhase::Connecting,
            ConnectionPhase::Discovering,
            ConnectionPhase::AwaitingCapabilities,
            ConnectionPhase::Ready,
            ConnectionPhase::Streaming,
            ConnectionPhase::Draining,
            ConnectionPhase::Reconnecting,
            ConnectionPhase::Suspended,
            ConnectionPhase::Disconnected,
            ConnectionPhase::Failed,
        ] {
            let label = connection_phase_label(phase);
            assert!(!label.is_empty());
            assert_eq!(label, label.to_ascii_lowercase(), "token 必须小写：{label}");
            assert!(!label.contains(' '), "token 不得含空格：{label}");
        }
    }

    #[test]
    fn adapter_capability_note_is_stable_and_identity_free() {
        let note = adapter_capability_note(
            AdapterProbeTrigger::Startup,
            Some(true),
            Some(true),
            Some(false),
            Some(true),
            Some(RadioState::On),
            "usb",
            "d0",
        );
        assert_eq!(
            note,
            "ble_adapter phase=observed trigger=startup attempt=none low_energy=yes \
             central_role=yes peripheral_role=no classic=yes radio_state=on bus_type=usb \
             power_state=d0"
        );
        assert!(!note.contains("地址"), "{note}");
        assert!(!note.contains("BluetoothAdapter"), "{note}");

        let failure = adapter_capability_note(
            AdapterProbeTrigger::FailureStreak { attempt: 5 },
            None,
            None,
            None,
            None,
            Some(RadioState(99)),
            "unknown",
            "unknown",
        );
        assert!(failure.contains("trigger=failure_streak"), "{failure}");
        assert!(failure.contains("attempt=5"), "{failure}");
        assert!(failure.contains("low_energy=unknown"), "{failure}");
        assert!(failure.contains("central_role=unknown"), "{failure}");
        assert!(failure.contains("radio_state=unknown"), "{failure}");
        assert!(failure.contains("bus_type=unknown"), "{failure}");
        assert!(failure.contains("power_state=unknown"), "{failure}");
    }

    #[test]
    fn adapter_bus_and_power_tokens_are_stable_and_identity_free() {
        assert_eq!(bus_type_token("USB"), "usb");
        assert_eq!(bus_type_token(" usb "), "usb");
        assert_eq!(bus_type_token("PCI"), "internal");
        assert_eq!(bus_type_token("ACPI"), "internal");
        assert_eq!(bus_type_token("BTH"), "bth_stack");
        assert_eq!(bus_type_token("SDIO"), "sdio");
        assert_eq!(bus_type_token("SCSI"), "unknown");
        assert_eq!(bus_type_token(""), "unknown");

        assert_eq!(power_state_token(Some(1)), "d0");
        assert_eq!(power_state_token(Some(2)), "d1");
        assert_eq!(power_state_token(Some(3)), "d2");
        assert_eq!(power_state_token(Some(4)), "d3");
        assert_eq!(power_state_token(Some(0)), "unknown");
        assert_eq!(power_state_token(None), "unknown");
    }

    #[test]
    fn adapter_instance_id_is_derived_from_interface_path() {
        assert_eq!(
            adapter_instance_id(r"\\?\USB#FAKE#INSTANCE#{00000000-0000-0000-0000-000000000000}")
                .as_deref(),
            Some(r"USB\FAKE\INSTANCE")
        );
        assert_eq!(
            adapter_instance_id(r"\\?\BTH\MS_BTHBRB\FAKE").as_deref(),
            Some(r"BTH\MS_BTHBRB\FAKE")
        );
        assert_eq!(
            adapter_instance_id(r"USB\FAKE\INSTANCE").as_deref(),
            Some(r"USB\FAKE\INSTANCE")
        );
        assert_eq!(adapter_instance_id("FAKE"), None);
        assert_eq!(adapter_instance_id(""), None);
    }

    #[test]
    #[ignore = "真机：读取默认蓝牙适配器的 PnP bus/power 事实"]
    fn real_adapter_pnp_facts_are_readable() {
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        if initialized {
            let operation = BluetoothAdapter::GetDefaultAsync().expect("adapter operation");
            let adapter = wait_async(operation, ADAPTER_QUERY_TIMEOUT, "test_adapter")
                .expect("default adapter");
            let (bus_type, power_state) = adapter_pnp_facts(&adapter);
            println!("bus_type={bus_type} power_state={power_state}");
            unsafe { RoUninitialize() };
            assert_ne!(bus_type, "unknown", "默认适配器应至少给出 bus type");
            assert!(
                matches!(power_state.as_str(), "d0" | "d1" | "d2" | "d3" | "unknown"),
                "{power_state}"
            );
        }
    }

    #[test]
    fn device_access_note_distinguishes_access_and_pairing() {
        let allowed = device_access_note(
            12,
            3,
            Some(DeviceAccessStatus::Allowed),
            Some(true),
            Some(true),
            Some(false),
            Some(true),
        );
        assert_eq!(
            allowed,
            "ble_device phase=access connection_generation=12 attempt=3 access_status=allowed is_paired=yes is_present=yes is_connected=no is_enabled=yes"
        );
        let denied = device_access_note(
            13,
            4,
            Some(DeviceAccessStatus::DeniedByUser),
            Some(false),
            None,
            Some(false),
            None,
        );
        assert!(denied.contains("access_status=denied_by_user"), "{denied}");
        assert!(denied.contains("is_paired=no"), "{denied}");
        assert!(denied.contains("is_present=unknown"), "{denied}");
        assert!(denied.contains("is_connected=no"), "{denied}");
        assert!(denied.contains("is_enabled=unknown"), "{denied}");
    }

    #[test]
    fn early_link_observer_records_transitions_without_identity() {
        let note = link_observed_note(21, 2, Some(BluetoothConnectionStatus::Connected), 1_234);
        assert_eq!(
            note,
            "ble_link phase=observed status=connected connection_generation=21 attempt=2 elapsed_ms=1234"
        );
        assert!(!note.contains("Bluetooth"), "{note}");
        assert!(!note.contains("address"), "{note}");
        assert!(!note.contains("device_id"), "{note}");
    }

    #[test]
    fn status_code_never_parses_the_operation_label() {
        // 回归防护（2026-09-22）：曾用「末尾数字」反解状态码，而 {操作} 可以
        // 以数字结尾（如 "写入 ATVV 控制命令C4"）。那种实现会把操作名的数字
        // 误当成状态码。这里用带数字尾缀的操作名锁死这一点。
        let error = gatt_status_error(GattCommunicationStatus(1), "写入 ATVV 控制命令C4");
        assert_eq!(gatt_status_code(&error), Some(1));
        assert_eq!(gatt_status_kind(&error), Some(GattStatusKind::Unreachable));
        assert_eq!(ble_error_code(&error), "gatt_unreachable");
    }

    #[test]
    fn non_status_gatt_errors_fall_back_to_the_generic_code() {
        // `PlatformError::Gatt` 也可能承载非状态类信息（如特征属性缺失）。
        // 这类没有状态码，必须安全退化，不能被误分类成某个具体状态。
        let error = PlatformError::Gatt("特征不支持 Notify 或 Indicate".to_owned());
        assert_eq!(gatt_status_kind(&error), None);
        assert_eq!(gatt_status_code(&error), None);
        assert_eq!(ble_error_code(&error), "gatt_status_failed");
        assert_eq!(raw_error_text(&error), "特征不支持 Notify 或 Indicate");
    }

    #[test]
    fn user_text_never_leaks_internal_markers_or_blames_the_user() {
        // P0-2（2026-09-22）：用户文案不得暴露内部标记，也不得把
        // "重连/重开蓝牙/重启电脑"这类动作推给用户（AGENTS.md 用户侧零介入）。
        for raw in [1_i32, 2, 3] {
            let error = gatt_status_error(GattCommunicationStatus(raw), "发现 ATVV 服务");
            for reconnecting in [true, false] {
                let text = user_facing_connection_error(&error, reconnecting);
                assert!(!text.contains("gatt_"), "用户文案泄漏内部错误码：{text}");
                assert!(
                    !text.contains("返回状态"),
                    "用户文案不应出现裸状态描述：{text}"
                );
                for banned in ["重启电脑", "重开蓝牙", "重新配对蓝牙"] {
                    assert!(
                        !text.contains(banned),
                        "用户文案不得推给用户「{banned}」：{text}"
                    );
                }
            }
        }
    }

    #[test]
    fn access_denied_text_points_at_the_real_cause() {
        // 状态 3 是权限层故障，与链路无关——文案应给出可操作指引，
        // 而且不能声称这是"没找到遥控器"（那是状态 1 的语义）。
        let error = gatt_status_error(GattCommunicationStatus(3), "发现 ATVV 服务");
        let text = user_facing_connection_error(&error, true);
        assert!(text.contains("访问"), "应点明访问被拒：{text}");
        assert!(text.contains("蓝牙设置"), "应给出可操作的检查位置：{text}");
        assert!(
            !text.contains("没找到") && !text.contains("休眠"),
            "状态 3 不应套用「遥控器不在线」的文案：{text}"
        );
    }

    #[test]
    fn unreachable_text_reassures_without_asking_for_action() {
        // 状态 1 是可自愈场景（实测集中在唤醒后，链路一通同路径 173ms 通过）。
        // 文案必须让用户知道"不用管"，而不是要求他动手。
        let error = gatt_status_error(GattCommunicationStatus(1), "发现 ATVV 服务");
        let text = user_facing_connection_error(&error, true);
        assert!(text.contains("自动"), "应说明会自动恢复：{text}");
        for banned in ["请检查", "请确认", "请重启", "请重新"] {
            assert!(!text.contains(banned), "不应要求用户动作：{text}");
        }
    }

    #[test]
    fn status_kind_is_only_claimed_for_status_errors() {
        // 只有状态类变体带分类。其他 `Gatt` 错误（如特征属性缺失）必须为 None，
        // 否则会把"特征不支持 Notify"误报成某个 GATT 状态码。
        assert_eq!(
            gatt_status_kind(&PlatformError::Gatt(
                "特征不支持 Notify 或 Indicate".to_owned()
            )),
            None
        );
        assert_eq!(
            gatt_status_code(&PlatformError::Gatt(
                "特征不支持 Notify 或 Indicate".to_owned()
            )),
            None
        );
    }

    #[test]
    fn public_boundary_coalesces_status_variants_back_to_gatt() {
        // 跨 crate 边界（Tauri → 前端）只认 `Gatt(String)`。
        // 细分变体必须收敛，否则前端契约会漂移。
        for error in [
            gatt_status_error(GattCommunicationStatus(1), "发现 ATVV 服务"),
            gatt_status_error(GattCommunicationStatus(2), "发现 ATVV 服务"),
            gatt_status_error(GattCommunicationStatus(3), "发现 ATVV 服务"),
        ] {
            let public = error.clone().into_public();
            assert!(
                matches!(public, PlatformError::Gatt(_)),
                "未收敛回 Gatt(String)：{public:?}"
            );
            // 收敛只能改形状，不能改文本——日志与既有文案依赖原文。
            assert_eq!(public.to_string(), error.to_string());
        }
        // 非 GATT 错误必须原样透传，不能被吞掉。
        let other = PlatformError::OperationTimedOut;
        assert_eq!(other.clone().into_public(), other);
    }

    #[test]
    fn diagnostic_timestamp_is_utc_iso_8601_with_milliseconds() {
        assert_eq!(
            format_utc_timestamp(std::time::Duration::from_millis(0)),
            "1970-01-01T00:00:00.000Z"
        );
        assert_eq!(
            format_utc_timestamp(std::time::Duration::from_millis(1_773_446_400_123)),
            "2026-03-14T00:00:00.123Z"
        );
    }

    fn unbounded_test_budget() -> RecoveryBudget {
        RecoveryBudget::new(
            Duration::from_secs(24 * 60 * 60),
            1000,
            Duration::from_secs(5),
        )
    }

    #[test]
    fn reconnect_schedule_reports_attempt_and_exponential_delay() {
        let state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = None;

        schedule_reconnect(
            &state,
            &mut backoff,
            &mut recovery,
            &mut deadline,
            "模拟断连",
        );
        let first = lock(&state).clone();
        assert_eq!(first.phase, ConnectionPhase::Reconnecting);
        assert_eq!(first.reconnect_attempt, 1);
        assert!(first.last_error.unwrap().contains("2 秒后"));
        assert!(deadline.is_some());

        schedule_reconnect(
            &state,
            &mut backoff,
            &mut recovery,
            &mut deadline,
            "再次失败",
        );
        let second = lock(&state).clone();
        assert_eq!(second.reconnect_attempt, 2);
        assert!(second.last_error.unwrap().contains("4 秒后"));
    }

    #[test]
    fn reconnect_schedule_pauses_after_automatic_budget_is_exhausted() {
        let base = Instant::now();
        let state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = RecoveryBudget::new(
            AUTO_RECOVERY_WINDOW,
            AUTO_RECOVERY_MAX_ATTEMPTS,
            AUTO_RECOVERY_ASSIST_COOLDOWN,
        );
        recovery.start_episode(base);
        for _ in 0..AUTO_RECOVERY_MAX_ATTEMPTS {
            recovery.record_attempt(base);
        }
        let mut deadline = None;
        schedule_reconnect(&state, &mut backoff, &mut recovery, &mut deadline, "失败");
        assert!(deadline.is_none(), "预算耗尽后不得继续排定自动重连");
        let snapshot = lock(&state).clone();
        assert_eq!(snapshot.phase, ConnectionPhase::Disconnected);
        assert!(snapshot.last_error.unwrap().contains("自动连接已暂停"));
        assert!(recovery.is_paused());

        // 真实按键触发有冷却的辅助恢复，恢复后可以再次尝试。
        let preferred = Some("device-id".to_owned());
        let no_session: Option<BleSession> = None;
        assert!(assist_paused_reconnect(
            &no_session,
            &preferred,
            false,
            &mut recovery,
            &mut backoff,
            &mut deadline,
            &state,
            None,
            "hidi",
        ));
        assert!(deadline.is_some());
        assert!(!recovery.is_paused());
        assert_eq!(lock(&state).phase, ConnectionPhase::Reconnecting);

        // 失败后随即由自身触发的 arrival 不得复活已暂停设备。
        recovery.pause();
        deadline = None;
        let recent_attempt = Some(Instant::now());
        assert!(assist_paused_reconnect(
            &no_session,
            &preferred,
            false,
            &mut recovery,
            &mut backoff,
            &mut deadline,
            &state,
            recent_attempt,
            "device_arrived",
        ));
        assert!(recovery.is_paused());
        assert!(deadline.is_none());

        // 真实按键（hidi）在刚失败后仍应被接受，不被自身 HID arrival 安静窗误伤。
        let mut recovery = RecoveryBudget::new(
            AUTO_RECOVERY_WINDOW,
            AUTO_RECOVERY_MAX_ATTEMPTS,
            AUTO_RECOVERY_ASSIST_COOLDOWN,
        );
        recovery.start_episode(Instant::now());
        recovery.pause();
        let mut deadline = None;
        assert!(assist_paused_reconnect(
            &no_session,
            &preferred,
            false,
            &mut recovery,
            &mut backoff,
            &mut deadline,
            &state,
            Some(Instant::now()),
            "hidi",
        ));
        assert!(!recovery.is_paused());
        assert!(deadline.is_some());
    }

    #[test]
    fn active_fallback_prefers_xiaomi_over_chromecast_and_skips_offline() {
        let chosen = choose_online_fallback_from(vec![
            (
                RemoteModel::Chromecast,
                ConnectionPhase::Ready,
                "cast".to_owned(),
                Some(2),
            ),
            (
                RemoteModel::Rc003,
                ConnectionPhase::Disconnected,
                "offline".to_owned(),
                Some(3),
            ),
            (
                RemoteModel::Rc001,
                ConnectionPhase::AwaitingCapabilities,
                "xiaomi".to_owned(),
                Some(1),
            ),
        ])
        .expect("应选在线小米");
        assert_eq!(chosen, ("xiaomi".to_owned(), Some(1)));
        assert!(choose_online_fallback_from(vec![(
            RemoteModel::Rc003,
            ConnectionPhase::Reconnecting,
            "offline".to_owned(),
            Some(3),
        )])
        .is_none());

        assert!(phase_is_online_for_active(ConnectionPhase::Connecting));
        assert!(!phase_is_online_for_active(ConnectionPhase::Reconnecting));
        assert!(!phase_is_online_for_active(ConnectionPhase::Disconnected));
    }

    #[test]
    fn wake_address_routes_offline_remote_and_unknown_does_not_fall_back_to_active() {
        let first = "BluetoothLE#BluetoothLE00:11:22:33:44:55-C0:5D:39:C2:D9:DB";
        let second = "BluetoothLE#BluetoothLE00:11:22:33:44:55-E8:55:40:B1:B7:6B";
        let devices = BTreeMap::from([
            ("tok-a".to_owned(), first.to_owned()),
            ("tok-b".to_owned(), second.to_owned()),
        ]);
        assert_eq!(
            key_for_address_in(&devices, Some("tok-a"), None).as_deref(),
            Some("tok-a")
        );
        assert_eq!(
            key_for_address_in(
                &devices,
                Some("tok-a"),
                bluetooth_address_from_device_id(second)
            )
            .as_deref(),
            Some("tok-b"),
            "离线历史设备按其地址路由，而不是退回当前活动设备"
        );
        assert_eq!(
            key_for_address_in(&devices, Some("tok-a"), Some(0x0011_2233_4455)),
            None,
            "未知地址不得误唤醒活动设备"
        );
    }

    #[test]
    fn remote_absence_hint_carries_until_new_probe_or_success() {
        let mut absent = ConnectionSnapshot::default();
        absent.remote_absent = true;
        // 没探测：沿用上次结论，提示不闪断。
        assert!(next_remote_absent(None, Some(&absent)));
        // 新探测看到目标、或无线电全静默：清掉（后者指向适配器，不是遥控器休眠）。
        assert!(!next_remote_absent(Some(false), Some(&absent)));
        // 新探测再次确认缺席。
        assert!(next_remote_absent(Some(true), Some(&absent)));
        // 首次连接没有历史快照。
        assert!(!next_remote_absent(None, None));
    }

    #[test]
    fn reconnect_schedule_preserves_remote_absence_flag() {
        let mut snapshot = ConnectionSnapshot::default();
        snapshot.remote_absent = true;
        let state = Arc::new(Mutex::new(snapshot));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = None;
        schedule_reconnect(
            &state,
            &mut backoff,
            &mut recovery,
            &mut deadline,
            "模拟断连",
        );
        assert!(lock(&state).remote_absent);
    }

    #[test]
    fn gatt_access_denied_flag_survives_retry_gap_only_while_reconnecting() {
        let mut denied = ConnectionSnapshot::default();
        denied.gatt_access_denied = true;
        // 重连尝试开始：沿用上一轮结论，排查卡不在每次重试期间闪断。
        assert!(next_gatt_access_denied(Some(&denied), true));
        // 非重连（用户手动发起连接）不沿用；首次连接没有历史快照。
        assert!(!next_gatt_access_denied(Some(&denied), false));
        assert!(!next_gatt_access_denied(None, true));
    }

    #[test]
    fn failure_kind_records_gatt_access_denied_and_clears_on_other_errors() {
        let state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let denied = PlatformError::GattAccessDenied("发现 ATVV 特征返回状态 3".to_owned());
        record_connection_failure_kind(&state, &denied, 7);
        let snapshot = lock(&state).clone();
        assert!(snapshot.gatt_access_denied);
        // 前端按 `gattAccessDenied` 读取；字段改名必须在这里被拦住。
        assert_eq!(
            serde_json::to_value(&snapshot).unwrap()["gattAccessDenied"],
            true
        );

        let unreachable = gatt_status_error(GattCommunicationStatus(1), "发现 ATVV 特征");
        record_connection_failure_kind(&state, &unreachable, 7);
        assert!(!lock(&state).gatt_access_denied);
    }

    #[test]
    fn absent_target_caps_the_reconnect_wait_to_seconds() {
        // 已确认目标不在空口时，连接请求必须近乎常开：用户按一次键就能撞上，
        // 而不是等完 30 秒空档才轮到自己（2026-12-11 现场，第 6 轮才撞上）。
        let absent = Arc::new(Mutex::new(ConnectionSnapshot {
            phase: ConnectionPhase::Reconnecting,
            remote_absent: true,
            ..ConnectionSnapshot::default()
        }));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = None;
        for _ in 0..6 {
            schedule_reconnect(
                &absent,
                &mut backoff,
                &mut recovery,
                &mut deadline,
                "模拟断连",
            );
        }
        let remaining = deadline
            .expect("必须排定下一次重连")
            .saturating_duration_since(Instant::now());
        assert!(
            remaining <= RECONNECT_ABSENT_MAX_DELAY,
            "缺席态第 6 次仍要 ≤ {:?}，实际 {remaining:?}",
            RECONNECT_ABSENT_MAX_DELAY
        );
        assert!(
            remaining > Duration::from_millis(500),
            "仍须留出等待，不能退化成忙循环（实际 {remaining:?}）"
        );
        assert_eq!(lock(&absent).reconnect_attempt, 6, "次数照常累加");

        // 目标在场（未探测到缺席）时保持原退避：不得无条件把 30 秒压成 3 秒。
        let present = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = None;
        for _ in 0..6 {
            schedule_reconnect(
                &present,
                &mut backoff,
                &mut recovery,
                &mut deadline,
                "模拟断连",
            );
        }
        let remaining = deadline
            .expect("必须排定下一次重连")
            .saturating_duration_since(Instant::now());
        assert!(
            remaining >= Duration::from_secs(29),
            "在场时保持原退避上限，实际 {remaining:?}"
        );
    }

    #[test]
    fn resume_caps_the_first_reconnect_wait_without_waiting_for_a_probe() {
        // 2026-12-11 20:15 现场：睡醒后的第一次调度仍是 `cap_ms=30000`（探测还没跑），
        // 要等第 2 次才压到 3 秒。恢复链本身就说明遥控器大概率也睡了，直接压上限。
        let resumed = Arc::new(Mutex::new(ConnectionSnapshot {
            phase: ConnectionPhase::Reconnecting,
            resumed_from_sleep: true,
            ..ConnectionSnapshot::default()
        }));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = None;
        for _ in 0..6 {
            schedule_reconnect(
                &resumed,
                &mut backoff,
                &mut recovery,
                &mut deadline,
                "模拟睡醒断连",
            );
        }
        let remaining = deadline
            .expect("必须排定下一次重连")
            .saturating_duration_since(Instant::now());
        assert!(
            remaining <= RECONNECT_ABSENT_MAX_DELAY,
            "恢复链第 6 次仍要 ≤ {:?}，实际 {remaining:?}",
            RECONNECT_ABSENT_MAX_DELAY
        );
        assert!(
            remaining > Duration::from_millis(500),
            "仍须留出等待，不能退化成忙循环（实际 {remaining:?}）"
        );

        // 非恢复链、且目标在场时必须保持原退避（与上一条用例的「在场」分支同义）。
        let ordinary = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = None;
        for _ in 0..6 {
            schedule_reconnect(
                &ordinary,
                &mut backoff,
                &mut recovery,
                &mut deadline,
                "模拟断连",
            );
        }
        let remaining = deadline
            .expect("必须排定下一次重连")
            .saturating_duration_since(Instant::now());
        assert!(
            remaining >= Duration::from_secs(29),
            "普通重连保持原上限，实际 {remaining:?}"
        );
    }

    #[test]
    fn voice_f5_guard_only_covers_link_establishment() {
        for phase in [
            ConnectionPhase::Connecting,
            ConnectionPhase::Discovering,
            ConnectionPhase::AwaitingCapabilities,
            ConnectionPhase::Reconnecting,
        ] {
            assert!(
                voice_link_guard_active(phase),
                "expected guard for {phase:?}"
            );
        }
        for phase in [
            ConnectionPhase::Idle,
            ConnectionPhase::Ready,
            ConnectionPhase::Streaming,
            ConnectionPhase::Draining,
            ConnectionPhase::Disconnected,
            ConnectionPhase::Suspended,
            ConnectionPhase::Failed,
        ] {
            assert!(
                !voice_link_guard_active(phase),
                "unexpected guard for {phase:?}"
            );
        }
    }

    #[test]
    fn nearest_deadline_selects_the_first_due_operation() {
        let now = Instant::now();
        let early = now + Duration::from_secs(1);
        let late = now + Duration::from_secs(2);

        assert_eq!(nearest_deadline(Some(late), Some(early)), Some(early));
        assert_eq!(nearest_deadline(Some(late), None), Some(late));
        assert_eq!(nearest_deadline(None, None), None);
    }

    #[test]
    fn voice_stall_requires_streaming_and_a_full_silent_window() {
        let now = Instant::now();
        let timeout = Duration::from_secs(8);

        // 非流式状态永远不触发（Idle/Draining 不应误伤收尾阶段）。
        for state in [VoiceSessionState::Idle, VoiceSessionState::Draining] {
            assert!(!voice_stream_stalled(
                state,
                Some(now - Duration::from_secs(60)),
                now,
                timeout
            ));
        }

        // 流式中：刚收到音频不触发；超过窗口触发；一帧都没收到也触发。
        assert!(!voice_stream_stalled(
            VoiceSessionState::Streaming,
            Some(now - Duration::from_secs(7)),
            now,
            timeout
        ));
        assert!(voice_stream_stalled(
            VoiceSessionState::Streaming,
            Some(now - Duration::from_secs(8)),
            now,
            timeout
        ));
        assert!(voice_stream_stalled(
            VoiceSessionState::Streaming,
            None,
            now,
            timeout
        ));
    }

    #[test]
    fn chromecast_stall_timeout_shortens_after_audio_starts() {
        assert_eq!(
            voice_audio_stall_timeout(Some(RemoteModel::Chromecast), false, false),
            CHROMECAST_VOICE_START_STALL_TIMEOUT
        );
        assert_eq!(
            voice_audio_stall_timeout(Some(RemoteModel::Chromecast), true, false),
            CHROMECAST_VOICE_SILENCE_STALL_TIMEOUT
        );
        assert_eq!(
            voice_audio_stall_timeout(Some(RemoteModel::Chromecast), true, true),
            CHROMECAST_VOICE_LATCH_STALL_TIMEOUT
        );
        assert_eq!(
            voice_audio_stall_timeout(Some(RemoteModel::Rc003), true, false),
            VOICE_AUDIO_STALL_TIMEOUT
        );
        assert_eq!(
            voice_audio_stall_timeout(None, true, false),
            VOICE_AUDIO_STALL_TIMEOUT
        );
    }

    #[test]
    fn stream_start_is_recognized_by_atvv_opcode() {
        assert!(is_stream_start(&[0x04, 0x03, 0x02, 0x75]));
        assert!(!is_stream_start(&[0x00, 0x02]));
        assert!(!is_stream_start(&[]));
    }

    #[test]
    fn cleanup_failure_keeps_retrying_with_scheduled_reconnect() {
        // 2026-09-05 修正：清理失败不再清空首选设备、不再停止重连——
        // 记录错误并照常排定下次重连（零介入原则）。
        let state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let mut preferred = Some("device-id".to_owned());
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = unbounded_test_budget();
        recovery.start_episode(Instant::now());
        let mut deadline = Some(Instant::now() + Duration::from_secs(2));
        let error = PlatformError::BleCleanup("retained owner".to_owned());

        keep_reconnecting_after_cleanup_failure(
            &state,
            &mut preferred,
            &mut backoff,
            &mut recovery,
            &mut deadline,
            &error,
        );

        assert_eq!(preferred, Some("device-id".to_owned()));
        assert!(deadline.is_some());
        let snapshot = lock(&state).clone();
        assert_eq!(snapshot.phase, ConnectionPhase::Reconnecting);
        assert_eq!(snapshot.reconnect_attempt, 1);
        assert!(snapshot.last_error.unwrap().contains("继续重试"));

        // 无首选设备（用户已断开）时：不排定重连，只报失败。
        let mut preferred_none: Option<String> = None;
        let mut deadline2 = Some(Instant::now() + Duration::from_secs(2));
        keep_reconnecting_after_cleanup_failure(
            &state,
            &mut preferred_none,
            &mut backoff,
            &mut recovery,
            &mut deadline2,
            &error,
        );
        assert_eq!(deadline2, None);
        assert_eq!(lock(&state).phase, ConnectionPhase::Failed);
    }

    #[test]
    fn device_arrival_advances_only_an_already_pending_reconnect() {
        // P0-3：遥控器上线信号只能把**已排定**的重连提前，绝不能凭空发起
        // 一次连接——没有首选设备时无处可连，挂起中另有 `SystemResumed`。
        let no_session: Option<BleSession> = None;
        let preferred = Some("device-id".to_owned());
        let deadline = Some(Instant::now() + Duration::from_secs(30));

        assert!(should_advance_reconnect(
            &no_session,
            &preferred,
            false,
            deadline
        ));
        assert!(
            !should_advance_reconnect(&no_session, &None, false, deadline),
            "无首选设备时不得凭空发起连接"
        );
        assert!(
            !should_advance_reconnect(&no_session, &preferred, true, deadline),
            "挂起中由 SystemResumed 处理，不在此处重连"
        );
        assert!(
            !should_advance_reconnect(&no_session, &preferred, false, None),
            "没有排定重连时不得制造一次重连"
        );
    }

    #[test]
    fn advance_reconnect_pulls_the_deadline_forward_and_never_pushes_it_back() {
        // 核心收益：把"遥控器上线 → 应用重连"的空窗从最长一个退避周期
        // （30s）压到立即。同时必须保证**只前移、不后移**——
        // 后者会凭空引入延迟，违反"延迟优化不得降低成功率"。
        let state = Arc::new(Mutex::new(ConnectionSnapshot {
            phase: ConnectionPhase::Reconnecting,
            reconnect_attempt: 7,
            ..ConnectionSnapshot::default()
        }));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut deadline = Some(Instant::now() + Duration::from_secs(30));
        let mut suppressed = 0_u64;

        let advanced = advance_reconnect(
            &None,
            &Some("device-id".to_owned()),
            false,
            &mut backoff,
            &mut deadline,
            &state,
            None,
            &mut suppressed,
            "device_arrived",
        );
        assert!(advanced);
        assert!(
            deadline.unwrap() <= Instant::now(),
            "deadline 必须被拉到当下，而不是还差 30 秒"
        );
        // 退避清零：下一次若仍失败，不会接着按 30s 累积。
        assert_eq!(lock(&state).reconnect_attempt, 0);

        // 已到期的 deadline 不会被推后。
        let past = Instant::now() - Duration::from_secs(1);
        let mut deadline_past = Some(past);
        let advanced = advance_reconnect(
            &None,
            &Some("device-id".to_owned()),
            false,
            &mut backoff,
            &mut deadline_past,
            &state,
            None,
            &mut suppressed,
            "device_arrived",
        );
        assert!(advanced);
        assert!(deadline_past.unwrap() <= Instant::now());
    }

    #[test]
    fn quiet_window_blocks_promotions_right_after_a_failed_attempt() {
        // 2026-10-13 issue #206 第三轮：失败尝试自身会引发新的 device_arrived，
        // 无时间下限时 arrival 会把退避一次次清零（真机实测 ~2 次/秒风暴）。
        let now = Instant::now();
        assert!(quiet_window_elapsed(None, now), "首次尝试前没有安静窗");
        assert!(
            !quiet_window_elapsed(Some(now), now),
            "刚结束的尝试必须挡下自激 arrival"
        );
        assert!(!quiet_window_elapsed(
            Some(now - Duration::from_millis(500)),
            now
        ));
        assert!(quiet_window_elapsed(
            Some(now - PROMOTION_QUIET_WINDOW),
            now
        ));
    }

    #[test]
    fn advance_reconnect_respects_the_quiet_window() {
        let state = Arc::new(Mutex::new(ConnectionSnapshot {
            phase: ConnectionPhase::Reconnecting,
            reconnect_attempt: 7,
            ..ConnectionSnapshot::default()
        }));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let scheduled = Instant::now() + Duration::from_secs(30);
        let mut deadline = Some(scheduled);
        let mut suppressed = 0_u64;

        // 安静窗内：不提前、deadline 原样、退避不清零；只累计折叠计数。
        let advanced = advance_reconnect(
            &None,
            &Some("device-id".to_owned()),
            false,
            &mut backoff,
            &mut deadline,
            &state,
            Some(Instant::now()),
            &mut suppressed,
            "device_arrived",
        );
        assert!(!advanced, "安静窗内的 arrival 不得提前重连");
        assert_eq!(deadline, Some(scheduled), "deadline 必须保持原样");
        assert_eq!(lock(&state).reconnect_attempt, 7, "抑制时不得清零退避");
        assert_eq!(suppressed, 1);

        // 窗口之外：恢复正常提前（只限制频率，不取消能力）。
        let old_finished = Instant::now() - PROMOTION_QUIET_WINDOW - Duration::from_millis(1);
        let advanced = advance_reconnect(
            &None,
            &Some("device-id".to_owned()),
            false,
            &mut backoff,
            &mut deadline,
            &state,
            Some(old_finished),
            &mut suppressed,
            "device_arrived",
        );
        assert!(advanced, "窗口之外仍必须能提前");
        assert!(deadline.unwrap() <= Instant::now());
        assert_eq!(lock(&state).reconnect_attempt, 0);
        assert_eq!(suppressed, 0, "成功提前后抑制计数清零");
    }

    #[test]
    fn self_induced_arrival_storm_is_throttled_to_the_base_cadence() {
        // 形状来自 2026-10-13 真机日志（issue #206）：每次尝试失败后 ~0.2s
        // 到来一条自激 arrival；~0.5s/次的节奏下 18 分钟累计 2317 次。
        // 纯模型（不 sleep）：arrival 与排定的 deadline，谁先到处理谁。
        fn run(quiet_window: bool) -> Vec<Duration> {
            let attempt_cost = Duration::from_millis(300);
            let arrival_lag = Duration::from_millis(200);
            let start = Instant::now();
            let horizon = start + Duration::from_secs(120);
            let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
            let mut deadline = Some(start);
            let mut pending_arrival: Option<Instant> = None;
            let mut last_finished: Option<Instant> = None;
            let mut previous: Option<Instant> = None;
            let mut gaps = Vec::new();
            loop {
                let next = match (deadline, pending_arrival) {
                    (Some(d), Some(a)) => Some(d.min(a)),
                    (Some(d), None) => Some(d),
                    (None, Some(a)) => Some(a),
                    (None, None) => None,
                };
                let Some(event) = next else { break };
                if event >= horizon {
                    break;
                }
                if pending_arrival == Some(event) {
                    let allowed = if quiet_window {
                        quiet_window_elapsed(last_finished, event)
                    } else {
                        true // 阳性对照：修复前的形态（任何 arrival 都提前）
                    };
                    if allowed {
                        backoff.reset();
                        deadline = Some(event);
                    }
                    pending_arrival = None;
                    continue;
                }
                if let Some(prev) = previous {
                    gaps.push(event.saturating_duration_since(prev));
                }
                previous = Some(event);
                let finished = event + attempt_cost;
                last_finished = Some(finished);
                let (_, delay) = backoff.schedule_next();
                deadline = Some(finished + delay);
                pending_arrival = Some(finished + arrival_lag);
            }
            gaps
        }

        let gated = run(true);
        assert!(
            gated.len() >= 5,
            "安静窗下 120 秒至少该有几次尝试：{gated:?}"
        );
        assert!(
            gated.iter().all(|gap| *gap >= RECONNECT_BASE_DELAY),
            "两次尝试的间隔不得小于基础退避：{gated:?}"
        );

        let control = run(false);
        assert!(
            control.iter().any(|gap| *gap < Duration::from_millis(600)),
            "阳性对照：去掉安静窗必须重现 ~0.5s 节奏：{control:?}"
        );
        assert!(
            control.len() > gated.len() * 3,
            "阳性对照的尝试次数应显著更多：gated={gated:?} control={control:?}"
        );
    }

    #[test]
    fn conn_params_failures_are_distinguishable_in_logs() {
        // P1-1：两层失败此前共用同一行日志，拿到日志也分不出是版本门禁
        // 还是 API 被拒——而这两种情况的处置完全不同（前者无解、后者可换路径）。
        let unsupported = conn_params_failure_note(ConnParamsFailure::Unsupported {
            build: 19041,
            hresult: 0x8000_4002,
        });
        let request_failed = conn_params_failure_note(ConnParamsFailure::RequestFailed {
            hresult: 0x8007_0008,
        });
        let preset_failed = conn_params_failure_note(ConnParamsFailure::PresetFailed {
            build: 22631,
            hresult: 0x8000_4005,
        });

        assert_ne!(unsupported, request_failed, "两层失败必须落到不同的日志行");

        // 版本门禁：日志自证版本，且重试无意义。
        assert!(unsupported.contains("os_build=19041"));
        assert!(unsupported.contains("hresult=0x80004002"));
        assert!(unsupported.contains("phase=completed terminal_result=unavailable"));
        assert!(unsupported.contains("requires_build=22000"));
        assert!(unsupported.contains("reason=throughput_optimized_unsupported"));
        assert!(
            unsupported.contains("retryable=false"),
            "版本不足时重试没有意义：{unsupported}"
        );
        // API 被拒：带 HRESULT 以便定位，且可重试。
        assert!(request_failed.contains("hresult=0x80070008"));
        assert!(request_failed.contains("phase=completed terminal_result=unavailable"));
        assert!(request_failed.contains("reason=request_failed"));
        assert!(request_failed.contains("retryable=true"));
        assert!(preset_failed.contains("error_code=preset_failed"));
        assert!(preset_failed.contains("os_build=22631"));
        assert!(preset_failed.contains("hresult=0x80004005"));

        // 旧的那句无法归因的原因串不应再出现在任何一层。
        for note in [&unsupported, &request_failed] {
            assert!(
                !note.contains("connection_parameter_api_failed"),
                "旧的无区分原因串不应再出现：{note}"
            );
        }
    }

    #[test]
    fn conn_params_log_separates_request_from_effective_link() {
        let requested = connection_params_request_note(7);
        assert!(requested.contains("terminal_result=submitted"));
        assert!(requested.contains("effective=unknown"));
        assert!(!requested.contains("terminal_result=passed"));

        let observed = connection_params_observation_note(
            7,
            "changed",
            ConnectionParametersObservation::Observed {
                interval_units: 12,
                latency_events: 0,
                timeout_units: 500,
            },
        );
        assert!(observed.contains("terminal_result=observed"));
        assert!(observed.contains("interval_units=12"));
        assert!(observed.contains("latency_events=0"));
        assert!(observed.contains("timeout_units=500"));

        let unavailable = connection_params_observation_note(
            7,
            "ready",
            ConnectionParametersObservation::Unavailable(0x8000_4002),
        );
        assert!(unavailable.contains("terminal_result=unknown"));
        assert!(unavailable.contains("hresult=0x80004002"));

        let disconnected = connection_params_observation_note(
            7,
            "ready",
            ConnectionParametersObservation::NotConnected,
        );
        assert!(disconnected.contains("terminal_result=unknown"));
        assert!(disconnected.contains("reason=not_connected"));
    }

    #[test]
    fn conn_params_change_distinguishes_stale_from_no_session() {
        let observation = ConnectionParametersObservation::NotConnected;
        let stale = connection_params_event_note(6, 7, true, observation);
        assert!(stale.contains("reason=stale_callback"));
        let no_session = connection_params_event_note(7, 7, false, observation);
        assert!(no_session.contains("reason=no_active_session"));
        assert!(!no_session.contains("reason=stale_callback"));
        let active = connection_params_event_note(7, 7, true, observation);
        assert!(active.contains("reason=not_connected"));
    }

    #[test]
    fn voice_throughput_request_is_limited_to_non_chromecast() {
        assert!(!voice_throughput_applies_to_model(RemoteModel::Chromecast));
        assert!(voice_throughput_applies_to_model(RemoteModel::Rc001));
        assert!(voice_throughput_applies_to_model(RemoteModel::Rc003));
        assert!(voice_throughput_applies_to_model(RemoteModel::Unknown));
    }

    #[test]
    fn press_preopen_only_applies_to_slow_chromecast_toggle() {
        assert!(press_preopen_eligible(
            RemoteModel::Chromecast,
            ChromecastVoiceMode::Toggle,
            Some(79)
        ));
        assert!(!press_preopen_eligible(
            RemoteModel::Chromecast,
            ChromecastVoiceMode::Toggle,
            Some(49)
        ));
        assert!(!press_preopen_eligible(
            RemoteModel::Chromecast,
            ChromecastVoiceMode::Toggle,
            Some(10)
        ));
        assert!(!press_preopen_eligible(
            RemoteModel::Chromecast,
            ChromecastVoiceMode::Toggle,
            None
        ));
        assert!(!press_preopen_eligible(
            RemoteModel::Chromecast,
            ChromecastVoiceMode::Hold,
            Some(79)
        ));
        assert!(!press_preopen_eligible(
            RemoteModel::Rc003,
            ChromecastVoiceMode::Toggle,
            Some(79)
        ));
        assert!(!press_preopen_eligible(
            RemoteModel::Rc001,
            ChromecastVoiceMode::Toggle,
            Some(79)
        ));
    }

    #[test]
    fn throughput_request_is_enabled_unless_explicitly_disabled() {
        for value in [
            None,
            Some("1"),
            Some("true"),
            Some("on"),
            Some(""),
            Some("yes"),
        ] {
            assert!(
                throughput_request_enabled_from(value),
                "默认/非禁用值必须保留原请求：{value:?}"
            );
        }
        for value in [
            Some("0"),
            Some("false"),
            Some("off"),
            Some("no"),
            Some(" FALSE "),
        ] {
            assert!(
                !throughput_request_enabled_from(value),
                "显式禁用值必须跳过请求：{value:?}"
            );
        }
    }

    #[test]
    fn maintain_connection_is_opt_in() {
        for value in [
            None,
            Some("0"),
            Some("false"),
            Some("off"),
            Some("no"),
            Some(""),
        ] {
            assert!(
                !maintain_connection_enabled_from(value),
                "非显式开启值不得改变默认行为：{value:?}"
            );
        }
        for value in [
            Some("1"),
            Some("true"),
            Some("on"),
            Some("yes"),
            Some(" YES "),
        ] {
            assert!(
                maintain_connection_enabled_from(value),
                "显式开启值必须打开维持会话：{value:?}"
            );
        }
    }

    #[test]
    fn diagnostic_policy_note_has_stable_tokens() {
        let note = ble_diagnostic_policy_note();
        assert!(note.contains("ble_diag_policy throughput="), "{note}");
        assert!(note.contains("maintain="), "{note}");
        assert!(note.contains("source=env_or_default"), "{note}");
    }

    #[test]
    fn gatt_session_status_and_bluetooth_error_tokens_are_stable() {
        assert_eq!(gatt_session_status_token(0), "closed");
        assert_eq!(gatt_session_status_token(1), "active");
        assert_eq!(gatt_session_status_token(99), "unknown");
        assert_eq!(bluetooth_error_token(0), "success");
        assert_eq!(bluetooth_error_token(1), "radio_not_available");
        assert_eq!(bluetooth_error_token(2), "resource_in_use");
        assert_eq!(bluetooth_error_token(3), "device_not_connected");
        assert_eq!(bluetooth_error_token(4), "other_error");
        assert_eq!(bluetooth_error_token(5), "disabled_by_policy");
        assert_eq!(bluetooth_error_token(6), "not_supported");
        assert_eq!(bluetooth_error_token(7), "disabled_by_user");
        assert_eq!(bluetooth_error_token(8), "consent_required");
        assert_eq!(bluetooth_error_token(9), "transport_not_supported");
        assert_eq!(bluetooth_error_token(99), "unknown");
    }

    #[test]
    fn voice_state_tokens_are_stable() {
        assert_eq!(voice_state_token(VoiceSessionState::Idle), "idle");
        assert_eq!(voice_state_token(VoiceSessionState::Streaming), "streaming");
        assert_eq!(voice_state_token(VoiceSessionState::Draining), "draining");
    }

    #[test]
    fn connection_params_context_marks_observed_unavailable_and_not_connected() {
        let observed = connection_params_context_token(ConnectionParametersObservation::Observed {
            interval_units: 12,
            latency_events: 0,
            timeout_units: 200,
        });
        assert!(observed.contains("interval_units=12"));
        assert!(observed.contains("latency_events=0"));
        assert!(observed.contains("timeout_units=200"));
        assert!(observed.contains("params_status=observed"));
        let unavailable = connection_params_context_token(
            ConnectionParametersObservation::Unavailable(0x8000_4002),
        );
        assert!(unavailable.contains("params_status=unavailable"));
        assert!(unavailable.contains("hresult=0x80004002"));
        let not_connected =
            connection_params_context_token(ConnectionParametersObservation::NotConnected);
        assert_eq!(not_connected, "params_status=not_connected");
    }

    /// 2026-12-31 真机：上一支无缓存刷新的迟到发现帧被新探测标记认领，两支
    /// 小米连接地址互换。挂标前必须等满静默窗；无前序刷新或已过窗则不等。
    #[test]
    fn attribution_probe_settle_wait_covers_previous_refresh_relay_tail() {
        let done = Instant::now();
        assert_eq!(attribution_probe_settle_wait(None, done), None);
        assert_eq!(
            attribution_probe_settle_wait(Some(done), done),
            Some(GATT_ATTRIBUTION_SETTLE)
        );
        let half = GATT_ATTRIBUTION_SETTLE / 2;
        assert_eq!(
            attribution_probe_settle_wait(Some(done), done + half),
            Some(GATT_ATTRIBUTION_SETTLE - half)
        );
        assert_eq!(
            attribution_probe_settle_wait(Some(done), done + GATT_ATTRIBUTION_SETTLE),
            None
        );
        assert_eq!(
            attribution_probe_settle_wait(
                Some(done),
                done + GATT_ATTRIBUTION_SETTLE + Duration::from_secs(5)
            ),
            None
        );
    }

    #[test]
    fn cast_attribution_probe_reports_only_its_own_address_and_clears() {
        let slot: Mutex<Option<GattAttributionProbe>> = Mutex::new(None);
        let new_a3 = 0x2CA7_743E_2477u64;
        let old_a3 = 0x704F_0822_16C3u64;
        assert_eq!(probe_address_in(&slot), None);
        begin_probe_in(&slot, new_a3);
        assert_eq!(probe_address_in(&slot), Some(new_a3));
        finish_probe_in(&slot, new_a3);
        assert_eq!(
            probe_address_in(&slot),
            Some(new_a3),
            "刷新结束后保留 linger 窗等待中继送达"
        );
        // 别的地址不得清掉当前标记。
        clear_probe_in(&slot, old_a3);
        assert_eq!(probe_address_in(&slot), Some(new_a3));
        clear_probe_in(&slot, new_a3);
        assert_eq!(probe_address_in(&slot), None);
    }

    #[test]
    fn cast_activity_wakes_only_non_online_links() {
        assert!(cast_activity_should_wake(ConnectionPhase::Disconnected));
        assert!(cast_activity_should_wake(ConnectionPhase::Failed));
        assert!(cast_activity_should_wake(ConnectionPhase::Idle));
        assert!(cast_activity_should_wake(ConnectionPhase::Suspended));
        for phase in [
            ConnectionPhase::Connecting,
            ConnectionPhase::Discovering,
            ConnectionPhase::AwaitingCapabilities,
            ConnectionPhase::Ready,
            ConnectionPhase::Streaming,
            ConnectionPhase::Draining,
            ConnectionPhase::Reconnecting,
        ] {
            assert!(!cast_activity_should_wake(phase), "{phase:?}");
        }
    }

    #[test]
    fn cast_etw_activity_assists_paused_recovery_even_right_after_failed_attempt() {
        let state = Arc::new(Mutex::new(ConnectionSnapshot::default()));
        let mut backoff = ReconnectBackoff::new(RECONNECT_BASE_DELAY, RECONNECT_MAX_DELAY);
        let mut recovery = RecoveryBudget::new(
            AUTO_RECOVERY_WINDOW,
            AUTO_RECOVERY_MAX_ATTEMPTS,
            AUTO_RECOVERY_ASSIST_COOLDOWN,
        );
        recovery.start_episode(Instant::now());
        recovery.pause();
        let mut deadline = None;
        let preferred = Some("cast-device-id".to_owned());
        let no_session: Option<BleSession> = None;
        // 与 hidi 真实按键同源：刚失败的尝试不能把真实 ETW 按键活动误当自身 arrival。
        assert!(assist_paused_reconnect(
            &no_session,
            &preferred,
            false,
            &mut recovery,
            &mut backoff,
            &mut deadline,
            &state,
            Some(Instant::now()),
            "cast_etw",
        ));
        assert!(!recovery.is_paused());
        assert!(deadline.is_some());
        assert_eq!(lock(&state).phase, ConnectionPhase::Reconnecting);
    }
}
