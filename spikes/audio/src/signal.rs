use std::time::Instant;

use hikari_peak_pyramid::{LEVEL0_BLOCK, PeakPyramid};

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnSpan {
    pub y_top: f32,
    pub y_bottom: f32,
}

pub struct SyntheticAudio {
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: usize,
    pub interleaved: Vec<i16>,
    pub pyramid: PeakPyramid,
    pub generate_ms: f64,
    pub pyramid_build_ms: f64,
}

impl SyntheticAudio {
    pub fn generate(duration_secs: u64, sample_rate: u32) -> Self {
        let gen_start = Instant::now();
        let frames = usize::try_from(duration_secs.saturating_mul(u64::from(sample_rate)))
            .unwrap_or(48_000);
        let mut interleaved = vec![0i16; frames.saturating_mul(CHANNELS)];

        let rate = f64::from(sample_rate);
        let two_pi = std::f64::consts::TAU;
        let inv_dur = 1.0 / (frames.max(1) as f64);

        for f in 0..frames {
            let t = (f as f64) / rate;
            let frac = (f as f64) * inv_dur;
            let sweep_hz = 120.0 + 3_200.0 * frac;
            let env = 0.25 + 0.55 * (two_pi * 0.15 * t).sin().abs();

            let base = (two_pi * sweep_hz * t).sin() * 0.45
                + (two_pi * (sweep_hz * 2.0) * t).sin() * 0.22
                + (two_pi * 440.0 * t).sin() * 0.15;

            let in_sec = f % (sample_rate as usize);
            let click = if in_sec < 64 {
                let decay = 1.0 - (in_sec as f64) / 64.0;
                0.95 * decay * if (in_sec & 1) == 0 { 1.0 } else { -1.0 }
            } else {
                0.0
            };

            let left = (base * env + click).clamp(-1.0, 1.0);
            let right = ((base * env * 0.92) + click * 0.85).clamp(-1.0, 1.0);
            let idx = f * CHANNELS;
            interleaved[idx] = (left * 32_767.0) as i16;
            interleaved[idx + 1] = (right * 32_767.0) as i16;
        }
        let generate_ms = gen_start.elapsed().as_secs_f64() * 1_000.0;

        let pyr_start = Instant::now();
        let mut pyramid = PeakPyramid::new();
        const CHUNK_FRAMES: usize = 65_536;
        for chunk in interleaved.chunks(CHUNK_FRAMES * CHANNELS) {
            pyramid.append_interleaved(chunk, CHANNELS as i32);
        }
        let pyramid_build_ms = pyr_start.elapsed().as_secs_f64() * 1_000.0;

        Self {
            sample_rate,
            channels: CHANNELS,
            frames,
            interleaved,
            pyramid,
            generate_ms,
            pyramid_build_ms,
        }
    }

    pub fn mono_sample(&self, frame: usize) -> i16 {
        if frame >= self.frames {
            return 0;
        }
        let idx = frame * self.channels;
        let l = i32::from(self.interleaved[idx]);
        let r = i32::from(self.interleaved[idx + 1]);
        ((l + r) / 2) as i16
    }

    pub fn copy_interleaved_f32(&self, start_frame: usize, out: &mut [f32], gain: f32) -> usize {
        if start_frame >= self.frames || out.is_empty() {
            return 0;
        }
        let req_frames = out.len() / self.channels;
        let avail = self.frames - start_frame;
        let count = req_frames.min(avail);
        let src_start = start_frame * self.channels;
        let sample_count = count * self.channels;
        let scale = gain / 32_768.0;
        for (dst, &src) in out[..sample_count]
            .iter_mut()
            .zip(&self.interleaved[src_start..src_start + sample_count])
        {
            *dst = f32::from(src) * scale;
        }
        count
    }

    pub fn waveform_columns(
        &self,
        start_frame: i64,
        samples_per_px: f64,
        width: usize,
        height: f32,
        v_scale: f32,
        out: &mut Vec<ColumnSpan>,
    ) -> bool {
        out.clear();
        if width == 0 || height <= 0.0 || self.frames == 0 {
            return false;
        }
        out.reserve(width);

        let spp = samples_per_px.max(1.0);
        let half_h = height * 0.5;
        let half_amp = half_h * v_scale.max(0.05);
        let to_y = |sample: i16| -> f32 {
            let y = half_h - (f32::from(sample) * half_amp) / 32_768.0;
            y.clamp(0.0, height)
        };

        let use_pyramid = spp >= (LEVEL0_BLOCK * 4) as f64;
        let total = self.frames as i64;

        for col in 0..width {
            let f0 = start_frame.saturating_add((col as f64 * spp).floor() as i64);
            let f1 = start_frame
                .saturating_add(((col + 1) as f64 * spp).floor() as i64)
                .max(f0.saturating_add(1));
            if f0 >= total || f1 <= 0 {
                out.push(ColumnSpan {
                    y_top: half_h,
                    y_bottom: half_h,
                });
                continue;
            }
            let c0 = f0.max(0);
            let c1 = f1.min(total);
            let count = (c1 - c0).max(1);

            let (lo, hi) = if use_pyramid {
                match self.pyramid.range(c0, count) {
                    Some(r) => (r.lo, r.hi),
                    None => (0, 0),
                }
            } else {
                let mut mn = i16::MAX;
                let mut mx = i16::MIN;
                for frame in (c0 as usize)..(c1 as usize) {
                    let s = self.mono_sample(frame);
                    if s < mn {
                        mn = s;
                    }
                    if s > mx {
                        mx = s;
                    }
                }
                if mn > mx { (0, 0) } else { (mn, mx) }
            };

            let y_top = to_y(hi);
            let y_bottom = to_y(lo).max(y_top + 1.0).min(height);
            out.push(ColumnSpan { y_top, y_bottom });
        }

        use_pyramid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_columns_use_pyramid_zoomed_out_and_raw_zoomed_in() {
        let audio = SyntheticAudio::generate(4, DEFAULT_SAMPLE_RATE);
        assert_eq!(audio.frames, 4 * DEFAULT_SAMPLE_RATE as usize);
        assert_eq!(audio.pyramid.samples(), audio.frames as i64);

        let mut cols = Vec::new();
        let used_pyr = audio.waveform_columns(0, 2048.0, 64, 200.0, 1.0, &mut cols);
        assert!(used_pyr);
        assert_eq!(cols.len(), 64);
        assert!(cols.iter().any(|c| c.y_bottom - c.y_top > 50.0));

        let used_pyr_zoomed = audio.waveform_columns(0, 16.0, 64, 200.0, 1.0, &mut cols);
        assert!(!used_pyr_zoomed);
        assert_eq!(cols.len(), 64);
        assert!(cols[0].y_bottom - cols[0].y_top > 100.0);
    }

    #[test]
    fn columns_clamp_out_of_range_positions() {
        let audio = SyntheticAudio::generate(1, DEFAULT_SAMPLE_RATE);
        let mut cols = Vec::new();
        audio.waveform_columns(-5000, 100.0, 128, 100.0, 1.0, &mut cols);
        assert_eq!(cols.len(), 128);
        for c in &cols {
            assert!(c.y_top >= 0.0 && c.y_top <= 100.0);
            assert!(c.y_bottom >= c.y_top && c.y_bottom <= 100.0);
        }
    }
}
