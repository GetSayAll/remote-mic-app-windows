pub use crate::transcripts::{
    sanitize_allowed_transcript_applications, AllowedTranscriptApplication,
};
use crate::UsageStatistics;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VoiceTriggerMode {
    #[default]
    Hold,
}

/// Chromecast 语音键模式：`toggle`（按一次开始，再按一次结束；产品默认）或
/// `hold`（按住说话，松开结束）。小米遥控器不使用此设置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ChromecastVoiceMode {
    #[default]
    Toggle,
    Hold,
}

impl ChromecastVoiceMode {
    pub fn log_token(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Hold => "hold",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// 应用语言（设置页「通用 > 应用语言」），与 Mac `AppLanguage` 的持久化值一致。
///
/// `system` 表示跟随系统；其余两个是用户显式选择。当前推荐页消费它来决定
/// `/en/recommendations/` 与固定文案；其余界面暂保持中文（后续再逐页翻译）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AppLanguage {
    #[default]
    #[serde(rename = "system")]
    System,
    #[serde(rename = "zh-Hans")]
    SimplifiedChinese,
    #[serde(rename = "en")]
    English,
}

impl AppLanguage {
    /// 推荐页只看「是否英文」：与 Mac `language.hasPrefix("en")` 同语义。
    pub fn is_english(self) -> bool {
        matches!(self, AppLanguage::English)
    }
}

/// 用户在连接页选择的输入工具（决定"按住说话快捷键"的默认组合与引导步骤）。
///
/// `None` = 用户从未选择过（老配置）：前端按当前快捷键推断一次后落存，
/// 不在这里猜——推断规则只属于界面，Rust 侧只做持久化。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceInputTool {
    Vokie,
    /// Typeless：只支持「按一下开始、再按一下结束」，Windows 侧由两次
    /// 右 Alt 点按驱动（对齐 Mac 的 Fn 点按；2026-11-28）。
    Typeless,
    // Retired tool preferences keep their independently stored shortcut.
    #[serde(other)]
    Other,
}

/// 应用图标（设置页「应用图标」，2026-10-02 用户指定）。
///
/// 对齐 Mac main `Sources/RemoteMic/AppIconController.swift` 的 `AppIconIdentifier`：
/// 稳定语义 ID（`standard` 是内置水彩鸭图标，`faceted-duck` 的图案来自 Mac
/// `Resources/AppIcons/faceted-duck.png`、Windows 侧用满画布导出的
/// `src-tauri/icons/app-icons/faceted-duck-source.png` 派生），未知 ID 一律回落到
/// `standard`（Mac `AppIconCatalog.resolvedIdentifier(for:)` 同款语义）。
///
/// 默认值是 `faceted-duck`（2026-10-04 用户定稿）：新装默认选中「几何鸭」，
/// exe 与安装包图标也用几何鸭（`src-tauri/tauri.conf.json` 的 `bundle.icon` /
/// installerIcon）。已保存过选择的配置保持原值，不迁移。这一点与 Mac 的默认
/// `standard` 有意不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum AppIconIdentifier {
    Standard,
    #[default]
    FacetedDuck,
}

impl AppIconIdentifier {
    /// 用户可见名称（对齐 Mac `about.preferences.app_icon_*` 文案）。
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Standard => "默认",
            Self::FacetedDuck => "几何鸭",
        }
    }
}

/// 当前配置代次。4 = 2026-10-04 引入 `app_icon` 选择迁移（见 `AppSettings::normalized`）。
/// 5 = 2026-10-24 使用统计加入按控件计数与单次语音排行（字段向后兼容，不需要数据迁移）。
/// 6 = 2026-10-25 回眸开关（默认关闭，字段向后兼容）。
/// 7 = 2026-10-25 回眸原始录音开关（默认关闭，只有回眸开启时生效）。
/// 8 = 2026-12-15 回眸允许列表：既有用户一次性迁移为关闭 + 空允许列表
///     （对齐 Mac `localTranscript.policyVersion = 1`；磁盘旧归档保留但不显示）。
/// 9 = 2026-12-24 多遥控器：`selected_remote_id` 单值迁移为 `remote_devices`
///     列表 + `active_remote_id`（对齐 Mac `remoteDeviceProfiles` /
///     `selectedRemoteProfileID`）。
const CURRENT_SCHEMA_VERSION: u32 = 9;

/// 回眸允许列表策略生效的最低代次（2026-12-15）。
pub const TRANSCRIPT_ALLOWLIST_MIN_SCHEMA_VERSION: u32 = 8;

/// 多遥控器列表字段生效的最低代次（2026-12-24）。
pub const MULTI_REMOTE_MIN_SCHEMA_VERSION: u32 = 9;

/// `app_icon` 被视为"用户真实选择"的最低代次（2026-10-04）。
///
/// 更早的配置里 `app_icon` 只是旧版本任意一次保存时写下的默认值（`standard`），
/// 用户没做过选择——升级时一律改用几何鸭；从 4 起（本版本写下的选择）才认用户的值。
const APP_ICON_CHOICE_MIN_SCHEMA_VERSION: u32 = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    #[serde(default = "missing_schema_version")]
    pub schema_version: u32,
    /// 旧单设备字段（保留读写以便降级兼容）：始终与 `active_remote_id` 同值。
    pub selected_remote_id: Option<String>,
    /// 多遥控器：记住（连接过）的实体遥控器设备 id 列表（对齐 Mac
    /// `remoteDeviceProfiles`）。旧配置只有 `selected_remote_id` 时由
    /// `normalized()` 迁移进来（schema 9，2026-12-24）。
    pub remote_devices: Vec<String>,
    /// 当前活动遥控器设备 id（最近按键/语音操作的设备；`None` = 尚未确定）。
    pub active_remote_id: Option<String>,
    pub audio_endpoint_id: Option<String>,
    pub audio_endpoint_name: Option<String>,
    pub gain_db: f32,
    pub voice_trigger_mode: VoiceTriggerMode,
    /// 连接页选择的输入工具。
    pub voice_input_tool: Option<VoiceInputTool>,
    /// Chromecast 语音键模式（旧全局值/单设备回退）：点按开关（默认）或按住说话。
    pub chromecast_voice_mode: ChromecastVoiceMode,
    /// 按设备（BLE 地址 token）独立保存的 Chromecast 语音键模式；
    /// 未命中的设备回落到 `chromecast_voice_mode`。
    #[serde(default)]
    pub chromecast_voice_modes: BTreeMap<String, ChromecastVoiceMode>,
    /// 自动切换输入法（对齐 Mac「语音输入」页）：语音开始前切到目标输入法。
    pub auto_switch_input_method_enabled: bool,
    /// 目标输入法标识（TSF profile `langid:clsid:guid`；未选择为 None）。
    pub auto_switch_input_method_target: Option<String>,
    /// 语音输入结束后恢复原输入法。
    pub auto_switch_input_method_restore: bool,
    pub launch_at_login: bool,
    /// 启动时是否自动打开主面板（设置页「启动行为」第二项，默认 **开启**）。
    ///
    /// 对齐 Mac `AppSettings.openMainWindowAtLaunch`：关闭后普通启动只驻留托盘，
    /// 用户从托盘或再次双击快捷方式打开。未完成首次设置或本次启动前刚完成更新时
    /// 仍会显示主面板（判定见 `sayall_windows_app` 的启动可见性）。
    pub open_window_at_launch: bool,
    pub check_prerelease_updates: bool,
    /// Phase 3：用户已同意 BthPort 敏感日志的 HKLM 配置并完成重启的授权记录。
    /// ETW 三键/普通键不依赖已退役的 Helper。2026-12-05 起安装器在安装授权内
    /// 直接写配置，门控同时认可「注册表已配置」；本字段保留作诊断与历史记录。
    pub rc003_etw_config_authorized: bool,
    /// 「三键默认开启」（2026-12-05 产品决定）：安装授权即启用三键 ETW 捕获。
    /// 默认 **开启**；老配置
    /// 没有这个字段时按容器级 `#[serde(default)]` 落回开启。
    pub rc003_three_key_enabled: bool,
    /// 「锁定当前按键」（按键页页脚开关）。开启时操作实体遥控器不会切换正在编辑的
    /// 按键；默认 **开启**（对齐 Mac `MappingSelectionPolicy` 的默认值）。
    ///
    /// 2026-10-18 用户定稿：Windows 版持久化到设置文件（页面切换与重启都保持）；
    /// Mac 版是设置窗口内的 @State、不持久化——此处有意不同。老配置没有这个
    /// 字段时按容器级 `#[serde(default)]` 落回默认（开启）。
    pub lock_mapping_selection: bool,
    /// 「回眸」是否记录新的语音文字。默认 **关闭**；关闭只停止新增，不删除已有记录。
    pub local_transcript_history_enabled: bool,
    /// 是否在本机保存每次回眸语音会话的原始 WAV。默认 **关闭**；
    /// 只有 `local_transcript_history_enabled` 开启时才生效，关闭不会删除已有录音。
    pub local_original_audio_recording_enabled: bool,
    /// 允许保存回眸历史的应用（默认 **空**：不读取、不保存、不显示未添加的 App）。
    pub local_transcript_allowed_applications: Vec<AllowedTranscriptApplication>,
    pub theme_preference: ThemePreference,
    /// 应用语言：`system` / `zh-Hans` / `en`。无法识别的老值回落 `system`，
    /// 不让一个语言名把整份设置打成解析失败。
    #[serde(default, deserialize_with = "deserialize_app_language")]
    pub application_language: AppLanguage,
    /// 应用图标；老配置没有这个字段时落回**当前默认**（几何鸭，2026-10-04 起）。
    #[serde(default, deserialize_with = "deserialize_app_icon")]
    pub app_icon: AppIconIdentifier,
    pub usage_statistics: UsageStatistics,
}

/// 缺少 `schema_version` 的旧文件按 0 处理，保证回眸允许列表迁移不漏掉。
fn missing_schema_version() -> u32 {
    0
}

/// 认不出的应用图标 ID（更早/更新版本写下的值）回落 `standard`，不让一个
/// 图标名把整份设置打成默认值（Mac `AppIconCatalog.resolvedIdentifier` 同款语义）。
///
/// 与"没有这个字段"分开处理：缺失字段走类型默认（新装 = 几何鸭），只有认不出的
/// 值才走这里的 `standard` 回落。
fn deserialize_app_icon<'de, D>(deserializer: D) -> Result<AppIconIdentifier, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(AppIconIdentifier::deserialize(deserializer).unwrap_or(AppIconIdentifier::Standard))
}

fn deserialize_app_language<'de, D>(deserializer: D) -> Result<AppLanguage, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(AppLanguage::deserialize(deserializer).unwrap_or(AppLanguage::System))
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            selected_remote_id: None,
            remote_devices: Vec::new(),
            active_remote_id: None,
            audio_endpoint_id: None,
            audio_endpoint_name: None,
            gain_db: 0.0,
            voice_trigger_mode: VoiceTriggerMode::Hold,
            voice_input_tool: None,
            chromecast_voice_mode: ChromecastVoiceMode::Toggle,
            chromecast_voice_modes: BTreeMap::new(),
            auto_switch_input_method_enabled: true,
            auto_switch_input_method_target: None,
            auto_switch_input_method_restore: true,
            launch_at_login: false,
            open_window_at_launch: true,
            check_prerelease_updates: false,
            rc003_etw_config_authorized: false,
            rc003_three_key_enabled: true,
            lock_mapping_selection: true,
            local_transcript_history_enabled: false,
            local_original_audio_recording_enabled: false,
            local_transcript_allowed_applications: Vec::new(),
            theme_preference: ThemePreference::System,
            application_language: AppLanguage::System,
            app_icon: AppIconIdentifier::FacetedDuck,
            usage_statistics: UsageStatistics::default(),
        }
    }
}

impl AppSettings {
    pub fn normalized(mut self) -> Self {
        // 2026-10-04 迁移（用户定稿）：旧版本会把当时的默认图标（`standard`，水彩鸭）
        // 在任意一次保存时写进配置——用户其实没做过选择。所以 4 之前的配置一律改用
        // 几何鸭；从 4 起才按用户的选择保留。
        if self.schema_version < APP_ICON_CHOICE_MIN_SCHEMA_VERSION {
            self.app_icon = AppIconIdentifier::FacetedDuck;
        }
        // 2026-12-15 回眸允许列表迁移：既有用户一律迁为关闭 + 空允许列表。
        // 磁盘旧归档不删除，但默认不显示；用户需主动开启并逐个添加允许的 App。
        if self.schema_version < TRANSCRIPT_ALLOWLIST_MIN_SCHEMA_VERSION {
            self.local_transcript_history_enabled = false;
            self.local_original_audio_recording_enabled = false;
            self.local_transcript_allowed_applications.clear();
        }
        // 2026-12-24 多遥控器迁移：旧单设备 `selected_remote_id` 进入设备列表并
        // 成为活动设备（对齐 Mac 首次单设备档案迁移的语义）。
        if self.schema_version < MULTI_REMOTE_MIN_SCHEMA_VERSION {
            if let Some(selected) = self
                .selected_remote_id
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
            {
                if !self.remote_devices.iter().any(|known| known == &selected) {
                    self.remote_devices.push(selected.clone());
                }
                if self.active_remote_id.is_none() {
                    self.active_remote_id = Some(selected);
                }
            }
        }
        // 设备列表去空、去重（保持顺序）；活动设备必须是列表中的一台。
        let mut known = Vec::with_capacity(self.remote_devices.len());
        for device in std::mem::take(&mut self.remote_devices) {
            let device = device.trim().to_owned();
            if device.is_empty() || known.iter().any(|existing| existing == &device) {
                continue;
            }
            known.push(device);
        }
        self.remote_devices = known;
        self.active_remote_id = self
            .active_remote_id
            .take()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if let Some(active) = self.active_remote_id.clone() {
            if !self.remote_devices.iter().any(|known| known == &active) {
                self.remote_devices.push(active);
            }
        }
        self.local_transcript_allowed_applications = sanitize_allowed_transcript_applications(
            std::mem::take(&mut self.local_transcript_allowed_applications),
        );
        // 不变量：总开关关闭时录音开关必须关闭。
        if !self.local_transcript_history_enabled {
            self.local_original_audio_recording_enabled = false;
        }
        self.chromecast_voice_modes = std::mem::take(&mut self.chromecast_voice_modes)
            .into_iter()
            .filter_map(|(key, mode)| {
                let key = key.trim().to_ascii_lowercase();
                (!key.is_empty()).then_some((key, mode))
            })
            .collect();
        self.schema_version = CURRENT_SCHEMA_VERSION;
        self.gain_db = crate::normalize_gain_db(self.gain_db);
        self.usage_statistics = self.usage_statistics.normalized();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typeless_tool_round_trips_with_snake_case() {
        let settings = AppSettings {
            voice_input_tool: Some(VoiceInputTool::Typeless),
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&settings).unwrap();
        assert!(encoded.contains("\"voice_input_tool\":\"typeless\""));
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.voice_input_tool, Some(VoiceInputTool::Typeless));
    }

    #[test]
    fn clamps_gain_and_keeps_hold_as_only_voice_mode() {
        let settings = AppSettings {
            gain_db: 30.0,
            ..AppSettings::default()
        }
        .normalized();
        assert_eq!(settings.gain_db, 24.0);
        assert_eq!(settings.voice_trigger_mode, VoiceTriggerMode::Hold);
    }

    #[test]
    fn application_language_defaults_to_system_and_uses_mac_values() {
        let settings: AppSettings = serde_json::from_str(r#"{"schema_version":4}"#).unwrap();
        assert_eq!(settings.application_language, AppLanguage::System);

        for (raw, expected) in [
            ("system", AppLanguage::System),
            ("zh-Hans", AppLanguage::SimplifiedChinese),
            ("en", AppLanguage::English),
        ] {
            let json = format!(r#"{{"schema_version":4,"application_language":"{raw}"}}"#);
            let settings: AppSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(settings.application_language, expected, "{raw}");
        }

        // 认不出的值回落 system，避免一个语言名让整份设置解析失败。
        let settings: AppSettings =
            serde_json::from_str(r#"{"schema_version":4,"application_language":"fr-FR"}"#).unwrap();
        assert_eq!(settings.application_language, AppLanguage::System);
    }

    #[test]
    fn older_settings_without_endpoint_name_remain_compatible() {
        let settings: AppSettings = serde_json::from_str(
            r#"{"schema_version":1,"audio_endpoint_id":"endpoint-1","gain_db":0.0,"voice_trigger_mode":"hold","launch_at_login":false,"open_window_at_launch":true}"#,
        )
        .unwrap();
        let settings = settings.normalized();

        assert_eq!(settings.audio_endpoint_id.as_deref(), Some("endpoint-1"));
        assert_eq!(settings.audio_endpoint_name, None);
        assert_eq!(settings.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(!settings.check_prerelease_updates);
        assert!(!settings.local_transcript_history_enabled);
        assert_eq!(settings.theme_preference, ThemePreference::System);
        assert_eq!(settings.usage_statistics, UsageStatistics::default());
    }

    #[test]
    fn transcript_history_is_off_by_default_and_round_trips() {
        assert!(!AppSettings::default().local_transcript_history_enabled);

        let enabled = AppSettings {
            local_transcript_history_enabled: true,
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&enabled).unwrap();
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.local_transcript_history_enabled);

        // 旧配置没有这个字段时不得被迁移成开启。
        let old: AppSettings = serde_json::from_str(r#"{"schema_version":5}"#).unwrap();
        assert!(!old.normalized().local_transcript_history_enabled);
    }

    #[test]
    fn original_audio_recording_is_off_by_default_and_round_trips() {
        assert!(!AppSettings::default().local_original_audio_recording_enabled);

        let enabled = AppSettings {
            local_transcript_history_enabled: true,
            local_original_audio_recording_enabled: true,
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&enabled).unwrap();
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert!(decoded.local_original_audio_recording_enabled);

        let old: AppSettings = serde_json::from_str(r#"{"schema_version":6}"#).unwrap();
        assert!(!old.normalized().local_original_audio_recording_enabled);
    }

    #[test]
    fn transcript_allowlist_migrates_existing_users_to_off_and_empty() {
        let app = AllowedTranscriptApplication {
            identity_hash: "c73816817bc021f7".to_owned(),
            name: "记事本".to_owned(),
            application_key: "Notepad-c73816817bc021f7".to_owned(),
            ..Default::default()
        };
        let old: AppSettings = serde_json::from_str(
            r#"{"schema_version":7,"local_transcript_history_enabled":true,"local_original_audio_recording_enabled":true,"local_transcript_allowed_applications":[{"identityHash":"c73816817bc021f7","name":"记事本","applicationKey":"Notepad-c73816817bc021f7"}]}"#,
        )
        .unwrap();
        let migrated = old.normalized();
        assert_eq!(migrated.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(!migrated.local_transcript_history_enabled);
        assert!(!migrated.local_original_audio_recording_enabled);
        assert!(migrated.local_transcript_allowed_applications.is_empty());

        // 新代次按原样保留允许列表（清洗后）。
        let current = AppSettings {
            schema_version: CURRENT_SCHEMA_VERSION,
            local_transcript_history_enabled: true,
            local_original_audio_recording_enabled: true,
            local_transcript_allowed_applications: vec![app.clone()],
            ..AppSettings::default()
        };
        let kept = current.normalized();
        assert!(kept.local_transcript_history_enabled);
        assert!(kept.local_original_audio_recording_enabled);
        assert_eq!(kept.local_transcript_allowed_applications.len(), 1);
        assert_eq!(
            kept.local_transcript_allowed_applications[0].identity_hash,
            app.identity_hash
        );
        assert_eq!(kept.local_transcript_allowed_applications[0].name, app.name);
        assert_eq!(
            kept.local_transcript_allowed_applications[0].application_key,
            app.application_key
        );
        assert_eq!(
            kept.local_transcript_allowed_applications[0].identity_hashes,
            vec![app.identity_hash.clone()]
        );
    }

    #[test]
    fn transcript_allowlist_sanitizes_bad_entries_and_enforces_audio_invariant() {
        let good = AllowedTranscriptApplication {
            identity_hash: "C73816817BC021F7".to_owned(),
            name: " 记事本 ".to_owned(),
            application_key: "wrong-key".to_owned(),
            ..Default::default()
        };
        let duplicate = AllowedTranscriptApplication {
            identity_hash: "c73816817bc021f7".to_owned(),
            name: "重复".to_owned(),
            application_key: "Notepad-c73816817bc021f7".to_owned(),
            ..Default::default()
        };
        let invalid = AllowedTranscriptApplication {
            identity_hash: "not-a-hash".to_owned(),
            name: "坏条目".to_owned(),
            application_key: "Bad-not-a-hash".to_owned(),
            ..Default::default()
        };
        let settings = AppSettings {
            schema_version: CURRENT_SCHEMA_VERSION,
            local_transcript_history_enabled: false,
            local_original_audio_recording_enabled: true,
            local_transcript_allowed_applications: vec![good, duplicate, invalid],
            ..AppSettings::default()
        }
        .normalized();
        // 总开关关闭强制关闭录音。
        assert!(!settings.local_original_audio_recording_enabled);
        assert_eq!(settings.local_transcript_allowed_applications.len(), 1);
        let entry = &settings.local_transcript_allowed_applications[0];
        assert_eq!(entry.identity_hash, "c73816817bc021f7");
        assert_eq!(entry.name, "记事本");
        assert_eq!(entry.application_key, "记事本-c73816817bc021f7");
        assert_eq!(entry.identity_hashes, vec!["c73816817bc021f7".to_owned()]);
        assert!(entry.aumid.is_none());
    }

    #[test]
    fn transcript_allowlist_keeps_valid_identity_aliases_and_aumid() {
        let entry = AllowedTranscriptApplication {
            identity_hash: "c73816817bc021f7".to_owned(),
            name: "记事本".to_owned(),
            application_key: "Notepad-c73816817bc021f7".to_owned(),
            identity_hashes: vec![
                "da76bff1b19fb376".to_owned(),
                "DA76BFF1B19FB376".to_owned(),
                "bad".to_owned(),
            ],
            aumid: Some("  Chrome  ".to_owned()),
        };
        let cleaned = sanitize_allowed_transcript_applications(vec![entry]);
        assert_eq!(cleaned.len(), 1);
        assert_eq!(
            cleaned[0].identity_hashes,
            vec!["c73816817bc021f7".to_owned(), "da76bff1b19fb376".to_owned()]
        );
        assert_eq!(cleaned[0].aumid.as_deref(), Some("Chrome"));
        assert!(cleaned[0].matches_identity_hash("da76bff1b19fb376"));
        assert!(!cleaned[0].matches_identity_hash("ffffffffffffffff"));
        assert!(cleaned[0].matches_aumid("chrome"));
        assert!(!cleaned[0].matches_aumid("other"));
    }

    #[test]
    fn theme_preferences_round_trip() {
        for preference in [
            ThemePreference::System,
            ThemePreference::Light,
            ThemePreference::Dark,
        ] {
            let settings = AppSettings {
                theme_preference: preference,
                ..AppSettings::default()
            };
            let encoded = serde_json::to_string(&settings).unwrap();
            let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.normalized().theme_preference, preference);
        }
    }

    #[test]
    fn auto_switch_input_method_defaults_and_compat_round_trip() {
        let settings = AppSettings::default();
        assert!(settings.auto_switch_input_method_enabled);
        assert!(settings.auto_switch_input_method_target.is_none());
        assert!(settings.auto_switch_input_method_restore);

        let legacy: AppSettings =
            serde_json::from_str(r#"{"schema_version":8,"voice_input_tool":"typeless"}"#).unwrap();
        assert!(legacy.auto_switch_input_method_enabled);
        assert!(legacy.auto_switch_input_method_target.is_none());
        assert!(legacy.auto_switch_input_method_restore);

        let mut custom = AppSettings::default();
        custom.auto_switch_input_method_enabled = true;
        custom.auto_switch_input_method_target = Some("0804:abc:def".to_owned());
        custom.auto_switch_input_method_restore = false;
        let encoded = serde_json::to_string(&custom).unwrap();
        assert!(encoded.contains("\"auto_switch_input_method_enabled\":true"));
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, custom);
    }

    #[test]
    fn voice_input_tool_defaults_to_none_and_round_trips() {
        // 老配置没有这个字段：必须落成 None（由界面按当前快捷键推断一次），
        // 不能在 Rust 侧替用户猜成某个工具。
        let settings: AppSettings = serde_json::from_str(
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert_eq!(settings.voice_input_tool, None);

        let retired: VoiceInputTool = serde_json::from_str(r#""retired_tool""#).unwrap();
        assert_eq!(retired, VoiceInputTool::Other);

        for tool in [
            VoiceInputTool::Vokie,
            VoiceInputTool::Typeless,
            VoiceInputTool::Other,
        ] {
            let settings = AppSettings {
                voice_input_tool: Some(tool),
                ..AppSettings::default()
            };
            let encoded = serde_json::to_string(&settings).unwrap();
            assert!(encoded.contains("\"voice_input_tool\""));
            let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.voice_input_tool, Some(tool));
        }
    }

    #[test]
    fn app_icon_defaults_to_faceted_duck_and_round_trips() {
        // 老配置 / 新装：没有这个字段时落回当前默认（2026-10-04 起 = 几何鸭）。
        let settings: AppSettings = serde_json::from_str(
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert_eq!(settings.app_icon, AppIconIdentifier::FacetedDuck);
        assert_eq!(
            AppSettings::default().app_icon,
            AppIconIdentifier::FacetedDuck
        );

        // 当前代次（4 起）：写下什么就保留什么。
        for icon in [AppIconIdentifier::Standard, AppIconIdentifier::FacetedDuck] {
            let settings = AppSettings {
                app_icon: icon,
                ..AppSettings::default()
            };
            let encoded = serde_json::to_string(&settings).unwrap();
            assert!(encoded.contains("\"app_icon\""));
            let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded.normalized().app_icon, icon);
        }

        // 磁盘上的原始值是 Mac 同源的稳定语义 ID；新装默认写几何鸭。
        let encoded = serde_json::to_string(&AppSettings::default()).unwrap();
        assert!(encoded.contains("\"app_icon\":\"faceted-duck\""));
        assert!(encoded.contains(&format!("\"schema_version\":{CURRENT_SCHEMA_VERSION}")));
        assert_eq!(AppIconIdentifier::Standard.display_name(), "默认");
        assert_eq!(AppIconIdentifier::FacetedDuck.display_name(), "几何鸭");
    }

    /// 迁移（2026-10-04 用户定稿）：**本版本之前的配置一律改用几何鸭**。
    ///
    /// 旧版本会在任意一次保存时把当时的默认图标（`standard`）写进配置，用户并没有
    /// 做过选择；从 4 起（本版本写下的选择）才按用户的值保留。
    #[test]
    fn pre_choice_schema_configs_are_migrated_to_faceted_duck() {
        // 3 代显式写了 standard：迁移后是几何鸭（这正是 2026-10-04 真机现场：
        // 旧包写下的 standard 让窗口/托盘/快捷方式停在旧图标）。
        let old: AppSettings = serde_json::from_str(
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold","app_icon":"standard"}"#,
        )
        .unwrap();
        let migrated = old.normalized();
        assert_eq!(migrated.app_icon, AppIconIdentifier::FacetedDuck);
        assert_eq!(migrated.schema_version, CURRENT_SCHEMA_VERSION);

        // 更早的代次（1/2）连字段都没有：同样落几何鸭。
        let older: AppSettings = serde_json::from_str(
            r#"{"schema_version":2,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert_eq!(older.normalized().app_icon, AppIconIdentifier::FacetedDuck);

        // 认不出的 ID 在旧代次里也被迁移覆盖（不让一个坏值把旧配置卡在水彩鸭）。
        let unknown: AppSettings = serde_json::from_str(
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold","app_icon":"neon-duck"}"#,
        )
        .unwrap();
        assert_eq!(
            unknown.normalized().app_icon,
            AppIconIdentifier::FacetedDuck
        );

        // 4 起：用户明确选的值原样保留，经一次保存（写回 4）后仍是用户的选择。
        let chosen: AppSettings = serde_json::from_str(
            r#"{"schema_version":4,"gain_db":0.0,"voice_trigger_mode":"hold","app_icon":"standard"}"#,
        )
        .unwrap();
        let normalized = chosen.normalized();
        assert_eq!(normalized.app_icon, AppIconIdentifier::Standard);
        let reencoded = serde_json::to_string(&normalized).unwrap();
        let reloaded: AppSettings = serde_json::from_str(&reencoded).unwrap();
        assert_eq!(reloaded.normalized().app_icon, AppIconIdentifier::Standard);
    }

    #[test]
    fn unknown_app_icon_identifier_falls_back_to_standard() {
        // 更早/更新版本写下的图标 ID：只回落图标选择，不把整份设置打成默认值。
        // 回落目标是 `standard`（Mac `resolvedIdentifier` 同款语义），与"缺字段
        // 走新装默认几何鸭"分开——这条用显式回落值钉住（用 4 代配置，避开迁移）。
        let settings: AppSettings = serde_json::from_str(
            r#"{"schema_version":4,"gain_db":12.0,"voice_trigger_mode":"hold","app_icon":"neon-duck"}"#,
        )
        .unwrap();
        assert_eq!(settings.app_icon, AppIconIdentifier::Standard);
        assert_eq!(settings.gain_db, 12.0);
    }

    /// 「启动时自动打开主面板」（设置页「启动行为」，2026-10-19 用户定稿）。
    ///
    /// 语义对齐 Mac `openMainWindowAtLaunch`：新装 / 老配置（无此字段）默认**开启**；
    /// 用户关掉后落盘，读回保持关闭。关闭后启动只驻留托盘，托盘菜单、托盘左键
    /// 或再次启动应用都会显示主面板。
    #[test]
    fn open_window_at_launch_defaults_on_and_round_trips() {
        assert!(AppSettings::default().open_window_at_launch);

        // 老配置没有这个字段：容器级 `#[serde(default)]` 落回默认（开启）。
        let older: AppSettings = serde_json::from_str(
            r#"{"schema_version":4,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert!(older.open_window_at_launch);

        // 用户关闭后：原样写出，读回与 `normalized` 后都保持关闭。
        let settings = AppSettings {
            open_window_at_launch: false,
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&settings).unwrap();
        assert!(encoded.contains("\"open_window_at_launch\":false"));
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert!(!decoded.normalized().open_window_at_launch);
    }

    /// 「三键默认开启」（2026-12-05 产品决定）。
    ///
    /// 新装 / 老配置（无此字段）默认**开启**：安装器已在安装授权内写好 BthPort
    /// 配置，重启后三键即可用；不依赖任何用户开关。
    #[test]
    fn three_key_capture_defaults_on_and_round_trips() {
        assert!(AppSettings::default().rc003_three_key_enabled);

        // 老配置（含旧开关为开）没有新字段：落回默认开启。
        let older: AppSettings = serde_json::from_str(
            r#"{"schema_version":4,"gain_db":0.0,"voice_trigger_mode":"hold","rc003_capture_enabled":true}"#,
        )
        .unwrap();
        assert!(older.rc003_three_key_enabled);

        let settings = AppSettings {
            rc003_three_key_enabled: false,
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&settings).unwrap();
        assert!(encoded.contains("\"rc003_three_key_enabled\":false"));
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert!(!decoded.normalized().rc003_three_key_enabled);
    }

    /// 「锁定当前按键」（按键页页脚开关，2026-10-18 用户定稿持久化）。
    ///
    /// 语义：新装 / 老配置（无此字段）默认**开启**（对齐 Mac `MappingSelectionPolicy`）；
    /// 用户关掉后落盘，读回必须保持关闭。
    #[test]
    fn lock_mapping_selection_defaults_to_locked_and_round_trips() {
        assert!(AppSettings::default().lock_mapping_selection);

        // 老配置没有这个字段：容器级 `#[serde(default)]` 落回默认（开启）。
        let older: AppSettings = serde_json::from_str(
            r#"{"schema_version":4,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert!(older.lock_mapping_selection);

        // 用户关闭后：原样写出，读回与 `normalized` 后都保持关闭。
        let settings = AppSettings {
            lock_mapping_selection: false,
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&settings).unwrap();
        assert!(encoded.contains("\"lock_mapping_selection\":false"));
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert!(!decoded.normalized().lock_mapping_selection);
    }

    #[test]
    fn missing_schema_version_is_treated_as_legacy_and_migrated() {
        let legacy: AppSettings = serde_json::from_str(
            r#"{"local_transcript_history_enabled":true,"local_original_audio_recording_enabled":true,"local_transcript_allowed_applications":[{"identityHash":"c73816817bc021f7","name":"记事本","applicationKey":"Notepad-c73816817bc021f7"}]}"#,
        )
        .unwrap();
        assert_eq!(legacy.schema_version, 0);
        let migrated = legacy.normalized();
        assert!(!migrated.local_transcript_history_enabled);
        assert!(!migrated.local_original_audio_recording_enabled);
        assert!(migrated.local_transcript_allowed_applications.is_empty());
        assert_eq!(migrated.schema_version, CURRENT_SCHEMA_VERSION);
    }

    /// 多遥控器迁移（2026-12-24）：旧单设备 `selected_remote_id` 进入
    /// `remote_devices` 列表并成为 `active_remote_id`；已是新代次的配置原样保留。
    #[test]
    fn legacy_single_remote_id_migrates_into_multi_remote_fields() {
        let legacy: AppSettings = serde_json::from_str(
            r#"{"schema_version":8,"selected_remote_id":"remote-a","gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert!(legacy.remote_devices.is_empty());
        let migrated = legacy.normalized();
        assert_eq!(migrated.remote_devices, vec!["remote-a".to_owned()]);
        assert_eq!(migrated.active_remote_id.as_deref(), Some("remote-a"));
        assert_eq!(migrated.selected_remote_id.as_deref(), Some("remote-a"));
        assert_eq!(migrated.schema_version, CURRENT_SCHEMA_VERSION);

        // 没有旧单值：新代次保持空列表。
        let fresh: AppSettings = serde_json::from_str(
            r#"{"schema_version":9,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        let fresh = fresh.normalized();
        assert!(fresh.remote_devices.is_empty());
        assert!(fresh.active_remote_id.is_none());

        // 新代次多设备配置往返不丢；活动设备会自动补进列表，空值与重复项被清理。
        let multi = AppSettings {
            remote_devices: vec![
                " remote-a ".to_owned(),
                "remote-b".to_owned(),
                "remote-a".to_owned(),
                "  ".to_owned(),
            ],
            active_remote_id: Some("remote-c".to_owned()),
            ..AppSettings::default()
        };
        let encoded = serde_json::to_string(&multi).unwrap();
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        let decoded = decoded.normalized();
        assert_eq!(
            decoded.remote_devices,
            vec![
                "remote-a".to_owned(),
                "remote-b".to_owned(),
                "remote-c".to_owned()
            ]
        );
        assert_eq!(decoded.active_remote_id.as_deref(), Some("remote-c"));
    }

    #[test]
    fn chromecast_voice_mode_defaults_to_toggle_and_round_trips() {
        assert_eq!(
            AppSettings::default().chromecast_voice_mode,
            ChromecastVoiceMode::Toggle
        );
        let older: AppSettings = serde_json::from_str(
            r#"{"schema_version":8,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert_eq!(older.chromecast_voice_mode, ChromecastVoiceMode::Toggle);
        let mut settings = AppSettings {
            chromecast_voice_mode: ChromecastVoiceMode::Hold,
            ..AppSettings::default()
        };
        settings
            .chromecast_voice_modes
            .insert("AAAAAAAA".to_owned(), ChromecastVoiceMode::Toggle);
        let encoded = serde_json::to_string(&settings).unwrap();
        assert!(encoded.contains("\"chromecast_voice_mode\":\"hold\""));
        assert!(encoded.contains("chromecast_voice_modes"));
        let decoded: AppSettings = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.chromecast_voice_mode, ChromecastVoiceMode::Hold);
        assert_eq!(
            decoded.chromecast_voice_modes.get("AAAAAAAA"),
            Some(&ChromecastVoiceMode::Toggle)
        );
    }
}
