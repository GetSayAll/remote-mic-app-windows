//! RC003 三键 ETW 派发管线（Phase 2 Stage 2，§5.6/§5.8/§5.10）。
//!
//! 本管线把 `bthport_etw` 的采集帧接到映射引擎：
//! - 绑定/歧义/脱敏 → 不派发（fail-closed）；
//! - 边沿带 `InputSource::Etw` 进入引擎；
//! - 统计丢失/断连/关开关 → `ReleaseSource(Etw)` + 恢复基线（不重放 DOWN）；
//! - §5.10 owner 选举：全按键开关为意图，ETW 就绪才接管，否则 legacy 继续。
//!
//! **承载边界（§5.6）**：ETW 实时会话需要管理员；当前为开发/验证形态——
//! 进程内会话由 `SAYALL_RC003_ETW=1` 显式开启（应用需以管理员运行）。
//! 生产承载（独立授权的采集助手 + 管道）另行接线；本管线代码不假设运行位置。

use crate::bthport_etw::{
    button_for_usage, BindingState, EtwFrame, EtwSession, KeyEdge, LossDetector, LossVerdict,
    USAGE_VOICE_F5,
};
use crate::button_mapping::EngineMessage;
use crate::raw_input::InputSource;
use crate::ConnectionPhase;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 显式开启门禁（开发/验证形态；生产由设置与采集助手替代）。
pub const ENV_GATE: &str = "SAYALL_RC003_ETW";

const FRAME_QUEUE: usize = 4096;
const TICK: Duration = Duration::from_millis(200);
const STATS_EVERY_TICKS: u32 = 5; // 约 1s 采样一次会话统计
const TRUSTED_RUNS_TO_RECOVER: u32 = 2;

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

struct FrameSinkState {
    sender: SyncSender<EtwFrame>,
    overflowed: AtomicBool,
}

/// 按环境门禁启动管线；未开启/无权限时静默返回 `false`（行为与现状一致）。
pub(crate) fn spawn_from_env(
    intent: Arc<AtomicBool>,
    bridge: Arc<crate::rc003_bridge::Rc003Bridge>,
    engine: mpsc::Sender<EngineMessage>,
    ble_state: Arc<Mutex<crate::ConnectionSnapshot>>,
) -> bool {
    if std::env::var(ENV_GATE).ok().as_deref() != Some("1") {
        return false;
    }
    let (sender, receiver) = mpsc::sync_channel::<EtwFrame>(FRAME_QUEUE);
    let sink_state = Arc::new(FrameSinkState {
        sender,
        overflowed: AtomicBool::new(false),
    });
    let sink = Arc::clone(&sink_state);
    let session =
        match EtwSession::start(Arc::new(move |frame| match sink.sender.try_send(frame) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                sink.overflowed.store(true, Ordering::Relaxed);
            }
        })) {
            Ok(session) => session,
            Err(error) => {
                crate::ble::gatt_note(format!(
                    "three_key_etw result=err reason=start_failed detail={error:?}"
                ));
                return false;
            }
        };
    crate::ble::gatt_note("three_key_etw result=started mode=in_process".to_owned());
    let _ = std::thread::Builder::new()
        .name("rc003-etw-pipeline".to_owned())
        .spawn(move || {
            run_pipeline(
                receiver, sink_state, intent, bridge, engine, ble_state, session,
            );
        });
    true
}

fn run_pipeline(
    receiver: mpsc::Receiver<EtwFrame>,
    sink_state: Arc<FrameSinkState>,
    intent: Arc<AtomicBool>,
    bridge: Arc<crate::rc003_bridge::Rc003Bridge>,
    engine: mpsc::Sender<EngineMessage>,
    ble_state: Arc<Mutex<crate::ConnectionSnapshot>>,
    session: EtwSession,
) {
    let mut owner = OwnerTracker::default();
    let mut binding = BindingState::default();
    let mut loss = LossDetector::default();
    let mut trusted_runs: u32 = 0;
    let mut stats_tick: u32 = 0;
    let mut etw_ready = false;
    let mut was_ble_ready = false;
    let mut truncated_logged = false;

    let send_edges =
        |edges: &[KeyEdge], engine: &mpsc::Sender<EngineMessage>, source_ready: bool| {
            if !source_ready {
                return;
            }
            for edge in edges {
                if edge.usage == USAGE_VOICE_F5 {
                    // 语音键：Phase 2 只留痕，由语音会话链路处理。
                    crate::ble::gatt_note(format!(
                        "voice_key_etw seen={}",
                        if edge.down { "down" } else { "up" }
                    ));
                    continue;
                }
                let Some(button) = button_for_usage(edge.usage) else {
                    continue;
                };
                let _ = engine.send(EngineMessage::SourceEdge {
                    source: InputSource::Etw,
                    edge: crate::raw_input::ButtonEdge {
                        button,
                        is_pressed: edge.down,
                    },
                });
            }
        };

    loop {
        match receiver.recv_timeout(TICK) {
            Ok(EtwFrame::Discovery {
                connection,
                mentions_rc003,
            }) => {
                if mentions_rc003 {
                    binding.observe_discovery(connection);
                }
            }
            Ok(EtwFrame::KeyReport {
                connection,
                truncated,
                expected_value_len,
                usages,
            }) => {
                if truncated && !truncated_logged {
                    truncated_logged = true;
                    crate::ble::gatt_note(format!(
                        "three_key_etw notice=truncated expected_len={expected_value_len} hint=EtwLogSensitiveData_requires_reboot"
                    ));
                }
                let edges = binding.observe_notification(connection, truncated, &usages);
                if let Some(edges) = edges {
                    let owner_is_etw = owner.current() == ThreeKeyOwner::Etw;
                    send_edges(&edges, &engine, owner_is_etw);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        // 队列溢出 = 事件丢失（fail-closed，按不可信处理）。
        if sink_state.overflowed.swap(false, Ordering::Relaxed) {
            handle_untrusted(&mut binding, &engine, "queue_overflow");
            trusted_runs = 0;
            etw_ready = false;
        }

        // BLE 链路断开：解绑并收尾 ETW 手势（恢复后首份报告只建基线）。
        let ble_ready = {
            let snapshot = ble_state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            snapshot.phase == ConnectionPhase::Ready
        };
        if was_ble_ready && !ble_ready {
            release_etw_full(&mut binding, &engine, "ble_disconnected");
            etw_ready = false;
        }
        was_ble_ready = ble_ready;

        // 统计丢失判定（§5.8）。
        stats_tick += 1;
        if stats_tick >= STATS_EVERY_TICKS {
            stats_tick = 0;
            match loss.observe(session.stats()) {
                LossVerdict::Trusted => {
                    trusted_runs = trusted_runs.saturating_add(1);
                    if trusted_runs >= TRUSTED_RUNS_TO_RECOVER {
                        etw_ready = binding.is_dispatch_ready();
                    }
                }
                LossVerdict::Untrusted(reason) => {
                    trusted_runs = 0;
                    etw_ready = false;
                    handle_untrusted(&mut binding, &engine, loss_reason_label(reason));
                }
                LossVerdict::NoBaseline => {
                    etw_ready = false;
                }
            }
        }

        // §5.10 owner 选举（意图 = 全按键开关；ETW 就绪才接管）。
        let intent_on = intent.load(Ordering::Relaxed);
        if let Some(transition) = owner.update(intent_on, true, etw_ready, binding.epoch()) {
            apply_transition(&transition, &mut binding, &bridge, &engine);
        }
    }
    release_etw_full(&mut binding, &engine, "pipeline_stopped");
    session.stop();
}

fn loss_reason_label(reason: crate::bthport_etw::LossReason) -> &'static str {
    use crate::bthport_etw::LossReason;
    match reason {
        LossReason::EventsLost => "events_lost",
        LossReason::BuffersLost => "buffers_lost",
        LossReason::QueryFailed => "stats_query_failed",
    }
}

/// 全量释放（断连/管线停止）：解绑并收尾；重连后需重新发现绑定。
fn release_etw_full(
    binding: &mut BindingState,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &'static str,
) {
    let edges = binding.release();
    send_release_edges(&edges, engine);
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
) {
    let edges = binding.release_held_keep_binding();
    send_release_edges(&edges, engine);
    let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Etw));
    binding.mark_recovering();
    crate::ble::gatt_note(format!("three_key_etw action=release reason={reason}"));
}

fn send_release_edges(edges: &[KeyEdge], engine: &mpsc::Sender<EngineMessage>) {
    for edge in edges {
        if edge.down {
            continue;
        }
        let Some(button) = button_for_usage(edge.usage) else {
            continue;
        };
        let _ = engine.send(EngineMessage::SourceEdge {
            source: InputSource::Etw,
            edge: crate::raw_input::ButtonEdge {
                button,
                is_pressed: false,
            },
        });
    }
}

fn handle_untrusted(
    binding: &mut BindingState,
    engine: &mpsc::Sender<EngineMessage>,
    reason: &str,
) {
    release_etw_keep_binding(binding, engine, "loss_detected");
    crate::ble::gatt_note(format!("three_key_etw untrusted reason={reason}"));
}

fn apply_transition(
    transition: &OwnerTransition,
    binding: &mut BindingState,
    bridge: &crate::rc003_bridge::Rc003Bridge,
    engine: &mpsc::Sender<EngineMessage>,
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
            // 旧 owner 先收尾：停止 legacy 三键转发并释放它持有的手势。
            bridge.set_three_key_forwarding(false);
            let _ = engine.send(EngineMessage::ReleaseSource(InputSource::Legacy));
        }
        ThreeKeyOwner::Legacy => {
            release_etw_keep_binding(binding, engine, "owner_legacy");
            bridge.set_three_key_forwarding(true);
        }
        ThreeKeyOwner::Disabled => {
            release_etw_keep_binding(binding, engine, "owner_disabled");
            bridge.set_three_key_forwarding(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_election_follows_intent_and_readiness() {
        assert_eq!(elect_owner(false, true, true), ThreeKeyOwner::Disabled);
        assert_eq!(elect_owner(true, true, true), ThreeKeyOwner::Etw);
        assert_eq!(elect_owner(true, true, false), ThreeKeyOwner::Legacy);
        assert_eq!(elect_owner(true, false, true), ThreeKeyOwner::Legacy);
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
}
