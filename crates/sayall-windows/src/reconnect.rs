use std::time::{Duration, Instant};

/// 连接成功后满这么久才认为“稳定”，下次断开重置自动恢复预算。
const RECOVERY_STABLE_CONNECTION: Duration = Duration::from_secs(30);

/// 每台遥控器的有限自动恢复预算（对齐 Mac `RemoteConnectionRecovery`）：
/// 一个恢复窗口内最多 3 次握手、最长 60 秒；耗尽后暂停，等待手动连接或
/// 真实 HID 出现/按键触发的受冷却辅助恢复。
#[derive(Debug, Clone)]
pub struct RecoveryBudget {
    window: Duration,
    max_attempts: u32,
    assist_cooldown: Duration,
    deadline: Option<Instant>,
    attempts: Vec<Instant>,
    paused: bool,
    ready_at: Option<Instant>,
    last_assist: Option<Instant>,
}

impl RecoveryBudget {
    pub fn new(window: Duration, max_attempts: u32, assist_cooldown: Duration) -> Self {
        Self {
            window,
            max_attempts: max_attempts.max(1),
            assist_cooldown,
            deadline: None,
            attempts: Vec::new(),
            paused: false,
            ready_at: None,
            last_assist: None,
        }
    }

    fn prune(&mut self, now: Instant) {
        let window = self.window;
        self.attempts
            .retain(|attempt| now.saturating_duration_since(*attempt) < window);
    }

    /// 启动/手动连接：开始一个新的自动恢复窗口。
    pub fn start_episode(&mut self, now: Instant) {
        self.attempts.clear();
        self.paused = false;
        self.ready_at = None;
        self.last_assist = None;
        self.deadline = Some(now + self.window);
    }

    /// 重置（显式断开/停止自动重连）。
    pub fn reset(&mut self) {
        self.attempts.clear();
        self.paused = false;
        self.ready_at = None;
        self.last_assist = None;
        self.deadline = None;
    }

    /// 已暂停的历史设备遇到真实按键 / HID 出现 / 链路恢复观察：给一次新的受冷却窗口。
    pub fn start_assisted(&mut self, now: Instant) -> bool {
        if !self.paused {
            return false;
        }
        if self
            .last_assist
            .is_some_and(|last| now.saturating_duration_since(last) < self.assist_cooldown)
        {
            return false;
        }
        self.last_assist = Some(now);
        self.attempts.clear();
        self.paused = false;
        self.ready_at = None;
        self.deadline = Some(now + self.window);
        true
    }

    pub fn note_connected(&mut self, now: Instant) {
        self.ready_at = Some(now);
        self.paused = false;
        self.deadline = None;
    }

    /// 收到设备断开/掉线：稳定连接（≥30 秒）后重置预算；短暂 Ready 的抖动
    /// 保留原有失败计数，避免刚连上又掉线的设备无限刷新预算。
    pub fn note_disconnected(&mut self, now: Instant) {
        let stable = self.ready_at.take().is_some_and(|ready| {
            now.saturating_duration_since(ready) >= RECOVERY_STABLE_CONNECTION
        });
        if self.paused {
            return;
        }
        if stable {
            self.attempts.clear();
            self.deadline = Some(now + self.window);
        } else if self.deadline.is_none() {
            self.deadline = Some(now + self.window);
        }
    }

    /// 记一次真正发起过的握手/连接尝试（扫描门跳过的缺席轮不算）。
    pub fn record_attempt(&mut self, now: Instant) {
        self.prune(now);
        self.attempts.push(now);
        if !self.paused && self.deadline.is_none() {
            self.deadline = Some(now + self.window);
        }
    }

    /// 下一次自动重连是否仍在预算内；超时/满 3 次/下一次会越过窗口时进入暂停。
    pub fn can_schedule(&mut self, now: Instant, delay: Duration) -> bool {
        if self.paused {
            return false;
        }
        self.prune(now);
        let Some(deadline) = self.deadline else {
            return true;
        };
        if now >= deadline
            || self.attempts.len() as u32 >= self.max_attempts
            || now + delay >= deadline
        {
            self.paused = true;
            self.deadline = None;
            return false;
        }
        true
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.deadline = None;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn attempts_in_window(&mut self, now: Instant) -> u32 {
        self.prune(now);
        self.attempts.len() as u32
    }

    /// 系统睡眠唤醒：开启一个新的有限恢复窗口。
    ///
    /// 对齐 Mac `RemoteConnectionRecovery`：真实唤醒是生命周期事件而非失败握手，
    /// 自动失败预算已经耗尽（paused）也不能阻挡这次唤醒后的恢复窗口；否则用户
    /// 唤醒电脑后会一直停在「未连接」，只能靠手动连接或实体按键挽救。
    pub fn resume_after_suspend(&mut self, now: Instant) {
        self.attempts.clear();
        self.paused = false;
        self.ready_at = None;
        self.deadline = Some(now + self.window);
    }
}

#[derive(Debug, Clone)]
pub struct ReconnectBackoff {
    base_delay: Duration,
    max_delay: Duration,
    next_delay: Duration,
    attempt: u32,
}

impl ReconnectBackoff {
    pub fn new(base_delay: Duration, max_delay: Duration) -> Self {
        let max_delay = max_delay.max(base_delay);
        Self {
            base_delay,
            max_delay,
            next_delay: base_delay,
            attempt: 0,
        }
    }

    pub fn reset(&mut self) {
        self.next_delay = self.base_delay;
        self.attempt = 0;
    }

    pub fn schedule_next(&mut self) -> (u32, Duration) {
        self.schedule_next_capped(self.max_delay)
    }

    /// 取下一档退避，但不超过 `cap`。
    ///
    /// 用于「无线电正常、目标不在空口」态（2026-12-11 现场）：此时连接失败
    /// 与链路/驱动无关，唯一的变量是用户何时按键唤醒遥控器，所以空等没有收益，
    /// 应把连接请求保持近乎常开。`cap >= base_delay` 时基础间隔不受影响；
    /// 内部 `next_delay` 仍按 2 的幂推进，上限解除后立刻回到原序列。
    pub fn schedule_next_capped(&mut self, cap: Duration) -> (u32, Duration) {
        self.attempt = self.attempt.saturating_add(1);
        let delay = self.next_delay.min(cap);
        self.next_delay = self
            .next_delay
            .checked_mul(2)
            .unwrap_or(self.max_delay)
            .min(self.max_delay);
        (self.attempt, delay)
    }

    /// 当前连续失败次数（自上次成功/重置起）。
    pub fn attempt(&self) -> u32 {
        self.attempt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_failures_back_off_to_the_cap() {
        let mut backoff = ReconnectBackoff::new(Duration::from_secs(2), Duration::from_secs(30));

        assert_eq!(backoff.schedule_next(), (1, Duration::from_secs(2)));
        assert_eq!(backoff.schedule_next(), (2, Duration::from_secs(4)));
        assert_eq!(backoff.schedule_next(), (3, Duration::from_secs(8)));
        assert_eq!(backoff.schedule_next(), (4, Duration::from_secs(16)));
        assert_eq!(backoff.schedule_next(), (5, Duration::from_secs(30)));
        assert_eq!(backoff.schedule_next(), (6, Duration::from_secs(30)));
    }

    #[test]
    fn absent_target_cap_keeps_the_next_attempt_short() {
        // 2026-12-11 现场：遥控器睡了一夜不在空口，连续 5 轮各 7.8 秒的连接
        // 失败之间还空等了 2/4/8/16/30 秒，共 77.5 秒。此时失败与链路/驱动
        // 无关，唯一变量是用户何时按键唤醒遥控器——空等毫无收益。
        let mut backoff = ReconnectBackoff::new(Duration::from_secs(2), Duration::from_secs(30));

        // 基础间隔本来就小于上限：不受影响。
        assert_eq!(
            backoff.schedule_next_capped(Duration::from_secs(3)),
            (1, Duration::from_secs(2))
        );
        // 之后一律压到上限，而不是继续按 2 的幂空等。
        assert_eq!(
            backoff.schedule_next_capped(Duration::from_secs(3)),
            (2, Duration::from_secs(3))
        );
        assert_eq!(
            backoff.schedule_next_capped(Duration::from_secs(3)),
            (3, Duration::from_secs(3))
        );
        // 上限解除后回到正常序列：内部仍按 2 的幂推进，不被"永久 3 秒"污染。
        assert_eq!(
            backoff.schedule_next_capped(Duration::from_secs(30)),
            (4, Duration::from_secs(16))
        );
    }

    #[test]
    fn successful_connection_resets_attempt_and_delay() {
        let mut backoff = ReconnectBackoff::new(Duration::from_secs(2), Duration::from_secs(30));
        let _ = backoff.schedule_next();
        let _ = backoff.schedule_next();

        backoff.reset();

        assert_eq!(backoff.schedule_next(), (1, Duration::from_secs(2)));
    }

    #[test]
    fn recovery_budget_pauses_after_three_attempts_in_window() {
        let base = Instant::now();
        let mut budget = RecoveryBudget::new(Duration::from_secs(60), 3, Duration::from_secs(5));
        budget.start_episode(base);
        assert!(budget.can_schedule(base, Duration::from_secs(2)));
        budget.record_attempt(base);
        assert!(budget.can_schedule(base + Duration::from_secs(2), Duration::from_secs(4)));
        budget.record_attempt(base + Duration::from_secs(2));
        assert!(budget.can_schedule(base + Duration::from_secs(6), Duration::from_secs(8)));
        budget.record_attempt(base + Duration::from_secs(6));
        assert!(!budget.can_schedule(base + Duration::from_secs(14), Duration::from_secs(1)));
        assert!(budget.is_paused());
        // 暂停后自动重连不再安排。
        assert!(!budget.can_schedule(base + Duration::from_secs(15), Duration::from_secs(1)));
    }

    #[test]
    fn recovery_budget_window_expires_even_without_handshakes() {
        let base = Instant::now();
        let mut budget = RecoveryBudget::new(Duration::from_secs(60), 3, Duration::from_secs(5));
        budget.start_episode(base);
        // 缺席扫描不计握手，但窗口到期后必须暂停。
        assert!(budget.can_schedule(base + Duration::from_secs(59), Duration::from_millis(150)));
        assert!(!budget.can_schedule(base + Duration::from_secs(60), Duration::from_millis(150)));
        assert!(budget.is_paused());
    }

    #[test]
    fn recovery_budget_assisted_resume_has_cooldown_and_only_assists_paused() {
        let base = Instant::now();
        let mut budget = RecoveryBudget::new(Duration::from_secs(60), 3, Duration::from_secs(5));
        budget.start_episode(base);
        assert!(!budget.start_assisted(base), "未暂停时辅助恢复不生效");
        for index in 0..3u64 {
            budget.record_attempt(base + Duration::from_secs(index));
        }
        assert!(!budget.can_schedule(base + Duration::from_secs(4), Duration::from_secs(1)));
        assert!(budget.start_assisted(base + Duration::from_secs(10)));
        assert!(!budget.is_paused());
        assert!(budget.can_schedule(base + Duration::from_secs(10), Duration::from_secs(1)));
        // 冷却窗内不重复辅助恢复。
        budget.pause();
        assert!(!budget.start_assisted(base + Duration::from_secs(12)));
        assert!(budget.start_assisted(base + Duration::from_secs(16)));
    }

    #[test]
    fn recovery_budget_stable_connection_resets_but_brief_ready_does_not() {
        let base = Instant::now();
        let mut budget = RecoveryBudget::new(Duration::from_secs(60), 3, Duration::from_secs(5));
        budget.start_episode(base);
        budget.record_attempt(base);
        budget.record_attempt(base + Duration::from_secs(1));
        budget.note_connected(base + Duration::from_secs(2));
        budget.note_disconnected(base + Duration::from_secs(12));
        assert_eq!(budget.attempts_in_window(base + Duration::from_secs(12)), 2);
        budget.note_connected(base + Duration::from_secs(13));
        budget.note_disconnected(base + Duration::from_secs(44));
        assert_eq!(budget.attempts_in_window(base + Duration::from_secs(44)), 0);
    }

    #[test]
    fn recovery_budget_system_wake_bypasses_exhausted_budget() {
        let base = Instant::now();
        let mut budget = RecoveryBudget::new(Duration::from_secs(60), 3, Duration::from_secs(5));
        budget.start_episode(base);
        for index in 0..3u64 {
            budget.record_attempt(base + Duration::from_secs(index));
        }
        assert!(!budget.can_schedule(base + Duration::from_secs(4), Duration::from_secs(1)));
        assert!(budget.is_paused());

        // 对齐 Mac：唤醒后仍开启一个新的有限窗口，不被历史暂停阻挡。
        budget.resume_after_suspend(base + Duration::from_secs(10));
        assert!(!budget.is_paused());
        assert!(budget.can_schedule(base + Duration::from_secs(10), Duration::from_secs(1)));
        // 新窗口仍是有限的：再次耗尽后照样暂停。
        for index in 0..3u64 {
            budget.record_attempt(base + Duration::from_secs(10 + index));
        }
        assert!(!budget.can_schedule(base + Duration::from_secs(14), Duration::from_secs(1)));
        assert!(budget.is_paused());
    }
}
