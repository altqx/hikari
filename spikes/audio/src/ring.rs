use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};

pub struct AudioRing {
    buf: Box<[AtomicU32]>,
    capacity: usize,
    read: AtomicUsize,
    write: AtomicUsize,
}

impl AudioRing {
    pub fn new(capacity_samples: usize) -> Self {
        let capacity = capacity_samples.max(2) + 1;
        let mut v = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            v.push(AtomicU32::new(0));
        }
        Self {
            buf: v.into_boxed_slice(),
            capacity,
            read: AtomicUsize::new(0),
            write: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity - 1
    }

    pub fn clear(&self) {
        let w = self.write.load(Ordering::Acquire);
        self.read.store(w, Ordering::Release);
    }

    pub fn available_read(&self) -> usize {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        if w >= r {
            w - r
        } else {
            self.capacity - r + w
        }
    }

    pub fn available_write(&self) -> usize {
        self.capacity() - self.available_read()
    }

    pub fn push(&self, src: &[f32]) -> usize {
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        let free = if w >= r {
            self.capacity - 1 - (w - r)
        } else {
            r - w - 1
        };
        let n = src.len().min(free);
        if n == 0 {
            return 0;
        }
        let first = n.min(self.capacity - w);
        for (i, &sample) in src[..first].iter().enumerate() {
            self.buf[w + i].store(sample.to_bits(), Ordering::Relaxed);
        }
        for (i, &sample) in src[first..n].iter().enumerate() {
            self.buf[i].store(sample.to_bits(), Ordering::Relaxed);
        }
        let next_w = (w + n) % self.capacity;
        self.write.store(next_w, Ordering::Release);
        n
    }

    pub fn pop(&self, dst: &mut [f32]) -> usize {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        let avail = if w >= r {
            w - r
        } else {
            self.capacity - r + w
        };
        let n = dst.len().min(avail);
        if n > 0 {
            let first = n.min(self.capacity - r);
            for (i, slot) in dst[..first].iter_mut().enumerate() {
                *slot = f32::from_bits(self.buf[r + i].load(Ordering::Relaxed));
            }
            for (i, slot) in dst[first..n].iter_mut().enumerate() {
                *slot = f32::from_bits(self.buf[i].load(Ordering::Relaxed));
            }
            let next_r = (r + n) % self.capacity;
            self.read.store(next_r, Ordering::Release);
        }
        for slot in &mut dst[n..] {
            *slot = 0.0;
        }
        n
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ClockEstimate {
    pub valid: bool,
    pub epoch: u64,
    pub frames_consumed: u64,
    pub ready_frames: u32,
    pub buffer_frames: u32,
    pub callback_ns: u64,
    pub playback_ns: u64,
    pub monotonic_ns: u64,
    pub start_frame: u64,
    pub last_ready_frames_consumed: u64,
    pub last_ready_monotonic_ns: u64,
}

impl ClockEstimate {
    pub fn dac_latency_secs(&self) -> f64 {
        let delta_ns = self.playback_ns.saturating_sub(self.callback_ns);
        (delta_ns as f64) * 1e-9
    }

    pub fn interpolated_frame(&self, now_ns: u64, sample_rate: f64) -> f64 {
        if !self.valid || sample_rate <= 0.0 {
            return self.start_frame as f64;
        }
        let elapsed_secs = (now_ns.saturating_sub(self.monotonic_ns) as f64) * 1e-9;
        let dac_latency = self.dac_latency_secs();
        let heard_offset = (elapsed_secs - dac_latency) * sample_rate;
        let base = self.start_frame as f64 + self.frames_consumed as f64;
        let max_frame = self.start_frame as f64 + self.last_ready_frames_consumed as f64;
        (base + heard_offset).clamp(self.start_frame as f64, max_frame.max(self.start_frame as f64))
    }
}

pub struct AtomicClock {
    seq: AtomicU64,
    valid: AtomicBool,
    epoch: AtomicU64,
    frames_consumed: AtomicU64,
    ready_frames: AtomicU32,
    buffer_frames: AtomicU32,
    callback_ns: AtomicU64,
    playback_ns: AtomicU64,
    monotonic_ns: AtomicU64,
    start_frame: AtomicU64,
    last_ready_frames_consumed: AtomicU64,
    last_ready_monotonic_ns: AtomicU64,
    underruns: AtomicU64,
    discontinuities: AtomicU64,
    callbacks: AtomicU64,
}

impl Default for AtomicClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicClock {
    pub fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            valid: AtomicBool::new(false),
            epoch: AtomicU64::new(1),
            frames_consumed: AtomicU64::new(0),
            ready_frames: AtomicU32::new(0),
            buffer_frames: AtomicU32::new(0),
            callback_ns: AtomicU64::new(0),
            playback_ns: AtomicU64::new(0),
            monotonic_ns: AtomicU64::new(0),
            start_frame: AtomicU64::new(0),
            last_ready_frames_consumed: AtomicU64::new(0),
            last_ready_monotonic_ns: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            discontinuities: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
        }
    }

    pub fn publish(&self, e: &ClockEstimate) {
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        self.valid.store(e.valid, Ordering::Relaxed);
        self.epoch.store(e.epoch, Ordering::Relaxed);
        self.frames_consumed
            .store(e.frames_consumed, Ordering::Relaxed);
        self.ready_frames.store(e.ready_frames, Ordering::Relaxed);
        self.buffer_frames.store(e.buffer_frames, Ordering::Relaxed);
        self.callback_ns.store(e.callback_ns, Ordering::Relaxed);
        self.playback_ns.store(e.playback_ns, Ordering::Relaxed);
        self.monotonic_ns.store(e.monotonic_ns, Ordering::Relaxed);
        self.start_frame.store(e.start_frame, Ordering::Relaxed);
        self.last_ready_frames_consumed
            .store(e.last_ready_frames_consumed, Ordering::Relaxed);
        self.last_ready_monotonic_ns
            .store(e.last_ready_monotonic_ns, Ordering::Relaxed);
        self.seq.store(s.wrapping_add(2), Ordering::Release);
    }

    pub fn snapshot(&self) -> ClockEstimate {
        for _ in 0..64 {
            let s1 = self.seq.load(Ordering::Acquire);
            if (s1 & 1) != 0 {
                std::hint::spin_loop();
                continue;
            }
            let e = ClockEstimate {
                valid: self.valid.load(Ordering::Relaxed),
                epoch: self.epoch.load(Ordering::Relaxed),
                frames_consumed: self.frames_consumed.load(Ordering::Relaxed),
                ready_frames: self.ready_frames.load(Ordering::Relaxed),
                buffer_frames: self.buffer_frames.load(Ordering::Relaxed),
                callback_ns: self.callback_ns.load(Ordering::Relaxed),
                playback_ns: self.playback_ns.load(Ordering::Relaxed),
                monotonic_ns: self.monotonic_ns.load(Ordering::Relaxed),
                start_frame: self.start_frame.load(Ordering::Relaxed),
                last_ready_frames_consumed: self
                    .last_ready_frames_consumed
                    .load(Ordering::Relaxed),
                last_ready_monotonic_ns: self.last_ready_monotonic_ns.load(Ordering::Relaxed),
            };
            fence(Ordering::Acquire);
            let s2 = self.seq.load(Ordering::Acquire);
            if s1 == s2 {
                return e;
            }
        }
        ClockEstimate::default()
    }

    pub fn bump_underrun(&self) {
        self.underruns.fetch_add(1, Ordering::Relaxed);
    }

    pub fn bump_discontinuity(&self) {
        self.discontinuities.fetch_add(1, Ordering::Relaxed);
    }

    pub fn bump_callback(&self) {
        self.callbacks.fetch_add(1, Ordering::Release);
    }

    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    pub fn discontinuities(&self) -> u64 {
        self.discontinuities.load(Ordering::Relaxed)
    }

    pub fn callbacks(&self) -> u64 {
        self.callbacks.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_wraps_and_zero_fills_on_underrun() {
        let ring = AudioRing::new(8);
        assert_eq!(ring.capacity(), 8);

        let a = [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(ring.push(&a), 6);
        assert_eq!(ring.available_read(), 6);

        let mut out = [99.0f32; 4];
        assert_eq!(ring.pop(&mut out), 4);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);

        let b = [7.0f32, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0];
        assert_eq!(ring.push(&b), 6);

        let mut out2 = [99.0f32; 10];
        assert_eq!(ring.pop(&mut out2), 8);
        assert_eq!(
            out2,
            [5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 0.0, 0.0]
        );
    }

    #[test]
    fn seqlock_clock_interpolates_with_dac_latency_and_clamps() {
        let clock = AtomicClock::new();
        let est = ClockEstimate {
            valid: true,
            epoch: 2,
            frames_consumed: 48_000,
            ready_frames: 4_800,
            buffer_frames: 4_800,
            callback_ns: 1_000_000_000,
            playback_ns: 1_020_000_000,
            monotonic_ns: 2_000_000_000,
            start_frame: 10_000,
            last_ready_frames_consumed: 52_800,
            last_ready_monotonic_ns: 2_000_000_000,
        };
        clock.publish(&est);
        let snap = clock.snapshot();
        assert!(snap.valid);
        assert_eq!(snap.epoch, 2);

        let at_dac = snap.interpolated_frame(2_020_000_000, 48_000.0);
        assert!((at_dac - 58_000.0).abs() < 1e-3);

        let halfway = snap.interpolated_frame(2_070_000_000, 48_000.0);
        assert!((halfway - 60_400.0).abs() < 1e-3);

        let clamped = snap.interpolated_frame(3_000_000_000, 48_000.0);
        assert!((clamped - 62_800.0).abs() < 1e-3);
    }
}
