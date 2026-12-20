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

// ─── 录入期「输入法让位」（2026-09-27 路线①，2026-12-21 恢复）──────────────
//
// LL 键盘钩子链为 FIFO，输入法钩子先于本应用安装；用户在输入法里配置了同样
// 的语音快捷键时，完成键（如 L）会被输入法先吞掉，物理边沿到不了本应用钩子，
// 录入只能得到前面的修饰键。录入开始时把录入窗口线程的输入区域临时切到非 IME
// 布局，输入法的和弦判定失效，物理边沿直达本应用钩子；录入结束恢复。

use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::UI::Input::Ime::ImmIsIME;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayout, GetKeyboardLayoutList, LoadKeyboardLayoutW,
    ACTIVATE_KEYBOARD_LAYOUT_FLAGS, HKL, KLF_ACTIVATE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YieldPlan {
    NotNeeded,
    SwitchTo(usize),
    NoCandidate,
}

pub fn plan_input_method_yield(
    current: usize,
    candidates: &[usize],
    is_ime: impl Fn(usize) -> bool,
) -> YieldPlan {
    if current == 0 || !is_ime(current) {
        return YieldPlan::NotNeeded;
    }
    match candidates
        .iter()
        .copied()
        .find(|hkl| *hkl != current && !is_ime(*hkl))
    {
        Some(hkl) => YieldPlan::SwitchTo(hkl),
        None => YieldPlan::NoCandidate,
    }
}

static CAPTURE_ORIGINAL_LAYOUT: AtomicUsize = AtomicUsize::new(0);

fn hkl_to_usize(hkl: HKL) -> usize {
    hkl.0 as usize
}

/// 录入开始时调用；必须在录入窗口所在线程执行。失败不阻断录入，仅日志归因。
pub fn suspend_input_method_for_capture() -> String {
    unsafe {
        let current = hkl_to_usize(GetKeyboardLayout(0));
        let mut list = [HKL::default(); 32];
        let count = GetKeyboardLayoutList(Some(&mut list));
        let candidates: Vec<usize> = list[..(count.max(0) as usize)]
            .iter()
            .map(|hkl| hkl_to_usize(*hkl))
            .collect();
        let plan = plan_input_method_yield(current, &candidates, |hkl| {
            ImmIsIME(HKL(hkl as *mut core::ffi::c_void)).as_bool()
        });
        match plan {
            YieldPlan::NotNeeded => format!(
                "capture_ime_yield outcome=not_needed current_hkl=0x{:04X}",
                current & 0xFFFF
            ),
            YieldPlan::NoCandidate => {
                match LoadKeyboardLayoutW(windows::core::w!("00000409"), KLF_ACTIVATE) {
                    Ok(hkl) => apply_yield(hkl_to_usize(hkl), current),
                    Err(_) => "capture_ime_yield outcome=no_candidate".to_owned(),
                }
            }
            YieldPlan::SwitchTo(target) => apply_yield(target, current),
        }
    }
}

fn apply_yield(target: usize, original: usize) -> String {
    unsafe {
        let activated = ActivateKeyboardLayout(
            HKL(target as *mut core::ffi::c_void),
            ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0),
        );
        let observed = hkl_to_usize(GetKeyboardLayout(0));
        CAPTURE_ORIGINAL_LAYOUT.store(original, Ordering::Relaxed);
        format!(
            "capture_ime_yield outcome={} activated={} original_hkl=0x{:04X} target_hkl=0x{:04X} observed_hkl=0x{:04X} switched={}",
            if observed == target {
                "switched"
            } else {
                "not_switched"
            },
            activated.is_ok(),
            original & 0xFFFF,
            target & 0xFFFF,
            observed & 0xFFFF,
            observed == target
        )
    }
}

/// 录入结束/取消/超时/启动失败时调用；同样必须在录入窗口所在线程执行。
pub fn restore_input_method_after_capture() -> String {
    let original = CAPTURE_ORIGINAL_LAYOUT.swap(0, Ordering::Relaxed);
    if original == 0 {
        return "capture_ime_restore outcome=not_needed".to_owned();
    }
    unsafe {
        let restored = ActivateKeyboardLayout(
            HKL(original as *mut core::ffi::c_void),
            ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0),
        );
        let observed = hkl_to_usize(GetKeyboardLayout(0));
        format!(
            "capture_ime_restore outcome={} restored={} target_hkl=0x{:04X} observed_hkl=0x{:04X}",
            if observed == original {
                "restored"
            } else {
                "not_restored"
            },
            restored.is_ok(),
            original & 0xFFFF,
            observed & 0xFFFF
        )
    }
}

#[cfg(test)]
mod yield_plan_tests {
    use super::{plan_input_method_yield, YieldPlan};

    #[test]
    fn yields_only_when_current_layout_is_an_ime() {
        let is_ime = |hkl: usize| hkl == 0x0804;
        assert_eq!(
            plan_input_method_yield(0x0804, &[0x0804, 0x0409], is_ime),
            YieldPlan::SwitchTo(0x0409)
        );
        assert_eq!(
            plan_input_method_yield(0x0409, &[0x0804, 0x0409], is_ime),
            YieldPlan::NotNeeded
        );
        assert_eq!(
            plan_input_method_yield(0, &[0x0804, 0x0409], is_ime),
            YieldPlan::NotNeeded
        );
        let both_are_ime = |hkl: usize| hkl == 0x0804 || hkl == 0x0411;
        assert_eq!(
            plan_input_method_yield(0x0804, &[0x0804, 0x0411], both_are_ime),
            YieldPlan::NoCandidate
        );
    }
}
