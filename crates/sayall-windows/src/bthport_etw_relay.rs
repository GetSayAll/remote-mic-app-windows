//! RC003 ETW 中继（生产承载，§5.6）：应用侧管道服务器。
//!
//! 机器级采集服务反连本管道（`H` + 32 字节令牌 hello，令牌与手机中继同源），
//! 之后单向推送记录（长度内联、无需应答）：
//!
//! ```text
//! D conn:2                       发现响应含 RC003 服务 UUID（绑定证据）
//! K conn:2 flags:1 len:1 value.. 0x0064 通知（truncated=1 时 len=0）
//! T                              统计可信心跳（服务端约 1s 一次）
//! L reason:1                     统计丢失 / 查询失败（1=EventsLost 2=Buffers 3=Query）
//! P conn:2                       HCI 断开（旧格式：无原因码）
//! Q conn:2 reason:1              HCI 断开含原因码（0x08 超时 / 0x13 对端主动 / 0x16 本机主动）
//! ```
//!
//! 管道只在「全按键开关」意图开启时创建；关闭即断开，服务端自动重连等待。
//! 隐私：服务端在采集侧只转发 RC003 UUID 的发现响应与 0x0064 报告，其余 BLE
//! 流量不出服务进程。

use crate::bthport_etw::{EtwFrame, LossReason, PipelineEvent};
use crate::relay_common::{create_pipe_instance, read_token, PipeSecurity, TOKEN_HELLO, TOKEN_LEN};
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{ConnectNamedPipe, DisconnectNamedPipe, PeekNamedPipe};

pub const PIPE_PREFIX: &str = r"\\.\pipe\SayAll.BthPortEtwRelay.v1.";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_PROBE: Duration = Duration::from_millis(20);
const INTENT_POLL: Duration = Duration::from_millis(500);

const RECORD_DISCOVERY: u8 = b'D';
const RECORD_KEY: u8 = b'K';
const RECORD_TRUSTED: u8 = b'T';
const RECORD_LOSS: u8 = b'L';
const RECORD_DISCONNECT: u8 = b'P';
/// HCI 断开含原因码：conn:2 + reason:1（新采集器使用；旧 `P` 记录继续兼容）。
const RECORD_DISCONNECT_REASON: u8 = b'Q';
/// LE 连接完成：conn:2 + 对端地址:6（LE 字节序）。
const RECORD_CONNECT: u8 = b'C';
/// Chromecast 连接识别：conn:2（发现响应含 Google 键服务 UUID）。
const RECORD_CAST_DISCOVERY: u8 = b'G';
/// Chromecast 小尺寸通知：conn:2 + attr:2 + flags:1 + value(<=16)。
/// flags = (expected/actual len << 1) | truncated。
const RECORD_CAST_KEY: u8 = b'N';

/// 记录编码（服务端采集器使用；与 [`RecordReader`] 严格互为逆）。
pub mod encode {
    use super::{
        RECORD_CAST_DISCOVERY, RECORD_CAST_KEY, RECORD_CONNECT, RECORD_DISCONNECT,
        RECORD_DISCONNECT_REASON, RECORD_DISCOVERY, RECORD_KEY, RECORD_LOSS, RECORD_TRUSTED,
    };

    pub fn discovery(connection: u16) -> [u8; 3] {
        let [low, high] = connection.to_le_bytes();
        [RECORD_DISCOVERY, low, high]
    }

    /// 无原因码走旧 3 字节 `P` 记录；有原因码走 4 字节 `Q` 记录（见模块头）。
    pub fn disconnect(connection: u16, reason: Option<u8>) -> Vec<u8> {
        let [low, high] = connection.to_le_bytes();
        match reason {
            Some(reason) => vec![RECORD_DISCONNECT_REASON, low, high, reason],
            None => vec![RECORD_DISCONNECT, low, high],
        }
    }

    pub fn connection(connection: u16, address: &[u8; 6]) -> [u8; 9] {
        let [low, high] = connection.to_le_bytes();
        let mut out = [0u8; 9];
        out[0] = RECORD_CONNECT;
        out[1] = low;
        out[2] = high;
        out[3..9].copy_from_slice(address);
        out
    }

    pub fn cast_discovery(connection: u16) -> [u8; 3] {
        let [low, high] = connection.to_le_bytes();
        [RECORD_CAST_DISCOVERY, low, high]
    }

    /// Chromecast 小尺寸通知；截断时只记录 expected_value_len，不携带 value。
    /// 非截断时长度取实际 value 长度；截断时调用方传入 ETW 报告的期望长度。
    pub fn cast_notification(
        connection: u16,
        attribute: u16,
        truncated: bool,
        expected_value_len: u16,
        payload: &[u8],
    ) -> Option<Vec<u8>> {
        let len = if truncated {
            usize::from(expected_value_len)
        } else {
            payload.len()
        };
        if len > crate::bthport_etw::CAST_NOTIFICATION_MAX_VALUE_LEN {
            return None;
        }
        let [conn_low, conn_high] = connection.to_le_bytes();
        let [attr_low, attr_high] = attribute.to_le_bytes();
        let flags = ((len as u8) << 1) | u8::from(truncated);
        let mut out = Vec::with_capacity(6 + len);
        out.extend_from_slice(&[
            RECORD_CAST_KEY,
            conn_low,
            conn_high,
            attr_low,
            attr_high,
            flags,
        ]);
        if truncated {
            if !payload.is_empty() {
                return None;
            }
        } else {
            out.extend_from_slice(payload);
        }
        Some(out)
    }

    /// 0x0064 通知记录；值最长 127 字节（长度打包进 flags 高 7 位）。
    pub fn key_report(connection: u16, truncated: bool, value: &[u8]) -> Option<Vec<u8>> {
        if value.len() > 127 {
            return None;
        }
        let [low, high] = connection.to_le_bytes();
        let flags = ((value.len() as u8) << 1) | u8::from(truncated);
        let mut out = Vec::with_capacity(4 + value.len());
        out.extend_from_slice(&[RECORD_KEY, low, high, flags]);
        out.extend_from_slice(value);
        Some(out)
    }

    pub fn trusted() -> [u8; 1] {
        [RECORD_TRUSTED]
    }

    /// 丢失原因码：1=EventsLost 2=BuffersLost 3=QueryFailed 4=Overflow。
    pub fn loss(code: u8) -> [u8; 2] {
        [RECORD_LOSS, code]
    }
}

/// 流式记录读取：`feed` 累积字节，返回已完整的记录；未知类型视为协议错误，
/// 清空缓冲等待重连（fail-closed，绝不猜测）。
#[derive(Debug, Default)]
pub struct RecordReader {
    buffer: Vec<u8>,
}

impl RecordReader {
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<PipelineEvent>, ()> {
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        loop {
            let Some(consumed) = Self::next_record(&self.buffer, &mut events)? else {
                return Ok(events);
            };
            self.buffer.drain(..consumed);
        }
    }

    /// 返回已消费字节数；`None` = 数据不足。
    fn next_record(buffer: &[u8], events: &mut Vec<PipelineEvent>) -> Result<Option<usize>, ()> {
        let Some(&kind) = buffer.first() else {
            return Ok(None);
        };
        match kind {
            RECORD_CONNECT => {
                if buffer.len() < 9 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                let mut address = [0u8; 6];
                address.copy_from_slice(&buffer[3..9]);
                events.push(PipelineEvent::Frame(EtwFrame::ConnectionComplete {
                    connection,
                    address,
                }));
                Ok(Some(9))
            }
            RECORD_DISCOVERY => {
                if buffer.len() < 3 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                events.push(PipelineEvent::Frame(EtwFrame::Discovery {
                    connection,
                    mentions_rc003: true,
                }));
                Ok(Some(3))
            }
            RECORD_DISCONNECT => {
                if buffer.len() < 3 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                events.push(PipelineEvent::Disconnected {
                    connection,
                    reason: None,
                });
                Ok(Some(3))
            }
            RECORD_DISCONNECT_REASON => {
                if buffer.len() < 4 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                events.push(PipelineEvent::Disconnected {
                    connection,
                    reason: Some(buffer[3]),
                });
                Ok(Some(4))
            }
            RECORD_KEY => {
                if buffer.len() < 4 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                let truncated = buffer[3] & 1 == 1;
                let len = buffer[3] >> 1;
                let total = 4 + len as usize;
                if buffer.len() < total {
                    return Ok(None);
                }
                let usages = if truncated {
                    Vec::new()
                } else {
                    crate::bthport_etw::decode_report_usages(&buffer[4..total]).unwrap_or_default()
                };
                events.push(PipelineEvent::Frame(EtwFrame::KeyReport {
                    connection,
                    truncated,
                    expected_value_len: 8,
                    usages,
                }));
                Ok(Some(total))
            }
            RECORD_CAST_DISCOVERY => {
                if buffer.len() < 3 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                events.push(PipelineEvent::Frame(EtwFrame::CastDiscovery { connection }));
                Ok(Some(3))
            }
            RECORD_CAST_KEY => {
                if buffer.len() < 6 {
                    return Ok(None);
                }
                let connection = u16::from_le_bytes([buffer[1], buffer[2]]);
                let attribute = u16::from_le_bytes([buffer[3], buffer[4]]);
                let truncated = buffer[5] & 1 == 1;
                let len = usize::from(buffer[5] >> 1);
                if len > crate::bthport_etw::CAST_NOTIFICATION_MAX_VALUE_LEN {
                    return Err(());
                }
                let total = if truncated { 6 } else { 6 + len };
                if buffer.len() < total {
                    return Ok(None);
                }
                events.push(PipelineEvent::Frame(EtwFrame::CastNotification {
                    connection,
                    attribute,
                    truncated,
                    expected_value_len: len as u16,
                    payload: if truncated {
                        Vec::new()
                    } else {
                        buffer[6..total].to_vec()
                    },
                }));
                Ok(Some(total))
            }
            RECORD_TRUSTED => {
                events.push(PipelineEvent::Trusted);
                Ok(Some(1))
            }
            RECORD_LOSS => {
                if buffer.len() < 2 {
                    return Ok(None);
                }
                let reason = match buffer[1] {
                    1 => LossReason::EventsLost,
                    2 => LossReason::BuffersLost,
                    4 => LossReason::Overflow,
                    _ => LossReason::QueryFailed,
                };
                events.push(PipelineEvent::Loss(reason));
                Ok(Some(2))
            }
            _ => Err(()),
        }
    }
}

/// 中继附着成功时的补偿回调（生产：触发一次 BLE 重连，让 Uncached 服务发现
/// 一定落在采集器就位之后——否则首连发现会先于管道建立，绑定永远错过）。
pub type AttachNotify = Arc<dyn Fn() + Send + Sync>;

/// 启动中继宿主线程；令牌缺失（服务未安装）时返回 false。
pub(crate) fn spawn(
    intent: Arc<AtomicBool>,
    events: mpsc::Sender<PipelineEvent>,
    on_attach: Option<AttachNotify>,
) -> bool {
    let Some(token) = read_token() else {
        crate::ble::gatt_note(
            "three_key_etw result=disabled reason=relay_token_missing".to_owned(),
        );
        return false;
    };
    let security = match PipeSecurity::build() {
        Some(security) => security,
        None => {
            crate::ble::gatt_note("three_key_etw result=disabled reason=pipe_security".to_owned());
            return false;
        }
    };
    let name = format!("{}{}", PIPE_PREFIX, std::process::id());
    let spawned = thread::Builder::new()
        .name("bthport-etw-relay".to_owned())
        .spawn(move || relay_loop(name, token, security, intent, events, on_attach))
        .is_ok();
    if spawned {
        crate::ble::gatt_note("three_key_etw result=relay_host_started mode=service".to_owned());
    }
    spawned
}

fn relay_loop(
    name: String,
    token: [u8; TOKEN_LEN],
    security: PipeSecurity,
    intent: Arc<AtomicBool>,
    events: mpsc::Sender<PipelineEvent>,
    on_attach: Option<AttachNotify>,
) {
    loop {
        if !intent.load(Ordering::Relaxed) {
            thread::sleep(INTENT_POLL);
            continue;
        }
        let pipe = match create_pipe_instance(&name, &security) {
            Ok(pipe) => pipe,
            Err(error) => {
                crate::ble::gatt_note(format!("bthport_etw_relay accept=err reason={error}"));
                thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        let connected = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle() as _), None) };
        let error = std::io::Error::last_os_error();
        let already = error.raw_os_error() == Some(535); // ERROR_PIPE_CONNECTED
        if connected.is_err() && !already {
            crate::ble::gatt_note(format!("bthport_etw_relay accept=err reason={error}"));
            continue;
        }
        if !read_hello(&pipe, &token) {
            crate::ble::gatt_note("bthport_etw_relay result=err reason=token_rejected".to_owned());
            unsafe {
                let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
            }
            continue;
        }
        crate::ble::gatt_note("bthport_etw_relay result=attached".to_owned());
        if let Some(notify) = on_attach.as_ref() {
            // 采集器已就位：重连一次补做 Uncached 服务发现（绑定前提，§5.4）。
            notify();
        }
        serve_link(&pipe, &intent, &events);
        unsafe {
            let _ = DisconnectNamedPipe(HANDLE(pipe.as_raw_handle() as _));
        }
        crate::ble::gatt_note("bthport_etw_relay result=detached".to_owned());
    }
}

fn read_hello(pipe: &std::fs::File, token: &[u8; TOKEN_LEN]) -> bool {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let read = |count: usize| -> Option<Vec<u8>> {
        let handle = HANDLE(pipe.as_raw_handle() as _);
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            if Instant::now() >= deadline {
                return None;
            }
            let mut available = 0u32;
            let ok = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) };
            if ok.is_err() {
                return None;
            }
            if available == 0 {
                thread::sleep(Duration::from_millis(20));
                continue;
            }
            let mut buffer = [0u8; 64];
            let want = (count - out.len()).min(buffer.len());
            let mut file = pipe;
            match file.read(&mut buffer[..want]) {
                Ok(read) if read > 0 => out.extend_from_slice(&buffer[..read]),
                _ => return None,
            }
        }
        Some(out)
    };
    read(1).as_deref() == Some(&[TOKEN_HELLO]) && read(TOKEN_LEN).as_deref() == Some(token)
}

fn serve_link(
    pipe: &std::fs::File,
    intent: &Arc<AtomicBool>,
    events: &mpsc::Sender<PipelineEvent>,
) {
    let mut reader = RecordReader::default();
    let mut buffer = [0u8; 512];
    loop {
        if !intent.load(Ordering::Relaxed) {
            return;
        }
        let handle = HANDLE(pipe.as_raw_handle() as _);
        let mut available = 0u32;
        let peek = unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) };
        if peek.is_err() {
            return; // 服务端断开（或管道失效）：等待重连
        }
        if available == 0 {
            thread::sleep(IDLE_PROBE);
            continue;
        }
        let mut file = pipe;
        match file.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(read) => match reader.feed(&buffer[..read]) {
                Ok(batch) => {
                    for event in batch {
                        if events.send(event).is_err() {
                            return; // 管线已退出
                        }
                    }
                }
                Err(()) => {
                    crate::ble::gatt_note(
                        "bthport_etw_relay result=err reason=protocol_violation".to_owned(),
                    );
                    return;
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_record(connection: u16, flags: u8, value: &[u8]) -> Vec<u8> {
        let mut out = vec![RECORD_KEY];
        out.extend_from_slice(&connection.to_le_bytes());
        out.push(flags | ((value.len() as u8) << 1));
        out.extend_from_slice(value);
        out
    }

    #[test]
    fn chromecast_records_round_trip_across_chunk_boundaries() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&encode::cast_discovery(0x0201));
        let payload = [0x07, 0, 0, 0, 0, 0, 0, 0];
        stream.extend_from_slice(
            &encode::cast_notification(0x0201, 0x0029, false, 8, &payload).expect("cast key"),
        );
        stream.extend_from_slice(
            &encode::cast_notification(0x0201, 0x0029, true, 8, &[]).expect("truncated"),
        );
        let mut reader = RecordReader::default();
        let mut events = Vec::new();
        for chunk in stream.chunks(2) {
            events.extend(reader.feed(chunk).expect("valid stream"));
        }
        assert_eq!(events.len(), 3);
        assert_eq!(
            events[0],
            PipelineEvent::Frame(EtwFrame::CastDiscovery { connection: 0x0201 })
        );
        assert_eq!(
            events[1],
            PipelineEvent::Frame(EtwFrame::CastNotification {
                connection: 0x0201,
                attribute: 0x0029,
                truncated: false,
                expected_value_len: 8,
                payload: payload.to_vec(),
            })
        );
        assert_eq!(
            events[2],
            PipelineEvent::Frame(EtwFrame::CastNotification {
                connection: 0x0201,
                attribute: 0x0029,
                truncated: true,
                expected_value_len: 8,
                payload: Vec::new(),
            })
        );
        assert!(
            encode::cast_notification(0x0201, 0x0029, false, 17, &[0u8; 17]).is_none(),
            "payloads longer than the cap are rejected"
        );
    }

    #[test]
    fn parses_records_across_chunk_boundaries() {
        let mut stream = Vec::new();
        stream.push(RECORD_DISCOVERY);
        stream.extend_from_slice(&0x0200u16.to_le_bytes());
        stream.extend_from_slice(&key_record(0x0200, 0, &[0, 0, 0xF1, 0, 0, 0, 0, 0]));
        stream.push(RECORD_TRUSTED);
        stream.push(RECORD_LOSS);
        stream.push(2);
        stream.push(RECORD_DISCONNECT);
        stream.extend_from_slice(&0x0200u16.to_le_bytes());
        stream.push(RECORD_DISCONNECT_REASON);
        stream.extend_from_slice(&0x0200u16.to_le_bytes());
        stream.push(0x13);
        let mut reader = RecordReader::default();
        let mut events = Vec::new();
        for chunk in stream.chunks(3) {
            events.extend(reader.feed(chunk).expect("valid stream"));
        }
        assert_eq!(events.len(), 6);
        assert!(matches!(
            &events[0],
            PipelineEvent::Frame(EtwFrame::Discovery { .. })
        ));
        assert!(matches!(
            &events[1],
            PipelineEvent::Frame(EtwFrame::KeyReport { usages, .. }) if usages == &[0x00F1]
        ));
        assert_eq!(events[2], PipelineEvent::Trusted);
        assert_eq!(events[3], PipelineEvent::Loss(LossReason::BuffersLost));
        assert_eq!(
            events[4],
            PipelineEvent::Disconnected {
                connection: 0x0200,
                reason: None,
            }
        );
        assert_eq!(
            events[5],
            PipelineEvent::Disconnected {
                connection: 0x0200,
                reason: Some(0x13),
            }
        );
    }

    #[test]
    fn truncated_key_record_carries_no_value() {
        let record = key_record(0x0200, 1, &[]);
        let mut reader = RecordReader::default();
        let events = reader.feed(&record).expect("valid");
        match &events[0] {
            PipelineEvent::Frame(EtwFrame::KeyReport {
                truncated, usages, ..
            }) => {
                assert!(truncated);
                assert!(usages.is_empty());
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn unknown_record_type_is_a_protocol_error() {
        let mut reader = RecordReader::default();
        assert!(reader.feed(b"Z").is_err());
    }

    #[test]
    fn encoder_round_trips_through_the_reader() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&encode::discovery(0x0200));
        stream.extend_from_slice(
            &encode::key_report(0x0200, false, &[0, 0, 0x80, 0, 0, 0, 0, 0]).expect("key"),
        );
        stream.extend_from_slice(&encode::trusted());
        stream.extend_from_slice(&encode::loss(4));
        stream.extend_from_slice(&encode::disconnect(0x0200, None));
        stream.extend_from_slice(&encode::disconnect(0x0200, Some(0x08)));
        let mut reader = RecordReader::default();
        let events = reader.feed(&stream).expect("valid stream");
        assert_eq!(events.len(), 6);
        assert!(matches!(
            &events[0],
            PipelineEvent::Frame(EtwFrame::Discovery { .. })
        ));
        assert!(matches!(
            &events[1],
            PipelineEvent::Frame(EtwFrame::KeyReport { usages, .. }) if usages == &[0x0080]
        ));
        assert_eq!(events[2], PipelineEvent::Trusted);
        assert_eq!(events[3], PipelineEvent::Loss(LossReason::Overflow));
        assert_eq!(
            events[4],
            PipelineEvent::Disconnected {
                connection: 0x0200,
                reason: None,
            }
        );
        assert_eq!(
            events[5],
            PipelineEvent::Disconnected {
                connection: 0x0200,
                reason: Some(0x08),
            }
        );
        // 超过 127 字节的值必须拒绝编码（长度打包不下）。
        assert!(encode::key_report(0x0200, false, &[0u8; 128]).is_none());
    }
}
