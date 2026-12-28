//! VB-CABLE 安装检测（2026-12-10）。
//!
//! 与安装器共用同一判据：`SYSTEM\CurrentControlSet\Services\VBAudioVACMME`
//! 的 `DisplayName` 非空即视为已安装。端点是否出现由调用方另行判断——驱动装好
//! 但还没重启时，服务键已经存在、端点往往要重启后才出现，两者要分开表达。
//!
//! 2026-12-28：服务键存在、端点一直不出现时还要区分「本次开机内刚装、还没
//! 重启」与「已经完整重启过、端点仍没有」——后者是驱动没起来（客户现场：装好
//! 后完整重启两次仍无端点），界面要给重装指引，不能再叫用户重启。判据见
//! [`install_predates_boot`]。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::boot_type::BootType;

pub fn installed_from_display_name(display_name: &str) -> bool {
    !display_name.trim().is_empty()
}

/// 纯判据：服务键写入时间早于本次开机时间，且本次开机是完整启动。
///
/// 快速启动（hiberboot）/ 休眠恢复没有重新加载驱动，即便服务键写得早也仍按
/// 「还没重启」提示（从开始菜单「重启」即可）；开机时间或引导类型读不到时同样
/// 保守返回 false，界面退回旧文案。
pub fn install_predates_boot(
    key_written_at: Option<SystemTime>,
    boot_time: Option<SystemTime>,
    boot_type: BootType,
) -> bool {
    match (key_written_at, boot_time) {
        (Some(written), Some(boot)) => boot_type == BootType::Full && written < boot,
        _ => false,
    }
}

/// FILETIME（自 1601-01-01 UTC 起的 100ns 计数）→ SystemTime；早于 1970 或溢出
/// 的非法值返回 None。
pub fn system_time_from_filetime_ticks(ticks: u64) -> Option<SystemTime> {
    const UNIX_EPOCH_AS_FILETIME_TICKS: u64 = 116_444_736_000_000_000;
    let unix_ticks = ticks.checked_sub(UNIX_EPOCH_AS_FILETIME_TICKS)?;
    Some(UNIX_EPOCH + Duration::from_nanos(unix_ticks.checked_mul(100)?))
}

#[cfg(windows)]
pub fn service_installed() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };

    const SERVICE_KEY: &str = r"SYSTEM\CurrentControlSet\Services\VBAudioVACMME";
    let key: Vec<u16> = SERVICE_KEY
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let value: Vec<u16> = "DisplayName"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut buffer = [0u16; 512];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            // 与安装器 ReadRegStr 一致：REG_SZ / REG_EXPAND_SZ 都算已安装。
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if status != windows::Win32::Foundation::ERROR_SUCCESS || size <= 2 {
        return false;
    }
    let chars = (size as usize / 2).saturating_sub(1);
    installed_from_display_name(&String::from_utf16_lossy(&buffer[..chars]))
}

#[cfg(not(windows))]
pub fn service_installed() -> bool {
    false
}

/// VB-CABLE 服务键在本次开机前就已写好：装好后至少完整重启过一次。
/// 服务键不存在、读不到写入时间或本次开机不是完整启动时返回 false。
pub fn installed_before_current_boot() -> bool {
    #[cfg(windows)]
    {
        install_predates_boot(
            service_key_last_write_time(),
            crate::boot_type::boot_time(),
            crate::boot_type::boot_type(),
        )
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn service_key_last_write_time() -> Option<SystemTime> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryInfoKeyW, HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE,
    };

    const SERVICE_KEY: &str = r"SYSTEM\CurrentControlSet\Services\VBAudioVACMME";
    let key: Vec<u16> = SERVICE_KEY
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut handle = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            None,
            KEY_QUERY_VALUE,
            &mut handle,
        )
    } != ERROR_SUCCESS
    {
        return None;
    }
    let mut last_write = FILETIME::default();
    let status = unsafe {
        RegQueryInfoKeyW(
            handle,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&mut last_write),
        )
    };
    let _ = unsafe { RegCloseKey(handle) };
    if status != ERROR_SUCCESS {
        return None;
    }
    let ticks = ((last_write.dwHighDateTime as u64) << 32) | last_write.dwLowDateTime as u64;
    system_time_from_filetime_ticks(ticks)
}

#[cfg(test)]
mod tests {
    use super::{
        install_predates_boot, installed_from_display_name, system_time_from_filetime_ticks,
    };
    use crate::boot_type::BootType;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn display_name_presence_matches_installer_check() {
        assert!(installed_from_display_name("VB-Audio Virtual Cable"));
        assert!(installed_from_display_name(" VB-Audio Cable "));
        assert!(!installed_from_display_name(""));
        assert!(!installed_from_display_name("   "));
    }

    #[test]
    fn install_predates_boot_only_counts_full_boot_and_written_before_boot() {
        let boot = UNIX_EPOCH + Duration::from_secs(10_000);
        let before = UNIX_EPOCH + Duration::from_secs(9_000);
        let during = UNIX_EPOCH + Duration::from_secs(11_000);

        // 完整启动 + 服务键写得比开机早：已经重启过。
        assert!(install_predates_boot(
            Some(before),
            Some(boot),
            BootType::Full
        ));
        // 本次开机内刚装、还没重启：不算。
        assert!(!install_predates_boot(
            Some(during),
            Some(boot),
            BootType::Full
        ));
        // 快速启动 / 休眠恢复没有重新加载驱动：仍按「还没重启」处理。
        assert!(!install_predates_boot(
            Some(before),
            Some(boot),
            BootType::Hiberboot
        ));
        assert!(!install_predates_boot(
            Some(before),
            Some(boot),
            BootType::HibernateResume
        ));
        // 读不到引导类型 / 任一时间：保守退回旧文案。
        assert!(!install_predates_boot(
            Some(before),
            Some(boot),
            BootType::Unknown
        ));
        assert!(!install_predates_boot(None, Some(boot), BootType::Full));
        assert!(!install_predates_boot(Some(before), None, BootType::Full));
    }

    #[test]
    fn filetime_ticks_convert_to_system_time() {
        assert_eq!(
            system_time_from_filetime_ticks(116_444_736_000_000_000),
            Some(UNIX_EPOCH)
        );
        assert_eq!(
            system_time_from_filetime_ticks(116_444_736_000_000_000 + 10_000_000),
            Some(UNIX_EPOCH + Duration::from_secs(1))
        );
        assert_eq!(system_time_from_filetime_ticks(1), None);
    }
}
