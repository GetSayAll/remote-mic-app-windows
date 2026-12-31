//! Chromecast Remote ordinary-key decoding (Windows ETW transport).
//!
//! 2026-12-24 real-device evidence (`D:\SayAll\build\chromecast-phase0`):
//! - On a host where HID reports are not delivered to the OS, every ordinary key
//!   arrives as an 8-byte BthPort ETW notification `[code, 0, 0, 0, 0, 0, 0, 0]`
//!   (`0` = release); the key codes share the legacy report-1 index table.
//! - Other firmware batches send padded HID reports (`01 <code> 00`,
//!   `0D 00`, `01 <code> 00 00 00`) or Consumer-page usages (`02 <u16le>`).
//!   Padded forms are accepted only when every high byte is zero; non-zero high
//!   bytes are reported as unsupported instead of being guessed.

use crate::raw_input::{ButtonEdge, RemoteButton};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// 同一按键松开后短窗内的再次按下视为遥控器触点抖动/重复报告。
/// 实测新款 A3 主页键会在 15–30ms 内发出两组按下/松开，若不合并会执行两次动作；
/// 人类双击远大于该窗口，不影响正常连击。
const CAST_KEY_BOUNCE_WINDOW: Duration = Duration::from_millis(60);

/// 多 Chromecast 去重：A3 的按键先由 Raw Input（带精确设备路径/token）到达，
/// ETW 中继约 200ms 后再送来同一按键。两边共享最近边沿表，后到的一侧吸收，
/// 同时让 ETW 把连接句柄绑定到 Raw Input 的精确设备 token。
struct RecentCastEdge {
    source: &'static str,
    device: String,
    edge: ButtonEdge,
    at: Instant,
}

static RECENT_CAST_EDGES: Mutex<Vec<RecentCastEdge>> = Mutex::new(Vec::new());

fn note_cast_edge(source: &'static str, device: &str, edge: ButtonEdge, at: Instant) {
    let mut edges = RECENT_CAST_EDGES.lock().unwrap_or_else(|p| p.into_inner());
    edges.retain(|item| at.saturating_duration_since(item.at) < Duration::from_secs(2));
    edges.push(RecentCastEdge {
        source,
        device: device.to_owned(),
        edge,
        at,
    });
}

pub fn note_raw_cast_edge(device: &str, edge: ButtonEdge, at: Instant) {
    note_cast_edge("raw", device, edge, at);
}

pub fn note_etw_cast_edge(device: &str, edge: ButtonEdge, at: Instant) {
    note_cast_edge("etw", device, edge, at);
}

fn same_edge(left: &ButtonEdge, right: &ButtonEdge) -> bool {
    left.button == right.button && left.is_pressed == right.is_pressed
}

/// ETW 到达时取走对应 Raw Input 边沿并返回其精确设备 token（同按键/按下沿）。
pub fn take_recent_raw_cast_edge(edge: ButtonEdge, within: Duration) -> Option<String> {
    let now = Instant::now();
    let mut edges = RECENT_CAST_EDGES.lock().unwrap_or_else(|p| p.into_inner());
    edges.retain(|item| now.saturating_duration_since(item.at) < Duration::from_secs(2));
    let index = edges.iter().position(|item| {
        item.source == "raw"
            && same_edge(&item.edge, &edge)
            && now.saturating_duration_since(item.at) <= within
    })?;
    Some(edges.remove(index).device)
}

/// Raw Input 到达时检查 ETW 是否已先派发同一边沿（反方向防御）。
pub fn recent_etw_cast_edge(edge: ButtonEdge, within: Duration) -> bool {
    let now = Instant::now();
    let mut edges = RECENT_CAST_EDGES.lock().unwrap_or_else(|p| p.into_inner());
    edges.retain(|item| now.saturating_duration_since(item.at) < Duration::from_secs(2));
    edges.iter().any(|item| {
        item.source == "etw"
            && same_edge(&item.edge, &edge)
            && now.saturating_duration_since(item.at) <= within
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastKeyNotification {
    Press(RemoteButton),
    Release,
    UnknownCode(u8),
    UnsupportedLayout { len: usize },
}

/// ATVV 控制/语音特征上的小通知（与按键共用小尺寸通道时需要剔除）。
///
/// 注意：8 字节厂商按键通知的 Home/Back 首字节正是 0x0A/0x0B，绝不能按
/// “首字节 + 长查询”误杀；DECODER_SYNC 固定 7 字节、GET_CAPS_RESP 为 7 或 9 字节。
/// ATVV CONTROL 小通知与按键报告的已知形状判定。
///
/// 注意：1 字节 `[0x08]` 同时是 ATVV 的 MicrophoneOpenRequested 和新版 A3
/// （FW 26.0）HOGP 的 1 字节静音键短包，不能只凭负载确定归属；调用方必须
/// 先用 [`is_ambiguous_atvv_key_payload`] 识别并按属性句柄角色区分。
pub fn is_atvv_control_payload(payload: &[u8]) -> bool {
    if payload.len() == 8 {
        return false;
    }
    if matches!(payload, [0x08] | [0x00, 0x02]) {
        return true;
    }
    if let [0x04, a, b, c] = payload {
        if *a != 0 || *b != 0 || *c != 0 {
            return true;
        }
    }
    (payload.len() == 7 && payload.first() == Some(&0x0A))
        || (matches!(payload.len(), 7 | 9 | 10) && payload.first() == Some(&0x0B))
}

/// `[0x08]` 既是 ATVV CONTROL 的 MicrophoneOpenRequested，也是新版 A3
/// （FW 26.0，1 字节 HOGP 短报告）的静音键按下：仅凭负载无法区分。
pub fn is_ambiguous_atvv_key_payload(payload: &[u8]) -> bool {
    matches!(payload, [0x08])
}

/// Raw Input 里 A3 的 3 字节 HID 报告（含 Report ID）→ Windows 会给同一
/// 按键生成的原生虚拟键码。用于在映射动作之外压掉系统原生副作用
/// （如 Home 的 `VK_BROWSER_HOME` 打开浏览器）。
pub fn native_vk_for_hid_report(report: &[u8]) -> Option<u32> {
    let code = match report {
        [0x01, code, 0x00] | [code, 0x00] => *code,
        _ => return None,
    };
    Some(match code {
        0x03 => 0x26, // Up
        0x04 => 0x28, // Down
        0x05 => 0x25, // Left
        0x06 => 0x27, // Right
        0x08 => 0xAD, // Mute
        0x0A => 0xAC, // Browser Home
        0x0B => 0xA6, // Browser Back
        0x0C => 0xAF, // Volume Up
        0x0D => 0xAE, // Volume Down
        _ => return None,
    })
}

/// Legacy report-1 index / vendor notification code → semantic button.
pub fn cast_button_for_legacy_index(index: u8) -> Option<RemoteButton> {
    Some(match index {
        0x01 => RemoteButton::Power,
        0x03 => RemoteButton::Up,
        0x04 => RemoteButton::Down,
        0x05 => RemoteButton::Left,
        0x06 => RemoteButton::Right,
        0x07 => RemoteButton::Ok,
        0x08 => RemoteButton::VolumeMute,
        0x0A => RemoteButton::Home,
        0x0B => RemoteButton::Back,
        0x0C => RemoteButton::VolumeUp,
        0x0D => RemoteButton::VolumeDown,
        0x0E => RemoteButton::Youtube,
        0x0F => RemoteButton::Netflix,
        0x11 => RemoteButton::Input,
        _ => return None,
    })
}

/// Consumer-page usage (`[0x02, usage_lo, usage_hi]`) → semantic button.
pub fn cast_button_for_consumer_usage(usage: u16) -> Option<RemoteButton> {
    Some(match usage {
        0x019E => RemoteButton::Power,
        0x0089 | 0x0189 => RemoteButton::Input,
        0x0042 => RemoteButton::Up,
        0x0043 => RemoteButton::Down,
        0x0044 => RemoteButton::Left,
        0x0045 => RemoteButton::Right,
        0x0041 => RemoteButton::Ok,
        0x0224 => RemoteButton::Back,
        0x0223 => RemoteButton::Home,
        0x00E9 => RemoteButton::VolumeUp,
        0x00EA => RemoteButton::VolumeDown,
        0x00E2 => RemoteButton::VolumeMute,
        0x0077 => RemoteButton::Youtube,
        0x0078 => RemoteButton::Netflix,
        _ => return None,
    })
}

fn code_notification(code: u8) -> CastKeyNotification {
    if code == 0 {
        CastKeyNotification::Release
    } else {
        match cast_button_for_legacy_index(code) {
            Some(button) => CastKeyNotification::Press(button),
            None => CastKeyNotification::UnknownCode(code),
        }
    }
}

/// Decode one notification/ATT value from the Chromecast key characteristic.
pub fn decode_cast_key_payload(payload: &[u8]) -> CastKeyNotification {
    match payload {
        [] => CastKeyNotification::UnsupportedLayout { len: 0 },
        // 新版 A3 / FW 26.0（G9N9N V4a HOGP 短报告）：1 字节 `[code]`，`00` = 松开。
        [code] => code_notification(*code),
        // Windows ETW 实测（2026-12-24）：8 字节 `[code, 0..]`。
        [code, rest @ ..] if rest.len() == 7 && rest.iter().all(|byte| *byte == 0) => {
            code_notification(*code)
        }
        // 标准 HID report-1 布局（PR #105 样机）：`[0x01, code, 0x00]`。
        [0x01, code, 0x00] => code_notification(*code),
        // Consumer-page 16 位 usage（另一批固件）：`[0x02, usage_lo, usage_hi]`。
        [0x02, low, high] => {
            let usage = u16::from_le_bytes([*low, *high]);
            if usage == 0 {
                CastKeyNotification::Release
            } else {
                match cast_button_for_consumer_usage(usage) {
                    Some(button) => CastKeyNotification::Press(button),
                    None => CastKeyNotification::UnknownCode(0x02),
                }
            }
        }
        // 2 字节补零 payload（Mac 2026-12-09 现场 `0D 00` / `08 00`）。
        [code, 0x00] => code_notification(*code),
        // 带 report ID 的 4 字节补零 payload：`[0x01, code, 0, 0, 0]`。
        [0x01, code, 0x00, 0x00, 0x00] => code_notification(*code),
        // 无 report ID 的 4 字节补零 payload：`[code, 0, 0, 0]`。
        [code, 0x00, 0x00, 0x00] => code_notification(*code),
        other => CastKeyNotification::UnsupportedLayout { len: other.len() },
    }
}

/// Single-key flip state tracker: the remote carries one pressed key per
/// report and releases with a zero code. A new key code first releases the
/// previous key so a lost release report cannot leave a stuck button.
#[derive(Debug, Default)]
pub struct CastKeyTracker {
    pressed: Option<RemoteButton>,
    last_release: Option<(RemoteButton, Instant)>,
}

impl CastKeyTracker {
    pub fn pressed(&self) -> Option<RemoteButton> {
        self.pressed
    }

    pub fn ingest(&mut self, payload: &[u8]) -> CastKeyNotification {
        let notification = decode_cast_key_payload(payload);
        match notification {
            CastKeyNotification::Press(button) => {
                if self.pressed != Some(button) {
                    self.pressed = Some(button);
                }
            }
            CastKeyNotification::Release => {
                self.pressed = None;
            }
            CastKeyNotification::UnknownCode(_) | CastKeyNotification::UnsupportedLayout { .. } => {
            }
        }
        notification
    }

    /// Apply one payload and return semantic edges (previous key released
    /// before a different new key is pressed; duplicate presses are ignored).
    pub fn edges_for(&mut self, payload: &[u8]) -> (CastKeyNotification, Vec<ButtonEdge>) {
        self.edges_for_at(payload, Instant::now())
    }

    /// 带到达时刻的边沿版本：同一按键在松开后 60ms 内再次按下视为抖动。
    pub fn edges_for_at(
        &mut self,
        payload: &[u8],
        now: Instant,
    ) -> (CastKeyNotification, Vec<ButtonEdge>) {
        let notification = decode_cast_key_payload(payload);
        let mut edges = Vec::new();
        match notification {
            CastKeyNotification::Press(button) => {
                if self.pressed != Some(button) {
                    if self.last_release.is_some_and(|(last, released_at)| {
                        last == button
                            && now >= released_at
                            && now.saturating_duration_since(released_at) <= CAST_KEY_BOUNCE_WINDOW
                    }) {
                        return (notification, edges);
                    }
                    self.last_release = None;
                    if let Some(previous) = self.pressed.replace(button) {
                        edges.push(ButtonEdge {
                            button: previous,
                            is_pressed: false,
                        });
                    }
                    edges.push(ButtonEdge {
                        button,
                        is_pressed: true,
                    });
                }
            }
            CastKeyNotification::Release => {
                if let Some(previous) = self.pressed.take() {
                    self.last_release = Some((previous, now));
                    edges.push(ButtonEdge {
                        button: previous,
                        is_pressed: false,
                    });
                }
            }
            CastKeyNotification::UnknownCode(_) | CastKeyNotification::UnsupportedLayout { .. } => {
            }
        }
        (notification, edges)
    }

    /// Synthesize the release edge for the currently held key (disconnect /
    /// pipeline reset). Returns empty when nothing is held; idempotent.
    pub fn release_all(&mut self) -> Vec<ButtonEdge> {
        self.pressed
            .take()
            .map(|button| ButtonEdge {
                button,
                is_pressed: false,
            })
            .into_iter()
            .collect()
    }

    pub fn reset(&mut self) {
        self.pressed = None;
        self.last_release = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_cast_edges_dedup_one_to_one_and_expire() {
        let now = Instant::now();
        let press = ButtonEdge {
            button: RemoteButton::Home,
            is_pressed: true,
        };
        let release = ButtonEdge {
            button: RemoteButton::Home,
            is_pressed: false,
        };
        note_raw_cast_edge("aaaaaaaaaaaa", press, now);
        note_raw_cast_edge("aaaaaaaaaaaa", release, now);
        assert_eq!(
            take_recent_raw_cast_edge(press, Duration::from_millis(800)),
            Some("aaaaaaaaaaaa".to_owned())
        );
        assert_eq!(
            take_recent_raw_cast_edge(press, Duration::from_millis(800)),
            None
        );
        assert_eq!(
            take_recent_raw_cast_edge(release, Duration::from_millis(800)),
            Some("aaaaaaaaaaaa".to_owned())
        );
        note_etw_cast_edge("bbbbbbbbbbbb", press, now);
        assert!(recent_etw_cast_edge(press, Duration::from_millis(300)));
    }

    #[test]
    fn maps_a3_hid_reports_to_native_virtual_keys() {
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x0A, 0x00]), Some(0xAC));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x0B, 0x00]), Some(0xA6));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x03, 0x00]), Some(0x26));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x04, 0x00]), Some(0x28));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x05, 0x00]), Some(0x25));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x06, 0x00]), Some(0x27));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x08, 0x00]), Some(0xAD));
        assert_eq!(native_vk_for_hid_report(&[0x0C, 0x00]), Some(0xAF));
        assert_eq!(native_vk_for_hid_report(&[0x0D, 0x00]), Some(0xAE));
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x00, 0x00]), None);
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x07, 0x00]), None);
        assert_eq!(native_vk_for_hid_report(&[0x01, 0x0A]), None);
    }

    #[test]
    fn recognizes_atvv_control_payloads_separately_from_keys() {
        assert!(is_atvv_control_payload(&[0x08]));
        assert!(is_atvv_control_payload(&[0x00, 0x02]));
        assert!(is_atvv_control_payload(&[0x04, 0x03, 0x02, 0x09]));
        assert!(is_atvv_control_payload(&[
            0x0A, 0x02, 0x00, 0x10, 0x00, 0x00, 0x00
        ]));
        assert!(is_atvv_control_payload(&[
            0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xA0, 0x00, 0x00
        ]));
        // 8 字节按键报告（含 Home 0x0A / Back 0x0B 首字节）不能被误判成 ATVV 控制帧。
        assert!(!is_atvv_control_payload(&[0x0A, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!is_atvv_control_payload(&[0x0B, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!is_atvv_control_payload(&[0x04, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!is_atvv_control_payload(&[0x04, 0x00, 0x00, 0x00]));
        assert!(!is_atvv_control_payload(&[0x01, 0x0D, 0x00]));
        // 新款 A3 的 10 字节 CAPS_RESP 也必须归为 ATVV 控制通知，不能当按键报告。
        assert!(is_atvv_control_payload(&[
            0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xF0, 0x01, 0x00, 0x1A
        ]));
        // [0x08] 在 ATVV 控制与 A3 1 字节静音键之间有歧义，需要按属性句柄区分。
        assert!(is_ambiguous_atvv_key_payload(&[0x08]));
        assert!(!is_ambiguous_atvv_key_payload(&[0x08, 0x00]));
        assert!(!is_ambiguous_atvv_key_payload(&[0x04, 0x03, 0x02, 0x06]));
        assert!(!is_ambiguous_atvv_key_payload(&[0x00]));
    }

    #[test]
    fn legacy_index_table_matches_captured_keys() {
        let expected = [
            (0x01, RemoteButton::Power),
            (0x03, RemoteButton::Up),
            (0x04, RemoteButton::Down),
            (0x05, RemoteButton::Left),
            (0x06, RemoteButton::Right),
            (0x07, RemoteButton::Ok),
            (0x08, RemoteButton::VolumeMute),
            (0x0A, RemoteButton::Home),
            (0x0B, RemoteButton::Back),
            (0x0C, RemoteButton::VolumeUp),
            (0x0D, RemoteButton::VolumeDown),
            (0x0E, RemoteButton::Youtube),
            (0x0F, RemoteButton::Netflix),
            (0x11, RemoteButton::Input),
        ];
        for (code, button) in expected {
            assert_eq!(cast_button_for_legacy_index(code), Some(button));
        }
        assert_eq!(cast_button_for_legacy_index(0x00), None);
        assert_eq!(cast_button_for_legacy_index(0x02), None);
        assert_eq!(cast_button_for_legacy_index(0x10), None);
        assert_eq!(cast_button_for_legacy_index(0x12), None);
    }

    #[test]
    fn decodes_windows_etw_eight_byte_vendor_layout() {
        assert_eq!(
            decode_cast_key_payload(&[0x07, 0, 0, 0, 0, 0, 0, 0]),
            CastKeyNotification::Press(RemoteButton::Ok)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x0E, 0, 0, 0, 0, 0, 0, 0]),
            CastKeyNotification::Press(RemoteButton::Youtube)
        );
        assert_eq!(
            decode_cast_key_payload(&[0, 0, 0, 0, 0, 0, 0, 0]),
            CastKeyNotification::Release
        );
        assert_eq!(
            decode_cast_key_payload(&[0x02, 0, 0, 0, 0, 0, 0, 0]),
            CastKeyNotification::UnknownCode(0x02)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x07, 1, 0, 0, 0, 0, 0, 0]),
            CastKeyNotification::UnsupportedLayout { len: 8 }
        );
    }

    #[test]
    fn accepts_padded_hid_report_layouts_only_with_zero_high_bytes() {
        assert_eq!(
            decode_cast_key_payload(&[0x01, 0x0D, 0x00]),
            CastKeyNotification::Press(RemoteButton::VolumeDown)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x0D, 0x00]),
            CastKeyNotification::Press(RemoteButton::VolumeDown)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x01, 0x08, 0x00, 0x00, 0x00]),
            CastKeyNotification::Press(RemoteButton::VolumeMute)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x08, 0x00, 0x00, 0x00]),
            CastKeyNotification::Press(RemoteButton::VolumeMute)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x01, 0x42, 0x01]),
            CastKeyNotification::UnsupportedLayout { len: 3 }
        );
        assert_eq!(
            decode_cast_key_payload(&[0x42, 0x01]),
            CastKeyNotification::UnsupportedLayout { len: 2 }
        );
        assert_eq!(
            decode_cast_key_payload(&[0, 0]),
            CastKeyNotification::Release
        );
    }

    #[test]
    fn decodes_single_byte_a3_fw26_short_reports() {
        // 2026-12-31 真机 ETW：A3 / FW 26.0（V4a）HOGP 报告为 1 字节短包。
        let expected = [
            (0x01, RemoteButton::Power),
            (0x03, RemoteButton::Up),
            (0x04, RemoteButton::Down),
            (0x05, RemoteButton::Left),
            (0x06, RemoteButton::Right),
            (0x07, RemoteButton::Ok),
            (0x08, RemoteButton::VolumeMute),
            (0x0A, RemoteButton::Home),
            (0x0B, RemoteButton::Back),
            (0x0C, RemoteButton::VolumeUp),
            (0x0D, RemoteButton::VolumeDown),
            (0x0E, RemoteButton::Youtube),
            (0x0F, RemoteButton::Netflix),
            (0x11, RemoteButton::Input),
        ];
        for (code, button) in expected {
            assert_eq!(
                decode_cast_key_payload(&[code]),
                CastKeyNotification::Press(button),
                "code=0x{code:02X}"
            );
        }
        assert_eq!(
            decode_cast_key_payload(&[0x00]),
            CastKeyNotification::Release
        );
        assert_eq!(
            decode_cast_key_payload(&[0x55]),
            CastKeyNotification::UnknownCode(0x55)
        );
    }

    #[test]
    fn tracker_handles_single_byte_press_release_pairs() {
        let mut tracker = CastKeyTracker::default();
        let (notification, edges) = tracker.edges_for(&[0x0A]);
        assert_eq!(notification, CastKeyNotification::Press(RemoteButton::Home));
        assert_eq!(
            edges,
            vec![ButtonEdge {
                button: RemoteButton::Home,
                is_pressed: true
            }]
        );
        let (_, edges) = tracker.edges_for(&[0x00]);
        assert_eq!(
            edges,
            vec![ButtonEdge {
                button: RemoteButton::Home,
                is_pressed: false
            }]
        );
        assert!(tracker.release_all().is_empty());
    }

    #[test]
    fn decodes_consumer_page_usage_reports() {
        assert_eq!(
            decode_cast_key_payload(&[0x02, 0x41, 0x00]),
            CastKeyNotification::Press(RemoteButton::Ok)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x02, 0x24, 0x02]),
            CastKeyNotification::Press(RemoteButton::Back)
        );
        assert_eq!(
            decode_cast_key_payload(&[0x02, 0x00, 0x00]),
            CastKeyNotification::Release
        );
        assert_eq!(
            decode_cast_key_payload(&[0x02, 0xFF, 0x00]),
            CastKeyNotification::UnknownCode(0x02)
        );
    }

    #[test]
    fn tracker_presses_releases_and_switches_keys() {
        let mut tracker = CastKeyTracker::default();
        let (_, edges) = tracker.edges_for(&[0x07, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            edges,
            vec![ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: true
            }]
        );
        // Repeated press of the same key emits nothing.
        let (_, edges) = tracker.edges_for(&[0x07, 0, 0, 0, 0, 0, 0, 0]);
        assert!(edges.is_empty());
        // A different key releases the previous one first.
        let (_, edges) = tracker.edges_for(&[0x0B, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            edges,
            vec![
                ButtonEdge {
                    button: RemoteButton::Ok,
                    is_pressed: false
                },
                ButtonEdge {
                    button: RemoteButton::Back,
                    is_pressed: true
                },
            ]
        );
        let (_, edges) = tracker.edges_for(&[0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            edges,
            vec![ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false
            }]
        );
        assert!(tracker.release_all().is_empty());
    }

    #[test]
    fn suppresses_short_home_bounce_but_keeps_later_repress() {
        let mut tracker = CastKeyTracker::default();
        let t0 = Instant::now();
        let home = [0x01, 0x0A, 0x00];
        let release = [0x01, 0x00, 0x00];
        assert_eq!(tracker.edges_for_at(&home, t0).1.len(), 1);
        assert_eq!(
            tracker
                .edges_for_at(&release, t0 + Duration::from_millis(27))
                .1
                .len(),
            1
        );
        // 16ms 后的第二组按下/松开是触点抖动/重复报告：合并掉。
        let bounce = t0 + Duration::from_millis(43);
        assert!(tracker.edges_for_at(&home, bounce).1.is_empty());
        assert!(tracker
            .edges_for_at(&release, bounce + Duration::from_millis(15))
            .1
            .is_empty());
        // 超过抖动窗口后的真实再次按下正常触发。
        assert_eq!(
            tracker
                .edges_for_at(&home, t0 + Duration::from_millis(150))
                .1,
            vec![ButtonEdge {
                button: RemoteButton::Home,
                is_pressed: true,
            }]
        );
    }

    #[test]
    fn tracker_ignores_unknown_layouts_without_losing_state() {
        let mut tracker = CastKeyTracker::default();
        let (_, edges) = tracker.edges_for(&[0x06, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(edges.len(), 1);
        let (notification, edges) = tracker.edges_for(&[0x42, 0x01]);
        assert_eq!(
            notification,
            CastKeyNotification::UnsupportedLayout { len: 2 }
        );
        assert!(edges.is_empty());
        assert_eq!(tracker.pressed(), Some(RemoteButton::Right));
        let edges = tracker.release_all();
        assert_eq!(
            edges,
            vec![ButtonEdge {
                button: RemoteButton::Right,
                is_pressed: false
            }]
        );
        assert!(tracker.release_all().is_empty());
    }
}
