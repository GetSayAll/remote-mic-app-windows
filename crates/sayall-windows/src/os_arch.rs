//! 本机的**原生**系统架构（不是本进程的仿真架构）。
//!
//! 为什么单独有这个模块：x64 程序在 ARM64 Windows 上以仿真方式运行，凡是"看自己"的办法
//! 都会给出误导性的答案——`std::env::consts::ARCH` 是**编译期**常量（x64 构建永远是
//! `x86_64`），`PROCESSOR_ARCHITECTURE` 环境变量同样报 `AMD64`。诊断日志需要记录
//! 真实的系统架构，才能区分"x64 主机"与"ARM64 主机上的仿真运行"。
//!
//! 取值口径：`IsWow64Process2` 的 `nativeMachine`（Windows 10 1709+；本产品最低要求
//! build 17763，故正常情况下一定可用）。调用失败时归 `Unknown`，调用方按"维持现状"处理
//! （即沿用 x64 路径），不因为一次探测失败就把功能判死。
//!
//! 判定逻辑是纯函数（不碰 API），因此即使手头没有 ARM64 机器，也能在 CI 里把每种取值钉住。

use std::fmt;

/// `IMAGE_FILE_MACHINE_AMD64`（PE 头里的 machine 值，x64）。
pub const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
/// `IMAGE_FILE_MACHINE_ARM64`（PE 头里的 machine 值，ARM64）。
pub const IMAGE_FILE_MACHINE_ARM64: u16 = 0xAA64;

/// 本机原生架构。只区分本产品会分发载荷的两种，其余归 `Other`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeArch {
    X64,
    Arm64,
    /// 明确不是 x64 / ARM64 的原生架构（如 32 位 ARM、x86 系统）。
    Other,
    /// 探测失败：不知道，不据此否定任何能力。
    Unknown,
}

impl NativeArch {
    /// 对外（结构化日志与界面契约）的名字。`Other` 与 `Unknown` 都写 `unknown`：
    /// 对用户与前端而言两者是同一件事——"没识别出受支持的架构"。
    pub const fn as_str(self) -> &'static str {
        match self {
            NativeArch::X64 => "x64",
            NativeArch::Arm64 => "arm64",
            NativeArch::Other | NativeArch::Unknown => "unknown",
        }
    }
}

impl fmt::Display for NativeArch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// `IMAGE_FILE_MACHINE_*` → 原生架构（纯函数）。
pub const fn classify_native_machine(machine: u16) -> NativeArch {
    match machine {
        IMAGE_FILE_MACHINE_AMD64 => NativeArch::X64,
        IMAGE_FILE_MACHINE_ARM64 => NativeArch::Arm64,
        _ => NativeArch::Other,
    }
}

/// 本机原生架构。
#[cfg(windows)]
pub fn native_arch() -> NativeArch {
    use windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE;
    use windows::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};

    let mut process_machine = IMAGE_FILE_MACHINE::default();
    let mut native_machine = IMAGE_FILE_MACHINE::default();
    // 只读这两个出参；它们无副作用，进程句柄是伪句柄（不需要关闭）。
    let probed = unsafe {
        IsWow64Process2(
            GetCurrentProcess(),
            &mut process_machine,
            Some(&mut native_machine),
        )
    };
    match probed {
        Ok(()) => classify_native_machine(native_machine.0),
        Err(_) => NativeArch::Unknown,
    }
}

#[cfg(not(windows))]
pub fn native_arch() -> NativeArch {
    NativeArch::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_the_two_payload_arches() {
        assert_eq!(classify_native_machine(0x8664), NativeArch::X64);
        assert_eq!(classify_native_machine(0xAA64), NativeArch::Arm64);
        assert_eq!(classify_native_machine(0x014C), NativeArch::Other);
        assert_eq!(classify_native_machine(0x0000), NativeArch::Other);
    }

    /// 名字是前端契约（`nativeArch: "x64" | "arm64" | "unknown"`），改动即破坏契约。
    #[test]
    fn names_match_the_frontend_contract() {
        assert_eq!(NativeArch::X64.as_str(), "x64");
        assert_eq!(NativeArch::Arm64.as_str(), "arm64");
        assert_eq!(NativeArch::Other.as_str(), "unknown");
        assert_eq!(NativeArch::Unknown.as_str(), "unknown");
    }

    /// 真实探测的不变量：能跑起本产品的 Windows 机器，原生架构必然是 x64 或 ARM64。
    ///
    /// 刻意**不**断言"等于编译架构"——x64 构建在 ARM64 机器上以仿真运行是本方案的常态，
    /// 那种断言会在 ARM64 机器上误报（正是 Issue #206 那类机器的形态）。
    #[test]
    fn real_probe_never_reports_an_unsupported_arch_on_windows() {
        if cfg!(windows) {
            let probed = native_arch();
            assert!(
                probed == NativeArch::X64 || probed == NativeArch::Arm64,
                "真实 Windows 机器应当探得到 x64 或 arm64，实际 {probed}"
            );
        }
    }
}
