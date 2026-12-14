//! 和弦点按后的修饰键解粘保险（2026-12-14 现场）。
//!
//! 一次完整点按（遥控器映射动作、组合动作、管理员窗口的 service 回放）如果
//! UP 没有真正落到系统键态，修饰键会粘住，之后所有物理按键都变成组合键
//! （A → Alt+A 等）。做法：注入**前**记录和弦中修饰键的按下基线，注入**后**
//! 异步校验（不增加注入延迟）；只补发"注入前未按下、注入后仍按下、且没有
//! 更新一次注入"的键。基线已按下的键（用户物理按住、设备级语音会话持有）
//! 一律不动。
//!
//! 与设备级 Alt 的解粘保险（`ble::insure_broker_alt_released`）互补：那条
//! 覆盖虚拟键盘的长按会话，本条覆盖 SendInput / service 回放的点按和弦。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, VIRTUAL_KEY,
};

use crate::send_input::{KeyChord, KeyCode};

/// 每次完整点按递增；保险只在没有更新一次注入时补发，避免把新一次和弦
/// 自己的按下当成"粘住"放掉（快速连按同一修饰键的场景）。
static INJECTION_EPOCH: AtomicU64 = AtomicU64::new(0);

/// 按住型和弦（语音快捷键 / 应用切换器）的代次：按下时递增，释放后的保险
/// 只在没有更新一次按住时补发（快速连按时不打断新一次按住）。
static HOLD_EPOCH: AtomicU64 = AtomicU64::new(0);

/// 当前是否存在本模块记录的按住（按下与释放必须成对）；防止"只释放没按下"
/// 的路径误放用户物理按住的修饰键。
static HOLD_ACTIVE: AtomicBool = AtomicBool::new(false);

/// 按住型和弦按下时调用。只有含修饰键的按住才推进代次：普通键的按下/释放
/// 不得把前一次修饰键按住尚未完成（60 ms 窗口内）的保险挤掉。
pub(crate) fn begin_hold(chord: &KeyChord) -> u64 {
    HOLD_ACTIVE.store(true, Ordering::SeqCst);
    if chord.keys.iter().any(|key| modifier_vk(key).is_some()) {
        HOLD_EPOCH.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        HOLD_EPOCH.load(Ordering::SeqCst)
    }
}

/// 释放时调用：只有确实处于按住态才返回代次（供保险判定），
/// 并把按住态清零。
pub(crate) fn end_hold() -> Option<u64> {
    if !HOLD_ACTIVE.swap(false, Ordering::SeqCst) {
        return None;
    }
    Some(HOLD_EPOCH.load(Ordering::SeqCst))
}

/// 修饰键 → VK（纯函数，单测覆盖）；非修饰键返回 None。
/// 用具体左右 VK 判定，泛型 Control/Shift/Alt 用通用 VK（系统按当前侧处理）。
pub(crate) fn modifier_vk(key: &KeyCode) -> Option<u16> {
    Some(match key {
        KeyCode::Control => 0x11,
        KeyCode::LeftControl => 0xA2,
        KeyCode::RightControl => 0xA3,
        KeyCode::Shift => 0x10,
        KeyCode::LeftShift => 0xA0,
        KeyCode::RightShift => 0xA1,
        KeyCode::Alt => 0x12,
        KeyCode::LeftAlt => 0xA4,
        KeyCode::RightAlt => 0xA5,
        KeyCode::LeftWindows => 0x5B,
        KeyCode::RightWindows => 0x5C,
        _ => return None,
    })
}

/// 是否补发 UP（纯函数，单测覆盖）：只有注入前未按下、注入后仍按下才补。
pub(crate) fn should_release_modifier(down_before: bool, down_now: bool) -> bool {
    !down_before && down_now
}

fn key_down_now(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

fn send_key_up(vk: u16) -> bool {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1 }
}

/// 注入前调用：开启新代次并采集修饰键的按下基线（开销为每键一次
/// `GetAsyncKeyState`，不打开任何句柄）。
pub(crate) fn begin_injection_and_capture(chord: &KeyChord) -> (u64, Vec<(u16, bool)>) {
    // 只有含修饰键的点按才推进代次：普通单键（Enter/方向键等）的注入不得把
    // 前一次修饰键点按尚未完成（60 ms 窗口内）的保险挤掉。
    let vks: Vec<u16> = chord.keys.iter().filter_map(modifier_vk).collect();
    if vks.is_empty() {
        return (0, Vec::new());
    }
    let epoch = INJECTION_EPOCH.fetch_add(1, Ordering::SeqCst) + 1;
    let baseline = vks.into_iter().map(|vk| (vk, key_down_now(vk))).collect();
    (epoch, baseline)
}

/// 注入后调用：异步校验并补发 UP（不阻塞注入路径；无修饰键时零开销）。
pub(crate) fn insure_released_async(baseline: Vec<(u16, bool)>, epoch: u64, source: &'static str) {
    if baseline.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("chord-unstick".into())
        .spawn(move || {
            // 给注入的 UP 一个到达窗口；正常路径这里什么都不做。
            std::thread::sleep(Duration::from_millis(60));
            if INJECTION_EPOCH.load(Ordering::SeqCst) != epoch {
                return;
            }
            for (vk, down_before) in baseline {
                if !should_release_modifier(down_before, key_down_now(vk)) {
                    continue;
                }
                let sent = send_key_up(vk);
                crate::ble::gatt_note(format!(
                    "stuck_modifier source={source} key=0x{vk:02X} action=release_insurance sent={} epoch={epoch}",
                    sent as u8
                ));
            }
        });
}

/// 按住型和弦释放后调用：异步校验，仍按下的修饰键补发 UP。
///
/// 语义与点按保险不同：按住期间修饰键本来就该是按下状态，释放后才校验；
/// 代次未变（没有更新一次按住）且系统仍认为按下 → 补发。用户恰好物理
/// 按住同一修饰键的概率极低，与设备级 Alt 保险同一取舍。
pub(crate) fn insure_hold_released_async(chord: &KeyChord, epoch: u64, source: &'static str) {
    let vks: Vec<u16> = chord.keys.iter().filter_map(modifier_vk).collect();
    if vks.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("hold-unstick".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(60));
            if HOLD_EPOCH.load(Ordering::SeqCst) != epoch {
                return;
            }
            for vk in vks {
                if !key_down_now(vk) {
                    continue;
                }
                let sent = send_key_up(vk);
                crate::ble::gatt_note(format!(
                    "stuck_modifier source={source} key=0x{vk:02X} action=release_insurance sent={} epoch={epoch}",
                    sent as u8
                ));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{
        begin_hold, begin_injection_and_capture, end_hold, modifier_vk, should_release_modifier,
    };
    use crate::send_input::{KeyChord, KeyCode};

    fn chord(keys: &[KeyCode]) -> KeyChord {
        KeyChord {
            keys: keys.to_vec(),
        }
    }

    #[test]
    fn modifier_mapping_covers_both_sides_and_generic_keys() {
        assert_eq!(modifier_vk(&KeyCode::Control), Some(0x11));
        assert_eq!(modifier_vk(&KeyCode::LeftControl), Some(0xA2));
        assert_eq!(modifier_vk(&KeyCode::RightControl), Some(0xA3));
        assert_eq!(modifier_vk(&KeyCode::Shift), Some(0x10));
        assert_eq!(modifier_vk(&KeyCode::LeftShift), Some(0xA0));
        assert_eq!(modifier_vk(&KeyCode::RightShift), Some(0xA1));
        assert_eq!(modifier_vk(&KeyCode::Alt), Some(0x12));
        assert_eq!(modifier_vk(&KeyCode::LeftAlt), Some(0xA4));
        assert_eq!(modifier_vk(&KeyCode::RightAlt), Some(0xA5));
        assert_eq!(modifier_vk(&KeyCode::LeftWindows), Some(0x5B));
        assert_eq!(modifier_vk(&KeyCode::RightWindows), Some(0x5C));
        // 非修饰键不参与保险。
        assert_eq!(modifier_vk(&KeyCode::A), None);
        assert_eq!(modifier_vk(&KeyCode::Digit6), None);
        assert_eq!(modifier_vk(&KeyCode::Enter), None);
    }

    #[test]
    fn insurance_only_releases_keys_we_pressed_and_left_stuck() {
        assert!(should_release_modifier(false, true));
        // 基线已按下（用户物理按住 / 设备级会话持有）一律不动。
        assert!(!should_release_modifier(true, true));
        // 正常释放路径 / 本来就抬起：不动。
        assert!(!should_release_modifier(false, false));
        assert!(!should_release_modifier(true, false));
    }

    /// 无修饰键的点按不推进代次：普通键注入不得挤掉前一次修饰键点按
    /// 尚未完成（60 ms 窗口内）的保险。
    #[test]
    fn plain_chords_do_not_consume_insurance_epochs() {
        let (plain_epoch, plain_baseline) = begin_injection_and_capture(&chord(&[KeyCode::Enter]));
        assert_eq!(plain_epoch, 0);
        assert!(plain_baseline.is_empty());
        let (chord_epoch, chord_baseline) =
            begin_injection_and_capture(&chord(&[KeyCode::LeftControl, KeyCode::C]));
        assert!(chord_epoch > 0);
        assert_eq!(chord_baseline.len(), 1);
    }

    /// 按住型保险只在成对的"按下 → 释放"之间生效：只释放没按下的路径
    /// （防御性释放）不得触发补发，也不得掩盖后来的新按住。
    #[test]
    fn hold_insurance_requires_paired_press_and_release() {
        let modifier_chord = chord(&[KeyCode::LeftControl, KeyCode::LeftWindows]);
        let plain_chord = chord(&[KeyCode::Enter]);
        let first = begin_hold(&modifier_chord);
        assert_eq!(end_hold(), Some(first));
        // 未按下直接释放：无代次，保险不运行。
        assert_eq!(end_hold(), None);
        // 普通键按住不推进代次（不会挤掉上一次修饰键按住的保险）。
        let _ = begin_hold(&plain_chord);
        assert_eq!(end_hold(), Some(first));
        // 新按住产生新代次（单调递增），旧代次的保险据此让位。
        let second = begin_hold(&modifier_chord);
        assert!(second > first);
        assert_eq!(end_hold(), Some(second));
    }
}
