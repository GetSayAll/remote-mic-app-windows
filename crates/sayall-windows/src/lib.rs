use button_mapping::{ButtonMappingRuntime, ButtonMappingSnapshot, MappingInjector};
use focus::RecordedFocusTarget;
use raw_input::{RawInputPhase, RawInputSnapshot, RemoteButton};
use sayall_core::settings::VoiceInputTool;
use sayall_core::{AtvvCapabilities, VoiceSessionState};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub mod app_launcher;
/// Windows 应用切换器（Alt+Tab）临时会话：状态机、I/O 接缝与结束报告。
/// 产品行为对齐 macOS Command+Tab 会话，平台差异见模块文档。
pub mod app_switcher;
#[cfg(windows)]
pub mod audio;
#[cfg(windows)]
pub mod battery;
#[cfg(windows)]
mod ble;
#[cfg(windows)]
mod bluetooth_radio;
/// BthPort ETW 三键捕获（Phase 2）：解析、绑定/epoch 状态机与 ETW 会话核心；
/// 派发与来源交接由接线层负责（计划 §5.4/§5.8）。
#[cfg(windows)]
pub mod bthport_etw;
/// RC003 ETW 中继（生产承载，§5.6）：应用侧管道服务器 + 记录解析。
#[cfg(windows)]
pub mod bthport_etw_relay;
mod button_gestures;
pub mod button_mapping;
/// `.sayall` ??????????????????????
pub mod button_profile_open;
/// 键位方案可选组件的公开接缝（私有实现由构建期注入）。
pub mod button_profiles;
/// 常用语（内置内容、用户副本、五键分配、面板期认领与插入事务；纯逻辑，跨平台可单测）：
/// 平台实现见 `clipboard_windows` 与 `phrase_insert_windows`。
pub mod common_phrases;
pub mod compatibility;
/// RC003 D2 改绑生命周期守卫（采集器专用；状态机跨平台可单测）。
pub mod d2_binding;
mod diagnostic_log;
pub mod file_dialog;
/// 聚焦输入框的纯逻辑（跨平台可编译、可单测）。
pub mod focus;
/// 聚焦请求的执行编排（重试、预算与失败分类；不触碰平台 API）。
pub mod focus_service;
/// Windows UI Automation 后端（MTA 工作线程；非 Windows 平台不参与编译）。
#[cfg(windows)]
pub mod focus_windows;
/// "前台窗口是不是我们自己"——诊断心跳的门（只比较进程号，不记录窗口身份）。
pub mod foreground;
#[cfg(windows)]
pub mod graceful_exit;
/// 注入目标诊断探针（2026-11-26）：注入前只读采样前台/焦点/完整性/可见性，
/// 回答"键打给了谁、对方什么权限、焦点在不在同一个进程"。纯诊断，不改行为。
pub mod input_target;
#[cfg(windows)]
pub mod instance_signal;
/// 按键宿主进程（LL 钩子迁出主进程；见 Bugs/2026-10-04-ll-hooks-break-in-app-ime-voice.md）。
pub mod key_host;
#[cfg(windows)]
pub mod phone_hid;
/// 手机触控板指针注入与光标光圈：纯状态机跨平台可单测，Windows 注入与分层窗口
/// 只在 `cfg(windows)` 下编译。
pub mod phone_pointer;
#[cfg(windows)]
pub mod phone_voice;
/// RC003 三键 ETW 派发管线与 §5.10 owner 交接（Phase 2 Stage 2）。
#[cfg(windows)]
pub mod rc003_etw_pipeline;
/// 中继管道公共件（token/管道 DACL），手机语音与 ETW 中继共用。
#[cfg(windows)]
pub mod relay_common;
/// 回眸原始录音：WAV 写入、终态清理与 manifest。跨平台可单测，写入只在启用时发生。
pub mod voice_recording;
// 硬件信号脚本（仿真回放用；见模块注释）：解析模拟器导出的信号脚本。
// 无副作用、不进入基础路径，仅仿真平台消费。
pub mod hardware_script;
pub mod registered_apps;
#[cfg(windows)]
pub(crate) use ble::bluetooth_address_from_device_id;
#[cfg(windows)]
pub use ble::{
    diagnostic_log_directory, gatt_note, initialize_diagnostic_log, DiagnosticLogMetadata,
};
#[cfg(windows)]
mod ime;
/// 输入法状态只读查询与「按工具确保输入法」（试一下页 / 诊断信息，2026-10-13）：
/// 模块本体私有，只导出这几个入口（见 `ime` 模块头与 `ImeStatus` 的语义约定）。
#[cfg(windows)]
pub use ime::{
    describe_active_ime_name, ime_status_for, ime_status_log_line, list_installed_ime_names,
    ImeStatus, MAX_INSTALLED_IME_NAMES,
};

pub use transcript_capture::{
    new_session_id, CaptureSnapshot, CaptureText, CaptureTimings, CapturedTranscript,
    SnapshotError, SnapshotProvider, TranscriptCaptureRuntime, UnsupportedSnapshotProvider,
};

/// 录入期让位：把录入窗口线程的输入区域临时切到非 IME 布局，使输入法的
/// 语音和弦判定失效（其热键只在自身为当前会话活动输入法时生效），物理边沿
/// 得以到达本应用 LL 钩子（链序 FIFO，见 docs/investigations/2026-09-27-*）。
/// **必须在录入窗口所在线程（应用主线程）上调用。** 返回诊断日志片段。
#[cfg(windows)]
pub fn suspend_input_method_for_capture() -> String {
    ime::suspend_input_method_for_capture()
}

/// 录入结束恢复输入区域布局（同上，须在录入窗口线程调用）。
#[cfg(windows)]
pub fn restore_input_method_after_capture() -> String {
    ime::restore_input_method_after_capture()
}

#[cfg(not(windows))]
pub fn suspend_input_method_for_capture() -> String {
    "capture_ime_yield outcome=unsupported".to_owned()
}

#[cfg(not(windows))]
pub fn restore_input_method_after_capture() -> String {
    "capture_ime_restore outcome=unsupported".to_owned()
}

/// 本次开机的引导类型与「快速启动」开关状态（只读取证，2026-10-20）。
/// 现场背景：hiberboot 开机后部分蓝牙适配器带旧固件状态，链路反复断开。
pub mod boot_type;
/// 断连循环检测（纯逻辑）：识别"短时间内连续多次短会话"，只报告不恢复。
#[cfg_attr(not(windows), allow(dead_code))]
mod disconnect_loop;
#[cfg(windows)]
pub mod environment;
pub mod key_gate;
#[cfg(windows)]
mod key_suppressor;
#[cfg(windows)]
mod lock_open_with_guard;
/// 组合动作执行器（模型/校验在 sayall-core；平台步骤经 MacroStepper 注入）。
pub mod macro_runtime;
/// 本机的原生系统架构（x64 / arm64），与"本进程的仿真架构"区分开。
pub mod os_arch;
/// 鼠标连续移动 PoC（issue #407）：方向键按住时的速度积分状态机。
pub mod pointer_motion;
#[cfg(windows)]
mod power;
pub mod raw_input;
#[cfg(windows)]
mod raw_input_windows;
/// RC003 三键传输桥接。跨平台可编译（便于单测），但只在 Windows 平台上启动。
#[cfg_attr(not(windows), allow(dead_code))]
pub mod rc003_bridge;
#[cfg(any(windows, test))]
mod reconnect;
/// 「应用正在用的那支遥控器」的单一来源（2026-10-13）：把 BLE 会话的地址发布给
/// Raw Input 绑定与提权助手，用来消解"两台同型号遥控器同时在线"造成的歧义。
/// 跨平台可编译（便于单测）；非 Windows 上没有消费者。
#[cfg_attr(not(windows), allow(dead_code))]
pub mod remote_target;
#[cfg(windows)]
mod resource_probe;
pub mod scroll_region;
#[cfg(windows)]
pub mod scroll_region_windows;
pub mod send_input;
/// 真实注入运行时（2026-09-06 起 pub：预设注入链路真机验证探针
/// examples/preset_inject_probe.rs 需复用与映射引擎完全相同的管线）。
#[cfg(windows)]
pub mod send_input_windows;
/// 回眸文字捕获状态机（跨平台可单测；UIA 实现见 `transcript_capture_windows`）。
pub mod transcript_capture;
#[cfg(windows)]
pub mod transcript_capture_windows;
pub mod tray_icons;
/// Typeless 运行检测（只读进程名；连接页/向导冲突提示）。
pub mod typeless_process;
/// Typeless「点按」语音会话状态机（跨平台纯逻辑，可离线单测）。
pub mod typeless_tap;
/// 当前账号能否完成「全按键支持」的提权授权（标准用户 → 不可用，2026-11-26）。
pub mod user_account;
#[cfg(windows)]
pub mod voice_priority;
/// Vokie 安装检测（2026-10-01）：连接页“选择输入工具”用它决定是否显示官网入口。
pub mod vokie;
/// 系统唤醒的进程内代次：BLE 工作线程发布、应用侧常驻对账消费（issue #264）。
pub mod wake_signal;
#[cfg(windows)]
mod wetype_revive;
// 录入会话的微信输入法麦克风观测（模块本体私有，仅导出这两个读数入口）。
#[cfg(windows)]
pub use wetype_revive::{capture_mic_baseline, capture_mic_verdict};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSnapshot {
    pub platform: String,
    pub windows_api_available: bool,
    pub ble_scan_available: bool,
    pub ble_voice_ready: bool,
    pub wasapi_ready: bool,
    pub raw_input_ready: bool,
    pub send_input_ready: bool,
    pub verification_status: String,
    pub connection: ConnectionSnapshot,
    pub audio: AudioSnapshot,
    pub raw_input: RawInputSnapshot,
    pub button_mapping: ButtonMappingSnapshot,
    /// 「语音优先」运行时状态（2026-11-22）。旧快照没有该字段时回落 Off。
    #[serde(default)]
    pub voice_priority: VoicePrioritySnapshot,
}

#[cfg(windows)]
static INITIAL_RUNTIME_SNAPSHOT_LOGGED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedRemote {
    pub id: String,
    pub name: String,
    pub model: RemoteModel,
    pub is_supported_candidate: bool,
    /// 设备稳定令牌（`device_token(id)`）：给界面把"已扫描到的某一行"和"当前连着的设备"对上，
    /// 不用把设备身份送进前端（2026-10-13 现场：两支遥控器名字完全相同，靠名字认不出）。
    #[serde(default)]
    pub token: String,
}

/// 设备身份的**稳定短令牌**：FNV-1a 64 取低 32 位、8 位十六进制。
///
/// 用途只有一个——让界面把"扫描列表里的这一行"与"运行时当前连着的设备"对齐
/// （2026-10-13 现场：两支遥控器在 Windows 里同名，行与连接状态无法对应）。
/// 它不是安全边界、也不进日志：与 `LOGGING.md` 的脱敏口径一致（只做不可逆的短标识）。
/// 归一化大小写与首尾空白——注册表实例 id 是大写、Raw Input 路径是小写，同一台设备
/// 在不同来源里的写法必须得到同一个令牌。
pub fn device_token(raw: &str) -> String {
    let normalized = raw.trim().to_ascii_lowercase();
    // 2026-10-13 现场加固：能解析出蓝牙地址就以**地址**为基准。Windows 对同一支遥控器
    // 可能给出不同形态的 id（扫描拿到的 id 与上次连接保存、启动恢复用的 id 形态可能不同，
    // 例如分隔符/前后缀差异），只对整串做哈希会让"已连接那一支"与扫描行对不上
    // （现场：②步下方写着"已连接"，上面两行设备却都没标出来）。解析不出地址的
    // （模拟设备、其他来源）退回整串，行为与旧版一致。
    #[cfg(windows)]
    let normalized = match crate::ble::bluetooth_address_from_device_id(&normalized) {
        Some(address) => format!("{address:012x}"),
        None => normalized,
    };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in normalized.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", (hash & 0xffff_ffff) as u32)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteModel {
    Rc001,
    Rc003,
    #[default]
    Unknown,
}

impl RemoteModel {
    /// serde 的 snake_case token：按键映射 `gestureTimingsByModel` 的键。
    ///
    /// 与 `#[serde(rename_all = "snake_case")]` 必须保持一致（有单测）。
    pub const fn token(self) -> &'static str {
        match self {
            Self::Rc001 => "rc001",
            Self::Rc003 => "rc003",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioEndpoint {
    pub id: String,
    pub name: String,
    pub is_virtual_cable_candidate: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioPhase {
    #[default]
    Unconfigured,
    Ready,
    Streaming,
    Draining,
    Failed,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSnapshot {
    pub phase: AudioPhase,
    pub selected_endpoint_id: Option<String>,
    pub selected_endpoint_name: Option<String>,
    pub queued_samples: u64,
    pub submitted_samples: u64,
    pub generation: u64,
    pub last_error: Option<String>,
}

impl Default for AudioSnapshot {
    fn default() -> Self {
        Self {
            phase: AudioPhase::Unconfigured,
            selected_endpoint_id: None,
            selected_endpoint_name: None,
            queued_samples: 0,
            submitted_samples: 0,
            generation: 0,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionPhase {
    #[default]
    Idle,
    Connecting,
    Discovering,
    AwaitingCapabilities,
    Ready,
    Streaming,
    Draining,
    Reconnecting,
    Suspended,
    Disconnected,
    Failed,
}

/// 最近一次语音会话的音频完整度（2026-10-24 现场）。
///
/// 遥控器与另一支 BLE 设备同时连接时，适配器调度会让 ATVV 音频通知只剩约 1/3，
/// 豆包能出语音条却转写不出文字。这里只发布观测结果，不据此自动断开任何设备；
/// 判据与阈值在 `ble::classify_voice_audio_rate`，界面只显示用户语言。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceAudioHealth {
    /// 还没测过，或这次会话太短/没有样本——不据此提示。
    #[default]
    Unknown,
    /// 样本率接近 16 kHz 满速。
    Full,
    /// 样本率明显低于满速：声音没有完整送到输入法。
    Degraded,
}

/// 「语音优先」运行状态（2026-11-24：遥控器在线期间 BLE HID 键鼠常驻 15 ms）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePriorityState {
    /// 不在语音流中，键鼠未被改动。
    #[default]
    Off,
    /// 正在发现/切换键鼠连接参数，尚未读到实际 Balanced。
    Applying,
    /// 遥控器在线且键鼠已实际读到 ThroughputOptimized（15 ms）。
    Active,
    /// 本次切换失败或超时；语音主链路不受影响，下一次重试。
    Failed,
}

impl VoicePriorityState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Applying => "applying",
            Self::Active => "active",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoicePrioritySnapshot {
    pub state: VoicePriorityState,
    /// 当前已实际读到 Balanced 的 BLE HID 设备数（遥控器除外）。
    pub yielded_devices: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSnapshot {
    pub phase: ConnectionPhase,
    #[serde(default)]
    pub battery_level: Option<u8>,
    pub remote_name: Option<String>,
    pub remote_model: RemoteModel,
    /// 当前连接设备的稳定令牌（`device_token`；与扫描列表同一套算法）。
    /// 只用于界面把"已连接"标到正确的那一行——不落日志、不进诊断块（2026-10-13 现场）。
    #[serde(default)]
    pub remote_token: Option<String>,
    pub capabilities: Option<AtvvCapabilities>,
    pub voice_state: VoiceSessionState,
    pub decoded_samples: u64,
    /// 最近一次足够长的语音会话的音频完整度（只读观测，不改变语音行为）。
    #[serde(default)]
    pub voice_audio_health: VoiceAudioHealth,
    /// 最近一次判定的实际样本率（Hz）；`None` = 尚未判定。
    #[serde(default)]
    pub voice_audio_rate_hz: Option<u32>,
    pub generation: u64,
    pub reconnect_attempt: u32,
    pub power_notifications_available: bool,
    pub last_error: Option<String>,
    /// 最近一次空口探测确认「无线电在工作、但目标遥控器不在广播」（2026-12-09）。
    /// 界面据此把通用失败文案换成「按一下遥控器任意键」的唤醒提示；
    /// 连接成功后清零，新的探测结论会改写它。
    #[serde(default)]
    pub remote_absent: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageCounterSnapshot {
    pub button_presses: u64,
    pub voice_sessions: u64,
    pub voice_samples: u64,
}

/// 一条待落盘的本机使用事件。
///
/// 平台层只负责采集与排队；本地日期转换、统计聚合和设置文件写入由应用层完成。
/// 事件只含计数、时长和应用显示名，不含路径、窗口标题或用户内容。
#[derive(Debug, Clone, PartialEq)]
pub enum UsageEvent {
    ButtonPress {
        control: String,
        at_unix_ms: i64,
    },
    VoiceSession {
        ended_at_unix_ms: i64,
        duration_seconds: f64,
        application_name: Option<String>,
    },
}

const MAX_PENDING_USAGE_EVENTS: usize = 4096;

#[derive(Debug, Default)]
struct UsageEventQueue {
    events: VecDeque<UsageEvent>,
    dropped: u64,
}

#[derive(Debug)]
struct ActiveVoiceUsage {
    started_at: Instant,
    application_name: Option<String>,
}

#[derive(Debug, Default)]
pub struct UsageCounters {
    state: Mutex<UsageCounterSnapshot>,
    events: Mutex<UsageEventQueue>,
    active_voice: Mutex<Option<ActiveVoiceUsage>>,
}

impl UsageCounters {
    pub fn snapshot(&self) -> UsageCounterSnapshot {
        lock(&self.state).to_owned()
    }

    /// 取出自上次调用以来积累的事件。调用方只有在成功落盘后才能丢弃返回值。
    pub fn drain_usage_events(&self) -> Vec<UsageEvent> {
        std::mem::take(&mut lock(&self.events).events)
            .into_iter()
            .collect()
    }

    /// 取出并清零队列溢出丢弃数（用于节流诊断日志）。
    pub fn take_dropped_usage_events(&self) -> u64 {
        let mut queue = lock(&self.events);
        std::mem::take(&mut queue.dropped)
    }

    #[cfg(test)]
    pub(crate) fn record_button_presses(&self, count: u64) {
        let mut state = lock(&self.state);
        state.button_presses = state.button_presses.saturating_add(count);
    }

    /// 记录一次实体按键，并写入待落盘事件。
    #[cfg(any(windows, test))]
    pub(crate) fn record_button_press(&self, button: RemoteButton) {
        self.record_button_press_key(button.storage_key());
    }

    /// 记录一次使用统计按键；`control` 必须是稳定键（`button.*` / `voice`）。
    #[cfg(any(windows, test))]
    pub(crate) fn record_button_press_key(&self, control: &str) {
        {
            let mut state = lock(&self.state);
            state.button_presses = state.button_presses.saturating_add(1);
        }
        self.push_event(UsageEvent::ButtonPress {
            control: control.to_owned(),
            at_unix_ms: unix_ms_now(),
        });
    }

    #[cfg(any(windows, test))]
    pub(crate) fn record_voice_session(&self, samples: u64) {
        let mut state = lock(&self.state);
        state.voice_sessions = state.voice_sessions.saturating_add(1);
        state.voice_samples = state.voice_samples.saturating_add(samples);
    }

    /// 语音键对应的 `MIC_OPEN` 请求到达：先结束上一轮未收尾的会话，再记一次
    /// `voice` 按键并开始计时。重复调用不会丢上一轮时长。
    #[cfg(any(windows, test))]
    pub(crate) fn begin_voice_session(&self, application_name: Option<String>) {
        self.finish_voice_session();
        self.start_voice_session(application_name, "mic_open");
    }

    /// `STREAM_START` 到达时补记语音会话。
    ///
    /// RC003 的报告层语音路径实测会直接发 `0x04 STREAM_START`，不经过
    /// `MIC_OPEN`；因此不能只依赖 [`Self::begin_voice_session`]。若 `MIC_OPEN`
    /// 已经先到，这里保持幂等，避免同一次按键记两次、时长从半途重新计时。
    #[cfg(any(windows, test))]
    pub(crate) fn ensure_voice_session_started(&self, application_name: Option<String>) {
        let mut active = lock(&self.active_voice);
        if active.is_some() {
            return;
        }
        self.start_voice_session_locked(&mut active, application_name);
        drop(active);
        gatt_note(
            "usage_stats action=voice_begin phase=completed terminal_result=passed source=stream_start"
                .to_owned(),
        );
    }

    #[cfg(any(windows, test))]
    fn start_voice_session(&self, application_name: Option<String>, source: &str) {
        let mut active = lock(&self.active_voice);
        self.start_voice_session_locked(&mut active, application_name);
        drop(active);
        gatt_note(format!(
            "usage_stats action=voice_begin phase=completed terminal_result=passed source={source}"
        ));
    }

    #[cfg(any(windows, test))]
    fn start_voice_session_locked(
        &self,
        active: &mut Option<ActiveVoiceUsage>,
        application_name: Option<String>,
    ) {
        self.record_button_press_key("voice");
        *active = Some(ActiveVoiceUsage {
            started_at: Instant::now(),
            application_name,
        });
    }

    /// 结束当前语音会话并写入一条排行事件；没有活动会话时是幂等的空操作。
    pub(crate) fn finish_voice_session(&self) {
        let Some(active) = lock(&self.active_voice).take() else {
            return;
        };
        let duration_seconds = active.started_at.elapsed().as_secs_f64();
        if !duration_seconds.is_finite() || duration_seconds <= 0.0 {
            return;
        }
        let application = if active.application_name.is_some() {
            "present"
        } else {
            "unknown"
        };
        let duration_ms = (duration_seconds * 1_000.0).round() as u64;
        self.push_event(UsageEvent::VoiceSession {
            ended_at_unix_ms: unix_ms_now(),
            duration_seconds,
            application_name: active.application_name,
        });
        gatt_note(format!(
            "usage_stats action=voice_finish phase=completed terminal_result=passed duration_ms={duration_ms} application={application}"
        ));
    }

    fn push_event(&self, event: UsageEvent) {
        let mut queue = lock(&self.events);
        if queue.events.len() >= MAX_PENDING_USAGE_EVENTS {
            queue.events.pop_front();
            queue.dropped = queue.dropped.saturating_add(1);
        }
        queue.events.push_back(event);
    }
}

fn unix_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

impl Default for ConnectionSnapshot {
    fn default() -> Self {
        Self {
            phase: ConnectionPhase::Idle,
            battery_level: None,
            remote_name: None,
            remote_model: RemoteModel::Unknown,
            remote_token: None,
            capabilities: None,
            voice_state: VoiceSessionState::Idle,
            decoded_samples: 0,
            voice_audio_health: VoiceAudioHealth::Unknown,
            voice_audio_rate_hz: None,
            generation: 0,
            reconnect_attempt: 0,
            power_notifications_available: false,
            last_error: None,
            remote_absent: false,
        }
    }
}

#[derive(Clone)]
pub struct WindowsPlatform {
    usage: Arc<UsageCounters>,
    voice_hold_hotkey: Arc<Mutex<Option<send_input::KeyChord>>>,
    /// 用户在连接页选的语音输入工具：决定语音会话开始前把哪个输入法
    /// 切进当前会话（`ime::ensure_session_ime`）；Vokie / 其他工具不切。
    voice_input_tool: Arc<Mutex<Option<VoiceInputTool>>>,
    /// 语音增益（dB，0–24）：BLE 工作线程每批音频前读取，改动下一批即生效
    /// （对齐 Mac 逐帧读 `settings.gainDB` 的语义）。持久化由设置层负责。
    gain_db: Arc<Mutex<f32>>,
    /// 「选中工具后的一次性输入法对齐」：自身窗口在前台时不能切（TSF 会话切换曾致
    /// WebView2 整页重载，Bugs/2026-09-12），此时只布防；本应用窗口失去焦点后由
    /// `align_ime_after_tool_selection` 取走并执行一次（2026-10-03，Andy 要求消除
    /// "换工具后第一按必拉不起"的窗口期）。
    ime_align_pending: Arc<Mutex<Option<(VoiceInputTool, std::time::Instant)>>>,
    #[cfg(windows)]
    button_mapping: Arc<ButtonMappingRuntime>,
    /// 组合动作运行时（引擎 RunMacro 手势与 UI 测试入口共用）。
    macro_runtime: Arc<macro_runtime::MacroRuntime>,
    /// 组合动作执行器读取的聚焦档案镜像：与 `set_button_mappings` 同步
    /// （执行器不直接持有 `ButtonMappingRuntime`，避免引用环）。
    #[cfg(windows)]
    macro_focus_profiles:
        Arc<std::sync::RwLock<std::collections::BTreeMap<String, focus::AppFocusProfile>>>,
    raw_input_snapshot: Arc<Mutex<RawInputSnapshot>>,
    // 抑制器与门控句柄"持有即运行"：字段本身不被读取，随平台生命周期保活
    //（Drop 时停止钩子线程）。
    #[cfg(windows)]
    #[allow(dead_code)]
    voice_key_suppressor: Arc<key_suppressor::VoiceKeySuppressor>,
    #[cfg(windows)]
    #[allow(dead_code)]
    key_gate: Arc<key_gate::KeyGate>,
    #[cfg(windows)]
    runtime: Arc<ble::BleRuntime>,
    /// 「语音优先」：遥控器在线期间把 BLE HID 键鼠常驻在 15 ms（2026-11-24）。
    #[cfg(windows)]
    voice_priority: Arc<voice_priority::VoicePriorityRuntime>,
    #[cfg(windows)]
    audio: Arc<audio::AudioRuntime>,
    #[cfg(windows)]
    raw_input: Arc<raw_input_windows::RawInputRuntime>,
    /// RC003 三键传输桥接：把提权助手手里的按键边沿送进 `button_mapping` 引擎。
    ///
    /// 与 `key_gate` 同样是"持有即运行"：`Rc003Bridge::drop` 会停止监听并删除描述文件，
    /// 因此它必须随平台生命周期保活。诊断见 [`Self::rc003_bridge_snapshot`]。
    #[cfg(windows)]
    rc003_bridge: Arc<rc003_bridge::Rc003Bridge>,
    #[cfg(windows)]
    enhanced_capture_enabled: Arc<AtomicBool>,
    /// 「三键默认开启」（2026-12-05）：ETW 三键的意图，与「全按键支持」开关解耦。
    #[cfg(windows)]
    three_key_capture_enabled: Arc<AtomicBool>,
    /// Phase 3：ETW 管线依赖（环境门禁启动一次；生产门控经
    /// [`Self::start_rc003_etw_production`] 延迟启动一次）。
    #[cfg(windows)]
    etw_pipeline: Arc<rc003_etw_pipeline::PipelineDeps>,
    #[cfg(windows)]
    etw_production_started: Arc<AtomicBool>,
    #[cfg(windows)]
    send_input: Arc<send_input_windows::SendInputRuntime>,
    /// 手机触控板指针：SendInput 相对移动、左键成对释放与光标光圈。
    #[cfg(windows)]
    pointer: Arc<phone_pointer::PhonePointerRuntime>,
    /// 回眸文字捕获（默认关闭；状态机跨平台可单测，UIA 后端仅 Windows）。
    transcript_capture: Arc<transcript_capture::TranscriptCaptureRuntime>,
}

impl fmt::Debug for WindowsPlatform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WindowsPlatform")
            .field("connection", &self.connection_snapshot())
            .field("audio", &self.audio_snapshot())
            .finish()
    }
}

/// 非必须注入器（非 Windows 主机）：注入请求直接失败，保持"不伪造能力"边界。
#[cfg(not(windows))]
#[derive(Debug)]
struct UnsupportedInjector;

#[cfg(not(windows))]
impl MappingInjector for UnsupportedInjector {
    fn tap(&self, _chord: &send_input::KeyChord) -> Result<(), String> {
        Err("SendInput 仅在 Windows 上可用".to_owned())
    }

    fn focus_frontmost(&self) -> Result<(), String> {
        Err("聚焦输入框仅在 Windows 上可用".to_owned())
    }

    fn launch_app_and_focus(
        &self,
        _target: &str,
        _profile: Option<&crate::focus::AppFocusProfile>,
    ) -> Result<(), String> {
        Err("打开应用仅在 Windows 上可用".to_owned())
    }

    fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String> {
        Err("学习输入框仅在 Windows 上可用".to_owned())
    }

    fn learn_focus_point(&self, _target: &str) -> Result<crate::focus::RecordedPoint, String> {
        Err("记录点击位置仅在 Windows 上可用".to_owned())
    }
}

impl Default for WindowsPlatform {
    fn default() -> Self {
        let usage = Arc::new(UsageCounters::default());
        let voice_hold_hotkey = Arc::new(Mutex::new(None));
        let voice_input_tool = Arc::new(Mutex::new(None));
        let gain_db = Arc::new(Mutex::new(0.0));
        let ime_align_pending = Arc::new(Mutex::new(None));
        #[cfg(windows)]
        let raw_input_snapshot = Arc::new(Mutex::new(RawInputSnapshot::default()));
        #[cfg(windows)]
        {
            // 后台节流豁免（2026-09-05 根因修复）：后台驻留被 Windows 节流
            // 会让吞键归因变慢（F5 泄漏→和弦被拒）与链路 3 秒级劣化；
            // 幂等、尽力而为，失败不阻断启动。
            let _ = power::disable_background_power_throttling();
            let audio = Arc::new(audio::AudioRuntime::new());
            let send_input = Arc::new(send_input_windows::SendInputRuntime::new());
            let pointer = phone_pointer::PhonePointerRuntime::new();
            let injector: Arc<dyn MappingInjector> = Arc::new(
                button_mapping::SendInputInjector::new(Arc::clone(&send_input)),
            );
            // 组合动作执行器：聚焦档案经共享镜像读取（由 set_button_mappings 同步），
            // 平台步骤实现走真实 SendInput / 应用启动 / UIA 聚焦 / 受限 URL 打开。
            let macro_focus_profiles =
                Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new()));
            let macro_source: Arc<dyn macro_runtime::MacroStepperSource> = Arc::new(
                macro_runtime::WindowsMacroStepperSource::new(Arc::clone(&injector), {
                    let profiles = Arc::clone(&macro_focus_profiles);
                    Arc::new(move |target: &str| {
                        let profiles = profiles
                            .read()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        crate::button_mapping::focus_profile_for_target(&profiles, target)
                    })
                }),
            );
            let macro_runtime = Arc::new(macro_runtime::MacroRuntime::new(macro_source));
            let button_mapping = Arc::new(ButtonMappingRuntime::new(
                injector,
                Arc::clone(&usage),
                Arc::clone(&raw_input_snapshot),
                Arc::clone(&macro_runtime),
            ));
            // 语音键 F5 抑制器与 BLE 工作线程通过模块级静态状态协作，
            // 这里只负责随平台生命周期启动/停止。
            let voice_key_suppressor = Arc::new(key_suppressor::VoiceKeySuppressor::start());
            // 按键映射门控钩子：随平台启动常驻，未配置映射时对所有键透传。
            let key_gate = Arc::new(key_gate::KeyGate::start());
            let transcript_capture = Arc::new(transcript_capture::TranscriptCaptureRuntime::new(
                Arc::new(transcript_capture_windows::WindowsSnapshotProvider::default()),
                transcript_capture::CaptureTimings::default(),
            ));
            // 设备级虚拟键盘（机器级 broker）。手机语音与实体遥控器语音共用同一
            // 中继宿主；未安装服务（无 token）时为 None，实体语音按 §5.11 留在
            // 旧路径或明确不可用。
            let virtual_hid = phone_hid::PhoneRelayHost::shared()
                .map(|host| host as Arc<dyn phone_voice::VirtualHidTrigger>);
            let runtime = Arc::new(ble::BleRuntime::new(
                Arc::clone(&audio),
                Arc::clone(&usage),
                Arc::clone(&send_input),
                Arc::clone(&voice_hold_hotkey),
                Arc::clone(&voice_input_tool),
                Arc::clone(&gain_db),
                Arc::clone(&transcript_capture),
                virtual_hid,
            ));
            let voice_priority = Arc::new(voice_priority::VoicePriorityRuntime::new(
                runtime.state_handle(),
            ));
            let raw_input = Arc::new(raw_input_windows::RawInputRuntime::new(
                Arc::clone(&raw_input_snapshot),
                button_mapping.sender(),
            ));
            // RC003 三键传输桥接（捕获链第 ② 段）：主程序监听随机端口并写出描述文件，
            // 提权助手读取后回连。没有这一段，RC003 的三键只会被"清空"（Windows 侧
            // 零事件），边沿永远送不进映射引擎 —— 表现为"能配置但按下去没反应"。
            let rc003_bridge = rc003_bridge::Rc003Bridge::start(button_mapping.sender());
            let enhanced_capture_enabled = Arc::new(AtomicBool::new(false));
            // 「三键默认开启」（2026-12-05）：ETW 三键的意图与「全按键支持」开关
            // 解耦——安装授权即开启（默认 true）；开关只管 Helper 报告层。
            let three_key_capture_enabled = Arc::new(AtomicBool::new(true));
            // 语音来源交接协调（§5.11）：broker 就绪/失效时在会话边界切换
            // 报告层合成目标，绝不在按住会话中切走。
            spawn_voice_broker_handoff(
                runtime.state_handle(),
                Arc::clone(&rc003_bridge),
                Arc::clone(&voice_hold_hotkey),
                Arc::clone(&voice_input_tool),
                Arc::clone(&enhanced_capture_enabled),
            );
            // RC003 三键 ETW 管线（Phase 2，开发/验证门禁 SAYALL_RC003_ETW=1；
            // 未设置时完全不启动，行为与现状一致）。owner 交接见 §5.10。
            // 发现证据由 Ready 后的 gatt_refresh 产生（ble.rs）。
            // Phase 3（2026-12-05）：意图/授权/注册表三分后，生产门控在 setup
            // 里经 `start_rc003_etw_production` 延迟启动（见 src-tauri）。
            //
            // 绑定窗口补偿（2026-12-05）：开机时 BLE 可能先于采集器就绪，
            // Discovery 落在中继附着之前。中继 attach 后给在途发现 3 秒宽限；
            // 仍未绑定且语音空闲才重建一次链路（不打断刚建立的绑定——
            // 早前立即补偿曾把 in-flight 绑定打断，真机门禁定位）。
            let etw_bound = Arc::new(AtomicBool::new(false));
            let attach_rediscover_runtime = Arc::clone(&runtime);
            let attach_bound = Arc::clone(&etw_bound);
            let etw_on_attach: crate::bthport_etw_relay::AttachNotify = Arc::new(move || {
                let runtime = Arc::clone(&attach_rediscover_runtime);
                let bound = Arc::clone(&attach_bound);
                let _ = std::thread::Builder::new()
                    .name("etw-attach-rebind".to_owned())
                    .spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(3));
                        if !bound.load(Ordering::Relaxed) {
                            ble::gatt_note(
                                "three_key_etw attach=unbound action=rediscover".to_owned(),
                            );
                            runtime.rediscover_now();
                        }
                    });
            });
            let etw_pipeline = Arc::new(rc003_etw_pipeline::PipelineDeps {
                // 2026-12-05：三键意图独立于「全按键支持」开关（默认开启）。
                intent: Arc::clone(&three_key_capture_enabled),
                bridge: Arc::clone(&rc003_bridge),
                engine: button_mapping.sender(),
                ble_state: runtime.state_handle(),
                bound: etw_bound,
                raw_input_snapshot: Arc::clone(&raw_input_snapshot),
                on_attach: Some(etw_on_attach),
            });
            rc003_etw_pipeline::spawn_from_env(&etw_pipeline);
            // 生产意图通道：本进程持有按 PID 命名的意图管道，采集器校验属主
            //（relay.allow 路径 + SHA-256）后才保持 D2 改绑；进程退出即恢复。
            // v1 常开（无用户开关）；管道只在采集器可用时才产生实际改绑。
            if crate::d2_binding::clear_legacy_intent_file() {
                ble::gatt_note("d2_intent legacy_file=removed".to_owned());
            }
            match crate::d2_binding::start_intent_server() {
                Ok(()) => ble::gatt_note("d2_intent channel=pipe result=ok".to_owned()),
                Err(reason) => {
                    ble::gatt_note(format!("d2_intent channel=pipe result=err reason={reason}"));
                }
            }
            // 遥控器 HID 活动通知接线（断连时遥控器醒来按键 → 立即重连）。
            let wake_runtime = Arc::clone(&runtime);
            key_suppressor::set_remote_hid_activity_notify(Box::new(move || {
                wake_runtime.wake_reconnect();
            }));
            // 遥控器 HID 接口重新出现接线（PnP `GIDC_ARRIVAL` → 立即重连）。
            // 与上面按键触发同源同理，但更早：设备一上线就重试，不必等
            // 用户先按一下，也不必等退避到期。
            let arrived_runtime = Arc::clone(&runtime);
            raw_input_windows::set_device_arrived_notify(Box::new(move || {
                arrived_runtime.notify_remote_device_arrived();
            }));
            Self {
                usage,
                voice_hold_hotkey,
                voice_input_tool,
                gain_db,
                ime_align_pending,
                button_mapping,
                macro_runtime,
                macro_focus_profiles,
                raw_input_snapshot,
                voice_key_suppressor,
                key_gate,
                runtime,
                voice_priority,
                audio,
                raw_input,
                rc003_bridge,
                enhanced_capture_enabled,
                three_key_capture_enabled,
                etw_pipeline,
                etw_production_started: Arc::new(AtomicBool::new(false)),
                send_input,
                pointer,
                transcript_capture,
            }
        }

        #[cfg(not(windows))]
        {
            let mut initial = raw_input_snapshot.lock().unwrap();
            initial.phase = RawInputPhase::Unsupported;
            drop(initial);
            let macro_runtime = Arc::new(macro_runtime::MacroRuntime::new(Arc::new(
                macro_runtime::UnsupportedStepperSource,
            )));
            let button_mapping = Arc::new(ButtonMappingRuntime::new(
                Arc::new(UnsupportedInjector),
                Arc::clone(&usage),
                Arc::clone(&raw_input_snapshot),
                Arc::clone(&macro_runtime),
            ));
            let transcript_capture = Arc::new(transcript_capture::TranscriptCaptureRuntime::new(
                Arc::new(transcript_capture::UnsupportedSnapshotProvider),
                transcript_capture::CaptureTimings::default(),
            ));
            Self {
                usage,
                voice_hold_hotkey,
                voice_input_tool,
                gain_db,
                ime_align_pending,
                button_mapping,
                macro_runtime,
                raw_input_snapshot,
                transcript_capture,
            }
        }
    }
}

/// 串行化增强捕获策略的“读开关/暂停状态 → 计算 → 下发”。
///
/// 覆盖两类状态：
/// - 语音键合成：快捷键/工具保存线程可能先读到 `enabled=true`，关闭或暂停
///   线程随后写入 `None`，保存线程再把旧的 `Some` 写回去；
/// - 捕获目标：映射保存线程可能读到旧 `enabled`，在关闭写入空目标之后又把
///   目标集写回去。
///
/// 两者窗口都很小，但前者会重新制造“开关关闭后报告层仍改写语音键”的
/// 2026-12-03 Bug，后者会让关闭后三键仍被报告层接管。
static ENHANCED_CAPTURE_POLICY_LOCK: Mutex<()> = Mutex::new(());

/// 全按键支持开关的平台侧**完整**语义（唯一实现）：
///
/// 1. `enhanced_capture_enabled` 原子量 store——`set_button_mappings` 推送目标集时
///    读它，任何后续映射保存都必须沿用当前开关意图；
/// 2. `set_capture_targets` 把目标集下发给报告层：**三键恒在内**（返回/音量±，
///    恒接管的理由见 `rc003_bridge::ALWAYS_CAPTURED_BUTTONS`）∪ 已启用映射的按键。
///    漏掉这一步就是 2026-09-28 真机回归（见
///    `WindowsPlatform::set_enhanced_capture_enabled` 文档）。
/// 3. 语音键报告层合成与开关**同生共死**：关闭或录入暂停时必须下发 `S -`。
///    只清捕获目标是不够的——助手带 `--follow-app`，应用快速重启时旧实例会
///    继续存活并保留合成配置，豆包在“开关关闭”状态下仍能收到右 Alt
///    （2026-12-03 现场，见 `Bugs/2026-12-03-switch-off-residual-voice-synth.md`）。
///
/// **刻意不翻 `mappings.enabled`**（2026-09-28 第二次真机回归的修复）：那是按键
/// 映射功能自己的总开关（UI「总开关」，保存路径恒 true），驱动映射引擎注入、
/// `mapped_mask()`、key_gate 吞键配置与 Home/TV「遥控器优先」常驻抑制。全按键
/// 支持开关只选择捕获通道——报告层增强 vs 原有 Raw Input + 键盘门控兜底；翻转
/// 它会把关闭态的原有逻辑一并拆掉：`mapped_mask()` 归零 → PERSISTENT_MASK 归零
/// → 遥控器 TV 键原生 VK_OEM_3 不再被吞、直接漏成 `·` 字符，与「关闭 = 回到
/// 原有逻辑」的语义相反。
///
/// 独立成自由函数是为了离线单测：真实 `WindowsPlatform` 会写 `%LOCALAPPDATA%`
/// 桥接描述文件并启动 WASAPI/钩子线程，不能进单测；本函数可在测试里用
/// `Rc003Bridge::start_in` + 测试注入器驱动完整链路。
#[cfg(windows)]
pub(crate) fn apply_enhanced_capture_state(
    enhanced_capture_enabled: &AtomicBool,
    button_mapping: &ButtonMappingRuntime,
    rc003_bridge: &rc003_bridge::Rc003Bridge,
    voice_hold_hotkey: &Mutex<Option<send_input::KeyChord>>,
    voice_input_tool: &Mutex<Option<VoiceInputTool>>,
    enabled: bool,
) {
    // 开关写入与合成写入必须作为一个整体，防止并发保存路径用旧读值覆盖。
    let _policy = lock(&ENHANCED_CAPTURE_POLICY_LOCK);
    enhanced_capture_enabled.store(enabled, Ordering::Relaxed);
    let suspended = SHORTCUT_CAPTURE_SUSPENDED.load(Ordering::Relaxed);
    let effective = effective_enhanced_capture(enabled, suspended);
    // 关闭态先关合成、再清目标：避免“目标已清、合成还生效”的短窗口。
    if !effective {
        rc003_bridge.set_voice_synth(None);
    }
    rc003_bridge.set_capture_targets(
        effective,
        if effective {
            button_mapping.mappings().capture_replace_mask()
        } else {
            0
        },
    );
    let hotkey = (*lock(voice_hold_hotkey)).clone();
    let tool = *lock(voice_input_tool);
    let target = desired_voice_synth(hotkey, tool, enabled, suspended);
    rc003_bridge.set_voice_synth(target);
    crate::ble::gatt_note(format!(
        "enhanced_capture event=voice_synth_policy enabled={enabled} suspended={suspended} tool={} target={}",
        ime::tool_label(tool),
        target
            .map(|usage| format!("0x{usage:04X}"))
            .unwrap_or_else(|| "off".to_owned())
    ));
}

/// 快捷键录入会话期间临时暂停增强捕获（报告层清键）。
///
/// 录入时用户在前台配置快捷键，遥控器并不参与；此时必须让内置键盘/外接键盘的
/// 所有按键原样到达低级键盘钩子。否则增强捕获 agent 可能把同一 `WUDFHost` 里
/// 笔记本键盘的 Enter / 方向 / Home / 音量等目标 usage 当成遥控器按键清掉
/// （2026-11-15 现场：内置键盘录入无反应，外接键盘正常，重启后复发）。
static SHORTCUT_CAPTURE_SUSPENDED: AtomicBool = AtomicBool::new(false);

/// 增强捕获实际是否应向报告层下发清键目标：用户开着、且不在快捷键录入期间。
fn effective_enhanced_capture(enabled: bool, suspended: bool) -> bool {
    enabled && !suspended
}

/// 按当前工具与开关状态决定报告层语音键合成目标。
///
/// Typeless 需要两次独立点按（开始与结束都用 Right Alt，用户先把 Typeless
/// “语音输入”改为 Right Alt）；报告层单键合成只能表达“按住”，无法表达两次
/// 点按，因此选中 Typeless 时必须关闭合成，改走 SendInput 两次点按。
///
/// 2026-12-03：开关关闭或快捷键录入暂停时一律返回 `None`。合成目标不能只由
/// 快捷键/工具决定——否则助手残留时，关闭态仍会改写语音键（见
/// `Bugs/2026-12-03-switch-off-residual-voice-synth.md`）。
#[cfg(windows)]
fn desired_voice_synth(
    hotkey: Option<send_input::KeyChord>,
    tool: Option<VoiceInputTool>,
    enhanced_capture_enabled: bool,
    shortcut_capture_suspended: bool,
) -> Option<u16> {
    if !enhanced_capture_enabled || shortcut_capture_suspended {
        return None;
    }
    if matches!(tool, Some(VoiceInputTool::Typeless)) {
        return None;
    }
    hotkey.and_then(|chord| rc003_bridge::voice_synth_target(&chord))
}

/// 语音来源交接协调（§5.11，1B）：broker 就绪后旧报告层合成继续负责**当前**
/// 按住会话，只在会话结束后的空闲窗口切到 broker；broker 失效时同样在空闲
/// 窗口恢复旧合成（若仍获授权）。切换动作就是改写合成目标——目标 `None` =
/// broker 拥有实体语音（助手停止改写），恢复 `Some` = legacy 接管。
///
/// 每拍比对「已下发的合成意图」（`key_gate::voice_synth_intended`）与当前应有
/// 目标，不一致才落一行 `voice_owner_handoff` 并下发——这样既能响应服务
/// 上线/掉线，也能在启动恢复设置（先按 legacy 下发）后补做交接。
#[cfg(windows)]
fn spawn_voice_broker_handoff(
    state: Arc<Mutex<ConnectionSnapshot>>,
    rc003_bridge: Arc<rc003_bridge::Rc003Bridge>,
    voice_hold_hotkey: Arc<Mutex<Option<send_input::KeyChord>>>,
    voice_input_tool: Arc<Mutex<Option<VoiceInputTool>>>,
    enhanced_capture_enabled: Arc<AtomicBool>,
) {
    let _ = std::thread::Builder::new()
        .name("voice-broker-handoff".to_owned())
        .spawn(move || {
            const TICK: std::time::Duration = std::time::Duration::from_secs(3);
            loop {
                std::thread::sleep(TICK);
                // 只在空闲窗口切换：按住中的会话必须由原 owner 收尾（§5.11）。
                if lock(&state).voice_state != VoiceSessionState::Idle {
                    continue;
                }
                let broker_ready =
                    phone_hid::PhoneRelayHost::shared().is_some_and(|host| host.ready());
                let _policy = lock(&ENHANCED_CAPTURE_POLICY_LOCK);
                let hotkey = lock(&voice_hold_hotkey).clone();
                let tool = *lock(&voice_input_tool);
                let desired = desired_voice_synth(
                    hotkey.clone(),
                    tool,
                    enhanced_capture_enabled.load(Ordering::Relaxed),
                    SHORTCUT_CAPTURE_SUSPENDED.load(Ordering::Relaxed),
                );
                // 交接只覆盖 1B 范围（豆包 + 单 Alt）；其他工具的合成目标维持
                // 既有策略（1C 再逐工具迁移）。
                let broker_owns =
                    broker_ready && ble::doubao_device_alt_usage(tool, hotkey.as_ref()).is_some();
                let target = if broker_owns { None } else { desired };
                if crate::key_gate::voice_synth_intended() == target.is_some() {
                    continue;
                }
                rc003_bridge.set_voice_synth(target);
                ble::gatt_note(format!(
                    "voice_owner_handoff owner={} broker_ready={} tool={} target={} reason={}",
                    if broker_owns { "broker" } else { "legacy" },
                    broker_ready,
                    ime::tool_label(tool),
                    target
                        .map(|usage| format!("0x{usage:04X}"))
                        .unwrap_or_else(|| "off".to_owned()),
                    if broker_ready {
                        "broker_ready"
                    } else {
                        "broker_unavailable"
                    }
                ));
            }
        });
}

/// 快捷键录入暂停的平台侧完整语义（可离线单测）。
///
/// 与 [`apply_enhanced_capture_state`] 同一个理由：真实 `WindowsPlatform` 会写
/// `%LOCALAPPDATA%` 描述文件并启动钩子/WASAPI/原始输入线程，不能进单测。本函数
/// 接收同样的部件，测试可用 `Rc003Bridge::start_in` + 测试注入器验证**真实**
/// 目标集与语音合成状态的变化，而不是只断言纯函数或源码文本。
///
/// 暂停时先关语音合成再清目标：F5 的报告层合成也必须停，否则录入 F5 时 agent
/// 会把它替换成右 Alt，前端只看到修饰键、永远等不到主键。恢复时按当时保存的
/// 「按住说话快捷键」重新下发，避免覆盖用户在录入期间改的设置。
#[cfg(windows)]
pub(crate) fn apply_shortcut_capture_suspension(
    suspended: bool,
    enhanced_capture_enabled: &AtomicBool,
    button_mapping: &ButtonMappingRuntime,
    rc003_bridge: &rc003_bridge::Rc003Bridge,
    voice_hold_hotkey: &Mutex<Option<send_input::KeyChord>>,
    voice_input_tool: &Mutex<Option<VoiceInputTool>>,
) {
    let _policy = lock(&ENHANCED_CAPTURE_POLICY_LOCK);
    SHORTCUT_CAPTURE_SUSPENDED.store(suspended, Ordering::Relaxed);
    if suspended {
        rc003_bridge.set_voice_synth(None);
    }
    let enabled = enhanced_capture_enabled.load(Ordering::Relaxed);
    let effective = effective_enhanced_capture(enabled, suspended);
    rc003_bridge.set_capture_targets(
        effective,
        if effective {
            button_mapping.mappings().capture_replace_mask()
        } else {
            0
        },
    );
    // 暂停时这一步也必须是 `None`（`desired_voice_synth` 内部保证）；恢复时
    // 只有开关仍为开才重新下发合成，避免关闭态被一次录入动作重新点亮。
    let hotkey = (*lock(voice_hold_hotkey)).clone();
    let tool = *lock(voice_input_tool);
    rc003_bridge.set_voice_synth(desired_voice_synth(hotkey, tool, enabled, suspended));
    crate::ble::gatt_note(format!(
        "shortcut_capture_suspend phase=requested terminal_result=pending suspended={suspended} enhanced_capture_enabled={enabled} effective={effective}"
    ));
}

/// 弹系统授权窗口前是否应该补发合成修饰键抬起（纯判定，单测覆盖）。
///
/// 为什么必须赶在授权窗口之前（2026-11-26 客户反馈）：UAC 一旦前台，普通
/// 权限进程的 `SendInput` 会被 UIPI 丢弃，届时再补发已经晚了；而修饰键
/// 处于按下态时，授权窗口里的账号密码输入会被当成组合键——用户看到的就是
/// "无法输入账号密码"。
///
/// `synth_intended` = 报告层合成已生效，或当前「按住说话快捷键」本来就会
/// 走报告层合成（单键 Alt）。后者覆盖"应用刚启动、助手还没 ACK"的窗口。
/// `voice_idle` 保证不打断正在进行的语音会话。
pub fn should_release_synth_before_elevation(
    synth_intended: bool,
    voice_idle: bool,
    key_down: bool,
) -> bool {
    synth_intended && voice_idle && key_down
}

#[cfg(test)]
mod synth_preflight_tests {
    use super::should_release_synth_before_elevation;

    #[test]
    fn releases_only_when_synth_is_intended_idle_and_key_down() {
        assert!(should_release_synth_before_elevation(true, true, true));
        assert!(!should_release_synth_before_elevation(false, true, true));
        assert!(!should_release_synth_before_elevation(true, false, true));
        assert!(!should_release_synth_before_elevation(true, true, false));
    }
}

/// 运行时快照单次耗时的慢调用阈值（2026-11-25）。
///
/// 前端语音测试每 200 ms 轮询一次 `get_runtime_snapshot`；主线程被阻塞时
/// 日志里只能看到"轮询停了"，无法定位卡在哪个子系统。超过本阈值就落一行
/// `runtime_snapshot terminal_result=slow`，带每段耗时。
#[cfg(windows)]
const SLOW_RUNTIME_SNAPSHOT_MS: u128 = 1_000;

/// 慢快照日志（纯函数，单测覆盖）：低于阈值返回 None；达到阈值给出各段耗时。
#[cfg(windows)]
fn slow_runtime_snapshot_note(
    total_ms: u128,
    connection_ms: u128,
    audio_ms: u128,
    raw_input_ms: u128,
    send_input_ms: u128,
    button_mapping_ms: u128,
    voice_priority_ms: u128,
) -> Option<String> {
    (total_ms >= SLOW_RUNTIME_SNAPSHOT_MS).then(|| {
        format!(
            "runtime_snapshot phase=completed terminal_result=slow elapsed_ms={total_ms} \
             connection_ms={connection_ms} audio_ms={audio_ms} raw_input_ms={raw_input_ms} \
             send_input_ms={send_input_ms} button_mapping_ms={button_mapping_ms} \
             voice_priority_ms={voice_priority_ms}"
        )
    })
}

impl WindowsPlatform {
    pub fn usage_counters(&self) -> Arc<UsageCounters> {
        Arc::clone(&self.usage)
    }

    /// RC003 三键传输桥接的诊断快照：阶段、端口、助手进程号与投递计数。
    ///
    /// 是用来回答"三键还是按不动，到底卡在哪一段"的入口：`phase=listening`
    /// 说明主程序已就绪、在等助手；`phase=connected` 且 `edges_applied` 增长
    /// 才说明第 ② 段真的通了。
    ///
    /// **刻意做成跨平台**：非 Windows 恒返回 `Default`（即 `phase=stopped`），
    /// 这样上层（Tauri 命令）不必自己写 cfg 分支，也不会因为平台差异
    /// 出现"某个平台上这个命令不存在"的裂缝。
    pub fn rc003_bridge_snapshot(&self) -> rc003_bridge::BridgeSnapshot {
        #[cfg(windows)]
        {
            self.rc003_bridge.snapshot()
        }
        #[cfg(not(windows))]
        {
            rc003_bridge::BridgeSnapshot::default()
        }
    }

    /// 当前「语音优先」运行状态；非 Windows 恒为 Off。该能力在遥控器在线期间自动生效，
    /// 没有用户开关。
    pub fn voice_priority_snapshot(&self) -> VoicePrioritySnapshot {
        #[cfg(windows)]
        {
            self.voice_priority.snapshot()
        }
        #[cfg(not(windows))]
        {
            VoicePrioritySnapshot::default()
        }
    }

    /// 退出前的优雅关闭（2026-09-16）：关闭 BLE 会话并**在有界时间内等待其完成**
    /// （`ble_session_cleanup` 落盘）后才返回。
    ///
    /// 必须在 `app.exit()` / 进程结束**之前**调用：Tauri v2 的 `run()` 收尾是
    /// `std::process::exit`，不执行析构，因此 `BleRuntime::drop` 的清理不会发生
    /// （见 `graceful_exit` 模块头部的证据）。
    #[cfg(windows)]
    pub fn shutdown_ble_for_exit(&self, timeout: std::time::Duration) -> Result<(), PlatformError> {
        // 手机触控板可能正按着左键：退出路径不执行析构，必须在这里显式释放并收回光圈。
        self.pointer.shutdown();
        // 退出前先抬起可能仍按着的合成修饰键：助手会随应用退出（`--follow-app`），
        // 报告层解除钩子后没有任何通道还能改写 HID 报告（2026-11-26）。
        self.release_stuck_synth_before_capture_stop();
        // 先恢复被「语音优先」改过的键鼠参数，再关闭 BLE 会话；两步各自有界。
        // 恢复最多等 800 ms；即使工作线程正忙，进程退出关闭句柄也会让 HID 栈
        // 回到默认参数（2026-11-22 实测），不占用 BLE 清理的预算。
        let restore_timeout = std::time::Duration::from_millis(800).min(timeout);
        let restore_started = std::time::Instant::now();
        if let Err(error) = self.voice_priority.shutdown_blocking(restore_timeout) {
            gatt_note(format!(
                "voice_priority action=shutdown phase=completed terminal_result=failed reason={error}"
            ));
        }
        let ble_timeout = timeout.saturating_sub(restore_started.elapsed());
        self.runtime.shutdown_blocking(ble_timeout)
    }

    #[cfg(not(windows))]
    pub fn shutdown_ble_for_exit(
        &self,
        _timeout: std::time::Duration,
    ) -> Result<(), PlatformError> {
        Ok(())
    }

    /// 退出前同步释放应用切换器（Alt+Tab）会话，等引擎确认 Alt 已释放。
    ///
    /// 必须排在 BLE 收尾之前：`std::process::exit` 不执行析构，只有显式调用
    /// 才能保证不把按住的 Alt 留在系统键态。无活动会话时立即返回 true。
    #[cfg(windows)]
    pub fn release_app_switcher_for_exit(&self, timeout: std::time::Duration) -> bool {
        self.button_mapping.release_app_switcher_for_exit(timeout)
    }

    #[cfg(not(windows))]
    pub fn release_app_switcher_for_exit(&self, _timeout: std::time::Duration) -> bool {
        true
    }

    pub fn test_scroll(
        &self,
        direction: send_input::ScrollDirection,
        steps: u16,
    ) -> Result<send_input::SendInputSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.send_input.scroll(direction, steps)
        }
        #[cfg(not(windows))]
        {
            let _ = (direction, steps);
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn test_mouse_action(
        &self,
        action: send_input::ButtonAction,
    ) -> Result<send_input::SendInputSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            match action {
                send_input::ButtonAction::MouseClick { kind } => self.send_input.mouse_click(kind),
                send_input::ButtonAction::MouseMove {
                    direction,
                    distance,
                } => self.send_input.mouse_move(direction, distance),
                _ => Err(PlatformError::SendInput("unsupported mouse action".into())),
            }
        }
        #[cfg(not(windows))]
        {
            let _ = action;
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn voice_hold_hotkey(&self) -> Option<send_input::KeyChord> {
        lock(&self.voice_hold_hotkey).clone()
    }

    /// 更新「按住说话快捷键」，并联动语音键报告层合成配置（2026-09-29 产品化：
    /// **单一事实源 = 这个设置**，helper 不再有独立的快捷键配置）。
    ///
    /// 联动规则（判据都能失败、都能从日志定位）：
    /// * 和弦恰为**单键**且该键的 HID usage 在已实测合成白名单
    ///   （[`VOICE_SYNTHABLE_USAGES`]）内 → 桥下发 `S <usage>`，助手在报告层
    ///   把语音键（F5 usage）替换为该键；BLE 层的 SendInput 注入路径随
    ///   `voice_synth_active` 门禁自动停用。
    /// * 和弦（≥2 键）、无 usage 的键、或白名单外的单键 → **不下发**合成，
    ///   BLE 层继续走既有 SendInput 注入路径（和弦无法用单报告槽表达；
    ///   白名单外的 usage 未逐键实测，替换可能产出意外 VK——见探针
    ///   wudf_ioctl_synth.py 的方法论约束）。
    /// * `None`（快捷键清空）→ 下发 `S -` 关闭合成。
    ///
    /// 2026-12-03：开关关闭或录入暂停时，`desired_voice_synth` 一律返回
    /// `None`——改快捷键不能把关闭态的报告层合成重新点亮。
    pub fn set_voice_hold_hotkey(&self, hotkey: Option<send_input::KeyChord>) {
        // 诊断时间基线（2026-10-09）：按下时"距快捷键（合成目标）变更多久"进
        // `voice_attempt`；任何一次 set 都算（含清空与启动时的配置装载）。
        ime::note_hotkey_change();
        *lock(&self.voice_hold_hotkey) = hotkey.clone();
        #[cfg(windows)]
        {
            // 与关闭/暂停共用同一把策略锁：读开关状态与写合成必须原子。
            let _policy = lock(&ENHANCED_CAPTURE_POLICY_LOCK);
            let tool = *lock(&self.voice_input_tool);
            let synth_to = desired_voice_synth(
                hotkey,
                tool,
                self.enhanced_capture_enabled.load(Ordering::Relaxed),
                SHORTCUT_CAPTURE_SUSPENDED.load(Ordering::Relaxed),
            );
            self.rc003_bridge.set_voice_synth(synth_to);
        }
    }

    /// 弹系统授权窗口前的合成键清理（Windows）。
    ///
    /// 返回 `false` 只表示「报告层合成的 Alt 在补发后仍按着」——这种状态会让
    /// UAC 窗口无法输入账号密码，调用方应中止本次提权并提示用户。物理键按住
    /// 或其它通道残留只记录、不阻断（`synth_active=false` 时恒返回 `true`）。
    ///
    /// 必须在 `ShellExecuteExW(runas)` **之前**调用：提权窗口前台时
    /// `SendInput` 会被 UIPI 丢弃，事后补发无效。
    #[cfg(windows)]
    pub fn release_stuck_synth_before_elevation(&self) -> bool {
        self.release_stuck_synth("enable_capture", true)
    }

    #[cfg(not(windows))]
    pub fn release_stuck_synth_before_elevation(&self) -> bool {
        true
    }

    /// 关闭「全按键支持」前的合成键清理（Windows）。
    ///
    /// 关闭会先让助手解除报告层钩子，之后没有任何东西还能改写 HID 报告；
    /// 若此时合成键仍按下，它就会永久留在 OS 键态。这里不要求会话空闲
    /// （关闭是显式停止，正在进行的会话马上也会被结束）。
    #[cfg(windows)]
    pub fn release_stuck_synth_before_capture_stop(&self) {
        let _ = self.release_stuck_synth("disable_capture", false);
    }

    #[cfg(not(windows))]
    pub fn release_stuck_synth_before_capture_stop(&self) {}

    /// 启动清理遗留助手前的合成键清理（Windows）。
    ///
    /// 与关闭路径相同，但触发点是应用启动时的 `reap_residual_helper`；
    /// 日志用独立 `trigger=startup_reap`，避免与用户关闭动作混淆。
    #[cfg(windows)]
    pub fn release_stuck_synth_before_startup_reap(&self) {
        let _ = self.release_stuck_synth("startup_reap", false);
    }

    #[cfg(not(windows))]
    pub fn release_stuck_synth_before_startup_reap(&self) {}

    #[cfg(windows)]
    fn release_stuck_synth(&self, trigger: &str, require_idle: bool) -> bool {
        let synth_active = rc003_bridge::Rc003Bridge::voice_synth_active();
        let synth_intended = synth_active
            || self
                .voice_hold_hotkey()
                .is_some_and(|chord| rc003_bridge::voice_synth_target(&chord).is_some());
        let voice_idle = matches!(
            self.connection_snapshot().voice_state,
            VoiceSessionState::Idle
        );
        let right_before = send_input_windows::right_alt_down();
        let left_before = send_input_windows::left_alt_down();
        let allowed = |key_down: bool| {
            if require_idle {
                should_release_synth_before_elevation(synth_intended, voice_idle, key_down)
            } else {
                synth_intended && key_down
            }
        };
        let mut released = false;
        for (key, key_down) in [
            (send_input::KeyCode::RightAlt, right_before),
            (send_input::KeyCode::LeftAlt, left_before),
        ] {
            if !allowed(key_down) {
                continue;
            }
            released = true;
            let _ = self
                .send_input
                .release(&send_input::KeyChord { keys: vec![key] });
        }
        let right_after = send_input_windows::right_alt_down();
        let left_after = send_input_windows::left_alt_down();
        // 只有「我们自己合成的键还按着」才算不安全：物理按住（合成未生效）
        // 属于用户操作，不阻断授权。
        let safe = !(synth_active && (right_after || left_after));
        gatt_note(format!(
            "voice_synth_preflight trigger={trigger} require_idle={require_idle} synth_active={synth_active} synth_intended={synth_intended} voice_idle={voice_idle} down_before=right:{right_before},left:{left_before} released={released} down_after=right:{right_after},left:{left_after} terminal_result={}",
            if safe { "passed" } else { "failed" }
        ));
        safe
    }

    /// 启动/迁移恢复「你在用的输入工具」：只恢复按下语音键时的兜底切换目标，
    /// **不做选中即对齐**，也不布防。
    ///
    /// Issue #367：启动恢复原先复用 `set_voice_input_tool`，主窗口第一次失焦就会执行
    /// `scope=tool_select` 的 TSF 激活；`TF_IPPMF_FORSESSION` 的官方语义是
    /// “Activate this profile for all threads in the current desktop”，会把任务栏、
    /// 开始菜单、搜索及同桌面其他进程一起切到目标输入法。恢复配置不是用户主动选择，
    /// 不能触发桌面级切换。
    pub fn restore_voice_input_tool(&self, tool: Option<VoiceInputTool>) {
        ime::note_tool_select();
        Self::apply_restored_voice_tool(&self.voice_input_tool, &self.ime_align_pending, tool);
        #[cfg(windows)]
        self.refresh_voice_synth_for_tool(tool);
        crate::ble::gatt_note(format!(
            "ime_tool_select action=restored tool={}",
            ime::tool_label(tool)
        ));
    }

    /// 按当前工具重新下发报告层语音键合成目标。
    ///
    /// 除 Typeless 外，合成目标仍由「按住说话快捷键」决定（单一事实源）；
    /// Typeless 需要两次独立点按，必须显式关闭报告层合成（`S -`）。
    /// 开关关闭或录入暂停时由 `desired_voice_synth` 强制关闭，工具切换不能
    /// 在关闭态重新点亮合成。
    #[cfg(windows)]
    fn refresh_voice_synth_for_tool(&self, tool: Option<VoiceInputTool>) {
        let _policy = lock(&ENHANCED_CAPTURE_POLICY_LOCK);
        let hotkey = lock(&self.voice_hold_hotkey).clone();
        let target = desired_voice_synth(
            hotkey,
            tool,
            self.enhanced_capture_enabled.load(Ordering::Relaxed),
            SHORTCUT_CAPTURE_SUSPENDED.load(Ordering::Relaxed),
        );
        self.rc003_bridge.set_voice_synth(target);
        if matches!(tool, Some(VoiceInputTool::Typeless)) {
            crate::ble::gatt_note(
                "typeless_tap action=synth_disable trigger=tool_select result=passed".to_owned(),
            );
        }
    }

    /// 恢复工具时的状态写入：只写目标并清掉待对齐布防，不调用任何 TSF API。
    /// 抽成关联函数以便单测直接覆盖“恢复不得布防”的语义（Issue #367）。
    fn apply_restored_voice_tool(
        tool_slot: &std::sync::Mutex<Option<VoiceInputTool>>,
        align_pending: &std::sync::Mutex<Option<(VoiceInputTool, std::time::Instant)>>,
        tool: Option<VoiceInputTool>,
    ) {
        *lock(tool_slot) = tool;
        *lock(align_pending) = None;
    }

    /// 更新「你在用的输入工具」：BLE 工作线程在按下语音键时按它决定把哪个输入法
    /// 切进当前会话（`ime::ensure_session_ime`，按下时兜底切换）；并且**选中即对齐**——
    /// 用户刚选过工具时立即尝试把系统输入法切到该工具（自身窗口在前台时改为布防，
    /// 待窗口失去焦点后执行一次）。
    ///
    /// 为什么要有"选中即对齐"（2026-10-03 Andy）：报告层合成在按下帧到达时立即改写
    /// （早于应用知情一个 BLE 往返），若按下时系统输入法还不是所选工具，这一按必然
    /// 赶不上切换——表现为"换工具后第一按拉不起"。选中即对齐把该窗口期清零；
    /// 按下时的兜底切换保留（覆盖用户手动改走输入法的情况）。
    ///
    /// 注意：这条路径的 `tool_select` 最终使用 `TF_IPPMF_FORSESSION`，会作用于
    /// **当前桌面的所有线程**（任务栏、开始菜单、搜索及其他进程），不是仅本应用。
    /// 因此只能由用户显式选择工具触发；启动恢复、旧配置推断与向导暂存必须走
    /// [`Self::restore_voice_input_tool`]（Issue #367）。
    pub fn set_voice_input_tool(&self, tool: Option<VoiceInputTool>) {
        // 诊断时间基线（2026-10-09）：失败样本全部来自"切完工具、快速切到目标
        // 窗口"，按下时"距选工具多久"由此起算并进 `voice_attempt`。
        ime::note_tool_select();
        // 工具变了：让仍在跑的旧激活在下一个检查点退出，避免超时后的迟到
        // 切换覆盖新选择（Issue #367 的 readback/迟到激活后续）。
        ime::invalidate_activation_generation();
        *lock(&self.voice_input_tool) = tool;
        // Typeless 的两次点按不能与报告层「按住右 Alt」合成叠加；其余工具
        // 恢复按当前热键下发（用户可能刚从 Typeless 切回来）。
        #[cfg(windows)]
        self.refresh_voice_synth_for_tool(tool);
        let Some(tool) = tool else {
            *lock(&self.ime_align_pending) = None;
            return;
        };
        // Vokie / 其他工具明确不切输入法（`ime_target_for` 为 None），也不布防。
        let Some(target) = ime::ime_target_for(tool) else {
            *lock(&self.ime_align_pending) = None;
            crate::ble::gatt_note(
                "ime_tool_select action=skipped reason=unsupported_tool".to_owned(),
            );
            return;
        };
        if ime::foreground_is_self() {
            // 自身窗口在前台：现在切会触发 TSF 会话切换的 WebView 整页重载
            //（Bugs/2026-09-12），改为布防——窗口失去焦点（用户回到自己的应用）
            // 后由 `align_ime_after_tool_selection` 执行一次。
            *lock(&self.ime_align_pending) = Some((tool, std::time::Instant::now()));
            crate::ble::gatt_note(format!(
                "ime_tool_select action=pending_self_foreground tool={}",
                target.label,
            ));
        } else {
            crate::ble::gatt_note(format!(
                "ime_tool_select action=immediate tool={}",
                target.label,
            ));
            std::thread::Builder::new()
                .name("sayall-ime-tool-select".to_owned())
                .spawn(move || {
                    let _ = ime::ensure_session_ime(tool, ime::ImeSwitchScope::ToolSelect);
                })
                .ok();
        }
    }

    /// 工具选择后的一次性输入法对齐：本应用窗口失去焦点时调用
    /// （src-tauri `WindowEvent::Focused(false)`）。未布防时 no-op；布防时取走
    /// 并执行一次切换。
    ///
    /// 2026-10-09（真机实证）：旧实现取走布防后**立刻**在新线程里调
    /// `ensure_session_ime`——但失焦事件到达时新窗口往往还没完成激活，
    /// `GetForegroundWindow()` 仍指向我们自己，于是被 `skipped_self_foreground`
    /// 跳过；布防是 `take()` 一次性的，对齐就此永久丢失（日志
    /// `last_switch_age_ms=never`）。现在改为**有界等待**：轮询到"前台不再是自己"
    /// 再执行一次；始终不变则照旧跳过（保留 2026-09-12 的 WebView 整页重载保护）。
    pub fn align_ime_after_tool_selection(&self) {
        let Some((tool, armed_at)) = lock(&self.ime_align_pending).take() else {
            return;
        };
        let tool_now = std::sync::Arc::clone(&self.voice_input_tool);
        let align_pending = std::sync::Arc::clone(&self.ime_align_pending);
        let _ = std::thread::Builder::new()
            .name("sayall-ime-prealign".to_owned())
            .spawn(move || {
                let settle = ime::wait_until_foreground_settles(
                    ime::PREALIGN_SETTLE_BUDGET_MS,
                    ime::PREALIGN_SETTLE_POLL_MS,
                );
                let probe = ime::foreground_probe();
                crate::ble::gatt_note(format!(
                    "ime_tool_select action=fired trigger=window_blur waited_ms={} settle_ms={} polls={} still_self={} fg_pid={} fg_class={}",
                    armed_at.elapsed().as_millis(),
                    settle.elapsed_ms,
                    settle.polls,
                    settle.still_self,
                    probe.pid,
                    probe.class_token,
                ));
                if settle.still_self {
                    // 2026-10-13 现场：这里不能"取走即丢"。用户点一下别的窗口又立刻回到本窗口
                    // （或点击任务栏）时，失焦事件先到、此刻前台还是自己；旧实现 take() 一次性的
                    // 对齐就此永久丢失——现场日志两次 `fired … still_self=true` 之后再无任何切换
                    // 尝试，表现为"系统输入法没有自动切换"。放回布防，等下一次失焦再试。
                    if *lock(&tool_now) == Some(tool) {
                        *lock(&align_pending) = Some((tool, armed_at));
                        crate::ble::gatt_note(format!(
                            "ime_tool_select action=kept_pending reason=still_self waited_ms={}",
                            armed_at.elapsed().as_millis(),
                        ));
                    }
                    return;
                }
                // 若等待期间用户已重新选择工具（当前值不同于布防值），本次让位给新选择。
                let superseded = *lock(&tool_now) != Some(tool);
                if superseded {
                    crate::ble::gatt_note("ime_tool_select action=superseded".to_owned());
                    return;
                }
                let _ = ime::ensure_session_ime(tool, ime::ImeSwitchScope::ToolSelect);
            });
    }

    pub fn voice_input_tool(&self) -> Option<VoiceInputTool> {
        *lock(&self.voice_input_tool)
    }

    /// 语音增益（dB，0–24）：写入共享值供 BLE 工作线程逐批读取。
    ///
    /// 取值先经 `sayall_core::normalize_gain_db` 钳制——IPC 层已钳过一次，
    /// 这里再钳一次是为了让"从任何入口进来"的平台状态都落在同一区间。
    pub fn set_gain_db(&self, gain_db: f32) {
        *lock(&self.gain_db) = sayall_core::normalize_gain_db(gain_db);
    }

    /// 「回眸」开关：关闭时取消正在进行的捕获，不删除已有记录。
    pub fn set_transcript_capture_enabled(&self, enabled: bool) {
        self.transcript_capture.set_enabled(enabled);
    }

    /// 「回眸」原始录音开关：关闭时取消当前录音，不删除已有录音。
    pub fn set_transcript_audio_recording_enabled(&self, enabled: bool) {
        self.transcript_capture.set_audio_recording_enabled(enabled);
    }

    /// 录音成功落盘后只通知会话号；app host 用它触发页面静默刷新。
    pub fn set_transcript_audio_recording_finished_sink(
        &self,
        sink: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        self.transcript_capture
            .set_audio_recording_finished_sink(sink);
    }

    /// 捕获完成后的落盘回调。app host 只把记录投递到自己的归档线程，
    /// 不让 UIA/捕获线程直接做磁盘 IO。
    pub fn set_transcript_capture_sink(
        &self,
        sink: Arc<dyn Fn(transcript_capture::CapturedTranscript) + Send + Sync>,
    ) {
        self.transcript_capture.set_sink(sink);
    }

    pub fn snapshot(&self) -> PlatformSnapshot {
        #[cfg(windows)]
        {
            let trace_initial = !INITIAL_RUNTIME_SNAPSHOT_LOGGED.swap(true, Ordering::Relaxed);
            let snapshot_started = std::time::Instant::now();
            if trace_initial {
                gatt_note("runtime_snapshot phase=requested checkpoint=connection".to_owned());
            }
            let connection = self.connection_snapshot();
            // 型号可能已变（换了遥控器/首次连上）：让引擎立即切到对应时间桶。
            // 只读连接快照，不嵌套持锁。
            self.button_mapping
                .set_active_model(connection.remote_model);
            let connection_ms = snapshot_started.elapsed().as_millis();
            let audio_started = std::time::Instant::now();
            if trace_initial {
                gatt_note("runtime_snapshot phase=progress checkpoint=audio".to_owned());
            }
            let audio = self.audio_snapshot();
            let audio_ms = audio_started.elapsed().as_millis();
            let raw_input_started = std::time::Instant::now();
            if trace_initial {
                gatt_note("runtime_snapshot phase=progress checkpoint=raw_input".to_owned());
            }
            let raw_input = self.raw_input_snapshot();
            let raw_input_ms = raw_input_started.elapsed().as_millis();
            let send_input_started = std::time::Instant::now();
            if trace_initial {
                gatt_note("runtime_snapshot phase=progress checkpoint=send_input".to_owned());
            }
            let send_input_ready = self.send_input_snapshot().available;
            let send_input_ms = send_input_started.elapsed().as_millis();
            let button_mapping_started = std::time::Instant::now();
            if trace_initial {
                gatt_note("runtime_snapshot phase=progress checkpoint=button_mapping".to_owned());
            }
            let button_mapping = self.button_mapping_snapshot();
            let button_mapping_ms = button_mapping_started.elapsed().as_millis();
            let voice_priority_started = std::time::Instant::now();
            let voice_priority = self.voice_priority_snapshot();
            let voice_priority_ms = voice_priority_started.elapsed().as_millis();
            let total_ms = snapshot_started.elapsed().as_millis();
            if let Some(note) = slow_runtime_snapshot_note(
                total_ms,
                connection_ms,
                audio_ms,
                raw_input_ms,
                send_input_ms,
                button_mapping_ms,
                voice_priority_ms,
            ) {
                gatt_note(note);
            }
            if trace_initial {
                gatt_note("runtime_snapshot phase=completed terminal_result=passed".to_owned());
            }
            PlatformSnapshot {
                platform: "windows".to_owned(),
                windows_api_available: true,
                ble_scan_available: true,
                ble_voice_ready: matches!(
                    connection.phase,
                    ConnectionPhase::Ready | ConnectionPhase::Streaming | ConnectionPhase::Draining
                ),
                wasapi_ready: matches!(
                    audio.phase,
                    AudioPhase::Ready | AudioPhase::Streaming | AudioPhase::Draining
                ),
                raw_input_ready: raw_input.phase == RawInputPhase::Ready,
                send_input_ready,
                verification_status:
                    "BLE/ATVV/WASAPI/Raw Input、退避重连与睡眠恢复代码已实现，等待 Windows 主机与 RC001/RC003 真机验证"
                        .to_owned(),
                connection,
                audio,
                raw_input,
                button_mapping,
                voice_priority,
            }
        }

        #[cfg(not(windows))]
        {
            PlatformSnapshot {
                platform: std::env::consts::OS.to_owned(),
                windows_api_available: false,
                ble_scan_available: false,
                ble_voice_ready: false,
                wasapi_ready: false,
                raw_input_ready: false,
                send_input_ready: false,
                verification_status: "当前主机不是 Windows，仅可验证界面与纯 Rust 核心".to_owned(),
                connection: ConnectionSnapshot::default(),
                audio: AudioSnapshot {
                    phase: AudioPhase::Unsupported,
                    ..AudioSnapshot::default()
                },
                raw_input: self.raw_input_snapshot(),
                button_mapping: self.button_mapping_snapshot(),
                voice_priority: self.voice_priority_snapshot(),
            }
        }
    }

    /// 更新按键映射：持久化由 Tauri 层负责，这里热加载到引擎并同步门控配置。
    pub fn set_button_mappings(&self, mappings: send_input::ButtonMappings) {
        #[cfg(windows)]
        let mapped_mask = mappings.capture_replace_mask();
        #[cfg(windows)]
        {
            // 组合动作执行器读的聚焦档案镜像：与映射同一次热加载更新。
            // 预设应用没有显式档案时补产品默认值，使组合动作与按键页复用同一聚焦方式。
            let mut profiles = mappings.focus_profiles.clone();
            for id in crate::app_launcher::DEFAULT_PRESET_IDS {
                if !profiles.contains_key(*id) {
                    profiles.insert(
                        (*id).to_owned(),
                        crate::button_mapping::preset_focus_profile(id),
                    );
                }
            }
            let mut mirror = self
                .macro_focus_profiles
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *mirror = profiles;
        }
        self.button_mapping
            .set_active_model(self.connection_snapshot().remote_model);
        self.button_mapping.set_mappings(mappings);
        #[cfg(windows)]
        {
            // 与开关/暂停策略写共用一把锁：映射保存线程若读到旧 enabled，
            // 不能在本轮关闭写入空目标之后再把目标集写回去。
            let _policy = lock(&ENHANCED_CAPTURE_POLICY_LOCK);
            self.rc003_bridge.set_capture_targets(
                self.enhanced_capture_enabled.load(Ordering::Relaxed),
                mapped_mask,
            );
        }
    }

    /// 安装/清除键位方案覆盖层（私有组件经公开宿主调用）。
    #[cfg(windows)]
    pub fn set_button_profile_overlay(&self, overlay: Option<send_input::ButtonMappings>) {
        self.button_mapping.set_profile_overlay(overlay);
    }

    /// 同步组合动作库快照（Tauri 层在加载/保存后调用；引擎与执行器共用）。
    pub fn set_macro_library(&self, document: sayall_core::MacroLibraryDocument) {
        self.macro_runtime.set_library(document);
    }

    /// 组合动作运行时句柄（IPC 层做"测试动作/测试这步/取消"时用）。
    pub fn macro_runtime(&self) -> Arc<macro_runtime::MacroRuntime> {
        Arc::clone(&self.macro_runtime)
    }

    /// 同步用户的“全按键支持”意图：只切换捕获通道（报告层增强 vs 原有
    /// Raw Input + 键盘门控兜底），**不动**按键映射功能自身的总开关
    /// （`mappings.enabled`）——关闭后映射引擎、key_gate 与 Home/TV
    /// 「遥控器优先」常驻抑制照常工作，三键保持其既有不可用语义。
    ///
    /// 开关的**全部**平台侧语义收敛在 [`apply_enhanced_capture_state`] 一个实现里，
    /// 本方法与 src-tauri 的 trait 实现都只做委托。2026-09-28 真机回归
    /// （Bugs/2026-09-28-enhanced-capture-targets-never-pushed.md）：同一语义曾被
    /// 拆成两份各写一半（trait 层只翻转 mappings.enabled、不 store 原子量），
    /// 动态目标集永远为空，助手上报的边沿被主程序整批丢弃——"开关打开但
    /// 按键全部无响应"。
    pub fn set_enhanced_capture_enabled(&self, enabled: bool) {
        #[cfg(windows)]
        apply_enhanced_capture_state(
            &self.enhanced_capture_enabled,
            &self.button_mapping,
            &self.rc003_bridge,
            &self.voice_hold_hotkey,
            &self.voice_input_tool,
            enabled,
        );
        #[cfg(not(windows))]
        let _ = enabled;
    }

    /// Phase 3：按「意图 + 授权 + 注册表就绪」启动一次生产 ETW 采集。
    ///
    /// 环境门禁（`SAYALL_RC003_ETW`）在场时由 `spawn_from_env` 已启动，这里
    /// 只记跳过；门控未开也只记原因。启动成功后重复调用幂等。非 Windows no-op。
    pub fn start_rc003_etw_production(
        &self,
        inputs: rc003_etw_pipeline::EtwProductionInputs,
    ) -> bool {
        #[cfg(windows)]
        {
            if self
                .etw_production_started
                .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                return false;
            }
            rc003_etw_pipeline::spawn_production(&self.etw_pipeline, inputs)
        }
        #[cfg(not(windows))]
        {
            let _ = inputs;
            false
        }
    }

    /// 快捷键录入会话的临时暂停：**不改用户开关**，只让报告层在录入期间停止清键。
    ///
    /// 与 [`Self::set_enhanced_capture_enabled`] 同一套收敛点：恢复时重新下发当前
    /// 映射的 `mapped_mask()`。录入结束、启动失败、页面取消或应用退出都必须成对
    /// 调用 `false`；重复调用幂等。非 Windows 为 no-op。
    pub fn set_shortcut_capture_suspension(&self, suspended: bool) {
        #[cfg(windows)]
        apply_shortcut_capture_suspension(
            suspended,
            &self.enhanced_capture_enabled,
            &self.button_mapping,
            &self.rc003_bridge,
            &self.voice_hold_hotkey,
            &self.voice_input_tool,
        );
        #[cfg(not(windows))]
        {
            SHORTCUT_CAPTURE_SUSPENDED.store(suspended, Ordering::Relaxed);
            let _ = suspended;
        }
    }

    pub fn button_mappings(&self) -> send_input::ButtonMappings {
        self.button_mapping.mappings()
    }

    pub fn button_mapping_snapshot(&self) -> ButtonMappingSnapshot {
        self.button_mapping.snapshot()
    }

    /// 按键引擎句柄：键位方案私有组件用它安装/清除覆盖层。
    #[cfg(windows)]
    pub fn button_mapping_runtime(&self) -> Arc<ButtonMappingRuntime> {
        Arc::clone(&self.button_mapping)
    }

    /// 手机遥控用的音频渲染运行时：同一套，不是拷贝。
    #[cfg(windows)]
    pub fn audio_runtime(&self) -> Arc<audio::AudioRuntime> {
        Arc::clone(&self.audio)
    }

    /// 手机遥控用的语音会话句柄：共享快捷键与输入工具句柄，用户中途改设置下一次按下即生效。
    #[cfg(windows)]
    pub fn phone_voice_access(&self) -> phone_voice::PhoneVoiceAccess {
        phone_voice::PhoneVoiceAccess {
            send_input: Arc::clone(&self.send_input),
            audio: Arc::clone(&self.audio),
            hotkey: Arc::clone(&self.voice_hold_hotkey),
            tool: Arc::clone(&self.voice_input_tool),
            // M2.5：中继宿主在 App 内，服务反连并校验 relay.allow；不再依赖测试环境变量。
            virtual_hid: phone_hid::PhoneRelayHost::shared()
                .map(|host| host as Arc<dyn phone_voice::VirtualHidTrigger>),
            transcript: Some(Arc::clone(&self.transcript_capture)),
        }
    }

    /// 手机触控板指针：同一份运行时，不是拷贝。
    #[cfg(windows)]
    pub fn phone_pointer_runtime(&self) -> Arc<phone_pointer::PhonePointerRuntime> {
        Arc::clone(&self.pointer)
    }

    /// UI「测试」按钮：聚焦当前前台应用输入框（异步受理，结果在快照的 `last_focus`）。
    pub fn test_focus_input(&self) -> Result<(), PlatformError> {
        self.button_mapping
            .focus_frontmost_now()
            .map_err(PlatformError::SendInput)
    }

    /// UI「测试打开与聚焦」：打开/激活目标并按档案聚焦。
    pub fn test_app_focus(&self, target: &str) -> Result<(), PlatformError> {
        self.button_mapping
            .launch_app_and_focus_now(target)
            .map_err(PlatformError::SendInput)
    }

    /// UI「开始学习输入框」：阻塞至多 3 秒捕获当前系统焦点对应的可编辑目标。
    pub fn learn_focus_target(&self) -> Result<focus::RecordedFocusTarget, PlatformError> {
        self.button_mapping
            .learn_focus_target()
            .map_err(PlatformError::SendInput)
    }

    /// UI「记录点击位置」：读取物理光标并要求其落在目标应用窗口内。
    pub fn learn_focus_point(&self, target: &str) -> Result<focus::RecordedPoint, PlatformError> {
        self.button_mapping
            .learn_focus_point(target)
            .map_err(PlatformError::SendInput)
    }

    /// UI「学习滚动区域」：等待用户点击目标应用的可滚动内容区。
    pub fn learn_scroll_region(&self) -> Result<scroll_region::ScrollRegionTarget, PlatformError> {
        #[cfg(windows)]
        {
            scroll_region_windows::learn_scroll_region_for_foreground()
                .map_err(|error| PlatformError::SendInput(error.to_string()))
        }
        #[cfg(not(windows))]
        {
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    /// UI「测试滚动」：先激活目标应用，再用已保存的区域执行一次翻页。
    pub fn test_scroll_region(
        &self,
        target: &str,
        command: scroll_region::ScrollCommand,
    ) -> Result<scroll_region::ScrollOutcome, PlatformError> {
        #[cfg(windows)]
        {
            app_launcher::activate_or_launch(target).map_err(PlatformError::SendInput)?;
            let _ = app_launcher::wait_for_target_foreground(
                target,
                std::time::Duration::from_millis(1200),
            );
            let region = self.button_mappings().scroll_regions.get(target).cloned();
            scroll_region_windows::scroll_foreground(region, command)
                .map_err(|error| PlatformError::SendInput(error.to_string()))
        }
        #[cfg(not(windows))]
        {
            let _ = (target, command);
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    /// 订阅语义按键边沿（画布高亮数据源）。
    pub fn subscribe_button_edges(&self, callback: button_mapping::ButtonEdgeCallback) {
        self.button_mapping.subscribe_button_edges(callback);
    }

    /// 订阅已触发手势（单击/双击/长按反馈）。
    pub fn subscribe_button_gestures(&self, callback: button_mapping::ButtonGestureCallback) {
        self.button_mapping.subscribe_button_gestures(callback);
    }

    /// 向导第⑥步：按键映射临时暂挂（只观察、不注入；内存态、不改用户配置）。
    pub fn set_mapping_suspension(&self, suspended: bool) {
        self.button_mapping.set_suspended(suspended);
    }

    /// 向导第⑤步前置（探针④）：打开物理键观察窗口（计数语义见 key_gate）。
    /// 钩子未运行时返回 0（不可用）——调用方按未知处理。
    pub fn begin_key_observation(&self, exclude_vks: &[u32]) -> u64 {
        if !key_gate::is_gate_thread_alive() {
            return 0;
        }
        key_gate::begin_key_observation(exclude_vks)
    }

    /// 关闭物理键观察窗口并取回计数。None = 计量不可靠（窗口过期、钩子
    /// 中途停止），调用方 fail-open，不得据此判定手动输入。
    pub fn end_key_observation(&self, window_id: u64) -> Option<u64> {
        match key_gate::end_key_observation(window_id) {
            Some(count) if key_gate::is_gate_thread_alive() => Some(count),
            _ => None,
        }
    }

    /// 观察窗口诊断（见 `key_gate::observed_last_vk`）：最后一次计入的虚拟键码。
    pub fn observed_last_key(&self) -> Option<u32> {
        key_gate::observed_last_vk()
    }

    /// 观察窗口诊断（见 `key_gate::observed_keys`）：窗口内计入的按键码列表
    /// （按计入顺序，最多 12 个）。与 `observed_last_key` 同一读取时机。
    pub fn observed_keys(&self) -> Vec<u32> {
        key_gate::observed_keys()
    }

    /// 观察窗口诊断（见 `key_gate::observed_foreground_skips`）：窗口内因前台
    /// 不是本应用被跳过的、本可计入的按键数（2026-12-06 误报修复的验收依据）。
    pub fn observed_foreground_skips(&self) -> u64 {
        key_gate::observed_foreground_skips()
    }

    pub fn scan_paired_remotes(&self) -> Result<Vec<PairedRemote>, PlatformError> {
        scan_paired_remotes()
    }

    pub fn connection_snapshot(&self) -> ConnectionSnapshot {
        #[cfg(windows)]
        {
            self.runtime.snapshot()
        }

        #[cfg(not(windows))]
        {
            ConnectionSnapshot::default()
        }
    }

    pub fn connect_remote(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            // 用户在应用里选/换遥控器的**那一刻**就发布「正在用的那支」的地址
            // （2026-10-13 现场补充）：会话要等能力协商完才 Ready，而 Raw Input
            // 绑定与助手选宿主都需要这个地址——只等 Ready 的话，应用刚启动、或
            // 刚点连接而能力协商还没回来的那段时间里，两支遥控器同时在线就又会
            // 歧义失败（现场：`raw_input_listener` 每 10 秒失败一次，向导卡在
            // `remote.listener_not_ready`）。
            // 目标刚变：立刻叫醒助手的 watchdog（`R` 行），不必等它自己的 2 秒轮询——
            // 换机后"按下就赶不上"的窗口由此从秒级压到毫秒级（2026-10-13 现场）。
            let address = crate::bluetooth_address_from_device_id(&device_id);
            crate::remote_target::set(address);
            if address.is_some() {
                self.rc003_bridge.request_retarget();
            }
            self.runtime.connect(device_id)
        }

        #[cfg(not(windows))]
        {
            let _ = device_id;
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn disconnect_remote(&self) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.runtime.disconnect()
        }

        #[cfg(not(windows))]
        {
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn restore_remote(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            // 启动时按已保存的选择立刻发布（同 `connect_remote` 的理由）：
            // 不等会话 Ready，Raw Input 就能在"两支同型号同时在位"时绑对那一支。
            // 目标刚变：立刻叫醒助手的 watchdog（`R` 行），不必等它自己的 2 秒轮询——
            // 换机后"按下就赶不上"的窗口由此从秒级压到毫秒级（2026-10-13 现场）。
            let address = crate::bluetooth_address_from_device_id(&device_id);
            crate::remote_target::set(address);
            if address.is_some() {
                self.rc003_bridge.request_retarget();
            }
            self.runtime.restore(device_id)
        }

        #[cfg(not(windows))]
        {
            let _ = device_id;
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn list_audio_endpoints(&self) -> Result<Vec<AudioEndpoint>, PlatformError> {
        #[cfg(windows)]
        {
            self.audio.list_endpoints()
        }

        #[cfg(not(windows))]
        {
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn select_audio_endpoint(
        &self,
        endpoint_id: String,
    ) -> Result<AudioSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.audio.select_endpoint(endpoint_id)
        }

        #[cfg(not(windows))]
        {
            let _ = endpoint_id;
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn restore_audio_endpoint(
        &self,
        endpoint_id: String,
        expected_name: String,
    ) -> Result<AudioSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.audio.restore_endpoint(endpoint_id, expected_name)
        }

        #[cfg(not(windows))]
        {
            let _ = (endpoint_id, expected_name);
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn audio_snapshot(&self) -> AudioSnapshot {
        #[cfg(windows)]
        {
            self.audio.snapshot()
        }

        #[cfg(not(windows))]
        {
            AudioSnapshot {
                phase: AudioPhase::Unsupported,
                ..AudioSnapshot::default()
            }
        }
    }

    pub fn raw_input_snapshot(&self) -> RawInputSnapshot {
        let snapshot = self
            .raw_input_snapshot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        #[cfg(not(windows))]
        {
            RawInputSnapshot {
                phase: RawInputPhase::Unsupported,
                ..snapshot
            }
        }
        #[cfg(windows)]
        {
            snapshot
        }
    }

    pub fn start_raw_input(&self) -> Result<RawInputSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.raw_input.start()
        }

        #[cfg(not(windows))]
        {
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn stop_raw_input(&self) -> Result<RawInputSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.raw_input.stop()
        }

        #[cfg(not(windows))]
        {
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    pub fn send_input_snapshot(&self) -> send_input::SendInputSnapshot {
        #[cfg(windows)]
        {
            self.send_input.snapshot()
        }

        #[cfg(not(windows))]
        {
            send_input::SendInputSnapshot::default()
        }
    }

    pub fn test_shortcut(
        &self,
        chord: send_input::KeyChord,
    ) -> Result<send_input::SendInputSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.send_input.tap(chord)
        }

        #[cfg(not(windows))]
        {
            let _ = chord;
            Err(PlatformError::UnsupportedPlatform)
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn is_supported_remote_name(raw_name: &str) -> bool {
    matches!(
        raw_name.trim().to_lowercase().as_str(),
        "mi rc"
            | "xiaomi bluetooth remote 2"
            | "xiaomi bluetooth remote 2 pro"
            | "小米蓝牙语音遥控器"
            | "小米蓝牙遥控器2"
            | "小米蓝牙遥控器2 pro"
            | "arn9"
    )
}

pub fn remote_model_from_name(raw_name: &str) -> RemoteModel {
    // 系统上报的名称可能是中文（中文 Windows 的「小米蓝牙语音遥控器 2 / 2 Pro」）、
    // 英文广告名或型号代号，空格与大小写不稳定：先归一化（去空白 + 小写）再按白名单
    // 精确匹配。2026-10-13 现场：中文「语音遥控器」名此前落到 Unknown，第②步连接后
    // 只能显示占位文案，用户分不清 2 / 2 Pro。仍然不从通用名称里猜型号
    // （「小米蓝牙语音遥控器」这类没有型号后缀的名称保持 Unknown）。
    let compact: String = raw_name
        .trim()
        .to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    match compact.as_str() {
        "xiaomibluetoothremote2" | "小米蓝牙遥控器2" | "小米蓝牙语音遥控器2" => {
            RemoteModel::Rc001
        }
        "xiaomibluetoothremote2pro" | "小米蓝牙遥控器2pro" | "小米蓝牙语音遥控器2pro" | "arn9" => {
            RemoteModel::Rc003
        }
        _ => RemoteModel::Unknown,
    }
}

pub fn remote_model_from_model_number(model_number: &str) -> Option<RemoteModel> {
    let normalized = model_number.trim().to_uppercase();
    match normalized.as_str() {
        "RC001" => Some(RemoteModel::Rc001),
        "RC003" => Some(RemoteModel::Rc003),
        value if value.contains("ARN9") => Some(RemoteModel::Rc003),
        _ => None,
    }
}

pub fn is_virtual_cable_output_name(raw_name: &str) -> bool {
    let normalized = raw_name.trim().to_lowercase();
    normalized.contains("cable input") || normalized.contains("vb-audio virtual cable")
}

#[cfg(windows)]
fn scan_paired_remotes() -> Result<Vec<PairedRemote>, PlatformError> {
    use std::future::IntoFuture;
    use windows::Devices::Bluetooth::BluetoothLEDevice;
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

    struct WinRtApartment;

    impl Drop for WinRtApartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }

    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(windows_error)?;
    let _apartment = WinRtApartment;
    let selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)
        .map_err(|error| PlatformError::WindowsApi(error.to_string()))?;
    let operation = DeviceInformation::FindAllAsyncAqsFilter(&selector).map_err(windows_error)?;
    let devices = futures::executor::block_on(operation.into_future()).map_err(windows_error)?;

    let mut remotes = Vec::new();
    let total_paired_count = devices.Size().map_err(windows_error)?;
    for index in 0..total_paired_count {
        let device = devices.GetAt(index).map_err(windows_error)?;
        let name = device.Name().map_err(windows_error)?.to_string();
        if !is_supported_remote_name(&name) {
            continue;
        }
        let id = device.Id().map_err(windows_error)?.to_string();
        remotes.push(PairedRemote {
            token: device_token(&id),
            id,
            model: remote_model_from_name(&name),
            name,
            is_supported_candidate: true,
        });
    }
    // 只记数量：total > 0 且 supported = 0 = Windows 有配对设备但名称不在支持列表
    // （现场常见于系统名异常/未初始化）；不记录任何设备名或地址。
    crate::ble::gatt_note(format!(
        "ble_scan filter total_paired_count={total_paired_count} supported_count={}",
        remotes.len()
    ));
    Ok(remotes)
}

#[cfg(windows)]
fn windows_error(error: windows::core::Error) -> PlatformError {
    PlatformError::WindowsApi(error.to_string())
}

#[cfg(not(windows))]
fn scan_paired_remotes() -> Result<Vec<PairedRemote>, PlatformError> {
    Err(PlatformError::UnsupportedPlatform)
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum PlatformError {
    #[error("Windows platform APIs are unavailable on this host")]
    UnsupportedPlatform,
    #[error("Windows API failed: {0}")]
    WindowsApi(String),
    #[error("BLE worker is unavailable")]
    WorkerUnavailable,
    #[error("BLE operation timed out")]
    OperationTimedOut,
    #[error("Xiaomi voice remote GATT service is missing")]
    VoiceServiceMissing,
    #[error("Xiaomi voice remote GATT characteristic {0} is missing")]
    VoiceCharacteristicMissing(&'static str),
    #[error("Xiaomi voice remote GATT operation failed: {0}")]
    Gatt(String),
    /// GATT 状态类失败的细分变体（2026-09-22，P0-1）。
    ///
    /// `GattCommunicationStatus` 的 Unreachable/ProtocolError/AccessDenied
    /// 是三个不同的故障层：遥控器不在线（可自愈）、链路在但协议出错、
    /// 以及系统拒绝了访问（需要用户动作）。此前全部压成 `Gatt(String)`，
    /// 结构化日志里无法区分，用户报障只能靠肉眼读原文。
    ///
    /// 这三个变体只在 crate 内部流转；跨 crate 边界前统一由
    /// `as_public_gatt_error` 归并回 `Gatt(String)`，因此
    /// `sayall-core` 与前端看到的形状与升级前完全一致。
    #[error("Xiaomi voice remote GATT operation failed: {0}")]
    GattUnreachable(String),
    #[error("Xiaomi voice remote GATT operation failed: {0}")]
    GattProtocolError(String),
    #[error("Xiaomi voice remote GATT operation failed: {0}")]
    GattAccessDenied(String),
    #[error("ATVV protocol failed: {0}")]
    Protocol(String),
    #[error("WASAPI audio worker is unavailable")]
    AudioWorkerUnavailable,
    #[error("WASAPI operation timed out")]
    AudioOperationTimedOut,
    #[error("select an output endpoint before starting voice")]
    AudioEndpointNotSelected,
    #[error("WASAPI output is busy with an active voice session")]
    AudioBusy,
    #[error("WASAPI audio belongs to another voice session")]
    AudioSessionMismatch,
    #[error("WASAPI voice session was interrupted")]
    AudioSessionInterrupted,
    #[error("WASAPI PCM queue exceeded its bounded capacity")]
    AudioQueueOverflow,
    /// 已有音频客户端被 Windows/WTS 会话切换作废（`AUDCLNT_E_DEVICE_INVALIDATED`）。
    ///
    /// 这不是“设备不存在”：端点通常仍可被新客户端打开。调用方必须释放旧客户端，
    /// 再在同一端点上重新 Activate（微软 Recovering from an Invalid-Device Error）。
    #[error("语音设备连接已被系统重置，请再按一次语音键；如果仍不恢复，请重新选择语音设备")]
    AudioDeviceInvalidated,
    #[error("WASAPI failed: {0}")]
    Audio(String),
    #[error("BLE cleanup failed: {0}")]
    BleCleanup(String),
    #[error("Raw Input failed: {0}")]
    RawInput(String),
    #[error("SendInput failed: {0}")]
    SendInput(String),
}

impl PlatformError {
    /// 归并回公开的 `Gatt(String)` 形状（2026-09-22，P0-1）。
    ///
    /// 跨 crate 边界的调用方（`src-tauri` 转发给前端）只认 `Gatt(String)`；
    /// `GattUnreachable` / `GattProtocolError` / `GattAccessDenied` 这些
    /// 细分变体是 crate 内部的诊断手段，出界前必须收敛，否则前端契约会漂移。
    pub fn into_public(self) -> Self {
        match self {
            Self::GattUnreachable(message)
            | Self::GattProtocolError(message)
            | Self::GattAccessDenied(message) => Self::Gatt(message),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_audio_health_serializes_to_stable_snapshot_tokens() {
        // 与 `src/lib/voice-audio-health.ts` 的白名单逐字对应；改 token 会静默
        // 让界面不提示（或误提示），必须在这里钉住。
        assert_eq!(
            serde_json::to_string(&VoiceAudioHealth::Unknown).unwrap(),
            "\"unknown\""
        );
        assert_eq!(
            serde_json::to_string(&VoiceAudioHealth::Full).unwrap(),
            "\"full\""
        );
        assert_eq!(
            serde_json::to_string(&VoiceAudioHealth::Degraded).unwrap(),
            "\"degraded\""
        );
        let snapshot = serde_json::to_value(ConnectionSnapshot::default()).unwrap();
        assert_eq!(snapshot["voiceAudioHealth"], "unknown");
        assert!(snapshot["voiceAudioRateHz"].is_null());
        assert_eq!(snapshot["remoteAbsent"], false);
    }

    #[test]
    fn accepts_only_approved_remote_names() {
        for name in [
            "MI RC",
            "  mi rc  ",
            "Xiaomi Bluetooth Remote 2",
            "Xiaomi Bluetooth Remote 2 Pro",
            "小米蓝牙语音遥控器",
            "小米蓝牙遥控器2",
            "ARN9",
        ] {
            assert!(is_supported_remote_name(name), "expected match: {name}");
        }

        for name in ["", "Mi Mouse", "MI RC2", "小米", "Unknown Remote"] {
            assert!(!is_supported_remote_name(name), "unexpected match: {name}");
        }
    }

    #[test]
    fn device_token_folds_different_id_forms_of_the_same_address() {
        // 2026-10-13 现场：扫描拿到的 id 与启动恢复保存的 id 可能形态不同（前后缀/分隔符），
        // 令牌必须由**蓝牙地址**派生，两种形态才算同一支；大小写不影响。
        let winrt_form = device_token("BluetoothLE#BluetoothLEc0:5d:39:c2:d9:db");
        let with_adapter_prefix =
            device_token("BluetoothLE#BluetoothLEaa:bb:cc:dd:ee:ff-c0:5d:39:c2:d9:db");
        let uppercase_path = device_token(r"\\?\BTHLE#BluetoothLE#C0:5D:39:C2:D9:DB");
        assert_eq!(winrt_form, with_adapter_prefix);
        assert_eq!(winrt_form, uppercase_path);
        assert_ne!(
            winrt_form,
            device_token("BluetoothLE#BluetoothLEaa:bb:cc:dd:ee:ff")
        );
        // 解析不出地址的 id 退回整串哈希（与旧行为一致），同样归一大小写与空白。
        assert_eq!(
            device_token(" ci-simulation-rc001 "),
            device_token("CI-SIMULATION-RC001")
        );
    }

    #[test]
    fn device_token_is_stable_case_insensitive_and_distinct() {
        // 同一台设备在不同来源里大小写/空白不同（注册表大写、Raw Input 小写），
        // 令牌必须一致，否则界面又把"已连接"标错行（2026-10-13 现场）。
        let upper = "BluetoothLE#BluetoothLEc0:5D:39:C2:D9:DB-11:22";
        let lower = "  bluetoothle#bluetoothlec0:5d:39:c2:d9:db-11:22  ";
        assert_eq!(device_token(upper), device_token(lower));
        assert_eq!(device_token(upper).len(), 8);
        assert!(device_token(upper).chars().all(|c| c.is_ascii_hexdigit()));
        // 两支同型号遥控器（只差地址）必须得到不同令牌。
        assert_ne!(
            device_token("BluetoothLE#BluetoothLEc0:5d:39:c2:d9:db"),
            device_token("BluetoothLE#BluetoothLEe8:55:40:b1:b7:6b")
        );
    }

    #[test]
    fn identifies_rc001_and_rc003_without_guessing_generic_names() {
        assert_eq!(
            remote_model_from_name("Xiaomi Bluetooth Remote 2"),
            RemoteModel::Rc001
        );
        assert_eq!(
            remote_model_from_name("Xiaomi Bluetooth Remote 2 Pro"),
            RemoteModel::Rc003
        );
        // 中文 Windows 上报的名称（2026-10-13 现场：此前落到 Unknown，②步连接后
        // 显示占位文案，分不清 2 / 2 Pro）。
        assert_eq!(
            remote_model_from_name("小米蓝牙语音遥控器 2"),
            RemoteModel::Rc001
        );
        assert_eq!(
            remote_model_from_name("小米蓝牙语音遥控器 2 Pro"),
            RemoteModel::Rc003
        );
        assert_eq!(
            remote_model_from_name("小米蓝牙遥控器 2 pro"),
            RemoteModel::Rc003
        );
        // 没有型号后缀的名称不猜（两种型号都可能是它）。
        assert_eq!(
            remote_model_from_name("小米蓝牙语音遥控器"),
            RemoteModel::Unknown
        );
        assert_eq!(remote_model_from_name("MI RC"), RemoteModel::Unknown);

        assert_eq!(
            remote_model_from_model_number(" RC001\r\n"),
            Some(RemoteModel::Rc001)
        );
        assert_eq!(
            remote_model_from_model_number("RC003"),
            Some(RemoteModel::Rc003)
        );
        assert_eq!(remote_model_from_model_number("RC002"), None);
    }

    #[test]
    fn remote_model_token_matches_serde_snake_case() {
        for model in [RemoteModel::Rc001, RemoteModel::Rc003, RemoteModel::Unknown] {
            assert_eq!(
                serde_json::to_value(model).unwrap(),
                serde_json::Value::String(model.token().to_owned())
            );
        }
        assert_eq!(RemoteModel::Rc001.token(), "rc001");
        assert_eq!(RemoteModel::Rc003.token(), "rc003");
    }

    #[test]
    fn recognizes_virtual_cable_output_without_auto_selecting_other_devices() {
        assert!(is_virtual_cable_output_name(
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
        assert!(is_virtual_cable_output_name("VB-Audio Virtual Cable"));
        assert!(!is_virtual_cable_output_name("Speakers (Realtek Audio)"));
    }

    #[test]
    fn usage_counters_keep_voice_session_and_sample_updates_consistent() {
        let counters = UsageCounters::default();
        counters.record_button_presses(2);
        counters.record_voice_session(16_000);
        counters.record_voice_session(8_000);

        assert_eq!(
            counters.snapshot(),
            UsageCounterSnapshot {
                button_presses: 2,
                voice_sessions: 2,
                voice_samples: 24_000,
            }
        );
    }

    #[test]
    fn usage_events_capture_physical_voice_press_and_session() {
        let counters = UsageCounters::default();
        counters.record_button_press(RemoteButton::Back);
        counters.begin_voice_session(Some("微信".to_owned()));
        std::thread::sleep(std::time::Duration::from_millis(2));
        counters.finish_voice_session();
        counters.finish_voice_session();

        assert_eq!(counters.snapshot().button_presses, 2);
        assert_eq!(counters.snapshot().voice_sessions, 0);
        let events = counters.drain_usage_events();
        assert_eq!(events.len(), 3);
        assert!(matches!(
            &events[0],
            UsageEvent::ButtonPress { control, .. } if control == "button.back"
        ));
        assert!(matches!(
            &events[1],
            UsageEvent::ButtonPress { control, .. } if control == "voice"
        ));
        assert!(matches!(
            &events[2],
            UsageEvent::VoiceSession {
                duration_seconds,
                application_name,
                ..
            } if *duration_seconds > 0.0 && application_name.as_deref() == Some("微信")
        ));
        assert!(counters.drain_usage_events().is_empty());
    }

    #[test]
    fn stream_start_fallback_records_voice_usage_once_without_mic_open() {
        let counters = UsageCounters::default();
        // RC003 实测只发 0x04 STREAM_START；重复到达（或 MIC_OPEN 已先到）
        // 不能重复计一次按键。
        counters.ensure_voice_session_started(Some("微信".to_owned()));
        counters.ensure_voice_session_started(Some("不应覆盖".to_owned()));
        std::thread::sleep(std::time::Duration::from_millis(2));
        counters.finish_voice_session();

        assert_eq!(counters.snapshot().button_presses, 1);
        let events = counters.drain_usage_events();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0],
            UsageEvent::ButtonPress { control, .. } if control == "voice"
        ));
        assert!(matches!(
            &events[1],
            UsageEvent::VoiceSession {
                duration_seconds,
                application_name,
                ..
            } if *duration_seconds > 0.0 && application_name.as_deref() == Some("微信")
        ));
    }

    #[test]
    fn mic_open_then_stream_start_does_not_duplicate_voice_usage() {
        let counters = UsageCounters::default();
        counters.begin_voice_session(Some("微信".to_owned()));
        counters.ensure_voice_session_started(Some("微信".to_owned()));
        std::thread::sleep(std::time::Duration::from_millis(2));
        counters.finish_voice_session();

        assert_eq!(counters.snapshot().button_presses, 1);
        let events = counters.drain_usage_events();
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn usage_queue_drops_oldest_and_reports_overflow() {
        let counters = UsageCounters::default();
        for _ in 0..=MAX_PENDING_USAGE_EVENTS {
            counters.record_button_press_key("button.back");
        }

        assert_eq!(counters.take_dropped_usage_events(), 1);
        assert_eq!(counters.take_dropped_usage_events(), 0);
        assert_eq!(
            counters.drain_usage_events().len(),
            MAX_PENDING_USAGE_EVENTS
        );
    }

    /// 全按键支持链路测试的无副作用注入器：注入请求直接成功，不碰真实输入。
    #[cfg(windows)]
    struct NoopInjector;

    #[cfg(windows)]
    impl button_mapping::MappingInjector for NoopInjector {
        fn tap(&self, _chord: &send_input::KeyChord) -> Result<(), String> {
            Ok(())
        }
        fn scroll(
            &self,
            _direction: send_input::ScrollDirection,
            _steps: u16,
        ) -> Result<(), String> {
            Ok(())
        }
        fn mouse_click(&self, _kind: send_input::MouseClickKind) -> Result<(), String> {
            Ok(())
        }
        fn mouse_move(
            &self,
            _direction: send_input::MoveDirection,
            _distance: u16,
        ) -> Result<(), String> {
            Ok(())
        }
        fn launch_app(&self, _target: &str) -> Result<(), String> {
            Ok(())
        }
        fn focus_frontmost(&self) -> Result<(), String> {
            Ok(())
        }
        fn launch_app_and_focus(
            &self,
            _target: &str,
            _profile: Option<&crate::focus::AppFocusProfile>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String> {
            Ok(crate::focus::RecordedFocusTarget {
                control_type: "Edit".to_owned(),
                automation_id: "chat-input".to_owned(),
                ..Default::default()
            })
        }
        fn learn_focus_point(&self, _target: &str) -> Result<crate::focus::RecordedPoint, String> {
            Ok(crate::focus::RecordedPoint {
                x_ratio: 0.5,
                y_ratio: 0.5,
                window_width: 1200,
                window_height: 800,
                left_offset: Some(600),
                top_offset: Some(400),
                right_offset: Some(600),
                bottom_offset: Some(400),
            })
        }
    }

    /// 全按键支持开关的平台侧完整语义（离线复刻 2026-09-28 两次真机回归，
    /// Bugs/2026-09-28-enhanced-capture-targets-never-pushed.md）。
    ///
    /// 阳性对照一（第一次回归）：修复前 trait 路径翻转 enabled 位却不 store
    /// 原子量、目标集恒空，"enable 后目标集必须含已映射按键"红在真机死掉的环节。
    /// 阳性对照二（第二次回归）：开关若翻转 `mappings.enabled`，关闭态会把
    /// 映射引擎 / key_gate / Home/TV「遥控器优先」常驻抑制一并拆掉
    /// （`mapped_mask()` 在 enabled=false 时恒 0 → PERSISTENT_MASK 归零），
    /// 遥控器 TV 键原生 VK_OEM_3 泄漏成 `·` 字符——所以关闭后
    /// `mappings.enabled` 必须保持 true（原有逻辑继续接手）。
    #[cfg(windows)]
    #[test]
    fn enhanced_capture_enable_pushes_targets_and_disable_clears() {
        use std::sync::mpsc;

        let _gate_lock = key_gate::lock_gate_tests();
        let (sender, _receiver) = mpsc::channel();
        let dir = std::env::temp_dir().join(format!(
            "sayall-enhanced-capture-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let bridge = rc003_bridge::Rc003Bridge::start_in(dir.clone(), sender);
        let engine = ButtonMappingRuntime::new(
            Arc::new(NoopInjector),
            Arc::new(UsageCounters::default()),
            Arc::new(Mutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = engine.mappings();
        // UI「总开关」保存路径恒为 true；按键映射功能与逐键「自定义按键」解耦。
        mappings.enabled = true;
        mappings.actions.insert(
            raw_input::RemoteButton::Back,
            send_input::ButtonActions {
                long: send_input::ButtonAction::Shortcut {
                    chord: send_input::KeyChord {
                        keys: vec![send_input::KeyCode::Escape],
                    },
                },
                ..send_input::ButtonActions::default()
            },
        );
        // 2026-12-07 逐键「自定义按键」：只有 replace 集合里的键会被清键。
        // 同时钉住正反两侧——返回在集合里（且三键恒接管）；Home 已映射但不在
        // 集合里，绝不能出现在目标集（否则就是把键无声替换掉）。
        mappings.replace.insert(raw_input::RemoteButton::Back);
        mappings.actions.insert(
            raw_input::RemoteButton::Home,
            send_input::ButtonActions {
                long: send_input::ButtonAction::Shortcut {
                    chord: send_input::KeyChord {
                        keys: vec![send_input::KeyCode::Escape],
                    },
                },
                ..send_input::ButtonActions::default()
            },
        );
        engine.set_mappings(mappings);
        let atomic = Arc::new(AtomicBool::new(false));
        let hotkey = Mutex::new(Some(send_input::KeyChord {
            keys: vec![send_input::KeyCode::RightAlt],
        }));
        let tool = Mutex::new(Some(VoiceInputTool::Doubao));

        // 2026-12-03 回归：关闭后报告层语音合成也必须关闭。否则助手若因应用
        // 快速重启而存活，豆包在“全按键支持关闭”状态下仍会收到右 Alt；应用侧
        // 又因 owned_usages=0 走 SendInput，形成双路径（见
        // Bugs/2026-12-03-switch-off-residual-voice-synth.md）。
        bridge.set_voice_synth(Some(0x00E6));
        assert_eq!(bridge.voice_synth_usage_for_test(), Some(0x00E6));

        // 初始关闭：目标集与语音合成都必须为空。
        apply_enhanced_capture_state(&atomic, &engine, &bridge, &hotkey, &tool, false);
        let snapshot = bridge.snapshot();
        assert!(
            snapshot.target_usages.is_empty(),
            "关闭时不得有动态目标，实际 {:?}",
            snapshot.target_usages
        );
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            None,
            "关闭全按键支持必须关闭报告层语音键合成"
        );

        // 开启：已映射按键（返回=0x00F1，真机 first_edge 同值）与**恒接管的三键**
        // （返回/音量±，2026-10-13 现场反馈：零配置时按下也要有事件，卡片才高亮）
        // 必须一起进入目标集；豆包 + 右 Alt 的合成目标也要恢复。
        apply_enhanced_capture_state(&atomic, &engine, &bridge, &hotkey, &tool, true);
        let snapshot = bridge.snapshot();
        assert_eq!(
            snapshot.target_usages,
            vec![0x0080, 0x0081, 0x00F1],
            "enable 后目标集 = 三键 + 开了「自定义按键」的已映射按键"
        );
        assert!(
            !snapshot.target_usages.contains(&0x004A),
            "已映射但没开「自定义按键」的 Home 不得进目标集"
        );
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            Some(0x00E6),
            "开启后应按当前快捷键/工具恢复报告层合成"
        );
        assert!(
            atomic.load(Ordering::Relaxed),
            "原子量必须被 store——set_button_mappings 后续推送目标集时读它"
        );
        assert!(
            engine.mappings().enabled,
            "开启不得触碰映射功能总开关（映射引擎与 key_gate 配置保持原状）"
        );

        // 关闭：目标集清空、语音合成关闭，但映射功能总开关必须保持 true——原有
        // Raw Input + 键盘门控 + 遥控器优先常驻抑制逻辑继续接手。
        apply_enhanced_capture_state(&atomic, &engine, &bridge, &hotkey, &tool, false);
        let snapshot = bridge.snapshot();
        assert!(
            snapshot.target_usages.is_empty(),
            "disable 后目标集必须清空，实际 {:?}",
            snapshot.target_usages
        );
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            None,
            "disable 后语音合成必须保持关闭，不能因快捷键仍为右 Alt 而残留"
        );
        assert!(!atomic.load(Ordering::Relaxed));
        assert!(
            engine.mappings().enabled,
            "关闭全按键支持不得拆掉映射引擎/常驻抑制（真机 TV 键泄漏 `·` 的根因）"
        );

        drop(bridge);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 2026-11-15 修复的真实桥接级回归：暂停必须清空**实际下发**的目标集并
    /// 关闭语音合成；恢复必须按当前映射与「按住说话快捷键」重新下发。
    ///
    /// 纯函数与源码契约测试证明不了这一点。这里用 `Rc003Bridge::start_in` +
    /// 测试注入器走与 `WindowsPlatform::set_shortcut_capture_suspension` 相同的
    /// `apply_shortcut_capture_suspension` 实现，直接读 `BridgeSnapshot` 与桥内
    /// 合成目标。
    ///
    /// `SHORTCUT_CAPTURE_SUSPENDED` 是进程级全局（P2-3）：与 key_gate 测试共用
    /// 串行锁，并用 drop guard 复位，断言失败也不会把暂停态留给其他用例。
    #[cfg(windows)]
    #[test]
    fn shortcut_capture_suspension_drives_real_bridge_targets_and_synth() {
        use std::sync::mpsc;

        struct ResetSuspension;
        impl Drop for ResetSuspension {
            fn drop(&mut self) {
                SHORTCUT_CAPTURE_SUSPENDED.store(false, Ordering::Relaxed);
            }
        }

        let _gate_lock = key_gate::lock_gate_tests();
        let _reset = ResetSuspension;
        SHORTCUT_CAPTURE_SUSPENDED.store(false, Ordering::Relaxed);

        let (sender, _receiver) = mpsc::channel();
        let dir = std::env::temp_dir().join(format!(
            "sayall-suspension-bridge-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let bridge = rc003_bridge::Rc003Bridge::start_in(dir.clone(), sender);
        let engine = ButtonMappingRuntime::new(
            Arc::new(NoopInjector),
            Arc::new(UsageCounters::default()),
            Arc::new(Mutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = engine.mappings();
        mappings.enabled = true;
        mappings.replace.insert(raw_input::RemoteButton::Home);
        mappings.actions.insert(
            raw_input::RemoteButton::Home,
            send_input::ButtonActions {
                long: send_input::ButtonAction::Shortcut {
                    chord: send_input::KeyChord {
                        keys: vec![send_input::KeyCode::Escape],
                    },
                },
                ..send_input::ButtonActions::default()
            },
        );
        engine.set_mappings(mappings);

        let enabled = AtomicBool::new(true);
        let hotkey = Mutex::new(Some(send_input::KeyChord {
            keys: vec![send_input::KeyCode::RightAlt],
        }));
        let tool = Mutex::new(None);

        // 先建立「全按键支持已开启 + 语音合成已配置」的真实状态。
        apply_enhanced_capture_state(&enabled, &engine, &bridge, &hotkey, &tool, true);
        bridge.set_voice_synth(Some(0x00E6));
        assert_eq!(
            bridge.snapshot().target_usages,
            vec![0x0080, 0x0081, 0x00F1],
            "v1：报告层不再清键，开态目标集只剩三键（Home 由 D2 负责）"
        );
        assert_eq!(bridge.voice_synth_usage_for_test(), Some(0x00E6));

        apply_shortcut_capture_suspension(true, &enabled, &engine, &bridge, &hotkey, &tool);
        assert!(
            bridge.snapshot().target_usages.is_empty(),
            "暂停必须清空真实桥接目标"
        );
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            None,
            "暂停必须关闭语音键报告层合成"
        );

        apply_shortcut_capture_suspension(false, &enabled, &engine, &bridge, &hotkey, &tool);
        assert_eq!(
            bridge.snapshot().target_usages,
            vec![0x0080, 0x0081, 0x00F1],
            "恢复必须按当前映射重新下发目标（v1：仅三键）"
        );
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            Some(0x00E6),
            "恢复必须按当前按住说话快捷键重配合成"
        );

        // Typeless 必须关闭报告层合成：否则按住语音键只会在报告层产生一次
        // Right Alt 按下/抬起，Typeless 只会开始录音，不会结束。
        *lock(&tool) = Some(VoiceInputTool::Typeless);
        apply_shortcut_capture_suspension(false, &enabled, &engine, &bridge, &hotkey, &tool);
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            None,
            "Typeless 选中时报告层合成为关闭"
        );

        *lock(&tool) = Some(VoiceInputTool::Doubao);
        apply_shortcut_capture_suspension(false, &enabled, &engine, &bridge, &hotkey, &tool);
        assert_eq!(
            bridge.voice_synth_usage_for_test(),
            Some(0x00E6),
            "切回豆包后应恢复报告层合成"
        );

        drop(bridge);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_host_reports_unsupported_instead_of_fake_devices() {
        let platform = WindowsPlatform::default();
        assert_eq!(
            platform.scan_paired_remotes(),
            Err(PlatformError::UnsupportedPlatform)
        );
        assert!(!platform.snapshot().windows_api_available);
        assert_eq!(
            platform.connect_remote("device".to_owned()),
            Err(PlatformError::UnsupportedPlatform)
        );
        assert_eq!(
            platform.list_audio_endpoints(),
            Err(PlatformError::UnsupportedPlatform)
        );
        assert_eq!(platform.audio_snapshot().phase, AudioPhase::Unsupported);
    }

    /// Issue #367：启动/迁移恢复输入工具只能写“按下时兜底切换”的目标，
    /// 不能留下 `ime_align_pending`——否则主窗口第一次失焦就会用
    /// `TF_IPPMF_FORSESSION` 切换整个桌面的输入法。
    #[test]
    fn shortcut_capture_suspension_only_changes_effective_targets() {
        assert!(effective_enhanced_capture(true, false));
        assert!(!effective_enhanced_capture(true, true));
        assert!(!effective_enhanced_capture(false, false));
        assert!(!effective_enhanced_capture(false, true));
    }

    #[test]
    fn shortcut_capture_suspension_also_mutes_voice_synth() {
        let source = include_str!("lib.rs");
        let helper_start = source
            .find("fn apply_shortcut_capture_suspension(")
            .expect("suspension helper must exist");
        let helper_end = source[helper_start..]
            .find("impl WindowsPlatform {")
            .map(|offset| helper_start + offset)
            .expect("suspension helper must end before the platform impl");
        let block = &source[helper_start..helper_end];
        assert!(block.contains("set_voice_synth(None)"));
        assert!(block.contains("desired_voice_synth"));

        let method_start = source
            .find("pub fn set_shortcut_capture_suspension")
            .expect("suspension method must exist");
        let method_end = source[method_start..]
            .find("pub fn button_mappings")
            .map(|offset| method_start + offset)
            .expect("suspension method must end before button_mappings");
        assert!(
            source[method_start..method_end].contains("apply_shortcut_capture_suspension"),
            "the platform method must delegate to the tested helper"
        );

        let hotkey_start = source
            .find("pub fn set_voice_hold_hotkey")
            .expect("voice hold hotkey setter must exist");
        let hotkey_end = source[hotkey_start..]
            .find("pub fn restore_voice_input_tool")
            .map(|offset| hotkey_start + offset)
            .expect("voice hold hotkey setter must end before restore_voice_input_tool");
        assert!(
            source[hotkey_start..hotkey_end].contains("SHORTCUT_CAPTURE_SUSPENDED"),
            "changing the hotkey during capture must not re-enable the synth"
        );
        assert!(
            source[hotkey_start..hotkey_end].contains("enhanced_capture_enabled"),
            "changing the hotkey while capture is off must not re-enable the synth"
        );
    }

    /// 2026-12-03 评审：策略写入口必须共用一把锁，否则保存快捷键/工具/映射
    /// 时读到的旧开关值可能在关闭/暂停之后把旧状态写回去。
    #[test]
    fn enhanced_capture_policy_writes_are_serialized() {
        let source = include_str!("lib.rs");
        // 拆开字符串，避免把测试自身的断言文本也数进去。
        let needle = concat!("lock(&ENHANCED_CAPTURE", "_POLICY_LOCK)");
        let lock_calls = source.matches(needle).count();
        assert!(
            lock_calls >= 5,
            "策略写入口必须共用 ENHANCED_CAPTURE_POLICY_LOCK，实际 {lock_calls} 处"
        );
    }

    #[test]
    fn typeless_disables_report_layer_voice_synthesis() {
        let right_alt = Some(send_input::KeyChord {
            keys: vec![send_input::KeyCode::RightAlt],
        });
        assert_eq!(
            desired_voice_synth(right_alt.clone(), Some(VoiceInputTool::Doubao), true, false),
            Some(0x00E6)
        );
        assert_eq!(
            desired_voice_synth(
                right_alt.clone(),
                Some(VoiceInputTool::Typeless),
                true,
                false
            ),
            None,
            "Typeless 的双点按不能与报告层按住合成叠加"
        );
        assert_eq!(
            desired_voice_synth(right_alt, None, true, false),
            Some(0x00E6),
            "未选工具时保持旧行为"
        );
    }

    /// 2026-12-03 回归：关闭全按键支持或录入暂停时，报告层语音键合成必须
    /// 一律关闭。修复前 `desired_voice_synth` 只看快捷键/工具，助手残留时
    /// 关闭态仍会把 F5 改成右 Alt（豆包“关着也能用”，应用侧却走 SendInput）。
    #[test]
    fn capture_off_or_suspended_disables_report_layer_voice_synthesis() {
        let right_alt = Some(send_input::KeyChord {
            keys: vec![send_input::KeyCode::RightAlt],
        });
        assert_eq!(
            desired_voice_synth(
                right_alt.clone(),
                Some(VoiceInputTool::Doubao),
                false,
                false
            ),
            None,
            "开关关闭时不得下发报告层合成"
        );
        assert_eq!(
            desired_voice_synth(right_alt.clone(), Some(VoiceInputTool::Doubao), true, true),
            None,
            "快捷键录入暂停时不得下发报告层合成"
        );
        assert_eq!(
            desired_voice_synth(right_alt, Some(VoiceInputTool::Doubao), false, true),
            None,
            "关闭且暂停时同样不得下发"
        );
    }

    #[test]
    fn restoring_voice_tool_clears_pending_alignment() {
        let tool = std::sync::Mutex::new(Some(VoiceInputTool::Wechat));
        let pending =
            std::sync::Mutex::new(Some((VoiceInputTool::Wechat, std::time::Instant::now())));

        WindowsPlatform::apply_restored_voice_tool(&tool, &pending, Some(VoiceInputTool::Doubao));

        assert_eq!(*lock(&tool), Some(VoiceInputTool::Doubao));
        assert!(
            lock(&pending).is_none(),
            "恢复工具不得保留待对齐布防，否则失焦会切整个桌面"
        );
    }

    /// 2026-11-25：慢快照只在达到阈值时落一行，且每段耗时逐项可读。
    /// 现场需要区分"主线程排队"（前端 poll 行）与"快照内部某个子系统阻塞"（本行）。
    #[cfg(windows)]
    #[test]
    fn slow_runtime_snapshot_note_only_logs_at_threshold() {
        assert!(slow_runtime_snapshot_note(999, 1, 2, 3, 4, 5, 6).is_none());
        let note = slow_runtime_snapshot_note(1_000, 1, 2, 3, 4, 5, 6)
            .expect("threshold must produce a note");
        assert!(note.contains("terminal_result=slow"));
        assert!(note.contains("elapsed_ms=1000"));
        assert!(note.contains("connection_ms=1"));
        assert!(note.contains("audio_ms=2"));
        assert!(note.contains("raw_input_ms=3"));
        assert!(note.contains("send_input_ms=4"));
        assert!(note.contains("button_mapping_ms=5"));
        assert!(note.contains("voice_priority_ms=6"));
    }
}
