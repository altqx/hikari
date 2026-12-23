pub const SPECTRUM_LINE_LENGTH: usize = 1 << 10;
pub const SPECTRUM_DOUBLE_LENGTH: usize = SPECTRUM_LINE_LENGTH * 2;

pub type SpectrumLine = [f32; SPECTRUM_LINE_LENGTH];

pub trait AudioPcmSource: Send + Sync {
    fn sample_rate(&self) -> i32;
    fn sample_count(&self) -> i64;
    fn read(&self, start_sample: i64, out: &mut [i16]);
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrequencyPeaks {
    pub times: Vec<i32>,
    pub intensities: Vec<i32>,
}

const PI_F32: f32 = std::f32::consts::PI;

fn sin_cos_series(m: u32, n: u32, b: u32, a: u32) -> f64 {
    if m == n {
        return 1.0;
    }
    let ratio = f64::from(a as f32 * PI_F32 / b as f32);
    1.0 - ratio * ratio / f64::from(m) / f64::from(m + 1) * sin_cos_series(m + 2, n, b, a)
}

fn legacy_sin(b: u32, a: u32) -> f32 {
    let ratio = f64::from(a as f32 * PI_F32 / b as f32);
    (ratio * sin_cos_series(2, 24, b, a)) as f32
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

    let wtemp = -legacy_sin(n as u32, 1);
    let wpr = (-2.0 * f64::from(wtemp) * f64::from(wtemp)) as f32;
    let wpi = -legacy_sin(n as u32, 2);
    let mut wr: f32 = 1.0;
    let mut wi: f32 = 0.0;
    let mut i = 0;
    while i < n {
        let tempr = data[i + n] * wr - data[i + n + 1] * wi;
        let tempi = data[i + n] * wi + data[i + n + 1] * wr;
        data[i + n] = data[i] - tempr;
        data[i + n + 1] = data[i + 1] - tempi;
        data[i] += tempr;
        data[i + 1] += tempi;

        let prev_wr = wr;
        wr += wr * wpr - wi * wpi;
        wi += wi * wpr + prev_wr * wpi;
        i += 2;
    }
}

fn scramble(data: &mut [f32], nn: usize) {
    let n = nn << 1;
    let mut j: usize = 1;
    let mut i: usize = 1;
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

pub fn legacy_spectrum_line(samples: &[i16; SPECTRUM_DOUBLE_LENGTH]) -> SpectrumLine {
    let mut output = [0.0f32; SPECTRUM_DOUBLE_LENGTH * 2];
    for (i, &sample) in samples.iter().enumerate() {
        output[i * 2] = f32::from(sample);
        output[i * 2 + 1] = 0.0;
    }
    legacy_fft(&mut output);
    let mut magnitudes = [0.0f32; SPECTRUM_LINE_LENGTH];
    for (j, mag) in magnitudes.iter_mut().enumerate() {
        let re = output[j * 2];
        let im = output[j * 2 + 1];
        *mag = (re * re + im * im).sqrt();
    }
    magnitudes
}

fn band_index(value: i32) -> usize {
    let last = SPECTRUM_LINE_LENGTH - 1;
    let unsigned = value as isize as usize;
    unsigned.min(last)
}

pub fn legacy_frequency_peaks(
    audio: &dyn AudioPcmSource,
    time_start: i64,
    time_end: i64,
    freq_start: i32,
    freq_end: i32,
    peek: i32,
) -> FrequencyPeaks {
    let mut out = FrequencyPeaks::default();
    let sample_rate = audio.sample_rate();
    if sample_rate <= 0 {
        return out;
    }
    let bins_step = sample_rate as u64 / SPECTRUM_DOUBLE_LENGTH as u64;
    if bins_step == 0 {
        return out;
    }

    let range_start = time_start.saturating_mul(i64::from(sample_rate)) / 1000;
    let range_end = time_end.saturating_mul(i64::from(sample_rate)) / 1000;
    let first_line = (range_start as u64) / SPECTRUM_DOUBLE_LENGTH as u64;
    let silent_from = (audio.sample_count().max(0) as u64).div_ceil(SPECTRUM_DOUBLE_LENGTH as u64);
    let last_line = (range_end as u64 / SPECTRUM_DOUBLE_LENGTH as u64).min(silent_from);
    if first_line > last_line {
        return out;
    }

    let index_start = band_index((i64::from(freq_start) / bins_step as i64) as i32);
    let mut index_end = band_index((i64::from(freq_end) / bins_step as i64) as i32);
    if index_end < index_start {
        index_end = index_start;
    }

    let maxpower = f64::from((1 << 15) * 100);
    let upscale = (16384 / SPECTRUM_LINE_LENGTH) as f64;

    let mut last_time: i64 = -1;
    let mut last_intensity: i32 = 0;
    let mut last_intensity_time: i32 = 0;
    let mut buf = [0i16; SPECTRUM_DOUBLE_LENGTH];

    let mut i = first_line;
    loop {
        let sample_pos = (i as i64).saturating_mul(SPECTRUM_DOUBLE_LENGTH as i64);
        audio.read(sample_pos, &mut buf);
        let line = legacy_spectrum_line(&buf);
        let time = ((i as i64) * SPECTRUM_DOUBLE_LENGTH as i64 * 1000) / i64::from(sample_rate);

        let mut reached = false;
        if last_time < time {
            for &bin in &line[index_start..=index_end] {
                let intensity = (100.0 * (f64::from(bin) * upscale) / maxpower) as i32;
                if peek == 0 {
                    if last_intensity < intensity {
                        last_intensity = intensity;
                    }
                } else if intensity >= peek {
                    if last_intensity < intensity {
                        last_intensity = intensity;
                        last_intensity_time = time as i32;
                    }
                    reached = true;
                }
            }
            if peek == 0 {
                out.times.push(time as i32);
                out.intensities.push(last_intensity);
                last_intensity = 0;
            } else if last_intensity != 0 && !reached {
                out.times.push(last_intensity_time);
                last_intensity = 0;
            }
        }
        last_time = time;
        if i == last_line {
            break;
        }
        i += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tone(i64);

    impl AudioPcmSource for Tone {
        fn sample_rate(&self) -> i32 {
            48_000
        }

        fn sample_count(&self) -> i64 {
            self.0
        }

        fn read(&self, start_sample: i64, out: &mut [i16]) {
            for (at, sample) in (start_sample..).zip(out) {
                *sample = match at % 48 {
                    _ if at >= self.0 => 0,
                    0..24 => 20_000,
                    _ => -20_000,
                };
            }
        }
    }

    #[test]
    fn a_range_without_an_end_stops_where_the_sound_does() {
        let second = Tone(48_000);
        let all = legacy_frequency_peaks(&second, 0, i64::MAX, 0, 24_000, 0);
        assert_eq!(all.times.len(), 25);
        assert!(all.intensities[0] > 0);
        assert_eq!(all.intensities[24], 0);
        let held = legacy_frequency_peaks(&second, 0, i64::MAX, 0, 24_000, 1);
        assert_eq!(held.times.len(), 1);
        let after = legacy_frequency_peaks(&second, 5_000, i64::MAX, 0, 24_000, 0);
        assert!(after.times.is_empty());
    }
}
