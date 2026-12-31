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
use std::collections::BTreeSet;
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

fn raw_keyboard_recently_delivered(snapshot: &RawInputSnapshot, now: Instant) -> bool {
    snapshot
        .last_keyboard_report_at
        .is_some_and(|at| now.saturating_duration_since(at) < RAW_KEYBOARD_LIVENESS)
}

/// 普通键 ETW 派发安全门的逐边沿决策（纯逻辑，便于单元验证）。
#[derive(Debug, Default)]
struct OrdinaryGate {
    /// 已由 ETW 派发 DOWN、尚未派发配对 UP 的键。UP 按配对放行，不能按活性
    /// 瞬时值再判一次——按住中途原生窗口恢复时若吞掉 ETW 的 UP，引擎会留下
    /// 永远等不到释放的按下沿（粘键）。
    etw_held: BTreeSet<RemoteButton>,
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
        if down {
            if raw_live {
                return OrdinaryDecision::SkipRawLive;
            }
            self.etw_held.insert(button);
            OrdinaryDecision::Dispatch
        } else if self.etw_held.remove(&button) {
            OrdinaryDecision::Dispatch
        } else {
            OrdinaryDecision::SkipUnpaired
        }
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

/// 生产地址来源（Phase 3）：环境变量（门禁）优先，否则用应用正在用的那支
/// 遥控器（`remote_target`，随 BLE 会话发布/清除）。动态求值——BLE 会话
/// 通常晚于管线线程就绪。
fn current_expected_address() -> Option<[u8; 6]> {
    // Chromecast 连接不得交给 RC003 绑定：两者共享 ATVV 服务 UUID，绑定后
    // 会把 Chromecast 误当 RC003 并触发 D2 改绑。Chromecast 普通键走独立路径。
    if cast_model_active() {
        return None;
    }
    expected_address_from_env().or_else(|| crate::remote_target::get().map(address_bytes_from_u64))
}

fn cast_model_active() -> bool {
    crate::ble::active_remote_model() == Some(crate::RemoteModel::Chromecast)
}

fn send_cast_edges(edges: &[ButtonEdge], engine: &mpsc::Sender<EngineMessage>) {
    for edge in edges {
        crate::ble::gatt_note(format!(
            "cast_key edge button={:?} down={}",
            edge.button, edge.is_pressed
        ));
        let _ = engine.send(EngineMessage::SourceEdge {
            source: InputSource::Etw,
            edge: *edge,
            at: Instant::now(),
        });
    }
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
    atvv_control: Option<(u16, u16)>,
    key_report_handle: Option<(u16, u16)>,
    connection: u16,
    attribute: u16,
    payload: &[u8],
) -> CastNotificationClass {
    if atvv_control == Some((connection, attribute)) {
        return CastNotificationClass::SkipAtvvControl;
    }
    if key_report_handle == Some((connection, attribute)) || truncated {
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

/// 释放 Chromecast 按键来源：先补抬起边沿，再让引擎清掉 Etw 来源桶。
fn release_cast_source(
    tracker: &mut CastKeyTracker,
    bound: &mut Option<u16>,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
) {
    let edges = tracker.release_all();
    tracker.reset();
    *bound = None;
    send_cast_edges(&edges, engine);
    let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
    crate::ble::gatt_note(format!("cast_keys action=release reason={reason}"));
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
    let mut binding = BindingState::default();
    let mut ordinary_gate = OrdinaryGate::default();
    let mut trusted_runs: u32 = 0;
    let mut last_trusted_at: Option<Instant> = None;
    let mut etw_ready = false;
    let mut truncated_logged = false;
    let mut address_notice_logged = false;
    let probe = probe_enabled();
    let mut seen = (false, false); // discovery, key（门禁诊断）
                                   // Chromecast 普通键（ETW 厂商通知）状态：与 RC003 绑定互斥，按当前连接型号切换。
    let mut cast_tracker = CastKeyTracker::default();
    let mut cast_bound: Option<u16> = None;
    let mut cast_discoveries: BTreeSet<u16> = BTreeSet::new();
    let mut cast_connections: std::collections::BTreeMap<u16, [u8; 6]> =
        std::collections::BTreeMap::new();
    let mut cast_was_active = false;
    let mut cast_unsupported_logged: u64 = 0;
    let mut cast_unknown_logged: u64 = 0;
    let mut cast_truncated_logged = false;
    let mut cast_atvv_control: Option<(u16, u16)> = None;
    /// 已确认承载普通键报告的属性句柄（FW 26.0 的 1 字节短报告与 ATVV `[0x08]`
    /// 同形，按句柄角色区分：确认后该句柄上的 `[0x08]` 才按静音键处理）。
    let mut cast_key_report_handle: Option<(u16, u16)> = None;

    loop {
        let cast_active_now = cast_model_active();
        match receiver.recv_timeout(TICK) {
            Ok(PipelineEvent::Frame(EtwFrame::Discovery {
                connection,
                mentions_rc003,
            })) => {
                if cast_active_now {
                    // 同一连接上的 AB5E 发现：Chromecast 不进入 RC003 绑定。
                    continue;
                }
                if probe && !seen.0 {
                    seen.0 = true;
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=first_discovery conn={connection} mentions_rc003={mentions_rc003}"
                    ));
                }
                if mentions_rc003 {
                    let expected = current_expected_address();
                    let expected_fresh = expected.is_some()
                        && crate::remote_target::updated_recently(std::time::Duration::from_secs(
                            3,
                        ));
                    binding.observe_discovery_expected(connection, expected, expected_fresh);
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
                if cast_active_now {
                    if cast_bound.is_none() {
                        let matches_target = crate::remote_target::get()
                            .map(address_bytes_from_u64)
                            .is_some_and(|expected| expected == address);
                        if matches_target {
                            cast_bound = Some(connection);
                            crate::ble::gatt_note(format!(
                                "cast_keys action=bind conn={connection} source=address"
                            ));
                        }
                    }
                    continue;
                }
                // 地址动态求值：BLE 会话晚于管线就绪（生产由 remote_target 提供）。
                match current_expected_address() {
                    Some(expected) => {
                        binding.observe_connection_complete(connection, &address, &expected);
                    }
                    None => {
                        if !address_notice_logged {
                            address_notice_logged = true;
                            crate::ble::gatt_note(
                                "three_key_etw notice=no_expected_address reason=no_env_and_no_remote_target"
                                    .to_owned(),
                            );
                        }
                    }
                }
            }
            Ok(PipelineEvent::Frame(EtwFrame::KeyReport {
                connection,
                truncated,
                expected_value_len,
                usages,
            })) => {
                if cast_active_now {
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
                    send_edges(
                        &edges,
                        &engine,
                        owner_is_etw,
                        ordinary_requested,
                        &raw_input_snapshot,
                        &mut ordinary_gate,
                    );
                }
            }
            Ok(PipelineEvent::Frame(EtwFrame::CastDiscovery { connection })) => {
                if cast_active_now {
                    if cast_discoveries.insert(connection) {
                        crate::ble::gatt_note(format!(
                            "cast_keys notice=discovery conn={connection}"
                        ));
                    }
                    let expected = crate::remote_target::get().map(address_bytes_from_u64);
                    let preferred = expected.and_then(|expected| {
                        cast_connections.iter().find_map(|(candidate, address)| {
                            (*address == expected && cast_discoveries.contains(candidate))
                                .then_some(*candidate)
                        })
                    });
                    if cast_bound.is_none() || preferred == Some(connection) {
                        let next = preferred.unwrap_or(connection);
                        cast_bound = Some(next);
                        crate::ble::gatt_note(format!(
                            "cast_keys action=bind conn={next} source=discovery"
                        ));
                    }
                }
            }
            Ok(PipelineEvent::Frame(EtwFrame::CastNotification {
                connection,
                attribute,
                truncated,
                expected_value_len,
                payload,
            })) => {
                // 仅在 Chromecast 激活时处理；否则必须落到循环尾部的 owner/D2 状态更新，
                // 不能被其它 BLE 设备的小通知饿死。
                if cast_active_now {
                    'cast: {
                        // ATVV CONTROL 与按键通知共享小尺寸通道：识别出 AUDIO_START
                        // 的属性句柄后，该句柄上的通知全部跳过（语音链路本身走 WinRT）。
                        // FW 26.0 的 1 字节 `[0x08]` 与 ATVV 控制同形，未知名句柄时丢弃不猜。
                        match classify_cast_notification(
                            truncated,
                            cast_atvv_control,
                            cast_key_report_handle,
                            connection,
                            attribute,
                            &payload,
                        ) {
                            CastNotificationClass::SkipAtvvControl
                            | CastNotificationClass::SkipAmbiguous => break 'cast,
                            CastNotificationClass::AtvvControl => {
                                cast_atvv_control = Some((connection, attribute));
                                break 'cast;
                            }
                            CastNotificationClass::KeyReport => {}
                        }
                        if cast_bound.is_none() {
                            // 发现帧可能早于中继附着丢失；首个通知仍按当前型号兜底绑定。
                            cast_bound = Some(connection);
                            crate::ble::gatt_note(format!(
                                "cast_keys action=bind conn={connection} source=first_notification"
                            ));
                        }
                        if cast_bound != Some(connection) {
                            break 'cast;
                        }
                        if truncated {
                            if !cast_truncated_logged {
                                cast_truncated_logged = true;
                                crate::ble::gatt_note(format!(
                                    "cast_keys notice=truncated expected_len={expected_value_len} hint=EtwLogSensitiveData_requires_reboot"
                                ));
                            }
                            break 'cast;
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
                        let (notification, edges) = cast_tracker.edges_for(&payload);
                        // `[0x00, 0x00]` 同时是旧款 2 字节松开与 ATVV 关闭确认，不凭它标按键句柄；
                        // 其它可解码的按下/松开（含 FW 26.0 的 1 字节短包）确认该句柄为按键通道。
                        let marks_key_handle = matches!(
                            notification,
                            CastKeyNotification::Press(_) | CastKeyNotification::Release
                        ) && !matches!(payload.as_slice(), [0x00, 0x00]);
                        if marks_key_handle && cast_key_report_handle.is_none() {
                            cast_key_report_handle = Some((connection, attribute));
                            crate::ble::gatt_note(format!(
                                "cast_keys action=key_handle conn={connection} attr=0x{attribute:04X}"
                            ));
                        }
                        match notification {
                            CastKeyNotification::UnsupportedLayout { len } => {
                                cast_unsupported_logged = cast_unsupported_logged.saturating_add(1);
                                if cast_unsupported_logged == 1 || cast_unsupported_logged % 50 == 0
                                {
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
                        send_cast_edges(&edges, &engine);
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
                        binding.bound_handle().is_some(),
                        binding.is_dispatch_ready()
                    ));
                }
            }
            Ok(PipelineEvent::Loss(reason)) => {
                trusted_runs = 0;
                last_trusted_at = None;
                etw_ready = false;
                ordinary_gate.clear();
                if cast_active_now {
                    release_cast_source(&mut cast_tracker, &mut cast_bound, &engine, "stats_loss");
                } else {
                    handle_untrusted(
                        &mut binding,
                        &engine,
                        loss_reason_label(reason),
                        ordinary_requested,
                    );
                }
            }
            Ok(PipelineEvent::Disconnected { connection, reason }) => {
                cast_connections.remove(&connection);
                cast_discoveries.remove(&connection);
                if cast_atvv_control.is_some_and(|(conn, _)| conn == connection) {
                    cast_atvv_control = None;
                }
                if cast_key_report_handle.is_some_and(|(conn, _)| conn == connection) {
                    cast_key_report_handle = None;
                }
                if cast_bound == Some(connection) {
                    release_cast_source(
                        &mut cast_tracker,
                        &mut cast_bound,
                        &engine,
                        "hci_disconnected",
                    );
                }
                if cast_active_now {
                    continue;
                }
                binding.forget_connection(connection);
                if binding.bound_handle() == Some(connection) {
                    let reason_code =
                        reason.map_or_else(|| "none".to_owned(), |value| format!("0x{value:02X}"));
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=hci_disconnect conn={connection} hci_reason={reason_code} cause={}",
                        hci_disconnect_cause_label(reason),
                    ));
                    ordinary_gate.clear();
                    release_etw_full(
                        &mut binding,
                        &engine,
                        "hci_disconnected",
                        ordinary_requested,
                    );
                    trusted_runs = 0;
                    etw_ready = false;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if cast_active_now {
                    if cast_bound.is_none() {
                        let expected = crate::remote_target::get().map(address_bytes_from_u64);
                        if let Some(expected) = expected {
                            if let Some((connection, _)) = cast_connections
                                .iter()
                                .find(|(_, address)| **address == expected)
                            {
                                cast_bound = Some(*connection);
                                crate::ble::gatt_note(format!(
                                    "cast_keys action=bind conn={connection} source=reconcile"
                                ));
                            }
                        }
                    }
                } else {
                    // 切换遥控器时连接完成早于地址发布：按预期地址与观察到的
                    // 连接表对齐绑定（不依赖 discovery，避开采集器过滤窗口）。
                    let edges = binding.reconcile(current_expected_address());
                    if !edges.is_empty() {
                        send_edges(
                            &edges,
                            &engine,
                            owner.current() == ThreeKeyOwner::Etw,
                            ordinary_requested,
                            &raw_input_snapshot,
                            &mut ordinary_gate,
                        );
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }

        // 型号切换：Chromecast 与 RC003 共用 InputSource::Etw，切换时必须先
        // 释放旧来源，避免残留按住或把 Chromecast 误交给 RC003 绑定/D2。
        let cast_active = cast_model_active();
        if cast_active != cast_was_active {
            if cast_active {
                release_etw_full(
                    &mut binding,
                    &engine,
                    "model_switched_to_chromecast",
                    ordinary_requested,
                );
                ordinary_gate.clear();
                trusted_runs = 0;
                etw_ready = false;
                cast_tracker.reset();
                cast_bound = None;
                cast_discoveries.clear();
                cast_atvv_control = None;
                cast_key_report_handle = None;
                crate::ble::gatt_note("cast_keys action=activate model=chromecast".to_owned());
            } else {
                release_cast_source(
                    &mut cast_tracker,
                    &mut cast_bound,
                    &engine,
                    "model_switched_away",
                );
                cast_discoveries.clear();
                crate::ble::gatt_note("cast_keys action=deactivate model=chromecast".to_owned());
            }
            cast_was_active = cast_active;
        }

        // 不再因「应用侧 BLE 语音链路断开」释放绑定/所有权：语音键结束后应用
        // GATT 链路会断开（voice_attempt 后紧接 ble_disconnected），但 RC003 的
        // 系统 HOGP 链路仍在（同 connection 句柄上的 ETW 按键帧持续到达，真机
        // 门禁 2026-12-04 实测：语音键一按 owner 被误释放且永不恢复，三键失效）。
        // 真正的遥控器链路丢失由 BthPort Disconnected 帧（hci_disconnected）处理。

        // 绑定状态回写（attach 补偿据此外判）：每拍从当前绑定推导，
        // 覆盖绑定/释放/断连等全部路径，不依赖单独事件。
        bound.store(binding.bound_handle().is_some(), Ordering::Relaxed);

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
        etw_ready = !cast_active
            && trusted_runs >= TRUSTED_RUNS_TO_RECOVER
            && trusted_stats_fresh(last_trusted_at, now)
            && binding.is_dispatch_ready();
        let intent_on = intent.load(Ordering::Relaxed) && !cast_active;
        if let Some(transition) = owner.update(intent_on, true, etw_ready, binding.epoch()) {
            if transition.to != ThreeKeyOwner::Etw {
                ordinary_gate.clear();
            }
            apply_transition(&transition, &mut binding, &engine, ordinary_requested);
        }
        // D2 改绑只跟随 ETW 真正接管派发且敏感日志配置已生效；未接管或未生效时
        // 让采集器保持/恢复原生键盘，避免改绑态下断键。
        publish_d2_rebind_allowed(&d2_rebind_allowed, owner.current(), etw_sensitive_ready);
    }
    if cast_was_active {
        release_cast_source(
            &mut cast_tracker,
            &mut cast_bound,
            &engine,
            "pipeline_stopped",
        );
    }
    release_etw_full(
        &mut binding,
        &engine,
        "pipeline_stopped",
        ordinary_requested,
    );
    publish_d2_rebind_allowed(&d2_rebind_allowed, ThreeKeyOwner::Disabled, false);
}

/// 把绑定边沿送入映射引擎；8 个原生效果键先过 [`OrdinaryGate`]。
fn send_edges(
    edges: &[KeyEdge],
    engine: &mpsc::Sender<EngineMessage>,
    source_ready: bool,
    ordinary_requested: bool,
    raw_input_snapshot: &Arc<Mutex<RawInputSnapshot>>,
    ordinary_gate: &mut OrdinaryGate,
) {
    if !source_ready {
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
        if ordinary_requested && is_etw_ordinary_gated(button) {
            let (raw_live, raw_age_ms, phase, matched) = raw_input_snapshot
                .lock()
                .map(|snapshot| {
                    let now = Instant::now();
                    (
                        raw_keyboard_recently_delivered(&snapshot, now),
                        snapshot
                            .last_keyboard_report_at
                            .map(|at| now.saturating_duration_since(at).as_millis()),
                        format!("{:?}", snapshot.phase),
                        snapshot.matched_device_count,
                    )
                })
                // 快照锁中毒按"原生未交付"处理：宁可 ETW 派发（fail-open），
                // 不把按键判死。
                .unwrap_or((false, None, "unknown".to_owned(), 0));
            match ordinary_gate.decide(button, edge.down, raw_live) {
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
        let _ = engine.send(EngineMessage::SourceEdge {
            source: InputSource::Etw,
            edge: crate::raw_input::ButtonEdge {
                button,
                is_pressed: edge.down,
            },
            at,
        });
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

/// 全量释放（断连/管线停止）：解绑并收尾；重连后需重新发现绑定。
fn release_etw_full(
    binding: &mut BindingState,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
    ordinary_requested: bool,
) {
    let edges = binding.release();
    send_release_edges(&edges, engine, ordinary_requested);
    let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
    binding.mark_recovering();
    crate::ble::gatt_note(format!("three_key_etw action=release reason={reason}"));
}

/// 链路仍在的失效（统计丢失/owner 回退）：保留绑定，只收尾已派发的手势，
/// 随后进入基线窗口（§5.8：恢复后的首份报告只建基线，不重放 DOWN）。
fn release_etw_keep_binding(
    binding: &mut BindingState,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
    ordinary_requested: bool,
) {
    let edges = binding.release_held_keep_binding();
    send_release_edges(&edges, engine, ordinary_requested);
    let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
    binding.mark_recovering();
    crate::ble::gatt_note(format!("three_key_etw action=release reason={reason}"));
}

fn send_release_edges(
    edges: &[KeyEdge],
    engine: &mpsc::Sender<EngineMessage>,
    ordinary_requested: bool,
) {
    let at = Instant::now();
    for edge in edges {
        if edge.down {
            continue;
        }
        let Some(button) = etw_button_for_usage(edge.usage, ordinary_requested) else {
            continue;
        };
        let _ = engine.send(EngineMessage::SourceEdge {
            source: InputSource::Etw,
            edge: crate::raw_input::ButtonEdge {
                button,
                is_pressed: false,
            },
            at,
        });
    }
}

fn handle_untrusted(
    binding: &mut BindingState,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &str,
    ordinary_requested: bool,
) {
    release_etw_keep_binding(binding, engine, "loss_detected", ordinary_requested);
    crate::ble::gatt_note(format!("three_key_etw untrusted reason={reason}"));
}

fn apply_transition(
    transition: &OwnerTransition,
    binding: &mut BindingState,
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
            classify_cast_notification(false, None, None, 0x0046, 0x0046, &[0x0A]),
            Class::KeyReport
        );
        // 未知名句柄上的 [0x08] 同时可能是 ATVV 控制：丢弃且不标角色。
        assert_eq!(
            classify_cast_notification(false, None, None, 0x0046, 0x0046, &[0x08]),
            Class::SkipAmbiguous
        );
        // 已确认的按键句柄上 [0x08] 就是静音键。
        assert_eq!(
            classify_cast_notification(
                false,
                None,
                Some((0x0046, 0x0046)),
                0x0046,
                0x0046,
                &[0x08]
            ),
            Class::KeyReport
        );
        // 已确认的 ATVV 控制句柄上所有通知都跳过。
        assert_eq!(
            classify_cast_notification(
                false,
                Some((0x0046, 0x002F)),
                Some((0x0046, 0x0046)),
                0x0046,
                0x002F,
                &[0x04, 0x03, 0x02, 0x06]
            ),
            Class::SkipAtvvControl
        );
        // 未知名句柄上的多字节 ATVV 控制形态：标记控制句柄。
        assert_eq!(
            classify_cast_notification(
                false,
                None,
                None,
                0x0046,
                0x002F,
                &[0x04, 0x03, 0x02, 0x06]
            ),
            Class::AtvvControl
        );
        assert_eq!(
            classify_cast_notification(false, None, None, 0x0046, 0x002F, &[0x00, 0x02]),
            Class::AtvvControl
        );
        // 旧固件 2 字节按键不受 [0x08] 歧义影响。
        assert_eq!(
            classify_cast_notification(false, None, None, 0x0046, 0x003A, &[0x0D, 0x00]),
            Class::KeyReport
        );
        assert_eq!(
            classify_cast_notification(false, None, None, 0x0046, 0x003A, &[0x08, 0x00]),
            Class::KeyReport
        );
        // 截断通知不凭空负载判 ATVV，交后续截断日志路径。
        assert_eq!(
            classify_cast_notification(true, None, None, 0x0046, 0x0046, &[]),
            Class::KeyReport
        );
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
        let (sender, receiver) = mpsc::channel();
        send_edges(edges, &sender, true, true, snapshot, gate);
        let mut dispatched = Vec::new();
        while let Ok(message) = receiver.try_recv() {
            if let EngineMessage::SourceEdge {
                source: InputSource::Etw,
                edge,
                ..
            } = message
            {
                dispatched.push((edge.button, edge.is_pressed));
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
}
