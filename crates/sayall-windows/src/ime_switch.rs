//! 自动切换输入法（对齐 Mac「语音输入」页）：
//! 语音开始前把当前会话切到目标输入法；可选在语音结束后恢复原输入法。
//!
//! 只使用公开 TSF API（ITfInputProcessorProfileMgr + TF_IPPMF_FORSESSION），
//! 不读取或修改任何输入法私有配置/进程。日志只记结果与计数，不落输入法
//! 显示名或 GUID。

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 提交观察器不可用时的兜底窗口；正常路径等待目标输入法文字提交稳定后恢复。
pub const RESTORE_COMMIT_WINDOW_MS: u64 = 1500;
const COMMIT_QUIET_MS: u64 = 900;
const COMMIT_NO_ACTIVITY_TIMEOUT_MS: u64 = 12_000;
const COMMIT_WATCH_MAX_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitWaitDecision {
    Continue,
    Settled,
    NoActivity,
    MaxWait,
}

fn commit_wait_decision(
    now_ms: u64,
    started_ms: u64,
    last_activity_ms: Option<u64>,
    quiet_ms: u64,
    no_activity_timeout_ms: u64,
    max_wait_ms: u64,
) -> CommitWaitDecision {
    if let Some(last) = last_activity_ms {
        if now_ms.saturating_sub(last) >= quiet_ms {
            return CommitWaitDecision::Settled;
        }
    }
    if last_activity_ms.is_none() && now_ms.saturating_sub(started_ms) >= no_activity_timeout_ms {
        return CommitWaitDecision::NoActivity;
    }
    if now_ms.saturating_sub(started_ms) >= max_wait_ms {
        return CommitWaitDecision::MaxWait;
    }
    CommitWaitDecision::Continue
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchConfig {
    pub enabled: bool,
    pub target_id: Option<String>,
    pub restore: bool,
}

impl Default for AutoSwitchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            target_id: None,
            restore: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputMethodOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InputMethodList {
    pub methods: Vec<InputMethodOption>,
    pub active_id: Option<String>,
    /// 最近一次自动切换失败（未选目标/目标不可用/切换未确认）；成功切换或修改设置后清除。
    pub auto_switch_failed: bool,
}

/// 自动切换失败原因；调用方必须据此阻断本次语音键注入，不得静默继续。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchBlockReason {
    NoTarget,
    InvalidTarget,
    Unavailable,
    Failed,
}

impl SwitchBlockReason {
    pub fn token(self) -> &'static str {
        match self {
            Self::NoTarget => "no_target",
            Self::InvalidTarget => "invalid_target",
            Self::Unavailable => "target_unavailable",
            Self::Failed => "switch_failed",
        }
    }
}

/// 给用户看的阻断原因（连接页/语音页错误与快照共用，不含输入法名称或 ID）。
pub fn switch_block_user_message(reason: SwitchBlockReason) -> &'static str {
    match reason {
        SwitchBlockReason::NoTarget => "请先在「语音输入」页选择要自动切换的输入法",
        SwitchBlockReason::InvalidTarget | SwitchBlockReason::Unavailable => {
            "所选输入法当前不可用，请重新选择"
        }
        SwitchBlockReason::Failed => "未能确认语音输入法已选中，请重试",
    }
}

static CONFIG: OnceLock<Mutex<AutoSwitchConfig>> = OnceLock::new();
static ACTIVE_HOLD: OnceLock<Mutex<Option<ActiveImeRestore>>> = OnceLock::new();
static EPOCH: AtomicU64 = AtomicU64::new(1);
static RESTORE_GENERATION: AtomicU64 = AtomicU64::new(1);
static FAILED: AtomicBool = AtomicBool::new(false);

fn config_slot() -> &'static Mutex<AutoSwitchConfig> {
    CONFIG.get_or_init(|| Mutex::new(AutoSwitchConfig::default()))
}

fn hold_slot() -> &'static Mutex<Option<ActiveImeRestore>> {
    ACTIVE_HOLD.get_or_init(|| Mutex::new(None))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct ActiveImeRestore {
    epoch: u64,
    #[cfg(windows)]
    previous: windows_impl::ProfileKey,
    #[cfg(windows)]
    target: windows_impl::ProfileKey,
}

fn note(message: String) {
    #[cfg(windows)]
    crate::ble::gatt_note(message);
    #[cfg(not(windows))]
    let _ = message;
}

pub fn switch_failed() -> bool {
    FAILED.load(Ordering::SeqCst)
}

fn mark_failed() {
    FAILED.store(true, Ordering::SeqCst);
}

fn clear_failed() {
    FAILED.store(false, Ordering::SeqCst);
}

/// 更新运行态配置（启动恢复、界面保存时调用）。
pub fn configure(config: AutoSwitchConfig) {
    let enabled = config.enabled;
    let restore = config.restore;
    #[cfg(windows)]
    windows_impl::ensure_session_watcher();
    *lock(config_slot()) = config;
    clear_failed();
    if !enabled {
        finish_active_voice_session();
    } else if !restore {
        // 关闭恢复选项时保持目标输入法：取消尚未触发的恢复计时并释放持有，
        // 不再进入提交窗口，也不在后续会话结束时恢复。
        discard_active_voice_session();
    }
}

/// 已安装输入法列表（含当前会话活动输入法 id 与最近自动切换失败状态）。
pub fn list_input_methods() -> Result<InputMethodList, String> {
    #[cfg(windows)]
    {
        let mut list = windows_impl::list_input_methods()?;
        list.auto_switch_failed = switch_failed();
        Ok(list)
    }
    #[cfg(not(windows))]
    {
        Ok(InputMethodList {
            auto_switch_failed: switch_failed(),
            ..InputMethodList::default()
        })
    }
}

/// 语音开始前调用：按配置切到目标输入法并确认选中。
///
/// 返回用于恢复的 epoch（0 = 无需恢复）；Err = 未选择目标/目标不可用/切换未确认，
/// 调用方必须停止发送语音键并在界面显示失败原因。
pub fn begin_voice_session() -> Result<u64, SwitchBlockReason> {
    #[cfg(windows)]
    {
        let config = lock(config_slot()).clone();
        if !config.enabled {
            return Ok(0);
        }
        let Some(target_id) = config.target_id.as_deref().filter(|id| !id.is_empty()) else {
            // 默认开启但尚未选择目标时跳过切换（不阻断语音键）；界面仍显示选择提示。
            clear_failed();
            note("ime_auto_switch action=begin outcome=skipped reason=no_target".to_owned());
            return Ok(0);
        };
        let Some(target) = windows_impl::parse_profile_id(target_id) else {
            mark_failed();
            note(format!(
                "ime_auto_switch action=begin outcome=blocked reason={}",
                SwitchBlockReason::InvalidTarget.token()
            ));
            return Err(SwitchBlockReason::InvalidTarget);
        };
        // 新会话开始：取消尚未触发的恢复计时，连续快速会话复用仍处于目标来源的会话。
        // 与恢复线程共用 hold 锁，避免恢复线程已通过代次检查又抢在新会话前还原旧来源。
        {
            let _slot = lock(hold_slot());
            RESTORE_GENERATION.fetch_add(1, Ordering::SeqCst);
        }
        let started = Instant::now();
        let outcome = windows_impl::run_sta(move || windows_impl::switch_to(target));
        match outcome {
            Ok(windows_impl::SwitchOutcome::Unavailable) => {
                mark_failed();
                note(format!(
                    "ime_auto_switch action=begin outcome=blocked reason={} elapsed_ms={}",
                    SwitchBlockReason::Unavailable.token(),
                    started.elapsed().as_millis()
                ));
                Err(SwitchBlockReason::Unavailable)
            }
            Ok(windows_impl::SwitchOutcome::AlreadyActive) => {
                let reused_epoch = lock(hold_slot())
                    .as_ref()
                    .filter(|active| config.restore && active.target == target)
                    .map(|active| active.epoch);
                if reused_epoch.is_none() {
                    // 目标是系统当前输入法但并非本模块切换所得：清掉可能残留的旧持有，
                    // 避免下一次释放错误恢复更早的来源。
                    *lock(hold_slot()) = None;
                }
                clear_failed();
                match reused_epoch {
                    Some(epoch) => {
                        note(format!(
                            "ime_auto_switch action=begin outcome=reused restore_armed=true elapsed_ms={}",
                            started.elapsed().as_millis()
                        ));
                        Ok(epoch)
                    }
                    None => {
                        note(format!(
                            "ime_auto_switch action=begin outcome=already_active restore_armed=false elapsed_ms={}",
                            started.elapsed().as_millis()
                        ));
                        Ok(0)
                    }
                }
            }
            Ok(windows_impl::SwitchOutcome::Switched { previous }) => {
                clear_failed();
                if !config.restore {
                    note(format!(
                        "ime_auto_switch action=begin outcome=switched restore_armed=false elapsed_ms={}",
                        started.elapsed().as_millis()
                    ));
                    *lock(hold_slot()) = None;
                    return Ok(0);
                }
                let Some(previous) = previous else {
                    note(format!(
                        "ime_auto_switch action=begin outcome=switched restore_armed=false reason=previous_unknown elapsed_ms={}",
                        started.elapsed().as_millis()
                    ));
                    *lock(hold_slot()) = None;
                    return Ok(0);
                };
                let epoch = EPOCH.fetch_add(1, Ordering::SeqCst);
                *lock(hold_slot()) = Some(ActiveImeRestore {
                    epoch,
                    previous,
                    target,
                });
                note(format!(
                    "ime_auto_switch action=begin outcome=switched restore_armed=true elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                Ok(epoch)
            }
            Err(_) => {
                mark_failed();
                note(format!(
                    "ime_auto_switch action=begin outcome=blocked reason={} error_domain=tsf retryable=true elapsed_ms={}",
                    SwitchBlockReason::Failed.token(),
                    started.elapsed().as_millis()
                ));
                Err(SwitchBlockReason::Failed)
            }
        }
    }
    #[cfg(not(windows))]
    {
        Ok(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitWatchOutcome {
    Settled { events: u32 },
    NoActivity,
    MaxWait { events: u32 },
    Unavailable,
    Cancelled,
}

/// 语音会话结束（音频尾部排空、会话回到空闲后）：等目标输入法提交稳定再恢复原输入法。
pub fn finish_voice_session(epoch: u64) {
    if epoch == 0 {
        return;
    }
    let owns = lock(hold_slot())
        .as_ref()
        .is_some_and(|active| active.epoch == epoch);
    if !owns {
        return;
    }
    schedule_commit_restore(epoch);
}

fn schedule_commit_restore(epoch: u64) {
    let generation = {
        let _slot = lock(hold_slot());
        RESTORE_GENERATION.fetch_add(1, Ordering::SeqCst) + 1
    };
    let started = Instant::now();
    note(format!(
        "ime_auto_switch action=restore phase=scheduled epoch={epoch} mode=commit_watch quiet_ms={COMMIT_QUIET_MS} no_activity_ms={COMMIT_NO_ACTIVITY_TIMEOUT_MS} generation={generation}"
    ));
    let spawned = std::thread::Builder::new()
        .name("sayall-ime-restore".to_owned())
        .spawn(move || {
            let cancel = || RESTORE_GENERATION.load(Ordering::SeqCst) != generation;
            #[cfg(windows)]
            let outcome = windows_impl::watch_commit_activity(&cancel);
            #[cfg(not(windows))]
            let outcome = {
                let _ = &cancel;
                CommitWatchOutcome::Unavailable
            };
            let elapsed_ms = started.elapsed().as_millis();
            match outcome {
                CommitWatchOutcome::Settled { events } => note(format!(
                    "ime_auto_switch action=commit_watch phase=completed outcome=settled events={events} elapsed_ms={elapsed_ms}"
                )),
                CommitWatchOutcome::NoActivity => note(format!(
                    "ime_auto_switch action=commit_watch phase=completed outcome=no_activity events=0 elapsed_ms={elapsed_ms}"
                )),
                CommitWatchOutcome::MaxWait { events } => note(format!(
                    "ime_auto_switch action=commit_watch phase=completed outcome=max_wait events={events} elapsed_ms={elapsed_ms}"
                )),
                CommitWatchOutcome::Unavailable => {
                    note(format!(
                        "ime_auto_switch action=commit_watch phase=completed outcome=unavailable elapsed_ms={elapsed_ms}"
                    ));
                    let remaining = Duration::from_millis(RESTORE_COMMIT_WINDOW_MS)
                        .saturating_sub(started.elapsed());
                    if !remaining.is_zero() {
                        std::thread::sleep(remaining);
                    }
                }
                CommitWatchOutcome::Cancelled => {
                    note(format!(
                        "ime_auto_switch action=restore phase=cancelled epoch={epoch} generation={generation} elapsed_ms={}",
                        started.elapsed().as_millis()
                    ));
                    return;
                }
            }
            if cancel() {
                note(format!(
                    "ime_auto_switch action=restore phase=cancelled epoch={epoch} generation={generation} elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                return;
            }
            let (active, cancelled) = {
                let mut slot = lock(hold_slot());
                if RESTORE_GENERATION.load(Ordering::SeqCst) != generation {
                    (None, true)
                } else {
                    let active = match slot.as_ref() {
                        Some(active) if active.epoch == epoch => slot.take(),
                        _ => None,
                    };
                    (active, false)
                }
            };
            if cancelled {
                note(format!(
                    "ime_auto_switch action=restore phase=cancelled epoch={epoch} generation={generation} elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                return;
            }
            restore_token(active);
        });
    if spawned.is_err() {
        let active = lock(hold_slot()).take();
        restore_token(active);
    }
}

/// 无条件结束当前持有者（异常中止/关闭/关闭开关时兜底），立即恢复。
pub fn finish_active_voice_session() {
    let token = {
        let mut slot = lock(hold_slot());
        RESTORE_GENERATION.fetch_add(1, Ordering::SeqCst);
        slot.take()
    };
    restore_token(token);
}

/// 服务虚拟键盘/HID 和弦释放完成后：若 Windows 把 Ctrl/Alt+Shift 误判成
/// 输入法切换并切到了上一个输入法，先把目标输入法切回来，避免慢速语音提交被截断；
/// 后续仍由 `restore_if_still_target` 在提交稳定后恢复原输入法。
pub fn ensure_target_active_after_release() {
    #[cfg(windows)]
    {
        let Some((target, previous)) = lock(hold_slot())
            .as_ref()
            .map(|active| (active.target, active.previous))
        else {
            return;
        };
        if target == previous {
            return;
        }
        let started = Instant::now();
        match windows_impl::run_sta(move || {
            windows_impl::reassert_target_if_switched_back(target, previous)
        }) {
            Ok(windows_impl::ReassertOutcome::AlreadyTarget) => {}
            Ok(windows_impl::ReassertOutcome::Reactivated) => note(format!(
                "ime_auto_switch action=commit_guard phase=completed outcome=reactivated elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            Ok(windows_impl::ReassertOutcome::SkippedUserChanged) => {}
            Ok(windows_impl::ReassertOutcome::Unconfirmed) => note(format!(
                "ime_auto_switch action=commit_guard phase=completed outcome=unconfirmed elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            Err(_) => note(format!(
                "ime_auto_switch action=commit_guard phase=completed outcome=failed error_domain=tsf retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            )),
        }
    }
}

/// 指定会话号立即恢复（错误/中断路径，不等待提交窗口）。
pub fn finish_voice_session_now(epoch: u64) {
    if epoch == 0 {
        return;
    }
    let token = {
        let mut slot = lock(hold_slot());
        RESTORE_GENERATION.fetch_add(1, Ordering::SeqCst);
        match slot.as_ref() {
            Some(active) if active.epoch == epoch => slot.take(),
            _ => None,
        }
    };
    restore_token(token);
}

/// 取消待执行的恢复并丢弃持有，不还原原输入法（关闭恢复选项时保持目标输入法）。
fn discard_active_voice_session() {
    let mut slot = lock(hold_slot());
    RESTORE_GENERATION.fetch_add(1, Ordering::SeqCst);
    *slot = None;
}

fn restore_token(token: Option<ActiveImeRestore>) {
    let Some(token) = token else {
        return;
    };
    #[cfg(windows)]
    {
        let started = Instant::now();
        let target = token.target;
        let previous = token.previous;
        let outcome =
            windows_impl::run_sta(move || windows_impl::restore_if_still_target(target, previous));
        match outcome {
            Ok(windows_impl::RestoreOutcome::Restored) => note(format!(
                "ime_auto_switch action=restore phase=completed outcome=restored elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            Ok(windows_impl::RestoreOutcome::SkippedUserChanged) => note(format!(
                "ime_auto_switch action=restore phase=completed outcome=skipped reason=user_changed elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            Ok(windows_impl::RestoreOutcome::Unconfirmed) => note(format!(
                "ime_auto_switch action=restore phase=completed outcome=unconfirmed elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            Err(_) => note(format!(
                "ime_auto_switch action=restore phase=completed outcome=failed error_domain=tsf retryable=true elapsed_ms={}",
                started.elapsed().as_millis()
            )),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = token;
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::sync::Arc;
    use std::sync::Condvar;
    use windows::core::{implement, GUID, HRESULT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationEventHandler,
        IUIAutomationEventHandler_Impl, TreeScope_Element, UIA_TextPatternId,
        UIA_Text_TextChangedEventId, UIA_ValuePatternId, UIA_EVENT_ID,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
    use windows::Win32::UI::TextServices::{
        CLSID_TF_ThreadMgr, ITfInputProcessorProfileMgr, ITfInputProcessorProfiles, ITfThreadMgrEx,
        GUID_TFCAT_TIP_KEYBOARD, TF_INPUTPROCESSORPROFILE, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
        TF_IPPMF_FORSESSION, TF_IPP_FLAG_ENABLED, TF_PROFILETYPE_INPUTPROCESSOR,
        TF_PROFILETYPE_KEYBOARDLAYOUT, TF_TMAE_NOACTIVATETIP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetForegroundWindow, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    const CLSID_TF_INPUT_PROCESSOR_PROFILES: GUID =
        GUID::from_u128(0x33c53a50_f456_4884_b049_85fd643e_cfed);
    const ZERO_GUID: GUID = GUID::from_u128(0);
    const STA_TIMEOUT: Duration = Duration::from_millis(800);
    const MAX_SCANNED_PROFILES: usize = 256;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct ProfileKey {
        pub langid: u16,
        pub clsid: GUID,
        pub guid_profile: GUID,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum SwitchOutcome {
        Unavailable,
        AlreadyActive,
        Switched { previous: Option<ProfileKey> },
    }

    fn guid_hex(guid: &GUID) -> String {
        format!(
            "{:08x}{:04x}{:04x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            guid.data1,
            guid.data2,
            guid.data3,
            guid.data4[0],
            guid.data4[1],
            guid.data4[2],
            guid.data4[3],
            guid.data4[4],
            guid.data4[5],
            guid.data4[6],
            guid.data4[7],
        )
    }

    fn guid_from_hex(text: &str) -> Option<GUID> {
        if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |range: std::ops::Range<usize>| u8::from_str_radix(&text[range], 16).ok();
        let word = |range: std::ops::Range<usize>| u16::from_str_radix(&text[range], 16).ok();
        let dword = |range: std::ops::Range<usize>| u32::from_str_radix(&text[range], 16).ok();
        Some(GUID {
            data1: dword(0..8)?,
            data2: word(8..12)?,
            data3: word(12..16)?,
            data4: [
                byte(16..18)?,
                byte(18..20)?,
                byte(20..22)?,
                byte(22..24)?,
                byte(24..26)?,
                byte(26..28)?,
                byte(28..30)?,
                byte(30..32)?,
            ],
        })
    }

    pub(super) fn profile_id(key: ProfileKey) -> String {
        format!(
            "{:04x}:{}:{}",
            key.langid,
            guid_hex(&key.clsid),
            guid_hex(&key.guid_profile)
        )
    }

    pub(super) fn parse_profile_id(id: &str) -> Option<ProfileKey> {
        let mut parts = id.split(':');
        let langid = u16::from_str_radix(parts.next()?, 16).ok()?;
        let clsid = guid_from_hex(parts.next()?)?;
        let guid_profile = guid_from_hex(parts.next()?)?;
        if parts.next().is_some() || langid == 0 || clsid == ZERO_GUID || guid_profile == ZERO_GUID
        {
            return None;
        }
        Some(ProfileKey {
            langid,
            clsid,
            guid_profile,
        })
    }

    fn key_from_profile(profile: &TF_INPUTPROCESSORPROFILE) -> ProfileKey {
        ProfileKey {
            langid: profile.langid,
            clsid: profile.clsid,
            guid_profile: profile.guidProfile,
        }
    }

    #[derive(Debug, Clone, Copy, Default)]
    struct SessionReading {
        ready: bool,
        profile: Option<ProfileKey>,
    }

    fn session_slot() -> &'static (Mutex<SessionReading>, Condvar) {
        static SLOT: OnceLock<(Mutex<SessionReading>, Condvar)> = OnceLock::new();
        SLOT.get_or_init(|| (Mutex::new(SessionReading::default()), Condvar::new()))
    }

    fn read_active_key(manager: &ITfInputProcessorProfileMgr) -> Option<ProfileKey> {
        let mut profile = TF_INPUTPROCESSORPROFILE::default();
        unsafe {
            manager
                .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile)
                .ok()?;
        }
        (profile.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR
            && profile.clsid != ZERO_GUID
            && profile.guidProfile != ZERO_GUID)
            .then(|| key_from_profile(&profile))
    }

    /// 常驻 TSF 会话线程：只作为新 STA 线程读取失败时的后备快照。它收不到用户
    /// 手动 Win+Space / 任务栏切换造成的 profile 变更（TSF 上下文停留在旧值），
    /// 因此当前输入法优先由每次操作新起 STA 线程上的管理器读取（见 current_active_key）。
    /// TF_TMAE_NOACTIVATETIP 避免把第三方输入法 DLL 加载进本进程。
    pub(super) fn ensure_session_watcher() {
        static STARTED: OnceLock<()> = OnceLock::new();
        STARTED.get_or_init(|| {
            let spawned = std::thread::Builder::new()
                .name("sayall-ime-session".to_owned())
                .spawn(|| unsafe {
                    if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                        return;
                    }
                    let threads: ITfThreadMgrEx =
                        match CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER) {
                            Ok(threads) => threads,
                            Err(_) => return,
                        };
                    let mut client = 0u32;
                    if threads
                        .ActivateEx(&mut client, TF_TMAE_NOACTIVATETIP)
                        .is_err()
                    {
                        return;
                    }
                    let manager: ITfInputProcessorProfileMgr = match CoCreateInstance(
                        &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                        None,
                        CLSCTX_INPROC_SERVER,
                    ) {
                        Ok(manager) => manager,
                        Err(_) => return,
                    };
                    loop {
                        let mut msg = MSG::default();
                        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                        let profile = read_active_key(&manager);
                        let (lock, wake) = session_slot();
                        {
                            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                            if !guard.ready || guard.profile != profile {
                                guard.ready = true;
                                guard.profile = profile;
                                wake.notify_all();
                            }
                        }
                        std::thread::sleep(Duration::from_millis(40));
                    }
                });
            if spawned.is_err() {
                let (lock, wake) = session_slot();
                let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                guard.ready = true;
                wake.notify_all();
            }
        });
    }

    fn wait_session_reading(timeout: Duration) -> Option<SessionReading> {
        ensure_session_watcher();
        let (lock, wake) = session_slot();
        let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let (guard, _) = wake
            .wait_timeout_while(guard, timeout, |state| !state.ready)
            .unwrap_or_else(|p| p.into_inner());
        guard.ready.then_some(*guard)
    }

    /// 当前输入法优先用「新 STA 线程上的 TSF 管理器」读取：常驻会话线程收不到用户
    /// 手动 Win+Space / 任务栏切换造成的 profile 变更（其 TSF 上下文停留在旧值），
    /// 而每次查询新起的 STA 线程能读到真实当前输入法；新线程读取失败时再回落常驻会话。
    fn current_active_key(manager: &ITfInputProcessorProfileMgr) -> Option<ProfileKey> {
        read_active_key(manager).or_else(|| {
            wait_session_reading(Duration::from_millis(200)).and_then(|reading| reading.profile)
        })
    }

    fn confirm_active_key(
        manager: &ITfInputProcessorProfileMgr,
        target: ProfileKey,
        timeout: Duration,
    ) -> bool {
        let started = Instant::now();
        loop {
            if current_active_key(manager) == Some(target) {
                return true;
            }
            if started.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[derive(Default)]
    struct CommitActivity {
        last: Option<Instant>,
        events: u32,
    }

    #[implement(IUIAutomationEventHandler)]
    struct TextActivityHandler(Arc<Mutex<CommitActivity>>);

    impl IUIAutomationEventHandler_Impl for TextActivityHandler_Impl {
        fn HandleAutomationEvent(
            &self,
            _sender: windows::core::Ref<IUIAutomationElement>,
            _eventid: UIA_EVENT_ID,
        ) -> windows::core::Result<()> {
            if let Ok(mut guard) = self.0.lock() {
                guard.last = Some(Instant::now());
                guard.events = guard.events.saturating_add(1);
            }
            Ok(())
        }
    }

    /// 观察前台焦点控件是否还有文字提交活动（只订阅 TextChanged 事件，不读取文字内容）。
    /// 与 `focus_windows` 的 UIA 工作线程一致，在不拥有窗口的 MTA 线程上使用；
    /// 自身窗口（测试输入框所在的 WebView2 子进程）也允许观察，否则测试框里慢速
    /// 云识别会退回 1.5 秒兜底并提前恢复输入法。
    pub(super) fn watch_commit_activity(cancel: &dyn Fn() -> bool) -> CommitWatchOutcome {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() && hr != HRESULT(1) {
                return CommitWatchOutcome::Unavailable;
            }
        }
        let outcome = watch_commit_activity_inner(cancel);
        unsafe {
            CoUninitialize();
        }
        outcome
    }

    fn watch_commit_activity_inner(cancel: &dyn Fn() -> bool) -> CommitWatchOutcome {
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.0.is_null() {
            return CommitWatchOutcome::Unavailable;
        }
        let automation: IUIAutomation =
            match unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) } {
                Ok(value) => value,
                Err(_) => return CommitWatchOutcome::Unavailable,
            };
        let element = match unsafe { automation.GetFocusedElement() } {
            Ok(element) => element,
            Err(_) => return CommitWatchOutcome::Unavailable,
        };
        if unsafe { element.CurrentIsPassword() }
            .map(|value| value.as_bool())
            .unwrap_or(true)
        {
            return CommitWatchOutcome::Unavailable;
        }
        let has_text_surface = unsafe { element.GetCurrentPattern(UIA_TextPatternId) }.is_ok()
            || unsafe { element.GetCurrentPattern(UIA_ValuePatternId) }.is_ok();
        if !has_text_surface {
            return CommitWatchOutcome::Unavailable;
        }
        let activity = Arc::new(Mutex::new(CommitActivity::default()));
        let handler: IUIAutomationEventHandler = TextActivityHandler(Arc::clone(&activity)).into();
        if unsafe {
            automation.AddAutomationEventHandler(
                UIA_Text_TextChangedEventId,
                &element,
                TreeScope_Element,
                None,
                &handler,
            )
        }
        .is_err()
        {
            return CommitWatchOutcome::Unavailable;
        }
        let started = Instant::now();
        let outcome = loop {
            if cancel() {
                break CommitWatchOutcome::Cancelled;
            }
            let (last_ms, events) = {
                let guard = lock(activity.as_ref());
                (
                    guard
                        .last
                        .map(|last| last.saturating_duration_since(started).as_millis() as u64),
                    guard.events,
                )
            };
            let now_ms = started.elapsed().as_millis() as u64;
            match commit_wait_decision(
                now_ms,
                0,
                last_ms,
                COMMIT_QUIET_MS,
                COMMIT_NO_ACTIVITY_TIMEOUT_MS,
                COMMIT_WATCH_MAX_MS,
            ) {
                CommitWaitDecision::Continue => {}
                CommitWaitDecision::Settled => break CommitWatchOutcome::Settled { events },
                CommitWaitDecision::NoActivity => break CommitWatchOutcome::NoActivity,
                CommitWaitDecision::MaxWait => break CommitWatchOutcome::MaxWait { events },
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let _ = unsafe {
            automation.RemoveAutomationEventHandler(UIA_Text_TextChangedEventId, &element, &handler)
        };
        outcome
    }

    pub(super) fn run_sta<T, F>(task: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sayall-ime-switch".to_owned())
            .spawn(move || {
                let _ = sender.send(sta_body(task));
            })
            .map_err(|error| format!("创建输入法线程失败：{error}"))?;
        match receiver.recv_timeout(STA_TIMEOUT) {
            Ok(result) => result,
            Err(_) => Err("输入法切换超时".to_owned()),
        }
    }

    fn sta_body<T, F>(task: F) -> Result<T, String>
    where
        F: FnOnce() -> Result<T, String>,
    {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() && hr != windows::core::HRESULT(1) {
                return Err(format!("CoInitializeEx(STA) 失败：{hr:?}"));
            }
            let result = task();
            CoUninitialize();
            result
        }
    }

    fn manager() -> Result<ITfInputProcessorProfileMgr, String> {
        unsafe {
            CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|error| format!("创建 TSF 配置管理器失败：{error}"))
        }
    }

    fn activate_profile(
        manager: &ITfInputProcessorProfileMgr,
        key: ProfileKey,
    ) -> Result<(), String> {
        unsafe {
            manager
                .ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    key.langid,
                    &key.clsid,
                    &key.guid_profile,
                    HKL::default(),
                    TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
                )
                .map_err(|error| format!("激活输入法失败：{error}"))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum RestoreOutcome {
        Restored,
        SkippedUserChanged,
        Unconfirmed,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) enum ReassertOutcome {
        AlreadyTarget,
        Reactivated,
        SkippedUserChanged,
        Unconfirmed,
    }

    pub(super) fn reassert_target_if_switched_back(
        target: ProfileKey,
        previous: ProfileKey,
    ) -> Result<ReassertOutcome, String> {
        let manager = manager()?;
        let current = current_active_key(&manager);
        if current == Some(target) {
            return Ok(ReassertOutcome::AlreadyTarget);
        }
        if current != Some(previous) {
            return Ok(ReassertOutcome::SkippedUserChanged);
        }
        activate_profile(&manager, target)?;
        let confirmed = confirm_active_key(&manager, target, Duration::from_millis(900));
        Ok(if confirmed {
            ReassertOutcome::Reactivated
        } else {
            ReassertOutcome::Unconfirmed
        })
    }

    pub(super) fn restore_if_still_target(
        target: ProfileKey,
        previous: ProfileKey,
    ) -> Result<RestoreOutcome, String> {
        let manager = manager()?;
        let current = current_active_key(&manager);
        if current != Some(target) {
            return Ok(RestoreOutcome::SkippedUserChanged);
        }
        activate_profile(&manager, previous)?;
        let confirmed = confirm_active_key(&manager, previous, Duration::from_millis(900));
        Ok(if confirmed {
            RestoreOutcome::Restored
        } else {
            RestoreOutcome::Unconfirmed
        })
    }

    pub(super) fn switch_to(target: ProfileKey) -> Result<SwitchOutcome, String> {
        let manager = manager()?;
        if !profile_available(&manager, target) {
            return Ok(SwitchOutcome::Unavailable);
        }
        // 优先用新 STA 线程上的 TSF 管理器读取当前输入法（要能跟上用户手动切换）。
        let previous = current_active_key(&manager);
        // 即使读取结果已经是目标也再激活一次：读取可能滞后于用户刚做的切换。
        activate_profile(&manager, target)?;
        let confirmed = confirm_active_key(&manager, target, Duration::from_millis(900));
        if !confirmed {
            return Err("输入法切换后未确认选中".to_owned());
        }
        if previous == Some(target) {
            return Ok(SwitchOutcome::AlreadyActive);
        }
        Ok(SwitchOutcome::Switched { previous })
    }

    fn profile_is_selectable(profile: &TF_INPUTPROCESSORPROFILE) -> bool {
        profile.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR
            && profile.langid != 0
            && (profile.dwFlags & TF_IPP_FLAG_ENABLED) != 0
            && profile.clsid != ZERO_GUID
            && profile.guidProfile != ZERO_GUID
    }

    fn profile_available(manager: &ITfInputProcessorProfileMgr, target: ProfileKey) -> bool {
        let Ok(enumerator) = (unsafe { manager.EnumProfiles(target.langid) }) else {
            return false;
        };
        let mut batch = [TF_INPUTPROCESSORPROFILE::default(); 16];
        let mut scanned = 0usize;
        loop {
            let mut fetched: u32 = 0;
            if unsafe { enumerator.Next(&mut batch, &mut fetched) }.is_err() || fetched == 0 {
                break;
            }
            for profile in &batch[..fetched as usize] {
                scanned += 1;
                if profile_is_selectable(profile)
                    && profile.langid == target.langid
                    && key_from_profile(profile) == target
                {
                    return true;
                }
            }
            if (fetched as usize) < batch.len() || scanned >= MAX_SCANNED_PROFILES {
                break;
            }
        }
        false
    }

    fn description(
        profiles: &ITfInputProcessorProfiles,
        profile: &TF_INPUTPROCESSORPROFILE,
    ) -> Option<String> {
        unsafe {
            let description = profiles
                .GetLanguageProfileDescription(&profile.clsid, profile.langid, &profile.guidProfile)
                .ok()?;
            let name = description.to_string();
            let trimmed = name.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
    }

    pub(super) fn list_input_methods() -> Result<InputMethodList, String> {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sayall-ime-list".to_owned())
            .spawn(move || {
                let _ = sender.send(sta_body(list_inner));
            })
            .map_err(|error| format!("创建输入法列表线程失败：{error}"))?;
        match receiver.recv_timeout(STA_TIMEOUT) {
            Ok(result) => result,
            Err(_) => Err("读取输入法列表超时".to_owned()),
        }
    }

    fn list_inner() -> Result<InputMethodList, String> {
        let manager = manager()?;
        let profiles: ITfInputProcessorProfiles = unsafe {
            CoCreateInstance(
                &CLSID_TF_INPUT_PROCESSOR_PROFILES,
                None,
                CLSCTX_INPROC_SERVER,
            )
            .map_err(|error| format!("创建 TSF 配置列表接口失败：{error}"))?
        };
        let active_id = current_active_key(&manager).map(profile_id);
        // EnumProfiles(0) 会列出所有注册过的 TIP（包括已从 Windows 设置里删除、
        // 仅残留注册项的输入法）；只保留当前用户启用中的键盘输入法，且排除
        // 触控更正等 langid=0 的系统 TIP，确保与「设置 → 语言和区域」实时一致。
        let mut methods = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let enumerator = unsafe { manager.EnumProfiles(0) }
            .map_err(|error| format!("枚举输入法失败：{error}"))?;
        let mut batch = [TF_INPUTPROCESSORPROFILE::default(); 16];
        let mut scanned = 0usize;
        loop {
            let mut fetched: u32 = 0;
            if unsafe { enumerator.Next(&mut batch, &mut fetched) }.is_err() || fetched == 0 {
                break;
            }
            for profile in &batch[..fetched as usize] {
                scanned += 1;
                if !profile_is_selectable(profile) {
                    continue;
                }
                let key = key_from_profile(profile);
                let id = profile_id(key);
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Some(name) = description(&profiles, profile) else {
                    continue;
                };
                methods.push(InputMethodOption { id, name });
            }
            if (fetched as usize) < batch.len() || scanned >= MAX_SCANNED_PROFILES {
                break;
            }
        }
        methods.sort_by(|left, right| {
            (left.name.to_lowercase(), &left.name).cmp(&(right.name.to_lowercase(), &right.name))
        });
        methods.truncate(64);
        Ok(InputMethodList {
            methods,
            active_id,
            auto_switch_failed: switch_failed(),
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn profile_id_round_trips_and_rejects_malformed() {
            let key = ProfileKey {
                langid: 0x0804,
                clsid: GUID::from_u128(0x9d2b2e2b_3c93_4d2f_9d35_6eeb85f0d2b0),
                guid_profile: GUID::from_u128(0x2b4d4b3a_4d4f_4c0a_8e66_7f771a2b9c10),
            };
            let id = profile_id(key);
            assert_eq!(parse_profile_id(&id), Some(key));
            assert!(parse_profile_id("").is_none());
            assert!(parse_profile_id("0804:zz:00").is_none());
            assert!(parse_profile_id(
                "0804:00000000000000000000000000000000:00000000000000000000000000000000"
            )
            .is_none());
        }

        #[test]
        fn selectable_profiles_require_enabled_input_processor() {
            let base = TF_INPUTPROCESSORPROFILE {
                dwProfileType: TF_PROFILETYPE_INPUTPROCESSOR,
                langid: 0x0804,
                clsid: GUID::from_u128(1),
                guidProfile: GUID::from_u128(2),
                dwFlags: TF_IPP_FLAG_ENABLED,
                ..Default::default()
            };
            assert!(profile_is_selectable(&base));

            let mut disabled = base;
            disabled.dwFlags = 0;
            assert!(!profile_is_selectable(&disabled));

            let mut active_only = base;
            active_only.dwFlags = 1;
            assert!(!profile_is_selectable(&active_only));

            let mut touch = base;
            touch.langid = 0;
            assert!(!profile_is_selectable(&touch));

            let mut layout = base;
            layout.dwProfileType = TF_PROFILETYPE_KEYBOARDLAYOUT;
            assert!(!profile_is_selectable(&layout));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_enabled_and_restores_by_default() {
        let config = AutoSwitchConfig::default();
        assert!(config.enabled);
        assert!(config.restore);
        assert!(config.target_id.is_none());
    }

    #[test]
    fn enabled_without_target_skips_switch_without_blocking_voice() {
        configure(AutoSwitchConfig {
            enabled: true,
            target_id: None,
            restore: true,
        });
        assert_eq!(begin_voice_session(), Ok(0));
        assert!(!switch_failed());
        configure(AutoSwitchConfig::default());
    }

    #[test]
    fn config_serializes_camel_case() {
        let value = serde_json::to_value(AutoSwitchConfig {
            enabled: true,
            target_id: Some("target".to_owned()),
            restore: true,
        })
        .expect("serialize");
        assert_eq!(value["targetId"], "target");
        assert_eq!(value["restore"], true);
    }

    #[test]
    fn list_and_block_reasons_expose_stable_tokens() {
        let list = InputMethodList {
            methods: vec![InputMethodOption {
                id: "0804:aa:bb".to_owned(),
                name: "输入法".to_owned(),
            }],
            active_id: Some("0804:aa:bb".to_owned()),
            auto_switch_failed: true,
        };
        let value = serde_json::to_value(&list).expect("serialize");
        assert_eq!(value["autoSwitchFailed"], true);
        assert_eq!(value["activeId"], "0804:aa:bb");
        assert_eq!(SwitchBlockReason::NoTarget.token(), "no_target");
        assert_eq!(SwitchBlockReason::InvalidTarget.token(), "invalid_target");
        assert_eq!(SwitchBlockReason::Unavailable.token(), "target_unavailable");
        assert_eq!(SwitchBlockReason::Failed.token(), "switch_failed");
        assert!(switch_block_user_message(SwitchBlockReason::NoTarget).contains("选择"));
        assert!(switch_block_user_message(SwitchBlockReason::Failed).contains("未能确认"));
    }

    #[test]
    fn commit_wait_decision_waits_for_text_activity_to_settle() {
        assert_eq!(
            commit_wait_decision(1500, 0, None, 900, 12_000, 30_000),
            CommitWaitDecision::Continue
        );
        assert_eq!(
            commit_wait_decision(12_000, 0, None, 900, 12_000, 30_000),
            CommitWaitDecision::NoActivity
        );
        // 慢速云识别 3.2s 后才开始上屏：稳定窗口从最后一次文字变化起算。
        assert_eq!(
            commit_wait_decision(4000, 0, Some(3200), 900, 12_000, 30_000),
            CommitWaitDecision::Continue
        );
        assert_eq!(
            commit_wait_decision(4100, 0, Some(3200), 900, 12_000, 30_000),
            CommitWaitDecision::Settled
        );
        // 连续流式更新会不断推迟恢复，但总等待有上限。
        assert_eq!(
            commit_wait_decision(19_900, 0, Some(19_500), 900, 12_000, 30_000),
            CommitWaitDecision::Continue
        );
        assert_eq!(
            commit_wait_decision(30_000, 0, Some(29_500), 900, 12_000, 30_000),
            CommitWaitDecision::MaxWait
        );
        assert_eq!(
            commit_wait_decision(30_800, 0, Some(29_900), 900, 12_000, 30_000),
            CommitWaitDecision::Settled
        );
    }
}
