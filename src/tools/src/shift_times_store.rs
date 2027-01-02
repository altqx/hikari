use std::path::{Path, PathBuf};

use crate::shift_times::{ShiftTimesSettings, apply_shift_profile, shift_profile_name};
use hikari_settings::{
    ClashChoice, NamedPreset, PresetsFile, SettingValue, Settings, SettingsStorage, Tier,
    TieredName, TieredPresets, find_setting, ids, other_tier, presets_of_rows, rows_of,
};

/// The postprocessor's rule bits: lead-in 1, lead-out 2, close small gaps 4, snap to keyframes 8.
const RULE_BITS: i32 = 15;
/// Makes a run with no rule bits still a postprocessor run.
const POSTPROCESSOR_RUN_BIT: i32 = 16;
const ALL_OPTION_BITS: i64 = 127;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftTool {
    Shift,
    Postprocessor,
}

/// Where [`ShiftTimesState`] reads its remembered values.
pub trait ShiftSettingsSource {
    fn integer(&self, id: &str) -> i64;
    fn text(&self, id: &str) -> String;
    fn list(&self, id: &str) -> Vec<String>;
    /// Whether the user's settings hold a value, rather than the default.
    fn stored(&self, id: &str) -> bool;
}

impl<S: SettingsStorage> ShiftSettingsSource for Settings<S> {
    fn integer(&self, id: &str) -> i64 {
        Settings::integer(self, id)
    }

    fn text(&self, id: &str) -> String {
        Settings::text(self, id)
    }

    fn list(&self, id: &str) -> Vec<String> {
        Settings::list(self, id)
    }

    fn stored(&self, id: &str) -> bool {
        find_setting(id).is_some_and(|def| self.storage().read(def).is_some())
    }
}

fn postprocessor_filter_ids(source: &impl ShiftSettingsSource) -> (&'static str, &'static str) {
    if source.stored(ids::POSTPROCESSOR_WHICH_LINES) {
        (ids::POSTPROCESSOR_WHICH_LINES, ids::POSTPROCESSOR_STYLES)
    } else {
        (ids::SHIFT_TIMES_WHICH_LINES, ids::SHIFT_TIMES_STYLES)
    }
}

#[derive(Clone, Debug)]
struct ToolPresets {
    tiers: TieredPresets,
    current: String,
    current_tier: Tier,
}

impl ToolPresets {
    fn new(rows: &[String], current: String) -> Self {
        let mut tiers = TieredPresets::default();
        *tiers.of_mut(Tier::Mine) = presets_of_rows(rows);
        Self {
            tiers,
            current,
            current_tier: Tier::Mine,
        }
    }

    fn set_project(&mut self, rows: &[String]) {
        *self.tiers.of_mut(Tier::Project) = presets_of_rows(rows);
        self.current_tier = self.tiers.find(&self.current, None).unwrap_or(Tier::Mine);
    }

    fn is_current(&self, name: &str, tier: Tier) -> bool {
        self.current == name && self.current_tier == tier
    }
}

/// A preset [`ShiftTimesState::delete_preset`] took out, with what named it.
#[derive(Clone, Debug)]
pub struct DeletedPreset {
    tool: ShiftTool,
    tier: Tier,
    root: PathBuf,
    at: usize,
    preset: NamedPreset,
    current_values: Option<NamedPreset>,
    was_timing_preset: bool,
}

/// The values and presets one window's Shift times and Timing postprocessor panels share.
///
/// It holds no settings store: after a change, write [`Self::setting_updates`] and
/// [`Self::preset_updates`] to the user's settings and call [`Self::save_project`].
#[derive(Clone, Debug)]
pub struct ShiftTimesState {
    settings: ShiftTimesSettings,
    pp_which_lines: i32,
    pp_styles: String,
    shift: ToolPresets,
    postprocessor: ToolPresets,
    timing_preset: String,
    project: PresetsFile,
    converted_profiles: bool,
}

impl ShiftTimesState {
    pub fn load(source: &impl ShiftSettingsSource) -> Self {
        let int = |id: &str| source.integer(id) as i32;
        let options = source.integer(ids::SHIFT_TIMES_OPTIONS);
        let on = |bit: i64| options & bit != 0;
        let settings = ShiftTimesSettings {
            time_ms: int(ids::SHIFT_TIMES_TIME),
            frames: int(ids::SHIFT_TIMES_DISPLAY_FRAMES),
            which_lines: int(ids::SHIFT_TIMES_WHICH_LINES),
            which_times: int(ids::SHIFT_TIMES_WHICH_TIMES),
            correct_end_times: int(ids::SHIFT_TIMES_CORRECT_END_TIMES),
            styles: source.text(ids::SHIFT_TIMES_STYLES).into_bytes(),
            postprocessor: int(ids::POSTPROCESSOR_ON) & RULE_BITS,
            lead_in: int(ids::POSTPROCESSOR_LEAD_IN),
            lead_out: int(ids::POSTPROCESSOR_LEAD_OUT),
            threshold_start: int(ids::POSTPROCESSOR_THRESHOLD_START),
            threshold_end: int(ids::POSTPROCESSOR_THRESHOLD_END),
            max_overlap: int(ids::POSTPROCESSOR_MAX_OVERLAP),
            keyframe_before_start: int(ids::POSTPROCESSOR_KEYFRAME_BEFORE_START),
            keyframe_after_start: int(ids::POSTPROCESSOR_KEYFRAME_AFTER_START),
            keyframe_before_end: int(ids::POSTPROCESSOR_KEYFRAME_BEFORE_END),
            keyframe_after_end: int(ids::POSTPROCESSOR_KEYFRAME_AFTER_END),
            forward: on(1),
            from_start_time: on(2),
            move_to_video_time: on(4),
            move_to_audio_time: on(8),
            by_frames: on(16),
            tag_times: on(32),
            center_times: on(64),
            ..ShiftTimesSettings::default()
        };
        let (lines_id, styles_id) = postprocessor_filter_ids(source);

        let mut shift = ToolPresets::new(
            &source.list(ids::SHIFT_TIMES_PRESETS),
            source.text(ids::SHIFT_TIMES_PRESET),
        );
        let profiles = source.list(ids::SHIFT_TIMES_PROFILES);
        let converted_profiles = !source.stored(ids::SHIFT_TIMES_PRESETS) && !profiles.is_empty();
        if converted_profiles {
            *shift.tiers.of_mut(Tier::Mine) = profiles
                .iter()
                .map(|profile| {
                    let values = apply_shift_profile(profile, ShiftTimesSettings::default());
                    shift_preset_of(shift_profile_name(profile), &values)
                })
                .collect();
        }
        let postprocessor = ToolPresets::new(
            &source.list(ids::POSTPROCESSOR_PRESETS),
            source.text(ids::POSTPROCESSOR_PRESET),
        );
        Self {
            settings,
            pp_which_lines: int(lines_id),
            pp_styles: source.text(styles_id),
            shift,
            postprocessor,
            timing_preset: source.text(ids::POSTPROCESSOR_TIMING_PRESET),
            project: PresetsFile::empty(),
            converted_profiles,
        }
    }

    /// Whether loading turned legacy `shiftTimes.profiles` into presets: write
    /// [`Self::preset_updates`] and reset that setting.
    pub fn converted_profiles(&self) -> bool {
        self.converted_profiles
    }

    /// The Project folder the Project tier comes from; empty for none. Returns whether it changed.
    pub fn set_project_root(&mut self, root: &Path) -> bool {
        if root == self.project.root() {
            return false;
        }
        self.project = PresetsFile::open(root);
        self.shift
            .set_project(&self.project.list(ids::SHIFT_TIMES_PRESETS));
        self.postprocessor
            .set_project(&self.project.list(ids::POSTPROCESSOR_PRESETS));
        true
    }

    pub fn has_project(&self) -> bool {
        !self.project.root().as_os_str().is_empty()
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

    /// The preset the tool's values came from; empty once a value changes.
    pub fn preset(&self, tool: ShiftTool) -> &str {
        &self.presets(tool).current
    }

    pub fn preset_tier(&self, tool: ShiftTool) -> Tier {
        self.presets(tool).current_tier
    }

    /// The Project's presets, then the user's.
    pub fn preset_rows(&self, tool: ShiftTool) -> Vec<TieredName> {
        self.presets(tool).tiers.rows()
    }

    /// The postprocessor preset the Timing layout applies; empty for none.
    pub fn timing_preset(&self) -> &str {
        &self.timing_preset
    }

    /// The values a run of `tool` passes to the planner.
    pub fn run_settings(&self, tool: ShiftTool) -> ShiftTimesSettings {
        let settings = self.settings.clone();
        match tool {
            ShiftTool::Shift => ShiftTimesSettings {
                postprocessor: 0,
                ..settings
            },
            ShiftTool::Postprocessor => ShiftTimesSettings {
                postprocessor: (settings.postprocessor & RULE_BITS) | POSTPROCESSOR_RUN_BIT,
                which_lines: self.pp_which_lines,
                styles: self.pp_styles.clone().into_bytes(),
                by_frames: false,
                tag_times: false,
                center_times: false,
                move_to_video_time: false,
                move_to_audio_time: false,
                ..settings
            },
        }
    }

    pub fn update_settings(
        &mut self,
        mutate: impl FnOnce(&mut ShiftTimesSettings, &mut i32, &mut String),
    ) {
        let before = [
            self.values_of(ShiftTool::Shift, ""),
            self.values_of(ShiftTool::Postprocessor, ""),
        ];
        mutate(
            &mut self.settings,
            &mut self.pp_which_lines,
            &mut self.pp_styles,
        );
        self.settings.postprocessor &= RULE_BITS;
        for (tool, before) in [ShiftTool::Shift, ShiftTool::Postprocessor]
            .into_iter()
            .zip(before)
        {
            if self.values_of(tool, "").values != before.values {
                self.presets_mut(tool).current.clear();
            }
        }
    }

    /// Saves over an existing name in the tier. Without a Project everything goes to the user's.
    pub fn save_preset(&mut self, tool: ShiftTool, name: &str, tier: Tier) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let tier = if self.has_project() { tier } else { Tier::Mine };
        let preset = self.values_of(tool, name);
        let presets = self.presets_mut(tool);
        presets.tiers.save(tier, preset);
        presets.current = name.to_owned();
        presets.current_tier = tier;
        true
    }

    /// `tier: None` finds the Project's preset first, here and in rename and delete.
    pub fn apply_preset(&mut self, tool: ShiftTool, name: &str, tier: Option<Tier>) -> bool {
        let presets = self.presets(tool);
        let Some(from) = presets.tiers.find(name, tier) else {
            return false;
        };
        let Some(preset) = presets.tiers.preset(name, Some(from)).cloned() else {
            return false;
        };
        match tool {
            ShiftTool::Shift => apply_shift_preset_fields(&preset, &mut self.settings),
            ShiftTool::Postprocessor => apply_postprocessor_preset_fields(
                &preset,
                &mut self.settings,
                &mut self.pp_which_lines,
                &mut self.pp_styles,
            ),
        }
        let presets = self.presets_mut(tool);
        presets.current = name.to_owned();
        presets.current_tier = from;
        true
    }

    pub fn rename_preset(
        &mut self,
        tool: ShiftTool,
        from: &str,
        to: &str,
        tier: Option<Tier>,
    ) -> bool {
        let to = to.trim();
        let presets = self.presets_mut(tool);
        let Some(at) = presets.tiers.find(from, tier) else {
            return false;
        };
        if to.is_empty() || presets.tiers.hidden(from, at) {
            return false;
        }
        let first = presets.tiers.find(from, None) == Some(at);
        if !presets.tiers.rename(at, from, to) {
            return false;
        }
        if presets.is_current(from, at) {
            presets.current = to.to_owned();
        }
        if tool == ShiftTool::Postprocessor && first && self.timing_preset == from {
            self.timing_preset = to.to_owned();
        }
        true
    }

    /// The deleted preset, for [`Self::restore_preset`]; `None` when nothing was deleted.
    pub fn delete_preset(
        &mut self,
        tool: ShiftTool,
        name: &str,
        tier: Option<Tier>,
    ) -> Option<DeletedPreset> {
        let values = self.values_of(tool, name);
        let root = self.project.root().to_owned();
        let presets = self.presets_mut(tool);
        let tier = presets.tiers.find(name, tier)?;
        if presets.tiers.hidden(name, tier) {
            return None;
        }
        let list = presets.tiers.of_mut(tier);
        let at = list.iter().position(|preset| preset.name == name)?;
        let preset = list.remove(at);
        let current_values = presets.is_current(name, tier).then_some(values);
        if current_values.is_some() {
            presets.current.clear();
        }
        let gone = presets.tiers.find(name, None).is_none();
        let was_timing_preset =
            tool == ShiftTool::Postprocessor && gone && self.timing_preset == name;
        if was_timing_preset {
            self.timing_preset.clear();
        }
        Some(DeletedPreset {
            tool,
            tier,
            root,
            at,
            preset,
            current_values,
            was_timing_preset,
        })
    }

    /// Puts a deleted preset back where it was. Does nothing once its name is taken again or its
    /// Project is no longer the open one, and leaves choices made since then alone.
    pub fn restore_preset(&mut self, deleted: &DeletedPreset) -> bool {
        let (tool, tier, name) = (deleted.tool, deleted.tier, deleted.preset.name.as_str());
        if tier == Tier::Project && deleted.root != self.project.root() {
            return false;
        }
        let same_values = deleted
            .current_values
            .as_ref()
            .is_some_and(|values| *values == self.values_of(tool, name));
        let presets = self.presets_mut(tool);
        let list = presets.tiers.of_mut(tier);
        if list.iter().any(|preset| preset.name == name) {
            return false;
        }
        list.insert(deleted.at.min(list.len()), deleted.preset.clone());
        if same_values && presets.current.is_empty() {
            name.clone_into(&mut presets.current);
            presets.current_tier = tier;
        }
        if deleted.was_timing_preset && self.timing_preset.is_empty() {
            name.clone_into(&mut self.timing_preset);
        }
        true
    }

    /// A free name to suggest when the other tier already has `name`.
    pub fn preset_clash(&self, tool: ShiftTool, name: &str, from: Tier) -> Option<String> {
        self.presets(tool).tiers.clash(name, from)
    }

    /// Copies or moves a preset to the other tier; returns the name it landed under.
    pub fn send_preset(
        &mut self,
        tool: ShiftTool,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
        move_it: bool,
    ) -> Option<String> {
        if !self.has_project() {
            return None;
        }
        let presets = self.presets_mut(tool);
        let landed = presets.tiers.send(name, from, choice, move_it)?;
        if move_it && presets.is_current(name, from) {
            presets.current.clone_from(&landed);
            presets.current_tier = other_tier(from);
        }
        Some(landed)
    }

    pub fn set_timing_preset(&mut self, name: &str) {
        let tiers = &self.postprocessor.tiers;
        let unknown = !tiers.rows().is_empty() && tiers.find(name, None).is_none();
        if name.is_empty() || !unknown {
            self.timing_preset = name.to_owned();
        }
    }

    /// The panels' values as settings. `stored_options` keeps the bits legacy versions don't know.
    pub fn setting_updates(&self, stored_options: i64) -> Vec<(&'static str, SettingValue)> {
        let s = &self.settings;
        let int = |value: i32| SettingValue::Int(i64::from(value));
        let flags = [
            s.forward,
            s.from_start_time,
            s.move_to_video_time,
            s.move_to_audio_time,
            s.by_frames,
            s.tag_times,
            s.center_times,
        ];
        let options = flags
            .into_iter()
            .enumerate()
            .filter(|&(_, on)| on)
            .fold(stored_options & !ALL_OPTION_BITS, |all, (i, _)| {
                all | (1 << i)
            });
        vec![
            (ids::SHIFT_TIMES_TIME, int(s.time_ms)),
            (ids::SHIFT_TIMES_DISPLAY_FRAMES, int(s.frames)),
            (ids::SHIFT_TIMES_WHICH_LINES, int(s.which_lines)),
            (ids::SHIFT_TIMES_WHICH_TIMES, int(s.which_times)),
            (ids::SHIFT_TIMES_CORRECT_END_TIMES, int(s.correct_end_times)),
            (
                ids::SHIFT_TIMES_STYLES,
                SettingValue::Text(String::from_utf8_lossy(&s.styles).into_owned()),
            ),
            (ids::POSTPROCESSOR_ON, int(s.postprocessor & RULE_BITS)),
            (ids::POSTPROCESSOR_LEAD_IN, int(s.lead_in)),
            (ids::POSTPROCESSOR_LEAD_OUT, int(s.lead_out)),
            (ids::POSTPROCESSOR_THRESHOLD_START, int(s.threshold_start)),
            (ids::POSTPROCESSOR_THRESHOLD_END, int(s.threshold_end)),
            (ids::POSTPROCESSOR_MAX_OVERLAP, int(s.max_overlap)),
            (
                ids::POSTPROCESSOR_KEYFRAME_BEFORE_START,
                int(s.keyframe_before_start),
            ),
            (
                ids::POSTPROCESSOR_KEYFRAME_AFTER_START,
                int(s.keyframe_after_start),
            ),
            (
                ids::POSTPROCESSOR_KEYFRAME_BEFORE_END,
                int(s.keyframe_before_end),
            ),
            (
                ids::POSTPROCESSOR_KEYFRAME_AFTER_END,
                int(s.keyframe_after_end),
            ),
            (ids::POSTPROCESSOR_WHICH_LINES, int(self.pp_which_lines)),
            (
                ids::POSTPROCESSOR_STYLES,
                SettingValue::Text(self.pp_styles.clone()),
            ),
            (ids::SHIFT_TIMES_OPTIONS, SettingValue::Int(options)),
        ]
    }

    /// The user's presets, each tool's current one and the Timing layout's, as settings.
    pub fn preset_updates(&self) -> Vec<(&'static str, SettingValue)> {
        let rows = |tool| SettingValue::List(rows_of(self.presets(tool).tiers.of(Tier::Mine)));
        let current = |tool| SettingValue::Text(self.preset(tool).to_owned());
        vec![
            (ids::SHIFT_TIMES_PRESETS, rows(ShiftTool::Shift)),
            (ids::POSTPROCESSOR_PRESETS, rows(ShiftTool::Postprocessor)),
            (ids::SHIFT_TIMES_PRESET, current(ShiftTool::Shift)),
            (ids::POSTPROCESSOR_PRESET, current(ShiftTool::Postprocessor)),
            (
                ids::POSTPROCESSOR_TIMING_PRESET,
                SettingValue::Text(self.timing_preset.clone()),
            ),
        ]
    }

    /// Writes changed Project presets to the Project folder. `false` when a write failed.
    pub fn save_project(&mut self) -> bool {
        if !self.has_project() {
            return true;
        }
        if !self.reread_project() {
            return [&self.shift, &self.postprocessor]
                .iter()
                .all(|presets| presets.tiers.of(Tier::Project).is_empty());
        }
        let lists = [
            (ids::SHIFT_TIMES_PRESETS, &self.shift),
            (ids::POSTPROCESSOR_PRESETS, &self.postprocessor),
        ];
        let mut saved = true;
        for (id, presets) in lists {
            let rows = rows_of(presets.tiers.of(Tier::Project));
            if rows != self.project.list(id) {
                saved &= self.project.set(id, &rows);
            }
        }
        saved
    }

    /// Takes in the presets of a file that couldn't be read before. `false` when it still can't.
    fn reread_project(&mut self) -> bool {
        if self.project.is_readable() {
            return true;
        }
        let file = PresetsFile::open(self.project.root());
        if !file.is_readable() {
            return false;
        }
        for (id, presets) in [
            (ids::SHIFT_TIMES_PRESETS, &mut self.shift),
            (ids::POSTPROCESSOR_PRESETS, &mut self.postprocessor),
        ] {
            let project = presets.tiers.of_mut(Tier::Project);
            let unsaved = std::mem::replace(project, presets_of_rows(&file.list(id)));
            for preset in unsaved {
                presets.tiers.save(Tier::Project, preset);
            }
        }
        self.project = file;
        true
    }

    fn presets(&self, tool: ShiftTool) -> &ToolPresets {
        match tool {
            ShiftTool::Shift => &self.shift,
            ShiftTool::Postprocessor => &self.postprocessor,
        }
    }

    fn presets_mut(&mut self, tool: ShiftTool) -> &mut ToolPresets {
        match tool {
            ShiftTool::Shift => &mut self.shift,
            ShiftTool::Postprocessor => &mut self.postprocessor,
        }
    }

    fn values_of(&self, tool: ShiftTool, name: &str) -> NamedPreset {
        match tool {
            ShiftTool::Shift => shift_preset_of(name, &self.settings),
            ShiftTool::Postprocessor => {
                postprocessor_preset_of(name, &self.settings, self.pp_which_lines, &self.pp_styles)
            }
        }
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
