//! 预设应用动作（对齐 Mac `PresetApplication`）：按键映射可打开常用应用。
//!
//! 语义与 Mac 一致：**已运行 → 恢复窗口并前置；未运行 → 启动**。
//! 只用公开 API：注册表 App Paths 探测安装、工具帮助进程快照找已运行
//! 实例、窗口枚举前置、ShellExecuteW 启动（短命线程内做 COM 初始化，
//! 避免引擎线程套间约束）。
//!
//! 预设表仅列出常见应用；未安装项在 UI 中不展示（Mac
//! `installedBundleIdentifiers` 同款过滤）。

use serde::{Deserialize, Serialize};

/// UI 侧预设应用条目（`list_preset_apps` 返回）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetAppInfo {
    pub id: String,
    pub name: String,
    pub installed: bool,
    /// 探测到的真实可执行文件路径；Store 应用或未安装时为 None。
    pub path: Option<String>,
}

/// 预设应用定义。
pub struct PresetApp {
    pub id: &'static str,
    pub name: &'static str,
    /// 进程/窗口匹配用可执行文件名（大小写不敏感；含不同版本命名）。
    pub exe_names: &'static [&'static str],
    /// 额外安装位置候选（`%ENV%` 模板；探测与启动共用，按顺序取首个存在项）。
    pub install_paths: &'static [&'static str],
    /// 开始菜单快捷方式名（不含 .lnk）：覆盖自定义安装目录的兜底探测，
    /// 命中且解析出的目标 exe 属于 `exe_names` 才算已安装。
    pub shortcut_names: &'static [&'static str],
}

/// 「打开应用」分组实际展示的预设（顺序即界面顺序，2026-10-23 用户定稿）。
///
/// 表内其余条目是旧版本用过的目标，只为已有按键映射 / 组合动作保留可执行解析，
/// 不再出现在选择列表里。
pub const DEFAULT_PRESET_IDS: &[&str] = &[
    "sayall",
    "wechat",
    "netease_music",
    "chrome",
    "chatgpt",
    "workbuddy",
    "dimagent",
    "vokie",
    "notepad",
    "qq",
    "claude",
    "jianying",
    "douyin",
    "wps",
    "qoder",
    "deepseek",
];

/// 预设应用表（对齐 Mac 预设 + Windows 常见项）。无线麦自身排首位
/// （对齐 Mac `PresetApplication.remoteMic`，恒为已安装）。
///
/// 安装探测（任一命中即视为已安装）：System32 直存或 App Paths 注册表 →
/// `install_paths` 候选路径 → 开始菜单快捷方式（解析目标 exe 与 `exe_names`
/// 比对）→ 已登记的 AppsFolder AUMID（Microsoft Store 包，如 ChatGPT）。
/// 未安装的条目由 UI 过滤，不在"打开应用"列表展示。
pub const PRESET_APPS: &[PresetApp] = &[
    PresetApp {
        id: "sayall",
        name: "无线麦 SayAll",
        exe_names: &["sayall-windows-app.exe"],
        install_paths: &[],
        shortcut_names: &[],
    },
    PresetApp {
        id: "wechat",
        name: "微信",
        exe_names: &["WeChat.exe", "Weixin.exe"],
        install_paths: &[
            "%ProgramFiles%\\Tencent\\WeChat\\WeChat.exe",
            "%ProgramFiles(x86)%\\Tencent\\WeChat\\WeChat.exe",
        ],
        shortcut_names: &["微信", "WeChat"],
    },
    PresetApp {
        id: "workbuddy",
        name: "WorkBuddy",
        exe_names: &["WorkBuddy.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\WorkBuddy\\WorkBuddy.exe",
            "%LOCALAPPDATA%\\WorkBuddy\\WorkBuddy.exe",
        ],
        shortcut_names: &["WorkBuddy"],
    },
    PresetApp {
        id: "chatgpt",
        name: "ChatGPT",
        exe_names: &["ChatGPT.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\ChatGPT\\ChatGPT.exe",
            "%LOCALAPPDATA%\\ChatGPT\\ChatGPT.exe",
        ],
        shortcut_names: &["ChatGPT"],
    },
    PresetApp {
        id: "chrome",
        name: "Chrome 浏览器",
        exe_names: &["chrome.exe"],
        // Chrome 默认装在 Program Files；企业/便携安装还可能落在用户目录。
        // 只有 App Paths 时，64 位进程的 ShellExecute 解析不到 32 位安装器
        // 写入的注册表视图（2026-12-06 现场：列表显示已安装却打不开）。
        install_paths: &[
            "%ProgramFiles%\\Google\\Chrome\\Application\\chrome.exe",
            "%ProgramFiles(x86)%\\Google\\Chrome\\Application\\chrome.exe",
            "%LOCALAPPDATA%\\Google\\Chrome\\Application\\chrome.exe",
        ],
        shortcut_names: &["Google Chrome"],
    },
    PresetApp {
        id: "notepad",
        name: "记事本",
        exe_names: &["notepad.exe"],
        install_paths: &[],
        shortcut_names: &[],
    },
    PresetApp {
        id: "calc",
        name: "计算器",
        exe_names: &["calc.exe", "CalculatorApp.exe"],
        install_paths: &[],
        shortcut_names: &[],
    },
    PresetApp {
        id: "explorer",
        name: "文件资源管理器",
        exe_names: &["explorer.exe"],
        install_paths: &[],
        shortcut_names: &[],
    },
    PresetApp {
        id: "netease_music",
        name: "网易云音乐",
        exe_names: &["cloudmusic.exe"],
        install_paths: &[],
        shortcut_names: &["网易云音乐", "CloudMusic"],
    },
    // 2026-10-02 扩充：这些应用常装在自定义目录（如 D:\Apps\vokie），
    // App Paths 与 System32 探测覆盖不到，必须走候选路径/开始菜单兜底。
    PresetApp {
        id: "vokie",
        name: "Vokie",
        exe_names: &["Vokie.exe"],
        install_paths: &["%LOCALAPPDATA%\\Programs\\Vokie\\Vokie.exe"],
        shortcut_names: &["Vokie"],
    },
    PresetApp {
        id: "vscode",
        name: "Visual Studio Code",
        exe_names: &["Code.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe",
            "%ProgramFiles%\\Microsoft VS Code\\Code.exe",
        ],
        shortcut_names: &["Visual Studio Code", "VS Code"],
    },
    PresetApp {
        id: "cursor",
        name: "Cursor",
        exe_names: &["Cursor.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\cursor\\Cursor.exe",
            "%ProgramFiles%\\cursor\\Cursor.exe",
        ],
        shortcut_names: &["Cursor"],
    },
    PresetApp {
        id: "dimagent",
        name: "DimAgent",
        exe_names: &["DimAgent.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\DimAgent\\DimAgent.exe",
            "%ProgramFiles%\\DimAgent\\DimAgent.exe",
        ],
        shortcut_names: &["DimAgent"],
    },
    PresetApp {
        id: "qq",
        name: "QQ",
        exe_names: &["QQ.exe"],
        install_paths: &[
            "%ProgramFiles%\\Tencent\\QQNT\\QQ.exe",
            "%ProgramFiles(x86)%\\Tencent\\QQ\\Bin\\QQ.exe",
        ],
        shortcut_names: &["QQ"],
    },
    PresetApp {
        id: "feishu",
        name: "飞书",
        exe_names: &["Feishu.exe", "Lark.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Feishu\\Feishu.exe",
            "%ProgramFiles%\\Feishu\\Feishu.exe",
            "%ProgramFiles%\\Lark\\Lark.exe",
        ],
        shortcut_names: &["飞书", "Lark"],
    },
    PresetApp {
        id: "hermes",
        name: "Hermes",
        exe_names: &["Hermes.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\Hermes\\Hermes.exe",
            "%LOCALAPPDATA%\\hermes\\hermes-agent\\apps\\desktop\\release\\win-unpacked\\Hermes.exe",
        ],
        shortcut_names: &["Hermes"],
    },
    PresetApp {
        id: "claude",
        name: "Claude",
        exe_names: &["Claude.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\AnthropicClaude\\Claude.exe",
            "%LOCALAPPDATA%\\Programs\\Claude\\Claude.exe",
        ],
        shortcut_names: &["Claude"],
    },
    PresetApp {
        id: "jianying",
        name: "剪映专业版",
        exe_names: &["JianyingPro.exe", "CapCut.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\JianyingPro\\JianyingPro.exe",
            "%ProgramFiles%\\JianyingPro\\JianyingPro.exe",
        ],
        shortcut_names: &["剪映专业版", "JianyingPro"],
    },
    PresetApp {
        id: "douyin",
        name: "抖音",
        exe_names: &["Douyin.exe", "Aweme.exe"],
        install_paths: &["%LOCALAPPDATA%\\Programs\\Douyin\\Douyin.exe"],
        shortcut_names: &["抖音", "Douyin"],
    },
    PresetApp {
        id: "wps",
        name: "WPS 演示",
        exe_names: &["wpp.exe", "wps.exe"],
        install_paths: &[
            "%ProgramFiles%\\Kingsoft\\WPS Office\\office6\\wpp.exe",
            "%ProgramFiles(x86)%\\Kingsoft\\WPS Office\\office6\\wpp.exe",
        ],
        shortcut_names: &["WPS 演示", "WPS Presentation"],
    },
    PresetApp {
        id: "qoder",
        name: "Qoder",
        exe_names: &["Qoder.exe"],
        install_paths: &[
            "%LOCALAPPDATA%\\Programs\\Qoder\\Qoder.exe",
            "%ProgramFiles%\\Qoder\\Qoder.exe",
        ],
        shortcut_names: &["Qoder"],
    },
    PresetApp {
        id: "deepseek",
        name: "DeepSeek",
        exe_names: &["DeepSeek.exe", "dsh.exe"],
        install_paths: &["%LOCALAPPDATA%\\Programs\\DeepSeek\\DeepSeek.exe"],
        shortcut_names: &["DeepSeek"],
    },
];

/// 展开 `%VAR%` 形式的安装路径模板；任一变量缺失返回 None。
fn expand_install_path(template: &str) -> Option<std::path::PathBuf> {
    let mut expanded = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('%') {
        expanded.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('%')?;
        let name = &after[..end];
        if name.is_empty() {
            return None;
        }
        expanded.push_str(&std::env::var(name).ok()?);
        rest = &after[end + 1..];
    }
    expanded.push_str(rest);
    (!expanded.is_empty()).then(|| std::path::PathBuf::from(expanded))
}

pub fn preset_app(id: &str) -> Option<&'static PresetApp> {
    PRESET_APPS.iter().find(|app| app.id == id)
}

/// 手动添加到应用库的预设：target 可以是预设 id、**探测到的**预设路径，
/// 或解析到同一可执行文件的 AppsFolder 注册目标。
///
/// 只按可执行文件精确匹配，避免把 `C:\Tools\notepad.exe` 这类同名自定义程序
/// 误认成预设；AppsFolder 目标先解析真实 exe 再比对预设路径。
fn preset_app_for_target_in(target: &str, presets: &[PresetAppInfo]) -> Option<&'static PresetApp> {
    if let Some(app) = preset_app(target) {
        return Some(app);
    }
    let target = target.trim();
    let by_path = |path: &str| {
        presets
            .iter()
            .find(|info| {
                info.path
                    .as_deref()
                    .is_some_and(|candidate| candidate.eq_ignore_ascii_case(path))
            })
            .and_then(|info| preset_app(&info.id))
    };
    if let Some(app) = by_path(target) {
        return Some(app);
    }
    #[cfg(windows)]
    if crate::registered_apps::is_registered_target(target) {
        if let Some(resolved) = crate::registered_apps::resolve_registered_executable_path(target) {
            if let Some(app) = by_path(&resolved) {
                return Some(app);
            }
        }
    }
    // Store 预设（如 ChatGPT）没有可比较的路径，只接受已知的完整 AUMID。
    presets
        .iter()
        .find(|info| {
            preset_aumid(&info.id).is_some_and(|aumid| {
                format!("shell:AppsFolder\\{aumid}").eq_ignore_ascii_case(target)
            })
        })
        .and_then(|info| preset_app(&info.id))
}

/// 应用库 target 是否属于某个内置预设；供 APP 适配页在加载时补齐预设标记。
pub fn preset_id_for_target(target: &str) -> Option<&'static str> {
    preset_app_for_target_in(target, cached_preset_apps()).map(|app| app.id)
}

/// 当前进程的预设探测快照：UI 首次列预设时填充，运行时路径匹配复用。
///
/// 安装/卸载预设后需重启应用才能刷新；避免每次打开应用都扫描开始菜单。
pub fn cached_preset_apps() -> &'static [PresetAppInfo] {
    static CACHE: std::sync::OnceLock<Vec<PresetAppInfo>> = std::sync::OnceLock::new();
    CACHE.get_or_init(probe_preset_apps)
}

/// 手动添加到应用库的预设：target 既可以是预设 id，也可以是可执行文件路径。
///
/// 用户手动添加 Chrome 后，`open_app` 的 target 是路径；聚焦仍应直接使用
/// Chrome 的预设快捷键，而不是退化成「只打开」。
pub(crate) fn preset_app_for_target(target: &str) -> Option<&'static PresetApp> {
    if let Some(app) = preset_app(target) {
        return Some(app);
    }
    preset_app_for_target_in(target, cached_preset_apps())
}

/// 按键动作 target 对应的前台可执行文件名。
///
/// 打开应用后真实前台窗口可能要几百毫秒才就绪；键位方案需要先用这个
/// 名字预备目标应用的覆盖层，避免下一次按键仍打到旧方案。
/// 前台可执行文件是否属于该 APP 适配 target（预设 id / 自定义路径 / 注册应用）。
///
/// 只比较路径或文件名，不读取窗口标题；用于把「当前前台 APP」映射到它的
/// 滚动区域档案。`.lnk` 按记录时的解析规则处理。
#[cfg(windows)]
pub(crate) fn target_matches_executable(target: &str, executable: &str) -> bool {
    let executable = executable.trim();
    if executable.is_empty() {
        return false;
    }
    if let Some(app) = preset_app(target) {
        let foreground_name = std::path::Path::new(executable)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(executable);
        return app
            .exe_names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(foreground_name));
    }
    let resolved = if crate::registered_apps::is_registered_target(target) {
        crate::registered_apps::resolve_registered_executable_path(target)
    } else if target.to_ascii_lowercase().ends_with(".lnk") {
        resolve_lnk(target).map(|shortcut| shortcut.exe_path)
    } else {
        Some(target.to_owned())
    };
    resolved.is_some_and(|path| path.eq_ignore_ascii_case(executable))
}

pub fn target_executable_name(target: &str) -> Option<String> {
    if let Some(app) = preset_app(target) {
        return app.exe_names.first().map(|name| (*name).to_owned());
    }
    #[cfg(windows)]
    if target.to_ascii_lowercase().ends_with(".lnk") {
        if let Some(resolved) = resolve_lnk(target) {
            return std::path::Path::new(&resolved.exe_path)
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_owned);
        }
    }
    std::path::Path::new(target)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
}

/// 预设应用解析出的启动位置（候选路径或开始菜单快捷方式）。
#[cfg(windows)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PresetLaunchTarget {
    exe_path: String,
    arguments: Option<String>,
    working_dir: Option<String>,
    /// 诊断日志用来源：`install_path` | `start_menu_shortcut`。
    source: &'static str,
}

/// 开始菜单快捷方式索引：文件名去 `.lnk` 后小写 → 完整路径。
/// 覆盖自定义安装目录（App Paths/System32 探测不到的应用）。
#[cfg(windows)]
fn start_menu_shortcuts() -> Vec<(String, std::path::PathBuf)> {
    let mut out = Vec::new();
    for root in [
        std::env::var_os("APPDATA").map(|value| {
            std::path::PathBuf::from(value).join(r"Microsoft\Windows\Start Menu\Programs")
        }),
        std::env::var_os("ProgramData").map(|value| {
            std::path::PathBuf::from(value).join(r"Microsoft\Windows\Start Menu\Programs")
        }),
    ]
    .into_iter()
    .flatten()
    {
        collect_start_menu_shortcuts(&root, &mut out);
    }
    out
}

/// 递归收集目录下的 `.lnk`（索引构建的独立步骤，便于用临时目录测试）。
#[cfg(windows)]
fn collect_start_menu_shortcuts(
    dir: &std::path::Path,
    out: &mut Vec<(String, std::path::PathBuf)>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_start_menu_shortcuts(&path, out);
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if name.len() <= 4 || !name.to_ascii_lowercase().ends_with(".lnk") {
            continue;
        }
        out.push((name[..name.len() - 4].to_lowercase(), path));
    }
}

/// 解析预设应用启动位置：先按 `install_paths` 候选路径（存在即用），
/// 再按开始菜单快捷方式（名称匹配 + 解析出的 exe 名与 `exe_names` 比对）。
#[cfg(windows)]
fn preset_launch_target(
    app: &PresetApp,
    shortcuts: &[(String, std::path::PathBuf)],
) -> Option<PresetLaunchTarget> {
    for template in app.install_paths {
        let Some(path) = expand_install_path(template) else {
            continue;
        };
        if path.is_file() {
            return Some(PresetLaunchTarget {
                exe_path: path.to_string_lossy().into_owned(),
                arguments: None,
                working_dir: None,
                source: "install_path",
            });
        }
    }
    if app.shortcut_names.is_empty() {
        return None;
    }
    let wanted: Vec<String> = app
        .shortcut_names
        .iter()
        .map(|name| name.to_lowercase())
        .collect();
    let exe_names: Vec<String> = app
        .exe_names
        .iter()
        .map(|name| name.to_lowercase())
        .collect();
    for (stem, path) in shortcuts {
        if !wanted.iter().any(|name| name == stem) {
            continue;
        }
        let Some(resolved) = resolve_lnk(&path.to_string_lossy()) else {
            continue;
        };
        if resolved.exe_path.is_empty() {
            continue;
        }
        let exe_name = std::path::Path::new(&resolved.exe_path)
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !exe_names.iter().any(|name| *name == exe_name) {
            continue;
        }
        return Some(PresetLaunchTarget {
            exe_path: resolved.exe_path,
            arguments: (!resolved.arguments.is_empty()).then_some(resolved.arguments),
            working_dir: (!resolved.working_dir.is_empty()).then_some(resolved.working_dir),
            source: "start_menu_shortcut",
        });
    }
    None
}

/// 启动前解析预设应用的启动位置（自带开始菜单索引）。
#[cfg(windows)]
fn resolve_preset_launch_target(app: &PresetApp) -> Option<PresetLaunchTarget> {
    preset_launch_target(app, &start_menu_shortcuts())
}

/// 读取 App Paths 注册表项里的默认值（真实 exe 路径）。
#[cfg(windows)]
fn app_paths_executable(exe: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_SZ,
    };

    const APP_PATHS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths";
    const APP_PATHS_WOW: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths";
    for root in [
        windows::Win32::System::Registry::HKEY_CURRENT_USER,
        windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
    ] {
        for base in [APP_PATHS, APP_PATHS_WOW] {
            let subkey: String = format!(r"{base}\{exe}");
            let wide: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
            let mut key = HKEY::default();
            if unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), None, KEY_READ, &mut key) }.0
                != 0
            {
                continue;
            }
            let mut buffer = [0u16; 1024];
            let mut size = std::mem::size_of_val(&buffer) as u32;
            let mut kind = windows::Win32::System::Registry::REG_VALUE_TYPE::default();
            let result = unsafe {
                RegQueryValueExW(
                    key,
                    PCWSTR::null(),
                    None,
                    Some(&mut kind),
                    Some(buffer.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            unsafe {
                let _ = RegCloseKey(key);
            }
            if result.0 == 0 && kind == REG_SZ && size >= 2 {
                let value =
                    String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)])
                        .trim()
                        .trim_matches('"')
                        .to_owned();
                if std::path::Path::new(&value).is_file() {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// 解析预设应用的真实可执行文件路径，供 APP 适配页显示与图标提取。
#[cfg(windows)]
fn resolved_preset_executable_path(
    app: &PresetApp,
    shortcuts: &[(String, std::path::PathBuf)],
) -> Option<String> {
    if app.id == "sayall" {
        return std::env::current_exe()
            .ok()
            .map(|path| path.to_string_lossy().into_owned());
    }
    for exe in app.exe_names {
        let system = system32_path(exe);
        if system.is_file() {
            return Some(system.to_string_lossy().into_owned());
        }
        if let Some(path) = app_paths_executable(exe) {
            return Some(path);
        }
    }
    if let Some(target) = preset_launch_target(app, shortcuts) {
        return Some(target.exe_path);
    }
    preset_aumid(app.id).and_then(crate::registered_apps::resolve_registered_executable_path)
}

/// 探测预设应用安装状态（System32 直存 / App Paths 注册表 / `install_paths`
/// 候选路径 / 开始菜单快捷方式，任一命中）。
/// 无线麦自身恒为已安装（映射运行时它必然在运行）。
#[cfg(windows)]
pub fn probe_preset_apps() -> Vec<PresetAppInfo> {
    let started = std::time::Instant::now();
    // 开始菜单索引只扫一次，供全部条目复用（每页加载调用一次，不能按条目重复遍历）。
    let shortcuts = start_menu_shortcuts();
    let apps: Vec<PresetAppInfo> = DEFAULT_PRESET_IDS
        .iter()
        .filter_map(|id| preset_app(id))
        .map(|app| {
            let path = resolved_preset_executable_path(app, &shortcuts);
            PresetAppInfo {
                id: app.id.to_owned(),
                name: app.name.to_owned(),
                installed: app.id == "sayall"
                    || path.is_some()
                    || preset_aumid(app.id)
                        .is_some_and(crate::registered_apps::registered_target_is_installed),
                path,
            }
        })
        .collect();
    crate::ble::gatt_note(format!(
        "app_launcher action=probe_preset_apps phase=completed total={} installed={} elapsed_ms={}",
        apps.len(),
        apps.iter().filter(|app| app.installed).count(),
        started.elapsed().as_millis()
    ));
    apps
}

#[cfg(not(windows))]
pub fn probe_preset_apps() -> Vec<PresetAppInfo> {
    Vec::new()
}

/// 预设应用在聚焦快捷键之后仍需点击的控件（96 DPI 下的窗口内偏移）。
///
/// 网易云音乐的 `Ctrl+F` 只负责打开搜索页，不会把键盘焦点放进搜索框
/// （2026-10-23 现场实测：随后输入的字符不会进入搜索框）。这里记录搜索框中心，
/// 调用方在快捷键之后点击并全选已有文字。
fn preset_focus_click_design(target: &str) -> Option<(f64, f64)> {
    match target {
        "netease_music" => Some((410.0, 37.0)),
        _ => None,
    }
}

/// 预设应用聚焦后的点击点（物理屏幕像素）。
#[cfg(windows)]
pub(crate) fn preset_focus_click_point(target: &str) -> Option<(i32, i32)> {
    let (design_x, design_y) = preset_focus_click_design(target)?;
    let hwnd = target_window_visibility(target)?.largest_visible?;
    let (wx, wy, _, _) = win_impl::window_rect_physical(hwnd)?;
    let window = windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void);
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(window) };
    if dpi == 0 {
        return None;
    }
    let scale = f64::from(dpi) / 96.0;
    Some((
        (wx + design_x * scale).round() as i32,
        (wy + design_y * scale).round() as i32,
    ))
}

#[cfg(not(windows))]
pub(crate) fn preset_focus_click_point(_target: &str) -> Option<(i32, i32)> {
    None
}

/// 自定义应用选择结果（`pick_custom_app` 命令返回）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAppPick {
    /// 展示名（文件名去扩展名）。
    pub name: String,
    /// 完整路径（.exe/.lnk）。作为 `OpenApp.target` 持久化。
    pub path: String,
}

/// 预设应用的**打包应用（UWP/MSIX）AUMID 表**。
///
/// 为什么需要它（2026-10-15 现场）：这类应用的窗口**不属于自己的进程**
/// （或按 exe 名匹配不到），按进程/映像名枚举窗口永远看不到；只有按 AUMID
/// 才能看见。而"看不见窗口"会连带两个错误行为：
/// ①「打开应用」误判未运行 → 再次启动 → 每次执行都新开一个窗口
///   （计算器实测：calc.exe 与 `shell:AppsFolder\…` 激活都会新开实例）；
/// ② 就绪判据等不到窗口 → 步骤报"结果不可确认"且耗满超时。
///
/// 表内只登记**本机实测确认**的条目；未登记的应用维持原有（按进程/映像名）路径。
pub fn preset_aumid(id: &str) -> Option<&'static str> {
    match id {
        // 本机实测（Windows 11，2026-10-15）：按 exe 名看不到窗口，按 AUMID 可见。
        "calc" => Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
        // 2026-10-22 本机实测（安装包显示名 ChatGPT）：Microsoft Store 包为
        // `OpenAI.Codex`，清单 `Application Id="App"`、`Executable="app/ChatGPT.exe"`。
        // 这类包没有 App Paths / 开始菜单 .lnk，安装探测与启动都走 AppsFolder。
        "chatgpt" => Some("OpenAI.Codex_2p2nqsd0c76g0!App"),
        _ => None,
    }
}

/// 当前前台进程的 AppsFolder AUMID（打包应用才有）。
///
/// 键位方案可能用 `shell:AppsFolder\...` 关联 WPS 这类打包应用；只比较
/// 可执行文件名会漏掉它们。
#[cfg(windows)]
pub fn foreground_app_user_model_id() -> Option<String> {
    let pid = crate::focus_windows::foreground_process_id()?;
    process_app_user_model_id(pid)
}

/// 读取指定窗口的 AppUserModelID（窗口属性；经典桌面应用也可带）。
#[cfg(windows)]
pub(crate) fn window_aumid_for_window(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = unsafe { win_impl::window_app_user_model_id(hwnd) };
    if initialized {
        unsafe { CoUninitialize() };
    }
    result
}

/// 当前前台窗口的 AppUserModelID（窗口属性）。
#[cfg(windows)]
pub(crate) fn foreground_window_aumid() -> Option<String> {
    let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    window_aumid_for_window(hwnd)
}

/// 只读枚举窗口身份等于给定 AUMID 的进程可执行文件路径（经典桌面应用映射用）。
#[cfg(windows)]
pub(crate) fn executables_for_window_aumid(aumid: &str) -> Vec<String> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

    let target = aumid.trim();
    if target.is_empty() {
        return Vec::new();
    }
    struct Ctx<'a> {
        target: &'a str,
        seen: std::collections::HashSet<u32>,
        paths: Vec<String>,
    }
    unsafe extern "system" fn enum_proc(
        hwnd: windows::Win32::Foundation::HWND,
        lparam: LPARAM,
    ) -> BOOL {
        let Some(ctx) = (lparam.0 as *mut Ctx).as_mut() else {
            return BOOL::from(true);
        };
        let Some(window_aumid) = win_impl::window_app_user_model_id(hwnd) else {
            return BOOL::from(true);
        };
        if !window_aumid.eq_ignore_ascii_case(ctx.target) {
            return BOOL::from(true);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || !ctx.seen.insert(pid) {
            return BOOL::from(true);
        }
        if let Some(path) = process_image_path(pid) {
            let lower = path.to_ascii_lowercase();
            if [
                "\\applicationframehost.exe",
                "\\searchhost.exe",
                "\\startmenuexperiencehost.exe",
                "\\shellexperiencehost.exe",
            ]
            .iter()
            .any(|host| lower.ends_with(host))
            {
                return BOOL::from(true);
            }
            if ctx
                .paths
                .iter()
                .all(|existing| !existing.eq_ignore_ascii_case(&path))
            {
                ctx.paths.push(path);
            }
        }
        BOOL::from(true)
    }
    let mut ctx = Ctx {
        target,
        seen: std::collections::HashSet::new(),
        paths: Vec::new(),
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    if initialized {
        unsafe { CoUninitialize() };
    }
    ctx.paths
}

/// 若给定可执行文件有正在运行的进程且带显式进程 AUMID，返回该 AUMID。
#[cfg(windows)]
pub(crate) fn running_process_aumid_for_executable(executable_path: &str) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    if executable_path.trim().is_empty() {
        return None;
    }
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    let mut found = None;
    while more {
        if let Some(path) = process_image_path(entry.th32ProcessID) {
            if path.eq_ignore_ascii_case(executable_path) {
                if let Some(aumid) = process_app_user_model_id(entry.th32ProcessID)
                    .filter(|aumid| !aumid.trim().is_empty())
                {
                    found = Some(aumid);
                    break;
                }
            }
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    found
}

#[cfg(not(windows))]
pub fn foreground_app_user_model_id() -> Option<String> {
    None
}

/// 当前前台窗口的窗口类名（WPS 等桌面进程没有 AUMID，只能按窗口类识别）。
#[cfg(windows)]
pub fn foreground_window_class() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut buffer = [0u16; 512];
    let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
    (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
}

#[cfg(not(windows))]
pub fn foreground_window_class() -> Option<String> {
    None
}

/// 当前前台窗口标题。WPS 的普通演示文稿窗口与文字窗口共用 `OpusApp`
/// 顶层类，但标题保留 `.pptx` / 「演示」等模块特征，作为窗口树判断的补充。
#[cfg(windows)]
pub fn foreground_window_title() -> Option<String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetForegroundWindow, GetWindowTextW, GA_ROOT,
    };
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let target = if root.0.is_null() { hwnd } else { root };
    let mut buffer = [0u16; 1024];
    let length = unsafe { GetWindowTextW(target, &mut buffer) };
    (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
}

#[cfg(not(windows))]
pub fn foreground_window_title() -> Option<String> {
    None
}

/// 清掉窗口的 `WS_EX_TOPMOST`（置顶位），返回本次是否真的清掉了。
///
/// 只用于**本进程**窗口：不移动、不改大小、不激活、不改可见性。
/// 为什么不能只依赖 tao 的 `set_always_on_top(false)`：tao 的
/// `set_window_flags` 只应用新旧 flag 的**差异**，而外部工具（或历史状态）
/// 设的 `WS_EX_TOPMOST` 不在 tao 的 `ALWAYS_ON_TOP` flag 里——diff 为空，
/// 调用会整个跳过，窗口继续置顶。所以必须直接读 Win32 样式再清。
#[cfg(windows)]
pub fn drop_window_topmost(raw: isize) -> bool {
    unsafe { win_impl::drop_topmost(windows::Win32::Foundation::HWND(raw as _)) }
}

#[cfg(not(windows))]
pub fn drop_window_topmost(_raw: isize) -> bool {
    false
}

/// 当前前台窗口及其全部后代窗口中，是否存在指定类名前缀的窗口。
///
/// WPS 演示打开已有 `.pptx` 时，顶层窗口类为 `OpusApp`，与 WPS 文字相同；
/// 但演示窗口内部有 `PPTFrameClass` 子窗口，文字窗口内部是 `_WwB`/`_WwG`。
/// 只比较顶层类名会把两者混为一谈，因此需要检查窗口树。
#[cfg(windows)]
pub fn foreground_window_has_descendant_class(prefix: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindow, GW_CHILD, GW_HWNDNEXT,
    };

    fn class_name(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
        let mut buffer = [0u16; 512];
        let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
        (length > 0).then(|| String::from_utf16_lossy(&buffer[..length as usize]))
    }

    fn contains(hwnd: windows::Win32::Foundation::HWND, prefix: &str) -> bool {
        if class_name(hwnd).is_some_and(|class| {
            class
                .to_ascii_lowercase()
                .starts_with(&prefix.to_ascii_lowercase())
        }) {
            return true;
        }
        let mut child = unsafe { GetWindow(hwnd, GW_CHILD) }.unwrap_or_default();
        while !child.0.is_null() {
            if contains(child, prefix) {
                return true;
            }
            child = unsafe { GetWindow(child, GW_HWNDNEXT) }.unwrap_or_default();
        }
        false
    }

    let hwnd = unsafe { GetForegroundWindow() };
    !hwnd.0.is_null() && contains(hwnd, prefix)
}

#[cfg(not(windows))]
pub fn foreground_window_has_descendant_class(_prefix: &str) -> bool {
    false
}

/// 判断 OpenApp 目标是否为自定义路径（非预设 id）。
#[cfg(windows)]
fn is_custom_path_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    (lower.contains('\\') || lower.contains('/'))
        && (lower.ends_with(".exe") || lower.ends_with(".lnk"))
}

/// 自定义目标在隐藏到托盘时，若能识别为某个预设应用，沿用该预设的隐藏窗口策略。
///
/// 典型是微信：自定义路径 `D:\\Apps\\Weixin\\Weixin.exe` 的 target 不一定与预设探测
/// 路径相等，但可执行文件名仍是 `Weixin.exe`。仅凭 exe 名识别只用于隐藏窗口恢复策略
/// 与托盘名称，不改变自定义目标的启动路径。
#[cfg(windows)]
fn preset_for_custom_hidden_target(target: &str, exe_name: &str) -> Option<&'static PresetApp> {
    preset_app_for_target(target).or_else(|| {
        PRESET_APPS.iter().find(|app| {
            app.exe_names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(exe_name))
        })
    })
}

/// 宿主注册的"同步自身窗口可见性缓存"回调（Tauri 层在启动时注入一次）。
///
/// 为什么必须有它：为修"托盘里的窗口唤不回"，`show_and_force_foreground` 会用
/// Win32 `ShowWindow(SW_SHOW)` 显示**本进程**的主窗口（同步生效，紧随其后的
/// `SetForegroundWindow` 才有意义）。但 Win32 直接改可见性绕过了 tao 的
/// `WindowFlags::VISIBLE` 缓存——tao 的 `set_window_flags` 只应用新旧 flag 的
/// **差异**。于是缓存停在 `false`，之后 `window.hide()`（点 X 关到托盘）的
/// `set_visible(false)` 被判为"无变化"而整个跳过，**窗口再也关不进托盘**
/// （2026-09-16 真机实测：连续 13 次 `window_close hide_result=Ok(())` 仍不隐藏）。
///
/// 宿主的这个回调只需 `window.show()`：tao 会把缓存置回 `true`（窗口已可见时
/// 判为无差异、无副作用），缓存与真实状态重新一致，`hide()` 恢复正常。
/// 隐藏与显示走同一事件队列，FIFO 顺序天然保证"同步在前、hide 在后"。
/// 外部应用的窗口不归本进程的 tao 管，无需同步。
static SELF_SHOW_SYNC: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> =
    std::sync::OnceLock::new();

/// 注册自身窗口可见性缓存同步回调（宿主在启动时调用一次）。
pub fn set_self_show_sync(sync: impl Fn() + Send + Sync + 'static) {
    let _ = SELF_SHOW_SYNC.set(Box::new(sync));
}

/// 宿主注册的"把自身主窗口退出置顶"回调（Tauri 层在启动时注入一次）。
///
/// 为什么必须有它：`show_and_force_foreground` 的成功判据是
/// `GetForegroundWindow()` 读到目标——那证明的是**焦点归属**，不是**用户看得见**。
/// 若自身主窗口带 `WS_EX_TOPMOST`，它在 Z 序上永远压住非 topmost 的目标窗口，
/// 于是日志全绿而用户只看到无线麦（2026-11-05 现场：主窗口 exstyle 含 0x8，
/// 连续 37 次 TV 键全部 `foreground_observed`，目标 WorkBuddy 始终不可见）。
///
/// 产品从未主动置顶主窗口（全仓唯一的 `always_on_top(true)` 是常用语浮层），
/// 该样式来自外部工具或历史状态。因此这里**不追查写入者**，而是在"叫别人到
/// 前台之前先把自己让开"——与置顶来自哪里无关的结果层兜底。
///
/// 回调返回"本次是否真的清掉了置顶位"，供日志区分"本来就没置顶"和"撤掉了"。
static SELF_DROP_TOPMOST: std::sync::OnceLock<Box<dyn Fn() -> bool + Send + Sync>> =
    std::sync::OnceLock::new();

/// 注册自身主窗口"退出置顶"回调（宿主在启动时调用一次）。
pub fn set_self_drop_topmost(drop: impl Fn() -> bool + Send + Sync + 'static) {
    let _ = SELF_DROP_TOPMOST.set(Box::new(drop));
}

/// 请求宿主把自身主窗口退出置顶。未注册回调（探针/非 Tauri 宿主）时返回 false。
pub fn request_self_drop_topmost() -> bool {
    SELF_DROP_TOPMOST.get().is_some_and(|drop| drop())
}

/// 打开该目标前，是否要先撤掉自身主窗口的置顶位。
///
/// 只有"打开无线麦自己"（`sayall` 预设）不需要撤——用户按这一下就是要把它
/// 叫到最前面。其余目标（预设应用、注册应用、自定义 exe/lnk）一律先让开，
/// 否则自身主窗口的 `WS_EX_TOPMOST` 会在 Z 序上压住它。
#[cfg(windows)]
fn should_drop_self_topmost(target: &str) -> bool {
    target != "sayall"
}

/// 按键方案打开无线麦自身后，用一个无副作用的本机按键认领前台输入归属。
///
/// Windows 前台锁仍把「最后输入」记在打开前的应用（实测网易云音乐在前台时，
/// 仅靠 AttachThreadInput + SetForegroundWindow 把无线麦置前后，鼠标扫回网易云
/// 没有点击，网易云仍能重新置前）；由本进程向前台的自有窗口注入一次 F24 按键后，
/// 与用户在无线麦窗口内点击一次等效，旧应用无法再抢回前台。
#[cfg(windows)]
fn claim_self_foreground_input() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VK_F24,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    let foreground = unsafe { GetForegroundWindow() };
    let mut pid = 0u32;
    if !foreground.0.is_null() {
        unsafe { GetWindowThreadProcessId(foreground, Some(&mut pid)) };
    }
    if pid != std::process::id() {
        crate::ble::gatt_note(
            "app_launcher action=claim_foreground_input key=F24 terminal_result=skipped reason=foreground_not_self"
                .to_owned(),
        );
        return;
    }
    let neutral_key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F24,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: crate::send_input::SAYALL_INJECTED_EXTRA_INFO,
            },
        },
    };
    let sent = unsafe {
        SendInput(
            &[
                neutral_key(KEYBD_EVENT_FLAGS(0)),
                neutral_key(KEYEVENTF_KEYUP),
            ],
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != 2 {
        // 部分提交时 DOWN 可能已入队、UP 丢失：补发一次 UP，避免 F24 留在按下态。
        let _ = unsafe {
            SendInput(
                &[neutral_key(KEYEVENTF_KEYUP)],
                std::mem::size_of::<INPUT>() as i32,
            )
        };
    }
    crate::ble::gatt_note(format!(
        "app_launcher action=claim_foreground_input key=F24 terminal_result={} sent={sent}",
        if sent == 2 { "passed" } else { "failed" }
    ));
}

#[cfg(not(windows))]
fn claim_self_foreground_input() {}

/// 激活已运行的应用窗口；未运行则启动。支持预设 id 与自定义路径。
/// 自定义 .exe：按文件名探测已运行实例后直接启动；
/// 自定义 .lnk：先解析快捷方式（目标 exe/参数/工作目录），按解析结果
/// 激活或直接启动——不经 shell 的 .lnk 异步链路（短命线程退出会中止
/// 该链路，2026-09-06 实证：ShellExecuteW 对 .lnk 返回成功但应用未启动）；
/// 解析失败退回原路径 ShellExecuteW。
#[cfg(windows)]
pub fn activate_or_launch(id: &str) -> Result<(), String> {
    // 打开**别人的**窗口前，先把自己从置顶层撤下来。
    //
    // 为什么放在入口而不是 `show_and_force_foreground`：后者只覆盖"已运行、要走
    // 窗口置前"的路径；目标未运行时走 `launch_explicit` / 注册应用激活，有几条
    // 分支直接 return，根本不经过它。而冷启动时新进程自己抢前台，自身主窗口的
    // `WS_EX_TOPMOST` 一样会在 Z 序上压住它。入口是唯一汇合点。
    //
    // "打开无线麦自己"（`sayall` 预设）不撤：用户要的就是把自己叫到前面。
    // 撤顶是幂等的，未注册回调（探针）时返回 false，不产生任何副作用。
    if should_drop_self_topmost(id) {
        request_self_drop_topmost();
    }
    if crate::registered_apps::is_registered_target(id) {
        return crate::registered_apps::launch_registered_app(id);
    }
    if let Some(app) = preset_app(id) {
        if app.id == "sayall" {
            // 自身：恒已运行；激活失败（窗口隐藏等）时用自身 exe 路径重启拉起。
            let activation = activate_running(app.exe_names);
            // `activate_running` 对隐藏的自身窗口用 Win32 `ShowWindow` 显示它
            // （同步生效，其后抢前台才有意义），这会让 tao 的
            // `WindowFlags::VISIBLE` 缓存停在 false。只要找到窗口就必须同步，
            // 即使 Windows 最终拒绝前台切换；否则窗口已显示但随后点 X 时
            // `window.hide()` 仍会因"无差异"被跳过（2026-09-16 实测）。
            if !matches!(activation, RunningActivation::NotFound) {
                if let Some(sync) = SELF_SHOW_SYNC.get() {
                    sync();
                    crate::ble::gatt_note(
                        "app_launcher self_show_sync via=host_callback terminal_result=passed"
                            .to_owned(),
                    );
                }
            }
            match activation {
                RunningActivation::Activated(_) => {
                    claim_self_foreground_input();
                    return Ok(());
                }
                RunningActivation::ForegroundDenied => {
                    return Err("Windows 拒绝将无线麦窗口切换到前台".to_owned());
                }
                RunningActivation::NotFound => {}
            }
            let exe =
                std::env::current_exe().map_err(|error| format!("获取自身路径失败：{error}"))?;
            return launch_explicit(&exe.to_string_lossy(), None, None, true);
        }
        let visibility = window_visibility(WindowSelector::ExecutableNames(app.exe_names));
        // 打包应用（登记了 AUMID）：窗口按映像名常常看不到，只有 AUMID 口径可见。
        // 已经开着 → **只前置，绝不重新启动**——这类应用每次启动都会新开一个实例
        // （2026-10-15 现场：多次执行打开多个计算器窗口）。
        if let Some(aumid) = preset_aumid(app.id) {
            let merged = visibility.merge(window_visibility(WindowSelector::AppUserModelId(aumid)));
            if let Some(hwnd) = merged.largest_visible {
                let activated = activate_known_window_with_retry(hwnd);
                crate::ble::gatt_note(format!(
                    "app_launcher action=activate_or_launch preset={} phase=aumid_activate_existing terminal_result={}",
                    app.id,
                    if activated { "passed" } else { "failed" }
                ));
                if activated {
                    return Ok(());
                }
                return Err("Windows 拒绝将目标应用切换到前台".to_owned());
            }
        }
        match running_window_disposition(
            visibility.visible,
            visibility.visible_max_area,
            visibility.hidden,
            visibility.hidden_max_area,
        ) {
            RunningWindowDisposition::ActivateVisible => match activate_running(app.exe_names) {
                RunningActivation::Activated(_) => return Ok(()),
                RunningActivation::ForegroundDenied => {
                    // 登录小窗/刚恢复的主窗口可能在启动瞬间短暂拒绝置前；在有界
                    // 预算内重试，而不是让用户再按一次。
                    if let Some(hwnd) = visibility.largest_visible {
                        if activate_known_window_until(hwnd, LAUNCH_FOREGROUND_ACTIVATION_BUDGET) {
                            crate::ble::gatt_note(format!(
                                "app_launcher action=activate_or_launch preset={} phase=activate_visible_retry terminal_result=passed",
                                app.id
                            ));
                            return Ok(());
                        }
                    }
                    return Err("Windows 拒绝将目标应用切换到前台".to_owned());
                }
                RunningActivation::NotFound => {}
            },
            RunningWindowDisposition::DelegateToApp => {
                // 应用已运行，但窗口收在托盘里（如微信/QQ 关闭到托盘）。**先走应用自己的
                // 托盘图标**——这是用户平时"把应用叫回来"的方式，窗口由应用自己恢复，
                // 状态一致、可交互（2026-10-03 真机：直接 ShowWindow 出来的窗口点不动）。
                let tray_started = std::time::Instant::now();
                let (tray, restored) = tray_restore_with_double_click(
                    &preset_tray_names(app),
                    app.exe_names,
                    visibility.largest_hidden,
                    visibility.hidden_max_area,
                );
                crate::ble::gatt_note(format!(
                    "app_launcher action=activate_or_launch preset={} phase=tray_icon matched={} submitted={} method={} terminal_result={} elapsed_ms={}",
                    app.id,
                    tray.matched,
                    tray.submitted,
                    tray.method,
                    if restored.is_some() { "passed" } else { "failed" },
                    tray_started.elapsed().as_millis(),
                ));
                if let Some(hwnd) = restored {
                    // 托盘回调只保证窗口可见，不保证它成为前台；方案按前台应用匹配，
                    // 不补置前时用户下一次按键仍走默认方案（2026-10-28 真机）。
                    let focused = activate_known_window_with_retry(hwnd)
                        || wait_for_target_foreground(
                            app.id,
                            std::time::Duration::from_millis(400),
                        );
                    crate::ble::gatt_note(format!(
                        "app_launcher action=activate_or_launch preset={} phase=tray_foreground terminal_result={}",
                        app.id,
                        if focused { "passed" } else { "failed" }
                    ));
                    return Ok(());
                }
                // 应用已运行、主窗口被应用自己隐藏。**有托盘图标时不得重新拉起**：
                // QQ/微信重新启动都会新起登录/入口小窗（QQ 2026-11-15 本机 8→12
                // 进程复现）。也不得直接 ShowWindow：应用内部仍认为窗口隐藏，点击
                // 不进入应用（2026-10-03 微信/WorkBuddy 真机）。托盘图标是唯一通用
                // 且可交互的入口；唤回失败时返回可诊断错误，让用户手动点托盘图标。
                if tray.matched {
                    crate::ble::gatt_note(format!(
                        "app_launcher action=activate_or_launch preset={} phase=relaunch_skipped reason=running_app_window_hidden tray_matched={} tray_submitted={} hidden={}",
                        app.id, tray.matched, tray.submitted, visibility.hidden
                    ));
                    return Err(
                        "应用正在运行，窗口收在托盘；未能通过应用托盘图标唤回，请手动点击托盘图标"
                            .to_owned(),
                    );
                }
                // 没有登记托盘图标：隐藏窗口不是“应用自己收进托盘”的形态
                // （典型是资源管理器的隐藏 CabinetWClass）。此时按未运行处理、
                // 启动新窗口，否则这类应用会永远打不开。
                crate::ble::gatt_note(format!(
                    "app_launcher action=activate_or_launch preset={} phase=launch_allowed reason=hidden_window_without_tray_icon hidden={}",
                    app.id, visibility.hidden
                ));
            }
            RunningWindowDisposition::StartFresh => {
                // 没有合格窗口。进程若在跑且登记了托盘图标（QQ 等），先走托盘入口；
                // 只有完全没托盘图标的进程（资源管理器、Chrome 后台进程）才允许启动
                // 新窗口——否则这些应用永远无法从"已运行但无窗口"状态打开。
                if preset_process_running(app) {
                    let (tray, restored) = tray_restore_with_double_click(
                        &preset_tray_names(app),
                        app.exe_names,
                        None,
                        0,
                    );
                    crate::ble::gatt_note(format!(
                        "app_launcher action=activate_or_launch preset={} phase=no_window_tray matched={} submitted={} method={}",
                        app.id, tray.matched, tray.submitted, tray.method
                    ));
                    if !tray_policy_launch_allowed(true, tray.matched) {
                        if let Some(hwnd) = restored {
                            let focused = activate_known_window_with_retry(hwnd)
                                || wait_for_target_foreground(
                                    app.id,
                                    std::time::Duration::from_millis(400),
                                );
                            crate::ble::gatt_note(format!(
                                "app_launcher action=activate_or_launch preset={} phase=no_window_tray_foreground terminal_result={}",
                                app.id,
                                if focused { "passed" } else { "failed" }
                            ));
                            return Ok(());
                        }
                        crate::ble::gatt_note(format!(
                            "app_launcher action=activate_or_launch preset={} phase=launch_skipped reason=running_app_tray_not_restored",
                            app.id
                        ));
                        return Err(
                            "应用正在运行，但托盘图标未能唤回窗口；请手动点击托盘图标".to_owned()
                        );
                    }
                    crate::ble::gatt_note(format!(
                        "app_launcher action=activate_or_launch preset={} phase=launch_allowed reason=process_running_without_tray_icon",
                        app.id
                    ));
                }
            }
        }
        if let Some(target) = resolve_preset_launch_target(app) {
            // 候选路径/开始菜单解析出的完整路径：自定义安装目录的应用
            // （Vokie、DimAgent、Hermes 等）ShellExecuteW 只拿文件名会找不到。
            // 日志只记来源与副产品可用性，不落任何个人路径。
            crate::ble::gatt_note(format!(
                "app_launcher action=activate_or_launch preset={} phase=launch_target source={} arguments_present={} working_dir_present={}",
                app.id,
                target.source,
                target.arguments.is_some(),
                target.working_dir.is_some()
            ));
            let launched = launch_explicit(
                &target.exe_path,
                target.arguments.as_deref(),
                target.working_dir.as_deref(),
                true,
            );
            launched?;
            return foreground_after_launch(app);
        }
        // Microsoft Store 包（如 ChatGPT）没有可执行路径/开始菜单 .lnk：
        // 用 AppsFolder 的 AUMID 启动，而不是对 WindowsApps 里的 exe 名做 ShellExecute。
        if let Some(aumid) = preset_aumid(app.id) {
            let target = format!("{}{aumid}", crate::registered_apps::REGISTERED_PREFIX);
            crate::ble::gatt_note(format!(
                "app_launcher action=activate_or_launch preset={} phase=launch_aumid",
                app.id
            ));
            return crate::registered_apps::launch_registered_app(&target);
        }
        // 安装探测与 ShellExecute 的 App Paths 查找口径不一致：探测显式读 32 位
        // 视图（WOW6432Node），64 位进程的 ShellExecuteW 只解析本进程视图。
        // 结果是“列表显示已安装、按一下却打不开”（2026-12-06 现场：预设
        // Chrome 启动返回 `launch_failed reason=target_unavailable`）。探测
        // 能解析出的路径必须同时用于启动；裸 exe 名只作最后兜底。
        for exe in app.exe_names {
            let Some(path) = app_paths_executable(exe) else {
                continue;
            };
            crate::ble::gatt_note(format!(
                "app_launcher action=activate_or_launch preset={} phase=launch_target source=app_paths",
                app.id
            ));
            let launched = launch_explicit(&path, None, None, true);
            launched?;
            return foreground_after_launch(app);
        }
        launch_new(app.exe_names)?;
        return foreground_after_launch(app);
    }
    if is_custom_path_target(id) {
        let path = std::path::Path::new(id);
        if !path.exists() {
            return Err(format!("应用不存在：{id}"));
        }
        // `.lnk` 先解析成真实 exe/参数/工作目录；custom `.exe` 直接用自身。
        // 两者随后走同一条"先判定可见性，再决定激活还是交给应用"的路径。
        let is_shortcut = id.to_ascii_lowercase().ends_with(".lnk");
        let mut entry_path = id.to_owned();
        let mut arguments: Option<String> = None;
        let mut working_dir: Option<String> = None;
        if is_shortcut {
            match resolve_lnk(id) {
                Some(resolved) if !resolved.exe_path.is_empty() => {
                    entry_path = resolved.exe_path;
                    if !resolved.arguments.is_empty() {
                        arguments = Some(resolved.arguments);
                    }
                    if !resolved.working_dir.is_empty() {
                        working_dir = Some(resolved.working_dir);
                    }
                }
                _ => return launch_path(id),
            }
        }
        let Some(exe_name) = std::path::Path::new(&entry_path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
        else {
            return launch_explicit(
                &entry_path,
                arguments.as_deref(),
                working_dir.as_deref(),
                true,
            );
        };
        let visibility = window_visibility(WindowSelector::ExecutableNames(&[&exe_name]));
        let preset = preset_for_custom_hidden_target(id, &exe_name);
        match custom_running_plan(visibility) {
            CustomRunningPlan::ActivateVisible => match activate_running(&[&exe_name]) {
                RunningActivation::Activated(_) => return Ok(()),
                RunningActivation::ForegroundDenied => {
                    return Err("Windows 拒绝将目标应用切换到前台".to_owned());
                }
                RunningActivation::NotFound => {}
            },
            CustomRunningPlan::DelegateHidden => match delegate_custom_hidden_target(
                id,
                &exe_name,
                visibility.largest_hidden,
                visibility.hidden_max_area,
                preset,
            ) {
                Ok(CustomHiddenOutcome::Handled) => return Ok(()),
                Ok(CustomHiddenOutcome::NoTrayIcon) => {}
                Err(error) => return Err(error),
            },
            CustomRunningPlan::Launch => {
                // 没有合格窗口，但进程可能仍在后台运行（收在托盘、窗口尚未创建）。
                // 登记了托盘图标时只能走托盘入口；没有托盘图标的进程才允许启动。
                if !pids_for_exe_names(&[&exe_name]).is_empty() {
                    let names = custom_tray_candidates(id, &exe_name, preset);
                    let borrowed: Vec<&str> = names.iter().map(String::as_str).collect();
                    let (tray, restored) =
                        tray_restore_with_double_click(&borrowed, &[&exe_name], None, 0);
                    crate::ble::gatt_note(format!(
                        "app_launcher action=activate_or_launch target_kind=custom phase=no_window_tray matched={} submitted={} method={}",
                        tray.matched, tray.submitted, tray.method
                    ));
                    if !tray_policy_launch_allowed(true, tray.matched) {
                        if let Some(hwnd) = restored {
                            let focused = activate_known_window_with_retry(hwnd)
                                || wait_for_target_foreground(
                                    id,
                                    std::time::Duration::from_millis(400),
                                );
                            crate::ble::gatt_note(format!(
                                "app_launcher action=activate_or_launch target_kind=custom phase=no_window_tray_foreground terminal_result={}",
                                if focused { "passed" } else { "failed" }
                            ));
                            return Ok(());
                        }
                        crate::ble::gatt_note(
                            "app_launcher action=activate_or_launch target_kind=custom phase=launch_skipped reason=running_app_tray_not_restored"
                                .to_owned(),
                        );
                        return Err(
                            "应用正在运行，但托盘图标未能唤回窗口；请手动点击托盘图标".to_owned()
                        );
                    }
                }
            }
        }
        // 不用启动前的 Alt 解锁：自定义路径随后会显式置前，Alt 注入只会增加
        // 延迟并可能干扰单实例转发（2026-11-15 飞书“不够瞬间”现场）。
        launch_explicit(
            &entry_path,
            arguments.as_deref(),
            working_dir.as_deref(),
            false,
        )?;
        return foreground_after_custom_launch(&entry_path, &exe_name, is_shortcut);
    }
    Err(format!("未知预设应用：{id}"))
}

/// 自定义目标收在托盘时的候选名：exe 名/去扩展名、预设显示名、`.lnk` 文件名。
#[cfg(windows)]
fn custom_tray_candidates(
    target: &str,
    exe_name: &str,
    preset: Option<&'static PresetApp>,
) -> Vec<String> {
    let mut names = vec![exe_name.to_owned()];
    if let Some(stem) = exe_name
        .strip_suffix(".exe")
        .or_else(|| exe_name.strip_suffix(".EXE"))
    {
        if !stem.is_empty() {
            names.push(stem.to_owned());
        }
    }
    // 预设的托盘显示名（例如「微信」「QQ」）不能从自定义路径推导；把它并入候选，
    // 否则收在托盘时 matched=false。
    if let Some(app) = preset {
        for name in app.shortcut_names {
            if !names
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(name))
            {
                names.push((*name).to_owned());
            }
        }
    }
    // `.lnk` 的文件名就是用户看到的托盘名称（如“飞书”）；不含标题/个人信息。
    if let Some(stem) = std::path::Path::new(target)
        .file_stem()
        .and_then(|stem| stem.to_str())
    {
        if !stem.is_empty() && !names.iter().any(|name| name.eq_ignore_ascii_case(stem)) {
            names.push(stem.to_owned());
        }
    }
    names
}

/// custom 目标的主窗口已隐藏（收在托盘）时，只走应用自己的托盘入口。
///
/// **不重新拉起，也不直接 `ShowWindow` 隐藏窗口**：前者会让 QQ/微信新起登录小窗，
/// 后者会让 Electron/Qt 应用保留内部隐藏态、窗口可见但点击不进入应用
/// （2026-11-12 飞书、2026-10-03 微信/WorkBuddy、2026-11-15 QQ 真机）。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CustomHiddenOutcome {
    Handled,
    NoTrayIcon,
}

#[cfg(windows)]
fn delegate_custom_hidden_target(
    target: &str,
    exe_name: &str,
    known_hidden: Option<isize>,
    hidden_max_area: i64,
    preset: Option<&'static PresetApp>,
) -> Result<CustomHiddenOutcome, String> {
    let names = custom_tray_candidates(target, exe_name, preset);
    let borrowed: Vec<&str> = names.iter().map(String::as_str).collect();
    let (tray, restored) =
        tray_restore_with_double_click(&borrowed, &[exe_name], known_hidden, hidden_max_area);
    crate::ble::gatt_note(format!(
        "app_launcher action=activate_or_launch target_kind=custom phase=tray_icon matched={} submitted={} method={} terminal_result={}",
        tray.matched,
        tray.submitted,
        tray.method,
        if restored.is_some() { "passed" } else { "failed" },
    ));
    if let Some(hwnd) = restored {
        // 托盘回调只保证窗口可见，不保证它成为前台；不补置前时下一次按键
        // 仍可能按前台应用匹配到旧方案（与预设路径同因，2026-10-28 真机）。
        let focused = activate_known_window_with_retry(hwnd)
            || wait_for_target_foreground(target, std::time::Duration::from_millis(400));
        crate::ble::gatt_note(format!(
            "app_launcher action=activate_or_launch target_kind=custom phase=tray_foreground terminal_result={}",
            if focused { "passed" } else { "failed" }
        ));
        return Ok(CustomHiddenOutcome::Handled);
    }
    if !tray.matched {
        // 没有登记托盘图标：隐藏窗口不是“应用自己收进托盘”的形态，交给调用方
        // 按未运行处理（启动新窗口），否则这类应用会永远打不开。
        crate::ble::gatt_note(
            "app_launcher action=activate_or_launch target_kind=custom phase=launch_allowed reason=hidden_window_without_tray_icon"
                .to_owned(),
        );
        return Ok(CustomHiddenOutcome::NoTrayIcon);
    }
    crate::ble::gatt_note(format!(
        "app_launcher action=activate_or_launch target_kind=custom phase=relaunch_skipped reason=running_app_window_hidden tray_matched={} tray_submitted={}",
        tray.matched, tray.submitted
    ));
    Err("应用正在运行，窗口收在托盘；未能通过应用托盘图标唤回，请手动点击托盘图标".to_owned())
}

/// 快捷方式解析结果（.lnk → 目标 exe/参数/工作目录）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedShortcut {
    exe_path: String,
    arguments: String,
    working_dir: String,
}

/// 解析快捷方式到目标可执行文件路径（回眸允许列表添加 App 时用）。
#[cfg(windows)]
pub(crate) fn resolve_lnk_executable_path(lnk_path: &str) -> Option<String> {
    resolve_lnk(lnk_path)
        .map(|shortcut| shortcut.exe_path)
        .filter(|path| !path.trim().is_empty())
}

/// 解析 .lnk 快捷方式（STA COM 线程内 IShellLinkW + IPersistFile）。
#[cfg(windows)]
fn resolve_lnk(lnk_path: &str) -> Option<ResolvedShortcut> {
    let path = lnk_path.to_owned();
    let handle = std::thread::Builder::new()
        .name("sayall-resolve-lnk".to_owned())
        .spawn(move || {
            use windows::core::{Interface, PCWSTR};
            use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
            use windows::Win32::System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            };
            use windows::Win32::System::Com::{IPersistFile, STGM_READ};
            use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

            unsafe {
                if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                    return None;
                }
            }
            let result = (|| unsafe {
                let shell_link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let persist: IPersistFile = shell_link.cast().ok()?;
                let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
                persist.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
                let mut file_buf = [0u16; 1040];
                let mut find_data = WIN32_FIND_DATAW::default();
                shell_link.GetPath(&mut file_buf, &mut find_data, 0).ok()?;
                let mut args_buf = [0u16; 1040];
                shell_link.GetArguments(&mut args_buf).ok()?;
                let mut dir_buf = [0u16; 1040];
                shell_link.GetWorkingDirectory(&mut dir_buf).ok()?;
                let take = |buf: &[u16]| -> String {
                    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                    String::from_utf16_lossy(&buf[..len])
                };
                Some(ResolvedShortcut {
                    exe_path: take(&file_buf),
                    arguments: take(&args_buf),
                    working_dir: take(&dir_buf),
                })
            })();
            unsafe {
                CoUninitialize();
            }
            result
        })
        .ok()?;
    handle.join().ok().flatten()
}

#[cfg(not(windows))]
pub fn activate_or_launch(_id: &str) -> Result<(), String> {
    Err("打开应用仅在 Windows 上可用".to_owned())
}

#[cfg(all(windows, test))]
fn exe_resolvable(exe: &str) -> bool {
    if system32_path(exe).exists() {
        return true;
    }
    app_paths_key_exists(exe)
}

#[cfg(windows)]
fn system32_path(exe: &str) -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    root.join("System32").join(exe)
}

#[cfg(all(windows, test))]
fn app_paths_key_exists(exe: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    };

    let subkey: String = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
    let wide: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut key = HKEY::default();
        let opened =
            unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), None, KEY_READ, &mut key) };
        if opened.is_ok() {
            unsafe {
                let _ = RegCloseKey(key);
            }
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunningActivation {
    NotFound,
    Activated(ForegroundActivationOutcome),
    ForegroundDenied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ForegroundAttempt {
    set_foreground_ok: bool,
    target_is_foreground: bool,
    alt_unlock_submitted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ForegroundActivationOutcome {
    activated: bool,
    attempt_count: u8,
    alt_unlock_submitted: bool,
    last_set_foreground_ok: bool,
}

/// 已运行应用的窗口处置（纯逻辑，便于单测）。
///
/// 2026-10-03 真机：把收在托盘里的窗口直接 `ShowWindow` 出来，操作系统层面窗口可见、
/// 前台读回也通过，但**应用内部仍认为窗口是隐藏的**，客户端区点击不进入应用——
/// 微信 / WorkBuddy「打开后点不动，双击标题栏才活」。因此只有"已经有可见窗口"时才
/// 直接激活；只有隐藏窗口时只走应用自己的托盘图标（2026-11-15 起不再重新拉起，
/// QQ/微信都会因此新起登录小窗），与开始菜单、桌面快捷方式、任务栏的打开方式一致。
///
/// 比面积的原因（同日追加实测）：主窗口收在托盘、而应用还留着登录/入口小窗口时，
/// 只看"有没有可见窗口"会把那个小窗口当目标（点出来的是它，不是用户要的主窗口）。
/// 因此只要**隐藏的最大窗口比可见的最大窗口更大**，就按"主窗口隐藏"处理。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunningWindowDisposition {
    /// 已有可见主窗口：显示/还原并强制置前。
    ActivateVisible,
    /// 主窗口隐藏（哪怕还有小窗口可见）：交给应用自己打开，不直接 ShowWindow。
    DelegateToApp,
    /// 没有窗口：按未运行处理，走启动路径。
    StartFresh,
}

/// 已运行但没有任何合格窗口时，是否允许按应用入口启动。
///
/// 2026-11-15：已运行且**有托盘图标**的应用只能走应用自己的托盘入口；按入口
/// 重新拉起会新起实例并弹登录/入口小窗（QQ、微信均已真机复现）。只有进程在跑
/// 但完全没登记托盘图标的情形（资源管理器、Chrome 后台进程等）才允许启动，
/// 否则这类应用会永远无法打开新窗口。
#[cfg(windows)]
fn tray_policy_launch_allowed(process_running: bool, tray_matched: bool) -> bool {
    !process_running || !tray_matched
}

/// 预设应用的托盘候选名：开始菜单显示名 + 不带扩展名的 exe 名。
#[cfg(windows)]
fn preset_tray_names(app: &PresetApp) -> Vec<&str> {
    let mut names: Vec<&str> = app.shortcut_names.to_vec();
    names.extend(app.exe_names.iter().map(|name| {
        name.strip_suffix(".exe")
            .or_else(|| name.strip_suffix(".EXE"))
            .unwrap_or(name)
    }));
    names
}

/// 进程是否仍在运行（窗口被应用自己隐藏/销毁时窗口枚举看不到，进程快照仍可见）。
#[cfg(windows)]
fn preset_process_running(app: &PresetApp) -> bool {
    !pids_for_exe_names(app.exe_names).is_empty()
        || preset_aumid(app.id).is_some_and(|aumid| !pids_for_app_user_model_id(aumid).is_empty())
}

/// 托盘手势偏好：只记录应用实际表现出的行为，不按应用名硬编码。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayGesturePreference {
    Single,
    Double,
}

/// 每个 exe 学到的托盘手势。进程重启后重新学习。
///
/// 关键安全边界：**未知 Electron 应用首次必须先等完整单击预算**，不能因为
/// 单击回调稍慢就提前补双击。否则一个单击有效、恢复慢于 150 ms 的应用会收到
/// 单击 + 双击，可能被双击回调切换显示状态。只有已经确认双击的 exe 才直接
/// 走双击快速路径；单击成功过的 exe 也记录为 Single，后续仍按单击处理。
#[cfg(windows)]
static TRAY_GESTURE_PREFERENCE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, TrayGesturePreference>>,
> = std::sync::OnceLock::new();

#[cfg(windows)]
fn tray_gesture_preference(exe_names: &[&str]) -> Option<TrayGesturePreference> {
    let key = exe_names.first()?.to_ascii_lowercase();
    TRAY_GESTURE_PREFERENCE
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .ok()?
        .get(&key)
        .copied()
}

#[cfg(windows)]
fn remember_tray_gesture(exe_names: &[&str], preference: TrayGesturePreference) {
    let Some(key) = exe_names.first().map(|name| name.to_ascii_lowercase()) else {
        return;
    };
    let Ok(mut map) = TRAY_GESTURE_PREFERENCE
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
    else {
        return;
    };
    map.insert(key, preference);
}

/// 先单击托盘；Electron 单击未唤回时补一次双击；学到双击后再优先双击。
///
/// 2026-11-15 真机：QQ/WorkBuddy 单击就恢复；DimAgent 的托盘单击回调不显示窗口，
/// 双击才显示。**未知 Electron 首次单击必须等满完整预算**，不能因为 150 ms 内
/// 没看到窗口就补双击，否则单击有效但恢复较慢的应用会收到单击 + 双击。
#[cfg(windows)]
fn tray_restore_with_double_click(
    names: &[&str],
    exe_names: &[&str],
    known_hidden: Option<isize>,
    hidden_max_area: i64,
) -> (crate::tray_icons::TrayInvokeResult, Option<isize>) {
    let preference = tray_gesture_preference(exe_names);
    let mut first_result: Option<crate::tray_icons::TrayInvokeResult> = None;

    if preference == Some(TrayGesturePreference::Double) {
        let double = crate::tray_icons::invoke_electron_tray_double_click(exe_names);
        if double.submitted {
            if let Some(hwnd) = tray_restored_window(
                known_hidden,
                hidden_max_area,
                exe_names,
                RELAUNCH_VISIBLE_CHECKS,
            ) {
                return (double, Some(hwnd));
            }
            first_result = Some(double);
        }
        // 双击优先但没唤回：补一次单击，成功则把该 exe 切回单击优先。
        let single = crate::tray_icons::invoke_tray_icon(names, exe_names);
        if single.submitted {
            if let Some(hwnd) = tray_restored_window(
                known_hidden,
                hidden_max_area,
                exe_names,
                RELAUNCH_VISIBLE_CHECKS,
            ) {
                remember_tray_gesture(exe_names, TrayGesturePreference::Single);
                crate::ble::gatt_note(format!(
                    "app_launcher action=tray_retry gesture=single_click matched={} submitted={} method={} terminal_result=passed",
                    single.matched, single.submitted, single.method
                ));
                return (single, Some(hwnd));
            }
        }
        // 单击也失败时保留更有信息量的一次结果（避免把 matched=true 吞成 not_found）。
        let result = if single.submitted || single.matched {
            single
        } else {
            first_result.unwrap_or(crate::tray_icons::TrayInvokeResult {
                submitted: false,
                method: "not_found",
                matched: false,
            })
        };
        return (result, None);
    }

    // 未知或已知单击优先：先单击，且必须等满预算。单击成功立即返回（不会变慢）；
    // 只有确实等不到窗口才补双击。Unknown 的完整等待就是防止误发双击的安全边界。
    let tray = crate::tray_icons::invoke_tray_icon(names, exe_names);
    if tray.submitted {
        if let Some(hwnd) = tray_restored_window(
            known_hidden,
            hidden_max_area,
            exe_names,
            RELAUNCH_VISIBLE_CHECKS,
        ) {
            remember_tray_gesture(exe_names, TrayGesturePreference::Single);
            return (tray, Some(hwnd));
        }
    }
    first_result = Some(tray);

    // 单击优先但没唤回：Electron 补双击；成功后记住该 exe 需要双击。
    let first = first_result.unwrap_or(crate::tray_icons::TrayInvokeResult {
        submitted: false,
        method: "not_found",
        matched: false,
    });
    if first.submitted && first.method.starts_with("electron_") {
        let double = crate::tray_icons::invoke_electron_tray_double_click(exe_names);
        if double.submitted {
            let restored = tray_restored_window(
                known_hidden,
                hidden_max_area,
                exe_names,
                RELAUNCH_VISIBLE_CHECKS,
            );
            crate::ble::gatt_note(format!(
                "app_launcher action=tray_retry gesture=double_click matched={} submitted={} method={} terminal_result={}",
                double.matched,
                double.submitted,
                double.method,
                if restored.is_some() { "passed" } else { "failed" }
            ));
            if restored.is_some() {
                remember_tray_gesture(exe_names, TrayGesturePreference::Double);
            }
            return (double, restored);
        }
    }
    (first, None)
}

/// 托盘唤回后的面积门槛：可见最大窗口至少达到隐藏最大窗口的一半。
///
/// QQ 主窗口 960×620（595k）大于隐藏辅助窗 800×600（480k）→ 接受；
/// 微信登录小窗 295×387（114k）远小于隐藏主窗口 942k → 拒绝。
#[cfg(windows)]
fn visible_area_matches_hidden(visible_max_area: i64, hidden_max_area: i64) -> bool {
    visible_max_area.saturating_mul(2) >= hidden_max_area
}

/// 托盘图标触发后的有界复核。
///
/// 先认**已知隐藏窗口**自己变可见；若没有，再接受面积不小于隐藏最大窗口一半的
/// 可见窗口。原因（2026-11-15 QQ 真机）：隐藏主窗口偶尔被 DWM cloak，不在
/// `window_visibility` 候选里，托盘唤回的是另一个 `Chrome_WidgetWin_1` 句柄；
/// 只盯旧句柄会把已经成功的唤回误判为失败。面积门槛避免把登录/提示小窗
/// （微信 114k vs 主窗口 942k）当成成功。
#[cfg(windows)]
fn tray_restored_window(
    known_hidden: Option<isize>,
    hidden_max_area: i64,
    exe_names: &[&str],
    checks: u8,
) -> Option<isize> {
    // 已知句柄和面积兜底放在同一个轮询里：QQ 主窗口被 cloak 换了句柄时，
    // 不必先等满已知句柄的预算；DimAgent 单击无效果时也能更早进入双击补试。
    for attempt in 0..=checks {
        if let Some(hwnd) = known_hidden {
            let window = windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void);
            if unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(window) }.as_bool()
            {
                return Some(hwnd);
            }
        }
        let visibility = window_visibility(WindowSelector::ExecutableNames(exe_names));
        let restored = visibility.largest_visible.filter(|_| {
            known_hidden.is_none()
                || visible_area_matches_hidden(visibility.visible_max_area, hidden_max_area)
        });
        if let Some(hwnd) = restored {
            if known_hidden.is_some() {
                crate::ble::gatt_note(format!(
                    "app_launcher action=tray_restore_area_fallback visible_max_area={} hidden_max_area={}",
                    visibility.visible_max_area, hidden_max_area
                ));
            }
            return Some(hwnd);
        }
        if attempt < checks {
            std::thread::sleep(RELAUNCH_VISIBLE_WAIT);
        }
    }
    None
}

#[cfg(windows)]
fn running_window_disposition(
    visible_windows: usize,
    visible_max_area: i64,
    hidden_windows: usize,
    hidden_max_area: i64,
) -> RunningWindowDisposition {
    if hidden_windows > 0 && hidden_max_area > visible_max_area {
        RunningWindowDisposition::DelegateToApp
    } else if visible_windows > 0 {
        RunningWindowDisposition::ActivateVisible
    } else if hidden_windows > 0 {
        RunningWindowDisposition::DelegateToApp
    } else {
        RunningWindowDisposition::StartFresh
    }
}

/// custom `.exe` / `.lnk` 的运行中处置。
///
/// custom 目标同样不能在主窗口隐藏时直接 `ShowWindow`：飞书（Electron）主窗口被
/// 外部显示后会保留内部隐藏态，窗口可见但点击不进入应用（2026-11-12 本机复现）。
/// 隐藏主窗口一律只走应用自己的托盘图标；只有可见/最小化窗口才走
/// `activate_running`。
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CustomRunningPlan {
    ActivateVisible,
    DelegateHidden,
    Launch,
}

#[cfg(windows)]
fn custom_running_plan(visibility: WindowVisibility) -> CustomRunningPlan {
    match running_window_disposition(
        visibility.visible,
        visibility.visible_max_area,
        visibility.hidden,
        visibility.hidden_max_area,
    ) {
        RunningWindowDisposition::ActivateVisible => CustomRunningPlan::ActivateVisible,
        RunningWindowDisposition::DelegateToApp => CustomRunningPlan::DelegateHidden,
        RunningWindowDisposition::StartFresh => CustomRunningPlan::Launch,
    }
}

/// 第一次按常规公开 API 激活；若 Windows 只闪任务栏、前台读回仍不是目标进程，
/// 再用一次成对 Alt 边沿解除 foreground lock 后重试。API 布尔值只作诊断，
/// 最终成功判据必须是 `GetForegroundWindow` 读回属于目标进程。
fn drive_foreground_activation(
    mut attempt: impl FnMut(bool) -> ForegroundAttempt,
) -> ForegroundActivationOutcome {
    let first = attempt(false);
    if first.target_is_foreground {
        return ForegroundActivationOutcome {
            activated: true,
            attempt_count: 1,
            alt_unlock_submitted: false,
            last_set_foreground_ok: first.set_foreground_ok,
        };
    }

    let retry = attempt(true);
    ForegroundActivationOutcome {
        activated: retry.target_is_foreground,
        attempt_count: 2,
        alt_unlock_submitted: retry.alt_unlock_submitted,
        last_set_foreground_ok: retry.set_foreground_ok,
    }
}

/// 复核"已知的那个隐藏窗口"是否已经由应用自己显示出来（有界）。供注册应用路径复用。
#[cfg(windows)]
pub(crate) fn readback_hidden_window_shown(hwnd: Option<isize>) -> bool {
    hwnd.is_some_and(|hwnd| win_impl::known_window_shown(hwnd))
}

/// 已运行注册应用在激活契约后复核应用自己是否显示窗口：3 × 200 ms。
///
/// 比托盘/重新拉起的 1.2 s 短：失败后 `ensure_open_only_foreground` 会继续
/// 每 500 ms 观察并激活可见窗口，不需要在这里干等满 1.2 s
/// （2026-11-12 飞书冷启动 1.3 s 等待优化）。
#[cfg(windows)]
pub(crate) fn readback_hidden_window_shown_brief(hwnd: Option<isize>) -> bool {
    hwnd.is_some_and(|hwnd| win_impl::known_window_shown_with_checks(hwnd, APP_SELF_SHOWN_CHECKS))
}

/// 复核应用是否自己把已知隐藏窗口显示出来：6 × 200 ms（托盘图标路线与
/// "重新拉起"共用）。冷启动到窗口出现通常在 1 s 内，没有出现就按失败处理、
/// 回落到定点显示已知窗口的路径。
const RELAUNCH_VISIBLE_CHECKS: u8 = 6;
const APP_SELF_SHOWN_CHECKS: u8 = 3;
const RELAUNCH_VISIBLE_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

/// 启动之后的**有界置前**预算：20 × 150 ms。
///
/// 为什么必须有它（2026-10-15 现场）：ShellExecute 启动打包应用（计算器）后，
/// 新开的窗口**不会**自动拿到前台（实测：前台窗口仍属于别的进程），用户的第一按
/// 表现为"打开了但没到最前"、第二按才置前。启动完成后按本应用窗口口径
/// （含 AUMID 合并）轮询，窗口一出现就强制置前。
/// 20 × 150 ms = 3 s：覆盖飞书等 Electron 应用冷启动/单实例转发的慢窗口
/// （2026-11-15 用户反馈"有时打开后不在最前台"；原 10 × 150 ms 预算偏紧）。
const LAUNCH_FOREGROUND_CHECKS: u8 = 20;
const LAUNCH_FOREGROUND_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

/// 置前失败时再等 150 ms 重试一次。Windows 前台锁/瞬时焦点切换会偶发拒绝；
/// 成功路径不增加等待。
#[cfg(windows)]
fn activate_known_window_with_retry(hwnd: isize) -> bool {
    if unsafe { win_impl::activate_known_window(hwnd) } {
        return true;
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    unsafe { win_impl::activate_known_window(hwnd) }
}

/// 高完整性前台窗口（例如以管理员/System 运行的 IDE）会拒绝较低完整性进程的
/// AttachThreadInput/SetForegroundWindow。此时改走「临时全局热键」：
/// 1) 本线程创建隐藏窗口并注册 Ctrl+Shift+Alt+F12 等冷门组合；
/// 2) 由 SYSTEM 服务虚拟键盘敲一次该组合（不受 UIPI 限制）；
/// 3) WM_HOTKEY 投递到本进程后，系统授予前台切换权限，同一线程立即
///    SetForegroundWindow 目标窗口。
#[cfg(windows)]
fn activate_window_via_hotkey(hwnd: isize) -> bool {
    activate_window_via_hotkey_with(hwnd, |chord| {
        crate::service_inject::tap_chord_with_hold(chord, 60)
    })
}

#[cfg(windows)]
fn activate_window_via_hotkey_with(
    hwnd: isize,
    inject: impl FnOnce(&crate::send_input::KeyChord) -> Result<(), &'static str>,
) -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, VK_F10, VK_F11, VK_F12,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetForegroundWindow, PeekMessageW, SetForegroundWindow,
        MSG, PM_REMOVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_HOTKEY,
    };

    use crate::send_input::KeyCode;

    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    const HOTKEY_ID: i32 = 0x5341;
    let started = std::time::Instant::now();
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !crate::service_inject::available() {
        crate::ble::gatt_note(
            "app_launcher action=foreground_hotkey terminal_result=skipped reason=service_unavailable"
                .to_owned(),
        );
        return false;
    }
    let hidden = match unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("SayAllForegroundHotkey"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    } {
        Ok(hidden) => hidden,
        Err(error) => {
            crate::ble::gatt_note(format!(
                "app_launcher action=foreground_hotkey terminal_result=failed reason=window_create detail={error}"
            ));
            return false;
        }
    };
    let modifiers = MOD_ALT | MOD_CONTROL | MOD_SHIFT;
    let mut registered = None;
    for (vk, code) in [
        (VK_F12, KeyCode::F12),
        (VK_F11, KeyCode::F11),
        (VK_F10, KeyCode::F10),
    ] {
        if unsafe { RegisterHotKey(Some(hidden), HOTKEY_ID, modifiers, u32::from(vk.0)) }.is_ok() {
            registered = Some(code);
            break;
        }
    }
    let Some(code) = registered else {
        let _ = unsafe { DestroyWindow(hidden) };
        crate::ble::gatt_note(
            "app_launcher action=foreground_hotkey terminal_result=failed reason=register_hotkey"
                .to_owned(),
        );
        return false;
    };
    let chord = crate::send_input::KeyChord {
        keys: vec![KeyCode::Control, KeyCode::Shift, KeyCode::Alt, code],
    };
    let injected = inject(&chord);
    let mut triggered = false;
    if injected.is_ok() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(900);
        while std::time::Instant::now() < deadline {
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, Some(hidden), 0, 0, PM_REMOVE).as_bool() } {
                if message.message == WM_HOTKEY && message.wParam.0 as i32 == HOTKEY_ID {
                    triggered = true;
                }
            }
            if triggered {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let mut activated = false;
    if triggered {
        let target = HWND(hwnd as *mut core::ffi::c_void);
        let _ = unsafe { SetForegroundWindow(target) };
        for _ in 0..6 {
            if unsafe { GetForegroundWindow() } == target {
                activated = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
    let _ = unsafe { UnregisterHotKey(Some(hidden), HOTKEY_ID) };
    let _ = unsafe { DestroyWindow(hidden) };
    crate::ble::gatt_note(format!(
        "app_launcher action=foreground_hotkey injected={} triggered={triggered} terminal_result={} elapsed_ms={}",
        injected.is_ok(),
        if activated { "passed" } else { "failed" },
        started.elapsed().as_millis(),
    ));
    activated
}

/// 已知窗口的有界置前重试：窗口已出现但首次被 Windows 拒绝时，持续尝试到
/// 预算耗尽（登录小窗/刚启动窗口常在第 1 秒后才接受前台）。
#[cfg(windows)]
fn activate_known_window_until(hwnd: isize, budget: std::time::Duration) -> bool {
    let started = std::time::Instant::now();
    loop {
        if unsafe { win_impl::activate_known_window(hwnd) } {
            return true;
        }
        if started.elapsed() >= budget {
            return false;
        }
        std::thread::sleep(LAUNCH_FOREGROUND_WAIT);
    }
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchForegroundOutcome {
    Activated,
    Denied,
    WindowNotObserved,
}

/// 启动后的有界置前：等待目标窗口出现（最长 3 s），出现后持续重试置前
/// （最长 3 s）。不能因为窗口刚出现时一次失败就放弃：微信登录小窗冷启动时
/// 窗口已可见但前台锁/初始化尚未就绪，立即返回错误会表现为"打开了但没到最前"。
#[cfg(windows)]
fn foreground_after_launch_target(
    mut find_hwnd: impl FnMut() -> Option<isize>,
    window_budget: std::time::Duration,
    activation_budget: std::time::Duration,
) -> LaunchForegroundOutcome {
    let started = std::time::Instant::now();
    let mut first_seen: Option<std::time::Instant> = None;
    loop {
        if let Some(hwnd) = find_hwnd() {
            let seen_at = *first_seen.get_or_insert_with(std::time::Instant::now);
            if activate_known_window_with_retry(hwnd) {
                return LaunchForegroundOutcome::Activated;
            }
            if seen_at.elapsed() >= activation_budget {
                return LaunchForegroundOutcome::Denied;
            }
        } else if started.elapsed() >= window_budget {
            return LaunchForegroundOutcome::WindowNotObserved;
        }
        std::thread::sleep(LAUNCH_FOREGROUND_WAIT);
    }
}

#[cfg(windows)]
const LAUNCH_FOREGROUND_WINDOW_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);
#[cfg(windows)]
const LAUNCH_FOREGROUND_ACTIVATION_BUDGET: std::time::Duration = std::time::Duration::from_secs(3);

/// 启动完成后的有界置前；等不到窗口就返回 `Ok`（应用可能仍在启动，界面稍后自行出现）。
#[cfg(windows)]
fn foreground_after_launch(app: &PresetApp) -> Result<(), String> {
    let outcome = foreground_after_launch_target(
        || target_window_visibility(app.id).and_then(|visit| visit.largest_visible),
        LAUNCH_FOREGROUND_WINDOW_BUDGET,
        LAUNCH_FOREGROUND_ACTIVATION_BUDGET,
    );
    match outcome {
        LaunchForegroundOutcome::Activated => {
            crate::ble::gatt_note(format!(
                "app_launcher action=activate_or_launch preset={} phase=foreground_after_launch terminal_result=passed",
                app.id
            ));
            Ok(())
        }
        LaunchForegroundOutcome::Denied => {
            crate::ble::gatt_note(format!(
                "app_launcher action=activate_or_launch preset={} phase=foreground_after_launch terminal_result=failed",
                app.id
            ));
            Err("Windows 拒绝将目标应用切换到前台".to_owned())
        }
        LaunchForegroundOutcome::WindowNotObserved => {
            crate::ble::gatt_note(format!(
                "app_launcher action=activate_or_launch preset={} phase=foreground_after_launch terminal_result=skipped reason=window_not_observed_within_budget",
                app.id
            ));
            Ok(())
        }
    }
}

/// 自定义目标的窗口口径：exe 名 + `.lnk` 的同安装目录同族进程。
#[cfg(windows)]
fn custom_window_visibility(
    entry_path: &str,
    exe_name: &str,
    is_shortcut: bool,
) -> WindowVisibility {
    let by_name = window_visibility(WindowSelector::ExecutableNames(&[exe_name]));
    if !is_shortcut {
        return by_name;
    }
    by_name.merge(window_visibility(WindowSelector::InstallDirectoryFamily {
        resolved_path: entry_path,
        app_user_model_id: "",
    }))
}

/// 自定义路径启动后的有界置前。
///
/// 2026-11-15 现场：飞书 `.lnk` 在已运行时通过启动入口唤回，但自定义路径此前
/// 直接返回 `launch_explicit`，没有预设路径的 `foreground_after_launch` 等待，
/// 窗口出现后仍停在别的应用后面。`.lnk` 常指向根目录启动器，真正窗口可能在
/// `app\` 子目录（飞书 2026-11-12 现场），因此同族进程也要并入。
#[cfg(windows)]
fn foreground_after_custom_launch(
    entry_path: &str,
    exe_name: &str,
    is_shortcut: bool,
) -> Result<(), String> {
    let outcome = foreground_after_launch_target(
        || custom_window_visibility(entry_path, exe_name, is_shortcut).largest_visible,
        LAUNCH_FOREGROUND_WINDOW_BUDGET,
        LAUNCH_FOREGROUND_ACTIVATION_BUDGET,
    );
    match outcome {
        LaunchForegroundOutcome::Activated => {
            crate::ble::gatt_note(
                "app_launcher action=activate_or_launch target_kind=custom phase=foreground_after_launch terminal_result=passed"
                    .to_owned(),
            );
            Ok(())
        }
        LaunchForegroundOutcome::Denied => {
            crate::ble::gatt_note(
                "app_launcher action=activate_or_launch target_kind=custom phase=foreground_after_launch terminal_result=failed"
                    .to_owned(),
            );
            Err("Windows 拒绝将目标应用切换到前台".to_owned())
        }
        LaunchForegroundOutcome::WindowNotObserved => {
            crate::ble::gatt_note(
                "app_launcher action=activate_or_launch target_kind=custom phase=foreground_after_launch terminal_result=skipped reason=window_not_observed_within_budget"
                    .to_owned(),
            );
            Ok(())
        }
    }
}

/// `SetForegroundWindow` 之后 Windows 可能异步完成前台切换，单次读回会把成功的
/// 置前误判为失败。这里做有界复核：首次读回，失败后等待 `wait()` 再读回，最多
/// `rechecks` 次。成功判据仍是前台读回本身，复核只影响"还要不要重试"。
fn readback_with_recheck(
    mut is_foreground: impl FnMut() -> bool,
    mut wait: impl FnMut(),
    rechecks: u8,
) -> bool {
    if is_foreground() {
        return true;
    }
    for _ in 0..rechecks {
        wait();
        if is_foreground() {
            return true;
        }
    }
    false
}

/// 已运行 → 恢复窗口并前置。区分“未找到”与“找到但 Windows 拒绝前置”，
/// 防止后者被误报为成功或错误地再启动一个实例。
#[cfg(windows)]
fn activate_running(exe_names: &[&str]) -> RunningActivation {
    use std::collections::HashSet;

    let wanted: HashSet<String> = exe_names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();

    // 进程快照：exe 名 → pid 集合。
    let mut pids: HashSet<u32> = HashSet::new();
    unsafe {
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return RunningActivation::NotFound;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
            if wanted.contains(&name) {
                pids.insert(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    if pids.is_empty() {
        return RunningActivation::NotFound;
    }

    activate_process_windows(&pids)
}

/// 按 Windows 激活契约返回的 PID 查找主窗口，并以与普通 EXE 相同的读回判据
/// 恢复/前置。注册应用的启动提交成功不代表窗口已经到了前台。
#[cfg(windows)]
pub(crate) fn activate_process_window(pid: u32) -> bool {
    let pids = std::collections::HashSet::from([pid]);
    matches!(
        activate_process_windows(&pids),
        RunningActivation::Activated(_)
    )
}

/// AUMID 是 Windows 用来把一个应用的多个进程和窗口关联起来的公开身份。
/// Electron/MSIX 应用的激活契约 PID 可能不是拥有主窗口的 PID，因此按精确
/// AUMID 收集同一应用的进程后再激活，不能只盯契约返回的单个进程。
#[cfg(windows)]
pub(crate) fn activate_application_window(app_user_model_id: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    if matches!(
        activate_windows_by_app_user_model_id(app_user_model_id),
        RunningActivation::Activated(_)
    ) {
        crate::gatt_note(
            "app_launcher action=identity_match source=window_aumid terminal_result=passed"
                .to_owned(),
        );
        return true;
    }

    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return false;
    };
    let mut pids = std::collections::HashSet::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        if process_app_user_model_id(entry.th32ProcessID)
            .is_some_and(|value| value.eq_ignore_ascii_case(app_user_model_id))
        {
            pids.insert(entry.th32ProcessID);
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    let activated = !pids.is_empty()
        && matches!(
            activate_process_windows(&pids),
            RunningActivation::Activated(_)
        );
    if activated {
        crate::gatt_note(
            "app_launcher action=identity_match source=process_aumid terminal_result=passed"
                .to_owned(),
        );
    }
    activated
}

#[cfg(windows)]
fn activate_windows_by_app_user_model_id(app_user_model_id: &str) -> RunningActivation {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::EnumWindows;

    let mut context = AppIdentityEnumContext {
        app_user_model_id,
        activation: None,
        hidden_candidates: Vec::new(),
        minimized_candidates: Vec::new(),
        visible_candidates: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_app_identity_windows_proc),
            LPARAM(&mut context as *mut AppIdentityEnumContext as isize),
        );
    }
    if context.activation.is_none() {
        context.activation = unsafe {
            win_impl::activate_visible_or_hidden(
                &context.minimized_candidates,
                &context.visible_candidates,
                &context.hidden_candidates,
            )
        };
    }
    match context.activation {
        Some(outcome) if outcome.activated => RunningActivation::Activated(outcome),
        Some(_) => RunningActivation::ForegroundDenied,
        None => RunningActivation::NotFound,
    }
}

#[cfg(windows)]
pub(crate) fn activate_executable_path(executable_path: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return false;
    };
    let mut pids = std::collections::HashSet::new();
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        if process_image_path(entry.th32ProcessID)
            .is_some_and(|image| process_image_matches_target(&image, executable_path))
        {
            pids.insert(entry.th32ProcessID);
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    !pids.is_empty()
        && matches!(
            activate_process_windows(&pids),
            RunningActivation::Activated(_)
        )
}

fn normalized_windows_path(value: &str) -> String {
    value
        .strip_prefix(r"\\?\")
        .unwrap_or(value)
        .replace('/', "\\")
        .to_ascii_lowercase()
}

fn process_image_matches_target(image: &str, target: &str) -> bool {
    normalized_windows_path(image) == normalized_windows_path(target)
}

/// 启动器式注册目标的「同族进程」判定（纯函数，便于单测）。
///
/// 背景（2026-10-02 实测）：`shell:AppsFolder\Kingsoft.Office.WPS` 的
/// `PKEY_Link_TargetParsingPath` 解析结果是启动器 `...\WPS Office\ksolaunch.exe`，
/// 而真正承载文档窗口的进程是 `...\WPS Office\<版本>\office6\wps.exe`。此时
/// 「按精确路径找运行中进程」必然落空，于是每次触发都新开一个窗口。
///
/// 判定规则：候选必须位于解析路径的同一安装目录之下（含子目录），且不是解析
/// 路径本身。返回 `Some(1)` 表示优先候选——exe 基名出现在 AUMID 里（如
/// `Kingsoft.Office.WPS` ↔ `wps.exe`）；`Some(0)` 表示同目录下的其它可执行文件
/// （可用但不优先，避免把「WPS 表格」当成「WPS 文字」）；`None` 表示不相干。
pub fn launcher_family_rank(
    image_path: &str,
    resolved_path: &str,
    app_user_model_id: &str,
) -> Option<u8> {
    let image = normalized_windows_path(image_path);
    let resolved = normalized_windows_path(resolved_path);
    if image.is_empty() || resolved.is_empty() || image == resolved {
        return None;
    }
    let install_dir = resolved.rsplit_once('\\')?.0;
    if install_dir.is_empty() || !image.starts_with(&format!("{install_dir}\\")) {
        return None;
    }
    let file_name = image.rsplit('\\').next().unwrap_or_default();
    let stem = file_name.strip_suffix(".exe").unwrap_or(file_name);
    let aumid = app_user_model_id.to_ascii_lowercase();
    if stem.chars().count() >= 2 && aumid.contains(stem) {
        Some(1)
    } else {
        Some(0)
    }
}

/// 同安装目录同族进程的 PID 集合：`(优先, 兜底)`。
///
/// 与 `activate_install_directory_family` 共用同一份扫描，避免"可见性查询"
/// 和"激活"使用两套口径——2026-11-12 飞书注册应用现场：窗口属于
/// `app\Feishu.exe`，而注册项解析到根目录 `Feishu.exe`；按精确路径查不到窗口，
/// 同族兜底却能看到并 `ShowWindow` 隐藏主窗口。
#[cfg(windows)]
fn pids_for_install_directory_family(
    resolved_path: &str,
    app_user_model_id: &str,
) -> (
    std::collections::HashSet<u32>,
    std::collections::HashSet<u32>,
) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut preferred = std::collections::HashSet::new();
    let mut fallback = std::collections::HashSet::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return (preferred, fallback);
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        if let Some(image) = process_image_path(entry.th32ProcessID) {
            match launcher_family_rank(&image, resolved_path, app_user_model_id) {
                Some(1) => {
                    preferred.insert(entry.th32ProcessID);
                }
                Some(_) => {
                    fallback.insert(entry.th32ProcessID);
                }
                None => {}
            }
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    (preferred, fallback)
}

/// 启动器式目标的兜底激活：在同一安装目录下寻找同族进程并前置其窗口。
#[cfg(windows)]
pub(crate) fn activate_install_directory_family(
    resolved_path: &str,
    app_user_model_id: &str,
) -> bool {
    let (preferred, fallback) = pids_for_install_directory_family(resolved_path, app_user_model_id);
    let activated = !preferred.is_empty()
        && matches!(
            activate_process_windows(&preferred),
            RunningActivation::Activated(_)
        );
    if activated {
        return true;
    }
    !fallback.is_empty()
        && matches!(
            activate_process_windows(&fallback),
            RunningActivation::Activated(_)
        )
}

#[cfg(windows)]
pub(crate) fn process_image_path(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = vec![0u16; 32768];
    let mut length = buffer.len() as u32;
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(process);
    }
    queried.then(|| String::from_utf16_lossy(&buffer[..length as usize]))
}

#[cfg(windows)]
pub(crate) fn process_app_user_model_id(pid: u32) -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let result = (|| {
        let mut length = 0u32;
        if unsafe { GetApplicationUserModelId(process, &mut length, None) }
            != ERROR_INSUFFICIENT_BUFFER
            || !(2..=4096).contains(&length)
        {
            return None;
        }
        let mut buffer = vec![0u16; length as usize];
        if unsafe {
            GetApplicationUserModelId(process, &mut length, Some(PWSTR(buffer.as_mut_ptr())))
        } != ERROR_SUCCESS
        {
            return None;
        }
        let used = buffer.iter().position(|value| *value == 0)?;
        String::from_utf16(&buffer[..used]).ok()
    })();
    unsafe {
        let _ = CloseHandle(process);
    }
    result
}

/// 窗口可见性查询口径：与 activate_* 系列一致，用于先问"有没有可见窗口"，
/// 再决定是直接激活还是交给应用自己的打开路径。
#[cfg(windows)]
pub(crate) enum WindowSelector<'a> {
    ExecutableNames(&'a [&'a str]),
    ExecutablePath(&'a str),
    AppUserModelId(&'a str),
    /// 启动器式注册目标：解析路径 + 同安装目录同族进程。
    InstallDirectoryFamily {
        resolved_path: &'a str,
        app_user_model_id: &'a str,
    },
}

/// 只读枚举结果。`largest_hidden` 是**面积最大**的隐藏候选（通常是应用主窗口），
/// 用于复核"应用是否把我们已知的主窗口自己显示出来"，以及回落时定点显示它——
/// 只看"有没有可见窗口"会被应用一闪而过的登录/入口小窗口骗过（2026-10-03 实测假阳性）。
#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct WindowVisibility {
    pub visible: usize,
    pub hidden: usize,
    pub largest_hidden: Option<isize>,
    /// 面积最大的**可见**窗口（按 AUMID/进程匹配到的"主窗口"；用于"已运行就前置"
    /// 而不是重新启动——打包应用重新启动会新开实例，2026-10-15 现场）。
    pub largest_visible: Option<isize>,
    /// 当前前台窗口是否属于该应用的可见窗口集合。
    ///
    /// 不能只看 `largest_visible`：同一应用多个窗口时，前台可能是较小的那个
    /// （Chrome 双窗口），按面积最大窗口判断会误报「未在前台」并切走当前窗口。
    pub foreground_visible: bool,
    pub visible_max_area: i64,
    pub hidden_max_area: i64,
}

#[cfg(windows)]
impl WindowVisibility {
    pub(crate) const EMPTY: Self = Self {
        visible: 0,
        hidden: 0,
        largest_hidden: None,
        largest_visible: None,
        foreground_visible: false,
        visible_max_area: 0,
        hidden_max_area: 0,
    };

    /// 合并两个口径（同一应用的 AUMID 与 exe 路径命中可能重叠，取较大者即可）。
    pub(crate) fn merge(self, other: Self) -> Self {
        Self {
            visible: self.visible.max(other.visible),
            hidden: self.hidden.max(other.hidden),
            largest_hidden: match (self.largest_hidden, other.largest_hidden) {
                (Some(left), Some(right)) => {
                    if self.hidden_max_area >= other.hidden_max_area {
                        Some(left)
                    } else {
                        Some(right)
                    }
                }
                (left, right) => left.or(right),
            },
            largest_visible: match (self.largest_visible, other.largest_visible) {
                (Some(left), Some(right)) => {
                    if self.visible_max_area >= other.visible_max_area {
                        Some(left)
                    } else {
                        Some(right)
                    }
                }
                (left, right) => left.or(right),
            },
            foreground_visible: self.foreground_visible || other.foreground_visible,
            visible_max_area: self.visible_max_area.max(other.visible_max_area),
            hidden_max_area: self.hidden_max_area.max(other.hidden_max_area),
        }
    }
}

/// 目标进程/AUMID 当前可见窗口与隐藏窗口的数量（与激活路径同一份过滤规则）。
/// 只读枚举：不显示、不置前、不写任何窗口状态。
///
/// 预设应用若登记了 AUMID（[`preset_aumid`]），结果**合并两个口径**——打包应用的
/// 窗口按进程/映像名常常看不到，只有 AUMID 口径可见（2026-10-15 实测）。
#[cfg(windows)]
pub(crate) fn target_window_visibility(target: &str) -> Option<WindowVisibility> {
    if crate::registered_apps::is_registered_target(target) {
        let aumid = target.strip_prefix(crate::registered_apps::REGISTERED_PREFIX)?;
        // AUMID 与 exe 路径两个口径都查（2026-10-19 现场：WorkBuddy 这类 Electron
        // 应用由「扫描本机应用」登记为 `shell:AppsFolder\Vendor.App`，但它的窗口
        // 没有 AUMID ⇒ 只按 AUMID 查会得到 0 个窗口，聚焦/记录位置报
        // "目标应用没有可见窗口"）。shell 项里的 `System.Link.TargetParsingPath`
        // 给出真实 exe，启动路径本来就用它，这里复用同一口径。
        let by_identity = window_visibility(WindowSelector::AppUserModelId(aumid));
        let resolved_path = crate::registered_apps::resolve_registered_executable_path(target);
        let by_path = resolved_path
            .as_deref()
            .map_or(WindowVisibility::EMPTY, |path| {
                window_visibility(WindowSelector::ExecutablePath(path))
            });
        // 启动器式注册项：窗口可能属于同目录 `app\Feishu.exe`，精确路径查不到。
        // 前台等待与启动判定必须共用同一份同族口径，否则会出现
        // `registered_app_launch foreground_observed` 但 `focus_wait_foreground timeout`
        // 的撕裂状态，随后误触发重试并把用户刚关掉的窗口重新拉起（2026-11-12 飞书）。
        let by_family = resolved_path
            .as_deref()
            .map_or(WindowVisibility::EMPTY, |path| {
                window_visibility(WindowSelector::InstallDirectoryFamily {
                    resolved_path: path,
                    app_user_model_id: aumid,
                })
            });
        return Some(by_identity.merge(by_path).merge(by_family));
    }
    if let Some(app) = preset_app(target) {
        let by_exe = window_visibility(WindowSelector::ExecutableNames(app.exe_names));
        return Some(match preset_aumid(app.id) {
            Some(aumid) => by_exe.merge(window_visibility(WindowSelector::AppUserModelId(aumid))),
            None => by_exe,
        });
    }
    if is_custom_path_target(target) {
        let is_shortcut = target.to_ascii_lowercase().ends_with(".lnk");
        let resolved = if is_shortcut {
            resolve_lnk(target)
                .map(|shortcut| shortcut.exe_path)
                .unwrap_or_else(|| target.to_owned())
        } else {
            target.to_owned()
        };
        let by_path = window_visibility(WindowSelector::ExecutablePath(&resolved));
        // `.lnk` 常指向根目录启动器，真正窗口在 `app\` 子目录。焦点等待/就绪判定
        // 必须把同族窗口算进来，否则会误判"没到前台"并再次拉起（2026-11-12 飞书）。
        let by_family = is_shortcut.then(|| {
            window_visibility(WindowSelector::InstallDirectoryFamily {
                resolved_path: &resolved,
                app_user_model_id: "",
            })
        });
        return Some(by_family.map_or(by_path, |family| by_path.merge(family)));
    }
    None
}

/// 空 AUMID 表示“只按 PID/安装目录兜底”，不能作为窗口身份匹配条件。
#[cfg(windows)]
fn non_empty_app_user_model_id(value: &str) -> Option<&str> {
    (!value.is_empty()).then_some(value)
}

/// 窗口是否属于目标：PID 命中，或**非空** AUMID 与窗口 AUMID 相等。
///
/// 单独抽出来是为了让空 AUMID 的回归测试覆盖真正的匹配谓词，而不是只测
/// 一个转换函数；`enum_visibility_proc` 必须使用同一份逻辑。
#[cfg(windows)]
fn window_identity_matches(
    by_pid: bool,
    app_user_model_id: Option<&str>,
    window_aumid: Option<&str>,
) -> bool {
    by_pid
        || app_user_model_id
            .filter(|value| !value.is_empty())
            .zip(window_aumid)
            .is_some_and(|(want, got)| got.eq_ignore_ascii_case(want))
}

#[cfg(windows)]
pub(crate) fn window_visibility(selector: WindowSelector<'_>) -> WindowVisibility {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::EnumWindows;

    let (pids, app_user_model_id) = match selector {
        WindowSelector::ExecutableNames(names) => (pids_for_exe_names(names), None),
        WindowSelector::ExecutablePath(path) => (pids_for_executable_path(path), None),
        WindowSelector::AppUserModelId(aumid) => (pids_for_app_user_model_id(aumid), Some(aumid)),
        WindowSelector::InstallDirectoryFamily {
            resolved_path,
            app_user_model_id,
        } => {
            let (preferred, fallback) =
                pids_for_install_directory_family(resolved_path, app_user_model_id);
            let mut pids = preferred;
            pids.extend(fallback);
            // 空 AUMID 不是“匹配所有窗口”的占位符：自定义 `.lnk` 走同目录兜底时
            // 传入的就是空串（2026-11-16 探针实测）。若无条件转成 Some("")，
            // `enum_visibility_proc` 会把所有空 AUMID 窗口（包括无线麦自己的
            // Tauri Window）当成目标，飞书窗口还没出现时就会误报 foreground passed。
            (pids, non_empty_app_user_model_id(app_user_model_id))
        }
    };
    if pids.is_empty() && app_user_model_id.is_none() {
        return WindowVisibility::EMPTY;
    }
    let mut context = win_impl::VisibilityEnumContext {
        pids: &pids,
        app_user_model_id,
        visible: 0,
        hidden: 0,
        largest_hidden: None,
        largest_hidden_area: 0,
        largest_visible: None,
        visible_max_area: 0,
        foreground_visible: false,
    };
    unsafe {
        let _ = EnumWindows(
            Some(win_impl::enum_visibility_proc),
            LPARAM(&mut context as *mut win_impl::VisibilityEnumContext as isize),
        );
    }
    WindowVisibility {
        visible: context.visible,
        hidden: context.hidden,
        largest_hidden: context.largest_hidden,
        largest_visible: context.largest_visible,
        foreground_visible: context.foreground_visible,
        visible_max_area: context.visible_max_area,
        hidden_max_area: context.largest_hidden_area,
    }
}

/// 进程快照：可执行文件路径 → pid 集合（不同进程的映像路径可能大小写/前缀不同）。
#[cfg(windows)]
fn pids_for_executable_path(executable_path: &str) -> std::collections::HashSet<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut pids = std::collections::HashSet::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return pids;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        if process_image_path(entry.th32ProcessID)
            .as_deref()
            .is_some_and(|image| process_image_matches_target(image, executable_path))
        {
            pids.insert(entry.th32ProcessID);
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    pids
}

/// 进程快照：可执行文件名 → pid 集合。
#[cfg(windows)]
pub(crate) fn pids_for_exe_names(exe_names: &[&str]) -> std::collections::HashSet<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let wanted: std::collections::HashSet<String> = exe_names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut pids = std::collections::HashSet::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return pids;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        let len = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
        if wanted.contains(&name) {
            pids.insert(entry.th32ProcessID);
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    pids
}

/// 契约 PID 可能不是拥有主窗口的 PID，因此按精确 AUMID 收集同一应用的进程。
#[cfg(windows)]
fn pids_for_app_user_model_id(app_user_model_id: &str) -> std::collections::HashSet<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut pids = std::collections::HashSet::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return pids;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        if process_app_user_model_id(entry.th32ProcessID)
            .is_some_and(|value| value.eq_ignore_ascii_case(app_user_model_id))
        {
            pids.insert(entry.th32ProcessID);
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(snapshot);
    }
    pids
}

#[cfg(windows)]
fn activate_process_windows(pids: &std::collections::HashSet<u32>) -> RunningActivation {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::EnumWindows;

    // 枚举顶层窗口：找到目标进程的主窗口（无所有者、非工具窗口）→ 恢复/显示并强制置前。
    // 优先级：最小化窗口（按键意图通常是还原它）→ 普通可见窗口 → 隐藏候选逐个回退激活。
    let mut context = EnumContext {
        pids,
        activation: None,
        hidden_candidates: Vec::new(),
        minimized_candidates: Vec::new(),
        visible_candidates: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_windows_proc),
            LPARAM(&mut context as *mut EnumContext as isize),
        );
    }
    if context.activation.is_none() {
        context.activation = unsafe {
            win_impl::activate_visible_or_hidden(
                &context.minimized_candidates,
                &context.visible_candidates,
                &context.hidden_candidates,
            )
        };
    }
    match context.activation {
        Some(outcome) if outcome.activated => RunningActivation::Activated(outcome),
        Some(_) => RunningActivation::ForegroundDenied,
        None => RunningActivation::NotFound,
    }
}

/// EnumWindows 回调（extern "system" ABI，无捕获）。
#[cfg(windows)]
mod win_impl {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::System::Threading::{
        AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
    };
    use windows::Win32::UI::HiDpi::{
        GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetPhysicalCursorPos, GetWindow, GetWindowLongW,
        GetWindowPlacement, GetWindowRect, GetWindowTextLengthW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, SetForegroundWindow, SetWindowPos, ShowWindow, GWL_EXSTYLE,
        GW_OWNER, HWND_NOTOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE,
        SW_SHOW, WINDOWPLACEMENT, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    };

    /// 隐藏候选最多记录/尝试的个数：覆盖"消息窗口 + 主窗口 + 辅助窗口"这类组合即可，
    /// 不宜更多——每次尝试都会显示并抢一次前台。
    pub(super) const HIDDEN_CANDIDATE_LIMIT: usize = 3;

    /// 置前读回复核：Windows 可能异步完成前台切换，读回失败要等一小段时间再确认，
    /// 避免把"已经切过去但读回偏早"误判为失败。
    const FOREGROUND_RECHECKS: u8 = 2;
    const FOREGROUND_RECHECK_WAIT: std::time::Duration = std::time::Duration::from_millis(120);

    pub(super) struct EnumContext<'a> {
        pub pids: &'a std::collections::HashSet<u32>,
        pub activation: Option<super::ForegroundActivationOutcome>,
        /// 目标进程的隐藏（如收进托盘）窗口候选，按枚举顺序排列；仅在无可见窗口时
        /// 逐个回退激活。第一个候选不一定是主窗口（消息/托盘窗口可能排在前面）。
        pub hidden_candidates: Vec<HWND>,
        /// 最小化的窗口候选（枚举顺序）。优先于可见窗口：按键的意图通常是把它还原出来，
        /// 而最小化窗口的 `GetWindowRect` 是退化值，不能按"第一个可见窗口"挑选。
        pub minimized_candidates: Vec<HWND>,
        /// 普通可见窗口候选（枚举顺序，排除最小化）。
        pub visible_candidates: Vec<HWND>,
    }

    fn record_minimized_candidate(candidates: &mut Vec<HWND>, hwnd: HWND) {
        if candidates.len() < HIDDEN_CANDIDATE_LIMIT {
            candidates.push(hwnd);
        }
    }

    /// 只读枚举：统计目标（pid 集合 / 窗口 AUMID）当前可见与隐藏的候选窗口数量，
    /// 并记下**面积最大**的隐藏候选（通常是主窗口，用于复核与定点回落）。
    pub(super) struct VisibilityEnumContext<'a> {
        pub pids: &'a std::collections::HashSet<u32>,
        pub app_user_model_id: Option<&'a str>,
        pub visible: usize,
        pub hidden: usize,
        pub largest_hidden: Option<isize>,
        pub largest_hidden_area: i64,
        pub largest_visible: Option<isize>,
        pub visible_max_area: i64,
        pub foreground_visible: bool,
    }

    pub(super) unsafe extern "system" fn enum_visibility_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let context = &mut *(lparam.0 as *mut VisibilityEnumContext);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let by_pid = context.pids.contains(&pid);
        let window_aumid = window_app_user_model_id(hwnd);
        if !super::window_identity_matches(
            by_pid,
            context.app_user_model_id,
            window_aumid.as_deref(),
        ) || !eligible_window_without_logging(hwnd)
        {
            return BOOL::from(true);
        }
        let area = layout_size(hwnd)
            .map(|(width, height)| i64::from(width) * i64::from(height))
            .unwrap_or(0);
        if IsWindowVisible(hwnd).as_bool() {
            context.visible += 1;
            if window_is_foreground(hwnd.0 as isize) {
                context.foreground_visible = true;
            }
            if area >= context.visible_max_area {
                context.visible_max_area = area;
                context.largest_visible = Some(hwnd.0 as isize);
            }
        } else {
            context.hidden += 1;
            if area > context.largest_hidden_area {
                context.largest_hidden_area = area;
                context.largest_hidden = Some(hwnd.0 as isize);
            }
        }
        BOOL::from(true)
    }

    /// 定点显示并置前一个已知窗口（回落用）。返回是否读回到前台。
    pub(super) unsafe fn activate_known_window(hwnd: isize) -> bool {
        let window = HWND(hwnd as *mut core::ffi::c_void);
        show_and_force_foreground(window).activated
    }

    /// 复核"已知的那个隐藏窗口"是否已经由应用自己显示出来（有界）。
    pub(super) fn known_window_shown(hwnd: isize) -> bool {
        known_window_shown_with_checks(hwnd, super::RELAUNCH_VISIBLE_CHECKS)
    }

    pub(super) fn known_window_shown_with_checks(hwnd: isize, checks: u8) -> bool {
        let target = HWND(hwnd as *mut core::ffi::c_void);
        super::readback_with_recheck(
            || unsafe { IsWindowVisible(target) }.as_bool(),
            || std::thread::sleep(super::RELAUNCH_VISIBLE_WAIT),
            checks,
        )
    }

    pub(super) struct AppIdentityEnumContext<'a> {
        pub app_user_model_id: &'a str,
        pub activation: Option<super::ForegroundActivationOutcome>,
        pub hidden_candidates: Vec<HWND>,
        pub minimized_candidates: Vec<HWND>,
        pub visible_candidates: Vec<HWND>,
    }

    fn record_hidden_candidate(candidates: &mut Vec<HWND>, hwnd: HWND) {
        if candidates.len() < HIDDEN_CANDIDATE_LIMIT {
            candidates.push(hwnd);
        }
    }

    fn window_class_name(hwnd: HWND) -> String {
        let mut buffer = [0u16; 256];
        let length = unsafe { GetClassNameW(hwnd, &mut buffer) }.max(0) as usize;
        String::from_utf16_lossy(&buffer[..length])
    }

    #[derive(Debug, Clone, Copy)]
    pub(crate) struct AltUnlockResult {
        pub pair_submitted: bool,
        pub physical_alt_held: bool,
    }

    // 进程/AUMID 只能确定应用身份，不能确定 HWND 的用途。Electron 等应用会
    // 在同一身份下创建崩溃监视、消息、托盘与渲染辅助窗口；它们也可能无 owner、
    // 非 WS_EX_TOOLWINDOW。窗口类只排除已知的框架辅助用途，尺寸兜底排除
    // 尚未布局的消息窗口；仅对 Chromium 主窗口类检查标题是否存在，
    // 不读取标题内容，也不以应用名称作判断。
    pub(super) fn window_rejection_reason(
        class_name: &str,
        width: i32,
        height: i32,
        owned: bool,
        cloaked: bool,
        has_title: bool,
    ) -> Option<&'static str> {
        if owned {
            return Some("owned");
        }
        if cloaked {
            return Some("cloaked");
        }
        // 消息/托盘窗口类：无内容、通常与屏幕同尺寸，但可能无 owner、非工具窗口、
        // 有正常尺寸，从而骗过下面所有兜底。2026-10-03 真机实测：微信收进托盘时
        // `Qt51514WxTrayIconMessageWindowClass`（1920×1025）在 EnumWindows 顺序里
        // 排在真正主窗口 `Qt51514QWindowIcon` 之前；把它当"主窗口"显示出来会得到
        // 一个盖住整屏、点击无反应的空白窗口（用户报告"打开的目标应用点不动"）。
        if class_name.starts_with("crashpad_")
            || class_name == "Base_PowerMessageWindow"
            || class_name == "Chrome_WidgetWin_0"
            || class_name.contains("NotifyIconHostWindow")
            || class_name.contains("SystemPreferencesHostWindow")
            || class_name == "Chrome_StatusTrayWindow"
            || class_name.contains("MessageWindow")
            || class_name.contains("TrayIcon")
        {
            return Some("auxiliary_class");
        }
        // Chromium/Electron 的无标题 Chrome_WidgetWin_1 也可能是预创建的
        // 空白 BrowserWindow。即使它有正常尺寸和 WS_EX_APPWINDOW，也不能
        // 在应用自己的激活契约完成前把它强制显示出来。
        if class_name == "Chrome_WidgetWin_1" && !has_title {
            return Some("untitled_chromium_window");
        }
        if width < 120 || height < 80 {
            return Some("small_or_unlaid_out");
        }
        None
    }

    /// 窗口"布局尺寸"：最小化窗口用 `GetWindowPlacement` 的还原矩形。
    /// `GetWindowRect` 对最小化窗口返回退化值（实测 160×28），会被尺寸兜底误判成
    /// "尚未布局的小窗口"——而最小化的主窗口恰恰是按键后要还原的目标（2026-10-03 实测：
    /// 微信最小化后主窗口被排除，只剩登录小窗口可选，用户看到的就是那个小窗口）。
    unsafe fn layout_size(hwnd: HWND) -> Option<(i32, i32)> {
        if IsWindowVisible(hwnd).as_bool() && IsIconic(hwnd).as_bool() {
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            if GetWindowPlacement(hwnd, &mut placement).is_ok() {
                return Some((
                    placement.rcNormalPosition.right - placement.rcNormalPosition.left,
                    placement.rcNormalPosition.bottom - placement.rcNormalPosition.top,
                ));
            }
        }
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        Some((rect.right - rect.left, rect.bottom - rect.top))
    }

    unsafe fn eligible_window(hwnd: HWND) -> bool {
        eligible_window_with_logging(hwnd, true)
    }

    /// 只读查询用的静默版本：不写候选诊断日志（`window_visibility` 每次按键都会问一次，
    /// 否则会把候选日志翻倍）。
    unsafe fn eligible_window_without_logging(hwnd: HWND) -> bool {
        eligible_window_with_logging(hwnd, false)
    }

    unsafe fn eligible_window_with_logging(hwnd: HWND, log: bool) -> bool {
        let owned = GetWindow(hwnd, GW_OWNER).unwrap_or(HWND::default()).0 != std::ptr::null_mut();
        let tool = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32) & (WS_EX_TOOLWINDOW.0 as u32) != 0;
        if tool {
            if log {
                crate::ble::gatt_note(
                    "app_launcher action=window_candidate terminal_result=rejected reason=tool_window"
                        .to_owned(),
                );
            }
            return false;
        }
        let class_name = window_class_name(hwnd);
        let class_len = class_name.len();
        let mut rect = RECT::default();
        let has_rect = GetWindowRect(hwnd, &mut rect).is_ok();
        let layout = layout_size(hwnd);
        let has_rect = has_rect && layout.is_some();
        let (width, height) = layout.unwrap_or((rect.right - rect.left, rect.bottom - rect.top));
        let mut cloaked = 0i32;
        let cloak_result = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let reason = if class_len == 0 {
            Some("class_unavailable")
        } else if !has_rect {
            Some("rect_unavailable")
        } else if cloak_result.is_err() {
            Some("cloak_unavailable")
        } else {
            window_rejection_reason(
                &class_name,
                width,
                height,
                owned,
                cloaked != 0,
                GetWindowTextLengthW(hwnd) > 0,
            )
        };
        if log {
            crate::ble::gatt_note(format!(
                "app_launcher action=window_candidate terminal_result={} reason={} class={} visible={} minimized={} size_class={}",
                if reason.is_none() { "accepted" } else { "rejected" },
                reason.unwrap_or("main_candidate"),
                class_name,
                IsWindowVisible(hwnd).as_bool(),
                IsIconic(hwnd).as_bool(),
                if !has_rect { "unknown" } else if width < 120 || height < 80 { "small" } else { "normal" },
            ));
        }
        reason.is_none()
    }

    pub(super) unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let context = &mut *(lparam.0 as *mut EnumContext);
        if context.activation.is_some() {
            return BOOL::from(true);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !context.pids.contains(&pid) {
            return BOOL::from(true);
        }
        if !eligible_window(hwnd) {
            return BOOL::from(true);
        }
        if IsWindowVisible(hwnd).as_bool() {
            // 最小化窗口优先：按键的意图通常是把它还原出来，而它的 GetWindowRect 是
            // 退化值，不能按"第一个可见窗口"挑选（2026-10-03 用户实测：微信最小化后
            // 按键，主窗口被排除、只剩登录小窗口被激活）。因此不提前停止枚举。
            if IsIconic(hwnd).as_bool() {
                record_minimized_candidate(&mut context.minimized_candidates, hwnd);
            } else {
                record_minimized_candidate(&mut context.visible_candidates, hwnd);
            }
            return BOOL::from(true);
        }
        // 隐藏（如收进托盘）的窗口：记录为候选，枚举结束后再逐个激活。
        record_hidden_candidate(&mut context.hidden_candidates, hwnd);
        BOOL::from(true)
    }

    pub(super) unsafe extern "system" fn enum_app_identity_windows_proc(
        hwnd: HWND,
        lparam: LPARAM,
    ) -> BOOL {
        let context = &mut *(lparam.0 as *mut AppIdentityEnumContext);
        if context.activation.is_some() {
            return BOOL::from(true);
        }
        if !window_app_user_model_id(hwnd)
            .is_some_and(|value| value.eq_ignore_ascii_case(context.app_user_model_id))
            || !eligible_window(hwnd)
        {
            return BOOL::from(true);
        }
        if IsWindowVisible(hwnd).as_bool() {
            // 同 pid 路径：最小化窗口优先，且不提前停止枚举。
            if IsIconic(hwnd).as_bool() {
                record_minimized_candidate(&mut context.minimized_candidates, hwnd);
            } else {
                record_minimized_candidate(&mut context.visible_candidates, hwnd);
            }
            return BOOL::from(true);
        }
        record_hidden_candidate(&mut context.hidden_candidates, hwnd);
        BOOL::from(true)
    }

    pub(super) unsafe fn window_app_user_model_id(hwnd: HWND) -> Option<String> {
        use windows::Win32::Foundation::PROPERTYKEY;
        use windows::Win32::System::Com::StructuredStorage::{
            PropVariantClear, PropVariantToString,
        };
        use windows::Win32::UI::Shell::PropertiesSystem::{
            IPropertyStore, SHGetPropertyStoreForWindow,
        };

        const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
            fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
            pid: 5,
        };
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let mut value = store.GetValue(&PKEY_APP_USER_MODEL_ID).ok()?;
        let mut buffer = [0u16; 4096];
        let converted = PropVariantToString(&value, &mut buffer).is_ok();
        let _ = PropVariantClear(&mut value);
        if !converted {
            return None;
        }
        let used = buffer.iter().position(|item| *item == 0)?;
        String::from_utf16(&buffer[..used]).ok()
    }

    /// 清掉窗口的 `WS_EX_TOPMOST`。返回本次是否真的清掉了（本来就非置顶返回 false）。
    ///
    /// 为什么必须直接改 Win32 样式：tao 的 `set_always_on_top(false)` 只在它自己的
    /// `ALWAYS_ON_TOP` flag 为真时才下发 `SetWindowPos(HWND_NOTOPMOST)`；外部工具
    /// （或历史状态）设的置顶位不在那个 flag 里，diff 为空 → 调用整个跳过。
    /// 这里先读样式确认，再清，再读回确认，三段都可失败可观测。
    pub(super) unsafe fn drop_topmost(hwnd: HWND) -> bool {
        let before = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if before & WS_EX_TOPMOST.0 == 0 {
            return false;
        }
        let submitted = SetWindowPos(
            hwnd,
            Some(HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .is_ok();
        let remained = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        if !submitted || remained {
            // 置顶位还在：目标依然会被自己挡住，不能当成功静默吞掉。
            crate::ble::gatt_note(format!(
                "app_launcher action=drop_self_topmost terminal_result=failed submitted={submitted} remained={remained}"
            ));
            return false;
        }
        true
    }

    /// 显示（若隐藏）/还原（若最小化）目标窗口并强制置前。
    /// 绕过 Windows 前台锁定（foreground lock）：菜单键的"打开应用"事件来自后台
    /// 进程的引擎线程，直接 `SetForegroundWindow` 会静默失败（仅任务栏闪烁、不置前）。
    /// 用 `AttachThreadInput` 把本线程输入挂到当前前台线程，使置前调用被视为前台线程
    /// 发起而获准。不使用 TOPMOST 置顶：短暂的 topmost 状态会污染窗口常驻 Z 序，
    /// 且与 `window.hide()`（关到托盘）交互时会造成窗口无法正常隐藏；仅依赖
    /// attach + SetForegroundWindow（与仓库 voice_dormancy_probe 已验证的前台切换同款）。
    pub(super) unsafe fn show_and_force_foreground(
        hwnd: HWND,
    ) -> super::ForegroundActivationOutcome {
        let mut target_pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut target_pid));
        let self_window = target_pid == GetCurrentProcessId();
        let visible_before = IsWindowVisible(hwnd).as_bool();
        // 恢复可见性走 Win32（同步生效，确保紧随其后的抢前台有效）。
        // 对**本进程**窗口，这会让 tao 的 `WindowFlags::VISIBLE` 缓存与真实状态
        // 脱节，因此调用方（`activate_or_launch` 的 sayall 分支）必须随后调用
        // `SELF_SHOW_SYNC` 把缓存同步回来，否则 `window.hide()`（点 X 关到托盘）
        // 会被判为"无差异"而跳过（2026-09-16 真机实测）。
        let took_show_path = !visible_before;
        if took_show_path {
            let _ = ShowWindow(hwnd, SW_SHOW);
        } else if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let mut outcome = super::drive_foreground_activation(|use_alt_unlock| {
            foreground_attempt(hwnd, use_alt_unlock)
        });
        // 前台切换可能异步完成：读回失败时先有界复核，避免误判失败后去显示下一个候选。
        let verified_by_recheck = !outcome.activated
            && super::readback_with_recheck(
                || foreground_matches_window(GetForegroundWindow().0 as isize, hwnd.0 as isize),
                || std::thread::sleep(FOREGROUND_RECHECK_WAIT),
                FOREGROUND_RECHECKS,
            );
        if verified_by_recheck {
            outcome.activated = true;
        }
        let mut hotkey_assist = false;
        if !outcome.activated && super::activate_window_via_hotkey(hwnd.0 as isize) {
            outcome.activated = true;
            hotkey_assist = true;
        }
        crate::ble::gatt_note(format!(
            "app_launcher action=show_and_force_foreground terminal_result={} target_result={} class={} self_window={self_window} target_topmost={} visible_before={visible_before} took_show_path={took_show_path} attempt_count={} alt_unlock_submitted={} set_foreground_ok={} verified_by_recheck={verified_by_recheck} hotkey_assist={hotkey_assist}",
            if outcome.activated { "passed" } else { "failed" },
            if outcome.activated { "foreground_observed" } else { "foreground_denied" },
            window_class_name(hwnd),
            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0,
            outcome.attempt_count,
            outcome.alt_unlock_submitted,
            outcome.last_set_foreground_ok,
        ));
        outcome
    }

    /// 按优先级激活：最小化候选（还原并置前）→ 可见候选 → 隐藏候选逐个回退。
    /// 全部失败返回 None（调用方按"被拒绝"处理，不会再启实例）。
    pub(super) unsafe fn activate_visible_or_hidden(
        minimized: &[HWND],
        visible: &[HWND],
        hidden: &[HWND],
    ) -> Option<super::ForegroundActivationOutcome> {
        for hwnd in minimized.iter().chain(visible.iter()) {
            let outcome = show_and_force_foreground(*hwnd);
            crate::ble::gatt_note(format!(
                "app_launcher action=visible_candidate_attempt class={} minimized={} terminal_result={}",
                window_class_name(*hwnd),
                minimized.contains(hwnd),
                if outcome.activated { "passed" } else { "failed" },
            ));
            if outcome.activated {
                return Some(outcome);
            }
        }
        activate_hidden_candidates(hidden)
    }

    /// 按枚举顺序逐个尝试隐藏候选：显示（若隐藏）并置前 → 读回复核。某个候选没有
    /// 拿到前台时，若本次是它被我们显示出来的，先恢复隐藏再试下一个，避免把无内容
    /// 的空白窗口留在屏幕上。全部失败返回 None（调用方按"被拒绝"处理，不会再启实例）。
    pub(super) unsafe fn activate_hidden_candidates(
        candidates: &[HWND],
    ) -> Option<super::ForegroundActivationOutcome> {
        for (index, hwnd) in candidates.iter().take(HIDDEN_CANDIDATE_LIMIT).enumerate() {
            let visible_before = IsWindowVisible(*hwnd).as_bool();
            let outcome = show_and_force_foreground(*hwnd);
            let restored =
                if !outcome.activated && !visible_before && IsWindowVisible(*hwnd).as_bool() {
                    let _ = ShowWindow(*hwnd, SW_HIDE);
                    !IsWindowVisible(*hwnd).as_bool()
                } else {
                    false
                };
            crate::ble::gatt_note(format!(
                "app_launcher action=hidden_candidate_attempt attempt={} class={} terminal_result={} reason={} restored_hidden={restored}",
                index + 1,
                window_class_name(*hwnd),
                if outcome.activated { "passed" } else { "failed" },
                if outcome.activated { "foreground_observed" } else { "foreground_not_observed" },
            ));
            if outcome.activated {
                return Some(outcome);
            }
        }
        None
    }

    unsafe fn foreground_attempt(hwnd: HWND, use_alt_unlock: bool) -> super::ForegroundAttempt {
        let foreground = GetForegroundWindow();
        let foreground_thread = GetWindowThreadProcessId(foreground, None);
        let current_thread = GetCurrentThreadId();
        let attached = foreground_thread != 0 && foreground_thread != current_thread;
        let attach_ok =
            !attached || AttachThreadInput(foreground_thread, current_thread, true).as_bool();

        let (set_foreground_ok, alt_unlock) = if use_alt_unlock {
            with_alt_foreground_unlock(|| SetForegroundWindow(hwnd).as_bool())
        } else {
            (
                SetForegroundWindow(hwnd).as_bool(),
                AltUnlockResult {
                    pair_submitted: false,
                    physical_alt_held: false,
                },
            )
        };

        if attached && attach_ok {
            let _ = AttachThreadInput(foreground_thread, current_thread, false);
        }

        // SetForegroundWindow 的 BOOL 不是产品成功判据；读回选定的前台 HWND。
        let target_is_foreground =
            foreground_matches_window(GetForegroundWindow().0 as isize, hwnd.0 as isize);
        crate::ble::gatt_note(format!(
            "app_launcher action=foreground_attempt use_alt_unlock={use_alt_unlock} physical_alt_held={} attach_requested={attached} attach_ok={attach_ok} alt_unlock_submitted={} set_foreground_ok={set_foreground_ok} target_is_foreground={target_is_foreground}",
            alt_unlock.physical_alt_held,
            alt_unlock.pair_submitted,
        ));
        super::ForegroundAttempt {
            set_foreground_ok,
            target_is_foreground,
            alt_unlock_submitted: alt_unlock.pair_submitted,
        }
    }

    /// 前台解锁 Alt 保险计划（纯函数，单测覆盖）：只有物理 Alt 未按住、
    /// 这次按下由我们注入时才需要保险（不得放掉用户自己的按住态）。
    pub(super) fn foreground_unlock_insurance_needed(physical_alt_held: bool) -> bool {
        !physical_alt_held
    }

    /// Windows 在用户按 Alt 后会解除 foreground lock。这里仅在普通前置失败后
    /// 或即将经 Shell 启动/激活目标时，成对提交 Alt DOWN/UP 包住操作；物理 Alt
    /// 已按住时严格跳过，避免把用户自己的按住态提前释放。
    ///
    /// 与映射和弦共用解粘保险：注入前采集按下基线，注入后异步校验，UP 没有
    /// 落到系统键态时补发并记录（2026-12-14 现场：解锁用的 Alt 对同样可能粘住）。
    pub(crate) fn with_alt_foreground_unlock<T>(
        operation: impl FnOnce() -> T,
    ) -> (T, AltUnlockResult) {
        unsafe {
            let physical_alt_held = GetAsyncKeyState(VK_MENU.0 as i32) < 0;
            if foreground_unlock_insurance_needed(physical_alt_held) {
                // 管理员窗口前台：SendInput 的解锁 Alt 对会被 UIPI 丢弃，
                // 改由 SYSTEM 服务虚拟键盘按住/释放 LeftAlt 完成同一解锁语义。
                let target =
                    crate::input_target::probe_captured(crate::input_target::capture_target());
                let gate_alive = crate::key_gate::is_gate_thread_alive();
                if crate::service_inject::should_escalate(target.integrity, gate_alive) {
                    let alt = crate::send_input::KeyChord {
                        keys: vec![crate::send_input::KeyCode::LeftAlt],
                    };
                    match crate::service_inject::hold_chord(&alt) {
                        Ok(hold) => {
                            let value = operation();
                            let released = hold.release().is_ok();
                            crate::ble::gatt_note(format!(
                                "app_launcher foreground_unlock path=service_hold released={released} integrity={}",
                                target.integrity
                            ));
                            return (
                                value,
                                AltUnlockResult {
                                    pair_submitted: released,
                                    physical_alt_held,
                                },
                            );
                        }
                        Err(reason) => crate::ble::gatt_note(format!(
                            "app_launcher foreground_unlock path=service_err reason={reason} integrity={} fallback=send_input",
                            target.integrity
                        )),
                    }
                }
            }
            let insurance = if foreground_unlock_insurance_needed(physical_alt_held) {
                Some(crate::modifier_insurance::begin_injection_and_capture(
                    &crate::send_input::KeyChord {
                        keys: vec![crate::send_input::KeyCode::Alt],
                    },
                ))
            } else {
                None
            };
            let alt_down_submitted = insurance.is_some() && submit_alt_edge(false);
            let value = operation();
            let alt_up_submitted = if alt_down_submitted {
                let submitted = submit_alt_edge(true);
                if !submitted {
                    // SendInput 部分失败时再补一次释放，不能把 Alt 留在按下态。
                    let _ = submit_alt_edge(true);
                }
                submitted
            } else {
                false
            };
            if let (true, Some((epoch, baseline))) = (alt_down_submitted, insurance) {
                crate::modifier_insurance::insure_released_async(
                    baseline,
                    epoch,
                    "foreground_unlock",
                );
            }
            (
                value,
                AltUnlockResult {
                    pair_submitted: alt_down_submitted && alt_up_submitted,
                    physical_alt_held,
                },
            )
        }
    }

    pub(super) fn foreground_matches_window(foreground: isize, target: isize) -> bool {
        foreground != 0 && foreground == target
    }

    /// 该窗口当前是否持有前台（点按前的前置条件校验）。
    pub(super) fn window_is_foreground(hwnd_raw: isize) -> bool {
        let foreground = unsafe { GetForegroundWindow() };
        foreground_matches_window(foreground.0 as isize, hwnd_raw)
    }

    /// 物理像素口径下的窗口矩形 `(x, y, width, height)`；最小化/退化矩形返回 `None`。
    pub(super) fn window_rect_physical(hwnd_raw: isize) -> Option<(f64, f64, f64, f64)> {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        with_physical_dpi(|| unsafe {
            let mut rect = RECT::default();
            GetWindowRect(hwnd, &mut rect).ok()?;
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            if width <= 0 || height <= 0 {
                return None;
            }
            Some((
                f64::from(rect.left),
                f64::from(rect.top),
                f64::from(width),
                f64::from(height),
            ))
        })
    }

    /// 物理像素口径下的当前光标位置。
    pub(super) fn cursor_position_physical() -> Option<(f64, f64)> {
        with_physical_dpi(|| unsafe {
            let mut point = POINT::default();
            GetPhysicalCursorPos(&mut point).ok()?;
            Some((f64::from(point.x), f64::from(point.y)))
        })
    }

    /// 在线程上临时建立 Per-Monitor V2 上下文，保证读到的坐标是物理像素
    /// （与 `send_input_windows` 的鼠标操作同一口径）。
    pub(super) fn with_physical_dpi<T>(operation: impl FnOnce() -> T) -> T {
        let previous = unsafe { GetThreadDpiAwarenessContext() };
        if previous.0.is_null() {
            return operation();
        }
        let switched =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if switched.0.is_null() {
            return operation();
        }
        struct DpiGuard(DPI_AWARENESS_CONTEXT);
        impl Drop for DpiGuard {
            fn drop(&mut self) {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
        let _guard = DpiGuard(previous);
        operation()
    }

    unsafe fn submit_alt_edge(key_up: bool) -> bool {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(VK_MENU.0),
                    wScan: 0,
                    dwFlags: if key_up {
                        KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0)
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        SendInput(&[input], std::mem::size_of::<INPUT>() as i32) == 1
    }
}

/// 目标应用当前可见主窗口的物理矩形 `(x, y, width, height)`。
///
/// 供「记录点击位置」与「按记录位置聚焦」共用：两者必须用同一口径的窗口矩形，
/// 否则比例换算会引入系统性偏移。
#[cfg(windows)]
pub(crate) fn target_window_rect(target: &str) -> Option<(f64, f64, f64, f64)> {
    let visibility = target_window_visibility(target)?;
    let hwnd = visibility.largest_visible?;
    win_impl::window_rect_physical(hwnd)
}

/// 「记录点击位置」：物理光标必须落在目标应用的可见窗口内。
///
/// 面向完全不暴露无障碍接口的应用（2026-10-15 实测：微信 4.x 对
/// `OBJID_CLIENT` / `UiaRootObjectId` 都返回 0，UIA 树里没有任何可聚焦元素）。
/// 学习只读取光标位置与窗口矩形，不读任何内容。
#[cfg(windows)]
pub fn learn_focus_point(target: &str) -> Result<crate::focus::RecordedPoint, String> {
    let started = std::time::Instant::now();
    let cursor = win_impl::cursor_position_physical();
    let rect = target_window_rect(target);
    let outcome = crate::focus::RecordedPoint::from_cursor(cursor, rect).ok_or_else(|| {
        if cursor.is_none() {
            "cursor_unavailable"
        } else if rect.is_none() {
            "target_window_missing"
        } else {
            "cursor_outside_target"
        }
        .to_owned()
    })?;
    crate::ble::gatt_note(format!(
        "app_launcher action=learn_focus_point phase=completed terminal_result=passed window={}x{} elapsed_ms={}",
        outcome.window_width,
        outcome.window_height,
        started.elapsed().as_millis()
    ));
    Ok(outcome)
}

#[cfg(not(windows))]
pub fn learn_focus_point(_target: &str) -> Result<crate::focus::RecordedPoint, String> {
    Err("unsupported".to_owned())
}

/// 只激活目标**已经可见**的窗口；不启动、不显示隐藏窗口。
///
/// 冷启动前台补偿必须用这个入口：用户可能已经把刚打开的窗口关掉，此时再走
/// `activate_or_launch` 会重新启动应用，表现为“关掉后又自己打开”
/// （2026-11-12 飞书现场）。没有可见窗口时返回 false，调用方按超时处理即可。
#[cfg(windows)]
pub(crate) fn activate_existing_window(target: &str) -> bool {
    let Some(hwnd) =
        target_window_visibility(target).and_then(|visibility| visibility.largest_visible)
    else {
        return false;
    };
    activate_known_window_with_retry(hwnd)
}

#[cfg(not(windows))]
pub(crate) fn activate_existing_window(_target: &str) -> bool {
    false
}

/// 目标应用的可见窗口当前是否处于前台（只读，不等待、不记日志）。
#[cfg(windows)]
pub(crate) fn target_is_foreground(target: &str) -> bool {
    target_window_visibility(target).is_some_and(|visibility| visibility.foreground_visible)
}

#[cfg(not(windows))]
pub(crate) fn target_is_foreground(_target: &str) -> bool {
    false
}

/// 前台确认循环（纯逻辑，便于单测）：已在前台立即返回；否则激活已存在窗口并在
/// 预算内按 80ms 步长复查。绝不重新启动应用。
pub(crate) fn await_target_foreground(
    target: &str,
    deadline: std::time::Instant,
    mut now: impl FnMut() -> std::time::Instant,
    mut is_foreground: impl FnMut(&str) -> bool,
    mut activate: impl FnMut(&str),
    mut sleep: impl FnMut(std::time::Duration),
) -> bool {
    let mut attempted = false;
    loop {
        if is_foreground(target) {
            return true;
        }
        if attempted && now() >= deadline {
            return false;
        }
        activate(target);
        attempted = true;
        if is_foreground(target) {
            return true;
        }
        if now() >= deadline {
            return false;
        }
        let remaining = deadline.saturating_duration_since(now());
        sleep(remaining.min(std::time::Duration::from_millis(80)));
    }
}

/// 有界确认目标处于前台：已在前台立即返回 true；否则激活已存在的可见窗口并在
/// 预算内复查（只激活、不重启应用）。
#[cfg(windows)]
pub(crate) fn confirm_target_foreground(target: &str, budget: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + budget;
    await_target_foreground(
        target,
        deadline,
        std::time::Instant::now,
        target_is_foreground,
        |target| {
            let _ = activate_existing_window(target);
        },
        std::thread::sleep,
    )
}

#[cfg(not(windows))]
pub(crate) fn confirm_target_foreground(_target: &str, _budget: std::time::Duration) -> bool {
    false
}

/// 等待目标应用成为前台窗口（有界）。
///
/// 聚焦服务按「当前前台进程」执行；`activate_or_launch` 的激活是异步完成的，
/// 提交聚焦请求前若不等一下，前几次尝试会打在旧前台应用上，重试预算被白白耗尽
/// （2026-10-19 现场：嵌套组合动作里 `attempts=3 reason=timeout`，单独执行却成功）。
#[cfg(windows)]
pub(crate) fn wait_for_target_foreground(target: &str, timeout: std::time::Duration) -> bool {
    let started = std::time::Instant::now();
    let deadline = started + timeout;
    let mut observed = false;
    loop {
        if target_is_foreground(target) {
            observed = true;
            break;
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    crate::ble::gatt_note(format!(
        "focus_wait_foreground phase=completed terminal_result={} elapsed_ms={}",
        if observed { "passed" } else { "timeout" },
        started.elapsed().as_millis()
    ));
    observed
}

#[cfg(not(windows))]
pub(crate) fn wait_for_target_foreground(_target: &str, _timeout: std::time::Duration) -> bool {
    false
}

/// 按记录的相对坐标聚焦：等到目标窗口出现且在前面，再换算绝对坐标。
///
/// 目标窗口的当前尺寸必须与记录时相差不超过 25%，否则拒绝点击（布局变化后位置
/// 不再可信，宁可失败也不要点错地方）。失败原因为稳定 token：
/// `target_window_missing` / `not_foreground` / `window_size_changed`。
#[cfg(windows)]
pub fn recorded_point_absolute(
    target: &str,
    point: &crate::focus::RecordedPoint,
) -> Result<(i32, i32), String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    loop {
        let hwnd = target_window_visibility(target).and_then(|visit| visit.largest_visible);
        match hwnd {
            None => {
                if std::time::Instant::now() >= deadline {
                    return Err("target_window_missing".to_owned());
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            Some(raw) => {
                if !win_impl::window_is_foreground(raw) {
                    if std::time::Instant::now() >= deadline {
                        return Err("not_foreground".to_owned());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    continue;
                }
                let rect = win_impl::window_rect_physical(raw)
                    .ok_or_else(|| "target_window_missing".to_owned())?;
                return point
                    .absolute_in(rect)
                    .ok_or_else(|| "window_size_changed".to_owned());
            }
        }
    }
}

/// `launch_app` 之后的等待：目标窗口出现（用于「按记录位置点击」前拿到真实矩形）。
#[cfg(windows)]
pub(crate) fn win_impl_window_rect(hwnd: isize) -> Option<(f64, f64, f64, f64)> {
    win_impl::window_rect_physical(hwnd)
}

#[cfg(windows)]
use win_impl::{
    enum_app_identity_windows_proc, enum_windows_proc, show_and_force_foreground,
    AppIdentityEnumContext, EnumContext,
};

#[cfg(windows)]
pub(crate) use win_impl::with_alt_foreground_unlock;

/// 启动新实例（短命线程内 COM 初始化后 ShellExecuteW，避免引擎线程套间约束）。
#[cfg(windows)]
fn launch_new(exe_names: &[&str]) -> Result<(), String> {
    let exes: Vec<String> = exe_names.iter().map(|exe| (*exe).to_owned()).collect();
    let handle = std::thread::Builder::new()
        .name("sayall-app-launch".to_owned())
        .spawn(move || {
            use windows::core::PCWSTR;
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            // ShellExecuteW 依赖 OLE 初始化：短命线程内初始化并配对释放。
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                );
            }
            let mut last_error = String::new();
            for exe in &exes {
                let wide: Vec<u16> = exe.encode_utf16().chain(Some(0)).collect();
                let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
                let (result, unlock) = with_alt_foreground_unlock(|| unsafe {
                    ShellExecuteW(
                        None,
                        PCWSTR(verb.as_ptr()),
                        PCWSTR(wide.as_ptr()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    )
                });
                crate::ble::gatt_note(format!(
                    "app_launcher action=launch_new phase=foreground_handoff alt_unlock_submitted={} physical_alt_held={}",
                    unlock.pair_submitted, unlock.physical_alt_held
                ));
                // 返回值 > 32 表示成功（ShellExecuteW 旧式约定）。
                if result.0 as usize > 32 {
                    unsafe {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                    return Ok(());
                }
                // 只记返回码（≤32 的 SE_ERR_*），不落文件名以外的东西。
                crate::ble::gatt_note(format!(
                    "app_launcher action=launch_new phase=shell_execute terminal_result=failed code={}",
                    result.0 as usize
                ));
                last_error = format!("ShellExecuteW 返回 {result:?}");
            }
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
            Err(last_error)
        })
        .map_err(|error| format!("启动线程失败：{error}"))?;
    handle
        .join()
        .unwrap_or_else(|_| Err("启动线程异常退出".to_owned()))
}

#[cfg(not(windows))]
fn launch_path(_path: &str) -> Result<(), String> {
    Err("打开应用仅在 Windows 上可用".to_owned())
}

/// 按完整路径启动（短命 COM 线程内 ShellExecuteW，支持 .exe/.lnk）。
#[cfg(windows)]
pub(crate) fn launch_path(path: &str) -> Result<(), String> {
    launch_explicit(path, None, None, true)
}

/// 按完整路径启动（可带参数与工作目录；短命 COM 线程内 ShellExecuteW）。
/// 启动后短暂保活线程：覆盖 shell 异步派生链路（.lnk 场景），避免
/// 线程退出中止挂起的启动（2026-09-06 实证）。
#[cfg(windows)]
fn launch_explicit(
    target: &str,
    arguments: Option<&str>,
    working_dir: Option<&str>,
    foreground_unlock: bool,
) -> Result<(), String> {
    let target = target.to_owned();
    let arguments = arguments.map(str::to_owned);
    let working_dir = working_dir.map(str::to_owned);
    let handle = std::thread::Builder::new()
        .name("sayall-app-launch-path".to_owned())
        .spawn(move || {
            use windows::core::PCWSTR;
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                );
            }
            let to_wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
            let wide = to_wide(&target);
            let verb = to_wide("open");
            let args = arguments.as_deref().map(to_wide);
            let dir = working_dir.as_deref().map(to_wide);
            let args_ptr = args
                .as_ref()
                .map(|v| PCWSTR(v.as_ptr()))
                .unwrap_or(PCWSTR::null());
            let dir_ptr = dir
                .as_ref()
                .map(|v| PCWSTR(v.as_ptr()))
                .unwrap_or(PCWSTR::null());
            // 只有"激活/启动应用"路径需要解除 foreground lock。打开目录等无前台
            // 诉求的路径必须跳过 Alt 注入：Alt 按住期间调用 shell 会干扰 explorer，
            // ShellExecuteW 可能长时间不返回（2026-09-26 CI 实测卡死）。
            let (result, unlock) = if foreground_unlock {
                let (value, unlock) = with_alt_foreground_unlock(|| unsafe {
                    ShellExecuteW(
                        None,
                        PCWSTR(verb.as_ptr()),
                        PCWSTR(wide.as_ptr()),
                        args_ptr,
                        dir_ptr,
                        SW_SHOWNORMAL,
                    )
                });
                (value, Some(unlock))
            } else {
                (
                    unsafe {
                        ShellExecuteW(
                            None,
                            PCWSTR(verb.as_ptr()),
                            PCWSTR(wide.as_ptr()),
                            args_ptr,
                            dir_ptr,
                            SW_SHOWNORMAL,
                        )
                    },
                    None,
                )
            };
            let (alt_unlock_submitted, physical_alt_held) = match unlock {
                Some(unlock) => (unlock.pair_submitted, unlock.physical_alt_held),
                None => (false, false),
            };
            crate::ble::gatt_note(format!(
                "app_launcher action=launch_explicit phase=foreground_handoff foreground_unlock={foreground_unlock} alt_unlock_submitted={alt_unlock_submitted} physical_alt_held={physical_alt_held}"
            ));
            // 保活：给 shell 的异步派生留出完成窗口。
            std::thread::sleep(std::time::Duration::from_millis(80));
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
            if result.0 as usize > 32 {
                Ok(())
            } else {
                Err(format!("ShellExecuteW 返回 {result:?}"))
            }
        })
        .map_err(|error| format!("启动线程失败：{error}"))?;
    handle
        .join()
        .unwrap_or_else(|_| Err("启动线程异常退出".to_owned()))
}

/// 在系统文件资源管理器里打开目录（"打开日志目录"入口）。
///
/// 复用 `launch_explicit` 的 ShellExecuteW 链路而不是另起 `explorer.exe` 子进程：
/// 目录的 "open" 动词本来就由 shell 处理，两者等价，但复用能继承已验证的
/// COM 套间初始化与 80ms 保活（2026-09-06 实证：线程过早退出会中止挂起的启动）。
///
/// 目录不存在时不在这里创建——资源管理器会弹出系统"找不到"对话框，那是误导性的
/// 用户可见错误。调用方应先确保目录存在（见 src-tauri 的 `open_log_directory`）。
#[cfg(windows)]
pub fn open_directory(path: &std::path::Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err("目录不存在".to_owned());
    }
    launch_explicit(&path.to_string_lossy(), None, None, false)
}

#[cfg(not(windows))]
pub fn open_directory(_path: &std::path::Path) -> Result<(), String> {
    Err("打开目录仅在 Windows 上可用".to_owned())
}

/// 打开固定的 Windows 设置页（`ms-settings:` URI）。
///
/// 只接受 `ms-settings:` 前缀：URI 一律来自本仓库代码里的固定映射（向导的
/// 「打开蓝牙设置」入口），不做成"打开任意 URI"的通用能力——与
/// `open_directory` 同款最小权限考虑（WebView 不能借此打开任意目标）。
/// 复用 `launch_explicit` 已验证的 COM 套间初始化与 80ms 保活链路；
/// 不解除 foreground lock（设置页场景与"打开目录"同类，2026-09-26 教训：
/// Alt 按住期间解锁会干扰 explorer）。
#[cfg(windows)]
pub fn open_uri(uri: &str) -> Result<(), String> {
    if !uri.starts_with("ms-settings:") {
        return Err("只支持打开系统设置页".to_owned());
    }
    launch_explicit(uri, None, None, false)
}

#[cfg(not(windows))]
pub fn open_uri(_uri: &str) -> Result<(), String> {
    Err("打开系统设置仅在 Windows 上可用".to_owned())
}

/// 组合动作「打开网址」：只接受 `sayall_core` 校验过的 http/https 完整网址
/// （保存与运行前各挡一次；本地文件、自定义 Scheme、账号密码、控制字符一律拒绝），
/// 交给系统默认浏览器。复用 `launch_explicit` 已验证的 COM 套间初始化与保活链路。
///
/// 隐私：网址内容不进日志（调用方只记录 action 名与结果）。
#[cfg(windows)]
pub fn open_web_url(url: &str) -> Result<(), String> {
    sayall_core::validate_http_url(url).map_err(|_| "只能打开 http 或 https 网址".to_owned())?;
    launch_explicit(url, None, None, false)
}

#[cfg(not(windows))]
pub fn open_web_url(_url: &str) -> Result<(), String> {
    Err("打开网址仅在 Windows 上可用".to_owned())
}

/// 组合动作「等待应用」的就绪判据（只读枚举：不显示、不置前、不写任何窗口状态）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApplicationReadiness {
    /// 进程/窗口存在（含最小化与收在托盘）。
    pub running: bool,
    /// 目标**进程**存在（Toolhelp 快照按映像名/路径匹配）。
    ///
    /// UWP / 打包应用（计算器、设置等）没有归属自己的可见窗口——窗口属于
    /// `ApplicationFrameHost.exe`，按 pid 匹配窗口永远看不到它们；这一路是唯一
    /// 能确认「应用确实起来了」的判据（2026-10-15 现场：打开计算器等满 8 秒
    /// 被判失败，实际已打开）。
    pub running_process: bool,
    /// 存在可见窗口。
    pub visible_window: bool,
    /// 判据是否可用：目标无法解析（未知 id/路径）时为 false，
    /// 等待步骤按"不可判定"处理而不是谎报就绪。
    pub known: bool,
}

/// 解析目标并按既有窗口枚举口径读取就绪状态。
#[cfg(windows)]
pub fn application_readiness(target: &str) -> ApplicationReadiness {
    let unknown = ApplicationReadiness {
        running: false,
        running_process: false,
        visible_window: false,
        known: false,
    };
    let (visibility, running_process) = if crate::registered_apps::is_registered_target(target) {
        match target.strip_prefix(crate::registered_apps::REGISTERED_PREFIX) {
            Some(aumid) => {
                // 与聚焦/记录位置同一口径：AUMID + shell 解析出的 exe 路径。
                // 只按 AUMID 查会漏掉 WorkBuddy 这类窗口没有 AUMID 的注册应用
                // （2026-10-19 现场：应用明明开着，却报"没有可见窗口"）。
                let visibility =
                    target_window_visibility(target).unwrap_or(WindowVisibility::EMPTY);
                let by_exe = crate::registered_apps::resolve_registered_executable_path(target)
                    .is_some_and(|path| !pids_for_executable_path(&path).is_empty());
                (
                    visibility,
                    !pids_for_app_user_model_id(aumid).is_empty() || by_exe,
                )
            }
            None => return unknown,
        }
    } else if let Some(app) = preset_app(target) {
        // 与激活路径同一份口径（AUMID 合并）：打包应用的窗口按映像名看不到。
        let visibility = target_window_visibility(target).unwrap_or(WindowVisibility::EMPTY);
        (visibility, !pids_for_exe_names(app.exe_names).is_empty())
    } else if is_custom_path_target(target) {
        let is_shortcut = target.to_ascii_lowercase().ends_with(".lnk");
        let resolved = if is_shortcut {
            resolve_lnk(target)
                .map(|shortcut| shortcut.exe_path)
                .unwrap_or_else(|| target.to_owned())
        } else {
            target.to_owned()
        };
        let by_path = window_visibility(WindowSelector::ExecutablePath(&resolved));
        // `.lnk` 常指向根目录启动器，真正窗口在 `app\` 子目录（飞书 2026-11-12
        // 现场）；就绪判据必须与激活路径共用同族口径，否则窗口明明可见却报
        // `visible_window=false`，后续聚焦/等待步骤会超时。
        let by_family = is_shortcut.then(|| {
            window_visibility(WindowSelector::InstallDirectoryFamily {
                resolved_path: &resolved,
                app_user_model_id: "",
            })
        });
        let visibility = by_family.map_or(by_path, |family| by_path.merge(family));
        let by_path_process = !pids_for_executable_path(&resolved).is_empty();
        let by_family_process = is_shortcut && {
            let (preferred, fallback) = pids_for_install_directory_family(&resolved, "");
            !preferred.is_empty() || !fallback.is_empty()
        };
        (visibility, by_path_process || by_family_process)
    } else {
        return unknown;
    };
    ApplicationReadiness {
        running: visibility.visible + visibility.hidden > 0,
        running_process,
        visible_window: visibility.visible > 0,
        known: true,
    }
}

#[cfg(not(windows))]
pub fn application_readiness(_target: &str) -> ApplicationReadiness {
    ApplicationReadiness {
        running: false,
        running_process: false,
        visible_window: false,
        known: false,
    }
}

#[cfg(test)]
mod application_readiness_tests {
    use super::*;

    /// 无法解析的目标必须报 `known=false`（等待步骤按不可判定处理），
    /// 而不是把"找不到窗口"当成"没就绪"。
    #[test]
    fn unknown_target_reports_unresolvable() {
        let readiness = application_readiness("not-a-known-app-id");
        assert!(!readiness.known);
    }

    /// 预设 id 可解析（是否运行取决于现场，至少判据可用）。
    #[cfg(windows)]
    #[test]
    fn preset_target_is_resolvable() {
        let readiness = application_readiness("notepad");
        assert!(readiness.known);
    }

    /// 打包应用 AUMID 表：登记项可用，未登记项不猜（2026-10-15 现场）。
    #[test]
    fn preset_aumid_table_is_explicit() {
        assert_eq!(
            preset_aumid("calc"),
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App")
        );
        assert_eq!(
            preset_aumid("chatgpt"),
            Some("OpenAI.Codex_2p2nqsd0c76g0!App")
        );
        assert_eq!(preset_aumid("notepad"), None);
        assert_eq!(preset_aumid("unknown-app"), None);
    }

    /// AUMID 口径的就绪判据可用：`shell:AppsFolder\…` 目标（注册应用路径）
    /// 走同一套 `window_visibility`，是本机实测"唯一能看见计算器窗口"的口径。
    #[cfg(windows)]
    #[test]
    fn aumid_selector_targets_are_resolvable() {
        let readiness = application_readiness(
            "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        );
        assert!(readiness.known);
    }

    /// 网址白名单在打开前再挡一次（defense in depth）。
    #[test]
    fn web_url_rejects_non_http_schemes() {
        assert!(open_web_url("file:///C:/Windows/System32/drivers/etc/hosts").is_err());
        assert!(open_web_url("javascript:alert(1)").is_err());
        assert!(open_web_url("https://user:pass@example.com").is_err());
    }
}

#[cfg(test)]
mod open_uri_tests {
    use super::*;

    #[test]
    fn open_uri_rejects_non_settings_targets_before_launching() {
        // 只允许 ms-settings: 前缀（调用方只会传本仓库代码里的固定映射）；
        // 其余目标在启动前就被拒绝，避免变成"打开任意 URI"的通用能力。
        assert!(open_uri("https://example.com").is_err());
        assert!(open_uri("file:///C:/Windows/System32").is_err());
        assert!(open_uri("").is_err());
    }
}

/// 回眸文件选择器过滤：通过公开 `IShellItemFilter` 隐藏受限应用（微信、WorkBuddy 等）。
#[cfg(windows)]
mod transcript_picker_filter {
    use windows::core::{implement, Ref, Result};
    use windows::Win32::Foundation::S_FALSE;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        IShellItem, IShellItemFilter, IShellItemFilter_Impl, SIGDN, SIGDN_FILESYSPATH,
        SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };

    #[implement(IShellItemFilter)]
    pub(super) struct TranscriptApplicationFilter;

    impl IShellItemFilter_Impl for TranscriptApplicationFilter_Impl {
        fn IncludeItem(&self, psi: Ref<IShellItem>) -> Result<()> {
            let Some(item) = psi.as_ref() else {
                return Ok(());
            };
            if item_is_excluded(item) {
                return Err(windows::core::Error::from_hresult(S_FALSE));
            }
            Ok(())
        }

        fn GetEnumFlagsForItem(&self, _psi: Ref<IShellItem>) -> Result<u32> {
            // 保留文件夹与非文件夹枚举，仅由 IncludeItem 过滤受限应用。
            Ok((windows::Win32::UI::Shell::SHCONTF_FOLDERS.0
                | windows::Win32::UI::Shell::SHCONTF_NONFOLDERS.0) as u32)
        }
    }

    pub(super) fn filter() -> IShellItemFilter {
        TranscriptApplicationFilter.into()
    }

    fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
        unsafe {
            let raw = item.GetDisplayName(kind).ok()?;
            let text = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as _));
            text
        }
    }

    fn item_is_excluded(item: &IShellItem) -> bool {
        let name = display_name(item, SIGDN_NORMALDISPLAY).unwrap_or_default();
        if let Some(path) = display_name(item, SIGDN_FILESYSPATH) {
            return crate::registered_apps::transcript_application_target_is_excluded(&name, &path);
        }
        let parsing = display_name(item, SIGDN_PARENTRELATIVEPARSING).unwrap_or_default();
        sayall_core::has_excluded_transcript_identifier([name.as_str(), parsing.as_str()])
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::core::PCWSTR;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        };
        use windows::Win32::UI::Shell::{
            FileOpenDialog, IFileOpenDialog, SHCreateItemFromParsingName,
        };

        fn shell_item(path: &str) -> IShellItem {
            let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
            unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).expect("shell item") }
        }

        #[test]
        fn filter_hides_restricted_shell_items_and_is_accepted_by_file_dialog() {
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let dir = std::env::temp_dir()
                .join(format!("sayall-transcript-filter-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let workbuddy = dir.join("WorkBuddy.exe");
            let notepad = dir.join("Notepad.exe");
            std::fs::write(&workbuddy, b"MZ").expect("workbuddy");
            std::fs::write(&notepad, b"MZ").expect("notepad");
            let work_item = shell_item(workbuddy.to_str().unwrap());
            assert!(item_is_excluded(&work_item));
            let note_item = shell_item(notepad.to_str().unwrap());
            assert!(!item_is_excluded(&note_item));
            let dialog: IFileOpenDialog =
                unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                    .expect("file dialog");
            let filter = filter();
            assert!(unsafe { dialog.SetFilter(&filter) }.is_ok());
            let filter_raw = windows::core::Interface::as_raw(&filter);
            let filter_vtbl = windows::core::Interface::vtable(&filter);
            let workbuddy_hr = unsafe {
                (filter_vtbl.IncludeItem)(filter_raw, windows::core::Interface::as_raw(&work_item))
            };
            assert_eq!(workbuddy_hr, windows::Win32::Foundation::S_FALSE);
            let notepad_hr = unsafe {
                (filter_vtbl.IncludeItem)(filter_raw, windows::core::Interface::as_raw(&note_item))
            };
            assert_eq!(notepad_hr, windows::Win32::Foundation::S_OK);
            drop(filter);
            drop(dialog);
            drop(work_item);
            drop(note_item);
            let _ = std::fs::remove_dir_all(&dir);
            if initialized {
                unsafe { CoUninitialize() };
            }
        }
    }
}

/// 原生文件选择器：选择自定义应用（.exe/.lnk）。
/// 在短命 STA COM 线程内运行 IFileOpenDialog，避免占用调用方套间。
#[cfg(windows)]
fn pick_custom_app_with_filter(transcript_filter: bool) -> Option<CustomAppPick> {
    let handle = std::thread::Builder::new()
        .name("sayall-pick-app".to_owned())
        .spawn(move || {
            use windows::core::PCWSTR;
            use windows::Win32::System::Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            };
            use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
            use windows::Win32::UI::Shell::{
                FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
                SIGDN_FILESYSPATH,
            };

            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if hr.is_err() {
                    return None;
                }
            }
            let result = (|| -> Option<CustomAppPick> {
                unsafe {
                    let dialog: IFileOpenDialog =
                        match CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) {
                            Ok(dialog) => dialog,
                            Err(_) => return None,
                        };
                    let title: Vec<u16> = "选择应用".encode_utf16().chain(Some(0)).collect();
                    let _ = dialog.SetTitle(PCWSTR(title.as_ptr()));
                    let filter_spec: Vec<u16> =
                        "*.exe;*.lnk".encode_utf16().chain(Some(0)).collect();
                    let filter_name: Vec<u16> = "应用程序 (.exe, .lnk)"
                        .encode_utf16()
                        .chain(Some(0))
                        .collect();
                    let filters = [COMDLG_FILTERSPEC {
                        pszName: PCWSTR(filter_name.as_ptr()),
                        pszSpec: PCWSTR(filter_spec.as_ptr()),
                    }];
                    let _ = dialog.SetFileTypes(&filters);
                    let options = dialog.GetOptions().ok()?;
                    let _ = dialog.SetOptions(options | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
                    let restricted_filter = if transcript_filter {
                        Some(transcript_picker_filter::filter())
                    } else {
                        None
                    };
                    if let Some(filter) = restricted_filter.as_ref() {
                        let _ = dialog.SetFilter(filter);
                    }
                    if dialog.Show(None).is_err() {
                        return None; // 用户取消
                    }
                    let item = dialog.GetResult().ok()?;
                    let path_pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                    let path = path_pwstr.to_string().ok()?;
                    CoTaskMemFree(Some(path_pwstr.0 as _));
                    let name = std::path::Path::new(&path)
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                    Some(CustomAppPick { name, path })
                }
            })();
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
            result
        })
        .ok()?;
    handle.join().ok().flatten()
}

#[cfg(windows)]
pub fn pick_custom_app() -> Option<CustomAppPick> {
    pick_custom_app_with_filter(false)
}

/// 回眸专用：在系统文件选择器里过滤受限应用（微信、WorkBuddy、QQ、腾讯系等）。
#[cfg(windows)]
pub fn pick_transcript_app() -> Option<CustomAppPick> {
    pick_custom_app_with_filter(true)
}

#[cfg(not(windows))]
pub fn pick_custom_app() -> Option<CustomAppPick> {
    None
}

#[cfg(not(windows))]
pub fn pick_transcript_app() -> Option<CustomAppPick> {
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 前台解锁的 Alt 保险只在"物理 Alt 未按住、按下由我们注入"时启用：
    /// 用户自己按住 Alt 时不得安排补发，否则会提前结束用户的按住。
    #[cfg(windows)]
    #[test]
    fn foreground_unlock_insurance_only_when_we_press_alt() {
        use super::win_impl::foreground_unlock_insurance_needed;

        assert!(foreground_unlock_insurance_needed(false));
        assert!(!foreground_unlock_insurance_needed(true));
    }

    #[cfg(windows)]
    #[test]
    fn window_candidate_rejects_auxiliary_windows_from_real_apps() {
        use super::win_impl::window_rejection_reason;

        assert_eq!(
            window_rejection_reason("crashpad_SessionEndWatcher", 136, 39, false, false, false),
            Some("auxiliary_class")
        );
        assert_eq!(
            window_rejection_reason("Base_PowerMessageWindow", 0, 0, false, false, false),
            Some("auxiliary_class")
        );
        assert_eq!(
            window_rejection_reason("Chrome_WidgetWin_0", 1920, 1019, false, false, false),
            Some("auxiliary_class")
        );
        assert_eq!(
            window_rejection_reason("Electron_NotifyIconHostWindow", 0, 0, false, false, false),
            Some("auxiliary_class")
        );
        assert_eq!(
            window_rejection_reason("Chrome_WidgetWin_1", 960, 720, false, false, true),
            None
        );
        assert_eq!(
            window_rejection_reason("Chrome_WidgetWin_1", 960, 720, false, false, false),
            Some("untitled_chromium_window")
        );
        assert_eq!(
            window_rejection_reason("Chrome_WidgetWin_1", 960, 720, true, false, true),
            Some("owned")
        );
        assert_eq!(
            window_rejection_reason("Chrome_WidgetWin_1", 960, 720, false, true, true),
            Some("cloaked")
        );
        assert_eq!(
            window_rejection_reason("UnknownWindow", 136, 39, false, false, false),
            Some("small_or_unlaid_out")
        );
    }

    /// 真机实测（2026-10-03）：微信在托盘隐藏时，`EnumWindows` 顺序里排在最前的
    /// 不是主窗口，而是托盘图标消息窗口 `Qt51514WxTrayIconMessageWindowClass`
    /// （1920×1025、无 owner、非工具窗口、无内容）。它必须被判为辅助窗口，否则
    /// 会被当作"已运行应用的主窗口"显示出来，得到一个盖住整屏、点不动的空白窗口。
    #[cfg(windows)]
    #[test]
    fn window_candidate_rejects_tray_message_windows() {
        use super::win_impl::window_rejection_reason;

        assert_eq!(
            window_rejection_reason(
                "Qt51514WxTrayIconMessageWindowClass",
                1920,
                1025,
                false,
                false,
                true
            ),
            Some("auxiliary_class")
        );
        assert_eq!(
            window_rejection_reason(
                "DisplayICC_SystemMessageWindow",
                135,
                37,
                false,
                false,
                false
            ),
            Some("auxiliary_class")
        );
        assert_eq!(
            window_rejection_reason("Chrome_SystemMessageWindow", 135, 37, false, false, false),
            Some("auxiliary_class")
        );
        // 负例：同进程的真正主窗口类不能被误伤，否则托盘唤回会找不到窗口。
        assert_eq!(
            window_rejection_reason("Qt51514QWindowIcon", 1134, 865, false, false, true),
            None
        );
        assert_eq!(
            window_rejection_reason("Chrome_WidgetWin_1", 1513, 1180, false, false, true),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn running_window_disposition_prefers_app_owned_opening_for_hidden_windows() {
        use super::*;
        // 已有可见窗口、没有更大的隐藏窗口：直接激活（原有行为，Word/WPS 等）。
        assert_eq!(
            running_window_disposition(1, 900_000, 0, 0),
            RunningWindowDisposition::ActivateVisible
        );
        assert_eq!(
            running_window_disposition(2, 900_000, 3, 500_000),
            RunningWindowDisposition::ActivateVisible
        );
        // 只有隐藏窗口（收在托盘）：交给应用自己打开——直接 ShowWindow 会让应用
        // 内部状态与窗口状态脱节，客户端区点击不进入应用（2026-10-03 真机）。
        assert_eq!(
            running_window_disposition(0, 0, 1, 900_000),
            RunningWindowDisposition::DelegateToApp
        );
        // 主窗口隐藏、只剩登录/入口小窗口可见（实测微信最小化）：仍按"主窗口隐藏"处理，
        // 否则点出来的是那个小窗口，不是用户要的主窗口。
        assert_eq!(
            running_window_disposition(1, 114_000, 1, 942_000),
            RunningWindowDisposition::DelegateToApp
        );
        // 没有窗口：按未运行处理，走启动路径。
        assert_eq!(
            running_window_disposition(0, 0, 0, 0),
            RunningWindowDisposition::StartFresh
        );
    }

    /// 自定义路径的微信也必须识别成预设，才能把「微信」并入托盘候选名。
    #[cfg(windows)]
    #[test]
    fn custom_chat_target_uses_preset_hidden_policy() {
        let app = preset_for_custom_hidden_target(r"D:\Custom\Weixin\Weixin.exe", "Weixin.exe")
            .expect("Weixin.exe 应识别为微信预设");
        assert_eq!(app.id, "wechat");
        assert!(
            app.shortcut_names.contains(&"微信"),
            "微信托盘提示名必须并入候选"
        );
        assert!(
            preset_for_custom_hidden_target(r"D:\Custom\Tool.exe", "Tool.exe").is_none(),
            "未知 exe 不应被误认成预设"
        );
    }

    /// 不能直接 `ShowWindow` 应用自己隐藏的主窗口：飞书 Electron 主窗口被外部
    /// 显示后会保留内部隐藏态，界面点击不进入应用（2026-11-12 本机复现）。
    #[cfg(windows)]
    #[test]
    fn custom_path_hidden_window_delegates_to_app_instead_of_force_show() {
        use super::*;
        assert_eq!(
            custom_running_plan(WindowVisibility {
                visible: 1,
                hidden: 0,
                largest_hidden: None,
                largest_visible: Some(1),
                foreground_visible: false,
                visible_max_area: 900_000,
                hidden_max_area: 0,
            }),
            CustomRunningPlan::ActivateVisible
        );
        assert_eq!(
            custom_running_plan(WindowVisibility {
                visible: 0,
                hidden: 1,
                largest_hidden: Some(2),
                largest_visible: None,
                foreground_visible: false,
                visible_max_area: 0,
                hidden_max_area: 900_000,
            }),
            CustomRunningPlan::DelegateHidden
        );
        // 主窗口隐藏、只剩登录/入口小窗口可见：仍按主窗口隐藏处理。
        assert_eq!(
            custom_running_plan(WindowVisibility {
                visible: 1,
                hidden: 1,
                largest_hidden: Some(2),
                largest_visible: Some(3),
                foreground_visible: false,
                visible_max_area: 114_000,
                hidden_max_area: 942_000,
            }),
            CustomRunningPlan::DelegateHidden
        );
        assert_eq!(
            custom_running_plan(WindowVisibility::EMPTY),
            CustomRunningPlan::Launch
        );
    }

    /// 已运行应用的通用打开策略：有托盘图标时只能走应用自己的托盘入口，
    /// 不能按应用入口重新拉起（QQ 4.x 与微信 4.x 都会新起登录/入口小窗，
    /// 2026-11-15 本机 QQ 复现：8 → 12 个进程 + 640×424 登录窗）。
    ///
    /// 只有"进程在跑、却没有任何托盘图标"的形态（资源管理器、Chrome 后台
    /// 进程等）才允许启动新窗口——它们没有可唤回的应用入口。
    /// 托盘唤回的兜底判据：QQ 主窗口大于隐藏辅助窗 → 接受；微信登录小窗
    /// 远小于隐藏主窗口 → 拒绝。防止“主窗口换了句柄”时误判失败，也防止把
    /// 登录/提示小窗当成功。
    #[cfg(windows)]
    #[test]
    fn tray_gesture_preference_is_learned_per_exe() {
        let names = ["sayall-tray-gesture-test.exe"];
        remember_tray_gesture(&names, TrayGesturePreference::Single);
        assert_eq!(
            tray_gesture_preference(&names),
            Some(TrayGesturePreference::Single)
        );
        remember_tray_gesture(&names, TrayGesturePreference::Double);
        assert_eq!(
            tray_gesture_preference(&names),
            Some(TrayGesturePreference::Double)
        );
        remember_tray_gesture(&names, TrayGesturePreference::Single);
        assert_eq!(
            tray_gesture_preference(&names),
            Some(TrayGesturePreference::Single)
        );
    }

    #[cfg(windows)]
    #[test]
    fn tray_area_fallback_accepts_main_window_but_rejects_login_popup() {
        assert!(visible_area_matches_hidden(595_200, 480_000));
        assert!(visible_area_matches_hidden(471_000, 942_000));
        assert!(!visible_area_matches_hidden(114_000, 942_000));
    }

    #[test]
    fn running_process_without_tray_icon_may_launch_but_with_tray_icon_must_not() {
        assert!(tray_policy_launch_allowed(false, false));
        assert!(tray_policy_launch_allowed(false, true));
        assert!(
            !tray_policy_launch_allowed(true, true),
            "有托盘图标时不得新起实例"
        );
        assert!(tray_policy_launch_allowed(true, false));
    }

    #[cfg(windows)]
    #[test]
    fn foreground_must_be_the_selected_window() {
        assert!(super::win_impl::foreground_matches_window(42, 42));
        assert!(!super::win_impl::foreground_matches_window(42, 43));
    }

    /// 「打开无线麦自己」不能撤顶——用户按这一下就是要把它叫到前面；
    /// 其余目标（预设/注册/自定义路径）必须先让开，否则自身置顶位会压住它们。
    #[cfg(windows)]
    #[test]
    fn only_foreign_targets_drop_own_topmost() {
        assert!(!should_drop_self_topmost("sayall"));
        assert!(should_drop_self_topmost("notepad"));
        assert!(should_drop_self_topmost(r"C:\Apps\Example.exe"));
        assert!(should_drop_self_topmost(
            r"shell:AppsFolder\Vendor.App_123!App"
        ));
    }

    /// 置顶位必须能被**直接**清掉，而不是依赖 tao 的 `set_always_on_top(false)`。
    ///
    /// 2026-11-05 现场根因：主窗口带 `WS_EX_TOPMOST`（来自外部或历史状态，
    /// 不在 tao 的 `ALWAYS_ON_TOP` flag 里），`GetForegroundWindow()` 读回目标是
    /// 成功，但 Z 序上主窗口永远压住目标——日志全绿、用户只看到无线麦。
    /// tao 的 `set_window_flags` 只应用 flag 差异，这种情况 diff 为空、整个跳过，
    /// 所以必须读 Win32 样式再清。本测试用一个自建的 `WS_EX_TOPMOST` 窗口验证
    /// 样式真的变了（可观察副作用），不触碰任何用户窗口。
    #[cfg(windows)]
    #[test]
    fn drop_topmost_clears_externally_set_style() {
        use windows::core::w;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowLongW, GWL_EXSTYLE, WS_EX_TOPMOST, WS_POPUP,
        };

        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST,
                w!("STATIC"),
                w!("sayall-topmost-test"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .expect("创建测试窗口");
            assert!(
                GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0,
                "前提：测试窗口必须带上置顶位"
            );
            assert!(
                super::win_impl::drop_topmost(hwnd),
                "首次调用必须真的清掉置顶位"
            );
            assert!(
                GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0,
                "清掉后不得再带置顶位"
            );
            assert!(
                !super::win_impl::drop_topmost(hwnd),
                "本来就非置顶时返回 false（幂等，可每次按键无条件调用）"
            );
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn executable_identity_normalizes_windows_path_forms() {
        assert!(process_image_matches_target(
            r"\\?\C:\Program Files\Example\Example.exe",
            r"c:/program files/example/example.exe"
        ));
        assert!(!process_image_matches_target(
            r"C:\Program Files\Example\Example.exe",
            r"C:\Other\Example.exe"
        ));
    }

    #[test]
    fn foreground_activation_retries_when_api_only_flashes_taskbar() {
        let mut unlock_flags = Vec::new();
        let mut attempts = vec![
            ForegroundAttempt {
                set_foreground_ok: true,
                target_is_foreground: false,
                alt_unlock_submitted: false,
            },
            ForegroundAttempt {
                set_foreground_ok: true,
                target_is_foreground: true,
                alt_unlock_submitted: true,
            },
        ]
        .into_iter();

        let outcome = drive_foreground_activation(|use_alt_unlock| {
            unlock_flags.push(use_alt_unlock);
            attempts
                .next()
                .expect("unexpected extra activation attempt")
        });

        assert_eq!(unlock_flags, [false, true]);
        assert!(outcome.activated);
        assert_eq!(outcome.attempt_count, 2);
        assert!(outcome.alt_unlock_submitted);
    }

    #[test]
    fn foreground_activation_does_not_trust_api_return_without_readback() {
        let outcome = drive_foreground_activation(|use_alt_unlock| ForegroundAttempt {
            set_foreground_ok: true,
            target_is_foreground: false,
            alt_unlock_submitted: use_alt_unlock,
        });

        assert!(!outcome.activated);
        assert_eq!(outcome.attempt_count, 2);
        assert!(outcome.alt_unlock_submitted);
    }

    /// Windows 可能异步完成前台切换：单次读回失败不等于置前失败，必须有界复核；
    /// 但复核次数固定，读回始终失败时要尽早返回，不能把启动路径拖住。
    #[test]
    fn foreground_readback_rechecks_before_giving_up() {
        let mut reads = 0;
        let mut waits = 0;
        let activated = readback_with_recheck(
            || {
                reads += 1;
                reads >= 2
            },
            || waits += 1,
            2,
        );
        assert!(activated, "第二次读回成功必须被判为已置前");
        assert_eq!(reads, 2);
        assert_eq!(waits, 1, "首次失败后必须等待一次再读回");

        let mut waits = 0;
        let activated = readback_with_recheck(|| false, || waits += 1, 2);
        assert!(!activated);
        assert_eq!(waits, 2, "复核次数必须封顶");

        let mut waits = 0;
        assert!(readback_with_recheck(|| true, || waits += 1, 2));
        assert_eq!(waits, 0, "首次读回即成功时不得引入额外等待");
    }

    /// Windows 桌面实测（默认忽略）：先手动让记事本保持运行、再把其他应用切到
    /// 前台，随后运行本测试。成功必须来自 `GetForegroundWindow` 的目标进程读回，
    /// 不能只看 SetForegroundWindow/ShellExecute 返回值。
    #[test]
    #[cfg(windows)]
    #[ignore = "会真实把已运行的记事本切到前台"]
    fn running_notepad_reaches_observed_foreground() {
        assert!(
            matches!(
                activate_running(&["notepad.exe"]),
                RunningActivation::Activated(_)
            ),
            "请先启动记事本并让另一个应用处于前台"
        );
    }

    /// 子进程锁持有器。普通测试运行时立即返回；仅由下面的忽略探针通过环境变量
    /// 启动。独立进程是必要条件——同进程既持有前台又调用 SetForegroundWindow
    /// 会天然获准，无法覆盖用户报告的后台进程场景。
    #[test]
    #[cfg(windows)]
    fn foreground_lock_holder_process() {
        if std::env::var("SAYALL_FOREGROUND_LOCK_HOLDER").as_deref() != Ok("1") {
            return;
        }
        use std::io::{Read, Write};
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetForegroundWindow, LockSetForegroundWindow, MessageBoxW, PostMessageW,
            SetForegroundWindow, LSFW_LOCK, MB_OK, WM_CLOSE,
        };

        let title = format!("SayAll foreground lock probe {}", std::process::id());
        let thread_title = title.clone();
        let dialog = std::thread::spawn(move || {
            let title: Vec<u16> = thread_title.encode_utf16().chain(Some(0)).collect();
            let message: Vec<u16> = "SayAll foreground activation probe"
                .encode_utf16()
                .chain(Some(0))
                .collect();
            unsafe {
                let _ = MessageBoxW(
                    None,
                    PCWSTR(message.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_OK,
                );
            }
        });
        let wide_title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        let mut found = None;
        for _ in 0..100 {
            if let Ok(hwnd) = unsafe { FindWindowW(None, PCWSTR(wide_title.as_ptr())) } {
                if !hwnd.0.is_null() {
                    found = Some(hwnd);
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let hwnd = found.expect("测试消息框未创建");

        for _ in 0..10 {
            let _ = with_alt_foreground_unlock(|| unsafe { SetForegroundWindow(hwnd).as_bool() });
            if unsafe { GetForegroundWindow() } == hwnd {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(unsafe { GetForegroundWindow() }, hwnd);
        assert!(unsafe { LockSetForegroundWindow(LSFW_LOCK) }.is_ok());

        let port: u16 = std::env::var("SAYALL_FOREGROUND_LOCK_PORT")
            .expect("缺少锁探针端口")
            .parse()
            .expect("锁探针端口无效");
        let mut stream =
            std::net::TcpStream::connect(("127.0.0.1", port)).expect("无法连接锁探针父进程");
        stream.write_all(&[1]).expect("无法发送锁就绪信号");
        let mut stop = [0u8; 1];
        stream.read_exact(&mut stop).expect("无法读取锁停止信号");
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let _ = dialog.join();
    }

    #[cfg(windows)]
    pub(crate) fn with_foreground_lock<T>(operation: impl FnOnce() -> T) -> T {
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};

        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("无法创建锁探针监听器");
        let port = listener.local_addr().expect("无法读取锁探针端口").port();
        let mut child = Command::new(std::env::current_exe().expect("无法读取测试程序路径"))
            .args([
                "--exact",
                "app_launcher::tests::foreground_lock_holder_process",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("SAYALL_FOREGROUND_LOCK_HOLDER", "1")
            .env("SAYALL_FOREGROUND_LOCK_PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("无法启动锁探针子进程");

        listener
            .set_nonblocking(true)
            .expect("无法设置锁探针非阻塞监听");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut connected = None;
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok(connection) => {
                    connected = Some(connection);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if let Some(status) = child.try_wait().expect("无法读取锁探针子进程状态")
                    {
                        panic!("锁探针子进程在连接前退出：{status}");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(error) => panic!("锁探针监听失败：{error}"),
            }
        }
        let Some((mut stream, _)) = connected else {
            let _ = child.kill();
            let _ = child.wait();
            panic!("锁探针子进程未在 3 秒内连接");
        };
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .expect("无法设置锁探针读取超时");
        stream
            .set_write_timeout(Some(std::time::Duration::from_secs(3)))
            .expect("无法设置锁探针写入超时");
        let mut ready = [0u8; 1];
        stream.read_exact(&mut ready).expect("无法读取锁就绪信号");
        let result = operation();
        stream.write_all(&[1]).expect("无法发送锁停止信号");
        let child_status = child.wait().expect("无法等待锁探针子进程");

        assert!(child_status.success(), "锁探针子进程失败");
        result
    }

    /// 强制 foreground lock 的 Windows 探针：独立子进程持有前台锁，父测试进程
    /// 从后台调用产品路径。必须观察到第一次被拒绝、成对 Alt 解锁、第二次读回成功。
    #[test]
    #[cfg(windows)]
    #[ignore = "会显示短暂测试消息框并把已运行的记事本切到前台"]
    fn foreground_lock_retry_reaches_observed_notepad() {
        let activation = with_foreground_lock(|| activate_running(&["notepad.exe"]));
        let RunningActivation::Activated(outcome) = activation else {
            panic!("foreground lock 后的 Alt 解锁重试未激活记事本：{activation:?}");
        };
        assert_eq!(outcome.attempt_count, 2, "必须实际走到第二次尝试");
        assert!(outcome.alt_unlock_submitted, "第二次尝试必须成对提交 Alt");
    }

    #[test]
    fn preset_ids_are_unique_and_nonempty() {
        let mut ids: Vec<&str> = PRESET_APPS.iter().map(|app| app.id).collect();
        ids.sort_unstable();
        let count = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), count, "预设应用 id 必须唯一");
        assert!(!ids.is_empty());
        for app in PRESET_APPS {
            assert!(!app.name.is_empty());
            assert!(!app.exe_names.is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn target_matches_foreground_executable_by_preset_name_or_path() {
        assert!(target_matches_executable(
            "notepad",
            "C:\\Windows\\System32\\notepad.exe"
        ));
        assert!(target_matches_executable(
            "C:\\Apps\\Cursor.exe",
            "c:\\apps\\cursor.exe"
        ));
        assert!(!target_matches_executable(
            "C:\\Apps\\Cursor.exe",
            "C:\\Apps\\Other.exe"
        ));
        assert!(!target_matches_executable("notepad", ""));
    }

    #[test]
    fn preset_app_lookup_rejects_unknown() {
        assert!(preset_app("wechat").is_some());
        assert!(preset_app("nonexistent-app").is_none());
        // 2026-10-22 用户要求：Edge 不再作为默认预设展示。
        assert!(preset_app("edge").is_none());
    }

    /// 2026-10-23 用户定稿的 10 个默认预设：顺序与展示名必须一致。
    #[test]
    fn preset_focus_click_design_covers_netease_only() {
        assert_eq!(
            preset_focus_click_design("netease_music"),
            Some((410.0, 37.0))
        );
        assert_eq!(preset_focus_click_design("chrome"), None);
        assert_eq!(preset_focus_click_design("notepad"), None);
    }

    #[test]
    fn preset_table_includes_requested_apps() {
        let expected = [
            ("sayall", "无线麦 SayAll"),
            ("wechat", "微信"),
            ("netease_music", "网易云音乐"),
            ("chrome", "Chrome 浏览器"),
            ("chatgpt", "ChatGPT"),
            ("workbuddy", "WorkBuddy"),
            ("dimagent", "DimAgent"),
            ("vokie", "Vokie"),
            ("notepad", "记事本"),
            ("qq", "QQ"),
            ("claude", "Claude"),
            ("jianying", "剪映专业版"),
            ("douyin", "抖音"),
            ("wps", "WPS 演示"),
            ("qoder", "Qoder"),
            ("deepseek", "DeepSeek"),
        ];
        assert_eq!(DEFAULT_PRESET_IDS.len(), expected.len());
        for (index, (id, name)) in expected.iter().enumerate() {
            assert_eq!(DEFAULT_PRESET_IDS[index], *id, "默认预设顺序");
            let app = preset_app(id).unwrap_or_else(|| panic!("预设表缺少 {id}"));
            assert_eq!(app.name, *name, "{id} 的展示名");
        }
        // 常装在自定义目录的应用仍须有开始菜单兜底探测。
        for id in ["chatgpt", "workbuddy", "dimagent", "vokie", "qq"] {
            let app = preset_app(id).expect("预设");
            assert!(
                !app.shortcut_names.is_empty(),
                "{id} 需要开始菜单快捷方式兜底探测"
            );
        }
    }

    /// 旧版本的预设保留可执行解析，但不进入默认列表（已有映射不失效）。
    #[test]
    fn legacy_presets_stay_resolvable_but_hidden() {
        for id in ["calc", "explorer", "vscode", "cursor", "feishu", "hermes"] {
            assert!(preset_app(id).is_some(), "{id} 旧目标应仍可解析");
            assert!(!DEFAULT_PRESET_IDS.contains(&id), "{id} 不应出现在默认列表");
        }
    }

    /// 微信常装在自定义目录（本机 D:\Apps\Weixin）：必须带开始菜单兜底，
    /// 否则已安装的微信不会出现在"打开应用"列表（2026-10-02 用户反馈）。
    #[test]
    fn wechat_preset_falls_back_to_start_menu_shortcut() {
        let app = preset_app("wechat").expect("微信预设");
        assert!(
            app.shortcut_names.contains(&"微信"),
            "微信需要开始菜单快捷方式兜底探测"
        );
    }

    /// Chrome 的安装探测能看到 32 位注册表视图里的 App Paths，但 64 位进程的
    /// ShellExecuteW 解析不到——启动必须能落到标准安装目录或开始菜单快捷方式，
    /// 不能只靠裸 `chrome.exe`（2026-12-06 现场：预设 Chrome 显示已安装却打不开）。
    #[test]
    fn chrome_preset_covers_standard_install_locations() {
        let app = preset_app("chrome").expect("Chrome 预设");
        let joined = app.install_paths.join("|");
        for expected in [
            r"%ProgramFiles%\Google\Chrome\Application\chrome.exe",
            r"%ProgramFiles(x86)%\Google\Chrome\Application\chrome.exe",
            r"%LOCALAPPDATA%\Google\Chrome\Application\chrome.exe",
        ] {
            assert!(
                joined.contains(expected),
                "Chrome 预设需要标准安装路径 {expected}，实际 {joined}"
            );
        }
        assert!(
            app.shortcut_names.contains(&"Google Chrome"),
            "Chrome 需要开始菜单快捷方式兜底探测"
        );
    }

    /// 安装候选路径模板展开：正常变量、整串变量与缺失变量。
    #[test]
    #[cfg(windows)]
    fn install_path_templates_expand_environment_variables() {
        let expanded = expand_install_path("%SystemRoot%\\System32\\notepad.exe")
            .expect("SystemRoot 应可展开");
        assert!(expanded.is_file(), "展开结果应指向真实文件：{expanded:?}");
        assert!(expand_install_path("%SystemRoot%").is_some());
        assert!(
            expand_install_path("%SAYALL_MISSING_VAR_PROBE%\\app.exe").is_none(),
            "变量缺失必须返回 None，不能留下字面量路径"
        );
    }

    /// 开始菜单索引：识别 .lnk（大小写不敏感）、递归子目录、忽略其他文件。
    #[test]
    #[cfg(windows)]
    fn start_menu_index_collects_lnk_names() {
        let root = std::env::temp_dir().join("sayall-start-menu-index-probe");
        let _ = std::fs::remove_dir_all(&root);
        let nested = root.join("Tools");
        std::fs::create_dir_all(&nested).expect("创建探测目录");
        std::fs::write(root.join("readme.txt"), b"x").expect("写入无关文件");
        std::fs::write(root.join("Hermes.LNK"), b"x").expect("写入快捷方式");
        std::fs::write(nested.join("Visual Studio Code.lnk"), b"x").expect("写入嵌套快捷方式");
        let mut out = Vec::new();
        collect_start_menu_shortcuts(&root, &mut out);
        let stems: Vec<&str> = out.iter().map(|(stem, _)| stem.as_str()).collect();
        assert!(stems.contains(&"hermes"), "扩展名大小写不敏感：{stems:?}");
        assert!(
            stems.contains(&"visual studio code"),
            "应递归子目录：{stems:?}"
        );
        assert_eq!(out.len(), 2, "非 .lnk 文件不应入索引");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn target_executable_name_resolves_preset_and_custom_path() {
        assert_eq!(
            target_executable_name("netease_music").as_deref(),
            Some("cloudmusic.exe")
        );
        assert_eq!(
            target_executable_name(r"C:\Apps\Vokie\Vokie.exe").as_deref(),
            Some("Vokie.exe")
        );
    }

    /// 候选路径存在时启动目标直接取完整路径（自定义安装目录的关键路径）。
    #[test]
    #[cfg(windows)]
    fn preset_launch_target_prefers_existing_install_path() {
        let probe = std::env::temp_dir().join("sayall-preset-install-path-probe.exe");
        std::fs::write(&probe, b"x").expect("创建探测文件");
        let app = PresetApp {
            id: "probe",
            name: "probe",
            exe_names: &["probe.exe"],
            install_paths: &["%TEMP%\\sayall-preset-install-path-probe.exe"],
            shortcut_names: &[],
        };
        let target = preset_launch_target(&app, &[]).expect("候选路径应命中");
        assert_eq!(target.source, "install_path");
        assert!(target
            .exe_path
            .to_lowercase()
            .ends_with("sayall-preset-install-path-probe.exe"));
        let _ = std::fs::remove_file(&probe);
    }

    /// 开始菜单快捷方式：名称命中且目标 exe 名匹配才可用；同名快捷方式
    /// 指向别的程序时必须拒绝，避免把未安装误报成已安装。
    #[test]
    #[cfg(windows)]
    fn preset_launch_target_resolves_matching_shortcut_only() {
        let dir = std::env::temp_dir().join("sayall-preset-shortcut-probe");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("创建探测目录");
        let target_exe = dir.join("Hermes.exe");
        std::fs::write(&target_exe, b"x").expect("创建目标 exe 占位文件");
        let lnk = dir.join("Hermes.lnk");
        assert!(
            create_test_shortcut(&lnk, &target_exe.to_string_lossy(), "", ""),
            "创建探测快捷方式失败"
        );

        let app = PresetApp {
            id: "shortcut-probe",
            name: "shortcut-probe",
            exe_names: &["Hermes.exe"],
            install_paths: &[],
            shortcut_names: &["Hermes"],
        };
        let index = vec![("hermes".to_owned(), lnk.clone())];
        let target = preset_launch_target(&app, &index).expect("快捷方式应命中");
        assert_eq!(target.source, "start_menu_shortcut");
        assert!(target.exe_path.to_lowercase().ends_with("hermes.exe"));

        // 同名快捷方式指向不匹配的 exe：拒绝。
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).expect("创建子目录");
        let other_exe = sub.join("Other.exe");
        std::fs::write(&other_exe, b"x").expect("创建无关 exe 占位文件");
        let other_lnk = sub.join("Hermes.lnk");
        assert!(create_test_shortcut(
            &other_lnk,
            &other_exe.to_string_lossy(),
            "",
            ""
        ));
        let index = vec![("hermes".to_owned(), other_lnk)];
        assert!(
            preset_launch_target(&app, &index).is_none(),
            "目标 exe 与 exe_names 不匹配必须拒绝"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_path_matching_is_exact_and_does_not_use_exe_names() {
        let presets = vec![PresetAppInfo {
            id: "chrome".to_owned(),
            name: "Chrome 浏览器".to_owned(),
            installed: true,
            path: Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_owned()),
        }];
        assert_eq!(
            preset_app_for_target_in(
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                &presets,
            )
            .map(|app| app.id),
            Some("chrome")
        );
        assert!(preset_app_for_target_in(r"C:\Tools\notepad.exe", &presets).is_none());
        assert_eq!(
            preset_app_for_target_in("chrome", &presets).map(|app| app.id),
            Some("chrome")
        );
    }

    /// 探测结果一致性：probe 判定已安装的预设（自身除外）必须能给出
    /// System32/App Paths、候选路径/开始菜单，或 AppsFolder AUMID 启动位置——
    /// 否则 UI 会展示一个点了打不开的芯片。
    #[test]
    #[cfg(windows)]
    fn installed_preset_apps_expose_launch_targets() {
        let shortcuts = start_menu_shortcuts();
        for info in probe_preset_apps() {
            if !info.installed || info.id == "sayall" {
                continue;
            }
            let app = preset_app(&info.id).expect("probe 只返回预设表内的条目");
            assert!(
                app.exe_names.iter().any(|exe| exe_resolvable(exe))
                    || preset_launch_target(app, &shortcuts).is_some()
                    || preset_aumid(app.id)
                        .is_some_and(crate::registered_apps::registered_target_is_installed),
                "{} 判定已安装却没有可用的启动位置",
                info.id
            );
        }
    }

    /// 在测试里创建指向指定 exe 的 .lnk（真机 COM 链路，与
    /// `lnk_resolution_round_trips` 同一套 IShellLinkW + IPersistFile）。
    #[cfg(windows)]
    fn create_test_shortcut(
        lnk: &std::path::Path,
        target: &str,
        arguments: &str,
        working_dir: &str,
    ) -> bool {
        let lnk = lnk.to_path_buf();
        let target = target.to_owned();
        let arguments = arguments.to_owned();
        let working_dir = working_dir.to_owned();
        std::thread::Builder::new()
            .name("sayall-test-lnk-create".to_owned())
            .spawn(move || {
                use windows::core::{Interface, PCWSTR};
                use windows::Win32::System::Com::IPersistFile;
                use windows::Win32::System::Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                    COINIT_APARTMENTTHREADED,
                };
                use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
                unsafe {
                    if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                        return false;
                    }
                }
                let ok = (|| unsafe {
                    let link: IShellLinkW =
                        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                    let wide =
                        |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
                    let target_wide = wide(&target);
                    link.SetPath(PCWSTR(target_wide.as_ptr())).ok()?;
                    let args_wide = wide(&arguments);
                    link.SetArguments(PCWSTR(args_wide.as_ptr())).ok()?;
                    let dir_wide = wide(&working_dir);
                    link.SetWorkingDirectory(PCWSTR(dir_wide.as_ptr())).ok()?;
                    let persist: IPersistFile = link.cast().ok()?;
                    let lnk_wide = wide(&lnk.to_string_lossy());
                    persist.Save(PCWSTR(lnk_wide.as_ptr()), true).ok()?;
                    Some(())
                })()
                .is_some();
                unsafe {
                    CoUninitialize();
                }
                ok
            })
            .expect("spawn create thread failed")
            .join()
            .expect("create thread panicked")
    }

    /// 真机取证：注册应用与 `.lnk` 的窗口可见性必须包含同安装目录同族窗口，
    /// 否则 `focus_wait_foreground` 会与 `registered_app_launch foreground_observed`
    /// 撕裂，误触发重试并把窗口重新拉起。
    #[test]
    #[cfg(windows)]
    #[ignore = "requires SAYALL_TEST_FEISHU_TARGET and SAYALL_TEST_FEISHU_LNK with Feishu running"]
    fn feishu_family_visibility_matches_foreground_wait_selector() {
        for key in ["SAYALL_TEST_FEISHU_TARGET", "SAYALL_TEST_FEISHU_LNK"] {
            let target = std::env::var(key).unwrap_or_else(|_| panic!("set {key}"));
            let visibility = target_window_visibility(&target).expect("known target");
            assert!(
                visibility.visible + visibility.hidden > 0,
                "{key}: family window not visible to target_window_visibility"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn empty_family_aumid_is_not_identity_selector() {
        // 自定义 .lnk 的同目录兜底传空 AUMID；空串必须退化为“只按 PID 匹配”，
        // 不能变成匹配所有空 AUMID 窗口（会误中无线麦自己的 Tauri Window）。
        assert_eq!(non_empty_app_user_model_id(""), None);
        assert_eq!(
            non_empty_app_user_model_id("Microsoft.WindowsCalculator"),
            Some("Microsoft.WindowsCalculator")
        );
    }

    #[test]
    #[cfg(windows)]
    fn empty_aumid_does_not_match_window_identity() {
        // 直接覆盖 enum_visibility_proc 使用的匹配谓词，而不是只测转换函数。
        assert!(!window_identity_matches(false, Some(""), Some("")));
        assert!(!window_identity_matches(false, None, Some("")));
        assert!(!window_identity_matches(false, Some("A"), Some("B")));
        assert!(window_identity_matches(true, Some(""), Some("")));
        assert!(window_identity_matches(false, Some("A"), Some("a")));
    }

    #[test]
    #[cfg(windows)]
    fn custom_path_targets_are_recognized() {
        assert!(is_custom_path_target(r"C:\Apps\Tool.exe"));
        assert!(is_custom_path_target(r"C:\Apps\快捷方式.lnk"));
        assert!(is_custom_path_target("D:/dir/app.exe"));
        assert!(!is_custom_path_target("wechat"), "预设 id 不是路径");
        assert!(
            !is_custom_path_target(r"C:\Apps\readme.txt"),
            "仅支持 exe/lnk"
        );
        assert!(!is_custom_path_target("CAppsapp.exe"), "不含路径分隔符");
    }

    #[test]
    #[cfg(windows)]
    fn activate_or_launch_rejects_unknown_non_path() {
        let result = activate_or_launch("nonexistent-app");
        assert!(result.is_err(), "未知预设 id 应报错");
    }

    /// .lnk 解析往返：COM 创建临时快捷方式（指向记事本，带参数与工作
    /// 目录）→ resolve_lnk 解析 → 断言三元组一致。
    #[test]
    #[cfg(windows)]
    fn lnk_resolution_round_trips() {
        let notepad = {
            let root = std::env::var_os("SystemRoot")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
            root.join("System32").join("notepad.exe")
        };
        if !notepad.exists() {
            // 裁剪系统可能无记事本：跳过而非失败（探测行为=按机器如实报告）。
            return;
        }
        let lnk_path = std::env::temp_dir().join("sayall-lnk-roundtrip-test.lnk");
        let lnk = lnk_path.to_string_lossy().to_string();
        let created = std::thread::Builder::new()
            .name("sayall-lnk-create".to_owned())
            .spawn(move || {
                use windows::core::{Interface, PCWSTR};
                use windows::Win32::System::Com::IPersistFile;
                use windows::Win32::System::Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                    COINIT_APARTMENTTHREADED,
                };
                use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
                unsafe {
                    if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                        return false;
                    }
                }
                let ok = (|| unsafe {
                    let link: IShellLinkW =
                        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                    let target: Vec<u16> = notepad
                        .to_string_lossy()
                        .encode_utf16()
                        .chain(Some(0))
                        .collect();
                    link.SetPath(PCWSTR(target.as_ptr())).ok()?;
                    let args: Vec<u16> = "/k test".encode_utf16().chain(Some(0)).collect();
                    link.SetArguments(PCWSTR(args.as_ptr())).ok()?;
                    let dir: Vec<u16> = r"C:\Windows".encode_utf16().chain(Some(0)).collect();
                    link.SetWorkingDirectory(PCWSTR(dir.as_ptr())).ok()?;
                    let persist: IPersistFile = link.cast().ok()?;
                    let lnk_wide: Vec<u16> = lnk.encode_utf16().chain(Some(0)).collect();
                    persist.Save(PCWSTR(lnk_wide.as_ptr()), true).ok()?;
                    Some(())
                })()
                .is_some();
                unsafe {
                    CoUninitialize();
                }
                ok
            })
            .expect("spawn create thread failed")
            .join()
            .expect("create thread panicked");
        assert!(created, "创建测试快捷方式失败");

        let resolved = resolve_lnk(&lnk_path.to_string_lossy());
        let _ = std::fs::remove_file(&lnk_path);
        let resolved = resolved.expect("解析测试快捷方式失败");
        assert!(
            resolved
                .exe_path
                .to_ascii_lowercase()
                .contains("notepad.exe"),
            "解析出的目标应为记事本，实际：{}",
            resolved.exe_path
        );
        assert_eq!(resolved.arguments, "/k test");
        assert!(
            resolved
                .working_dir
                .to_ascii_lowercase()
                .contains("windows"),
            "解析出的工作目录应包含 Windows，实际：{}",
            resolved.working_dir
        );
    }

    /// 本机现场核对（2026-10-22）：WorkBuddy / ChatGPT 已安装时应出现在列表，
    /// Edge 已从默认预设移除。依赖本机安装状态，不参与 CI。
    #[test]
    #[cfg(windows)]
    #[ignore = "depends on this machine's installed WorkBuddy and ChatGPT"]
    fn local_preset_probe_matches_requested_apps() {
        let apps = probe_preset_apps();
        let installed = |id: &str| apps.iter().any(|app| app.id == id && app.installed);
        assert!(installed("workbuddy"), "WorkBuddy 应按已安装展示");
        assert!(installed("chatgpt"), "ChatGPT 应按已安装展示");
        for hidden in [
            "calc", "explorer", "vscode", "cursor", "feishu", "hermes", "edge",
        ] {
            assert!(
                !apps.iter().any(|app| app.id == hidden),
                "{hidden} 不应出现在默认预设列表"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn sayall_preset_is_always_installed() {
        let apps = probe_preset_apps();
        let sayall = apps
            .iter()
            .find(|app| app.id == "sayall")
            .expect("无线麦自身应在预设表首位");
        assert!(sayall.installed, "无线麦自身恒为已安装");
        assert_eq!(apps[0].id, "sayall", "对齐 Mac：自身排首位");
    }

    /// COM 文件对话框管线（创建+标题+过滤器+选项）可用性探针；
    /// Show 的交互行为由真机 UI 验证，此处验证 COM 对象链路本身。
    #[test]
    #[cfg(windows)]
    fn file_dialog_com_pipeline_is_usable() {
        let ok = std::thread::Builder::new()
            .name("sayall-dialog-probe".to_owned())
            .spawn(|| {
                use windows::core::PCWSTR;
                use windows::Win32::System::Com::{
                    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                    COINIT_APARTMENTTHREADED,
                };
                use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
                use windows::Win32::UI::Shell::{
                    FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
                };

                unsafe {
                    if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                        return false;
                    }
                }
                let usable = (|| unsafe {
                    let dialog: IFileOpenDialog =
                        CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
                    let title: Vec<u16> = "测试".encode_utf16().chain(Some(0)).collect();
                    dialog.SetTitle(PCWSTR(title.as_ptr())).ok()?;
                    let spec: Vec<u16> = "*.exe;*.lnk".encode_utf16().chain(Some(0)).collect();
                    let name: Vec<u16> = "应用".encode_utf16().chain(Some(0)).collect();
                    let filters = [COMDLG_FILTERSPEC {
                        pszName: PCWSTR(name.as_ptr()),
                        pszSpec: PCWSTR(spec.as_ptr()),
                    }];
                    dialog.SetFileTypes(&filters).ok()?;
                    dialog
                        .SetOptions(
                            dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
                        )
                        .ok()?;
                    Some(())
                })()
                .is_some();
                unsafe {
                    CoUninitialize();
                }
                usable
            })
            .expect("spawn probe thread failed")
            .join()
            .expect("probe thread panicked");
        assert!(ok, "IFileOpenDialog COM 管线应可用");
    }

    #[test]
    #[cfg(windows)]
    fn system_apps_report_installed() {
        let apps = probe_preset_apps();
        // 只断言跨桌面/服务器 SKU 都保证存在于 System32 的记事本；
        // explorer 等在裁剪系统上可能缺失（探测行为=按机器如实报告）。
        let notepad = apps.iter().find(|app| app.id == "notepad");
        assert!(
            notepad.is_some_and(|app| app.installed),
            "记事本应视为已安装"
        );
    }

    /// 不存在的目录必须直接拒绝：否则资源管理器会弹出系统"找不到"对话框，
    /// 把"日志目录没建好"伪装成用户在系统里的操作失误。
    #[test]
    fn open_directory_rejects_missing_directory() {
        let missing = std::env::temp_dir().join("sayall-open-directory-missing-probe");
        let _ = std::fs::remove_dir(&missing);
        assert!(open_directory(&missing).is_err());
    }

    /// 真机取证（默认 `#[ignore]`，CI 不跑）：实际调用 ShellExecuteW "open"
    /// 打开一个临时目录，确认 shell 链路返回成功。会弹出资源管理器窗口。
    ///
    /// 运行：`cargo test -p sayall-windows --lib -- --ignored open_directory_opens_explorer`
    #[test]
    #[cfg(windows)]
    #[ignore = "会真实打开资源管理器窗口，仅在需要取证时手动运行"]
    fn open_directory_opens_explorer() {
        let directory = std::env::temp_dir().join("sayall-open-directory-probe");
        std::fs::create_dir_all(&directory).expect("创建取证目录失败");
        open_directory(&directory).expect("ShellExecuteW 打开目录应返回成功");
    }

    #[test]
    fn launcher_family_rank_prefers_exe_name_matching_aumid() {
        let resolved = r"C:\Program Files (x86)\WPS Office\ksolaunch.exe";
        let aumid = "Kingsoft.Office.WPS";

        // 真正的文档进程：同安装目录的版本子目录里，基名 wps 出现在 AUMID 中 → 优先
        assert_eq!(
            launcher_family_rank(
                r"C:\Program Files (x86)\WPS Office\12.1.0.25225\office6\wps.exe",
                resolved,
                aumid
            ),
            Some(1)
        );
        // 同族的表格进程：同目录之下，但基名与 AUMID 不符 → 可用但不优先
        assert_eq!(
            launcher_family_rank(
                r"C:\Program Files (x86)\WPS Office\12.1.0.25225\office6\et.exe",
                resolved,
                aumid
            ),
            Some(0)
        );
        // 表格 AUMID 下，et.exe 反过来是优先候选
        assert_eq!(
            launcher_family_rank(
                r"C:\Program Files (x86)\WPS Office\12.1.0.25225\office6\et.exe",
                resolved,
                "Kingsoft.Office.ET"
            ),
            Some(1)
        );
        // 不在同一安装目录 → 不相干
        assert_eq!(
            launcher_family_rank(r"C:\Other\app.exe", resolved, aumid),
            None
        );
        // 解析路径本身由精确匹配负责，不在这里重复判定
        assert_eq!(launcher_family_rank(resolved, resolved, aumid), None);
    }

    #[test]
    fn launcher_family_rank_normalizes_case_separators_and_prefix() {
        let resolved = r"C:\Program Files (x86)\WPS Office\ksolaunch.exe";
        assert_eq!(
            launcher_family_rank(
                r"\\?\c:/program files (x86)/wps office/12.1.0.25225/office6/WPS.EXE",
                resolved,
                "Kingsoft.Office.WPS"
            ),
            Some(1)
        );
        // 只差一个字符的相邻目录不能算同族（避免误命中同级产品）
        assert_eq!(
            launcher_family_rank(
                r"C:\Program Files (x86)\WPS Office Backup\wps.exe",
                resolved,
                "Kingsoft.Office.WPS"
            ),
            None
        );
    }
}
#[cfg(test)]
mod foreground_confirm_tests {
    use super::*;

    #[test]
    fn await_target_foreground_activates_then_confirms() {
        let base = std::time::Instant::now();
        let elapsed = std::cell::Cell::new(0_u64);
        let checks = std::cell::Cell::new(0_u32);
        let activations = std::cell::Cell::new(0_u32);
        let sleeps = std::cell::Cell::new(0_u32);
        let confirmed = await_target_foreground(
            "app",
            base + std::time::Duration::from_millis(500),
            || base + std::time::Duration::from_millis(elapsed.get()),
            |_| {
                let count = checks.get() + 1;
                checks.set(count);
                count >= 3
            },
            |_| activations.set(activations.get() + 1),
            |duration| {
                sleeps.set(sleeps.get() + 1);
                elapsed.set(elapsed.get() + duration.as_millis() as u64);
            },
        );
        assert!(confirmed);
        assert_eq!(activations.get(), 1);
        assert_eq!(sleeps.get(), 1);
        assert_eq!(elapsed.get(), 80);
    }

    #[test]
    fn await_target_foreground_stops_at_deadline() {
        let base = std::time::Instant::now();
        let elapsed = std::cell::Cell::new(0_u64);
        let activations = std::cell::Cell::new(0_u32);
        let confirmed = await_target_foreground(
            "app",
            base + std::time::Duration::from_millis(160),
            || base + std::time::Duration::from_millis(elapsed.get()),
            |_| false,
            |_| activations.set(activations.get() + 1),
            |duration| elapsed.set(elapsed.get() + duration.as_millis() as u64),
        );
        assert!(!confirmed);
        assert_eq!(activations.get(), 2);
        assert_eq!(elapsed.get(), 160);
    }

    #[test]
    fn await_target_foreground_uses_one_attempt_when_budget_is_exhausted() {
        let base = std::time::Instant::now();
        let activations = std::cell::Cell::new(0_u32);
        let confirmed = await_target_foreground(
            "app",
            base,
            || base,
            |_| false,
            |_| activations.set(activations.get() + 1),
            |_| panic!("预算为 0 不得等待"),
        );
        assert!(!confirmed);
        assert_eq!(activations.get(), 1);
    }
}
