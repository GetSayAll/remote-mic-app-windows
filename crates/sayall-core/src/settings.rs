use crate::UsageStatistics;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VoiceTriggerMode {
    #[default]
    Hold,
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
    Wechat,
    Doubao,
    Vokie,
    /// Typeless：只支持「按一下开始、再按一下结束」，Windows 侧由两次
    /// 右 Alt 点按驱动（对齐 Mac 的 Fn 点按；2026-11-28）。
    Typeless,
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
const CURRENT_SCHEMA_VERSION: u32 = 7;

/// `app_icon` 被视为"用户真实选择"的最低代次（2026-10-04）。
///
/// 更早的配置里 `app_icon` 只是旧版本任意一次保存时写下的默认值（`standard`），
/// 用户没做过选择——升级时一律改用几何鸭；从 4 起（本版本写下的选择）才认用户的值。
const APP_ICON_CHOICE_MIN_SCHEMA_VERSION: u32 = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub schema_version: u32,
    pub selected_remote_id: Option<String>,
    pub audio_endpoint_id: Option<String>,
    pub audio_endpoint_name: Option<String>,
    pub gain_db: f32,
    pub voice_trigger_mode: VoiceTriggerMode,
    /// 连接页选择的输入工具（微信输入法 / 豆包输入法 / 其他工具）。
    pub voice_input_tool: Option<VoiceInputTool>,
    pub launch_at_login: bool,
    /// 启动时是否自动打开主面板（设置页「启动行为」第二项，默认 **开启**）。
    ///
    /// 对齐 Mac `AppSettings.openMainWindowAtLaunch`：关闭后普通启动只驻留托盘，
    /// 用户从托盘或再次双击快捷方式打开。未完成首次设置或本次启动前刚完成更新时
    /// 仍会显示主面板（判定见 `sayall_windows_app` 的启动可见性）。
    pub open_window_at_launch: bool,
    pub check_prerelease_updates: bool,
    /// RC003 三键增强捕获的用户意图（按键页开关）。默认 **关闭**——
    /// 只有用户主动打开过才为 true。注意它与「计划任务是否还在系统里」
    /// 是两回事：关闭开关只结束助手、任务保留（授权保留，避免重复 UAC），
    /// 所以不能拿任务的存在与否当这个开关的状态。
    pub rc003_capture_enabled: bool,
    /// Phase 3：用户已同意 BthPort 敏感日志的 HKLM 配置并完成重启的授权记录。
    /// 与 Helper 授权（计划任务/reauth 标记）相互独立——ETW 三键不依赖 Helper。
    /// 2026-12-05 起安装器在安装授权内直接写配置，门控同时认可「注册表已配置」；
    /// 本字段保留作诊断与历史记录。
    pub rc003_etw_config_authorized: bool,
    /// 「三键默认开启」（2026-12-05 产品决定）：安装授权即启用三键 ETW 捕获。
    /// 默认 **开启**，与「全按键支持」开关（Helper 报告层）相互独立；老配置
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
            audio_endpoint_id: None,
            audio_endpoint_name: None,
            gain_db: 0.0,
            voice_trigger_mode: VoiceTriggerMode::Hold,
            voice_input_tool: None,
            launch_at_login: false,
            open_window_at_launch: true,
            check_prerelease_updates: false,
            rc003_capture_enabled: false,
            rc003_etw_config_authorized: false,
            rc003_three_key_enabled: true,
            lock_mapping_selection: true,
            local_transcript_history_enabled: false,
            local_original_audio_recording_enabled: false,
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
    fn voice_input_tool_defaults_to_none_and_round_trips() {
        // 老配置没有这个字段：必须落成 None（由界面按当前快捷键推断一次），
        // 不能在 Rust 侧替用户猜成某个工具。
        let settings: AppSettings = serde_json::from_str(
            r#"{"schema_version":3,"gain_db":0.0,"voice_trigger_mode":"hold"}"#,
        )
        .unwrap();
        assert_eq!(settings.voice_input_tool, None);

        for tool in [
            VoiceInputTool::Wechat,
            VoiceInputTool::Doubao,
            VoiceInputTool::Vokie,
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
    /// 配置，重启后三键即可用，不依赖「全按键支持」开关（Helper 报告层）。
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
}
