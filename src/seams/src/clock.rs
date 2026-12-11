use std::time::Instant;

use hikari_subtitle::DocumentTime;

const MIN_RATE: f64 = 0.0625;
const MAX_RATE: f64 = 16.0;

/// Inclusive-start, exclusive-end playback loop range in microseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackRangeUs {
    pub start_us: i64,
    pub end_us: i64,
}

impl PlaybackRangeUs {
    pub const fn new(start_us: i64, end_us: i64) -> Self {
        Self { start_us, end_us }
    }

    pub const fn from_ms(start_ms: i64, end_ms: i64) -> Self {
        Self {
            start_us: start_ms.saturating_mul(1_000),
            end_us: end_ms.saturating_mul(1_000),
        }
    }

    pub const fn is_valid(self) -> bool {
        self.end_us > self.start_us
    }

    pub const fn duration_us(self) -> i64 {
        self.end_us.saturating_sub(self.start_us)
    }

    pub const fn start_ms(self) -> i64 {
        self.start_us / 1_000
    }

    pub const fn end_ms(self) -> i64 {
        self.end_us / 1_000
    }
}

/// Shared monotonic playback clock in microsecond precision, decoupled from video and audio panels.
#[derive(Clone, Copy, Debug)]
pub struct PlaybackClock {
    anchor_pts_us: i64,
    anchor_instant: Instant,
    rate: f64,
    playing: bool,
    loop_range_us: Option<PlaybackRangeUs>,
    audio_offset_us: i64,
    generation: u64,
}

impl PlaybackClock {
    pub fn new(now: Instant) -> Self {
        Self {
            anchor_pts_us: 0,
            anchor_instant: now,
            rate: 1.0,
            playing: false,
            loop_range_us: None,
            audio_offset_us: 0,
            generation: 1,
        }
    }

    pub const fn anchor_pts_us(&self) -> i64 {
        self.anchor_pts_us
    }

    pub const fn anchor_ms(&self) -> i64 {
        self.anchor_pts_us / 1_000
    }

    pub const fn anchor_instant(&self) -> Instant {
        self.anchor_instant
    }

    pub const fn rate(&self) -> f64 {
        self.rate
    }

    pub const fn is_playing(&self) -> bool {
        self.playing
    }

    pub const fn loop_range_us(&self) -> Option<PlaybackRangeUs> {
        self.loop_range_us
    }

    pub const fn audio_offset_us(&self) -> i64 {
        self.audio_offset_us
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Computes the current playback position in microseconds without allocating.
    #[inline]
    pub fn position_us(&self, now: Instant) -> i64 {
        let base = if self.playing {
            let elapsed_s = now
                .saturating_duration_since(self.anchor_instant)
                .as_secs_f64();
            let delta_us = (elapsed_s * 1_000_000.0 * self.rate).round();
            let delta = if delta_us.is_finite() {
                delta_us.clamp(i64::MIN as f64, i64::MAX as f64) as i64
            } else {
                0
            };
            self.anchor_pts_us
                .saturating_add(delta)
                .saturating_add(self.audio_offset_us)
        } else {
            self.anchor_pts_us
        };

        let clamped = base.max(0);
        if self.playing
            && let Some(range) = self.loop_range_us
            && range.is_valid()
            && clamped >= range.start_us
        {
            let span = range.duration_us();
            let offset = (clamped - range.start_us).rem_euclid(span);
            return range.start_us.saturating_add(offset);
        }
        clamped
    }

    /// Computes the current playback position in milliseconds without allocating.
    #[inline]
    pub fn position_ms(&self, now: Instant) -> i64 {
        self.position_us(now) / 1_000
    }

    #[inline]
    pub fn position(&self, now: Instant) -> DocumentTime {
        DocumentTime::from_microseconds(self.position_us(now))
    }

    pub fn seek_us(&mut self, pts_us: i64, now: Instant) {
        self.anchor_pts_us = pts_us.max(0);
        self.anchor_instant = now;
        self.audio_offset_us = 0;
        self.bump();
    }

    pub fn seek_ms(&mut self, ms: i64, now: Instant) {
        self.seek_us(ms.saturating_mul(1_000), now);
    }

    pub fn play_us(&mut self, at_pts_us: i64, now: Instant) {
        self.anchor_pts_us = at_pts_us.max(0);
        self.anchor_instant = now;
        self.audio_offset_us = 0;
        self.playing = true;
        self.bump();
    }

    pub fn play_ms(&mut self, at_ms: i64, now: Instant) {
        self.play_us(at_ms.saturating_mul(1_000), now);
    }

    pub fn resume(&mut self, now: Instant) {
        if self.playing {
            return;
        }
        self.anchor_instant = now;
        self.audio_offset_us = 0;
        self.playing = true;
        self.bump();
    }

    pub fn pause(&mut self, now: Instant) {
        if !self.playing {
            return;
        }
        self.anchor_pts_us = self.position_us(now);
        self.anchor_instant = now;
        self.audio_offset_us = 0;
        self.playing = false;
        self.bump();
    }

    /// Updates playback rate while re-anchoring at the current position to avoid discontinuities.
    pub fn set_rate(&mut self, rate: f64, now: Instant) {
        if !rate.is_finite() || rate <= 0.0 {
            return;
        }
        let clamped = rate.clamp(MIN_RATE, MAX_RATE);
        if (clamped - self.rate).abs() < f64::EPSILON {
            return;
        }
        self.anchor_pts_us = self.position_us(now);
        self.anchor_instant = now;
        self.audio_offset_us = 0;
        self.rate = clamped;
        self.bump();
    }

    pub fn set_loop_range_us(&mut self, range: Option<PlaybackRangeUs>) {
        let normalized = range.filter(|r| r.is_valid());
        if self.loop_range_us == normalized {
            return;
        }
        self.loop_range_us = normalized;
        self.bump();
    }

    pub fn set_loop_range_ms(&mut self, range: Option<(i64, i64)>) {
        self.set_loop_range_us(range.map(|(s, e)| PlaybackRangeUs::from_ms(s, e)));
    }

    /// Re-anchors the clock to the audio output device's master presentation timestamp.
    pub fn sync_audio_master_us(&mut self, audio_pts_us: i64, now: Instant) {
        self.anchor_pts_us = audio_pts_us.max(0);
        self.anchor_instant = now;
        self.audio_offset_us = 0;
        self.bump();
    }

    pub fn sync_audio_master_ms(&mut self, audio_pts_ms: i64, now: Instant) {
        self.sync_audio_master_us(audio_pts_ms.saturating_mul(1_000), now);
    }

    pub fn set_audio_offset_us(&mut self, offset_us: i64) {
        if self.audio_offset_us == offset_us {
            return;
        }
        self.audio_offset_us = offset_us;
        self.bump();
    }

    pub fn set_audio_offset_ms(&mut self, offset_ms: i64) {
        self.set_audio_offset_us(offset_ms.saturating_mul(1_000));
    }

    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}

impl Default for PlaybackClock {
    fn default() -> Self {
        Self::new(Instant::now())
    }
}
