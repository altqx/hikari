use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::size;
use hikari_document::{DocumentSession, Selection};
use hikari_grid_core::{
    FilterSettings, GridColumn, GridSelection, GridTagsMode, InsertWhere, JoinKind, LegacyTimebase,
    LineFilterModel, LineTableModel, SplitText, SplitUnit, TextExtents, TextMeasurePort, copy_rows,
    default_word_segments, delete_lines, duplicate_lines, filter_lines, hide_selected_lines,
    insert_line, join_lines, split_by_text, split_every, toggle_group, toggle_hidden_block,
    turn_off_filtering, turn_off_translation_mode,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::NoopRegexEngine;
use hikari_settings::{MemoryStorage, SettingValue, Settings, ids};
use hikari_subtitle::{Line, LineId, LineVisibility, SubtitleFormat};
use hikari_tools::interpolate::{self, Options as InterpolateOptions, Plan as InterpolatePlan};
use hikari_tools::select_lines::{SelectLinesResult, SelectLinesSettings, select_lines};
use hikari_tools::shift_times::{ShiftContext, ShiftTimesSettings, shift_times};

use crate::geometry::{ColumnLayout, SCROLLBAR_ROOM};
use crate::view::{column_header_ftl, column_tooltip_ftl};

const MAX_SETTINGS_BYTES: usize = 4 * 1024 * 1024;
const HIDDEN_MARK_WIDTH: f32 = 11.0;
const WHEEL_SCROLL_LINES: f32 = 3.0;
const SCROLLBAR_WIDTH: f32 = 8.0;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

fn read_bounded_string(path: &Path, max_bytes: usize) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    let limit = u64::try_from(max_bytes).ok()?.saturating_add(1);
    file.take(limit).read_to_end(&mut buf).ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn write_file_atomically(path: &Path, bytes: &[u8]) -> bool {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
        return false;
    }
    let stamp = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp = parent.join(format!(".grid-settings-{pid}-{stamp}.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    if fs::rename(&tmp, path).is_ok() {
        return true;
    }
    #[cfg(windows)]
    {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp, path).is_ok() {
            return true;
        }
    }
    let _ = fs::remove_file(&tmp);
    false
}

/// Focus target shared between the subtitle Grid, its header filter input, and the line editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridShellFocus {
    Grid,
    HeaderFilter,
    LineEditor,
}

/// State of a grid action menu entry, including its disabled explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridMenuActionState {
    pub command: String,
    pub icon_role: String,
    pub enabled: bool,
    pub checked: bool,
    pub reason: String,
}

/// State of the Tags in the Grid submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridTagsMenuState {
    pub title: String,
    pub icon_role: String,
    pub checked_mode: i32,
    pub editor_icon_role: String,
    pub editor_show_tags: bool,
}

/// One vertical scrollbar geometry snapshot exposed for wheel/drag/track assertions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridScrollBarMetrics {
    pub vertical_visible: bool,
    pub horizontal_visible: bool,
    pub bar_x: f32,
    pub bar_width: f32,
    pub bar_height: f32,
    pub position: f32,
    pub size: f32,
    pub range: f32,
}

/// State of the Interpolate across Lines dialog opened from the Grid menu.
#[derive(Debug, Clone, Default)]
pub struct InterpolateDialogState {
    pub visible: bool,
    pub options: InterpolateOptions,
    pub plan: Option<InterpolatePlan>,
    pub failure: String,
}

impl InterpolateDialogState {
    pub fn apply_enabled(&self) -> bool {
        let Some(plan) = &self.plan else {
            return false;
        };
        plan.changes
            .iter()
            .any(|c| !self.options.excluded.contains(&c.id))
    }
}

/// State of the Copy/Paste Columns chooser window bound to the tab that opened it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColumnsWindowState {
    pub visible: bool,
    pub copy_mode: bool,
    pub line_count: usize,
    pub owner_tab: Option<usize>,
}

/// One open subtitle tab managed by `GridShellController`.
pub struct GridShellTab {
    pub session: DocumentSession,
    pub saved_top_row: usize,
}

/// Accessible table snapshot over `GridShellController`.
pub struct GridShellTableSource<'a> {
    model: &'a LineTableModel,
    filter: &'a LineFilterModel,
    layout: &'a ColumnLayout,
}

impl<'a> GridShellTableSource<'a> {
    pub fn row_count(&self) -> usize {
        self.filter.row_count()
    }

    pub fn column_count(&self) -> usize {
        self.layout.column_count()
    }

    pub fn selected_rows(&self) -> Vec<usize> {
        let sel = &self.model.selection().selected;
        (0..self.filter.row_count())
            .filter(|&proxy| {
                self.filter
                    .source_row(proxy)
                    .and_then(|src| self.model.line_at(src))
                    .is_some_and(|id| sel.contains(&id))
            })
            .collect()
    }
}

struct PlainMeasure;

impl TextMeasurePort for PlainMeasure {
    fn measure(&mut self, _style_names: &[String], text: &str) -> Option<TextExtents> {
        let ch = text.chars().count() as f64;
        Some(TextExtents {
            width: ch * 10.0,
            height: 20.0,
        })
    }
}

/// Coordinates Grid shell interactions: tag display modes, scrolling/scrollbar, column
/// widths & visibility, hover tooltips, range gestures, context menus, header filter,
/// columns window, translation columns, and current-frame marking.
pub struct GridShellController {
    i18n: I18n,
    custom_translations: HashMap<String, String>,
    settings: Settings<MemoryStorage>,
    settings_file: Option<PathBuf>,
    tabs: Vec<GridShellTab>,
    active_tab: usize,
    model: LineTableModel,
    filter: LineFilterModel,
    layout: ColumnLayout,
    reference_widths: HashMap<GridColumn, f32>,
    focus: GridShellFocus,
    grid_menu_open: bool,
    layout_locked: bool,
    editor_show_tags: bool,
    status_text: String,
    hover_tooltip: String,
    ignore_filtering_in_actions: bool,
    filter_settings: FilterSettings,
    interpolate_dialog: InterpolateDialogState,
    columns_window: ColumnsWindowState,
    video_fps: Option<f64>,
    shown_frame: Option<i64>,
    clipboard_text: String,
}

impl GridShellController {
    pub fn new(i18n: I18n, panel_width: f32, panel_height: f32) -> Self {
        let settings = Settings::new(MemoryStorage::default());
        let mut layout = ColumnLayout::new();
        layout.total_size = size(panel_width, panel_height);
        let mut ctrl = Self {
            i18n,
            custom_translations: HashMap::new(),
            settings,
            settings_file: None,
            tabs: Vec::new(),
            active_tab: 0,
            model: LineTableModel::new(),
            filter: LineFilterModel::new(),
            layout,
            reference_widths: HashMap::new(),
            focus: GridShellFocus::Grid,
            grid_menu_open: false,
            layout_locked: false,
            editor_show_tags: true,
            status_text: String::new(),
            hover_tooltip: String::new(),
            ignore_filtering_in_actions: false,
            filter_settings: FilterSettings::default(),
            interpolate_dialog: InterpolateDialogState::default(),
            columns_window: ColumnsWindowState::default(),
            video_fps: None,
            shown_frame: None,
            clipboard_text: String::new(),
        };
        ctrl.apply_settings_to_model();
        ctrl
    }

    pub fn with_settings_file(
        i18n: I18n,
        panel_width: f32,
        panel_height: f32,
        settings_file: PathBuf,
    ) -> Self {
        let mut ctrl = Self::new(i18n, panel_width, panel_height);
        ctrl.settings_file = Some(settings_file.clone());
        ctrl.load_persisted_column_widths(&settings_file);
        ctrl.apply_settings_to_model();
        ctrl
    }

    fn load_persisted_column_widths(&mut self, path: &Path) {
        let Some(raw) = read_bounded_string(path, MAX_SETTINGS_BYTES) else {
            return;
        };
        let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) else {
            return;
        };
        let _ = self
            .settings
            .set(ids::GRID_COLUMN_WIDTHS, SettingValue::List(list));
    }

    fn persist_column_widths(&self) {
        let Some(path) = &self.settings_file else {
            return;
        };
        let list = self.column_widths_setting();
        if let Ok(bytes) = serde_json::to_vec_pretty(&list) {
            let _ = write_file_atomically(path, &bytes);
        }
    }

    pub fn settings(&self) -> &Settings<MemoryStorage> {
        &self.settings
    }

    pub fn set_setting(&mut self, id: &str, value: SettingValue) -> bool {
        let ok = self.settings.set(id, value).is_ok();
        if id == ids::GRID_COLUMN_WIDTHS {
            self.persist_column_widths();
        }
        self.apply_settings_to_model();
        self.sync_active_tab();
        ok
    }

    pub fn set_translation_override(&mut self, key: impl Into<String>, value: Option<String>) {
        let k = key.into();
        if let Some(v) = value {
            self.custom_translations.insert(k, v);
        } else {
            self.custom_translations.remove(&k);
        }
    }

    fn tr(&self, key: &str) -> String {
        if let Some(custom) = self.custom_translations.get(key) {
            return custom.clone();
        }
        self.i18n.get(key).into_owned()
    }

    pub fn open_tab(&mut self, mut session: DocumentSession) -> usize {
        self.save_active_scroll();
        if session.selection().active.is_none() {
            let first = session.document().lines().next().map(|l| l.id);
            if let Some(first) = first {
                session.set_selection(Selection {
                    active: Some(first),
                    selected: BTreeSet::from([first]),
                    anchor: Some(first),
                    extent: None,
                });
            }
        }
        let idx = self.tabs.len();
        self.tabs.push(GridShellTab {
            session,
            saved_top_row: 0,
        });
        self.select_tab(idx);
        idx
    }

    pub fn select_tab(&mut self, index: usize) -> bool {
        if index >= self.tabs.len() {
            return false;
        }
        if index != self.active_tab {
            self.save_active_scroll();
            if self.columns_window.visible && self.columns_window.owner_tab != Some(index) {
                self.columns_window.visible = false;
            }
        }
        self.active_tab = index;
        let saved_top = self.tabs[index].saved_top_row;
        self.sync_active_tab();
        let row_h = self.layout.geometry.row_height;
        self.layout
            .set_content_y(saved_top as f32 * row_h, self.filter.row_count());
        true
    }

    pub fn current_tab(&self) -> usize {
        self.active_tab
    }

    fn save_active_scroll(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let row_h = self.layout.geometry.row_height.max(1.0);
            tab.saved_top_row = (self.layout.content_y / row_h).floor().max(0.0) as usize;
        }
    }

    pub fn session(&self) -> Option<&DocumentSession> {
        self.tabs.get(self.active_tab).map(|t| &t.session)
    }

    pub fn session_mut(&mut self) -> Option<&mut DocumentSession> {
        self.tabs.get_mut(self.active_tab).map(|t| &mut t.session)
    }

    pub fn model(&self) -> &LineTableModel {
        &self.model
    }

    pub fn filter(&self) -> &LineFilterModel {
        &self.filter
    }

    pub fn layout(&self) -> &ColumnLayout {
        &self.layout
    }

    pub fn table_source(&self) -> GridShellTableSource<'_> {
        GridShellTableSource {
            model: &self.model,
            filter: &self.filter,
            layout: &self.layout,
        }
    }

    pub fn focus(&self) -> GridShellFocus {
        self.focus
    }

    pub fn set_focus(&mut self, focus: GridShellFocus) {
        self.focus = focus;
    }

    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    pub fn clipboard_text(&self) -> &str {
        &self.clipboard_text
    }

    pub fn apply_settings_to_model(&mut self) {
        let mode = match self.settings.integer(ids::GRID_TAGS_MODE) {
            1 => GridTagsMode::ReplaceWithSymbol,
            2 => GridTagsMode::Hide,
            _ => GridTagsMode::Show,
        };
        let swap = self.settings.text(ids::GRID_TAGS_SWAP_CHARACTER);
        self.model.set_tags_mode(mode, swap);
        self.model
            .set_auto_hide_columns(self.settings.boolean(ids::GRID_AUTO_HIDE_COLUMNS));
        let hidden = self.settings.integer(ids::GRID_HIDE_COLUMNS).max(0) as u32;
        self.model.set_hidden_columns(hidden);
        self.model
            .set_show_original(self.settings.boolean(ids::TRANSLATION_SHOW_ORIGINAL));

        let parsed_widths = parse_column_widths(&self.column_widths_setting());
        self.layout.load_saved_widths(parsed_widths.clone());
        self.reference_widths = parsed_widths;
    }

    pub fn sync_active_tab(&mut self) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let doc = tab.session.document().clone();
        let selection = tab.session.selection().clone();
        let tl_mode = doc.script_info(b"TLMode") == Some(b"Yes");
        self.model
            .set_show_original(tl_mode && self.settings.boolean(ids::TRANSLATION_SHOW_ORIGINAL));
        let draft = tab.session.draft_record();
        self.model.set_document(&doc, None);
        self.model.set_selection(selection, None);
        self.model.set_draft(draft);
        self.update_on_frame_marks();
        self.filter.set_predicate(
            &self.model,
            Some(Box::new(|line: &Line| {
                line.visibility != LineVisibility::Hidden
            })),
        );
        self.filter.sync(&self.model);
        self.layout
            .recompute(&self.model, self.filter.row_count(), SCROLLBAR_ROOM);
    }

    pub fn cell_text(&self, proxy_row: usize, vis_col: usize) -> String {
        let Some(source_row) = self.filter.source_row(proxy_row) else {
            return String::new();
        };
        let Some(col) = self.layout.column(vis_col) else {
            return String::new();
        };
        self.model.display_text(source_row, col)
    }

    pub fn column_count(&self) -> usize {
        self.layout.column_count()
    }

    pub fn column_title(&self, vis_col: usize) -> String {
        let Some(col) = self.layout.column(vis_col) else {
            return String::new();
        };
        let orig_heading = self.layout.index_of(GridColumn::Translation).is_some();
        match column_header_ftl(col, orig_heading) {
            Some(id) => self.tr(id),
            None => self.model.header_text(col).to_owned(),
        }
    }

    pub fn column_titles(&self) -> Vec<String> {
        (0..self.column_count())
            .map(|c| self.column_title(c))
            .collect()
    }

    pub fn cell_width(&self, vis_col: usize) -> f32 {
        self.layout.widths().get(vis_col).copied().unwrap_or(0.0)
    }

    pub fn column_widths_setting(&self) -> Vec<String> {
        self.settings.list(ids::GRID_COLUMN_WIDTHS)
    }

    pub fn reference_column_widths(&self) -> &HashMap<GridColumn, f32> {
        &self.reference_widths
    }

    pub fn drag_column_divider(&mut self, vis_col: usize, delta_x: f32) -> bool {
        let before = self.cell_width(vis_col);
        let next = (before + delta_x).round();
        if !self.layout.resize_left_of_divider(vis_col, next) {
            return false;
        }
        let list = format_column_widths(self.layout.saved_widths());
        self.set_setting(ids::GRID_COLUMN_WIDTHS, SettingValue::List(list));
        true
    }

    pub fn reset_column_widths_enabled(&self) -> bool {
        !self.column_widths_setting().is_empty()
    }

    pub fn trigger_reset_column_widths(&mut self) {
        self.set_setting(ids::GRID_COLUMN_WIDTHS, SettingValue::List(Vec::new()));
    }

    pub fn hover_header_column(&mut self, vis_col: Option<usize>) {
        let Some(col_idx) = vis_col else {
            self.hover_tooltip.clear();
            return;
        };
        let Some(col) = self.layout.column(col_idx) else {
            self.hover_tooltip.clear();
            return;
        };
        self.hover_tooltip = match column_tooltip_ftl(col) {
            Some(id) => self.tr(id),
            None => String::new(),
        };
    }

    pub fn hover_tooltip(&self) -> &str {
        &self.hover_tooltip
    }

    pub fn hover_tooltip_visible(&self) -> bool {
        !self.hover_tooltip.is_empty()
    }

    pub fn tags_menu(&self) -> GridTagsMenuState {
        GridTagsMenuState {
            title: self.tr("main-window-tags-in-the-grid"),
            icon_role: "hide-tags".to_owned(),
            checked_mode: self.settings.integer(ids::GRID_TAGS_MODE) as i32,
            editor_icon_role: "hide-tags".to_owned(),
            editor_show_tags: self.editor_show_tags,
        }
    }

    pub fn set_tags_mode(&mut self, mode: i32) {
        let clamped = i64::from(mode.clamp(0, 2));
        self.set_setting(ids::GRID_TAGS_MODE, SettingValue::Int(clamped));
    }

    pub fn run_global_hotkey(&mut self, command: &str) -> bool {
        match command {
            "GLOBAL_HIDE_TAGS" => {
                let next = ((self.settings.integer(ids::GRID_TAGS_MODE) + 1) % 3) as i32;
                self.set_tags_mode(next);
                self.status_text = match next {
                    0 => self.tr("grid-tags-in-the-grid-show"),
                    1 => self.tr("grid-tags-in-the-grid-replace"),
                    _ => self.tr("grid-tags-in-the-grid-hide"),
                };
                true
            }
            "GLOBAL_GRID_TAGS_SHOW" => {
                self.set_tags_mode(0);
                true
            }
            "GLOBAL_GRID_MARK_CURRENT_FRAME" => {
                let next = !self.settings.boolean(ids::GRID_MARK_CURRENT_FRAME);
                self.set_setting(ids::GRID_MARK_CURRENT_FRAME, SettingValue::Bool(next));
                true
            }
            _ => false,
        }
    }

    pub fn wheel_scroll(&mut self, pixel_dy: f32, angle_dy: i32) {
        let row_h = self.layout.geometry.row_height;
        let dy = if pixel_dy != 0.0 {
            -pixel_dy
        } else {
            -(angle_dy as f32 / 120.0) * WHEEL_SCROLL_LINES * row_h
        };
        self.layout.scroll_by(0.0, dy, self.filter.row_count());
    }

    pub fn set_content_y(&mut self, y: f32) {
        self.layout.set_content_y(y, self.filter.row_count());
    }

    pub fn content_y(&self) -> f32 {
        self.layout.content_y
    }

    pub fn row_height(&self) -> f32 {
        self.layout.geometry.row_height
    }

    pub fn header_height(&self) -> f32 {
        self.layout.geometry.header_height
    }

    pub fn scrollbar_metrics(&self) -> GridScrollBarMetrics {
        let row_count = self.filter.row_count();
        let content_h = self.layout.content_height(row_count);
        let range = (content_h - self.layout.geometry.header_height).max(0.0);
        let viewport_body =
            (self.layout.viewport_height() - self.layout.geometry.header_height).max(0.0);
        let size = if range > 0.0 {
            (viewport_body / range).min(1.0)
        } else {
            1.0
        };
        let position = if range > 0.0 {
            self.layout.content_y / range
        } else {
            0.0
        };
        let bar_x = self.layout.viewport_width() + (SCROLLBAR_ROOM - SCROLLBAR_WIDTH) / 2.0;
        GridScrollBarMetrics {
            vertical_visible: self.layout.vertical_scrollbar_shown(),
            horizontal_visible: self.layout.horizontal_scrollbar_shown(),
            bar_x,
            bar_width: SCROLLBAR_WIDTH,
            bar_height: viewport_body,
            position,
            size,
            range,
        }
    }

    pub fn drag_scrollbar_to_fraction(&mut self, fraction: f32) {
        let metrics = self.scrollbar_metrics();
        let target = (fraction.clamp(0.0, 1.0) * metrics.range).max(0.0);
        self.set_content_y(target);
    }

    pub fn click_scrollbar_track(&mut self, y_fraction: f32) {
        let metrics = self.scrollbar_metrics();
        let target = (y_fraction.clamp(0.0, 1.0) * metrics.range).max(0.0);
        self.set_content_y(target);
    }

    pub fn auto_hide_columns(&self) -> bool {
        self.settings.boolean(ids::GRID_AUTO_HIDE_COLUMNS)
    }

    pub fn set_auto_hide_columns(&mut self, auto_hide: bool) {
        self.set_setting(ids::GRID_AUTO_HIDE_COLUMNS, SettingValue::Bool(auto_hide));
    }

    pub fn hidden_columns(&self) -> u32 {
        self.settings.integer(ids::GRID_HIDE_COLUMNS).max(0) as u32
    }

    pub fn set_hidden_columns(&mut self, bits: u32) {
        self.set_setting(ids::GRID_HIDE_COLUMNS, SettingValue::Int(i64::from(bits)));
    }

    pub fn toggle_column_bit(&mut self, bit: u32) {
        let next = self.hidden_columns() ^ bit;
        self.set_hidden_columns(next);
    }

    pub fn column_menu_checked(&self, bit: u32) -> bool {
        (self.hidden_columns() & bit) == 0
    }

    pub fn filtered(&self) -> bool {
        self.model.is_filtered() || !self.filter.text().is_empty()
    }

    pub fn mark_width(&self) -> f32 {
        if self.model.is_filtered() {
            HIDDEN_MARK_WIDTH
        } else {
            0.0
        }
    }

    pub fn selection_status(&self) -> String {
        let selected_count = self.session().map_or(0, |s| s.selection().selected.len());
        let hidden = self.filter.hidden_selected_count(&self.model);
        let mut args = FluentArgs::new();
        args.set("count", selected_count as i64);
        if hidden > 0 {
            args.set("arg1", hidden as i64);
            format!(
                "{} ({hidden} hidden)",
                self.i18n.format("grid-selected-hidden", &args)
            )
        } else {
            self.i18n.format("grid-selected", &args)
        }
    }

    pub fn commit_pending_draft(&mut self) -> bool {
        let Some(session) = self.session_mut() else {
            return false;
        };
        let committed = session.commit_draft();
        self.sync_active_tab();
        committed
    }

    pub fn select_row(&mut self, proxy_row: usize, ctrl: bool, shift: bool) -> bool {
        self.commit_pending_draft();
        let Some(source_row) = self.filter.source_row(proxy_row) else {
            return false;
        };
        let Some(id) = self.model.line_at(source_row) else {
            return false;
        };
        let visible_ids = self.visible_line_ids();
        let Some(session) = self.session_mut() else {
            return false;
        };
        let doc_ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let grid_sel = GridSelection::new(doc_ids, visible_ids);
        let next = match (ctrl, shift) {
            (false, false) => grid_sel.plain(session.selection(), id),
            (true, false) => grid_sel.ctrl_click(session.selection(), id),
            (false, true) => grid_sel.shift_click(session.selection(), id, false),
            (true, true) => grid_sel.shift_click(session.selection(), id, true),
        };
        session.set_selection(next);
        self.sync_active_tab();
        true
    }

    pub fn drag_select_rows(&mut self, from_proxy: usize, to_proxy: usize) -> bool {
        self.select_row(from_proxy, false, false) && self.select_row(to_proxy, false, true)
    }

    pub fn select_home(&mut self, shift: bool) -> bool {
        if self.filter.row_count() == 0 {
            return false;
        }
        self.select_row(0, false, shift)
    }

    pub fn select_end(&mut self, shift: bool) -> bool {
        let count = self.filter.row_count();
        if count == 0 {
            return false;
        }
        self.select_row(count - 1, false, shift)
    }

    pub fn move_selection(&mut self, delta: isize, shift: bool) -> bool {
        self.commit_pending_draft();
        let count = self.filter.row_count();
        if count == 0 {
            return false;
        }
        let current = self.active_proxy_row().unwrap_or(0) as isize;
        let target = (current + delta).clamp(0, (count - 1) as isize) as usize;
        self.select_row(target, false, shift)
    }

    pub fn select_all(&mut self) -> bool {
        self.commit_pending_draft();
        let visible_ids = self.visible_line_ids();
        if visible_ids.is_empty() {
            return false;
        }
        let Some(session) = self.session_mut() else {
            return false;
        };
        let active = session
            .selection()
            .active
            .filter(|id| visible_ids.contains(id))
            .unwrap_or(visible_ids[0]);
        let anchor = session.selection().anchor.unwrap_or(active);
        session.set_selection(Selection {
            active: Some(active),
            selected: visible_ids.into_iter().collect(),
            anchor: Some(anchor),
            extent: None,
        });
        self.sync_active_tab();
        true
    }

    fn active_proxy_row(&self) -> Option<usize> {
        let active = self.session()?.selection().active?;
        let src = self.model.row_of(active)?;
        self.filter.proxy_row(src)
    }

    fn visible_line_ids(&self) -> Vec<LineId> {
        (0..self.filter.row_count())
            .filter_map(|p| {
                self.filter
                    .source_row(p)
                    .and_then(|s| self.model.line_at(s))
            })
            .collect()
    }

    fn visible_set(&self) -> HashSet<LineId> {
        self.visible_line_ids().into_iter().collect()
    }

    pub fn open_grid_menu(&mut self) {
        self.grid_menu_open = true;
    }

    pub fn grid_menu_open(&self) -> bool {
        self.grid_menu_open
    }

    pub fn set_layout_locked(&mut self, locked: bool) {
        self.layout_locked = locked;
    }

    pub fn translation_hint(&self) -> String {
        let is_ass = self
            .session()
            .is_some_and(|s| s.document().parts().format == SubtitleFormat::Ass);
        if is_ass {
            String::new()
        } else {
            self.tr("translation-translation-needs-an-ass-file")
        }
    }

    pub fn menu_action(&self, name: &str) -> GridMenuActionState {
        match name {
            "interpolateLines" => {
                let count = self.selected_line_count(true);
                let enabled = count >= 3;
                GridMenuActionState {
                    command: "GLOBAL_INTERPOLATE_LINES".to_owned(),
                    icon_role: String::new(),
                    enabled,
                    checked: false,
                    reason: if enabled {
                        String::new()
                    } else {
                        self.tr("grid-select-at-least-three-lines")
                    },
                }
            }
            "gridTypesettingGraph" => GridMenuActionState {
                command: "GLOBAL_TYPESETTING_GRAPH".to_owned(),
                icon_role: String::new(),
                enabled: !self.layout_locked,
                checked: false,
                reason: if self.layout_locked {
                    self.tr("workspace-the-layout-is-locked")
                } else {
                    String::new()
                },
            },
            "pasteTranslation" => {
                let hint = self.translation_hint();
                GridMenuActionState {
                    command: "GLOBAL_PASTE_TRANSLATION".to_owned(),
                    icon_role: String::new(),
                    enabled: hint.is_empty(),
                    checked: false,
                    reason: hint,
                }
            }
            "splitAtTagBlocks" => GridMenuActionState {
                command: "GLOBAL_SPLIT_TAG_BLOCKS".to_owned(),
                icon_role: "split-tag-blocks".to_owned(),
                enabled: self.selected_line_count(true) > 0,
                checked: false,
                reason: String::new(),
            },
            "splitEveryN" => GridMenuActionState {
                command: "GLOBAL_SPLIT_EVERY_N".to_owned(),
                icon_role: "split-every-n".to_owned(),
                enabled: self.selected_line_count(true) > 0,
                checked: false,
                reason: String::new(),
            },
            "markCurrentFrameMenuItem" => GridMenuActionState {
                command: "GLOBAL_GRID_MARK_CURRENT_FRAME".to_owned(),
                icon_role: String::new(),
                enabled: true,
                checked: self.settings.boolean(ids::GRID_MARK_CURRENT_FRAME),
                reason: String::new(),
            },
            _ => GridMenuActionState {
                command: String::new(),
                icon_role: String::new(),
                enabled: false,
                checked: false,
                reason: String::new(),
            },
        }
    }

    pub fn insert_after(&mut self) -> bool {
        let ok = self
            .session_mut()
            .is_some_and(|s| insert_line(s, InsertWhere::After, None, None).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn duplicate_selected(&mut self) -> bool {
        let ok = self
            .session_mut()
            .is_some_and(|s| duplicate_lines(s, None, false).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn delete_selected(&mut self) -> bool {
        let ok = self.session_mut().is_some_and(|s| delete_lines(s).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn join_selected(&mut self, kind: JoinKind) -> bool {
        let ok = self
            .session_mut()
            .is_some_and(|s| join_lines(s, kind, None).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn undo(&mut self) -> bool {
        let ok = self.session_mut().is_some_and(DocumentSession::undo);
        self.sync_active_tab();
        ok
    }

    pub fn open_interpolate_dialog(&mut self) -> bool {
        if !self.menu_action("interpolateLines").enabled {
            return false;
        }
        self.interpolate_dialog = InterpolateDialogState {
            visible: true,
            options: InterpolateOptions::default(),
            plan: None,
            failure: String::new(),
        };
        self.recompute_interpolate_plan();
        true
    }

    pub fn interpolate_dialog(&self) -> &InterpolateDialogState {
        &self.interpolate_dialog
    }

    pub fn toggle_interpolate_tag(&mut self, tag_id: &str) {
        if let Some(pos) = self
            .interpolate_dialog
            .options
            .excluded
            .iter()
            .position(|id| id == tag_id)
        {
            self.interpolate_dialog.options.excluded.remove(pos);
        } else {
            self.interpolate_dialog
                .options
                .excluded
                .push(tag_id.to_owned());
        }
        self.recompute_interpolate_plan();
    }

    pub fn set_interpolate_accel(&mut self, accel: f64) {
        self.interpolate_dialog.options.accel = accel;
        self.recompute_interpolate_plan();
    }

    pub fn cancel_interpolate_dialog(&mut self) {
        self.interpolate_dialog.visible = false;
    }

    pub fn apply_interpolate_dialog(&mut self) -> bool {
        self.recompute_interpolate_plan();
        if !self.interpolate_dialog.apply_enabled() {
            return false;
        }
        let Some(plan) = self.interpolate_dialog.plan.clone() else {
            return false;
        };
        let visible = self.visible_set();
        let pred = |id: LineId| visible.contains(&id);
        let Some(session) = self.session_mut() else {
            return false;
        };
        let run = interpolate::selected_run(session, Some(&pred));
        let ok = interpolate::apply_plan(session, &run, &plan).is_ok();
        if ok {
            self.interpolate_dialog.visible = false;
            self.sync_active_tab();
        }
        ok
    }

    fn recompute_interpolate_plan(&mut self) {
        let visible = self.visible_set();
        let pred = |id: LineId| visible.contains(&id);
        let Some(session) = self.session() else {
            self.interpolate_dialog.plan = None;
            return;
        };
        let run = interpolate::selected_run(session, Some(&pred));
        self.interpolate_dialog.plan =
            interpolate::plan(&run.lines, &self.interpolate_dialog.options).ok();
    }

    pub fn split_at_tag_blocks(&mut self) -> bool {
        let mut measure = PlainMeasure;
        let ok = self.session_mut().is_some_and(|s| {
            split_by_text(
                s,
                SplitText::TagBlocks,
                &mut measure,
                &default_word_segments,
                None,
            )
            .is_ok()
        });
        self.sync_active_tab();
        ok
    }

    pub fn split_every_n(&mut self, count: i32, unit: SplitUnit) -> bool {
        let tb = LegacyTimebase::default();
        let ok = self
            .session_mut()
            .is_some_and(|s| split_every(s, &tb, count, unit, None).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn hide_selected_lines(&mut self) -> bool {
        let ok = self
            .session_mut()
            .is_some_and(|s| hide_selected_lines(s, None).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn click_hidden_mark_at_row(&mut self, proxy_row: usize) -> bool {
        if !self.model.is_filtered() {
            return false;
        }
        let target_row: isize = if proxy_row == 0 {
            -1
        } else {
            self.filter
                .source_row(proxy_row - 1)
                .map_or(-1, |s| s as isize)
        };
        let ok = self
            .session_mut()
            .is_some_and(|s| toggle_hidden_block(s, target_row).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn turn_off_filtering(&mut self) -> bool {
        let ok = self
            .session_mut()
            .is_some_and(|s| turn_off_filtering(s).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn set_style_filter(&mut self, style: &str, enabled: bool) {
        let bytes = style.as_bytes().to_vec();
        if enabled {
            if !self.filter_settings.styles.contains(&bytes) {
                self.filter_settings.styles.push(bytes);
            }
            self.filter_settings.filter_by |= hikari_grid_core::filter_by::STYLES;
        } else {
            self.filter_settings.styles.retain(|s| s != &bytes);
            if self.filter_settings.styles.is_empty() {
                self.filter_settings.filter_by &= !hikari_grid_core::filter_by::STYLES;
            }
        }
    }

    pub fn apply_filter_lines(&mut self) -> bool {
        let settings = self.filter_settings.clone();
        let ok = self
            .session_mut()
            .is_some_and(|s| filter_lines(s, &settings, None, false).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn grid_filter_text(&self) -> &str {
        self.filter.text()
    }

    pub fn set_grid_filter_text(&mut self, text: &str) {
        self.filter.set_text(&self.model, text);
        self.layout
            .recompute(&self.model, self.filter.row_count(), SCROLLBAR_ROOM);
    }

    pub fn type_grid_filter(&mut self, text: &str) {
        let mut next = self.filter.text().to_owned();
        next.push_str(text);
        self.set_grid_filter_text(&next);
    }

    pub fn press_grid_filter_escape(&mut self) {
        if self.focus != GridShellFocus::HeaderFilter {
            return;
        }
        if !self.filter.text().is_empty() {
            self.set_grid_filter_text("");
        } else {
            self.focus = GridShellFocus::Grid;
        }
    }

    pub fn press_grid_filter_enter(&mut self) -> bool {
        if self.focus != GridShellFocus::HeaderFilter {
            return false;
        }
        let first = self
            .filter
            .source_row(0)
            .and_then(|s| self.model.line_at(s));
        let Some(first_id) = first else {
            return false;
        };
        if let Some(session) = self.session_mut() {
            session.set_selection(Selection {
                active: Some(first_id),
                selected: BTreeSet::from([first_id]),
                anchor: Some(first_id),
                extent: None,
            });
        }
        self.focus = GridShellFocus::Grid;
        self.sync_active_tab();
        true
    }

    pub fn empty_state_visible(&self) -> bool {
        !self.filter.text().is_empty() && self.filter.row_count() == 0
    }

    pub fn empty_state_text(&self) -> String {
        self.tr("grid-no-lines-match-the-filter")
    }

    pub fn set_ignore_filtering_in_actions(&mut self, ignore: bool) {
        self.ignore_filtering_in_actions = ignore;
    }

    pub fn copy_lines(&mut self) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        let bytes = copy_rows(session);
        self.clipboard_text = String::from_utf8_lossy(&bytes).into_owned();
        !self.clipboard_text.is_empty()
    }

    pub fn apply_shift(&mut self, settings: &ShiftTimesSettings) -> bool {
        let visible = self.visible_set();
        let pred = |id: LineId| visible.contains(&id);
        let vis_opt: Option<&dyn Fn(LineId) -> bool> = if self.ignore_filtering_in_actions {
            None
        } else {
            Some(&pred)
        };
        let Some(session) = self.session_mut() else {
            return false;
        };
        let ok = shift_times(
            session,
            settings,
            &ShiftContext::default(),
            vis_opt,
            b"Shift",
        )
        .is_ok();
        self.sync_active_tab();
        ok
    }

    pub fn run_select_lines(
        &mut self,
        settings: &SelectLinesSettings,
    ) -> Option<SelectLinesResult> {
        let visible = self.visible_set();
        let pred = |id: LineId| visible.contains(&id);
        let vis_opt: Option<&dyn Fn(LineId) -> bool> = if self.ignore_filtering_in_actions {
            None
        } else {
            Some(&pred)
        };
        let engine = NoopRegexEngine;
        let session = self.session_mut()?;
        let res = select_lines(session, settings, &engine, vis_opt, None).ok()?;
        self.sync_active_tab();
        Some(res)
    }

    pub fn selected_line_count(&self, visible_only: bool) -> usize {
        let Some(session) = self.session() else {
            return 0;
        };
        if !visible_only {
            return session.selection().selected.len();
        }
        let visible = self.visible_set();
        session
            .selection()
            .selected
            .iter()
            .filter(|id| visible.contains(id))
            .count()
    }

    pub fn toggle_group_at_proxy_row(&mut self, proxy_row: usize) -> bool {
        let Some(src) = self.filter.source_row(proxy_row) else {
            return false;
        };
        let Some(id) = self.model.line_at(src) else {
            return false;
        };
        let ok = self
            .session_mut()
            .is_some_and(|s| toggle_group(s, id).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn open_columns_window(&mut self, copy_mode: bool) {
        self.columns_window = ColumnsWindowState {
            visible: true,
            copy_mode,
            line_count: self.selected_line_count(copy_mode),
            owner_tab: Some(self.active_tab),
        };
    }

    pub fn close_columns_window(&mut self) {
        self.columns_window.visible = false;
    }

    pub fn columns_window(&self) -> &ColumnsWindowState {
        &self.columns_window
    }

    pub fn turn_off_translation_mode(&mut self) -> bool {
        let ok = self
            .session_mut()
            .is_some_and(|s| turn_off_translation_mode(s).is_ok());
        self.sync_active_tab();
        ok
    }

    pub fn open_video_cfr(&mut self, fps: f64) {
        self.video_fps = Some(fps.max(1.0));
        self.shown_frame = Some(0);
        self.update_on_frame_marks();
    }

    pub fn show_frame_at(&mut self, frame: i64) -> bool {
        if self.video_fps.is_none() || frame < 0 {
            return false;
        }
        self.shown_frame = Some(frame);
        self.update_on_frame_marks();
        true
    }

    pub fn shown_frame(&self) -> Option<i64> {
        self.shown_frame
    }

    pub fn mark_current_frame(&self) -> bool {
        self.settings.boolean(ids::GRID_MARK_CURRENT_FRAME)
    }

    pub fn marked_on_frame_ids(&self) -> BTreeSet<LineId> {
        let mut out = BTreeSet::new();
        for proxy in 0..self.filter.row_count() {
            if let Some(src) = self.filter.source_row(proxy)
                && self.model.is_on_frame(src)
                && let Some(id) = self.model.line_at(src)
            {
                out.insert(id);
            }
        }
        out
    }

    pub fn on_frame_ticks(&self) -> Vec<f32> {
        let total = self.filter.row_count().max(1) as f32;
        let mut ticks = Vec::new();
        for proxy in 0..self.filter.row_count() {
            if let Some(src) = self.filter.source_row(proxy)
                && self.model.is_on_frame(src)
            {
                ticks.push(proxy as f32 / total);
            }
        }
        ticks
    }

    pub fn select_lines_visible_on_video(&mut self) -> bool {
        let marked = self.marked_on_frame_ids();
        let Some(&first) = marked.iter().next() else {
            return false;
        };
        if let Some(session) = self.session_mut() {
            session.set_selection(Selection {
                active: Some(first),
                selected: marked,
                anchor: Some(first),
                extent: None,
            });
            self.sync_active_tab();
            true
        } else {
            false
        }
    }

    fn update_on_frame_marks(&mut self) {
        if !self.settings.boolean(ids::GRID_MARK_CURRENT_FRAME) {
            self.model.set_lines_on_frame(&[]);
            return;
        }
        let (Some(fps), Some(frame)) = (self.video_fps, self.shown_frame) else {
            self.model.set_lines_on_frame(&[]);
            return;
        };
        let frame_us = ((frame as f64 / fps) * 1_000_000.0).round() as i64;
        let mut marks = Vec::new();
        if let Some(session) = self.session() {
            for line in session.document().lines() {
                if line.comment {
                    continue;
                }
                let start = line.start.value.microseconds();
                let end = line.end.value.microseconds();
                if frame_us >= start && frame_us < end {
                    marks.push(line.id);
                }
            }
        }
        self.model.set_lines_on_frame(&marks);
    }
}

fn column_setting_key(col: GridColumn) -> Option<&'static str> {
    match col {
        GridColumn::Number => Some("number"),
        GridColumn::Layer => Some("layer"),
        GridColumn::Start => Some("start"),
        GridColumn::End => Some("end"),
        GridColumn::Style => Some("style"),
        GridColumn::Actor => Some("actor"),
        GridColumn::MarginLeft => Some("left"),
        GridColumn::MarginRight => Some("right"),
        GridColumn::MarginVertical => Some("vertical"),
        GridColumn::Effect => Some("effect"),
        GridColumn::Cps => Some("cps"),
        GridColumn::Wraps => Some("wraps"),
        GridColumn::Text => Some("text"),
        GridColumn::Translation => Some("translation"),
    }
}

fn column_from_setting_key(key: &str) -> Option<GridColumn> {
    match key {
        "number" => Some(GridColumn::Number),
        "layer" => Some(GridColumn::Layer),
        "start" => Some(GridColumn::Start),
        "end" => Some(GridColumn::End),
        "style" => Some(GridColumn::Style),
        "actor" => Some(GridColumn::Actor),
        "left" => Some(GridColumn::MarginLeft),
        "right" => Some(GridColumn::MarginRight),
        "vertical" => Some(GridColumn::MarginVertical),
        "effect" => Some(GridColumn::Effect),
        "cps" => Some(GridColumn::Cps),
        "wraps" => Some(GridColumn::Wraps),
        "text" => Some(GridColumn::Text),
        "translation" => Some(GridColumn::Translation),
        _ => None,
    }
}

fn parse_column_widths(entries: &[String]) -> HashMap<GridColumn, f32> {
    let mut out = HashMap::new();
    for entry in entries {
        let mut parts = entry.split_whitespace();
        let (Some(key), Some(width_str)) = (parts.next(), parts.next()) else {
            continue;
        };
        if let (Some(col), Ok(width)) = (column_from_setting_key(key), width_str.parse::<f32>())
            && width.is_finite()
            && width > 0.0
        {
            out.insert(col, width);
        }
    }
    out
}

fn format_column_widths(widths: &HashMap<GridColumn, f32>) -> Vec<String> {
    let mut pairs: Vec<(&'static str, i32)> = widths
        .iter()
        .filter_map(|(&col, &w)| Some((column_setting_key(col)?, w.round() as i32)))
        .collect();
    pairs.sort_by_key(|&(k, _)| k);
    pairs.into_iter().map(|(k, w)| format!("{k} {w}")).collect()
}
