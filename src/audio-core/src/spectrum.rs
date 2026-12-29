use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

use crate::pcm::AudioPcmSource;

pub const SPECTRUM_LINE_LENGTH: usize = 1 << 10;
pub const SPECTRUM_DOUBLE_LENGTH: usize = SPECTRUM_LINE_LENGTH * 2;

pub const SPECTRUM_BACKGROUND_DEFAULT: u32 = 0xFF00_0000;
pub const SPECTRUM_ECHO_DEFAULT: u32 = 0xFF67_4FD7;
pub const SPECTRUM_INNER_DEFAULT: u32 = 0xFFF4_F4F4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpectrumCurve {
    #[default]
    Linear,
    Speech,
    Logarithmic,
}

const PI_F32: f32 = std::f32::consts::PI;
const DECIBEL_RANGE: f64 = 60.0;
const PALETTE_STEPS: f64 = 128.0;

fn sin_cos_series(m: u32, n: u32, b: u32, a: u32) -> f64 {
    if m == n {
        return 1.0;
    }
    let term = f64::from(a as f32 * PI_F32 / b as f32);
    1.0 - (term * term) / f64::from(m) / f64::from(m + 1) * sin_cos_series(m + 2, n, b, a)
}

fn legacy_sin(b: u32, a: u32) -> f32 {
    (f64::from(a as f32 * PI_F32 / b as f32) * sin_cos_series(2, 24, b, a)) as f32
}

fn danielson_lanczos(n: usize, data: &mut [f32]) {
    if n == 4 {
        let mut tr = data[2];
        let mut ti = data[3];
        data[2] = data[0] - tr;
        data[3] = data[1] - ti;
        data[0] += tr;
        data[1] += ti;

        tr = data[6];
        ti = data[7];
        data[6] = data[5] - ti;
        data[7] = tr - data[4];
        data[4] += tr;
        data[5] += ti;

        tr = data[4];
        ti = data[5];
        data[4] = data[0] - tr;
        data[5] = data[1] - ti;
        data[0] += tr;
        data[1] += ti;

        tr = data[6];
        ti = data[7];
        data[6] = data[2] - tr;
        data[7] = data[3] - ti;
        data[2] += tr;
        data[3] += ti;
        return;
    }

    let half = n / 2;
    danielson_lanczos(half, &mut data[..n]);
    danielson_lanczos(half, &mut data[n..2 * n]);

    let wtemp0 = -legacy_sin(n as u32, 1);
    let wpr = (-2.0_f64 * f64::from(wtemp0) * f64::from(wtemp0)) as f32;
    let wpi = -legacy_sin(n as u32, 2);
    let mut wr = 1.0_f32;
    let mut wi = 0.0_f32;

    let mut i = 0usize;
    while i < n {
        let tempr = data[i + n] * wr - data[i + n + 1] * wi;
        let tempi = data[i + n] * wi + data[i + n + 1] * wr;
        data[i + n] = data[i] - tempr;
        data[i + n + 1] = data[i + 1] - tempi;
        data[i] += tempr;
        data[i + 1] += tempi;

        let wtemp = wr;
        wr += wr * wpr - wi * wpi;
        wi += wi * wpr + wtemp * wpi;
        i += 2;
    }
}

fn scramble(data: &mut [f32], nn: usize) {
    let n = nn << 1;
    let mut j = 1usize;
    let mut i = 1usize;
    while i < n {
        if j > i {
            data.swap(j - 1, i - 1);
            data.swap(j, i);
        }
        let mut m = nn;
        while m >= 2 && j > m {
            j -= m;
            m >>= 1;
        }
        j += m;
        i += 2;
    }
}

pub fn legacy_fft(data: &mut [f32; SPECTRUM_DOUBLE_LENGTH * 2]) {
    scramble(data, SPECTRUM_DOUBLE_LENGTH);
    danielson_lanczos(SPECTRUM_DOUBLE_LENGTH, data);
}

pub fn legacy_spectrum_palette(background: u32, echo: u32, inner: u32) -> [u8; 256 * 3] {
    let r2 = ((inner >> 16) & 0xFF) as f32;
    let g2 = ((inner >> 8) & 0xFF) as f32;
    let b2 = (inner & 0xFF) as f32;
    let r1 = ((echo >> 16) & 0xFF) as f32;
    let g1 = ((echo >> 8) & 0xFF) as f32;
    let b1 = (echo & 0xFF) as f32;
    let r = ((background >> 16) & 0xFF) as f32;
    let g = ((background >> 8) & 0xFF) as f32;
    let b = (background & 0xFF) as f32;

    let mut palette = [0u8; 256 * 3];
    let div = 1.0f32 / 128.0;
    let mut t = 0.0f32;
    for j in 0..256usize {
        let point_r = if t < 0.5 {
            r - ((r - r1) * (t * 2.0))
        } else {
            r1 - ((r1 - r2) * ((t * 2.0) - 1.0))
        } as i32;
        let point_g = if t < 0.5 {
            g - ((g - g1) * (t * 2.0))
        } else {
            g1 - ((g1 - g2) * ((t * 2.0) - 1.0))
        } as i32;
        let point_b = if t < 0.5 {
            b - ((b - b1) * (t * 2.0))
        } else {
            b1 - ((b1 - b2) * ((t * 2.0) - 1.0))
        } as i32;
        palette[j * 3] = point_r as u8;
        palette[j * 3 + 1] = point_g as u8;
        palette[j * 3 + 2] = point_b as u8;
        if j < 128 {
            t += div;
        }
    }
    palette
}

pub struct SpectrumTileEngine {
    fft: Arc<dyn RealToComplex<f32>>,
    palette_bgra: [[u8; 4]; 256],
    curve: SpectrumCurve,
    power_scale: f32,
}

fn palette_to_bgra(palette: &[u8; 256 * 3]) -> [[u8; 4]; 256] {
    let mut out = [[0u8; 4]; 256];
    for i in 0..256 {
        out[i] = [palette[i * 3 + 2], palette[i * 3 + 1], palette[i * 3], 255];
    }
    out
}

fn tile_bin_ranges(height: usize, curve: SpectrumCurve) -> Vec<(usize, usize)> {
    let maxband = SPECTRUM_LINE_LENGTH as i32;
    let imgheight = i32::try_from(height).unwrap_or(i32::MAX).max(1);
    let factor = (SPECTRUM_LINE_LENGTH as f32).powf(1.0 / (imgheight - 1).max(1) as f32);
    let log_band = |y: i32| -> f64 { (maxband as f64).powf(f64::from(y) / f64::from(imgheight)) };
    let mut ranges = Vec::with_capacity(height);
    let mut sample1 = 0i32;
    let mut sample2 = 0i32;
    let mut sample_counter = 1.0f32;
    for y in 0..imgheight {
        match curve {
            SpectrumCurve::Logarithmic => {
                sample1 = (log_band(y) as i32 - 1).clamp(0, maxband - 1);
                sample2 = (log_band(y + 1) as i32 - 1).clamp(sample1, maxband - 1);
            }
            SpectrumCurve::Speech => {
                if sample2 >= sample_counter as i32 {
                    sample2 += 1;
                } else {
                    sample2 = sample_counter as i32;
                }
                sample_counter *= factor;
                sample1 = sample1.clamp(0, maxband - 1);
                sample2 = sample2.clamp(sample1, maxband - 1);
            }
            SpectrumCurve::Linear => {
                sample1 = ((i64::from(maxband) * i64::from(y) / i64::from(imgheight)) as i32)
                    .clamp(0, maxband - 1);
                sample2 = ((i64::from(maxband) * i64::from(y + 1) / i64::from(imgheight)) as i32)
                    .clamp(sample1, maxband - 1);
            }
        }
        ranges.push((sample1 as usize, sample2 as usize));
        sample1 = sample2 + 1;
    }
    ranges
}

impl SpectrumTileEngine {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(SPECTRUM_DOUBLE_LENGTH);
        let palette = legacy_spectrum_palette(
            SPECTRUM_BACKGROUND_DEFAULT,
            SPECTRUM_ECHO_DEFAULT,
            SPECTRUM_INNER_DEFAULT,
        );
        Self {
            fft,
            palette_bgra: palette_to_bgra(&palette),
            curve: SpectrumCurve::Linear,
            power_scale: 1.0,
        }
    }

    pub fn set_colours(&mut self, background: u32, echo: u32, inner: u32) {
        let palette = legacy_spectrum_palette(background, echo, inner);
        self.palette_bgra = palette_to_bgra(&palette);
    }

    pub fn set_curve(&mut self, curve: SpectrumCurve) {
        self.curve = curve;
    }

    pub fn set_scaling(&mut self, power_scale: f32) {
        self.power_scale = power_scale;
    }

    pub fn render_tile_bgra(
        &self,
        audio: &dyn AudioPcmSource,
        range_start: i64,
        range_end: i64,
        width: usize,
        height: usize,
    ) -> Vec<u8> {
        let mut bgra = vec![0u8; width * height * 4];
        if width == 0 || height == 0 || range_end <= range_start {
            return bgra;
        }
        const MAX_BATCH_SAMPLES: i64 = 262_144;
        let span_i64 = range_end.saturating_sub(range_start);
        let batch_len = span_i64.saturating_add(SPECTRUM_DOUBLE_LENGTH as i64);
        let batch_pcm = if batch_len > 0 && batch_len <= MAX_BATCH_SAMPLES {
            let mut buf = vec![0i16; batch_len as usize];
            audio.read_mono_i16(range_start, &mut buf);
            Some(buf)
        } else {
            None
        };
        let mut col_pcm = if batch_pcm.is_none() {
            vec![0i16; SPECTRUM_DOUBLE_LENGTH]
        } else {
            Vec::new()
        };
        let mut input = self.fft.make_input_vec();
        let mut spectrum = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        let mut mag_sq = [0.0f32; SPECTRUM_LINE_LENGTH];
        let bin_ranges = tile_bin_ranges(height, self.curve);
        let maxpower: f64 = f64::from((1 << 15) * 256);
        let upscale: f64 = f64::from(self.power_scale) * 16384.0 / SPECTRUM_LINE_LENGTH as f64;
        let lin_factor: f64 = 256.0 * upscale / maxpower;
        let db_scale_ratio = upscale / maxpower;
        let db_offset = if db_scale_ratio > 0.0 {
            20.0 * db_scale_ratio.log10()
        } else {
            f64::NEG_INFINITY
        };
        let decibels = self.curve != SpectrumCurve::Linear;
        let span = span_i64 as f64;
        let inv_width = 1.0 / width as f64;
        let mut last_rel = i64::MIN;

        for x in 0..width {
            let rel = ((x as f64 * inv_width) * span) as i64;
            if rel != last_rel {
                last_rel = rel;
                let slice: &[i16] = if let Some(ref batch) = batch_pcm {
                    let start = (rel.max(0) as usize)
                        .min(batch.len().saturating_sub(SPECTRUM_DOUBLE_LENGTH));
                    &batch[start..start + SPECTRUM_DOUBLE_LENGTH]
                } else {
                    audio.read_mono_i16(range_start.saturating_add(rel), &mut col_pcm);
                    &col_pcm
                };
                for (dst, &src) in input.iter_mut().zip(slice.iter()) {
                    *dst = f32::from(src);
                }
                if self
                    .fft
                    .process_with_scratch(&mut input, &mut spectrum, &mut scratch)
                    .is_ok()
                {
                    for (j, dst) in mag_sq.iter_mut().enumerate() {
                        let c = spectrum[j];
                        *dst = c.re * c.re + c.im * c.im;
                    }
                } else {
                    mag_sq.fill(0.0);
                }
            }
            for (y, &(b1, b2)) in bin_ranges.iter().enumerate() {
                let mut max_sq = 0.0f32;
                for &m in &mag_sq[b1..=b2] {
                    if m > max_sq {
                        max_sq = m;
                    }
                }
                let intensity = if decibels {
                    if max_sq > 0.0 && db_offset.is_finite() {
                        let db = 10.0 * f64::from(max_sq).log10() + db_offset;
                        (PALETTE_STEPS * (1.0 + db / DECIBEL_RANGE)) as i32
                    } else {
                        0
                    }
                } else {
                    (f64::from(max_sq.sqrt()) * lin_factor) as i32
                }
                .clamp(0, 255) as usize;
                let off = ((height - y - 1) * width + x) * 4;
                bgra[off..off + 4].copy_from_slice(&self.palette_bgra[intensity]);
            }
        }
        bgra
    }
}

impl Default for SpectrumTileEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;
    use crate::display_audio::DisplayAudio;

    fn test_signal(count: i64) -> Vec<i16> {
        let mut out = Vec::with_capacity(count as usize);
        let mut seed = 12345u32;
        for i in 0..count {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let t = i as f64 / 48_000.0;
            let v = 6000.0 * (2.0 * PI * 440.0 * t).sin()
                + 3000.0 * (2.0 * PI * 3150.0 * t).sin()
                + (f64::from((seed >> 16) & 0x7FFF) - 16384.0) / 8.0;
            out.push(v.round() as i16);
        }
        out
    }

    fn display_audio(samples: &[i16]) -> DisplayAudio {
        let audio = DisplayAudio::new(48_000, samples.len() as i64, None);
        audio.append_frames(samples, samples.len() as i64, 1);
        audio.finish();
        audio
    }

    fn legacy_spectrum_line(samples: &[i16]) -> [f32; SPECTRUM_LINE_LENGTH] {
        let mut output = [0.0f32; SPECTRUM_DOUBLE_LENGTH * 2];
        for i in 0..SPECTRUM_DOUBLE_LENGTH {
            output[i * 2] = f32::from(samples[i]);
        }
        legacy_fft(&mut output);
        std::array::from_fn(|j| {
            let re = output[j * 2];
            let im = output[j * 2 + 1];
            (re * re + im * im).sqrt()
        })
    }

    #[test]
    fn the_transform_is_a_dft() {
        let signal = test_signal(2048);
        let line = legacy_spectrum_line(&signal);
        let mut largest = 0.0f64;
        for (k, &got) in line.iter().enumerate() {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            let step = -2.0 * PI * (k as f64) / 2048.0;
            for (i, &s) in signal.iter().enumerate() {
                let angle = step * (i as f64);
                let val = f64::from(s);
                re += val * angle.cos();
                im += val * angle.sin();
            }
            let mag = (re * re + im * im).sqrt();
            largest = largest.max(mag);
            let tol = 1e-4 * mag + 64.0;
            assert!(
                (f64::from(got) - mag).abs() <= tol,
                "bin {k}: got {got}, expected {mag}"
            );
        }
        assert!(largest > 1e6);
    }

    #[test]
    fn a_bin_centred_tone_has_its_amplitude_times_1024() {
        let tone: Vec<i16> = (0..2048)
            .map(|i| (201.0 * (2.0 * PI * 64.0 * i as f64 / 2048.0).cos()).round() as i16)
            .collect();
        let line = legacy_spectrum_line(&tone);
        assert!((line[64] - 201.0 * 1024.0).abs() <= 300.0);
        assert!(line[63] < 400.0);
        assert!(line[65] < 400.0);
        assert!(line[0].abs() <= 400.0);
    }

    #[test]
    fn the_palette_stops_at_the_inner_colour_halfway() {
        let palette = legacy_spectrum_palette(0xFF00_0000, 0xFF67_4FD7, 0xFFF4_F4F4);
        let rgb = |j: usize| [palette[j * 3], palette[j * 3 + 1], palette[j * 3 + 2]];
        assert_eq!(rgb(0), [0, 0, 0]);
        assert_eq!(rgb(32), [51, 39, 107]);
        assert_eq!(rgb(64), [0x67, 0x4F, 0xD7]);
        assert_eq!(rgb(96), [173, 161, 229]);
        for j in [128, 129, 200, 255] {
            assert_eq!(rgb(j), [0xF4, 0xF4, 0xF4], "index {j}");
        }
    }

    #[test]
    fn realfft_tile_engine_produces_valid_bgra() {
        let signal = test_signal(48_000);
        let audio = display_audio(&signal);
        let mut engine = SpectrumTileEngine::new();
        for curve in [
            SpectrumCurve::Linear,
            SpectrumCurve::Speech,
            SpectrumCurve::Logarithmic,
        ] {
            engine.set_curve(curve);
            let bgra = engine.render_tile_bgra(&audio, 0, 48_000, 64, 32);
            assert_eq!(bgra.len(), 64 * 32 * 4);
            assert!(
                bgra.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[2] > 0 || px[1] > 0 || px[0] > 0),
                "expected non-black spectrum pixels for curve {curve:?}"
            );
            assert!(bgra.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        }
        let wide = test_signal(300_000);
        let wide_audio = display_audio(&wide);
        engine.set_curve(SpectrumCurve::Linear);
        let bgra = engine.render_tile_bgra(&wide_audio, 0, 300_000, 64, 32);
        assert_eq!(bgra.len(), 64 * 32 * 4);
        assert!(
            bgra.as_chunks::<4>()
                .0
                .iter()
                .any(|px| px[2] > 0 || px[1] > 0 || px[0] > 0)
        );
    }
}
