//! 回眸文字捕获状态机。
//!
//! 语音会话开始/结束时由 BLE 线程投递命令；真正的 UIA 读取在独立 worker 上执行。
//! worker 只接收文本快照并做连续差异判断，不关心窗口、COM 或磁盘。这样：
//! - 语音注入和音频永远不等待 UIA；
//! - 目标 UIA 卡死时最多拖住捕获 worker，不影响基础语音路径；
//! - 测试可以注入假快照，不需要真实遥控器或 Windows UIA。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use sayall_core::transcripts::{
    application_identity_hash, application_key_identity_hash, continuous_insertion_with_selection,
    is_placeholder_text, sanitize_allowed_transcript_applications, text_change_shape,
    AllowedTranscriptApplication, TextChangeShape, TranscriptSource, MAX_TRANSCRIPT_CHARS,
};
use serde::Serialize;
use uuid::Uuid;

/// 一次基线/读取失败的原因。只写日志，不写用户文字。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotError {
    NoForeground,
    SelfForegroundWindow,
    SelfFocusedElement,
    NoFocus,
    PasswordField,
    TargetDisabled,
    UnsupportedControlType,
    UnsafeSemantics,
    NoTextPattern,
    TooLarge,
    ReadOnly,
    UiaTimeout,
    Unavailable,
    FocusChanged,
    /// 前台应用不在回眸允许列表里：在读取输入框文字之前就拒绝。
    NotAllowed,
}

impl SnapshotError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoForeground => "no_foreground",
            Self::SelfForegroundWindow => "self_foreground_window",
            Self::SelfFocusedElement => "self_focused_element",
            Self::NoFocus => "no_focus",
            Self::PasswordField => "password_field",
            Self::TargetDisabled => "target_disabled",
            Self::UnsupportedControlType => "unsupported_control_type",
            Self::UnsafeSemantics => "unsafe_semantics",
            Self::NoTextPattern => "no_text_pattern",
            Self::TooLarge => "text_too_large",
            Self::ReadOnly => "read_only",
            Self::UiaTimeout => "uia_timeout",
            Self::Unavailable => "uia_unavailable",
            Self::FocusChanged => "focus_changed",
            Self::NotAllowed => "not_allowed",
        }
    }
}

/// 回眸允许列表的共享视图。
///
/// 捕获 worker 与 Windows 快照提供者共用同一份句柄：未允许的应用在读取
/// 输入框文字前就被拒绝（不读取、不保存、不显示）。匹配同时看候选身份哈希
/// （exe 路径 / AUMID / 运行中进程路径）与前台窗口 AUMID，兼容经典桌面应用
/// 经 AppsFolder 启动器添加的情况。
#[derive(Clone, Debug, Default)]
pub struct ApplicationAllowList {
    inner: Arc<RwLock<AllowListData>>,
}

#[derive(Debug, Default)]
struct AllowListData {
    applications: Vec<AllowedTranscriptApplication>,
    entries_by_hash: HashMap<String, AllowedTranscriptApplication>,
    entries_by_aumid: HashMap<String, AllowedTranscriptApplication>,
}

impl ApplicationAllowList {
    pub fn set(&self, applications: Vec<AllowedTranscriptApplication>) {
        let sanitized = sanitize_allowed_transcript_applications(applications);
        let mut data = AllowListData::default();
        for application in &sanitized {
            for hash in application.all_identity_hashes() {
                data.entries_by_hash
                    .insert(hash.to_owned(), application.clone());
            }
            if let Some(aumid) = application.aumid.as_deref() {
                data.entries_by_aumid
                    .insert(aumid.to_ascii_lowercase(), application.clone());
            }
        }
        data.applications = sanitized;
        if let Ok(mut guard) = self.inner.write() {
            *guard = data;
        }
    }

    pub fn applications(&self) -> Vec<AllowedTranscriptApplication> {
        self.inner
            .read()
            .map(|guard| guard.applications.clone())
            .unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.inner
            .read()
            .map(|guard| guard.applications.is_empty())
            .unwrap_or(true)
    }

    pub fn contains_identity_hash(&self, hash: &str) -> bool {
        self.inner
            .read()
            .map(|guard| guard.entries_by_hash.contains_key(hash))
            .unwrap_or(false)
    }

    pub fn contains_application_key(&self, application_key: &str) -> bool {
        application_key_identity_hash(application_key)
            .is_some_and(|hash| self.contains_identity_hash(hash))
    }

    /// 按应用键身份哈希、进程可执行文件哈希（应对添加时未运行、捕获时带进程 AUMID
    /// 的应用）或前台窗口 AUMID 找到对应的允许条目。
    /// 受限应用（微信、WorkBuddy、QQ、腾讯系等）即使绕过允许列表清洗也一律拒绝。
    pub fn resolve_application(
        &self,
        application_key: &str,
        window_aumid: Option<&str>,
        executable_path: Option<&str>,
    ) -> Option<AllowedTranscriptApplication> {
        if sayall_core::is_excluded_transcript_application(application_key, application_key, None) {
            return None;
        }
        if window_aumid.map(str::trim).is_some_and(|aumid| {
            !aumid.is_empty() && sayall_core::is_excluded_transcript_identifier(aumid)
        }) {
            return None;
        }
        let guard = self.inner.read().ok()?;
        let mut entry = application_key_identity_hash(application_key)
            .and_then(|hash| guard.entries_by_hash.get(hash).cloned());
        if entry.is_none() {
            let executable_hash = executable_path
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(application_identity_hash);
            entry = executable_hash
                .as_deref()
                .and_then(|hash| guard.entries_by_hash.get(hash).cloned());
        }
        if entry.is_none() {
            let aumid = window_aumid
                .map(str::trim)
                .filter(|value| !value.is_empty())?;
            entry = guard
                .entries_by_aumid
                .get(&aumid.to_ascii_lowercase())
                .cloned();
        }
        let entry = entry?;
        if sayall_core::is_excluded_transcript_application(
            &entry.name,
            &entry.application_key,
            entry.aumid.as_deref(),
        ) {
            return None;
        }
        Some(entry)
    }

    pub fn count(&self) -> usize {
        self.inner
            .read()
            .map(|guard| guard.applications.len())
            .unwrap_or(0)
    }
}

/// 最近一次语音会话在目标输入框里的文字落点状态：
/// - Unobserved：未启用捕获 / 前台不在允许列表 / 尚无可判定基线；
/// - Absent：基线已建立，但输入框没有保留任何插入文字（含 IME 预览后撤回）；
/// - Present：输入框里已观察到并保留了候选文字（直接上屏）。
///
/// 剪贴板兜底只允许在 `Absent` 时补发一次粘贴；`Present` 说明输入法已经
/// 直接上屏，再贴会重复（2026-12-31 双份上屏事故），`Unobserved` 时保守跳过。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldInsertionState {
    Unobserved,
    Absent,
    Present,
}

const FIELD_INSERTION_UNOBSERVED: u8 = 0;
const FIELD_INSERTION_ABSENT: u8 = 1;
const FIELD_INSERTION_PRESENT: u8 = 2;

#[derive(Clone, Debug, Default)]
pub struct FieldInsertionProbe {
    state: Arc<AtomicU8>,
}

impl FieldInsertionProbe {
    fn new() -> Self {
        Self {
            state: Arc::new(AtomicU8::new(FIELD_INSERTION_UNOBSERVED)),
        }
    }

    fn set(&self, state: FieldInsertionState) {
        let value = match state {
            FieldInsertionState::Unobserved => FIELD_INSERTION_UNOBSERVED,
            FieldInsertionState::Absent => FIELD_INSERTION_ABSENT,
            FieldInsertionState::Present => FIELD_INSERTION_PRESENT,
        };
        self.state.store(value, Ordering::SeqCst);
    }

    pub fn state(&self) -> FieldInsertionState {
        match self.state.load(Ordering::SeqCst) {
            FIELD_INSERTION_ABSENT => FieldInsertionState::Absent,
            FIELD_INSERTION_PRESENT => FieldInsertionState::Present,
            _ => FieldInsertionState::Unobserved,
        }
    }
}

/// 基线快照：目标应用 + 焦点身份 + 全文。全文只在内存中使用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureSnapshot {
    pub focus_id: String,
    pub application_key: String,
    pub application_name: String,
    pub text: String,
    pub selection_text: Option<String>,
    /// 目标应用图标（PNG 字节）。只在本机内存/图标缓存中使用，不写日志。
    pub icon_png: Option<Vec<u8>>,
}

/// 轮询读取只返回焦点和文字；应用身份沿用基线，避免每 125ms 重查进程信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureText {
    pub focus_id: String,
    pub text: String,
    pub selection_text: Option<String>,
    pub safe: bool,
}

pub trait SnapshotProvider: Send + Sync {
    fn snapshot(&self) -> Result<CaptureSnapshot, SnapshotError>;
    fn read(&self, focus_id: &str) -> Result<CaptureText, SnapshotError>;
}

/// 没有 UIA 的平台/仿真使用；捕获开关保持关闭即可。
#[derive(Debug, Default)]
pub struct UnsupportedSnapshotProvider;

impl SnapshotProvider for UnsupportedSnapshotProvider {
    fn snapshot(&self) -> Result<CaptureSnapshot, SnapshotError> {
        Err(SnapshotError::Unavailable)
    }

    fn read(&self, _focus_id: &str) -> Result<CaptureText, SnapshotError> {
        Err(SnapshotError::Unavailable)
    }
}

/// 用户通过应用选择器添加「允许保存回眸历史」的 App 后，解析出的稳定允许项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTranscriptApplication {
    /// 主应用身份哈希（`application_key` 后缀），用于界面分组与允许列表主键。
    pub identity_hash: String,
    /// 同一 App 的候选身份哈希（主身份 + exe 路径 / AUMID / 运行中进程路径）。
    pub identity_hashes: Vec<String>,
    /// AppsFolder 的窗口/进程 AUMID（经典桌面应用窗口级兜底匹配用）。
    pub aumid: Option<String>,
    /// 稳定应用键（图标缓存命名与零记录时的应用条目键）。
    pub application_key: String,
    /// 界面显示名（与捕获记录的应用名同一口径）。
    pub name: String,
    /// 应用图标 PNG（可选；写入图标缓存，供零记录时显示）。
    pub icon_png: Option<Vec<u8>>,
}

impl ResolvedTranscriptApplication {
    /// 转为允许列表条目。
    pub fn into_allowed(self, fallback_name: &str) -> AllowedTranscriptApplication {
        AllowedTranscriptApplication {
            identity_hash: self.identity_hash,
            name: if self.name.trim().is_empty() {
                fallback_name.trim().to_owned()
            } else {
                self.name
            },
            application_key: self.application_key,
            identity_hashes: self.identity_hashes,
            aumid: self.aumid,
        }
    }
}

/// 捕获到的一条记录。由 app 层转换成 `TranscriptRecord` 并落盘。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedTranscript {
    pub session_id: String,
    pub started_at_ms: i64,
    pub ended_at_ms: i64,
    pub local_date_key: String,
    pub utc_offset_minutes: i32,
    pub application_key: String,
    pub application_name: String,
    pub source: TranscriptSource,
    pub text: String,
    #[serde(skip_serializing)]
    pub icon_png: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureTimings {
    pub initial_snapshot_timeout: Duration,
    pub poll_interval: Duration,
    pub stable_duration: Duration,
    pub total_timeout: Duration,
    pub uia_timeout: Duration,
}

impl Default for CaptureTimings {
    fn default() -> Self {
        Self {
            initial_snapshot_timeout: Duration::from_millis(1_250),
            poll_interval: Duration::from_millis(125),
            stable_duration: Duration::from_millis(900),
            total_timeout: Duration::from_secs(8),
            uia_timeout: Duration::from_millis(200),
        }
    }
}

type Sink = Arc<dyn Fn(CapturedTranscript) + Send + Sync>;

enum Command {
    Begin {
        started_at_ms: i64,
        source: TranscriptSource,
    },
    Bind {
        session_id: String,
    },
    Finish {
        ended_at_ms: i64,
    },
    Cancel {
        reason: &'static str,
    },
    PolicyChanged,
    Shutdown,
}

struct Pending {
    generation: u64,
    started_at_ms: i64,
    source: TranscriptSource,
    baseline: Option<CaptureSnapshot>,
    session_id: Option<String>,
    ended_at_ms: Option<i64>,
    deadline: Instant,
    last_error: Option<SnapshotError>,
    insertion: FieldInsertionProbe,
}

struct Active {
    generation: u64,
    session_id: String,
    started_at_ms: i64,
    source: TranscriptSource,
    ended_at_ms: Option<i64>,
    baseline: CaptureSnapshot,
    accepted_text: Option<String>,
    stable_text: Option<String>,
    stable_since: Option<Instant>,
    deadline: Option<Instant>,
    last_shape: Option<TextChangeShape>,
    cleared_reads: usize,
    last_read_error: Option<SnapshotError>,
    insertion: FieldInsertionProbe,
}

pub struct TranscriptCaptureRuntime {
    sender: Sender<Command>,
    enabled: Arc<AtomicBool>,
    sink: Arc<Mutex<Option<Sink>>>,
    allowed: ApplicationAllowList,
    active_recording_application: Arc<Mutex<Option<String>>>,
    recording: crate::voice_recording::VoiceRecordingRuntime,
    insertion: FieldInsertionProbe,
    join: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for TranscriptCaptureRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TranscriptCaptureRuntime")
            .field("enabled", &self.enabled.load(Ordering::Relaxed))
            .field("allowed_count", &self.allowed.count())
            .finish()
    }
}

impl TranscriptCaptureRuntime {
    pub fn new(provider: Arc<dyn SnapshotProvider>, timings: CaptureTimings) -> Self {
        let enabled = Arc::new(AtomicBool::new(false));
        let sink: Arc<Mutex<Option<Sink>>> = Arc::new(Mutex::new(None));
        let allowed = ApplicationAllowList::default();
        let active_recording_application = Arc::new(Mutex::new(None));
        let insertion = FieldInsertionProbe::new();
        let worker_insertion = insertion.clone();
        let (sender, receiver) = channel();
        let worker_enabled = Arc::clone(&enabled);
        let worker_sink = Arc::clone(&sink);
        let worker_allowed = allowed.clone();
        let join = std::thread::Builder::new()
            .name("sayall-transcript".to_owned())
            .spawn(move || {
                run_worker(
                    receiver,
                    provider,
                    worker_enabled,
                    worker_sink,
                    worker_allowed,
                    timings,
                    worker_insertion,
                );
            })
            .ok();
        Self {
            sender,
            enabled,
            sink,
            allowed,
            active_recording_application,
            recording: crate::voice_recording::VoiceRecordingRuntime::new(),
            insertion,
            join,
        }
    }

    pub fn insertion_probe(&self) -> FieldInsertionProbe {
        self.insertion.clone()
    }

    /// 共用给平台快照提供者的允许列表句柄（读文字前预检）。
    pub fn application_allow_list(&self) -> ApplicationAllowList {
        self.allowed.clone()
    }

    /// 更新回眸允许的 App；不再允许的进行中捕获/录音立即取消。
    pub fn set_allowed_applications(&self, applications: Vec<AllowedTranscriptApplication>) {
        let before = self.allowed.applications();
        self.allowed.set(applications);
        let after = self.allowed.applications();
        if before == after {
            return;
        }
        let recording_revoked = {
            let mut guard = self
                .active_recording_application
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match guard.as_deref() {
                Some(key) if !self.allowed.contains_application_key(key) => {
                    *guard = None;
                    true
                }
                _ => false,
            }
        };
        if recording_revoked {
            self.recording.cancel();
        }
        let _ = self.sender.send(Command::PolicyChanged);
        log(&format!(
            "transcript_capture action=policy phase=completed result=updated allowed_count={} recording_revoked={recording_revoked}",
            after.len()
        ));
    }

    pub fn is_application_allowed(&self, application_key: &str) -> bool {
        self.allowed.contains_application_key(application_key)
    }

    pub fn set_sink(&self, sink: Sink) {
        if let Ok(mut guard) = self.sink.lock() {
            *guard = Some(sink);
        }
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
        if !enabled {
            if let Ok(mut guard) = self.active_recording_application.lock() {
                *guard = None;
            }
            self.recording.cancel();
            let _ = self.sender.send(Command::Cancel {
                reason: "feature_disabled",
            });
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// 只影响原始录音，不影响文字捕获；默认关闭，必须由用户显式打开。
    pub fn set_audio_recording_enabled(&self, enabled: bool) {
        self.recording.set_enabled(enabled);
    }

    pub fn is_audio_recording_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst) && self.recording.is_enabled()
    }

    pub fn set_audio_recording_finished_sink(
        &self,
        sink: crate::voice_recording::RecordingFinishedSink,
    ) {
        self.recording.set_finished_sink(sink);
    }

    /// 语音会话开始：Ble 在 StreamStarted 时同步调用，确保第一帧音频之前已打开 writer。
    /// 只有前台应用在允许列表里才写入；未知身份或未允许的应用不保存任何原始录音。
    pub fn start_audio_recording(
        &self,
        session_id: &str,
        started_at_ms: i64,
        application: Option<(String, String, Option<String>, Option<String>)>,
    ) {
        // 与 set_allowed_applications / set_enabled 共用活动录音锁：解析旧允许列表、
        // 启动 writer 与登记活动会话必须在同一临界区内，撤销方才能看到并取消它。
        let mut active = self
            .active_recording_application
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.enabled.load(Ordering::SeqCst) || !self.recording.is_enabled() {
            return;
        }
        let Some((raw_key, application_name, window_aumid, executable_path)) = application else {
            log(
                "transcript_capture action=recording_start phase=completed result=skipped reason=not_allowed",
            );
            return;
        };
        let Some(entry) = self.allowed.resolve_application(
            &raw_key,
            window_aumid.as_deref(),
            executable_path.as_deref(),
        ) else {
            log(
                "transcript_capture action=recording_start phase=completed result=skipped reason=not_allowed",
            );
            return;
        };
        let canonical_key = entry.application_key;
        if self.recording.start(
            session_id,
            started_at_ms,
            Some((canonical_key.clone(), application_name)),
        ) {
            *active = Some(canonical_key);
        }
    }

    /// BLE 解码后的 PCM；只在录音开关和当前会话都有效时写入。
    pub fn append_audio(&self, samples: &[i16]) {
        self.recording.append(samples);
    }

    pub fn cancel_audio(&self) {
        if let Ok(mut guard) = self.active_recording_application.lock() {
            *guard = None;
        }
        self.recording.cancel();
    }

    /// 语音键按下（`MicrophoneOpenRequested`）：先抢在注入前取基线。
    pub fn begin_pending(&self, started_at_ms: i64) {
        self.begin_pending_with_source(started_at_ms, TranscriptSource::BluetoothRemote);
    }

    /// 与 [`Self::begin_pending`] 相同，但记录语音来源。手机遥控与实体遥控器共用
    /// 本捕获状态机，来源只影响落盘记录的 `source`，不影响捕获口径。
    pub fn begin_pending_with_source(&self, started_at_ms: i64, source: TranscriptSource) {
        let _ = self.sender.send(Command::Begin {
            started_at_ms,
            source,
        });
    }

    /// `StreamStarted`：把 BLE 会话号绑定到当前 pending。
    pub fn bind_session(&self, session_id: String) {
        let _ = self.sender.send(Command::Bind { session_id });
    }

    /// `StreamStopped`：开始等待文字稳定。音频由 BLE 在同一个事件里单独结束，
    /// 避免文字捕获状态影响录音收尾。
    pub fn finish_session(&self, ended_at_ms: i64) {
        let _ = self.sender.send(Command::Finish { ended_at_ms });
    }

    /// `StreamStopped`：结束当前原始录音。幂等；没有活动录音时只写一条 skipped 日志。
    pub fn finish_audio(&self, ended_at_ms: i64) {
        if let Ok(mut guard) = self.active_recording_application.lock() {
            *guard = None;
        }
        self.recording.finish(ended_at_ms);
    }

    pub fn cancel(&self, reason: &'static str) {
        if let Ok(mut guard) = self.active_recording_application.lock() {
            *guard = None;
        }
        self.recording.cancel();
        let _ = self.sender.send(Command::Cancel { reason });
    }

    pub fn shutdown(&mut self) {
        let _ = self.sender.send(Command::Shutdown);
        self.recording.shutdown();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for TranscriptCaptureRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_worker(
    receiver: Receiver<Command>,
    provider: Arc<dyn SnapshotProvider>,
    enabled: Arc<AtomicBool>,
    sink: Arc<Mutex<Option<Sink>>>,
    allowed: ApplicationAllowList,
    timings: CaptureTimings,
    insertion: FieldInsertionProbe,
) {
    let mut generation = 0u64;
    let mut pending: Option<Pending> = None;
    let mut active: Option<Active> = None;

    loop {
        let wait = timings.poll_interval;
        match receiver.recv_timeout(wait) {
            Ok(Command::Shutdown) => {
                cancel_state(&mut pending, &mut active, "shutdown");
                return;
            }
            Ok(Command::Begin {
                started_at_ms,
                source,
            }) => {
                settle_before_next_begin(&mut active, &sink, &allowed);
                pending = None;
                insertion.set(FieldInsertionState::Unobserved);
                if !enabled.load(Ordering::SeqCst) {
                    log("transcript_capture action=begin phase=completed result=skipped reason=feature_disabled");
                    continue;
                }
                if allowed.is_empty() {
                    log("transcript_capture action=begin phase=completed result=skipped reason=no_allowed_applications");
                    continue;
                }
                generation = generation.wrapping_add(1);
                let mut next = Pending {
                    generation,
                    started_at_ms,
                    source,
                    baseline: None,
                    session_id: None,
                    ended_at_ms: None,
                    deadline: Instant::now() + timings.initial_snapshot_timeout,
                    last_error: None,
                    insertion: insertion.clone(),
                };
                let mut abandon = false;
                match provider.snapshot() {
                    Ok(snapshot) => {
                        if !allowed.contains_application_key(&snapshot.application_key) {
                            log(&format!(
                                "transcript_capture action=begin phase=completed result=skipped reason=not_allowed generation={generation} application_key={}",
                                snapshot.application_key
                            ));
                            abandon = true;
                        } else {
                            let (selection_present, selection_chars) =
                                selection_stats(&snapshot.selection_text);
                            log(&format!(
                                "transcript_capture action=baseline phase=completed result=passed reason=initial generation={generation} application_key={} chars={} selection_present={selection_present} selection_chars={selection_chars}",
                                snapshot.application_key,
                                snapshot.text.chars().count()
                            ));
                            next.baseline = Some(snapshot);
                            next.insertion.set(FieldInsertionState::Absent);
                        }
                    }
                    Err(SnapshotError::NotAllowed) => {
                        log(&format!(
                            "transcript_capture action=begin phase=completed result=skipped reason=not_allowed generation={generation}"
                        ));
                        abandon = true;
                    }
                    Err(error) => {
                        log(&format!(
                            "transcript_capture action=baseline phase=completed result=waiting generation={generation} reason={}",
                            error.as_str()
                        ));
                        next.last_error = Some(error);
                    }
                }
                if !abandon {
                    pending = Some(next);
                }
            }
            Ok(Command::Bind { session_id }) => {
                if let Some(next) = pending.as_mut() {
                    next.session_id = Some(session_id);
                    if next.baseline.is_some() && next.ended_at_ms.is_some() {
                        activate(&mut pending, &mut active, &timings);
                    }
                }
            }
            Ok(Command::Finish { ended_at_ms }) => {
                if let Some(next) = pending.as_mut() {
                    next.ended_at_ms = Some(ended_at_ms);
                    log(&format!(
                        "transcript_capture action=finish phase=completed result=pending generation={} baseline_ready={}",
                        next.generation,
                        next.baseline.is_some()
                    ));
                    if next.baseline.is_some() && next.session_id.is_some() {
                        activate(&mut pending, &mut active, &timings);
                    }
                } else if let Some(session) = active.as_mut() {
                    session.ended_at_ms = Some(ended_at_ms);
                    session.deadline = Some(Instant::now() + timings.total_timeout);
                    log(&format!(
                        "transcript_capture action=finish phase=completed generation={} deadline_ms={}",
                        session.generation,
                        timings.total_timeout.as_millis()
                    ));
                }
            }
            Ok(Command::Cancel { reason }) => {
                cancel_state(&mut pending, &mut active, reason);
            }
            Ok(Command::PolicyChanged) => {
                let pending_revoked = pending
                    .as_ref()
                    .and_then(|next| next.baseline.as_ref())
                    .is_some_and(|baseline| {
                        !allowed.contains_application_key(&baseline.application_key)
                    });
                let active_revoked = active.as_ref().is_some_and(|session| {
                    !allowed.contains_application_key(&session.baseline.application_key)
                });
                if pending_revoked || active_revoked {
                    cancel_state(&mut pending, &mut active, "policy_revoked");
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                cancel_state(&mut pending, &mut active, "channel_closed");
                return;
            }
        }

        // 命令处理与超时轮询之间可能刚发生策略撤销：每轮先复核一次，
        // 避免已移除 App 在后续 read/settle 中继续产生记录。
        let policy_revoked = pending
            .as_ref()
            .and_then(|next| next.baseline.as_ref())
            .is_some_and(|baseline| !allowed.contains_application_key(&baseline.application_key))
            || active.as_ref().is_some_and(|session| {
                !allowed.contains_application_key(&session.baseline.application_key)
            });
        if policy_revoked {
            cancel_state(&mut pending, &mut active, "policy_revoked");
            continue;
        }

        // pending 还没有基线：在 initial deadline 前有限重试。
        let mut abandon_pending = false;
        if let Some(next) = pending.as_mut() {
            if next.baseline.is_none() {
                if Instant::now() >= next.deadline {
                    log(&format!(
                        "transcript_capture action=baseline phase=completed result=failed reason=initial_focus_unavailable last_reason={} generation={}",
                        next.last_error
                            .map(SnapshotError::as_str)
                            .unwrap_or("none"),
                        next.generation
                    ));
                    pending = None;
                    continue;
                }
                match provider.snapshot() {
                    Ok(snapshot) => {
                        if !allowed.contains_application_key(&snapshot.application_key) {
                            log(&format!(
                                "transcript_capture action=begin phase=completed result=skipped reason=not_allowed generation={} application_key={}",
                                next.generation, snapshot.application_key
                            ));
                            abandon_pending = true;
                        } else {
                            let (selection_present, selection_chars) =
                                selection_stats(&snapshot.selection_text);
                            log(&format!(
                                "transcript_capture action=baseline phase=completed result=passed reason=retry generation={} application_key={} chars={} selection_present={selection_present} selection_chars={selection_chars}",
                                next.generation,
                                snapshot.application_key,
                                snapshot.text.chars().count()
                            ));
                            next.baseline = Some(snapshot);
                            next.insertion.set(FieldInsertionState::Absent);
                            if next.ended_at_ms.is_some() && next.session_id.is_some() {
                                activate(&mut pending, &mut active, &timings);
                            }
                        }
                    }
                    Err(SnapshotError::NotAllowed) => {
                        log(&format!(
                            "transcript_capture action=begin phase=completed result=skipped reason=not_allowed generation={}",
                            next.generation
                        ));
                        abandon_pending = true;
                    }
                    Err(error) => {
                        if next.last_error != Some(error) {
                            log(&format!(
                                "transcript_capture action=baseline phase=completed result=waiting reason={} changed=true generation={}",
                                error.as_str(),
                                next.generation
                            ));
                            next.last_error = Some(error);
                        }
                    }
                }
            }
        }
        if abandon_pending {
            pending = None;
            continue;
        }

        if let Some(session) = active.as_mut() {
            if session.ended_at_ms.is_none() {
                continue;
            }
            if let Some(deadline) = session.deadline {
                if Instant::now() >= deadline {
                    settle_active(&mut active, &sink, &allowed, "timeout");
                    continue;
                }
            }
            match provider.read(&session.baseline.focus_id) {
                Ok(current) => {
                    session.last_read_error = None;
                    if !current.safe || current.focus_id != session.baseline.focus_id {
                        settle_active(&mut active, &sink, &allowed, "destination_changed");
                        continue;
                    }
                    if current.text == session.baseline.text {
                        if session.accepted_text.is_some() {
                            // 发送消息后输入框回到基线（常见于空输入框）。保留最后一次
                            // 非空候选；连续两次确认，避免 IME 中间态误判。
                            session.cleared_reads += 1;
                            if session.cleared_reads == 1 {
                                session.insertion.set(FieldInsertionState::Absent);
                                log(&format!(
                                    "transcript_capture action=change phase=completed result=cleared reason=returned_to_baseline generation={} application_key={} baseline_chars={} current_chars={}",
                                    session.generation,
                                    session.baseline.application_key,
                                    session.baseline.text.chars().count(),
                                    current.text.chars().count(),
                                ));
                            }
                            if session.cleared_reads >= 2 {
                                settle_active(
                                    &mut active,
                                    &sink,
                                    &allowed,
                                    "cleared_after_candidate",
                                );
                                continue;
                            }
                            continue;
                        }
                        session.cleared_reads = 0;
                        session.accepted_text = None;
                        session.stable_text = None;
                        session.stable_since = None;
                        session.last_shape = None;
                    } else if is_cleared_text(&current.text) {
                        // 输入框显示空态占位（例如「发送消息...」）或已清空。
                        // 有候选时保存最后一次真实插入；没有候选时直接放弃。
                        session.cleared_reads += 1;
                        if session.cleared_reads == 1 {
                            session.insertion.set(FieldInsertionState::Absent);
                            log(&format!(
                                "transcript_capture action=change phase=completed result=cleared reason=placeholder_or_empty generation={} application_key={} baseline_chars={} current_chars={}",
                                session.generation,
                                session.baseline.application_key,
                                session.baseline.text.chars().count(),
                                current.text.chars().count(),
                            ));
                        }
                        if session.cleared_reads >= 2 {
                            let reason = if session.accepted_text.is_some() {
                                "cleared_after_candidate"
                            } else {
                                "cleared_before_candidate"
                            };
                            settle_active(&mut active, &sink, &allowed, reason);
                            continue;
                        }
                        continue;
                    } else if let Some(shape) =
                        text_change_shape(&session.baseline.text, &current.text)
                    {
                        session.cleared_reads = 0;
                        if session.stable_text.as_deref() != Some(current.text.as_str()) {
                            let (selection_present, selection_chars) =
                                selection_stats(&current.selection_text);
                            let accepted = continuous_insertion_with_selection(
                                &session.baseline.text,
                                &current.text,
                                session.baseline.selection_text.as_deref(),
                            );
                            let accept_reason = match accepted.as_ref() {
                                Some(_) if shape.removed_chars == 0 => "continuous_insertion",
                                Some(_) => {
                                    let baseline_selection_chars = session
                                        .baseline
                                        .selection_text
                                        .as_deref()
                                        .map(|value| value.chars().count())
                                        .unwrap_or(0);
                                    let baseline_chars = session.baseline.text.chars().count();
                                    if baseline_selection_chars > 0
                                        && baseline_selection_chars == baseline_chars
                                    {
                                        "whole_selection_replacement"
                                    } else {
                                        "whole_field_replacement"
                                    }
                                }
                                None => "discontinuous_text_change",
                            };
                            log(&format!(
                                "transcript_capture action=change phase=completed result={} reason={} generation={} application_key={} baseline_chars={} current_chars={} prefix_chars={} suffix_chars={} removed_chars={} inserted_chars={} selection_present={selection_present} selection_chars={selection_chars}",
                                if accepted.is_some() { "candidate" } else { "rejected" },
                                accept_reason,
                                session.generation,
                                session.baseline.application_key,
                                session.baseline.text.chars().count(),
                                current.text.chars().count(),
                                shape.prefix_chars,
                                shape.suffix_chars,
                                shape.removed_chars,
                                shape.inserted_chars,
                            ));
                            session.last_shape = Some(shape);
                            let Some(change) = accepted else {
                                settle_active(
                                    &mut active,
                                    &sink,
                                    &allowed,
                                    "discontinuous_text_change",
                                );
                                continue;
                            };
                            session.stable_text = Some(current.text.clone());
                            session.stable_since = Some(Instant::now());
                            session.accepted_text = Some(change.new_text);
                            session.insertion.set(FieldInsertionState::Present);
                        } else if let Some(stable_since) = session.stable_since {
                            if stable_since.elapsed() >= timings.stable_duration {
                                settle_active(&mut active, &sink, &allowed, "stable");
                            }
                        }
                    }
                }
                Err(
                    error @ (SnapshotError::FocusChanged
                    | SnapshotError::PasswordField
                    | SnapshotError::TargetDisabled
                    | SnapshotError::UnsupportedControlType
                    | SnapshotError::UnsafeSemantics),
                ) => {
                    log(&format!(
                        "transcript_capture action=read phase=completed result=terminal reason={} generation={} application_key={}",
                        error.as_str(),
                        session.generation,
                        session.baseline.application_key,
                    ));
                    settle_active(&mut active, &sink, &allowed, "destination_changed");
                }
                Err(error) if is_transient_read_error(error) => {
                    if session.last_read_error != Some(error) {
                        log(&format!(
                            "transcript_capture action=read phase=completed result=retry reason={} generation={} application_key={}",
                            error.as_str(),
                            session.generation,
                            session.baseline.application_key,
                        ));
                        session.last_read_error = Some(error);
                    }
                }
                Err(error) => {
                    log(&format!(
                        "transcript_capture action=read phase=completed result=terminal reason={} generation={} application_key={}",
                        error.as_str(),
                        session.generation,
                        session.baseline.application_key,
                    ));
                    settle_active(&mut active, &sink, &allowed, error.as_str());
                }
            }
        }
    }
}

fn activate(pending: &mut Option<Pending>, active: &mut Option<Active>, timings: &CaptureTimings) {
    let Some(next) = pending.take() else { return };
    let (Some(baseline), Some(session_id)) = (next.baseline, next.session_id) else {
        return;
    };
    let deadline = next
        .ended_at_ms
        .map(|_| Instant::now() + timings.total_timeout);
    let (selection_present, selection_chars) = selection_stats(&baseline.selection_text);
    log(&format!(
        "transcript_capture action=activate phase=completed result=passed generation={} application_key={} baseline_chars={} selection_present={selection_present} selection_chars={selection_chars}",
        next.generation,
        baseline.application_key,
        baseline.text.chars().count()
    ));
    *active = Some(Active {
        generation: next.generation,
        session_id,
        started_at_ms: next.started_at_ms,
        source: next.source,
        ended_at_ms: next.ended_at_ms,
        baseline,
        accepted_text: None,
        stable_text: None,
        stable_since: None,
        deadline,
        last_shape: None,
        cleared_reads: 0,
        last_read_error: None,
        insertion: next.insertion,
    });
}

fn is_transient_read_error(error: SnapshotError) -> bool {
    matches!(
        error,
        SnapshotError::UiaTimeout | SnapshotError::Unavailable | SnapshotError::NoFocus
    )
}

/// 输入框被发送/清空后的读数。占位文案（例如「发送消息...」）不是用户听写内容，
/// 不能覆盖已经观察到的最后一个非空候选。
fn is_cleared_text(value: &str) -> bool {
    value.trim().is_empty() || is_placeholder_text(value)
}

fn settle_before_next_begin(
    active: &mut Option<Active>,
    sink: &Arc<Mutex<Option<Sink>>>,
    allowed: &ApplicationAllowList,
) {
    if let Some(session) = active.as_ref() {
        let reason = if session.ended_at_ms.is_some() && session.accepted_text.is_some() {
            "next_session"
        } else {
            "superseded_before_finish"
        };
        settle_active(active, sink, allowed, reason);
    }
}

fn settle_active(
    active: &mut Option<Active>,
    sink: &Arc<Mutex<Option<Sink>>>,
    allowed: &ApplicationAllowList,
    reason: &'static str,
) {
    let Some(session) = active.take() else { return };
    if matches!(
        reason,
        "cleared_after_candidate" | "cleared_before_candidate"
    ) {
        session.insertion.set(FieldInsertionState::Absent);
    } else if session.accepted_text.is_some() {
        session.insertion.set(FieldInsertionState::Present);
    } else if reason == "policy_revoked" {
        session.insertion.set(FieldInsertionState::Unobserved);
    }
    if !allowed.contains_application_key(&session.baseline.application_key) {
        log(&format!(
            "transcript_capture action=cancel phase=completed reason=policy_revoked generation={} application_key={}",
            session.generation, session.baseline.application_key
        ));
        return;
    }
    let shape = session.last_shape;
    let (selection_present, selection_chars) = selection_stats(&session.baseline.selection_text);
    let application_key = session.baseline.application_key.clone();
    let Some(text) = session.accepted_text else {
        log(&format!(
            "transcript_capture action=cancel phase=completed reason={} generation={} application_key={} baseline_chars={} prefix_chars={} suffix_chars={} removed_chars={} inserted_chars={} selection_present={selection_present} selection_chars={selection_chars}",
            reason,
            session.generation,
            session.baseline.application_key,
            session.baseline.text.chars().count(),
            shape.map(|value| value.prefix_chars).unwrap_or(0),
            shape.map(|value| value.suffix_chars).unwrap_or(0),
            shape.map(|value| value.removed_chars).unwrap_or(0),
            shape.map(|value| value.inserted_chars).unwrap_or(0),
        ));
        return;
    };
    if text.chars().count() > MAX_TRANSCRIPT_CHARS {
        log(&format!(
            "transcript_capture action=cancel phase=completed reason=transcript_too_long generation={} application_key={} baseline_chars={} inserted_chars={}",
            session.generation,
            session.baseline.application_key,
            session.baseline.text.chars().count(),
            text.chars().count(),
        ));
        return;
    }
    let ended_at_ms = session.ended_at_ms.unwrap_or_else(now_ms);
    let (local_date_key, utc_offset_minutes) = local_date(ended_at_ms);
    let captured = CapturedTranscript {
        session_id: session.session_id,
        started_at_ms: session.started_at_ms,
        ended_at_ms,
        local_date_key,
        utc_offset_minutes,
        application_key: application_key.clone(),
        application_name: session.baseline.application_name,
        source: session.source,
        text: text.clone(),
        icon_png: session.baseline.icon_png,
    };
    let sink = sink.lock().ok().and_then(|guard| guard.as_ref().cloned());
    if let Some(sink) = sink {
        sink(captured);
        log(&format!(
            "transcript_capture action=save phase=completed result=passed reason={} generation={} application_key={} baseline_chars={} chars={} prefix_chars={} suffix_chars={} removed_chars={} inserted_chars={} selection_present={selection_present} selection_chars={selection_chars} duration_ms={}",
            reason,
            session.generation,
            application_key,
            session.baseline.text.chars().count(),
            text.chars().count(),
            shape.map(|value| value.prefix_chars).unwrap_or(0),
            shape.map(|value| value.suffix_chars).unwrap_or(0),
            shape.map(|value| value.removed_chars).unwrap_or(0),
            shape.map(|value| value.inserted_chars).unwrap_or(0),
            ended_at_ms.saturating_sub(session.started_at_ms)
        ));
    } else {
        log(&format!(
            "transcript_capture action=save phase=completed result=dropped reason=no_sink generation={} application_key={} chars={}",
            session.generation,
            session.baseline.application_key,
            text.chars().count()
        ));
    }
}

fn cancel_state(pending: &mut Option<Pending>, active: &mut Option<Active>, reason: &str) {
    if let Some(next) = pending.as_ref() {
        next.insertion.set(FieldInsertionState::Unobserved);
    }
    if let Some(session) = active.as_ref() {
        session.insertion.set(FieldInsertionState::Unobserved);
    }
    if pending.take().is_some() || active.take().is_some() {
        log(&format!(
            "transcript_capture action=cancel phase=completed reason={reason}"
        ));
    }
}

fn local_date(ended_at_ms: i64) -> (String, i32) {
    let date = Local
        .timestamp_millis_opt(ended_at_ms)
        .single()
        .unwrap_or_else(Local::now);
    (
        date.format("%Y-%m-%d").to_string(),
        date.offset().local_minus_utc() / 60,
    )
}

fn selection_stats(selection: &Option<String>) -> (bool, usize) {
    match selection {
        Some(text) => (true, text.chars().count()),
        None => (false, 0),
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn log(message: &str) {
    crate::gatt_note(message.to_owned());
}

/// 生成一个不会与上一段冲突的会话号。BLE 的 8 位 session id 仍保留在日志里用于对齐。
pub fn new_session_id() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    #[test]
    fn snapshot_errors_expose_stable_diagnostic_reasons() {
        assert_eq!(
            SnapshotError::SelfForegroundWindow.as_str(),
            "self_foreground_window"
        );
        assert_eq!(
            SnapshotError::SelfFocusedElement.as_str(),
            "self_focused_element"
        );
        assert_eq!(SnapshotError::PasswordField.as_str(), "password_field");
        assert_eq!(SnapshotError::TargetDisabled.as_str(), "target_disabled");
        assert_eq!(
            SnapshotError::UnsupportedControlType.as_str(),
            "unsupported_control_type"
        );
        assert_eq!(SnapshotError::UnsafeSemantics.as_str(), "unsafe_semantics");
        assert_eq!(SnapshotError::NotAllowed.as_str(), "not_allowed");
    }

    #[derive(Default)]
    struct FakeState {
        focus_id: String,
        application_key: String,
        application_name: String,
        baseline: String,
        current: String,
        selection_text: Option<String>,
        icon_png: Option<Vec<u8>>,
        snapshot_error: Option<SnapshotError>,
        read_error: Option<SnapshotError>,
        pending_read_errors: std::collections::VecDeque<SnapshotError>,
        reads: usize,
    }

    struct FakeProvider {
        state: Arc<Mutex<FakeState>>,
    }

    impl SnapshotProvider for FakeProvider {
        fn snapshot(&self) -> Result<CaptureSnapshot, SnapshotError> {
            let state = self.state.lock().unwrap();
            if let Some(error) = state.snapshot_error {
                return Err(error);
            }
            Ok(CaptureSnapshot {
                focus_id: state.focus_id.clone(),
                application_key: state.application_key.clone(),
                application_name: state.application_name.clone(),
                text: state.baseline.clone(),
                selection_text: state.selection_text.clone(),
                icon_png: state.icon_png.clone(),
            })
        }

        fn read(&self, focus_id: &str) -> Result<CaptureText, SnapshotError> {
            let mut state = self.state.lock().unwrap();
            if let Some(error) = state.pending_read_errors.pop_front() {
                return Err(error);
            }
            if let Some(error) = state.read_error {
                return Err(error);
            }
            if state.focus_id != focus_id {
                return Err(SnapshotError::FocusChanged);
            }
            state.reads += 1;
            Ok(CaptureText {
                focus_id: state.focus_id.clone(),
                text: state.current.clone(),
                selection_text: state.selection_text.clone(),
                safe: true,
            })
        }
    }

    fn allowed_entry(hash: &str, aumid: Option<&str>) -> AllowedTranscriptApplication {
        AllowedTranscriptApplication {
            identity_hash: hash.to_owned(),
            name: "Chrome".to_owned(),
            application_key: format!("chrome-{hash}"),
            identity_hashes: vec![hash.to_owned()],
            aumid: aumid.map(str::to_owned),
        }
    }

    fn fake_runtime(
        baseline: &str,
        current: &str,
    ) -> (
        TranscriptCaptureRuntime,
        Arc<Mutex<FakeState>>,
        Receiver<CapturedTranscript>,
    ) {
        let state = Arc::new(Mutex::new(FakeState {
            focus_id: "pid:edit:ta".to_owned(),
            application_key: "chrome-0123456789abcdef".to_owned(),
            application_name: "Chrome".to_owned(),
            baseline: baseline.to_owned(),
            current: current.to_owned(),
            ..FakeState::default()
        }));
        let provider = Arc::new(FakeProvider {
            state: Arc::clone(&state),
        });
        let (sink, receiver) = channel();
        let runtime = TranscriptCaptureRuntime::new(
            provider,
            CaptureTimings {
                initial_snapshot_timeout: Duration::from_millis(200),
                poll_interval: Duration::from_millis(10),
                stable_duration: Duration::from_millis(60),
                total_timeout: Duration::from_millis(600),
                uia_timeout: Duration::from_millis(100),
            },
        );
        runtime.set_sink(Arc::new(move |capture| {
            let _ = sink.send(capture);
        }));
        runtime.set_allowed_applications(vec![allowed_entry("0123456789abcdef", None)]);
        runtime.set_enabled(true);
        (runtime, state, receiver)
    }

    fn wait_for_capture(receiver: &Receiver<CapturedTranscript>) -> Option<CapturedTranscript> {
        receiver.recv_timeout(Duration::from_secs(2)).ok()
    }

    /// 等第一次读回发生后再改动目标文字，避免测试依赖固定 sleep 与调度抖动。
    fn wait_for_first_read(state: &Arc<Mutex<FakeState>>) {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if state.lock().unwrap().reads > 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("capture worker never read the target");
    }

    #[test]
    fn audio_recording_requires_both_reflections_and_audio_switches() {
        let (runtime, _state, _receiver) = fake_runtime("", "");
        assert!(!runtime.is_audio_recording_enabled());
        runtime.set_audio_recording_enabled(true);
        assert!(runtime.is_audio_recording_enabled());
        runtime.set_enabled(false);
        assert!(!runtime.is_audio_recording_enabled());
    }

    #[test]
    fn saves_only_the_continuous_insertion() {
        let (runtime, _state, receiver) = fake_runtime("今天见。", "今天见。晚上七点。");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        let captured = wait_for_capture(&receiver).expect("capture");
        assert_eq!(captured.text, "晚上七点。");
        assert_eq!(captured.session_id, "session-1");
        assert_eq!(captured.application_name, "Chrome");
        assert_eq!(captured.source, TranscriptSource::BluetoothRemote);
    }

    #[test]
    fn insertion_probe_tracks_absent_present_and_cleared() {
        let (runtime, state, receiver) = fake_runtime("旧草稿", "旧草稿");
        let probe = runtime.insertion_probe();
        runtime.begin_pending(1_000);
        runtime.bind_session("session-probe".to_owned());
        let deadline = Instant::now() + Duration::from_secs(1);
        while probe.state() != FieldInsertionState::Absent && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(probe.state(), FieldInsertionState::Absent);

        state.lock().unwrap().current = "旧草稿今天见。".to_owned();
        runtime.finish_session(2_000);
        let deadline = Instant::now() + Duration::from_secs(1);
        while probe.state() != FieldInsertionState::Present && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(probe.state(), FieldInsertionState::Present);

        state.lock().unwrap().current = "旧草稿".to_owned();
        let deadline = Instant::now() + Duration::from_secs(1);
        while probe.state() != FieldInsertionState::Absent && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(probe.state(), FieldInsertionState::Absent);
        // 撤回后仍保留最后一次候选用于回眸存档。
        let captured = wait_for_capture(&receiver).expect("capture after clear");
        assert_eq!(captured.text, "今天见。");
    }

    #[test]
    fn keeps_the_phone_remote_source_for_phone_voice_sessions() {
        let (runtime, _state, receiver) = fake_runtime("", "手机说的");
        runtime.begin_pending_with_source(1_000, TranscriptSource::PhoneRemote);
        runtime.bind_session("session-phone".to_owned());
        runtime.finish_session(2_000);
        let captured = wait_for_capture(&receiver).expect("capture");
        assert_eq!(captured.text, "手机说的");
        assert_eq!(captured.source, TranscriptSource::PhoneRemote);
    }

    #[test]
    fn keeps_the_last_candidate_when_the_field_clears_to_a_placeholder() {
        let (runtime, state, receiver) = fake_runtime("旧草稿", "旧草稿今天见。");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        wait_for_first_read(&state);
        state.lock().unwrap().current = "发送消息...".to_owned();
        let captured = wait_for_capture(&receiver).expect("capture after send");
        assert_eq!(captured.text, "今天见。");
    }

    #[test]
    fn keeps_the_last_candidate_when_the_field_returns_to_baseline() {
        let (runtime, state, receiver) = fake_runtime("旧草稿", "旧草稿今天见。");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        wait_for_first_read(&state);
        state.lock().unwrap().current = "旧草稿".to_owned();
        let captured = wait_for_capture(&receiver).expect("capture after send");
        assert_eq!(captured.text, "今天见。");
    }

    #[test]
    fn carries_the_baseline_application_icon() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文新增");
        state.lock().unwrap().icon_png = Some(b"png".to_vec());
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        let captured = wait_for_capture(&receiver).expect("capture");
        assert_eq!(captured.icon_png.as_deref(), Some(b"png".as_slice()));
    }

    #[test]
    fn saves_replacement_when_the_whole_baseline_was_selected() {
        let (runtime, state, receiver) = fake_runtime("旧稿内容", "新内容");
        state.lock().unwrap().selection_text = Some("旧稿内容".to_owned());
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        let captured = wait_for_capture(&receiver).expect("replacement capture");
        assert_eq!(captured.text, "新内容");
    }

    #[test]
    fn does_not_save_when_text_does_not_change() {
        let (runtime, _state, receiver) = fake_runtime("原文", "原文");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        assert!(receiver.recv_timeout(Duration::from_millis(900)).is_err());
    }

    #[test]
    fn saves_accepted_candidate_when_destination_changes() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文新增");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        wait_for_first_read(&state);
        state.lock().unwrap().read_error = Some(SnapshotError::FocusChanged);
        let captured = wait_for_capture(&receiver).expect("accepted capture");
        assert_eq!(captured.text, "新增");
    }

    #[test]
    fn retries_transient_no_focus_before_saving_text() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文新增");
        state.lock().unwrap().pending_read_errors =
            std::collections::VecDeque::from([SnapshotError::NoFocus, SnapshotError::NoFocus]);
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        let captured = wait_for_capture(&receiver).expect("capture after transient no_focus");
        assert_eq!(captured.text, "新增");
    }

    #[test]
    fn cancels_when_destination_changes_before_any_candidate() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        std::thread::sleep(Duration::from_millis(20));
        state.lock().unwrap().read_error = Some(SnapshotError::FocusChanged);
        assert!(receiver.recv_timeout(Duration::from_millis(500)).is_err());
    }

    #[test]
    fn next_session_settles_the_previous_candidate() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文新增");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        wait_for_first_read(&state);
        state.lock().unwrap().baseline = "原文新增".to_owned();
        state.lock().unwrap().current = "原文新增第二段".to_owned();
        runtime.begin_pending(3_000);
        runtime.bind_session("session-2".to_owned());
        let captured = wait_for_capture(&receiver).expect("previous capture");
        assert_eq!(captured.text, "新增");
    }

    #[test]
    fn disabling_cancels_active_capture() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文新增");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        wait_for_first_read(&state);
        runtime.set_enabled(false);
        assert!(receiver.recv_timeout(Duration::from_millis(500)).is_err());
    }

    #[test]
    fn unsafe_baseline_is_not_captured() {
        let state = Arc::new(Mutex::new(FakeState {
            focus_id: "pid:edit:ta".to_owned(),
            application_key: "chrome-0123456789abcdef".to_owned(),
            application_name: "Chrome".to_owned(),
            baseline: String::new(),
            current: "新增".to_owned(),
            snapshot_error: Some(SnapshotError::UnsupportedControlType),
            ..FakeState::default()
        }));
        let provider = Arc::new(FakeProvider {
            state: Arc::clone(&state),
        });
        let (sink, receiver) = channel();
        let mut runtime = TranscriptCaptureRuntime::new(
            provider,
            CaptureTimings {
                initial_snapshot_timeout: Duration::from_millis(40),
                poll_interval: Duration::from_millis(10),
                stable_duration: Duration::from_millis(20),
                total_timeout: Duration::from_millis(100),
                uia_timeout: Duration::from_millis(50),
            },
        );
        runtime.set_sink(Arc::new(move |capture| {
            let _ = sink.send(capture);
        }));
        runtime.set_allowed_applications(vec![allowed_entry("0123456789abcdef", None)]);
        runtime.set_enabled(true);
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
        runtime.shutdown();
    }

    #[test]
    fn skips_capture_for_an_application_not_in_the_allowlist() {
        let (runtime, _state, receiver) = fake_runtime("原文", "原文新增");
        runtime.set_allowed_applications(vec![allowed_entry("ffffffffffffffff", None)]);
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn skips_capture_when_the_allowlist_is_empty() {
        let (runtime, _state, receiver) = fake_runtime("原文", "原文新增");
        runtime.set_allowed_applications(Vec::new());
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        assert!(receiver.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn revoking_the_application_mid_session_cancels_capture() {
        let (runtime, state, receiver) = fake_runtime("原文", "原文新增");
        runtime.begin_pending(1_000);
        runtime.bind_session("session-1".to_owned());
        runtime.finish_session(2_000);
        wait_for_first_read(&state);
        runtime.set_allowed_applications(vec![allowed_entry("ffffffffffffffff", None)]);
        assert!(receiver.recv_timeout(Duration::from_millis(500)).is_err());
    }

    #[test]
    fn allowlist_matches_identity_aliases_and_window_aumid() {
        assert!(ApplicationAllowList::default().is_empty());
        let allow = ApplicationAllowList::default();
        let mut entry = allowed_entry("0123456789abcdef", Some("Chrome"));
        entry.identity_hashes.push("fedcba9876543210".to_owned());
        allow.set(vec![entry, allowed_entry("bad", None)]);
        assert_eq!(allow.count(), 1);
        assert!(allow.contains_application_key("chrome-0123456789abcdef"));
        assert!(allow.contains_application_key("chrome-fedcba9876543210"));
        assert!(!allow.contains_application_key("chrome-ffffffffffffffff"));
        assert!(!allow.contains_application_key("chrome-123"));
        assert!(!allow.contains_application_key("__unknown__"));
        assert!(allow
            .resolve_application("other-ffffffffffffffff", Some("chrome"), None)
            .is_some());
        assert!(allow
            .resolve_application("other-ffffffffffffffff", None, None)
            .is_none());
        assert!(allow
            .resolve_application("chrome-fedcba9876543210", Some("Other"), None)
            .is_some());
    }

    #[test]
    fn allowlist_matches_executable_hash_when_process_reports_aumid() {
        let allow = ApplicationAllowList::default();
        let exe = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let mut entry = allowed_entry("0123456789abcdef", None);
        entry.identity_hashes.push(application_identity_hash(exe));
        allow.set(vec![entry]);
        assert!(allow
            .resolve_application("Chrome-ffffffffffffffff", None, Some(exe))
            .is_some());
        assert!(allow
            .resolve_application("Chrome-ffffffffffffffff", None, None)
            .is_none());
    }

    #[test]
    fn settling_a_revoked_application_drops_the_capture() {
        let allow = ApplicationAllowList::default();
        let (sender, receiver) = channel();
        let sink: Arc<Mutex<Option<Sink>>> = Arc::new(Mutex::new(Some(Arc::new(
            move |capture: CapturedTranscript| {
                let _ = sender.send(capture);
            },
        ))));
        let mut active = Some(Active {
            generation: 1,
            session_id: "session-revoked".to_owned(),
            started_at_ms: 1_000,
            source: TranscriptSource::BluetoothRemote,
            ended_at_ms: Some(2_000),
            baseline: CaptureSnapshot {
                focus_id: "pid:edit:ta".to_owned(),
                application_key: "chrome-0123456789abcdef".to_owned(),
                application_name: "Chrome".to_owned(),
                text: String::new(),
                selection_text: None,
                icon_png: None,
            },
            accepted_text: Some("新文字".to_owned()),
            stable_text: Some("新文字".to_owned()),
            stable_since: Some(Instant::now()),
            deadline: Some(Instant::now()),
            last_shape: None,
            cleared_reads: 0,
            last_read_error: None,
            insertion: FieldInsertionProbe::new(),
        });
        settle_active(&mut active, &sink, &allow, "stable");
        assert!(active.is_none());
        assert!(receiver.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn allowlist_rejects_restricted_applications_and_window_aumid() {
        let allow = ApplicationAllowList::default();
        let chrome = allowed_entry("0123456789abcdef", Some("Chrome"));
        let wechat = AllowedTranscriptApplication {
            identity_hash: "1111111111111111".to_owned(),
            name: "微信".to_owned(),
            application_key: "微信-1111111111111111".to_owned(),
            identity_hashes: vec!["1111111111111111".to_owned()],
            aumid: None,
        };
        let workbuddy = AllowedTranscriptApplication {
            identity_hash: "2222222222222222".to_owned(),
            name: "WorkBuddy".to_owned(),
            application_key: "WorkBuddy-2222222222222222".to_owned(),
            identity_hashes: vec!["2222222222222222".to_owned()],
            aumid: None,
        };
        allow.set(vec![chrome, wechat, workbuddy]);
        assert_eq!(allow.count(), 1);
        assert!(!allow.contains_application_key("微信-1111111111111111"));
        assert!(!allow.contains_application_key("WorkBuddy-2222222222222222"));
        assert!(allow
            .resolve_application("chrome-0123456789abcdef", Some("Chrome"), None)
            .is_some());
        assert!(allow
            .resolve_application("other-ffffffffffffffff", Some("Tencent.WeChat"), None)
            .is_none());
    }
}
