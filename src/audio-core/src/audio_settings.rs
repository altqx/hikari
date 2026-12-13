use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};

use crate::karaoke_split::KaraokeSplitRules;
use crate::scene::AudioDisplayOptions;
use crate::spectrum::SpectrumCurve;
use crate::timing::AudioTimingOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimingKeysEverywhere {
    Never,
    #[default]
    InTimingLayout,
    Always,
}

impl TimingKeysEverywhere {
    pub const fn from_setting(value: i64) -> Self {
        match value {
            0 => Self::Never,
            2 => Self::Always,
            _ => Self::InTimingLayout,
        }
    }

    pub const fn allows_other_panels(self, timing_layout_active: bool) -> bool {
        match self {
            Self::Never => false,
            Self::InTimingLayout => timing_layout_active,
            Self::Always => true,
        }
    }
}

pub const fn spectrum_curve_from_setting(value: i64) -> SpectrumCurve {
    match value {
        1 => SpectrumCurve::Speech,
        2 => SpectrumCurve::Logarithmic,
        _ => SpectrumCurve::Linear,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioLiveSettings {
    pub auto_commit: bool,
    pub auto_focus: bool,
    pub auto_scroll: bool,
    pub default_duration_ms: i32,
    pub dont_play_when_line_changes: bool,
    pub draw_keyframes: bool,
    pub draw_second_boundaries: bool,
    pub draw_selection_background: bool,
    pub draw_time_cursor: bool,
    pub draw_video_position: bool,
    pub grab_times_on_select: bool,
    pub horizontal_zoom: i32,
    pub inactive_lines_display_mode: i32,
    pub karaoke: bool,
    pub karaoke_double_consonant_apart: bool,
    pub karaoke_kf_threshold_cs: i32,
    pub karaoke_move_on_click: bool,
    pub karaoke_split_mode: bool,
    pub karaoke_thai_clusters: bool,
    pub lead_in_ms: i32,
    pub lead_out_ms: i32,
    pub line_boundaries_thickness: i32,
    pub lock_scroll_on_cursor: bool,
    pub mark_play_time_ms: i32,
    pub merge_every_n_with_syllable: bool,
    pub next_line_on_commit: bool,
    pub snap_to_keyframes: bool,
    pub snap_to_other_lines: bool,
    pub spectrum_curve: SpectrumCurve,
    pub spectrum_on: bool,
    pub speed_percent: i32,
    pub start_drag_sensitivity: i32,
    pub timing_keys_everywhere: TimingKeysEverywhere,
    pub vertical_zoom: i32,
    pub wheel_default_to_zoom: bool,
}

impl Default for AudioLiveSettings {
    fn default() -> Self {
        Self {
            auto_commit: true,
            auto_focus: true,
            auto_scroll: true,
            default_duration_ms: 5000,
            dont_play_when_line_changes: false,
            draw_keyframes: true,
            draw_second_boundaries: true,
            draw_selection_background: true,
            draw_time_cursor: true,
            draw_video_position: true,
            grab_times_on_select: true,
            horizontal_zoom: 50,
            inactive_lines_display_mode: 1,
            karaoke: false,
            karaoke_double_consonant_apart: false,
            karaoke_kf_threshold_cs: 100,
            karaoke_move_on_click: false,
            karaoke_split_mode: true,
            karaoke_thai_clusters: true,
            lead_in_ms: 200,
            lead_out_ms: 300,
            line_boundaries_thickness: 2,
            lock_scroll_on_cursor: true,
            mark_play_time_ms: 1000,
            merge_every_n_with_syllable: false,
            next_line_on_commit: true,
            snap_to_keyframes: false,
            snap_to_other_lines: false,
            spectrum_curve: SpectrumCurve::Linear,
            spectrum_on: false,
            speed_percent: 100,
            start_drag_sensitivity: 6,
            timing_keys_everywhere: TimingKeysEverywhere::InTimingLayout,
            vertical_zoom: 50,
            wheel_default_to_zoom: false,
        }
    }
}

impl AudioLiveSettings {
    pub fn from_hub(hub: &Hub, window: WindowId) -> Self {
        Self::from_lookup(|id| hub.boolean(id, window), |id| hub.integer(id, window))
    }

    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self::from_lookup(|id| settings.boolean(id), |id| settings.integer(id))
    }

    fn from_lookup(get_bool: impl Fn(&str) -> bool, get_int: impl Fn(&str) -> i64) -> Self {
        Self {
            auto_commit: get_bool(ids::AUDIO_AUTO_COMMIT),
            auto_focus: get_bool(ids::AUDIO_AUTO_FOCUS),
            auto_scroll: get_bool(ids::AUDIO_AUTO_SCROLL),
            default_duration_ms: get_int(ids::AUDIO_DEFAULT_DURATION).clamp(100, 60_000) as i32,
            dont_play_when_line_changes: get_bool(ids::AUDIO_DONT_PLAY_WHEN_LINE_CHANGES),
            draw_keyframes: get_bool(ids::AUDIO_DRAW_KEYFRAMES),
            draw_second_boundaries: get_bool(ids::AUDIO_DRAW_SECONDARY_LINES),
            draw_selection_background: get_bool(ids::AUDIO_DRAW_SELECTION_BACKGROUND),
            draw_time_cursor: get_bool(ids::AUDIO_DRAW_TIME_CURSOR),
            draw_video_position: get_bool(ids::AUDIO_DRAW_VIDEO_POSITION),
            grab_times_on_select: get_bool(ids::AUDIO_GRAB_TIMES_ON_SELECT),
            horizontal_zoom: get_int(ids::AUDIO_HORIZONTAL_ZOOM).clamp(0, 100) as i32,
            inactive_lines_display_mode: get_int(ids::AUDIO_INACTIVE_LINES_DISPLAY_MODE).clamp(0, 2)
                as i32,
            karaoke: get_bool(ids::AUDIO_KARAOKE),
            karaoke_double_consonant_apart: get_bool(ids::AUDIO_KARAOKE_DOUBLE_CONSONANT_APART),
            karaoke_kf_threshold_cs: get_int(ids::AUDIO_KARAOKE_KF_THRESHOLD).clamp(10, 10_000)
                as i32,
            karaoke_move_on_click: get_bool(ids::AUDIO_KARAOKE_MOVE_ON_CLICK),
            karaoke_split_mode: get_bool(ids::AUDIO_KARAOKE_SPLIT_MODE),
            karaoke_thai_clusters: get_bool(ids::AUDIO_KARAOKE_THAI_CLUSTERS),
            lead_in_ms: get_int(ids::AUDIO_LEAD_IN_VALUE).clamp(0, 10_000) as i32,
            lead_out_ms: get_int(ids::AUDIO_LEAD_OUT_VALUE).clamp(0, 10_000) as i32,
            line_boundaries_thickness: get_int(ids::AUDIO_LINE_BOUNDARIES_THICKNESS).clamp(1, 5)
                as i32,
            lock_scroll_on_cursor: get_bool(ids::AUDIO_LOCK_SCROLL_ON_CURSOR),
            mark_play_time_ms: get_int(ids::AUDIO_MARK_PLAY_TIME).clamp(400, 5_000) as i32,
            merge_every_n_with_syllable: get_bool(ids::AUDIO_MERGE_EVERY_NWITH_SYLLABLE),
            next_line_on_commit: get_bool(ids::AUDIO_NEXT_LINE_ON_COMMIT),
            snap_to_keyframes: get_bool(ids::AUDIO_SNAP_TO_KEYFRAMES),
            snap_to_other_lines: get_bool(ids::AUDIO_SNAP_TO_OTHER_LINES),
            spectrum_curve: spectrum_curve_from_setting(get_int(ids::AUDIO_SPECTRUM_CURVE)),
            spectrum_on: get_bool(ids::AUDIO_SPECTRUM_ON),
            speed_percent: get_int(ids::AUDIO_SPEED_PERCENT).clamp(25, 200) as i32,
            start_drag_sensitivity: get_int(ids::AUDIO_START_DRAG_SENSITIVITY).clamp(1, 100) as i32,
            timing_keys_everywhere: TimingKeysEverywhere::from_setting(get_int(
                ids::AUDIO_TIMING_KEYS_EVERYWHERE,
            )),
            vertical_zoom: get_int(ids::AUDIO_VERTICAL_ZOOM).clamp(0, 100) as i32,
            wheel_default_to_zoom: get_bool(ids::AUDIO_WHEEL_DEFAULT_TO_ZOOM),
        }
    }

    pub const fn karaoke_kf_threshold_ms(&self) -> i32 {
        self.karaoke_kf_threshold_cs.saturating_mul(10)
    }

    pub fn playback_rate(&self) -> f64 {
        f64::from(self.speed_percent) / 100.0
    }

    pub fn apply_to_display_options(&self, options: &mut AudioDisplayOptions) {
        options.line_boundary_width = self.line_boundaries_thickness;
        options.inactive_lines = self.inactive_lines_display_mode;
        options.draw_video_position = self.draw_video_position;
        options.draw_selection_background = self.draw_selection_background;
        options.draw_second_boundaries = self.draw_second_boundaries;
        options.draw_keyframes = self.draw_keyframes;
        options.draw_time_cursor = self.draw_time_cursor;
        options.auto_scroll = self.auto_scroll;
        options.grab_times_on_select = self.grab_times_on_select;
        options.horizontal_zoom = self.horizontal_zoom;
        options.vertical_zoom = self.vertical_zoom;
    }

    pub fn apply_to_timing_options(&self, options: &mut AudioTimingOptions) {
        options.auto_commit = self.auto_commit;
        options.snap_to_keyframes = self.snap_to_keyframes;
        options.snap_to_other_lines = self.snap_to_other_lines;
        options.start_drag_sensitivity = self.start_drag_sensitivity;
        options.lead_in = self.lead_in_ms;
        options.lead_out = self.lead_out_ms;
        options.dont_play_when_line_changes = self.dont_play_when_line_changes;
    }

    pub fn karaoke_split_rules(&self) -> KaraokeSplitRules<'static> {
        KaraokeSplitRules {
            every_n: self.merge_every_n_with_syllable,
            double_consonant_apart: self.karaoke_double_consonant_apart,
            thai_clusters: self.karaoke_thai_clusters,
            hyphenation: None,
        }
    }
}

pub fn touches_audio_setting(changed_ids: &[&'static str], full_reload: bool) -> bool {
    full_reload || changed_ids.iter().any(|id| id.starts_with("audio."))
}

#[cfg(test)]
mod tests {
    use hikari_settings::{Defaults, Hub, MemoryStorage, SettingValue, Settings, WindowId, ids};

    use super::*;

    #[test]
    fn audio_live_settings_reads_defaults_clamps_out_of_range_and_applies_to_options() {
        let mut hub = Hub::new(Defaults::default());
        let win = WindowId(0);
        let initial = AudioLiveSettings::from_hub(&hub, win);
        assert_eq!(initial, AudioLiveSettings::default());

        hub.set(ids::AUDIO_AUTO_FOCUS, SettingValue::Bool(false))
            .unwrap();
        hub.set(ids::AUDIO_DEFAULT_DURATION, SettingValue::Int(12_500))
            .unwrap();
        hub.set(
            ids::AUDIO_DONT_PLAY_WHEN_LINE_CHANGES,
            SettingValue::Bool(true),
        )
        .unwrap();
        hub.set(ids::AUDIO_DRAW_KEYFRAMES, SettingValue::Bool(false))
            .unwrap();
        hub.set(ids::AUDIO_DRAW_SECONDARY_LINES, SettingValue::Bool(false))
            .unwrap();
        hub.set(
            ids::AUDIO_DRAW_SELECTION_BACKGROUND,
            SettingValue::Bool(false),
        )
        .unwrap();
        hub.set(ids::AUDIO_DRAW_TIME_CURSOR, SettingValue::Bool(false))
            .unwrap();
        hub.set(ids::AUDIO_DRAW_VIDEO_POSITION, SettingValue::Bool(false))
            .unwrap();
        hub.set(ids::AUDIO_INACTIVE_LINES_DISPLAY_MODE, SettingValue::Int(9))
            .unwrap();
        hub.set(ids::AUDIO_KARAOKE_KF_THRESHOLD, SettingValue::Int(250))
            .unwrap();
        hub.set(ids::AUDIO_KARAOKE_MOVE_ON_CLICK, SettingValue::Bool(true))
            .unwrap();
        hub.set(ids::AUDIO_LEAD_IN_VALUE, SettingValue::Int(450))
            .unwrap();
        hub.set(ids::AUDIO_LEAD_OUT_VALUE, SettingValue::Int(650))
            .unwrap();
        hub.set(ids::AUDIO_LINE_BOUNDARIES_THICKNESS, SettingValue::Int(99))
            .unwrap();
        hub.set(ids::AUDIO_LOCK_SCROLL_ON_CURSOR, SettingValue::Bool(false))
            .unwrap();
        hub.set(ids::AUDIO_MARK_PLAY_TIME, SettingValue::Int(200))
            .unwrap();
        hub.set(ids::AUDIO_SNAP_TO_KEYFRAMES, SettingValue::Bool(true))
            .unwrap();
        hub.set(ids::AUDIO_SNAP_TO_OTHER_LINES, SettingValue::Bool(true))
            .unwrap();
        hub.set(ids::AUDIO_SPECTRUM_CURVE, SettingValue::Int(2))
            .unwrap();
        hub.set(ids::AUDIO_TIMING_KEYS_EVERYWHERE, SettingValue::Int(2))
            .unwrap();
        hub.set(ids::AUDIO_SPEED_PERCENT, SettingValue::Int(150))
            .unwrap();
        hub.set(ids::AUDIO_WHEEL_DEFAULT_TO_ZOOM, SettingValue::Bool(true))
            .unwrap();

        let updated = AudioLiveSettings::from_hub(&hub, win);
        assert!(!updated.auto_focus);
        assert_eq!(updated.default_duration_ms, 12_500);
        assert!(updated.dont_play_when_line_changes);
        assert_eq!(updated.inactive_lines_display_mode, 2);
        assert_eq!(updated.karaoke_kf_threshold_ms(), 2500);
        assert!(updated.karaoke_move_on_click);
        assert_eq!(updated.line_boundaries_thickness, 5);
        assert!(!updated.lock_scroll_on_cursor);
        assert_eq!(updated.mark_play_time_ms, 400);
        assert_eq!(updated.spectrum_curve, SpectrumCurve::Logarithmic);
        assert_eq!(updated.timing_keys_everywhere, TimingKeysEverywhere::Always);
        assert_eq!(updated.playback_rate(), 1.5);
        assert!(updated.wheel_default_to_zoom);

        let mut display = AudioDisplayOptions {
            waveform: 0x1234_5678,
            ..AudioDisplayOptions::default()
        };
        updated.apply_to_display_options(&mut display);
        assert!(!display.draw_keyframes);
        assert!(!display.draw_second_boundaries);
        assert!(!display.draw_selection_background);
        assert!(!display.draw_time_cursor);
        assert!(!display.draw_video_position);
        assert_eq!(display.inactive_lines, 2);
        assert_eq!(display.line_boundary_width, 5);
        assert_eq!(display.waveform, 0x1234_5678);

        let mut timing = AudioTimingOptions::default();
        updated.apply_to_timing_options(&mut timing);
        assert!(timing.snap_to_keyframes);
        assert!(timing.snap_to_other_lines);
        assert_eq!(timing.lead_in, 450);
        assert_eq!(timing.lead_out, 650);
        assert!(timing.dont_play_when_line_changes);

        let mut raw = Settings::new(MemoryStorage::default());
        raw.set(ids::AUDIO_SPECTRUM_CURVE, SettingValue::Int(1))
            .unwrap();
        raw.set(ids::AUDIO_TIMING_KEYS_EVERYWHERE, SettingValue::Int(0))
            .unwrap();
        let from_raw = AudioLiveSettings::from_settings(&raw);
        assert_eq!(from_raw.spectrum_curve, SpectrumCurve::Speech);
        assert_eq!(from_raw.timing_keys_everywhere, TimingKeysEverywhere::Never);
        assert!(!from_raw.timing_keys_everywhere.allows_other_panels(true));
        assert!(
            TimingKeysEverywhere::InTimingLayout.allows_other_panels(true)
                && !TimingKeysEverywhere::InTimingLayout.allows_other_panels(false)
        );
        assert!(TimingKeysEverywhere::Always.allows_other_panels(false));
        assert!(touches_audio_setting(&[ids::AUDIO_AUTO_FOCUS], false));
        assert!(!touches_audio_setting(&[ids::VIDEO_VOLUME], false));
        assert!(touches_audio_setting(&[], true));
    }
}
