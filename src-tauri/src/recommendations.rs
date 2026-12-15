//! 「推荐」页：只做官网页面的宿主，不复制推荐内容或推荐 UI。
//!
//! 官网 `/recommendations/` 设置了 `X-Frame-Options: DENY`，因此不能用 `<iframe>`；
//! 这里在 Tauri 主窗口上挂一个子 WebView（Windows 上即 WebView2 子视图），直接加载
//! 官网页面。布局、排序、筛选、详情和内容更新全部由官网负责，Windows 客户端只提供：
//!
//! - 与设置侧栏一致的固定内容区边界（侧栏 136px，其余全部给网页）；
//! - `embed=app` 嵌入模式、浅/深色主题和 Windows 平台标记；
//! - 加载完成前隐藏子 WebView；加载失败显示原生错误状态（重试 / 打开官网）；
//! - 官网内的推荐详情仍由网页自己的 `?item=` 路由处理；
//! - 站外链接、`target=_blank` 一律交给系统浏览器。
//!
//! 参考 Mac 侧产品规范 `docs/product/recommendations.md`（私有平台仓库
//! `9845c01`）与 `RemoteWebPageView` / `RecommendationsWebPage`（`725061f`）；
//! 未复制其代码。
//!
//! 构建约束：窗口配置 `app.windows[].additionalBrowserArgs` 不能出现在包里。
//! 主 WebView 与这里的子 WebView 共享同一 WebView2 用户数据目录，WebView2 要求
//! 两个实例的 `CoreWebView2EnvironmentOptions` 一致；窗口级配置只会作用于主
//! WebView，子 WebView 由 `add_child` 以默认参数创建，两者不一致时推荐页稳定
//! 报 `0x8007139F`（2026-12-12 1.9.95 现场）。调试端口请用
//! `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 环境变量，它不进入 wry 的
//! options 比较。

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use serde::Serialize;
use tauri::{
    webview::Color, AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Url, Webview,
    WebviewBuilder, WebviewUrl,
};
use tauri_plugin_opener::OpenerExt;

/// 子 WebView 的固定标签；同一时间只允许一个推荐页实例。
pub const LABEL: &str = "recommendations";
/// 用户指定：直接使用官网中文推荐页（英文页留作后续语言切换）。
const PAGE_URL: &str = "https://sayall.app/recommendations/";
const ENGLISH_PAGE_URL: &str = "https://sayall.app/en/recommendations/";
/// 与 `src/styles.css` 的 `.app-shell` 第一列保持一致。
/// 2026-11-06：按 Mac origin/main 的内容测量口径，当前品牌区自然宽度为
/// 129 内容 px（15×2 + 44 + 8 + SayAll 16 宽约 46.27，向上取整），侧栏取 130 且不再画右边框。
/// 若侧栏改为真正的自适应宽度，需要由前端把实测宽度传进来，不能只改常量。
const SIDEBAR_WIDTH: f64 = 130.0;
/// 自定义标题栏高度；与 `src/styles.css` 的 `--titlebar-height` 同步。
/// 推荐页子 WebView 覆盖主窗口内容区，必须让出这条标题栏，否则会盖住窗口按钮。
const TITLEBAR_HEIGHT: f64 = 32.0;
/// 主内容圆角面板右侧/底部留白；与 `src/styles.css` 的 `.content` 同步。
/// 推荐页子 WebView 也要让出这一圈，否则会盖住侧栏色和圆角。
const CONTENT_GAP: f64 = 8.0;
/// 首次创建时先放到窗口外，避免 about:blank 或加载中的页面闪一下。
const OFFSCREEN_X: f64 = -20_000.0;
const EVENT_NAME: &str = "recommendations-page-state";

/// 推荐页占满右侧内容区；网页自己的 `html/body` 背景会盖住应用画布。
/// 初始化脚本把网页背景设为透明，WebView 自身背景取这里的画布色，视觉上与
/// 其他页面一致。颜色必须和 `src/styles.css` 的 `--surface-canvas` 同步：
/// 浅色 `#f4f5f8` / 深色 `#15161a`。
fn canvas_color(theme: &str) -> Color {
    if theme == "dark" {
        Color(21, 22, 26, 255)
    } else {
        Color(244, 245, 248, 255)
    }
}

/// 推荐页是官网页面，样式不在本仓：用初始化脚本注入与本仓 `src/styles.css`
/// 同款的滚动条隐藏规则（产品要求全应用统一不显示滚动条，只保留滚动能力）。
/// 同时把网页根背景设成 App 画布色，与设置页等内容区保持一致；否则官网固定的
/// 白/深灰背景会在右侧形成色块。
///
/// 用 `initialization_script`（WebView2 的 `AddScriptToExecuteOnDocumentCreated`）
/// 而不是加载完成后再 `eval`：脚本在每次文档创建时执行，站内跳转、换主题重导航
/// 都自动生效，也不会先闪一下滚动条。官网样式可能带更高特异性的
/// `::-webkit-scrollbar` 规则，所以这里用 `!important` 压过它。
const HIDE_SCROLLBARS_SCRIPT: &str = r##"
(() => {
  const parameters = new URLSearchParams(location.search);
  const theme = parameters.get("theme");
  const embedded = parameters.get("embed") === "app";
  // 在官网自己的脚本之前就打上嵌入标记：否则重导航时官网 header（主题切换、
  // 菜单）会先渲染一帧，再被官网 JS 隐藏，用户会看到右上角闪出控件。
  // WebView2 在文档创建时执行本脚本，此时 documentElement 可能还不存在；
  // 不能直接写 dataset，否则整个脚本抛错，背景/圆角/右内边距注入全部失效。
  const markEmbedded = () => {
    const root = document.documentElement;
    if (!root) return false;
    if (embedded) {
      root.dataset.recEmbedded = "app";
      const platform = parameters.get("appPlatform");
      if (platform) root.dataset.recPlatform = platform;
    }
    return true;
  };
  if (!markEmbedded()) {
    document.addEventListener("DOMContentLoaded", markEmbedded, { once: true });
  }
  // html 露出的圆角/间隙用侧栏色，body 本身是主内容画布色。
  const sidebar = theme === "dark" ? "#1b1d23" : "#edeef4";
  const canvas = theme === "dark" ? "#15161a" : "#f4f5f8";
  const CSS = [
    "*, *::before, *::after { scrollbar-width: none !important; -ms-overflow-style: none !important; }",
    "*::-webkit-scrollbar { width: 0 !important; height: 0 !important; display: none !important; }",
    `html { background-color: ${sidebar} !important; }`,
    `body { min-height: 100vh !important; background-color: ${canvas} !important; border-radius: 10px !important; clip-path: inset(0 round 10px) !important; }`,
    // 官网嵌入式样式按 Mac 的 22px 左右内容留白渲染。Windows 主内容的右内边距是
    // 13.5px（见 `.content`），不覆盖时右侧会比按键、设置等其他页面多出 8.5px。
    `html[data-rec-embedded=app][data-rec-platform=windows] .rec-root { padding-right: 13.5px !important; }`,
    "html[data-rec-embedded=app] .site-header, html[data-rec-embedded=app] .site-footer { display: none !important; }",
  ].join("\n");
  const apply = () => {
    const host = document.head || document.documentElement;
    if (!host) return false;
    markEmbedded();
    document.documentElement.style.setProperty("background-color", sidebar, "important");
    if (document.body) {
      document.body.style.setProperty("min-height", "100vh", "important");
      document.body.style.setProperty("background-color", canvas, "important");
      document.body.style.setProperty("border-radius", "10px", "important");
      document.body.style.setProperty("clip-path", "inset(0 round 10px)", "important");
    }
    if (document.getElementById("sayall-hide-scrollbars")) return true;
    const style = document.createElement("style");
    style.id = "sayall-hide-scrollbars";
    style.textContent = CSS;
    host.appendChild(style);
    return true;
  };
  if (!apply()) {
    document.addEventListener("DOMContentLoaded", apply, { once: true });
  }
})();
"##;

/// 页面阶段：与 Mac 的 `RemoteWebPagePhase` 对齐。
const PHASE_IDLE: u8 = 0;
const PHASE_LOADING: u8 = 1;
const PHASE_READY: u8 = 2;
const PHASE_FAILED: u8 = 3;

fn phase_label(phase: u8) -> &'static str {
    match phase {
        PHASE_LOADING => "loading",
        PHASE_READY => "ready",
        PHASE_FAILED => "failed",
        PHASE_IDLE => "idle",
        _ => "unknown",
    }
}

#[derive(Default)]
pub struct RecommendationsState {
    /// 每次进入页面 / 重试 / 换主题都递增；前端用它丢弃迟到回调。
    generation: AtomicU64,
    /// 当前允许内嵌的导航 ID（0 表示没有等待中的导航）。
    expected_navigation: AtomicU64,
    /// `expected_navigation` 属于哪一代。
    expected_generation: AtomicU64,
    /// 当前主文档的 HTTP 状态（0 表示还没收到）。WebView2 的
    /// `NavigationCompleted.IsSuccess` 对 4xx/5xx 仍为 true，必须单独判定。
    document_status: AtomicU64,
    /// 子 WebView 当前是否应可见；窗口缩放只在可见时调整边界。
    visible: AtomicBool,
    /// 当前页面阶段；只有 `READY` 且主题一致时才保留已就绪文档。
    phase: AtomicU8,
    /// 当前页面能否后退；决定顶部「返回上一页」条是否占位。
    can_go_back: AtomicBool,
    /// 主界面顶部横幅的占位高度（f64 bits，px）。子 WebView 在原生层永远
    /// 浮在 HTML 之上，必须随横幅出现/消失下移让位（2026-12-14 推荐页遮挡）。
    header_offset_bits: AtomicU64,
    /// 导航超时看门狗令牌；每次新导航/离开递增，让旧定时器失效。
    nav_timeout_token: AtomicU64,
    /// 当前页面使用的主题；切主题必须重新导航。
    theme: Mutex<String>,
    /// 当前页面使用的语言（`zh-Hans` / `en`）；切语言必须重新导航。
    language: Mutex<String>,
    /// 商务合作弹窗打开期间子 WebView 是否被临时隐藏（保留文档，不重载）。
    mailto_dialog_hidden: AtomicBool,
    /// 用户在推荐页点击的商务合作 mailto；等待弹窗里的动作消费。
    pending_mailto: Mutex<Option<String>>,
    /// 本次 App 发起的导航成功后是否清空 WebView 历史。
    ///
    /// 重试/应用内换主题或语言/首次加载不是「用户浏览过的上一页」，不应成为
    /// 「返回上一页」目标；失败页或旧主题页留在历史里会让顶部凭空出现返回条。
    reset_history_after_navigation: AtomicBool,
    /// 正在等待 `Page.resetNavigationHistory` 回调；期间一律按不可后退处理，
    /// 防止重置完成前的 HistoryChanged 把返回条闪出来。
    history_reset_pending: AtomicBool,
}

/// 进入推荐页时对现有文档的处理方式。
#[derive(Debug, PartialEq, Eq)]
enum ShowIntent {
    /// 重新导航（首次、失败后按普通入口进入、切主题/语言、重试）。
    Navigate,
    /// 已就绪且主题与语言一致：直接显示，保留筛选/详情/滚动位置。
    RetainedReady,
    /// 已失败且主题与语言一致：继续显示失败页，等待用户点「重试」。
    RetainedFailed,
}

fn show_intent(phase: u8, same_appearance: bool, retry: bool) -> ShowIntent {
    if retry || !same_appearance {
        return ShowIntent::Navigate;
    }
    match phase {
        PHASE_READY => ShowIntent::RetainedReady,
        PHASE_FAILED => ShowIntent::RetainedFailed,
        _ => ShowIntent::Navigate,
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PageStateEvent {
    generation: u64,
    status: &'static str,
    reason: Option<&'static str>,
    can_go_back: Option<bool>,
}

/// 推荐页商务合作 mailto：交给主界面弹窗确认，不直接打开系统处理器。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MailtoFallbackEvent {
    email: String,
    subject: Option<String>,
}

/// 推荐页当前画面快照（PNG data URL）与逻辑矩形（相对主窗口客户区）。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationsPreview {
    image_data_url: String,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

/// 抓取推荐页快照的等待上限：WebView2 CapturePreview 正常在数十毫秒内完成；
/// 超时按失败处理，由前端回退到「临时切到设置页」，不阻塞用户。
const MAILTO_PREVIEW_TIMEOUT: Duration = Duration::from_millis(1_500);

fn can_capture_mailto_preview(phase: u8, visible: bool) -> bool {
    phase == PHASE_READY && visible
}

fn preview_from_capture(
    bytes: Vec<u8>,
    position: LogicalPosition<f64>,
    size: LogicalSize<f64>,
) -> Result<RecommendationsPreview, String> {
    if bytes.is_empty() {
        return Err("capture_empty".to_owned());
    }
    Ok(RecommendationsPreview {
        image_data_url: format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ),
        left: position.x,
        top: position.y,
        width: size.width,
        height: size.height,
    })
}

/// mailto 地址与主题（供弹窗展示与后续打开）。
fn mailto_parts(url: &Url) -> Option<(String, Option<String>)> {
    if url.scheme() != "mailto" {
        return None;
    }
    let email = url.path().trim().trim_matches('/');
    if email.is_empty() || email.len() > 320 {
        return None;
    }
    let subject = url
        .query_pairs()
        .find(|(key, _)| key == "subject")
        .map(|(_, value)| value.into_owned());
    Some((email.to_owned(), subject))
}

/// 把 mailto 点击转成主界面弹窗事件：保存待处理地址并通知前端。
fn queue_mailto_fallback(app: &AppHandle, url: &Url) {
    let Some((email, subject)) = mailto_parts(url) else {
        log(format!(
            "event=mailto_fallback phase=queued result=failed reason=invalid_mailto"
        ));
        return;
    };
    let state = app.state::<RecommendationsState>();
    if let Ok(mut slot) = state.pending_mailto.lock() {
        *slot = Some(url.as_str().to_owned());
    }
    let _ = app.emit(
        "recommendations-mailto",
        MailtoFallbackEvent {
            email: email.clone(),
            subject,
        },
    );
    log(format!(
        "event=mailto_fallback phase=queued result=passed email={email}"
    ));
}

/// 弹窗动作：打开邮件应用 / 打开默认应用设置 / 取消。
#[tauri::command]
pub fn open_recommendations_mailto(app: AppHandle, action: String) -> Result<(), String> {
    let state = app.state::<RecommendationsState>();
    let pending = state
        .pending_mailto
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    match action.as_str() {
        "open" => {
            let url = pending.ok_or_else(|| "no_pending_mailto".to_owned())?;
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|_| "open_mailto_failed".to_owned())?;
            log("event=mailto_fallback action=open result=passed".to_owned());
            Ok(())
        }
        "settings" => {
            app.opener()
                .open_url("ms-settings:defaultapps", None::<&str>)
                .map_err(|_| "open_mail_settings_failed".to_owned())?;
            log("event=mailto_fallback action=settings result=passed".to_owned());
            Ok(())
        }
        "dismiss" => {
            log("event=mailto_fallback action=dismiss result=passed".to_owned());
            Ok(())
        }
        _ => Err("unknown_mailto_action".to_owned()),
    }
}

#[cfg(windows)]
fn start_preview_capture(
    webview: &Webview,
) -> Result<std::sync::mpsc::Receiver<Result<Vec<u8>, String>>, String> {
    use std::sync::mpsc;
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;

    let (tx, rx) = mpsc::channel::<Result<Vec<u8>, String>>();
    let call_tx = tx.clone();
    webview
        .with_webview(move |platform| unsafe {
            let core = match platform.controller().CoreWebView2() {
                Ok(core) => core,
                Err(error) => {
                    let _ = call_tx.send(Err(format!("controller:{error}")));
                    return;
                }
            };
            let stream = match CreateStreamOnHGlobal(HGLOBAL::default(), true) {
                Ok(stream) => stream,
                Err(error) => {
                    let _ = call_tx.send(Err(format!("stream:{error}")));
                    return;
                }
            };
            let stream_for_handler = stream.clone();
            let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
                let bytes = match result {
                    Ok(()) => read_captured_stream(&stream_for_handler),
                    Err(error) => Err(format!("capture:{error}")),
                };
                let _ = tx.send(bytes);
                Ok(())
            }));
            if let Err(error) = core.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &handler,
            ) {
                let _ = call_tx.send(Err(format!("start:{error}")));
            }
        })
        .map_err(|error| format!("dispatch:{error}"))?;
    Ok(rx)
}

#[cfg(windows)]
unsafe fn read_captured_stream(
    stream: &windows::Win32::System::Com::IStream,
) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;
    use windows::Win32::System::Com::STREAM_SEEK_SET;

    stream
        .Seek(0, STREAM_SEEK_SET, None)
        .map_err(|error| format!("stream_seek:{error}"))?;
    let mut bytes = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let mut read = 0u32;
        let hr = stream.Read(
            buffer.as_mut_ptr() as *mut c_void,
            buffer.len() as u32,
            Some(&mut read),
        );
        if let Err(error) = hr.ok() {
            return Err(format!("stream_read:{}", error.code().0));
        }
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read as usize]);
    }
    Ok(bytes)
}

#[cfg(not(windows))]
fn start_preview_capture(
    _webview: &Webview,
) -> Result<std::sync::mpsc::Receiver<Result<Vec<u8>, String>>, String> {
    Err("推荐页面仅在 Windows 上提供".to_owned())
}

/// 推荐页「商务合作」弹窗：抓一帧推荐页当前画面快照并返回逻辑矩形。
/// 只读不改状态；抓图失败由前端回退到原「临时切到设置页」方案。
#[tauri::command]
pub async fn capture_recommendations_preview(
    app: AppHandle,
) -> Result<RecommendationsPreview, String> {
    let state = app.state::<RecommendationsState>();
    let phase = state.phase.load(Ordering::Acquire);
    let visible = state.visible.load(Ordering::Acquire);
    if !can_capture_mailto_preview(phase, visible) {
        log(format!(
            "event=mailto_dialog phase=capture result=skipped reason=not_ready phase={} visible={visible}",
            phase_label(phase)
        ));
        return Err("recommendations_not_ready".to_owned());
    }
    let Some(webview) = app.get_webview(LABEL) else {
        log("event=mailto_dialog phase=capture result=failed reason=webview_missing".to_owned());
        return Err("recommendations_webview_missing".to_owned());
    };
    let Some((position, size)) = layout(&app) else {
        log("event=mailto_dialog phase=capture result=failed reason=layout_unavailable".to_owned());
        return Err("recommendations_layout_unavailable".to_owned());
    };
    let receiver = match start_preview_capture(&webview) {
        Ok(receiver) => receiver,
        Err(reason) => {
            log(format!(
                "event=mailto_dialog phase=capture result=failed reason=start_failed detail={reason}"
            ));
            return Err(reason);
        }
    };
    let bytes = match tauri::async_runtime::spawn_blocking(move || {
        receiver.recv_timeout(MAILTO_PREVIEW_TIMEOUT)
    })
    .await
    {
        Ok(Ok(Ok(bytes))) => bytes,
        Ok(Ok(Err(reason))) => {
            log(format!(
                "event=mailto_dialog phase=capture result=failed reason=stream_failed detail={reason}"
            ));
            return Err(reason);
        }
        Ok(Err(std::sync::mpsc::RecvTimeoutError::Timeout)) => {
            log("event=mailto_dialog phase=capture result=failed reason=timeout".to_owned());
            return Err("capture_timeout".to_owned());
        }
        Ok(Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) => {
            log("event=mailto_dialog phase=capture result=failed reason=disconnected".to_owned());
            return Err("capture_disconnected".to_owned());
        }
        Err(error) => {
            log(format!(
                "event=mailto_dialog phase=capture result=failed reason=task_failed detail={error}"
            ));
            return Err("capture_task_failed".to_owned());
        }
    };
    let preview = match preview_from_capture(bytes, position, size) {
        Ok(preview) => preview,
        Err(reason) => {
            log(format!(
                "event=mailto_dialog phase=capture result=failed reason={reason}"
            ));
            return Err(reason);
        }
    };
    log(format!(
        "event=mailto_dialog phase=capture result=passed left={} top={} width={} height={} image_chars={}",
        preview.left,
        preview.top,
        preview.width,
        preview.height,
        preview.image_data_url.len()
    ));
    Ok(preview)
}

/// 弹窗打开期间临时隐藏推荐页子 WebView：保留文档与 generation，不挂起，
/// 这样关闭弹窗后无需重载页面。
#[tauri::command]
pub fn hide_recommendations_for_mailto_dialog(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RecommendationsState>();
    let phase = state.phase.load(Ordering::Acquire);
    if !can_capture_mailto_preview(phase, state.visible.load(Ordering::Acquire)) {
        log(format!(
            "event=mailto_dialog phase=hide result=skipped reason=not_visible phase={}",
            phase_label(phase)
        ));
        return Ok(());
    }
    let Some(webview) = app.get_webview(LABEL) else {
        log("event=mailto_dialog phase=hide result=failed reason=webview_missing".to_owned());
        return Err("recommendations_webview_missing".to_owned());
    };
    if let Err(error) = webview.hide() {
        log(format!(
            "event=mailto_dialog phase=hide result=failed reason=hide_failed detail={error}"
        ));
        return Err(format!("无法隐藏推荐页面: {error}"));
    }
    state.visible.store(false, Ordering::Release);
    state.mailto_dialog_hidden.store(true, Ordering::Release);
    log("event=mailto_dialog phase=hide result=passed".to_owned());
    Ok(())
}

/// 弹窗关闭后恢复被临时隐藏的推荐页子 WebView（保留滚动/筛选/详情状态）。
#[tauri::command]
pub fn restore_recommendations_after_mailto_dialog(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RecommendationsState>();
    if !state.mailto_dialog_hidden.swap(false, Ordering::AcqRel) {
        log("event=mailto_dialog phase=restore result=skipped reason=not_hidden".to_owned());
        return Ok(());
    }
    let phase = state.phase.load(Ordering::Acquire);
    if phase != PHASE_READY {
        log(format!(
            "event=mailto_dialog phase=restore result=skipped reason=phase_changed phase={}",
            phase_label(phase)
        ));
        return Ok(());
    }
    let Some(webview) = app.get_webview(LABEL) else {
        log("event=mailto_dialog phase=restore result=failed reason=webview_missing".to_owned());
        fail_recommendations_after_restore(&app, &state);
        return Err("recommendations_webview_missing".to_owned());
    };
    if let Some((position, size)) = layout(&app) {
        let _ = webview.set_position(position);
        let _ = webview.set_size(size);
    }
    #[cfg(windows)]
    crate::webview_memory::resume(&webview, "recommendations", "mailto_dialog_closed", true);
    if let Err(error) = webview.show() {
        log(format!(
            "event=mailto_dialog phase=restore result=failed reason=show_failed detail={error}"
        ));
        fail_recommendations_after_restore(&app, &state);
        return Err(format!("无法恢复推荐页面: {error}"));
    }
    state.visible.store(true, Ordering::Release);
    #[cfg(windows)]
    if crate::main_window_hidden(&app) {
        crate::webview_memory::suspend(&webview, "recommendations", "parent_hidden", true);
    }
    log("event=mailto_dialog phase=restore result=passed".to_owned());
    Ok(())
}

/// 恢复子 WebView 失败时把推荐页转为可重试的失败态：否则主界面会停留在空白
/// 推荐页，用户只能切换侧栏才能恢复。
fn fail_recommendations_after_restore(app: &AppHandle, state: &RecommendationsState) {
    state.phase.store(PHASE_FAILED, Ordering::Release);
    state.visible.store(false, Ordering::Release);
    emit_failed(
        app,
        state.generation.load(Ordering::Acquire),
        "restore_failed",
    );
}

fn log(message: String) {
    sayall_windows::gatt_note(format!("feature=recommendations {message}"));
}

fn emit_ready(app: &AppHandle, generation: u64) {
    let state = app.state::<RecommendationsState>();
    let _ = app.emit(
        EVENT_NAME,
        PageStateEvent {
            generation,
            status: "ready",
            reason: None,
            can_go_back: Some(state.can_go_back.load(Ordering::Acquire)),
        },
    );
}

fn emit_failed(app: &AppHandle, generation: u64, reason: &'static str) {
    let _ = app.emit(
        EVENT_NAME,
        PageStateEvent {
            generation,
            status: "failed",
            reason: Some(reason),
            can_go_back: None,
        },
    );
}

/// 主文档导航超时；与 Mac 的 `RemoteWebPageConfiguration.timeout = 20` 对齐。
#[cfg(windows)]
const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(20);

/// 为每次允许的导航启动看门狗。
///
/// 前端超时只覆盖容器主动发起的 show/retry；网页自己触发的整页导航（例如站点内的
/// 语言切换、重新加载）不会经过前端的计时器。Mac 容器在每次导航开始时都启动超时，
/// 这里补齐同样的覆盖：20 秒内没有完成就停止导航并显示失败页。
#[cfg(windows)]
fn arm_navigation_timeout(app: &AppHandle, navigation_id: u64) {
    let state = app.state::<RecommendationsState>();
    let token = state.nav_timeout_token.fetch_add(1, Ordering::AcqRel) + 1;
    let timeout_app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("sayall-recommendations-timeout".to_owned())
        .spawn(move || {
            std::thread::sleep(NAVIGATION_TIMEOUT);
            let state = timeout_app.state::<RecommendationsState>();
            if state.nav_timeout_token.load(Ordering::Acquire) != token {
                return;
            }
            if state.phase.load(Ordering::Acquire) != PHASE_LOADING {
                return;
            }
            if state.expected_navigation.load(Ordering::Acquire) != navigation_id {
                return;
            }
            state.expected_navigation.store(0, Ordering::Release);
            state
                .reset_history_after_navigation
                .store(false, Ordering::Release);
            state.phase.store(PHASE_FAILED, Ordering::Release);
            state.visible.store(false, Ordering::Release);
            state.mailto_dialog_hidden.store(false, Ordering::Release);
            if let Some(webview) = timeout_app.get_webview(LABEL) {
                let _ = webview.with_webview(|platform| unsafe {
                    if let Ok(core) = platform.controller().CoreWebView2() {
                        let _ = core.Stop();
                    }
                });
                let _ = webview.hide();
                #[cfg(windows)]
                crate::webview_memory::suspend(&webview, "recommendations", "timeout", true);
            }
            let generation = state.generation.load(Ordering::Acquire);
            emit_failed(&timeout_app, generation, "timeout");
            log(format!(
                "event=navigation phase=completed result=failed reason=timeout nav_id={navigation_id} generation={generation}"
            ));
        });
    if let Err(error) = spawned {
        log(format!(
            "event=navigation phase=completed result=failed reason=timeout_spawn_failed error={error}"
        ));
    }
}

fn about_blank() -> Url {
    Url::parse("about:blank").expect("about:blank 是固定合法地址")
}

/// 推荐站只支持简体中文与英文；任何非 `en` 值都按中文处理（与 Mac
/// `language.hasPrefix("en")` 同语义）。
fn normalized_language(language: &str) -> &'static str {
    if language.to_ascii_lowercase().starts_with("en") {
        "en"
    } else {
        "zh-Hans"
    }
}

#[cfg(test)]
fn page_url(theme: &str, language: &str) -> Url {
    page_url_with_accent(theme, language, None)
}

fn page_url_with_accent(theme: &str, language: &str, accent: Option<&str>) -> Url {
    let theme = if theme == "dark" { "dark" } else { "light" };
    let base = if normalized_language(language) == "en" {
        ENGLISH_PAGE_URL
    } else {
        PAGE_URL
    };
    let mut url = Url::parse(base).expect("推荐页地址是固定合法地址");
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("embed", "app");
        query.append_pair("appPlatform", "windows");
        query.append_pair("theme", theme);
        if let Some(accent) = accent_param(accent) {
            query.append_pair("accent", &accent);
        }
    }
    url
}

/// 官网推荐页的 `accent` 参数：6 位十六进制，不带 `#`；非法值忽略，
/// 让官网回退到自己的默认蓝色。
fn accent_param(accent: Option<&str>) -> Option<String> {
    accent
        .map(str::trim)
        .filter(|value| value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(|value| value.to_ascii_uppercase())
}

/// 当前 Windows 系统强调色（应用 UI 的强调色来源），格式化为 `RRGGBB`。
/// 读取失败时回退到 `src/styles.css` 的内置强调色 `#5F62DB`，与 App UI 的
/// 降级表现一致；不把「读不到系统色」翻译成官网默认蓝色。
fn system_accent_hex() -> String {
    let fallback = || "5F62DB".to_owned();
    crate::accent::read_system_accent_color()
        .map(|color| format!("{:02X}{:02X}{:02X}", color.r, color.g, color.b))
        .unwrap_or_else(fallback)
}

/// 原地更新嵌入页强调色：改官网 `.rec-root` 的 `--rec-accent`，并用
/// `history.replaceState` 同步 URL 里的 `accent`，不重新导航。整页重载会让
/// 官网 header 和缩放布局闪一帧，用户要求换主题色时不出现明显闪动。
fn accent_update_script(accent: &str) -> String {
    debug_assert!(
        accent.len() == 6 && accent.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "accent 必须是 6 位十六进制"
    );
    format!(
        "(() => {{ const root = document.querySelector('.rec-root'); if (root) {{ root.style.setProperty('--rec-accent', '#{accent}'); }} const url = new URL(location.href); url.searchParams.set('accent', '{accent}'); history.replaceState(history.state, '', url); }})();"
    )
}

/// 当前推荐页路径中，语言前缀之后的后缀（含前导 `/`）。
fn recommendation_suffix(path: &str) -> Option<&str> {
    path.strip_prefix("/en/recommendations")
        .or_else(|| path.strip_prefix("/recommendations"))
}

/// 重新加载当前页面（保留 `item` 等站内参数），套用新的 App 主题与语言。
///
/// Mac 的容器在重试/切外观时重载 `state.currentURL`；这里同理，避免详情页
/// 失败后重试把用户丢回列表。地址不合法或仍在 `about:blank` 时回落到列表页。
#[cfg(test)]
fn embedded_destination(current: Option<&Url>, theme: &str, language: &str) -> Url {
    embedded_destination_with_accent(current, theme, language, None)
}

fn embedded_destination_with_accent(
    current: Option<&Url>,
    theme: &str,
    language: &str,
    accent: Option<&str>,
) -> Url {
    let language = normalized_language(language);
    let Some(current) =
        current.filter(|url| url.as_str() != "about:blank" && is_allowed_navigation(url))
    else {
        return page_url_with_accent(theme, language, accent);
    };

    let base = if language == "en" {
        ENGLISH_PAGE_URL
    } else {
        PAGE_URL
    };
    let mut target = Url::parse(base).expect("推荐页地址是固定合法地址");
    if let Some(suffix) = recommendation_suffix(current.path()) {
        if !suffix.is_empty() && suffix != "/" {
            let joined = format!("{}{}", target.path(), suffix.trim_start_matches('/'));
            target.set_path(&joined);
        }
    }
    target.set_fragment(current.fragment());

    let query: Vec<(String, String)> = current
        .query_pairs()
        .filter(|(key, _)| !matches!(key.as_ref(), "embed" | "appPlatform" | "theme" | "accent"))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    target
        .query_pairs_mut()
        .append_pair("embed", "app")
        .append_pair("appPlatform", "windows")
        .append_pair("theme", if theme == "dark" { "dark" } else { "light" });
    if let Some(accent) = accent_param(accent) {
        target.query_pairs_mut().append_pair("accent", &accent);
    }
    if !query.is_empty() {
        target.query_pairs_mut().extend_pairs(query);
    }
    target
}

/// 只允许官网推荐页在主视图内导航。外部链接由调用方转交系统浏览器。
fn is_allowed_navigation(url: &Url) -> bool {
    if url.as_str() == "about:blank" {
        return true;
    }
    if url.scheme() != "https" || url.host_str() != Some("sayall.app") {
        return false;
    }
    // 带用户信息/密码的地址不进入 App 内嵌视图。
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let path = url.path();
    ["/recommendations", "/en/recommendations"]
        .iter()
        .any(|base| path == *base || path.starts_with(&format!("{base}/")))
}

/// 「打开官网」的目标：保留当前详情参数，去掉 App 内嵌专用参数。
fn browser_destination(current: Option<&Url>, language: &str) -> Url {
    let fallback = if normalized_language(language) == "en" {
        ENGLISH_PAGE_URL
    } else {
        PAGE_URL
    };
    let Some(current) = current else {
        return Url::parse(fallback).expect("推荐页地址是固定合法地址");
    };
    if current.as_str() == "about:blank" || !is_allowed_navigation(current) {
        return Url::parse(fallback).expect("推荐页地址是固定合法地址");
    }

    let english = current.path().starts_with("/en/");
    let mut target = Url::parse(if english { ENGLISH_PAGE_URL } else { PAGE_URL })
        .expect("推荐页地址是固定合法地址");
    target.set_path(current.path());
    target.set_fragment(current.fragment());

    let query: Vec<(String, String)> = current
        .query_pairs()
        .filter(|(key, _)| !matches!(key.as_ref(), "embed" | "appPlatform" | "theme" | "accent"))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    if !query.is_empty() {
        target.query_pairs_mut().extend_pairs(query);
    }
    target
}

/// 站外链接是否允许交给系统打开：https 与 mailto（推荐页「商务合作」是
/// `mailto:support@sayall.app`，对齐 Mac 用系统默认邮件客户端）。
fn is_openable_external(url: &Url) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        // 邮件地址在 path 里；不允许空地址或只带 query 的 mailto。
        "mailto" => !url.path().is_empty(),
        _ => false,
    }
}

/// 站外导航分流：mailto 走弹窗确认，其余 https 交给系统浏览器。
fn handle_external_navigation(app: &AppHandle, url: &Url) {
    if url.scheme() == "mailto" {
        queue_mailto_fallback(app, url);
    } else {
        open_external(app, url);
    }
}

fn open_external(app: &AppHandle, url: &Url) {
    if !is_openable_external(url) {
        log(format!(
            "event=navigation_blocked result=blocked reason=unsupported_url scheme={}",
            url.scheme()
        ));
        return;
    }
    let action = if url.scheme() == "mailto" {
        "mail"
    } else {
        "browser"
    };
    match app.opener().open_url(url.as_str(), None::<&str>) {
        Ok(()) => log(format!("event=external_link action={action} result=passed")),
        Err(error) => log(format!(
            "event=external_link action={action} result=failed error={error}"
        )),
    }
}

/// 顶部「返回上一页」条的高度（与 Mac 的 44pt 行高一致）。
const BACK_BAR_HEIGHT: f64 = 44.0;

fn back_bar_offset(state: &RecommendationsState) -> f64 {
    if state.phase.load(Ordering::Acquire) == PHASE_READY
        && state.can_go_back.load(Ordering::Acquire)
    {
        BACK_BAR_HEIGHT
    } else {
        0.0
    }
}

fn header_offset(state: &RecommendationsState) -> f64 {
    f64::from_bits(state.header_offset_bits.load(Ordering::Acquire))
}

fn clamped_header_offset(offset: f64) -> f64 {
    if offset.is_finite() {
        offset.clamp(0.0, 200.0)
    } else {
        0.0
    }
}

/// 前端把主界面顶部横幅的实测高度同步过来（px）：推荐页子 WebView 随之下移，
/// 不遮挡横幅；横幅消失时回传 0。可见时立即重排。
#[tauri::command]
pub fn set_recommendations_header_offset(app: AppHandle, offset: f64) {
    let state = app.state::<RecommendationsState>();
    state
        .header_offset_bits
        .store(clamped_header_offset(offset).to_bits(), Ordering::Release);
    relayout(&app);
}

/// 子 WebView 的边界：标题栏与固定侧栏之外、顶部返回条之下的整个客户区。
fn layout_with_top(app: &AppHandle, top: f64) -> Option<(LogicalPosition<f64>, LogicalSize<f64>)> {
    let window = app.get_window("main")?;
    let scale = window.scale_factor().ok()?;
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    let content_top = TITLEBAR_HEIGHT + top;
    Some((
        LogicalPosition::new(SIDEBAR_WIDTH, content_top),
        LogicalSize::new(
            (size.width - SIDEBAR_WIDTH - CONTENT_GAP).max(1.0),
            (size.height - content_top - CONTENT_GAP).max(1.0),
        ),
    ))
}

fn layout(app: &AppHandle) -> Option<(LogicalPosition<f64>, LogicalSize<f64>)> {
    let state = app.state::<RecommendationsState>();
    layout_with_top(app, back_bar_offset(&state) + header_offset(&state))
}

/// 主窗口尺寸变化时保持侧栏宽度不变（`auto_resize` 按比例缩放会留下空隙）。
pub fn relayout(app: &AppHandle) {
    let state = app.state::<RecommendationsState>();
    if !state.visible.load(Ordering::Acquire) {
        return;
    }
    let Some(webview) = app.get_webview(LABEL) else {
        return;
    };
    if let Some((position, size)) = layout(app) {
        let _ = webview.set_position(position);
        let _ = webview.set_size(size);
    }
}

#[tauri::command]
pub async fn show_recommendations(
    app: AppHandle,
    theme: Option<String>,
    language: Option<String>,
) -> Result<u64, String> {
    present(
        app,
        theme.as_deref().unwrap_or("light"),
        language.as_deref().unwrap_or("zh-Hans"),
        false,
    )
    .await
}

/// 重试：重新加载当前页面（保留 `?item=` 详情参数），与 Mac 容器一致。
#[tauri::command]
pub async fn retry_recommendations(
    app: AppHandle,
    theme: Option<String>,
    language: Option<String>,
) -> Result<u64, String> {
    present(
        app,
        theme.as_deref().unwrap_or("light"),
        language.as_deref().unwrap_or("zh-Hans"),
        true,
    )
    .await
}

async fn present(app: AppHandle, theme: &str, language: &str, retry: bool) -> Result<u64, String> {
    let theme = if theme == "dark" { "dark" } else { "light" };
    let language = normalized_language(language);
    // 官网嵌入页面的强调色跟 Windows 系统强调色（应用 UI 同源）；读不到时
    // 使用 App 的内置强调色回退，避免退回官网默认蓝色。
    let accent = Some(system_accent_hex());
    let accent_label = accent.as_deref().unwrap_or("none");
    let state = app.state::<RecommendationsState>();
    let generation = state
        .generation
        .fetch_add(1, Ordering::AcqRel)
        .saturating_add(1);
    // 新请求开始后，旧导航的完成回调不再代表当前页面。
    state.expected_navigation.store(0, Ordering::Release);
    state.document_status.store(0, Ordering::Release);
    state.nav_timeout_token.fetch_add(1, Ordering::AcqRel);
    state
        .reset_history_after_navigation
        .store(false, Ordering::Release);
    // 新导航从顶部开始；只有已就绪且可后退时才给「返回上一页」条留位。
    // 顶部横幅与导航状态无关，创建/重导航时也要让位（2026-12-14 遮挡修复）。
    let (position, size) = layout_with_top(&app, header_offset(&state))
        .ok_or_else(|| "无法读取主窗口尺寸".to_owned())?;

    if let Some(webview) = app.get_webview(LABEL) {
        webview
            .set_position(position)
            .map_err(|error| format!("无法调整推荐页面位置: {error}"))?;
        webview
            .set_size(size)
            .map_err(|error| format!("无法调整推荐页面大小: {error}"))?;
        // 网页背景在初始化脚本里设为透明；这里让 WebView 自身画布跟随 App 主题，
        // 这样推荐页的空白区域与设置页等内容区同色。
        let _ = webview.set_background_color(Some(canvas_color(theme)));

        let same_theme = state
            .theme
            .lock()
            .map(|value| value.as_str() == theme)
            .unwrap_or(false);
        let same_language = state
            .language
            .lock()
            .map(|value| value.as_str() == language)
            .unwrap_or(false);
        let current = webview.url().ok();
        let current_accent = current.as_ref().and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "accent")
                .map(|(_, value)| value.into_owned())
        });
        // 系统强调色变化后，已就绪页面也要重新导航，否则官网会一直保留旧色。
        let same_accent =
            accent_param(current_accent.as_deref()) == accent_param(accent.as_deref());
        let same_appearance = same_theme && same_language && same_accent;
        let phase = state.phase.load(Ordering::Acquire);
        match show_intent(phase, same_appearance, retry) {
            ShowIntent::RetainedReady => {
                state.mailto_dialog_hidden.store(false, Ordering::Release);
                state.visible.store(true, Ordering::Release);
                if let Some((position, size)) = layout(&app) {
                    let _ = webview.set_position(position);
                    let _ = webview.set_size(size);
                }
                // 离开页面时子 WebView 已挂起；重新打开前先恢复（可见时会自动恢复，
                // 这里显式调用保证 controller 也被重新置为可见）。
                #[cfg(windows)]
                crate::webview_memory::resume(&webview, "recommendations", "shown", true);
                webview
                    .show()
                    .map_err(|error| format!("无法显示推荐页面: {error}"))?;
                // 主窗口隐藏时（启动即隐藏/后台恢复页面）子 WebView 仍会创建；
                // 立刻挂起，等主窗口显示时由 resume_if_active 恢复。
                #[cfg(windows)]
                if crate::main_window_hidden(&app) {
                    crate::webview_memory::suspend(
                        &webview,
                        "recommendations",
                        "parent_hidden",
                        true,
                    );
                }
                emit_ready(&app, generation);
                log(format!(
                    "event=show phase=completed result=passed mode=retained phase=ready generation={generation} theme={theme} language={language} accent={accent_label} can_go_back={}",
                    state.can_go_back.load(Ordering::Acquire)
                ));
                return Ok(generation);
            }
            ShowIntent::RetainedFailed => {
                state.mailto_dialog_hidden.store(false, Ordering::Release);
                state.visible.store(false, Ordering::Release);
                let _ = webview.hide();
                #[cfg(windows)]
                crate::webview_memory::suspend(
                    &webview,
                    "recommendations",
                    "retained_failure",
                    true,
                );
                emit_failed(&app, generation, "retained_failure");
                log(format!(
                    "event=show phase=completed result=passed mode=retained phase=failed generation={generation} theme={theme} language={language} accent={accent_label}"
                ));
                return Ok(generation);
            }
            ShowIntent::Navigate => {}
        }

        let target =
            embedded_destination_with_accent(current.as_ref(), theme, language, accent.as_deref());
        if let Ok(mut value) = state.theme.lock() {
            *value = theme.to_owned();
        }
        if let Ok(mut value) = state.language.lock() {
            *value = language.to_owned();
        }
        state.phase.store(PHASE_LOADING, Ordering::Release);
        // 主题/语言/强调色切换是「同一页换一套外观或语言」，不是一次新的浏览。用
        // `location.replace` 替换当前历史条目，否则旧页面会留在后退栈里，
        // 深色模式下刚打开/刚切换就会出现不该有的「返回上一页」条。
        // 只对已就绪文档这样做：加载中的文档执行脚本可能被导航丢弃。
        let replace_mode = match (same_theme, same_language, same_accent) {
            (false, false, _) => "appearance_replace",
            (false, true, _) => "theme_replace",
            (true, false, _) => "language_replace",
            (true, true, false) => "accent_replace",
            (true, true, true) => "reuse",
        };
        let mode = if retry {
            state
                .reset_history_after_navigation
                .store(true, Ordering::Release);
            webview
                .navigate(target)
                .map_err(|error| format!("无法加载推荐页面: {error}"))?;
            "retry"
        } else if !same_appearance && phase == PHASE_READY {
            let script = format!(
                "window.location.replace({});",
                serde_json::to_string(&target)
                    .map_err(|error| format!("无法编码推荐页地址: {error}"))?
            );
            match webview.eval(&script) {
                Ok(()) => replace_mode,
                Err(error) => {
                    log(format!(
                        "event=appearance_reload phase=completed result=failed reason=eval_failed error={error}"
                    ));
                    webview
                        .navigate(target)
                        .map_err(|error| format!("无法加载推荐页面: {error}"))?;
                    "reuse"
                }
            }
        } else {
            state
                .reset_history_after_navigation
                .store(true, Ordering::Release);
            webview
                .navigate(target)
                .map_err(|error| format!("无法加载推荐页面: {error}"))?;
            "reuse"
        };
        log(format!(
            "event=show phase=completed result=passed mode={mode} generation={generation} theme={theme} language={language} accent={accent_label}"
        ));
        return Ok(generation);
    }

    let window = app
        .get_window("main")
        .ok_or_else(|| "找不到主窗口".to_owned())?;
    let new_window_app = app.clone();
    let builder = WebviewBuilder::new(LABEL, WebviewUrl::External(about_blank()))
        .background_color(canvas_color(theme))
        .initialization_script(HIDE_SCROLLBARS_SCRIPT)
        // 主视图只允许推荐页；站外链接由 NavigationStarting 里的用户手势判定
        // 交给系统浏览器（见 attach_navigation_observers），这里不再自动开浏览器。
        .on_navigation(|url| is_allowed_navigation(url))
        .on_new_window(move |url, _features| {
            handle_external_navigation(&new_window_app, &url);
            tauri::webview::NewWindowResponse::Deny
        });

    let webview = window
        .add_child(builder, LogicalPosition::new(OFFSCREEN_X, 0.0), size)
        .map_err(|error| {
            // 2026-12-12 1.9.95 现场：窗口配置里的 `additionalBrowserArgs` 让主
            // WebView 与子 WebView 的 WebView2 环境选项不一致，第二个 WebView
            // 稳定报 0x8007139F。错误只进结构化日志，前端保持固定失败文案。
            log(format!(
                "event=show phase=completed result=failed stage=create_webview generation={generation} error={error}"
            ));
            format!("无法创建推荐页面容器: {error}")
        })?;
    webview
        .hide()
        .map_err(|error| format!("无法隐藏推荐页面容器: {error}"))?;
    if let Ok(mut value) = state.theme.lock() {
        *value = theme.to_owned();
    }
    if let Ok(mut value) = state.language.lock() {
        *value = language.to_owned();
    }
    state.phase.store(PHASE_LOADING, Ordering::Release);
    attach_navigation_observers(&webview, app.clone())?;
    let target = if retry {
        embedded_destination_with_accent(None, theme, language, accent.as_deref())
    } else {
        page_url_with_accent(theme, language, accent.as_deref())
    };
    state
        .reset_history_after_navigation
        .store(true, Ordering::Release);
    webview
        .navigate(target)
        .map_err(|error| format!("无法加载推荐页面: {error}"))?;
    log(format!(
        "event=show phase=completed result=passed mode=create generation={generation} theme={theme} language={language} accent={accent_label}"
    ));
    Ok(generation)
}

/// 系统强调色变化时的快速路径：页面已就绪且可见时只改 CSS 变量，不导航。
/// 页面未就绪或已隐藏时静默 no-op；下一次 present 会读取最新系统色。
#[tauri::command]
pub fn update_recommendations_accent(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RecommendationsState>();
    if !state.visible.load(Ordering::Acquire) || state.phase.load(Ordering::Acquire) != PHASE_READY
    {
        return Ok(());
    }
    let Some(webview) = app.get_webview(LABEL) else {
        return Ok(());
    };
    let accent = system_accent_hex();
    match webview.eval(&accent_update_script(&accent)) {
        Ok(()) => {
            log(format!(
                "event=accent_apply phase=completed result=passed mode=in_place accent={accent}"
            ));
            Ok(())
        }
        Err(error) => {
            log(format!(
                "event=accent_apply phase=completed result=failed mode=in_place reason=eval_failed accent={accent} error={error}"
            ));
            Err(format!("无法更新推荐页强调色: {error}"))
        }
    }
}

#[tauri::command]
pub fn hide_recommendations(app: AppHandle) -> Result<(), String> {
    let state = app.state::<RecommendationsState>();
    state.mailto_dialog_hidden.store(false, Ordering::Release);
    state.visible.store(false, Ordering::Release);
    state.expected_navigation.store(0, Ordering::Release);
    state.nav_timeout_token.fetch_add(1, Ordering::AcqRel);
    state
        .reset_history_after_navigation
        .store(false, Ordering::Release);
    // 让仍在路上的完成事件带旧 generation，前端会忽略。
    let generation = state
        .generation
        .fetch_add(1, Ordering::AcqRel)
        .saturating_add(1);
    let phase = state.phase.load(Ordering::Acquire);
    let mut stopped = false;
    if let Some(webview) = app.get_webview(LABEL) {
        webview
            .hide()
            .map_err(|error| format!("无法隐藏推荐页面: {error}"))?;
        // 离开页面时停止本次加载，避免挂起的导航在后台继续占用网络/渲染资源。
        // Stop 可能触发 WebView 自动恢复，因此挂起必须放在它之后（消息按序执行）。
        if phase == PHASE_LOADING {
            stopped = true;
            let _ = webview.with_webview(|platform| unsafe {
                if let Ok(core) = platform.controller().CoreWebView2() {
                    let _ = core.Stop();
                }
            });
        }
        #[cfg(windows)]
        crate::webview_memory::suspend(&webview, "recommendations", "hidden", true);
    }
    log(format!(
        "event=hide phase=completed result=passed generation={generation} phase={} stopped={stopped}",
        phase_label(phase)
    ));
    Ok(())
}

/// 主窗口隐藏/最小化后挂起推荐页子 WebView：父窗口不可见时它一定不可见。
#[cfg(windows)]
pub fn suspend_for_parent_hidden(app: &AppHandle, reason: &'static str) {
    if let Some(webview) = app.get_webview(LABEL) {
        crate::webview_memory::suspend(&webview, "recommendations", reason, true);
    }
}

/// 主窗口恢复后，仅当推荐页自身仍处于可见状态时恢复；否则会把子 WebView
/// 盖到当前页面上。
#[cfg(windows)]
pub fn resume_if_active(app: &AppHandle, reason: &'static str) {
    let Some(state) = app.try_state::<RecommendationsState>() else {
        return;
    };
    if !state.visible.load(Ordering::Acquire) {
        return;
    }
    if let Some(webview) = app.get_webview(LABEL) {
        crate::webview_memory::resume(&webview, "recommendations", reason, true);
    }
}

/// 主窗口失焦/回焦时同步推荐页的内存目标级别（页面仍可见，不挂起）。
#[cfg(windows)]
pub fn set_memory_level_if_active(app: &AppHandle, reason: &'static str, low: bool) {
    let Some(state) = app.try_state::<RecommendationsState>() else {
        return;
    };
    if !state.visible.load(Ordering::Acquire) {
        return;
    }
    if let Some(webview) = app.get_webview(LABEL) {
        crate::webview_memory::set_memory_level(&webview, "recommendations", reason, low);
    }
}

#[tauri::command]
pub fn open_recommendations_website(app: AppHandle) -> Result<(), String> {
    let current = app
        .get_webview(LABEL)
        .and_then(|webview| webview.url().ok());
    let language = app
        .state::<RecommendationsState>()
        .language
        .lock()
        .map(|value| value.clone())
        .unwrap_or_else(|_| "zh-Hans".to_owned());
    let target = browser_destination(current.as_ref(), &language);
    match app.opener().open_url(target.as_str(), None::<&str>) {
        Ok(()) => {
            log(format!(
                "event=open_website phase=completed result=passed detail={}",
                if target.query_pairs().any(|(key, _)| key == "item") {
                    "with_item"
                } else {
                    "list"
                }
            ));
            Ok(())
        }
        Err(error) => {
            log(format!(
                "event=open_website phase=completed result=failed error={error}"
            ));
            Err(format!("无法打开浏览器: {error}"))
        }
    }
}

/// 顶部「返回上一页」：让子 WebView 后退；历史变化事件会更新占位与前端状态。
#[tauri::command]
pub fn go_back_recommendations(app: AppHandle) -> Result<(), String> {
    let Some(webview) = app.get_webview(LABEL) else {
        return Ok(());
    };
    webview
        .with_webview(|platform| unsafe {
            let Ok(core) = platform.controller().CoreWebView2() else {
                log("event=go_back phase=completed result=failed reason=controller".to_owned());
                return;
            };
            match core.GoBack() {
                Ok(()) => log("event=go_back phase=completed result=passed".to_owned()),
                Err(error) => log(format!(
                    "event=go_back phase=completed result=failed error={error}"
                )),
            }
        })
        .map_err(|error| format!("无法返回推荐页上一页: {error}"))
}

/// 判断一次导航完成事件是否属于当前等待中的导航；匹配时才消费等待中的 ID。
///
/// 不能像旧实现那样先 `swap(0)` 再比对：任何一次**不匹配**的完成事件（取消的
/// `about:blank`、上一代页面迟到的完成、站内跳转被新导航取代）都会把当前
/// 等待中的 ID 清掉，随后真正的完成事件被当成迟到事件忽略，推荐页永远停在
/// 「正在加载网页…」。2026-10-24 实证：首次加载超过两分钟，用户离开后重进，
/// 旧导航的完成事件先到并吞掉了新导航的等待 ID。
fn consume_matching_navigation(state: &RecommendationsState, navigation_id: u64) -> bool {
    let expected = state.expected_navigation.load(Ordering::Acquire);
    expected != 0
        && expected == navigation_id
        && state
            .expected_navigation
            .compare_exchange(expected, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
}

/// 监听 WebView2 的导航开始/完成事件。
///
/// Tauri 的 `on_page_load` 只能区分 started/finished，无法区分 HTTP/网络失败；
/// WebView2 的 `NavigationCompleted.IsSuccess` 能给出真实结果，因此这里直接挂
/// COM 事件。事件只在主视图导航时触发（子 frame 用另一套事件），与产品规范一致。
#[cfg(windows)]
fn attach_navigation_observers(webview: &Webview, app: AppHandle) -> Result<(), String> {
    use webview2_com::{
        CallDevToolsProtocolMethodCompletedHandler, CoTaskMemPWSTR, ExecuteScriptCompletedHandler,
        HistoryChangedEventHandler,
        Microsoft::Web::WebView2::Win32::{
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
            COREWEBVIEW2_WEB_ERROR_STATUS,
        },
        NavigationCompletedEventHandler, NavigationStartingEventHandler, ProcessFailedEventHandler,
    };
    use windows_core::{BOOL, PCWSTR, PWSTR};

    webview
        .with_webview(move |platform| unsafe {
            let Ok(core) = platform.controller().CoreWebView2() else {
                log("event=observer phase=completed result=failed stage=controller".to_owned());
                return;
            };

            let starting_app = app.clone();
            let starting = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    log("event=navigation phase=started result=failed reason=missing_args".to_owned());
                    return Ok(());
                };
                let mut navigation_id = 0u64;
                if args.NavigationId(&mut navigation_id).is_err() {
                    log("event=navigation phase=started result=failed reason=navigation_id".to_owned());
                    return Ok(());
                }
                let mut uri = PWSTR::null();
                if args.Uri(&mut uri).is_err() {
                    log(format!(
                        "event=navigation phase=started result=failed reason=uri nav_id={navigation_id}"
                    ));
                    return Ok(());
                }
                let uri = CoTaskMemPWSTR::from(uri).to_string();
                let parsed = Url::parse(&uri);
                let allowed = parsed
                    .as_ref()
                    .map(|url| is_allowed_navigation(url))
                    .unwrap_or(false);
                let path = parsed
                    .as_ref()
                    .map(|url| url.path().to_owned())
                    .unwrap_or_else(|_| "unparsed".to_owned());
                let mut user_initiated = BOOL(0);
                let user_initiated_read = args.IsUserInitiated(&mut user_initiated).is_ok();
                let mut redirected = BOOL(0);
                let _ = args.IsRedirected(&mut redirected);
                let state = starting_app.state::<RecommendationsState>();
                if allowed {
                    state
                        .expected_navigation
                        .store(navigation_id, Ordering::Release);
                    state.expected_generation.store(
                        state.generation.load(Ordering::Acquire),
                        Ordering::Release,
                    );
                    // 网页自己触发的整页导航也要进入 loading，才能被看门狗和
                    // 保留文档逻辑正确识别。
                    state.phase.store(PHASE_LOADING, Ordering::Release);
                    arm_navigation_timeout(&starting_app, navigation_id);
                    log(format!(
                        "event=navigation phase=started result=passed nav_id={navigation_id} allowed=true user_initiated={} redirected={} path={path} generation={}",
                        user_initiated.as_bool(),
                        redirected.as_bool(),
                        state.expected_generation.load(Ordering::Acquire)
                    ));
                    return Ok(());
                }

                // 站外地址：只有用户手势（点击）才交给系统浏览器；脚本重定向、
                // 自动跳转一律拦下，避免 App 在用户没点的情况下打开浏览器。
                let user_gesture = user_initiated_read && user_initiated.as_bool();
                if user_gesture {
                    if let Ok(url) = parsed.as_ref() {
                        handle_external_navigation(&starting_app, url);
                    }
                }
                log(format!(
                    "event=navigation phase=started result=blocked reason={} nav_id={navigation_id} user_initiated={} redirected={} path={path}",
                    if user_gesture {
                        "user_initiated_external"
                    } else {
                        "non_user_initiated"
                    },
                    user_initiated.as_bool(),
                    redirected.as_bool()
                ));
                let _ = args.SetCancel(true);
                Ok(())
            }));

            let completed_app = app.clone();
            let completed_core = core.clone();
            let completed = NavigationCompletedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    log("event=navigation phase=completed result=failed reason=missing_args"
                        .to_owned());
                    return Ok(());
                };
                let mut navigation_id = 0u64;
                if args.NavigationId(&mut navigation_id).is_err() {
                    log("event=navigation phase=completed result=failed reason=navigation_id"
                        .to_owned());
                    return Ok(());
                }
                let state = completed_app.state::<RecommendationsState>();
                let expected = state.expected_navigation.load(Ordering::Acquire);

                let mut success = BOOL(0);
                let success_read = args.IsSuccess(&mut success).is_ok();
                let mut status = COREWEBVIEW2_WEB_ERROR_STATUS(0);
                let _ = args.WebErrorStatus(&mut status);
                log(format!(
                    "event=navigation phase=completed result=observed nav_id={navigation_id} expected={expected} success={} success_read={success_read} web_error_status={}",
                    success.as_bool(),
                    status.0
                ));

                if !consume_matching_navigation(&state, navigation_id) {
                    log(format!(
                        "event=navigation phase=completed result=ignored reason={} nav_id={navigation_id} expected={expected}",
                        if expected == 0 {
                            "no_pending_navigation"
                        } else {
                            "stale_navigation"
                        }
                    ));
                    return Ok(());
                }
                let generation = state.expected_generation.load(Ordering::Acquire);

                // 主文档 HTTP 状态单独判定：WebView2 对 4xx/5xx 仍报 IsSuccess。
                // 只在接受本次导航后消费，避免迟到的完成事件吃掉新导航的状态。
                let document_status = state.document_status.swap(0, Ordering::AcqRel);
                let http_ok = document_status == 0 || (200..400).contains(&document_status);

                if !(success_read && success.as_bool() && http_ok) {
                    state
                        .reset_history_after_navigation
                        .store(false, Ordering::Release);
                    state.phase.store(PHASE_FAILED, Ordering::Release);
                    state.visible.store(false, Ordering::Release);
                    state.mailto_dialog_hidden.store(false, Ordering::Release);
                    if let Some(webview) = completed_app.get_webview(LABEL) {
                        let _ = webview.hide();
                        #[cfg(windows)]
                        crate::webview_memory::suspend(
                            &webview,
                            "recommendations",
                            "navigation_failed",
                            true,
                        );
                    }
                    let reason = if http_ok {
                        "navigation_failed"
                    } else {
                        "http_error"
                    };
                    emit_failed(&completed_app, generation, reason);
                    log(format!(
                        "event=navigation phase=completed result=failed generation={generation} http_status={document_status} web_error_status={} reason={reason}",
                        status.0
                    ));
                    return Ok(());
                }

                // 主文档已加载，但 Mac 容器要求网页显式报告 ready；站点在
                // mount 结束时设置 window.sayallWebPageState。读不到时保持
                // loading，由前端 20s 超时兜底（与 Mac 行为一致）。
                //
                // App 自己发起的重试/换主题/换语言/首次加载不是用户浏览历史：
                // 成功后清空 WebView 历史，避免失败页或旧页面成为「返回上一页」
                // 目标（2026-10-24 用户报告：重试后顶部出现返回条）。
                let should_reset_history = state
                    .reset_history_after_navigation
                    .swap(false, Ordering::AcqRel);
                if should_reset_history {
                    state.history_reset_pending.store(true, Ordering::Release);
                    state.can_go_back.store(false, Ordering::Release);
                } else {
                    let mut can_go_back = BOOL(0);
                    if completed_core.CanGoBack(&mut can_go_back as *mut _).is_ok() {
                        state
                            .can_go_back
                            .store(can_go_back.as_bool(), Ordering::Release);
                    }
                }
                state.phase.store(PHASE_LOADING, Ordering::Release);
                if should_reset_history {
                    let reset_app = completed_app.clone();
                    let reset_core = completed_core.clone();
                    let reset = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                        move |error, _json| {
                            let state = reset_app.state::<RecommendationsState>();
                            state.history_reset_pending.store(false, Ordering::Release);
                            let mut can_go_back = BOOL(0);
                            let can = reset_core.CanGoBack(&mut can_go_back as *mut _).is_ok()
                                && can_go_back.as_bool();
                            state.can_go_back.store(can, Ordering::Release);
                            log(format!(
                                "event=history_reset phase=completed result={} can_go_back={can} generation={generation}",
                                if error.is_err() { "failed" } else { "passed" }
                            ));
                            if state.phase.load(Ordering::Acquire) == PHASE_READY {
                                emit_ready(&reset_app, state.generation.load(Ordering::Acquire));
                            }
                            Ok(())
                        },
                    ));
                    let method: Vec<u16> =
                        "Page.resetNavigationHistory\0".encode_utf16().collect();
                    let params: Vec<u16> = "{}\0".encode_utf16().collect();
                    if let Err(error) = completed_core.CallDevToolsProtocolMethod(
                        PCWSTR::from_raw(method.as_ptr()),
                        PCWSTR::from_raw(params.as_ptr()),
                        &reset,
                    ) {
                        state.history_reset_pending.store(false, Ordering::Release);
                        log(format!(
                            "event=history_reset phase=completed result=failed reason=cdp_call_error error={error} generation={generation}"
                        ));
                    }
                }
                let probe_app = completed_app.clone();
                let probe_core = completed_core.clone();
                let probe = ExecuteScriptCompletedHandler::create(Box::new(move |error, json| {
                    let state = probe_app.state::<RecommendationsState>();
                    if state.generation.load(Ordering::Acquire) != generation {
                        log(format!(
                            "event=ready_signal phase=completed result=ignored reason=stale_generation generation={generation}"
                        ));
                        return Ok(());
                    }
                    // 若已有更新的导航在等待，这次探测结果属于上一页，不能覆盖
                    // 新导航的 loading 状态（否则新导航的看门狗会失效）。
                    if state.expected_navigation.load(Ordering::Acquire) != 0 {
                        log(format!(
                            "event=ready_signal phase=completed result=ignored reason=newer_navigation generation={generation}"
                        ));
                        return Ok(());
                    }
                    if error.is_err() {
                        log(format!(
                            "event=ready_signal phase=completed result=failed reason=script_error generation={generation}"
                        ));
                        return Ok(());
                    }
                    let parsed: serde_json::Value =
                        serde_json::from_str(&json).unwrap_or(serde_json::Value::Null);
                    let signal = parsed
                        .get("state")
                        .and_then(|value| value.as_str())
                        .unwrap_or("missing");
                    match signal {
                        "ready" => {
                            state.phase.store(PHASE_READY, Ordering::Release);
                            let hidden_for_mailto_dialog =
                                state.mailto_dialog_hidden.load(Ordering::Acquire);
                            state
                                .visible
                                .store(!hidden_for_mailto_dialog, Ordering::Release);
                            if let Some(webview) = probe_app.get_webview(LABEL) {
                                if !hidden_for_mailto_dialog {
                                    if let Some((position, size)) = layout(&probe_app) {
                                        let _ = webview.set_position(position);
                                        let _ = webview.set_size(size);
                                    }
                                    let _ = webview.show();
                                    // 与 RetainedReady 同理：主窗口隐藏时立刻挂起。
                                    #[cfg(windows)]
                                    if crate::main_window_hidden(&probe_app) {
                                        crate::webview_memory::suspend(
                                            &webview,
                                            "recommendations",
                                            "parent_hidden",
                                            true,
                                        );
                                    }
                                }
                            }
                            emit_ready(&probe_app, generation);
                            log(format!(
                                "event=ready_signal phase=completed result=passed reason=document_ready generation={generation} http_status={document_status} hidden_for_mailto_dialog={hidden_for_mailto_dialog}"
                            ));
                        }
                        "failed" => {
                            state.phase.store(PHASE_FAILED, Ordering::Release);
                            state.visible.store(false, Ordering::Release);
                            state.mailto_dialog_hidden.store(false, Ordering::Release);
                            if let Some(webview) = probe_app.get_webview(LABEL) {
                                let _ = webview.hide();
                                #[cfg(windows)]
                                crate::webview_memory::suspend(
                                    &webview,
                                    "recommendations",
                                    "page_script_failed",
                                    true,
                                );
                            }
                            emit_failed(&probe_app, generation, "page_script");
                            log(format!(
                                "event=ready_signal phase=completed result=failed reason=page_script generation={generation}"
                            ));
                        }
                        _ => {
                            log(format!(
                                "event=ready_signal phase=completed result=deferred reason=missing generation={generation}"
                            ));
                        }
                    }
                    Ok(())
                }));
                let script = "(function(){try{return {state: window.sayallWebPageState || null};}catch(e){return {state: null};}})()";
                let script_utf16: Vec<u16> =
                    script.encode_utf16().chain(std::iter::once(0)).collect();
                if let Err(error) =
                    probe_core.ExecuteScript(PCWSTR::from_raw(script_utf16.as_ptr()), &probe)
                {
                    log(format!(
                        "event=ready_signal phase=completed result=failed reason=execute_script_error generation={generation} error={error}"
                    ));
                }
                Ok(())
            }));

            let mut starting_token = 0;
            let starting_result = core.add_NavigationStarting(&starting, &mut starting_token);

            // 子 frame 一律不加载：与 Mac 容器 `targetFrame.isMainFrame == false`
            // 时取消的规则一致，避免第三方 iframe 绕过地址白名单。
            let subframe = NavigationStartingEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let mut uri = PWSTR::null();
                let same_host = args.Uri(&mut uri).is_ok()
                    && Url::parse(&CoTaskMemPWSTR::from(uri).to_string())
                        .map(|url| url.host_str() == Some("sayall.app"))
                        .unwrap_or(false);
                let _ = args.SetCancel(true);
                log(format!(
                    "event=subframe_navigation phase=completed result=blocked same_host={same_host}"
                ));
                Ok(())
            }));
            let mut subframe_token = 0;
            let subframe_result = core.add_FrameNavigationStarting(&subframe, &mut subframe_token);

            // 主文档响应状态：WebView2 对 4xx/5xx 仍报 `IsSuccess`，必须单独读
            // HTTP 状态。只认推荐页地址的主文档请求，避免把图片/接口的 4xx
            // 当成整页失败（产品规范：图片单项失败不算整页失败）。
            let response_app = app.clone();
            let response = webview2_com::WebResourceResponseReceivedEventHandler::create(
                Box::new(move |_sender, args| {
                    let Some(args) = args.as_ref() else {
                        return Ok(());
                    };
                    let Ok(request) = args.Request() else {
                        return Ok(());
                    };
                    let mut uri = PWSTR::null();
                    if request.Uri(&mut uri).is_err() {
                        return Ok(());
                    }
                    let uri = CoTaskMemPWSTR::from(uri).to_string();
                    let is_page = Url::parse(&uri)
                        .map(|url| is_allowed_navigation(&url))
                        .unwrap_or(false);
                    if !is_page {
                        return Ok(());
                    }
                    let Ok(response) = args.Response() else {
                        return Ok(());
                    };
                    let mut status = 0i32;
                    if response.StatusCode(&mut status).is_ok() {
                        response_app
                            .state::<RecommendationsState>()
                            .document_status
                            .store(status.max(0) as u64, Ordering::Release);
                    }
                    Ok(())
                }),
            );
            let mut response_token = 0;
            let response_result = {
                // `ICoreWebView2_2` 才提供该事件；旧运行时没有时跳过（不影响加载判定）。
                use windows_core::Interface as _;
                match core.cast::<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2>()
                {
                    Ok(core2) => core2.add_WebResourceResponseReceived(&response, &mut response_token),
                    Err(_) => Ok(()),
                }
            };

            let failed_app = app.clone();
            let process_failed = ProcessFailedEventHandler::create(Box::new(move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let mut kind =
                    webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_FAILED_KIND(
                        0,
                    );
                if args.ProcessFailedKind(&mut kind).is_err() {
                    return Ok(());
                }
                let fatal = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                    || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE
                    || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
                let state = failed_app.state::<RecommendationsState>();
                let generation = state.generation.load(Ordering::Acquire);
                log(format!(
                    "event=process_failed phase=completed result=observed kind={} fatal={fatal} generation={generation}",
                    kind.0
                ));
                if fatal {
                    state
                        .reset_history_after_navigation
                        .store(false, Ordering::Release);
                    state.phase.store(PHASE_FAILED, Ordering::Release);
                    state.visible.store(false, Ordering::Release);
                    if let Some(webview) = failed_app.get_webview(LABEL) {
                        let _ = webview.hide();
                        #[cfg(windows)]
                        crate::webview_memory::suspend(
                            &webview,
                            "recommendations",
                            "process_failed",
                            true,
                        );
                    }
                    emit_failed(&failed_app, generation, "process_failed");
                }
                Ok(())
            }));
            let mut process_token = 0;
            let process_result = core.add_ProcessFailed(&process_failed, &mut process_token);

            // 历史变化（含站内 pushState 的列表/详情切换）决定「返回上一页」条。
            let history_app = app.clone();
            let history_core = core.clone();
            let history = HistoryChangedEventHandler::create(Box::new(move |_sender, _args| {
                let mut can_go_back = BOOL(0);
                let actual =
                    history_core.CanGoBack(&mut can_go_back as *mut _).is_ok() && can_go_back.as_bool();
                let state = history_app.state::<RecommendationsState>();
                let reset_pending = state.history_reset_pending.load(Ordering::Acquire);
                let can = actual && !reset_pending;
                let phase = state.phase.load(Ordering::Acquire);
                let changed = state.can_go_back.swap(can, Ordering::AcqRel) != can;
                if changed && phase == PHASE_READY {
                    if let Some(webview) = history_app.get_webview(LABEL) {
                        if let Some((position, size)) = layout(&history_app) {
                            let _ = webview.set_position(position);
                            let _ = webview.set_size(size);
                        }
                    }
                }
                if phase == PHASE_READY {
                    emit_ready(&history_app, state.generation.load(Ordering::Acquire));
                }
                log(format!(
                    "event=history_changed phase=completed result=passed can_go_back={can} changed={changed} reset_pending={reset_pending} generation={}",
                    state.generation.load(Ordering::Acquire)
                ));
                Ok(())
            }));
            let mut history_token = 0;
            let history_result = core.add_HistoryChanged(&history, &mut history_token);

            let mut completed_token = 0;
            let completed_result =
                core.add_NavigationCompleted(&completed, &mut completed_token);
            let result = starting_result
                .and(completed_result)
                .and(response_result)
                .and(process_result)
                .and(history_result)
                .and(subframe_result);
            log(format!(
                "event=observer phase=completed result={}",
                if result.is_ok() { "passed" } else { "failed" }
            ));
        })
        .map_err(|error| format!("无法监听推荐页面导航: {error}"))
}

#[cfg(not(windows))]
fn attach_navigation_observers(_webview: &Webview, _app: AppHandle) -> Result<(), String> {
    Err("推荐页面仅在 Windows 上提供".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_page_url_carries_app_mode_theme_and_language() {
        let light = page_url("light", "zh-Hans");
        assert_eq!(
            light.as_str(),
            "https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=light"
        );
        let dark = page_url("dark", "en");
        assert_eq!(
            dark.as_str(),
            "https://sayall.app/en/recommendations/?embed=app&appPlatform=windows&theme=dark"
        );
        // 未知主题按浅色处理，未知语言按中文处理，不把任意字符串写进 URL。
        assert!(page_url("system", "fr")
            .as_str()
            .ends_with("recommendations/?embed=app&appPlatform=windows&theme=light"));
    }

    /// 官网默认蓝色只在前端没拿到系统强调色时才应出现；拿到后 URL 必须带
    /// 6 位十六进制 `accent`，否则 Windows 页面会和侧栏选中色不一致。
    #[test]
    fn embedded_page_url_carries_system_accent_when_available() {
        let url = page_url_with_accent("light", "zh-Hans", Some("f7630c"));
        assert_eq!(
            url.query_pairs()
                .find(|(key, _)| key == "appPlatform")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some("windows")
        );
        assert_eq!(
            url.query_pairs()
                .find(|(key, _)| key == "accent")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some("F7630C")
        );

        // 非法值不写进 URL，让官网回退到自己的默认蓝色，而不是把坏色值透传。
        for invalid in [
            None,
            Some(""),
            Some("#F7630C"),
            Some("xyzxyz"),
            Some("12345"),
        ] {
            assert!(
                page_url_with_accent("light", "zh-Hans", invalid)
                    .query_pairs()
                    .all(|(key, _)| key != "accent"),
                "非法 accent 不应进入推荐页 URL"
            );
        }
    }

    #[test]
    fn only_official_recommendation_paths_are_embedded() {
        for allowed in [
            "https://sayall.app/recommendations/",
            "https://sayall.app/recommendations/?item=vokie",
            "https://sayall.app/en/recommendations/",
            "https://sayall.app/en/recommendations/?item=xiaomi-2",
            "about:blank",
        ] {
            assert!(
                is_allowed_navigation(&Url::parse(allowed).unwrap()),
                "{allowed}"
            );
        }
        for blocked in [
            "https://sayall.app/",
            "https://sayall.app/market/",
            "https://example.com/recommendations/",
            "http://sayall.app/recommendations/",
            "https://user@sayall.app/recommendations/",
        ] {
            assert!(
                !is_allowed_navigation(&Url::parse(blocked).unwrap()),
                "{blocked}"
            );
        }
    }

    #[test]
    fn browser_destination_keeps_item_and_drops_embed_parameters() {
        let current = Url::parse(
            "https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=dark&accent=F7630C&item=vokie",
        )
        .unwrap();
        let target = browser_destination(Some(&current), "zh-Hans");
        assert_eq!(
            target.as_str(),
            "https://sayall.app/recommendations/?item=vokie"
        );

        let english = Url::parse(
            "https://sayall.app/en/recommendations/?embed=app&theme=light&item=xiaomi-2",
        )
        .unwrap();
        assert_eq!(
            browser_destination(Some(&english), "en").as_str(),
            "https://sayall.app/en/recommendations/?item=xiaomi-2"
        );
    }

    #[test]
    fn browser_destination_falls_back_to_list_in_the_selected_language() {
        let other = Url::parse("https://sayall.app/market/").unwrap();
        assert_eq!(
            browser_destination(Some(&other), "zh-Hans").as_str(),
            "https://sayall.app/recommendations/"
        );
        assert_eq!(
            browser_destination(None, "zh-Hans").as_str(),
            "https://sayall.app/recommendations/"
        );
        assert_eq!(
            browser_destination(None, "en").as_str(),
            "https://sayall.app/en/recommendations/"
        );
        let blank = Url::parse("about:blank").unwrap();
        assert_eq!(
            browser_destination(Some(&blank), "en").as_str(),
            "https://sayall.app/en/recommendations/"
        );
    }

    #[test]
    fn external_links_allow_https_and_safe_mailto_only() {
        for allowed in [
            "https://sayall.app/",
            "https://github.com/GetSayAll/sayall-market",
            "mailto:support@sayall.app",
            "mailto:support@sayall.app?subject=SayAll%20%E5%95%86%E5%8A%A1%E5%90%88%E4%BD%9C",
        ] {
            assert!(
                is_openable_external(&Url::parse(allowed).unwrap()),
                "{allowed}"
            );
        }
        for blocked in [
            "http://sayall.app/",
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "mailto:",
            "https://user:pass@sayall.app/",
        ] {
            assert!(
                !is_openable_external(&Url::parse(blocked).unwrap()),
                "{blocked}"
            );
        }
    }

    /// 迟到/不匹配的完成事件不能清掉当前等待中的导航。
    ///
    /// 旧实现先 `swap(0)` 再比对：旧导航的完成事件会把新导航的等待 ID 吞掉，
    /// 新导航真正完成时被当成迟到事件忽略，推荐页永远停在加载中。
    #[test]
    fn stale_completion_does_not_clear_pending_navigation() {
        let state = RecommendationsState::default();
        state.expected_navigation.store(7, Ordering::Release);

        assert!(
            !consume_matching_navigation(&state, 3),
            "旧导航的完成事件必须被忽略"
        );
        assert_eq!(
            state.expected_navigation.load(Ordering::Acquire),
            7,
            "忽略迟到事件时不能清掉新导航的等待 ID"
        );

        assert!(consume_matching_navigation(&state, 7));
        assert_eq!(state.expected_navigation.load(Ordering::Acquire), 0);

        assert!(
            !consume_matching_navigation(&state, 7),
            "同一导航的第二次完成事件不能再被接受"
        );
    }

    #[test]
    fn retained_document_only_when_ready_and_appearance_matches() {
        assert_eq!(
            show_intent(PHASE_READY, true, false),
            ShowIntent::RetainedReady
        );
        assert_eq!(
            show_intent(PHASE_FAILED, true, false),
            ShowIntent::RetainedFailed
        );
        assert_eq!(show_intent(PHASE_READY, false, false), ShowIntent::Navigate);
        assert_eq!(show_intent(PHASE_READY, true, true), ShowIntent::Navigate);
        assert_eq!(
            show_intent(PHASE_LOADING, true, false),
            ShowIntent::Navigate
        );
        assert_eq!(show_intent(PHASE_IDLE, true, false), ShowIntent::Navigate);
    }

    #[test]
    fn retry_preserves_current_detail_and_applies_theme_and_language() {
        let current = Url::parse(
            "https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=light&item=vokie&from=sayall.app",
        )
        .unwrap();
        assert_eq!(
            embedded_destination(Some(&current), "dark", "zh-Hans").as_str(),
            "https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=dark&item=vokie&from=sayall.app"
        );

        let english = Url::parse("https://sayall.app/en/recommendations/?item=xiaomi-2").unwrap();
        assert_eq!(
            embedded_destination(Some(&english), "light", "en").as_str(),
            "https://sayall.app/en/recommendations/?embed=app&appPlatform=windows&theme=light&item=xiaomi-2"
        );
        // 语言切换保留同一个详情，只换站内语言前缀。
        assert_eq!(
            embedded_destination(Some(&english), "light", "zh-Hans").as_str(),
            "https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=light&item=xiaomi-2"
        );
    }

    /// 重试/换主题/语言时保留 `item` 等站内参数，但 `accent` 必须换成当前值，
    /// 不能把旧强调色或重复参数带进新地址。
    #[test]
    fn embedded_destination_replaces_accent_without_duplicating_it() {
        let current = Url::parse(
            "https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=dark&accent=112233&item=vokie",
        )
        .unwrap();
        let target =
            embedded_destination_with_accent(Some(&current), "light", "zh-Hans", Some("f7630c"));
        let accents: Vec<String> = target
            .query_pairs()
            .filter(|(key, _)| key == "accent")
            .map(|(_, value)| value.into_owned())
            .collect();
        assert_eq!(accents, vec!["F7630C".to_owned()]);
        assert_eq!(
            target
                .query_pairs()
                .find(|(key, _)| key == "item")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some("vokie")
        );
        assert_eq!(
            target
                .query_pairs()
                .find(|(key, _)| key == "theme")
                .map(|(_, value)| value.into_owned())
                .as_deref(),
            Some("light")
        );
    }

    #[test]
    fn retry_falls_back_to_the_list_for_unembedded_pages() {
        for current in [
            Url::parse("about:blank").unwrap(),
            Url::parse("https://example.com/recommendations/").unwrap(),
        ] {
            assert_eq!(
                embedded_destination(Some(&current), "dark", "zh-Hans").as_str(),
                page_url("dark", "zh-Hans").as_str()
            );
        }
        assert_eq!(
            embedded_destination(None, "light", "en").as_str(),
            page_url("light", "en").as_str()
        );
    }

    /// 滚动条隐藏必须同时覆盖三点：通用属性、webkit 伪元素、以及官网可能存在的
    /// 更高特异性规则（`!important`）。少了任何一条，推荐页会重新冒出滚动条。
    #[test]
    fn hide_scrollbars_script_covers_standard_and_webkit_rules() {
        for fragment in [
            "scrollbar-width: none !important",
            "-ms-overflow-style: none !important",
            "*::-webkit-scrollbar",
            "width: 0 !important",
            "display: none !important",
        ] {
            assert!(
                HIDE_SCROLLBARS_SCRIPT.contains(fragment),
                "注入脚本缺少「{fragment}」，推荐页滚动条会重新出现"
            );
        }
        // 文档创建时 head 可能还没解析出来，必须留 DOMContentLoaded 兜底。
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("DOMContentLoaded"));
        // 同一文档重复注入只应留下一个 style，避免站内跳转累积节点。
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("sayall-hide-scrollbars"));
        // 嵌入标记必须早于官网 JS 设置，否则重导航会先闪出官网 header
        // （主题切换、菜单）；CSS 也兜底隐藏 header/footer。
        assert!(HIDE_SCROLLBARS_SCRIPT.contains(r#"dataset.recEmbedded = "app""#));
        assert!(HIDE_SCROLLBARS_SCRIPT.contains(".site-header"));
        assert!(HIDE_SCROLLBARS_SCRIPT.contains(".site-footer"));
        // 文档创建时 documentElement 可能还不存在；必须判空后重试，
        // 否则脚本抛错会连背景/圆角/右内边距一起失效（2026-12-03 用户实测）。
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("const root = document.documentElement"));
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("if (!root) return false"));
    }

    /// 强调色变化走原地 CSS 更新，不能让页面重新导航（重载会闪出官网 header
    /// 和缩放布局）。
    #[test]
    fn accent_update_script_recolors_in_place() {
        let script = accent_update_script("A94DC1");
        assert!(script.contains("--rec-accent"));
        assert!(script.contains("#A94DC1"));
        assert!(script.contains("searchParams.set('accent', 'A94DC1')"));
        assert!(script.contains("history.replaceState"));
        assert!(!script.contains("location.replace"));
    }

    /// 推荐页的空白背景必须由 WebView 画布提供，网页自身只留透明背景；
    /// 否则官网的固定白/深灰会与设置页的 `--surface-canvas` 不一致。
    #[test]
    fn recommendations_page_background_uses_the_app_canvas() {
        assert!(HIDE_SCROLLBARS_SCRIPT
            .contains(r##"const sidebar = theme === "dark" ? "#1b1d23" : "#edeef4";"##));
        assert!(HIDE_SCROLLBARS_SCRIPT
            .contains(r##"const canvas = theme === "dark" ? "#15161a" : "#f4f5f8";"##));
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("min-height: 100vh !important"));
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("background-color: ${canvas} !important"));
        assert!(HIDE_SCROLLBARS_SCRIPT.contains("clip-path: inset(0 round 10px) !important"));
        assert!(HIDE_SCROLLBARS_SCRIPT
            .contains(r#"setProperty("background-color", canvas, "important")"#));
        assert!(HIDE_SCROLLBARS_SCRIPT
            .contains(r#"setProperty("clip-path", "inset(0 round 10px)", "important")"#));
        let light = canvas_color("light");
        let dark = canvas_color("dark");
        assert_eq!((light.0, light.1, light.2, light.3), (244, 245, 248, 255));
        assert_eq!((dark.0, dark.1, dark.2, dark.3), (21, 22, 26, 255));
        let source = include_str!("recommendations.rs");
        assert!(source.contains(".background_color(canvas_color(theme))"));
        assert!(source.contains("set_background_color(Some(canvas_color(theme)))"));
    }

    /// 官网嵌入式页面默认沿用 Mac 的 22px 左右内容留白；Windows 主内容
    /// `.content` 的右内边距是 13.5px。注入脚本必须只收窄右侧，否则推荐页
    /// 右栏卡片边缘会比按键、设置等其他页面多出 8.5px 的空白。
    #[test]
    fn recommendations_right_inset_matches_content_panel() {
        assert!(HIDE_SCROLLBARS_SCRIPT.contains(
            "html[data-rec-embedded=app][data-rec-platform=windows] .rec-root { padding-right: 13.5px !important; }"
        ));
        let stylesheet = include_str!("../../src/styles.css");
        assert!(
            stylesheet.contains("padding: 18px 13.5px 0 22px;"),
            "src/styles.css 的 `.content` 右内边距已变化，推荐页右侧留白需要同步"
        );
    }

    /// 推荐页子 WebView 必须挂上这个脚本；漏挂的话整页滚动条直接回来。
    ///
    /// 拼字符串是为了让断言不在源码里留下完整字面量——否则测试能自己满足自己，
    /// 删掉挂载点也不会变红（阳性对照实证）。
    #[test]
    fn recommendations_webview_injects_hide_scrollbars_script() {
        let needle = concat!(".initialization_script(", "HIDE_SCROLLBARS_SCRIPT)");
        assert!(
            include_str!("recommendations.rs").contains(needle),
            "推荐页子 WebView 没有注入滚动条隐藏脚本"
        );
    }

    /// 本仓页面与官网页面的隐藏规则要同源：`src/styles.css` 一旦被改回可见滚动条，
    /// 两个入口（主界面 / 推荐页）就只剩一半生效，这里钉住两边关键声明一致。
    #[test]
    fn stylesheet_keeps_matching_scrollbar_hiding_rules() {
        let stylesheet = include_str!("../../src/styles.css");
        for fragment in [
            "scrollbar-width: none",
            "-ms-overflow-style: none",
            "::-webkit-scrollbar",
            "display: none",
        ] {
            assert!(
                stylesheet.contains(fragment),
                "src/styles.css 缺少「{fragment}」，与推荐页注入规则不再同源"
            );
        }
    }

    /// 构建配置不能覆盖 WebView2 环境参数。
    ///
    /// 推荐页子 WebView 由 `add_child` 创建，不带窗口级 `additionalBrowserArgs`；
    /// 主窗口一旦在 `tauri.conf.json` 里配置该字段，两个 WebView 的
    /// `CoreWebView2EnvironmentOptions` 就不一致。WebView2 对同一用户数据目录
    /// 只允许 options 相同的实例共存，推荐页会稳定报 `0x8007139F`
    /// （2026-12-12 1.9.95 现场）。调试远程调试端口请用
    /// `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 环境变量——它不进入 wry 的
    /// environment options 比较，主/子 WebView 仍然一致。
    #[test]
    fn tauri_config_does_not_override_webview2_environment_options() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("tauri.conf.json 必须是合法 JSON");
        let windows = config["app"]["windows"]
            .as_array()
            .expect("tauri.conf.json 必须包含 app.windows 数组");
        for window in windows {
            assert!(
                window.get("additionalBrowserArgs").is_none(),
                "app.windows[].additionalBrowserArgs 会让主 WebView 与推荐页子 WebView \
                 的 WebView2 环境选项不一致，同一用户数据目录下推荐页创建失败\
                 （HRESULT 0x8007139F）；调试端口请改用 \
                 WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS 环境变量"
            );
        }
    }

    /// 顶部横幅占位高度：前端实测值只接受有限数并钳制在合理范围，
    /// NaN/负值/超大值一律收敛（2026-12-14 推荐页子 WebView 遮挡横幅修复）。
    #[test]
    fn header_offset_is_clamped_and_round_trips_through_state() {
        assert_eq!(clamped_header_offset(-5.0), 0.0);
        assert_eq!(clamped_header_offset(f64::NAN), 0.0);
        assert_eq!(clamped_header_offset(f64::INFINITY), 0.0);
        assert_eq!(clamped_header_offset(500.0), 200.0);
        assert_eq!(clamped_header_offset(56.5), 56.5);

        let state = RecommendationsState::default();
        assert_eq!(header_offset(&state), 0.0);
        state
            .header_offset_bits
            .store(clamped_header_offset(56.5).to_bits(), Ordering::Release);
        assert_eq!(header_offset(&state), 56.5);
    }

    /// 「商务合作」弹窗只允许冻结已经就绪且可见的推荐页；加载中/失败页没有
    /// 可展示的推荐内容，前端应回退到原切页方案。
    #[test]
    fn mailto_preview_requires_ready_and_visible_page() {
        assert!(can_capture_mailto_preview(PHASE_READY, true));
        assert!(!can_capture_mailto_preview(PHASE_READY, false));
        assert!(!can_capture_mailto_preview(PHASE_LOADING, true));
        assert!(!can_capture_mailto_preview(PHASE_FAILED, true));
        assert!(!can_capture_mailto_preview(PHASE_IDLE, true));
    }

    #[test]
    fn mailto_preview_builds_png_data_url_and_keeps_window_rect() {
        let preview = preview_from_capture(
            vec![1, 2, 3],
            LogicalPosition::new(130.0, 32.0),
            LogicalSize::new(800.0, 600.0),
        )
        .expect("非空截图必须生成快照");
        assert_eq!(preview.image_data_url, "data:image/png;base64,AQID");
        assert_eq!((preview.left, preview.top), (130.0, 32.0));
        assert_eq!((preview.width, preview.height), (800.0, 600.0));
        let json = serde_json::to_value(&preview).expect("快照必须可序列化给前端");
        assert_eq!(json["imageDataUrl"], "data:image/png;base64,AQID");
        assert_eq!(json["left"], 130.0);
        assert_eq!(json["width"], 800.0);

        assert!(preview_from_capture(
            Vec::new(),
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(1.0, 1.0),
        )
        .is_err());
    }

    /// 弹窗隐藏标记只能消费一次，避免恢复命令被重复调用时把已离开的推荐页
    /// 子 WebView 盖回其他页面上。
    #[test]
    fn mailto_dialog_hidden_flag_trips_once() {
        let state = RecommendationsState::default();
        assert!(!state.mailto_dialog_hidden.load(Ordering::Acquire));
        state.mailto_dialog_hidden.store(true, Ordering::Release);
        assert!(state.mailto_dialog_hidden.swap(false, Ordering::AcqRel));
        assert!(!state.mailto_dialog_hidden.swap(false, Ordering::AcqRel));
    }
}
