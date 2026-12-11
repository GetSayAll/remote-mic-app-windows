//! 诊断上传的公开合同。
//!
//! 公开宿主只依赖本文件；Sentry SDK、DSN 和网络传输全部在私有构建注入的
//! `hook.rs` 里。公开构建的 `hook.rs` 返回 `None`，界面不出现发送入口。

use serde::Serialize;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)] // Configured/Invalid are constructed by the private hook only.
pub enum DiagnosticUploadConfigurationState {
    /// 没有私有传输层；公开构建恒为此值。
    Unavailable,
    /// 传输层可用且 DSN 有效。
    Configured,
    /// 传输层存在但 DSN 格式无效。
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticUploadError {
    ServiceNotConfigured,
    InvalidServiceConfiguration,
    NoLogs,
    UploadFailed,
}

impl DiagnosticUploadError {
    /// 交给前端的稳定错误码；界面据此选文案，不显示内部错误原文。
    pub const fn code(self) -> &'static str {
        match self {
            Self::ServiceNotConfigured => "service_not_configured",
            Self::InvalidServiceConfiguration => "invalid_service_configuration",
            Self::NoLogs => "no_logs",
            Self::UploadFailed => "upload_failed",
        }
    }
}

/// 私有传输层。实现位于私有构建注入的 `hook.rs`。
pub trait DiagnosticUploadRuntime: Send + Sync {
    fn configuration_state(&self) -> DiagnosticUploadConfigurationState;

    /// 发送已经由公开宿主规范化并过滤的事件行。返回实际提交的行数。
    fn upload(&self, canonical_lines: Vec<String>) -> Result<usize, DiagnosticUploadError>;
}

/// 界面读取的可用性快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticUploadState {
    /// 私有传输层是否注入。公开构建为 `false`，界面不渲染发送入口。
    pub available: bool,
    pub configuration: DiagnosticUploadConfigurationState,
}

impl DiagnosticUploadState {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            configuration: DiagnosticUploadConfigurationState::Unavailable,
        }
    }

    pub fn from_runtime(runtime: Option<&Arc<dyn DiagnosticUploadRuntime>>) -> Self {
        match runtime {
            Some(runtime) => Self {
                available: true,
                configuration: runtime.configuration_state(),
            },
            None => Self::unavailable(),
        }
    }
}
