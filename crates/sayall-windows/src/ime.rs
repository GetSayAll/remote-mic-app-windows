//! 微信输入法（WeType）桌面级激活。
//!
//! 背景（2026-09-05 持锁实验实锤，Testing\investigation\p-ime-experiment.ps1
//! 与 examples\ime_probe_mta.rs，判据 = ConsentStore 开麦时间戳）：
//! - WeType 的语音热键（Ctrl+Win）**只有当 WeType 是当前会话的活动输入法时
//!   才生效**：会话切到微软拼音时注入和弦不开麦，切回 WeType 后恢复触发。
//! - Windows 按应用记忆输入法——用户在其他应用用过别的输入法后，这些应用
//!   的会话里 WeType 不活跃，语音键表现为"无法唤起"（与输入框聚焦无关：
//!   桌面/资源管理器聚焦 6/6 照常触发，p-focus-experiment.ps1）。
//! - **COM 套间陷阱（2026-09-05 MTA 探针实锤，examples\ime_probe_mta.rs）**：
//!   `ActivateProfile` 从 MTA 线程调用返回 S_OK 但**不生效**；必须从 STA
//!   线程调用才真正切换。早期实验在 PowerShell（STA）里验证通过，部署后
//!   应用从 BLE 工作线程（MTA）调用——修复形同虚设。
//! - **冷切换重绑延迟（2026-09-05 真机日志实锤，kb-live.log 10:31:40 会话）**：
//!   会话从未激活过 WeType 时，`ActivateProfile` 返回后目标应用的输入法
//!   会话重绑是异步的——紧跟的和弦落在旧会话（LWin 穿透、无 0xFC、微信
//!   无反应）；第二次起会话已是 WeType，立即触发。表现为"首次按失败、
//!   第二次起正常"。修复：先用 `GetActiveProfile` 判定当前会话状态——
//!   已是 WeType（热路径）零延迟注入；需要切换（冷路径）才激活并等待
//!   重绑窗口后再返回。
//!
//! 方案（参考 macOS 版 PreferredInputSourceMonitor 的"保证语音工具是活动
//! 输入源"职责设计）：注入和弦前，在临时 STA 线程上用公开 TSF API
//! （ITfInputProcessorProfileMgr + TF_IPPMF_FORSESSION；官方语义是
//! “Activate this profile for all threads in the current desktop”——作用于
//! **当前桌面的所有线程**，包括任务栏、开始菜单、搜索与其他进程，不是仅本应用）
//! 确保 WeType 为当前会话输入法。因此该调用只能由用户显式触发（按下语音键或
//! 主动选择工具）；启动恢复不得触发（Issue #367）。
//!
//! 护栏：激活失败或超时只记录提示并按原行为注入（绝不比现状更差）；幂等
//! ——WeType 已活跃时重复激活无害；STA 线程一次性的（创建→调用→退出，
//! 全部同线程内完成，无跨套间封送、无需消息泵），通信走 channel 有界
//! 等待（500ms）防卡 BLE 工作线程；仅在配置了按住说话快捷键的语音会话上
//! 调用。
//!
//! 2026-10-01 泛化：目标不再写死 WeType，而是按**用户选的输入工具**
//! （`AppSettings.voice_input_tool`）决定——豆包输入法同款配方（STA +
//! `TF_IPPMF_FORSESSION` + 冷路径重绑等待），GUID 由 `examples/doubao_ime_probe.rs`
//! 真机取得并读回验证。Vokie / 「其他工具」不切输入法（`NotRequired`）。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use sayall_core::settings::VoiceInputTool;
use windows::core::GUID;
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::TextServices::{
    ITfInputProcessorProfileMgr, ITfInputProcessorProfiles, GUID_TFCAT_TIP_KEYBOARD,
    TF_INPUTPROCESSORPROFILE, TF_IPPMF_FORSESSION, TF_PROFILETYPE_INPUTPROCESSOR,
};

/// TF_InputProcessorProfiles（msctf.dll，公开 COM 类）。
const CLSID_TF_INPUT_PROCESSOR_PROFILES: GUID =
    GUID::from_u128(0x33c53a50_f456_4884_b049_85fd643e_cfed);

/// 微信输入法（WeType）的 TSF CLSID 与 Profile GUID（公开稳定标识；
/// 来自本机输入法列表 `0804:{86598FB9-…}{607FDF85-…}`，2.1.3.18 实测）。
const WETYPE_CLSID: GUID = GUID::from_u128(0x86598fb9_66a2_463e_b9c2_aeb906d477ad);
const WETYPE_PROFILE: GUID = GUID::from_u128(0x607fdf85_fcc8_4dbd_a365_41296f980c9c);
/// 豆包输入法的 TSF CLSID 与 Profile GUID（2026-10-01 探针实测：
/// `examples/doubao_ime_probe.rs`；同一把 0804 配置，registry Description=豆包输入法，
/// Enable=1；激活后 GetActiveProfile 读回即为该组合，非仅 S_OK）。
const DOUBAO_CLSID: GUID = GUID::from_u128(0x9d2b2e2b_3c93_4d2f_9d35_6eeb85f0d2b0);
const DOUBAO_PROFILE: GUID = GUID::from_u128(0x2b4d4b3a_4d4f_4c0a_8e66_7f771a2b9c10);
const LANGID_ZH_CN: u16 = 0x0804;

/// 一个语音工具对应的 TSF 会话级目标输入法配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImeProfile {
    clsid: GUID,
    guid_profile: GUID,
    /// 日志标签（不落 GUID、不落路径）。
    pub label: &'static str,
}

const WETYPE_IME: ImeProfile = ImeProfile {
    clsid: WETYPE_CLSID,
    guid_profile: WETYPE_PROFILE,
    label: "wechat",
};
const DOUBAO_IME: ImeProfile = ImeProfile {
    clsid: DOUBAO_CLSID,
    guid_profile: DOUBAO_PROFILE,
    label: "doubao",
};

/// 工具 → 需要确保为当前会话活动输入法的目标。
///
/// 只有"自身是输入法"的工具才需要切：Vokie / Typeless 是桌面程序（不受输入法
/// 影响），「其他工具」由用户自备输入法，三者都返回 `None`——**绝不**替它们切
/// 输入法（2026-09-29 真机实证：误切会让豆包路径被切成微信输入法）。
pub fn ime_target_for(tool: VoiceInputTool) -> Option<ImeProfile> {
    match tool {
        VoiceInputTool::Wechat => Some(WETYPE_IME),
        VoiceInputTool::Doubao => Some(DOUBAO_IME),
        VoiceInputTool::Vokie | VoiceInputTool::Typeless | VoiceInputTool::Other => None,
    }
}
/// STA 激活线程的有界等待：正常 <10ms，500ms 只是防卡上限。
const ACTIVATION_JOIN_TIMEOUT: Duration = Duration::from_millis(500);
/// 冷切换后的会话重绑等待：`ActivateProfile` 返回 ≠ 目标应用完成输入法
/// 重绑（2026-09-05 首按失败实证）；热路径不付此代价。
const SESSION_REBIND_SETTLE: Duration = Duration::from_millis(50);

/// 激活代次计数器。新请求递增；旧 STA 线程在检查点发现代次过期后不再重试、
/// 读回或做焦点往返，避免 500ms 超时后的迟到切换干扰新选择。
///
/// 抽成值类型只为可测：语义（新请求替代旧请求、`invalidate` 让所有已发放
/// 代次过期）不依赖进程全局状态，单测可直接构造实例钉住。
struct ActivationGeneration(AtomicU64);

impl ActivationGeneration {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    /// 发放下一代（调用方即成为“当前请求”）。
    fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    fn is_current(&self, generation: u64) -> bool {
        self.0.load(Ordering::Acquire) == generation
    }

    /// 让所有已发放代次过期（工具选择/恢复变化时调用）。
    fn invalidate(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

static ACTIVATION_GENERATION: ActivationGeneration = ActivationGeneration::new();

/// 串行化输入法会话激活（`sta_ensure_ime`）：旧调用即使在阻塞中迟到完成，
/// 也不会和新调用并发把桌面切回旧目标。新调用排队后按自己的代次决定是否执行；
/// 焦点往返在锁外执行，不阻塞后续切换。
///
/// `cycle_wetype_profile` 是独立的休眠唤醒路径，不在这把锁内，也不检查代次：
/// 它的两步切换（切到临时输入法 → 切回 WeType）若与新选择交错，第二步仍可能
/// 落在新选择之后覆盖它。不取锁只是改变交错方式，并不消除覆盖——已知边界，
/// 待独立修复（见 Bugs/2026-11-13-ime-readback-timeout-late-activation.md）。
static ACTIVATION_LOCK: Mutex<()> = Mutex::new(());

fn next_activation_generation() -> u64 {
    ACTIVATION_GENERATION.next()
}

fn is_current_activation(generation: u64) -> bool {
    ACTIVATION_GENERATION.is_current(generation)
}

/// 工具选择/恢复变化时调用：让在跑的旧激活在下一个检查点退出。
/// 不等待、不阻塞；旧线程可能已经完成 `ActivateProfile`，但不会再重试、
/// 读回或做焦点往返。
pub(crate) fn invalidate_activation_generation() {
    ACTIVATION_GENERATION.invalidate();
}

/// 激活结果。
///
/// - `AlreadyActive`：当前线程读回已是目标输入法（热路径，可零延迟注入）；
/// - `Switched`：本次执行了切换，且读回确认；
/// - `SwitchedUnverified`：`ActivateProfile` 已成功返回，但读回不可用或仍不是目标。
///   桌面级切换的读回本身不可靠（见模块头），**不能据此判定激活失败**；
/// - `TimedOut`：调用方 500ms 有界等待超时，STA 线程仍在后台完成；最终结果由
///   `ime_activation_worker` 日志给出；
/// - `Superseded`：已有更新的激活请求，本次在检查点主动退出；
/// - `SkippedSelfForeground`：前台是 SayAll 自身窗口，已跳过激活；
/// - `NotRequired`：该工具不需要切输入法（Vokie / 其他工具）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeActivation {
    AlreadyActive,
    Switched,
    SwitchedUnverified,
    TimedOut,
    Superseded,
    SkippedSelfForeground,
    NotRequired,
}

impl ImeActivation {
    /// 诊断日志用的稳定标记（与 `ime_activation outcome=` 同词表）。
    pub(crate) fn log_token(&self) -> &'static str {
        match self {
            ImeActivation::AlreadyActive => "already_active",
            ImeActivation::Switched => "switched",
            ImeActivation::SwitchedUnverified => "switched_unverified",
            ImeActivation::TimedOut => "timed_out",
            ImeActivation::Superseded => "superseded",
            ImeActivation::SkippedSelfForeground => "skipped_self_foreground",
            ImeActivation::NotRequired => "not_required",
        }
    }
}

/// 结果 → 日志 `outcome` token；调用方与 STA 线程共用，避免两处口径漂移。
fn activation_outcome_token(result: &Result<ImeActivation, String>) -> &'static str {
    match result {
        Ok(activation) => activation.log_token(),
        Err(_) => "failed",
    }
}

/// 结果 → `(error_domain, error_code, retryable)`。
///
/// 超时和读回不可用都不是“激活失败”：
/// - `TimedOut`：后台线程可能仍在完成，下一次按下会重试；
/// - `SwitchedUnverified`：`ActivateProfile` 已成功返回，只是读回不可信；
/// - `Superseded`：被新请求替代，不是错误。
fn activation_diagnostics(
    result: &Result<ImeActivation, String>,
) -> (&'static str, &'static str, bool) {
    match result {
        Ok(ImeActivation::TimedOut) => ("tsf", "activation_timeout", true),
        Ok(ImeActivation::SwitchedUnverified) => ("tsf", "verify_unavailable", false),
        Ok(ImeActivation::Superseded) => ("none", "superseded", false),
        Ok(_) => ("none", "none", false),
        Err(_) => ("tsf", "activation_failed", true),
    }
}

/// 是否需要真的调用 `ActivateProfile`（纯判定，单测覆盖）。
///
/// `force = true` 用于救回路径（2026-10-28）：`GetActiveProfile` 在新 STA 线程上
/// 读到的是**本进程**会话，看不见目标窗口（Windows 按应用记忆输入法），
/// `active_is_target` 是假阳性；此时必须无视它强制切一次。
fn should_activate(active_is_target: bool, force: bool) -> bool {
    force || !active_is_target
}

/// 前台窗口是否属于 SayAll 自身进程。
///
/// 会话级 TSF 激活作用于焦点窗口——焦点落在自己的 WebView 时，把微信
/// 输入法切进自己的设置窗口毫无收益（听写需要目标应用的文本框），且
/// 实证会使 WebView2 整页重载（Bugs/2026-09-12：0x04 后 ime_activation
/// 失败/成功均伴随 document_load，热路径会话零重载）。调用方据此跳过。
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

/// 前台窗口诊断探针（2026-10-09，Andy 同意加日志）：进程号 + 窗口类名**稳定哈希**。
///
/// 类名哈希用于跨日志回答"失败与成功的那几按是不是打在同一个窗口类型上"
/// （如 Chromium 类窗口 vs 记事本），不落盘明文类名；FNV-1a 64 位取高 32 位、
/// 输出 8 位十六进制，跨进程与版本稳定（类名先转小写再哈希）。
///
/// 2026-10-28 扩两个字段（现场：微信在前台时按下不触发微信输入法，而应用
/// 侧 `ime_query` 全程 `already_active`，日志无法回答"目标窗口到底认哪个输入法、
/// 焦点在不在可输入控件上"）：
/// - `hkl`：前台线程的键盘布局（`GetKeyboardLayout`，**按应用记忆输入法**时
///   不同窗口会给出不同值）——非零且与微信输入法一致才说明目标窗口真的在用她；
/// - `focus_class`：`GetGUIThreadInfo` 给出的焦点控件类名哈希——区分
///   "焦点在输入框" 与 "焦点在列表/工具栏"（后者任何输入法都不会开麦）。
///
/// 两者都只落哈希/十六进制，不含明文类名与用户数据。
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

/// 有界等待"前台不再是我们自己"的预算与步进（2026-10-09 预对齐竞态修复）。
///
/// 为什么需要：窗口失焦事件（`WindowEvent::Focused(false)`）到达时，新窗口
/// 往往还没完成激活，`GetForegroundWindow()` 仍可能指向我们自己；旧实现直接
/// 在这一瞬间判断并**一次性消费**布防，于是对齐被 `skipped_self_foreground`
/// 吞掉且不再重试（真机实证 2026-10-09：`last_switch_age_ms=never`）。
pub(crate) const PREALIGN_SETTLE_BUDGET_MS: u64 = 500;
pub(crate) const PREALIGN_SETTLE_POLL_MS: u64 = 25;

/// 有界等待的结果（进日志：一次拉取即可归因"等没等到、等了多久"）。
pub(crate) struct ForegroundSettle {
    pub elapsed_ms: u128,
    pub polls: u32,
    pub still_self: bool,
}

/// 纯判定（单测覆盖）：`samples[i]` = 第 i 次轮询时"前台是否仍是本进程"。
/// 首次出现 `false` 即视为新窗口已接管；全 `true`（含空样本）视为未让出。
#[derive(Debug, PartialEq, Eq)]
enum SettleOutcome {
    SettledAfter(u32),
    StillSelf,
}

fn settle_outcome(samples: &[bool]) -> SettleOutcome {
    match samples.iter().position(|still_self| !*still_self) {
        Some(index) => SettleOutcome::SettledAfter((index + 1) as u32),
        None => SettleOutcome::StillSelf,
    }
}

/// 有界等待：轮询 `foreground_is_self()` 到"不再是自己"或预算耗尽。
/// 判定统一走 `settle_outcome`（单一来源），时间只负责"何时放弃"。
pub(crate) fn wait_until_foreground_settles(budget_ms: u64, poll_ms: u64) -> ForegroundSettle {
    let started = std::time::Instant::now();
    let mut samples: Vec<bool> = Vec::new();
    loop {
        samples.push(foreground_is_self());
        let exhausted = started.elapsed().as_millis() as u64 >= budget_ms;
        match settle_outcome(&samples) {
            SettleOutcome::SettledAfter(polls) => {
                return ForegroundSettle {
                    elapsed_ms: started.elapsed().as_millis(),
                    polls,
                    still_self: false,
                };
            }
            SettleOutcome::StillSelf if exhausted => {
                return ForegroundSettle {
                    elapsed_ms: started.elapsed().as_millis(),
                    polls: samples.len() as u32,
                    still_self: true,
                };
            }
            SettleOutcome::StillSelf => {
                std::thread::sleep(std::time::Duration::from_millis(poll_ms));
            }
        }
    }
}

#[cfg(test)]
mod prealign_settle_tests {
    use super::{settle_outcome, SettleOutcome};

    #[test]
    fn settle_stops_at_the_first_non_self_sample() {
        assert_eq!(settle_outcome(&[false]), SettleOutcome::SettledAfter(1));
        assert_eq!(
            settle_outcome(&[true, false]),
            SettleOutcome::SettledAfter(2)
        );
        assert_eq!(
            settle_outcome(&[true, true, false]),
            SettleOutcome::SettledAfter(3)
        );
    }

    #[test]
    fn settle_reports_still_self_when_every_sample_is_self() {
        assert_eq!(settle_outcome(&[]), SettleOutcome::StillSelf);
        assert_eq!(settle_outcome(&[true]), SettleOutcome::StillSelf);
        assert_eq!(
            settle_outcome(&[true, true, true]),
            SettleOutcome::StillSelf
        );
    }
}

/// 切换触发场景（日志 `scope=`）：报障时一次日志拉取即可归因"这次切换是谁要求的"。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImeSwitchScope {
    /// 按下语音键时的兜底切换（本次按下可能赶不上，为下一次按下生效）。
    VoicePress,
    /// 用户刚在连接页选中输入工具后的一次性对齐（2026-10-03，离开自身窗口焦点后执行）。
    ToolSelect,
    /// 按下确认未响应后的救回对齐（2026-10-28，强制切一次）。
    VoiceHeal,
}

impl ImeSwitchScope {
    fn label(self) -> &'static str {
        match self {
            ImeSwitchScope::VoicePress => "voice_press",
            ImeSwitchScope::ToolSelect => "tool_select",
            ImeSwitchScope::VoiceHeal => "voice_heal",
        }
    }
}

/// 确保 `tool` 对应的输入法是当前会话的活动输入法（幂等）。
///
/// 必须在 STA 线程上执行（MTA 调用返回 S_OK 但不生效，见模块注释）；
/// 本函数自行创建临时 STA 线程并经 channel 有界等待结果，对调用方
/// （BLE 工作线程，MTA）透明。返回 Err 时调用方记录提示后仍按原行为
/// 注入——激活失败不阻断语音。500ms 超时返回 `Ok(TimedOut)`（未决，
/// 不置 `last_error`），STA 线程在后台完成并由 `ime_activation_worker`
/// 记录最终结果；读回不可用返回 `Ok(SwitchedUnverified)`，不按失败处理。
///
/// `tool` 由"用户选的输入工具"决定（不是按和弦猜）：选豆包却把和弦配成
/// Ctrl+Win 时，旧实现会把输入法切成微信（2026-10-01 语义缺口）。
pub fn ensure_session_ime(
    tool: VoiceInputTool,
    scope: ImeSwitchScope,
) -> Result<ImeActivation, String> {
    ensure_session_ime_inner(tool, scope, false, false)
}

/// 救回路径的对齐（2026-10-28）：按下已确认"目标输入法没被触发"后，
/// **无视** `already_active` 强制切一次。
///
/// 为什么必须强制：`GetActiveProfile` 在新建 STA 线程上读到的是本进程会话，
/// 看不到目标窗口（Windows 按应用记忆输入法）；现场日志里 `ime_activation`
/// 全程 `already_active`、`last_switch_age_ms=never`，说明这条兜底从未真正执行。
pub(crate) fn heal_target_ime(tool: VoiceInputTool) -> Result<ImeActivation, String> {
    ensure_session_ime_inner(tool, ImeSwitchScope::VoiceHeal, false, true)
}

fn ensure_session_ime_inner(
    tool: VoiceInputTool,
    scope: ImeSwitchScope,
    allow_self_foreground: bool,
    force: bool,
) -> Result<ImeActivation, String> {
    let started = std::time::Instant::now();
    let generation = next_activation_generation();
    let Some(target) = ime_target_for(tool) else {
        // 功能点日志：Vokie / 其他工具明确"不切输入法"也是决策，要能从日志看出
        // 是"没轮到切"还是"切失败"（2026-09-29 真机曾把豆包路径误切成微信）。
        crate::ble::gatt_note(format!(
            "ime_activation tool=none outcome=not_required elapsed_ms=0 generation={generation} reason=unsupported_tool"
        ));
        return Ok(ImeActivation::NotRequired);
    };
    // 前台是自身 WebView 时跳过激活：TSF 会话切换实证会触发 WebView2
    // 整页重载（Bugs/2026-09-12），且此时注入的和弦也落在自己窗口上，
    // 激活没有任何收益。返回 Ok——这不是错误，不应置 UI last_error。
    if !allow_self_foreground && foreground_is_self() {
        crate::ble::gatt_note(format!(
            "ime_activation tool={} outcome=skipped_self_foreground elapsed_ms=0 generation={generation} foreground_observed=true self_foreground=true error_domain=none error_code=foreground_is_self retryable=false",
            target.label,
        ));
        return Ok(ImeActivation::SkippedSelfForeground);
    }
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("sayall-ime-activate".to_owned())
        .spawn(move || {
            let worker_started = std::time::Instant::now();
            let outcome = sta_ensure_ime(target, scope, force, generation);
            // 调用方收到结果时由 ime_activation 记录；只有调用方已超时/丢弃
            // 接收端时，才由 STA 线程补一条最终结果，避免超时后没有 ground truth。
            let delivered = sender.send(outcome.clone()).is_ok();
            if !delivered {
                let token = activation_outcome_token(&outcome);
                let (error_domain, error_code, retryable) = activation_diagnostics(&outcome);
                let probe = foreground_probe();
                crate::ble::gatt_note(format!(
                    "ime_activation_worker tool={} scope={} generation={generation} outcome={token} delivered=false elapsed_ms={} last_switch_age_ms={} fg_pid={} fg_class={} fg_hkl={:#010X} fg_focus={} error_domain={error_domain} error_code={error_code} retryable={retryable}",
                    target.label,
                    scope.label(),
                    worker_started.elapsed().as_millis(),
                    age_label(last_switch_age_ms()),
                    probe.pid,
                    probe.class_token,
                    probe.hkl,
                    probe.focus_class,
                ));
            }
        })
        .map_err(|error| format!("创建激活线程失败：{error}"))?;
    // 有界等待，不 join：超时说明激活异常缓慢，按“未决”继续注入；
    // 线程在后台自然结束，最终结果由 ime_activation_worker 记录。
    let result = match receiver.recv_timeout(ACTIVATION_JOIN_TIMEOUT) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // 立即丢弃接收端：worker 随后的 send 必然失败，从而稳定走
            // `ime_activation_worker` 补最终结果。否则 worker 若恰在这几毫秒里
            // 完成，结果会成功进入通道缓冲——没人读，也没有 ground truth 日志。
            drop(receiver);
            Ok(ImeActivation::TimedOut)
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err("激活线程提前退出（结果通道断开）".to_owned())
        }
    };
    let (error_domain, error_code, retryable) = activation_diagnostics(&result);
    // 功能点日志（AGENTS.md）：决策结果 + 耗时 + 前台进程，报障时一次
    // 日志拉取即可定位是热/冷路径、查询、激活还是等待环节。
    let probe = foreground_probe();
    crate::ble::gatt_note(format!(
        "ime_activation tool={} scope={} generation={generation} outcome={} elapsed_ms={} last_switch_age_ms={} foreground_observed={} fg_pid={} fg_class={} fg_hkl={:#010X} fg_focus={} error_domain={error_domain} error_code={error_code} retryable={retryable}",
        target.label,
        scope.label(),
        activation_outcome_token(&result),
        started.elapsed().as_millis(),
        age_label(last_switch_age_ms()),
        foreground_process_name().is_some(),
        probe.pid,
        probe.class_token,
        probe.hkl,
        probe.focus_class,
    ));
    result
}

/// TSF 配置切换唤醒（2026-09-05 方案迭代）：制造一次输入法配置变更事件
/// （切到其他输入法 → 短暂停 → 切回微信输入法），用于唤醒微信输入法
/// 休眠的热键钩子——打开其设置页能唤醒的公开 API 等效路径。
///
/// 背景：跨进程 `SetProcessInformation(ProcessPowerThrottling)` 实测返回
/// E_INVALIDARG（不支持作用于其他进程，2026-09-05 15:04 真机），原"解除
/// 微信进程节流"方案不可行；配置切换激活事件是其窗口激活之外唯一可由
/// 本应用触发的公开事件源。
///
/// 返回结果描述（用于日志）：切换用的临时输入法 CLSID 与两步激活结果。
pub fn cycle_wetype_profile() -> Result<String, String> {
    let (sender, receiver) = mpsc::channel();
    let _spawned = std::thread::Builder::new()
        .name("sayall-ime-cycle".to_owned())
        .spawn(move || {
            let outcome = sta_cycle_wetype_profile();
            let _ = sender.send(outcome);
        })
        .map_err(|error| format!("创建切换线程失败：{error}"))?;
    match receiver.recv_timeout(ACTIVATION_JOIN_TIMEOUT) {
        Ok(result) => result,
        Err(_) => Err("切换输入法配置超时（500ms）".to_owned()),
    }
}

fn sta_cycle_wetype_profile() -> Result<String, String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::TextServices::{TF_IPP_FLAG_ENABLED, TF_PROFILETYPE_INPUTPROCESSOR};
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr.is_err() && hr != windows::core::HRESULT(1) {
            return Err(format!("CoInitializeEx(STA) 失败：{hr:?}"));
        }
        let result = (|| {
            let manager: ITfInputProcessorProfileMgr = CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|error| format!("创建 TSF 配置管理器失败：{error}"))?;
            // 枚举 zh-CN 输入法，找一个非 WeType 的已启用处理器配置。
            let enumerator = manager
                .EnumProfiles(LANGID_ZH_CN)
                .map_err(|error| format!("枚举输入法配置失败：{error}"))?;
            let mut alternative: Option<(GUID, GUID)> = None;
            let mut profiles = [TF_INPUTPROCESSORPROFILE::default(); 16];
            let mut fetched: u32 = 0;
            loop {
                if enumerator.Next(&mut profiles, &mut fetched).is_err() || fetched == 0 {
                    break;
                }
                for profile in &profiles[..fetched as usize] {
                    if profile.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR
                        && profile.clsid != WETYPE_CLSID
                        && profile.dwFlags & TF_IPP_FLAG_ENABLED != 0
                    {
                        alternative = Some((profile.clsid, profile.guidProfile));
                        break;
                    }
                }
                if alternative.is_some() || (fetched as usize) < profiles.len() {
                    break;
                }
            }
            let Some((alt_clsid, alt_profile)) = alternative else {
                return Err("无可用作切换的其他输入法配置".to_owned());
            };
            // 第一步：切到临时输入法（制造配置变更事件）。
            manager
                .ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    LANGID_ZH_CN,
                    &alt_clsid,
                    &alt_profile,
                    HKL::default(),
                    TF_IPPMF_FORSESSION,
                )
                .map_err(|error| format!("切换到临时输入法失败：{error}"))?;
            std::thread::sleep(SESSION_REBIND_SETTLE);
            // 第二步：切回微信输入法。
            manager
                .ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    LANGID_ZH_CN,
                    &WETYPE_CLSID,
                    &WETYPE_PROFILE,
                    HKL::default(),
                    TF_IPPMF_FORSESSION,
                )
                .map_err(|error| format!("切回微信输入法失败：{error}"))?;
            Ok(format!(
                "switched via clsid={:08X} and back to WeType",
                alt_clsid.data1
            ))
        })();
        CoUninitialize();
        result
    }
}

/// 前台进程名（诊断用，不含窗口标题/路径等隐私信息）。
fn foreground_process_name() -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            return None;
        }
        let mut process_id: u32 = 0;
        GetWindowThreadProcessId(foreground, Some(&mut process_id));
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()?;
        let mut buffer = [0u16; 512];
        let mut size = buffer.len() as u32;
        let queried = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if !queried {
            return None;
        }
        let full = String::from_utf16_lossy(&buffer[..size as usize]);
        Some(
            full.rsplit(['\\', '/'])
                .next()
                .unwrap_or("unknown")
                .to_owned(),
        )
    }
}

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

/// 年龄字段统一格式（None → `never`）：`voice_attempt` / `ime_activation` 共用。
pub(crate) fn age_label(age: Option<u64>) -> String {
    age.map(|value| value.to_string())
        .unwrap_or_else(|| "never".to_owned())
}

/// 最近一次真正执行了会话切换（Switched）的时刻：用于把"首次按下没反应"
/// 与"刚刚切过输入法"关联起来（2026-10-01：Andy 实测记事本里第一次按下
/// 右 Alt 漏进记事本变成菜单助记符，说明目标应用的输入法会话还没接上）。
static LAST_SWITCH_AT: AgeSlot = std::sync::OnceLock::new();

/// 最近一次「用户选中输入工具」（`set_voice_input_tool` 被调用）的时刻（2026-10-09）。
///
/// 为什么记：Andy 复现的失败样本全部来自"切完工具、快速切到目标窗口"——按下时
/// 距这次选择的毫秒数与路径/门禁一起落 `voice_attempt`，快慢窗口可直接量化，
/// 不再依赖人工回忆"大概隔了几秒"。
static LAST_TOOL_SELECT_AT: AgeSlot = std::sync::OnceLock::new();

/// 最近一次「按住说话快捷键变更」（报告层合成目标随之下发）的时刻（2026-10-09）。
static LAST_HOTKEY_CHANGE_AT: AgeSlot = std::sync::OnceLock::new();

fn note_switch_happened() {
    note_now(&LAST_SWITCH_AT);
}

/// 记录一次「选中输入工具」（任何一次 set 调用都算，含应用启动时的配置装载）。
pub(crate) fn note_tool_select() {
    note_now(&LAST_TOOL_SELECT_AT);
}

/// 记录一次「按住说话快捷键变更」（任何一次 set 调用都算，含清空）。
pub(crate) fn note_hotkey_change() {
    note_now(&LAST_HOTKEY_CHANGE_AT);
}

/// 距离最近一次会话切换过去了多少毫秒；从未切过返回 None。
pub fn last_switch_age_ms() -> Option<u64> {
    age_of(&LAST_SWITCH_AT)
}

/// 距离最近一次「选中输入工具」过去了多少毫秒；从未选过返回 None。
pub(crate) fn tool_select_age_ms() -> Option<u64> {
    age_of(&LAST_TOOL_SELECT_AT)
}

/// 距离最近一次「按住说话快捷键变更」过去了多少毫秒；从未变过返回 None。
pub(crate) fn hotkey_change_age_ms() -> Option<u64> {
    age_of(&LAST_HOTKEY_CHANGE_AT)
}

/// 工具标签（日志用；与 `ime_target_for` 的 label 语义一致）。
pub(crate) fn tool_label(tool: Option<VoiceInputTool>) -> &'static str {
    match tool {
        Some(VoiceInputTool::Wechat) => "wechat",
        Some(VoiceInputTool::Doubao) => "doubao",
        Some(VoiceInputTool::Vokie) => "vokie",
        Some(VoiceInputTool::Typeless) => "typeless",
        Some(VoiceInputTool::Other) => "other",
        None => "none",
    }
}

/// 该工具"是否真的开麦"的观测标记（ConsentStore 条目名匹配片段，2026-10-09）。
///
/// - 豆包：本机实测条目 `ImeService.exe` 的路径含 `doubao`，录音启停会更新
///   其 LastUsedTimeStart/Stop（与微信同一公开观测通道）；
/// - 微信：沿用既有 `wetype` 片段（`wetype_check` 阶梯已用同一观测做恢复裁决，
///   这里只复用观测本身，不改其恢复逻辑）；
/// - Vokie：`Vokie.exe`；
/// - 其他/未选：没有可依赖的条目，返回 None（判据按 `unknown` 处理，不推断）。
pub(crate) fn mic_marker_for(tool: Option<VoiceInputTool>) -> Option<&'static str> {
    match tool {
        Some(VoiceInputTool::Doubao) => Some("doubao"),
        Some(VoiceInputTool::Wechat) => Some("wetype"),
        Some(VoiceInputTool::Vokie) => Some("vokie"),
        Some(VoiceInputTool::Typeless) => Some("typeless"),
        _ => None,
    }
}

/// `voice_verify` 的观测标记（2026-12-07 起覆盖无 ConsentStore 条目的工具）。
///
/// 已知工具沿用其 ConsentStore 条目片段；「其他工具」没有可依赖的条目，用
/// `generic` 标记改走 WASAPI 录音会话判据（见 `wetype_revive::generic_capture_evidence`）。
/// 未选择工具时无从核验，返回 None（不启动 `spawn_mic_verify`）。
pub(crate) fn verify_marker_for(tool: Option<VoiceInputTool>) -> Option<&'static str> {
    match tool {
        None => None,
        Some(VoiceInputTool::Other) => Some("generic"),
        Some(other) => mic_marker_for(Some(other)),
    }
}

#[cfg(test)]
mod press_context_tests {
    use super::*;

    #[test]
    fn age_label_formats_none_as_never() {
        assert_eq!(age_label(None), "never");
        assert_eq!(age_label(Some(0)), "0");
        assert_eq!(age_label(Some(1234)), "1234");
    }

    #[test]
    fn mic_markers_cover_shipped_tools_only() {
        assert_eq!(mic_marker_for(Some(VoiceInputTool::Doubao)), Some("doubao"));
        assert_eq!(mic_marker_for(Some(VoiceInputTool::Wechat)), Some("wetype"));
        assert_eq!(mic_marker_for(Some(VoiceInputTool::Vokie)), Some("vokie"));
        assert_eq!(
            mic_marker_for(Some(VoiceInputTool::Typeless)),
            Some("typeless")
        );
        assert_eq!(mic_marker_for(Some(VoiceInputTool::Other)), None);
        assert_eq!(mic_marker_for(None), None);
    }

    #[test]
    fn verify_marker_adds_generic_for_markerless_tools() {
        // 2026-12-07：「其他工具」没有 ConsentStore 条目，voice_verify 用
        // `generic` 标记改走 WASAPI 录音会话判据；未选工具不核验。
        assert_eq!(
            verify_marker_for(Some(VoiceInputTool::Doubao)),
            Some("doubao")
        );
        assert_eq!(
            verify_marker_for(Some(VoiceInputTool::Other)),
            Some("generic")
        );
        assert_eq!(verify_marker_for(None), None);
    }

    #[test]
    fn class_token_is_stable_and_case_insensitive() {
        let notepad = class_token("Notepad");
        assert_eq!(notepad.len(), 8);
        assert!(notepad.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(notepad, class_token("notepad"));
        assert_eq!(notepad, class_token("Notepad"));
        assert_ne!(notepad, class_token("Chrome_WidgetWin_1"));
    }

    /// 2026-10-28：救回路径必须能强制切换。`GetActiveProfile` 在本线程会话上
    /// 报"已是目标"（假阳性），若不许强制，这条兜底永远不执行——现场
    /// `last_switch_age_ms=never` 就是这个形状。
    #[test]
    fn forced_align_ignores_a_false_positive_active_query() {
        assert!(!super::should_activate(true, false));
        assert!(super::should_activate(true, true));
        assert!(super::should_activate(false, false));
        assert!(super::should_activate(false, true));
    }

    /// 2026-10-28：`fg_focus=` 的取值规则。拿不到焦点控件（前台线程无消息
    /// 队列 / 焦点在桌面）必须落 `none`，而不是哈希空串——否则日志里
    /// "没有焦点控件"和"有个叫空的控件"无法区分。
    #[test]
    fn focus_token_maps_missing_focus_to_none() {
        assert_eq!(super::focus_token(None), "none");
        assert_eq!(super::focus_token(Some("")), "none");
        let edit = super::focus_token(Some("Edit"));
        assert_eq!(edit, class_token("Edit"));
        assert_ne!(edit, "none");
        assert_ne!(edit, class_token("RichEditD2DPT"));
    }

    /// 诊断：枚举 TSF 键盘配置（clsid/guid/hkl/flags）并读当前活动配置，
    /// 用于"直达切换"方案选型（2026-10-10）：
    /// `cargo test -p sayall-windows --lib -- --ignored --nocapture dump_tsf_profiles`
    #[test]
    #[ignore = "diagnostic: enumerates installed TSF keyboard profiles"]
    fn dump_tsf_profiles() {
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() && hr != windows::core::HRESULT(1) {
                println!("CoInitializeEx failed: {hr:?}");
                return;
            }
            // COM 对象必须在 CoUninitialize 之前析构（否则 Release 落在反初始化后 → AV）。
            let dump = (|| {
                let manager: ITfInputProcessorProfileMgr = CoCreateInstance(
                    &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
                .expect("profile manager");
                let enumerator = manager.EnumProfiles(0x0804).expect("EnumProfiles(zh-CN)");
                let mut profiles = [TF_INPUTPROCESSORPROFILE::default(); 16];
                let mut fetched: u32 = 0;
                loop {
                    if enumerator.Next(&mut profiles, &mut fetched).is_err() || fetched == 0 {
                        break;
                    }
                    for profile in &profiles[..fetched as usize] {
                        if profile.dwProfileType != TF_PROFILETYPE_INPUTPROCESSOR {
                            continue;
                        }
                        println!(
                            "tip clsid={:08X} guid={:08X} hkl=0x{:08X} flags=0x{:08X}",
                            profile.clsid.data1,
                            profile.guidProfile.data1,
                            profile.hkl.0 as usize,
                            profile.dwFlags,
                        );
                    }
                    if (fetched as usize) < profiles.len() {
                        break;
                    }
                }
                let mut current = TF_INPUTPROCESSORPROFILE::default();
                if manager
                    .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut current)
                    .is_ok()
                {
                    println!(
                        "active clsid={:08X} guid={:08X} hkl=0x{:08X}",
                        current.clsid.data1, current.guidProfile.data1, current.hkl.0 as usize,
                    );
                }
            })();
            CoUninitialize();
            dump
        }
    }

    #[test]
    fn tool_labels_are_stable_log_tokens() {
        assert_eq!(tool_label(Some(VoiceInputTool::Wechat)), "wechat");
        assert_eq!(tool_label(Some(VoiceInputTool::Doubao)), "doubao");
        assert_eq!(tool_label(Some(VoiceInputTool::Vokie)), "vokie");
        assert_eq!(tool_label(Some(VoiceInputTool::Other)), "other");
        assert_eq!(tool_label(None), "none");
    }
}

/// 临时 STA 线程体：CoInitializeEx(STA) → 查询活动输入法 →
/// （需要时）ActivateProfile + 重绑等待 → CoUninitialize。
/// 全部调用在本线程内完成（无跨套间封送，无需消息泵）。
fn sta_ensure_ime(
    target: ImeProfile,
    scope: ImeSwitchScope,
    force: bool,
    generation: u64,
) -> Result<ImeActivation, String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    if !is_current_activation(generation) {
        crate::ble::gatt_note(format!(
            "ime_activation_generation scope={} generation={generation} phase=before_lock outcome=superseded",
            scope.label()
        ));
        return Ok(ImeActivation::Superseded);
    }
    let activation_guard = ACTIVATION_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // S_OK(0) 或 S_FALSE(1)（本线程已初始化）都算成功。
        if hr.is_err() && hr != windows::core::HRESULT(1) {
            return Err(format!("CoInitializeEx(STA) 失败：{hr:?}"));
        }
        let result = (|| {
            let log_superseded = |phase: &str| {
                crate::ble::gatt_note(format!(
                    "ime_activation_generation scope={} generation={generation} phase={phase} outcome=superseded",
                    scope.label()
                ));
            };
            if !is_current_activation(generation) {
                log_superseded("before_query");
                return Ok(ImeActivation::Superseded);
            }
            let manager: ITfInputProcessorProfileMgr = CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|error| format!("创建 TSF 配置管理器失败：{error}"))?;
            let mut profile = TF_INPUTPROCESSORPROFILE::default();
            let query = manager.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile);
            let active_is_target = match &query {
                Ok(()) => {
                    profile.clsid == target.clsid && profile.guidProfile == target.guid_profile
                }
                Err(_) => false,
            };
            // 功能点日志：只记录冷/热判定，不落盘输入法 GUID 或前台应用身份。
            crate::ble::gatt_note(format!(
                "ime_query tool={} generation={generation} ok={} active_is_target={active_is_target} active_profile_present={} forced={force}",
                target.label,
                query.is_ok(),
                profile.clsid != GUID::from_u128(0),
            ));
            if !should_activate(active_is_target, force) {
                return Ok(ImeActivation::AlreadyActive);
            }
            if !is_current_activation(generation) {
                log_superseded("before_activate");
                return Ok(ImeActivation::Superseded);
            }
            manager
                .ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    LANGID_ZH_CN,
                    &target.clsid,
                    &target.guid_profile,
                    HKL::default(),
                    TF_IPPMF_FORSESSION,
                )
                .map_err(|error| format!("激活 {} 会话失败：{error}", target.label))?;
            // 迟到的旧激活：ActivateProfile 可能已经执行，但不再做重绑等待、
            // 读回、重试或焦点往返——把后续动作让给更新的请求。
            if !is_current_activation(generation) {
                log_superseded("after_activate");
                return Ok(ImeActivation::Superseded);
            }
            // 冷切换：等目标应用完成输入法会话重绑再放行注入。
            std::thread::sleep(SESSION_REBIND_SETTLE);
            if !is_current_activation(generation) {
                log_superseded("after_settle");
                return Ok(ImeActivation::Superseded);
            }
            note_switch_happened();
            // 切换后自校验：`ActivateProfile` 返回成功不等于会话真的切过去。
            // 但 GetActiveProfile 在临时 STA 线程上也可能看不到桌面级切换
            // （Issue #367 现场：切换已生效，读回仍不是目标）。所以“读回不一致”
            // 只作为证据，不能升级为激活失败；一次有界重试后仍不一致就返回
            // SwitchedUnverified，由读回探针和后续按下继续观测。
            let mut verified = query_active_is_target(&manager, target);
            let mut attempts = 1u32;
            if !verified {
                crate::ble::gatt_note(format!(
                    "ime_verify scope={} generation={generation} attempt=1 stuck=true",
                    scope.label(),
                ));
                if !is_current_activation(generation) {
                    log_superseded("before_retry");
                    return Ok(ImeActivation::Superseded);
                }
                let _ = manager.ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    LANGID_ZH_CN,
                    &target.clsid,
                    &target.guid_profile,
                    HKL::default(),
                    TF_IPPMF_FORSESSION,
                );
                if !is_current_activation(generation) {
                    log_superseded("after_retry_activate");
                    return Ok(ImeActivation::Superseded);
                }
                std::thread::sleep(SESSION_REBIND_SETTLE);
                if !is_current_activation(generation) {
                    log_superseded("after_retry_settle");
                    return Ok(ImeActivation::Superseded);
                }
                note_switch_happened();
                verified = query_active_is_target(&manager, target);
                attempts = 2;
            }
            crate::ble::gatt_note(format!(
                "ime_verify scope={} generation={generation} attempt={attempts} stuck={}",
                scope.label(),
                !verified,
            ));
            let outcome = if verified {
                ImeActivation::Switched
            } else {
                ImeActivation::SwitchedUnverified
            };
            // 2026-10-09 诊断（Andy：失败样本全部来自"切完工具快速切到窗口"）：
            // 切换当下读回成功 ≠ 之后一直有效。两种结果都保留有界读回探针，
            // 给“多久才真正接上/是否回退”提供时间线。
            spawn_readback_probes(target, scope, generation);
            Ok(outcome)
        })();
        CoUninitialize();
        // 焦点往返在激活锁外执行：它需要 300ms+，不能阻塞后续切换。
        drop(activation_guard);
        // 切换后的"重绑保障"（2026-10-10 真机数据）：会话切换完成 ≠ 目标窗口
        // 已重绑输入法上下文。仅在对齐路径（ToolSelect）行动——那时用户刚点进
        // 目标窗口、尚未开始输入；按下路径（VoicePress）的和弦已在下行，
        // 不在此处插入焦点往返（由失败后的自动救回兜底）。
        if matches!(
            result,
            Ok(ImeActivation::Switched | ImeActivation::SwitchedUnverified)
        ) && scope == ImeSwitchScope::ToolSelect
            && is_current_activation(generation)
        {
            post_switch_rebind_safeguard(generation);
        }
        result
    }
}

/// 切换后的"重绑保障"（2026-10-10 真机数据结论）：真实切换后目标窗口需要一次
/// 焦点往返才完成输入法上下文重绑——切换后约 2.5 秒内的按下高概率失败
/// （记事本 1–2 秒桶 0/4 全败；DimAgent 快按同败），超过后基本正常。
/// 用户手动"点走再点回"与程序化焦点往返均已验证可解；这里趁用户刚点进目标
/// 窗口、尚未开始输入的窗口期主动做一次不可见焦点往返，把"首按失败"消灭在
/// 发生之前。失败路径全部有界，只留结构化日志供测试定位。
fn post_switch_rebind_safeguard(generation: u64) {
    if !is_current_activation(generation) {
        crate::ble::gatt_note(format!(
            "ime_post_switch_bounce generation={generation} skipped=superseded"
        ));
        return;
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    if !is_current_activation(generation) {
        crate::ble::gatt_note(format!(
            "ime_post_switch_bounce generation={generation} skipped=superseded phase=after_settle"
        ));
        return;
    }
    if foreground_is_self() {
        crate::ble::gatt_note(format!(
            "ime_post_switch_bounce generation={generation} skipped=self_foreground"
        ));
        return;
    }
    let outcome = crate::wetype_revive::focus_bounce_foreground();
    crate::ble::gatt_note(format!(
        "ime_post_switch_bounce generation={generation} {outcome}"
    ));
}

/// 读回当前会话的活动配置是否为目标（切换后自校验用；语义与 `sta_ensure_ime` 的查询一致）。
fn query_active_is_target(manager: &ITfInputProcessorProfileMgr, target: ImeProfile) -> bool {
    let mut profile = TF_INPUTPROCESSORPROFILE::default();
    match unsafe { manager.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile) } {
        Ok(()) => profile.clsid == target.clsid && profile.guidProfile == target.guid_profile,
        Err(_) => false,
    }
}

/// 切换成功后的读回探针延迟（毫秒，自切换返回起累计）。2026-10-09 诊断新增。
const READBACK_PROBE_DELAYS_MS: [u64; 3] = [500, 1500, 3000];

/// 并发探针上限：每次切换最多 2 组，超出直接留痕跳过（防连续按下堆线程）。
static READBACK_PROBES_IN_FLIGHT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// 切换成功后追加读回探针：验证"切过去"是否**保持**——静默回退、目标应用侧
/// 重绑输入法都会在这里现形，也给"多久才真正接上"提供时间线。
/// 只读、有界退出、不写任何状态；并发上限 2。
fn spawn_readback_probes(target: ImeProfile, scope: ImeSwitchScope, generation: u64) {
    use std::sync::atomic::Ordering;
    if !is_current_activation(generation) {
        crate::ble::gatt_note(format!(
            "ime_readback scope={} generation={generation} skipped=superseded",
            scope.label()
        ));
        return;
    }
    if READBACK_PROBES_IN_FLIGHT.load(Ordering::Relaxed) >= 2 {
        crate::ble::gatt_note(format!(
            "ime_readback scope={} generation={generation} skipped=busy",
            scope.label()
        ));
        return;
    }
    READBACK_PROBES_IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
    let spawned = std::thread::Builder::new()
        .name("sayall-ime-readback".to_owned())
        .spawn(move || {
            let started = std::time::Instant::now();
            for delay in READBACK_PROBE_DELAYS_MS {
                let elapsed = started.elapsed().as_millis() as u64;
                if elapsed < delay {
                    std::thread::sleep(std::time::Duration::from_millis(delay - elapsed));
                }
                if !is_current_activation(generation) {
                    crate::ble::gatt_note(format!(
                        "ime_readback scope={} generation={generation} skipped=superseded followup_ms={}",
                        scope.label(),
                        started.elapsed().as_millis(),
                    ));
                    break;
                }
                let active = probe_active_is_target(target);
                crate::ble::gatt_note(format!(
                    "ime_readback scope={} generation={generation} followup_ms={} active_is_target={}",
                    scope.label(),
                    started.elapsed().as_millis(),
                    active
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "unknown".to_owned()),
                ));
            }
            READBACK_PROBES_IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
        });
    if spawned.is_err() {
        READBACK_PROBES_IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    }
}

/// 独立线程（自带 STA + 管理器）读回活动输入法是否为目标；初始化失败返回 None。
fn probe_active_is_target(target: ImeProfile) -> Option<bool> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // S_OK(0) 或 S_FALSE(1)（本线程已初始化）都算成功。
        if hr.is_err() && hr != windows::core::HRESULT(1) {
            return None;
        }
        let result = (|| {
            let manager: ITfInputProcessorProfileMgr = CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .ok()?;
            Some(query_active_is_target(&manager, target))
        })();
        CoUninitialize();
        result
    }
}

// ─── 输入法状态只读查询（试一下页 / 诊断信息，2026-10-13）──────────────────
//
// 现场需求（2026-10-13 Andy）：向导「试一下」页里，用户点输入框、按语音键时都要
// 确保输入法已切到用户选的工具；做不到时要能给解释；诊断信息里要能看到「当前
// 选中的输入法」与「系统里的输入法」，以便判断"语音没出字是不是因为没切输入法"。
//
// 口径：
// - 全部**只读**、全部在临时 STA 线程上执行（COM 套间陷阱同模块头：MTA 上读到的
//   不是真实会话状态），线程模型与有界等待复用 `ensure_session_ime` 那一套；
// - 失败一律降级（Err / `detected=false`），绝不 panic、绝不阻断调用方；
// - 显示名来自 TSF `GetLanguageProfileDescription`（与激活用的是同一份配置）。

/// 已安装输入法显示名的展示上限（超出丢弃：诊断文本不是枚举清单，本机实测远低于该值）。
pub const MAX_INSTALLED_IME_NAMES: usize = 16;

/// 枚举输入法配置时的扫描总数上限：正常机器远低于此值；给它只是为了
/// "枚举器不推进"时不至于死循环。
const MAX_SCANNED_IME_PROFILES: usize = 256;

/// 一次只读查询读到的东西（STA 线程内构造，跨线程返回）。#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ImeProbe {
    /// 成功读到当前会话的活动输入法配置。
    active_detected: bool,
    /// 活动输入法显示名（读不到为 None）。
    active_name: Option<String>,
    /// 工具对应输入法的显示名（未选工具 / 不需要切 / 读不到都是 None）。
    expected_name: Option<String>,
    /// 系统里可用的输入法显示名（已去重、排序、截断）。
    installed: Vec<String>,
}

/// 输入法状态（IPC 与诊断信息共用）。
///
/// 命名/语义约定（前端据此决定提不提示）：
/// - `detected=false`：本次查询不可用（线程/COM/读取失败），其余字段都不可信；
/// - `matches_expected=None`：判定不出来（未选工具、工具不需要切输入法、
///   名字读不到）——**界面不要据此提示**（fail-open，避免误报"输入法没切"）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImeStatus {
    pub detected: bool,
    pub active: Option<String>,
    pub installed: Vec<String>,
    pub expected: Option<String>,
    pub matches_expected: Option<bool>,
}

impl ImeStatus {
    /// 查询不可用（线程创建失败 / 超时 / COM 初始化失败）：全部按未检测。
    pub fn unavailable() -> Self {
        Self {
            detected: false,
            active: None,
            installed: Vec::new(),
            expected: None,
            matches_expected: None,
        }
    }
}

/// `ime_status` 结构化日志行（纯函数：格式由单测钉住，命令层只负责 `gatt_note`）。
///
/// 只记状态、布尔与计数（工具 token 与耗时）；输入法**显示名**留给诊断信息
/// （`DiagnosticReport.ime`），日志行不含个人路径/设备身份。
/// `terminal_result` 表达的是"这次查询本身能不能用"（`detected`），不是"输入法切成了没"
/// ——后者看 `matches_expected`（以及切换路径的 `ime_activation` 日志）。
pub fn ime_status_log_line(
    action: &str,
    tool: Option<VoiceInputTool>,
    status: &ImeStatus,
    elapsed_ms: u128,
) -> String {
    format!(
        "ime_status action={action} phase=completed terminal_result={} tool={} detected={} matches_expected={} installed_count={} elapsed_ms={elapsed_ms}",
        if status.detected { "passed" } else { "failed" },
        tool_label(tool),
        status.detected,
        status
            .matches_expected
            .map_or("unknown", |matches| if matches { "true" } else { "false" }),
        status.installed.len(),
    )
}

/// 输入法显示名归一化（只用于**比较**，不改对外展示的名字）：去首尾空白、
/// 折叠内部连续空白、Unicode 小写（"WETYPE" 与 "wetype" 视为同名）。
pub(crate) fn normalize_ime_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// 活动输入法名 vs 目标输入法名：是否同一个（判定不出来返回 None）。
///
/// 两个名字都来自同一次 TSF `GetLanguageProfileDescription`，所以在本应用能拿到的
/// 信息里"名字相同"与"配置相同"等价；空名一律按判定不出来处理（fail-open）。
fn judge_matches(active: Option<&str>, expected: Option<&str>) -> Option<bool> {
    let (Some(active), Some(expected)) = (active, expected) else {
        return None;
    };
    let active = normalize_ime_name(active);
    let expected = normalize_ime_name(expected);
    if active.is_empty() || expected.is_empty() {
        return None;
    }
    Some(active == expected)
}

/// 已安装输入法名规范化（纯函数）：折叠空白、丢空项、大小写无关去重、
/// 按（归一化名，原名）稳定排序、截断到 `MAX_INSTALLED_IME_NAMES`。
///
/// 系统枚举出重复与空描述是常态（同一 CLSID 的多语言配置、描述为空的注册项），
/// 而诊断文本需要的是稳定输出：同一台机器重复采集必须得到同一个列表。
pub(crate) fn normalize_installed_ime_names(
    names: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut cleaned: Vec<String> = names
        .into_iter()
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|name| !name.is_empty())
        .collect();
    cleaned.sort_by_key(|name| (name.to_lowercase(), name.clone()));
    cleaned.dedup_by(|left, right| left.to_lowercase() == right.to_lowercase());
    cleaned.truncate(MAX_INSTALLED_IME_NAMES);
    cleaned
}

/// 在临时 STA 线程上执行一次只读查询：创建 → 调用 → 退出全在同一线程内完成
/// （无跨套间封送、无需消息泵），经 channel 有界等待（`ACTIVATION_JOIN_TIMEOUT`）。
/// 超时不 join 线程：查询迟到不影响调用方，线程自然结束。
fn run_sta_ime_query<T, F>(thread_name: &str, query: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            let _ = sender.send(query());
        })
        .map_err(|error| format!("创建输入法查询线程失败：{error}"))?;
    match receiver.recv_timeout(ACTIVATION_JOIN_TIMEOUT) {
        Ok(result) => result,
        Err(_) => Err("输入法查询超时（500ms）".to_owned()),
    }
}

/// 当前会话活动输入法的显示名。
///
/// 读不到（TSF 不可用 / 没有活动配置 / 描述为空）返回 Err——调用方按"未知"处理，
/// 不阻断任何流程。
pub fn describe_active_ime_name() -> Result<String, String> {
    let probe = run_sta_ime_query("sayall-ime-name", || sta_probe_ime(None))?;
    probe
        .active_name
        .ok_or_else(|| "读不到当前活动输入法的显示名".to_owned())
}

/// 系统里可用的输入法显示名（zh-CN 键盘配置；去重、稳定排序、最多 16 个）。
pub fn list_installed_ime_names() -> Result<Vec<String>, String> {
    run_sta_ime_query("sayall-ime-list", || sta_probe_ime(None)).map(|probe| probe.installed)
}

/// 输入法状态：当前会话活动输入法 + 系统可用输入法 + 与所选工具的匹配情况。
///
/// 纯只读，不改任何输入法状态；查询不可用返回 `ImeStatus::unavailable()`。
pub fn ime_status_for(tool: Option<VoiceInputTool>) -> ImeStatus {
    let target = tool.and_then(ime_target_for);
    match run_sta_ime_query("sayall-ime-status", move || sta_probe_ime(target)) {
        Ok(probe) => ImeStatus {
            detected: probe.active_detected,
            active: probe.active_name.clone(),
            installed: probe.installed,
            expected: probe.expected_name.clone(),
            matches_expected: judge_matches(
                probe.active_name.as_deref(),
                probe.expected_name.as_deref(),
            ),
        },
        Err(_) => ImeStatus::unavailable(),
    }
}

/// STA 线程体：读活动输入法（是否存在 + 显示名）、目标输入法名、已安装列表。
fn sta_probe_ime(expect_target: Option<ImeProfile>) -> Result<ImeProbe, String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // S_OK(0) 或 S_FALSE(1)（本线程已初始化）都算成功。
        if hr.is_err() && hr != windows::core::HRESULT(1) {
            return Err(format!("CoInitializeEx(STA) 失败：{hr:?}"));
        }
        let result = (|| {
            let manager: ITfInputProcessorProfileMgr = CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|error| format!("创建 TSF 配置管理器失败：{error}"))?;
            // 显示名要 `ITfInputProcessorProfiles`（同一个 coclass，Win8+ 上
            // `TF_InputProcessorProfiles` 同时实现两个接口）。
            let profiles: ITfInputProcessorProfiles = CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|error| format!("创建 TSF 配置列表接口失败：{error}"))?;
            let mut profile = TF_INPUTPROCESSORPROFILE::default();
            let active_detected = manager
                .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile)
                .is_ok()
                && profile.clsid != GUID::from_u128(0);
            let active_name = if active_detected {
                profile_description(
                    &profiles,
                    profile.langid,
                    &profile.clsid,
                    &profile.guidProfile,
                )
            } else {
                None
            };
            let expected_name = expect_target.and_then(|target| {
                profile_description(&profiles, LANGID_ZH_CN, &target.clsid, &target.guid_profile)
            });
            let installed = enumerate_installed_ime_names(&manager, &profiles);
            Ok(ImeProbe {
                active_detected,
                active_name,
                expected_name,
                installed,
            })
        })();
        CoUninitialize();
        result
    }
}

/// 单个输入法配置的显示名（读不到或为空返回 None）。
unsafe fn profile_description(
    profiles: &ITfInputProcessorProfiles,
    langid: u16,
    clsid: &GUID,
    guid_profile: &GUID,
) -> Option<String> {
    let description = profiles
        .GetLanguageProfileDescription(clsid, langid, guid_profile)
        .ok()?;
    let name = description.to_string();
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// 枚举 zh-CN 的键盘输入处理器显示名（有界扫描；失败降级为空列表）。
unsafe fn enumerate_installed_ime_names(
    manager: &ITfInputProcessorProfileMgr,
    profiles: &ITfInputProcessorProfiles,
) -> Vec<String> {
    let Ok(enumerator) = manager.EnumProfiles(LANGID_ZH_CN) else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    let mut batch = [TF_INPUTPROCESSORPROFILE::default(); 16];
    let mut fetched: u32 = 0;
    let mut scanned: usize = 0;
    loop {
        // `Next` 每次都重写 `fetched`；出错时短路，不看旧值。
        if enumerator.Next(&mut batch, &mut fetched).is_err() || fetched == 0 {
            break;
        }
        for profile in &batch[..fetched as usize] {
            scanned += 1;
            // 键盘布局（非输入处理器）不进列表：诊断要的是"输入法"。
            if profile.dwProfileType != TF_PROFILETYPE_INPUTPROCESSOR {
                continue;
            }
            if let Some(name) = profile_description(
                profiles,
                profile.langid,
                &profile.clsid,
                &profile.guidProfile,
            ) {
                names.push(name);
            }
        }
        if (fetched as usize) < batch.len() || scanned >= MAX_SCANNED_IME_PROFILES {
            break;
        }
    }
    normalize_installed_ime_names(names)
}

// ─── 录入期"输入法让位"（路线①，2026-09-27）───────────────────────────────
//
// 背景：LL 键盘钩子链为 FIFO（最早安装最先调用，见
// docs/investigations/2026-09-27-ll-hook-chain-order-fifo.md）。微信输入法随
// 登录先于本应用安装钩子，其语音和弦（= 用户在「按住说话快捷键」中配置的组合）
// 的物理边沿在到达本应用录入钩子之前就被它吞掉，表现为"已配置的组合录不进去"。
//
// 本模块头（2026-09-05 实验）已实锤：输入法的语音热键**只有当它是当前会话的
// 活动输入法时才生效**。因此录入期间把录入窗口所在线程的输入区域临时切到
// 非 IME 布局，其和弦判定即失效，物理边沿直达本应用钩子；录入结束恢复。
// 布局按线程生效且只作用于本应用窗口，不影响其他应用的输入法状态。
//
// 已知风险（需真机确认）：TSF/输入区域变更在本仓库曾出现"前台是自身 WebView
// 时整页重载"（Bugs/2026-09-12）；本实现用 ActivateKeyboardLayout（非 TSF 配置
// 切换），是否触发重载待实测。

use std::sync::atomic::AtomicUsize;
use windows::Win32::UI::Input::Ime::ImmIsIME;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayoutList, LoadKeyboardLayoutW,
    ACTIVATE_KEYBOARD_LAYOUT_FLAGS, KLF_ACTIVATE,
};

/// 让位计划（纯逻辑，供单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YieldPlan {
    /// 当前布局不是 IME（或未知）——无需让位。
    NotNeeded,
    /// 切到该非 IME 布局。
    SwitchTo(usize),
    /// 系统里没有非 IME 布局，且加载 en-US 也失败。
    NoCandidate,
}

/// 选择录入期让位方案：当前布局是 IME 时，从候选里挑第一个非 IME 布局。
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

/// 录入前的原始布局（0 = 无让位进行中）。
static CAPTURE_ORIGINAL_LAYOUT: AtomicUsize = AtomicUsize::new(0);

fn hkl_to_usize(hkl: HKL) -> usize {
    hkl.0 as usize
}

/// 录入开始时调用。
///
/// **必须在录入窗口所在线程上执行**（输入区域按线程生效；应用里即主线程）。
/// 返回结构化日志片段（调用方写入诊断日志）。让位失败不阻断录入——只是该
/// 组合可能仍被输入法吞掉，日志里可归因。
pub fn suspend_input_method_for_capture() -> String {
    unsafe {
        let current = current_thread_layout();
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
            YieldPlan::NotNeeded => {
                return format!(
                    "capture_ime_yield outcome=not_needed current_hkl=0x{:04X}",
                    current & 0xFFFF
                );
            }
            YieldPlan::NoCandidate => {
                // 兜底：加载 en-US（标准布局，系统随时可加载）。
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
        let observed = current_thread_layout();
        CAPTURE_ORIGINAL_LAYOUT.store(original, Ordering::Relaxed);
        format!(
            "capture_ime_yield outcome={} activated={} original_hkl=0x{:04X} target_hkl=0x{:04X} observed_hkl=0x{:04X} switched={}",
            if observed == target { "switched" } else { "not_switched" },
            activated.is_ok(),
            original & 0xFFFF,
            target & 0xFFFF,
            observed & 0xFFFF,
            observed == target
        )
    }
}

/// 录入结束时调用（同样必须在录入窗口所在线程上执行）：恢复原布局。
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
        let observed = current_thread_layout();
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

/// 调用线程当前的输入区域布局（0 = 线程尚无输入上下文）。
fn current_thread_layout() -> usize {
    unsafe { hkl_to_usize(windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(0)) }
}

#[cfg(test)]
mod activation_result_tests {
    use super::*;

    /// 代次语义（Issue #367 迟到激活回归钉）：新请求让旧请求立即过期，
    /// `invalidate` 让所有已发放代次过期。用局部实例，避免与并行测试线程
    /// 共用的全局计数器互相干扰。
    #[test]
    fn newer_generation_supersedes_older_and_invalidate_expires_everything() {
        let generation = ActivationGeneration::new();

        let first = generation.next();
        assert!(generation.is_current(first));

        let second = generation.next();
        assert!(!generation.is_current(first), "旧代次必须立即过期");
        assert!(generation.is_current(second));

        generation.invalidate();
        assert!(
            !generation.is_current(second),
            "invalidate 后所有已发放代次过期"
        );

        let third = generation.next();
        assert!(generation.is_current(third));
    }

    /// 日志 token 是排障消费方的契约：新增结果必须可区分，不能都落成
    /// `failed`/`switched`。
    #[test]
    fn diagnostic_tokens_cover_timeout_unverified_and_superseded() {
        assert_eq!(ImeActivation::AlreadyActive.log_token(), "already_active");
        assert_eq!(ImeActivation::Switched.log_token(), "switched");
        assert_eq!(
            ImeActivation::SwitchedUnverified.log_token(),
            "switched_unverified"
        );
        assert_eq!(ImeActivation::TimedOut.log_token(), "timed_out");
        assert_eq!(ImeActivation::Superseded.log_token(), "superseded");
        assert_eq!(
            ImeActivation::SkippedSelfForeground.log_token(),
            "skipped_self_foreground"
        );
        assert_eq!(ImeActivation::NotRequired.log_token(), "not_required");
    }

    /// Issue #367 后续：超时/读回不可用不是激活失败，不能给调用方 Err
    /// （否则 UI `last_error` 会误报）；真正的激活失败仍要保留失败标记。
    #[test]
    fn timeout_and_unverified_are_not_reported_as_activation_failure() {
        let timeout: Result<ImeActivation, String> = Ok(ImeActivation::TimedOut);
        assert_eq!(activation_outcome_token(&timeout), "timed_out");
        assert_eq!(
            activation_diagnostics(&timeout),
            ("tsf", "activation_timeout", true)
        );

        let unverified: Result<ImeActivation, String> = Ok(ImeActivation::SwitchedUnverified);
        assert_eq!(activation_outcome_token(&unverified), "switched_unverified");
        assert_eq!(
            activation_diagnostics(&unverified),
            ("tsf", "verify_unavailable", false)
        );

        let superseded: Result<ImeActivation, String> = Ok(ImeActivation::Superseded);
        assert_eq!(activation_outcome_token(&superseded), "superseded");
        assert_eq!(
            activation_diagnostics(&superseded),
            ("none", "superseded", false)
        );

        let switched: Result<ImeActivation, String> = Ok(ImeActivation::Switched);
        assert_eq!(activation_diagnostics(&switched), ("none", "none", false));

        let failed: Result<ImeActivation, String> = Err("activation failed".to_owned());
        assert_eq!(activation_outcome_token(&failed), "failed");
        assert_eq!(
            activation_diagnostics(&failed),
            ("tsf", "activation_failed", true)
        );
    }
}

#[cfg(test)]
mod yield_plan_tests {
    use super::{plan_input_method_yield, YieldPlan};

    #[test]
    fn yields_only_when_current_layout_is_an_ime() {
        let is_ime = |hkl: usize| hkl == 0x0804;
        // 当前是 IME（0x0804），候选里有非 IME（0x0409）→ 切换。
        assert_eq!(
            plan_input_method_yield(0x0804, &[0x0804, 0x0409], is_ime),
            YieldPlan::SwitchTo(0x0409)
        );
        // 当前不是 IME → 不动（不影响普通键盘布局）。
        assert_eq!(
            plan_input_method_yield(0x0409, &[0x0804, 0x0409], is_ime),
            YieldPlan::NotNeeded
        );
        // 无线索（0）→ 不动。
        assert_eq!(
            plan_input_method_yield(0, &[0x0804], is_ime),
            YieldPlan::NotNeeded
        );
        // 全是 IME → 交由调用方兜底加载 en-US。
        let both_are_ime = |hkl: usize| hkl == 0x0804 || hkl == 0x0411;
        assert_eq!(
            plan_input_method_yield(0x0804, &[0x0804, 0x0411], both_are_ime),
            YieldPlan::NoCandidate
        );
    }
}

#[cfg(test)]
mod ime_target_tests {
    use super::{ime_target_for, DOUBAO_CLSID, DOUBAO_PROFILE, WETYPE_CLSID, WETYPE_PROFILE};
    use sayall_core::settings::VoiceInputTool;

    /// 工具 → 目标输入法映射：输入法类工具要有目标，桌面程序/其他工具必须没有
    /// （给 Vokie 切输入法会破坏它，且 2026-09-29 真机回归过"豆包路径被切成微信"）。
    #[test]
    fn maps_only_input_method_tools() {
        let wechat = ime_target_for(VoiceInputTool::Wechat).expect("wechat target");
        assert_eq!(wechat.label, "wechat");
        let doubao = ime_target_for(VoiceInputTool::Doubao).expect("doubao target");
        assert_eq!(doubao.label, "doubao");
        assert!(ime_target_for(VoiceInputTool::Vokie).is_none());
        assert!(ime_target_for(VoiceInputTool::Other).is_none());
        // 身份必须是两套不同的 GUID（复制粘贴写错会在这里失败）。
        assert_ne!(WETYPE_CLSID, DOUBAO_CLSID);
        assert_ne!(WETYPE_PROFILE, DOUBAO_PROFILE);
        assert_ne!(
            ime_target_for(VoiceInputTool::Wechat),
            ime_target_for(VoiceInputTool::Doubao)
        );
    }

    /// Vokie（桌面程序）与「其他工具」绝不能被切输入法：整条链路必须原样返回
    /// NotRequired，不碰 TSF（2026-09-29 真机回归过"豆包路径被切成微信"）。
    #[test]
    fn vokie_and_other_do_not_touch_input_methods() {
        for tool in [VoiceInputTool::Vokie, VoiceInputTool::Other] {
            assert_eq!(
                super::ensure_session_ime(tool, super::ImeSwitchScope::VoicePress),
                Ok(super::ImeActivation::NotRequired)
            );
        }
    }

    /// 切换场景标签稳定（日志消费方按它归因；改动会引起日志口径变化）。
    #[test]
    #[test]
    fn ime_switch_scope_labels_are_stable() {
        assert_eq!(super::ImeSwitchScope::VoicePress.label(), "voice_press");
        assert_eq!(super::ImeSwitchScope::ToolSelect.label(), "tool_select");
    }
}

/// 输入法状态的**纯逻辑**测试（2026-10-13）。
///
/// 只测不碰 COM 的部分：真机 TSF 读取（`describe_active_ime_name` /
/// `list_installed_ime_names` / `ime_status_for` 的 STA 分支）在 CI 里无法断言
/// 结果（不同机器输入法不同，runner 上也没有交互会话），故意不写用例——
/// 需要真机复核的部分见交付说明。本模块整体位于 `#[cfg(windows)]` 的 `ime`
/// 模块内，因此在非 Windows 上不会编译。
#[cfg(test)]
mod ime_status_tests {
    use super::{
        ime_status_log_line, judge_matches, normalize_ime_name, normalize_installed_ime_names,
        ImeStatus, MAX_INSTALLED_IME_NAMES,
    };
    use sayall_core::settings::VoiceInputTool;

    #[test]
    fn installed_names_drop_empty_dedupe_case_insensitively_and_sort() {
        let names = vec![
            "  WeType  ".to_owned(),
            "".to_owned(),
            "   ".to_owned(),
            "wetype".to_owned(),
            "  Microsoft   Pinyin ".to_owned(),
            "Microsoft Pinyin".to_owned(),
            "DouBao 输入法".to_owned(),
        ];
        assert_eq!(
            normalize_installed_ime_names(names),
            vec![
                "DouBao 输入法".to_owned(),
                "Microsoft Pinyin".to_owned(),
                "WeType".to_owned(),
            ]
        );
    }

    #[test]
    fn installed_names_are_truncated_after_sorting() {
        let names: Vec<String> = (0..MAX_INSTALLED_IME_NAMES + 5)
            .map(|index| format!("ime-{index:02}"))
            .collect();
        let normalized = normalize_installed_ime_names(names);
        assert_eq!(normalized.len(), MAX_INSTALLED_IME_NAMES);
        // 截断的是排序后的尾部（保留前 MAX 个），不是随机丢弃。
        assert_eq!(normalized[0], "ime-00");
        assert_eq!(normalized[MAX_INSTALLED_IME_NAMES - 1], "ime-15");
    }

    #[test]
    fn matches_expected_ignores_case_and_surrounding_whitespace() {
        assert_eq!(judge_matches(Some("WeType"), Some("wetype")), Some(true));
        assert_eq!(
            judge_matches(Some(" 微信输入法"), Some("微信输入法 ")),
            Some(true)
        );
        assert_eq!(
            judge_matches(Some("豆包输入法"), Some("微信输入法")),
            Some(false)
        );
        // 判定不出来一律 None：界面按 fail-open 不提示（防误报"输入法没切"）。
        assert_eq!(judge_matches(None, Some("wetype")), None);
        assert_eq!(judge_matches(Some("wetype"), None), None);
        assert_eq!(judge_matches(Some(""), Some("wetype")), None);
        assert_eq!(judge_matches(Some("wetype"), Some("   ")), None);
        // 内部连续空白折叠成单个空格后再比较。
        assert_eq!(
            judge_matches(Some("Microsoft   Pinyin"), Some("Microsoft Pinyin")),
            Some(true)
        );
        assert_eq!(normalize_ime_name("  We Type  "), "we type");
    }

    /// 日志行格式稳定（消费方按它归因；改动会引起日志口径变化）——真机排障时
    /// 一次日志拉取要能直接回答"查询可用吗、切对了吗、系统里有几个输入法"。
    #[test]
    fn ime_status_log_line_is_stable_and_never_carries_names() {
        let status = ImeStatus {
            detected: true,
            active: Some("微信输入法".to_owned()),
            installed: vec![
                "豆包输入法".to_owned(),
                "微信输入法".to_owned(),
                "微软拼音".to_owned(),
            ],
            expected: Some("微信输入法".to_owned()),
            matches_expected: Some(false),
        };
        let line = ime_status_log_line("queried", Some(VoiceInputTool::Wechat), &status, 7);
        assert_eq!(
            line,
            "ime_status action=queried phase=completed terminal_result=passed tool=wechat detected=true matches_expected=false installed_count=3 elapsed_ms=7"
        );
        // 输入法显示名只进诊断信息，不进日志行。
        assert!(!line.contains("微信输入法"));
        assert_eq!(
            ime_status_log_line("ensured", None, &ImeStatus::unavailable(), 0),
            "ime_status action=ensured phase=completed terminal_result=failed tool=none detected=false matches_expected=unknown installed_count=0 elapsed_ms=0"
        );
    }

    /// IPC 契约：字段名 camelCase、`None` 序列化成 `null`（前端按 null 判"判定不出来"）。
    #[test]
    fn ime_status_serializes_with_camel_case_keys() {
        let status = ImeStatus {
            detected: true,
            active: Some("微信输入法".to_owned()),
            installed: vec!["豆包输入法".to_owned(), "微信输入法".to_owned()],
            expected: Some("微信输入法".to_owned()),
            matches_expected: Some(false),
        };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["detected"], serde_json::json!(true));
        assert_eq!(json["matchesExpected"], serde_json::json!(false));
        assert_eq!(json["active"], serde_json::json!("微信输入法"));
        assert_eq!(json["expected"], serde_json::json!("微信输入法"));
        assert_eq!(json["installed"][0], serde_json::json!("豆包输入法"));

        let unavailable = serde_json::to_value(ImeStatus::unavailable()).unwrap();
        assert_eq!(unavailable["detected"], serde_json::json!(false));
        assert!(unavailable["active"].is_null());
        assert!(unavailable["expected"].is_null());
        assert!(unavailable["matchesExpected"].is_null());
        assert_eq!(unavailable["installed"], serde_json::json!([]));
    }
}
