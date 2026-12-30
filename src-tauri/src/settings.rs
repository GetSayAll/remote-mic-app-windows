use sayall_core::{
    export_portable_library, import_portable_library, merge_library, normalize_gain_db,
    sanitize_allowed_transcript_applications, validate_library, AllowedTranscriptApplication,
    AppIconIdentifier, AppLanguage, AppSettings, ChromecastVoiceMode, MacroLibraryDocument,
    ThemePreference, UsageStatistics, VoiceInputTool, MACRO_LIBRARY_FORMAT_VERSION,
    PORTABLE_MAX_BYTES,
};
use sayall_windows::send_input::{
    ButtonMappings, ButtonTrigger, KeyChord, KeyCode, BUTTON_MAPPINGS_SCHEMA_VERSION,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::onboarding::{self, OnboardingState, OnboardingStep};
use crate::personalized_configuration::{
    ImportNotice, ImportedMappings, PersonalizedConfigurationError, SettingAdoption,
};

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
    access: Arc<Mutex<()>>,
    /// 按设备映射文件（remote-button-mappings.json）的读改写串行化锁。
    /// 与 `access` 分开：设备映射方法内部可能读取 legacy 映射（需要 access），
    /// 固定锁序 remote_access → access，避免并发保存丢失设备条目。
    remote_access: Arc<Mutex<()>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VoiceToolHotkeyMemory {
    vokie: Option<Vec<KeyCode>>,
    typeless: Option<Vec<KeyCode>>,
}

/// 多遥控器（2026-12-24）：按设备的按键映射（`remote-button-mappings.json`）。
/// `devices` 键 = BLE 地址 token（12 位十六进制小写）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct RemoteButtonMappingsFile {
    version: u32,
    devices: BTreeMap<String, ButtonMappings>,
}

impl Default for RemoteButtonMappingsFile {
    fn default() -> Self {
        Self {
            version: 1,
            devices: BTreeMap::new(),
        }
    }
}

/// 多遥控器：记住每台遥控器的型号与蓝牙系统名（对齐 Mac 档案持久化）。
/// 重启恢复时先回填，离线卡片（尤其 Chromecast）与卡片排序无需等待重新连接。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RemoteDeviceIdentity {
    pub model: Option<sayall_windows::RemoteModel>,
    pub name: Option<String>,
}

impl RemoteDeviceIdentity {
    fn normalized(self) -> Option<Self> {
        let model = self
            .model
            .filter(|model| *model != sayall_windows::RemoteModel::Unknown);
        let name = self
            .name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        (model.is_some() || name.is_some()).then_some(Self { model, name })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct RemoteDeviceIdentitiesFile {
    version: u32,
    devices: BTreeMap<String, RemoteDeviceIdentity>,
}

impl Default for RemoteDeviceIdentitiesFile {
    fn default() -> Self {
        Self {
            version: 1,
            devices: BTreeMap::new(),
        }
    }
}

/// 个性化配置导入结果：整份拒收与成功分开，让界面给出与 Mac 对齐的提示。
pub enum PersonalizedImportResult {
    Imported(PersonalizedImportOutcome),
    UnsupportedVersion,
    InvalidFile,
}

pub struct PersonalizedImportOutcome {
    pub adoption: SettingAdoption,
    pub notices: Vec<ImportNotice>,
    pub button_mappings: ButtonMappings,
    pub settings: AppSettings,
}

impl SettingsStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            access: Arc::new(Mutex::new(())),
            remote_access: Arc::new(Mutex::new(())),
        }
    }

    pub fn load(&self) -> Result<AppSettings, String> {
        let _guard = lock(&self.access);
        self.load_unlocked()
    }

    fn load_unlocked(&self) -> Result<AppSettings, String> {
        let contents = match fs::read_to_string(&self.path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(AppSettings::default()),
            Err(error) => return Err(format!("读取应用设置失败：{error}")),
        };
        // UTF-8 BOM 不是损坏（2026-12-21 现场：`expected value at line 1 column 1`）。
        let contents = contents.strip_prefix('\u{feff}').unwrap_or(&contents);
        let previous_schema = serde_json::from_str::<serde_json::Value>(contents)
            .ok()
            .and_then(|value| value.get("schema_version").and_then(|v| v.as_u64()))
            .unwrap_or(0) as u32;
        let settings = parse_settings(contents)?;
        if previous_schema < sayall_core::settings::TRANSCRIPT_ALLOWLIST_MIN_SCHEMA_VERSION {
            // 一次性迁移只在内存与后续保存时落盘：读取路径不得改写 settings.json，
            // 否则升级/降级安装生命周期里“启动后设置文件逐字节不变”的契约会被破坏。
            static TRANSCRIPT_MIGRATION_LOGGED: std::sync::Once = std::sync::Once::new();
            TRANSCRIPT_MIGRATION_LOGGED.call_once(|| {
                sayall_windows::gatt_note(
                    "SETTINGS TRANSCRIPT_POLICY phase=migrated result=default_off".to_owned(),
                );
            });
        }
        Ok(settings)
    }

    pub fn save_audio_endpoint(
        &self,
        endpoint_id: String,
        endpoint_name: String,
    ) -> Result<(), String> {
        self.update("保存音频端点设置", move |settings| {
            settings.audio_endpoint_id = Some(endpoint_id);
            settings.audio_endpoint_name = Some(endpoint_name);
        })
    }

    pub fn save_selected_remote_id(&self, device_id: String) -> Result<(), String> {
        self.remember_remote_device(device_id)
    }

    /// 多遥控器（2026-12-24，对齐 Mac `registerBluetoothRemote` + 自动选中）：
    /// 记住连接过的设备并设为**活动设备**。
    ///
    /// 同一支遥控器只保留一条记录：`device_token` 把同一设备的多种 id 形态
    /// （扫描 / 恢复 / 保存的差异）归一，命中时用最新的形态覆盖，
    /// 免得启动恢复拿陈旧 id 去连。
    pub fn remember_remote_device(&self, device_id: String) -> Result<(), String> {
        let token = sayall_windows::device_token(&device_id);
        self.update("保存小米语音遥控器设置", move |settings| {
            if let Some(existing) = settings
                .remote_devices
                .iter_mut()
                .find(|known| sayall_windows::device_token(known) == token)
            {
                *existing = device_id.clone();
            } else {
                settings.remote_devices.push(device_id.clone());
            }
            settings.active_remote_id = Some(device_id.clone());
            // 旧字段继续写同一个值：降级安装的旧版本用它恢复单支设备。
            settings.selected_remote_id = Some(device_id);
        })
    }

    /// 多遥控器（2026-12-31）：启动时按 Windows 当前配对状态清理已删除配对的设备。
    /// 现场：用户在系统设置里删掉旧遥控器配对（以及重配换地址）后，旧记录仍在
    /// `remote_devices` 里被无限自动重连，连接页顶部一直挂着「正在寻找遥控器」
    /// 的幽灵卡片。只移除记住列表与活动/旧单值字段里的过期项；按设备映射与
    /// 身份缓存不动（重新配对同一地址后仍可沿用）。返回被移除的设备数量。
    pub fn prune_unpaired_remote_devices(
        &self,
        paired_tokens: &BTreeSet<String>,
    ) -> Result<usize, String> {
        let is_paired =
            |device_id: &str| paired_tokens.contains(&sayall_windows::device_token(device_id));
        if self
            .load()?
            .remote_devices
            .iter()
            .all(|device_id| is_paired(device_id))
        {
            return Ok(0);
        }
        let mut removed = 0;
        self.update("清理已删除配对的遥控器", |settings| {
            let before = settings.remote_devices.len();
            settings
                .remote_devices
                .retain(|device_id| is_paired(device_id));
            removed = before - settings.remote_devices.len();
            if !settings.active_remote_id.as_deref().is_some_and(is_paired) {
                settings.active_remote_id = settings.remote_devices.first().cloned();
            }
            if !settings
                .selected_remote_id
                .as_deref()
                .is_some_and(is_paired)
            {
                settings.selected_remote_id = settings.remote_devices.first().cloned();
            }
        })?;
        Ok(removed)
    }
    /// 连接验证通过（ATVV Ready/Streaming）后记录设备，不改活动选择。
    /// 失败/未就绪的连接不得调用，避免留下幽灵设备进入自动重连。
    pub fn remember_verified_remote_device(&self, device_id: String) -> Result<bool, String> {
        let token = sayall_windows::device_token(&device_id);
        if token.is_empty() {
            return Ok(false);
        }
        let existing = self.load()?;
        if existing
            .remote_devices
            .iter()
            .any(|known| known == &device_id)
        {
            return Ok(false);
        }
        self.update("记录已验证的小米语音遥控器", move |settings| {
            if let Some(current) = settings
                .remote_devices
                .iter_mut()
                .find(|known| sayall_windows::device_token(known) == token)
            {
                *current = device_id.clone();
            } else {
                settings.remote_devices.push(device_id.clone());
            }
        })?;
        Ok(true)
    }

    /// 只在设备已经验证并记住时更新活动设备/旧单值字段；未验证的新设备不落盘。
    pub fn save_active_remote_id_if_remembered(&self, device_id: String) -> Result<bool, String> {
        let token = sayall_windows::device_token(&device_id);
        let loaded = self.load()?;
        let remembered = loaded
            .remote_devices
            .iter()
            .any(|known| sayall_windows::device_token(known) == token);
        if !remembered {
            return Ok(false);
        }
        if loaded.active_remote_id.as_deref() == Some(device_id.as_str())
            && loaded.selected_remote_id.as_deref() == Some(device_id.as_str())
        {
            return Ok(false);
        }
        self.update("保存当前活动遥控器设置", move |settings| {
            settings.active_remote_id = Some(device_id.clone());
            settings.selected_remote_id = Some(device_id);
        })?;
        Ok(true)
    }

    /// 移除设备及其本地配置（按键映射、身份缓存、语音模式等）；
    /// 自动重连与快照移除由运行时命令同步完成。
    pub fn forget_remote_device(&self, device_id: &str) -> Result<(), String> {
        let token = sayall_windows::device_token(device_id);
        let address_token = sayall_windows::remote_address_token(device_id);
        let address_token_for_settings = address_token.clone();
        self.update("移除遥控器设置", move |settings| {
            settings
                .remote_devices
                .retain(|known| sayall_windows::device_token(known) != token);
            if settings
                .active_remote_id
                .as_deref()
                .is_some_and(|id| sayall_windows::device_token(id) == token)
            {
                settings.active_remote_id = None;
            }
            if settings
                .selected_remote_id
                .as_deref()
                .is_some_and(|id| sayall_windows::device_token(id) == token)
            {
                settings.selected_remote_id = None;
            }
            settings.chromecast_voice_modes.remove(&token);
            if let Some(address_token) = &address_token_for_settings {
                settings.chromecast_voice_modes.remove(address_token);
            }
        })?;

        let _guard = lock(&self.remote_access);
        if let Some(address_token) = address_token.as_deref() {
            if let Ok(mut mappings) = self.load_remote_button_mappings_file() {
                if mappings.devices.remove(address_token).is_some() {
                    if let Err(error) = self.write_remote_button_mappings_file(&mappings) {
                        sayall_windows::gatt_note(format!(
                            "settings feature=application action=forget_remote_mapping phase=completed terminal_result=failed reason={error}"
                        ));
                    }
                }
            }
            if let Ok(mut identities) = self.load_remote_device_identities_file() {
                if identities.devices.remove(address_token).is_some() {
                    if let Err(error) = self.write_remote_device_identities_file(&identities) {
                        sayall_windows::gatt_note(format!(
                            "settings feature=application action=forget_remote_identity phase=completed terminal_result=failed reason={error}"
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn save_check_prerelease_updates(&self, enabled: bool) -> Result<(), String> {
        self.update("保存预览版更新设置", move |settings| {
            settings.check_prerelease_updates = enabled;
        })
    }

    pub fn save_launch_at_login(&self, enabled: bool) -> Result<(), String> {
        self.update("保存开机自启动设置", move |settings| {
            settings.launch_at_login = enabled;
        })
    }

    /// 启动时是否自动打开主面板（设置页「启动行为」第二项，默认开启）。
    ///
    /// 对齐 Mac `openMainWindowAtLaunch`：关闭后普通启动只驻留托盘，托盘菜单、
    /// 托盘左键或再次启动应用都会显示主面板；未完成首次设置时仍会显示主面板
    /// （判定在应用启动时）。
    pub fn save_open_window_at_launch(&self, enabled: bool) -> Result<(), String> {
        self.update("保存启动时打开主面板设置", move |settings| {
            settings.open_window_at_launch = enabled;
        })
    }

    /// Phase 3：BthPort 敏感日志配置授权记录。
    pub fn save_rc003_etw_config_authorized(&self, authorized: bool) -> Result<(), String> {
        self.update("保存三键 ETW 配置授权", move |settings| {
            settings.rc003_etw_config_authorized = authorized;
        })
    }

    /// 「锁定当前按键」界面偏好（按键页页脚开关，默认**开启**）。
    ///
    /// 2026-10-18 起持久化：页面挂载时读回、变更时保存，跨页面切换与跨重启
    /// 都保持用户的选择（此前只是页面局部状态，切页即回默认，用户侧"关不掉"）。
    pub fn load_lock_mapping_selection(&self) -> Result<bool, String> {
        self.load().map(|settings| settings.lock_mapping_selection)
    }

    pub fn save_lock_mapping_selection(&self, locked: bool) -> Result<(), String> {
        self.update("保存锁定当前按键设置", move |settings| {
            settings.lock_mapping_selection = locked;
        })
    }

    /// 「回眸」文字记录开关（默认关闭）。关闭只停止新增，不删除已有记录；
    /// 关闭时按不变量强制关闭原始录音。
    pub fn load_local_transcript_history_enabled(&self) -> Result<bool, String> {
        self.load()
            .map(|settings| settings.local_transcript_history_enabled)
    }

    pub fn save_local_transcript_history_enabled(&self, enabled: bool) -> Result<(), String> {
        self.update("保存回眸记录设置", move |settings| {
            settings.local_transcript_history_enabled = enabled;
            if !enabled {
                settings.local_original_audio_recording_enabled = false;
            }
        })
    }

    /// 「回眸」原始录音开关（默认关闭；只在回眸文字开关开启时生效）。
    pub fn load_local_original_audio_recording_enabled(&self) -> Result<bool, String> {
        self.load()
            .map(|settings| settings.local_original_audio_recording_enabled)
    }

    pub fn save_local_original_audio_recording_enabled(&self, enabled: bool) -> Result<(), String> {
        self.update("保存回眸原始录音设置", move |settings| {
            settings.local_original_audio_recording_enabled =
                enabled && settings.local_transcript_history_enabled;
        })
    }

    /// 回眸允许保存历史的应用（默认空 = 不读取、不保存、不显示任何 App）。
    pub fn load_local_transcript_allowed_applications(
        &self,
    ) -> Result<Vec<AllowedTranscriptApplication>, String> {
        self.load()
            .map(|settings| settings.local_transcript_allowed_applications)
    }

    pub fn save_local_transcript_allowed_applications(
        &self,
        allowed: Vec<AllowedTranscriptApplication>,
    ) -> Result<(), String> {
        let allowed = sanitize_allowed_transcript_applications(allowed);
        self.update("保存回眸允许的应用", move |settings| {
            settings.local_transcript_allowed_applications = allowed;
        })
    }

    pub fn save_theme_preference(&self, preference: ThemePreference) -> Result<(), String> {
        self.update("保存外观设置", move |settings| {
            settings.theme_preference = preference;
        })
    }

    /// 应用语言（设置页「通用 > 应用语言」）。与 Mac `ApplicationLanguage` 同值域。
    pub fn save_application_language(&self, language: AppLanguage) -> Result<(), String> {
        self.update("保存应用语言设置", move |settings| {
            settings.application_language = language;
        })
    }

    /// 应用图标（设置页「应用图标」，2026-10-02）。
    pub fn save_app_icon(&self, identifier: AppIconIdentifier) -> Result<(), String> {
        self.update("保存应用图标设置", move |settings| {
            settings.app_icon = identifier;
        })
    }

    /// 连接页选择的输入工具（None = 从未选择，由界面按当前快捷键推断后落存）。
    pub fn save_voice_input_tool(&self, tool: Option<VoiceInputTool>) -> Result<(), String> {
        self.update("保存输入工具设置", move |settings| {
            settings.voice_input_tool = tool;
        })
    }

    pub fn load_chromecast_voice_mode(&self) -> Result<ChromecastVoiceMode, String> {
        self.load_chromecast_voice_mode_for(None)
    }

    pub fn load_chromecast_voice_mode_for(
        &self,
        device_token: Option<&str>,
    ) -> Result<ChromecastVoiceMode, String> {
        self.load().map(|settings| {
            device_token
                .map(str::trim)
                .filter(|token| !token.is_empty())
                .and_then(|token| {
                    settings
                        .chromecast_voice_modes
                        .get(&token.to_ascii_lowercase())
                        .copied()
                })
                .unwrap_or(settings.chromecast_voice_mode)
        })
    }

    pub fn save_chromecast_voice_mode(
        &self,
        mode: ChromecastVoiceMode,
    ) -> Result<ChromecastVoiceMode, String> {
        self.save_chromecast_voice_mode_for(None, mode)
    }

    pub fn save_chromecast_voice_mode_for(
        &self,
        device_token: Option<&str>,
        mode: ChromecastVoiceMode,
    ) -> Result<ChromecastVoiceMode, String> {
        let token = device_token
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_ascii_lowercase);
        self.update("保存 Chromecast 语音键模式设置", move |settings| {
            if let Some(token) = token {
                settings.chromecast_voice_modes.insert(token, mode);
            } else {
                settings.chromecast_voice_mode = mode;
            }
        })?;
        Ok(mode)
    }

    pub fn save_auto_switch_input_method(
        &self,
        enabled: bool,
        target_id: Option<String>,
        restore: bool,
    ) -> Result<(), String> {
        let target_id = target_id
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        self.update("保存自动切换输入法设置", move |settings| {
            settings.auto_switch_input_method_enabled = enabled;
            settings.auto_switch_input_method_target = target_id;
            settings.auto_switch_input_method_restore = restore;
        })
    }

    /// 首次使用向导状态（`onboarding.json`，设计稿 §6）。
    ///
    /// 第一次调用执行一次性迁移判定并落盘，必须在任何其他设置写入之前调用
    /// （Tauri setup 最前段）。之后每次读取都返回已持久化的状态，不重写。
    pub fn ensure_onboarding_state(&self) -> Result<OnboardingState, String> {
        let _guard = lock(&self.access);
        self.ensure_onboarding_state_unlocked()
    }

    fn ensure_onboarding_state_unlocked(&self) -> Result<OnboardingState, String> {
        let path = onboarding::state_path(&self.path);
        match fs::read_to_string(&path) {
            Ok(contents) => match serde_json::from_str::<OnboardingState>(&contents) {
                Ok(state) => Ok(state.normalized()),
                Err(_) => {
                    // 损坏状态：保守修复（有旧安装证据按老用户、否则全新开始），
                    // 立即重写为有效文件，绝不静默丢弃成"没走过向导"。
                    let repaired = onboarding::resolve_initial_state(
                        onboarding::install_evidence_exists(&self.path),
                    );
                    self.write_onboarding_state(&repaired)?;
                    sayall_windows::gatt_note(format!(
                        "onboarding event=migration phase=completed result=passed source={} reason=state_repaired_from_corrupt completed_version={}",
                        if repaired.completed_version > 0 {
                            "existing_install"
                        } else {
                            "fresh_install"
                        },
                        repaired.completed_version
                    ));
                    Ok(repaired)
                }
            },
            Err(error) if error.kind() == ErrorKind::NotFound => {
                // 全新安装 vs 老用户升级：只看配置目录里有没有旧安装证据，
                // 一次性 migration_version 防止第二次启动误判（设计稿 §6.2）。
                let evidence = onboarding::install_evidence_exists(&self.path);
                let state = onboarding::resolve_initial_state(evidence);
                self.write_onboarding_state(&state)?;
                sayall_windows::gatt_note(format!(
                    "onboarding event=migration phase=completed result=passed source={} completed_version={} migration_version={}",
                    if evidence { "existing_install" } else { "fresh_install" },
                    state.completed_version,
                    state.migration_version
                ));
                Ok(state)
            }
            Err(error) => {
                sayall_windows::gatt_note(
                    "onboarding event=state_read phase=completed terminal_result=failed error_domain=settings error_code=read_failed reason=state_file_unreadable retryable=true".to_owned(),
                );
                Err(format!("读取向导状态失败：{error}"))
            }
        }
    }

    /// 持久化当前步骤。步骤未变化时不重写、不重复刷日志。
    pub fn save_onboarding_step(&self, step: OnboardingStep) -> Result<OnboardingState, String> {
        let _guard = lock(&self.access);
        let mut state = self.ensure_onboarding_state_unlocked()?;
        if state.step != step {
            state.step = step;
            state.flow_version = onboarding::CURRENT_FLOW_VERSION;
            self.write_onboarding_state(&state)?;
            sayall_windows::gatt_note(format!(
                "onboarding event=step_persisted step={}",
                state.step.as_str()
            ));
        }
        Ok(state)
    }

    /// 持久化所选控制来源标识。未变化时不重写。
    /// 读写失败只由调用方提示，不阻断向导门禁（门禁使用前端当前选择）。
    pub fn save_onboarding_control_source(
        &self,
        source: String,
    ) -> Result<OnboardingState, String> {
        let source = onboarding::normalize_control_source(&source)
            .ok_or_else(|| "未知的控制方式".to_owned())?;
        let _guard = lock(&self.access);
        let mut state = self.ensure_onboarding_state_unlocked()?;
        if state.control_source.as_deref() != Some(source.as_str()) {
            state.control_source = Some(source.clone());
            self.write_onboarding_state(&state)?;
            sayall_windows::gatt_note(format!(
                "onboarding event=control_source_persisted source={source}"
            ));
        }
        Ok(state)
    }

    /// 设置页「重新运行设置向导」：先回滚未提交的 staged 绑定，再重置向导进度；
    /// 不清除设备/映射/音频/其他设置。此前已完成过向导的用户允许中途跳过。
    pub fn restart_onboarding(&self) -> Result<OnboardingState, String> {
        let _guard = lock(&self.access);
        self.restore_onboarding_staged_binding_unlocked("wizard_restart")?;
        let mut state = self.ensure_onboarding_state_unlocked()?;
        let was_completed = !state.is_active();
        state.step = OnboardingStep::Welcome;
        state.completed_version = 0;
        state.flow_version = onboarding::CURRENT_FLOW_VERSION;
        state.allow_skip = state.allow_skip || was_completed;
        self.write_onboarding_state(&state)?;
        sayall_windows::gatt_note(format!(
            "onboarding event=restarted flow_version={}",
            state.flow_version
        ));
        Ok(state)
    }

    /// 完成向导：提交 staged 事务（保留当前正式值、清除回滚快照）并标记完成。
    pub fn complete_onboarding(&self) -> Result<OnboardingState, String> {
        let _guard = lock(&self.access);
        let mut state = self.ensure_onboarding_state_unlocked()?;
        if let Some(staged) = state.staged.take() {
            sayall_windows::gatt_note(format!(
                "onboarding event=binding action=verified tool={} hotkey_count={}",
                crate::voice_input_tool_name(staged.tool),
                staged
                    .voice_hotkey
                    .as_ref()
                    .map(|chord| chord.keys.len())
                    .unwrap_or(0)
            ));
        }
        state.flow_version = onboarding::CURRENT_FLOW_VERSION;
        state.completed_version = state.flow_version;
        state.allow_skip = false;
        self.write_onboarding_state(&state)?;
        sayall_windows::gatt_note(format!(
            "onboarding event=completed flow_version={}",
            state.flow_version
        ));
        Ok(state)
    }

    /// 跳过重新运行的向导（仅此前完成过当前流程版本的用户）：
    /// 回滚未提交的 staged 绑定并标记完成，保留既有正式设置不变。
    pub fn skip_onboarding(&self) -> Result<OnboardingState, String> {
        let _guard = lock(&self.access);
        let state = self.ensure_onboarding_state_unlocked()?;
        if !state.is_active() || !state.allow_skip {
            sayall_windows::gatt_note(
                "onboarding event=skip phase=completed terminal_result=failed reason=skip_not_allowed"
                    .to_owned(),
            );
            return Err("当前不允许跳过设置向导".to_owned());
        }
        self.restore_onboarding_staged_binding_unlocked("wizard_skip")?;
        let mut state = self.ensure_onboarding_state_unlocked()?;
        state.flow_version = onboarding::CURRENT_FLOW_VERSION;
        state.completed_version = state.flow_version;
        state.allow_skip = false;
        self.write_onboarding_state(&state)?;
        sayall_windows::gatt_note(format!(
            "onboarding event=skipped flow_version={}",
            state.flow_version
        ));
        Ok(state)
    }

    fn write_onboarding_state(&self, state: &OnboardingState) -> Result<(), String> {
        let path = onboarding::state_path(&self.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                log_onboarding_write_failure("create_dir_failed", true);
                format!("创建应用设置目录失败：{error}")
            })?;
        }
        let contents = serde_json::to_vec_pretty(state).map_err(|error| {
            log_onboarding_write_failure("serialize_failed", false);
            format!("序列化向导状态失败：{error}")
        })?;
        fs::write(&path, contents).map_err(|error| {
            log_onboarding_write_failure("file_write_failed", true);
            format!("保存向导状态失败：{error}")
        })
    }

    /// 语音增益（dB，0–24，对齐 Mac `gainDB` 的持久化口径）。
    ///
    /// 越界与非有限值在这里钳制后落盘，并返回实际保存值供界面显示：
    /// 界面滑块与配置文件的取值从此只有一种语义（0 = 原始音量）。
    pub fn save_gain_db(&self, gain_db: f32) -> Result<f32, String> {
        let normalized = normalize_gain_db(gain_db);
        self.update("保存增益设置", move |settings| {
            settings.gain_db = normalized;
        })?;
        Ok(normalized)
    }

    pub fn usage_statistics(&self) -> Result<UsageStatistics, String> {
        self.load().map(|settings| settings.usage_statistics)
    }

    /// 暂存语音绑定（第④步选输入工具）：先落回滚快照，再应用正式值。
    ///
    /// 必须在向导进行中调用；快照只取**第一次**进入事务时的正式值（后续换工具
    /// 不覆盖回滚基线）。持久化顺序：快照先写、正式值后写——中途崩溃也不会
    /// 丢失回滚目标（设计稿 §5.4 / §6）。运行时应用（platform）由命令层负责。
    pub fn stage_onboarding_voice_binding(
        &self,
        tool: VoiceInputTool,
        hotkey: Option<KeyChord>,
    ) -> Result<OnboardingState, String> {
        let _guard = lock(&self.access);
        let mut state = self.ensure_onboarding_state_unlocked()?;
        if !state.is_active() {
            return Err("首次设置向导未在进行中".to_owned());
        }
        let staged = match state.staged.clone() {
            Some(existing) => onboarding::OnboardingStagedBinding {
                tool: Some(tool),
                voice_hotkey: hotkey.clone(),
                revert_tool: existing.revert_tool,
                revert_voice_hotkey: existing.revert_voice_hotkey,
            },
            None => onboarding::OnboardingStagedBinding {
                tool: Some(tool),
                voice_hotkey: hotkey.clone(),
                revert_tool: self.load_unlocked()?.voice_input_tool,
                revert_voice_hotkey: self.load_voice_hold_hotkey_unlocked()?,
            },
        };
        state.staged = Some(staged.clone());
        self.write_onboarding_state(&state)?;
        self.update_unlocked("保存输入工具设置", move |settings| {
            settings.voice_input_tool = Some(tool);
        })?;
        self.save_voice_hold_hotkey_unlocked(hotkey)?;
        sayall_windows::gatt_note(format!(
            "onboarding event=binding action=staged tool={} hotkey_count={} revert_tool={} revert_hotkey_count={}",
            crate::voice_input_tool_name(Some(tool)),
            staged
                .voice_hotkey
                .as_ref()
                .map(|chord| chord.keys.len())
                .unwrap_or(0),
            crate::voice_input_tool_name(staged.revert_tool),
            staged
                .revert_voice_hotkey
                .as_ref()
                .map(|chord| chord.keys.len())
                .unwrap_or(0)
        ));
        Ok(state)
    }

    /// 回滚并清除 staged 事务（启动恢复 / 重跑向导用）。返回是否处理了事务。
    ///
    /// 写序：先把回滚值写回正式配置，成功后才清除快照——中途失败时快照保留，
    /// 下次启动重试（幂等）。已完成状态下残留快照只清除、不动正式配置。
    pub fn restore_onboarding_staged_binding(&self, reason: &str) -> Result<bool, String> {
        let _guard = lock(&self.access);
        self.restore_onboarding_staged_binding_unlocked(reason)
    }

    fn restore_onboarding_staged_binding_unlocked(&self, reason: &str) -> Result<bool, String> {
        let mut state = self.ensure_onboarding_state_unlocked()?;
        let Some(staged) = state.staged.clone() else {
            return Ok(false);
        };
        if state.is_active() {
            self.update_unlocked("恢复输入工具设置", move |settings| {
                settings.voice_input_tool = staged.revert_tool;
            })?;
            self.save_voice_hold_hotkey_unlocked(staged.revert_voice_hotkey.clone())?;
            sayall_windows::gatt_note(format!(
                "onboarding event=binding action=restored reason={reason} tool={} hotkey_count={}",
                crate::voice_input_tool_name(staged.revert_tool),
                staged
                    .revert_voice_hotkey
                    .as_ref()
                    .map(|chord| chord.keys.len())
                    .unwrap_or(0)
            ));
        } else {
            // 异常组合（已完成却留有未提交快照）：只清快照，不动正式配置。
            sayall_windows::gatt_note(format!(
                "onboarding event=binding action=cleared reason={reason}_state_inconsistent"
            ));
        }
        state.staged = None;
        self.write_onboarding_state(&state)?;
        Ok(true)
    }

    pub fn load_button_mappings(&self) -> Result<ButtonMappings, String> {
        self.load_button_mappings_from_path(self.button_mappings_path())
    }

    fn load_button_mappings_from_path(&self, path: PathBuf) -> Result<ButtonMappings, String> {
        let _guard = lock(&self.access);
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(ButtonMappings::default())
            }
            Err(error) => return Err(format!("读取按键映射失败：{error}")),
        };
        // 文件由更高版本写入：现在可以前向兼容读取（未知动作/字段原样保留），
        // 但仍先留一份按结构版本命名的旁证，避免未来出现无法解析的扩展时
        // 用户在本版本保存后丢掉更高版本的数据（2026-10-05 评审发现 3；
        // 2026-11-11 用户反馈后改为可读不拒载）。
        if let Some(version) = button_mappings_schema_version(&contents) {
            if version > u64::from(BUTTON_MAPPINGS_SCHEMA_VERSION) {
                match ensure_versioned_button_mappings_backup(&path, version) {
                    Ok(backup) => sayall_windows::gatt_note(format!(
                        "button_mappings schema_version={version} supported_max={BUTTON_MAPPINGS_SCHEMA_VERSION} action=backup result=passed backup_file={}",
                        backup
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("unknown")
                    )),
                    Err(error) => {
                        // 不阻断加载：保存路径会再次尝试备份，失败则拒绝覆盖。
                        // 不记录 error 正文（可能包含用户目录路径）。
                        let _ = error;
                        sayall_windows::gatt_note(format!(
                            "button_mappings schema_version={version} supported_max={BUTTON_MAPPINGS_SCHEMA_VERSION} action=backup result=failed reason=backup_failed"
                        ));
                    }
                }
            }
        }
        // 逐条容错：单个按键/动作/档案损坏只保留（或丢弃）它自己，
        // 不再让整份配置拒载（2026-12-04 用户反馈：一处问题导致整体丢失）。
        let (mappings, repairs) = serde_json::from_str::<ButtonMappings>(&contents)
            .map_err(|error| format!("解析按键映射失败：{error}"))?
            // 旧文件（结构版本 < 1）按旧版自动连发行为迁移为显式开关，
            // 再宽容修复单格残值，最后统一校验并盖章为当前版本。
            .migrate_legacy_hold_repeat()
            .migrate_preset_focus_profiles()
            .migrate_per_button_replace()
            .repaired_for_load();
        log_button_mapping_repairs(&repairs);
        mappings
            .normalized()
            .map_err(|error| format!("按键映射无效：{error}"))
    }

    /// 普通保存：若磁盘上的现有文件确实无法读取（损坏、非 UTF-8 或当前
    /// 字段校验失败），拒绝覆盖并保留时间戳备份。更高结构版本不再属于
    /// 此列——它走前向兼容读取，保存时保留未知内容与版本号
    /// （2026-11-11 用户反馈）。
    pub fn save_button_mappings(&self, mappings: ButtonMappings) -> Result<ButtonMappings, String> {
        self.save_button_mappings_at(self.button_mappings_path(), mappings, false)
    }

    /// 显式「恢复默认 / 导入配置」保存：允许替换读不出的现有文件，
    /// 但覆盖前同样必须留下时间戳备份。
    pub fn replace_button_mappings(
        &self,
        mappings: ButtonMappings,
    ) -> Result<ButtonMappings, String> {
        self.save_button_mappings_at(self.button_mappings_path(), mappings, true)
    }

    fn save_button_mappings_at(
        &self,
        path: PathBuf,
        mappings: ButtonMappings,
        allow_replace_unreadable: bool,
    ) -> Result<ButtonMappings, String> {
        let _guard = lock(&self.access);
        let mut mappings = mappings
            .normalized()
            .map_err(|error| format!("按键映射无效：{error}"))?;
        let mut existing_version = None;
        let mut existing_mappings = None;
        // 更高结构版本必须在写入前确认版本旁证存在。加载时的备份一次
        // 可能因权限/磁盘失败而没写成；不能依赖那一次结果（2026-11-11 评审）。
        if let Ok(contents) = fs::read(&path) {
            if let Ok(text) = std::str::from_utf8(&contents) {
                if let Ok(parsed) = serde_json::from_str::<ButtonMappings>(text) {
                    existing_mappings = Some(parsed);
                }
                if let Some(version) = button_mappings_schema_version(text) {
                    existing_version = Some(version);
                    if version > u64::from(BUTTON_MAPPINGS_SCHEMA_VERSION) {
                        match ensure_versioned_button_mappings_backup(&path, version) {
                            Ok(backup) => sayall_windows::gatt_note(format!(
                                "button_mappings schema_version={version} supported_max={BUTTON_MAPPINGS_SCHEMA_VERSION} action=backup result=passed backup_file={} phase=before_save",
                                backup
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .unwrap_or("unknown")
                            )),
                            Err(_) => {
                                sayall_windows::gatt_note(format!(
                                    "button_mappings schema_version={version} supported_max={BUTTON_MAPPINGS_SCHEMA_VERSION} action=backup result=failed reason=backup_failed phase=before_save"
                                ));
                                return Err(
                                    "无法保留更高版本按键映射的备份，已停止保存以免覆盖。请检查磁盘空间或权限后重试。"
                                        .to_owned(),
                                );
                            }
                        }
                    }
                }
            }
        }
        // 普通保存绝不把磁盘上的更高结构版本降级；显式「恢复默认/导入」
        // 仍按用户选择写入（例如 reset 写当前版本）。
        if !allow_replace_unreadable {
            if let Some(version) = existing_version {
                if version > u64::from(mappings.schema_version) {
                    mappings.schema_version = version.min(u64::from(u32::MAX)) as u32;
                }
            }
            // 普通保存不信任调用方完整携带未知字段：把磁盘上已有的
            // 前向兼容数据合并回来，避免 IPC/未来调用方漏字段时丢配置。
            if let Some(existing) = existing_mappings.as_ref() {
                merge_forward_compatible_extras(&mut mappings, existing);
            }
        }
        if let ExistingButtonMappings::Unreadable { reason } =
            inspect_existing_button_mappings(&path)?
        {
            let backup = backup_unreadable_button_mappings(&path)?;
            let backup_name = backup
                .as_deref()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                .unwrap_or("none");
            sayall_windows::gatt_note(format!(
                "shortcut_settings feature=button_mapping action=preserve_unreadable phase=completed result=backed_up error_domain=settings error_code=unreadable_existing_file reason={reason} backup_file={backup_name} replace_allowed={allow_replace_unreadable}"
            ));
            if !allow_replace_unreadable {
                return Err(match backup {
                    Some(_) => unreadable_button_mappings_message(backup_name),
                    None => {
                        "读取现有按键映射失败，已停止保存以免覆盖。请重试或升级无线麦。".to_owned()
                    }
                });
            }
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(&mappings)
            .map_err(|error| format!("序列化按键映射失败：{error}"))?;
        write_button_mappings_atomically(&path, &contents)?;
        Ok(mappings)
    }

    /// 导出个性化配置（Mac 公共核心 + `buttonMappings` + `windows` 扩展）。
    pub fn export_personalized_configuration(
        &self,
        path: &Path,
    ) -> Result<crate::personalized_configuration::ExportOutcome, String> {
        self.export_personalized_configuration_for_device(path, None)
    }
    pub fn export_personalized_configuration_for_device(
        &self,
        path: &Path,
        device_id: Option<&str>,
    ) -> Result<crate::personalized_configuration::ExportOutcome, String> {
        let settings = self.load()?;
        let mappings = match device_id {
            Some(device_id) => self.load_device_button_mappings(device_id)?,
            None => self.load_button_mappings()?,
        };
        let mut device_mappings = self.load_remote_button_mappings()?;
        if let Some(token) = device_id.and_then(sayall_windows::remote_address_token) {
            device_mappings.insert(token, mappings.clone());
        }
        let outcome = crate::personalized_configuration::build_export_with_devices(
            &settings,
            &mappings,
            &device_mappings,
        );
        let contents = serde_json::to_vec_pretty(&outcome.file)
            .map_err(|error| format!("序列化个性化配置失败：{error}"))?;
        fs::write(path, contents).map_err(|error| format!("写入个性化配置失败：{error}"))?;
        Ok(outcome)
    }

    pub fn import_personalized_configuration(
        &self,
        path: &Path,
    ) -> Result<PersonalizedImportResult, String> {
        self.import_personalized_configuration_for_device(path, None, true)
    }

    pub fn import_personalized_configuration_for_device(
        &self,
        path: &Path,
        device_id: Option<&str>,
        sync_legacy: bool,
    ) -> Result<PersonalizedImportResult, String> {
        let metadata =
            fs::metadata(path).map_err(|error| format!("读取个性化配置失败：{error}"))?;
        if metadata.len() > crate::personalized_configuration::MAX_IMPORT_BYTES {
            return Ok(PersonalizedImportResult::InvalidFile);
        }
        let contents = fs::read(path).map_err(|error| format!("读取个性化配置失败：{error}"))?;
        let parsed = match crate::personalized_configuration::parse_import(&contents) {
            Ok(parsed) => parsed,
            Err(PersonalizedConfigurationError::UnsupportedVersion) => {
                return Ok(PersonalizedImportResult::UnsupportedVersion)
            }
            Err(PersonalizedConfigurationError::InvalidFile) => {
                return Ok(PersonalizedImportResult::InvalidFile)
            }
        };
        let crate::personalized_configuration::ParsedPersonalizedConfiguration {
            adoption,
            notices,
            mappings: imported_mappings,
            device_mappings: imported_device_mappings,
        } = parsed;

        // 完整解析并宽容修复通过后才触碰应用配置，实现失败不改变现状。
        // 旧导出（无显式开关）走与本地加载相同的迁移；Mac 核心转换结果同样
        // 过一遍逐条修复，单个坏槽位只影响它自己。导入是用户显式覆盖，
        // 允许替换读不出的现有文件，但覆盖前同样留时间戳备份。
        // 「自定义按键」开关与这台电脑的系统授权绑定，不随配置文件迁移：
        // 导入只搬动作与档案，避免在未授权/另一台电脑上悄悄清键。
        let mappings = match imported_mappings {
            ImportedMappings::Legacy(mappings) => {
                let (mappings, repairs) = mappings
                    .migrate_legacy_hold_repeat()
                    .migrate_preset_focus_profiles()
                    .migrate_per_button_replace()
                    .repaired_for_load();
                log_button_mapping_repairs(&repairs);
                mappings
            }
            ImportedMappings::Converted(mappings) => {
                let (mappings, repairs) = mappings.repaired_for_load();
                if repairs.total() > 0 {
                    sayall_windows::gatt_note(format!(
                        "personalized_configuration action=import phase=convert result=repaired count={}",
                        repairs.total()
                    ));
                }
                mappings
            }
        };
        let mut mappings = mappings;
        mappings.replace.clear();
        let mappings = match mappings.normalized() {
            Ok(mappings) => mappings,
            Err(_) => return Ok(PersonalizedImportResult::InvalidFile),
        };
        // 多遥控器：逐设备映射（`deviceButtonMappings`）按单条宽容修复；坏条目跳过，
        // 不影响主映射与其他设备的恢复。
        let mut imported_devices = BTreeMap::new();
        let mut skipped_devices = 0u32;
        for (token, raw) in imported_device_mappings {
            let (mut device_mapping, repairs) = raw
                .migrate_legacy_hold_repeat()
                .migrate_preset_focus_profiles()
                .migrate_per_button_replace()
                .repaired_for_load();
            log_button_mapping_repairs(&repairs);
            device_mapping.replace.clear();
            match device_mapping.normalized() {
                Ok(normalized) => {
                    imported_devices.insert(token, normalized);
                }
                Err(_) => skipped_devices = skipped_devices.saturating_add(1),
            }
        }
        if skipped_devices > 0 {
            sayall_windows::gatt_note(format!(
                "personalized_configuration action=import device_mappings skipped={skipped_devices}"
            ));
        }

        // 旧版文件没有按设备映射：沿用原行为作用于当前活动设备（无活动设备时写全局）；
        // 新版文件恢复全部按设备映射，并对当前活动设备优先取对应条目，缺失时回落顶层映射。
        let active_token = device_id.and_then(sayall_windows::remote_address_token);
        let mut mappings = mappings;
        if let Some(token) = active_token.as_deref() {
            if let Some(active_mapping) = imported_devices.get(token) {
                mappings = active_mapping.clone();
            } else {
                imported_devices.insert(token.to_owned(), mappings.clone());
            }
        }

        let previous_remote_file = self.load_remote_button_mappings_file().ok();
        let previous_global = self.load_button_mappings().unwrap_or_default();
        let update_legacy = active_token.is_none() || sync_legacy;
        let apply_result: Result<(), String> = (|| {
            if !imported_devices.is_empty() {
                self.merge_remote_button_mappings(&imported_devices)?;
            }
            if update_legacy {
                self.replace_button_mappings(mappings.clone())?;
            }
            Ok(())
        })();
        if let Err(error) = apply_result {
            if let Some(snapshot) = previous_remote_file.as_ref() {
                let _ = self.restore_remote_button_mappings_file(snapshot);
            }
            if update_legacy {
                let _ = self.replace_button_mappings(previous_global.clone());
            }
            return Err(error);
        }

        let adoption_for_update = adoption.clone();
        let update_result = self.update("导入个性化配置", move |settings| {
            let adoption = adoption_for_update;
            if let Some(gain) = adoption.gain_db {
                settings.gain_db = gain;
            }
            if let Some(language) = adoption.application_language {
                settings.application_language = language;
            }
            if let Some(value) = adoption.open_window_at_launch {
                settings.open_window_at_launch = value;
            }
            if let Some(value) = adoption.check_prerelease_updates {
                settings.check_prerelease_updates = value;
            }
            if let Some((id, name)) = adoption.audio_endpoint {
                settings.audio_endpoint_id = Some(id);
                settings.audio_endpoint_name = Some(name);
            }
            if let Some(value) = adoption.theme_preference {
                settings.theme_preference = value;
            }
            if let Some(value) = adoption.app_icon {
                settings.app_icon = value;
            }
            if let Some(value) = adoption.voice_input_tool {
                settings.voice_input_tool = Some(value);
            }
            if adoption.auto_switch_input_method_enabled.is_some()
                || adoption.auto_switch_input_method_restore.is_some()
                || adoption.auto_switch_input_method_target.is_some()
            {
                settings.auto_switch_input_method_enabled =
                    adoption.auto_switch_input_method_enabled.unwrap_or(true);
                settings.auto_switch_input_method_target = adoption.auto_switch_input_method_target;
                settings.auto_switch_input_method_restore =
                    adoption.auto_switch_input_method_restore.unwrap_or(true);
            }
            if let Some(value) = adoption.lock_mapping_selection {
                settings.lock_mapping_selection = value;
            }
            if let Some(value) = adoption.local_transcript_history_enabled {
                settings.local_transcript_history_enabled = value;
            }
            if let Some(value) = adoption.local_original_audio_recording_enabled {
                settings.local_original_audio_recording_enabled = value;
            }
            if let Some(allowed) = adoption.local_transcript_allowed_applications {
                settings.local_transcript_allowed_applications =
                    sanitize_allowed_transcript_applications(allowed);
            }
            if !settings.local_transcript_history_enabled {
                settings.local_original_audio_recording_enabled = false;
            }
        });
        if let Err(error) = update_result {
            // 失败不改变现状：恢复导入前的按设备文件与全局映射。
            if let Some(snapshot) = previous_remote_file.as_ref() {
                let _ = self.restore_remote_button_mappings_file(snapshot);
            }
            if update_legacy {
                let _ = self.replace_button_mappings(previous_global);
            }
            return Err(error);
        }

        // 登录自启动同时涉及系统启动项与设置：沿用 set_launch_at_login 的顺序
        // （先系统后设置，失败互相回滚），失败只记日志、不否定其余已导入内容。
        if let Some(enabled) = adoption.launch_at_login {
            let previous = crate::startup::is_enabled().unwrap_or(false);
            match crate::startup::set_enabled(enabled) {
                Ok(()) => {
                    if self.save_launch_at_login(enabled).is_err() {
                        let _ = crate::startup::set_enabled(previous);
                        sayall_windows::gatt_note(
                            "personalized_configuration action=import field=launch_at_login phase=apply terminal_result=failed reason=settings_save_failed retryable=true"
                                .to_owned(),
                        );
                    }
                }
                Err(_) => {
                    sayall_windows::gatt_note(
                        "personalized_configuration action=import field=launch_at_login phase=apply terminal_result=failed reason=startup_update_failed retryable=true"
                            .to_owned(),
                    );
                }
            }
        }

        let settings = self.load()?;
        Ok(PersonalizedImportResult::Imported(
            PersonalizedImportOutcome {
                adoption,
                notices,
                button_mappings: mappings,
                settings,
            },
        ))
    }

    pub fn load_combined_actions(&self) -> Result<MacroLibraryDocument, String> {
        let _guard = lock(&self.access);
        let path = self.combined_actions_path();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(MacroLibraryDocument::default())
            }
            Err(error) => return Err(format!("读取组合动作失败：{error}")),
        };
        // 文件由更高版本写入：拒绝加载并留旁证备份（同 button-mappings 护栏）。
        if let Some(version) = combined_actions_format_version(&contents) {
            if version > u64::from(MACRO_LIBRARY_FORMAT_VERSION) {
                let backup = path.with_extension(format!("json.v{version}.bak"));
                if !backup.exists() {
                    let _ = fs::copy(&path, &backup);
                }
                sayall_windows::gatt_note(format!(
                    "combined_actions format_version={version} supported_max={MACRO_LIBRARY_FORMAT_VERSION} action=backup backup_file={}",
                    backup
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("unknown")
                ));
                return Err(format!(
                    "组合动作由更高版本写入（format_version={version}），请升级应用"
                ));
            }
        }
        let document: MacroLibraryDocument = serde_json::from_str(&contents)
            .map_err(|error| format!("解析组合动作失败：{error}"))?;
        // 盖章当前结构版本：0 是早期版本默认值落盘的结果（2026-10-15 现场），
        // 归一化后既不影响加载，也修好"导出后再导入被判版本不符"。
        let document = document.normalized();
        validate_library(&document).map_err(|issues| {
            format!(
                "组合动作无效：{}",
                issues
                    .iter()
                    .map(|issue| issue.code())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })?;
        Ok(document)
    }

    /// 保存组合动作库：整库校验通过才落盘（失败不改变现状）。
    pub fn save_combined_actions(
        &self,
        document: MacroLibraryDocument,
    ) -> Result<MacroLibraryDocument, String> {
        let _guard = lock(&self.access);
        let document = document.normalized();
        validate_library(&document).map_err(|issues| {
            format!(
                "组合动作无效：{}",
                issues
                    .iter()
                    .map(|issue| issue.code())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })?;
        let path = self.combined_actions_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(&document)
            .map_err(|error| format!("序列化组合动作失败：{error}"))?;
        fs::write(path, contents).map_err(|error| format!("保存组合动作失败：{error}"))?;
        Ok(document)
    }

    pub fn export_combined_actions(
        &self,
        path: &Path,
        document: MacroLibraryDocument,
    ) -> Result<(), String> {
        let document = document.normalized();
        validate_library(&document).map_err(|issues| {
            format!(
                "组合动作无效：{}",
                issues
                    .iter()
                    .map(|issue| issue.code())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })?;
        let contents = serde_json::to_vec_pretty(&document)
            .map_err(|error| format!("序列化组合动作失败：{error}"))?;
        fs::write(path, contents).map_err(|error| format!("写入组合动作文件失败：{error}"))
    }

    /// 导入 = 与现有库合并（同 `macro_id@version` 一致跳过 / 不同报错 / 新增追加），
    /// 完整校验通过才触碰现有配置（对齐 Mac 不可变版本语义）。
    pub fn import_combined_actions(&self, path: &Path) -> Result<MacroLibraryDocument, String> {
        let metadata =
            fs::metadata(path).map_err(|error| format!("读取组合动作文件失败：{error}"))?;
        if metadata.len() > sayall_core::MAX_LIBRARY_BYTES as u64 {
            return Err("组合动作文件过大".to_owned());
        }
        let contents = fs::read(path).map_err(|error| format!("读取组合动作文件失败：{error}"))?;
        let incoming: MacroLibraryDocument = serde_json::from_slice(&contents)
            .map_err(|error| format!("解析组合动作文件失败：{error}"))?;
        // 更高版本拒绝（含未来结构）；0 等旧默认值是历史落盘形态，归一化放行
        // （2026-10-15：本版本早期导出的文件正好是 0，否则导出→导入必被拒）。
        if incoming.format_version > MACRO_LIBRARY_FORMAT_VERSION {
            return Err(format!(
                "不支持的组合动作文件版本：{}",
                incoming.format_version
            ));
        }
        let incoming = incoming.normalized();
        let current = self.load_combined_actions()?;
        let merged = merge_library(&current, incoming).map_err(|issue| issue.code())?;
        self.save_combined_actions(merged)
    }

    /// 导出 macOS 可导入的 `.sayall`（`sayall-transfer 1.0`）。
    ///
    /// 内部 `combined-actions.json` 保持不变；这里只做交换格式转换。
    pub fn export_combined_actions_sayall(
        &self,
        path: &Path,
        document: MacroLibraryDocument,
    ) -> Result<(), String> {
        let document = document.normalized();
        validate_library(&document).map_err(|issues| {
            format!(
                "组合动作无效：{}",
                issues
                    .iter()
                    .map(|issue| issue.code())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })?;
        let text = export_portable_library(&document)
            .map_err(|error| format!("导出组合动作失败：{error}"))?;
        fs::write(path, text).map_err(|error| format!("写入组合动作文件失败：{error}"))
    }

    /// 导入 macOS `.sayall`，转换为内部库并按不可变版本规则合并。
    pub fn import_combined_actions_sayall(
        &self,
        path: &Path,
    ) -> Result<MacroLibraryDocument, String> {
        let metadata =
            fs::metadata(path).map_err(|error| format!("读取组合动作文件失败：{error}"))?;
        if metadata.len() > PORTABLE_MAX_BYTES as u64 {
            return Err("组合动作文件过大".to_owned());
        }
        let contents = fs::read(path).map_err(|error| format!("读取组合动作文件失败：{error}"))?;
        let incoming = import_portable_library(&contents)
            .map_err(|error| format!("解析组合动作文件失败：{error}"))?;
        let current = self.load_combined_actions()?;
        let merged = merge_library(&current, incoming).map_err(|issue| issue.code())?;
        self.save_combined_actions(merged)
    }

    pub fn load_voice_hold_hotkey(&self) -> Result<Option<KeyChord>, String> {
        let _guard = lock(&self.access);
        self.load_voice_hold_hotkey_unlocked()
    }

    /// v1 默认按住说话快捷键：左 Ctrl + 左 Win（适配语音输入工具的默认语音热键）。
    pub fn default_voice_hold_hotkey() -> Option<KeyChord> {
        Some(KeyChord {
            keys: vec![
                sayall_windows::send_input::KeyCode::LeftControl,
                sayall_windows::send_input::KeyCode::LeftWindows,
            ],
        })
    }

    fn load_voice_hold_hotkey_unlocked(&self) -> Result<Option<KeyChord>, String> {
        let path = self.voice_hold_hotkey_path();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Self::default_voice_hold_hotkey())
            }
            Err(error) => return Err(format!("读取按住说话快捷键失败：{error}")),
        };
        serde_json::from_str::<Option<KeyChord>>(&contents)
            .map_err(|error| format!("解析按住说话快捷键失败：{error}"))
    }

    pub fn save_voice_hold_hotkey(
        &self,
        hotkey: Option<KeyChord>,
    ) -> Result<Option<KeyChord>, String> {
        let _guard = lock(&self.access);
        self.save_voice_hold_hotkey_unlocked(hotkey)
    }

    /// 旧版「修改快捷键」可能保存过单字母等宽松组合；通用保存保持基础校验，
    /// 以免升级后恢复旧配置时被拒绝。新「其他工具」自定义入口走严格校验。
    fn save_voice_hold_hotkey_unlocked(
        &self,
        hotkey: Option<KeyChord>,
    ) -> Result<Option<KeyChord>, String> {
        if let Some(chord) = &hotkey {
            chord
                .clone()
                .validated()
                .map_err(|error| format!("按住说话快捷键无效：{error}"))?;
        }
        let path = self.voice_hold_hotkey_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(&hotkey)
            .map_err(|error| format!("序列化按住说话快捷键失败：{error}"))?;
        fs::write(path, contents).map_err(|error| format!("保存按住说话快捷键失败：{error}"))?;
        Ok(hotkey)
    }

    /// 「其他工具」面板记住的按键（2026-10-01 Andy 反馈：选了「不按键 / 左 Alt」
    /// 之后切去语音输入工具再切回来，会退回默认的右 Alt——因为选中别的工具会改写
    /// 按住说话快捷键，而「其他工具」没有自己的记忆）。
    ///
    /// `None` = 从未选过（保持现状）；`Some(vec![])` = 明确选了「不按键」。
    pub fn load_other_voice_hotkey(&self) -> Result<Option<Vec<KeyCode>>, String> {
        let _guard = lock(&self.access);
        let path = self.other_voice_hotkey_path();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("读取「其他工具」按键记忆失败：{error}")),
        };
        serde_json::from_str::<Option<Vec<KeyCode>>>(&contents)
            .map_err(|error| format!("解析「其他工具」按键记忆失败：{error}"))
    }

    pub fn save_other_voice_hotkey(
        &self,
        keys: Option<Vec<KeyCode>>,
    ) -> Result<Option<Vec<KeyCode>>, String> {
        let _guard = lock(&self.access);
        self.save_other_voice_hotkey_unlocked(keys)
    }

    fn save_other_voice_hotkey_unlocked(
        &self,
        keys: Option<Vec<KeyCode>>,
    ) -> Result<Option<Vec<KeyCode>>, String> {
        if let Some(keys) = &keys {
            if !keys.is_empty() {
                KeyChord { keys: keys.clone() }
                    .validated()
                    .map_err(|error| format!("「其他工具」按键无效：{error}"))?;
            }
        }
        let path = self.other_voice_hotkey_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(&keys)
            .map_err(|error| format!("序列化「其他工具」按键记忆失败：{error}"))?;
        fs::write(path, contents)
            .map_err(|error| format!("保存「其他工具」按键记忆失败：{error}"))?;
        Ok(keys)
    }

    fn load_voice_tool_hotkeys_unlocked(&self) -> Result<VoiceToolHotkeyMemory, String> {
        let path = self.voice_tool_hotkeys_path();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(VoiceToolHotkeyMemory::default())
            }
            Err(error) => return Err(format!("读取语音工具快捷键记忆失败：{error}")),
        };
        serde_json::from_str::<VoiceToolHotkeyMemory>(&contents)
            .map_err(|error| format!("解析语音工具快捷键记忆失败：{error}"))
    }

    fn save_voice_tool_hotkeys_unlocked(
        &self,
        memory: &VoiceToolHotkeyMemory,
    ) -> Result<(), String> {
        let path = self.voice_tool_hotkeys_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(memory)
            .map_err(|error| format!("序列化语音工具快捷键记忆失败：{error}"))?;
        fs::write(path, contents).map_err(|error| format!("保存语音工具快捷键记忆失败：{error}"))
    }

    /// Vokie / Typeless 各自的快捷键记忆：切换工具会改写当前生效快捷键，
    /// 切回来时按各自上次选择恢复，而不是回落默认右 Alt。
    pub fn load_voice_tool_hotkey(
        &self,
        tool: VoiceInputTool,
    ) -> Result<Option<Vec<KeyCode>>, String> {
        let _guard = lock(&self.access);
        let memory = self.load_voice_tool_hotkeys_unlocked()?;
        match tool {
            VoiceInputTool::Vokie => Ok(memory.vokie),
            VoiceInputTool::Typeless => Ok(memory.typeless),
            VoiceInputTool::Other => Err("仅支持 Vokie / Typeless 的快捷键记忆".to_owned()),
        }
    }

    pub fn save_voice_tool_hotkey(
        &self,
        tool: VoiceInputTool,
        keys: Vec<KeyCode>,
    ) -> Result<Vec<KeyCode>, String> {
        let _guard = lock(&self.access);
        if !matches!(tool, VoiceInputTool::Vokie | VoiceInputTool::Typeless) {
            return Err("仅支持 Vokie / Typeless 的快捷键记忆".to_owned());
        }
        if keys.is_empty() {
            return Err("语音快捷键无效：组合不能为空".to_owned());
        }
        let chord = KeyChord { keys: keys.clone() };
        chord
            .validated()
            .map_err(|error| format!("语音快捷键无效：{error}"))?;
        let mut memory = self.load_voice_tool_hotkeys_unlocked()?;
        match tool {
            VoiceInputTool::Vokie => memory.vokie = Some(keys.clone()),
            VoiceInputTool::Typeless => memory.typeless = Some(keys.clone()),
            VoiceInputTool::Other => return Err("仅支持 Vokie / Typeless 的快捷键记忆".to_owned()),
        }
        self.save_voice_tool_hotkeys_unlocked(&memory)?;
        Ok(keys)
    }

    /// 「其他工具」自定义组合键：当前生效值与工具记忆一起保存，任一步失败都保持旧值。
    pub fn save_other_voice_shortcut(
        &self,
        hotkey: Option<KeyChord>,
    ) -> Result<Option<KeyChord>, String> {
        let _guard = lock(&self.access);
        if let Some(chord) = &hotkey {
            chord
                .clone()
                .validated_voice_hotkey()
                .map_err(|error| format!("按住说话快捷键无效：{error}"))?;
        }
        let hold_path = self.voice_hold_hotkey_path();
        let other_path = self.other_voice_hotkey_path();
        let previous_hold = fs::read(&hold_path).ok();
        let previous_other = fs::read(&other_path).ok();
        self.save_voice_hold_hotkey_unlocked(hotkey.clone())?;
        let other_keys = Some(
            hotkey
                .as_ref()
                .map(|chord| chord.keys.clone())
                .unwrap_or_default(),
        );
        if let Err(error) = self.save_other_voice_hotkey_unlocked(other_keys) {
            restore_file_snapshot(&hold_path, previous_hold.as_deref());
            restore_file_snapshot(&other_path, previous_other.as_deref());
            return Err(error);
        }
        Ok(hotkey)
    }

    /// 自定义语音快捷键（常用区域里用户新增的组合）：只保存用户自定义项，
    /// 预设项由界面固定提供。读取时过滤无效/重复项，避免旧文件把界面弄坏。
    pub fn load_voice_custom_shortcuts(&self) -> Result<Vec<KeyChord>, String> {
        let _guard = lock(&self.access);
        let path = self.voice_custom_shortcuts_path();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("读取自定义语音快捷键失败：{error}")),
        };
        let chords = serde_json::from_str::<Vec<KeyChord>>(&contents)
            .map_err(|error| format!("解析自定义语音快捷键失败：{error}"))?;
        Ok(sanitize_voice_custom_shortcuts(chords))
    }

    pub fn save_voice_custom_shortcuts(
        &self,
        shortcuts: Vec<KeyChord>,
    ) -> Result<Vec<KeyChord>, String> {
        let _guard = lock(&self.access);
        if shortcuts.len() > MAX_VOICE_CUSTOM_SHORTCUTS {
            return Err(format!(
                "自定义语音快捷键最多保留 {MAX_VOICE_CUSTOM_SHORTCUTS} 个"
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut normalized = Vec::with_capacity(shortcuts.len());
        for chord in shortcuts {
            chord
                .clone()
                .validated_voice_hotkey()
                .map_err(|error| format!("自定义语音快捷键无效：{error}"))?;
            if seen.insert(voice_shortcut_identity(&chord)) {
                normalized.push(chord);
            }
        }
        let path = self.voice_custom_shortcuts_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        let contents = serde_json::to_vec_pretty(&normalized)
            .map_err(|error| format!("序列化自定义语音快捷键失败：{error}"))?;
        fs::write(path, contents).map_err(|error| format!("保存自定义语音快捷键失败：{error}"))?;
        Ok(normalized)
    }

    fn voice_custom_shortcuts_path(&self) -> PathBuf {
        self.path.with_file_name("voice-custom-shortcuts.json")
    }

    fn button_mappings_path(&self) -> PathBuf {
        self.path.with_file_name("button-mappings.json")
    }

    fn remote_button_mappings_path(&self) -> PathBuf {
        self.path.with_file_name("remote-button-mappings.json")
    }

    fn remote_device_identities_path(&self) -> PathBuf {
        self.path.with_file_name("remote-device-identities.json")
    }

    fn load_remote_device_identities_file(&self) -> Result<RemoteDeviceIdentitiesFile, String> {
        match fs::read_to_string(self.remote_device_identities_path()) {
            Ok(contents) => {
                let contents = contents.strip_prefix('\u{feff}').unwrap_or(&contents);
                serde_json::from_str(contents)
                    .map_err(|error| format!("解析遥控器身份缓存失败：{error}"))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Ok(RemoteDeviceIdentitiesFile::default())
            }
            Err(error) => Err(format!("读取遥控器身份缓存失败：{error}")),
        }
    }

    fn write_remote_device_identities_file(
        &self,
        file: &RemoteDeviceIdentitiesFile,
    ) -> Result<(), String> {
        let contents = serde_json::to_vec_pretty(file)
            .map_err(|error| format!("序列化遥控器身份缓存失败：{error}"))?;
        let path = self.remote_device_identities_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建遥控器身份缓存目录失败：{error}"))?;
        }
        write_bytes_atomically(&path, &contents, "保存遥控器身份缓存失败")
    }

    /// 启动恢复用：读取记住的遥控器型号/系统名（损坏文件按空处理，不阻断启动）。
    pub fn load_remote_device_identities(&self) -> BTreeMap<String, RemoteDeviceIdentity> {
        let _guard = lock(&self.remote_access);
        let Ok(file) = self.load_remote_device_identities_file() else {
            return BTreeMap::new();
        };
        file.devices
            .into_iter()
            .filter_map(|(token, identity)| {
                identity
                    .normalized()
                    .map(|identity| (token.trim().to_ascii_lowercase(), identity))
            })
            .filter(|(token, _)| !token.is_empty())
            .collect()
    }

    /// 记录一台遥控器的型号/系统名；内容未变时不写盘。
    pub fn remember_remote_device_identity(
        &self,
        device_id: &str,
        identity: RemoteDeviceIdentity,
    ) -> Result<bool, String> {
        let Some(token) = sayall_windows::remote_address_token(device_id) else {
            return Ok(false);
        };
        let Some(identity) = identity.normalized() else {
            return Ok(false);
        };
        let _guard = lock(&self.remote_access);
        let mut file = self.load_remote_device_identities_file()?;
        if file.devices.get(&token) == Some(&identity) {
            return Ok(false);
        }
        file.version = 1;
        file.devices.insert(token, identity);
        self.write_remote_device_identities_file(&file)?;
        Ok(true)
    }

    fn load_remote_button_mappings_file(&self) -> Result<RemoteButtonMappingsFile, String> {
        match fs::read_to_string(self.remote_button_mappings_path()) {
            Ok(contents) => {
                let contents = contents.strip_prefix('\u{feff}').unwrap_or(&contents);
                serde_json::from_str(contents)
                    .map_err(|error| format!("解析按设备按键映射失败：{error}"))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Ok(RemoteButtonMappingsFile::default())
            }
            Err(error) => Err(format!("读取按设备按键映射失败：{error}")),
        }
    }

    /// 导入多遥控器映射：按设备 token 合并进 `remote-button-mappings.json`，
    /// 不删除本机其他设备的已有映射。
    fn merge_remote_button_mappings(
        &self,
        imported: &BTreeMap<String, ButtonMappings>,
    ) -> Result<(), String> {
        let _guard = lock(&self.remote_access);
        let mut file = self.load_remote_button_mappings_file()?;
        file.version = 1;
        for (token, mappings) in imported {
            file.devices.insert(token.clone(), mappings.clone());
        }
        self.write_remote_button_mappings_file(&file)
    }

    fn restore_remote_button_mappings_file(
        &self,
        snapshot: &RemoteButtonMappingsFile,
    ) -> Result<(), String> {
        let _guard = lock(&self.remote_access);
        self.write_remote_button_mappings_file(snapshot)
    }

    fn write_remote_button_mappings_file(
        &self,
        file: &RemoteButtonMappingsFile,
    ) -> Result<(), String> {
        let contents = serde_json::to_vec_pretty(file)
            .map_err(|error| format!("序列化按设备按键映射失败：{error}"))?;
        let path = self.remote_button_mappings_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建按设备按键映射目录失败：{error}"))?;
        }
        write_bytes_atomically(&path, &contents, "保存按设备按键映射失败")
    }

    /// 多遥控器（2026-12-24）：按设备的按键映射全集（键 = BLE 地址 token）。
    pub fn load_remote_button_mappings(&self) -> Result<BTreeMap<String, ButtonMappings>, String> {
        let _guard = lock(&self.remote_access);
        let file = self.load_remote_button_mappings_file()?;
        Ok(file
            .devices
            .into_iter()
            .filter_map(|(device, mappings)| {
                mappings
                    .normalized()
                    .ok()
                    .map(|normalized| (device, normalized))
            })
            .collect())
    }

    /// 多遥控器（对齐 Mac「首支遥控器沿用现有配置、新遥控器从默认映射开始」）：
    /// 确保该设备在按设备映射表里有一条记录。
    pub fn ensure_remote_mapping_for_device(&self, device_id: &str) -> Result<(), String> {
        let Some(token) = sayall_windows::remote_address_token(device_id) else {
            return Ok(());
        };
        let _guard = lock(&self.remote_access);
        let mut file = self.load_remote_button_mappings_file()?;
        if file.devices.contains_key(&token) {
            return Ok(());
        }
        let mapping = if file.devices.is_empty() {
            self.load_button_mappings()?
        } else {
            ButtonMappings::default()
        };
        file.version = 1;
        file.devices.insert(token, mapping);
        self.write_remote_button_mappings_file(&file)
    }

    /// 保存当前设备的按键映射。
    ///
    /// `sync_legacy=true`（旧版单遥控器/非 Chromecast 设备）同时写入全局
    /// legacy 文件：保持升级后可降级回旧版、旧版读取路径与引擎无设备通道
    /// 都拿到最新配置；`sync_legacy=false`（Chromecast 等）只写自己的条目，
    /// 不污染全局 legacy 文件。
    pub fn save_device_button_mappings(
        &self,
        device_id: &str,
        mappings: ButtonMappings,
        sync_legacy: bool,
    ) -> Result<ButtonMappings, String> {
        let _guard = lock(&self.remote_access);
        if sync_legacy {
            let saved = self.save_button_mappings(mappings)?;
            self.write_device_mapping_entry(device_id, &saved)?;
            return Ok(saved);
        }
        let normalized = mappings
            .normalized()
            .map_err(|error| format!("按键映射无效：{error}"))?;
        self.write_device_mapping_entry(device_id, &normalized)?;
        Ok(normalized)
    }

    /// 恢复默认（显式覆盖）：`sync_legacy` 语义同上。
    pub fn replace_device_button_mappings(
        &self,
        device_id: &str,
        mappings: ButtonMappings,
        sync_legacy: bool,
    ) -> Result<ButtonMappings, String> {
        let _guard = lock(&self.remote_access);
        if sync_legacy {
            let saved = self.replace_button_mappings(mappings)?;
            self.write_device_mapping_entry(device_id, &saved)?;
            return Ok(saved);
        }
        let normalized = mappings
            .normalized()
            .map_err(|error| format!("按键映射无效：{error}"))?;
        self.write_device_mapping_entry(device_id, &normalized)?;
        Ok(normalized)
    }

    fn write_device_mapping_entry(
        &self,
        device_id: &str,
        mappings: &ButtonMappings,
    ) -> Result<(), String> {
        let Some(token) = sayall_windows::remote_address_token(device_id) else {
            return Ok(());
        };
        let mut file = self.load_remote_button_mappings_file()?;
        file.version = 1;
        file.devices.insert(token, mappings.clone());
        self.write_remote_button_mappings_file(&file)
    }

    /// 读取某台遥控器的独立映射；没有建档时回落全局映射（与引擎通道口径一致）。
    pub fn load_device_button_mappings(&self, device_id: &str) -> Result<ButtonMappings, String> {
        let _guard = lock(&self.remote_access);
        if let Some(token) = sayall_windows::remote_address_token(device_id) {
            let file = self.load_remote_button_mappings_file()?;
            if let Some(mappings) = file.devices.get(&token) {
                return mappings
                    .clone()
                    .normalized()
                    .map_err(|error| format!("按键映射无效：{error}"));
            }
        }
        self.load_button_mappings()
    }

    /// 按 BLE 地址 token 直接写某台遥控器的映射（组合动作引用清理等内部联动）。
    pub fn save_remote_mapping_by_token(
        &self,
        token: &str,
        mappings: ButtonMappings,
    ) -> Result<ButtonMappings, String> {
        let _guard = lock(&self.remote_access);
        let normalized = mappings
            .normalized()
            .map_err(|error| format!("按键映射无效：{error}"))?;
        let mut file = self.load_remote_button_mappings_file()?;
        file.version = 1;
        file.devices.insert(token.to_owned(), normalized.clone());
        self.write_remote_button_mappings_file(&file)?;
        Ok(normalized)
    }

    fn combined_actions_path(&self) -> PathBuf {
        self.path.with_file_name("combined-actions.json")
    }

    /// 本机脚本授权文件：与组合动作库同目录独立保存，绝不进入宏定义或导出。
    pub fn script_authorization_path(&self) -> PathBuf {
        self.path.with_file_name("script-authorization.json")
    }

    fn voice_hold_hotkey_path(&self) -> PathBuf {
        self.path.with_file_name("voice-hold-hotkey.json")
    }

    fn other_voice_hotkey_path(&self) -> PathBuf {
        self.path.with_file_name("other-voice-hotkey.json")
    }

    fn voice_tool_hotkeys_path(&self) -> PathBuf {
        self.path.with_file_name("voice-tool-hotkeys.json")
    }

    fn update(&self, operation: &str, update: impl FnOnce(&mut AppSettings)) -> Result<(), String> {
        let _guard = lock(&self.access);
        self.update_unlocked(operation, update)
    }

    fn update_unlocked(
        &self,
        operation: &str,
        update: impl FnOnce(&mut AppSettings),
    ) -> Result<(), String> {
        let mut settings = match self.load_unlocked() {
            Ok(settings) => settings,
            Err(_) => self.recover_unreadable_for_update()?,
        };
        settings.schema_version = AppSettings::default().schema_version;
        update(&mut settings);
        let contents = serialize_settings(&settings)?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("创建应用设置目录失败：{error}"))?;
        }
        write_bytes_atomically(&self.path, &contents, &format!("{operation}失败"))
    }

    /// 读不出的设置文件不能永久阻断保存（2026-12-21 现场：`settings.json` 无法解析，
    /// 启动回退默认值但所有保存都失败，向导连接遥控器在保存设备选择时 2ms 内失败）。
    /// 覆盖前按时间戳保留原始字节；备份失败则拒绝覆盖，宁可不保存也不丢数据。
    fn recover_unreadable_for_update(&self) -> Result<AppSettings, String> {
        let contents = match fs::read(&self.path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(AppSettings::default()),
            Err(error) => return Err(format!("读取应用设置失败：{error}")),
        };
        // 空白文件没有可丢的内容，直接按默认值保存。
        if contents.iter().all(u8::is_ascii_whitespace) {
            return Ok(AppSettings::default());
        }
        // 首次读取失败属瞬时错误时内容其实有效：沿用原设置，不备份也不重置。
        if let Ok(text) = std::str::from_utf8(&contents) {
            let text = text.strip_prefix('\u{feff}').unwrap_or(text);
            if let Ok(settings) = parse_settings(text) {
                return Ok(settings);
            }
        }
        let backup = backup_unreadable_file(&self.path, "应用设置")?;
        let backup_name = backup
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("none");
        sayall_windows::gatt_note(format!(
            "settings feature=application action=recover_unreadable phase=completed terminal_result=passed error_domain=settings error_code=unreadable_existing_file reason=defaults_applied backup_file={backup_name}"
        ));
        Ok(AppSettings::default())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

const MAX_VOICE_CUSTOM_SHORTCUTS: usize = 16;

fn voice_shortcut_identity(chord: &KeyChord) -> Vec<KeyCode> {
    let mut keys = chord.keys.clone();
    keys.sort();
    keys
}

fn sanitize_voice_custom_shortcuts(chords: Vec<KeyChord>) -> Vec<KeyChord> {
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    for chord in chords {
        if result.len() >= MAX_VOICE_CUSTOM_SHORTCUTS {
            break;
        }
        if chord.clone().validated_voice_hotkey().is_err() {
            continue;
        }
        if seen.insert(voice_shortcut_identity(&chord)) {
            result.push(chord);
        }
    }
    result
}

fn restore_file_snapshot(path: &Path, snapshot: Option<&[u8]>) {
    let restored = match snapshot {
        Some(bytes) => fs::write(path, bytes),
        None => match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        },
    };
    let _ = restored;
}

fn log_onboarding_write_failure(reason: &str, retryable: bool) {
    sayall_windows::gatt_note(format!(
        "onboarding event=state_write phase=completed terminal_result=failed error_domain=settings error_code=write_failed reason={reason} retryable={retryable}"
    ));
}

/// 按键映射加载期宽容处理的计数日志（只在确有修复时落一行）。
fn log_button_mapping_repairs(repairs: &sayall_windows::send_input::MappingLoadRepairs) {
    if repairs.total() == 0 {
        return;
    }
    sayall_windows::gatt_note(format!(
        "shortcut_settings feature=button_mapping action=lenient_load phase=completed terminal_result=passed \
         invalid_actions={} clamped_mouse_amounts={} cleared_hold_repeat={} cleared_directional_hold={} dropped_applications={}",
        repairs.invalid_actions,
        repairs.clamped_mouse_amounts,
        repairs.cleared_hold_repeat,
        repairs.cleared_directional_hold,
        repairs.dropped_applications
    ));
}

fn parse_settings(contents: &str) -> Result<AppSettings, String> {
    serde_json::from_str(contents)
        .map(AppSettings::normalized)
        .map_err(|error| format!("解析应用设置失败：{error}"))
}

fn serialize_settings(settings: &AppSettings) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(settings).map_err(|error| format!("序列化应用设置失败：{error}"))
}

/// 磁盘上现有按键映射文件对当前版本是否可读。
enum ExistingButtonMappings {
    Missing,
    Readable,
    Unreadable { reason: &'static str },
}

/// 把磁盘上已有的前向兼容数据合并进本次保存的映射。
///
/// 只补调用方缺失的未知字段；动作已被用户替换时不复制旧动作的 extras，
/// 避免旧字段粘到新动作上。
fn merge_forward_compatible_extras(target: &mut ButtonMappings, existing: &ButtonMappings) {
    for (key, value) in &existing.extra {
        target
            .extra
            .entry(key.clone())
            .or_insert_with(|| value.clone());
    }
    // 未知按键（更高版本新增）无法在界面编辑，也不该因为一次经界面的
    // 保存往返而丢失：磁盘上有、本次调用方没带上的条目补回来。
    for (key, value) in &existing.unparsed_actions {
        target
            .unparsed_actions
            .entry(key.clone())
            .or_insert_with(|| value.clone());
    }
    for (button, existing_actions) in &existing.actions {
        let Some(target_actions) = target.actions.get_mut(button) else {
            // 按键已从配置中删除：不要复活它。
            continue;
        };
        for (key, value) in &existing_actions.extra {
            target_actions
                .extra
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
        for (trigger, existing_action) in [
            (ButtonTrigger::Single, &existing_actions.single),
            (ButtonTrigger::Double, &existing_actions.double),
            (ButtonTrigger::Long, &existing_actions.long),
        ] {
            if target_actions.trigger(trigger) != existing_action {
                continue;
            }
            let Some(extras) = existing_actions.action_extras.get(&trigger) else {
                continue;
            };
            let target_extras = target_actions.action_extras.entry(trigger).or_default();
            for (key, value) in extras {
                target_extras
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
    }
}

/// 确保 `button-mappings.json.vN.bak` 与当前文件内容一致。
///
/// 用原子写入而不是 `fs::copy` + `exists()`：后者在复制中途崩溃或权限失败时
/// 会留下不完整备份，且之后永远不会修复（2026-11-11 评审）。
fn ensure_versioned_button_mappings_backup(path: &Path, version: u64) -> Result<PathBuf, String> {
    let contents = fs::read(path).map_err(|error| format!("读取按键映射失败：{error}"))?;
    let backup = path.with_extension(format!("json.v{version}.bak"));
    if fs::read(&backup)
        .map(|existing| existing == contents)
        .unwrap_or(false)
    {
        return Ok(backup);
    }
    write_bytes_atomically(&backup, &contents, "保留更高版本按键映射备份失败")?;
    Ok(backup)
}

/// 保存前检查现有文件：确实读不出（损坏、非 UTF-8、校验失败）时返回
/// `Unreadable`，调用方据此拒绝普通覆盖。更高结构版本现在可以前向兼容
/// 读取，不再属于不可读；空文件视为缺失（没有内容可丢）。
fn inspect_existing_button_mappings(path: &Path) -> Result<ExistingButtonMappings, String> {
    let contents = match fs::read(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(ExistingButtonMappings::Missing)
        }
        Err(error) => return Err(format!("读取现有按键映射失败，已停止保存以免覆盖：{error}")),
    };
    if contents.iter().all(u8::is_ascii_whitespace) {
        return Ok(ExistingButtonMappings::Missing);
    }
    let Ok(text) = std::str::from_utf8(&contents) else {
        return Ok(ExistingButtonMappings::Unreadable {
            reason: "invalid_utf8",
        });
    };
    // 更高结构版本现在可以前向兼容读取（未知动作/字段原样保留），
    // 不再算“读不出”；只有 JSON 损坏或当前字段校验失败才阻止覆盖。
    let mappings = match serde_json::from_str::<ButtonMappings>(text) {
        Ok(mappings) => mappings,
        Err(_) => {
            return Ok(ExistingButtonMappings::Unreadable {
                reason: "parse_failed",
            })
        }
    };
    // 与加载路径同一口径：单格残值可修复的文件算「可读」，
    // 普通保存不得因为一个坏槽位被拒绝（修复结果会随本次保存写回）。
    match mappings
        .migrate_legacy_hold_repeat()
        .migrate_preset_focus_profiles()
        .repaired_for_load()
        .0
        .normalized()
    {
        Ok(_) => Ok(ExistingButtonMappings::Readable),
        Err(_) => Ok(ExistingButtonMappings::Unreadable {
            reason: "validation_failed",
        }),
    }
}

/// 覆盖读不出的现有文件前，必须留下一份时间戳旁证。相同内容只保留一份
/// （避免用户在保存失败后反复操作时无限堆积备份）。源文件在检查后消失
/// 时返回 `None`（没有内容可备份），其余失败一律阻止覆盖。
fn backup_unreadable_button_mappings(path: &Path) -> Result<Option<PathBuf>, String> {
    backup_unreadable_file(path, "按键映射")
}

/// 覆盖读不出的文件前，必须留下一份时间戳旁证（按键映射与应用设置共用）。
/// 相同内容只保留一份（避免反复重试无限堆积备份）。源文件在检查后消失
/// 时返回 `None`（没有内容可备份），其余失败一律阻止覆盖。
fn backup_unreadable_file(path: &Path, label: &str) -> Result<Option<PathBuf>, String> {
    let contents = match fs::read(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!("保留{label}备份失败，已停止保存以免覆盖：{error}"));
        }
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("button-mappings.json");
    let prefix = format!("{name}.unreadable-");
    if let Some(parent) = path.parent() {
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.filter_map(|entry| entry.ok()) {
                let candidate = entry.path();
                let matching = candidate
                    .file_name()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.starts_with(&prefix));
                if matching
                    && fs::read(&candidate)
                        .map(|existing| existing == contents)
                        .unwrap_or(false)
                {
                    return Ok(Some(candidate));
                }
            }
        }
    }
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    for attempt in 0..1000 {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let backup = path.with_file_name(format!("{name}.unreadable-{millis}{suffix}.bak"));
        if backup.exists() {
            continue;
        }
        write_bytes_atomically(
            &backup,
            &contents,
            &format!("保留{label}备份失败，已停止保存以免覆盖"),
        )?;
        return Ok(Some(backup));
    }
    Err(format!("保留{label}备份失败：备份文件名冲突"))
}

fn unreadable_button_mappings_message(backup_name: &str) -> String {
    format!(
        "按键配置文件无法读取，当前版本不会覆盖它。已保留备份（{backup_name}）；请恢复默认或导入配置后再保存。"
    )
}

/// 映射文件用临时文件 + 原子替换写入：升级/退出在写入中途终止进程时，
/// 旧文件仍完整，不会留下被截断的 JSON。
fn write_button_mappings_atomically(path: &Path, contents: &[u8]) -> Result<(), String> {
    write_bytes_atomically(path, contents, "保存按键映射失败")
}

fn write_bytes_atomically(path: &Path, contents: &[u8], operation: &str) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("button-mappings.json");
    let temporary = path.with_file_name(format!("{name}.tmp"));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(format!("{operation}：{error}"));
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("{operation}：{error}"));
    }
    Ok(())
}

/// 按键映射文件里的结构版本号（缺省或非法均为 None）。
fn button_mappings_schema_version(contents: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(contents)
        .ok()?
        .get("schemaVersion")?
        .as_u64()
}

/// 组合动作库文件里的结构版本号（缺省或非法均为 None）。
fn combined_actions_format_version(contents: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(contents)
        .ok()?
        .get("formatVersion")?
        .as_u64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_voice_hotkey_memory_distinguishes_never_chosen_from_no_key() {
        // 「其他工具」的记忆必须能区分「从未选过」（None）与「明确选了不按键」（Some(vec![])）。
        let store = SettingsStore::new(std::env::temp_dir().join("sayall-other-hotkey-test.json"));
        assert_eq!(store.load_other_voice_hotkey().unwrap(), None);
        assert_eq!(
            store.save_other_voice_hotkey(Some(Vec::new())).unwrap(),
            Some(Vec::new())
        );
        assert_eq!(store.load_other_voice_hotkey().unwrap(), Some(Vec::new()));
        let keys = vec![KeyCode::LeftAlt];
        store.save_other_voice_hotkey(Some(keys.clone())).unwrap();
        assert_eq!(store.load_other_voice_hotkey().unwrap(), Some(keys));
        let _ = std::fs::remove_file(store.path.with_file_name("other-voice-hotkey.json"));
    }

    #[test]
    fn voice_custom_shortcuts_round_trip_validate_and_deduplicate() {
        let base = std::env::temp_dir().join(format!(
            "sayall-voice-custom-shortcuts-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let store = SettingsStore::new(base.join("settings.json"));
        assert_eq!(store.load_voice_custom_shortcuts().unwrap(), Vec::new());

        let chord = KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::J],
        };
        let duplicate = KeyChord {
            keys: vec![KeyCode::J, KeyCode::LeftControl],
        };
        let saved = store
            .save_voice_custom_shortcuts(vec![chord.clone(), duplicate])
            .unwrap();
        assert_eq!(saved, vec![chord.clone()]);
        assert_eq!(
            store.load_voice_custom_shortcuts().unwrap(),
            vec![chord.clone()]
        );

        let invalid = KeyChord {
            keys: vec![KeyCode::A],
        };
        assert!(store.save_voice_custom_shortcuts(vec![invalid]).is_err());
        assert_eq!(store.load_voice_custom_shortcuts().unwrap(), vec![chord]);

        let path = store.voice_custom_shortcuts_path();
        std::fs::write(
            &path,
            "[{\"keys\":[\"a\"]},{\"keys\":[\"left_control\",\"j\"]}]",
        )
        .unwrap();
        assert_eq!(
            store.load_voice_custom_shortcuts().unwrap(),
            vec![KeyChord {
                keys: vec![KeyCode::LeftControl, KeyCode::J]
            }]
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn transcript_history_defaults_off_and_round_trips() {
        let path = std::env::temp_dir().join("sayall-transcript-history-toggle-test.json");
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert!(!store.load_local_transcript_history_enabled().unwrap());
        store.save_local_transcript_history_enabled(true).unwrap();
        assert!(store.load_local_transcript_history_enabled().unwrap());

        // 老配置没有该字段时保持关闭，不被迁移成开启。
        std::fs::write(
            &path,
            r#"{"schema_version":5,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert!(!store.load_local_transcript_history_enabled().unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn transcript_allowlist_migrates_old_settings_and_enforces_audio_invariant() {
        let path = std::env::temp_dir().join("sayall-transcript-allowlist-test.json");
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        // 升级：schema 7 的开启状态与旧允许列表一次迁为关闭 + 空列表；读取时不改写文件。
        std::fs::write(
            &path,
            r#"{"schema_version":7,"local_transcript_history_enabled":true,"local_original_audio_recording_enabled":true,"local_transcript_allowed_applications":[{"identityHash":"c73816817bc021f7","name":"记事本","applicationKey":"Notepad-c73816817bc021f7"}]}"#,
        )
        .unwrap();
        assert!(!store.load_local_transcript_history_enabled().unwrap());
        assert!(!store.load_local_original_audio_recording_enabled().unwrap());
        assert!(store
            .load_local_transcript_allowed_applications()
            .unwrap()
            .is_empty());
        // 读取路径不得改写设置文件：旧 schema 保留到下一次正常保存。
        let on_disk_after_load: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk_after_load["schema_version"], 7);
        assert_eq!(on_disk_after_load["local_transcript_history_enabled"], true);

        // 正常保存与清洗：非法条目丢弃、重复去重；同时把配置推进到当前 schema。
        let allowed = vec![
            AllowedTranscriptApplication {
                identity_hash: "c73816817bc021f7".to_owned(),
                name: "记事本".to_owned(),
                application_key: "Notepad-c73816817bc021f7".to_owned(),
                ..Default::default()
            },
            AllowedTranscriptApplication {
                identity_hash: "c73816817bc021f7".to_owned(),
                name: "重复".to_owned(),
                application_key: "Notepad-c73816817bc021f7".to_owned(),
                ..Default::default()
            },
            AllowedTranscriptApplication {
                identity_hash: "bad".to_owned(),
                name: "坏条目".to_owned(),
                application_key: "Bad-bad".to_owned(),
                ..Default::default()
            },
        ];
        store
            .save_local_transcript_allowed_applications(allowed)
            .unwrap();
        let loaded = store.load_local_transcript_allowed_applications().unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "记事本");
        let rewritten: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            rewritten["schema_version"],
            serde_json::json!(AppSettings::default().schema_version)
        );
        assert_eq!(rewritten["local_transcript_history_enabled"], false);

        // 关闭总开关强制关闭录音；关闭状态下不能单独打开录音。
        store.save_local_transcript_history_enabled(true).unwrap();
        store
            .save_local_original_audio_recording_enabled(true)
            .unwrap();
        assert!(store.load_local_original_audio_recording_enabled().unwrap());
        store.save_local_transcript_history_enabled(false).unwrap();
        assert!(!store.load_local_original_audio_recording_enabled().unwrap());
        store
            .save_local_original_audio_recording_enabled(true)
            .unwrap();
        assert!(!store.load_local_original_audio_recording_enabled().unwrap());
        let _ = std::fs::remove_file(&path);
    }

    /// 「锁定当前按键」持久化（2026-10-18）：默认开启；关闭后写盘、读回保持关闭；
    /// 老配置（无此字段）回落默认。
    #[test]
    fn lock_mapping_selection_defaults_on_and_round_trips() {
        let path = std::env::temp_dir().join("sayall-lock-selection-test.json");
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert!(store.load_lock_mapping_selection().unwrap());
        store.save_lock_mapping_selection(false).unwrap();
        assert!(!store.load_lock_mapping_selection().unwrap());

        // 升级路径：不含该字段的老配置读回时回落默认（开启）。
        std::fs::write(
            &path,
            r#"{"schema_version":4,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert!(store.load_lock_mapping_selection().unwrap());

        let _ = std::fs::remove_file(&path);
    }

    fn settings_backup_count(path: &Path) -> usize {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return 0;
        };
        let prefix = format!("{name}.unreadable-");
        let Some(parent) = path.parent() else {
            return 0;
        };
        std::fs::read_dir(parent)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_str()
                            .is_some_and(|value| value.starts_with(&prefix))
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    /// 多遥控器（2026-12-30）：记住遥控器型号/系统名供启动恢复与离线卡片排序使用。
    #[test]
    fn remote_device_identity_roundtrip_keeps_model_and_name() {
        #[cfg(windows)]
        {
            let base = mapping_test_dir("settings-remote-identity");
            let path = base.join("settings.json");
            let store = SettingsStore::new(path);
            let device = "BluetoothLE#BluetoothLE00:11:22:33:44:55-C0:5D:39:C2:D9:DB";
            let token = sayall_windows::remote_address_token(device).unwrap();
            assert!(store.load_remote_device_identities().is_empty());

            let identity = RemoteDeviceIdentity {
                model: Some(sayall_windows::RemoteModel::Chromecast),
                name: Some("Cast".to_owned()),
            };
            assert!(store
                .remember_remote_device_identity(device, identity.clone())
                .unwrap());
            assert!(
                !store
                    .remember_remote_device_identity(device, identity.clone())
                    .unwrap(),
                "内容未变不重复写盘"
            );
            let loaded = store.load_remote_device_identities();
            assert_eq!(loaded.get(&token), Some(&identity));

            let renamed = RemoteDeviceIdentity {
                model: Some(sayall_windows::RemoteModel::Unknown),
                name: Some("  Living Room  ".to_owned()),
            };
            assert!(store
                .remember_remote_device_identity(device, renamed)
                .unwrap());
            let loaded = store.load_remote_device_identities();
            assert_eq!(
                loaded.get(&token),
                Some(&RemoteDeviceIdentity {
                    model: None,
                    name: Some("Living Room".to_owned()),
                })
            );
            let _ = std::fs::remove_dir_all(base);
        }
    }

    /// 多遥控器（2026-12-30）：连接验证后才落盘；未验证设备不占活动/列表，
    /// 移除设备同时清掉设置、按设备映射、身份缓存与语音模式。
    #[test]
    fn verified_remote_persistence_and_forget_cleanup() {
        #[cfg(windows)]
        {
            let base = mapping_test_dir("settings-verified-remote");
            let path = base.join("settings.json");
            let store = SettingsStore::new(path.clone());
            let device = "BluetoothLE#BluetoothLE00:11:22:33:44:55-C0:5D:39:C2:D9:DB";
            let token = sayall_windows::remote_address_token(device).unwrap();

            assert!(!store
                .save_active_remote_id_if_remembered(device.to_owned())
                .unwrap());
            assert!(store.load().unwrap().remote_devices.is_empty());

            store
                .remember_remote_device(
                    "BluetoothLE#BluetoothLE00:11:22:33:44:55-12:34:56:78:9A:BC".to_owned(),
                )
                .unwrap();
            assert!(store
                .remember_verified_remote_device(device.to_owned())
                .unwrap());
            let loaded = store.load().unwrap();
            assert_eq!(loaded.remote_devices.len(), 2);
            assert_eq!(
                loaded.active_remote_id.as_deref(),
                Some("BluetoothLE#BluetoothLE00:11:22:33:44:55-12:34:56:78:9A:BC"),
                "记住已验证设备不得抢当前活动设备"
            );
            assert!(store
                .save_active_remote_id_if_remembered(device.to_owned())
                .unwrap());
            assert_eq!(
                store.load().unwrap().active_remote_id.as_deref(),
                Some(device)
            );

            let mut mappings = ButtonMappings::default();
            store
                .save_remote_mapping_by_token(&token, mappings.clone())
                .unwrap();
            mappings.enabled = true;
            store
                .remember_remote_device_identity(
                    device,
                    RemoteDeviceIdentity {
                        model: Some(sayall_windows::RemoteModel::Chromecast),
                        name: Some("Cast".to_owned()),
                    },
                )
                .unwrap();
            store
                .save_chromecast_voice_mode_for(Some(&token), ChromecastVoiceMode::Hold)
                .unwrap();

            store.forget_remote_device(device).unwrap();
            let loaded = store.load().unwrap();
            assert_eq!(loaded.remote_devices.len(), 1);
            assert!(loaded.active_remote_id.is_none());
            assert!(loaded.selected_remote_id.is_none());
            assert!(!loaded.chromecast_voice_modes.contains_key(&token));
            assert!(store
                .load_remote_button_mappings()
                .unwrap()
                .get(&token)
                .is_none());
            assert!(store.load_remote_device_identities().get(&token).is_none());

            // 异常状态：活动设备是另一支、旧单值字段残留被移除设备时，只清匹配字段。
            let other = "BluetoothLE#BluetoothLE00:11:22:33:44:55-12:34:56:78:9A:BC";
            store.remember_remote_device(other.to_owned()).unwrap();
            let mut json: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            json["selected_remote_id"] = serde_json::json!(device);
            std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
            store.forget_remote_device(device).unwrap();
            let loaded = store.load().unwrap();
            assert_eq!(loaded.active_remote_id.as_deref(), Some(other));
            assert!(loaded.selected_remote_id.is_none());
            let _ = std::fs::remove_dir_all(base);
        }
    }

    /// 2026-12-21 现场：settings.json 无法解析时启动按默认值继续，但所有保存都
    /// 因重新解析失败而报错，向导连接遥控器在保存设备选择时 2ms 内失败。
    /// 保存路径必须自愈：先按时间戳保留原始字节，再写入本次修改后的有效设置。
    #[test]
    fn corrupt_settings_file_is_recovered_on_save_with_timestamp_backup() {
        let base = mapping_test_dir("settings-corrupt");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        let corrupt = "{\"schema_version\":8,\"gain_db\":";
        std::fs::write(&path, corrupt).unwrap();

        assert!(
            store.load().is_err(),
            "损坏文件读取应报错（由启动路径兜底）"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);

        store
            .save_selected_remote_id("remote-1".to_owned())
            .expect("损坏的设置文件不能永久阻断保存");
        let loaded = store.load().expect("自愈后设置文件必须可读");
        assert_eq!(loaded.selected_remote_id.as_deref(), Some("remote-1"));
        assert_eq!(loaded.schema_version, AppSettings::default().schema_version);
        let backup = unreadable_backup(&path).expect("覆盖前必须保留时间戳备份");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), corrupt);

        // 自愈后的正常保存不再产生新备份。
        store.save_launch_at_login(true).unwrap();
        assert!(store.load().unwrap().launch_at_login);
        assert_eq!(settings_backup_count(&path), 1);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 与按键映射同一口径：内容相同的读不出文件只留一份备份，反复失败不堆积。
    #[test]
    fn repeated_recovery_reuses_single_backup_for_equal_corrupt_settings() {
        let base = mapping_test_dir("settings-corrupt-repeat");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        std::fs::write(&path, "not json at all").unwrap();

        assert!(store.save_selected_remote_id("remote-1".to_owned()).is_ok());
        std::fs::write(&path, "not json at all").unwrap();
        assert!(store.save_selected_remote_id("remote-2".to_owned()).is_ok());

        assert_eq!(settings_backup_count(&path), 1);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 多遥控器（2026-12-24）：`remember_remote_device` 累积设备列表并把最新连接
    /// 设为活动设备；同一支（按 `device_token` 归一）只保留一条，旧形态被新形态覆盖。
    #[test]
    fn remember_remote_device_keeps_multiple_devices_and_marks_active() {
        let base = mapping_test_dir("settings-multi-remote");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());

        store.remember_remote_device("remote-a".to_owned()).unwrap();
        store.remember_remote_device("remote-b".to_owned()).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(
            loaded.remote_devices,
            vec!["remote-a".to_owned(), "remote-b".to_owned()]
        );
        assert_eq!(loaded.active_remote_id.as_deref(), Some("remote-b"));
        assert_eq!(
            loaded.selected_remote_id.as_deref(),
            Some("remote-b"),
            "旧单值字段同步最新活动设备（降级兼容）"
        );

        // 重新选中已记住的设备：不重复入列，只切换活动设备。
        store.remember_remote_device("remote-a".to_owned()).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(
            loaded.remote_devices,
            vec!["remote-a".to_owned(), "remote-b".to_owned()]
        );
        assert_eq!(loaded.active_remote_id.as_deref(), Some("remote-a"));

        // 同一支设备的不同 id 形态（Windows 按蓝牙地址归一 token）：只留一条，
        // 用最新形态覆盖，避免启动恢复拿陈旧 id 去连。
        #[cfg(windows)]
        {
            let upper = "BluetoothLE#BluetoothLE00:11:22:33:44:55-C0:5D:39:C2:D9:DB";
            let lower = "BluetoothLE#BluetoothLE00:11:22:33:44:55-c0:5d:39:c2:d9:db";
            store.remember_remote_device(upper.to_owned()).unwrap();
            store.remember_remote_device(lower.to_owned()).unwrap();
            let loaded = store.load().unwrap();
            assert_eq!(
                loaded
                    .remote_devices
                    .iter()
                    .filter(|device| device.starts_with("BluetoothLE"))
                    .count(),
                1
            );
            assert_eq!(
                loaded.remote_devices.last().map(String::as_str),
                Some(lower)
            );
        }

        let _ = std::fs::remove_dir_all(base);
    }

    /// 多遥控器（2026-12-31）：启动清理已删除配对的旧设备（现场：手动删除两个
    /// 小米配对、A3 重新配对换地址后，旧地址仍留在记住列表里被无限「寻找」）。
    #[test]
    fn prune_unpaired_remote_devices_drops_deleted_pairings_and_repoints_active() {
        let base = mapping_test_dir("settings-prune-unpaired");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        let keep = "remote-keep";
        let another = "remote-another";
        let stale = "remote-stale";
        store.remember_remote_device(keep.to_owned()).unwrap();
        store.remember_remote_device(another.to_owned()).unwrap();
        store.remember_remote_device(stale.to_owned()).unwrap();

        let mut paired = BTreeSet::new();
        paired.insert(sayall_windows::device_token(keep));
        paired.insert(sayall_windows::device_token(another));

        let removed = store.prune_unpaired_remote_devices(&paired).unwrap();
        assert_eq!(removed, 1);
        let loaded = store.load().unwrap();
        assert_eq!(
            loaded.remote_devices,
            vec![keep.to_owned(), another.to_owned()]
        );
        assert_eq!(loaded.active_remote_id.as_deref(), Some(keep));
        assert_eq!(loaded.selected_remote_id.as_deref(), Some(keep));

        // 已无可清理项：不重复写盘。
        assert_eq!(store.prune_unpaired_remote_devices(&paired).unwrap(), 0);

        // 蓝牙开启但配对全删：清空记住列表并清掉活动引用。
        let removed = store
            .prune_unpaired_remote_devices(&BTreeSet::new())
            .unwrap();
        assert_eq!(removed, 2);
        let loaded = store.load().unwrap();
        assert!(loaded.remote_devices.is_empty());
        assert!(loaded.active_remote_id.is_none());
        assert!(loaded.selected_remote_id.is_none());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn non_utf8_settings_file_is_recovered_on_save_with_backup() {
        let base = mapping_test_dir("settings-non-utf8");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        let corrupt = [0xff_u8, 0xfe, 0x00, 0x7b];
        std::fs::write(&path, corrupt).unwrap();

        store
            .save_launch_at_login(true)
            .expect("非 UTF-8 设置文件应可自愈");
        assert!(store.load().unwrap().launch_at_login);
        let backup = unreadable_backup(&path).expect("覆盖前必须保留原始字节备份");
        assert_eq!(std::fs::read(backup).unwrap(), corrupt);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 空白文件没有可丢的内容：直接按默认值保存，不产生无用备份。
    #[test]
    fn whitespace_only_settings_file_is_saved_without_backup() {
        let base = mapping_test_dir("settings-whitespace");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        std::fs::write(&path, "  \r\n\t").unwrap();

        store
            .save_launch_at_login(true)
            .expect("空白设置文件应允许保存");
        assert!(store.load().unwrap().launch_at_login);
        assert_eq!(settings_backup_count(&path), 0);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 首次读取失败属瞬时错误、重新读到的内容其实是有效设置：沿用原设置，不备份不重置。
    #[test]
    fn recovery_keeps_valid_settings_when_first_read_failed_transiently() {
        let base = mapping_test_dir("settings-transient-read");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        std::fs::write(
            &path,
            r#"{"schema_version":8,"gain_db":3.0,"voice_trigger_mode":"hold","launch_at_login":true}"#,
        )
        .unwrap();

        let recovered = store
            .recover_unreadable_for_update()
            .expect("有效内容应沿用原设置");
        assert_eq!(recovered.gain_db, 3.0);
        assert!(recovered.launch_at_login);
        assert_eq!(settings_backup_count(&path), 0);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 带 UTF-8 BOM 的设置文件是可读的（不是损坏），读取保留用户配置且不产生备份。
    #[test]
    fn settings_load_and_save_tolerate_utf8_bom() {
        let base = mapping_test_dir("settings-bom");
        let path = base.join("settings.json");
        let store = SettingsStore::new(path.clone());
        std::fs::write(
            &path,
            "\u{feff}{\"schema_version\":8,\"gain_db\":7.5,\"voice_trigger_mode\":\"hold\",\"launch_at_login\":false}",
        )
        .unwrap();

        let loaded = store.load().expect("带 UTF-8 BOM 的设置文件应可读");
        assert_eq!(loaded.gain_db, 7.5);
        assert!(!loaded.launch_at_login);

        store.save_launch_at_login(true).unwrap();
        let reloaded = store.load().unwrap();
        assert!(reloaded.launch_at_login);
        assert_eq!(reloaded.gain_db, 7.5);
        assert_eq!(
            settings_backup_count(&path),
            0,
            "可读文件不应被当作损坏备份"
        );

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn settings_round_trip_preserves_stable_endpoint_identity() {
        let mut usage_statistics = UsageStatistics::default();
        usage_statistics.record_button_presses("2026-09-01", 3);
        usage_statistics.record_voice_sessions("2026-09-01", 2, 4.5);
        let settings = AppSettings {
            selected_remote_id: Some("test-remote-id".to_owned()),
            audio_endpoint_id: Some("test-endpoint-id".to_owned()),
            audio_endpoint_name: Some("CABLE Input (Test)".to_owned()),
            gain_db: 6.0,
            usage_statistics,
            ..AppSettings::default()
        };

        let encoded = serialize_settings(&settings).unwrap();
        let decoded = parse_settings(std::str::from_utf8(&encoded).unwrap()).unwrap();

        assert_eq!(decoded, settings);
    }

    #[test]
    fn settings_load_preserves_non_audio_preferences() {
        let decoded = parse_settings(
            r#"{"schema_version":1,"audio_endpoint_id":"endpoint","audio_endpoint_name":"Endpoint Name","gain_db":12.0,"voice_trigger_mode":"hold","launch_at_login":true,"open_window_at_launch":false}"#,
        )
        .unwrap();

        assert_eq!(decoded.audio_endpoint_id.as_deref(), Some("endpoint"));
        assert_eq!(
            decoded.audio_endpoint_name.as_deref(),
            Some("Endpoint Name")
        );
        assert_eq!(decoded.gain_db, 12.0);
        assert!(decoded.launch_at_login);
        assert!(!decoded.open_window_at_launch);
        assert!(!decoded.check_prerelease_updates);
        assert_eq!(decoded.theme_preference, ThemePreference::System);
    }

    /// 组合动作库：缺失文件 → 空库；保存/读取往返；坏数据拒绝加载。
    #[test]
    fn combined_actions_roundtrip_and_default() {
        use sayall_core::{MacroAction, MacroParameters, MacroStep, MACRO_SCHEMA_VERSION};
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-combined-actions-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(dir.join("settings.json"));
        // 不存在 → 空库（不是错误）。
        assert_eq!(
            store.load_combined_actions().unwrap(),
            MacroLibraryDocument::default()
        );
        let document = MacroLibraryDocument {
            format_version: MACRO_LIBRARY_FORMAT_VERSION,
            definitions: vec![sayall_core::MacroDefinition {
                schema_version: MACRO_SCHEMA_VERSION.to_owned(),
                macro_id: "macro.abcdef".to_owned(),
                version: "1.0.0".to_owned(),
                name: "测试动作".to_owned(),
                summary: None,
                steps: vec![MacroStep {
                    step_id: "step.01".to_owned(),
                    action: MacroAction::OpenApplication,
                    timeout_ms: None,
                    parameters: MacroParameters {
                        target: Some("vscode".to_owned()),
                        ..MacroParameters::default()
                    },
                }],
                repeat_count: 1,
            }],
        };
        store.save_combined_actions(document.clone()).unwrap();
        assert_eq!(store.load_combined_actions().unwrap(), document);
        // 坏数据（名称超长）：保存被拒；直接写盘后加载也被拒（不改变现状=不加载）。
        let mut broken = document.clone();
        broken.definitions[0].name = "长".repeat(21);
        assert!(store.save_combined_actions(broken.clone()).is_err());
        std::fs::write(
            dir.join("combined-actions.json"),
            serde_json::to_vec(&broken).unwrap(),
        )
        .unwrap();
        assert!(store.load_combined_actions().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 高版本组合动作文件：拒载 + 留 `.bak` 旁证（同 button-mappings 护栏）。
    #[test]
    fn combined_actions_higher_version_rejected_with_backup() {
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-combined-actions-v9-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(dir.join("settings.json"));
        std::fs::write(
            dir.join("combined-actions.json"),
            r#"{"formatVersion":9,"definitions":[]}"#.to_owned(),
        )
        .unwrap();
        assert!(store.load_combined_actions().is_err());
        assert!(dir.join("combined-actions.json.v9.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 结构版本落盘与往返（2026-10-15 现场回归）：空库保存必须写当前版本，
    /// 否则导出→导入被判"不支持的版本：0"；旧文件里的 0 加载时归一化放行。
    #[test]
    fn combined_actions_format_version_is_stamped_and_legacy_zero_is_accepted() {
        use sayall_core::{MacroAction, MacroParameters, MacroStep, MACRO_SCHEMA_VERSION};
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-combined-version-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(dir.join("settings.json"));
        let definition = sayall_core::MacroDefinition {
            schema_version: MACRO_SCHEMA_VERSION.to_owned(),
            macro_id: "macro.abcdef".to_owned(),
            version: "1.0.0".to_owned(),
            name: "测试动作".to_owned(),
            summary: None,
            steps: vec![MacroStep {
                step_id: "step.01".to_owned(),
                action: MacroAction::OpenApplication,
                timeout_ms: None,
                parameters: MacroParameters {
                    target: Some("notepad".to_owned()),
                    ..MacroParameters::default()
                },
            }],
            repeat_count: 1,
        };
        // 保存（从空库起步，正是现场路径）→ 文件里必须是当前版本。
        store
            .save_combined_actions(sayall_core::MacroLibraryDocument {
                format_version: 0,
                definitions: vec![definition.clone()],
            })
            .unwrap();
        let persisted: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("combined-actions.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            persisted["formatVersion"],
            serde_json::json!(MACRO_LIBRARY_FORMAT_VERSION)
        );

        // 导出 → 清空 → 导入：往返必须成功（版本 0 的历史文件同样可导入）。
        let export_path = dir.join("export.json");
        store
            .export_combined_actions(
                &export_path,
                sayall_core::MacroLibraryDocument {
                    format_version: 0,
                    definitions: vec![definition.clone()],
                },
            )
            .unwrap();
        store
            .save_combined_actions(sayall_core::MacroLibraryDocument::default())
            .unwrap();
        let imported = store.import_combined_actions(&export_path).unwrap();
        assert_eq!(imported.format_version, MACRO_LIBRARY_FORMAT_VERSION);
        assert_eq!(imported.definitions.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 导入 = 合并：新增追加、同版本一致跳过、同版本不同内容报错且不触碰现状。
    #[test]
    fn combined_actions_import_merges_without_touching_current_on_failure() {
        use sayall_core::{MacroAction, MacroParameters, MacroStep, MACRO_SCHEMA_VERSION};
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-combined-import-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(dir.join("settings.json"));
        let make = |id: &str, name: &str| sayall_core::MacroDefinition {
            schema_version: MACRO_SCHEMA_VERSION.to_owned(),
            macro_id: id.to_owned(),
            version: "1.0.0".to_owned(),
            name: name.to_owned(),
            summary: None,
            steps: vec![MacroStep {
                step_id: "step.01".to_owned(),
                action: MacroAction::FocusInput,
                timeout_ms: None,
                parameters: MacroParameters {
                    target: Some("vscode".to_owned()),
                    ..MacroParameters::default()
                },
            }],
            repeat_count: 1,
        };
        store
            .save_combined_actions(MacroLibraryDocument {
                format_version: MACRO_LIBRARY_FORMAT_VERSION,
                definitions: vec![make("macro.aaaaaaa", "原动作")],
            })
            .unwrap();
        // 新增 + 完全一致 → 成功合并为 2 条。
        let import_path = dir.join("import.json");
        std::fs::write(
            &import_path,
            serde_json::to_vec_pretty(&MacroLibraryDocument {
                format_version: MACRO_LIBRARY_FORMAT_VERSION,
                definitions: vec![
                    make("macro.aaaaaaa", "原动作"),
                    make("macro.bbbbbbb", "新动作"),
                ],
            })
            .unwrap(),
        )
        .unwrap();
        let merged = store.import_combined_actions(&import_path).unwrap();
        assert_eq!(merged.definitions.len(), 2);
        // 同版本不同内容 → 报错，且现状不变。
        std::fs::write(
            &import_path,
            serde_json::to_vec_pretty(&MacroLibraryDocument {
                format_version: MACRO_LIBRARY_FORMAT_VERSION,
                definitions: vec![make("macro.aaaaaaa", "改名不改版本")],
            })
            .unwrap(),
        )
        .unwrap();
        assert!(store.import_combined_actions(&import_path).is_err());
        assert_eq!(store.load_combined_actions().unwrap().definitions.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 组合动作用户导出/导入走 macOS `.sayall`；内部文件仍是本地库。
    #[test]
    fn portable_combined_actions_round_trip() {
        use sayall_core::{
            MacroAction, MacroParameters, MacroStep, MACRO_LIBRARY_FORMAT_VERSION,
            MACRO_SCHEMA_VERSION,
        };
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-combined-sayall-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::new(dir.join("settings.json"));
        let definition = sayall_core::MacroDefinition {
            schema_version: MACRO_SCHEMA_VERSION.to_owned(),
            macro_id: "macro.sayall1".to_owned(),
            version: "1.0.0".to_owned(),
            name: "跨端动作".to_owned(),
            summary: None,
            steps: vec![MacroStep {
                step_id: "step.01".to_owned(),
                action: MacroAction::OpenApplication,
                timeout_ms: None,
                parameters: MacroParameters {
                    target: Some("chrome".to_owned()),
                    ..MacroParameters::default()
                },
            }],
            repeat_count: 1,
        };
        let library = sayall_core::MacroLibraryDocument {
            format_version: MACRO_LIBRARY_FORMAT_VERSION,
            definitions: vec![definition],
        };
        store.save_combined_actions(library.clone()).unwrap();
        let path = dir.join("combined.sayall");
        store
            .export_combined_actions_sayall(&path, library)
            .unwrap();
        let exported = std::fs::read_to_string(&path).unwrap();
        assert!(exported.contains("\"format\": \"sayall-transfer\""));
        assert!(exported.contains("\"type\": \"personalBackup\""));
        assert!(exported.contains("\"schemaVersion\": \"1.0\""));

        store
            .save_combined_actions(sayall_core::MacroLibraryDocument::default())
            .unwrap();
        let imported = store.import_combined_actions_sayall(&path).unwrap();
        assert_eq!(imported.definitions.len(), 1);
        assert_eq!(imported.definitions[0].macro_id, "macro.sayall1");
        assert_eq!(
            imported.definitions[0].steps[0]
                .parameters
                .target
                .as_deref(),
            Some("chrome")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 2026-10-04 迁移（用户定稿）：旧代次配置里的 `app_icon` 只是旧版本写下的默认值，
    /// 升级后一律改用几何鸭；在新版本里做出的选择落盘后保持（真机现场：旧包写下的
    /// `standard` 曾让窗口/托盘/快捷方式停在旧图标）。
    #[test]
    fn app_icon_migrates_from_old_schema_and_keeps_new_choice() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-app-icon-migration-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        std::fs::write(
            &path,
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold","app_icon":"standard"}"#,
        )
        .unwrap();
        let store = SettingsStore::new(path.clone());

        // 旧配置读出来 = 几何鸭。
        assert_eq!(
            store.load().unwrap().app_icon,
            AppIconIdentifier::FacetedDuck
        );

        // 新版本里选择「默认」并落盘：带新代次，之后读回保持。
        store.save_app_icon(AppIconIdentifier::Standard).unwrap();
        let contents = std::fs::read_to_string(&path).unwrap();
        // 配置文件是 pretty JSON（键冒号后有空格），用解析而不是子串比对。
        let persisted: serde_json::Value = serde_json::from_str(&contents).unwrap();
        assert_eq!(
            persisted["schema_version"],
            serde_json::json!(AppSettings::default().schema_version)
        );
        assert_eq!(persisted["app_icon"], serde_json::json!("standard"));
        assert_eq!(store.load().unwrap().app_icon, AppIconIdentifier::Standard);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn focus_strategy_survives_save_and_reload_without_payload() {
        // 2026-10-16 现场：选了聚焦方式但还没录数据时，保存回读必须仍然保留该策略
        // （否则 UI 选中态被覆盖回「只打开应用」，用户看到的是"按钮点不动"）。
        let base = std::env::temp_dir().join(format!(
            "sayall-test-focus-strategy-persist-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let path = base.join("settings.json");
        let store = SettingsStore::new(path);

        let mut mappings = sayall_windows::send_input::ButtonMappings::default();
        mappings.focus_profiles.insert(
            "notepad".to_owned(),
            sayall_windows::focus::AppFocusProfile {
                strategy: sayall_windows::focus::FocusStrategy::RecordedPoint,
                ..Default::default()
            },
        );
        let saved = store.save_button_mappings(mappings).unwrap();
        assert_eq!(
            saved.focus_profiles["notepad"].strategy,
            sayall_windows::focus::FocusStrategy::RecordedPoint,
            "保存结果必须保留策略"
        );
        let reloaded = store.load_button_mappings().unwrap();
        assert_eq!(
            reloaded.focus_profiles["notepad"].strategy,
            sayall_windows::focus::FocusStrategy::RecordedPoint,
            "回读必须保留策略"
        );
        assert!(reloaded.focus_profiles["notepad"].point.is_none());

        let _ = std::fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn device_button_mappings_are_isolated_between_remotes() {
        let base = std::env::temp_dir().join(format!(
            "sayall-test-device-mappings-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(base.join("settings.json"));
        let xiaomi_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-c0:5d:39:c2:d9:db";
        let cast_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-47:54:51:45:a8:2a";
        assert_ne!(
            sayall_windows::remote_address_token(xiaomi_id),
            sayall_windows::remote_address_token(cast_id)
        );

        let mut legacy = ButtonMappings::default();
        legacy
            .focus_profiles
            .insert("legacy-profile".to_owned(), Default::default());
        store.save_button_mappings(legacy).unwrap();

        let mut xiaomi = ButtonMappings::default();
        xiaomi.focus_profiles.insert(
            "xiaomi-profile".to_owned(),
            sayall_windows::focus::AppFocusProfile::default(),
        );
        let mut chromecast = ButtonMappings::default();
        chromecast.actions.insert(
            sayall_windows::raw_input::RemoteButton::Youtube,
            sayall_windows::send_input::ButtonActions {
                single: sayall_windows::send_input::ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Escape],
                    },
                },
                ..Default::default()
            },
        );
        store
            .save_device_button_mappings(xiaomi_id, xiaomi, false)
            .unwrap();
        store
            .save_device_button_mappings(cast_id, chromecast.clone(), false)
            .unwrap();

        // Chromecast 保存（sync_legacy=false）不得改写全局 legacy 文件
        // （否则无地址兜底/降级旧版会串到其它设备）。
        let legacy_after = store.load_button_mappings().unwrap();
        assert!(legacy_after.focus_profiles.contains_key("legacy-profile"));
        assert!(!legacy_after.focus_profiles.contains_key("xiaomi-profile"));
        assert!(!legacy_after
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Youtube));

        let loaded_xiaomi = store.load_device_button_mappings(xiaomi_id).unwrap();
        assert!(loaded_xiaomi.focus_profiles.contains_key("xiaomi-profile"));
        assert!(!loaded_xiaomi
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Youtube));
        let loaded_cast = store.load_device_button_mappings(cast_id).unwrap();
        assert!(!loaded_cast.focus_profiles.contains_key("xiaomi-profile"));
        assert_eq!(
            loaded_cast
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Youtube)
                .unwrap()
                .single,
            chromecast
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Youtube)
                .unwrap()
                .single
        );

        // 非 Chromecast 保存（sync_legacy=true）同步回写全局 legacy 文件，
        // 保证旧版单遥控器降级读取最新映射；随后 Chromecast 保存仍不覆盖它。
        let mut xiaomi_synced = loaded_xiaomi.clone();
        xiaomi_synced.focus_profiles.insert(
            "xiaomi-synced".to_owned(),
            sayall_windows::focus::AppFocusProfile::default(),
        );
        store
            .save_device_button_mappings(xiaomi_id, xiaomi_synced, true)
            .unwrap();
        let synced_legacy = store.load_button_mappings().unwrap();
        assert!(synced_legacy.focus_profiles.contains_key("xiaomi-synced"));
        assert!(!synced_legacy
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Youtube));
        store
            .save_device_button_mappings(cast_id, chromecast, false)
            .unwrap();
        let legacy_after_cast = store.load_button_mappings().unwrap();
        assert!(legacy_after_cast
            .focus_profiles
            .contains_key("xiaomi-synced"));
        assert!(!legacy_after_cast
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Youtube));

        let _ = std::fs::remove_dir_all(base);
    }

    /// 旧版单遥控器用户升级：schema 8 的 selected_remote_id 迁移成设备列表与
    /// 活动设备；旧的全局 button-mappings.json 自动继承为第一支设备的映射；
    /// 升级后保存继续回写全局 legacy 文件，降级回旧版不丢配置。
    #[cfg(windows)]
    #[test]
    fn legacy_single_remote_upgrade_inherits_mapping_and_syncs_legacy() {
        use sayall_windows::send_input::{ButtonAction, ButtonActions};

        let base = std::env::temp_dir().join(format!(
            "sayall-test-legacy-upgrade-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let settings_path = base.join("settings.json");
        let store = SettingsStore::new(settings_path.clone());
        let xiaomi_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-c0:5d:39:c2:d9:db";
        let cast_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-47:54:51:45:a8:2a";

        // 旧版配置：只有 selected_remote_id（schema 8）；旧全局映射带自定义动作。
        std::fs::write(
            &settings_path,
            format!(
                r#"{{"schema_version":8,"selected_remote_id":"{xiaomi_id}","gain_db":0.0,"voice_trigger_mode":"hold"}}"#
            ),
        )
        .unwrap();
        let escape_shortcut = |key: KeyCode| ButtonAction::Shortcut {
            chord: KeyChord { keys: vec![key] },
        };
        let mut legacy = ButtonMappings::default();
        legacy.actions.insert(
            sayall_windows::raw_input::RemoteButton::Home,
            ButtonActions {
                single: escape_shortcut(KeyCode::Escape),
                ..ButtonActions::default()
            },
        );
        legacy
            .focus_profiles
            .insert("old-profile".to_owned(), Default::default());
        store.save_button_mappings(legacy.clone()).unwrap();

        let migrated = store.load().unwrap();
        assert_eq!(migrated.selected_remote_id.as_deref(), Some(xiaomi_id));
        assert_eq!(migrated.remote_devices, vec![xiaomi_id.to_owned()]);
        assert_eq!(migrated.active_remote_id.as_deref(), Some(xiaomi_id));
        assert_eq!(
            migrated.schema_version,
            AppSettings::default().schema_version
        );

        store.ensure_remote_mapping_for_device(xiaomi_id).unwrap();
        let inherited = store.load_device_button_mappings(xiaomi_id).unwrap();
        assert_eq!(
            inherited
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Home)
                .unwrap()
                .single,
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Escape]
                }
            }
        );
        assert!(inherited.focus_profiles.contains_key("old-profile"));

        // 升级后修改并保存（非 Chromecast）：设备条目与旧全局文件一起更新。
        let mut updated = inherited;
        updated.actions.insert(
            sayall_windows::raw_input::RemoteButton::Menu,
            ButtonActions {
                single: escape_shortcut(KeyCode::Tab),
                ..ButtonActions::default()
            },
        );
        store
            .save_device_button_mappings(xiaomi_id, updated.clone(), true)
            .unwrap();
        let legacy_after = store.load_button_mappings().unwrap();
        assert!(legacy_after
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Menu));
        assert_eq!(
            legacy_after
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Menu)
                .unwrap()
                .single,
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Tab]
                }
            }
        );
        let device_after = store.load_device_button_mappings(xiaomi_id).unwrap();
        assert!(device_after
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Menu));

        // Chromecast 保存不回写旧版全局文件，旧版降级仍读到小米最新映射。
        let mut chromecast = ButtonMappings::default();
        chromecast.actions.insert(
            sayall_windows::raw_input::RemoteButton::Youtube,
            ButtonActions {
                single: escape_shortcut(KeyCode::Escape),
                ..ButtonActions::default()
            },
        );
        store
            .save_device_button_mappings(cast_id, chromecast, false)
            .unwrap();
        let legacy_after_cast = store.load_button_mappings().unwrap();
        assert!(legacy_after_cast
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Menu));
        assert!(!legacy_after_cast
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Youtube));

        let _ = std::fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn device_personalized_export_uses_active_profile_and_import_keeps_other_remote() {
        let suffix = format!("{}-{}", std::process::id(), line!());
        let base = std::env::temp_dir().join(format!("sayall-test-device-config-{suffix}"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let export_path = base.join("export.json");
        let store = SettingsStore::new(base.join("settings.json"));
        let xiaomi_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-c0:5d:39:c2:d9:db";
        let cast_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-47:54:51:45:a8:2a";

        let mut xiaomi = ButtonMappings::default();
        xiaomi
            .focus_profiles
            .insert("xiaomi-profile".to_owned(), Default::default());
        let mut chromecast = ButtonMappings::default();
        chromecast.actions.insert(
            sayall_windows::raw_input::RemoteButton::Youtube,
            sayall_windows::send_input::ButtonActions {
                single: sayall_windows::send_input::ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Escape],
                    },
                },
                ..Default::default()
            },
        );
        store
            .save_device_button_mappings(xiaomi_id, xiaomi, true)
            .unwrap();
        store
            .save_device_button_mappings(cast_id, chromecast.clone(), false)
            .unwrap();

        store
            .export_personalized_configuration_for_device(&export_path, Some(cast_id))
            .unwrap();
        let exported: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&export_path).unwrap()).unwrap();
        assert!(exported["buttonBindings"].get("youtube").is_some());
        assert!(exported["buttonMappings"]["actions"]
            .get("youtube")
            .is_some());
        assert!(exported["buttonMappings"]["actions"].get("back").is_none());

        store
            .replace_device_button_mappings(cast_id, ButtonMappings::default(), false)
            .unwrap();
        assert!(matches!(
            store
                .import_personalized_configuration_for_device(&export_path, Some(cast_id), false)
                .unwrap(),
            PersonalizedImportResult::Imported(_)
        ));
        assert_eq!(
            store
                .load_device_button_mappings(cast_id)
                .unwrap()
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Youtube)
                .unwrap()
                .single,
            chromecast
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Youtube)
                .unwrap()
                .single
        );
        let xiaomi_after = store.load_device_button_mappings(xiaomi_id).unwrap();
        assert!(xiaomi_after.focus_profiles.contains_key("xiaomi-profile"));
        assert!(!xiaomi_after
            .actions
            .contains_key(&sayall_windows::raw_input::RemoteButton::Youtube));

        let _ = std::fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn multi_remote_personalized_export_restores_all_devices_and_keeps_local_extras() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::{ButtonAction, ButtonActions, KeyChord, KeyCode};

        let suffix = format!("{}-{}", std::process::id(), line!());
        let base = std::env::temp_dir().join(format!("sayall-test-multi-config-{suffix}"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let export_path = base.join("export.json");
        let store = SettingsStore::new(base.join("settings.json"));
        let xiaomi_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-c0:5d:39:c2:d9:db";
        let cast_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-47:54:51:45:a8:2a";
        let extra_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-e8:55:40:b1:b7:6b";

        let mut xiaomi = ButtonMappings::default();
        xiaomi.actions.insert(
            RemoteButton::Menu,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Tab],
                    },
                },
                ..ButtonActions::default()
            },
        );
        let mut chromecast = ButtonMappings::default();
        chromecast.actions.insert(
            RemoteButton::Youtube,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Escape],
                    },
                },
                ..ButtonActions::default()
            },
        );
        let mut extra = ButtonMappings::default();
        extra.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Backspace],
                    },
                },
                ..ButtonActions::default()
            },
        );
        store
            .save_device_button_mappings(xiaomi_id, xiaomi.clone(), true)
            .unwrap();
        store
            .save_device_button_mappings(cast_id, chromecast.clone(), false)
            .unwrap();
        store
            .export_personalized_configuration_for_device(&export_path, Some(cast_id))
            .unwrap();
        let exported: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&export_path).unwrap()).unwrap();
        assert_eq!(exported["formatVersion"], 1);
        assert!(exported["buttonMappings"]["actions"]
            .get("youtube")
            .is_some());
        assert!(exported["deviceButtonMappings"]
            .get("c05d39c2d9db")
            .is_some());
        assert!(exported["deviceButtonMappings"]
            .get("47545145a82a")
            .is_some());
        // 旧版 Windows 忽略未知字段后仍能从顶层 buttonMappings 导入当前设备映射。
        let mut old_client_view = exported.clone();
        old_client_view
            .as_object_mut()
            .unwrap()
            .remove("deviceButtonMappings");
        assert!(matches!(
            crate::personalized_configuration::parse_import(old_client_view.to_string().as_bytes())
                .unwrap()
                .mappings,
            ImportedMappings::Legacy(_)
        ));

        // 模拟换机/覆盖：清空两台已导出设备，并保留本机额外的第三台设备。
        store
            .replace_device_button_mappings(xiaomi_id, ButtonMappings::default(), false)
            .unwrap();
        store
            .replace_device_button_mappings(cast_id, ButtonMappings::default(), false)
            .unwrap();
        store
            .save_device_button_mappings(extra_id, extra.clone(), false)
            .unwrap();
        let PersonalizedImportResult::Imported(outcome) = store
            .import_personalized_configuration_for_device(&export_path, Some(cast_id), false)
            .unwrap()
        else {
            panic!("新格式多设备配置必须可导入");
        };
        assert_eq!(outcome.button_mappings.actions, chromecast.actions);
        assert_eq!(
            store
                .load_device_button_mappings(xiaomi_id)
                .unwrap()
                .actions,
            xiaomi.actions
        );
        assert_eq!(
            store.load_device_button_mappings(cast_id).unwrap().actions,
            chromecast.actions
        );
        assert_eq!(
            store.load_device_button_mappings(extra_id).unwrap().actions,
            extra.actions
        );
        // Chromecast 导入不覆盖全局 legacy（仍是小米的映射）。
        assert_eq!(
            store.load_button_mappings().unwrap().actions,
            xiaomi.actions
        );

        let _ = std::fs::remove_dir_all(base);
    }

    #[cfg(windows)]
    #[test]
    fn old_personalized_file_without_device_map_still_imports_to_active_remote() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::{ButtonAction, ButtonActions, KeyChord, KeyCode};

        let suffix = format!("{}-{}", std::process::id(), line!());
        let base = std::env::temp_dir().join(format!("sayall-test-old-config-{suffix}"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let import_path = base.join("old-export.json");
        let store = SettingsStore::new(base.join("settings.json"));
        let xiaomi_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-c0:5d:39:c2:d9:db";
        let cast_id = "BluetoothLE#BluetoothLE44:0f:b4:06:b6:74-47:54:51:45:a8:2a";

        let mut xiaomi = ButtonMappings::default();
        xiaomi.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Escape],
                    },
                },
                ..ButtonActions::default()
            },
        );
        store
            .save_device_button_mappings(xiaomi_id, xiaomi.clone(), true)
            .unwrap();
        let imported_old = ButtonMappings::default();
        std::fs::write(
            &import_path,
            serde_json::to_string(&serde_json::json!({
                "formatVersion": 1,
                "buttonMappings": imported_old,
            }))
            .unwrap(),
        )
        .unwrap();

        let PersonalizedImportResult::Imported(outcome) = store
            .import_personalized_configuration_for_device(&import_path, Some(cast_id), false)
            .unwrap()
        else {
            panic!("旧版单映射文件必须可导入");
        };
        assert!(outcome.button_mappings.actions.is_empty());
        assert!(store
            .load_device_button_mappings(cast_id)
            .unwrap()
            .actions
            .is_empty());
        assert_eq!(
            store
                .load_device_button_mappings(xiaomi_id)
                .unwrap()
                .actions,
            xiaomi.actions,
            "旧版文件只作用于当前活动设备，不覆盖其他遥控器"
        );

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn theme_preference_defaults_to_system_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-theme-preference-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert_eq!(
            store.load().unwrap().theme_preference,
            ThemePreference::System
        );
        store.save_theme_preference(ThemePreference::Dark).unwrap();
        assert_eq!(
            store.load().unwrap().theme_preference,
            ThemePreference::Dark
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn application_language_defaults_to_system_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-language-preference-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert_eq!(
            store.load().unwrap().application_language,
            AppLanguage::System
        );
        store
            .save_application_language(AppLanguage::English)
            .unwrap();
        assert_eq!(
            store.load().unwrap().application_language,
            AppLanguage::English
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn prerelease_update_preference_defaults_off_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-update-preference-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert!(!store.load().unwrap().check_prerelease_updates);
        store.save_check_prerelease_updates(true).unwrap();
        assert!(store.load().unwrap().check_prerelease_updates);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn voice_input_tool_defaults_to_unset_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-voice-input-tool-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        // 老配置 / 新装：未选择过 → None（界面据此推断一次，不替用户猜）。
        assert_eq!(store.load().unwrap().voice_input_tool, None);
        store
            .save_voice_input_tool(Some(VoiceInputTool::Other))
            .unwrap();
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Other)
        );
        store
            .save_voice_input_tool(Some(VoiceInputTool::Other))
            .unwrap();
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Other)
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn chromecast_voice_mode_defaults_to_toggle_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-chromecast-voice-mode-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert_eq!(
            store.load_chromecast_voice_mode().unwrap(),
            ChromecastVoiceMode::Toggle
        );
        assert_eq!(
            store
                .save_chromecast_voice_mode(ChromecastVoiceMode::Hold)
                .unwrap(),
            ChromecastVoiceMode::Hold
        );
        assert_eq!(
            store.load_chromecast_voice_mode().unwrap(),
            ChromecastVoiceMode::Hold
        );
        assert_eq!(
            store
                .save_chromecast_voice_mode(ChromecastVoiceMode::Toggle)
                .unwrap(),
            ChromecastVoiceMode::Toggle
        );
        assert_eq!(
            store.load_chromecast_voice_mode().unwrap(),
            ChromecastVoiceMode::Toggle
        );
        // 按设备独立保存：A 设 hold 不影响未配置的 B（回落全局 toggle）。
        store
            .save_chromecast_voice_mode_for(Some("aaaaaaaa"), ChromecastVoiceMode::Hold)
            .unwrap();
        assert_eq!(
            store
                .load_chromecast_voice_mode_for(Some("AAAAAAAA"))
                .unwrap(),
            ChromecastVoiceMode::Hold
        );
        assert_eq!(
            store
                .load_chromecast_voice_mode_for(Some("bbbbbbbb"))
                .unwrap(),
            ChromecastVoiceMode::Toggle
        );
        store
            .save_chromecast_voice_mode_for(Some("bbbbbbbb"), ChromecastVoiceMode::Toggle)
            .unwrap();
        assert_eq!(
            store
                .load_chromecast_voice_mode_for(Some("aaaaaaaa"))
                .unwrap(),
            ChromecastVoiceMode::Hold
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn audio_gain_defaults_to_zero_and_persists_clamped() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-audio-gain-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        // 新装 / 老配置：默认 0 dB（原始音量）。
        assert_eq!(store.load().unwrap().gain_db, 0.0);

        assert_eq!(store.save_gain_db(12.0).unwrap(), 12.0);
        assert_eq!(store.load().unwrap().gain_db, 12.0);

        // 越界与非法值：按 0–24 dB 钳制后落盘，并返回实际保存值（界面显示同源）。
        assert_eq!(store.save_gain_db(30.0).unwrap(), 24.0);
        assert_eq!(store.load().unwrap().gain_db, 24.0);
        assert_eq!(store.save_gain_db(f32::NAN).unwrap(), 0.0);
        assert_eq!(store.load().unwrap().gain_db, 0.0);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn launch_at_login_defaults_off_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-launch-at-login-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        assert!(!store.load().unwrap().launch_at_login);
        store.save_launch_at_login(true).unwrap();
        assert!(store.load().unwrap().launch_at_login);
        store.save_launch_at_login(false).unwrap();
        assert!(!store.load().unwrap().launch_at_login);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn open_window_at_launch_defaults_on_and_persists() {
        let path = std::env::temp_dir().join(format!(
            "sayall-test-open-window-at-launch-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let store = SettingsStore::new(path.clone());

        // 新装 / 老配置：默认开启（对齐 Mac `openMainWindowAtLaunch`）。
        assert!(store.load().unwrap().open_window_at_launch);

        store.save_open_window_at_launch(false).unwrap();
        assert!(!store.load().unwrap().open_window_at_launch);

        store.save_open_window_at_launch(true).unwrap();
        assert!(store.load().unwrap().open_window_at_launch);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn button_mapping_json_round_trip_preserves_typed_shortcut() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::{
            ButtonAction, ButtonActions, ButtonTrigger, KeyChord, KeyCode,
        };

        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Control, KeyCode::Enter],
                    },
                },
                double: ButtonAction::Disabled,
                long: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Escape],
                    },
                },
                hold_repeat: None,
                ok_context_click: false,
                ..ButtonActions::default()
            },
        );
        let encoded = serde_json::to_string(&mappings).unwrap();
        let decoded: ButtonMappings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, mappings);
        assert_eq!(
            decoded.action_for(RemoteButton::Ok, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Control, KeyCode::Enter],
                }
            }
        );
    }

    #[test]
    fn auto_switch_settings_export_import_round_trip_and_missing_defaults() {
        let base = std::env::temp_dir().join(format!(
            "sayall-test-auto-switch-import-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(base.join("settings.json"));
        store
            .save_auto_switch_input_method(true, Some("target-a".to_owned()), false)
            .unwrap();
        let export_path = base.join("config.json");
        store
            .export_personalized_configuration(&export_path)
            .unwrap();
        let exported: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&export_path).unwrap()).unwrap();
        assert_eq!(exported["windows"]["autoSwitchInputMethodEnabled"], true);
        assert_eq!(
            exported["windows"]["autoSwitchInputMethodTarget"],
            "target-a"
        );
        assert_eq!(exported["windows"]["autoSwitchInputMethodRestore"], false);

        let target_store = SettingsStore::new(base.join("target-settings.json"));
        let result = target_store
            .import_personalized_configuration(&export_path)
            .unwrap();
        let PersonalizedImportResult::Imported(outcome) = result else {
            panic!("导出的配置必须可导入");
        };
        assert_eq!(
            outcome.adoption.auto_switch_input_method_enabled,
            Some(true)
        );
        assert_eq!(
            outcome.adoption.auto_switch_input_method_target.as_deref(),
            Some("target-a")
        );
        assert_eq!(
            outcome.adoption.auto_switch_input_method_restore,
            Some(false)
        );
        let loaded = target_store.load().unwrap();
        assert!(loaded.auto_switch_input_method_enabled);
        assert_eq!(
            loaded.auto_switch_input_method_target.as_deref(),
            Some("target-a")
        );
        assert!(!loaded.auto_switch_input_method_restore);

        // 旧配置文件没有自动切换字段：导入时缺失字段回落默认值（开启、无目标、恢复开启）。
        let legacy_store = SettingsStore::new(base.join("legacy-settings.json"));
        legacy_store
            .save_auto_switch_input_method(true, Some("old-target".to_owned()), false)
            .unwrap();
        let legacy_export = base.join("legacy.json");
        legacy_store
            .export_personalized_configuration(&legacy_export)
            .unwrap();
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&legacy_export).unwrap()).unwrap();
        let windows = json["windows"].as_object_mut().unwrap();
        windows.remove("autoSwitchInputMethodEnabled");
        windows.remove("autoSwitchInputMethodTarget");
        windows.remove("autoSwitchInputMethodRestore");
        // 只留一个自动切换字段：其余缺失字段按默认值回落。
        windows.insert("autoSwitchInputMethodEnabled".to_owned(), true.into());
        let legacy_import = base.join("legacy-import.json");
        std::fs::write(&legacy_import, serde_json::to_vec_pretty(&json).unwrap()).unwrap();
        let imported = target_store
            .import_personalized_configuration(&legacy_import)
            .unwrap();
        let PersonalizedImportResult::Imported(outcome) = imported else {
            panic!("旧配置必须可导入");
        };
        assert_eq!(
            outcome.adoption.auto_switch_input_method_enabled,
            Some(true)
        );
        assert!(outcome.adoption.auto_switch_input_method_target.is_none());
        assert_eq!(outcome.adoption.auto_switch_input_method_restore, None);
        let loaded = target_store.load().unwrap();
        assert!(loaded.auto_switch_input_method_enabled);
        assert!(loaded.auto_switch_input_method_target.is_none());
        assert!(loaded.auto_switch_input_method_restore);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn personalized_configuration_export_import_contract() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::{ButtonAction, ButtonActions, KeyChord, KeyCode};

        let base = std::env::temp_dir().join(format!(
            "sayall-test-personalized-config-{}",
            std::process::id()
        ));
        let settings_path = base.join("settings.json");
        let export_path = base.join("config.json");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(settings_path);
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Power,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Escape],
                    },
                },
                ..ButtonActions::default()
            },
        );
        store.save_button_mappings(mappings.clone()).unwrap();
        store
            .save_application_language(AppLanguage::English)
            .unwrap();
        store.save_open_window_at_launch(false).unwrap();

        let outcome = store
            .export_personalized_configuration(&export_path)
            .unwrap();
        assert_eq!(outcome.unconvertible_actions, 0);
        let exported: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&export_path).unwrap()).unwrap();
        assert_eq!(exported["formatVersion"], 1);
        assert!(exported.get("buttonMappings").is_some());
        assert_eq!(exported["applicationLanguage"], "en");
        assert_eq!(exported["openMainWindowAtLaunch"], false);
        // 同一 Mac 语义动作映射（Windows 的 Escape 快捷键 → Mac `escape`）。
        assert_eq!(exported["buttonBindings"]["power"], "escape");

        let first_export = std::fs::read(&export_path).unwrap();
        store
            .export_personalized_configuration(&export_path)
            .unwrap();
        assert_eq!(std::fs::read(&export_path).unwrap(), first_export);

        let result = store
            .import_personalized_configuration(&export_path)
            .unwrap();
        let PersonalizedImportResult::Imported(outcome) = result else {
            panic!("新格式必须可导入");
        };
        assert_eq!(outcome.button_mappings.actions, mappings.actions);
        assert!(!outcome
            .notices
            .iter()
            .any(|notice| notice.code == "unsupported_actions"));

        // 不支持的版本：整份拒收，现有配置保持不变。
        std::fs::write(
            &export_path,
            br#"{"formatVersion":99,"buttonMappings":{"enabled":false,"actions":{}}}"#,
        )
        .unwrap();
        assert!(matches!(
            store
                .import_personalized_configuration(&export_path)
                .unwrap(),
            PersonalizedImportResult::UnsupportedVersion
        ));
        assert_eq!(
            store.load_button_mappings().unwrap().actions,
            mappings.actions
        );

        // 结构不完整的文件按无效处理。
        std::fs::write(&export_path, br#"{"formatVersion":1}"#).unwrap();
        assert!(matches!(
            store
                .import_personalized_configuration(&export_path)
                .unwrap(),
            PersonalizedImportResult::InvalidFile
        ));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn import_converts_mac_export_and_adopts_core_settings() {
        let base =
            std::env::temp_dir().join(format!("sayall-test-mac-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(base.join("settings.json"));
        let import_path = base.join("mac-config.json");
        std::fs::write(
            &import_path,
            r#"{
                "formatVersion": 1,
                "gainDB": 12.0,
                "selectedAudioDeviceUID": "",
                "customMappingEnabled": true,
                "buttonBindings": { "back": "deleteBackward" },
                "buttonShortcuts": {},
                "secondaryButtonBindings": {},
                "applicationLanguage": "zh-Hans",
                "showDockIcon": true,
                "openMainWindowAtLaunch": false,
                "checksForPreReleaseUpdates": true
            }"#,
        )
        .unwrap();

        let result = store
            .import_personalized_configuration(&import_path)
            .unwrap();
        let PersonalizedImportResult::Imported(outcome) = result else {
            panic!("mac 核心文件必须可导入");
        };
        assert!(outcome.notices.is_empty());
        assert_eq!(outcome.settings.gain_db, 12.0);
        assert_eq!(
            outcome.settings.application_language,
            AppLanguage::SimplifiedChinese
        );
        assert!(!outcome.settings.open_window_at_launch);
        assert!(outcome.settings.check_prerelease_updates);
        // 落盘同样生效（重新读取仍是导入值）。
        let persisted = store.load().unwrap();
        assert_eq!(persisted.gain_db, 12.0);
        assert_eq!(
            persisted.application_language,
            AppLanguage::SimplifiedChinese
        );
        assert_eq!(
            outcome.button_mappings.actions[&sayall_windows::raw_input::RemoteButton::Back].single,
            sayall_windows::send_input::ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Backspace],
                }
            }
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn voice_hold_hotkey_round_trips_and_validates_chord() {
        let store = SettingsStore::new(std::env::temp_dir().join(format!(
            "sayall-test-voice-hold-{}.json",
            std::process::id()
        )));
        let _ = std::fs::remove_file(store.voice_hold_hotkey_path());

        // 缺省文件 = v1 默认（左 Ctrl + 左 Win）
        let default = store.load_voice_hold_hotkey().unwrap();
        assert_eq!(default, SettingsStore::default_voice_hold_hotkey());
        assert_eq!(
            default.unwrap().keys,
            vec![
                sayall_windows::send_input::KeyCode::LeftControl,
                sayall_windows::send_input::KeyCode::LeftWindows,
            ]
        );

        let right_alt = KeyChord {
            keys: vec![sayall_windows::send_input::KeyCode::RightAlt],
        };
        let saved = store
            .save_voice_hold_hotkey(Some(right_alt.clone()))
            .unwrap();
        assert_eq!(saved, Some(right_alt.clone()));
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), Some(right_alt));

        let disabled = store.save_voice_hold_hotkey(None).unwrap();
        assert_eq!(disabled, None);
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), None);

        let invalid = KeyChord { keys: vec![] };
        assert!(store.save_voice_hold_hotkey(Some(invalid)).is_err());
        let invalid_standalone_key = KeyChord {
            keys: vec![sayall_windows::send_input::KeyCode::A],
        };
        assert!(store
            .save_other_voice_shortcut(Some(invalid_standalone_key))
            .is_err());

        let _ = std::fs::remove_file(store.voice_hold_hotkey_path());
    }

    #[test]
    fn voice_tool_hotkey_memory_is_per_tool_and_validated() {
        let base =
            std::env::temp_dir().join(format!("sayall-voice-tool-hotkeys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let store = SettingsStore::new(base.join("settings.json"));
        assert_eq!(
            store.load_voice_tool_hotkey(VoiceInputTool::Vokie).unwrap(),
            None
        );
        assert_eq!(
            store
                .load_voice_tool_hotkey(VoiceInputTool::Typeless)
                .unwrap(),
            None
        );

        let vokie = vec![KeyCode::LeftAlt];
        let typeless = vec![KeyCode::RightControl];
        assert_eq!(
            store
                .save_voice_tool_hotkey(VoiceInputTool::Vokie, vokie.clone())
                .unwrap(),
            vokie
        );
        assert_eq!(
            store
                .save_voice_tool_hotkey(VoiceInputTool::Typeless, typeless.clone())
                .unwrap(),
            typeless
        );
        assert_eq!(
            store.load_voice_tool_hotkey(VoiceInputTool::Vokie).unwrap(),
            Some(vec![KeyCode::LeftAlt])
        );
        assert_eq!(
            store
                .load_voice_tool_hotkey(VoiceInputTool::Typeless)
                .unwrap(),
            Some(vec![KeyCode::RightControl])
        );

        let vokie_next = vec![KeyCode::LeftControl, KeyCode::LeftWindows];
        store
            .save_voice_tool_hotkey(VoiceInputTool::Vokie, vokie_next.clone())
            .unwrap();
        assert_eq!(
            store.load_voice_tool_hotkey(VoiceInputTool::Vokie).unwrap(),
            Some(vokie_next)
        );
        assert_eq!(
            store
                .load_voice_tool_hotkey(VoiceInputTool::Typeless)
                .unwrap(),
            Some(typeless)
        );
        assert!(store
            .save_voice_tool_hotkey(VoiceInputTool::Vokie, Vec::new())
            .is_err());
        assert!(store
            .save_voice_tool_hotkey(VoiceInputTool::Other, vec![KeyCode::LeftAlt])
            .is_err());
        assert!(store.load_voice_tool_hotkey(VoiceInputTool::Other).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn other_voice_shortcut_saves_active_and_memory_together() {
        let base =
            std::env::temp_dir().join(format!("sayall-other-shortcut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let store = SettingsStore::new(base.join("settings.json"));
        let chord = KeyChord {
            keys: vec![KeyCode::RightAlt, KeyCode::D],
        };
        assert_eq!(
            store
                .save_other_voice_shortcut(Some(chord.clone()))
                .unwrap(),
            Some(chord.clone())
        );
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), Some(chord.clone()));
        assert_eq!(
            store.load_other_voice_hotkey().unwrap(),
            Some(vec![KeyCode::RightAlt, KeyCode::D])
        );

        assert_eq!(store.save_other_voice_shortcut(None).unwrap(), None);
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), None);
        assert_eq!(store.load_other_voice_hotkey().unwrap(), Some(Vec::new()));

        let invalid = KeyChord {
            keys: vec![KeyCode::A],
        };
        assert!(store.save_other_voice_shortcut(Some(invalid)).is_err());
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), None);
        assert_eq!(store.load_other_voice_hotkey().unwrap(), Some(Vec::new()));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn other_voice_shortcut_rolls_back_active_hotkey_when_memory_write_fails() {
        let base = std::env::temp_dir().join(format!(
            "sayall-other-shortcut-rollback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let store = SettingsStore::new(base.join("settings.json"));
        let original = KeyChord {
            keys: vec![KeyCode::RightAlt],
        };
        store
            .save_other_voice_shortcut(Some(original.clone()))
            .unwrap();

        let other_path = store.other_voice_hotkey_path();
        std::fs::remove_file(&other_path).unwrap();
        std::fs::create_dir_all(&other_path).unwrap();
        let replacement = KeyChord {
            keys: vec![KeyCode::RightControl],
        };
        assert!(store.save_other_voice_shortcut(Some(replacement)).is_err());
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), Some(original));
        let _ = std::fs::remove_dir_all(&base);
    }

    fn onboarding_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-onboarding-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn onboarding_fresh_install_starts_at_welcome_and_is_idempotent() {
        let base = onboarding_test_dir("fresh");
        let store = SettingsStore::new(base.join("settings.json"));

        let state = store.ensure_onboarding_state().unwrap();
        assert!(state.is_active());
        assert_eq!(state.step, OnboardingStep::Welcome);
        assert_eq!(state.flow_version, onboarding::CURRENT_FLOW_VERSION);
        assert_eq!(
            state.migration_version,
            onboarding::CURRENT_MIGRATION_VERSION
        );
        assert!(onboarding::state_path(&store.path).exists());

        // 二次调用幂等：不重写、不重置进度。
        let again = store.ensure_onboarding_state().unwrap();
        assert_eq!(state, again);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_existing_install_is_migrated_to_completed() {
        let base = onboarding_test_dir("existing");
        let store = SettingsStore::new(base.join("settings.json"));
        std::fs::write(
            base.join("settings.json"),
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();

        let state = store.ensure_onboarding_state().unwrap();
        assert!(!state.is_active());
        assert_eq!(state.completed_version, onboarding::CURRENT_FLOW_VERSION);

        // 第二次启动仍是完成态（一次性迁移位防止误判）。
        let again = store.ensure_onboarding_state().unwrap();
        assert!(!again.is_active());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_corrupt_state_is_repaired_conservatively() {
        // 有旧安装证据：按老用户修复，重写为有效文件。
        let base = onboarding_test_dir("repair-existing");
        let store = SettingsStore::new(base.join("settings.json"));
        std::fs::write(base.join("settings.json"), "{}").unwrap();
        std::fs::write(onboarding::state_path(&store.path), "not json").unwrap();

        let state = store.ensure_onboarding_state().unwrap();
        assert!(!state.is_active());
        let repaired: OnboardingState = serde_json::from_str(
            &std::fs::read_to_string(onboarding::state_path(&store.path)).unwrap(),
        )
        .unwrap();
        assert!(!repaired.is_active());

        // 无任何证据：按全新修复，从欢迎开始。
        let base2 = onboarding_test_dir("repair-fresh");
        let store2 = SettingsStore::new(base2.join("settings.json"));
        std::fs::write(onboarding::state_path(&store2.path), "not json").unwrap();
        let state2 = store2.ensure_onboarding_state().unwrap();
        assert!(state2.is_active());
        assert_eq!(state2.step, OnboardingStep::Welcome);

        let _ = std::fs::remove_dir_all(base);
        let _ = std::fs::remove_dir_all(base2);
    }

    #[test]
    fn onboarding_unknown_step_in_file_normalizes_to_welcome_without_losing_completion() {
        let base = onboarding_test_dir("unknown-step");
        let store = SettingsStore::new(base.join("settings.json"));
        std::fs::write(
            onboarding::state_path(&store.path),
            r#"{"flow_version":1,"completed_version":1,"step":"legacy_step","migration_version":1}"#,
        )
        .unwrap();

        let state = store.ensure_onboarding_state().unwrap();
        assert_eq!(state.step, OnboardingStep::Welcome);
        assert!(!state.is_active());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_control_source_save_persists_and_round_trips() {
        let base = onboarding_test_dir("control-source");
        let store = SettingsStore::new(base.join("settings.json"));

        let saved = store
            .save_onboarding_control_source("xiaomi_rc001".to_owned())
            .unwrap();
        assert_eq!(saved.control_source.as_deref(), Some("xiaomi_rc001"));
        let reloaded = store.ensure_onboarding_state().unwrap();
        assert_eq!(reloaded.control_source.as_deref(), Some("xiaomi_rc001"));
        assert!(reloaded.is_active());

        // 扩展来源的稳定 token 也可持久化；非法 token 被拒绝。
        let extended = store
            .save_onboarding_control_source("extended_source".to_owned())
            .unwrap();
        assert_eq!(extended.control_source.as_deref(), Some("extended_source"));
        assert!(store
            .save_onboarding_control_source("bad source!".to_owned())
            .is_err());

        // 旧状态文件没有 control_source：仍可读，来源为空由前端按默认实体遥控器继续。
        std::fs::write(
            onboarding::state_path(&store.path),
            r#"{"flow_version":1,"completed_version":0,"step":"remote","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(
            store.ensure_onboarding_state().unwrap().control_source,
            None
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_step_save_restart_and_complete_lifecycle() {
        let base = onboarding_test_dir("lifecycle");
        let store = SettingsStore::new(base.join("settings.json"));

        store
            .save_onboarding_step(OnboardingStep::VoiceTest)
            .unwrap();
        assert_eq!(
            store.ensure_onboarding_state().unwrap().step,
            OnboardingStep::VoiceTest
        );

        let restarted = store.restart_onboarding().unwrap();
        assert!(restarted.is_active());
        assert_eq!(restarted.step, OnboardingStep::Welcome);

        let completed = store.complete_onboarding().unwrap();
        assert!(!completed.is_active());
        assert_eq!(
            completed.completed_version,
            onboarding::CURRENT_FLOW_VERSION
        );
        // 完成后再次读取不被重置，重启也不会重新激活。
        assert!(!store.ensure_onboarding_state().unwrap().is_active());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_staged_binding_snapshots_once_applies_formal_and_restores() {
        let base = onboarding_test_dir("staged-binding");
        let store = SettingsStore::new(base.join("settings.json"));
        let right_alt = KeyChord {
            keys: vec![KeyCode::RightAlt],
        };

        // 迁移判定先行（全新 → 进行中）；再模拟"老用户完成过、又主动重跑向导"：
        // 正式配置是他之前的选择，重跑后进入 active，staged 应以此为回滚基线。
        assert!(store.ensure_onboarding_state().unwrap().is_active());
        store.complete_onboarding().unwrap();
        store
            .save_voice_input_tool(Some(VoiceInputTool::Vokie))
            .unwrap();
        store
            .save_voice_hold_hotkey(SettingsStore::default_voice_hold_hotkey())
            .unwrap();
        assert!(store.restart_onboarding().unwrap().is_active());

        // 第一次暂存：应用正式值，并记录回滚基线。
        let state = store
            .stage_onboarding_voice_binding(VoiceInputTool::Other, Some(right_alt.clone()))
            .unwrap();
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Other)
        );
        assert_eq!(
            store.load_voice_hold_hotkey().unwrap(),
            Some(right_alt.clone())
        );
        let staged = state.staged.clone().unwrap();
        assert_eq!(staged.revert_tool, Some(VoiceInputTool::Vokie));
        assert_eq!(
            staged.revert_voice_hotkey,
            SettingsStore::default_voice_hold_hotkey()
        );

        // 二次暂存（换工具）：回滚基线保持第一次的值，不被覆盖。
        store
            .stage_onboarding_voice_binding(VoiceInputTool::Vokie, None)
            .unwrap();
        let staged = store.ensure_onboarding_state().unwrap().staged.unwrap();
        assert_eq!(staged.revert_tool, Some(VoiceInputTool::Vokie));
        assert_eq!(
            staged.revert_voice_hotkey,
            SettingsStore::default_voice_hold_hotkey()
        );
        assert_eq!(store.load_voice_hold_hotkey().unwrap(), None);

        // 回滚：正式配置恢复、快照清除；再次回滚是幂等空操作。
        assert!(store
            .restore_onboarding_staged_binding("test_restore")
            .unwrap());
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Vokie)
        );
        assert_eq!(
            store.load_voice_hold_hotkey().unwrap(),
            SettingsStore::default_voice_hold_hotkey()
        );
        assert!(store.ensure_onboarding_state().unwrap().staged.is_none());
        assert!(!store
            .restore_onboarding_staged_binding("test_restore_again")
            .unwrap());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_stage_requires_active_flow() {
        let base = onboarding_test_dir("stage-inactive");
        let store = SettingsStore::new(base.join("settings.json"));
        store.complete_onboarding().unwrap();

        assert!(store
            .stage_onboarding_voice_binding(VoiceInputTool::Other, None)
            .is_err());
        assert!(!store
            .restore_onboarding_staged_binding("test_inactive")
            .unwrap());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_restart_rolls_back_staged_binding_before_reset() {
        let base = onboarding_test_dir("restart-rollback");
        let store = SettingsStore::new(base.join("settings.json"));
        assert!(store.ensure_onboarding_state().unwrap().is_active());
        store
            .save_voice_input_tool(Some(VoiceInputTool::Vokie))
            .unwrap();
        store
            .stage_onboarding_voice_binding(
                VoiceInputTool::Other,
                Some(KeyChord {
                    keys: vec![KeyCode::RightAlt],
                }),
            )
            .unwrap();

        let state = store.restart_onboarding().unwrap();
        assert!(state.is_active());
        assert_eq!(state.step, OnboardingStep::Welcome);
        assert!(state.staged.is_none());
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Vokie)
        );

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_skip_allowed_only_after_restart_from_completed() {
        let base = onboarding_test_dir("skip-lifecycle");
        let store = SettingsStore::new(base.join("settings.json"));

        // 全新安装（没走过向导）：进行中也不允许跳过。
        let initial = store.ensure_onboarding_state().unwrap();
        assert!(initial.is_active());
        assert!(!initial.allow_skip);
        assert!(store.skip_onboarding().is_err());

        // 完成后再从设置页重新运行：允许跳过，跳过只恢复完成态。
        store.complete_onboarding().unwrap();
        let restarted = store.restart_onboarding().unwrap();
        assert!(restarted.is_active());
        assert!(restarted.allow_skip);
        let skipped = store.skip_onboarding().unwrap();
        assert!(!skipped.is_active());
        assert!(!skipped.allow_skip);
        assert!(store.skip_onboarding().is_err());

        // 重新运行后正常完成：允许跳过标记被清掉。
        store.restart_onboarding().unwrap();
        let completed = store.complete_onboarding().unwrap();
        assert!(!completed.is_active());
        assert!(!completed.allow_skip);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_restart_allow_skip_survives_reload() {
        let base = onboarding_test_dir("skip-reload");
        let store = SettingsStore::new(base.join("settings.json"));
        store.complete_onboarding().unwrap();
        assert!(store.restart_onboarding().unwrap().allow_skip);

        // 重跑中途退出应用再打开：读取到的仍是进行中且允许跳过。
        let reopened = SettingsStore::new(base.join("settings.json"));
        let state = reopened.ensure_onboarding_state().unwrap();
        assert!(state.is_active());
        assert!(state.allow_skip);
        assert!(!reopened.skip_onboarding().unwrap().is_active());
        assert!(!SettingsStore::new(base.join("settings.json"))
            .ensure_onboarding_state()
            .unwrap()
            .is_active());

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_skip_rolls_back_staged_binding_and_keeps_formal_settings() {
        let base = onboarding_test_dir("skip-rollback");
        let store = SettingsStore::new(base.join("settings.json"));
        let right_alt = KeyChord {
            keys: vec![KeyCode::RightAlt],
        };

        store.complete_onboarding().unwrap();
        store
            .save_voice_input_tool(Some(VoiceInputTool::Vokie))
            .unwrap();
        store
            .save_voice_hold_hotkey(SettingsStore::default_voice_hold_hotkey())
            .unwrap();
        assert!(store.restart_onboarding().unwrap().allow_skip);

        // 重跑时在第⑤步暂存了未验证的新绑定。
        store
            .stage_onboarding_voice_binding(VoiceInputTool::Other, Some(right_alt))
            .unwrap();
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Other)
        );

        // 跳过：回滚到进入向导前的正式值 + 清掉 staged + 完成态，不再允许跳过。
        let skipped = store.skip_onboarding().unwrap();
        assert!(!skipped.is_active());
        assert!(!skipped.allow_skip);
        assert!(skipped.staged.is_none());
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Vokie)
        );
        assert_eq!(
            store.load_voice_hold_hotkey().unwrap(),
            SettingsStore::default_voice_hold_hotkey()
        );

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn onboarding_complete_commits_staged_binding_values() {
        let base = onboarding_test_dir("complete-commit");
        let store = SettingsStore::new(base.join("settings.json"));
        let right_alt = KeyChord {
            keys: vec![KeyCode::RightAlt],
        };
        assert!(store.ensure_onboarding_state().unwrap().is_active());
        store
            .save_voice_input_tool(Some(VoiceInputTool::Vokie))
            .unwrap();
        store
            .stage_onboarding_voice_binding(VoiceInputTool::Other, Some(right_alt.clone()))
            .unwrap();

        let state = store.complete_onboarding().unwrap();
        assert!(!state.is_active());
        assert!(state.staged.is_none());
        // 提交：保留暂存时应用的正式值（验证通过后的最终状态）。
        assert_eq!(
            store.load().unwrap().voice_input_tool,
            Some(VoiceInputTool::Other)
        );
        assert_eq!(
            store.load_voice_hold_hotkey().unwrap(),
            Some(right_alt.clone())
        );

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn legacy_button_mapping_file_migrates_hold_repeat_on_load() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::ButtonTrigger;

        let base = std::env::temp_dir().join(format!(
            "sayall-test-legacy-hold-repeat-{}",
            std::process::id()
        ));
        let settings_path = base.join("settings.json");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(settings_path);

        // 旧版文件：无 schemaVersion / holdRepeat。back=删除（旧版会自动
        // 连续），ok=Enter（无连发区间）。
        let mappings_path = store.button_mappings_path();
        std::fs::create_dir_all(mappings_path.parent().unwrap()).unwrap();
        std::fs::write(
            &mappings_path,
            r#"{"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}},"ok":{"single":{"type":"shortcut","chord":{"keys":["enter"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#,
        )
        .unwrap();

        let loaded = store.load_button_mappings().unwrap();
        assert_eq!(
            loaded.schema_version,
            sayall_windows::send_input::BUTTON_MAPPINGS_SCHEMA_VERSION,
            "加载即盖章为当前版本"
        );
        assert_eq!(
            loaded.actions(RemoteButton::Back).hold_repeat,
            Some(ButtonTrigger::Single),
            "旧版自动连续的按键迁移为显式开关"
        );
        assert_eq!(
            loaded.actions(RemoteButton::Ok).hold_repeat,
            None,
            "无连发区间键不迁移"
        );

        // 用户显式关闭后保存：再次加载不得被重新打开。
        let mut edited = loaded.clone();
        edited
            .actions
            .get_mut(&RemoteButton::Back)
            .unwrap()
            .hold_repeat = None;
        store.save_button_mappings(edited).unwrap();
        let reloaded = store.load_button_mappings().unwrap();
        assert_eq!(
            reloaded.actions(RemoteButton::Back).hold_repeat,
            None,
            "显式关闭不得被重新推断"
        );

        // 旧版导出（不含新字段）导入同样走迁移。
        let legacy_export = base.join("legacy-export.json");
        std::fs::write(
            &legacy_export,
            r#"{"formatVersion":1,"buttonMappings":{"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}}"#,
        )
        .unwrap();
        let result = store
            .import_personalized_configuration(&legacy_export)
            .unwrap();
        let PersonalizedImportResult::Imported(outcome) = result else {
            panic!("旧导出必须可导入");
        };
        assert_eq!(
            outcome
                .button_mappings
                .actions(RemoteButton::Back)
                .hold_repeat,
            Some(ButtonTrigger::Single),
            "旧导出导入按加载同一规则迁移"
        );

        let _ = std::fs::remove_dir_all(base);
    }

    /// 更高结构版本不再拒载：已知动作可用，未知动作与顶层字段在
    /// load → save 后仍原样保留，版本号不降级（2026-11-11 用户反馈）。
    #[test]
    fn load_and_save_preserve_newer_button_mappings() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::ButtonAction;

        let base = mapping_test_dir("newer-schema-forward");
        let store = SettingsStore::new(base.join("app-settings.json"));
        let path = store.button_mappings_path();
        let newer = r#"{"schemaVersion":10,"enabled":true,"actions":{"up":{"single":{"type":"future_action","foo":1},"double":{"type":"disabled"},"long":{"type":"disabled"}},"down":{"single":{"type":"shortcut","chord":{"keys":["delete"]},"futureActionField":{"nested":true}},"double":{"type":"disabled"},"long":{"type":"disabled"}}},"futureTopLevel":{"nested":true}}"#;
        std::fs::write(&path, newer).unwrap();

        let loaded = store
            .load_button_mappings()
            .expect("更高版本必须前向兼容读取");
        assert_eq!(loaded.schema_version, 10);
        assert!(matches!(
            loaded.actions(RemoteButton::Up).single,
            ButtonAction::Unsupported(_)
        ));
        assert_eq!(
            loaded.actions(RemoteButton::Down).single,
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Delete]
                }
            }
        );
        // 原始内容仍留一份版本旁证。
        let backup = path.with_extension("json.v10.bak");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), newer);

        // 正常保存（相当于界面把读到的映射写回）不得丢掉未知动作/字段。
        store.save_button_mappings(loaded).unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["schemaVersion"].as_u64(), Some(10));
        assert_eq!(
            saved["actions"]["up"]["single"]["type"].as_str(),
            Some("future_action")
        );
        assert_eq!(saved["actions"]["up"]["single"]["foo"].as_u64(), Some(1));
        assert_eq!(saved["futureTopLevel"]["nested"].as_bool(), Some(true));
        assert_eq!(
            saved["actions"]["down"]["single"]["type"].as_str(),
            Some("shortcut")
        );
        assert_eq!(
            saved["actions"]["down"]["single"]["futureActionField"]["nested"].as_bool(),
            Some(true)
        );

        let _ = std::fs::remove_dir_all(base);
    }

    fn mapping_test_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sayall-test-button-mappings-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn unreadable_backup(path: &Path) -> Option<PathBuf> {
        let name = path.file_name()?.to_str()?;
        std::fs::read_dir(path.parent()?)
            .ok()?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .find(|candidate| {
                candidate
                    .file_name()
                    .and_then(|value| value.to_str())
                    .is_some_and(|value| value.starts_with(&format!("{name}.unreadable-")))
            })
    }

    /// 普通保存时调用方漏带未知字段（例如未来 IPC 客户端）也不能丢磁盘上
    /// 已有的前向兼容数据；动作被替换时则不能把旧 extras 粘到新动作上。
    #[test]
    fn save_merges_existing_forward_compatible_extras() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::ButtonAction;

        let base = mapping_test_dir("save-merge-extras");
        let store = SettingsStore::new(base.join("app-settings.json"));
        let path = store.button_mappings_path();
        let original = r#"{"schemaVersion":9,"enabled":true,"actions":{"up":{"single":{"type":"future_action","nested":{"keep":true}},"double":{"type":"disabled"},"long":{"type":"disabled"}},"down":{"single":{"type":"shortcut","chord":{"keys":["delete"]},"futureActionField":1},"double":{"type":"disabled"},"long":{"type":"disabled"}},"left":{"single":{"type":"shortcut","chord":{"keys":["escape"]},"oldLeftField":true},"double":{"type":"disabled"},"long":{"type":"disabled"}}},"futureTopLevel":"keep"}"#;
        std::fs::write(&path, original).unwrap();

        let mut incoming = store.load_button_mappings().unwrap();
        incoming.extra.clear();
        for actions in incoming.actions.values_mut() {
            actions.extra.clear();
            actions.action_extras.clear();
        }
        // 模拟用户把 left 的单击动作改掉：旧动作 extras 不能跟过来。
        incoming
            .actions
            .get_mut(&RemoteButton::Left)
            .unwrap()
            .single = ButtonAction::Shortcut {
            chord: KeyChord {
                keys: vec![KeyCode::Enter],
            },
        };
        store.save_button_mappings(incoming).unwrap();

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved["schemaVersion"].as_u64(), Some(9));
        assert_eq!(saved["futureTopLevel"].as_str(), Some("keep"));
        assert_eq!(
            saved["actions"]["up"]["single"]["nested"]["keep"].as_bool(),
            Some(true)
        );
        assert_eq!(
            saved["actions"]["down"]["single"]["futureActionField"].as_u64(),
            Some(1)
        );
        assert!(saved["actions"]["left"]["single"]
            .get("oldLeftField")
            .is_none());

        let _ = std::fs::remove_dir_all(base);
    }

    /// 单个坏槽位不再让整份文件「读不出」：加载成功、其余配置可用，
    /// 保存也不会被拒绝（坏槽位原文随保存写回，等更高版本处理）。
    #[test]
    fn partially_broken_mapping_file_loads_and_saves() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::ButtonAction;

        let base = mapping_test_dir("partial-broken");
        let store = SettingsStore::new(base.join("app-settings.json"));
        let path = store.button_mappings_path();
        let broken = r#"{"schemaVersion":7,"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}},"ok":{"single":{"type":"shortcut"},"double":{"type":"disabled"},"long":{"type":"disabled"},"holdRepeat":"triple"}}}"#;
        std::fs::write(&path, broken).unwrap();

        let loaded = store
            .load_button_mappings()
            .expect("单格损坏不得拒载整份配置");
        assert_eq!(
            loaded.actions(RemoteButton::Back).single,
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Delete],
                },
            },
            "其它按键必须照常加载"
        );

        store
            .save_button_mappings(loaded)
            .expect("加载成功的配置必须能保存");
        let persisted: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            persisted["actions"]["ok"]["single"]["type"].as_str(),
            Some("shortcut"),
            "坏槽位原文必须写回"
        );
        assert_eq!(
            persisted["actions"]["ok"]["holdRepeat"].as_str(),
            Some("triple"),
            "无法识别的开关值也必须保留"
        );
        assert_eq!(
            persisted["actions"]["back"]["single"]["type"].as_str(),
            Some("shortcut")
        );
        let _ = std::fs::remove_dir_all(base);
    }

    /// 磁盘上保留的非法开关原文（如 holdRepeat:"triple"）不得覆盖用户
    /// 随后设置的有效值：保存前合并 extras 时当前选择优先（评审回归）。
    #[test]
    fn save_prefers_new_valid_switch_over_preserved_invalid_raw() {
        use sayall_windows::raw_input::RemoteButton;
        use sayall_windows::send_input::ButtonTrigger;

        let base = mapping_test_dir("switch-raw-merge");
        let store = SettingsStore::new(base.join("app-settings.json"));
        let path = store.button_mappings_path();
        let disk = r#"{"schemaVersion":7,"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"},"holdRepeat":"triple"}}}"#;
        std::fs::write(&path, disk).unwrap();

        let mut mappings = store.load_button_mappings().unwrap();
        // 用户随后在界面把「按住连续触发」设为单击。
        mappings
            .actions
            .get_mut(&RemoteButton::Back)
            .unwrap()
            .hold_repeat = Some(ButtonTrigger::Single);
        store.save_button_mappings(mappings).unwrap();

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved["actions"]["back"]["holdRepeat"].as_str(),
            Some("single"),
            "有效值必须覆盖磁盘上的非法原文"
        );
        assert_eq!(
            store
                .load_button_mappings()
                .unwrap()
                .actions(RemoteButton::Back)
                .hold_repeat,
            Some(ButtonTrigger::Single),
            "回读仍必须是用户设置的值"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    /// 未知按键（更高版本新增）经界面往返保存不丢：即使调用方没带
    /// unparsed_actions，保存前也会从磁盘合并回来。
    #[test]
    fn save_merges_unknown_buttons_from_disk() {
        let base = mapping_test_dir("merge-unknown-button");
        let store = SettingsStore::new(base.join("app-settings.json"));
        let path = store.button_mappings_path();
        let original = r#"{"schemaVersion":9,"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}},"air_mouse":{"single":{"type":"future_action"},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#;
        std::fs::write(&path, original).unwrap();

        let mut loaded = store.load_button_mappings().unwrap();
        assert_eq!(loaded.unparsed_actions.len(), 1);
        // 模拟界面没有把未知条目带回来。
        loaded.unparsed_actions.clear();
        store.save_button_mappings(loaded).unwrap();

        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            saved["actions"]["air_mouse"]["single"]["type"].as_str(),
            Some("future_action"),
            "未知按键必须从磁盘合并回来"
        );
        assert_eq!(
            saved["actions"]["back"]["single"]["type"].as_str(),
            Some("shortcut")
        );
        let _ = std::fs::remove_dir_all(base);
    }

    /// 更高版本文件的版本备份不能只依赖加载时那一次复制：保存前必须再确认
    /// 一次（加载时可能因权限/磁盘暂时失败），否则默认值保存会丢掉原文件。
    #[test]
    fn save_ensures_version_backup_even_without_load() {
        let base = mapping_test_dir("save-version-backup");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = store.button_mappings_path();
        let newer = r#"{"schemaVersion":10,"enabled":true,"actions":{"up":{"single":{"type":"future_action"},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#;
        std::fs::write(&path, newer).unwrap();
        let backup = path.with_extension("json.v10.bak");
        let _ = std::fs::remove_file(&backup);

        store
            .save_button_mappings(ButtonMappings::default())
            .expect("保存前必须能补出版本备份");

        assert_eq!(std::fs::read_to_string(&backup).unwrap(), newer);
        let saved: ButtonMappings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.schema_version, 10, "普通保存不得把版本降级");

        let _ = std::fs::remove_dir_all(base);
    }

    /// 损坏或校验失败的映射文件同样不能被默认值静默覆盖；先留时间戳备份，
    /// 再拒绝普通保存。显式「恢复默认 / 导入配置」走 force 路径。
    #[test]
    fn save_refuses_to_overwrite_corrupt_button_mappings_and_backs_it_up() {
        let base = mapping_test_dir("save-corrupt");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = store.button_mappings_path();
        let corrupt = "{ this is not json";
        std::fs::write(&path, corrupt).unwrap();

        assert!(store.load_button_mappings().is_err());
        assert!(store
            .save_button_mappings(ButtonMappings::default())
            .is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);
        let backup = unreadable_backup(&path).expect("损坏文件必须先留时间戳备份");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), corrupt);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 非 UTF-8 文件同样不能覆盖；先留备份，再拒绝普通保存。
    #[test]
    fn save_refuses_to_overwrite_non_utf8_button_mappings() {
        let base = mapping_test_dir("save-non-utf8");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = store.button_mappings_path();
        let corrupt = [0xff_u8, 0xfe, 0x00, 0x7b];
        std::fs::write(&path, corrupt).unwrap();

        assert!(store
            .save_button_mappings(ButtonMappings::default())
            .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), corrupt);
        let backup = unreadable_backup(&path).expect("非 UTF-8 文件必须先留备份");
        assert_eq!(std::fs::read(backup).unwrap(), corrupt);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 同一个读不出的文件反复保存失败时只保留一份内容相同的备份，避免用户在
    /// 按键页反复操作导致备份无限堆积。
    #[test]
    fn repeated_failed_saves_reuse_the_same_unreadable_backup() {
        let base = mapping_test_dir("save-corrupt-twice");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = store.button_mappings_path();
        std::fs::write(&path, "{ still not json").unwrap();

        assert!(store
            .save_button_mappings(ButtonMappings::default())
            .is_err());
        assert!(store
            .save_button_mappings(ButtonMappings::default())
            .is_err());
        let backups = std::fs::read_dir(&base)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("button-mappings.json.unreadable-"))
            })
            .count();
        assert_eq!(backups, 1, "内容相同的读不出文件只应留一份备份");

        let _ = std::fs::remove_dir_all(base);
    }

    /// 被截断成空文件时没有内容可丢：按缺失处理，允许正常保存恢复。
    #[test]
    fn empty_button_mappings_file_is_treated_as_missing_for_writes() {
        let base = mapping_test_dir("save-empty");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = store.button_mappings_path();
        std::fs::write(&path, "").unwrap();

        let saved = store
            .save_button_mappings(ButtonMappings::default())
            .expect("空文件应允许保存恢复");
        assert_eq!(saved.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);
        let on_disk: ButtonMappings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);

        let _ = std::fs::remove_dir_all(base);
    }

    /// 2026-12-07：结构版本 < 8 的加载迁移——映射总开关恒 true；
    /// 旧版逐键清键集合（`replace`）随 Helper 退役不再迁移。
    #[test]
    fn load_migrates_legacy_schema_to_always_enabled_mappings() {
        let base = mapping_test_dir("replace-migration");
        let store = SettingsStore::new(base.join("settings.json"));
        std::fs::write(
            store.button_mappings_path(),
            r#"{"schemaVersion":7,"enabled":false,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#,
        )
        .unwrap();

        let loaded = store.load_button_mappings().unwrap();
        assert!(loaded.enabled, "总开关取消后加载迁移恒 true");
        assert_eq!(loaded.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);
        assert!(
            loaded.replace.is_empty(),
            "旧清键集合不再迁移（单响应由 D2 负责）"
        );
        assert!(matches!(
            loaded
                .actions
                .get(&sayall_windows::raw_input::RemoteButton::Back),
            Some(_)
        ));

        let _ = std::fs::remove_dir_all(base);
    }

    /// 「自定义按键」与这台电脑的系统授权绑定，不随配置文件迁移：导入清空 replace。
    #[test]
    fn import_clears_per_button_replace() {
        let base = mapping_test_dir("import-replace");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = base.join("import.json");
        std::fs::write(
            &path,
            r#"{"formatVersion":1,"buttonMappings":{"schemaVersion":8,"enabled":true,"replace":["ok"],"actions":{}}}"#,
        )
        .unwrap();
        let result = store.import_personalized_configuration(&path).unwrap();
        let PersonalizedImportResult::Imported(outcome) = result else {
            panic!("旧版文件必须可导入");
        };
        assert!(
            outcome.button_mappings.replace.is_empty(),
            "导入不携带逐键清键意图"
        );
        assert!(outcome.button_mappings.enabled);
        let _ = std::fs::remove_dir_all(base);
    }

    /// 显式重置/导入是用户主动覆盖：允许替换读不出的文件，但同样先留备份。
    #[test]
    fn explicit_replace_can_overwrite_unreadable_button_mappings_after_backup() {
        let base = mapping_test_dir("replace-newer");
        let store = SettingsStore::new(base.join("settings.json"));
        let path = store.button_mappings_path();
        let corrupt = "{ still not json";
        std::fs::write(&path, corrupt).unwrap();
        assert!(store.load_button_mappings().is_err());

        store
            .replace_button_mappings(ButtonMappings::default())
            .expect("显式重置必须能恢复可用状态");
        let saved: ButtonMappings =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.schema_version, BUTTON_MAPPINGS_SCHEMA_VERSION);
        let backup = unreadable_backup(&path).expect("覆盖前必须留时间戳备份");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), corrupt);

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn export_preserves_unknown_actions_and_known_action_extras() {
        let base = std::env::temp_dir().join("sayall-button-mappings-export-forward");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(base.join("app-settings.json"));
        std::fs::write(
            store.button_mappings_path(),
            r#"{"schemaVersion":9,"enabled":true,"actions":{"up":{"single":{"type":"future_action","nested":{"keep":true}},"double":{"type":"disabled"},"long":{"type":"disabled"}},"down":{"single":{"type":"shortcut","chord":{"keys":["delete"]},"futureActionField":1},"double":{"type":"disabled"},"long":{"type":"disabled"}}},"futureTopLevel":"keep"}"#,
        )
        .unwrap();

        let target = base.join("export.json");
        store.export_personalized_configuration(&target).unwrap();
        let exported: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        let buttons = &exported["buttonMappings"];
        assert_eq!(buttons["schemaVersion"].as_u64(), Some(9));
        assert_eq!(
            buttons["actions"]["up"]["single"]["type"].as_str(),
            Some("future_action")
        );
        assert_eq!(
            buttons["actions"]["up"]["single"]["nested"]["keep"].as_bool(),
            Some(true)
        );
        assert_eq!(
            buttons["actions"]["down"]["single"]["futureActionField"].as_u64(),
            Some(1)
        );
        assert_eq!(buttons["futureTopLevel"].as_str(), Some("keep"));

        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn export_migrates_legacy_hold_repeat_like_load_and_import() {
        let base = std::env::temp_dir().join("sayall-button-mappings-export-migrate");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let store = SettingsStore::new(base.join("app-settings.json"));
        std::fs::write(
            store.button_mappings_path(),
            r#"{"enabled":true,"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["delete"]}},"double":{"type":"disabled"},"long":{"type":"disabled"}}}}"#,
        )
        .unwrap();

        let target = base.join("export.json");
        store.export_personalized_configuration(&target).unwrap();
        let exported = std::fs::read_to_string(&target).unwrap();
        assert!(
            exported.contains("\"holdRepeat\": \"single\""),
            "导出必须与加载/导入同一迁移口径：{exported}"
        );
        assert!(
            exported.contains(&format!(
                "\"schemaVersion\": {}",
                sayall_windows::send_input::BUTTON_MAPPINGS_SCHEMA_VERSION
            )),
            "导出统一写当前结构版本：{exported}"
        );

        let _ = std::fs::remove_dir_all(base);
    }
}
