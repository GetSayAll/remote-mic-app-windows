use sayall_core::settings::VoiceInputTool;
pub(crate) fn foreground_is_self() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            return false;
        }
        let mut process_id: u32 = 0;
        GetWindowThreadProcessId(foreground, Some(&mut process_id));
        process_id != 0 && process_id == std::process::id()
    }
}
pub(crate) struct ForegroundProbe {
    pub pid: u32,
    pub class_token: String,
    pub hkl: u32,
    pub focus_class: String,
}

/// 焦点控件类名 → 诊断标记（纯函数，单测覆盖）：
/// 空串（拿不到 / 前台没有焦点控件）落 `none`，非空落稳定哈希。
fn focus_token(class: Option<&str>) -> String {
    match class {
        Some(name) if !name.is_empty() => class_token(name),
        _ => "none".to_owned(),
    }
}

pub(crate) fn foreground_probe() -> ForegroundProbe {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
        GUITHREADINFO,
    };
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            return ForegroundProbe {
                pid: 0,
                class_token: "none".to_owned(),
                hkl: 0,
                focus_class: "none".to_owned(),
            };
        }
        let mut process_id: u32 = 0;
        let thread_id = GetWindowThreadProcessId(foreground, Some(&mut process_id));
        let mut buffer = [0u16; 256];
        let len = GetClassNameW(foreground, &mut buffer);
        let class = if len > 0 {
            String::from_utf16_lossy(&buffer[..len as usize])
        } else {
            String::new()
        };
        // 键盘布局按**线程**取：Windows 的"为每个应用窗口记住输入法"就体现在
        // 这里，取本进程的会永远是自己的值（假阳性来源）。
        let hkl = if thread_id != 0 {
            GetKeyboardLayout(thread_id).0 as u32
        } else {
            0
        };
        // 焦点控件：拿不到 GUITHREADINFO（前台线程无消息队列等）按 none 处理。
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if thread_id != 0 && GetGUIThreadInfo(thread_id, &mut info).is_ok() {
            let hwnd = info.hwndFocus;
            if hwnd.0.is_null() {
                None
            } else {
                let mut name = [0u16; 256];
                let name_len = GetClassNameW(hwnd, &mut name);
                (name_len > 0).then(|| String::from_utf16_lossy(&name[..name_len as usize]))
            }
        } else {
            None
        };
        ForegroundProbe {
            pid: process_id,
            class_token: if class.is_empty() {
                "unknown".to_owned()
            } else {
                class_token(&class)
            },
            hkl,
            focus_class: focus_token(focus.as_deref()),
        }
    }
}

/// 窗口类名的稳定哈希（FNV-1a 64 → 高 32 位，8 位十六进制；输入先转小写）。
///
/// 实现迁到 `input_target`（注入目标探针也用它），此处 re-export 保持既有调用点不变。
pub(crate) use crate::input_target::class_token;
type AgeSlot = std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>>;

fn note_now(slot: &AgeSlot) {
    let slot = slot.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(std::time::Instant::now());
}

fn age_of(slot: &AgeSlot) -> Option<u64> {
    let slot = slot.get_or_init(|| std::sync::Mutex::new(None));
    let guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.map(|instant| instant.elapsed().as_millis() as u64)
}

pub(crate) fn age_label(age: Option<u64>) -> String {
    age.map(|value| value.to_string())
        .unwrap_or_else(|| "never".to_owned())
}
/// 不再依赖人工回忆"大概隔了几秒"。
static LAST_TOOL_SELECT_AT: AgeSlot = std::sync::OnceLock::new();

/// 最近一次「按住说话快捷键变更」（报告层合成目标随之下发）的时刻（2026-10-09）。
static LAST_HOTKEY_CHANGE_AT: AgeSlot = std::sync::OnceLock::new();
/// 记录一次「选中输入工具」（任何一次 set 调用都算，含应用启动时的配置装载）。
pub(crate) fn note_tool_select() {
    note_now(&LAST_TOOL_SELECT_AT);
}

/// 记录一次「按住说话快捷键变更」（任何一次 set 调用都算，含清空）。
pub(crate) fn note_hotkey_change() {
    note_now(&LAST_HOTKEY_CHANGE_AT);
}

/// 距离最近一次「选中输入工具」过去了多少毫秒；从未选过返回 None。
pub(crate) fn tool_select_age_ms() -> Option<u64> {
    age_of(&LAST_TOOL_SELECT_AT)
}

/// 距离最近一次「按住说话快捷键变更」过去了多少毫秒；从未变过返回 None。
pub(crate) fn hotkey_change_age_ms() -> Option<u64> {
    age_of(&LAST_HOTKEY_CHANGE_AT)
}

pub(crate) fn tool_label(tool: Option<VoiceInputTool>) -> &'static str {
    match tool {
        Some(VoiceInputTool::Vokie) => "vokie",
        Some(VoiceInputTool::Typeless) => "typeless",
        Some(VoiceInputTool::Other) => "other",
        None => "none",
    }
}
