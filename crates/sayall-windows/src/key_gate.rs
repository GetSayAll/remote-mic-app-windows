//! 按键映射门控（决策层；LL 钩子 2026-10-05 起由按键宿主进程承载）。
//!
//! 使命：已配置映射的遥控器按键，其原始键入被吞掉（替换语义，对齐 Mac 原版
//! `KeyboardEventSuppressor` 的预测式武装模型），由映射引擎另行注入动作；
//! 未配置映射的按键与物理键盘一律透传。
//!
//! 架构（2026-10-05 修订，根因见
//! Bugs/2026-10-04-ll-hooks-break-in-app-ime-voice.md——"钩子所在进程 ==
//! 前台根窗口进程"会让豆包语音热键失效，因此 LL 钩子必须迁出主进程）：
//! - **决策留驻本模块（主进程），钩子与消息泵在 `crate::key_host` 宿主进程**：
//!   宿主对每条键盘事件同步询问（ASK/VERDICT，见 `handle_host_event`），
//!   本模块用既有状态（原子 + 读线程 thread-local 配对表）裁决吞/放。
//! - 事件顺序：宿主单钩子线程串行发送，主进程单读线程串行处理 → DOWN/UP
//!   配对语义与进程内钩子时代逐条等价。
//! - **LL 钩子吞掉的事件不会再投递给 Raw Input**。因此被吞键盘事件的语义边沿
//!   由门控直接喂给映射引擎（`ButtonEdge`），未被吞的由 Raw Input 监听器喂，
//!   双源汇入引擎的 `ButtonStateMerger` 并集去重。
//! - 归因（遥控器 vs 物理键盘）：钩子事件无设备信息。三条通路：
//!   1. 直接归因族：VK 0xFF 族（厂商键：返回/电源/音量）物理键盘不会产生；
//!      VK_APPS（0x5D 菜单键）与 VK_SLEEP（0x5F 电源键睡眠形态，均
//!      2026-09-06 纳入）物理键盘实际极罕见。三者无需武装直接吞（见
//!      docs/investigations/2026-09-06-left-double-response-arm-deadlock.md
//!      的结构性武装死锁：孤立按压首沿在 60ms 有界等待内无法武装必泄漏）；
//!   2. 常驻抑制族（"遥控器优先"，2026-09-07 用户选定方案 C 落地）：Home/TV
//!      已映射且遥控器在线（`set_remote_connected`，ble.rs 相位提交点同步）
//!      时无需武装直接吞——孤立首按不再泄漏，代价是物理键盘 Home/` 在
//!      遥控器连接期间被接管（用户确认接受；断开连接或取消映射即恢复）；
//!   3. 其余 VK（方向/Enter/音量 VK）需"武装"：Raw Input
//!      监听器观察到该按键的 HID 报文（独立管线，不受键盘 LL 钩子影响）后
//!      武装对应按键；决策在按下沿做 60ms 有界等待（key_suppressor 同款，
//!      覆盖监听线程消息泵的调度延迟）。RIT 先投递 WM_INPUT 再调用钩子，
//!      有界等待是跨线程交接的必要窗口。
//! - 边沿配对防粘键（2026-09-05 会话复盘规则）：DOWN 漏进 OS 则 UP 必放行；
//!   本次按住的所有 DOWN 沿都被吞下才吞对应 UP。
//! - 注入免疫：LLKHF_INJECTED 事件一律放行（自家 SendInput 与其他程序注入）。
//! - 护栏：决策路径内只做原子/短睡眠（有界 60ms），无 IO；配对表为
//!   读线程 thread-local 私有（宿主消息在单一读线程上串行处理）。
//! - 链头 bump：2026-09-27 实证 LL 钩子链为 FIFO（重装只会退向链尾），
//!   钩子只在宿主启动时安装一次，不再有周期性 bump。
//!
//! 与 `key_suppressor`（语音键 F5 会话抑制器）相互独立、并存运行：后者只管
//! ATVV 语音会话期间的 F5，本模块只管已映射按键。

use crate::send_input::KeyCode;
use serde::Serialize;
use std::sync::Arc;

/// 注入事件的「回声」读数（Issue #195，2026-10-08）：一次注入动作之后，
/// 本进程键钩子宿主实际看到的注入事件增量，以及最后一条注入事件的原始字段。
///
/// 语义边界：`count > 0` 只证明事件进了系统输入流并回到本进程宿主钩子，
/// **不证明前台窗口收到了它**（UIPI、链上更早/更晚的第三方钩子、焦点归属
/// 都不在这条读数里）。因此日志用 `result=queued` + `echo_delta`，不再用
/// 「result=ok」暗示成功；前台可见性必须另行真机验证。
///
/// `vk`/`scan`/`flags` 是**最后一条**注入事件的字段，可能来自其他程序的
/// 注入（宿主钩子看得到全系统的注入事件），判读时以 `count` 为主。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InjectedEcho {
    pub count: u64,
    pub vk: u32,
    pub scan: u32,
    pub flags: u32,
}

/// 录入边沿的来源。
///
/// `Real` = 物理按键事件本身；`Injected` = 外部钩子（微信输入法等）在
/// “吞掉物理边沿 + 重放整个组合”后注入的副本。2026-09-27 真机实测：按住
/// 说话快捷键 = 左 Ctrl + 左 Win 时，输入法吞掉完成键（左 Win）的物理边沿，
/// 随后把整个组合以注入副本重放——录入通道能从注入副本里拿到左 Win，
/// 因此注入副本必须被接受（见 `injected_edge_is_passthrough`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EdgeSource {
    Real,
    Injected,
}

impl EdgeSource {
    pub fn as_str(self) -> &'static str {
        match self {
            EdgeSource::Real => "real",
            EdgeSource::Injected => "injected",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutCaptureEdge {
    pub key: KeyCode,
    pub is_pressed: bool,
    pub source: EdgeSource,
}

pub type ShortcutCaptureCallback = Arc<dyn Fn(ShortcutCaptureEdge) + Send + Sync>;

/// 录入事件准入裁决：该事件是否应当直接透传（不参与录入处理）。
///
/// - 非录入期的注入事件照旧透传——本应用自己的注入（遥控器按键映射、
///   按住说话和弦）绝不能被自己吞掉。
/// - **录入期内的注入事件必须参与录入**：它们是外部钩子“吞下 + 重放”的
///   副本，是被吞掉的那半个组合的唯一可观测形式（2026-09-27 真机：左
///   Ctrl + 左 Win 只录到左 Ctrl，而每会话恰好 4 条注入副本 = 输入法重放
///   的整个两键组合）。此前按“防自吞”一律跳过注入副本，等于把完成键
///   的边沿全部丢弃。
pub fn injected_edge_is_passthrough(capture_active: bool, injected: bool) -> bool {
    injected && !capture_active
}

/// 低级键盘钩子实际会报告的 VK 才参与录入 preheld 扫描：通用 VK
/// （0x10/0x11/0x12）不会作为 vkCode 出现在钩子事件里（左右修饰键用专用
/// VK 0xA0-0xA5/0x5B/0x5C），纳入扫描会让其"按下"标志永远等不到释放沿
/// 清除，preheld 计数无法归零、录入永远无法武装。0x00-0x07 为鼠标/保留
/// VK，不产生键盘事件，同理排除。
pub fn is_hook_reported_vk(vk: u32) -> bool {
    (0x08..=0xFF).contains(&vk) && !matches!(vk, 0x10 | 0x11 | 0x12)
}

/// 收集录入开始时已被按住的键（preheld）。`is_down` 注入按下状态探测，
/// 纯函数供非 Windows CI 验证。返回（去重后的键列表，仍按住的键数量）；
/// 后者驱动"preheld 全部松开后录入才开始投递边沿"的武装判定——preheld
/// 键的边沿对录入不可见（防粘键：其 DOWN 已进 OS，UP 必须放行），若不
/// 等它们松开，"按住中打开录入 + 按新组合"会被静默截断成半截组合落盘
/// （2026-09-27 真机实测："只剩左 Ctrl"、大量零边沿会话）。
pub fn collect_preheld_keys(mut is_down: impl FnMut(u32) -> bool) -> (Vec<KeyCode>, usize) {
    let mut keys = Vec::new();
    let mut pending = 0usize;
    for vk in 0x08u32..=0xFF {
        if !is_hook_reported_vk(vk) || !is_down(vk) {
            continue;
        }
        if let Some(key) = capture_key_code(vk, 0, false) {
            pending += 1;
            keys.push(key);
        }
    }
    (keys, pending)
}

/// 录入开始时的 preheld 键列表（`set_shortcut_capture_active(true)` 写入，
/// 命令层取走后交给前端做"请先松开按键"提示）。
static PREHELD_CAPTURE_DRAIN: std::sync::Mutex<Vec<KeyCode>> = std::sync::Mutex::new(Vec::new());

pub fn take_preheld_capture_keys() -> Vec<KeyCode> {
    std::mem::take(&mut *PREHELD_CAPTURE_DRAIN.lock().unwrap())
}

/// 低级键盘钩子的 VK/scan code → 持久化 KeyCode。保持为纯函数以便在
/// 非 Windows CI 上验证录入协议；左右修饰键优先使用专用 VK，通用 VK
/// 再以 extended/scan code 区分。
pub fn capture_key_code(vk_code: u32, make_code: u16, extended: bool) -> Option<KeyCode> {
    Some(match vk_code {
        0x08 => KeyCode::Backspace,
        0x09 => KeyCode::Tab,
        0x0D => KeyCode::Enter,
        0x10 => match make_code {
            0x36 => KeyCode::RightShift,
            _ => KeyCode::LeftShift,
        },
        0x11 => {
            if extended {
                KeyCode::RightControl
            } else {
                KeyCode::LeftControl
            }
        }
        0x12 => {
            if extended {
                KeyCode::RightAlt
            } else {
                KeyCode::LeftAlt
            }
        }
        0x1B => KeyCode::Escape,
        0x20 => KeyCode::Space,
        0x21 => KeyCode::PageUp,
        0x22 => KeyCode::PageDown,
        0x23 => KeyCode::End,
        0x24 => KeyCode::Home,
        0x25 => KeyCode::Left,
        0x26 => KeyCode::Up,
        0x27 => KeyCode::Right,
        0x28 => KeyCode::Down,
        0x2D => KeyCode::Insert,
        0x2E => KeyCode::Delete,
        0x30..=0x39 => [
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
        ][(vk_code - 0x30) as usize],
        0x41..=0x5A => [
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
        ][(vk_code - 0x41) as usize],
        0x5B => KeyCode::LeftWindows,
        0x5C => KeyCode::RightWindows,
        0x5D => KeyCode::Apps,
        // 小键盘：NumLock 打开时数字键以 VK_NUMPAD0-9 到达，不是主键盘 VK_0-9。
        0x60 => KeyCode::Numpad0,
        0x61 => KeyCode::Numpad1,
        0x62 => KeyCode::Numpad2,
        0x63 => KeyCode::Numpad3,
        0x64 => KeyCode::Numpad4,
        0x65 => KeyCode::Numpad5,
        0x66 => KeyCode::Numpad6,
        0x67 => KeyCode::Numpad7,
        0x68 => KeyCode::Numpad8,
        0x69 => KeyCode::Numpad9,
        0x6A => KeyCode::NumpadMultiply,
        0x6B => KeyCode::NumpadAdd,
        0x6D => KeyCode::NumpadSubtract,
        0x6E => KeyCode::NumpadDecimal,
        0x6F => KeyCode::NumpadDivide,
        0x90 => KeyCode::NumLock,
        // OEM 标点：Ctrl+标点等组合在录制时以 VK_OEM_* 到达；漏一个就会
        // 被成对吞掉但不投递，表现为“按键完全没反应”（2026-10-22 实测
        // unmapped_vk=0xDB/0xDD）。语义键名见 key_code_to_macro_key。
        0xBA => KeyCode::Oem1,
        0xBB => KeyCode::OemPlus,
        0xBC => KeyCode::OemComma,
        0xBD => KeyCode::OemMinus,
        0xBE => KeyCode::OemPeriod,
        0xBF => KeyCode::Oem2,
        0xC0 => KeyCode::Oem3,
        0xDB => KeyCode::Oem4,
        0xDC => KeyCode::Oem5,
        0xDD => KeyCode::Oem6,
        0xDE => KeyCode::Oem7,
        0xE2 => KeyCode::Oem102,
        0x70..=0x7B => [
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
        ][(vk_code - 0x70) as usize],
        0xA0 => KeyCode::LeftShift,
        0xA1 => KeyCode::RightShift,
        0xA2 => KeyCode::LeftControl,
        0xA3 => KeyCode::RightControl,
        0xA4 => KeyCode::LeftAlt,
        0xA5 => KeyCode::RightAlt,
        0xAD => KeyCode::VolumeMute,
        0xAE => KeyCode::VolumeDown,
        0xAF => KeyCode::VolumeUp,
        0xB0 => KeyCode::MediaNext,
        0xB1 => KeyCode::MediaPrev,
        0xB3 => KeyCode::MediaPlayPause,
        _ => return None,
    })
}

#[cfg(windows)]
mod windows_impl {
    use crate::raw_input::{button_for_keyboard, ButtonEdge, RemoteButton, ALL_BUTTONS};
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::time::Instant;
    use windows::Win32::UI::WindowsAndMessaging::{
        KBDLLHOOKSTRUCT_FLAGS, LLKHF_EXTENDED, LLKHF_INJECTED,
    };

    /// 按下沿等待武装归因的有界窗口（key_suppressor 实证参数）。
    const BOUNDED_WAIT_MS: u64 = 60;
    /// 监听器观察到遥控器按键活动后的武装宽限（覆盖同一次物理按键的
    /// HID 报文→键盘事件跨线程交接与紧邻的重复事件）。
    ///
    /// 2026-09-06 提升至 4s（用户选定的修复策略，见
    /// docs/investigations/2026-09-06-left-double-response-arm-deadlock.md）：
    /// RC003 键盘孪生事件在钩子 60ms 有界等待内结构性无法武装（WM_INPUT
    /// 在钩子链返回后才投递，hw_swallow_probe 实证），孤立按压的首沿必
    /// 泄漏一次并经由 Raw Input 武装；此后 4s 内的后续按压（含吞键自我
    /// 续期）全部正确吞下。代价：遥控器按键后 4s 内物理键盘同 VK 按压
    /// 会被误吞（用户已确认接受）。
    ///
    /// 直接归因族（[`direct_attributed`]，VK 0xFF + VK_APPS + VK_SLEEP）
    /// 不受此死锁约束：无需武装即可吞，孤立首按也不泄漏。方向/Enter/Home/TV 等
    /// 常见物理键 VK 不能直接归因，>4s 间隔的孤立首按泄漏仍是结构性残留
    /// （Helper 轨解决；同键映射的泄漏由映射引擎对冲，见 button_mapping.rs）。
    const ARM_GRACE_MS: u64 = 4_000;
    static GATE_ACTIVE: AtomicBool = AtomicBool::new(false);
    /// 测试构建专用：KeyGate 句柄存活标记（生产构建不存在；测试二进制内
    /// 没有真实宿主进程，引擎测试靠它维持"门控运行中"的既有断言语义）。
    #[cfg(test)]
    static GATE_TEST_HANDLE_ALIVE: AtomicBool = AtomicBool::new(false);
    static SHORTCUT_CAPTURE_ACTIVE: AtomicBool = AtomicBool::new(false);
    static SHORTCUT_CAPTURE_PREHELD: [AtomicBool; 256] = {
        #[allow(clippy::declare_interior_mutable_const)]
        const FALSE: AtomicBool = AtomicBool::new(false);
        [FALSE; 256]
    };
    /// 录入开始时仍被按住的 preheld 键数量（仅统计钩子会报告的键盘 VK）。
    /// >0 期间录入"未武装"：物理按键照常成对吞下但不投递录入通道——
    /// preheld 键的边沿对录入不可见，此时按下的新组合会被静默截断成
    /// 半截组合（2026-09-27 真机实测根因之一）。
    static PREHELD_PENDING_COUNT: AtomicUsize = AtomicUsize::new(0);
    static ENABLED: AtomicBool = AtomicBool::new(false);
    static MAPPED_MASK: AtomicU64 = AtomicU64::new(0);
    /// 已由报告层增强链路确认接管的按键。命中的按键不得再走全局键盘钩子，
    /// 否则会把同名物理键盘按键也吞掉；增强所有权丢失时清零即恢复旧兜底。
    static ENHANCED_OWNED_MASK: AtomicU64 = AtomicU64::new(0);
    /// 常驻抑制掩码（"遥控器优先"）：遥 online 期间无需武装直接吞。
    /// 由映射引擎在映射变化时写入（当前仅 Home/TV，见 button_mapping.rs）。
    static PERSISTENT_MASK: AtomicU64 = AtomicU64::new(0);
    /// 常用语面板遮蔽掩码（见 `set_phrase_panel_mask`）：面板打开期间命中的按键
    /// 无论是否映射都直接吞掉。
    static PHRASE_PANEL_MASK: AtomicU64 = AtomicU64::new(0);
    /// 应用切换器（Alt+Tab）会话遮蔽掩码（见 `set_app_switcher_mask`）。
    /// 会话期间 OK/返回/方向/TV 无论是否映射都直接吞掉，防止原生键漏进
    /// 系统切换器或目标应用；会话结束清零即恢复原映射（fail-open）。
    static APP_SWITCHER_MASK: AtomicU64 = AtomicU64::new(0);
    /// 遥控器在线状态（BLE 连接相位推导，ble.rs 在相位提交点同步）。
    /// 常驻抑制键仅在线时接管；离线恢复物理键盘原生透传（不劫持）。
    static REMOTE_CONNECTED: AtomicBool = AtomicBool::new(false);
    /// 语音键报告层合成生效门禁（2026-09-29）：rc003_bridge 在「助手已连接
    /// 且 S 行（合成目标）写出成功」时置位，连接收尾/桥 Drop 时回落。
    /// ble.rs 据此停用 SendInput 注入路径（防止同一语音会话双写互扰，
    /// 2026-09-29 run8 真机实证）。模块级原子与 ENHANCED_OWNED_MASK 同模式。
    static VOICE_SYNTH_ACTIVE: AtomicBool = AtomicBool::new(false);
    /// 报告层合成目标是否已配置（下发过 `S <usage>` 且尚未关回）。与
    /// `VOICE_SYNTH_ACTIVE`（回执生效门禁）不同：这里只表示"意图已下发"，
    /// 用于覆盖回执尚未到达的窗口——期间 BLE 层不得改走设备级 broker，
    /// 否则助手稍后应用目标时会出现报告层与虚拟键盘双写（§5.11 交接前提）。
    static VOICE_SYNTH_INTENDED: AtomicBool = AtomicBool::new(false);
    static LISTENER_ACTIVE: AtomicBool = AtomicBool::new(false);
    static SWALLOWED_EDGES: AtomicU64 = AtomicU64::new(0);
    static LEAKED_DOWNS: AtomicU64 = AtomicU64::new(0);
    /// 常驻抑制吞键累计（按下沿，每次按住的 DOWN 计一次）。只增不减。
    /// 2026-09-28 TV 键偶发拦截调查：增强所有权丢失窗口（ownership_timeout /
    /// ownership_released → ownership_resumed）内，方案 C 常驻抑制接管 TV，
    /// 物理键盘同名键（反引号 VK 0xC0）随之被吞——该窗口此前只知起点不知
    /// 终点与影响面。本计数由所有权沿日志（rc003_bridge）读快照，分析时
    /// 做差即得窗口内被吞按压次数。钩子线程内只做 fetch_add（无锁无 IO）。
    static PERSISTENT_SWALLOW_TOTAL: AtomicU64 = AtomicU64::new(0);
    /// 物理键观察窗口（第⑤步「手动输入检测」前置，探针④）：窗口内统计
    /// 「可能进入 OS 的物理按下沿」——非注入、未被门控吞下（被吞的遥控器
    /// 孪生边沿到不了测试输入框）、且不在排除集内的 VK（报告层合成把
    /// 「按住说话」和弦以非注入形态送进 OS，必须到达输入法，不属于手动
    /// 输入，见 ble.rs 合成门禁）。
    ///
    /// 开/关窗走 `OBSERVATION_WINDOW_LOCK`（低频调用）；钩子线程只做原子
    /// 读/自增。id 单调递增：陈旧 id 的 end 得到 None，迟到回调不得读取
    /// 更新一代的计数。
    static OBSERVATION_ACTIVE: AtomicBool = AtomicBool::new(false);
    static OBSERVATION_WINDOW_ID: AtomicU64 = AtomicU64::new(0);
    static OBSERVATION_PHYSICAL_DOWNS: AtomicU64 = AtomicU64::new(0);
    /// 窗口内最后计入的虚拟键码（诊断：出现误报时一次日志即可定位是哪个键）。
    /// `u64::MAX` = 未计入任何键。
    static OBSERVATION_LAST_VK: AtomicU64 = AtomicU64::new(u64::MAX);
    static OBSERVATION_EXCLUDED_VK: [AtomicBool; 256] = {
        #[allow(clippy::declare_interior_mutable_const)]
        const FALSE: AtomicBool = AtomicBool::new(false);
        [FALSE; 256]
    };
    /// 「非 Shift 修饰键」（Ctrl/Alt/Win）当前按住掩码：由透传路径上的每条
    /// **非注入**键盘事件维护（DOWN 置位、UP 清位；开窗时清零）。注入事件不参与
    /// ——注入的修饰位不是用户按住。
    ///
    /// 用途（2026-10-13 现场）：区分"往输入框打字"与"系统/工具热键"。现场实证：
    /// 窗口内计到 3 个按下沿、最后一个 VK 0x53（S）——与截图热键 Win+Shift+S 的
    /// 三个按下沿（Win、Shift、S）吻合；一次**成功的语音会话**因此被判成
    /// `voice.manual_input`。Shift 不在掩码里：打大写/符号要用它，阴性对照
    /// （键盘打字必报）不得因此放宽。
    static HELD_HOTKEY_MODS: AtomicU64 = AtomicU64::new(0);
    /// 观察窗口内计入的按键码（诊断；只原子写、最多 `OBSERVATION_KEYS_MAX` 个）。
    /// 旧实现只留 last_vk，现场一次日志拉取无法还原"是哪几个键被计入"——
    /// 误报归因必须一次到位。
    static OBSERVATION_KEYS: [AtomicU32; OBSERVATION_KEYS_MAX] = {
        #[allow(clippy::declare_interior_mutable_const)]
        const ZERO: AtomicU32 = AtomicU32::new(0);
        [ZERO; OBSERVATION_KEYS_MAX]
    };
    /// 窗口内因「前台不是本应用」被跳过的、本可计入的按键数（诊断）。
    ///
    /// 2026-12-06 现场：用户在向导等待期间用键盘在系统搜索里输入 "doubao shuru"
    /// 切换输入法（58 个按下沿），被旧口径算成"往测试输入框打字"，一次成功的
    /// 语音会话被判 `voice.manual_input`。别的窗口里的打字不可能落进我们的输入框
    /// （前台判据见 `observe_os_visible_down`），跳过数进日志供现场一次归因。
    static OBSERVATION_FOREGROUND_SKIPS: AtomicU64 = AtomicU64::new(0);
    static OBSERVATION_WINDOW_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static ARMED_UNTIL_MS: [AtomicU64; ALL_BUTTONS.len()] = {
        #[allow(clippy::declare_interior_mutable_const)]
        const ZERO: AtomicU64 = AtomicU64::new(0);
        [ZERO; ALL_BUTTONS.len()]
    };
    static CLOCK_BASE: OnceLock<Instant> = OnceLock::new();
    /// 录入会话期间进入捕获处理器的键盘事件数（钩子健康度探针：会话内用户
    /// 按键但该计数不涨 ⇒ 边沿根本没到本钩子，问题在钩子链位置/安装失败，
    /// 而非投递门控）。
    static CAPTURE_KEYS_SEEN: AtomicU64 = AtomicU64::new(0);
    /// 录入会话期间被接受的注入副本数（外部钩子"吞下 + 重放"的产物：微信
    /// 输入法吞掉完成键的物理边沿后重放整个组合，注入副本是被吞键的唯一
    /// 可观测形式——2026-09-27 真机每会话恰好 4 条 = 两键组合的重放）。
    static CAPTURE_INJECTED_ACCEPTED: AtomicU64 = AtomicU64::new(0);
    /// 录入会话期间到达但**未能映射**成协议键的事件数，与其最后一次原始
    /// vk/注入标记（`last_unmapped_injected`）——区分"边沿没到"与"边沿到了
    /// 但被映射丢弃"（后者此前表现为静默零边沿，无法归因）。
    static CAPTURE_UNMAPPED_SEEN: AtomicU64 = AtomicU64::new(0);
    static LAST_UNMAPPED_VK: AtomicU64 = AtomicU64::new(0);
    static LAST_UNMAPPED_INJECTED: AtomicU64 = AtomicU64::new(0);
    /// 钩子收到的全部键盘回调数（含未激活录入时的每一键；健康度基线）与其中
    /// 的注入事件数。用于区分"钩子没被系统调用"与"钩子被调用但事件被上层
    /// 过滤/吞掉"（2026-09-27 真机：录入期 keys_seen 恒为 0，需外部注入对照）。
    static HOOK_CALLS_TOTAL: AtomicU64 = AtomicU64::new(0);
    static HOOK_CALLS_INJECTED: AtomicU64 = AtomicU64::new(0);
    /// 最后一条注入事件的原始字段（vk/扫描码/flags）。与 `HOOK_CALLS_INJECTED`
    /// 一起构成注入「回声」读数（见 `super::InjectedEcho`，Issue #195）：
    /// 映射动作注入后 `map_inject result=queued echo_delta=… last_*` 用它判断
    /// 「事件是否真的进了系统输入流」，并当场暴露拿错扫描码（如 Escape 填成
    /// HID usage 0x29 会变成反引号）这类错误。写读都是原子，允许字段间轻微
    /// 不同步（判读以 count 为主）。
    static INJECTED_LAST_VK: AtomicU64 = AtomicU64::new(0);
    static INJECTED_LAST_SCAN: AtomicU64 = AtomicU64::new(0);
    static INJECTED_LAST_FLAGS: AtomicU64 = AtomicU64::new(0);
    /// 链头 bump 成败与最后一次失败错误码（2026-09-27：SetWindowsHookExW
    /// 失败此前静默保留旧钩，链位置问题不可见）。
    static HOOK_BUMPS_OK: AtomicU64 = AtomicU64::new(0);
    static HOOK_BUMPS_FAILED: AtomicU64 = AtomicU64::new(0);
    static LAST_HOOK_ERROR: AtomicU64 = AtomicU64::new(0);
    /// 被吞键盘边沿的投递端（映射引擎注册；闭包形式避免模块间类型耦合）。
    static EDGE_SINK: OnceLock<Arc<dyn Fn(ButtonEdge) + Send + Sync>> = OnceLock::new();
    static SHORTCUT_CAPTURE_SINK: OnceLock<super::ShortcutCaptureCallback> = OnceLock::new();

    thread_local! {
        /// (vk, make) → 按住配对状态（true=本次按住的 DOWN 全部被吞）。
        /// 仅钩子线程读写。
        static HOLD_PAIRING: RefCell<HashMap<(u16, u16), bool>> =
            RefCell::new(HashMap::new());
        /// 录入模式吞下的 DOWN 集合。即使界面在录到非修饰键后立即关闭模式，
        /// 对应 UP 与按住自动重复 DOWN 仍继续吞到物理释放，避免不对称边沿。
        static CAPTURE_PAIRING: RefCell<HashSet<(u16, u16)>> = RefCell::new(HashSet::new());
    }

    /// 观察窗口计入键列表的容量（诊断口径；超出部分只计数不记键）。
    const OBSERVATION_KEYS_MAX: usize = 12;

    pub const HOLD_NONE: u32 = 0;
    pub const HOLD_SWALLOWED_ALL: u32 = 1;
    pub const HOLD_LEAKED: u32 = 2;

    fn now_ms() -> u64 {
        CLOCK_BASE.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    fn mapped(button: RemoteButton) -> bool {
        let mask = MAPPED_MASK.load(Ordering::Relaxed);
        mask != 0 && (mask >> button.ordinal()) & 1 == 1
    }

    /// 常驻抑制键（"遥控器优先"）：位掩码由映射引擎写入（已映射的 Home/TV）。
    fn persistent(button: RemoteButton) -> bool {
        let mask = PERSISTENT_MASK.load(Ordering::Relaxed);
        mask != 0 && (mask >> button.ordinal()) & 1 == 1
    }

    /// 遥控器在线（BLE 连接相位推导，ble.rs 同步）。
    fn remote_connected() -> bool {
        REMOTE_CONNECTED.load(Ordering::Relaxed)
    }

    /// VK → 「非 Shift 修饰键」位（见 `HELD_HOTKEY_MODS`）。
    /// Shift（0x10/A0/A1）刻意缺席：它是打字的一部分。
    fn hotkey_mod_bit(vk_code: u32) -> Option<u64> {
        match vk_code {
            0x11 | 0xA2 | 0xA3 => Some(1), // Ctrl
            0x12 | 0xA4 | 0xA5 => Some(2), // Alt（含合成「按住说话」的右 Alt）
            0x5B | 0x5C => Some(4),        // Win
            _ => None,
        }
    }

    /// 维护「非 Shift 修饰键」按住掩码。在每条**非注入**键盘事件上调用
    /// （含 UP 沿；注入事件在 `handle_keyboard` 已提前返回）。
    pub(super) fn track_hotkey_mods(vk_code: u32, is_key_up: bool) {
        if let Some(bit) = hotkey_mod_bit(vk_code) {
            if is_key_up {
                HELD_HOTKEY_MODS.fetch_and(!bit, Ordering::Relaxed);
            } else {
                HELD_HOTKEY_MODS.fetch_or(bit, Ordering::Relaxed);
            }
        }
    }

    /// 「可能产生文字」的按键：只有它们的按下沿才可能构成"往输入框打字"。
    /// 功能键/方向键/媒体键/修饰键本身都不算（2026-10-13 现场：旧口径把截图
    /// 热键与遥控器泄漏边沿也算了进去）。
    fn text_capable_vk(vk_code: u32) -> bool {
        matches!(
            vk_code,
            0x08 | 0x09 | 0x0D | 0x20 | 0x2E // 退格 / 制表 / 回车 / 空格 / 删除
                | 0x30..=0x39 | 0x41..=0x5A // 数字 / 字母
                | 0x60..=0x6F // 小键盘
                | 0xBA..=0xC0 | 0xDB..=0xDE | 0xE2 // 常见符号键
        )
    }

    /// 直接归因族（无需武装即可吞）：
    /// - VK 0xFF（厂商键：返回/电源/音量）：物理键盘不会产生未分配 VK；
    /// - VK_APPS 0x5D（菜单键）：物理键盘仅全尺寸键盘右 Ctrl 旁的上下文
    ///   菜单键，实际极罕见。2026-09-06 纳入（用户报障：菜单键配置映射后
    ///   原生上下文菜单与映射动作双执行）：RC003 上该键走键盘孪生事件，
    ///   孤立按压首沿结构性无法武装（武装死锁），每次必泄漏原生菜单指令。
    ///   代价：菜单键已映射且门控就绪期间，物理键盘的上下文菜单键按压
    ///   同样被吞并触发映射动作（用户配置映射即表达替换意图；取消映射
    ///   即恢复透传）。
    /// - VK_SLEEP 0x5F（电源键 VK_SLEEP 形态，2026-09-06 纳入）：物理键盘
    ///   罕见睡眠键；孤立按压泄漏原生 VK_SLEEP 会直接触发系统睡眠
    ///   （2026-09-06 调查档案待决事项的落地，本机 RC003 电源键实测走
    ///   VK 0xFF+make 0x5E 形态，本条覆盖其余固件形态）。
    pub fn direct_attributed(vk_code: u32) -> bool {
        vk_code == 0xFF || vk_code == 0x5D || vk_code == 0x5F
    }

    fn armed(button: RemoteButton) -> bool {
        let until = ARMED_UNTIL_MS[button.ordinal()].load(Ordering::Relaxed);
        until != 0 && now_ms() < until
    }

    fn gate_ready(button: RemoteButton) -> bool {
        GATE_ACTIVE.load(Ordering::Relaxed)
            && ENABLED.load(Ordering::Relaxed)
            && LISTENER_ACTIVE.load(Ordering::Relaxed)
            && mapped(button)
            && !enhanced_owned(button)
    }

    fn enhanced_owned(button: RemoteButton) -> bool {
        let mask = ENHANCED_OWNED_MASK.load(Ordering::Relaxed);
        (mask >> button.ordinal()) & 1 == 1
    }

    /// 纯决策函数（单元测试覆盖）：给定钩子事件与归因状态，是否吞键。
    ///
    /// - 注入事件一律放行；
    /// - 未映射/总开关关闭/监听器停止 → 放行（替换语义不生效=原始行为）；
    /// - 无需武装即可归因（直接归因族 VK 0xFF/0x5D/0x5F，或常驻抑制键
    ///   Home/TV 已映射且遥控器在线——调用方把两者折算进本参数）→ 吞；
    /// - 其余按下沿按武装归因；
    /// - 释放沿只看按住配对：本次按住的 DOWN 全被吞才吞 UP（防粘键规则）。
    #[allow(clippy::too_many_arguments)]
    pub fn decide(
        _vk_code: u32,
        _make_code: u16,
        is_key_up: bool,
        injected: bool,
        direct_attributed: bool,
        armed_now: bool,
        hold_pairing: u32,
        gate_ready: bool,
    ) -> bool {
        if injected {
            return false;
        }
        if !gate_ready {
            return false;
        }
        if is_key_up {
            return hold_pairing == HOLD_SWALLOWED_ALL;
        }
        direct_attributed || armed_now
    }

    fn track_down(current: Option<bool>, down_swallowed: bool) -> bool {
        match current {
            // 已有泄漏沿：本次按住污染，UP 必放行。
            Some(false) => false,
            _ => down_swallowed,
        }
    }

    /// 取走一次按住的配对裁决（UP 沿无论吞放都消费条目，纯函数供单测）：
    /// true=本次按住的 DOWN 全部被吞（吞 UP）；false/缺失=放行 UP。
    /// 条目在 UP 沿必定清除——泄漏污染不跨按住残留。
    pub fn take_up_pairing(pairing: &mut HashMap<(u16, u16), bool>, key: (u16, u16)) -> bool {
        pairing.remove(&key).unwrap_or(false)
    }

    fn feed_edge(button: RemoteButton, is_pressed: bool) {
        if let Some(sink) = EDGE_SINK.get() {
            sink(ButtonEdge { button, is_pressed });
        }
    }

    /// 宿主进程转发的一条键盘事件（在按键宿主的**主进程读线程**上串行执行；
    /// 2026-10-05 由旧 `hook_proc` 等价迁移）。返回是否吞键。
    ///
    /// 健康计数与旧实现对齐：`HOOK_CALLS_TOTAL` 对每条事件计数（含门控失能
    /// 期间——宿主始终转发），`HOOK_CALLS_INJECTED` 计数注入事件。门控失能
    /// （GATE_ACTIVE=false，宿主未报告钩子存活/已断开）时一律放行（fail-open）。
    ///
    /// 注意：`handle_keyboard` 的按下沿可能做 60ms 有界等待（武装交接窗口），
    /// 期间读线程不处理其他宿主消息——与进程内钩子时代"钩子线程被等待占用"
    /// 等价；F5 抑制询问的超时预算（200ms）覆盖该占用。
    pub(crate) fn handle_host_event(
        vk_code: u32,
        make_code: u16,
        flags_raw: u32,
        is_key_down: bool,
    ) -> bool {
        HOOK_CALLS_TOTAL.fetch_add(1, Ordering::Relaxed);
        let flags = KBDLLHOOKSTRUCT_FLAGS(flags_raw);
        let injected = flags.contains(LLKHF_INJECTED);
        if injected {
            HOOK_CALLS_INJECTED.fetch_add(1, Ordering::Relaxed);
            INJECTED_LAST_VK.store(vk_code as u64, Ordering::Relaxed);
            INJECTED_LAST_SCAN.store(make_code as u64, Ordering::Relaxed);
            INJECTED_LAST_FLAGS.store(flags_raw as u64, Ordering::Relaxed);
        }
        if !GATE_ACTIVE.load(Ordering::Relaxed) {
            return false;
        }
        // WM_KEYDOWN=0x0100 / WM_KEYUP=0x0101（SYS 变体语义相同：仅上下沿区分）。
        let message = if is_key_down { 0x0100 } else { 0x0101 };
        if handle_shortcut_capture(vk_code, make_code, message, flags) {
            return true;
        }
        if handle_keyboard(vk_code, make_code, message, flags) {
            return true;
        }
        false
    }

    /// 宿主进程钩子安装结果报告（key_host 读线程调用）：
    /// installed=1 → 门控可用（GATE_ACTIVE=true）并计入 bump 成功；
    /// installed=0 → 门控失能 + 记录失败与错误码（诊断摘要用）。
    pub(crate) fn report_host_hook_state(installed: bool, error_code: Option<u32>) {
        if installed {
            HOOK_BUMPS_OK.fetch_add(1, Ordering::Relaxed);
            GATE_ACTIVE.store(true, Ordering::Relaxed);
        } else {
            HOOK_BUMPS_FAILED.fetch_add(1, Ordering::Relaxed);
            if let Some(code) = error_code {
                LAST_HOOK_ERROR.store(code as u64, Ordering::Relaxed);
            }
            GATE_ACTIVE.store(false, Ordering::Relaxed);
        }
    }

    /// 宿主连接断开（退出/被杀/链路故障）：门控失能，全部按键透传（fail-open）。
    pub(crate) fn report_host_disconnected() {
        GATE_ACTIVE.store(false, Ordering::Relaxed);
        // 宿主断连即 fail-open：常用语面板与应用切换器遮蔽一起清零，否则这些键
        // 会被永久吞掉而对应界面已不可操作（断连/退出必须成对清理）。
        PHRASE_PANEL_MASK.store(0, Ordering::Relaxed);
        APP_SWITCHER_MASK.store(0, Ordering::Relaxed);
    }

    fn handle_shortcut_capture(
        vk_code: u32,
        make_code: u16,
        message: u32,
        flags: windows::Win32::UI::WindowsAndMessaging::KBDLLHOOKSTRUCT_FLAGS,
    ) -> bool {
        let capture_active = SHORTCUT_CAPTURE_ACTIVE.load(Ordering::Relaxed);
        let injected = flags.contains(LLKHF_INJECTED);
        if super::injected_edge_is_passthrough(capture_active, injected) {
            // 非录入期：注入事件一律透传（防自吞）。
            return false;
        }
        if capture_active {
            CAPTURE_KEYS_SEEN.fetch_add(1, Ordering::Relaxed);
            if injected {
                // 录入期内接受的注入副本（外部钩子"吞下 + 重放"的产物）。
                CAPTURE_INJECTED_ACCEPTED.fetch_add(1, Ordering::Relaxed);
            }
        }
        let vk_index = vk_code as usize;
        if vk_index < SHORTCUT_CAPTURE_PREHELD.len()
            && SHORTCUT_CAPTURE_PREHELD[vk_index].load(Ordering::Relaxed)
        {
            if matches!(message, 0x0101 | 0x0105) {
                if SHORTCUT_CAPTURE_PREHELD[vk_index].swap(false, Ordering::Relaxed) {
                    // 饱和递减：扫描窗口内命令线程可能正在重写计数，
                    // 归零下溢不影响正确性（扫描结束会写入精确值）。
                    let _ = PREHELD_PENDING_COUNT.fetch_update(
                        Ordering::Relaxed,
                        Ordering::Relaxed,
                        |n| Some(n.saturating_sub(1)),
                    );
                }
            }
            // 录入开始前已经按下的键，其 DOWN 已进入 OS；后续重复 DOWN 与 UP
            // 必须继续放行，不能制造“DOWN 放行、UP 吞下”的粘键。
            return false;
        }
        let key_id = (vk_code as u16, make_code);
        let is_pressed = matches!(message, 0x0100 | 0x0104);
        let swallow = CAPTURE_PAIRING.with(|pairing| {
            update_capture_pairing(
                &mut pairing.borrow_mut(),
                key_id,
                is_pressed,
                SHORTCUT_CAPTURE_ACTIVE.load(Ordering::Relaxed),
            )
        });
        if !swallow {
            return false;
        }
        if SHORTCUT_CAPTURE_ACTIVE.load(Ordering::Relaxed) {
            // 录入未武装（仍有 preheld 键按住）：物理按键照常成对吞下，
            // 但不投递录入通道——preheld 键的边沿本就不可见，此时投递的
            // 新组合会被前端按"全部松开"截断成半截组合落盘。
            if PREHELD_PENDING_COUNT.load(Ordering::Relaxed) == 0 {
                match (
                    super::capture_key_code(vk_code, make_code, flags.contains(LLKHF_EXTENDED)),
                    SHORTCUT_CAPTURE_SINK.get(),
                ) {
                    (Some(key), Some(sink)) => {
                        sink(super::ShortcutCaptureEdge {
                            key,
                            is_pressed,
                            source: if injected {
                                super::EdgeSource::Injected
                            } else {
                                super::EdgeSource::Real
                            },
                        });
                    }
                    // 未能映射成协议键：记录最后一次原始 vk/注入标记，
                    // 使"边沿到了但没投递"可归因（否则表现为静默零边沿）。
                    (None, _) => {
                        CAPTURE_UNMAPPED_SEEN.fetch_add(1, Ordering::Relaxed);
                        LAST_UNMAPPED_VK.store(vk_code as u64, Ordering::Relaxed);
                        LAST_UNMAPPED_INJECTED.store(injected as u64, Ordering::Relaxed);
                    }
                    _ => {}
                }
            }
        }
        true
    }

    pub(super) fn update_capture_pairing(
        pairing: &mut HashSet<(u16, u16)>,
        key: (u16, u16),
        is_pressed: bool,
        capture_active: bool,
    ) -> bool {
        if is_pressed {
            if capture_active || pairing.contains(&key) {
                pairing.insert(key);
                true
            } else {
                false
            }
        } else {
            pairing.remove(&key)
        }
    }

    /// 处理一条键盘事件；返回是否吞键。只在钩子线程执行。
    fn handle_keyboard(
        vk_code: u32,
        make_code: u16,
        message: u32,
        flags: windows::Win32::UI::WindowsAndMessaging::KBDLLHOOKSTRUCT_FLAGS,
    ) -> bool {
        let is_key_up = matches!(message, 0x0101 | 0x0105);
        let injected = flags.contains(LLKHF_INJECTED);
        if injected {
            return false;
        }
        // 维护"非 Shift 修饰键按住"状态：观察窗口计数判据之一（见
        // `HELD_HOTKEY_MODS`）。必须放在吞键/透传分支之前——修饰键本身不吞，
        // 但它决定了随后按键算不算"打字"。
        track_hotkey_mods(vk_code, is_key_up);
        let Some(button) = button_for_keyboard(vk_code as u16, make_code) else {
            // 普通键盘键（字母/数字等）：透传。观察窗口记录按下沿。
            if !is_key_up {
                observe_os_visible_down(vk_code);
            }
            return false;
        };
        if phrase_panel_owned(button) || app_switcher_owned(button) {
            // 常用语面板 / 应用切换器会话打开期间：这些键无论是否映射都在边沿处
            // 直接吞，且跳过武装与门控总开关（未映射键的原生动作会漏进前台应用
            // 或系统切换器）。释放沿沿用既有配对裁决：DOWN 全被吞才吞 UP
            //（防粘键，2026-09-05 规则）。
            let key_id = (vk_code as u16, make_code);
            if is_key_up {
                let swallow =
                    HOLD_PAIRING.with(|pairing| take_up_pairing(&mut pairing.borrow_mut(), key_id));
                if swallow {
                    SWALLOWED_EDGES.fetch_add(1, Ordering::Relaxed);
                    feed_edge(button, false);
                }
                return swallow;
            }
            HOLD_PAIRING.with(|pairing| {
                let mut pairing = pairing.borrow_mut();
                let next = track_down(pairing.get(&key_id).copied(), true);
                pairing.insert(key_id, next);
            });
            SWALLOWED_EDGES.fetch_add(1, Ordering::Relaxed);
            feed_edge(button, true);
            return true;
        }
        if !gate_ready(button) {
            // 未映射按键：不吞、不记配对（原始行为透传）。
            if !is_key_up {
                observe_os_visible_down(vk_code);
            }
            return false;
        }

        if is_key_up {
            // UP 沿无论吞放都消费配对条目：泄漏污染只在"本次按住"内生效
            //（2026-09-06 调查档案"后续发现"的修复——此前泄漏后的条目跨按住
            // 残留，导致后续被正确吞下的按压仍漏出原生 UP）。
            let swallow = HOLD_PAIRING.with(|pairing| {
                take_up_pairing(&mut pairing.borrow_mut(), (vk_code as u16, make_code))
            });
            if swallow {
                SWALLOWED_EDGES.fetch_add(1, Ordering::Relaxed);
                feed_edge(button, false);
            }
            return swallow;
        }

        // 按下沿：直接归因族（VK 0xFF 厂商键 + VK_APPS 菜单键 + VK_SLEEP）与
        // 常驻抑制键（Home/TV"遥控器优先"：已映射 + 遥控器在线）无需武装；
        // 其余等待武装（有界 60ms）。常驻抑制键跳过有界等待，响应零额外延迟。
        // 路径分类供 PERSISTENT_SWALLOW_TOTAL 计数：direct 族（0xFF/0x5D/0x5F）
        // 与 TV/Home 的 VK（0xC0/0x24）不相交，via_persistent && !via_direct
        // 恒等于"常驻抑制吞键"。
        let via_direct = direct_attributed(vk_code);
        let via_persistent = persistent(button) && remote_connected();
        let attributed = if via_direct || via_persistent {
            true
        } else if armed(button) {
            true
        } else {
            let deadline = now_ms() + BOUNDED_WAIT_MS;
            let mut became_armed = false;
            while now_ms() < deadline {
                if armed(button) {
                    became_armed = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            became_armed
        };

        // 配对状态：true=本次按住的 DOWN 全部被吞（供 UP 沿裁决）。
        HOLD_PAIRING.with(|pairing| {
            let mut pairing = pairing.borrow_mut();
            let next = track_down(
                pairing.get(&(vk_code as u16, make_code)).copied(),
                attributed,
            );
            pairing.insert((vk_code as u16, make_code), next);
        });
        if attributed {
            SWALLOWED_EDGES.fetch_add(1, Ordering::Relaxed);
            if via_persistent && !via_direct {
                PERSISTENT_SWALLOW_TOTAL.fetch_add(1, Ordering::Relaxed);
            }
            // 自我续期武装：覆盖同一次按住的后续事件（多键盘事件/未知固件形态）。
            ARMED_UNTIL_MS[button.ordinal()].store(now_ms() + ARM_GRACE_MS, Ordering::Relaxed);
            feed_edge(button, true);
            return true;
        }
        // 有界等待超时：DOWN 泄漏进 OS（其 UP 沿届时按配对状态放行，防粘键）。
        LEAKED_DOWNS.fetch_add(1, Ordering::Relaxed);
        observe_os_visible_down(vk_code);
        false
    }

    /// 按键映射门控句柄（2026-10-05 起为**空句柄**）：LL 钩子由按键宿主进程
    /// 承载（根因见 Bugs/2026-10-04-ll-hooks-break-in-app-ime-voice.md）。
    /// 本句柄只承载"门控已启用"的生命周期与决策状态重置；真实钩子存活由
    /// 宿主的 `HOOK kind=gate installed=1` 报告写入 `GATE_ACTIVE`
    /// （[`report_host_hook_state`]）。
    ///
    /// 测试语义：`#[cfg(test)]` 下 `start()`/`Drop` 维护
    /// `GATE_TEST_HANDLE_ALIVE`，让引擎测试沿用"门控运行中/已停止"的
    /// 既有断言（测试二进制内没有真实宿主进程）。
    #[derive(Debug, Default)]
    pub struct KeyGate;

    impl KeyGate {
        pub fn start() -> KeyGate {
            SHORTCUT_CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
            ENABLED.store(false, Ordering::Relaxed);
            MAPPED_MASK.store(0, Ordering::Relaxed);
            ENHANCED_OWNED_MASK.store(0, Ordering::Relaxed);
            PERSISTENT_MASK.store(0, Ordering::Relaxed);
            // 常用语面板遮蔽同样清零：门控重启（宿主重装钩子）后不得残留"六个键被吞"，
            // 清零是 fail-open，与 `set_phrase_panel_mask` 的文档承诺一致。
            PHRASE_PANEL_MASK.store(0, Ordering::Relaxed);
            APP_SWITCHER_MASK.store(0, Ordering::Relaxed);
            REMOTE_CONNECTED.store(false, Ordering::Relaxed);
            LISTENER_ACTIVE.store(false, Ordering::Relaxed);
            for slot in &ARMED_UNTIL_MS {
                slot.store(0, Ordering::Relaxed);
            }
            #[cfg(test)]
            GATE_TEST_HANDLE_ALIVE.store(true, Ordering::Relaxed);
            KeyGate
        }

        pub fn is_active(&self) -> bool {
            GATE_ACTIVE.load(Ordering::Relaxed)
        }
    }

    impl Drop for KeyGate {
        fn drop(&mut self) {
            SHORTCUT_CAPTURE_ACTIVE.store(false, Ordering::Relaxed);
            #[cfg(test)]
            GATE_TEST_HANDLE_ALIVE.store(false, Ordering::Relaxed);
        }
    }

    /// 更新门控配置（映射引擎在映射变化时调用）：总开关 + 已映射按键位掩码。
    /// 位掩码为 0 时门控对所有按键失效（透传）。
    pub fn configure(enabled: bool, mapped_mask: u64) {
        ENABLED.store(enabled, Ordering::Relaxed);
        MAPPED_MASK.store(mapped_mask, Ordering::Relaxed);
    }

    /// 更新常驻抑制掩码（"遥控器优先"，映射引擎在映射变化时调用）：
    /// 当前为已映射的 Home/TV 位。仅在掩码位命中且遥控器在线时，
    /// 该键按下沿无需武装直接吞（跳过 60ms 有界等待，零额外延迟）。
    pub fn set_persistent_mask(mask: u64) {
        PERSISTENT_MASK.store(mask, Ordering::Relaxed);
    }

    /// 仅在 Helper 已确认相同代次、相同目标集合后设置。清零是 fail-open：
    /// 报告层失联时立刻恢复既有 Raw Input + 全局钩子路径。
    pub fn set_enhanced_owned_mask(mask: u64) {
        ENHANCED_OWNED_MASK.store(mask, Ordering::Relaxed);
    }

    /// 常用语面板遮蔽掩码（面板打开期间由私有常用语组件置位，关闭时清零）。
    ///
    /// 语义：命中位的按键**无论是否映射**都在边沿处直接吞（未映射的 OK 是原生
    /// Enter、方向键是原生方向键，不遮蔽就会漏进前台应用）。与常驻抑制族不同，
    /// 它不看门控总开关与遥控器在线状态：面板只可能在遥控器在线且按键可用时打开。
    /// 清零是 fail-open（面板关闭后立刻恢复原映射）。
    pub fn set_phrase_panel_mask(mask: u64) {
        PHRASE_PANEL_MASK.store(mask, Ordering::Relaxed);
    }

    /// 应用切换器会话的按键遮蔽掩码（`app_switcher::control_mask()`）。
    ///
    /// 与常用语面板同一口径：命中键不看映射与武装状态，直接吞；遥控器离线时
    /// 自动失效，避免永久劫持物理键盘。会话收尾必须清零。
    pub fn set_app_switcher_mask(mask: u64) {
        APP_SWITCHER_MASK.store(mask, Ordering::Relaxed);
    }

    /// 当前应用切换器遮蔽掩码（测试/诊断只读）。
    pub fn app_switcher_mask() -> u64 {
        APP_SWITCHER_MASK.load(Ordering::Relaxed)
    }

    /// 面板六个按键（OK/左/上/右/下/返回）的遮蔽掩码。
    pub fn phrase_panel_mask() -> u64 {
        [
            RemoteButton::Ok,
            RemoteButton::Left,
            RemoteButton::Up,
            RemoteButton::Right,
            RemoteButton::Down,
            RemoteButton::Back,
        ]
        .iter()
        .fold(0, |mask, button| mask | (1u64 << button.ordinal()))
    }

    fn phrase_panel_owned(button: RemoteButton) -> bool {
        // 遥控器离线（断连、睡眠、宿主重启）时不再遮蔽：此刻面板已不可操作，
        // 继续吞会把六个键（含**物理键盘**的 Enter/方向键/Back）永久吃掉。
        // 与 `remote_connected()` 的既有语义一致，也是对 `set_phrase_panel_mask`
        // "清零是 fail-open" 承诺的兜底（不依赖上层一定调到 reset/断连清理）。
        if !remote_connected() {
            return false;
        }
        (PHRASE_PANEL_MASK.load(Ordering::Relaxed) >> button.ordinal()) & 1 == 1
    }

    fn app_switcher_owned(button: RemoteButton) -> bool {
        // 与常用语面板同一 fail-open 兜底：遥控器离线后不得继续劫持物理键盘。
        if !remote_connected() {
            return false;
        }
        (APP_SWITCHER_MASK.load(Ordering::Relaxed) >> button.ordinal()) & 1 == 1
    }

    pub fn enhanced_owned_mask() -> u64 {
        ENHANCED_OWNED_MASK.load(Ordering::Relaxed)
    }

    /// 语音键报告层合成门禁（见 VOICE_SYNTH_ACTIVE 注释）。
    /// 写入方：rc003_bridge（鉴权后置位 / 变更 / 收尾回落）；读取方：ble.rs。
    pub fn set_voice_synth_active(active: bool) {
        VOICE_SYNTH_ACTIVE.store(active, Ordering::Relaxed);
    }

    pub fn voice_synth_active() -> bool {
        VOICE_SYNTH_ACTIVE.load(Ordering::Relaxed)
    }

    /// 报告层合成目标是否已配置（意图，不等回执）。写入方：rc003_bridge
    /// `set_voice_synth`；读取方：ble.rs 的设备级路径裁决。
    pub fn set_voice_synth_intended(intended: bool) {
        VOICE_SYNTH_INTENDED.store(intended, Ordering::Relaxed);
    }

    pub fn voice_synth_intended() -> bool {
        VOICE_SYNTH_INTENDED.load(Ordering::Relaxed)
    }

    /// 同步遥控器在线状态（ble.rs 在连接相位提交点调用）：
    /// 在线时常驻抑制键接管（吞 + 引擎执行映射动作）；离线时恢复
    /// 原生透传（物理键盘 Home/` 不被劫持）。
    pub fn set_remote_connected(connected: bool) {
        REMOTE_CONNECTED.store(connected, Ordering::Relaxed);
        if !connected {
            // 遥控器离线即 fail-open：应用切换器会话已不可继续，清掉遮蔽，
            // 避免物理键盘的 OK/方向/返回被继续吞掉。
            APP_SWITCHER_MASK.store(0, Ordering::Relaxed);
        }
    }

    /// Raw Input 监听器起止：监听器停止时门控不吞任何键（无归因来源）。
    pub fn set_listener_active(active: bool) {
        LISTENER_ACTIVE.store(active, Ordering::Relaxed);
        if !active {
            for slot in &ARMED_UNTIL_MS {
                slot.store(0, Ordering::Relaxed);
            }
            // 监听停止后没有归因来源：应用切换器会话无法继续，遮蔽 fail-open。
            APP_SWITCHER_MASK.store(0, Ordering::Relaxed);
        }
    }

    /// 监听器观察到遥控器按键活动（HID 报文或透传键盘事件）后武装该按键：
    /// 其键盘候选键在武装宽限内可被吞键归因。
    pub fn arm_button(button: RemoteButton, grace_ms: u64) {
        let until = now_ms() + grace_ms.max(1);
        ARMED_UNTIL_MS[button.ordinal()].store(until, Ordering::Relaxed);
    }

    /// 注册被吞键盘边沿的投递端（映射引擎）。
    pub fn set_edge_sink(sink: Arc<dyn Fn(ButtonEdge) + Send + Sync>) {
        let _ = EDGE_SINK.set(sink);
    }

    pub fn set_shortcut_capture_sink(sink: super::ShortcutCaptureCallback) {
        let _ = SHORTCUT_CAPTURE_SINK.set(sink);
    }

    /// 录入诊断快照（lib.rs 在开始/停止日志中记录；只读原子，任意线程可调用）。
    /// 判据：`keys_seen` 不涨 ⇒ 物理边沿没到本钩子（被更早安装的外部钩子吞掉，
    /// 链序 FIFO，见 docs/investigations/2026-09-27-ll-hook-chain-order-fifo.md）；
    /// `injected_skipped` 涨 ⇒ 外部钩子"吞下 + 重注入"；`calls_total` 是钩子被
    /// 系统调用的健康度基线（含未录入期间的每一键）。
    pub fn capture_diagnostics_summary() -> String {
        format!(
            "keys_seen={} injected_accepted={} unmapped_seen={} last_unmapped_vk=0x{:02X} last_unmapped_injected={} calls_total={} calls_injected={} gate_active={} capture_active={} bumps_ok={} bumps_failed={} last_bump_error={}",
            CAPTURE_KEYS_SEEN.load(Ordering::Relaxed),
            CAPTURE_INJECTED_ACCEPTED.load(Ordering::Relaxed),
            CAPTURE_UNMAPPED_SEEN.load(Ordering::Relaxed),
            LAST_UNMAPPED_VK.load(Ordering::Relaxed) & 0xFF,
            LAST_UNMAPPED_INJECTED.load(Ordering::Relaxed),
            HOOK_CALLS_TOTAL.load(Ordering::Relaxed),
            HOOK_CALLS_INJECTED.load(Ordering::Relaxed),
            GATE_ACTIVE.load(Ordering::Relaxed) as u8,
            SHORTCUT_CAPTURE_ACTIVE.load(Ordering::Relaxed) as u8,
            HOOK_BUMPS_OK.load(Ordering::Relaxed),
            HOOK_BUMPS_FAILED.load(Ordering::Relaxed),
            LAST_HOOK_ERROR.load(Ordering::Relaxed),
        )
    }

    pub fn set_shortcut_capture_active(active: bool) -> bool {
        if active && !GATE_ACTIVE.load(Ordering::Relaxed) {
            return false;
        }
        if active {
            // preheld 扫描：只扫钩子会报告的键盘 VK（is_hook_reported_vk），
            // 否则通用/鼠标 VK 的"按下"标志永远等不到释放沿清除。
            //
            // 注意：录音期**不做**任何钩子重装。输入法（微信输入法）的语音和弦
            // 与其钩子先于本应用安装，必须由应用层先让位（录入命令在主线程调用
            // sayall_windows::suspend_input_method_for_capture 把输入区域切到非
            // IME 布局），否则物理边沿到不了本钩子。
            use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
            let mut preheld = Vec::new();
            let mut pending = 0usize;
            for vk in 0x08u32..=0xFF {
                if !super::is_hook_reported_vk(vk) {
                    continue;
                }
                let down = unsafe { GetAsyncKeyState(vk as i32) } < 0;
                SHORTCUT_CAPTURE_PREHELD[vk as usize].store(down, Ordering::Relaxed);
                if down {
                    if let Some(key) = super::capture_key_code(vk, 0, false) {
                        pending += 1;
                        preheld.push(key);
                    }
                }
            }
            PREHELD_PENDING_COUNT.store(pending, Ordering::Relaxed);
            *super::PREHELD_CAPTURE_DRAIN.lock().unwrap() = preheld;
        }
        SHORTCUT_CAPTURE_ACTIVE.store(active, Ordering::Relaxed);
        true
    }

    pub fn swallowed_edge_count() -> u64 {
        SWALLOWED_EDGES.load(Ordering::Relaxed)
    }

    pub fn leaked_down_count() -> u64 {
        LEAKED_DOWNS.load(Ordering::Relaxed)
    }

    /// 常驻抑制吞键累计（见 PERSISTENT_SWALLOW_TOTAL 注释）。任意线程可调用。
    pub fn persistent_swallow_total() -> u64 {
        PERSISTENT_SWALLOW_TOTAL.load(Ordering::Relaxed)
    }

    /// 注入事件计数快照（用作 [`injected_echo_since`] 的起点）。
    pub fn injected_event_count() -> u64 {
        HOOK_CALLS_INJECTED.load(Ordering::Relaxed)
    }

    /// 钩子累计看到的键盘事件数（含注入）。与 `map_target` 一起落盘：
    /// 目标窗口前台期间这个数还在涨，说明"物理键仍能被钩子看到"，可把
    /// "目标按注入标记过滤"与"钩子整条链都没了"分开。
    pub fn hook_calls_total() -> u64 {
        HOOK_CALLS_TOTAL.load(Ordering::Relaxed)
    }

    /// 相对快照 `before` 的注入事件读数（见 [`super::InjectedEcho`]）。
    pub fn injected_echo_since(before: u64) -> super::InjectedEcho {
        super::InjectedEcho {
            count: injected_event_count().saturating_sub(before),
            vk: INJECTED_LAST_VK.load(Ordering::Relaxed) as u32,
            scan: INJECTED_LAST_SCAN.load(Ordering::Relaxed) as u32,
            flags: INJECTED_LAST_FLAGS.load(Ordering::Relaxed) as u32,
        }
    }

    /// 一次「可能进入 OS 的物理按下沿」计数（见 OBSERVATION_* 注释）。
    /// 只在透传/泄漏路径调用：门控吞下的边沿到不了输入框，注入事件在
    /// 调用点已排除（钩子线程只做原子操作）。
    pub(super) fn observe_os_visible_down(vk_code: u32) {
        if OBSERVATION_ACTIVE.load(Ordering::Relaxed) {
            observe_os_visible_down_in(vk_code, crate::foreground::own_process_is_foreground());
        }
    }

    /// 计数的可测核心（前台判据由调用方给出，纯逻辑单测覆盖）。
    ///
    /// 只在"可能成为往**测试输入框**打字"时计入：
    /// - 键本身要能产生文字（修饰键/功能键/方向键/媒体键不算）；
    /// - 按下当时不得有 Ctrl/Alt/Win 按住（那是系统/工具热键，例如截图
    ///   Win+Shift+S：Win、Shift、S 三个按下沿，旧口径把 S 计入 → 假阳性）。
    /// - **前台窗口必须是本应用**（2026-12-06 现场）：用户切输入法时在系统搜索/
    ///   设置里打字（"doubao shuru" 共 58 个按下沿），别的窗口的按键不可能落进
    ///   我们的输入框，旧口径把它算成手动输入、把成功的语音会话判死。跳过的键
    ///   计入 `OBSERVATION_FOREGROUND_SKIPS` 供现场归因。
    /// 阴性对照（在我们的输入框里直接用键盘打字）不受影响：那时前台就是本应用，
    /// 字母/数字/空格等没有修饰键按住时照常计入。
    pub(super) fn observe_os_visible_down_in(vk_code: u32, foreground_is_own: bool) {
        if !OBSERVATION_ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        if OBSERVATION_EXCLUDED_VK[(vk_code & 0xFF) as usize].load(Ordering::Relaxed) {
            return;
        }
        if !text_capable_vk(vk_code) {
            return;
        }
        if HELD_HOTKEY_MODS.load(Ordering::Relaxed) != 0 {
            return;
        }
        if !foreground_is_own {
            OBSERVATION_FOREGROUND_SKIPS.fetch_add(1, Ordering::Relaxed);
            return;
        }
        OBSERVATION_LAST_VK.store(vk_code as u64, Ordering::Relaxed);
        let index = OBSERVATION_PHYSICAL_DOWNS.fetch_add(1, Ordering::Relaxed) as usize;
        if index < OBSERVATION_KEYS_MAX {
            OBSERVATION_KEYS[index].store(vk_code & 0xFF, Ordering::Relaxed);
        }
    }

    /// 打开物理键观察窗口：返回窗口 id（从 1 递增；0 保留给"不可用"）。
    /// 重复调用关闭旧窗、重开新窗（新 id、计数清零）——旧 id 的 end 只会
    /// 得到 None。`exclude_vks` 见 OBSERVATION_EXCLUDED_VK 注释。
    pub fn begin_key_observation(exclude_vks: &[u32]) -> u64 {
        let _guard = OBSERVATION_WINDOW_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for slot in &OBSERVATION_EXCLUDED_VK {
            slot.store(false, Ordering::Relaxed);
        }
        for vk in exclude_vks {
            OBSERVATION_EXCLUDED_VK[(vk & 0xFF) as usize].store(true, Ordering::Relaxed);
        }
        OBSERVATION_PHYSICAL_DOWNS.store(0, Ordering::Relaxed);
        OBSERVATION_LAST_VK.store(u64::MAX, Ordering::Relaxed);
        OBSERVATION_FOREGROUND_SKIPS.store(0, Ordering::Relaxed);
        for slot in &OBSERVATION_KEYS {
            slot.store(0, Ordering::Relaxed);
        }
        // 掩码随窗清零：窗外状态不继承（其余按事件成对维护）。
        HELD_HOTKEY_MODS.store(0, Ordering::Relaxed);
        let id = OBSERVATION_WINDOW_ID.fetch_add(1, Ordering::Relaxed) + 1;
        OBSERVATION_ACTIVE.store(true, Ordering::Relaxed);
        id
    }

    /// 关闭观察窗口并返回计数；仅当前 id 有效（幂等：重复关闭、陈旧 id 与
    /// 未开窗都返回 None）。None = 计量不可靠，调用方按未知处理（fail-open，
    /// 不据此判定手动输入）。
    pub fn end_key_observation(window_id: u64) -> Option<u64> {
        let _guard = OBSERVATION_WINDOW_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if window_id == 0
            || !OBSERVATION_ACTIVE.load(Ordering::Relaxed)
            || OBSERVATION_WINDOW_ID.load(Ordering::Relaxed) != window_id
        {
            return None;
        }
        OBSERVATION_ACTIVE.store(false, Ordering::Relaxed);
        Some(OBSERVATION_PHYSICAL_DOWNS.load(Ordering::Relaxed))
    }

    /// 诊断：窗口内最后一次计入的虚拟键码（`None` = 未计入任何键）。
    /// 在 `end_key_observation` 之后读取，用于现场一次日志定位误报来源。
    pub fn observed_last_vk() -> Option<u32> {
        let value = OBSERVATION_LAST_VK.load(Ordering::Relaxed);
        if value == u64::MAX {
            None
        } else {
            Some(value as u32)
        }
    }

    /// 诊断：窗口内计入的按键码（按计入顺序，最多 `OBSERVATION_KEYS_MAX` 个）。
    /// 与 `observed_last_vk` 同一读取时机（`end_key_observation` 之后）。
    pub fn observed_keys() -> Vec<u32> {
        let counted = OBSERVATION_PHYSICAL_DOWNS
            .load(Ordering::Relaxed)
            .min(OBSERVATION_KEYS_MAX as u64) as usize;
        OBSERVATION_KEYS[..counted]
            .iter()
            .map(|slot| slot.load(Ordering::Relaxed))
            .collect()
    }

    /// 诊断：窗口内因「前台不是本应用」被跳过的、本可计入的按键数。
    /// 与 `observed_last_vk` 同一读取时机（`end_key_observation` 之后）。
    pub fn observed_foreground_skips() -> u64 {
        OBSERVATION_FOREGROUND_SKIPS.load(Ordering::Relaxed)
    }

    /// 门控是否"运行中"：
    /// - 生产构建 = 宿主进程钩子存活（`GATE_ACTIVE`，由宿主安装报告驱动，
    ///   宿主退出/断连即回落 false → 全透传 fail-open）；
    /// - 测试构建：KeyGate 句柄存活也计（引擎测试无宿主进程）。
    pub fn is_gate_thread_alive() -> bool {
        #[cfg(test)]
        if GATE_TEST_HANDLE_ALIVE.load(Ordering::Relaxed) {
            return true;
        }
        GATE_ACTIVE.load(Ordering::Relaxed)
    }

    /// Raw Input 监听器是否运行中（决定门控是否具备归因来源）。
    pub fn listener_active() -> bool {
        LISTENER_ACTIVE.load(Ordering::Relaxed)
    }
}

#[cfg(windows)]
pub use windows_impl::{
    app_switcher_mask, arm_button, begin_key_observation, capture_diagnostics_summary, configure,
    decide, end_key_observation, enhanced_owned_mask, hook_calls_total, injected_echo_since,
    injected_event_count, is_gate_thread_alive, leaked_down_count, listener_active,
    observed_foreground_skips, observed_keys, observed_last_vk, persistent_swallow_total,
    phrase_panel_mask, set_app_switcher_mask, set_edge_sink, set_enhanced_owned_mask,
    set_listener_active, set_persistent_mask, set_phrase_panel_mask, set_remote_connected,
    set_shortcut_capture_active, set_shortcut_capture_sink, set_voice_synth_active,
    set_voice_synth_intended, swallowed_edge_count, voice_synth_active, voice_synth_intended,
    KeyGate, HOLD_LEAKED, HOLD_NONE, HOLD_SWALLOWED_ALL,
};

/// 宿主消息路径（key_host 读线程调用；仅 crate 内可见）。
#[cfg(windows)]
pub(crate) use windows_impl::{
    handle_host_event, report_host_disconnected, report_host_hook_state,
};

#[cfg(not(windows))]
pub(crate) use fallback::{handle_host_event, report_host_disconnected, report_host_hook_state};

#[cfg(not(windows))]
mod fallback {
    use crate::raw_input::{ButtonEdge, RemoteButton};
    use std::sync::mpsc;

    #[derive(Debug, Default)]
    pub struct KeyGate;

    impl KeyGate {
        pub fn start() -> KeyGate {
            KeyGate
        }
        pub fn is_active(&self) -> bool {
            false
        }
    }

    pub fn configure(_enabled: bool, _mapped_mask: u64) {}
    pub fn set_persistent_mask(_mask: u64) {}
    pub fn set_phrase_panel_mask(_mask: u64) {}
    pub fn set_app_switcher_mask(_mask: u64) {}
    pub fn app_switcher_mask() -> u64 {
        0
    }
    pub fn phrase_panel_mask() -> u64 {
        0
    }
    pub fn set_enhanced_owned_mask(_mask: u64) {}
    pub fn enhanced_owned_mask() -> u64 {
        0
    }
    pub fn set_remote_connected(_connected: bool) {}
    pub fn set_listener_active(_active: bool) {}
    pub fn arm_button(_button: RemoteButton, _grace_ms: u64) {}
    pub fn set_edge_sink(_sink: std::sync::Arc<dyn Fn(ButtonEdge) + Send + Sync>) {}
    pub fn set_shortcut_capture_sink(_sink: super::ShortcutCaptureCallback) {}
    pub fn set_shortcut_capture_active(_active: bool) -> bool {
        false
    }
    pub(crate) fn handle_host_event(
        _vk_code: u32,
        _make_code: u16,
        _flags_raw: u32,
        _is_key_down: bool,
    ) -> bool {
        false
    }
    pub(crate) fn report_host_hook_state(_installed: bool, _error_code: Option<u32>) {}
    pub(crate) fn report_host_disconnected() {}
    pub fn swallowed_edge_count() -> u64 {
        0
    }
    pub fn capture_diagnostics_summary() -> String {
        "keys_seen=0 injected_accepted=0 unmapped_seen=0 last_unmapped_vk=0x00 last_unmapped_injected=0 calls_total=0 calls_injected=0 gate_active=0 capture_active=0 bumps_ok=0 bumps_failed=0 last_bump_error=0"
            .to_owned()
    }
    pub fn leaked_down_count() -> u64 {
        0
    }
    pub fn persistent_swallow_total() -> u64 {
        0
    }
    pub fn injected_event_count() -> u64 {
        0
    }
    pub fn hook_calls_total() -> u64 {
        0
    }
    pub fn injected_echo_since(_before: u64) -> super::InjectedEcho {
        super::InjectedEcho::default()
    }
    pub fn begin_key_observation(_exclude_vks: &[u32]) -> u64 {
        0
    }
    pub fn end_key_observation(_window_id: u64) -> Option<u64> {
        None
    }
    pub fn observed_last_vk() -> Option<u32> {
        None
    }

    pub fn observed_keys() -> Vec<u32> {
        Vec::new()
    }

    pub fn observed_foreground_skips() -> u64 {
        0
    }

    pub fn track_hotkey_mods(_vk_code: u32, _is_key_up: bool) {}

    pub fn set_voice_synth_active(_active: bool) {}
    pub fn voice_synth_active() -> bool {
        false
    }
    pub fn set_voice_synth_intended(_intended: bool) {}
    pub fn voice_synth_intended() -> bool {
        false
    }
    pub fn is_gate_thread_alive() -> bool {
        false
    }
    pub fn listener_active() -> bool {
        false
    }
}

#[cfg(not(windows))]
pub use fallback::*;

/// 门控测试串行锁（2026-09-28）。
///
/// 真实门控是**进程级单例**：`GATE_ACTIVE` 由钩子线程写入，`KeyGate::start()`
/// 与 `Drop` 都会改写它。同一测试二进制里并行跑的用例会互相污染——已复现的
/// 症状：`button_mapping::tests::hid_press_release_drives_single_action_tap`
/// 断言"门控未运行时不得注入"，却观察到别的用例还活着的门控而注入，随机失败
/// （单线程 156/156 全绿、多线程偶发红）。
///
/// 约定：**任何启停真实门控、或依赖"门控未运行"的用例都必须先持此锁**，
/// 使"同一时刻只有一个用例操作全局门控"成为显式不变量，而不是靠 sleep 让位。
#[cfg(test)]
pub(crate) static GATE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 取门控测试串行锁。中毒时不传播恐慌（上一个持锁用例失败不应连带挂掉后续
/// 用例，锁保护的只是全局门控的互斥，不涉及被保护数据的一致性）。
#[cfg(test)]
pub(crate) fn lock_gate_tests() -> std::sync::MutexGuard<'static, ()> {
    GATE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    use super::*;

    #[test]
    fn capture_protocol_preserves_sided_modifiers_and_letters() {
        assert_eq!(
            capture_key_code(0x5B, 0x5B, true),
            Some(KeyCode::LeftWindows)
        );
        assert_eq!(capture_key_code(0x4C, 0x26, false), Some(KeyCode::L));
        for (vk, key) in [
            (0x60, KeyCode::Numpad0),
            (0x61, KeyCode::Numpad1),
            (0x62, KeyCode::Numpad2),
            (0x63, KeyCode::Numpad3),
            (0x64, KeyCode::Numpad4),
            (0x65, KeyCode::Numpad5),
            (0x66, KeyCode::Numpad6),
            (0x67, KeyCode::Numpad7),
            (0x68, KeyCode::Numpad8),
            (0x69, KeyCode::Numpad9),
            (0x6A, KeyCode::NumpadMultiply),
            (0x6B, KeyCode::NumpadAdd),
            (0x6D, KeyCode::NumpadSubtract),
            (0x6E, KeyCode::NumpadDecimal),
            (0x6F, KeyCode::NumpadDivide),
            (0x90, KeyCode::NumLock),
            (0xBA, KeyCode::Oem1),
            (0xBB, KeyCode::OemPlus),
            (0xBC, KeyCode::OemComma),
            (0xBD, KeyCode::OemMinus),
            (0xBE, KeyCode::OemPeriod),
            (0xBF, KeyCode::Oem2),
            (0xC0, KeyCode::Oem3),
            (0xDB, KeyCode::Oem4),
            (0xDC, KeyCode::Oem5),
            (0xDD, KeyCode::Oem6),
            (0xDE, KeyCode::Oem7),
            (0xE2, KeyCode::Oem102),
        ] {
            assert_eq!(capture_key_code(vk, 0, false), Some(key), "vk=0x{vk:02X}");
        }
        assert_eq!(
            capture_key_code(0x11, 0x1D, true),
            Some(KeyCode::RightControl)
        );
        assert_eq!(
            capture_key_code(0x10, 0x36, false),
            Some(KeyCode::RightShift)
        );
        assert_eq!(capture_key_code(0xFF, 0x5E, false), None);
    }

    #[cfg(windows)]
    #[test]
    fn unmapped_injected_and_unarmed_keys_pass_through() {
        // 注入事件一律放行。
        assert!(!decide(
            0x0D, 0x1C, false, true, false, false, HOLD_NONE, true
        ));
        // 门控未就绪（未映射/关闭/监听器停止）一律放行。
        assert!(!decide(
            0x0D, 0x1C, false, false, false, true, HOLD_NONE, false
        ));
        // 已映射但未武装且非 0xFF：按下沿放行（泄漏，由监听器喂边沿）。
        assert!(!decide(
            0x0D, 0x1C, false, false, false, false, HOLD_NONE, true
        ));
        // 已武装：吞。
        assert!(decide(
            0x0D, 0x1C, false, false, false, true, HOLD_NONE, true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn vendor_vk_family_is_directly_attributed_without_arming() {
        // 返回键 VK 0xFF + make 0x6A：物理键盘不产生未分配 VK，直接归因吞键。
        assert!(decide(
            0xFF, 0x6A, false, false, true, false, HOLD_NONE, true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn menu_vk_apps_is_directly_attributed_without_arming() {
        // VK_APPS（0x5D）菜单键：物理键盘极罕见，纳入直接归因族——
        // 孤立首按（无武装）也吞，原生上下文菜单指令不再泄漏进 OS
        //（RC003 武装死锁的结构性残留，2026-09-06 用户报障菜单键双响应）。
        assert!(windows_impl::direct_attributed(0x5D));
        // 直接归因 → 未武装也吞。
        assert!(decide(
            0x5D, 0x5D, false, false, true, false, HOLD_NONE, true
        ));
        // 与 0xFF 族同款：注入的 VK_APPS 一律放行（防自吞反馈环）。
        assert!(!decide(
            0x5D, 0x5D, false, true, true, false, HOLD_NONE, true
        ));
        // 常见物理键 VK 不纳入直接归因（Home 0x24 / TV OEM_3 0xC0 / Enter 0x0D）。
        assert!(!windows_impl::direct_attributed(0x24));
        assert!(!windows_impl::direct_attributed(0xC0));
        assert!(!windows_impl::direct_attributed(0x0D));
        assert!(windows_impl::direct_attributed(0xFF));
        // 电源键 VK_SLEEP 形态：罕见物理键，直接归因（防孤立泄漏触发系统睡眠）。
        assert!(windows_impl::direct_attributed(0x5F));
    }

    #[cfg(windows)]
    #[test]
    fn persistent_suppression_folds_into_no_arm_attribution() {
        // 常驻抑制键（Home/TV"遥控器优先"）在钩子层折算进"无需武装归因"参数：
        // 已映射 + 遥控器在线 → 未武装也吞（孤立冷首按单响应，2026-09-07 方案 C）。
        assert!(decide(
            0xC0, 0x35, false, false, true, false, HOLD_NONE, true
        ));
        // UP 沿仍按配对裁决：DOWN 全吞 → UP 吞（防粘键规则不变）。
        assert!(decide(
            0xC0,
            0x35,
            true,
            false,
            true,
            false,
            HOLD_SWALLOWED_ALL,
            true
        ));
        // 注入一律放行（自家注入与其他程序注入不受常驻抑制影响）。
        assert!(!decide(
            0xC0, 0x35, false, true, true, false, HOLD_NONE, true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn up_edge_consumes_pairing_entry_even_when_leaked() {
        // UP 沿无论吞放都消费配对条目（take_up_pairing）：
        // 泄漏污染只在"本次按住"内生效，不跨按住残留。
        let mut pairing = std::collections::HashMap::new();
        // 第一次按住：DOWN 泄漏（false）→ UP 放行且条目被消费。
        pairing.insert((0x5D, 0x5D), false);
        assert!(!windows_impl::take_up_pairing(&mut pairing, (0x5D, 0x5D)));
        assert!(pairing.is_empty(), "泄漏条目必须在 UP 沿清除");
        // 第二次按住：DOWN 全吞 → UP 吞（不受上一次泄漏污染）。
        pairing.insert((0x5D, 0x5D), true);
        assert!(windows_impl::take_up_pairing(&mut pairing, (0x5D, 0x5D)));
        assert!(pairing.is_empty(), "全吞条目同样在 UP 沿清除");
        // 配对未知（钩子中途启动）→ 放行。
        assert!(!windows_impl::take_up_pairing(&mut pairing, (0x5D, 0x5D)));
    }

    #[cfg(windows)]
    #[test]
    fn up_edge_follows_down_pairing_only() {
        // DOWN 全吞 → UP 吞。
        assert!(decide(
            0x0D,
            0x1C,
            true,
            false,
            false,
            false,
            HOLD_SWALLOWED_ALL,
            true
        ));
        // DOWN 泄漏（等待武装超时）→ UP 必放行，即使已武装（防粘键规则）。
        assert!(!decide(
            0x0D,
            0x1C,
            true,
            false,
            false,
            true,
            HOLD_LEAKED,
            true
        ));
        // 配对未知（钩子中途启动）→ UP 放行。
        assert!(!decide(
            0x0D, 0x1C, true, false, false, true, HOLD_NONE, true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn capture_pairs_edges_across_deactivation_and_restart_boundaries() {
        let win = (0x5B, 0x5B);
        let mut pairing = std::collections::HashSet::new();
        // 录入中吞 DOWN；界面完成录入并关闭后，自动重复 DOWN 与最终 UP
        // 仍按同一次按住全部吞掉。
        assert!(windows_impl::update_capture_pairing(
            &mut pairing,
            win,
            true,
            true
        ));
        assert!(windows_impl::update_capture_pairing(
            &mut pairing,
            win,
            true,
            false
        ));
        assert!(windows_impl::update_capture_pairing(
            &mut pairing,
            win,
            false,
            false
        ));
        assert!(pairing.is_empty());

        // 钩子/进程在按住中重启时没有历史 DOWN 所有权，孤立 UP 必须放行。
        let mut after_restart = std::collections::HashSet::new();
        assert!(!windows_impl::update_capture_pairing(
            &mut after_restart,
            win,
            false,
            false
        ));
    }

    /// 观察窗口测试串行锁：窗口状态是进程级静态量，同一测试二进制内并行
    /// 跑的两个用例会互相改写（与 GATE_TEST_LOCK 同因）。
    #[cfg(windows)]
    static OBSERVATION_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[cfg(windows)]
    fn lock_observation_tests() -> std::sync::MutexGuard<'static, ()> {
        OBSERVATION_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[cfg(windows)]
    #[test]
    fn observation_window_counts_os_visible_physical_downs_only() {
        let _lock = lock_observation_tests();
        let id = windows_impl::begin_key_observation(&[0x48]);
        assert!(id > 0, "开窗返回非零 id");
        assert_eq!(
            windows_impl::observed_last_vk(),
            None,
            "新窗口尚未计入任何键"
        );
        assert!(windows_impl::observed_keys().is_empty());
        // 普通字母按下沿：计数（会进入 OS，可能是手动输入）。
        windows_impl::observe_os_visible_down_in(0x41, true);
        // 排除集内的合成和弦键：不计（它必须到达输入法/工具）。
        windows_impl::observe_os_visible_down_in(0x48, true);
        assert_eq!(
            windows_impl::observed_last_vk(),
            Some(0x41),
            "被排除的键不得覆盖最后计入键"
        );
        assert_eq!(windows_impl::observed_keys(), vec![0x41]);
        assert_eq!(windows_impl::end_key_observation(id), Some(1));
        // 幂等：重复关闭与陈旧 id 都是 None（迟到回调不得读新窗）。
        assert_eq!(windows_impl::end_key_observation(id), None);
        assert_eq!(windows_impl::end_key_observation(0), None);
    }

    #[cfg(windows)]
    #[test]
    fn observation_window_rotates_ids_and_resets_excludes() {
        let _lock = lock_observation_tests();
        let first = windows_impl::begin_key_observation(&[0x53]);
        windows_impl::observe_os_visible_down_in(0x53, true); // 旧窗内被排除
        assert_eq!(windows_impl::observed_last_vk(), None);
        let second = windows_impl::begin_key_observation(&[]);
        assert!(second > first, "新窗 id 单调递增");
        assert_eq!(
            windows_impl::end_key_observation(first),
            None,
            "旧窗 id 不得读取或关闭新窗"
        );
        // 排除集随窗口重置：新窗未排除 0x53，计数生效。
        windows_impl::observe_os_visible_down_in(0x53, true);
        assert_eq!(windows_impl::observed_last_vk(), Some(0x53));
        assert_eq!(windows_impl::end_key_observation(second), Some(1));
    }

    /// 2026-10-13 现场误报回归：截图热键（Win+Shift+S）与功能键不得被算成
    /// "键盘打字"；Shift+字母（打大写）与裸字母仍必须计入（阴性对照不放松）。
    #[cfg(windows)]
    #[test]
    fn observation_ignores_modifiers_and_hotkey_combos() {
        let _lock = lock_observation_tests();
        // 纯修饰键按下沿（Win / Shift / Ctrl）：不算打字。
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::observe_os_visible_down_in(0x5B, true);
        windows_impl::observe_os_visible_down_in(0xA0, true);
        windows_impl::observe_os_visible_down_in(0x11, true);
        assert_eq!(windows_impl::observed_last_vk(), None);
        assert_eq!(windows_impl::end_key_observation(id), Some(0));

        // Win+Shift+S（现场形态）：S 在 Win 按住期间按下 → 不算。
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::track_hotkey_mods(0x5B, false);
        windows_impl::observe_os_visible_down_in(0x53, true);
        assert_eq!(windows_impl::end_key_observation(id), Some(0));
        // 对照：放开 Win 之后再按 S，算打字（同一实现、不同按住状态）。
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::track_hotkey_mods(0x5B, true);
        windows_impl::observe_os_visible_down_in(0x53, true);
        assert_eq!(windows_impl::end_key_observation(id), Some(1));

        // Shift+字母（打大写）算打字：Shift 不抑制计数。
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::track_hotkey_mods(0x10, false);
        windows_impl::observe_os_visible_down_in(0x54, true);
        assert_eq!(windows_impl::end_key_observation(id), Some(1));
        windows_impl::track_hotkey_mods(0x10, true);

        // 功能键 / 方向键 / 截图键（裸 PrintScreen）：不算。
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::observe_os_visible_down_in(0x74, true);
        windows_impl::observe_os_visible_down_in(0x25, true);
        windows_impl::observe_os_visible_down_in(0x2C, true);
        assert_eq!(windows_impl::end_key_observation(id), Some(0));

        // 掩码随窗清零：上一窗遗留的 Win 位不得泄漏到下一窗。
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::observe_os_visible_down_in(0x53, true);
        assert_eq!(windows_impl::end_key_observation(id), Some(1));
    }

    /// 诊断列表：计入的键按顺序记录（一次日志拉取即可定位误报来源）。
    #[cfg(windows)]
    #[test]
    fn observation_records_counted_key_list() {
        let _lock = lock_observation_tests();
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::observe_os_visible_down_in(0x48, true);
        windows_impl::observe_os_visible_down_in(0x10, true); // Shift：不计
        windows_impl::observe_os_visible_down_in(0x4A, true);
        assert_eq!(windows_impl::observed_keys(), vec![0x48, 0x4A]);
        assert_eq!(windows_impl::end_key_observation(id), Some(2));
    }

    /// 2026-12-06 现场误报回归：向导等待期间用键盘在**别的窗口**（系统搜索/设置）
    /// 里输入 "doubao shuru" 切换输入法，58 个按下沿把一次成功的语音会话判成
    /// `voice.manual_input`。观察窗口只统计前台是本应用时的按键；阴性对照
    /// （在我们的输入框里打字）不受影响，跳过的键要有诊断计数。
    #[cfg(windows)]
    #[test]
    fn observation_ignores_typing_while_another_app_is_foreground() {
        let _lock = lock_observation_tests();
        let id = windows_impl::begin_key_observation(&[]);
        windows_impl::observe_os_visible_down_in(0x44, false); // D
        windows_impl::observe_os_visible_down_in(0x4F, false); // O
        assert_eq!(windows_impl::observed_last_vk(), None);
        assert!(windows_impl::observed_keys().is_empty());
        assert_eq!(
            windows_impl::observed_foreground_skips(),
            2,
            "被前台判据跳过的键要留痕，供现场一次日志归因"
        );
        // 前台是我们的窗口（真实输入框打字）：照常计入（阴性对照不放松）。
        windows_impl::observe_os_visible_down_in(0x42, true);
        assert_eq!(windows_impl::observed_last_vk(), Some(0x42));
        assert_eq!(windows_impl::end_key_observation(id), Some(1));

        // 诊断计数随窗清零。
        let id = windows_impl::begin_key_observation(&[]);
        assert_eq!(windows_impl::observed_foreground_skips(), 0);
        assert_eq!(windows_impl::end_key_observation(id), Some(0));
    }

    #[cfg(windows)]
    #[test]
    fn capture_diagnostics_summary_exposes_all_probe_fields() {
        // 诊断字段名是日志契约（真机归因直接依赖）：拼写漂移会让"零边沿"
        // 类报障失去可观测性，此处锁定字段集合。
        let summary = capture_diagnostics_summary();
        for field in [
            "keys_seen=",
            "injected_accepted=",
            "unmapped_seen=",
            "last_unmapped_vk=",
            "last_unmapped_injected=",
            "calls_total=",
            "calls_injected=",
            "gate_active=",
            "capture_active=",
            "bumps_ok=",
            "bumps_failed=",
            "last_bump_error=",
        ] {
            assert!(summary.contains(field), "missing {field} in {summary}");
        }
    }

    /// 录入期准入裁决：注入副本必须在录入期被接受（否则被外部钩子吞掉的
    /// 完成键永远录不到），非录入期必须透传（防自吞）。
    /// 非 Windows 亦可运行——这是本修复的核心判据。
    #[test]
    fn injected_edges_are_accepted_only_during_capture() {
        assert!(super::injected_edge_is_passthrough(false, true));
        assert!(!super::injected_edge_is_passthrough(false, false));
        assert!(!super::injected_edge_is_passthrough(true, true));
        assert!(!super::injected_edge_is_passthrough(true, false));
    }

    /// 边沿来源随注入标记变化，且序列化为日志可直接读出的字符串。
    #[test]
    fn edge_source_distinguishes_injected_copies() {
        assert_eq!(super::EdgeSource::Real.as_str(), "real");
        assert_eq!(super::EdgeSource::Injected.as_str(), "injected");
        let edge = super::ShortcutCaptureEdge {
            key: super::KeyCode::LeftWindows,
            is_pressed: true,
            source: super::EdgeSource::Injected,
        };
        let json = serde_json::to_string(&edge).expect("edge 应可序列化");
        assert!(json.contains("\"source\":\"injected\""), "{json}");
        assert!(json.contains("\"isPressed\":true"), "{json}");
    }

    #[cfg(not(windows))]
    #[test]
    fn fallback_gate_is_inert_off_windows() {
        let gate = super::KeyGate::start();
        assert!(!gate.is_active());
        super::configure(true, u64::MAX);
        assert_eq!(super::swallowed_edge_count(), 0);
    }

    #[test]
    fn preheld_scan_reports_only_hook_reported_keyboard_keys() {
        // 鼠标/保留 VK（0x00-0x07）与通用修饰 VK（0x10/0x11/0x12）不参与
        // preheld 扫描：前者不产生键盘事件，后者不会作为 vkCode 出现在钩子
        // 事件里，其"按下"标志永远等不到释放沿清除（会永久阻塞武装）。
        // 专用 VK 正常上报；未映射 VK（0xFF）不计数、不入列表。
        let (keys, pending) = super::collect_preheld_keys(|vk| {
            matches!(vk, 0x01 | 0x10 | 0x11 | 0x12 | 0x5B | 0xA2 | 0xFF)
        });
        assert_eq!(
            keys,
            vec![super::KeyCode::LeftWindows, super::KeyCode::LeftControl]
        );
        // 只统计可捕获的键盘键：鼠标 0x01、未映射 0xFF 不计。
        assert_eq!(pending, 2);
    }

    #[test]
    fn preheld_scan_skips_released_keys() {
        let (keys, pending) = super::collect_preheld_keys(|vk| vk == 0xA4);
        assert_eq!(keys, vec![super::KeyCode::LeftAlt]);
        assert_eq!(pending, 1);
    }
}
