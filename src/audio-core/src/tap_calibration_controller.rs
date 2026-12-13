use std::sync::Arc;

use hikari_settings::{SettingValue, Settings, SettingsStorage};

use crate::display_audio::DisplayAudio;
use crate::karaoke_tap::{
    CALIBRATION_BEATS, CALIBRATION_INTERVAL_MS, CALIBRATION_PRACTICE, LatencyCalibration,
    calibrate_latency,
};

pub const CALIBRATION_BEEP_RATE: i32 = 48_000;
pub const CALIBRATION_FIRST_BEEP_MS: i32 = 1000;
pub const SETTING_TAP_LATENCY: &str = "audio.tapLatency";

pub fn calibration_beats_ms() -> Vec<f64> {
    (0..CALIBRATION_BEATS)
        .map(|i| f64::from(CALIBRATION_FIRST_BEEP_MS + i * CALIBRATION_INTERVAL_MS))
        .collect()
}

pub fn calibration_beeps() -> Arc<DisplayAudio> {
    let beats = calibration_beats_ms();
    let last_ms = beats
        .last()
        .copied()
        .unwrap_or(f64::from(CALIBRATION_FIRST_BEEP_MS));
    let frames = ((last_ms + 1000.0) * f64::from(CALIBRATION_BEEP_RATE) / 1000.0) as i64;
    let frame_count = usize::try_from(frames).unwrap_or(0);
    let mut samples = vec![0i16; frame_count];
    let beep = (CALIBRATION_BEEP_RATE * 40 / 1000) as usize;
    let fade = (CALIBRATION_BEEP_RATE * 5 / 1000).max(1) as f64;
    for &at in &beats {
        let start = (at * f64::from(CALIBRATION_BEEP_RATE) / 1000.0) as usize;
        for i in 0..beep {
            if let Some(slot) = samples.get_mut(start + i) {
                let gain = 1.0_f64.min(i as f64 / fade).min((beep - i) as f64 / fade);
                let phase = 2.0 * std::f64::consts::PI * 1000.0 * i as f64
                    / f64::from(CALIBRATION_BEEP_RATE);
                *slot = (12_000.0 * gain * phase.sin()) as i16;
            }
        }
    }
    let audio = DisplayAudio::new(CALIBRATION_BEEP_RATE, frames, None);
    audio.append_frames(&samples, frames, 1);
    audio.finish();
    Arc::new(audio)
}

#[derive(Debug, Clone, Default)]
pub struct TapCalibrationController {
    calibrating: bool,
    beat: i32,
    presses_ms: Vec<f64>,
    calibration: LatencyCalibration,
    saved_latency_ms: i32,
    draft_latency_ms: i32,
}

impl TapCalibrationController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(&mut self, saved_latency_ms: i32) {
        self.calibrating = true;
        self.beat = 0;
        self.presses_ms.clear();
        self.calibration = LatencyCalibration::default();
        self.saved_latency_ms = saved_latency_ms;
        self.draft_latency_ms = saved_latency_ms;
    }

    pub fn tick(&mut self, position_ms: f64, playing: bool) -> bool {
        if !self.calibrating {
            return false;
        }
        let beats = calibration_beats_ms();
        let heard = beats.iter().filter(|&&b| b <= position_ms).count() as i32;
        let last_beat = beats.last().copied().unwrap_or(0.0);
        let over = !playing || position_ms > last_beat + 900.0;
        let changed = heard != self.beat || over;
        self.beat = heard;
        if over {
            self.calibrating = false;
        }
        changed
    }

    pub fn press(&mut self, position_ms: f64) -> bool {
        if !self.calibrating {
            return false;
        }
        self.presses_ms.push(position_ms);
        self.calibration = calibrate_latency(
            &calibration_beats_ms(),
            &self.presses_ms,
            CALIBRATION_PRACTICE,
        );
        if self.calibration.enough {
            self.draft_latency_ms = self.calibration.latency_ms;
        }
        true
    }

    pub fn stop(&mut self) {
        self.calibrating = false;
    }

    pub fn set_manual_latency(&mut self, ms: i32) -> bool {
        if self.calibrating {
            return false;
        }
        self.draft_latency_ms = ms;
        true
    }

    pub fn apply<S: SettingsStorage>(&mut self, settings: &mut Settings<S>) -> i32 {
        self.calibrating = false;
        self.saved_latency_ms = self.draft_latency_ms;
        let _ = settings.set(
            SETTING_TAP_LATENCY,
            SettingValue::Int(i64::from(self.saved_latency_ms)),
        );
        self.saved_latency_ms
    }

    pub fn cancel(&mut self) -> i32 {
        self.calibrating = false;
        self.draft_latency_ms = self.saved_latency_ms;
        self.saved_latency_ms
    }

    pub fn calibrating(&self) -> bool {
        self.calibrating
    }

    pub fn beat(&self) -> i32 {
        self.beat
    }

    pub fn latency_ms(&self) -> i32 {
        self.draft_latency_ms
    }

    pub fn saved_latency_ms(&self) -> i32 {
        self.saved_latency_ms
    }

    pub fn calibration(&self) -> LatencyCalibration {
        self.calibration
    }

    pub fn delays_ms(&self) -> Vec<f64> {
        let beats = calibration_beats_ms();
        let half_interval = f64::from(CALIBRATION_INTERVAL_MS) / 2.0;
        let mut out = Vec::new();
        for &press in &self.presses_ms {
            let mut nearest = 0usize;
            for i in 1..beats.len() {
                if (press - beats[i]).abs() < (press - beats[nearest]).abs() {
                    nearest = i;
                }
            }
            let delay = press - beats[nearest];
            if (nearest as i32) >= CALIBRATION_PRACTICE && delay.abs() <= half_interval {
                out.push(delay);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use hikari_settings::MemoryStorage;

    use super::*;

    #[test]
    fn tap_calibration_computes_latency_and_persists_on_apply() {
        let mut settings = Settings::new(MemoryStorage::default());
        let mut ctrl = TapCalibrationController::new();
        let beats = calibration_beats_ms();
        assert_eq!(beats.len(), CALIBRATION_BEATS as usize);
        assert!(calibration_beeps().sample_count() > 0);

        ctrl.start(settings.integer(SETTING_TAP_LATENCY) as i32);
        for (idx, &beat_ms) in beats.iter().enumerate() {
            ctrl.tick(beat_ms, true);
            let offset = if (idx as i32) < CALIBRATION_PRACTICE {
                250.0
            } else {
                45.0
            };
            ctrl.press(beat_ms + offset);
        }
        assert!(ctrl.calibration().enough);
        assert_eq!(
            ctrl.delays_ms().len(),
            (CALIBRATION_BEATS - CALIBRATION_PRACTICE) as usize
        );
        assert_eq!(ctrl.latency_ms(), 45);

        assert_eq!(ctrl.cancel(), 0);
        assert_eq!(settings.integer(SETTING_TAP_LATENCY), 0);

        ctrl.set_manual_latency(62);
        assert_eq!(ctrl.apply(&mut settings), 62);
        assert_eq!(settings.integer(SETTING_TAP_LATENCY), 62);
    }
}
