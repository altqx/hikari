use std::collections::HashMap;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

use crate::pcm::AudioPcmSource;

pub const SPECTRUM_LINE_LENGTH: usize = 1 << 10;
pub const SPECTRUM_DOUBLE_LENGTH: usize = SPECTRUM_LINE_LENGTH * 2;

pub type SpectrumLine = [f32; SPECTRUM_LINE_LENGTH];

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FrequencyPeaks {
    pub times: Vec<i32>,
    pub intensities: Vec<i32>,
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

pub fn legacy_spectrum_line_into(samples: &[i16], magnitudes: &mut [f32]) {
    let mut output = [0.0f32; SPECTRUM_DOUBLE_LENGTH * 2];
    for i in 0..SPECTRUM_DOUBLE_LENGTH {
        output[i * 2] = f32::from(samples[i]);
    }
    legacy_fft(&mut output);
    for (j, mag) in magnitudes.iter_mut().take(SPECTRUM_LINE_LENGTH).enumerate() {
        let re = output[j * 2];
        let im = output[j * 2 + 1];
        *mag = (re * re + im * im).sqrt();
    }
}

pub fn legacy_spectrum_line(samples: &[i16]) -> SpectrumLine {
    let mut line = [0.0f32; SPECTRUM_LINE_LENGTH];
    legacy_spectrum_line_into(samples, &mut line);
    line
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

struct SubCache {
    index: u64,
    used: u64,
    lines: Vec<f32>,
}

impl Default for SubCache {
    fn default() -> Self {
        Self {
            index: u64::MAX,
            used: 0,
            lines: Vec::new(),
        }
    }
}

pub struct AudioSpectrum {
    threads: usize,
    overlaps: i32,
    power_scale: f32,
    curve: SpectrumCurve,
    palette: [u8; 256 * 3],
    slots: Vec<SubCache>,
    by_index: HashMap<u64, usize>,
    clock: u64,
    transformed: u64,
    null_line: Vec<f32>,
}

impl AudioSpectrum {
    pub const SUB_CACHE_LENGTH: usize = 16;
    pub const MAX_OVERLAPS: i32 = 24;

    pub fn new(threads: usize) -> Self {
        let threads = if threads > 0 {
            threads
        } else {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
        };
        let mut s = Self {
            threads: threads.max(1),
            overlaps: 1,
            power_scale: 1.0,
            curve: SpectrumCurve::Linear,
            palette: [0; 256 * 3],
            slots: Vec::new(),
            by_index: HashMap::new(),
            clock: 0,
            transformed: 0,
            null_line: vec![0.0; SPECTRUM_LINE_LENGTH],
        };
        s.set_colours(
            SPECTRUM_BACKGROUND_DEFAULT,
            SPECTRUM_ECHO_DEFAULT,
            SPECTRUM_INNER_DEFAULT,
        );
        s
    }

    pub fn set_scaling(&mut self, power_scale: f32) {
        self.power_scale = power_scale;
    }

    pub fn set_curve(&mut self, curve: SpectrumCurve) {
        self.curve = curve;
    }

    pub fn set_colours(&mut self, background: u32, echo: u32, inner: u32) {
        self.palette = legacy_spectrum_palette(background, echo, inner);
    }

    pub fn overlaps(&self) -> i32 {
        self.overlaps
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    pub fn cache_slots(&self) -> usize {
        self.slots.len()
    }

    pub fn cache_bytes(&self) -> usize {
        self.slots
            .iter()
            .map(|s| s.lines.capacity() * std::mem::size_of::<f32>())
            .sum()
    }

    pub fn transformed_lines(&self) -> u64 {
        self.transformed
    }

    pub fn overlaps_for(imgwidth: i32, range_start: i64, range_end: i64, percent: i32) -> i32 {
        let val = (((imgwidth as f32)
            / ((range_end - range_start) as f32 / SPECTRUM_DOUBLE_LENGTH as f32))
            * ((100 - percent) as f32 / 100.0))
            .ceil()
            + 1.0;
        (val as i32).clamp(1, Self::MAX_OVERLAPS)
    }

    pub fn line_sample(line: u64, overlaps: i32) -> i64 {
        let overlaps = overlaps.max(1) as u64;
        let subcache_len = (Self::SUB_CACHE_LENGTH as u64) * overlaps;
        let start = (line / subcache_len) * subcache_len;
        let fft_start = ((start * SPECTRUM_DOUBLE_LENGTH as u64) / overlaps) as i64;
        let offset = (SPECTRUM_DOUBLE_LENGTH as u64 / overlaps) as i64;
        fft_start + (line - start) as i64 * offset
    }

    fn set_overlaps(&mut self, overlaps: i32) {
        if overlaps == self.overlaps {
            return;
        }
        for slot in &mut self.slots {
            slot.index = u64::MAX;
        }
        self.by_index.clear();
        self.overlaps = overlaps;
    }

    fn reserve_slots(&mut self, start_cache: u64, end_cache: u64) {
        let needed = (end_cache - start_cache) as usize + self.threads;
        if self.slots.len() < needed {
            self.slots.resize_with(needed * 3, SubCache::default);
        }
    }

    fn line(&self, i: u64) -> &[f32] {
        let subcache_len = (Self::SUB_CACHE_LENGTH as u64) * (self.overlaps as u64);
        let Some(&slot_idx) = self.by_index.get(&(i / subcache_len)) else {
            return &self.null_line;
        };
        let off = ((i % subcache_len) as usize) * SPECTRUM_LINE_LENGTH;
        &self.slots[slot_idx].lines[off..off + SPECTRUM_LINE_LENGTH]
    }

    fn fill(&mut self, audio: &dyn AudioPcmSource, start_cache: u64, end_cache: u64) {
        let overlaps = self.overlaps;
        let subcache_len = (Self::SUB_CACHE_LENGTH as u64) * (overlaps as u64);
        self.clock += 1;
        let mut missing = Vec::new();
        for c in start_cache..=end_cache {
            if let Some(&slot_idx) = self.by_index.get(&c) {
                self.slots[slot_idx].used = self.clock;
            } else {
                missing.push(c);
            }
        }
        if missing.is_empty() {
            return;
        }
        let mut free: Vec<usize> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(idx, s)| (s.used != self.clock).then_some(idx))
            .collect();
        free.sort_by_key(|&idx| self.slots[idx].used);

        let mut targets = Vec::with_capacity(missing.len());
        let line_floats = (subcache_len as usize) * SPECTRUM_LINE_LENGTH;
        for (n, &cache_idx) in missing.iter().enumerate() {
            let slot_idx = free[n];
            let slot = &mut self.slots[slot_idx];
            if slot.index != u64::MAX {
                self.by_index.remove(&slot.index);
            }
            slot.index = cache_idx;
            slot.used = self.clock;
            if slot.lines.len() < line_floats {
                slot.lines.resize(line_floats, 0.0);
            }
            self.by_index.insert(cache_idx, slot_idx);
            targets.push((slot_idx, cache_idx));
        }

        let from = Self::line_sample(missing[0] * subcache_len, overlaps);
        let to = Self::line_sample(
            *missing.last().unwrap() * subcache_len + subcache_len - 1,
            overlaps,
        ) + SPECTRUM_DOUBLE_LENGTH as i64;
        let mut samples = vec![0i16; (to - from).max(0) as usize];
        audio.read_mono_i16(from, &mut samples);

        let workers = self.threads.min(targets.len()).max(1);
        if workers <= 1 {
            for &(slot_idx, cache_idx) in &targets {
                let slot = &mut self.slots[slot_idx];
                for l in 0..subcache_len {
                    let at =
                        (Self::line_sample(cache_idx * subcache_len + l, overlaps) - from) as usize;
                    let dst = (l as usize) * SPECTRUM_LINE_LENGTH;
                    legacy_spectrum_line_into(
                        &samples[at..at + SPECTRUM_DOUBLE_LENGTH],
                        &mut slot.lines[dst..dst + SPECTRUM_LINE_LENGTH],
                    );
                }
            }
        } else {
            let samples_ref = &samples[..];
            let computed: Vec<(usize, Vec<f32>)> = std::thread::scope(|s| {
                let mut handles = Vec::with_capacity(workers);
                let chunk_size = targets.len().div_ceil(workers);
                for chunk in targets.chunks(chunk_size) {
                    handles.push(s.spawn(move || {
                        let mut out = Vec::with_capacity(chunk.len());
                        for &(slot_idx, cache_idx) in chunk {
                            let mut buf = vec![0.0f32; line_floats];
                            for l in 0..subcache_len {
                                let at = (Self::line_sample(cache_idx * subcache_len + l, overlaps)
                                    - from) as usize;
                                let dst = (l as usize) * SPECTRUM_LINE_LENGTH;
                                legacy_spectrum_line_into(
                                    &samples_ref[at..at + SPECTRUM_DOUBLE_LENGTH],
                                    &mut buf[dst..dst + SPECTRUM_LINE_LENGTH],
                                );
                            }
                            out.push((slot_idx, buf));
                        }
                        out
                    }));
                }
                let mut merged = Vec::with_capacity(targets.len());
                for h in handles {
                    merged.extend(h.join().expect("spectrum worker"));
                }
                merged
            });
            for (slot_idx, buf) in computed {
                self.slots[slot_idx].lines[..line_floats].copy_from_slice(&buf);
            }
        }
        self.transformed += (targets.len() as u64) * subcache_len;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        audio: &dyn AudioPcmSource,
        range_start: i64,
        range_end: i64,
        img: &mut [u8],
        imgwidth: i32,
        imgpitch: i32,
        imgheight: i32,
        percent: i32,
    ) {
        if imgwidth < 1 || imgheight < 1 || range_end <= range_start {
            return;
        }
        self.set_overlaps(Self::overlaps_for(
            imgwidth,
            range_start,
            range_end,
            percent,
        ));
        let overlaps = self.overlaps;
        let subcache_len = (Self::SUB_CACHE_LENGTH as u64) * (overlaps as u64);
        let first_line =
            ((i64::from(overlaps) * range_start) / SPECTRUM_DOUBLE_LENGTH as i64) as u64;
        let last_line = ((i64::from(overlaps) * range_end) / SPECTRUM_DOUBLE_LENGTH as i64) as u64;
        let start_cache = first_line / subcache_len;
        let end_cache = last_line / subcache_len;
        self.reserve_slots(start_cache, end_cache);
        self.fill(audio, start_cache, end_cache);

        let factor = (SPECTRUM_LINE_LENGTH as f32).powf(1.0 / (imgheight - 1).max(1) as f32);
        let maxpower: f64 = f64::from((1 << 15) * 256);
        let upscale: f64 = f64::from(self.power_scale) * 16384.0 / SPECTRUM_LINE_LENGTH as f64;
        let maxband = SPECTRUM_LINE_LENGTH as i32;
        let line_len = SPECTRUM_LINE_LENGTH as i32;
        let decibels = self.curve != SpectrumCurve::Linear;
        let curve = self.curve;
        let palette = self.palette;

        let decibel_intensity = |value: f32| -> i32 {
            let r = f64::from(value) * upscale / maxpower;
            if r > 0.0 {
                (PALETTE_STEPS * (1.0 + 20.0 * r.log10() / DECIBEL_RANGE)) as i32
            } else {
                0
            }
        };
        let log_band =
            |y: i32| -> f64 { (maxband as f64).powf(f64::from(y) / f64::from(imgheight)) };
        let sample_range = last_line - first_line + 1;

        for (k, i) in (first_line..=last_line).enumerate() {
            let k_u64 = k as u64;
            let imgcol = ((imgwidth as u64) * k_u64 / sample_range) as i32;
            let mut next_col = ((imgwidth as u64) * (k_u64 + 1) / sample_range) as i32;
            if next_col >= imgpitch {
                next_col = imgpitch - 1;
            }
            let line = self.line(i);
            for x in imgcol..=next_col {
                if maxband > imgheight {
                    let mut sample1 = 0i32;
                    let mut sample2 = 0i32;
                    let mut sample_counter = 1.0f32;
                    for y in 0..imgheight {
                        match curve {
                            SpectrumCurve::Logarithmic => {
                                sample1 = (log_band(y) as i32 - 1).min(line_len - 1);
                                sample2 = (log_band(y + 1) as i32 - 1).clamp(sample1, line_len - 1);
                            }
                            SpectrumCurve::Speech => {
                                if sample2 >= sample_counter as i32 {
                                    sample2 += 1;
                                } else {
                                    sample2 = sample_counter as i32;
                                }
                                sample_counter *= factor;
                                sample1 = sample1.min(line_len - 1);
                                sample2 = sample2.min(line_len - 1);
                            }
                            SpectrumCurve::Linear => {
                                sample1 = (maxband * y / imgheight).max(0);
                                sample2 = (maxband * (y + 1) / imgheight).min(line_len - 1);
                            }
                        }
                        let mut maxval = 0.0f32;
                        for samp in sample1.max(0)..=sample2.max(0) {
                            let v = line[samp as usize];
                            if v > maxval {
                                maxval = v;
                            }
                        }
                        sample1 = sample2 + 1;
                        let intensity = if decibels {
                            decibel_intensity(maxval)
                        } else {
                            (256.0 * (f64::from(maxval) * upscale) / maxpower) as i32
                        }
                        .clamp(0, 255) as usize;
                        let off =
                            ((imgheight - y - 1) as usize * imgpitch as usize + x as usize) * 4;
                        img[off + 2] = palette[intensity * 3];
                        img[off + 1] = palette[intensity * 3 + 1];
                        img[off] = palette[intensity * 3 + 2];
                    }
                } else {
                    for y in 0..imgheight {
                        let ideal = if curve == SpectrumCurve::Logarithmic {
                            log_band(y + 1) as f32 - 1.0
                        } else {
                            ((f64::from(y) + 1.0) as f32) / imgheight as f32 * maxband as f32
                        };
                        let idx1 = ideal.floor() as i32;
                        let idx2 = ideal.ceil() as i32;
                        let s1 = if idx1 >= 0 && idx1 < line_len {
                            line[idx1 as usize]
                        } else {
                            0.0
                        };
                        let s2 = if idx2 >= 0 && idx2 < line_len {
                            line[idx2 as usize]
                        } else {
                            0.0
                        };
                        let frac = ideal - ideal.floor();
                        let value = (1.0 - frac) * s1 + frac * s2;
                        let intensity = if decibels {
                            decibel_intensity(value)
                        } else {
                            (f64::from(value) * upscale / maxpower * 256.0) as i32
                        }
                        .clamp(0, 255) as usize;
                        let off =
                            ((imgheight - y - 1) as usize * imgpitch as usize + x as usize) * 4;
                        img[off + 2] = palette[intensity * 3];
                        img[off + 1] = palette[intensity * 3 + 1];
                        img[off] = palette[intensity * 3 + 2];
                    }
                }
            }
        }
    }

    pub fn create_range(
        &mut self,
        audio: &dyn AudioPcmSource,
        time_start: i64,
        time_end: i64,
        freq_start: i32,
        freq_end: i32,
        peek: i32,
    ) -> FrequencyPeaks {
        let doublelen = SPECTRUM_DOUBLE_LENGTH as u64;
        let line_length = SPECTRUM_LINE_LENGTH as u64;
        let mut out = FrequencyPeaks::default();
        let sample_rate = i64::from(audio.sample_rate());
        if sample_rate <= 0 || (sample_rate as u64) / doublelen == 0 {
            return out;
        }
        self.set_overlaps(1);
        let subcache_len = Self::SUB_CACHE_LENGTH as u64;
        let range_start = time_start * sample_rate / 1000;
        let range_end = time_end * sample_rate / 1000;
        let first_line = (range_start.max(0) as u64) / doublelen;
        let last_line = (range_end.max(0) as u64) / doublelen;
        let end_cache = last_line / subcache_len;
        let hz_per_bin = (sample_rate as u64) / doublelen;
        let mut index_start = band_index((freq_start as i64 / hz_per_bin as i64) as i32);
        let mut index_end = band_index((freq_end as i64 / hz_per_bin as i64) as i32);
        if index_end < index_start {
            index_end = index_start;
        }
        index_start = index_start.max(0);

        let maxpower: f64 = f64::from((1 << 15) * 100);
        let upscale: f64 = (16384 / line_length) as f64;
        const RANGE_CHUNK: u64 = 64;
        let mut filled_end = 0u64;
        let mut filled = false;

        let mut last_time = -1i64;
        let mut last_intensity = 0i32;
        let mut last_intensity_time = 0i32;
        for i in first_line..=last_line {
            let cache = i / subcache_len;
            if !filled || cache > filled_end {
                filled_end = end_cache.min(cache + RANGE_CHUNK - 1);
                self.reserve_slots(cache, filled_end);
                self.fill(audio, cache, filled_end);
                filled = true;
            }
            let line = self.line(i);
            let time = (i as i64 * doublelen as i64 * 1000) / sample_rate;
            let mut reached = false;
            if last_time < time {
                for band in index_start..=index_end {
                    let intensity =
                        (100.0 * (f64::from(line[band as usize]) * upscale) / maxpower) as i32;
                    if peek == 0 {
                        if last_intensity < intensity {
                            last_intensity = intensity;
                        }
                        if band == index_end {
                            out.times.push(time as i32);
                            out.intensities.push(last_intensity);
                            last_intensity = 0;
                        }
                    } else if intensity >= peek {
                        if last_intensity < intensity {
                            last_intensity = intensity;
                            last_intensity_time = time as i32;
                        }
                        reached = true;
                    }
                }
                if last_intensity != 0 && !reached {
                    out.times.push(last_intensity_time);
                    last_intensity = 0;
                }
            }
            last_time = time;
        }
        out
    }
}

fn band_index(value: i32) -> i32 {
    let last = (SPECTRUM_LINE_LENGTH - 1) as u64;
    let u = value as u64;
    if u < last { u as i32 } else { last as i32 }
}

pub fn legacy_frequency_peaks(
    audio: &dyn AudioPcmSource,
    time_start: i64,
    time_end: i64,
    freq_start: i32,
    freq_end: i32,
    peek: i32,
) -> FrequencyPeaks {
    let mut spectrum = AudioSpectrum::new(0);
    spectrum.create_range(audio, time_start, time_end, freq_start, freq_end, peek)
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

    fn display_audio(samples: &[i16], count: Option<i64>) -> DisplayAudio {
        let audio = DisplayAudio::new(48_000, count.unwrap_or(samples.len() as i64), None);
        audio.append_frames(samples, samples.len() as i64, 1);
        audio.finish();
        audio
    }

    fn rendered(
        spectrum: &mut AudioSpectrum,
        audio: &DisplayAudio,
        start: i64,
        end: i64,
        w: i32,
        h: i32,
        percent: i32,
    ) -> Vec<u8> {
        let mut img = vec![0u8; (w as usize) * (h as usize) * 4];
        spectrum.render(audio, start, end, &mut img, w, w, h, percent);
        img
    }

    #[allow(clippy::too_many_arguments)]
    fn expected_image(
        audio: &DisplayAudio,
        range_start: i64,
        range_end: i64,
        w: i32,
        h: i32,
        percent: i32,
        scale: f32,
        curve: SpectrumCurve,
        palette: &[u8; 768],
    ) -> Vec<u8> {
        let overlaps = AudioSpectrum::overlaps_for(w, range_start, range_end, percent);
        let first = (i64::from(overlaps) * range_start / 2048) as u64;
        let last = (i64::from(overlaps) * range_end / 2048) as u64;
        let n = last - first + 1;
        let mut image = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut samples = vec![0i16; 2048];
        let mut line = [0.0f32; 1024];
        let upscale = f64::from(scale) * 16384.0 / 1024.0;
        let factor = (1024.0f32).powf(1.0 / (h - 1) as f32);
        for x in 0..w {
            let mut owner = 0u64;
            for k in 0..n {
                let from = (w as u64 * k / n) as i32;
                let to = ((w as u64 * (k + 1) / n) as i32).min(w - 1);
                if from <= x && x <= to {
                    owner = first + k;
                }
            }
            audio.read(AudioSpectrum::line_sample(owner, overlaps), &mut samples);
            legacy_spectrum_line_into(&samples, &mut line);
            let mut bands = Vec::with_capacity(h as usize);
            match curve {
                SpectrumCurve::Logarithmic => {
                    for y in 0..h {
                        let s1 =
                            (1024.0_f64.powf(f64::from(y) / f64::from(h)) as i32 - 1).min(1023);
                        let s2 = (1024.0_f64.powf(f64::from(y + 1) / f64::from(h)) as i32 - 1)
                            .clamp(s1, 1023);
                        bands.push((s1, s2));
                    }
                }
                SpectrumCurve::Speech => {
                    let mut s1 = 0i32;
                    let mut s2 = 0i32;
                    let mut counter = 1.0f32;
                    for _ in 0..h {
                        s2 = if s2 >= counter as i32 {
                            s2 + 1
                        } else {
                            counter as i32
                        };
                        counter *= factor;
                        s1 = s1.min(1023);
                        s2 = s2.min(1023);
                        bands.push((s1, s2));
                        s1 = s2 + 1;
                    }
                }
                SpectrumCurve::Linear => {
                    for y in 0..h {
                        bands.push((1024 * y / h, (1024 * (y + 1) / h).min(1023)));
                    }
                }
            }
            for (y, &(b1, b2)) in bands.iter().enumerate() {
                let mut maxval = 0.0f32;
                for b in b1..=b2 {
                    maxval = maxval.max(line[b as usize]);
                }
                let r = f64::from(maxval) * upscale / 8_388_608.0;
                let level = if curve == SpectrumCurve::Linear {
                    (256.0 * (f64::from(maxval) * upscale) / 8_388_608.0) as i32
                } else if r > 0.0 {
                    (128.0 * (1.0 + 20.0 * r.log10() / 60.0)) as i32
                } else {
                    0
                };
                let intensity = level.clamp(0, 255) as usize;
                let off = ((h as usize - y - 1) * w as usize + x as usize) * 4;
                image[off + 2] = palette[intensity * 3];
                image[off + 1] = palette[intensity * 3 + 1];
                image[off] = palette[intensity * 3 + 2];
            }
        }
        image
    }

    // parity: AudioSpectrum.TheTransformIsADft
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

    // parity: AudioSpectrum.ABinCentredToneHasItsAmplitudeTimes1024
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

    // parity: AudioSpectrum.ThePaletteStopsAtTheInnerColourHalfway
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

    // parity: AudioSpectrum.OverlapsAndLinePositions
    #[test]
    fn overlaps_and_line_positions() {
        assert_eq!(AudioSpectrum::overlaps_for(500, 0, 500 * 1440, 50), 2);
        assert_eq!(AudioSpectrum::overlaps_for(500, 0, 500 * 11520, 100), 1);
        assert_eq!(AudioSpectrum::overlaps_for(500, 0, 500 * 288, 10), 8);
        assert_eq!(AudioSpectrum::overlaps_for(500, 0, 500, 1), 24);
        assert_eq!(AudioSpectrum::line_sample(0, 3), 0);
        assert_eq!(AudioSpectrum::line_sample(1, 3), 682);
        assert_eq!(AudioSpectrum::line_sample(47, 3), 47 * 682);
        assert_eq!(AudioSpectrum::line_sample(48, 3), 32768);
        assert_eq!(AudioSpectrum::line_sample(17, 1), 17 * 2048);
    }

    // parity: AudioSpectrum.RendersLegacyPixels
    #[test]
    fn renders_legacy_pixels() {
        let signal = test_signal(48_000 * 6);
        let audio = display_audio(&signal, None);
        let palette = legacy_spectrum_palette(0xFF00_0000, 0xFF67_4FD7, 0xFFF4_F4F4);
        let cases = [
            (0i64, 120, 90, 2880i64, 100, 1.0f32, SpectrumCurve::Linear),
            (0, 120, 90, 1440, 50, 1.0, SpectrumCurve::Speech),
            (96_000, 100, 64, 288, 10, 1.0, SpectrumCurve::Linear),
            (48_000, 80, 150, 288, 10, 0.216, SpectrumCurve::Speech),
            (48_000 * 5, 100, 40, 1440, 50, 8.0, SpectrumCurve::Linear),
            (0, 120, 90, 1440, 50, 1.0, SpectrumCurve::Logarithmic),
            (48_000, 80, 150, 288, 10, 0.216, SpectrumCurve::Logarithmic),
        ];
        for (start, w, h, samples, percent, scale, curve) in cases {
            let mut spectrum = AudioSpectrum::new(3);
            spectrum.set_scaling(scale);
            spectrum.set_curve(curve);
            let end = start + i64::from(w) * samples;
            let got = rendered(&mut spectrum, &audio, start, end, w, h, percent);
            let want = expected_image(&audio, start, end, w, h, percent, scale, curve, &palette);
            assert_eq!(got, want);
            let lines = spectrum.transformed_lines();
            assert_eq!(
                rendered(&mut spectrum, &audio, start, end, w, h, percent),
                got
            );
            assert_eq!(spectrum.transformed_lines(), lines);
        }
    }

    // parity: AudioSpectrum.AToneLightsItsBands
    #[test]
    fn a_tone_lights_its_bands() {
        let tone: Vec<i16> = (0..48_000)
            .map(|i| (201.0 * (2.0 * PI * 64.0 * i as f64 / 2048.0).cos()).round() as i16)
            .collect();
        let audio = display_audio(&tone, Some(96_000));
        let palette = legacy_spectrum_palette(0xFF00_0000, 0xFF67_4FD7, 0xFFF4_F4F4);
        let mut spectrum = AudioSpectrum::new(2);
        let (w, h) = (40, 128);
        let image = rendered(&mut spectrum, &audio, 0, i64::from(w) * 2400, w, h, 100);
        let pixel = |x: i32, y: i32| {
            let off = (y as usize * w as usize + x as usize) * 4;
            [image[off + 2], image[off + 1], image[off]]
        };
        let entry100 = [palette[300], palette[301], palette[302]];
        for x in [2, 10, 15] {
            assert_eq!(pixel(x, h - 1 - 7), entry100);
            assert_eq!(pixel(x, h - 1 - 8), entry100);
            assert_eq!(pixel(x, h - 1 - 20), [0, 0, 0]);
        }
        for y in [0, h - 1 - 7, h - 1 - 8] {
            assert_eq!(pixel(30, y), [0, 0, 0]);
        }
    }

    // parity: AudioSpectrum.ATallDisplayInterpolatesAndReadsNothingPastTheLastBand
    #[test]
    fn a_tall_display_interpolates_and_reads_nothing_past_the_last_band() {
        let signal = test_signal(48_000);
        let audio = display_audio(&signal, None);
        let palette = legacy_spectrum_palette(0xFF00_0000, 0xFF67_4FD7, 0xFFF4_F4F4);
        let mut spectrum = AudioSpectrum::new(2);
        let (w, h) = (4, 1100);
        let image = rendered(&mut spectrum, &audio, 0, i64::from(w) * 2880, w, h, 100);
        for x in 0..w {
            assert_eq!(image[(x as usize) * 4 + 2], palette[0]);
        }
        let mut samples = vec![0i16; 2048];
        audio.read(2048, &mut samples);
        let line = legacy_spectrum_line(&samples);
        let y = 549;
        let ideal = ((f64::from(y) + 1.0) as f32) / h as f32 * 1024.0;
        let frac = ideal - ideal.floor();
        let val = (1.0 - frac) * line[ideal.floor() as usize] + frac * line[ideal.ceil() as usize];
        let intensity = ((f64::from(val) * 16.0 / 8_388_608.0 * 256.0) as i32).clamp(0, 255);
        assert_eq!(
            image[(h - y - 1) as usize * w as usize * 4 + 2],
            palette[intensity as usize * 3]
        );
    }

    // parity: AudioSpectrum.ScrollingLongAudioKeepsTheCacheBudget
    #[test]
    fn scrolling_long_audio_keeps_the_cache_budget() {
        let audio = DisplayAudio::silence(48_000, 48_000 * 1800);
        let mut spectrum = AudioSpectrum::new(4);
        let (w, h, samples, percent) = (500, 100, 1440i64, 50);
        let mut image = vec![0u8; (w as usize) * (h as usize) * 4];
        spectrum.render(
            &audio,
            0,
            i64::from(w) * samples,
            &mut image,
            w,
            w,
            h,
            percent,
        );
        let slots = spectrum.cache_slots();
        assert_eq!(slots, (21 + 4) * 3);
        let bytes = spectrum.cache_bytes();
        assert!(bytes <= slots * 32 * 1024 * std::mem::size_of::<f32>());
        let mut before = spectrum.transformed_lines();
        let mut position = 0i64;
        while position + i64::from(w) < 1800 * 48_000 / samples {
            spectrum.render(
                &audio,
                position * samples,
                (position + i64::from(w)) * samples,
                &mut image,
                w,
                w,
                h,
                percent,
            );
            assert_eq!(spectrum.cache_slots(), slots);
            assert!(spectrum.cache_bytes() <= slots * 32 * 1024 * std::mem::size_of::<f32>());
            position += 450;
        }
        assert!(spectrum.transformed_lines() > before + 1000);
        before = spectrum.transformed_lines();
        spectrum.render(&audio, 0, i64::from(w) * 288, &mut image, w, w, h, 10);
        assert_eq!(spectrum.overlaps(), 8);
        assert!(spectrum.transformed_lines() > before);
    }

    #[test]
    fn realfft_tile_engine_produces_valid_bgra() {
        let signal = test_signal(48_000);
        let audio = display_audio(&signal, None);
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
        let wide_audio = display_audio(&wide, None);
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
