//! 语音输入后的剪贴板兜底（仅确认目标输入框没有文字时补一次粘贴）。
//!
//! 输入法（如「其他」+ 单键按住说话）在说完后立刻松手时，有时会先把预览文字
//! 写进输入框，约 130ms 后再撤回并把结果放进剪贴板（「已复制」）。2026-12-31
//! 曾因「直接上屏 + 更新剪贴板」的输入法被无条件补发 Ctrl+V 导致双份上屏，
//! 因此现在由 `TranscriptCaptureRuntime` 的插入状态探针判定：
//! - `Absent`：基线已建立但输入框没有保留文字（含预览后撤回 / 从未插入）→ 补一次粘贴；
//! - `Present`：文字已经直接留在输入框 → 跳过，避免重复；
//! - `Unobserved`：未启用回眸捕获 / 前台不在允许列表 → 保守跳过。
//! 无线麦自身测试框仍停用自动粘贴，只保留诊断行。

use crate::transcript_capture::FieldInsertionProbe;

#[cfg(windows)]
mod windows_impl {
    use crate::send_input::{KeyChord, KeyCode};
    use crate::transcript_capture::{FieldInsertionProbe, FieldInsertionState};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::DataExchange::{
        GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    };
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO,
    };

    const RELEASE_SETTLE: Duration = Duration::from_millis(450);
    /// 剪贴板被改写后再等一小段，让输入法的预览撤回 / 最终提交和回眸读取落定。
    const INSERTION_SETTLE: Duration = Duration::from_millis(350);
    const WATCH_TIMEOUT: Duration = Duration::from_secs(10);
    const POLL_INTERVAL: Duration = Duration::from_millis(100);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum ClipboardFallbackAction {
        PasteExternal,
        SkipTestBox,
        SkipAlreadyInserted,
        SkipUnobserved,
    }

    impl ClipboardFallbackAction {
        fn skip_reason(self) -> &'static str {
            match self {
                Self::PasteExternal => "pasted",
                Self::SkipTestBox => "auto_paste_disabled",
                Self::SkipAlreadyInserted => "already_inserted",
                Self::SkipUnobserved => "insertion_unobserved",
            }
        }
    }

    pub(super) fn clipboard_fallback_action(
        self_target: bool,
        insertion: FieldInsertionState,
    ) -> ClipboardFallbackAction {
        if self_target {
            return ClipboardFallbackAction::SkipTestBox;
        }
        match insertion {
            FieldInsertionState::Absent => ClipboardFallbackAction::PasteExternal,
            FieldInsertionState::Present => ClipboardFallbackAction::SkipAlreadyInserted,
            FieldInsertionState::Unobserved => ClipboardFallbackAction::SkipUnobserved,
        }
    }

    #[derive(Debug, Clone)]
    struct WatchState {
        generation: u64,
        baseline_sequence: u32,
        foreground: isize,
        focus: isize,
        /// 语音会话开始时前台窗口属于本进程（无线麦测试框）。
        self_target: bool,
        insertion: FieldInsertionProbe,
    }

    fn foreground_belongs_to_us(foreground: HWND) -> bool {
        let mut process_id = 0u32;
        unsafe { GetWindowThreadProcessId(foreground, Some(&mut process_id)) };
        crate::foreground::foreground_pid_is_ours(process_id, std::process::id())
    }

    static GENERATION: AtomicU64 = AtomicU64::new(0);
    static STATE: OnceLock<Mutex<Option<WatchState>>> = OnceLock::new();

    fn state_slot() -> &'static Mutex<Option<WatchState>> {
        STATE.get_or_init(|| Mutex::new(None))
    }

    fn lock_state() -> std::sync::MutexGuard<'static, Option<WatchState>> {
        state_slot()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn focused_window(foreground: HWND) -> Option<HWND> {
        unsafe {
            let mut process_id = 0u32;
            let thread_id = GetWindowThreadProcessId(foreground, Some(&mut process_id));
            if thread_id == 0 {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(thread_id, &mut info).is_ok() && !info.hwndFocus.0.is_null() {
                Some(info.hwndFocus)
            } else {
                Some(foreground)
            }
        }
    }

    fn clipboard_has_unicode_text() -> bool {
        unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)).is_ok() }
    }

    fn same_foreground(state: &WatchState) -> bool {
        let foreground = unsafe { GetForegroundWindow() };
        let focus = focused_window(foreground);
        foreground.0 as isize == state.foreground
            && focus.is_some_and(|focus| focus.0 as isize == state.focus)
    }

    pub(super) fn begin(enabled: bool, insertion: FieldInsertionProbe) {
        let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        let mut slot = lock_state();
        *slot = None;
        if !enabled {
            return;
        }
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.0.is_null() {
            return;
        }
        let Some(focus) = focused_window(foreground) else {
            return;
        };
        *slot = Some(WatchState {
            generation,
            baseline_sequence: unsafe { GetClipboardSequenceNumber() },
            foreground: foreground.0 as isize,
            focus: focus.0 as isize,
            self_target: foreground_belongs_to_us(foreground),
            insertion,
        });
    }

    pub(super) fn finish() {
        let Some(state) = lock_state().take() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("voice-clipboard-paste".into())
            .spawn(move || watch(state));
    }

    pub(super) fn cancel() {
        GENERATION.fetch_add(1, Ordering::SeqCst);
        *lock_state() = None;
    }

    fn watch(state: WatchState) {
        std::thread::sleep(RELEASE_SETTLE);
        if GENERATION.load(Ordering::SeqCst) != state.generation {
            return;
        }
        let deadline = Instant::now() + WATCH_TIMEOUT;
        while Instant::now() < deadline {
            if GENERATION.load(Ordering::SeqCst) != state.generation {
                return;
            }
            if !same_foreground(&state) {
                return;
            }
            let sequence = unsafe { GetClipboardSequenceNumber() };
            if sequence != state.baseline_sequence {
                if !clipboard_has_unicode_text() {
                    std::thread::sleep(POLL_INTERVAL);
                    continue;
                }
                std::thread::sleep(INSERTION_SETTLE);
                if GENERATION.load(Ordering::SeqCst) != state.generation {
                    return;
                }
                if !same_foreground(&state) {
                    return;
                }
                match clipboard_fallback_action(state.self_target, state.insertion.state()) {
                    ClipboardFallbackAction::PasteExternal => {
                        let delivery = paste_foreground();
                        crate::ble::gatt_note(format!(
                            "voice_clipboard_fallback outcome=pasted target=external delivery={delivery}"
                        ));
                    }
                    action => crate::ble::gatt_note(format!(
                        "voice_clipboard_fallback outcome=skipped target={} reason={}",
                        if state.self_target {
                            "test_box"
                        } else {
                            "external"
                        },
                        action.skip_reason(),
                    )),
                }
                return;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    fn paste_foreground() -> &'static str {
        let chord = KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::V],
        };
        for attempt in 0..3 {
            if crate::service_inject::tap_chord(&chord).is_ok() {
                return "service";
            }
            if attempt < 2 {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        let runtime = crate::send_input_windows::SendInputRuntime::new();
        if runtime.tap(chord).is_ok() {
            "send_input"
        } else {
            "failed"
        }
    }
}

#[cfg(not(windows))]
mod windows_impl {
    use crate::transcript_capture::FieldInsertionProbe;

    pub(super) fn begin(_enabled: bool, _insertion: FieldInsertionProbe) {}
    pub(super) fn finish() {}
    pub(super) fn cancel() {}
}

/// 在语音会话开始、快捷键按下后调用：记录剪贴板基线与前台/焦点窗口，供会话
/// 结束后的剪贴板兜底判定使用。`insertion` 为该会话的目标输入框文字落点探针。
pub fn begin(enabled: bool, insertion: FieldInsertionProbe) {
    windows_impl::begin(enabled, insertion);
}

/// 语音会话正常结束后调用：等待会话收尾并观察输入法是否把识别结果写入剪贴板。
pub fn finish() {
    windows_impl::finish();
}

/// 语音中止、断连或新会话接管时调用，取消尚未触发的兜底。
pub fn cancel() {
    windows_impl::cancel();
}

#[cfg(all(test, windows))]
mod tests {
    use super::windows_impl;
    use super::windows_impl::{clipboard_fallback_action, ClipboardFallbackAction};
    use crate::foreground::foreground_pid_is_ours;
    use crate::transcript_capture::{FieldInsertionProbe, FieldInsertionState};

    #[test]
    fn disabled_begin_does_not_report_paste_activity() {
        windows_impl::begin(false, FieldInsertionProbe::default());
        windows_impl::finish();
        windows_impl::cancel();
    }

    #[test]
    fn own_foreground_is_recognized_through_the_existing_pid_rule() {
        assert!(foreground_pid_is_ours(
            std::process::id(),
            std::process::id()
        ));
    }

    #[test]
    fn clipboard_fallback_pastes_only_when_target_field_is_confirmed_absent() {
        assert_eq!(
            clipboard_fallback_action(false, FieldInsertionState::Absent),
            ClipboardFallbackAction::PasteExternal
        );
        // 输入法已直接上屏（或预览仍在输入框）：绝不重复粘贴。
        assert_eq!(
            clipboard_fallback_action(false, FieldInsertionState::Present),
            ClipboardFallbackAction::SkipAlreadyInserted
        );
        // 无法观测目标输入框时保守跳过。
        assert_eq!(
            clipboard_fallback_action(false, FieldInsertionState::Unobserved),
            ClipboardFallbackAction::SkipUnobserved
        );
        // 无线麦自身测试框仍停用自动粘贴。
        assert_eq!(
            clipboard_fallback_action(true, FieldInsertionState::Absent),
            ClipboardFallbackAction::SkipTestBox
        );
    }
}
