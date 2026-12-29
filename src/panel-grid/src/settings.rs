use std::collections::HashMap;

use gpui::App;
use hikari_document::DocumentSession;
use hikari_grid_core::{
    FilterSettings, GridColumn, GridTagsMode, ReadingLimits, filter_by, filter_lines,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{SettingsEntity, SettingsHandle};
use hikari_subtitle::SubtitleFormat;

use crate::geometry::{MIN_COLUMN_WIDTH, MIN_TEXT_COLUMN_WIDTH};

pub const MAX_SAVED_COLUMN_WIDTH: f32 = 4096.0;

pub const fn grid_tags_mode_from_i64(raw: i64) -> GridTagsMode {
    match raw {
        1 => GridTagsMode::ReplaceWithSymbol,
        2 => GridTagsMode::Hide,
        _ => GridTagsMode::Show,
    }
}

pub const fn column_width_key(col: GridColumn) -> &'static str {
    match col {
        GridColumn::Number => "number",
        GridColumn::Layer => "layer",
        GridColumn::Start => "start",
        GridColumn::End => "end",
        GridColumn::Style => "style",
        GridColumn::Actor => "actor",
        GridColumn::Speaker => "speaker",
        GridColumn::MarginLeft => "marginLeft",
        GridColumn::MarginRight => "marginRight",
        GridColumn::MarginVertical => "marginVertical",
        GridColumn::Effect => "effect",
        GridColumn::Status => "status",
        GridColumn::Cps => "cps",
        GridColumn::Wraps => "wraps",
        GridColumn::Text => "text",
        GridColumn::Translation => "translation",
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
        let Some(col) = GridColumn::ALL
            .into_iter()
            .find(|&col| column_width_key(col) == key)
        else {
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
    pub show_frames: bool,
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
    pub column_widths: Vec<String>,
    pub dont_center_active_line: bool,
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
            show_frames: false,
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
            column_widths: Vec::new(),
            dont_center_active_line: false,
        }
    }
}

/// Runs the Grid's filter on a newly opened file when "Filter after loading subtitles" is on.
pub fn filter_opened_file(window: WindowId, session: &mut DocumentSession, cx: &App) {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return;
    };
    let prefs = GridPreferences::from_settings(settings.0.read(cx), window);
    if prefs.filter_after_load
        && prefs.filter_by & !filter_by::SELECTIONS != 0
        && session.document().parts().format == SubtitleFormat::Ass
    {
        let _ = filter_lines(session, &prefs.filter_settings(), None, true);
    }
}

impl GridPreferences {
    pub fn from_settings(settings: &SettingsEntity, window: WindowId) -> Self {
        let bits = |id| settings.integer(id, window).clamp(0, u32::MAX as i64) as u32;
        Self {
            auto_hide_columns: settings.boolean(ids::GRID_AUTO_HIDE_COLUMNS, window),
            fold_generated: settings.boolean(ids::GRID_FOLD_GENERATED, window),
            hide_columns: bits(ids::GRID_HIDE_COLUMNS),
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
            show_frames: settings.boolean(ids::EDITOR_TIMES_TO_FRAMES_SWITCH, window),
            mark_current_frame: settings.boolean(ids::GRID_MARK_CURRENT_FRAME, window),
            filter_inverted: settings.boolean(ids::GRID_FILTER_INVERTED, window),
            add_to_filter: settings.boolean(ids::GRID_ADD_TO_FILTER, window),
            filter_after_load: settings.boolean(ids::GRID_FILTER_AFTER_LOAD, window),
            ignore_filtering: settings.boolean(ids::GRID_IGNORE_FILTERING, window),
            filter_styles: settings.list(ids::GRID_FILTER_STYLES, window),
            filter_by: bits(ids::GRID_FILTER_BY),
            calc_spaces_and_punctuation_for_cps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS, window),
            calc_spaces_and_punctuation_for_wraps: settings
                .boolean(ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_WRAPS, window),
            change_active_on_selection: settings
                .boolean(ids::GRID_CHANGE_ACTIVE_ON_SELECTION, window),
            column_widths: settings.list(ids::GRID_COLUMN_WIDTHS, window),
            dont_center_active_line: settings.boolean(ids::GRID_DONT_CENTER_ACTIVE_LINE, window),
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

    pub fn parsed_column_widths(&self) -> HashMap<GridColumn, f32> {
        parse_column_widths(&self.column_widths)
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
            || self.show_frames != other.show_frames
            || self.mark_current_frame != other.mark_current_frame
            || self.calc_spaces_and_punctuation_for_cps != other.calc_spaces_and_punctuation_for_cps
            || self.calc_spaces_and_punctuation_for_wraps
                != other.calc_spaces_and_punctuation_for_wraps
            || self.column_widths != other.column_widths
    }
}
