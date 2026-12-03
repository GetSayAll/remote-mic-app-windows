//! 可上传诊断事件的公开格式。
//!
//! 与 Mac `PublicDiagnosticEvent` 同一条边界：只允许**稳定 token、计数和毫秒**，
//! 不允许设备名称、路径、窗口标题、输入内容、凭据或服务端原文。事件在内存里
//! 最多保留 [`MAX_EVENTS`] 条；用户点击「发送诊断记录」时才交给私有传输层。
//!
//! 公开构建同样编译本模块（它只产生字符串），但没有任何发送实现；私有构建
//! 通过 `diagnostic_upload/hook.rs` 注入 Sentry 传输。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// 事件 schema 版本（与 Mac `PublicDiagnosticEvent.schemaVersion` 同语义）。
pub const SCHEMA_VERSION: u32 = 1;

/// 进程内最多保留的事件条数（与 Mac `AppLogger.maximumPublicEvents` 一致）。
pub const MAX_EVENTS: usize = 256;

const MAX_LINE_BYTES: usize = 4_096;
const MAX_VALUE_BYTES: usize = 128;
const MAX_TOKEN_BYTES: usize = 64;

/// 仅这些键可以进入最终上传行。新增键必须同时更新私有传输层的最终过滤器，
/// 否则会被 Sentry 适配器丢弃。
const ALLOWED_KEYS: &[&str] = &[
    "schema_version",
    "operation_id",
    "component",
    "action",
    "phase",
    "result",
    "reason",
    "error_domain",
    "error_code",
    "retryable",
    "elapsed_ms",
    "count",
    "bytes",
    "samples",
    "received_samples",
    "scheduled_samples",
    "played_samples",
    "interrupted_samples",
    "pending_samples",
    "failure_count",
    "source",
    "remote_model_family",
    "audio_device_kind",
    "voice_tool",
    "build_channel",
    "capability_signature",
    "app_version",
    "app_build",
    "os_major",
    "cpu_architecture",
    "app_language",
];

/// Mac `PublicDiagnosticEvent.canonicalLine` 的附加字段顺序。
///
/// Mac 的 `parse` 会要求 `canonicalLine == line`，所以这里不能按字母排序；
/// 顺序必须与 Swift 端保持一致，否则同一行只能被 Windows 自己的过滤器接受。
const EXTRA_FIELD_ORDER: &[&str] = &[
    "error_domain",
    "error_code",
    "retryable",
    "elapsed_ms",
    "count",
    "bytes",
    "samples",
    "received_samples",
    "scheduled_samples",
    "played_samples",
    "interrupted_samples",
    "pending_samples",
    "failure_count",
    "source",
    "remote_model_family",
    "audio_device_kind",
    "voice_tool",
    "build_channel",
    "capability_signature",
    "app_version",
    "app_build",
    "os_major",
    "cpu_architecture",
    "app_language",
];

/// 这些键即使出现在允许列表附近也必须拒绝（最终过滤器的第二道保险）。
const FORBIDDEN_KEYS: &[&str] = &[
    "email",
    "token",
    "cookie",
    "password",
    "secret",
    "url",
    "path",
    "bundle_id",
    "package",
    "hostname",
    "ip",
    "device_name",
    "user_id",
    "account_id",
    "order_id",
    "product_id",
    "provider_id",
    "price",
    "currency",
    "expires_at",
    "message",
    "error",
    "checkout_url",
    "payment_id",
    "membership_tier",
];

/// 构造一条规范化的 `PUBLIC_EVENT` 行。
///
/// 任一字段不满足稳定 token 约束时返回 `None`（fail closed）——宁可少发一条，
/// 也不把无法确认安全的值送进网络层。附加字段按 key 排序，保证同一事件稳定。
pub fn canonical_event(
    component: &str,
    action: &str,
    phase: &str,
    result: &str,
    reason: &str,
    fields: &[(&str, String)],
) -> Option<String> {
    canonical_event_with_operation_id(
        &new_operation_id(),
        component,
        action,
        phase,
        result,
        reason,
        fields,
    )
}

fn canonical_event_with_operation_id(
    operation_id: &str,
    component: &str,
    action: &str,
    phase: &str,
    result: &str,
    reason: &str,
    fields: &[(&str, String)],
) -> Option<String> {
    if !is_operation_id(operation_id)
        || !is_token(component)
        || !is_token(action)
        || !is_token(phase)
        || !is_token(result)
        || !is_token(reason)
    {
        return None;
    }

    let mut extras: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for (key, value) in fields {
        // 键名与固定字段不得冲突；重复键直接拒绝。
        if matches!(
            *key,
            "schema_version"
                | "operation_id"
                | "component"
                | "action"
                | "phase"
                | "result"
                | "reason"
        ) || !is_allowed_key(key)
            || !is_value(value)
            || !is_value_for_key(key, value)
            || extras.insert(key, value.as_str()).is_some()
        {
            return None;
        }
    }

    let mut parts = vec![
        "PUBLIC_EVENT".to_owned(),
        format!("schema_version={SCHEMA_VERSION}"),
        format!("operation_id={operation_id}"),
        format!("component={component}"),
        format!("action={action}"),
        format!("phase={phase}"),
        format!("result={result}"),
        format!("reason={reason}"),
    ];
    for key in EXTRA_FIELD_ORDER {
        let Some(value) = extras.remove(key) else {
            continue;
        };
        parts.push(format!("{key}={value}"));
    }
    if !extras.is_empty() {
        return None;
    }
    let line = parts.join(" ");
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

/// 语义过滤：在字段白名单之上再按 Mac `PublicDiagnosticEvent.isApprovedForUpload`
/// 的组合规则检查。Windows 独有的 `permission/key_capture`、
/// `remote/system_suspended`、`audio/unavailable` 和 Windows token 在此显式列出；
/// 其余组合一律拒绝。
pub fn approved_event_line(line: &str) -> Option<&str> {
    let values = parse_approved_line(line)?;
    if approved_semantics(&values) {
        Some(line)
    } else {
        None
    }
}

fn parse_approved_line(line: &str) -> Option<std::collections::BTreeMap<&str, &str>> {
    if line.is_empty()
        || line.len() > MAX_LINE_BYTES
        || line.contains('\n')
        || line.contains('\r')
        || line.contains('\t')
    {
        return None;
    }
    let mut segments = line.split(' ');
    if segments.next() != Some("PUBLIC_EVENT") {
        return None;
    }

    let mut values = std::collections::BTreeMap::new();
    for segment in segments {
        let (key, value) = segment.split_once('=')?;
        if !is_allowed_key(key)
            || !is_value(value)
            || !is_value_for_key(key, value)
            || values.insert(key, value).is_some()
        {
            return None;
        }
    }

    for required in [
        "schema_version",
        "operation_id",
        "component",
        "action",
        "phase",
        "result",
        "reason",
    ] {
        values.get(required)?;
    }
    if values.get("schema_version")?.parse::<u32>().ok() != Some(SCHEMA_VERSION) {
        return None;
    }
    if !is_operation_id(values.get("operation_id")?) {
        return None;
    }
    Some(values)
}

/// 进程内事件仓库（最多 [`MAX_EVENTS`] 条，超出丢最旧的）。
#[derive(Debug, Default)]
pub struct DiagnosticEventStore {
    lines: Mutex<VecDeque<String>>,
}

impl DiagnosticEventStore {
    pub fn record(&self, line: String) {
        if approved_event_line(&line).is_none() {
            return;
        }
        let _ = sayall_windows::record_public_diagnostic_line(&line);
        let mut lines = self
            .lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if lines.len() >= MAX_EVENTS {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    pub fn snapshot(&self) -> Vec<String> {
        self.lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    /// 上传成功后只移除**已确认发送**的行；失败时保持原样，用户可再次发送。
    pub fn acknowledge(&self, uploaded: &[String]) {
        let uploaded: std::collections::HashSet<&str> =
            uploaded.iter().map(String::as_str).collect();
        let mut lines = self
            .lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        lines.retain(|line| !uploaded.contains(line.as_str()));
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

fn approved_semantics(values: &std::collections::BTreeMap<&str, &str>) -> bool {
    let component = values.get("component").copied().unwrap_or_default();
    let action = values.get("action").copied().unwrap_or_default();
    let transition = (
        values.get("phase").copied().unwrap_or_default(),
        values.get("result").copied().unwrap_or_default(),
        values.get("reason").copied().unwrap_or_default(),
    );
    let source = values.get("source").copied();
    let remote = values.get("remote_model_family").copied();
    let audio = values.get("audio_device_kind").copied();
    let voice = values.get("voice_tool").copied();
    let has_env = has_environment_fields(values);
    let has_metrics = has_operational_metrics(values);

    if values.contains_key("error_domain") || values.contains_key("error_code") {
        return false;
    }

    match (component, action) {
        ("environment", "snapshot") => {
            transition == ("completed", "observed", "app_launch")
                && source.is_none()
                && remote.is_none()
                && audio.is_some_and(is_approved_audio_kind)
                && voice.is_some_and(is_approved_voice_tool)
                && values.contains_key("build_channel")
                && values
                    .get("capability_signature")
                    .is_some_and(|value| is_capability_signature(value))
                && values.contains_key("app_version")
                && values.contains_key("app_build")
                && values.contains_key("os_major")
                && values.contains_key("cpu_architecture")
                && values.contains_key("app_language")
                && !has_metrics
        }
        ("permission", "key_capture") => {
            matches!(
                transition,
                ("observed", "granted", "status_changed")
                    | ("observed", "denied", "status_changed")
            ) && source == Some("app")
                && remote.is_none()
                && audio.is_none()
                && voice.is_none()
                && !has_env
                && !has_metrics
        }
        ("remote", "connection") => {
            is_approved_remote_transition(transition)
                && source == Some("bluetooth")
                && remote == Some("xiaomi")
                && audio.is_none()
                && voice.is_none()
                && !has_env
                && !has_metrics
        }
        ("audio", "configure") => {
            is_approved_audio_transition(transition)
                && source == Some("app")
                && audio.is_some_and(is_approved_audio_kind)
                && voice.is_none()
                && !has_env
                && !has_metrics
        }
        ("voice", "session") => {
            is_approved_voice_transition(transition)
                && source == Some("bluetooth")
                && remote == Some("xiaomi")
                && audio.is_some_and(is_approved_audio_kind)
                && voice.is_some_and(is_approved_voice_tool)
                && !has_env
        }
        ("onboarding", "voice_test") => {
            is_approved_onboarding_transition(transition)
                && source == Some("onboarding")
                && remote.is_none()
                && audio.is_some_and(is_approved_audio_kind)
                && voice.is_some_and(is_approved_voice_tool)
                && !has_env
        }
        _ => false,
    }
}

fn has_environment_fields(values: &std::collections::BTreeMap<&str, &str>) -> bool {
    [
        "build_channel",
        "capability_signature",
        "app_version",
        "app_build",
        "os_major",
        "cpu_architecture",
        "app_language",
    ]
    .iter()
    .any(|key| values.contains_key(key))
}

fn has_operational_metrics(values: &std::collections::BTreeMap<&str, &str>) -> bool {
    [
        "retryable",
        "elapsed_ms",
        "count",
        "bytes",
        "samples",
        "received_samples",
        "scheduled_samples",
        "played_samples",
        "interrupted_samples",
        "pending_samples",
        "failure_count",
    ]
    .iter()
    .any(|key| values.contains_key(key))
}

fn is_approved_audio_kind(value: &str) -> bool {
    matches!(
        value,
        "vb_cable" | "other" | "not_configured" | "unavailable"
    )
}

fn is_approved_voice_tool(value: &str) -> bool {
    matches!(
        value,
        "unselected" | "doubao" | "weixin" | "vokie" | "typeless" | "other"
    )
}

fn is_approved_remote_transition(transition: (&str, &str, &str)) -> bool {
    matches!(
        transition,
        ("stopped", "stopped", "bridge_stopped")
            | ("failed", "unavailable", "bluetooth_unavailable")
            | ("failed", "unavailable", "system_suspended")
            | ("started", "pending", "scanning")
            | ("started", "pending", "connecting")
            | ("started", "pending", "discovering")
            | ("completed", "connected", "ready")
            | ("started", "pending", "reconnecting")
            | ("failed", "failed", "bridge_failed")
    )
}

fn is_approved_audio_transition(transition: (&str, &str, &str)) -> bool {
    matches!(
        transition,
        ("completed", "ready", "voice_start")
            | ("completed", "failed", "voice_start")
            | ("completed", "ready", "test_tone")
            | ("completed", "failed", "test_tone")
            | ("completed", "ready", "startup")
            | ("completed", "failed", "startup")
            | ("completed", "ready", "recovery")
            | ("completed", "failed", "recovery")
            | ("completed", "failed", "unavailable")
    )
}

fn is_approved_voice_transition(transition: (&str, &str, &str)) -> bool {
    matches!(
        transition,
        ("started", "accepted", "voice_start")
            | ("started", "accepted", "voice_start_retry")
            | ("started", "accepted", "trigger_observed")
            | ("started", "resumed", "rapid_repress")
            | ("rejected", "duplicate", "duplicate_start")
            | ("rejected", "busy", "another_session_active")
            | ("rejected", "busy", "busy")
            | ("rejected", "inactive", "stop_without_active_session")
            | ("rejected", "failed", "voice_key_not_neutralized")
            | ("rejected", "failed", "audio_output_unavailable")
            | ("rejected", "failed", "voice_key_press_failed")
            | ("failed", "failed", "audio_output_unavailable")
            | ("failed", "failed", "voice_key_press_failed")
            | ("failed", "failed", "audio_capture_retry_exhausted")
            | ("failed", "failed", "no_samples")
            | ("failed", "failed", "audio_enqueue_failed")
            | ("failed", "failed", "playback_interrupted")
            | ("failed", "failed", "audio_incomplete")
            | ("completed", "passed", "released")
            | ("completed", "passed", "voice_stop")
            | ("completed", "passed", "voice_stopped")
            | ("completed", "passed", "hold_release")
            | ("completed", "passed", "toggle_second_tap")
            | ("completed", "passed", "host_stop")
            | ("completed", "passed", "cancelled.link_unavailable")
            | ("completed", "passed", "app_stop")
            | ("completed", "passed", "device_disconnected")
            | ("completed", "passed", "session_stopped")
    )
}

fn is_approved_onboarding_transition(transition: (&str, &str, &str)) -> bool {
    matches!(
        transition,
        ("completed", "passed", "passed")
            | ("completed", "failed", "input_target_not_ready")
            | ("completed", "failed", "input_target_focus_lost")
            | ("completed", "failed", "audio_delivery_failed")
            | ("completed", "failed", "no_samples")
            | ("completed", "failed", "manual_input")
            | ("completed", "failed", "external_tool_no_commit")
            // Windows 特有的引导终态；Mac 侧没有完全对应值。
            | ("completed", "failed", "no_transcript")
            | ("completed", "failed", "session_stopped")
    )
}

fn is_allowed_key(key: &str) -> bool {
    ALLOWED_KEYS.contains(&key) && !FORBIDDEN_KEYS.contains(&key)
}

fn is_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_VALUE_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn is_value_for_key(key: &str, value: &str) -> bool {
    match key {
        "retryable" => matches!(value, "true" | "false"),
        "error_code"
        | "elapsed_ms"
        | "count"
        | "bytes"
        | "samples"
        | "received_samples"
        | "scheduled_samples"
        | "played_samples"
        | "interrupted_samples"
        | "pending_samples"
        | "failure_count" => value
            .parse::<u64>()
            .is_ok_and(|number| number <= 10_000_000_000),
        "capability_signature" => is_capability_signature(value),
        _ => true,
    }
}

fn is_capability_signature(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_token(value: &str) -> bool {
    if value.is_empty() || value.len() > MAX_TOKEN_BYTES || !is_value(value) {
        return false;
    }
    let lowered = value.to_ascii_lowercase();
    const FORBIDDEN_MARKERS: &[&str] = &[
        "email",
        "token",
        "secret",
        "password",
        "cookie",
        "order",
        "payment",
        "checkout",
        "bundle",
        "package",
        "path",
        "uuid",
        "serial",
        "hostname",
        "localizeddescription",
    ];
    !FORBIDDEN_MARKERS
        .iter()
        .any(|marker| lowered.contains(marker))
}

fn is_operation_id(value: &str) -> bool {
    // Mac 生成 12 位十六进制；兼容旧 Windows 事件里的 `op_` 前缀，但新事件
    // 不再带前缀，避免同一字段出现两套格式。
    let candidate = value.strip_prefix("op_").unwrap_or(value);
    (12..=64).contains(&candidate.len()) && candidate.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn new_operation_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let mixed = now ^ (pid << 32) ^ count.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    format!("{:012x}", mixed & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_event() -> String {
        canonical_event(
            "voice",
            "session",
            "completed",
            "passed",
            "voice_stopped",
            &[
                ("source", "bluetooth".to_owned()),
                ("remote_model_family", "xiaomi".to_owned()),
                ("audio_device_kind", "vb_cable".to_owned()),
                ("voice_tool", "doubao".to_owned()),
                ("samples", "320".to_owned()),
            ],
        )
        .expect("valid event")
    }

    #[test]
    fn canonical_event_uses_mac_field_order_and_passes_final_filter() {
        let line = valid_event();
        assert!(line.starts_with("PUBLIC_EVENT schema_version=1 operation_id="));
        let operation_id = line
            .split_once("operation_id=")
            .and_then(|(_, rest)| rest.split(' ').next())
            .expect("operation id");
        assert_eq!(operation_id.len(), 12);
        assert!(operation_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(!operation_id.starts_with("op_"));
        assert!(line.contains(" samples=320 source=bluetooth"));
        assert!(line.contains(
            "samples=320 source=bluetooth remote_model_family=xiaomi audio_device_kind=vb_cable voice_tool=doubao"
        ));
        assert!(parse_approved_line(&line).is_some());
    }

    #[test]
    fn canonical_event_rejects_unknown_and_sensitive_fields() {
        assert_eq!(
            canonical_event(
                "voice",
                "session",
                "completed",
                "passed",
                "voice_stopped",
                &[("email", "user@example.com".to_owned())],
            ),
            None
        );
        assert_eq!(
            canonical_event(
                "voice",
                "session",
                "completed",
                "passed",
                "voice_stopped",
                &[("reason", "override".to_owned())],
            ),
            None
        );
        assert_eq!(
            canonical_event(
                "voice",
                "session",
                "completed",
                "passed",
                "voice_stopped",
                &[("samples", "32 0".to_owned())],
            ),
            None
        );
        assert_eq!(
            canonical_event(
                "voice",
                "session",
                "completed",
                "passed",
                "voice_stopped",
                &[("samples", "-1".to_owned())],
            ),
            None
        );
        assert_eq!(
            canonical_event(
                "voice",
                "session",
                "completed",
                "passed",
                "voice_stopped",
                &[("capability_signature", "zz".to_owned())],
            ),
            None
        );
    }

    #[test]
    fn final_filter_rejects_unknown_duplicate_and_noncanonical_lines() {
        let line = valid_event();
        assert_eq!(parse_approved_line(&format!("{line} email=none")), None);
        assert_eq!(parse_approved_line(&format!("{line} samples=1")), None);
        assert_eq!(
            parse_approved_line(&line.replace("PUBLIC_EVENT", "PRIVATE_EVENT")),
            None
        );
        assert_eq!(
            parse_approved_line(&line.replace("schema_version=1", "schema_version=2")),
            None
        );
        assert_eq!(parse_approved_line(&format!("{line}\nsecond")), None);
        assert_eq!(parse_approved_line("PUBLIC_EVENT schema_version=1"), None);
    }

    #[test]
    fn semantic_filter_rejects_unapproved_combinations() {
        let wrong_source = canonical_event(
            "voice",
            "session",
            "completed",
            "passed",
            "voice_stopped",
            &[
                ("source", "iphone".to_owned()),
                ("remote_model_family", "xiaomi".to_owned()),
                ("audio_device_kind", "vb_cable".to_owned()),
                ("voice_tool", "doubao".to_owned()),
                ("samples", "320".to_owned()),
            ],
        )
        .expect("canonical line");
        assert!(parse_approved_line(&wrong_source).is_some());
        assert!(approved_event_line(&wrong_source).is_none());

        let wrong_metrics = canonical_event(
            "environment",
            "snapshot",
            "completed",
            "observed",
            "app_launch",
            &[
                ("audio_device_kind", "vb_cable".to_owned()),
                ("voice_tool", "doubao".to_owned()),
                ("build_channel", "preview".to_owned()),
                ("capability_signature", "0".repeat(64)),
                ("app_version", "1.9.13".to_owned()),
                ("app_build", "build".to_owned()),
                ("os_major", "10".to_owned()),
                ("cpu_architecture", "x86_64".to_owned()),
                ("app_language", "zh_hans".to_owned()),
                ("elapsed_ms", "10".to_owned()),
            ],
        )
        .expect("canonical line");
        assert!(approved_event_line(&wrong_metrics).is_none());
    }

    #[test]
    fn store_is_bounded_and_acknowledges_only_uploaded_lines() {
        let store = DiagnosticEventStore::default();
        store.record(valid_event());
        store.record("not an event".to_owned());
        assert_eq!(store.len(), 1);
        let uploaded = store.snapshot();
        store.record(valid_event());
        store.acknowledge(&uploaded);
        assert_eq!(store.len(), 1);
    }
}
