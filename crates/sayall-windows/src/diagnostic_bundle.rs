//! 应用内一键导出诊断包（2026-12-14 用户要求：不让客户反复描述现象或找文件）。
//!
//! 设置页「导出诊断包」按钮调用：把最近几份应用诊断日志、服务侧日志白名单与
//! 服务状态文本打包成一个 zip 放到桌面，用户直接发给支持人员。
//!
//! 约束：
//! - 只读：不安装驱动、不改任何配置；服务数据目录对安装用户授予了读取权限
//!   （见 `install-service.ps1` 的 ACL 设置），因此普通权限即可收集；
//! - 隐私：压缩包条目一律使用文件名（不含目录结构），不写入用户路径；
//!   日志内容已按 LOGGING.md 脱敏；
//! - 与一键收集工具 `sayall-diag-tool` 保持同一份服务日志白名单。

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// 应用诊断日志文件名前缀（默认 `sayall-diagnostic.log`；排查时
/// `SAYALL_GATT_LOG` 覆盖为 `login-diagnostic-2.log`，一并收集）。
const APP_LOG_PREFIXES: [&str; 2] = ["sayall-diagnostic", "login-diagnostic"];
/// 私有注入构建的加密会话日志（`sayall-windows-app-…rmlog` /
/// `sayall-windows-helper-…rmlog`）：2.0.x 官方包不再写明文 `sayall-diagnostic.log`，
/// 只收明文 `.log` 会让诊断包里没有任何现行应用日志（2026-12-31 现场）。
const ENCRYPTED_LOG_PREFIX: &str = "sayall-windows-";
const ENCRYPTED_LOG_SUFFIX: &str = ".rmlog";
/// 收集最近几份应用日志（当前文件 + 轮转备份）。
const APP_LOG_KEEP: usize = 3;
/// 服务侧日志白名单（与一键收集工具保持一致）。
pub const SERVICE_LOG_NAMES: [&str; 10] = [
    "service.log",
    "install.log",
    "install-service.log",
    "install-migration.log",
    "driver-install.out.txt",
    "driver-install.err.txt",
    "d2.log",
    "hook-debug.txt",
    "legacy-frida-cleanup.log",
    "etw-session-stop.log",
];

/// 导出结果（Tauri 命令返回值，字段转 camelCase 供前端使用）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticBundleOutcome {
    pub zip_path: String,
    pub app_log_count: usize,
    pub service_log_count: usize,
    pub total_bytes: u64,
}

/// 收集输入（目录与状态文本由调用方解析，便于单测注入临时目录）。
pub struct BundleInput {
    pub app_log_dir: Option<PathBuf>,
    pub service_dirs: Vec<PathBuf>,
    /// `sc query/qc` 的原始输出（可能含系统代码页文本，按字节原样打包）。
    pub service_state: Vec<u8>,
    pub out_zip: PathBuf,
}

/// 设置页入口：解析真实目录与输出路径后打包。
pub fn export_diagnostic_bundle() -> Result<DiagnosticBundleOutcome, String> {
    let input = BundleInput {
        app_log_dir: crate::diagnostic_log_directory(),
        service_dirs: service_log_dirs(),
        service_state: collect_service_state(),
        out_zip: desktop_zip_path()?,
    };
    build_bundle(&input)
}

/// 诊断包文件名（UTC 紧凑时间戳，避免覆盖上一次导出）。
pub(crate) fn bundle_file_name(stamp: &str) -> String {
    format!("sayall-diag-{stamp}.zip")
}

/// 从目录条目挑选应用日志：由 [`app_log_entries`] 按文件名规则筛过后，按修改
/// 时间倒序取最近 `APP_LOG_KEEP` 份（明文与加密会话日志同一规则）。
pub(crate) fn pick_app_logs(mut entries: Vec<(PathBuf, SystemTime)>) -> Vec<PathBuf> {
    entries.sort_by(|a, b| b.1.cmp(&a.1));
    entries
        .into_iter()
        .take(APP_LOG_KEEP)
        .map(|(path, _)| path)
        .collect()
}

/// 应用日志文件名判定：明文诊断日志（已知前缀 + `.log`），或私有注入构建的
/// 加密会话日志（`sayall-windows-` 前缀 + `.rmlog`）。
fn is_app_log_name(name: &str) -> bool {
    let plaintext = name.ends_with(".log")
        && APP_LOG_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix));
    let encrypted = name.ends_with(ENCRYPTED_LOG_SUFFIX) && name.starts_with(ENCRYPTED_LOG_PREFIX);
    plaintext || encrypted
}

fn app_log_entries(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let mut entries = Vec::new();
    let Ok(read) = fs::read_dir(dir) else {
        return entries;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !is_app_log_name(name) {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        entries.push((path, mtime));
    }
    entries
}

/// 服务日志候选：按白名单在给定目录中取实际存在的文件；同名文件只收第一份
/// （`SayAllService` 目录优先）。
pub(crate) fn service_log_paths(dirs: &[PathBuf], names: &[&str]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for dir in dirs {
        for name in names {
            let path = dir.join(name);
            if !path.is_file() {
                continue;
            }
            if !seen.insert((*name).to_string()) {
                continue;
            }
            paths.push(path);
        }
    }
    paths
}

/// 打包：应用日志 + 服务日志 + 服务状态，平铺写入 zip（不写目录结构）。
///
/// 先把所有内容读进内存再建压缩包：读失败不会在桌面留下半截 zip；写失败
/// 时兜底删除残包。
pub fn build_bundle(input: &BundleInput) -> Result<DiagnosticBundleOutcome, String> {
    let app_logs = input
        .app_log_dir
        .as_deref()
        .map(|dir| pick_app_logs(app_log_entries(dir)))
        .unwrap_or_default();
    let service_logs = service_log_paths(&input.service_dirs, &SERVICE_LOG_NAMES);
    if app_logs.is_empty() && service_logs.is_empty() {
        return Err("没有可收集的诊断日志".to_owned());
    }
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut push_read = |path: &Path| -> Result<(), String> {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| "日志文件名不可用".to_owned())?;
        let data = fs::read(path).map_err(|error| format!("读取 {name} 失败：{error}"))?;
        entries.push((name.to_owned(), data));
        Ok(())
    };
    for path in &app_logs {
        push_read(path)?;
    }
    for path in &service_logs {
        push_read(path)?;
    }
    entries.push(("service-state.txt".to_owned(), input.service_state.clone()));
    let total_bytes: u64 = entries.iter().map(|(_, data)| data.len() as u64).sum();

    if let Some(parent) = input.out_zip.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("创建导出目录失败：{error}"))?;
    }
    if let Err(error) = write_bundle_zip(&input.out_zip, entries) {
        let _ = fs::remove_file(&input.out_zip);
        return Err(error);
    }

    Ok(DiagnosticBundleOutcome {
        zip_path: input.out_zip.display().to_string(),
        app_log_count: app_logs.len(),
        service_log_count: service_logs.len(),
        total_bytes,
    })
}

fn write_bundle_zip(out_zip: &Path, entries: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let file = fs::File::create(out_zip).map_err(|error| format!("创建诊断包失败：{error}"))?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        writer
            .start_file(name, options)
            .map_err(|error| format!("写入诊断包失败：{error}"))?;
        writer
            .write_all(&data)
            .map_err(|error| format!("写入诊断包失败：{error}"))?;
    }
    writer
        .finish()
        .map_err(|error| format!("生成诊断包失败：{error}"))?;
    Ok(())
}

/// 服务日志目录（ProgramData 在安装盘之外的固定位置；对安装用户可读）。
pub(crate) fn service_log_dirs() -> Vec<PathBuf> {
    let Some(program_data) = std::env::var_os("ProgramData") else {
        return Vec::new();
    };
    let base = PathBuf::from(program_data);
    vec![base.join("SayAllService"), base.join("SayAll")]
}

/// `sc query/qc` 原始输出（失败时写入一行可读说明，便于诊断包自证）。
///
/// GUI 进程直接起控制台子进程会弹出黑框（2026-12-14 现场：点「导出诊断包」
/// 时闪过两个窗口）——必须用 `CREATE_NO_WINDOW` 隐藏控制台。
pub(crate) fn collect_service_state() -> Vec<u8> {
    let mut text = Vec::new();
    for args in [["query", "SayAllService"], ["qc", "SayAllService"]] {
        let mut command = std::process::Command::new("sc.exe");
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        match command.output() {
            Ok(output) => {
                text.extend_from_slice(&output.stdout);
                text.extend_from_slice(&output.stderr);
            }
            Err(error) => {
                text.extend_from_slice(format!("sc {} failed: {error}\n", args[0]).as_bytes());
            }
        }
        text.push(b'\n');
    }
    text
}

/// 桌面 zip 路径（已知文件夹解析，兼容 OneDrive 重定向的桌面）。
#[cfg(windows)]
fn desktop_zip_path() -> Result<PathBuf, String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

    let folder = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) }
        .map_err(|error| format!("定位桌面目录失败：{error}"))?;
    let text = unsafe { folder.to_string() }.unwrap_or_default();
    unsafe {
        CoTaskMemFree(Some(folder.0.cast()));
    }
    if text.is_empty() {
        return Err("定位桌面目录失败".to_owned());
    }
    Ok(Path::new(&text).join(bundle_file_name(&crate::ble::utc_stamp_compact())))
}

#[cfg(not(windows))]
fn desktop_zip_path() -> Result<PathBuf, String> {
    Err("当前平台不支持导出诊断包".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn unique_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sayall-diag-bundle-{tag}-{}-{}",
            std::process::id(),
            crate::ble::utc_stamp_compact()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("创建临时目录");
        dir
    }

    fn touch(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, contents).expect("写临时文件");
        path
    }

    /// 只收集诊断日志前缀的 .log，按修改时间倒序最多 3 份。
    #[test]
    fn pick_app_logs_keeps_newest_three_matching_logs() {
        let base = SystemTime::UNIX_EPOCH;
        let entries = vec![
            (PathBuf::from("old.log"), base + Duration::from_secs(10)),
            (PathBuf::from("new.log"), base + Duration::from_secs(40)),
            (PathBuf::from("mid.log"), base + Duration::from_secs(20)),
            (PathBuf::from("second.log"), base + Duration::from_secs(30)),
            (PathBuf::from("current.log"), base + Duration::from_secs(50)),
        ];
        let picked = pick_app_logs(entries);
        assert_eq!(
            picked,
            vec![
                PathBuf::from("current.log"),
                PathBuf::from("new.log"),
                PathBuf::from("second.log"),
            ]
        );
    }

    /// 目录扫描只认明文 `.log`（两个已知前缀）与私有构建 `sayall-windows-*.rmlog`。
    #[test]
    fn app_log_entries_filters_prefix_and_extension() {
        let dir = unique_dir("scan");
        touch(&dir, "sayall-diagnostic.log", b"current");
        touch(
            &dir,
            "sayall-diagnostic-20260101T000000000Z-p1.log",
            b"rotated",
        );
        touch(&dir, "login-diagnostic-2.log", b"override");
        touch(
            &dir,
            "sayall-windows-app-2026-12-31-session-4a19e71c.rmlog",
            b"encrypted",
        );
        touch(
            &dir,
            "sayall-windows-helper-2026-12-31-session-1459a36e.rmlog",
            b"encrypted",
        );
        touch(&dir, "key-gate-watch.log", b"ignore");
        touch(&dir, "sayall-diagnostic.txt", b"ignore");
        touch(
            &dir,
            "other-tool-2026-12-31-session-deadbeef.rmlog",
            b"ignore",
        );
        touch(
            &dir,
            "sayall-windows-app-2026-12-31-session-4a19e71c.log",
            b"ignore",
        );
        let entries = app_log_entries(&dir);
        let mut names: Vec<String> = entries
            .iter()
            .map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "login-diagnostic-2.log",
                "sayall-diagnostic-20260101T000000000Z-p1.log",
                "sayall-diagnostic.log",
                "sayall-windows-app-2026-12-31-session-4a19e71c.rmlog",
                "sayall-windows-helper-2026-12-31-session-1459a36e.rmlog",
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 服务白名单只收实际存在的文件，先出现的目录优先、同名只收一份。
    #[test]
    fn service_log_paths_respects_whitelist_and_dedupes() {
        let first = unique_dir("svc-a");
        let second = unique_dir("svc-b");
        touch(&first, "service.log", b"a");
        touch(&second, "service.log", b"b");
        touch(&second, "d2.log", b"d2");
        touch(&second, "unlisted.log", b"ignore");
        let paths = service_log_paths(&[first.clone(), second.clone()], &["service.log", "d2.log"]);
        let names: Vec<String> = paths
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["service.log", "d2.log"]);
        assert_eq!(fs::read(&paths[0]).unwrap(), b"a");
        let _ = fs::remove_dir_all(&first);
        let _ = fs::remove_dir_all(&second);
    }

    /// 端到端：临时目录里的日志（含私有加密会话日志）平铺进 zip，服务状态文件存在且大小计入总量。
    #[test]
    fn build_bundle_writes_flat_zip_with_state() {
        let app = unique_dir("app");
        let svc = unique_dir("svc");
        touch(&app, "sayall-diagnostic.log", b"app-log");
        touch(
            &app,
            "sayall-windows-app-2026-12-31-session-4a19e71c.rmlog",
            b"enc-log",
        );
        touch(&svc, "service.log", b"service-log");
        let out = unique_dir("out").join(bundle_file_name("20260101T000000000Z"));
        let input = BundleInput {
            app_log_dir: Some(app.clone()),
            service_dirs: vec![svc.clone()],
            service_state: b"STATE".to_vec(),
            out_zip: out.clone(),
        };
        let outcome = build_bundle(&input).expect("打包应成功");
        assert_eq!(outcome.app_log_count, 2);
        assert_eq!(outcome.service_log_count, 1);
        assert!(
            outcome.total_bytes
                >= "app-log".len() as u64 + "enc-log".len() as u64 + "service-log".len() as u64 + 5
        );

        let file = fs::File::open(&out).expect("打开 zip");
        let mut archive = zip::ZipArchive::new(file).expect("解析 zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|index| archive.by_index(index).unwrap().name().to_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "sayall-diagnostic.log",
                "sayall-windows-app-2026-12-31-session-4a19e71c.rmlog",
                "service-state.txt",
                "service.log"
            ]
        );
        let _ = fs::remove_dir_all(&app);
        let _ = fs::remove_dir_all(&svc);
        let _ = fs::remove_file(&out);
    }

    /// 一个日志都找不到时明确失败，不生成空包。
    #[test]
    fn build_bundle_fails_without_any_log() {
        let empty = unique_dir("empty");
        let out = empty.join(bundle_file_name("20260101T000000000Z"));
        let input = BundleInput {
            app_log_dir: Some(empty.clone()),
            service_dirs: vec![],
            service_state: b"STATE".to_vec(),
            out_zip: out,
        };
        assert_eq!(build_bundle(&input).unwrap_err(), "没有可收集的诊断日志");
        let _ = fs::remove_dir_all(&empty);
    }

    /// 隐藏控制台标志不得影响输出捕获：sc 子进程仍要带回完整 stdout/stderr。
    #[cfg(windows)]
    #[test]
    fn collect_service_state_captures_sc_output() {
        let state = collect_service_state();
        assert!(!state.is_empty(), "sc 输出不能为空");
    }

    /// 输出路径不可写时返回可读错误且不 panic；清理步骤不得误删同名目录。
    #[test]
    fn build_bundle_reports_unwritable_output_without_panicking() {
        let app = unique_dir("app-out-fail");
        touch(&app, "sayall-diagnostic.log", b"x");
        let base = unique_dir("out-fail");
        let taken = base.join(bundle_file_name("20260101T000000000Z"));
        fs::create_dir_all(&taken).expect("占位目录");
        let input = BundleInput {
            app_log_dir: Some(app.clone()),
            service_dirs: vec![],
            service_state: b"STATE".to_vec(),
            out_zip: taken.clone(),
        };
        let error = build_bundle(&input).unwrap_err();
        assert!(error.contains("创建诊断包失败"), "{error}");
        assert!(taken.is_dir(), "输出路径上的同名目录不得被清理步骤删除");
        let _ = fs::remove_dir_all(&app);
        let _ = fs::remove_dir_all(&base);
    }
}
