//! Typeless 运行检测（只读进程名，不读路径、不读配置）。
//!
//! 用途：Typeless 与豆包 / Vokie 共用 **Right Alt**。Typeless 运行时若用户切到
//! 豆包，豆包收不到语音键；连接页和向导要像检测 Vokie 一样先提醒并阻断。
//!
//! 只使用 Toolhelp 进程快照的公开 API；绝不读取 Typeless 的私有配置、数据库、
//! 内存或协议，也不把进程路径写入日志。

/// 进程名是否就是 Typeless 主程序（不区分大小写；不做包含匹配，避免把
/// `TypelessHelper.exe` 之类的辅助进程误当成交互主程序）。
pub fn matches_typeless_process(name: &str) -> bool {
    name.eq_ignore_ascii_case("Typeless.exe")
}

#[cfg(windows)]
pub fn running() -> bool {
    crate::vokie::any_process_name_matches(matches_typeless_process)
}

#[cfg(not(windows))]
pub fn running() -> bool {
    false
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

    /// 真机取证（默认 `#[ignore]`，CI 不跑）：本机 Typeless 正在运行时必须命中。
    #[cfg(windows)]
    #[test]
    #[ignore = "真机取证：依赖本机实际运行的 Typeless"]
    fn detects_typeless_on_this_host() {
        assert!(running(), "本机没有检测到 Typeless.exe");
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
