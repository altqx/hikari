use crate::shift_times::{ShiftTimesSettings, apply_shift_profile, shift_profile_name};
use hikari_settings::{
    Defaults, NamedPreset, SettingValue, Settings, SettingsStorage, Tier, TieredPresets,
    find_setting, ids, presets_of_rows, rows_of,
};

const RULE_BITS: i32 = 15;
const ALL_OPTION_BITS: i64 = 127;

const OPTION_BITS: [(&str, i64); 7] = [
    ("forward", 1),
    ("fromStartTime", 2),
    ("moveToVideoTime", 4),
    ("moveToAudioTime", 8),
    ("byFrames", 16),
    ("tagTimes", 32),
    ("centerTimes", 64),
];

/// L0 persistence adapter for Shift Times & Timing Postprocessor settings and presets.
pub struct ShiftTimesSettingsStore<S: SettingsStorage> {
    store: Settings<S>,
    settings: ShiftTimesSettings,
    pp_which_lines: i32,
    pp_styles: String,
    shift_presets: TieredPresets,
    postprocessor_presets: TieredPresets,
    shift_preset: String,
    shift_preset_tier: Tier,
    postprocessor_preset: String,
    postprocessor_preset_tier: Tier,
    timing_preset: String,
}

impl<S: SettingsStorage> ShiftTimesSettingsStore<S> {
    pub fn new(storage: S) -> Self {
        let mut controller = Self {
            store: Settings::with_defaults(storage, Defaults::default()),
            settings: ShiftTimesSettings::default(),
            pp_which_lines: 0,
            pp_styles: String::new(),
            shift_presets: TieredPresets::default(),
            postprocessor_presets: TieredPresets::default(),
            shift_preset: String::new(),
            shift_preset_tier: Tier::Mine,
            postprocessor_preset: String::new(),
            postprocessor_preset_tier: Tier::Mine,
            timing_preset: String::new(),
        };
        controller.load();
        controller
    }

    pub fn storage(&self) -> &S {
        self.store.storage()
    }

    pub fn storage_mut(&mut self) -> &mut S {
        self.store.storage_mut()
    }

    pub fn store(&self) -> &Settings<S> {
        &self.store
    }

    pub fn settings(&self) -> &ShiftTimesSettings {
        &self.settings
    }

    pub fn pp_which_lines(&self) -> i32 {
        self.pp_which_lines
    }

    pub fn pp_styles(&self) -> &str {
        &self.pp_styles
    }

    pub fn shift_preset(&self) -> &str {
        &self.shift_preset
    }

    pub fn postprocessor_preset(&self) -> &str {
        &self.postprocessor_preset
    }

    pub fn timing_preset(&self) -> &str {
        &self.timing_preset
    }

    pub fn shift_preset_names(&self) -> Vec<String> {
        self.shift_presets
            .rows()
            .into_iter()
            .filter(|r| !r.hidden)
            .map(|r| r.name)
            .collect()
    }

    pub fn postprocessor_preset_names(&self) -> Vec<String> {
        self.postprocessor_presets
            .rows()
            .into_iter()
            .filter(|r| !r.hidden)
            .map(|r| r.name)
            .collect()
    }

    fn contains(&self, id: &str) -> bool {
        find_setting(id).is_some_and(|def| self.store.storage().read(def).is_some())
    }

    fn load(&mut self) {
        self.settings.time_ms = self.store.integer(ids::SHIFT_TIMES_TIME) as i32;
        self.settings.frames = self.store.integer(ids::SHIFT_TIMES_DISPLAY_FRAMES) as i32;
        self.settings.which_lines = self.store.integer(ids::SHIFT_TIMES_WHICH_LINES) as i32;
        self.settings.which_times = self.store.integer(ids::SHIFT_TIMES_WHICH_TIMES) as i32;
        self.settings.correct_end_times =
            self.store.integer(ids::SHIFT_TIMES_CORRECT_END_TIMES) as i32;
        self.settings.styles = self.store.text(ids::SHIFT_TIMES_STYLES).into_bytes();
        self.settings.postprocessor =
            (self.store.integer(ids::POSTPROCESSOR_ON) as i32) & RULE_BITS;
        self.settings.lead_in = self.store.integer(ids::POSTPROCESSOR_LEAD_IN) as i32;
        self.settings.lead_out = self.store.integer(ids::POSTPROCESSOR_LEAD_OUT) as i32;
        self.settings.threshold_start =
            self.store.integer(ids::POSTPROCESSOR_THRESHOLD_START) as i32;
        self.settings.threshold_end = self.store.integer(ids::POSTPROCESSOR_THRESHOLD_END) as i32;
        self.settings.max_overlap = self.store.integer(ids::POSTPROCESSOR_MAX_OVERLAP) as i32;
        self.settings.keyframe_before_start =
            self.store.integer(ids::POSTPROCESSOR_KEYFRAME_BEFORE_START) as i32;
        self.settings.keyframe_after_start =
            self.store.integer(ids::POSTPROCESSOR_KEYFRAME_AFTER_START) as i32;
        self.settings.keyframe_before_end =
            self.store.integer(ids::POSTPROCESSOR_KEYFRAME_BEFORE_END) as i32;
        self.settings.keyframe_after_end =
            self.store.integer(ids::POSTPROCESSOR_KEYFRAME_AFTER_END) as i32;

        if self.contains(ids::POSTPROCESSOR_WHICH_LINES) {
            self.pp_which_lines = self.store.integer(ids::POSTPROCESSOR_WHICH_LINES) as i32;
            self.pp_styles = self.store.text(ids::POSTPROCESSOR_STYLES);
        } else {
            self.pp_which_lines = self.settings.which_lines;
            self.pp_styles = String::from_utf8_lossy(&self.settings.styles).into_owned();
        }

        let options = self.store.integer(ids::SHIFT_TIMES_OPTIONS);
        self.settings.forward = (options & 1) != 0;
        self.settings.from_start_time = (options & 2) != 0;
        self.settings.move_to_video_time = (options & 4) != 0;
        self.settings.move_to_audio_time = (options & 8) != 0;
        self.settings.by_frames = (options & 16) != 0;
        self.settings.tag_times = (options & 32) != 0;
        self.settings.center_times = (options & 64) != 0;

        let legacy_profiles = self.store.list(ids::SHIFT_TIMES_PROFILES);
        if !self.contains(ids::SHIFT_TIMES_PRESETS) && !legacy_profiles.is_empty() {
            for profile in &legacy_profiles {
                let values = apply_shift_profile(profile, ShiftTimesSettings::default());
                let name = shift_profile_name(profile).to_owned();
                let preset = shift_preset_of(&name, &values);
                self.shift_presets.of_mut(Tier::Mine).push(preset);
            }
            self.save_presets();
            self.store.reset(ids::SHIFT_TIMES_PROFILES);
        } else {
            *self.shift_presets.of_mut(Tier::Mine) =
                presets_of_rows(&self.store.list(ids::SHIFT_TIMES_PRESETS));
        }
        *self.postprocessor_presets.of_mut(Tier::Mine) =
            presets_of_rows(&self.store.list(ids::POSTPROCESSOR_PRESETS));
        self.shift_preset = self.store.text(ids::SHIFT_TIMES_PRESET);
        self.postprocessor_preset = self.store.text(ids::POSTPROCESSOR_PRESET);
        self.timing_preset = self.store.text(ids::POSTPROCESSOR_TIMING_PRESET);
        self.shift_preset_tier = self
            .shift_presets
            .find(&self.shift_preset, None)
            .unwrap_or(Tier::Mine);
        self.postprocessor_preset_tier = self
            .postprocessor_presets
            .find(&self.postprocessor_preset, None)
            .unwrap_or(Tier::Mine);
    }

    pub fn update_settings(
        &mut self,
        mutate: impl FnOnce(&mut ShiftTimesSettings, &mut i32, &mut String),
    ) {
        let before_shift = shift_preset_of("", &self.settings);
        let before_pp =
            postprocessor_preset_of("", &self.settings, self.pp_which_lines, &self.pp_styles);

        mutate(
            &mut self.settings,
            &mut self.pp_which_lines,
            &mut self.pp_styles,
        );
        self.settings.postprocessor &= RULE_BITS;

        let after_shift = shift_preset_of("", &self.settings);
        let after_pp =
            postprocessor_preset_of("", &self.settings, self.pp_which_lines, &self.pp_styles);

        let mut presets_changed = false;
        if !self.shift_preset.is_empty() && before_shift.values != after_shift.values {
            self.shift_preset.clear();
            presets_changed = true;
        }
        if !self.postprocessor_preset.is_empty() && before_pp.values != after_pp.values {
            self.postprocessor_preset.clear();
            presets_changed = true;
        }
        self.save_settings();
        if presets_changed {
            self.save_presets();
        }
    }

    pub fn save_preset(&mut self, tool: &str, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        match tool {
            "shift" => {
                let preset = shift_preset_of(trimmed, &self.settings);
                self.shift_presets.save(Tier::Mine, preset);
                self.shift_preset = trimmed.to_owned();
                self.shift_preset_tier = Tier::Mine;
            }
            "postprocessor" => {
                let preset = postprocessor_preset_of(
                    trimmed,
                    &self.settings,
                    self.pp_which_lines,
                    &self.pp_styles,
                );
                self.postprocessor_presets.save(Tier::Mine, preset);
                self.postprocessor_preset = trimmed.to_owned();
                self.postprocessor_preset_tier = Tier::Mine;
            }
            _ => return false,
        }
        self.save_presets();
        true
    }

    pub fn apply_preset(&mut self, tool: &str, name: &str) -> bool {
        let Some((tier, preset)) = (match tool {
            "shift" => self.shift_presets.find(name, None).and_then(|t| {
                self.shift_presets
                    .preset(name, Some(t))
                    .cloned()
                    .map(|p| (t, p))
            }),
            "postprocessor" => self.postprocessor_presets.find(name, None).and_then(|t| {
                self.postprocessor_presets
                    .preset(name, Some(t))
                    .cloned()
                    .map(|p| (t, p))
            }),
            _ => None,
        }) else {
            return false;
        };

        match tool {
            "shift" => {
                apply_shift_preset_fields(&preset, &mut self.settings);
                self.shift_preset = name.to_owned();
                self.shift_preset_tier = tier;
            }
            "postprocessor" => {
                apply_postprocessor_preset_fields(
                    &preset,
                    &mut self.settings,
                    &mut self.pp_which_lines,
                    &mut self.pp_styles,
                );
                self.settings.postprocessor &= RULE_BITS;
                self.postprocessor_preset = name.to_owned();
                self.postprocessor_preset_tier = tier;
            }
            _ => return false,
        }
        self.save_settings();
        self.save_presets();
        true
    }

    pub fn rename_preset(&mut self, tool: &str, from: &str, to: &str) -> bool {
        let trimmed = to.trim();
        if trimmed.is_empty() {
            return false;
        }
        match tool {
            "shift" => {
                let Some(at) = self.shift_presets.find(from, None) else {
                    return false;
                };
                if self.shift_presets.hidden(from, at)
                    || !self.shift_presets.rename(at, from, trimmed)
                {
                    return false;
                }
                if self.shift_preset == from && self.shift_preset_tier == at {
                    self.shift_preset = trimmed.to_owned();
                }
            }
            "postprocessor" => {
                let Some(at) = self.postprocessor_presets.find(from, None) else {
                    return false;
                };
                if self.postprocessor_presets.hidden(from, at) {
                    return false;
                }
                let timing = self.timing_preset == from
                    && self.postprocessor_presets.find(from, None) == Some(at);
                if !self.postprocessor_presets.rename(at, from, trimmed) {
                    return false;
                }
                if self.postprocessor_preset == from && self.postprocessor_preset_tier == at {
                    self.postprocessor_preset = trimmed.to_owned();
                }
                if timing {
                    self.timing_preset = trimmed.to_owned();
                }
            }
            _ => return false,
        }
        self.save_presets();
        true
    }

    pub fn delete_preset(&mut self, tool: &str, name: &str) -> bool {
        match tool {
            "shift" => {
                let Some(at) = self.shift_presets.find(name, None) else {
                    return false;
                };
                if self.shift_presets.hidden(name, at) || !self.shift_presets.remove(at, name) {
                    return false;
                }
                if self.shift_preset == name && self.shift_preset_tier == at {
                    self.shift_preset.clear();
                }
            }
            "postprocessor" => {
                let Some(at) = self.postprocessor_presets.find(name, None) else {
                    return false;
                };
                if self.postprocessor_presets.hidden(name, at)
                    || !self.postprocessor_presets.remove(at, name)
                {
                    return false;
                }
                if self.postprocessor_preset == name && self.postprocessor_preset_tier == at {
                    self.postprocessor_preset.clear();
                }
                if self.timing_preset == name
                    && self.postprocessor_presets.find(name, None).is_none()
                {
                    self.timing_preset.clear();
                }
            }
            _ => return false,
        }
        self.save_presets();
        true
    }

    pub fn set_timing_preset(&mut self, name: &str) {
        if name == self.timing_preset {
            return;
        }
        if !name.is_empty()
            && !self.postprocessor_presets.rows().is_empty()
            && self.postprocessor_presets.find(name, None).is_none()
        {
            return;
        }
        self.timing_preset = name.to_owned();
        self.save_presets();
    }

    fn save_settings(&mut self) {
        let s = &self.settings;
        let _ = self.store.set(ids::SHIFT_TIMES_TIME, i64::from(s.time_ms));
        let _ = self
            .store
            .set(ids::SHIFT_TIMES_DISPLAY_FRAMES, i64::from(s.frames));
        let _ = self
            .store
            .set(ids::SHIFT_TIMES_WHICH_LINES, i64::from(s.which_lines));
        let _ = self
            .store
            .set(ids::SHIFT_TIMES_WHICH_TIMES, i64::from(s.which_times));
        let _ = self.store.set(
            ids::SHIFT_TIMES_CORRECT_END_TIMES,
            i64::from(s.correct_end_times),
        );
        let _ = self.store.set(
            ids::SHIFT_TIMES_STYLES,
            String::from_utf8_lossy(&s.styles).into_owned(),
        );
        let _ = self.store.set(
            ids::POSTPROCESSOR_ON,
            i64::from(s.postprocessor & RULE_BITS),
        );
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_LEAD_IN, i64::from(s.lead_in));
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_LEAD_OUT, i64::from(s.lead_out));
        let _ = self.store.set(
            ids::POSTPROCESSOR_THRESHOLD_START,
            i64::from(s.threshold_start),
        );
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_THRESHOLD_END, i64::from(s.threshold_end));
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_MAX_OVERLAP, i64::from(s.max_overlap));
        let _ = self.store.set(
            ids::POSTPROCESSOR_KEYFRAME_BEFORE_START,
            i64::from(s.keyframe_before_start),
        );
        let _ = self.store.set(
            ids::POSTPROCESSOR_KEYFRAME_AFTER_START,
            i64::from(s.keyframe_after_start),
        );
        let _ = self.store.set(
            ids::POSTPROCESSOR_KEYFRAME_BEFORE_END,
            i64::from(s.keyframe_before_end),
        );
        let _ = self.store.set(
            ids::POSTPROCESSOR_KEYFRAME_AFTER_END,
            i64::from(s.keyframe_after_end),
        );
        let _ = self.store.set(
            ids::POSTPROCESSOR_WHICH_LINES,
            i64::from(self.pp_which_lines),
        );
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_STYLES, self.pp_styles.clone());

        let mut options = self.store.integer(ids::SHIFT_TIMES_OPTIONS) & !ALL_OPTION_BITS;
        let flags = [
            s.forward,
            s.from_start_time,
            s.move_to_video_time,
            s.move_to_audio_time,
            s.by_frames,
            s.tag_times,
            s.center_times,
        ];
        for ((_, bit), on) in OPTION_BITS.iter().zip(flags) {
            if on {
                options |= *bit;
            }
        }
        let _ = self.store.set(ids::SHIFT_TIMES_OPTIONS, options);
    }

    fn save_presets(&mut self) {
        let _ = self.store.set(
            ids::SHIFT_TIMES_PRESETS,
            rows_of(self.shift_presets.of(Tier::Mine)),
        );
        let _ = self.store.set(
            ids::POSTPROCESSOR_PRESETS,
            rows_of(self.postprocessor_presets.of(Tier::Mine)),
        );
        let _ = self
            .store
            .set(ids::SHIFT_TIMES_PRESET, self.shift_preset.clone());
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_PRESET, self.postprocessor_preset.clone());
        let _ = self
            .store
            .set(ids::POSTPROCESSOR_TIMING_PRESET, self.timing_preset.clone());
    }
}

fn shift_preset_of(name: &str, s: &ShiftTimesSettings) -> NamedPreset {
    NamedPreset::from_fields(
        name,
        &[
            ("forward", SettingValue::Bool(s.forward)),
            ("byFrames", SettingValue::Bool(s.by_frames)),
            ("timeMs", SettingValue::Int(i64::from(s.time_ms))),
            ("frames", SettingValue::Int(i64::from(s.frames))),
            ("fromStartTime", SettingValue::Bool(s.from_start_time)),
            ("moveToVideoTime", SettingValue::Bool(s.move_to_video_time)),
            ("moveToAudioTime", SettingValue::Bool(s.move_to_audio_time)),
            ("tagTimes", SettingValue::Bool(s.tag_times)),
            ("centerTimes", SettingValue::Bool(s.center_times)),
            ("whichLines", SettingValue::Int(i64::from(s.which_lines))),
            ("whichTimes", SettingValue::Int(i64::from(s.which_times))),
            (
                "correctEndTimes",
                SettingValue::Int(i64::from(s.correct_end_times)),
            ),
            (
                "styles",
                SettingValue::Text(String::from_utf8_lossy(&s.styles).into_owned()),
            ),
        ],
    )
}

fn postprocessor_preset_of(
    name: &str,
    s: &ShiftTimesSettings,
    pp_which_lines: i32,
    pp_styles: &str,
) -> NamedPreset {
    NamedPreset::from_fields(
        name,
        &[
            (
                "postprocessor",
                SettingValue::Int(i64::from(s.postprocessor & RULE_BITS)),
            ),
            ("leadIn", SettingValue::Int(i64::from(s.lead_in))),
            ("leadOut", SettingValue::Int(i64::from(s.lead_out))),
            (
                "thresholdStart",
                SettingValue::Int(i64::from(s.threshold_start)),
            ),
            (
                "thresholdEnd",
                SettingValue::Int(i64::from(s.threshold_end)),
            ),
            ("maxOverlap", SettingValue::Int(i64::from(s.max_overlap))),
            (
                "keyframeBeforeStart",
                SettingValue::Int(i64::from(s.keyframe_before_start)),
            ),
            (
                "keyframeAfterStart",
                SettingValue::Int(i64::from(s.keyframe_after_start)),
            ),
            (
                "keyframeBeforeEnd",
                SettingValue::Int(i64::from(s.keyframe_before_end)),
            ),
            (
                "keyframeAfterEnd",
                SettingValue::Int(i64::from(s.keyframe_after_end)),
            ),
            ("ppWhichLines", SettingValue::Int(i64::from(pp_which_lines))),
            ("ppStyles", SettingValue::Text(pp_styles.to_owned())),
        ],
    )
}

fn apply_shift_preset_fields(preset: &NamedPreset, s: &mut ShiftTimesSettings) {
    if let Some(v) = preset.field_bool("forward") {
        s.forward = v;
    }
    if let Some(v) = preset.field_bool("byFrames") {
        s.by_frames = v;
    }
    if let Some(v) = preset.field_i64("timeMs") {
        s.time_ms = v as i32;
    }
    if let Some(v) = preset.field_i64("frames") {
        s.frames = v as i32;
    }
    if let Some(v) = preset.field_bool("fromStartTime") {
        s.from_start_time = v;
    }
    if let Some(v) = preset.field_bool("moveToVideoTime") {
        s.move_to_video_time = v;
    }
    if let Some(v) = preset.field_bool("moveToAudioTime") {
        s.move_to_audio_time = v;
    }
    if let Some(v) = preset.field_bool("tagTimes") {
        s.tag_times = v;
    }
    if let Some(v) = preset.field_bool("centerTimes") {
        s.center_times = v;
    }
    if let Some(v) = preset.field_i64("whichLines") {
        s.which_lines = v as i32;
    }
    if let Some(v) = preset.field_i64("whichTimes") {
        s.which_times = v as i32;
    }
    if let Some(v) = preset.field_i64("correctEndTimes") {
        s.correct_end_times = v as i32;
    }
    if let Some(v) = preset.field_str("styles") {
        s.styles = v.as_bytes().to_vec();
    }
}

fn apply_postprocessor_preset_fields(
    preset: &NamedPreset,
    s: &mut ShiftTimesSettings,
    pp_which_lines: &mut i32,
    pp_styles: &mut String,
) {
    if let Some(v) = preset.field_i64("postprocessor") {
        s.postprocessor = (v as i32) & RULE_BITS;
    }
    if let Some(v) = preset.field_i64("leadIn") {
        s.lead_in = v as i32;
    }
    if let Some(v) = preset.field_i64("leadOut") {
        s.lead_out = v as i32;
    }
    if let Some(v) = preset.field_i64("thresholdStart") {
        s.threshold_start = v as i32;
    }
    if let Some(v) = preset.field_i64("thresholdEnd") {
        s.threshold_end = v as i32;
    }
    if let Some(v) = preset.field_i64("maxOverlap") {
        s.max_overlap = v as i32;
    }
    if let Some(v) = preset.field_i64("keyframeBeforeStart") {
        s.keyframe_before_start = v as i32;
    }
    if let Some(v) = preset.field_i64("keyframeAfterStart") {
        s.keyframe_after_start = v as i32;
    }
    if let Some(v) = preset.field_i64("keyframeBeforeEnd") {
        s.keyframe_before_end = v as i32;
    }
    if let Some(v) = preset.field_i64("keyframeAfterEnd") {
        s.keyframe_after_end = v as i32;
    }
    if let Some(v) = preset.field_i64("ppWhichLines") {
        *pp_which_lines = v as i32;
    }
    if let Some(v) = preset.field_str("ppStyles") {
        *pp_styles = v.to_owned();
    }
}
