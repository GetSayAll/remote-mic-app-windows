//! VB-CABLE 安装检测（2026-12-10）。
//!
//! 与安装器共用同一判据：`SYSTEM\CurrentControlSet\Services\VBAudioVACMME`
//! 的 `DisplayName` 非空即视为已安装。端点是否出现由调用方另行判断——驱动装好
//! 但还没重启时，服务键已经存在、端点往往要重启后才出现，两者要分开表达。

pub fn installed_from_display_name(display_name: &str) -> bool {
    !display_name.trim().is_empty()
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

#[cfg(test)]
mod tests {
    use super::installed_from_display_name;

    #[test]
    fn display_name_presence_matches_installer_check() {
        assert!(installed_from_display_name("VB-Audio Virtual Cable"));
        assert!(installed_from_display_name(" VB-Audio Cable "));
        assert!(!installed_from_display_name(""));
        assert!(!installed_from_display_name("   "));
    }
}
