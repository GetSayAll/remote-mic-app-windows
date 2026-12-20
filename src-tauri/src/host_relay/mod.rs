//! 多电脑共享（Plus）的 Windows 宿主接入点。
//!
//! 公开构建只有空实现：快照返回 `unavailable`，不监听、不配对、不转发。
//! 私有构建在打包前替换 [`hook`] 的文件内容，由它返回真正的局域网共享运行时。
//! 契约见 `docs/architecture/private-component-boundary.md`。

mod hook;
mod runtime;

use std::sync::Arc;

#[allow(unused_imports)]
pub use runtime::{
    HostRelayApprovalSnapshot, HostRelayAvailability, HostRelayConnectionState,
    HostRelayDiscoveredTargetSnapshot, HostRelayMembershipState, HostRelayPeerSnapshot,
    HostRelayRuntime, HostRelaySnapshot,
};

/// 私有运行时需要的公开宿主能力。
///
/// 主控端使用按键引擎与蓝牙语音会话句柄；受控端复用同一套按键映射、语音会话、
/// 音频输出和指针注入，不复制下游实现。前端拿不到这些类型。
#[allow(dead_code)]
pub struct HostRelayAccess {
    pub membership: Arc<dyn crate::membership::MembershipRuntime>,
    /// 安装包版本（Tauri config 的 version），不是 Cargo workspace 的占位值。
    pub app_version: String,
    /// 本机在局域网里显示的电脑名称。
    pub device_name: String,
    /// 出现待确认配对请求时把主窗口带回前台。
    pub on_approval: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(windows)]
    pub button_mapping: Option<Arc<sayall_windows::button_mapping::ButtonMappingRuntime>>,
    #[cfg(windows)]
    pub voice: Option<sayall_windows::phone_voice::PhoneVoiceAccess>,
    #[cfg(windows)]
    pub audio: Option<Arc<sayall_windows::audio::AudioRuntime>>,
    #[cfg(windows)]
    pub pointer: Option<Arc<sayall_windows::phone_pointer::PhonePointerRuntime>>,
}

pub fn install(access: HostRelayAccess) -> Arc<dyn HostRelayRuntime> {
    hook::install(access).unwrap_or_else(|| Arc::new(runtime::UnavailableHostRelayRuntime))
}

/// 把遥控器 BLE 语音路径接到多电脑共享运行时。公开构建的运行时是空实现，
/// `forward_voice_start` 恒为 `false`，本机语音路径完全不变。
pub fn install_voice_forwarder(runtime: Arc<dyn HostRelayRuntime>) {
    struct RuntimeVoiceForwarder(Arc<dyn HostRelayRuntime>);

    impl sayall_windows::phone_voice::HostRelayVoiceForwarder for RuntimeVoiceForwarder {
        fn start(&self) -> bool {
            self.0.forward_voice_start()
        }

        fn samples(&self, samples: &[i16]) -> bool {
            self.0.forward_voice_samples(samples)
        }

        fn stop(&self) {
            self.0.forward_voice_stop();
        }
    }

    sayall_windows::phone_voice::set_host_relay_voice_forwarder(Some(Arc::new(
        RuntimeVoiceForwarder(runtime),
    )));
}

/// 局域网里显示的本机名称。公开构建与私有构建共用同一取值。
pub fn local_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "SayAll".to_owned())
}
