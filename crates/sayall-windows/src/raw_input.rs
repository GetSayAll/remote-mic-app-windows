use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use thiserror::Error;

pub const XIAOMI_REMOTE_VENDOR_ID: u16 = 0x2717;
pub const XIAOMI_REMOTE_PRODUCT_ID: u16 = 0x32B8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteButton {
    Back,
    Ok,
    Tv,
    Home,
    Right,
    Left,
    Down,
    Up,
    Menu,
    Power,
    VolumeMute,
    VolumeUp,
    VolumeDown,
    Youtube,
    Netflix,
    Input,
}

/// 语义按键的稳定顺序：key_gate 的映射位掩码、UI 画布布局都依赖该表。
pub const ALL_BUTTONS: [RemoteButton; 16] = [
    RemoteButton::Back,
    RemoteButton::Ok,
    RemoteButton::Tv,
    RemoteButton::Home,
    RemoteButton::Right,
    RemoteButton::Left,
    RemoteButton::Down,
    RemoteButton::Up,
    RemoteButton::Menu,
    RemoteButton::Power,
    RemoteButton::VolumeMute,
    RemoteButton::VolumeUp,
    RemoteButton::VolumeDown,
    RemoteButton::Youtube,
    RemoteButton::Netflix,
    RemoteButton::Input,
];

/// Report ID 1 中可进入按键映射引擎的全部语义按键。
///
/// 语音键（usage 0x003E）不属于按键映射系统，必须继续由 ATVV 会话处理，
/// 因此不在此表中。该表是 Raw Input 与 BthPort ETW（D2）共用的协议白名单。
pub const REMOTE_BUTTON_USAGES: [(RemoteButton, u16); 13] = [
    (RemoteButton::Back, 0x00F1),
    (RemoteButton::Ok, 0x0028),
    (RemoteButton::Tv, 0x0035),
    (RemoteButton::Home, 0x004A),
    (RemoteButton::Right, 0x004F),
    (RemoteButton::Left, 0x0050),
    (RemoteButton::Down, 0x0051),
    (RemoteButton::Up, 0x0052),
    (RemoteButton::Menu, 0x0065),
    (RemoteButton::Power, 0x0066),
    (RemoteButton::VolumeMute, 0x007F),
    (RemoteButton::VolumeUp, 0x0080),
    (RemoteButton::VolumeDown, 0x0081),
];

impl RemoteButton {
    /// 在 [`ALL_BUTTONS`] 中的序号（0..12），用于门控位掩码。
    pub fn ordinal(self) -> usize {
        ALL_BUTTONS
            .iter()
            .position(|button| *button == self)
            .expect("ALL_BUTTONS covers every RemoteButton variant")
    }

    /// 按住连续触发间隔：返回 50ms，其余按键 100ms（2026-10-23 用户要求：
    /// 不再限制按键，只要该槽位的动作可连续执行，就允许配置）。
    /// 是否真正触发由显式开关（`ButtonActions.hold_repeat`）与该槽位动作是否
    /// 可连续执行决定，见 button_gestures.rs。
    pub fn repeat_interval(self) -> Option<Duration> {
        Some(if self == Self::Back {
            Duration::from_millis(50)
        } else {
            Duration::from_millis(100)
        })
    }

    /// 使用统计里的稳定控件键（与 Mac `button.<rawValue>` 同源）。
    ///
    /// 只用于本机统计文件，不进入日志；键名变化会让旧统计的排行榜失效，因此
    /// 必须保持稳定。
    pub fn storage_key(self) -> &'static str {
        match self {
            Self::Back => "button.back",
            Self::Ok => "button.ok",
            Self::Tv => "button.tv",
            Self::Home => "button.home",
            Self::Right => "button.right",
            Self::Left => "button.left",
            Self::Down => "button.down",
            Self::Up => "button.up",
            Self::Menu => "button.menu",
            Self::Power => "button.power",
            Self::VolumeMute => "button.volume_mute",
            Self::VolumeUp => "button.volume_up",
            Self::VolumeDown => "button.volume_down",
            Self::Youtube => "button.youtube",
            Self::Netflix => "button.netflix",
            Self::Input => "button.input",
        }
    }

    /// 历史自动连发键（Mac 原版 HIDRemoteScheduler 口径）：返回、方向、音量±。
    /// 旧配置迁移只对这些键补显式 `holdRepeat`，不因新增的可配置范围改变老行为。
    pub fn legacy_auto_repeat(self) -> bool {
        matches!(
            self,
            Self::Back
                | Self::Up
                | Self::Down
                | Self::Left
                | Self::Right
                | Self::VolumeUp
                | Self::VolumeDown
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonEdge {
    pub button: RemoteButton,
    pub is_pressed: bool,
}

/// 按键边沿的归因来源（§5.8：释放必须能按来源收尾，不能全局清掉别人的手势）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputSource {
    /// Raw Input / key_gate 门控路径（普通键、方向、OK 等）。
    #[default]
    RawInput,
    /// 旧报告层助手（RC003 三键的 legacy 转发，§5.10）。
    Legacy,
    /// BthPort ETW（§5.8，Phase 2）。
    Etw,
    /// 移动端（App / 小程序）转发的映射按键；没有原生键需要吞噬或回声校验。
    Phone,
}

impl InputSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::RawInput => "raw_input",
            Self::Legacy => "legacy",
            Self::Etw => "etw",
            Self::Phone => "phone",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawInputPhase {
    #[default]
    Stopped,
    Starting,
    Ready,
    /// 监听器已运行，但当前系统里没有匹配遥控器的 HID 接口（多为 OS 侧 HOGP
    /// 接口缺失/链路僵死）。监听器已注册设备热插拔通知，待接口恢复
    /// （GIDC_ARRIVAL）会立即重新绑定，无需外层 10s 轮询重启。
    Awaiting,
    Failed,
    Unsupported,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawInputSnapshot {
    pub phase: RawInputPhase,
    pub matched_device_count: u32,
    pub raw_event_count: u64,
    pub semantic_edge_count: u64,
    pub last_button: Option<RemoteButton>,
    pub last_is_pressed: Option<bool>,
    /// 当前处于按下状态的语义按键（由映射引擎维护，用于 UI 高亮对账）。
    pub active_buttons: Vec<RemoteButton>,
    pub last_error: Option<String>,
    /// 报文来自**遥控器设备**、但路径与当前绑定不符而被丢弃的次数（2026-09-18 新增）。
    ///
    /// 与 `raw_event_count` 的关键区别：后者只在路径匹配后才自增，所以
    /// "报文一直在来、但绑定已失效"这种状态在旧实现里**零痕迹**——现场只能看到
    /// 「什么都没发生」，看不到「为什么」。2026-09-18 就是因为这个盲区，
    /// 无法区分"遥控器没发报文"与"报文被路径过滤丢弃"，最后只能靠外部枚举
    /// PnP 设备才定位到是绑定失效。此计数就是为消除该盲区而加：
    ///
    /// - 持续增长 → 设备在发报文，是**绑定失效**（可自动重绑解决）；
    /// - 恒为 0 而按键无效 → 报文根本没到，问题在**设备/HID 通道**（应用无法自愈）。
    pub stale_remote_event_count: u64,
    /// 最近一次收到遥控器**键盘报文**的时刻（2026-12-11，D2 安全门的真实依据）。
    ///
    /// 为什么不再用「枚举到键盘接口」当门控依据：2026-12-11 现场（1.9.89）证明
    /// 设备节点可以枚举在位、但原生交付已经死了——D2 改绑/重连过渡后 Raw Input
    /// 仍列出遥控器键盘（`raw_phase=Ready matched_device_count=1`），ETW 边沿被
    /// 安全门全部跳过，方向/OK/主页/菜单/TV 全死而返回/音量正常。反过来，健康
    /// D2（已改绑）下全程**零**键盘报文；健康原生下每次按键都会先到这里。
    /// 所以「键盘报文是否仍在到达」才是"原生交付是否真的在发生"的直接证据。
    #[serde(skip)]
    pub last_keyboard_report_at: Option<Instant>,
    /// 多遥控器（2026-12-25）：按设备 token 记录最近一次遥控器**键盘报文**时刻。
    ///
    /// `OrdinaryGate` 必须按本设备判断原生交付活性：另一台正常遥控器的 Raw
    /// 报文不能让本设备（D2 改绑后仅 ETW）被误判为原生仍活跃而丢键；反向也
    /// 不能让本设备的旧报文影响另一台。无设备标识的旧路径仍读全局字段。
    #[serde(skip)]
    pub last_keyboard_report_at_by_device: BTreeMap<String, Instant>,
}

impl RawInputSnapshot {
    /// 记录一次已归因的遥控器键盘报文。`device = None` 只更新旧全局时间戳。
    pub fn record_keyboard_report(&mut self, device: Option<&str>, at: Instant) {
        self.last_keyboard_report_at = Some(at);
        if let Some(token) = device {
            self.last_keyboard_report_at_by_device
                .insert(token.to_owned(), at);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawKeyboardEvent {
    pub make_code: u16,
    pub flags: u16,
    pub virtual_key: u16,
    pub message: u32,
}

impl RawKeyboardEvent {
    pub fn is_pressed(self) -> bool {
        !matches!(self.message, 0x0101 | 0x0105)
    }

    pub fn button(self) -> Option<RemoteButton> {
        button_for_keyboard(self.virtual_key, self.make_code)
    }
}

const RECENT_REMOTE_EDGE_RETENTION: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
struct RecentRemoteEdge {
    device: String,
    button: RemoteButton,
    is_pressed: bool,
    at: Instant,
}

static RECENT_REMOTE_EDGES: Mutex<Vec<RecentRemoteEdge>> = Mutex::new(Vec::new());

fn remote_edge_store() -> std::sync::MutexGuard<'static, Vec<RecentRemoteEdge>> {
    RECENT_REMOTE_EDGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn prune_recent_remote_edges(edges: &mut Vec<RecentRemoteEdge>, now: Instant) {
    edges.retain(|item| now.saturating_duration_since(item.at) < RECENT_REMOTE_EDGE_RETENTION);
}

/// 记录一条已精确归因（带 BLE 地址 token）的 Raw Input 小米按键边沿，供 RC003
/// ETW 连接按同一次物理按压反查设备身份（与 Chromecast 的 Raw↔ETW 关联同法）。
/// 同设备同键同沿只保留最新一条，避免按键自动重复留下陈旧令牌。
pub fn note_recent_remote_edge(device: &str, button: RemoteButton, is_pressed: bool, at: Instant) {
    let mut edges = remote_edge_store();
    prune_recent_remote_edges(&mut edges, at);
    edges.retain(|item| {
        !(item.device == device && item.button == button && item.is_pressed == is_pressed)
    });
    edges.push(RecentRemoteEdge {
        device: device.to_owned(),
        button,
        is_pressed,
        at,
    });
}

/// ETW 边沿匹配最近一条未消费的 Raw 边沿（同键、同按下/松开沿），返回设备 token。
/// 一压一取，避免多条物理按压共享令牌。
pub fn take_recent_remote_edge(
    button: RemoteButton,
    is_pressed: bool,
    within: Duration,
) -> Option<String> {
    let now = Instant::now();
    let mut edges = remote_edge_store();
    prune_recent_remote_edges(&mut edges, now);
    let index = edges.iter().position(|item| {
        item.button == button
            && item.is_pressed == is_pressed
            && now.saturating_duration_since(item.at) <= within
    })?;
    Some(edges.remove(index).device)
}

/// 已绑定设备（token 已知）消费掉自己那条 Raw 边沿，避免旧边沿留给其它未绑定连接误用。
pub fn consume_recent_remote_edge_for(
    device: &str,
    button: RemoteButton,
    is_pressed: bool,
    within: Duration,
) -> bool {
    let now = Instant::now();
    let mut edges = remote_edge_store();
    prune_recent_remote_edges(&mut edges, now);
    let Some(index) = edges.iter().position(|item| {
        item.device == device
            && item.button == button
            && item.is_pressed == is_pressed
            && now.saturating_duration_since(item.at) <= within
    }) else {
        return false;
    };
    edges.remove(index);
    true
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum RawInputDecodeError {
    #[error("unsupported Xiaomi voice remote HID report shape: {0} bytes")]
    UnsupportedReportShape(usize),
    #[error("invalid Xiaomi voice remote HID report prefix")]
    InvalidReportPrefix,
    #[error("RAWHID body is shorter than its 8-byte header")]
    RawHidBodyTooShort,
    #[error("RAWHID body declares an empty report")]
    EmptyRawHidReport,
    #[error("RAWHID body length overflow")]
    RawHidLengthOverflow,
    #[error("RAWHID body is truncated: expected {expected} bytes, got {actual}")]
    TruncatedRawHidBody { expected: usize, actual: usize },
}

pub fn device_path_matches_xiaomi_remote(path: &str) -> bool {
    let normalized = normalize_device_path(path);
    let classic = normalized.contains("vid_2717") && normalized.contains("pid_32b8");
    let ble = (normalized.contains("dev_vid&002717") || normalized.contains("dev_vid&012717"))
        && normalized.contains("pid&32b8");
    classic || ble
}

pub fn normalize_device_path(path: &str) -> String {
    path.trim().to_ascii_lowercase()
}

/// 从 Raw Input 设备路径解析 BLE 地址（`..._rev&..._<12 位十六进制>#...`）。
/// 用于把离线/暂停设备的热插拔与按键唤醒归因到对应设备；解析不出返回 None。
pub fn remote_address_from_path(path: &str) -> Option<u64> {
    let normalized = normalize_device_path(path);
    // 路径形如 `\\?\hid#{guid}_dev_vid&012717_pid&32b8_rev&00a4_<12hex>#instance`；
    // 前面还有一段 `#` 分隔的接口 GUID，不能只取第一个 `#` 之前。
    for segment in normalized.split('#') {
        let Some((_, token)) = segment.rsplit_once('_') else {
            continue;
        };
        if token.len() == 12 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            if let Ok(address) = u64::from_str_radix(token, 16) {
                return Some(address);
            }
        }
    }
    None
}

/// 指定目标后，Raw Input 报文是否属于"应用正在用的那支"（2026-10-13 现场，纯逻辑便于单测）。
///
/// - `target = Some(address)`：**只认这个地址**——绑定路径与同地址的其他实例路径都算；
///   绑定若还停在"另一支"上（例如启动时按枚举顺序先绑了一路），那一支的报文一律不算。
///   现场教训：只看"报文路径 == 绑定路径"会在换机或启动抢绑时把**另一支遥控器**的按键
///   当成本机按键（用户连的是 2 Pro、按 2 却让②步通过了）。
/// - `target = None`（还没连任何一支）：沿用旧行为——只认绑定路径。
pub fn report_path_accepted(bound_path: &str, target: Option<u64>, report_path: &str) -> bool {
    match target {
        Some(address) => report_path_accepted_for_targets(bound_path, &[address], report_path),
        None => report_path_accepted_for_targets(bound_path, &[], report_path),
    }
}

/// 多遥控器（2026-12-24，对齐 Mac 同时连接多只遥控器）：`targets` 为已连接/在用的
/// 全部遥控器地址，报文属于**任一**一支即接受；集合为空时沿用旧行为（只认绑定路径）。
pub fn report_path_accepted_for_targets(
    bound_path: &str,
    targets: &[u64],
    report_path: &str,
) -> bool {
    if targets.is_empty() {
        return normalize_device_path(report_path) == normalize_device_path(bound_path);
    }
    targets
        .iter()
        .any(|address| crate::remote_target::matches_address(report_path, *address))
}

/// 报告流间隔的日志判据（纯函数，单测覆盖）。
///
/// 2026-11-15 现场：首次语音后 HID 设备节点仍在位（`binding_present=true`），
/// 但 `raw_event_count` 永不增长。设备在位 ≠ 报告还在到；恢复后的第一条报告
/// 需要留下"距上一条多久"的证据，否则下一次只能看到"没有报文"而无法区分
/// "用户没按键"与"报告流停了 N 秒后恢复/从未恢复"。
///
/// 返回 `Some(0)` 表示监听器启动后的第一条报告；返回 `Some(gap_ms)` 表示距上一条
/// 至少 `threshold`；`None` 表示间隔太短或时钟回拨，不值得落一行。
pub fn report_flow_gap_ms(
    last_report_at: Option<Instant>,
    now: Instant,
    threshold: Duration,
) -> Option<u64> {
    let Some(last) = last_report_at else {
        return Some(0);
    };
    let gap = now.checked_duration_since(last)?;
    (gap >= threshold).then(|| gap.as_millis() as u64)
}

pub fn select_single_device_path(paths: &[String]) -> Result<String, DevicePathError> {
    select_single_device_path_preferring(paths, "")
}

/// 只留属于**应用正在用的那支遥控器**的候选（2026-10-13 现场：两台同型号遥控器
/// 同时在线时，两条链路都拒绝盲选，整机按键全断且没有解释）。
///
/// - `target = None`（地址未知）⇒ 原样返回，行为与过去完全一致；
/// - 地址已知 ⇒ 按地址过滤；**一个都不匹配时返回空**，由调用方按「设备不在位」
///   处理（转等待、等接口恢复）——绝不能退回未过滤集合：那会在两支同型号遥控器
///   之间绑错设备（用户按 A 支、程序听 B 支），比暂时不绑定更糟。
pub fn filter_paths_for_target(paths: &[String], target: Option<u64>) -> Vec<String> {
    match target {
        None => filter_paths_for_targets(paths, &[]),
        Some(address) => filter_paths_for_targets(paths, &[address]),
    }
}

/// 多遥控器（2026-12-24）：按**全部已连接遥控器地址**收窄候选。
///
/// - `targets` 为空（还没有任何目标地址）⇒ 原样返回，与旧行为一致；
/// - 非空 ⇒ 只留属于任一目标地址的候选；**一个都不匹配时返回空**，由调用方按
///   「设备不在位」处理（转等待、等接口恢复）——绝不退回未过滤集合。
pub fn filter_paths_for_targets(paths: &[String], targets: &[u64]) -> Vec<String> {
    if targets.is_empty() {
        return paths.to_vec();
    }
    paths
        .iter()
        .filter(|path| {
            targets
                .iter()
                .any(|address| crate::remote_target::matches_address(path, *address))
        })
        .cloned()
        .collect()
}

/// 在多个候选中选出唯一绑定，且**优先保持既有绑定**（2026-09-18）。
///
/// 与不传偏好的版本差别只在"多候选"这一支：先看旧路径是否仍在候选里，在就继续
/// 用它。这样做的实际收益是——蓝牙 HID 重新枚举、或键盘接口与 HID 接口同时出现
/// 时，不会在等价候选之间来回换绑；每次换绑都会让按住中的按键永远等不到释放
/// 边沿，产生粘键（下游热键随之整体失效，且极难归因）。
///
/// 只在旧路径**已不在候选里**（真的换了设备/实例）时才退回 `Ambiguous`，
/// 由调用方决定是重绑还是维持现状。
pub fn select_single_device_path_preferring(
    paths: &[String],
    preferred: &str,
) -> Result<String, DevicePathError> {
    let matches: Vec<_> = paths
        .iter()
        .filter(|path| device_path_matches_xiaomi_remote(path))
        .collect();
    match matches.as_slice() {
        [] => Err(DevicePathError::Missing),
        [path] => Ok((*path).clone()),
        many => {
            let preferred = normalize_device_path(preferred);
            if !preferred.is_empty() {
                if let Some(kept) = many
                    .iter()
                    .find(|path| normalize_device_path(path) == preferred)
                {
                    return Ok((*kept).clone());
                }
            }
            Err(DevicePathError::Ambiguous(many.len()))
        }
    }
}

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum DevicePathError {
    #[error("no RC001/RC003 Raw Input device path was found")]
    Missing,
    #[error("found {0} RC001/RC003 Raw Input device paths; refusing to choose one")]
    Ambiguous(usize),
}

pub fn decode_report_usages(report: &[u8]) -> Result<BTreeSet<u16>, RawInputDecodeError> {
    let payload = match report.len() {
        9 if report[..3] == [0x01, 0x00, 0x00] => &report[3..],
        9 => return Err(RawInputDecodeError::InvalidReportPrefix),
        7 if report[0] == 0x01 => &report[1..],
        7 => return Err(RawInputDecodeError::InvalidReportPrefix),
        6 => report,
        length => return Err(RawInputDecodeError::UnsupportedReportShape(length)),
    };

    let mut usages = BTreeSet::new();
    for slot in payload.chunks_exact(2) {
        let usage = u16::from_le_bytes([slot[0], slot[1]]);
        if usage != 0 {
            usages.insert(usage);
        }
    }
    Ok(usages)
}

pub fn parse_raw_hid_body(body: &[u8]) -> Result<Vec<&[u8]>, RawInputDecodeError> {
    if body.len() < 8 {
        return Err(RawInputDecodeError::RawHidBodyTooShort);
    }
    let report_size = u32::from_le_bytes(body[0..4].try_into().unwrap()) as usize;
    let report_count = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
    if report_size == 0 {
        return Err(RawInputDecodeError::EmptyRawHidReport);
    }
    let reports_length = report_size
        .checked_mul(report_count)
        .ok_or(RawInputDecodeError::RawHidLengthOverflow)?;
    let expected = 8usize
        .checked_add(reports_length)
        .ok_or(RawInputDecodeError::RawHidLengthOverflow)?;
    if body.len() < expected {
        return Err(RawInputDecodeError::TruncatedRawHidBody {
            expected,
            actual: body.len(),
        });
    }
    Ok(body[8..expected].chunks_exact(report_size).collect())
}

pub fn button_for_usage(usage: u16) -> Option<RemoteButton> {
    REMOTE_BUTTON_USAGES
        .iter()
        .find_map(|(button, candidate)| (*candidate == usage).then_some(*button))
}

pub fn usage_for_button(button: RemoteButton) -> u16 {
    REMOTE_BUTTON_USAGES
        .iter()
        .find_map(|(candidate, usage)| (*candidate == button).then_some(*usage))
        .expect("enhanced capture table covers every RemoteButton variant")
}

pub fn button_for_keyboard(virtual_key: u16, make_code: u16) -> Option<RemoteButton> {
    if virtual_key == 0xFF {
        return Some(match make_code {
            0x5E => RemoteButton::Power,
            0x6A => RemoteButton::Back,
            0x30 => RemoteButton::VolumeUp,
            0x2E => RemoteButton::VolumeDown,
            0x20 => RemoteButton::VolumeMute,
            _ => return None,
        });
    }
    Some(match virtual_key {
        0x27 => RemoteButton::Right,
        0x25 => RemoteButton::Left,
        0x28 => RemoteButton::Down,
        0x26 => RemoteButton::Up,
        0x0D => RemoteButton::Ok,
        0x24 => RemoteButton::Home,
        0x5D => RemoteButton::Menu,
        0xC0 => RemoteButton::Tv,
        0x5F => RemoteButton::Power,
        0xAD => RemoteButton::VolumeMute,
        0xAF => RemoteButton::VolumeUp,
        0xAE => RemoteButton::VolumeDown,
        0x74 => return None,
        _ => return None,
    })
}

/// 跨来源短窗去重窗口（2026-12-25，2.0.17 小米普通键一次按压执行两次动作）。
///
/// 同一次物理按压可能经 ETW 与 Raw Input 两个来源到达映射引擎：`OrdinaryGate`
/// 只在 Raw Input 键盘报文「已到达」时才跳过 ETW；若 ETW 早到几毫秒（启动后
/// 首个 Raw 报文或空闲后重开），两边都会派发，按来源分桶的并集去重无法配对两个
/// 已经各自闭合的按下/松开周期，同一次物理按压因此执行两遍动作。这里按来源侧
/// 记录已完成、且没有另一侧参与的按压作为「吸收令牌」：另一侧在短窗内到达的
/// 镜像按压被整对吞掉，不进入状态并集。令牌按先后一对一消费，快速连按/双击时
/// 一击对一击，不会整段压制；判定使用消息到达时刻（发送端捕获），引擎线程被
/// open_app/宏动作阻塞时排队消息仍按真实到达间隔判定。
const CROSS_SOURCE_DEDUP_WINDOW: Duration = Duration::from_millis(150);

/// 被吞掉的镜像按压在未收到配对松开时，最多按「同一次按压」继续吞多久；
/// 超过后视为释放报告丢失，允许该来源重新开始新按压。
const CROSS_SOURCE_SUPPRESS_TIMEOUT: Duration = Duration::from_millis(150);

/// 同一物理按压经 ETW 完成之后，Raw 侧的键盘与 HID 两条通道可能都送来镜像
/// （两条通道共用 Raw 侧）；两条通道的按下沿在极短时间差内成对出现。该窗口
/// 只用于让已吸收的按压连带吞掉同侧另一通道，不消耗第二枚令牌；远小于去重窗，
/// 也不影响同通道快速连按/双击。
const CROSS_SOURCE_SIBLING_SKEW: Duration = Duration::from_millis(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DedupChannel {
    RawKeyboard,
    RawHid,
    Etw,
    Legacy,
}

impl DedupChannel {
    fn index(self) -> usize {
        match self {
            Self::RawKeyboard => 0,
            Self::RawHid => 1,
            Self::Etw => 2,
            Self::Legacy => 3,
        }
    }

    fn side(self) -> DedupSide {
        match self {
            Self::RawKeyboard | Self::RawHid => DedupSide::Raw,
            Self::Etw => DedupSide::Etw,
            Self::Legacy => DedupSide::Legacy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DedupSide {
    Raw,
    Etw,
    Legacy,
}

impl DedupSide {
    const ALL: [Self; 3] = [Self::Raw, Self::Etw, Self::Legacy];

    fn index(self) -> usize {
        match self {
            Self::Raw => 0,
            Self::Etw => 1,
            Self::Legacy => 2,
        }
    }

    fn bit(self) -> u8 {
        1 << self.index()
    }
}

/// 单按键的跨来源去重状态。
///
/// `held` / `suppressed` 按通道区分（Raw 的键盘与 HID 报文共用 Raw 侧，但释放
/// 报告互相独立）；「吸收令牌」按来源侧记账。
#[derive(Debug, Default)]
struct ButtonDedup {
    held: [Option<Instant>; 4],
    suppressed: [Option<Instant>; 4],
    /// 当前这次物理按压（放行按下的并集周期）参与过的来源侧位掩码。
    participants: u8,
    /// 每个来源侧最近完成的「单侧独占按压」完成时刻；按先后一对一吸收另一侧
    /// 在短窗内迟到的镜像按压。
    tokens: [Vec<Instant>; 3],
    /// 最近一次为另一侧吸收的按压（先到通道 + 到达时刻）：同侧另一条 Raw 通道
    /// 在 [`CROSS_SOURCE_SIBLING_SKEW`] 内送来同一物理按压时一并吞掉。
    absorbed_press: Option<(DedupChannel, Instant)>,
}

impl ButtonDedup {
    fn is_idle(&self) -> bool {
        self.held.iter().all(Option::is_none)
            && self.suppressed.iter().all(Option::is_none)
            && self.participants == 0
            && self.tokens.iter().all(Vec::is_empty)
            && self.absorbed_press.is_none()
    }

    fn expire_absorbed(&mut self, at: Instant) {
        if self.absorbed_press.is_some_and(|(_, since)| {
            at.saturating_duration_since(since) > CROSS_SOURCE_SIBLING_SKEW
        }) {
            self.absorbed_press = None;
        }
    }

    fn prune_tokens(&mut self, at: Instant) {
        for tokens in &mut self.tokens {
            tokens
                .retain(|token| at.saturating_duration_since(*token) <= CROSS_SOURCE_DEDUP_WINDOW);
        }
    }

    fn accepts_down(&mut self, channel: DedupChannel, at: Instant) -> bool {
        let index = channel.index();
        if let Some(since) = self.suppressed[index] {
            if at.saturating_duration_since(since) <= CROSS_SOURCE_SUPPRESS_TIMEOUT {
                // 同一次被吞按压的重复按下（如键盘自动重复）：继续吞掉。
                return false;
            }
            self.suppressed[index] = None;
        }
        if self.held[index].is_some() {
            // 同通道重复按下（自动重复）：交给并集层幂等合并。
            return true;
        }
        self.expire_absorbed(at);
        let side = channel.side();
        if let Some((burst_channel, burst_at)) = self.absorbed_press {
            if burst_channel != channel
                && burst_channel.side() == side
                && at.saturating_duration_since(burst_at) <= CROSS_SOURCE_SIBLING_SKEW
            {
                // 同侧另一通道（键盘/HID）送来的同一按压镜像：一并吞掉。
                self.suppressed[index] = Some(at);
                return false;
            }
        }
        self.prune_tokens(at);
        for other in DedupSide::ALL {
            if other == side {
                continue;
            }
            let tokens = &mut self.tokens[other.index()];
            if let Some(position) = tokens
                .iter()
                .position(|token| at.saturating_duration_since(*token) <= CROSS_SOURCE_DEDUP_WINDOW)
            {
                tokens.remove(position);
                self.suppressed[index] = Some(at);
                self.absorbed_press = Some((channel, at));
                return false;
            }
        }
        self.held[index] = Some(at);
        self.participants |= side.bit();
        true
    }

    fn accepts_up(&mut self, channel: DedupChannel, at: Instant) -> bool {
        let index = channel.index();
        self.expire_absorbed(at);
        if self.suppressed[index].take().is_some() {
            return false;
        }
        if self.held[index].take().is_none() {
            return true;
        }
        if self.held.iter().all(Option::is_none) {
            let side = channel.side();
            if self.participants == side.bit() {
                self.tokens[side.index()].push(at);
            }
            self.participants = 0;
            self.prune_tokens(at);
        }
        true
    }

    fn observe_release(&mut self, channel: DedupChannel) {
        self.suppressed[channel.index()] = None;
    }

    fn clear_channel(&mut self, channel: DedupChannel) {
        let index = channel.index();
        self.held[index] = None;
        self.suppressed[index] = None;
        if self
            .absorbed_press
            .is_some_and(|(burst, _)| burst == channel)
        {
            self.absorbed_press = None;
        }
        if self.held.iter().all(Option::is_none) {
            self.participants = 0;
        }
    }
}

#[derive(Debug, Default)]
struct CrossSourceDedup {
    buttons: BTreeMap<RemoteButton, ButtonDedup>,
}

impl CrossSourceDedup {
    fn accept_down(&mut self, button: RemoteButton, channel: DedupChannel, at: Instant) -> bool {
        self.buttons
            .entry(button)
            .or_default()
            .accepts_down(channel, at)
    }

    fn accept_up(&mut self, button: RemoteButton, channel: DedupChannel, at: Instant) -> bool {
        let Some(state) = self.buttons.get_mut(&button) else {
            return true;
        };
        let accepted = state.accepts_up(channel, at);
        if state.is_idle() {
            self.buttons.remove(&button);
        }
        accepted
    }

    fn observe_release(&mut self, button: RemoteButton, channel: DedupChannel) {
        let Some(state) = self.buttons.get_mut(&button) else {
            return;
        };
        state.observe_release(channel);
        if state.is_idle() {
            self.buttons.remove(&button);
        }
    }

    fn clear_channel(&mut self, channel: DedupChannel) {
        self.buttons.retain(|_, state| {
            state.clear_channel(channel);
            !state.is_idle()
        });
    }

    fn clear(&mut self) {
        self.buttons.clear();
    }
}

fn dedup_channel_for_source(source: InputSource) -> Option<DedupChannel> {
    match source {
        InputSource::RawInput => Some(DedupChannel::RawKeyboard),
        InputSource::Etw => Some(DedupChannel::Etw),
        InputSource::Legacy => Some(DedupChannel::Legacy),
        // 手机是独立设备，不与实体遥控器的 ETW/Raw 镜像共用跨来源去重。
        InputSource::Phone => None,
    }
}

#[derive(Debug, Default)]
pub struct ButtonStateMerger {
    keyboard: BTreeSet<RemoteButton>,
    legacy: BTreeSet<RemoteButton>,
    etw: BTreeSet<RemoteButton>,
    phone: BTreeSet<RemoteButton>,
    hid: BTreeSet<RemoteButton>,
    dedup: CrossSourceDedup,
}

impl ButtonStateMerger {
    pub fn update_keyboard(&mut self, event: RawKeyboardEvent) -> Vec<ButtonEdge> {
        self.update_keyboard_at(event, Instant::now())
    }

    /// 带到达时刻的键盘事件入口（跨来源去重按 `at` 判定，不取处理时刻）。
    pub fn update_keyboard_at(&mut self, event: RawKeyboardEvent, at: Instant) -> Vec<ButtonEdge> {
        let Some(button) = event.button() else {
            return Vec::new();
        };
        let accepted = if event.is_pressed() {
            self.dedup
                .accept_down(button, DedupChannel::RawKeyboard, at)
        } else {
            self.dedup.accept_up(button, DedupChannel::RawKeyboard, at)
        };
        if !accepted {
            return Vec::new();
        }
        let before = self.active_buttons();
        if event.is_pressed() {
            self.keyboard.insert(button);
        } else {
            self.keyboard.remove(&button);
        }
        edges_between(&before, &self.active_buttons())
    }

    /// 应用已经归因到遥控器的键盘边沿（key_gate 吞下的原始键）。
    /// 返回并集变化产生的语义边沿（与 [`Self::update_keyboard`] 一致）。
    pub fn apply_keyboard_button_edge(
        &mut self,
        button: RemoteButton,
        is_pressed: bool,
    ) -> Vec<ButtonEdge> {
        self.apply_keyboard_button_edge_at(button, is_pressed, Instant::now())
            .0
    }

    /// 带到达时刻的键盘边沿入口；第二返回值 `false` 表示被跨来源去重吞掉。
    pub fn apply_keyboard_button_edge_at(
        &mut self,
        button: RemoteButton,
        is_pressed: bool,
        at: Instant,
    ) -> (Vec<ButtonEdge>, bool) {
        let accepted = if is_pressed {
            self.dedup
                .accept_down(button, DedupChannel::RawKeyboard, at)
        } else {
            self.dedup.accept_up(button, DedupChannel::RawKeyboard, at)
        };
        if !accepted {
            return (Vec::new(), false);
        }
        let before = self.active_buttons();
        if is_pressed {
            self.keyboard.insert(button);
        } else {
            self.keyboard.remove(&button);
        }
        (edges_between(&before, &self.active_buttons()), true)
    }

    /// 应用带来源标签的边沿（RC003 三键的 legacy/ETW 来源；§5.8/§5.10）。
    /// 与 `keyboard` 合并为并集：同一按键任一来源按住即视为按住。
    pub fn apply_source_edge(
        &mut self,
        button: RemoteButton,
        is_pressed: bool,
        source: InputSource,
    ) -> Vec<ButtonEdge> {
        self.apply_source_edge_at(button, is_pressed, source, Instant::now())
            .0
    }

    /// 带到达时刻的来源边沿入口；第二返回值 `false` 表示被跨来源去重吞掉。
    pub fn apply_source_edge_at(
        &mut self,
        button: RemoteButton,
        is_pressed: bool,
        source: InputSource,
        at: Instant,
    ) -> (Vec<ButtonEdge>, bool) {
        if source == InputSource::RawInput {
            return self.apply_keyboard_button_edge_at(button, is_pressed, at);
        }
        if let Some(channel) = dedup_channel_for_source(source) {
            let accepted = if is_pressed {
                self.dedup.accept_down(button, channel, at)
            } else {
                self.dedup.accept_up(button, channel, at)
            };
            if !accepted {
                return (Vec::new(), false);
            }
        }
        let before = self.active_buttons();
        let bucket = self.source_bucket(source);
        if is_pressed {
            bucket.insert(button);
        } else {
            bucket.remove(&button);
        }
        (edges_between(&before, &self.active_buttons()), true)
    }

    /// 来源级释放：只取消该来源持有的按键，其他来源的手势不受影响
    /// （§5.8：不得用全局 `release_all` 收尾 ETW 手势）。
    pub fn release_source(&mut self, source: InputSource) -> Vec<ButtonEdge> {
        if let Some(channel) = dedup_channel_for_source(source) {
            self.dedup.clear_channel(channel);
        }
        if source == InputSource::RawInput {
            let before = self.active_buttons();
            self.keyboard.clear();
            return edges_between(&before, &self.active_buttons());
        }
        let before = self.active_buttons();
        self.source_bucket(source).clear();
        edges_between(&before, &self.active_buttons())
    }

    /// 当前按下的语义按键集合（全部来源的并集）。
    pub fn active_button_set(&self) -> BTreeSet<RemoteButton> {
        self.active_buttons()
    }

    pub fn update_hid_report(
        &mut self,
        report: &[u8],
    ) -> Result<Vec<ButtonEdge>, RawInputDecodeError> {
        let usages = decode_report_usages(report)?;
        Ok(self.update_hid_usages(usages))
    }

    /// 应用一份 HID 报文的 usage 集合（绝对状态），返回语义边沿。
    pub fn update_hid_usages(&mut self, usages: BTreeSet<u16>) -> Vec<ButtonEdge> {
        self.update_hid_usages_at(usages, Instant::now())
    }

    /// 带到达时刻的 HID 报文入口（跨来源去重按 `at` 判定）。
    pub fn update_hid_usages_at(&mut self, usages: BTreeSet<u16>, at: Instant) -> Vec<ButtonEdge> {
        let mut filtered = usages.clone();
        for (button, usage) in REMOTE_BUTTON_USAGES {
            let incoming = usages.contains(&usage);
            let current = self.hid.contains(&button);
            match (incoming, current) {
                (true, false) => {
                    if !self.dedup.accept_down(button, DedupChannel::RawHid, at) {
                        filtered.remove(&usage);
                    }
                }
                (false, true) => {
                    self.dedup.accept_up(button, DedupChannel::RawHid, at);
                }
                (false, false) => {
                    self.dedup.observe_release(button, DedupChannel::RawHid);
                }
                (true, true) => {}
            }
        }
        let before = self.active_buttons();
        self.hid = filtered.into_iter().filter_map(button_for_usage).collect();
        edges_between(&before, &self.active_buttons())
    }

    pub fn release_all(&mut self) -> Vec<ButtonEdge> {
        let active = self.active_buttons();
        self.keyboard.clear();
        self.legacy.clear();
        self.etw.clear();
        self.phone.clear();
        self.hid.clear();
        self.dedup.clear();
        active
            .into_iter()
            .map(|button| ButtonEdge {
                button,
                is_pressed: false,
            })
            .collect()
    }

    fn source_bucket(&mut self, source: InputSource) -> &mut BTreeSet<RemoteButton> {
        match source {
            InputSource::RawInput => &mut self.keyboard,
            InputSource::Legacy => &mut self.legacy,
            InputSource::Etw => &mut self.etw,
            InputSource::Phone => &mut self.phone,
        }
    }

    fn active_buttons(&self) -> BTreeSet<RemoteButton> {
        self.keyboard
            .union(&self.legacy)
            .chain(self.etw.iter())
            .chain(self.phone.iter())
            .chain(self.hid.iter())
            .copied()
            .collect()
    }
}

fn edges_between(
    before: &BTreeSet<RemoteButton>,
    after: &BTreeSet<RemoteButton>,
) -> Vec<ButtonEdge> {
    let mut edges = Vec::new();
    edges.extend(before.difference(after).copied().map(|button| ButtonEdge {
        button,
        is_pressed: false,
    }));
    edges.extend(after.difference(before).copied().map(|button| ButtonEdge {
        button,
        is_pressed: true,
    }));
    edges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_source_only_touches_its_own_bucket() {
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.apply_source_edge(RemoteButton::Back, true, InputSource::Legacy),
            vec![ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true
            }]
        );
        merger.apply_keyboard_button_edge(RemoteButton::Left, true);
        // 释放 ETW：没有任何变化。
        assert!(merger.release_source(InputSource::Etw).is_empty());
        // 释放 legacy：只抬起 Back，RawInput 的 Left 仍按住（§5.8）。
        assert_eq!(
            merger.release_source(InputSource::Legacy),
            vec![ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false
            }]
        );
        assert!(merger.active_button_set().contains(&RemoteButton::Left));
    }

    #[test]
    fn etw_and_legacy_edges_share_union_state() {
        let mut merger = ButtonStateMerger::default();
        merger.apply_source_edge(RemoteButton::Back, true, InputSource::Legacy);
        merger.apply_source_edge(RemoteButton::Back, true, InputSource::Etw);
        // 一个来源松开：并集仍含该键（另一个来源还按着）→ 无边沿。
        assert!(merger
            .apply_source_edge(RemoteButton::Back, false, InputSource::Etw)
            .is_empty());
        // 最后一位持有者松开才产生 UP。
        assert_eq!(
            merger.release_source(InputSource::Legacy),
            vec![ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false
            }]
        );
    }

    #[test]
    fn phone_source_is_independent_from_physical_buckets() {
        let mut merger = ButtonStateMerger::default();
        merger.apply_source_edge(RemoteButton::Back, true, InputSource::Phone);
        merger.apply_keyboard_button_edge(RemoteButton::Left, true);
        // 物理会话释放另一个键，不影响手机按住的键。
        assert_eq!(
            merger.release_source(InputSource::RawInput),
            vec![ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: false
            }]
        );
        assert!(merger.active_button_set().contains(&RemoteButton::Back));
        // 手机通道释放只抬起自己的键。
        assert_eq!(
            merger.release_source(InputSource::Phone),
            vec![ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false
            }]
        );
        assert!(merger.active_button_set().is_empty());
    }

    #[test]
    fn report_path_accepted_follows_the_current_target() {
        // 两条同型号遥控器（只差地址）与"同一支的另一个 HID 实例"（只差实例号）。
        let address = 0xc05d_39c2_d9db_u64;
        let bound = "\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_c05d39c2d9db#a&29fe826e&2&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";
        let sibling = "\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_c05d39c2d9db#a&29fe826e&1&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";
        let other = "\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_e85540b1b76b#a&842e54&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";

        // 有目标：只认目标地址——绑定路径与同地址的其他实例都算，另一支不算。
        assert!(report_path_accepted(bound, Some(address), bound));
        assert!(report_path_accepted(bound, Some(address), sibling));
        assert!(!report_path_accepted(bound, Some(address), other));
        // 绑定停在另一支上时，那一支同样不算、目标那一支照样算
        // （2026-10-13 现场：连的是 2 Pro，按 2 却让②步通过了）。
        assert!(!report_path_accepted(other, Some(address), other));
        assert!(report_path_accepted(other, Some(address), bound));
        // 还没有目标：沿用旧行为——只认绑定路径（大小写不敏感）。
        assert!(report_path_accepted(bound, None, bound));
        assert!(report_path_accepted(bound, None, &bound.to_uppercase()));
        assert!(!report_path_accepted(bound, None, sibling));
        assert!(!report_path_accepted(bound, None, other));
    }

    /// 多遥控器（2026-12-24）：两支遥控器都在用时，任一支的报文都接受；
    /// 不在集合里的第三支仍不算；集合为空时退回"只认绑定路径"。
    #[test]
    fn report_path_accepted_for_targets_accepts_every_connected_remote() {
        let first = 0xc05d_39c2_d9db_u64;
        let second = 0xe855_40b1_b76b_u64;
        let first_path = "\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_c05d39c2d9db#a&29fe826e&2&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";
        let second_path = "\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_e85540b1b76b#a&842e54&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";
        let third_path = "\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&012717_pid&32b8_rev&00a4_001122334455#a&1&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}";

        assert!(report_path_accepted_for_targets(
            first_path,
            &[first, second],
            first_path
        ));
        assert!(report_path_accepted_for_targets(
            first_path,
            &[first, second],
            second_path
        ));
        assert!(!report_path_accepted_for_targets(
            first_path,
            &[first, second],
            third_path
        ));
        // 集合为空：退回旧行为（只认绑定路径）。
        assert!(report_path_accepted_for_targets(
            first_path,
            &[],
            first_path
        ));
        assert!(!report_path_accepted_for_targets(
            first_path,
            &[],
            second_path
        ));

        // 候选过滤按集合收窄：两支都保留，第三支被过滤掉。
        let paths = vec![
            first_path.to_owned(),
            second_path.to_owned(),
            third_path.to_owned(),
        ];
        assert_eq!(
            filter_paths_for_targets(&paths, &[first, second]),
            vec![first_path.to_owned(), second_path.to_owned()]
        );
        // 集合为空：原样返回（旧行为）。
        assert_eq!(filter_paths_for_targets(&paths, &[]), paths);
        // 一个都不匹配：返回空（绝不退回未过滤集合）。
        assert!(filter_paths_for_targets(&paths, &[0x9999_9999_9999]).is_empty());

        // 离线设备不在已连接集合里，唤醒仍必须从路径解析出它自己的地址。
        assert_eq!(remote_address_from_path(first_path), Some(0xc05d_39c2_d9db));
        assert_eq!(
            remote_address_from_path(&second_path.to_uppercase()),
            Some(0xe855_40b1_b76b)
        );
        assert_eq!(remote_address_from_path(third_path), Some(0x0011_2233_4455));
        assert_eq!(
            remote_address_from_path(r"\\?\HID#VID_2717&PID_32B8&REV_00A4#instance"),
            None
        );
    }

    #[test]
    fn report_flow_gap_logs_first_and_long_gaps_only() {
        let now = Instant::now();
        let threshold = Duration::from_secs(5);
        // 监听器启动后的第一条：gap=0，调用方据此写 first=true。
        assert_eq!(report_flow_gap_ms(None, now, threshold), Some(0));
        // 短间隔不刷屏。
        assert_eq!(
            report_flow_gap_ms(Some(now - Duration::from_secs(1)), now, threshold),
            None
        );
        // 阈值边界与长时间闲置。
        assert_eq!(
            report_flow_gap_ms(Some(now - Duration::from_secs(5)), now, threshold),
            Some(5_000)
        );
        assert_eq!(
            report_flow_gap_ms(Some(now - Duration::from_secs(3_600)), now, threshold),
            Some(3_600_000)
        );
        // 时钟回拨不得被误判成“第一条”。
        assert_eq!(
            report_flow_gap_ms(Some(now + Duration::from_secs(1)), now, threshold),
            None
        );
    }

    fn report(usages: &[u16]) -> Vec<u8> {
        let mut bytes = vec![0x01, 0x00, 0x00, 0, 0, 0, 0, 0, 0];
        for (index, usage) in usages.iter().take(3).enumerate() {
            bytes[3 + index * 2..5 + index * 2].copy_from_slice(&usage.to_le_bytes());
        }
        bytes
    }

    fn keyboard(virtual_key: u16, message: u32) -> RawKeyboardEvent {
        RawKeyboardEvent {
            make_code: 0,
            flags: 0,
            virtual_key,
            message,
        }
    }

    #[test]
    fn matches_both_windows_xiaomi_remote_device_path_shapes() {
        assert!(device_path_matches_xiaomi_remote(
            r"\\?\HID#VID_2717&PID_32B8&REV_00A4#instance"
        ));
        assert!(device_path_matches_xiaomi_remote(
            r"\\?\HID#{1812}_Dev_VID&012717_PID&32B8_REV&00A4_instance"
        ));
        assert!(!device_path_matches_xiaomi_remote(
            r"\\?\HID#VID_2717&PID_0001#instance"
        ));
    }

    #[test]
    fn device_selection_fails_closed() {
        assert_eq!(
            select_single_device_path(&[]),
            Err(DevicePathError::Missing)
        );
        let paths = vec![
            r"\\?\HID#VID_2717&PID_32B8#one".to_owned(),
            r"\\?\HID#VID_2717&PID_32B8#two".to_owned(),
        ];
        assert_eq!(
            select_single_device_path(&paths),
            Err(DevicePathError::Ambiguous(2))
        );
    }

    /// 多候选时优先保持既有绑定（2026-09-18）。
    ///
    /// 保护的是"换绑即丢释放边沿"这条代价：键盘接口与 HID 接口同时出现、
    /// 或蓝牙 HID 重新枚举时，若每次审计都在等价候选之间改绑，按住中的按键就
    /// 永远等不到 UP 边沿，形成粘键——下游热键（如输入法语音和弦）随之整体失效，
    /// 且极难归因。因此旧绑定仍在候选里时必须继续用它。
    #[test]
    fn preferred_binding_is_kept_when_it_is_still_a_candidate() {
        let one = r"\\?\HID#VID_2717&PID_32B8#one".to_owned();
        let two = r"\\?\HID#VID_2717&PID_32B8#two".to_owned();
        let paths = vec![one.clone(), two.clone()];

        assert_eq!(
            select_single_device_path_preferring(&paths, &one),
            Ok(one.clone())
        );
        assert_eq!(
            select_single_device_path_preferring(&paths, &two),
            Ok(two.clone())
        );
        // 大小写归一后仍要命中：设备名由系统给出，大小写不作保证。
        assert_eq!(
            select_single_device_path_preferring(&paths, &one.to_uppercase()),
            Ok(one.clone())
        );

        // 旧绑定已不在候选里 → 不猜，仍然 fail closed。
        let gone = r"\\?\HID#VID_2717&PID_32B8#gone".to_owned();
        assert_eq!(
            select_single_device_path_preferring(&paths, &gone),
            Err(DevicePathError::Ambiguous(2))
        );
        // 无偏好时与旧函数行为一致（向后兼容）。
        assert_eq!(
            select_single_device_path_preferring(&paths, ""),
            Err(DevicePathError::Ambiguous(2))
        );
    }

    /// 偏好不改变单候选与空候选的结果。
    #[test]
    fn preferred_binding_does_not_change_single_or_empty_candidates() {
        let only = r"\\?\HID#VID_2717&PID_32B8#only".to_owned();
        assert_eq!(
            select_single_device_path_preferring(std::slice::from_ref(&only), "whatever"),
            Ok(only.clone())
        );
        assert_eq!(
            select_single_device_path_preferring(&[], "whatever"),
            Err(DevicePathError::Missing)
        );
    }

    #[test]
    fn decodes_all_supported_report_shapes_and_unknown_usages() {
        let full = report(&[0x0028, 0x0052, 0xFFFF]);
        let expected = BTreeSet::from([0x0028, 0x0052, 0xFFFF]);
        let compact = [&[0x01][..], &full[3..]].concat();
        assert_eq!(decode_report_usages(&full).unwrap(), expected);
        assert_eq!(decode_report_usages(&compact).unwrap(), expected);
        assert_eq!(decode_report_usages(&full[3..]).unwrap(), expected);
    }

    #[test]
    fn xiaomi_button_usage_table_covers_xiaomi_buttons_and_new_buttons_are_cast_only() {
        let xiaomi: Vec<_> = ALL_BUTTONS
            .iter()
            .copied()
            .filter(|button| {
                !matches!(
                    button,
                    RemoteButton::Youtube | RemoteButton::Netflix | RemoteButton::Input
                )
            })
            .collect();
        assert_eq!(REMOTE_BUTTON_USAGES.len(), xiaomi.len());
        let usages: BTreeSet<_> = REMOTE_BUTTON_USAGES
            .iter()
            .map(|(_, usage)| *usage)
            .collect();
        assert_eq!(usages.len(), xiaomi.len());
        for button in xiaomi {
            let usage = usage_for_button(button);
            assert_eq!(button_for_usage(usage), Some(button));
        }
        for button in [
            RemoteButton::Youtube,
            RemoteButton::Netflix,
            RemoteButton::Input,
        ] {
            assert!(REMOTE_BUTTON_USAGES
                .iter()
                .all(|(candidate, _)| *candidate != button));
        }
        assert_eq!(button_for_usage(0x003E), None, "voice stays on ATVV");
    }

    #[test]
    fn splits_multiple_raw_hid_reports() {
        let first = report(&[0x0028]);
        let second = report(&[0x0052]);
        let mut body = Vec::from(9u32.to_le_bytes());
        body.extend_from_slice(&2u32.to_le_bytes());
        body.extend_from_slice(&first);
        body.extend_from_slice(&second);
        assert_eq!(parse_raw_hid_body(&body).unwrap(), vec![&first, &second]);
    }

    #[test]
    fn repeated_keyboard_down_emits_one_edge() {
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.update_keyboard(keyboard(0x26, 0x0100)),
            vec![ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: true,
            }]
        );
        assert!(merger.update_keyboard(keyboard(0x26, 0x0100)).is_empty());
        assert_eq!(
            merger.update_keyboard(keyboard(0x26, 0x0101)),
            vec![ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: false,
            }]
        );
    }

    #[test]
    fn keyboard_and_hid_sources_share_one_logical_hold() {
        let mut merger = ButtonStateMerger::default();
        assert_eq!(merger.update_keyboard(keyboard(0x26, 0x0100)).len(), 1);
        assert!(merger
            .update_hid_report(&report(&[0x0052]))
            .unwrap()
            .is_empty());
        assert!(merger.update_keyboard(keyboard(0x26, 0x0101)).is_empty());
        assert_eq!(merger.update_hid_report(&report(&[])).unwrap().len(), 1);
    }

    #[test]
    fn voice_key_is_excluded_from_ordinary_button_path() {
        let mut merger = ButtonStateMerger::default();
        assert!(merger.update_keyboard(keyboard(0x74, 0x0100)).is_empty());
        assert!(merger
            .update_hid_report(&report(&[0x003E]))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn release_all_clears_every_source_once() {
        let mut merger = ButtonStateMerger::default();
        merger.update_keyboard(keyboard(0x27, 0x0100));
        merger.update_hid_report(&report(&[0x0028])).unwrap();
        let releases = merger.release_all();
        assert_eq!(releases.len(), 2);
        assert!(releases.iter().all(|edge| !edge.is_pressed));
        assert!(merger.release_all().is_empty());
    }

    fn edge(button: RemoteButton, is_pressed: bool) -> Vec<ButtonEdge> {
        vec![ButtonEdge { button, is_pressed }]
    }

    /// 设备移除/监听器停止触发的 `release_all` 必须同时清掉跨来源去重状态：
    /// 之后短窗内的新边沿不得被旧的吸收令牌误吞。
    #[test]
    fn release_all_clears_cross_source_dedup_state() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let home = RemoteButton::Home;
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(1)),
            (edge(home, false), true)
        );
        assert!(merger.release_all().is_empty());
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0100), t0 + ms(2)),
            edge(home, true)
        );
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0101), t0 + ms(3)),
            edge(home, false)
        );
    }

    /// 2.0.17 现场：ETW 先派发完整 Down/Up，1ms 后 Raw Input 的镜像边沿到达。
    /// 镜像按下/松开必须整对被吞掉，只产生一轮并集边沿，且不残留按下状态。
    #[test]
    fn etw_completed_press_absorbs_late_raw_keyboard_and_hid_mirrors() {
        let t0 = Instant::now();
        let home = RemoteButton::Home;
        let ms = Duration::from_millis;

        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(1)),
            (edge(home, false), true)
        );
        // Raw Input 键盘镜像（VK 0x24 = Home），在短窗内迟到。
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0100), t0 + ms(2))
            .is_empty());
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0101), t0 + ms(3))
            .is_empty());
        assert!(merger.active_button_set().is_empty());
        // 吞掉的镜像 Up 不得变成错误释放：下一次真实按压照常产生边沿。
        let late = t0 + ms(200);
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0100), late),
            edge(home, true)
        );
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0101), late + ms(1)),
            edge(home, false)
        );

        // HID 报文镜像同样被吞掉（usage 0x004A = Home）。
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t1),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t1 + ms(1)),
            (edge(home, false), true)
        );
        assert!(merger
            .update_hid_usages_at(BTreeSet::from([0x004A]), t1 + ms(2))
            .is_empty());
        assert!(merger
            .update_hid_usages_at(BTreeSet::new(), t1 + ms(3))
            .is_empty());
        assert!(merger.active_button_set().is_empty());
        let after = t1 + ms(200);
        assert_eq!(
            merger.update_hid_usages_at(BTreeSet::from([0x004A]), after),
            edge(home, true)
        );
        assert_eq!(
            merger.update_hid_usages_at(BTreeSet::new(), after + ms(1)),
            edge(home, false)
        );
    }

    /// 同一物理按压的镜像若经 Raw 侧两条通道（键盘 + HID）先后到达，只消耗
    /// 一枚吸收令牌，另一通道在极短时间差内一并吞掉，不得触发第二次边沿。
    #[test]
    fn etw_completed_press_absorbs_concurrent_keyboard_and_hid_mirrors() {
        let t0 = Instant::now();
        let home = RemoteButton::Home;
        let ms = Duration::from_millis;
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(1)),
            (edge(home, false), true)
        );
        // 两条 Raw 通道的镜像按下沿相差 1ms：键盘先到消耗令牌，HID 走同按压连带吸收。
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0100), t0 + ms(2))
            .is_empty());
        assert!(merger
            .update_hid_usages_at(BTreeSet::from([0x004A]), t0 + ms(3))
            .is_empty());
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0101), t0 + ms(4))
            .is_empty());
        assert!(merger
            .update_hid_usages_at(BTreeSet::new(), t0 + ms(5))
            .is_empty());
        assert!(merger.active_button_set().is_empty());
        // 连带吸收不产生额外令牌：超窗后的新 Raw 按压照常成击。
        let after = t0 + ms(300);
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0100), after),
            edge(home, true)
        );
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0101), after + ms(1)),
            edge(home, false)
        );
    }

    /// 反方向：Raw Input 先完成一次按压，短窗内迟到的 ETW 镜像同样被吞掉
    /// （`OrdinaryGate` 之外的第二道兜底）。
    #[test]
    fn raw_completed_press_absorbs_late_etw_mirror() {
        let t0 = Instant::now();
        let home = RemoteButton::Home;
        let ms = Duration::from_millis;
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0100), t0),
            edge(home, true)
        );
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0101), t0 + ms(1)),
            edge(home, false)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0 + ms(2)),
            (Vec::new(), false)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(3)),
            (Vec::new(), false)
        );
        assert!(merger.active_button_set().is_empty());
        // 吞掉的镜像不产生吸收令牌：后续新的 ETW 按压仍正常。
        let t1 = t0 + ms(200);
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t1),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t1 + ms(1)),
            (edge(home, false), true)
        );
    }

    /// 去重不能压制快速连按/双击：吸收令牌按先后一次按压消费一次，第二击
    /// 即使在短窗内也照常产生边沿；超窗后的新按压更不受影响。
    #[test]
    fn cross_source_dedup_keeps_fast_repeat_and_after_window_presses() {
        let t0 = Instant::now();
        let home = RemoteButton::Home;
        let ms = Duration::from_millis;
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(1)),
            (edge(home, false), true)
        );
        // 第一击的 Raw 镜像：被吞。
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0100), t0 + ms(2))
            .is_empty());
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0101), t0 + ms(3))
            .is_empty());
        // 第二击（间隔 80ms，仍在 150ms 去重窗内）从 Raw 先到：必须正常成击。
        let second = t0 + ms(80);
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0100), second),
            edge(home, true)
        );
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0101), second + ms(1)),
            edge(home, false)
        );
        // 同一物理第二击的 ETW 迟到镜像：被第二击吸收，不产生第三轮。
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, second + ms(2)),
            (Vec::new(), false)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, second + ms(3)),
            (Vec::new(), false)
        );
        // 超过去重窗的新按压仍正常。
        let after = t0 + ms(400);
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0100), after),
            edge(home, true)
        );
        assert_eq!(
            merger.update_keyboard_at(keyboard(0x24, 0x0101), after + ms(1)),
            edge(home, false)
        );
    }

    /// 双来源时间重叠时仍由并集去重完成，只产生一轮边沿；该按压由两侧共同
    /// 参与时不产生吸收令牌，紧接着的同源新按压不得被吞。
    #[test]
    fn cross_source_overlap_union_stays_single_and_leaves_no_token() {
        let t0 = Instant::now();
        let home = RemoteButton::Home;
        let ms = Duration::from_millis;
        let mut merger = ButtonStateMerger::default();
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0),
            (edge(home, true), true)
        );
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0100), t0 + ms(1))
            .is_empty());
        assert!(merger
            .update_keyboard_at(keyboard(0x24, 0x0101), t0 + ms(2))
            .is_empty());
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(3)),
            (edge(home, false), true)
        );
        assert!(merger.active_button_set().is_empty());
        assert_eq!(
            merger.apply_source_edge_at(home, true, InputSource::Etw, t0 + ms(20)),
            (edge(home, true), true)
        );
        assert_eq!(
            merger.apply_source_edge_at(home, false, InputSource::Etw, t0 + ms(21)),
            (edge(home, false), true)
        );
    }

    /// D2 改绑后 Raw Input 静默、ETW 是唯一来源：连续快速按压全部放行。
    #[test]
    fn etw_only_presses_are_never_deduplicated() {
        let t0 = Instant::now();
        let home = RemoteButton::Home;
        let ms = Duration::from_millis;
        let mut merger = ButtonStateMerger::default();
        for index in 0..3u64 {
            let at = t0 + ms(index * 30);
            assert_eq!(
                merger.apply_source_edge_at(home, true, InputSource::Etw, at),
                (edge(home, true), true)
            );
            assert_eq!(
                merger.apply_source_edge_at(home, false, InputSource::Etw, at + ms(1)),
                (edge(home, false), true)
            );
        }
        assert!(merger.active_button_set().is_empty());
    }

    /// 多遥控器：键盘报文活性按设备 token 记录，互不覆盖。
    #[test]
    fn keyboard_report_liveness_is_tracked_per_device() {
        let t0 = Instant::now();
        let mut snapshot = RawInputSnapshot::default();
        snapshot.record_keyboard_report(Some("c05d39c2d9db"), t0);
        assert_eq!(snapshot.last_keyboard_report_at, Some(t0));
        let second_at = t0 + Duration::from_secs(1);
        snapshot.record_keyboard_report(Some("e85540b1b76b"), second_at);
        assert_eq!(
            snapshot
                .last_keyboard_report_at_by_device
                .get("c05d39c2d9db")
                .copied(),
            Some(t0)
        );
        assert_eq!(
            snapshot
                .last_keyboard_report_at_by_device
                .get("e85540b1b76b")
                .copied(),
            Some(second_at)
        );
        // 无设备标识仍更新全局字段，不污染任何设备条目。
        let third_at = t0 + Duration::from_secs(2);
        snapshot.record_keyboard_report(None, third_at);
        assert_eq!(snapshot.last_keyboard_report_at, Some(third_at));
        assert_eq!(
            snapshot
                .last_keyboard_report_at_by_device
                .get("c05d39c2d9db")
                .copied(),
            Some(t0)
        );
    }

    #[test]
    fn recent_remote_edges_match_one_to_one_by_button_and_edge() {
        let now = Instant::now();
        let device_a = "c05d39c2d9db";
        let device_b = "e85540b1b76b";
        note_recent_remote_edge(device_a, RemoteButton::Home, true, now);
        note_recent_remote_edge(device_b, RemoteButton::Home, true, now);
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Home, true, Duration::from_millis(800)),
            Some(device_a.to_owned())
        );
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Home, true, Duration::from_millis(800)),
            Some(device_b.to_owned())
        );
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Home, true, Duration::from_millis(800)),
            None,
            "一压一取：令牌不会重复发给多条 ETW 边沿"
        );

        // 已绑定设备只消费自己那条；别的设备令牌继续留给未绑定连接。
        note_recent_remote_edge(device_a, RemoteButton::Back, true, now);
        note_recent_remote_edge(device_b, RemoteButton::Back, true, now);
        assert!(consume_recent_remote_edge_for(
            device_a,
            RemoteButton::Back,
            true,
            Duration::from_millis(800)
        ));
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Back, true, Duration::from_millis(800)),
            Some(device_b.to_owned())
        );

        // 超出窗口的旧边沿不再匹配，并在下一次操作时被清理。
        let stale = Instant::now() - Duration::from_secs(3);
        note_recent_remote_edge(device_a, RemoteButton::Up, true, stale);
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Up, true, Duration::from_millis(800)),
            None
        );
    }

    #[test]
    fn recent_remote_edge_note_collapses_repeated_down_for_same_device() {
        let now = Instant::now();
        let device = "c05d39c2d9db";
        note_recent_remote_edge(device, RemoteButton::Up, true, now);
        note_recent_remote_edge(device, RemoteButton::Up, true, now + Duration::from_secs(1));
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Up, true, Duration::from_millis(800)),
            Some(device.to_owned())
        );
        assert_eq!(
            take_recent_remote_edge(RemoteButton::Up, true, Duration::from_millis(800)),
            None
        );
    }
}
