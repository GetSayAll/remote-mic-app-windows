use button_mapping::{ButtonMappingRuntime, ButtonMappingSnapshot, MappingInjector};
use raw_input::{RawInputPhase, RawInputSnapshot, RemoteButton};
use sayall_core::settings::{ChromecastVoiceMode, VoiceInputTool};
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
mod chromecast_voice;
/// 常用语（内置内容、用户副本、五键分配、面板期认领与插入事务；纯逻辑，跨平台可单测）：
/// 平台实现见 `clipboard_windows` 与 `phrase_insert_windows`。
pub mod common_phrases;
pub mod compatibility;
/// RC003 D2 改绑生命周期守卫（采集器专用；状态机跨平台可单测）。
pub mod d2_binding;
/// 应用内一键导出诊断包（设置页入口；服务日志目录对安装用户只读收集）。
pub mod diagnostic_bundle;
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
pub mod foreground_relay;
#[cfg(windows)]
pub mod graceful_exit;
/// 输入法是否响应 SendInput 语音快捷键的录音会话探测（未响应时回退虚拟 HID）。
pub mod ime_capture_probe;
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
pub mod phone_service;
#[cfg(windows)]
pub mod phone_voice;
/// RC003 三键 ETW 派发管线与 §5.10 owner 交接（Phase 2 Stage 2）。
#[cfg(windows)]
pub mod rc003_etw_pipeline;
/// 中继管道公共件（token/管道 DACL），手机语音与 ETW 中继共用。
#[cfg(windows)]
pub mod relay_common;
/// 动作注入的 SYSTEM 服务通道（D2 × UIPI：管理员窗口由服务经虚拟 HID 提交）。
#[cfg(windows)]
pub mod service_inject;
/// Windows 系统浅色/深色模式切换（组合动作「切换深色模式」步骤）。
pub mod system_appearance;
/// VB-CABLE 安装检测（服务键；端点是否出现由调用方另行判断）。
pub mod vb_cable;
/// 语音输入后的剪贴板变化诊断：不再自动补粘贴（2026-12-31），只记一行 skipped 日志。
pub mod voice_clipboard_paste;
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
    clear_voice_terminal_reason, diagnostic_log_directory, gatt_note, initialize_diagnostic_log,
    note_voice_terminal_failure, note_voice_terminal_reason, record_public_diagnostic_line,
    take_voice_terminal_failures, take_voice_terminal_reason, DiagnosticLogMetadata,
    VoiceTerminalFailure,
};
#[cfg(windows)]
mod ime;
#[cfg(windows)]
pub use ime::{restore_input_method_after_capture, suspend_input_method_for_capture};
pub mod ime_switch;
pub use transcript_capture::{
    new_session_id, CaptureSnapshot, CaptureText, CaptureTimings, CapturedTranscript,
    ResolvedTranscriptApplication, SnapshotError, SnapshotProvider, TranscriptCaptureRuntime,
    UnsupportedSnapshotProvider,
};
#[cfg(windows)]
pub use transcript_capture_windows::{
    repair_transcript_allowed_applications, resolve_transcript_application,
};

/// 非 Windows 平台不提供应用选择器解析（仿真/单元测试不需要）。
#[cfg(not(windows))]
pub fn resolve_transcript_application(
    _target: &str,
    _fallback_name: &str,
) -> Result<ResolvedTranscriptApplication, String> {
    Err("应用选择仅在 Windows 上可用".to_owned())
}

#[cfg(not(windows))]
pub fn repair_transcript_allowed_applications(
    applications: Vec<sayall_core::AllowedTranscriptApplication>,
) -> Vec<sayall_core::AllowedTranscriptApplication> {
    applications
}

/// 本次开机的引导类型与「快速启动」开关状态（只读取证，2026-10-20）。
/// 现场背景：hiberboot 开机后部分蓝牙适配器带旧固件状态，链路反复断开。
pub mod boot_type;
pub mod chromecast;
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
/// 和弦点按后的修饰键解粘保险（2026-12-14 现场：注入 UP 未落地时，
/// 键盘字母全部变成组合键）。见模块头。
#[cfg(windows)]
mod modifier_insurance;
/// 卡键观测：后台采样修饰键系统键态，异常按住/幽灵按住落盘（只观测）。
#[cfg(windows)]
pub mod modifier_watch;
/// 本机的原生系统架构（x64 / arm64），与"本进程的仿真架构"区分开。
pub mod os_arch;
/// 鼠标连续移动 PoC（issue #407）：方向键按住时的速度积分状态机。
pub mod pointer_motion;
#[cfg(windows)]
mod power;
pub mod raw_input;
#[cfg(windows)]
mod raw_input_windows;
#[cfg(any(windows, test))]
mod reconnect;
/// 「应用正在用的那支遥控器」的单一来源（2026-10-13）：把 BLE 会话的地址发布给
/// Raw Input 绑定与 D2 采集器，用来消解"两台同型号遥控器同时在线"造成的歧义。
/// 跨平台可编译（便于单测）；非 Windows 上没有消费者。
#[cfg_attr(not(windows), allow(dead_code))]
pub mod remote_target;
#[cfg(windows)]
mod resource_probe;
/// 本机脚本执行器（PowerShell / 批处理；受本机授权约束，输出截断 64 KiB）。
pub mod script_runner;
pub mod scroll_region;
#[cfg(windows)]
pub mod scroll_region_windows;
pub mod send_input;
/// 真实注入运行时（2026-09-06 起 pub：预设注入链路真机验证探针
/// examples/preset_inject_probe.rs 需复用与映射引擎完全相同的管线）。
#[cfg(windows)]
pub mod send_input_windows;
/// 音量键在提权窗口前台的系统音量兜底（UIPI 丢弃 SendInput 且服务虚拟键盘无 Consumer 页）。
pub mod system_volume;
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

/// 多遥控器（2026-12-31）：Windows 当前已配对蓝牙 LE 设备的身份摘要。
/// 仅用于启动时回填离线卡片的型号/系统名与清理已删除配对的旧记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedBluetoothDevice {
    pub model: RemoteModel,
    pub name: String,
}

/// 多遥控器（2026-12-31）：枚举 Windows 当前已配对的蓝牙 LE 设备
/// （key = `device_token(id)`，与记住列表/快照同一口径）。返回 `None` 表示
/// 无法可靠判断（蓝牙未开启、适配器不可用或 WinRT 查询失败）——调用方不得
/// 据此清理记住的遥控器，避免把"蓝牙暂时关闭"误判成"用户删除了所有配对"。
pub fn paired_bluetooth_devices(
) -> Option<std::collections::BTreeMap<String, PairedBluetoothDevice>> {
    #[cfg(windows)]
    {
        ble::paired_bluetooth_devices()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 设备身份的**稳定短令牌**：FNV-1a 64 取低 32 位、8 位十六进制。
///
/// 用途只有一个——让界面把"扫描列表里的这一行"与"运行时当前连着的设备"对齐
/// （2026-10-13 现场：两支遥控器在 Windows 里同名，行与连接状态无法对应）。
/// 它不是安全边界、也不进日志：与 `LOGGING.md` 的脱敏口径一致（只做不可逆的短标识）。
/// 归一化大小写与首尾空白——注册表实例 id 是大写、Raw Input 路径是小写，同一台设备
/// 在不同来源里的写法必须得到同一个令牌。
/// 多遥控器（2026-12-24）：设备 id → BLE 地址 token（12 位十六进制小写）。
/// 用于按设备存取按键映射（与按键引擎的设备通道键一致）；解析不出返回 None。
pub fn remote_address_token(device_id: &str) -> Option<String> {
    #[cfg(windows)]
    {
        crate::bluetooth_address_from_device_id(device_id).map(crate::remote_target::address_token)
    }
    #[cfg(not(windows))]
    {
        let _ = device_id;
        None
    }
}

/// 按设备 id 查询已知型号（连接早期登记，断开后仍保留在进程内型号表）。
/// 多遥控器：保存映射时用于判断是否需要同步旧版全局 legacy 映射文件。
pub fn remote_model_for_device_id(device_id: &str) -> Option<RemoteModel> {
    #[cfg(windows)]
    {
        let address = crate::bluetooth_address_from_device_id(device_id)?;
        crate::ble::remote_model_for_address(address)
    }
    #[cfg(not(windows))]
    {
        let _ = device_id;
        None
    }
}

/// 启动恢复前回填上次记住的型号/系统名：离线卡片（尤其 Chromecast）与排序
/// 不必等重新连上才恢复正确身份。
pub fn seed_remote_identity(device_id: &str, model: Option<RemoteModel>, name: Option<&str>) {
    #[cfg(windows)]
    {
        let Some(address) = crate::bluetooth_address_from_device_id(device_id) else {
            return;
        };
        if let Some(model) = model.filter(|model| *model != RemoteModel::Unknown) {
            crate::ble::note_remote_model(address, model);
        }
        if let Some(name) = name {
            crate::ble::note_remote_name(address, name);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (device_id, model, name);
    }
}

/// 按设备 id 查询最近读到的蓝牙名（连接早期登记，离线/重启恢复时回填）。
pub fn remote_name_for_device_id(device_id: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let address = crate::bluetooth_address_from_device_id(device_id)?;
        crate::ble::remote_name_for_address(address)
    }
    #[cfg(not(windows))]
    {
        let _ = device_id;
        None
    }
}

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
    /// Google Chromecast Remote (ATVV v1.0 voice + ETW vendor-key buttons).
    Chromecast,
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
            Self::Chromecast => "chromecast",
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
/// 语音输入工具能出语音条却转写不出文字。这里只发布观测结果，不据此自动断开任何设备；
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
    /// 本次重连是否由「系统睡眠恢复」发起（2026-12-11 用户现场）。
    /// 睡眠唤醒后遥控器往往只是睡着了，界面的「删除配对」语言会误导用户；
    /// 该标记只在重连链上存在：连接成功、主动连接或新进程启动都回到 `false`。
    #[serde(default)]
    pub resumed_from_sleep: bool,
    /// 最近一次连接失败是否为 Windows 拒绝访问 GATT（`gatt_access_denied`，issue #621）。
    /// 现场：链路 connected、普通按键正常，但特征枚举持续被拒；界面据此在
    /// 按键通道就绪的情况下也给出删除配对重配的排查卡。连接成功、主动断开
    /// 或非该错误的失败都会清零。
    #[serde(default)]
    pub gatt_access_denied: bool,
}

/// 多遥控器（2026-12-24）：界面多设备卡片用的每设备快照。
/// `token` 与 `PairedRemote.token` / `ConnectionSnapshot.remote_token` 同一套
/// `device_token`；`active` = 当前活动设备（最近连接/按键/语音操作的那支）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDeviceSnapshot {
    pub device_id: String,
    pub token: String,
    pub active: bool,
    pub connection: ConnectionSnapshot,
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
            resumed_from_sleep: false,
            gatt_access_denied: false,
        }
    }
}

#[derive(Clone)]
pub struct WindowsPlatform {
    usage: Arc<UsageCounters>,
    voice_hold_hotkey: Arc<Mutex<Option<send_input::KeyChord>>>,
    voice_input_tool: Arc<Mutex<Option<VoiceInputTool>>>,
    chromecast_voice_mode: Arc<Mutex<ChromecastVoiceMode>>,
    chromecast_voice_modes: Arc<Mutex<std::collections::BTreeMap<String, ChromecastVoiceMode>>>,
    /// 语音增益（dB，0–24）：BLE 工作线程每批音频前读取，改动下一批即生效
    /// （对齐 Mac 逐帧读 `settings.gainDB` 的语义）。持久化由设置层负责。
    gain_db: Arc<Mutex<f32>>,
    #[cfg(windows)]
    button_mapping: Arc<ButtonMappingRuntime>,
    /// 组合动作运行时（引擎 RunMacro 手势与 UI 测试入口共用）。
    macro_runtime: Arc<macro_runtime::MacroRuntime>,
    /// 本机脚本授权（默认关闭；启动时由设置层绑定 `script-authorization.json`）。
    script_authorization: Arc<sayall_core::ScriptAuthorization>,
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
    /// Phase 3：ETW 管线依赖（环境门禁启动一次；生产门控经
    /// [`Self::start_rc003_etw_production`] 延迟启动一次）。
    #[cfg(windows)]
    etw_pipeline: Arc<rc003_etw_pipeline::PipelineDeps>,
    #[cfg(windows)]
    etw_production_started: Arc<AtomicBool>,
    /// 本次运行内已收到完整 0x0064 键盘报告（设置层用于消除待重启误报）。
    #[cfg(windows)]
    bthport_key_report_seen: Arc<AtomicBool>,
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

/// 安装器的手机语音服务部署结果（用户可读状态文件）落一行到诊断日志：
/// "语音键没反应"时不必再从安装日志倒推（2026-12-13 客户现场）。
#[cfg(windows)]
fn log_phone_service_installer_status() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let path = std::path::PathBuf::from(local)
        .join("SayAll")
        .join("phone-service-status.txt");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return;
    };
    let mut flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() > 160 {
        // 状态文件由安装器生成（ASCII），但被手工改坏时也不能 panic：
        // 只在字符边界截断。
        let cut = (0..=160)
            .rev()
            .find(|index| flat.is_char_boundary(*index))
            .unwrap_or(0);
        flat.truncate(cut);
    }
    if !flat.is_empty() {
        gatt_note(format!("phone_voice_service installer_status=\"{flat}\""));
    }
}

impl Default for WindowsPlatform {
    fn default() -> Self {
        let usage = Arc::new(UsageCounters::default());
        let voice_hold_hotkey = Arc::new(Mutex::new(None));
        let voice_input_tool = Arc::new(Mutex::new(None));
        let chromecast_voice_mode = Arc::new(Mutex::new(ChromecastVoiceMode::default()));
        let chromecast_voice_modes = Arc::new(Mutex::new(std::collections::BTreeMap::new()));
        let gain_db = Arc::new(Mutex::new(0.0));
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
            let script_authorization = Arc::new(sayall_core::ScriptAuthorization::in_memory());
            let macro_source: Arc<dyn macro_runtime::MacroStepperSource> =
                Arc::new(macro_runtime::WindowsMacroStepperSource::new(
                    Arc::clone(&injector),
                    {
                        let profiles = Arc::clone(&macro_focus_profiles);
                        Arc::new(move |target: &str| {
                            let profiles = profiles
                                .read()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            crate::button_mapping::focus_profile_for_target(&profiles, target)
                        })
                    },
                    Arc::clone(&script_authorization),
                ));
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
            let transcript_snapshot_provider =
                Arc::new(transcript_capture_windows::WindowsSnapshotProvider::default());
            let transcript_capture = Arc::new(transcript_capture::TranscriptCaptureRuntime::new(
                transcript_snapshot_provider.clone(),
                transcript_capture::CaptureTimings::default(),
            ));
            transcript_snapshot_provider
                .set_application_allow_list(transcript_capture.application_allow_list());
            // 设备级虚拟键盘（机器级 broker）。手机语音与实体遥控器语音共用同一
            // 中继宿主；未安装服务（无 token）时为 None，实体语音按 §5.11 留在
            // 旧路径或明确不可用。
            let virtual_hid = phone_hid::PhoneRelayHost::shared()
                .map(|host| host as Arc<dyn phone_voice::VirtualHidTrigger>);
            // 管理员窗口（UIPI）下的动作注入通道：与语音中继同源的鉴权管道，
            // 服务反连后用虚拟 HID 提交和弦。未安装服务（无 token）时为 None，
            // 注入路径自动维持现状（SendInput）。
            let _ = service_inject::ServiceInjectHost::shared();
            log_phone_service_installer_status();
            let runtime = Arc::new(ble::BleRuntime::new(
                Arc::clone(&audio),
                Arc::clone(&usage),
                Arc::clone(&send_input),
                Arc::clone(&voice_hold_hotkey),
                Arc::clone(&voice_input_tool),
                Arc::clone(&chromecast_voice_mode),
                Arc::clone(&chromecast_voice_modes),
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
            // 「三键默认开启」（2026-12-05）：安装授权即开启（默认 true）。
            let three_key_capture_enabled = Arc::new(AtomicBool::new(true));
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
            let bthport_key_report_seen = Arc::new(AtomicBool::new(false));
            let attach_rediscover_runtime = Arc::clone(&runtime);
            let attach_bound = Arc::clone(&etw_bound);
            let attach_intent = Arc::clone(&three_key_capture_enabled);
            // 看门狗常驻（2026-12-22）：只拉起一次，绑定成功后继续监视；后续
            // 中继重连 attach 不再重复起线程。
            let attach_watchdog_started = Arc::new(AtomicBool::new(false));
            let etw_on_attach: crate::bthport_etw_relay::AttachNotify = Arc::new(move || {
                if attach_watchdog_started.swap(true, Ordering::Relaxed) {
                    return;
                }
                let runtime = Arc::clone(&attach_rediscover_runtime);
                let bound = Arc::clone(&attach_bound);
                let intent = Arc::clone(&attach_intent);
                let spawned = std::thread::Builder::new()
                    .name("etw-attach-rebind".to_owned())
                    .spawn(move || {
                        etw_rebind_watchdog(&runtime, &bound, &intent);
                    });
                if spawned.is_err() {
                    attach_watchdog_started.store(false, Ordering::Relaxed);
                }
            });
            // D2 改绑保持许可：只有 ETW 管线真正接管派发（owner=etw）时才为真；
            // 意图管道只在为真时上报遥控器地址（否则空目标让采集器恢复原生键盘）。
            let d2_rebind_allowed = Arc::new(AtomicBool::new(false));
            // Chromecast ETW 按键活动唤醒：A3 FW 26.0 按键只走 ETW，没有 Raw
            // Input/HID arrival，恢复预算耗尽后靠这个回调唤醒 GATT 链路。
            let cast_wake_runtime = Arc::clone(&runtime);
            let etw_on_cast_activity: Arc<dyn Fn(Option<u64>) + Send + Sync> =
                Arc::new(move |address| {
                    cast_wake_runtime.wake_cast_activity_for(address);
                });
            let etw_pipeline = Arc::new(rc003_etw_pipeline::PipelineDeps {
                // 2026-12-05：三键意图（默认开启）。
                intent: Arc::clone(&three_key_capture_enabled),
                engine: button_mapping.sender(),
                ble_state: runtime.state_handle(),
                bound: etw_bound,
                raw_input_snapshot: Arc::clone(&raw_input_snapshot),
                on_attach: Some(etw_on_attach),
                key_report_seen: Arc::clone(&bthport_key_report_seen),
                d2_rebind_allowed: Arc::clone(&d2_rebind_allowed),
                on_cast_activity: Some(etw_on_cast_activity),
            });
            rc003_etw_pipeline::spawn_from_env(&etw_pipeline);
            // 生产意图通道：本进程持有按 PID 命名的意图管道，采集器校验属主
            //（relay.allow 路径 + SHA-256）后才保持 D2 改绑；进程退出即恢复。
            // v1 常开（无用户开关）；管道只在采集器可用且 ETW 接管派发时才
            // 产生实际改绑（ETW 丢失/未就绪时 fail-open 回原生键盘）。
            if crate::d2_binding::clear_legacy_intent_file() {
                ble::gatt_note("d2_intent legacy_file=removed".to_owned());
            }
            match crate::d2_binding::start_intent_server(Arc::clone(&d2_rebind_allowed)) {
                Ok(()) => ble::gatt_note("d2_intent channel=pipe result=ok".to_owned()),
                Err(reason) => {
                    ble::gatt_note(format!("d2_intent channel=pipe result=err reason={reason}"));
                }
            }
            // 遥控器 HID 活动通知接线（断连时遥控器醒来按键 → 立即重连）。
            let wake_runtime = Arc::clone(&runtime);
            key_suppressor::set_remote_hid_activity_notify(Box::new(move |address| {
                wake_runtime.wake_reconnect_for(address);
            }));
            // 遥控器 HID 接口重新出现接线（PnP `GIDC_ARRIVAL` → 立即重连）。
            // 与上面按键触发同源同理，但更早：设备一上线就重试，不必等
            // 用户先按一下，也不必等退避到期。
            let arrived_runtime = Arc::clone(&runtime);
            raw_input_windows::set_device_arrived_notify(Box::new(move |address| {
                arrived_runtime.notify_remote_device_arrived_for(address);
            }));
            Self {
                usage,
                voice_hold_hotkey,
                voice_input_tool,
                chromecast_voice_mode,
                chromecast_voice_modes,
                gain_db,
                button_mapping,
                macro_runtime,
                script_authorization,
                macro_focus_profiles,
                raw_input_snapshot,
                voice_key_suppressor,
                key_gate,
                runtime,
                voice_priority,
                audio,
                raw_input,
                etw_pipeline,
                etw_production_started: Arc::new(AtomicBool::new(false)),
                bthport_key_report_seen,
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
            let script_authorization = Arc::new(sayall_core::ScriptAuthorization::in_memory());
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
                chromecast_voice_mode,
                chromecast_voice_modes,
                gain_db,
                button_mapping,
                macro_runtime,
                script_authorization,
                raw_input_snapshot,
                transcript_capture,
            }
        }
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

    /// 更新「按住说话快捷键」。语音键注入由应用侧（SendInput / 设备级虚拟键盘）
    /// 完成，不再联动已退役的报告层合成。
    pub fn set_voice_hold_hotkey(&self, hotkey: Option<send_input::KeyChord>) {
        // 诊断时间基线（2026-10-09）：按下时"距快捷键变更多久"进 `voice_attempt`；
        // 任何一次 set 都算（含清空与启动时的配置装载）。
        ime::note_hotkey_change();
        *lock(&self.voice_hold_hotkey) = hotkey;
    }

    pub fn restore_voice_input_tool(&self, tool: Option<VoiceInputTool>) {
        ime::note_tool_select();
        *lock(&self.voice_input_tool) = tool;
        crate::ble::gatt_note(format!(
            "ime_tool_select action=restored tool={}",
            ime::tool_label(tool)
        ));
    }

    pub fn set_voice_input_tool(&self, tool: Option<VoiceInputTool>) {
        ime::note_tool_select();
        *lock(&self.voice_input_tool) = tool;
    }

    pub fn set_auto_switch_input_method(
        &self,
        enabled: bool,
        target_id: Option<String>,
        restore: bool,
    ) {
        ime_switch::configure(ime_switch::AutoSwitchConfig {
            enabled,
            target_id,
            restore,
        });
    }

    pub fn voice_input_tool(&self) -> Option<VoiceInputTool> {
        *lock(&self.voice_input_tool)
    }

    pub fn set_chromecast_voice_mode(&self, mode: ChromecastVoiceMode) {
        *lock(&self.chromecast_voice_mode) = mode;
    }

    pub fn set_chromecast_voice_mode_for(&self, device_token: &str, mode: ChromecastVoiceMode) {
        let token = device_token.trim().to_ascii_lowercase();
        if token.is_empty() {
            return;
        }
        lock(&self.chromecast_voice_modes).insert(token, mode);
    }

    pub fn set_chromecast_voice_modes(
        &self,
        modes: std::collections::BTreeMap<String, ChromecastVoiceMode>,
    ) {
        *lock(&self.chromecast_voice_modes) = modes;
    }

    pub fn chromecast_voice_mode(&self) -> ChromecastVoiceMode {
        *lock(&self.chromecast_voice_mode)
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

    /// 回眸允许的 App 列表（主/候选身份哈希与 AUMID）。未允许的 App 不读取、不保存。
    pub fn set_transcript_allowed_applications(
        &self,
        applications: Vec<sayall_core::AllowedTranscriptApplication>,
    ) {
        self.transcript_capture
            .set_allowed_applications(applications);
    }

    /// 当前回眸允许列表是否仍允许该应用键（落盘前撤销兜底用）。
    pub fn is_transcript_application_allowed(&self, application_key: &str) -> bool {
        self.transcript_capture
            .is_application_allowed(application_key)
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

    /// 本机脚本授权句柄（IPC 层读取状态/授权/开关时用）。
    pub fn script_authorization(&self) -> Arc<sayall_core::ScriptAuthorization> {
        Arc::clone(&self.script_authorization)
    }

    /// Phase 3：生产 ETW 采集是否已启动（诊断读取；非 Windows 恒 false）。
    pub fn rc003_etw_production_started(&self) -> bool {
        #[cfg(windows)]
        {
            self.etw_production_started
                .load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// 本次运行内是否已收到完整（未截断）的遥控器键盘报告——证明按键采集
    /// 已实际生效（非 Windows 恒 false）。
    pub fn bthport_sensitive_reports_observed(&self) -> bool {
        #[cfg(windows)]
        {
            self.bthport_key_report_seen
                .load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(windows))]
        {
            false
        }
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

    pub fn button_mappings(&self) -> send_input::ButtonMappings {
        // 多遥控器（2026-12-24）：当前活动设备有独立映射时返回它（按键页展示
        // 与编辑的就是当前设备的映射）；否则回落全局默认映射。
        #[cfg(windows)]
        {
            if let Some(token) = self.active_remote_token() {
                if let Some(mappings) = self.button_mapping.device_mapping(&token) {
                    return mappings;
                }
            }
        }
        self.button_mapping.mappings()
    }

    /// 多遥控器：当前活动设备（hub）的 BLE 地址 token。
    #[cfg(windows)]
    fn active_remote_token(&self) -> Option<String> {
        self.runtime
            .device_snapshots()
            .into_iter()
            .find(|device| device.active && !device.device_id.is_empty())
            .and_then(|device| remote_address_token(&device.device_id))
    }

    /// 多遥控器（2026-12-24）：全量下发按设备的按键映射（按键引擎热更新）。
    pub fn set_device_mappings(
        &self,
        mappings: std::collections::BTreeMap<String, send_input::ButtonMappings>,
    ) {
        #[cfg(windows)]
        {
            self.button_mapping.set_device_mappings(mappings);
        }
        #[cfg(not(windows))]
        {
            let _ = mappings;
        }
    }

    /// 多遥控器（2026-12-24）：手动切换当前活动设备（并同步 Raw Input/ETW 的活动地址）。
    pub fn set_active_remote_device(
        &self,
        device_id: String,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            let snapshot = self.runtime.set_active_device(device_id.clone())?;
            if let Some(address) = crate::bluetooth_address_from_device_id(&device_id) {
                let token = crate::remote_target::address_token(address);
                if crate::remote_target::is_connected_token(&token) {
                    crate::remote_target::set_active(Some(address));
                } else {
                    // 离线卡片只能切编辑/展示焦点，不得把已断开设备重新加入
                    // 已连接集合（否则 Chromecast 断连后的残留按键会再次生效）。
                    crate::remote_target::set_active(None);
                }
            }
            Ok(snapshot)
        }
        #[cfg(not(windows))]
        {
            let _ = device_id;
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    /// 启动恢复初始活动设备：同步 remote_target，但不算用户手动离线选择。
    pub fn restore_active_remote_device(
        &self,
        device_id: String,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            let snapshot = self.runtime.set_active_device_initial(device_id.clone())?;
            if let Some(address) = crate::bluetooth_address_from_device_id(&device_id) {
                crate::remote_target::set_active(Some(address));
            }
            Ok(snapshot)
        }
        #[cfg(not(windows))]
        {
            let _ = device_id;
            Err(PlatformError::UnsupportedPlatform)
        }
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
            // 多遥控器（2026-12-24）：加入已连接集合（不再覆盖其他设备），并设为
            // 当前活动设备；其他设备保持连接。
            let address = crate::bluetooth_address_from_device_id(&device_id);
            if let Some(address) = address {
                crate::remote_target::add_connected(address);
                crate::remote_target::set_active(Some(address));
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
            self.runtime.disconnect(None)
        }

        #[cfg(not(windows))]
        {
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    /// 多遥控器（2026-12-24）：断开指定设备（其他设备不受影响）。
    pub fn disconnect_remote_device(
        &self,
        device_id: String,
    ) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            self.runtime.disconnect(Some(device_id))
        }

        #[cfg(not(windows))]
        {
            let _ = device_id;
            Err(PlatformError::UnsupportedPlatform)
        }
    }

    /// 多遥控器（2026-12-24）：所有已记住/已连接设备的快照（界面多设备卡片）。
    pub fn remote_device_snapshots(&self) -> Vec<RemoteDeviceSnapshot> {
        #[cfg(windows)]
        {
            self.runtime.device_snapshots()
        }

        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }

    pub fn restore_remote(&self, device_id: String) -> Result<ConnectionSnapshot, PlatformError> {
        #[cfg(windows)]
        {
            // 启动时按已保存的选择立刻发布（同 `connect_remote` 的理由）：
            // 不等会话 Ready，Raw Input 就能在"两支同型号同时在位"时绑对那一支。
            // 多遥控器（2026-12-24）：多台设备都要进集合（恢复按活动设备优先的顺序调用）。
            let address = crate::bluetooth_address_from_device_id(&device_id);
            if let Some(address) = address {
                crate::remote_target::add_connected(address);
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
            | "chromecast remote"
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
        "chromecastremote" => RemoteModel::Chromecast,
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

/// 界面「推荐」判据的 Rust 版本：只认能把声音送到 CABLE Output 的经典/16 通道
/// 渲染端点（与 `src/lib/bridge.ts` 的 `isRecommendedVoiceEndpoint` 一致）；
/// VB-CABLE A/B 不带 "VB-Audio Virtual Cable"，不算推荐。
pub fn is_recommended_voice_endpoint_name(raw_name: &str) -> bool {
    let normalized = raw_name.trim().to_lowercase();
    normalized.contains("vb-audio virtual cable")
        && (normalized.contains("cable input") || normalized.contains("cable in"))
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

/// 三键 ETW 绑定补偿的计时锚点等待上限：链路迟迟不 Ready（例如一直连不上）
/// 时退回中继 attach 时刻，不让看门狗永久沉默。
#[cfg(windows)]
const ETW_ANCHOR_WAIT: std::time::Duration = std::time::Duration::from_secs(20);
/// 链路 Ready 之后的绑定宽限。
///
/// 旧实现从中继 attach 起算固定 3 秒，但 attach 往往早于链路建立与发现
/// （2026-12-12 真机：attach≈45.7、Ready 48.6、绑定 49.9）——看门狗在绑定前
/// 456ms 到期，把一条健康链路拆了重建，界面「绿→黄→绿」闪一次。
#[cfg(windows)]
const ETW_REBIND_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
/// 软重试窗口：补一次无缓存服务刷新后，观察多久再决定是否拆链。
#[cfg(windows)]
const ETW_SOFT_REFRESH_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(windows)]
const ETW_WATCHDOG_TICK: std::time::Duration = std::time::Duration::from_millis(200);
/// 绑定丢失后拆链重建的退避：30 秒起步，逐次翻倍，封顶 5 分钟。
#[cfg(windows)]
const ETW_REBIND_COOLDOWN_BASE: std::time::Duration = std::time::Duration::from_secs(30);
#[cfg(windows)]
const ETW_REBIND_COOLDOWN_CAP: std::time::Duration = std::time::Duration::from_secs(300);

/// 看门狗下一步（纯逻辑，单测覆盖）。`since_soft_refresh` 为 `None` 表示还没
/// 做过软重试；`Some` 表示已做过，并给出距软重试的时长。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EtwRebindStep {
    KeepWaiting,
    SoftRefresh,
    Teardown,
    Done,
}

/// 宽限的起算点：优先「链路 Ready 被观察到的时刻」，没有就退回 attach。
#[cfg(windows)]
fn etw_rebind_anchor(attach: Instant, ready_seen: Option<Instant>) -> Instant {
    ready_seen.unwrap_or(attach)
}

#[cfg(windows)]
fn etw_rebind_step(
    bound: bool,
    since_anchor: std::time::Duration,
    since_soft_refresh: Option<std::time::Duration>,
) -> EtwRebindStep {
    if bound {
        return EtwRebindStep::Done;
    }
    match since_soft_refresh {
        None if since_anchor >= ETW_REBIND_GRACE => EtwRebindStep::SoftRefresh,
        None => EtwRebindStep::KeepWaiting,
        Some(elapsed) if elapsed >= ETW_SOFT_REFRESH_WINDOW => EtwRebindStep::Teardown,
        Some(_) => EtwRebindStep::KeepWaiting,
    }
}

#[cfg(windows)]
fn link_reached_ready(phase: ConnectionPhase) -> bool {
    matches!(phase, ConnectionPhase::Ready | ConnectionPhase::Streaming)
}

/// 常驻看门狗是否应补偿：仅当三键意图开启、目标遥控器是 RC003 且链路已
/// Ready/Streaming 才动作。RC001 没有这三键、中继永远绑定不上，不得被
/// 常驻监视反复刷新或拆链。
#[cfg(windows)]
fn etw_rebind_monitor_eligible(
    intent_on: bool,
    model: RemoteModel,
    phase: ConnectionPhase,
) -> bool {
    intent_on && model == RemoteModel::Rc003 && link_reached_ready(phase)
}

/// 拆链重建后的退避时长：30 秒起步、逐次翻倍、封顶 5 分钟。绑定成功即清零；
/// 绑定持续不可得时仍周期性自愈，不要求用户重启应用。
#[cfg(windows)]
fn etw_rebind_cooldown(teardowns: u32) -> std::time::Duration {
    let exponent = teardowns.saturating_sub(1).min(4);
    (ETW_REBIND_COOLDOWN_BASE * (1u32 << exponent)).min(ETW_REBIND_COOLDOWN_CAP)
}

/// 补一次无缓存服务刷新（不拆链）；`tag` 区分首轮 attach 补偿与常驻重绑。
#[cfg(windows)]
fn etw_soft_refresh(tag: &str) {
    ble::gatt_note(format!("three_key_etw {tag} action=soft_refresh"));
    match remote_target::get() {
        Some(address) => ble::spawn_uncached_service_refresh(address),
        None => ble::gatt_note(format!(
            "three_key_etw {tag} action=soft_refresh_skipped reason=no_target"
        )),
    }
}

/// 三键 ETW 绑定看门狗（2026-12-12 修正，2026-12-22 常驻化）。
///
/// 它只负责一件事：让 RC003 的返回/音量± 三键能用——这三键不进 Windows HID
/// 输入栈，只能靠 BthPort ETW 在「空口发现响应」上绑定（中继的 `D` 记录）。
/// 绑定不上不影响连接、语音或其它按键，所以这是可以等的事，不该拿健康链路去换。
/// 首轮（中继 attach 补偿）：等链路 Ready → 宽限 3 秒 → 未绑定先补一次无缓存
/// 发现（不拆链）→ 仍绑定不上才拆链重建。
///
/// 2026-12-22 常驻化：绑定成功后线程不再退出，而是低频监视。绑定位可能在锁屏
/// 休眠 / HCI 断开后丢失（例如 12-22 真机：锁屏唤醒时重连帧被暂停门丢掉，
/// 绑定清空后再没有发现事件，三键失效直到重启应用）。现在绑定丢失后对
/// RC003 且链路 Ready 的连接自动重走宽限 → 软刷新 → 兜底拆链，拆链按指数
/// 退避；绑定成功即清零。
#[cfg(windows)]
fn etw_rebind_watchdog(
    runtime: &ble::BleRuntime,
    bound: &Arc<AtomicBool>,
    intent: &Arc<AtomicBool>,
) {
    let mut teardowns: u32 = 0;
    let mut cooldown_until: Option<Instant> = None;

    // 首轮（attach 补偿）：等链路 Ready 最多 20 秒，再走宽限 → 软刷新 → 兜底拆链。
    // 仅 RC003 需要该补偿：Chromecast/RC001 普通键不依赖这里，跳过首轮避免误
    // 软刷新/拆链（Chromecast 下曾导致连接刚成立就被 rediscover 断开重连）；
    // 之后仍进入常驻监视，用户切换到 RC003 时按 eligibility 正常接管。
    let attach = Instant::now();
    let mut ready_seen = None;
    let mut skip_attach_compensation = false;
    while attach.elapsed() < ETW_ANCHOR_WAIT {
        if bound.load(Ordering::Relaxed) {
            break;
        }
        // 多遥控器（2026-12-24）：逐设备判定「任一链路 Ready」，不用聚合快照——
        // 聚合快照只保留最活跃的一支，RC001 活跃时会把 RC003 的 Ready 盖住。
        // 仅 RC003 需要首轮拆链补偿：ready 设备里没有 RC003 时跳过首轮
        // （Chromecast/RC001 普通键不依赖这里，PR629 实测 Chromecast 会被误拆链）。
        let snapshots = runtime.device_snapshots();
        if snapshots
            .iter()
            .any(|device| link_reached_ready(device.connection.phase))
        {
            let rc003_ready = snapshots.iter().any(|device| {
                link_reached_ready(device.connection.phase)
                    && device.connection.remote_model == RemoteModel::Rc003
            });
            if rc003_ready {
                ready_seen = Some(Instant::now());
            } else {
                skip_attach_compensation = true;
            }
            break;
        }
        std::thread::sleep(ETW_WATCHDOG_TICK);
    }
    if !skip_attach_compensation && !bound.load(Ordering::Relaxed) {
        let anchor = etw_rebind_anchor(attach, ready_seen);
        let mut soft_started: Option<Instant> = None;
        loop {
            match etw_rebind_step(
                bound.load(Ordering::Relaxed),
                anchor.elapsed(),
                soft_started.map(|started| started.elapsed()),
            ) {
                EtwRebindStep::Done => break,
                EtwRebindStep::KeepWaiting => std::thread::sleep(ETW_WATCHDOG_TICK),
                EtwRebindStep::SoftRefresh => {
                    etw_soft_refresh("attach=unbound");
                    soft_started = Some(Instant::now());
                }
                EtwRebindStep::Teardown => {
                    ble::gatt_note("three_key_etw attach=unbound action=rediscover".to_owned());
                    runtime.rediscover_now();
                    teardowns = 1;
                    cooldown_until = Some(Instant::now() + etw_rebind_cooldown(teardowns));
                    break;
                }
            }
        }
    }

    // 常驻监视：绑定丢失（睡眠唤醒 / HCI 断连 / 状态帧丢失）后自动重绑。
    let mut anchor: Option<Instant> = None;
    let mut soft_started: Option<Instant> = None;
    loop {
        std::thread::sleep(ETW_WATCHDOG_TICK);
        if bound.load(Ordering::Relaxed) {
            anchor = None;
            soft_started = None;
            cooldown_until = None;
            teardowns = 0;
            continue;
        }
        let eligible = intent.load(Ordering::Relaxed)
            && runtime.device_snapshots().iter().any(|device| {
                etw_rebind_monitor_eligible(
                    true,
                    device.connection.remote_model,
                    device.connection.phase,
                )
            });
        if !eligible {
            anchor = None;
            soft_started = None;
            continue;
        }
        let now = Instant::now();
        if cooldown_until.is_some_and(|until| now < until) {
            continue;
        }
        cooldown_until = None;
        let started = *anchor.get_or_insert(now);
        match etw_rebind_step(
            false,
            now.saturating_duration_since(started),
            soft_started.map(|soft| now.saturating_duration_since(soft)),
        ) {
            EtwRebindStep::Done | EtwRebindStep::KeepWaiting => {}
            EtwRebindStep::SoftRefresh => {
                etw_soft_refresh("rebind");
                soft_started = Some(now);
            }
            EtwRebindStep::Teardown => {
                ble::gatt_note("three_key_etw rebind action=rediscover".to_owned());
                runtime.rediscover_now();
                teardowns = teardowns.saturating_add(1);
                cooldown_until = Some(now + etw_rebind_cooldown(teardowns));
                anchor = None;
                soft_started = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use std::time::Duration;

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
        assert_eq!(snapshot["resumedFromSleep"], false);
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
            "Chromecast Remote",
            "  chromecast remote  ",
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

    #[cfg(windows)]
    #[test]
    fn seeded_remote_identity_is_visible_by_device_id() {
        let device_id = "BluetoothLE#BluetoothLE00:00:00:00:00:00-12:34:56:78:9A:BC";
        seed_remote_identity(
            device_id,
            Some(RemoteModel::Chromecast),
            Some("Living Room Cast"),
        );
        assert_eq!(
            remote_model_for_device_id(device_id),
            Some(RemoteModel::Chromecast)
        );
        assert_eq!(
            remote_name_for_device_id(device_id).as_deref(),
            Some("Living Room Cast")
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
        assert_eq!(
            remote_model_from_name("Chromecast Remote"),
            RemoteModel::Chromecast
        );
        assert_eq!(
            remote_model_from_name("  chromecast  remote "),
            RemoteModel::Chromecast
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
        for model in [
            RemoteModel::Rc001,
            RemoteModel::Rc003,
            RemoteModel::Chromecast,
            RemoteModel::Unknown,
        ] {
            assert_eq!(
                serde_json::to_value(model).unwrap(),
                serde_json::Value::String(model.token().to_owned())
            );
        }
        assert_eq!(RemoteModel::Rc001.token(), "rc001");
        assert_eq!(RemoteModel::Rc003.token(), "rc003");
        assert_eq!(RemoteModel::Chromecast.token(), "chromecast");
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
    fn recommended_voice_endpoint_matches_frontend_filter() {
        assert!(is_recommended_voice_endpoint_name(
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
        assert!(is_recommended_voice_endpoint_name(
            "CABLE In 16 Ch (2- VB-Audio Virtual Cable)"
        ));
        assert!(!is_recommended_voice_endpoint_name(
            "CABLE-A Input (VB-Audio Cable A)"
        ));
        assert!(!is_recommended_voice_endpoint_name(
            "Speakers (Realtek Audio)"
        ));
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

    #[cfg(windows)]
    #[test]
    fn etw_rebind_anchor_follows_the_link_not_the_relay_attach() {
        // 2026-12-12 真机：中继 attach≈45.7、链路 Ready 48.6、绑定落地 49.9。
        // 旧实现从 attach 起算 3 秒，在绑定前 456ms 到期 → 误拆健康链路。
        let attach = Instant::now();
        let ready = attach + Duration::from_millis(2200);
        assert_eq!(etw_rebind_anchor(attach, Some(ready)), ready);
        // 迟迟不 Ready 时退回 attach，避免看门狗永久沉默。
        assert_eq!(etw_rebind_anchor(attach, None), attach);
    }

    #[cfg(windows)]
    #[test]
    fn etw_rebind_lets_a_late_binding_finish_without_tearing_down() {
        // 与真机同尺度：attach→Ready 2.2 秒，Ready→绑定 1.3 秒（合计 3.5 秒）。
        let attach = Instant::now();
        let ready = attach + Duration::from_millis(2200);
        let anchor = etw_rebind_anchor(attach, Some(ready));
        let bound_at = attach + Duration::from_millis(3500);
        let mut steps = Vec::new();
        let mut now = attach;
        while now < bound_at {
            steps.push(etw_rebind_step(
                now >= bound_at,
                now.saturating_duration_since(anchor),
                None,
            ));
            now += Duration::from_millis(100);
        }
        assert!(!steps.contains(&EtwRebindStep::SoftRefresh), "{steps:?}");
        assert!(!steps.contains(&EtwRebindStep::Teardown), "{steps:?}");
        assert_eq!(
            etw_rebind_step(true, Duration::from_secs(9), None),
            EtwRebindStep::Done
        );
    }

    #[cfg(windows)]
    #[test]
    fn etw_rebind_soft_refresh_precedes_teardown() {
        // 宽限内等待；到期先补一次无缓存刷新（不拆链）；窗口过了仍未绑定才拆。
        assert_eq!(
            etw_rebind_step(false, Duration::from_secs(1), None),
            EtwRebindStep::KeepWaiting
        );
        assert_eq!(
            etw_rebind_step(false, ETW_REBIND_GRACE, None),
            EtwRebindStep::SoftRefresh
        );
        assert_eq!(
            etw_rebind_step(false, ETW_REBIND_GRACE, Some(Duration::from_millis(500))),
            EtwRebindStep::KeepWaiting
        );
        assert_eq!(
            etw_rebind_step(
                false,
                ETW_REBIND_GRACE + ETW_SOFT_REFRESH_WINDOW,
                Some(ETW_SOFT_REFRESH_WINDOW)
            ),
            EtwRebindStep::Teardown
        );
        // 软重试期间绑定成功 → 收工，不拆链。
        assert_eq!(
            etw_rebind_step(true, ETW_REBIND_GRACE, Some(ETW_SOFT_REFRESH_WINDOW)),
            EtwRebindStep::Done
        );
    }

    #[cfg(windows)]
    #[test]
    fn etw_rebind_monitor_only_targets_rc003_ready_link() {
        // 常驻监控只在「三键意图开启 + RC003 + 链路 Ready/Streaming」时补偿。
        assert!(etw_rebind_monitor_eligible(
            true,
            RemoteModel::Rc003,
            ConnectionPhase::Ready
        ));
        assert!(etw_rebind_monitor_eligible(
            true,
            RemoteModel::Rc003,
            ConnectionPhase::Streaming
        ));
        // RC001 没有三键，中继永远绑定不上，不得被常驻看门狗反复刷新或拆链。
        assert!(!etw_rebind_monitor_eligible(
            true,
            RemoteModel::Rc001,
            ConnectionPhase::Ready
        ));
        assert!(!etw_rebind_monitor_eligible(
            false,
            RemoteModel::Rc003,
            ConnectionPhase::Ready
        ));
        assert!(!etw_rebind_monitor_eligible(
            true,
            RemoteModel::Rc003,
            ConnectionPhase::Connecting
        ));
        assert!(!etw_rebind_monitor_eligible(
            true,
            RemoteModel::Unknown,
            ConnectionPhase::Ready
        ));
    }

    #[cfg(windows)]
    #[test]
    fn etw_rebind_monitor_rearms_after_binding_loss() {
        // 绑定丢失（锁屏唤醒 / HCI 断连 / 状态帧丢失）后，从丢失时刻重新计：
        // 宽限内等待 → 软刷新 → 软刷新窗口后仍未绑定才拆链重建。
        assert_eq!(
            etw_rebind_step(false, Duration::from_secs(0), None),
            EtwRebindStep::KeepWaiting
        );
        assert_eq!(
            etw_rebind_step(false, Duration::from_secs(2), None),
            EtwRebindStep::KeepWaiting
        );
        assert_eq!(
            etw_rebind_step(false, ETW_REBIND_GRACE, None),
            EtwRebindStep::SoftRefresh
        );
        assert_eq!(
            etw_rebind_step(
                false,
                ETW_REBIND_GRACE + ETW_SOFT_REFRESH_WINDOW,
                Some(ETW_SOFT_REFRESH_WINDOW)
            ),
            EtwRebindStep::Teardown
        );
        // 拆链后进入退避：退避时长大于「宽限 + 软刷新窗口」，重连后不会立刻再拆。
        assert!(etw_rebind_cooldown(1) > ETW_REBIND_GRACE + ETW_SOFT_REFRESH_WINDOW);
    }

    #[cfg(windows)]
    #[test]
    fn etw_rebind_cooldown_backs_off_with_a_cap() {
        assert_eq!(etw_rebind_cooldown(1), Duration::from_secs(30));
        assert_eq!(etw_rebind_cooldown(2), Duration::from_secs(60));
        assert_eq!(etw_rebind_cooldown(3), Duration::from_secs(120));
        assert_eq!(etw_rebind_cooldown(4), Duration::from_secs(240));
        assert_eq!(etw_rebind_cooldown(5), Duration::from_secs(300));
        assert_eq!(etw_rebind_cooldown(50), Duration::from_secs(300));
    }
}
