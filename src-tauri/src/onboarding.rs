//! Onboarding（首次使用设置向导）状态与迁移判定。
//!
//! 规范来源：Mac 仓 `origin/main` 的 `feature/first-run-onboarding/PRODUCT_SPEC.md`
//! 与 `platform-windows.md`；Windows 设计稿
//! `artifacts/design/2026-10-04-onboarding-design.html`（§6 持久化与生命周期）。
//!
//! 落点刻意独立于 `settings.json`：向导事务里要保存 `KeyChord`（sayall-windows
//! 类型，core 不引入按键类型），与 `voice-hold-hotkey.json` / `other-voice-hotkey.json`
//! 同款独立 JSON 文件、同一配置目录。
//!
//! 迁移规则（设计稿 §6.2）：
//! - 无向导状态文件、也没有任何旧安装证据 → 全新安装，从「欢迎」开始；
//! - 无向导状态文件、但存在旧安装证据（settings / 按键映射 / 快捷键文件任一）
//!   → 老用户，直接标记为当前流程版本已完成，不强制重走向导；
//! - 状态文件损坏 → 保守修复：有旧安装证据按老用户、否则按全新，绝不静默丢弃。

use serde::{Deserialize, Deserializer, Serialize};
use std::path::{Path, PathBuf};

use sayall_core::VoiceInputTool;
use sayall_windows::send_input::KeyChord;

/// 当前向导流程版本。新增真正必要的能力门禁时递增，并按 `completed_version`
/// 决定补跑范围（本版只预留字段）。
pub const CURRENT_FLOW_VERSION: u32 = 1;
/// 迁移与状态文件的一次性版本位：防止「第二次启动被误判为老用户」
/// （Mac 侧对应 Bug：2026-08-11-existing-users-forced-through-onboarding）。
pub const CURRENT_MIGRATION_VERSION: u32 = 1;
/// 向导状态文件名（与 settings.json 同目录）。
pub const STATE_FILE_NAME: &str = "onboarding.json";
/// 升级判定使用的「旧安装证据」文件；只检查存在性，不解析内容。
pub const INSTALL_EVIDENCE_FILES: [&str; 4] = [
    "settings.json",
    "button-mappings.json",
    "voice-hold-hotkey.json",
    "other-voice-hotkey.json",
];

/// 向导步骤（前端决定导航顺序；2026-12-07 起删除原「全按键支持」说明步骤）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingStep {
    Welcome,
    ControlSource,
    Remote,
    Audio,
    VoiceTool,
    VoiceTest,
    Controls,
    Complete,
}

impl OnboardingStep {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Welcome => "welcome",
            Self::ControlSource => "control_source",
            Self::Remote => "remote",
            Self::Audio => "audio",
            Self::VoiceTool => "voice_tool",
            Self::VoiceTest => "voice_test",
            Self::Controls => "controls",
            Self::Complete => "complete",
        }
    }
}

/// 所选控制来源（2026-12-25 统一移动端入口）：两款小米实体遥控器与「移动端连接」
/// （手机 App / 微信小程序在连接页内选择）。旧进度文件里的 phone_app / web_remote
/// 反序列化时并入 Mobile；缺失（旧进度）由前端按推荐的 2 Pro 继续。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingControlSource {
    XiaomiRc003,
    XiaomiRc001,
    Mobile,
}

impl OnboardingControlSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::XiaomiRc003 => "xiaomi_rc003",
            Self::XiaomiRc001 => "xiaomi_rc001",
            Self::Mobile => "mobile",
        }
    }
}

pub fn parse_control_source(value: &str) -> Option<OnboardingControlSource> {
    Some(match value {
        "xiaomi_rc003" => OnboardingControlSource::XiaomiRc003,
        "xiaomi_rc001" => OnboardingControlSource::XiaomiRc001,
        "mobile" | "phone_app" | "web_remote" => OnboardingControlSource::Mobile,
        _ => return None,
    })
}

impl<'de> Deserialize<'de> for OnboardingControlSource {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(parse_control_source(&value).unwrap_or(OnboardingControlSource::XiaomiRc003))
    }
}

impl<'de> Deserialize<'de> for OnboardingStep {
    /// 未知值（更旧/更新版本写入）一律归一化为「欢迎」，不允许一个陌生步骤名
    /// 把整份状态打成解析失败（设计稿 §6：旧 step 可解码、中断可续接）。
    /// 2026-12-07 例外：已删除的 `full_key` 归一化为它的下一步 `voice_tool`，
    /// 升级用户不会被送回欢迎页重走。
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "welcome" => Self::Welcome,
            "control_source" => Self::ControlSource,
            "remote" => Self::Remote,
            // 已删除步骤的续接迁移（2026-12-07）：停在旧第④步的进度直接前进一步。
            "full_key" => Self::VoiceTool,
            "audio" => Self::Audio,
            "voice_tool" => Self::VoiceTool,
            "voice_test" => Self::VoiceTest,
            "controls" => Self::Controls,
            "complete" => Self::Complete,
            _ => Self::Welcome,
        })
    }
}

/// IPC 入参用：只接受已知步骤名；未知值由命令层拒绝并留日志。
pub fn parse_step(value: &str) -> Option<OnboardingStep> {
    Some(match value {
        "welcome" => OnboardingStep::Welcome,
        "control_source" => OnboardingStep::ControlSource,
        "remote" => OnboardingStep::Remote,
        "audio" => OnboardingStep::Audio,
        "voice_tool" => OnboardingStep::VoiceTool,
        "voice_test" => OnboardingStep::VoiceTest,
        "controls" => OnboardingStep::Controls,
        "complete" => OnboardingStep::Complete,
        _ => return None,
    })
}

/// 向导事务中的 staged 语音绑定（设计稿 §5.4 / §6）。
///
/// 语义：用户在第⑤步选择输入工具时**立即**把「工具 + 按住说话快捷键」应用到
/// 运行时与正式配置（保证第⑤步真实验证可用），同时保存进入向导前的正式值作为
/// 回滚快照；只有真实验证通过（完成向导）才提交（清除快照、保留当前值）。
/// 退出未完成流程（下次启动）、重跑向导时回滚到快照，保证老用户的选择不被
/// 未验证的向导过程永久覆盖。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct OnboardingStagedBinding {
    /// 暂存的输入工具。
    pub tool: Option<VoiceInputTool>,
    /// 暂存的按住说话快捷键（None = 不按键）。
    pub voice_hotkey: Option<KeyChord>,
    /// 进入向导前的正式输入工具（回滚目标）。
    pub revert_tool: Option<VoiceInputTool>,
    /// 进入向导前的正式按住说话快捷键（回滚目标）。
    pub revert_voice_hotkey: Option<KeyChord>,
}

/// 持久化的向导状态（`onboarding.json`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnboardingState {
    pub flow_version: u32,
    pub completed_version: u32,
    pub step: OnboardingStep,
    /// 所选控制来源；旧状态文件缺失时为 None（前端按推荐的实体遥控器继续）。
    pub control_source: Option<OnboardingControlSource>,
    pub migration_version: u32,
    /// 设置页「重新运行向导」进入的向导（此前已走过当前流程版本）：允许用户跳过。
    pub allow_skip: bool,
    /// 未提交的 staged 语音绑定；None = 没有进行中的事务。
    pub staged: Option<OnboardingStagedBinding>,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self {
            flow_version: CURRENT_FLOW_VERSION,
            completed_version: 0,
            step: OnboardingStep::Welcome,
            control_source: None,
            migration_version: CURRENT_MIGRATION_VERSION,
            allow_skip: false,
            staged: None,
        }
    }
}

impl OnboardingState {
    /// 读入归一化：0 版本号补齐为当前版本；已完成状态下清掉过期的允许跳过标记。
    pub fn normalized(mut self) -> Self {
        if self.flow_version == 0 {
            self.flow_version = CURRENT_FLOW_VERSION;
        }
        if self.migration_version == 0 {
            self.migration_version = CURRENT_MIGRATION_VERSION;
        }
        if self.completed_version >= self.flow_version {
            self.allow_skip = false;
        }
        self
    }

    /// 未完成当前流程版本 = 向导进行中（完成前不允许进入主界面）。
    pub fn is_active(&self) -> bool {
        self.completed_version < self.flow_version
    }

    pub fn view(&self) -> OnboardingStateView {
        OnboardingStateView {
            flow_version: self.flow_version,
            completed_version: self.completed_version,
            step: self.step.as_str(),
            is_active: self.is_active(),
            allow_skip: self.allow_skip,
            control_source: self.control_source.map(OnboardingControlSource::as_str),
        }
    }
}

/// 返回给前端的只读视图（camelCase，与既有 IPC 约定一致）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingStateView {
    pub flow_version: u32,
    pub completed_version: u32,
    pub step: &'static str,
    pub is_active: bool,
    pub allow_skip: bool,
    pub control_source: Option<&'static str>,
}

/// 无状态文件时的初次判定：有任何旧安装证据即为老用户，直接标记完成。
pub fn resolve_initial_state(install_evidence: bool) -> OnboardingState {
    OnboardingState {
        completed_version: if install_evidence {
            CURRENT_FLOW_VERSION
        } else {
            0
        },
        ..OnboardingState::default()
    }
}

pub fn state_path(settings_path: &Path) -> PathBuf {
    settings_path.with_file_name(STATE_FILE_NAME)
}

/// 旧安装证据：配置目录里任一已知配置文件存在（不解析内容）。
pub fn install_evidence_exists(settings_path: &Path) -> bool {
    let Some(directory) = settings_path.parent() else {
        return false;
    };
    INSTALL_EVIDENCE_FILES
        .iter()
        .any(|name| directory.join(name).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sayall-onboarding-{tag}-{}-{}",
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

    #[test]
    fn fresh_install_starts_active_from_welcome() {
        let state = resolve_initial_state(false);
        assert!(state.is_active());
        assert_eq!(state.completed_version, 0);
        assert_eq!(state.step, OnboardingStep::Welcome);
        assert_eq!(state.flow_version, CURRENT_FLOW_VERSION);
        assert_eq!(state.migration_version, CURRENT_MIGRATION_VERSION);
    }

    #[test]
    fn existing_install_is_migrated_to_completed_without_touching_other_fields() {
        let state = resolve_initial_state(true);
        assert!(!state.is_active());
        assert_eq!(state.completed_version, CURRENT_FLOW_VERSION);
        assert_eq!(state.step, OnboardingStep::Welcome);
    }

    #[test]
    fn control_source_step_and_selection_round_trip_with_legacy_files_readable() {
        assert_eq!(
            parse_step("control_source"),
            Some(OnboardingStep::ControlSource)
        );
        assert_eq!(OnboardingStep::ControlSource.as_str(), "control_source");
        assert_eq!(parse_step("control_sources"), None);
        assert_eq!(
            parse_control_source("xiaomi_rc003"),
            Some(OnboardingControlSource::XiaomiRc003)
        );
        assert_eq!(
            parse_control_source("xiaomi_rc001"),
            Some(OnboardingControlSource::XiaomiRc001)
        );
        assert_eq!(
            parse_control_source("mobile"),
            Some(OnboardingControlSource::Mobile)
        );
        // 旧版本保存的手机 App / 微信小程序来源并入统一移动端入口。
        assert_eq!(
            parse_control_source("phone_app"),
            Some(OnboardingControlSource::Mobile)
        );
        assert_eq!(
            parse_control_source("web_remote"),
            Some(OnboardingControlSource::Mobile)
        );
        assert_eq!(parse_control_source("weird"), None);

        let mut state = OnboardingState::default();
        state.step = OnboardingStep::ControlSource;
        state.control_source = Some(OnboardingControlSource::Mobile);
        let encoded = serde_json::to_string(&state).unwrap();
        assert!(encoded.contains("\"step\":\"control_source\""));
        assert!(encoded.contains("\"control_source\":\"mobile\""));
        let decoded: OnboardingState = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, state);
        assert_eq!(decoded.view().step, "control_source");
        assert_eq!(decoded.view().control_source, Some("mobile"));

        // 旧状态文件保存 phone_app / web_remote：可读并归一化为 mobile。
        let legacy_mobile: OnboardingState = serde_json::from_str(
            r#"{"flow_version":1,"completed_version":0,"step":"remote","control_source":"phone_app","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_mobile.control_source,
            Some(OnboardingControlSource::Mobile)
        );
        assert_eq!(legacy_mobile.view().control_source, Some("mobile"));

        // 旧状态文件没有 control_source 字段：可读且为 None（前端按实体遥控器继续）。
        let legacy: OnboardingState = serde_json::from_str(
            r#"{"flow_version":1,"completed_version":0,"step":"remote","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(legacy.step, OnboardingStep::Remote);
        assert_eq!(legacy.control_source, None);
        assert_eq!(legacy.view().control_source, None);

        // 未知控制来源不破坏反序列化，回退推荐的实体遥控器。
        let unknown: OnboardingState = serde_json::from_str(
            r#"{"flow_version":1,"completed_version":0,"step":"remote","control_source":"weird","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(
            unknown.control_source,
            Some(OnboardingControlSource::XiaomiRc003)
        );
    }

    #[test]
    fn state_json_round_trips_and_unknown_step_falls_back_to_welcome() {
        let mut state = OnboardingState::default();
        state.step = OnboardingStep::VoiceTest;
        state.completed_version = 0;
        let encoded = serde_json::to_string(&state).unwrap();
        assert!(encoded.contains("\"step\":\"voice_test\""));
        let decoded: OnboardingState = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, state);

        // 已删除步骤（原第④步 full_key）的旧进度前进一步，不回落成 Welcome。
        let decoded: OnboardingState = serde_json::from_str(
            r#"{"flow_version":1,"completed_version":0,"step":"full_key","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(decoded.step, OnboardingStep::VoiceTool);
        assert!(decoded.is_active());

        // 陌生步骤名不允许把整份状态打成解析失败：归一化为 Welcome，其余字段保留。
        let decoded: OnboardingState = serde_json::from_str(
            r#"{"flow_version":1,"completed_version":0,"step":"legacy_step","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(decoded.step, OnboardingStep::Welcome);
        assert!(decoded.is_active());
    }

    #[test]
    fn allow_skip_only_lives_while_active() {
        let mut state = resolve_initial_state(false);
        state.allow_skip = true;
        assert!(state.view().allow_skip);
        assert!(serde_json::to_string(&state.view())
            .unwrap()
            .contains("\"allowSkip\":true"));
        // allow_skip 落盘后重新读取保持 true（重跑向导中途退出重开仍可跳过）。
        let encoded = serde_json::to_string(&state).unwrap();
        let reloaded: OnboardingState = serde_json::from_str(&encoded).unwrap();
        assert!(reloaded.allow_skip);

        // 已完成状态下过期的允许跳过标记一律读掉。
        state.completed_version = CURRENT_FLOW_VERSION;
        let normalized = state.normalized();
        assert!(!normalized.allow_skip);
        assert!(!normalized.view().allow_skip);
    }

    #[test]
    fn state_without_staged_field_stays_readable_and_staged_round_trips() {
        // 旧状态（没有 staged 字段）继续可读。
        let decoded: OnboardingState = serde_json::from_str(
            r#"{"flow_version":1,"completed_version":0,"step":"voice_tool","migration_version":1}"#,
        )
        .unwrap();
        assert_eq!(decoded.staged, None);
        // 旧状态（没有 allow_skip 字段）默认不允许跳过，行为与升级前一致。
        assert!(!decoded.allow_skip);

        // staged 事务快照往返（工具 + 快捷键 + 回滚目标）。
        let mut state = OnboardingState::default();
        state.step = OnboardingStep::VoiceTool;
        state.staged = Some(OnboardingStagedBinding {
            tool: Some(VoiceInputTool::Other),
            voice_hotkey: Some(KeyChord {
                keys: vec![sayall_windows::send_input::KeyCode::RightAlt],
            }),
            revert_tool: Some(VoiceInputTool::Vokie),
            revert_voice_hotkey: Some(KeyChord {
                keys: vec![
                    sayall_windows::send_input::KeyCode::LeftControl,
                    sayall_windows::send_input::KeyCode::LeftWindows,
                ],
            }),
        });
        let encoded = serde_json::to_string(&state).unwrap();
        assert!(encoded.contains("\"staged\""));
        assert!(encoded.contains("\"right_alt\""));
        let decoded: OnboardingState = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn parse_step_rejects_unknown_values_for_ipc() {
        assert_eq!(parse_step("voice_tool"), Some(OnboardingStep::VoiceTool));
        assert_eq!(parse_step("full_key"), None);
        assert_eq!(parse_step("complete"), Some(OnboardingStep::Complete));
        assert_eq!(parse_step("legacy_step"), None);
        assert_eq!(parse_step(""), None);
    }

    #[test]
    fn install_evidence_is_any_known_config_file_and_excludes_state_file() {
        let dir = unique_dir("evidence");
        let settings_path = dir.join("settings.json");
        assert!(!install_evidence_exists(&settings_path));

        std::fs::write(dir.join(STATE_FILE_NAME), "{}").unwrap();
        assert!(!install_evidence_exists(&settings_path));

        std::fs::write(&settings_path, "{}").unwrap();
        assert!(install_evidence_exists(&settings_path));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn install_evidence_covers_button_mapping_and_hotkey_files() {
        let dir = unique_dir("evidence-files");
        let settings_path = dir.join("settings.json");
        std::fs::write(dir.join("voice-hold-hotkey.json"), "null").unwrap();
        assert!(install_evidence_exists(&settings_path));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn state_path_is_sibling_of_settings_file() {
        let path = state_path(Path::new("/tmp/sayall/settings.json"));
        assert_eq!(path, PathBuf::from("/tmp/sayall/onboarding.json"));
    }
}
