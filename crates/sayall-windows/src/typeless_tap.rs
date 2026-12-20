//! Typeless「点按」语音会话状态机（2026-11-28）。
//!
//! 背景：Typeless Windows v2.13.0 的「口述」默认开始键是
//! **Left Alt + Z**，结束键是主要快捷键 **Right Alt**；用户在设置页把
//! “语音输入”改为 **Right Alt** 后，开始与结束都可用同一个键。
//! 2026-11-28 本机已按后者完成配置（用户操作），产品路径固定使用
//! **两次 Right Alt 点按**。交互是「按一下开始、再按一下结束」，与语音输入工具 /
//! 微信 / Vokie 的「按住说话」不同。遥控器语音键仍然只有按下开始、松开
//! 结束的生命周期；本模块把它翻译成两次独立的点按：
//!
//! 1. 按下约 150 ms 后发第一次点按（Right Alt，按住 120 ms 再抬起）；
//! 2. 点按完成前的音频先放进 pre-roll，**第一次点按成功后**才送进
//!    CABLE，避免 Typeless 还没开始录音就丢开头；
//! 3. 松手后先排空 CABLE 音频，再发第二次点按（Right Alt），避免尾音被截断。
//!
//! 所有步骤都以 [`TypelessTapStep`] 返回给 `ble` 工作线程执行。本模块
//! 只做时序与状态判定，不碰 Win32 / WASAPI，因此可以在任意平台单测。
//!
//! 失败与恢复口径：
//! - 第一次点按失败：Typeless 没开始，直接由调用方中止会话，不补第二次；
//! - 第二次点按失败：Typeless 可能仍在录音，调用方必须把错误显式呈现
//!   （`voice_state.last_error`），由用户手动按一次 Right Alt 收尾；
//! - 断连 / 睡眠 / 退出：只要第一次点按已经成功，`abort` 必须返回
//!   [`TypelessTapStep::StopTap`]，保证不会留下持续录音的 Typeless 会话。

use crate::send_input::{KeyChord, KeyCode};
use std::time::{Duration, Instant};

/// Typeless 两次点按使用的键位。
///
/// v2.13.0 设置页的「语音输入」默认是 `Z` + `Left Alt`；本产品要求用户把它
/// 改成 **Right Alt**（2026-11-28 本机已改），这样开始和结束都按同一个键。
/// 若仍保留默认的 Left Alt + Z，第一次 Right Alt 只会“停止”，在空闲状态不会
/// 开始录音。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypelessTapStage {
    Start,
    Stop,
}

impl TypelessTapStage {
    pub fn chord(self) -> KeyChord {
        match self {
            Self::Start => KeyChord {
                keys: vec![KeyCode::RightAlt],
            },
            Self::Stop => KeyChord {
                keys: vec![KeyCode::RightAlt],
            },
        }
    }

    /// 日志用短标签；不含设备身份或语音内容。
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
        }
    }

    /// 日志用键位描述。
    pub fn keys_label(self) -> &'static str {
        match self {
            Self::Start => "right_alt",
            Self::Stop => "right_alt",
        }
    }
}

/// 第一次点按前的等待（对齐 Mac `VoiceFnTapSessionController.startDelay`）。
pub const TYPELESS_START_DELAY: Duration = Duration::from_millis(150);
/// 每次点按的按住时长（对齐 Mac `tapDuration`）。
pub const TYPELESS_TAP_HOLD: Duration = Duration::from_millis(120);
/// 点按完成前最多缓存多少采样（16 kHz 下约 5 秒，与 Mac 同量级）。
pub const TYPELESS_PRE_ROLL_MAX_SAMPLES: usize = 80_000;
/// 两次点按之间的最小间隔：快速按一下又松开时，Typeless 仍需要先识别
/// 「开始」再识别「结束」，间隔太近会被它当成一次按住或忽略第二次点按。
pub const TYPELESS_MIN_TAP_GAP: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypelessTapPhase {
    Idle,
    /// 按下已发生，等第一次点按的截止时间。
    AwaitingStart,
    /// 第一次点按成功，音频直接进入 CABLE。
    Active,
    /// 已松手，正在排空 CABLE 里的剩余音频。
    Draining,
    /// 正在发第二次点按。
    Stopping,
}

/// 状态机要求调用方执行的动作。顺序即执行顺序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypelessTapStep {
    /// 注入一次 Right Alt 点按（按下、保持 [`TYPELESS_TAP_HOLD`]、抬起）。
    StartTap,
    /// 把 pre-roll 送进音频输出（必须在 Drain 之前）。
    Enqueue { generation: u64, samples: Vec<i16> },
    /// 阻塞等待 CABLE 排空当前会话的音频。
    Drain { generation: u64 },
    /// 注入第二次 Right Alt 点按（Typeless 主快捷键，停止录音）。
    StopTap,
}

#[derive(Debug, Default)]
pub struct TypelessTap {
    phase: TypelessTapPhase,
    generation: Option<u64>,
    start_deadline: Option<Instant>,
    /// 第一次点按已经交给调用方、尚未收到结果。
    start_in_flight: bool,
    /// 遥控器已经松开（StreamStopped 已到），但第一次点按可能还没完成。
    remote_ended: bool,
    pre_roll: Vec<i16>,
    /// 第一次点按完成时刻：第二次点按必须等够最小间隔。
    start_tap_completed_at: Option<Instant>,
    /// 本会话两次点按使用的按键；未指定时回落默认 Right Alt。
    chord: Option<KeyChord>,
}

impl Default for TypelessTapPhase {
    fn default() -> Self {
        Self::Idle
    }
}

impl TypelessTap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn phase(&self) -> TypelessTapPhase {
        self.phase
    }

    pub fn generation(&self) -> Option<u64> {
        self.generation
    }

    /// 当前会话使用的点按键；未显式设置时保持默认 Right Alt。
    pub fn chord(&self) -> KeyChord {
        self.chord
            .clone()
            .unwrap_or_else(|| TypelessTapStage::Start.chord())
    }

    /// 带配置快捷键开始新会话（Vokie / Typeless 常用快捷键默认 Right Alt，可选其他组合）。
    pub fn begin_with_chord(&mut self, generation: u64, now: Instant, chord: KeyChord) {
        self.chord = Some(chord);
        self.begin(generation, now);
    }

    pub fn is_tracking(&self, generation: u64) -> bool {
        self.phase != TypelessTapPhase::Idle && self.generation == Some(generation)
    }

    /// 是否已经成功发过第一次点按（Typeless 可能正在录音）。
    ///
    /// `AwaitingStart` 不算：此时 Typeless 尚未被触发，中止时不需要补点按。
    pub fn has_started_tap(&self) -> bool {
        matches!(
            self.phase,
            TypelessTapPhase::Active | TypelessTapPhase::Draining | TypelessTapPhase::Stopping
        )
    }

    /// 下一个需要处理的截止时间；没有则 `None`。
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.phase == TypelessTapPhase::AwaitingStart && !self.start_in_flight {
            self.start_deadline
        } else {
            None
        }
    }

    /// 新的语音流开始：清掉上一代残留，进入等待第一次点按。
    pub fn begin(&mut self, generation: u64, now: Instant) {
        self.phase = TypelessTapPhase::AwaitingStart;
        self.generation = Some(generation);
        self.start_deadline = Some(now + TYPELESS_START_DELAY);
        self.start_in_flight = false;
        self.remote_ended = false;
        self.pre_roll.clear();
        self.start_tap_completed_at = None;
    }

    /// 手机遥控：按下即启动，不等待遥控器音频的 150 ms 缓冲窗。
    ///
    /// 手机路径的第一次点按必须在 `voiceStart` 的启动回报之前完成；
    /// `begin_immediate` 直接把截止时间设为当前时刻并返回 `StartTap`。
    pub fn begin_immediate(&mut self, generation: u64, now: Instant) -> Vec<TypelessTapStep> {
        self.begin(generation, now);
        self.start_deadline = Some(now);
        self.poll(now)
    }

    /// 手机遥控：带配置快捷键立即开始。
    pub fn begin_immediate_with_chord(
        &mut self,
        generation: u64,
        now: Instant,
        chord: KeyChord,
    ) -> Vec<TypelessTapStep> {
        self.chord = Some(chord);
        self.begin_immediate(generation, now)
    }

    /// 定时检查：到点则要求第一次点按。
    pub fn poll(&mut self, now: Instant) -> Vec<TypelessTapStep> {
        if self.phase != TypelessTapPhase::AwaitingStart
            || self.start_in_flight
            || self.start_deadline.is_none_or(|deadline| deadline > now)
        {
            return Vec::new();
        }
        self.start_in_flight = true;
        vec![TypelessTapStep::StartTap]
    }

    /// 遥控器松开。
    ///
    /// 如果第一次点按还没到点，直接提前执行（不让用户多等 150 ms 才看到
    /// Typeless 停止）；点按成功后会补 Drain 与 StopTap。
    pub fn on_stream_stopped(&mut self) -> Vec<TypelessTapStep> {
        self.remote_ended = true;
        match self.phase {
            TypelessTapPhase::AwaitingStart => {
                if self.start_in_flight {
                    Vec::new()
                } else {
                    self.start_in_flight = true;
                    vec![TypelessTapStep::StartTap]
                }
            }
            TypelessTapPhase::Active => {
                self.phase = TypelessTapPhase::Draining;
                self.drain_steps()
            }
            _ => Vec::new(),
        }
    }

    /// 第一次点按成功：放行 pre-roll；若遥控器已经松开，立即进入排空。
    pub fn on_start_tap_succeeded(&mut self, now: Instant) -> Vec<TypelessTapStep> {
        if self.phase != TypelessTapPhase::AwaitingStart {
            return Vec::new();
        }
        self.start_in_flight = false;
        self.start_tap_completed_at = Some(now);
        self.phase = TypelessTapPhase::Active;
        let Some(generation) = self.generation else {
            return Vec::new();
        };
        let mut steps = Vec::new();
        if !self.pre_roll.is_empty() {
            steps.push(TypelessTapStep::Enqueue {
                generation,
                samples: std::mem::take(&mut self.pre_roll),
            });
        }
        if self.remote_ended {
            self.phase = TypelessTapPhase::Draining;
            steps.extend(self.drain_steps());
        }
        steps
    }

    /// 第一次点按失败：Typeless 未被触发，调用方应中止会话。
    pub fn on_start_tap_failed(&mut self) {
        self.reset();
    }

    /// 第二次点按最早可以执行的时刻；没有进行中的第一次点按则为 `None`。
    ///
    /// 快速按下再松开时，排空可能瞬间完成；调用方必须等到这个时刻再发
    /// 第二次点按，否则 Typeless 会把两次点按合并。
    pub fn stop_tap_not_before(&self) -> Option<Instant> {
        if self.phase != TypelessTapPhase::Draining && self.phase != TypelessTapPhase::Stopping {
            return None;
        }
        self.start_tap_completed_at
            .map(|completed| completed + TYPELESS_MIN_TAP_GAP)
    }

    /// 排空完成（成功或失败都继续发第二次点按，避免 Typeless 持续录音）。
    pub fn on_drain_finished(&mut self) -> Vec<TypelessTapStep> {
        if self.phase != TypelessTapPhase::Draining {
            return Vec::new();
        }
        self.phase = TypelessTapPhase::Stopping;
        vec![TypelessTapStep::StopTap]
    }

    /// 第二次点按结束（成功或失败都回到 Idle；失败由调用方记录并提示）。
    pub fn on_stop_tap_finished(&mut self) {
        self.reset();
    }

    /// 断连 / 睡眠 / 退出 / 会话被替换：清理并返回必要的收尾动作。
    ///
    /// 只要第一次点按已经成功就必须补第二次点按——否则 Typeless 会一直
    /// 录音，用户的后续语音输入全部失效。保留第一次点按的完成时刻，
    /// 让调用方仍能等够最小间隔，避免两次点按被 Typeless 合并。
    pub fn abort(&mut self) -> Vec<TypelessTapStep> {
        if !self.has_started_tap() {
            self.reset();
            return Vec::new();
        }
        self.phase = TypelessTapPhase::Stopping;
        self.remote_ended = false;
        vec![TypelessTapStep::StopTap]
    }

    /// 音频帧处理。
    ///
    /// - 点按完成前：缓存 pre-roll（只保留最新一部分），返回 `None`；
    /// - 点按成功后：原样返回，由调用方写入 CABLE；
    /// - 排空 / 停止 / 其他会话：丢弃。
    pub fn audio(&mut self, generation: u64, samples: Vec<i16>) -> Option<Vec<i16>> {
        if self.generation != Some(generation) || self.phase == TypelessTapPhase::Idle {
            return None;
        }
        match self.phase {
            TypelessTapPhase::AwaitingStart => {
                self.pre_roll.extend_from_slice(&samples);
                if self.pre_roll.len() > TYPELESS_PRE_ROLL_MAX_SAMPLES {
                    let excess = self.pre_roll.len() - TYPELESS_PRE_ROLL_MAX_SAMPLES;
                    self.pre_roll.drain(..excess);
                }
                None
            }
            TypelessTapPhase::Active => Some(samples),
            TypelessTapPhase::Draining | TypelessTapPhase::Stopping | TypelessTapPhase::Idle => {
                None
            }
        }
    }

    fn drain_steps(&self) -> Vec<TypelessTapStep> {
        self.generation
            .map(|generation| vec![TypelessTapStep::Drain { generation }])
            .unwrap_or_default()
    }

    fn reset(&mut self) {
        self.phase = TypelessTapPhase::Idle;
        self.generation = None;
        self.start_deadline = None;
        self.start_in_flight = false;
        self.remote_ended = false;
        self.pre_roll.clear();
        self.start_tap_completed_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(values: &[i16]) -> Vec<i16> {
        values.to_vec()
    }

    #[test]
    fn both_taps_use_right_alt_when_typeless_voice_input_is_configured() {
        assert_eq!(
            TypelessTapStage::Start.chord(),
            KeyChord {
                keys: vec![KeyCode::RightAlt],
            }
        );
        assert_eq!(
            TypelessTapStage::Stop.chord(),
            KeyChord {
                keys: vec![KeyCode::RightAlt],
            }
        );
        assert_eq!(TypelessTapStage::Start.label(), "start");
        assert_eq!(TypelessTapStage::Stop.label(), "stop");
        assert_eq!(TypelessTapStage::Start.keys_label(), "right_alt");
        assert_eq!(TypelessTapStage::Stop.keys_label(), "right_alt");
    }

    #[test]
    fn configured_chord_is_used_for_both_taps_and_defaults_to_right_alt() {
        let mut tap = TypelessTap::new();
        assert_eq!(
            tap.chord(),
            KeyChord {
                keys: vec![KeyCode::RightAlt],
            }
        );
        let custom = KeyChord {
            keys: vec![KeyCode::LeftAlt],
        };
        tap.begin_with_chord(3, Instant::now(), custom.clone());
        assert_eq!(tap.chord(), custom);
        assert_eq!(
            TypelessTapStage::Stop.chord(),
            KeyChord {
                keys: vec![KeyCode::RightAlt],
            }
        );
    }

    #[test]
    fn start_is_delayed_then_pre_roll_is_flushed_once() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(7, now);
        assert_eq!(tap.phase(), TypelessTapPhase::AwaitingStart);

        assert!(tap.poll(now + Duration::from_millis(149)).is_empty());
        assert_eq!(
            tap.audio(7, samples(&[1, 2, 3])),
            None,
            "点按前必须缓冲，不能先写进 CABLE"
        );

        assert_eq!(
            tap.poll(now + TYPELESS_START_DELAY),
            vec![TypelessTapStep::StartTap]
        );
        assert!(tap.next_deadline().is_none(), "同一次点按不得重复调度");

        assert_eq!(
            tap.on_start_tap_succeeded(now),
            vec![TypelessTapStep::Enqueue {
                generation: 7,
                samples: samples(&[1, 2, 3]),
            }]
        );
        assert_eq!(tap.phase(), TypelessTapPhase::Active);
        assert_eq!(tap.audio(7, samples(&[4, 5])), Some(samples(&[4, 5])));
    }

    #[test]
    fn phone_style_start_is_immediate_and_stops_after_drain() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();

        assert_eq!(
            tap.begin_immediate(9, now),
            vec![TypelessTapStep::StartTap],
            "手机按下后必须立即要求第一次点按"
        );
        assert!(tap.next_deadline().is_none(), "已交给调用方，不得重复调度");
        assert!(tap.on_start_tap_succeeded(now).is_empty());

        assert_eq!(
            tap.on_stream_stopped(),
            vec![TypelessTapStep::Drain { generation: 9 }]
        );
        assert_eq!(tap.on_drain_finished(), vec![TypelessTapStep::StopTap]);
        assert_eq!(
            tap.stop_tap_not_before(),
            Some(now + TYPELESS_MIN_TAP_GAP),
            "两次点按之间必须等够最小间隔"
        );

        tap.on_stop_tap_finished();
        assert_eq!(tap.phase(), TypelessTapPhase::Idle);
    }

    #[test]
    fn remote_stop_before_deadline_starts_tap_then_drains_and_stops() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(1, now);
        assert_eq!(tap.audio(1, samples(&[9])), None);

        assert_eq!(tap.on_stream_stopped(), vec![TypelessTapStep::StartTap]);
        assert_eq!(
            tap.on_start_tap_succeeded(now),
            vec![
                TypelessTapStep::Enqueue {
                    generation: 1,
                    samples: samples(&[9]),
                },
                TypelessTapStep::Drain { generation: 1 },
            ]
        );
        assert_eq!(tap.phase(), TypelessTapPhase::Draining);
        assert_eq!(tap.on_drain_finished(), vec![TypelessTapStep::StopTap]);
        assert_eq!(tap.phase(), TypelessTapPhase::Stopping);

        tap.on_stop_tap_finished();
        assert_eq!(tap.phase(), TypelessTapPhase::Idle);
        assert!(tap.generation().is_none());
    }

    #[test]
    fn active_stop_drains_and_ignores_late_audio() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(2, now);
        tap.poll(now + TYPELESS_START_DELAY);
        tap.on_start_tap_succeeded(now);

        assert_eq!(
            tap.on_stream_stopped(),
            vec![TypelessTapStep::Drain { generation: 2 }]
        );
        assert_eq!(tap.audio(2, samples(&[6])), None, "排空阶段不能再写新音频");
        assert!(tap.on_stream_stopped().is_empty(), "重复松开必须幂等");
        assert_eq!(tap.on_drain_finished(), vec![TypelessTapStep::StopTap]);
    }

    #[test]
    fn abort_before_start_emits_nothing_but_abort_after_start_emits_stop_tap() {
        let now = Instant::now();

        let mut before = TypelessTap::new();
        before.begin(3, now);
        assert!(before.abort().is_empty());
        assert_eq!(before.phase(), TypelessTapPhase::Idle);

        let mut after = TypelessTap::new();
        after.begin(4, now);
        after.poll(now + TYPELESS_START_DELAY);
        after.on_start_tap_succeeded(now);
        assert!(
            after.has_started_tap(),
            "第一次点按成功后，断连必须补第二次点按"
        );
        assert_eq!(after.abort(), vec![TypelessTapStep::StopTap]);
        assert_eq!(after.phase(), TypelessTapPhase::Stopping);
        assert_eq!(
            after.stop_tap_not_before(),
            Some(now + TYPELESS_MIN_TAP_GAP),
            "中止路径也要等够两次点按的最小间隔"
        );
        after.on_stop_tap_finished();
        assert_eq!(after.phase(), TypelessTapPhase::Idle);
    }

    #[test]
    fn abort_while_draining_still_closes_typeless() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(5, now);
        tap.poll(now + TYPELESS_START_DELAY);
        tap.on_start_tap_succeeded(now);
        tap.on_stream_stopped();
        assert_eq!(tap.abort(), vec![TypelessTapStep::StopTap]);
        assert_eq!(tap.phase(), TypelessTapPhase::Stopping);
        tap.on_stop_tap_finished();
        assert_eq!(tap.phase(), TypelessTapPhase::Idle);
    }

    #[test]
    fn start_failure_resets_without_stop_tap() {
        let mut tap = TypelessTap::new();
        tap.begin(6, Instant::now());
        tap.on_start_tap_failed();
        assert_eq!(tap.phase(), TypelessTapPhase::Idle);
        assert!(!tap.has_started_tap());
    }

    #[test]
    fn pre_roll_keeps_the_newest_samples() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(8, now);
        let big = vec![1_i16; TYPELESS_PRE_ROLL_MAX_SAMPLES + 10];
        assert_eq!(tap.audio(8, big), None);
        let flushed = tap.on_start_tap_succeeded(now);
        let Some(TypelessTapStep::Enqueue { samples, .. }) = flushed.first() else {
            panic!("expected enqueue");
        };
        assert_eq!(samples.len(), TYPELESS_PRE_ROLL_MAX_SAMPLES);
        assert_eq!(samples.last(), Some(&1));
    }

    #[test]
    fn audio_from_another_generation_is_never_forwarded() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(9, now);
        tap.poll(now + TYPELESS_START_DELAY);
        tap.on_start_tap_succeeded(now);
        assert_eq!(tap.audio(10, samples(&[1])), None);
        assert!(!tap.is_tracking(10));
        assert!(tap.is_tracking(9));
    }

    #[test]
    fn duplicate_success_and_drain_callbacks_are_idempotent() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(11, now);
        tap.poll(now + TYPELESS_START_DELAY);
        assert!(tap.on_start_tap_succeeded(now).is_empty());
        assert_eq!(tap.phase(), TypelessTapPhase::Active);
        assert!(tap.on_start_tap_succeeded(now).is_empty());
        tap.on_stream_stopped();
        assert_eq!(tap.on_drain_finished(), vec![TypelessTapStep::StopTap]);
        assert!(tap.on_drain_finished().is_empty());
    }

    #[test]
    fn begin_resets_a_previous_session_without_leaking_pre_roll() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(12, now);
        tap.audio(12, samples(&[1, 2]));
        tap.begin(13, now);
        assert_eq!(tap.phase(), TypelessTapPhase::AwaitingStart);
        assert_eq!(tap.audio(13, samples(&[3])), None);
        assert!(tap.audio(12, samples(&[4])).is_none());
        let steps = tap.on_start_tap_succeeded(now);
        assert_eq!(
            steps,
            vec![TypelessTapStep::Enqueue {
                generation: 13,
                samples: samples(&[3]),
            }],
            "上一代会话的 pre-roll 不能混进新会话"
        );
    }

    #[test]
    fn stop_tap_waits_for_minimum_gap_after_start_tap() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(15, now);
        tap.poll(now + TYPELESS_START_DELAY);
        let completed = now + TYPELESS_START_DELAY + TYPELESS_TAP_HOLD;
        tap.on_start_tap_succeeded(completed);
        tap.on_stream_stopped();
        assert_eq!(
            tap.stop_tap_not_before(),
            Some(completed + TYPELESS_MIN_TAP_GAP),
            "快速按下就松开时，第二次点按必须等够最小间隔"
        );
        tap.on_drain_finished();
        assert_eq!(
            tap.stop_tap_not_before(),
            Some(completed + TYPELESS_MIN_TAP_GAP)
        );
        tap.on_stop_tap_finished();
        assert_eq!(tap.stop_tap_not_before(), None);
    }

    #[test]
    fn start_tap_in_flight_never_duplicates_on_stop() {
        let mut tap = TypelessTap::new();
        let now = Instant::now();
        tap.begin(14, now);
        assert_eq!(
            tap.poll(now + TYPELESS_START_DELAY),
            vec![TypelessTapStep::StartTap]
        );
        assert!(tap.on_stream_stopped().is_empty());
        assert_eq!(
            tap.on_start_tap_succeeded(now),
            vec![TypelessTapStep::Drain { generation: 14 }]
        );
    }
}
