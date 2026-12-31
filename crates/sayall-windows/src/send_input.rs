use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::Duration;
use thiserror::Error;

use crate::raw_input::RemoteButton;
use crate::RemoteModel;

const MAX_CHORD_KEYS: usize = 4;

/// 本应用 SendInput 注入事件的 `dwExtraInfo` 标记。键盘钩子用它与 Windows
/// 把 A3 HID 消费键转出的原生“注入”事件区分开：自家映射动作必须放行，
/// 遥控器原生副作用要吞掉。
pub const SAYALL_INJECTED_EXTRA_INFO: usize = 0x5341_5941_4C4C;

/// Gap between consecutive edges of a held-chord submission (voice hold hotkey).
///
/// voice 2.1.3.18 does not recognize Ctrl+Win injected as one zero-gap
/// SendInput batch: the modifier DOWN edge and the second key DOWN edge must
/// be separated in time, otherwise the voice session never starts. Per-event
/// submission with a small gap triggers reliably; 20 ms was validated at 4/4
/// (20/40/60 ms all 4/4, zero-gap batch 0/2; see
/// docs/investigations/evidence/p and
/// Testing\investigation\p-chord-gap-experiment.ps1, 2026-09-04). Keep this
/// gap small: it sits on the critical path of every voice-key press.
/// 80 ms = 字段验证稳定值（PR #16 release 4918d61）；20ms（cef24d3 2026-09-05）
/// 在语音输入工具钩子冷/节流状态下首按必失败——用户实证遥控器闲置后首按
/// 失败、再按成功稳定复现（7 次发作取证 sayall-diag.log 20:15-20:27）；
/// 20ms 的"4/4 验证"全部为热状态连续测试，未覆盖冷态。回退恢复 80ms。
/// "voice 休眠"调查整体发生于 20ms 回归之后，其现象学与冷态拒绝一致。
pub const HOLD_CHORD_EVENT_GAP: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyCode {
    Control,
    LeftControl,
    RightControl,
    Shift,
    LeftShift,
    RightShift,
    Alt,
    LeftAlt,
    RightAlt,
    LeftWindows,
    RightWindows,
    Backspace,
    Tab,
    Enter,
    Escape,
    Space,
    PageUp,
    PageDown,
    End,
    Home,
    Left,
    Up,
    Right,
    Down,
    Insert,
    Delete,
    Apps,
    VolumeMute,
    VolumeDown,
    VolumeUp,
    MediaPrev,
    MediaNext,
    MediaPlayPause,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    /// OEM 标点键（VK_OEM_*）。组合动作/按键映射要能录入并回注 Ctrl+标点，
    /// 不能只支持其中一两个键——缺一个就表现为“按键完全没反应”。
    /// 语义键名使用键帽字符，与 `macro_runtime::key_code_to_macro_key` 一致。
    Oem1,
    /// `= +`
    OemPlus,
    /// `, <`
    OemComma,
    /// `- _`
    OemMinus,
    /// `. >`
    OemPeriod,
    /// `/ ?`
    Oem2,
    /// `` ` ~ ``（遥控器 TV 键的原生等价键）
    Oem3,
    /// `[ {`
    Oem4,
    /// `\ |`
    Oem5,
    /// `] }`
    Oem6,
    /// `' "`
    Oem7,
    /// ISO 额外 `\ |` 键（VK_OEM_102）
    Oem102,
    /// 小键盘数字与运算符（VK_NUMPAD*）。带 NumLock 时与主键盘数字
    /// 的 VK 不同，必须单独映射，否则 Ctrl+小键盘 +/−/0 会被静默吞掉。
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadMultiply,
    NumpadAdd,
    NumpadSubtract,
    NumpadDecimal,
    NumpadDivide,
    NumLock,
}

impl KeyCode {
    pub fn virtual_key(self) -> u16 {
        match self {
            Self::Backspace => 0x08,
            Self::Tab => 0x09,
            Self::Enter => 0x0D,
            Self::Shift => 0x10,
            Self::Control => 0x11,
            Self::Alt => 0x12,
            Self::Escape => 0x1B,
            Self::Space => 0x20,
            Self::PageUp => 0x21,
            Self::PageDown => 0x22,
            Self::End => 0x23,
            Self::Home => 0x24,
            Self::Left => 0x25,
            Self::Up => 0x26,
            Self::Right => 0x27,
            Self::Down => 0x28,
            Self::Insert => 0x2D,
            Self::Delete => 0x2E,
            Self::Digit0 => 0x30,
            Self::Digit1 => 0x31,
            Self::Digit2 => 0x32,
            Self::Digit3 => 0x33,
            Self::Digit4 => 0x34,
            Self::Digit5 => 0x35,
            Self::Digit6 => 0x36,
            Self::Digit7 => 0x37,
            Self::Digit8 => 0x38,
            Self::Digit9 => 0x39,
            Self::A => 0x41,
            Self::B => 0x42,
            Self::C => 0x43,
            Self::D => 0x44,
            Self::E => 0x45,
            Self::F => 0x46,
            Self::G => 0x47,
            Self::H => 0x48,
            Self::I => 0x49,
            Self::J => 0x4A,
            Self::K => 0x4B,
            Self::L => 0x4C,
            Self::M => 0x4D,
            Self::N => 0x4E,
            Self::O => 0x4F,
            Self::P => 0x50,
            Self::Q => 0x51,
            Self::R => 0x52,
            Self::S => 0x53,
            Self::T => 0x54,
            Self::U => 0x55,
            Self::V => 0x56,
            Self::W => 0x57,
            Self::X => 0x58,
            Self::Y => 0x59,
            Self::Z => 0x5A,
            Self::LeftWindows => 0x5B,
            Self::RightWindows => 0x5C,
            Self::Apps => 0x5D,
            Self::F1 => 0x70,
            Self::F2 => 0x71,
            Self::F3 => 0x72,
            Self::F4 => 0x73,
            Self::F5 => 0x74,
            Self::F6 => 0x75,
            Self::F7 => 0x76,
            Self::F8 => 0x77,
            Self::F9 => 0x78,
            Self::F10 => 0x79,
            Self::F11 => 0x7A,
            Self::F12 => 0x7B,
            Self::LeftShift => 0xA0,
            Self::RightShift => 0xA1,
            Self::LeftControl => 0xA2,
            Self::RightControl => 0xA3,
            Self::LeftAlt => 0xA4,
            Self::RightAlt => 0xA5,
            Self::VolumeMute => 0xAD,
            Self::VolumeDown => 0xAE,
            Self::VolumeUp => 0xAF,
            Self::MediaPrev => 0xB1,
            Self::MediaNext => 0xB0,
            Self::MediaPlayPause => 0xB3,
            Self::Oem1 => 0xBA,
            Self::OemPlus => 0xBB,
            Self::OemComma => 0xBC,
            Self::OemMinus => 0xBD,
            Self::OemPeriod => 0xBE,
            Self::Oem2 => 0xBF,
            Self::Oem3 => 0xC0,
            Self::Oem4 => 0xDB,
            Self::Oem5 => 0xDC,
            Self::Oem6 => 0xDD,
            Self::Oem7 => 0xDE,
            Self::Oem102 => 0xE2,
            Self::Numpad0 => 0x60,
            Self::Numpad1 => 0x61,
            Self::Numpad2 => 0x62,
            Self::Numpad3 => 0x63,
            Self::Numpad4 => 0x64,
            Self::Numpad5 => 0x65,
            Self::Numpad6 => 0x66,
            Self::Numpad7 => 0x67,
            Self::Numpad8 => 0x68,
            Self::Numpad9 => 0x69,
            Self::NumpadMultiply => 0x6A,
            Self::NumpadAdd => 0x6B,
            Self::NumpadSubtract => 0x6D,
            Self::NumpadDecimal => 0x6E,
            Self::NumpadDivide => 0x6F,
            Self::NumLock => 0x90,
        }
    }

    /// PS/2 Set-1 物理扫描码 + 扩展（E0）标志。`None` = 该键没有标准
    /// Set-1 扫描码（媒体键：系统只给出 ACPI/E0 形态），调用方回落虚拟键注入。
    ///
    /// 为什么映射动作也必须带扫描码（Issue #195，2026-10-08）：`SendInput`
    /// 的纯虚拟键事件到达系统时 `scanCode = 0`（本机 LL 钩子探针实测；与
    /// docs/investigations/2026-09-23-rc003-hid-host-write-tap-result.md
    /// §4.5 的 Raw Input 观察一致）。按**物理键位**认键的消费者（键盘测试
    /// 网页、部分 Electron 应用、游戏）因此收不到这些键——同一个 Esc 映射，
    /// 只补上扫描码 0x01 就能被它们识别（报告人 0.5.0/0.5.1 对照 + 真机 UAT）。
    ///
    /// ⚠️ 扫描码不是 HID usage：[`KeyCode::hid_usage`] 的 Escape 是 0x29，
    /// 而 0x29 是反引号（OEM_3）的扫描码，填错会打出 `` ` ``。
    ///
    /// 物理身份优先：左右修饰键、左右 Win 用各自的扫描码 + E0 前缀，保持
    /// 「按住说话」等和弦与真实硬件同形（2026-09-06 定案）。
    pub fn physical_scan_code(self) -> Option<(u16, bool)> {
        Some(match self {
            // 修饰键：左右必须各自成对（E0 前缀区分物理身份）。
            Self::Control | Self::LeftControl => (0x1D, false),
            Self::RightControl => (0x1D, true),
            Self::Shift | Self::LeftShift => (0x2A, false),
            Self::RightShift => (0x36, false),
            Self::Alt | Self::LeftAlt => (0x38, false),
            Self::RightAlt => (0x38, true),
            Self::LeftWindows => (0x5B, true),
            Self::RightWindows => (0x5C, true),
            // 主键区非扩展键。
            Self::Backspace => (0x0E, false),
            Self::Tab => (0x0F, false),
            Self::Enter => (0x1C, false),
            Self::Escape => (0x01, false),
            Self::Space => (0x39, false),
            Self::Oem1 => (0x27, false),
            Self::OemPlus => (0x0D, false),
            Self::OemComma => (0x33, false),
            Self::OemMinus => (0x0C, false),
            Self::OemPeriod => (0x34, false),
            Self::Oem2 => (0x35, false),
            Self::Oem3 => (0x29, false),
            Self::Oem4 => (0x1A, false),
            Self::Oem5 => (0x2B, false),
            Self::Oem6 => (0x1B, false),
            Self::Oem7 => (0x28, false),
            Self::Oem102 => (0x56, false),
            // 小键盘：导航簇扫描码复用，NumLock 状态决定数字/导航。Divide 是 E0 35。
            Self::Numpad0 => (0x52, false),
            Self::Numpad1 => (0x4F, false),
            Self::Numpad2 => (0x50, false),
            Self::Numpad3 => (0x51, false),
            Self::Numpad4 => (0x4B, false),
            Self::Numpad5 => (0x4C, false),
            Self::Numpad6 => (0x4D, false),
            Self::Numpad7 => (0x47, false),
            Self::Numpad8 => (0x48, false),
            Self::Numpad9 => (0x49, false),
            Self::NumpadMultiply => (0x37, false),
            Self::NumpadAdd => (0x4E, false),
            Self::NumpadSubtract => (0x4A, false),
            Self::NumpadDecimal => (0x53, false),
            Self::NumpadDivide => (0x35, true),
            Self::NumLock => (0x45, false),
            // 导航簇与菜单键是扩展键：漏掉 E0 会退化成小键盘数字键。
            Self::Home => (0x47, true),
            Self::Up => (0x48, true),
            Self::PageUp => (0x49, true),
            Self::Left => (0x4B, true),
            Self::Right => (0x4D, true),
            Self::End => (0x4F, true),
            Self::Down => (0x50, true),
            Self::PageDown => (0x51, true),
            Self::Insert => (0x52, true),
            Self::Delete => (0x53, true),
            Self::Apps => (0x5D, true),
            // 字母（QWERTY 行 0x10-0x19 / 主行 0x1E-0x26 / 下排 0x2C-0x32）。
            Self::Q => (0x10, false),
            Self::W => (0x11, false),
            Self::E => (0x12, false),
            Self::R => (0x13, false),
            Self::T => (0x14, false),
            Self::Y => (0x15, false),
            Self::U => (0x16, false),
            Self::I => (0x17, false),
            Self::O => (0x18, false),
            Self::P => (0x19, false),
            Self::A => (0x1E, false),
            Self::S => (0x1F, false),
            Self::D => (0x20, false),
            Self::F => (0x21, false),
            Self::G => (0x22, false),
            Self::H => (0x23, false),
            Self::J => (0x24, false),
            Self::K => (0x25, false),
            Self::L => (0x26, false),
            Self::Z => (0x2C, false),
            Self::X => (0x2D, false),
            Self::C => (0x2E, false),
            Self::V => (0x2F, false),
            Self::B => (0x30, false),
            Self::N => (0x31, false),
            Self::M => (0x32, false),
            // 数字行：Digit1-9 = 0x02-0x0A，Digit0 在行尾 = 0x0B。
            Self::Digit1 => (0x02, false),
            Self::Digit2 => (0x03, false),
            Self::Digit3 => (0x04, false),
            Self::Digit4 => (0x05, false),
            Self::Digit5 => (0x06, false),
            Self::Digit6 => (0x07, false),
            Self::Digit7 => (0x08, false),
            Self::Digit8 => (0x09, false),
            Self::Digit9 => (0x0A, false),
            Self::Digit0 => (0x0B, false),
            // 功能键：F1-F10 = 0x3B-0x44，F11/F12 另起（0x57/0x58）。
            Self::F1 => (0x3B, false),
            Self::F2 => (0x3C, false),
            Self::F3 => (0x3D, false),
            Self::F4 => (0x3E, false),
            Self::F5 => (0x3F, false),
            Self::F6 => (0x40, false),
            Self::F7 => (0x41, false),
            Self::F8 => (0x42, false),
            Self::F9 => (0x43, false),
            Self::F10 => (0x44, false),
            Self::F11 => (0x57, false),
            Self::F12 => (0x58, false),
            // 媒体键：无标准 Set-1 扫描码，保持虚拟键注入（见上方说明）。
            Self::VolumeMute
            | Self::VolumeDown
            | Self::VolumeUp
            | Self::MediaPrev
            | Self::MediaNext
            | Self::MediaPlayPause => return None,
        })
    }

    pub fn is_extended(self) -> bool {
        matches!(
            self,
            Self::PageUp
                | Self::PageDown
                | Self::End
                | Self::Home
                | Self::Left
                | Self::Up
                | Self::Right
                | Self::Down
                | Self::Insert
                | Self::Delete
                | Self::Apps
                | Self::VolumeMute
                | Self::VolumeDown
                | Self::VolumeUp
                | Self::MediaPrev
                | Self::MediaNext
                | Self::MediaPlayPause
                | Self::NumpadDivide
                | Self::RightControl
                | Self::RightAlt
                | Self::LeftWindows
                | Self::RightWindows
        )
    }

    /// 是否为「单独按下无连续语义」的修饰键（不参与按住连续触发的单键判定）。
    pub fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::Control
                | Self::LeftControl
                | Self::RightControl
                | Self::Shift
                | Self::LeftShift
                | Self::RightShift
                | Self::Alt
                | Self::LeftAlt
                | Self::RightAlt
                | Self::LeftWindows
                | Self::RightWindows
        )
    }

    /// 单键和弦的 HID 键盘 usage（`None` = 该键没有标准键盘 usage）。
    ///
    /// 用途：设备级虚拟键盘（broker）需要具体 usage 来按下/释放语音快捷键
    /// （例如语音输入工具的单 Alt：0x00E2 / 0x00E6）。
    ///
    /// 这张表是客观映射（KeyCode → USB HID Keyboard/Keypad usage），
    /// 不表达"某个 usage 能否被第三方工具识别"。
    pub fn hid_usage(&self) -> Option<u16> {
        let usage = match self {
            // 修饰键（0xE0-0xE7）。无侧别的别名按左侧语义（SendInput 同）。
            KeyCode::Control | KeyCode::LeftControl => 0xE0,
            KeyCode::Shift | KeyCode::LeftShift => 0xE1,
            KeyCode::Alt | KeyCode::LeftAlt => 0xE2,
            KeyCode::LeftWindows => 0xE3,
            KeyCode::RightControl => 0xE4,
            KeyCode::RightShift => 0xE5,
            KeyCode::RightAlt => 0xE6,
            KeyCode::RightWindows => 0xE7,
            // 常用功能键。
            KeyCode::Backspace => 0x2A,
            KeyCode::Tab => 0x2B,
            KeyCode::Enter => 0x28,
            KeyCode::Escape => 0x29,
            KeyCode::Space => 0x2C,
            KeyCode::PageUp => 0x4B,
            KeyCode::PageDown => 0x4E,
            KeyCode::End => 0x4D,
            KeyCode::Home => 0x4A,
            KeyCode::Left => 0x50,
            KeyCode::Up => 0x52,
            KeyCode::Right => 0x4F,
            KeyCode::Down => 0x51,
            KeyCode::Insert => 0x49,
            KeyCode::Delete => 0x4C,
            // F1-F12（0x3A-0x45）。
            KeyCode::F1 => 0x3A,
            KeyCode::F2 => 0x3B,
            KeyCode::F3 => 0x3C,
            KeyCode::F4 => 0x3D,
            KeyCode::F5 => 0x3E,
            KeyCode::F6 => 0x3F,
            KeyCode::F7 => 0x40,
            KeyCode::F8 => 0x41,
            KeyCode::F9 => 0x42,
            KeyCode::F10 => 0x43,
            KeyCode::F11 => 0x44,
            KeyCode::F12 => 0x45,
            // 字母 A-Z（0x04-0x1D）。
            KeyCode::A => 0x04,
            KeyCode::B => 0x05,
            KeyCode::C => 0x06,
            KeyCode::D => 0x07,
            KeyCode::E => 0x08,
            KeyCode::F => 0x09,
            KeyCode::G => 0x0A,
            KeyCode::H => 0x0B,
            KeyCode::I => 0x0C,
            KeyCode::J => 0x0D,
            KeyCode::K => 0x0E,
            KeyCode::L => 0x0F,
            KeyCode::M => 0x10,
            KeyCode::N => 0x11,
            KeyCode::O => 0x12,
            KeyCode::P => 0x13,
            KeyCode::Q => 0x14,
            KeyCode::R => 0x15,
            KeyCode::S => 0x16,
            KeyCode::T => 0x17,
            KeyCode::U => 0x18,
            KeyCode::V => 0x19,
            KeyCode::W => 0x1A,
            KeyCode::X => 0x1B,
            KeyCode::Y => 0x1C,
            KeyCode::Z => 0x1D,
            // 数字 0-9（0x1E-0x27）。
            KeyCode::Digit0 => 0x27,
            KeyCode::Digit1 => 0x1E,
            KeyCode::Digit2 => 0x1F,
            KeyCode::Digit3 => 0x20,
            KeyCode::Digit4 => 0x21,
            KeyCode::Digit5 => 0x22,
            KeyCode::Digit6 => 0x23,
            KeyCode::Digit7 => 0x24,
            KeyCode::Digit8 => 0x25,
            KeyCode::Digit9 => 0x26,
            // 音量/媒体键走 Consumer 页（0x0C），不在 Keyboard/Keypad 页：
            // 报告槽是键盘页 usage，合成为 Consumer usage 语义不成立。
            _ => return None,
        };
        Some(usage)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyChord {
    pub keys: Vec<KeyCode>,
}

/// 更高结构版本写入、当前构建不认识的动作。
///
/// 只保留原始 JSON，不解释字段；界面显示为“来自更新版本、当前不可用”，
/// 保存时原样写回，升级到支持该动作的版本后继续生效。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedAction {
    pub action_type: String,
    pub raw_json: String,
}

impl UnsupportedAction {
    /// 日志用安全 token：动作类型来自配置文件，不能把控制字符原样写进日志。
    pub fn log_token(&self) -> String {
        self.action_type
            .chars()
            .filter(|value| value.is_ascii_alphanumeric() || *value == '_')
            .take(32)
            .collect()
    }
}

/// 未识别的 JSON 字段/值的原始文本；保存时原样写回，供更高版本继续使用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawJson(pub String);

impl Serialize for RawJson {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::Error as _;
        let value: serde_json::Value = serde_json::from_str(&self.0).map_err(S::Error::custom)?;
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RawJson {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self(value.to_string()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ButtonAction {
    #[default]
    Disabled,
    Shortcut {
        chord: KeyChord,
    },
    /// 打开/激活预设应用（Mac presetApplication 对齐；target = 预设 id）。
    OpenApp {
        target: String,
    },
    /// 聚焦当前前台应用的可编辑输入框（对标 mac `focusInput`）。
    ///
    /// 无参数：目标永远是「当前前台应用」；「打开应用后聚焦」由 `OpenApp` 的
    /// 聚焦档案（`ButtonMappings.focus_profiles`）承载。
    FocusInput,
    Scroll {
        direction: ScrollDirection,
        steps: u16,
    },
    MouseClick {
        kind: MouseClickKind,
    },
    MouseMove {
        direction: MoveDirection,
        distance: u16,
    },
    /// 执行组合动作（对齐 Mac 统一按键绑定的 `.macro(MacroReference)`）。
    ///
    /// `macro_id` 指向 `combined-actions.json` 里的稳定 ID；运行时解析
    /// **最新已保存版本**（Mac 语义：编辑组合动作后所有引用自动生效）。
    /// `macro_version` 只作审计/展示（保存时所指版本）。
    RunMacro {
        macro_id: String,
        macro_version: String,
    },
    /// 打开常用语面板（对标 macOS 的 `openCommonPhrases`）。
    ///
    /// 面板是**短时窗口**：方向键与 OK 在面板打开期间由面板即时认领（按下即插入，
    /// 不等手势判定），返回键关闭面板。未绑定该动作时不改变任何按键行为。
    OpenCommonPhrases,
    /// Windows 应用切换器（Alt+Tab）临时会话（对标 macOS `appSwitcher`）。
    ///
    /// 触发后保持 Alt 并打开系统切换器；方向键 / OK / 返回由
    /// [`crate::app_switcher::AppSwitcherSession`] 在按下沿即时认领。
    AppSwitcher,
    /// 切换 Windows 系统浅色/深色模式（对标 macOS `toggleDarkMode`）。
    /// 经后台串行队列执行，不阻塞按键引擎线程；一次性动作，不允许连发。
    ToggleDarkMode,
    /// 向上翻一页：优先滚当前 APP 学习过的滚动区域，没有档案时用 UIA 兜底。
    PageUp,
    /// 向下翻一页。
    PageDown,
    /// 滚到当前 APP 滚动区域的顶部（一次性跳转）。
    ScrollToTop,
    /// 滚到当前 APP 滚动区域的底部（一次性跳转）。
    ScrollToBottom,
    /// 更高结构版本的动作：当前版本不执行，但保存时必须原样保留。
    Unsupported(UnsupportedAction),
}

impl Serialize for ButtonAction {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::Error as _;
        use serde_json::{Map, Value};

        if let Self::Unsupported(raw) = self {
            let value: Value = serde_json::from_str(&raw.raw_json).map_err(S::Error::custom)?;
            return value.serialize(serializer);
        }
        let mut object = Map::new();
        let action_type = match self {
            Self::Disabled => "disabled",
            Self::Shortcut { .. } => "shortcut",
            Self::OpenApp { .. } => "open_app",
            Self::FocusInput => "focus_input",
            Self::Scroll { .. } => "scroll",
            Self::MouseClick { .. } => "mouse_click",
            Self::MouseMove { .. } => "mouse_move",
            Self::RunMacro { .. } => "run_macro",
            Self::OpenCommonPhrases => "open_common_phrases",
            Self::AppSwitcher => "app_switcher",
            Self::ToggleDarkMode => "toggle_dark_mode",
            Self::PageUp => "page_up",
            Self::PageDown => "page_down",
            Self::ScrollToTop => "scroll_to_top",
            Self::ScrollToBottom => "scroll_to_bottom",
            Self::Unsupported(_) => unreachable!("handled above"),
        };
        object.insert("type".to_owned(), Value::String(action_type.to_owned()));
        match self {
            Self::Shortcut { chord } => {
                object.insert(
                    "chord".to_owned(),
                    serde_json::to_value(chord).map_err(S::Error::custom)?,
                );
            }
            Self::OpenApp { target } => {
                object.insert("target".to_owned(), Value::String(target.clone()));
            }
            Self::Scroll { direction, steps } => {
                object.insert(
                    "direction".to_owned(),
                    serde_json::to_value(direction).map_err(S::Error::custom)?,
                );
                object.insert("steps".to_owned(), Value::from(*steps));
            }
            Self::MouseClick { kind } => {
                object.insert(
                    "kind".to_owned(),
                    serde_json::to_value(kind).map_err(S::Error::custom)?,
                );
            }
            Self::MouseMove {
                direction,
                distance,
            } => {
                object.insert(
                    "direction".to_owned(),
                    serde_json::to_value(direction).map_err(S::Error::custom)?,
                );
                object.insert("distance".to_owned(), Value::from(*distance));
            }
            Self::RunMacro {
                macro_id,
                macro_version,
            } => {
                object.insert("macroId".to_owned(), Value::String(macro_id.clone()));
                object.insert(
                    "macroVersion".to_owned(),
                    Value::String(macro_version.clone()),
                );
            }
            Self::Disabled
            | Self::FocusInput
            | Self::OpenCommonPhrases
            | Self::AppSwitcher
            | Self::ToggleDarkMode
            | Self::PageUp
            | Self::PageDown
            | Self::ScrollToTop
            | Self::ScrollToBottom
            | Self::Unsupported(_) => {}
        }
        Value::Object(object).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ButtonAction {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde_json::Value;

        let value = Value::deserialize(deserializer)?;
        let Some(action_type) = value.get("type").and_then(Value::as_str).map(str::to_owned) else {
            // 缺 type 的损坏值不拖垮整份配置：原样保留，只让这一格不可执行。
            return Ok(Self::Unsupported(UnsupportedAction {
                action_type: "unparsed".to_owned(),
                raw_json: value.to_string(),
            }));
        };
        let parsed = match action_type.as_str() {
            "disabled" => Ok(Self::Disabled),
            "shortcut" => {
                #[derive(Deserialize)]
                struct Fields {
                    chord: KeyChord,
                }
                serde_json::from_value::<Fields>(value.clone()).map(|fields| Self::Shortcut {
                    chord: fields.chord,
                })
            }
            "open_app" => {
                #[derive(Deserialize)]
                struct Fields {
                    target: String,
                }
                serde_json::from_value::<Fields>(value.clone()).map(|fields| Self::OpenApp {
                    target: fields.target,
                })
            }
            "focus_input" => Ok(Self::FocusInput),
            "scroll" => {
                #[derive(Deserialize)]
                struct Fields {
                    direction: ScrollDirection,
                    #[serde(default = "default_scroll_steps")]
                    steps: u16,
                }
                serde_json::from_value::<Fields>(value.clone()).map(|fields| Self::Scroll {
                    direction: fields.direction,
                    steps: fields.steps,
                })
            }
            "mouse_click" => {
                #[derive(Deserialize)]
                struct Fields {
                    kind: MouseClickKind,
                }
                serde_json::from_value::<Fields>(value.clone())
                    .map(|fields| Self::MouseClick { kind: fields.kind })
            }
            "mouse_move" => {
                #[derive(Deserialize)]
                struct Fields {
                    direction: MoveDirection,
                    distance: u16,
                }
                serde_json::from_value::<Fields>(value.clone()).map(|fields| Self::MouseMove {
                    direction: fields.direction,
                    distance: fields.distance,
                })
            }
            "run_macro" => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct Fields {
                    macro_id: String,
                    #[serde(default)]
                    macro_version: String,
                }
                serde_json::from_value::<Fields>(value.clone()).map(|fields| Self::RunMacro {
                    macro_id: fields.macro_id,
                    macro_version: fields.macro_version,
                })
            }
            "open_common_phrases" => Ok(Self::OpenCommonPhrases),
            "app_switcher" => Ok(Self::AppSwitcher),
            "toggle_dark_mode" => Ok(Self::ToggleDarkMode),
            "page_up" => Ok(Self::PageUp),
            "page_down" => Ok(Self::PageDown),
            "scroll_to_top" => Ok(Self::ScrollToTop),
            "scroll_to_bottom" => Ok(Self::ScrollToBottom),
            _ => {
                return Ok(Self::Unsupported(UnsupportedAction {
                    action_type,
                    raw_json: value.to_string(),
                }))
            }
        };
        // 已知类型但字段损坏（和弦键名未知、target 缺失等）：保留原文，
        // 只让这一格不可执行，其余按键/槽位照常加载（2026-12-04 用户反馈：
        // 一处问题导致整份按键配置被拒载）。
        Ok(parsed.unwrap_or_else(|_| {
            Self::Unsupported(UnsupportedAction {
                action_type,
                raw_json: value.to_string(),
            })
        }))
    }
}

impl ButtonAction {
    /// 「按住连续触发」是否适用于该动作：只允许可连续执行的动作。
    ///
    /// - 单键快捷键（删除/退格/方向/字母/媒体键等）可连续执行；
    /// - 组合键（含修饰键或 ≥2 键：Ctrl+C、Alt+Tab、Win+L）与单独修饰键不可；
    /// - 滚动、鼠标移动可连续；鼠标点击、打开应用、聚焦输入框不可。
    ///
    /// 界面侧镜像：`src/pages/ButtonsPage.vue` 的 `actionAllowsRepeat` 与
    /// `REPEAT_MODIFIER_KEYS`；两侧必须同步（界面放开引擎拒绝的组合会被
    /// `ButtonMappings::normalized` 在保存时整单拒绝）。
    pub fn allows_repeat(&self) -> bool {
        match self {
            Self::Disabled
            | Self::OpenApp { .. }
            | Self::FocusInput
            | Self::MouseClick { .. }
            // 组合动作、常用语面板与外观切换都不可连发（连发只会让系统外观来回闪烁）。
            | Self::RunMacro { .. }
            | Self::OpenCommonPhrases
            | Self::ToggleDarkMode
            | Self::ScrollToTop
            | Self::ScrollToBottom
            | Self::Unsupported(_) => false,
            // 应用切换器会话内每次触发只前进一项；按住连发即连续 Tab，
            // 与系统 Alt+Tab 的按住循环语义一致（对齐 Mac `appSwitcher`）。
            Self::AppSwitcher => true,
            Self::PageUp | Self::PageDown => true,
            Self::Scroll { .. } | Self::MouseMove { .. } => true,
            Self::Shortcut { chord } => {
                matches!(chord.keys.as_slice(), [key] if !key.is_modifier())
            }
        }
    }
}

pub fn default_scroll_steps() -> u16 {
    20
}

/// 鼠标滚轮格数与指针移动像素的统一上限（2026-10-22 用户定稿：两者都是
/// 1–100 的整数，默认 20；界面使用普通文本框，不再带数字框的上下加减按钮）。
pub const MAX_MOUSE_AMOUNT: u16 = 100;

pub fn validate_mouse_amount(value: u16, maximum: u16) -> Result<(), SendInputError> {
    if value == 0 || value > maximum {
        return Err(SendInputError::Backend(format!(
            "mouse amount must be within 1..={maximum}"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseClickKind {
    Left,
    Right,
    DoubleLeft,
    Middle,
}

impl MouseClickKind {
    pub fn event_count(self) -> usize {
        if self == Self::DoubleLeft {
            4
        } else {
            2
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
    Left,
    Right,
}

impl MoveDirection {
    pub fn offset(self, distance: u16) -> Result<(i32, i32), SendInputError> {
        validate_mouse_amount(distance, MAX_MOUSE_AMOUNT)?;
        let distance = i32::from(distance);
        Ok(match self {
            Self::Up => (0, -distance),
            Self::Down => (0, distance),
            Self::Left => (-distance, 0),
            Self::Right => (distance, 0),
        })
    }
}

pub fn send_click_with(
    kind: MouseClickKind,
    mut sender: impl FnMut(&[bool]) -> Result<usize, String>,
) -> Result<usize, SendInputError> {
    let edges = [false, true, false, true];
    let events = &edges[..kind.event_count()];
    let sent = sender(events).map_err(SendInputError::Backend)?;
    if sent == events.len() {
        return Ok(sent);
    }
    let cleanup = if sent < events.len() && sent % 2 == 1 {
        match sender(&[true]) {
            Ok(1) => "released",
            _ => "release_failed",
        }
    } else {
        "not_needed"
    };
    Err(SendInputError::Backend(format!(
        "mouse click submitted {sent}/{} events cleanup={cleanup}",
        events.len()
    )))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
}

impl ScrollDirection {
    pub fn wheel_delta(self) -> i32 {
        match self {
            Self::Up => 120,
            Self::Down => -120,
        }
    }
}

pub fn send_wheel_with(
    direction: ScrollDirection,
    steps: u16,
    mut sender: impl FnMut(i32) -> Result<usize, String>,
) -> Result<usize, SendInputError> {
    validate_mouse_amount(steps, MAX_MOUSE_AMOUNT)?;
    let sent =
        sender(direction.wheel_delta() * i32::from(steps)).map_err(SendInputError::Backend)?;
    if sent != 1 {
        return Err(SendInputError::Backend(format!(
            "mouse wheel submission returned {sent}/1 events"
        )));
    }
    Ok(sent)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonTrigger {
    Single,
    Double,
    Long,
}

/// 方向键按住：哪个槽位在一段持续按压里保持按下。
///
/// - `Single`：按下即按住单击动作，松开才释放；
/// - `Long`：按住达到长按阈值后保持长按动作，快速点按仍执行单击/双击。
///
/// 只允许左、右、音量+、音量− 四个按键；目标动作必须是单个左/右方向键组合。见
/// [`ButtonMappings::normalized`] 与 `button_mapping` 的按住运行时。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectionalHold {
    Single,
    Long,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonActions {
    pub single: ButtonAction,
    pub double: ButtonAction,
    pub long: ButtonAction,
    /// 「按住连续触发」指定的槽位（单击或长按；`None` = 关闭）。
    ///
    /// 每键至多一个槽位：互斥由界面与 [`ButtonMappings::normalized`] 强制。
    pub hold_repeat: Option<ButtonTrigger>,
    /// 方向键按住：哪个槽位在持续按压中保持按下；`None` = 关闭。
    ///
    /// 与 `hold_repeat` 互斥，只允许左、右、音量+、音量− 四个按键。见 [`DirectionalHold`]。
    pub directional_hold: Option<DirectionalHold>,
    /// OK 键：用遥控器移动过光标后的 5 秒内，按 OK 直接点击光标位置
    /// （本次按压不触发单击/双击/长按）。只对 OK 键生效，默认关。
    ///
    /// 产品逻辑见 `docs/product/button-behavior.md` §2；方案见
    /// `docs/plan/2026-10-06-ok-context-click.md`。
    pub ok_context_click: bool,
    /// 更高结构版本写入、当前构建不认识的按键级字段；保存时原样保留。
    pub extra: BTreeMap<String, RawJson>,
    /// 更高结构版本写在**已知动作内部**的未知字段（例如 `shortcut` 上新增的
    /// 可选字段）。键 = 触发方式；保存时合并回对应动作对象，绝不参与执行。
    pub action_extras: BTreeMap<ButtonTrigger, BTreeMap<String, RawJson>>,
}

impl Default for ButtonActions {
    fn default() -> Self {
        Self {
            single: ButtonAction::Disabled,
            double: ButtonAction::Disabled,
            long: ButtonAction::Disabled,
            hold_repeat: None,
            directional_hold: None,
            ok_context_click: false,
            extra: BTreeMap::new(),
            action_extras: BTreeMap::new(),
        }
    }
}

fn trigger_wire_name(trigger: ButtonTrigger) -> &'static str {
    match trigger {
        ButtonTrigger::Single => "single",
        ButtonTrigger::Double => "double",
        ButtonTrigger::Long => "long",
    }
}

/// 已知动作在 JSON 里由 [`ButtonAction`] 自己负责的字段；其余字段属于
/// 更高版本的扩展，必须进 `action_extras` 等保存时合并回去。
fn action_known_fields(action: &ButtonAction) -> &'static [&'static str] {
    match action {
        ButtonAction::Shortcut { .. } => &["type", "chord"],
        ButtonAction::OpenApp { .. } => &["type", "target"],
        ButtonAction::Scroll { .. } => &["type", "direction", "steps"],
        ButtonAction::MouseClick { .. } => &["type", "kind"],
        ButtonAction::MouseMove { .. } => &["type", "direction", "distance"],
        ButtonAction::RunMacro { .. } => &["type", "macroId", "macroVersion"],
        ButtonAction::Unsupported(_) => &["type"],
        ButtonAction::Disabled
        | ButtonAction::FocusInput
        | ButtonAction::OpenCommonPhrases
        | ButtonAction::AppSwitcher
        | ButtonAction::ToggleDarkMode
        | ButtonAction::PageUp
        | ButtonAction::PageDown
        | ButtonAction::ScrollToTop
        | ButtonAction::ScrollToBottom => &["type"],
    }
}

impl Serialize for ButtonActions {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::Error as _;
        use serde_json::{Map, Value};

        let mut object = Map::new();
        for (trigger, action) in [
            (ButtonTrigger::Single, &self.single),
            (ButtonTrigger::Double, &self.double),
            (ButtonTrigger::Long, &self.long),
        ] {
            let mut value = serde_json::to_value(action).map_err(S::Error::custom)?;
            if !matches!(action, ButtonAction::Unsupported(_)) {
                if let Some(extras) = self.action_extras.get(&trigger) {
                    if let Value::Object(fields) = &mut value {
                        for (key, raw) in extras {
                            let parsed =
                                serde_json::from_str::<Value>(&raw.0).map_err(S::Error::custom)?;
                            fields.insert(key.clone(), parsed);
                        }
                    }
                }
            }
            object.insert(trigger_wire_name(trigger).to_owned(), value);
        }
        if let Some(hold_repeat) = self.hold_repeat {
            object.insert(
                "holdRepeat".to_owned(),
                serde_json::to_value(hold_repeat).map_err(S::Error::custom)?,
            );
        }
        if let Some(directional_hold) = self.directional_hold {
            object.insert(
                "directionalHold".to_owned(),
                serde_json::to_value(directional_hold).map_err(S::Error::custom)?,
            );
        }
        if self.ok_context_click {
            object.insert("okContextClick".to_owned(), Value::Bool(true));
        }
        for (key, raw) in &self.extra {
            // 已知开关已有有效值时（例如用户刚设置成功），当前选择优先；
            // 只有在没有有效值时才把保留的原始值（更高版本的未知取值）
            // 写回，避免保存前合并磁盘 extras 时把有效值覆盖成无效原文。
            if object.contains_key(key) {
                continue;
            }
            let parsed = serde_json::from_str::<Value>(&raw.0).map_err(S::Error::custom)?;
            object.insert(key.clone(), parsed);
        }
        Value::Object(object).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ButtonActions {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde_json::Value;

        let value = Value::deserialize(deserializer)?;
        let Some(object) = value.as_object() else {
            // 兼容旧版单动作文件：整个值就是一个 ButtonAction（现在不再失败，
            // 损坏值会变成不可执行的 Unsupported 并原样写回）。非对象没有
            // 可提取的未知字段。
            let single =
                serde_json::from_value::<ButtonAction>(value).unwrap_or(ButtonAction::Disabled);
            return Ok(Self {
                single,
                ..Self::default()
            });
        };
        let is_cell = ["single", "double", "long"]
            .iter()
            .any(|key| object.contains_key(*key));
        if !is_cell {
            // 兼容旧版单动作文件：整个值就是一个 ButtonAction。更高版本
            // 若仍沿用这个形状并新增字段，也要把未知字段留下来。
            let single = serde_json::from_value::<ButtonAction>(value.clone())
                .unwrap_or(ButtonAction::Disabled);
            let mut action_extras = BTreeMap::new();
            if !matches!(single, ButtonAction::Unsupported(_)) {
                let known = action_known_fields(&single);
                let extras: BTreeMap<String, RawJson> = object
                    .iter()
                    .filter(|(key, _)| !known.contains(&key.as_str()))
                    .map(|(key, value)| (key.clone(), RawJson(value.to_string())))
                    .collect();
                if !extras.is_empty() {
                    action_extras.insert(ButtonTrigger::Single, extras);
                }
            }
            return Ok(Self {
                single,
                action_extras,
                ..Self::default()
            });
        }

        let mut action_extras = BTreeMap::new();
        let mut parse_action = |trigger: ButtonTrigger, field: &str| -> ButtonAction {
            // 缺失/显式 null 的槽位按「未设置」：兼容其它工具写出的最小形状，
            // 不能因为一个槽位缺失拒绝整份配置。
            let Some(raw) = object.get(field) else {
                return ButtonAction::Disabled;
            };
            if raw.is_null() {
                return ButtonAction::Disabled;
            }
            let raw = raw.clone();
            let action = serde_json::from_value::<ButtonAction>(raw.clone()).unwrap_or_else(|_| {
                ButtonAction::Unsupported(UnsupportedAction {
                    action_type: "unparsed".to_owned(),
                    raw_json: raw.to_string(),
                })
            });
            if !matches!(action, ButtonAction::Unsupported(_)) {
                if let Some(fields) = raw.as_object() {
                    let known = action_known_fields(&action);
                    let extras: BTreeMap<String, RawJson> = fields
                        .iter()
                        .filter(|(key, _)| !known.contains(&key.as_str()))
                        .map(|(key, value)| (key.clone(), RawJson(value.to_string())))
                        .collect();
                    if !extras.is_empty() {
                        action_extras.insert(trigger, extras);
                    }
                }
            }
            action
        };
        let single = parse_action(ButtonTrigger::Single, "single");
        let double = parse_action(ButtonTrigger::Double, "double");
        let long = parse_action(ButtonTrigger::Long, "long");
        // 开关字段同样逐项宽容：非法值不再拒绝整格，原样留在 extra 供更高
        // 版本继续使用（保存时写回），当前版本按关闭处理。
        let mut extra: BTreeMap<String, RawJson> = BTreeMap::new();
        let hold_repeat = match object.get("holdRepeat") {
            None | Some(Value::Null) => None,
            Some(value) => match serde_json::from_value::<ButtonTrigger>(value.clone()) {
                Ok(trigger) => Some(trigger),
                Err(_) => {
                    extra.insert("holdRepeat".to_owned(), RawJson(value.to_string()));
                    None
                }
            },
        };
        let directional_hold = match object.get("directionalHold") {
            None | Some(Value::Null) => None,
            Some(value) => match serde_json::from_value::<DirectionalHold>(value.clone()) {
                Ok(hold) => Some(hold),
                Err(_) => {
                    extra.insert("directionalHold".to_owned(), RawJson(value.to_string()));
                    None
                }
            },
        };
        let ok_context_click = match object.get("okContextClick") {
            None | Some(Value::Null) => false,
            Some(value) => match serde_json::from_value::<bool>(value.clone()) {
                Ok(enabled) => enabled,
                Err(_) => {
                    extra.insert("okContextClick".to_owned(), RawJson(value.to_string()));
                    false
                }
            },
        };
        for (key, value) in object {
            if matches!(
                key.as_str(),
                "single" | "double" | "long" | "holdRepeat" | "directionalHold" | "okContextClick"
            ) {
                continue;
            }
            extra.insert(key.clone(), RawJson(value.to_string()));
        }
        Ok(Self {
            single,
            double,
            long,
            hold_repeat,
            directional_hold,
            ok_context_click,
            extra,
            action_extras,
        })
    }
}

impl ButtonActions {
    pub fn trigger(&self, trigger: ButtonTrigger) -> &ButtonAction {
        match trigger {
            ButtonTrigger::Single => &self.single,
            ButtonTrigger::Double => &self.double,
            ButtonTrigger::Long => &self.long,
        }
    }

    /// 任一触发方式配置了动作：key_gate 以此决定是否吞掉该按键的原始键入。
    pub fn any_configured(&self) -> bool {
        self.single != ButtonAction::Disabled
            || self.double != ButtonAction::Disabled
            || self.long != ButtonAction::Disabled
    }
}

/// 普通按键手势识别时间（毫秒），随按键映射文档一起保存。
///
/// 默认值 = 本功能之前硬编码的行为：双击判定 300ms、长按 550ms、按住连续
/// 触发起始 350ms。界面只允许 50ms 步长；加载与保存前 [`Self::normalized`]
/// 把越界/非步长的值钳到合法范围（先钳范围，再四舍五入到最近的 50ms），
/// 而不是拒绝整份映射。非数值/非对象回落默认值，数值越界先钳到范围。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ButtonGestureTiming {
    /// 双击判定窗口（第二击按下沿之间的最大间隔）。
    pub double_click_ms: u32,
    /// 长按阈值（按住多久触发长按）。
    pub long_press_ms: u32,
    /// 按住连续触发的起始延迟。
    pub repeat_start_ms: u32,
}

impl ButtonGestureTiming {
    /// 历史硬编码行为，即界面「恢复默认」的目标值。
    pub const DEFAULT: Self = Self {
        double_click_ms: 300,
        long_press_ms: 550,
        repeat_start_ms: 350,
    };

    /// 界面滑块步长。
    pub const STEP_MS: u32 = 50;

    pub const DOUBLE_CLICK_MS_MIN: u32 = 50;
    pub const DOUBLE_CLICK_MS_MAX: u32 = 500;
    pub const LONG_PRESS_MS_MIN: u32 = 300;
    pub const LONG_PRESS_MS_MAX: u32 = 1000;
    pub const REPEAT_START_MS_MIN: u32 = 50;
    pub const REPEAT_START_MS_MAX: u32 = 2000;

    /// 是否为默认值（序列化时与默认值相等的整段省略）。
    pub fn is_default(&self) -> bool {
        *self == Self::DEFAULT
    }

    /// 归一化：先钳到允许范围，再四舍五入到最近的 50ms。
    ///
    /// 范围端点都是 50 的整数倍，因此取整后不会越界；仍再钳一次兜底。
    pub fn normalized(self) -> Self {
        Self {
            double_click_ms: normalize_timing_ms(
                self.double_click_ms,
                Self::DOUBLE_CLICK_MS_MIN,
                Self::DOUBLE_CLICK_MS_MAX,
            ),
            long_press_ms: normalize_timing_ms(
                self.long_press_ms,
                Self::LONG_PRESS_MS_MIN,
                Self::LONG_PRESS_MS_MAX,
            ),
            repeat_start_ms: normalize_timing_ms(
                self.repeat_start_ms,
                Self::REPEAT_START_MS_MIN,
                Self::REPEAT_START_MS_MAX,
            ),
        }
    }

    /// 已处于合法范围与步长（供测试与界面读回校验）。
    pub fn is_normalized(&self) -> bool {
        self.normalized() == *self
    }

    pub fn double_click_window(&self) -> Duration {
        Duration::from_millis(u64::from(self.double_click_ms))
    }

    pub fn long_press_threshold(&self) -> Duration {
        Duration::from_millis(u64::from(self.long_press_ms))
    }

    pub fn repeat_start_delay(&self) -> Duration {
        Duration::from_millis(u64::from(self.repeat_start_ms))
    }

    /// 宽容解析：单个字段类型不对只回落到该字段默认值，不影响整份映射加载。
    fn from_json_lenient(value: serde_json::Value) -> Self {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            double_click_ms: Option<serde_json::Value>,
            long_press_ms: Option<serde_json::Value>,
            repeat_start_ms: Option<serde_json::Value>,
        }
        let Ok(wire) = serde_json::from_value::<Wire>(value) else {
            return Self::DEFAULT;
        };
        let default = Self::DEFAULT;
        Self {
            double_click_ms: timing_ms_or(wire.double_click_ms, default.double_click_ms),
            long_press_ms: timing_ms_or(wire.long_press_ms, default.long_press_ms),
            repeat_start_ms: timing_ms_or(wire.repeat_start_ms, default.repeat_start_ms),
        }
        .normalized()
    }
}

impl Default for ButtonGestureTiming {
    fn default() -> Self {
        Self::DEFAULT
    }
}

fn timing_ms_or(value: Option<serde_json::Value>, fallback: u32) -> u32 {
    value
        .as_ref()
        .and_then(serde_json::Value::as_f64)
        .filter(|value| value.is_finite())
        .map(|value| value.round().clamp(0.0, f64::from(u32::MAX)) as u32)
        .unwrap_or(fallback)
}

fn normalize_timing_ms(value: u32, min: u32, max: u32) -> u32 {
    let clamped = value.clamp(min, max);
    let step = ButtonGestureTiming::STEP_MS;
    let rounded = min + ((clamped - min + step / 2) / step) * step;
    rounded.clamp(min, max)
}

/// 按键映射配置结构版本：
/// 0 = 本功能之前的旧文件（加载时按旧行为迁移），
/// 1 = 含显式「按住连续触发」（`holdRepeat`），
/// 2 = 新增组合动作绑定（`runMacro`；尚未包含前向兼容读取的旧版本应用读到
///     此动作类型会整体拒载，靠版本护栏备份原文件，不静默丢配置）。
/// 3 = 预设应用的聚焦档案改为可覆盖默认值：旧版本留下的预设「自动选择 / 只打开」
///     档案在加载时清除，让 Chrome / 网易云先落到产品默认聚焦方式；用户学习过的
///     输入框、点击位置和显式快捷键保留。
/// 4 = 新增「切换应用」（`app_switcher`，Alt+Tab 会话）。尚未包含前向兼容读取的
///     旧版本读到该动作类型会整体拒载，靠版本护栏备份原文件（同 2 的约定）。
/// 5 = 新增 APP 级滚动区域档案（`scrollRegions`）与翻页/到两端动作。尚未包含
///     前向兼容读取的旧版本读到新动作类型会整体拒载，靠版本护栏备份原文件。
/// 6 = 新增方向键按住（`directionalHold`，支持左/右/音量±）。旧版本读到该字段会忽略，
///     回写时丢失；因此按约定递增版本，让旧构建保存前先备份原文件。
/// 7 = 新增按键手势时间：旧版单值 `gestureTiming` 与按型号分桶
///     `gestureTimingsByModel`。旧版本会忽略这两个字段并在保存时丢掉。
/// 8 = 新增逐按键「自定义按键」集合（`replace`）；同时取消界面上的映射总开关
///     （`enabled` 恒 true）。旧版本读到该字段会忽略并在保存时丢掉。
/// 9 = 新增系统动作「切换深色模式」（`toggle_dark_mode`）。尚未包含该动作的
///     旧版本读到它会整体拒载，靠版本护栏备份原文件（同 2 的约定）。
///
/// **任何新增持久化字段都必须递增本版本号**：更旧的构建读取同版本文件时会忽略
/// 未知字段，并在下次保存时把它们丢掉（与 2026-10-25 统计字段丢失同类；
/// 2026-11-11 评审）。自 2026-11-11 起，包含前向兼容读取的构建会把未知动作
/// 保留为 `Unsupported`（不执行、不丢弃），并对未知顶层/每格字段做 round-trip；
/// 但已发布的旧构建无法追溯获得该能力，所以仍不能只在需要迁移行为时才升版本。
pub const BUTTON_MAPPINGS_SCHEMA_VERSION: u32 = 9;

/// 有原生按键效果、界面上会出现逐键「自定义按键」开关的按键（2026-12-07）。
///
/// 顺序固定（UI 落盘与迁移共用）；返回/电源/音量± 没有原生效果，不在此列。
pub const REPLACE_CAPABLE_BUTTONS: [RemoteButton; 8] = [
    RemoteButton::Up,
    RemoteButton::Down,
    RemoteButton::Left,
    RemoteButton::Right,
    RemoteButton::Ok,
    RemoteButton::Home,
    RemoteButton::Menu,
    RemoteButton::Tv,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonMappings {
    /// 配置结构版本：缺省 0（旧文件）；程序内 `Default` 与
    /// `normalized()` 输出一律为当前版本。
    pub schema_version: u32,
    /// 自定义按键功能总开关（UI 的"启用自定义按键功能"）。2026-12-07 起界面
    /// 不再提供入口（总开关取消），加载迁移后恒为 true；字段保留以兼容旧文件。
    pub enabled: bool,
    /// 逐按键「自定义按键」开关（2026-12-07）：打开 = 帮助程序在报告层清掉
    /// 这个键，只执行映射动作，不再触发遥控器原本的按键效果；缺省/关闭 =
    /// additive（映射动作与原生效果同时发生）。
    ///
    /// 只对真正拥有原生按键效果的按键有意义（见 [`REPLACE_CAPABLE_BUTTONS`]）；
    /// 返回/电源/音量± 没有原生效果，即使写入也观察不到差异。旧版全局
    /// 「全按键支持」开启的用户在加载迁移时把 8 个可见键搬进本集合，行为不变
    /// （其余键的边沿本来就走设备过滤的 Raw Input，不需要清键）。
    /// 序列化为稳定按键名数组，空集整段省略（旧文件形状不变）。
    pub replace: BTreeSet<RemoteButton>,
    pub actions: BTreeMap<RemoteButton, ButtonActions>,
    pub applications: Vec<crate::app_launcher::CustomAppPick>,
    /// 聚焦档案：键 = `OpenApp` 的 target（预设 id 或自定义应用路径）。
    ///
    /// 与 `applications` 解耦：预置应用（如微信）也要能记录输入框，而且仓库扫描/
    /// 去重/删库都不应该影响已记录的档案。
    pub focus_profiles: BTreeMap<String, crate::focus::AppFocusProfile>,
    /// 滚动区域档案：键与 `focus_profiles` 相同（预设 id 或应用路径）。
    ///
    /// 只保存 UIA 结构特征，不保存控件名称、窗口标题或内容文本。
    pub scroll_regions: BTreeMap<String, crate::scroll_region::ScrollRegionTarget>,
    /// 普通按键手势识别时间；缺省 = 历史常量（300/550/350ms）。
    ///
    /// 与默认值相等时整段省略，保持旧文件形状不变。这是**旧版单值**字段：
    /// 仅在没有对应型号分桶时作为回落（见 [`Self::gesture_timing_for`]）。
    pub gesture_timing: ButtonGestureTiming,
    /// 按遥控器型号分桶的手势时间；键 = [`RemoteModel`] 的 serde token
    /// （`rc001` / `rc003`）。空表时整段省略，并回落到旧字段 `gestureTiming`。
    pub gesture_timings_by_model: BTreeMap<String, ButtonGestureTiming>,
    /// 更高结构版本写入、当前构建不认识的顶层字段；保存时原样保留。
    pub extra: BTreeMap<String, RawJson>,
    /// 未知按键名（更高版本新增的按键）对应的原始配置。
    ///
    /// 当前版本不执行，但**绝不丢弃**：序列化时合并回 `actions` 写盘，
    /// 升级到认识该按键的版本后继续生效。一个未知按键不再导致整份配置拒载。
    pub unparsed_actions: BTreeMap<String, RawJson>,
}

/// `RemoteButton` 在 JSON 里的稳定键名（与 serde snake_case 表示一致）。
fn button_wire_name(button: RemoteButton) -> &'static str {
    match button {
        RemoteButton::Back => "back",
        RemoteButton::Ok => "ok",
        RemoteButton::Tv => "tv",
        RemoteButton::Home => "home",
        RemoteButton::Right => "right",
        RemoteButton::Left => "left",
        RemoteButton::Down => "down",
        RemoteButton::Up => "up",
        RemoteButton::Menu => "menu",
        RemoteButton::Power => "power",
        RemoteButton::VolumeMute => "volume_mute",
        RemoteButton::VolumeUp => "volume_up",
        RemoteButton::VolumeDown => "volume_down",
        RemoteButton::Youtube => "youtube",
        RemoteButton::Netflix => "netflix",
        RemoteButton::Input => "input",
    }
}

/// `actions` 对象的序列化视图：已知按键按枚举顺序 + 未知键原样追加。
struct ActionEntries<'a> {
    actions: &'a BTreeMap<RemoteButton, ButtonActions>,
    unparsed: &'a BTreeMap<String, RawJson>,
}

impl Serialize for ActionEntries<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::{Error as _, SerializeMap};
        let mut map = serializer.serialize_map(Some(self.actions.len() + self.unparsed.len()))?;
        let mut known_names = std::collections::BTreeSet::new();
        for (button, actions) in self.actions {
            let name = button_wire_name(*button);
            known_names.insert(name);
            map.serialize_entry(name, actions)?;
        }
        for (name, raw) in self.unparsed {
            if known_names.contains(name.as_str()) {
                continue;
            }
            map.serialize_entry(name, raw).map_err(S::Error::custom)?;
        }
        map.end()
    }
}

impl Serialize for ButtonMappings {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;

        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("schemaVersion", &self.schema_version)?;
        map.serialize_entry("enabled", &self.enabled)?;
        if !self.replace.is_empty() {
            let names: Vec<&'static str> = self
                .replace
                .iter()
                .map(|button| button_wire_name(*button))
                .collect();
            map.serialize_entry("replace", &names)?;
        }
        map.serialize_entry(
            "actions",
            &ActionEntries {
                actions: &self.actions,
                unparsed: &self.unparsed_actions,
            },
        )?;
        if !self.applications.is_empty() {
            map.serialize_entry("applications", &self.applications)?;
        }
        if !self.focus_profiles.is_empty() {
            map.serialize_entry("focusProfiles", &self.focus_profiles)?;
        }
        if !self.scroll_regions.is_empty() {
            map.serialize_entry("scrollRegions", &self.scroll_regions)?;
        }
        if !self.gesture_timing.is_default() {
            map.serialize_entry("gestureTiming", &self.gesture_timing)?;
        }
        if !self.gesture_timings_by_model.is_empty() {
            map.serialize_entry("gestureTimingsByModel", &self.gesture_timings_by_model)?;
        }
        for (key, raw) in &self.extra {
            map.serialize_entry(key, raw)?;
        }
        map.end()
    }
}

fn default_enabled() -> bool {
    true
}

/// 删除前的引用清单（按键绑定 + 嵌套引用）。
///
/// 与执行期语义一致：按键绑定按 `macro_id` 匹配（编辑组合动作后所有引用自动生效），
/// 嵌套引用看步骤参数 `nested_macro_id`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroReferenceReport {
    /// 引用该动作的按键（按键与触发方式是稳定 token，由前端本地化）。
    pub buttons: Vec<MacroButtonReference>,
    /// 嵌套引用它的其它组合动作名称。
    pub nested_in: Vec<String>,
}

/// 单个按键引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroButtonReference {
    pub button: String,
    pub trigger: String,
}

/// 收集引用（纯函数，便于单测）。
pub fn collect_macro_references(
    macro_id: &str,
    definitions: &[sayall_core::MacroDefinition],
    mappings: &ButtonMappings,
) -> MacroReferenceReport {
    let mut buttons = Vec::new();
    for (button, actions) in &mappings.actions {
        for (trigger, action) in [
            (ButtonTrigger::Single, &actions.single),
            (ButtonTrigger::Double, &actions.double),
            (ButtonTrigger::Long, &actions.long),
        ] {
            if let ButtonAction::RunMacro {
                macro_id: referenced,
                ..
            } = action
            {
                if referenced == macro_id {
                    buttons.push(MacroButtonReference {
                        button: format!("{button:?}").to_lowercase(),
                        trigger: format!("{trigger:?}").to_lowercase(),
                    });
                }
            }
        }
    }

    let mut nested_in: Vec<String> = Vec::new();
    for definition in sayall_core::macros::latest_definitions(definitions) {
        if definition.macro_id == macro_id {
            continue;
        }
        let references = definition.steps.iter().any(|step| {
            step.action == sayall_core::MacroAction::RunMacro
                && step.parameters.nested_macro_id.as_deref() == Some(macro_id)
        });
        if references {
            nested_in.push(definition.name);
        }
    }

    MacroReferenceReport { buttons, nested_in }
}

/// 删除联动：把引用该动作的按键槽位改成「未设置」（Disabled）。
///
/// 返回被改写的槽位数（供日志）。嵌套引用**不改写**：其它组合动作的步骤保留，
/// 执行期按 `missing_dependency` 报「本机不可用」，与 Mac 语义一致；界面在删除前
/// 已把名称列出来提示。
pub fn clear_macro_references(mappings: &mut ButtonMappings, macro_id: &str) -> usize {
    let mut cleared = 0;
    for actions in mappings.actions.values_mut() {
        let mut cleared_triggers = Vec::new();
        for (trigger, action) in [
            (ButtonTrigger::Single, &mut actions.single),
            (ButtonTrigger::Double, &mut actions.double),
            (ButtonTrigger::Long, &mut actions.long),
        ] {
            let matches = matches!(
                action,
                ButtonAction::RunMacro {
                    macro_id: referenced,
                    ..
                } if referenced == macro_id
            );
            if matches {
                *action = ButtonAction::Disabled;
                cleared_triggers.push(trigger);
                cleared += 1;
            }
        }
        // 动作已被替换，旧的更高版本动作字段不能再合并到新动作上。
        for trigger in cleared_triggers {
            actions.action_extras.remove(&trigger);
        }
        // 「按住连续触发」指向的槽位若被清空，连同一并关掉（否则留下指向空槽的开关）。
        if let Some(trigger) = actions.hold_repeat {
            let slot_is_empty = match trigger {
                ButtonTrigger::Single => actions.single == ButtonAction::Disabled,
                ButtonTrigger::Double => actions.double == ButtonAction::Disabled,
                ButtonTrigger::Long => actions.long == ButtonAction::Disabled,
            };
            if slot_is_empty {
                actions.hold_repeat = None;
            }
        }
        if let Some(hold) = actions.directional_hold {
            let slot_is_empty = match hold {
                DirectionalHold::Single => actions.single == ButtonAction::Disabled,
                DirectionalHold::Long => actions.long == ButtonAction::Disabled,
            };
            if slot_is_empty {
                actions.directional_hold = None;
            }
        }
    }
    cleared
}

/// 加载期修复计数（只含计数；供结构化日志定位"哪类问题被宽容处理"）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MappingLoadRepairs {
    /// 非法和弦 / 非法组合动作引用 → 保留为不可执行的 `Unsupported`。
    pub invalid_actions: usize,
    /// 滚轮格数 / 指针移动距离越界 → 钳到 1..=100。
    pub clamped_mouse_amounts: usize,
    /// 非法的按住连续触发配置 → 关闭该开关，动作保留。
    pub cleared_hold_repeat: usize,
    /// 非法的方向键按住配置 → 关闭该开关，动作保留。
    pub cleared_directional_hold: usize,
    /// 无效的应用库条目 → 丢弃（其余条目保留）。
    pub dropped_applications: usize,
}

impl MappingLoadRepairs {
    pub fn total(&self) -> usize {
        self.invalid_actions
            + self.clamped_mouse_amounts
            + self.cleared_hold_repeat
            + self.cleared_directional_hold
            + self.dropped_applications
    }
}

/// 把当前构建判为无效的动作转成不可执行但可原样写回的形态。
fn unsupported_from_action(action: &ButtonAction) -> ButtonAction {
    let value = serde_json::to_value(action).unwrap_or(serde_json::Value::Null);
    ButtonAction::Unsupported(UnsupportedAction {
        action_type: value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unparsed")
            .to_owned(),
        raw_json: value.to_string(),
    })
}

impl Default for ButtonMappings {
    fn default() -> Self {
        Self {
            schema_version: BUTTON_MAPPINGS_SCHEMA_VERSION,
            enabled: true,
            replace: BTreeSet::new(),
            actions: BTreeMap::new(),
            applications: Vec::new(),
            focus_profiles: BTreeMap::new(),
            scroll_regions: BTreeMap::new(),
            gesture_timing: ButtonGestureTiming::DEFAULT,
            gesture_timings_by_model: BTreeMap::new(),
            extra: BTreeMap::new(),
            unparsed_actions: BTreeMap::new(),
        }
    }
}

/// 逐条容错加载的计数（只含计数，不涉及用户数据；供结构化日志）。
fn note_lenient_mapping_drop(field: &str, count: usize, disposition: &str) {
    #[cfg(windows)]
    if count > 0 {
        crate::ble::gatt_note(format!(
            "button_mappings action=lenient_load field={field} count={count} disposition={disposition}"
        ));
    }
    #[cfg(not(windows))]
    let _ = (field, count, disposition);
}

impl<'de> serde::Deserialize<'de> for ButtonMappings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde_json::Value;

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            /// 版本/开关也按原始 JSON 收下：单个字段类型不对只回落默认，
            /// 不能让整份按键配置拒载。
            #[serde(default)]
            schema_version: Value,
            #[serde(default)]
            enabled: Value,
            /// 逐按键「自定义按键」集合：按键名数组；未知名字逐条丢弃（不拒载）。
            #[serde(default)]
            replace: Value,
            /// 按键格逐键解析：未知按键名（更高版本新增）原样保留，
            /// 不再使整份 `actions` 解析失败。
            #[serde(default)]
            actions: Value,
            /// 应用库/档案逐条解析，坏条只丢弃它自己。
            #[serde(default)]
            applications: Value,
            #[serde(default)]
            focus_profiles: Value,
            #[serde(default)]
            scroll_regions: Value,
            /// 手势时间按原始 JSON 收下再宽容解析：任何字段类型不对都只回落
            /// 该字段默认值，不能让整份映射加载失败。
            #[serde(default)]
            gesture_timing: Option<serde_json::Value>,
            /// 型号分桶：同样按原始 JSON 收下，每个桶单独宽容解析；坏桶只回落
            /// 默认值，不能让整份映射加载失败。
            #[serde(default)]
            gesture_timings_by_model: BTreeMap<String, serde_json::Value>,
            #[serde(flatten)]
            extra: BTreeMap<String, serde_json::Value>,
        }
        let wire = Wire::deserialize(deserializer)?;

        let mut actions = BTreeMap::new();
        let mut unparsed_actions = BTreeMap::new();
        if let Some(cells) = wire.actions.as_object() {
            for (name, cell) in cells {
                match serde_json::from_value::<RemoteButton>(Value::String(name.clone())) {
                    Ok(button) => {
                        let parsed = serde_json::from_value::<ButtonActions>(cell.clone())
                            .unwrap_or_default();
                        actions.insert(button, parsed);
                    }
                    Err(_) => {
                        unparsed_actions.insert(name.clone(), RawJson(cell.to_string()));
                    }
                }
            }
            note_lenient_mapping_drop("actions", unparsed_actions.len(), "kept_unparsed");
        }

        let mut replace = BTreeSet::new();
        if let Some(entries) = wire.replace.as_array() {
            let mut dropped = 0;
            for entry in entries {
                match entry.as_str().and_then(|name| {
                    serde_json::from_value::<RemoteButton>(Value::String(name.to_owned())).ok()
                }) {
                    Some(button) => {
                        replace.insert(button);
                    }
                    None => dropped += 1,
                }
            }
            note_lenient_mapping_drop("replace", dropped, "dropped_unknown");
        }

        let mut applications = Vec::new();
        if let Some(entries) = wire.applications.as_array() {
            let mut dropped = 0;
            for entry in entries {
                match serde_json::from_value::<crate::app_launcher::CustomAppPick>(entry.clone()) {
                    Ok(app) => applications.push(app),
                    Err(_) => dropped += 1,
                }
            }
            note_lenient_mapping_drop("applications", dropped, "dropped_invalid");
        }

        let mut focus_profiles = BTreeMap::new();
        if let Some(entries) = wire.focus_profiles.as_object() {
            let mut dropped = 0;
            for (target, profile) in entries {
                match serde_json::from_value::<crate::focus::AppFocusProfile>(profile.clone()) {
                    Ok(profile) => {
                        focus_profiles.insert(target.clone(), profile);
                    }
                    Err(_) => dropped += 1,
                }
            }
            note_lenient_mapping_drop("focus_profiles", dropped, "dropped_invalid");
        }

        let mut scroll_regions = BTreeMap::new();
        if let Some(entries) = wire.scroll_regions.as_object() {
            let mut dropped = 0;
            for (target, region) in entries {
                match serde_json::from_value::<crate::scroll_region::ScrollRegionTarget>(
                    region.clone(),
                ) {
                    Ok(region) => {
                        scroll_regions.insert(target.clone(), region);
                    }
                    Err(_) => dropped += 1,
                }
            }
            note_lenient_mapping_drop("scroll_regions", dropped, "dropped_invalid");
        }

        Ok(Self {
            schema_version: wire
                .schema_version
                .as_u64()
                .map(|version| version.min(u64::from(u32::MAX)) as u32)
                .unwrap_or(0),
            enabled: wire.enabled.as_bool().unwrap_or_else(default_enabled),
            replace,
            actions,
            applications,
            focus_profiles,
            scroll_regions,
            gesture_timing: wire
                .gesture_timing
                .map(ButtonGestureTiming::from_json_lenient)
                .unwrap_or(ButtonGestureTiming::DEFAULT),
            gesture_timings_by_model: wire
                .gesture_timings_by_model
                .into_iter()
                .map(|(model, timing)| (model, ButtonGestureTiming::from_json_lenient(timing)))
                .collect(),
            extra: wire
                .extra
                .into_iter()
                .map(|(key, value)| (key, RawJson(value.to_string())))
                .collect(),
            unparsed_actions,
        })
    }
}

impl ButtonMappings {
    /// 当前型号生效的手势时间。
    ///
    /// 优先级：型号分桶（`gestureTimingsByModel[<model token>]`）→ 旧版单值
    /// `gestureTiming`（仅当还没有任何分桶时）→ 历史默认值。桶与单值都在这里归一化，
    /// 读取方无需再处理越界/非步长数据。
    pub fn gesture_timing_for(&self, model: RemoteModel) -> ButtonGestureTiming {
        if let Some(timing) = self.gesture_timings_by_model.get(model.token()) {
            return timing.normalized();
        }
        if !self.gesture_timings_by_model.is_empty() {
            return ButtonGestureTiming::DEFAULT;
        }
        let legacy = self.gesture_timing.normalized();
        if legacy.is_default() {
            ButtonGestureTiming::DEFAULT
        } else {
            legacy
        }
    }

    /// 键位方案的私有页可能仍把预设写成一次性 Alt+Tab；覆盖层加载时把它升级为
    /// `app_switcher` 会话动作。基础映射不调用本方法，旧的一次性 Alt+Tab 绑定
    /// 继续按字面快捷键执行。
    pub fn promote_app_switcher_shortcuts(mut self) -> Self {
        for actions in self.actions.values_mut() {
            let mut promoted = Vec::new();
            for (trigger, action) in [
                (ButtonTrigger::Single, &mut actions.single),
                (ButtonTrigger::Double, &mut actions.double),
                (ButtonTrigger::Long, &mut actions.long),
            ] {
                if let ButtonAction::Shortcut { chord } = action {
                    if chord.is_alt_tab() {
                        *action = ButtonAction::AppSwitcher;
                        promoted.push(trigger);
                    }
                }
            }
            for trigger in promoted {
                actions.action_extras.remove(&trigger);
                let promoted_slot = match trigger {
                    ButtonTrigger::Single => Some(DirectionalHold::Single),
                    ButtonTrigger::Long => Some(DirectionalHold::Long),
                    ButtonTrigger::Double => None,
                };
                if promoted_slot.is_some() && actions.directional_hold == promoted_slot {
                    actions.directional_hold = None;
                }
            }
        }
        self
    }

    /// 旧文件（结构版本 0，本功能之前保存）迁移：为「旧版自动连发成立」的
    /// 按键补上显式 `holdRepeat = 单击`，让升级用户的按住行为保持不变。
    ///
    /// 规则 = 旧版 `GestureConfig::for_button` 的连发条件：单击已配置、无双击、
    /// 无长按、动作可连续执行（新判定）、该键有连发区间。**只填空值**：文件里
    /// 已有显式值的按键不覆盖。调用方在 `normalized()` 之前、load/import 路径上执行。
    pub fn migrate_legacy_hold_repeat(mut self) -> Self {
        // 固定阈值 1（写入显式 `holdRepeat` 的最低代次），**不要用
        // `BUTTON_MAPPINGS_SCHEMA_VERSION`**：当前版本升到 2 后，用当前版本
        // 当阈值会把 1 代文件重新按"旧版自动连发"补写，覆盖用户显式关闭。
        if self.schema_version >= 1 {
            return self;
        }
        for (button, actions) in self.actions.iter_mut() {
            if actions.hold_repeat.is_some()
                || actions.directional_hold.is_some()
                || !button.legacy_auto_repeat()
                || actions.single == ButtonAction::Disabled
                || actions.double != ButtonAction::Disabled
                || actions.long != ButtonAction::Disabled
                || !actions.single.allows_repeat()
            {
                continue;
            }
            actions.hold_repeat = Some(ButtonTrigger::Single);
        }
        self
    }

    /// 结构版本 0–2 的旧预设「自动选择 / 只打开」档案是旧 UI 留下的默认值；新版
    /// 预设应用要显示产品默认聚焦方式（Chrome/网易云快捷键、其余自动选择），因此
    /// 一次性清掉这两类。学习过的输入框、点击位置和显式快捷键是用户资产，必须保留。
    /// 版本 3 起用户重新选择的预设档案也会保留。
    pub fn migrate_preset_focus_profiles(mut self) -> Self {
        if self.schema_version < 3 {
            self.focus_profiles.retain(|target, profile| {
                if crate::app_launcher::preset_app(target).is_none() {
                    return true;
                }
                !matches!(
                    profile.strategy,
                    crate::focus::FocusStrategy::AutoComposer
                        | crate::focus::FocusStrategy::OpenOnly
                )
            });
        }
        self
    }

    /// 结构版本 < 8 的加载迁移（2026-12-07，按键页逐键「自定义按键」改版）：
    /// 界面总开关取消 —— `enabled` 恒 true。旧文件里关闭态（映射不执行）
    /// 在升级后恢复执行；这是产品拍板的迁移边界，之后不再有"全局停用"状态。
    ///
    /// 旧版逐键清键集合（`replace`）随 Helper 退役失去作用，只保留反序列化
    /// 兼容；迁移不再搬移旧开关键（单响应由 D2 负责）。
    ///
    /// 幂等：只对结构版本 < 8 生效；`normalized()` 会盖章为当前版本，保存后
    /// 不再迁移。幂等性对"加载迁移但用户尚未保存"的重复加载同样成立。
    pub fn migrate_per_button_replace(mut self) -> Self {
        if self.schema_version >= 8 {
            return self;
        }
        self.enabled = true;
        self
    }

    pub fn normalized(self) -> Result<Self, SendInputError> {
        let mut this = self;
        // 前向兼容：更高结构版本不拒绝加载。未知动作与未知字段已在反序列化
        // 时原样保留；这里保留更高的版本号，旧构建保存后文件仍标记为新版本，
        // 升级回去时不会把数据当成旧格式处理。
        this.schema_version = this.schema_version.max(BUTTON_MAPPINGS_SCHEMA_VERSION);
        // 手势时间同样在归一化阶段收敛（越界钳制、50ms 取整），不拒绝映射。
        this.gesture_timing = this.gesture_timing.normalized();
        for timing in this.gesture_timings_by_model.values_mut() {
            *timing = timing.normalized();
        }
        this.applications = crate::registered_apps::normalize_library(this.applications)
            .map_err(SendInputError::Backend)?;
        // 非法聚焦档案整条丢弃（策略与字段不自洽、超出长度/条数上限）。
        // 只按条数记日志：target 可能是用户本机路径，不进日志。
        let dropped = crate::focus::normalize_focus_profiles(&mut this.focus_profiles);
        #[cfg(windows)]
        if !dropped.is_empty() {
            crate::ble::gatt_note(format!(
                "focus_profiles_dropped count={} reason=invalid_or_over_limit",
                dropped.len()
            ));
        }
        #[cfg(not(windows))]
        let _ = dropped;
        let dropped_scroll =
            crate::scroll_region::normalize_scroll_regions(&mut this.scroll_regions);
        #[cfg(windows)]
        if dropped_scroll > 0 {
            crate::ble::gatt_note(format!(
                "scroll_regions_dropped count={dropped_scroll} reason=invalid_or_over_limit"
            ));
        }
        #[cfg(not(windows))]
        let _ = dropped_scroll;
        for actions in this.actions.values_mut() {
            for action in [&mut actions.single, &mut actions.double, &mut actions.long] {
                match action {
                    ButtonAction::Shortcut { chord } => {
                        *chord = chord.clone().validated()?;
                    }
                    ButtonAction::Scroll { steps, .. } => {
                        validate_mouse_amount(*steps, MAX_MOUSE_AMOUNT)?
                    }
                    ButtonAction::MouseMove { distance, .. } => {
                        validate_mouse_amount(*distance, MAX_MOUSE_AMOUNT)?
                    }
                    ButtonAction::RunMacro { macro_id, .. } => {
                        // 与组合动作库同一套 ID 规则（单一来源）；引用是否存在
                        // 由执行期按库解析（缺失 = missing_dependency）。
                        if !sayall_core::macros::is_valid_macro_id(macro_id) {
                            return Err(SendInputError::Backend(
                                "组合动作引用无效（macro_id）".to_owned(),
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (button, actions) in this.actions.iter() {
            let Some(trigger) = actions.hold_repeat else {
                continue;
            };
            // 更高版本动作当前不执行，但它的连发设置必须原样保留，不能因为
            // 旧构建不认识动作类型就把整份配置判无效。
            if matches!(actions.trigger(trigger), ButtonAction::Unsupported(_)) {
                continue;
            }
            if trigger == ButtonTrigger::Double {
                return Err(SendInputError::Backend(
                    "按住连续触发不支持双击槽位".to_owned(),
                ));
            }
            if button.repeat_interval().is_none() {
                return Err(SendInputError::Backend(format!(
                    "按键 {button:?} 不支持按住连续触发"
                )));
            }
            if trigger == ButtonTrigger::Single
                && actions.long != ButtonAction::Disabled
                && !matches!(actions.long, ButtonAction::Unsupported(_))
            {
                // 未知长按动作当前版本不执行，无法判断是否真的占用长按，
                // 因此只豁免“长按冲突”检查；target 自身的校验继续执行。
                return Err(SendInputError::Backend(
                    "按住连续触发开在单击时不得同时配置长按动作".to_owned(),
                ));
            }
            let target = actions.trigger(trigger);
            if *target == ButtonAction::Disabled {
                return Err(SendInputError::Backend(format!(
                    "按住连续触发指向的 {trigger:?} 槽位未配置动作"
                )));
            }
            if !target.allows_repeat() {
                return Err(SendInputError::Backend(format!(
                    "按住连续触发指向的动作不支持连续执行（{trigger:?}）"
                )));
            }
        }
        for (button, actions) in this.actions.iter() {
            let Some(hold) = actions.directional_hold else {
                continue;
            };
            if actions.hold_repeat.is_some() {
                return Err(SendInputError::Backend(
                    "方向键按住与按住连续触发不能同时开启".to_owned(),
                ));
            }
            if !matches!(
                button,
                RemoteButton::Left
                    | RemoteButton::Right
                    | RemoteButton::VolumeUp
                    | RemoteButton::VolumeDown
            ) {
                return Err(SendInputError::Backend(
                    "方向键按住只支持左、右、音量+、音量−按键".to_owned(),
                ));
            }
            let target = match hold {
                DirectionalHold::Single => &actions.single,
                DirectionalHold::Long => &actions.long,
            };
            if matches!(target, ButtonAction::Unsupported(_)) {
                // 更高版本动作当前不执行，但按住设置必须原样保留；执行期会跳过。
                continue;
            }
            let ButtonAction::Shortcut { chord } = target else {
                return Err(SendInputError::Backend(
                    "方向键按住的目标动作必须是方向键组合".to_owned(),
                ));
            };
            if chord.keys.len() != 1 || !matches!(chord.keys[0], KeyCode::Left | KeyCode::Right) {
                return Err(SendInputError::Backend(
                    "方向键按住的目标动作必须是单个左/右方向键".to_owned(),
                ));
            }
        }
        Ok(this)
    }

    /// 加载期宽容修复：单个坏动作/坏开关只影响它自己，不拒绝整份映射。
    ///
    /// 与 [`Self::normalized`] 的分工：`normalized` 是保存路径的严格校验
    /// （界面提交的数据必须完整有效）；本方法用于读盘/导入，把不可执行的
    /// 残值保留为 [`ButtonAction::Unsupported`]（保存时原样写回），让其余
    /// 按键配置照常生效（2026-12-04 用户反馈：一处问题导致整份按键配置丢失）。
    pub fn repaired_for_load(mut self) -> (Self, MappingLoadRepairs) {
        let mut repairs = MappingLoadRepairs::default();
        for actions in self.actions.values_mut() {
            for action in [&mut actions.single, &mut actions.double, &mut actions.long] {
                let mut invalid_action = false;
                match action {
                    ButtonAction::Shortcut { chord } => {
                        invalid_action = chord.clone().validated().is_err();
                    }
                    ButtonAction::RunMacro { macro_id, .. } => {
                        // 与组合动作库同一套 ID 规则（单一来源）。
                        invalid_action = !sayall_core::macros::is_valid_macro_id(macro_id);
                    }
                    ButtonAction::Scroll { steps, .. } => {
                        let clamped = (*steps).clamp(1, MAX_MOUSE_AMOUNT);
                        if clamped != *steps {
                            *steps = clamped;
                            repairs.clamped_mouse_amounts += 1;
                        }
                    }
                    ButtonAction::MouseMove { distance, .. } => {
                        let clamped = (*distance).clamp(1, MAX_MOUSE_AMOUNT);
                        if clamped != *distance {
                            *distance = clamped;
                            repairs.clamped_mouse_amounts += 1;
                        }
                    }
                    _ => {}
                }
                if invalid_action {
                    *action = unsupported_from_action(action);
                    repairs.invalid_actions += 1;
                }
            }
        }
        for (button, actions) in self.actions.iter_mut() {
            let Some(trigger) = actions.hold_repeat else {
                continue;
            };
            let target = actions.trigger(trigger);
            let invalid = if matches!(target, ButtonAction::Unsupported(_)) {
                // 更高版本动作当前不执行；连发设置原样保留（同 normalized）。
                false
            } else {
                trigger == ButtonTrigger::Double
                    || button.repeat_interval().is_none()
                    || (trigger == ButtonTrigger::Single
                        && actions.long != ButtonAction::Disabled
                        && !matches!(actions.long, ButtonAction::Unsupported(_)))
                    || *target == ButtonAction::Disabled
                    || !target.allows_repeat()
            };
            if invalid {
                actions.hold_repeat = None;
                repairs.cleared_hold_repeat += 1;
            }
        }
        for (button, actions) in self.actions.iter_mut() {
            let Some(hold) = actions.directional_hold else {
                continue;
            };
            let mut invalid = actions.hold_repeat.is_some()
                || !matches!(
                    button,
                    RemoteButton::Left
                        | RemoteButton::Right
                        | RemoteButton::VolumeUp
                        | RemoteButton::VolumeDown
                );
            if !invalid {
                let target = match hold {
                    DirectionalHold::Single => &actions.single,
                    DirectionalHold::Long => &actions.long,
                };
                if !matches!(target, ButtonAction::Unsupported(_)) {
                    let valid_target = matches!(
                        target,
                        ButtonAction::Shortcut { chord }
                            if chord.keys.len() == 1
                                && matches!(chord.keys[0], KeyCode::Left | KeyCode::Right)
                    );
                    invalid = !valid_target;
                }
            }
            if invalid {
                actions.directional_hold = None;
                repairs.cleared_directional_hold += 1;
            }
        }
        let before_apps = self.applications.len();
        self.applications
            .retain(crate::registered_apps::pick_is_valid);
        if self.applications.len() > crate::registered_apps::MAX_APPLICATIONS {
            self.applications
                .truncate(crate::registered_apps::MAX_APPLICATIONS);
        }
        repairs.dropped_applications = before_apps.saturating_sub(self.applications.len());
        (self, repairs)
    }

    pub fn actions(&self, button: RemoteButton) -> ButtonActions {
        self.actions.get(&button).cloned().unwrap_or_default()
    }

    #[allow(dead_code)]
    pub fn action(&self, button: RemoteButton) -> ButtonAction {
        self.actions(button).single
    }

    pub fn action_for(&self, button: RemoteButton, trigger: ButtonTrigger) -> ButtonAction {
        self.actions(button).trigger(trigger).clone()
    }

    /// 已配置（任意触发方式有动作）的按键位掩码：key_gate 的无锁快照。
    pub fn mapped_mask(&self) -> u64 {
        let mut mask = 0u64;
        if !self.enabled {
            return mask;
        }
        for (button, actions) in &self.actions {
            if actions.any_configured() {
                mask |= 1u64 << button.ordinal();
            }
        }
        mask
    }
}

/// 遥控器按键的"原生 Windows 动作"等价键：按键映射引擎的泄漏对冲依据
/// （见 button_mapping.rs 与 2026-09-06 调查档案修复记录）。映射动作与
/// 原生动作相同（如 右→右、确定→Enter）且该次按压走了泄漏路径（原始键
/// 已进 OS）时，注入会被跳过——原生动作已交付，注入即双响应。
/// 厂商键（返回/电源 VK 0xFF 族，Windows 无默认动作）无对应 KeyCode →
/// None：这些键的映射动作无法由原生覆盖。TV（OEM_3 `~/~）自 2026-09-27
/// 起有对应：usage 0x0035 在 Windows 键盘映射里就是 OEM_3，被吞的
/// Disabled 触发需要按原样回注（见 button_mapping 吞键缝隙修复）。
pub fn native_key(button: RemoteButton) -> Option<KeyCode> {
    Some(match button {
        RemoteButton::Ok => KeyCode::Enter,
        RemoteButton::Home => KeyCode::Home,
        RemoteButton::Right => KeyCode::Right,
        RemoteButton::Left => KeyCode::Left,
        RemoteButton::Down => KeyCode::Down,
        RemoteButton::Up => KeyCode::Up,
        RemoteButton::Menu => KeyCode::Apps,
        RemoteButton::VolumeMute => KeyCode::VolumeMute,
        RemoteButton::VolumeUp => KeyCode::VolumeUp,
        RemoteButton::VolumeDown => KeyCode::VolumeDown,
        RemoteButton::Tv => KeyCode::Oem3,
        RemoteButton::Back
        | RemoteButton::Power
        | RemoteButton::Youtube
        | RemoteButton::Netflix
        | RemoteButton::Input => return None,
    })
}

impl KeyChord {
    /// 是否为单独的 Alt + Tab（左右 Alt 都算；不含 Ctrl/Shift 等附加修饰键）。
    pub fn is_alt_tab(&self) -> bool {
        self.keys.len() == 2
            && self.keys[1] == KeyCode::Tab
            && matches!(
                self.keys[0],
                KeyCode::Alt | KeyCode::LeftAlt | KeyCode::RightAlt
            )
    }

    /// Windows 的锁屏是系统动作，不依赖当前前台窗口或键盘注入链路。
    pub fn is_lock_workstation(&self) -> bool {
        self.keys.len() == 2
            && self.keys.contains(&KeyCode::L)
            && (self.keys.contains(&KeyCode::LeftWindows)
                || self.keys.contains(&KeyCode::RightWindows))
    }

    pub fn validated(self) -> Result<Self, SendInputError> {
        if self.keys.is_empty() {
            return Err(SendInputError::EmptyChord);
        }
        if self.keys.len() > MAX_CHORD_KEYS {
            return Err(SendInputError::ChordTooLong(self.keys.len()));
        }
        for (index, key) in self.keys.iter().enumerate() {
            if self.keys[..index].contains(key) {
                return Err(SendInputError::DuplicateKey(*key));
            }
        }
        Ok(self)
    }

    /// 按住说话快捷键的额外约束（与前端 voice-hotkey-rules 保持一致）：
    /// 最多一个普通键、排除音量/媒体键、单键只允许功能键/Esc 或修饰键，
    /// 禁止单独 Win 与系统保留组合。
    pub fn validated_voice_hotkey(self) -> Result<Self, SendInputError> {
        let chord = self.validated()?;
        let primary_keys = chord.keys.iter().filter(|key| !key.is_modifier()).count();
        if primary_keys > 1 {
            return Err(SendInputError::VoiceHotkeyMultiplePrimaryKeys);
        }
        if let Some(key) = chord.keys.iter().find(|key| {
            matches!(
                key,
                KeyCode::VolumeMute
                    | KeyCode::VolumeDown
                    | KeyCode::VolumeUp
                    | KeyCode::MediaPrev
                    | KeyCode::MediaNext
                    | KeyCode::MediaPlayPause
            )
        }) {
            return Err(SendInputError::VoiceHotkeyMediaKey(*key));
        }
        if chord.keys.len() == 1 {
            let key = chord.keys[0];
            if matches!(key, KeyCode::LeftWindows | KeyCode::RightWindows) {
                return Err(SendInputError::VoiceHotkeyStandaloneWindows);
            }
            if !key.is_modifier()
                && !matches!(
                    key,
                    KeyCode::Escape
                        | KeyCode::F1
                        | KeyCode::F2
                        | KeyCode::F3
                        | KeyCode::F4
                        | KeyCode::F5
                        | KeyCode::F6
                        | KeyCode::F7
                        | KeyCode::F8
                        | KeyCode::F9
                        | KeyCode::F10
                        | KeyCode::F11
                        | KeyCode::F12
                )
            {
                return Err(SendInputError::VoiceHotkeyStandaloneKey(key));
            }
        }
        let has_win = chord
            .keys
            .iter()
            .any(|key| matches!(key, KeyCode::LeftWindows | KeyCode::RightWindows));
        if has_win && chord.keys.contains(&KeyCode::L) {
            return Err(SendInputError::VoiceHotkeyReservedChord);
        }
        let has_ctrl = chord.keys.iter().any(|key| {
            matches!(
                key,
                KeyCode::Control | KeyCode::LeftControl | KeyCode::RightControl
            )
        });
        let has_alt = chord
            .keys
            .iter()
            .any(|key| matches!(key, KeyCode::Alt | KeyCode::LeftAlt | KeyCode::RightAlt));
        if has_ctrl && has_alt && chord.keys.contains(&KeyCode::Delete) {
            return Err(SendInputError::VoiceHotkeyReservedChord);
        }
        Ok(chord)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedKeyEvent {
    pub key: KeyCode,
    pub is_key_up: bool,
}

pub fn plan_key_down(chord: &KeyChord) -> Result<Vec<PlannedKeyEvent>, SendInputError> {
    let chord = chord.clone().validated()?;
    Ok(chord
        .keys
        .into_iter()
        .map(|key| PlannedKeyEvent {
            key,
            is_key_up: false,
        })
        .collect())
}

pub fn plan_key_up(chord: &KeyChord) -> Result<Vec<PlannedKeyEvent>, SendInputError> {
    let chord = chord.clone().validated()?;
    Ok(chord
        .keys
        .into_iter()
        .rev()
        .map(|key| PlannedKeyEvent {
            key,
            is_key_up: true,
        })
        .collect())
}

/// 同时包含 Shift 与 Ctrl/Alt 的按住和弦在松键时会被 Windows 的输入法切换
/// 热键吞掉：实际语音工具还没提交文字，当前输入法就被切走了。松主键后、
/// 松修饰键前需插入一次中性键点击打断该热键序列。
pub fn needs_language_switch_guard(chord: &KeyChord) -> bool {
    let has_shift = chord.keys.iter().any(|key| {
        matches!(
            key,
            KeyCode::Shift | KeyCode::LeftShift | KeyCode::RightShift
        )
    });
    let has_ctrl_or_alt = chord.keys.iter().any(|key| {
        matches!(
            key,
            KeyCode::Control
                | KeyCode::LeftControl
                | KeyCode::RightControl
                | KeyCode::Alt
                | KeyCode::LeftAlt
                | KeyCode::RightAlt
        )
    });
    has_shift && has_ctrl_or_alt
}

/// 带输入法切换守卫的按住释放顺序：先放普通键，保留修饰键给调用方插入
/// 中性点击，最后才放修饰键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardedKeyUpPlan {
    pub main_keys: Vec<PlannedKeyEvent>,
    pub modifier_keys: Vec<PlannedKeyEvent>,
}

pub fn plan_guarded_key_up(chord: &KeyChord) -> Result<GuardedKeyUpPlan, SendInputError> {
    let chord = chord.clone().validated()?;
    let mut main_keys = Vec::new();
    let mut modifier_keys = Vec::new();
    for key in chord.keys.into_iter().rev() {
        let event = PlannedKeyEvent {
            key,
            is_key_up: true,
        };
        if key.is_modifier() {
            modifier_keys.push(event);
        } else {
            main_keys.push(event);
        }
    }
    Ok(GuardedKeyUpPlan {
        main_keys,
        modifier_keys,
    })
}

pub fn plan_key_tap(chord: &KeyChord) -> Result<Vec<PlannedKeyEvent>, SendInputError> {
    let mut events = plan_key_down(chord)?;
    events.extend(plan_key_up(chord)?);
    Ok(events)
}

pub fn send_key_tap_with(
    chord: &KeyChord,
    mut sender: impl FnMut(&[PlannedKeyEvent]) -> Result<usize, String>,
) -> Result<usize, SendInputError> {
    let down_events = plan_key_down(chord)?;
    let up_events = plan_key_up(chord)?;
    let mut events = down_events.clone();
    events.extend_from_slice(&up_events);

    let sent = match sender(&events) {
        Ok(sent) => sent,
        Err(error) => {
            best_effort_release(down_events.iter().rev().map(|event| event.key), &mut sender);
            return Err(SendInputError::Backend(error));
        }
    };
    if sent == events.len() {
        return Ok(sent);
    }

    if sent < down_events.len() {
        best_effort_release(
            down_events[..sent].iter().rev().map(|event| event.key),
            &mut sender,
        );
    } else if sent < events.len() {
        let delivered_ups = sent - down_events.len();
        best_effort_release(
            up_events[delivered_ups..].iter().map(|event| event.key),
            &mut sender,
        );
    } else {
        best_effort_release(down_events.iter().rev().map(|event| event.key), &mut sender);
    }
    Err(SendInputError::PartialDelivery {
        sent,
        expected: events.len(),
    })
}

/// 带输入法切换守卫的点按：松主键后保留修饰键点一次中性键，再松修饰键。
/// 仅用于同时含 Shift 与 Ctrl/Alt 的组合；普通组合仍走 `send_key_tap_with`。
pub fn send_key_tap_guarded_with(
    chord: &KeyChord,
    mut sender: impl FnMut(&[PlannedKeyEvent]) -> Result<usize, String>,
    mut send_neutral_tap: impl FnMut() -> Result<usize, String>,
) -> Result<usize, SendInputError> {
    let down_events = plan_key_down(chord)?;
    let plan = plan_guarded_key_up(chord)?;
    let expected_total = chord.keys.len().saturating_mul(2) + 2;
    let rollback = |sender: &mut dyn FnMut(&[PlannedKeyEvent]) -> Result<usize, String>| {
        for key in chord.keys.iter().rev() {
            let _ = sender(&[PlannedKeyEvent {
                key: *key,
                is_key_up: true,
            }]);
        }
    };

    let down_sent = match sender(&down_events) {
        Ok(sent) => sent,
        Err(error) => {
            rollback(&mut sender);
            return Err(SendInputError::Backend(error));
        }
    };
    if down_sent != down_events.len() {
        rollback(&mut sender);
        return Err(SendInputError::PartialDelivery {
            sent: down_sent,
            expected: expected_total,
        });
    }
    let mut sent_total = down_sent;

    if !plan.main_keys.is_empty() {
        match sender(&plan.main_keys) {
            Ok(sent) if sent == plan.main_keys.len() => sent_total += sent,
            Ok(sent) => {
                rollback(&mut sender);
                return Err(SendInputError::PartialDelivery {
                    sent: sent_total + sent,
                    expected: expected_total,
                });
            }
            Err(error) => {
                rollback(&mut sender);
                return Err(SendInputError::Backend(error));
            }
        }
    }
    match send_neutral_tap() {
        Ok(sent) => sent_total += sent,
        Err(error) => {
            rollback(&mut sender);
            return Err(SendInputError::Backend(error));
        }
    }
    if !plan.modifier_keys.is_empty() {
        match sender(&plan.modifier_keys) {
            Ok(sent) if sent == plan.modifier_keys.len() => sent_total += sent,
            Ok(sent) => {
                rollback(&mut sender);
                return Err(SendInputError::PartialDelivery {
                    sent: sent_total + sent,
                    expected: expected_total,
                });
            }
            Err(error) => {
                rollback(&mut sender);
                return Err(SendInputError::Backend(error));
            }
        }
    }
    Ok(sent_total)
}

/// 注入形态（纯函数）：本次 chord 走的是扫描码注入还是虚拟键注入。
///
/// 现场判据用（2026-11-26 拼多多商家版）：带 PS/2 扫描码的键以
/// `KEYEVENTF_SCANCODE` + `wVk=0` 提交，媒体键等没有 Set-1 扫描码的键以
/// `wVk` + `wScan=0` 提交。同一发 `SendInput`、两种形态，日志必须能区分，
/// 否则"为什么音量键能进、字母键进不去"只能靠猜。
pub fn injection_form(chord: &KeyChord) -> &'static str {
    let mut scanned = 0usize;
    let mut virtual_keys = 0usize;
    for key in &chord.keys {
        if key.physical_scan_code().is_some() {
            scanned += 1;
        } else {
            virtual_keys += 1;
        }
    }
    match (scanned, virtual_keys) {
        (0, 0) => "none",
        (0, _) => "virtual",
        (_, 0) => "scancode",
        _ => "mixed",
    }
}

/// `send_input action=tap` 诊断行（纯函数，单测覆盖）。
///
/// 语义边界：`sent` 是 `SendInput` 报告的**提交事件数**，不是"目标收到了"；
/// `win32_error` 是最后一次 `SendInput` 调用后的 `GetLastError`（部分提交时
/// 回滚调用会覆盖它，届时以 `sent/expected` 为准）。目标侧是否收到仍看
/// 紧随其后的 `map_inject echo_delta`。
pub fn tap_injection_note(
    chord: &KeyChord,
    expected: usize,
    result: &Result<usize, SendInputError>,
    win32_error: u32,
    elapsed_ms: u128,
) -> String {
    let chord_label = if chord.keys.is_empty() {
        "-".to_owned()
    } else {
        chord
            .keys
            .iter()
            .map(|key| format!("{key:?}"))
            .collect::<Vec<_>>()
            .join("+")
    };
    let (outcome, sent) = match result {
        Ok(sent) => ("ok", sent.to_string()),
        Err(SendInputError::PartialDelivery { sent, .. }) => ("partial", sent.to_string()),
        Err(_) => ("failed", "unknown".to_owned()),
    };
    format!(
        "send_input action=tap chord={chord_label} form={} expected={expected} sent={sent} \
         result={outcome} win32_error={win32_error} elapsed_ms={elapsed_ms}",
        injection_form(chord)
    )
}

fn best_effort_release(
    keys: impl Iterator<Item = KeyCode>,
    sender: &mut impl FnMut(&[PlannedKeyEvent]) -> Result<usize, String>,
) {
    for key in keys {
        let _ = sender(&[PlannedKeyEvent {
            key,
            is_key_up: true,
        }]);
    }
}

/// Submit pre-planned key edges (for example a held Ctrl+Win voice-hotkey
/// chord) one event per SendInput call, sleeping `gap` between consecutive
/// events. IME voice hotkeys (voice) reject zero-gap batched chords, so the
/// edges of a held chord must be spaced; 80 ms is the empirically validated
/// gap (evidence/p). If an event fails to land, the events that did land are
/// rolled back best-effort so a held hotkey never stays stuck.
pub fn send_key_edges_spaced_with(
    events: &[PlannedKeyEvent],
    gap: Duration,
    mut sender: impl FnMut(&[PlannedKeyEvent]) -> Result<usize, String>,
) -> Result<usize, SendInputError> {
    if events.is_empty() {
        return Err(SendInputError::EmptyChord);
    }
    let mut delivered: Vec<KeyCode> = Vec::with_capacity(events.len());
    for (index, event) in events.iter().enumerate() {
        if index > 0 && !gap.is_zero() {
            thread::sleep(gap);
        }
        let sent = match sender(std::slice::from_ref(event)) {
            Ok(sent) => sent,
            Err(error) => {
                best_effort_release(delivered.iter().rev().copied(), &mut sender);
                return Err(SendInputError::Backend(error));
            }
        };
        if sent == 0 {
            best_effort_release(delivered.iter().rev().copied(), &mut sender);
            return Err(SendInputError::PartialDelivery {
                sent: delivered.len(),
                expected: events.len(),
            });
        }
        delivered.push(event.key);
    }
    Ok(events.len())
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum SendInputError {
    #[error("a shortcut must contain at least one key")]
    EmptyChord,
    #[error("a shortcut may contain at most {MAX_CHORD_KEYS} keys, got {0}")]
    ChordTooLong(usize),
    #[error("a shortcut contains duplicate key {0:?}")]
    DuplicateKey(KeyCode),
    #[error("a voice shortcut may contain at most one non-modifier key")]
    VoiceHotkeyMultiplePrimaryKeys,
    #[error("a voice shortcut cannot use media or volume key {0:?}")]
    VoiceHotkeyMediaKey(KeyCode),
    #[error("a voice shortcut cannot be standalone key {0:?}")]
    VoiceHotkeyStandaloneKey(KeyCode),
    #[error("a voice shortcut cannot be the standalone Windows key")]
    VoiceHotkeyStandaloneWindows,
    #[error("a voice shortcut cannot use a reserved system combination")]
    VoiceHotkeyReservedChord,
    #[error("SendInput delivered only {sent}/{expected} events; release rollback was attempted")]
    PartialDelivery { sent: usize, expected: usize },
    #[error("SendInput backend failed with unknown delivery state: {0}")]
    Backend(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendInputSnapshot {
    pub available: bool,
    pub submitted_batches: u64,
    pub submitted_events: u64,
    pub last_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_amounts_validate_and_actions_round_trip() {
        // 2026-10-22 用户定稿：滚轮与指针移动统一 1–100，默认 20。
        for amount in [1, 5, 20, 100] {
            assert_eq!(
                send_wheel_with(ScrollDirection::Down, amount, |delta| {
                    assert_eq!(delta, -120 * i32::from(amount));
                    Ok(1)
                }),
                Ok(1)
            );
            assert_eq!(
                MoveDirection::Right.offset(amount),
                Ok((i32::from(amount), 0))
            );
        }
        for amount in [0, 101, u16::MAX] {
            assert!(send_wheel_with(ScrollDirection::Up, amount, |_| {
                panic!("invalid amount must not inject")
            })
            .is_err());
            assert!(MoveDirection::Left.offset(amount).is_err());
        }
        assert_eq!(default_scroll_steps(), 20);
        for action in [
            ButtonAction::MouseClick {
                kind: MouseClickKind::DoubleLeft,
            },
            ButtonAction::MouseMove {
                direction: MoveDirection::Left,
                distance: 75,
            },
            ButtonAction::Scroll {
                direction: ScrollDirection::Down,
                steps: 5,
            },
            ButtonAction::PageUp,
            ButtonAction::PageDown,
            ButtonAction::ScrollToTop,
            ButtonAction::ScrollToBottom,
        ] {
            let json = serde_json::to_string(&action).unwrap();
            assert_eq!(serde_json::from_str::<ButtonAction>(&json).unwrap(), action);
        }
    }

    #[test]
    fn mapping_normalization_rejects_invalid_mouse_amounts() {
        for action in [
            ButtonAction::MouseMove {
                direction: MoveDirection::Up,
                distance: 0,
            },
            ButtonAction::MouseMove {
                direction: MoveDirection::Up,
                distance: 101,
            },
            ButtonAction::Scroll {
                direction: ScrollDirection::Down,
                steps: 0,
            },
            ButtonAction::Scroll {
                direction: ScrollDirection::Down,
                steps: 101,
            },
        ] {
            let mut mappings = ButtonMappings::default();
            mappings.actions.insert(
                RemoteButton::Power,
                ButtonActions {
                    single: action,
                    ..Default::default()
                },
            );
            assert!(mappings.normalized().is_err());
        }
    }

    #[test]
    fn mapping_normalization_accepts_mouse_amounts_at_the_limit() {
        for action in [
            ButtonAction::Scroll {
                direction: ScrollDirection::Down,
                steps: 100,
            },
            ButtonAction::MouseMove {
                direction: MoveDirection::Left,
                distance: 100,
            },
        ] {
            let mut mappings = ButtonMappings::default();
            mappings.actions.insert(
                RemoteButton::Power,
                ButtonActions {
                    single: action.clone(),
                    ..Default::default()
                },
            );
            assert!(mappings.normalized().is_ok(), "{action:?} 应被接受");
        }
    }

    #[test]
    fn tv_can_hold_repeat_a_repeatable_action() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::MouseMove {
                    direction: MoveDirection::Up,
                    distance: 1,
                },
                hold_repeat: Some(ButtonTrigger::Single),
                ..Default::default()
            },
        );
        assert!(
            mappings.normalized().is_ok(),
            "TV 配置可连续执行的鼠标动作后，应允许开启按住连续执行"
        );
    }

    #[test]
    fn move_directions_are_signed_physical_pixel_offsets() {
        for (direction, expected) in [
            (MoveDirection::Up, (0, -30)),
            (MoveDirection::Down, (0, 30)),
            (MoveDirection::Left, (-30, 0)),
            (MoveDirection::Right, (30, 0)),
        ] {
            assert_eq!(direction.offset(30), Ok(expected));
        }
    }

    #[test]
    fn mouse_clicks_pair_edges_and_release_partial_down() {
        for kind in [
            MouseClickKind::Left,
            MouseClickKind::Right,
            MouseClickKind::Middle,
            MouseClickKind::DoubleLeft,
        ] {
            assert_eq!(
                send_click_with(kind, |edges| {
                    assert_eq!(edges, &[false, true, false, true][..kind.event_count()]);
                    Ok(edges.len())
                }),
                Ok(kind.event_count())
            );
        }
        let mut calls = Vec::new();
        let result = send_click_with(MouseClickKind::DoubleLeft, |edges| {
            calls.push(edges.to_vec());
            Ok(if calls.len() == 1 { 1 } else { 1 })
        });
        assert!(result.is_err());
        assert_eq!(calls, [vec![false, true, false, true], vec![true]]);
    }

    #[test]
    fn application_library_round_trips_without_adding_button_bindings() {
        let mut mappings = ButtonMappings::default();
        let app = crate::app_launcher::CustomAppPick {
            name: "Example".into(),
            path: "shell:AppsFolder\\Example!App".into(),
        };
        mappings.applications = vec![app.clone(), app];
        let normalized = mappings.normalized().unwrap();
        assert_eq!(normalized.applications.len(), 1);
        assert!(normalized.actions.is_empty());
        let bytes = serde_json::to_vec(&normalized).unwrap();
        assert_eq!(
            serde_json::from_slice::<ButtonMappings>(&bytes).unwrap(),
            normalized
        );
        let old: ButtonMappings = serde_json::from_str(r#"{"enabled":true,"actions":{}}"#).unwrap();
        assert!(old.applications.is_empty());
        assert!(!serde_json::to_string(&old)
            .unwrap()
            .contains("applications"));
    }

    fn chord(keys: &[KeyCode]) -> KeyChord {
        KeyChord {
            keys: keys.to_vec(),
        }
    }

    #[test]
    fn tap_note_reports_scancode_form_and_submitted_events() {
        let chord = chord(&[KeyCode::Enter]);
        let note = tap_injection_note(&chord, 2, &Ok(2), 0, 3);
        assert_eq!(
            note,
            "send_input action=tap chord=Enter form=scancode expected=2 sent=2 result=ok \
             win32_error=0 elapsed_ms=3"
        );
    }

    #[test]
    fn tap_note_reports_virtual_form_for_media_keys() {
        let note = tap_injection_note(&chord(&[KeyCode::VolumeUp]), 2, &Ok(2), 0, 1);
        assert!(note.contains("form=virtual"), "{note}");
        assert!(note.contains("chord=VolumeUp"), "{note}");
    }

    #[test]
    fn tap_note_reports_mixed_form_for_chords_with_media_keys() {
        let note = tap_injection_note(
            &chord(&[KeyCode::RightControl, KeyCode::VolumeUp]),
            4,
            &Ok(4),
            0,
            1,
        );
        assert!(note.contains("form=mixed"), "{note}");
        assert!(note.contains("chord=RightControl+VolumeUp"), "{note}");
    }

    #[test]
    fn tap_note_keeps_partial_delivery_count() {
        let note = tap_injection_note(
            &chord(&[KeyCode::LeftWindows, KeyCode::D]),
            4,
            &Err(SendInputError::PartialDelivery {
                sent: 1,
                expected: 4,
            }),
            5,
            9,
        );
        assert!(note.contains("result=partial"), "{note}");
        assert!(note.contains("sent=1"), "{note}");
        assert!(note.contains("win32_error=5"), "{note}");
    }

    #[test]
    fn tap_note_marks_backend_failure_with_unknown_sent() {
        let note = tap_injection_note(
            &chord(&[KeyCode::Enter]),
            2,
            &Err(SendInputError::Backend("boom".to_owned())),
            87,
            2,
        );
        assert!(note.contains("result=failed"), "{note}");
        assert!(note.contains("sent=unknown"), "{note}");
        assert!(note.contains("win32_error=87"), "{note}");
        // 后端错误文本可能含路径/身份，诊断行不带它。
        assert!(!note.contains("boom"), "{note}");
    }

    #[test]
    fn recognizes_only_the_windows_l_system_action() {
        assert!(chord(&[KeyCode::LeftWindows, KeyCode::L]).is_lock_workstation());
        assert!(chord(&[KeyCode::L, KeyCode::RightWindows]).is_lock_workstation());
        assert!(!chord(&[KeyCode::LeftWindows, KeyCode::D]).is_lock_workstation());
        assert!(!chord(&[KeyCode::LeftWindows, KeyCode::Shift, KeyCode::L]).is_lock_workstation());
    }

    #[test]
    fn native_key_covers_common_keys_and_none_for_vendor() {
        // 泄漏对冲依据：常见键的原生动作可由同键映射覆盖（泄漏路径免注入）。
        assert_eq!(native_key(RemoteButton::Ok), Some(KeyCode::Enter));
        assert_eq!(native_key(RemoteButton::Home), Some(KeyCode::Home));
        assert_eq!(native_key(RemoteButton::Up), Some(KeyCode::Up));
        assert_eq!(native_key(RemoteButton::Down), Some(KeyCode::Down));
        assert_eq!(native_key(RemoteButton::Left), Some(KeyCode::Left));
        assert_eq!(native_key(RemoteButton::Right), Some(KeyCode::Right));
        assert_eq!(native_key(RemoteButton::Menu), Some(KeyCode::Apps));
        // TV usage 0x0035 的原生等价键是 OEM_3（`~）：2026-09-27 吞键缝隙
        // 修复起有对应，被吞的 Disabled 触发按原样回注。
        assert_eq!(native_key(RemoteButton::Tv), Some(KeyCode::Oem3));
        // 厂商键（Windows 无默认动作）：原生无法覆盖。
        assert_eq!(native_key(RemoteButton::Back), None);
        assert_eq!(native_key(RemoteButton::Power), None);
    }

    #[test]
    fn tap_is_one_down_batch_followed_by_reverse_key_up_order() {
        let events = plan_key_tap(&chord(&[KeyCode::LeftWindows, KeyCode::D])).unwrap();
        assert_eq!(
            events,
            vec![
                PlannedKeyEvent {
                    key: KeyCode::LeftWindows,
                    is_key_up: false,
                },
                PlannedKeyEvent {
                    key: KeyCode::D,
                    is_key_up: false,
                },
                PlannedKeyEvent {
                    key: KeyCode::D,
                    is_key_up: true,
                },
                PlannedKeyEvent {
                    key: KeyCode::LeftWindows,
                    is_key_up: true,
                },
            ]
        );
    }

    #[test]
    fn rejects_empty_long_and_duplicate_chords() {
        assert_eq!(chord(&[]).validated(), Err(SendInputError::EmptyChord));
        assert!(matches!(
            chord(&[KeyCode::A, KeyCode::B, KeyCode::C, KeyCode::D, KeyCode::E,]).validated(),
            Err(SendInputError::ChordTooLong(5))
        ));
        assert_eq!(
            chord(&[KeyCode::A, KeyCode::A]).validated(),
            Err(SendInputError::DuplicateKey(KeyCode::A))
        );
    }

    #[test]
    fn voice_hotkey_validation_accepts_common_hold_shortcuts() {
        for keys in [
            vec![KeyCode::RightAlt],
            vec![KeyCode::LeftAlt],
            vec![KeyCode::RightControl],
            vec![KeyCode::LeftControl, KeyCode::LeftWindows],
            vec![KeyCode::RightAlt, KeyCode::D],
            vec![KeyCode::LeftControl, KeyCode::LeftShift, KeyCode::K],
            vec![KeyCode::F6],
            vec![KeyCode::Escape],
            vec![KeyCode::RightWindows, KeyCode::RightControl],
        ] {
            assert!(chord(&keys).validated_voice_hotkey().is_ok(), "{keys:?}");
        }
    }

    #[test]
    fn voice_hotkey_validation_rejects_unsafe_or_unsupported_chords() {
        assert_eq!(
            chord(&[]).validated_voice_hotkey(),
            Err(SendInputError::EmptyChord)
        );
        assert_eq!(
            chord(&[KeyCode::LeftControl, KeyCode::A, KeyCode::B]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyMultiplePrimaryKeys)
        );
        assert_eq!(
            chord(&[KeyCode::VolumeUp]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyMediaKey(KeyCode::VolumeUp))
        );
        assert_eq!(
            chord(&[KeyCode::LeftControl, KeyCode::MediaPlayPause]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyMediaKey(KeyCode::MediaPlayPause))
        );
        assert_eq!(
            chord(&[KeyCode::D]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyStandaloneKey(KeyCode::D))
        );
        assert_eq!(
            chord(&[KeyCode::Space]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyStandaloneKey(KeyCode::Space))
        );
        assert_eq!(
            chord(&[KeyCode::LeftWindows]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyStandaloneWindows)
        );
        assert_eq!(
            chord(&[KeyCode::LeftWindows, KeyCode::L]).validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyReservedChord)
        );
        assert_eq!(
            chord(&[KeyCode::LeftControl, KeyCode::LeftAlt, KeyCode::Delete])
                .validated_voice_hotkey(),
            Err(SendInputError::VoiceHotkeyReservedChord)
        );
    }

    #[test]
    fn partial_down_delivery_releases_only_keys_that_landed() {
        let mut calls = Vec::new();
        let result = send_key_tap_with(&chord(&[KeyCode::LeftWindows, KeyCode::D]), |events| {
            calls.push(events.to_vec());
            Ok(if calls.len() == 1 { 1 } else { events.len() })
        });
        assert!(matches!(
            result,
            Err(SendInputError::PartialDelivery { .. })
        ));
        assert_eq!(
            calls[1],
            vec![PlannedKeyEvent {
                key: KeyCode::LeftWindows,
                is_key_up: true,
            }]
        );
    }

    #[test]
    fn partial_up_delivery_finishes_remaining_releases() {
        let mut calls = Vec::new();
        let result = send_key_tap_with(&chord(&[KeyCode::LeftWindows, KeyCode::D]), |events| {
            calls.push(events.to_vec());
            Ok(if calls.len() == 1 { 3 } else { events.len() })
        });
        assert!(matches!(
            result,
            Err(SendInputError::PartialDelivery { .. })
        ));
        assert_eq!(
            calls[1],
            vec![PlannedKeyEvent {
                key: KeyCode::LeftWindows,
                is_key_up: true,
            }]
        );
    }

    #[test]
    fn unknown_backend_failure_releases_every_possible_key_individually() {
        let mut calls = Vec::new();
        let result = send_key_tap_with(&chord(&[KeyCode::LeftWindows, KeyCode::D]), |events| {
            calls.push(events.to_vec());
            if calls.len() == 1 {
                Err("driver failure".to_owned())
            } else {
                Ok(events.len())
            }
        });
        assert_eq!(
            result,
            Err(SendInputError::Backend("driver failure".to_owned()))
        );
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[1][0].key, KeyCode::D);
        assert_eq!(calls[2][0].key, KeyCode::LeftWindows);
    }

    #[test]
    fn spaced_edge_submission_sends_one_event_per_call_and_rolls_back_on_failure() {
        let down = [
            PlannedKeyEvent {
                key: KeyCode::LeftControl,
                is_key_up: false,
            },
            PlannedKeyEvent {
                key: KeyCode::LeftWindows,
                is_key_up: false,
            },
        ];

        // Happy path: one SendInput call per event, no batch merging.
        let mut calls = Vec::new();
        let sent = send_key_edges_spaced_with(&down, Duration::ZERO, |events| {
            calls.push(events.to_vec());
            Ok(events.len())
        })
        .unwrap();
        assert_eq!(sent, 2);
        assert_eq!(calls, vec![vec![down[0].clone()], vec![down[1].clone()]]);

        // Backend failure on the second event rolls back the first key.
        let mut calls = Vec::new();
        let result = send_key_edges_spaced_with(&down, Duration::ZERO, |events| {
            calls.push(events.to_vec());
            if calls.len() == 1 {
                Ok(1)
            } else {
                Err("stuck".to_owned())
            }
        });
        assert_eq!(result, Err(SendInputError::Backend("stuck".to_owned())));
        assert_eq!(
            calls,
            vec![
                vec![down[0].clone()],
                vec![down[1].clone()],
                vec![PlannedKeyEvent {
                    key: KeyCode::LeftControl,
                    is_key_up: true,
                }],
            ]
        );

        // Zero delivery on the second event reports partial delivery and rolls back.
        let mut calls = Vec::new();
        let result = send_key_edges_spaced_with(&down, Duration::ZERO, |events| {
            calls.push(events.to_vec());
            Ok(if calls.len() == 1 { 1 } else { 0 })
        });
        assert_eq!(
            result,
            Err(SendInputError::PartialDelivery {
                sent: 1,
                expected: 2
            })
        );
        assert_eq!(
            calls,
            vec![
                vec![down[0].clone()],
                vec![down[1].clone()],
                vec![PlannedKeyEvent {
                    key: KeyCode::LeftControl,
                    is_key_up: true,
                }],
            ]
        );

        assert_eq!(
            send_key_edges_spaced_with(&[], Duration::ZERO, |_| Ok(0)),
            Err(SendInputError::EmptyChord)
        );
    }

    #[test]
    fn right_alt_uses_extended_alt_scan_code_and_virtual_key() {
        assert_eq!(KeyCode::RightAlt.virtual_key(), 0xA5);
        assert_eq!(KeyCode::RightAlt.physical_scan_code(), Some((0x38, true)));
        assert!(KeyCode::RightAlt.is_extended());
    }

    #[test]
    fn physical_modifier_identity_is_explicit() {
        assert_eq!(
            KeyCode::LeftControl.physical_scan_code(),
            Some((0x1D, false))
        );
        assert_eq!(
            KeyCode::RightControl.physical_scan_code(),
            Some((0x1D, true))
        );
        assert_eq!(
            KeyCode::RightShift.physical_scan_code(),
            Some((0x36, false))
        );
    }

    /// Issue #195 阳性对照：Escape 没有扫描码时，替换键在按物理键位认键的
    /// 应用里收不到（VK-only 注入的事件 `scanCode=0`，本机探针 2026-10-08
    /// 与 docs/investigations/2026-09-23-rc003-hid-host-write-tap-result.md
    /// §4.5 一致）。Escape 的 PS/2 Set-1 扫描码是 0x01。
    ///
    /// 禁止把 `hid_usage()` 当扫描码：Escape 的 HID usage 是 0x29，而 0x29
    /// 正是反引号（OEM_3）的扫描码——填错就会打出 `` ` ``。
    #[test]
    fn escape_uses_its_own_set1_scan_code_and_never_the_hid_usage() {
        assert_eq!(KeyCode::Escape.physical_scan_code(), Some((0x01, false)));
        assert_eq!(KeyCode::Oem3.physical_scan_code(), Some((0x29, false)));
        assert_eq!(
            KeyCode::Escape.hid_usage(),
            Some(0x29),
            "撞号事实本身要钉住：usage 0x29 ≠ 扫描码"
        );
    }

    #[test]
    fn oem_punctuation_uses_its_own_virtual_keys() {
        for (key, vk) in [
            (KeyCode::Oem1, 0xBA),
            (KeyCode::OemPlus, 0xBB),
            (KeyCode::OemComma, 0xBC),
            (KeyCode::OemMinus, 0xBD),
            (KeyCode::OemPeriod, 0xBE),
            (KeyCode::Oem2, 0xBF),
            (KeyCode::Oem3, 0xC0),
            (KeyCode::Oem4, 0xDB),
            (KeyCode::Oem5, 0xDC),
            (KeyCode::Oem6, 0xDD),
            (KeyCode::Oem7, 0xDE),
            (KeyCode::Oem102, 0xE2),
            (KeyCode::Numpad0, 0x60),
            (KeyCode::Numpad1, 0x61),
            (KeyCode::Numpad2, 0x62),
            (KeyCode::Numpad3, 0x63),
            (KeyCode::Numpad4, 0x64),
            (KeyCode::Numpad5, 0x65),
            (KeyCode::Numpad6, 0x66),
            (KeyCode::Numpad7, 0x67),
            (KeyCode::Numpad8, 0x68),
            (KeyCode::Numpad9, 0x69),
            (KeyCode::NumpadMultiply, 0x6A),
            (KeyCode::NumpadAdd, 0x6B),
            (KeyCode::NumpadSubtract, 0x6D),
            (KeyCode::NumpadDecimal, 0x6E),
            (KeyCode::NumpadDivide, 0x6F),
            (KeyCode::NumLock, 0x90),
        ] {
            assert_eq!(key.virtual_key(), vk, "{key:?}");
        }
    }

    #[test]
    fn standard_mapping_keys_carry_set1_scan_codes() {
        // 期望值取自本机 MapVirtualKeyW(VK, MAPVK_VK_TO_VSC_EX) 实测
        // （2026-10-08，见 Bugs/2026-10-08-issue-195-injected-keys-need-scan-code.md）。
        for (key, scan) in [
            (KeyCode::Backspace, 0x0E),
            (KeyCode::Tab, 0x0F),
            (KeyCode::Enter, 0x1C),
            (KeyCode::Space, 0x39),
            (KeyCode::Q, 0x10),
            (KeyCode::A, 0x1E),
            (KeyCode::Z, 0x2C),
            (KeyCode::M, 0x32),
            (KeyCode::Digit0, 0x0B),
            (KeyCode::Digit1, 0x02),
            (KeyCode::Digit9, 0x0A),
            (KeyCode::Oem1, 0x27),
            (KeyCode::OemPlus, 0x0D),
            (KeyCode::OemComma, 0x33),
            (KeyCode::OemMinus, 0x0C),
            (KeyCode::OemPeriod, 0x34),
            (KeyCode::Oem2, 0x35),
            (KeyCode::Oem3, 0x29),
            (KeyCode::Oem4, 0x1A),
            (KeyCode::Oem5, 0x2B),
            (KeyCode::Oem6, 0x1B),
            (KeyCode::Oem7, 0x28),
            (KeyCode::Oem102, 0x56),
            (KeyCode::Numpad0, 0x52),
            (KeyCode::Numpad1, 0x4F),
            (KeyCode::Numpad2, 0x50),
            (KeyCode::Numpad3, 0x51),
            (KeyCode::Numpad4, 0x4B),
            (KeyCode::Numpad5, 0x4C),
            (KeyCode::Numpad6, 0x4D),
            (KeyCode::Numpad7, 0x47),
            (KeyCode::Numpad8, 0x48),
            (KeyCode::Numpad9, 0x49),
            (KeyCode::NumpadMultiply, 0x37),
            (KeyCode::NumpadAdd, 0x4E),
            (KeyCode::NumpadSubtract, 0x4A),
            (KeyCode::NumpadDecimal, 0x53),
            (KeyCode::NumLock, 0x45),
            (KeyCode::F1, 0x3B),
            (KeyCode::F10, 0x44),
            (KeyCode::F11, 0x57),
            (KeyCode::F12, 0x58),
        ] {
            assert_eq!(key.physical_scan_code(), Some((scan, false)), "{key:?}");
            assert!(!key.is_extended(), "{key:?} 不是扩展键");
        }

        // 扩展键：扫描码与 E0 前缀必须同时正确——漏掉扩展标志会把方向键
        // 变成小键盘数字键（NumLock 语义）。
        for (key, scan) in [
            (KeyCode::Home, 0x47),
            (KeyCode::Up, 0x48),
            (KeyCode::PageUp, 0x49),
            (KeyCode::Left, 0x4B),
            (KeyCode::Right, 0x4D),
            (KeyCode::End, 0x4F),
            (KeyCode::Down, 0x50),
            (KeyCode::PageDown, 0x51),
            (KeyCode::Insert, 0x52),
            (KeyCode::Delete, 0x53),
            (KeyCode::Apps, 0x5D),
            (KeyCode::NumpadDivide, 0x35),
        ] {
            assert_eq!(key.physical_scan_code(), Some((scan, true)), "{key:?}");
            assert!(key.is_extended(), "{key:?}");
        }
    }

    /// 媒体键没有 PS/2 Set-1 扫描码（系统只给出 ACPI/E0 形态），维持既有
    /// VK 注入路径。这里是边界记录，不是遗漏。
    #[test]
    fn media_keys_stay_virtual_key_only() {
        for key in [
            KeyCode::VolumeMute,
            KeyCode::VolumeDown,
            KeyCode::VolumeUp,
            KeyCode::MediaPrev,
            KeyCode::MediaNext,
            KeyCode::MediaPlayPause,
        ] {
            assert_eq!(key.physical_scan_code(), None, "{key:?}");
        }
    }

    /// 表内不得出现重复的 (扫描码, 扩展) 组合——抓复制粘贴错值。
    #[test]
    fn set1_scan_codes_are_unique_across_keys() {
        let mut keys = vec![
            KeyCode::Backspace,
            KeyCode::Tab,
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Space,
            KeyCode::PageUp,
            KeyCode::PageDown,
            KeyCode::End,
            KeyCode::Home,
            KeyCode::Left,
            KeyCode::Up,
            KeyCode::Right,
            KeyCode::Down,
            KeyCode::Insert,
            KeyCode::Delete,
            KeyCode::Apps,
            KeyCode::Oem1,
            KeyCode::OemPlus,
            KeyCode::OemComma,
            KeyCode::OemMinus,
            KeyCode::OemPeriod,
            KeyCode::Oem2,
            KeyCode::Oem3,
            KeyCode::Oem4,
            KeyCode::Oem5,
            KeyCode::Oem6,
            KeyCode::Oem7,
            KeyCode::Oem102,
            KeyCode::Numpad0,
            KeyCode::Numpad1,
            KeyCode::Numpad2,
            KeyCode::Numpad3,
            KeyCode::Numpad4,
            KeyCode::Numpad5,
            KeyCode::Numpad6,
            KeyCode::Numpad7,
            KeyCode::Numpad8,
            KeyCode::Numpad9,
            KeyCode::NumpadMultiply,
            KeyCode::NumpadAdd,
            KeyCode::NumpadSubtract,
            KeyCode::NumpadDecimal,
            KeyCode::NumpadDivide,
            KeyCode::NumLock,
            KeyCode::Control,
            KeyCode::RightControl,
            KeyCode::Shift,
            KeyCode::RightShift,
            KeyCode::Alt,
            KeyCode::RightAlt,
            KeyCode::LeftWindows,
            KeyCode::RightWindows,
        ];
        keys.extend((0..=9).map(|index| {
            [
                KeyCode::Digit0,
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
                KeyCode::Digit5,
                KeyCode::Digit6,
                KeyCode::Digit7,
                KeyCode::Digit8,
                KeyCode::Digit9,
            ][index]
        }));
        keys.extend([
            KeyCode::A,
            KeyCode::B,
            KeyCode::C,
            KeyCode::D,
            KeyCode::E,
            KeyCode::F,
            KeyCode::G,
            KeyCode::H,
            KeyCode::I,
            KeyCode::J,
            KeyCode::K,
            KeyCode::L,
            KeyCode::M,
            KeyCode::N,
            KeyCode::O,
            KeyCode::P,
            KeyCode::Q,
            KeyCode::R,
            KeyCode::S,
            KeyCode::T,
            KeyCode::U,
            KeyCode::V,
            KeyCode::W,
            KeyCode::X,
            KeyCode::Y,
            KeyCode::Z,
        ]);
        keys.extend([
            KeyCode::F1,
            KeyCode::F2,
            KeyCode::F3,
            KeyCode::F4,
            KeyCode::F5,
            KeyCode::F6,
            KeyCode::F7,
            KeyCode::F8,
            KeyCode::F9,
            KeyCode::F10,
            KeyCode::F11,
            KeyCode::F12,
        ]);

        let mut seen = std::collections::BTreeMap::new();
        for key in keys {
            if let Some(entry) = key.physical_scan_code() {
                if let Some(previous) = seen.insert(entry, key) {
                    panic!("{key:?} 与 {previous:?} 共用扫描码 {entry:?}");
                }
            }
        }
    }

    #[test]
    fn missing_button_mapping_is_disabled_and_invalid_chords_fail_closed() {
        let mappings = ButtonMappings::default();
        assert_eq!(
            mappings.action_for(RemoteButton::Up, ButtonTrigger::Single),
            ButtonAction::Disabled
        );
        assert_eq!(mappings.mapped_mask(), 0);

        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Up,
            ButtonActions {
                single: ButtonAction::Shortcut { chord: chord(&[]) },
                ..ButtonActions::default()
            },
        );
        assert_eq!(mappings.normalized(), Err(SendInputError::EmptyChord));
    }

    #[test]
    fn legacy_single_action_mappings_migrate_to_the_single_cell() {
        // 旧版 button-mappings.json：actions 值是单动作对象。
        let legacy = serde_json::json!({
            "actions": {
                "ok": { "type": "shortcut", "chord": { "keys": ["enter"] } },
                "up": { "type": "disabled" }
            }
        });
        let mappings: ButtonMappings = serde_json::from_value(legacy).unwrap();
        assert!(mappings.enabled, "缺省 enabled 必须默认开启");
        assert_eq!(
            mappings.actions(RemoteButton::Ok).single,
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Enter]
                }
            }
        );
        assert_eq!(
            mappings.action_for(RemoteButton::Ok, ButtonTrigger::Double),
            ButtonAction::Disabled
        );
        assert_eq!(
            mappings.action_for(RemoteButton::Ok, ButtonTrigger::Long),
            ButtonAction::Disabled
        );
        assert_eq!(
            mappings.mapped_mask(),
            1u64 << RemoteButton::Ok.ordinal(),
            "迁移后的单击配置应计入吞键掩码"
        );
    }

    #[test]
    fn mapped_mask_requires_enabled_and_any_configured_cell() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                long: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Escape]),
                },
                ..ButtonActions::default()
            },
        );
        let expected_bit = 1u64 << RemoteButton::Back.ordinal();
        assert_eq!(mappings.mapped_mask(), expected_bit);

        let disabled = ButtonMappings {
            schema_version: BUTTON_MAPPINGS_SCHEMA_VERSION,
            enabled: false,
            replace: BTreeSet::new(),
            actions: mappings.actions.clone(),
            applications: Vec::new(),
            focus_profiles: BTreeMap::new(),
            scroll_regions: BTreeMap::new(),
            gesture_timing: ButtonGestureTiming::DEFAULT,
            gesture_timings_by_model: BTreeMap::new(),
            extra: BTreeMap::new(),
            unparsed_actions: BTreeMap::new(),
        };
        assert_eq!(disabled.mapped_mask(), 0, "总开关关闭时不吞任何键");
    }

    #[test]
    fn legacy_replace_set_still_round_trips_for_old_configs() {
        // `replace` 是旧版逐键开关的配置字段：功能已随 Helper 退役，
        // 但旧配置文件必须仍能读取并原样写回，避免导入/导出丢字段。
        let mut mappings = ButtonMappings::default();
        mappings.replace.insert(RemoteButton::Ok);
        mappings.replace.insert(RemoteButton::Home);

        let json = serde_json::to_string(&mappings).unwrap();
        assert!(json.contains("\"replace\":[\"ok\",\"home\"]"), "{json}");
        let decoded: ButtonMappings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.replace, mappings.replace);
        // 空集合整段省略：旧文件形状不变。
        let default_json = serde_json::to_string(&ButtonMappings::default()).unwrap();
        assert!(!default_json.contains("\"replace\""), "{default_json}");
    }

    #[test]
    fn replace_field_is_lenient_for_unknown_buttons() {
        let json =
            r#"{"schemaVersion":8,"enabled":true,"replace":["ok","future_button"],"actions":{}}"#;
        let decoded: ButtonMappings = serde_json::from_str(json).unwrap();
        assert_eq!(decoded.replace.len(), 1);
        assert!(decoded.replace.contains(&RemoteButton::Ok));
    }

    #[test]
    fn replace_migration_forces_enabled_and_keeps_legacy_replace_inert() {
        let mut legacy = ButtonMappings::default();
        legacy.schema_version = 7;
        legacy.enabled = false;

        // 结构版本 < 8：总开关恒 true；旧清键集合不再迁移（Helper 已退役）。
        let migrated = legacy.clone().migrate_per_button_replace();
        assert!(migrated.enabled);
        assert!(migrated.replace.is_empty());

        // 已是当前版本：不改动（幂等）。
        let mut current = ButtonMappings::default();
        current.replace.insert(RemoteButton::Ok);
        current.enabled = false;
        let untouched = current.clone().migrate_per_button_replace();
        assert_eq!(untouched, current);
    }

    #[test]
    fn three_cell_mappings_round_trip_through_json() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::LeftWindows, KeyCode::D]),
                },
                double: ButtonAction::Disabled,
                long: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Control, KeyCode::C]),
                },
                hold_repeat: None,
                ok_context_click: false,
                extra: BTreeMap::new(),
                ..ButtonActions::default()
            },
        );
        let encoded = serde_json::to_string(&mappings).unwrap();
        let decoded: ButtonMappings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, mappings);
    }

    #[test]
    fn gesture_timing_defaults_are_omitted_from_json() {
        let mappings = ButtonMappings::default();
        assert_eq!(
            mappings.gesture_timing,
            ButtonGestureTiming {
                double_click_ms: 300,
                long_press_ms: 550,
                repeat_start_ms: 350,
            }
        );
        let json = serde_json::to_value(&mappings).unwrap();
        assert!(
            json.get("gestureTiming").is_none(),
            "默认时间不得落盘：{json}"
        );
        let decoded: ButtonMappings = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.gesture_timing, ButtonGestureTiming::DEFAULT);
        assert!(decoded.extra.is_empty(), "缺省时间不得进 extra");
    }

    #[test]
    fn gesture_timing_round_trips_with_camel_case_field_names() {
        let mut mappings = ButtonMappings::default();
        mappings.gesture_timing = ButtonGestureTiming {
            double_click_ms: 450,
            long_press_ms: 800,
            repeat_start_ms: 100,
        };
        let json = serde_json::to_value(&mappings).unwrap();
        assert_eq!(
            json.get("gestureTiming"),
            Some(&serde_json::json!({
                "doubleClickMs": 450,
                "longPressMs": 800,
                "repeatStartMs": 100,
            }))
        );
        let decoded: ButtonMappings = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(decoded.gesture_timing, mappings.gesture_timing);
        // 再序列化（旧文件导出/导入往返）必须保留该字段。
        let again = serde_json::to_value(&decoded).unwrap();
        assert_eq!(again.get("gestureTiming"), json.get("gestureTiming"));
    }

    #[test]
    fn invalid_gesture_timing_clamps_without_rejecting_the_document() {
        let json = serde_json::json!({
            "schemaVersion": 6,
            "enabled": true,
            "actions": {},
            "gestureTiming": {
                "doubleClickMs": 1000,
                "longPressMs": 123,
                "repeatStartMs": "not-a-number"
            }
        });
        let decoded: ButtonMappings = serde_json::from_value(json).unwrap();
        // 越界钳到上限，非步长向下取整到 100，坏类型回落默认值。
        assert_eq!(decoded.gesture_timing.double_click_ms, 500);
        assert_eq!(decoded.gesture_timing.long_press_ms, 300);
        assert_eq!(
            decoded.gesture_timing.repeat_start_ms,
            ButtonGestureTiming::DEFAULT.repeat_start_ms
        );
        // 整份文档仍可加载并归一化 (含 50ms 取整)。
        let normalized = decoded.normalized().unwrap();
        assert!(normalized.gesture_timing.is_normalized());

        // 非对象（数组/字符串）同样只回落默认值，不拒载。
        for invalid in [serde_json::json!([]), serde_json::json!("bad")] {
            let json = serde_json::json!({
                "enabled": true,
                "actions": {},
                "gestureTiming": invalid
            });
            let decoded: ButtonMappings = serde_json::from_value(json).unwrap();
            assert_eq!(decoded.gesture_timing, ButtonGestureTiming::DEFAULT);
        }
    }

    #[test]
    fn gesture_timing_normalization_rounds_to_fifty_ms_steps() {
        let normalized = ButtonGestureTiming {
            double_click_ms: 324,
            long_press_ms: 574,
            repeat_start_ms: 2001,
        }
        .normalized();
        assert_eq!(
            normalized,
            ButtonGestureTiming {
                double_click_ms: 300,
                long_press_ms: 550,
                repeat_start_ms: 2000,
            }
        );
        assert_eq!(
            ButtonGestureTiming {
                double_click_ms: 26,
                long_press_ms: 275,
                repeat_start_ms: 0,
            }
            .normalized(),
            ButtonGestureTiming {
                double_click_ms: 50,
                long_press_ms: 300,
                repeat_start_ms: 50,
            }
        );
    }

    #[test]
    fn gesture_timings_by_model_round_trip_and_omit_empty() {
        let mappings = ButtonMappings::default();
        let json = serde_json::to_value(&mappings).unwrap();
        assert!(
            json.get("gestureTimingsByModel").is_none(),
            "空分桶表不得落盘：{json}"
        );

        let mut mappings = ButtonMappings::default();
        mappings.gesture_timings_by_model.insert(
            "rc001".to_owned(),
            ButtonGestureTiming {
                double_click_ms: 450,
                long_press_ms: 900,
                repeat_start_ms: 100,
            },
        );
        mappings.gesture_timings_by_model.insert(
            "rc003".to_owned(),
            ButtonGestureTiming {
                double_click_ms: 200,
                long_press_ms: 400,
                repeat_start_ms: 600,
            },
        );
        let mut json = serde_json::to_value(&mappings).unwrap();
        assert_eq!(
            json.get("gestureTimingsByModel"),
            Some(&serde_json::json!({
                "rc001": {
                    "doubleClickMs": 450,
                    "longPressMs": 900,
                    "repeatStartMs": 100,
                },
                "rc003": {
                    "doubleClickMs": 200,
                    "longPressMs": 400,
                    "repeatStartMs": 600,
                },
            }))
        );
        // 旧文件/更高版本的未知顶层字段必须继续 round-trip（分桶字段是已知字段）。
        json["futureTopLevel"] = serde_json::json!({ "keep": true });
        let decoded: ButtonMappings = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(
            decoded.gesture_timings_by_model,
            mappings.gesture_timings_by_model
        );
        assert_eq!(
            decoded
                .extra
                .get("futureTopLevel")
                .map(|value| value.0.as_str()),
            Some("{\"keep\":true}")
        );

        let again = serde_json::to_value(&decoded).unwrap();
        assert_eq!(
            again.get("gestureTimingsByModel"),
            json.get("gestureTimingsByModel")
        );
    }

    #[test]
    fn gesture_timing_for_prefers_model_bucket_then_legacy_then_default() {
        let mut mappings = ButtonMappings::default();
        assert_eq!(
            mappings.gesture_timing_for(RemoteModel::Rc001),
            ButtonGestureTiming::DEFAULT
        );

        // 旧版单值：没有分桶的型号回落到它（含 Unknown）。
        let legacy = ButtonGestureTiming {
            double_click_ms: 400,
            long_press_ms: 700,
            repeat_start_ms: 200,
        };
        mappings.gesture_timing = legacy;
        assert_eq!(mappings.gesture_timing_for(RemoteModel::Rc001), legacy);
        assert_eq!(mappings.gesture_timing_for(RemoteModel::Unknown), legacy);

        // 型号桶优先于单值；一旦存在分桶，其它型号回默认值，不能让旧单值
        // 跨型号泄漏成另一个遥控器的时间。
        let bucket = ButtonGestureTiming {
            double_click_ms: 100,
            long_press_ms: 350,
            repeat_start_ms: 50,
        };
        mappings
            .gesture_timings_by_model
            .insert("rc003".to_owned(), bucket);
        assert_eq!(mappings.gesture_timing_for(RemoteModel::Rc003), bucket);
        assert_eq!(
            mappings.gesture_timing_for(RemoteModel::Rc001),
            ButtonGestureTiming::DEFAULT
        );
        assert_eq!(
            mappings.gesture_timing_for(RemoteModel::Unknown),
            ButtonGestureTiming::DEFAULT
        );
    }

    #[test]
    fn gesture_timings_by_model_are_normalized_and_tolerate_bad_buckets() {
        let json = serde_json::json!({
            "enabled": true,
            "actions": {},
            "gestureTimingsByModel": {
                "rc001": {
                    "doubleClickMs": 1000,
                    "longPressMs": 123,
                    "repeatStartMs": "not-a-number"
                },
                "rc003": "not-an-object"
            }
        });
        let decoded: ButtonMappings = serde_json::from_value(json).unwrap();
        assert_eq!(
            decoded.gesture_timing_for(RemoteModel::Rc001),
            ButtonGestureTiming {
                double_click_ms: 500,
                long_press_ms: 300,
                repeat_start_ms: ButtonGestureTiming::DEFAULT.repeat_start_ms,
            }
        );
        assert_eq!(
            decoded.gesture_timing_for(RemoteModel::Rc003),
            ButtonGestureTiming::DEFAULT,
            "坏桶只回落默认值，不拒载整份文档"
        );
        let normalized = decoded.normalized().unwrap();
        assert!(normalized
            .gesture_timings_by_model
            .values()
            .all(ButtonGestureTiming::is_normalized));
    }

    #[test]
    fn normalized_preserves_back_and_volume_customization() {
        // 返回/音量±现在属于可配置按键；左键也必须保留。
        let mut mappings = ButtonMappings::default();
        let single_escape = ButtonActions {
            single: ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Escape]),
            },
            ..ButtonActions::default()
        };
        mappings
            .actions
            .insert(RemoteButton::Left, single_escape.clone());
        for button in [
            RemoteButton::Back,
            RemoteButton::VolumeUp,
            RemoteButton::VolumeDown,
        ] {
            mappings.actions.insert(button, single_escape.clone());
        }
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::LeftWindows, KeyCode::D]),
                },
                ..ButtonActions::default()
            },
        );
        let normalized = mappings.normalized().unwrap();
        assert!(
            normalized.actions.contains_key(&RemoteButton::Left),
            "左键映射必须保留"
        );
        for button in [
            RemoteButton::Back,
            RemoteButton::VolumeUp,
            RemoteButton::VolumeDown,
        ] {
            assert!(
                normalized.actions.contains_key(&button),
                "{button:?} 自定义必须保留"
            );
        }
        assert!(normalized.actions.contains_key(&RemoteButton::Tv));
        assert_eq!(
            normalized.mapped_mask(),
            (1u64 << RemoteButton::Left.ordinal())
                | (1u64 << RemoteButton::Tv.ordinal())
                | (1u64 << RemoteButton::Back.ordinal())
                | (1u64 << RemoteButton::VolumeUp.ordinal())
                | (1u64 << RemoteButton::VolumeDown.ordinal())
        );
    }

    #[test]
    fn focus_profiles_round_trip_and_legacy_configs_default_to_empty() {
        // 旧配置（无 focusProfiles 字段）→ 空映射，不报错
        let legacy: ButtonMappings =
            serde_json::from_str(r#"{"enabled":true,"actions":{},"applications":[]}"#).unwrap();
        assert!(legacy.focus_profiles.is_empty());

        // 新字段往返
        let mut mappings = ButtonMappings::default();
        mappings.focus_profiles.insert(
            "notepad".to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::AppShortcut,
                shortcut: Some(KeyChord {
                    keys: vec![KeyCode::RightAlt],
                }),
                recorded: None,
                point: None,
            },
        );
        let json = serde_json::to_string(&mappings).unwrap();
        assert!(json.contains("focusProfiles"), "新字段必须落盘：{json}");
        let parsed: ButtonMappings = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.focus_profiles, mappings.focus_profiles);

        // 空映射不写出字段（与既有配置文件保持最小 diff）
        let empty_json = serde_json::to_string(&ButtonMappings::default()).unwrap();
        assert!(!empty_json.contains("focusProfiles"));
    }

    #[test]
    fn normalized_keeps_focus_profiles_even_without_payload() {
        let mut mappings = ButtonMappings::default();
        mappings.focus_profiles.insert(
            "wechat".to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::RecordedElement,
                shortcut: None,
                recorded: Some(crate::focus::RecordedFocusTarget {
                    control_type: "Edit".to_owned(),
                    automation_id: "chat-input".to_owned(),
                    ..Default::default()
                }),
                point: None,
            },
        );
        // 选了策略但还没录快捷键：策略必须保留（2026-10-15 现场"按钮点不动"），
        // 否则保存回读后选中态退回「只打开应用」。
        mappings.focus_profiles.insert(
            "bad-target".to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::AppShortcut,
                ..Default::default()
            },
        );

        let normalized = mappings.normalized().unwrap();
        assert!(
            normalized.focus_profiles.contains_key("wechat"),
            "合法档案必须保留"
        );
        assert!(
            normalized.focus_profiles.contains_key("bad-target"),
            "已选策略必须保留，只有载荷为空"
        );
        assert_eq!(
            normalized
                .focus_profiles
                .get("bad-target")
                .map(|profile| profile.strategy),
            Some(crate::focus::FocusStrategy::AppShortcut)
        );
        assert!(normalized
            .focus_profiles
            .get("bad-target")
            .is_some_and(|profile| profile.shortcut.is_none()));
    }

    fn shortcut(keys: &[KeyCode]) -> ButtonAction {
        ButtonAction::Shortcut { chord: chord(keys) }
    }

    fn actions_with(single: ButtonAction, hold_repeat: Option<ButtonTrigger>) -> ButtonActions {
        ButtonActions {
            single,
            hold_repeat,
            ..ButtonActions::default()
        }
    }

    #[test]
    fn allows_repeat_matches_the_continuous_action_matrix() {
        for key in [
            KeyCode::Delete,
            KeyCode::Backspace,
            KeyCode::Down,
            KeyCode::A,
            KeyCode::F5,
            KeyCode::MediaPlayPause,
        ] {
            assert!(
                shortcut(&[key]).allows_repeat(),
                "{key:?} 单键动作应可连续执行"
            );
        }
        for keys in [
            vec![KeyCode::Control, KeyCode::C],
            vec![KeyCode::LeftWindows, KeyCode::L],
            vec![KeyCode::Shift, KeyCode::Enter],
            vec![KeyCode::LeftControl],
            vec![KeyCode::RightAlt],
        ] {
            assert!(!shortcut(&keys).allows_repeat(), "{keys:?} 不应可连续执行");
        }
        assert!(ButtonAction::Scroll {
            direction: ScrollDirection::Up,
            steps: 3
        }
        .allows_repeat());
        assert!(ButtonAction::MouseMove {
            direction: MoveDirection::Right,
            distance: 40
        }
        .allows_repeat());
        assert!(!ButtonAction::MouseClick {
            kind: MouseClickKind::Left
        }
        .allows_repeat());
        assert!(!ButtonAction::OpenApp {
            target: "wechat".to_owned()
        }
        .allows_repeat());
        assert!(!ButtonAction::FocusInput.allows_repeat());
        assert!(!ButtonAction::Disabled.allows_repeat());
        assert!(ButtonAction::PageUp.allows_repeat());
        assert!(ButtonAction::PageDown.allows_repeat());
        assert!(!ButtonAction::ScrollToTop.allows_repeat());
        assert!(!ButtonAction::ScrollToBottom.allows_repeat());
        assert!(!ButtonAction::Unsupported(UnsupportedAction {
            action_type: "future_action".to_owned(),
            raw_json: "{\"type\":\"future_action\"}".to_owned(),
        })
        .allows_repeat());
        // 应用切换器会话内每次触发只前进一项；按住连发等价于连续 Tab。
        assert!(ButtonAction::AppSwitcher.allows_repeat());
    }

    #[test]
    fn app_switcher_action_round_trips_with_current_schema() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            actions_with(ButtonAction::AppSwitcher, None),
        );
        let json = serde_json::to_string(&mappings).unwrap();
        assert!(json.contains("\"type\":\"app_switcher\""), "{json}");
        assert!(
            json.contains(&format!(
                "\"schemaVersion\":{BUTTON_MAPPINGS_SCHEMA_VERSION}"
            )),
            "{json}"
        );
        let decoded: ButtonMappings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.action_for(RemoteButton::Tv, ButtonTrigger::Single),
            ButtonAction::AppSwitcher
        );
        let normalized = decoded.normalized().unwrap();
        assert_eq!(
            normalized.action_for(RemoteButton::Tv, ButtonTrigger::Single),
            ButtonAction::AppSwitcher
        );
        assert_eq!(BUTTON_MAPPINGS_SCHEMA_VERSION, 9);
    }

    #[test]
    fn toggle_dark_mode_action_round_trips_and_disallows_repeat() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            actions_with(ButtonAction::ToggleDarkMode, None),
        );
        let json = serde_json::to_string(&mappings).unwrap();
        assert!(json.contains("\"type\":\"toggle_dark_mode\""), "{json}");
        let decoded: ButtonMappings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.action_for(RemoteButton::Tv, ButtonTrigger::Single),
            ButtonAction::ToggleDarkMode
        );
        let normalized = decoded.normalized().unwrap();
        assert_eq!(
            normalized.action_for(RemoteButton::Tv, ButtonTrigger::Single),
            ButtonAction::ToggleDarkMode
        );
        assert!(!ButtonAction::ToggleDarkMode.allows_repeat());
    }

    #[test]
    fn scroll_regions_round_trip_and_invalid_entries_are_dropped() {
        let mut mappings = ButtonMappings::default();
        mappings.scroll_regions.insert(
            "notepad".to_owned(),
            crate::scroll_region::ScrollRegionTarget {
                control_type: "Pane".to_owned(),
                automation_id: "ScrollViewer".to_owned(),
                class_name: "ScrollViewer".to_owned(),
                normalized_rect: None,
            },
        );
        mappings.scroll_regions.insert(
            "chrome".to_owned(),
            crate::scroll_region::ScrollRegionTarget {
                control_type: String::new(),
                ..Default::default()
            },
        );
        let json = serde_json::to_string(&mappings).unwrap();
        assert!(json.contains("\"scrollRegions\""), "{json}");
        let decoded: ButtonMappings = serde_json::from_str(&json).unwrap();
        // 反序列化只保形；normalized() 才丢弃无效档案（与 focusProfiles 同口径）。
        assert_eq!(decoded.scroll_regions.len(), 2);
        assert_eq!(
            decoded.scroll_regions.get("notepad").unwrap().automation_id,
            "ScrollViewer"
        );
        let normalized = decoded.normalized().unwrap();
        assert_eq!(normalized.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);
        assert_eq!(normalized.scroll_regions.len(), 1);
    }

    #[test]
    fn profile_overlay_promotes_only_alt_tab_shortcuts() {
        assert!(chord(&[KeyCode::Alt, KeyCode::Tab]).is_alt_tab());
        assert!(chord(&[KeyCode::LeftAlt, KeyCode::Tab]).is_alt_tab());
        assert!(chord(&[KeyCode::RightAlt, KeyCode::Tab]).is_alt_tab());
        assert!(!chord(&[KeyCode::Control, KeyCode::Tab]).is_alt_tab());
        assert!(!chord(&[KeyCode::Alt, KeyCode::Shift, KeyCode::Tab]).is_alt_tab());

        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Alt, KeyCode::Tab]),
                },
                ..ButtonActions::default()
            },
        );
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Control, KeyCode::Tab]),
                },
                ..ButtonActions::default()
            },
        );
        let promoted = mappings.promote_app_switcher_shortcuts();
        assert_eq!(
            promoted.action_for(RemoteButton::Tv, ButtonTrigger::Single),
            ButtonAction::AppSwitcher
        );
        assert_eq!(
            promoted.action_for(RemoteButton::Back, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Control, KeyCode::Tab]),
            }
        );
    }

    #[test]
    fn modifier_identity_covers_every_modifier_alias() {
        for key in [
            KeyCode::Control,
            KeyCode::LeftControl,
            KeyCode::RightControl,
            KeyCode::Shift,
            KeyCode::LeftShift,
            KeyCode::RightShift,
            KeyCode::Alt,
            KeyCode::LeftAlt,
            KeyCode::RightAlt,
            KeyCode::LeftWindows,
            KeyCode::RightWindows,
        ] {
            assert!(key.is_modifier(), "{key:?} 应识别为修饰键");
        }
        for key in [KeyCode::Delete, KeyCode::A, KeyCode::Left, KeyCode::F5] {
            assert!(!key.is_modifier(), "{key:?} 不是修饰键");
        }
    }

    #[test]
    fn hold_repeat_serializes_camel_case_with_schema_version() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Back,
            actions_with(shortcut(&[KeyCode::Delete]), Some(ButtonTrigger::Single)),
        );
        let json = serde_json::to_string(&mappings).unwrap();
        assert!(
            json.contains(&format!(
                "\"schemaVersion\":{BUTTON_MAPPINGS_SCHEMA_VERSION}"
            )),
            "版本必须落盘：{json}"
        );
        assert!(
            json.contains("\"holdRepeat\":\"single\""),
            "开关必须落盘：{json}"
        );
        let decoded: ButtonMappings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, mappings);

        // 关闭状态不写字段（与既有配置保持最小 diff），读回仍是 None。
        let mut off = ButtonMappings::default();
        off.actions.insert(
            RemoteButton::Back,
            actions_with(shortcut(&[KeyCode::Delete]), None),
        );
        let off_json = serde_json::to_string(&off).unwrap();
        assert!(!off_json.contains("holdRepeat"), "关闭不落字段：{off_json}");
        let decoded: ButtonMappings = serde_json::from_str(&off_json).unwrap();
        assert_eq!(decoded.actions(RemoteButton::Back).hold_repeat, None);
    }

    #[test]
    fn directional_hold_serializes_and_normalizes_for_supported_buttons() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: shortcut(&[KeyCode::Left]),
                directional_hold: Some(DirectionalHold::Single),
                ..ButtonActions::default()
            },
        );
        let json = serde_json::to_string(&mappings).unwrap();
        assert!(
            json.contains("\"directionalHold\":\"single\""),
            "方向键按住必须落盘：{json}"
        );
        let decoded: ButtonMappings = serde_json::from_str(&json).unwrap();
        assert_eq!(
            decoded.actions(RemoteButton::Left).directional_hold,
            Some(DirectionalHold::Single)
        );
        assert_eq!(
            decoded.normalized().unwrap(),
            mappings.normalized().unwrap()
        );

        let mut volume_up = ButtonMappings::default();
        volume_up.actions.insert(
            RemoteButton::VolumeUp,
            ButtonActions {
                single: ButtonAction::MouseClick {
                    kind: MouseClickKind::Left,
                },
                long: shortcut(&[KeyCode::Right]),
                directional_hold: Some(DirectionalHold::Long),
                ..ButtonActions::default()
            },
        );
        assert!(volume_up.normalized().is_ok());

        let mut volume_down = ButtonMappings::default();
        volume_down.actions.insert(
            RemoteButton::VolumeDown,
            ButtonActions {
                single: ButtonAction::MouseClick {
                    kind: MouseClickKind::Left,
                },
                long: shortcut(&[KeyCode::Left]),
                directional_hold: Some(DirectionalHold::Long),
                ..ButtonActions::default()
            },
        );
        assert!(volume_down.normalized().is_ok());

        let mut wrong_button = ButtonMappings::default();
        wrong_button.actions.insert(
            RemoteButton::Up,
            ButtonActions {
                single: shortcut(&[KeyCode::Up]),
                directional_hold: Some(DirectionalHold::Single),
                ..ButtonActions::default()
            },
        );
        assert!(wrong_button.normalized().is_err());

        let mut wrong_action = ButtonMappings::default();
        wrong_action.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: shortcut(&[KeyCode::Backspace]),
                directional_hold: Some(DirectionalHold::Single),
                ..ButtonActions::default()
            },
        );
        assert!(wrong_action.normalized().is_err());
    }

    #[test]
    fn legacy_files_migrate_hold_repeat_from_the_old_auto_repeat_rule() {
        // 旧版 button-mappings.json（无 schemaVersion / holdRepeat）。
        let legacy = serde_json::json!({
            "actions": {
                "back": { "single": { "type": "shortcut", "chord": { "keys": ["delete"] } }, "double": { "type": "disabled" }, "long": { "type": "disabled" } },
                "up": { "single": { "type": "shortcut", "chord": { "keys": ["up"] } }, "double": { "type": "disabled" }, "long": { "type": "disabled" } },
                "ok": { "single": { "type": "shortcut", "chord": { "keys": ["enter"] } }, "double": { "type": "disabled" }, "long": { "type": "disabled" } },
                "left": { "single": { "type": "shortcut", "chord": { "keys": ["control", "c"] } }, "double": { "type": "disabled" }, "long": { "type": "disabled" } },
                "down": { "single": { "type": "shortcut", "chord": { "keys": ["down"] } }, "double": { "type": "shortcut", "chord": { "keys": ["space"] } }, "long": { "type": "disabled" } },
                "menu": { "single": { "type": "shortcut", "chord": { "keys": ["escape"] } }, "double": { "type": "disabled" }, "long": { "type": "shortcut", "chord": { "keys": ["enter"] } } }
            }
        });
        let migrated = serde_json::from_value::<ButtonMappings>(legacy)
            .unwrap()
            .migrate_legacy_hold_repeat()
            .normalized()
            .unwrap();
        assert_eq!(migrated.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);
        assert_eq!(
            migrated.actions(RemoteButton::Back).hold_repeat,
            Some(ButtonTrigger::Single),
            "返回键=删除：旧版会自动连发，迁移为显式开启"
        );
        assert_eq!(
            migrated.actions(RemoteButton::Up).hold_repeat,
            Some(ButtonTrigger::Single)
        );
        assert_eq!(
            migrated.actions(RemoteButton::Ok).hold_repeat,
            None,
            "OK 不属于历史自动连发键，迁移不改变老行为"
        );
        assert_eq!(
            migrated.actions(RemoteButton::Left).hold_repeat,
            None,
            "组合键不可连续"
        );
        assert_eq!(
            migrated.actions(RemoteButton::Down).hold_repeat,
            None,
            "有双击不迁移"
        );
        assert_eq!(
            migrated.actions(RemoteButton::Menu).hold_repeat,
            None,
            "有长按不迁移"
        );
    }

    #[test]
    fn explicit_hold_repeat_is_not_re_migrated() {
        // 版本 1、显式关闭：再次加载不得被重新打开。
        let json = serde_json::json!({
            "schemaVersion": 1,
            "actions": {
                "back": { "single": { "type": "shortcut", "chord": { "keys": ["delete"] } }, "double": { "type": "disabled" }, "long": { "type": "disabled" } }
            }
        });
        let mappings = serde_json::from_value::<ButtonMappings>(json)
            .unwrap()
            .migrate_legacy_hold_repeat()
            .normalized()
            .unwrap();
        assert_eq!(
            mappings.actions(RemoteButton::Back).hold_repeat,
            None,
            "版本 1 的显式关闭不得被重新打开"
        );

        // 版本 1 且显式开启：原样保留。
        let json = serde_json::json!({
            "schemaVersion": 1,
            "actions": {
                "back": { "single": { "type": "shortcut", "chord": { "keys": ["delete"] } }, "double": { "type": "disabled" }, "long": { "type": "disabled" }, "holdRepeat": "single" }
            }
        });
        let mappings = serde_json::from_value::<ButtonMappings>(json)
            .unwrap()
            .migrate_legacy_hold_repeat()
            .normalized()
            .unwrap();
        assert_eq!(
            mappings.actions(RemoteButton::Back).hold_repeat,
            Some(ButtonTrigger::Single)
        );
    }

    #[test]
    fn legacy_preset_focus_profiles_clear_defaults_but_keep_learned_assets() {
        let json = serde_json::json!({
            "schemaVersion": 2,
            "focusProfiles": {
                "chrome": { "strategy": "auto_composer" },
                "notepad": { "strategy": "recorded_element", "recorded": { "controlType": "Edit", "automationId": "editor", "className": "RichEdit" } },
                "qq": { "strategy": "app_shortcut", "shortcut": { "keys": ["left_control", "q"] } },
                "C:\\Tools\\Example.exe": { "strategy": "app_shortcut", "shortcut": { "keys": ["left_control", "k"] } }
            }
        });
        let migrated = serde_json::from_value::<ButtonMappings>(json)
            .unwrap()
            .migrate_preset_focus_profiles()
            .normalized()
            .unwrap();
        assert_eq!(migrated.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);
        assert!(!migrated.focus_profiles.contains_key("chrome"));
        assert_eq!(
            migrated.focus_profiles["notepad"].strategy,
            crate::focus::FocusStrategy::RecordedElement
        );
        assert!(migrated.focus_profiles["notepad"].recorded.is_some());
        assert_eq!(
            migrated.focus_profiles["qq"].strategy,
            crate::focus::FocusStrategy::AppShortcut
        );
        assert!(migrated
            .focus_profiles
            .contains_key("C:\\Tools\\Example.exe"));

        // 迁移只做一次：已盖章为 v3 的档案再次经过迁移不会清掉学习记录。
        let again = migrated
            .clone()
            .migrate_preset_focus_profiles()
            .normalized()
            .unwrap();
        assert!(again.focus_profiles.contains_key("notepad"));
    }

    #[test]
    fn run_macro_wire_is_camel_case_and_not_repeatable() {
        let action = ButtonAction::RunMacro {
            macro_id: "macro.abcdef".to_owned(),
            macro_version: "1.0.0".to_owned(),
        };
        let json = serde_json::to_value(&action).unwrap();
        assert_eq!(json["type"], "run_macro");
        assert_eq!(json["macroId"], "macro.abcdef");
        assert_eq!(json["macroVersion"], "1.0.0");
        let decoded: ButtonAction = serde_json::from_value(json).unwrap();
        assert_eq!(decoded, action);
        assert!(!action.allows_repeat(), "组合动作不可连发");
        // 版本缺省（旧代码写入的绑定）可读。
        let legacy: ButtonAction = serde_json::from_value(
            serde_json::json!({"type": "run_macro", "macroId": "macro.abcdef"}),
        )
        .unwrap();
        assert_eq!(
            legacy,
            ButtonAction::RunMacro {
                macro_id: "macro.abcdef".to_owned(),
                macro_version: String::new(),
            }
        );
    }

    #[test]
    fn deleting_a_macro_clears_only_its_button_bindings() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Home,
            ButtonActions {
                single: ButtonAction::RunMacro {
                    macro_id: "macro.delete1".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                long: ButtonAction::RunMacro {
                    macro_id: "macro.keep001".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                hold_repeat: Some(ButtonTrigger::Single),
                ..ButtonActions::default()
            },
        );
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                double: ButtonAction::RunMacro {
                    macro_id: "macro.delete1".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                ..ButtonActions::default()
            },
        );

        let cleared = clear_macro_references(&mut mappings, "macro.delete1");
        assert_eq!(cleared, 2, "两个槽位引用同一动作");

        let home = &mappings.actions[&RemoteButton::Home];
        assert_eq!(
            home.single,
            ButtonAction::Disabled,
            "被删动作的槽位改成未设置"
        );
        assert_eq!(
            home.hold_repeat, None,
            "连发开关指向的槽位被清空时必须一并关掉"
        );
        assert!(
            matches!(home.long, ButtonAction::RunMacro { ref macro_id, .. } if macro_id == "macro.keep001"),
            "其它动作不受影响"
        );
        assert_eq!(
            mappings.actions[&RemoteButton::Ok].double,
            ButtonAction::Disabled
        );
    }

    #[test]
    fn macro_reference_report_lists_buttons_and_nesting() {
        use sayall_core::macros::{
            MacroAction, MacroDefinition, MacroParameters, MacroStep, MACRO_SCHEMA_VERSION,
        };
        let step = |action: MacroAction, nested: Option<&str>| MacroStep {
            step_id: "step.01".to_owned(),
            action,
            timeout_ms: None,
            parameters: MacroParameters {
                nested_macro_id: nested.map(str::to_owned),
                ..Default::default()
            },
        };
        let definitions = vec![
            MacroDefinition {
                schema_version: MACRO_SCHEMA_VERSION.to_owned(),
                macro_id: "macro.delete1".to_owned(),
                version: "1.0.0".to_owned(),
                name: "被删的动作".to_owned(),
                summary: None,
                steps: vec![step(MacroAction::OpenUrl, None)],
                repeat_count: 1,
            },
            MacroDefinition {
                schema_version: MACRO_SCHEMA_VERSION.to_owned(),
                macro_id: "macro.parent1".to_owned(),
                version: "1.0.0".to_owned(),
                name: "父动作".to_owned(),
                summary: None,
                steps: vec![step(MacroAction::RunMacro, Some("macro.delete1"))],
                repeat_count: 1,
            },
        ];
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Home,
            ButtonActions {
                single: ButtonAction::RunMacro {
                    macro_id: "macro.delete1".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                ..ButtonActions::default()
            },
        );

        let report = collect_macro_references("macro.delete1", &definitions, &mappings);
        assert_eq!(
            report.buttons,
            vec![MacroButtonReference {
                button: "home".to_owned(),
                trigger: "single".to_owned(),
            }]
        );
        assert_eq!(report.nested_in, vec!["父动作".to_owned()]);

        // 没有引用的动作：两项都为空（确认弹窗不显示影响段落）。
        let empty = collect_macro_references("macro.none999", &definitions, &mappings);
        assert!(empty.buttons.is_empty());
        assert!(empty.nested_in.is_empty());
    }

    #[test]
    fn normalized_rejects_invalid_macro_reference() {
        // 空 / 过短 / 非法字符 / 控制字符的引用一律拒绝。
        for macro_id in ["", "a", "macro!!", "macro.abcdef\u{7}"] {
            let mut mappings = ButtonMappings::default();
            mappings.actions.insert(
                RemoteButton::Home,
                ButtonActions {
                    single: ButtonAction::RunMacro {
                        macro_id: macro_id.to_owned(),
                        macro_version: "1.0.0".to_owned(),
                    },
                    ..ButtonActions::default()
                },
            );
            assert!(mappings.normalized().is_err(), "macro_id={macro_id:?}");
        }
        // 合法引用通过（引用是否存在由执行期解析）。
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Home,
            ButtonActions {
                single: ButtonAction::RunMacro {
                    macro_id: "macro.abcdef".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        assert!(mappings.normalized().is_ok());
        // 组合动作不可作为「按住连续触发」目标。
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::RunMacro {
                    macro_id: "macro.abcdef".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                hold_repeat: Some(ButtonTrigger::Single),
                ..ButtonActions::default()
            },
        );
        assert!(mappings.normalized().is_err());
    }

    #[test]
    fn normalized_rejects_invalid_hold_repeat_combinations() {
        let with_actions = |button: RemoteButton, actions: ButtonActions| {
            let mut mappings = ButtonMappings::default();
            mappings.actions.insert(button, actions);
            mappings
        };
        let cases: Vec<(&str, ButtonMappings)> = vec![
            (
                "双击槽位",
                with_actions(
                    RemoteButton::Back,
                    ButtonActions {
                        double: shortcut(&[KeyCode::Space]),
                        hold_repeat: Some(ButtonTrigger::Double),
                        ..ButtonActions::default()
                    },
                ),
            ),
            (
                "单击未配置",
                with_actions(
                    RemoteButton::Back,
                    ButtonActions {
                        hold_repeat: Some(ButtonTrigger::Single),
                        ..ButtonActions::default()
                    },
                ),
            ),
            (
                "单击与长按互斥",
                with_actions(
                    RemoteButton::Back,
                    ButtonActions {
                        single: shortcut(&[KeyCode::Delete]),
                        long: shortcut(&[KeyCode::Backspace]),
                        hold_repeat: Some(ButtonTrigger::Single),
                        ..ButtonActions::default()
                    },
                ),
            ),
            (
                "组合键不可连续",
                with_actions(
                    RemoteButton::Back,
                    ButtonActions {
                        single: shortcut(&[KeyCode::Control, KeyCode::C]),
                        hold_repeat: Some(ButtonTrigger::Single),
                        ..ButtonActions::default()
                    },
                ),
            ),
            (
                "长按未配置",
                with_actions(
                    RemoteButton::Back,
                    ButtonActions {
                        hold_repeat: Some(ButtonTrigger::Long),
                        ..ButtonActions::default()
                    },
                ),
            ),
            (
                "长按动作不可连续",
                with_actions(
                    RemoteButton::Back,
                    ButtonActions {
                        long: ButtonAction::OpenApp {
                            target: "wechat".to_owned(),
                        },
                        hold_repeat: Some(ButtonTrigger::Long),
                        ..ButtonActions::default()
                    },
                ),
            ),
        ];
        for (name, mappings) in cases {
            assert!(mappings.normalized().is_err(), "{name} 必须被拒绝");
        }

        // 合法组合：单击=删除 + 开关=单击；长按=退格 + 开关=长按。
        let ok_single = with_actions(
            RemoteButton::Back,
            ButtonActions {
                single: shortcut(&[KeyCode::Delete]),
                hold_repeat: Some(ButtonTrigger::Single),
                ..ButtonActions::default()
            },
        );
        assert!(ok_single.normalized().is_ok());
        let ok_long = with_actions(
            RemoteButton::Back,
            ButtonActions {
                long: shortcut(&[KeyCode::Backspace]),
                hold_repeat: Some(ButtonTrigger::Long),
                ..ButtonActions::default()
            },
        );
        assert!(ok_long.normalized().is_ok());
    }

    /// 旧构建读到更高结构版本：已知动作照常执行，未知动作与未知字段原样
    /// 保留，版本号不降级；这样降级/同版本换装不会再把整份配置判为不可读。
    #[test]
    fn future_schema_version_is_read_and_preserved_with_unknown_actions() {
        let json = serde_json::json!({
            "schemaVersion": 99,
            "enabled": true,
            "actions": {
                "up": {
                    "single": {
                        "type": "future_action",
                        "foo": 1,
                        "nested": { "bar": true }
                    },
                    "double": { "type": "disabled" },
                    "long": { "type": "disabled" },
                    "holdRepeat": "single",
                    "futureCellField": "keep"
                },
                "down": {
                    "single": {
                        "type": "shortcut",
                        "chord": { "keys": ["delete"] },
                        "futureActionField": { "nested": true }
                    },
                    "double": { "type": "disabled" },
                    "long": { "type": "disabled" }
                }
            },
            "futureTopLevel": { "nested": true }
        });
        let mappings = serde_json::from_value::<ButtonMappings>(json).unwrap();
        let normalized = mappings.normalized().unwrap();
        assert_eq!(normalized.schema_version, 99);
        assert!(matches!(
            normalized.actions(RemoteButton::Up).single,
            ButtonAction::Unsupported(_)
        ));
        assert_eq!(
            normalized.actions(RemoteButton::Down).single,
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Delete]
                }
            }
        );
        assert_eq!(
            normalized.actions(RemoteButton::Up).hold_repeat,
            Some(ButtonTrigger::Single)
        );
        assert_eq!(
            normalized
                .actions(RemoteButton::Up)
                .extra
                .get("futureCellField")
                .map(|value| value.0.as_str()),
            Some("\"keep\"")
        );
        assert_eq!(
            normalized
                .extra
                .get("futureTopLevel")
                .map(|value| value.0.as_str()),
            Some("{\"nested\":true}")
        );

        let encoded = serde_json::to_value(&normalized).unwrap();
        assert_eq!(encoded["schemaVersion"].as_u64(), Some(99));
        assert_eq!(encoded["futureTopLevel"]["nested"].as_bool(), Some(true));
        assert_eq!(
            encoded["actions"]["up"]["single"]["type"].as_str(),
            Some("future_action")
        );
        assert_eq!(encoded["actions"]["up"]["single"]["foo"].as_u64(), Some(1));
        assert_eq!(
            encoded["actions"]["up"]["single"]["nested"]["bar"].as_bool(),
            Some(true)
        );
        assert_eq!(
            encoded["actions"]["up"]["futureCellField"].as_str(),
            Some("keep")
        );
        // 已知动作内部的未知字段也必须 round-trip，而不是只在
        // 未知动作/单元格字段上保留（2026-11-11 评审 P1）。
        assert_eq!(
            encoded["actions"]["down"]["single"]["futureActionField"]["nested"].as_bool(),
            Some(true)
        );
        let decoded: ButtonMappings = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, normalized);
    }

    /// 旧式单动作形状（actions.up 直接是一个 ButtonAction）也要保留
    /// 已知动作内部的新增字段。
    #[test]
    fn legacy_single_action_unknown_fields_round_trip() {
        let mappings: ButtonMappings = serde_json::from_str(
            r#"{"enabled":true,"actions":{"up":{"type":"shortcut","chord":{"keys":["delete"]},"futureActionField":1}}}"#,
        )
        .unwrap();
        assert_eq!(
            mappings
                .actions(RemoteButton::Up)
                .action_extras
                .get(&ButtonTrigger::Single)
                .and_then(|extras| extras.get("futureActionField"))
                .map(|value| value.0.as_str()),
            Some("1")
        );
        let encoded = serde_json::to_value(&mappings).unwrap();
        assert_eq!(
            encoded["actions"]["up"]["single"]["futureActionField"].as_u64(),
            Some(1)
        );
    }

    /// 更高版本的新长按动作与旧版 holdRepeat=single 并存时，不能因为
    /// “未知长按 != Disabled”就把整份配置判无效（2026-11-11 评审 P1）。
    #[test]
    fn unknown_long_action_does_not_reject_single_hold_repeat() {
        let json = serde_json::json!({
            "schemaVersion": 9,
            "enabled": true,
            "actions": {
                "up": {
                    "single": {
                        "type": "shortcut",
                        "chord": { "keys": ["delete"] }
                    },
                    "double": { "type": "disabled" },
                    "long": { "type": "future_long_action" },
                    "holdRepeat": "single"
                }
            }
        });
        let normalized = serde_json::from_value::<ButtonMappings>(json)
            .unwrap()
            .normalized()
            .expect("未知长按动作不应让整份配置加载失败");
        assert_eq!(
            normalized.actions(RemoteButton::Up).hold_repeat,
            Some(ButtonTrigger::Single)
        );
        assert!(matches!(
            normalized.actions(RemoteButton::Up).long,
            ButtonAction::Unsupported(_)
        ));
    }

    /// 放行未知长按只针对“长按冲突”本身；holdRepeat 指向空槽或不可重复
    /// 动作时仍必须判无效（评审 P1）。
    #[test]
    fn unknown_long_action_does_not_hide_invalid_single_hold_repeat() {
        for single in [
            serde_json::json!({"type": "disabled"}),
            serde_json::json!({
                "type": "shortcut",
                "chord": { "keys": ["control", "c"] }
            }),
        ] {
            let json = serde_json::json!({
                "schemaVersion": 9,
                "enabled": true,
                "actions": {
                    "up": {
                        "single": single,
                        "double": { "type": "disabled" },
                        "long": { "type": "future_long_action" },
                        "holdRepeat": "single"
                    }
                }
            });
            assert!(
                serde_json::from_value::<ButtonMappings>(json)
                    .unwrap()
                    .normalized()
                    .is_err(),
                "holdRepeat 指向空槽或不可重复动作时必须判无效"
            );
        }
    }

    /// 未知按键名（更高版本新增按键）只保留自己，不阻断整份配置加载；
    /// 写回时原样保留在 actions 中（2026-12-04 用户反馈：一处问题整体丢失）。
    #[test]
    fn unknown_button_names_are_kept_without_blocking_load() {
        let json = r#"{"schemaVersion":8,"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}},"air_mouse":{"single":{"type":"future_action","speed":3},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#;
        let decoded: ButtonMappings = serde_json::from_str(json).unwrap();
        assert_eq!(decoded.actions.len(), 1, "已知按键必须正常加载");
        assert!(matches!(
            decoded.action_for(RemoteButton::Back, ButtonTrigger::Single),
            ButtonAction::Shortcut { .. }
        ));
        assert_eq!(decoded.unparsed_actions.len(), 1, "未知按键必须原样保留");

        let encoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(
            encoded["actions"]["air_mouse"]["single"]["type"].as_str(),
            Some("future_action")
        );
        let roundtrip: ButtonMappings = serde_json::from_value(encoded).unwrap();
        assert_eq!(roundtrip.unparsed_actions.len(), 1, "写回后再次加载仍保留");
    }

    /// 已知动作类型但字段损坏（如 shortcut 缺 chord、槽位是字符串）只影响
    /// 这一格：保留为不可执行的 Unsupported，其它按键照常加载并写回原文。
    #[test]
    fn broken_known_action_slots_are_preserved_as_unsupported() {
        let json = r#"{"enabled":true,"actions":{"back":{"single":{"type":"shortcut"},"double":"garbage","long":{"type":"disabled"}},"ok":{"single":{"type":"shortcut","chord":{"keys":["enter"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#;
        let decoded: ButtonMappings = serde_json::from_str(json).unwrap();
        assert!(matches!(
            decoded.actions(RemoteButton::Back).single,
            ButtonAction::Unsupported(_)
        ));
        assert!(matches!(
            decoded.actions(RemoteButton::Back).double,
            ButtonAction::Unsupported(_)
        ));
        assert_eq!(
            decoded.action_for(RemoteButton::Ok, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Enter])
            },
            "其它按键必须照常加载"
        );
        let encoded = serde_json::to_value(&decoded).unwrap();
        assert!(encoded["actions"]["back"]["single"].get("chord").is_none());
        assert_eq!(
            encoded["actions"]["back"]["single"]["type"].as_str(),
            Some("shortcut")
        );
        assert_eq!(
            encoded["actions"]["back"]["double"].as_str(),
            Some("garbage")
        );
    }

    /// 损坏的开关值（holdRepeat / okContextClick）按关闭处理，但原文保留，
    /// 更高版本读回时仍能用。
    #[test]
    fn invalid_cell_switches_fall_back_and_are_preserved() {
        let json = r#"{"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"},"holdRepeat":"triple","okContextClick":"yes"}}}"#;
        let decoded: ButtonMappings = serde_json::from_str(json).unwrap();
        let actions = decoded.actions(RemoteButton::Back);
        assert_eq!(actions.hold_repeat, None);
        assert!(!actions.ok_context_click);
        assert_eq!(
            actions.single,
            ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Delete])
            }
        );
        let encoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(
            encoded["actions"]["back"]["holdRepeat"].as_str(),
            Some("triple")
        );
        assert_eq!(
            encoded["actions"]["back"]["okContextClick"].as_str(),
            Some("yes")
        );
    }

    /// 保留的非法开关原文不得覆盖用户随后设置的有效值（评审发现）：
    /// 有效值优先；该开关没有有效值时原文仍写回，未来版本数据不丢。
    #[test]
    fn preserved_switch_raw_does_not_override_valid_user_choice() {
        let mut actions = ButtonActions {
            single: ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Delete]),
            },
            hold_repeat: Some(ButtonTrigger::Single),
            ..ButtonActions::default()
        };
        actions
            .extra
            .insert("holdRepeat".to_owned(), RawJson("\"triple\"".to_owned()));
        actions
            .extra
            .insert("okContextClick".to_owned(), RawJson("\"yes\"".to_owned()));
        let encoded = serde_json::to_value(&actions).unwrap();
        assert_eq!(
            encoded["holdRepeat"].as_str(),
            Some("single"),
            "用户刚设置的有效值必须优先"
        );
        assert_eq!(
            encoded["okContextClick"].as_str(),
            Some("yes"),
            "没有有效值的开关仍保留原文"
        );

        actions.hold_repeat = None;
        let encoded = serde_json::to_value(&actions).unwrap();
        assert_eq!(
            encoded["holdRepeat"].as_str(),
            Some("triple"),
            "关闭后保留的原文必须写回"
        );
    }

    /// 单元格缺失/为 null 的触发槽位按「未设置」加载，不影响其它槽位。
    #[test]
    fn missing_or_null_trigger_slots_default_to_disabled() {
        let json = r#"{"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"long":null}}}"#;
        let decoded: ButtonMappings = serde_json::from_str(json).unwrap();
        let actions = decoded.actions(RemoteButton::Back);
        assert_eq!(actions.double, ButtonAction::Disabled);
        assert_eq!(actions.long, ButtonAction::Disabled);
        assert_eq!(
            actions.single,
            ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Delete])
            }
        );
    }

    /// 单个坏档案/坏应用条目不会让整份配置拒载。
    #[test]
    fn invalid_profiles_and_apps_are_dropped_per_entry() {
        let json = r#"{"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}}},"applications":[{"name":"Good","path":"shell:AppsFolder\\Good!App"},{"name":42,"path":true}],"focusProfiles":{"notepad":{"strategy":"open_only"},"broken":{"strategy":"future_strategy"}},"scrollRegions":{"notepad":{"controlType":"Document","automationId":"RootWebArea"},"bad":"not-an-object"}}"#;
        let decoded: ButtonMappings = serde_json::from_str(json).unwrap();
        assert_eq!(decoded.applications.len(), 1, "坏应用条目只丢弃自己");
        assert_eq!(decoded.focus_profiles.len(), 1);
        assert!(decoded.focus_profiles.contains_key("notepad"));
        assert_eq!(decoded.scroll_regions.len(), 1);
        assert!(
            decoded.actions.contains_key(&RemoteButton::Back),
            "坏档案不得拖垮按键配置"
        );
    }

    /// repaired_for_load：非法和弦/组合动作引用 → Unsupported（可写回），
    /// 越界鼠标量 → 钳制，其余配置原样；修复后严格 normalized 必须通过。
    #[test]
    fn repaired_for_load_keeps_bad_slots_local_and_normalizes() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Control, KeyCode::Control]),
                },
                ..ButtonActions::default()
            },
        );
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::Scroll {
                    direction: ScrollDirection::Down,
                    steps: 0,
                },
                double: ButtonAction::RunMacro {
                    macro_id: "not a macro id".to_owned(),
                    macro_version: "1.0.0".to_owned(),
                },
                long: ButtonAction::MouseMove {
                    direction: MoveDirection::Left,
                    distance: 500,
                },
                ..ButtonActions::default()
            },
        );
        let (repaired, report) = mappings.repaired_for_load();
        assert_eq!(report.invalid_actions, 2);
        assert_eq!(report.clamped_mouse_amounts, 2);
        assert!(matches!(
            repaired.actions(RemoteButton::Back).single,
            ButtonAction::Unsupported(_)
        ));
        assert_eq!(
            repaired.action_for(RemoteButton::Ok, ButtonTrigger::Single),
            ButtonAction::Scroll {
                direction: ScrollDirection::Down,
                steps: 1
            }
        );
        assert!(matches!(
            repaired.actions(RemoteButton::Ok).double,
            ButtonAction::Unsupported(_)
        ));
        assert_eq!(
            repaired.action_for(RemoteButton::Ok, ButtonTrigger::Long),
            ButtonAction::MouseMove {
                direction: MoveDirection::Left,
                distance: MAX_MOUSE_AMOUNT
            }
        );
        repaired.normalized().expect("修复后必须能通过严格校验");
    }

    /// repaired_for_load：非法 holdRepeat / directionalHold 只关掉开关本身，
    /// 三列动作原样保留。
    #[test]
    fn repaired_for_load_clears_invalid_hold_switches() {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Delete]),
                },
                long: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Escape]),
                },
                hold_repeat: Some(ButtonTrigger::Single),
                ..ButtonActions::default()
            },
        );
        mappings.actions.insert(
            RemoteButton::Up,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: chord(&[KeyCode::Up]),
                },
                directional_hold: Some(DirectionalHold::Single),
                ..ButtonActions::default()
            },
        );
        let (repaired, report) = mappings.repaired_for_load();
        assert_eq!(report.cleared_hold_repeat, 1);
        assert_eq!(report.cleared_directional_hold, 1);
        let back = repaired.actions(RemoteButton::Back);
        assert_eq!(back.hold_repeat, None);
        assert_eq!(
            back.single,
            ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Delete])
            }
        );
        assert_eq!(
            back.long,
            ButtonAction::Shortcut {
                chord: chord(&[KeyCode::Escape])
            }
        );
        assert_eq!(repaired.actions(RemoteButton::Up).directional_hold, None);
        repaired.normalized().expect("修复后必须能通过严格校验");
    }

    /// 应用库：坏条目只丢弃它自己。
    #[test]
    fn repaired_for_load_drops_invalid_applications_only() {
        let mut mappings = ButtonMappings::default();
        mappings.applications = vec![
            crate::app_launcher::CustomAppPick {
                name: "Good".to_owned(),
                path: "shell:AppsFolder\\Good!App".to_owned(),
            },
            crate::app_launcher::CustomAppPick {
                name: "Bad".to_owned(),
                path: "not-a-launch-target".to_owned(),
            },
        ];
        let (repaired, report) = mappings.repaired_for_load();
        assert_eq!(report.dropped_applications, 1);
        assert_eq!(repaired.applications.len(), 1);
        assert_eq!(repaired.applications[0].name, "Good");
        repaired.normalized().unwrap();
    }

    #[test]
    fn language_switch_guard_targets_shift_with_ctrl_or_alt() {
        assert!(needs_language_switch_guard(&chord(&[
            KeyCode::LeftShift,
            KeyCode::LeftControl,
            KeyCode::K
        ])));
        assert!(needs_language_switch_guard(&chord(&[
            KeyCode::RightShift,
            KeyCode::LeftAlt,
            KeyCode::E
        ])));
        assert!(!needs_language_switch_guard(&chord(&[
            KeyCode::LeftControl,
            KeyCode::LeftWindows
        ])));
        assert!(!needs_language_switch_guard(&chord(&[
            KeyCode::LeftControl,
            KeyCode::LeftAlt,
            KeyCode::K
        ])));
        assert!(!needs_language_switch_guard(&chord(&[KeyCode::RightAlt])));
    }

    #[test]
    fn guarded_key_up_releases_main_key_before_modifiers() {
        let plan = plan_guarded_key_up(&chord(&[
            KeyCode::LeftShift,
            KeyCode::LeftControl,
            KeyCode::K,
        ]))
        .expect("guard plan");
        assert_eq!(plan.main_keys.len(), 1);
        assert_eq!(plan.main_keys[0].key, KeyCode::K);
        assert!(plan.main_keys[0].is_key_up);
        assert_eq!(
            plan.modifier_keys
                .iter()
                .map(|event| event.key)
                .collect::<Vec<_>>(),
            vec![KeyCode::LeftControl, KeyCode::LeftShift]
        );
        assert!(plan.modifier_keys.iter().all(|event| event.is_key_up));

        let modifier_only =
            plan_guarded_key_up(&chord(&[KeyCode::LeftControl, KeyCode::LeftShift]))
                .expect("modifier-only guard plan");
        assert!(modifier_only.main_keys.is_empty());
        assert_eq!(modifier_only.modifier_keys.len(), 2);
    }

    #[test]
    fn guarded_tap_releases_main_key_before_modifiers_with_neutral_tap() {
        let chord = chord(&[KeyCode::LeftShift, KeyCode::LeftControl, KeyCode::K]);
        let mut batches: Vec<Vec<(KeyCode, bool)>> = Vec::new();
        let mut neutral_calls = 0usize;
        let sent = send_key_tap_guarded_with(
            &chord,
            |events| {
                batches.push(
                    events
                        .iter()
                        .map(|event| (event.key, event.is_key_up))
                        .collect(),
                );
                Ok(events.len())
            },
            || {
                neutral_calls += 1;
                Ok(2)
            },
        )
        .expect("guarded tap");
        assert_eq!(sent, 8);
        assert_eq!(neutral_calls, 1);
        assert_eq!(
            batches,
            vec![
                vec![
                    (KeyCode::LeftShift, false),
                    (KeyCode::LeftControl, false),
                    (KeyCode::K, false),
                ],
                vec![(KeyCode::K, true)],
                vec![(KeyCode::LeftControl, true), (KeyCode::LeftShift, true)],
            ]
        );
    }
}
