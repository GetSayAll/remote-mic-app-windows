//! 中继管道公共件：token 读取/校验、当前用户 SID 的 pipe DACL、实例创建。
//!
//! 手机语音中继（`phone_hid`）与 RC003 ETW 中继（`bthport_etw_relay`）共用
//! 同一套安全边界：管道由中权限应用创建（DACL 只放本用户 + 系统/管理员），
//! 高权限服务反连并出示 `H` + 32 字节令牌；令牌文件由安装器写入受保护目录。

use std::os::windows::io::FromRawHandle;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::CreateNamedPipeW;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

pub const TOKEN_HELLO: u8 = b'H';
pub const TOKEN_LEN: usize = 32;
pub(crate) const DEFAULT_TOKEN_PATH: &str = r"C:\ProgramData\SayAllService\relay.token";
/// Pipe DACL 0x12019F：创建实例 + 读写数据 + 属性 + 读控制 + 同步。
const PIPE_INSTANCE_ACCESS: u32 = 0x0001_2019;
const FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;

/// Token file: 32 raw bytes or 64 hex characters (installer-provisioned).
pub fn parse_token(raw: &[u8]) -> Option<[u8; TOKEN_LEN]> {
    if raw.len() == TOKEN_LEN {
        let mut token = [0u8; TOKEN_LEN];
        token.copy_from_slice(raw);
        return Some(token);
    }
    let text = std::str::from_utf8(raw).ok()?.trim();
    if text.len() != TOKEN_LEN * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut token = [0u8; TOKEN_LEN];
    for (index, slot) in token.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(token)
}

pub fn read_token() -> Option<[u8; TOKEN_LEN]> {
    parse_token(&std::fs::read(DEFAULT_TOKEN_PATH).ok()?)
}

/// Current user SID string for the pipe DACL.
fn current_user_sid_string() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut size = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut size);
        let mut buffer = vec![0u8; size as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut _),
            size,
            &mut size,
        );
        let _ = CloseHandle(token);
        ok.ok()?;
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).ok()?;
        let value = text.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(text.0 as *mut _)));
        value
    }
}

pub(crate) struct PipeSecurity {
    descriptor: *mut core::ffi::c_void,
}

unsafe impl Send for PipeSecurity {}

impl PipeSecurity {
    pub(crate) fn build() -> Option<Self> {
        let sid = current_user_sid_string()?;
        let sddl = format!(
            "D:P(D;;GA;;;NU)(A;;GA;;;BA)(A;;GA;;;SY)(A;;0x{PIPE_INSTANCE_ACCESS:06X};;;{sid})"
        );
        Self::from_sddl(&sddl)
    }

    /// 允许本机已认证用户连接；调用方必须再用进程路径/哈希校验客户端。
    /// 供 SYSTEM 会话进程创建、普通用户会话应用连接的管道使用。
    pub(crate) fn build_authenticated() -> Option<Self> {
        Self::from_sddl("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)")
    }

    fn from_sddl(sddl: &str) -> Option<Self> {
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut descriptor = windows::Win32::Security::PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR::from_raw(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
            .ok()?;
        }
        Some(Self {
            descriptor: descriptor.0,
        })
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        if !self.descriptor.is_null() {
            unsafe { LocalFree(Some(HLOCAL(self.descriptor))) };
        }
    }
}

/// 创建一个双工字节管道实例（`name` 为完整 `\\.\pipe\...` 名称，唯一实例语义）。
pub(crate) fn create_pipe_instance(
    name: &str,
    security: &PipeSecurity,
) -> std::io::Result<std::fs::File> {
    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.descriptor,
        bInheritHandle: false.into(),
    };
    unsafe {
        let handle = CreateNamedPipeW(
            PCWSTR::from_raw(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAGS_AND_ATTRIBUTES(FIRST_PIPE_INSTANCE),
            windows::Win32::System::Pipes::PIPE_TYPE_BYTE
                | windows::Win32::System::Pipes::PIPE_READMODE_BYTE
                | windows::Win32::System::Pipes::PIPE_WAIT,
            2,
            // 4 KiB：ETW 记录（每次按键 down/up + 心跳）突发时不能靠 64 字节
            // 缓冲硬扛——真机门禁实测按键到动作可延迟数秒（写端阻塞在满缓冲）。
            4096,
            4096,
            0,
            Some(&attributes),
        );
        if handle.is_invalid() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(std::fs::File::from_raw_handle(handle.0 as _))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_accepts_hex_and_raw_forms() {
        let hex = "ab".repeat(TOKEN_LEN);
        assert_eq!(parse_token(hex.as_bytes()), Some([0xab; TOKEN_LEN]));
        let raw = vec![7u8; TOKEN_LEN];
        assert_eq!(parse_token(&raw), Some([7u8; TOKEN_LEN]));
        assert_eq!(parse_token(b"deadbeef"), None);
        assert_eq!(parse_token(b""), None);
        assert_eq!(parse_token("zz".repeat(TOKEN_LEN).as_bytes()), None);
    }
}
