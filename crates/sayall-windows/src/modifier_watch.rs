//! 卡键观测（2026-12-14 现场：客户说不清「键盘失灵」的经过，日志必须自答）。
//!
//! 每 2 秒采样左右 Alt/Ctrl/Win 的系统键态（Shift 排除：大写与符号属正常
//! 按住），出现以下两类异常时落一条 `modifier_watch` 日志，恢复时再落一条
//! `cleared`（含持续时长与期间按键总数）：
//!
//! - `held_long`：连续按住 >= 25 s 且不是设备级语音会话在持有（正常按键
//!   不会按住修饰键半分钟）；
//! - `phantom`：系统认为按下，但本进程从未见过该键的真实按下沿（别的程序
//!   注入后 UP 丢失，或上游钩子吞掉了边沿）。
//!
//! 只观测、不改键态：自动释放要等这类日志拿到现场证据后再上，避免误放
//! 用户自己按住的修饰键。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

/// 连续按住超过该时长（且非语音会话持有）即记录。
pub(crate) const HOLD_REPORT_MS: u64 = 25_000;
/// 「系统按下但本进程没见过的边沿」持续超过该时长即记录。
pub(crate) const PHANTOM_REPORT_MS: u64 = 3_000;
/// 采样间隔。
const SAMPLE_INTERVAL: Duration = Duration::from_secs(2);

const VK_LMENU: u16 = 0xA4;
const VK_RMENU: u16 = 0xA5;
const VK_LCONTROL: u16 = 0xA2;
const VK_RCONTROL: u16 = 0xA3;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;

/// 单侧修饰键采样对象。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModifierKey {
    LeftAlt,
    RightAlt,
    LeftControl,
    RightControl,
    LeftWindows,
    RightWindows,
}

impl ModifierKey {
    pub(crate) const ALL: [ModifierKey; 6] = [
        ModifierKey::LeftAlt,
        ModifierKey::RightAlt,
        ModifierKey::LeftControl,
        ModifierKey::RightControl,
        ModifierKey::LeftWindows,
        ModifierKey::RightWindows,
    ];

    fn vk(self) -> u16 {
        match self {
            ModifierKey::LeftAlt => VK_LMENU,
            ModifierKey::RightAlt => VK_RMENU,
            ModifierKey::LeftControl => VK_LCONTROL,
            ModifierKey::RightControl => VK_RCONTROL,
            ModifierKey::LeftWindows => VK_LWIN,
            ModifierKey::RightWindows => VK_RWIN,
        }
    }

    fn label(self) -> &'static str {
        match self {
            ModifierKey::LeftAlt => "left_alt",
            ModifierKey::RightAlt => "right_alt",
            ModifierKey::LeftControl => "left_control",
            ModifierKey::RightControl => "right_control",
            ModifierKey::LeftWindows => "left_windows",
            ModifierKey::RightWindows => "right_windows",
        }
    }

    /// 与 `key_gate` 的「非 Shift 修饰键」掩码位一致：1=Ctrl，2=Alt，4=Win。
    fn tracked_bit(self) -> u64 {
        match self {
            ModifierKey::LeftAlt | ModifierKey::RightAlt => 2,
            ModifierKey::LeftControl | ModifierKey::RightControl => 1,
            ModifierKey::LeftWindows | ModifierKey::RightWindows => 4,
        }
    }

    fn is_right_alt(self) -> bool {
        matches!(self, ModifierKey::RightAlt)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WatchAction {
    HeldLong,
    Phantom,
    Cleared,
}

impl WatchAction {
    fn label(self) -> &'static str {
        match self {
            WatchAction::HeldLong => "held_long",
            WatchAction::Phantom => "phantom",
            WatchAction::Cleared => "cleared",
        }
    }
}

/// 单键按住状态机（纯逻辑，单测覆盖）。
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct HoldState {
    since: Option<Instant>,
    reported: bool,
}

impl HoldState {
    /// 采样一次；返回需要落盘的动作与当时的持续时长。
    ///
    /// `phantom`：系统按下但本进程没见过该键的真实边沿；
    /// `legit_hold`：这次按住有正当来源（设备级语音会话持有右 Alt）。
    pub(crate) fn observe(
        &mut self,
        down: bool,
        now: Instant,
        phantom: bool,
        legit_hold: bool,
    ) -> Option<(WatchAction, u64)> {
        if !down {
            let held_ms = self.held_ms(now);
            let reported = self.reported;
            self.since = None;
            self.reported = false;
            return if reported {
                Some((WatchAction::Cleared, held_ms))
            } else {
                None
            };
        }
        let since = *self.since.get_or_insert(now);
        let held_ms = now.saturating_duration_since(since).as_millis() as u64;
        if self.reported {
            return None;
        }
        if phantom && held_ms >= PHANTOM_REPORT_MS {
            self.reported = true;
            return Some((WatchAction::Phantom, held_ms));
        }
        if !legit_hold && held_ms >= HOLD_REPORT_MS {
            self.reported = true;
            return Some((WatchAction::HeldLong, held_ms));
        }
        None
    }

    fn held_ms(&self, now: Instant) -> u64 {
        self.since
            .map(|since| now.saturating_duration_since(since).as_millis() as u64)
            .unwrap_or(0)
    }
}

/// 启动采样线程（进程内只启动一次）。
pub fn start_modifier_watch() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("sayall-modifier-watch".into())
        .spawn(move || {
            let mut states = [HoldState::default(); ModifierKey::ALL.len()];
            loop {
                std::thread::sleep(SAMPLE_INTERVAL);
                // 门控没运行（宿主钩子未安装/已断开）时掩码不可信，不采样。
                if !crate::key_gate::gate_active() {
                    for state in &mut states {
                        *state = HoldState::default();
                    }
                    continue;
                }
                let now = Instant::now();
                let tracked = crate::key_gate::tracked_modifier_mask();
                let voice_hold = crate::ble::voice_virtual_hold_active();
                for (index, key) in ModifierKey::ALL.iter().enumerate() {
                    let down = unsafe { GetAsyncKeyState(key.vk() as i32) < 0 };
                    // 语音会话的设备级虚拟键盘（单 Alt 或服务按住的和弦）会持续
                    // 按住修饰键，属于正当来源。
                    let legit_hold =
                        voice_hold && (key.is_right_alt() || tracked & key.tracked_bit() != 0);
                    let phantom = down && !legit_hold && tracked & key.tracked_bit() == 0;
                    if let Some((action, held_ms)) =
                        states[index].observe(down, now, phantom, legit_hold)
                    {
                        crate::ble::gatt_note(format!(
                            "modifier_watch key={} action={} held_ms={held_ms} tracked=0x{tracked:02X} broker_hold={} keys_total={}",
                            key.label(),
                            action.label(),
                            voice_hold as u8,
                            crate::key_gate::hook_calls_total(),
                        ));
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        static BASE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *BASE.get_or_init(Instant::now) + Duration::from_millis(ms)
    }

    #[test]
    fn plain_short_press_never_reports() {
        let mut state = HoldState::default();
        assert_eq!(state.observe(true, at(0), false, false), None);
        assert_eq!(state.observe(true, at(500), false, false), None);
        assert_eq!(state.observe(false, at(900), false, false), None);
    }

    #[test]
    fn long_hold_reports_once_then_cleared() {
        let mut state = HoldState::default();
        assert_eq!(state.observe(true, at(0), false, false), None);
        assert_eq!(state.observe(true, at(24_000), false, false), None);
        assert_eq!(
            state.observe(true, at(26_000), false, false),
            Some((WatchAction::HeldLong, 26_000))
        );
        // 已报告：按住期间不再重复。
        assert_eq!(state.observe(true, at(40_000), false, false), None);
        // 恢复：报一次 cleared 并带总时长。
        assert_eq!(
            state.observe(false, at(50_000), false, false),
            Some((WatchAction::Cleared, 50_000))
        );
        // 之后再次按住重新计时。
        assert_eq!(state.observe(true, at(60_000), false, false), None);
        assert_eq!(state.observe(false, at(61_000), false, false), None);
    }

    #[test]
    fn legit_hold_suppresses_long_report_but_not_phantom() {
        // 设备级语音会话持有右 Alt：长按不报。
        let mut state = HoldState::default();
        assert_eq!(state.observe(true, at(0), false, true), None);
        assert_eq!(state.observe(true, at(30_000), false, true), None);
        assert_eq!(state.observe(false, at(31_000), false, false), None);
    }

    #[test]
    fn phantom_reports_quickly_once() {
        let mut state = HoldState::default();
        assert_eq!(state.observe(true, at(0), true, false), None);
        assert_eq!(
            state.observe(true, at(3_200), true, false),
            Some((WatchAction::Phantom, 3_200))
        );
        assert_eq!(state.observe(true, at(5_000), true, false), None);
        assert_eq!(
            state.observe(false, at(6_000), true, false),
            Some((WatchAction::Cleared, 6_000))
        );
    }

    #[test]
    fn cleared_only_after_reported_episode() {
        let mut state = HoldState::default();
        state.observe(true, at(0), false, false);
        // 没到阈值就松开：不写 cleared（避免正常按键刷日志）。
        assert_eq!(state.observe(false, at(1_000), false, false), None);
    }

    #[test]
    fn tracked_bits_match_key_gate_mask() {
        assert_eq!(ModifierKey::LeftControl.tracked_bit(), 1);
        assert_eq!(ModifierKey::RightAlt.tracked_bit(), 2);
        assert_eq!(ModifierKey::LeftAlt.tracked_bit(), 2);
        assert_eq!(ModifierKey::LeftWindows.tracked_bit(), 4);
        assert_eq!(ModifierKey::RightWindows.tracked_bit(), 4);
    }
}
