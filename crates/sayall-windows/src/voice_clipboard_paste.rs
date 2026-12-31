//! 语音输入后的剪贴板变化诊断（模块名沿用历史，已不再自动粘贴）。
//!
//! 2026-12-31 起**不再补发 Ctrl+V**：部分输入法直接上屏的同时仍会更新剪贴板，
//! 会话结束后再贴一次会把同一段文字上屏两遍——外部应用如此，无线麦自身测试框
//! 同理（见 Bugs/2026-12-31-voice-clipboard-fallback-external-duplicate-paste.md）。
//! 这里只保留观察：会话开始前记住剪贴板序列号、前台/焦点窗口；会话正常结束后
//! 若剪贴板被输入法更新且前台焦点未变，记一行 `voice_clipboard_fallback
//! outcome=skipped target=test_box|external reason=auto_paste_disabled` 供排查。

#[cfg(windows)]
mod windows_impl {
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
    const WATCH_TIMEOUT: Duration = Duration::from_secs(10);
    const POLL_INTERVAL: Duration = Duration::from_millis(100);

    #[derive(Debug, Clone)]
    struct WatchState {
        generation: u64,
        baseline_sequence: u32,
        foreground: isize,
        focus: isize,
        /// 语音会话开始时前台窗口属于本进程（无线麦测试框）。
        self_target: bool,
    }

    /// 会话结束后剪贴板出现 Unicode 文本时的诊断行（纯函数，单测覆盖）：
    /// 不再补发 Ctrl+V，只按目标（测试框 / 外部应用）记一行 skipped。
    pub(super) fn clipboard_change_note(self_target: bool) -> &'static str {
        if self_target {
            "voice_clipboard_fallback outcome=skipped target=test_box reason=auto_paste_disabled"
        } else {
            "voice_clipboard_fallback outcome=skipped target=external reason=auto_paste_disabled"
        }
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

    pub(super) fn begin(enabled: bool) {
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
            let foreground = unsafe { GetForegroundWindow() };
            let focus = focused_window(foreground);
            let same_window = foreground.0 as isize == state.foreground
                && focus.is_some_and(|focus| focus.0 as isize == state.focus);
            if !same_window {
                return;
            }
            let sequence = unsafe { GetClipboardSequenceNumber() };
            if sequence != state.baseline_sequence {
                if !clipboard_has_unicode_text() {
                    std::thread::sleep(POLL_INTERVAL);
                    continue;
                }
                crate::ble::gatt_note(clipboard_change_note(state.self_target).to_owned());
                return;
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}

#[cfg(not(windows))]
mod windows_impl {
    pub(super) fn begin(_enabled: bool) {}
    pub(super) fn finish() {}
    pub(super) fn cancel() {}
}

/// 在语音会话开始、快捷键按下后调用：记录剪贴板基线与前台/焦点窗口，供会话
/// 结束后的剪贴板变化诊断使用。
pub fn begin(enabled: bool) {
    windows_impl::begin(enabled);
}

/// 语音会话正常结束后调用：等待会话收尾并观察输入法是否把识别结果写入剪贴板
/// （只记诊断，不再自动粘贴）。
pub fn finish() {
    windows_impl::finish();
}

/// 语音中止、断连或新会话接管时调用，取消尚未触发的观察。
pub fn cancel() {
    windows_impl::cancel();
}

#[cfg(all(test, windows))]
mod tests {
    use super::windows_impl;
    use crate::foreground::foreground_pid_is_ours;

    #[test]
    fn disabled_begin_does_not_report_paste_activity() {
        windows_impl::begin(false);
        // 没有武装状态时 finish 是幂等空操作，不启动观察线程。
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

    /// 不再自动粘贴：测试框与外部应用都只记一行 skipped 诊断（按目标带不同 token）。
    #[test]
    fn clipboard_change_never_auto_pastes_and_logs_target() {
        let external = windows_impl::clipboard_change_note(false);
        assert!(external.contains("outcome=skipped"), "{external}");
        assert!(external.contains("target=external"), "{external}");
        assert!(
            external.contains("reason=auto_paste_disabled"),
            "{external}"
        );
        let test_box = windows_impl::clipboard_change_note(true);
        assert!(test_box.contains("outcome=skipped"), "{test_box}");
        assert!(test_box.contains("target=test_box"), "{test_box}");
        assert!(
            test_box.contains("reason=auto_paste_disabled"),
            "{test_box}"
        );
    }
}
