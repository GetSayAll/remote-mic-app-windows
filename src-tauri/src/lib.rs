use base64::Engine as _;
use sayall_core::{MacroDefinition, MacroLibraryDocument};
use sayall_windows::button_mapping::{ButtonEdgeCallback, ButtonGestureCallback};
use sayall_windows::raw_input::{RawInputSnapshot, RemoteButton};
use sayall_windows::rc003_bridge::{BridgePhase, BridgeSnapshot};
use sayall_windows::send_input::{
    ButtonAction, ButtonMappings, ButtonTrigger, KeyChord, SendInputSnapshot,
};
use sayall_windows::{
    AudioEndpoint, AudioSnapshot, ConnectionSnapshot, ImeStatus, PairedRemote, PlatformSnapshot,
    WindowsPlatform,
};
use serde::{Deserialize, Serialize};
use settings::SettingsStore;
#[cfg(windows)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::OnceLock;
use std::sync::{Arc, RwLock};
use tauri::{Emitter, Manager};

mod accent;
mod agent_access;
mod app_icon;
mod button_profiles;
mod common_phrase_panel;
mod diagnostics;
mod launch_state;
mod membership;
mod onboarding;
mod personalized_configuration;
mod platform;
mod rc003_task;
mod recommendations;
mod remote;
mod settings;
mod shortcut_icons;
mod startup;
mod transcripts;
mod updater;
mod usage;
mod webview_memory;

use diagnostics::DiagnosticReport;
use membership::{
    EmailCodeDelivery, MembershipAlipayPurchase, MembershipCatalog, MembershipPaymentHandoff,
    MembershipPurchase, MembershipRuntime, MembershipSnapshot,
};
use platform::PlatformRuntime;
use recommendations::{
    go_back_recommendations, hide_recommendations, open_recommendations_website,
    retry_recommendations, show_recommendations, update_recommendations_accent,
};
use sayall_core::{AppIconIdentifier, AppLanguage, ThemePreference, VoiceInputTool};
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

    // 比 SM_SHUTTINGDOWN 更早的关机信号：helper 常驻对账在关机开始时可能
    // 仍会醒来，先置标志让 run_schtasks() 拒绝拉起 schtasks.exe。
    // 必须继续走 DefSubclassProc：不改变窗口对系统关机询问的应答。
    if message == WM_QUERYENDSESSION {
        crate::rc003_task::note_query_end_session();
        sayall_windows::gatt_note(
            "app_exit session_end phase=observed reason=query_end_session".to_owned(),
        );
    } else if message == WM_ENDSESSION {
        if wparam.0 == 0 {
            // 关机被其他应用取消：清除标志，恢复常驻对账。
            crate::rc003_task::clear_query_end_session();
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
    phone_doubao_broker_ready: bool,
}

struct AppState {
    platform: Arc<dyn PlatformRuntime>,
    settings: SettingsStore,
    /// 本机使用统计的批量落盘器（个人中心）。
    usage: Arc<UsageSync>,
    /// 「全按键支持」实际生效状态（2026-10-13）：常驻对账线程发布，界面只读。
    capture_health: Arc<std::sync::atomic::AtomicU8>,
    /// 「开着但没生效」的用户可见原因（2026-10-27，issue #291）：界面据此选文案。
    capture_unavailable: Arc<std::sync::atomic::AtomicU8>,
    /// 会员组件（2026-10-15）：公开构建是空实现，私有构建注入真实运行时。
    membership: Arc<dyn MembershipRuntime>,
    /// 移动端连接（iOS / 微信小程序）：公开构建返回 unavailable，私有构建注入。
    phone_remote: Arc<dyn remote::PhoneRemoteRuntime>,
    /// 启动对账**主动关掉**开关的原因（2026-10-15，issue #264 附加观察甲）：只用于
    /// 界面说明与诊断块，判据只此一处（见 `CaptureRevoke`）。
    capture_revoked: Arc<std::sync::atomic::AtomicU8>,
    /// check_app_update 暂存的待安装更新（install_app_update 取走）。
    /// tauri_plugin_updater::Update 未实现 Debug，用手写 impl 只呈现存在性。
    pending_update: std::sync::Mutex<Option<tauri_plugin_updater::Update>>,
    /// 本次启动前刚完成更新时的版本号；前端取走一次后清空（对齐 Mac
    /// `showUpdateCompletedAlert`：只在更新后的第一次启动提示）。
    update_completed_version: std::sync::Mutex<Option<String>>,
    /// 回眸本地归档（`%LOCALAPPDATA%\SayAll\transcripts\v1`）。
    transcripts: Arc<transcripts::TranscriptStore>,
    /// 回眸「本地 Agent 访问」的授权状态（`%LOCALAPPDATA%\SayAll\mcp\v1`）。
    agent_access: Arc<agent_access::AgentAccessStore>,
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
                "capture_health",
                &CaptureHealth::current(&self.capture_health).as_str(),
            )
            .field(
                "capture_unavailable",
                &CaptureUnavailable::current(&self.capture_unavailable).as_str(),
            )
            .field(
                "capture_revoked",
                &CaptureRevoke::current(&self.capture_revoked).as_str(),
            )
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
        "agreement" => "https://getsayall.com/terms/",
        "privacy" => "https://getsayall.com/privacy/",
        "refund" => "https://getsayall.com/refund/",
        // 大版本说明有独立页面（与 Mac 的「大版本说明」同源）。
        "version" => "https://getsayall.com/plus-version/",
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

#[tauri::command]
fn get_runtime_snapshot(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> RuntimeSnapshot {
    // 前端每秒轮询一次：这是"页面还活着"的唯一权威信号，
    // 也是界面提示（窗口标题）写出与恢复的判据。
    #[cfg(windows)]
    note_frontend_signal(&app);
    RuntimeSnapshot {
        // 版本统一取 package_info（tauri.conf.json 的 version，与安装包/更新器
        // 比较同源）。此前用编译期 CARGO_PKG_VERSION（Cargo.toml），两者在
        // "--config 覆盖版本"的本地构建/预发布场景会漂移（2026-09-06 实证：
        // 安装 0.2.0 构建而关于页显示 0.1.0）。
        app_version: app.package_info().version.to_string(),
        platform: state.platform.snapshot(),
        phone_remote: state.phone_remote.snapshot(),
        #[cfg(windows)]
        phone_doubao_broker_ready: sayall_windows::phone_hid::PhoneRelayHost::shared()
            .is_some_and(|host| host.ready()),
        #[cfg(not(windows))]
        phone_doubao_broker_ready: false,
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
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.start_web()
}

#[tauri::command]
fn stop_phone_remote_web(
    state: tauri::State<'_, AppState>,
) -> Result<remote::PhoneRemoteSnapshot, String> {
    state.phone_remote.stop_web()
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

#[tauri::command]
async fn connect_remote(
    device_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<ConnectionSnapshot, String> {
    let platform = Arc::clone(&state.platform);
    let settings = state.settings.clone();
    tauri::async_runtime::spawn_blocking(move || {
        settings.save_selected_remote_id(device_id.clone())?;
        platform
            .connect_remote(device_id)
            // 跨到前端的错误统一归并回公开的 `Gatt(String)` 形状（2026-09-22）：
            // 内部细分变体只服务结构化日志与文案分流，前端契约保持不变。
            .map_err(sayall_windows::PlatformError::into_public)
            .map_err(|error| error.to_string())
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

/// 桥接快照 + 「全按键支持」实际生效状态（界面用；2026-10-13）。
///
/// 合在一条命令里返回：界面本来就每秒读一次桥接快照（内存读），再开一条 IPC 只是
/// 多一次往返；生效状态由常驻对账线程发布，判据只此一处（见 `CaptureHealth`）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Rc003BridgeView {
    #[serde(flatten)]
    bridge: BridgeSnapshot,
    /// `off` / `starting` / `active` / `inactive`（前端 `Rc003CaptureHealth` 逐字对应）。
    capture_health: &'static str,
    /// 「开着但没生效」的原因：`none` / `startup_failing`（前端 `Rc003CaptureUnavailable`
    /// 逐字对应）。只在 `capture_health = inactive` 时有意义，界面据此选文案。
    capture_unavailable: &'static str,
    /// 启动对账主动关掉开关的原因（`none` = 没发生；前端 `Rc003CaptureRevoked` 逐字对应）。
    capture_revoked: &'static str,
}

/// RC003 三键传输桥接状态（捕获链第 ② 段）。
///
/// 单独开一条命令而不是塞进 `RawInputSnapshot`：后者是既有的 IPC 契约，
/// 有序列化夹具与回归测试，为了一个全新机制去动它不划算。
#[tauri::command]
async fn get_rc003_bridge_snapshot(
    state: tauri::State<'_, AppState>,
) -> Result<Rc003BridgeView, String> {
    let platform = Arc::clone(&state.platform);
    let capture_health = CaptureHealth::current(&state.capture_health).as_str();
    let capture_unavailable = CaptureUnavailable::current(&state.capture_unavailable).as_str();
    let capture_revoked = CaptureRevoke::current(&state.capture_revoked).as_str();
    let bridge = tauri::async_runtime::spawn_blocking(move || platform.rc003_bridge_snapshot())
        .await
        .map_err(|error| format!("读取 RC003 桥接状态失败：{error}"))?;
    Ok(Rc003BridgeView {
        bridge,
        capture_health,
        capture_unavailable,
        capture_revoked,
    })
}

/// 全按键支持 Helper 的计划任务状态（授权 = 任务在系统里）。
fn rc003_capture_enabled(state: &AppState) -> bool {
    state
        .settings
        .load()
        .map(|settings| settings.rc003_capture_enabled)
        .unwrap_or(false)
}

#[tauri::command]
async fn get_rc003_task_status(
    state: tauri::State<'_, AppState>,
) -> Result<rc003_task::TaskStatus, String> {
    let enabled = rc003_capture_enabled(&state);
    tauri::async_runtime::spawn_blocking(move || rc003_task::status(enabled))
        .await
        .map_err(|error| format!("读取 RC003 任务状态失败：{error}"))
}

/// 全按键支持在本机的可用性：原生架构（x64 / arm64）与对应载荷是否存在。
///
/// 界面据此在"本机根本用不了"时置灰开关并说明原因，而不是让用户打开后永远停在
/// 「正在启动」（Issue #206：ARM64 上的 x64 助手必然注入失败）。
///
/// 仿真构建恒返回"可用"：仿真跑在开发机 / CI 上，那里未必有助手的 release 产物，
/// 若按真实探测置灰，会把既有的全按键支持界面回归流程一起锁死。可用性判定本身
/// （两种不可用原因）由 `rc003_task` 的纯函数单测覆盖。
#[tauri::command]
fn get_capture_support() -> rc003_task::CaptureSupport {
    #[cfg(feature = "runtime-simulation")]
    {
        rc003_task::CaptureSupport {
            native_arch: "x64".to_string(),
            helper_expected: "sayall-helper.exe".to_string(),
            available: true,
            reason: None,
        }
    }
    #[cfg(not(feature = "runtime-simulation"))]
    {
        rc003_task::capture_support()
    }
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
    })
}

/// 助手经计划任务拉起时会在用户会话里短暂创建窗口（旧版：控制台黑框），
/// 这个创建动作会把前台焦点从主程序抢走——窗口随即消失，焦点落在「无」上，
/// 用户感觉"程序没反应了"。延迟把焦点还给主窗口即可；延迟要留足助手启动时间。
///
/// 2026-10-04 起助手是 **GUI 子系统**程序（计划任务 / 提权拉起都不创建任何窗口，
/// 见 `hardware/RC003/helper/src/main.rs` 的 `bootstrap_console`），本兜底理论上
/// 已无对象可还——保留是因为：升级过渡期可能仍拉起旧版控制台助手，且"抢焦点"
/// 若来自其它环节，这里是廉价保险。真实机器验证「打开开关全程无焦点扰动」后
/// 可以连同本注释一起删除。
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

/// 开关打开：**每次都重新授权**（弹一次 UAC 重新注册任务），然后触发助手。
/// 2026-10-03 Andy 定稿：每次开启都重新弹窗 + 重新授权（见 rc003_task）。
#[tauri::command]
async fn enable_rc003_capture(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<rc003_task::TaskStatus, String> {
    // 尝试与结局都落诊断日志：「UAC 选了否，开关却变成开」这类争议
    // 只能靠这里的记录裁决（2026-09-24 真机争议：日志证明当时 UAC 是
    // 被允许的——任务重建于同一秒，没有日志就只能各说各话）。
    // 提权形态进日志（2026-11-26）：`standard_user` 时下面的 support 检查会
    // 直接拒绝；这条让"用户点了开关却没弹授权窗口"一次日志可归因。
    sayall_windows::gatt_note(format!(
        "rc003 feature=enhanced-capture action=enable phase=started elevation={}",
        sayall_windows::user_account::elevation_kind().as_str()
    ));
    // 授权窗口前的合成键清理（2026-11-26）：提权窗口一旦前台，SendInput 会被
    // UIPI 丢弃，届时再补发修饰键抬起已经来不及；而修饰键按住会让授权窗口里
    // 的账号密码输入变成组合键。只在「我们合成的 Alt 补发后仍按着」时中止。
    if !state.platform.release_stuck_synth_before_elevation() {
        sayall_windows::gatt_note(
            "rc003 feature=enhanced-capture action=enable phase=completed terminal_result=failed \
             error_domain=keyboard_state error_code=synth_key_stuck retryable=true"
                .to_owned(),
        );
        return Err(
            "键盘的 Alt 键还处于按下状态，系统授权窗口会无法输入。已尝试自动恢复一次；\
             请再点一次开关，仍不行就退出无线麦后重新打开。"
                .to_owned(),
        );
    }
    // spawn_blocking 带回的是**双层 Result**：外层 JoinError、内层闭包的
    // Result<(), String>。只对外层用 `?` 会把内层错误**静默丢掉**——
    // 真机代价：UAC 取消被正确识别了，命令却照旧报 passed、开关翻成开启
    // （编译器一直有 `unused Result` 告警，被忽略了整整一天）。
    let outcome = tauri::async_runtime::spawn_blocking(rc003_task::enable_capture)
        .await
        .map_err(|error| {
            sayall_windows::gatt_note(
                "rc003 feature=enhanced-capture action=enable phase=completed terminal_result=failed"
                    .to_owned(),
            );
            format!("启用全按键支持失败：{error}")
        })?;
    outcome.map_err(|error| {
        sayall_windows::gatt_note(
            "rc003 feature=enhanced-capture action=enable phase=completed terminal_result=failed"
                .to_owned(),
        );
        format!("启用全按键支持失败：{error}")
    })?;
    // 意图**成功后**才落盘。此前是先落盘再执行——UAC 被取消时设置里残留
    // enabled=true，下次打开页面开关假显示"已开启"却没有助手（意图与系统
    // 状态脱节）。失败时不动设置：开关是什么样就保持什么样。
    state
        .settings
        .save_rc003_capture_enabled(true)
        .map_err(|error| format!("保存全按键支持开关失败：{error}"))?;
    state.platform.set_enhanced_capture_enabled(true);
    // Phase 3（2026-12-05）：本次 UAC 内助手已同时写好 BthPort 敏感日志配置
    // （幂等；重启后生效）。读回注册表决定授权记录——写失败/被策略拦截时保持
    // 未授权，生产门控维持关闭（只记原因，不假装已就绪）。
    let etw_config_configured = sayall_windows::bthport_etw::read_registry_state().configured();
    let _ = state
        .settings
        .save_rc003_etw_config_authorized(etw_config_configured);
    sayall_windows::gatt_note(format!(
        "rc003 feature=etw-config action=apply phase=completed terminal_result={} registry_configured={etw_config_configured}",
        if etw_config_configured { "passed" } else { "pending" }
    ));
    // 重新开启成功 = 任务已重建、授权已重确认：启动对账留下的"为什么自己关了"
    // 说明必须同时消失（否则界面会一边说"需要重新打开"，一边开关已经是开着的）。
    if CaptureRevoke::current(&state.capture_revoked) != CaptureRevoke::None {
        sayall_windows::gatt_note(format!(
            "rc003 feature=enhanced-capture action=revoke_notice phase=completed \
             terminal_result=cleared reason=re_enabled previous={}",
            CaptureRevoke::current(&state.capture_revoked).as_str()
        ));
        CaptureRevoke::None.publish(&state.capture_revoked);
    }
    sayall_windows::gatt_note(
        "rc003 feature=enhanced-capture action=enable phase=completed terminal_result=passed"
            .to_owned(),
    );
    // 对账线程立刻重查（2026-10-14）：不等它把 30 秒的空闲周期睡满——用户刚点开
    // 开关就该进入快速重试（现场实测曾要等 9.1 秒才等到下一个 tick 才触发重试）。
    wake_capture_reconcile();
    refocus_main_window_soon(app);
    Ok(rc003_task::status(true))
}

/// 开关关闭：结束助手；**任务保留**（授权保留，符合"只弹一次 UAC"）。
#[tauri::command]
async fn disable_rc003_capture(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<rc003_task::TaskStatus, String> {
    // 关闭后助手会解除报告层钩子，之后没有任何东西还能改写 HID 报告：
    // 合成键若仍按着就是永久粘住（修饰键按住 = 键盘打不出字）。先补发一次。
    state.platform.release_stuck_synth_before_capture_stop();
    // 先恢复旧输入路径，再结束 Helper。即使 Helper 停止失败，其 agent 租约也会
    // fail-open；其它按键不会因为关闭增强能力而跟三键一样变成完全不可用。
    state.platform.set_enhanced_capture_enabled(false);
    state
        .settings
        .save_rc003_capture_enabled(false)
        .map_err(|error| format!("保存全按键支持开关失败：{error}"))?;
    // 对账线程立刻重查（2026-10-14 复核调整时机）：设置已落盘为关闭——对账只认 settings，
    // 立即发布 Off，界面状态不该比用户动作慢半拍；即使随后的停用助手失败（写停用信号
    // 失败会早退），"开关已关"这个事实也已被对账看到。
    wake_capture_reconcile();
    let outcome = tauri::async_runtime::spawn_blocking(rc003_task::disable_capture)
        .await
        .map_err(|error| format!("停用全按键支持失败：{error}"))?;
    // 同上：内层 Result 必须自己判，否则停用失败也会静默成功。
    outcome.map_err(|error| format!("停用全按键支持失败：{error}"))?;
    // 结束助手同样可能抢走前台（taskkill / 控制台进程退出），一并还焦点。
    refocus_main_window_soon(app);
    Ok(rc003_task::status(false))
}

/// 启动自动拉起助手的单轮判定（纯函数，便于测试）。
///
/// 判据是**桥接快照**（独立外部观察），不是 `schtasks /run` 的退出码：
/// 触发命令成功 ≠ 助手真的连上了桥（2026-09-27 真机：`/run` 被单实例
/// 策略静默拒绝、或助手读了过期描述文件，桥永远停在 listening）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoTriggerCheck {
    /// 助手已连接：收工。
    Connected,
    /// 桥在监听、助手未连上：继续触发。
    Retry,
    /// 桥不在监听（failed/stopped）：触发无意义，等待重查。
    Abort,
}

fn classify_auto_trigger(snapshot: &BridgeSnapshot) -> AutoTriggerCheck {
    match snapshot.phase {
        BridgePhase::Connected => AutoTriggerCheck::Connected,
        BridgePhase::Listening => AutoTriggerCheck::Retry,
        BridgePhase::Failed | BridgePhase::Stopped => AutoTriggerCheck::Abort,
    }
}

/// 捕获是否「该生效却一直没生效」（纯判定，单测覆盖）。
///
/// `target_usages` = 应用下发给 agent 的目标集合；`owned_usages` = agent 已 ACK
/// 且仍在租约内的集合。下发过目标、宽限期内一个都没被接管，说明捕获链没通——
/// 典型原因：宿主里是旧世代的 tap（令牌接不上）、注入失败、或 agent 读不到配置。
fn capture_inactive_due_to_missing_ownership(
    target_usages: usize,
    owned_usages: usize,
    connected_ms: u64,
    grace_ms: u64,
) -> bool {
    target_usages > 0 && owned_usages == 0 && connected_ms >= grace_ms
}

/// 连续多少次"按下后报告层没有真的改写"才判"没生效"（2026-10-14）。
///
/// 单次缺失可能只是检查窗口里的一次抖动，连续缺失才足以说明链路坏了——
/// 与"一次报障 + 一次日志拉取"的定位判据对齐。
const VOICE_EFFECT_MISSING_STREAK_THRESHOLD: u64 = 2;

/// 纯判定（单测覆盖）：帧证据连续缺失达到阈值 ⇒ 捕获没生效。
///
/// 输入来自 `BridgeSnapshot::voice_frames_missing_streak`（BLE 层按下判定线程写入；
/// 助手重新鉴权时清零）。判定与日志、界面提示共用这一条判据。
fn capture_inactive_due_to_missing_voice_effect(missing_streak: u64) -> bool {
    missing_streak >= VOICE_EFFECT_MISSING_STREAK_THRESHOLD
}

/// 「捕获该生效却没生效」持续多久后，应用**自己重来一次助手**（纯判定，单测覆盖）。
///
/// 2026-10-13 现场（诊断日志实测）：设备宿主进程被系统重建后，宿主里的 agent 随之
/// 消失，而**助手进程还活着**——对账停在「助手已连接」分支只能观察，永远不会重新
/// 解析宿主并注入。用户侧表现是「开关开着、按键与语音键全断、界面没有任何提示」，
/// 静默失效 2.5 天；用户把开关关开一次（= 起一个新助手实例）立刻恢复。本常量把
/// 那次手动操作交给应用自己：持续这么久没有所有权就 `/end` + `/run` 换一个新实例。
const CAPTURE_RECOVER_AFTER_MS: u64 = 60_000;
/// 助手主动做**设备节点级**恢复（`pnputil remove-device` + `scan-devices`）时，
/// 给它的最长免重启窗口。真机实测 `remove-device` 可能耗时 60 秒以上；这期间
/// `/end` 会打断恢复，而且下一轮助手会因冷却跳过设备操作，反而永远恢复不了。
const CAPTURE_RECOVER_RECOVERY_GRACE_MS: u64 = 180_000;
/// 恢复结束后的尾巴：新宿主已就绪但 agent 还在注入/握手，这段时间同样不能重启。
/// 助手默认给 agent 的握手窗口是 30 秒（`DEFAULT_AWAIT_HELLO_S`）；尾巴必须覆盖它，
/// 否则刚注入完就会被 `capture_recover` 结束掉，10 分钟冷却又拦住下一次设备恢复。
const CAPTURE_RECOVER_RECOVERY_TAIL_MS: u64 = 45_000;
/// 前几次「自动重来」之间的最短间隔（防抖；新助手注入 + 握手本身也要时间）。
const CAPTURE_RECOVER_MIN_INTERVAL_MS: u64 = 60_000;
/// 连续多次「自动重来」仍无效后的间隔：不修链路，但也不每 60 秒反复重启。
const CAPTURE_RECOVER_STEADY_MS: u64 = 300_000;
/// 快速间隔用在前几次尝试上。
const CAPTURE_RECOVER_RAPID_ATTEMPTS: u32 = 3;

/// 第 `attempts` 次之后，「自动重来」两轮之间的最小间隔（纯函数）。
fn capture_recover_interval_ms(attempts: u32) -> u64 {
    if attempts < CAPTURE_RECOVER_RAPID_ATTEMPTS {
        CAPTURE_RECOVER_MIN_INTERVAL_MS
    } else {
        CAPTURE_RECOVER_STEADY_MS
    }
}

/// 「此前生效过、现在所有权空了」时的恢复阈值（2026-10-15 现场，issue #264）。
///
/// 现场：睡眠唤醒后宿主被系统重建，agent 随之退出、所有权立刻释放，而
/// `capture_recover` 仍要等满 `CAPTURE_RECOVER_AFTER_MS`（60 秒）才动手；加上
/// 重新注入与握手，用户从睡眠到语音键可用共等 **84 秒**。
///
/// 判据不是"多久没生效"，而是**"从来没起来"还是"起来过又断了"**：
/// 前者可能是设备还没枚举完、助手正在注入/握手（值得等）；后者只可能是链路或
/// 宿主断了（等没有收益，只会让用户以为坏了）。
const CAPTURE_RECOVER_AFTER_RELAPSE_MS: u64 = 8_000;

/// 失效期间的对账节奏：观察周期从 15 秒缩到 2 秒，让"看到恢复"与"动手重启"
/// 都不必等满一个完整观察窗（界面提示与 `capture_resumed` 也随之变快）。
const CAPTURE_WATCH_INACTIVE_MS: u64 = 2_000;

/// 本轮该按哪个「失效多久才动手」的阈值（纯函数，单测覆盖）。
///
/// `ever_active` = 本次开启以来真的接管过（见 `CaptureHealth::Active`）。
fn capture_recover_after_ms(ever_active: bool, owned_usages: usize) -> u64 {
    if ever_active && owned_usages == 0 {
        CAPTURE_RECOVER_AFTER_RELAPSE_MS
    } else {
        CAPTURE_RECOVER_AFTER_MS
    }
}

/// 助手正在设备节点恢复时，是否应暂缓「捕获失效 → 重启助手」（纯函数，单测覆盖）。
///
/// 恢复动作由助手主动上报（桥接 `R 1` / `R 0`）。超过上限仍没结束按"不再等"处理：
/// 助手可能挂死，必须保留应用侧的最后兜底。
fn capture_recovery_grace_active(
    recovering: bool,
    recovery_age_ms: Option<u64>,
    recovery_ended_age_ms: Option<u64>,
) -> bool {
    if recovering {
        recovery_age_ms
            .map(|age| age < CAPTURE_RECOVER_RECOVERY_GRACE_MS)
            .unwrap_or(true)
    } else {
        recovery_ended_age_ms
            .map(|age| age < CAPTURE_RECOVER_RECOVERY_TAIL_MS)
            .unwrap_or(false)
    }
}

/// 助手重新连上时，是否**重发**「等它接管」的宽限锚点（纯函数，单测覆盖）。
///
/// 宽限是为"新助手要重新解析宿主 → 注入 → 握手"留的（`AUTO_TRIGGER_CAPTURE_GRACE_MS`）。
/// 有两种情况它必须重新起算，否则会把"刚起来的实例"判成失效：
/// * 本次开启还没生效过（`!ever_active`）：设备可能晚到、注入可能还没做完；
/// * 我们刚主动重启过助手（`recover_attempts > 0`）：新实例正在注入。
///
/// 其余情况（**本次开启生效过、只是断了**）不得重发：唤醒时桥往往正好处在
/// "掉线 → 重连"的窗口里，重发锚点等于把 20 秒宽限重新塞回用户等待路径上
/// ——issue #264 的 84 秒里就有一部分来自这种"重新起算"。
fn capture_grace_anchor_moves(ever_active: bool, recover_attempts: u32) -> bool {
    !ever_active || recover_attempts > 0
}

/// 这一轮「助手掉线后重连」是否保留原宽限锚点（纯函数，单测覆盖）。
///
/// 只在**系统唤醒后的第一轮**放宽：睡眠前捕获是好的（`ever_active`）、我们也没
/// 主动重启过助手（`attempts == 0`），此时的重连不是"新实例首次注入"，而是同一代
/// 助手跟着系统一起醒过来——再等 20 秒宽限纯属浪费（issue #264）。
/// 其他掉线（助手崩溃、`/end`+`/run` 之后）一律重发锚点，免得把正在注入的新实例
/// 判成失效。
fn capture_grace_survives_resume(resume_round: bool, ever_active: bool, attempts: u32) -> bool {
    resume_round && ever_active && attempts == 0
}

/// `/end` 之后最多等旧助手这么久再 `/run`（issue #264 小项）。
///
/// `schtasks /end` 只表示"结束请求已被接受"，既不等进程退出，也不释放它监听的端口；
/// 实测新实例要连撞 5 次 `listen_retry reason=address_in_use`（约 0.76 秒）才绑上。
/// 有上限、读不到 pid 就直接放行——等待失败只影响速度，不影响正确性（新实例自己会重试）。
const CAPTURE_RECOVER_EXIT_WAIT_MS: u64 = 2_000;

/// 等指定进程退出（真 = 已退出 / 等到了上限）。非 Windows 恒真：那边没有这个机制。
#[cfg(windows)]
fn wait_helper_exit(pid: u32, limit: u64) -> bool {
    if pid == 0 {
        return true;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(limit);
    loop {
        if !sayall_windows::focus_windows::process_alive(pid) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

#[cfg(not(windows))]
fn wait_helper_exit(_pid: u32, _limit: u64) -> bool {
    true
}

/// 是否该「自动重来一次助手」（纯判定，单测覆盖）。
///
/// `inactive_ms` = 捕获连续失效了多久；`since_last_attempt_ms` = 距上次自动重来多久
/// （`None` = 还没试过）；`attempts` = 已经自动重来过几次；`after_ms` = 本轮阈值
/// （见 [`capture_recover_after_ms`]）。两个条件都满足才动作：先给足时间（助手可能
/// 正在注入 / 握手），再按尝试次数做防抖。
fn capture_should_restart_helper(
    inactive_ms: u64,
    since_last_attempt_ms: Option<u64>,
    attempts: u32,
    after_ms: u64,
) -> bool {
    inactive_ms >= after_ms
        && since_last_attempt_ms.map_or(true, |age| age >= capture_recover_interval_ms(attempts))
}

/// 「全按键支持」的**实际生效状态**（发布给界面：开关开着 ≠ 生效）。
///
/// 2026-10-13 现场：开关一直显示已开启，而宿主里的 agent 早已消失、功能静默失效
/// 2.5 天，界面没有任何提示。判据（桥接快照 + 宽限）只存在于常驻对账这一处，因此
/// 由它发布、界面只读——「多久算没生效」绝不前后端各写一份（口径漂移正是 0.8.1
/// 的教训：界面显示已开启、链路却死着）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum CaptureHealth {
    /// 开关关着（对账 standby）。
    Off = 0,
    /// 开关开着、助手还没连上，或刚连上还在宽限期内：启动中，界面不显示任何文案。
    Starting = 1,
    /// 过了宽限仍没有所有权：开着但没生效（界面显示一句用户语言的提示）。
    Inactive = 2,
    /// agent 已接管：真的在生效。
    Active = 3,
}

impl CaptureHealth {
    /// 发布到界面读的那份值（`AtomicU8`，不需要锁）。
    fn publish(self, slot: &std::sync::atomic::AtomicU8) {
        slot.store(self as u8, std::sync::atomic::Ordering::Relaxed);
    }

    /// 读取当前发布值（未知编码按 `Off` 处理，界面不显示文案）。
    fn current(slot: &std::sync::atomic::AtomicU8) -> Self {
        match slot.load(std::sync::atomic::Ordering::Relaxed) {
            2 => Self::Inactive,
            3 => Self::Active,
            1 => Self::Starting,
            _ => Self::Off,
        }
    }

    /// IPC token（前端 `Rc003CaptureHealth` 逐字对应）。
    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Starting => "starting",
            Self::Inactive => "inactive",
            Self::Active => "active",
        }
    }
}

/// 本轮发布给界面的生效状态（纯判定，单测覆盖）。
///
/// `inactive_by_grace` 用与日志同一条判据（`capture_inactive_due_to_missing_ownership`），
/// 免得界面与日志各有一套「没生效」的定义。
fn capture_health_for_round(
    enabled: bool,
    bridge_connected: bool,
    owned_usages: usize,
    inactive_by_grace: bool,
) -> CaptureHealth {
    if !enabled {
        return CaptureHealth::Off;
    }
    // 「没生效」优先于「有所有权」：所有权只说明三键接管成立；报告层合成的按下
    // 生效判定连续失败时（2026-10-14），功能其实没生效，界面必须显示提示。
    if bridge_connected && inactive_by_grace {
        return CaptureHealth::Inactive;
    }
    if bridge_connected && owned_usages > 0 {
        return CaptureHealth::Active;
    }
    CaptureHealth::Starting
}

/// 「助手反复连上就断」的计数推进（纯函数，单测覆盖）。
///
/// 输入是桥接快照里**累计**的接受次数，所以只看增量：应用启动前（上一次安装/上次运行）
/// 的接受不该算进本次开启。桥重启会让累计值回退，此时只把基线跟上去，不清计数——
/// 计数表达的是"本次开启以来失败了几次"。
///
/// 拿到所有权就清零：那是"助手真的起来了"的唯一证据（配置回执不算，见 #264）。
fn advance_helper_accept_streak(
    streak: u32,
    last_seen: u64,
    total: u64,
    owned_usages: usize,
) -> (u32, u64) {
    if total < last_seen {
        return (streak, total);
    }
    if owned_usages > 0 {
        return (0, total);
    }
    let delta = (total - last_seen).min(u32::MAX as u64) as u32;
    (streak.saturating_add(delta), total)
}

/// 接受次数是否已达「助手根本没起来」的阈值（纯函数，单测覆盖）。
fn helper_startup_failing(streak: u32) -> bool {
    streak >= HELPER_STARTUP_FAILURE_ACCEPTS
}

/// 桥在监听、但连续多少轮都等不到助手连接 ⇒ 判定"助手根本没启动"。
///
/// 与 `HELPER_STARTUP_FAILURE_ACCEPTS` 互补：后者要求"握手成功过一瞬"；
/// 2026-11-25 现场是助手连一次都没连上（accepts 恒为 0、日志里除一次升级清理外
/// 没有任何 `[ENV]`/`[APP-BRIDGE]`），只能看触发轮数。5 轮 = 第一次
/// `/end`+`/run` 兜底（`AUTO_TRIGGER_ESCALATE_ATTEMPT`），约 25–30 s；
/// 再晚（10 轮约 2.5 分钟）用户可能已经走完向导第⑥步，提示就失去意义。
/// 此时界面必须从 `starting`（不显示文案）进入 `inactive`，否则用户只看到
/// "开关开着、豆包没反应、没有任何提示"。
const HELPER_NOT_CONNECTED_INACTIVE_ROUNDS: u32 = 5;

fn helper_not_connected_failing(consecutive: u32) -> bool {
    consecutive >= HELPER_NOT_CONNECTED_INACTIVE_ROUNDS
}

/// 把"助手反复启动失败"叠到本轮生效状态上（纯函数，单测覆盖）。
///
/// 只在**没有所有权**时生效：一旦真的接管，界面必须立刻回到 `active`——
/// 否则一次偶发误判会把提示挂到功能恢复之后（0.8.1 的老毛病：判据只看失败条件
/// 消失与否）。`Inactive` 的语义因此扩成两条来源：过了宽限仍无所有权，
/// 或本次开启以来助手反复被接受却一次都没接管——两者的用户含义相同（开着没生效）。
fn capture_health_with_startup_failure(
    base: CaptureHealth,
    startup_failing: bool,
    owned_usages: usize,
) -> CaptureHealth {
    // 开关关着就没有"是不是启动失败"可言：这条判定只属于开启态
    // （关着还发布 Inactive 会让界面在开关关闭时显示提示）。
    if matches!(base, CaptureHealth::Off) {
        return base;
    }
    if startup_failing && owned_usages == 0 {
        CaptureHealth::Inactive
    } else {
        base
    }
}

/// 「开着但没生效」的**用户可见原因**（2026-10-27，issue #291）。
///
/// `CaptureHealth` 只回答"生效了吗"，界面据此决定显不显示提示；这一层回答
/// "为什么没生效"，界面据此选哪一句话。两者刻意分开：health 是四态枚举、被多处
/// 复用，往里加值等于改前端契约；原因只在 `inactive` 时有意义，单开一条通道不会
/// 把状态机搅乱。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum CaptureUnavailable {
    None = 0,
    /// 助手反复启动失败：通常是这台电脑上别的程序占着它需要的东西（#291 的端口被
    /// 系统保留就属于这一类）。对这类原因，"关掉再打开开关"是**无效建议**（现场已试过），
    /// 必须换一句话，否则提示本身就在误导用户。
    StartupFailing = 1,
}

impl CaptureUnavailable {
    fn publish(self, slot: &std::sync::atomic::AtomicU8) {
        slot.store(self as u8, std::sync::atomic::Ordering::Relaxed);
    }

    fn current(slot: &std::sync::atomic::AtomicU8) -> Self {
        match slot.load(std::sync::atomic::Ordering::Relaxed) {
            1 => Self::StartupFailing,
            _ => Self::None,
        }
    }

    /// IPC token（前端 `Rc003CaptureUnavailable` 逐字对应）。
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::StartupFailing => "startup_failing",
        }
    }

    /// 本轮是否处于"助手反复启动失败"（纯函数，单测覆盖）。
    ///
    /// 与 `CaptureHealth::Inactive` 同进同出，但两者发布时机不同：health 每轮都会被
    /// 覆盖（`starting` / `active` / `inactive`），原因必须能跨轮保持，否则提示会
    /// 在"失败一轮、抖动一轮"之间闪。
    fn from_startup_failing(startup_failing: bool) -> Self {
        if startup_failing {
            Self::StartupFailing
        } else {
            Self::None
        }
    }
}

/// 「全按键支持」在启动对账里被**主动关掉**的原因（2026-10-15，issue #264 附加观察甲）。
///
/// 这些回落不弹窗、不报错，只是把开关拉低；界面若不说明，用户看到的就是"升级后
/// 功能自己变差了、重启也没用"。界面只按"有原因"显示一句用户语言（系统授权需要
/// 重新确认），内部 token 只进日志与诊断串——两者都不许出现任务/UAC 这类机制词。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum CaptureRevoke {
    None = 0,
    /// 计划任务不在系统里（卸载残留标记 / 被清理）。
    TaskMissing = 1,
    /// 卸载器留下的「需重新授权」标记。
    ReauthMarker = 2,
    /// 计划任务指向另一个架构的助手（覆盖安装保留了旧任务，issue #206）。
    TaskTargetMismatch = 3,
    /// 旧任务的电池策略会让调度器在电池供电时静默跳过（issue #206 第三轮）。
    TaskPowerPolicyMismatch = 4,
    /// 本机原生架构没有对应载荷（界面走"本机不可用"，不显示重新开启的提示）。
    Unsupported = 5,
    /// 任务存在但不能真正拉起助手：命令路径缺失/指向别的助手、任务被停用，
    /// 或登录类型/运行级别已不是助手注册时的形态（2026-11-25 保留数据升级现场）。
    /// 具体原因只进日志（`TaskIssue::as_str`），界面统一显示"重新打开一次"。
    TaskUnusable = 6,
}

impl CaptureRevoke {
    /// 发布给界面读的那份值（`AtomicU8`，不需要锁）。
    fn publish(self, slot: &std::sync::atomic::AtomicU8) {
        slot.store(self as u8, Ordering::Relaxed);
    }

    /// 读取当前发布值（未知编码按 `None` 处理：不显示任何文案）。
    fn current(slot: &std::sync::atomic::AtomicU8) -> Self {
        match slot.load(Ordering::Relaxed) {
            1 => Self::TaskMissing,
            2 => Self::ReauthMarker,
            3 => Self::TaskTargetMismatch,
            4 => Self::TaskPowerPolicyMismatch,
            5 => Self::Unsupported,
            6 => Self::TaskUnusable,
            _ => Self::None,
        }
    }

    /// IPC token（前端 `Rc003CaptureRevoked` 逐字对应）。
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::TaskMissing => "task_missing",
            Self::ReauthMarker => "reauth_marker_present",
            Self::TaskTargetMismatch => "task_target_mismatch",
            Self::TaskPowerPolicyMismatch => "task_power_policy_mismatch",
            Self::Unsupported => "unsupported",
            Self::TaskUnusable => "task_unusable",
        }
    }
}

/// 常驻对账的节奏参数（纯常量，测试钉住）。
///
/// 2026-10-04 用户要求「重启后自动恢复全按键支持」。旧实现是**一次性**的：
/// 4 轮 × 5s + 兜底一次，约 25s 后放弃并把结果交给按键页。结构上必然失败的
/// 场景：电脑重启后应用随登录自启，此刻 RC003 往往还没被 Windows 枚举
/// （遥控器未唤醒/未连接）——助手会以退出码 11 直接退出（[STOP] 读到 WUDF
/// 宿主但都不是承载 RC003 的实例，见 helper 的 `resolve_target`）。一次性
/// 重试全部落空后**不再拉起**：开关开着、界面永远停在「正在启动」，用户
/// 只能手动关开一次（还要再弹一次 UAC）。产品规则是「用户侧零介入」，
/// 恢复必须由应用在设备晚到、助手崩溃、宿主重启等场景下自己完成。
const AUTO_TRIGGER_RAPID_MS: u64 = 5_000;
/// 稳态重试间隔：设备晚到时最迟一个间隔内自动恢复，又不会把日志刷爆。
const AUTO_TRIGGER_STEADY_MS: u64 = 30_000;
/// 已连接后的观察间隔：助手掉线（崩溃 / 宿主重启）要能被发现并重新拉起。
const AUTO_TRIGGER_WATCH_MS: u64 = 15_000;
/// 「桥连上了」到「捕获真的在生效」之间允许的宽限。
///
/// 桥连接只说明助手进程活着；捕获要生效还需要 agent 拿到所有权（ACK）。
/// 2026-10-08 现场：卸载残留的旧世代 tap 让 agent 永远握不上手，三键与语音键
/// 全断，而当时日志里只有一条 `reason=helper_connected` 的"成功"——界面于是
/// 显示"已开启"却按不动。超过本宽限仍没有所有权就落一条可分流的
/// `capture_inactive`，恢复时再落一条 `capture_resumed`。
const AUTO_TRIGGER_CAPTURE_GRACE_MS: u64 = 20_000;
/// 开关关闭 / 桥不在监听时的复查间隔（不触发，只等待状态变化）。
const AUTO_TRIGGER_IDLE_MS: u64 = 30_000;
/// 前几轮快速重试的轮数。
const AUTO_TRIGGER_RAPID_ATTEMPTS: u32 = 4;
/// 第几轮做 `/end` + `/run` 兜底（清可能卡住的任务实例）。
const AUTO_TRIGGER_ESCALATE_ATTEMPT: u32 = 5;
/// 稳态期每多少轮再兜底一次（防同一个卡实例问题复发）。
const AUTO_TRIGGER_REESCALATE_EVERY: u32 = 10;
/// 连续失败时的日志折叠：前 3 轮与每 10 轮各留一条。
const AUTO_TRIGGER_LOG_EVERY: u32 = 10;

/// 同一次开启期间，助手被接受多少次而**一次都没拿到所有权** ⇒ 判定"助手根本没起来"。
///
/// 为什么要这条判据（issue #291）：助手因外部环境（端口被系统保留 / 被别的进程占住）
/// 每轮启动即退出时，桥接握手仍会成功一瞬，于是对账在 `Connected → Trigger` 之间
/// 反复横跳、`consecutive` 每次都被清零，**既到不了第 5 轮兜底，也永远过不了 20 s
/// 生效宽限**——界面停在 `starting`（不显示任何文案），用户看到的就是"开关开着、
/// 按键没反应、也没有任何提示"。接受的次数只增不减，正好能穿过这个抖动。
const HELPER_STARTUP_FAILURE_ACCEPTS: u32 = 3;

/// 第 `consecutive` 轮失败后的等待时长（纯函数）。
///
/// 快速期 = 前 `AUTO_TRIGGER_RAPID_ATTEMPTS` 轮，加上第
/// `AUTO_TRIGGER_ESCALATE_ATTEMPT` 轮本身（兜底轮后仍快速复查一次）；
/// 此后进入稳态。
fn auto_trigger_retry_delay_ms(consecutive: u32) -> u64 {
    if consecutive <= AUTO_TRIGGER_RAPID_ATTEMPTS || consecutive == AUTO_TRIGGER_ESCALATE_ATTEMPT {
        AUTO_TRIGGER_RAPID_MS
    } else {
        AUTO_TRIGGER_STEADY_MS
    }
}

/// 这一轮是否值得写一条触发日志（前 3 轮 + 每 10 轮）：
/// 稳态每 30 秒一轮，逐轮写会把诊断日志刷满；而 `attempt=` 字段保证
/// 任何时刻都能从日志恢复出「已经连续重试了多少轮」。
fn auto_trigger_attempt_should_log(consecutive: u32) -> bool {
    consecutive <= 3 || consecutive % AUTO_TRIGGER_LOG_EVERY == 0
}

/// 这一轮是否做兜底（`/end` 清掉可能卡住的实例后再 `/run`）。
///
/// 只在计划轮次发生：`IgnoreNew` 下卡实例会让每次 `/run` 都被拒，兜底必须
/// 存在；但每轮都 `/end` 会干扰一个可能正在正常注入 / 等待 hello 的助手，
/// 所以第 5 轮一次、稳态每 10 轮一次。
fn auto_trigger_should_escalate(consecutive: u32) -> bool {
    consecutive == AUTO_TRIGGER_ESCALATE_ATTEMPT
        || (consecutive > AUTO_TRIGGER_ESCALATE_ATTEMPT
            && consecutive % AUTO_TRIGGER_REESCALATE_EVERY == 0)
}

/// 对账线程的唤醒信号（2026-10-14 现场）：每次 enable / disable 命令**成功改变开关**后
/// 自增一代，常驻对账的睡眠随即提前结束、马上重查。缺了它，开关动作要等最长一个
/// Standby/Watch 周期（30 秒）才被对账看见——实测现场"启用后 9.1 秒才等到下一个 tick"
/// 才触发重试；关闭方向则是界面状态慢半拍。
static CAPTURE_RECONCILE_WAKE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 由开关命令调用：唤醒常驻对账。幂等——多调用只会多一轮重查，不改变任何状态。
fn wake_capture_reconcile() {
    CAPTURE_RECONCILE_WAKE.fetch_add(1, Ordering::Relaxed);
}

/// 对账"可打断睡眠"的轮询粒度：唤醒信号在 ≤250 ms 内被看到，又不至于忙轮询。
/// 成本：只有**睡眠期间**每 250 ms 醒一次做两个原子读（无锁、无分配）——与原本
/// 30 秒一次的调度相比仍是可忽略开销（2026-10-14 复核确认）。
const RECONCILE_WAKE_POLL_MS: u64 = 250;

/// 单次轮询的纯判定（单测覆盖）：唤醒信号变了、或已到点，都要结束睡眠。
fn reconcile_sleep_step(now_gen: u64, seen_gen: u64, now_ms: u64, deadline_ms: u64) -> bool {
    now_gen != seen_gen || now_ms >= deadline_ms
}

/// 睡眠为什么提前结束（`Timeout` = 正常到点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReconcileWake {
    Timeout,
    /// 开关动作（enable / disable）改了状态，等下一次轮询没有意义。
    Command,
    /// 系统刚从睡眠唤醒：宿主可能被重建，必须立刻重查（issue #264）。
    Resume,
}

/// 两个唤醒信号 → 唤醒原因（纯函数，单测覆盖）。开关动作优先于唤醒：
/// 它带着用户的明确意图，日志里应当报"用户动作"而不是"系统事件"。
fn classify_reconcile_wake(command_changed: bool, resume_changed: bool) -> ReconcileWake {
    if command_changed {
        ReconcileWake::Command
    } else if resume_changed {
        ReconcileWake::Resume
    } else {
        ReconcileWake::Timeout
    }
}

/// 可被 [`wake_capture_reconcile`] 或系统唤醒打断的睡眠：语义与 `sleep(ms)` 相同，
/// 只是会提前返回，并指出**为什么**结束。
///
/// 开关动作（`Command`）与系统唤醒（`Resume`）分开上报：Trigger 分支只应跳过
/// "开关动作唤醒轮"的重复 `/run`（那次 enable 自己已经触发过），系统唤醒不能
/// 跳过——唤醒后助手多半已经不在，正是最该触发的时候。
/// `wake_seen` / `resume_seen` 由调用方跨轮持有，记录"已经消化到哪一代"。
fn interruptible_reconcile_sleep(
    ms: u64,
    wake_seen: &mut u64,
    resume_seen: &mut u64,
) -> ReconcileWake {
    let started = std::time::Instant::now();
    loop {
        let now_gen = CAPTURE_RECONCILE_WAKE.load(Ordering::Relaxed);
        let resume_gen = sayall_windows::wake_signal::resume_generation();
        let elapsed_ms = started.elapsed().as_millis() as u64;
        let command_changed = now_gen != *wake_seen;
        let resume_changed = resume_gen != *resume_seen;
        if command_changed
            || resume_changed
            || reconcile_sleep_step(now_gen, *wake_seen, elapsed_ms, ms)
        {
            *wake_seen = now_gen;
            *resume_seen = resume_gen;
            return classify_reconcile_wake(command_changed, resume_changed);
        }
        std::thread::sleep(std::time::Duration::from_millis(RECONCILE_WAKE_POLL_MS));
    }
}

/// 常驻对账的单轮动作（纯函数输出，测试钉住）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReconcileAction {
    /// 开关未开：不触发，按空闲节奏复查（绝不顶掉用户的「关闭」意图）。
    Standby,
    /// 桥不在监听（failed/stopped）：触发无意义，按空闲节奏复查。
    WaitBridge,
    /// 助手已连接：转入观察。
    Connected,
    /// 桥在监听但助手未连上：触发助手。
    Trigger,
}

/// 开关与桥接快照 → 本轮动作。
fn decide_reconcile_round(enabled: bool, check: AutoTriggerCheck) -> ReconcileAction {
    if !enabled {
        return ReconcileAction::Standby;
    }
    match check {
        AutoTriggerCheck::Connected => ReconcileAction::Connected,
        AutoTriggerCheck::Abort => ReconcileAction::WaitBridge,
        AutoTriggerCheck::Retry => ReconcileAction::Trigger,
    }
}

/// 助手自动拉起的**常驻对账**（2026-10-04 起从「一次性重试」改为常驻，
/// 原因见上面常量注释；2026-09-27 真机复盘确立的判据不变：以桥接快照这个
/// 独立外部观察为准，而不是 `schtasks /run` 的退出码）。
///
/// 应用存活期间一直运行的循环，每轮重读设置与桥接快照：
/// * 开关关着 → 不触发（`Standby`）；
/// * 桥 failed/stopped → 触发无意义，只重查（`WaitBridge`）；
/// * 助手已连接 → 观察，掉线后重新进入恢复（重新来一轮快速期）；
///   助手活着但**捕获没生效**（agent 拿不到所有权）持续到阈值 → 自己
///   `/end` + `/run` 重来一次助手（等价于用户手动关开一次开关）。阈值按"本次开启
///   起来过没有"分叉：起来过又断了 8 秒就动手，从没起来过仍等 60 秒
///   （见 `capture_recover_after_ms`），仍无效则降速重试；
/// * 桥在监听、助手未连上 → 触发：前 4 轮每 5 秒，第 5 轮 `/end` + `/run`
///   兜底一次，此后每 30 秒稳态重试，稳态期每 10 轮再兜底一次。
fn rc003_auto_trigger_reconcile(
    platform: Arc<dyn PlatformRuntime>,
    settings: SettingsStore,
    capture_health: Arc<std::sync::atomic::AtomicU8>,
    capture_unavailable: Arc<std::sync::atomic::AtomicU8>,
) {
    // 本机没有对应架构的载荷时，重试多少次也连不上（Issue #206：x64 助手对 ARM64 宿主）。
    // 启动对账已把开关回落，这里再兜一次：将来若有人从别处调用本函数，也不会空转——
    // 常驻对账尤其不能每 30 秒去撞一条必然连不上的路径。
    let support = rc003_task::capture_support();
    if !support.available {
        sayall_windows::gatt_note(format!(
            "rc003 feature=enhanced-capture action=auto_trigger phase=completed terminal_result=skipped \
             reason={} native_arch={} helper_expected={} retryable=false",
            support.reason.as_deref().unwrap_or("unavailable"),
            support.native_arch,
            support.helper_expected
        ));
        return;
    }
    sayall_windows::gatt_note(
        "rc003 feature=enhanced-capture action=auto_trigger phase=started reason=app_startup"
            .to_owned(),
    );
    // 连续「开关开着、桥在监听、但助手没连上」的轮数；连上或用户关闭即清零。
    let mut consecutive: u32 = 0;
    let mut was_connected = false;
    // 已经"消化"过哪一代唤醒信号（2026-10-14）：开关命令唤醒后，下一轮重查立即发生。
    let mut wake_seen = CAPTURE_RECONCILE_WAKE.load(Ordering::Relaxed);
    // 同理，已经消化过哪一代**系统唤醒**（issue #264）：睡眠唤醒后宿主可能已被
    // 重建，必须立刻重查，而不是等满一个观察窗。
    let mut resume_seen = sayall_windows::wake_signal::resume_generation();
    // 本次开启以来是否**真的接管过**（`Active`）。恢复阈值据此区分"从来没起来"
    // 与"起来过又断了"（见 `capture_recover_after_ms`）。
    let mut ever_active = false;
    // 上一条睡眠是否**被唤醒提前结束**：Trigger 分支据此跳过"唤醒轮"的重复 /run——
    // enable 自己已经 task_trigger 过，立刻再触发会在 IgnoreNew 下被拒、留下误导性的
    // failed 行，还会让 consecutive 提前起算（2026-10-14 复核）。
    let mut last_sleep_woken = false;
    // 上一轮睡眠是否由**系统唤醒**结束（issue #264）：唤醒造成的重连不该重发宽限。
    let mut last_sleep_resume = false;
    // 以下标志只控制「状态刚变化时记一条」，避免空闲期重复刷屏。
    let mut bridge_unavailable_logged = false;
    let mut active_seen = false;
    // 捕获是否真的在生效：桥连上 ≠ 捕获生效（见 AUTO_TRIGGER_CAPTURE_GRACE_MS）。
    let mut connected_since: Option<std::time::Instant> = None;
    let mut capture_inactive_logged = false;
    // 失效是从哪一刻开始连续的、上次自动重来是什么时候、已经重来过几次
    // （2026-10-13：静默失效不再只写日志，见 CAPTURE_RECOVER_AFTER_MS）。
    let mut capture_inactive_since: Option<std::time::Instant> = None;
    let mut capture_recover_last_at: Option<std::time::Instant> = None;
    let mut capture_recover_attempts: u32 = 0;
    // 助手正在设备节点恢复时只记一条"暂缓重启"，避免每 2 秒刷屏。
    let mut capture_recovery_wait_logged = false;
    // 本次开启以来「助手被接受」的累计判断（issue #291）。基线取当前累计值：
    // 计数只算本次开启之后的增量，不把上次运行的接受算进来。
    let mut helper_accepts_seen: u64 = platform.rc003_bridge_snapshot().accepted_total;
    let mut helper_accept_streak: u32 = 0;
    let mut startup_failing_logged = false;
    // Phase 3 设置拆分（2026-12-05）：(task_installed, reauth_required) 的缓存，
    // 每 10 轮或唤醒时复查；`authorization_standby_logged` 只控制状态转换记一条。
    let mut helper_authorization: Option<(bool, bool)> = None;
    let mut helper_authorization_age: u32 = 0;
    let mut authorization_standby_logged = false;
    loop {
        // 消费上一条睡眠的唤醒标记（每个分支只在本轮判一次，防陈旧）。
        let woken_early = std::mem::take(&mut last_sleep_woken);
        let resume_round = std::mem::take(&mut last_sleep_resume);
        let enabled = settings
            .load()
            .map(|settings| settings.rc003_capture_enabled)
            .unwrap_or(false);
        let snapshot = platform.rc003_bridge_snapshot();
        // Phase 3 设置拆分（2026-12-05）：意图（开关）与 Helper 授权解耦。
        // 任务缺失 / 授权需重确认时只保留意图，**不空转触发**——否则每几秒一次
        // 必败的 `schtasks /run` 会刷屏，也可能撞上别的环境问题。授权状态 10 轮
        // 复查一次（schtasks 查询有进程开销），开关命令的唤醒会立即复查。
        let authorized = if enabled {
            helper_authorization_age = helper_authorization_age.saturating_add(1);
            let must_refresh = helper_authorization.is_none()
                || helper_authorization_age >= 10
                || woken_early
                || resume_round;
            if must_refresh {
                helper_authorization_age = 0;
                helper_authorization =
                    Some((rc003_task::task_installed(), rc003_task::reauth_required()));
            }
            helper_authorization
                .map(|(installed, reauth)| installed && !reauth)
                .unwrap_or(false)
        } else {
            helper_authorization = None;
            helper_authorization_age = 0;
            false
        };
        if enabled && !authorized {
            if !authorization_standby_logged {
                let (installed, reauth) = helper_authorization.unwrap_or((false, false));
                sayall_windows::gatt_note(format!(
                    "rc003 feature=enhanced-capture action=auto_trigger phase=standby reason=authorization_required task_installed={installed} reauth_required={reauth}"
                ));
                authorization_standby_logged = true;
                active_seen = false;
            }
            helper_accept_streak = 0;
            helper_accepts_seen = snapshot.accepted_total;
            startup_failing_logged = false;
            consecutive = 0;
            was_connected = false;
            connected_since = None;
            capture_inactive_logged = false;
            capture_inactive_since = None;
            capture_recover_last_at = None;
            capture_recover_attempts = 0;
            CaptureUnavailable::None.publish(&capture_unavailable);
            CaptureHealth::Off.publish(&capture_health);
            let wake = interruptible_reconcile_sleep(
                AUTO_TRIGGER_IDLE_MS,
                &mut wake_seen,
                &mut resume_seen,
            );
            last_sleep_woken = wake == ReconcileWake::Command;
            last_sleep_resume = wake == ReconcileWake::Resume;
            continue;
        }
        authorization_standby_logged = false;
        // 「助手反复被接受却一次没接管」要在这里推进，而不是放在 Connected 分支：
        // 助手每轮活不过几秒时，对账多数轮次根本观察不到 Connected（快照从
        // Listening 直接变 Failed），只有累计接受次数能穿过这个抖动（issue #291）。
        let startup_failing = if !enabled {
            // 关闭即重置"本次开启"的计数：下一次开启是一次全新的尝试。
            helper_accept_streak = 0;
            helper_accepts_seen = snapshot.accepted_total;
            if startup_failing_logged {
                startup_failing_logged = false;
            }
            CaptureUnavailable::None.publish(&capture_unavailable);
            false
        } else {
            let (next_streak, next_seen) = advance_helper_accept_streak(
                helper_accept_streak,
                helper_accepts_seen,
                snapshot.accepted_total,
                snapshot.owned_usages.len(),
            );
            helper_accept_streak = next_streak;
            helper_accepts_seen = next_seen;
            let accept_failing = helper_startup_failing(helper_accept_streak);
            let not_connected_failing = helper_not_connected_failing(consecutive);
            let failing = accept_failing || not_connected_failing;
            let failure_reason = if accept_failing {
                "helper_startup_failing"
            } else {
                "helper_not_connected"
            };
            // 原因与 health 同轮发布：界面只在 `inactive` 时读它，但两者必须一致，
            // 否则会出现"提示说启动失败、状态却是 active"的错位。
            CaptureUnavailable::from_startup_failing(failing).publish(&capture_unavailable);
            if failing && !startup_failing_logged {
                // hint 说**下一步动作**：这条断在 PC 内部的环境冲突上（端口被系统保留 /
                // 被别的进程占住），继续按遥控器或重开开关都可能无效，先看环境。
                // `rounds=` 让"一次都没连上"（accepts=0）与"连上就断"（accepts>0）可区分。
                sayall_windows::gatt_note(format!(
                    "rc003 feature=enhanced-capture action=capture_unavailable phase=completed \
                     terminal_result=failed reason={failure_reason} accepts={helper_accept_streak} \
                     rounds={consecutive} owned_usages=0 retryable=true hint=check_environment_conflict {}",
                    bridge_health_summary(&snapshot)
                ));
                startup_failing_logged = true;
            } else if !failing && startup_failing_logged {
                // 只有真的拿到所有权才会走到这里（计数在 owned>0 时清零）。
                sayall_windows::gatt_note(
                    "rc003 feature=enhanced-capture action=capture_unavailable phase=cleared \
                     terminal_result=passed reason=ownership_acquired"
                        .to_owned(),
                );
                startup_failing_logged = false;
            }
            failing
        };
        match decide_reconcile_round(enabled, classify_auto_trigger(&snapshot)) {
            ReconcileAction::Standby => {
                if active_seen {
                    // 用户关闭开关（关闭动作自己已有日志）：对账转入等待，
                    // 用户之后再次打开时由这里或 enable 命令重新拉起。
                    sayall_windows::gatt_note(
                        "rc003 feature=enhanced-capture action=auto_trigger phase=standby reason=disabled_by_user"
                            .to_owned(),
                    );
                    active_seen = false;
                }
                consecutive = 0;
                was_connected = false;
                bridge_unavailable_logged = false;
                connected_since = None;
                capture_inactive_logged = false;
                capture_inactive_since = None;
                capture_recover_last_at = None;
                capture_recover_attempts = 0;
                CaptureHealth::Off.publish(&capture_health);
                ever_active = false;
                let wake = interruptible_reconcile_sleep(
                    AUTO_TRIGGER_IDLE_MS,
                    &mut wake_seen,
                    &mut resume_seen,
                );
                last_sleep_woken = wake == ReconcileWake::Command;
                last_sleep_resume = wake == ReconcileWake::Resume;
            }
            ReconcileAction::WaitBridge => {
                if !bridge_unavailable_logged {
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=auto_trigger phase=completed terminal_result=failed reason=bridge_not_listening retryable=true {}",
                        bridge_health_summary(&snapshot)
                    ));
                    bridge_unavailable_logged = true;
                }
                active_seen = true;
                was_connected = false;
                consecutive = 0;
                // 桥自己不在监听（只会发生在我们刚 /end+/run 之后）：新实例要重新注入，
                // 宽限必须重发。若本次开启生效过且没重启过助手，则保留原锚点
                // （桥掉一下不代表捕获失效过）。
                if capture_grace_anchor_moves(ever_active, capture_recover_attempts) {
                    connected_since = None;
                }
                capture_inactive_logged = false;
                capture_inactive_since = None;
                capture_recover_last_at = None;
                capture_recover_attempts = 0;
                capture_recovery_wait_logged = false;
                capture_health_with_startup_failure(
                    CaptureHealth::Starting,
                    startup_failing,
                    snapshot.owned_usages.len(),
                )
                .publish(&capture_health);
                let wake = interruptible_reconcile_sleep(
                    AUTO_TRIGGER_IDLE_MS,
                    &mut wake_seen,
                    &mut resume_seen,
                );
                last_sleep_woken = wake == ReconcileWake::Command;
                last_sleep_resume = wake == ReconcileWake::Resume;
            }
            ReconcileAction::Connected => {
                if !was_connected {
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=auto_trigger phase=completed terminal_result=passed reason=helper_connected trigger_attempts={consecutive}"
                    ));
                    // 锚点只在"首次启用"与"我们刚重启过助手"时重发（见
                    // `capture_grace_anchor_moves`）：生效过又断开的情况不该再等一次宽限。
                    if connected_since.is_none()
                        || capture_grace_anchor_moves(ever_active, capture_recover_attempts)
                    {
                        connected_since = Some(std::time::Instant::now());
                    }
                    capture_inactive_logged = false;
                    capture_inactive_since = None;
                }
                // 「助手连上」不等于「捕获生效」：agent 没拿到所有权时按键一条都不过桥。
                // 超过宽限仍未接管就落一条可分流的失败日志（含去向提示），恢复时补一条
                // 成功——不让「显示已开启、实际按不动」成为静默状态（2026-10-08 现场）。
                //
                // 也不能停在日志上（2026-10-13 现场）：宿主进程被系统重建后 agent 消失、
                // 助手进程却还活着，这个分支永远等不到恢复——功能静默失效 2.5 天，用户
                // 把开关关开一次才好。持续失效到阈值就自己重来一次助手（等价于那次手动
                // 关开），恢复不了就按尝试次数降速重试，不把结果留给用户。
                let connected_ms = connected_since
                    .map(|since| since.elapsed().as_millis() as u64)
                    .unwrap_or(0);
                let inactive_by_grace = capture_inactive_due_to_missing_ownership(
                    snapshot.target_usages.len(),
                    snapshot.owned_usages.len(),
                    connected_ms,
                    AUTO_TRIGGER_CAPTURE_GRACE_MS,
                ) || capture_inactive_due_to_missing_voice_effect(
                    snapshot.voice_frames_missing_streak,
                );
                // 真的接管过就把"起来过"记下来（关开关才清零）：它是"起来过又断了"与
                // "从来没起来"的唯一区分依据（issue #264：唤醒后宿主重建属于前者）。
                if !snapshot.owned_usages.is_empty() {
                    ever_active = true;
                }
                let after_ms = capture_recover_after_ms(ever_active, snapshot.owned_usages.len());
                // 失效原因只按事实分叉：所有权一个都没拿到 vs 拿得到、但按下的报告层
                // 改写连续缺失（2026-10-14 现场形态）。
                let inactive_reason = if snapshot.owned_usages.is_empty() {
                    "agent_never_acked"
                } else {
                    "voice_synth_no_effect"
                };
                // 界面读的就是这一份：`Active` = 真的接管了，`Inactive` = 开着却没生效
                // （界面据此显示一句用户语言的提示，2026-10-13）。
                capture_health_with_startup_failure(
                    capture_health_for_round(
                        true,
                        true,
                        snapshot.owned_usages.len(),
                        inactive_by_grace,
                    ),
                    startup_failing,
                    snapshot.owned_usages.len(),
                )
                .publish(&capture_health);
                if inactive_by_grace {
                    let inactive_since =
                        *capture_inactive_since.get_or_insert_with(std::time::Instant::now);
                    if !capture_inactive_logged {
                        // hint 说**下一步动作**，不是猜测：这条线断在 PC 内部（助手 ↔ 宿主内
                        // agent），遥控器侧动作对它无效。原文案曾写 `reconnect_remote`
                        // （2026-10-08 同型现场时的判断），2026-10-13 现场证伪——用户在失效
                        // 期间按了多次遥控器，恢复只发生在换新助手实例那一刻（见
                        // Bugs/2026-10-13-rc003-capture-silent-inactive.md）。
                        sayall_windows::gatt_note(format!(
                            "rc003 feature=enhanced-capture action=capture_inactive phase=completed \
                             terminal_result=failed reason={inactive_reason} retryable=true \
                             elapsed_ms={connected_ms} hint=auto_restart_helper {}",
                            bridge_health_summary(&snapshot)
                        ));
                        capture_inactive_logged = true;
                    }
                    let inactive_ms = inactive_since.elapsed().as_millis() as u64;
                    let since_last_ms =
                        capture_recover_last_at.map(|at| at.elapsed().as_millis() as u64);
                    let recovery_grace = capture_recovery_grace_active(
                        snapshot.recovering,
                        snapshot.recovery_age_ms,
                        snapshot.recovery_ended_age_ms,
                    );
                    if !recovery_grace {
                        capture_recovery_wait_logged = false;
                    }
                    if recovery_grace {
                        // 助手正在 `pnputil remove-device` / `scan-devices`，或刚结束、
                        // agent 还在注入/握手：此时 `/end` 会打断恢复，冷却又会拦住下一轮。
                        if !capture_recovery_wait_logged {
                            sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=capture_recover phase=waiting \
                                 reason=helper_device_recovery recovery_age_ms={} \
                                 recovery_ended_age_ms={} grace_ms={} tail_ms={} \
                                 inactive_ms={inactive_ms} {}",
                                snapshot.recovery_age_ms.unwrap_or(0),
                                snapshot.recovery_ended_age_ms.unwrap_or(0),
                                CAPTURE_RECOVER_RECOVERY_GRACE_MS,
                                CAPTURE_RECOVER_RECOVERY_TAIL_MS,
                                bridge_health_summary(&snapshot)
                            ));
                            capture_recovery_wait_logged = true;
                        }
                    } else if capture_should_restart_helper(
                        inactive_ms,
                        since_last_ms,
                        capture_recover_attempts,
                        after_ms,
                    ) {
                        capture_recover_attempts += 1;
                        let attempt = capture_recover_attempts;
                        sayall_windows::gatt_note(format!(
                            "rc003 feature=enhanced-capture action=capture_recover phase=started \
                             reason={inactive_reason} attempt={attempt} inactive_ms={inactive_ms} \
                             after_ms={after_ms} ever_active={ever_active} \
                             next_interval_ms={} {}",
                            capture_recover_interval_ms(attempt),
                            bridge_health_summary(&snapshot)
                        ));
                        // 此刻助手进程活着但拿不到所有权（在它手里这条链路已是死路），
                        // `/end` 清掉它不会误杀正在工作的助手；`/run` 起新实例，新实例
                        // 重新解析宿主 → 注入或接管 → 所有权回来即恢复。
                        //
                        // `/end` 之后要等旧实例真的退出（issue #264：它退得慢，新实例
                        // 会先撞几次端口占用）。拿不到 pid 就照旧直接 `/run`。
                        let previous_helper_pid = snapshot.helper_pid;
                        let restarted = rc003_task::task_stop().and_then(|()| {
                            let exited = wait_helper_exit(
                                previous_helper_pid,
                                CAPTURE_RECOVER_EXIT_WAIT_MS,
                            );
                            sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=capture_recover \
                                 phase=previous_helper_wait terminal_result={} attempt={attempt} \
                                 previous_pid={previous_helper_pid} waited_ms={CAPTURE_RECOVER_EXIT_WAIT_MS}",
                                if exited { "passed" } else { "timeout" }
                            ));
                            rc003_task::task_trigger()
                        });
                        match restarted {
                            Ok(()) => sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=capture_recover \
                                 phase=helper_restarted terminal_result=passed attempt={attempt}"
                            )),
                            Err(error) => sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=capture_recover \
                                 phase=helper_restarted terminal_result=failed attempt={attempt} \
                                 detail={error}"
                            )),
                        }
                        capture_recover_last_at = Some(std::time::Instant::now());
                        // 新助手要重新注入 / 握手：从头计时，别连环干掉刚起来的实例。
                        capture_inactive_since = Some(std::time::Instant::now());
                        capture_recovery_wait_logged = false;
                    }
                } else if capture_inactive_logged && !snapshot.owned_usages.is_empty() {
                    // 只有真的拿回所有权才算恢复。若此时恰好是"用户把增强键全部取消映射"
                    // （target 清空、owned 也为空），记 capture_resumed 同样是假阳性——
                    // 与 0.8.1 的教训同型：判据必须是"确实生效"，不是"失败条件消失"。
                    // `recover_attempts` 让"这次恢复是自愈救回来的"在日志里可判。
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=capture_resumed phase=completed \
                         terminal_result=passed owned_usages={} elapsed_ms={connected_ms} \
                         recover_attempts={capture_recover_attempts}",
                        snapshot.owned_usages.len()
                    ));
                    capture_inactive_logged = false;
                    capture_inactive_since = None;
                    capture_recover_last_at = None;
                    capture_recover_attempts = 0;
                    capture_recovery_wait_logged = false;
                }
                active_seen = true;
                was_connected = true;
                consecutive = 0;
                bridge_unavailable_logged = false;
                // 失效期间提速：15 秒观察窗会让"看到恢复"和"动手重启"都慢半拍。
                let watch_ms = if inactive_by_grace {
                    CAPTURE_WATCH_INACTIVE_MS
                } else {
                    AUTO_TRIGGER_WATCH_MS
                };
                let wake =
                    interruptible_reconcile_sleep(watch_ms, &mut wake_seen, &mut resume_seen);
                if wake == ReconcileWake::Resume {
                    // 唤醒轮单独留一条：现场需要能一眼看出"是系统唤醒叫醒了它"，
                    // 而不是又等满了一整个观察窗。
                    sayall_windows::gatt_note(
                        "rc003 feature=enhanced-capture action=auto_trigger phase=recheck \
                         reason=system_resume"
                            .to_owned(),
                    );
                }
                last_sleep_woken = wake == ReconcileWake::Command;
                last_sleep_resume = wake == ReconcileWake::Resume;
            }
            ReconcileAction::Trigger => {
                bridge_unavailable_logged = false;
                capture_health_with_startup_failure(
                    CaptureHealth::Starting,
                    startup_failing,
                    snapshot.owned_usages.len(),
                )
                .publish(&capture_health);
                if was_connected {
                    // 助手掉线（崩溃 / 宿主重启 / 被系统回收）：重新进入恢复，
                    // 先来一轮快速期。
                    sayall_windows::gatt_note(
                        "rc003 feature=enhanced-capture action=auto_trigger phase=started reason=helper_disconnected"
                            .to_owned(),
                    );
                    was_connected = false;
                    consecutive = 0;
                    // 系统唤醒后的首轮重连保留原宽限锚点（睡眠前捕获是好的，这不是
                    // "新实例首次注入"）；其余掉线照旧重发，等新实例注入完。
                    if !capture_grace_survives_resume(
                        resume_round,
                        ever_active,
                        capture_recover_attempts,
                    ) {
                        connected_since = None;
                    }
                    capture_inactive_logged = false;
                    capture_inactive_since = None;
                    capture_recover_last_at = None;
                    capture_recover_attempts = 0;
                    capture_recovery_wait_logged = false;
                }
                active_seen = true;
                if woken_early {
                    // 刚被唤醒的轮次（2026-10-14 复核）：开关动作本身已及时处理——
                    // enable 命令里已经 `task_trigger` 过，这里立刻再 /run 会在
                    // `IgnoreNew` 下被拒、留下误导性的 failed 行，还会让 consecutive
                    // 提前起算（第 5 轮兜底从 ~50s 提前到 ~25s，可能结束一个慢启动但
                    // 健康的助手）。本轮只作一次观察；真正的重复触发留给下一轮正常节奏。
                    sayall_windows::gatt_note(
                        "rc003 feature=enhanced-capture action=auto_trigger phase=recheck \
                         terminal_result=passed reason=wake"
                            .to_owned(),
                    );
                } else {
                    consecutive += 1;
                    let escalate = auto_trigger_should_escalate(consecutive);
                    let loggable = auto_trigger_attempt_should_log(consecutive);
                    if escalate {
                        // 很可能是上一次任务实例还挂着（`IgnoreNew` 下每次 `/run`
                        // 都被拒）：此刻快照是「桥在监听、没有已连接助手」，
                        // `/end` 清掉当前实例不会误杀正在工作的助手。
                        sayall_windows::gatt_note(format!(
                            "rc003 feature=enhanced-capture action=auto_trigger_escalate phase=started reason=helper_not_connected_after_retries attempt={consecutive}"
                        ));
                        match rc003_task::task_stop() {
                            Ok(()) => sayall_windows::gatt_note(
                                "rc003 feature=enhanced-capture action=auto_trigger_escalate phase=task_ended terminal_result=passed".to_owned(),
                            ),
                            Err(error) => sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=auto_trigger_escalate phase=task_ended terminal_result=failed detail={error}"
                            )),
                        }
                    } else if loggable {
                        sayall_windows::gatt_note(format!(
                            "rc003 feature=enhanced-capture action=auto_trigger phase=trigger attempt={consecutive}"
                        ));
                    }
                    if escalate || loggable {
                        match rc003_task::task_trigger() {
                            Ok(()) => sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=auto_trigger{} phase={} terminal_result=passed attempt={consecutive}",
                                if escalate { "_escalate" } else { "" },
                                if escalate { "retriggered" } else { "triggered" }
                            )),
                            Err(error) => sayall_windows::gatt_note(format!(
                                "rc003 feature=enhanced-capture action=auto_trigger{} phase={} terminal_result=failed attempt={consecutive} detail={error} {}",
                                if escalate { "_escalate" } else { "" },
                                if escalate { "retriggered" } else { "triggered" },
                                bridge_health_summary(&snapshot)
                            )),
                        }
                    } else {
                        // 折叠轮：仍要触发，只是不写日志（防止稳态每 30 秒刷屏；
                        // 每 10 轮的 loggable 轮会把状态与健康摘要写全）。
                        let _ = rc003_task::task_trigger();
                    }
                }
                let wake = interruptible_reconcile_sleep(
                    auto_trigger_retry_delay_ms(consecutive),
                    &mut wake_seen,
                    &mut resume_seen,
                );
                last_sleep_woken = wake == ReconcileWake::Command;
                last_sleep_resume = wake == ReconcileWake::Resume;
            }
        }
    }
}

/// 兜底失败时的桥接对账摘要（纯函数，字段逐一可断言）。
///
/// 存在的理由（2026-10-01 用户现场）：兜底只落一句 `helper_still_not_connected`
/// 时，日志读不出**差在哪一步**——助手根本没连上来、连接到了被拒、还是桥自己
/// 出了问题，三者在那一行里完全相同。摘要把「有没有连接被接受 / 有没有被拒 /
/// 有没有坏行」与相位、端口一起钉在失败行上，一次拉取即可分流。
fn bridge_health_summary(snapshot: &BridgeSnapshot) -> String {
    let phase = match snapshot.phase {
        BridgePhase::Stopped => "stopped",
        BridgePhase::Listening => "listening",
        BridgePhase::Connected => "connected",
        BridgePhase::Failed => "failed",
    };
    format!(
        "bridge_phase={phase} bridge_port={} accepted_total={} denied_total={} replaced_total={} malformed_total={} helper_pid={} voice_frames_missing_streak={}",
        snapshot.port,
        snapshot.accepted_total,
        snapshot.denied_total,
        snapshot.replaced_total,
        snapshot.malformed_total,
        snapshot.helper_pid,
        snapshot.voice_frames_missing_streak
    )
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
    // （"doubao shuru" 58 个按下沿）。修掉计入口径后，被前台判据跳过的键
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

/// 手机遥控按键标题要用“基础映射 + 当前键位方案”的有效结果。
#[tauri::command]
fn get_effective_button_mappings(state: tauri::State<'_, AppState>) -> ButtonMappings {
    state
        .platform
        .phone_remote_button_mapping()
        .map(|runtime| runtime.effective_mappings())
        .unwrap_or_else(|| state.platform.button_mappings())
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
            let saved = settings.save_button_mappings(mappings)?;
            // 持久化成功后热加载到引擎与门控（保存即生效）。
            platform.set_button_mappings(saved.clone());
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
            let saved = settings.replace_button_mappings(ButtonMappings::default())?;
            platform.set_button_mappings(saved.clone());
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
    let result =
        match tauri::async_runtime::spawn_blocking(move || -> Result<Option<u32>, String> {
            let Some(path) =
                sayall_windows::file_dialog::pick_personalized_configuration_export_path()?
            else {
                return Ok(None);
            };
            let outcome = settings.export_personalized_configuration(&path)?;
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
    let result = match tauri::async_runtime::spawn_blocking(
        move || -> Result<ImportCommandOutcome, String> {
            let Some(path) =
                sayall_windows::file_dialog::pick_personalized_configuration_import_path()?
            else {
                return Ok(ImportCommandOutcome::Cancelled);
            };
            Ok(match settings.import_personalized_configuration(&path)? {
                settings::PersonalizedImportResult::Imported(outcome) => {
                    ImportCommandOutcome::Imported(outcome)
                }
                settings::PersonalizedImportResult::UnsupportedVersion => {
                    ImportCommandOutcome::UnsupportedVersion
                }
                settings::PersonalizedImportResult::InvalidFile => {
                    ImportCommandOutcome::InvalidFile
                }
            })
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
            platform.set_button_mappings(outcome.button_mappings.clone());
            platform.set_gain_db(outcome.settings.gain_db);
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
        "shortcut_settings feature=combined_actions action=save phase=requested macro_id={} version={} steps={}",
        definition.macro_id,
        definition.version,
        definition.steps.len()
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
            let mappings = settings.load_button_mappings()?;
            Ok(sayall_windows::send_input::collect_macro_references(
                &macro_id,
                &library.definitions,
                &mappings,
            ))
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
            // 按键绑定联动：引用被删动作的槽位一律改成「未设置」（含级联删除的动作）。
            let mut mappings = settings.load_button_mappings()?;
            let mut cleared = 0usize;
            for removed in &outcome.removed_macro_ids {
                cleared +=
                    sayall_windows::send_input::clear_macro_references(&mut mappings, removed);
            }
            if cleared > 0 {
                let saved_mappings = settings.save_button_mappings(mappings)?;
                platform.set_button_mappings(saved_mappings);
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
        "shortcut_settings feature=combined_actions action=test_definition phase=requested steps={}",
        definition.steps.len()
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
        "enabled={} schema_version={} button_count={} unparsed_button_count={} shortcut_count={shortcut_count} open_app_count={open_app_count} focus_input_count={focus_input_count} common_phrases_count={common_phrases_count} app_switcher_count={app_switcher_count} scroll_count={scroll_count} page_scroll_count={page_scroll_count} mouse_count={mouse_count} macro_count={macro_count} disabled_cell_count={disabled_count} unsupported_count={unsupported_count}",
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
fn pick_custom_app() -> Option<sayall_windows::app_launcher::CustomAppPick> {
    sayall_windows::app_launcher::pick_custom_app()
}

#[tauri::command]
async fn scan_registered_apps() -> Result<Vec<sayall_windows::app_launcher::CustomAppPick>, String>
{
    tauri::async_runtime::spawn_blocking(sayall_windows::registered_apps::scan_registered_apps)
        .await
        .map_err(|error| format!("应用扫描任务失败：{error}"))?
}

#[tauri::command]
fn get_button_mapping_snapshot(
    state: tauri::State<'_, AppState>,
) -> sayall_windows::button_mapping::ButtonMappingSnapshot {
    state.platform.button_mapping_snapshot()
}

/// 在应用主线程（= 录入窗口所在线程）上执行输入区域让位/恢复并取回日志片段。
/// 输入区域按线程生效，必须在窗口线程调用；有界等待防卡命令线程。
fn run_ime_yield_on_window_thread(app: &tauri::AppHandle, task: fn() -> String) -> Option<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(task());
    })
    .ok()?;
    receiver
        .recv_timeout(std::time::Duration::from_millis(500))
        .ok()
}

/// 录入会话开始前微信输入法麦克风的观测基线：start 时取样，stop 时对比，判定
/// "微信输入法语音是否在录入期间被触发"。其语音热键组成键的物理边沿在 RIT 层
/// 即被吞（对低级钩子、Raw Input、GetAsyncKeyState 均不可见，见 2026-09-27 诊断），
/// 语音被触发是零/半截边沿会话中推断用户按了其热键的唯一旁证。
static CAPTURE_MIC_BASELINE: std::sync::OnceLock<std::sync::Mutex<Option<u64>>> =
    std::sync::OnceLock::new();

fn capture_mic_baseline_slot() -> &'static std::sync::Mutex<Option<u64>> {
    CAPTURE_MIC_BASELINE.get_or_init(|| std::sync::Mutex::new(None))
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

#[tauri::command]
fn start_shortcut_capture(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<sayall_windows::send_input::KeyCode>, String> {
    let started = std::time::Instant::now();
    let mic_baseline = sayall_windows::capture_mic_baseline();
    match capture_mic_baseline_slot().lock() {
        Ok(mut guard) => *guard = mic_baseline,
        Err(poisoned) => *poisoned.into_inner() = mic_baseline,
    }
    // 录入期间暂停报告层清键（2026-11-15）：增强捕获可能把同一 WUDFHost 里
    // 笔记本键盘的 Enter / 方向 / Home / 音量等目标 usage 当成遥控器按键清掉，
    // 导致低级键盘钩子完全收不到。录入是前台短会话，遥控器此时不参与；先让
    // 报告层停止清键，stop 时按当前开关与映射恢复。fail-open：失败不影响录入。
    state.platform.set_shortcut_capture_suspension(true);
    sayall_windows::gatt_note(
        "shortcut_capture action=suspend_enhanced_capture phase=requested terminal_result=pending suspended=true"
            .to_owned(),
    );
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=start phase=requested suppression=global_paired_edges capture_mode=main_key_only ime_yield=pending mic_baseline={mic_baseline:?}",
    ));
    // 录入期让位（路线①）：LL 钩子链为 FIFO，输入法钩子先于本应用安装，其语音和弦
    // 的物理边沿到不了本钩子（见 docs/investigations/2026-09-27-ll-hook-chain-order-fifo.md）。
    // 先把录入窗口线程的输入区域切到非 IME 布局，让输入法的和弦判定失效，物理边沿
    // 得以直达本钩子；录入结束（stop）恢复。
    match run_ime_yield_on_window_thread(&app, sayall_windows::suspend_input_method_for_capture) {
        Some(note) => sayall_windows::gatt_note(note),
        None => sayall_windows::gatt_note(
            "capture_ime_yield outcome=unavailable reason=window_thread_timeout".to_owned(),
        ),
    }
    if !sayall_windows::key_gate::set_shortcut_capture_active(true) {
        // 让位已发生但门控不可用：立即恢复布局，避免留下非 IME 输入区域。
        if let Some(note) =
            run_ime_yield_on_window_thread(&app, sayall_windows::restore_input_method_after_capture)
        {
            sayall_windows::gatt_note(note);
        }
        state.platform.set_shortcut_capture_suspension(false);
        sayall_windows::gatt_note(
            "shortcut_capture action=suspend_enhanced_capture phase=rollback suspended=false reason=gate_unavailable"
                .to_owned(),
        );
        sayall_windows::gatt_note(format!(
            "shortcut_capture action=start phase=completed terminal_result=failed error_domain=keyboard_hook error_code=gate_unavailable reason=hook_not_active retryable=true elapsed_ms={}",
            started.elapsed().as_millis()
        ));
        return Err("键盘保护钩子尚未就绪，请稍后重试".to_owned());
    }
    let preheld = sayall_windows::key_gate::take_preheld_capture_keys();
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

/// stop_shortcut_capture 的返回值：前端据此在零/半截边沿会话中推断用户按的是
/// 微信输入法语音热键并引导落盘（"observed" = 触发；"not_observed" = 确认未触发；
/// "unknown" = 观测不可用，不得推断）。
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ShortcutCaptureStopResult {
    wetype_voice: &'static str,
}

#[tauri::command]
fn stop_shortcut_capture(app: tauri::AppHandle) -> ShortcutCaptureStopResult {
    finish_shortcut_capture(&app, "command", None)
}

/// 录入收尾的唯一实现：正常 stop、启动回滚与 watchdog 共用。
///
/// `expected` 为 Some 时用原子 compare-exchange 认领当前代次；认领失败说明
/// 已有新的 start/stop，直接返回、不得停掉新会话。正常 stop 传 None 总是认领。
/// 清理动作本身幂等（`set_shortcut_capture_active(false)` / 恢复目标 / 恢复 IME
/// 均可重复）。
fn finish_shortcut_capture(
    app: &tauri::AppHandle,
    reason: &str,
    expected: Option<u64>,
) -> ShortcutCaptureStopResult {
    if !claim_shortcut_capture_finish(expected) {
        return ShortcutCaptureStopResult {
            wetype_voice: "unknown",
        };
    }
    if reason == "watchdog" {
        sayall_windows::gatt_note(
            "shortcut_capture action=watchdog phase=triggered reason=timeout".to_owned(),
        );
    }
    let mic_baseline = match capture_mic_baseline_slot().lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    let wetype_voice = sayall_windows::capture_mic_verdict(mic_baseline);
    let _ = sayall_windows::key_gate::set_shortcut_capture_active(false);
    if let Some(state) = app.try_state::<AppState>() {
        state.platform.set_shortcut_capture_suspension(false);
    }
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=suspend_enhanced_capture phase=requested suspended=false reason={reason}"
    ));
    // 恢复录入前的输入区域布局（让位撤销，输入法回到该窗口会话）。
    match run_ime_yield_on_window_thread(app, sayall_windows::restore_input_method_after_capture) {
        Some(note) => sayall_windows::gatt_note(note),
        None => sayall_windows::gatt_note(
            "capture_ime_restore outcome=unavailable reason=window_thread_timeout".to_owned(),
        ),
    }
    sayall_windows::gatt_note(format!(
        "shortcut_capture action=stop phase=completed terminal_result=passed reason={reason} pending_key_ups=paired wetype_voice={wetype_voice} {}",
        sayall_windows::key_gate::capture_diagnostics_summary()
    ));
    ShortcutCaptureStopResult { wetype_voice }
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

#[tauri::command]
async fn set_voice_hold_hotkey(
    hotkey: Option<KeyChord>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<KeyChord>, String> {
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

/// 连接页选择的输入工具（微信输入法 / 豆包输入法 / 其他工具）。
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
    /// 用户在连接页/向导里显式选择：允许一次 `tool_select` 对齐。
    UserSelect,
    /// 启动恢复 / 老配置推断：只恢复按下时兜底切换的目标，不做对齐。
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
///
/// `UserSelect` 允许一次“选中即对齐”；`Restore` 只恢复按下语音键时的目标，
/// **绝不能**落到 `set_voice_input_tool`，否则启动失焦会再次触发桌面级切换。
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

/// 保存输入工具并把目标推给平台；`action` 决定是否允许“选中即对齐”。
///
/// 为什么必须分开（Issue #367）：`tool_select` 对齐最终使用
/// `TF_IPPMF_FORSESSION`，官方语义是“Activate this profile for all threads in
/// the current desktop”——会把任务栏、开始菜单、搜索及同桌面其他进程一起切走。
/// 启动恢复或旧配置推断不是用户主动选择，只能恢复按下语音键时的兜底目标，
/// 不能触发这次桌面级切换。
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
            // 用户显式选择：保留 2026-10-03 的“选中即对齐”（自身窗口在前台时
            // 布防，等失焦后再切）。
            |tool| platform.set_voice_input_tool(tool),
            // 启动恢复 / 旧配置推断：只恢复按下语音键时的兜底切换目标。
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

/// 用户在连接页/向导里显式选择输入工具：保存并允许一次选中即对齐。
#[tauri::command]
async fn set_voice_input_tool(
    tool: Option<VoiceInputTool>,
    state: tauri::State<'_, AppState>,
) -> Result<Option<VoiceInputTool>, String> {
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

/// 输入法状态日志（`ime_status`，AGENTS.md「功能点自带日志」口径）：格式与字段
/// 由 `sayall_windows::ime_status_log_line` 单一来源（含单测），这里只负责落盘。
fn log_ime_status(
    action: &str,
    tool: Option<VoiceInputTool>,
    status: &ImeStatus,
    started: std::time::Instant,
) {
    sayall_windows::gatt_note(sayall_windows::ime_status_log_line(
        action,
        tool,
        status,
        started.elapsed().as_millis(),
    ));
}

/// 两个输入法状态命令共用的执行体：读工具 → 在阻塞线程池里取状态 → 落结构化日志。
///
/// 放阻塞线程池而不是主线程：TSF 查询有界但最坏 500ms（查询本身还要
/// 叠加会话切换的重绑等待），Tauri 的同步命令跑在主线程，会卡住 WebView。
/// 任何失败都降级成 `ImeStatus::unavailable()`，命令不报错（界面 fail-open）。
async fn ime_status_command(
    settings: SettingsStore,
    action: &'static str,
    query: fn(Option<VoiceInputTool>) -> ImeStatus,
) -> ImeStatus {
    let started = std::time::Instant::now();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let tool = load_voice_input_tool(&settings);
        (tool, query(tool))
    })
    .await;
    match outcome {
        Ok((tool, status)) => {
            log_ime_status(action, tool, &status, started);
            status
        }
        Err(_) => {
            sayall_windows::gatt_note(format!(
                "ime_status action={action} phase=completed terminal_result=failed tool=unknown detected=false matches_expected=unknown installed_count=0 error_domain=task error_code=join_failed retryable=true elapsed_ms={}",
                started.elapsed().as_millis(),
            ));
            ImeStatus::unavailable()
        }
    }
}

/// 试一下页 / 诊断：当前输入法状态（**只读**，不切换任何输入法）。
///
/// 返回形状（camelCase）：`{ detected, active, installed, expected, matchesExpected }`；
/// `matchesExpected = null` 表示判定不出来（界面不要提示），查询不可用则
/// `detected = false`。
#[tauri::command]
async fn get_ime_status(state: tauri::State<'_, AppState>) -> Result<ImeStatus, String> {
    Ok(ime_status_command(
        state.settings.clone(),
        "queried",
        sayall_windows::ime_status_for,
    )
    .await)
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

/// 第⑤步暂存语音绑定：落回滚快照 + 应用正式配置，并把工具/快捷键推给平台。
///
/// 平台应用与 `restore_voice_input_tool` / `set_voice_hold_hotkey` 同一条链路：
/// 保证第⑤步真实验证时按下语音键就能按 staged 组合触发。这里**不做选中即对齐**
/// ——向导第⑤步是只读检查 + 文字提醒（2026-10-13 定稿）；对齐会切换整个桌面的
/// 输入法（Issue #367）。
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

fn transcript_enabled(state: &AppState) -> bool {
    match state.settings.load_local_transcript_history_enabled() {
        Ok(enabled) => enabled,
        Err(_) => {
            sayall_windows::gatt_note(
                "transcript_settings action=load phase=completed result=failed error_domain=settings error_code=load_failed reason=default_off retryable=true".to_owned(),
            );
            false
        }
    }
}

fn transcript_audio_enabled(state: &AppState) -> bool {
    match state.settings.load_local_original_audio_recording_enabled() {
        Ok(enabled) => enabled,
        Err(_) => {
            sayall_windows::gatt_note(
                "transcript_settings action=load_audio phase=completed result=failed error_domain=settings error_code=load_failed reason=default_off retryable=true".to_owned(),
            );
            false
        }
    }
}

// ---- 回眸「本地 Agent 访问」 ----

#[tauri::command]
fn get_agent_access_snapshot(
    state: tauri::State<'_, AppState>,
) -> agent_access::AgentAccessSnapshot {
    state.agent_access.snapshot()
}

#[tauri::command]
async fn set_agent_access_enabled(
    enabled: bool,
    state: tauri::State<'_, AppState>,
) -> Result<agent_access::AgentAccessSnapshot, agent_access::AgentAccessCommandError> {
    let store = Arc::clone(&state.agent_access);
    tauri::async_runtime::spawn_blocking(move || store.set_enabled(enabled))
        .await
        .map_err(|_| agent_access::AgentAccessCommandError::new("access_update_failed"))?
}

#[tauri::command]
async fn create_agent_authorization(
    display_name: String,
    state: tauri::State<'_, AppState>,
) -> Result<agent_access::CreatedAgentAuthorization, agent_access::AgentAccessCommandError> {
    let store = Arc::clone(&state.agent_access);
    tauri::async_runtime::spawn_blocking(move || store.create_manual(&display_name))
        .await
        .map_err(|_| agent_access::AgentAccessCommandError::new("authorization_failed"))?
}

#[tauri::command]
async fn revoke_agent_authorization(
    client_id: String,
    state: tauri::State<'_, AppState>,
) -> Result<agent_access::AgentAccessSnapshot, agent_access::AgentAccessCommandError> {
    let store = Arc::clone(&state.agent_access);
    tauri::async_runtime::spawn_blocking(move || store.revoke(&client_id))
        .await
        .map_err(|_| agent_access::AgentAccessCommandError::new("revoke_failed"))?
}

#[tauri::command]
async fn connect_agent_client(
    client: agent_access::AgentClientId,
    state: tauri::State<'_, AppState>,
) -> Result<agent_access::AgentAccessSnapshot, agent_access::AgentAccessCommandError> {
    let store = Arc::clone(&state.agent_access);
    tauri::async_runtime::spawn_blocking(move || store.connect(client))
        .await
        .map_err(|_| {
            agent_access::AgentAccessCommandError::for_client("integration_failed", client)
        })?
}

#[tauri::command]
async fn remove_agent_client(
    client: agent_access::AgentClientId,
    state: tauri::State<'_, AppState>,
) -> Result<agent_access::AgentAccessSnapshot, agent_access::AgentAccessCommandError> {
    let store = Arc::clone(&state.agent_access);
    tauri::async_runtime::spawn_blocking(move || store.disconnect(client))
        .await
        .map_err(|_| {
            agent_access::AgentAccessCommandError::for_client(
                "configuration_removal_failed",
                client,
            )
        })?
}

#[tauri::command]
fn get_transcript_history(
    state: tauri::State<'_, AppState>,
) -> transcripts::TranscriptHistorySnapshot {
    state
        .transcripts
        .snapshot(transcript_enabled(&state), transcript_audio_enabled(&state))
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
    sayall_windows::gatt_note(format!(
        "transcript_settings action=save phase=completed result=passed enabled={enabled}"
    ));
    Ok(state
        .transcripts
        .snapshot(enabled, transcript_audio_enabled(&state)))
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
    state
        .platform
        .set_transcript_audio_recording_enabled(enabled);
    sayall_windows::gatt_note(format!(
        "transcript_settings action=save_audio phase=completed result=passed enabled={enabled}"
    ));
    Ok(state
        .transcripts
        .snapshot(transcript_enabled(&state), enabled))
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
    Ok(state
        .transcripts
        .snapshot(transcript_enabled(&state), transcript_audio_enabled(&state)))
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
    Ok(state
        .transcripts
        .snapshot(transcript_enabled(&state), transcript_audio_enabled(&state)))
}

#[tauri::command]
fn delete_transcript_application(
    application_key: String,
    state: tauri::State<'_, AppState>,
) -> Result<transcripts::TranscriptHistorySnapshot, String> {
    state
        .transcripts
        .delete_application(&application_key)
        .map_err(|_| "删除这个应用的回眸记录失败，请稍后重试".to_owned())?;
    sayall_windows::gatt_note(
        "transcript_archive action=delete_application phase=completed result=passed".to_owned(),
    );
    Ok(state
        .transcripts
        .snapshot(transcript_enabled(&state), transcript_audio_enabled(&state)))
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
    Ok(state
        .transcripts
        .snapshot(transcript_enabled(&state), transcript_audio_enabled(&state)))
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
        Some(VoiceInputTool::Wechat) => "wechat",
        Some(VoiceInputTool::Doubao) => "doubao",
        Some(VoiceInputTool::Vokie) => "vokie",
        Some(VoiceInputTool::Typeless) => "typeless",
        Some(VoiceInputTool::Other) => "other",
        None => "unset",
    }
}

/// Vokie 安装 / 运行检测（连接页“选择输入工具”→“Vokie”卡片）。
///
/// `installed` 决定显示官网入口，`running` 决定提示“没有运行”——右键 Alt 冲突的
/// 判据是“在跑”（没运行就不会响应遥控器按键，2026-10-01 Andy 提出的冲突点）。
///
/// 只读：不启动 Vokie、不读它的配置。日志只记结果与命中的判据标签（source），
/// **绝不记路径**（隐私红线）。
#[tauri::command]
async fn get_vokie_installation() -> VokieInstallationSnapshot {
    let result = match tauri::async_runtime::spawn_blocking(sayall_windows::vokie::detect).await {
        Ok(installation) => installation,
        Err(_) => {
            sayall_windows::gatt_note(
                "voice_input_tool feature=vokie_install action=detect phase=completed terminal_result=failed installed=false source=task_failed error_domain=task error_code=join_failed retryable=true"
                    .to_owned(),
            );
            return VokieInstallationSnapshot {
                installed: false,
                running: false,
            };
        }
    };
    sayall_windows::gatt_note(format!(
        "voice_input_tool feature=vokie_install action=detect phase=completed terminal_result=passed installed={} running={} source={}",
        result.installed,
        result.running,
        result.source_label()
    ));
    VokieInstallationSnapshot {
        installed: result.installed,
        running: result.running,
    }
}

/// Typeless 是否正在运行（连接页/向导冲突提示）。
///
/// Typeless 与豆包、Vokie 共用 Right Alt；它运行时豆包收不到语音键。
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
async fn get_typeless_installation() -> TypelessInstallationSnapshot {
    let result = match tauri::async_runtime::spawn_blocking(
        sayall_windows::typeless_process::detect,
    )
    .await
    {
        Ok(installation) => installation,
        Err(_) => {
            sayall_windows::gatt_note(
                    "voice_input_tool feature=typeless_install action=detect phase=completed terminal_result=failed installed=false running=false source=task_failed error_domain=task error_code=join_failed retryable=true"
                        .to_owned(),
                );
            return TypelessInstallationSnapshot {
                installed: false,
                running: false,
            };
        }
    };
    sayall_windows::gatt_note(format!(
        "voice_input_tool feature=typeless_install action=detect phase=completed terminal_result=passed installed={} running={} source={}",
        result.installed,
        result.running,
        result.source_label()
    ));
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
/// 后切去豆包再切回「其他工具」，会退回默认右 Alt）。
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
fn report_frontend_event(report: FrontendDiagnosticEvent) {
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
            let saved_settings = match settings.load() {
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
            // RC003 三键：用户开过开关（设置里 enabled 且任务在系统里）才自动拉起
            // 助手。默认关闭——开关是用户的选择，持久化在设置里，而不是拿
            // 「任务装没装」当状态。
            //
            // 对账兜底：授权**跨升级保留**、随卸载撤销（2026-09-27 Andy 拍板，
            // 取代 2026-09-24「不跨安装保留」）。升级不写「需重新授权」标记，
            // 幸存的计划任务承载授权——启动对账通过，开关保持原状态，助手由
            // 本对账自动拉起。仍要回落为关闭的两种情况：卸载/重装留下的标记
            // （卸载器写入），以及任务意外缺失。用户重新打开时 enable 会强制
            // 重装任务（必弹 UAC）并清除标记。
            //
            // 实际触发放在 platform 创建之后（见下方常驻对账的启动）：bridge 的
            // 描述文件（命名管道 + 兼容端口 + 令牌）由 platform 创建时写出，
            // **先触发助手再写描述文件**会让助手读到上一轮主程序的过期端口，
            // 从此永远连不上（2026-09-27 真机复盘，「正在启动」永不结束的成因之一）。
            //
            // 这里只做**授权对账**：卸载标记在 / 任务缺失 → 记录原因；
            // 是否触发不在这里定死——常驻对账每轮自己重读设置与桥接快照
            // （2026-10-04 起，见 rc003_auto_trigger_reconcile）。
            // Phase 3 设置拆分（2026-12-05）：授权对账**不再回落持久化意图**——
            // 「全按键支持」开关保持用户的选择，只在界面说明"需要重新确认授权"。
            // 旧行为（save false）会让升级后的用户以为功能被移除了（issue #264），
            // 也让与 Helper 无关的 ETW 三键路径被连坐关闭。
            let capture_revoked =
                Arc::new(std::sync::atomic::AtomicU8::new(CaptureRevoke::None as u8));
            #[cfg(windows)]
            if saved_settings.rc003_capture_enabled {
                let reauth_required = rc003_task::reauth_required();
                let task_installed = rc003_task::task_installed();
                // 架构 / 载荷前置：本机原生架构没有对应的助手与 Gadget 时，助手路径
                // 永远连不上（Issue #206：x64 助手对 ARM64 宿主）。意图保留，界面据
                // get_capture_support 与下方原因说明不可用；不做任何重试。
                let support = rc003_task::capture_support();
                // 任务摘要：即使不回落也要落一行，否则"任务存在但助手不启动"的
                // 现场只能靠反复试；字段只输出布尔/枚举，不输出路径或设备身份。
                let helper_path = rc003_task::locate_helper_exe();
                let task_snapshot = helper_path.as_deref().and_then(|helper| {
                    rc003_task::task_snapshot(helper, &support.helper_expected, task_installed)
                });
                let bool_text = |value: Option<bool>| match value {
                    Some(true) => "true",
                    Some(false) => "false",
                    None => "unknown",
                };
                sayall_windows::gatt_note(format!(
                    "rc003 feature=enhanced-capture action=reconcile task_installed={task_installed} helper_path_known={} task_command_present={} task_command_exists={} task_command_matches={} task_file_matches={} task_enabled={} task_logon_type={} task_run_level={} task_power_policy={}",
                    helper_path.is_some(),
                    bool_text(task_snapshot.as_ref().map(|snapshot| snapshot.command_present)),
                    bool_text(task_snapshot.as_ref().map(|snapshot| snapshot.command_exists)),
                    bool_text(task_snapshot.as_ref().and_then(|snapshot| snapshot.command_matches)),
                    bool_text(task_snapshot.as_ref().and_then(|snapshot| snapshot.target_file_matches)),
                    bool_text(task_snapshot.as_ref().and_then(|snapshot| snapshot.enabled)),
                    task_snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.logon_type.as_deref())
                        .unwrap_or("unknown"),
                    task_snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.run_level.as_deref())
                        .unwrap_or("unknown"),
                    bool_text(task_snapshot.as_ref().and_then(|snapshot| snapshot.power_policy)),
                ));
                if !support.available {
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=reconcile phase=completed terminal_result=not_effective reason={} native_arch={} helper_expected={}",
                        support.reason.as_deref().unwrap_or("unavailable"),
                        support.native_arch,
                        support.helper_expected
                    ));
                    CaptureRevoke::Unsupported.publish(&capture_revoked);
                } else if task_snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.target_file_matches)
                    == Some(false)
                {
                    // 计划任务指向的是**另一个架构**的助手（覆盖安装保留了旧版注册的任务，
                    // 2026-10-07 报障人 ARM64 实测）：启动自动拉起会去跑它，架构闸门会拦下，
                    // 但界面要空转约 25 秒才失败。这里回落开关，等用户拨一次开关重建任务——
                    // 重装任务要提权，不在启动时擅自弹 UAC（与"每次开启都重新授权"同源）。
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=reconcile phase=completed terminal_result=not_effective reason=task_target_mismatch expected_helper={}",
                        support.helper_expected
                    ));
                    CaptureRevoke::TaskTargetMismatch.publish(&capture_revoked);
                } else if let Some(issue) = task_snapshot.as_ref().and_then(|snapshot| snapshot.issue())
                {
                    // 任务存在、目标文件名也对，但命令路径已失效 / 任务被停用 /
                    // 登录类型或运行级别不再是助手注册时的形态（2026-11-25 保留数据
                    // 升级现场）。`schtasks /run` 仍可能返回成功，助手却不会出现；
                    // 回落开关并让用户拨一次重建，不能继续静默空转。
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=reconcile phase=completed terminal_result=not_effective reason={} command_present={} command_exists={} command_matches={} task_enabled={} logon_type={} run_level={}",
                        issue.as_str(),
                        bool_text(task_snapshot.as_ref().map(|snapshot| snapshot.command_present)),
                        bool_text(task_snapshot.as_ref().map(|snapshot| snapshot.command_exists)),
                        bool_text(task_snapshot.as_ref().and_then(|snapshot| snapshot.command_matches)),
                        bool_text(task_snapshot.as_ref().and_then(|snapshot| snapshot.enabled)),
                        task_snapshot
                            .as_ref()
                            .and_then(|snapshot| snapshot.logon_type.as_deref())
                            .unwrap_or("unknown"),
                        task_snapshot
                            .as_ref()
                            .and_then(|snapshot| snapshot.run_level.as_deref())
                            .unwrap_or("unknown"),
                    ));
                    CaptureRevoke::TaskUnusable.publish(&capture_revoked);
                } else if task_snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.power_policy)
                    == Some(false)
                {
                    // 旧版任务带电池策略（`schtasks /create` 命令行形态固定写 true，
                    // 2026-10-13 issue #206 第三轮报障人对照实验定位）：电池供电时
                    // 调度器静默拦截任务动作，助手永远起不来。新版本用 XML 注册并显式
                    // 关闭；旧任务同样回落开关，等用户拨一次开关重建（重装要提权）。
                    sayall_windows::gatt_note(
                        "rc003 feature=enhanced-capture action=reconcile phase=completed terminal_result=not_effective reason=task_power_policy_mismatch expected=battery_flags_off".to_owned(),
                    );
                    CaptureRevoke::TaskPowerPolicyMismatch.publish(&capture_revoked);
                } else if reauth_required || !task_installed {
                    // 回落必须落诊断日志：开关在此被静默拉低，只打 stderr
                    // 意味着现场无法取证「回落有没有发生」（2026-09-28 复验
                    // 复盘的取证盲区）。reason 只陈述两个探针能支撑的结论。
                    sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=reconcile phase=completed terminal_result=not_effective reason={} reauth_required={reauth_required} task_installed={task_installed}",
                        if reauth_required {
                            "reauth_marker_present"
                        } else {
                            "task_missing"
                        }
                    ));
                    CaptureRevoke::publish(
                        if reauth_required {
                            CaptureRevoke::ReauthMarker
                        } else {
                            CaptureRevoke::TaskMissing
                        },
                        &capture_revoked,
                    );
                }
                // Phase 3（2026-12-05）：授权记录与实际配置对账——注册表被还原/清理
                // （或写入从未成功）时同步撤销授权记录，生产门控保持关闭。
                if saved_settings.rc003_etw_config_authorized
                    && !sayall_windows::bthport_etw::read_registry_state().configured()
                {
                    let _ = settings.save_rc003_etw_config_authorized(false);
                    sayall_windows::gatt_note(
                        "rc003 feature=etw-config action=reconcile phase=completed terminal_result=revoked reason=registry_not_configured"
                            .to_owned(),
                    );
                }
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
            // Phase 3（2026-12-05）：三键 ETW 生产门控——意图/授权/注册表就绪
            // 三者独立记录，全部成立才启动生产采集（与 Helper 授权无关；门禁
            // 环境变量在场时不重复启动）。门控关闭只落原因日志，等向导/设置接线。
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
            // 授权对账可能已把持久化意图回落为 false，因此这里重新读取最终值，
            // 不使用 setup 开头那份可能已经过期的 saved_settings。
            let capture_enabled = settings
                .load()
                .map(|settings| settings.rc003_capture_enabled)
                .unwrap_or(false);
            platform.set_enhanced_capture_enabled(capture_enabled);

            // 开关为开时清掉上一次“开关为关”的启动清理留下的停用信号；本次
            // 启动自动拉起不经过 enable_capture，必须在这里补清，否则助手一
            // 启动就会自行退出。
            // 仿真构建只走脚本信号，不碰真实的停用信号文件/助手；避免开发机
            // 跑走查时把正在使用的正式助手停掉。
            #[cfg(all(windows, not(feature = "runtime-simulation")))]
            if capture_enabled {
                match rc003_task::clear_stop_signal() {
                    Ok(removed) => sayall_windows::gatt_note(format!(
                        "rc003 feature=enhanced-capture action=clear_stop_signal phase=completed terminal_result=passed removed={removed} reason=switch_on_at_startup"
                    )),
                    Err(_) => sayall_windows::gatt_note(
                        "rc003 feature=enhanced-capture action=clear_stop_signal phase=completed terminal_result=failed reason=switch_on_at_startup error_domain=fs error_code=delete_failed retryable=true".to_owned(),
                    ),
                }
            }

            // 助手自动恢复的**常驻对账**（2026-10-04 起：设备晚到、助手掉线都
            // 要能自愈，见 rc003_auto_trigger_reconcile 的注释）。启动点必须在
            // platform 之后：描述文件已写出，助手读到的端口/令牌一定是本轮的
            // （2026-09-27 真机复盘）；开关关闭时它只安静等待用户意图变化。
            // 「全按键支持」实际生效状态（界面用：开关开着 ≠ 生效；2026-10-13）：
            // 常驻对账线程是唯一的判据来源，它发布、界面只读。
            let capture_health =
                Arc::new(std::sync::atomic::AtomicU8::new(CaptureHealth::Off as u8));
            // 「开着但没生效」的原因（2026-10-27）：只在 inactive 时被界面读取，
            // 用来决定说"关掉再打开"还是"别的程序占着它的东西"。
            let capture_unavailable =
                Arc::new(std::sync::atomic::AtomicU8::new(CaptureUnavailable::None as u8));
            #[cfg(windows)]
            {
                let platform_for_trigger = Arc::clone(&platform);
                let settings_for_trigger = settings.clone();
                let health_for_trigger = Arc::clone(&capture_health);
                let unavailable_for_trigger = Arc::clone(&capture_unavailable);
                std::thread::spawn(move || {
                    rc003_auto_trigger_reconcile(
                        platform_for_trigger,
                        settings_for_trigger,
                        health_for_trigger,
                        unavailable_for_trigger,
                    );
                });
            }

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
            if let Some(device_id) = saved_settings.selected_remote_id {
                if let Err(error) = platform.restore_remote(device_id) {
                    eprintln!(
                        "恢复已保存的小米语音遥控器失败：{}",
                        error.into_public()
                    );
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
            //
            // 启动恢复**不做**“选中即对齐”（Issue #367）：对齐最终使用
            // `TF_IPPMF_FORSESSION`，会切换当前桌面的所有线程（任务栏、开始菜单、
            // 搜索及同桌面其他进程）；开机后用户还没按语音键就把默认输入法切走，
            // 是不可接受的副作用。这里只恢复按下语音键时的兜底目标。
            match settings.load() {
                Ok(loaded) => {
                    sayall_windows::gatt_note(format!(
                        "shortcut_settings feature=voice_input_tool action=restore phase=completed terminal_result=passed tool={}",
                        voice_input_tool_name(loaded.voice_input_tool)
                    ));
                    platform.restore_voice_input_tool(loaded.voice_input_tool);
                }
                Err(error) => {
                    sayall_windows::gatt_note(
                        "shortcut_settings feature=voice_input_tool action=restore phase=completed terminal_result=failed error_domain=settings error_code=load_failed reason=cold_start_fallback retryable=true".to_owned(),
                    );
                    eprintln!("{error}");
                }
            }

            // 开关为关时清掉上一轮可能仍存活的助手（2026-12-03）。
            //
            // 放在快捷键/工具装载之后：`release_stuck_synth_before_startup_reap`
            // 要靠当前「按住说话快捷键」判断是否需要补发一次 Alt 抬起。上一次
            // 应用被强杀/崩溃时若合成键还按着，助手退出后没有任何东西还能改写
            // HID 报告，修饰键会永久留在 OS 键态（键盘打不出字）。
            //
            // 助手带 `--follow-app`，应用快速重启时它会在桥接断连宽限期内继续
            // 存活并重连；只清捕获目标不会关掉语音键报告层合成，豆包在“开关
            // 关闭”状态下仍能收到右 Alt。启动时补一次停止信号，让“关闭”真正
            // 回到 legacy 路径。见 Bugs/2026-12-03-switch-off-residual-voice-synth.md。
            // 仿真构建只走脚本信号，不碰真实的停用信号文件/助手；避免开发机
            // 跑走查时把正在使用的正式助手停掉。
            #[cfg(all(windows, not(feature = "runtime-simulation")))]
            if !capture_enabled {
                // 与关闭路径同义，但日志 trigger 用 startup_reap。
                platform.release_stuck_synth_before_startup_reap();
                let outcome = rc003_task::reap_residual_helper();
                sayall_windows::gatt_note(if outcome.is_ok() {
                    "rc003 feature=enhanced-capture action=reap_residual_helper phase=completed terminal_result=passed reason=switch_off_at_startup".to_owned()
                } else {
                    "rc003 feature=enhanced-capture action=reap_residual_helper phase=completed terminal_result=failed reason=switch_off_at_startup error_domain=fs error_code=write_failed retryable=true".to_owned()
                });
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
            // 本地 Agent 访问：授权状态独立于 settings.json（安装生命周期会哈希断言设置文件）。
            let agent_access_root =
                agent_access::AgentAccessStore::default_root().unwrap_or_else(|_| {
                    sayall_windows::gatt_note(
                        "agent_access action=resolve_root phase=completed result=fallback reason=localappdata_unavailable"
                            .to_owned(),
                    );
                    app.path()
                        .app_local_data_dir()
                        .unwrap_or_else(|_| std::env::temp_dir())
                        .join("SayAll")
                        .join("mcp")
                        .join("v1")
                });
            let agent_access_store =
                Arc::new(agent_access::AgentAccessStore::new(agent_access_root));
            let capture_store = Arc::clone(&transcript_store);
            let capture_app = app.handle().clone();
            platform.set_transcript_capture_sink(Arc::new(
                move |capture: sayall_windows::transcript_capture::CapturedTranscript| {
                    let store = Arc::clone(&capture_store);
                    let app = capture_app.clone();
                    std::thread::spawn(move || {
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
            platform.set_transcript_audio_recording_finished_sink(Arc::new(move |session_id| {
                let _ = recording_app.emit(
                    "transcript-recording-finished",
                    transcripts::TranscriptRecordingFinishedEvent { session_id },
                );
            }));
            platform.set_transcript_capture_enabled(
                saved_settings.local_transcript_history_enabled,
            );
            platform.set_transcript_audio_recording_enabled(
                saved_settings.local_original_audio_recording_enabled,
            );

            // 版本号唯一来源是 tauri.conf.json；私有会员/匿名上传组件必须拿到
            // 同一个 package_info 值，不能再用编译期 CARGO_PKG_VERSION（占位 0.0.0）。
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

            app.manage(AppState {
                platform,
                settings,
                usage,
                capture_health,
                capture_unavailable,
                membership: membership_runtime,
                phone_remote: phone_remote_runtime,
                capture_revoked,
                pending_update: std::sync::Mutex::new(None),
                update_completed_version: std::sync::Mutex::new(
                    completed_update.then(|| app.package_info().version.to_string()),
                ),
                transcripts: transcript_store,
                agent_access: agent_access_store,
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
            {
                let handle = app.handle().clone();
                sayall_windows::app_launcher::set_self_show_sync(move || {
                    if let Some(window) = main_window(&handle) {
                        let _ = window.show();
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
                // 会员组件回到前台时刷新（2026-10-15）：节流由私有实现负责，
                // 公开实现是 no-op，不产生任何后台活动。
                if window.label() == "main" {
                    if let Some(state) = window.app_handle().try_state::<AppState>() {
                        state.membership.on_foreground();
                    }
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
                    if let Some(state) = window.app_handle().try_state::<AppState>() {
                        state.platform.align_ime_after_tool_selection();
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
        open_membership_link,
        open_membership_external_url,
        get_system_accent_color,
        get_diagnostic_report,
        open_log_directory,
        open_windows_settings,
        hide_main_window,
        hide_main_window_from_title_bar,
        show_recommendations,
        retry_recommendations,
        update_recommendations_accent,
        hide_recommendations,
        open_recommendations_website,
        go_back_recommendations,
        scan_paired_remotes,
        get_connection_snapshot,
        connect_remote,
        disconnect_remote,
        list_audio_endpoints,
        get_audio_snapshot,
        select_audio_endpoint,
        get_raw_input_snapshot,
        get_rc003_bridge_snapshot,
        get_rc003_task_status,
        get_capture_support,
        get_rc003_etw_status,
        enable_rc003_capture,
        disable_rc003_capture,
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
        test_button_mapping,
        learn_focus_target,
        learn_focus_point,
        macro_references,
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
        scan_registered_apps,
        get_button_mapping_snapshot,
        start_shortcut_capture,
        stop_shortcut_capture,
        get_send_input_snapshot,
        get_voice_hold_hotkey,
        set_voice_hold_hotkey,
        get_voice_input_tool,
        set_voice_input_tool,
        restore_voice_input_tool,
        get_lock_mapping_selection,
        set_lock_mapping_selection,
        get_ime_status,
        get_gain_db,
        set_gain_db,
        get_agent_access_snapshot,
        set_agent_access_enabled,
        create_agent_authorization,
        revoke_agent_authorization,
        connect_agent_client,
        remove_agent_client,
        get_transcript_history,
        set_transcript_history_enabled,
        set_transcript_audio_recording_enabled,
        get_transcript_audio,
        export_transcript_audio,
        delete_transcript_recording,
        delete_transcript,
        delete_transcript_application,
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
        get_onboarding_state,
        save_onboarding_step,
        restart_onboarding,
        complete_onboarding,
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
        open_membership_link,
        open_membership_external_url,
        get_system_accent_color,
        get_diagnostic_report,
        open_log_directory,
        open_windows_settings,
        hide_main_window,
        hide_main_window_from_title_bar,
        show_recommendations,
        retry_recommendations,
        update_recommendations_accent,
        hide_recommendations,
        open_recommendations_website,
        go_back_recommendations,
        scan_paired_remotes,
        get_connection_snapshot,
        connect_remote,
        disconnect_remote,
        list_audio_endpoints,
        get_audio_snapshot,
        select_audio_endpoint,
        get_raw_input_snapshot,
        get_rc003_bridge_snapshot,
        get_rc003_task_status,
        get_capture_support,
        get_rc003_etw_status,
        enable_rc003_capture,
        disable_rc003_capture,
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
        test_button_mapping,
        learn_focus_target,
        learn_focus_point,
        macro_references,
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
        scan_registered_apps,
        get_button_mapping_snapshot,
        start_shortcut_capture,
        stop_shortcut_capture,
        get_send_input_snapshot,
        get_voice_hold_hotkey,
        set_voice_hold_hotkey,
        get_voice_input_tool,
        set_voice_input_tool,
        restore_voice_input_tool,
        get_lock_mapping_selection,
        set_lock_mapping_selection,
        get_ime_status,
        get_gain_db,
        set_gain_db,
        get_agent_access_snapshot,
        set_agent_access_enabled,
        create_agent_authorization,
        revoke_agent_authorization,
        connect_agent_client,
        remove_agent_client,
        get_transcript_history,
        set_transcript_history_enabled,
        set_transcript_audio_recording_enabled,
        get_transcript_audio,
        export_transcript_audio,
        delete_transcript_recording,
        delete_transcript,
        delete_transcript_application,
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
        get_onboarding_state,
        save_onboarding_step,
        restart_onboarding,
        complete_onboarding,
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
        report_frontend_event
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

    /// Issue #367 的回归锁：启动恢复/旧配置推断走 `Restore` 时，绝不能调用
    /// `set_voice_input_tool`（后者会布防 `tool_select`，失焦后用
    /// `TF_IPPMF_FORSESSION` 切换整个桌面）。用两个回调直接钉住分发，
    /// 不依赖 Tauri 运行时或真实 TSF。
    #[test]
    fn restoring_voice_tool_write_never_uses_the_alignment_setter() {
        let calls = std::cell::RefCell::new(Vec::new());
        apply_voice_tool_write(
            VoiceToolWriteAction::Restore,
            Some(VoiceInputTool::Wechat),
            |_| calls.borrow_mut().push("set"),
            |tool| {
                calls.borrow_mut().push(match tool {
                    Some(VoiceInputTool::Wechat) => "restore:wechat",
                    _ => "restore:other",
                });
            },
        );
        assert_eq!(*calls.borrow(), vec!["restore:wechat"]);
    }

    /// 反向锁：用户显式选择工具时仍必须走 `set`，保留 2026-10-03 的
    /// “选中即对齐”（Issue #367 只禁止启动/推断路径触发）。
    #[test]
    fn user_selection_voice_tool_write_still_uses_the_alignment_setter() {
        let calls = std::cell::RefCell::new(Vec::new());
        apply_voice_tool_write(
            VoiceToolWriteAction::UserSelect,
            Some(VoiceInputTool::Doubao),
            |tool| {
                calls.borrow_mut().push(match tool {
                    Some(VoiceInputTool::Doubao) => "set:doubao",
                    _ => "set:other",
                });
            },
            |_| calls.borrow_mut().push("restore"),
        );
        assert_eq!(*calls.borrow(), vec!["set:doubao"]);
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

    fn snapshot_with_phase(phase: BridgePhase) -> BridgeSnapshot {
        BridgeSnapshot {
            phase,
            ..Default::default()
        }
    }

    /// 自动拉起的单轮判定（2026-09-27 真机回归）：判据必须是**桥接快照**
    /// 而非触发命令的退出码——`/run` 成功但助手读了过期描述文件时，桥
    /// 停在 listening，只有快照能区分「还在等」与「已连上」。
    #[test]
    fn auto_trigger_check_routes_by_bridge_phase() {
        assert_eq!(
            classify_auto_trigger(&snapshot_with_phase(BridgePhase::Connected)),
            AutoTriggerCheck::Connected
        );
        assert_eq!(
            classify_auto_trigger(&snapshot_with_phase(BridgePhase::Listening)),
            AutoTriggerCheck::Retry
        );
        // failed（端口占用）与 stopped（非 Windows/仿真）下重试无意义，
        // 尤其不能在 runtime-simulation 的 CI 里去碰真实的计划任务。
        assert_eq!(
            classify_auto_trigger(&snapshot_with_phase(BridgePhase::Failed)),
            AutoTriggerCheck::Abort
        );
        assert_eq!(
            classify_auto_trigger(&snapshot_with_phase(BridgePhase::Stopped)),
            AutoTriggerCheck::Abort
        );
    }

    /// 「桥连上」不等于「捕获生效」（2026-10-08 现场：卸载残留的旧世代 tap 让 agent
    /// 永远握不上手，界面显示"已开启"、三键与语音键全断，而日志里只有一条成功）。
    /// 判据：下发过捕获目标 + agent 一个都没接管 + 过了宽限 ⇒ 判捕获未生效。
    #[test]
    fn capture_inactive_needs_targets_without_ownership_after_grace() {
        assert!(capture_inactive_due_to_missing_ownership(
            3, 0, 20_000, 20_000
        ));
        assert!(capture_inactive_due_to_missing_ownership(
            3, 0, 60_000, 20_000
        ));
        // 宽限内不算：助手刚连上、agent 还在握手。
        assert!(!capture_inactive_due_to_missing_ownership(
            3, 0, 19_999, 20_000
        ));
        // agent 已接管 ⇒ 正常，不报。
        assert!(!capture_inactive_due_to_missing_ownership(
            3, 3, 60_000, 20_000
        ));
        // 没有下发目标（用户没映射增强键）⇒ 不适用，不许误报。
        assert!(!capture_inactive_due_to_missing_ownership(
            0, 0, 60_000, 20_000
        ));
    }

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

    #[test]
    fn capture_restarts_helper_only_after_inactive_grace_and_throttled() {
        let patient = CAPTURE_RECOVER_AFTER_MS;
        // 还没到阈值：不动。
        assert!(!capture_should_restart_helper(59_999, None, 0, patient));
        // 到阈值且从未重来过：动。
        assert!(capture_should_restart_helper(60_000, None, 0, patient));
        // 距上次重来太近：不动（新助手要重新注入 / 握手）。
        assert!(!capture_should_restart_helper(
            120_000,
            Some(59_999),
            1,
            patient
        ));
        assert!(capture_should_restart_helper(
            120_000,
            Some(60_000),
            1,
            patient
        ));
        // 连续多次无效后降速：同样的"失效很久"不再允许 60 秒一次的快速间隔。
        assert!(!capture_should_restart_helper(
            400_000,
            Some(60_000),
            3,
            patient
        ));
        assert!(capture_should_restart_helper(
            400_000,
            Some(300_000),
            3,
            patient
        ));
        // 快速档同样受"防抖间隔"约束：第一次动手后不会在 8 秒内再掀一次桌子。
        let fast = CAPTURE_RECOVER_AFTER_RELAPSE_MS;
        assert!(capture_should_restart_helper(fast, None, 0, fast));
        assert!(!capture_should_restart_helper(
            fast * 2,
            Some(fast),
            1,
            fast
        ));
        // 分档常量钉住（前几次快速、之后慢速）。
        assert_eq!(
            capture_recover_interval_ms(0),
            CAPTURE_RECOVER_MIN_INTERVAL_MS
        );
        assert_eq!(
            capture_recover_interval_ms(2),
            CAPTURE_RECOVER_MIN_INTERVAL_MS
        );
        assert_eq!(capture_recover_interval_ms(3), CAPTURE_RECOVER_STEADY_MS);
        // 阈值本身必须大于「宽限 + 观察间隔」，否则会在助手还在握手时就动手。
        assert!(CAPTURE_RECOVER_AFTER_MS > AUTO_TRIGGER_CAPTURE_GRACE_MS);
        assert!(CAPTURE_RECOVER_AFTER_MS >= AUTO_TRIGGER_WATCH_MS);
    }

    /// 启动对账"为什么把开关关掉"的发布通道（issue #264 附加观察甲）。
    ///
    /// 判据只此一处：界面只问"有没有原因"，原因 token 只进日志与诊断串。
    #[test]
    fn capture_revoke_round_trips_through_the_published_slot() {
        let slot = std::sync::atomic::AtomicU8::new(0);
        assert_eq!(CaptureRevoke::current(&slot), CaptureRevoke::None);
        for revoke in [
            CaptureRevoke::TaskMissing,
            CaptureRevoke::ReauthMarker,
            CaptureRevoke::TaskTargetMismatch,
            CaptureRevoke::TaskPowerPolicyMismatch,
            CaptureRevoke::Unsupported,
            CaptureRevoke::TaskUnusable,
        ] {
            revoke.publish(&slot);
            assert_eq!(CaptureRevoke::current(&slot), revoke);
            assert_ne!(revoke.as_str(), "none", "有原因就必须给出 token");
        }
        // 未知编码按"没发生"处理：界面一个字都不显示，绝不猜原因。
        slot.store(200, Ordering::Relaxed);
        assert_eq!(CaptureRevoke::current(&slot), CaptureRevoke::None);
        // 重新开启成功后回到 none（界面提示随之消失）。
        CaptureRevoke::None.publish(&slot);
        assert_eq!(CaptureRevoke::current(&slot).as_str(), "none");
    }

    /// `/end` 之后等旧助手退出：必须有上限，且读不到 pid 不白等（issue #264 小项）。
    #[cfg(windows)]
    #[test]
    fn helper_exit_wait_is_bounded_and_reads_liveness() {
        // 本进程一定活着：等不到，但必须在上限附近返回 false（不能挂住对账线程）。
        let started = std::time::Instant::now();
        assert!(!wait_helper_exit(std::process::id(), 120));
        assert!(started.elapsed() >= std::time::Duration::from_millis(100));
        // 进程号 0 = 读不到 pid：直接放行，不白等。
        let started = std::time::Instant::now();
        assert!(wait_helper_exit(0, 5_000));
        assert!(started.elapsed() < std::time::Duration::from_millis(200));
        // 不存在的进程号：立刻判"已退出"。
        assert!(wait_helper_exit(0xFFFF_FFFE, 500));
    }

    /// 界面读的「实际生效状态」按**所有权**判，不按开关位置（2026-10-13 现场：
    /// 开关显示已开启、功能静默失效 2.5 天）。界面只在 `inactive` 时显示提示，
    /// 所以这一档的边界必须钉死：`active` 要有所有权、`starting` 不给文案。
    #[test]
    fn capture_health_reflects_ownership_not_switch_position() {
        // 开关关着：off（对账 standby）。
        assert_eq!(
            capture_health_for_round(false, true, 12, true),
            CaptureHealth::Off
        );
        // 真接管：active。
        assert_eq!(
            capture_health_for_round(true, true, 12, false),
            CaptureHealth::Active
        );
        // 「没生效」优先于「有所有权」：所有权只说明三键接管成立；报告层合成的
        // 按下生效判定失败时（2026-10-14），功能其实没生效，界面必须显示提示。
        assert_eq!(
            capture_health_for_round(true, true, 12, true),
            CaptureHealth::Inactive
        );
        // 有目标、过宽限仍没人接管：inactive（界面此时才显示提示）。
        assert_eq!(
            capture_health_for_round(true, true, 0, true),
            CaptureHealth::Inactive
        );
        // 助手刚连上、还在宽限内：starting（不显示文案）。
        assert_eq!(
            capture_health_for_round(true, true, 0, false),
            CaptureHealth::Starting
        );
        // 助手没连上 / 桥不在监听：starting。
        assert_eq!(
            capture_health_for_round(true, false, 0, true),
            CaptureHealth::Starting
        );
        // 发布 → 读取往返，且 token 与前端 `Rc003CaptureHealth` 逐字对应。
        let slot = std::sync::atomic::AtomicU8::new(0);
        CaptureHealth::Inactive.publish(&slot);
        assert_eq!(CaptureHealth::current(&slot), CaptureHealth::Inactive);
        assert_eq!(CaptureHealth::current(&slot).as_str(), "inactive");
        assert_eq!(CaptureHealth::Off.as_str(), "off");
        assert_eq!(CaptureHealth::Starting.as_str(), "starting");
        assert_eq!(CaptureHealth::Active.as_str(), "active");
    }

    /// 助手反复「连上就走」必须能被累计接受次数识别（issue #291）。
    ///
    /// 现场形态：助手每轮启动 → 握手成功 → 因端口绑不上退出，对账在
    /// `Connected → Trigger` 之间横跳，`consecutive` 每次归零（既到不了兜底轮，
    /// 也永远过不了 20 s 生效宽限），界面于是长期停在"不显示文案"的 `starting`。
    #[test]
    fn helper_accept_streak_detects_startup_that_never_takes_ownership() {
        // 正常启动：第一次被接受就拿到所有权 → 计数必须归零。这也是阳性对照：
        // 若这里不为 0，说明判据只看"有没有增长"，会把健康启动报成失败。
        assert_eq!(advance_helper_accept_streak(0, 0, 1, 3), (0, 1));
        // 反复失败：每轮增长一次，所有权始终为空。
        let (streak, seen) = advance_helper_accept_streak(0, 0, 1, 0);
        assert_eq!((streak, seen), (1, 1));
        let (streak, seen) = advance_helper_accept_streak(streak, seen, 2, 0);
        assert_eq!((streak, seen), (2, 2));
        // 两轮还不够：这是"助手慢启动中"与"根本没起来"的边界。
        assert!(!helper_startup_failing(2));
        let (streak, seen) = advance_helper_accept_streak(streak, seen, 3, 0);
        assert_eq!((streak, seen), (3, 3));
        assert!(helper_startup_failing(streak));
        // 一旦接管过（任何所有权），失败史必须清零：否则提示会挂在恢复之后。
        assert_eq!(advance_helper_accept_streak(streak, seen, 4, 3), (0, 4));
        // 桥重启让累计值回退：只跟基线、不清计数，否则永远攒不到阈值。
        assert_eq!(advance_helper_accept_streak(2, 9, 4, 0), (2, 4));
        // 同一个累计值重复观察不重复计数（对账每轮都会读同一个快照）。
        assert_eq!(advance_helper_accept_streak(1, 5, 5, 0), (1, 5));
    }

    /// 2026-11-25：助手一次都没连上（accepted_total 恒 0、没有任何 [ENV]/[APP-BRIDGE]）
    /// 时，接受次数判据永远不触发；必须看连续触发轮数，否则界面永远停在 starting
    /// （不显示文案），用户只看到"开关开着、豆包没反应"。
    #[test]
    fn helper_not_connected_failing_starts_after_planned_rounds() {
        assert!(!helper_not_connected_failing(0));
        assert!(!helper_not_connected_failing(
            HELPER_NOT_CONNECTED_INACTIVE_ROUNDS - 1
        ));
        assert!(helper_not_connected_failing(
            HELPER_NOT_CONNECTED_INACTIVE_ROUNDS
        ));
        assert!(helper_not_connected_failing(
            HELPER_NOT_CONNECTED_INACTIVE_ROUNDS + 1
        ));
        assert_eq!(HELPER_NOT_CONNECTED_INACTIVE_ROUNDS, 5);
    }

    /// 启动失败只压「没有所有权」的轮次（issue #291）。
    ///
    /// 界面只在 `inactive` 时出文案，所以这条边界必须钉死：把助手反复启动失败
    /// 变成 `inactive` 才能让用户看到提示，而接管成功后必须立刻回 `active`。
    #[test]
    fn startup_failure_only_overrides_health_without_ownership() {
        // 开着、桥没连上：正常是 starting（无文案）→ 反复失败后必须是 inactive。
        assert_eq!(
            capture_health_with_startup_failure(CaptureHealth::Starting, true, 0),
            CaptureHealth::Inactive
        );
        // 已经接管：保持 active，不能被失败史压住。
        assert_eq!(
            capture_health_with_startup_failure(CaptureHealth::Active, true, 3),
            CaptureHealth::Active
        );
        // 开关关着：保持 off（关着不显示提示）。
        assert_eq!(
            capture_health_with_startup_failure(CaptureHealth::Off, true, 0),
            CaptureHealth::Off
        );
        // 没有失败史：原样返回（不会把正常启动误报成 inactive）。
        assert_eq!(
            capture_health_with_startup_failure(CaptureHealth::Starting, false, 0),
            CaptureHealth::Starting
        );
        assert_eq!(HELPER_STARTUP_FAILURE_ACCEPTS, 3);
    }

    /// 「没生效的原因」必须与前端类型逐字对应，且只在助手反复启动失败时为真（#291）。
    ///
    /// 这条通道决定界面说"关掉再打开"还是"别的程序占用了它需要的东西"——两者对
    /// 端口被系统保留的机器是完全不同的建议，token 写错会让提示重新变成误导。
    #[test]
    fn capture_unavailable_token_matches_frontend_contract() {
        assert_eq!(
            CaptureUnavailable::from_startup_failing(false),
            CaptureUnavailable::None
        );
        assert_eq!(
            CaptureUnavailable::from_startup_failing(true),
            CaptureUnavailable::StartupFailing
        );
        // 与前端 `Rc003CaptureUnavailable` 逐字对应。
        assert_eq!(CaptureUnavailable::None.as_str(), "none");
        assert_eq!(
            CaptureUnavailable::StartupFailing.as_str(),
            "startup_failing"
        );
        // 发布 → 读取往返（界面读的就是这条通道）。
        let slot = std::sync::atomic::AtomicU8::new(CaptureUnavailable::None as u8);
        CaptureUnavailable::StartupFailing.publish(&slot);
        assert_eq!(
            CaptureUnavailable::current(&slot),
            CaptureUnavailable::StartupFailing
        );
        CaptureUnavailable::None.publish(&slot);
        assert_eq!(CaptureUnavailable::current(&slot), CaptureUnavailable::None);
    }

    /// 「按下后报告层没有真的改写」也算"没生效"（2026-10-14）：连续缺失达到阈值时，
    /// 界面提示与自动重来必须能触发——即使所有权心跳一切正常（2026-10-14 现场形态：
    /// hb lease 全绿、ownership_resumed，但一次 replace 都没有，语音键静默失效）。
    #[test]
    fn capture_inactive_requires_consecutive_missing_voice_effects() {
        // 单次缺失不算（可能是检查窗口内的一次抖动），连续两次才算。
        assert!(!capture_inactive_due_to_missing_voice_effect(0));
        assert!(!capture_inactive_due_to_missing_voice_effect(1));
        assert!(capture_inactive_due_to_missing_voice_effect(2));
        assert!(capture_inactive_due_to_missing_voice_effect(5));
        assert_eq!(VOICE_EFFECT_MISSING_STREAK_THRESHOLD, 2);
    }

    /// 兜底失败行必须自带"差在哪一步"的对账字段（2026-10-01 现场教训：
    /// 只有 `helper_still_not_connected` 时，读日志分不出"助手没来"和
    /// "来了被拒"）。字段名与取值在这里钉死，防止有人精简掉。
    #[test]
    fn bridge_health_summary_keeps_rejection_and_connection_counters() {
        let snapshot = BridgeSnapshot {
            phase: BridgePhase::Listening,
            port: 6056,
            helper_pid: 0,
            accepted_total: 2,
            denied_total: 3,
            replaced_total: 1,
            malformed_total: 0,
            ..BridgeSnapshot::default()
        };
        let line = bridge_health_summary(&snapshot);
        assert!(line.contains("bridge_phase=listening"), "{line}");
        assert!(line.contains("bridge_port=6056"), "{line}");
        assert!(line.contains("accepted_total=2"), "{line}");
        assert!(line.contains("denied_total=3"), "{line}");
        assert!(line.contains("replaced_total=1"), "{line}");
        assert!(line.contains("malformed_total=0"), "{line}");
        assert!(line.contains("helper_pid=0"), "{line}");
        // 隐私边界：不含路径、不含 token。
        assert!(!line.contains(":\\"), "{line}");
        assert!(!line.contains("token"), "{line}");
    }

    /// 仿真平台的桥快照恒为 `stopped`：自动拉起必须在触发前就判定放弃，
    /// 保证 CI 的 runtime-simulation 不会执行真实的 `schtasks /run`。
    #[test]
    fn auto_trigger_check_aborts_on_simulation_default_snapshot() {
        assert_eq!(
            classify_auto_trigger(&BridgeSnapshot::default()),
            AutoTriggerCheck::Abort
        );
    }

    /// 常驻对账的单轮路由（2026-10-04「重启后自动恢复」）：
    /// 用户意图优先——开关关着时即便桥在监听也绝不触发（不得顶掉「关闭」）；
    /// 桥不在监听时触发无意义（也保证 CI 仿真不去碰真实计划任务）。
    #[test]
    fn reconcile_round_requires_enabled_switch_and_listening_bridge() {
        assert_eq!(
            decide_reconcile_round(false, AutoTriggerCheck::Retry),
            ReconcileAction::Standby
        );
        assert_eq!(
            decide_reconcile_round(false, AutoTriggerCheck::Connected),
            ReconcileAction::Standby
        );
        assert_eq!(
            decide_reconcile_round(false, AutoTriggerCheck::Abort),
            ReconcileAction::Standby
        );
        assert_eq!(
            decide_reconcile_round(true, AutoTriggerCheck::Retry),
            ReconcileAction::Trigger
        );
        assert_eq!(
            decide_reconcile_round(true, AutoTriggerCheck::Connected),
            ReconcileAction::Connected
        );
        assert_eq!(
            decide_reconcile_round(true, AutoTriggerCheck::Abort),
            ReconcileAction::WaitBridge
        );
    }

    /// 常驻对账的节奏：前几轮 5 秒快速重试，兜底轮之后进入 30 秒稳态——
    /// 重启后设备晚到（遥控器未唤醒）时不再一次性放弃（旧实现约 25 秒后
    /// 就不再拉起，开关会永远停在「正在启动」）。
    #[test]
    fn auto_trigger_rhythm_is_rapid_then_steady() {
        for attempt in 1..=AUTO_TRIGGER_RAPID_ATTEMPTS {
            assert_eq!(
                auto_trigger_retry_delay_ms(attempt),
                AUTO_TRIGGER_RAPID_MS,
                "attempt={attempt}"
            );
        }
        assert_eq!(
            auto_trigger_retry_delay_ms(AUTO_TRIGGER_ESCALATE_ATTEMPT),
            AUTO_TRIGGER_RAPID_MS,
            "兜底轮仍按快速节奏，之后才进入稳态"
        );
        assert_eq!(
            auto_trigger_retry_delay_ms(AUTO_TRIGGER_ESCALATE_ATTEMPT + 1),
            AUTO_TRIGGER_STEADY_MS
        );
        assert_eq!(
            auto_trigger_retry_delay_ms(u32::MAX),
            AUTO_TRIGGER_STEADY_MS
        );
        assert!(AUTO_TRIGGER_STEADY_MS >= AUTO_TRIGGER_RAPID_MS);
    }

    /// 兜底只在计划轮次发生：第 5 轮与稳态每 10 轮。既不放过卡住的任务实例
    /// （`IgnoreNew` 下每次 `/run` 都被拒），也不每轮都 `/end` 干扰一个可能
    /// 正在正常注入 / 等待 hello 的助手。
    #[test]
    fn auto_trigger_escalates_only_at_planned_rounds() {
        for attempt in 1..AUTO_TRIGGER_ESCALATE_ATTEMPT {
            assert!(!auto_trigger_should_escalate(attempt), "attempt={attempt}");
        }
        assert!(auto_trigger_should_escalate(AUTO_TRIGGER_ESCALATE_ATTEMPT));
        for attempt in (AUTO_TRIGGER_ESCALATE_ATTEMPT + 1)..AUTO_TRIGGER_REESCALATE_EVERY {
            assert!(!auto_trigger_should_escalate(attempt), "attempt={attempt}");
        }
        assert!(auto_trigger_should_escalate(AUTO_TRIGGER_REESCALATE_EVERY));
        assert!(auto_trigger_should_escalate(
            AUTO_TRIGGER_REESCALATE_EVERY * 5
        ));
    }

    /// 日志折叠：前 3 轮与每 10 轮各一条，稳态不刷屏；`attempt=` 字段保证
    /// 任何时刻都能从日志恢复出「已经连续重试了多少轮」。
    #[test]
    fn auto_trigger_logging_folds_but_stays_auditable() {
        assert!(auto_trigger_attempt_should_log(1));
        assert!(auto_trigger_attempt_should_log(2));
        assert!(auto_trigger_attempt_should_log(3));
        for folded in 4..AUTO_TRIGGER_LOG_EVERY {
            assert!(!auto_trigger_attempt_should_log(folded), "attempt={folded}");
        }
        assert!(auto_trigger_attempt_should_log(AUTO_TRIGGER_LOG_EVERY));
        assert!(auto_trigger_attempt_should_log(AUTO_TRIGGER_LOG_EVERY * 3));
    }

    /// 对账睡眠可被打断（2026-10-14 现场）：enable/disable 命令发出唤醒信号后，对账线程
    /// 必须立刻醒来重查状态，而不是把最长 30 秒的 Standby/Watch 睡满——否则"刚开启要等
    /// 半分钟才触发重试"（现场实测 9.1 秒才等到又一个 tick）、"刚关闭界面状态慢半拍"。
    #[test]
    fn reconcile_sleep_wakes_on_signal_and_expires_on_deadline() {
        // 信号未变、未到点 → 继续睡。
        assert!(!reconcile_sleep_step(5, 5, 0, 1_000));
        // 信号变化 → 立刻醒（哪怕还剩整段时长）。
        assert!(reconcile_sleep_step(6, 5, 0, 1_000));
        // 到点 / 超时 → 醒。
        assert!(reconcile_sleep_step(5, 5, 1_000, 1_000));
        assert!(reconcile_sleep_step(5, 5, 1_200, 1_000));
        // 两个条件同时满足 → 醒。
        assert!(reconcile_sleep_step(6, 5, 2_000, 1_000));
    }

    /// `interruptible_reconcile_sleep` 的运行时语义（2026-10-14 复核补充，2026-10-15
    /// 增加唤醒原因）：到点 = `Timeout`；开关动作 = `Command`；系统唤醒 = `Resume`。
    /// 用全局计数——仅本测试触碰它们（对账线程不在测试里跑）。
    #[test]
    fn interruptible_sleep_wakes_early_and_reports_why() {
        let mut seen = CAPTURE_RECONCILE_WAKE.load(Ordering::Relaxed);
        let mut resume = sayall_windows::wake_signal::resume_generation();

        // 到点路径：没有任何唤醒信号 → 正常到点。
        let started = std::time::Instant::now();
        assert_eq!(
            interruptible_reconcile_sleep(50, &mut seen, &mut resume),
            ReconcileWake::Timeout
        );
        assert!(started.elapsed() >= std::time::Duration::from_millis(50));

        // 开关动作路径：10 秒的睡眠在 ~100ms 后被打断。
        let handle = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            wake_capture_reconcile();
        });
        let started = std::time::Instant::now();
        assert_eq!(
            interruptible_reconcile_sleep(10_000, &mut seen, &mut resume),
            ReconcileWake::Command
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        handle.join().unwrap();

        // 系统唤醒路径（issue #264）：短信标与开关动作同样能提前结束睡眠。
        let handle = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            sayall_windows::wake_signal::note_system_resume();
        });
        let started = std::time::Instant::now();
        assert_eq!(
            interruptible_reconcile_sleep(10_000, &mut seen, &mut resume),
            ReconcileWake::Resume
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        handle.join().unwrap();
    }

    /// 唤醒原因的分类优先级（纯函数）：开关动作带用户意图，优先于系统事件。
    #[test]
    fn reconcile_wake_reason_prefers_user_command() {
        assert_eq!(classify_reconcile_wake(true, true), ReconcileWake::Command);
        assert_eq!(classify_reconcile_wake(false, true), ReconcileWake::Resume);
        assert_eq!(
            classify_reconcile_wake(false, false),
            ReconcileWake::Timeout
        );
    }

    /// 恢复阈值的分叉（纯函数，issue #264）：**"起来过又断了"不该等 60 秒**。
    ///
    /// 现场：睡眠唤醒后宿主被重建，agent 退出、所有权立刻释放；检测只花了 0.66 秒，
    /// 却因为阈值是固定的 60 秒，用户从睡眠到语音键可用共等 84 秒。
    #[test]
    fn capture_recover_waits_long_only_when_it_never_worked() {
        // 从来没接管过（设备还没枚举、助手正在注入/握手）：耐心等满 60 秒。
        assert_eq!(capture_recover_after_ms(false, 0), CAPTURE_RECOVER_AFTER_MS);
        // 接管过、现在所有权空了（宿主重建 / agent 退出）：快速动手。
        assert_eq!(
            capture_recover_after_ms(true, 0),
            CAPTURE_RECOVER_AFTER_RELAPSE_MS
        );
        assert!(CAPTURE_RECOVER_AFTER_RELAPSE_MS < CAPTURE_RECOVER_AFTER_MS);
        // 所有权还在（`voice_synth_no_effect` 形态：链路在、改写没发生）：仍按长阈值，
        // 避免两次快速按下就掀桌子。
        assert_eq!(capture_recover_after_ms(true, 4), CAPTURE_RECOVER_AFTER_MS);
        // 失效期间的观察节奏必须快于正常观察窗，否则"看到恢复"仍要等 15 秒。
        assert!(CAPTURE_WATCH_INACTIVE_MS < AUTO_TRIGGER_WATCH_MS);
    }

    /// 助手设备节点恢复期间暂缓重启（2026-10-21）：`remove-device` 可能 60 秒以上，
    /// 不能按 60 秒的捕获失效阈值把正在恢复的助手 `/end` 掉；但恢复挂死时必须保留兜底。
    #[test]
    fn helper_device_recovery_suspends_capture_restart_for_a_bounded_window() {
        // 恢复进行中：年龄未到上限都等；没有年龄（旧助手没上报）也按"正在恢复"处理。
        assert!(capture_recovery_grace_active(true, Some(0), None));
        assert!(capture_recovery_grace_active(true, None, None));
        assert!(!capture_recovery_grace_active(
            true,
            Some(CAPTURE_RECOVER_RECOVERY_GRACE_MS),
            None
        ));
        // 恢复刚结束：留一段尾巴给注入/握手。
        assert!(capture_recovery_grace_active(false, None, Some(0)));
        assert!(!capture_recovery_grace_active(
            false,
            None,
            Some(CAPTURE_RECOVER_RECOVERY_TAIL_MS)
        ));
        // 没恢复过：恢复正常判定。
        assert!(!capture_recovery_grace_active(false, None, None));
        // 两个窗口的量级关系：宽限必须覆盖 60 秒失效阈值；尾巴必须覆盖助手
        // 默认 30 秒 agent 握手窗口，且短于宽限。
        assert!(CAPTURE_RECOVER_RECOVERY_GRACE_MS > CAPTURE_RECOVER_AFTER_MS);
        assert!(CAPTURE_RECOVER_RECOVERY_TAIL_MS >= 30_000);
        assert!(CAPTURE_RECOVER_RECOVERY_TAIL_MS < CAPTURE_RECOVER_RECOVERY_GRACE_MS);
    }

    /// 唤醒后的重连不该重发"等新实例注入"的宽限（issue #264）。
    ///
    /// 现场：唤醒后 0.4 秒助手就重连了，对账这一轮多半正好停在"桥在监听、助手没连上"
    /// 的窗口里；若照旧把 20 秒宽限重新起算，用户等于又被关在门外 20 秒。
    #[test]
    fn wake_reconnect_keeps_the_grace_clock_it_already_served() {
        // 唤醒轮 + 睡眠前生效过 + 没重启过助手 ⇒ 保留锚点（不重发宽限）。
        assert!(capture_grace_survives_resume(true, true, 0));
        // 不是唤醒轮（助手崩溃 / 被结束）⇒ 重发，等新实例注入。
        assert!(!capture_grace_survives_resume(false, true, 0));
        // 睡眠前也没生效过 ⇒ 重发（本来就没给出过宽限）。
        assert!(!capture_grace_survives_resume(true, false, 0));
        // 我们刚重启过助手 ⇒ 重发（新实例正在注入，不能立刻判失效）。
        assert!(!capture_grace_survives_resume(true, true, 1));
        // 锚点重发规则本身：首次启用 / 刚重启过才重发。
        assert!(capture_grace_anchor_moves(false, 0));
        assert!(capture_grace_anchor_moves(true, 1));
        assert!(!capture_grace_anchor_moves(true, 0));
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

    /// 2026-11-26 现场：覆盖安装保留旧 WUDFHost Gadget，全键支持永久
    /// `no_authenticated_agent`；卸载重装（`[TAP] resident=0`）才恢复。
    /// 安装器必须在覆盖文件后留下升级清理标记，让新助手第一次启动时
    /// 释放旧宿主/设备环并重建运行时目录。
    #[test]
    fn installer_marks_upgrade_for_a_clean_helper_runtime() {
        let preinstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREINSTALL");
        assert!(
            preinstall.contains("rc003-upgrade-cleanup"),
            "覆盖升级必须写 rc003-upgrade-cleanup 标记，和卸载清理走同一条宿主释放路径"
        );
        assert!(
            preinstall.contains("SayAllStopHelper install 0"),
            "写标记前必须让旧助手退出，避免它继续 attach 旧 tap"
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
            "SayAllPhoneVoiceTestSvc",
            "relay.allow",
            "install.log",
            // 只在真卸载时移除：原位调用（升级/维护卸载）删服务会制造删除竞态。
            "$EXEDIR != $INSTDIR",
        ] {
            assert!(remove.contains(token), "服务卸载宏缺少 `{token}`");
        }
        let preuninstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL");
        assert!(
            preuninstall.contains("!insertmacro SayAllRemovePhoneService"),
            "PREUNINSTALL 必须移除手机语音服务"
        );
        // 过渡清理：perMachine 切换后接管旧 perUser 安装（静默卸载 + 兜底清注册项）。
        let legacy = macro_body(INSTALLER_HOOKS, "SayAllRemoveLegacyPerUserInstall");
        for token in [
            "HKCU \"${UNINSTKEY}\"",
            "UninstallString",
            "ExecWait",
            "DeleteRegKey",
        ] {
            assert!(legacy.contains(token), "旧版清理宏缺少 `{token}`");
        }
        assert!(
            postinstall.contains("!insertmacro SayAllRemoveLegacyPerUserInstall"),
            "POSTINSTALL 必须接管旧 perUser 安装的清理"
        );
    }

    /// 2026-10-08 产品决定（用户明确）：**卸载不再弹窗**——删不掉的东西由提权助手先做
    /// 设备环释放锁、再删，仍删不掉的一律安排到重启后自动删除。这条断言防止有人
    /// 再把"未能立即删除"的提示加回来。
    #[test]
    fn uninstall_never_shows_a_cleanup_message_box() {
        let uninstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL");
        assert!(
            !uninstall.contains("MessageBox"),
            "卸载路径不允许出现 MessageBox（2026-10-08：不把「断开遥控器」推给用户，也不弹窗）"
        );
        // 清理链路的关键环节仍在：标记 + 提权助手。
        assert!(
            uninstall.contains("rc003-uninstall-cleanup"),
            "卸载必须写清理标记，让运行中的助手自清（零 UAC）"
        );
        assert!(
            uninstall.contains("--uninstall-cleanup"),
            "卸载必须能拉起提权助手做清理（含需要时的设备环）"
        );
        assert!(
            uninstall.contains("rc003-upgrade-cleanup"),
            "卸载必须删除一次性的覆盖升级清理标记，避免留给下一次安装"
        );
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

    /// 授权语义（2026-09-28 Andy 拍板）：升级/覆盖安装保留授权，卸载撤销，
    /// 卸载后的重装回落为关闭。实现要点：
    ///
    /// 1. 安装路径停助手用 revoke=0，不写标记；卸载路径 revoke=1 写标记
    ///    （内容 = 卸载时刻 GetTickCount），且不删任务（普通权限删不掉）。
    /// 2. PREINSTALL 只删除「新鲜」标记——交互升级的旧卸载器先于本钩子运行、
    ///    秒级前刚写下标记；卸载后重装到达本钩子时的系统状态与升级完全一致，
    ///    唯一判据是新鲜度，所以删除必须走 SayAllClearFreshReauthMarker
    ///    （fresh/legacy 才删），**不得**在 PREINSTALL 里无条件 Delete。
    ///    开关意图由 AppSettings 承载、启动对账回落——安装器不碰设置。
    /// 3. 原位卸载（双击安装包 → 已安装页选「卸载」，与升级共用原位调用
    ///    形态）写待决文件；PREINSTALL 见待决即写撤销凭证（**不分版本**）：
    ///    卸载器已经删除计划任务，按版本「保留授权」会留下 task_missing 且无
    ///    重授权凭证的半状态（2026-12-05 真机修正）——
    ///    见 installer_resolves_maintenance_uninstall_via_pending_file。
    #[test]
    fn installer_preserves_capture_authorization_on_upgrade() {
        let install = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREINSTALL");
        assert!(
            install.contains("!insertmacro SayAllStopHelper install 0"),
            "安装路径停助手必须以保留授权的方式（revoke=0），写标记会把开关打回关闭"
        );
        assert!(
            !install.contains("schtasks /delete"),
            "安装路径不得删授权任务：普通权限删不掉，升级必须保留任务"
        );
        // 标记删除必须走带新鲜度判据的宏：无条件 Delete 会把「卸载后重装」
        // 的撤销凭证一并清掉（幸存任务把授权复活，违背 2026-09-28 语义）。
        assert!(
            install.contains("!insertmacro SayAllClearFreshReauthMarker install"),
            "PREINSTALL 必须经 SayAllClearFreshReauthMarker 删除旧卸载器写下的标记"
        );
        assert!(
            !install.contains(r#"Delete "$LOCALAPPDATA\SayAll\rc003-reauth-required""#),
            "PREINSTALL 不得无条件 Delete 重授权标记——必须走新鲜度判据宏"
        );
        let clear = macro_body(INSTALLER_HOOKS, "SayAllClearFreshReauthMarker");
        let fresh = clear
            .find(r#""fresh""#)
            .expect("清除宏必须按 fresh 判据放行删除");
        let legacy = clear
            .find(r#""legacy""#)
            .expect("清除宏必须兼容旧格式标记（旧版卸载器只出现在本次升级的旧卸载段）");
        let delete = clear
            .find(r#"Delete "$LOCALAPPDATA\SayAll\rc003-reauth-required""#)
            .expect("清除宏应包含标记删除");
        assert!(
            fresh < delete && legacy < delete,
            "标记删除必须位于 fresh/legacy 判据之后"
        );
        // 新格式（真卸载凭证）必须被识别为 revoked，且**不进入**可删除集合：
        // 它是「卸载后重装必须回落关闭」的唯一凭证，删除它授权就会复活。
        let age = macro_body(INSTALLER_HOOKS, "SayAllReauthMarkerAge");
        assert!(
            age.contains("StrCpy $R8 $R9 12") && age.contains(r#""uninstalled=""#),
            "新鲜度宏必须按 uninstalled= 前缀识别真卸载标记（不依赖 IntOp 对非数字的隐式归零）"
        );
        assert!(
            age.contains(r#""revoked""#),
            "新鲜度宏必须输出 revoked（真卸载凭证，任何安装不得删除）"
        );
        assert!(
            !clear.contains(r#""revoked""#),
            "清除宏不得把 revoked（真卸载凭证）纳入删除集合"
        );
        let uninstall = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREUNINSTALL");
        assert!(
            uninstall.contains("!insertmacro SayAllStopHelper uninstall 1"),
            "卸载路径必须撤销授权（revoke=1）"
        );
        // 重授权标记的写入必须被锁在 revoke=1 的编译期分支里：宏被两条路径
        // 共享，无条件写入会让升级路径也把开关回落为关闭。
        let stop = macro_body(INSTALLER_HOOKS, "SayAllStopHelper");
        let branch = stop
            .find("!if ${_revoke_auth} == 1")
            .expect("StopHelper 的重授权标记写入必须用 !if ${{_revoke_auth}} == 1 编译期分支");
        let endif = stop[branch..]
            .find("!endif")
            .map(|offset| branch + offset)
            .expect("revoke 分支必须有 !endif");
        let marker = stop
            .find("rc003-reauth-required")
            .expect("StopHelper 应包含重授权标记路径（与应用侧逐字符一致）");
        assert!(
            marker > branch && marker < endif,
            "重授权标记写入必须位于 revoke=1 分支内"
        );
        // 2026-09-28 真机复测修正：升级路径根本不得写标记——旧卸载器由安装器
        // 以 `_?=$INSTDIR` 原位调用（$EXEDIR == $INSTDIR），真卸载时 NSIS 先把
        // 卸载器拷进临时目录（$EXEDIR != $INSTDIR）。
        let guard = stop[branch..endif]
            .find("${If} $EXEDIR != $INSTDIR")
            .map(|offset| branch + offset)
            .expect("必须用 $EXEDIR != $INSTDIR 区分真卸载与升级原位调用");
        assert!(
            marker > guard,
            "标记写入必须位于 $EXEDIR 守卫之内（升级原位调用不得写标记）"
        );
        // 标记内容必须是新格式 `uninstalled=<tick>`：PREINSTALL 见到它必须
        // 保留，与升级产物（旧格式）不可混淆。
        assert!(
            stop[guard..endif].contains(r#"FileWrite $0 "uninstalled=$R8""#),
            "真卸载标记内容必须是新格式 uninstalled=<tick>"
        );
        // 标记内容必须携带卸载时刻的 GetTickCount（新鲜度判据的数据来源）。
        let tick = stop
            .find("kernel32::GetTickCount")
            .expect("卸载器写标记必须记录卸载时刻的 GetTickCount");
        assert!(
            tick > guard && tick < endif,
            "GetTickCount 必须写在 revoke 分支的 $EXEDIR 守卫内（安装路径不写标记）"
        );
        // 2026-09-28 二次定稿：原位调用（升级卸载 / 维护卸载共用形态）写
        // 待决文件而非标记——直接写标记会让升级把授权打回关闭，什么都不写
        // 会让维护卸载的撤销丢失。真卸载分支还要清掉残留待决（被撤销凭证
        // 取代）。
        let else_branch = stop[guard..endif]
            .find("${Else}")
            .map(|offset| guard + offset)
            .expect("原位调用必须有 ${Else} 分支处理待决文件");
        let pending_write = stop
            .find(r#"FileWrite $0 "pending-uninstall=${VERSION}""#)
            .expect("原位调用必须写待决文件 pending-uninstall=<版本>");
        assert!(
            pending_write > else_branch && pending_write < endif,
            "待决文件写入必须位于 $EXEDIR == $INSTDIR（Else）分支内——真卸载分支写的是撤销凭证"
        );
        let pending_delete = stop
            .find(r#"Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-pending""#)
            .expect("真卸载分支必须清掉残留的待决文件");
        assert!(
            pending_delete > guard && pending_delete < else_branch,
            "待决文件清理必须位于真卸载分支（撤销凭证取代一切待决）"
        );
    }

    /// 提权 Helper 可能不被普通权限安装器的 `FindProcessCurrentUser` 枚举到。
    /// 只看进程就继续覆盖会落进 NSIS 自带的“无法打开要写入的文件”弹窗；
    /// StopHelper 必须再以安装目标本身的写锁作为最终外部判据。
    #[test]
    fn installer_waits_for_helper_image_lock_before_overwrite() {
        let stop = macro_body(INSTALLER_HOOKS, "SayAllStopHelper");
        let process_probe = stop
            .rfind("FindProcessCurrentUser")
            .expect("StopHelper 必须保留进程退出探测");
        let existing_guard = stop
            .find(r#"IfFileExists "$INSTDIR\sayall-helper.exe""#)
            .expect("首次安装不得为探测写锁而创建空 helper，必须先检查文件存在");
        let lock_probe = stop
            .find(r#"FileOpen $0 "$INSTDIR\sayall-helper.exe" a"#)
            .expect("StopHelper 必须直接探测目标 helper 的写锁");
        assert!(
            process_probe < existing_guard && existing_guard < lock_probe,
            "文件锁探测必须在进程等待之后，并受文件存在判据保护"
        );
        assert!(
            stop[lock_probe..].contains("Abort"),
            "写锁在预算内仍未释放时必须中止，不得继续到覆盖写弹窗"
        );
    }

    /// 原位卸载（双击安装包 → 已安装页选「卸载」）在生成的 installer.nsi
    /// 里与升级共用同一原位调用形态（PageLeaveReinstall → reinst_uninstall，
    /// `_?=$INSTDIR`），且卸载成功后向导**继续走安装节**（不退出）。撤销只能
    /// 由 PREINSTALL 裁决：待决文件存在 = 原位卸载器已删除计划任务，必须写
    /// 撤销凭证——**不分版本**（2026-12-05 真机：1.9.41 维护卸载 → 装 1.9.43
    /// 曾按「升级」保留授权，留下 task_missing 且无重授权凭证的半状态）。
    #[test]
    fn installer_resolves_maintenance_uninstall_via_pending_file() {
        let resolve = macro_body(INSTALLER_HOOKS, "SayAllResolveUninstallPending");
        // 裁决只认「待决文件是否存在」：版本号不能推翻「任务已删」的事实。
        assert!(
            !resolve.contains(r#"${If} $R9 == "pending-uninstall=${VERSION}""#),
            "裁决宏不得再按待决版本分流：任何原位卸载都必须撤销授权"
        );
        let pending_read = resolve
            .find(r#"FileOpen $0 "$LOCALAPPDATA\SayAll\rc003-uninstall-pending" r"#)
            .expect("裁决宏必须以读取待决文件作为存在性判据");
        // 撤销凭证必须在待决文件存在分支内写出（新格式，任何安装不得删除）。
        let marker = resolve
            .find(r#"FileWrite $0 "uninstalled=$R8""#)
            .expect("原位卸载裁决必须写 uninstalled= 撤销凭证");
        assert!(
            marker > pending_read,
            "撤销凭证必须在确认待决文件存在之后写出"
        );
        // 待决文件必须无条件清理：它只是「原位卸载刚发生」的瞬时信号，
        // 不承载跨安装语义（跨安装凭证只有 uninstalled= 标记）
        let cleanup = resolve
            .find(r#"Delete "$LOCALAPPDATA\SayAll\rc003-uninstall-pending""#)
            .expect("待决文件必须在裁决后删除");
        assert!(cleanup > marker, "待决文件清理必须位于撤销凭证之后");
        // PREINSTALL 必须先裁决、后过渡清理：裁决写下的凭证是 revoked 新格式，
        // 过渡清理（fresh/legacy 判据）不会碰它——顺序即语义。
        let install = macro_body(INSTALLER_HOOKS, "NSIS_HOOK_PREINSTALL");
        let resolve_ins = install
            .find("!insertmacro SayAllResolveUninstallPending install")
            .expect("PREINSTALL 必须执行原位卸载裁决");
        let clear_ins = install
            .find("!insertmacro SayAllClearFreshReauthMarker install")
            .expect("PREINSTALL 必须执行过渡清理");
        assert!(
            resolve_ins < clear_ins,
            "裁决必须先于过渡清理执行（顺序即语义，见裁决宏说明）"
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

    /// 安装器钩子**不得**自己引入强杀。Tauri 模板在钩子之后跑
    /// `CheckIfAppIsRunning`；只要应用已退出，那一步自然落空。
    ///
    /// 唯一例外是独立的只读 MCP 服务：它不持有 BLE、音频或按键会话，且不在
    /// 主程序退出链路内（2026-11-14 升级现场）。该例外必须**只存在于**
    /// `SayAllStopMcp` 宏中；宏外出现任何强杀仍按原规则失败。
    #[test]
    fn installer_hook_never_force_kills_the_app() {
        let mcp_stop = strip_comments(&macro_body(INSTALLER_HOOKS, "SayAllStopMcp"));
        let code = strip_comments(INSTALLER_HOOKS)
            .replace(&mcp_stop, "")
            .to_ascii_lowercase();
        for token in [
            "killprocess",
            "terminateprocess",
            "taskkill",
            "stop-process",
        ] {
            assert!(
                !code.contains(token),
                "安装器钩子在 MCP 宏之外出现强杀 `{token}`：强杀会留下未关闭的 GATT 会话并楔死系统蓝牙栈"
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

    /// 主窗口查找只能用 `get_window`（见 `main_window` 的说明）。
    ///
    /// Tauri 2.11 的 `get_webview_window` 依赖 `Window::is_webview_window`：窗口下
    /// **所有** webview 的 label 都必须等于窗口 label。推荐页建了子 WebView
    /// （`recommendations`）之后，以 `main` 查 webview 窗口恒为 `None`，而调用点
    /// 只落一条 `reason=window_missing` 的日志、功能静默失效——2026-10-20
    /// 「托盘点了没反应 / 双击图标没反应」的实测根因。
    ///
    /// 契约测试读源码：这两个文件里再出现 webview 窗口查找即红灯。若将来确有
    /// 需要查**非主窗口**的 webview 窗口，请把断言收窄到只禁 `main` 参数，并在
    /// 评审里说明理由。
    #[test]
    fn shortcut_capture_suspends_and_restores_enhanced_capture() {
        let source = include_str!("lib.rs");
        let start = source
            .find("fn start_shortcut_capture(")
            .expect("start_shortcut_capture must exist");
        let stop = source
            .find("fn stop_shortcut_capture(")
            .expect("stop_shortcut_capture must exist");
        let start_block = &source[start..stop];
        assert!(
            start_block.contains("set_shortcut_capture_suspension(true)"),
            "start must suspend enhanced capture before arming the hook"
        );
        assert!(
            start_block.contains("set_shortcut_capture_suspension(false)"),
            "start failure path must roll the suspension back"
        );
        assert!(
            source[stop..].contains("set_shortcut_capture_suspension(false)"),
            "stop must restore enhanced capture"
        );
    }

    #[test]
    fn shortcut_capture_finish_claim_rejects_stale_generation() {
        let base = SHORTCUT_CAPTURE_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
        assert!(claim_shortcut_capture_finish(Some(base)));
        assert!(!claim_shortcut_capture_finish(Some(base)));
        assert!(claim_shortcut_capture_finish(None));
    }

    /// 2026-12-03：启动路径必须按开关状态分别“清残留停用信号”与“清理遗留
    /// 助手”，且清理顺序必须在热键/工具装载之后、增益恢复之前。
    ///
    /// 这是源码契约测试：`reap_residual_helper`/`clear_stop_signal` 的真实
    /// 文件副作用在 `rc003_task` 单测里覆盖；这里锁住启动接线，防止后续重构
    /// 把分支删掉或把顺序改回“清理赶在热键装载之前”。
    #[cfg(all(windows, not(feature = "runtime-simulation")))]
    #[test]
    fn startup_capture_signal_policy_is_wired() {
        let source = include_str!("lib.rs");
        let clear = source
            .find("// 开关为开时清掉上一次")
            .expect("startup clear-stop-signal block must exist");
        let reap = source
            .find("// 开关为关时清掉上一轮")
            .expect("startup reap-residual-helper block must exist");
        let gain = source
            .find("// 增益（对齐 Mac")
            .expect("gain restore must follow startup cleanup");
        assert!(
            clear < reap && reap < gain,
            "启动顺序必须是：清停用信号 → 装载热键/工具并清理助手 → 恢复增益"
        );
        let clear_block = &source[clear..reap];
        let reap_block = &source[reap..gain];
        assert!(clear_block.contains("if capture_enabled"));
        assert!(clear_block.contains("rc003_task::clear_stop_signal"));
        assert!(reap_block.contains("if !capture_enabled"));
        assert!(reap_block.contains("release_stuck_synth_before_startup_reap"));
        assert!(reap_block.contains("rc003_task::reap_residual_helper"));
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
}
