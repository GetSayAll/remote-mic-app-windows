//! BthPort ETW 三键捕获（Phase 2，计划 §5.4/§5.8）。
//!
//! RC003 的返回/音量±（以及 F5 语音键）以 ATT 通知（属性句柄 0x0064）到达
//! BthPort。真机 spike（docs/investigations/2026-12-04-bthport-etw-spike.md）
//! 验证：Event 402（HCIRAW keyword）+ `EtwLogSensitiveData=1` 可读到完整
//! 8 字节键盘报告；0x0064 位于系统占用的 HID 服务段（HOGP），不可 WinRT 订阅。
//!
//! 本模块只做「采集 + 解析 + 绑定/丢失判定」的纯逻辑与 ETW 会话核心；
//! 派发（`InputSource::Etw`）与来源交接（§5.10）由接线层负责。不含任何
//! 报告层清键逻辑（三键在 kbdhid 已被丢弃，§5.6）。
//!
//! 数据布局（spike 实测帧向量见单测）：
//! ```text
//! Event 402 UserData（raw 布局）: [..3B..] kind:1 [len:4 LE] [packet..]
//! packet（HCI ACL）: header:2(LE, &0x0FFF=连接句柄) aclLen:2 l2capLen:2 cid:2(=4 ATT) att..
//! ATT 通知: opcode(0x1B/0x1D) attr:2(LE) value..（8 字节报告：修饰:2 + usage 槽:6）
//! 脱敏通知（配置未生效）: value 被剥离，只剩 3 字节 ATT 头，l2capLen ∈ {4,5,6,11}
//! ```

use crate::raw_input::RemoteButton;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use windows::core::GUID;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_SUCCESS, FILETIME, WIN32_ERROR};
use windows::Win32::System::Diagnostics::Etw::{
    ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, StartTraceW, CONTROLTRACE_HANDLE,
    EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD, EVENT_TRACE_CONTROL_FLUSH,
    EVENT_TRACE_CONTROL_QUERY, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_LOGFILEW_0, EVENT_TRACE_LOGFILEW_1, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    TRACE_LEVEL_VERBOSE, WNODE_FLAG_TRACED_GUID,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

/// `Microsoft-Windows-Bth-BTHPORT` provider（spike 验证）。
pub const BTHPORT_PROVIDER_GUID: GUID = GUID::from_u128(0x8a1f9517_3a8c_4a9e_a018_4f17a200f277);
/// 三键/语音键到达的 ATT 属性句柄（键盘报告特征，HOGP 系统订阅）。
pub const KEY_REPORT_ATTRIBUTE: u16 = 0x0064;
/// 语音键的 usage（F5）；spike 实测同样经 0x0064 流入。
pub const USAGE_VOICE_F5: u16 = 0x003E;
/// Chromecast 普通键 / 小尺寸 ATT 通知的最大转发长度（音频 160/240 字节不经过本通道）。
pub const CAST_NOTIFICATION_MAX_VALUE_LEN: usize = 16;
/// Google 键服务 `D343BFC0-5A21-4F05-BC7D-AF01F617B664` 的线上字节序（小端）。
pub const GOOGLE_KEY_SERVICE_UUID_WIRE: [u8; 16] = [
    0x64, 0xb6, 0x17, 0xf6, 0x01, 0xaf, 0x7d, 0xbc, 0x05, 0x4f, 0x21, 0x5a, 0xc0, 0xbf, 0x43, 0xd3,
];
/// 采集会话名（唯一；清理残留会话时只动自己的名字）。
pub const SESSION_NAME: &str = "SayAllBthPortEtw";
const EVENT_ID_PACKET: u16 = 402;
const HCIRAW_KEYWORD: u64 = 0x8000_0000_0000_0000;
const L2CAP_CID_ATT: u16 = 4;
const REG_PARAMETERS_PATH: &str = r"SYSTEM\CurrentControlSet\Services\BthPort\Parameters";

/// 实时会话缓冲（对齐上游 Remote Buddy 实测配置）。敏感日志开启后该会话接收
/// 整机所有 BLE 连接（键鼠/音频等）的 HCI 原始事件，1KB×8 缓冲会在其他 BLE
/// 设备活动时持续 EventsLost（1.9.90 现场）；低延时由 100ms 强制 Flush 保证，
/// 不靠缩小缓冲。
const SESSION_BUFFER_SIZE_KB: u32 = 64;
const SESSION_MINIMUM_BUFFERS: u32 = 4;
const SESSION_MAXIMUM_BUFFERS: u32 = 16;
const SESSION_FLUSH_TIMER_SECONDS: u32 = 1;

/// 安装器首次写入 BthPort 敏感日志配置时留下的「需重启生效」标记。
pub const ETW_REBOOT_MARKER: &str = r"C:\ProgramData\SayAllService\etw-reboot-pending";
/// 服务采集器在本开机内收到完整键盘报告时写下的活性标记（mtime 即观测时间）。
/// 晚于开机时间 = 敏感日志配置已被蓝牙栈采用，安装器的待重启标记已过时
///（2026-12-14 误报修复：升级重写相同配置值并不需要重启）。
pub const ETW_LIVE_MARKER: &str = r"C:\ProgramData\SayAllService\etw-live.state";

fn boot_time() -> Option<std::time::SystemTime> {
    let uptime_ms = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    std::time::SystemTime::now().checked_sub(std::time::Duration::from_millis(uptime_ms))
}

/// 纯判据：标记晚于本次开机时间 → 还没重启过（蓝牙栈尚未读到配置）。
pub fn reboot_pending_from_times(
    marker_mtime: Option<std::time::SystemTime>,
    boot_time: Option<std::time::SystemTime>,
) -> bool {
    match (marker_mtime, boot_time) {
        (Some(marker), Some(boot)) => marker > boot,
        _ => false,
    }
}

/// 存在安装器标记且尚未重启 → 遥控器按键要等重启后才生效。
pub fn etw_reboot_pending() -> bool {
    let path = std::path::Path::new(ETW_REBOOT_MARKER);
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    let mtime = metadata.modified().ok();
    let boot = boot_time();
    let pending = reboot_pending_from_times(mtime, boot);
    if let (Some(mtime), Some(boot)) = (mtime, boot) {
        if mtime <= boot && !pending {
            // 已重启：配置已生效，清掉标记（失败无影响）。
            let _ = std::fs::remove_file(path);
        }
    }
    pending
}

/// 纯判据：安装器标记晚于开机，但本次开机已观测到完整键盘报告 → 无需重启。
pub fn reboot_pending_with_evidence(pending_by_time: bool, sensitive_report_live: bool) -> bool {
    pending_by_time && !sensitive_report_live
}

fn marker_observed_this_boot(path: &std::path::Path, boot: Option<std::time::SystemTime>) -> bool {
    let (Some(boot), Ok(metadata)) = (boot, std::fs::metadata(path)) else {
        return false;
    };
    metadata.modified().is_ok_and(|mtime| mtime > boot)
}

/// 联合判定：安装器重启标记 + 实际活性证据（本进程已收到完整键盘报告，
/// 或服务采集器已在本次开机写下游活性标记）。
///
/// 按键当下确实可用时清除过时标记、不再提示重启；没有任何活性证据时
/// 维持安装器的保守判断（首次真正写入配置仍需要重启）。
pub fn etw_reboot_pending_with_evidence(sensitive_reports_observed: bool) -> bool {
    if !etw_reboot_pending() {
        return false;
    }
    let live = sensitive_reports_observed
        || marker_observed_this_boot(std::path::Path::new(ETW_LIVE_MARKER), boot_time());
    if !live {
        return true;
    }
    // 已证明配置生效：安装器标记过时，尽力清除（失败无影响，后续仍按活性判）。
    let _ = std::fs::remove_file(ETW_REBOOT_MARKER);
    false
}

/// RC003 的服务 UUID（线上字节序 = 128 位 UUID 的小端表示，spike 实测原样）：
/// ATVV 服务 `ab5e0001-5a21-4f05-bc7d-af01f617b664` 与小米供应商服务
/// `8a7a0001-2c42-c2a2-0f36-41928c259b78`。绑定只用「发现响应里出现这些
/// UUID」作为该连接属于 RC003 的正向证据（§5.4：宁可不派发也不猜）。
pub const ATVV_SERVICE_UUID_WIRE: [u8; 16] = [
    0x64, 0xb6, 0x17, 0xf6, 0x01, 0xaf, 0x7d, 0xbc, 0x05, 0x4f, 0x21, 0x5a, 0x01, 0x00, 0x5e, 0xab,
];
pub const XIAOMI_VENDOR_SERVICE_UUID_WIRE: [u8; 16] = [
    0x78, 0x9b, 0x25, 0x8c, 0x92, 0x41, 0x36, 0x0f, 0xa2, 0xc2, 0x42, 0x2c, 0x01, 0x00, 0x7a, 0x8a,
];

// ---------------------------------------------------------------------------
// 注册表配置（只读检测；写入/授权由设置层负责，§5.1）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RegistryState {
    pub etw_log_sensitive_data: Option<u32>,
    pub max_etw_bytes: Option<u32>,
    pub etw_drop_large_events: Option<u32>,
}

impl RegistryState {
    /// 三项都满足 BthPort 敏感载荷要求。
    pub fn configured(&self) -> bool {
        self.etw_log_sensitive_data == Some(1)
            && self.max_etw_bytes.is_some_and(|value| value >= 1024)
            && self.etw_drop_large_events == Some(0)
    }
}

fn read_dword_value(name: &str) -> Option<u32> {
    let path: Vec<u16> = std::ffi::OsStr::new(REG_PARAMETERS_PATH)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let name: Vec<u16> = std::ffi::OsStr::new(name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::PCWSTR(path.as_ptr()),
            windows::core::PCWSTR(name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

use std::os::windows::ffi::OsStrExt;

/// 读取 BthPort ETW 注册表三项（缺失 = None）。
pub fn read_registry_state() -> RegistryState {
    RegistryState {
        etw_log_sensitive_data: read_dword_value("EtwLogSensitiveData"),
        max_etw_bytes: read_dword_value("MaxEtwBytes"),
        etw_drop_large_events: read_dword_value("EtwDropLargeEvents"),
    }
}

// ---------------------------------------------------------------------------
// 事件载荷解析（纯函数，单测）
// ---------------------------------------------------------------------------

/// HCI Disconnection Complete（event 0x05, 参数长 4, status 0, 句柄 LE）→（句柄, 原因码）。
///
/// 原因码在 packet[5]（Bluetooth Core Spec Vol 4 Part E §7.7.5）：`0x08` = 监督超时
/// （主机侧等待对端超时后断开）、`0x13` = 对端（遥控器）主动断开、`0x16` = 本机主动断开。
/// 2026-12-15 之前只返回句柄、丢掉了这个字节，现场无法区分"谁断的"；旧样本/截断包
/// 可能不足 6 字节，此时原因码为 `None`（不猜测）。
pub fn parse_hci_disconnect(packet: &[u8]) -> Option<(u16, Option<u8>)> {
    if !(packet.len() >= 5 && packet[0] == 0x05 && packet[1] == 0x04 && packet[2] == 0x00) {
        return None;
    }
    let connection = u16::from_le_bytes([packet[3], packet[4]]) & 0x0FFF;
    Some((connection, packet.get(5).copied()))
}

/// LE Meta 连接完成（0x3E + 子事件 0x0E/0x0A，status 0）→（句柄，对端地址 LE）。
///
/// 参数布局：status:1 handle:2 role:1 peer_type:1 peer_addr:6 …
/// （Enhanced 0x0A 的前 11 字节与 0x0E 相同；地址为 6 字节小端。）
/// 显示序 u64（BluetoothLEDevice 地址）→ BthPort 事件里的 6 字节 LE 地址。
pub fn address_bytes(address: u64) -> [u8; 6] {
    let be = address.to_be_bytes();
    [be[7], be[6], be[5], be[4], be[3], be[2]]
}

/// BthPort 事件里的 6 字节 LE 地址 → 显示序 u64。
pub fn address_u64(bytes: &[u8; 6]) -> u64 {
    u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], 0, 0,
    ])
}

pub fn parse_le_connection_complete(packet: &[u8]) -> Option<(u16, [u8; 6])> {
    if packet.len() < 11 || packet[0] != 0x3E || !matches!(packet[1], 0x0E | 0x0A) {
        return None;
    }
    if packet[2] != 0x00 {
        return None;
    }
    let connection = u16::from_le_bytes([packet[3], packet[4]]) & 0x0FFF;
    let mut address = [0u8; 6];
    address.copy_from_slice(&packet[6..12.min(packet.len())]);
    Some((connection, address))
}

/// Event 402 的 raw UserData 布局（spike/上游一致）：kind 在 byte 3，
/// 长度在 bytes 4..8（LE），packet 在 bytes 8..
pub fn parse_event_payload(user_data: &[u8]) -> Option<(u8, &[u8])> {
    if user_data.len() < 8 {
        return None;
    }
    let kind = user_data[3];
    let declared =
        u32::from_le_bytes([user_data[4], user_data[5], user_data[6], user_data[7]]) as usize;
    if declared > user_data.len() - 8 {
        return None;
    }
    Some((kind, &user_data[8..8 + declared]))
}

/// 一条 ACL/ATT 帧的解析结果（借用 packet）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttFrame<'a> {
    pub connection: u16,
    pub opcode: u8,
    /// 仅 0x1B/0x1D 有意义：通知/指示的属性句柄。
    pub attribute: u16,
    /// 通知/指示的值（被脱敏时为空）；其他操作码为 ATT 载荷原样。
    pub payload: &'a [u8],
    /// 值被系统脱敏剥离（只留 3 字节 ATT 头）：配置未生效的 fail-closed 信号。
    pub truncated: bool,
    /// 未脱敏时应有的值长度（l2capLen - 3）。
    pub expected_value_len: u16,
}

/// 解析 HCI ACL → L2CAP → ATT。非 ATT 通道、长度不一致或形状异常返回 None。
pub fn parse_att_frame(packet: &[u8]) -> Option<AttFrame<'_>> {
    if packet.len() < 8 {
        return None;
    }
    let header = u16::from_le_bytes([packet[0], packet[1]]);
    let connection = header & 0x0FFF;
    if connection > 0x0EFF || (header & 0xD000) != 0 {
        return None;
    }
    let acl_len = u16::from_le_bytes([packet[2], packet[3]]) as usize;
    let l2cap_len = u16::from_le_bytes([packet[4], packet[5]]) as usize;
    let cid = u16::from_le_bytes([packet[6], packet[7]]);
    if acl_len != l2cap_len + 4 || cid != L2CAP_CID_ATT {
        return None;
    }
    let att = &packet[8..];
    if att.is_empty() || att.len() > l2cap_len {
        return None;
    }
    let opcode = att[0];
    let expected_value_len = l2cap_len.saturating_sub(3) as u16;
    if matches!(opcode, 0x1B | 0x1D) {
        if att.len() < 3 {
            return None;
        }
        let attribute = u16::from_le_bytes([att[1], att[2]]);
        let truncated = att.len() == 3 && !att.is_empty() && l2cap_len > 3;
        // 只接受已知的脱敏形状（1/2/3/8 字节值被剥离时 l2capLen ∈ {4,5,6,11}）；
        // 其他不完整形状一律拒绝（§5.8：截断/异常不得当作按键）。
        if truncated && !matches!(l2cap_len, 4 | 5 | 6 | 11) {
            return None;
        }
        if !truncated && att.len() < 3 + expected_value_len as usize {
            return None;
        }
        return Some(AttFrame {
            connection,
            opcode,
            attribute,
            payload: if truncated { &[] } else { &att[3..] },
            truncated,
            expected_value_len,
        });
    }
    // 服务发现响应（0x01 错误 / 0x09 Read By Type / 0x11 Read By Group Type）：
    // 供绑定扫描使用，载荷从操作码之后开始。
    Some(AttFrame {
        connection,
        opcode,
        attribute: 0,
        payload: &att[1..],
        truncated: false,
        expected_value_len,
    })
}

/// 8 字节键盘报告 → 非零 usage 列表（槽位在 bytes 2..8；头两字节为修饰/保留位）。
pub fn decode_report_usages(value: &[u8]) -> Option<Vec<u16>> {
    if value.len() != 8 {
        return None;
    }
    Some(
        value[2..8]
            .iter()
            .filter(|slot| **slot != 0)
            .map(|slot| *slot as u16)
            .collect(),
    )
}

fn usage_to_button(usage: u16) -> Option<RemoteButton> {
    match usage {
        0x00F1 => Some(RemoteButton::Back),
        0x0080 => Some(RemoteButton::VolumeUp),
        0x0081 => Some(RemoteButton::VolumeDown),
        0x0065 => Some(RemoteButton::Menu),
        _ => None,
    }
}

/// 报告中的 usage → 映射动作（三键；其他 usage 返回 None，由上层记诊断）。
pub fn button_for_usage(usage: u16) -> Option<RemoteButton> {
    usage_to_button(usage)
}

/// 按键边沿（usage 级；映射层再转换为动作）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEdge {
    pub usage: u16,
    pub down: bool,
}

/// 报告级键态跟踪：同一连接的全部报告组成完整键态；UP 由下一次报告缺失推出。
/// 恢复/绑定重置时必须 `release_all` 合成抬起（§5.8：恢复不重放 DOWN）。
#[derive(Debug, Default)]
pub struct KeyReportTracker {
    down: BTreeSet<u16>,
    /// `held_since_recovery`：恢复后首份基线报告中仍按住的键——从未派发过
    /// 它们的 DOWN，因此它们消失时也不得派发 UP（§5.8 恢复规则）。
    suppressed: BTreeSet<u16>,
    baseline_pending: bool,
}

impl KeyReportTracker {
    pub fn is_held(&self) -> bool {
        !self.down.is_empty()
    }

    /// 声明"下一份报告只建立基线"（恢复/重新绑定后由调用方触发）。
    pub fn baseline_next_report(&mut self) {
        self.baseline_pending = true;
    }

    /// 应用一帧报告，返回 usage 级边沿。重复按下/缺失抬起不会重复产生 DOWN。
    ///
    /// 基线模式（恢复后首份报告）：报告中仍按住的键进入 `suppressed`，
    /// 不派发 DOWN；它们之后的消失也不派发 UP。下一个真实按下才恢复派发。
    pub fn apply(&mut self, usages: &[u16]) -> Vec<KeyEdge> {
        let baseline = std::mem::take(&mut self.baseline_pending);
        let next: BTreeSet<u16> = usages.iter().copied().collect();
        let mut edges = Vec::new();
        for usage in self.down.difference(&next) {
            if self.suppressed.remove(usage) {
                continue;
            }
            edges.push(KeyEdge {
                usage: *usage,
                down: false,
            });
        }
        for usage in next.difference(&self.down) {
            if baseline {
                self.suppressed.insert(*usage);
                continue;
            }
            edges.push(KeyEdge {
                usage: *usage,
                down: true,
            });
        }
        self.down = next;
        edges
    }

    /// 合成全部抬起（断连/来源失效/绑定重置；epoch 隔离由调用方保证）。
    /// `suppressed` 中的键从未派发过 DOWN，不产生 UP。
    pub fn release_all(&mut self) -> Vec<KeyEdge> {
        let edges = self
            .down
            .iter()
            .filter(|usage| !self.suppressed.contains(usage))
            .map(|usage| KeyEdge {
                usage: *usage,
                down: false,
            })
            .collect();
        self.down.clear();
        self.suppressed.clear();
        self.baseline_pending = false;
        edges
    }
}

/// 服务发现响应里是否出现 RC003 的服务 UUID（绑定正向证据）。
///
/// 覆盖 Read By Group Type（0x11，条目 = start:2 end:2 uuid:2|16）与
/// Read By Type（0x09，条目 = handle:2 value:{props:1 valueHandle:2 uuid:2|16}）。
/// 只在 16 字节 UUID 精确匹配；不确定的一律返回 false（fail-closed）。
pub fn discovery_mentions_rc003(frame: &AttFrame<'_>) -> bool {
    let is_rc003_uuid = |uuid: &[u8]| {
        uuid.len() == 16
            && (uuid == ATVV_SERVICE_UUID_WIRE || uuid == XIAOMI_VENDOR_SERVICE_UUID_WIRE)
    };
    match frame.opcode {
        0x11 => {
            let data = frame.payload;
            let mut offset = 0usize;
            while offset < data.len() {
                let entry_len = data[offset] as usize;
                if entry_len < 6 || offset + 1 + entry_len > data.len() {
                    return false;
                }
                let entry = &data[offset + 1..offset + 1 + entry_len];
                if entry_len == 6 || entry_len == 20 {
                    let uuid = &entry[4..];
                    if is_rc003_uuid(uuid) {
                        return true;
                    }
                }
                offset += 1 + entry_len;
            }
            false
        }
        0x09 => {
            let data = frame.payload;
            if data.is_empty() {
                return false;
            }
            let entry_len = data[0] as usize;
            let mut offset = 1usize;
            while offset < data.len() {
                if entry_len < 2 || offset + entry_len > data.len() {
                    return false;
                }
                let value = &data[offset + 2..offset + entry_len];
                // 特征声明：props:1 valueHandle:2 uuid
                if value.len() >= 3 {
                    let uuid = &value[3..];
                    if is_rc003_uuid(uuid) {
                        return true;
                    }
                }
                offset += entry_len;
            }
            false
        }
        _ => false,
    }
}

/// 服务发现响应里是否出现 Google 键服务 UUID（Chromecast 绑定正向证据）。
/// 与 [`discovery_mentions_rc003`] 同样的解析规则，但只匹配 16 字节 UUID。
pub fn discovery_mentions_chromecast(frame: &AttFrame<'_>) -> bool {
    let matches_uuid = |uuid: &[u8]| uuid.len() == 16 && uuid == GOOGLE_KEY_SERVICE_UUID_WIRE;
    match frame.opcode {
        0x11 => {
            let data = frame.payload;
            let mut offset = 0usize;
            while offset < data.len() {
                let entry_len = data[offset] as usize;
                if entry_len < 6 || offset + 1 + entry_len > data.len() {
                    return false;
                }
                let entry = &data[offset + 1..offset + 1 + entry_len];
                if (entry_len == 6 || entry_len == 20) && matches_uuid(&entry[4..]) {
                    return true;
                }
                offset += 1 + entry_len;
            }
            false
        }
        0x09 => {
            let data = frame.payload;
            if data.is_empty() {
                return false;
            }
            let entry_len = data[0] as usize;
            let mut offset = 1usize;
            while offset < data.len() {
                if entry_len < 2 || offset + entry_len > data.len() {
                    return false;
                }
                let value = &data[offset + 2..offset + entry_len];
                if value.len() >= 3 && matches_uuid(&value[3..]) {
                    return true;
                }
                offset += entry_len;
            }
            false
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 绑定与来源失效状态（§5.4/§5.8 的纯状态机）
// ---------------------------------------------------------------------------

/// 连接级键态与绑定：一个 ETW 连接最多绑定一个 ACL 句柄；出现第二个候选
/// 立即解绑（歧义不派发）。`epoch` 在每次绑定成功时递增；解绑/失效时先
/// 合成抬起，旧 epoch 的迟到数据不得影响新绑定。
#[derive(Debug, Default)]
pub struct BindingState {
    bound: Option<u16>,
    epoch: u64,
    tracker: KeyReportTracker,
    /// 本地已验证（自身 GATT 探针）出现过的候选句柄；None = 未完成绑定。
    observed_candidates: BTreeSet<u16>,
    ambiguous: bool,
    /// 恢复窗口：下一份可信报告只建立基线（§5.8 恢复规则）。
    recovering: bool,
    /// 已按“预期地址”绑定的权威句柄：此后其他连接的发现响应一律忽略，
    /// 避免多遥控器同时连接时被非目标设备拖入 ambiguous（fail-closed）。
    authoritative: Option<u16>,
    /// 观察到的连接↔地址（LE 6 字节）。预期地址晚于连接完成发布时，
    /// 用它在下一拍直接绑定目标连接，不依赖 discovery（切换遥控器场景）。
    connections: BTreeMap<u16, [u8; 6]>,
    /// 会话切换时由“预期刚发布 + 最新发现”建立的绑定：此后其他连接的
    /// 迟到发现一律忽略（直到下一次会话/释放），避免旧候选拖入歧义。
    session_bound: bool,
}

impl BindingState {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn bound_handle(&self) -> Option<u16> {
        self.bound
    }

    /// 绑定完成且不在歧义/恢复窗口：ETW 可作为三键 owner 的判据之一。
    pub fn is_dispatch_ready(&self) -> bool {
        self.bound.is_some() && !self.ambiguous && !self.recovering
    }

    /// 进入恢复窗口：下一份可信报告只建立键态基线，不重放 DOWN（§5.8）。
    pub fn mark_recovering(&mut self) {
        self.recovering = true;
        self.tracker.baseline_next_report();
    }

    /// 观察一条帧：发现响应 → 尝试绑定；通知 → 仅在已绑定时产边沿。
    ///
    /// 返回值：`Some(edges)` 需要派发的按键边沿；`None` 表示本帧不产生动作
    ///（未绑定/歧义/脱敏/发现帧/恢复窗口）。
    pub fn observe(&mut self, frame: &AttFrame<'_>) -> Option<Vec<KeyEdge>> {
        match frame.opcode {
            0x09 | 0x11 => {
                if !discovery_mentions_rc003(frame) {
                    return None;
                }
                self.observe_discovery(frame.connection);
                None
            }
            0x1B | 0x1D => {
                if frame.attribute != KEY_REPORT_ATTRIBUTE {
                    return None;
                }
                let usages = if frame.truncated {
                    Vec::new()
                } else {
                    decode_report_usages(frame.payload)?
                };
                self.observe_notification(frame.connection, frame.truncated, &usages)
            }
            _ => None,
        }
    }

    /// 带“预期遥控器已知”信息的发现：应用已有明确目标时以最新发现为准
    ///（切换会话的新链路），不因上一会话旧候选把调度拖入 fail-closed。
    /// 权威连接（按预期地址确认）存在时仍只认它。
    pub fn observe_discovery_expected(
        &mut self,
        connection: u16,
        expected: Option<[u8; 6]>,
        fresh: bool,
    ) {
        // 已知属于其他地址的连接：不参与候选/改绑（切换窗口内防误绑）。
        if let (Some(expected), Some(&address)) = (expected, self.connections.get(&connection)) {
            if address != expected {
                return;
            }
        }
        if fresh && expected.is_some() && self.authoritative.is_none() {
            self.observed_candidates.clear();
            self.bound = Some(connection);
            self.epoch = self.epoch.wrapping_add(1);
            self.tracker.release_all();
            self.recovering = false;
            self.ambiguous = false;
            self.session_bound = true;
            self.observed_candidates.insert(connection);
            return;
        }
        self.observe_discovery(connection);
    }

    /// 发现响应（已确认含 RC003 服务 UUID）→ 尝试绑定/记录候选。
    /// 已按预期地址绑定权威句柄后，其他连接的发现不再参与候选。
    pub fn observe_discovery(&mut self, connection: u16) {
        if (self.authoritative.is_some() || self.session_bound)
            && self.bound.is_some_and(|bound| bound != connection)
        {
            return;
        }
        self.observed_candidates.insert(connection);
        if self.observed_candidates.len() > 1 {
            self.ambiguous = true;
        }
        if self.ambiguous {
            return;
        }
        if self.bound != Some(connection) {
            self.bound = Some(connection);
            self.epoch = self.epoch.wrapping_add(1);
            self.tracker.release_all();
            // 新绑定 = 干净基线：此前遗留的恢复窗口不得再压制派发
            //（真机门禁：owner 初始化为 legacy 时的 release 曾永久置真）。
            self.recovering = false;
        }
    }

    /// LE 连接完成且对端地址等于预期遥控器 → 直接绑定该句柄（§5.4 正路）。
    /// 地址不匹配的连接（其他 BLE 设备）被忽略；重新连接后旧句柄被替换。
    pub fn observe_connection_complete(
        &mut self,
        connection: u16,
        address: &[u8; 6],
        expected: &[u8; 6],
    ) {
        self.connections.insert(connection, *address);
        if address != expected {
            return;
        }
        self.authoritative = Some(connection);
        self.observed_candidates.insert(connection);
        self.ambiguous = false;
        if self.bound != Some(connection) {
            self.bound = Some(connection);
            self.epoch = self.epoch.wrapping_add(1);
            self.tracker.release_all();
            self.recovering = false;
        }
    }

    /// 0x0064 通知（usages 已解码）→ 已绑定且未脱敏时推进键态。
    pub fn observe_notification(
        &mut self,
        connection: u16,
        truncated: bool,
        usages: &[u16],
    ) -> Option<Vec<KeyEdge>> {
        // 脱敏（配置未生效）/未绑定/歧义：不派发，保持 fail-closed。
        if truncated || self.ambiguous {
            return None;
        }
        if self.bound != Some(connection) {
            return None;
        }
        if self.recovering {
            // 恢复后的首份可信报告：只建基线（仍按住的键标记为
            // held_since_recovery，不重放 DOWN，§5.8）。
            self.recovering = false;
            return Some(self.tracker.apply(usages));
        }
        Some(self.tracker.apply(usages))
    }

    /// 与“应用正在用的遥控器”对齐：预期地址已知且观察到其连接完成时，
    /// 直接绑定该连接（无需 discovery）。用于切换遥控器时连接完成早于地址
    /// 发布（旧目标地址/空值导致 observe_connection_complete 当时未绑定）。
    /// 返回需要补发的释放边沿（切换前按住状态）。
    pub fn reconcile(&mut self, expected: Option<[u8; 6]>) -> Vec<KeyEdge> {
        let Some(expected) = expected else {
            return Vec::new();
        };
        let Some((&connection, _)) = self
            .connections
            .iter()
            .find(|(_, address)| **address == expected)
        else {
            return Vec::new();
        };
        if self.bound == Some(connection) {
            // 已绑定的正是预期连接：确认权威并清除历史候选造成的歧义
            //（切换遥控器时两台设备的 discovery 各成候选 → ambiguous 会把
            // 调度永久拖在 fail-closed，直到重启应用）。
            self.authoritative = Some(connection);
            self.ambiguous = false;
            self.observed_candidates.clear();
            self.observed_candidates.insert(connection);
            return Vec::new();
        }
        let released = self.tracker.release_all();
        self.bound = Some(connection);
        self.authoritative = Some(connection);
        self.ambiguous = false;
        self.recovering = false;
        self.observed_candidates.clear();
        self.observed_candidates.insert(connection);
        self.epoch = self.epoch.wrapping_add(1);
        released
    }

    /// 断开某连接：清掉地址映射；返回是否需要释放绑定（调用方据此收尾）。
    pub fn forget_connection(&mut self, connection: u16) {
        self.connections.remove(&connection);
    }

    /// 来源失效（关开关/断连/会话停止/睡眠/统计丢失）：解绑并合成全部抬起。
    /// 调用方随后应 `mark_recovering()`，恢复后的首份报告只建基线。
    pub fn release(&mut self) -> Vec<KeyEdge> {
        self.bound = None;
        self.observed_candidates.clear();
        self.ambiguous = false;
        self.recovering = false;
        self.authoritative = None;
        self.session_bound = false;
        self.tracker.release_all()
    }

    /// 统计丢失等"链路仍在"的失效：保留绑定，只收尾已派发的手势，
    /// 随后 `mark_recovering()` 进入基线窗口（§5.8）。
    pub fn release_held_keep_binding(&mut self) -> Vec<KeyEdge> {
        self.tracker.release_all()
    }
}

// ---------------------------------------------------------------------------
// ETW 统计与丢失判定（§5.8）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionStats {
    pub events_lost: u32,
    pub real_time_buffers_lost: u32,
}

/// 判定会话当前是否可信：任一相关计数增长或查询失败 → 不可信
///（不可信时调用方必须 `release_source(Etw)` 并停止派发，恢复后的首份
/// 报告只建基线，§5.8）。
#[derive(Debug, Default)]
pub struct LossDetector {
    last: Option<SessionStats>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossVerdict {
    Trusted,
    Untrusted(LossReason),
    /// 首次采样，无基线可比：按不可信处理最安全（调用方通常等稳定后再启用）。
    NoBaseline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossReason {
    EventsLost,
    BuffersLost,
    QueryFailed,
    /// 采集侧帧队列溢出（进程内适配器；服务端记录里也可能上报）。
    Overflow,
}

impl LossDetector {
    pub fn observe(&mut self, current: Option<SessionStats>) -> LossVerdict {
        let Some(current) = current else {
            return LossVerdict::Untrusted(LossReason::QueryFailed);
        };
        let verdict = match self.last {
            None => LossVerdict::NoBaseline,
            Some(previous) => {
                if current.events_lost > previous.events_lost {
                    LossVerdict::Untrusted(LossReason::EventsLost)
                } else if current.real_time_buffers_lost > previous.real_time_buffers_lost {
                    LossVerdict::Untrusted(LossReason::BuffersLost)
                } else {
                    LossVerdict::Trusted
                }
            }
        };
        self.last = Some(current);
        verdict
    }
}

// ---------------------------------------------------------------------------
// ETW 会话核心（提权进程内运行；采集与派发分离见计划 §5.6）
// ---------------------------------------------------------------------------

/// 采集回调收到的一帧（自持数据；回调返回后借用失效）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EtwFrame {
    /// 0x0064 三键/语音键报告（已解码 usage；脱敏时 usages 为空）。
    KeyReport {
        connection: u16,
        truncated: bool,
        expected_value_len: u16,
        usages: Vec<u16>,
    },
    /// 服务发现响应（含 RC003 服务 UUID 时为 true；绑定用）。
    Discovery {
        connection: u16,
        mentions_rc003: bool,
    },
    /// HCI 连接断开（采集侧观察，清理该连接的候选/绑定）。
    /// `reason` = HCI Disconnection Complete 原因码（见 [`parse_hci_disconnect`]）。
    Disconnected { connection: u16, reason: Option<u8> },
    /// LE 连接完成：地址↔ACL 句柄（§5.4 身份绑定；重连不做 GATT 发现时的正路）。
    ConnectionComplete { connection: u16, address: [u8; 6] },
    /// 服务发现响应里出现 Google 键服务 UUID（Chromecast 连接识别）。
    CastDiscovery { connection: u16 },
    /// Chromecast 连接上的小尺寸 ATT 通知（≤16 字节）：普通键 8 字节
    /// `[code, 0*7]`（2026-12-24 实测）或其它固件的 HID 报告形态。
    CastNotification {
        connection: u16,
        attribute: u16,
        truncated: bool,
        expected_value_len: u16,
        payload: Vec<u8>,
    },
}

/// 管线输入（两种承载共用：进程内会话适配器 / 机器级服务中继）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineEvent {
    Frame(EtwFrame),
    /// 统计采样"可信"（连续 Trusted 才允许 ETW 接管 owner）。
    Trusted,
    /// 统计丢失/查询失败（fail-closed：释放并进入恢复基线）。
    Loss(LossReason),
    /// HCI 连接断开（采集端观察；清理该连接绑定）。
    Disconnected {
        connection: u16,
        reason: Option<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EtwError {
    StartTrace(WIN32_ERROR),
    EnableProvider(WIN32_ERROR),
    OpenTrace(WIN32_ERROR),
    WorkerSpawn,
}

type FrameSink = Arc<dyn Fn(EtwFrame, i64) + Send + Sync>;

struct CallbackContext {
    sink: FrameSink,
}

/// 跨线程传递回调上下文所有权（raw pointer 不满足 Send；生命周期由
/// 采集线程持有并在退出时释放）。
/// 采集线程负载（raw pointer 整体跨线程；生命周期由 `run` 持有并在退出时释放）。
struct WorkerPayload {
    trace: windows::Win32::System::Diagnostics::Etw::PROCESSTRACE_HANDLE,
    context: *mut CallbackContext,
    name: Box<[u16]>,
    logfile: Box<EVENT_TRACE_LOGFILEW>,
}
unsafe impl Send for WorkerPayload {}

impl WorkerPayload {
    fn run(self) {
        let handles = [self.trace];
        let code = unsafe { ProcessTrace(&handles, None::<*const FILETIME>, None) };
        crate::ble::gatt_note(format!("bthport_etw result=stopped status={}", code.0));
        unsafe {
            let _ = ControlTraceW(
                CONTROLTRACE_HANDLE { Value: 0 },
                windows::core::PWSTR(self.name.as_ptr() as *mut u16),
                std::ptr::null_mut(),
                EVENT_TRACE_CONTROL_STOP,
            );
            drop(Box::from_raw(self.context));
        }
        drop(self.logfile);
        drop(self.name);
    }
}

unsafe extern "system" fn event_record_callback(record: *mut EVENT_RECORD) {
    if record.is_null() {
        return;
    }
    let record = unsafe { &*record };
    if record.EventHeader.ProviderId != BTHPORT_PROVIDER_GUID
        || record.EventHeader.EventDescriptor.Id != EVENT_ID_PACKET
    {
        return;
    }
    if record.UserData.is_null() || record.UserDataLength == 0 || record.UserContext.is_null() {
        return;
    }
    let user_data = unsafe {
        std::slice::from_raw_parts(record.UserData as *const u8, record.UserDataLength as usize)
    };
    let Some((kind, packet)) = parse_event_payload(user_data) else {
        return;
    };
    let context = unsafe { &*(record.UserContext as *const CallbackContext) };
    // HCI 事件（kind 2）：断开与 LE 连接完成（地址↔句柄的身份绑定，§5.4）。
    if kind == 2 {
        if let Some((connection, reason)) = parse_hci_disconnect(packet) {
            let ts = record.EventHeader.TimeStamp;
            (context.sink)(EtwFrame::Disconnected { connection, reason }, ts);
            return;
        }
        if let Some((connection, address)) = parse_le_connection_complete(packet) {
            let ts = record.EventHeader.TimeStamp;
            (context.sink)(
                EtwFrame::ConnectionComplete {
                    connection,
                    address,
                },
                ts,
            );
            return;
        }
    }
    let Some(frame) = parse_att_frame(packet) else {
        return;
    };
    match frame.opcode {
        0x1B | 0x1D if frame.attribute == KEY_REPORT_ATTRIBUTE => {
            let usages = if frame.truncated {
                Vec::new()
            } else {
                decode_report_usages(frame.payload).unwrap_or_default()
            };
            let ts = record.EventHeader.TimeStamp;
            (context.sink)(
                EtwFrame::KeyReport {
                    connection: frame.connection,
                    truncated: frame.truncated,
                    expected_value_len: frame.expected_value_len,
                    usages,
                },
                ts,
            );
        }
        0x09 | 0x11 => {
            let ts = record.EventHeader.TimeStamp;
            if discovery_mentions_chromecast(&frame) {
                (context.sink)(
                    EtwFrame::CastDiscovery {
                        connection: frame.connection,
                    },
                    ts,
                );
            }
            if discovery_mentions_rc003(&frame) {
                (context.sink)(
                    EtwFrame::Discovery {
                        connection: frame.connection,
                        mentions_rc003: true,
                    },
                    ts,
                );
            }
        }
        0x1B | 0x1D => {
            let small = if frame.truncated {
                frame.expected_value_len > 0
                    && usize::from(frame.expected_value_len) <= CAST_NOTIFICATION_MAX_VALUE_LEN
            } else {
                !frame.payload.is_empty() && frame.payload.len() <= CAST_NOTIFICATION_MAX_VALUE_LEN
            };
            if !small {
                return;
            }
            let ts = record.EventHeader.TimeStamp;
            (context.sink)(
                EtwFrame::CastNotification {
                    connection: frame.connection,
                    attribute: frame.attribute,
                    truncated: frame.truncated,
                    expected_value_len: frame.expected_value_len,
                    payload: if frame.truncated {
                        Vec::new()
                    } else {
                        frame.payload.to_vec()
                    },
                },
                ts,
            );
        }
        _ => {}
    }
}

fn session_name_wide() -> Vec<u16> {
    SESSION_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

fn properties_buffer() -> (Vec<u64>, usize) {
    let name = session_name_wide();
    let size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() + name.len() * 2;
    let words = size.div_ceil(8) + 1;
    (vec![0u64; words], size)
}

fn query_stats() -> Option<SessionStats> {
    let (mut holder, size) = properties_buffer();
    let properties = holder.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
    let name = session_name_wide();
    unsafe {
        (*properties).Wnode.BufferSize = size as u32;
    }
    let status = unsafe {
        ControlTraceW(
            CONTROLTRACE_HANDLE { Value: 0 },
            windows::core::PCWSTR(name.as_ptr()),
            properties,
            EVENT_TRACE_CONTROL_QUERY,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let properties = unsafe { &*properties };
    Some(SessionStats {
        events_lost: properties.EventsLost,
        real_time_buffers_lost: properties.RealTimeBuffersLost,
    })
}

/// 强制刷写实时会话缓冲。ETW 自动刷写只有整秒粒度（FlushTimer 最小 1s），
/// 按键帧会压批等待 → 事件到回调约 1.3s；上游 Remote Buddy 用 100ms 周期
/// `EVENT_TRACE_CONTROL_FLUSH` 对冲（同机 C# 对照：无 flush 1500-2020ms，
/// 有 flush 114-207ms，2026-12-04 定位）。
fn flush_session(handle: CONTROLTRACE_HANDLE) -> WIN32_ERROR {
    let (mut holder, size) = properties_buffer();
    let properties = holder.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
    unsafe {
        (*properties).Wnode.BufferSize = size as u32;
        ControlTraceW(
            handle,
            windows::core::PCWSTR::null(),
            properties,
            EVENT_TRACE_CONTROL_FLUSH,
        )
    }
}

const FLUSH_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// 运行中的采集会话。Drop 时停止会话并等待处理线程退出。
pub struct EtwSession {
    worker: Option<std::thread::JoinHandle<()>>,
    flush_stop: Option<std::sync::mpsc::Sender<()>>,
    flush_worker: Option<std::thread::JoinHandle<()>>,
}

impl EtwSession {
    /// 启动实时会话；`sink` 在 ETW 回调线程内被调用，必须快速返回
    ///（不得阻塞、不得加长锁）。需要管理员权限；失败返回可诊断的错误。
    pub fn start(sink: FrameSink) -> Result<Self, EtwError> {
        let name = session_name_wide();
        let (mut holder, size) = properties_buffer();
        let properties = holder.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
        unsafe {
            (*properties).Wnode.BufferSize = size as u32;
            (*properties).Wnode.Flags = WNODE_FLAG_TRACED_GUID;
            (*properties).LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
            (*properties).BufferSize = SESSION_BUFFER_SIZE_KB;
            (*properties).MinimumBuffers = SESSION_MINIMUM_BUFFERS;
            (*properties).MaximumBuffers = SESSION_MAXIMUM_BUFFERS;
            (*properties).FlushTimer = SESSION_FLUSH_TIMER_SECONDS;
        }
        let mut handle = CONTROLTRACE_HANDLE { Value: 0 };
        let mut status = unsafe {
            StartTraceW(
                &mut handle,
                windows::core::PCWSTR(name.as_ptr()),
                properties,
            )
        };
        if status == ERROR_ALREADY_EXISTS {
            // 只清理同名残留会话（唯一会话名，不会动别人的）。
            unsafe {
                let _ = ControlTraceW(
                    CONTROLTRACE_HANDLE { Value: 0 },
                    windows::core::PCWSTR(name.as_ptr()),
                    properties,
                    EVENT_TRACE_CONTROL_STOP,
                );
            }
            status = unsafe {
                StartTraceW(
                    &mut handle,
                    windows::core::PCWSTR(name.as_ptr()),
                    properties,
                )
            };
        }
        if status != ERROR_SUCCESS {
            return Err(EtwError::StartTrace(status));
        }
        let enable = unsafe {
            EnableTraceEx2(
                handle,
                &BTHPORT_PROVIDER_GUID,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                TRACE_LEVEL_VERBOSE as u8,
                HCIRAW_KEYWORD,
                0,
                0,
                None,
            )
        };
        if enable != ERROR_SUCCESS {
            unsafe {
                let _ = ControlTraceW(
                    handle,
                    windows::core::PCWSTR(name.as_ptr()),
                    properties,
                    EVENT_TRACE_CONTROL_STOP,
                );
            }
            return Err(EtwError::EnableProvider(enable));
        }

        let context_ptr = Box::into_raw(Box::new(CallbackContext { sink }));
        let name_box: Box<[u16]> = name.into_boxed_slice();
        // OpenTrace 同步执行：失败必须能报告给调用方（否则会话存在却无人消费，
        // 表面"已启动"、实际零事件——2026-12-04 真机门禁定位）。
        let mut logfile = Box::new(EVENT_TRACE_LOGFILEW {
            LoggerName: windows::core::PWSTR(name_box.as_ptr() as *mut u16),
            Anonymous1: EVENT_TRACE_LOGFILEW_0 {
                ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD,
            },
            Anonymous2: EVENT_TRACE_LOGFILEW_1 {
                EventRecordCallback: Some(event_record_callback),
            },
            Context: context_ptr as *mut core::ffi::c_void,
            ..Default::default()
        });
        let trace = unsafe { OpenTraceW(&mut *logfile) };
        if trace.Value == u64::MAX || trace.Value == 0 {
            let last = unsafe { windows::Win32::Foundation::GetLastError() };
            unsafe {
                let _ = ControlTraceW(
                    handle,
                    windows::core::PCWSTR(name_box.as_ptr()),
                    properties,
                    EVENT_TRACE_CONTROL_STOP,
                );
                drop(Box::from_raw(context_ptr));
            }
            return Err(EtwError::OpenTrace(last));
        }
        let worker = {
            // spawn 失败时 closure 会被丢弃、payload 一起消失；上下文 Box 需单独兜底。
            let context_cleanup = context_ptr;
            let payload = WorkerPayload {
                trace,
                context: context_ptr,
                name: name_box,
                logfile,
            };
            let spawned = std::thread::Builder::new()
                .name("bthport-etw".to_owned())
                .spawn(move || payload.run());
            match spawned {
                Ok(worker) => Ok(worker),
                Err(error) => {
                    unsafe { drop(Box::from_raw(context_cleanup)) };
                    Err(error)
                }
            }
        };
        let worker = match worker {
            Ok(worker) => worker,
            Err(_) => {
                unsafe {
                    let name = session_name_wide();
                    let (mut holder, _size) = properties_buffer();
                    let properties = holder.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
                    let _ = ControlTraceW(
                        CONTROLTRACE_HANDLE { Value: 0 },
                        windows::core::PCWSTR(name.as_ptr()),
                        properties,
                        EVENT_TRACE_CONTROL_STOP,
                    );
                    drop(Box::from_raw(context_ptr));
                }
                return Err(EtwError::WorkerSpawn);
            }
        };
        crate::ble::gatt_note("bthport_etw result=started".to_owned());
        let (flush_stop, flush_rx) = std::sync::mpsc::channel::<()>();
        let flush_worker = std::thread::Builder::new()
            .name("bthport-etw-flush".to_owned())
            .spawn(move || {
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) =
                    flush_rx.recv_timeout(FLUSH_INTERVAL)
                {
                    if flush_session(handle) != ERROR_SUCCESS {
                        break;
                    }
                }
            })
            .ok();
        Ok(Self {
            worker: Some(worker),
            flush_stop: Some(flush_stop),
            flush_worker,
        })
    }

    /// 查询会话统计（丢失判定输入，§5.8）。
    pub fn stats(&self) -> Option<SessionStats> {
        query_stats()
    }

    /// 停止会话并等待线程退出（幂等）。
    pub fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        if let Some(flush_stop) = self.flush_stop.take() {
            let _ = flush_stop.send(());
        }
        if let Some(flush_worker) = self.flush_worker.take() {
            let _ = flush_worker.join();
        }
        if let Some(worker) = self.worker.take() {
            let name = session_name_wide();
            let (mut holder, _size) = properties_buffer();
            let properties = holder.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
            let code = unsafe {
                ControlTraceW(
                    CONTROLTRACE_HANDLE { Value: 0 },
                    windows::core::PCWSTR(name.as_ptr()),
                    properties,
                    EVENT_TRACE_CONTROL_STOP,
                )
            };
            if code != ERROR_SUCCESS {
                crate::ble::gatt_note(format!(
                    "bthport_etw result=err reason=session_stop_failed status={}",
                    code.0
                ));
            }
            let _ = worker.join();
        }
    }
}

impl Drop for EtwSession {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reboot_marker_newer_than_boot_means_pending() {
        let boot = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100);
        let before_boot = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(90);
        let after_boot = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(110);
        assert!(reboot_pending_from_times(Some(after_boot), Some(boot)));
        assert!(!reboot_pending_from_times(Some(before_boot), Some(boot)));
        assert!(!reboot_pending_from_times(None, Some(boot)));
        assert!(!reboot_pending_from_times(Some(after_boot), None));
    }

    #[test]
    fn reboot_pending_combines_marker_with_sensitive_report_evidence() {
        // 没有活性证据：维持安装器的保守判断。
        assert!(reboot_pending_with_evidence(true, false));
        // 本次开机已收到完整键盘报告：标记过时，不再提示重启。
        assert!(!reboot_pending_with_evidence(true, true));
        // 标记本身已过期（已重启）：无论活性都无需提示。
        assert!(!reboot_pending_with_evidence(false, false));
        assert!(!reboot_pending_with_evidence(false, true));
    }

    fn full_packet(connection: u16, att: &[u8]) -> Vec<u8> {
        let mut packet = Vec::new();
        let l2cap_len = att.len() as u16;
        let acl_len = l2cap_len + 4;
        packet.extend_from_slice(&(connection | 0x2000).to_le_bytes());
        packet.extend_from_slice(&acl_len.to_le_bytes());
        packet.extend_from_slice(&l2cap_len.to_le_bytes());
        packet.extend_from_slice(&L2CAP_CID_ATT.to_le_bytes());
        packet.extend_from_slice(att);
        packet
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn full_key_report_frame_is_decoded_from_spike_vector() {
        // 2026-12-04 19:04 实测：返回按下（含脱敏前完整 8 字节值）。
        let packet = hex_bytes("00220f000b0004001b64000000f10000000000");
        let frame = parse_att_frame(&packet).expect("frame");
        assert_eq!(frame.connection, 0x0200);
        assert_eq!(frame.opcode, 0x1B);
        assert_eq!(frame.attribute, KEY_REPORT_ATTRIBUTE);
        assert!(!frame.truncated);
        assert_eq!(decode_report_usages(frame.payload), Some(vec![0x00F1]));
    }

    #[test]
    fn redacted_key_report_from_pre_reboot_round_is_flagged() {
        // 2026-12-04 18:53 实测（配置未生效）：值被剥离，只剩 3 字节 ATT 头。
        let packet = hex_bytes("00220f000b0004001b6400");
        let frame = parse_att_frame(&packet).expect("frame");
        assert!(frame.truncated);
        assert_eq!(frame.expected_value_len, 8);
        assert!(frame.payload.is_empty());
    }

    #[test]
    fn release_report_yields_no_usages() {
        let packet = hex_bytes("00220f000b0004001b64000000000000000000");
        let frame = parse_att_frame(&packet).expect("frame");
        assert_eq!(decode_report_usages(frame.payload), Some(vec![]));
    }

    #[test]
    fn non_att_channel_is_rejected() {
        let mut packet = full_packet(0x0200, &[0x1B, 0x64, 0x00]);
        packet[6] = 0x40; // HID control channel, not ATT
        assert!(parse_att_frame(&packet).is_none());
    }

    #[test]
    fn tracker_emits_down_up_edges_once() {
        let mut tracker = KeyReportTracker::default();
        assert_eq!(
            tracker.apply(&[0x00F1]),
            vec![KeyEdge {
                usage: 0x00F1,
                down: true
            }]
        );
        // 重复报告不重复 DOWN。
        assert_eq!(tracker.apply(&[0x00F1]), vec![]);
        assert_eq!(
            tracker.apply(&[]),
            vec![KeyEdge {
                usage: 0x00F1,
                down: false
            }]
        );
        assert!(tracker.release_all().is_empty());
    }

    #[test]
    fn tracker_ms_since_release_synthesizes_all_ups() {
        let mut tracker = KeyReportTracker::default();
        tracker.apply(&[0x0080]);
        let edges = tracker.release_all();
        assert_eq!(
            edges,
            vec![KeyEdge {
                usage: 0x0080,
                down: false
            }]
        );
        assert!(!tracker.is_held());
    }

    #[test]
    fn usage_mapping_covers_the_three_keys() {
        assert_eq!(button_for_usage(0x00F1), Some(RemoteButton::Back));
        assert_eq!(button_for_usage(0x0080), Some(RemoteButton::VolumeUp));
        assert_eq!(button_for_usage(0x0081), Some(RemoteButton::VolumeDown));
        assert_eq!(button_for_usage(0x003E), None); // F5 由语音层处理
        assert_eq!(button_for_usage(0x0004), None);
    }

    #[test]
    fn discovery_response_with_rc003_service_uuid_is_detected() {
        // 2026-12-04 第 6 轮实测：Read By Group Type Response 内 AB5E01 服务。
        let att = hex_bytes("11140003080364b617f601af7dbc054f215a01005eab");
        let packet = full_packet(0x0200, &att);
        let frame = parse_att_frame(&packet).expect("frame");
        assert_eq!(frame.opcode, 0x11);
        assert!(discovery_mentions_rc003(&frame));
    }

    #[test]
    fn discovery_response_with_xiaomi_vendor_uuid_is_detected() {
        let att = hex_bytes("111400050d05789b258c9241360fa2c2422c01007a8a");
        let packet = full_packet(0x0200, &att);
        let frame = parse_att_frame(&packet).expect("frame");
        assert!(discovery_mentions_rc003(&frame));
    }

    #[test]
    fn discovery_response_with_google_key_service_uuid_is_detected_as_chromecast() {
        // 2026-12-24 真机 ETW 实测：Read By Group Type Response 内 D343BFC0 服务。
        let att = hex_bytes("11142c00370064b617f601af7dbc054f215ac0bf43d3");
        let packet = full_packet(0x0201, &att);
        let frame = parse_att_frame(&packet).expect("frame");
        assert_eq!(frame.opcode, 0x11);
        assert!(discovery_mentions_chromecast(&frame));
        assert!(!discovery_mentions_rc003(&frame));
        // ATVV 服务的响应不应被当成 Google 键服务。
        let att = hex_bytes("11143800400064b617f601af7dbc054f215a01005eab");
        let packet = full_packet(0x0201, &att);
        let frame = parse_att_frame(&packet).expect("frame");
        assert!(!discovery_mentions_chromecast(&frame));
    }

    #[test]
    fn discovery_response_with_other_uuids_is_ignored() {
        // Read By Group Type：0x180F（电量）与 0x180A（设备信息）。
        let att = hex_bytes("11060100040001181d00250000182e0034000f18");
        let packet = full_packet(0x0200, &att);
        let frame = parse_att_frame(&packet).expect("frame");
        assert!(!discovery_mentions_rc003(&frame));
    }

    #[test]
    fn binding_state_binds_after_discovery_and_gates_reports() {
        let mut state = BindingState::default();
        let discovery_att = hex_bytes("11140003080364b617f601af7dbc054f215a01005eab");
        let discovery = full_packet(0x0200, &discovery_att);
        let frame = parse_att_frame(&discovery).unwrap();
        assert!(state.observe(&frame).is_none());
        assert_eq!(state.bound_handle(), Some(0x0200));
        assert_eq!(state.epoch(), 1);

        let report = hex_bytes("00220f000b0004001b64000000f10000000000");
        let frame = parse_att_frame(&report).unwrap();
        assert_eq!(state.observe(&frame).map(|edges| edges.len()), Some(1));

        let release = hex_bytes("00220f000b0004001b64000000000000000000");
        let frame = parse_att_frame(&release).unwrap();
        assert_eq!(state.observe(&frame).map(|edges| edges.len()), Some(1));

        let edges = state.release();
        assert!(edges.is_empty());
        assert_eq!(state.bound_handle(), None);
    }

    #[test]
    fn expected_known_discovery_prefers_latest_and_rejects_known_other() {
        let mut state = BindingState::default();
        let target = [0x6B, 0xB7, 0xB1, 0x40, 0x55, 0xE8];
        let other = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        // 另一台遥控器的连接已知（映射到 other 地址，但预期地址是 target）。
        state.observe_connection_complete(0x0200, &other, &target);
        // 未知连接的新发现（预期刚发布）→ 直接改绑。
        state.observe_discovery_expected(0x0300, Some(target), true);
        assert_eq!(state.bound_handle(), Some(0x0300));
        assert!(state.is_dispatch_ready());
        // 已知非目标连接的发现不得把绑定抢走。
        state.observe_discovery_expected(0x0200, Some(target), true);
        assert_eq!(state.bound_handle(), Some(0x0300));
        assert!(state.is_dispatch_ready());
        // 会话绑定后，非目标的迟到发现忽略。
        state.observe_discovery_expected(0x0400, Some(target), false);
        assert_eq!(state.bound_handle(), Some(0x0300));
        assert!(state.is_dispatch_ready());
    }

    #[test]
    fn reconcile_clears_ambiguity_for_expected_connection() {
        let mut state = BindingState::default();
        let target = [0x6B, 0xB7, 0xB1, 0x40, 0x55, 0xE8];
        let other = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        state.observe_connection_complete(0x0300, &target, &other);
        // 两台遥控器的发现响应各成候选 → ambiguous（fail-closed）。
        state.observe_discovery(0x0200);
        state.observe_discovery(0x0300);
        assert!(!state.is_dispatch_ready());
        // 预期地址确认后，歧义清除、权威确立、调度就绪。
        let _ = state.reconcile(Some(target));
        assert_eq!(state.bound_handle(), Some(0x0300));
        assert!(state.is_dispatch_ready());
    }

    #[test]
    fn reconcile_binds_expected_connection_without_discovery() {
        let mut state = BindingState::default();
        let target = [0x6B, 0xB7, 0xB1, 0x40, 0x55, 0xE8];
        let other = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
        // 连接完成早于预期地址发布：当时 expected 是旧地址/空，未绑定。
        state.observe_connection_complete(0x0200, &target, &other);
        assert_eq!(state.bound_handle(), None);
        // 地址发布后的下一拍 reconcile 直接绑定目标连接。
        let _ = state.reconcile(Some(target));
        assert_eq!(state.bound_handle(), Some(0x0200));
        assert!(state.is_dispatch_ready());
        // 已绑定后重复 reconcile 不再产生副作用。
        assert!(state.reconcile(Some(target)).is_empty());
        // 断开清理连接表；再次 reconcile 不绑定。
        state.forget_connection(0x0200);
        state.release();
        let _ = state.reconcile(Some(target));
        assert_eq!(state.bound_handle(), None);
    }

    #[test]
    fn authoritative_binding_ignores_other_connection_discovery() {
        let mut state = BindingState::default();
        let expected = [0x6B, 0xB7, 0xB1, 0x40, 0x55, 0xE8];
        state.observe_connection_complete(0x0200, &expected, &expected);
        assert_eq!(state.bound_handle(), Some(0x0200));
        assert!(state.is_dispatch_ready());

        // 另一台遥控器的发现响应不得把状态拖入 ambiguous（fail-closed）。
        state.observe_discovery(0x0300);
        assert_eq!(state.bound_handle(), Some(0x0200));
        assert!(state.is_dispatch_ready());

        // 非目标连接的 0x0064 通知不产生边沿；目标连接正常。
        assert!(state
            .observe_notification(0x0300, false, &[0x0028])
            .is_none());
        assert!(state
            .observe_notification(0x0200, false, &[0x0028])
            .is_some());
    }

    #[test]
    fn binding_state_waits_for_discovery_before_dispatching() {
        let mut state = BindingState::default();
        let report = hex_bytes("00220f000b0004001b64000000f10000000000");
        let frame = parse_att_frame(&report).unwrap();
        assert!(state.observe(&frame).is_none());
        assert_eq!(state.bound_handle(), None);
    }

    #[test]
    fn truncated_reports_are_never_dispatched() {
        let mut state = BindingState::default();
        let discovery_att = hex_bytes("11140003080364b617f601af7dbc054f215a01005eab");
        let discovery_packet = full_packet(0x0200, &discovery_att);
        let frame = parse_att_frame(&discovery_packet).unwrap();
        state.observe(&frame);
        let redacted = hex_bytes("00220f000b0004001b6400");
        let frame = parse_att_frame(&redacted).unwrap();
        assert!(state.observe(&frame).is_none());
    }

    #[test]
    fn second_candidate_handle_makes_binding_ambiguous() {
        let mut state = BindingState::default();
        let discovery_att = hex_bytes("11140003080364b617f601af7dbc054f215a01005eab");
        let first = full_packet(0x0200, &discovery_att);
        let frame = parse_att_frame(&first).unwrap();
        state.observe(&frame);
        let second = full_packet(0x0201, &discovery_att);
        let frame = parse_att_frame(&second).unwrap();
        state.observe(&frame);
        let report = hex_bytes("00220f000b0004001b64000000f10000000000");
        // 歧义后即使是已绑定句柄的报告也不派发。
        let mut report_packet = report.clone();
        report_packet[1] = 0x20;
        let frame = parse_att_frame(&report_packet).unwrap();
        assert!(state.observe(&frame).is_none());
    }

    #[test]
    fn recovery_baseline_suppresses_replay_and_phantom_ups() {
        let mut state = BindingState::default();
        state.observe_discovery(0x0200);
        // 真实按下 → DOWN 派发。
        assert_eq!(
            state.observe_notification(0x0200, false, &[0x00F1]),
            Some(vec![KeyEdge {
                usage: 0x00F1,
                down: true
            }])
        );
        // 统计丢失（链路仍在）：保留绑定，只收尾已派发的手势。
        let released = state.release_held_keep_binding();
        assert_eq!(
            released,
            vec![KeyEdge {
                usage: 0x00F1,
                down: false
            }]
        );
        assert_eq!(state.bound_handle(), Some(0x0200));
        state.mark_recovering();
        assert!(!state.is_dispatch_ready());
        // 恢复后的首份可信报告仍按住 Back：只建基线，不重放 DOWN（§5.8）。
        let edges = state
            .observe_notification(0x0200, false, &[0x00F1])
            .expect("baseline report");
        assert!(edges.is_empty(), "基线不得重放 DOWN");
        assert!(state.is_dispatch_ready());
        // 随后松开：基线键不产生幻影 UP。
        let edges = state
            .observe_notification(0x0200, false, &[])
            .expect("release report");
        assert!(edges.is_empty(), "held_since_recovery 不得合成 UP");
        // 下一次真实按下才恢复派发。
        let edges = state
            .observe_notification(0x0200, false, &[0x00F1])
            .expect("real press");
        assert_eq!(
            edges,
            vec![KeyEdge {
                usage: 0x00F1,
                down: true
            }]
        );
    }

    #[test]
    fn release_all_never_emits_phantom_ups_for_baseline_keys() {
        let mut tracker = KeyReportTracker::default();
        tracker.baseline_next_report();
        assert!(tracker.apply(&[0x00F1]).is_empty());
        assert!(tracker.release_all().is_empty());
    }

    #[test]
    fn loss_detector_flags_growth_and_query_failure() {
        let mut detector = LossDetector::default();
        assert_eq!(
            detector.observe(Some(SessionStats {
                events_lost: 0,
                real_time_buffers_lost: 0
            })),
            LossVerdict::NoBaseline
        );
        assert_eq!(
            detector.observe(Some(SessionStats {
                events_lost: 0,
                real_time_buffers_lost: 0
            })),
            LossVerdict::Trusted
        );
        assert_eq!(
            detector.observe(Some(SessionStats {
                events_lost: 2,
                real_time_buffers_lost: 0
            })),
            LossVerdict::Untrusted(LossReason::EventsLost)
        );
        assert_eq!(
            detector.observe(None),
            LossVerdict::Untrusted(LossReason::QueryFailed)
        );
    }

    #[test]
    fn event_payload_layout_matches_spike_vectors() {
        // raw 布局：kind@3，len@4..8，packet@8..
        let mut user_data = vec![0u8, 0, 0, 3, 11, 0, 0, 0];
        user_data.extend_from_slice(&hex_bytes("00220f000b0004001b6400"));
        let (kind, packet) = parse_event_payload(&user_data).expect("payload");
        assert_eq!(kind, 3);
        assert_eq!(packet.len(), 11);
        assert!(parse_att_frame(packet).is_some());
        // 声明长度超出可用数据 → 拒绝。
        let mut bad = user_data.clone();
        bad[4] = 0xFF;
        assert!(parse_event_payload(&bad).is_none());
    }

    #[test]
    fn hci_disconnect_is_parsed_and_ignores_other_events() {
        // 连接句柄 0x0200 的 Disconnection Complete（LE 字节序 00 02）。
        // 旧样本只有 5 字节（缺原因码）：句柄照常返回，原因码为 None。
        assert_eq!(
            parse_hci_disconnect(&hex_bytes("0504000002")),
            Some((0x0200, None))
        );
        // 完整包：status + 句柄 + reason（0x08 监督超时 / 0x13 对端主动断开 / 0x16 本机主动断开）。
        assert_eq!(
            parse_hci_disconnect(&hex_bytes("050400000208")),
            Some((0x0200, Some(0x08)))
        );
        assert_eq!(
            parse_hci_disconnect(&hex_bytes("050400000213")),
            Some((0x0200, Some(0x13)))
        );
        assert_eq!(
            parse_hci_disconnect(&hex_bytes("050400000216")),
            Some((0x0200, Some(0x16)))
        );
        // 参数长度不是 4 / 状态非零 / ATT 帧形状：都不算断开。
        assert_eq!(parse_hci_disconnect(&hex_bytes("050600000200")), None);
        assert_eq!(parse_hci_disconnect(&hex_bytes("0504010002")), None);
        assert_eq!(
            parse_hci_disconnect(&hex_bytes("00220f000b0004001b6400")),
            None
        );
    }

    #[test]
    fn registry_state_configuration_rule() {
        let configured = RegistryState {
            etw_log_sensitive_data: Some(1),
            max_etw_bytes: Some(1024),
            etw_drop_large_events: Some(0),
        };
        assert!(configured.configured());
        assert!(!RegistryState::default().configured());
        assert!(!RegistryState {
            etw_log_sensitive_data: Some(1),
            max_etw_bytes: Some(512),
            etw_drop_large_events: Some(0)
        }
        .configured());
    }

    #[test]
    fn etw_session_buffers_tolerate_whole_machine_hci_traffic() {
        // 1.9.90 现场：BufferSize=1KB / MaximumBuffers=8 时，整机 HCI 原始日志
        // 在其他 BLE 设备（键鼠等）活动期间持续 EventsLost。缓冲池必须覆盖整机
        // 流量突发，而低延时靠 100ms 强制 Flush，不靠小缓冲。
        assert!(
            SESSION_BUFFER_SIZE_KB >= 4,
            "ETW 文档要求 BufferSize 至少 4KB"
        );
        assert!(SESSION_MAXIMUM_BUFFERS >= 16);
        assert!(SESSION_BUFFER_SIZE_KB as u64 * SESSION_MAXIMUM_BUFFERS as u64 >= 1024);
        assert_eq!(SESSION_FLUSH_TIMER_SECONDS, 1);
    }
}
