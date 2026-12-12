const CENTISECOND_MARGIN: i32 = 5;

fn saturate(v: f64) -> i32 {
    if v.is_nan() {
        0
    } else if v >= f64::from(i32::MAX) {
        i32::MAX
    } else if v <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

#[derive(Debug, Clone, Default)]
pub struct LegacyTimebase {
    timecodes: Vec<i32>,
    fps: f32,
}

impl LegacyTimebase {
    pub fn new(timecodes_ms: Vec<i32>, fps: f64) -> Self {
        let fps = if fps.is_finite() && fps > 0.0 {
            let v = fps as f32;
            if v.is_finite() && v > 0.0 { v } else { 0.0 }
        } else {
            0.0
        };
        Self {
            timecodes: timecodes_ms,
            fps,
        }
    }

    pub fn empty(&self) -> bool {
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
            let dur = 1000.0 / self.fps;
            if dur.is_finite() && dur > 0.0 {
                dur
            } else {
                0.0
            }
        } else {
            0.0
        }
    }

    pub fn ms_at(&self, frame: i32) -> i32 {
        if frame < 0 || self.empty() {
            return 0;
        }
        if self.timecodes.is_empty() {
            return saturate(f64::from(frame) * f64::from(self.frame_duration()));
        }
        let last = self.timecodes.len() as i32 - 1;
        if frame <= last {
            return self.timecodes[frame as usize];
        }
        saturate(
            f64::from(self.timecodes[last as usize])
                + f64::from(frame - last) * f64::from(self.frame_duration()),
        )
    }

    pub fn frame_at(&self, ms: i32) -> i32 {
        if ms <= 0 || self.empty() {
            return 0;
        }
        let dur = self.frame_duration();
        let estimate = if !self.timecodes.is_empty() {
            let idx = self.timecodes.partition_point(|&t| t < ms);
            if idx < self.timecodes.len() {
                return idx as i32;
            }
            let last = self.timecodes.len() as i32 - 1;
            if dur <= 0.0 {
                return last;
            }
            f64::from(last)
                + (f64::from(ms - self.timecodes[last as usize]) / f64::from(dur)).ceil()
        } else {
            if dur <= 0.0 {
                return 0;
            }
            (f64::from(ms) / f64::from(dur)).ceil()
        };
        let mut frame = saturate(estimate);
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
        if !self.timecodes.is_empty() && frame >= self.frame_count() {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioVideoFrame {
    pub previous_ms: i32,
    pub start_ms: i32,
    pub next_ms: i32,
    pub start_snap_ms: i32,
    pub end_snap_ms: i32,
}

pub fn audio_video_frame(timebase: &LegacyTimebase, frame: i32) -> AudioVideoFrame {
    AudioVideoFrame {
        previous_ms: timebase.ms_at(frame - 1),
        start_ms: timebase.ms_at(frame),
        next_ms: timebase.ms_at(frame + 1),
        start_snap_ms: timebase.start_time_for(frame),
        end_snap_ms: timebase.end_time_for(frame),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: AudioVideoFrame.FrameStartsAndMiddles
    #[test]
    fn frame_starts_and_middles() {
        let timebase = LegacyTimebase::new(vec![0, 40, 90, 130], 0.0);
        assert_eq!(
            audio_video_frame(&timebase, 2),
            AudioVideoFrame {
                previous_ms: 40,
                start_ms: 90,
                next_ms: 130,
                start_snap_ms: 70,
                end_snap_ms: 115,
            }
        );
        assert_eq!(
            audio_video_frame(&timebase, 0),
            AudioVideoFrame {
                previous_ms: 0,
                start_ms: 0,
                next_ms: 40,
                start_snap_ms: 0,
                end_snap_ms: 25,
            }
        );
    }

    #[test]
    fn non_finite_and_zero_fps_do_not_spin() {
        for bad_fps in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -24.0, f64::MAX] {
            let tb = LegacyTimebase::new(Vec::new(), bad_fps);
            assert!(tb.empty());
            assert_eq!(tb.frame_duration(), 0.0);
            assert_eq!(tb.frame_at(1000), 0);
            assert_eq!(tb.ms_at(10), 0);
        }

        let vfr_no_fps = LegacyTimebase::new(vec![0, 40, 90, 130], 0.0);
        assert!(!vfr_no_fps.empty());
        assert_eq!(vfr_no_fps.frame_at(500), 3);
        assert_eq!(vfr_no_fps.frame_shown_at(500), 2);
    }
}
