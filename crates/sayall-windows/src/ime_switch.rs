//! 自动切换输入法（对齐 Mac「语音输入」页）：
//! 语音开始前把当前会话切到目标输入法；可选在语音结束后恢复原输入法。
//!
//! 只使用公开 TSF API（ITfInputProcessorProfileMgr + TF_IPPMF_FORSESSION），
//! 不读取或修改任何输入法私有配置/进程。日志只记结果与计数，不落输入法
//! 显示名或 GUID。

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AutoSwitchConfig {
    pub enabled: bool,
    pub target_id: Option<String>,
    pub restore: bool,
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
}

static CONFIG: OnceLock<Mutex<AutoSwitchConfig>> = OnceLock::new();
static ACTIVE_HOLD: OnceLock<Mutex<Option<ActiveImeRestore>>> = OnceLock::new();
static EPOCH: AtomicU64 = AtomicU64::new(1);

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
}

fn note(message: String) {
    #[cfg(windows)]
    crate::ble::gatt_note(message);
    #[cfg(not(windows))]
    let _ = message;
}

/// 更新运行态配置（启动恢复、界面保存时调用）。
pub fn configure(config: AutoSwitchConfig) {
    let enabled = config.enabled;
    *lock(config_slot()) = config;
    if !enabled {
        finish_active_voice_session();
    }
}

/// 已安装输入法列表（含当前会话活动输入法 id）。
pub fn list_input_methods() -> Result<InputMethodList, String> {
    #[cfg(windows)]
    {
        windows_impl::list_input_methods()
    }
    #[cfg(not(windows))]
    {
        Ok(InputMethodList::default())
    }
}

/// 语音开始前调用：按配置切到目标输入法。返回用于恢复的 epoch（0 = 无需恢复）。
pub fn begin_voice_session() -> u64 {
    #[cfg(windows)]
    {
        let config = lock(config_slot()).clone();
        if !config.enabled {
            return 0;
        }
        let Some(target_id) = config.target_id.as_deref().filter(|id| !id.is_empty()) else {
            note("ime_auto_switch action=begin outcome=skipped reason=no_target".to_owned());
            return 0;
        };
        if crate::ime::foreground_is_self() {
            note("ime_auto_switch action=begin outcome=skipped reason=self_foreground".to_owned());
            return 0;
        }
        let Some(target) = windows_impl::parse_profile_id(target_id) else {
            note("ime_auto_switch action=begin outcome=skipped reason=invalid_target".to_owned());
            return 0;
        };
        // 上一轮若还未收尾，先恢复旧输入法再开始新一次切换。
        finish_active_voice_session();
        let started = std::time::Instant::now();
        let outcome = windows_impl::run_sta(move || windows_impl::switch_to(target));
        match outcome {
            Ok(windows_impl::SwitchOutcome::Unavailable) => {
                note(
                    "ime_auto_switch action=begin outcome=skipped reason=target_unavailable"
                        .to_owned(),
                );
                0
            }
            Ok(windows_impl::SwitchOutcome::AlreadyActive) => {
                note(format!(
                    "ime_auto_switch action=begin outcome=already_active restore={} elapsed_ms={}",
                    config.restore,
                    started.elapsed().as_millis()
                ));
                0
            }
            Ok(windows_impl::SwitchOutcome::Switched { previous }) => {
                if config.restore && previous.is_some() {
                    let epoch = EPOCH.fetch_add(1, Ordering::SeqCst);
                    *lock(hold_slot()) = Some(ActiveImeRestore {
                        epoch,
                        previous: previous.expect("checked"),
                    });
                    note(format!(
                        "ime_auto_switch action=begin outcome=switched restore_armed=true elapsed_ms={}",
                        started.elapsed().as_millis()
                    ));
                    epoch
                } else {
                    note(format!(
                        "ime_auto_switch action=begin outcome=switched restore_armed={} elapsed_ms={}",
                        config.restore && previous.is_some(),
                        started.elapsed().as_millis()
                    ));
                    0
                }
            }
            Err(_) => {
                note(format!(
                    "ime_auto_switch action=begin outcome=failed error_domain=tsf retryable=true elapsed_ms={}",
                    started.elapsed().as_millis()
                ));
                0
            }
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// 语音会话结束：仅当 epoch 仍是当前持有者时恢复原输入法。
pub fn finish_voice_session(epoch: u64) {
    if epoch == 0 {
        return;
    }
    let token = {
        let mut slot = lock(hold_slot());
        match slot.as_ref() {
            Some(active) if active.epoch == epoch => slot.take(),
            _ => None,
        }
    };
    restore_token(token);
}

/// 无条件结束当前持有者（异常中止/关闭/关闭开关时兜底）。
pub fn finish_active_voice_session() {
    let token = lock(hold_slot()).take();
    restore_token(token);
}

fn restore_token(token: Option<ActiveImeRestore>) {
    let Some(token) = token else {
        return;
    };
    #[cfg(windows)]
    {
        let started = std::time::Instant::now();
        let outcome = windows_impl::run_sta(move || windows_impl::activate(token.previous));
        match outcome {
            Ok(()) => note(format!(
                "ime_auto_switch action=restore outcome=restored elapsed_ms={}",
                started.elapsed().as_millis()
            )),
            Err(_) => note(format!(
                "ime_auto_switch action=restore outcome=failed error_domain=tsf retryable=true elapsed_ms={}",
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
    use windows::core::GUID;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
    use windows::Win32::UI::TextServices::{
        ITfInputProcessorProfileMgr, ITfInputProcessorProfiles, GUID_TFCAT_TIP_KEYBOARD,
        TF_INPUTPROCESSORPROFILE, TF_IPPMF_FORSESSION, TF_IPP_FLAG_ENABLED,
        TF_PROFILETYPE_INPUTPROCESSOR, TF_PROFILETYPE_KEYBOARDLAYOUT,
    };

    const CLSID_TF_INPUT_PROCESSOR_PROFILES: GUID =
        GUID::from_u128(0x33c53a50_f456_4884_b049_85fd643e_cfed);
    const ZERO_GUID: GUID = GUID::from_u128(0);
    const STA_TIMEOUT: Duration = Duration::from_millis(800);
    const SESSION_REBIND_SETTLE: Duration = Duration::from_millis(50);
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

    fn active_profile(manager: &ITfInputProcessorProfileMgr) -> Option<TF_INPUTPROCESSORPROFILE> {
        let mut profile = TF_INPUTPROCESSORPROFILE::default();
        unsafe {
            manager
                .GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut profile)
                .ok()?;
        }
        (profile.clsid != ZERO_GUID).then_some(profile)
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
                    TF_IPPMF_FORSESSION,
                )
                .map_err(|error| format!("激活输入法失败：{error}"))
        }
    }

    pub(super) fn activate(key: ProfileKey) -> Result<(), String> {
        let manager = manager()?;
        activate_profile(&manager, key)
    }

    pub(super) fn switch_to(target: ProfileKey) -> Result<SwitchOutcome, String> {
        let manager = manager()?;
        if !profile_available(&manager, target) {
            return Ok(SwitchOutcome::Unavailable);
        }
        let previous = active_profile(&manager);
        if previous.as_ref().map(key_from_profile) == Some(target) {
            return Ok(SwitchOutcome::AlreadyActive);
        }
        activate_profile(&manager, target)?;
        std::thread::sleep(SESSION_REBIND_SETTLE);
        Ok(SwitchOutcome::Switched {
            previous: previous.as_ref().map(key_from_profile),
        })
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
        let active = active_profile(&manager);
        let active_id = active.as_ref().map(|p| profile_id(key_from_profile(p)));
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
        Ok(InputMethodList { methods, active_id })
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
    fn default_config_is_disabled() {
        let config = AutoSwitchConfig::default();
        assert!(!config.enabled);
        assert!(!config.restore);
        assert!(config.target_id.is_none());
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
}
