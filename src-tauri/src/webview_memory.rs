//! 隐藏 WebView2 的内存回收：隐藏后挂起，显示前恢复。
//!
//! 背景（2026-12-08 现场）：托盘驻留时主窗口、推荐页和常用语面板仍各保留一个
//! WebView2 渲染器，任务管理器合计约 500 MB（其中 GPU 进程稳定约 280 MB）。
//! WebView2 的窗口隐藏不会自动释放这些资源，但提供了「睡眠标签页」语义的
//! [`ICoreWebView2_3::TrySuspend`]：隐藏时挂起、可见时自动恢复。这里在窗口
//! 隐藏/最小化后调用挂起，恢复前调用 `Resume`，并把内存目标级别设为 LOW。
//!
//! 约束：
//! - `TrySuspend` 要求 controller 不可见；调用方保证只在隐藏/最小化路径使用。
//! - 旧运行时没有 `ICoreWebView2_3` / `ICoreWebView2_19` 时静默降级。
//! - 挂起是 best-effort：页面有长任务/下载/媒体播放时可能失败，不影响功能。

use std::sync::atomic::{AtomicBool, Ordering};

/// 主窗口最小化状态迁移：`WM_SIZE` 在每次尺寸变化都会触发，只有「进入/离开
/// 最小化」两种边沿需要挂起/恢复，避免重复调用。
#[derive(Default)]
pub struct MinimizeTransition(AtomicBool);

impl MinimizeTransition {
    pub const fn new() -> Self {
        Self(AtomicBool::new(false))
    }

    /// `Some(true)` = 需要挂起，`Some(false)` = 需要恢复，`None` = 状态未变。
    pub fn transition(&self, minimized: bool) -> Option<bool> {
        if minimized {
            if self.0.swap(true, Ordering::AcqRel) {
                None
            } else {
                Some(true)
            }
        } else if self.0.swap(false, Ordering::AcqRel) {
            Some(false)
        } else {
            None
        }
    }

    pub fn clear(&self) {
        self.0.store(false, Ordering::Release);
    }
}

/// 挂起一个已隐藏的 WebView。`hide_controller` 用于真正隐藏 WebView2 控制器
/// （主窗口/面板的窗口隐藏不会自动改 controller 可见性）。
#[cfg(windows)]
pub fn suspend(
    webview: &tauri::Webview,
    role: &'static str,
    reason: &'static str,
    hide_controller: bool,
) {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::{
            ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        },
        TrySuspendCompletedHandler,
    };
    use windows_core::{Interface as _, BOOL};

    let dispatched = webview.with_webview(move |platform| unsafe {
        let controller = platform.controller();
        if hide_controller {
            let _ = controller.SetIsVisible(false);
        }
        let core = match controller.CoreWebView2() {
            Ok(core) => core,
            Err(_) => {
                sayall_windows::gatt_note(format!(
                    "webview feature=memory action=suspend role={role} reason={reason} phase=completed terminal_result=failed reason_detail=controller"
                ));
                return;
            }
        };
        let wv3 = match core.cast::<ICoreWebView2_3>() {
            Ok(wv3) => wv3,
            Err(_) => {
                sayall_windows::gatt_note(format!(
                    "webview feature=memory action=suspend role={role} reason={reason} phase=completed terminal_result=skipped reason_detail=interface_missing"
                ));
                return;
            }
        };

        let mut suspended = BOOL(0);
        let already_suspended = wv3.IsSuspended(&mut suspended).is_ok() && suspended.as_bool();
        if already_suspended {
            sayall_windows::gatt_note(format!(
                "webview feature=memory action=suspend role={role} reason={reason} phase=completed terminal_result=skipped reason_detail=already_suspended"
            ));
        } else {
            let handler =
                TrySuspendCompletedHandler::create(Box::new(move |error_code, is_successful| {
                    let passed = error_code.is_ok() && is_successful;
                    let code = error_code
                        .as_ref()
                        .err()
                        .map(|error| error.code().0)
                        .unwrap_or(0);
                    sayall_windows::gatt_note(format!(
                        "webview feature=memory action=suspend role={role} reason={reason} phase=completed terminal_result={} code={code} is_successful={is_successful}",
                        if passed { "passed" } else { "failed" }
                    ));
                    Ok(())
                }));
            match wv3.TrySuspend(&handler) {
                Ok(()) => sayall_windows::gatt_note(format!(
                    "webview feature=memory action=suspend role={role} reason={reason} phase=submitted terminal_result=accepted"
                )),
                Err(error) => sayall_windows::gatt_note(format!(
                    "webview feature=memory action=suspend role={role} reason={reason} phase=completed terminal_result=failed code={}",
                    error.code().0
                )),
            }
        }

        if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
            let _ = wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
        }
    });
    if dispatched.is_err() {
        sayall_windows::gatt_note(format!(
            "webview feature=memory action=suspend role={role} reason={reason} phase=completed terminal_result=failed reason_detail=with_webview_failed"
        ));
    }
}

/// 恢复一个 WebView。`show_controller` 对应 [`suspend`] 的 `hide_controller`。
#[cfg(windows)]
pub fn resume(
    webview: &tauri::Webview,
    role: &'static str,
    reason: &'static str,
    show_controller: bool,
) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::{Interface as _, BOOL};

    let dispatched = webview.with_webview(move |platform| unsafe {
        let controller = platform.controller();
        let core = match controller.CoreWebView2() {
            Ok(core) => core,
            Err(_) => {
                sayall_windows::gatt_note(format!(
                    "webview feature=memory action=resume role={role} reason={reason} phase=completed terminal_result=failed reason_detail=controller"
                ));
                return;
            }
        };
        // 先恢复 controller 可见性：即使运行时缺少 ICoreWebView2_3/19，
        // 窗口重新显示时也不能留下一个不可见的 WebView。若与迟到的
        // TrySuspend 完成交错，controller 可见会让 WebView2 自动恢复
        // （TrySuspend 文档语义），这里再显式 Resume 一次双保险。
        if show_controller {
            let _ = controller.SetIsVisible(true);
        }
        let wv3 = match core.cast::<ICoreWebView2_3>() {
            Ok(wv3) => wv3,
            Err(_) => {
                sayall_windows::gatt_note(format!(
                    "webview feature=memory action=resume role={role} reason={reason} phase=completed terminal_result=skipped reason_detail=interface_missing"
                ));
                return;
            }
        };
        let mut suspended = BOOL(0);
        let was_suspended = wv3.IsSuspended(&mut suspended).is_ok() && suspended.as_bool();
        let result = wv3.Resume();
        if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
            let _ = wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
        }
        sayall_windows::gatt_note(format!(
            "webview feature=memory action=resume role={role} reason={reason} was_suspended={was_suspended} phase=completed terminal_result={}",
            if result.is_ok() { "passed" } else { "failed" }
        ));
    });
    if dispatched.is_err() {
        sayall_windows::gatt_note(format!(
            "webview feature=memory action=resume role={role} reason={reason} phase=completed terminal_result=failed reason_detail=with_webview_failed"
        ));
    }
}

/// 仅调整 WebView 的内存目标级别（不挂起）。用于窗口仍可见、但用户已切到
/// 其它应用时，让 WebView2 回收缓存；重新获得焦点时恢复 NORMAL。
#[cfg(windows)]
pub fn set_memory_level(
    webview: &tauri::Webview,
    role: &'static str,
    reason: &'static str,
    low: bool,
) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface as _;

    let dispatched = webview.with_webview(move |platform| unsafe {
        let Ok(core) = platform.controller().CoreWebView2() else {
            sayall_windows::gatt_note(format!(
                "webview feature=memory action=target_level role={role} reason={reason} low={low} phase=completed terminal_result=failed reason_detail=controller"
            ));
            return;
        };
        let Ok(wv19) = core.cast::<ICoreWebView2_19>() else {
            sayall_windows::gatt_note(format!(
                "webview feature=memory action=target_level role={role} reason={reason} low={low} phase=completed terminal_result=skipped reason_detail=interface_missing"
            ));
            return;
        };
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        let result = wv19.SetMemoryUsageTargetLevel(level);
        sayall_windows::gatt_note(format!(
            "webview feature=memory action=target_level role={role} reason={reason} low={low} phase=completed terminal_result={}",
            if result.is_ok() { "passed" } else { "failed" }
        ));
    });
    if dispatched.is_err() {
        sayall_windows::gatt_note(format!(
            "webview feature=memory action=target_level role={role} reason={reason} low={low} phase=completed terminal_result=failed reason_detail=with_webview_failed"
        ));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::MinimizeTransition;

    #[test]
    fn minimize_transition_fires_only_on_edges() {
        let state = MinimizeTransition::new();
        assert_eq!(state.transition(true), Some(true));
        assert_eq!(state.transition(true), None);
        assert_eq!(state.transition(false), Some(false));
        assert_eq!(state.transition(false), None);
        assert_eq!(state.transition(true), Some(true));
        state.clear();
        assert_eq!(state.transition(true), Some(true));
    }
}
