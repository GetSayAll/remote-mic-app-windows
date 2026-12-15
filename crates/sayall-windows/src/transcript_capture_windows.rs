//! Windows UIA 回眸基线/轮询读取。
//!
//! 只读 UI Automation 公开接口：取系统焦点元素、检查安全输入区域、读取 Value/Text
//! 模式和完整文字。文字只在内存中交给捕获状态机做差异，不写日志、不进 IPC。
//! 每次 UIA 调用都有有界等待；目标 provider 卡住时本次捕获放弃，不阻塞语音线程。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use sayall_core::transcripts::{application_identity_hash, application_key};
use windows::core::{Interface, BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationValuePattern,
    UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    UIA_GroupControlTypeId, UIA_TextPatternId, UIA_ValuePatternId, UIA_CONTROLTYPE_ID,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_DISPLAYNAME};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetForegroundWindow, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO,
};

use crate::focus_windows::with_automation_timeout;
use crate::transcript_capture::{
    ApplicationAllowList, CaptureSnapshot, CaptureText, ResolvedTranscriptApplication,
    SnapshotError, SnapshotProvider,
};

const MAX_TEXT_CHARS: usize = 1_000_000;
const MAX_FOCUS_ID_CHARS: usize = 256;

/// 图标缓存与回眸界面统一使用的像素边长。
const APPLICATION_ICON_PIXELS: i32 = 64;

/// 不应记录文字的语义词，与 Mac `TranscriptCaptureCoordinator.isSafeEditable`
/// 的 `sensitiveTerms` 保持同一份清单：搜索、地址栏、设置类输入区域一律不记录，
/// 避免把用户搜索词/密码/配置写进回眸。
const UNSAFE_TERMS: &[&str] = &[
    "password",
    "passcode",
    "secret",
    "api key",
    "apikey",
    "token",
    "credit card",
    "search",
    "find",
    "filter",
    "address bar",
    "settings",
    "preferences",
    "command palette",
    "密码",
    "口令",
    "密钥",
    "令牌",
    "信用卡",
    "搜索",
    "查找",
    "筛选",
    "设置",
    "偏好",
];

#[derive(Debug, Clone)]
pub struct WindowsSnapshotProvider {
    timeout: Duration,
    allow_list: Arc<Mutex<ApplicationAllowList>>,
}

impl Default for WindowsSnapshotProvider {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(200),
            allow_list: Arc::new(Mutex::new(ApplicationAllowList::default())),
        }
    }
}

impl WindowsSnapshotProvider {
    pub fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            allow_list: Arc::new(Mutex::new(ApplicationAllowList::default())),
        }
    }

    /// 与捕获运行时共用同一份允许列表；snapshot 在读输入框文字之前先查它。
    pub fn set_application_allow_list(&self, allow_list: ApplicationAllowList) {
        if let Ok(mut guard) = self.allow_list.lock() {
            *guard = allow_list;
        }
    }

    fn current_allow_list(&self) -> ApplicationAllowList {
        self.allow_list
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl SnapshotProvider for WindowsSnapshotProvider {
    fn snapshot(&self) -> Result<CaptureSnapshot, SnapshotError> {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.0.is_null() {
            return Err(SnapshotError::NoForeground);
        }
        let mut foreground_pid = 0u32;
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                foreground,
                Some(&mut foreground_pid),
            )
        };
        if foreground_pid == 0 {
            return Err(SnapshotError::NoForeground);
        }
        if foreground_pid == std::process::id() {
            return Err(SnapshotError::SelfForegroundWindow);
        }

        let allow_list = self.current_allow_list();
        let window_aumid = crate::app_launcher::window_aumid_for_window(foreground);
        let foreground_addr = foreground.0 as usize;
        let timeout = self.timeout;
        let result = with_automation_timeout(timeout, move |automation| {
            let element =
                unsafe { automation.GetFocusedElement() }.map_err(|_| SnapshotError::NoFocus)?;
            let pid =
                unsafe { element.CurrentProcessId() }.map_err(|_| SnapshotError::NoFocus)? as u32;
            if pid == std::process::id() {
                return Err(SnapshotError::SelfFocusedElement);
            }
            // 前台窗口在 UIA 取焦点期间切换过：窗口 AUMID 已不可信，不能
            // 把另一个应用的焦点元素按旧窗口身份放行。
            let current_foreground = unsafe { GetForegroundWindow() };
            let mut current_foreground_pid = 0u32;
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                    current_foreground,
                    Some(&mut current_foreground_pid),
                )
            };
            if current_foreground.0 as usize != foreground_addr
                || current_foreground_pid != foreground_pid
            {
                return Err(SnapshotError::FocusChanged);
            }
            // 未添加的 App 不读取输入框文字：先按进程身份/可执行文件/窗口 AUMID 查允许列表。
            let parts = application_identity_parts(pid);
            let Some(entry) = allow_list.resolve_application(
                &parts.0,
                window_aumid.as_deref(),
                parts.2.as_deref(),
            ) else {
                return Err(SnapshotError::NotAllowed);
            };
            let focus = read_focus(&element)?;
            let text = read_text(&element)?;
            let icon_png = parts.2.as_deref().and_then(application_icon_png);
            Ok(CaptureSnapshot {
                focus_id: focus.focus_id,
                application_key: entry.application_key,
                application_name: parts.1,
                text: text.0,
                selection_text: text.1,
                icon_png,
            })
        });
        result.unwrap_or(Err(SnapshotError::UiaTimeout))
    }

    fn read(&self, focus_id: &str) -> Result<CaptureText, SnapshotError> {
        let expected_focus = focus_id.to_owned();
        let result = with_automation_timeout(self.timeout, move |automation| {
            let element =
                unsafe { automation.GetFocusedElement() }.map_err(|_| SnapshotError::NoFocus)?;
            let focus = read_focus(&element)?;
            if focus.focus_id != expected_focus {
                return Err(SnapshotError::FocusChanged);
            }
            let text = read_text(&element)?;
            Ok(CaptureText {
                focus_id: focus.focus_id,
                text: text.0,
                selection_text: text.1,
                safe: true,
            })
        });
        result.unwrap_or(Err(SnapshotError::UiaTimeout))
    }
}

struct FocusInfo {
    focus_id: String,
}

fn read_focus(element: &IUIAutomationElement) -> Result<FocusInfo, SnapshotError> {
    let pid = unsafe { element.CurrentProcessId() }.map_err(|_| SnapshotError::NoFocus)? as u32;
    let control_type =
        unsafe { element.CurrentControlType() }.map_err(|_| SnapshotError::NoFocus)?;
    let automation_id = bstr(unsafe { element.CurrentAutomationId() });
    let class_name = bstr(unsafe { element.CurrentClassName() });
    let name = bstr(unsafe { element.CurrentName() });
    let is_password = unsafe { element.CurrentIsPassword() }
        .map(|value| value.as_bool())
        .unwrap_or(false);
    let enabled = unsafe { element.CurrentIsEnabled() }
        .map(|value| value.as_bool())
        .unwrap_or(true);
    let focused = unsafe { element.CurrentHasKeyboardFocus() }
        .map(|value| value.as_bool())
        .unwrap_or(true);

    if is_password {
        return Err(SnapshotError::PasswordField);
    }
    if !enabled {
        return Err(SnapshotError::TargetDisabled);
    }
    if !focused {
        return Err(SnapshotError::NoFocus);
    }
    if !is_supported_focus_control_type(control_type) {
        crate::gatt_note(format!(
            "transcript_capture action=focus phase=completed result=rejected reason=unsupported_control_type control_type={}",
            control_type.0
        ));
        return Err(SnapshotError::UnsupportedControlType);
    }
    let semantics = format!("{automation_id} {class_name} {name}").to_lowercase();
    if let Some(term) = UNSAFE_TERMS.iter().find(|term| semantics.contains(**term)) {
        crate::gatt_note(format!(
            "transcript_capture action=focus phase=completed result=rejected reason=unsafe_semantics term={term}"
        ));
        return Err(SnapshotError::UnsafeSemantics);
    }
    let focus_id = format!("{pid}:{}:{automation_id}:{class_name}", control_type.0)
        .chars()
        .take(MAX_FOCUS_ID_CHARS)
        .collect();
    Ok(FocusInfo { focus_id })
}

fn is_supported_focus_control_type(control_type: UIA_CONTROLTYPE_ID) -> bool {
    control_type == UIA_EditControlTypeId
        || control_type == UIA_DocumentControlTypeId
        || control_type == UIA_GroupControlTypeId
        || control_type == UIA_ComboBoxControlTypeId
}

/// 返回 `(全文, 选区文字)`。选区文字只用于诊断，不落盘。
fn read_text(element: &IUIAutomationElement) -> Result<(String, Option<String>), SnapshotError> {
    let value_pattern: Option<IUIAutomationValuePattern> = unsafe {
        element
            .GetCurrentPattern(UIA_ValuePatternId)
            .ok()
            .and_then(|pattern| pattern.cast().ok())
    };
    let text_pattern: Option<IUIAutomationTextPattern> = unsafe {
        element
            .GetCurrentPattern(UIA_TextPatternId)
            .ok()
            .and_then(|pattern| pattern.cast().ok())
    };
    if value_pattern.is_none() && text_pattern.is_none() {
        return Err(SnapshotError::NoTextPattern);
    }

    if let Some(pattern) = value_pattern.as_ref() {
        let read_only = unsafe { pattern.CurrentIsReadOnly() }
            .map(|value| value.as_bool())
            .unwrap_or(false);
        if read_only {
            return Err(SnapshotError::ReadOnly);
        }
    }

    let value = value_pattern
        .as_ref()
        .and_then(|pattern| unsafe { pattern.CurrentValue() }.ok())
        .map(|value| value.to_string());
    let mut selection_text = None;
    let mut text_value = None;
    if let Some(pattern) = text_pattern.as_ref() {
        if let Ok(range) = unsafe { pattern.DocumentRange() } {
            if let Ok(text) = unsafe { range.GetText(-1) } {
                text_value = Some(text.to_string());
            }
        }
        if let Ok(selection) = unsafe { pattern.GetSelection() } {
            let count = unsafe { selection.Length() }.unwrap_or(0);
            if count > 0 {
                if let Ok(range) = unsafe { selection.GetElement(0) } {
                    selection_text = unsafe { range.GetText(-1) }
                        .ok()
                        .map(|text| text.to_string());
                }
            } else {
                selection_text = Some(String::new());
            }
        }
    }

    let text = match (value, text_value) {
        (Some(value), Some(text)) if value.is_empty() && !text.is_empty() => text,
        (Some(value), _) => value,
        (None, Some(text)) => text,
        (None, None) => return Err(SnapshotError::NoTextPattern),
    };
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(SnapshotError::TooLarge);
    }
    Ok((text, selection_text))
}

/// 语音开始时按前台窗口取应用身份，不依赖 UIA。WorkBuddy / 微信等窗口没有可读
/// 文本 provider 时，文字捕获会跳过，但录音仍需要应用名与稳定键来生成“仅录音”条目。
/// 第三个值是前台窗口 AUMID（经典桌面应用按窗口级身份做允许列表兜底匹配）；
/// 第四个值是可执行文件路径（添加时未运行、捕获时带进程 AUMID 的应用按 exe 哈希兜底匹配）。
pub fn foreground_application_identity() -> Option<(String, String, Option<String>, Option<String>)>
{
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
            foreground,
            Some(&mut pid),
        )
    };
    if pid == 0 {
        return None;
    }
    if pid == std::process::id() {
        return Some((
            SELF_APPLICATION_NAME.to_owned(),
            SELF_APPLICATION_NAME.to_owned(),
            None,
            None,
        ));
    }
    let (key, name, executable) = application_identity_parts(pid);
    let aumid = crate::app_launcher::window_aumid_for_window(foreground);
    Some((key, name, aumid, executable))
}

/// 录音 manifest 的应用身份。
///
/// 前台是本应用时也要给出身份，不能返回 `None`：首次设置向导的语音测试与
/// 设置页试音都发生在无线麦自己的窗口里，缺身份会让 manifest 没有应用名，
/// 回眸只能显示「未知应用」（2026-11-06 用户报告）。个人中心统计已按
/// 2026-10-25 的产品规则把「前台是本应用」显示为 `SayAll`，这里保持一致。
fn application_identity_for_pid(pid: u32) -> Option<(String, String)> {
    if pid == 0 {
        return None;
    }
    if pid == std::process::id() {
        return Some((
            SELF_APPLICATION_NAME.to_owned(),
            SELF_APPLICATION_NAME.to_owned(),
        ));
    }
    // 录音只需要应用键与显示名；不要在 BLE 线程上顺带提取图标。
    let (key, name, _) = application_identity_parts(pid);
    Some((key, name))
}

const SELF_APPLICATION_NAME: &str = "SayAll";

fn application_identity_parts(pid: u32) -> (String, String, Option<String>) {
    let executable = process_executable_path(pid);
    let display_name = executable
        .as_deref()
        .and_then(file_display_name)
        .filter(|name| !name.trim().is_empty())
        .or_else(|| {
            executable.as_deref().and_then(|path| {
                Path::new(path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_owned)
            })
        })
        .unwrap_or_else(|| "未知应用".to_owned());
    let identity = crate::app_launcher::process_app_user_model_id(pid)
        .filter(|id| !id.trim().is_empty())
        .or_else(|| executable.clone())
        .unwrap_or_else(|| display_name.clone());
    // 稳定键继续用原始文件名（去扩展名），避免已有 Weixin/WeChat 记录被拆成新应用；
    // 界面名走产品名映射：chrome → Chrome 浏览器、notepad → 记事本、Weixin → 微信。
    let key_name = display_name.clone();
    let localized_name = executable
        .as_deref()
        .and_then(crate::foreground::application_display_name)
        .map(|value| localized_application_name(&value))
        .unwrap_or_else(|| localized_application_name(&display_name));
    (
        application_key(&identity, &key_name),
        localized_name,
        executable,
    )
}

fn localized_application_name(raw: &str) -> String {
    if raw == "微信" || raw.eq_ignore_ascii_case("weixin") || raw.eq_ignore_ascii_case("wechat") {
        "微信".to_owned()
    } else {
        raw.to_owned()
    }
}

/// 判断缓存里的图标 PNG 是否还值得用。
///
/// 用于升级迁移：旧版本（`LR_MONOCHROME`）写下的坏图是「2 种颜色 + 全不透明」的
/// 黑白块，不能直接沿用；同时也不能把缓存一律作废——应用没在运行时就提取不到
/// 图标，那样会让没开着的应用全部退回通用图标（2026-11-04 实测）。
pub fn icon_png_is_usable(bytes: &[u8]) -> bool {
    let decoder = png::Decoder::new(bytes);
    let Ok(mut reader) = decoder.read_info() else {
        return false;
    };
    let mut pixels = vec![0u8; reader.output_buffer_size()];
    let Ok(info) = reader.next_frame(&mut pixels) else {
        return false;
    };
    let pixels = &pixels[..info.buffer_size()];
    let mut colors = std::collections::HashSet::new();
    let mut transparent = false;
    for pixel in pixels.chunks_exact(4) {
        colors.insert([pixel[0], pixel[1], pixel[2], pixel[3]]);
        transparent |= pixel[3] != 255;
        if colors.len() > 2 && transparent {
            return true;
        }
    }
    colors.len() > 2 || transparent
}

/// 从可执行文件提取 64×64 图标并编码为 PNG。失败只返回 `None`，由前端使用通用图标。
///
/// 捕获轮询会反复读同一应用，按可执行路径缓存，避免每轮都做 Shell 提取与 PNG 编码。
fn application_icon_png(path: &str) -> Option<Vec<u8>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Vec<u8>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(path) {
            return cached.clone();
        }
    }
    let icon = extract_icon_png(path);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(path.to_owned(), icon.clone());
    }
    icon
}

/// 从可执行文件路径提取图标（PNG 字节）。给回眸允许列表添加 App 与记录应用图标用：
/// 图标缓存与「回眸」记录的应用图标走同一条链路。
pub fn icon_png_for_executable(path: &str) -> Option<Vec<u8>> {
    if path.trim().is_empty() {
        return None;
    }
    application_icon_png(path)
}

/// 只读扫描当前进程，按显示名找到应用并提取图标。
///
/// 用于「只有录音、没有文字记录」的应用：文字捕获失败时不会走 `write_icon`，
/// 但录音仍需要图标。只读进程路径与公开 Shell 图标，不读取应用私有数据。
pub fn application_icon_for_display_name(name: &str) -> Option<Vec<u8>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();
    let target = localized_application_name(name);
    if target == "未知应用" {
        return None;
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(cached) = guard.get(&target) {
            return Some(cached.clone());
        }
    }
    let mut found = None;
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return None;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|value| *value == 0)
                .unwrap_or(entry.szExeFile.len());
            let executable = String::from_utf16_lossy(&entry.szExeFile[..len]);
            let stem = Path::new(&executable)
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            let display = crate::foreground::application_display_name(&executable)
                .map(|value| localized_application_name(&value));
            if stem.eq_ignore_ascii_case(&target)
                || display
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(&target))
            {
                if let Some(path) = process_executable_path(entry.th32ProcessID) {
                    if let Some(png) = application_icon_png(&path) {
                        found = Some(png);
                        break;
                    }
                }
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    if let Some(png) = found.as_ref() {
        if let Ok(mut guard) = cache.lock() {
            guard.insert(target, png.clone());
        }
    }
    found
}

fn extract_icon_png(path: &str) -> Option<Vec<u8>> {
    if path.encode_utf16().count() >= 259 {
        return None;
    }
    let mut file = [0u16; 260];
    for (index, value) in path.encode_utf16().enumerate() {
        file[index] = value;
    }
    let mut icons = [HICON::default()];
    // `windows` crate 的 `PrivateExtractIconsW` 把第 7 个参数暴露成 `flags`
    // （`nicons` 由 `phicon` 切片长度推出，这里恒为 1）。必须传 `LR_DEFAULTCOLOR`
    // 即 0：传 1 等于 `LR_MONOCHROME`，Windows 会把经典位图帧转成单色位图
    // （黑/白、alpha 全 0），Chrome 这类只用位图存小尺寸帧的应用会变成灰度块
    // （2026-11-03 实测：flags=1 时 64px 只剩 2 种颜色）。
    let count = unsafe {
        PrivateExtractIconsW(
            &file,
            0,
            APPLICATION_ICON_PIXELS,
            APPLICATION_ICON_PIXELS,
            Some(&mut icons),
            None,
            0,
        )
    };
    if count == 0 || icons[0].is_invalid() {
        return None;
    }
    let encoded = icon_to_png(icons[0]);
    unsafe {
        let _ = DestroyIcon(icons[0]);
    }
    encoded
}

fn icon_to_png(icon: HICON) -> Option<Vec<u8>> {
    let mut info: ICONINFO = unsafe { std::mem::zeroed() };
    if unsafe { GetIconInfo(icon, &mut info) }.is_err() {
        return None;
    }
    bitmap_to_png(info.hbmColor, Some(info.hbmMask))
}

/// 从 Shell 应用项（例如 `shell:AppsFolder\...`）提取图标。
///
/// Store 应用的快捷方式目标不一定能解析成 exe，此时直接向 Shell 要 64×64 图标。
pub fn icon_png_for_shell_item(target: &str) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
    };

    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
    let result = (|| -> windows::core::Result<Vec<u8>> {
        let wide: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }?;
        let bitmap = unsafe {
            factory.GetImage(
                SIZE {
                    cx: APPLICATION_ICON_PIXELS,
                    cy: APPLICATION_ICON_PIXELS,
                },
                SIIGBF_ICONONLY,
            )
        }?;
        bitmap_to_png(bitmap, None)
            .ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    })();
    if initialized {
        unsafe {
            CoUninitialize();
        }
    }
    result.ok()
}

fn bitmap_to_png(color: HBITMAP, mask: Option<HBITMAP>) -> Option<Vec<u8>> {
    let encoded = (|| {
        let mut bitmap: BITMAP = unsafe { std::mem::zeroed() };
        let copied = unsafe {
            GetObjectW(
                color.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bitmap as *mut BITMAP as *mut c_void),
            )
        };
        if copied == 0 {
            return None;
        }
        let width = bitmap.bmWidth;
        let height = bitmap.bmHeight;
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let mut info_header: BITMAPINFO = unsafe { std::mem::zeroed() };
        info_header.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return None;
        }
        let lines = unsafe {
            GetDIBits(
                dc,
                color,
                0,
                height as u32,
                Some(pixels.as_mut_ptr() as *mut c_void),
                &mut info_header,
                DIB_RGB_COLORS,
            )
        };
        if lines == 0 {
            unsafe {
                let _ = DeleteDC(dc);
            }
            return None;
        }
        let any_alpha = pixels.chunks_exact(4).any(|pixel| pixel[3] != 0);
        // 没有 alpha 通道的旧式图标：透明区域只体现在 AND 掩码里。此时把 alpha
        // 一律补 255 会把图标背景画成不透明色块，必须改用掩码。
        let mask_alpha = if any_alpha {
            None
        } else {
            mask.and_then(|mask| mask_alpha_bits(dc, mask, width, height))
        };
        unsafe {
            let _ = DeleteDC(dc);
        }
        let mut rgba = Vec::with_capacity(pixels.len());
        for pixel in pixels.chunks_exact(4) {
            rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
        if !any_alpha {
            match mask_alpha {
                Some(alpha) => {
                    for (pixel, value) in rgba.chunks_exact_mut(4).zip(alpha) {
                        pixel[3] = value;
                    }
                }
                None => {
                    for pixel in rgba.chunks_exact_mut(4) {
                        pixel[3] = 255;
                    }
                }
            }
        }
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&rgba).ok()?;
        }
        Some(png)
    })();
    unsafe {
        if !color.is_invalid() {
            let _ = DeleteObject(color.into());
        }
        if let Some(mask) = mask {
            if !mask.is_invalid() {
                let _ = DeleteObject(mask.into());
            }
        }
    }
    encoded
}

fn bstr(value: windows::core::Result<BSTR>) -> String {
    value.map(|value| value.to_string()).unwrap_or_default()
}

/// 1bpp 掩码的 `GetDIBits` 输出需要 2 个调色板项，比 `BITMAPINFO` 自带的多一项，
/// 单独定义避免 GDI 写出结构体边界。
#[repr(C)]
struct MaskBitmapInfo {
    header: BITMAPINFOHEADER,
    colors: [u32; 2],
}

/// 从 AND 掩码取每像素透明度：位为 1 表示该像素透明（0），否则不透明（255）。
///
/// 掩码是 1bpp 位图，行宽按 DWORD 对齐，不能按宽度直接推。取不到或形状不符时
/// 返回 `None`，由调用方退回「整块不透明」。
fn mask_alpha_bits(dc: HDC, mask: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    if mask.is_invalid() {
        return None;
    }
    let mut bitmap: BITMAP = unsafe { std::mem::zeroed() };
    let copied = unsafe {
        GetObjectW(
            mask.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bitmap as *mut BITMAP as *mut c_void),
        )
    };
    // 单色图标里掩码可能是双倍高度（AND + OR），这里只处理与彩色位图同高的情况。
    if copied == 0 || bitmap.bmBitsPixel != 1 || bitmap.bmHeight != height || width <= 0 {
        return None;
    }
    let stride = ((width as usize) + 31) / 32 * 4;
    if stride * height as usize > 1 << 20 {
        return None;
    }
    let mut bits = vec![0u8; stride * height as usize];
    let mut info: MaskBitmapInfo = unsafe { std::mem::zeroed() };
    info.header = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 1,
        biCompression: BI_RGB.0,
        biClrUsed: 2,
        ..Default::default()
    };
    let lines = unsafe {
        GetDIBits(
            dc,
            mask,
            0,
            height as u32,
            Some(bits.as_mut_ptr() as *mut c_void),
            &mut info as *mut MaskBitmapInfo as *mut BITMAPINFO,
            DIB_RGB_COLORS,
        )
    };
    if lines != height {
        return None;
    }
    Some(compose_mask_alpha(
        &bits,
        stride,
        width as usize,
        height as usize,
    ))
}

/// 把自上而下的 1bpp 掩码行转成每像素 alpha（1 = 透明）。
fn compose_mask_alpha(bits: &[u8], stride: usize, width: usize, height: usize) -> Vec<u8> {
    let mut alpha = vec![255u8; width * height];
    for y in 0..height {
        let row = match bits.get(y * stride..(y + 1) * stride) {
            Some(row) => row,
            None => break,
        };
        for (x, slot) in alpha[y * width..(y + 1) * width].iter_mut().enumerate() {
            match row.get(x / 8) {
                Some(byte) if byte & (0x80 >> (x % 8)) != 0 => *slot = 0,
                Some(_) => {}
                None => break,
            }
        }
    }
    alpha
}

fn process_executable_path(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let result = (|| {
        let mut buffer = vec![0u16; 32768];
        let mut length = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        }
        .ok()?;
        let used = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(length as usize);
        String::from_utf16(&buffer[..used]).ok()
    })();
    unsafe {
        let _ = CloseHandle(process);
    }
    result
}

fn file_display_name(path: &str) -> Option<String> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHFILEINFOW::default();
    let result = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_DISPLAYNAME,
        )
    };
    if result == 0 {
        return None;
    }
    let end = info
        .szDisplayName
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(info.szDisplayName.len());
    Some(String::from_utf16_lossy(&info.szDisplayName[..end]))
}

fn looks_packaged_internal_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("\\windowsapps\\") || lower.contains("\\windows\\systemapps\\")
}

/// 回眸拒绝添加/记录受限应用时的固定错误文案。
pub const RESTRICTED_TRANSCRIPT_APPLICATION_ERROR: &str =
    "回眸不支持记录这个应用，请选择其他应用。";

fn transcript_path_stem(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    Path::new(trimmed)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::to_owned)
}

fn ensure_transcript_application_allowed<'a>(
    identifiers: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    if sayall_core::transcripts::has_excluded_transcript_identifier(identifiers) {
        Err(RESTRICTED_TRANSCRIPT_APPLICATION_ERROR.to_owned())
    } else {
        Ok(())
    }
}

fn display_name_looks_like_launcher(name: &str) -> bool {
    let trimmed = name.trim().to_lowercase();
    trimmed == "launcher"
        || trimmed.ends_with(" launcher")
        || trimmed.ends_with("_launcher")
        || trimmed.ends_with("-launcher")
        || trimmed.ends_with("启动器")
}

fn executable_name_looks_like_launcher(path: &str) -> bool {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    display_name_looks_like_launcher(stem)
}

#[cfg(windows)]
fn registry_string(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_SZ,
    };

    let subkey_wide: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let mut key = HKEY::default();
    if unsafe { RegOpenKeyExW(root, PCWSTR(subkey_wide.as_ptr()), None, KEY_READ, &mut key) }.0 != 0
    {
        return None;
    }
    let name_wide: Vec<u16> = value_name.encode_utf16().chain(Some(0)).collect();
    let mut buffer = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let mut kind = windows::Win32::System::Registry::REG_VALUE_TYPE::default();
    let result = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_wide.as_ptr()),
            None,
            Some(&mut kind),
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    if result.0 != 0 || kind != REG_SZ || size < 2 {
        return None;
    }
    Some(
        String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)])
            .trim()
            .to_owned(),
    )
}

/// 启动器类入口（如 `Qoder Launcher.exe`）背后真正接收输入的应用：
/// 从公开卸载表项取安装目录，再按显示名找同名 exe。
#[cfg(windows)]
fn installed_executable_for_app_name(app_name: &str) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ,
    };

    let wanted = app_name.trim().to_lowercase();
    if wanted.is_empty() || display_name_looks_like_launcher(&wanted) {
        return None;
    }
    let roots = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE];
    let bases = [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];
    for root in roots {
        for base in bases {
            let base_wide: Vec<u16> = base.encode_utf16().chain(Some(0)).collect();
            let mut key = HKEY::default();
            if unsafe {
                RegOpenKeyExW(
                    root,
                    windows::core::PCWSTR(base_wide.as_ptr()),
                    None,
                    KEY_READ,
                    &mut key,
                )
            }
            .0 != 0
            {
                continue;
            }
            let mut index = 0u32;
            loop {
                let mut name_buf = [0u16; 260];
                let mut len = name_buf.len() as u32;
                let result = unsafe {
                    RegEnumKeyExW(
                        key,
                        index,
                        Some(PWSTR(name_buf.as_mut_ptr())),
                        &mut len,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                if result == ERROR_NO_MORE_ITEMS || result.0 != 0 {
                    break;
                }
                index += 1;
                let entry = String::from_utf16_lossy(&name_buf[..len as usize]);
                let subkey = format!("{base}\\{entry}");
                let display_name =
                    registry_string(root, &subkey, "DisplayName").unwrap_or_default();
                let lower_display = display_name.trim().to_lowercase();
                let matches = lower_display == wanted
                    || lower_display.strip_prefix(&wanted).is_some_and(|rest| {
                        rest.starts_with(' ') || rest.starts_with('-') || rest.starts_with('(')
                    });
                if !matches {
                    continue;
                }
                let install_location =
                    registry_string(root, &subkey, "InstallLocation").unwrap_or_default();
                let display_icon =
                    registry_string(root, &subkey, "DisplayIcon").unwrap_or_default();
                let uninstall =
                    registry_string(root, &subkey, "UninstallString").unwrap_or_default();
                let mut directories = Vec::new();
                let install = install_location.trim().trim_matches('"');
                if !install.is_empty() {
                    let dir = Path::new(install);
                    if dir.is_dir() {
                        directories.push(dir.to_path_buf());
                    }
                }
                for raw in [display_icon.as_str(), uninstall.as_str()] {
                    let mut text = raw.trim().trim_matches('"').to_owned();
                    if let Some(comma) = text.rfind(',') {
                        if text[comma + 1..].trim().chars().all(|c| c.is_ascii_digit()) {
                            text.truncate(comma);
                        }
                    }
                    let text = text.trim().trim_matches('"');
                    if text.is_empty() {
                        continue;
                    }
                    let path = Path::new(text);
                    if path.is_file() {
                        if let Some(parent) = path.parent().filter(|parent| parent.is_dir()) {
                            directories.push(parent.to_path_buf());
                        }
                    } else if path.is_dir() {
                        directories.push(path.to_path_buf());
                    }
                }
                for dir in directories {
                    let direct = dir.join(format!("{}.exe", app_name.trim()));
                    if direct.is_file() {
                        unsafe {
                            let _ = RegCloseKey(key);
                        }
                        return Some(direct.to_string_lossy().into_owned());
                    }
                    if let Ok(entries) = std::fs::read_dir(&dir) {
                        for entry in entries.flatten() {
                            let path = entry.path();
                            if !path.is_file() {
                                continue;
                            }
                            let is_exe = path
                                .extension()
                                .and_then(|value| value.to_str())
                                .is_some_and(|value| value.eq_ignore_ascii_case("exe"));
                            let stem = path
                                .file_stem()
                                .and_then(|value| value.to_str())
                                .unwrap_or_default();
                            if is_exe && stem.eq_ignore_ascii_case(app_name.trim()) {
                                unsafe {
                                    let _ = RegCloseKey(key);
                                }
                                return Some(path.to_string_lossy().into_owned());
                            }
                        }
                    }
                }
            }
            unsafe {
                let _ = RegCloseKey(key);
            }
        }
    }
    None
}

fn resolve_registered_transcript_application(
    target: &str,
    fallback_name: &str,
) -> Result<ResolvedTranscriptApplication, String> {
    let aumid = target
        .strip_prefix(crate::registered_apps::REGISTERED_PREFIX)
        .unwrap_or(target)
        .to_owned();
    if aumid.is_empty() {
        return Err("无法识别这个应用，请重新选择。".to_owned());
    }
    let target_exe = crate::registered_apps::resolve_registered_executable_path(target);
    let running_exes = crate::app_launcher::executables_for_window_aumid(&aumid);
    let mut preferred_exe = running_exes.first().cloned().or_else(|| target_exe.clone());
    let fallback_is_launcher = display_name_looks_like_launcher(fallback_name);
    if preferred_exe
        .as_deref()
        .is_some_and(executable_name_looks_like_launcher)
        && !fallback_name.is_empty()
        && !fallback_is_launcher
    {
        if let Some(install_exe) = installed_executable_for_app_name(fallback_name) {
            preferred_exe = Some(install_exe);
        }
    }
    let packaged = preferred_exe
        .as_deref()
        .is_some_and(looks_packaged_internal_path)
        || target_exe
            .as_deref()
            .is_some_and(looks_packaged_internal_path);
    let primary_identity = if packaged {
        aumid.clone()
    } else if let Some(path) = preferred_exe.as_deref() {
        path.to_owned()
    } else {
        aumid.clone()
    };
    let identity_hash = application_identity_hash(&primary_identity);
    let mut identity_hashes = vec![identity_hash.clone()];
    for candidate in std::iter::once(aumid.clone())
        .chain(target_exe.clone())
        .chain(running_exes.iter().cloned())
        .chain(preferred_exe.iter().cloned())
        .chain(std::iter::once(primary_identity.clone()))
    {
        let hash = application_identity_hash(&candidate);
        if !identity_hashes.contains(&hash) {
            identity_hashes.push(hash);
        }
    }
    let (raw_key_name, display_name, icon_png) = match preferred_exe.as_deref() {
        Some(path) => {
            let raw = file_display_name(path)
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    Path::new(path)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| {
                    if fallback_name.is_empty() {
                        aumid.clone()
                    } else {
                        fallback_name.to_owned()
                    }
                });
            let display = crate::foreground::application_display_name(path)
                .map(|value| localized_application_name(&value))
                .unwrap_or_else(|| localized_application_name(&raw));
            let raw_is_launcher = display_name_looks_like_launcher(&raw);
            let display_is_launcher = display_name_looks_like_launcher(&display);
            if (raw_is_launcher || display_is_launcher)
                && !fallback_name.is_empty()
                && !fallback_is_launcher
            {
                (
                    fallback_name.to_owned(),
                    localized_application_name(fallback_name),
                    icon_png_for_executable(path),
                )
            } else {
                (raw, display, icon_png_for_executable(path))
            }
        }
        None => {
            let raw = if fallback_name.is_empty() {
                aumid.clone()
            } else {
                fallback_name.to_owned()
            };
            let display = localized_application_name(&raw);
            let icon = application_icon_for_display_name(&display);
            (raw, display, icon)
        }
    };
    if display_name.trim().is_empty() {
        return Err("无法识别这个应用，请重新选择。".to_owned());
    }
    let mut identifiers: Vec<String> = vec![
        aumid.clone(),
        raw_key_name.clone(),
        display_name.clone(),
        fallback_name.to_owned(),
    ];
    for candidate in std::iter::once(primary_identity.as_str())
        .chain(target_exe.as_deref())
        .chain(running_exes.iter().map(String::as_str))
        .chain(preferred_exe.as_deref())
    {
        if let Some(stem) = transcript_path_stem(candidate) {
            identifiers.push(stem);
        }
    }
    ensure_transcript_application_allowed(identifiers.iter().map(String::as_str))?;
    Ok(ResolvedTranscriptApplication {
        identity_hash,
        identity_hashes,
        aumid: Some(aumid),
        application_key: application_key(&primary_identity, &raw_key_name),
        name: display_name,
        icon_png,
    })
}

/// 把应用选择器的目标（`shell:AppsFolder\<AUMID>` 或 `.exe`/`.lnk` 路径）解析成
/// 允许列表条目。只读公开 Shell/进程信息，不读取应用私有数据。
///
/// 同一个经典桌面应用从 AppsFolder 添加时可能只给出 AUMID/启动器路径，而回眸
/// 捕获用的身份是实际进程的 exe 路径（或打包应用的 AUMID）：这里收集候选身份
/// 哈希并保留窗口 AUMID，运行时按任一候选或前台窗口 AUMID 匹配。
/// 选了启动器快捷方式/启动器 exe（如 `Qoder Launcher.exe`）时，按快捷方式 AUMID
/// 或 AppsFolder 同目标条目解析成真实应用身份，避免把启动器当成独立应用。
pub fn resolve_transcript_application(
    target: &str,
    fallback_name: &str,
) -> Result<ResolvedTranscriptApplication, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("请选择要允许的应用。".to_owned());
    }
    let fallback_name = fallback_name.trim();

    if crate::registered_apps::is_registered_target(target) {
        return resolve_registered_transcript_application(target, fallback_name);
    }

    let is_shortcut = target.to_ascii_lowercase().ends_with(".lnk");
    let shortcut_display = if is_shortcut {
        Path::new(target)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::trim)
            .filter(|stem| !stem.is_empty())
    } else {
        None
    };
    if is_shortcut {
        if let Some(aumid) = crate::registered_apps::shell_item_app_user_model_id(target) {
            if crate::registered_apps::registered_target_is_installed(&aumid) {
                let hint = if fallback_name.is_empty()
                    || display_name_looks_like_launcher(fallback_name)
                {
                    shortcut_display.unwrap_or(fallback_name)
                } else {
                    fallback_name
                };
                let registered = format!("{}{aumid}", crate::registered_apps::REGISTERED_PREFIX);
                return resolve_registered_transcript_application(&registered, hint);
            }
        }
    }

    let mut executable_path = target.to_owned();
    let lower = executable_path.to_ascii_lowercase();
    if is_shortcut {
        executable_path = crate::app_launcher::resolve_lnk_executable_path(&executable_path)
            .ok_or_else(|| "无法解析这个快捷方式，请直接选择应用的可执行文件。".to_owned())?;
    } else if !lower.ends_with(".exe") {
        return Err("只支持选择应用程序（.exe 或 .lnk）。".to_owned());
    }
    let path = Path::new(&executable_path);
    if !path.is_absolute() || !path.is_file() {
        return Err("找不到这个应用，请重新选择。".to_owned());
    }
    if let Some((aumid, catalog_name)) =
        crate::registered_apps::resolve_registered_aumid_for_executable_path(&executable_path)
    {
        if crate::registered_apps::registered_target_is_installed(&aumid) {
            let hint = if catalog_name.trim().is_empty()
                || display_name_looks_like_launcher(&catalog_name)
            {
                if fallback_name.is_empty() || display_name_looks_like_launcher(fallback_name) {
                    shortcut_display.unwrap_or(fallback_name)
                } else {
                    fallback_name
                }
            } else {
                catalog_name.trim()
            };
            let registered = format!("{}{aumid}", crate::registered_apps::REGISTERED_PREFIX);
            return resolve_registered_transcript_application(&registered, hint);
        }
    }
    let raw_display = file_display_name(&executable_path)
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "未知应用".to_owned());
    let display = crate::foreground::application_display_name(&executable_path)
        .map(|value| localized_application_name(&value))
        .unwrap_or_else(|| localized_application_name(&raw_display));
    let use_fallback_name = (display_name_looks_like_launcher(&raw_display)
        || display_name_looks_like_launcher(&display))
        && !fallback_name.is_empty()
        && !display_name_looks_like_launcher(fallback_name);
    let raw_key_name = if use_fallback_name {
        fallback_name.to_owned()
    } else {
        raw_display
    };
    let display_name = if use_fallback_name {
        localized_application_name(fallback_name)
    } else {
        display
    };
    let running_aumid = crate::app_launcher::running_process_aumid_for_executable(&executable_path);
    let mut identifiers: Vec<String> = vec![
        raw_key_name.clone(),
        display_name.clone(),
        fallback_name.to_owned(),
    ];
    for candidate in [
        target,
        executable_path.as_str(),
        shortcut_display.unwrap_or_default(),
    ]
    .into_iter()
    .chain(running_aumid.as_deref())
    {
        if let Some(stem) = transcript_path_stem(candidate) {
            identifiers.push(stem);
        }
    }
    ensure_transcript_application_allowed(identifiers.iter().map(String::as_str))?;
    let primary_identity = running_aumid
        .clone()
        .unwrap_or_else(|| executable_path.clone());
    let identity_hash = application_identity_hash(&primary_identity);
    let mut identity_hashes = vec![identity_hash.clone()];
    for candidate in [
        executable_path.clone(),
        running_aumid.clone().unwrap_or_default(),
    ] {
        if candidate.is_empty() {
            continue;
        }
        let hash = application_identity_hash(&candidate);
        if !identity_hashes.contains(&hash) {
            identity_hashes.push(hash);
        }
    }
    Ok(ResolvedTranscriptApplication {
        identity_hash,
        identity_hashes,
        aumid: running_aumid,
        application_key: application_key(&primary_identity, &raw_key_name),
        name: display_name,
        icon_png: icon_png_for_executable(&executable_path),
    })
}

/// 修正旧允许列表里误加进来的启动器条目（例如显示名带 Launcher、用启动器 exe
/// 作为身份，导致运行中的应用因身份/AUMID 不匹配而无法记录）。只在启动时做一次
/// 只读 AppsFolder 映射；无法映射的条目原样保留。
pub fn repair_transcript_allowed_applications(
    applications: Vec<sayall_core::transcripts::AllowedTranscriptApplication>,
) -> Vec<sayall_core::transcripts::AllowedTranscriptApplication> {
    use sayall_core::transcripts::AllowedTranscriptApplication;

    let needed: Vec<&AllowedTranscriptApplication> = applications
        .iter()
        .filter(|application| {
            application.aumid.is_none() || display_name_looks_like_launcher(&application.name)
        })
        .collect();
    if needed.is_empty() {
        return applications;
    }
    let wanted: std::collections::BTreeSet<String> = needed
        .iter()
        .flat_map(|application| application.all_identity_hashes().map(str::to_owned))
        .collect();
    let catalog = crate::registered_apps::appsfolder_aumids_for_executable_hashes(&wanted);
    if catalog.is_empty() {
        return applications;
    }
    let original = applications.clone();
    let mut changed = false;
    let mut repaired = Vec::with_capacity(applications.len());
    for application in applications {
        let needs_repair =
            application.aumid.is_none() || display_name_looks_like_launcher(&application.name);
        if needs_repair {
            if let Some((aumid, catalog_name)) = application
                .all_identity_hashes()
                .find_map(|hash| catalog.get(hash).cloned())
            {
                let target = format!("{}{aumid}", crate::registered_apps::REGISTERED_PREFIX);
                let hint = if catalog_name.trim().is_empty()
                    || display_name_looks_like_launcher(&catalog_name)
                {
                    if display_name_looks_like_launcher(&application.name) {
                        ""
                    } else {
                        application.name.as_str()
                    }
                } else {
                    catalog_name.trim()
                };
                if let Ok(resolved) = resolve_registered_transcript_application(&target, hint) {
                    let mut canonical = resolved.into_allowed(hint);
                    for hash in application.all_identity_hashes() {
                        if !canonical.matches_identity_hash(hash)
                            && canonical.identity_hashes.len() < 32
                        {
                            canonical.identity_hashes.push(hash.to_owned());
                        }
                    }
                    canonical.identity_hashes.sort();
                    canonical.identity_hashes.dedup();
                    if canonical != application {
                        repaired.push(canonical);
                        changed = true;
                        continue;
                    }
                }
            }
        }
        repaired.push(application);
    }
    if changed {
        repaired
    } else {
        original
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_terms_match_mac_sensitive_terms_exactly() {
        let expected = [
            "password",
            "passcode",
            "secret",
            "api key",
            "apikey",
            "token",
            "credit card",
            "search",
            "find",
            "filter",
            "address bar",
            "settings",
            "preferences",
            "command palette",
            "密码",
            "口令",
            "密钥",
            "令牌",
            "信用卡",
            "搜索",
            "查找",
            "筛选",
            "设置",
            "偏好",
        ];
        assert_eq!(UNSAFE_TERMS, expected.as_slice());
    }

    #[test]
    fn editable_combobox_is_supported_but_buttons_are_not() {
        assert!(is_supported_focus_control_type(UIA_EditControlTypeId));
        assert!(is_supported_focus_control_type(UIA_DocumentControlTypeId));
        assert!(is_supported_focus_control_type(UIA_GroupControlTypeId));
        assert!(is_supported_focus_control_type(UIA_ComboBoxControlTypeId));
        assert!(!is_supported_focus_control_type(
            windows::Win32::UI::Accessibility::UIA_ButtonControlTypeId
        ));
    }

    #[test]
    fn extracts_a_png_icon_from_a_system_executable() {
        let icon = application_icon_png(r"C:\Windows\System32\notepad.exe").expect("notepad icon");
        assert!(icon.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(icon.len() > 64);
    }

    /// 回归：`PrivateExtractIconsW` 的最后一个参数是 `flags`，传 1 等于
    /// `LR_MONOCHROME`，图标会被转成只有黑白的单色位图。系统记事本的 64px 帧
    /// 在修复前只有 2 种颜色且 alpha 全 0，修复后是多彩且带透明。
    #[test]
    fn extracted_icons_keep_their_color_and_alpha() {
        let png = application_icon_png(r"C:\Windows\System32\notepad.exe").expect("notepad icon");
        let decoder = png::Decoder::new(png.as_slice());
        let mut reader = decoder.read_info().expect("png info");
        let mut pixels = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).expect("png frame");
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let pixels = &pixels[..info.buffer_size()];
        let colors = pixels
            .chunks_exact(4)
            .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
            .collect::<std::collections::HashSet<_>>();
        assert!(
            colors.len() > 16,
            "单色图标说明 LR_MONOCHROME 又被传进来了：{} 种颜色",
            colors.len()
        );
        assert!(
            pixels.chunks_exact(4).any(|pixel| pixel[3] == 0),
            "图标缺少透明像素，掩码或 alpha 处理可能退化"
        );
    }

    #[test]
    fn composes_alpha_from_a_one_bit_mask() {
        // 8×2，行宽 4 字节（DWORD 对齐）：第 0 行最左像素透明位为 1。
        let bits = [0b1000_0000u8, 0, 0, 0, 0, 0, 0, 0];
        let alpha = compose_mask_alpha(&bits, 4, 8, 2);
        assert_eq!(alpha[0], 0);
        assert_eq!(alpha[1], 255);
        assert_eq!(alpha[8], 255);
        assert_eq!(alpha.len(), 16);
    }

    #[test]
    fn mask_alpha_tolerates_short_rows() {
        // 只读到第一行时，后续行保持不透明而不是越界或 panic。
        let alpha = compose_mask_alpha(&[0xff], 1, 8, 2);
        assert_eq!(alpha.len(), 16);
        assert_eq!(alpha[0], 0);
        assert_eq!(alpha[7], 0);
        assert_eq!(alpha[8], 255);
    }

    /// 4×4 RGBA，16 种颜色、带透明 —— 一张能用的图标缓存。
    const COLORFUL_ICON: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 6,
        0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 44, 73, 68, 65, 84, 120, 218, 109, 202, 177, 9, 0,
        64, 12, 195, 64, 25, 50, 135, 39, 241, 254, 107, 57, 197, 23, 223, 164, 18, 7, 18, 208, 96,
        5, 55, 88, 67, 44, 112, 225, 117, 200, 7, 215, 177, 125, 93, 11, 56, 16, 21, 52, 176, 0, 0,
        0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    /// 4×4 RGBA，只有黑/白且全不透明 —— `LR_MONOCHROME` 时期写坏的缓存形状。
    const MONOCHROME_ICON: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 6,
        0, 0, 0, 169, 241, 158, 126, 0, 0, 0, 27, 73, 68, 65, 84, 120, 218, 99, 96, 96, 96, 248,
        255, 255, 255, 255, 255, 112, 26, 133, 195, 192, 240, 159, 129, 160, 10, 0, 63, 75, 39,
        217, 8, 22, 13, 44, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn cached_icons_are_reused_only_when_they_can_still_be_real_icons() {
        assert!(icon_png_is_usable(COLORFUL_ICON));
        assert!(!icon_png_is_usable(MONOCHROME_ICON));
        assert!(!icon_png_is_usable(b"not-a-png"));
        assert!(!icon_png_is_usable(&[]));
    }

    #[test]
    fn extracted_icons_pass_the_cache_check() {
        let png = application_icon_png(r"C:\Windows\System32\notepad.exe").expect("notepad icon");
        assert!(icon_png_is_usable(&png));
    }

    #[test]
    fn self_foreground_recordings_are_labelled_sayall() {
        // 首次设置向导的语音测试前台是无线麦自己；必须显示 SayAll，
        // 而不是因为缺身份落到「未知应用」（2026-11-06 用户报告）。
        assert_eq!(
            application_identity_for_pid(std::process::id()),
            Some((
                SELF_APPLICATION_NAME.to_owned(),
                SELF_APPLICATION_NAME.to_owned()
            ))
        );
    }

    #[test]
    fn missing_foreground_pid_has_no_identity() {
        assert_eq!(application_identity_for_pid(0), None);
    }

    #[test]
    fn localizes_wechat_names_without_changing_other_apps() {
        assert_eq!(localized_application_name("Weixin"), "微信");
        assert_eq!(localized_application_name("WeChat"), "微信");
        assert_eq!(localized_application_name("WorkBuddy"), "WorkBuddy");
    }

    #[test]
    fn detects_launcher_display_names() {
        assert!(display_name_looks_like_launcher("Qoder Launcher"));
        assert!(display_name_looks_like_launcher("Qoder_Launcher"));
        assert!(display_name_looks_like_launcher("某应用启动器"));
        assert!(!display_name_looks_like_launcher("Qoder"));
        assert!(!display_name_looks_like_launcher("记事本"));
        assert!(executable_name_looks_like_launcher(
            r"C:\Apps\Qoder\Qoder Launcher.exe"
        ));
        assert!(!executable_name_looks_like_launcher(
            r"D:\Apps\Qoder\Qoder.exe"
        ));
    }

    #[test]
    fn resolves_launcher_entry_to_catalog_app_when_installed() {
        let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let launcher = Path::new(&local_appdata).join(r"Qoder\Qoder Launcher\Qoder Launcher.exe");
        if !launcher.is_file() {
            return;
        }
        let launcher_path = launcher.to_string_lossy().into_owned();
        let launcher_hash = application_identity_hash(&launcher_path);
        let resolved = resolve_transcript_application(&launcher_path, "Qoder Launcher")
            .expect("resolved launcher target");
        assert_eq!(resolved.aumid.as_deref(), Some("com.qoder.app"));
        assert_eq!(resolved.name, "Qoder");
        assert!(resolved.identity_hashes.contains(&launcher_hash));
        let actual_hash = installed_executable_for_app_name("Qoder")
            .or_else(|| {
                crate::app_launcher::executables_for_window_aumid("com.qoder.app")
                    .into_iter()
                    .next()
            })
            .map(|path| application_identity_hash(&path));
        if let Some(actual_hash) = actual_hash.as_deref() {
            assert!(resolved
                .identity_hashes
                .iter()
                .any(|hash| hash == actual_hash));
            assert_eq!(resolved.identity_hash, actual_hash);
        }
        let entry = sayall_core::transcripts::AllowedTranscriptApplication {
            identity_hash: launcher_hash.clone(),
            name: "Qoder Launcher".to_owned(),
            application_key: format!("Qoder_Launcher-{launcher_hash}"),
            identity_hashes: vec![launcher_hash.clone()],
            aumid: None,
        };
        let repaired = repair_transcript_allowed_applications(vec![entry]);
        assert_eq!(repaired.len(), 1);
        assert_eq!(repaired[0].aumid.as_deref(), Some("com.qoder.app"));
        assert_eq!(repaired[0].name, "Qoder");
        assert!(repaired[0].matches_identity_hash(&launcher_hash));
        if let Some(actual_hash) = actual_hash.as_deref() {
            assert!(repaired[0].matches_identity_hash(actual_hash));
            assert_eq!(repaired[0].identity_hash, actual_hash);
        }
    }

    #[test]
    fn resolves_an_executable_path_into_an_allowlist_entry() {
        let exe = r"C:\Windows\System32\notepad.exe";
        if !Path::new(exe).is_file() {
            return;
        }
        let resolved = resolve_transcript_application(exe, "fallback").expect("resolved");
        let exe_hash = application_identity_hash(exe);
        assert!(resolved.identity_hashes.contains(&exe_hash));
        assert!(resolved.identity_hashes.contains(&resolved.identity_hash));
        assert!(resolved
            .application_key
            .ends_with(&format!("-{}", resolved.identity_hash)));
        assert!(!resolved.name.trim().is_empty());
    }

    #[test]
    fn resolves_classic_appsfolder_entry_to_target_executable_hash() {
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        if !Path::new(chrome).is_file() {
            return;
        }
        let resolved = resolve_transcript_application("shell:AppsFolder\\Chrome", "Google Chrome")
            .expect("resolved");
        assert_eq!(resolved.aumid.as_deref(), Some("Chrome"));
        assert!(resolved
            .identity_hashes
            .contains(&application_identity_hash(chrome)));
        assert!(resolved
            .identity_hashes
            .contains(&application_identity_hash("Chrome")));
        assert!(resolved.identity_hashes.contains(&resolved.identity_hash));
    }

    #[test]
    fn resolves_appsfolder_target_with_aumid_and_candidate_hashes() {
        let aumid = "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App";
        let target = format!("shell:AppsFolder\\{aumid}");
        let resolved = resolve_transcript_application(&target, "记事本").expect("resolved");
        assert_eq!(resolved.aumid.as_deref(), Some(aumid));
        assert!(resolved
            .identity_hashes
            .contains(&application_identity_hash(aumid)));
        assert!(resolved.identity_hashes.contains(&resolved.identity_hash));
        assert!(resolved
            .application_key
            .ends_with(&format!("-{}", resolved.identity_hash)));
        assert!(!resolved.name.trim().is_empty());
    }

    #[test]
    fn rejects_unknown_or_unsupported_application_targets() {
        assert!(resolve_transcript_application("", "x").is_err());
        assert!(resolve_transcript_application("http://example.com/app.exe", "x").is_err());
        assert!(resolve_transcript_application(r"C:\no\such\dir\missing.exe", "x").is_err());
        assert!(resolve_transcript_application("plain-name", "x").is_err());
    }

    #[test]
    fn rejects_restricted_application_targets() {
        let directory =
            std::env::temp_dir().join(format!("sayall-restricted-resolve-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("create temp dir");
        for (file_name, display_name) in [
            ("WeChat.exe", "微信"),
            ("Weixin.exe", "微信"),
            ("WorkBuddy.exe", "WorkBuddy"),
            ("QQ.exe", "QQ"),
        ] {
            let path = directory.join(file_name);
            std::fs::write(&path, b"MZ").expect("write placeholder");
            let error = resolve_transcript_application(path.to_str().unwrap(), display_name)
                .expect_err("restricted app must be rejected");
            assert_eq!(error, RESTRICTED_TRANSCRIPT_APPLICATION_ERROR);
            let _ = std::fs::remove_file(&path);
        }
        let _ = std::fs::remove_dir_all(&directory);
        let tencent = resolve_transcript_application("shell:AppsFolder\\Tencent.WeChat", "微信")
            .expect_err("restricted AppsFolder target must be rejected");
        assert_eq!(tencent, RESTRICTED_TRANSCRIPT_APPLICATION_ERROR);
    }
}
