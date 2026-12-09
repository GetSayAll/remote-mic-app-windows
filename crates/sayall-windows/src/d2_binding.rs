//! RC003 D2（键盘子设备改绑 HID-compliant）的生命周期守卫。
//!
//! 背景与真机证据见 `docs/investigations/2026-12-09-rc003-double-fire-prior-art.md`
//! §4.3/§4.6：改绑后原生按键消失，且改绑状态跨进程/重启保留；如果 SayAll
//! 没有在跑（退出/崩溃/未登录），遥弓器会变成死键。本模块只由机器级采集器
//! （`sayall-bth-etw-collector`，SYSTEM/提权）使用：
//!
//! - 应用中继在线（attached）且 D2 意图存在 → 改绑到 `input.inf`；
//! - 应用退出/崩溃/断开，或意图消失 → 恢复 `keyboard.inf`；
//! - 改绑前先写状态标记；进程崩溃后下一次启动看到标记会先恢复键盘再工作
//!   （fail-open）。
//!
//! 状态标记只在 ProgramData 本地使用；设备实例 ID 含蓝牙地址，对外事件
//! 一律经 [`mask_instance`] 脱敏。

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// RC003 键盘子设备的实例 ID 特征（VID 0127 / PID 32B8，与门控脚本同源）。
pub const RC003_KEYBOARD_INSTANCE_MARKER: &str = "VID&012717_PID&32B8";

/// 失败后的重试间隔（改绑/恢复都会重置设备，不能高频重试）。
pub const DEFAULT_RETRY: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallOutcome {
    pub need_reboot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardBinding {
    /// 键盘节点由 kbdhid 正常交付（默认、fail-open 目标态）。
    Native,
    /// 键盘节点已改绑 HID-compliant（原生按键不再交付）。
    Generic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    Noop,
    Rebind,
    Restore,
}

/// 纯决策：只有「应用在线且明确请求 D2」才保持改绑，其余全部回原生。
pub fn guard_action(intent: bool, attached: bool, binding: GuardBinding) -> GuardAction {
    match binding {
        GuardBinding::Native if intent && attached => GuardAction::Rebind,
        GuardBinding::Generic if !(intent && attached) => GuardAction::Restore,
        _ => GuardAction::Noop,
    }
}

/// 驱动改绑后端。生产实现是 SetupAPI；测试与 dry-run 用内存/日志实现。
pub trait BindingBackend {
    fn find(&mut self) -> Option<String>;
    fn install_generic(&mut self, instance: &str) -> Result<InstallOutcome, String>;
    fn install_keyboard(&mut self, instance: &str) -> Result<InstallOutcome, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardEvent {
    RebindStarting,
    Rebound { instance: String },
    RebindFailed { reason: String },
    Restored { instance: String },
    RestoreFailed { reason: String },
    DeviceMissing,
}

/// 驱动改绑守卫。`marker` 是本地状态文件：存在 = 设备可能处于改绑态。
pub struct D2Guard {
    backend: Box<dyn BindingBackend>,
    marker: PathBuf,
    binding: GuardBinding,
    instance: Option<String>,
    next_retry: Option<Instant>,
    missing_reported: bool,
    retry: Duration,
}

impl D2Guard {
    pub fn new(backend: Box<dyn BindingBackend>, marker: PathBuf) -> Self {
        // 有标记就按「可能已改绑」处理；若设备其实还是键盘，下一次 tick 的
        // 恢复动作会幂等重装 keyboard.inf 并清掉标记。
        let binding = if marker.exists() {
            GuardBinding::Generic
        } else {
            GuardBinding::Native
        };
        Self {
            backend,
            marker,
            binding,
            instance: None,
            next_retry: None,
            missing_reported: false,
            retry: DEFAULT_RETRY,
        }
    }

    pub fn binding(&self) -> GuardBinding {
        self.binding
    }

    /// 采集器每拍调用。`intent` = D2 意图文件存在；`attached` = 应用中继在线。
    pub fn tick(&mut self, intent: bool, attached: bool, now: Instant) -> Vec<GuardEvent> {
        let mut events = Vec::new();
        if self.next_retry.is_some_and(|deadline| now < deadline) {
            return events;
        }
        match guard_action(intent, attached, self.binding) {
            GuardAction::Noop => {
                // 改绑失败/放弃后残留的标记：回到原生且当前无需改绑时清掉。
                if self.binding == GuardBinding::Native && self.marker.exists() {
                    let _ = fs::remove_file(&self.marker);
                }
            }
            GuardAction::Rebind => {
                let Some(instance) = self.ensure_instance(&mut events) else {
                    return events;
                };
                if let Err(reason) = self.write_marker() {
                    events.push(GuardEvent::RebindFailed { reason });
                    self.backoff(now);
                    return events;
                }
                events.push(GuardEvent::RebindStarting);
                match self.backend.install_generic(&instance) {
                    Ok(_) => {
                        self.binding = GuardBinding::Generic;
                        self.missing_reported = false;
                        events.push(GuardEvent::Rebound {
                            instance: mask_instance(&instance),
                        });
                    }
                    Err(reason) => {
                        self.instance = None;
                        events.push(GuardEvent::RebindFailed { reason });
                        self.backoff(now);
                    }
                }
            }
            GuardAction::Restore => {
                let Some(instance) = self.ensure_instance(&mut events) else {
                    return events;
                };
                match self.backend.install_keyboard(&instance) {
                    Ok(_) => {
                        self.binding = GuardBinding::Native;
                        let _ = fs::remove_file(&self.marker);
                        events.push(GuardEvent::Restored {
                            instance: mask_instance(&instance),
                        });
                    }
                    Err(reason) => {
                        self.instance = None;
                        events.push(GuardEvent::RestoreFailed { reason });
                        self.backoff(now);
                    }
                }
            }
        }
        events
    }

    /// 服务停止 / 看守退出：无条件尝试恢复键盘，避免把改绑态留到下次开机。
    pub fn shutdown(&mut self) -> Vec<GuardEvent> {
        let mut events = Vec::new();
        if self.binding != GuardBinding::Generic {
            return events;
        }
        let Some(instance) = self.ensure_instance(&mut events) else {
            return events;
        };
        match self.backend.install_keyboard(&instance) {
            Ok(_) => {
                self.binding = GuardBinding::Native;
                let _ = fs::remove_file(&self.marker);
                events.push(GuardEvent::Restored {
                    instance: mask_instance(&instance),
                });
            }
            Err(reason) => events.push(GuardEvent::RestoreFailed { reason }),
        }
        events
    }

    fn ensure_instance(&mut self, events: &mut Vec<GuardEvent>) -> Option<String> {
        if let Some(instance) = &self.instance {
            return Some(instance.clone());
        }
        match self.backend.find() {
            Some(instance) => {
                self.instance = Some(instance.clone());
                self.missing_reported = false;
                Some(instance)
            }
            None => {
                if !self.missing_reported {
                    self.missing_reported = true;
                    events.push(GuardEvent::DeviceMissing);
                }
                None
            }
        }
    }

    fn write_marker(&self) -> Result<(), String> {
        if let Some(parent) = self.marker.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("marker_dir: {error}"))?;
        }
        fs::write(&self.marker, b"1").map_err(|error| format!("marker_write: {error}"))
    }

    fn backoff(&mut self, now: Instant) {
        self.next_retry = Some(now + self.retry);
    }
}

/// 把实例 ID 中的 12 位蓝牙地址替换为 `<addr>`（日志/事件禁止明文地址）。
pub fn mask_instance(instance: &str) -> String {
    let chars: Vec<char> = instance.chars().collect();
    let mut out = String::with_capacity(instance.len());
    let mut index = 0;
    while index < chars.len() {
        let is_address = chars[index] == '\\'
            && index >= 13
            && chars[index - 13] == '_'
            && chars[index - 12..index]
                .iter()
                .all(|value| value.is_ascii_hexdigit());
        if is_address {
            for _ in 0..12 {
                out.pop();
            }
            out.push_str("<addr>\\");
            index += 1;
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

/// 生产意图通道：应用进程持有、按 PID 命名的意图管道。
///
/// 采集器按前缀发现管道、用 `relay.allow`（路径 + SHA-256）校验属主进程，
/// 只有校验通过的管道存在期间才保持 D2 改绑；应用退出/崩溃 → 管道关闭 →
/// 恢复键盘。原型时期的 `d2.intent` 文件已废弃（启动时清理）。
pub const INTENT_PIPE_NAME_PREFIX: &str = r"\\.\pipe\SayAll.Rc003D2Intent.v1.";

/// 客户端（采集器）在连接后必须读到的握手行，用于确认协议而不是同名管道。
pub const INTENT_GREETING: &[u8] = b"SayAllD2Intent/1\n";

/// 原型门控：D2 意图开关（设置页接线前由环境变量触发）。
pub fn intent_requested() -> bool {
    std::env::var("SAYALL_RC003_ETW_ORDINARY").is_ok_and(|value| value == "1")
}

/// 清理原型遗留的意图文件（文件已被管道取代）。返回是否真的删除了文件。
pub fn clear_legacy_intent_file() -> bool {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let intent = PathBuf::from(local).join("SayAll").join("d2.intent");
    intent.exists() && fs::remove_file(&intent).is_ok()
}

/// 应用侧：启动意图管道服务器（进程生命周期，一旦启动不再停止）。
///
/// 第一条实例同步创建，创建失败会返回错误；后台线程负责接受采集器连接、
/// 发握手行并在客户端断开后重建实例（采集器重启后可重连）。
#[cfg(windows)]
pub fn start_intent_server() -> Result<(), String> {
    let name = format!("{INTENT_PIPE_NAME_PREFIX}{}", std::process::id());
    let first = create_intent_pipe(&name)?;
    // HANDLE 是裸指针、不实现 Send：把句柄值当 usize 传进线程。
    let raw = first.0 as usize;
    std::thread::Builder::new()
        .name("d2-intent-pipe".to_owned())
        .spawn(move || intent_server_loop(name, raw))
        .map_err(|error| format!("spawn: {error}"))?;
    Ok(())
}

#[cfg(windows)]
fn create_intent_pipe(name: &str) -> Result<windows::Win32::Foundation::HANDLE, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows::Win32::System::Pipes::{
        CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            64,
            64,
            0,
            None,
        )
    };
    if handle.is_invalid() {
        Err(format!(
            "CreateNamedPipe: {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(handle)
    }
}

#[cfg(windows)]
fn intent_server_loop(name: String, raw: usize) {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::WriteFile;
    use windows::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe, PeekNamedPipe};
    let mut handle = HANDLE(raw as *mut std::ffi::c_void);
    // HRESULT_FROM_WIN32(ERROR_PIPE_CONNECTED=535)：客户端在 ConnectNamedPipe 前
    // 已连上，属于正常路径。
    const HR_PIPE_CONNECTED: i32 = 0x8007_0217u32 as i32;
    loop {
        match unsafe { ConnectNamedPipe(handle, None) } {
            Ok(()) => {}
            Err(error) if error.code().0 == HR_PIPE_CONNECTED => {}
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                handle = wait_pipe(&name);
                continue;
            }
        }
        unsafe {
            let _ = WriteFile(handle, Some(INTENT_GREETING), None, None);
        }
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if unsafe { PeekNamedPipe(handle, None, 0, None, None, None) }.is_err() {
                break;
            }
        }
        unsafe {
            let _ = DisconnectNamedPipe(handle);
            let _ = CloseHandle(handle);
        }
        handle = wait_pipe(&name);
    }
}

#[cfg(windows)]
fn wait_pipe(name: &str) -> windows::Win32::Foundation::HANDLE {
    loop {
        match create_intent_pipe(name) {
            Ok(handle) => return handle,
            Err(_) => std::thread::sleep(Duration::from_secs(1)),
        }
    }
}

/// 采集器侧：已校验属主的意图连接；断开后 `alive()` 变 false。
#[cfg(windows)]
pub struct IntentLink {
    file: std::fs::File,
    pid: u32,
}

#[cfg(windows)]
impl IntentLink {
    pub fn open(pid: u32) -> Result<Self, String> {
        use std::io::Read;
        let name = format!("{INTENT_PIPE_NAME_PREFIX}{pid}");
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .map_err(|error| format!("open: {error}"))?;
        let mut greeting = [0u8; INTENT_GREETING.len()];
        file.read_exact(&mut greeting)
            .map_err(|error| format!("greeting: {error}"))?;
        if greeting != INTENT_GREETING {
            return Err("greeting_mismatch".to_owned());
        }
        Ok(Self { file, pid })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// 服务器进程退出/管道断开时返回 false。
    pub fn alive(&self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Pipes::PeekNamedPipe;
        let handle = HANDLE(self.file.as_raw_handle() as *mut std::ffi::c_void);
        unsafe { PeekNamedPipe(handle, None, 0, None, None, None) }.is_ok()
    }
}

/// dry-run 后端：只走状态机与日志，不触碰真实设备（无管理员时自测用）。
pub struct DryRunBackend;

impl BindingBackend for DryRunBackend {
    fn find(&mut self) -> Option<String> {
        Some(r"HID\VID&012717_PID&32B8&MI_01\dry-run".to_owned())
    }

    fn install_generic(&mut self, _instance: &str) -> Result<InstallOutcome, String> {
        Ok(InstallOutcome { need_reboot: false })
    }

    fn install_keyboard(&mut self, _instance: &str) -> Result<InstallOutcome, String> {
        Ok(InstallOutcome { need_reboot: false })
    }
}

#[cfg(windows)]
pub use setupapi::SetupApiBackend;

#[cfg(windows)]
mod setupapi {
    use super::{mask_instance, BindingBackend, InstallOutcome, RC003_KEYBOARD_INSTANCE_MARKER};
    use windows::core::{BOOL, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        DiInstallDevice, SetupDiBuildDriverInfoList, SetupDiDestroyDeviceInfoList,
        SetupDiEnumDeviceInfo, SetupDiEnumDriverInfoW, SetupDiGetClassDevsW,
        SetupDiGetDeviceInstanceIdW, SetupDiGetDriverInfoDetailW, DIGCF_ALLCLASSES, DIGCF_PRESENT,
        DIINSTALLDEVICE_FLAGS, HDEVINFO, SETUP_DI_DRIVER_TYPE, SP_DEVINFO_DATA,
        SP_DRVINFO_DATA_V2_W, SP_DRVINFO_DETAIL_DATA_W,
    };

    /// 本机实测：2 = 类驱动列表（keyboard.inf + input.inf）；兼容列表（1）为空。
    /// windows crate 的 `SPDIT_CLASSDRIVER` 常量与实测不符，不能直接用。
    const SPDIT_CLASSDRIVER_EMPIRICAL: SETUP_DI_DRIVER_TYPE = SETUP_DI_DRIVER_TYPE(2);

    /// 真机验证过的 SetupAPI 流程（移植自 `.build/phase-g-20261209/` 的 spike）。
    pub struct SetupApiBackend;

    impl BindingBackend for SetupApiBackend {
        fn find(&mut self) -> Option<String> {
            unsafe { find_rc003_keyboard() }
        }

        fn install_generic(&mut self, instance: &str) -> Result<InstallOutcome, String> {
            unsafe { install_driver(instance, true) }
        }

        fn install_keyboard(&mut self, instance: &str) -> Result<InstallOutcome, String> {
            unsafe { install_driver(instance, false) }
        }
    }

    struct DeviceSet(HDEVINFO);

    impl Drop for DeviceSet {
        fn drop(&mut self) {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    fn wide_to_string(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }

    unsafe fn enumerate_instance_ids(set: HDEVINFO) -> Vec<String> {
        let mut ids = Vec::new();
        let mut index = 0u32;
        loop {
            let mut info = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(set, index, &mut info).is_err() {
                break;
            }
            let mut buffer = [0u16; 512];
            let mut required = 0u32;
            if SetupDiGetDeviceInstanceIdW(set, &info, Some(&mut buffer), Some(&mut required))
                .is_ok()
            {
                ids.push(wide_to_string(&buffer));
            }
            index += 1;
        }
        ids
    }

    pub unsafe fn find_rc003_keyboard() -> Option<String> {
        let set =
            SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES)
                .ok()?;
        let set = DeviceSet(set);
        enumerate_instance_ids(set.0).into_iter().find(|id| {
            id.to_ascii_uppercase()
                .contains(RC003_KEYBOARD_INSTANCE_MARKER)
        })
    }

    unsafe fn open_device(instance: &str) -> Result<(DeviceSet, SP_DEVINFO_DATA), String> {
        let set =
            SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_ALLCLASSES)
                .map_err(|error| format!("SetupDiGetClassDevs: {error}"))?;
        let set = DeviceSet(set);
        let mut index = 0u32;
        loop {
            let mut info = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(set.0, index, &mut info).is_err() {
                break;
            }
            let mut buffer = [0u16; 512];
            let mut required = 0u32;
            if SetupDiGetDeviceInstanceIdW(set.0, &info, Some(&mut buffer), Some(&mut required))
                .is_ok()
                && wide_to_string(&buffer).eq_ignore_ascii_case(instance)
            {
                return Ok((set, info));
            }
            index += 1;
        }
        Err(format!(
            "device instance not found: {}",
            mask_instance(instance)
        ))
    }

    unsafe fn driver_inf_name(
        set: HDEVINFO,
        info: &SP_DEVINFO_DATA,
        data: &SP_DRVINFO_DATA_V2_W,
    ) -> Option<String> {
        let mut required = 0u32;
        let _ = SetupDiGetDriverInfoDetailW(set, Some(info), data, None, 0, Some(&mut required));
        if required == 0 {
            return None;
        }
        let words = ((required as usize) + 7) / 8 + 1;
        let mut buffer = vec![0u64; words];
        let detail = buffer.as_mut_ptr() as *mut SP_DRVINFO_DETAIL_DATA_W;
        (*detail).cbSize = std::mem::size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32;
        SetupDiGetDriverInfoDetailW(set, Some(info), data, Some(detail), required, None).ok()?;
        let name = wide_to_string(&(*detail).InfFileName);
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    unsafe fn install_driver(instance: &str, generic: bool) -> Result<InstallOutcome, String> {
        let (set, mut info) = open_device(instance)?;
        SetupDiBuildDriverInfoList(set.0, Some(&mut info), SPDIT_CLASSDRIVER_EMPIRICAL)
            .map_err(|error| format!("SetupDiBuildDriverInfoList: {error}"))?;
        let mut index = 0u32;
        loop {
            let mut data = SP_DRVINFO_DATA_V2_W {
                cbSize: std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDriverInfoW(
                set.0,
                Some(&info),
                SPDIT_CLASSDRIVER_EMPIRICAL,
                index,
                &mut data,
            )
            .is_err()
            {
                break;
            }
            let inf = driver_inf_name(set.0, &info, &data).unwrap_or_default();
            let description = wide_to_string(&data.Description);
            let inf_lower = inf.to_ascii_lowercase();
            let matches = if generic {
                inf_lower.ends_with("input.inf")
                    || description.eq_ignore_ascii_case("HID-compliant device")
            } else {
                inf_lower.ends_with("keyboard.inf")
                    || description.eq_ignore_ascii_case("HID Keyboard Device")
            };
            if matches {
                let mut need_reboot = BOOL(0);
                DiInstallDevice(
                    None,
                    set.0,
                    &info,
                    Some(&data),
                    DIINSTALLDEVICE_FLAGS(0),
                    Some(&mut need_reboot),
                )
                .map_err(|error| format!("DiInstallDevice: {error}"))?;
                return Ok(InstallOutcome {
                    need_reboot: need_reboot.as_bool(),
                });
            }
            index += 1;
        }
        Err(format!("target driver not found (generic={generic})"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 真实硬件诊断（不安装，只枚举）：需要 RC003 在场。
        /// 运行：`cargo test -p sayall-windows --lib d2_binding::setupapi -- --ignored`
        #[test]
        #[ignore = "需要目标机器上的 RC003 键盘子设备"]
        fn finds_real_rc003_and_class_driver_list() {
            unsafe {
                let instance = find_rc003_keyboard().expect("RC003 键盘子设备不在场");
                let (set, mut info) = open_device(&instance).expect("open device");
                SetupDiBuildDriverInfoList(set.0, Some(&mut info), SPDIT_CLASSDRIVER_EMPIRICAL)
                    .expect("build driver list");
                let mut infs = Vec::new();
                let mut index = 0u32;
                loop {
                    let mut data = SP_DRVINFO_DATA_V2_W {
                        cbSize: std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                        ..Default::default()
                    };
                    if SetupDiEnumDriverInfoW(
                        set.0,
                        Some(&info),
                        SPDIT_CLASSDRIVER_EMPIRICAL,
                        index,
                        &mut data,
                    )
                    .is_err()
                    {
                        break;
                    }
                    if let Some(inf) = driver_inf_name(set.0, &info, &data) {
                        infs.push(inf.to_ascii_lowercase());
                    }
                    index += 1;
                }
                assert!(
                    infs.iter().any(|inf| inf.ends_with("keyboard.inf")),
                    "class driver list: {infs:?}"
                );
                assert!(
                    infs.iter().any(|inf| inf.ends_with("input.inf")),
                    "class driver list: {infs:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// 意图管道握手 + 客户端断开后重连（采集器重启场景）。
    #[cfg(windows)]
    #[test]
    fn intent_pipe_handshake_and_reconnect() {
        start_intent_server().expect("start intent server");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut link = loop {
            match IntentLink::open(std::process::id()) {
                Ok(link) => break link,
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => panic!("open intent pipe: {error}"),
            }
        };
        assert!(link.alive());
        assert_eq!(link.pid(), std::process::id());
        drop(link);

        let deadline = Instant::now() + Duration::from_secs(3);
        let link = loop {
            match IntentLink::open(std::process::id()) {
                Ok(link) => break link,
                Err(_) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => panic!("reopen intent pipe: {error}"),
            }
        };
        assert!(link.alive());
    }

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    fn temp_marker() -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("sayall-d2-test-{}-{id}.state", std::process::id()))
    }

    struct FakeBackend {
        found: bool,
        generic_ok: bool,
        keyboard_ok: bool,
        calls: Vec<&'static str>,
    }

    impl FakeBackend {
        fn ok() -> Self {
            Self {
                found: true,
                generic_ok: true,
                keyboard_ok: true,
                calls: Vec::new(),
            }
        }
    }

    impl BindingBackend for FakeBackend {
        fn find(&mut self) -> Option<String> {
            if self.found {
                Some(r"HID\VID&012717_PID&32B8_REV_0001_C05D39C2D9DB\demo".to_owned())
            } else {
                None
            }
        }

        fn install_generic(&mut self, _instance: &str) -> Result<InstallOutcome, String> {
            self.calls.push("generic");
            if self.generic_ok {
                Ok(InstallOutcome { need_reboot: false })
            } else {
                Err("denied".to_owned())
            }
        }

        fn install_keyboard(&mut self, _instance: &str) -> Result<InstallOutcome, String> {
            self.calls.push("keyboard");
            if self.keyboard_ok {
                Ok(InstallOutcome { need_reboot: false })
            } else {
                Err("denied".to_owned())
            }
        }
    }

    #[test]
    fn action_requires_intent_and_attachment() {
        assert_eq!(
            guard_action(true, true, GuardBinding::Native),
            GuardAction::Rebind
        );
        assert_eq!(
            guard_action(true, false, GuardBinding::Native),
            GuardAction::Noop
        );
        assert_eq!(
            guard_action(false, true, GuardBinding::Native),
            GuardAction::Noop
        );
        assert_eq!(
            guard_action(true, true, GuardBinding::Generic),
            GuardAction::Noop
        );
        assert_eq!(
            guard_action(false, true, GuardBinding::Generic),
            GuardAction::Restore
        );
        assert_eq!(
            guard_action(true, false, GuardBinding::Generic),
            GuardAction::Restore
        );
    }

    #[test]
    fn rebinds_when_attached_and_restores_on_detach() {
        let marker = temp_marker();
        let mut guard = D2Guard::new(Box::new(FakeBackend::ok()), marker.clone());

        let now = Instant::now();
        assert!(guard.tick(false, false, now).is_empty());
        assert!(guard.tick(true, false, now).is_empty());
        let events = guard.tick(true, true, now);
        assert!(matches!(
            events.as_slice(),
            [GuardEvent::RebindStarting, GuardEvent::Rebound { .. }]
        ));
        assert_eq!(guard.binding(), GuardBinding::Generic);
        assert!(marker.exists(), "改绑前必须写状态标记");

        assert!(guard
            .tick(true, true, now + Duration::from_secs(1))
            .is_empty());
        let events = guard.tick(true, false, now + Duration::from_secs(2));
        assert!(matches!(events.as_slice(), [GuardEvent::Restored { .. }]));
        assert_eq!(guard.binding(), GuardBinding::Native);
        assert!(!marker.exists(), "恢复成功后必须清掉标记");
    }

    #[test]
    fn startup_with_marker_restores_native_fail_open() {
        let marker = temp_marker();
        fs::write(&marker, b"1").unwrap();
        let mut guard = D2Guard::new(Box::new(FakeBackend::ok()), marker.clone());
        assert_eq!(guard.binding(), GuardBinding::Generic);

        let now = Instant::now();
        let events = guard.tick(false, false, now);
        assert!(matches!(events.as_slice(), [GuardEvent::Restored { .. }]));
        assert_eq!(guard.binding(), GuardBinding::Native);
        assert!(!marker.exists());

        // 应用已在线且仍想 D2：保留改绑，不回原生。
        fs::write(&marker, b"1").unwrap();
        let mut guard = D2Guard::new(Box::new(FakeBackend::ok()), marker.clone());
        assert!(guard.tick(true, true, now).is_empty());
        assert_eq!(guard.binding(), GuardBinding::Generic);
        let _ = fs::remove_file(&marker);
    }

    #[test]
    fn failed_rebind_keeps_native_and_backs_off() {
        let marker = temp_marker();
        let backend = FakeBackend {
            generic_ok: false,
            ..FakeBackend::ok()
        };
        let mut guard = D2Guard::new(Box::new(backend), marker.clone());
        let now = Instant::now();
        let events = guard.tick(true, true, now);
        assert!(matches!(
            events.as_slice(),
            [GuardEvent::RebindStarting, GuardEvent::RebindFailed { .. }]
        ));
        assert_eq!(guard.binding(), GuardBinding::Native);

        // 退避期内不重试。
        assert!(guard
            .tick(true, true, now + Duration::from_secs(1))
            .is_empty());
        // 退避期满重试。
        let events = guard.tick(true, true, now + DEFAULT_RETRY + Duration::from_secs(1));
        assert!(matches!(events.first(), Some(GuardEvent::RebindStarting)));
        let _ = fs::remove_file(&marker);
    }

    #[test]
    fn missing_device_reported_once_and_retried() {
        let marker = temp_marker();
        let backend = FakeBackend {
            found: false,
            ..FakeBackend::ok()
        };
        let mut guard = D2Guard::new(Box::new(backend), marker.clone());
        let now = Instant::now();
        let events = guard.tick(true, true, now);
        assert_eq!(events, vec![GuardEvent::DeviceMissing]);
        assert!(guard
            .tick(true, true, now + Duration::from_secs(1))
            .is_empty());
        assert_eq!(guard.binding(), GuardBinding::Native);
        let _ = fs::remove_file(&marker);
    }

    #[test]
    fn mask_instance_hides_bluetooth_address() {
        let instance = r"HID\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_C05D39C2D9DB\A&1518333&3&0000";
        let masked = mask_instance(instance);
        assert!(!masked.contains("C05D39C2D9DB"), "{masked}");
        assert!(masked.contains("<addr>"), "{masked}");
        assert!(masked.ends_with(r"\A&1518333&3&0000"), "{masked}");
    }
}
