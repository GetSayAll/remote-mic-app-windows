use std::time::Duration;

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
}
