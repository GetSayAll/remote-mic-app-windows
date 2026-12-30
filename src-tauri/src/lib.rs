use base64::Engine as _;
use sayall_core::{AllowedTranscriptApplication, MacroDefinition, MacroLibraryDocument};
use sayall_windows::raw_input::{RawInputSnapshot, RemoteButton};
use sayall_windows::send_input::{
    ButtonAction, ButtonMappings, ButtonTrigger, KeyChord, SendInputSnapshot,
};
use sayall_windows::{
    AudioEndpoint, AudioSnapshot, ConnectionSnapshot, PairedRemote, PlatformSnapshot,
    RemoteDeviceSnapshot, WindowsPlatform,
};
use serde::{Deserialize, Serialize};
use settings::SettingsStore;
#[cfg(windows)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(windows)]
use std::sync::OnceLock;
use tauri::{Emitter, Manager};

mod accent;
mod app_icon;
mod button_profiles;
mod common_phrase_panel;
mod diagnostic_upload;
mod diagnostics;
mod launch_state;
mod membership;
mod onboarding;
mod personalized_configuration;
mod platform;
mod recommendations;
mod remote;
mod settings;
mod shortcut_icons;
mod startup;
mod transcripts;
mod updater;
mod usage;
mod webview_memory;

use diagnostic_upload::{DiagnosticUploadService, DiagnosticUploadState};
use diagnostics::DiagnosticReport;
use membership::{
    EmailCodeDelivery, MembershipAlipayPurchase, MembershipCatalog, MembershipPaymentHandoff,
    MembershipPurchase, MembershipRuntime, MembershipSnapshot, SupplementalUpdateBadge,
};
use platform::PlatformRuntime;
use recommendations::{
    capture_recommendations_preview, go_back_recommendations, hide_recommendations,
    hide_recommendations_for_mailto_dialog, open_recommendations_mailto,
    open_recommendations_website, restore_recommendations_after_mailto_dialog,
    retry_recommendations, set_recommendations_header_offset, show_recommendations,
    update_recommendations_accent,
};
use sayall_core::{
    AppIconIdentifier, AppLanguage, ChromecastVoiceMode, ThemePreference, VoiceInputTool,
};
use updater::{
    check_app_update, get_app_update_preferences, install_app_update, set_app_update_preferences,
};
use usage::{build_usage_profile, UsageProfile, UsageStore, UsageSync};

/// 主窗口标签（`tauri.conf.json` 里由配置创建的唯一窗口）。
const MAIN_WINDOW_LABEL: &str = "main";

/// 主窗口最小尺寸（逻辑像素），与 `tauri.conf.json` 的
/// `width` / `height` / `minWidth` / `minHeight` 保持一致。
const MAIN_WINDOW_MIN_WIDTH: f64 = 1066.67;
const MAIN_WINDOW_MIN_HEIGHT: f64 = 800.0;
const MAIN_WINDOW_DEFAULT_HEIGHT: f64 = 800.0;

/// 内容区最小尺寸换算到物理像素。`WM_GETMINMAXINFO` / `WM_WINDOWPOSCHANGING`
/// 使用窗口外框尺寸，调用方再补上非客户区边框。
fn min_window_inner_size(scale_factor: f64) -> (i32, i32) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    (
        (MAIN_WINDOW_MIN_WIDTH * scale).round() as i32,
        (MAIN_WINDOW_MIN_HEIGHT * scale).round() as i32,
    )
}

/// 工作区装不下设计窗口时，显示窗口前先最大化，别把窗口底边（向导动作行）
/// 放到屏幕外。工作区足够时保持原来的居中默认窗口。
#[cfg(not(feature = "runtime-simulation"))]
fn should_maximize_for_work_area(work_width: f64, work_height: f64) -> bool {
    if !work_width.is_finite()
        || !work_height.is_finite()
        || work_width <= 0.0
        || work_height <= 0.0
    {
        return false;
    }
    work_width < MAIN_WINDOW_MIN_WIDTH || work_height < MAIN_WINDOW_MIN_HEIGHT
}

#[cfg(test)]
mod main_window_size_tests {
    use super::*;

    #[test]
    fn converts_minimum_to_physical_pixels() {
        assert_eq!(min_window_inner_size(1.0), (1067, 800));
        assert_eq!(min_window_inner_size(2.0), (2133, 1600));
        assert_eq!(min_window_inner_size(1.5), (1600, 1200));
    }

    #[test]
    fn invalid_scale_falls_back_to_one_x() {
        assert_eq!(min_window_inner_size(0.0), (1067, 800));
        assert_eq!(min_window_inner_size(f64::NAN), (1067, 800));
    }

    #[cfg(not(feature = "runtime-simulation"))]
    #[test]
    fn maximizes_only_when_work_area_cannot_hold_the_design_window() {
        assert!(!should_maximize_for_work_area(1536.0, 816.0));
        assert!(!should_maximize_for_work_area(
            MAIN_WINDOW_MIN_WIDTH,
            MAIN_WINDOW_MIN_HEIGHT
        ));
        assert!(should_maximize_for_work_area(1280.0, 680.0));
        assert!(should_maximize_for_work_area(1093.0, 574.0));
        assert!(should_maximize_for_work_area(1000.0, 800.0));
        // 读不到工作区时宁可不动作，避免把窗口意外最大化。
        assert!(!should_maximize_for_work_area(0.0, 800.0));
        assert!(!should_maximize_for_work_area(f64::NAN, 800.0));
        assert!(!should_maximize_for_work_area(1066.67, f64::INFINITY));
    }
}

/// 取主窗口（tao `Window`）。
///
/// **不要**用 `AppHandle::get_webview_window` 查主窗口。Tauri 2.11 的判定是
/// `Window::is_webview_window`：窗口下**所有** webview 的 label 都必须等于窗口
/// label，否则返回 `None`。推荐页一旦建了子 WebView（`recommendations`，
/// `WebviewBuilder::add_child`），主窗口就不再满足这条判定，以 `main` 为参数的
/// `get_webview_window` 从此恒为 `None`——「托盘点了没反应 / 双击图标没反应」
/// 的实测根因（2026-10-20：日志 `show_main_window ... reason=window_missing`，
/// 而 Win32 窗口句柄仍在、页面也还活着）。
///
/// 只做窗口级操作（显示/隐藏/置前/标题/图标/DPI）一律走本函数：它的查找与
/// 窗口下挂了多少 webview 无关。
fn main_window(app: &tauri::AppHandle) -> Option<tauri::Window> {
    app.get_window(MAIN_WINDOW_LABEL)
}

/// 取主窗口的 webview（`with_webview` 这类 webview 级操作专用）。
fn main_webview(app: &tauri::AppHandle) -> Option<tauri::Webview> {
    app.get_webview(MAIN_WINDOW_LABEL)
}

#[derive(Default)]
struct WebviewFailureState {
    reloaded: bool,
    gave_up: bool,
}
#[derive(Debug, PartialEq, Eq)]
enum WebviewFailureAction {
    Reload,
    Notify,
    Ignore,
}
impl WebviewFailureState {
    fn failed(&mut self, kind: i32, closing: bool) -> WebviewFailureAction {
        if closing || !matches!(kind, 0..=2) {
            return WebviewFailureAction::Ignore;
        }
        if self.gave_up {
            return WebviewFailureAction::Ignore;
        }
        if kind == 1 && !self.reloaded {
            self.reloaded = true;
            return WebviewFailureAction::Reload;
        }
        self.gave_up = true;
        WebviewFailureAction::Notify
    }
}

/// 终止原因：记入日志，区分"哪一类失败导致不再重试"。
fn terminal_reason(kind: i32) -> &'static str {
    match kind {
        0 => "browser_process_exited",
        1 => "renderer_exited_after_reload",
        2 => "renderer_unresponsive",
        _ => "other",
    }
}

/// 界面提示（窗口标题）的判定结果。
#[derive(Debug, PartialEq, Eq)]
enum UiHintDecision {
    /// 宽限期内页面没有报到：界面确实没有回来，写提示。
    Show,
    /// 页面报到过：界面已经回来，不写。
    SkipPageAlive,
    /// 应用已在退出收尾：不写。
    SkipExiting,
}

/// 是否该把"界面未能正常显示"写进窗口标题（2026-10-07）。
///
/// 判据是**页面是否报到**——前端每秒一次 `get_runtime_snapshot` 轮询就是心跳，
/// 不是 `Reload` 的返回值：WebView2 对渲染进程失败会自行尝试恢复，
/// 接口报错时页面可能已经好了，接口被接受时页面也可能再没回来。
fn ui_hint_decision(baseline_ms: u64, latest_ms: u64, closing: bool) -> UiHintDecision {
    if latest_ms > baseline_ms {
        return UiHintDecision::SkipPageAlive;
    }
    if closing {
        return UiHintDecision::SkipExiting;
    }
    UiHintDecision::Show
}

/// 界面提示状态：只排定一次判定；写入时记住原标题，供页面回来时恢复。
#[derive(Debug, Default)]
struct WebviewUiHintState {
    scheduled: bool,
    showing: Option<String>,
}

impl WebviewUiHintState {
    /// 排定一次判定；已排定或已在显示时返回 false（幂等）。
    fn schedule(&mut self) -> bool {
        if self.scheduled || self.showing.is_some() {
            return false;
        }
        self.scheduled = true;
        true
    }

    /// 记下"提示已写入"并保存原标题；重复调用返回 false。
    fn mark_showing(&mut self, previous_title: String) -> bool {
        if self.showing.is_some() {
            return false;
        }
        self.scheduled = false;
        self.showing = Some(previous_title);
        true
    }

    /// 取出要恢复的标题并收起提示；没有提示时返回 None。
    fn take_for_restore(&mut self) -> Option<String> {
        self.scheduled = false;
        self.showing.take()
    }
}

/// 桌面布局不应被浏览器缩放改变：WebView2 的 Ctrl+滚轮 / Ctrl+加号会把
/// CSS 视口缩小，触发向导的窄窗折叠（2026-11-23 现场：重装后恢复，实为
/// WebView2 用户数据里的缩放被重置）。每次页面加载后把缩放复位到 100%，
/// 并关闭 WebView2 的缩放热键；系统级显示缩放仍由 Windows DPI 负责。
#[cfg(windows)]
fn configure_main_webview_zoom(webview: &tauri::Webview) {
    let result = webview.with_webview(|webview| unsafe {
        let controller = webview.controller();
        let reset = controller.SetZoomFactor(1.0).is_ok();
        let disabled = controller
            .CoreWebView2()
            .ok()
            .and_then(|core| core.Settings().ok())
            .map(|settings| settings.SetIsZoomControlEnabled(false).is_ok())
            .unwrap_or(false);
        sayall_windows::gatt_note(format!(
            "webview feature=zoom_control action=reset terminal_result={} reset={} hotkeys={}",
            if reset && disabled {
                "passed"
            } else {
                "failed"
            },
            if reset { "passed" } else { "failed" },
            if disabled { "disabled" } else { "unknown" }
        ));
    });
    if result.is_err() {
        sayall_windows::gatt_note(
            "webview feature=zoom_control action=reset terminal_result=failed reason=with_webview_failed"
                .to_owned(),
        );
    }
}

#[cfg(windows)]
fn observe_webview_failure(webview: &tauri::Webview) {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_FAILED_KIND,
        ProcessFailedEventHandler,
    };
    let role = "main";
    let app = webview.app_handle().clone();
    let window = webview.window();
    let closed = Arc::new(AtomicBool::new(false));
    let close_flag = Arc::clone(&closed);
    window.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::Destroyed) {
            close_flag.store(true, Ordering::Release);
        }
    });
    let result = webview.with_webview(move |webview| unsafe {
        let Ok(core) = webview.controller().CoreWebView2() else {
            sayall_windows::gatt_note(format!("webview event=failure_observer role={role} result=failed stage=controller"));
            return;
        };
        let mut failures = WebviewFailureState::default();
        // WebView2 owns this handler until its controller closes. The callback
        // borrows the event sender, never retaining a COM self-reference.
        let handler = ProcessFailedEventHandler::create(Box::new(move |sender, args| {
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(-1);
            let query = args.as_ref().map(|a| a.ProcessFailedKind(&mut kind));
            let query_code = query.as_ref().and_then(|r| r.as_ref().err()).map(|e| e.code().0).unwrap_or(0);
            let closing = closed.load(Ordering::Acquire) || EXIT_SHUTDOWN_DONE.load(Ordering::Acquire);
            let action = failures.failed(kind.0, closing);
            sayall_windows::gatt_note(format!("webview event=process_failed role={role} kind={} query_code={query_code} closing={closing} action={action:?}", kind.0));
            match action {
                WebviewFailureAction::Reload => {
                    if let Some(core) = sender {
                        let result = core.Reload();
                        let code = result.as_ref().err().map(|e| e.code().0).unwrap_or(0);
                        sayall_windows::gatt_note(format!("webview event=recovery role={role} phase=submitted action=reload result={} code={code} attempt=1", if result.is_ok() { "accepted" } else { "failed" }));
                        // 重载失败即进入终态：等待下一次事件只会得到同样的结果，
                        // 反复重试在界面已经停止时没有收益。
                        if result.is_err() { failures.gave_up = true; }
                        // 提交过重载也要判定页面是否真的回来：接口被接受而页面
                        // 再没回来时不会有第二次事件，只看终态会漏掉这种静默失败。
                        schedule_ui_hint(&app, if result.is_ok() { "reload_submitted" } else { "reload_failed" });
                    } else {
                        sayall_windows::gatt_note(format!("webview event=recovery role={role} phase=completed action=reload result=failed reason=missing_sender attempt=1"));
                        failures.gave_up = true;
                        schedule_ui_hint(&app, "reload_missing_sender");
                    }
                }
                // 终止决策本身（action=Notify）已随上面的 process_failed 行落盘；
                // 这里只排定"界面是否真的回来"的判定（页面报到就不写提示）。
                WebviewFailureAction::Notify => schedule_ui_hint(&app, terminal_reason(kind.0)),
                WebviewFailureAction::Ignore => {}
            }
            Ok(())
        }));
        let mut token = 0;
        let result = core.add_ProcessFailed(&handler, &mut token);
        sayall_windows::gatt_note(format!("webview event=failure_observer role={role} result={} code={}", if result.is_ok() { "passed" } else { "failed" }, result.err().map(|e| e.code().0).unwrap_or(0)));
    });
    if result.is_err() {
        sayall_windows::gatt_note(format!(
            "webview event=failure_observer role={role} result=failed stage=dispatch"
        ));
    }
}

/// Ctrl+W 的原生兜底：WebView2 会把部分浏览器加速键在页面之前处理，页面层的
/// `keydown` 收不到物理 Ctrl+W（注入的 Ctrl+W 仍可能到达页面，表现为“遥控器能关、
/// 键盘不能关”）。这里在 WebView2 的 AcceleratorKeyPressed 阶段拦截，命中后直接
/// 复用与“X”相同的隐藏动作，并标记已处理，避免浏览器继续处理该组合键。
#[cfg(windows)]
fn install_ctrl_w_accelerator(webview: &tauri::Webview) {
    use webview2_com::{
        AcceleratorKeyPressedEventHandler,
        Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
            COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
        },
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };

    let app = webview.app_handle().clone();
    let result = webview.with_webview(move |webview| unsafe {
        let controller = webview.controller();
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args.as_ref() else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND(0);
            if args.KeyEventKind(&mut kind).is_err()
                || (kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN)
            {
                return Ok(());
            }
            let mut virtual_key = 0u32;
            if args.VirtualKey(&mut virtual_key).is_err() || virtual_key != 'W' as u32 {
                return Ok(());
            }
            let down = |key: VIRTUAL_KEY| (GetKeyState(key.0 as i32) as u16 & 0x8000) != 0;
            if !down(VK_CONTROL)
                || down(VK_MENU)
                || down(VK_SHIFT)
                || down(VK_LWIN)
                || down(VK_RWIN)
            {
                return Ok(());
            }
            let _ = args.SetHandled(true);
            sayall_windows::gatt_note(
                "window_close action=hide_to_tray source=ctrl_w_accelerator phase=submitted"
                    .to_owned(),
            );
            let app_main = app.clone();
            let _ = app.run_on_main_thread(move || {
                let _ = hide_main_window(app_main);
            });
            Ok(())
        }));
        let mut token = 0i64;
        let result = controller.add_AcceleratorKeyPressed(&handler, &mut token);
        sayall_windows::gatt_note(format!(
            "window_close action=install_accelerator source=ctrl_w terminal_result={}",
            if result.is_ok() { "passed" } else { "failed" }
        ));
    });
    if result.is_err() {
        sayall_windows::gatt_note(
            "window_close action=install_accelerator source=ctrl_w terminal_result=failed stage=dispatch"
                .to_owned(),
        );
    }
}

/// 主窗口 HWND 的子类化实例 ID（同一窗口只注册一次）。
#[cfg(windows)]
const WINDOW_KEY_SUBCLASS_ID: usize = 0x5A12;
/// 子类化回调需要的 AppHandle；单实例应用只有主窗口，进程内取一次即可。
#[cfg(windows)]
static WINDOW_KEY_APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// 标题栏/非客户区获得键盘焦点时，WebView2 收不到按键，页面层 handler 和
/// AcceleratorKeyPressed 都不会触发；此时 Ctrl+W 会落到顶层窗口的 WM_KEYDOWN。
/// 子类化主窗口补齐这条路径，命中后仍走 hide_main_window（与 X 同一动作）。
#[cfg(windows)]
fn install_window_key_subclass(window: &tauri::Window) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::SetWindowSubclass;

    let Ok(raw) = window.hwnd() else {
        sayall_windows::gatt_note(
            "window_close action=install_window_subclass source=ctrl_w terminal_result=failed reason=hwnd_missing"
                .to_owned(),
        );
        return;
    };
    let _ = WINDOW_KEY_APP.set(window.app_handle().clone());
    let installed = unsafe {
        SetWindowSubclass(
            HWND(raw.0),
            Some(window_key_subclass),
            WINDOW_KEY_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };
    sayall_windows::gatt_note(format!(
        "window_close action=install_window_subclass source=ctrl_w terminal_result={}",
        if installed { "passed" } else { "failed" }
    ));
}

#[cfg(windows)]
unsafe extern "system" fn window_key_subclass(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _ref_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_NCDESTROY};

    if message == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(window_key_subclass), WINDOW_KEY_SUBCLASS_ID);
        return DefSubclassProc(hwnd, message, wparam, lparam);
    }
    if message == WM_KEYDOWN && wparam.0 == 'W' as usize {
        let down = |key: VIRTUAL_KEY| (GetKeyState(key.0 as i32) as u16 & 0x8000) != 0;
        if down(VK_CONTROL) && !down(VK_MENU) && !down(VK_SHIFT) && !down(VK_LWIN) && !down(VK_RWIN)
        {
            if let Some(app) = WINDOW_KEY_APP.get() {
                sayall_windows::gatt_note(
                    "window_close action=hide_to_tray source=ctrl_w_window phase=submitted"
                        .to_owned(),
                );
                let _ = hide_main_window(app.clone());
            }
            return LRESULT(0);
        }
    }
    DefSubclassProc(hwnd, message, wparam, lparam)
}

/// 主窗口最小尺寸的子类化实例 ID。
#[cfg(windows)]
const WINDOW_MIN_SIZE_SUBCLASS_ID: usize = 0x5A13;

/// 允许一次“小于设计窗口”的最大化：小屏工作区不足 800 逻辑像素时，
/// `WM_WINDOWPOSCHANGING` 的最小尺寸兜底会把最大化尺寸夹回 800，
/// 结果窗口底边仍然落到屏幕外。只在应用主动最大化期间置位。
#[cfg(windows)]
static ALLOW_WORK_AREA_MAXIMIZE: AtomicBool = AtomicBool::new(false);

/// 在原生窗口消息层限制主窗口最小尺寸。
///
/// 仅在 Tauri `Resized` 回调里调用 `set_size` 会在拖动过程中反复改尺寸，
/// 底部会闪。这里在窗口真正改变位置/大小之前修改 `WINDOWPOS`，并补齐
/// `WM_GETMINMAXINFO`，拖动时窗口不会先缩小再弹回。
#[cfg(windows)]
fn install_window_min_size_subclass(window: &tauri::Window) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::SetWindowSubclass;

    let Ok(raw) = window.hwnd() else {
        sayall_windows::gatt_note(
            "window_resize action=install_min_size_subclass terminal_result=failed reason=hwnd_missing"
                .to_owned(),
        );
        return;
    };
    let installed = unsafe {
        SetWindowSubclass(
            HWND(raw.0),
            Some(window_min_size_subclass),
            WINDOW_MIN_SIZE_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };
    sayall_windows::gatt_note(format!(
        "window_resize action=install_min_size_subclass terminal_result={}",
        if installed { "passed" } else { "failed" }
    ));
}

/// 主窗口最小外框尺寸（物理像素）。
///
/// `tauri.conf.json` 的 `minHeight` 是内容区高度；Windows 的
/// `WINDOWPOS` / `MINMAXINFO` 使用窗口外框，所以要补上非客户区边框。
#[cfg(windows)]
fn min_window_outer_size(hwnd: windows::Win32::Foundation::HWND) -> (i32, i32) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};

    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 };
    let (minimum_width, minimum_height) = min_window_inner_size(scale);

    let mut window_rect = RECT::default();
    let mut client_rect = RECT::default();
    let window_ok = unsafe { GetWindowRect(hwnd, &mut window_rect) }.is_ok();
    let client_ok = unsafe { GetClientRect(hwnd, &mut client_rect) }.is_ok();
    let frame_width = if window_ok && client_ok {
        ((window_rect.right - window_rect.left) - (client_rect.right - client_rect.left)).max(0)
    } else {
        0
    };
    let frame_height = if window_ok && client_ok {
        ((window_rect.bottom - window_rect.top) - (client_rect.bottom - client_rect.top)).max(0)
    } else {
        0
    };

    (minimum_width + frame_width, minimum_height + frame_height)
}

#[cfg(windows)]
unsafe extern "system" fn window_min_size_subclass(
    hwnd: windows::Win32::Foundation::HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _id: usize,
    _ref_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        MINMAXINFO, SWP_NOSIZE, WINDOWPOS, WM_ENDSESSION, WM_GETMINMAXINFO, WM_NCDESTROY,
        WM_QUERYENDSESSION, WM_WINDOWPOSCHANGING,
    };

    if message == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(
            hwnd,
            Some(window_min_size_subclass),
            WINDOW_MIN_SIZE_SUBCLASS_ID,
        );
        return DefSubclassProc(hwnd, message, wparam, lparam);
    }

    // 必须继续走 DefSubclassProc：不改变窗口对系统关机询问的应答。
    if message == WM_QUERYENDSESSION {
        sayall_windows::gatt_note(
            "app_exit session_end phase=observed reason=query_end_session".to_owned(),
        );
    } else if message == WM_ENDSESSION {
        if wparam.0 == 0 {
            sayall_windows::gatt_note(
                "app_exit session_end phase=cancelled reason=end_session_cancelled".to_owned(),
            );
        } else {
            sayall_windows::gatt_note(
                "app_exit session_end phase=confirmed reason=end_session".to_owned(),
            );
        }
    }

    if message == WM_GETMINMAXINFO && lparam.0 != 0 {
        let (minimum_width, minimum_height) = min_window_outer_size(hwnd);
        let info = &mut *(lparam.0 as *mut MINMAXINFO);
        info.ptMinTrackSize.x = minimum_width;
        info.ptMinTrackSize.y = minimum_height;
    } else if message == WM_WINDOWPOSCHANGING && lparam.0 != 0 {
        // 应用主动最大化到工作区时放行：工作区可能小于 1066.67×800 的设计最小值，
        // 这里再夹一次会把最大化尺寸顶回去，窗口底边仍落到屏幕外。
        if !ALLOW_WORK_AREA_MAXIMIZE.load(Ordering::Acquire) {
            let (minimum_width, minimum_height) = min_window_outer_size(hwnd);
            let position = &mut *(lparam.0 as *mut WINDOWPOS);
            if position.flags.0 & SWP_NOSIZE.0 == 0 && position.cx > 0 && position.cy > 0 {
                position.cx = position.cx.max(minimum_width);
                position.cy = position.cy.max(minimum_height);
            }
        }
    }

    DefSubclassProc(hwnd, message, wparam, lparam)
}

/// 界面未能正常显示时写进窗口标题的文案（2026-10-07 定稿，见 docs/product-copy.md）。
/// 放在 Rust 是因为界面已经不工作时它也必须能显示，与托盘菜单文案同理。
#[cfg(windows)]
const WEBVIEW_UNAVAILABLE_TITLE: &str = "无线麦 SayAll 界面未能正常显示，请从托盘退出后重开";
#[cfg(windows)]
const WEBVIEW_UNAVAILABLE_TITLE_EN: &str =
    "SayAll could not display its interface. Quit from the tray and reopen it.";

/// 判定宽限期：前端每秒报到一次，连续 5 秒没有信号才认定界面没有回来。
/// 窗口收进托盘时 WebView 会把定时器节流，可能误判为"没回来"；页面一旦恢复
/// 报到（窗口重新显示后最多一个轮询周期）就恢复原标题并落 `result=cleared`。
#[cfg(windows)]
const UI_HINT_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// 前端最后一次报到的时刻（毫秒）；0 表示本次进程内还没有过报到。
#[cfg(windows)]
static LAST_FRONTEND_SIGNAL_MS: AtomicU64 = AtomicU64::new(0);
#[cfg(windows)]
static WEBVIEW_UI_HINT: std::sync::Mutex<WebviewUiHintState> =
    std::sync::Mutex::new(WebviewUiHintState {
        scheduled: false,
        showing: None,
    });

#[cfg(windows)]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn with_ui_hint<R>(apply: impl FnOnce(&mut WebviewUiHintState) -> R) -> R {
    let mut state = WEBVIEW_UI_HINT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    apply(&mut state)
}

#[cfg(windows)]
fn signal_age_field(baseline: u64) -> String {
    if baseline == 0 {
        "none".to_owned()
    } else {
        now_ms().saturating_sub(baseline).to_string()
    }
}

/// 页面报到（每次 `get_runtime_snapshot` 调用）：刷新"页面还活着"的时间戳，
/// 并把已写出的界面提示恢复成原标题。
#[cfg(windows)]
fn note_frontend_signal(app: &tauri::AppHandle) {
    LAST_FRONTEND_SIGNAL_MS.store(now_ms(), Ordering::Release);
    let Some(previous) = with_ui_hint(WebviewUiHintState::take_for_restore) else {
        return;
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = main_window(&handle) else {
            sayall_windows::gatt_note(
                "webview event=ui_hint phase=completed action=title result=restore_skipped reason=window_missing".to_owned(),
            );
            return;
        };
        match window.set_title(&previous) {
            Ok(()) => sayall_windows::gatt_note(
                "webview event=ui_hint phase=completed action=title result=cleared reason=page_alive".to_owned(),
            ),
            Err(_) => sayall_windows::gatt_note(
                "webview event=ui_hint phase=completed action=title result=restore_failed reason=set_title_rejected".to_owned(),
            ),
        }
    });
}

/// 排定一次界面提示判定（幂等）。`reason` 记入日志，便于定位是哪类失败触发的。
#[cfg(windows)]
fn schedule_ui_hint(app: &tauri::AppHandle, reason: &'static str) {
    if !with_ui_hint(WebviewUiHintState::schedule) {
        sayall_windows::gatt_note(format!(
            "webview event=ui_hint phase=completed action=title result=skipped reason=already_scheduled reason_detail={reason}"
        ));
        return;
    }
    let baseline = LAST_FRONTEND_SIGNAL_MS.load(Ordering::Acquire);
    sayall_windows::gatt_note(format!(
        "webview event=ui_hint phase=started action=title reason={reason} grace_ms={} signal_age_ms={}",
        UI_HINT_GRACE.as_millis(),
        signal_age_field(baseline)
    ));
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("sayall-webview-hint".into())
        .spawn(move || {
            std::thread::sleep(UI_HINT_GRACE);
            resolve_ui_hint(&handle, baseline, reason);
        });
    if spawned.is_err() {
        with_ui_hint(WebviewUiHintState::take_for_restore);
        sayall_windows::gatt_note(
            "webview event=ui_hint phase=completed action=title result=failed reason=thread_spawn_failed"
                .to_owned(),
        );
    }
}

/// 宽限期结束后的判定：页面报到过就不写、退出收尾中不写，否则把提示写进窗口标题。
#[cfg(windows)]
fn resolve_ui_hint(app: &tauri::AppHandle, baseline: u64, reason: &'static str) {
    let latest = LAST_FRONTEND_SIGNAL_MS.load(Ordering::Acquire);
    let closing = EXIT_SHUTDOWN_DONE.load(Ordering::Acquire);
    match ui_hint_decision(baseline, latest, closing) {
        UiHintDecision::SkipPageAlive => {
            with_ui_hint(WebviewUiHintState::take_for_restore);
            sayall_windows::gatt_note(format!(
                "webview event=ui_hint phase=completed action=title result=skipped reason=page_alive reason_detail={reason} signal_delta_ms={}",
                latest.saturating_sub(baseline)
            ));
        }
        UiHintDecision::SkipExiting => {
            with_ui_hint(WebviewUiHintState::take_for_restore);
            sayall_windows::gatt_note(format!(
                "webview event=ui_hint phase=completed action=title result=skipped reason=app_exiting reason_detail={reason}"
            ));
        }
        UiHintDecision::Show => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                // 主线程上再判一次：宽限期内到达、尚未被消费的信号不能漏判。
                let latest = LAST_FRONTEND_SIGNAL_MS.load(Ordering::Acquire);
                if latest > baseline {
                    with_ui_hint(WebviewUiHintState::take_for_restore);
                    sayall_windows::gatt_note(format!(
                        "webview event=ui_hint phase=completed action=title result=skipped reason=page_alive_at_write reason_detail={reason}"
                    ));
                    return;
                }
                if EXIT_SHUTDOWN_DONE.load(Ordering::Acquire) {
                    with_ui_hint(WebviewUiHintState::take_for_restore);
                    sayall_windows::gatt_note(format!(
                        "webview event=ui_hint phase=completed action=title result=skipped reason=app_exiting_at_write reason_detail={reason}"
                    ));
                    return;
                }
                let Some(window) = main_window(&handle) else {
                    with_ui_hint(WebviewUiHintState::take_for_restore);
                    sayall_windows::gatt_note(format!(
                        "webview event=ui_hint phase=completed action=title result=skipped reason=window_missing reason_detail={reason}"
                    ));
                    return;
                };
                let previous_title = window.title().unwrap_or_default();
                let window_visible = window.is_visible().unwrap_or(true);
                // 读不到原标题就不写：宁可没有提示，也不能写下一个无法恢复的标题。
                if previous_title.is_empty() {
                    with_ui_hint(WebviewUiHintState::take_for_restore);
                    sayall_windows::gatt_note(format!(
                        "webview event=ui_hint phase=completed action=title result=skipped reason=title_unreadable reason_detail={reason}"
                    ));
                    return;
                }
                if !with_ui_hint(|state| state.mark_showing(previous_title)) {
                    return;
                }
                match window.set_title(webview_unavailable_title(&handle)) {
                    Ok(()) => sayall_windows::gatt_note(format!(
                        "webview event=ui_hint phase=completed action=title result=written reason={reason} window_visible={window_visible} signal_age_ms={}",
                        signal_age_field(baseline)
                    )),
                    Err(_) => {
                        with_ui_hint(WebviewUiHintState::take_for_restore);
                        sayall_windows::gatt_note(format!(
                            "webview event=ui_hint phase=completed action=title result=failed reason=set_title_rejected reason_detail={reason}"
                        ));
                    }
                }
            });
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeSnapshot {
    /// 应用版本（package_info 同源；String 而非 &'static str——不再依赖编译期常量）。
    app_version: String,
    platform: PlatformSnapshot,
    /// 移动端连接（iOS / 微信小程序）；公开构建为 unavailable，前端不渲染分区。
    phone_remote: remote::PhoneRemoteSnapshot,
    phone_voice_broker_ready: bool,
}

struct AppState {
    platform: Arc<dyn PlatformRuntime>,
    settings: SettingsStore,
    /// 本机使用统计的批量落盘器（个人中心）。
    usage: Arc<UsageSync>,
    /// 会员组件（2026-10-15）：公开构建是空实现，私有构建注入真实运行时。
    membership: Arc<dyn MembershipRuntime>,
    /// 移动端连接（iOS / 微信小程序）：公开构建返回 unavailable，私有构建注入。
    phone_remote: Arc<dyn remote::PhoneRemoteRuntime>,
    /// check_app_update 暂存的待安装更新（install_app_update 取走）。
    /// tauri_plugin_updater::Update 未实现 Debug，用手写 impl 只呈现存在性。
    pending_update: std::sync::Mutex<Option<updater::PendingUpdate>>,
    /// check_app_update 的调用代次：切换预览开关会在检查进行中立即重查，
    /// 旧通道的迟到结果据此作废，不得覆盖待安装更新。
    update_check_generation: std::sync::atomic::AtomicU64,
    /// 本次启动前刚完成更新时的版本号；前端取走一次后清空（对齐 Mac
    /// `showUpdateCompletedAlert`：只在更新后的第一次启动提示）。
    update_completed_version: std::sync::Mutex<Option<String>>,
    /// 回眸本地归档（`%LOCALAPPDATA%\SayAll\transcripts\v1`）。
    transcripts: Arc<transcripts::TranscriptStore>,
    /// 回眸允许列表的读-改-写串行化锁（添加/移除不得交错覆盖）。
    transcript_allowlist_lock: std::sync::Mutex<()>,
    /// 多遥控器：串行化“移除设备”与后台活动设备/身份回写，避免移除被旧快照写回。
    remote_device_mutation: Arc<std::sync::Mutex<()>>,
    /// 用户主动触发的诊断上传（公开构建无传输层，界面不显示入口）。
    diagnostic_upload: Arc<DiagnosticUploadService>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppState")
            .field("platform", &self.platform)
            .field("settings", &self.settings)
            .field("usage", &self.usage)
            .field("membership", &self.membership)
            .field(
                "pending_update",
                &if self
                    .pending_update
                    .lock()
                    .map(|u| u.is_some())
                    .unwrap_or(false)
                {
                    "Some"
                } else {
                    "None"
                },
            )
            .field(
                "update_completed_version",
                &if self
                    .update_completed_version
                    .lock()
                    .map(|v| v.is_some())
                    .unwrap_or(false)
                {
                    "Some"
                } else {
                    "None"
                },
            )
            .field("diagnostic_upload", &self.diagnostic_upload.state())
            .finish()
    }
}

/// 个人中心读模型（2026-10-24）。
///
/// 先做一次有界 flush（失败只保留待写事件并记日志，不阻断读取），再把统计
/// 整理成界面直接消费的 KPI、按控件计数、语音排行和最近 182 天日历。
#[tauri::command]
async fn get_usage_profile(state: tauri::State<'_, AppState>) -> Result<UsageProfile, String> {
    let usage = Arc::clone(&state.usage);
    tauri::async_runtime::spawn_blocking(move || {
        // 先做一次有界 flush，让刚结束的按键/语音进入内存统计；读模型用内存快照，
        // 不再依赖 settings.json（统计已迁移到独立文件）。
        let _ = usage.flush();
        Ok(build_usage_profile(
            &usage.snapshot(),
            usage::statistics_today(),
        ))
    })
    .await
    .map_err(|_| "usage_profile_unavailable".to_owned())?
}

/// 会员摘要（2026-10-15）：公开构建恒为「不可用」，私有构建返回账号与权益。
/// 隐私红线同 [`MembershipSnapshot`]：不含凭据、令牌与邮箱原文。
///
/// 读的是内存快照，因此保持同步：它由界面按秒轮询，必须立刻返回。
#[tauri::command]
fn get_membership_snapshot(state: tauri::State<'_, AppState>) -> MembershipSnapshot {
    let snapshot = state.membership.snapshot();
    button_profiles::apply_membership(&snapshot);
    snapshot
}

/// 主动刷新会员状态。失败只回稳定错误码，前端按码给文案。
///
/// 会走网络，所以必须离开主线程：阻塞在窗口线程上会让界面白屏、拖动卡顿。
#[tauri::command]
async fn refresh_membership(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipSnapshot, String> {
    let membership = Arc::clone(&state.membership);
    let snapshot = run_membership(move || membership.refresh()).await?;
    // 刷新完成就同步键位方案门禁，不必等页面下一次轮询快照。
    button_profiles::apply_membership(&snapshot);
    Ok(snapshot)
}

/// 被动刷新会员状态（自动读取：进入会员页、支付成功后的跟进）。
///
/// 与 [`refresh_membership`] 相同，但不触发 NowPay 强制对账：沿用服务端
/// 访问缓存（产品基线：只有用户手动刷新才发送强制校验头）。
#[tauri::command]
async fn refresh_membership_passive(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipSnapshot, String> {
    let membership = Arc::clone(&state.membership);
    let snapshot = run_membership(move || membership.refresh_passive()).await?;
    button_profiles::apply_membership(&snapshot);
    Ok(snapshot)
}

/// 进入会员页自动读取的兼容入口。
///
/// 与 Mac 一致，进入会员页实时读取权益且不触发 NowPay 强制对账，等同
/// [`refresh_membership_passive`]；会员页现已直接调用被动刷新命令，保留本命令
/// 给旧页面与旧私有组件兼容。
#[tauri::command]
async fn refresh_membership_if_due(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipSnapshot, String> {
    let membership = Arc::clone(&state.membership);
    let snapshot = run_membership(move || membership.refresh_if_due()).await?;
    button_profiles::apply_membership(&snapshot);
    Ok(snapshot)
}

/// 给邮箱发一封登录验证码（2026-10-15）。
#[tauri::command]
async fn start_membership_email_login(
    state: tauri::State<'_, AppState>,
    email: String,
) -> Result<EmailCodeDelivery, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.start_email_login(&email)).await
}

/// 提交验证码完成登录。
#[tauri::command]
async fn verify_membership_email_login(
    state: tauri::State<'_, AppState>,
    email: String,
    code: String,
) -> Result<MembershipSnapshot, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.verify_email_login(&email, &code)).await
}

/// 退出登录。只影响本机。
#[tauri::command]
async fn logout_membership(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipSnapshot, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.logout()).await
}

/// 兑换一枚兑换码。成功后重新读取签名权益。
///
/// 兑换在服务端完成；本命令只把码原样交给会员服务，不在前端做格式校验，
/// 以免客户端规则先于服务端拒绝一枚其实有效的码。
#[tauri::command]
async fn redeem_membership(
    state: tauri::State<'_, AppState>,
    code: String,
) -> Result<MembershipSnapshot, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.redeem(&code)).await
}

/// 读取会员页的商品与购买方案（2026-10-15）。
///
/// 未登录时返回公开预览，只能展示；登录后返回账号授权方案。
#[tauri::command]
async fn get_membership_catalog(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipCatalog, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.catalog()).await
}

/// 创建当前方案的订单。返回的收银台地址只能由
/// [`open_membership_checkout`] 打开，页面不接收也不传递 URL。
#[tauri::command]
async fn purchase_membership(
    state: tauri::State<'_, AppState>,
    product_id: String,
) -> Result<MembershipPurchase, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.purchase(&product_id)).await
}

/// 查询当前订单；付款确认后会同时刷新签名权益。
#[tauri::command]
async fn refresh_membership_purchase(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipPurchase, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.refresh_purchase()).await
}

/// 关闭当前订单展示；服务端订单不受影响。
#[tauri::command]
fn clear_membership_purchase(state: tauri::State<'_, AppState>) {
    state.membership.clear_purchase();
}

/// 创建（或复用）微信小程序支付交接；返回二维码与价格。
#[tauri::command]
async fn create_membership_payment_handoff(
    state: tauri::State<'_, AppState>,
    product_id: String,
) -> Result<MembershipPaymentHandoff, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.create_payment_handoff(&product_id)).await
}

/// 查询当前支付交接状态；成功后宿主已刷新签名权益。
#[tauri::command]
async fn refresh_membership_payment_handoff(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipPaymentHandoff, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.refresh_payment_handoff()).await
}

/// 当前支付交接；关闭弹窗后用来恢复「继续支付」。
#[tauri::command]
fn get_membership_payment_handoff(
    state: tauri::State<'_, AppState>,
) -> Option<MembershipPaymentHandoff> {
    state.membership.payment_handoff()
}

/// 当前构建是否连接 staging；页面据此显示「测试购买 · 不会扣款」。
#[tauri::command]
fn get_membership_environment(state: tauri::State<'_, AppState>) -> bool {
    state.membership.is_test_environment()
}

/// 让系统打开当前交接里的 weixin:// scheme。
///
/// scheme 来自宿主保存的服务端 handoff，页面不能注入任意 URL；这里仍只放行
/// `weixin://`，防止被篡改成文件或脚本协议。
#[tauri::command]
async fn open_membership_payment_scheme(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let scheme = state
        .membership
        .payment_handoff()
        .and_then(|handoff| handoff.open_scheme)
        .ok_or_else(|| "no_open_scheme".to_string())?;
    if !scheme.starts_with("weixin://") || scheme.len() > 2048 {
        return Err("invalid_handoff_scheme".to_string());
    }
    app.opener()
        .open_url(scheme, None::<&str>)
        .map_err(|_| "open_membership_scheme_failed".to_string())
}

/// 丢弃当前支付交接（退出登录、切换方案等）。
#[tauri::command]
fn clear_membership_payment_handoff(state: tauri::State<'_, AppState>) {
    state.membership.clear_payment_handoff();
}

/// 在服务端过期当前支付交接；重新生成或退出登录时使用。
#[tauri::command]
async fn expire_membership_payment_handoff(
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.expire_payment_handoff()).await
}

/// 创建（或复用）支付宝（NowPay）购买入口；返回二维码与价格。
#[tauri::command]
async fn create_membership_alipay_purchase(
    state: tauri::State<'_, AppState>,
    product_id: String,
) -> Result<MembershipAlipayPurchase, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.create_alipay_purchase(&product_id)).await
}

/// 查询当前支付宝入口状态；成功后宿主已刷新签名权益。
#[tauri::command]
async fn refresh_membership_alipay_purchase(
    state: tauri::State<'_, AppState>,
) -> Result<MembershipAlipayPurchase, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.refresh_alipay_purchase()).await
}

/// 当前支付宝入口；关闭弹窗后用来恢复「继续支付」。
#[tauri::command]
fn get_membership_alipay_purchase(
    state: tauri::State<'_, AppState>,
) -> Option<MembershipAlipayPurchase> {
    state.membership.alipay_purchase()
}

/// 在服务端过期当前支付宝入口；重新生成或退出登录时使用。
#[tauri::command]
async fn expire_membership_alipay_purchase(
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.expire_alipay_purchase()).await
}

/// 读取私有扩展的公开更新红点（推荐页红点）。会走网络，必须离开主线程。
/// 公开构建恒返回 `membership_unavailable`；私有实现负责域名回退、超时与解析。
#[tauri::command]
async fn fetch_supplemental_update_badge(
    state: tauri::State<'_, AppState>,
) -> Result<SupplementalUpdateBadge, String> {
    let membership = Arc::clone(&state.membership);
    run_membership(move || membership.fetch_supplemental_update_badge()).await
}

/// 打开当前订单的托管收银台。
///
/// URL 来自 Rust 侧保存的服务端返回值，页面无法注入。这里仍只放行 HTTPS，
/// 拒绝 `file:`、`javascript:` 之类的协议。
#[tauri::command]
async fn open_membership_checkout(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = state
        .membership
        .checkout_url()
        .ok_or_else(|| "no_active_order".to_string())?;
    if !url.starts_with("https://") || url.len() > 2048 {
        return Err("invalid_checkout_url".to_string());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| "open_checkout_failed".to_string())
}

/// 打开会员页底部的固定说明页（用户协议 / 隐私政策 / 退款政策）。
///
/// 与收银台同一条边界：页面只传一个枚举名，URL 由这里写死。这样既不用给
/// WebView 开任意 URL 的 opener 权限，也不存在页面注入外链的可能。
#[tauri::command]
async fn open_membership_link(app: tauri::AppHandle, link: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = match link.as_str() {
        // 与 Mac 最新版同源：固定说明页统一走 sayall.app，不再依赖 getsayall.com。
        "agreement" => "https://sayall.app/terms/",
        "privacy" => "https://sayall.app/privacy/",
        "refund" => "https://sayall.app/refund/",
        // 大版本说明有独立页面（与 Mac 的「大版本说明」同源）。
        "version" => "https://sayall.app/plus-version/",
        // 键位方案市场使用公开 GitHub 仓库，与 Mac 共用同一入口。
        "market" => "https://github.com/GetSayAll/sayall-market",
        _ => return Err("unknown_membership_link".to_string()),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| "open_membership_link_failed".to_string())
}

/// 打开服务端目录状态返回的停售/支持链接。
///
/// 只接受 HTTPS；页面不能传 `file:`、`javascript:` 等协议。长度上限与
/// checkout URL 一致，防止异常超长链接。
#[tauri::command]
async fn open_membership_external_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !url.starts_with("https://") || url.len() > 2048 {
        return Err("invalid_membership_url".to_string());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|_| "open_membership_link_failed".to_string())
}

/// 在阻塞线程池上执行一次会员操作。
///
/// 所有会走网络的操作都必须经这里：会员客户端是同步阻塞的，直接在命令线程
/// （同步命令就是主线程）上调用会冻结窗口。失败只回稳定错误码。
async fn run_membership<T, F>(operation: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, membership::MembershipError> + Send + 'static,
    T: Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(operation).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(error.encode()),
        Err(_) => Err("membership_task_failed".to_string()),
    }
}

/// 读取 Windows 系统强调色（设置 > 个性化 > 颜色）。前端用返回的 RGB 派生
/// `--accent*` 变量族，让选中态等 UI 跟随系统主题色而非硬编码品牌色。
/// 读取在一次性 STA 线程上进行（UISettings 要求 COM apartment）；失败返回
/// None，前端保留 styles.css 内置默认色，不阻塞启动。
#[tauri::command]
async fn get_system_accent_color() -> Option<accent::AccentColor> {
    let result = tauri::async_runtime::spawn_blocking(accent::read_system_accent_color).await;
    match result {
        Ok(color) => {
            sayall_windows::gatt_note(format!(
                "accent_color action=frontend_read phase=completed terminal_result={} reason={}",
                if color.is_some() { "passed" } else { "failed" },
                if color.is_some() {
                    "accent_read"
                } else {
                    "accent_unavailable"
                },
            ));
            color
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "accent_color action=frontend_read phase=completed terminal_result=failed error_domain=task error_code=join_failed retryable=true reason=blocking_task_panicked"
            ));
            let _ = error;
            None
        }
    }
}

/// 按键捕获监听状态：诊断上传用它跟踪 `permission/key_capture` 跳变。
/// 旧的逐键捕获开关退役后，`listener_active` 是唯一的等价事实来源。
fn capture_health() -> &'static str {
    if sayall_windows::key_gate::listener_active() {
        "active"
    } else {
        "inactive"
    }
}

#[tauri::command]
fn get_runtime_snapshot(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> RuntimeSnapshot {
    // 前端每秒轮询一次：这是"页面还活着"的唯一权威信号，
    // 也是界面提示（窗口标题）写出与恢复的判据。
    #[cfg(windows)]
    note_frontend_signal(&app);
    let app_version = app.package_info().version.to_string();
    let platform = state.platform.snapshot();
    // 只在私有传输层注入时收集可上传事件；公开构建是 no-op。
    state
        .diagnostic_upload
        .observe_runtime(&app_version, &platform, capture_health());
    RuntimeSnapshot {
        // 版本统一取 package_info（tauri.conf.json 的 version，与安装包/更新器
        // 比较同源）。此前用编译期 CARGO_PKG_VERSION（Cargo.toml），两者在
        // "--config 覆盖版本"的本地构建/预发布场景会漂移（2026-09-06 实证：
        // 安装 0.2.0 构建而关于页显示 0.1.0）。
        app_version,
        platform,
        phone_remote: state.phone_remote.snapshot(),
        #[cfg(windows)]
        phone_voice_broker_ready: sayall_windows::phone_hid::PhoneRelayHost::shared()
            .is_some_and(|host| host.ready()),
        #[cfg(not(windows))]
        phone_voice_broker_ready: false,
    }
}

#[tauri::command]
fn get_phone_remote_snapshot(state: tauri::State<'_, AppState>) -> remote::PhoneRemoteSnapshot {
    // 连接页在等待/确认连接时以更高频率调用：只读手机通道，不扫描音频端点、
    // BLE 与统计快照，避免把「等待手机 → 已连接」压在 1 秒全局轮询后面。
    state.phone_remote.snapshot()
}

#[tauri::command]
fn start_phone_remote_ios(
    state: tauri::State<'_, AppState>,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.start_ios()
}

#[tauri::command]
fn stop_phone_remote_ios(
    state: tauri::State<'_, AppState>,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.stop_ios()
}

#[tauri::command]
fn set_phone_remote_button_titles(
    state: tauri::State<'_, AppState>,
    titles: std::collections::BTreeMap<String, String>,
) {
    state.phone_remote.set_button_titles(titles);
}

#[tauri::command]
fn approve_phone_remote(
    state: tauri::State<'_, AppState>,
    request_id: String,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.approve(&request_id)
}

#[tauri::command]
fn deny_phone_remote(
    state: tauri::State<'_, AppState>,
    request_id: String,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.deny(&request_id)
}

#[tauri::command]
fn clear_phone_remote_trusted_devices(
    state: tauri::State<'_, AppState>,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.clear_trusted_devices()
}

#[tauri::command]
fn start_phone_remote_web(
    state: tauri::State<'_, AppState>,
    source: Option<String>,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state
        .phone_remote
        .start_web_with_source(source.as_deref().unwrap_or("manual"))
}

#[tauri::command]
fn stop_phone_remote_web(
    state: tauri::State<'_, AppState>,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.stop_web()
}

#[tauri::command]
fn record_diagnostic_summary_copied() {
    sayall_windows::gatt_note(
        "settings_diagnostics action=copy_summary phase=completed result=passed".to_owned(),
    );
}

#[tauri::command]
async fn get_diagnostic_report(app: tauri::AppHandle) -> DiagnosticReport {
    // 参数只留 `AppHandle`（owned）：Tauri 的 async 命令若含引用参数必须返回
    // `Result`，而这份报告的 IPC 形状要保持"直接是报告对象"（前端 `invoke<T>`）。
    let (platform, send_input, settings) = {
        let state = app.state::<AppState>();
        (
            state.platform.snapshot(),
            state.platform.send_input_snapshot(),
            state.settings.clone(),
        )
    };
    let app_version = app.package_info().version.to_string();
    // 输入法状态是实时读回（TSF 查询有界但最坏 500ms）：整份报告放阻塞线程池，
    // 不占主线程（Tauri 的同步命令跑在主线程）。
    let platform_for_task = platform.clone();
    let send_input_for_task = send_input.clone();
    let app_version_for_task = app_version.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        let tool = load_voice_input_tool(&settings);
        DiagnosticReport::capture(
            &app_version_for_task,
            &platform_for_task,
            &send_input_for_task,
            tool,
        )
    })
    .await
    {
        Ok(report) => report,
        // 任务失败（线程池/panic）不能吞掉整份诊断：退回"输入法不可用"的一次采集。
        Err(_) => DiagnosticReport::capture(&app_version, &platform, &send_input, None),
    }
}

#[tauri::command]
fn get_diagnostic_upload_state(state: tauri::State<'_, AppState>) -> DiagnosticUploadState {
    state.diagnostic_upload.state()
}

/// 用户主动发送诊断事件。阻塞的 HTTP 提交放线程池，不占窗口线程。
/// 失败只回稳定错误码；事件保留，可再次尝试。
#[tauri::command]
async fn send_diagnostic_logs(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let service = Arc::clone(&state.diagnostic_upload);
    match tauri::async_runtime::spawn_blocking(move || {
        service.send().map_err(|error| error.code().to_owned())
    })
    .await
    {
        Ok(result) => result,
        Err(_) => Err("upload_failed".to_owned()),
    }
}

/// 在系统文件资源管理器里打开诊断日志目录（关于页"打开日志目录"入口）。
///
/// 路径来自日志初始化的**实际**落盘路径，不接受前端传入：否则等于把"用
/// ShellExecuteW 打开任意路径"的能力交给 WebView，与本仓库 capabilities 的
/// 最小权限设计（opener 只放行 VB-CABLE 官网、产品官网与源码仓库三个固定
/// URL，见 capabilities/default.json）直接冲突。
///
/// 目录不存在时先创建：日志初始化理论上已建好父目录（`create_dir_all`），
/// 但 `SAYALL_GATT_LOG` 覆盖或初始化失败的场景下可能缺失，而资源管理器对
/// 不存在的目录只会弹一个误导性的"找不到"对话框。
///
/// 日志只记结果，**绝不记路径**（隐私规则：日志内容不得含用户路径）。
#[tauri::command]
fn open_log_directory() -> Result<String, String> {
    let directory = sayall_windows::diagnostic_log_directory()
        .ok_or_else(|| "诊断日志目录尚未就绪".to_owned())?;
    std::fs::create_dir_all(&directory).map_err(|error| format!("创建日志目录失败：{error}"))?;
    match sayall_windows::app_launcher::open_directory(&directory) {
        Ok(()) => {
            sayall_windows::gatt_note(
                "about feature=open_log_directory action=open phase=completed terminal_result=passed reason=explorer_launch_requested"
                    .to_owned(),
            );
            Ok(directory.display().to_string())
        }
        Err(error) => {
            sayall_windows::gatt_note(
                "about feature=open_log_directory action=open phase=completed terminal_result=failed error_domain=shell error_code=open_failed retryable=true reason=explorer_launch_failed"
                    .to_owned(),
            );
            Err(format!("无法打开日志目录：{error}"))
        }
    }
}

/// 一键导出诊断包（设置页「导出诊断包」入口）。
///
/// 收集最近几份应用诊断日志、服务侧日志白名单与服务状态文本，打包到桌面
/// zip 后打开所在目录；日志仍只留在本机，用户自行把文件发给支持人员。
/// 日志只记计数与结果，**绝不记路径**（隐私规则：日志内容不得含用户路径）。
#[tauri::command]
async fn export_diagnostic_bundle(
) -> Result<sayall_windows::diagnostic_bundle::DiagnosticBundleOutcome, String> {
    match sayall_windows::diagnostic_bundle::export_diagnostic_bundle() {
        Ok(outcome) => {
            sayall_windows::gatt_note(format!(
                "about feature=export_diagnostic_bundle action=export phase=completed terminal_result=passed app_logs={} service_logs={} bytes={}",
                outcome.app_log_count, outcome.service_log_count, outcome.total_bytes
            ));
            if let Some(parent) = std::path::Path::new(&outcome.zip_path).parent() {
                let _ = sayall_windows::app_launcher::open_directory(parent);
            }
            Ok(outcome)
        }
        Err(error) => {
            sayall_windows::gatt_note(
                "about feature=export_diagnostic_bundle action=export phase=completed terminal_result=failed error_domain=diagnostic_bundle retryable=true reason=export_failed"
                    .to_owned(),
            );
            Err(error)
        }
    }
}

/// 向导入口用到的固定 Windows 设置页（2026-10-04，设计稿 §4.2）。
///
/// URI 全部在本仓库代码里固定映射；前端只能传枚举值，不接受任意 URI。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum WindowsSettingsSection {
    Bluetooth,
    Sound,
    Microphone,
}

fn windows_settings_uri(section: WindowsSettingsSection) -> &'static str {
    match section {
        WindowsSettingsSection::Bluetooth => "ms-settings:bluetooth",
        WindowsSettingsSection::Sound => "ms-settings:sound",
        WindowsSettingsSection::Microphone => "ms-settings:privacy-microphone",
    }
}

fn windows_settings_section_name(section: WindowsSettingsSection) -> &'static str {
    match section {
        WindowsSettingsSection::Bluetooth => "bluetooth",
        WindowsSettingsSection::Sound => "sound",
        WindowsSettingsSection::Microphone => "microphone",
    }
}

/// 打开固定的 Windows 设置页（向导第①/②步的「打开蓝牙设置」等入口）。
#[tauri::command]
fn open_windows_settings(section: WindowsSettingsSection) -> Result<(), String> {
    let name = windows_settings_section_name(section);
    match sayall_windows::app_launcher::open_uri(windows_settings_uri(section)) {
        Ok(()) => {
            sayall_windows::gatt_note(format!(
                "system_settings action=open phase=completed terminal_result=passed section={name}"
            ));
            Ok(())
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "system_settings action=open phase=completed terminal_result=failed section={name} error_domain=shell error_code=open_failed retryable=true"
            ));
            Err(format!("无法打开系统设置：{error}"))
        }
    }
}

#[cfg(test)]
mod windows_settings_tests {
    use super::*;

    #[test]
    fn maps_sections_to_fixed_ms_settings_uris() {
        assert_eq!(
            windows_settings_uri(WindowsSettingsSection::Bluetooth),
            "ms-settings:bluetooth"
        );
        assert_eq!(
            windows_settings_uri(WindowsSettingsSection::Sound),
            "ms-settings:sound"
        );
        assert_eq!(
            windows_settings_uri(WindowsSettingsSection::Microphone),
            "ms-settings:privacy-microphone"
        );
    }

    #[test]
    fn deserializes_only_known_sections() {
        let bluetooth: WindowsSettingsSection = serde_json::from_str("\"bluetooth\"").unwrap();
        assert_eq!(bluetooth, WindowsSettingsSection::Bluetooth);
        assert!(serde_json::from_str::<WindowsSettingsSection>("\"camera\"").is_err());
    }
}

/// Ctrl+W：关闭主窗口——与点标题栏"X"走同一动作，`window.hide()` 后由托盘驻留。
///
/// 为什么前端不直接调 `@tauri-apps/api` 的 `getCurrentWindow().close()`：那条路径
/// 在 Windows 上究竟会触发 `CloseRequested`（走到本文件 `on_window_event` 的
/// `prevent_close` + hide，即隐藏到托盘）还是直接销毁窗口，取决于 tao 的平台实现
/// 细节，跨版本可能静默改变语义；而本应用的窗口语义要求"关闭"恒等于托盘驻留、
/// 不动 BLE/语音链路。这里显式调 `window.hide()`，动作与"X"的收尾是同一行代码。
///
/// 日志只落结果、可见性与耗时，不含窗口标题或任何用户信息。
#[tauri::command]
fn hide_main_window(app: tauri::AppHandle) -> Result<(), String> {
    hide_main_window_with_source(app, "ctrl_w")
}

/// 自定义标题栏关闭按钮：与 Ctrl+W 同一隐藏动作，仅日志来源不同。
#[tauri::command]
fn hide_main_window_from_title_bar(app: tauri::AppHandle) -> Result<(), String> {
    hide_main_window_with_source(app, "titlebar")
}

fn hide_main_window_with_source(app: tauri::AppHandle, source: &str) -> Result<(), String> {
    let started = std::time::Instant::now();
    let Some(window) = main_window(&app) else {
        sayall_windows::gatt_note(format!(
            "window_close action=hide_to_tray source={source} phase=completed terminal_result=failed error_domain=window error_code=not_found retryable=true reason=main_window_missing"
        ));
        return Err("主窗口不存在".to_owned());
    };
    // `hide()` 的返回值只说明"消息已投递"，不代表窗口真的隐藏了（见
    // `on_window_event` 的同款注释）：同时记录前后 tao 报告的可见性，
    // `visible_after=true` 即为"按了却没藏起来"的直接否证证据。
    let visible_before = window.is_visible().unwrap_or(true);
    let result = window.hide().map_err(|error| error.to_string());
    let visible_after = window.is_visible().unwrap_or(true);
    sayall_windows::gatt_note(format!(
        "window_close action=hide_to_tray source={source} phase=completed terminal_result={} visible_before={visible_before} visible_after={visible_after} elapsed_ms={}",
        if result.is_ok() { "passed" } else { "failed" },
        started.elapsed().as_millis()
    ));
    if main_window_hidden(&app) {
        MINIMIZE_TRANSITION.clear();
        suspend_hidden_webviews(&app, "hide_to_tray");
    }
    result
}

/// 挂起主窗口、推荐页和已隐藏的常用语面板。面板自身可见时由
/// `suspend_if_hidden` 跳过，因此隐藏到托盘和最小化都可以安全复用。
#[cfg(windows)]
fn suspend_hidden_webviews(app: &tauri::AppHandle, reason: &'static str) {
    if let Some(webview) = main_webview(app) {
        webview_memory::suspend(&webview, "main", reason, true);
    }
    recommendations::suspend_for_parent_hidden(app, reason);
    common_phrase_panel::suspend_if_hidden(app, reason);
}

/// 主窗口是否「真正」不可见（Win32 状态，不采信 tao 的缓存）。
///
/// `window.hide()` 的返回值只表示消息已投递；`is_visible()` 缓存也可能与实际
/// Win32 状态漂移（本文件多处注释记录过）。挂起要求 controller 不可见，否则
/// `TrySuspend` 会失败，严重时会把仍可见的页面挂成空白，因此这里读真实状态。
#[cfg(windows)]
pub(crate) fn main_window_hidden(app: &tauri::AppHandle) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;

    let Some(window) = main_window(app) else {
        return false;
    };
    match window.hwnd() {
        // Tauri 自带的是 windows 0.61 的 HWND（tao 依赖），本 crate 用 0.62；
        // 跨版本只传裸句柄值（与 show_main_window 相同做法）。
        Ok(hwnd) => !unsafe { IsWindowVisible(HWND(hwnd.0 as *mut core::ffi::c_void)) }.as_bool(),
        Err(_) => !window.is_visible().unwrap_or(true),
    }
}

/// 恢复因隐藏/最小化而挂起的 WebView；推荐页只在自身仍处于可见状态时恢复，
/// 否则会把子 WebView 盖到当前页面上。
#[cfg(windows)]
fn resume_webviews_after_show(app: &tauri::AppHandle, reason: &'static str) {
    if let Some(webview) = main_webview(app) {
        webview_memory::resume(&webview, "main", reason, true);
    }
    recommendations::resume_if_active(app, reason);
}

#[cfg(windows)]
static MINIMIZE_TRANSITION: webview_memory::MinimizeTransition =
    webview_memory::MinimizeTransition::new();

/// 设置页「应用图标」的当前选择（默认内置应用图标）。
#[tauri::command]
fn get_app_icon(state: tauri::State<'_, AppState>) -> Result<AppIconIdentifier, String> {
    state.settings.load().map(|settings| settings.app_icon)
}

/// 切换应用图标：先落盘，再应用到主窗口（任务栏 / Alt-Tab）与托盘图标；
/// 认不出的 ID 与资产缺失都在应用层回落 `standard` 并落日志。
#[tauri::command]
fn set_app_icon(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    identifier: AppIconIdentifier,
) -> Result<AppIconIdentifier, String> {
    state.settings.save_app_icon(identifier)?;
    let applied = app_icon::apply(&app, identifier);
    Ok(applied)
}

/// 扫描失败只记稳定错误分类，不写 Windows 错误原文（可能含设备/系统细节）。
fn scan_error_code(error: &sayall_windows::PlatformError) -> &'static str {
    match error {
        sayall_windows::PlatformError::UnsupportedPlatform => "unsupported_platform",
        sayall_windows::PlatformError::WindowsApi(_) => "windows_api",
        sayall_windows::PlatformError::WorkerUnavailable => "worker_unavailable",
        sayall_windows::PlatformError::OperationTimedOut => "operation_timed_out",
        _ => "platform",
    }
}

#[tauri::command]
async fn scan_paired_remotes(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<PairedRemote>, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note("ble_scan phase=requested".to_owned());
    let platform = Arc::clone(&state.platform);
    match tauri::async_runtime::spawn_blocking(move || platform.scan_paired_remotes()).await {
        Ok(Ok(remotes)) => {
            sayall_windows::gatt_note(format!(
                "ble_scan phase=completed terminal_result=passed found_count={} elapsed_ms={}",
                remotes.len(),
                started.elapsed().as_millis()
            ));
            Ok(remotes)
        }
        Ok(Err(error)) => {
            sayall_windows::gatt_note(format!(
                "ble_scan phase=completed terminal_result=failed error_domain=platform error_code={} retryable=true elapsed_ms={}",
                scan_error_code(&error),
                started.elapsed().as_millis()
            ));
            Err(error.to_string())
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "ble_scan phase=completed terminal_result=failed error_domain=task error_code=join_failed retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Err(format!("扫描任务失败：{error}"))
        }
    }
}

#[tauri::command]
async fn get_connection_snapshot(
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.connection_snapshot())
        .await
        .map_err(|error| format!("读取连接状态失败：{error}"))
}

/// 多遥控器（2026-12-24）：所有已记住/已连接设备的快照（界面多设备卡片）。
#[tauri::command]
async fn get_remote_devices_snapshot(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<RemoteDeviceSnapshot>, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.remote_device_snapshots())
        .await
        .map_err(|error| format!("读取遥控器设备列表失败：{error}"))
}

/// 多遥控器（2026-12-24）：断开指定设备（其他设备不受影响）。
#[tauri::command]
async fn disconnect_remote_device(
    device_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.disconnect_remote_device(device_id))
        .await
        .map_err(|error| format!("断开任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

/// 多遥控器：移除设备（停 worker、清本地映射与身份缓存）。
#[tauri::command]
async fn remove_remote_device(
    device_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    let mutation = Arc::clone(&state.remote_device_mutation);
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = {
            let _guard = mutation
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let snapshot = platform
                .forget_remote_device(device_id.clone())
                .map_err(sayall_windows::PlatformError::into_public)
                .map_err(|error| error.to_string())?;
            if let Err(error) = settings.forget_remote_device(&device_id) {
                sayall_windows::gatt_note(format!(
                    "settings feature=application action=forget_remote phase=completed terminal_result=failed reason={error} retryable=true"
                ));
            }
            snapshot
        };
        sayall_windows::button_profiles::refresh_button_profile_overlay();
        Ok::<ConnectionSnapshot, String>(snapshot)
    })
    .await
    .map_err(|error| format!("移除遥控器任务失败：{error}"))?
}

/// 多遥控器（2026-12-24）：切换当前活动设备（连接页点卡片 / 按键页设备切换条）。
#[tauri::command]
async fn set_active_remote_device(
    device_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = platform
            .set_active_remote_device(device_id.clone())
            .map_err(sayall_windows::PlatformError::into_public)
            .map_err(|error| error.to_string())?;
        sayall_windows::button_profiles::refresh_button_profile_overlay();
        if let Err(error) = settings.save_active_remote_id_if_remembered(device_id) {
            sayall_windows::gatt_note(format!(
                "settings feature=application action=save_active_remote phase=completed terminal_result=failed reason={error} retryable=true"
            ));
        }
        Ok::<ConnectionSnapshot, String>(snapshot)
    })
    .await
    .map_err(|error| format!("切换当前设备任务失败：{error}"))?
}

#[tauri::command]
async fn connect_remote(
    device_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // 记住设备只在连接验证通过（ATVV Ready）后由活动同步线程落盘；
        // 连接失败/未就绪不得留下幽灵设备进入自动重连。
        // 多遥控器（2026-12-24）：连接时确保该设备有按设备映射（首支沿用现有
        // 配置，新设备默认映射——对齐 Mac），并热更新到引擎。
        if let Err(error) = settings.ensure_remote_mapping_for_device(&device_id) {
            eprintln!("准备按设备按键映射失败：{error}");
        }
        if let Ok(device_mappings) = settings.load_remote_button_mappings() {
            platform.set_device_mappings(device_mappings);
        }
        let snapshot = platform
            .connect_remote(device_id)
            // 跨到前端的错误统一归并回公开的 `Gatt(String)` 形状（2026-09-22）：
            // 内部细分变体只服务结构化日志与文案分流，前端契约保持不变。
            .map_err(sayall_windows::PlatformError::into_public)
            .map_err(|error| error.to_string())?;
        sayall_windows::button_profiles::refresh_button_profile_overlay();
        Ok::<ConnectionSnapshot, String>(snapshot)
    })
    .await
    .map_err(|error| format!("连接任务失败：{error}"))?
}

#[tauri::command]
async fn disconnect_remote(
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.disconnect_remote())
        .await
        .map_err(|error| format!("断开任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn list_audio_endpoints(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<AudioEndpoint>, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.list_audio_endpoints())
        .await
        .map_err(|error| format!("枚举音频端点任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn get_audio_snapshot(state: tauri::State<'_, AppState>) -> Result<AudioSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.audio_snapshot())
        .await
        .map_err(|error| format!("读取音频状态失败：{error}"))
}

#[tauri::command]
async fn select_audio_endpoint(
    endpoint_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<AudioSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = platform
            .select_audio_endpoint(endpoint_id)
            .map_err(|error| error.to_string())?;
        let (Some(id), Some(name)) = (
            snapshot.selected_endpoint_id.clone(),
            snapshot.selected_endpoint_name.clone(),
        ) else {
            return Err("WASAPI 已初始化，但未返回所选端点身份".to_owned());
        };
        settings.save_audio_endpoint(id, name)?;
        Ok(snapshot)
    })
    .await
    .map_err(|error| format!("选择音频端点任务失败：{error}"))?
}

#[tauri::command]
async fn get_raw_input_snapshot(
    state: tauri::State<'_, AppState>,
) -> Result<RawInputSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.raw_input_snapshot())
        .await
        .map_err(|error| format!("读取 Raw Input 状态失败：{error}"))
}

/// Phase 3：三键 ETW 生产门控状态（向导/诊断读取；**不暴露**意图开关本身）。
///
/// `gateReason`：`env_gate`（门禁环境变量在场，覆盖生产门控）> `open`；
/// 其余为缺失原因（`not_requested` / `authorization_required` /
/// `registry_not_configured`）。注册表读取只做只读探测。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Rc003EtwStatus {
    requested: bool,
    authorized: bool,
    registry_configured: bool,
    gate_reason: &'static str,
    production_started: bool,
    /// 安装器刚写入 BthPort 配置、尚未重启：按键要等重启后才生效。
    reboot_required: bool,
}

#[tauri::command]
async fn get_rc003_etw_status(state: tauri::State<'_, AppState>) -> Result<Rc003EtwStatus, String> {
    let settings = state
        .settings
        .load()
        .map_err(|error| format!("读取三键 ETW 状态失败：{error}"))?;
    let env_gate = matches!(
        std::env::var(sayall_windows::rc003_etw_pipeline::ENV_GATE)
            .ok()
            .as_deref(),
        Some("1") | Some("service")
    );
    let registry_configured = sayall_windows::bthport_etw::read_registry_state().configured();
    let inputs = sayall_windows::rc003_etw_pipeline::EtwProductionInputs {
        // 2026-12-05 产品决定：三键安装即默认开启（与「全按键支持」开关解耦）；
        // 安装器已写入 BthPort 配置，注册表就绪即视为已有授权（安装授权）。
        enabled: settings.rc003_three_key_enabled,
        authorized: settings.rc003_etw_config_authorized || registry_configured,
        registry_configured,
    };
    let gate_reason = if env_gate {
        "env_gate"
    } else {
        inputs.gate_reason().unwrap_or("open")
    };
    Ok(Rc003EtwStatus {
        requested: inputs.enabled,
        authorized: inputs.authorized,
        registry_configured: inputs.registry_configured,
        gate_reason,
        production_started: state.platform.rc003_etw_production_started(),
        reboot_required: sayall_windows::bthport_etw::etw_reboot_pending_with_evidence(
            state.platform.bthport_sensitive_reports_observed(),
        ),
    })
}

/// 首次设置/升级后的联合准备状态：一次重启是否同时覆盖语音设备和遥控器按键。
///
/// - `reboot_required`：安装器刚写了 BthPort 配置，尚未重启；
/// - `vb_cable_service_installed`：VB-CABLE 驱动已装（服务键存在），端点可能
///   还要等重启才出现；
/// - `vb_cable_endpoint_present`：系统里已经有带「推荐」条件的 CABLE 渲染端，
///   语音链路当下可用（音频枚举失败按 false 处理，不影响重启提示）；
/// - `vb_cable_install_before_boot`：VB-CABLE 服务键在本次开机前就已写好，且本次
///   开机是完整启动——装好后已经重启过。端点仍没有时说明驱动没起来，向导给重装
///   指引而不是再叫用户重启（2026-12-28）。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SetupRequirements {
    reboot_required: bool,
    vb_cable_service_installed: bool,
    vb_cable_endpoint_present: bool,
    vb_cable_install_before_boot: bool,
    /// 2026-12-19：安装器状态显示按键/语音后台部署失败或未运行，需要应用内修复。
    phone_service_repair_required: bool,
}

#[tauri::command]
async fn get_setup_requirements(
    state: tauri::State<'_, AppState>,
) -> Result<SetupRequirements, String> {
    let platform = Arc::clone(&state.platform);
    // 音频枚举失败（或工作线程异常）只按“端点未出现”处理：不能让语音侧故障
    // 把“按键待重启”这个关键提示一起吞掉。
    let vb_cable_endpoint_present =
        tauri::async_runtime::spawn_blocking(move || platform.list_audio_endpoints())
            .await
            .ok()
            .and_then(|result| result.ok())
            .is_some_and(|list| {
                list.iter().any(|endpoint| {
                    sayall_windows::is_recommended_voice_endpoint_name(&endpoint.name)
                })
            });
    // 活性取一次，判定与日志用同一份值：两次读取之间管线可能刚好收到报告，
    // 会出现“待重启=true 但已观测到报告”的矛盾日志，排查时误导。
    let key_reports_observed = state.platform.bthport_sensitive_reports_observed();
    let phone_service_status = sayall_windows::phone_service::read_status();
    #[cfg(windows)]
    let phone_service_broker_ready =
        sayall_windows::phone_hid::PhoneRelayHost::shared().is_some_and(|host| host.ready());
    #[cfg(not(windows))]
    let phone_service_broker_ready = false;
    let phone_service_repair_required =
        phone_service_status.repair_required() && !phone_service_broker_ready;
    let vb_cable_service_installed = sayall_windows::vb_cable::service_installed();
    let vb_cable_install_before_boot =
        vb_cable_service_installed && sayall_windows::vb_cable::installed_before_current_boot();
    let requirements = SetupRequirements {
        // 安装器标记 + 活性证据：本开机内已收到完整键盘报告时，重写相同配置
        // 值并无需重启，不再提示（2026-12-14 误报修复）。
        reboot_required: sayall_windows::bthport_etw::etw_reboot_pending_with_evidence(
            key_reports_observed,
        ),
        vb_cable_service_installed,
        vb_cable_endpoint_present,
        vb_cable_install_before_boot,
        phone_service_repair_required,
    };
    sayall_windows::gatt_note(format!(
        "setup action=requirements phase=completed reboot_required={} vb_cable_service={} vb_cable_endpoint={} vb_cable_install_before_boot={} key_reports_observed={} phone_service_setup={} phone_service_state={} phone_service_repair={}",
        requirements.reboot_required,
        requirements.vb_cable_service_installed,
        requirements.vb_cable_endpoint_present,
        requirements.vb_cable_install_before_boot,
        key_reports_observed,
        phone_service_status.setup.label(),
        phone_service_status.service.label(),
        requirements.phone_service_repair_required,
    ));
    Ok(requirements)
}

/// 应用内「修复按键和语音」：提权运行安装目录里随包的部署脚本并回写状态文件。
#[tauri::command]
async fn repair_phone_service(
) -> Result<sayall_windows::phone_service::PhoneServiceRepairResult, String> {
    tauri::async_runtime::spawn_blocking(sayall_windows::phone_service::repair_from_running_app)
        .await
        .map_err(|_| "repair_task_failed".to_owned())?
        .map_err(|error| error.code().to_owned())
}

/// 仅探测 VB-CABLE 服务键（连接页用；不枚举音频端点）。
#[tauri::command]
fn get_vb_cable_service_installed() -> bool {
    sayall_windows::vb_cable::service_installed()
}

/// 同步/后台步骤（例如导入配置后重新应用映射）可能短暂抢走前台焦点，
/// 窗口随即消失时焦点落在「无」上，用户感觉"程序没反应了"。
/// 延迟把焦点还给主窗口即可；延迟是留给可能的外部动作收尾的廉价保险。
fn refocus_main_window_soon(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(900));
        if let Some(window) = main_window(&app) {
            let _ = window.set_focus();
        }
    });
}

/// 启动时是否显示主面板（纯判定，单测覆盖）。
///
/// 对齐 Mac `OnboardingLaunchPolicy.shouldShowMainWindow`：
/// `!isComplete || completedUpdate || openMainWindowAtLaunch`。
/// - 未完成首次设置必须显示，否则用户没有入口完成向导；
/// - 本次启动前刚完成更新必须显示（Mac：更新完成后仍会显示主面板）；
/// - 其余情况由「启动时自动打开主面板」决定（默认开启）。
///
/// 关闭该开关后，普通启动（含手动双击快捷方式）只驻留托盘；托盘左键 /
/// 托盘菜单「显示主界面」以及再次启动应用都会把主面板显示出来。
fn should_show_main_window_on_startup(
    onboarding_active: bool,
    completed_update: bool,
    open_window_at_launch: bool,
) -> bool {
    onboarding_active || completed_update || open_window_at_launch
}

/// 隐藏（非最小化）窗口也要走 Win32 `SW_RESTORE` 兜底：`window.show()` 只在
/// tao 缓存可见性有差异时动作；窗口被外部隐藏时缓存仍可能报「可见」，这个调用
/// 便成为空操作（2026-11-26 现场：托盘点击与二次启动均 `reason=still_hidden`，
/// `ShowWindow(SW_RESTORE)` 立即恢复）。
#[cfg(windows)]
fn needs_win32_restore_after_show(iconic: bool, visible: bool) -> bool {
    iconic || !visible
}

/// 把主窗口从「最小化 / 收进托盘」恢复到可见并尝试置前（2026-10-03 用户报障：
/// 「主窗口最小化到任务栏后，点击托盘图标或者双击快捷键（快捷方式）无法打开」）。
/// 托盘点击 / 托盘菜单 / 第二个实例的显示请求共用这一个入口。
///
/// 为什么不能只调 `show()` + `set_focus()`（tao 0.35.3 源码 + 本机最小实验）：
/// - `show()` 只改 tao 的可见性 flag，且仅在 flag 有差异时才动 Win32
///   （`window_state.rs` 的 `apply_diff` 在 diff 为空时直接返回）；最小化窗口
///   仍处于「可见」状态、没有 diff，因此这个调用是空操作；
/// - `set_focus()` 要求缓存 `!MINIMIZED`（`window.rs::set_focus` 只在
///   `is_visible && !is_minimized` 时置前），最小化时被整个跳过。
///   于是「最小化后点托盘」整条链没有任何一次调用真正到达 Win32。
/// 恢复最小化必须走 `unminimize()`（tao → `ShowWindow(SW_RESTORE)`）；本机实测
/// `SW_SHOW` 不能恢复最小化窗口（iconic 保持 true），`SW_RESTORE` 可以。
///
/// `trigger` 只用于日志（tray_click / tray_menu / second_instance）。结束时用
/// Win32 读回真实状态落日志：后台线程调用时 unminimize/show 的消息要经事件
/// 循环落地，读回给 6 × 100 ms 有界复核（已就绪时首轮直接返回，不等待）。
/// 前台是否抢到单独记 `foreground_after`（tao 的 set_focus 已含 Alt 边沿解锁
/// 重试），它不影响可见性判定。
#[cfg(windows)]
fn show_main_window(app: &tauri::AppHandle, trigger: &str) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, IsWindowVisible, ShowWindow, SW_RESTORE,
    };

    let Some(window) = main_window(app) else {
        sayall_windows::gatt_note(format!(
            "app_lifecycle event=show_main_window trigger={trigger} phase=completed terminal_result=failed reason=window_missing retryable=false"
        ));
        return;
    };
    // Tauri 自带的是 windows 0.61 的 HWND（tao 依赖），本 crate 用 0.62；
    // 跨版本只传裸句柄值（与 `app_icon::window_icons` 相同做法）。
    let hwnd = window
        .hwnd()
        .ok()
        .map(|hwnd| HWND(hwnd.0 as *mut core::ffi::c_void));
    let minimized_before = window.is_minimized().unwrap_or(false);
    let iconic_before = hwnd.map(|hwnd| unsafe { IsIconic(hwnd).as_bool() });
    let visible_before = hwnd.map(|hwnd| unsafe { IsWindowVisible(hwnd).as_bool() });

    if minimized_before || iconic_before == Some(true) {
        let _ = window.unminimize();
    }
    // tao 只在 flag 有差异时动作：缓存与实际漂移（缓存报"未最小化"、实际仍
    // iconic）时上一步是空操作，这里按 Win32 真实状态补一次恢复。
    if let Some(hwnd) = hwnd {
        if unsafe { IsIconic(hwnd).as_bool() } {
            unsafe {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
        }
    }
    // 小屏工作区装不下设计窗口时，最大化后再显示；否则底部的向导动作行会
    // 落到屏幕外。仿真构建不做这个动作，保持 CI 的固定窗口尺寸。
    #[cfg(not(feature = "runtime-simulation"))]
    let _ = maximize_main_window_if_work_area_is_small(app, &window, trigger);
    let show_result = window.show();
    // tao 的 show() 只在缓存可见性有差异时动作；窗口被外部隐藏时缓存可能仍是
    // 「可见」，show() 变成空操作。按 Win32 真实状态补一次 SW_RESTORE
    // （2026-11-26 现场：托盘点击/二次启动均报 still_hidden，SW_RESTORE 立即恢复）。
    let mut win32_restore = "not_needed";
    if let Some(hwnd) = hwnd {
        let iconic_after_show = unsafe { IsIconic(hwnd).as_bool() };
        let visible_after_show = unsafe { IsWindowVisible(hwnd).as_bool() };
        if needs_win32_restore_after_show(iconic_after_show, visible_after_show) {
            // ShowWindow 的返回值表示「调用前是否可见」，隐藏窗口必然返回 false，
            // 不能当成功判据；是否恢复由下面的 Win32 visible_after 决定。
            let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
            win32_restore = "attempted";
        }
    }
    // 窗口重新可见后恢复隐藏期间挂起的 WebView（托盘/最小化两条路径都会到这里）。
    MINIMIZE_TRANSITION.clear();
    resume_webviews_after_show(app, "show_main_window");
    let _ = window.set_focus();

    // 有界复核：读回 Win32 真实状态（恢复可见是功能判据；前台只是诊断字段）。
    // 前台切换可能异步完成（app_launcher 的同款已知现象）：窗口已恢复可见后，
    // 再给前台最多约 2 × 100 ms 的观察窗口；前台一直没来也照常结束，不阻塞。
    let mut iconic_after = None;
    let mut visible_after = None;
    let mut foreground_after = None;
    if let Some(hwnd) = hwnd {
        for attempt in 0..6u8 {
            iconic_after = Some(unsafe { IsIconic(hwnd).as_bool() });
            visible_after = Some(unsafe { IsWindowVisible(hwnd).as_bool() });
            foreground_after = Some(unsafe { GetForegroundWindow() == hwnd });
            let restored = iconic_after == Some(false) && visible_after == Some(true);
            if restored && (foreground_after == Some(true) || attempt >= 2) {
                break;
            }
            if attempt < 5 {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    } else {
        iconic_after = Some(window.is_minimized().unwrap_or(false));
        visible_after = Some(window.is_visible().unwrap_or(true));
    }

    let minimized_after = iconic_after.unwrap_or(minimized_before);
    let visible_after_value = visible_after.unwrap_or(!minimized_after);
    let (terminal_result, reason) = if minimized_after {
        ("failed", "still_minimized")
    } else if !visible_after_value {
        ("failed", "still_hidden")
    } else {
        ("passed", "none")
    };
    let flag = |value: Option<bool>| match value {
        Some(true) => "true",
        Some(false) => "false",
        None => "unknown",
    };
    sayall_windows::gatt_note(format!(
        "app_lifecycle event=show_main_window trigger={trigger} phase=completed terminal_result={terminal_result} reason={reason} minimized_before={minimized_before} iconic_before={} visible_before={} iconic_after={} visible_after={} foreground_after={} show_ok={} win32_restore={}",
        flag(iconic_before),
        flag(visible_before),
        flag(iconic_after),
        flag(visible_after),
        flag(foreground_after),
        show_result.is_ok(),
        win32_restore,
    ));
    if terminal_result != "passed" {
        // 显示失败（仍隐藏/仍最小化）：撤回之前为显示做的恢复，避免挂起的
        // WebView 在用户看不到窗口时继续占用内存。
        suspend_hidden_webviews(app, "show_failed");
    }
}

/// 工作区小于设计窗口（1066.67×800 逻辑像素）时最大化。只在“即将显示窗口”
/// 的路径调用：`maximize()` 可能让隐藏窗口变为可见，不能放在 `setup` 无条件执行。
#[cfg(all(windows, not(feature = "runtime-simulation")))]
fn maximize_main_window_if_work_area_is_small(
    app: &tauri::AppHandle,
    window: &tauri::Window,
    trigger: &str,
) -> bool {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        sayall_windows::gatt_note(format!(
            "startup feature=main_window_fit trigger={trigger} action=skip terminal_result=unknown reason=work_area_unavailable retryable=false"
        ));
        return false;
    };
    let scale = monitor.scale_factor();
    let work = monitor.work_area();
    let work_width = work.size.width as f64 / scale;
    let work_height = work.size.height as f64 / scale;
    if !should_maximize_for_work_area(work_width, work_height) {
        return false;
    }
    // 放行这一轮“小于设计最小尺寸”的尺寸变更；否则 min-size 子类会把
    // 最大化目标夹回 1066.67×800，窗口底边仍然在屏幕外。
    ALLOW_WORK_AREA_MAXIMIZE.store(true, Ordering::Release);
    let result = window.maximize();
    ALLOW_WORK_AREA_MAXIMIZE.store(false, Ordering::Release);
    // `maximize()` 的返回值不等于窗口真的最大化：min-size 子类或异步派发都可能
    // 让实际状态不同。读回 `is_maximized` 再判定，failed 时保留默认显示路径。
    let maximized = window.is_maximized().unwrap_or(false);
    sayall_windows::gatt_note(format!(
        "startup feature=main_window_fit trigger={trigger} action=maximize terminal_result={} maximized={maximized} work_w={work_width:.0} work_h={work_height:.0} retryable=true",
        if result.is_ok() && maximized {
            "passed"
        } else {
            "failed"
        }
    ));
    result.is_ok() && maximized
}

#[tauri::command]
async fn start_raw_input(state: tauri::State<'_, AppState>) -> Result<RawInputSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.start_raw_input())
        .await
        .map_err(|error| format!("启动 Raw Input 任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn stop_raw_input(state: tauri::State<'_, AppState>) -> Result<RawInputSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.stop_raw_input())
        .await
        .map_err(|error| format!("停止 Raw Input 任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

/// 向导第⑥步：按键映射临时暂挂（只观察、不注入；内存态、不改用户配置）。
#[tauri::command]
fn set_mapping_suspension(suspended: bool, state: tauri::State<'_, AppState>) -> bool {
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=mapping_suspension action=set phase=completed terminal_result=passed suspended={suspended}"
    ));
    state.platform.set_mapping_suspension(suspended);
    suspended
}

/// 向导第⑤步前置（探针④）：打开物理键观察窗口。
///
/// `exclude_vks` 排除「按住说话」和弦等由报告层合成以非注入形态送进 OS 的键
/// （它们必须到达输入法，不属于手动输入）。返回窗口 id；0 = 不可用（钩子未
/// 运行/仿真平台），调用方按未知处理。
#[tauri::command]
fn begin_key_observation(exclude_vks: Vec<u32>, state: tauri::State<'_, AppState>) -> u64 {
    let exclude_count = exclude_vks.len();
    let window = state.platform.begin_key_observation(exclude_vks);
    if window > 0 {
        sayall_windows::gatt_note(format!(
            "input_observation feature=physical_keys action=begin window={window} exclude_count={exclude_count} phase=completed terminal_result=passed"
        ));
    } else {
        sayall_windows::gatt_note(
            "input_observation feature=physical_keys action=begin phase=completed terminal_result=failed error_domain=hook error_code=gate_inactive retryable=true"
                .to_owned(),
        );
    }
    window
}

/// 向导第⑤步前置（探针④）：关闭物理键观察窗口并取回计数。
/// None = 计量不可靠（窗口过期/钩子停止）——调用方 fail-open。
/// `last_vk` 为窗口内最后计入的键（误报归因用；none = 未计入任何键）；
/// `keys` 为窗口内计入的按键码列表（最多 12 个，一次日志拉取定位误报来源）。
#[tauri::command]
fn end_key_observation(window_id: u64, state: tauri::State<'_, AppState>) -> Option<u64> {
    let count = state.platform.end_key_observation(window_id);
    let last_vk = state
        .platform
        .observed_last_key()
        .map(|vk| format!("0x{vk:02X}"))
        .unwrap_or_else(|| "none".to_owned());
    let observed: Vec<String> = state
        .platform
        .observed_keys()
        .into_iter()
        .map(|vk| format!("0x{vk:02X}"))
        .collect();
    let keys = if observed.is_empty() {
        "none".to_owned()
    } else {
        observed.join(",")
    };
    // 2026-12-06 现场：用户在系统搜索里打字切输入法被算成手动输入
    // （58 个按下沿）。修掉计入口径后，被前台判据跳过的键
    // 也要留痕——真机验收看这一项：同一操作应 count=0 且 fg_skipped>0。
    let fg_skipped = state.platform.observed_foreground_skips();
    match count {
        Some(count) => sayall_windows::gatt_note(format!(
            "input_observation feature=physical_keys action=end window={window_id} count={count} last_vk={last_vk} keys={keys} fg_skipped={fg_skipped} phase=completed terminal_result=passed"
        )),
        None => sayall_windows::gatt_note(format!(
            "input_observation feature=physical_keys action=end window={window_id} last_vk={last_vk} keys={keys} fg_skipped={fg_skipped} phase=completed terminal_result=failed error_domain=hook error_code=window_unreliable retryable=true"
        )),
    }
    count
}

#[tauri::command]
fn get_button_mappings(state: tauri::State<'_, AppState>) -> ButtonMappings {
    state.platform.button_mappings()
}

/// 多遥控器（2026-12-24）：当前活动设备的 device id（按键页读写映射用）。
fn active_remote_device_id(platform: &dyn PlatformRuntime) -> Option<String> {
    platform
        .remote_device_snapshots()
        .into_iter()
        .find(|device| device.active && !device.device_id.is_empty())
        .map(|device| device.device_id)
}

/// 当前活动设备是否应同步写旧版全局 `button-mappings.json`。
///
/// 旧版单遥控器用户（以及非 Chromecast 设备）升级后继续回写全局文件，
/// 保证降级回旧版仍能看到升级后的映射修改、旧版无设备兜底通道与宏聚焦镜像
/// 保持最新；Chromecast 映射不得写入全局 legacy 文件（会串到旧版/兜底通道）。
fn active_remote_syncs_legacy_mapping(platform: &dyn PlatformRuntime) -> bool {
    let snapshots = platform.remote_device_snapshots();
    let Some(active) = snapshots
        .iter()
        .find(|device| device.active && !device.device_id.is_empty())
    else {
        return true;
    };
    let model = if active.connection.remote_model != sayall_windows::RemoteModel::Unknown {
        active.connection.remote_model
    } else {
        sayall_windows::remote_model_for_device_id(&active.device_id)
            .unwrap_or(sayall_windows::RemoteModel::Unknown)
    };
    match model {
        sayall_windows::RemoteModel::Chromecast => false,
        sayall_windows::RemoteModel::Unknown => {
            // 型号未知（离线未连接过）：旧版单遥控器用户只有一支设备，仍需回写
            // legacy 以保降级兼容；多设备场景不猜，避免把 Chromecast 映射写进旧全局。
            snapshots.len() <= 1
        }
        _ => true,
    }
}

/// 手机遥控按键标题要用「当前活动设备的基础映射 + 当前键位方案」的有效结果。
#[tauri::command]
fn get_effective_button_mappings(state: tauri::State<'_, AppState>) -> ButtonMappings {
    let base = state.platform.button_mappings();
    state
        .platform
        .phone_remote_button_mapping()
        .map(|runtime| runtime.effective_mappings_for_base(base.clone()))
        .unwrap_or(base)
}

#[tauri::command]
async fn save_button_mappings(
    mappings: ButtonMappings,
    state: tauri::State<'_, AppState>,
) -> Result<ButtonMappings, String> {
    let started = std::time::Instant::now();
    let summary = button_mapping_log_summary(&mappings);
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=button_mapping action=save phase=requested {summary}"
    ));
    let settings = state.settings.clone();
    let platform = Arc::clone(&state.platform);
    let result =
        match tauri::async_runtime::spawn_blocking(move || -> Result<ButtonMappings, String> {
            // 多遥控器（2026-12-24）：有当前活动设备时保存为它的映射（对齐 Mac
            // 每只遥控器独立快捷键）；没有活动设备时回落旧的全局保存。
            // 非 Chromecast 活动设备同时回写旧版全局 legacy 文件（旧单遥控器用户
            // 升级后可降级、无设备通道与宏镜像保持最新）；Chromecast 只写设备条目。
            let active_device = active_remote_device_id(platform.as_ref());
            let sync_legacy = active_remote_syncs_legacy_mapping(platform.as_ref());
            let saved = match active_device.as_deref() {
                Some(device_id) => {
                    settings.save_device_button_mappings(device_id, mappings, sync_legacy)?
                }
                None => settings.save_button_mappings(mappings)?,
            };
            // 持久化成功后热加载到引擎与门控（保存即生效）。
            if active_device.is_none() || sync_legacy {
                platform.set_button_mappings(saved.clone());
            }
            if let Ok(device_mappings) = settings.load_remote_button_mappings() {
                platform.set_device_mappings(device_mappings);
            }
            sayall_windows::button_profiles::refresh_button_profile_overlay();
            Ok(saved)
        })
        .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("保存按键映射任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(saved) => format!(
            "shortcut_settings feature=button_mapping action=save phase=completed terminal_result=passed {} elapsed_ms={}",
            button_mapping_log_summary(saved),
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=button_mapping action=save phase=completed terminal_result=failed error_domain=settings error_code=save_failed reason=validation_or_persistence_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

#[tauri::command]
async fn reset_button_mappings(
    state: tauri::State<'_, AppState>,
) -> Result<ButtonMappings, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(
        "shortcut_settings feature=button_mapping action=reset phase=requested".to_owned(),
    );
    let settings = state.settings.clone();
    let platform = Arc::clone(&state.platform);
    let result =
        match tauri::async_runtime::spawn_blocking(move || -> Result<ButtonMappings, String> {
            // 恢复默认是用户显式覆盖：允许替换读不出的现有文件，
            // 但存储层会先留时间戳备份（2026-11-11 升级丢配置反馈）。
            // 多遥控器（2026-12-24）：有活动设备时只恢复该设备的映射。
            let active_device = active_remote_device_id(platform.as_ref());
            let sync_legacy = active_remote_syncs_legacy_mapping(platform.as_ref());
            let saved = match active_device.as_deref() {
                Some(device_id) => settings.replace_device_button_mappings(
                    device_id,
                    ButtonMappings::default(),
                    sync_legacy,
                )?,
                None => settings.replace_button_mappings(ButtonMappings::default())?,
            };
            if active_device.is_none() || sync_legacy {
                platform.set_button_mappings(saved.clone());
            }
            if let Ok(device_mappings) = settings.load_remote_button_mappings() {
                platform.set_device_mappings(device_mappings);
            }
            sayall_windows::button_profiles::refresh_button_profile_overlay();
            Ok(saved)
        })
        .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("恢复默认按键映射任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(saved) => format!(
            "shortcut_settings feature=button_mapping action=reset phase=completed terminal_result=passed {} elapsed_ms={}",
            button_mapping_log_summary(saved),
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=button_mapping action=reset phase=completed terminal_result=failed error_domain=settings error_code=save_failed reason=defaults_persistence_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 个性化配置导入的 IPC 结果：状态与 Mac 的三种提示（成功 / 不支持版本 /
/// 无效文件）一一对应；`notices` 是「已导入但跳过了某些内容」的用户摘要。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PersonalizedConfigurationImportIpc {
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    button_mappings: Option<ButtonMappings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<ImportedSettingsSnapshot>,
    notices: Vec<personalized_configuration::ImportNotice>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportedSettingsSnapshot {
    application_language: AppLanguage,
    theme_preference: ThemePreference,
    app_icon: AppIconIdentifier,
    launch_at_login: bool,
    open_window_at_launch: bool,
    check_prerelease_updates: bool,
}

enum ImportCommandOutcome {
    Cancelled,
    UnsupportedVersion,
    InvalidFile,
    Imported(settings::PersonalizedImportOutcome),
}

#[tauri::command]
async fn export_personalized_configuration(
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(
        "shortcut_settings feature=personalized_configuration action=export phase=requested"
            .to_owned(),
    );
    let settings = state.settings.clone();
    let device_id = active_remote_device_id(state.platform.as_ref());
    let result =
        match tauri::async_runtime::spawn_blocking(move || -> Result<Option<u32>, String> {
            let Some(path) =
                sayall_windows::file_dialog::pick_personalized_configuration_export_path()?
            else {
                return Ok(None);
            };
            let outcome = settings
                .export_personalized_configuration_for_device(&path, device_id.as_deref())?;
            Ok(Some(outcome.unconvertible_actions))
        })
        .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("导出个性化配置任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(Some(unconvertible)) => format!(
            "shortcut_settings feature=personalized_configuration action=export phase=completed terminal_result=passed unconvertible_actions={unconvertible} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Ok(None) => format!(
            "shortcut_settings feature=personalized_configuration action=export phase=completed terminal_result=cancelled elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=personalized_configuration action=export phase=completed terminal_result=failed error_domain=settings error_code=export_failed reason=dialog_or_write_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result.map(|value| value.is_some())
}

#[tauri::command]
async fn import_personalized_configuration(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<PersonalizedConfigurationImportIpc>, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(
        "shortcut_settings feature=personalized_configuration action=import phase=requested"
            .to_owned(),
    );
    let settings = state.settings.clone();
    let device_id = active_remote_device_id(state.platform.as_ref());
    let sync_legacy = active_remote_syncs_legacy_mapping(state.platform.as_ref());
    let import_device_id = device_id.clone();
    let result = match tauri::async_runtime::spawn_blocking(
        move || -> Result<ImportCommandOutcome, String> {
            let Some(path) =
                sayall_windows::file_dialog::pick_personalized_configuration_import_path()?
            else {
                return Ok(ImportCommandOutcome::Cancelled);
            };
            Ok(
                match settings.import_personalized_configuration_for_device(
                    &path,
                    import_device_id.as_deref(),
                    sync_legacy,
                )? {
                    settings::PersonalizedImportResult::Imported(outcome) => {
                        ImportCommandOutcome::Imported(outcome)
                    }
                    settings::PersonalizedImportResult::UnsupportedVersion => {
                        ImportCommandOutcome::UnsupportedVersion
                    }
                    settings::PersonalizedImportResult::InvalidFile => {
                        ImportCommandOutcome::InvalidFile
                    }
                },
            )
        },
    )
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("导入个性化配置任务失败：{error}")),
    };

    let outcome = match result {
        Ok(outcome) => outcome,
        Err(error) => {
            sayall_windows::gatt_note(
                "shortcut_settings feature=personalized_configuration action=import phase=completed terminal_result=failed error_domain=settings error_code=import_failed reason=dialog_or_persistence_failed retryable=true"
                    .to_owned(),
            );
            return Err(error);
        }
    };

    match outcome {
        ImportCommandOutcome::Cancelled => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=personalized_configuration action=import phase=completed terminal_result=cancelled elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Ok(None)
        }
        ImportCommandOutcome::UnsupportedVersion => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=personalized_configuration action=import phase=completed terminal_result=rejected reason=unsupported_version elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Ok(Some(PersonalizedConfigurationImportIpc {
                status: "unsupportedVersion",
                button_mappings: None,
                settings: None,
                notices: Vec::new(),
            }))
        }
        ImportCommandOutcome::InvalidFile => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=personalized_configuration action=import phase=completed terminal_result=rejected reason=invalid_file elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Ok(Some(PersonalizedConfigurationImportIpc {
                status: "invalidFile",
                button_mappings: None,
                settings: None,
                notices: Vec::new(),
            }))
        }
        ImportCommandOutcome::Imported(outcome) => {
            let platform = Arc::clone(&state.platform);
            // 文件完整校验并持久化成功后才热加载，失败时运行态保持原值。
            // 非 Chromecast 活动设备导入时已同时回写全局 legacy；Chromecast
            // 只热更新它的设备通道，不能覆盖全局 legacy 通道。
            if device_id.is_none() || sync_legacy {
                platform.set_button_mappings(outcome.button_mappings.clone());
            }
            if let Ok(device_mappings) = state.settings.load_remote_button_mappings() {
                platform.set_device_mappings(device_mappings);
            }
            sayall_windows::button_profiles::refresh_button_profile_overlay();
            platform.set_gain_db(outcome.settings.gain_db);
            // 语音输入工具与回眸开关写进设置文件后，运行态也要跟着换，
            // 否则要重启才生效（与各自的保存命令同一应用口径）。
            if let Some(tool) = outcome.adoption.voice_input_tool {
                platform.restore_voice_input_tool(Some(tool));
            }
            platform.set_auto_switch_input_method(
                outcome.settings.auto_switch_input_method_enabled,
                outcome.settings.auto_switch_input_method_target.clone(),
                outcome.settings.auto_switch_input_method_restore,
            );
            // 回眸开关、允许列表与录音开关按导入后的最终设置同步到运行态（含不变量）。
            platform
                .set_transcript_capture_enabled(outcome.settings.local_transcript_history_enabled);
            platform.set_transcript_audio_recording_enabled(
                outcome.settings.local_original_audio_recording_enabled,
            );
            platform.set_transcript_allowed_applications(
                outcome
                    .settings
                    .local_transcript_allowed_applications
                    .clone(),
            );
            #[cfg(windows)]
            if let Some((endpoint_id, endpoint_name)) = outcome.adoption.audio_endpoint.clone() {
                let platform_for_audio = Arc::clone(&platform);
                // 恢复音频端点最坏要几秒（端点被别的程序占着），不挡 IPC。
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    if platform_for_audio
                        .restore_audio_endpoint(endpoint_id, endpoint_name)
                        .is_err()
                    {
                        sayall_windows::gatt_note(
                            "personalized_configuration action=import field=audio_endpoint phase=apply terminal_result=failed reason=platform_rejected retryable=true"
                                .to_owned(),
                        );
                    }
                })
                .await;
            }
            if let Some(identifier) = outcome.adoption.app_icon {
                app_icon::apply(&app, identifier);
            }
            let notices = outcome.notices;
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=personalized_configuration action=import phase=completed terminal_result=passed notice_count={} {} elapsed_ms={}",
                notices.len(),
                button_mapping_log_summary(&outcome.button_mappings),
                started.elapsed().as_millis()
            ));
            Ok(Some(PersonalizedConfigurationImportIpc {
                status: "imported",
                settings: Some(ImportedSettingsSnapshot {
                    application_language: outcome.settings.application_language,
                    theme_preference: outcome.settings.theme_preference,
                    app_icon: outcome.settings.app_icon,
                    launch_at_login: outcome.settings.launch_at_login,
                    open_window_at_launch: outcome.settings.open_window_at_launch,
                    check_prerelease_updates: outcome.settings.check_prerelease_updates,
                }),
                button_mappings: Some(outcome.button_mappings),
                notices,
            }))
        }
    }
}

// ===== 组合动作 IPC（对齐 mac 组合动作页的库/编辑/测试三段交互）=====

/// 读取组合动作库（库浏览页初始加载与保存后刷新共用）。
#[tauri::command]
fn get_combined_actions(state: tauri::State<'_, AppState>) -> Result<MacroLibraryDocument, String> {
    state.settings.load_combined_actions()
}

/// 保存一条组合动作定义（新建 / 编辑共用）。
///
/// 语义 = 不可变版本合并：同 `macro_id@version` 一致跳过、不同拒绝
/// （编辑总是新版本号）；整库校验通过才落盘并热同步到执行器。
#[tauri::command]
async fn save_macro(
    state: tauri::State<'_, AppState>,
    definition: MacroDefinition,
) -> Result<MacroLibraryDocument, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=combined_actions action=save phase=requested macro_id={} version={} steps={} repeat={}",
        definition.macro_id,
        definition.version,
        definition.steps.len(),
        definition.repeat_count
    ));
    let settings = state.settings.clone();
    let platform = Arc::clone(&state.platform);
    let macro_id = definition.macro_id.clone();
    let result = match tauri::async_runtime::spawn_blocking(
        move || -> Result<MacroLibraryDocument, String> {
            let current = settings.load_combined_actions()?;
            let incoming = MacroLibraryDocument {
                format_version: sayall_core::MACRO_LIBRARY_FORMAT_VERSION,
                definitions: vec![definition],
            };
            let merged =
                sayall_core::merge_library(&current, incoming).map_err(|issue| issue.code())?;
            let saved = settings.save_combined_actions(merged)?;
            // 保存即热加载（与按键映射同一模式）：RunMacro 引用立即解析新版本。
            platform.set_macro_library(saved.clone());
            Ok(saved)
        },
    )
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存组合动作任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(document) => format!(
            "shortcut_settings feature=combined_actions action=save phase=completed terminal_result=passed macro_id={macro_id} definitions={} elapsed_ms={}",
            document.definitions.len(),
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=combined_actions action=save phase=completed terminal_result=failed error_domain=settings error_code=validation_or_persistence_failed reason=save_rejected retryable=true macro_id={macro_id} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 删除前的引用清单：哪些按键绑定了它、哪些组合动作嵌套引用它。
///
/// 删除确认弹窗用它把影响说清楚（2026-10-15 用户要求：按键要改成未设置、
/// 嵌套引用要提示）。
#[tauri::command]
async fn macro_references(
    state: tauri::State<'_, AppState>,
    macro_id: String,
) -> Result<sayall_windows::send_input::MacroReferenceReport, String> {
    let settings = state.settings.clone();
    tauri::async_runtime::spawn_blocking(
        move || -> Result<sayall_windows::send_input::MacroReferenceReport, String> {
            let library = settings.load_combined_actions()?;
            let mut report = sayall_windows::send_input::collect_macro_references(
                &macro_id,
                &library.definitions,
                &settings.load_button_mappings()?,
            );
            // 多遥控器：按设备映射（Chromecast / 其他遥控器）里的引用同样要告知用户。
            if let Ok(device_mappings) = settings.load_remote_button_mappings() {
                for mappings in device_mappings.values() {
                    let device_report = sayall_windows::send_input::collect_macro_references(
                        &macro_id,
                        &library.definitions,
                        mappings,
                    );
                    for button in device_report.buttons {
                        if !report.buttons.contains(&button) {
                            report.buttons.push(button);
                        }
                    }
                    for nested in device_report.nested_in {
                        if !report.nested_in.contains(&nested) {
                            report.nested_in.push(nested);
                        }
                    }
                }
            }
            Ok(report)
        },
    )
    .await
    .map_err(|error| format!("读取组合动作引用失败：{error}"))?
}

/// 删除组合动作（该 ID 的全部版本），并把绑定它的按键槽位改成「未设置」。
///
/// 嵌套引用不改写：执行期按 `missing_dependency` 报「本机不可用」（对齐 Mac），
/// 删除前的确认弹窗已列出受影响的组合动作名称。
#[tauri::command]
async fn delete_macro(
    state: tauri::State<'_, AppState>,
    macro_id: String,
) -> Result<MacroDeleteResult, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=combined_actions action=delete phase=requested macro_id={macro_id}"
    ));
    let settings = state.settings.clone();
    let platform = Arc::clone(&state.platform);
    let log_macro_id = macro_id.clone();
    let result = match tauri::async_runtime::spawn_blocking(
        move || -> Result<(MacroDeleteResult, usize), String> {
            let mut current = settings.load_combined_actions()?;
            let outcome = sayall_core::macros::delete_macro_with_references(&current, &macro_id);
            current = outcome.document;
            let saved = settings.save_combined_actions(current)?;
            platform.set_macro_library(saved.clone());
            // 按键绑定联动：全局与所有按设备映射都清理引用，
            // 不能因当前连接的是另一支遥控器而给其他设备留下悬空引用。
            let mut cleared = 0usize;
            let mut legacy = settings.load_button_mappings()?;
            let legacy_before = cleared;
            for removed in &outcome.removed_macro_ids {
                cleared += sayall_windows::send_input::clear_macro_references(&mut legacy, removed);
            }
            if cleared > legacy_before {
                let saved_legacy = settings.save_button_mappings(legacy)?;
                platform.set_button_mappings(saved_legacy);
            }
            let devices = settings.load_remote_button_mappings()?;
            let mut device_changed = false;
            for (token, mut mappings) in devices {
                let before = cleared;
                for removed in &outcome.removed_macro_ids {
                    cleared +=
                        sayall_windows::send_input::clear_macro_references(&mut mappings, removed);
                }
                if cleared > before {
                    settings.save_remote_mapping_by_token(&token, mappings)?;
                    device_changed = true;
                }
            }
            if device_changed {
                let device_mappings = settings.load_remote_button_mappings()?;
                platform.set_device_mappings(device_mappings);
            }
            let report = MacroDeleteResult {
                library: saved,
                removed_macro_ids: outcome.removed_macro_ids,
                rewritten_macro_ids: outcome.rewritten_macro_ids,
            };
            Ok((report, cleared))
        },
    )
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("删除组合动作任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok((report, cleared)) => format!(
            "shortcut_settings feature=combined_actions action=delete phase=completed terminal_result=passed macro_id={log_macro_id} definitions={} removed={} rewritten={} cleared_button_slots={cleared} elapsed_ms={}",
            report.library.definitions.len(),
            report.removed_macro_ids.len(),
            report.rewritten_macro_ids.len(),
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=combined_actions action=delete phase=completed terminal_result=failed error_domain=settings error_code=persistence_failed reason=delete_rejected retryable=true macro_id={log_macro_id} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result.map(|(report, _)| report)
}

/// 删除组合动作的结果（含级联删除与因清理嵌套步骤而生成新版本的动作）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroDeleteResult {
    pub library: MacroLibraryDocument,
    pub removed_macro_ids: Vec<String>,
    pub rewritten_macro_ids: Vec<String>,
}

/// 导出组合动作库（文件对话框取消返回 false）。
#[tauri::command]
async fn export_combined_actions(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(
        "shortcut_settings feature=combined_actions action=export format=sayall-transfer phase=requested".to_owned(),
    );
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let document = settings.load_combined_actions()?;
        let Some(path) = sayall_windows::file_dialog::pick_combined_actions_export_path()? else {
            return Ok(false);
        };
        settings.export_combined_actions_sayall(&path, document)?;
        Ok(true)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("导出组合动作任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(true) => format!(
            "shortcut_settings feature=combined_actions action=export format=sayall-transfer phase=completed terminal_result=passed elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Ok(false) => format!(
            "shortcut_settings feature=combined_actions action=export format=sayall-transfer phase=completed terminal_result=cancelled elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=combined_actions action=export format=sayall-transfer phase=completed terminal_result=failed error_domain=settings error_code=export_failed reason=dialog_or_write_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 导入组合动作（不可变版本合并；取消返回 None）。
#[tauri::command]
async fn import_combined_actions(
    state: tauri::State<'_, AppState>,
) -> Result<Option<MacroLibraryDocument>, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(
        "shortcut_settings feature=combined_actions action=import format=sayall-transfer phase=requested".to_owned(),
    );
    let settings = state.settings.clone();
    let platform = Arc::clone(&state.platform);
    let result = match tauri::async_runtime::spawn_blocking(
        move || -> Result<Option<MacroLibraryDocument>, String> {
            let Some(path) = sayall_windows::file_dialog::pick_combined_actions_import_path()?
            else {
                return Ok(None);
            };
            // 本机导入先撤销全部脚本授权（对齐 Mac：导入内容不得沿用旧授权）。
            if let Some(authorization) = platform.script_authorization_store() {
                match authorization.revoke_all() {
                    Ok(()) => sayall_windows::gatt_note(
                        "shortcut_settings feature=local_scripts action=revoke_all reason=import terminal_result=passed".to_owned(),
                    ),
                    Err(error) => {
                        sayall_windows::gatt_note(
                            "shortcut_settings feature=local_scripts action=revoke_all reason=import terminal_result=failed".to_owned(),
                        );
                        return Err(format!("撤销脚本授权失败：{error}"));
                    }
                }
            }
            let merged = settings.import_combined_actions_sayall(&path)?;
            // 完整校验并持久化成功后才热加载。
            platform.set_macro_library(merged.clone());
            Ok(Some(merged))
        },
    )
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("导入组合动作任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(Some(document)) => format!(
            "shortcut_settings feature=combined_actions action=import format=sayall-transfer phase=completed terminal_result=passed definitions={} elapsed_ms={}",
            document.definitions.len(),
            started.elapsed().as_millis()
        ),
        Ok(None) => format!(
            "shortcut_settings feature=combined_actions action=import format=sayall-transfer phase=completed terminal_result=cancelled elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=combined_actions action=import format=sayall-transfer phase=completed terminal_result=failed error_domain=settings error_code=import_failed reason=dialog_read_parse_validation_or_persistence_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 测试运行一个已保存的组合动作（按最新版本；异步受理）。
#[tauri::command]
async fn test_macro(state: tauri::State<'_, AppState>, macro_id: String) -> Result<(), String> {
    let platform = Arc::clone(&state.platform);
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=combined_actions action=test phase=requested macro_id={macro_id}"
    ));
    tauri::async_runtime::spawn_blocking(move || platform.start_macro(&macro_id))
        .await
        .map_err(|error| format!("测试组合动作任务失败：{error}"))?
}

/// 测试运行一条**未保存的草稿定义**（「测试动作」用；运行 ID 独立于库）。
#[tauri::command]
async fn test_macro_definition(
    state: tauri::State<'_, AppState>,
    definition: MacroDefinition,
) -> Result<String, String> {
    let run_id = macro_test_run_id();
    let platform = Arc::clone(&state.platform);
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=combined_actions action=test_definition phase=requested steps={} repeat={}",
        definition.steps.len(),
        definition.repeat_count
    ));
    let run_definition = MacroDefinition {
        macro_id: run_id.clone(),
        ..definition
    };
    tauri::async_runtime::spawn_blocking(move || platform.start_macro_definition(run_definition))
        .await
        .map_err(|error| format!("测试组合动作任务失败：{error}"))??;
    Ok(run_id)
}

/// 测试运行草稿里的**单个步骤**（「测试这步」用）。
#[tauri::command]
async fn test_macro_step(
    state: tauri::State<'_, AppState>,
    definition: MacroDefinition,
    step_id: String,
) -> Result<String, String> {
    let run_id = macro_test_run_id();
    let platform = Arc::clone(&state.platform);
    sayall_windows::gatt_note(
        "shortcut_settings feature=combined_actions action=test_step phase=requested".to_owned(),
    );
    let Some(step) = definition
        .steps
        .iter()
        .find(|step| step.step_id == step_id)
        .cloned()
    else {
        return Err("找不到要测试的步骤".to_owned());
    };
    let run_definition = MacroDefinition {
        macro_id: run_id.clone(),
        name: definition.name.clone(),
        steps: vec![step],
        // 单步测试只执行 1 遍（对齐 Mac：循环次数只作用于整组测试与正式执行）。
        repeat_count: 1,
        ..definition
    };
    tauri::async_runtime::spawn_blocking(move || platform.start_macro_definition(run_definition))
        .await
        .map_err(|error| format!("测试步骤任务失败：{error}"))??;
    Ok(run_id)
}

/// 取消一次组合动作执行（未在运行返回 false；幂等）。
#[tauri::command]
async fn cancel_macro(state: tauri::State<'_, AppState>, macro_id: String) -> Result<bool, String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.cancel_macro(&macro_id))
        .await
        .map_err(|error| format!("取消组合动作任务失败：{error}"))
}

/// 轮询一次执行的运行状态与最近报告（UI 状态行 / 测试结果用）。
#[tauri::command]
fn get_macro_run_status(
    state: tauri::State<'_, AppState>,
    macro_id: String,
) -> sayall_windows::macro_runtime::MacroRunStatus {
    state.platform.macro_run_status(&macro_id)
}

// ===== 本机脚本授权（对齐 Mac LocalScriptAuthorization）=====

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepScriptAuthorizationSnapshot {
    pub step_id: String,
    pub requires_authorization: bool,
    pub authorized: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptAuthorizationSnapshot {
    pub enabled: bool,
    pub steps: Vec<StepScriptAuthorizationSnapshot>,
}

fn script_authorization_snapshot_for(
    authorization: Option<&sayall_core::ScriptAuthorization>,
    definition: Option<&MacroDefinition>,
) -> ScriptAuthorizationSnapshot {
    let enabled = authorization
        .map(sayall_core::ScriptAuthorization::is_enabled)
        .unwrap_or(false);
    let steps = definition
        .map(|definition| {
            definition
                .steps
                .iter()
                .filter(|step| step.action.is_script())
                .map(|step| {
                    let requires_authorization = step
                        .parameters
                        .script_source
                        .as_deref()
                        .map(|source| !source.is_empty())
                        .unwrap_or(false);
                    let authorized = requires_authorization
                        && authorization
                            .map(|authorization| authorization.permits(step))
                            .unwrap_or(false);
                    StepScriptAuthorizationSnapshot {
                        step_id: step.step_id.clone(),
                        requires_authorization,
                        authorized,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    ScriptAuthorizationSnapshot { enabled, steps }
}

/// 读取本机脚本授权状态（传入当前草稿或已保存定义，返回每个脚本步骤是否已授权）。
#[tauri::command]
fn get_script_authorization_snapshot(
    state: tauri::State<'_, AppState>,
    definition: Option<MacroDefinition>,
) -> ScriptAuthorizationSnapshot {
    let authorization = state.platform.script_authorization_store();
    script_authorization_snapshot_for(authorization.as_deref(), definition.as_ref())
}

/// 打开/关闭「启用本机脚本」；关闭时立即取消当前运行中的组合动作/脚本。
#[tauri::command]
fn set_scripts_enabled(state: tauri::State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let authorization = state
        .platform
        .script_authorization_store()
        .ok_or_else(|| "当前平台不支持本机脚本".to_owned())?;
    match authorization.set_enabled(enabled) {
        Ok(()) => {
            if !enabled {
                state.platform.cancel_all_macros();
            }
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=local_scripts action=toggle phase=completed terminal_result=passed enabled={enabled}"
            ));
            Ok(())
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=local_scripts action=toggle phase=completed terminal_result=failed enabled={enabled}"
            ));
            Err(error)
        }
    }
}

/// 授权当前脚本步骤的精确内容（必须由用户显式点击触发；不自动授权）。
#[tauri::command]
fn authorize_script_step(
    state: tauri::State<'_, AppState>,
    definition: MacroDefinition,
    step_id: String,
) -> Result<(), String> {
    let authorization = state
        .platform
        .script_authorization_store()
        .ok_or_else(|| "当前平台不支持本机脚本".to_owned())?;
    let step = definition
        .steps
        .iter()
        .find(|step| step.step_id == step_id)
        .ok_or_else(|| "找不到要授权的脚本步骤".to_owned())?;
    if !step.action.is_script() {
        return Err("只能授权脚本步骤".to_owned());
    }
    let source_valid = step
        .parameters
        .script_source
        .as_deref()
        .map(sayall_core::macros::validate_script_source)
        .unwrap_or(false);
    if !source_valid {
        return Err("脚本内容不能为空、包含无效字符或超过 64 KB".to_owned());
    }
    let action = step.action.as_str();
    match authorization.authorize(step) {
        Ok(()) => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=local_scripts action=authorize phase=completed terminal_result=passed action={action}"
            ));
            Ok(())
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=local_scripts action=authorize phase=completed terminal_result=failed action={action}"
            ));
            Err(error)
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptFilePick {
    pub name: String,
    pub source: String,
}

/// 选择并读取脚本文件（UTF-8，上限 64 KiB；取消返回 None）。
#[tauri::command]
async fn pick_script_file() -> Result<Option<ScriptFilePick>, String> {
    let result =
        tauri::async_runtime::spawn_blocking(move || -> Result<Option<ScriptFilePick>, String> {
            let Some(path) = sayall_windows::file_dialog::pick_script_file_path()? else {
                return Ok(None);
            };
            let metadata =
                std::fs::metadata(&path).map_err(|error| format!("读取脚本文件失败：{error}"))?;
            if !metadata.is_file() {
                return Err("所选路径不是文件".to_owned());
            }
            if metadata.len() > sayall_core::macros::MAX_SCRIPT_SOURCE_BYTES as u64 {
                return Err("脚本文件超过 64 KB".to_owned());
            }
            let bytes =
                std::fs::read(&path).map_err(|error| format!("读取脚本文件失败：{error}"))?;
            let text =
                String::from_utf8(bytes).map_err(|_| "脚本文件不是 UTF-8 文本".to_owned())?;
            let source = text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned();
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "script".to_owned());
            Ok(Some(ScriptFilePick { name, source }))
        })
        .await
        .map_err(|error| format!("读取脚本文件任务失败：{error}"))?;
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=local_scripts action=pick_file phase=completed terminal_result={}",
        match &result {
            Ok(Some(_)) => "passed",
            Ok(None) => "cancelled",
            Err(_) => "failed",
        }
    ));
    result
}

/// 测试运行 ID：与库 ID 同形但前缀固定为 `test.`（重入互斥按它生效）。
fn macro_test_run_id() -> String {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    format!("test.{stamp:032x}")
}

fn button_mapping_log_summary(mappings: &ButtonMappings) -> String {
    let mut shortcut_count = 0_usize;
    let mut open_app_count = 0_usize;
    let mut focus_input_count = 0_usize;
    let mut common_phrases_count = 0_usize;
    let mut app_switcher_count = 0_usize;
    let mut toggle_dark_mode_count = 0_usize;
    let mut scroll_count = 0_usize;
    let mut page_scroll_count = 0_usize;
    let mut mouse_count = 0_usize;
    let mut macro_count = 0_usize;
    let mut disabled_count = 0_usize;
    let mut unsupported_count = 0_usize;
    for actions in mappings.actions.values() {
        for action in [&actions.single, &actions.double, &actions.long] {
            match action {
                ButtonAction::Shortcut { .. } => shortcut_count += 1,
                ButtonAction::OpenApp { .. } => open_app_count += 1,
                ButtonAction::FocusInput => focus_input_count += 1,
                ButtonAction::OpenCommonPhrases => common_phrases_count += 1,
                ButtonAction::AppSwitcher => app_switcher_count += 1,
                ButtonAction::ToggleDarkMode => toggle_dark_mode_count += 1,
                ButtonAction::Scroll { .. } => scroll_count += 1,
                ButtonAction::PageUp
                | ButtonAction::PageDown
                | ButtonAction::ScrollToTop
                | ButtonAction::ScrollToBottom => page_scroll_count += 1,
                ButtonAction::MouseClick { .. } | ButtonAction::MouseMove { .. } => {
                    mouse_count += 1
                }
                ButtonAction::RunMacro { .. } => macro_count += 1,
                ButtonAction::Disabled => disabled_count += 1,
                ButtonAction::Unsupported(_) => unsupported_count += 1,
            }
        }
    }
    format!(
        "enabled={} schema_version={} button_count={} unparsed_button_count={} shortcut_count={shortcut_count} open_app_count={open_app_count} focus_input_count={focus_input_count} common_phrases_count={common_phrases_count} app_switcher_count={app_switcher_count} toggle_dark_mode_count={toggle_dark_mode_count} scroll_count={scroll_count} page_scroll_count={page_scroll_count} mouse_count={mouse_count} macro_count={macro_count} disabled_cell_count={disabled_count} unsupported_count={unsupported_count}",
        mappings.enabled,
        mappings.schema_version,
        mappings.actions.len(),
        mappings.unparsed_actions.len()
    )
}

#[tauri::command]
async fn test_button_mapping(
    button: RemoteButton,
    trigger: ButtonTrigger,
    state: tauri::State<'_, AppState>,
) -> Result<SendInputSnapshot, String> {
    let action = state.platform.button_mappings().action_for(button, trigger);
    let platform = Arc::clone(&state.platform);
    match action {
        ButtonAction::MouseClick { .. } | ButtonAction::MouseMove { .. } => {
            tauri::async_runtime::spawn_blocking(move || platform.test_mouse_action(action))
                .await
                .map_err(|error| format!("测试鼠标任务失败：{error}"))?
                .map_err(|error| error.to_string())
        }
        ButtonAction::Scroll { direction, steps } => {
            tauri::async_runtime::spawn_blocking(move || platform.test_scroll(direction, steps))
                .await
                .map_err(|error| format!("测试滚轮任务失败：{error}"))?
                .map_err(|error| error.to_string())
        }
        ButtonAction::Shortcut { chord } => {
            tauri::async_runtime::spawn_blocking(move || platform.test_shortcut(chord))
                .await
                .map_err(|error| format!("测试快捷键任务失败：{error}"))?
                .map_err(|error| error.to_string())
        }
        ButtonAction::OpenApp { target } => tauri::async_runtime::spawn_blocking(move || {
            platform
                .launch_app(&target)
                .map(|_| SendInputSnapshot::default())
        })
        .await
        .map_err(|error| format!("测试打开应用任务失败：{error}"))?
        .map_err(|error| error.to_string()),
        ButtonAction::FocusInput => tauri::async_runtime::spawn_blocking(move || {
            // 受理后返回平台的 SendInput 快照（与快捷键/滚轮测试同口径），
            // 便于 UI 与仿真断言「动作确实走到了聚焦受理路径」。
            platform
                .test_focus_input()
                .map(|_| platform.send_input_snapshot())
        })
        .await
        .map_err(|error| format!("测试聚焦输入框任务失败：{error}"))?
        .map_err(|error| error.to_string()),
        ButtonAction::RunMacro { macro_id, .. } => {
            // 「测试」= 按最新已保存版本执行一次组合动作（异步受理，终态见
            // 组合动作页的状态行与 `map_macro_*` 日志）。
            tauri::async_runtime::spawn_blocking(move || {
                platform
                    .start_macro(&macro_id)
                    .map(|_| platform.send_input_snapshot())
            })
            .await
            .map_err(|error| format!("测试组合动作任务失败：{error}"))?
            .map_err(|error| error.to_string())
        }
        ButtonAction::Disabled => Err("该触发方式当前未配置动作".to_owned()),
        ButtonAction::OpenCommonPhrases => {
            Err("「打开常用语」不在试一下范围内：请绑定按键后到目标应用里使用".to_owned())
        }
        ButtonAction::AppSwitcher => Err(
            "「切换应用」需要真实按下绑定的遥控器按键：打开切换器后用方向键选择、按“确定”确认、返回取消"
                .to_owned(),
        ),
        ButtonAction::ToggleDarkMode => tauri::async_runtime::spawn_blocking(move || {
            sayall_windows::system_appearance::toggle_dark_mode_logged("button_test")
                .map(|_| platform.send_input_snapshot())
        })
        .await
        .map_err(|error| format!("测试切换深色模式任务失败：{error}"))?
        .map_err(|reason| format!("切换深色模式失败：{reason}")),
        ButtonAction::Unsupported(_) => {
            Err("这个动作来自更新版本，当前版本不支持；请升级无线麦后重试".to_owned())
        }
        ButtonAction::PageUp
        | ButtonAction::PageDown
        | ButtonAction::ScrollToTop
        | ButtonAction::ScrollToBottom => Err(
            "翻页测试请在 APP 适配页点击“测试向上翻页/测试向下翻页”；试一下无法确定目标 APP"
                .to_owned(),
        ),
    }
}

#[tauri::command]
fn list_preset_apps(
    state: tauri::State<'_, AppState>,
) -> Vec<sayall_windows::app_launcher::PresetAppInfo> {
    state.platform.preset_apps()
}

/// 应用库目标是否对应内置预设；前端用它把 AppsFolder 目标归到预设能力。
#[tauri::command]
fn resolve_preset_target(target: String) -> Option<String> {
    sayall_windows::app_launcher::preset_id_for_target(&target).map(str::to_owned)
}

/// 从可执行文件或快捷方式提取真实应用图标（PNG data URL）。失败返回 None，由前端显示通用图标。
#[tauri::command]
fn get_application_icon(path: String) -> Option<String> {
    let shell = path.to_ascii_lowercase().starts_with("shell:appsfolder");
    let png = if shell {
        sayall_windows::transcript_capture_windows::icon_png_for_shell_item(&path).or_else(|| {
            sayall_windows::registered_apps::resolve_registered_executable_path(&path).and_then(
                |executable| {
                    sayall_windows::transcript_capture_windows::icon_png_for_executable(&executable)
                },
            )
        })
    } else {
        // 程序选择可以是 `.lnk`：`PrivateExtractIconsW` 对快捷方式常拿不到图标，
        // 再向 Shell 要一次（与开始菜单/资源管理器同源），失败才回退首字母。
        sayall_windows::transcript_capture_windows::icon_png_for_executable(&path)
            .or_else(|| sayall_windows::transcript_capture_windows::icon_png_for_shell_item(&path))
    }?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ))
}

/// 「学习输入框」第一步：先打开/激活目标应用，不改变它的输入焦点。
///
/// 对齐 Mac `recordCustomApplicationInput`：打开完成后才开始学习窗口，
/// 用户不需要自己切到目标应用。
#[tauri::command]
async fn activate_app_for_learning(
    target: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.launch_app(&target))
        .await
        .map_err(|error| format!("打开目标应用任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

/// 「学习输入框」：最多 6 秒内轮询系统焦点，返回捕获到的可编辑目标特征。
/// 调用前由 [`activate_app_for_learning`] 先打开/激活目标应用。
///
/// 阻塞式（窗口期内），放在阻塞线程池执行；UI 负责把它写进对应目标的聚焦档案。
/// 结束后把主窗口还给用户，便于立刻看到成功/失败提示（对齐 Mac `NSApp.activate`）。
#[tauri::command]
async fn learn_focus_target(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<sayall_windows::focus::RecordedFocusTarget, String> {
    let platform = Arc::clone(&state.platform);
    let result = tauri::async_runtime::spawn_blocking(move || platform.learn_focus_target())
        .await
        .map_err(|error| format!("学习输入框任务失败：{error}"))?;
    refocus_main_window_soon(app);
    result.map_err(|error| error.to_string())
}

/// 「记录点击位置」：读取物理光标并要求它落在目标应用窗口内。
///
/// 面向完全不暴露无障碍接口的应用（微信 4.x）。UI 负责把它写进对应目标的聚焦档案。
#[tauri::command]
async fn learn_focus_point(
    app: tauri::AppHandle,
    target: String,
    state: tauri::State<'_, AppState>,
) -> Result<sayall_windows::focus::RecordedPoint, String> {
    let platform = Arc::clone(&state.platform);
    let result = tauri::async_runtime::spawn_blocking(move || platform.learn_focus_point(target))
        .await
        .map_err(|error| format!("记录点击位置任务失败：{error}"))?;
    refocus_main_window_soon(app);
    result.map_err(|error| error.to_string())
}

/// 「测试打开与聚焦」：按目标与其聚焦档案走一次生产路径（异步受理）。
#[tauri::command]
async fn test_app_focus(target: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let platform = Arc::clone(&state.platform);
    tauri::async_runtime::spawn_blocking(move || platform.test_app_focus(target))
        .await
        .map_err(|error| format!("测试打开与聚焦任务失败：{error}"))?
        .map_err(|error| error.to_string())
}

/// 「学习滚动区域」：阻塞至多 3 秒等待用户点击目标窗口的可滚动内容区。
#[tauri::command]
async fn learn_scroll_region(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<sayall_windows::scroll_region::ScrollRegionTarget, String> {
    let platform = Arc::clone(&state.platform);
    let result = tauri::async_runtime::spawn_blocking(move || platform.learn_scroll_region())
        .await
        .map_err(|error| format!("学习滚动区域任务失败：{error}"))?;
    refocus_main_window_soon(app);
    result.map_err(|error| error.to_string())
}

/// 「测试滚动」：打开/激活目标应用后执行一次翻页并读回结果。
#[tauri::command]
async fn test_scroll_region(
    app: tauri::AppHandle,
    target: String,
    command: sayall_windows::scroll_region::ScrollCommand,
    state: tauri::State<'_, AppState>,
) -> Result<sayall_windows::scroll_region::ScrollOutcome, String> {
    let platform = Arc::clone(&state.platform);
    let result =
        tauri::async_runtime::spawn_blocking(move || platform.test_scroll_region(target, command))
            .await
            .map_err(|error| format!("测试滚动任务失败：{error}"))?;
    refocus_main_window_soon(app);
    result.map_err(|error| error.to_string())
}

/// 原生文件选择器：选择自定义应用（.exe/.lnk）。用户取消返回 null。
#[tauri::command]
async fn pick_custom_app() -> Option<sayall_windows::app_launcher::CustomAppPick> {
    tauri::async_runtime::spawn_blocking(sayall_windows::app_launcher::pick_custom_app)
        .await
        .ok()
        .flatten()
}

/// 回眸专用文件选择器：在系统选择器里隐藏受限应用（微信、WorkBuddy 等）。
#[tauri::command]
async fn pick_transcript_app() -> Option<sayall_windows::app_launcher::CustomAppPick> {
    tauri::async_runtime::spawn_blocking(sayall_windows::app_launcher::pick_transcript_app)
        .await
        .ok()
        .flatten()
}

#[tauri::command]
async fn scan_registered_apps() -> Result<Vec<sayall_windows::app_launcher::CustomAppPick>, String>
{
    tauri::async_runtime::spawn_blocking(sayall_windows::registered_apps::scan_registered_apps)
        .await
        .map_err(|error| format!("应用扫描任务失败：{error}"))?
}

/// 回眸专用的应用扫描：过滤掉微信、WorkBuddy、QQ、腾讯系等受限应用。
#[tauri::command]
async fn scan_transcript_registered_apps(
) -> Result<Vec<sayall_windows::app_launcher::CustomAppPick>, String> {
    tauri::async_runtime::spawn_blocking(
        sayall_windows::registered_apps::scan_transcript_registered_apps,
    )
    .await
    .map_err(|error| format!("应用扫描任务失败：{error}"))?
}

/// 手动选择程序后先校验能否用于回眸，受限应用在选中前就被拒绝。
#[tauri::command]
async fn validate_transcript_allowed_application(name: String, path: String) -> Result<(), String> {
    let resolve_name = name.clone();
    tauri::async_runtime::spawn_blocking(move || {
        sayall_windows::resolve_transcript_application(&path, &resolve_name).map(|_| ())
    })
    .await
    .map_err(|_| "识别应用任务失败，请稍后重试".to_owned())?
}

#[tauri::command]
fn get_button_mapping_snapshot(
    state: tauri::State<'_, AppState>,
) -> sayall_windows::button_mapping::ButtonMappingSnapshot {
    state.platform.button_mapping_snapshot()
}

/// 录入会话代数：start 递增，stop/watchdog 也递增。只有持有当前代次的
/// watchdog 才能收尾，防止旧的 30 秒计时器把新会话停掉。
static SHORTCUT_CAPTURE_GENERATION: AtomicU64 = AtomicU64::new(0);
/// 后端兜底：前端 15 秒超时已经会 stop；30 秒是 WebView 崩溃 / IPC 丢失时的
/// 最后一道释放，避免报告层目标与全局吞键永久停留在录入态。
const SHORTCUT_CAPTURE_WATCHDOG: std::time::Duration = std::time::Duration::from_secs(30);

fn claim_shortcut_capture_finish(expected: Option<u64>) -> bool {
    match expected {
        Some(expected) => SHORTCUT_CAPTURE_GENERATION
            .compare_exchange(
                expected,
                expected.wrapping_add(1),
                Ordering::Relaxed,
                Ordering::Relaxed,
            )
            .is_ok(),
        None => {
            SHORTCUT_CAPTURE_GENERATION.fetch_add(1, Ordering::Relaxed);
            true
        }
    }
}

fn run_capture_layout_on_window_thread(
    app: &tauri::AppHandle,
    task: fn() -> String,
) -> Option<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(task());
    })
    .ok()?;
    receiver
        .recv_timeout(std::time::Duration::from_millis(500))
        .ok()
}

#[tauri::command]
async fn start_shortcut_capture(
    app: tauri::AppHandle,
) -> Result<Vec<sayall_windows::send_input::KeyCode>, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=start phase=requested suppression=global_paired_edges capture_mode=main_key_only ime_yield=pending",
    ));
    // 录入期让位：LL 钩子链 FIFO，输入法钩子先于本应用安装；切到非 IME 布局，
    // 让输入法对同一快捷键的判定失效，完成键才能到达本应用钩子（结束后恢复）。
    match run_capture_layout_on_window_thread(
        &app,
        sayall_windows::suspend_input_method_for_capture,
    ) {
        Some(note) => sayall_windows::gatt_note(note),
        None => sayall_windows::gatt_note(
            "capture_ime_yield outcome=unavailable reason=window_thread_timeout".to_owned(),
        ),
    }
    if !sayall_windows::key_gate::set_shortcut_capture_active(true) {
        if let Some(note) = run_capture_layout_on_window_thread(
            &app,
            sayall_windows::restore_input_method_after_capture,
        ) {
            sayall_windows::gatt_note(note);
        }
        sayall_windows::gatt_note(format!(
            "shortcut_capture action=start phase=completed terminal_result=failed error_domain=keyboard_hook error_code=gate_unavailable reason=hook_not_active retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ));
        return Err("键盘保护钩子尚未就绪，请稍后重试".to_owned());
    }
    let preheld = sayall_windows::key_gate::take_preheld_capture_keys();
    sayall_windows::key_host::bump_capture_hook();
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=start phase=completed terminal_result=passed capture_mode=main_key_only preheld_count={} preheld_keys={:?} elapsed_ms={} {}",
        preheld.len(),
        preheld,
        started.elapsed().as_millis(),
        sayall_windows::key_gate::capture_diagnostics_summary()
    ));
    // 后端兜底：前端 15 秒超时会 stop；这里防 WebView 崩溃 / IPC 丢失后
    // 报告层目标与全局吞键永久停留在录入态。代次不匹配的旧计时器直接退出。
    let generation = SHORTCUT_CAPTURE_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let watchdog_app = app.clone();
    let watchdog = std::thread::Builder::new()
        .name("sayall-shortcut-capture-watchdog".to_owned())
        .spawn(move || {
            std::thread::sleep(SHORTCUT_CAPTURE_WATCHDOG);
            let _ = finish_shortcut_capture(&watchdog_app, "watchdog", Some(generation));
        });
    if watchdog.is_err() {
        sayall_windows::gatt_note(
            "shortcut_capture action=watchdog phase=completed terminal_result=failed reason=spawn_failed"
                .to_owned(),
        );
    }
    Ok(preheld)
}

#[tauri::command]
async fn stop_shortcut_capture(app: tauri::AppHandle) {
    finish_shortcut_capture(&app, "command", None)
}

/// 录入收尾的唯一实现：正常 stop、启动回滚与 watchdog 共用。
///
/// `expected` 为 Some 时用原子 compare-exchange 认领当前代次；认领失败说明
/// 已有新的 start/stop，直接返回、不得停掉新会话。正常 stop 传 None 总是认领。
/// 清理动作本身幂等（`set_shortcut_capture_active(false)` / 恢复目标 / 恢复 IME
/// 均可重复）。
fn finish_shortcut_capture(app: &tauri::AppHandle, reason: &str, expected: Option<u64>) {
    if !claim_shortcut_capture_finish(expected) {
        return;
    }
    if reason == "watchdog" {
        sayall_windows::gatt_note(
            "shortcut_capture action=watchdog phase=triggered reason=timeout".to_owned(),
        );
    }
    let _ = sayall_windows::key_gate::set_shortcut_capture_active(false);
    match run_capture_layout_on_window_thread(
        app,
        sayall_windows::restore_input_method_after_capture,
    ) {
        Some(note) => sayall_windows::gatt_note(note),
        None => sayall_windows::gatt_note(
            "capture_ime_restore outcome=unavailable reason=window_thread_timeout".to_owned(),
        ),
    }
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=finish phase=completed reason={reason}"
    ));
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=stop phase=completed terminal_result=passed reason={reason} pending_key_ups=paired {}",
        sayall_windows::key_gate::capture_diagnostics_summary()
    ));
}

#[tauri::command]
fn get_send_input_snapshot(state: tauri::State<'_, AppState>) -> SendInputSnapshot {
    state.platform.send_input_snapshot()
}

#[tauri::command]
fn get_voice_hold_hotkey(state: tauri::State<'_, AppState>) -> Option<KeyChord> {
    let hotkey = state.platform.voice_hold_hotkey();
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=voice_hold action=load phase=completed terminal_result=passed enabled={} key_count={}",
        hotkey.is_some(),
        hotkey.as_ref().map(|chord| chord.keys.len()).unwrap_or(0)
    ));
    hotkey
}

fn active_remote_token(settings: &SettingsStore, platform: &dyn PlatformRuntime) -> Option<String> {
    active_remote_device_id(platform)
        .or_else(|| {
            settings
                .load()
                .ok()
                .and_then(|loaded| loaded.active_remote_id)
        })
        .and_then(|device_id| {
            let token = sayall_windows::device_token(&device_id);
            (!token.trim().is_empty()).then_some(token)
        })
}

#[tauri::command]
fn get_chromecast_voice_mode(
    device_token: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<ChromecastVoiceMode, String> {
    let token = device_token
        .filter(|token| !token.trim().is_empty())
        .or_else(|| active_remote_token(&state.settings, state.platform.as_ref()));
    state
        .settings
        .load_chromecast_voice_mode_for(token.as_deref())
}

#[tauri::command]
fn set_chromecast_voice_mode(
    mode: ChromecastVoiceMode,
    device_token: Option<String>,
    state: tauri::State<'_, AppState>,
) -> Result<ChromecastVoiceMode, String> {
    if let Some(message) =
        voice_session_edit_rejected(state.platform.as_ref(), "chromecast_voice_mode")
    {
        return Err(message);
    }
    let started = std::time::Instant::now();
    let token = device_token
        .filter(|token| !token.trim().is_empty())
        .or_else(|| active_remote_token(&state.settings, state.platform.as_ref()));
    match state
        .settings
        .save_chromecast_voice_mode_for(token.as_deref(), mode)
    {
        Ok(saved) => {
            match token.as_deref() {
                Some(token) => state.platform.set_chromecast_voice_mode_for(token, saved),
                None => state.platform.set_chromecast_voice_mode(saved),
            }
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=chromecast_voice_mode action=save phase=completed terminal_result=passed mode={} scoped={} elapsed_ms={}",
                saved.log_token(),
                token.is_some(),
                started.elapsed().as_millis()
            ));
            Ok(saved)
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=chromecast_voice_mode action=save phase=completed terminal_result=failed error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Err(error)
        }
    }
}

/// 语音会话进行中（含音频排空）拒绝修改语音输入相关设置：模型层兜底，
/// 界面同时禁用控件。返回用户可读原因；未锁定时返回 None。
fn voice_session_edit_rejected(
    platform: &dyn PlatformRuntime,
    feature: &'static str,
) -> Option<String> {
    if matches!(
        platform.connection_snapshot().voice_state,
        sayall_core::VoiceSessionState::Idle
    ) {
        return None;
    }
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature={feature} action=save phase=rejected reason=voice_session_active"
    ));
    Some("语音输入进行中，请结束后再修改。".to_owned())
}

#[tauri::command]
async fn set_voice_hold_hotkey(
    hotkey: Option<KeyChord>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<KeyChord>, String> {
    if let Some(message) = voice_session_edit_rejected(state.platform.as_ref(), "voice_hold") {
        return Err(message);
    }
    let started = std::time::Instant::now();
    let enabled = hotkey.is_some();
    let key_count = hotkey.as_ref().map(|chord| chord.keys.len()).unwrap_or(0);
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=voice_hold action=save phase=requested enabled={enabled} key_count={key_count}"
    ));
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        let saved = settings.save_voice_hold_hotkey(hotkey)?;
        platform.set_voice_hold_hotkey(saved.clone());
        Ok(saved)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存按住说话快捷键任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(_) => format!(
            "shortcut_settings feature=voice_hold action=save phase=completed terminal_result=passed enabled={enabled} key_count={key_count} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=voice_hold action=save phase=completed terminal_result=failed enabled={enabled} key_count={key_count} error_domain=settings error_code=save_failed reason=validation_or_persistence_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 连接页选择的输入工具。
///
/// `None` = 用户从未选择过：界面按当前快捷键推断一次后落存（老配置升级路径）。
/// 它不是语音路径的开关——真正生效的永远是"按住说话快捷键"本身，
/// 这个值只决定连接页展示哪一套引导与开关。
#[tauri::command]
async fn get_voice_input_tool(
    state: tauri::State<'_, AppState>,
) -> Result<Option<VoiceInputTool>, String> {
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.load().map(|settings| settings.voice_input_tool)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("读取输入工具设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(tool) => format!(
            "shortcut_settings feature=voice_input_tool action=load phase=completed terminal_result=passed tool={}",
            voice_input_tool_name(*tool)
        ),
        Err(_) => "shortcut_settings feature=voice_input_tool action=load phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true".to_owned(),
    });
    result
}

#[derive(Clone, Copy)]
enum VoiceToolWriteAction {
    UserSelect,
    Restore,
}

impl VoiceToolWriteAction {
    fn label(self) -> &'static str {
        match self {
            Self::UserSelect => "save",
            Self::Restore => "restore",
        }
    }
}

/// 按写入来源选择平台调用（纯函数，便于单测钉住 Issue #367 的契约）。
fn apply_voice_tool_write(
    action: VoiceToolWriteAction,
    tool: Option<VoiceInputTool>,
    set: impl FnOnce(Option<VoiceInputTool>),
    restore: impl FnOnce(Option<VoiceInputTool>),
) {
    match action {
        VoiceToolWriteAction::UserSelect => set(tool),
        VoiceToolWriteAction::Restore => restore(tool),
    }
}

async fn write_voice_input_tool(
    tool: Option<VoiceInputTool>,
    settings: SettingsStore,
    platform: Arc<dyn PlatformRuntime>,
    action: VoiceToolWriteAction,
) -> Result<Option<VoiceInputTool>, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=voice_input_tool action={} phase=requested tool={}",
        action.label(),
        voice_input_tool_name(tool)
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_voice_input_tool(tool)?;
        apply_voice_tool_write(
            action,
            tool,
            |tool| platform.set_voice_input_tool(tool),
            |tool| platform.restore_voice_input_tool(tool),
        );
        Ok(tool)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存输入工具设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(saved) => format!(
            "shortcut_settings feature=voice_input_tool action={} phase=completed terminal_result=passed tool={} elapsed_ms={}",
            action.label(),
            voice_input_tool_name(*saved),
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=voice_input_tool action={} phase=completed terminal_result=failed tool={} error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
            action.label(),
            voice_input_tool_name(tool),
            started.elapsed().as_millis()
        ),
    });
    result
}

#[tauri::command]
async fn set_voice_input_tool(
    tool: Option<VoiceInputTool>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<VoiceInputTool>, String> {
    if let Some(message) = voice_session_edit_rejected(state.platform.as_ref(), "voice_input_tool")
    {
        return Err(message);
    }
    write_voice_input_tool(
        tool,
        state.settings.clone(),
        state.platform.clone(),
        VoiceToolWriteAction::UserSelect,
    )
    .await
}

/// 启动恢复 / 老配置推断输入工具：保存推断值并恢复平台目标，但不触发对齐。
#[tauri::command]
async fn restore_voice_input_tool(
    tool: Option<VoiceInputTool>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<VoiceInputTool>, String> {
    write_voice_input_tool(
        tool,
        state.settings.clone(),
        state.platform.clone(),
        VoiceToolWriteAction::Restore,
    )
    .await
}

/// 「锁定当前按键」偏好（按键页页脚开关，2026-10-18 持久化）。
///
/// 语义：开启时操作实体遥控器不会切换正在编辑的按键；默认开启。前端在页面挂载时
/// 读取、开关变更时保存；设置文件是唯一权威值（页面切换会重建组件）。
#[tauri::command]
async fn get_lock_mapping_selection(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    let result =
        match tauri::async_runtime::spawn_blocking(move || settings.load_lock_mapping_selection())
            .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("读取锁定当前按键设置任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(locked) => format!(
            "mapping_settings feature=selection_lock action=load phase=completed terminal_result=passed locked={locked} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "mapping_settings feature=selection_lock action=load phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

#[tauri::command]
async fn set_lock_mapping_selection(
    locked: bool,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "mapping_settings feature=selection_lock action=save phase=requested locked={locked}"
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_lock_mapping_selection(locked)?;
        Ok(locked)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存锁定当前按键设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(saved) => format!(
            "mapping_settings feature=selection_lock action=save phase=completed terminal_result=passed locked={saved} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "mapping_settings feature=selection_lock action=save phase=completed terminal_result=failed locked={locked} error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 「用户选的输入工具」的唯一来源（`settings.json`，与 `get_voice_input_tool` 同源）。
///
/// 为什么不问平台：`PlatformRuntime` 只有 setter（`set_voice_input_tool` /
/// `restore_voice_input_tool`），没有 getter；平台侧持有的那份本身也始终由
/// `settings.json` 写入（启动装载 + 每次保存），读设置文件不会引入第二份真值。
fn load_voice_input_tool(settings: &SettingsStore) -> Option<VoiceInputTool> {
    settings
        .load()
        .ok()
        .and_then(|settings| settings.voice_input_tool)
}
/// 首次使用向导（Onboarding）状态与进度。落点是 `onboarding.json`（与 settings.json
/// 同目录），迁移与失败日志在 `SettingsStore` 内完成；这里只做 IPC 校验与任务调度。
#[tauri::command]
async fn get_onboarding_state(
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let settings = state.settings.clone();
    match tauri::async_runtime::spawn_blocking(move || settings.ensure_onboarding_state()).await {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("state_read")),
    }
}

#[tauri::command]
async fn save_onboarding_step(
    step: String,
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let Some(step) = onboarding::parse_step(&step) else {
        sayall_windows::gatt_note(
            "onboarding event=step_save phase=completed terminal_result=failed error_domain=validation error_code=unknown_step retryable=true".to_owned(),
        );
        return Err("未知向导步骤".to_owned());
    };
    let settings = state.settings.clone();
    match tauri::async_runtime::spawn_blocking(move || settings.save_onboarding_step(step)).await {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("step_save")),
    }
}

#[tauri::command]
async fn save_onboarding_control_source(
    source: String,
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let Some(source) = onboarding::normalize_control_source(&source) else {
        sayall_windows::gatt_note(
            "onboarding event=control_source_save phase=completed terminal_result=failed error_domain=validation error_code=unknown_control_source retryable=true".to_owned(),
        );
        return Err("未知的控制方式".to_owned());
    };
    let settings = state.settings.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        settings.save_onboarding_control_source(source)
    })
    .await
    {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("control_source_save")),
    }
}

/// 设置页「重新运行设置向导」：只重置向导进度，不清除设备/映射/音频/其他设置。
#[tauri::command]
async fn restart_onboarding(
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let settings = state.settings.clone();
    match tauri::async_runtime::spawn_blocking(move || settings.restart_onboarding()).await {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("restart")),
    }
}

#[tauri::command]
async fn complete_onboarding(
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let settings = state.settings.clone();
    match tauri::async_runtime::spawn_blocking(move || settings.complete_onboarding()).await {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("complete")),
    }
}

/// 跳过重新运行的向导（仅此前完成过向导的用户）：回滚未提交的暂存绑定并返回主界面。
///
/// 回滚后的正式输入工具 / 按住说话快捷键同步推回平台（与暂存同一条链路）。
#[tauri::command]
async fn skip_onboarding(
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let settings = state.settings.clone();
    let platform = state.platform.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        let skipped = settings.skip_onboarding()?;
        match settings.load() {
            Ok(loaded) => platform.restore_voice_input_tool(loaded.voice_input_tool),
            Err(error) => eprintln!("{error}"),
        }
        match settings.load_voice_hold_hotkey() {
            Ok(hotkey) => platform.set_voice_hold_hotkey(hotkey),
            Err(error) => eprintln!("{error}"),
        }
        Ok::<_, String>(skipped)
    })
    .await
    {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("skip")),
    }
}

/// 第⑤步暂存语音绑定：落回滚快照 + 应用正式配置，并把工具/快捷键推给平台。
///
/// 平台应用与 `restore_voice_input_tool` / `set_voice_hold_hotkey` 同一条链路：
#[tauri::command]
async fn stage_onboarding_voice_binding(
    tool: VoiceInputTool,
    hotkey: Option<KeyChord>,
    state: tauri::State<'_, AppState>,
) -> Result<onboarding::OnboardingStateView, String> {
    let settings = state.settings.clone();
    let platform = state.platform.clone();
    match tauri::async_runtime::spawn_blocking(move || {
        let staged = settings.stage_onboarding_voice_binding(tool, hotkey.clone())?;
        platform.restore_voice_input_tool(Some(tool));
        platform.set_voice_hold_hotkey(hotkey);
        Ok::<_, String>(staged)
    })
    .await
    {
        Ok(Ok(value)) => Ok(value.view()),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(onboarding_blocking_failure("binding_stage")),
    }
}

fn onboarding_blocking_failure(event: &str) -> String {
    sayall_windows::gatt_note(format!(
        "onboarding event={event} phase=completed terminal_result=failed error_domain=task error_code=join_failed retryable=true"
    ));
    format!("向导任务失败（{event}）")
}

/// 语音增益（dB，0–24；对齐 Mac 设置页「增益」滑块：0 = 原始音量）。
///
/// 返回的是持久化值（唯一事实来源）；平台运行态由写入路径与启动恢复保持同步。
#[tauri::command]
async fn get_gain_db(state: tauri::State<'_, AppState>) -> Result<f32, String> {
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.load().map(|settings| settings.gain_db)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("读取增益设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(gain_db) => format!(
            "audio_settings feature=gain action=load phase=completed terminal_result=passed gain_db={gain_db}"
        ),
        Err(_) => "audio_settings feature=gain action=load phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true".to_owned(),
    });
    result
}

fn transcript_enabled(settings: &SettingsStore) -> bool {
    match settings.load_local_transcript_history_enabled() {
        Ok(enabled) => enabled,
        Err(_) => {
            sayall_windows::gatt_note(
                "transcript_settings action=load phase=completed result=failed error_domain=settings error_code=load_failed reason=default_off retryable=true".to_owned(),
            );
            false
        }
    }
}

fn transcript_audio_enabled(settings: &SettingsStore) -> bool {
    match settings.load_local_original_audio_recording_enabled() {
        Ok(enabled) => enabled,
        Err(_) => {
            sayall_windows::gatt_note(
                "transcript_settings action=load_audio phase=completed result=failed error_domain=settings error_code=load_failed reason=default_off retryable=true".to_owned(),
            );
            false
        }
    }
}

fn transcript_allowed_applications(settings: &SettingsStore) -> Vec<AllowedTranscriptApplication> {
    match settings.load_local_transcript_allowed_applications() {
        Ok(allowed) => allowed,
        Err(_) => {
            sayall_windows::gatt_note(
                "transcript_settings action=load_allowed phase=completed result=failed error_domain=settings error_code=load_failed reason=default_empty retryable=true".to_owned(),
            );
            Vec::new()
        }
    }
}

fn transcript_snapshot_from_stores(
    settings: &SettingsStore,
    transcripts: &transcripts::TranscriptStore,
) -> transcripts::TranscriptHistorySnapshot {
    transcripts.snapshot(
        transcript_enabled(settings),
        transcript_audio_enabled(settings),
        &transcript_allowed_applications(settings),
    )
}

fn transcript_snapshot(state: &AppState) -> transcripts::TranscriptHistorySnapshot {
    transcript_snapshot_from_stores(&state.settings, &state.transcripts)
}

// ---- 回眸本地历史 ----

#[tauri::command]
async fn get_transcript_history(
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    let settings = state.settings.clone();
    let transcripts = Arc::clone(&state.transcripts);
    tauri::async_runtime::spawn_blocking(move || {
        transcript_snapshot_from_stores(&settings, &transcripts)
    })
    .await
    .map_err(|_| "读取回眸记录失败，请稍后重试。".to_owned())
}

#[tauri::command]
fn set_transcript_history_enabled(
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    state
        .settings
        .save_local_transcript_history_enabled(enabled)
        .map_err(|_| "保存回眸设置失败，请稍后重试".to_owned())?;
    state.platform.set_transcript_capture_enabled(enabled);
    let audio_enabled = transcript_audio_enabled(&state.settings);
    state
        .platform
        .set_transcript_audio_recording_enabled(audio_enabled);
    sayall_windows::gatt_note(format!(
        "transcript_settings action=save phase=completed result=passed enabled={enabled} audio_enabled={audio_enabled}"
    ));
    Ok(transcript_snapshot(&state))
}

#[tauri::command]
fn set_transcript_audio_recording_enabled(
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    if state
        .settings
        .save_local_original_audio_recording_enabled(enabled)
        .is_err()
    {
        sayall_windows::gatt_note(format!(
            "transcript_settings action=save_audio phase=completed result=failed enabled={enabled} reason=settings_save_failed"
        ));
        return Err("保存原始录音设置失败，请稍后重试".to_owned());
    }
    let saved_enabled = transcript_audio_enabled(&state.settings);
    state
        .platform
        .set_transcript_audio_recording_enabled(saved_enabled);
    sayall_windows::gatt_note(format!(
        "transcript_settings action=save_audio phase=completed result=passed enabled={saved_enabled}"
    ));
    Ok(transcript_snapshot(&state))
}

/// 添加一个允许保存回眸历史的 App（来自应用选择器：扫描或文件选择）。
#[tauri::command]
async fn add_transcript_allowed_application(
    name: String,
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    let settings = state.settings.clone();
    let transcript_store = Arc::clone(&state.transcripts);
    let resolve_name = name.clone();
    let resolved = match tauri::async_runtime::spawn_blocking(move || {
        sayall_windows::resolve_transcript_application(&path, &resolve_name)
    })
    .await
    {
        Ok(Ok(resolved)) => resolved,
        Ok(Err(error)) => {
            let reason = if error.contains("回眸不支持记录这个应用") {
                "excluded_application"
            } else {
                "resolve_failed"
            };
            sayall_windows::gatt_note(format!(
                "transcript_settings action=add_allowed_application phase=completed result=failed reason={reason}"
            ));
            return Err(error);
        }
        Err(_) => return Err("识别应用任务失败，请稍后重试".to_owned()),
    };
    let allowlist_guard = state
        .transcript_allowlist_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut allowed = transcript_allowed_applications(&state.settings);
    let mut entry = resolved.clone().into_allowed(&name);
    let mut remaining = Vec::with_capacity(allowed.len() + 1);
    for application in allowed.drain(..) {
        if sayall_core::transcripts::allowed_transcript_applications_overlap(&application, &entry) {
            entry =
                sayall_core::transcripts::merge_allowed_transcript_application(application, entry);
        } else {
            remaining.push(application);
        }
    }
    remaining.push(entry);
    if settings
        .save_local_transcript_allowed_applications(remaining)
        .is_err()
    {
        sayall_windows::gatt_note(
            "transcript_settings action=add_allowed_application phase=completed result=failed reason=settings_save_failed"
                .to_owned(),
        );
        return Err("保存允许的应用失败，请稍后重试".to_owned());
    }
    if let Some(icon) = resolved.icon_png.as_deref() {
        let _ = transcript_store.write_icon(&resolved.application_key, icon);
    }
    state
        .platform
        .set_transcript_allowed_applications(transcript_allowed_applications(&state.settings));
    sayall_windows::gatt_note(
        "transcript_settings action=add_allowed_application phase=completed result=passed"
            .to_owned(),
    );
    let snapshot = transcript_snapshot(&state);
    drop(allowlist_guard);
    Ok(snapshot)
}

/// 从允许列表移除 App，并把该 App 的全部文字记录与原始录音移到回收站。
#[tauri::command]
fn remove_transcript_allowed_application(
    identity_hash: String,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    let identity_hash = identity_hash.trim().to_ascii_lowercase();
    if !sayall_core::is_valid_application_identity_hash(&identity_hash) {
        return Err("应用身份不合法".to_owned());
    }
    // 先移出允许列表并同步运行态（停止后续读取/保存并取消进行中的会话），
    // 再删除该 App 的历史；这样即使删除失败也不会继续记录已移除的 App。
    let allowlist_guard = state
        .transcript_allowlist_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut allowed = transcript_allowed_applications(&state.settings);
    let removed_entry = allowed
        .iter()
        .find(|application| application.identity_hash == identity_hash)
        .cloned();
    let identity_hashes: Vec<String> = removed_entry
        .as_ref()
        .map(|entry| {
            entry
                .all_identity_hashes()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|hashes| !hashes.is_empty())
        .unwrap_or_else(|| vec![identity_hash.clone()]);
    allowed.retain(|application| application.identity_hash != identity_hash);
    if state
        .settings
        .save_local_transcript_allowed_applications(allowed)
        .is_err()
    {
        sayall_windows::gatt_note(
            "transcript_settings action=remove_allowed_application phase=completed result=failed reason=settings_save_failed"
                .to_owned(),
        );
        return Err("保存允许的应用失败，请稍后重试".to_owned());
    }
    state
        .platform
        .set_transcript_allowed_applications(transcript_allowed_applications(&state.settings));
    if state
        .transcripts
        .delete_application_identity(&identity_hashes)
        .is_err()
    {
        sayall_windows::gatt_note(
            "transcript_settings action=remove_allowed_application phase=completed result=failed reason=delete_failed"
                .to_owned(),
        );
        return Err("删除这个应用的回眸记录失败，请稍后重试".to_owned());
    }
    sayall_windows::gatt_note(
        "transcript_settings action=remove_allowed_application phase=completed result=passed"
            .to_owned(),
    );
    let snapshot = transcript_snapshot(&state);
    drop(allowlist_guard);
    Ok(snapshot)
}

#[tauri::command]
fn get_transcript_audio(
    session_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let started = std::time::Instant::now();
    match state.transcripts.read_recording(&session_id) {
        Ok(bytes) => {
            let bytes_len = bytes.len();
            sayall_windows::gatt_note(format!(
                "transcript_archive action=read_audio phase=completed result=passed bytes={bytes_len} elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Ok(format!(
                "data:audio/wav;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(bytes)
            ))
        }
        Err(error) => {
            sayall_windows::gatt_note(format!(
                "transcript_archive action=read_audio phase=completed result=failed reason=read_failed elapsed_ms={}",
                started.elapsed().as_millis()
            ));
            Err(error)
        }
    }
}

#[tauri::command]
fn export_transcript_audio(
    session_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let path = match sayall_windows::file_dialog::pick_audio_export_path() {
        Ok(Some(path)) => path,
        Ok(None) => {
            sayall_windows::gatt_note(
                "transcript_archive action=export_audio phase=completed result=cancelled"
                    .to_owned(),
            );
            return Ok(false);
        }
        Err(error) => {
            sayall_windows::gatt_note(
                "transcript_archive action=export_audio phase=completed result=failed reason=dialog_failed"
                    .to_owned(),
            );
            return Err(error);
        }
    };
    if state
        .transcripts
        .export_recording(&session_id, &path)
        .is_err()
    {
        sayall_windows::gatt_note(
            "transcript_archive action=export_audio phase=completed result=failed reason=copy_failed"
                .to_owned(),
        );
        return Err("导出原始录音失败，请稍后重试".to_owned());
    }
    sayall_windows::gatt_note(
        "transcript_archive action=export_audio phase=completed result=passed".to_owned(),
    );
    Ok(true)
}

#[tauri::command]
fn delete_transcript_recording(
    session_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    let removed = state.transcripts.delete_recording(&session_id).map_err(|_| {
        sayall_windows::gatt_note(
            "transcript_archive action=delete_recording phase=completed result=failed reason=trash_failed"
                .to_owned(),
        );
        "删除原始录音失败，请稍后重试".to_owned()
    })?;
    sayall_windows::gatt_note(format!(
        "transcript_archive action=delete_recording phase=completed result={} removed={removed}",
        if removed { "passed" } else { "skipped" }
    ));
    Ok(transcript_snapshot(&state))
}

#[tauri::command]
fn delete_transcript(
    record_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    state
        .transcripts
        .delete_record(&record_id)
        .map_err(|_| "删除回眸记录失败，请稍后重试".to_owned())?;
    sayall_windows::gatt_note(
        "transcript_archive action=delete_record phase=completed result=passed".to_owned(),
    );
    Ok(transcript_snapshot(&state))
}

#[tauri::command]
fn delete_all_transcripts(
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    state
        .transcripts
        .delete_all()
        .map_err(|_| "删除全部回眸记录失败，请稍后重试".to_owned())?;
    sayall_windows::gatt_note(
        "transcript_archive action=delete_all phase=completed result=passed".to_owned(),
    );
    Ok(transcript_snapshot(&state))
}

#[tauri::command]
async fn set_gain_db(gain_db: f32, state: tauri::State<'_, AppState>) -> Result<f32, String> {
    let started = std::time::Instant::now();
    let settings = state.settings.clone();
    let platform = state.platform.clone();
    sayall_windows::gatt_note(format!(
        "audio_settings feature=gain action=save phase=requested gain_db={gain_db}"
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        let saved = settings.save_gain_db(gain_db)?;
        // 推给平台：BLE 工作线程每批音频前读取，改动从下一批音频生效。
        platform.set_gain_db(saved);
        Ok(saved)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存增益设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(saved) => format!(
            "audio_settings feature=gain action=save phase=completed terminal_result=passed gain_db={saved} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "audio_settings feature=gain action=save phase=completed terminal_result=failed gain_db={gain_db} error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// Vokie 安装检测的返回体（连接页用它决定显示官网入口还是“没有运行”提示）。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct VokieInstallationSnapshot {
    installed: bool,
    running: bool,
}

pub(crate) fn voice_input_tool_name(tool: Option<VoiceInputTool>) -> &'static str {
    match tool {
        Some(VoiceInputTool::Vokie) => "vokie",
        Some(VoiceInputTool::Typeless) => "typeless",
        Some(VoiceInputTool::Other) => "other",
        None => "unset",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolDetectSnapshot {
    Failed,
    Observed { installed: bool, running: bool },
}

fn tool_detect_slot(
    slot: &'static std::sync::OnceLock<std::sync::Mutex<Option<ToolDetectSnapshot>>>,
) -> &'static std::sync::Mutex<Option<ToolDetectSnapshot>> {
    slot.get_or_init(|| std::sync::Mutex::new(None))
}

fn tool_detect_should_log(
    slot: &'static std::sync::OnceLock<std::sync::Mutex<Option<ToolDetectSnapshot>>>,
    current: ToolDetectSnapshot,
    quiet: bool,
) -> bool {
    let mut guard = tool_detect_slot(slot)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let changed = *guard != Some(current);
    *guard = Some(current);
    !quiet || changed
}

/// Vokie 安装 / 运行检测（连接页“选择输入工具”→“Vokie”卡片）。
///
/// `installed` 决定显示官网入口，`running` 决定提示“没有运行”——右键 Alt 冲突的
/// 判据是“在跑”（没运行就不会响应遥控器按键，2026-10-01 Andy 提出的冲突点）。
///
/// 只读：不启动 Vokie、不读它的配置。日志只记结果与命中的判据标签（source），
/// **绝不记路径**（隐私红线）。`quiet=true` 时只在结果变化时记日志（页面轮询）。
#[tauri::command]
async fn get_vokie_installation(quiet: bool) -> VokieInstallationSnapshot {
    static VOKIE_SLOT: std::sync::OnceLock<std::sync::Mutex<Option<ToolDetectSnapshot>>> =
        std::sync::OnceLock::new();
    let result = match tauri::async_runtime::spawn_blocking(sayall_windows::vokie::detect).await {
        Ok(installation) => installation,
        Err(_) => {
            if tool_detect_should_log(&VOKIE_SLOT, ToolDetectSnapshot::Failed, quiet) {
                sayall_windows::gatt_note(
                    "voice_input_tool feature=vokie_install action=detect phase=completed terminal_result=failed installed=false source=task_failed error_domain=task error_code=join_failed retryable=true"
                        .to_owned(),
                );
            }
            return VokieInstallationSnapshot {
                installed: false,
                running: false,
            };
        }
    };
    if tool_detect_should_log(
        &VOKIE_SLOT,
        ToolDetectSnapshot::Observed {
            installed: result.installed,
            running: result.running,
        },
        quiet,
    ) {
        sayall_windows::gatt_note(format!(
            "voice_input_tool feature=vokie_install action=detect phase=completed terminal_result=passed installed={} running={} source={}",
            result.installed,
            result.running,
            result.source_label()
        ));
    }
    VokieInstallationSnapshot {
        installed: result.installed,
        running: result.running,
    }
}

/// Typeless 是否正在运行（连接页/向导冲突提示）。
///
/// 只读进程名，不读路径、不读 Typeless 配置；日志不记路径。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct TypelessRunningSnapshot {
    running: bool,
}

#[tauri::command]
async fn get_typeless_running() -> TypelessRunningSnapshot {
    let (running, failed) =
        match tauri::async_runtime::spawn_blocking(sayall_windows::typeless_process::running).await
        {
            Ok(running) => (running, false),
            Err(_) => (false, true),
        };
    sayall_windows::gatt_note(if failed {
        "voice_input_tool feature=typeless_running action=detect phase=completed terminal_result=failed running=false error_domain=task error_code=join_failed retryable=true".to_owned()
    } else {
        format!(
            "voice_input_tool feature=typeless_running action=detect phase=completed terminal_result=passed running={running}"
        )
    });
    TypelessRunningSnapshot { running }
}

/// Typeless 安装 / 运行检测（连接页与向导的「Typeless」卡片）。
///
/// `installed` 决定显示官网入口还是「打开 Typeless」；`running` 决定提示
/// “没有运行”。只读公开安装登记与进程名，不读路径、配置；日志不记路径。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct TypelessInstallationSnapshot {
    installed: bool,
    running: bool,
}

#[tauri::command]
async fn get_typeless_installation(quiet: bool) -> TypelessInstallationSnapshot {
    static TYPELESS_SLOT: std::sync::OnceLock<std::sync::Mutex<Option<ToolDetectSnapshot>>> =
        std::sync::OnceLock::new();
    let result = match tauri::async_runtime::spawn_blocking(
        sayall_windows::typeless_process::detect,
    )
    .await
    {
        Ok(installation) => installation,
        Err(_) => {
            if tool_detect_should_log(&TYPELESS_SLOT, ToolDetectSnapshot::Failed, quiet) {
                sayall_windows::gatt_note(
                        "voice_input_tool feature=typeless_install action=detect phase=completed terminal_result=failed installed=false running=false source=task_failed error_domain=task error_code=join_failed retryable=true"
                            .to_owned(),
                    );
            }
            return TypelessInstallationSnapshot {
                installed: false,
                running: false,
            };
        }
    };
    if tool_detect_should_log(
        &TYPELESS_SLOT,
        ToolDetectSnapshot::Observed {
            installed: result.installed,
            running: result.running,
        },
        quiet,
    ) {
        sayall_windows::gatt_note(format!(
            "voice_input_tool feature=typeless_install action=detect phase=completed terminal_result=passed installed={} running={} source={}",
            result.installed,
            result.running,
            result.source_label()
        ));
    }
    TypelessInstallationSnapshot {
        installed: result.installed,
        running: result.running,
    }
}

/// 退出冲突工具的返回体：只含进程计数，不含进程名、PID 或路径。
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolQuitSnapshot {
    matched: usize,
    terminated: usize,
    access_denied: usize,
    failed: usize,
}

impl From<sayall_windows::vokie::QuitProcessesResult> for ToolQuitSnapshot {
    fn from(result: sayall_windows::vokie::QuitProcessesResult) -> Self {
        Self {
            matched: result.matched,
            terminated: result.terminated,
            access_denied: result.access_denied,
            failed: result.failed,
        }
    }
}

fn quit_terminal_result(result: &sayall_windows::vokie::QuitProcessesResult) -> &'static str {
    if result.matched == 0 {
        "not_running"
    } else if result.terminated == result.matched {
        "passed"
    } else {
        "failed"
    }
}

/// 打开 Vokie（连接页第 ② 步「打开 Vokie」按钮，2026-10-01 Andy 需求：
/// 装了但没运行时，让用户一键把它叫起来）。
///
/// 只启动、不改它的配置；只记结果、**不记路径**（隐私红线）。
#[tauri::command]
async fn launch_vokie() -> Result<(), String> {
    let result = tauri::async_runtime::spawn_blocking(sayall_windows::vokie::launch)
        .await
        .map_err(|error| format!("打开 Vokie 任务失败：{error}"))
        .and_then(|inner| inner);
    sayall_windows::gatt_note(match &result {
        Ok(()) => "voice_input_tool feature=vokie_launch action=launch phase=completed terminal_result=passed trigger=connection_page".to_owned(),
        Err(_) => "voice_input_tool feature=vokie_launch action=launch phase=completed terminal_result=failed error_domain=process error_code=launch_failed retryable=true".to_owned(),
    });
    result
}

/// 打开 Typeless（选择 Typeless 但它没运行时，让用户一键启动）。
///
/// 只启动、不改它的配置；只记结果、**不记路径**（隐私红线）。
#[tauri::command]
async fn launch_typeless() -> Result<(), String> {
    let result = tauri::async_runtime::spawn_blocking(sayall_windows::typeless_process::launch)
        .await
        .map_err(|error| format!("打开 Typeless 任务失败：{error}"))
        .and_then(|inner| inner);
    sayall_windows::gatt_note(match &result {
        Ok(()) => "voice_input_tool feature=typeless_launch action=launch phase=completed terminal_result=passed trigger=connection_page".to_owned(),
        Err(_) => "voice_input_tool feature=typeless_launch action=launch phase=completed terminal_result=failed error_domain=process error_code=launch_failed retryable=true".to_owned(),
    });
    result
}

/// 退出 Vokie（连接页冲突卡「退出 Vokie」按钮）。
///
/// 只结束精确匹配 `Vokie.exe` 的同用户进程；不请求提权，不读路径、
/// 配置或窗口内容。失败计数回给界面，由界面提示手动退出。
#[tauri::command]
async fn quit_vokie() -> Result<ToolQuitSnapshot, String> {
    let result = tauri::async_runtime::spawn_blocking(sayall_windows::vokie::quit)
        .await
        .map_err(|error| format!("退出 Vokie 任务失败：{error}"))?;
    match result {
        Ok(result) => {
            sayall_windows::gatt_note(format!(
                "voice_input_tool feature=vokie action=quit phase=completed terminal_result={} matched={} terminated={} access_denied={} failed={}",
                quit_terminal_result(&result),
                result.matched,
                result.terminated,
                result.access_denied,
                result.failed
            ));
            Ok(result.into())
        }
        Err(error) => {
            sayall_windows::gatt_note(
                "voice_input_tool feature=vokie action=quit phase=completed terminal_result=failed error_domain=process error_code=quit_failed retryable=true".to_owned(),
            );
            Err(error)
        }
    }
}

/// 退出 Typeless（连接页冲突卡「退出 Typeless」按钮）。
///
/// 只结束精确匹配 `Typeless.exe` 的同用户进程；不请求提权，不读路径、
/// 配置或窗口内容。失败计数回给界面，由界面提示手动退出。
#[tauri::command]
async fn quit_typeless() -> Result<ToolQuitSnapshot, String> {
    let result = tauri::async_runtime::spawn_blocking(sayall_windows::typeless_process::quit)
        .await
        .map_err(|error| format!("退出 Typeless 任务失败：{error}"))?;
    match result {
        Ok(result) => {
            sayall_windows::gatt_note(format!(
                "voice_input_tool feature=typeless action=quit phase=completed terminal_result={} matched={} terminated={} access_denied={} failed={}",
                quit_terminal_result(&result),
                result.matched,
                result.terminated,
                result.access_denied,
                result.failed
            ));
            Ok(result.into())
        }
        Err(error) => {
            sayall_windows::gatt_note(
                "voice_input_tool feature=typeless action=quit phase=completed terminal_result=failed error_domain=process error_code=quit_failed retryable=true".to_owned(),
            );
            Err(error)
        }
    }
}

/// 「其他工具」面板记住的按键（2026-10-01 Andy 反馈：选了「不按键 / 左 Alt」
/// 后切去语音输入工具再切回「其他工具」，会退回默认右 Alt）。
///
/// 返回 `null` = 从未选过（调用方保持现状）；`[]` = 明确选了「不按键」。
#[tauri::command]
async fn get_other_voice_hotkey(
    state: tauri::State<'_, AppState>,
) -> Result<Option<Vec<sayall_windows::send_input::KeyCode>>, String> {
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.load_other_voice_hotkey()
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("读取「其他工具」按键记忆任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(keys) => format!(
            "shortcut_settings feature=other_voice_hotkey action=load phase=completed terminal_result=passed chosen={} key_count={}",
            keys.is_some(),
            keys.as_ref().map(|keys| keys.len()).unwrap_or(0)
        ),
        Err(_) => "shortcut_settings feature=other_voice_hotkey action=load phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true".to_owned(),
    });
    result
}

#[tauri::command]
async fn set_other_voice_hotkey(
    keys: Option<Vec<sayall_windows::send_input::KeyCode>>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<Vec<sayall_windows::send_input::KeyCode>>, String> {
    let settings = state.settings.clone();
    let result =
        match tauri::async_runtime::spawn_blocking(move || settings.save_other_voice_hotkey(keys))
            .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("保存「其他工具」按键记忆任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(keys) => format!(
            "shortcut_settings feature=other_voice_hotkey action=save phase=completed terminal_result=passed chosen={} key_count={}",
            keys.is_some(),
            keys.as_ref().map(|keys| keys.len()).unwrap_or(0)
        ),
        Err(_) => "shortcut_settings feature=other_voice_hotkey action=save phase=completed terminal_result=failed error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true".to_owned(),
    });
    result
}

#[tauri::command]
async fn get_voice_tool_hotkey(
    tool: sayall_core::VoiceInputTool,
    state: tauri::State<'_, AppState>,
) -> Result<Option<Vec<sayall_windows::send_input::KeyCode>>, String> {
    let tool_name = voice_input_tool_name(Some(tool));
    let settings = state.settings.clone();
    let result =
        match tauri::async_runtime::spawn_blocking(move || settings.load_voice_tool_hotkey(tool))
            .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("读取语音工具快捷键记忆任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(keys) => format!(
            "shortcut_settings feature=voice_tool_hotkey action=load phase=completed terminal_result=passed tool={tool_name} chosen={} key_count={}",
            keys.is_some(),
            keys.as_ref().map(|keys| keys.len()).unwrap_or(0)
        ),
        Err(_) => format!(
            "shortcut_settings feature=voice_tool_hotkey action=load phase=completed terminal_result=failed tool={tool_name} error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true"
        ),
    });
    result
}

#[tauri::command]
async fn set_voice_tool_hotkey(
    tool: sayall_core::VoiceInputTool,
    keys: Vec<sayall_windows::send_input::KeyCode>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<sayall_windows::send_input::KeyCode>, String> {
    if let Some(message) = voice_session_edit_rejected(state.platform.as_ref(), "voice_tool_hotkey")
    {
        return Err(message);
    }
    let tool_name = voice_input_tool_name(Some(tool));
    let key_count = keys.len();
    let started = std::time::Instant::now();
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_voice_tool_hotkey(tool, keys)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存语音工具快捷键记忆任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(_) => format!(
            "shortcut_settings feature=voice_tool_hotkey action=save phase=completed terminal_result=passed tool={tool_name} key_count={key_count} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=voice_tool_hotkey action=save phase=completed terminal_result=failed tool={tool_name} key_count={key_count} error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 「其他工具」自定义组合键：当前生效值与工具记忆原子保存。
#[tauri::command]
async fn save_other_voice_shortcut(
    hotkey: Option<KeyChord>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<KeyChord>, String> {
    if let Some(message) =
        voice_session_edit_rejected(state.platform.as_ref(), "other_voice_shortcut")
    {
        return Err(message);
    }
    let started = std::time::Instant::now();
    let enabled = hotkey.is_some();
    let key_count = hotkey.as_ref().map(|chord| chord.keys.len()).unwrap_or(0);
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=other_voice_shortcut action=save phase=requested enabled={enabled} key_count={key_count}"
    ));
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        let saved = settings.save_other_voice_shortcut(hotkey)?;
        platform.set_voice_hold_hotkey(saved.clone());
        Ok(saved)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存「其他工具」快捷键任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(_) => format!(
            "shortcut_settings feature=other_voice_shortcut action=save phase=completed terminal_result=passed enabled={enabled} key_count={key_count} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=other_voice_shortcut action=save phase=completed terminal_result=failed enabled={enabled} key_count={key_count} error_domain=settings error_code=save_failed reason=validation_or_persistence_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 常用语音快捷键里用户自定义的组合列表。
#[tauri::command]
async fn get_voice_custom_shortcuts(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<KeyChord>, String> {
    let settings = state.settings.clone();
    let result =
        match tauri::async_runtime::spawn_blocking(move || settings.load_voice_custom_shortcuts())
            .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("读取自定义语音快捷键任务失败：{error}")),
        };
    sayall_windows::gatt_note(match &result {
        Ok(shortcuts) => format!(
            "shortcut_settings feature=voice_custom_shortcuts action=load phase=completed terminal_result=passed count={}",
            shortcuts.len()
        ),
        Err(_) => "shortcut_settings feature=voice_custom_shortcuts action=load phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true".to_owned(),
    });
    result
}

#[tauri::command]
async fn set_voice_custom_shortcuts(
    shortcuts: Vec<KeyChord>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<KeyChord>, String> {
    if let Some(message) =
        voice_session_edit_rejected(state.platform.as_ref(), "voice_custom_shortcuts")
    {
        return Err(message);
    }
    let started = std::time::Instant::now();
    let input_count = shortcuts.len();
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=voice_custom_shortcuts action=save phase=requested count={input_count}"
    ));
    let settings = state.settings.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_voice_custom_shortcuts(shortcuts)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存自定义语音快捷键任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(shortcuts) => format!(
            "shortcut_settings feature=voice_custom_shortcuts action=save phase=completed terminal_result=passed count={} elapsed_ms={}",
            shortcuts.len(),
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "shortcut_settings feature=voice_custom_shortcuts action=save phase=completed terminal_result=failed count={input_count} error_domain=settings error_code=save_failed reason=validation_or_persistence_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

#[derive(PartialEq, Eq)]
enum InputMethodListSnapshot {
    Ok {
        methods: Vec<(String, String)>,
        active_id: Option<String>,
    },
    Err,
}

fn input_method_list_snapshot_slot() -> &'static std::sync::Mutex<Option<InputMethodListSnapshot>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<InputMethodListSnapshot>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

fn input_method_list_snapshot(
    list: &sayall_windows::ime_switch::InputMethodList,
) -> InputMethodListSnapshot {
    InputMethodListSnapshot::Ok {
        methods: list
            .methods
            .iter()
            .map(|method| (method.id.clone(), method.name.clone()))
            .collect(),
        active_id: list.active_id.clone(),
    }
}

/// 已安装输入法列表（自动切换输入法下拉框数据源）。
#[tauri::command]
async fn list_voice_input_methods(
    quiet: bool,
) -> Result<sayall_windows::ime_switch::InputMethodList, String> {
    let started = std::time::Instant::now();
    let result =
        match tauri::async_runtime::spawn_blocking(sayall_windows::ime_switch::list_input_methods)
            .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("读取输入法列表任务失败：{error}")),
        };
    let current = match &result {
        Ok(list) => input_method_list_snapshot(list),
        Err(_) => InputMethodListSnapshot::Err,
    };
    let changed = {
        let mut slot = input_method_list_snapshot_slot()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = slot.as_ref() != Some(&current);
        *slot = Some(current);
        changed
    };
    if !quiet || changed {
        let action = if quiet { "sync" } else { "list" };
        sayall_windows::gatt_note(match &result {
            Ok(list) => format!(
                "ime_auto_switch feature=list action={action} phase=completed terminal_result=passed count={} changed={changed} elapsed_ms={}",
                list.methods.len(),
                started.elapsed().as_millis()
            ),
            Err(_) => format!(
                "ime_auto_switch feature=list action={action} phase=completed terminal_result=failed error_domain=tsf error_code=list_failed retryable=true changed={changed} elapsed_ms={}",
                started.elapsed().as_millis()
            ),
        });
    }
    result
}

#[tauri::command]
async fn get_auto_switch_input_method(
    state: tauri::State<'_, AppState>,
) -> Result<sayall_windows::ime_switch::AutoSwitchConfig, String> {
    let settings = state.settings.clone();
    match tauri::async_runtime::spawn_blocking(move || settings.load()).await {
        Ok(Ok(loaded)) => Ok(sayall_windows::ime_switch::AutoSwitchConfig {
            enabled: loaded.auto_switch_input_method_enabled,
            target_id: loaded.auto_switch_input_method_target,
            restore: loaded.auto_switch_input_method_restore,
        }),
        Ok(Err(error)) => Err(error),
        Err(error) => Err(format!("读取自动切换输入法设置任务失败：{error}")),
    }
}

#[tauri::command]
async fn set_auto_switch_input_method(
    enabled: bool,
    target_id: Option<String>,
    restore: bool,
    state: tauri::State<'_, AppState>,
) -> Result<sayall_windows::ime_switch::AutoSwitchConfig, String> {
    if let Some(message) = voice_session_edit_rejected(state.platform.as_ref(), "ime_auto_switch") {
        return Err(message);
    }
    let started = std::time::Instant::now();
    let target_id = target_id
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let config = sayall_windows::ime_switch::AutoSwitchConfig {
        enabled,
        target_id,
        restore,
    };
    sayall_windows::gatt_note(format!(
        "ime_auto_switch feature=settings action=save phase=requested enabled={enabled} target_set={} restore={restore}",
        config.target_id.is_some()
    ));
    let settings = state.settings.clone();
    let platform = state.platform.clone();
    let saved = config.clone();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_auto_switch_input_method(
            saved.enabled,
            saved.target_id.clone(),
            saved.restore,
        )?;
        platform.set_auto_switch_input_method(
            saved.enabled,
            saved.target_id.clone(),
            saved.restore,
        );
        Ok::<_, String>(saved)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存自动切换输入法设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(saved) => format!(
            "ime_auto_switch feature=settings action=save phase=completed terminal_result=passed enabled={} target_set={} restore={} elapsed_ms={}",
            saved.enabled,
            saved.target_id.is_some(),
            saved.restore,
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "ime_auto_switch feature=settings action=save phase=completed terminal_result=failed enabled={enabled} target_set={} restore={restore} error_domain=settings error_code=save_failed retryable=true elapsed_ms={}",
            config.target_id.is_some(),
            started.elapsed().as_millis()
        ),
    });
    result
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrontendDiagnosticEvent {
    event: String,
    phase: String,
    result: String,
    reason: String,
    /// 稳定 token 字段（向导等结构式日志用）：逐字校验，非法值记为 invalid。
    #[serde(default)]
    step: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    detail: Option<String>,
    elapsed_ms: u64,
}

#[tauri::command]
fn report_frontend_event(
    app: tauri::AppHandle,
    report: FrontendDiagnosticEvent,
    state: tauri::State<'_, AppState>,
) {
    // 先同步观测一次运行态：onboarding 语音事件要求音频设备类型，不能只等
    // 前端下一次 1 秒轮询，否则首条事件可能被语义过滤器丢弃。
    let app_version = app.package_info().version.to_string();
    let platform = state.platform.snapshot();
    state
        .diagnostic_upload
        .observe_runtime(&app_version, &platform, capture_health());
    state.diagnostic_upload.record_frontend_voice_attempt(
        &report.event,
        &report.phase,
        &report.result,
        &report.reason,
        report.elapsed_ms,
    );
    let mut tokens = String::new();
    for (name, value) in [
        ("step", report.step.as_deref()),
        ("code", report.code.as_deref()),
        ("detail", report.detail.as_deref()),
    ] {
        if let Some(value) = value {
            tokens.push(' ');
            tokens.push_str(name);
            tokens.push('=');
            tokens.push_str(diagnostic_token(value));
        }
    }
    sayall_windows::gatt_note(format!(
        "frontend event={} phase={} result={} reason={}{tokens} elapsed_ms={}",
        diagnostic_token(&report.event),
        diagnostic_token(&report.phase),
        diagnostic_token(&report.result),
        diagnostic_token(&report.reason),
        report.elapsed_ms
    ));
}

fn diagnostic_token(value: &str) -> &str {
    if !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        value
    } else {
        "invalid"
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VoiceInputLogEvent {
    kind: String,
    #[serde(default)]
    phase: Option<String>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    previous_tool: Option<String>,
    #[serde(default)]
    current_tool: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    trigger: Option<String>,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    target_configured: Option<bool>,
    #[serde(default)]
    target_available: Option<String>,
}

fn allowlisted_token<'a>(value: Option<&'a str>, allowed: &[&'a str]) -> Option<&'a str> {
    value.filter(|candidate| allowed.contains(candidate))
}

/// 语音输入页的脱敏结构化日志：切换快捷键提示阶段与输入源目录刷新。
/// 调用方只传枚举 token、计数和布尔值，不传输入法名称、ID 或用户文字。
#[tauri::command]
fn report_voice_input_event(event: VoiceInputLogEvent) {
    const TOOLS: &[&str] = &["other", "vokie", "typeless"];
    match event.kind.as_str() {
        "switch_hint" => {
            let Some(phase) = allowlisted_token(
                event.phase.as_deref(),
                &[
                    "presented",
                    "suppressed",
                    "expanded",
                    "collapsed",
                    "dismissed",
                ],
            ) else {
                return;
            };
            let Some(subject) =
                allowlisted_token(event.subject.as_deref(), &["tool", "input_source"])
            else {
                return;
            };
            let mut line = format!("VOICE INPUT switch_hint phase={phase} kind={subject}");
            if let Some(previous) = allowlisted_token(event.previous_tool.as_deref(), TOOLS) {
                line.push_str(&format!(" previous_tool={previous}"));
            }
            if let Some(current) = allowlisted_token(event.current_tool.as_deref(), TOOLS) {
                line.push_str(&format!(" current_tool={current}"));
            }
            if let Some(reason) =
                allowlisted_token(event.reason.as_deref(), &["already_dismissed", "close"])
            {
                line.push_str(&format!(" reason={reason}"));
            }
            sayall_windows::gatt_note(line);
        }
        "source_catalog" => {
            let trigger = allowlisted_token(
                event.trigger.as_deref(),
                &[
                    "appear",
                    "foreground",
                    "auto_switch_toggle",
                    "menu_open",
                    "enabled_sources_changed",
                    "auto_sync",
                ],
            )
            .unwrap_or("unknown");
            let count = event.count.unwrap_or(0).min(999);
            let target_configured = event.target_configured.unwrap_or(false);
            let target_available = allowlisted_token(
                event.target_available.as_deref(),
                &["true", "false", "none"],
            )
            .unwrap_or("none");
            sayall_windows::gatt_note(format!(
                "VOICE INPUT source_catalog refresh trigger={trigger} count={count} target_configured={target_configured} target_available={target_available}"
            ));
        }
        _ => {}
    }
}

#[tauri::command]
async fn get_theme_preference(
    operation_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ThemePreference, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    let operation_id = sanitized_theme_operation_id(&operation_id);
    sayall_windows::gatt_note(format!(
        "theme_preference operation_id={operation_id} action=load phase=requested"
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.load().map(|settings| settings.theme_preference)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("读取外观设置任务失败：{error}")),
    };
    match &result {
        Ok(preference) => sayall_windows::gatt_note(format!(
            "theme_preference operation_id={operation_id} action=load phase=persisted result=passed preference={} elapsed_ms={}",
            theme_preference_name(*preference),
            started.elapsed().as_millis()
        )),
        Err(_) => sayall_windows::gatt_note(format!(
            "theme_preference operation_id={operation_id} action=load phase=persisted result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        )),
    }
    result
}

#[tauri::command]
async fn set_theme_preference(
    preference: ThemePreference,
    operation_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ThemePreference, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    let operation_id = sanitized_theme_operation_id(&operation_id);
    sayall_windows::gatt_note(format!(
        "theme_preference operation_id={operation_id} action=save phase=requested preference={}",
        theme_preference_name(preference)
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_theme_preference(preference)?;
        Ok(preference)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存外观设置任务失败：{error}")),
    };
    match &result {
        Ok(saved) => sayall_windows::gatt_note(format!(
            "theme_preference operation_id={operation_id} action=save phase=persisted result=passed preference={} elapsed_ms={}",
            theme_preference_name(*saved),
            started.elapsed().as_millis()
        )),
        Err(_) => sayall_windows::gatt_note(format!(
            "theme_preference operation_id={operation_id} action=save phase=persisted result=failed preference={} error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
            theme_preference_name(preference),
            started.elapsed().as_millis()
        )),
    }
    result
}

#[tauri::command]
async fn get_application_language(
    operation_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<AppLanguage, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    let operation_id = sanitized_theme_operation_id(&operation_id);
    sayall_windows::gatt_note(format!(
        "application_language operation_id={operation_id} action=load phase=requested"
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings
            .load()
            .map(|settings| settings.application_language)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("读取应用语言设置任务失败：{error}")),
    };
    match &result {
        Ok(language) => sayall_windows::gatt_note(format!(
            "application_language operation_id={operation_id} action=load phase=persisted result=passed preference={} elapsed_ms={}",
            app_language_name(*language),
            started.elapsed().as_millis()
        )),
        Err(_) => sayall_windows::gatt_note(format!(
            "application_language operation_id={operation_id} action=load phase=persisted result=failed error_domain=settings error_code=load_failed reason=settings_load_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        )),
    }
    result
}

#[tauri::command]
async fn set_application_language(
    app: tauri::AppHandle,
    language: AppLanguage,
    operation_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<AppLanguage, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    let operation_id = sanitized_theme_operation_id(&operation_id);
    sayall_windows::gatt_note(format!(
        "application_language operation_id={operation_id} action=save phase=requested preference={}",
        app_language_name(language)
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_application_language(language)?;
        Ok(language)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存应用语言设置任务失败：{error}")),
    };
    match &result {
        Ok(saved) => {
            #[cfg(windows)]
            apply_native_language(&app, *saved);
            sayall_windows::gatt_note(format!(
                "application_language operation_id={operation_id} action=save phase=persisted result=passed preference={} elapsed_ms={}",
                app_language_name(*saved),
                started.elapsed().as_millis()
            ));
        }
        Err(_) => sayall_windows::gatt_note(format!(
            "application_language operation_id={operation_id} action=save phase=persisted result=failed preference={} error_domain=settings error_code=save_failed reason=settings_save_failed retryable=true elapsed_ms={}",
            app_language_name(language),
            started.elapsed().as_millis()
        )),
    }
    result
}

#[tauri::command]
async fn get_open_window_at_launch(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings
            .load()
            .map(|settings| settings.open_window_at_launch)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("读取启动页面设置任务失败：{error}")),
    };
    match &result {
        Ok(enabled) => sayall_windows::gatt_note(format!(
            "startup feature=open_window_at_launch action=load terminal_result=passed enabled={enabled} elapsed_ms={}",
            started.elapsed().as_millis()
        )),
        Err(_) => sayall_windows::gatt_note(format!(
            "startup feature=open_window_at_launch action=load terminal_result=failed error_domain=settings error_code=load_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        )),
    }
    result
}

#[tauri::command]
async fn set_open_window_at_launch(
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let settings = state.settings.clone();
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "startup feature=open_window_at_launch action=save phase=requested enabled={enabled}"
    ));
    let result = match tauri::async_runtime::spawn_blocking(move || {
        settings.save_open_window_at_launch(enabled)?;
        Ok(enabled)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("保存启动页面设置任务失败：{error}")),
    };
    sayall_windows::gatt_note(match &result {
        Ok(enabled) => format!(
            "startup feature=open_window_at_launch action=save phase=completed terminal_result=passed enabled={enabled} elapsed_ms={}",
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "startup feature=open_window_at_launch action=save phase=completed terminal_result=failed error_domain=settings error_code=save_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

/// 本次启动前刚完成更新时的版本号；没有则返回 `null`。
///
/// 对齐 Mac `showUpdateCompletedAlert`：只在更新后的第一次启动提示一次。
/// 前端取走后清空——同一次运行里再挂载页面不会重复弹。
#[tauri::command]
fn take_update_completed_version(state: tauri::State<'_, AppState>) -> Option<String> {
    let version = take_pending_update_completed_version(&state.update_completed_version);
    sayall_windows::gatt_note(format!(
        "startup feature=update_completed action=take terminal_result=passed available={}",
        version.is_some()
    ));
    version
}

/// 一次性取走待提示的版本号（纯逻辑，便于单测「只提示一次」）。
///
/// 锁中毒时按「没有待提示」处理：更新提示不是功能路径，不能因此阻塞前端。
fn take_pending_update_completed_version(
    pending: &std::sync::Mutex<Option<String>>,
) -> Option<String> {
    pending
        .lock()
        .ok()
        .and_then(|mut pending_version| pending_version.take())
}

#[tauri::command]
fn get_launch_at_login(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    let started = std::time::Instant::now();
    let result = startup::is_enabled();
    sayall_windows::gatt_note(match &result {
        Ok(enabled) => format!(
            "startup feature=launch_at_login action=load terminal_result=passed enabled={} elapsed_ms={}",
            enabled,
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "startup feature=launch_at_login action=load terminal_result=failed error_domain=windows_registry error_code=query_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    // Keep the parameter in the signature so the command follows the same state
    // ownership convention as other settings commands.
    let _ = state;
    result
}

#[tauri::command]
fn set_launch_at_login(enabled: bool, state: tauri::State<'_, AppState>) -> Result<bool, String> {
    let started = std::time::Instant::now();
    sayall_windows::gatt_note(format!(
        "startup feature=launch_at_login action=save phase=requested enabled={enabled}"
    ));
    let previous = startup::is_enabled().unwrap_or(false);
    let result = (|| {
        startup::set_enabled(enabled)?;
        if let Err(error) = state.settings.save_launch_at_login(enabled) {
            let _ = startup::set_enabled(previous);
            return Err(error);
        }
        Ok(enabled)
    })();
    sayall_windows::gatt_note(match &result {
        Ok(enabled) => format!(
            "startup feature=launch_at_login action=save phase=completed terminal_result=passed enabled={} elapsed_ms={}",
            enabled,
            started.elapsed().as_millis()
        ),
        Err(_) => format!(
            "startup feature=launch_at_login action=save phase=completed terminal_result=failed error_domain=startup error_code=update_failed reason=registry_or_settings_failed retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ),
    });
    result
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ThemeAction {
    Initialize,
    Change,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EffectiveTheme {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ThemeTerminalResult {
    Passed,
    Failed,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ThemeResultReason {
    Applied,
    PreferenceLoadFailed,
    NativeApplyFailed,
    ApplyOrSaveFailed,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThemeResultReport {
    operation_id: String,
    action: ThemeAction,
    preference: ThemePreference,
    resolved_theme: EffectiveTheme,
    terminal_result: ThemeTerminalResult,
    reason: ThemeResultReason,
    elapsed_ms: u64,
}

#[tauri::command]
fn report_theme_result(report: ThemeResultReport) {
    sayall_windows::gatt_note(format!(
        "theme_preference operation_id={} action={} phase=completed preference={} resolved={} terminal_result={} reason={} elapsed_ms={}",
        sanitized_theme_operation_id(&report.operation_id),
        theme_action_name(report.action),
        theme_preference_name(report.preference),
        effective_theme_name(report.resolved_theme),
        theme_terminal_result_name(report.terminal_result),
        theme_result_reason_name(report.reason),
        report.elapsed_ms
    ));
}

fn sanitized_theme_operation_id(operation_id: &str) -> &str {
    if !operation_id.is_empty()
        && operation_id.len() <= 48
        && operation_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        operation_id
    } else {
        "invalid"
    }
}

fn theme_action_name(action: ThemeAction) -> &'static str {
    match action {
        ThemeAction::Initialize => "initialize",
        ThemeAction::Change => "change",
    }
}

fn effective_theme_name(theme: EffectiveTheme) -> &'static str {
    match theme {
        EffectiveTheme::Light => "light",
        EffectiveTheme::Dark => "dark",
    }
}

fn theme_terminal_result_name(result: ThemeTerminalResult) -> &'static str {
    match result {
        ThemeTerminalResult::Passed => "passed",
        ThemeTerminalResult::Failed => "failed",
    }
}

fn theme_result_reason_name(reason: ThemeResultReason) -> &'static str {
    match reason {
        ThemeResultReason::Applied => "applied",
        ThemeResultReason::PreferenceLoadFailed => "preference_load_failed",
        ThemeResultReason::NativeApplyFailed => "native_apply_failed",
        ThemeResultReason::ApplyOrSaveFailed => "apply_or_save_failed",
    }
}

fn theme_preference_name(preference: ThemePreference) -> &'static str {
    match preference {
        ThemePreference::System => "system",
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
    }
}

fn app_language_name(language: AppLanguage) -> &'static str {
    match language {
        AppLanguage::System => "system",
        AppLanguage::SimplifiedChinese => "zh-Hans",
        AppLanguage::English => "en",
    }
}

#[cfg(windows)]
fn app_language_from_ui_language(language_id: u16) -> AppLanguage {
    if language_id & 0x03ff == 0x04 {
        AppLanguage::SimplifiedChinese
    } else {
        AppLanguage::English
    }
}

#[cfg(windows)]
fn effective_app_language(preference: AppLanguage) -> AppLanguage {
    match preference {
        AppLanguage::System => {
            let language_id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
            app_language_from_ui_language(language_id)
        }
        explicit => explicit,
    }
}

/// WebView 崩溃提示同样跟随应用语言；设置读不到时按系统语言。
#[cfg(windows)]
fn webview_unavailable_title(app: &tauri::AppHandle) -> &'static str {
    let preference = app
        .state::<AppState>()
        .settings
        .load()
        .map(|settings| settings.application_language)
        .unwrap_or(AppLanguage::System);
    match effective_app_language(preference) {
        AppLanguage::SimplifiedChinese => WEBVIEW_UNAVAILABLE_TITLE,
        _ => WEBVIEW_UNAVAILABLE_TITLE_EN,
    }
}

/// 应用语言变化时同步原生外壳：主窗口标题、托盘菜单与 tooltip。
///
/// 每次都用**新的** Menu/MenuItem 调 `set_menu`，不复用旧菜单项——这是 Mac
/// 2026-08-01 语言切换菜单重复挂载异常的 Windows 对应规避点。
#[cfg(windows)]
fn apply_native_language(app: &tauri::AppHandle, preference: AppLanguage) {
    let language = effective_app_language(preference);
    // 窗口标题统一为「SayAll 版本号」：去掉「无线麦」前缀，版本号紧随其后（2026-10-24 用户要求）。
    let title = format!("SayAll {}", app.package_info().version);
    let (show_label, quit_label, tooltip) = match language {
        AppLanguage::SimplifiedChinese => ("显示主界面", "退出", "无线麦 SayAll"),
        _ => ("Show Main Window", "Quit", "SayAll"),
    };
    let title_result = match main_window(app) {
        Some(window) => window.set_title(&title).is_ok(),
        None => false,
    };
    let mut tray_applied = false;
    #[cfg(not(feature = "runtime-simulation"))]
    if let Some(tray) = app.tray_by_id(app_icon::TRAY_ID) {
        use tauri::menu::{Menu, MenuItem};
        let build = (|| -> tauri::Result<()> {
            let show = MenuItem::with_id(app, "tray-show", show_label, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "tray-quit", quit_label, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            tray.set_menu(Some(menu))?;
            tray.set_tooltip(Some(tooltip))?;
            Ok(())
        })();
        tray_applied = build.is_ok();
        if let Err(error) = build {
            sayall_windows::gatt_note(format!(
                "app_lifecycle event=native_language action=apply phase=completed terminal_result=failed language={} reason=tray_menu_apply_failed detail={error}",
                app_language_name(language)
            ));
        }
    }
    let tray_expected = !cfg!(feature = "runtime-simulation");
    let terminal_result = if title_result && (!tray_expected || tray_applied) {
        "passed"
    } else {
        "failed"
    };
    sayall_windows::gatt_note(format!(
        "app_lifecycle event=native_language action=apply phase=completed terminal_result={terminal_result} language={} title={} tray_menu={}",
        app_language_name(language),
        if title_result { "passed" } else { "failed" },
        if tray_applied { "passed" } else { "absent_or_failed" }
    ));
}

#[cfg(feature = "runtime-simulation")]
#[tauri::command]
fn run_runtime_simulation_voice_session(
    state: tauri::State<'_, AppState>,
) -> Result<PlatformSnapshot, String> {
    state
        .platform
        .run_simulated_voice_session()
        .map_err(|error| error.to_string())
}

/// 仿真旅程选项：本机跑时不弹系统浏览器（CI 或显式指定时执行外部入口）。
#[cfg(feature = "runtime-simulation")]
#[tauri::command]
fn get_runtime_simulation_options(state: tauri::State<'_, AppState>) -> serde_json::Value {
    serde_json::json!({
        "skipExternalEntries": state.platform.simulation_skip_external_entries(),
    })
}

#[cfg(feature = "runtime-simulation")]
#[tauri::command]
fn complete_runtime_simulation_smoke(
    result: serde_json::Value,
    app: tauri::AppHandle,
) -> Result<(), String> {
    let report_path = std::env::var_os("SAYALL_RUNTIME_SIMULATION_REPORT")
        .ok_or_else(|| "缺少 Windows CI 仿真报告路径".to_owned())?;
    let contents = serde_json::to_vec_pretty(&result)
        .map_err(|error| format!("序列化 Windows CI 仿真报告失败：{error}"))?;
    std::fs::write(report_path, contents)
        .map_err(|error| format!("写入 Windows CI 仿真报告失败：{error}"))?;
    let passed = result
        .get("passed")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        app.exit(if passed { 0 } else { 1 });
    });
    Ok(())
}

fn create_platform() -> Arc<dyn PlatformRuntime> {
    #[cfg(feature = "runtime-simulation")]
    if runtime_simulation_requested() {
        return Arc::new(platform::SimulatedPlatform::default());
    }

    Arc::new(WindowsPlatform::default())
}

/// 语义按键边沿/手势 → Tauri 事件（button-edge / button-gesture）。
/// 引擎线程回调，Emitter::emit 线程安全。
fn register_button_events(platform: &Arc<dyn PlatformRuntime>, app: tauri::AppHandle) {
    let edge_app = app.clone();
    platform.subscribe_button_edges(Arc::new(move |edge| {
        let _ = edge_app.emit("button-edge", &edge);
    }));
    let gesture_app = app;
    platform.subscribe_button_gestures(Arc::new(move |gesture| {
        let _ = gesture_app.emit("button-gesture", &gesture);
    }));
}

/// 低级键盘钩子只做非阻塞 try_send；独立线程负责向 WebView 发事件，避免
/// 在系统输入回调中执行 Tauri/IPC 工作。
fn register_shortcut_capture_events(app: tauri::AppHandle) {
    let (sender, receiver) = std::sync::mpsc::sync_channel(32);
    sayall_windows::key_gate::set_shortcut_capture_sink(Arc::new(move |edge| {
        let _ = sender.try_send(edge);
    }));
    std::thread::Builder::new()
        .name("sayall-shortcut-capture-events".to_owned())
        .spawn(move || {
            while let Ok(edge) = receiver.recv() {
                sayall_windows::gatt_note(format!(
                    "shortcut_capture action=edge phase=observed key={:?} edge={} source={} delivery=webview",
                    edge.key,
                    if edge.is_pressed { "down" } else { "up" },
                    edge.source.as_str()
                ));
                let _ = app.emit("shortcut-capture-edge", &edge);
            }
        })
        .ok();
    // 诊断心跳：把钩子健康度基线（calls_total / capture_active 等）周期落盘，便于在
    // 无需界面交互的情况下用外部注入对照，区分"钩子没被系统调用"与"钩子被调用但事件
    // 被上层吞掉/过滤"。只读原子。
    //
    // 2026-10-08 用户要求：**只在无线麦窗口处于前台时**记录，10 秒一条——后台时整条
    // 不打，避免空闲驻留把日志写满。代价（已与用户确认）：应用在后台时没有周期状态行，
    // 后台静默停摆要靠其它事件行判断；需要"后台也留一条"时把下面的门去掉或改成低频即可。
    std::thread::Builder::new()
        .name("sayall-shortcut-capture-diag".to_owned())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(10));
            if !sayall_windows::foreground::own_process_is_foreground() {
                continue;
            }
            sayall_windows::gatt_note(format!(
                "shortcut_capture action=diag phase=heartbeat {}",
                sayall_windows::key_gate::capture_diagnostics_summary()
            ));
        })
        .ok();
}

/// Raw Input 监听自愈监督线程：启动尝试一次（遥控器休眠时可能失败）；
/// 此后每 10 秒巡检，phase=Failed（启动失败或监听线程意外退出）时自动重启。
/// Stopped（用户在按键页显式停止）不重启；成功后保持低频巡检自愈。
/// 注意：设备暂时缺失时监听器进入 Awaiting（窗口与设备热插拔通知已就位），
/// 由 WM_INPUT_DEVICE_CHANGE 在接口恢复时立即重绑，不在此处重启，避免无谓抖动。
fn spawn_raw_input_supervisor(platform: Arc<dyn PlatformRuntime>) {
    std::thread::Builder::new()
        .name("sayall-raw-input-supervisor".to_owned())
        .spawn(move || {
            let mut initial_attempt_pending = true;
            loop {
                let phase = platform.raw_input_snapshot().phase;
                let should_start = phase == sayall_windows::raw_input::RawInputPhase::Failed
                    || (initial_attempt_pending
                        && phase == sayall_windows::raw_input::RawInputPhase::Stopped);
                if should_start {
                    let _ = platform.start_raw_input();
                }
                initial_attempt_pending = false;
                std::thread::sleep(std::time::Duration::from_secs(10));
            }
        })
        .ok();
}

#[cfg(feature = "runtime-simulation")]
fn runtime_simulation_requested() -> bool {
    std::env::var_os("SAYALL_WINDOWS_RUNTIME_SIMULATION").as_deref()
        == Some(std::ffi::OsStr::new("1"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// 退出前收尾的宽限期（2026-09-16）。必须有界——超时是常态路径之一，
/// 不是错误路径（AGENTS.md「偶发迟到要按必然事件设计」）。
///
/// 必须明显小于安装器侧的总宽限：`installer-hooks.nsh` 先固定静默 1.5s，若进程
/// 仍在再补 6.5s（`SAYALL_GRACEFUL_EXIT_SETTLE_MS` + `SAYALL_GRACEFUL_EXIT_TAIL_MS`），
/// 合计 8 秒；留足余量才能保证应用在被强杀之前完成清理。
const GRACEFUL_EXIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// 退出收尾的一次性守卫（见 `claim_exit_shutdown` 的说明）。
static EXIT_SHUTDOWN_DONE: AtomicBool = AtomicBool::new(false);

/// 退出收尾的一次性守卫：调用一次即置位；返回 `true` 表示本次调用"认领"了收尾。
///
/// 为什么需要：退出收尾有**两条**入口会走到同一段代码——安装器请求退出的后台
/// 线程（它必须自己先收尾，因为不能依赖主线程事件循环及时响应，见
/// `spawn_installer_graceful_exit_watcher`），以及 `RunEvent::ExitRequested`
/// （`AppHandle::exit` 会触发它，`tauri/src/app.rs` 文档："Exits the app by
/// triggering `RunEvent::ExitRequested` and `RunEvent::Exit`"）。工作线程在第一
/// 次收尾后已经关闭，第二次只会拿到 `worker_unavailable` 并落一条**误导性的
/// failed 日志**——查日志的人会以为退出收尾失败了。收尾一次即够，故显式只做一次。
///
/// 抽成不落日志的纯函数，是为了让单测只验"只执行一次"这条不变量而不去写全局
/// 诊断日志（`gatt_sink()` 成功打开后即固定；2026-10-04 起无 env 的调用不再
/// 冻结状态，但单测写全局日志仍会带来顺序耦合与噪声，维持不写的约定）。
fn claim_exit_shutdown(done: &AtomicBool) -> bool {
    !done.swap(true, Ordering::SeqCst)
}

/// 退出前收尾：关闭 BLE 会话并**等待其完成**（`ble_session_cleanup` 落盘）。
///
/// 所有退出入口（托盘"退出"、更新器安装完成后的退出、安装器请求的退出）都会经过
/// 这里，因此统一收尾即可覆盖全部路径。
///
/// 为什么必须显式做：Tauri v2 的 `App::run()` 收尾是 `std::process::exit`
/// （`tauri/src/app.rs` 文档原文），而它**不执行 Rust 析构**——`BleRuntime::drop`
/// 里的清理从不出现在进程结束路径上（现场证据：全日志 21 条
/// `ble_session_cleanup` 无一条位于进程结束处）。
fn shutdown_platform_for_exit(app: &tauri::AppHandle) {
    if !claim_exit_shutdown(&EXIT_SHUTDOWN_DONE) {
        sayall_windows::gatt_note(
            "app_exit platform_shutdown phase=completed terminal_result=passed reason=already_shutdown elapsed_ms=0"
                .to_owned(),
        );
        return;
    }
    let started = std::time::Instant::now();
    sayall_windows::ime_switch::finish_active_voice_session();
    // 按键宿主随退出收尾关闭（幂等；宿主自身 EOF 兜底同样保证不驻留）。
    sayall_windows::key_host::shutdown_global();
    // 会员组件收尾（2026-10-15）：私有实现在这里释放网络与凭据刷新任务，
    // 公开实现是 no-op。
    app.state::<AppState>().membership.shutdown();
    // 移动端连接收尾（幂等；公开实现 no-op）：停 TCP/BLE、审批和二维码。
    app.state::<AppState>().phone_remote.shutdown();
    // 常用语收尾（幂等；未接入组件时空操作）：关面板并**等待**在途插入事务
    // 完成（含剪贴板恢复窗口）。退出是 process::exit，不执行析构——必须在这里
    // 显式等待，否则用户剪贴板可能停在常用语文本上。
    sayall_windows::common_phrases::current_common_phrase_host().shutdown();
    let platform = app.state::<AppState>().platform.clone();
    match platform.shutdown_for_exit(GRACEFUL_EXIT_TIMEOUT) {
        Ok(()) => sayall_windows::gatt_note(format!(
            "app_exit platform_shutdown phase=completed terminal_result=passed reason=session_cleanup_acked elapsed_ms={}",
            started.elapsed().as_millis()
        )),
        Err(error) => sayall_windows::gatt_note(format!(
            "app_exit platform_shutdown phase=completed terminal_result=failed error_domain=platform error_code=shutdown_failed retryable=false reason=session_cleanup_unconfirmed elapsed_ms={} detail={error}",
            started.elapsed().as_millis()
        )),
    }
    // 统计的终态写入放在平台收尾之后：BLE 收尾可能补上最后一条语音会话事件。
    app.state::<AppState>().usage.shutdown();
}

/// 监听安装器发出的"请优雅退出"信号（2026-09-16）。
///
/// 为什么需要：Tauri 的 NSIS 安装器在检测到应用正在运行时**直接
/// `TerminateProcess`**（`tauri-bundler/.../nsis/utils.nsh` 的
/// `CheckIfAppIsRunning`：没有优雅退出请求、`Sleep 500` 后即继续；静默安装
/// 连提示都没有）。于是"升级"这个动作会留下未正常关闭的 GATT 会话——正是
/// AGENTS.md 记录的链路僵死诱因。安装器侧现在会先置位一个命名事件并等待应用
/// 自行退出（见 `windows/installer-hooks.nsh`），本线程即那个等待端。
fn spawn_installer_graceful_exit_watcher(app: tauri::AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("sayall-graceful-exit".to_owned())
        .spawn(move || {
            let signal = match sayall_windows::graceful_exit::GracefulExitSignal::create() {
                Ok(signal) => signal,
                Err(error) => {
                    sayall_windows::gatt_note(format!(
                        "app_exit graceful_exit_signal phase=completed terminal_result=failed error_domain=windows error_code=create_event_failed retryable=false detail={error}"
                    ));
                    return;
                }
            };
            sayall_windows::gatt_note(
                "app_exit graceful_exit_signal phase=completed terminal_result=passed reason=listening"
                    .to_owned(),
            );
            if !signal.wait() {
                return;
            }
            sayall_windows::gatt_note(
                "app_exit graceful_exit_signal phase=completed terminal_result=passed reason=installer_requested_exit"
                    .to_owned(),
            );
            shutdown_platform_for_exit(&app);
            app.exit(0);
        });
    if let Err(error) = spawned {
        sayall_windows::gatt_note(format!(
            "app_exit graceful_exit_signal phase=completed terminal_result=failed error_domain=thread error_code=spawn_failed retryable=false detail={error}"
        ));
    }
}

/// 监听第二个实例发出的"请显示主窗口"请求（2026-10-03 用户报障）。
///
/// 为什么需要：单实例守卫让第二个进程直接退出——「应用已在运行、主窗口最小化
/// 或收进托盘」时，双击快捷方式 / 再点启动图标没有任何可见反应。第二个实例
/// 改为在退出前置位命名事件（`instance_signal`），本线程收到后用统一的
/// `show_main_window` 恢复并置前。
///
/// 线程按进程存活设计（阻塞在 wait()）；Tauri 的退出路径是
/// `std::process::exit`、不执行析构，线程不做（也无法做）退场处理。
fn spawn_second_instance_listener(app: tauri::AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("sayall-second-instance".to_owned())
        .spawn(move || {
            let signal = match sayall_windows::instance_signal::ShowMainWindowSignal::create() {
                Ok(signal) => signal,
                Err(error) => {
                    sayall_windows::gatt_note(format!(
                        "app_lifecycle event=second_instance_listener phase=completed terminal_result=failed error_domain=windows error_code=create_event_failed retryable=true detail_hresult=0x{:08x}",
                        error.code().0 as u32
                    ));
                    return;
                }
            };
            sayall_windows::gatt_note(
                "app_lifecycle event=second_instance_listener phase=completed terminal_result=passed reason=listening"
                    .to_owned(),
            );
            loop {
                if !signal.wait() {
                    sayall_windows::gatt_note(
                        "app_lifecycle event=second_instance_listener phase=completed terminal_result=failed error_domain=windows error_code=wait_failed retryable=false"
                            .to_owned(),
                    );
                    return;
                }
                sayall_windows::gatt_note(
                    "app_lifecycle event=second_instance_listener phase=observed terminal_result=passed reason=show_requested"
                        .to_owned(),
                );
                show_main_window(&app, "second_instance");
                if let Some(path) = sayall_windows::button_profile_open::take() {
                    let _ = app.emit(
                        "sayall-open-button-profile",
                        path.to_string_lossy().into_owned(),
                    );
                }
            }
        });
    if let Err(error) = spawned {
        sayall_windows::gatt_note(format!(
            "app_lifecycle event=second_instance_listener phase=completed terminal_result=failed error_domain=process error_code=thread_spawn_failed retryable=true detail={error}"
        ));
    }
}

pub fn run() {
    let log_path = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("SayAll")
        .join("Logs")
        .join("sayall-diagnostic.log");
    // 版本号唯一来源是 tauri.conf.json 的 `version`（安装包名、exe 版本资源、关于页
    // 显示都取自它）。这里提前构建 context 并读同一个 package_info，日志里的
    // app_version 才与用户安装的版本严格一致（此前用编译期 CARGO_PKG_VERSION，
    // Cargo crate 版本是占位值 0.0.0，会写出与实际安装版本无关的版本号）。
    let context = tauri::generate_context!();
    let log_ready = sayall_windows::initialize_diagnostic_log(
        log_path,
        sayall_windows::DiagnosticLogMetadata {
            app_version: context.package_info().version.to_string(),
            app_build: option_env!("SAYALL_APP_BUILD")
                .unwrap_or("unknown")
                .to_owned(),
            source_revision: env!("SAYALL_SOURCE_REVISION").to_owned(),
            build_channel: option_env!("SAYALL_BUILD_CHANNEL")
                .unwrap_or("unknown")
                .to_owned(),
            release_tag: option_env!("SAYALL_RELEASE_TAG")
                .unwrap_or("unknown")
                .to_owned(),
        },
    );
    #[cfg(windows)]
    let (windows_version, windows_build) = {
        let current = sayall_windows::compatibility::current_windows_version();
        (current.to_string(), current.build.to_string())
    };
    #[cfg(not(windows))]
    let (windows_version, windows_build) = ("unknown".to_owned(), "unknown".to_owned());
    sayall_windows::gatt_note(format!(
        "app_lifecycle event=process_start phase=started result={} diagnostic_schema={} process_architecture={} native_arch={} windows_version={} windows_build={}",
        if log_ready { "passed" } else { "failed" },
        diagnostics::DIAGNOSTIC_SCHEMA_VERSION,
        std::env::consts::ARCH,
        sayall_windows::os_arch::native_arch(),
        windows_version,
        windows_build
    ));
    // 卡键观测（2026-12-14 现场：客户说不清「键盘失灵」经过，日志必须自答）：
    // 只采样系统键态并落盘异常按住/幽灵按住，不改键态。
    #[cfg(windows)]
    sayall_windows::modifier_watch::start_modifier_watch();
    // 引导类型取证（2026-10-20）：快速启动（hiberboot）开机后，部分蓝牙适配器
    // 会带着快照里的旧固件状态，导致链路每几十秒断一次（现场反馈）。应用侧无法
    // 修 OS/驱动层的问题，但必须能在一次日志拉取里认出"这次开机是不是 hiberboot"
    // ——断连循环日志（ble_disconnect_loop）也会带同一组字段，两行可直接对齐。
    sayall_windows::gatt_note(format!(
        "app_lifecycle event=boot_context phase=observed {}",
        sayall_windows::boot_type::boot_context_fields()
    ));
    #[cfg(windows)]
    if let Err(error) = sayall_windows::compatibility::check_current_windows() {
        sayall_windows::gatt_note(
            "app_lifecycle event=compatibility_check phase=completed terminal_result=failed error_domain=windows error_code=unsupported_version reason=os_requirement_not_met retryable=false".to_owned(),
        );
        sayall_windows::compatibility::show_unsupported_windows_message(error);
        eprintln!("{error}");
        return;
    }
    // 单实例守卫（2026-09-05 实证：双实例并存——开发构建与已部署版抢遥控器
    // 连接、抑制器互扰、抢不到连接的实例还会周期性无线电重启杀掉对方的
    // 连接）。命名互斥体跨进程互斥；已存在实例时本次启动**请求它显示主窗口
    // 后**退出（2026-10-03：此前直接退出，「应用在运行、窗口最小化/收进托盘」
    // 时双击快捷方式没有任何可见反应）。
    // 注意：互斥体名不得含反斜杠——对象管理器会把名字按路径解析，要求
    // 父对象目录存在（"SayAll\Windows\…" 直接 ERROR_PATH_NOT_FOUND，
    // 2026-09-05 探针实证）；创建失败按 fail-closed 处理（退出）——
    // 双实例的危害（互扰+互杀连接）远大于极端情况下的误拦。
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::CreateMutexW;
        const SINGLE_INSTANCE_MUTEX: windows::core::PCWSTR = w!("SayAll.Windows.SingleInstance");
        match unsafe { CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX) } {
            Ok(handle) => {
                // CreateMutexW 对"已存在"返回有效句柄 + GetLastError=
                // ERROR_ALREADY_EXISTS（不是失败）；其余残留错误值无意义。
                let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
                if already_running {
                    if let Some(path) = sayall_windows::button_profile_open::path_from_args() {
                        let _ = sayall_windows::button_profile_open::stash(&path);
                    }
                    // 请求已运行实例把主窗口显示出来（命名事件由对端的
                    // `spawn_second_instance_listener` 等待；对端是未带此功能的
                    // 旧版本时请求失败，如实记录但按原样退出）。
                    let show_request = sayall_windows::instance_signal::request_show_main_window();
                    let (request_result, request_error) = match &show_request {
                        Ok(()) => ("passed", "none".to_owned()),
                        Err(error) => {
                            ("failed", format!("hresult=0x{:08x}", error.code().0 as u32))
                        }
                    };
                    sayall_windows::gatt_note(format!(
                        "app_lifecycle event=single_instance phase=completed terminal_result=failed error_domain=process error_code=already_running reason=existing_instance retryable=false show_request_result={request_result} show_request_error={request_error}"
                    ));
                    eprintln!("SayAll 已在运行：已请求显示主窗口，第二个实例退出");
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                    return;
                }
                // 故意持有互斥体句柄不关闭：进程存活期间保持占有，退出时由系统释放。
                std::mem::forget(handle);
                if let Some(path) = sayall_windows::button_profile_open::path_from_args() {
                    let _ = sayall_windows::button_profile_open::stash(&path);
                }
                sayall_windows::gatt_note(
                    "app_lifecycle event=single_instance phase=completed terminal_result=passed"
                        .to_owned(),
                );
            }
            Err(error) => {
                sayall_windows::gatt_note(
                    "app_lifecycle event=single_instance phase=completed terminal_result=failed error_domain=windows error_code=mutex_create_failed reason=guard_unavailable retryable=true".to_owned(),
                );
                eprintln!("单实例互斥体创建失败：{error}（fail-closed 退出）");
                return;
            }
        }
    }

    let builder = tauri::Builder::default()
        // 主窗口前端用 `openUrl()` 走 opener；**关闭**插件的「自动接管 target=_blank」
        // 注入脚本：该脚本在任意 WebView 内拦截链接并直接调 IPC，推荐页子 WebView
        // 不在 ACL 范围内会抛 `Command plugin:opener|open_url not allowed by ACL`，
        // 用户看到的就是「按钮点了没反应」（2026-10-19 实测）。站外链接改由推荐页
        // 自己的 `on_new_window` / `on_navigation` 交给系统浏览器。
        .plugin(tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build())
        // 应用内更新（GitHub Releases 静态 latest.json + minisign 验签）。
        .plugin(tauri_plugin_updater::Builder::new().build())
        .on_page_load(|webview, payload| {
            let phase = match payload.event() {
                tauri::webview::PageLoadEvent::Started => "started",
                tauri::webview::PageLoadEvent::Finished => "finished",
            };
            sayall_windows::gatt_note(format!(
                "webview event=document_load phase={phase} result=passed main_window={}",
                webview.label() == "main"
            ));
            // 页面加载完成后把主 WebView 的缩放复位并锁定为 100%：桌面布局
            // 依赖 CSS 视口尺寸，浏览器缩放不应改变它（仿真构建也走同一路径，
            // 不影响前端仿真断言）。
            #[cfg(windows)]
            if webview.label() == "main"
                && payload.event() == tauri::webview::PageLoadEvent::Finished
            {
                configure_main_webview_zoom(webview);
                // 隐藏状态下加载完成（启动即隐藏/后台重载）：兜底挂起。启动早期
                // controller 尚未就绪或 hide 可见性缓存漂移时，setup 里的那次
                // 挂起可能没有生效；页面加载完成后 WebView2 一定可用。
                if main_window_hidden(webview.app_handle()) {
                    suspend_hidden_webviews(webview.app_handle(), "loaded_hidden");
                }
            }
        })
        .setup(|app| {
            sayall_windows::gatt_note(
                "app_lifecycle event=tauri_setup phase=started result=passed".to_owned(),
            );
            // tauri.conf 的窗口尺寸在部分高 DPI 会话里按创建时 DPI 解释，可能落到
            // 540×404 逻辑像素。这里显式按逻辑像素设一次默认尺寸与最小尺寸，
            // 保证 1066×800 的设计窗口在各缩放比例下一致。
            if let Some(window) = main_window(app.handle()) {
                let _ = window.set_min_size(Some(tauri::LogicalSize::new(
                    MAIN_WINDOW_MIN_WIDTH,
                    MAIN_WINDOW_MIN_HEIGHT,
                )));
                let _ = window.set_size(tauri::LogicalSize::new(
                    MAIN_WINDOW_MIN_WIDTH,
                    MAIN_WINDOW_DEFAULT_HEIGHT,
                ));
                let _ = window.center();
            }
            // 尽量在页面加载前锁定 100% 缩放；WebView 尚未就绪时由
            // `on_page_load(Finished)` 再补一次（见 configure_main_webview_zoom）。
            #[cfg(windows)]
            if let Some(webview) = main_webview(app.handle()) {
                configure_main_webview_zoom(&webview);
            }
            // 常用语浮层窗口（可选私有组件）：只有私有组件注入后才创建；
            // 组件未注入时能力不可用。
            let common_phrases_available = common_phrase_panel::install(app.handle());
            sayall_windows::gatt_note(format!(
                "COMMON_PHRASES COMPONENT phase=installed result={}",
                if common_phrases_available {
                    "available"
                } else {
                    "unavailable"
                }
            ));
            // 托盘图标：主窗口关闭后驻留；菜单 = 显示主界面 / 退出；
            // 左键点击托盘 = 显示并聚焦主窗口（Mac StatusIcon 同款行为）。
            #[cfg(all(windows, not(feature = "runtime-simulation")))]
            {
                use tauri::menu::{Menu, MenuItem};
                use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

                let show = MenuItem::with_id(app, "tray-show", "显示主界面", true, None::<&str>)?;
                let quit = MenuItem::with_id(app, "tray-quit", "退出", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show, &quit])?;
                let icon = app.default_window_icon().cloned().ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, "缺少应用图标，无法创建托盘")
                })?;
                TrayIconBuilder::with_id(app_icon::TRAY_ID)
                    .icon(icon)
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .tooltip("无线麦 SayAll")
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "tray-show" => show_main_window(app, "tray_menu"),
                        "tray-quit" => app.exit(0),
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            show_main_window(tray.app_handle(), "tray_click");
                        }
                    })
                    .build(app)?;
            }

            #[cfg(feature = "runtime-simulation")]
            let settings_path = if runtime_simulation_requested() {
                let directory = std::env::var_os("SAYALL_RUNTIME_SIMULATION_STATE_DIR")
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            "缺少 Windows CI 仿真设置目录",
                        )
                    })?;
                std::path::PathBuf::from(directory).join("settings.json")
            } else {
                app.path().app_config_dir()?.join("settings.json")
            };
            #[cfg(not(feature = "runtime-simulation"))]
            let settings_path = app.path().app_config_dir()?.join("settings.json");
            let launch_settings_path = settings_path.clone();
            // 统计独立于 settings.json：其它构建/版本写设置时不会覆盖统计字段。
            let usage_statistics_path = settings_path.with_file_name(usage::USAGE_FILE_NAME);
            let settings = SettingsStore::new(settings_path);
            let remote_device_mutation = Arc::new(std::sync::Mutex::new(()));
            // 向导迁移判定：必须在任何设置写入之前执行（首次引入时的老用户直接标记
            // 完成，全新安装从欢迎开始；设计稿 §6.2）。失败不阻断启动，命令层会重试。
            //
            // 这里同时保留判定结果给「启动时是否显示主面板」用：未完成首次设置时
            // 必须显示窗口，否则用户没有入口完成向导。读不到状态时按「显示」处理
            // （fail-open：宁可多显示一次，也不能让应用启动后完全不可见）。
            let onboarding_active = match settings.ensure_onboarding_state() {
                Ok(state) => state.is_active(),
                Err(error) => {
                    eprintln!("{error}");
                    true
                }
            };
            // 未完成向导里残留的 staged 语音绑定：启动时回滚正式配置（设计稿 §5.4：
            // 退出未完成流程必须恢复进入向导前的配置）。无事务时是空操作、不落日志。
            if let Err(error) = settings.restore_onboarding_staged_binding("startup_recovery") {
                eprintln!("{error}");
            }
            let mut saved_settings = match settings.load() {
                Ok(settings) => {
                    sayall_windows::gatt_note(
                        "settings feature=application action=load phase=completed terminal_result=passed".to_owned(),
                    );
                    settings
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "settings feature=application action=load phase=completed terminal_result=failed error_domain=settings error_code=parse_or_read_failed reason=defaults_applied retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                    Default::default()
                }
            };
            // 应用图标（2026-10-02）：托盘刚用内置图标建成，这里按持久化选择把
            // 主窗口（任务栏 / Alt-Tab）与托盘图标一起换成用户选的那一个。
            #[cfg(windows)]
            app_icon::apply(app.handle(), saved_settings.app_icon);
            #[cfg(windows)]
            apply_native_language(app.handle(), saved_settings.application_language);

            // 「本次启动前刚完成更新」（2026-10-19，对齐 Mac
            // `recordLaunchAndDetectCompletedUpdate`）：记录写在独立的
            // `launch-state.json`（不碰 settings.json，安装生命周期测试对后者做逐字节
            // 哈希断言）。读取/写入失败都只记日志、按「不算更新」继续，不阻断启动。
            let completed_update = match launch_state::record_launch(
                &launch_settings_path,
                &app.package_info().version.to_string(),
                onboarding::install_evidence_exists(&launch_settings_path),
            ) {
                Ok(outcome) => {
                    sayall_windows::gatt_note(format!(
                        "startup feature=completed_update action=decide terminal_result=passed completed={} previous_version={} current_version={}",
                        outcome.completed_update,
                        outcome.previous_version.as_deref().unwrap_or("none"),
                        outcome.current_version
                    ));
                    outcome.completed_update
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "startup feature=completed_update action=decide terminal_result=failed error_domain=settings error_code=launch_state_io reason=treated_as_regular_launch retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                    false
                }
            };

            // 启动可见性（2026-10-19 用户定稿，对齐 Mac `OnboardingLaunchPolicy`）：
            // 「启动时自动打开主面板」关闭后，普通启动只驻留托盘；未完成首次设置
            // 或本次启动前刚完成更新时仍显示窗口（Mac 同款：更新完成后仍会显示主面板）。
            // 托盘左键 / 托盘菜单 / 再次启动应用都走 `show_main_window`，不受本设置影响。
            //
            // 仿真构建不隐藏：CI 的 runtime simulation 依赖窗口里的 WebView 完成
            // 页面旅程，隐藏窗口会让 WebView2 进入后台节流，报告可能写不出来。
            let show_main_window_on_startup = should_show_main_window_on_startup(
                onboarding_active,
                completed_update,
                saved_settings.open_window_at_launch,
            );
            #[cfg(feature = "runtime-simulation")]
            let show_main_window_on_startup =
                show_main_window_on_startup || runtime_simulation_requested();
            if let Some(window) = main_window(app.handle()) {
                let visible_before = window.is_visible().unwrap_or(true);
                if show_main_window_on_startup {
                    // 窗口在 `tauri.conf.json` 里以 `visible: false` 创建，避免设置读取
                    // 之前先闪一帧；这里按判定结果显式显示（幂等）。小屏工作区装不下
                    // 1066.67×800 时先最大化，保证向导动作行不会落到屏幕外。
                    #[cfg(all(windows, not(feature = "runtime-simulation")))]
                    let _ = maximize_main_window_if_work_area_is_small(
                        app.handle(),
                        &window,
                        "startup",
                    );
                    let show_result = window.show();
                    let _ = window.set_focus();
                    let visible_after = window.is_visible().unwrap_or(true);
                    // 页面可能早于窗口显示就完成加载并触发 `loaded_hidden` 挂起；
                    // 启动显示路径必须同步恢复主 WebView，否则窗口可见但页面停在
                    // 挂起态，表现为启动即白屏（2026-12-24 现场）。
                    #[cfg(windows)]
                    if visible_after && !main_window_hidden(app.handle()) {
                        MINIMIZE_TRANSITION.clear();
                        resume_webviews_after_show(app.handle(), "startup_show");
                    }
                    sayall_windows::gatt_note(format!(
                        "startup feature=main_window_visibility action=decide terminal_result={} visible={} reason={} onboarding_active={onboarding_active} completed_update={completed_update} open_window_at_launch={} show_result={show_result:?} visible_before={visible_before} visible_after={visible_after}",
                        if visible_after { "passed" } else { "failed" },
                        visible_after,
                        if onboarding_active {
                            "onboarding_active"
                        } else if completed_update {
                            "completed_update"
                        } else {
                            "open_window_at_launch"
                        },
                        saved_settings.open_window_at_launch
                    ));
                } else {
                    let hide_result = window.hide();
                    let visible_after = window.is_visible().unwrap_or(true);
                    sayall_windows::gatt_note(format!(
                        "startup feature=main_window_visibility action=decide terminal_result={} visible={} reason=open_window_at_launch_disabled onboarding_active={onboarding_active} completed_update={completed_update} open_window_at_launch={} hide_result={hide_result:?} visible_before={visible_before} visible_after={visible_after}",
                        if visible_after { "failed" } else { "passed" },
                        visible_after,
                        saved_settings.open_window_at_launch
                    ));
                    if main_window_hidden(app.handle()) {
                        suspend_hidden_webviews(app.handle(), "startup_hidden");
                    }
                }
            }
            // Phase 3（2026-12-05）：ETW 授权记录与实际配置对账——注册表被还原/
            // 清理（或写入从未成功）时同步撤销授权记录，生产门控保持关闭。
            if saved_settings.rc003_etw_config_authorized
                && !sayall_windows::bthport_etw::read_registry_state().configured()
            {
                let _ = settings.save_rc003_etw_config_authorized(false);
                sayall_windows::gatt_note(
                    "rc003 feature=etw-config action=reconcile phase=completed terminal_result=revoked reason=registry_not_configured"
                        .to_owned(),
                );
            }
            // 启动时把持久化偏好同步到 Windows 当前用户登录启动项；失败只记录，
            // 不阻断主程序启动，用户可在“关于”页重试。
            //
            // 2026-10-28：`RegSetValueExW` 写的是**自启动项**，安全软件会拦下来做检查，
            // 实测这一次写入要 348 ms，而它同步跑在 setup 里，直接推迟窗口首个 IPC。
            // 同步这件事与界面无关，放到独立线程（日志字段与失败处理保持不变）。
            #[cfg(windows)]
            {
                let launch_at_login = saved_settings.launch_at_login;
                std::thread::spawn(move || {
                    if let Err(error) = startup::set_enabled(launch_at_login) {
                        sayall_windows::gatt_note(
                            "startup feature=launch_at_login action=sync phase=completed terminal_result=failed error_domain=windows_registry error_code=sync_failed reason=startup_preference_not_applied retryable=true".to_owned(),
                        );
                        eprintln!("同步开机自启动设置失败：{error}");
                    } else {
                        sayall_windows::gatt_note(format!(
                            "startup feature=launch_at_login action=sync phase=completed terminal_result=passed enabled={launch_at_login}"
                        ));
                    }
                });
            }
            // 2026-10-14：原先在此预热并缓存 Radio 对象（供自动关开无线电
            // 恢复使用）。该机制已按产品决策移除（会断开全部蓝牙设备），
            // 不再预热、不再请求无线电控制权限。
            let platform = create_platform();
            // 本机脚本授权：与设置/组合动作库同目录独立保存；默认关闭，需用户启用并逐个授权。
            platform.bind_script_authorization_path(settings.script_authorization_path());
            // Phase 3（2026-12-05）：三键 ETW 生产门控——意图/授权/注册表就绪
            // 三者独立记录，全部成立才启动生产采集（门禁环境变量在场时不重复
            // 启动）。门控关闭只落原因日志，等向导/设置接线。
            // 2026-12-05 产品决定：三键安装即默认开启——意图取独立设置
            // `rc003_three_key_enabled`（默认 true），授权认可安装器写入的配置。
            let etw_registry_configured =
                sayall_windows::bthport_etw::read_registry_state().configured();
            platform.set_rc003_etw_production(
                sayall_windows::rc003_etw_pipeline::EtwProductionInputs {
                    enabled: saved_settings.rc003_three_key_enabled,
                    authorized: saved_settings.rc003_etw_config_authorized
                        || etw_registry_configured,
                    registry_configured: etw_registry_configured,
                },
            );
            // 个人中心统计：平台层只排队，应用层每秒批量落盘；启动即开始消费，
            // 用户即使从不打开个人中心，按键与语音统计也会保留。
            // 旧版把统计写在 settings.json，首次启动迁移到独立文件后不再写回。
            let usage_store = UsageStore::new(usage_statistics_path.clone());
            match settings.usage_statistics() {
                Ok(legacy) => {
                    if let Err(error) = usage_store.migrate_from_settings(legacy) {
                        sayall_windows::gatt_note(format!(
                            "usage_stats action=migrate phase=completed terminal_result=failed error_domain=stats error_code=write_failed reason=legacy_settings_unreadable retryable=true detail={error}"
                        ));
                    }
                }
                Err(error) => {
                    sayall_windows::gatt_note(format!(
                        "usage_stats action=migrate phase=completed terminal_result=failed error_domain=settings error_code=read_failed reason=migration_source_unavailable retryable=true detail={error}"
                    ));
                }
            }
            let usage = UsageSync::new(platform.usage_counters(), usage_store);
            let usage_worker_started = usage.spawn_worker();
            sayall_windows::gatt_note(format!(
                "usage_stats action=worker_start phase=completed terminal_result={} reason={}",
                if usage_worker_started {
                    "passed"
                } else {
                    "failed"
                },
                if usage_worker_started {
                    "started"
                } else {
                    "thread_spawn_failed"
                }
            ));
            let button_mappings = match settings.load_button_mappings() {
                Ok(mappings) => {
                    sayall_windows::gatt_note(format!(
                        "shortcut_settings feature=button_mapping action=load phase=completed terminal_result=passed {}",
                        button_mapping_log_summary(&mappings)
                    ));
                    mappings
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "shortcut_settings feature=button_mapping action=load phase=completed terminal_result=failed error_domain=settings error_code=parse_or_read_failed reason=defaults_applied retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                    ButtonMappings::default()
                }
            };
            // 启动即热加载已保存映射（引擎与门控吞键配置同步就绪）。
            platform.set_button_mappings(button_mappings);
            // 多遥控器（2026-12-24）：按设备的按键映射同步进引擎（设备通道各自取用）。
            match settings.load_remote_button_mappings() {
                Ok(device_mappings) => platform.set_device_mappings(device_mappings),
                Err(error) => {
                    sayall_windows::gatt_note(
                        "shortcut_settings feature=button_mapping action=load_device_mappings phase=completed terminal_result=failed reason=defaults_applied"
                            .to_owned(),
                    );
                    eprintln!("{error}");
                }
            }
            // 组合动作库：与按键映射同一启动时序同步到执行器（RunMacro 引用
            // 在引擎点火前即可解析；缺失引用按 missing_dependency 处理）。
            let combined_actions = match settings.load_combined_actions() {
                Ok(document) => {
                    sayall_windows::gatt_note(format!(
                        "shortcut_settings feature=combined_actions action=load phase=completed terminal_result=passed definitions={}",
                        document.definitions.len()
                    ));
                    document
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "shortcut_settings feature=combined_actions action=load phase=completed terminal_result=failed error_domain=settings error_code=parse_or_read_failed reason=defaults_applied retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                    sayall_core::MacroLibraryDocument::default()
                }
            };
            platform.set_macro_library(combined_actions);
            #[cfg(windows)]
            if let (Some(endpoint_id), Some(endpoint_name)) = (
                saved_settings.audio_endpoint_id.clone(),
                saved_settings.audio_endpoint_name.clone(),
            ) {
                // 恢复音频端点要等它真的能打开，而 CABLE 端点被别的程序占着的机器上
                // 这一步最坏要 3.5 s（内置退避 0/150/400/900/1600 ms，每次都
                // `AUDCLNT_E_DEVICE_IN_USE`）。2026-10-28 现场：输入法常驻占用
                // CABLE Output 之后，它同步跑在 setup 里，把窗口首个 IPC 一起拖住——
                // `tauri_setup` 6.2 s、`runtime_snapshot` 6.4 s、按键页 6.9 s，
                // 用户看到的是"界面骨架先出来，开关和按键配置几秒后才到"。
                // 它只影响"下一次语音"，没有任何理由挡住窗口，因此移到独立线程；
                // 恢复本身照做，失败仍然只记日志、不阻断启动。
                let platform_for_audio = Arc::clone(&platform);
                std::thread::spawn(move || {
                    let started = std::time::Instant::now();
                    if let Err(error) =
                        platform_for_audio.restore_audio_endpoint(endpoint_id, endpoint_name)
                    {
                        sayall_windows::gatt_note(
                            "audio_endpoint action=restore phase=ipc_completed terminal_result=failed error_domain=platform error_code=restore_request_failed reason=platform_rejected retryable=true".to_owned(),
                        );
                        eprintln!("恢复已保存的音频端点失败：{error}");
                    }
                    sayall_windows::gatt_note(format!(
                        "audio_endpoint action=restore phase=background_completed elapsed_ms={}",
                        started.elapsed().as_millis()
                    ));
                });
            }

            #[cfg(windows)]
            {
                // 多遥控器（2026-12-31）：启动先按 Windows 当前配对状态清理已删除配对
                // 的旧设备（现场：系统设置里删了旧遥控器配对、A3 重配换地址后，旧记录
                // 仍被无限自动重连，连接页顶部一直挂着「正在寻找遥控器」的幽灵卡片）。
                // WinRT 查询放到独立线程（主线程不保证是 MTA）；蓝牙关闭或查询失败时
                // 返回 None，保持原样，绝不误删。
                let paired_devices = std::thread::Builder::new()
                    .name("sayall-paired-devices".to_owned())
                    .spawn(sayall_windows::paired_bluetooth_devices)
                    .ok()
                    .and_then(|handle| handle.join().ok())
                    .flatten();
                if let Some(paired) = paired_devices.as_ref() {
                    let paired_tokens: std::collections::BTreeSet<String> =
                        paired.keys().cloned().collect();
                    match settings.prune_unpaired_remote_devices(&paired_tokens) {
                        Ok(removed) => {
                            if removed > 0 {
                                match settings.load() {
                                    Ok(loaded) => {
                                        saved_settings.remote_devices = loaded.remote_devices;
                                        saved_settings.active_remote_id = loaded.active_remote_id;
                                        saved_settings.selected_remote_id =
                                            loaded.selected_remote_id;
                                    }
                                    Err(error) => {
                                        eprintln!("重新读取已清理的遥控器列表失败：{error}");
                                        saved_settings
                                            .remote_devices
                                            .retain(|device_id| {
                                                paired_tokens.contains(
                                                    &sayall_windows::device_token(device_id),
                                                )
                                            });
                                    }
                                }
                                sayall_windows::gatt_note(format!(
                                    "settings feature=application action=prune_unpaired_remotes phase=completed terminal_result=passed removed={removed} remaining={}",
                                    saved_settings.remote_devices.len()
                                ));
                            }
                        }
                        Err(error) => sayall_windows::gatt_note(format!(
                            "settings feature=application action=prune_unpaired_remotes phase=completed terminal_result=failed reason={error} retryable=true"
                        )),
                    }
                }
                // 多遥控器（2026-12-24，对齐 Mac）：启动恢复所有记住的遥控器，
                // 不限一支。活动设备排第一——hub 的 restore 只在还没有活动设备时
                // 选中它，先恢复它即成为初始活动设备。
                let mut restore_devices = saved_settings.remote_devices.clone();
                if let Some(active) = saved_settings.active_remote_id.clone() {
                    restore_devices.retain(|device| device != &active);
                    restore_devices.insert(0, active);
                } else if let Some(selected) = saved_settings.selected_remote_id.clone() {
                    if !restore_devices.contains(&selected) {
                        restore_devices.insert(0, selected);
                    }
                }
                let initial_active_device = restore_devices.first().cloned();
                let remembered_identities = settings.load_remote_device_identities();
                for device_id in restore_devices {
                    // 多遥控器（2026-12-24）：确保该设备有按设备映射（首支沿用
                    // 现有全局配置，新设备默认映射——对齐 Mac）。
                    if let Err(error) = settings.ensure_remote_mapping_for_device(&device_id) {
                        eprintln!("准备按设备按键映射失败：{error}");
                    }
                    if let Some(token) = sayall_windows::remote_address_token(&device_id) {
                        if let Some(identity) = remembered_identities.get(&token) {
                            sayall_windows::seed_remote_identity(
                                &device_id,
                                identity.model,
                                identity.name.as_deref(),
                            );
                        }
                    }
                    if let Err(error) = platform.restore_remote(device_id) {
                        eprintln!(
                            "恢复已保存的小米语音遥控器失败：{}",
                            error.into_public()
                        );
                    }
                }
                if let Ok(device_mappings) = settings.load_remote_button_mappings() {
                    platform.set_device_mappings(device_mappings);
                }
                // 多遥控器（2026-12-24）：把启动时的活动设备同步进 remote_target
                // （Raw Input/ETW/D2 的目标地址），与 hub 的 active 一致。
                if let Some(active_device) = initial_active_device {
                    let _ = platform.restore_active_remote_device(active_device);
                }
            }

            // 多遥控器（2026-12-24）：活动设备变化回写设置——按键/语音自动切到
            // 另一支后，把当前活动设备记进 settings（1s 低频轮询，变化才写盘），
            // 下次启动按活动设备优先恢复。
            #[cfg(windows)]
            {
                let active_platform = Arc::clone(&platform);
                let active_settings = settings.clone();
                let active_remote_mutation = Arc::clone(&remote_device_mutation);
                if let Err(error) = std::thread::Builder::new()
                    .name("sayall-active-remote".to_owned())
                    .spawn(move || {
                        let initial = active_settings.load().ok();
                        let mut last_active = initial
                            .as_ref()
                            .and_then(|loaded| loaded.active_remote_id.clone());
                        let mut known_device_ids: std::collections::BTreeMap<String, String> =
                            initial
                                .as_ref()
                                .map(|loaded| {
                                    loaded
                                        .remote_devices
                                        .iter()
                                        .map(|device_id| {
                                            (sayall_windows::device_token(device_id), device_id.clone())
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                        let mut known_identities =
                            active_settings.load_remote_device_identities();
                        loop {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            let _mutation = active_remote_mutation
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            let snapshots = active_platform.remote_device_snapshots();
                            let present_device_tokens: std::collections::BTreeSet<String> = snapshots
                                .iter()
                                .filter(|snapshot| !snapshot.device_id.is_empty())
                                .map(|snapshot| sayall_windows::device_token(&snapshot.device_id))
                                .collect();
                            let present_address_tokens: std::collections::BTreeSet<String> = snapshots
                                .iter()
                                .filter_map(|snapshot| {
                                    sayall_windows::remote_address_token(&snapshot.device_id)
                                })
                                .collect();
                            // 设备移除后清掉线程内缓存，允许同一地址重新配对后再被验证落盘。
                            known_device_ids.retain(|token, _| present_device_tokens.contains(token));
                            known_identities
                                .retain(|token, _| present_address_tokens.contains(token));
                            for snapshot in &snapshots {
                                if snapshot.device_id.is_empty() {
                                    continue;
                                }
                                let verified = matches!(
                                    snapshot.connection.phase,
                                    sayall_windows::ConnectionPhase::Ready
                                        | sayall_windows::ConnectionPhase::Streaming
                                        | sayall_windows::ConnectionPhase::Draining
                                );
                                if !verified {
                                    continue;
                                }
                                let device_token =
                                    sayall_windows::device_token(&snapshot.device_id);
                                if known_device_ids.get(&device_token).map(String::as_str)
                                    != Some(snapshot.device_id.as_str())
                                {
                                    if let Err(error) = active_settings
                                        .remember_verified_remote_device(snapshot.device_id.clone())
                                    {
                                        sayall_windows::gatt_note(format!(
                                            "settings feature=application action=remember_verified_remote phase=completed terminal_result=failed reason={error} retryable=true"
                                        ));
                                        continue;
                                    }
                                    known_device_ids
                                        .insert(device_token, snapshot.device_id.clone());
                                }
                                let Some(address_token) =
                                    sayall_windows::remote_address_token(&snapshot.device_id)
                                else {
                                    continue;
                                };
                                let identity = crate::settings::RemoteDeviceIdentity {
                                    model: (snapshot.connection.remote_model
                                        != sayall_windows::RemoteModel::Unknown)
                                        .then_some(snapshot.connection.remote_model),
                                    name: snapshot.connection.remote_name.clone(),
                                };
                                if known_identities.get(&address_token) == Some(&identity) {
                                    continue;
                                }
                                if active_settings
                                    .remember_remote_device_identity(
                                        &snapshot.device_id,
                                        identity.clone(),
                                    )
                                    .is_ok()
                                {
                                    known_identities.insert(address_token, identity);
                                }
                            }
                            if let Some(active) = snapshots
                                .iter()
                                .find(|device| device.active && !device.device_id.is_empty())
                            {
                                let active_token = sayall_windows::device_token(&active.device_id);
                                // 未验证的新设备不落盘活动选择；已验证/已记住的设备
                                // （含手动选中的离线卡片）才持久化。
                                if known_device_ids.contains_key(&active_token)
                                    && last_active.as_deref()
                                        != Some(active.device_id.as_str())
                                    && active_settings
                                        .save_active_remote_id_if_remembered(
                                            active.device_id.clone(),
                                        )
                                        .is_ok()
                                {
                                    last_active = Some(active.device_id.clone());
                                }
                            } else {
                                last_active = None;
                            }
                        }
                    })
                {
                    sayall_windows::gatt_note(format!(
                        "settings feature=application action=spawn_active_remote_sync phase=completed terminal_result=failed error={error}"
                    ));
                }
            }

            match settings.load_voice_hold_hotkey() {
                Ok(hotkey) => {
                    sayall_windows::gatt_note(format!(
                        "shortcut_settings feature=voice_hold action=load phase=completed terminal_result=passed enabled={} key_count={}",
                        hotkey.is_some(),
                        hotkey.as_ref().map(|chord| chord.keys.len()).unwrap_or(0)
                    ));
                    platform.set_voice_hold_hotkey(hotkey)
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "shortcut_settings feature=voice_hold action=load phase=completed terminal_result=failed error_domain=settings error_code=parse_or_read_failed reason=disabled_fallback retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                    platform.set_voice_hold_hotkey(None);
                }
            }

            // 选的输入工具同样要推给平台（2026-10-01）：语音会话开始前决定把哪个
            // 输入法切进当前会话。
            match settings.load() {
                Ok(loaded) => {
                    sayall_windows::gatt_note(format!(
                        "shortcut_settings feature=voice_input_tool action=restore phase=completed terminal_result=passed tool={}",
                        voice_input_tool_name(loaded.voice_input_tool)
                    ));
                    platform.restore_voice_input_tool(loaded.voice_input_tool);
                    platform.set_chromecast_voice_mode(loaded.chromecast_voice_mode);
                    platform.set_chromecast_voice_modes(loaded.chromecast_voice_modes.clone());
                    sayall_windows::gatt_note(format!(
                        "shortcut_settings feature=chromecast_voice_mode action=restore phase=completed terminal_result=passed mode={} scoped_count={}",
                        loaded.chromecast_voice_mode.log_token(),
                        loaded.chromecast_voice_modes.len()
                    ));
                    platform.set_auto_switch_input_method(
                        loaded.auto_switch_input_method_enabled,
                        loaded.auto_switch_input_method_target.clone(),
                        loaded.auto_switch_input_method_restore,
                    );
                    sayall_windows::gatt_note(format!(
                        "ime_auto_switch action=restore phase=completed terminal_result=passed enabled={} target_set={} restore={}",
                        loaded.auto_switch_input_method_enabled,
                        loaded.auto_switch_input_method_target.is_some(),
                        loaded.auto_switch_input_method_restore
                    ));
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "shortcut_settings feature=voice_input_tool action=restore phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=cold_start_fallback retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                }
            }

            // 增益（对齐 Mac：0 dB = 原始音量）。启动即把持久化值推给平台，
            // 否则重启后管道会退回 0 dB，直到用户再碰一次滑块。
            platform.set_gain_db(saved_settings.gain_db);
            sayall_windows::gatt_note(format!(
                "audio_settings feature=gain action=restore phase=completed terminal_result=passed gain_db={}",
                saved_settings.gain_db
            ));

            #[cfg(not(windows))]
            let _ = saved_settings;

            // 语义按键边沿与手势事件 → 前端（画布高亮与单击/双击/长按反馈）。
            register_button_events(&platform, app.handle().clone());
            register_shortcut_capture_events(app.handle().clone());

            // 系统强调色实时跟随（2026-09-27）：Rust 侧 message-only 窗口监听
            // WM_SETTINGCHANGE("ImmersiveColorSet")，去抖后经事件推送前端重新
            // 派生 --accent* 变量；用户在系统设置里换强调色无需重启应用。注册
            // 失败只记日志：实时跟随不可用但首次读取仍有效，不影响语音链路。
            {
                let accent_handle = app.handle().clone();
                #[cfg(windows)]
                let accent_pointer = platform.phone_remote_pointer();
                #[cfg(windows)]
                let accent_callback: Arc<dyn Fn(accent::AccentColor) + Send + Sync> =
                    Arc::new(move |color| {
                        if let Some(pointer) = accent_pointer.as_ref() {
                            pointer.set_accent_color(color.r, color.g, color.b);
                        }
                        let _ = accent_handle.emit("system-accent-changed", color);
                    });
                #[cfg(not(windows))]
                let accent_callback: Arc<dyn Fn(accent::AccentColor) + Send + Sync> =
                    Arc::new(move |color| {
                        let _ = accent_handle.emit("system-accent-changed", color);
                    });
                let watcher_registered = accent::spawn_change_watcher(accent_callback);
                // 首次读取放到独立线程：只影响光标光圈的初始颜色，不阻塞启动。
                #[cfg(windows)]
                if let Some(pointer) = platform.phone_remote_pointer() {
                    let _ = std::thread::Builder::new()
                        .name("sayall-pointer-accent".to_owned())
                        .spawn(move || {
                            if let Some(color) = accent::read_system_accent_color() {
                                pointer.set_accent_color(color.r, color.g, color.b);
                            }
                        });
                }
                sayall_windows::gatt_note(format!(
                    "accent_color action=watcher_register phase=completed terminal_result={} reason={}",
                    if watcher_registered { "passed" } else { "failed" },
                    if watcher_registered {
                        "watcher_started"
                    } else {
                        "watcher_unavailable"
                    },
                ));
            }

            // Raw Input 监听自愈：启动即尝试，失败（遥控器休眠/未连接）进入
            // 10 秒重试循环；用户在按键页显式停止（Stopped）时不重试。
            spawn_raw_input_supervisor(Arc::clone(&platform));

            // 仿真构建 + 指定脚本（`SAYALL_HARDWARE_SIGNAL_SCRIPT`）：回放硬件信号
            // （按键边沿、ATVV 语音帧），事件走生产解析链路 —— 没有物理遥控器也能
            // 覆盖 onboarding 向导与按键链路（见 hardware-simulation 仓库）。
            #[cfg(feature = "runtime-simulation")]
            if let Some(script_path) = std::env::var_os("SAYALL_HARDWARE_SIGNAL_SCRIPT") {
                Arc::clone(&platform)
                    .start_hardware_script_replay(std::path::PathBuf::from(script_path));
            }

            // 回眸：归档目录只用本机 LOCALAPPDATA；取不到时退回 Tauri 的本地数据目录。
            let transcript_root = transcripts::TranscriptStore::default_root().unwrap_or_else(|_| {
                sayall_windows::gatt_note(
                    "transcript_archive action=resolve_root phase=completed result=fallback reason=localappdata_unavailable"
                        .to_owned(),
                );
                app.path()
                    .app_local_data_dir()
                    .unwrap_or_else(|_| std::env::temp_dir())
                    .join("SayAll")
                    .join("transcripts")
                    .join("v1")
            });
            let transcript_store = Arc::new(transcripts::TranscriptStore::new(transcript_root));
            let capture_store = Arc::clone(&transcript_store);
            let capture_app = app.handle().clone();
            let capture_platform = Arc::clone(&platform);
            platform.set_transcript_capture_sink(Arc::new(
                move |capture: sayall_windows::transcript_capture::CapturedTranscript| {
                    let store = Arc::clone(&capture_store);
                    let app = capture_app.clone();
                    let platform = Arc::clone(&capture_platform);
                    std::thread::spawn(move || {
                        // 撤销与落盘线程存在时间窗：写盘前再查一次允许列表，
                        // 防止已移除 App 的记录在 delete_application_identity 之后落盘。
                        if !platform.is_transcript_application_allowed(&capture.application_key) {
                            sayall_windows::gatt_note(
                                "transcript_archive action=append phase=completed result=skipped reason=policy_revoked"
                                    .to_owned(),
                            );
                            return;
                        }
                        let record = sayall_core::transcripts::TranscriptRecord {
                            schema_version: sayall_core::TRANSCRIPT_SCHEMA_VERSION,
                            id: capture.session_id.clone(),
                            session_id: capture.session_id.clone(),
                            started_at_ms: capture.started_at_ms,
                            ended_at_ms: capture.ended_at_ms,
                            local_date_key: capture.local_date_key,
                            utc_offset_minutes: capture.utc_offset_minutes,
                            application_key: capture.application_key.clone(),
                            application_name: capture.application_name,
                            source: capture.source,
                            original_transcript: capture.text,
                            capture_method_version: sayall_core::CAPTURE_METHOD_VERSION,
                        };
                        if let Some(icon) = capture.icon_png.as_deref() {
                            if store.write_icon(&capture.application_key, icon).is_err() {
                                sayall_windows::gatt_note(
                                    "transcript_archive action=write_icon phase=completed result=failed reason=icon_cache_failed"
                                        .to_owned(),
                                );
                            }
                        }
                        match store.append(record) {
                            Ok(_) => {
                                sayall_windows::gatt_note(format!(
                                    "transcript_archive action=append phase=completed result=passed application_key={}",
                                    capture.application_key
                                ));
                                let _ = app.emit(
                                    "transcript-captured",
                                    transcripts::TranscriptCapturedEvent {
                                        application_key: capture.application_key,
                                        session_id: capture.session_id,
                                    },
                                );
                            }
                            Err(_) => {
                                sayall_windows::gatt_note(
                                    "transcript_archive action=append phase=completed result=failed error_domain=archive error_code=append_failed retryable=true"
                                        .to_owned(),
                                );
                            }
                        }
                    });
                },
            ));
            let recording_app = app.handle().clone();
            let recording_store = Arc::clone(&transcript_store);
            platform.set_transcript_audio_recording_finished_sink(Arc::new(move |session_id| {
                recording_store.invalidate_snapshot_cache();
                let _ = recording_app.emit(
                    "transcript-recording-finished",
                    transcripts::TranscriptRecordingFinishedEvent { session_id },
                );
            }));
            let repaired_allowed = sayall_windows::repair_transcript_allowed_applications(
                saved_settings.local_transcript_allowed_applications.clone(),
            );
            if repaired_allowed != saved_settings.local_transcript_allowed_applications {
                match settings.save_local_transcript_allowed_applications(repaired_allowed.clone()) {
                    Ok(()) => {
                        saved_settings.local_transcript_allowed_applications = repaired_allowed;
                        sayall_windows::gatt_note(
                            "transcript_settings action=repair_allowed_applications phase=completed result=passed changed=true"
                                .to_owned(),
                        );
                    }
                    Err(_) => {
                        sayall_windows::gatt_note(
                            "transcript_settings action=repair_allowed_applications phase=completed result=failed reason=settings_save_failed"
                                .to_owned(),
                        );
                    }
                }
            } else {
                sayall_windows::gatt_note(
                    "transcript_settings action=repair_allowed_applications phase=completed result=passed changed=false"
                        .to_owned(),
                );
            }
            platform.set_transcript_capture_enabled(
                saved_settings.local_transcript_history_enabled,
            );
            platform.set_transcript_audio_recording_enabled(
                saved_settings.local_original_audio_recording_enabled,
            );
            platform.set_transcript_allowed_applications(
                saved_settings.local_transcript_allowed_applications.clone(),
            );

            // 版本号唯一来源是 tauri.conf.json；私有会员/匿名上传组件必须拿到
            // 同一个 package_info 值，不能再用编译期 CARGO_PKG_VERSION（占位 0.0.0）。
            let diagnostic_upload = Arc::new(DiagnosticUploadService::new(
                diagnostic_upload::DiagnosticUploadMetadata {
                    voice_tool: saved_settings.voice_input_tool,
                    app_language: saved_settings.application_language,
                },
            ));
            let membership_runtime = membership::install(
                usage_statistics_path.clone(),
                app.package_info().version.to_string(),
            );
            // 移动端连接私有组件（可选）：公开构建返回 unavailable，分区不渲染。
            #[cfg(windows)]
            let phone_remote_attention: Option<Arc<dyn Fn() + Send + Sync>> = {
                let attention_app = app.handle().clone();
                Some(Arc::new(move || {
                    show_main_window(&attention_app, "phone_remote_approval");
                }))
            };
            #[cfg(not(windows))]
            let phone_remote_attention: Option<Arc<dyn Fn() + Send + Sync>> = None;
            let phone_remote_runtime = remote::install(remote::PhoneRemoteAccess {
                platform: Arc::clone(&platform),
                membership: Arc::clone(&membership_runtime),
                app_version: app.package_info().version.to_string(),
                on_approval: phone_remote_attention,
                #[cfg(windows)]
                audio: platform.phone_remote_audio(),
                #[cfg(windows)]
                button_mapping: platform.phone_remote_button_mapping(),
                #[cfg(windows)]
                voice: platform.phone_remote_voice(),
                #[cfg(windows)]
                pointer: platform.phone_remote_pointer(),
            });
            // 键位方案私有组件（可选）：未注入时空壳返回 false，入口不出现。
            button_profiles::install(
                app.handle(),
                Arc::clone(&platform),
                Arc::clone(&membership_runtime),
            );

            let warm_settings = settings.clone();
            let warm_transcripts = Arc::clone(&transcript_store);
            app.manage(AppState {
                platform,
                settings,
                usage,
                membership: membership_runtime,
                phone_remote: phone_remote_runtime,
                pending_update: std::sync::Mutex::new(None),
                update_check_generation: std::sync::atomic::AtomicU64::new(0),
                update_completed_version: std::sync::Mutex::new(
                    completed_update.then(|| app.package_info().version.to_string()),
                ),
                transcripts: transcript_store,
                transcript_allowlist_lock: std::sync::Mutex::new(()),
                remote_device_mutation,
                diagnostic_upload,
            });
            // 首次进入回眸不必等待磁盘扫描：启动稳定后在后台预热一次快照缓存。
            let _ = std::thread::Builder::new()
                .name("sayall-reflections-warm".to_owned())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    let snapshot =
                        transcript_snapshot_from_stores(&warm_settings, &warm_transcripts);
                    sayall_windows::gatt_note(format!(
                        "transcript_archive action=warm phase=completed result=passed records={} recordings={}",
                        snapshot.records.len(),
                        snapshot.recordings.len()
                    ));
                });
            app.manage(recommendations::RecommendationsState::default());
            // 按键宿主进程（切片 1：骨架/握手/生命周期；钩子迁移见后续切片）：
            // 失败仅记录日志并保持 fail-open，不阻塞启动。
            let _ = sayall_windows::key_host::start_global();
            #[cfg(windows)]
            if let Some(window) = main_window(app.handle()) {
                install_window_key_subclass(&window);
                install_window_min_size_subclass(&window);
            }
            #[cfg(windows)]
            if let Some(webview) = main_webview(app.handle()) {
                observe_webview_failure(&webview);
                install_ctrl_w_accelerator(&webview);
            }
            // 安装/升级前的优雅退出监听（2026-09-16）：安装器会先请求退出、
            // 再考虑强杀（详见函数注释）。
            spawn_installer_graceful_exit_watcher(app.handle().clone());
            // 二次启动（双击快捷方式 / 再点启动图标）→ 显示主窗口的监听端。
            spawn_second_instance_listener(app.handle().clone());
            // "打开无线麦"（自身窗口）后的 tao 可见性缓存同步：`app_launcher` 用
            // Win32 `ShowWindow` 显示已隐藏的自身主窗口（同步生效，其后抢前台才有
            // 意义），但那会绕过 tao 的 `WindowFlags::VISIBLE` 缓存，使随后点 X 的
            // `window.hide()` 被判为"无差异"而跳过——窗口关不进托盘（2026-09-16
            // 真机实测）。这里用 tao 的 `show()` 把缓存置回"可见"；窗口已可见时为
            // 幂等无副作用。显示与隐藏同走一条事件队列，FIFO 保证同步在前。
            //
            // 同一入口还必须恢复隐藏期间挂起的 WebView：`ShowWindow` 只让窗口可见，
            // 不会调用 `resume_webviews_after_show`；漏掉时窗口已显示、页面停在白屏
            // （2026-12-11 现场：主页键 → 打开无线麦，8 秒内 suspend 仍报
            // already_suspended，且全程没有 resume 日志）。
            {
                let handle = app.handle().clone();
                sayall_windows::app_launcher::set_self_show_sync(move || {
                    if let Some(window) = main_window(&handle) {
                        let _ = window.show();
                    }
                    #[cfg(windows)]
                    if !main_window_hidden(&handle) {
                        MINIMIZE_TRANSITION.clear();
                        resume_webviews_after_show(&handle, "self_shown");
                    }
                });
            }
            // "打开别的应用"前把自身主窗口退出置顶。自身若带 `WS_EX_TOPMOST`，
            // 前台焦点虽然切给了目标，Z 序上却永远压着它——日志 `foreground_observed`
            // 全绿、用户只看到无线麦（2026-11-05 现场）。产品从未主动置顶主窗口，
            // 该样式来自外部工具或历史状态，所以这里不追来源，直接按结果兜底。
            {
                let handle = app.handle().clone();
                sayall_windows::app_launcher::set_self_drop_topmost(move || {
                    let Some(window) = main_window(&handle) else {
                        return false;
                    };
                    let Ok(hwnd) = window.hwnd() else {
                        return false;
                    };
                    // 先读 Win32 样式：绝大多数窗口本来就没置顶，这里零开销地
                    // 返回 false，不产生任何跨线程 dispatch（本回调可能来自引擎线程、
                    // 主线程或 Tauri 窗口事件；一次按键可能被多个候选窗口各调一次）。
                    let dropped =
                        sayall_windows::app_launcher::drop_window_topmost(hwnd.0 as isize);
                    if dropped {
                        // 样式已清，同步让 tao 的 `ALWAYS_ON_TOP` flag 归零：否则它
                        // 下一次 `set_window_flags`（show/hide/聚焦都会走）会按旧 flag
                        // 把 `WS_EX_TOPMOST` 再 OR 回来，撤顶变成一次性的。
                        let _ = window.set_always_on_top(false);
                        sayall_windows::gatt_note(
                            "app_launcher action=drop_self_topmost terminal_result=passed"
                                .to_owned(),
                        );
                    }
                    dropped
                });
            }
            // 启动时主动撤掉历史遗留的置顶位：主窗口带 `WS_EX_TOPMOST` 时，
            // Alt+Tab 切走后焦点虽已给目标，Z 序上仍压着它（2026-11-19 反馈
            // 「上一个应用是无线麦时连按两下卡死」）。打开应用的入口只在
            // `activate_or_launch` 撤顶，覆盖不到启动即带置顶位的旧状态。
            let startup_topmost_dropped =
                sayall_windows::app_launcher::request_self_drop_topmost();
            sayall_windows::gatt_note(format!(
                "window_topmost_guard reason=startup dropped={startup_topmost_dropped} terminal_result=passed"
            ));
            sayall_windows::gatt_note(
                "app_lifecycle event=tauri_setup phase=completed terminal_result=passed window_created=true state_managed=true".to_owned(),
            );
            Ok(())
        });

    let builder = builder
        // 关闭主窗口 → 隐藏到托盘驻留（托盘菜单"退出"才真正退出）。
        // 注意：**不能**依赖 Drop 做退出清理——Tauri 的 `run()` 收尾是
        // `std::process::exit`，不执行析构；退出收尾统一在
        // `RunEvent::ExitRequested` 里显式做（见 `shutdown_platform_for_exit`）。
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    // `hide()` 的返回值只说明"消息已投递"，不代表窗口真的隐藏了，
                    // 因此同时记录 hide 前后 tao 报告的实际可见性：`visible_after=true`
                    // 表示窗口仍在屏幕上（hide 未生效），可直接否证"已隐藏到托盘"。
                    let visible_before = window.is_visible().unwrap_or(true);
                    let hide_result = window.hide();
                    let visible_after = window.is_visible().unwrap_or(true);
                    sayall_windows::gatt_note(format!(
                        "window_close action=hide_to_tray label=main hide_result={hide_result:?} visible_before={visible_before} visible_after={visible_after} prevent_close=true"
                    ));
                    if main_window_hidden(window.app_handle()) {
                        MINIMIZE_TRANSITION.clear();
                        suspend_hidden_webviews(window.app_handle(), "hide_to_tray");
                    }
                    api.prevent_close();
                }
            } else if let tauri::WindowEvent::Focused(true) = event {
                // 与 Mac 一致：窗口回焦不刷新会员（会员刷新在启动到期维护、
                // 休眠唤醒、网络恢复、进入会员页、支付跟进和手动刷新时发生）。
                if window.label() == "main" {
                    // 回焦后恢复正常内存目标（失焦期间允许 WebView2 回收缓存）。
                    if let Some(webview) = main_webview(window.app_handle()) {
                        webview_memory::set_memory_level(&webview, "main", "focus_gained", false);
                    }
                    recommendations::set_memory_level_if_active(
                        window.app_handle(),
                        "focus_gained",
                        false,
                    );
                }
            } else if let tauri::WindowEvent::Focused(false) = event {
                // 工具选择后的一次性输入法对齐（2026-10-03）：用户刚在连接页选过工具、
                // 且当时前台是自身窗口（不能立即切——TSF 会话切换曾致 WebView 整页重载，
                // Bugs/2026-09-12）时，这里在焦点离开后再切一次，让后续语音键按下时
                // 系统输入法已对齐。未布防时是 no-op。
                if window.label() == "main" {
                    #[cfg(windows)]
                    {
                        use windows::Win32::UI::Input::KeyboardAndMouse::{
                            GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
                        };
                        let foreground = sayall_windows::focus_windows::foreground_executable_path()
                            .and_then(|path| {
                                std::path::Path::new(&path)
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                            })
                            .unwrap_or_else(|| "unknown".to_owned());
                        let left_down =
                            unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
                        let right_down =
                            unsafe { GetAsyncKeyState(VK_RBUTTON.0 as i32) } < 0;
                        sayall_windows::gatt_note(format!(
                            "window_focus_lost foreground_exe={foreground} left_button_down={left_down} right_button_down={right_down}"
                        ));
                    }
                    // Alt+Tab / Win+D 切走时先撤顶：若主窗口带 `WS_EX_TOPMOST`，
                    // 焦点虽已切给目标，Z 序上仍会把它压在下面，表现为“切不过去/
                    // 卡死”（2026-11-19 反馈：上一个应用是无线麦时连按两下）。
                    // 启动入口只能清历史状态；这里覆盖运行期间被外部工具重新置顶。
                    let dropped = sayall_windows::app_launcher::request_self_drop_topmost();
                    if dropped {
                        sayall_windows::gatt_note(
                            "window_topmost_guard reason=focus_lost dropped=true terminal_result=passed"
                                .to_owned(),
                        );
                    }
                    // 窗口仍可见但用户切到其它应用：让 WebView2 回收缓存；
                    // 回焦时恢复 NORMAL。真正隐藏/最小化走 suspend，级别也是 LOW。
                    if let Some(webview) = main_webview(window.app_handle()) {
                        webview_memory::set_memory_level(&webview, "main", "focus_lost", true);
                    }
                    recommendations::set_memory_level_if_active(
                        window.app_handle(),
                        "focus_lost",
                        true,
                    );
                }
            } else if window.label() == "main"
                && matches!(
                    event,
                    tauri::WindowEvent::Resized(_) | tauri::WindowEvent::ScaleFactorChanged { .. }
                )
            {
                if matches!(event, tauri::WindowEvent::Resized(_)) {
                    let minimized = window.is_minimized().unwrap_or(false);
                    match MINIMIZE_TRANSITION.transition(minimized) {
                        Some(true) => {
                            suspend_hidden_webviews(window.app_handle(), "minimized")
                        }
                        Some(false) => {
                            resume_webviews_after_show(window.app_handle(), "restored")
                        }
                        None => {}
                    }
                }
                // 推荐页子 WebView 的位置/尺寸不是 CSS 布局的一部分；窗口缩放和
                // 跨屏 DPI 变化后按固定侧栏宽度重新贴边（页面未显示时是 no-op）。
                recommendations::relayout(window.app_handle());
            }
        });

    #[cfg(feature = "runtime-simulation")]
    let builder = builder.invoke_handler(tauri::generate_handler![
        get_runtime_snapshot,
        get_phone_remote_snapshot,
        get_usage_profile,
        get_membership_snapshot,
        start_phone_remote_ios,
        stop_phone_remote_ios,
        set_phone_remote_button_titles,
        approve_phone_remote,
        deny_phone_remote,
        clear_phone_remote_trusted_devices,
        start_phone_remote_web,
        stop_phone_remote_web,
        refresh_membership,
        refresh_membership_passive,
        refresh_membership_if_due,
        start_membership_email_login,
        verify_membership_email_login,
        logout_membership,
        redeem_membership,
        get_membership_catalog,
        purchase_membership,
        refresh_membership_purchase,
        clear_membership_purchase,
        open_membership_checkout,
        create_membership_payment_handoff,
        refresh_membership_payment_handoff,
        get_membership_payment_handoff,
        get_membership_environment,
        open_membership_payment_scheme,
        clear_membership_payment_handoff,
        expire_membership_payment_handoff,
        create_membership_alipay_purchase,
        refresh_membership_alipay_purchase,
        get_membership_alipay_purchase,
        expire_membership_alipay_purchase,
        fetch_supplemental_update_badge,
        open_membership_link,
        open_membership_external_url,
        get_system_accent_color,
        get_diagnostic_report,
        record_diagnostic_summary_copied,
        get_diagnostic_upload_state,
        send_diagnostic_logs,
        open_log_directory,
        export_diagnostic_bundle,
        open_windows_settings,
        hide_main_window,
        hide_main_window_from_title_bar,
        show_recommendations,
        retry_recommendations,
        update_recommendations_accent,
        set_recommendations_header_offset,
        hide_recommendations,
        capture_recommendations_preview,
        hide_recommendations_for_mailto_dialog,
        restore_recommendations_after_mailto_dialog,
        open_recommendations_website,
        open_recommendations_mailto,
        go_back_recommendations,
        scan_paired_remotes,
        get_connection_snapshot,
        get_remote_devices_snapshot,
        connect_remote,
        disconnect_remote,
        disconnect_remote_device,
        remove_remote_device,
        set_active_remote_device,
        list_audio_endpoints,
        get_audio_snapshot,
        select_audio_endpoint,
        get_raw_input_snapshot,
        get_rc003_etw_status,
        get_setup_requirements,
        get_vb_cable_service_installed,
        repair_phone_service,
        start_raw_input,
        stop_raw_input,
        set_mapping_suspension,
        begin_key_observation,
        end_key_observation,
        get_button_mappings,
        get_effective_button_mappings,
        save_button_mappings,
        reset_button_mappings,
        export_personalized_configuration,
        import_personalized_configuration,
        button_profiles::button_profiles_snapshot,
        button_profiles::button_profiles_access,
        button_profiles::button_profiles_pick_import_file,
        button_profiles::button_profiles_pick_export_file,
        button_profiles::button_profiles_take_open_file,
        button_profiles::button_profiles_dispatch,
        get_combined_actions,
        save_macro,
        delete_macro,
        export_combined_actions,
        import_combined_actions,
        test_macro,
        test_macro_definition,
        test_macro_step,
        cancel_macro,
        get_macro_run_status,
        get_script_authorization_snapshot,
        set_scripts_enabled,
        authorize_script_step,
        pick_script_file,
        test_button_mapping,
        learn_focus_target,
        learn_focus_point,
        macro_references,
        common_phrase_panel::common_phrase_panel_available,
        common_phrase_panel::common_phrase_panel_snapshot,
        common_phrase_panel::close_common_phrase_panel,
        common_phrase_panel::select_common_phrase,
        common_phrase_panel::common_phrase_dispatch,
        test_app_focus,
        learn_scroll_region,
        test_scroll_region,
        activate_app_for_learning,
        list_preset_apps,
        resolve_preset_target,
        get_application_icon,
        pick_custom_app,
        pick_transcript_app,
        scan_registered_apps,
        scan_transcript_registered_apps,
        validate_transcript_allowed_application,
        get_button_mapping_snapshot,
        start_shortcut_capture,
        stop_shortcut_capture,
        get_send_input_snapshot,
        get_voice_hold_hotkey,
        set_voice_hold_hotkey,
        get_voice_input_tool,
        set_voice_input_tool,
        restore_voice_input_tool,
        get_chromecast_voice_mode,
        set_chromecast_voice_mode,
        get_lock_mapping_selection,
        set_lock_mapping_selection,
        get_gain_db,
        set_gain_db,
        get_transcript_history,
        set_transcript_history_enabled,
        set_transcript_audio_recording_enabled,
        add_transcript_allowed_application,
        remove_transcript_allowed_application,
        get_transcript_audio,
        export_transcript_audio,
        delete_transcript_recording,
        delete_transcript,
        delete_all_transcripts,
        get_vokie_installation,
        get_typeless_running,
        get_typeless_installation,
        launch_vokie,
        launch_typeless,
        quit_vokie,
        quit_typeless,
        get_other_voice_hotkey,
        set_other_voice_hotkey,
        get_voice_tool_hotkey,
        set_voice_tool_hotkey,
        save_other_voice_shortcut,
        get_voice_custom_shortcuts,
        set_voice_custom_shortcuts,
        list_voice_input_methods,
        get_auto_switch_input_method,
        set_auto_switch_input_method,
        get_onboarding_state,
        save_onboarding_step,
        save_onboarding_control_source,
        restart_onboarding,
        complete_onboarding,
        skip_onboarding,
        stage_onboarding_voice_binding,
        get_theme_preference,
        set_theme_preference,
        get_application_language,
        set_application_language,
        get_launch_at_login,
        set_launch_at_login,
        get_open_window_at_launch,
        set_open_window_at_launch,
        take_update_completed_version,
        report_theme_result,
        get_app_icon,
        set_app_icon,
        get_app_update_preferences,
        set_app_update_preferences,
        check_app_update,
        install_app_update,
        report_frontend_event,
        report_voice_input_event,
        run_runtime_simulation_voice_session,
        get_runtime_simulation_options,
        complete_runtime_simulation_smoke
    ]);
    #[cfg(not(feature = "runtime-simulation"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        get_runtime_snapshot,
        get_phone_remote_snapshot,
        get_usage_profile,
        get_membership_snapshot,
        start_phone_remote_ios,
        stop_phone_remote_ios,
        set_phone_remote_button_titles,
        approve_phone_remote,
        deny_phone_remote,
        clear_phone_remote_trusted_devices,
        start_phone_remote_web,
        stop_phone_remote_web,
        refresh_membership,
        refresh_membership_passive,
        refresh_membership_if_due,
        start_membership_email_login,
        verify_membership_email_login,
        logout_membership,
        redeem_membership,
        get_membership_catalog,
        purchase_membership,
        refresh_membership_purchase,
        clear_membership_purchase,
        open_membership_checkout,
        create_membership_payment_handoff,
        refresh_membership_payment_handoff,
        get_membership_payment_handoff,
        get_membership_environment,
        open_membership_payment_scheme,
        clear_membership_payment_handoff,
        expire_membership_payment_handoff,
        create_membership_alipay_purchase,
        refresh_membership_alipay_purchase,
        get_membership_alipay_purchase,
        expire_membership_alipay_purchase,
        fetch_supplemental_update_badge,
        open_membership_link,
        open_membership_external_url,
        get_system_accent_color,
        get_diagnostic_report,
        record_diagnostic_summary_copied,
        get_diagnostic_upload_state,
        send_diagnostic_logs,
        open_log_directory,
        export_diagnostic_bundle,
        open_windows_settings,
        hide_main_window,
        hide_main_window_from_title_bar,
        show_recommendations,
        retry_recommendations,
        update_recommendations_accent,
        set_recommendations_header_offset,
        hide_recommendations,
        capture_recommendations_preview,
        hide_recommendations_for_mailto_dialog,
        restore_recommendations_after_mailto_dialog,
        open_recommendations_website,
        open_recommendations_mailto,
        go_back_recommendations,
        scan_paired_remotes,
        get_connection_snapshot,
        get_remote_devices_snapshot,
        connect_remote,
        disconnect_remote,
        disconnect_remote_device,
        remove_remote_device,
        set_active_remote_device,
        list_audio_endpoints,
        get_audio_snapshot,
        select_audio_endpoint,
        get_raw_input_snapshot,
        get_rc003_etw_status,
        get_setup_requirements,
        get_vb_cable_service_installed,
        repair_phone_service,
        start_raw_input,
        stop_raw_input,
        set_mapping_suspension,
        begin_key_observation,
        end_key_observation,
        get_button_mappings,
        get_effective_button_mappings,
        save_button_mappings,
        reset_button_mappings,
        export_personalized_configuration,
        import_personalized_configuration,
        button_profiles::button_profiles_snapshot,
        button_profiles::button_profiles_access,
        button_profiles::button_profiles_pick_import_file,
        button_profiles::button_profiles_pick_export_file,
        button_profiles::button_profiles_take_open_file,
        button_profiles::button_profiles_dispatch,
        get_combined_actions,
        save_macro,
        delete_macro,
        export_combined_actions,
        import_combined_actions,
        test_macro,
        test_macro_definition,
        test_macro_step,
        cancel_macro,
        get_macro_run_status,
        get_script_authorization_snapshot,
        set_scripts_enabled,
        authorize_script_step,
        pick_script_file,
        test_button_mapping,
        learn_focus_target,
        learn_focus_point,
        macro_references,
        common_phrase_panel::common_phrase_panel_available,
        common_phrase_panel::common_phrase_panel_snapshot,
        common_phrase_panel::close_common_phrase_panel,
        common_phrase_panel::select_common_phrase,
        common_phrase_panel::common_phrase_dispatch,
        test_app_focus,
        learn_scroll_region,
        test_scroll_region,
        activate_app_for_learning,
        list_preset_apps,
        resolve_preset_target,
        get_application_icon,
        pick_custom_app,
        pick_transcript_app,
        scan_registered_apps,
        scan_transcript_registered_apps,
        validate_transcript_allowed_application,
        get_button_mapping_snapshot,
        start_shortcut_capture,
        stop_shortcut_capture,
        get_send_input_snapshot,
        get_voice_hold_hotkey,
        set_voice_hold_hotkey,
        get_voice_input_tool,
        set_voice_input_tool,
        restore_voice_input_tool,
        get_chromecast_voice_mode,
        set_chromecast_voice_mode,
        get_lock_mapping_selection,
        set_lock_mapping_selection,
        get_gain_db,
        set_gain_db,
        get_transcript_history,
        set_transcript_history_enabled,
        set_transcript_audio_recording_enabled,
        add_transcript_allowed_application,
        remove_transcript_allowed_application,
        get_transcript_audio,
        export_transcript_audio,
        delete_transcript_recording,
        delete_transcript,
        delete_all_transcripts,
        get_vokie_installation,
        get_typeless_running,
        get_typeless_installation,
        launch_vokie,
        launch_typeless,
        quit_vokie,
        quit_typeless,
        get_other_voice_hotkey,
        set_other_voice_hotkey,
        get_voice_tool_hotkey,
        set_voice_tool_hotkey,
        save_other_voice_shortcut,
        get_voice_custom_shortcuts,
        set_voice_custom_shortcuts,
        list_voice_input_methods,
        get_auto_switch_input_method,
        set_auto_switch_input_method,
        get_onboarding_state,
        save_onboarding_step,
        save_onboarding_control_source,
        restart_onboarding,
        complete_onboarding,
        skip_onboarding,
        stage_onboarding_voice_binding,
        get_theme_preference,
        set_theme_preference,
        get_application_language,
        set_application_language,
        get_launch_at_login,
        set_launch_at_login,
        get_open_window_at_launch,
        set_open_window_at_launch,
        take_update_completed_version,
        report_theme_result,
        get_app_icon,
        set_app_icon,
        get_app_update_preferences,
        set_app_update_preferences,
        check_app_update,
        install_app_update,
        report_frontend_event,
        report_voice_input_event
    ]);

    // 退出收尾（2026-09-16）：`RunEvent::ExitRequested` 覆盖全部退出入口
    // （托盘"退出"、更新器安装完成后的退出、外部请求）。必须在此显式关闭 BLE
    // 会话——`run()` 收尾用的是 `std::process::exit`，析构不会执行。
    let built = builder.build(context);
    if let Err(_) = built.map(|app| {
        app.run(|handle, event| {
            if let tauri::RunEvent::ExitRequested { .. } = event {
                shutdown_platform_for_exit(handle);
            }
        })
    }) {
        sayall_windows::gatt_note(
            "app_lifecycle event=event_loop phase=completed terminal_result=failed error_domain=tauri error_code=run_failed reason=event_loop_failed retryable=false".to_owned(),
        );
        panic!("failed to run SayAll Windows app");
    }
    sayall_windows::gatt_note(
        "app_lifecycle event=process_exit phase=completed terminal_result=passed".to_owned(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 扫描失败日志只落稳定分类 token，方便现场按 `error_code` 归因。
    #[test]
    fn scan_error_codes_are_stable_tokens() {
        assert_eq!(
            scan_error_code(&sayall_windows::PlatformError::UnsupportedPlatform),
            "unsupported_platform"
        );
        assert_eq!(
            scan_error_code(&sayall_windows::PlatformError::WindowsApi("x".into())),
            "windows_api"
        );
        assert_eq!(
            scan_error_code(&sayall_windows::PlatformError::OperationTimedOut),
            "operation_timed_out"
        );
        assert_eq!(
            scan_error_code(&sayall_windows::PlatformError::Gatt("x".into())),
            "platform"
        );
    }

    #[test]
    fn restoring_voice_tool_write_never_uses_the_selection_setter() {
        let calls = std::cell::RefCell::new(Vec::new());
        apply_voice_tool_write(
            VoiceToolWriteAction::Restore,
            Some(VoiceInputTool::Vokie),
            |_| calls.borrow_mut().push("set"),
            |tool| {
                calls.borrow_mut().push(match tool {
                    Some(VoiceInputTool::Vokie) => "restore:vokie",
                    _ => "restore:other",
                });
            },
        );
        assert_eq!(*calls.borrow(), vec!["restore:vokie"]);
    }

    #[test]
    fn user_selection_voice_tool_write_still_uses_the_selection_setter() {
        let calls = std::cell::RefCell::new(Vec::new());
        apply_voice_tool_write(
            VoiceToolWriteAction::UserSelect,
            Some(VoiceInputTool::Other),
            |tool| {
                calls.borrow_mut().push(match tool {
                    Some(VoiceInputTool::Other) => "set:other",
                    _ => "set:unexpected",
                });
            },
            |_| calls.borrow_mut().push("restore"),
        );
        assert_eq!(*calls.borrow(), vec!["set:other"]);
    }

    /// 手动回归（2026-11-10 用户现场）：程序选择返回的 `.lnk` 也必须能拿到 Shell 图标。
    /// 运行：
    ///   $env:SAYALL_TEST_SHORTCUT_PATH='C:\...\shortcut.lnk'
    ///   cargo test -p sayall-windows-app application_icon_from_shortcut -- --ignored
    #[test]
    #[ignore]
    fn application_icon_from_shortcut_returns_data_url() {
        let path = std::env::var("SAYALL_TEST_SHORTCUT_PATH")
            .expect("set SAYALL_TEST_SHORTCUT_PATH to a real .lnk");
        let icon = get_application_icon(path).expect("shortcut icon should be extracted");
        assert!(icon.starts_with("data:image/png;base64,"));
        assert!(icon.len() > 1000);
    }

    /// 安装器钩子源码。契约测试要在**构建期**读它：这些断言存在的理由就是
    /// "有人改了一侧、忘了另一侧"（2026-09-16 的僵死 Bug 正是文档写了规则、
    /// 安装器从未实现）。
    const INSTALLER_HOOKS: &str = include_str!("../windows/installer-hooks.nsh");

    /// 静默失效必须自己恢复，且在日志判据之外真做了动作（2026-10-13 现场：宿主进程重建
    /// 后 agent 消失、助手进程还活着，「全按键支持」静默失效 2.5 天，用户手动关开一次
    /// 开关才恢复）。判据两段：先给足时间（助手可能正在注入 / 握手），再按尝试次数防抖。
    /// 启动可见性（2026-10-19 用户定稿）：未完成向导必须显示；其余按设置。
    ///
    /// 阳性/阴性对照都钉住：关闭「启动时自动打开主面板」后，已完成向导的普通启动
    /// 只驻留托盘；但向导进行中必须显示，否则用户没有入口完成设置。
    #[test]
    fn startup_visibility_follows_onboarding_and_preference() {
        // 未完成向导：无论开关与更新状态都显示。
        assert!(should_show_main_window_on_startup(true, false, true));
        assert!(should_show_main_window_on_startup(true, false, false));
        assert!(should_show_main_window_on_startup(true, true, false));
        // 已完成向导 + 普通启动：只看开关。
        assert!(should_show_main_window_on_startup(false, false, true));
        assert!(!should_show_main_window_on_startup(false, false, false));
        // 已完成向导 + 本次启动前刚完成更新：开关关着也必须显示（Mac 同款）。
        assert!(should_show_main_window_on_startup(false, true, false));
    }

    /// 外部隐藏（非最小化）后 `window.show()` 可能因 tao 缓存仍报「可见」而空操作；
    /// 必须用 Win32 `SW_RESTORE` 兜底。2026-11-26 现场：托盘点击与二次启动均
    /// `reason=still_hidden`，补 `SW_RESTORE` 后恢复可见。
    #[test]
    #[cfg(windows)]
    fn hidden_main_window_needs_win32_restore_even_when_not_iconic() {
        assert!(needs_win32_restore_after_show(false, false));
        assert!(needs_win32_restore_after_show(true, true));
        assert!(!needs_win32_restore_after_show(false, true));
    }

    #[test]
    fn update_completed_version_is_taken_once() {
        let pending = std::sync::Mutex::new(Some("1.0.0".to_owned()));

        // 第一次取走：返回版本号并清空。
        assert_eq!(
            take_pending_update_completed_version(&pending),
            Some("1.0.0".to_owned())
        );
        // 同一次运行里再挂载页面不会再弹（对齐 Mac 的「只提示一次」）。
        assert_eq!(take_pending_update_completed_version(&pending), None);
        // 普通启动（没有更新完成）永远是 None，不编造版本号。
        assert_eq!(
            take_pending_update_completed_version(&std::sync::Mutex::new(None)),
            None
        );
    }

    /// 版本号唯一来源（2026-09-30 收敛）：安装包名、exe 版本资源、关于页显示、
    /// 更新器比较和诊断日志全部取自 `src-tauri/tauri.conf.json` 的 `version`。
    /// 运行期 `package_info().version` 必须与它一致——把版本号写回 Cargo.toml
    /// 或把 config 的 `version` 删掉都会静默改变产物版本，这里在构建期钉住。
    #[test]
    fn app_version_comes_from_tauri_config() {
        let config_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json");
        let raw = std::fs::read_to_string(config_path).expect("read tauri.conf.json");
        let config: serde_json::Value = serde_json::from_str(&raw).expect("parse tauri.conf.json");
        let configured = config["version"]
            .as_str()
            .expect("tauri.conf.json 必须显式带 version 字段（版本号唯一来源）");
        // 运行期类型在这里由注解固定（生产路径由 `builder.build(context)` 推断）。
        let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
        assert_eq!(context.package_info().version.to_string(), configured);
    }

    /// 去掉 NSIS 注释（`;` 到行尾）：注释里会引用被禁用的 API 名做说明，
    /// 负向断言必须在正文上做。
    fn strip_comments(source: &str) -> String {
        source
            .lines()
            .map(|line| line.split(';').next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn define_number(hooks: &str, name: &str) -> u64 {
        let prefix = format!("!define {name} ");
        let start = hooks
            .find(&prefix)
            .unwrap_or_else(|| panic!("安装器钩子缺少 `{prefix}`"))
            + prefix.len();
        hooks[start..]
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("`{name}` 必须是十进制数字字面量"))
    }

    fn macro_body(hooks: &str, name: &str) -> String {
        let opener = format!("!macro {name}");
        let start = hooks
            .find(&opener)
            .unwrap_or_else(|| panic!("安装器钩子缺少 `{opener}`"));
        let rest = &hooks[start..];
        let end = rest
            .find("!macroend")
            .unwrap_or_else(|| panic!("`{opener}` 未以 !macroend 结束"));
        rest[..end].to_owned()
    }

    #[test]
    fn exit_shutdown_claim_is_one_shot() {
        let done = AtomicBool::new(false);
        assert!(claim_exit_shutdown(&done), "首次调用应认领退出收尾");
        assert!(
            !claim_exit_shutdown(&done),
            "重复调用不得再次收尾：工作线程已关闭，再发一次只会落一条误导性的 failed 日志"
        );
        // 收尾**失败**后同样不重试：安装器给的宽限是有限的，二次等待会把退出拖过
        // 强杀线，反而丢掉"自己退出"这个前提。
        assert!(!claim_exit_shutdown(&done), "收尾失败后不得重试");
    }

    /// 安装器必须用**应用注册的那个事件名**请应用退出。
    /// 改名会让整套机制静默失效（安装器打不开事件 → 直接跳过 → 回落到强杀）。
    #[test]
    fn installer_hook_requests_graceful_exit_with_the_app_event_name() {
        let expected = format!(
            "!define SAYALL_GRACEFUL_EXIT_EVENT \"{}\"",
            sayall_windows::graceful_exit::GRACEFUL_EXIT_EVENT_NAME
        );
        assert!(
            INSTALLER_HOOKS.contains(&expected),
            "安装器事件名必须与应用常量逐字一致，缺少 `{expected}`"
        );

        let request = macro_body(INSTALLER_HOOKS, "SayAllRequestGracefulExit");
        for token in ["OpenEventW", "SetEvent", "CloseHandle"] {
            assert!(request.contains(token), "优雅退出宏缺少 `{token}`");
        }

        // 安装与卸载两条路径都会强杀正在运行的应用，都必须先请求退出。
        for hook in ["NSIS_HOOK_PREINSTALL", "NSIS_HOOK_PREUNINSTALL"] {
            assert!(
                macro_body(INSTALLER_HOOKS, hook)
                    .contains("!insertmacro SayAllRequestGracefulExit"),
                "`{hook}` 没有请求应用优雅退出"
            );
        }
    }

    /// 2026-11-14 用户现场：升级 1.9.2 时 `sayall-mcp.exe` 被 Codex/Claude Code
    /// 持有的 MCP 服务锁住，安装器停在“无法打开要写入的文件”。MCP 不在主程序
    /// 退出链路内，必须在覆盖文件前单独结束；安装和卸载两条路径都要做。
    /// 这里只守护静态契约，真实现场由安装器测试/真机验收覆盖。
    #[test]
    fn installer_stops_mcp_server_before_overwriting_its_image() {
        let stop = macro_body(INSTALLER_HOOKS, "SayAllStopMcp");
        for token in ["FindProcessCurrentUser", "taskkill", "SAYALL_MCP_IMAGE"] {
            assert!(stop.contains(token), "MCP 停止宏缺少 `{token}`");
        }
        assert!(
            stop.contains("Abort"),
            "MCP 进程在预算内未退出时必须中止安装，不能继续撞文件锁"
        );
        for (hook, expected) in [
            ("NSIS_HOOK_PREINSTALL", "SayAllStopMcp install 1"),
            ("NSIS_HOOK_PREUNINSTALL", "SayAllStopMcp uninstall 0"),
        ] {
            assert!(
                macro_body(INSTALLER_HOOKS, hook).contains(&format!("!insertmacro {expected}")),
                "`{hook}` 没有在覆盖 sayall-mcp.exe 前停止 MCP 服务"
            );
        }
    }

    /// 2026-12-10：彻底 frida-free。升级安装必须显式删除旧版本留下的
    /// sayall-helper*.exe / frida-gadget*.dll 与计划任务/运行目录；新机器无痕迹
    /// 时整段跳过。安装目录的负向断言见 verify-installed-payload-set.ps1。
    #[test]
    fn installer_removes_legacy_frida_helper_payload() {
        // 阶段一（PREINSTALL）：拷贝新文件前停旧助手并删任务。
        let stop = macro_body(INSTALLER_HOOKS, "SayAllStopLegacyHelper");
        for token in [
            "SayAll RC003 Helper",
            "rc003-capture-stop",
            "schtasks /end",
            "schtasks /delete",
            "taskkill /F /IM \"${SAYALL_HELPER_IMAGE}\"",
        ] {
            assert!(stop.contains(token), "旧 Helper 停止宏缺少 `{token}`");
        }
        let preinstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREINSTALL");
        assert!(
            preinstall.contains("!insertmacro SayAllStopLegacyHelper install"),
            "PREINSTALL 必须在拷贝文件前停止旧 Helper"
        );

        // 痕迹探测（两阶段共用）：只有发现旧 Helper 痕迹才处理，新机器文件删除零动作。
        let detect = macro_body(INSTALLER_HOOKS, "SayAllDetectLegacyHelper");
        assert!(
            detect.contains("System32\\Tasks\\SayAll RC003 Helper"),
            "旧 Helper 痕迹探测必须检查计划任务文件"
        );

        // 阶段二（POSTINSTALL / PREUNINSTALL）：驱逐 Frida 宿主并删旧载荷。
        let helper = macro_body(INSTALLER_HOOKS, "SayAllRemoveLegacyHelper");
        for token in [
            "SayAll RC003 Helper",
            "rc003-helper",
            "rc003-helper.old",
            "schtasks /delete",
            "--cleanup-helper",
            // 只删文件不够：仍映射旧 Gadget 的 WUDFHost 必须被驱逐。
            "--cleanup-frida-host",
            // 升级/卸载后安装目录不得残留任何旧载荷；锁住的登记到重启删除。
            "Delete /REBOOTOK \"$INSTDIR\\${SAYALL_HELPER_IMAGE}\"",
            "Delete /REBOOTOK \"$INSTDIR\\${SAYALL_HELPER_IMAGE_ARM64}\"",
            "Delete /REBOOTOK \"$INSTDIR\\${SAYALL_GADGET_IMAGE}\"",
            "Delete /REBOOTOK \"$INSTDIR\\${SAYALL_GADGET_IMAGE_ARM64}\"",
            "taskkill /F /IM \"${SAYALL_HELPER_IMAGE}\"",
            "rc003-reauth-required",
            "rc003-bridge.ini",
        ] {
            assert!(helper.contains(token), "旧 Helper 清理宏缺少 `{token}`");
        }
        assert!(
            macro_body(INSTALLER_HOOKS, "NSIS_HOOK_POSTINSTALL")
                .contains("!insertmacro SayAllRemoveLegacyHelper install"),
            "POSTINSTALL 必须驱逐 Frida 宿主并删除旧载荷（覆盖/应用内升级同路径）"
        );
        assert!(
            macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL")
                .contains("!insertmacro SayAllRemoveLegacyHelper uninstall"),
            "PREUNINSTALL 必须执行同一套宿主驱逐与旧载荷删除"
        );
        assert!(
            !INSTALLER_HOOKS.contains("SayAllStopHelper"),
            "退役的 SayAllStopHelper（为覆盖新助手而停止旧助手）不得留在安装器里"
        );
        for retired in [
            "SayAllReauthMarkerAge",
            "SayAllClearFreshReauthMarker",
            "SayAllResolveUninstallPending",
        ] {
            assert!(
                !INSTALLER_HOOKS.contains(retired),
                "退役的授权标记链路 `{retired}` 不得留在安装器里"
            );
        }
    }

    /// 2026-12-10：只删文件不够——旧版注入到 WUDFHost 的 Frida Gadget 必须
    /// 由随包采集器的 `--cleanup-frida-host` 驱逐。安装器与采集器两侧的
    /// 命令名/模块名在这里交叉钉住，改名即红。
    #[test]
    fn installer_evicts_frida_injected_hosts_via_collector() {
        const COLLECTOR_SOURCE: &str =
            include_str!("../../crates/sayall-bth-etw-collector/src/main.rs");
        assert!(
            INSTALLER_HOOKS.contains("--cleanup-frida-host"),
            "安装器必须调用采集器驱逐仍加载旧 Gadget 的 WUDFHost"
        );
        assert!(
            COLLECTOR_SOURCE.contains("\"--cleanup-frida-host\""),
            "采集器必须实现 --cleanup-frida-host"
        );
        assert!(
            COLLECTOR_SOURCE.contains("frida-gadget.dll")
                && COLLECTOR_SOURCE.contains("frida-gadget-arm64.dll"),
            "采集器必须按旧 Gadget 的两个文件名精确匹配"
        );
    }

    /// 第 6 项（2026-12-04）：手机语音服务随安装包部署。安装器必须在 POSTINSTALL
    /// 用 -SourceDir 模式部署服务并把 relay.allow 重钉到安装版 exe 的路径 + 哈希
    /// （换版后哈希变化不再需要手工重钉）；卸载必须移除服务本体，共享 USB/IP 驱动
    /// 保留（-RemoveDriver deferred）。
    #[test]
    fn installer_owns_phone_voice_service_lifecycle() {
        let ensure = macro_body(INSTALLER_HOOKS, "SayAllEnsurePhoneService");
        for token in [
            "phone-service\\payload\\PhoneHidBroker.exe",
            "-SourceDir",
            "-RelayServerAllow \"$INSTDIR\\sayall-windows-app.exe\"",
            // 2026-12-14: 自选安装目录时服务跟随应用所在盘；默认位置不变。
            "SayAllResolveDefaultAppDir",
            "-ServiceDir",
            "$INSTDIR\\service",
            "GetDriveTypeW",
            "service_dir=",
        ] {
            assert!(ensure.contains(token), "服务部署宏缺少 `{token}`");
        }
        let postinstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_POSTINSTALL");
        assert!(
            postinstall.contains("!insertmacro SayAllEnsurePhoneService"),
            "POSTINSTALL 必须部署手机语音服务"
        );
        let remove = macro_body(INSTALLER_HOOKS, "SayAllRemovePhoneService");
        for token in [
            "sc.exe stop",
            "sc.exe delete",
            "SayAllService",
            "SayAllPhoneVoiceTestSvc", // legacy identity removed on uninstall
            "relay.allow",
            "install.log",
            // 2026-12-14: 服务跟随安装目录后，卸载要同时清自选目录下的服务副本。
            "RMDir /r \"$INSTDIR\\service\"",
            // 执行器文件短暂被锁：重试后交给随包采集器改名 + 重启删除。
            "Service payload cleanup exit=",
            "Legacy service payload cleanup exit=",
            // 死键兜底：卸载时用随包采集器恢复键盘，并清理意图状态文件。
            "--d2-restore",
            "d2.state",
            // 只在真卸载时移除：原位调用（升级/维护卸载）删服务会制造删除竞态。
            "$EXEDIR != $INSTDIR",
        ] {
            assert!(remove.contains(token), "服务卸载宏缺少 `{token}`");
        }
        assert!(
            postinstall.contains("etw-reboot-pending"),
            "POSTINSTALL 首次写入 ETW 配置时必须留下重启标记"
        );
        let preuninstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL");
        assert!(
            preuninstall.contains("!insertmacro SayAllRemovePhoneService"),
            "PREUNINSTALL 必须移除手机语音服务"
        );
        // 2026-12-14：BthPort 配置撤销必须留在真卸载路径、且受真卸载门控——
        // 升级的原位卸载调用若删配置，POSTINSTALL 会误落重启标记（按键能用
        // 却提示重启）。
        assert!(
            preuninstall.contains("\"EtwLogSensitiveData\""),
            "PREUNINSTALL 真卸载时必须撤销 BthPort 配置"
        );
        assert!(
            preuninstall.contains("$EXEDIR != $INSTDIR"),
            "PREUNINSTALL 撤销 BthPort 配置必须只在真卸载时执行"
        );
        // 过渡清理：perMachine 切换后接管旧 perUser 安装（静默卸载 + 兜底清注册项）。
        let legacy = macro_body(INSTALLER_HOOKS, "SayAllRemoveLegacyPerUserInstall");
        for token in [
            "HKCU \"${UNINSTKEY}\"",
            "UninstallString",
            "ExecWait",
            "DeleteRegKey",
            // 旧目录里可能残留 frida/helper 载荷：删不掉时交给随包采集器登记重启删除。
            "--cleanup-helper",
            // 2026-12-13 现场：HKCU 卸载项缺失、只剩目录时也要清理，
            // 否则旧 exe 会被快捷方式启动并反复触发升级。
            "ReadEnvStr $R5 \"LOCALAPPDATA\"",
            "$R5\\${PRODUCTNAME}",
            "$R2\\${MAINBINARYNAME}.exe",
            // 清理结果必须留痕：一次日志拉取即可判断旧安装是否真的清干净了。
            "install-migration.log",
            "legacy_peruser=",
            // 旧 perUser 的自启动与快捷方式同样是死链，一并移除。
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run\" \"SayAll\"",
            "$SMPROGRAMS\\${PRODUCTNAME}",
        ] {
            assert!(legacy.contains(token), "旧版清理宏缺少 `{token}`");
        }
        assert!(
            postinstall.contains("!insertmacro SayAllRemoveLegacyPerUserInstall"),
            "POSTINSTALL 必须接管旧 perUser 安装的清理"
        );
        // 2026-12-13：服务部署后独立复查服务状态，并写用户可读状态文件
        // （客户现场 exit=1 时无法从安装日志判断服务是否存在）。
        for token in [
            "!insertmacro SayAllQueryPhoneServiceRunning \"SayAllService\"",
            "service state=$R8 running=$R7",
            "phone-service-status.txt",
            "setup=$R9",
        ] {
            assert!(ensure.contains(token), "服务部署宏缺少状态校验 `{token}`");
        }
        // 2026-12-22 现场：服务状态复查原先用裸 `cmd /c sc.exe ... | find "RUNNING"`，
        // `find` 走 PATH 查找。安装器继承的 PATH 里 Git/MSYS 的 find.exe 排在
        // System32 前面时，`find` 报错退出 1，正在运行的服务被写成 STOPPED，
        // 新版应用据此误报「上次安装没有完成」。复查必须全部走 `$SYSDIR`
        // 绝对路径，不依赖 PATH。
        let check = macro_body(INSTALLER_HOOKS, "SayAllQueryPhoneServiceRunning");
        for token in [
            "\"$SYSDIR\\cmd.exe\" /c",
            "\"$SYSDIR\\sc.exe\" query ${_service}",
            "\"$SYSDIR\\find.exe\" \"RUNNING\"",
            "StrCpy $R7 \"1\"",
            "StrCpy $R8 \"STOPPED\"",
            "StrCpy $R8 \"MISSING\"",
        ] {
            assert!(check.contains(token), "服务状态复查宏缺少 `{token}`");
        }
        assert!(
            !check.contains("sc.exe query SayAllService | find"),
            "服务状态复查不得用裸命令名依赖 PATH 解析"
        );
        assert!(
            ensure.contains("${ElseIf} $R7 != \"1\""),
            "服务部署宏必须在脚本成功但服务未运行时给出可见失败"
        );
    }

    /// 2026-12-14 现场：perUser→perMachine 升级走应用内更新（/P /UPDATE），
    /// 模板跳过快捷方式创建；旧卸载器又删掉旧快捷方式与开始菜单文件夹。
    /// 升级完成后桌面、开始菜单、搜索里都没有应用（应用列表仍在），用户
    /// 以为"应用把自己卸载了"。清理宏必须在旧安装被清理后重建入口，并在
    /// 更新且入口完全缺失时自愈开始菜单。
    #[test]
    fn installer_restores_entry_points_after_peruser_cleanup() {
        const INSTALLER_TEMPLATE: &str = include_str!("../windows/installer.nsi");
        let legacy = macro_body(INSTALLER_HOOKS, "SayAllRemoveLegacyPerUserInstall");
        for token in [
            "Call CreateOrUpdateStartMenuShortcut",
            "Call CreateOrUpdateDesktopShortcut",
            "StrCpy $UpdateMode 0",
            // $R0-$R3 会被快捷方式辅助宏占用，暂存/恢复必须走栈。
            "Push $UpdateMode",
            "Pop $UpdateMode",
            // 仅 perMachine 构建生效：currentUser 下 HKCU 卸载项是安装器自己。
            "!if \"${INSTALLMODE}\" == \"perMachine\"",
            "Rebuilt the app entry points after the per-user cleanup.",
            // 桌面快捷方式与自启动值按清理前状态恢复（有才建，新机器零动作）。
            "StrCpy $R6 1",
            "StrCpy $R7 1",
            "WriteRegStr HKCU \"Software\\Microsoft\\Windows\\CurrentVersion\\Run\" \"SayAll\"",
            // 更新且入口完全缺失时自愈开始菜单（2026-12-14 现场）。
            "Restored the missing Start Menu shortcut after the update.",
        ] {
            assert!(legacy.contains(token), "旧版清理宏缺少入口恢复 `{token}`");
        }
        // 入口重建只允许出现在应用内更新（/UPDATE）路径：交互/静默安装由模板
        // 自己创建入口，无条件重建会产生双份入口，卸载时用户作用域那份会残留。
        let update_gate = legacy
            .find("${AndIf} $UpdateMode = 1")
            .expect("入口重建必须以更新模式为前置门控");
        let rebuild_call = legacy
            .find("Call CreateOrUpdateStartMenuShortcut")
            .expect("清理后必须重建开始菜单入口");
        assert!(
            update_gate < rebuild_call,
            "更新模式门控必须位于入口重建调用之前"
        );
        let remove_shortcuts = legacy
            .find("RMDir /r \"$SMPROGRAMS")
            .expect("必须先清理旧快捷方式");
        let rebuild = legacy
            .find("Call CreateOrUpdateStartMenuShortcut")
            .expect("清理后必须重建开始菜单入口");
        assert!(
            rebuild > remove_shortcuts,
            "入口重建必须发生在旧快捷方式清理之后"
        );
        // 模板防御：被动/静默维护页不允许走"先卸载再安装"。
        let leave = INSTALLER_TEMPLATE
            .find("Function PageLeaveReinstall")
            .expect("模板缺少 PageLeaveReinstall");
        let tail = &INSTALLER_TEMPLATE[leave..];
        let update_guard = tail
            .find("${If} $UpdateMode = 1")
            .expect("更新模式短路缺失");
        let passive_guard = tail
            .find("${If} $PassiveMode = 1")
            .expect("被动模式防御缺失");
        assert!(
            passive_guard > update_guard,
            "被动模式防御必须放在更新模式短路之后、维护选择分支之前"
        );
    }

    /// 2026-12-13 客户现场：`--install-driver` 以 CLR `Fatal error.` 崩溃时，
    /// 安装器的 nsExec 只留了首行（约 1 KB 截断），堆栈全丢。部署脚本必须自己
    /// 落盘完整输出与失败步骤，下一次现场才能直接定位。
    #[test]
    fn install_service_script_persists_full_driver_failure_details() {
        const INSTALL_SERVICE: &str =
            include_str!("../../tools/phone-hid-broker-service/install-service.ps1");
        for token in [
            "install-service.log",
            "driver-install.out.txt",
            "driver-install.err.txt",
            "RedirectStandardOutput",
            "RedirectStandardError",
            "driver_stderr=",
            "driver_ensure attempt=",
            "result=failed step=",
        ] {
            assert!(
                INSTALL_SERVICE.contains(token),
                "服务部署脚本缺少失败取证 `{token}`"
            );
        }
        // PS5.1 会把无 BOM 脚本按 ANSI 解码：脚本必须保持纯 ASCII。
        assert!(
            INSTALL_SERVICE.is_ascii(),
            "install-service.ps1 必须保持 ASCII（PS5.1 编码陷阱）"
        );
    }

    /// 2026-12-19 现场：broker 秒崩时旧脚本等满 20 秒报泛化超时并回滚成
    /// MISSING；升级后必须秒级识别 `broker=stopped` 并在同次安装内重试一次。
    #[test]
    fn install_service_fails_fast_on_broker_crash_and_retries_once() {
        const INSTALL_SERVICE: &str =
            include_str!("../../tools/phone-hid-broker-service/install-service.ps1");
        for token in [
            "Start-SayAllServiceWithRetry",
            "(?m)^broker=stopped",
            "Executor service stopped during startup: ",
            "Status -eq \"StopPending\"",
            "service_start attempt=",
            "retry cleanup failed",
        ] {
            assert!(
                INSTALL_SERVICE.contains(token),
                "服务部署脚本缺少快速失败/重试契约 `{token}`"
            );
        }
    }

    /// 2026-12-13 客户现场：.NET 10 的 apphost 默认带 CET 标记，Windows 10
    /// 的 CET 支持不完整，运行时启动即 fail-fast（0x80131506,
    /// "Your Windows doesn't fully support CET"）。两个随包 .NET 程序必须按
    /// 官方方式（dotnet/docs#42600）关闭 CETCompat，否则老系统上服务装不上。
    /// 回归判据：工程里必须写死该开关；产物层面的 `extended DLL characteristics`
    /// 由出包流程保证（见 Bugs/2026-12-13-phone-voice-service-deploy-failure.md）。
    #[test]
    fn phone_service_binaries_opt_out_of_cet_for_windows_10() {
        for (name, source) in [
            (
                "PhoneHidBroker.csproj",
                include_str!("../../tools/phone-hid-broker/PhoneHidBroker.csproj"),
            ),
            (
                "phone-hid-broker-service.csproj",
                include_str!(
                    "../../tools/phone-hid-broker-service/phone-hid-broker-service.csproj"
                ),
            ),
        ] {
            assert!(
                source.contains("<CETCompat>false</CETCompat>"),
                "{name} 必须关闭 CETCompat，否则 Windows 10 上 apphost 启动即崩"
            );
        }
    }

    /// 2026-12-14：服务目录跟随安装目录。默认安装位置保持历史路径
    /// "<Program Files>\SayAllService"（老用户升级零变化）；自选目录时服务部署到
    /// "$INSTDIR\service"，由部署脚本收紧 ACL 并迁移旧服务；迁移失败必须回退旧
    /// 服务（fail-open），不允许把语音/按键留在不可用状态。
    #[test]
    fn install_service_follows_the_app_directory_with_fail_open_migration() {
        const TEMPLATE: &str = include_str!("../windows/installer.nsi");
        const INSTALL_SERVICE: &str =
            include_str!("../../tools/phone-hid-broker-service/install-service.ps1");
        // 目录页校验接线：自选目录必须是本地固定磁盘（服务要在开机时可用）。
        assert!(
            TEMPLATE.contains("MUI_PAGE_CUSTOMFUNCTION_LEAVE SayAllDirectoryPageLeave"),
            "目录选择页必须接上本地固定磁盘校验"
        );
        assert!(
            TEMPLATE.contains("Function SayAllDirectoryPageLeave")
                && TEMPLATE.contains("!insertmacro SayAllValidateInstallDir"),
            "目录页校验函数必须展开 SayAllValidateInstallDir"
        );
        let validate = macro_body(INSTALLER_HOOKS, "SayAllValidateInstallDir");
        for token in [
            "GetDriveTypeW",
            "SAYALL_INSTALL_DIR_FIXED_DRIVE_ONLY",
            "Abort",
        ] {
            assert!(validate.contains(token), "目录页校验宏缺少 `{token}`");
        }
        for lang in ["2052", "1033"] {
            assert!(
                INSTALLER_HOOKS.contains(&format!(
                    "LangString SAYALL_INSTALL_DIR_FIXED_DRIVE_ONLY {lang}"
                )),
                "自选目录校验提示缺少语言 {lang}"
            );
        }
        // 默认位置必须保持历史路径：老用户升级时服务不发生迁移。
        // 参数名必须是 ServiceDir：InstallDir 与脚本内 $installDir 大小写不敏感
        // 重名，会被默认赋值覆盖（2026-12-14 真机矩阵发现的回归）。
        for token in [
            "[string]$ServiceDir",
            "default_install_dir=",
            "Join-Path $programFilesRoot \"SayAllService\"",
            "Protect-ServiceDirectory",
            "SetAccessRuleProtection",
            "Initialize-ServiceDirectory",
            "[IO.DriveType]::Fixed",
            "fixed local drive",
            "service directory moved; migrating from",
            "Remove-PreviousServiceDirectory",
            "old service directory restored as the active service",
            "previous_state_restored=true",
            "fail-open rollback",
            "TestForceActivationFailure",
        ] {
            assert!(
                INSTALL_SERVICE.contains(token),
                "服务部署脚本缺少目录迁移/保护实现 `{token}`"
            );
        }
        // PS5.1 会把无 BOM 脚本按 ANSI 解码：脚本必须保持纯 ASCII。
        assert!(
            INSTALL_SERVICE.is_ascii(),
            "install-service.ps1 必须保持 ASCII（PS5.1 编码陷阱）"
        );
        // 回归锁：参数名若改回 InstallDir，会再次与内部 $installDir 冲突。
        assert!(
            !INSTALL_SERVICE.contains("[string]$InstallDir")
                && !macro_body(INSTALLER_HOOKS, "SayAllEnsurePhoneService").contains("-InstallDir"),
            "服务目录参数不得命名 InstallDir（PS 变量大小写不敏感）"
        );
    }

    /// 2026-10-08 产品决定（用户明确）：**卸载不再弹窗**——删不掉的东西登记到
    /// 重启后自动删除。2026-12-10：退役 Helper 的清理统一走
    /// SayAllRemoveLegacyHelper（含采集器兜底），不再有 runas 拉起旧助手的路径。
    #[test]
    fn uninstall_never_shows_a_cleanup_message_box() {
        let uninstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL");
        assert!(
            !uninstall.contains("MessageBox"),
            "卸载路径不允许出现 MessageBox（2026-10-08：不把「断开遥控器」推给用户，也不弹窗）"
        );
        assert!(
            uninstall.contains("!insertmacro SayAllRemoveLegacyHelper uninstall"),
            "卸载必须走统一的旧 Helper 清理宏"
        );
        assert!(
            !INSTALLER_HOOKS.contains("--uninstall-cleanup"),
            "退役的提权助手清理通道（runas helper --uninstall-cleanup）不得留在安装器里"
        );
        let helper = macro_body(INSTALLER_HOOKS, "SayAllRemoveLegacyHelper");
        assert!(
            helper.contains("--cleanup-helper"),
            "运行目录删不掉时必须由随包采集器改名 + 登记重启删除"
        );
        for signal in [
            "rc003-uninstall-cleanup",
            "rc003-upgrade-cleanup",
            "rc003-uninstall-pending",
        ] {
            assert!(
                helper.contains(signal),
                "退役流程的一次性信号 `{signal}` 必须被清理"
            );
        }
    }

    /// 安装器宽限必须**明显大于**应用自己的收尾预算，否则应用会在清理完成前被强杀，
    /// 又回到"留下孤立 GATT 会话"的老路。
    #[test]
    fn installer_grace_window_exceeds_the_app_shutdown_budget() {
        let settle = define_number(INSTALLER_HOOKS, "SAYALL_GRACEFUL_EXIT_SETTLE_MS");
        let max_wait = define_number(INSTALLER_HOOKS, "SAYALL_GRACEFUL_EXIT_MAX_WAIT_MS");
        let app_budget = GRACEFUL_EXIT_TIMEOUT.as_millis() as u64;
        assert!(
            settle >= 1_000,
            "安装器在请求退出后必须先给应用一段固定的清理时间，当前 {settle}ms"
        );
        assert!(
            settle + max_wait >= app_budget + 2_000,
            "安装器宽限 {}ms 必须比应用收尾预算 {}ms 多留至少 2s 余量",
            settle + max_wait,
            app_budget
        );
    }

    /// 三键默认开启（2026-12-05 产品决定）：安装授权内直接写 BthPort 敏感日志
    /// 配置（与 `bthport_etw::read_registry_state` 的三项逐字一致），卸载撤销。
    #[test]
    fn installer_applies_bthport_config_for_default_on_three_keys() {
        let post = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_POSTINSTALL");
        for (name, value) in [
            ("EtwLogSensitiveData", 1),
            ("MaxEtwBytes", 1024),
            ("EtwDropLargeEvents", 0),
        ] {
            let line = format!(
                r#"WriteRegDWORD HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "{name}" {value}"#
            );
            assert!(
                post.contains(&line),
                "POSTINSTALL 必须写入 BthPort 配置 {name}（三键默认开启）"
            );
        }
        // 重启标记必须覆盖三项：只查 EtwLogSensitiveData 会漏掉另外两项被清理、
        // 但蓝牙栈仍需重启才能读到新值的情况（2026-12-10 审计）。
        for (register, name) in [
            ("$R9", "EtwLogSensitiveData"),
            ("$R6", "MaxEtwBytes"),
            ("$R5", "EtwDropLargeEvents"),
        ] {
            let line = format!(
                r#"ReadRegDWORD {register} HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "{name}""#
            );
            assert!(
                post.contains(&line),
                "POSTINSTALL 必须读取 BthPort 配置 {name} 判断是否需要重启标记"
            );
        }
        assert!(
            post.contains("${OrIf} $R6 < 1024") && post.contains("${OrIf} $R5 != 0"),
            "重启标记必须在 MaxEtwBytes/EtwDropLargeEvents 不满足时也落下"
        );
        assert!(
            post.contains(r#"${OrIf} $R6 == """#) && post.contains(r#"${OrIf} $R5 == """#),
            "重启标记必须把缺失（空值）按“配置不全”处理"
        );
        assert!(
            post.contains("StrCpy $R9 -1")
                && post.contains("StrCpy $R6 -1")
                && post.contains("StrCpy $R5 -1"),
            "读取前必须把三项归为 -1，缺失值才按“配置不全”落重启标记"
        );
        assert!(
            post.contains("这一次重启也会让遥控器按键一并生效"),
            "VB-CABLE 安装提示必须说明同一次重启会覆盖遥控器按键"
        );
        let uninstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL");
        for name in ["EtwLogSensitiveData", "MaxEtwBytes", "EtwDropLargeEvents"] {
            let line = format!(
                r#"DeleteRegValue HKLM "SYSTEM\CurrentControlSet\Services\BthPort\Parameters" "{name}""#
            );
            assert!(
                uninstall.contains(&line),
                "PREUNINSTALL 必须撤销 BthPort 配置 {name}"
            );
        }
    }

    /// `FindProcessCurrentUser` 只按**进程名**匹配：传全路径时它永远返回 1
    /// （"没有在跑"），整段等待逻辑会被静默跳过，直接落到 Tauri 的强杀弹窗。
    /// 2026-09-16 探针实测（artifacts/nsis-probe/sayall-findproc-probe2-result.txt）：
    /// 裸名 `sayall.exe` → 0（在跑），全路径 `C:\...\sayall.exe` → 1（不在跑）。
    #[test]
    fn installer_hook_looks_up_processes_by_bare_name() {
        let request = macro_body(INSTALLER_HOOKS, "SayAllRequestGracefulExit");
        assert!(
            request.contains("FindProcessCurrentUser \"${MAINBINARYNAME}.exe\""),
            "必须传裸进程名，与 Tauri 自己的 CheckIfAppIsRunning 一致"
        );
        assert!(
            !request.contains("FindProcessCurrentUser \"$INSTDIR"),
            "不得给 FindProcessCurrentUser 传全路径：实测它不按路径匹配，会导致等待逻辑被跳过"
        );
    }

    /// `System::Call` 的输出寄存器**大小写敏感**：`.R8` 写 `$R8`，`.r8` 写 `$8`。
    /// 旧实现用 `.r8` 却判断 `$R8`（永远是空值，而空值 `!= 0` 在 NSIS 里为真），
    /// 于是"事件存在"分支恒真，旧版检测从来没生效过。
    /// 2026-09-16 探针实测（artifacts/nsis-probe/sayall-probe3-result.txt）：
    /// `.R8` 成功 → `916`，事件不存在 → `0`；`.r8` 写进的是 `$8`。
    #[test]
    fn installer_hook_reads_the_register_it_writes() {
        let request = macro_body(INSTALLER_HOOKS, "SayAllRequestGracefulExit");
        assert!(
            request.contains("p .R8"),
            "OpenEventW 的输出必须写 `$R8`（`.R8`）；写成 `.r8` 会落到 `$8`"
        );
        assert!(
            !request.contains("p .r8"),
            "`.r8` 写的是 `$8`，与后续判断的 `$R8` 不是同一个变量"
        );
        assert!(
            request.contains("SetEvent(p R8)"),
            "SetEvent 必须读回同一个寄存器"
        );
    }

    /// 等待必须**轮询到进程真的消失**，而不是睡一个固定时长：应用侧 BLE 收尾预算
    /// 是 5s，睡固定时长必然提前落到 Tauri 的强杀弹窗。
    #[test]
    fn installer_hook_polls_until_the_process_is_gone() {
        let request = macro_body(INSTALLER_HOOKS, "SayAllRequestGracefulExit");
        let lookups = request.matches("FindProcessCurrentUser").count();
        assert!(
            lookups >= 2,
            "必须先查一次再轮询到退出，当前只有 {lookups} 次进程查询"
        );
        assert!(request.contains("sayall_wait_"), "必须有轮询等待循环");
        // 标签后缀由调用方传入：`${__LINE__}` 在卸载段会展开成复合 token。
        for call in [
            "SayAllRequestGracefulExit install",
            "SayAllRequestGracefulExit uninstall",
        ] {
            assert!(
                INSTALLER_HOOKS.contains(call),
                "调用必须带唯一标签后缀，缺少 `{call}`"
            );
        }
    }

    /// 安装器钩子**不得**自己引入强杀应用。Tauri 模板在钩子之后跑
    /// `CheckIfAppIsRunning`；只要应用已退出，那一步自然落空。
    ///
    /// 两处允许的例外（都必须**只存在于各自宏内**，宏外任何强杀仍失败）：
    /// * `SayAllStopMcp`：已下线的 MCP 提示服务（墓碑，只通过 stdio 返回删除配置提示），
    ///   不持有 BLE/音频/按键会话；
    /// * `SayAllRemoveLegacyHelper`：退役的 Frida Helper（2026-12-10）。它不持有
    ///   BLE 会话（会话在主程序），且旧版本可能不认停用信号、锁住旧载荷导致升级
    ///   失败；安装器已提权，强停我们自己的退役组件是安全且有界的。
    #[test]
    fn installer_hook_never_force_kills_the_app() {
        let mcp_stop = strip_comments(&macro_body(INSTALLER_HOOKS, "SayAllStopMcp"));
        let legacy_stop = strip_comments(&macro_body(INSTALLER_HOOKS, "SayAllStopLegacyHelper"));
        let legacy_helper =
            strip_comments(&macro_body(INSTALLER_HOOKS, "SayAllRemoveLegacyHelper"));
        let code = strip_comments(INSTALLER_HOOKS)
            .replace(&mcp_stop, "")
            .replace(&legacy_stop, "")
            .replace(&legacy_helper, "")
            .to_ascii_lowercase();
        for token in [
            "killprocess",
            "terminateprocess",
            "taskkill",
            "stop-process",
        ] {
            assert!(
                !code.contains(token),
                "安装器钩子在 MCP/退役 Helper 宏之外出现强杀 `{token}`：强杀主程序会留下未关闭的 GATT 会话并楔死系统蓝牙栈"
            );
        }
    }
}

#[cfg(test)]
mod webview_failure_tests {
    use super::*;
    #[test]
    fn webview_failure_reloads_only_renderer_once_and_never_reopens_during_close() {
        let mut state = WebviewFailureState::default();
        assert_eq!(state.failed(1, false), WebviewFailureAction::Reload);
        assert_eq!(state.failed(1, false), WebviewFailureAction::Notify);
        assert_eq!(state.failed(1, false), WebviewFailureAction::Ignore);
        assert_eq!(
            WebviewFailureState::default().failed(0, false),
            WebviewFailureAction::Notify
        );
        assert_eq!(
            WebviewFailureState::default().failed(1, true),
            WebviewFailureAction::Ignore
        );
        assert_eq!(
            WebviewFailureState::default().failed(3, false),
            WebviewFailureAction::Ignore
        );
    }

    #[test]
    fn unknown_webview_failure_does_not_consume_recovery_budget() {
        let mut state = WebviewFailureState::default();
        assert_eq!(state.failed(-1, false), WebviewFailureAction::Ignore);
        assert_eq!(state.failed(99, false), WebviewFailureAction::Ignore);
        assert_eq!(state.failed(1, false), WebviewFailureAction::Reload);
    }

    #[test]
    fn closing_webview_failure_does_not_schedule_recovery_or_notification() {
        let mut state = WebviewFailureState::default();
        for kind in [0, 1, 2] {
            assert_eq!(state.failed(kind, true), WebviewFailureAction::Ignore);
        }
        assert_eq!(state.failed(1, false), WebviewFailureAction::Reload);
    }
    #[test]
    fn terminal_webview_failure_stays_terminal_even_if_renderer_exits_later() {
        for first_kind in [0, 2] {
            let mut state = WebviewFailureState::default();
            assert_eq!(
                state.failed(first_kind, false),
                WebviewFailureAction::Notify
            );
            assert_eq!(
                state.failed(1, false),
                WebviewFailureAction::Ignore,
                "browser exit or unresponsive state must prevent a later reload"
            );
            assert_eq!(
                state.failed(first_kind, false),
                WebviewFailureAction::Ignore
            );
        }
    }
}

#[cfg(test)]
mod ui_hint_tests {
    use super::*;

    #[test]
    fn ui_hint_is_written_only_when_the_page_never_reports_after_the_failure() {
        assert_eq!(ui_hint_decision(1_000, 1_000, false), UiHintDecision::Show);
        assert_eq!(
            ui_hint_decision(1_000, 1_001, false),
            UiHintDecision::SkipPageAlive,
            "故障后排定、宽限期内页面报到过 => 界面已恢复，不写提示"
        );
        assert_eq!(
            ui_hint_decision(0, 5, false),
            UiHintDecision::SkipPageAlive,
            "进程内已有过报到即视为界面正常"
        );
    }

    #[test]
    fn ui_hint_is_never_written_while_the_app_is_shutting_down() {
        assert_eq!(
            ui_hint_decision(1_000, 1_000, true),
            UiHintDecision::SkipExiting
        );
        assert_eq!(
            ui_hint_decision(1_000, 1_500, true),
            UiHintDecision::SkipPageAlive,
            "两个理由同时成立时先记页面活着，日志才能解释为什么没写"
        );
    }

    #[test]
    fn ui_hint_state_schedules_once_shows_once_and_restores_once() {
        let mut state = WebviewUiHintState::default();
        assert!(state.schedule());
        assert!(!state.schedule(), "重复排定必须被忽略");
        assert!(state.mark_showing("无线麦 SayAll".to_owned()));
        assert!(
            !state.mark_showing("无线麦 SayAll".to_owned()),
            "已在显示时不重复写"
        );
        assert!(!state.schedule(), "已在显示时不再排定");
        assert_eq!(state.take_for_restore().as_deref(), Some("无线麦 SayAll"));
        assert_eq!(state.take_for_restore(), None, "恢复只发生一次");
        assert!(state.schedule(), "收起后可以再次排定");
    }

    #[test]
    fn ui_hint_state_cancels_a_pending_schedule_without_touching_the_title() {
        let mut state = WebviewUiHintState::default();
        assert!(state.schedule());
        assert_eq!(state.take_for_restore(), None, "还没写入时没有标题要恢复");
        assert!(state.schedule(), "取消后可以重新排定");
    }

    #[test]
    fn terminal_reason_distinguishes_the_failure_kinds() {
        assert_eq!(terminal_reason(0), "browser_process_exited");
        assert_eq!(terminal_reason(1), "renderer_exited_after_reload");
        assert_eq!(terminal_reason(2), "renderer_unresponsive");
        assert_eq!(terminal_reason(-1), "other");
        assert_eq!(terminal_reason(9), "other");
    }

    #[cfg(windows)]
    #[test]
    fn ui_hint_copy_follows_the_product_naming_rules() {
        assert_eq!(
            WEBVIEW_UNAVAILABLE_TITLE,
            "无线麦 SayAll 界面未能正常显示，请从托盘退出后重开"
        );
        for banned in ["注入", "进程", "重载", "钩子", "提权", "端口"] {
            assert!(
                !WEBVIEW_UNAVAILABLE_TITLE.contains(banned),
                "用户可见文案不得含内部术语：{banned}"
            );
        }
        assert!(
            WEBVIEW_UNAVAILABLE_TITLE.contains("无线麦 SayAll"),
            "产品名必须用名称表写法（含空格）"
        );
    }

    #[cfg(windows)]
    #[test]
    fn system_ui_language_maps_to_supported_app_languages() {
        assert_eq!(
            app_language_from_ui_language(0x0804),
            AppLanguage::SimplifiedChinese
        );
        assert_eq!(app_language_from_ui_language(0x0409), AppLanguage::English);
        assert_eq!(app_language_from_ui_language(0x0411), AppLanguage::English);
    }

    #[test]
    fn shortcut_capture_finish_claim_rejects_stale_generation() {
        let base = SHORTCUT_CAPTURE_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        assert!(claim_shortcut_capture_finish(Some(base)));
        assert!(!claim_shortcut_capture_finish(Some(base)));
        assert!(claim_shortcut_capture_finish(None));
    }

    #[test]
    fn main_window_lookup_never_uses_the_webview_window_api() {
        let api = concat!("get_webview_window", "(");
        for (path, source) in [
            ("lib.rs", include_str!("lib.rs")),
            ("app_icon.rs", include_str!("app_icon.rs")),
        ] {
            assert!(
                !source.contains(api),
                "{path} 用 webview 窗口 API 查窗口：主窗口一旦挂上子 WebView 即恒为 None，\
                 请改用 main_window(app) / main_webview(app)"
            );
        }
    }

    /// 主窗口若带 `WS_EX_TOPMOST`，Alt+Tab 切走后会把目标应用压在下面
    /// （2026-11-19 反馈：上一个应用是无线麦时“点两下卡死”）。
    ///
    /// 启动时与主窗口失焦时必须主动撤顶；这里用源码契约锁住两个入口，
    /// 防止后续重构只保留“打开应用”前的那次调用。
    #[test]
    fn stale_topmost_is_dropped_at_startup_and_on_main_focus_loss() {
        let source = include_str!("lib.rs");

        let focus_start = source
            .find("WindowEvent::Focused(false)")
            .expect("Focused(false) 分支必须存在");
        let focus_end = source[focus_start..]
            .find("WindowEvent::Resized")
            .map(|offset| focus_start + offset)
            .expect("Focused(false) 分支后必须有 Resized 分支");
        assert!(
            source[focus_start..focus_end].contains("request_self_drop_topmost()"),
            "主窗口失焦时必须撤掉自身置顶位，否则 Alt+Tab 切走后目标应用会被压在下面"
        );

        let setup_start = source
            .find("set_self_drop_topmost")
            .expect("启动时必须注册撤顶回调");
        let setup_end = source[setup_start..]
            .find("app_lifecycle event=tauri_setup")
            .map(|offset| setup_start + offset)
            .expect("注册撤顶回调后必须有 setup 完成日志");
        assert!(
            source[setup_start..setup_end].contains("request_self_drop_topmost()"),
            "启动时必须主动撤掉历史遗留的置顶位"
        );
    }

    /// 按键映射「打开无线麦」（如主页键 → 预设 `sayall`）走 `app_launcher` 的
    /// Win32 `ShowWindow`，不经过 `show_main_window`。启动时注册的自身显示同步
    /// 回调必须同时恢复隐藏期间挂起的 WebView，否则窗口已经显示、页面却停在
    /// 白屏（2026-12-11 现场：托盘隐藏后经按键打开，窗口显示 8 秒内 `suspend`
    /// 仍报 already_suspended，且没有任何 resume 日志）。
    #[test]
    fn self_show_sync_resumes_webviews_suspended_in_tray() {
        let source = include_str!("lib.rs");
        let start = source
            .find("set_self_show_sync")
            .expect("启动时必须注册自身窗口显示同步回调");
        let end = source[start..]
            .find("set_self_drop_topmost")
            .map(|offset| start + offset)
            .expect("注册自身显示同步回调后必须有撤顶回调");
        assert!(
            source[start..end].contains("resume_webviews_after_show"),
            "自身窗口经 app_launcher ShowWindow 显示后必须恢复挂起的 WebView，\
             否则托盘隐藏再经按键打开会白屏"
        );
    }

    /// 启动时页面可能在窗口显示前加载完成，`on_page_load(Finished)` 会按
    /// `loaded_hidden` 挂起主 WebView；启动显示路径随后只调用了 `window.show()`，
    /// 漏掉恢复会偶发启动即白屏（2026-12-24 现场：页面 30.674 完成，suspend
    /// 30.740 提交、窗口 30.887 显示，挂起 31.103 完成且全程没有 resume）。
    #[test]
    fn startup_show_resumes_webview_suspended_before_window_visible() {
        let source = include_str!("lib.rs");
        let start = source
            .find("let show_result = window.show();")
            .expect("启动显示分支必须调用 window.show()");
        let end = source[start..]
            .find("let hide_result = window.hide();")
            .map(|offset| start + offset)
            .expect("启动显示分支后必须有隐藏分支");
        let branch = &source[start..end];
        assert!(
            branch.contains("resume_webviews_after_show") && branch.contains("startup_show"),
            "启动显示窗口后必须恢复可能已按 loaded_hidden 挂起的主 WebView，否则启动会白屏"
        );
    }

    /// 与 Mac 一致：窗口回焦/应用激活不刷新会员。Mac 由
    /// MembershipRefreshRoutingTests 锁住同一路由；会员刷新只在启动到期维护、
    /// 休眠唤醒、网络恢复、进入会员页、支付成功后的跟进和用户手动刷新时发生。
    #[test]
    fn window_focus_does_not_refresh_membership() {
        let source = include_str!("lib.rs");
        let focus_start = source
            .find("WindowEvent::Focused(true)")
            .expect("Focused(true) 分支必须存在");
        let focus_end = source[focus_start..]
            .find("WindowEvent::Focused(false)")
            .map(|offset| focus_start + offset)
            .expect("Focused(true) 分支后必须有 Focused(false) 分支");
        let branch = &source[focus_start..focus_end];
        assert!(
            !branch.contains("on_foreground")
                && !branch.contains("refresh_membership")
                && !branch.contains("membership.refresh"),
            "窗口回焦不得触发任何会员刷新"
        );
        // 组装搜索串，避免测试源码本身命中 include_str! 的文本。
        let retired_call = ["state.membership.", "on_foreground()"].concat();
        assert!(
            !source.contains(&retired_call),
            "宿主不再在窗口事件里触发会员刷新"
        );
    }
}

#[cfg(test)]
mod script_authorization_tests {
    use super::{script_authorization_snapshot_for, MacroDefinition};
    use sayall_core::macros::{MacroAction, MacroParameters, MacroStep};

    fn definition(steps: Vec<MacroStep>) -> MacroDefinition {
        MacroDefinition {
            schema_version: sayall_core::MACRO_SCHEMA_VERSION.to_owned(),
            macro_id: "macro.script01".to_owned(),
            version: "1.0.0".to_owned(),
            name: "脚本测试".to_owned(),
            summary: None,
            steps,
            repeat_count: 1,
        }
    }

    fn script_step(step_id: &str, source: &str) -> MacroStep {
        MacroStep {
            step_id: step_id.to_owned(),
            action: MacroAction::RunPowerShellScript,
            timeout_ms: None,
            parameters: MacroParameters {
                script_source: Some(source.to_owned()),
                script_interpreter: Some("powershell".to_owned()),
                ..MacroParameters::default()
            },
        }
    }

    #[test]
    fn snapshot_reports_each_script_step_and_tracks_authorization() {
        let authorization = sayall_core::ScriptAuthorization::in_memory();
        let mut def = definition(vec![
            script_step("step.01", "Write-Output ok"),
            MacroStep {
                step_id: "step.02".to_owned(),
                action: MacroAction::RunBatchScript,
                timeout_ms: None,
                parameters: MacroParameters {
                    script_source: Some(String::new()),
                    script_interpreter: Some("cmd".to_owned()),
                    ..MacroParameters::default()
                },
            },
            MacroStep {
                step_id: "step.03".to_owned(),
                action: MacroAction::OpenUrl,
                timeout_ms: None,
                parameters: MacroParameters {
                    url: Some("https://example.com".to_owned()),
                    ..MacroParameters::default()
                },
            },
        ]);

        let snapshot = script_authorization_snapshot_for(Some(&authorization), Some(&def));
        assert!(!snapshot.enabled);
        assert_eq!(snapshot.steps.len(), 2);
        assert_eq!(snapshot.steps[0].step_id, "step.01");
        assert!(snapshot.steps[0].requires_authorization);
        assert!(!snapshot.steps[0].authorized);
        // 空源码步骤不算「需要授权」。
        assert!(!snapshot.steps[1].requires_authorization);
        assert!(!snapshot.steps[1].authorized);

        authorization.set_enabled(true).unwrap();
        authorization.authorize(&def.steps[0]).unwrap();
        let snapshot = script_authorization_snapshot_for(Some(&authorization), Some(&def));
        assert!(snapshot.enabled);
        assert!(snapshot.steps[0].authorized);
        assert!(!snapshot.steps[1].authorized);

        // 修改源码（重新生成步骤）后授权立即失效。
        def.steps[0].parameters.script_source = Some("Write-Output changed".to_owned());
        let snapshot = script_authorization_snapshot_for(Some(&authorization), Some(&def));
        assert!(!snapshot.steps[0].authorized);
    }
}
