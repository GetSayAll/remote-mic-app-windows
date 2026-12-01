//! 诊断上传的私有注入点（公开桩）。
//!
//! 公开构建不包含 Sentry、DSN 或任何上传实现，本函数返回 `None`；界面因此
//! 不显示「发送诊断记录」。私有构建在打包前用同名文件替换本文件内容，返回
//! 私有 `sayall-windows-diagnostics` 传输层。
//!
//! 契约见 `docs/architecture/private-component-boundary.md`。

use std::sync::Arc;

use super::runtime::DiagnosticUploadRuntime;

pub(super) fn install() -> Option<Arc<dyn DiagnosticUploadRuntime>> {
    None
}
