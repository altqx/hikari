use std::sync::{Arc, Weak};

use hikari_audio_core::{AudioView, DisplayAudio, WaveformColumns, legacy_waveform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WaveformCacheKey {
    audio_generation: u64,
    audio_ptr: usize,
    decoded_samples: i64,
    finished: bool,
    position_sample: i64,
    width: i32,
    height: i32,
    samples_per_px: i32,
    scale_bits: u32,
}

pub(super) fn canonical_scale_bits(scale: f32) -> u32 {
    if scale.is_nan() {
        f32::NAN.to_bits()
    } else if scale == 0.0 {
        0.0_f32.to_bits()
    } else {
        scale.to_bits()
    }
}

impl WaveformCacheKey {
    fn from_state(audio_generation: u64, audio: &Arc<DisplayAudio>, view: &AudioView) -> Self {
        Self {
            audio_generation,
            audio_ptr: Arc::as_ptr(audio) as usize,
            decoded_samples: audio.decoded(),
            finished: audio.finished(),
            position_sample: view.position_sample(),
            width: view.width(),
            height: view.height(),
            samples_per_px: view.samples(),
            scale_bits: canonical_scale_bits(view.scale()),
        }
    }
}

#[derive(Default)]
pub(super) struct WaveformCache {
    key: Option<WaveformCacheKey>,
    audio_ref: Option<Weak<DisplayAudio>>,
    columns: Arc<WaveformColumns>,
    hits: u64,
    computations: u64,
}

impl WaveformCache {
    pub(super) fn update(
        &mut self,
        audio_generation: u64,
        audio: &Arc<DisplayAudio>,
        view: &AudioView,
    ) {
        let key = WaveformCacheKey::from_state(audio_generation, audio, view);
        let same_audio = self.audio_ref.as_ref().is_some_and(|weak| {
            weak.strong_count() > 0 && std::ptr::eq(weak.as_ptr(), Arc::as_ptr(audio))
        });
        if same_audio && self.key == Some(key) {
            self.hits += 1;
            return;
        }
        self.columns = Arc::new(legacy_waveform(
            audio,
            view.position_sample(),
            view.width(),
            view.height(),
            view.samples(),
            view.scale(),
        ));
        self.key = Some(key);
        self.audio_ref = Some(Arc::downgrade(audio));
        self.computations += 1;
    }

    pub(super) fn clear(&mut self) {
        self.key = None;
        self.audio_ref = None;
        if !self.columns.min.is_empty() || !self.columns.peak.is_empty() {
            self.columns = Arc::new(WaveformColumns::default());
        }
    }

    pub(super) fn columns_arc(&self) -> &Arc<WaveformColumns> {
        &self.columns
    }

    #[cfg(test)]
    pub(super) fn columns(&self) -> &WaveformColumns {
        &self.columns
    }

    #[cfg(test)]
    pub(super) fn hits(&self) -> u64 {
        self.hits
    }

    #[cfg(test)]
    pub(super) fn computations(&self) -> u64 {
        self.computations
    }
}

#[cfg(test)]
mod tests {
    use hikari_audio_core::{audio_scale_from_slider, ram_audio_store};

    use super::*;

    fn make_tone(rate: i32, seconds: i64, freq: f64, finish: bool) -> Arc<DisplayAudio> {
        let count = i64::from(rate) * seconds;
        let audio = Arc::new(DisplayAudio::new(rate, count, Some(ram_audio_store(1))));
        let frames = if finish { count } else { count / 2 };
        let mut chunk = vec![0i16; 4096];
        let mut written = 0i64;
        while written < frames {
            let n = (frames - written).min(chunk.len() as i64) as usize;
            for (i, sample) in chunk.iter_mut().take(n).enumerate() {
                let t = (written + i as i64) as f64 / f64::from(rate);
                *sample = ((2.0 * std::f64::consts::PI * freq * t).sin() * 20_000.0) as i16;
            }
            audio.append_frames(&chunk[..n], n as i64, 1);
            written += n as i64;
        }
        if finish {
            audio.finish();
        }
        audio
    }

    #[test]
    fn waveform_cache_hits_when_unchanged_and_invalidates_on_every_axis() {
        let audio = make_tone(48_000, 30, 440.0, false);
        let mut view = AudioView::new();
        view.set_source(audio.sample_rate(), audio.sample_count());
        view.set_samples_percent(50, false, 0.5, 12);
        view.resize(320, 120, 22, 12);

        let mut cache = WaveformCache::default();
        let fresh = |a: &DisplayAudio, v: &AudioView| {
            legacy_waveform(
                a,
                v.position_sample(),
                v.width(),
                v.height(),
                v.samples(),
                v.scale(),
            )
        };

        cache.update(1, &audio, &view);
        assert_eq!((cache.computations(), cache.hits()), (1, 0));
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        cache.update(1, &audio, &view);
        assert_eq!((cache.computations(), cache.hits()), (1, 1));

        let extra = vec![12_000i16; 4096];
        audio.append_frames(&extra, extra.len() as i64, 1);
        cache.update(1, &audio, &view);
        assert_eq!(cache.computations(), 2);
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        audio.finish();
        cache.update(1, &audio, &view);
        assert_eq!(cache.computations(), 3);
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        view.update_position(24_000, true, 12);
        assert!(view.position_sample() > 0);
        cache.update(1, &audio, &view);
        assert_eq!(cache.computations(), 4);
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        view.set_samples_percent(25, true, 0.5, 12);
        cache.update(1, &audio, &view);
        assert_eq!(cache.computations(), 5);
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        view.set_scale(audio_scale_from_slider(80));
        cache.update(1, &audio, &view);
        assert_eq!(cache.computations(), 6);
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        view.resize(480, 160, 22, 12);
        cache.update(1, &audio, &view);
        assert_eq!(cache.computations(), 7);
        assert_eq!(cache.columns(), &fresh(&audio, &view));

        let audio2 = make_tone(48_000, 30, 880.0, true);
        cache.update(2, &audio2, &view);
        assert_eq!(cache.computations(), 8);
        assert_eq!(cache.columns(), &fresh(&audio2, &view));

        cache.clear();
        assert!(cache.columns().min.is_empty());
        cache.update(2, &audio2, &view);
        assert_eq!(cache.computations(), 9);
        assert_eq!(cache.columns(), &fresh(&audio2, &view));

        assert_eq!(
            canonical_scale_bits(f32::from_bits(0x7fc0_0001)),
            canonical_scale_bits(f32::from_bits(0xffc0_0002))
        );
        assert_eq!(canonical_scale_bits(-0.0), canonical_scale_bits(0.0));
    }
}
