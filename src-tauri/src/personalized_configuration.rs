//! 个性化配置文件的跨平台格式。
//!
//! 公共核心是 Mac 端 `PersonalizedConfiguration`（`formatVersion: 1`，见
//! Mac 仓库 `Sources/RemoteMic/AppSettings.swift`）。Windows 导出时同时写入
//! Mac 能直接导入的核心字段与两份 Windows 扩展：
//!
//! - `buttonMappings`：Windows 原生按键映射（当前活动设备/单设备兼容字段）；
//!   旧版 Windows 导入本文件时忽略未知字段、仍能恢复按键配置；
//! - `deviceButtonMappings`：多遥控器的按设备映射（键 = BLE 地址 token）。
//!   旧版 Windows 与 Mac 都会忽略该未知键；新版 Windows 导入时用它恢复全部
//!   遥控器映射，旧文件缺少该字段时仍按 `buttonMappings` 恢复活动设备；
//! - `windows`：Windows 平台独有设置（音频端点、外观、图标、登录启动等）。
//!
//! Mac 的 JSONDecoder 会忽略未知键，因此同一份文件两端都能导入：Mac 只读核心，
//! Windows 优先读 `buttonMappings`（保真），缺失时从 Mac 核心字段自动转换。
//!
//! 兼容基线：
//! - 旧版 Windows 文件（只有 `formatVersion` + `buttonMappings`）继续可导入；
//! - 新文件保留 `buttonMappings` 键，旧版 Windows 构建（serde 忽略未知字段）
//!   仍能导入按键映射部分；
//! - 从 Mac 导入时逐条转换，无法转换的条目跳过并给用户摘要（不整份拒收）。

use std::collections::BTreeMap;

use sayall_core::{
    normalize_gain_db, sanitize_allowed_transcript_applications, AllowedTranscriptApplication,
    AppIconIdentifier, AppLanguage, AppSettings, ThemePreference, VoiceInputTool,
};
use sayall_windows::raw_input::RemoteButton;
use sayall_windows::send_input::{
    ButtonAction, ButtonActions, ButtonMappings, KeyChord, KeyCode, ScrollDirection,
    BUTTON_MAPPINGS_SCHEMA_VERSION,
};
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;
pub const MAX_IMPORT_BYTES: u64 = 1024 * 1024;

/// 文档级失败：与 Mac 的 `AppConfigurationError` 同口径——版本未知或文档级数值
/// 不可信时整份拒收，其余问题逐条丢弃。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalizedConfigurationError {
    UnsupportedVersion,
    InvalidFile,
}

/// 导入后需要让用户知道的「已跳过」摘要。`code` 是稳定标识，界面负责本地化。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportNotice {
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

impl ImportNotice {
    fn new(code: &'static str) -> Self {
        Self { code, count: None }
    }

    fn with_count(code: &'static str, count: u32) -> Self {
        Self {
            code,
            count: Some(count),
        }
    }
}

pub const NOTICE_AUDIO_DEVICE: &str = "audio_device";
pub const NOTICE_CUSTOM_APPLICATIONS: &str = "custom_applications";
pub const NOTICE_VOICE_KEY_SETTINGS: &str = "voice_key_settings";
pub const NOTICE_UNSUPPORTED_ACTIONS: &str = "unsupported_actions";
pub const NOTICE_MAPPINGS_DISABLED: &str = "mappings_disabled";

/// 导入文件里被采纳的设置项（`None` = 文件没带该项，保持本机现值）。
#[derive(Debug, Clone, Default)]
pub struct SettingAdoption {
    pub gain_db: Option<f32>,
    pub application_language: Option<AppLanguage>,
    pub open_window_at_launch: Option<bool>,
    pub check_prerelease_updates: Option<bool>,
    /// Windows 扩展段的音频端点 `(id, name)`；Mac 核心的 CoreAudio UID 不可用。
    pub audio_endpoint: Option<(String, String)>,
    pub theme_preference: Option<ThemePreference>,
    pub app_icon: Option<AppIconIdentifier>,
    pub launch_at_login: Option<bool>,
    pub voice_input_tool: Option<VoiceInputTool>,
    pub auto_switch_input_method_enabled: Option<bool>,
    pub auto_switch_input_method_target: Option<String>,
    pub auto_switch_input_method_restore: Option<bool>,
    pub lock_mapping_selection: Option<bool>,
    pub local_transcript_history_enabled: Option<bool>,
    pub local_original_audio_recording_enabled: Option<bool>,
    /// 旧备份缺少该字段时按空允许列表处理（默认拒绝，对齐 Mac）。
    pub local_transcript_allowed_applications: Option<Vec<AllowedTranscriptApplication>>,
}

/// 文件里的按键映射来源。`Legacy` 需要走与本地加载相同的旧结构迁移；
/// `Converted` 已经由 Mac 字段转换并自校验。
#[derive(Debug, Clone)]
pub enum ImportedMappings {
    Legacy(ButtonMappings),
    Converted(ButtonMappings),
}

#[derive(Debug, Clone)]
pub struct ParsedPersonalizedConfiguration {
    pub adoption: SettingAdoption,
    pub notices: Vec<ImportNotice>,
    pub mappings: ImportedMappings,
    /// 多遥控器：按 BLE 地址 token 保存的映射（旧文件为空）。
    pub device_mappings: BTreeMap<String, ButtonMappings>,
}

// ===== 文件结构 =====

/// 导出文件结构。Mac 核心字段在这里是**必填**（Mac 导入时缺了会整份拒收）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalizedConfigurationFile {
    pub format_version: u32,
    // === Mac 公共核心 ===
    #[serde(rename = "gainDB")]
    pub gain_db: f64,
    #[serde(rename = "selectedAudioDeviceUID")]
    pub selected_audio_device_uid: String,
    pub custom_mapping_enabled: bool,
    pub button_bindings: BTreeMap<String, String>,
    pub button_shortcuts: BTreeMap<String, MacKeyboardShortcut>,
    #[serde(
        rename = "buttonApplicationProfileIDs",
        skip_serializing_if = "Option::is_none"
    )]
    pub button_application_profile_ids: Option<BTreeMap<String, String>>,
    pub secondary_button_bindings: BTreeMap<String, BTreeMap<String, MacConfiguredButtonAction>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button_rapid_press_enabled: Option<BTreeMap<String, bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_application_profiles: Option<serde_json::Value>,
    pub application_language: String,
    pub show_dock_icon: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_status_bar_icon: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_main_window_at_launch: Option<bool>,
    #[serde(
        rename = "checksForPreReleaseUpdates",
        skip_serializing_if = "Option::is_none"
    )]
    pub checks_for_prerelease_updates: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experimental_continuous_recording_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_fn_tap_mode_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_key_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continuous_recording_power_binding_backup: Option<serde_json::Value>,
    // === Windows 扩展 ===
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button_mappings: Option<ButtonMappings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_button_mappings: Option<BTreeMap<String, ButtonMappings>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<WindowsPlatformSettings>,
}

/// 导入解码用的宽容结构：旧版 Windows 文件只有 `buttonMappings`，没有 Mac
/// 核心字段；是否「Mac 核心文件」由解析层按 `buttonMappings` 是否存在判定。
///
/// 有些字段只要求能解码、不参与转换（例如 `showDockIcon`、Mac 的按键档案表），
/// 保留它们是为了让完整形状的 Mac 文件整体通过结构校验。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct PersonalizedConfigurationWire {
    format_version: u32,
    #[serde(default, rename = "gainDB")]
    gain_db: Option<f64>,
    #[serde(default, rename = "selectedAudioDeviceUID")]
    selected_audio_device_uid: Option<String>,
    #[serde(default)]
    custom_mapping_enabled: Option<bool>,
    #[serde(default)]
    button_bindings: Option<BTreeMap<String, String>>,
    #[serde(default)]
    button_shortcuts: Option<BTreeMap<String, MacKeyboardShortcut>>,
    #[serde(default, rename = "buttonApplicationProfileIDs")]
    button_application_profile_ids: Option<BTreeMap<String, String>>,
    #[serde(default)]
    secondary_button_bindings:
        Option<BTreeMap<String, BTreeMap<String, MacConfiguredButtonAction>>>,
    #[serde(default)]
    button_rapid_press_enabled: Option<BTreeMap<String, bool>>,
    #[serde(default)]
    custom_application_profiles: Option<serde_json::Value>,
    #[serde(default)]
    application_language: Option<String>,
    #[serde(default)]
    show_dock_icon: Option<bool>,
    #[serde(default)]
    show_status_bar_icon: Option<bool>,
    #[serde(default)]
    open_main_window_at_launch: Option<bool>,
    #[serde(default, rename = "checksForPreReleaseUpdates")]
    checks_for_prerelease_updates: Option<bool>,
    #[serde(default)]
    experimental_continuous_recording_enabled: Option<bool>,
    #[serde(default)]
    voice_fn_tap_mode_enabled: Option<bool>,
    #[serde(default)]
    voice_key_mode: Option<String>,
    #[serde(default)]
    continuous_recording_power_binding_backup: Option<serde_json::Value>,
    #[serde(default)]
    button_mappings: Option<ButtonMappings>,
    #[serde(default)]
    device_button_mappings: Option<serde_json::Value>,
    #[serde(default)]
    windows: Option<WindowsPlatformSettings>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacKeyboardShortcut {
    pub key_code: u16,
    pub modifier_flags_raw_value: u64,
    pub key_label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacConfiguredButtonAction {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<MacKeyboardShortcut>,
    #[serde(
        default,
        rename = "applicationProfileID",
        skip_serializing_if = "Option::is_none"
    )]
    pub application_profile_id: Option<String>,
}

/// Windows 平台独有设置。全部可选：缺省 = 保持本机现值；
/// 认不出的枚举值同样按缺省处理（宽容读取，不让一个陌生值拖垮整份文件）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowsPlatformSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_endpoint_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_endpoint_name: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub theme_preference: Option<ThemePreference>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub app_icon: Option<AppIconIdentifier>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_at_login: Option<bool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub voice_input_tool: Option<VoiceInputTool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub auto_switch_input_method_enabled: Option<bool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub auto_switch_input_method_target: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_option"
    )]
    pub auto_switch_input_method_restore: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_mapping_selection: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_transcript_history_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_original_audio_recording_enabled: Option<bool>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_allowed_applications"
    )]
    pub local_transcript_allowed_applications: Option<Vec<AllowedTranscriptApplication>>,
}

fn lenient_option<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: serde::de::DeserializeOwned,
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// 允许列表逐条宽容读取：单条字段类型错误只丢弃该条，不让整份配置导入失败。
fn lenient_allowed_applications<'de, D>(
    deserializer: D,
) -> Result<Option<Vec<AllowedTranscriptApplication>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.map(|value| match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value::<AllowedTranscriptApplication>(item).ok())
            .collect(),
        _ => Vec::new(),
    }))
}

// ===== 导出（Windows 状态 → 文件） =====

pub struct ExportOutcome {
    pub file: PersonalizedConfigurationFile,
    /// 无法转换成 Mac 语义的按键动作数（只进日志，不打扰用户）。
    pub unconvertible_actions: u32,
}

pub fn build_export(settings: &AppSettings, mappings: &ButtonMappings) -> ExportOutcome {
    build_export_with_devices(settings, mappings, &BTreeMap::new())
}

pub fn build_export_with_devices(
    settings: &AppSettings,
    mappings: &ButtonMappings,
    device_mappings: &BTreeMap<String, ButtonMappings>,
) -> ExportOutcome {
    let mut converter = MacConverter::default();
    for (button, actions) in &mappings.actions {
        let Some(name) = mac_button_name(*button) else {
            continue;
        };
        if let Some(converted) = converter.configured_action(&actions.single) {
            converter
                .button_bindings
                .insert(name.to_owned(), converted.action);
            if let Some(shortcut) = converted.shortcut {
                converter.button_shortcuts.insert(name.to_owned(), shortcut);
            }
        }
        for (trigger_name, action) in [
            ("doubleClick", &actions.double),
            ("longPress", &actions.long),
        ] {
            if matches!(action, ButtonAction::Disabled) {
                continue;
            }
            if let Some(converted) = converter.configured_action(action) {
                converter
                    .secondary_button_bindings
                    .entry(name.to_owned())
                    .or_default()
                    .insert(
                        trigger_name.to_owned(),
                        MacConfiguredButtonAction {
                            action: converted.action,
                            shortcut: converted.shortcut,
                            application_profile_id: None,
                        },
                    );
            }
        }
    }

    let windows = WindowsPlatformSettings {
        audio_endpoint_id: settings.audio_endpoint_id.clone(),
        audio_endpoint_name: settings.audio_endpoint_name.clone(),
        theme_preference: Some(settings.theme_preference),
        app_icon: Some(settings.app_icon),
        launch_at_login: Some(settings.launch_at_login),
        voice_input_tool: settings.voice_input_tool,
        auto_switch_input_method_enabled: Some(settings.auto_switch_input_method_enabled),
        auto_switch_input_method_target: settings.auto_switch_input_method_target.clone(),
        auto_switch_input_method_restore: Some(settings.auto_switch_input_method_restore),
        lock_mapping_selection: Some(settings.lock_mapping_selection),
        local_transcript_history_enabled: Some(settings.local_transcript_history_enabled),
        local_original_audio_recording_enabled: Some(
            settings.local_original_audio_recording_enabled,
        ),
        local_transcript_allowed_applications: Some(
            settings.local_transcript_allowed_applications.clone(),
        ),
    };

    ExportOutcome {
        file: PersonalizedConfigurationFile {
            format_version: FORMAT_VERSION,
            gain_db: f64::from(normalize_gain_db(settings.gain_db)),
            // Windows 音频端点 ID 与 CoreAudio UID 不同命名空间：留空让 Mac
            // 回退系统默认输出；端点本身放在 windows 段里保真。
            selected_audio_device_uid: String::new(),
            custom_mapping_enabled: true,
            button_bindings: converter.button_bindings,
            button_shortcuts: converter.button_shortcuts,
            button_application_profile_ids: None,
            secondary_button_bindings: converter.secondary_button_bindings,
            button_rapid_press_enabled: None,
            custom_application_profiles: None,
            application_language: language_token(settings.application_language).to_owned(),
            show_dock_icon: true,
            show_status_bar_icon: None,
            open_main_window_at_launch: Some(settings.open_window_at_launch),
            checks_for_prerelease_updates: Some(settings.check_prerelease_updates),
            experimental_continuous_recording_enabled: None,
            voice_fn_tap_mode_enabled: None,
            voice_key_mode: None,
            continuous_recording_power_binding_backup: None,
            button_mappings: Some(mappings.clone()),
            device_button_mappings: (!device_mappings.is_empty()).then(|| device_mappings.clone()),
            windows: Some(windows),
        },
        unconvertible_actions: converter.unconvertible_actions,
    }
}

struct ConvertedAction {
    action: String,
    shortcut: Option<MacKeyboardShortcut>,
}

#[derive(Default)]
struct MacConverter {
    button_bindings: BTreeMap<String, String>,
    button_shortcuts: BTreeMap<String, MacKeyboardShortcut>,
    secondary_button_bindings: BTreeMap<String, BTreeMap<String, MacConfiguredButtonAction>>,
    unconvertible_actions: u32,
}

impl MacConverter {
    fn configured_action(&mut self, action: &ButtonAction) -> Option<ConvertedAction> {
        // 崩溃红线：任何输入都只允许返回值，不允许 panic（此处不再用
        // unreachable! —— 即使上游判定变化也必须安全降级）。
        let converted = match action {
            ButtonAction::Disabled => Some(ConvertedAction {
                action: "disabled".to_owned(),
                shortcut: None,
            }),
            ButtonAction::Shortcut { chord } => {
                // 先尝试折叠成 Mac 的语义动作（复制/粘贴/方向键等），
                // 不能折叠时保留为自定义快捷键。
                if let Some(semantic) = semantic_action_for_chord(chord) {
                    Some(ConvertedAction {
                        action: semantic.to_owned(),
                        shortcut: None,
                    })
                } else {
                    chord_to_mac_shortcut(chord).map(|shortcut| ConvertedAction {
                        action: "customShortcut".to_owned(),
                        shortcut: Some(shortcut),
                    })
                }
            }
            ButtonAction::OpenApp { target } => {
                open_app_target_to_mac(target).map(|action| ConvertedAction {
                    action: action.to_owned(),
                    shortcut: None,
                })
            }
            ButtonAction::FocusInput => Some(ConvertedAction {
                action: "focusInput".to_owned(),
                shortcut: None,
            }),
            ButtonAction::Scroll { direction, .. } => Some(ConvertedAction {
                action: match direction {
                    ScrollDirection::Up => "scrollUp",
                    ScrollDirection::Down => "scrollDown",
                }
                .to_owned(),
                shortcut: None,
            }),
            ButtonAction::AppSwitcher => Some(ConvertedAction {
                action: "appSwitcher".to_owned(),
                shortcut: None,
            }),
            ButtonAction::ToggleDarkMode => Some(ConvertedAction {
                action: "toggleDarkMode".to_owned(),
                shortcut: None,
            }),
            ButtonAction::PageUp => Some(ConvertedAction {
                action: "scrollUp".to_owned(),
                shortcut: None,
            }),
            ButtonAction::PageDown => Some(ConvertedAction {
                action: "scrollDown".to_owned(),
                shortcut: None,
            }),
            // 鼠标、组合动作、常用语面板、滚到顶/底在 Mac 的按键动作里没有对应项。
            ButtonAction::MouseClick { .. }
            | ButtonAction::MouseMove { .. }
            | ButtonAction::RunMacro { .. }
            | ButtonAction::OpenCommonPhrases
            | ButtonAction::ScrollToTop
            | ButtonAction::ScrollToBottom
            | ButtonAction::Unsupported(_) => None,
        };
        if converted.is_none() {
            self.unconvertible_actions += 1;
        }
        converted
    }
}

fn mac_button_name(button: RemoteButton) -> Option<&'static str> {
    Some(match button {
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
        RemoteButton::VolumeMute => "mute",
        RemoteButton::VolumeUp => "volume_up",
        RemoteButton::VolumeDown => "volume_down",
        RemoteButton::Youtube => "youtube",
        RemoteButton::Netflix => "netflix",
        RemoteButton::Input => "input",
    })
}

fn open_app_target_to_mac(target: &str) -> Option<&'static str> {
    Some(match target {
        "sayall" => "openRemoteMic",
        "wechat" => "openWeChat",
        "netease_music" => "openNeteaseMusic",
        "chrome" => "openChrome",
        "claude" => "openClaude",
        "cursor" => "openCursor",
        _ => return None,
    })
}

fn language_token(language: AppLanguage) -> &'static str {
    match language {
        AppLanguage::System => "system",
        AppLanguage::SimplifiedChinese => "zh-Hans",
        AppLanguage::English => "en",
    }
}

// ===== 导入（文件 → Windows 状态） =====

pub fn parse_import(
    data: &[u8],
) -> Result<ParsedPersonalizedConfiguration, PersonalizedConfigurationError> {
    // 先读版本、再解码：旧版 Windows 文件（只有 buttonMappings）没有 Mac 核心
    // 字段，不能因为缺字段就当成结构损坏；而未知版本必须先得到「不支持版本」
    // 的结论（Mac 同口径，界面文案不同）。
    let value: serde_json::Value =
        serde_json::from_slice(data).map_err(|_| PersonalizedConfigurationError::InvalidFile)?;
    match value
        .get("formatVersion")
        .and_then(serde_json::Value::as_u64)
    {
        Some(version) if version == u64::from(FORMAT_VERSION) => {}
        Some(_) => return Err(PersonalizedConfigurationError::UnsupportedVersion),
        None => return Err(PersonalizedConfigurationError::InvalidFile),
    }
    let file: PersonalizedConfigurationWire =
        serde_json::from_value(value).map_err(|_| PersonalizedConfigurationError::InvalidFile)?;

    let is_legacy_mapping_file = file.button_mappings.is_some();
    if !is_legacy_mapping_file {
        // Mac 核心文件：与 Mac 的 JSONDecoder 同样要求这些字段齐全。
        let has_core = file.gain_db.is_some()
            && file.custom_mapping_enabled.is_some()
            && file.button_bindings.is_some()
            && file.button_shortcuts.is_some()
            && file.secondary_button_bindings.is_some()
            && file.application_language.is_some();
        if !has_core {
            return Err(PersonalizedConfigurationError::InvalidFile);
        }
    }
    if let Some(gain_db) = file.gain_db {
        if !gain_db.is_finite() || !(0.0..=24.0).contains(&gain_db) {
            return Err(PersonalizedConfigurationError::InvalidFile);
        }
    }
    let language = file
        .application_language
        .as_deref()
        .map(parse_language)
        .transpose()?;
    let mut notices = Vec::new();

    let windows = file.windows.clone().unwrap_or_default();
    // Identifier/display bounds mirror the Mac importer: a device id or name that
    // long is corrupt or hostile, not a real endpoint; keep the local device.
    const MAX_AUDIO_ENDPOINT_ID: usize = 512;
    const MAX_AUDIO_ENDPOINT_NAME: usize = 512;
    let audio_endpoint = match (
        windows.audio_endpoint_id.clone(),
        windows.audio_endpoint_name.clone(),
    ) {
        (Some(id), name)
            if !id.trim().is_empty()
                && id.len() <= MAX_AUDIO_ENDPOINT_ID
                && name
                    .as_ref()
                    .is_none_or(|value| value.len() <= MAX_AUDIO_ENDPOINT_NAME) =>
        {
            let name = name.unwrap_or_else(|| id.clone());
            Some((id, name))
        }
        _ => None,
    };

    let adoption = SettingAdoption {
        gain_db: file
            .gain_db
            .map(|gain_db| normalize_gain_db(gain_db as f32)),
        application_language: language,
        open_window_at_launch: file.open_main_window_at_launch,
        check_prerelease_updates: file.checks_for_prerelease_updates,
        audio_endpoint,
        theme_preference: windows.theme_preference,
        app_icon: windows.app_icon,
        launch_at_login: windows.launch_at_login,
        voice_input_tool: windows.voice_input_tool,
        auto_switch_input_method_enabled: windows.auto_switch_input_method_enabled,
        auto_switch_input_method_target: windows
            .auto_switch_input_method_target
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty() && value.len() <= MAX_AUDIO_ENDPOINT_ID)
            .map(str::to_owned),
        auto_switch_input_method_restore: windows.auto_switch_input_method_restore,
        lock_mapping_selection: windows.lock_mapping_selection,
        local_transcript_history_enabled: windows.local_transcript_history_enabled,
        local_original_audio_recording_enabled: windows.local_original_audio_recording_enabled,
        // 旧备份没有该字段：按空允许列表处理，保持默认拒绝（对齐 Mac）。
        local_transcript_allowed_applications: Some(sanitize_allowed_transcript_applications(
            windows
                .local_transcript_allowed_applications
                .clone()
                .unwrap_or_default(),
        )),
    };

    if !is_legacy_mapping_file
        && file
            .selected_audio_device_uid
            .as_deref()
            .is_some_and(|uid| !uid.is_empty())
    {
        // Mac 文件带来的 CoreAudio UID 在本机没有意义；保留本机音频设备。
        notices.push(ImportNotice::new(NOTICE_AUDIO_DEVICE));
    }
    if let Some(profiles) = file.custom_application_profiles.as_ref() {
        if let Some(entries) = profiles.as_array() {
            if !entries.is_empty() {
                notices.push(ImportNotice::with_count(
                    NOTICE_CUSTOM_APPLICATIONS,
                    entries.len() as u32,
                ));
            }
        }
    }
    let voice_key_is_default = file
        .voice_key_mode
        .as_deref()
        .map_or(true, |mode| mode == "fn");
    if !voice_key_is_default || file.voice_fn_tap_mode_enabled.unwrap_or(false) {
        notices.push(ImportNotice::new(NOTICE_VOICE_KEY_SETTINGS));
    }

    let mappings = match file.button_mappings.clone() {
        Some(legacy) => ImportedMappings::Legacy(legacy),
        None => {
            let enabled = file.custom_mapping_enabled.unwrap_or(true);
            if !enabled {
                // Mac 端「自定义按键」总开关关闭：它的按键表不是当前生效行为，
                // 原样搬进 Windows 会让关闭状态的旧配置重新生效。
                notices.push(ImportNotice::new(NOTICE_MAPPINGS_DISABLED));
                ImportedMappings::Converted(ButtonMappings::default())
            } else {
                let (mappings, skipped) = convert_mac_mappings(&file);
                if skipped > 0 {
                    notices.push(ImportNotice::with_count(
                        NOTICE_UNSUPPORTED_ACTIONS,
                        skipped,
                    ));
                }
                ImportedMappings::Converted(mappings)
            }
        }
    };

    let device_mappings = parse_device_button_mappings(file.device_button_mappings.as_ref());

    Ok(ParsedPersonalizedConfiguration {
        adoption,
        notices,
        mappings,
        device_mappings,
    })
}

/// 多遥控器映射（`deviceButtonMappings`）逐条宽容读取：
/// token 必须是 12 位十六进制 BLE 地址（归一为小写），单条映射损坏只跳过该条。
fn parse_device_button_mappings(
    value: Option<&serde_json::Value>,
) -> BTreeMap<String, ButtonMappings> {
    const MAX_DEVICE_MAPPINGS: usize = 64;
    let Some(entries) = value.and_then(serde_json::Value::as_object) else {
        return BTreeMap::new();
    };
    let mut mappings = BTreeMap::new();
    for (raw_token, raw_mapping) in entries.iter().take(MAX_DEVICE_MAPPINGS) {
        let token = raw_token.trim().to_ascii_lowercase();
        if token.len() != 12 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        if let Ok(parsed) = serde_json::from_value::<ButtonMappings>(raw_mapping.clone()) {
            mappings.insert(token, parsed);
        }
    }
    mappings
}

fn parse_language(token: &str) -> Result<AppLanguage, PersonalizedConfigurationError> {
    match token {
        "system" => Ok(AppLanguage::System),
        "zh-Hans" => Ok(AppLanguage::SimplifiedChinese),
        "en" => Ok(AppLanguage::English),
        _ => Err(PersonalizedConfigurationError::InvalidFile),
    }
}

/// Mac 核心字段 → Windows 按键映射。返回无法转换的动作数（用于用户摘要）。
fn convert_mac_mappings(file: &PersonalizedConfigurationWire) -> (ButtonMappings, u32) {
    let empty_bindings = BTreeMap::new();
    let button_bindings = file.button_bindings.as_ref().unwrap_or(&empty_bindings);
    let empty_shortcuts = BTreeMap::new();
    let button_shortcuts = file.button_shortcuts.as_ref().unwrap_or(&empty_shortcuts);
    let empty_secondary = BTreeMap::new();
    let secondary_button_bindings = file
        .secondary_button_bindings
        .as_ref()
        .unwrap_or(&empty_secondary);
    let mut mappings = ButtonMappings {
        schema_version: BUTTON_MAPPINGS_SCHEMA_VERSION,
        enabled: true,
        ..ButtonMappings::default()
    };
    let mut skipped = 0u32;

    for (button_name, action_name) in button_bindings {
        let Some(button) = windows_button_for_mac_name(button_name) else {
            // Mac 有、Windows 遥控器没有的按键（播放/静音之外的 extra 键）：
            // 不算转换失败，静默忽略。
            continue;
        };
        let shortcut = button_shortcuts.get(button_name);
        match mac_action_to_windows(action_name, shortcut, &mut skipped) {
            Some(action) => {
                mappings.actions.entry(button).or_default().single = action;
            }
            None => {
                if !is_known_mac_action(action_name) {
                    // 更远版本的动作名：按无法转换计数，让用户知道有遗漏。
                    skipped += 1;
                }
            }
        }
    }

    for (button_name, triggers) in secondary_button_bindings {
        let Some(button) = windows_button_for_mac_name(button_name) else {
            continue;
        };
        for (trigger_name, configured) in triggers {
            let slot = match trigger_name.as_str() {
                "singleClick" => Slot::Single,
                "doubleClick" => Slot::Double,
                "longPress" => Slot::Long,
                _ => continue,
            };
            match mac_action_to_windows(
                &configured.action,
                configured.shortcut.as_ref(),
                &mut skipped,
            ) {
                Some(action) => {
                    let actions = mappings.actions.entry(button).or_default();
                    match slot {
                        Slot::Single => actions.single = action,
                        Slot::Double => actions.double = action,
                        Slot::Long => actions.long = action,
                    }
                }
                None => {
                    if !is_known_mac_action(&configured.action) {
                        skipped += 1;
                    }
                }
            }
        }
    }

    // 三个槽位都还是默认值的按键不写入，保持文件与状态的最小形状。
    mappings
        .actions
        .retain(|_, actions| *actions != ButtonActions::default());
    (mappings, skipped)
}

#[derive(Clone, Copy)]
enum Slot {
    Single,
    Double,
    Long,
}

fn windows_button_for_mac_name(name: &str) -> Option<RemoteButton> {
    Some(match name {
        "power" => RemoteButton::Power,
        "up" => RemoteButton::Up,
        "left" => RemoteButton::Left,
        "ok" => RemoteButton::Ok,
        "right" => RemoteButton::Right,
        "down" => RemoteButton::Down,
        "back" => RemoteButton::Back,
        "volume_up" => RemoteButton::VolumeUp,
        "home" => RemoteButton::Home,
        "volume_down" => RemoteButton::VolumeDown,
        "menu" => RemoteButton::Menu,
        "tv" => RemoteButton::Tv,
        "youtube" => RemoteButton::Youtube,
        "netflix" => RemoteButton::Netflix,
        "input" => RemoteButton::Input,
        // Mac 把静音键命名为 `mute`，Windows 叫 `volume_mute`。
        "mute" => RemoteButton::VolumeMute,
        "play_pause" => return None,
        _ => return None,
    })
}

fn is_known_mac_action(name: &str) -> bool {
    matches!(
        name,
        "disabled"
            | "escape"
            | "returnKey"
            | "commandReturn"
            | "shiftReturn"
            | "commandCopy"
            | "commandPaste"
            | "commandClose"
            | "commandQuit"
            | "commandCut"
            | "commandSelectAll"
            | "commandUndo"
            | "commandRedo"
            | "commandFind"
            | "commandSave"
            | "commandDelete"
            | "arrowUp"
            | "arrowDown"
            | "arrowLeft"
            | "arrowRight"
            | "scrollUp"
            | "scrollDown"
            | "deleteBackward"
            | "showDesktop"
            | "contextMenu"
            | "appSwitcher"
            | "toggleDarkMode"
            | "volumeUp"
            | "volumeDown"
            | "volumeMute"
            | "playPause"
            | "previousCommandLeft"
            | "nextCommandRight"
            | "customShortcut"
            | "focusInput"
            | "openCustomApplication"
            | "toggleLongRecording"
            | "openRemoteMic"
            | "openCodex"
            | "openClaude"
            | "openCmux"
            | "openWeChat"
            | "openCursor"
            | "openXcode"
            | "openSlack"
            | "openWeCom"
            | "openNeteaseMusic"
            | "openChrome"
            | "openSafari"
            | "openZed"
    )
}

fn mac_action_to_windows(
    name: &str,
    shortcut: Option<&MacKeyboardShortcut>,
    skipped: &mut u32,
) -> Option<ButtonAction> {
    let chord = |keys: &[KeyCode]| ButtonAction::Shortcut {
        chord: KeyChord {
            keys: keys.to_vec(),
        },
    };
    Some(match name {
        "disabled" => ButtonAction::Disabled,
        "escape" => chord(&[KeyCode::Escape]),
        "returnKey" => chord(&[KeyCode::Enter]),
        // Mac 的 Command ≈ Windows 的 Ctrl：命令键类动作按语义平移。
        "commandReturn" => chord(&[KeyCode::Control, KeyCode::Enter]),
        "shiftReturn" => chord(&[KeyCode::Shift, KeyCode::Enter]),
        "commandCopy" => chord(&[KeyCode::Control, KeyCode::C]),
        "commandPaste" => chord(&[KeyCode::Control, KeyCode::V]),
        "commandClose" => chord(&[KeyCode::Control, KeyCode::W]),
        "commandQuit" => chord(&[KeyCode::Control, KeyCode::Q]),
        "commandCut" => chord(&[KeyCode::Control, KeyCode::X]),
        "commandSelectAll" => chord(&[KeyCode::Control, KeyCode::A]),
        "commandUndo" => chord(&[KeyCode::Control, KeyCode::Z]),
        "commandRedo" => chord(&[KeyCode::Control, KeyCode::Shift, KeyCode::Z]),
        "commandFind" => chord(&[KeyCode::Control, KeyCode::F]),
        "commandSave" => chord(&[KeyCode::Control, KeyCode::S]),
        "commandDelete" => chord(&[KeyCode::Control, KeyCode::Delete]),
        "arrowUp" => chord(&[KeyCode::Up]),
        "arrowDown" => chord(&[KeyCode::Down]),
        "arrowLeft" => chord(&[KeyCode::Left]),
        "arrowRight" => chord(&[KeyCode::Right]),
        "scrollUp" => ButtonAction::Scroll {
            direction: ScrollDirection::Up,
            steps: 20,
        },
        "scrollDown" => ButtonAction::Scroll {
            direction: ScrollDirection::Down,
            steps: 20,
        },
        "deleteBackward" => chord(&[KeyCode::Backspace]),
        "showDesktop" => chord(&[KeyCode::LeftWindows, KeyCode::D]),
        "contextMenu" => chord(&[KeyCode::Apps]),
        "appSwitcher" => ButtonAction::AppSwitcher,
        "toggleDarkMode" => ButtonAction::ToggleDarkMode,
        "volumeUp" => chord(&[KeyCode::VolumeUp]),
        "volumeDown" => chord(&[KeyCode::VolumeDown]),
        "volumeMute" => chord(&[KeyCode::VolumeMute]),
        "playPause" => chord(&[KeyCode::MediaPlayPause]),
        "previousCommandLeft" => chord(&[KeyCode::MediaPrev]),
        "nextCommandRight" => chord(&[KeyCode::MediaNext]),
        "customShortcut" => match shortcut.and_then(mac_shortcut_to_chord) {
            Some(chord) => ButtonAction::Shortcut { chord },
            None => {
                *skipped += 1;
                return None;
            }
        },
        "focusInput" => ButtonAction::FocusInput,
        "openRemoteMic" => ButtonAction::OpenApp {
            target: "sayall".to_owned(),
        },
        "openWeChat" => ButtonAction::OpenApp {
            target: "wechat".to_owned(),
        },
        "openNeteaseMusic" => ButtonAction::OpenApp {
            target: "netease_music".to_owned(),
        },
        "openChrome" => ButtonAction::OpenApp {
            target: "chrome".to_owned(),
        },
        "openClaude" => ButtonAction::OpenApp {
            target: "claude".to_owned(),
        },
        "openCursor" => ButtonAction::OpenApp {
            target: "cursor".to_owned(),
        },
        // Mac 有、Windows 没有等价能力的动作（打开自定义应用、长录音、只存在
        // 于 Mac 的预设应用等）：跳过并计数，让用户知道有遗漏。
        _ => {
            if is_known_mac_action(name) {
                *skipped += 1;
            }
            return None;
        }
    })
}

// ===== 快捷键转换 =====

const MAC_FLAG_SHIFT: u64 = 0x0002_0000;
const MAC_FLAG_CONTROL: u64 = 0x0004_0000;
const MAC_FLAG_OPTION: u64 = 0x0008_0000;
const MAC_FLAG_COMMAND: u64 = 0x0010_0000;
const MAC_DEV_LEFT_SHIFT: u64 = 0x0000_0002;
const MAC_DEV_RIGHT_SHIFT: u64 = 0x0000_0004;
const MAC_DEV_LEFT_COMMAND: u64 = 0x0000_0008;
const MAC_DEV_RIGHT_COMMAND: u64 = 0x0000_0010;
const MAC_DEV_LEFT_OPTION: u64 = 0x0000_0020;
const MAC_DEV_RIGHT_OPTION: u64 = 0x0000_0040;

/// macOS 虚拟键码 ↔ Windows 键名/展示标签。标签用于写入 Mac 的 `keyLabel`
/// （只做展示，Mac 导入时另有本地化名字）。
const MAC_KEY_TABLE: &[(u16, KeyCode, &str)] = &[
    (0, KeyCode::A, "A"),
    (1, KeyCode::S, "S"),
    (2, KeyCode::D, "D"),
    (3, KeyCode::F, "F"),
    (4, KeyCode::H, "H"),
    (5, KeyCode::G, "G"),
    (6, KeyCode::Z, "Z"),
    (7, KeyCode::X, "X"),
    (8, KeyCode::C, "C"),
    (9, KeyCode::V, "V"),
    (11, KeyCode::B, "B"),
    (12, KeyCode::Q, "Q"),
    (13, KeyCode::W, "W"),
    (14, KeyCode::E, "E"),
    (15, KeyCode::R, "R"),
    (16, KeyCode::Y, "Y"),
    (17, KeyCode::T, "T"),
    (18, KeyCode::Digit1, "1"),
    (19, KeyCode::Digit2, "2"),
    (20, KeyCode::Digit3, "3"),
    (21, KeyCode::Digit4, "4"),
    (22, KeyCode::Digit6, "6"),
    (23, KeyCode::Digit5, "5"),
    (24, KeyCode::OemPlus, "="),
    (25, KeyCode::Digit9, "9"),
    (26, KeyCode::Digit7, "7"),
    (27, KeyCode::OemMinus, "-"),
    (28, KeyCode::Digit8, "8"),
    (29, KeyCode::Digit0, "0"),
    (30, KeyCode::Oem6, "]"),
    (31, KeyCode::O, "O"),
    (32, KeyCode::U, "U"),
    (33, KeyCode::Oem4, "["),
    (34, KeyCode::I, "I"),
    (35, KeyCode::P, "P"),
    (36, KeyCode::Enter, "Return"),
    (37, KeyCode::L, "L"),
    (38, KeyCode::J, "J"),
    (39, KeyCode::Oem7, "'"),
    (40, KeyCode::K, "K"),
    (41, KeyCode::Oem1, ";"),
    (42, KeyCode::Oem5, "\\"),
    (43, KeyCode::OemComma, ","),
    (44, KeyCode::Oem2, "/"),
    (45, KeyCode::N, "N"),
    (46, KeyCode::M, "M"),
    (47, KeyCode::OemPeriod, "."),
    (48, KeyCode::Tab, "Tab"),
    (49, KeyCode::Space, "Space"),
    (50, KeyCode::Oem3, "`"),
    (51, KeyCode::Backspace, "⌫"),
    (53, KeyCode::Escape, "Esc"),
    (65, KeyCode::NumpadDecimal, "."),
    (67, KeyCode::NumpadMultiply, "*"),
    (69, KeyCode::NumpadAdd, "+"),
    (75, KeyCode::NumpadDivide, "/"),
    (78, KeyCode::NumpadSubtract, "-"),
    (82, KeyCode::Numpad0, "0"),
    (83, KeyCode::Numpad1, "1"),
    (84, KeyCode::Numpad2, "2"),
    (85, KeyCode::Numpad3, "3"),
    (86, KeyCode::Numpad4, "4"),
    (87, KeyCode::Numpad5, "5"),
    (88, KeyCode::Numpad6, "6"),
    (89, KeyCode::Numpad7, "7"),
    (91, KeyCode::Numpad8, "8"),
    (92, KeyCode::Numpad9, "9"),
    (96, KeyCode::F5, "F5"),
    (97, KeyCode::F6, "F6"),
    (98, KeyCode::F7, "F7"),
    (99, KeyCode::F3, "F3"),
    (100, KeyCode::F8, "F8"),
    (101, KeyCode::F9, "F9"),
    (103, KeyCode::F11, "F11"),
    (109, KeyCode::F10, "F10"),
    (110, KeyCode::Apps, "Menu"),
    (111, KeyCode::F12, "F12"),
    (115, KeyCode::Home, "Home"),
    (116, KeyCode::PageUp, "Page Up"),
    (117, KeyCode::Delete, "⌦"),
    (118, KeyCode::F4, "F4"),
    (119, KeyCode::End, "End"),
    (120, KeyCode::F2, "F2"),
    (121, KeyCode::PageDown, "Page Down"),
    (122, KeyCode::F1, "F1"),
    (123, KeyCode::Left, "←"),
    (124, KeyCode::Right, "→"),
    (125, KeyCode::Down, "↓"),
    (126, KeyCode::Up, "↑"),
];

fn mac_keycode_to_windows(key_code: u16) -> Option<KeyCode> {
    MAC_KEY_TABLE
        .iter()
        .find(|(code, _, _)| *code == key_code)
        .map(|(_, key, _)| *key)
}

fn windows_keycode_to_mac(key: KeyCode) -> Option<(u16, &'static str)> {
    MAC_KEY_TABLE
        .iter()
        .find(|(_, candidate, _)| *candidate == key)
        .map(|(code, _, label)| (*code, *label))
}

/// Mac 的独立修饰键（无其他键）。`keyCode` 是物理修饰键本身。
fn standalone_modifier_keycode(key_code: u16) -> Option<KeyCode> {
    Some(match key_code {
        55 => KeyCode::LeftControl, // left command → 语义平移为 Ctrl
        54 => KeyCode::RightControl,
        59 => KeyCode::LeftControl,
        62 => KeyCode::RightControl,
        58 => KeyCode::LeftAlt,
        61 => KeyCode::RightAlt,
        56 => KeyCode::LeftShift,
        60 => KeyCode::RightShift,
        63 => return None, // fn 在 Windows 没有对应键
        _ => return None,
    })
}

fn mac_shortcut_to_chord(shortcut: &MacKeyboardShortcut) -> Option<KeyChord> {
    if let Some(standalone) = standalone_modifier_keycode(shortcut.key_code) {
        return KeyChord {
            keys: vec![standalone],
        }
        .validated()
        .ok();
    }
    let key = mac_keycode_to_windows(shortcut.key_code)?;
    let flags = shortcut.modifier_flags_raw_value;
    let mut keys: Vec<KeyCode> = Vec::with_capacity(4);
    let push = |key: KeyCode, keys: &mut Vec<KeyCode>| {
        if !keys.contains(&key) {
            keys.push(key);
        }
    };
    if flags & MAC_FLAG_COMMAND != 0 {
        push(KeyCode::Control, &mut keys);
    }
    if flags & MAC_FLAG_OPTION != 0 {
        push(KeyCode::Alt, &mut keys);
    }
    if flags & MAC_FLAG_SHIFT != 0 {
        push(KeyCode::Shift, &mut keys);
    }
    if flags & MAC_FLAG_CONTROL != 0 {
        push(KeyCode::Control, &mut keys);
    }
    if keys.contains(&key) {
        return None;
    }
    keys.push(key);
    KeyChord { keys }.validated().ok()
}

fn chord_to_mac_shortcut(chord: &KeyChord) -> Option<MacKeyboardShortcut> {
    if chord.keys.is_empty() {
        return None;
    }
    // 独立修饰键：Mac 记录为对应物理修饰键本身。
    if chord.keys.len() == 1 {
        if let Some(key) = chord.keys.first() {
            if let Some((code, label)) = standalone_modifier_shortcut(*key) {
                return Some(MacKeyboardShortcut {
                    key_code: code,
                    modifier_flags_raw_value: standalone_modifier_flag(code),
                    key_label: label.to_owned(),
                });
            }
        }
    }
    let key = chord.keys.last()?;
    let (key_code, key_label) = windows_keycode_to_mac(*key)?;
    let mut flags = 0u64;
    for modifier in &chord.keys[..chord.keys.len() - 1] {
        match modifier {
            // Windows 的 Ctrl 在 Mac 上按语义落到 Command。
            KeyCode::Control | KeyCode::LeftControl => {
                flags |= MAC_FLAG_COMMAND | MAC_DEV_LEFT_COMMAND;
            }
            KeyCode::RightControl => {
                flags |= MAC_FLAG_COMMAND | MAC_DEV_RIGHT_COMMAND;
            }
            KeyCode::Alt | KeyCode::LeftAlt => {
                flags |= MAC_FLAG_OPTION | MAC_DEV_LEFT_OPTION;
            }
            KeyCode::RightAlt => {
                flags |= MAC_FLAG_OPTION | MAC_DEV_RIGHT_OPTION;
            }
            KeyCode::Shift | KeyCode::LeftShift => {
                flags |= MAC_FLAG_SHIFT | MAC_DEV_LEFT_SHIFT;
            }
            KeyCode::RightShift => {
                flags |= MAC_FLAG_SHIFT | MAC_DEV_RIGHT_SHIFT;
            }
            // Windows 键在 Mac 没有对应修饰键：整条快捷键放弃转换。
            _ => return None,
        }
    }
    Some(MacKeyboardShortcut {
        key_code,
        modifier_flags_raw_value: flags,
        key_label: key_label.to_owned(),
    })
}

fn standalone_modifier_shortcut(key: KeyCode) -> Option<(u16, &'static str)> {
    Some(match key {
        KeyCode::Control | KeyCode::LeftControl => (59, "Left Control"),
        KeyCode::RightControl => (62, "Right Control"),
        KeyCode::Alt | KeyCode::LeftAlt => (58, "Left Option"),
        KeyCode::RightAlt => (61, "Right Option"),
        KeyCode::Shift | KeyCode::LeftShift => (56, "Left Shift"),
        KeyCode::RightShift => (60, "Right Shift"),
        _ => return None,
    })
}

fn standalone_modifier_flag(key_code: u16) -> u64 {
    match key_code {
        54 | 55 => MAC_FLAG_COMMAND,
        58 | 61 => MAC_FLAG_OPTION,
        59 | 62 => MAC_FLAG_CONTROL,
        _ => MAC_FLAG_SHIFT,
    }
}

/// 单一的「语义快捷键」折叠回 Mac 动作（导出时优先于自定义快捷键）。
fn semantic_action_for_chord(chord: &KeyChord) -> Option<&'static str> {
    let keys = chord.keys.as_slice();
    Some(match keys {
        [KeyCode::Escape] => "escape",
        [KeyCode::Enter] => "returnKey",
        [KeyCode::Backspace] => "deleteBackward",
        [KeyCode::Up] => "arrowUp",
        [KeyCode::Down] => "arrowDown",
        [KeyCode::Left] => "arrowLeft",
        [KeyCode::Right] => "arrowRight",
        [KeyCode::Shift, KeyCode::Enter] => "shiftReturn",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::Enter] => "commandReturn",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::C] => "commandCopy",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::V] => "commandPaste",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::W] => "commandClose",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::Q] => "commandQuit",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::X] => "commandCut",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::A] => "commandSelectAll",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::Z] => "commandUndo",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::Shift, KeyCode::Z] => "commandRedo",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::F] => "commandFind",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::S] => "commandSave",
        [KeyCode::Control | KeyCode::LeftControl, KeyCode::Delete] => "commandDelete",
        [KeyCode::LeftWindows | KeyCode::RightWindows, KeyCode::D] => "showDesktop",
        [KeyCode::Apps] => "contextMenu",
        [KeyCode::VolumeUp] => "volumeUp",
        [KeyCode::VolumeDown] => "volumeDown",
        [KeyCode::VolumeMute] => "volumeMute",
        [KeyCode::MediaPlayPause] => "playPause",
        [KeyCode::MediaPrev] => "previousCommandLeft",
        [KeyCode::MediaNext] => "nextCommandRight",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
