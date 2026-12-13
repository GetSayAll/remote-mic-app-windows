//! Typeless 安装 / 运行检测（只读进程名与公开安装登记，不读路径、不读配置）。
//!
//! 用途一：Typeless 与语音输入工具、Vokie 共用 **Right Alt**。Typeless 运行时若用户切到
//! 语音输入工具，语音输入工具收不到语音键；连接页和向导要先提醒并阻断。Vokie 的优先级最高：
//! Vokie 在运行时 Typeless 不影响 Vokie，所以只在选择语音输入工具时提示退出 Typeless。
//!
//! 用途二（2026-11-29）：用户选择 Typeless 但它没有运行时，要像 Vokie 一样给出
//! 「打开 Typeless」入口与「重新检测」按钮；没安装时给出官网入口。
//!
//! 只使用 Toolhelp 进程快照与卸载表 / 开始菜单 / App Paths 这类公开登记；
//! 绝不读取 Typeless 的私有配置、数据库、内存或协议，也不把进程路径写入日志。

/// 安装判据来源：用于日志定位误报，不对外展示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypelessInstallSource {
    UninstallRegistry,
    StartMenu,
    AppPaths,
}

impl TypelessInstallSource {
    pub fn label(self) -> &'static str {
        match self {
            TypelessInstallSource::UninstallRegistry => "uninstall_registry",
            TypelessInstallSource::StartMenu => "start_menu",
            TypelessInstallSource::AppPaths => "app_paths",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypelessInstallation {
    pub installed: bool,
    pub source: Option<TypelessInstallSource>,
    pub running: bool,
}

impl TypelessInstallation {
    pub fn source_label(self) -> &'static str {
        self.source
            .map(TypelessInstallSource::label)
            .unwrap_or("none")
    }
}

/// 进程名是否就是 Typeless 主程序（不区分大小写；不做包含匹配，避免把
/// `TypelessHelper.exe` 之类的辅助进程误当成交互主程序）。
pub fn matches_typeless_process(name: &str) -> bool {
    name.eq_ignore_ascii_case("Typeless.exe")
}

/// 安装项名称匹配：大小写不敏感地包含 "typeless"（如 `Typeless 2.13.0`）。
pub fn matches_typeless_install_name(name: &str) -> bool {
    name.to_lowercase().contains("typeless")
}

#[cfg(windows)]
pub fn running() -> bool {
    crate::vokie::any_process_name_matches(matches_typeless_process)
}

#[cfg(not(windows))]
pub fn running() -> bool {
    false
}

#[cfg(windows)]
pub fn detect() -> TypelessInstallation {
    let running = running();
    for probe in [
        TypelessInstallSource::UninstallRegistry,
        TypelessInstallSource::StartMenu,
        TypelessInstallSource::AppPaths,
    ] {
        if probe_matches(probe) {
            return TypelessInstallation {
                installed: true,
                source: Some(probe),
                running,
            };
        }
    }
    TypelessInstallation {
        installed: false,
        source: None,
        running,
    }
}

#[cfg(not(windows))]
pub fn detect() -> TypelessInstallation {
    TypelessInstallation {
        installed: false,
        source: None,
        running: false,
    }
}

#[cfg(windows)]
fn probe_matches(source: TypelessInstallSource) -> bool {
    match source {
        TypelessInstallSource::UninstallRegistry => {
            crate::vokie::uninstall_has_matching(&matches_typeless_install_name)
        }
        TypelessInstallSource::StartMenu => {
            crate::vokie::start_menu_find_matching(&matches_typeless_install_name).is_some()
        }
        TypelessInstallSource::AppPaths => crate::vokie::app_paths_has_exe("Typeless.exe"),
    }
}

/// 启动 Typeless（连接页 / 向导「打开 Typeless」按钮）。
///
/// 入口按可靠性排序：卸载表 `DisplayIcon`（本机实测 `…\Typeless.exe,0`）→
/// 开始菜单快捷方式。只用于启动，**路径不写日志**（隐私红线）。
#[cfg(windows)]
pub fn launch() -> Result<(), String> {
    crate::vokie::launch_named_app(
        &matches_typeless_install_name,
        || crate::vokie::uninstall_display_icon_matching(&matches_typeless_install_name),
        "没有找到 Typeless 的启动入口，请从开始菜单手动打开",
    )
}

#[cfg(not(windows))]
pub fn launch() -> Result<(), String> {
    Err("打开应用仅在 Windows 上可用".to_owned())
}

/// 退出 Typeless（连接页冲突卡「退出 Typeless」按钮）。
///
/// 只结束精确匹配的 `Typeless.exe` 进程；不读路径、不读配置、不请求提权。
/// Electron 的渲染/GPU 子进程在 Windows 上通常也叫 `Typeless.exe`，会一起结束。
#[cfg(windows)]
pub fn quit() -> Result<crate::vokie::QuitProcessesResult, String> {
    crate::vokie::terminate_processes_matching(matches_typeless_process)
}

#[cfg(not(windows))]
pub fn quit() -> Result<crate::vokie::QuitProcessesResult, String> {
    Err("退出应用仅在 Windows 上可用".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_only_the_typeless_main_process() {
        assert!(matches_typeless_process("Typeless.exe"));
        assert!(matches_typeless_process("typeless.EXE"));
        assert!(!matches_typeless_process("Typeless"));
        assert!(!matches_typeless_process("TypelessHelper.exe"));
        assert!(!matches_typeless_process("NotTypeless.exe"));
        assert!(!matches_typeless_process(""));
    }

    #[test]
    fn matches_typeless_install_entries_case_insensitively() {
        assert!(matches_typeless_install_name("Typeless 2.13.0"));
        assert!(matches_typeless_install_name("Typeless.lnk"));
        assert!(matches_typeless_install_name("我的 Typeless"));
        assert!(!matches_typeless_install_name("Vokie"));
        assert!(!matches_typeless_install_name(""));
    }

    #[test]
    fn detection_source_labels_are_stable() {
        assert_eq!(
            TypelessInstallSource::UninstallRegistry.label(),
            "uninstall_registry"
        );
        assert_eq!(TypelessInstallSource::StartMenu.label(), "start_menu");
        assert_eq!(TypelessInstallSource::AppPaths.label(), "app_paths");
        assert_eq!(
            TypelessInstallation {
                installed: false,
                source: None,
                running: false,
            }
            .source_label(),
            "none"
        );
    }

    /// 真机取证（默认 `#[ignore]`，CI 不跑）：本机 Typeless 正在运行时必须命中。
    #[cfg(windows)]
    #[test]
    #[ignore = "真机取证：依赖本机实际运行的 Typeless"]
    fn detects_typeless_on_this_host() {
        assert!(running(), "本机没有检测到 Typeless.exe");
    }

    /// 真机取证（默认 `#[ignore]`，CI 不跑）：本机装有 Typeless 时必须命中安装检测。
    #[cfg(windows)]
    #[test]
    #[ignore = "真机取证：依赖本机实际安装的 Typeless"]
    fn detects_typeless_installation_on_this_host() {
        let result = detect();
        println!(
            "typeless installed={} source={} running={}",
            result.installed,
            result.source_label(),
            result.running
        );
        assert!(
            result.installed,
            "本机应检测到 Typeless（source={}）",
            result.source_label()
        );
    }

    /// 真机取证（默认 `#[ignore]`，CI 不跑）：本机装有 Typeless 时必须能解析启动入口。
    #[cfg(windows)]
    #[test]
    #[ignore = "真机取证：依赖本机实际安装的 Typeless"]
    fn launch_entry_resolves_on_this_machine() {
        let icon = crate::vokie::uninstall_display_icon_matching(&matches_typeless_install_name);
        let shortcut = crate::vokie::start_menu_find_matching(&matches_typeless_install_name);
        println!(
            "typeless launch entry: display_icon={} start_menu={}",
            icon.is_some(),
            shortcut.is_some()
        );
        assert!(
            icon.is_some() || shortcut.is_some(),
            "应能解析出至少一个启动入口"
        );
    }

    #[cfg(windows)]
    #[test]
    fn process_scan_can_be_used_with_a_positive_control() {
        // 复用 Vokie 的同一遍历器；这里用自身进程名确认遍历不是空转。
        let own = std::env::current_exe().expect("current exe");
        let stem = own
            .file_stem()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        assert!(!stem.is_empty());
        let stem_lower = stem.to_ascii_lowercase();
        assert!(crate::vokie::any_process_name_matches(|name| {
            let lowered = name.to_ascii_lowercase();
            let trimmed = lowered.strip_suffix(".exe").unwrap_or(&lowered);
            trimmed == stem_lower
        }));
    }
}
