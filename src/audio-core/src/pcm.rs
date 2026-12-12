pub trait AudioPcmSource: Send + Sync {
    fn sample_rate(&self) -> u32;
    fn sample_count(&self) -> i64;
    fn decoded(&self) -> i64 {
        self.sample_count()
    }
    fn duration_ms(&self) -> i64 {
        let rate = i64::from(self.sample_rate());
        if rate <= 0 {
            return 0;
        }
        self.sample_count().saturating_mul(1000) / rate
    }
    fn read_mono_i16(&self, start_sample: i64, out: &mut [i16]);
    fn read_mono_f32(&self, start_sample: i64, out: &mut [f32]) {
        if out.is_empty() {
            return;
        }
        let mut tmp = vec![0i16; out.len()];
        self.read_mono_i16(start_sample, &mut tmp);
        for (dst, &src) in out.iter_mut().zip(tmp.iter()) {
            *dst = f32::from(src) / 32768.0;
        }
    }
}

pub fn audio_scale_from_slider(position: i32) -> f32 {
    (position as f32 / 50.0).powi(3)
}

pub fn playback_volume_from_slider(position: i32) -> f32 {
    if position <= 50 {
        audio_scale_from_slider(position)
    } else {
        1.0 + (1.5 - 1.0) * ((position - 50) as f32 / 50.0)
    }
}

pub fn apply_legacy_volume(samples: &mut [i16], volume: f64) {
    if volume == 1.0 {
        return;
    }
    for s in samples.iter_mut() {
        let value = (f64::from(*s) * volume + 0.5) as i32;
        *s = value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: AudioGain.SliderCurves
    #[test]
    fn slider_curves() {
        assert_eq!(audio_scale_from_slider(50), 1.0);
        assert_eq!(audio_scale_from_slider(100), 8.0);
        assert_eq!(audio_scale_from_slider(25), 0.125);
        assert_eq!(playback_volume_from_slider(25), 0.125);
        assert_eq!(playback_volume_from_slider(50), 1.0);
        assert_eq!(playback_volume_from_slider(75), 1.25);
        assert_eq!(playback_volume_from_slider(100), 1.5);
        assert!((playback_volume_from_slider(1) - (1.0f32 / 50.0).powi(3)).abs() < 1e-9);
    }
}
