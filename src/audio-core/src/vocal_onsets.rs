use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hikari_task_pool::TaskPool;

use crate::pcm::AudioPcmSource;
use crate::spectrum::{SPECTRUM_DOUBLE_LENGTH, SPECTRUM_LINE_LENGTH, legacy_fft};

pub const ONSET_HOP_MS: i32 = 10;
pub const ONSET_MIN_GAP_MS: i32 = 50;
pub const ONSET_SNAP_WINDOW_MS: i32 = 100;
pub const ONSET_MAX_MS: i64 = 6 * 3600 * 1000;

const BAND_LOW_HZ: f64 = 150.0;
const BAND_HIGH_HZ: f64 = 4000.0;
const WINDOW_MS: i32 = 40;
const LAG: usize = 2;
const LOG_GAMMA: f64 = 100.0;
const PEAK_SPAN: i64 = 3;
const MEAN_SPAN: i64 = 10;
const MEDIAN_SPAN: i64 = 25;
const DELTA: f64 = 0.12;
const MIN_DELTA: f64 = 0.08;
const QUIET_RMS: f64 = 0.004;
const BLOCK_FRAMES: i64 = 200;

struct Envelope {
    flux: Vec<f64>,
    energy: Vec<f64>,
}

fn envelope(audio: &dyn AudioPcmSource, cancel: Option<&AtomicBool>) -> Option<Envelope> {
    let rate = i64::from(audio.sample_rate());
    let samples = audio
        .sample_count()
        .min(audio.decoded())
        .min((ONSET_MAX_MS / 1000) * rate);
    let frames = samples * 1000 / rate / i64::from(ONSET_HOP_MS) + 1;
    let window = (SPECTRUM_DOUBLE_LENGTH as i64).min(rate * i64::from(WINDOW_MS) / 1000) as usize;
    let low_bin =
        ((BAND_LOW_HZ * SPECTRUM_DOUBLE_LENGTH as f64 / rate as f64).ceil() as usize).max(1);
    let high_bin = ((BAND_HIGH_HZ * SPECTRUM_DOUBLE_LENGTH as f64 / rate as f64).floor() as usize)
        .min(SPECTRUM_LINE_LENGTH - 2);

    let hann: Vec<f32> = (0..window)
        .map(|i| (0.5 - 0.5 * (2.0 * PI * (i as f64 + 0.5) / window as f64).cos()) as f32)
        .collect();
    let scale = 1.0 / (32768.0 * window as f64 / 4.0);
    let centre = |frame: i64| -> i64 { frame * i64::from(ONSET_HOP_MS) * rate / 1000 };

    let mut out = Envelope {
        flux: vec![0.0; frames as usize],
        energy: vec![0.0; frames as usize],
    };

    let mut band_end = Vec::new();
    let mut k = low_bin;
    while k <= high_bin {
        let hz = (k as f64) * (rate as f64) / SPECTRUM_DOUBLE_LENGTH as f64;
        let end = ((hz * 2.0_f64.powf(1.0 / 12.0) * SPECTRUM_DOUBLE_LENGTH as f64 / rate as f64)
            .ceil() as usize)
            .max(k + 1)
            .min(high_bin + 1);
        band_end.push(end);
        k = end;
    }
    let bands = band_end.len();
    let mut history = vec![vec![0.0f32; bands + 2]; LAG + 1];
    let mut pcm = Vec::new();
    let mut data = [0.0f32; SPECTRUM_DOUBLE_LENGTH * 2];

    let mut block = 0i64;
    while block < frames {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return None;
        }
        let last = frames.min(block + BLOCK_FRAMES);
        let first = centre(block) - (window as i64) / 2;
        let end = centre(last) + window as i64;
        pcm.resize((end - first) as usize, 0i16);
        audio.read_mono_i16(first, &mut pcm);

        let block_silent = !pcm.iter().any(|&v| v != 0);
        if block_silent {
            for f in block..last {
                let now_idx = (f as usize) % (LAG + 1);
                history[now_idx].fill(0.0);
            }
            block += BLOCK_FRAMES;
            continue;
        }

        for f in block..last {
            let c = centre(f);
            let at_off = (c - (window as i64) / 2 - first) as usize;
            let at = &pcm[at_off..at_off + window];
            let silent = !at.iter().any(|&v| v != 0);
            let now_idx = (f as usize) % (LAG + 1);
            let before_idx = ((f as usize) + 1) % (LAG + 1);
            if silent {
                history[now_idx].fill(0.0);
            } else {
                data.fill(0.0);
                for i in 0..window {
                    data[i * 2] = f32::from(at[i]) * hann[i];
                }
                legacy_fft(&mut data);
                let now = &mut history[now_idx];
                let mut bin = low_bin;
                for (b, &end_bin) in band_end.iter().enumerate() {
                    let mut sum = 0.0f64;
                    while bin < end_bin {
                        let re = f64::from(data[bin * 2]);
                        let im = f64::from(data[bin * 2 + 1]);
                        sum += (re * re + im * im).sqrt();
                        bin += 1;
                    }
                    now[b + 1] = (LOG_GAMMA * sum * scale).ln_1p() as f32;
                }
                if bands > 0 {
                    now[0] = now[1];
                    now[bands + 1] = now[bands];
                }
            }
            let mut flux = 0.0f64;
            if f >= LAG as i64 {
                let now = &history[now_idx];
                let before = &history[before_idx];
                for b in 1..=bands {
                    let prev = before[b - 1].max(before[b]).max(before[b + 1]);
                    flux += f64::from((now[b] - prev).max(0.0));
                }
            }
            out.flux[f as usize] = if bands > 0 { flux / bands as f64 } else { 0.0 };
            let from_off = (c - first) as usize;
            let length = (centre(f + 1) - c).max(1) as usize;
            let mut energy = 0.0f64;
            for &s in &pcm[from_off..from_off + length] {
                let v = f64::from(s);
                energy += v * v;
            }
            out.energy[f as usize] = energy / (length as f64) / (32768.0 * 32768.0);
        }
        block += BLOCK_FRAMES;
    }
    Some(out)
}

fn local_mean(v: &[f64], at: i64, span: i64) -> f64 {
    let first = (at - span).max(0) as usize;
    let last = (at + span).min(v.len() as i64 - 1) as usize;
    let sum: f64 = v[first..=last].iter().sum();
    sum / (last - first + 1) as f64
}

fn local_median(v: &[f64], at: i64, span: i64, scratch: &mut Vec<f64>) -> f64 {
    let first = (at - span).max(0) as usize;
    let last = (at + span).min(v.len() as i64 - 1) as usize;
    scratch.clear();
    scratch.extend_from_slice(&v[first..=last]);
    let mid = scratch.len() / 2;
    let (_, median, _) = scratch.select_nth_unstable_by(mid, f64::total_cmp);
    *median
}

pub fn detect_vocal_onsets(
    audio: &dyn AudioPcmSource,
    cancel: Option<&AtomicBool>,
) -> Option<Vec<i32>> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return None;
    }
    let mut onsets = Vec::new();
    if audio.sample_rate() == 0 || audio.sample_count().min(audio.decoded()) <= 0 {
        return Some(onsets);
    }
    let env = envelope(audio, cancel)?;
    let flux = &env.flux;
    let energy = &env.energy;
    let frames = flux.len() as i64;

    let mut sorted = flux.clone();
    let rank_idx = (sorted.len() - 1) * 99 / 100;
    let (_, &mut flux_scale, _) = sorted.select_nth_unstable_by(rank_idx, f64::total_cmp);
    if flux_scale <= 0.0 {
        return Some(onsets);
    }

    let mut scratch = Vec::new();
    let quiet = QUIET_RMS * QUIET_RMS;
    for f in 0..frames {
        let value = flux[f as usize];
        if value <= 0.0 {
            continue;
        }
        let mut peak = true;
        let last = (frames - 1).min(f + PEAK_SPAN);
        let first = (f - PEAK_SPAN).max(0);
        for g in first..=last {
            if g == f {
                continue;
            }
            let fg = flux[g as usize];
            if !(fg < value || (g > f && fg <= value)) {
                peak = false;
                break;
            }
        }
        if !peak {
            continue;
        }
        let local =
            local_mean(flux, f, MEAN_SPAN).max(local_median(flux, f, MEDIAN_SPAN, &mut scratch));
        let threshold = local + MIN_DELTA.max(DELTA * flux_scale);
        if value < threshold {
            continue;
        }
        let mut at = f;
        let mut sharpest = 2.0f64;
        let floor = quiet / 16.0;
        let r_start = (f - 5).max(1);
        let r_end = (f + 3).min(frames - 1);
        for g in r_start..=r_end {
            let rise = (energy[g as usize] + floor) / (energy[(g - 1) as usize] + floor);
            if rise > sharpest {
                sharpest = rise;
                at = g;
            }
        }
        let mut loudest = 0.0f64;
        for g in at..frames.min(at + 5) {
            loudest = loudest.max(energy[g as usize]);
        }
        if loudest < quiet {
            continue;
        }
        let ms = (at * i64::from(ONSET_HOP_MS)) as i32;
        if let Some(&prev) = onsets.last()
            && ms - prev < ONSET_MIN_GAP_MS
        {
            continue;
        }
        onsets.push(ms);
    }
    Some(onsets)
}

pub fn snap_to_onset(onsets_ms: &[i32], ms: i32, window_ms: i32, low_ms: i32, high_ms: i32) -> i32 {
    let low = i64::from(low_ms).max(i64::from(ms) - i64::from(window_ms));
    let high = i64::from(high_ms).min(i64::from(ms) + i64::from(window_ms));
    let mut best = ms;
    let mut best_distance = -1i64;
    let start_idx = onsets_ms.partition_point(|&v| i64::from(v) < low);
    for &onset in &onsets_ms[start_idx..] {
        if i64::from(onset) > high {
            break;
        }
        let distance = (i64::from(onset) - i64::from(ms)).abs();
        if best_distance < 0 || distance < best_distance {
            best = onset;
            best_distance = distance;
        }
    }
    best
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct OnsetCacheKey {
    serial: u64,
    sample_rate: u32,
    sample_count: i64,
}

pub struct OnsetService {
    pool: Arc<TaskPool>,
    generation: Arc<AtomicU64>,
    cancel: Mutex<Arc<AtomicBool>>,
    cache: Arc<Mutex<HashMap<OnsetCacheKey, Arc<[i32]>>>>,
}

impl OnsetService {
    pub fn new(pool: Arc<TaskPool>) -> Self {
        Self {
            pool,
            generation: Arc::new(AtomicU64::new(0)),
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn cancel_current(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        let guard = self.cancel.lock().unwrap_or_else(|e| e.into_inner());
        guard.store(true, Ordering::Release);
    }

    pub fn cached(&self, serial: u64, audio: &dyn AudioPcmSource) -> Option<Arc<[i32]>> {
        let key = OnsetCacheKey {
            serial,
            sample_rate: audio.sample_rate(),
            sample_count: audio.sample_count(),
        };
        self.cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
    }

    pub fn request<F>(&self, serial: u64, audio: Arc<dyn AudioPcmSource>, on_ready: F)
    where
        F: FnOnce(Option<Arc<[i32]>>) + Send + 'static,
    {
        let key = OnsetCacheKey {
            serial,
            sample_rate: audio.sample_rate(),
            sample_count: audio.sample_count(),
        };
        if let Some(hit) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
        {
            on_ready(Some(hit));
            return;
        }
        let generation_id = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut cur = self.cancel.lock().unwrap_or_else(|e| e.into_inner());
            cur.store(true, Ordering::Release);
            *cur = Arc::clone(&cancel_flag);
        }
        let generation = Arc::clone(&self.generation);
        let cache = Arc::clone(&self.cache);
        self.pool.submit(move || {
            let detected = detect_vocal_onsets(audio.as_ref(), Some(&cancel_flag));
            if generation.load(Ordering::Acquire) != generation_id {
                on_ready(None);
                return;
            }
            let result = detected.map(|v| {
                let arc: Arc<[i32]> = Arc::from(v);
                cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key, Arc::clone(&arc));
                arc
            });
            on_ready(result);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_audio::DisplayAudio;

    struct Note {
        start_ms: i32,
        length_ms: i32,
        f0: f64,
        level: f64,
        attack_ms: i32,
        vibrato_cents: f64,
        harmonics: i32,
    }

    impl Default for Note {
        fn default() -> Self {
            Self {
                start_ms: 0,
                length_ms: 0,
                f0: 220.0,
                level: 0.3,
                attack_ms: 10,
                vibrato_cents: 30.0,
                harmonics: 16,
            }
        }
    }

    struct Track {
        rate: i32,
        samples: Vec<f64>,
    }

    impl Track {
        fn new(ms: i32, rate: i32) -> Self {
            Self {
                rate,
                samples: vec![0.0; (i64::from(ms) * i64::from(rate) / 1000) as usize],
            }
        }

        fn add(&mut self, note: Note) {
            let first = i64::from(note.start_ms) * i64::from(self.rate) / 1000;
            let length = i64::from(note.length_ms) * i64::from(self.rate) / 1000;
            let attack = f64::from(note.attack_ms) * f64::from(self.rate) / 1000.0;
            let release = 30.0 * f64::from(self.rate) / 1000.0;
            let mut phase = 0.0f64;
            for i in 0..length {
                if first + i >= self.samples.len() as i64 {
                    break;
                }
                let t = i as f64 / f64::from(self.rate);
                let vibrato = note.vibrato_cents / 1200.0 * (2.0 * PI * 5.5 * t).sin();
                let f = note.f0 * 2.0_f64.powf(vibrato);
                phase += 2.0 * PI * f / f64::from(self.rate);
                let mut v = 0.0f64;
                for k in 1..=note.harmonics {
                    if note.f0 * f64::from(k) > f64::from(self.rate) / 2.0 - 500.0 {
                        break;
                    }
                    let fk = note.f0 * f64::from(k);
                    let formant = 1.0
                        + 2.0 * (-((fk - 700.0) / 300.0).powi(2)).exp()
                        + 1.5 * (-((fk - 1200.0) / 300.0).powi(2)).exp()
                        + (-((fk - 2600.0) / 500.0).powi(2)).exp();
                    v += formant / f64::from(k) * (f64::from(k) * phase).sin();
                }
                let envelope = if (i as f64) < attack {
                    i as f64 / attack
                } else if (i as f64) > (length as f64) - release {
                    ((length - i) as f64 / release).max(0.0)
                } else {
                    1.0
                };
                self.samples[(first + i) as usize] += note.level * 0.35 * envelope * v;
            }
        }

        fn noise(&mut self, level: f64) {
            let mut seed = 4242u32;
            for s in &mut self.samples {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                *s += level * (f64::from((seed >> 8) & 0xFFFF) / 32768.0 - 1.0);
            }
        }

        fn sine(&mut self, start_ms: i32, length_ms: i32, f: f64, level: f64) {
            let first = i64::from(start_ms) * i64::from(self.rate) / 1000;
            let length = i64::from(length_ms) * i64::from(self.rate) / 1000;
            let ramp = 0.02 * f64::from(self.rate);
            for i in 0..length {
                if first + i >= self.samples.len() as i64 {
                    break;
                }
                let env = (1.0f64)
                    .min(i as f64 / ramp)
                    .min((length - i) as f64 / ramp);
                self.samples[(first + i) as usize] +=
                    level * env * (2.0 * PI * f * i as f64 / f64::from(self.rate)).sin();
            }
        }

        fn audio(&self) -> DisplayAudio {
            let pcm: Vec<i16> = self
                .samples
                .iter()
                .map(|&s| (s * 32767.0).clamp(-32768.0, 32767.0).round() as i16)
                .collect();
            let audio = DisplayAudio::new(self.rate, pcm.len() as i64, None);
            audio.append_frames(&pcm, pcm.len() as i64, 1);
            audio.finish();
            audio
        }
    }

    fn onsets(track: &Track) -> Vec<i32> {
        detect_vocal_onsets(&track.audio(), None).expect("detected")
    }

    fn assert_onsets(found: &[i32], expected: &[i32], tolerance_ms: i32) {
        assert_eq!(
            found.len(),
            expected.len(),
            "found={found:?} expected={expected:?}"
        );
        for (i, (&f, &e)) in found.iter().zip(expected.iter()).enumerate() {
            assert!(
                (f - e).abs() <= tolerance_ms,
                "onset {i}: got {f}, expected {e} +/- {tolerance_ms}, found={found:?}"
            );
        }
    }

    // parity: VocalOnsets.NotesAfterSilenceStartWhereTheVoiceDoes
    #[test]
    fn notes_after_silence_start_where_the_voice_does() {
        let mut track = Track::new(4000, 48_000);
        let starts = [300, 900, 1450, 2230, 3010];
        let pitches = [220.0, 262.0, 196.0, 294.0, 247.0];
        for (&start_ms, &f0) in starts.iter().zip(pitches.iter()) {
            track.add(Note {
                start_ms,
                length_ms: 400,
                f0,
                ..Default::default()
            });
        }
        track.noise(0.001);
        let found = onsets(&track);
        assert_onsets(&found, &starts, 10);
        for &ms in &found {
            assert_eq!(ms % ONSET_HOP_MS, 0);
        }
    }

    // parity: VocalOnsets.SyllablesJoinedByAShortDip
    #[test]
    fn syllables_joined_by_a_short_dip() {
        let mut track = Track::new(3000, 48_000);
        let starts = [200, 640, 1010, 1490, 2000];
        let pitches = [220.0, 247.0, 262.0, 220.0, 196.0];
        for i in 0..starts.len() {
            let next = if i + 1 < starts.len() {
                starts[i + 1]
            } else {
                2600
            };
            track.add(Note {
                start_ms: starts[i],
                length_ms: next - starts[i] - 20,
                f0: pitches[i],
                attack_ms: 15,
                ..Default::default()
            });
        }
        track.noise(0.002);
        assert_onsets(&onsets(&track), &starts, 20);
    }

    // parity: VocalOnsets.AVoiceOverAHeldChord
    #[test]
    fn a_voice_over_a_held_chord() {
        let mut track = Track::new(4000, 48_000);
        for f0 in [110.0, 138.6, 164.8] {
            track.add(Note {
                start_ms: 100,
                length_ms: 3800,
                f0,
                level: 0.12,
                attack_ms: 40,
                vibrato_cents: 0.0,
                ..Default::default()
            });
        }
        let starts = [800, 1400, 2050, 2900];
        let pitches = [330.0, 294.0, 392.0, 349.0];
        for (&start_ms, &f0) in starts.iter().zip(pitches.iter()) {
            track.add(Note {
                start_ms,
                length_ms: 450,
                f0,
                ..Default::default()
            });
        }
        track.noise(0.001);
        let mut expected = vec![100];
        expected.extend_from_slice(&starts);
        assert_onsets(&onsets(&track), &expected, 20);
    }

    // parity: VocalOnsets.AHeldNoteWithVibratoStartsOnce
    #[test]
    fn a_held_note_with_vibrato_starts_once() {
        let mut track = Track::new(4000, 48_000);
        track.add(Note {
            start_ms: 500,
            length_ms: 3000,
            f0: 330.0,
            vibrato_cents: 60.0,
            ..Default::default()
        });
        track.noise(0.001);
        assert_onsets(&onsets(&track), &[500], 10);
    }

    // parity: VocalOnsets.BassBelowTheVoiceStartsNone
    #[test]
    fn bass_below_the_voice_starts_none() {
        let mut track = Track::new(3000, 48_000);
        track.sine(200, 2500, 55.0, 0.4);
        track.add(Note {
            start_ms: 1200,
            length_ms: 600,
            f0: 262.0,
            ..Default::default()
        });
        track.noise(0.001);
        assert_onsets(&onsets(&track), &[1200], 10);
    }

    // parity: VocalOnsets.SilenceAndNoiseStartNothing
    #[test]
    fn silence_and_noise_start_nothing() {
        let quiet = Track::new(2000, 48_000);
        assert!(onsets(&quiet).is_empty());
        let mut noisy = Track::new(2000, 48_000);
        noisy.noise(0.003);
        assert!(onsets(&noisy).is_empty());
        let none = detect_vocal_onsets(&DisplayAudio::silence(48_000, 0), None).expect("some");
        assert!(none.is_empty());
    }

    // parity: VocalOnsets.OtherSampleRates
    #[test]
    fn other_sample_rates() {
        for rate in [44_100, 22_050] {
            let mut track = Track::new(2500, rate);
            track.add(Note {
                start_ms: 400,
                length_ms: 500,
                f0: 220.0,
                ..Default::default()
            });
            track.add(Note {
                start_ms: 1300,
                length_ms: 500,
                f0: 294.0,
                ..Default::default()
            });
            track.noise(0.001);
            assert_onsets(&onsets(&track), &[400, 1300], 10);
        }
    }

    // parity: VocalOnsets.AudioPastTheCapIsNotLookedAt
    #[test]
    fn audio_past_the_cap_is_not_looked_at() {
        let found =
            detect_vocal_onsets(&DisplayAudio::silence(48_000, 3_000_000_000_000_000), None)
                .expect("some");
        assert!(found.is_empty());
    }

    // parity: VocalOnsets.CancelEndsTheDetection
    #[test]
    fn cancel_ends_the_detection() {
        let mut track = Track::new(3000, 48_000);
        track.add(Note {
            start_ms: 300,
            length_ms: 400,
            ..Default::default()
        });
        let cancel = AtomicBool::new(true);
        assert_eq!(detect_vocal_onsets(&track.audio(), Some(&cancel)), None);
    }

    // parity: VocalOnsets.SnapTakesTheNearestOnsetInTheWindowAndBounds
    #[test]
    fn snap_takes_the_nearest_onset_in_the_window_and_bounds() {
        let found = [1000, 1200, 1300, 2000];
        assert_eq!(snap_to_onset(&found, 1040, 100, i32::MIN, i32::MAX), 1000);
        assert_eq!(snap_to_onset(&found, 1180, 100, i32::MIN, i32::MAX), 1200);
        assert_eq!(snap_to_onset(&found, 1250, 100, i32::MIN, i32::MAX), 1200);
        assert_eq!(snap_to_onset(&found, 1260, 100, i32::MIN, i32::MAX), 1300);
        assert_eq!(snap_to_onset(&found, 1500, 100, i32::MIN, i32::MAX), 1500);
        assert_eq!(snap_to_onset(&found, 1900, 100, i32::MIN, i32::MAX), 2000);
        assert_eq!(snap_to_onset(&found, 1899, 100, i32::MIN, i32::MAX), 1899);
        assert_eq!(snap_to_onset(&found, 900, 100, i32::MIN, i32::MAX), 1000);
        assert_eq!(snap_to_onset(&found, 2101, 100, i32::MIN, i32::MAX), 2101);
        assert_eq!(snap_to_onset(&[], 1040, 100, i32::MIN, i32::MAX), 1040);
        assert_eq!(snap_to_onset(&found, 1240, 100, 1210, i32::MAX), 1300);
        assert_eq!(snap_to_onset(&found, 1240, 100, i32::MIN, 1290), 1200);
        assert_eq!(snap_to_onset(&found, 1040, 100, 1010, 1190), 1040);
    }

    #[test]
    fn onset_service_caches_on_task_pool() {
        let pool = Arc::new(TaskPool::new(1));
        let service = OnsetService::new(pool);
        let mut track = Track::new(1500, 48_000);
        track.add(Note {
            start_ms: 400,
            length_ms: 400,
            f0: 262.0,
            ..Default::default()
        });
        let audio: Arc<dyn AudioPcmSource> = Arc::new(track.audio());
        let (tx, rx) = std::sync::mpsc::channel();
        service.request(1, Arc::clone(&audio), move |res| {
            let _ = tx.send(res);
        });
        let got = rx.recv().unwrap().expect("onsets");
        assert_onsets(&got, &[400], 10);
        assert_eq!(service.cached(1, audio.as_ref()), Some(got));
    }
}
