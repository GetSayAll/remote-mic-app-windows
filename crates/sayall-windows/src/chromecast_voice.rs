use sayall_core::settings::ChromecastVoiceMode;
use std::time::{Duration, Instant};

/// Chromecast 遥控器实测采用 HTT 交互模型（`AUDIO_START interaction=0x03`）。
pub const CHROMECAST_HTT_INTERACTION: u8 = 0x03;
pub const CHROMECAST_PHYSICAL_PRESSED_REASON: u8 = 0x03;
pub const CHROMECAST_PHYSICAL_RELEASED_REASON: u8 = 0x02;

/// 与 macOS `ChromecastAudioClient` 对齐的点按锁存参数（均由真机验证得出）。
const LATCH_SETTLE_DELAY: Duration = Duration::from_millis(250);
const OPEN_RETRY_DELAY: Duration = Duration::from_millis(50);
const OPEN_RESPONSE_TIMEOUT: Duration = Duration::from_millis(400);
/// 旧款 A3 默认 `10/79/1000` 下 `MIC_OPEN` 响应约 0.8–1.1 秒；0.4 秒重发会让多条
/// `MIC_OPEN` 排队并被固件分别兑现成多条 `AUDIO_START`（额外流被误判为第二次点按）。
/// 慢链路单独把等待窗口放到 1.5 秒（与宿主流确认窗口一致），避免并发重试。
const SLOW_LINK_OPEN_RESPONSE_TIMEOUT: Duration = Duration::from_millis(1500);
const HOST_STREAM_GRANT_WINDOW: Duration = Duration::from_millis(1500);
const LATCH_GRACE: Duration = Duration::from_millis(600);
/// 宿主持续流建立后的极短窗口内，同 `reason=0x03` 的额外 `AUDIO_START` 是慢链路
/// 重试被固件分别兑现的宿主持续流，不应当成第二次物理点按。
const HOST_STREAM_REPLACEMENT_WINDOW: Duration = Duration::from_millis(600);
const MAX_OPEN_ATTEMPTS: u8 = 3;
/// 按住说话松键后的固件回弹流：真机日志里 hold_release 后 12–43 ms 内会再发一条
/// `AUDIO_START reason=0x03` 并很快 `AUDIO_STOP`（0–2 帧音频）。若按新手势处理，
/// 会重复按一遍语音快捷键并顶掉上一句的回眸基线；窗口留足到 150 ms。
const HOLD_RELEASE_BOUNCE_WINDOW: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromecastVoiceEnd {
    HoldRelease,
    ToggleSecondTap,
    HostStop,
    Cancelled,
}

impl ChromecastVoiceEnd {
    pub fn log_token(self) -> &'static str {
        match self {
            Self::HoldRelease => "hold_release",
            Self::ToggleSecondTap => "toggle_second_tap",
            Self::HostStop => "host_stop",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromecastStartOutcome {
    /// 第一次物理按下：调用方走正常 StreamStarted 路径创建语音会话。
    BeginFirstPress,
    /// 识别已开启期间的第二次物理按下：只换流，不重复按键动作。
    SustainedSecondPress,
    /// 同一手势的重复按下：只换流，不产生新动作。
    DuplicatePhysical,
    /// 宿主 `MIC_OPEN` 换来的持续流已建立：只换流，不产生新的按键动作。
    HostStreamGranted,
    /// 宿主流建立窗口内又来的额外宿主持续流（重试被固件分别兑现）：
    /// 只替换宿主流，不产生第二次物理点按手势。
    HostStreamReplaced { replaced_host: Option<u8> },
    /// 按住说话松键后的固件回弹流：不产生新手势/新会话，调用方直接忽略该流。
    BounceIgnored,
    /// 交互模型不受点按锁存支持；保留既有路径。
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChromecastStopOutcome {
    /// 非物理停止（如换流 reason=0x04），保持当前识别。
    Ignore,
    /// 第一次点按的松键：等待发 `MIC_OPEN` 锁存持续流。
    Latch { close_physical: Option<u8> },
    /// 第二次点按的松键：结束识别并关闭物理流与宿主流。
    Stop {
        close_physical: Option<u8>,
        close_host: Option<u8>,
        end: ChromecastVoiceEnd,
    },
    /// 刚开启持续流后的连按防抖：保持识别，仅关闭这次物理流。
    Debounced { close_physical: Option<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromecastTimerAction {
    WriteMicrophoneOpen,
    LatchFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromecastOpenWriteOutcome {
    WaitingResponse,
    RetryScheduled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChromecastStreamOrigin {
    #[default]
    None,
    RemoteInitiated,
    HostRequested,
}

#[derive(Debug, Clone, Copy)]
struct Gesture {
    began_at: Instant,
    recognition_was_open_at_down: bool,
    within_latch_grace: bool,
}

#[derive(Debug, Default)]
struct ChromecastVoiceArbiter {
    mode: ChromecastVoiceMode,
    recognition_open: bool,
    is_latched: bool,
    gesture: Option<Gesture>,
    latched_at: Option<Instant>,
    last_gesture_duration: Option<Duration>,
    last_gesture_was_debounced: bool,
}

impl ChromecastVoiceArbiter {
    fn set_mode(&mut self, mode: ChromecastVoiceMode) {
        if self.mode != mode {
            self.mode = mode;
            // 对齐 Mac：切换模式丢弃未完成的物理手势，但不打断当前收音。
            self.gesture = None;
            self.last_gesture_duration = None;
            self.last_gesture_was_debounced = false;
        }
    }

    fn recognition_open(&self) -> bool {
        self.recognition_open
    }

    fn is_latched(&self) -> bool {
        self.is_latched
    }

    fn is_tracking_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    fn physical_down(&mut self, reason: u8, now: Instant) -> Option<ChromecastStartOutcome> {
        if reason != CHROMECAST_PHYSICAL_PRESSED_REASON || self.gesture.is_some() {
            return None;
        }
        let recognition_was_open_at_down = self.recognition_open;
        let within_latch_grace = recognition_was_open_at_down
            && self.is_latched
            && self
                .latched_at
                .is_some_and(|latched| now.saturating_duration_since(latched) < LATCH_GRACE);
        self.gesture = Some(Gesture {
            began_at: now,
            recognition_was_open_at_down,
            within_latch_grace,
        });
        if recognition_was_open_at_down {
            Some(ChromecastStartOutcome::SustainedSecondPress)
        } else {
            self.recognition_open = true;
            Some(ChromecastStartOutcome::BeginFirstPress)
        }
    }

    /// 松键返回 `None` 且 `last_gesture_was_debounced()` 为真时表示连按防抖。
    fn physical_up(&mut self, reason: u8, now: Instant) -> Option<ChromecastStopOutcome> {
        if reason != CHROMECAST_PHYSICAL_RELEASED_REASON {
            return None;
        }
        self.last_gesture_duration = None;
        self.last_gesture_was_debounced = false;
        let gesture = self.gesture.take()?;
        let duration = now.saturating_duration_since(gesture.began_at);
        self.last_gesture_duration = Some(duration);

        if gesture.recognition_was_open_at_down {
            if !self.recognition_open {
                return None;
            }
            if self.mode == ChromecastVoiceMode::Hold {
                return Some(self.finish(ChromecastVoiceEnd::HoldRelease));
            }
            if gesture.within_latch_grace {
                self.last_gesture_was_debounced = true;
                return None;
            }
            return Some(self.finish(ChromecastVoiceEnd::ToggleSecondTap));
        }

        if !self.recognition_open {
            return None;
        }
        if self.mode == ChromecastVoiceMode::Hold {
            return Some(self.finish(ChromecastVoiceEnd::HoldRelease));
        }
        self.is_latched = true;
        self.latched_at = Some(now);
        Some(ChromecastStopOutcome::Latch {
            close_physical: None,
        })
    }

    fn latch_resolved(&mut self, success: bool) -> Option<ChromecastStopOutcome> {
        if success {
            self.is_latched = true;
            return None;
        }
        if !self.recognition_open {
            return None;
        }
        Some(self.finish(ChromecastVoiceEnd::Cancelled))
    }

    /// 静默看门狗强制收尾：合成一次不属于连按防抖的物理松键手势。
    fn arm_forced_release(&mut self) {
        if !self.recognition_open {
            return;
        }
        match self.gesture.as_mut() {
            Some(gesture) => {
                gesture.recognition_was_open_at_down = true;
                gesture.within_latch_grace = false;
            }
            None => {
                self.gesture = Some(Gesture {
                    began_at: Instant::now(),
                    recognition_was_open_at_down: true,
                    within_latch_grace: false,
                });
            }
        }
        self.is_latched = false;
    }

    fn finish(&mut self, end: ChromecastVoiceEnd) -> ChromecastStopOutcome {
        self.recognition_open = false;
        self.is_latched = false;
        self.latched_at = None;
        self.gesture = None;
        ChromecastStopOutcome::Stop {
            close_physical: None,
            close_host: None,
            end,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PendingStage {
    Settle { due: Instant },
    WaitResponse { due: Instant },
    RetryDelay { due: Instant },
}

impl PendingStage {
    fn due(self) -> Instant {
        match self {
            Self::Settle { due } | Self::WaitResponse { due } | Self::RetryDelay { due } => due,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingLatch {
    stage: PendingStage,
    attempts: u8,
}

/// Chromecast 点按开关的跨流会话状态。
///
/// 语义与 macOS `ChromecastVoiceArbiter` + `ChromecastAudioClient` 对齐：
/// 第一次按下开始识别；第一次松键后立刻用精确 stream id 关闭物理流，等待远端收尾后
/// 发 `MIC_OPEN` 换取一条持续流；第二次点按（超过 0.6s 防抖）松键结束识别，并用精确 id
/// 关闭物理流和宿主持续流。
#[derive(Debug, Default)]
pub struct ChromecastVoiceRuntime {
    mode: ChromecastVoiceMode,
    version: Option<u16>,
    interaction_model: u8,
    arbiter: ChromecastVoiceArbiter,
    stream_origin: ChromecastStreamOrigin,
    physical_stream_id: Option<u8>,
    host_stream_id: Option<u8>,
    host_requested_stream_open: bool,
    pending_latch: Option<PendingLatch>,
    last_open_written_at: Option<Instant>,
    last_hold_release_at: Option<Instant>,
    slow_link: bool,
    last_host_grant_at: Option<Instant>,
    extra_host_stream_ids: Vec<u8>,
}

impl ChromecastVoiceRuntime {
    pub fn capabilities_ready(&mut self, version: u16, interaction_model: u8) {
        self.version = Some(version);
        self.interaction_model = interaction_model;
        self.reset_stream_state();
    }

    pub fn set_mode(&mut self, mode: ChromecastVoiceMode) {
        // ble.rs 每条 Control 报文前都会调用 set_mode；只有模式真的变了才清
        // 回弹窗口时间戳，否则松键紧跟的回弹流永远拦不住（2.0.12 实测）。
        if self.mode != mode {
            self.last_hold_release_at = None;
        }
        self.mode = mode;
        self.arbiter.set_mode(mode);
    }

    pub fn set_slow_link(&mut self, slow: bool) {
        self.slow_link = slow;
    }

    fn open_response_timeout(&self) -> Duration {
        if self.slow_link {
            SLOW_LINK_OPEN_RESPONSE_TIMEOUT
        } else {
            OPEN_RESPONSE_TIMEOUT
        }
    }

    pub fn mode(&self) -> ChromecastVoiceMode {
        self.mode
    }

    pub fn version(&self) -> Option<u16> {
        self.version
    }

    pub fn is_managed_interaction(&self) -> bool {
        self.interaction_model == CHROMECAST_HTT_INTERACTION
    }

    pub fn recognition_open(&self) -> bool {
        self.arbiter.recognition_open()
    }

    pub fn is_latched(&self) -> bool {
        self.arbiter.is_latched()
    }

    pub fn is_tracking_gesture(&self) -> bool {
        self.arbiter.is_tracking_gesture()
    }

    pub fn host_stream_is_open(&self) -> bool {
        self.host_requested_stream_open
    }

    pub fn has_pending_latch(&self) -> bool {
        self.pending_latch.is_some()
    }

    pub fn last_gesture_duration(&self) -> Option<Duration> {
        self.arbiter.last_gesture_duration
    }

    pub fn last_gesture_was_debounced(&self) -> bool {
        self.arbiter.last_gesture_was_debounced
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending_latch.map(|pending| pending.stage.due())
    }

    pub fn keepalive_stream_id(&self, fallback: u8) -> u8 {
        if !self.is_managed_interaction() {
            return fallback;
        }
        match self.stream_origin {
            ChromecastStreamOrigin::RemoteInitiated => self.physical_stream_id.unwrap_or(fallback),
            ChromecastStreamOrigin::HostRequested => 0x00,
            ChromecastStreamOrigin::None => fallback,
        }
    }

    /// 若当前 `AUDIO_START` 紧跟已写出的 `MIC_OPEN`（固件把它也报成 reason=0x03），
    /// 则识别为宿主持续流，不产生第二次按键手势。
    pub fn try_consume_host_stream_grant(&mut self, now: Instant, stream_id: u8) -> bool {
        if !self.is_managed_interaction()
            || self.mode != ChromecastVoiceMode::Toggle
            || !self.arbiter.recognition_open()
        {
            return false;
        }
        if self.pending_latch.is_none() {
            return false;
        }
        let Some(written_at) = self.last_open_written_at else {
            return false;
        };
        if now.saturating_duration_since(written_at) > HOST_STREAM_GRANT_WINDOW {
            return false;
        }
        self.pending_latch = None;
        self.last_open_written_at = None;
        self.physical_stream_id = None;
        self.host_stream_id = Some(stream_id);
        self.host_requested_stream_open = true;
        self.stream_origin = ChromecastStreamOrigin::HostRequested;
        self.last_host_grant_at = Some(now);
        self.arbiter.latched_at = Some(now);
        let _ = self.arbiter.latch_resolved(true);
        true
    }

    /// 宿主流刚建立后的极短窗口内，若又收到 `reason=0x03` 的 `AUDIO_START`，
    /// 它是慢链路重试被固件分别兑现的额外持续流；替换宿主流并记录旧流待关闭，
    /// 不生成第二次物理点按手势。
    pub fn try_replace_host_stream(
        &mut self,
        now: Instant,
        reason: u8,
        stream_id: u8,
    ) -> Option<ChromecastStartOutcome> {
        if !self.is_managed_interaction()
            || self.mode != ChromecastVoiceMode::Toggle
            || reason != CHROMECAST_PHYSICAL_PRESSED_REASON
            || !self.arbiter.recognition_open()
            || self.pending_latch.is_some()
            || self.arbiter.is_tracking_gesture()
            || !self.host_requested_stream_open
        {
            return None;
        }
        let granted_at = self.last_host_grant_at?;
        if now.saturating_duration_since(granted_at) > HOST_STREAM_REPLACEMENT_WINDOW {
            return None;
        }
        let replaced = self.host_stream_id.replace(stream_id);
        if let Some(old) = replaced {
            if old != stream_id && !self.extra_host_stream_ids.contains(&old) {
                self.extra_host_stream_ids.push(old);
            }
        }
        self.last_host_grant_at = Some(now);
        self.physical_stream_id = None;
        self.stream_origin = ChromecastStreamOrigin::HostRequested;
        Some(ChromecastStartOutcome::HostStreamReplaced {
            replaced_host: replaced.filter(|old| *old != stream_id),
        })
    }

    pub fn take_extra_host_streams(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.extra_host_stream_ids)
    }

    pub fn on_stream_start(
        &mut self,
        now: Instant,
        reason: u8,
        stream_id: u8,
    ) -> ChromecastStartOutcome {
        if !self.is_managed_interaction() {
            return ChromecastStartOutcome::Unsupported;
        }
        if reason == 0x00 {
            if self.arbiter.recognition_open() && self.pending_latch.is_none() {
                self.physical_stream_id = None;
                self.host_stream_id = Some(stream_id);
                self.host_requested_stream_open = true;
                self.stream_origin = ChromecastStreamOrigin::HostRequested;
                return ChromecastStartOutcome::HostStreamGranted;
            }
            return ChromecastStartOutcome::Unsupported;
        }
        if reason != CHROMECAST_PHYSICAL_PRESSED_REASON {
            return ChromecastStartOutcome::Unsupported;
        }
        if self.arbiter.recognition_open() {
            if self.arbiter.is_tracking_gesture() {
                self.stream_origin = ChromecastStreamOrigin::RemoteInitiated;
                self.physical_stream_id = Some(stream_id);
                return ChromecastStartOutcome::DuplicatePhysical;
            }
            return match self.arbiter.physical_down(reason, now) {
                Some(outcome @ ChromecastStartOutcome::SustainedSecondPress) => {
                    self.stream_origin = ChromecastStreamOrigin::RemoteInitiated;
                    self.physical_stream_id = Some(stream_id);
                    outcome
                }
                _ => ChromecastStartOutcome::DuplicatePhysical,
            };
        }
        if self.mode == ChromecastVoiceMode::Hold
            && self.last_hold_release_at.is_some_and(|released_at| {
                now.saturating_duration_since(released_at) <= HOLD_RELEASE_BOUNCE_WINDOW
            })
        {
            return ChromecastStartOutcome::BounceIgnored;
        }
        match self.arbiter.physical_down(reason, now) {
            Some(outcome @ ChromecastStartOutcome::BeginFirstPress) => {
                self.stream_origin = ChromecastStreamOrigin::RemoteInitiated;
                self.physical_stream_id = Some(stream_id);
                self.host_stream_id = None;
                self.pending_latch = None;
                self.last_open_written_at = None;
                self.host_requested_stream_open = false;
                self.last_host_grant_at = None;
                self.extra_host_stream_ids.clear();
                outcome
            }
            _ => ChromecastStartOutcome::Unsupported,
        }
    }

    /// 静默看门狗兜底：把当前持续收音准备成一次合法物理松键，使随后合成的
    /// `AUDIO_STOP(00 02)` 走正常 Stop 收尾（关闭精确流、释放按键、回眸存档），
    /// 而不是中断式 abort。
    pub fn prepare_silence_stop(&mut self) -> bool {
        if !self.is_managed_interaction() || !self.arbiter.recognition_open() {
            return false;
        }
        self.arbiter.arm_forced_release();
        true
    }

    pub fn on_stream_stopped(&mut self, now: Instant, reason: u8) -> ChromecastStopOutcome {
        if !self.is_managed_interaction() {
            return ChromecastStopOutcome::Ignore;
        }
        // 只有物理松键（0x02）改变点按状态。其余停流通知——包括宿主 MIC_CLOSE
        // 后的关闭确认 reason=0x00、换流 reason=0x04、超时 reason=0x08——都必须忽略：
        // 关闭确认若被当成异常结束，会让点按刚开始就被收尾（真机 2026-12-24）。
        if reason != CHROMECAST_PHYSICAL_RELEASED_REASON {
            return ChromecastStopOutcome::Ignore;
        }
        if !self.arbiter.recognition_open() {
            return ChromecastStopOutcome::Ignore;
        }
        let intent = self.arbiter.physical_up(reason, now);
        if self.arbiter.last_gesture_was_debounced {
            let close_physical = self.physical_stream_id.take();
            if self.host_requested_stream_open {
                self.stream_origin = ChromecastStreamOrigin::HostRequested;
            } else {
                self.stream_origin = ChromecastStreamOrigin::None;
            }
            return ChromecastStopOutcome::Debounced { close_physical };
        }
        match intent {
            Some(ChromecastStopOutcome::Latch { .. }) => {
                let close_physical = self.physical_stream_id.take();
                self.stream_origin = ChromecastStreamOrigin::None;
                self.pending_latch = Some(PendingLatch {
                    stage: PendingStage::Settle {
                        due: now + LATCH_SETTLE_DELAY,
                    },
                    attempts: 0,
                });
                self.last_open_written_at = None;
                self.host_requested_stream_open = false;
                self.last_host_grant_at = None;
                ChromecastStopOutcome::Latch { close_physical }
            }
            Some(ChromecastStopOutcome::Stop { end, .. }) => {
                if self.mode == ChromecastVoiceMode::Hold && end == ChromecastVoiceEnd::HoldRelease
                {
                    self.last_hold_release_at = Some(now);
                }
                let close_physical = self.physical_stream_id.take();
                let close_host = self.host_stream_id.take();
                self.host_requested_stream_open = false;
                self.pending_latch = None;
                self.last_open_written_at = None;
                self.last_host_grant_at = None;
                self.stream_origin = ChromecastStreamOrigin::None;
                ChromecastStopOutcome::Stop {
                    close_physical,
                    close_host,
                    end,
                }
            }
            _ => ChromecastStopOutcome::Ignore,
        }
    }

    pub fn poll_due(&mut self, now: Instant) -> Option<ChromecastTimerAction> {
        let pending = self.pending_latch?;
        if now < pending.stage.due() {
            return None;
        }
        // HTT 流进行中补发 MIC_OPEN 会被遥控器拆流并进入零音频状态。第二次
        // 物理按下仍在持续时先延后锁存写入，等手势结束再决定是否锁存。
        if self.arbiter.is_tracking_gesture()
            && matches!(
                pending.stage,
                PendingStage::Settle { .. } | PendingStage::RetryDelay { .. }
            )
        {
            if let Some(pending) = self.pending_latch.as_mut() {
                pending.stage = PendingStage::Settle {
                    due: now + Duration::from_millis(50),
                };
            }
            return None;
        }
        match pending.stage {
            PendingStage::Settle { .. } | PendingStage::RetryDelay { .. } => {
                Some(ChromecastTimerAction::WriteMicrophoneOpen)
            }
            PendingStage::WaitResponse { .. } => {
                if pending.attempts < MAX_OPEN_ATTEMPTS {
                    Some(ChromecastTimerAction::WriteMicrophoneOpen)
                } else {
                    self.pending_latch = None;
                    self.last_open_written_at = None;
                    self.host_requested_stream_open = false;
                    let _ = self.arbiter.latch_resolved(false);
                    Some(ChromecastTimerAction::LatchFailed)
                }
            }
        }
    }

    pub fn on_open_write_result(
        &mut self,
        now: Instant,
        success: bool,
    ) -> ChromecastOpenWriteOutcome {
        let timeout = self.open_response_timeout();
        let Some(pending) = self.pending_latch.as_mut() else {
            return ChromecastOpenWriteOutcome::Failed;
        };
        pending.attempts = pending.attempts.saturating_add(1);
        if success {
            self.last_open_written_at = Some(now);
            self.host_requested_stream_open = true;
            // MIC_OPEN 捕获模式由宿主申请固定 stream 0（续期也走 0E 00）；在远端
            // 回 AUDIO_START 前先记住它，断连/超时/中止时才能按精确 id 成对关闭。
            if self.host_stream_id.is_none() {
                self.host_stream_id = Some(0x00);
            }
            pending.stage = PendingStage::WaitResponse { due: now + timeout };
            ChromecastOpenWriteOutcome::WaitingResponse
        } else if pending.attempts >= MAX_OPEN_ATTEMPTS {
            self.pending_latch = None;
            self.last_open_written_at = None;
            self.host_requested_stream_open = false;
            let _ = self.arbiter.latch_resolved(false);
            ChromecastOpenWriteOutcome::Failed
        } else {
            pending.stage = PendingStage::RetryDelay {
                due: now + OPEN_RETRY_DELAY,
            };
            ChromecastOpenWriteOutcome::RetryScheduled
        }
    }

    pub fn on_microphone_open_error(&mut self) -> Vec<u8> {
        self.pending_latch = None;
        self.last_open_written_at = None;
        self.host_requested_stream_open = false;
        self.last_host_grant_at = None;
        let _ = self.arbiter.latch_resolved(false);
        let ids = self.take_streams_for_close();
        self.reset_stream_state();
        ids
    }

    /// 取出需要 `MIC_CLOSE` 的精确 stream id，并清理流状态（保留交互模型）。
    pub fn take_streams_for_close(&mut self) -> Vec<u8> {
        let mut ids = Vec::new();
        if let Some(id) = self.physical_stream_id.take() {
            ids.push(id);
        }
        if let Some(id) = self.host_stream_id.take() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for id in self.extra_host_stream_ids.drain(..) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        self.pending_latch = None;
        self.last_open_written_at = None;
        self.host_requested_stream_open = false;
        self.last_host_grant_at = None;
        self.stream_origin = ChromecastStreamOrigin::None;
        ids
    }

    pub fn reset_stream_state(&mut self) {
        let mode = self.mode;
        self.arbiter = ChromecastVoiceArbiter::default();
        self.arbiter.set_mode(mode);
        self.stream_origin = ChromecastStreamOrigin::None;
        self.physical_stream_id = None;
        self.host_stream_id = None;
        self.host_requested_stream_open = false;
        self.pending_latch = None;
        self.last_open_written_at = None;
        self.last_host_grant_at = None;
        self.extra_host_stream_ids.clear();
        // 保留 last_hold_release_at：StreamStopped 处理后会调用本方法，而回弹流
        // 正好落在松键后的 150 ms 窗口内，清掉就拦不住了；过期时间戳自然失效。
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready_runtime() -> (ChromecastVoiceRuntime, Instant) {
        let mut runtime = ChromecastVoiceRuntime::default();
        let now = Instant::now();
        runtime.capabilities_ready(0x0100, CHROMECAST_HTT_INTERACTION);
        (runtime, now)
    }

    fn grant_host_stream(runtime: &mut ChromecastVoiceRuntime, now: Instant, id: u8) {
        let due = runtime.next_deadline().expect("settle deadline");
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        assert!(runtime.try_consume_host_stream_grant(now, id));
    }

    #[test]
    fn first_tap_latches_host_stream_and_second_tap_stops() {
        let (mut runtime, now) = ready_runtime();
        assert_eq!(
            runtime.on_stream_start(now, 0x03, 0x0C),
            ChromecastStartOutcome::BeginFirstPress
        );
        assert!(runtime.recognition_open());
        assert_eq!(runtime.keepalive_stream_id(0x0C), 0x0C);

        let release = now + Duration::from_millis(150);
        assert_eq!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch {
                close_physical: Some(0x0C)
            }
        );
        assert!(runtime.recognition_open());
        let settle_due = runtime.next_deadline().expect("settle deadline");
        assert_eq!(settle_due, release + LATCH_SETTLE_DELAY);
        assert_eq!(runtime.poll_due(release), None);

        assert_eq!(
            runtime.poll_due(settle_due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(settle_due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        let grant_at = settle_due + Duration::from_millis(40);
        assert!(runtime.try_consume_host_stream_grant(grant_at, 0x0D));
        assert!(runtime.recognition_open());
        assert!(runtime.host_stream_is_open());
        assert_eq!(runtime.keepalive_stream_id(0x0D), 0x00);

        let second_down = grant_at + Duration::from_secs(2);
        assert_eq!(
            runtime.on_stream_start(second_down, 0x03, 0x0E),
            ChromecastStartOutcome::SustainedSecondPress
        );
        assert_eq!(runtime.keepalive_stream_id(0x0E), 0x0E);
        let second_up = second_down + Duration::from_millis(150);
        assert_eq!(
            runtime.on_stream_stopped(second_up, 0x02),
            ChromecastStopOutcome::Stop {
                close_physical: Some(0x0E),
                close_host: Some(0x0D),
                end: ChromecastVoiceEnd::ToggleSecondTap,
            }
        );
        assert!(!runtime.recognition_open());
        assert_eq!(runtime.next_deadline(), None);
    }

    #[test]
    fn latch_microphone_open_waits_while_second_gesture_is_down() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(120);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch { .. }
        ));
        let settle = runtime.next_deadline().unwrap();
        let second_down = settle - Duration::from_millis(50);
        assert_eq!(
            runtime.on_stream_start(second_down, 0x03, 0x0E),
            ChromecastStartOutcome::SustainedSecondPress
        );
        assert_eq!(runtime.poll_due(settle), None);
        let deferred = runtime.next_deadline().expect("deferred deadline");
        assert!(deferred > settle);
        assert!(!runtime.host_stream_is_open());
        let second_up = settle + Duration::from_millis(30);
        assert!(matches!(
            runtime.on_stream_stopped(second_up, 0x02),
            ChromecastStopOutcome::Debounced { .. } | ChromecastStopOutcome::Stop { .. }
        ));
        assert_eq!(
            runtime.poll_due(deferred + Duration::from_millis(20)),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
    }

    #[test]
    fn rapid_second_tap_within_latch_grace_is_debounced() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(120);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch { .. }
        ));
        let due = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        assert!(runtime.try_consume_host_stream_grant(due + Duration::from_millis(20), 0x0D));
        // 注意 release 时 arbiter.latched_at 是 release，200ms 后按下落在 0.6s 内。
        let quick_down = release + Duration::from_millis(200);
        assert_eq!(
            runtime.on_stream_start(quick_down, 0x03, 0x0E),
            ChromecastStartOutcome::SustainedSecondPress
        );
        let quick_up = quick_down + Duration::from_millis(100);
        assert_eq!(
            runtime.on_stream_stopped(quick_up, 0x02),
            ChromecastStopOutcome::Debounced {
                close_physical: Some(0x0E)
            }
        );
        assert!(runtime.recognition_open());
        assert!(runtime.host_stream_is_open());
        assert_eq!(runtime.keepalive_stream_id(0x00), 0x00);

        let later_down = release + Duration::from_secs(2);
        assert_eq!(
            runtime.on_stream_start(later_down, 0x03, 0x0F),
            ChromecastStartOutcome::SustainedSecondPress
        );
        assert_eq!(
            runtime.on_stream_stopped(later_down + Duration::from_millis(100), 0x02),
            ChromecastStopOutcome::Stop {
                close_physical: Some(0x0F),
                close_host: Some(0x0D),
                end: ChromecastVoiceEnd::ToggleSecondTap,
            }
        );
    }

    #[test]
    fn silence_stop_arms_normal_toggle_stop_without_physical_release() {
        let (mut runtime, now) = ready_runtime();
        let _ = runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(100);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch { .. }
        ));
        let due = runtime.next_deadline().expect("settle deadline");
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        let grant_at = due + Duration::from_millis(40);
        assert!(runtime.try_consume_host_stream_grant(grant_at, 0x0D));
        assert!(runtime.recognition_open());
        assert!(runtime.prepare_silence_stop());
        let outcome = runtime.on_stream_stopped(grant_at + Duration::from_secs(1), 0x02);
        assert!(matches!(
            outcome,
            ChromecastStopOutcome::Stop {
                end: ChromecastVoiceEnd::ToggleSecondTap,
                ..
            }
        ));
        assert!(!runtime.recognition_open());
        assert!(!runtime.prepare_silence_stop());
    }

    #[test]
    fn microphone_open_retries_then_fails_after_max_attempts() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(100);
        let _ = runtime.on_stream_stopped(release, 0x02);
        let settle = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(settle),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(settle, false),
            ChromecastOpenWriteOutcome::RetryScheduled
        );
        let retry = runtime.next_deadline().unwrap();
        assert_eq!(retry, settle + OPEN_RETRY_DELAY);
        assert_eq!(
            runtime.poll_due(retry),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(retry, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        let timeout = runtime.next_deadline().unwrap();
        assert_eq!(timeout, retry + OPEN_RESPONSE_TIMEOUT);
        assert_eq!(
            runtime.poll_due(timeout),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(timeout, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        let last_timeout = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(last_timeout),
            Some(ChromecastTimerAction::LatchFailed)
        );
        assert!(!runtime.recognition_open());
        assert!(!runtime.has_pending_latch());
    }

    #[test]
    fn grant_outside_window_is_not_consumed_as_host_stream() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let _ = runtime.on_stream_stopped(now + Duration::from_millis(100), 0x02);
        let settle = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(settle),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(settle, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        let late = settle + HOST_STREAM_GRANT_WINDOW + Duration::from_millis(1);
        assert!(!runtime.try_consume_host_stream_grant(late, 0x0D));
        assert_eq!(
            runtime.on_stream_start(late, 0x03, 0x0E),
            ChromecastStartOutcome::SustainedSecondPress
        );
    }

    #[test]
    fn host_grant_does_not_create_second_gesture_and_keepalive_uses_zero() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let _ = runtime.on_stream_stopped(now + Duration::from_millis(80), 0x02);
        let due = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        assert!(runtime.try_consume_host_stream_grant(due + Duration::from_millis(40), 0x0D));
        assert!(!runtime.is_tracking_gesture());
        assert!(runtime.recognition_open());
        assert_eq!(runtime.keepalive_stream_id(0x0D), 0x00);
    }

    #[test]
    fn nonphysical_stream_stop_is_ignored_while_latching() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(150);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch { .. }
        ));
        // 宿主 MIC_CLOSE 后远端回 AUDIO_STOP reason=0x00：必须忽略并继续等待 MIC_OPEN。
        assert_eq!(
            runtime.on_stream_stopped(release + Duration::from_millis(30), 0x00),
            ChromecastStopOutcome::Ignore
        );
        assert!(runtime.recognition_open());
        assert!(runtime.has_pending_latch());
        assert_eq!(
            runtime.on_stream_stopped(release + Duration::from_millis(40), 0x08),
            ChromecastStopOutcome::Ignore
        );
        // 忽略后仍可按原时点发出 MIC_OPEN 并拿到宿主持续流。
        let due = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        assert!(runtime.try_consume_host_stream_grant(due + Duration::from_millis(20), 0x0D));
        assert!(runtime.recognition_open());
        assert!(runtime.host_stream_is_open());
    }

    #[test]
    fn superseded_stream_stop_keeps_recognition_for_handoff() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        assert_eq!(
            runtime.on_stream_stopped(now + Duration::from_millis(50), 0x04),
            ChromecastStopOutcome::Ignore
        );
        assert!(runtime.recognition_open());
        assert!(runtime.is_tracking_gesture());
    }

    #[test]
    fn non_toggle_interaction_keeps_legacy_path() {
        let mut runtime = ChromecastVoiceRuntime::default();
        let now = Instant::now();
        runtime.capabilities_ready(0x0100, 0x00);
        assert!(!runtime.is_managed_interaction());
        assert_eq!(
            runtime.on_stream_start(now, 0x03, 0x0C),
            ChromecastStartOutcome::Unsupported
        );
        assert_eq!(runtime.keepalive_stream_id(0x0C), 0x0C);
    }

    #[test]
    fn hold_mode_ends_on_physical_release_without_latching() {
        let (mut runtime, now) = ready_runtime();
        runtime.set_mode(ChromecastVoiceMode::Hold);
        assert_eq!(runtime.mode(), ChromecastVoiceMode::Hold);
        assert_eq!(
            runtime.on_stream_start(now, 0x03, 0x0C),
            ChromecastStartOutcome::BeginFirstPress
        );
        assert!(runtime.recognition_open());
        assert_eq!(runtime.keepalive_stream_id(0x0C), 0x0C);
        let release = now + Duration::from_millis(850);
        assert_eq!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Stop {
                close_physical: Some(0x0C),
                close_host: None,
                end: ChromecastVoiceEnd::HoldRelease,
            }
        );
        assert!(!runtime.recognition_open());
        assert!(!runtime.is_latched());
        assert_eq!(runtime.next_deadline(), None);
    }

    #[test]
    fn hold_release_bounce_stream_is_ignored_within_window() {
        let (mut runtime, now) = ready_runtime();
        runtime.set_mode(ChromecastVoiceMode::Hold);
        assert_eq!(
            runtime.on_stream_start(now, 0x03, 0x0C),
            ChromecastStartOutcome::BeginFirstPress
        );
        let release = now + Duration::from_millis(850);
        assert_eq!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Stop {
                close_physical: Some(0x0C),
                close_host: None,
                end: ChromecastVoiceEnd::HoldRelease,
            }
        );
        // 真机：松键后 12–43 ms 内固件再发一条 AUDIO_START + 很快 AUDIO_STOP。
        runtime.reset_stream_state();
        // ble.rs 处理新 Control 报文前会再调一次 set_mode（模式未变）。
        runtime.set_mode(ChromecastVoiceMode::Hold);
        let bounce = release + Duration::from_millis(43);
        assert_eq!(
            runtime.on_stream_start(bounce, 0x03, 0x0D),
            ChromecastStartOutcome::BounceIgnored
        );
        assert!(!runtime.recognition_open());
        assert_eq!(
            runtime.on_stream_stopped(bounce + Duration::from_millis(30), 0x02),
            ChromecastStopOutcome::Ignore
        );
        // 窗口之外的正常再按仍开启新手势。
        let next_press = release + Duration::from_millis(400);
        assert_eq!(
            runtime.on_stream_start(next_press, 0x03, 0x0E),
            ChromecastStartOutcome::BeginFirstPress
        );
        assert!(runtime.recognition_open());
    }

    #[test]
    fn switching_between_modes_preserves_mode_across_capabilities_reset() {
        let (mut runtime, _now) = ready_runtime();
        runtime.set_mode(ChromecastVoiceMode::Hold);
        runtime.capabilities_ready(0x0100, CHROMECAST_HTT_INTERACTION);
        assert_eq!(runtime.mode(), ChromecastVoiceMode::Hold);
        runtime.set_mode(ChromecastVoiceMode::Toggle);
        runtime.reset_stream_state();
        assert_eq!(runtime.mode(), ChromecastVoiceMode::Toggle);
    }

    #[test]
    fn successful_mic_open_tracks_stream_zero_for_close_before_grant() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(120);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch {
                close_physical: Some(0x0C)
            }
        ));
        let due = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        // 远端尚未回 AUDIO_START 就断连/中止：宿主申请的 stream 0 仍须被关闭。
        assert_eq!(runtime.take_streams_for_close(), vec![0x00]);
    }

    #[test]
    fn slow_link_latch_waits_longer_before_mic_open_retry() {
        let (mut runtime, now) = ready_runtime();
        runtime.set_slow_link(true);
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(120);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch { .. }
        ));
        let settle = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(settle),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(settle, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        assert_eq!(
            runtime.poll_due(settle + OPEN_RESPONSE_TIMEOUT),
            None,
            "慢链路不能在 0.4 秒时提前重发 MIC_OPEN"
        );
        assert_eq!(
            runtime.poll_due(settle + SLOW_LINK_OPEN_RESPONSE_TIMEOUT - Duration::from_millis(1)),
            None
        );
        assert_eq!(
            runtime.poll_due(settle + SLOW_LINK_OPEN_RESPONSE_TIMEOUT),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
    }

    #[test]
    fn extra_host_stream_after_grant_replaces_host_stream_without_second_tap() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let release = now + Duration::from_millis(120);
        assert!(matches!(
            runtime.on_stream_stopped(release, 0x02),
            ChromecastStopOutcome::Latch { .. }
        ));
        let due = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        let grant_at = due + Duration::from_millis(40);
        assert!(runtime.try_consume_host_stream_grant(grant_at, 0x29));
        let duplicate_at = grant_at + Duration::from_millis(25);
        assert_eq!(
            runtime.try_replace_host_stream(duplicate_at, 0x03, 0x2A),
            Some(ChromecastStartOutcome::HostStreamReplaced {
                replaced_host: Some(0x29)
            })
        );
        assert!(!runtime.is_tracking_gesture());
        assert!(runtime.recognition_open());
        assert!(runtime.host_stream_is_open());
        assert_eq!(runtime.keepalive_stream_id(0x2A), 0x00);

        let second_down = duplicate_at + Duration::from_secs(2);
        assert_eq!(
            runtime.on_stream_start(second_down, 0x03, 0x2B),
            ChromecastStartOutcome::SustainedSecondPress
        );
        let second_up = second_down + Duration::from_millis(100);
        assert_eq!(
            runtime.on_stream_stopped(second_up, 0x02),
            ChromecastStopOutcome::Stop {
                close_physical: Some(0x2B),
                close_host: Some(0x2A),
                end: ChromecastVoiceEnd::ToggleSecondTap,
            }
        );
        assert_eq!(runtime.take_extra_host_streams(), vec![0x29]);
    }

    #[test]
    fn extra_host_stream_outside_replacement_window_is_real_second_tap() {
        let (mut runtime, now) = ready_runtime();
        runtime.on_stream_start(now, 0x03, 0x0C);
        let _ = runtime.on_stream_stopped(now + Duration::from_millis(100), 0x02);
        let due = runtime.next_deadline().unwrap();
        assert_eq!(
            runtime.poll_due(due),
            Some(ChromecastTimerAction::WriteMicrophoneOpen)
        );
        assert_eq!(
            runtime.on_open_write_result(due, true),
            ChromecastOpenWriteOutcome::WaitingResponse
        );
        assert!(runtime.try_consume_host_stream_grant(due + Duration::from_millis(40), 0x29));
        let late = due
            + Duration::from_millis(40)
            + HOST_STREAM_REPLACEMENT_WINDOW
            + Duration::from_millis(1);
        assert_eq!(runtime.try_replace_host_stream(late, 0x03, 0x2C), None);
        assert_eq!(
            runtime.on_stream_start(late, 0x03, 0x2C),
            ChromecastStartOutcome::SustainedSecondPress
        );
    }
}
