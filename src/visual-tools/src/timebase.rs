use hikari_seams::Timecodes;

const CENTISECOND_MARGIN: i32 = 5;

/// Frame starts in whole milliseconds matching legacy `LegacyTimebase` rounding.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyTimebase {
    timecodes: Vec<i32>,
    fps: f32,
}

fn saturate_i32(v: f64) -> i32 {
    if v >= f64::from(i32::MAX) {
        i32::MAX
    } else if v <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

impl LegacyTimebase {
    pub fn new(timecodes_ms: Vec<i32>, fps: f64) -> Self {
        Self {
            timecodes: timecodes_ms,
            fps: if fps.is_finite() && fps > 0.0 {
                fps as f32
            } else {
                0.0
            },
        }
    }

    pub fn from_timecodes(tc: &Timecodes) -> Self {
        match tc {
            Timecodes::None => Self::default(),
            Timecodes::Cfr {
                fps_num, fps_den, ..
            } => Self::new(
                Vec::new(),
                if *fps_num > 0 && *fps_den > 0 {
                    *fps_num as f64 / *fps_den as f64
                } else {
                    0.0
                },
            ),
            Timecodes::Vfr {
                pts_ms,
                default_frame_ms,
            } => Self::new(
                pts_ms
                    .iter()
                    .map(|&ms| ms.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
                    .collect(),
                if default_frame_ms.is_finite() && *default_frame_ms > 0.0 {
                    1000.0 / *default_frame_ms
                } else {
                    0.0
                },
            ),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.timecodes.is_empty() && (!self.fps.is_finite() || self.fps <= 0.0)
    }

    pub fn exact(&self) -> bool {
        !self.timecodes.is_empty()
    }

    pub fn frame_count(&self) -> i32 {
        self.timecodes.len() as i32
    }

    pub fn frame_duration(&self) -> f32 {
        if self.fps.is_finite() && self.fps > 0.0 {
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
        let last = (self.timecodes.len() - 1) as i32;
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
        let duration = f64::from(self.frame_duration());
        let estimate = if !self.timecodes.is_empty() {
            let idx = self.timecodes.partition_point(|&t| t < ms);
            if idx < self.timecodes.len() {
                return idx as i32;
            }
            let last = (self.timecodes.len() - 1) as i32;
            if !duration.is_finite() || duration <= 0.0 {
                return last;
            }
            f64::from(last) + (f64::from(ms - self.timecodes[last as usize]) / duration).ceil()
        } else {
            if !duration.is_finite() || duration <= 0.0 {
                return 0;
            }
            (f64::from(ms) / duration).ceil()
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
        if self.frame_count() > 0 && frame >= self.frame_count() {
            return self.frame_count() - 1;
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
