const CENTISECOND_MARGIN: i32 = 5;

fn saturate_i32(v: f64) -> i32 {
    if v >= i32::MAX as f64 {
        i32::MAX
    } else if v <= i32::MIN as f64 {
        i32::MIN
    } else {
        v as i32
    }
}

/// Frame starts in whole milliseconds; `frame_at` returns the frame at or after a time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LegacyTimebase {
    timecodes: Vec<i32>,
    fps: f32,
}

impl LegacyTimebase {
    pub fn new(timecodes_ms: Vec<i32>, fps: f64) -> Self {
        Self {
            timecodes: timecodes_ms,
            fps: fps as f32,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.timecodes.is_empty() && self.fps <= 0.0
    }

    pub fn is_exact(&self) -> bool {
        !self.timecodes.is_empty()
    }

    pub fn frame_count(&self) -> i32 {
        self.timecodes.len() as i32
    }

    pub fn frame_duration(&self) -> f32 {
        if self.fps > 0.0 {
            1000.0 / self.fps
        } else {
            0.0
        }
    }

    pub fn ms_at(&self, frame: i32) -> i32 {
        if frame < 0 || self.is_empty() {
            return 0;
        }
        if self.timecodes.is_empty() {
            return saturate_i32(f64::from(frame) * f64::from(self.frame_duration()));
        }
        let last = self.timecodes.len() as i32 - 1;
        if frame <= last {
            return self.timecodes[frame as usize];
        }
        saturate_i32(
            f64::from(self.timecodes[last as usize])
                + f64::from(frame - last) * f64::from(self.frame_duration()),
        )
    }

    pub fn frame_at(&self, ms: i32) -> i32 {
        if ms <= 0 || self.is_empty() {
            return 0;
        }
        let estimate = if !self.timecodes.is_empty() {
            let idx = self.timecodes.partition_point(|&t| t < ms);
            if idx < self.timecodes.len() {
                return idx as i32;
            }
            let last = self.timecodes.len() as i32 - 1;
            f64::from(last)
                + (f64::from(ms - self.timecodes[last as usize]) / f64::from(self.frame_duration()))
                    .ceil()
        } else {
            (f64::from(ms) / f64::from(self.frame_duration())).ceil()
        };
        let mut frame = saturate_i32(estimate);
        while frame < i32::MAX && self.ms_at(frame) < ms {
            frame += 1;
        }
        while frame > 0 && self.ms_at(frame - 1) >= ms {
            frame -= 1;
        }
        frame
    }

    pub fn frame_shown_at(&self, ms: i32) -> i32 {
        if ms < 0 {
            return 0;
        }
        let next = if ms < i32::MAX { ms + 1 } else { ms };
        (self.frame_at(next) - 1).max(0)
    }

    pub fn clamp_frame(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        let count = self.frame_count();
        if count > 0 && frame >= count {
            return count - 1;
        }
        frame
    }

    pub fn start_time_for(&self, frame: i32) -> i32 {
        if frame <= 0 {
            return 0;
        }
        let frame_time = self.ms_at(frame);
        let prev_time = self.ms_at(frame - 1);
        (prev_time + (frame_time - prev_time) / 2 + CENTISECOND_MARGIN).min(frame_time)
    }

    pub fn end_time_for(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        let frame_time = self.ms_at(frame);
        let next_time = self.ms_at(frame + 1);
        (frame_time + (next_time - frame_time) / 2 + CENTISECOND_MARGIN).min(next_time)
    }
}
