use hikari_grid_core::{FilterSettings, GridTagsMode, ReadingLimits};
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsEntity;

/// Event emitted by [`crate::GridView`] whenever any of the six grid filter settings changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridFilterChanged;

/// Maps the stored `grid.tagsMode` integer to [`GridTagsMode`].
pub const fn grid_tags_mode_from_i64(raw: i64) -> GridTagsMode {
    match raw {
        1 => GridTagsMode::ReplaceWithSymbol,
        2 => GridTagsMode::Hide,
        _ => GridTagsMode::Show,
    }
}

pub(crate) const FILTER_SETTING_IDS: &[&str] = &[
    ids::GRID_FILTER_INVERTED,
    ids::GRID_ADD_TO_FILTER,
    ids::GRID_FILTER_AFTER_LOAD,
    ids::GRID_IGNORE_FILTERING,
    ids::GRID_FILTER_STYLES,
    ids::GRID_FILTER_BY,
];

pub(crate) fn touches_filter_setting(changed_ids: &[&str]) -> bool {
    changed_ids.iter().any(|id| FILTER_SETTING_IDS.contains(id))
}

/// Snapshot of every live-applied Grid setting read from [`SettingsEntity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridPreferences {
    pub auto_hide_columns: bool,
    pub hide_columns: u32,
    pub tags_mode: GridTagsMode,
    pub tags_swap_character: String,
    pub cps_warning: i32,
    pub cps_error: i32,
    pub line_length: usize,
    pub max_lines: usize,
    pub show_original: bool,
    pub mark_current_frame: bool,
    pub filter_inverted: bool,
    pub add_to_filter: bool,
    pub filter_after_load: bool,
    pub ignore_filtering: bool,
    pub filter_styles: Vec<String>,
    pub filter_by: u32,
    pub calc_spaces_and_punctuation_for_cps: bool,
    pub calc_spaces_and_punctuation_for_wraps: bool,
    pub change_active_on_selection: bool,
    pub duplication_dont_change_selection: bool,
    pub insert_start_offset: i64,
    pub insert_end_offset: i64,
    pub set_visible_line_after_full_screen: bool,
    pub split_frames_bake_animations: bool,
    pub split_karaoke_keep_layout: bool,
}

impl Default for GridPreferences {
    fn default() -> Self {
        let limits = ReadingLimits::default();
        Self {
            auto_hide_columns: true,
            hide_columns: 0,
            tags_mode: GridTagsMode::Show,
            tags_swap_character: "☀".to_owned(),
            cps_warning: limits.cps_warning,
            cps_error: limits.cps_error,
            line_length: limits.line_length,
            max_lines: limits.max_lines,
            show_original: false,
            mark_current_frame: true,
            filter_inverted: false,
            add_to_filter: false,
            filter_after_load: false,
            ignore_filtering: false,
            filter_styles: Vec::new(),
            filter_by: 0,
            calc_spaces_and_punctuation_for_cps: false,
            calc_spaces_and_punctuation_for_wraps: false,
            change_active_on_selection: true,
            duplication_dont_change_selection: false,
            insert_start_offset: 0,
            insert_end_offset: 0,
            set_visible_line_after_full_screen: false,
            split_frames_bake_animations: true,
            split_karaoke_keep_layout: false,
        }
    }
}

impl GridPreferences {
    /// Reads all live-applied Grid settings for `window`.
    pub fn from_settings(settings: &SettingsEntity, window: WindowId) -> Self {
        Self {
            auto_hide_columns: settings.boolean(ids::GRID_AUTO_HIDE_COLUMNS, window),
            hide_columns: settings
                .integer(ids::GRID_HIDE_COLUMNS, window)
                .clamp(0, u32::MAX as i64) as u32,
            tags_mode: grid_tags_mode_from_i64(settings.integer(ids::GRID_TAGS_MODE, window)),
            tags_swap_character: settings.text(ids::GRID_TAGS_SWAP_CHARACTER, window),
            cps_warning: settings
                .integer(ids::GRID_CPS_WARNING, window)
                .clamp(1, i32::MAX as i64) as i32,
            cps_error: settings
                .integer(ids::GRID_CPS_ERROR, window)
                .clamp(1, i32::MAX as i64) as i32,
            line_length: settings.integer(ids::GRID_LINE_LENGTH, window).max(1) as usize,
            max_lines: settings.integer(ids::GRID_MAX_LINES, window).max(1) as usize,
            show_original: settings.boolean(ids::TRANSLATION_SHOW_ORIGINAL, window),
            mark_current_frame: settings.boolean(ids::GRID_MARK_CURRENT_FRAME, window),
            filter_inverted: settings.boolean(ids::GRID_FILTER_INVERTED, window),
            add_to_filter: settings.boolean(ids::GRID_ADD_TO_FILTER, window),
            filter_after_load: settings.boolean(ids::GRID_FILTER_AFTER_LOAD, window),
            ignore_filtering: settings.boolean(ids::GRID_IGNORE_FILTERING, window),
            filter_styles: settings.list(ids::GRID_FILTER_STYLES, window),
            filter_by: settings
                .integer(ids::GRID_FILTER_BY, window)
                .clamp(0, u32::MAX as i64) as u32,
            calc_spaces_and_punctuation_for_cps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS, window),
            calc_spaces_and_punctuation_for_wraps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS, window),
            change_active_on_selection: settings
                .boolean(ids::GRID_CHANGE_ACTIVE_ON_SELECTION, window),
            duplication_dont_change_selection: settings
                .boolean(ids::GRID_DUPLICATION_DONT_CHANGE_SELECTION, window),
            insert_start_offset: settings.integer(ids::GRID_INSERT_START_OFFSET, window),
            insert_end_offset: settings.integer(ids::GRID_INSERT_END_OFFSET, window),
            set_visible_line_after_full_screen: settings
                .boolean(ids::GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN, window),
            split_frames_bake_animations: settings
                .boolean(ids::GRID_SPLIT_FRAMES_BAKE_ANIMATIONS, window),
            split_karaoke_keep_layout: settings
                .boolean(ids::GRID_SPLIT_KARAOKE_KEEP_LAYOUT, window),
        }
    }

    pub fn reading_limits(&self) -> ReadingLimits {
        ReadingLimits {
            cps_warning: self.cps_warning,
            cps_error: self.cps_error,
            line_length: self.line_length,
            max_lines: self.max_lines,
        }
    }

    pub fn filter_settings(&self) -> FilterSettings {
        FilterSettings {
            filter_by: self.filter_by,
            styles: self
                .filter_styles
                .iter()
                .map(|s| s.as_bytes().to_vec())
                .collect(),
            invert: self.filter_inverted,
            add_to_filter: self.add_to_filter,
        }
    }

    pub(crate) fn filter_differs(&self, other: &Self) -> bool {
        self.filter_inverted != other.filter_inverted
            || self.add_to_filter != other.add_to_filter
            || self.filter_after_load != other.filter_after_load
            || self.ignore_filtering != other.ignore_filtering
            || self.filter_styles != other.filter_styles
            || self.filter_by != other.filter_by
    }

    pub(crate) fn display_differs(&self, other: &Self) -> bool {
        self.auto_hide_columns != other.auto_hide_columns
            || self.hide_columns != other.hide_columns
            || self.tags_mode != other.tags_mode
            || self.tags_swap_character != other.tags_swap_character
            || self.cps_warning != other.cps_warning
            || self.cps_error != other.cps_error
            || self.line_length != other.line_length
            || self.max_lines != other.max_lines
            || self.show_original != other.show_original
            || self.mark_current_frame != other.mark_current_frame
            || self.calc_spaces_and_punctuation_for_cps != other.calc_spaces_and_punctuation_for_cps
            || self.calc_spaces_and_punctuation_for_wraps
                != other.calc_spaces_and_punctuation_for_wraps
    }
}
