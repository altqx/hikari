use std::collections::HashMap;

use hikari_grid_core::{
    FilterSettings, GridColumn, GridTagsMode, ReadingLimits, SplitUnit, column,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsEntity;
use hikari_theme::points_to_px;
use serde_json::{Value, json};

use crate::geometry::{DEFAULT_ROW_HEIGHT, MIN_COLUMN_WIDTH, MIN_TEXT_COLUMN_WIDTH};

pub const MIN_GRID_FONT_SIZE_PT: i32 = 6;
pub const MAX_GRID_FONT_SIZE_PT: i32 = 72;
pub const DEFAULT_GRID_FONT_SIZE_PT: i32 = 10;
pub const MAX_SAVED_COLUMN_WIDTH: f32 = 4096.0;
pub const DEFAULT_SPLIT_EVERY_COUNT: i32 = 10;
pub const MAX_SPLIT_EVERY_COUNT: i32 = 100_000;

/// Event emitted by [`crate::GridView`] whenever any of the six grid filter settings changes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridFilterChanged;

/// Saved configuration for the Split Every action (`grid.splitEvery`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitEveryPreference {
    pub count: i32,
    pub unit: SplitUnit,
}

impl Default for SplitEveryPreference {
    fn default() -> Self {
        Self {
            count: DEFAULT_SPLIT_EVERY_COUNT,
            unit: SplitUnit::Frames,
        }
    }
}

/// Maps the stored `grid.tagsMode` integer to [`GridTagsMode`].
pub const fn grid_tags_mode_from_i64(raw: i64) -> GridTagsMode {
    match raw {
        1 => GridTagsMode::ReplaceWithSymbol,
        2 => GridTagsMode::Hide,
        _ => GridTagsMode::Show,
    }
}

/// Maps a [`GridColumn`] to its persisted `grid.columnWidths` key.
pub const fn column_width_key(col: GridColumn) -> &'static str {
    match col {
        GridColumn::Number => "number",
        GridColumn::Layer => "layer",
        GridColumn::Start => "start",
        GridColumn::End => "end",
        GridColumn::Style => "style",
        GridColumn::Actor => "actor",
        GridColumn::MarginLeft => "marginLeft",
        GridColumn::MarginRight => "marginRight",
        GridColumn::MarginVertical => "marginVertical",
        GridColumn::Effect => "effect",
        GridColumn::Cps => "cps",
        GridColumn::Wraps => "wraps",
        GridColumn::Text => "text",
        GridColumn::Translation => "translation",
    }
}

fn column_from_width_key(key: &str) -> Option<GridColumn> {
    match key {
        "number" => Some(GridColumn::Number),
        "layer" => Some(GridColumn::Layer),
        "start" => Some(GridColumn::Start),
        "end" => Some(GridColumn::End),
        "style" => Some(GridColumn::Style),
        "actor" => Some(GridColumn::Actor),
        "marginLeft" => Some(GridColumn::MarginLeft),
        "marginRight" => Some(GridColumn::MarginRight),
        "marginVertical" => Some(GridColumn::MarginVertical),
        "effect" => Some(GridColumn::Effect),
        "cps" => Some(GridColumn::Cps),
        "wraps" => Some(GridColumn::Wraps),
        "text" => Some(GridColumn::Text),
        "translation" => Some(GridColumn::Translation),
        _ => None,
    }
}

/// Parses persisted `grid.columnWidths` entries (`"<key> <px>"`), skipping `Text` and invalid values.
pub fn parse_column_widths(entries: &[String]) -> HashMap<GridColumn, f32> {
    let mut out = HashMap::new();
    for entry in entries {
        let mut parts = entry.split(' ');
        let (Some(key), Some(raw_px), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some(col) = column_from_width_key(key) else {
            continue;
        };
        if col == GridColumn::Text {
            continue;
        }
        let Ok(parsed) = raw_px.parse::<f32>() else {
            continue;
        };
        if !parsed.is_finite() || parsed <= 0.0 {
            continue;
        }
        let min = if col == GridColumn::Translation {
            MIN_TEXT_COLUMN_WIDTH
        } else {
            MIN_COLUMN_WIDTH
        };
        out.insert(col, parsed.clamp(min, MAX_SAVED_COLUMN_WIDTH));
    }
    out
}

/// Formats saved column widths in deterministic [`GridColumn::ALL`] order for `grid.columnWidths`.
pub fn format_column_widths(widths: &HashMap<GridColumn, f32>) -> Vec<String> {
    let mut out = Vec::with_capacity(widths.len());
    for col in GridColumn::ALL {
        if col == GridColumn::Text {
            continue;
        }
        if let Some(&w) = widths.get(&col)
            && w.is_finite()
            && w > 0.0
        {
            let clamped = w.clamp(1.0, MAX_SAVED_COLUMN_WIDTH).round() as i64;
            out.push(format!("{} {clamped}", column_width_key(col)));
        }
    }
    out
}

/// Parses comma-separated override tag names from `grid.columnTagNames`, stripping leading `\`.
pub fn parse_column_tag_names(raw: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let name = part.trim().trim_start_matches('\\');
        if !name.is_empty() {
            out.push(name.as_bytes().to_vec());
        }
    }
    out
}

/// Parses the JSON payload of `grid.splitEvery`, falling back to `10 frames` on malformed input.
pub fn parse_split_every(raw: &str) -> SplitEveryPreference {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return SplitEveryPreference::default();
    }
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) else {
        return SplitEveryPreference::default();
    };
    let count = map
        .get("count")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .map(|n| n.clamp(1, i64::from(MAX_SPLIT_EVERY_COUNT)) as i32)
        .unwrap_or(DEFAULT_SPLIT_EVERY_COUNT);
    let unit = match map.get("unit").and_then(Value::as_str) {
        Some("seconds") => SplitUnit::Seconds,
        _ => SplitUnit::Frames,
    };
    SplitEveryPreference { count, unit }
}

/// Serializes [`SplitEveryPreference`] as the JSON string stored in `grid.splitEvery`.
pub fn format_split_every(pref: SplitEveryPreference) -> String {
    let count = pref.count.clamp(1, MAX_SPLIT_EVERY_COUNT);
    let unit = match pref.unit {
        SplitUnit::Seconds => "seconds",
        SplitUnit::Frames => "frames",
    };
    json!({ "count": count, "unit": unit }).to_string()
}

/// Converts a stored `grid.fontSize` point size into clamped logical pixels.
pub fn grid_font_size_px(font_size_pt: i32) -> f32 {
    let pt = font_size_pt.clamp(MIN_GRID_FONT_SIZE_PT, MAX_GRID_FONT_SIZE_PT) as f32;
    points_to_px(pt).clamp(8.0, 96.0)
}

/// Computes the grid row height for a logical pixel font size.
pub fn grid_row_height_for_font_size(font_size_px: f32) -> f32 {
    if !font_size_px.is_finite() {
        return DEFAULT_ROW_HEIGHT;
    }
    (font_size_px * 1.1 + 6.0).ceil().max(DEFAULT_ROW_HEIGHT)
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
    pub fold_generated: bool,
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
    pub align_to_video_frame: bool,
    pub auto_select_lines_from_last_tab: bool,
    pub column_tag_names: String,
    pub column_widths: Vec<String>,
    pub copy_columns: u32,
    pub copy_column_tags: u32,
    pub paste_columns: u32,
    pub paste_column_tags: u32,
    pub dont_center_active_line: bool,
    pub font_family: String,
    pub font_size: i32,
    pub load_sorted_subs: bool,
    pub split_every: SplitEveryPreference,
}

impl Default for GridPreferences {
    fn default() -> Self {
        let limits = ReadingLimits::default();
        Self {
            auto_hide_columns: true,
            fold_generated: false,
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
            align_to_video_frame: false,
            auto_select_lines_from_last_tab: false,
            column_tag_names: String::new(),
            column_widths: Vec::new(),
            copy_columns: 0,
            copy_column_tags: 0,
            paste_columns: 0,
            paste_column_tags: 0,
            dont_center_active_line: false,
            font_family: "Tahoma".to_owned(),
            font_size: DEFAULT_GRID_FONT_SIZE_PT,
            load_sorted_subs: false,
            split_every: SplitEveryPreference::default(),
        }
    }
}

impl GridPreferences {
    /// Reads all live-applied Grid settings for `window`.
    pub fn from_settings(settings: &SettingsEntity, window: WindowId) -> Self {
        let copy_columns = settings
            .integer(ids::GRID_COPY_COLUMNS, window)
            .clamp(0, u32::MAX as i64) as u32;
        let copy_column_tags = (settings
            .integer(ids::GRID_COPY_COLUMN_TAGS, window)
            .clamp(0, u32::MAX as i64) as u32)
            & column::TAGS;
        let paste_columns = settings
            .integer(ids::GRID_PASTE_COLUMNS, window)
            .clamp(0, u32::MAX as i64) as u32;
        let paste_column_tags = (settings
            .integer(ids::GRID_PASTE_COLUMN_TAGS, window)
            .clamp(0, u32::MAX as i64) as u32)
            & column::TAGS;
        let font_size = settings.integer(ids::GRID_FONT_SIZE, window).clamp(
            i64::from(MIN_GRID_FONT_SIZE_PT),
            i64::from(MAX_GRID_FONT_SIZE_PT),
        ) as i32;
        Self {
            auto_hide_columns: settings.boolean(ids::GRID_AUTO_HIDE_COLUMNS, window),
            fold_generated: settings.boolean(ids::GRID_FOLD_GENERATED, window),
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
            align_to_video_frame: settings.boolean(ids::GRID_ALIGN_TO_VIDEO_FRAME, window),
            auto_select_lines_from_last_tab: settings
                .boolean(ids::GRID_AUTO_SELECT_LINES_FROM_LAST_TAB, window),
            column_tag_names: settings.text(ids::GRID_COLUMN_TAG_NAMES, window),
            column_widths: settings.list(ids::GRID_COLUMN_WIDTHS, window),
            copy_columns,
            copy_column_tags,
            paste_columns,
            paste_column_tags,
            dont_center_active_line: settings.boolean(ids::GRID_DONT_CENTER_ACTIVE_LINE, window),
            font_family: settings.text(ids::GRID_FONT, window),
            font_size,
            load_sorted_subs: settings.boolean(ids::GRID_LOAD_SORTED_SUBS, window),
            split_every: parse_split_every(&settings.text(ids::GRID_SPLIT_EVERY, window)),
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

    pub fn font_size_px(&self) -> f32 {
        grid_font_size_px(self.font_size)
    }

    /// Size of the muted number and time columns: 12/13 of the grid's, at least 8 pt.
    pub fn muted_font_size_px(&self) -> f32 {
        let pt = self
            .font_size
            .clamp(MIN_GRID_FONT_SIZE_PT, MAX_GRID_FONT_SIZE_PT) as f32;
        points_to_px((pt * 12.0 / 13.0).max(8.0))
    }

    pub fn row_height_px(&self) -> f32 {
        grid_row_height_for_font_size(self.font_size_px())
    }

    pub fn parsed_column_widths(&self) -> HashMap<GridColumn, f32> {
        parse_column_widths(&self.column_widths)
    }

    pub fn effective_copy_columns(&self) -> u32 {
        (self.copy_columns & !column::TAGS) | (self.copy_column_tags & column::TAGS)
    }

    pub fn effective_paste_columns(&self) -> u32 {
        (self.paste_columns & !column::TAGS) | (self.paste_column_tags & column::TAGS)
    }

    pub fn parsed_column_tag_names(&self) -> Vec<Vec<u8>> {
        parse_column_tag_names(&self.column_tag_names)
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
            || self.fold_generated != other.fold_generated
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
            || self.column_widths != other.column_widths
            || self.font_family != other.font_family
            || self.font_size != other.font_size
    }
}
