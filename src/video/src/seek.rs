use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekFrame {
    pub start_us: i64,
    pub duration_us: i64,
}

/// Reports whether a decoded frame at `frame` satisfies a seek to `requested_us` from `previous_us`.
pub fn answers_seek(frame: SeekFrame, requested_us: i64, previous_us: Option<i64>) -> bool {
    let slack = frame.duration_us.saturating_add(1_000);
    if frame.start_us < requested_us.saturating_sub(slack) {
        return false;
    }
    if frame.start_us <= requested_us.saturating_add(slack) {
        return true;
    }
    match previous_us {
        None => true,
        Some(prev) => requested_us >= prev || frame.start_us < prev,
    }
}

/// Coalesces scrub-bar drag moves to at most one seek per `interval`, guaranteeing the release frame.
#[derive(Clone, Copy, Debug)]
pub struct SeekThrottle {
    interval: Duration,
    last: Option<i64>,
    sent: Option<i64>,
    sent_at: Option<Instant>,
    waiting: Option<i64>,
}

impl SeekThrottle {
    pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(50);

    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
            sent: None,
            sent_at: None,
            waiting: None,
        }
    }

    pub const fn interval(&self) -> Duration {
        self.interval
    }

    pub const fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn due(&self) -> Option<Instant> {
        if self.waiting.is_some() {
            self.sent_at.map(|at| at + self.interval)
        } else {
            None
        }
    }

    pub fn move_to(&mut self, frame: i64, now: Instant) -> Option<i64> {
        self.last = Some(frame);
        if self.sent == Some(frame) {
            self.waiting = None;
            return None;
        }
        let elapsed_enough = self
            .sent_at
            .is_none_or(|at| now.saturating_duration_since(at) >= self.interval);
        if elapsed_enough {
            return Some(self.send(frame, now));
        }
        self.waiting = Some(frame);
        None
    }

    pub fn tick(&mut self, now: Instant) -> Option<i64> {
        let due = self.due()?;
        if now < due {
            return None;
        }
        let frame = self.waiting?;
        Some(self.send(frame, now))
    }

    pub fn release(&mut self, now: Instant) -> Option<i64> {
        let last = self.last.take();
        let current = last.is_some()
            && self.sent == last
            && self
                .sent_at
                .is_some_and(|at| now.saturating_duration_since(at) < self.interval);
        self.sent = None;
        self.sent_at = None;
        self.waiting = None;
        if current { None } else { last }
    }

    fn send(&mut self, frame: i64, now: Instant) -> i64 {
        self.sent = Some(frame);
        self.sent_at = Some(now);
        self.waiting = None;
        frame
    }
}

impl Default for SeekThrottle {
    fn default() -> Self {
        Self::new(Self::DEFAULT_INTERVAL)
    }
}
