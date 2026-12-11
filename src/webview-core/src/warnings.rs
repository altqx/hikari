use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MAX_WARNINGS_PER_MINUTE: usize = 20;
pub const WARNING_WINDOW: Duration = Duration::from_secs(60);

/// Sliding-window rate limiter capping a panel's logged warnings at `MAX_WARNINGS_PER_MINUTE`.
#[derive(Debug, Clone, Default)]
pub struct PanelWarningLimiter {
    recent: VecDeque<Instant>,
}

impl PanelWarningLimiter {
    pub fn new() -> Self {
        Self {
            recent: VecDeque::with_capacity(MAX_WARNINGS_PER_MINUTE),
        }
    }

    pub fn allow(&mut self, now: Instant) -> bool {
        while let Some(&oldest) = self.recent.front() {
            if now.saturating_duration_since(oldest) >= WARNING_WINDOW {
                self.recent.pop_front();
            } else {
                break;
            }
        }
        if self.recent.len() >= MAX_WARNINGS_PER_MINUTE {
            return false;
        }
        self.recent.push_back(now);
        true
    }

    pub fn reset(&mut self) {
        self.recent.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_twenty_warnings_per_minute_then_recovers_after_window() {
        let mut limiter = PanelWarningLimiter::new();
        let t0 = Instant::now();
        for _ in 0..MAX_WARNINGS_PER_MINUTE {
            assert!(limiter.allow(t0));
        }
        assert!(!limiter.allow(t0 + Duration::from_secs(10)));
        assert!(limiter.allow(t0 + WARNING_WINDOW));
    }
}
