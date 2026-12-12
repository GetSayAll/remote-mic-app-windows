//! 用户主动触发的诊断上传（公开宿主侧）。
//!
//! 结构对齐 Mac `DiagnosticLogUploader`：
//! - 公开宿主只收集**已规范化**的小事件（最多 [`event::MAX_EVENTS`] 条）；
//! - 用户点击「发送诊断信息」时才读取事件；
//! - 发送实现来自 `hook.rs` 注入的私有传输层（Sentry）。公开构建没有实现，
//!   [`DiagnosticUploadService::state`] 返回 `available=false`，界面不显示入口。
//!
//! 这里**不读取**磁盘上的 `sayall-diagnostic.log`，也不上传其原文。日志仍只
//! 留在本机供用户打开目录后自行提供；Sentry 只接收稳定的状态、计数和耗时。

mod event;
mod hook;
mod runtime;

pub use event::approved_event_line;
pub use runtime::{
    DiagnosticUploadConfigurationState, DiagnosticUploadError, DiagnosticUploadRuntime,
    DiagnosticUploadState,
};

use event::{canonical_event, DiagnosticEventStore};
use sayall_core::{AppLanguage, VoiceInputTool, VoiceSessionState};
use sayall_windows::{AudioPhase, ConnectionPhase, PlatformSnapshot};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 启动时读到的设置快照。事件只带稳定 token；用户在会话中途改工具时，下一次
/// 启动才会更新（与 Mac 的环境快照语义一致）。
#[derive(Debug, Clone, Copy)]
pub struct DiagnosticUploadMetadata {
    pub voice_tool: Option<VoiceInputTool>,
    pub app_language: AppLanguage,
}

pub struct DiagnosticUploadService {
    runtime: Option<Arc<dyn DiagnosticUploadRuntime>>,
    events: DiagnosticEventStore,
    observer: Mutex<SnapshotObserver>,
    uploading: AtomicBool,
    metadata: DiagnosticUploadMetadata,
}

#[derive(Debug, Default)]
struct SnapshotObserver {
    initialized: bool,
    last_connection: Option<ConnectionPhase>,
    last_connection_event: Option<(&'static str, &'static str, &'static str)>,
    last_audio: Option<AudioPhase>,
    last_audio_event: Option<(&'static str, &'static str, &'static str)>,
    had_audio_failure: bool,
    first_audio_ready_seen: bool,
    last_voice: Option<VoiceSessionState>,
    last_decoded_samples: u64,
    last_connection_generation: u64,
    pending_voice: Option<PendingVoice>,
    terminal_failure_recorded: bool,
    last_capture_health: Option<String>,
    last_audio_device_kind: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct PendingVoice {
    started_at_ms: u64,
    baseline_samples: u64,
}

impl DiagnosticUploadService {
    pub fn new(metadata: DiagnosticUploadMetadata) -> Self {
        Self {
            runtime: hook::install(),
            events: DiagnosticEventStore::default(),
            observer: Mutex::new(SnapshotObserver::default()),
            uploading: AtomicBool::new(false),
            metadata,
        }
    }

    #[cfg(test)]
    fn with_runtime(
        metadata: DiagnosticUploadMetadata,
        runtime: Option<Arc<dyn DiagnosticUploadRuntime>>,
    ) -> Self {
        Self {
            runtime,
            events: DiagnosticEventStore::default(),
            observer: Mutex::new(SnapshotObserver::default()),
            uploading: AtomicBool::new(false),
            metadata,
        }
    }

    pub fn state(&self) -> DiagnosticUploadState {
        DiagnosticUploadState::from_runtime(self.runtime.as_ref())
    }

    /// 每秒随 `get_runtime_snapshot` 调用；只在状态跳变时记录事件。
    pub fn observe_runtime(
        &self,
        app_version: &str,
        platform: &PlatformSnapshot,
        capture_health: &str,
    ) {
        if self.runtime.is_none() {
            return;
        }
        let mut observer = self
            .observer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let audio_kind = audio_device_kind(platform);
        observer.last_audio_device_kind = Some(audio_kind.clone());

        if !observer.initialized {
            observer.initialized = true;
            observer.last_connection = Some(platform.connection.phase);
            observer.last_connection_event = connection_transition(platform.connection.phase);
            observer.last_audio = Some(platform.audio.phase);
            // 初始状态本身不上传；只把「已经 Ready / 已经 Failed」记进后续
            // reason 判定，避免把首次恢复误写成 startup。
            observer.first_audio_ready_seen = platform.audio.phase == AudioPhase::Ready;
            observer.had_audio_failure = platform.audio.phase == AudioPhase::Failed;
            observer.last_voice = Some(platform.connection.voice_state);
            observer.last_decoded_samples = platform.connection.decoded_samples;
            observer.last_connection_generation = platform.connection.generation;
            observer.last_capture_health = Some(capture_health.to_owned());
            self.record_environment(app_version, platform, &audio_kind);
            return;
        }

        if platform.connection.generation != observer.last_connection_generation {
            observer.last_connection_generation = platform.connection.generation;
            observer.last_decoded_samples = platform.connection.decoded_samples;
            observer.pending_voice = None;
        }

        if observer.last_connection != Some(platform.connection.phase) {
            observer.last_connection = Some(platform.connection.phase);
            if let Some(transition) = connection_transition(platform.connection.phase) {
                if observer.last_connection_event != Some(transition) {
                    observer.last_connection_event = Some(transition);
                    self.record_transition(
                        "remote",
                        "connection",
                        transition,
                        &[
                            ("source", "bluetooth".to_owned()),
                            ("remote_model_family", "xiaomi".to_owned()),
                        ],
                    );
                }
            }
        }

        if observer.last_audio != Some(platform.audio.phase) {
            observer.last_audio = Some(platform.audio.phase);
            // 分开借用：audio_transition 同时读写两个状态位，不能在一个调用里
            // 对 observer 的两个字段各取 &mut。
            let mut first_audio_ready_seen = observer.first_audio_ready_seen;
            let mut had_audio_failure = observer.had_audio_failure;
            let transition = audio_transition(
                platform.audio.phase,
                first_audio_ready_seen,
                had_audio_failure,
                &mut first_audio_ready_seen,
                &mut had_audio_failure,
            );
            observer.first_audio_ready_seen = first_audio_ready_seen;
            observer.had_audio_failure = had_audio_failure;
            if let Some(transition) = transition {
                if observer.last_audio_event != Some(transition) {
                    observer.last_audio_event = Some(transition);
                    self.record_transition(
                        "audio",
                        "configure",
                        transition,
                        &[
                            ("source", "app".to_owned()),
                            ("audio_device_kind", audio_kind.clone()),
                        ],
                    );
                }
            }
        }

        let voice = platform.connection.voice_state;
        let decoded = platform.connection.decoded_samples;
        let terminal_failures = sayall_windows::take_voice_terminal_failures();
        for failure in &terminal_failures {
            self.record_voice_event(
                "failed",
                "failed",
                failure.reason,
                Some((failure.samples, None)),
                Some(&audio_kind),
            );
        }
        if !terminal_failures.is_empty() {
            observer.terminal_failure_recorded = true;
        }
        if observer.last_voice != Some(voice) {
            if voice == VoiceSessionState::Streaming {
                observer.pending_voice = Some(PendingVoice {
                    started_at_ms: now_ms(),
                    baseline_samples: observer.last_decoded_samples,
                });
                self.record_voice_event(
                    "started",
                    "accepted",
                    "voice_start",
                    None,
                    Some(&audio_kind),
                );
                observer.terminal_failure_recorded = false;
            } else if observer.last_voice != Some(VoiceSessionState::Idle)
                && voice == VoiceSessionState::Idle
            {
                let pending = observer.pending_voice.take();
                let baseline = pending
                    .map(|pending| pending.baseline_samples)
                    .unwrap_or(observer.last_decoded_samples);
                let samples = decoded.saturating_sub(baseline);
                let elapsed = pending.map(|pending| now_ms().saturating_sub(pending.started_at_ms));
                if observer.terminal_failure_recorded {
                    observer.terminal_failure_recorded = false;
                } else if samples > 0 {
                    self.record_voice_event(
                        "completed",
                        "passed",
                        "voice_stopped",
                        Some((samples, elapsed)),
                        Some(&audio_kind),
                    );
                } else {
                    self.record_voice_event(
                        "failed",
                        "failed",
                        "no_samples",
                        Some((0, elapsed)),
                        Some(&audio_kind),
                    );
                }
            }
            observer.last_voice = Some(voice);
        } else if voice == VoiceSessionState::Idle
            && decoded > observer.last_decoded_samples
            && !observer.terminal_failure_recorded
        {
            // 轮询间隔内完成了一次很短的会话：没有观察到 Streaming，但累计
            // 采样数增长仍是真实语音；补一条完成事件，避免漏报。
            let samples = decoded.saturating_sub(observer.last_decoded_samples);
            self.record_voice_event(
                "completed",
                "passed",
                "voice_stopped",
                Some((samples, None)),
                Some(&audio_kind),
            );
        } else if voice == VoiceSessionState::Idle {
            observer.terminal_failure_recorded = false;
        }
        observer.last_decoded_samples = decoded;

        if observer.last_capture_health.as_deref() != Some(capture_health) {
            observer.last_capture_health = Some(capture_health.to_owned());
            if let Some((result, reason)) = capture_transition(capture_health) {
                self.record_transition(
                    "permission",
                    "key_capture",
                    (observed_phase(), result, reason),
                    &[("source", "app".to_owned())],
                );
            }
        }
    }

    /// 向导语音测试的终态：只接受 `passed` / `failed`，原因映射成固定 token。
    pub fn record_frontend_voice_attempt(
        &self,
        event: &str,
        phase: &str,
        result: &str,
        reason: &str,
        elapsed_ms: u64,
    ) {
        if self.runtime.is_none() || event != "onboarding" || phase != "voice_attempt" {
            return;
        }
        let Some(mapped_reason) = onboarding_reason(result, reason) else {
            return;
        };
        let mapped_result = if result == "passed" {
            "passed"
        } else {
            "failed"
        };
        let audio_kind = self
            .observer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .last_audio_device_kind
            .clone();
        let mut fields = vec![
            ("source", "onboarding".to_owned()),
            (
                "voice_tool",
                voice_tool_token(self.metadata.voice_tool).to_owned(),
            ),
            ("elapsed_ms", elapsed_ms.to_string()),
        ];
        if let Some(audio_kind) = audio_kind {
            fields.push(("audio_device_kind", audio_kind));
        }
        if let Some(line) = canonical_event(
            "onboarding",
            "voice_test",
            "completed",
            mapped_result,
            mapped_reason,
            &fields,
        ) {
            self.events.record(line);
        }
    }

    /// 用户点击「发送诊断信息」。失败时事件保留，可再次发送。
    pub fn send(&self) -> Result<usize, DiagnosticUploadError> {
        let Some(runtime) = &self.runtime else {
            return Err(DiagnosticUploadError::ServiceNotConfigured);
        };
        match runtime.configuration_state() {
            DiagnosticUploadConfigurationState::Configured => {}
            DiagnosticUploadConfigurationState::Invalid => {
                return Err(DiagnosticUploadError::InvalidServiceConfiguration)
            }
            DiagnosticUploadConfigurationState::Unavailable => {
                return Err(DiagnosticUploadError::ServiceNotConfigured)
            }
        }
        if self.uploading.swap(true, Ordering::SeqCst) {
            sayall_windows::gatt_note(
                "diagnostic_upload action=send phase=completed result=failed reason=already_uploading"
                    .to_owned(),
            );
            return Err(DiagnosticUploadError::UploadFailed);
        }
        let _guard = UploadingGuard(&self.uploading);

        let approved: Vec<String> = self
            .events
            .snapshot()
            .into_iter()
            .filter(|line| approved_event_line(line).is_some())
            .collect();
        if approved.is_empty() {
            sayall_windows::gatt_note(
                "diagnostic_upload action=send phase=completed result=failed reason=no_logs"
                    .to_owned(),
            );
            return Err(DiagnosticUploadError::NoLogs);
        }

        let started = Instant::now();
        match runtime.upload(approved.clone()) {
            Ok(count) => {
                self.events.acknowledge(&approved);
                sayall_windows::gatt_note(format!(
                    "diagnostic_upload action=send phase=completed result=passed count={count} elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                Ok(count)
            }
            Err(error) => {
                sayall_windows::gatt_note(format!(
                    "diagnostic_upload action=send phase=completed result=failed reason={} elapsed_ms={}",
                    error.code(),
                    started.elapsed().as_millis()
                ));
                Err(error)
            }
        }
    }

    fn record_environment(&self, app_version: &str, platform: &PlatformSnapshot, audio_kind: &str) {
        let fields = vec![
            ("audio_device_kind", audio_kind.to_owned()),
            (
                "voice_tool",
                voice_tool_token(self.metadata.voice_tool).to_owned(),
            ),
            (
                "build_channel",
                option_env!("SAYALL_BUILD_CHANNEL")
                    .unwrap_or("unknown")
                    .to_owned(),
            ),
            ("capability_signature", capability_signature(platform)),
            ("app_version", version_token(app_version)),
            (
                "app_build",
                version_token(option_env!("SAYALL_APP_BUILD").unwrap_or("unknown")),
            ),
            ("os_major", os_major()),
            ("cpu_architecture", std::env::consts::ARCH.to_owned()),
            (
                "app_language",
                app_language_token(self.metadata.app_language).to_owned(),
            ),
        ];
        if let Some(line) = canonical_event(
            "environment",
            "snapshot",
            "completed",
            "observed",
            "app_launch",
            &fields,
        ) {
            self.events.record(line);
        }
    }

    fn record_transition(
        &self,
        component: &str,
        action: &str,
        transition: (&'static str, &'static str, &'static str),
        fields: &[(&str, String)],
    ) {
        if let Some(line) = canonical_event(
            component,
            action,
            transition.0,
            transition.1,
            transition.2,
            fields,
        ) {
            self.events.record(line);
        }
    }

    fn record_voice_event(
        &self,
        phase: &str,
        result: &str,
        reason: &str,
        samples: Option<(u64, Option<u64>)>,
        audio_kind: Option<&str>,
    ) {
        let mut fields = vec![
            ("source", "bluetooth".to_owned()),
            ("remote_model_family", "xiaomi".to_owned()),
            (
                "voice_tool",
                voice_tool_token(self.metadata.voice_tool).to_owned(),
            ),
        ];
        if let Some(audio_kind) = audio_kind {
            fields.push(("audio_device_kind", audio_kind.to_owned()));
        }
        if let Some((samples, elapsed)) = samples {
            fields.push(("samples", samples.to_string()));
            fields.push(("received_samples", samples.to_string()));
            if let Some(elapsed) = elapsed {
                fields.push(("elapsed_ms", elapsed.to_string()));
            }
        }
        if let Some(line) = canonical_event("voice", "session", phase, result, reason, &fields) {
            self.events.record(line);
        }
    }

    #[cfg(test)]
    fn events(&self) -> Vec<String> {
        self.events.snapshot()
    }
}

struct UploadingGuard<'a>(&'a AtomicBool);

impl Drop for UploadingGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn connection_transition(
    phase: ConnectionPhase,
) -> Option<(&'static str, &'static str, &'static str)> {
    match phase {
        ConnectionPhase::Idle | ConnectionPhase::Disconnected => {
            Some(("stopped", "stopped", "bridge_stopped"))
        }
        ConnectionPhase::Connecting => Some(("started", "pending", "connecting")),
        ConnectionPhase::Discovering | ConnectionPhase::AwaitingCapabilities => {
            Some(("started", "pending", "discovering"))
        }
        ConnectionPhase::Ready | ConnectionPhase::Streaming | ConnectionPhase::Draining => {
            Some(("completed", "connected", "ready"))
        }
        ConnectionPhase::Reconnecting => Some(("started", "pending", "reconnecting")),
        ConnectionPhase::Suspended => Some(("failed", "unavailable", "system_suspended")),
        ConnectionPhase::Failed => Some(("failed", "failed", "bridge_failed")),
    }
}

fn audio_transition(
    phase: AudioPhase,
    first_ready_seen: bool,
    had_failure: bool,
    first_ready_seen_out: &mut bool,
    had_failure_out: &mut bool,
) -> Option<(&'static str, &'static str, &'static str)> {
    match phase {
        AudioPhase::Ready => {
            let reason = if had_failure {
                "recovery"
            } else if first_ready_seen {
                "voice_start"
            } else {
                "startup"
            };
            *first_ready_seen_out = true;
            *had_failure_out = false;
            Some(("completed", "ready", reason))
        }
        AudioPhase::Failed => {
            *had_failure_out = true;
            Some((
                "completed",
                "failed",
                if first_ready_seen {
                    "voice_start"
                } else {
                    "startup"
                },
            ))
        }
        AudioPhase::Unsupported => Some(("completed", "failed", "unavailable")),
        AudioPhase::Unconfigured | AudioPhase::Streaming | AudioPhase::Draining => None,
    }
}

fn capture_transition(health: &str) -> Option<(&'static str, &'static str)> {
    match health {
        "active" => Some(("granted", "status_changed")),
        "inactive" | "off" => Some(("denied", "status_changed")),
        _ => None,
    }
}

fn observed_phase() -> &'static str {
    "observed"
}

fn onboarding_reason(result: &str, reason: &str) -> Option<&'static str> {
    if result == "passed" {
        return Some("passed");
    }
    if result != "failed" {
        return None;
    }
    Some(match reason {
        "voice.no_transcript" => "no_transcript",
        "voice.manual_input" | "voice.manual_input_detected" => "manual_input",
        "voice.focus_lost" => "input_target_focus_lost",
        "voice.audio_output_unavailable"
        | "voice.audio_capture_failed"
        | "voice.audio_incomplete"
        | "voice.audio_enqueue_failed"
        | "voice.playback_interrupted" => "audio_delivery_failed",
        "snapshot_read_failed" => "input_target_not_ready",
        _ => "session_stopped",
    })
}

fn audio_device_kind(platform: &PlatformSnapshot) -> String {
    if !platform.wasapi_ready {
        return "unavailable".to_owned();
    }
    match (
        platform.audio.selected_endpoint_id.as_deref(),
        platform.audio.selected_endpoint_name.as_deref(),
    ) {
        (Some(_), Some(name)) if name.to_ascii_lowercase().contains("cable") => {
            "vb_cable".to_owned()
        }
        (Some(_), Some(_)) => "other".to_owned(),
        _ => "not_configured".to_owned(),
    }
}

fn voice_tool_token(tool: Option<VoiceInputTool>) -> &'static str {
    match tool {
        None => "unselected",
        Some(VoiceInputTool::Wechat) => "weixin",
        Some(VoiceInputTool::Doubao) => "doubao",
        Some(VoiceInputTool::Vokie) => "vokie",
        Some(VoiceInputTool::Typeless) => "typeless",
        Some(VoiceInputTool::Other) => "other",
    }
}

fn app_language_token(language: AppLanguage) -> &'static str {
    match language {
        AppLanguage::System => "system",
        AppLanguage::SimplifiedChinese => "zh-Hans",
        AppLanguage::English => "en",
    }
}

fn capability_signature(platform: &PlatformSnapshot) -> String {
    let mut capabilities = Vec::new();
    for (name, available) in [
        ("windows_api", platform.windows_api_available),
        ("ble_scan", platform.ble_scan_available),
        ("ble_voice", platform.ble_voice_ready),
        ("wasapi", platform.wasapi_ready),
        ("raw_input", platform.raw_input_ready),
        ("send_input", platform.send_input_ready),
    ] {
        if available {
            capabilities.push(name);
        }
    }
    capabilities.sort_unstable();
    let digest = Sha256::digest(capabilities.join(",").as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn version_token(value: &str) -> String {
    let mut token: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.') {
                character
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if token.is_empty() {
        token.push_str("unknown");
    }
    token
}

fn os_major() -> String {
    #[cfg(windows)]
    {
        sayall_windows::compatibility::current_windows_version()
            .major
            .to_string()
    }
    #[cfg(not(windows))]
    {
        "unknown".to_owned()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sayall_windows::button_mapping::ButtonMappingSnapshot;
    use sayall_windows::raw_input::RawInputSnapshot;
    use sayall_windows::{AudioSnapshot, ConnectionSnapshot};
    use std::sync::Mutex;

    static OBSERVE_LOCK: Mutex<()> = Mutex::new(());

    fn observe(
        service: &DiagnosticUploadService,
        version: &str,
        snapshot: &PlatformSnapshot,
        capture_health: &str,
    ) {
        let _guard = OBSERVE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        service.observe_runtime(version, snapshot, capture_health);
    }

    #[derive(Default)]
    struct FakeRuntime {
        state: DiagnosticUploadConfigurationState,
        fail: bool,
        received: Mutex<Vec<Vec<String>>>,
    }

    impl Default for DiagnosticUploadConfigurationState {
        fn default() -> Self {
            Self::Unavailable
        }
    }

    impl DiagnosticUploadRuntime for FakeRuntime {
        fn configuration_state(&self) -> DiagnosticUploadConfigurationState {
            self.state
        }

        fn upload(&self, canonical_lines: Vec<String>) -> Result<usize, DiagnosticUploadError> {
            if self.fail {
                return Err(DiagnosticUploadError::UploadFailed);
            }
            let count = canonical_lines.len();
            self.received
                .lock()
                .expect("received")
                .push(canonical_lines);
            Ok(count)
        }
    }

    fn metadata() -> DiagnosticUploadMetadata {
        DiagnosticUploadMetadata {
            voice_tool: Some(VoiceInputTool::Doubao),
            app_language: AppLanguage::SimplifiedChinese,
        }
    }

    fn platform() -> PlatformSnapshot {
        PlatformSnapshot {
            platform: "windows".to_owned(),
            windows_api_available: true,
            ble_scan_available: true,
            ble_voice_ready: true,
            wasapi_ready: true,
            raw_input_ready: true,
            send_input_ready: true,
            verification_status: "test".to_owned(),
            connection: ConnectionSnapshot::default(),
            audio: AudioSnapshot {
                selected_endpoint_id: Some("private-endpoint-id".to_owned()),
                selected_endpoint_name: Some("私人音频端点".to_owned()),
                ..AudioSnapshot::default()
            },
            raw_input: RawInputSnapshot::default(),
            button_mapping: ButtonMappingSnapshot::default(),
            voice_priority: Default::default(),
        }
    }

    fn configured_service(fake: Arc<FakeRuntime>) -> DiagnosticUploadService {
        DiagnosticUploadService::with_runtime(
            metadata(),
            Some(fake as Arc<dyn DiagnosticUploadRuntime>),
        )
    }

    #[test]
    fn public_service_without_runtime_has_no_events_and_no_upload() {
        let service = DiagnosticUploadService::with_runtime(metadata(), None);
        let mut snapshot = platform();
        snapshot.connection.phase = ConnectionPhase::Ready;
        observe(&service, "1.9.12", &snapshot, "active");
        assert!(service.events().is_empty());
        assert_eq!(
            service.send(),
            Err(DiagnosticUploadError::ServiceNotConfigured)
        );
        let state = service.state();
        assert!(!state.available);
        assert_eq!(
            state.configuration,
            DiagnosticUploadConfigurationState::Unavailable
        );
    }

    #[test]
    fn environment_and_transitions_record_only_stable_tokens() {
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        observe(&service, "1.9.12+build.7", &platform(), "off");

        let mut next = platform();
        next.connection.phase = ConnectionPhase::Ready;
        next.connection.decoded_samples = 320;
        next.connection.voice_state = VoiceSessionState::Idle;
        next.audio.phase = AudioPhase::Ready;
        observe(&service, "1.9.12+build.7", &next, "active");

        let events = service.events();
        assert!(events
            .iter()
            .any(|line| line.contains("component=environment")));
        assert!(events.iter().any(|line| line.contains("component=remote")));
        assert!(events.iter().any(|line| line.contains("component=audio")));
        assert!(events
            .iter()
            .any(|line| line.contains("component=permission")));
        assert!(events
            .iter()
            .any(|line| line.contains("component=voice") && line.contains("voice_stopped")));
        for line in &events {
            assert!(!line.contains("私人音频端点"));
            assert!(!line.contains("private-endpoint-id"));
            assert!(!line.contains("1.9.12+build.7"));
        }
    }

    #[test]
    fn voice_streaming_and_idle_keep_samples_and_elapsed() {
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        let mut snapshot = platform();
        observe(&service, "1.9.12", &snapshot, "off");

        snapshot.connection.voice_state = VoiceSessionState::Streaming;
        observe(&service, "1.9.12", &snapshot, "off");
        snapshot.connection.voice_state = VoiceSessionState::Draining;
        snapshot.connection.decoded_samples = 320;
        observe(&service, "1.9.12", &snapshot, "off");
        snapshot.connection.voice_state = VoiceSessionState::Idle;
        observe(&service, "1.9.12", &snapshot, "off");

        let events = service.events();
        assert!(events
            .iter()
            .any(|line| line.contains("result=accepted") && line.contains("reason=voice_start")));
        let completed = events
            .iter()
            .find(|line| line.contains("reason=voice_stopped"))
            .expect("completed voice event");
        assert!(completed.contains("samples=320"));
        assert!(completed.contains("received_samples=320"));
    }

    #[test]
    fn voice_abort_reason_is_uploaded_as_failed_terminal() {
        let _guard = OBSERVE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sayall_windows::clear_voice_terminal_reason();
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        let mut snapshot = platform();
        service.observe_runtime("1.9.12", &snapshot, "off");
        snapshot.connection.voice_state = VoiceSessionState::Streaming;
        service.observe_runtime("1.9.12", &snapshot, "off");
        sayall_windows::note_voice_terminal_failure("audio_incomplete", 320);
        snapshot.connection.voice_state = VoiceSessionState::Idle;
        snapshot.connection.decoded_samples = 320;
        service.observe_runtime("1.9.12", &snapshot, "off");

        let events = service.events();
        let failed = events
            .iter()
            .find(|line| line.contains("result=failed") && line.contains("reason=audio_incomplete"))
            .expect("failed terminal event");
        assert!(failed.contains("samples=320"));
    }

    #[test]
    fn voice_abort_reason_survives_next_streaming_observation() {
        let _guard = OBSERVE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sayall_windows::clear_voice_terminal_reason();
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        let mut snapshot = platform();
        service.observe_runtime("1.9.12", &snapshot, "off");
        snapshot.connection.voice_state = VoiceSessionState::Streaming;
        service.observe_runtime("1.9.12", &snapshot, "off");
        sayall_windows::note_voice_terminal_failure("audio_incomplete", 0);
        // 不先上报 Idle，直接再次上报 Streaming；模拟中止后立刻开始新会话。
        service.observe_runtime("1.9.12", &snapshot, "off");
        snapshot.connection.voice_state = VoiceSessionState::Idle;
        snapshot.connection.decoded_samples = 320;
        service.observe_runtime("1.9.12", &snapshot, "off");

        let voice_events: Vec<_> = service
            .events()
            .into_iter()
            .filter(|line| line.contains("component=voice"))
            .collect();
        assert_eq!(
            voice_events
                .iter()
                .filter(|line| line.contains("result=failed"))
                .count(),
            1,
            "the abort reason should be recorded once"
        );
        assert!(voice_events
            .iter()
            .any(|line| line.contains("reason=audio_incomplete")));
        assert!(!voice_events
            .iter()
            .any(|line| line.contains("reason=voice_stopped")));
    }

    #[test]
    fn multiple_voice_abort_reasons_are_all_recorded() {
        let _guard = OBSERVE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sayall_windows::clear_voice_terminal_reason();
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        let snapshot = platform();
        service.observe_runtime("1.9.12", &snapshot, "off");
        sayall_windows::note_voice_terminal_failure("audio_incomplete", 10);
        sayall_windows::note_voice_terminal_failure("voice_key_press_failed", 20);
        service.observe_runtime("1.9.12", &snapshot, "off");

        let voice_events: Vec<_> = service
            .events()
            .into_iter()
            .filter(|line| line.contains("component=voice"))
            .collect();
        assert_eq!(
            voice_events
                .iter()
                .filter(|line| line.contains("result=failed"))
                .count(),
            2
        );
        assert!(voice_events
            .iter()
            .any(|line| line.contains("reason=audio_incomplete") && line.contains("samples=10")));
        assert!(voice_events
            .iter()
            .any(|line| line.contains("reason=voice_key_press_failed")
                && line.contains("samples=20")));
    }

    #[test]
    fn early_voice_abort_without_samples_is_uploaded() {
        let _guard = OBSERVE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sayall_windows::clear_voice_terminal_reason();
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        let snapshot = platform();
        service.observe_runtime("1.9.12", &snapshot, "off");
        sayall_windows::note_voice_terminal_failure("audio_output_unavailable", 0);
        service.observe_runtime("1.9.12", &snapshot, "off");

        let events = service.events();
        let failed = events
            .iter()
            .find(|line| {
                line.contains("result=failed")
                    && line.contains("reason=audio_output_unavailable")
                    && line.contains("samples=0")
            })
            .expect("early voice failure event");
        assert!(failed.contains("component=voice"));
    }

    #[test]
    fn onboarding_terminal_reasons_are_mapped_and_acknowledged_after_upload() {
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        observe(&service, "1.9.12", &platform(), "off");
        service.record_frontend_voice_attempt(
            "onboarding",
            "voice_attempt",
            "failed",
            "voice.no_transcript",
            4200,
        );
        service.record_frontend_voice_attempt(
            "onboarding",
            "voice_attempt",
            "unknown",
            "armed",
            10,
        );
        let events = service.events();
        assert_eq!(events.len(), 2);
        let onboarding = events
            .iter()
            .find(|line| line.contains("component=onboarding"))
            .expect("onboarding event");
        assert!(onboarding.contains("result=failed"));
        assert!(onboarding.contains("reason=no_transcript"));
        assert_eq!(service.send(), Ok(2));
        assert!(service.events().is_empty());
        assert_eq!(fake.received.lock().expect("received")[0].len(), 2);
    }

    #[test]
    fn failed_upload_keeps_events_for_retry() {
        let fake = Arc::new(FakeRuntime {
            state: DiagnosticUploadConfigurationState::Configured,
            fail: true,
            ..FakeRuntime::default()
        });
        let service = configured_service(Arc::clone(&fake));
        observe(&service, "1.9.12", &platform(), "off");
        service.record_frontend_voice_attempt(
            "onboarding",
            "voice_attempt",
            "passed",
            "passed",
            1200,
        );
        assert_eq!(service.send(), Err(DiagnosticUploadError::UploadFailed));
        assert_eq!(service.events().len(), 2);
    }

    /// 公开构建的清单与锁文件不得出现私有诊断 crate 或 Sentry。私有构建由
    /// `build-injected-test.ps1` 注入 `SAYALL_SENTRY_DSN`，因此跳过本检查。
    #[test]
    fn public_manifests_do_not_declare_private_diagnostics() {
        if option_env!("SAYALL_SENTRY_DSN").is_some() {
            return;
        }
        let manifests = [
            ("Cargo.toml", include_str!("../../../Cargo.toml")),
            ("src-tauri/Cargo.toml", include_str!("../../Cargo.toml")),
            ("Cargo.lock", include_str!("../../../Cargo.lock")),
        ];
        for (name, text) in manifests {
            for forbidden in ["sayall-windows-diagnostics", "sentry"] {
                assert!(
                    !text.to_ascii_lowercase().contains(forbidden),
                    "{name} must not contain private diagnostics marker {forbidden}"
                );
            }
        }
    }
}
