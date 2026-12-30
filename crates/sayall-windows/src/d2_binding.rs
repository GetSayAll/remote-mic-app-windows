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

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::Arc;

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

/// 改绑后端。生产实现通过 SYSTEM 服务控制管道执行 SetupAPI；
/// dry-run/单元测试用内存实现。
pub trait BindingBackend {
    fn status(&mut self) -> Result<GuardBinding, String>;
    /// `target` = Some(12 位 BLE 地址) 时只改绑该设备；None = 沿用第一个匹配（v1 兼容）。
    fn rebind(&mut self, target: Option<u64>) -> Result<InstallOutcome, String>;
    fn restore(&mut self) -> Result<InstallOutcome, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardEvent {
    RebindStarting,
    Rebound,
    RebindFailed { reason: String },
    Restored,
    RestoreFailed { reason: String },
    DeviceMissing,
}

/// 改绑守卫：只有「意图 + 中继在线」才保持改绑；驱动操作与状态标记由后端
/// （SYSTEM 服务）负责，采集器不再直接调用 SetupAPI。
pub struct D2Guard {
    backend: Box<dyn BindingBackend>,
    binding: GuardBinding,
    next_retry: Option<Instant>,
    missing_reported: bool,
    retry: Duration,
}

impl D2Guard {
    /// `initial` 来自后端 `status()`（服务侧：有状态标记 = 可能已改绑）。
    pub fn new(backend: Box<dyn BindingBackend>, initial: GuardBinding) -> Self {
        Self {
            backend,
            binding: initial,
            next_retry: None,
            missing_reported: false,
            retry: DEFAULT_RETRY,
        }
    }

    pub fn binding(&self) -> GuardBinding {
        self.binding
    }

    /// 锁屏暂停期间与后端（服务标记）重新对齐本地绑定状态：服务看门狗可能
    /// 在设备回来时完成恢复，本地不能停留在旧的 `Generic`。
    pub fn resync(&mut self) {
        if let Ok(binding) = self.backend.status() {
            self.binding = binding;
        }
    }

    /// 目标切换：旧目标恢复失败（设备不在场，服务保留标记）时也必须按
    /// “未改绑”继续——下一拍按新目标请求重绑，切换由服务内部完成
    ///（先恢复旧目标再绑新目标）。
    pub fn reset_binding(&mut self) {
        self.binding = GuardBinding::Native;
        self.next_retry = None;
        self.missing_reported = false;
    }

    /// 采集器每拍调用。`intent` = 意图管道存活（且目标可用）；`attached` = 应用中继在线。
    pub fn tick(
        &mut self,
        intent: bool,
        attached: bool,
        target: Option<u64>,
        now: Instant,
    ) -> Vec<GuardEvent> {
        let mut events = Vec::new();
        if self.next_retry.is_some_and(|deadline| now < deadline) {
            return events;
        }
        match guard_action(intent, attached, self.binding) {
            GuardAction::Noop => {}
            GuardAction::Rebind => {
                events.push(GuardEvent::RebindStarting);
                match self.backend.rebind(target) {
                    Ok(_) => {
                        self.binding = GuardBinding::Generic;
                        self.missing_reported = false;
                        events.push(GuardEvent::Rebound);
                    }
                    Err(reason) => self.push_failure(&mut events, true, reason, now),
                }
            }
            GuardAction::Restore => match self.backend.restore() {
                Ok(_) => {
                    self.binding = GuardBinding::Native;
                    self.missing_reported = false;
                    events.push(GuardEvent::Restored);
                }
                Err(reason) => self.push_failure(&mut events, false, reason, now),
            },
        }
        events
    }

    /// 看守退出：尝试恢复键盘（服务停机路径也会自行恢复，双保险）。
    pub fn shutdown(&mut self) -> Vec<GuardEvent> {
        if self.binding != GuardBinding::Generic {
            return Vec::new();
        }
        match self.backend.restore() {
            Ok(_) => {
                self.binding = GuardBinding::Native;
                vec![GuardEvent::Restored]
            }
            Err(reason) => vec![GuardEvent::RestoreFailed { reason }],
        }
    }

    fn push_failure(
        &mut self,
        events: &mut Vec<GuardEvent>,
        rebind: bool,
        reason: String,
        now: Instant,
    ) {
        if reason == "device_missing" {
            if !self.missing_reported {
                self.missing_reported = true;
                events.push(GuardEvent::DeviceMissing);
            }
        } else if rebind {
            events.push(GuardEvent::RebindFailed { reason });
        } else {
            events.push(GuardEvent::RestoreFailed { reason });
        }
        self.backoff(now);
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
/// 恢复键盘。v1 常开（无用户开关）；原型时期的 `d2.intent` 文件已废弃。
pub const INTENT_PIPE_NAME_PREFIX: &str = r"\\.\pipe\SayAll.Rc003D2Intent.v1.";

/// 客户端（采集器）在连接后必须读到的握手行，用于确认协议而不是同名管道。
pub const INTENT_GREETING: &[u8] = b"SayAllD2Intent/1\n";

/// v2 握手：第一行同上版本号，第二行 `addr=<12 位 HEX>` 或 `addr=`（应用未连接）。
pub const INTENT_GREETING_V2: &[u8] = b"SayAllD2Intent/2\n";
/// v3 握手：`d2=<改绑目标/空>` 与 `cast=<Chromecast 连接过滤目标/空>` 两行。
pub const INTENT_GREETING_V3: &[u8] = b"SayAllD2Intent/3\n";
/// v4 握手：`d2` / 逗号分隔的全部 Chromecast 地址 / 逗号分隔的全部在线遥控器地址。
/// 多遥控器同连时采集器必须放行所有在线遥控器的连接帧，而非只放行活动设备。
pub const INTENT_GREETING_V4: &[u8] = b"SayAllD2Intent/4\n";

/// 意图通道声明的改绑目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentTarget {
    /// v1 应用不带地址：沿用「第一个共享 VID/PID 匹配实例」（兼容旧版本）。
    Legacy,
    /// 应用当前连接遥控器的 BLE 地址（低 48 位）。
    Address(u64),
    /// 应用明确没有连接遥控器，或 ETW 未接管派发：不保持改绑（有标记则恢复）。
    None,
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
/// `d2_rebind_allowed` 为 ETW 派发接管状态（管线回写）：为 false 时握手不
/// 上报遥控器地址（`addr=`），采集器恢复原生键盘，避免改绑态下断键。
#[cfg(windows)]
pub fn start_intent_server(d2_rebind_allowed: Arc<AtomicBool>) -> Result<(), String> {
    let name = format!("{INTENT_PIPE_NAME_PREFIX}{}", std::process::id());
    let first = create_intent_pipe(&name)?;
    // HANDLE 是裸指针、不实现 Send：把句柄值当 usize 传进线程。
    let raw = first.0 as usize;
    std::thread::Builder::new()
        .name("d2-intent-pipe".to_owned())
        .spawn(move || intent_server_loop(name, raw, d2_rebind_allowed))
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
fn intent_server_loop(name: String, raw: usize, d2_rebind_allowed: Arc<AtomicBool>) {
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
        let greeting = intent_greeting(&d2_rebind_allowed);
        unsafe {
            let _ = WriteFile(handle, Some(&greeting), None, None);
        }
        let sent = greeting;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            // 连接目标/ETW 派发状态变化：断开让采集器重读握手，按新目标定向或恢复键盘。
            if intent_greeting(&d2_rebind_allowed) != sent {
                break;
            }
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
fn parse_intent_address(line: &[u8], prefix: &str) -> Result<IntentTarget, String> {
    let text = std::str::from_utf8(line).map_err(|_| "greeting_mismatch".to_owned())?;
    let value = text
        .trim_end()
        .strip_prefix(prefix)
        .ok_or_else(|| "greeting_mismatch".to_owned())?;
    if value.is_empty() {
        Ok(IntentTarget::None)
    } else {
        let address = u64::from_str_radix(value, 16).map_err(|_| "greeting_mismatch".to_owned())?;
        Ok(IntentTarget::Address(address & 0xFFFF_FFFF_FFFF))
    }
}

#[cfg(windows)]
fn parse_intent_address_list(line: &[u8], prefix: &str) -> Result<Vec<u64>, String> {
    let text = std::str::from_utf8(line).map_err(|_| "greeting_mismatch".to_owned())?;
    let value = text
        .trim_end()
        .strip_prefix(prefix)
        .ok_or_else(|| "greeting_mismatch".to_owned())?;
    if value.is_empty() {
        return Ok(Vec::new());
    }
    let mut addresses = Vec::new();
    for part in value.split(',') {
        let address = u64::from_str_radix(part, 16).map_err(|_| "greeting_mismatch".to_owned())?;
        addresses.push(address & 0xFFFF_FFFF_FFFF);
    }
    Ok(addresses)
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

/// 应用侧握手：v4 同时携带 D2 改绑目标、全部 Chromecast 地址与全部在线遥控器地址。
/// `d2=` 只在 ETW 接管派发时非空；`cast=` 让采集器把全部 Chromecast 连接的
/// 小尺寸 HID 通知转发进来（不触发 D2 改绑）；`remotes=` 让采集器不过滤其它
/// 在线遥控器的连接帧。
#[cfg(windows)]
fn intent_greeting(d2_rebind_allowed: &AtomicBool) -> Vec<u8> {
    let active_address = crate::ble::active_remote_address();
    let live = crate::ble::live_remote_sessions();
    let casts: Vec<u64> = live
        .iter()
        .filter(|(_, model)| *model == crate::RemoteModel::Chromecast)
        .map(|(address, _)| *address)
        .collect();
    let remotes: Vec<u64> = live.iter().map(|(address, _)| *address).collect();
    intent_greeting_for(
        d2_rebind_allowed.load(Ordering::Relaxed),
        active_address,
        &casts,
        &remotes,
    )
}

#[cfg(windows)]
fn intent_greeting_for(
    d2_rebind_allowed: bool,
    active_address: Option<u64>,
    cast_addresses: &[u64],
    remote_addresses: &[u64],
) -> Vec<u8> {
    let d2_address = d2_rebind_allowed.then_some(active_address).flatten();
    let format_address = |address: Option<u64>| match address {
        Some(address) => format!("{address:012X}"),
        None => String::new(),
    };
    let format_list = |addresses: &[u64]| {
        addresses
            .iter()
            .map(|address| format!("{address:012X}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut greeting = Vec::from(INTENT_GREETING_V4);
    greeting.extend_from_slice(
        format!(
            "d2={}\ncast={}\nremotes={}\n",
            format_address(d2_address),
            format_list(cast_addresses),
            format_list(remote_addresses)
        )
        .as_bytes(),
    );
    greeting
}

/// 采集器侧：已校验属主的意图连接；断开后 `alive()` 变 false。
#[cfg(windows)]
pub struct IntentLink {
    file: std::fs::File,
    pid: u32,
    target: IntentTarget,
    cast_targets: Vec<u64>,
    remote_addresses: Vec<u64>,
}

#[cfg(windows)]
impl IntentLink {
    pub fn open(pid: u32) -> Result<Self, String> {
        let name = format!("{INTENT_PIPE_NAME_PREFIX}{pid}");
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .map_err(|error| format!("open: {error}"))?;
        let first = read_greeting_line(&mut file)?;
        let (target, cast_targets, remote_addresses) = if first == INTENT_GREETING {
            (IntentTarget::Legacy, Vec::new(), Vec::new())
        } else if first == INTENT_GREETING_V2 {
            let second = read_greeting_line(&mut file)?;
            (
                parse_intent_address(&second, "addr=")?,
                Vec::new(),
                Vec::new(),
            )
        } else if first == INTENT_GREETING_V3 {
            let second = read_greeting_line(&mut file)?;
            let third = read_greeting_line(&mut file)?;
            let target = parse_intent_address(&second, "d2=")?;
            let casts = parse_intent_address_list(&third, "cast=")?;
            (target, casts, Vec::new())
        } else if first == INTENT_GREETING_V4 {
            let second = read_greeting_line(&mut file)?;
            let third = read_greeting_line(&mut file)?;
            let fourth = read_greeting_line(&mut file)?;
            let target = parse_intent_address(&second, "d2=")?;
            let casts = parse_intent_address_list(&third, "cast=")?;
            let remotes = parse_intent_address_list(&fourth, "remotes=")?;
            (target, casts, remotes)
        } else {
            return Err("greeting_mismatch".to_owned());
        };
        Ok(Self {
            file,
            pid,
            target,
            cast_targets,
            remote_addresses,
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn target(&self) -> IntentTarget {
        self.target
    }

    /// Chromecast 连接过滤地址列表（仅用于 ETW 目标连接过滤，不触发 D2 改绑）。
    pub fn cast_targets(&self) -> &[u64] {
        &self.cast_targets
    }

    /// 兼容 v3 单目标读取。
    pub fn cast_target(&self) -> Option<u64> {
        self.cast_targets.first().copied()
    }

    /// 在线遥控器地址列表（采集器放行全部在线设备）。
    pub fn remote_addresses(&self) -> &[u64] {
        &self.remote_addresses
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

#[cfg(windows)]
fn read_greeting_line(file: &mut std::fs::File) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut line = Vec::with_capacity(32);
    let mut byte = [0u8; 1];
    loop {
        file.read_exact(&mut byte)
            .map_err(|error| format!("greeting: {error}"))?;
        line.push(byte[0]);
        if byte[0] == b'\n' {
            return Ok(line);
        }
        if line.len() > 64 {
            return Err("greeting_mismatch".to_owned());
        }
    }
}

/// SYSTEM 服务控制管道名（与 phone-hid-broker-service 的 D2Controller 一致）。
pub const D2_CONTROL_PIPE: &str = r"\\.\pipe\SayAllService.D2Control.v1";

/// 生产后端：把改绑/恢复/状态请求交给已安装的 SYSTEM 服务（安装外零 UAC）。
pub struct ServiceBackend;

impl ServiceBackend {
    fn call(&self, command: &str) -> Result<String, String> {
        use std::io::{BufRead, BufReader, Write};
        let mut last = String::new();
        for attempt in 0..5 {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(D2_CONTROL_PIPE)
            {
                Ok(mut pipe) => {
                    if writeln!(pipe, "{command}").is_err() {
                        last = "write_failed".to_owned();
                    } else {
                        let mut line = String::new();
                        match BufReader::new(pipe).read_line(&mut line) {
                            Ok(_) if !line.trim().is_empty() => {
                                return Ok(line.trim().to_owned());
                            }
                            Ok(_) => last = "empty_reply".to_owned(),
                            Err(error) => last = format!("read: {error}"),
                        }
                    }
                }
                Err(error) => last = format!("open: {error}"),
            }
            if attempt < 4 {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Err(last)
    }
}

impl BindingBackend for ServiceBackend {
    fn status(&mut self) -> Result<GuardBinding, String> {
        match self.call("STATUS")?.as_str() {
            "OK generic" => Ok(GuardBinding::Generic),
            "OK native" => Ok(GuardBinding::Native),
            other => Err(format!("status_reply: {other}")),
        }
    }

    fn rebind(&mut self, target: Option<u64>) -> Result<InstallOutcome, String> {
        let command = match target {
            Some(address) => format!("REBIND {address:012X}"),
            None => "REBIND".to_owned(),
        };
        match self.call(&command)? {
            reply if reply.starts_with("OK") => Ok(InstallOutcome {
                need_reboot: reply.contains("need_reboot"),
            }),
            reply if reply.ends_with("device_missing") => Err("device_missing".to_owned()),
            reply => Err(format!("rebind_reply: {reply}")),
        }
    }

    fn restore(&mut self) -> Result<InstallOutcome, String> {
        match self.call("RESTORE")? {
            reply if reply.starts_with("OK") => Ok(InstallOutcome {
                need_reboot: reply.contains("need_reboot"),
            }),
            reply if reply.ends_with("device_missing") => Err("device_missing".to_owned()),
            reply => Err(format!("restore_reply: {reply}")),
        }
    }
}

/// dry-run 后端：只走状态机与日志，不触碰真实设备（无管理员时自测用）。
pub struct DryRunBackend {
    binding: GuardBinding,
}

impl Default for DryRunBackend {
    fn default() -> Self {
        Self {
            binding: GuardBinding::Native,
        }
    }
}

impl BindingBackend for DryRunBackend {
    fn status(&mut self) -> Result<GuardBinding, String> {
        Ok(self.binding)
    }

    fn rebind(&mut self, _target: Option<u64>) -> Result<InstallOutcome, String> {
        self.binding = GuardBinding::Generic;
        Ok(InstallOutcome { need_reboot: false })
    }

    fn restore(&mut self) -> Result<InstallOutcome, String> {
        self.binding = GuardBinding::Native;
        Ok(InstallOutcome { need_reboot: false })
    }
}

#[cfg(windows)]
pub use setupapi::SetupApiBackend;

#[cfg(windows)]
mod setupapi {
    use super::{mask_instance, InstallOutcome, RC003_KEYBOARD_INSTANCE_MARKER};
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

    /// 服务外的 SetupAPI 入口：仅供卸载器兜底 `--d2-restore` 与硬件诊断使用。
    /// 正常改绑/恢复走 SYSTEM 服务（ServiceBackend）。
    pub struct SetupApiBackend;

    impl SetupApiBackend {
        /// 找到 RC003 键盘子设备并恢复 keyboard.inf（设备不在场返回 device_missing）。
        pub fn restore_first() -> Result<InstallOutcome, String> {
            match unsafe { find_rc003_keyboard() } {
                Some(instance) => unsafe { install_driver(&instance, false) },
                None => Err("device_missing".to_owned()),
            }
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
            // 只认 HID 子设备：BTHLEDEVICE 服务实例本来就属 HIDClass，会漏掉键盘子设备。
            id.to_ascii_uppercase().starts_with("HID\\")
                && id
                    .to_ascii_uppercase()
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

    /// 意图管道握手 + 客户端断开后重连（采集器重启场景）。
    #[cfg(windows)]
    #[test]
    fn intent_pipe_handshake_and_reconnect() {
        start_intent_server(Arc::new(AtomicBool::new(false))).expect("start intent server");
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

    #[cfg(windows)]
    #[test]
    fn intent_pipe_v2_carries_address_target() {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Storage::FileSystem::WriteFile;
        use windows::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};
        let pid = std::process::id() ^ 0x5A5A;
        let name = format!("{INTENT_PIPE_NAME_PREFIX}{pid}");
        let handle = create_intent_pipe(&name).expect("create test pipe");
        let raw = handle.0 as usize;
        let server = std::thread::spawn(move || {
            let handle = HANDLE(raw as *mut std::ffi::c_void);
            let _ = unsafe { ConnectNamedPipe(handle, None) };
            let greeting = b"SayAllD2Intent/2
addr=E85540B1B76B
";
            let _ = unsafe { WriteFile(handle, Some(greeting), None, None) };
            std::thread::sleep(Duration::from_millis(200));
            let _ = unsafe { DisconnectNamedPipe(handle) };
            let _ = unsafe { CloseHandle(handle) };
        });
        let link = IntentLink::open(pid).expect("open v2 intent pipe");
        assert_eq!(link.target(), IntentTarget::Address(0xE855_40B1_B76B));
        drop(link);
        let _ = server.join();
    }

    #[cfg(windows)]
    #[test]
    fn intent_greeting_hides_address_until_etw_dispatch_owns_keys() {
        // ETW 未接管派发（启动前/统计丢失/未绑定）：D2 目标必须为空，
        // 采集器据此恢复原生键盘，不能保持改绑态断键。
        assert_eq!(
            intent_greeting_for(
                false,
                Some(0x0123_4567_89AB),
                &[0x0123_4567_89AB],
                &[0x0123_4567_89AB]
            ),
            b"SayAllD2Intent/4\nd2=\ncast=0123456789AB\nremotes=0123456789AB\n".as_slice()
        );
        // ETW 已接管派发且遥控器已连接：上报 D2 地址，按目标定向改绑。
        assert_eq!(
            intent_greeting_for(true, Some(0x0123_4567_89AB), &[], &[0x0123_4567_89AB]),
            b"SayAllD2Intent/4\nd2=0123456789AB\ncast=\nremotes=0123456789AB\n".as_slice()
        );
        // 多遥控器：全部 Chromecast 与全部在线地址都随握手下发。
        assert_eq!(
            intent_greeting_for(
                false,
                Some(0x0123_4567_89AB),
                &[0x0123_4567_89AB, 0x00AA_BBCC_DDEE],
                &[0x0123_4567_89AB, 0x00AA_BBCC_DDEE, 0x0F1E_2D3C_4B5A],
            ),
            b"SayAllD2Intent/4\nd2=\ncast=0123456789AB,00AABBCCDDEE\nremotes=0123456789AB,00AABBCCDDEE,0F1E2D3C4B5A\n".as_slice()
        );
        // 无连接遥控器：无论 ETW 状态都保持空目标。
        assert_eq!(
            intent_greeting_for(true, None, &[], &[]),
            b"SayAllD2Intent/4\nd2=\ncast=\nremotes=\n".as_slice()
        );
    }

    #[cfg(windows)]
    #[test]
    fn intent_pipe_v3_carries_d2_and_cast_targets() {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Storage::FileSystem::WriteFile;
        use windows::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};
        let pid = std::process::id() ^ 0xA5A5;
        let name = format!("{INTENT_PIPE_NAME_PREFIX}{pid}");
        let handle = create_intent_pipe(&name).expect("create test pipe");
        let raw = handle.0 as usize;
        let server = std::thread::spawn(move || {
            let handle = HANDLE(raw as *mut std::ffi::c_void);
            let _ = unsafe { ConnectNamedPipe(handle, None) };
            let greeting = b"SayAllD2Intent/3\nd2=\ncast=0123456789AB\n";
            let _ = unsafe { WriteFile(handle, Some(greeting), None, None) };
            std::thread::sleep(Duration::from_millis(200));
            let _ = unsafe { DisconnectNamedPipe(handle) };
            let _ = unsafe { CloseHandle(handle) };
        });
        let link = IntentLink::open(pid).expect("open v3 intent pipe");
        assert_eq!(link.target(), IntentTarget::None);
        assert_eq!(link.cast_target(), Some(0x0123_4567_89AB));
        drop(link);
        let _ = server.join();
    }

    #[cfg(windows)]
    #[test]
    fn intent_pipe_v4_carries_multiple_cast_and_remote_addresses() {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Storage::FileSystem::WriteFile;
        use windows::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe};
        let pid = std::process::id() ^ 0x5A5A;
        let name = format!("{INTENT_PIPE_NAME_PREFIX}{pid}");
        let handle = create_intent_pipe(&name).expect("create test pipe");
        let raw = handle.0 as usize;
        let server = std::thread::spawn(move || {
            let handle = HANDLE(raw as *mut std::ffi::c_void);
            let _ = unsafe { ConnectNamedPipe(handle, None) };
            let greeting = b"SayAllD2Intent/4\nd2=\ncast=0123456789AB,00AABBCCDDEE\nremotes=0123456789AB,00AABBCCDDEE,0F1E2D3C4B5A\n";
            let _ = unsafe { WriteFile(handle, Some(greeting), None, None) };
            std::thread::sleep(Duration::from_millis(200));
            let _ = unsafe { DisconnectNamedPipe(handle) };
            let _ = unsafe { CloseHandle(handle) };
        });
        let link = IntentLink::open(pid).expect("open v4 intent pipe");
        assert_eq!(link.target(), IntentTarget::None);
        assert_eq!(link.cast_targets(), &[0x0123_4567_89AB, 0x00AA_BBCC_DDEE]);
        assert_eq!(
            link.remote_addresses(),
            &[0x0123_4567_89AB, 0x00AA_BBCC_DDEE, 0x0F1E_2D3C_4B5A]
        );
        drop(link);
        let _ = server.join();
    }

    struct FakeBackend {
        binding: GuardBinding,
        rebind_error: Option<&'static str>,
        restore_error: Option<&'static str>,
        calls: Vec<&'static str>,
    }

    impl FakeBackend {
        fn native() -> Self {
            Self {
                binding: GuardBinding::Native,
                rebind_error: None,
                restore_error: None,
                calls: Vec::new(),
            }
        }

        fn generic() -> Self {
            Self {
                binding: GuardBinding::Generic,
                ..Self::native()
            }
        }
    }

    impl BindingBackend for FakeBackend {
        fn status(&mut self) -> Result<GuardBinding, String> {
            Ok(self.binding)
        }

        fn rebind(&mut self, _target: Option<u64>) -> Result<InstallOutcome, String> {
            self.calls.push("rebind");
            match self.rebind_error {
                Some(reason) => Err(reason.to_owned()),
                None => {
                    self.binding = GuardBinding::Generic;
                    Ok(InstallOutcome { need_reboot: false })
                }
            }
        }

        fn restore(&mut self) -> Result<InstallOutcome, String> {
            self.calls.push("restore");
            match self.restore_error {
                Some(reason) => Err(reason.to_owned()),
                None => {
                    self.binding = GuardBinding::Native;
                    Ok(InstallOutcome { need_reboot: false })
                }
            }
        }
    }

    fn guard_with(backend: FakeBackend) -> D2Guard {
        let initial = backend.binding;
        D2Guard::new(Box::new(backend), initial)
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
        let mut guard = guard_with(FakeBackend::native());
        let now = Instant::now();
        assert!(guard.tick(false, false, None, now).is_empty());
        assert!(guard.tick(true, false, None, now).is_empty());
        let events = guard.tick(true, true, None, now);
        assert_eq!(
            events,
            vec![GuardEvent::RebindStarting, GuardEvent::Rebound]
        );
        assert_eq!(guard.binding(), GuardBinding::Generic);

        assert!(guard
            .tick(true, true, None, now + Duration::from_secs(1))
            .is_empty());
        let events = guard.tick(true, false, None, now + Duration::from_secs(2));
        assert_eq!(events, vec![GuardEvent::Restored]);
        assert_eq!(guard.binding(), GuardBinding::Native);
    }

    #[test]
    fn service_state_generic_restores_when_idle_and_keeps_when_attached() {
        let now = Instant::now();
        let mut guard = guard_with(FakeBackend::generic());
        assert_eq!(
            guard.tick(false, false, None, now),
            vec![GuardEvent::Restored]
        );
        assert_eq!(guard.binding(), GuardBinding::Native);

        let mut guard = guard_with(FakeBackend::generic());
        assert!(guard.tick(true, true, None, now).is_empty());
        assert_eq!(guard.binding(), GuardBinding::Generic);
    }

    #[test]
    fn shutdown_restores_generic_binding() {
        let mut guard = guard_with(FakeBackend::generic());
        assert_eq!(guard.shutdown(), vec![GuardEvent::Restored]);
        assert_eq!(guard.binding(), GuardBinding::Native);
    }

    /// 服务侧看门狗可在锁屏期间完成恢复（设备回来时），本地状态要跟上。
    struct SharedBackend(std::sync::Arc<std::sync::Mutex<GuardBinding>>);

    impl BindingBackend for SharedBackend {
        fn status(&mut self) -> Result<GuardBinding, String> {
            Ok(*self.0.lock().unwrap())
        }

        fn rebind(&mut self, _target: Option<u64>) -> Result<InstallOutcome, String> {
            *self.0.lock().unwrap() = GuardBinding::Generic;
            Ok(InstallOutcome { need_reboot: false })
        }

        fn restore(&mut self) -> Result<InstallOutcome, String> {
            *self.0.lock().unwrap() = GuardBinding::Native;
            Ok(InstallOutcome { need_reboot: false })
        }
    }

    #[test]
    fn reset_binding_forces_rebind_on_next_tick() {
        let mut guard = guard_with(FakeBackend::generic());
        guard.reset_binding();
        assert_eq!(guard.binding(), GuardBinding::Native);
        assert_eq!(
            guard.tick(true, true, None, Instant::now()),
            vec![GuardEvent::RebindStarting, GuardEvent::Rebound]
        );
    }

    #[test]
    fn resync_picks_up_backend_state() {
        let shared = std::sync::Arc::new(std::sync::Mutex::new(GuardBinding::Generic));
        let mut guard = D2Guard::new(
            Box::new(SharedBackend(std::sync::Arc::clone(&shared))),
            GuardBinding::Generic,
        );
        *shared.lock().unwrap() = GuardBinding::Native;
        guard.resync();
        assert_eq!(guard.binding(), GuardBinding::Native);
    }

    #[test]
    fn failed_rebind_keeps_native_and_backs_off() {
        let backend = FakeBackend {
            rebind_error: Some("denied"),
            ..FakeBackend::native()
        };
        let mut guard = guard_with(backend);
        let now = Instant::now();
        let events = guard.tick(true, true, None, now);
        assert_eq!(
            events,
            vec![
                GuardEvent::RebindStarting,
                GuardEvent::RebindFailed {
                    reason: "denied".to_owned()
                }
            ]
        );
        assert_eq!(guard.binding(), GuardBinding::Native);

        // 退避期内不重试。
        assert!(guard
            .tick(true, true, None, now + Duration::from_secs(1))
            .is_empty());
        // 退避期满重试。
        let events = guard.tick(
            true,
            true,
            None,
            now + DEFAULT_RETRY + Duration::from_secs(1),
        );
        assert_eq!(events.first(), Some(&GuardEvent::RebindStarting));
    }

    #[test]
    fn missing_device_reported_once_and_retried() {
        let backend = FakeBackend {
            rebind_error: Some("device_missing"),
            ..FakeBackend::native()
        };
        let mut guard = guard_with(backend);
        let now = Instant::now();
        assert_eq!(
            guard.tick(true, true, None, now),
            vec![GuardEvent::RebindStarting, GuardEvent::DeviceMissing]
        );
        assert!(guard
            .tick(true, true, None, now + Duration::from_secs(1))
            .is_empty());
        assert_eq!(guard.binding(), GuardBinding::Native);
        let events = guard.tick(
            true,
            true,
            None,
            now + DEFAULT_RETRY + Duration::from_secs(1),
        );
        assert_eq!(events, vec![GuardEvent::RebindStarting]);
    }

    /// 「先装 App、后连遥控器」：设备缺失时守卫每 5s 重试；设备节点出现后
    /// 下一次 tick 立即改绑（不要求重启应用）。
    #[test]
    fn device_missing_recovers_when_remote_connects_later() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        struct LateBackend {
            missing: Arc<AtomicBool>,
            binding: GuardBinding,
        }
        impl BindingBackend for LateBackend {
            fn status(&mut self) -> Result<GuardBinding, String> {
                Ok(self.binding)
            }
            fn rebind(&mut self, _target: Option<u64>) -> Result<InstallOutcome, String> {
                if self.missing.load(Ordering::Relaxed) {
                    Err("device_missing".to_owned())
                } else {
                    self.binding = GuardBinding::Generic;
                    Ok(InstallOutcome { need_reboot: false })
                }
            }
            fn restore(&mut self) -> Result<InstallOutcome, String> {
                self.binding = GuardBinding::Native;
                Ok(InstallOutcome { need_reboot: false })
            }
        }
        let missing = Arc::new(AtomicBool::new(true));
        let mut guard = D2Guard::new(
            Box::new(LateBackend {
                missing: Arc::clone(&missing),
                binding: GuardBinding::Native,
            }),
            GuardBinding::Native,
        );
        let now = Instant::now();
        assert_eq!(
            guard.tick(true, true, None, now),
            vec![GuardEvent::RebindStarting, GuardEvent::DeviceMissing]
        );
        assert_eq!(guard.binding(), GuardBinding::Native);

        // 用户在这段时间里连上了遥控器（键盘子设备节点出现）。
        missing.store(false, Ordering::Relaxed);
        let events = guard.tick(
            true,
            true,
            None,
            now + DEFAULT_RETRY + Duration::from_secs(1),
        );
        assert_eq!(
            events,
            vec![GuardEvent::RebindStarting, GuardEvent::Rebound]
        );
        assert_eq!(guard.binding(), GuardBinding::Generic);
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
