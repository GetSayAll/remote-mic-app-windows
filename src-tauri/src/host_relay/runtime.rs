//! 多电脑共享运行时的类型与生命周期契约。
//!
//! 公开实现是 [`UnavailableHostRelayRuntime`]；私有实现由 `hook.rs` 注入。
//! 快照只包含展示所需的派生值，不含会话密钥、配对凭据或局域网地址。

use sayall_windows::raw_input::RemoteButton;
use serde::Serialize;

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostRelayAvailability {
    Available,
    Unavailable,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostRelayMembershipState {
    Active,
    SignInRequired,
    PlusRequired,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HostRelayConnectionState {
    Idle,
    Connecting,
    Connected,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRelayPeerSnapshot {
    pub id: String,
    pub name: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRelayDiscoveredTargetSnapshot {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub paired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRelayApprovalSnapshot {
    /// 用于拒绝迟到审批；不是会话密钥。
    pub request_id: String,
    pub source_name: String,
    pub platform: String,
    pub pairing_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostRelaySnapshot {
    pub availability: HostRelayAvailability,
    pub membership: HostRelayMembershipState,
    pub source_enabled: bool,
    pub receiving_enabled: bool,
    pub discovered_targets: Vec<HostRelayDiscoveredTargetSnapshot>,
    pub trusted_targets: Vec<HostRelayPeerSnapshot>,
    pub trusted_sources: Vec<HostRelayPeerSnapshot>,
    pub controlling_source: Option<HostRelayPeerSnapshot>,
    pub active_target_id: Option<String>,
    pub last_target_id: Option<String>,
    pub approval: Option<HostRelayApprovalSnapshot>,
    pub forwarding_voice: bool,
    pub last_error: Option<String>,
}

impl HostRelaySnapshot {
    pub fn unavailable() -> Self {
        Self {
            availability: HostRelayAvailability::Unavailable,
            membership: HostRelayMembershipState::PlusRequired,
            source_enabled: false,
            receiving_enabled: false,
            discovered_targets: Vec::new(),
            trusted_targets: Vec::new(),
            trusted_sources: Vec::new(),
            active_target_id: None,
            last_target_id: None,
            controlling_source: None,
            approval: None,
            forwarding_voice: false,
            last_error: None,
        }
    }
}

pub trait HostRelayRuntime: Send + Sync {
    fn snapshot(&self) -> HostRelaySnapshot;

    fn refresh_membership(&self) {}
    fn start_source(&self) -> Result<HostRelaySnapshot, String>;
    fn stop_source(&self) -> Result<HostRelaySnapshot, String>;
    fn set_receiving_enabled(&self, enabled: bool) -> Result<HostRelaySnapshot, String>;
    fn pair(&self, target_id: &str) -> Result<HostRelaySnapshot, String>;
    fn select_target(&self, target_id: Option<&str>) -> Result<HostRelaySnapshot, String>;
    /// 在「本机」和最近目标之间切换；无法切换时返回原因，不回退到其他目标。
    fn toggle_target(&self) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }
    fn approve(&self, request_id: &str) -> Result<HostRelaySnapshot, String>;
    fn deny(&self, request_id: &str) -> Result<HostRelaySnapshot, String>;
    fn remove_trusted_target(&self, fingerprint: &str) -> Result<HostRelaySnapshot, String>;
    fn remove_trusted_source(&self, fingerprint: &str) -> Result<HostRelaySnapshot, String>;

    /// 主控端按键转发。返回 `true` 表示当前目标为另一台电脑，本机不得执行该按键。
    fn forward_button(&self, _button: RemoteButton, _pressed: bool) -> bool {
        false
    }
    /// 主控端语音开始转发。返回 `true` 表示语音由远端目标接收。
    fn forward_voice_start(&self) -> bool {
        false
    }
    fn forward_voice_samples(&self, _samples: &[i16]) -> bool {
        false
    }
    fn forward_voice_stop(&self) {}

    /// 退出前调用；必须幂等。公开实现是 no-op。
    fn shutdown(&self) {}
}

pub struct UnavailableHostRelayRuntime;

fn unavailable_error() -> String {
    "host_relay_unavailable".to_owned()
}

impl HostRelayRuntime for UnavailableHostRelayRuntime {
    fn snapshot(&self) -> HostRelaySnapshot {
        HostRelaySnapshot::unavailable()
    }

    fn start_source(&self) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn stop_source(&self) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn set_receiving_enabled(&self, _enabled: bool) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn pair(&self, _target_id: &str) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn select_target(&self, _target_id: Option<&str>) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn approve(&self, _request_id: &str) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn deny(&self, _request_id: &str) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn remove_trusted_target(&self, _fingerprint: &str) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }

    fn remove_trusted_source(&self, _fingerprint: &str) -> Result<HostRelaySnapshot, String> {
        Err(unavailable_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_build_reports_unavailable_and_rejects_actions() {
        let runtime = UnavailableHostRelayRuntime;
        let snapshot = runtime.snapshot();
        assert_eq!(snapshot.availability, HostRelayAvailability::Unavailable);
        assert_eq!(snapshot.membership, HostRelayMembershipState::PlusRequired);
        assert!(!snapshot.source_enabled);
        assert!(!snapshot.receiving_enabled);
        assert!(snapshot.trusted_targets.is_empty());
        assert!(snapshot.trusted_sources.is_empty());
        assert!(snapshot.approval.is_none());
        assert_eq!(runtime.start_source().unwrap_err(), "host_relay_unavailable");
        assert_eq!(
            runtime.set_receiving_enabled(true).unwrap_err(),
            "host_relay_unavailable"
        );
        assert_eq!(
            runtime.pair("fingerprint").unwrap_err(),
            "host_relay_unavailable"
        );
        assert!(!runtime.forward_button(RemoteButton::Ok, true));
        assert!(!runtime.forward_voice_start());
        assert!(!runtime.forward_voice_samples(&[1, 2]));
    }

    #[test]
    fn public_snapshot_serializes_camel_case_fields() {
        let json = serde_json::to_value(HostRelaySnapshot::unavailable()).unwrap();
        assert_eq!(json["availability"], "unavailable");
        assert_eq!(json["membership"], "plus_required");
        assert!(json["lastTargetId"].is_null());
        assert_eq!(json["sourceEnabled"], false);
        assert_eq!(json["receivingEnabled"], false);
        assert!(json["trustedTargets"].as_array().unwrap().is_empty());
        assert!(json["approval"].is_null());
        assert_eq!(json["forwardingVoice"], false);
    }
}
