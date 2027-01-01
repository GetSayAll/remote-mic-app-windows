//! RC003 三键 ETW 派发管线与 §5.10 owner 交接（Phase 2）。
//!
//! 管线只消费 [`PipelineEvent`]，与采集承载解耦：
//! - `SAYALL_RC003_ETW=1`：**进程内**实时会话（开发/验证形态；需管理员）。
//! - `SAYALL_RC003_ETW=service`：**机器级服务**中继（生产形态，§5.6）——
//!   应用创建 `SayAll.BthPortEtwRelay.v1.<pid>` 管道，SYSTEM 服务反连并推送
//!   过滤后的记录；采集进程只转发 RC003 发现响应与 0x0064 报告。
//!
//! 管线职责（§5.8/§5.10）：绑定/歧义/脱敏 → 不派发；边沿带 `InputSource::Etw`
//! 进入引擎；统计丢失/断连/关开关 → `ReleaseSource(Etw)` + 恢复基线；owner
//! 选举以全按键开关为意图，ETW 就绪（已绑定、未歧义、未恢复、可信 ≥2 拍）
//! 才接管，否则 legacy 继续。8 个原生效果键另过 [`OrdinaryGate`]：以遥控器
//! 键盘报文是否仍在到达判断原生交付是否真的在发生（2026-12-11 起；此前看
//! 设备节点是否枚举，过渡态会误判成"原生在线"而让按键全死）。

use crate::bthport_etw::{
    button_for_usage, BindingState, EtwFrame, EtwSession, KeyEdge, LossDetector, LossReason,
    LossVerdict, PipelineEvent, USAGE_VOICE_F5,
};
use crate::button_mapping::EngineMessage;
use crate::chromecast::{CastKeyNotification, CastKeyTracker};
use crate::raw_input::{ButtonEdge, InputSource, RawInputSnapshot, RemoteButton};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 承载模式门禁：`1` = 进程内会话（开发）；`service` = 机器级服务中继（生产）。
pub const ENV_GATE: &str = "SAYALL_RC003_ETW";
/// 门禁/验证用：预期遥控器 BLE 地址（12 位十六进制，大小写不敏感，如
/// `c05d39c2d9db`）。生产接线由设置层的所选设备地址提供（Phase 3）。
pub const ENV_EXPECTED_ADDR: &str = "SAYALL_RC003_ADDR";

/// v1：全部可映射键都交给 ETW 派发（无用户开关）。
///
/// 安全门见 [`OrdinaryGate`]：按「遥控器键盘报文是否仍在到达」判断原生交付
/// 是否真的在发生，正常键盘模式下不派发，避免与原生动作双发。
fn etw_ordinary_requested() -> bool {
    true
}

/// 原型纳入 ETW 派发且需要 D2 安全门的 8 个原生效果键：
/// 方向/确定/主页/菜单/TV（与 [`crate::send_input::REPLACE_CAPABLE_BUTTONS`] 一致）。
///
/// 原生交付仍在发生时（Raw Input 键盘报文持续到达）不允许 ETW 派发；
/// 否则原生键由 OS 交付、再派发即双发。
fn is_etw_ordinary_gated(button: RemoteButton) -> bool {
    matches!(
        button,
        RemoteButton::Up
            | RemoteButton::Down
            | RemoteButton::Left
            | RemoteButton::Right
            | RemoteButton::Ok
            | RemoteButton::Home
            | RemoteButton::Menu
            | RemoteButton::Tv
    )
}

/// 原型白名单：全部 13 个可映射键（语音键由 ATVV 处理，不在表内）。
/// 返回/电源/音量±/Mute 无原生按键效果，沿用既有直通；8 个原生效果键走 D2 安全门。
fn is_etw_ordinary_button(button: RemoteButton) -> bool {
    is_etw_ordinary_gated(button)
        || matches!(
            button,
            RemoteButton::Back
                | RemoteButton::VolumeUp
                | RemoteButton::VolumeDown
                | RemoteButton::VolumeMute
                | RemoteButton::Power
        )
}

fn etw_button_for_usage(usage: u16, requested: bool) -> Option<RemoteButton> {
    if !requested {
        return button_for_usage(usage);
    }
    crate::raw_input::button_for_usage(usage).filter(|button| is_etw_ordinary_button(*button))
}

/// D2 安全门的「原生交付活性」窗口（2026-12-11）。
///
/// 同一次按压若走了原生键盘路径，其 Raw Input 键盘报文必然**先**到：Raw Input
/// 在驱动栈内即刻投递，ETW 中继有批量刷写（~100ms）经 SYSTEM 服务转发。因此
/// 在 ETW 边沿处理时回看这个窗口，就能按「每次按压」判断原生交付是否真的在
/// 发生，而不是看设备节点是否枚举在位——2026-12-11 现场证明两者会脱节：
/// `raw_phase=Ready matched_device_count=1` 的同时原生交付已死（D2 改绑/重连
/// 过渡后），ETW 全被跳过，方向/OK/主页/菜单/TV 全死。
const RAW_KEYBOARD_LIVENESS: Duration = Duration::from_millis(1000);

/// Raw Input 边沿与 ETW 边沿关联窗口：Raw 先到、ETW 经服务中继约 100–300ms 后到。
const RAW_ETW_ATTRIBUTION_WINDOW: Duration = Duration::from_millis(800);

fn raw_keyboard_liveness_for(
    snapshot: &RawInputSnapshot,
    device: Option<&str>,
    now: Instant,
) -> (bool, Option<u128>) {
    let report_at = match device {
        Some(token) => snapshot
            .last_keyboard_report_at_by_device
            .get(token)
            .copied(),
        None => snapshot.last_keyboard_report_at,
    };
    let raw_age_ms = report_at.map(|at| now.saturating_duration_since(at).as_millis());
    let raw_live =
        report_at.is_some_and(|at| now.saturating_duration_since(at) < RAW_KEYBOARD_LIVENESS);
    (raw_live, raw_age_ms)
}

fn raw_keyboard_recently_delivered(snapshot: &RawInputSnapshot, now: Instant) -> bool {
    raw_keyboard_liveness_for(snapshot, None, now).0
}

/// 普通键 ETW 派发安全门的逐边沿决策（纯逻辑，便于单元验证）。
#[derive(Debug, Default)]
struct OrdinaryGate {
    /// 设备 token → 已由 ETW 派发 DOWN、尚未派发配对 UP 的键。UP 按配对放行，
    /// 不能按活性瞬时值再判一次——按住中途原生窗口恢复时若吞掉 ETW 的 UP，
    /// 引擎会留下永远等不到释放的按下沿（粘键）。
    ///
    /// 多遥控器（2026-12-25）：配对按设备隔离——两台遥控器交错按同一键时，
    /// A 的 UP 不得把 B 的配对记录一起清掉（旧全局集合会让 B 的 UP 变成孤立
    /// 释放被丢弃，引擎按设备通道留下粘键）。无设备 token 的旧路径归入 `None`
    /// 桶，行为与过去一致。
    etw_held: BTreeMap<Option<String>, BTreeSet<RemoteButton>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrdinaryDecision {
    Dispatch,
    /// 原生键盘报文仍在到达：本次按压已由系统原生交付，ETW 再派发即双发。
    SkipRawLive,
    /// 没有配对 ETW 按下沿的释放沿（该键 DOWN 被活性门跳过），丢弃以免
    /// 向引擎投递孤立 UP。
    SkipUnpaired,
}

impl OrdinaryGate {
    fn decide(&mut self, button: RemoteButton, down: bool, raw_live: bool) -> OrdinaryDecision {
        self.decide_for(None, button, down, raw_live)
    }

    fn decide_for(
        &mut self,
        device: Option<&str>,
        button: RemoteButton,
        down: bool,
        raw_live: bool,
    ) -> OrdinaryDecision {
        let key = device.map(str::to_owned);
        if down {
            if raw_live {
                return OrdinaryDecision::SkipRawLive;
            }
            self.etw_held.entry(key).or_default().insert(button);
            OrdinaryDecision::Dispatch
        } else {
            let removed = self
                .etw_held
                .get_mut(&key)
                .is_some_and(|held| held.remove(&button));
            if removed {
                if self.etw_held.get(&key).is_some_and(BTreeSet::is_empty) {
                    self.etw_held.remove(&key);
                }
                OrdinaryDecision::Dispatch
            } else {
                OrdinaryDecision::SkipUnpaired
            }
        }
    }

    /// 单台设备断开时只清该设备的配对记录，其他设备的按压不受影响。
    fn clear_device(&mut self, device: Option<&str>) {
        self.etw_held.remove(&device.map(str::to_owned));
    }

    fn clear(&mut self) {
        self.etw_held.clear();
    }
}

/// 解析 `SAYALL_RC003_ADDR`：显示序十六进制 → 线上 LE 字节序。
fn expected_address_from_env() -> Option<[u8; 6]> {
    let text = std::env::var(ENV_EXPECTED_ADDR).ok()?;
    let text: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if text.len() != 12 {
        return None;
    }
    let mut bytes = [0u8; 6];
    for (index, slot) in bytes.iter_mut().enumerate() {
        let pair = &text[(5 - index) * 2..(5 - index) * 2 + 2];
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(bytes)
}

/// `BluetoothLEDevice` 地址（u64，显示序）→ BthPort 事件里的 6 字节 LE 地址。
pub(crate) fn address_bytes_from_u64(address: u64) -> [u8; 6] {
    let be = address.to_be_bytes();
    [be[7], be[6], be[5], be[4], be[3], be[2]]
}

/// Raw Input 设备 token（12 位显示序十六进制）→ 与 BthPort 地址比较的 6 字节 LE。
fn address_bytes_from_token(token: &str) -> Option<[u8; 6]> {
    let text = token.trim();
    if text.len() != 12 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u64::from_str_radix(text, 16).ok()?;
    Some(address_bytes_from_u64(value))
}

/// RC003 ETW 绑定/推理的地址候选：只可能是 RC003 或尚未识别型号的地址。
/// 已知其他型号（RC001、Chromecast）与 RC003 共享 ATVV 服务 UUID、也会发出
/// mentions_rc003 的发现帧，不能算作 RC003 预期地址，也不能作为盲推目标；
/// 同时存在它们时必须关闭「唯一候选」盲推，否则会把它们的连接误绑成 RC003。
fn rc003_etw_address_eligible(model: Option<crate::RemoteModel>) -> bool {
    matches!(
        model,
        None | Some(crate::RemoteModel::Unknown) | Some(crate::RemoteModel::Rc003)
    )
}

fn expected_rc003_addresses_from(addresses: &[(u64, Option<crate::RemoteModel>)]) -> Vec<[u8; 6]> {
    addresses
        .iter()
        .filter(|(_, model)| rc003_etw_address_eligible(*model))
        .map(|(address, _)| address_bytes_from_u64(*address))
        .collect()
}

fn rc003_inference_allowed_from(models: &[Option<crate::RemoteModel>]) -> bool {
    models
        .iter()
        .all(|model| rc003_etw_address_eligible(*model))
}

/// D2 改绑只允许活动设备是 RC003（或无活动信息/启动过渡态）；活动设备是
/// 其它已知型号时 fail-open，避免把非 RC003 遥控器的 HID 接口改绑。
fn d2_rebind_model_allows(active: Option<crate::RemoteModel>) -> bool {
    !matches!(active, Some(model) if model != crate::RemoteModel::Rc003)
}

/// 生产地址来源（Phase 3）：环境变量（门禁）优先，否则用应用已连接的遥控器
/// 地址集合（`remote_target`，随 BLE 会话发布/清除）。动态求值——BLE 会话
/// 通常晚于管线线程就绪。
///
/// 多遥控器（2026-12-24）：返回**全部**预期地址（各支 RC003 各自绑定自己的
/// 连接）；单设备时与旧的单地址行为一致。
fn current_expected_addresses() -> Vec<[u8; 6]> {
    if let Some(address) = expected_address_from_env() {
        return vec![address];
    }
    let addresses: Vec<(u64, Option<crate::RemoteModel>)> = crate::remote_target::addresses()
        .into_iter()
        .map(|address| (address, crate::ble::remote_model_for_address(address)))
        .collect();
    expected_rc003_addresses_from(&addresses)
}

/// 同时存在已连接的非 RC003 遥控器（Chromecast / RC001）时，禁止把“唯一
/// RC003 地址”盲推给未知地址的连接：它们与 RC003 共享 ATVV 服务 UUID，也会发
/// mentions_rc003 发现帧，盲推会让他机连接抢走小米 token。
fn rc003_inference_allowed() -> bool {
    let models: Vec<Option<crate::RemoteModel>> = crate::remote_target::addresses()
        .into_iter()
        .map(crate::ble::remote_model_for_address)
        .collect();
    rc003_inference_allowed_from(&models)
}

fn pair_unique_if_allowed(binding: &mut BindingSet, expected: &[[u8; 6]]) -> Vec<(u16, String)> {
    if !rc003_inference_allowed() {
        return Vec::new();
    }
    binding.pair_unique_unassigned(expected)
}

/// 多遥控器（2026-12-24）：每连接一个独立的单设备 [`BindingState`]。
///
/// 不同 RC003 的 BLE 连接句柄各自观察发现/完成/0x0064 通知，互不干扰：
/// 每连接独立 tracker / 恢复窗口 / 基线；边沿带上设备 token，交给引擎按设备
/// 手势通道隔离。单连接时行为与原单实例 BindingState 完全一致。
#[derive(Default)]
struct BindingSet {
    states: BTreeMap<u16, BindingState>,
    /// 连接句柄 → 对端地址（LE 6 字节），来自 ConnectionComplete。
    addresses: BTreeMap<u16, [u8; 6]>,
    /// 连接早于 ETW 会话建立且多支候选无法从 Discovery 推断地址时，用同一次
    /// 物理按压的 Raw Input 精确 token 绑定（小米多遥控器，对齐 Chromecast）。
    inferred_tokens: BTreeMap<u16, String>,
}

fn address_token_for(address: &[u8; 6]) -> String {
    crate::remote_target::address_token(crate::bthport_etw::address_u64(address))
}

impl BindingSet {
    fn token_for(&self, connection: u16) -> Option<String> {
        if let Some(address) = self.addresses.get(&connection) {
            return Some(address_token_for(address));
        }
        self.inferred_tokens.get(&connection).cloned()
    }

    fn token_assigned_to_other(&self, connection: u16, address: &[u8; 6]) -> bool {
        let token = address_token_for(address);
        self.addresses
            .iter()
            .any(|(candidate, known)| *candidate != connection && known == address)
            || self
                .inferred_tokens
                .iter()
                .any(|(candidate, existing)| *candidate != connection && *existing == token)
    }

    /// 用精确证据的 token（Raw Input 边沿或 GATT 归因探测）绑定连接；token 必须是
    /// 当前预期地址。权威地址（ConnectionComplete）优先；推断 token 可被新证据纠正。
    fn bind_inferred_token(&mut self, connection: u16, token: &str, expected: &[[u8; 6]]) -> bool {
        let Some(address) = address_bytes_from_token(token) else {
            return false;
        };
        if !expected.contains(&address) {
            return false;
        }
        if let Some(known) = self.addresses.get(&connection) {
            return *known == address;
        }
        if self
            .addresses
            .iter()
            .any(|(candidate, known)| *candidate != connection && *known == address)
        {
            return false;
        }
        let normalized = token.trim().to_ascii_lowercase();
        self.inferred_tokens
            .retain(|candidate, existing| *candidate == connection || *existing != normalized);
        self.inferred_tokens.insert(connection, normalized);
        true
    }

    /// 用 Raw Input 已归因的设备 token 绑定连接。
    fn bind_raw_token(&mut self, connection: u16, token: &str, expected: &[[u8; 6]]) -> bool {
        self.bind_inferred_token(connection, token, expected)
    }

    /// 用无缓存 GATT 探测的地址绑定连接（仅当其还没有任何 token 证据时）。
    fn bind_probed_address(&mut self, connection: u16, address: u64, expected: &[[u8; 6]]) -> bool {
        if self.token_for(connection).is_some() {
            return false;
        }
        let bytes = address_bytes_from_u64(address);
        if !expected.contains(&bytes) {
            return false;
        }
        let token = crate::remote_target::address_token(address);
        self.bind_inferred_token(connection, &token, expected)
    }

    fn is_bound(&self, connection: u16) -> bool {
        self.states
            .get(&connection)
            .is_some_and(|state| state.bound_handle() == Some(connection))
    }

    fn any_bound(&self) -> bool {
        self.states
            .values()
            .any(|state| state.bound_handle().is_some())
    }

    fn bound_connection_count(&self) -> usize {
        self.states
            .iter()
            .filter(|(connection, state)| state.bound_handle() == Some(**connection))
            .count()
    }

    fn is_dispatch_ready(&self) -> bool {
        self.states.values().any(|state| state.is_dispatch_ready())
    }

    /// 多支小米同时在线时，每个预期地址都必须已绑定到带精确 token 的连接。
    /// 任一连接尚未归属就不得触发 D2 改绑（改绑后 Raw Input 静默，该连接既不能
    /// 靠 Raw 归因，也不能落全局通道）。
    fn all_expected_connections_attributed(&self, expected: &[[u8; 6]]) -> bool {
        expected.iter().all(|address| {
            let token = address_token_for(address);
            self.states.iter().any(|(connection, state)| {
                state.bound_handle() == Some(*connection)
                    && self.token_for(*connection).as_deref() == Some(token.as_str())
            })
        })
    }

    fn unattributed_bound_connections(&self) -> Vec<u16> {
        self.states
            .iter()
            .filter_map(|(connection, state)| {
                (state.bound_handle() == Some(*connection) && self.token_for(*connection).is_none())
                    .then_some(*connection)
            })
            .collect()
    }

    fn unassigned_expected_addresses(&self, expected: &[[u8; 6]]) -> Vec<[u8; 6]> {
        let mut assigned: BTreeSet<String> = self
            .addresses
            .values()
            .map(|address| address_token_for(address))
            .collect();
        assigned.extend(self.inferred_tokens.values().cloned());
        expected
            .iter()
            .copied()
            .filter(|address| !assigned.contains(&address_token_for(address)))
            .collect()
    }

    /// 仅当「恰好一个未归属连接 + 恰好一个未分配预期地址」时配对：
    /// 新增第二支小米时旧连接已由单地址推断归属，新连接/新地址唯一，可无歧义绑定。
    fn pair_unique_unassigned(&mut self, expected: &[[u8; 6]]) -> Vec<(u16, String)> {
        let unbound = self.unattributed_bound_connections();
        let unassigned = self.unassigned_expected_addresses(expected);
        if unbound.len() != 1 || unassigned.len() != 1 {
            return Vec::new();
        }
        let connection = unbound[0];
        let token = address_token_for(&unassigned[0]);
        self.inferred_tokens.insert(connection, token.clone());
        vec![(connection, token)]
    }

    fn epoch(&self) -> u64 {
        self.states.values().map(|state| state.epoch()).sum()
    }

    /// 发现响应：已知非目标的连接忽略（防误绑）；命中目标的连接各自绑定。
    fn observe_discovery(&mut self, connection: u16, expected: &[[u8; 6]], fresh: bool) {
        self.observe_discovery_with_inference(connection, expected, fresh, true);
    }

    /// `allow_inference=false` 用于同时存在其他型号（Chromecast）遥控器的场景：
    /// Chromecast 与 RC003 共享 ATVV 服务 UUID，也会发出 mentions_rc003 的发现帧；
    /// 未取得地址前盲推唯一 RC003 地址会把 Chromecast 连接误绑成小米遥控器，
    /// 真实小米连接反而拿不到 token（2.0.31 三键/语音/Home 失效根因）。
    fn observe_discovery_with_inference(
        &mut self,
        connection: u16,
        expected: &[[u8; 6]],
        fresh: bool,
        allow_inference: bool,
    ) {
        let target = match self.addresses.get(&connection).copied() {
            Some(address) if !expected.is_empty() && !expected.contains(&address) => return,
            Some(address) => (!expected.is_empty()).then_some(address),
            None => {
                if allow_inference
                    && expected.len() == 1
                    && !self.token_assigned_to_other(connection, &expected[0])
                {
                    self.inferred_tokens
                        .insert(connection, address_token_for(&expected[0]));
                    Some(expected[0])
                } else {
                    None
                }
            }
        };
        let state = self.states.entry(connection).or_default();
        state.observe_discovery_expected(connection, target, fresh && target.is_some());
    }

    /// 连接已被证实是 Chromecast：移除它此前可能占用的 RC003 绑定/token，
    /// 释放小米地址给真正的小米连接。返回需要释放的边沿与 token。
    fn forget_cast_connection(
        &mut self,
        connection: u16,
    ) -> Option<(Vec<KeyEdge>, Option<String>)> {
        let inferred_token = self.inferred_tokens.remove(&connection);
        let address_token = self
            .addresses
            .remove(&connection)
            .map(|address| address_token_for(&address));
        let token = inferred_token.or(address_token);
        let state = self.states.remove(&connection);
        let was_bound = state
            .as_ref()
            .is_some_and(|state| state.bound_handle() == Some(connection));
        if !was_bound && token.is_none() {
            return None;
        }
        let edges = state.map(|mut state| state.release()).unwrap_or_default();
        Some((edges, token))
    }

    /// LE 连接完成：登记地址；地址在预期集合里才建立权威绑定。
    fn observe_connection_complete(
        &mut self,
        connection: u16,
        address: &[u8; 6],
        expected: &[[u8; 6]],
    ) {
        self.addresses.insert(connection, *address);
        self.inferred_tokens.remove(&connection);
        let token = address_token_for(address);
        self.inferred_tokens
            .retain(|candidate, existing| *candidate == connection || *existing != token);
        if expected.iter().any(|candidate| candidate == address) {
            self.states
                .entry(connection)
                .or_default()
                .observe_connection_complete(connection, address, address);
        }
    }

    fn observe_notification(
        &mut self,
        connection: u16,
        truncated: bool,
        usages: &[u16],
    ) -> Option<Vec<KeyEdge>> {
        self.states
            .get_mut(&connection)?
            .observe_notification(connection, truncated, usages)
    }

    /// 单连接断开：只移除该连接的绑定；返回它的释放边沿与该连接设备 token。
    fn forget_connection(&mut self, connection: u16) -> Option<(Vec<KeyEdge>, Option<String>)> {
        let token = self.token_for(connection);
        self.addresses.remove(&connection);
        self.inferred_tokens.remove(&connection);
        let mut state = self.states.remove(&connection)?;
        if state.bound_handle() != Some(connection) {
            return None;
        }
        Some((state.release(), token))
    }

    /// 预期地址与已知连接对齐（切换设备/地址晚发布）：按地址绑定/改绑对应连接。
    fn reconcile(&mut self, expected: &[[u8; 6]]) -> Vec<(Option<String>, Vec<KeyEdge>)> {
        if expected.is_empty() {
            return Vec::new();
        }
        let mut groups = Vec::new();
        let connections: Vec<(u16, [u8; 6])> = self
            .addresses
            .iter()
            .map(|(connection, address)| (*connection, *address))
            .collect();
        for (connection, address) in connections {
            if !expected.contains(&address) {
                continue;
            }
            let token = self.token_for(connection);
            let state = self.states.entry(connection).or_default();
            let edges = state.reconcile(Some(address));
            if !edges.is_empty() {
                groups.push((token, edges));
            }
        }
        groups
    }
}

/// Chromecast 连接句柄 → 设备 token：优先用 ConnectionComplete 记录的地址；
/// 连接早于 ETW 会话建立（启动恢复时常见，收不到 ConnectionComplete）时，
/// 回落到已在线/当前活动的 Chromecast 地址，避免退回无设备通道而误用
/// 旧的小米全局映射。
fn cast_fallback_token_from(
    active_target: Option<u64>,
    model_for: impl Fn(u64) -> Option<crate::RemoteModel>,
    live: &[(u64, crate::RemoteModel)],
) -> Option<String> {
    if let Some(address) = active_target {
        if model_for(address) == Some(crate::RemoteModel::Chromecast) {
            return Some(crate::remote_target::address_token(address));
        }
    }
    live.iter()
        .find(|(_, model)| *model == crate::RemoteModel::Chromecast)
        .map(|(address, _)| crate::remote_target::address_token(*address))
}

fn cast_fallback_device_token() -> Option<String> {
    let live = crate::ble::live_remote_sessions();
    cast_fallback_token_from(
        crate::remote_target::get(),
        crate::ble::remote_model_for_address,
        &live,
    )
}

fn cast_device_for_connection(
    cast_connections: &BTreeMap<u16, [u8; 6]>,
    connection: u16,
) -> Option<String> {
    cast_connections
        .get(&connection)
        .map(|address| {
            crate::remote_target::address_token(crate::bthport_etw::address_u64(address))
        })
        .or_else(cast_fallback_device_token)
}

fn connection_is_cast(cast_connections: &BTreeMap<u16, [u8; 6]>, connection: u16) -> bool {
    cast_connections
        .get(&connection)
        .map(|address| {
            crate::ble::remote_model_for_address(crate::bthport_etw::address_u64(address))
                == Some(crate::RemoteModel::Chromecast)
        })
        .unwrap_or(false)
}

/// 连接地址已确认属于非 RC003 的已知遥控器（Chromecast / RC001）。它们与
/// RC003 共享 ATVV 服务 UUID 或同属小米 ATVV，也会触发 `mentions_rc003`
/// 的发现帧；Discovery 分支必须先按地址排除，避免给这些连接建出无 token
/// 的 RC003 绑定状态（RC001 没有 CastDiscovery 兜底清理，状态会一直残留）。
fn connection_is_known_non_rc003(connections: &BTreeMap<u16, [u8; 6]>, connection: u16) -> bool {
    connections
        .get(&connection)
        .map(|address| {
            !rc003_etw_address_eligible(crate::ble::remote_model_for_address(
                crate::bthport_etw::address_u64(address),
            ))
        })
        .unwrap_or(false)
}

fn send_cast_edges(
    edges: &[ButtonEdge],
    engine: &mpsc::Sender<EngineMessage>,
    device: Option<&str>,
) {
    let Some(device) = device else {
        if !edges.is_empty() {
            crate::ble::gatt_note(format!(
                "cast_keys action=skip reason=no_device_token edges={}",
                edges.len()
            ));
        }
        return;
    };
    let at = Instant::now();
    for edge in edges {
        crate::ble::gatt_note(format!(
            "cast_key edge button={:?} down={}",
            edge.button, edge.is_pressed
        ));
        // 多遥控器（2026-12-24）：Chromecast 操作也切换当前活动设备。
        if edge.is_pressed {
            crate::remote_target::activate_matching(device);
        }
        let _ = engine.send(EngineMessage::SourceEdgeFrom {
            source: InputSource::Etw,
            device: device.to_owned(),
            edge: *edge,
            at,
        });
    }
}

/// 多遥控器：每个 Chromecast 连接独立维护按键解码状态、设备 token 与 ATVV
/// 控制属性句柄。曾经单份的 tracker/bound 会导致同时连两支 Chromecast 时
/// 只处理一支、另一支（甚至两支都）无响应。
#[derive(Default)]
struct CastConnection {
    tracker: CastKeyTracker,
    token: Option<String>,
    atvv_control: Option<u16>,
    /// 已确认承载普通键报告的属性句柄（FW 26.0 的 1 字节短报告与 ATVV `[0x08]`
    /// 同形，按句柄角色区分：确认后该句柄上的 `[0x08]` 才按静音键处理）。
    key_report_handle: Option<u16>,
}

/// 单条 Chromecast 小尺寸通知的句柄归属判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CastNotificationClass {
    /// 已确认的 ATVV CONTROL 句柄：跳过。
    SkipAtvvControl,
    /// 未知句柄上的 `[0x08]`：既可能是 ATVV 的 MicrophoneOpenRequested，
    /// 也可能是 A3 FW 26.0 的 1 字节静音键。不凭负载猜测，丢弃且不标角色。
    SkipAmbiguous,
    /// 确认是 ATVV CONTROL 句柄：调用方记录句柄并跳过。
    AtvvControl,
    /// 按按键报告继续解码。
    KeyReport,
}

fn classify_cast_notification(
    truncated: bool,
    atvv_control: Option<u16>,
    key_report_handle: Option<u16>,
    attribute: u16,
    payload: &[u8],
) -> CastNotificationClass {
    if atvv_control == Some(attribute) {
        return CastNotificationClass::SkipAtvvControl;
    }
    if key_report_handle == Some(attribute) || truncated {
        return CastNotificationClass::KeyReport;
    }
    if crate::chromecast::is_atvv_control_payload(payload) {
        if crate::chromecast::is_ambiguous_atvv_key_payload(payload) {
            return CastNotificationClass::SkipAmbiguous;
        }
        return CastNotificationClass::AtvvControl;
    }
    CastNotificationClass::KeyReport
}

/// 释放单个 Chromecast 连接的按键来源：补抬起边沿，再让引擎清掉该设备的
/// Etw 来源桶。返回被释放的设备 token（供断连门控清理）。
fn release_cast_connection(
    states: &mut BTreeMap<u16, CastConnection>,
    connection: u16,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
) -> Option<String> {
    let mut state = states.remove(&connection)?;
    let device = state.token.take();
    let edges = state.tracker.release_all();
    state.tracker.reset();
    send_cast_edges(&edges, engine, device.as_deref());
    match device.as_deref() {
        Some(device) => {
            let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                source: InputSource::Etw,
                device: device.to_owned(),
            });
        }
        None => {
            let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
        }
    }
    crate::ble::gatt_note(format!(
        "cast_keys action=release conn={connection} reason={reason}"
    ));
    device
}

fn cast_report_shape_prefers_a3(len: usize) -> bool {
    matches!(len, 1 | 2 | 3 | 4 | 5)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CastTokenCandidate {
    token: String,
    hardware: Option<String>,
    live: bool,
}

/// 未知 ETW 连接的 token 解析（纯函数）：先看 Raw Input 精确 token，再按报告
/// 负载形态（8 字节旧款 A0 / 1–5 字节新款 A3 HOGP）与 DIS 硬件型号匹配未分配
/// 的 Chromecast 候选；证据不足返回 None，等待更多证据，绝不把连接猜给另一支。
fn resolve_cast_token_from(
    candidates: &[CastTokenCandidate],
    assigned: &BTreeSet<String>,
    payload_hint: Option<usize>,
    raw_token: Option<&str>,
) -> Option<String> {
    if let Some(token) = raw_token {
        if candidates
            .iter()
            .any(|candidate| candidate.live && candidate.token == token)
        {
            return Some(token.to_owned());
        }
    }
    let available: Vec<&CastTokenCandidate> = candidates
        .iter()
        .filter(|candidate| !assigned.contains(&candidate.token))
        .collect();
    if available.is_empty() {
        return None;
    }
    if let Some(len) = payload_hint {
        let prefer_a3 = cast_report_shape_prefers_a3(len);
        let mut confident: Vec<&CastTokenCandidate> = Vec::new();
        let mut unknown: Vec<&CastTokenCandidate> = Vec::new();
        for candidate in &available {
            match candidate.hardware.as_deref() {
                Some(hardware) => {
                    if hardware.contains("A3") == prefer_a3 {
                        confident.push(candidate);
                    }
                }
                None => unknown.push(candidate),
            }
        }
        // 已记住但暂未连上 GATT、尚未读到硬件型号的候选可能是任一固件代际：
        // 它在场时不能把负载形态“唯一匹配”当成确定归属（2027-01-01 真机：
        // 新款 A3 离线时，旧款 A3 被误当唯一 A3 候选）。已知型号不匹配的
        // 候选可被报告形态排除，只剩一个“可信/未知”候选时才绑定。
        let plausible = confident.len() + unknown.len();
        if plausible == 1 {
            let chosen = if confident.len() == 1 {
                confident[0]
            } else {
                unknown[0]
            };
            return Some(chosen.token.clone());
        }
    }
    if available.len() == 1 {
        return Some(available[0].token.clone());
    }
    None
}

/// 未知 ETW 连接的精确 token 解析：候选覆盖**已记住 + 在线**的全部 Chromecast
/// （含 GATT 暂时未连接的休眠设备），避免漏掉休眠遥控器而错绑到另一支。
fn resolve_cast_token(
    cast_states: &BTreeMap<u16, CastConnection>,
    connection: u16,
    payload_hint: Option<usize>,
    raw_token: Option<&str>,
) -> Option<String> {
    let assigned: BTreeSet<String> = cast_states
        .iter()
        .filter(|(candidate, _)| **candidate != connection)
        .filter_map(|(_, state)| state.token.clone())
        .collect();
    let live_tokens: BTreeSet<String> = crate::ble::live_remote_sessions()
        .into_iter()
        .filter(|(_, model)| *model == crate::RemoteModel::Chromecast)
        .map(|(address, _)| crate::remote_target::address_token(address))
        .collect();
    let candidates: Vec<CastTokenCandidate> = crate::ble::remembered_cast_addresses()
        .into_iter()
        .map(|address| {
            let token = crate::remote_target::address_token(address);
            CastTokenCandidate {
                live: live_tokens.contains(&token),
                hardware: crate::ble::remote_hardware_model(address)
                    .map(|model| model.to_ascii_uppercase()),
                token,
            }
        })
        .collect();
    resolve_cast_token_from(&candidates, &assigned, payload_hint, raw_token)
}

fn cast_token_is_online(token: &str) -> bool {
    crate::ble::live_remote_sessions()
        .into_iter()
        .any(|(address, model)| {
            model == crate::RemoteModel::Chromecast
                && crate::remote_target::address_token(address) == token
        })
}

fn cast_token_claimed_by_other(
    cast_states: &BTreeMap<u16, CastConnection>,
    connection: u16,
    token: &str,
) -> bool {
    cast_states
        .iter()
        .any(|(other, state)| *other != connection && state.token.as_deref() == Some(token))
}

fn cast_address_token_in_use_by_other(
    cast_connections: &BTreeMap<u16, [u8; 6]>,
    connection: u16,
    token: &str,
) -> bool {
    cast_connections.iter().any(|(other, address)| {
        *other != connection
            && crate::remote_target::address_token(crate::bthport_etw::address_u64(address))
                == token
    })
}

/// 把 `connection` 绑定到 `token`，并解除其它仍占用同一 token 的连接
/// （重复 token 会让两支遥控器共用同一套按键映射）。返回被解除的连接。
fn claim_cast_token(
    cast_states: &mut BTreeMap<u16, CastConnection>,
    connection: u16,
    token: &str,
) -> Vec<u16> {
    let displaced: Vec<u16> = cast_states
        .iter()
        .filter(|(other, state)| **other != connection && state.token.as_deref() == Some(token))
        .map(|(other, _)| *other)
        .collect();
    for other in &displaced {
        if let Some(state) = cast_states.get_mut(other) {
            state.token = None;
        }
    }
    cast_states.entry(connection).or_default().token = Some(token.to_owned());
    displaced
}

fn release_displaced_cast_tokens(
    displaced: &[u16],
    connection: u16,
    token: &str,
    engine: &mpsc::Sender<EngineMessage>,
) {
    for other in displaced {
        crate::ble::gatt_note(format!(
            "cast_keys action=unbind conn={other} reason=duplicate_token replaced_by={connection}"
        ));
        let _ = engine.send(EngineMessage::ReleaseSourceFrom {
            source: InputSource::Etw,
            device: token.to_owned(),
        });
    }
}

const FRAME_QUEUE: usize = 4096;
const TICK: Duration = Duration::from_millis(200);
const STATS_EVERY: Duration = Duration::from_secs(1);
const TRUSTED_RUNS_TO_RECOVER: u32 = 2;
/// 统计心跳超时：采集器每秒上报 Trusted/Loss；超过该时长没有心跳说明中继
/// 断开或采集停滞，不能停留在旧的 trusted 状态（否则 D2 会保持改绑而断键）。
const TRUSTED_FRESHNESS: Duration = Duration::from_secs(3);

/// §5.10 三键 owner。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThreeKeyOwner {
    Legacy,
    Etw,
    #[default]
    Disabled,
}

impl ThreeKeyOwner {
    fn label(self) -> &'static str {
        match self {
            Self::Legacy => "legacy",
            Self::Etw => "etw",
            Self::Disabled => "disabled",
        }
    }
}

/// owner 选举（纯函数，单测覆盖）。
///
/// - 意图关闭 → disabled（legacy 与 ETW 都停）；
/// - 意图开启：ETW 就绪（已绑定、可信、订阅可用）→ etw；否则 legacy 继续
///   （旧路径仍可用是计划 §5.10 的默认回退，不把三键禁用）。
pub fn elect_owner(intent_on: bool, etw_enabled: bool, etw_ready: bool) -> ThreeKeyOwner {
    if !intent_on {
        return ThreeKeyOwner::Disabled;
    }
    if etw_enabled && etw_ready {
        return ThreeKeyOwner::Etw;
    }
    ThreeKeyOwner::Legacy
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerTransition {
    pub from: ThreeKeyOwner,
    pub to: ThreeKeyOwner,
    pub epoch: u64,
    pub reason: &'static str,
}

#[derive(Debug, Default)]
pub struct OwnerTracker {
    current: ThreeKeyOwner,
}

impl OwnerTracker {
    pub fn current(&self) -> ThreeKeyOwner {
        self.current
    }

    /// 更新 owner；仅在变化时返回一次转移（epoch 由 ETW 绑定 epoch 提供）。
    pub fn update(
        &mut self,
        intent_on: bool,
        etw_enabled: bool,
        etw_ready: bool,
        epoch: u64,
    ) -> Option<OwnerTransition> {
        let next = elect_owner(intent_on, etw_enabled, etw_ready);
        if next == self.current {
            return None;
        }
        let reason = if !intent_on {
            "intent_off"
        } else if next == ThreeKeyOwner::Etw {
            "etw_ready"
        } else {
            "legacy_fallback"
        };
        let transition = OwnerTransition {
            from: self.current,
            to: next,
            epoch,
            reason,
        };
        self.current = next;
        Some(transition)
    }
}

/// 统计心跳是否仍然新鲜（采集器约 1s 一次 Trusted/Loss）。
fn trusted_stats_fresh(last_trusted_at: Option<Instant>, now: Instant) -> bool {
    last_trusted_at.is_some_and(|at| now.saturating_duration_since(at) <= TRUSTED_FRESHNESS)
}

/// D2 改绑只在 ETW 真正接管派发（owner=etw）且敏感日志配置已生效时保持：
/// - ETW 不可信/未绑定时改绑态下没有任何普通键输入来源，必须先恢复原生键盘（fail-open）；
/// - 首次安装未重启时 BthPort 报告仍被脱敏，此时改绑会压掉原生键且 ETW 拿不到完整值
///   （死键），必须等配置真正生效（已重启，或本次运行收到完整报告）后再允许改绑。
fn d2_rebind_allowed(owner: ThreeKeyOwner, etw_sensitive_ready: bool) -> bool {
    owner == ThreeKeyOwner::Etw && etw_sensitive_ready
}

/// 把 D2 改绑保持许可发布给意图管道；状态变化时记一条日志，返回是否变化。
fn publish_d2_rebind_allowed(
    flag: &AtomicBool,
    owner: ThreeKeyOwner,
    etw_sensitive_ready: bool,
) -> bool {
    let allowed = d2_rebind_allowed(owner, etw_sensitive_ready);
    let changed = flag.swap(allowed, Ordering::Relaxed) != allowed;
    if changed {
        crate::ble::gatt_note(format!(
            "d2_intent hold={} owner={}",
            if allowed { "on" } else { "off" },
            owner.label()
        ));
    }
    changed
}

/// 管线线程退出（含异常展开）时兜底撤回 D2 改绑许可，避免改绑态下没有
/// ETW 派发而断键。正常退出已由 `run_pipeline` 末尾发布为 false。
struct D2RebindReset(Arc<AtomicBool>);

impl Drop for D2RebindReset {
    fn drop(&mut self) {
        if self.0.swap(false, Ordering::Relaxed) {
            crate::ble::gatt_note(
                "d2_intent hold=off owner=disabled reason=pipeline_exit".to_owned(),
            );
        }
    }
}

/// 管线依赖快照（Phase 3：环境门禁与生产门控共用同一套线程与通道）。
#[derive(Clone)]
pub struct PipelineDeps {
    pub intent: Arc<AtomicBool>,
    pub engine: mpsc::Sender<EngineMessage>,
    pub ble_state: Arc<Mutex<crate::ConnectionSnapshot>>,
    /// 当前是否已绑定（管线每拍回写；attach 补偿据此跳过已绑定的会话）。
    pub bound: Arc<AtomicBool>,
    /// Raw Input 监听器快照：普通键 ETW 原型的安全门依据（键盘改绑后
    /// Raw Input 键盘路径缺席；正常模式下不派发普通键）。
    pub raw_input_snapshot: Arc<Mutex<RawInputSnapshot>>,
    /// 中继附着回调：绑定窗口补偿（开机时 Discovery 可能早于采集器附着）。
    pub on_attach: Option<crate::bthport_etw_relay::AttachNotify>,
    /// 本次运行内是否已收到完整（未截断）的 0x0064 键盘报告——敏感日志
    /// 配置已实际生效的直接证据，设置层据此消除安装器“待重启”误报；
    /// D2 改绑门控也以它作为初始判定与放行依据（未生效前不改绑，避免死键）。
    pub key_report_seen: Arc<AtomicBool>,
    /// D2 改绑保持许可（管线每拍回写）：只有 owner=etw 时才允许意图管道向
    /// 采集器上报遥控器地址保持改绑，否则退化为空目标让采集器恢复键盘。
    pub d2_rebind_allowed: Arc<AtomicBool>,
    /// Chromecast ETW 按键活动唤醒：`Some(address)` 表示连接有地址证据，
    /// `None` 表示连接句柄无地址（HOGP 常驻链路重启后收不到 ConnectionComplete），
    /// 由 BLE 侧唤醒所有暂时离线的 Chromecast 链路（A3 FW 26.0 无 Raw Input wake）。
    pub on_cast_activity: Option<Arc<dyn Fn(Option<u64>) + Send + Sync>>,
}

/// Phase 3：生产门控输入——意图 / 授权 / 注册表就绪三者独立记录，
/// 全部成立才启动生产采集。
#[derive(Debug, Clone, Copy)]
pub struct EtwProductionInputs {
    pub enabled: bool,
    pub authorized: bool,
    pub registry_configured: bool,
}

impl EtwProductionInputs {
    /// 门控关闭原因（None = 放行）。
    pub fn gate_reason(&self) -> Option<&'static str> {
        if !self.enabled {
            Some("not_requested")
        } else if !self.authorized {
            Some("authorization_required")
        } else if !self.registry_configured {
            Some("registry_not_configured")
        } else {
            None
        }
    }
}

/// 按环境门禁启动管线；未开启/无权限时静默返回 `false`（行为与现状一致）。
pub(crate) fn spawn_from_env(deps: &PipelineDeps) -> bool {
    let mode = std::env::var(ENV_GATE).ok();
    let mode = mode.as_deref();
    if mode != Some("1") && mode != Some("service") {
        return false;
    }
    let (events, receiver) = mpsc::channel::<PipelineEvent>();
    let keep_alive = if mode == Some("1") {
        match start_in_process_source(events) {
            Some(session) => Some(session),
            None => return false,
        }
    } else {
        if !crate::bthport_etw_relay::spawn(
            Arc::clone(&deps.intent),
            events,
            deps.on_attach.clone(),
        ) {
            return false;
        }
        None
    };
    let spawned = spawn_pipeline_thread(deps.clone(), receiver, keep_alive).is_ok();
    if spawned {
        crate::ble::gatt_note(format!(
            "three_key_etw result=started mode={} gate=env",
            if mode == Some("1") {
                "in_process"
            } else {
                "service"
            }
        ));
    }
    spawned
}

/// Phase 3 生产启动：环境门禁未启用时，按「意图 + 授权 + 注册表就绪」决定是否
/// 启动服务中继采集。任一缺失只记一行原因（界面后续读取同一组字段）。
pub fn spawn_production(deps: &PipelineDeps, inputs: EtwProductionInputs) -> bool {
    if matches!(
        std::env::var(ENV_GATE).ok().as_deref(),
        Some("1") | Some("service")
    ) {
        crate::ble::gatt_note(
            "three_key_etw result=skipped reason=env_gate_active mode=production".to_owned(),
        );
        return false;
    }
    if let Some(reason) = inputs.gate_reason() {
        crate::ble::gatt_note(format!(
            "three_key_etw result=disabled reason={reason} gate=production enabled={} authorized={} registry_configured={}",
            inputs.enabled, inputs.authorized, inputs.registry_configured
        ));
        return false;
    }
    let (events, receiver) = mpsc::channel::<PipelineEvent>();
    if !crate::bthport_etw_relay::spawn(Arc::clone(&deps.intent), events, deps.on_attach.clone()) {
        return false;
    }
    let spawned = spawn_pipeline_thread(deps.clone(), receiver, None).is_ok();
    if spawned {
        crate::ble::gatt_note(
            "three_key_etw result=started mode=service gate=production".to_owned(),
        );
    }
    spawned
}

fn spawn_pipeline_thread(
    deps: PipelineDeps,
    receiver: mpsc::Receiver<PipelineEvent>,
    keep_alive: Option<Arc<EtwSession>>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("rc003-etw-pipeline".to_owned())
        .spawn(move || {
            let _d2_rebind_reset = D2RebindReset(Arc::clone(&deps.d2_rebind_allowed));
            // 初始「敏感日志已生效」判定：安装标记已过时（真重启过/配置早已生效），
            // 或共享标志已有完整报告证据；标记仍待重启时先保持原生键盘，等本次管线
            // 收到完整（未截断）报告再放开 D2，避免首次安装未重启时出现死键。
            let etw_sensitive_ready = !crate::bthport_etw::etw_reboot_pending_with_evidence(false)
                || deps.key_report_seen.load(Ordering::Relaxed);
            run_pipeline(
                receiver,
                deps.intent,
                deps.engine,
                deps.ble_state,
                deps.bound,
                deps.raw_input_snapshot,
                deps.key_report_seen,
                etw_sensitive_ready,
                deps.d2_rebind_allowed,
                deps.on_cast_activity,
                keep_alive,
            );
        })
        .map(|_| ())
}

/// 进程内承载：ETW 会话 + 帧适配线程 + 统计适配线程，全部汇入统一事件通道。
fn start_in_process_source(events: Sender<PipelineEvent>) -> Option<Arc<EtwSession>> {
    let (sender, receiver) = mpsc::sync_channel::<EtwFrame>(FRAME_QUEUE);
    let overflowed = Arc::new(AtomicBool::new(false));
    let sink_overflow = Arc::clone(&overflowed);
    let session = match EtwSession::start(Arc::new(move |frame, _event_time: i64| {
        match sender.try_send(frame) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                sink_overflow.store(true, Ordering::Relaxed);
            }
        }
    })) {
        Ok(session) => Arc::new(session),
        Err(error) => {
            crate::ble::gatt_note(format!(
                "three_key_etw result=err reason=start_failed detail={error:?}"
            ));
            return None;
        }
    };

    // 帧适配：队列溢出 = 事件丢失（fail-closed）。
    let frame_events = events.clone();
    let _ = std::thread::Builder::new()
        .name("bthport-etw-frames".to_owned())
        .spawn(move || loop {
            match receiver.recv_timeout(TICK) {
                Ok(frame) => {
                    let event = match frame {
                        EtwFrame::Disconnected { connection, reason } => {
                            PipelineEvent::Disconnected { connection, reason }
                        }
                        other => PipelineEvent::Frame(other),
                    };
                    if frame_events.send(event).is_err() {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if overflowed.swap(false, Ordering::Relaxed)
                && frame_events
                    .send(PipelineEvent::Loss(LossReason::Overflow))
                    .is_err()
            {
                return;
            }
        });

    // 统计适配：Trusted / Loss（无基线不发信号）。
    let stats_session = Arc::clone(&session);
    let stats_events = events;
    let _ = std::thread::Builder::new()
        .name("bthport-etw-stats".to_owned())
        .spawn(move || {
            let mut detector = LossDetector::default();
            loop {
                std::thread::sleep(STATS_EVERY);
                let event = match detector.observe(stats_session.stats()) {
                    LossVerdict::Trusted => Some(PipelineEvent::Trusted),
                    LossVerdict::Untrusted(reason) => Some(PipelineEvent::Loss(reason)),
                    LossVerdict::NoBaseline => None,
                };
                if let Some(event) = event {
                    if stats_events.send(event).is_err() {
                        return;
                    }
                }
            }
        });
    Some(session)
}

/// 门禁诊断探针开关（Phase 3 降级）：`trusted` 每拍、`first_*`、时间戳等
/// 高频行只在两条路径输出——环境门禁（`SAYALL_RC003_ETW` 在场，保持现状）
/// 或显式诊断（`SAYALL_RC003_ETW_DIAG=1`，供生产排查）。生产常态安静。
fn probe_enabled() -> bool {
    matches!(
        std::env::var(ENV_GATE).ok().as_deref(),
        Some("1") | Some("service")
    ) || std::env::var("SAYALL_RC003_ETW_DIAG").is_ok_and(|value| value == "1")
}

fn run_pipeline(
    receiver: mpsc::Receiver<PipelineEvent>,
    intent: Arc<AtomicBool>,
    engine: mpsc::Sender<EngineMessage>,
    _ble_state: Arc<Mutex<crate::ConnectionSnapshot>>,
    bound: Arc<AtomicBool>,
    raw_input_snapshot: Arc<Mutex<RawInputSnapshot>>,
    key_report_seen: Arc<AtomicBool>,
    mut etw_sensitive_ready: bool,
    d2_rebind_allowed: Arc<AtomicBool>,
    on_cast_activity: Option<Arc<dyn Fn(Option<u64>) + Send + Sync>>,
    _keep_alive: Option<Arc<EtwSession>>,
) {
    let ordinary_requested = etw_ordinary_requested();
    if ordinary_requested {
        crate::ble::gatt_note(format!(
            "etw_ordinary requested=1 gate=raw_keyboard_report_liveness window_ms={}",
            RAW_KEYBOARD_LIVENESS.as_millis()
        ));
    }
    if !etw_sensitive_ready {
        crate::ble::gatt_note(
            "d2_intent notice=awaiting_sensitive_report reason=reboot_pending".to_owned(),
        );
    }
    let mut owner = OwnerTracker::default();
    let mut binding = BindingSet::default();
    let mut ordinary_gate = OrdinaryGate::default();
    let mut trusted_runs: u32 = 0;
    let mut last_trusted_at: Option<Instant> = None;
    let mut etw_ready = false;
    let mut truncated_logged = false;
    let mut address_notice_logged = false;
    let probe = probe_enabled();
    let mut seen = (false, false); // discovery, key（门禁诊断）
                                   // Chromecast 普通键（ETW 厂商通知）状态：按连接句柄隔离；多支 Chromecast
                                   // 可同时在线并各自派发。与 RC003 绑定互斥按连接型号判定。
    let mut cast_states: BTreeMap<u16, CastConnection> = BTreeMap::new();
    let mut cast_discoveries: BTreeSet<u16> = BTreeSet::new();
    // 连接句柄 → 对端地址（所有连接；用于判定该连接是否 Chromecast）。
    let mut cast_connections: BTreeMap<u16, [u8; 6]> = BTreeMap::new();
    let notify_cast_activity = |connection: u16,
                                cast_connections: &BTreeMap<u16, [u8; 6]>,
                                resolved_token: Option<&str>| {
        // 已归属在线遥控器的按键不需要唤醒任何链路；未归属或归属到离线设备
        // 才说明可能是休眠的那支在按键，避免按旧款时反复叫醒休眠的新款。
        if let Some(token) = resolved_token {
            if cast_token_is_online(token) {
                return;
            }
        }
        if let Some(callback) = on_cast_activity.as_ref() {
            let address = cast_connections
                .get(&connection)
                .map(crate::bthport_etw::address_u64)
                .or_else(|| resolved_token.and_then(|token| u64::from_str_radix(token, 16).ok()));
            callback(address);
        }
    };
    let mut cast_unsupported_logged: u64 = 0;
    let mut cast_unknown_logged: u64 = 0;
    let mut cast_truncated_logged = false;
    let mut last_discovery_at: Option<Instant> = None;
    let mut last_attribution_probe_at: Option<Instant> = None;

    loop {
        match receiver.recv_timeout(TICK) {
            Ok(PipelineEvent::Frame(EtwFrame::Discovery {
                connection,
                mentions_rc003,
            })) => {
                if cast_states.contains_key(&connection)
                    || cast_discoveries.contains(&connection)
                    || connection_is_known_non_rc003(&cast_connections, connection)
                {
                    // 同一连接上的 ATVV/AB5E 发现：Chromecast / RC001 不进入 RC003 绑定。
                    continue;
                }
                if probe && !seen.0 {
                    seen.0 = true;
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=first_discovery conn={connection} mentions_rc003={mentions_rc003}"
                    ));
                }
                if mentions_rc003 {
                    last_discovery_at = Some(Instant::now());
                    let expected = current_expected_addresses();
                    if binding.token_for(connection).is_none() {
                        if let Some(address) = crate::ble::attribution_probe_address() {
                            let bytes = address_bytes_from_u64(address);
                            if expected.contains(&bytes)
                                && binding.bind_probed_address(connection, address, &expected)
                            {
                                crate::ble::clear_attribution_probe(address);
                                crate::ble::gatt_note(format!(
                                    "three_key_etw action=bind conn={connection} source=gatt_probe"
                                ));
                            }
                        }
                    }
                    let expected_fresh = !expected.is_empty()
                        && crate::remote_target::updated_recently(std::time::Duration::from_secs(
                            3,
                        ));
                    binding.observe_discovery_with_inference(
                        connection,
                        &expected,
                        expected_fresh,
                        rc003_inference_allowed(),
                    );
                    log_unique_pair_binds(pair_unique_if_allowed(&mut binding, &expected));
                    crate::ble::gatt_note(format!(
                        "three_key_etw bound conn={connection} epoch={}",
                        binding.epoch()
                    ));
                }
            }
            Ok(PipelineEvent::Frame(EtwFrame::ConnectionComplete {
                connection,
                address,
            })) => {
                cast_connections.insert(connection, address);
                let matches_target = crate::remote_target::get()
                    .map(address_bytes_from_u64)
                    .is_some_and(|expected| expected == address);
                let is_cast =
                    crate::ble::remote_model_for_address(crate::bthport_etw::address_u64(&address))
                        == Some(crate::RemoteModel::Chromecast)
                        || (matches_target
                            && crate::ble::active_remote_model()
                                == Some(crate::RemoteModel::Chromecast));
                if is_cast {
                    if drop_cast_connection_binding(
                        &mut binding,
                        connection,
                        &engine,
                        ordinary_requested,
                        "cast_address",
                    ) {
                        let expected = current_expected_addresses();
                        log_unique_pair_binds(pair_unique_if_allowed(&mut binding, &expected));
                    }
                    let token = crate::remote_target::address_token(
                        crate::bthport_etw::address_u64(&address),
                    );
                    let previous = cast_states
                        .get(&connection)
                        .and_then(|state| state.token.clone());
                    if previous.as_deref() != Some(token.as_str()) {
                        let displaced = claim_cast_token(&mut cast_states, connection, &token);
                        crate::ble::gatt_note(format!(
                            "cast_keys action=bind conn={connection} source=address"
                        ));
                        release_displaced_cast_tokens(&displaced, connection, &token, &engine);
                    }
                    continue;
                }
                // 地址动态求值：BLE 会话晚于管线就绪（生产由 remote_target 提供）。
                let expected = current_expected_addresses();
                if expected.is_empty() {
                    if !address_notice_logged {
                        address_notice_logged = true;
                        crate::ble::gatt_note(
                            "three_key_etw notice=no_expected_address reason=no_env_and_no_remote_target"
                                .to_owned(),
                        );
                    }
                } else {
                    binding.observe_connection_complete(connection, &address, &expected);
                    log_unique_pair_binds(pair_unique_if_allowed(&mut binding, &expected));
                }
            }
            Ok(PipelineEvent::Frame(EtwFrame::KeyReport {
                connection,
                truncated,
                expected_value_len,
                usages,
            })) => {
                if cast_states.contains_key(&connection)
                    || cast_discoveries.contains(&connection)
                    || connection_is_cast(&cast_connections, connection)
                {
                    continue;
                }
                // 完整报告（未截断）= 敏感日志配置已在蓝牙栈生效的证据；一次即可。
                if !truncated {
                    etw_sensitive_ready = true;
                    if !key_report_seen.swap(true, Ordering::Relaxed) {
                        crate::ble::gatt_note(
                            "three_key_etw notice=sensitive_report_observed hint=reboot_not_required"
                                .to_owned(),
                        );
                    }
                }
                if probe && !seen.1 {
                    seen.1 = true;
                    let recv_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|value| value.as_millis())
                        .unwrap_or(0);
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=first_key_report conn={connection} usages={usages:?} truncated={truncated} recv_ms={recv_ms}"
                    ));
                }
                if truncated && !truncated_logged {
                    truncated_logged = true;
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=truncated expected_len={expected_value_len} hint=EtwLogSensitiveData_requires_reboot"
                    ));
                }
                let edges = binding.observe_notification(connection, truncated, &usages);
                if let Some(edges) = edges {
                    let owner_is_etw = owner.current() == ThreeKeyOwner::Etw;
                    let mut device = binding.token_for(connection);
                    if !edges.is_empty() {
                        let expected = current_expected_addresses();
                        for edge in &edges {
                            let Some(button) = etw_button_for_usage(edge.usage, ordinary_requested)
                            else {
                                continue;
                            };
                            if let Some(known) = device.as_deref() {
                                // 已绑定设备：只消费自己的 Raw 边沿，不抢别的设备令牌。
                                let _ = crate::raw_input::consume_recent_remote_edge_for(
                                    known,
                                    button,
                                    edge.down,
                                    RAW_ETW_ATTRIBUTION_WINDOW,
                                );
                            } else if let Some(token) = crate::raw_input::take_recent_remote_edge(
                                button,
                                edge.down,
                                RAW_ETW_ATTRIBUTION_WINDOW,
                            ) {
                                if binding.bind_raw_token(connection, &token, &expected) {
                                    crate::ble::gatt_note(format!(
                                        "three_key_etw action=bind conn={connection} source=hid"
                                    ));
                                    device = Some(token.trim().to_ascii_lowercase());
                                }
                            }
                        }
                    }
                    let disconnected = device
                        .as_deref()
                        .is_some_and(|token| !device_connected_for_etw(token));
                    if disconnected {
                        if !edges.is_empty() {
                            let token = device.as_deref().unwrap_or_default().to_owned();
                            crate::ble::gatt_note(format!(
                                "three_key_etw action=skip conn={connection} reason=disconnected_device edges={}",
                                edges.len()
                            ));
                            let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                                source: InputSource::Etw,
                                device: token,
                            });
                        }
                    } else if device.is_none() && binding.bound_connection_count() > 1 {
                        if !edges.is_empty() {
                            crate::ble::gatt_note(format!(
                                "three_key_etw action=skip conn={connection} reason=no_device_token edges={}",
                                edges.len()
                            ));
                        }
                    } else {
                        send_edges(
                            &edges,
                            &engine,
                            owner_is_etw,
                            ordinary_requested,
                            &raw_input_snapshot,
                            &mut ordinary_gate,
                            device.as_deref(),
                        );
                    }
                }
            }
            Ok(PipelineEvent::Frame(EtwFrame::CastDiscovery { connection })) => {
                // Google 键服务发现本身就是 Chromecast 证据（按连接归属，
                // 与 RC003 绑定互不影响；多支 Chromecast 各自绑定）。
                if cast_discoveries.insert(connection) {
                    crate::ble::gatt_note(format!("cast_keys notice=discovery conn={connection}"));
                }
                if drop_cast_connection_binding(
                    &mut binding,
                    connection,
                    &engine,
                    ordinary_requested,
                    "cast_discovery",
                ) {
                    let expected = current_expected_addresses();
                    log_unique_pair_binds(pair_unique_if_allowed(&mut binding, &expected));
                }
                let known_address_token = cast_connections.get(&connection).map(|address| {
                    crate::remote_target::address_token(crate::bthport_etw::address_u64(address))
                });
                let previous_token = cast_states
                    .get(&connection)
                    .and_then(|state| state.token.clone());
                let duplicated = previous_token.as_deref().is_some_and(|token| {
                    cast_token_claimed_by_other(&cast_states, connection, token)
                });
                let mut handled_by_probe = false;
                if let Some(probe_address) = crate::ble::cast_attribution_probe_address() {
                    let token = crate::remote_target::address_token(probe_address);
                    if !cast_address_token_in_use_by_other(&cast_connections, connection, &token) {
                        let unchanged =
                            previous_token.as_deref() == Some(token.as_str()) && !duplicated;
                        if !unchanged {
                            let displaced = claim_cast_token(&mut cast_states, connection, &token);
                            crate::ble::gatt_note(format!(
                                "cast_keys action=bind conn={connection} source=gatt_probe"
                            ));
                            release_displaced_cast_tokens(&displaced, connection, &token, &engine);
                        }
                        crate::ble::clear_cast_attribution_probe(probe_address);
                        handled_by_probe = true;
                    }
                }
                if !handled_by_probe {
                    if let Some(token) = known_address_token {
                        if previous_token.as_deref() != Some(token.as_str()) || duplicated {
                            let displaced = claim_cast_token(&mut cast_states, connection, &token);
                            crate::ble::gatt_note(format!(
                                "cast_keys action=bind conn={connection} source=address"
                            ));
                            release_displaced_cast_tokens(&displaced, connection, &token, &engine);
                        }
                    } else if previous_token.is_none() || duplicated {
                        let resolved = resolve_cast_token(&cast_states, connection, None, None)
                            .map(|token| (token, "discovery"));
                        match resolved {
                            Some((token, source)) => {
                                let displaced =
                                    claim_cast_token(&mut cast_states, connection, &token);
                                crate::ble::gatt_note(format!(
                                    "cast_keys action=bind conn={connection} source={source}"
                                ));
                                release_displaced_cast_tokens(
                                    &displaced, connection, &token, &engine,
                                );
                            }
                            None => {
                                if duplicated {
                                    if let Some(token) = previous_token.as_deref() {
                                        if let Some(state) = cast_states.get_mut(&connection) {
                                            state.token = None;
                                        }
                                        let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                                            source: InputSource::Etw,
                                            device: token.to_owned(),
                                        });
                                        crate::ble::gatt_note(format!(
                                            "cast_keys action=unbind conn={connection} reason=duplicate_token"
                                        ));
                                    }
                                }
                                crate::ble::gatt_note(format!(
                                    "cast_keys notice=awaiting_token conn={connection} source=discovery"
                                ));
                            }
                        }
                    }
                }
                let wake_token = cast_states
                    .get(&connection)
                    .and_then(|state| state.token.clone());
                notify_cast_activity(connection, &cast_connections, wake_token.as_deref());
            }
            Ok(PipelineEvent::Frame(EtwFrame::CastNotification {
                connection,
                attribute,
                truncated,
                expected_value_len,
                payload,
            })) => {
                // ATVV CONTROL 与按键通知共享小尺寸通道：识别出 AUDIO_START
                // 的属性句柄后，该连接该句柄上的通知全部跳过（语音链路本身走 WinRT）。
                // FW 26.0 的 1 字节 `[0x08]` 与 ATVV 控制同形，未知名句柄时丢弃不猜。
                let (atvv_control, key_report_handle) = cast_states
                    .get(&connection)
                    .map(|state| (state.atvv_control, state.key_report_handle))
                    .unwrap_or((None, None));
                match classify_cast_notification(
                    truncated,
                    atvv_control,
                    key_report_handle,
                    attribute,
                    &payload,
                ) {
                    CastNotificationClass::SkipAtvvControl
                    | CastNotificationClass::SkipAmbiguous => continue,
                    CastNotificationClass::AtvvControl => {
                        cast_states.entry(connection).or_default().atvv_control = Some(attribute);
                        continue;
                    }
                    CastNotificationClass::KeyReport => {}
                }
                // 已知非 Chromecast 连接的小通知不进入 Chromecast 解码（防御；
                // 采集器已按连接型号过滤）。
                let known_non_cast = cast_connections.get(&connection).is_some_and(|address| {
                    crate::ble::remote_model_for_address(crate::bthport_etw::address_u64(address))
                        != Some(crate::RemoteModel::Chromecast)
                        && !cast_discoveries.contains(&connection)
                });
                if known_non_cast {
                    continue;
                }
                if drop_cast_connection_binding(
                    &mut binding,
                    connection,
                    &engine,
                    ordinary_requested,
                    "cast_notification",
                ) {
                    let expected = current_expected_addresses();
                    log_unique_pair_binds(pair_unique_if_allowed(&mut binding, &expected));
                }
                // 先保留连接状态；token 在解码出边沿后结合 Raw Input/负载/硬件型号解析。
                let _ = cast_states.entry(connection).or_default();
                if truncated {
                    if !cast_truncated_logged {
                        cast_truncated_logged = true;
                        crate::ble::gatt_note(format!(
                            "cast_keys notice=truncated expected_len={expected_value_len} hint=EtwLogSensitiveData_requires_reboot"
                        ));
                    }
                    continue;
                }
                // 完整通知同样证明 BthPort 敏感日志配置已在蓝牙栈生效。
                if !etw_sensitive_ready {
                    etw_sensitive_ready = true;
                    if !key_report_seen.swap(true, Ordering::Relaxed) {
                        crate::ble::gatt_note(
                            "cast_keys notice=sensitive_report_observed hint=reboot_not_required"
                                .to_owned(),
                        );
                    }
                }
                let (notification, edges) = cast_states
                    .get_mut(&connection)
                    .expect("cast state inserted above")
                    .tracker
                    .edges_for(&payload);
                // `[0x00, 0x00]` 同时是旧款 2 字节松开与 ATVV 关闭确认，不凭它标按键句柄；
                // 其它可解码的按下/松开（含 FW 26.0 的 1 字节短包）确认该句柄为按键通道。
                let marks_key_handle = matches!(
                    notification,
                    CastKeyNotification::Press(_) | CastKeyNotification::Release
                ) && !matches!(payload.as_slice(), [0x00, 0x00]);
                if marks_key_handle {
                    if let Some(state) = cast_states.get_mut(&connection) {
                        if state.key_report_handle.is_none() {
                            state.key_report_handle = Some(attribute);
                            crate::ble::gatt_note(format!(
                                "cast_keys action=key_handle conn={connection} attr=0x{attribute:04X}"
                            ));
                        }
                    }
                }
                match notification {
                    CastKeyNotification::UnsupportedLayout { len } => {
                        cast_unsupported_logged = cast_unsupported_logged.saturating_add(1);
                        if cast_unsupported_logged == 1 || cast_unsupported_logged % 50 == 0 {
                            crate::ble::gatt_note(format!(
                                "cast_keys notice=layout_unrecognized n={} len={len} head={:02X?}",
                                cast_unsupported_logged,
                                payload.iter().take(4).copied().collect::<Vec<_>>()
                            ));
                        }
                    }
                    CastKeyNotification::UnknownCode(code) => {
                        cast_unknown_logged = cast_unknown_logged.saturating_add(1);
                        if cast_unknown_logged == 1 || cast_unknown_logged % 50 == 0 {
                            crate::ble::gatt_note(format!(
                                "cast_keys notice=unknown_code n={} code=0x{code:02X}",
                                cast_unknown_logged
                            ));
                        }
                    }
                    CastKeyNotification::Press(_) | CastKeyNotification::Release => {}
                }
                // Raw Input（A3 HOGP 报告）带精确设备路径 token 且通常早于 ETW
                // ~200ms 到达：吸收同边沿避免双发，并把该连接绑定到精确 token。
                let mut raw_token: Option<String> = None;
                let mut remaining_edges = Vec::new();
                for edge in edges {
                    if let Some(token) = crate::chromecast::take_recent_raw_cast_edge(
                        edge,
                        std::time::Duration::from_millis(800),
                    ) {
                        raw_token = Some(token);
                        crate::ble::gatt_note(format!(
                            "cast_keys action=dedup conn={connection} source=hid"
                        ));
                    } else {
                        remaining_edges.push(edge);
                    }
                }
                let known_address_token = cast_connections.get(&connection).map(|address| {
                    crate::remote_target::address_token(crate::bthport_etw::address_u64(address))
                });
                let previous_token = cast_states
                    .get(&connection)
                    .and_then(|state| state.token.clone());
                let duplicated = previous_token.as_deref().is_some_and(|token| {
                    cast_token_claimed_by_other(&cast_states, connection, token)
                });
                let (resolved_token, bind_source) = if let Some(token) = known_address_token {
                    (Some(token), Some("address"))
                } else if let Some(previous) = previous_token.clone().filter(|_| !duplicated) {
                    (Some(previous), None)
                } else {
                    let token = resolve_cast_token(
                        &cast_states,
                        connection,
                        Some(payload.len()),
                        raw_token.as_deref(),
                    );
                    let source = token.as_ref().map(|token| {
                        if raw_token.as_deref() == Some(token.as_str()) {
                            "hid"
                        } else {
                            "payload_model"
                        }
                    });
                    (token, source)
                };
                // 按键报告证明遥控器正在活动：若归属到离线/未知设备，立即唤醒对应
                // 暂停链路（A3 FW 26.0 没有 Raw Input/HID arrival，预算耗尽后只能靠它）。
                notify_cast_activity(connection, &cast_connections, resolved_token.as_deref());
                if let Some(token) = resolved_token {
                    let unchanged =
                        previous_token.as_deref() == Some(token.as_str()) && !duplicated;
                    if !unchanged {
                        let displaced = claim_cast_token(&mut cast_states, connection, &token);
                        crate::ble::gatt_note(format!(
                            "cast_keys action=bind conn={connection} source={}",
                            bind_source.unwrap_or("payload_model")
                        ));
                        release_displaced_cast_tokens(&displaced, connection, &token, &engine);
                    }
                    if remaining_edges.is_empty() {
                        continue;
                    }
                    if !crate::remote_target::is_connected_token(&token) {
                        crate::ble::gatt_note(format!(
                            "cast_keys action=skip conn={connection} reason=disconnected_device edges={}",
                            remaining_edges.len()
                        ));
                        let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                            source: InputSource::Etw,
                            device: token,
                        });
                        continue;
                    }
                    for edge in &remaining_edges {
                        crate::chromecast::note_etw_cast_edge(&token, *edge, Instant::now());
                    }
                    send_cast_edges(&remaining_edges, &engine, Some(token.as_str()));
                } else {
                    if duplicated {
                        if let Some(token) = previous_token.as_deref() {
                            if let Some(state) = cast_states.get_mut(&connection) {
                                state.token = None;
                            }
                            let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                                source: InputSource::Etw,
                                device: token.to_owned(),
                            });
                            crate::ble::gatt_note(format!(
                                "cast_keys action=unbind conn={connection} reason=duplicate_token"
                            ));
                        }
                    }
                    if !remaining_edges.is_empty() {
                        crate::ble::gatt_note(format!(
                            "cast_keys action=skip conn={connection} reason=no_device_token edges={}",
                            remaining_edges.len()
                        ));
                    }
                }
            }
            // 帧适配器把 Disconnected 归一为 PipelineEvent::Disconnected；
            // 此处兜底任何未匹配的帧类型（防御性，不派发）。
            Ok(PipelineEvent::Frame(_)) => {}
            Ok(PipelineEvent::Trusted) => {
                trusted_runs = trusted_runs.saturating_add(1);
                last_trusted_at = Some(Instant::now());
                if probe {
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=trusted run={trusted_runs} bound={} ready={}",
                        binding.any_bound(),
                        binding.is_dispatch_ready()
                    ));
                }
            }
            Ok(PipelineEvent::Loss(reason)) => {
                trusted_runs = 0;
                last_trusted_at = None;
                etw_ready = false;
                ordinary_gate.clear();
                let connections: Vec<u16> = cast_states.keys().copied().collect();
                for connection in connections {
                    release_cast_connection(&mut cast_states, connection, &engine, "stats_loss");
                }
                handle_untrusted(
                    &mut binding,
                    &engine,
                    loss_reason_label(reason),
                    ordinary_requested,
                );
            }
            Ok(PipelineEvent::Disconnected { connection, reason }) => {
                let released_cast_state = cast_states.contains_key(&connection);
                let cast_device = if released_cast_state {
                    release_cast_connection(
                        &mut cast_states,
                        connection,
                        &engine,
                        "hci_disconnected",
                    )
                } else {
                    None
                };
                cast_discoveries.remove(&connection);
                cast_connections.remove(&connection);
                let released_cast = released_cast_state;
                let was_bound = binding.is_bound(connection);
                let released = binding.forget_connection(connection);
                let released_token = released.as_ref().and_then(|(_, token)| token.clone());
                if let Some((edges, token)) = released {
                    // 多遥控器（2026-12-24）：只释放该连接持有的边沿/来源，其他设备不受影响。
                    let device = token.as_deref();
                    send_release_edges(&edges, &engine, ordinary_requested, device);
                    match device {
                        Some(device) => {
                            let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                                source: InputSource::Etw,
                                device: device.to_owned(),
                            });
                        }
                        None => {
                            let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
                        }
                    }
                    crate::ble::gatt_note(format!(
                        "three_key_etw action=release reason=hci_disconnected released={}",
                        edges.len()
                    ));
                }
                if was_bound || released_cast {
                    let reason_code =
                        reason.map_or_else(|| "none".to_owned(), |value| format!("0x{value:02X}"));
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=hci_disconnect conn={connection} hci_reason={reason_code} cause={}",
                        hci_disconnect_cause_label(reason),
                    ));
                    // 多遥控器：只清断开设备的门控配对与活性，另一台按住中的键
                    // 仍保留其 UP 配对，不得被清成孤立释放（粘键）。
                    let gate_device = released_token.as_deref().or(if released_cast {
                        cast_device.as_deref()
                    } else {
                        None
                    });
                    ordinary_gate.clear_device(gate_device);
                    if let Some(token) = released_token.as_deref() {
                        if let Ok(mut snapshot) = raw_input_snapshot.lock() {
                            snapshot.last_keyboard_report_at_by_device.remove(token);
                        }
                    }
                    trusted_runs = 0;
                    etw_ready = false;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // Chromecast 绑定兜底（发现早于地址 / 中继附着丢失）：按连接表
                // 补齐每一支已声明的 Chromecast 连接，互不抢占。
                let candidates: Vec<u16> = cast_connections
                    .keys()
                    .copied()
                    .filter(|connection| {
                        !cast_states.contains_key(connection)
                            && (cast_discoveries.contains(connection)
                                || connection_is_cast(&cast_connections, *connection))
                    })
                    .collect();
                for connection in candidates {
                    let token = cast_connections.get(&connection).map(|address| {
                        crate::remote_target::address_token(crate::bthport_etw::address_u64(
                            address,
                        ))
                    });
                    if let Some(token) = token {
                        let displaced = claim_cast_token(&mut cast_states, connection, &token);
                        crate::ble::gatt_note(format!(
                            "cast_keys action=bind conn={connection} source=reconcile"
                        ));
                        release_displaced_cast_tokens(&displaced, connection, &token, &engine);
                    } else {
                        cast_states.entry(connection).or_default();
                        crate::ble::gatt_note(format!(
                            "cast_keys action=bind conn={connection} source=reconcile"
                        ));
                    }
                }
                // 切换遥控器时连接完成早于地址发布：按预期地址与观察到的
                // 连接表对齐绑定（不依赖 discovery，避开采集器过滤窗口）。
                let expected = current_expected_addresses();
                log_unique_pair_binds(pair_unique_if_allowed(&mut binding, &expected));
                for (device, edges) in binding.reconcile(&expected) {
                    send_edges(
                        &edges,
                        &engine,
                        owner.current() == ThreeKeyOwner::Etw,
                        ordinary_requested,
                        &raw_input_snapshot,
                        &mut ordinary_gate,
                        device.as_deref(),
                    );
                }
                // 两支以上小米且仍有多对未归属连接：等发现安静后发起无缓存
                // GATT 探测，用「探测地址 ↔ 该次刷新产生的发现响应连接」精确绑定。
                if !binding.unattributed_bound_connections().is_empty() {
                    let probe_now = Instant::now();
                    let quiet = last_discovery_at.map_or(true, |at| {
                        probe_now.saturating_duration_since(at) >= Duration::from_millis(1800)
                    });
                    let probe_ready = last_attribution_probe_at.map_or(true, |at| {
                        probe_now.saturating_duration_since(at) >= Duration::from_millis(3000)
                    });
                    if quiet && probe_ready {
                        if let Some(address) = binding
                            .unassigned_expected_addresses(&expected)
                            .first()
                            .copied()
                        {
                            let address = crate::bthport_etw::address_u64(&address);
                            crate::ble::spawn_gatt_attribution_probe(address);
                            last_attribution_probe_at = Some(probe_now);
                            crate::ble::gatt_note(format!(
                                "three_key_etw action=attribution_probe in_flight={}",
                                binding.unattributed_bound_connections().len()
                            ));
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }

        // 不再因「应用侧 BLE 语音链路断开」释放绑定/所有权：语音键结束后应用
        // GATT 链路会断开（voice_attempt 后紧接 ble_disconnected），但 RC003 的
        // 系统 HOGP 链路仍在（同 connection 句柄上的 ETW 按键帧持续到达，真机
        // 门禁 2026-12-04 实测：语音键一按 owner 被误释放且永不恢复，三键失效）。
        // 真正的遥控器链路丢失由 BthPort Disconnected 帧（hci_disconnected）处理。

        // 绑定状态回写（attach 补偿据此外判）：每拍从当前绑定推导，
        // 覆盖绑定/释放/断连等全部路径，不依赖单独事件。
        bound.store(
            binding.any_bound() || !cast_states.is_empty(),
            Ordering::Relaxed,
        );

        // 统计心跳超时（中继断开/采集器停滞）：按丢失处理并释放 ETW 来源，
        // 不能停留在旧的 trusted 状态（否则 owner/D2 都不会回退）。
        let now = Instant::now();
        if last_trusted_at.is_some_and(|at| !trusted_stats_fresh(Some(at), now)) {
            last_trusted_at = None;
            if trusted_runs > 0 {
                trusted_runs = 0;
                ordinary_gate.clear();
                handle_untrusted(&mut binding, &engine, "stats_stale", ordinary_requested);
            }
        }

        // §5.10 owner 选举（意图 = 全按键开关；ETW 就绪才接管）。
        // `etw_ready` 每拍按"可信拍数 + 绑定状态 + 心跳新鲜度"实时计算：绑定常
        // 发生在两次心跳之间，只在 Trusted 事件里重算会永远错过这次交接（真机门禁实测）。
        // 多支小米归属尚未完成时 ETW 仍可接管（已归属连接的边沿照常派发），但
        // 未归属边沿跳过、D2 改绑延后，避免改绑后 Raw 静默导致该支死键。
        etw_ready = trusted_runs >= TRUSTED_RUNS_TO_RECOVER
            && trusted_stats_fresh(last_trusted_at, now)
            && binding.is_dispatch_ready();
        let expected_now = current_expected_addresses();
        let attribution_ready = multi_remote_attribution_ready(&binding, &expected_now);
        let intent_on = intent.load(Ordering::Relaxed);
        if let Some(transition) = owner.update(intent_on, true, etw_ready, binding.epoch()) {
            if transition.to != ThreeKeyOwner::Etw {
                ordinary_gate.clear();
            }
            apply_transition(&transition, &mut binding, &engine, ordinary_requested);
        }
        // D2 改绑只跟随 ETW 真正接管派发且敏感日志配置已生效；未接管或未生效时
        // 让采集器保持/恢复原生键盘，避免改绑态下断键。
        // 多遥控器（2026-12-24）：D2 改绑只针对当前活动的 RC003；活动设备是
        // Chromecast/RC001 时 fail-open，避免把非 RC003 设备改绑。
        // 无活动会话信息（None：测试/仅 RC003 场景）时保持旧行为。
        let d2_model_allows = d2_rebind_model_allows(crate::ble::active_remote_model());
        let d2_owner = if d2_model_allows {
            owner.current()
        } else {
            ThreeKeyOwner::Disabled
        };
        publish_d2_rebind_allowed(
            &d2_rebind_allowed,
            d2_owner,
            etw_sensitive_ready && attribution_ready,
        );
    }
    let connections: Vec<u16> = cast_states.keys().copied().collect();
    for connection in connections {
        release_cast_connection(&mut cast_states, connection, &engine, "pipeline_stopped");
    }
    release_etw_full(
        &mut binding,
        &engine,
        "pipeline_stopped",
        ordinary_requested,
    );
    publish_d2_rebind_allowed(&d2_rebind_allowed, ThreeKeyOwner::Disabled, false);
}

fn etw_device_missing_in_multi_remote(device: Option<&str>, expected_count: usize) -> bool {
    device.is_none() && expected_count > 1
}

fn log_unique_pair_binds(pairs: Vec<(u16, String)>) {
    for (connection, _token) in pairs {
        crate::ble::gatt_note(format!(
            "three_key_etw action=bind conn={connection} source=unique_unassigned"
        ));
    }
}

fn multi_remote_attribution_ready(binding: &BindingSet, expected: &[[u8; 6]]) -> bool {
    expected.len() <= 1 || binding.all_expected_connections_attributed(expected)
}

fn device_connected_for_etw(token: &str) -> bool {
    if let Some(expected) = expected_address_from_env() {
        return address_bytes_from_token(token).is_some_and(|address| address == expected);
    }
    crate::remote_target::is_connected_token(token)
}

/// 把绑定边沿送入映射引擎；8 个原生效果键先过 [`OrdinaryGate`]。
/// 多遥控器（2026-12-24）：`device` 为来源设备的 BLE 地址 token（None = 旧默认通道）。
#[allow(clippy::too_many_arguments)]
fn send_edges(
    edges: &[KeyEdge],
    engine: &mpsc::Sender<EngineMessage>,
    source_ready: bool,
    ordinary_requested: bool,
    raw_input_snapshot: &Arc<Mutex<RawInputSnapshot>>,
    ordinary_gate: &mut OrdinaryGate,
    device: Option<&str>,
) {
    if !source_ready {
        return;
    }
    // 多支小米同时在线且该连接尚未精确归属：不得落入无设备通道套用全局映射
    // （会把一支遥控器的动作执行到另一支上）。等待 Raw Input 边沿证据绑定 token。
    if etw_device_missing_in_multi_remote(device, current_expected_addresses().len()) {
        if !edges.is_empty() {
            crate::ble::gatt_note(format!(
                "three_key_etw action=skip reason=no_device_token edges={}",
                edges.len()
            ));
        }
        return;
    }
    let at = Instant::now();
    for edge in edges {
        if edge.usage == USAGE_VOICE_F5 {
            // 语音键：Phase 2 只留痕，由语音会话链路处理。
            crate::ble::gatt_note(format!(
                "voice_key_etw seen={}",
                if edge.down { "down" } else { "up" }
            ));
            continue;
        }
        let Some(button) = etw_button_for_usage(edge.usage, ordinary_requested) else {
            continue;
        };
        // 多遥控器（2026-12-24，对齐 Mac「操作实体遥控器时页面自动切到对应设备」）：
        // ETW 派发的按下沿也算操作——先切当前活动设备，再走安全门。即使该键因
        // 原生仍在交付（D2 当前 fail-open，活动设备是其他遥控器）被门控跳过，
        // 这次物理操作也必须把活动设备切回 RC003，下一拍才会恢复 D2 改绑。
        if edge.down {
            if let Some(device) = device {
                crate::remote_target::activate_matching(device);
            }
        }
        if ordinary_requested && is_etw_ordinary_gated(button) {
            let (raw_live, raw_age_ms, phase, matched) = raw_input_snapshot
                .lock()
                .map(|snapshot| {
                    let now = Instant::now();
                    let (raw_live, raw_age_ms) = raw_keyboard_liveness_for(&snapshot, device, now);
                    (
                        raw_live,
                        raw_age_ms,
                        format!("{:?}", snapshot.phase),
                        snapshot.matched_device_count,
                    )
                })
                // 快照锁中毒按"原生未交付"处理：宁可 ETW 派发（fail-open），
                // 不把按键判死。
                .unwrap_or((false, None, "unknown".to_owned(), 0));
            match ordinary_gate.decide_for(device, button, edge.down, raw_live) {
                OrdinaryDecision::Dispatch => {
                    crate::ble::gatt_note(format!(
                        "etw_ordinary edge usage=0x{:04X} button={button:?} down={}",
                        edge.usage, edge.down
                    ));
                }
                OrdinaryDecision::SkipRawLive => {
                    crate::ble::gatt_note(format!(
                        "etw_ordinary skip usage=0x{:04X} button={button:?} reason=raw_keyboard_live raw_age_ms={} raw_phase={phase} matched_device_count={matched}",
                        edge.usage,
                        raw_age_ms.map_or_else(|| "none".to_owned(), |ms| ms.to_string())
                    ));
                    continue;
                }
                OrdinaryDecision::SkipUnpaired => {
                    crate::ble::gatt_note(format!(
                        "etw_ordinary skip usage=0x{:04X} button={button:?} reason=unpaired_up",
                        edge.usage
                    ));
                    continue;
                }
            }
        }
        let edge = crate::raw_input::ButtonEdge {
            button,
            is_pressed: edge.down,
        };
        let message = match device {
            Some(device) => EngineMessage::SourceEdgeFrom {
                source: InputSource::Etw,
                device: device.to_owned(),
                edge,
                at,
            },
            None => EngineMessage::SourceEdge {
                source: InputSource::Etw,
                edge,
                at,
            },
        };
        let _ = engine.send(message);
    }
}

fn loss_reason_label(reason: LossReason) -> &'static str {
    match reason {
        LossReason::EventsLost => "events_lost",
        LossReason::BuffersLost => "buffers_lost",
        LossReason::QueryFailed => "stats_query_failed",
        LossReason::Overflow => "queue_overflow",
    }
}

/// HCI Disconnection Complete 原因码 → 稳定英文标记（`three_key_etw notice=hci_disconnect`
/// 判读用；Bluetooth Core Spec Vol 4 Part E §7.7.5）。
///
/// - `0x08` → `connection_timeout`：主机侧监督超时（对端失联后由主机放弃）；
/// - `0x13` → `remote_user_terminated`：对端（遥控器）主动断开；
/// - `0x16` → `local_host_terminated`：本机主动断开。
fn hci_disconnect_cause_label(reason: Option<u8>) -> &'static str {
    match reason {
        None => "unknown",
        Some(0x05) => "authentication_failure",
        Some(0x08) => "connection_timeout",
        Some(0x13) => "remote_user_terminated",
        Some(0x14) => "remote_low_resources",
        Some(0x15) => "remote_power_off",
        Some(0x16) => "local_host_terminated",
        Some(0x3B) => "unacceptable_connection_parameters",
        Some(_) => "other",
    }
}

/// 全量释放（统计丢失/管线停止）：释放全部连接的绑定并收尾（每连接独立边沿 +
/// 设备标识）；重连后需重新发现绑定。
fn release_etw_full(
    binding: &mut BindingSet,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
    ordinary_requested: bool,
) {
    let connections: Vec<u16> = binding.states.keys().copied().collect();
    let mut released = 0usize;
    for connection in &connections {
        let device = binding.token_for(*connection);
        if let Some(state) = binding.states.get_mut(connection) {
            let edges = state.release();
            released += edges.len();
            send_release_edges(&edges, engine, ordinary_requested, device.as_deref());
        }
    }
    let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
    for state in binding.states.values_mut() {
        state.mark_recovering();
    }
    crate::ble::gatt_note(format!(
        "three_key_etw action=release reason={reason} devices={} released={released}",
        connections.len()
    ));
}

/// 链路仍在的失效（统计丢失/owner 回退）：保留绑定，只收尾已派发的手势，
/// 随后进入基线窗口（§5.8：恢复后的首份报告只建基线，不重放 DOWN）。
fn release_etw_keep_binding(
    binding: &mut BindingSet,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
    ordinary_requested: bool,
) {
    let connections: Vec<u16> = binding.states.keys().copied().collect();
    let mut released = 0usize;
    for connection in &connections {
        let device = binding.token_for(*connection);
        if let Some(state) = binding.states.get_mut(connection) {
            let edges = state.release_held_keep_binding();
            released += edges.len();
            send_release_edges(&edges, engine, ordinary_requested, device.as_deref());
        }
    }
    let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
    for state in binding.states.values_mut() {
        state.mark_recovering();
    }
    crate::ble::gatt_note(format!(
        "three_key_etw action=release reason={reason} devices={} released={released}",
        connections.len()
    ));
}

fn send_release_edges(
    edges: &[KeyEdge],
    engine: &mpsc::Sender<EngineMessage>,
    ordinary_requested: bool,
    device: Option<&str>,
) {
    if etw_device_missing_in_multi_remote(device, current_expected_addresses().len()) {
        return;
    }
    let at = Instant::now();
    for edge in edges {
        if edge.down {
            continue;
        }
        let Some(button) = etw_button_for_usage(edge.usage, ordinary_requested) else {
            continue;
        };
        let edge = crate::raw_input::ButtonEdge {
            button,
            is_pressed: false,
        };
        let message = match device {
            Some(device) => EngineMessage::SourceEdgeFrom {
                source: InputSource::Etw,
                device: device.to_owned(),
                edge,
                at,
            },
            None => EngineMessage::SourceEdge {
                source: InputSource::Etw,
                edge,
                at,
            },
        };
        let _ = engine.send(message);
    }
}

fn drop_cast_connection_binding(
    binding: &mut BindingSet,
    connection: u16,
    engine: &mpsc::Sender<EngineMessage>,
    ordinary_requested: bool,
    reason: &'static str,
) -> bool {
    let Some((edges, token)) = binding.forget_cast_connection(connection) else {
        return false;
    };
    crate::ble::gatt_note(format!(
        "three_key_etw action=unbind conn={connection} reason={reason} token_present={}",
        token.is_some()
    ));
    if !edges.is_empty() {
        send_release_edges(&edges, engine, ordinary_requested, token.as_deref());
    }
    match token.as_deref() {
        Some(device) => {
            let _ = engine.send(EngineMessage::ReleaseSourceFrom {
                source: InputSource::Etw,
                device: device.to_owned(),
            });
        }
        None if !edges.is_empty() => {
            let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
        }
        None => {}
    }
    true
}

fn handle_untrusted(
    binding: &mut BindingSet,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &str,
    ordinary_requested: bool,
) {
    release_etw_keep_binding(binding, engine, "loss_detected", ordinary_requested);
    crate::ble::gatt_note(format!("three_key_etw untrusted reason={reason}"));
}

fn apply_transition(
    transition: &OwnerTransition,
    binding: &mut BindingSet,
    engine: &mpsc::Sender<EngineMessage>,
    ordinary_requested: bool,
) {
    crate::ble::gatt_note(format!(
        "three_key_owner from={} to={} epoch={} reason={}",
        transition.from.label(),
        transition.to.label(),
        transition.epoch,
        transition.reason
    ));
    match transition.to {
        ThreeKeyOwner::Etw => {
            // 旧 legacy 来源先收尾并释放它持有的手势。Helper 已退役，
            // legacy 只是 ETW 未就绪时的空来源。
            let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Legacy));
        }
        ThreeKeyOwner::Legacy => {
            release_etw_keep_binding(binding, engine, "owner_legacy", ordinary_requested);
        }
        ThreeKeyOwner::Disabled => {
            release_etw_keep_binding(binding, engine, "owner_disabled", ordinary_requested);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast_notification_classification_handles_short_reports_and_atvv_ambiguity() {
        use CastNotificationClass as Class;
        // FW 26.0 未知名句柄上的 1 字节短报告：按键报告。
        assert_eq!(
            classify_cast_notification(false, None, None, 0x0046, &[0x0A]),
            Class::KeyReport
        );
        // 未知名句柄上的 [0x08] 同时可能是 ATVV 控制：丢弃且不标角色。
        assert_eq!(
            classify_cast_notification(false, None, None, 0x0046, &[0x08]),
            Class::SkipAmbiguous
        );
        // 已确认的按键句柄上 [0x08] 就是静音键。
        assert_eq!(
            classify_cast_notification(false, None, Some(0x0046), 0x0046, &[0x08]),
            Class::KeyReport
        );
        // 已确认的 ATVV 控制句柄上所有通知都跳过。
        assert_eq!(
            classify_cast_notification(
                false,
                Some(0x002F),
                Some(0x0046),
                0x002F,
                &[0x04, 0x03, 0x02, 0x06]
            ),
            Class::SkipAtvvControl
        );
        // 未知名句柄上的多字节 ATVV 控制形态：标记控制句柄。
        assert_eq!(
            classify_cast_notification(false, None, None, 0x002F, &[0x04, 0x03, 0x02, 0x06]),
            Class::AtvvControl
        );
        assert_eq!(
            classify_cast_notification(false, None, None, 0x002F, &[0x00, 0x02]),
            Class::AtvvControl
        );
        // 旧固件 2 字节按键不受 [0x08] 歧义影响。
        assert_eq!(
            classify_cast_notification(false, None, None, 0x003A, &[0x0D, 0x00]),
            Class::KeyReport
        );
        assert_eq!(
            classify_cast_notification(false, None, None, 0x003A, &[0x08, 0x00]),
            Class::KeyReport
        );
        // 截断通知不凭空负载判 ATVV，交后续截断日志路径。
        assert_eq!(
            classify_cast_notification(true, None, None, 0x0046, &[]),
            Class::KeyReport
        );
        assert!(cast_report_shape_prefers_a3(1));
        assert!(cast_report_shape_prefers_a3(3));
        assert!(cast_report_shape_prefers_a3(5));
        assert!(!cast_report_shape_prefers_a3(8));
    }

    #[test]
    fn owner_election_follows_intent_and_readiness() {
        assert_eq!(elect_owner(false, true, true), ThreeKeyOwner::Disabled);
        assert_eq!(elect_owner(true, true, true), ThreeKeyOwner::Etw);
        assert_eq!(elect_owner(true, true, false), ThreeKeyOwner::Legacy);
        assert_eq!(elect_owner(true, false, true), ThreeKeyOwner::Legacy);
    }

    #[test]
    fn etw_ordinary_maps_all_buttons_when_requested() {
        let ordinary = [
            (0x0052, RemoteButton::Up),
            (0x0051, RemoteButton::Down),
            (0x0050, RemoteButton::Left),
            (0x004F, RemoteButton::Right),
            (0x0028, RemoteButton::Ok),
            (0x004A, RemoteButton::Home),
            (0x0065, RemoteButton::Menu),
            (0x0035, RemoteButton::Tv),
            (0x00F1, RemoteButton::Back),
            (0x0080, RemoteButton::VolumeUp),
            (0x0081, RemoteButton::VolumeDown),
            (0x0066, RemoteButton::Power),
            (0x007F, RemoteButton::VolumeMute),
        ];
        for (usage, button) in ordinary {
            assert_eq!(etw_button_for_usage(usage, true), Some(button));
        }
        assert_eq!(etw_button_for_usage(0x003E, true), None); // 语音由 ATVV 处理

        assert_eq!(etw_button_for_usage(0x0052, false), None);
        assert_eq!(etw_button_for_usage(0x0028, false), None);
        assert_eq!(
            etw_button_for_usage(0x00F1, false),
            Some(RemoteButton::Back)
        );
    }

    #[test]
    fn ordinary_gate_dispatches_and_pairs_when_raw_keyboard_silent() {
        // D2 改绑（或原生交付已死）时 raw 键盘报文为零：DOWN/UP 都应派发。
        let mut gate = OrdinaryGate::default();
        assert_eq!(
            gate.decide(RemoteButton::Up, true, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide(RemoteButton::Up, false, false),
            OrdinaryDecision::Dispatch
        );
        // 配对完成后再来的孤立 UP 必须丢弃（避免制造没有 DOWN 的释放沿）。
        assert_eq!(
            gate.decide(RemoteButton::Up, false, false),
            OrdinaryDecision::SkipUnpaired
        );
    }

    #[test]
    fn ordinary_gate_skips_both_edges_while_raw_keyboard_live() {
        // 原生交付仍在发生（raw 键盘报文刚到）：DOWN 跳过防双发，
        // 其 UP 也必须按配对丢弃，即使此刻活性窗已经过去。
        let mut gate = OrdinaryGate::default();
        assert_eq!(
            gate.decide(RemoteButton::Ok, true, true),
            OrdinaryDecision::SkipRawLive
        );
        assert_eq!(
            gate.decide(RemoteButton::Ok, false, false),
            OrdinaryDecision::SkipUnpaired
        );
    }

    #[test]
    fn ordinary_gate_paired_up_survives_raw_recovery_mid_press() {
        // 按下时原生已死（ETW 派发 DOWN），按住期间原生报文恢复：
        // UP 仍必须派发，否则引擎留下永远等不到释放的按下沿（粘键）。
        let mut gate = OrdinaryGate::default();
        assert_eq!(
            gate.decide(RemoteButton::Down, true, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide(RemoteButton::Down, false, true),
            OrdinaryDecision::Dispatch
        );
    }

    #[test]
    fn ordinary_gate_tracks_buttons_independently() {
        let mut gate = OrdinaryGate::default();
        assert_eq!(
            gate.decide(RemoteButton::Left, true, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide(RemoteButton::Right, true, false),
            OrdinaryDecision::Dispatch
        );
        // 另一键的原生窗口恢复不影响已派发按下沿的释放配对。
        assert_eq!(
            gate.decide(RemoteButton::Left, false, true),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide(RemoteButton::Right, false, false),
            OrdinaryDecision::Dispatch
        );
    }

    /// 多遥控器：同键配对按设备隔离，交错按下/松开互不吞掉对方的释放沿。
    #[test]
    fn ordinary_gate_pairs_same_button_per_device() {
        let mut gate = OrdinaryGate::default();
        let device_a = Some("c05d39c2d9db");
        let device_b = Some("e85540b1b76b");
        assert_eq!(
            gate.decide_for(device_a, RemoteButton::Up, true, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide_for(device_b, RemoteButton::Up, true, false),
            OrdinaryDecision::Dispatch
        );
        // A 的 UP 只移除 A 的配对；B 的 UP 仍必须派发（旧全局集合会 SkipUnpaired）。
        assert_eq!(
            gate.decide_for(device_a, RemoteButton::Up, false, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide_for(device_b, RemoteButton::Up, false, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide_for(device_b, RemoteButton::Up, false, false),
            OrdinaryDecision::SkipUnpaired
        );
    }

    /// 单台设备断开只清自己的配对，另一台按住中的键仍保留 UP 配对。
    #[test]
    fn ordinary_gate_clear_device_only_drops_that_device() {
        let mut gate = OrdinaryGate::default();
        let device_a = Some("c05d39c2d9db");
        let device_b = Some("e85540b1b76b");
        assert_eq!(
            gate.decide_for(device_a, RemoteButton::Down, true, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide_for(device_b, RemoteButton::Down, true, false),
            OrdinaryDecision::Dispatch
        );
        gate.clear_device(device_b);
        assert_eq!(
            gate.decide_for(device_a, RemoteButton::Down, false, false),
            OrdinaryDecision::Dispatch
        );
        assert_eq!(
            gate.decide_for(device_b, RemoteButton::Down, false, false),
            OrdinaryDecision::SkipUnpaired
        );
    }

    /// 原生活性按设备 token 独立判定：全局时间戳只服务无设备 token 的旧路径。
    #[test]
    fn raw_keyboard_liveness_is_scoped_per_device() {
        let now = Instant::now();
        let mut snapshot = RawInputSnapshot::default();
        snapshot.last_keyboard_report_at = Some(now);
        let (live, age) = raw_keyboard_liveness_for(&snapshot, Some("c05d39c2d9db"), now);
        assert!(!live, "只更新全局时，已知设备不得被误判为 Raw 活跃");
        assert_eq!(age, None);
        assert!(raw_keyboard_liveness_for(&snapshot, None, now).0);
        snapshot
            .last_keyboard_report_at_by_device
            .insert("c05d39c2d9db".to_owned(), now);
        assert!(raw_keyboard_liveness_for(&snapshot, Some("c05d39c2d9db"), now).0);
        assert!(!raw_keyboard_liveness_for(&snapshot, Some("e85540b1b76b"), now).0);
        snapshot
            .last_keyboard_report_at_by_device
            .insert("c05d39c2d9db".to_owned(), now - RAW_KEYBOARD_LIVENESS);
        assert!(!raw_keyboard_liveness_for(&snapshot, Some("c05d39c2d9db"), now).0);
    }

    /// 门控按本设备活性判断：另一台（或全局）Raw 活跃不得吞掉本设备仅 ETW
    /// 派发的按键；本设备自己的 Raw 活跃时仍跳过。
    #[test]
    fn etw_gate_uses_own_device_liveness_and_isolates_devices() {
        let now = Instant::now();
        let snapshot = snapshot_with(crate::raw_input::RawInputPhase::Ready, 2, Some(now));
        let edges = [
            KeyEdge {
                usage: 0x0052,
                down: true,
            },
            KeyEdge {
                usage: 0x0052,
                down: false,
            },
        ];
        let mut gate = OrdinaryGate::default();
        assert_eq!(
            dispatch_through_send_edges_for(Some("c05d39c2d9db"), &snapshot, &edges, &mut gate),
            vec![(RemoteButton::Up, true), (RemoteButton::Up, false)]
        );
        snapshot
            .lock()
            .unwrap()
            .last_keyboard_report_at_by_device
            .insert("e85540b1b76b".to_owned(), now);
        assert!(dispatch_through_send_edges_for(
            Some("e85540b1b76b"),
            &snapshot,
            &edges,
            &mut gate
        )
        .is_empty());
    }

    /// 两台设备交错按同一受保护键：两边的 Down/Up 都必须成对派发（旧全局
    /// `etw_held` 会让第二台的 Up 变成孤立释放被丢弃）。
    #[test]
    fn etw_gate_interleaved_same_key_two_devices_pairs_both_releases() {
        let snapshot = snapshot_with(crate::raw_input::RawInputPhase::Ready, 2, None);
        let down = [KeyEdge {
            usage: 0x0052,
            down: true,
        }];
        let up = [KeyEdge {
            usage: 0x0052,
            down: false,
        }];
        let mut gate = OrdinaryGate::default();
        let device_a = Some("c05d39c2d9db");
        let device_b = Some("e85540b1b76b");
        assert_eq!(
            dispatch_through_send_edges_for(device_a, &snapshot, &down, &mut gate),
            vec![(RemoteButton::Up, true)]
        );
        assert_eq!(
            dispatch_through_send_edges_for(device_b, &snapshot, &down, &mut gate),
            vec![(RemoteButton::Up, true)]
        );
        assert_eq!(
            dispatch_through_send_edges_for(device_a, &snapshot, &up, &mut gate),
            vec![(RemoteButton::Up, false)]
        );
        assert_eq!(
            dispatch_through_send_edges_for(device_b, &snapshot, &up, &mut gate),
            vec![(RemoteButton::Up, false)]
        );
    }

    fn snapshot_with(
        phase: crate::raw_input::RawInputPhase,
        matched: u32,
        report_at: Option<Instant>,
    ) -> Arc<Mutex<RawInputSnapshot>> {
        let mut snapshot = RawInputSnapshot {
            phase,
            ..RawInputSnapshot::default()
        };
        snapshot.matched_device_count = matched;
        snapshot.last_keyboard_report_at = report_at;
        Arc::new(Mutex::new(snapshot))
    }

    fn dispatch_through_send_edges(
        snapshot: &Arc<Mutex<RawInputSnapshot>>,
        edges: &[KeyEdge],
        gate: &mut OrdinaryGate,
    ) -> Vec<(RemoteButton, bool)> {
        dispatch_through_send_edges_for(None, snapshot, edges, gate)
    }

    fn dispatch_through_send_edges_for(
        device: Option<&str>,
        snapshot: &Arc<Mutex<RawInputSnapshot>>,
        edges: &[KeyEdge],
        gate: &mut OrdinaryGate,
    ) -> Vec<(RemoteButton, bool)> {
        let (sender, receiver) = mpsc::channel();
        send_edges(edges, &sender, true, true, snapshot, gate, device);
        let mut dispatched = Vec::new();
        while let Ok(message) = receiver.try_recv() {
            match message {
                EngineMessage::SourceEdge {
                    source: InputSource::Etw,
                    edge,
                    ..
                }
                | EngineMessage::SourceEdgeFrom {
                    source: InputSource::Etw,
                    edge,
                    ..
                } => dispatched.push((edge.button, edge.is_pressed)),
                _ => {}
            }
        }
        dispatched
    }

    #[test]
    fn zombie_enumeration_without_keyboard_reports_still_dispatches() {
        // 2026-12-11 客户现场的确切状态：Raw Input 枚举显示遥控器键盘在位
        // （Ready / matched=1），但键盘报文从未到达——原生交付已死。旧门控
        // 在这里把 8 个原生效果键全部跳过（全死）；新门控必须以 ETW 派发，
        // 否则用户按多少次都没反应。
        let snapshot = snapshot_with(crate::raw_input::RawInputPhase::Ready, 1, None);
        let mut gate = OrdinaryGate::default();
        let edges = [
            KeyEdge {
                usage: 0x0052,
                down: true,
            },
            KeyEdge {
                usage: 0x0052,
                down: false,
            },
        ];
        assert_eq!(
            dispatch_through_send_edges(&snapshot, &edges, &mut gate),
            vec![(RemoteButton::Up, true), (RemoteButton::Up, false)]
        );
    }

    #[test]
    fn native_delivery_suppresses_etw_for_the_same_press() {
        // 反方向保护：键盘报文刚刚到达（原生交付在发生）时，同一次按压的
        // ETW 边沿必须全部跳过，不能双发。
        let snapshot = snapshot_with(
            crate::raw_input::RawInputPhase::Ready,
            1,
            Some(Instant::now()),
        );
        let mut gate = OrdinaryGate::default();
        let edges = [
            KeyEdge {
                usage: 0x0028,
                down: true,
            },
            KeyEdge {
                usage: 0x0028,
                down: false,
            },
        ];
        assert_eq!(
            dispatch_through_send_edges(&snapshot, &edges, &mut gate),
            Vec::new()
        );
    }

    #[test]
    fn raw_keyboard_liveness_window_semantics() {
        let now = Instant::now();
        let mut snapshot = RawInputSnapshot::default();
        // 从没收到过键盘报文（D2 改绑后的常态）：原生判定为不在交付。
        assert!(!raw_keyboard_recently_delivered(&snapshot, now));

        snapshot.last_keyboard_report_at = Some(now);
        assert!(raw_keyboard_recently_delivered(&snapshot, now));

        snapshot.last_keyboard_report_at = Some(now - RAW_KEYBOARD_LIVENESS / 2);
        assert!(raw_keyboard_recently_delivered(&snapshot, now));

        // 窗口边界：恰好等于窗口不算"仍在到达"。
        snapshot.last_keyboard_report_at = Some(now - RAW_KEYBOARD_LIVENESS);
        assert!(!raw_keyboard_recently_delivered(&snapshot, now));
    }

    #[test]
    fn owner_tracker_emits_single_transition_per_change() {
        let mut tracker = OwnerTracker::default();
        let first = tracker.update(true, true, false, 0).expect("transition");
        assert_eq!(
            (first.from, first.to),
            (ThreeKeyOwner::Disabled, ThreeKeyOwner::Legacy)
        );
        assert_eq!(first.reason, "legacy_fallback");
        assert!(tracker.update(true, true, false, 0).is_none());
        let second = tracker.update(true, true, true, 7).expect("transition");
        assert_eq!(
            (second.from, second.to),
            (ThreeKeyOwner::Legacy, ThreeKeyOwner::Etw)
        );
        assert_eq!(second.epoch, 7);
        let third = tracker.update(false, true, true, 8).expect("transition");
        assert_eq!(third.to, ThreeKeyOwner::Disabled);
        assert_eq!(third.reason, "intent_off");
    }

    #[test]
    fn address_from_u64_matches_display_order() {
        // c05d39c2d9db（显示序）→ 事件里的 LE 六字节。
        assert_eq!(
            address_bytes_from_u64(0xC05D_39C2_D9DB),
            [0xDB, 0xD9, 0xC2, 0x39, 0x5D, 0xC0]
        );
    }

    #[test]
    fn production_gate_requires_all_three_inputs() {
        let open = EtwProductionInputs {
            enabled: true,
            authorized: true,
            registry_configured: true,
        };
        assert_eq!(open.gate_reason(), None);
        assert_eq!(
            EtwProductionInputs {
                enabled: false,
                ..open
            }
            .gate_reason(),
            Some("not_requested")
        );
        assert_eq!(
            EtwProductionInputs {
                authorized: false,
                ..open
            }
            .gate_reason(),
            Some("authorization_required")
        );
        assert_eq!(
            EtwProductionInputs {
                registry_configured: false,
                ..open
            }
            .gate_reason(),
            Some("registry_not_configured")
        );
    }

    #[test]
    fn d2_rebind_is_held_only_while_etw_dispatches() {
        assert!(!d2_rebind_allowed(ThreeKeyOwner::Disabled, true));
        assert!(!d2_rebind_allowed(ThreeKeyOwner::Legacy, true));
        // 首次安装未重启（报告仍脱敏）：ETW 接管也不能改绑，否则原生被压且无完整报告 = 死键。
        assert!(!d2_rebind_allowed(ThreeKeyOwner::Etw, false));
        assert!(d2_rebind_allowed(ThreeKeyOwner::Etw, true));
    }

    #[test]
    fn d2_rebind_signal_follows_owner_transitions() {
        let flag = AtomicBool::new(false);
        // 启动/未就绪：默认禁止改绑（没有 ETW 派发时改绑必然断键）。
        assert!(!publish_d2_rebind_allowed(
            &flag,
            ThreeKeyOwner::Disabled,
            true
        ));
        assert!(!flag.load(Ordering::Relaxed));
        assert!(!publish_d2_rebind_allowed(
            &flag,
            ThreeKeyOwner::Legacy,
            true
        ));
        assert!(!flag.load(Ordering::Relaxed));
        // ETW 已接管但敏感配置尚未生效（首次安装未重启）：保持不改绑。
        assert!(!publish_d2_rebind_allowed(&flag, ThreeKeyOwner::Etw, false));
        assert!(!flag.load(Ordering::Relaxed));
        // 配置生效 / 收到完整报告：允许保持改绑；同状态重复发布保持幂等。
        assert!(publish_d2_rebind_allowed(&flag, ThreeKeyOwner::Etw, true));
        assert!(flag.load(Ordering::Relaxed));
        assert!(!publish_d2_rebind_allowed(&flag, ThreeKeyOwner::Etw, true));
        assert!(flag.load(Ordering::Relaxed));
        // 敏感门撤回（例如证据失效）：立即撤回许可，采集器恢复原生键盘。
        assert!(publish_d2_rebind_allowed(&flag, ThreeKeyOwner::Etw, false));
        assert!(!flag.load(Ordering::Relaxed));
        // 重新生效后再次允许；ETW 丢失回退 legacy：立即撤回许可。
        assert!(publish_d2_rebind_allowed(&flag, ThreeKeyOwner::Etw, true));
        assert!(flag.load(Ordering::Relaxed));
        assert!(publish_d2_rebind_allowed(
            &flag,
            ThreeKeyOwner::Legacy,
            true
        ));
        assert!(!flag.load(Ordering::Relaxed));
    }

    #[test]
    fn d2_rebind_reset_guard_clears_flag_on_drop() {
        // 管线线程异常退出（panic 展开）时 Drop 兜底撤回许可，避免改绑态断键。
        let flag = Arc::new(AtomicBool::new(true));
        {
            let _guard = D2RebindReset(Arc::clone(&flag));
            assert!(flag.load(Ordering::Relaxed));
        }
        assert!(!flag.load(Ordering::Relaxed));
    }

    #[test]
    fn trusted_stats_freshness_expires_without_heartbeat() {
        let now = Instant::now();
        assert!(!trusted_stats_fresh(None, now));
        assert!(trusted_stats_fresh(Some(now), now));
        assert!(trusted_stats_fresh(Some(now - TRUSTED_FRESHNESS), now));
        assert!(!trusted_stats_fresh(
            Some(now - TRUSTED_FRESHNESS - Duration::from_millis(1)),
            now
        ));
    }

    #[test]
    fn pipeline_publishes_d2_rebind_only_while_etw_owner() {
        // 现场回归：ETW 接管派发 → 允许 D2 保持改绑；EventsLost 回退 legacy →
        // 立即撤回许可（采集器恢复原生键盘），不能停留在改绑态断键。
        let (events_tx, events_rx) = mpsc::channel();
        let (engine_tx, _engine_rx) = mpsc::channel();
        let d2_rebind_allowed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&d2_rebind_allowed);
        let pipeline = std::thread::spawn(move || {
            run_pipeline(
                events_rx,
                Arc::new(AtomicBool::new(true)),
                engine_tx,
                Arc::new(Mutex::new(crate::ConnectionSnapshot::default())),
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(RawInputSnapshot::default())),
                Arc::new(AtomicBool::new(false)),
                false,
                d2_rebind_allowed,
                None,
                None,
            );
        });
        fn wait_for(flag: &AtomicBool, expected: bool) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while flag.load(Ordering::Relaxed) != expected {
                assert!(Instant::now() < deadline, "flag never became {expected}");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        events_tx
            .send(PipelineEvent::Frame(EtwFrame::Discovery {
                connection: 17,
                mentions_rc003: true,
            }))
            .expect("send discovery");
        // Disabled→Legacy 的交接会让绑定进入恢复基线窗口；一份完整报告清除它。
        events_tx
            .send(PipelineEvent::Frame(EtwFrame::KeyReport {
                connection: 17,
                truncated: false,
                expected_value_len: 8,
                usages: Vec::new(),
            }))
            .expect("send key report");
        events_tx
            .send(PipelineEvent::Trusted)
            .expect("send trusted");
        events_tx
            .send(PipelineEvent::Trusted)
            .expect("send trusted");
        wait_for(&flag, true);
        events_tx
            .send(PipelineEvent::Loss(LossReason::EventsLost))
            .expect("send loss");
        wait_for(&flag, false);
        drop(events_tx);
        pipeline.join().expect("pipeline thread");
    }

    #[test]
    fn pipeline_holds_d2_rebind_until_complete_report_when_sensitive_pending() {
        // 首次安装未重启：报告仍是脱敏（truncated）；即使 ETW 绑定且统计可信，
        // 也不能允许 D2 改绑（否则原生键被压、ETW 又无完整值 = 死键）。
        // 收到第一份完整报告后立即放开。
        let (events_tx, events_rx) = mpsc::channel();
        let (engine_tx, _engine_rx) = mpsc::channel();
        let d2_rebind_allowed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&d2_rebind_allowed);
        let pipeline = std::thread::spawn(move || {
            run_pipeline(
                events_rx,
                Arc::new(AtomicBool::new(true)),
                engine_tx,
                Arc::new(Mutex::new(crate::ConnectionSnapshot::default())),
                Arc::new(AtomicBool::new(false)),
                Arc::new(Mutex::new(RawInputSnapshot::default())),
                Arc::new(AtomicBool::new(false)),
                false,
                d2_rebind_allowed,
                None,
                None,
            );
        });
        events_tx
            .send(PipelineEvent::Frame(EtwFrame::Discovery {
                connection: 23,
                mentions_rc003: true,
            }))
            .expect("send discovery");
        events_tx
            .send(PipelineEvent::Frame(EtwFrame::KeyReport {
                connection: 23,
                truncated: true,
                expected_value_len: 8,
                usages: Vec::new(),
            }))
            .expect("send truncated key report");
        events_tx
            .send(PipelineEvent::Trusted)
            .expect("send trusted");
        events_tx
            .send(PipelineEvent::Trusted)
            .expect("send trusted");
        for _ in 0..50 {
            assert!(
                !flag.load(Ordering::Relaxed),
                "D2 rebind must stay off while BthPort reports are still truncated"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        events_tx
            .send(PipelineEvent::Frame(EtwFrame::KeyReport {
                connection: 23,
                truncated: false,
                expected_value_len: 8,
                usages: Vec::new(),
            }))
            .expect("send complete key report");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !flag.load(Ordering::Relaxed) {
            assert!(
                Instant::now() < deadline,
                "D2 rebind never turned on after a complete report"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(events_tx);
        pipeline.join().expect("pipeline thread");
    }

    /// RC001 新接入时的隔离：RC001 与 RC003 共享 ATVV 服务 UUID，会和
    /// Chromecast 一样产生 mentions_rc003 的发现帧。已知 Rc001 既不能进入
    /// RC003 的预期地址集合（否则 D2 归属门永远等不到它的 token、RC003
    /// 原生 TV/Home/语音泄漏），也不能让「唯一候选」盲推继续生效。
    #[test]
    fn rc001_connection_is_excluded_from_rc003_expected_and_blocks_inference() {
        use crate::RemoteModel;
        let rc003 = 0x00C0_5D39_C2D9_DBu64;
        let rc001 = 0x00E8_5540_B1B7_6Bu64;
        let cast = 0x0000_4754_5145_A82Au64;

        // RC001 型号尚未读出（Unknown）：计入候选使预期数变成 2，Discovery
        // 不会命中「唯一候选」盲推分支。
        let unknown_phase = [
            (rc003, Some(RemoteModel::Rc003)),
            (rc001, Some(RemoteModel::Unknown)),
        ];
        assert_eq!(
            expected_rc003_addresses_from(&unknown_phase),
            vec![address_bytes_from_u64(rc003), address_bytes_from_u64(rc001)],
            "型号未知时保留候选，避免把 RC001 的连接误当成唯一 RC003 盲推"
        );

        // RC001 型号读出后：从 RC003 预期集合剔除（D2 归属门可恢复），但
        // 它仍与 RC003 共享 ATVV，必须继续关闭盲推。
        let known_phase = [
            (rc003, Some(RemoteModel::Rc003)),
            (rc001, Some(RemoteModel::Rc001)),
        ];
        assert_eq!(
            expected_rc003_addresses_from(&known_phase),
            vec![address_bytes_from_u64(rc003)],
            "RC001 不得作为 RC003 的 ETW 归属目标"
        );
        assert!(
            !rc003_inference_allowed_from(&[Some(RemoteModel::Rc003), Some(RemoteModel::Rc001)]),
            "RC001 在场时必须关闭唯一候选盲推"
        );
        assert!(!rc003_inference_allowed_from(&[
            Some(RemoteModel::Rc003),
            Some(RemoteModel::Chromecast)
        ]));
        assert!(rc003_inference_allowed_from(&[Some(RemoteModel::Rc003)]));
        assert!(rc003_inference_allowed_from(&[
            Some(RemoteModel::Rc003),
            Some(RemoteModel::Unknown)
        ]));

        // 两支 RC003 仍各自保留预期地址，归属门与双小米配对不受影响。
        let two_rc003 = address_bytes_from_u64(rc003);
        let other_rc003 = address_bytes_from_u64(rc001);
        let entries = [
            (rc003, Some(RemoteModel::Rc003)),
            (rc001, Some(RemoteModel::Rc003)),
            (cast, Some(RemoteModel::Chromecast)),
        ];
        assert_eq!(
            expected_rc003_addresses_from(&entries),
            vec![two_rc003, other_rc003]
        );
    }

    #[test]
    fn d2_rebind_model_gate_fails_open_for_non_rc003_remotes() {
        use crate::RemoteModel;
        assert!(d2_rebind_model_allows(None));
        assert!(d2_rebind_model_allows(Some(RemoteModel::Rc003)));
        assert!(!d2_rebind_model_allows(Some(RemoteModel::Rc001)));
        assert!(!d2_rebind_model_allows(Some(RemoteModel::Chromecast)));
        assert!(!d2_rebind_model_allows(Some(RemoteModel::Unknown)));
    }

    #[test]
    fn chromecast_discovery_does_not_steal_xiaomi_token_when_inference_disabled() {
        let xiaomi = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        let expected = [xiaomi];
        let mut set = BindingSet::default();
        // 共存的 Chromecast 连接发出 mentions_rc003 的 ATT 发现帧：不得盲推小米 token。
        set.observe_discovery_with_inference(0x0200, &expected, true, false);
        assert!(set.token_for(0x0200).is_none());
        // CastDiscovery 到达后释放该连接此前占用的 RC003 状态/token。
        assert!(set.forget_cast_connection(0x0200).is_some());
        assert!(!set.is_bound(0x0200));
        // 真正的小米连接先绑定句柄但无 token；归因探测/原始 token 才能精确绑定。
        set.observe_discovery_with_inference(0x0300, &expected, true, false);
        assert!(set.token_for(0x0300).is_none());
        assert!(set.bind_probed_address(0x0300, 0x00C0_5D39_C2D9_DB, &expected));
        assert_eq!(set.token_for(0x0300).as_deref(), Some("c05d39c2d9db"));
        // 已证明是 Chromecast 的连接不影响小米权威绑定。
        assert!(set.forget_cast_connection(0x0200).is_none());
        assert_eq!(set.token_for(0x0300).as_deref(), Some("c05d39c2d9db"));
    }

    #[test]
    fn hci_disconnect_cause_tokens_are_stable_english() {
        // 0x08 = 主机监督超时；0x13 = 对端（遥控器）主动断开；0x16 = 本机主动断开。
        assert_eq!(hci_disconnect_cause_label(Some(0x08)), "connection_timeout");
        assert_eq!(
            hci_disconnect_cause_label(Some(0x13)),
            "remote_user_terminated"
        );
        assert_eq!(
            hci_disconnect_cause_label(Some(0x16)),
            "local_host_terminated"
        );
        assert_eq!(hci_disconnect_cause_label(Some(0x15)), "remote_power_off");
        assert_eq!(hci_disconnect_cause_label(Some(0xFE)), "other");
        assert_eq!(hci_disconnect_cause_label(None), "unknown");
    }

    /// 多遥控器（2026-12-24）：每连接独立绑定——两支 RC003 同时在线时各自
    /// 绑定、各自跟踪键态；断开一支只释放它自己的边沿与来源，另一支仍可派发。
    #[test]
    fn binding_set_binds_two_connections_independently_and_releases_one() {
        let mut set = BindingSet::default();
        let target_a = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        let target_b = address_bytes_from_u64(0x00E8_5540_B1B7_6Bu64);
        let expected = [target_a, target_b];
        set.observe_connection_complete(0x0200, &target_a, &expected);
        set.observe_connection_complete(0x0300, &target_b, &expected);
        assert!(set.any_bound());
        assert!(set.is_dispatch_ready());
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
        assert_eq!(set.token_for(0x0300).as_deref(), Some("e85540b1b76b"));

        // 两个连接各自产生边沿（独立 tracker）——同时按住同一键互不影响。
        let a = set.observe_notification(0x0200, false, &[0x00F1]).unwrap();
        let b = set.observe_notification(0x0300, false, &[0x00F1]).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(b.len(), 1);

        // 断开 A：只释放 A 的按住与绑定；B 仍就绪。
        let (released, token) = set.forget_connection(0x0200).expect("A bound");
        assert_eq!(token.as_deref(), Some("c05d39c2d9db"));
        assert_eq!(released.len(), 1);
        assert!(set.is_dispatch_ready(), "B 仍应保持可派发");
        assert_eq!(set.token_for(0x0200), None);
        // B 解除按住照常产生 UP。
        let b_up = set.observe_notification(0x0300, false, &[]).unwrap();
        assert_eq!(b_up.len(), 1);
        assert!(!b_up[0].down);
    }

    /// 真机缺陷（2026-12-24）：小米连接早于 ETW 会话建立（无 ConnectionComplete），
    /// Discovery 绑定后必须仍能解析设备 token —— 否则 ETW 边沿落入无设备通道，
    /// 读到被上次保存覆盖的全局映射（真机：小米 Home 打开微信而非无线麦）。
    #[test]
    fn binding_set_discovery_without_connection_complete_keeps_device_token() {
        let mut set = BindingSet::default();
        let xiaomi = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        set.observe_discovery(0x0200, &[xiaomi], true);
        assert!(set.is_dispatch_ready());
        assert_eq!(
            set.token_for(0x0200).as_deref(),
            Some("c05d39c2d9db"),
            "Discovery 绑定的连接必须带预期地址 token"
        );
        // 有真实地址后仍按真实地址（覆盖推断值）。
        let xiaomi_other_form = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        set.observe_connection_complete(0x0200, &xiaomi_other_form, &[xiaomi]);
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
    }

    /// 多支预期候选且连接地址未知时不得把 Discovery 猜成某个地址的 token。
    #[test]
    fn binding_set_discovery_with_multiple_expected_does_not_guess_device_token() {
        let mut set = BindingSet::default();
        let xiaomi = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        let chromecast = address_bytes_from_u64(0x0000_4754_5145_A82Au64);
        set.observe_discovery(0x0200, &[chromecast, xiaomi], true);
        assert!(set.is_dispatch_ready());
        assert_eq!(
            set.token_for(0x0200),
            None,
            "多候选时不得把连接 token 猜成某个预期地址"
        );
        // 真地址到达后恢复正常 token。
        set.observe_connection_complete(0x0200, &xiaomi, &[chromecast, xiaomi]);
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
    }

    /// 多支小米同时在线、连接早于 ETW 会话建立（无 ConnectionComplete）时，
    /// Discovery 不猜 token；随后同一次按压的 Raw Input 精确 token 必须能把该
    /// 连接绑定到自己的设备，且不支持把同一 token 分给两个连接。
    #[test]
    fn binding_set_binds_multi_xiaomi_connection_from_raw_input_token() {
        let mut set = BindingSet::default();
        let expected = [
            address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64),
            address_bytes_from_u64(0x00E8_5540_B1B7_6Bu64),
        ];
        set.observe_discovery(0x0200, &expected, true);
        set.observe_discovery(0x0300, &expected, true);
        assert_eq!(set.token_for(0x0200), None);
        assert_eq!(set.token_for(0x0300), None);

        assert!(!set.bind_raw_token(0x0200, "001122334455", &expected));
        assert!(set.bind_raw_token(0x0200, "c05d39c2d9db", &expected));
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
        assert_eq!(
            set.token_for(0x0300),
            None,
            "另一支不得共享已被占用的 token"
        );
        assert!(set.bind_raw_token(0x0300, "E85540B1B76B", &expected));
        assert_eq!(set.token_for(0x0300).as_deref(), Some("e85540b1b76b"));

        // 重绑同一 token 到新连接：旧连接失去该 token，不会两路共用同一映射。
        assert!(set.bind_raw_token(0x0400, "c05d39c2d9db", &expected));
        assert_eq!(set.token_for(0x0400).as_deref(), Some("c05d39c2d9db"));
        assert_eq!(set.token_for(0x0200), None);

        // 真实地址到达后覆盖推断值；断开只清该连接。
        set.observe_connection_complete(0x0400, &expected[0], &expected);
        assert_eq!(set.token_for(0x0400).as_deref(), Some("c05d39c2d9db"));
        set.forget_connection(0x0400);
        assert_eq!(set.token_for(0x0400), None);
    }

    /// 2.0.31 真机缺陷：新小米遥控器连接时旧预期地址尚未扩充，第二条连接
    /// 不得抢走第一条连接的 token；预期扩充后唯一配对补齐新连接。
    #[test]
    fn binding_set_does_not_steal_single_expected_token_and_pairs_new_connection() {
        let mut set = BindingSet::default();
        let first = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        let second = address_bytes_from_u64(0x00E8_5540_B1B7_6Bu64);
        set.observe_discovery(0x0200, &[first], true);
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
        // 新连接在预期列表还没发布新地址前到达：不得复用旧地址 token。
        set.observe_discovery(0x0300, &[first], true);
        assert_eq!(set.token_for(0x0300), None);

        let expected = [first, second];
        let pairs = set.pair_unique_unassigned(&expected);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, 0x0300);
        assert_eq!(set.token_for(0x0300).as_deref(), Some("e85540b1b76b"));
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
        assert!(multi_remote_attribution_ready(&set, &expected));
    }

    #[test]
    fn binding_set_probe_binds_only_unattributed_connection() {
        let mut set = BindingSet::default();
        let first = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        let second = address_bytes_from_u64(0x00E8_5540_B1B7_6Bu64);
        let expected = [first, second];
        set.observe_discovery(0x0200, &expected, true);
        set.observe_discovery(0x0300, &expected, true);
        assert!(set.bind_probed_address(0x0200, 0x00C0_5D39_C2D9_DB, &expected));
        assert_eq!(set.token_for(0x0200).as_deref(), Some("c05d39c2d9db"));
        assert!(
            !set.bind_probed_address(0x0200, 0x00E8_5540_B1B7_6B, &expected),
            "已有 token 的连接不得被探测覆盖"
        );
        assert!(set.bind_probed_address(0x0300, 0x00E8_5540_B1B7_6B, &expected));
        assert!(multi_remote_attribution_ready(&set, &expected));
    }

    #[test]
    fn unattributed_etw_edges_are_skipped_only_when_multiple_remotes_expected() {
        assert!(!etw_device_missing_in_multi_remote(None, 0));
        assert!(!etw_device_missing_in_multi_remote(None, 1));
        assert!(etw_device_missing_in_multi_remote(None, 2));
        assert!(!etw_device_missing_in_multi_remote(Some("c05d39c2d9db"), 2));
    }

    #[test]
    fn multi_remote_etw_takeover_waits_until_every_expected_connection_is_attributed() {
        let mut set = BindingSet::default();
        let expected = [
            address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64),
            address_bytes_from_u64(0x00E8_5540_B1B7_6Bu64),
        ];
        assert!(multi_remote_attribution_ready(&set, &expected[..1]));
        assert!(!multi_remote_attribution_ready(&set, &expected));

        set.observe_discovery(0x0200, &expected, true);
        set.observe_discovery(0x0300, &expected, true);
        assert!(!multi_remote_attribution_ready(&set, &expected));

        assert!(set.bind_raw_token(0x0200, "c05d39c2d9db", &expected));
        assert!(
            !multi_remote_attribution_ready(&set, &expected),
            "只归属一支时仍不得接管（D2 改绑会让另一支改绑后无法归因）"
        );
        assert!(set.bind_raw_token(0x0300, "e85540b1b76b", &expected));
        assert!(multi_remote_attribution_ready(&set, &expected));
    }

    /// 多遥控器：已知非目标连接的发现/通知不绑定、不派发（防误绑）。
    #[test]
    fn binding_set_ignores_non_target_connection_discovery() {
        let mut set = BindingSet::default();
        let target = address_bytes_from_u64(0x00C0_5D39_C2D9_DBu64);
        let other = address_bytes_from_u64(0x0011_2233_4455_66u64);
        let expected = [target];
        set.observe_connection_complete(0x0200, &other, &expected);
        assert!(!set.any_bound());
        set.observe_discovery(0x0200, &expected, true);
        assert!(!set.any_bound(), "已知非目标连接的发现不得建立绑定");
        set.observe_connection_complete(0x0300, &target, &expected);
        assert!(set.is_dispatch_ready());
        assert!(set.observe_notification(0x0200, false, &[0x00F1]).is_none());
    }

    /// 多遥控器真机缺陷（2026-12-24）：连接早于 ETW 会话建立时收不到
    /// ConnectionComplete，Chromecast 边沿曾因设备 token 缺失落进旧全局
    /// 小米映射（按 Back 触发 Backspace）。回退必须找到在线 Chromecast 地址。
    #[test]
    fn cast_fallback_token_resolves_live_chromecast_address() {
        let cast_addr = 0x0000_4754_5145_A82Au64;
        let xiaomi_addr = 0x00C0_5D39_C2D9_DBu64;
        let live = vec![
            (xiaomi_addr, crate::RemoteModel::Rc003),
            (cast_addr, crate::RemoteModel::Chromecast),
        ];
        let model_for = |address: u64| {
            live.iter()
                .find(|(candidate, _)| *candidate == address)
                .map(|(_, model)| *model)
        };
        assert_eq!(
            cast_fallback_token_from(Some(xiaomi_addr), model_for, &live).as_deref(),
            Some("47545145a82a"),
            "活动设备是小米时仍应回落到在线的 Chromecast token"
        );
        assert_eq!(
            cast_fallback_token_from(Some(cast_addr), model_for, &live).as_deref(),
            Some("47545145a82a"),
            "活动设备就是 Chromecast 时直接用活动地址"
        );
        assert_eq!(
            cast_fallback_token_from(
                Some(xiaomi_addr),
                model_for,
                &[(xiaomi_addr, crate::RemoteModel::Rc003)],
            ),
            None,
            "没有在线 Chromecast 时不得回退小米设备"
        );
    }

    /// Chromecast 边沿必须带设备 token：无 token 时宁可跳过，也不能落入
    /// 无设备（旧全局小米映射）通道执行错误动作。
    #[test]
    fn cast_edges_require_device_token_and_never_use_legacy_lane() {
        let (sender, receiver) = mpsc::channel();
        send_cast_edges(
            &[ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true,
            }],
            &sender,
            None,
        );
        assert!(
            receiver.try_recv().is_err(),
            "无设备 token 的 Chromecast 边沿不得落入旧全局通道"
        );
        send_cast_edges(
            &[ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true,
            }],
            &sender,
            Some("47545145a82a"),
        );
        match receiver.try_recv().expect("带设备 token 的边沿应派发") {
            EngineMessage::SourceEdgeFrom { device, edge, .. } => {
                assert_eq!(device, "47545145a82a");
                assert_eq!(edge.button, RemoteButton::Back);
                assert!(edge.is_pressed);
            }
            _ => panic!("expected SourceEdgeFrom"),
        }
    }

    fn cast_candidate(token: &str, hardware: Option<&str>, live: bool) -> CastTokenCandidate {
        CastTokenCandidate {
            token: token.to_owned(),
            hardware: hardware.map(str::to_owned),
            live,
        }
    }

    #[test]
    fn resolve_cast_token_does_not_guess_over_offline_a3() {
        let old_a3 = "704f082216c3";
        let new_a3 = "2ca7743e2477";
        let a0 = "47545145a82a";
        // 新款 A3 已记住但 GATT 暂未连上、硬件型号未知；旧款 A3 与 A0 在线。
        let candidates = vec![
            cast_candidate(old_a3, Some("A3"), true),
            cast_candidate(new_a3, None, false),
            cast_candidate(a0, Some("A0"), true),
        ];
        let empty = BTreeSet::new();
        assert_eq!(
            resolve_cast_token_from(&candidates, &empty, Some(1), None),
            None,
            "休眠的新款 A3 仍可能是按 1 字节报告的按下者，不能猜给唯一在线的旧款 A3"
        );
        assert_eq!(
            resolve_cast_token_from(&candidates, &empty, Some(8), None),
            None,
            "未知硬件型号的离线条目不能当已排除"
        );

        // 旧款 A3 已被 Raw Input 确认绑定后，剩下的候选唯一 → 可绑定新款 A3。
        let mut assigned = BTreeSet::new();
        assigned.insert(old_a3.to_owned());
        assert_eq!(
            resolve_cast_token_from(&candidates, &assigned, Some(1), None).as_deref(),
            Some(new_a3)
        );

        // 两支 A3 都在线且硬件型号已知、都未分配：仍歧义，不猜。
        let both_known = vec![
            cast_candidate(old_a3, Some("A3"), true),
            cast_candidate(new_a3, Some("A3"), true),
            cast_candidate(a0, Some("A0"), true),
        ];
        assert_eq!(
            resolve_cast_token_from(&both_known, &empty, Some(1), None),
            None
        );
        // 负载 8 字节优先 A0：A0 唯一 -> 绑定 A0。
        assert_eq!(
            resolve_cast_token_from(&both_known, &empty, Some(8), None).as_deref(),
            Some(a0)
        );
    }

    #[test]
    fn resolve_cast_token_single_a3_and_raw_token_paths() {
        let old_a3 = "704f082216c3";
        let a0 = "47545145a82a";
        let candidates = vec![
            cast_candidate(old_a3, Some("A3"), true),
            cast_candidate(a0, Some("A0"), true),
        ];
        let empty = BTreeSet::new();
        assert_eq!(
            resolve_cast_token_from(&candidates, &empty, Some(1), None).as_deref(),
            Some(old_a3),
            "只有一支 A3 时保持原有负载形态绑定行为"
        );
        assert_eq!(
            resolve_cast_token_from(&candidates, &empty, Some(1), Some(old_a3)).as_deref(),
            Some(old_a3),
            "Raw Input token 精确匹配在线候选"
        );
        assert_eq!(
            resolve_cast_token_from(&candidates, &empty, None, Some("ffffffffffff")),
            None,
            "Raw Input token 不在候选里不得绑定"
        );
    }

    #[test]
    fn claim_cast_token_displaces_duplicate_owner() {
        let token = "704f082216c3";
        let mut states: BTreeMap<u16, CastConnection> = BTreeMap::new();
        states.entry(512).or_default().token = Some(token.to_owned());
        states.entry(513).or_default().token = Some(token.to_owned());
        assert!(cast_token_claimed_by_other(&states, 512, token));
        let displaced = claim_cast_token(&mut states, 513, token);
        assert_eq!(displaced, vec![512]);
        assert_eq!(states.get(&512).and_then(|state| state.token.clone()), None);
        assert_eq!(
            states
                .get(&513)
                .and_then(|state| state.token.clone())
                .as_deref(),
            Some(token)
        );
        assert!(
            cast_token_claimed_by_other(&states, 512, token),
            "被解除的连接再次查询时仍能看到 token 已归另一连接"
        );
        assert!(!cast_token_claimed_by_other(&states, 513, token));
        // 一个连接独占 token 后，另一个连接的绑定不会释放它。
        assert!(claim_cast_token(&mut states, 514, "2ca7743e2477").is_empty());
        assert_eq!(
            states
                .get(&513)
                .and_then(|state| state.token.clone())
                .as_deref(),
            Some(token)
        );
    }
}
