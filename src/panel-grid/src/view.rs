use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, AnchoredPositionMode, AnyView, App, AppContext as _, BorrowAppContext as _, Bounds,
    ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, IntoElement, KeyDownEvent, Keystroke, LayoutId, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Render,
    ScrollEvent, ShapedLine, SharedString, Style, Subscription, Task, TextAlign, TextRun, Window,
    anchored, deferred, div, fill, outline, point, prelude::*, px, relative, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::core::{LivePoliteness, ViewportWindow};
use hikari_a11y::{
    AnnouncementHost, AnnouncementHostHandle, TableA11yAction, VirtualTableA11yState,
    attach_virtual_table_a11y,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockToolbarRoom, Panel, PanelEvent};
use hikari_document::{CommandRefusal, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_grid_core::{
    ComparisonKind, CurrentMisspell, FilterPredicate, FoldState as GridFoldState, GridColumn,
    GridSelection, GridTagsMode, HiddenBlockKind, LegacyTimebase, LineComparison, LineFilterModel,
    LineTableModel, MadeRow, MarkColour, MinimapExternalMarks, OriginalColumns, PasteConversion,
    ReviewMark, ReviewState, RowKind, RowMarkKind as ShownMark, ShowOnly, ShownRow,
    SourceControlMark, SourceKind, column, copy_columns, filter_by, grow_prefix_end,
    initial_prefix_end, label_slot, line_state, paste_columns, prefix_target_width,
};
use hikari_hss_generate::uses_chance;
use hikari_hss_session::{HssBinding, is_split_group, move_together};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_seams::{EditorField, ProblemSeverity, RowMarkKind, TextOffsetSpace};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    ActiveDocumentChanged, CommandAvailability, CommandError, CommandRegistry, CommandVia,
    ContextMenuSpec, CurrentMisspellGlobal, DocumentSessionChanged, DocumentSessionEntity,
    EditorFocusHandle, EmptyStateView, GRID_AI_SUBMENU, GeneratedLinesChanged, GeneratedLinesStore,
    HotkeyWindow, I18nEntity, InlineAiHandle, KeymapHandle, LineJump, LineJumpGlobal,
    LinesToReviewHandle, LocaleChanged, ManualInputSurface, MediaSessionChanged,
    MediaSessionEntity, MediaSessionHandle, MenuContributions, PanelDescriptor, PanelRegistration,
    ProblemsChanged, ProblemsHandle, QuickActionContext, QuickActionsHandle, SHOW_GENERATED_LINES,
    SearchHitsGlobal, ServiceRegistryGlobal, SettingsChanged, SettingsEntity, SettingsHandle,
    ShellPreferences, ShowFocusedContextMenu, ShownLines, SlowLinesChanged, SlowLinesStore,
    WindowDocumentChanged, WindowSpelling, WorkspaceHandle, active_theme,
    controls::{ControlColours, TextField, ToolButton, rgba, tooltip_body},
    generated_lines, hotkey_id_of, hotkey_window_of, note_command_use, note_manual_user_input,
    shell_window_of, show_context_menu, shown_lines_changed, shows_generated_lines,
    slow_line_choices, slow_line_menu, slow_sources, status_bar_in, unseen_generated_sources,
    window_spell_checker,
};
use hikari_subtitle::{Line, LineId};
use hikari_theme::{Colour, ResolvedTheme, ThemeMetrics, UiFont, points_to_px};
use hikari_tools::subtitle_comparison::{LEGACY_TEXT_UNITS, marked_run};
use hikari_video::timing::lines_shown_on_video;
use serde_json::{Value, json};

use crate::a11y::{
    GridA11yStrings, GridTableSource, column_from_a11y_key, format_grid_panel_description,
    format_selection_announcement, with_bundled_i18n,
};

use crate::added_words::added_words;
use crate::cache::{
    DEFAULT_SHAPE_CACHE_CAPACITY, DEFAULT_TEXT_SHAPE_CACHE_CAPACITY, ElidedKey, ShapeCache,
    ShapeKey, TextShapeCache,
};
use crate::colors::{
    GridPalette, collect_gutter_row_marks, colour_to_hsla, comparison_background, number_label_ink,
    rgb_to_colour, rgb_to_hsla, spell_marks_adapter,
};
use crate::commands::{RowNotes, active_grid, active_window};
use crate::comparison_source::{GridComparisonTables, grid_comparison};
use crate::context_menu::{
    self, GeneratedMenu, GeneratorKind, GridMenuToggles, KEEP_AI_CHANGE, LINE_HISTORY,
    OPEN_INCLUDE, OPEN_REVIEW_THREAD, PASTE_EFFECT, TURN_INTO_NOTE, grid_group_menu, grid_row_menu,
    open_include_row,
};
use crate::folds::{
    GridToggleRequested, GroupCountPill, RowLabels, paint_block_mark, paint_fold_arrow,
    paint_folded_edges, paint_group_chevron, paint_group_number_rail, paint_group_text_guides,
    shown_text,
};
use crate::geometry::{
    ColumnLayout, GROUP_INDENT, GridGeometry, MINIMAP_EDGE_MARK, SCROLLBAR_ROOM,
    default_column_width, filter_field_width, grid_row_height, text_indent,
};
use crate::group_description::GroupDescriptionEdit;
use crate::hss_rows::{same_source_rows, source_rows, typed_syllables};
use crate::karaoke_strip::{KARAOKE_ICON, KaraokeStrip, StripCache, paint_source_glyph};
use crate::line_details::{
    CHIP_MAX_WIDTH, CHIP_PADDING, DetailsTicks, chip_button, chips, filter_of, remember_show_only,
    remembered_show_only,
};
use crate::made_rows::{
    BakeFor, MadeLabel, MadeRuns, RowLook, ask_to_bake, asks_to_bake, changes_made_line,
    run_after_press, tool_command, tool_icon,
};
use crate::minimap::{MinimapState, ScrollbarMode};
use crate::run_marks::unplaced_runs_rule;
use crate::selection_facts::{SelectionFact, SelectionFacts, ShownLinesVersion};
use crate::settings::{
    GridFilterChanged, GridPreferences, SplitEveryPreference, format_column_widths,
    format_split_every, touches_filter_setting,
};
use crate::tab_scroll::{GridTopRow, grid_scroll_position, record_grid_scroll_position};
use crate::wheel::wheel_rows_distance;

pub const PANEL_GRID: &str = "grid";
const REVIEW_FILL_ALPHA: u8 = 56;

/// The row number the pointer is on, and what is known about its Line.
struct Rest {
    line: LineId,
    note: Option<SharedString>,
    _asking: Task<()>,
}

impl Rest {
    fn begin(line: LineId, (x, y): (f32, f32), cx: &mut Context<GridView>) -> Self {
        let asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST_BEFORE_NOTE).await;
            let asked = cx.update(|cx| {
                let notes = cx.try_global::<RowNotes>().copied()?;
                Some((notes.0)(line, cx))
            });
            let Some(asked) = asked else {
                return;
            };
            let note = asked.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(rest) = this.rest.as_mut().filter(|rest| rest.line == line) {
                    rest.note = note;
                    this.update_hover(x, y, cx);
                }
            });
        });
        Self {
            line,
            note: None,
            _asking: asking,
        }
    }
}

const REST_BEFORE_NOTE: Duration = Duration::from_millis(600);
const PLAYING_FRAME_MARKS_INTERVAL: Duration = Duration::from_millis(100);
pub(crate) const CELL_PAD_X: f32 = 4.0;
const WEDGE_WIDTH: f32 = 8.0;
const WEDGE_HEIGHT: f32 = 6.0;
const HOVER_TOOLTIP_GAP: f32 = 2.0;
const KEYBOARD_MENU_INSET: f32 = 12.0;
const HEADER_TOOLS_GAP: f32 = 8.0;
const HEADER_SWITCH_SIDE: f32 = 22.0;
const CHAR_WIDTH_ESTIMATE: f32 = 7.5;
// MUST KILL: a typical font's underline position, because gpui keeps the real one private
const UNDERLINE_OFFSET_EM: f32 = 0.1;

/// Click or double-click event emitted by [`GridView`] on a subtitle row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridClickEvent {
    pub line_id: LineId,
    pub modifiers: Modifiers,
    pub in_end_column: bool,
    pub double_click: bool,
}

/// Active-line request emitted by [`GridView`] on keyboard navigation, accessibility focus,
/// or fallback when filtering hides the active line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridActiveLineEvent {
    pub line_id: LineId,
    pub fallback: bool,
}

/// The grid body's least dock size changed because its row height did; it holds
/// [`GridView::min_body_size`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridMinBodySizeChanged(pub gpui::Size<Pixels>);

#[derive(Debug, Clone, Copy)]
struct ColumnResizeDrag {
    vis_col: usize,
    press_x: f32,
    start_width: f32,
}

/// Fluent message ID for a grid column's heading (`None` for the `#` index symbol).
pub const fn column_header_ftl(
    col: GridColumn,
    original_text_heading: bool,
) -> Option<&'static str> {
    match col {
        GridColumn::Number => None,
        GridColumn::Layer => Some("grid-l"),
        GridColumn::Start => Some("grid-start"),
        GridColumn::End => Some("grid-end"),
        GridColumn::Style => Some("grid-style"),
        GridColumn::Actor => Some("grid-actor"),
        GridColumn::Speaker => Some("grid-speaker"),
        GridColumn::MarginLeft => Some("grid-left"),
        GridColumn::MarginRight => Some("grid-right"),
        GridColumn::MarginVertical => Some("grid-vert"),
        GridColumn::Effect => Some("grid-effect"),
        GridColumn::Status => Some("grid-status"),
        GridColumn::Cps => Some("grid-cps"),
        GridColumn::Wraps => Some("grid-wraps"),
        GridColumn::Text => Some(if original_text_heading {
            "grid-original-text"
        } else {
            "grid-text-de40cea7"
        }),
        GridColumn::Translation => Some("grid-translation"),
    }
}

/// Fluent message ID for an abbreviated grid column's hover tooltip.
pub const fn column_tooltip_ftl(col: GridColumn) -> Option<&'static str> {
    match col {
        GridColumn::Layer => Some("grid-layer"),
        GridColumn::MarginLeft => Some("grid-left-margin"),
        GridColumn::MarginRight => Some("grid-right-margin"),
        GridColumn::MarginVertical => Some("grid-vertical-margin"),
        GridColumn::Cps => Some("grid-characters-per-second"),
        GridColumn::Wraps => Some("grid-line-wraps"),
        _ => None,
    }
}

/// Core custom-GPUI-Element subtitle grid view backed by `hikari-grid-core`.
pub struct GridView {
    pub model: LineTableModel,
    pub filter: LineFilterModel,
    pub layout: ColumnLayout,
    _program_font_sub: Subscription,
    pub minimap: MinimapState,
    pub cache: ShapeCache,
    text_shape_cache: TextShapeCache,
    empty_line: Arc<ShapedLine>,
    pub(crate) made: MadeRuns,
    selection_facts: SelectionFacts,
    strips: StripCache,
    pub(crate) elided_cache: ShapeCache<ElidedKey>,
    ellipsis_widths: [Option<f32>; 4],
    row_cache_epoch: u64,
    prepared_rows_key: Option<PreparedRowsKey>,
    prepared_rows: Vec<(usize, Arc<PreparedRow>)>,
    prepared_rows_reused: u64,
    prepared_rows_built: u64,
    layout_cache_key: Option<LayoutCacheKey>,
    header_cells_cache: Vec<Arc<ShapedLine>>,
    header_cells_widths: Vec<f32>,
    header_cells_key: (u64, Option<(u64, bool)>, Vec<GridColumn>),
    has_document: bool,
    has_review_marks: bool,
    pub(crate) focus_handle: FocusHandle,
    current_column: usize,
    current_column_kind: GridColumn,
    resizing: Option<ColumnResizeDrag>,
    dragging_rows: bool,
    scroll_handle_grab: Option<f32>,
    origin: Point<Pixels>,
    hover_tooltip: String,
    hover_tooltip_cell: Option<Bounds<Pixels>>,
    hovered_group: Option<LineId>,
    rest: Option<Rest>,
    last_painted_rows: usize,
    paint_count: u64,
    last_prepaint_ms: f64,
    last_paint_ms: f64,
    frame_gen: u64,
    shaped_look: Option<ShapedLook>,
    theme_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    _i18n_sub: Option<Subscription>,
    header_texts: [SharedString; GridColumn::COUNT],
    header_tooltips: [Option<SharedString>; GridColumn::COUNT],
    pub(crate) drawing_word: SharedString,
    header_i18n_state: Option<(u64, bool)>,
    header_cache: Vec<Arc<ShapedLine>>,
    header_cache_key: (u64, Option<(u64, bool)>, Vec<GridColumn>),
    fitted_widths_key: Option<ColumnFitKey>,
    pub(crate) row_labels: RowLabels,
    own_menus: bool,
    muted_number_and_times: bool,
    a11y_state: Entity<VirtualTableA11yState>,
    a11y_strings: Option<GridA11yStrings>,
    pub(crate) group_description: Option<GroupDescriptionEdit>,
    announcements: Option<Entity<AnnouncementHost>>,
    prefs: GridPreferences,
    original_columns: OriginalColumns,
    show_only: ShowOnly,
    pub(crate) last_doc: Option<SubtitleDocument>,
    settings: Option<Entity<SettingsEntity>>,
    window: WindowId,
    _settings_sub: Option<Subscription>,
    settings_managed: bool,
    syncing_settings: bool,
    pending_self_writes: usize,
    ai_active_lines: HashSet<LineId>,
    ai_active_label: Option<SharedString>,
}

impl EventEmitter<GridClickEvent> for GridView {}
impl EventEmitter<GridActiveLineEvent> for GridView {}
impl EventEmitter<GridToggleRequested> for GridView {}
impl EventEmitter<GridFilterChanged> for GridView {}
impl EventEmitter<GridMinBodySizeChanged> for GridView {}

impl GridView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let a11y_state = cx.new(|_| VirtualTableA11yState::new());
        let model = LineTableModel::new();
        let mut filter = LineFilterModel::new();
        filter.set_predicate(&model, Some(filter_of(ShowOnly::default())));
        let header_texts =
            std::array::from_fn(|idx| SharedString::from(model.header_text(GridColumn::ALL[idx])));
        let header_tooltips = std::array::from_fn(|idx| {
            model
                .header_tooltip(GridColumn::ALL[idx])
                .map(SharedString::from)
        });
        Self {
            model,
            filter,
            layout: ColumnLayout::new(grid_row_height(cx)),
            _program_font_sub: cx.observe_global::<UiFont>(Self::follow_program_font),
            minimap: MinimapState::new(),
            cache: ShapeCache::new(DEFAULT_SHAPE_CACHE_CAPACITY),
            text_shape_cache: TextShapeCache::new(DEFAULT_TEXT_SHAPE_CACHE_CAPACITY),
            empty_line: Arc::new(ShapedLine::default()),
            made: MadeRuns::default(),
            selection_facts: SelectionFacts::default(),
            strips: StripCache::default(),
            elided_cache: ShapeCache::new(DEFAULT_SHAPE_CACHE_CAPACITY),
            ellipsis_widths: [None; 4],
            row_cache_epoch: 0,
            prepared_rows_key: None,
            prepared_rows: Vec::new(),
            prepared_rows_reused: 0,
            prepared_rows_built: 0,
            layout_cache_key: None,
            header_cells_cache: Vec::new(),
            header_cells_widths: Vec::new(),
            header_cells_key: (0, None, Vec::new()),
            has_document: false,
            has_review_marks: false,
            focus_handle: cx.focus_handle().tab_stop(true),
            current_column: 0,
            current_column_kind: GridColumn::Text,
            resizing: None,
            dragging_rows: false,
            scroll_handle_grab: None,
            origin: point(px(0.0), px(0.0)),
            hover_tooltip: String::new(),
            hover_tooltip_cell: None,
            hovered_group: None,
            rest: None,
            last_painted_rows: 0,
            paint_count: 0,
            last_prepaint_ms: 0.0,
            last_paint_ms: 0.0,
            frame_gen: 1,
            shaped_look: None,
            theme_gen: 0,
            i18n: None,
            _i18n_sub: None,
            header_texts,
            header_tooltips,
            drawing_word: SharedString::default(),
            header_i18n_state: None,
            header_cache: Vec::new(),
            header_cache_key: (0, None, Vec::new()),
            fitted_widths_key: None,
            row_labels: RowLabels::default(),
            own_menus: true,
            muted_number_and_times: false,
            a11y_state,
            a11y_strings: None,
            group_description: None,
            announcements: None,
            prefs: GridPreferences::default(),
            show_only: ShowOnly::default(),
            original_columns: OriginalColumns::new(),
            last_doc: None,
            settings: None,
            window: WindowId(0),
            _settings_sub: None,
            settings_managed: false,
            syncing_settings: false,
            pending_self_writes: 0,
            ai_active_lines: HashSet::new(),
            ai_active_label: None,
        }
    }

    /// Sets the rows highlighted by Follow AI; returns `false` without invalidating if unchanged.
    pub fn set_ai_active_lines(
        &mut self,
        lines: HashSet<LineId>,
        label: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ai_active_lines == lines && self.ai_active_label == label {
            return false;
        }
        self.ai_active_lines = lines;
        self.ai_active_label = label;
        self.invalidate_prepared_rows();
        cx.notify();
        true
    }

    /// Clears any Follow AI row highlights; no-op when already empty.
    pub fn clear_ai_active_lines(&mut self, cx: &mut Context<Self>) -> bool {
        self.set_ai_active_lines(HashSet::new(), None, cx)
    }

    pub fn ai_active_lines(&self) -> &HashSet<LineId> {
        &self.ai_active_lines
    }

    pub fn ai_active_label(&self) -> Option<&SharedString> {
        self.ai_active_label.as_ref()
    }

    /// Binds live [`SettingsEntity`] updates for `window`, syncing immediately and on every [`SettingsChanged`].
    pub fn bind_settings(
        &mut self,
        settings: Entity<SettingsEntity>,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        self.window = window;
        let snapshot = settings.read(cx);
        let initial = GridPreferences::from_settings(snapshot, window);
        self.apply_preferences(initial, false, cx);
        let sub = cx.subscribe(&settings, move |this, entity, ev: &SettingsChanged, cx| {
            if this.pending_self_writes > 0 && !ev.full_reload {
                this.pending_self_writes = this.pending_self_writes.saturating_sub(1);
                return;
            }
            if ev.is_only_about("audio.") {
                return;
            }
            let next = GridPreferences::from_settings(entity.read(cx), window);
            let filter_event = if ev.full_reload {
                this.prefs.filter_differs(&next)
            } else {
                touches_filter_setting(&ev.changed_ids) || this.prefs.filter_differs(&next)
            };
            this.apply_preferences(next, filter_event, cx);
        });
        self.settings = Some(settings);
        self._settings_sub = Some(sub);
    }

    /// Applies all live Grid settings from `settings` for `window` into the model, layout, and cache.
    pub fn sync_from_settings(
        &mut self,
        settings: &SettingsEntity,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        let next = GridPreferences::from_settings(settings, window);
        let emit_filter = self.prefs.filter_differs(&next);
        self.apply_preferences(next, emit_filter, cx);
    }

    pub fn set_frame_timebase(&mut self, frames: Option<LegacyTimebase>, cx: &mut Context<Self>) {
        if self.model.set_frame_timebase(frames) {
            self.clear_shaped_lines();
            cx.notify();
        }
    }

    pub fn sync_frame_timebase(&mut self, cx: &mut Context<Self>) {
        let frames = self
            .prefs
            .show_frames
            .then(|| crate::commands::timebase(cx));
        self.set_frame_timebase(frames, cx);
    }

    fn apply_preferences(
        &mut self,
        next: GridPreferences,
        emit_filter: bool,
        cx: &mut Context<Self>,
    ) {
        if self.syncing_settings {
            return;
        }
        let was_managed = self.settings_managed;
        self.settings_managed = true;
        self.syncing_settings = true;
        let prev = std::mem::replace(&mut self.prefs, next);
        let display_changed = prev.display_differs(&self.prefs);

        let was_folding = self.model.fold_generated();
        self.apply_model_preferences();
        if !was_folding {
            self.select_folded_whole(None, cx);
        }
        if !was_managed || prev.column_widths != self.prefs.column_widths {
            self.layout
                .load_saved_widths(self.prefs.parsed_column_widths());
        }
        if let Some(doc) = &self.last_doc {
            self.original_columns
                .setting_changed(doc, self.prefs.show_original);
            self.model.set_show_original(self.original_columns.shown());
        }
        if !self.prefs.mark_current_frame {
            self.set_lines_on_frame(&[], cx);
        }
        if !was_managed || prev.show_frames != self.prefs.show_frames {
            let frames = self
                .prefs
                .show_frames
                .then(|| crate::commands::timebase(cx));
            if self.model.set_frame_timebase(frames) {
                self.clear_shaped_lines();
            }
        }
        self.sync_i18n_headers(cx);

        if display_changed {
            self.clear_shaped_lines();
        }
        self.sync_from_model(cx);
        if emit_filter {
            cx.emit(GridFilterChanged);
        }
        self.syncing_settings = false;
    }

    fn apply_model_preferences(&mut self) {
        self.model.set_hidden_columns(self.prefs.hide_columns);
        self.model
            .set_auto_hide_columns(self.prefs.auto_hide_columns);
        self.model.set_fold_generated(self.prefs.fold_generated);
        self.model
            .set_tags_mode(self.prefs.tags_mode, self.prefs.tags_swap_character.clone());
        self.model.set_reading_limits(self.prefs.reading_limits());
        self.model.set_count_spaces_and_punctuation(
            self.prefs.calc_spaces_and_punctuation_for_cps,
            self.prefs.calc_spaces_and_punctuation_for_wraps,
        );
    }

    fn sync_i18n_headers(&mut self, cx: &App) {
        if let Some(i18n) = self.i18n.clone() {
            let guard = i18n.read(cx);
            let i18n_gen = guard.generation();
            self.refresh_headers_from_i18n(guard.runtime(), i18n_gen);
        }
    }

    pub fn preferences(&self) -> &GridPreferences {
        &self.prefs
    }

    pub fn filter_inverted(&self) -> bool {
        self.prefs.filter_inverted
    }

    pub fn add_to_filter(&self) -> bool {
        self.prefs.add_to_filter
    }

    pub fn filter_after_load(&self) -> bool {
        self.prefs.filter_after_load
    }

    pub fn ignore_filtering(&self) -> bool {
        self.prefs.ignore_filtering
    }

    pub fn filter_styles(&self) -> &[String] {
        &self.prefs.filter_styles
    }

    pub fn filter_by(&self) -> u32 {
        self.prefs.filter_by
    }

    pub fn align_to_video_frame(&self) -> bool {
        self.prefs.align_to_video_frame
    }

    pub fn auto_select_lines_from_last_tab(&self) -> bool {
        self.prefs.auto_select_lines_from_last_tab
    }

    pub fn load_sorted_subs(&self) -> bool {
        self.prefs.load_sorted_subs
    }

    pub fn dont_center_active_line(&self) -> bool {
        self.prefs.dont_center_active_line
    }

    pub fn split_every_preference(&self) -> SplitEveryPreference {
        self.prefs.split_every
    }

    pub fn remember_split_every(&mut self, pref: SplitEveryPreference, cx: &mut Context<Self>) {
        self.prefs.split_every = pref;
        self.store_setting(
            ids::GRID_SPLIT_EVERY,
            SettingValue::Text(format_split_every(pref)),
            cx,
        );
        cx.notify();
    }

    pub fn remember_copy_columns(
        &mut self,
        columns: u32,
        tag_names: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.remember_clipboard_columns(false, columns, tag_names, cx);
    }

    pub fn remember_paste_columns(
        &mut self,
        columns: u32,
        tag_names: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.remember_clipboard_columns(true, columns, tag_names, cx);
    }

    fn remember_clipboard_columns(
        &mut self,
        paste: bool,
        columns: u32,
        tag_names: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let base = columns & !column::TAGS;
        let tags = columns & column::TAGS;
        if paste {
            self.prefs.paste_columns = base;
            self.prefs.paste_column_tags = tags;
        } else {
            self.prefs.copy_columns = base;
            self.prefs.copy_column_tags = tags;
        }
        let mut batch = vec![
            (
                if paste {
                    ids::GRID_PASTE_COLUMNS
                } else {
                    ids::GRID_COPY_COLUMNS
                },
                SettingValue::Int(i64::from(base)),
            ),
            (
                if paste {
                    ids::GRID_PASTE_COLUMN_TAGS
                } else {
                    ids::GRID_COPY_COLUMN_TAGS
                },
                SettingValue::Int(i64::from(tags)),
            ),
        ];
        if (columns & column::NAMED_TAGS) != 0
            && let Some(names) = tag_names
        {
            self.prefs.column_tag_names = names.to_owned();
            batch.push((
                ids::GRID_COLUMN_TAG_NAMES,
                SettingValue::Text(names.to_owned()),
            ));
        }
        self.store_settings_batch(batch, cx);
        cx.notify();
    }

    pub fn copy_selected_columns(&self, session: &DocumentSession) -> Vec<u8> {
        let tags = self.prefs.parsed_column_tag_names();
        copy_columns(session, self.prefs.effective_copy_columns(), &tags)
    }

    pub fn paste_selected_columns(
        &self,
        session: &mut DocumentSession,
        text: &[u8],
        conversion: &PasteConversion,
    ) -> Result<(), CommandRefusal> {
        let tags = self.prefs.parsed_column_tag_names();
        paste_columns(
            session,
            text,
            self.prefs.effective_paste_columns(),
            None,
            conversion,
            &tags,
        )
    }

    pub fn reset_column_widths(&mut self, cx: &mut Context<Self>) {
        self.layout.load_saved_widths(HashMap::new());
        self.recompute_layout();
        self.persist_column_widths(cx);
        cx.notify();
    }

    fn persist_column_widths(&mut self, cx: &mut Context<Self>) {
        let entries = format_column_widths(self.layout.saved_widths());
        if self.prefs.column_widths == entries {
            return;
        }
        self.prefs.column_widths = entries.clone();
        self.store_setting(ids::GRID_COLUMN_WIDTHS, SettingValue::List(entries), cx);
    }

    fn store_setting(&mut self, id: &'static str, value: SettingValue, cx: &mut Context<Self>) {
        if let Some(settings) = self.settings.clone() {
            let prev = self.pending_self_writes;
            self.pending_self_writes += 1;
            let res = settings.update(cx, |s, cx| s.set(id, value, cx));
            if res.is_err() && self.pending_self_writes > prev {
                self.pending_self_writes = self.pending_self_writes.saturating_sub(1);
            }
        }
    }

    fn store_settings_batch(
        &mut self,
        updates: Vec<(&'static str, SettingValue)>,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = self.settings.clone() {
            let prev = self.pending_self_writes;
            self.pending_self_writes += 1;
            let res = settings.update(cx, |s, cx| s.apply_batch(updates, cx));
            if res.is_err() && self.pending_self_writes > prev {
                self.pending_self_writes = self.pending_self_writes.saturating_sub(1);
            }
        }
    }

    pub fn set_filter_inverted(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.filter_inverted = on;
        self.store_setting(ids::GRID_FILTER_INVERTED, SettingValue::Bool(on), cx);
        cx.emit(GridFilterChanged);
        cx.notify();
    }

    pub fn set_add_to_filter(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.add_to_filter = on;
        self.store_setting(ids::GRID_ADD_TO_FILTER, SettingValue::Bool(on), cx);
        cx.emit(GridFilterChanged);
        cx.notify();
    }

    pub fn set_filter_after_load(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.filter_after_load = on;
        self.store_setting(ids::GRID_FILTER_AFTER_LOAD, SettingValue::Bool(on), cx);
        cx.emit(GridFilterChanged);
        cx.notify();
    }

    pub fn set_ignore_filtering(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.ignore_filtering = on;
        self.store_setting(ids::GRID_IGNORE_FILTERING, SettingValue::Bool(on), cx);
        cx.emit(GridFilterChanged);
        cx.notify();
    }

    pub fn toggle_ignore_filtering(&mut self, cx: &mut Context<Self>) -> bool {
        let next = !self.prefs.ignore_filtering;
        self.set_ignore_filtering(next, cx);
        next
    }

    pub fn set_filter_by(&mut self, bit: u32, on: bool, cx: &mut Context<Self>) {
        if on {
            self.prefs.filter_by |= bit;
        } else {
            self.prefs.filter_by &= !bit;
        }
        let next = self.prefs.filter_by;
        self.store_setting(ids::GRID_FILTER_BY, SettingValue::Int(i64::from(next)), cx);
        cx.emit(GridFilterChanged);
        cx.notify();
    }

    pub fn set_filter_style(&mut self, style: &str, on: bool, cx: &mut Context<Self>) {
        self.prefs.filter_styles.retain(|s| s != style);
        if on {
            self.prefs.filter_styles.push(style.to_owned());
        }
        if self.prefs.filter_styles.is_empty() {
            self.prefs.filter_by &= !filter_by::STYLES;
        } else {
            self.prefs.filter_by |= filter_by::STYLES;
        }
        self.store_settings_batch(
            vec![
                (
                    ids::GRID_FILTER_STYLES,
                    SettingValue::List(self.prefs.filter_styles.clone()),
                ),
                (
                    ids::GRID_FILTER_BY,
                    SettingValue::Int(i64::from(self.prefs.filter_by)),
                ),
            ],
            cx,
        );
        cx.emit(GridFilterChanged);
        cx.notify();
    }

    pub fn toggle_column(&mut self, bit: u32, cx: &mut Context<Self>) {
        let next = self.model.hidden_columns() ^ bit;
        self.prefs.hide_columns = next;
        self.store_setting(
            ids::GRID_HIDE_COLUMNS,
            SettingValue::Int(i64::from(next)),
            cx,
        );
        self.set_hidden_columns(next, cx);
    }

    /// With `false`, right-click and the menu key leave the menu to the parent view, as an embedded read-only grid needs.
    pub fn set_own_menus(&mut self, on: bool) {
        self.own_menus = on;
    }

    /// Draws the number and time columns in the small fixed-width font, and the times muted.
    pub fn set_muted_number_and_times(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.muted_number_and_times != on {
            self.muted_number_and_times = on;
            self.clear_shaped_lines();
            cx.notify();
        }
    }

    /// Applies a deliberate switch of Translation mode, which `observe` can't tell from an undo.
    pub fn update_original_columns(
        &mut self,
        after: &SubtitleDocument,
        change: impl FnOnce(&mut OriginalColumns, &SubtitleDocument, bool),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.original_columns, after, self.prefs.show_original);
        self.model.set_show_original(self.original_columns.shown());
        self.recompute_layout();
        cx.notify();
    }

    /// Forgets what was opened or shown for the Document before, for one that takes its place.
    pub fn start_document(&mut self) {
        self.original_columns = OriginalColumns::new();
        self.model.fold_all_karaoke_blocks();
        self.forget_made_runs();
    }

    pub fn set_i18n(&mut self, i18n: Entity<I18nEntity>, cx: &mut Context<Self>) {
        let i18n_gen = i18n.read(cx).generation();
        self.refresh_headers_from_i18n(i18n.read(cx).runtime(), i18n_gen);
        let sub = cx.subscribe(&i18n, |this, entity, _: &LocaleChanged, cx| {
            let next_gen = entity.read(cx).generation();
            this.a11y_strings = None;
            this.refresh_headers_from_i18n(entity.read(cx).runtime(), next_gen);
            cx.notify();
        });
        self.i18n = Some(i18n);
        self._i18n_sub = Some(sub);
        self.a11y_strings = None;
        cx.notify();
    }

    pub fn set_announcements(&mut self, host: Entity<AnnouncementHost>) {
        self.announcements = Some(host);
    }

    pub fn a11y_state(&self) -> &Entity<VirtualTableA11yState> {
        &self.a11y_state
    }

    pub fn has_a11y_strings(&self) -> bool {
        self.a11y_strings.is_some()
    }

    pub(crate) fn origin_point(&self) -> Point<Pixels> {
        self.origin
    }

    fn original_text_heading(&self) -> bool {
        self.model.header_text(GridColumn::Text) == "Original text"
    }

    pub fn refresh_headers_from_i18n(&mut self, i18n: &I18n, i18n_gen: u64) {
        let orig_heading = self.original_text_heading();
        if self.header_i18n_state == Some((i18n_gen, orig_heading)) {
            return;
        }
        for col in GridColumn::ALL {
            let idx = col as usize;
            self.header_texts[idx] = match column_header_ftl(col, orig_heading) {
                Some(id) => SharedString::from(i18n.get(id).into_owned()),
                None => SharedString::from(self.model.header_text(col)),
            };
            self.header_tooltips[idx] =
                column_tooltip_ftl(col).map(|id| SharedString::from(i18n.get(id).into_owned()));
        }
        self.drawing_word = i18n.get("grid-drawing").into_owned().into();
        if self
            .header_i18n_state
            .is_some_and(|(shown_gen, _)| shown_gen != i18n_gen)
        {
            self.row_labels.clear();
            self.made.forget_words();
            self.clear_shaped_lines();
        }
        self.header_i18n_state = Some((i18n_gen, orig_heading));
        self.header_cache_key.1 = None;
    }

    pub fn header_text_for(&self, col: GridColumn) -> &str {
        if self.header_i18n_state.is_some() {
            self.header_texts[col as usize].as_ref()
        } else {
            self.model.header_text(col)
        }
    }

    pub fn header_tooltip_for(&self, col: GridColumn) -> Option<&str> {
        if self.header_i18n_state.is_some() {
            self.header_tooltips[col as usize].as_deref()
        } else {
            self.model.header_tooltip(col)
        }
    }

    pub fn has_document(&self) -> bool {
        self.has_document
    }

    pub fn geometry(&self) -> GridGeometry {
        self.layout.geometry
    }

    pub fn row_height(&self) -> f32 {
        self.layout.geometry.row_height
    }

    fn follow_program_font(&mut self, cx: &mut Context<Self>) {
        let height = grid_row_height(cx);
        if self.row_height() != height {
            self.layout.geometry = GridGeometry::new(height, height);
            self.recompute_layout();
            cx.emit(GridMinBodySizeChanged(self.min_body_size()));
        }
        cx.notify();
    }

    /// Least body size for the dock: three rows tall (the header counts as one), 240 px wide.
    pub fn min_body_size(&self) -> gpui::Size<Pixels> {
        size(px(240.0), px((self.row_height() * 3.0).ceil()))
    }

    pub fn row_count(&self) -> usize {
        self.filter.row_count()
    }

    pub fn column_count(&self) -> usize {
        self.layout.column_count()
    }

    pub fn column_title(&self, vis_col: usize) -> &str {
        self.layout
            .column(vis_col)
            .map_or("", |col| self.header_text_for(col))
    }

    pub fn text_column(&self) -> Option<usize> {
        self.layout.text_column_index()
    }

    pub fn current_column(&self) -> usize {
        self.current_column
    }

    pub fn content_x(&self) -> f32 {
        self.layout.content_x
    }

    pub fn content_y(&self) -> f32 {
        self.layout.content_y
    }

    pub fn content_width(&self) -> f32 {
        self.layout.content_width()
    }

    pub fn content_height(&self) -> f32 {
        self.layout.content_height(self.row_count())
    }

    pub fn viewport_width(&self) -> f32 {
        self.layout.viewport_width()
    }

    pub fn viewport_height(&self) -> f32 {
        self.layout.viewport_height()
    }

    pub fn vertical_scrollbar_shown(&self) -> bool {
        self.layout.vertical_scrollbar_shown()
    }

    pub fn horizontal_scrollbar_shown(&self) -> bool {
        self.layout.horizontal_scrollbar_shown()
    }

    pub fn last_painted_row_count(&self) -> usize {
        self.last_painted_rows
    }

    pub fn shaped_cell_count(&self) -> u64 {
        self.cache.misses + self.text_shape_cache.misses
    }

    pub fn paint_count(&self) -> u64 {
        self.paint_count
    }

    pub(crate) fn invalidate_prepared_rows(&mut self) {
        self.row_cache_epoch = self.row_cache_epoch.wrapping_add(1);
    }

    fn clear_shaped_lines(&mut self) {
        self.cache.clear();
        self.text_shape_cache.clear();
        self.elided_cache.clear();
        self.ellipsis_widths = [None; 4];
        self.invalidate_prepared_rows();
    }

    pub fn last_prepaint_ms(&self) -> f64 {
        self.last_prepaint_ms
    }

    pub fn last_paint_ms(&self) -> f64 {
        self.last_paint_ms
    }

    pub fn hover_tooltip(&self) -> &str {
        &self.hover_tooltip
    }

    pub fn hover_tooltip_cell(&self) -> Option<Bounds<Pixels>> {
        self.hover_tooltip_cell
    }

    pub fn set_scrollbar_mode(&mut self, mode: ScrollbarMode, cx: &mut Context<Self>) {
        if self.minimap.mode != mode {
            self.minimap.mode = mode;
            self.recompute_layout();
            cx.notify();
        }
    }

    pub fn set_size(&mut self, width: f32, height: f32) {
        let prev_height = self.layout.total_size.height;
        let active_was_visible = self.is_active_row_visible();
        self.layout.total_size = size(width.max(1.0), height.max(1.0));
        self.recompute_layout();
        if height < prev_height
            && active_was_visible
            && let Some(active) = self.current_row()
        {
            self.layout.ensure_row_visible(active, self.row_count());
        }
    }

    pub fn set_content_x(&mut self, x: f32) {
        self.layout.set_content_x(x);
    }

    pub fn set_content_y(&mut self, y: f32) {
        self.layout.set_content_y(y, self.row_count());
    }

    pub fn row_at(&self, y: f32) -> Option<usize> {
        self.layout
            .geometry
            .row_at(y, self.layout.content_y, self.row_count())
    }

    pub fn column_at(&self, x: f32) -> Option<usize> {
        self.layout.column_at(x)
    }

    pub fn cell_rect(&self, proxy_row: usize, vis_col: usize) -> Bounds<Pixels> {
        self.layout.cell_rect(proxy_row, vis_col)
    }

    pub fn line_at_row(&self, proxy_row: usize) -> Option<LineId> {
        let src = self.filter.source_row(proxy_row)?;
        self.model.line_at(src)
    }

    pub fn row_of_line(&self, line_id: LineId) -> Option<usize> {
        let src = self.model.row_of(line_id)?;
        self.filter.proxy_row(src)
    }

    pub fn current_row(&self) -> Option<usize> {
        if let Some(made) = self.made.cursor() {
            return self.filter.proxy_row_of_made(made);
        }
        let active = self.model.selection().active?;
        self.row_of_line(active)
    }

    pub fn selected_count(&self) -> usize {
        self.model.selection().selected.len()
    }

    pub fn hidden_selected_count(&self) -> usize {
        self.filter.hidden_selected_count(&self.model)
    }

    pub fn shown_selected_count(&self) -> usize {
        self.selected_count()
            .saturating_sub(self.hidden_selected_count())
    }

    pub fn set_filter_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.filter.set_text(&self.model, text);
        self.ensure_active_row_fallback(cx);
        self.recompute_layout();
        self.refresh_hover_after_model_change();
        shown_lines_changed(cx);
        cx.notify();
    }

    /// Lines grid actions apply to; `None` is every line.
    pub fn action_lines(&self) -> Option<HashSet<LineId>> {
        self.filter.passing_lines(&self.model)
    }

    pub(crate) fn selection_fact(
        &self,
        fact: SelectionFact,
        session: &DocumentSession,
        work_out: impl FnOnce(&DocumentSession, Option<&dyn Fn(LineId) -> bool>) -> bool,
    ) -> bool {
        let shown = ShownLinesVersion {
            structure: self.model.structure_generation(),
            content: self.model.content_generation(),
            filter: self.filter.refilter_count(),
        };
        self.selection_facts.get(fact, session, shown, || {
            let passes = |id: LineId| {
                (self.model.row_of(id)).is_some_and(|row| self.filter.passes(&self.model, row))
            };
            let visible: &dyn Fn(LineId) -> bool = &passes;
            work_out(session, self.filter.is_active().then_some(visible))
        })
    }

    pub fn toggle_auto_hide_columns(&mut self, cx: &mut Context<Self>) -> bool {
        let on = !self.prefs.auto_hide_columns;
        self.prefs.auto_hide_columns = on;
        self.store_setting(ids::GRID_AUTO_HIDE_COLUMNS, SettingValue::Bool(on), cx);
        self.apply_model_preferences();
        self.sync_from_model(cx);
        on
    }

    pub fn set_tags_mode_setting(&mut self, mode: GridTagsMode, cx: &mut Context<Self>) {
        self.prefs.tags_mode = mode;
        self.store_setting(ids::GRID_TAGS_MODE, SettingValue::Int(mode as i64), cx);
        self.apply_model_preferences();
        self.clear_shaped_lines();
        self.sync_from_model(cx);
    }

    pub fn top_visible_row(&self) -> usize {
        self.layout
            .geometry
            .first_visible_row(self.layout.content_y)
    }

    pub fn scroll_to_top_row(&mut self, proxy_row: usize, cx: &mut Context<Self>) {
        let y = (proxy_row as f32) * self.layout.geometry.row_height;
        self.layout.set_content_y(y, self.row_count());
        cx.notify();
    }

    pub fn a11y_viewport(&self) -> ViewportWindow {
        let body_height = f64::from(
            (self.layout.total_size.height - self.layout.geometry.header_height).max(0.0),
        );
        let h_bar = if self.layout.horizontal_scrollbar_shown() {
            f64::from(SCROLLBAR_ROOM)
        } else {
            0.0
        };
        ViewportWindow::from_pixel_metrics(
            f64::from(self.layout.content_y),
            body_height,
            h_bar,
            f64::from(self.layout.geometry.row_height),
            self.row_count(),
        )
    }

    /// Builds a read-only [`GridTableSource`] snapshot for inspection or testing.
    pub fn a11y_source(&mut self, cx: &App) -> GridTableSource<'_> {
        self.ensure_a11y_strings(cx);
        self.a11y_source_from_cached()
    }

    fn ensure_a11y_strings(&mut self, cx: &App) {
        self.label_rows(self.a11y_viewport().row_range(), cx);
        self.name_made_runs(self.a11y_viewport().row_range(), cx);
        let generation = self
            .i18n
            .as_ref()
            .map_or(0, |entity| entity.read(cx).generation());
        let known = self
            .a11y_strings
            .take()
            .filter(|s| s.generation == generation);
        let strings = self.with_menu_i18n(cx, |i18n| {
            let mut strings = known.unwrap_or_else(|| GridA11yStrings::from_i18n(i18n, generation));
            strings.add_qc_notes(i18n, self.model.qc_note_counts());
            strings.add_notes(i18n, self.model.source_note_counts());
            strings
        });
        self.a11y_strings = Some(strings);
    }

    fn a11y_source_from_cached(&self) -> GridTableSource<'_> {
        let strings = self
            .a11y_strings
            .as_ref()
            .expect("ensure_a11y_strings called before a11y_source_from_cached");
        GridTableSource::new(self, strings)
    }

    pub fn cell_text(&self, proxy_row: usize, vis_col: usize) -> String {
        if let Some(made) = self.made_row_at(proxy_row) {
            return self
                .layout
                .column(vis_col)
                .map(|column| self.made_cell_text(made, column))
                .unwrap_or_default();
        }
        let Some(src) = self.filter.source_row(proxy_row) else {
            return String::new();
        };
        let Some(col) = self.layout.column(vis_col) else {
            return String::new();
        };
        shown_text(&self.model, &self.row_labels, src, col)
    }

    pub(crate) fn row_state_text(&self, proxy_row: usize, words: &GridA11yStrings) -> String {
        if let Some(made) = self.made_row_at(proxy_row) {
            let read_only = &words.read_only;
            return if self.made.is_changed(made) {
                format!("{}, {read_only}", words.changed)
            } else {
                read_only.to_string()
            };
        }
        let Some(src) = self.filter.source_row(proxy_row) else {
            return String::new();
        };
        let mut parts = Vec::new();
        let state = self.model.line_state_at(src);
        let changed = match state & (line_state::CHANGED | line_state::SAVED) {
            line_state::CHANGED => Some(&words.changed),
            line_state::SAVED => Some(&words.changed_saved),
            _ => None,
        };
        parts.extend(changed.map(|word| word.to_string()));
        if state & line_state::UNCONFIRMED != 0 {
            parts.push(words.unconfirmed.to_string());
        }
        if state & line_state::BOOKMARKED != 0 {
            parts.push(words.bookmarked.to_string());
        }
        let source = self.model.source_row(src);
        if source.is_some_and(|s| matches!(s.kind, Some(SourceKind::Included { .. }))) {
            parts.push(words.read_only.to_string());
        }
        if let Some(notes) = source
            .map(|s| s.open_notes.len())
            .filter(|&count| count > 0)
        {
            parts.push(words.notes(notes));
        }
        let qc = self.model.qc_notes_at(src);
        if !qc.is_empty() {
            parts.push(words.qc_notes(qc.len()));
        }
        for mark in self.model.row_marks_at(src) {
            parts.push(match mark.kind {
                ShownMark::Noted => words.marked_by(&mark.note),
                _ => mark.note.clone(),
            });
        }
        if self.model.is_draft_row(src) && !self.model.run_folded(src) {
            parts.push(words.uncommitted.to_string());
        }
        if self.model.has_unplaced_runs(src) {
            parts.push(words.runs_not_placed.to_string());
        }
        let source = self.model.line_at(src);
        let made = source.and_then(|line| self.made_run_words(line));
        parts.extend(
            made.iter()
                .flat_map(|words| words.lines())
                .map(str::to_owned),
        );
        match self.row_fold_state(src) {
            GridFoldState::Folded => parts.push(words.folded.to_string()),
            GridFoldState::Unfolded => parts.push(words.unfolded.to_string()),
            GridFoldState::NotRunFirst => {}
        }
        parts.join(", ")
    }

    pub fn set_document(
        &mut self,
        doc: SubtitleDocument,
        comparison: Option<&[LineComparison]>,
        cx: &mut Context<Self>,
    ) {
        self.has_document = true;
        self.follow_native_source(&doc);
        self.model.set_document(&doc, comparison);
        if self.settings_managed {
            let shown = self
                .original_columns
                .observe(&doc, self.prefs.show_original);
            self.model.set_show_original(shown);
        }
        self.last_doc = Some(doc);
        self.rest = None;
        self.sync_i18n_headers(cx);
        self.filter.sync(&self.model);
        self.place_made_runs();
        self.recompute_layout();
        self.refresh_hover_after_model_change();
        cx.notify();
    }

    fn follow_native_source(&mut self, doc: &SubtitleDocument) {
        let shown = self.last_doc.as_ref();
        let known = match (
            &doc.parts().native,
            shown.and_then(|d| d.parts().native.as_ref()),
        ) {
            (Some(native), Some(known)) => native.is_same(known),
            (None, None) => true,
            _ => false,
        };
        if known || shown.is_some_and(|shown| same_source_rows(shown, doc)) {
            return;
        }
        self.model.set_source_rows(source_rows(doc));
        self.clear_shaped_lines();
        self.strips.clear();
    }

    pub fn clear_document(&mut self, cx: &mut Context<Self>) {
        self.has_document = false;
        self.strips.clear();
        self.last_doc = None;
        self.original_columns = OriginalColumns::new();
        self.model.clear_document();
        self.forget_made_runs();
        if self.settings_managed {
            self.apply_model_preferences();
        }
        self.sync_i18n_headers(cx);
        self.filter.sync(&self.model);
        self.clear_shaped_lines();
        self.hover_tooltip.clear();
        self.hover_tooltip_cell = None;
        self.a11y_state.update(cx, |state, _| {
            state.cache_mut().clear();
            state.announcements_mut().reset();
        });
        self.recompute_layout();
        cx.notify();
    }

    pub fn set_selection(
        &mut self,
        selection: Selection,
        anchor: Option<LineId>,
        cx: &mut Context<Self>,
    ) {
        self.made.keep_cursor_for(selection.active);
        self.model.set_selection(selection, anchor);
        self.model.unfold_partly_selected();
        self.filter.on_active_changed(&self.model);
        self.filter.sync(&self.model);
        self.recompute_layout();
        cx.notify();
    }

    pub fn set_draft(&mut self, draft: Option<Line>, cx: &mut Context<Self>) {
        if draft.is_some() {
            self.made.keep_cursor_for(None);
        }
        let shown = self.last_doc.as_ref().zip(draft.as_ref());
        let syllables = shown.and_then(|(document, line)| typed_syllables(document, line));
        match (draft, syllables) {
            (Some(draft), Some(syllables)) => self.model.set_karaoke_draft(draft, syllables),
            (draft, _) => self.model.set_draft(draft),
        };
        self.filter.sync(&self.model);
        cx.notify();
    }

    pub fn set_tags_mode(
        &mut self,
        mode: GridTagsMode,
        swap: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if self.model.set_tags_mode(mode, swap) {
            self.clear_shaped_lines();
            cx.notify();
        }
    }

    pub fn set_lines_on_frame(&mut self, lines: &[LineId], cx: &mut Context<Self>) {
        let changed = self.model.set_lines_on_frame(lines);
        if !changed.is_empty() {
            self.frame_gen = self.frame_gen.wrapping_add(1);
            cx.notify();
        }
    }

    /// Marks the Lines of `document` whose AI changes wait for review. Setting the document drops
    /// the marks, so call it again after that.
    pub fn mark_lines_to_review(&mut self, document: Option<DocumentId>, cx: &mut Context<Self>) {
        let marks: HashMap<LineId, ReviewMark> = document
            .zip(cx.try_global::<LinesToReviewHandle>())
            .and_then(|(document, lines)| lines.0.read(cx).of(document))
            .into_iter()
            .flatten()
            .map(|(line, waiting)| {
                let mark = ReviewMark {
                    edited_since: waiting.edited_since,
                    before: waiting.before.clone(),
                };
                (*line, mark)
            })
            .collect();
        if marks.is_empty() && !self.has_review_marks {
            return;
        }
        self.has_review_marks = !marks.is_empty();
        self.model.set_review_marks(&marks);
        self.invalidate_prepared_rows();
        cx.notify();
    }

    /// Marks translated lines whose original formatting is not all placed yet.
    pub fn set_run_marks(&mut self, on: bool, cx: &mut Context<Self>) {
        self.model.set_run_marks(on.then_some(unplaced_runs_rule));
        self.invalidate_prepared_rows();
        cx.notify();
    }

    /// Marks the spellchecker's current word in the grid, or clears the mark when `None`.
    pub fn set_current_misspell(
        &mut self,
        misspell: Option<CurrentMisspell>,
        cx: &mut Context<Self>,
    ) {
        if self.model.current_misspell() != misspell {
            self.model.set_current_misspell(misspell);
            self.invalidate_prepared_rows();
            cx.notify();
        }
    }

    pub fn sync_from_model(&mut self, cx: &mut Context<Self>) {
        self.filter.sync(&self.model);
        self.ensure_active_row_fallback(cx);
        self.recompute_layout();
        self.refresh_hover_after_model_change();
        self.invalidate_prepared_rows();
        cx.notify();
    }

    pub(crate) fn show_only(&self) -> &ShowOnly {
        &self.show_only
    }

    pub(crate) fn set_show_only(&mut self, shown: ShowOnly, cx: &mut Context<Self>) {
        if self.show_only != shown {
            self.show_only = shown.clone();
            self.set_filter_predicate(Some(filter_of(shown)), cx);
        }
    }

    pub fn set_filter_predicate(
        &mut self,
        predicate: Option<FilterPredicate>,
        cx: &mut Context<Self>,
    ) {
        self.filter.set_predicate(&self.model, predicate);
        self.ensure_active_row_fallback(cx);
        self.recompute_layout();
        self.refresh_hover_after_model_change();
        shown_lines_changed(cx);
        cx.notify();
    }

    pub fn set_fold_generated(&mut self, on: bool, cx: &mut Context<Self>) {
        self.prefs.fold_generated = on;
        self.store_setting(ids::GRID_FOLD_GENERATED, SettingValue::Bool(on), cx);
        self.model.set_fold_generated(on);
        self.select_folded_whole(None, cx);
        self.sync_from_model(cx);
    }

    pub fn has_custom_column_widths(&self) -> bool {
        !self.layout.saved_widths().is_empty()
    }

    pub fn hidden_columns(&self) -> u32 {
        self.model.hidden_columns()
    }

    pub fn set_run_folded(&mut self, first: LineId, folded: bool, cx: &mut Context<Self>) {
        self.model.set_run_folded(first, folded);
        self.sync_from_model(cx);
    }

    pub fn set_hidden_columns(&mut self, mask: u32, cx: &mut Context<Self>) {
        if self.model.set_hidden_columns(mask) {
            self.recompute_layout();
            self.refresh_hover_after_model_change();
            cx.notify();
        }
    }

    fn ensure_active_row_fallback(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.model.selection().active else {
            return;
        };
        if self.row_of_line(active).is_some() {
            return;
        }
        let Some(nearest_proxy) = self.filter.nearest_visible_row(&self.model, active) else {
            return;
        };
        let Some(fallback_id) = self.line_at_row(nearest_proxy) else {
            return;
        };
        let mut next = self.model.selection().clone();
        next.active = Some(fallback_id);
        self.model.set_selection(next, self.model.anchor());
        cx.emit(GridActiveLineEvent {
            line_id: fallback_id,
            fallback: true,
        });
    }

    pub fn move_column(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.column_count();
        if count == 0 {
            return;
        }
        let next = (self.current_column as isize + delta).clamp(0, count as isize - 1) as usize;
        self.current_column = next;
        if let Some(col) = self.layout.column(next) {
            self.current_column_kind = col;
        }
        self.layout.ensure_column_visible(next);
        cx.notify();
    }

    pub fn double_click_divider(&mut self, vis_col: usize, cx: &mut Context<Self>) -> Option<f32> {
        let fitted =
            self.layout
                .autofit_column(vis_col, &self.model, &self.filter, CHAR_WIDTH_ESTIMATE)?;
        self.recompute_layout();
        self.persist_column_widths(cx);
        cx.notify();
        Some(fitted)
    }

    pub fn drag_divider(&mut self, vis_col: usize, delta_x: f32, cx: &mut Context<Self>) -> bool {
        let Some(&start_w) = self.layout.widths().get(vis_col) else {
            return false;
        };
        if self
            .layout
            .resize_left_of_divider(vis_col, start_w + delta_x)
        {
            self.recompute_layout();
            self.persist_column_widths(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn update_hover(&mut self, local_x: f32, local_y: f32, cx: &mut Context<Self>) -> &str {
        let mut next_tip = String::new();
        let mut next_cell = None;
        let mut next_hovered_group = None;
        let mut rests_on = None;

        if local_x >= 0.0 && local_y >= 0.0 && !self.layout.on_horizontal_bar(local_y) {
            if self.on_vertical_bar(local_x) {
                if let Some(tip) = self.minimap_words_at(local_y, cx) {
                    next_tip = tip;
                    next_cell = Some(Bounds::new(
                        point(px(self.layout.viewport_width()), px(local_y)),
                        size(px(self.layout.v_scrollbar_room), px(0.0)),
                    ));
                }
            } else if local_y < self.layout.geometry.header_height {
                if let Some(vis_col) = self.layout.column_at(local_x)
                    && let Some(col) = self.layout.column(vis_col)
                    && let Some(tip) = self.header_tooltip_for(col)
                {
                    next_tip = tip.to_owned();
                    next_cell = Some(self.layout.header_cell_rect(vis_col));
                }
            } else {
                if local_x >= self.layout.block_strip() {
                    next_hovered_group = self
                        .row_at(local_y)
                        .and_then(|row| self.group_header_at(row));
                }
                if let Some(proxy_row) = self.row_at(local_y)
                    && let Some(label) = self.made_label_at(local_x, proxy_row)
                {
                    let source = self.line_at_row(proxy_row);
                    next_tip = source
                        .and_then(|line| self.made_run_words(line))
                        .unwrap_or_default();
                    next_cell = Some(label);
                } else if let Some(proxy_row) = self.row_at(local_y)
                    && let Some(made) = self.made_row_at(proxy_row)
                {
                    let column = self.layout.index_of(GridColumn::Text);
                    if let Some(vis_col) =
                        column.filter(|c| self.layout.column_at(local_x) == Some(*c))
                        && let Some(text) = self.made_full_text(made)
                    {
                        next_tip = text;
                        next_cell = Some(self.layout.cell_rect(proxy_row, vis_col));
                    }
                } else if let Some(proxy_row) = self.row_at(local_y)
                    && let Some(vis_col) = self.layout.column_at(local_x)
                    && self.layout.column(vis_col) == Some(GridColumn::Number)
                    && let Some(src) = self.filter.source_row(proxy_row)
                {
                    let mut notes: Vec<&str> = self
                        .model
                        .qc_notes_at(src)
                        .iter()
                        .map(String::as_str)
                        .collect();
                    if let Some(source) = self.model.source_row(src) {
                        notes.extend(source.open_notes.iter().map(|note| note.text.as_str()));
                        if let Some(SourceKind::Included { file }) = &source.kind {
                            notes.insert(0, file);
                        }
                    }
                    for mark in self.model.row_marks_at(src) {
                        if !mark.note.is_empty() {
                            notes.push(mark.note.as_str());
                        }
                    }
                    rests_on = self.model.line_at(src);
                    let rest = self
                        .rest
                        .as_ref()
                        .filter(|rest| Some(rest.line) == rests_on);
                    notes.extend(rest.and_then(|rest| rest.note.as_deref()));
                    if !notes.is_empty() {
                        next_tip = notes.join("\n");
                        next_cell = Some(self.layout.cell_rect(proxy_row, vis_col));
                    }
                }
            }
        }

        if rests_on != self.rest.as_ref().map(|rest| rest.line) {
            self.rest = rests_on.map(|line| Rest::begin(line, (local_x, local_y), cx));
        }
        if self.hover_tooltip != next_tip
            || self.hover_tooltip_cell != next_cell
            || self.hovered_group != next_hovered_group
        {
            self.hover_tooltip = next_tip;
            self.hover_tooltip_cell = next_cell;
            self.hovered_group = next_hovered_group;
            cx.notify();
        }
        &self.hover_tooltip
    }

    fn on_vertical_bar(&self, local_x: f32) -> bool {
        local_x > self.layout.viewport_width() && self.layout.vertical_scrollbar_shown()
    }

    fn minimap_words_at(&self, local_y: f32, cx: &App) -> Option<String> {
        let panel = self.layout.total_size;
        let track_top = self.layout.geometry.header_height;
        let on_minimap = local_y >= track_top
            && self.minimap.effective_mode(panel.width, panel.height) == ScrollbarMode::Minimap;
        if !on_minimap {
            return None;
        }
        let track_h = (self.layout.viewport_height() - track_top).max(1.0);
        let (row, _) = MinimapState::scroll_y_for_track_y(
            local_y,
            track_top,
            track_h,
            &self.layout,
            self.row_count(),
        );
        let shown = self.filter.shown_row(row?)?;
        let line = match shown {
            ShownRow::Line(line) => line,
            ShownRow::Made(made) => self.model.row_of(made.source)?,
        };
        if matches!(shown, ShownRow::Line(r) if self.model.row_kind(r) == RowKind::GroupHeader) {
            let title = self.model.display_text(line, GridColumn::Text);
            return match self.model.group_time_span(line) {
                Some((earliest, latest)) => {
                    let start = self.model.start_time_text(earliest, None);
                    let end = self.model.end_time_text(latest, None);
                    Some(format!("{title} · {start}–{end}"))
                }
                None => (!title.is_empty()).then_some(title),
            };
        }
        let time = |column| match shown {
            ShownRow::Line(line) => self.model.display_text(line, column),
            ShownRow::Made(made) => self.made_cell_text(made, column),
        };
        let mut args = FluentArgs::new();
        args.set("arg1", self.model.display_text(line, GridColumn::Number));
        let line = self.with_menu_i18n(cx, |i18n| i18n.format("grid-line", &args));
        let (start, end) = (time(GridColumn::Start), time(GridColumn::End));
        Some(format!("{line} · {start}–{end}"))
    }

    pub fn clear_hover(&mut self, cx: &mut Context<Self>) {
        self.rest = None;
        if !self.hover_tooltip.is_empty()
            || self.hover_tooltip_cell.is_some()
            || self.hovered_group.is_some()
        {
            self.hover_tooltip.clear();
            self.hover_tooltip_cell = None;
            self.hovered_group = None;
            cx.notify();
        }
    }

    pub fn handle_press_at(
        &mut self,
        local_x: f32,
        local_y: f32,
        modifiers: Modifiers,
        double_click: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<GridClickEvent> {
        if self.layout.on_horizontal_bar(local_y) {
            if local_x <= self.layout.viewport_width() {
                self.press_horizontal_bar(local_x, cx);
            }
            return None;
        }

        if self.on_vertical_bar(local_x) {
            self.clear_hover(cx);
            let track_top = self.layout.geometry.header_height;
            let track_h = (self.layout.viewport_height() - track_top).max(1.0);
            let (_, target_y) = MinimapState::scroll_y_for_track_y(
                local_y,
                track_top,
                track_h,
                &self.layout,
                self.row_count(),
            );
            self.layout.set_content_y(target_y, self.row_count());
            self.minimap.set_dragging(true);
            cx.notify();
            return None;
        }

        if let Some(vis_col) = self.layout.divider_at(local_x, local_y) {
            if double_click {
                self.double_click_divider(vis_col, cx);
                self.resizing = None;
            } else if let Some(&w) = self.layout.widths().get(vis_col) {
                self.resizing = Some(ColumnResizeDrag {
                    vis_col,
                    press_x: local_x,
                    start_width: w,
                });
            }
            return None;
        }

        if local_x < self.layout.block_strip() {
            if !double_click {
                self.press_block_strip(local_y, cx);
            }
            return None;
        }

        let proxy_row = self.row_at(local_y)?;
        if let Some(made) = self.made_row_at(proxy_row) {
            self.choose_made_row(made, cx);
            return None;
        }
        let line_id = self.line_at_row(proxy_row)?;
        if self.made_label_at(local_x, proxy_row).is_some() {
            if !double_click {
                self.press_made_label(proxy_row, line_id, local_x, modifiers.alt, window, cx);
            }
            return None;
        }
        let group = self.group_header_at(proxy_row);
        if double_click && group.is_some() {
            return None;
        }
        if !double_click && !modifiers.modified() {
            if let Some(description) = group {
                cx.emit(GridToggleRequested::Group(description));
                return None;
            }
            if let Some(first) = self.fold_arrow_at(local_x, proxy_row) {
                self.toggle_fold(first, cx);
                return None;
            }
            let tool = self.source_tool_at(local_x, proxy_row);
            if let Some(command) = tool.and_then(tool_command) {
                self.apply_row_click(proxy_row, modifiers, cx);
                run_after_press(command, json!({ "edit": true }), window, cx);
                return None;
            }
        }
        let vis_col = self.layout.column_at(local_x);
        if let Some(col_idx) = vis_col {
            self.current_column = col_idx;
            if let Some(col) = self.layout.column(col_idx) {
                self.current_column_kind = col;
            }
        }
        let in_end_column = vis_col
            .and_then(|c| self.layout.column(c))
            .is_some_and(|col| col == GridColumn::End);

        self.apply_row_click(proxy_row, modifiers, cx);
        let event = GridClickEvent {
            line_id,
            modifiers,
            in_end_column,
            double_click,
        };
        cx.emit(event);
        Some(event)
    }

    fn press_horizontal_bar(&mut self, x: f32, cx: &mut Context<Self>) {
        let (left, width) = self.layout.scroll_handle();
        let grab = if (left..=left + width).contains(&x) {
            x - left
        } else {
            width / 2.0
        };
        self.scroll_handle_grab = Some(grab);
        self.layout.move_scroll_handle(x - grab);
        cx.notify();
    }

    fn scroll_bar_held(&self) -> bool {
        self.scroll_handle_grab.is_some() || self.minimap.is_dragging()
    }

    fn drag_scroll_bar(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !event.dragging() {
            self.release_scroll_bar(cx);
            return;
        }
        let (x, y) = self.local_point(event.position);
        if let Some(grab) = self.scroll_handle_grab {
            self.layout.move_scroll_handle(x - grab);
        } else {
            let track_top = self.layout.geometry.header_height;
            let track_h = (self.layout.viewport_height() - track_top).max(1.0);
            let (_, target_y) = MinimapState::scroll_y_for_track_y(
                y,
                track_top,
                track_h,
                &self.layout,
                self.row_count(),
            );
            self.layout.set_content_y(target_y, self.row_count());
        }
        cx.notify();
    }

    fn release_scroll_bar(&mut self, cx: &mut Context<Self>) {
        self.minimap.set_dragging(false);
        if self.scroll_handle_grab.take().is_some() {
            cx.notify();
        }
    }

    pub fn wheel_scroll(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        self.layout.scroll_by(dx, dy, self.row_count());
        cx.notify();
    }

    fn grid_selection_helper(&self) -> GridSelection<'_> {
        let mut helper = GridSelection::new(&self.model, &self.filter);
        helper.set_change_active_on_selection(self.prefs.change_active_on_selection);
        helper
    }

    pub(crate) fn apply_row_click(
        &mut self,
        proxy_row: usize,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if let Some(made) = self.made_row_at(proxy_row) {
            self.choose_made_row(made, cx);
            return;
        }
        self.made.keep_cursor_for(None);
        let Some(target_id) = self.line_at_row(proxy_row) else {
            return;
        };
        let helper = self.grid_selection_helper();
        let current = self.model.selection();
        let next = if modifiers.shift {
            helper.shift_click(current, target_id, modifiers.control || modifiers.platform)
        } else if modifiers.control || modifiers.platform {
            helper.ctrl_click(current, target_id)
        } else {
            helper.plain(current, target_id)
        };
        let anchor = if modifiers.shift {
            self.model.anchor().or(current.active).or(Some(target_id))
        } else {
            Some(target_id)
        };
        let next = self.model.with_folded_runs(next);
        self.model.set_selection(next, anchor);
        self.reveal_row(proxy_row);
        cx.emit(GridActiveLineEvent {
            line_id: target_id,
            fallback: false,
        });
        cx.notify();
    }

    fn extend_selection(&mut self, rows: i64, cx: &mut Context<Self>) {
        self.made.keep_cursor_for(None);
        let next = self
            .grid_selection_helper()
            .shift_key(self.model.selection(), rows);
        let next = self.model.with_folded_runs(next);
        let (Some(line_id), anchor) = (next.active, next.anchor) else {
            return;
        };
        self.model.set_selection(next, anchor);
        self.reveal_active_row(cx);
        cx.emit(GridActiveLineEvent {
            line_id,
            fallback: false,
        });
        cx.notify();
    }

    fn reveal_row(&mut self, proxy_row: usize) {
        self.layout.reveal_row(
            proxy_row,
            self.row_count(),
            !self.prefs.dont_center_active_line,
        );
    }

    pub fn make_line_visible(&mut self, line: LineId, cx: &mut Context<Self>) {
        if let Some(row) = self.row_of_line(line) {
            self.layout.make_row_visible(row, self.row_count());
            cx.notify();
        }
    }

    pub fn reveal_active_row(&mut self, cx: &mut Context<Self>) {
        if let Some(active) = self.current_row() {
            self.reveal_row(active);
            cx.notify();
        }
    }

    fn is_active_row_visible(&self) -> bool {
        let Some(active) = self.current_row() else {
            return false;
        };
        let first = self
            .layout
            .geometry
            .first_visible_row(self.layout.content_y);
        let count = self.layout.geometry.visible_row_count(
            self.layout.content_y,
            self.layout.viewport_height(),
            self.row_count(),
        );
        count > 0 && active >= first && active < first + count
    }

    fn recompute_layout(&mut self) {
        let room = self
            .minimap
            .scrollbar_room(self.layout.total_size.width, self.layout.total_size.height);
        self.layout.recompute(&self.model, self.row_count(), room);
        self.layout_cache_key = Some(self.current_layout_cache_key(room));
        if let Some(vis) = self.layout.index_of(self.current_column_kind) {
            self.current_column = vis;
        } else {
            self.current_column = self.layout.column_count().saturating_sub(1);
            if let Some(col) = self.layout.column(self.current_column) {
                self.current_column_kind = col;
            }
        }
    }

    fn current_layout_cache_key(&self, room: f32) -> LayoutCacheKey {
        let mut shown_mask = 0u32;
        for (idx, col) in GridColumn::ALL.into_iter().enumerate() {
            if self.model.column_shown(col) {
                shown_mask |= 1u32 << idx;
            }
        }
        LayoutCacheKey {
            width_bits: self.layout.total_size.width.to_bits(),
            height_bits: self.layout.total_size.height.to_bits(),
            row_height_bits: self.layout.geometry.row_height.to_bits(),
            room_bits: room.to_bits(),
            row_count: self.row_count(),
            shown_mask,
            has_qc_notes: self.model.has_qc_notes() || self.model.has_source_notes(),
            has_source_glyphs: self.model.has_source_glyphs(),
            has_row_marks: self.model.has_row_marks(),
            is_filtered: self.model.is_filtered(),
            widths_gen: self.layout.widths_generation(),
        }
    }

    fn ensure_layout_current(&mut self) {
        let room = self
            .minimap
            .scrollbar_room(self.layout.total_size.width, self.layout.total_size.height);
        let key = self.current_layout_cache_key(room);
        if self.layout_cache_key != Some(key) {
            self.recompute_layout();
        }
    }

    pub(crate) fn after_made_rows_changed(&mut self, cx: &mut Context<Self>) {
        self.recompute_layout();
        self.refresh_hover_after_model_change();
        cx.notify();
    }

    fn refresh_hover_after_model_change(&mut self) {
        if let Some(cell) = self.hover_tooltip_cell
            && f32::from(cell.origin.y) < self.layout.geometry.header_height
        {
            let col_still_exists = self
                .layout
                .columns()
                .iter()
                .any(|&c| self.header_tooltip_for(c) == Some(self.hover_tooltip.as_str()));
            if !col_still_exists {
                self.hover_tooltip.clear();
                self.hover_tooltip_cell = None;
            }
        }
    }

    fn local_point(&self, pos: Point<Pixels>) -> (f32, f32) {
        (
            f32::from(pos.x - self.origin.x),
            f32::from(pos.y - self.origin.y),
        )
    }

    fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        note_manual_user_input(ManualInputSurface::Grid, cx);
        let (_, y) = self.local_point(event.position);
        if self.layout.on_horizontal_bar(y) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        window.focus(&self.focus_handle, cx);
        if !self.own_menus {
            if let Some(row) = self
                .row_at(y)
                .filter(|&row| y >= self.layout.geometry.header_height && !self.is_chosen(row))
            {
                self.apply_row_click(row, Modifiers::default(), cx);
            }
            return;
        }
        if y < self.layout.geometry.header_height {
            self.show_header_menu(event.position, window, cx);
        } else {
            if let Some(description) = self.row_at(y).and_then(|row| self.group_header_at(row)) {
                self.show_group_menu(description, event.position, window, cx);
                cx.stop_propagation();
                return;
            }
            if let Some(row) = self.row_at(y).filter(|&row| !self.is_chosen(row)) {
                self.apply_row_click(row, Modifiers::default(), cx);
            }
            let anchor = event.position;
            cx.defer_in(window, move |grid, window, cx| {
                grid.show_row_menu(anchor, window, cx);
            });
        }
        cx.stop_propagation();
    }

    /// Whether a right-click on this row is about the rows chosen already.
    fn is_chosen(&self, proxy_row: usize) -> bool {
        let made = self.made_row_at(proxy_row);
        made == self.made.cursor()
            && (made.is_some()
                || self
                    .line_at_row(proxy_row)
                    .is_some_and(|id| self.model.selection().selected.contains(&id)))
    }

    pub(crate) fn with_menu_i18n<R>(&self, cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
        match &self.i18n {
            Some(entity) => f(entity.read(cx).runtime()),
            None => with_bundled_i18n(f),
        }
    }

    fn menu_bool(&self, id: &str, cx: &App) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| s.read(cx).boolean(id, self.window))
    }

    fn menu_spec(
        &self,
        anchor: Point<Pixels>,
        items: Vec<hikari_shell::MenuItem>,
        cx: &mut Context<Self>,
    ) -> ContextMenuSpec {
        let weak = cx.entity().downgrade();
        ContextMenuSpec::new(anchor, items).on_activate(move |id, args, _window, cx| {
            weak.update(cx, |grid, cx| grid.run_menu_action(id, args, cx))
                .unwrap_or(false)
        })
    }

    pub fn show_row_menu(
        &mut self,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let can_run = |command| {
            cx.try_global::<CommandRegistry>().is_some_and(|commands| {
                commands.availability(command, cx) == CommandAvailability::Enabled
            })
        };
        let toggles = GridMenuToggles {
            bake_animations: self.menu_bool(ids::GRID_SPLIT_FRAMES_BAKE_ANIMATIONS, cx),
            keep_layout: self.menu_bool(ids::GRID_SPLIT_KARAOKE_KEEP_LAYOUT, cx),
            align_to_video_frame: self.menu_bool(ids::GRID_ALIGN_TO_VIDEO_FRAME, cx),
            has_aegisub_folds: self
                .own_session(cx)
                .is_some_and(|session| has_aegisub_folds(&session, cx)),
            has_history: can_run(LINE_HISTORY),
            has_all_notes: self.own_session(cx).is_some_and(|session| {
                HssBinding::of(session.read(cx).session().document()).is_some()
            }),
            line_details: self.own_session(cx).and_then(|session| {
                let shown = self.action_lines();
                let visible = |id: LineId| shown.as_ref().is_none_or(|lines| lines.contains(&id));
                DetailsTicks::of(session.read(cx).session(), Some(&visible))
            }),
            can_turn_into_note: can_run(TURN_INTO_NOTE),
            has_review_thread: self
                .model
                .selection()
                .active
                .is_some_and(|line| Self::review_thread_on(line, cx).is_some()),
            has_ai_change: can_run(KEEP_AI_CHANGE),
            generated: self.generated_menu(cx),
            is_hss_karaoke: self.is_on_hss_karaoke(cx),
            can_paste_effect: can_run(PASTE_EFFECT),
        };
        let selected = self.selected_count();
        let mut items = self.slow_line_rows(self.model.selection().active, slow_line_menu, cx);
        items.extend(self.made_line_rows(cx));
        items.extend(self.included_line_rows(cx));
        items.extend(self.with_menu_i18n(cx, |i18n| grid_row_menu(i18n, selected, toggles)));
        items.extend(MenuContributions::rows("grid.context", cx));
        let spec = self.menu_spec(anchor, items, cx);
        show_context_menu(window, cx, spec);
    }

    fn included_line_rows(&self, cx: &App) -> Vec<hikari_shell::MenuItem> {
        let Some(line) = self.model.selection().active else {
            return Vec::new();
        };
        if !cx
            .try_global::<CommandRegistry>()
            .is_some_and(|commands| commands.has_handler(OPEN_INCLUDE))
        {
            return Vec::new();
        }
        let has_folder = cx
            .try_global::<WorkspaceHandle>()
            .map(|ws| ws.0.read(cx))
            .and_then(|ws| ws.destination(ws.active_in(self.window)?))
            .is_some();
        if !has_folder {
            return Vec::new();
        }
        let Some(SourceKind::Included { file }) = self
            .model
            .row_of(line)
            .and_then(|row| self.model.source_row(row))
            .and_then(|source| source.kind.as_ref())
        else {
            return Vec::new();
        };
        let item = self.with_menu_i18n(cx, |i18n| open_include_row(i18n, file, line));
        vec![item, hikari_shell::MenuItem::Separator]
    }

    fn is_on_hss_karaoke(&self, cx: &App) -> bool {
        let line = self.model.selection().active;
        let session = self.own_session(cx);
        line.zip(session).is_some_and(|(line, session)| {
            let binding = HssBinding::of(session.read(cx).document());
            let block = binding.and_then(|binding| binding.karaoke_block(line));
            block.is_some_and(|block| !block.comment)
        })
    }

    fn generated_menu(&self, cx: &App) -> Option<GeneratedMenu> {
        let source = self.model.selection().active?;
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let document = workspace.active_in(self.window)?;
        let session = workspace.session_entity(document)?.read(cx);
        let binding = HssBinding::of(session.document())?;
        let id = binding.hss_id(source)?;
        let makers = binding.line_makers(session.document());
        let blocks = makers.of(source);
        let is_source = !blocks.is_empty()
            || generated_lines(document, cx).is_some_and(|view| view.sources.contains_key(&id));
        is_source.then(|| GeneratedMenu {
            kind: blocks.iter().find_map(|block| GeneratorKind::of(block)),
            uses_chance: makers.run_for(source).into_iter().any(uses_chance),
            has_changes: binding.changes().any(|change| change.source == id),
            source,
            is_hidden: self
                .has_eye(source)
                .then(|| unseen_generated_sources(document, cx).contains(&id)),
        })
    }

    fn slow_line_rows(
        &self,
        line: Option<LineId>,
        rows: fn(DocumentId, LineId, &App) -> Vec<hikari_shell::MenuItem>,
        cx: &App,
    ) -> Vec<hikari_shell::MenuItem> {
        let workspace = cx.try_global::<WorkspaceHandle>();
        let document = workspace.and_then(|ws| ws.0.read(cx).active_in(self.window));
        let rows = document
            .zip(line)
            .map(|(document, line)| rows(document, line, cx));
        rows.unwrap_or_default()
    }

    fn show_slow_menu(
        &self,
        source: LineId,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.defer_in(window, move |grid, window, cx| {
            let items = grid.slow_line_rows(Some(source), slow_line_choices, cx);
            let spec = grid.menu_spec(anchor, items, cx);
            show_context_menu(window, cx, spec);
        });
    }

    fn review_thread_on(line: LineId, cx: &App) -> Option<String> {
        let problems = cx.try_global::<ProblemsHandle>()?.0.read(cx);
        let mut marks = problems.marks_for_line(line).iter();
        marks.find_map(|mark| match &mark.kind {
            RowMarkKind::ReviewThread { thread_id } => Some(thread_id.clone()),
            _ => None,
        })
    }

    /// The review thread whose mark is at this point.
    fn review_thread_at(&self, x: f32, y: f32, cx: &App) -> Option<String> {
        let row = self.row_at(y)?;
        let column = self.layout.column_at(x)?;
        if self.layout.column(column) != Some(GridColumn::Number) {
            return None;
        }
        let cell = self.layout.cell_rect(row, column);
        let marks_start = f32::from(cell.right()) - self.layout.marks_gutter();
        let line = self.model.line_at(self.filter.source_row(row)?)?;
        (x >= marks_start)
            .then(|| Self::review_thread_on(line, cx))
            .flatten()
    }

    pub(crate) fn own_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        cx.try_global::<WorkspaceHandle>()
            .and_then(|ws| ws.0.read(cx).active_session_in(self.window))
    }

    fn group_header_at(&self, proxy_row: usize) -> Option<LineId> {
        let source = self.filter.source_row(proxy_row)?;
        (self.model.row_kind(source) == RowKind::GroupHeader)
            .then(|| self.model.line_at(source))
            .flatten()
    }

    pub fn show_group_menu(
        &mut self,
        description: LineId,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = self.selected_count();
        let session = self.own_session(cx);
        let has_folds = session
            .as_ref()
            .is_some_and(|session| has_aegisub_folds(session, cx));
        let is_split =
            session.is_some_and(|session| is_split_group(session.read(cx).document(), description));
        let items = self.with_menu_i18n(cx, |i18n| {
            grid_group_menu(i18n, selected, has_folds, is_split)
        });
        let weak = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(anchor, items).on_activate(move |id, _, window, cx| {
            weak.update(cx, |grid, cx| {
                grid.run_group_action(id, description, anchor, window, cx)
            })
            .unwrap_or(false)
        });
        show_context_menu(window, cx, spec);
    }

    fn run_group_action(
        &mut self,
        id: &str,
        description: LineId,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.own_session(cx) else {
            return false;
        };
        let edit =
            |cx: &mut Context<Self>,
             f: fn(&mut DocumentSession, LineId) -> Result<(), CommandRefusal>| {
                session.update(cx, |s, cx| {
                    let _ = s.update_session(cx, |session| f(session, description));
                });
            };
        match id {
            context_menu::GROUP_SELECT => edit(cx, hikari_grid_core::select_group),
            context_menu::GROUP_ADD_LINES => edit(cx, hikari_grid_core::add_lines_to_group),
            context_menu::GROUP_MOVE_TOGETHER => {
                let step =
                    self.with_menu_i18n(cx, |i18n| i18n.get("hss-move-together").into_owned());
                session.update(cx, |session, cx| {
                    let _ = session
                        .update_session(cx, |session| move_together(session, &step, description));
                });
            }
            context_menu::GROUP_UNGROUP => edit(cx, hikari_grid_core::remove_group),
            context_menu::GROUP_COPY => {
                let bytes = hikari_grid_core::copy_group(session.read(cx).session(), description);
                cx.write_to_clipboard(ClipboardItem::new_string(
                    String::from_utf8_lossy(&bytes).into_owned(),
                ));
            }
            context_menu::GROUP_RENAME => {
                self.edit_group_description(description, anchor, window, cx);
            }
            _ => return false,
        }
        true
    }

    pub fn show_header_menu(
        &mut self,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = crate::commands::column_menu_items();
        let spec = self.menu_spec(anchor, items, cx);
        show_context_menu(window, cx, spec);
    }

    /// Where a menu opened from the keyboard goes: under the current cell, in window coordinates.
    pub fn keyboard_menu_anchor(&self) -> Point<Pixels> {
        let row = self.current_row().unwrap_or(0);
        let cell = self.cell_rect(row, 0);
        point(
            self.origin.x + px(KEYBOARD_MENU_INSET),
            self.origin.y + cell.origin.y + cell.size.height,
        )
    }

    fn show_row_menu_from_keyboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.keyboard_menu_anchor();
        match self.group_header_at(self.current_row().unwrap_or(0)) {
            Some(description) => self.show_group_menu(description, anchor, window, cx),
            None => self.show_row_menu(anchor, window, cx),
        }
    }

    pub(crate) fn show_ai_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ai) = InlineAiHandle::when_on(cx) {
            let rows = ai.menu_rows(GRID_AI_SUBMENU, cx);
            let spec = ContextMenuSpec::new(self.keyboard_menu_anchor(), rows);
            show_context_menu(window, cx, spec);
        }
    }

    pub fn build_quick_action_context(&self, cx: &App) -> QuickActionContext {
        const MAX_PREVIEW_LINES: usize = 64;
        const MAX_PREVIEW_BYTES: usize = 512;

        let selection = self.model.selection();
        let mut selected_set: HashSet<LineId> = selection.selected.iter().copied().collect();
        if selected_set.is_empty()
            && let Some(active) = selection.active
        {
            selected_set.insert(active);
        }
        let document_id = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|ws| ws.0.read(cx).active_in(self.window));
        let mut selected_line_ids = Vec::with_capacity(selected_set.len());
        let mut selected_lines_preview =
            Vec::with_capacity(selected_set.len().min(MAX_PREVIEW_LINES));
        if let Some(session_entity) = self.own_session(cx) {
            let session_ref = session_entity.read(cx);
            let doc = session_ref.session().document();
            for line in doc.lines() {
                if selected_set.contains(&line.id) {
                    selected_line_ids.push(line.id);
                    if selected_lines_preview.len() < MAX_PREVIEW_LINES {
                        let raw = String::from_utf8_lossy(&line.text);
                        let preview = if raw.len() > MAX_PREVIEW_BYTES {
                            let mut end = MAX_PREVIEW_BYTES;
                            while end > 0 && !raw.is_char_boundary(end) {
                                end -= 1;
                            }
                            raw[..end].to_owned()
                        } else {
                            raw.into_owned()
                        };
                        selected_lines_preview.push((line.id, preview));
                    }
                }
            }
        }
        if selected_line_ids.is_empty() {
            selected_line_ids.extend(selected_set);
        }
        let playhead_ms = cx.try_global::<MediaSessionHandle>().and_then(|media| {
            let timeline = media.0.read(cx).timeline();
            timeline.ms_at_frame(timeline.current_frame()?)
        });
        let anchor_origin = self.keyboard_menu_anchor();
        QuickActionContext {
            document_id,
            selected_line_ids,
            selected_lines_preview,
            active_line_id: selection.active,
            playhead_ms,
            anchor: Bounds::new(anchor_origin, size(px(180.0), px(22.0))),
            from_editor: false,
        }
    }

    fn run_menu_action(&mut self, id: &str, args: &Value, cx: &mut Context<Self>) -> bool {
        match id {
            context_menu::TOGGLE_SETTING | context_menu::SET_SETTING => {
                let Some(setting) = args
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| ids::ALL_IDS.iter().copied().find(|known| *known == id))
                else {
                    return true;
                };
                let value = args
                    .get("value")
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| !self.menu_bool(setting, cx));
                self.store_setting(setting, SettingValue::Bool(value), cx);
            }
            _ => return false,
        }
        true
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        note_manual_user_input(ManualInputSurface::Grid, cx);
        let (x, y) = self.local_point(event.position);
        let double_click = event.click_count >= 2;
        if self.layout.on_horizontal_bar(y) {
            window.prevent_default();
            self.handle_press_at(x, y, event.modifiers, double_click, window, cx);
            return;
        }
        window.focus(&self.focus_handle, cx);
        let slow = self
            .row_at(y)
            .and_then(|row| self.slow_warning_at(x, row))
            .filter(|_| y >= self.layout.geometry.header_height);
        if let Some(source) = slow {
            self.show_slow_menu(source, event.position, window, cx);
            return;
        }
        if let Some(thread) = self
            .review_thread_at(x, y, cx)
            .filter(|_| !event.modifiers.modified() && !double_click)
        {
            window.defer(cx, move |window, cx| {
                let args = json!({ "thread": thread });
                let _ =
                    CommandRegistry::dispatch_global(OPEN_REVIEW_THREAD, &args, Some(window), cx);
            });
        }
        if self
            .handle_press_at(x, y, event.modifiers, double_click, window, cx)
            .is_some()
            && !event.modifiers.shift
            && !event.modifiers.control
        {
            self.dragging_rows = true;
        }
        if double_click
            && let Some(made) = self.row_at(y).and_then(|row| self.made_row_at(row))
            && self.made.cursor() == Some(made)
            && let Ok(enter) = Keystroke::parse("enter")
        {
            ask_to_bake(made, BakeFor::Key(&enter), window, cx);
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = self.local_point(event.position);
        if let Some(resize) = self.resizing {
            if event.dragging() {
                self.layout.resize_left_of_divider(
                    resize.vis_col,
                    resize.start_width + (x - resize.press_x),
                );
                self.recompute_layout();
                cx.notify();
            } else if self.resizing.take().is_some() {
                self.persist_column_widths(cx);
            }
            return;
        }
        if self.scroll_bar_held() {
            return;
        }
        if self.dragging_rows {
            if event.dragging() {
                if let Some(row) = self
                    .row_at(y)
                    .filter(|&row| self.made_row_at(row).is_none())
                {
                    self.apply_row_click(
                        row,
                        Modifiers {
                            shift: true,
                            ..Modifiers::default()
                        },
                        cx,
                    );
                }
            } else {
                self.dragging_rows = false;
            }
            return;
        }
        self.update_hover(x, y, cx);
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.resizing.take().is_some() {
            self.persist_column_widths(cx);
        }
        self.dragging_rows = false;
        self.release_scroll_bar(cx);
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        note_manual_user_input(ManualInputSurface::Grid, cx);
        let row_height = self.layout.geometry.row_height;
        let dy = wheel_rows_distance(event.delta, event.modifiers.shift, row_height);
        if dy != 0.0 {
            self.wheel_scroll(0.0, dy, cx);
            let (x, y) = self.local_point(event.position);
            self.update_hover(x, y, cx);
        }
    }

    /// Folds or unfolds with Left and Right. True when the key did something.
    fn fold_with_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let foldable = match ks.key.as_str() {
            "left" => GridFoldState::Unfolded,
            "right" => GridFoldState::Folded,
            _ => return false,
        };
        if ks.modifiers.modified() {
            return false;
        }
        if let Some(proxy_row) = self.current_row()
            && let Some(src) = self.filter.source_row(proxy_row)
            && self.model.row_kind(src) == RowKind::GroupHeader
            && self.model.group_member_count(src) > 0
            && let Some(description) = self.model.line_at(src)
        {
            let matches_key = match foldable {
                GridFoldState::Unfolded => !self.model.group_closed(src),
                GridFoldState::Folded => self.model.group_closed(src),
                GridFoldState::NotRunFirst => false,
            };
            if matches_key {
                cx.emit(GridToggleRequested::Group(description));
                return true;
            }
        }
        match self.fold_at_active_row(foldable) {
            Some(first) => {
                self.toggle_fold(first, cx);
                true
            }
            None => self.made_row_key(&ks.key, cx),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !event.keystroke.is_modifier_key() {
            note_manual_user_input(ManualInputSurface::Grid, cx);
        }
        let ks = &event.keystroke;
        if (ks.modifiers.control || ks.modifiers.platform)
            && !ks.modifiers.alt
            && ks.key.eq_ignore_ascii_case("a")
        {
            self.made.keep_cursor_for(None);
            let helper = self.grid_selection_helper();
            let next = helper.select_all(self.model.selection());
            let active = next.active;
            self.model.set_selection(next, self.model.anchor());
            if let Some(line_id) = active {
                cx.emit(GridActiveLineEvent {
                    line_id,
                    fallback: false,
                });
            }
            cx.notify();
            return;
        }
        match ks.key.as_str() {
            "left" | "right" => {
                if !self.fold_with_key(ks, cx) {
                    self.move_column(if ks.key == "left" { -1 } else { 1 }, cx);
                }
            }
            "up" | "down" | "pageup" | "pagedown" | "home" | "end" => {
                let count = self.row_count();
                if count == 0 {
                    return;
                }
                let page = ((self.layout.viewport_height() - self.layout.geometry.header_height)
                    / self.layout.geometry.row_height)
                    .floor()
                    .max(1.0) as usize;
                if ks.modifiers.shift && !ks.modifiers.control && !ks.modifiers.alt {
                    let (page, count) = (page as i64, count as i64);
                    let step = match ks.key.as_str() {
                        "up" => -1,
                        "down" => 1,
                        "pageup" => -page,
                        "pagedown" => page,
                        "home" => -count,
                        _ => count,
                    };
                    self.extend_selection(step, cx);
                    return;
                }
                let current = self.current_row();
                let cur = current.unwrap_or(0);
                let next = match ks.key.as_str() {
                    "up" => cur.saturating_sub(1),
                    "down" => match current {
                        None => 0,
                        Some(row) => (row + 1).min(count - 1),
                    },
                    "pageup" => cur.saturating_sub(page),
                    "pagedown" => match current {
                        None => 0,
                        Some(row) => (row + page).min(count - 1),
                    },
                    "home" => 0,
                    _ => count - 1,
                };
                self.apply_row_click(next, Modifiers::default(), cx);
            }
            _ => {}
        }
    }

    pub fn handle_a11y_action(
        &mut self,
        action: TableA11yAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            TableA11yAction::FocusCell { line, column } => {
                if let Some(col) = column_from_a11y_key(column)
                    && let Some(vis_col) = self.layout.index_of(col)
                {
                    self.current_column_kind = col;
                    self.current_column = vis_col;
                    self.layout.ensure_column_visible(vis_col);
                }
                window.focus(&self.focus_handle, cx);
                if let Some(proxy_row) = self.row_of_key(line.0) {
                    self.apply_row_click(proxy_row, Modifiers::default(), cx);
                } else {
                    cx.notify();
                }
            }
            TableA11yAction::ScrollCellIntoView { line, column } => {
                if let Some(proxy_row) = self.row_of_key(line.0) {
                    self.layout.ensure_row_visible(proxy_row, self.row_count());
                }
                if let Some(col) = column_from_a11y_key(column)
                    && let Some(vis_col) = self.layout.index_of(col)
                {
                    self.layout.ensure_column_visible(vis_col);
                }
                cx.notify();
            }
            TableA11yAction::SetRowSelected { line, selected } => {
                let Some(proxy_row) = self.row_of_key(line.0) else {
                    return;
                };
                if selected {
                    self.apply_row_click(proxy_row, Modifiers::default(), cx);
                } else if self.model.selection().selected.contains(&LineId(line.0)) {
                    self.apply_row_click(proxy_row, Modifiers::control(), cx);
                }
            }
            TableA11yAction::SetFoldExpanded { line, expanded } => {
                let first = LineId(line.0);
                if let Some(row) = self.model.row_of(first)
                    && self.model.row_kind(row) == RowKind::GroupHeader
                {
                    if self.model.group_closed(row) == expanded {
                        cx.emit(GridToggleRequested::Group(first));
                    }
                    return;
                }
                let own = self
                    .model
                    .row_of(first)
                    .map_or(GridFoldState::NotRunFirst, |row| self.model.fold_state(row));
                if own != GridFoldState::NotRunFirst {
                    if (own == GridFoldState::Folded) == expanded {
                        self.toggle_fold(first, cx);
                    }
                } else if (self.filter.made_fold_state(first) == GridFoldState::Folded) == expanded
                {
                    self.toggle_made_run(first, cx);
                }
            }
            TableA11yAction::ScrollToNormalizedY(normalized_y) => {
                let row = self.a11y_viewport().row_for_position(normalized_y);
                self.scroll_to_top_row(row, cx);
            }
        }
    }

    fn queue_a11y_selection_announcement(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let shown = self.shown_selected_count();
        let hidden = self.hidden_selected_count();
        let i18n = self.i18n.clone();
        let announcement = self.a11y_state.update(cx, |state, cx| {
            state
                .announcements_mut()
                .on_selection_update(shown, hidden, |s, h| match &i18n {
                    Some(entity) => format_selection_announcement(entity.read(cx).runtime(), s, h),
                    None => with_bundled_i18n(|rt| format_selection_announcement(rt, s, h)),
                })
        });
        if let Some(pending) = announcement
            && let Some(host) = self.announcements.clone()
        {
            cx.defer(move |cx| {
                host.update(cx, |host, cx| match pending.politeness {
                    LivePoliteness::Polite => host.announce_polite(pending.text, cx),
                    LivePoliteness::Assertive => host.announce_assertive(pending.text, cx),
                });
            });
        }
    }
}

impl Focusable for GridView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for GridView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let popover = self.group_description_popover(window, cx);
        div()
            .size_full()
            .child(self.render_rows(window, cx))
            .children(popover)
    }
}

/// A shortcut the Grid shares with the Audio or Video panel does nothing without audio or video.
fn waits_for_media(action: &str, cx: &App) -> bool {
    let media = cx.try_global::<MediaSessionHandle>();
    let timeline = media.map(|media| media.0.read(cx).timeline());
    match hotkey_id_of(action).map(hotkey_window_of) {
        Some(HotkeyWindow::Audio) => timeline.is_none_or(|it| it.audio().is_none()),
        Some(HotkeyWindow::Video) => timeline.is_none_or(|it| it.video().is_none()),
        _ => false,
    }
}

impl GridView {
    fn filter_matches_nothing(&self) -> bool {
        self.row_count() == 0
            && self
                .last_doc
                .as_ref()
                .is_some_and(|doc| doc.lines().next().is_some())
    }

    fn render_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        if !self.has_document || self.filter_matches_nothing() {
            let (title_id, detail_id) = if !self.has_document {
                (
                    "grid-no-document-open",
                    "grid-open-a-subtitle-file-to-start",
                )
            } else {
                (
                    "grid-no-lines-match-the-filter",
                    "grid-clear-or-adjust-the-active-filter",
                )
            };
            let (title, detail) = match &self.i18n {
                Some(entity) => {
                    let rt = entity.read(cx).runtime();
                    (
                        SharedString::from(rt.get(title_id).into_owned()),
                        SharedString::from(rt.get(detail_id).into_owned()),
                    )
                }
                None => with_bundled_i18n(|rt| {
                    (
                        SharedString::from(rt.get(title_id).into_owned()),
                        SharedString::from(rt.get(detail_id).into_owned()),
                    )
                }),
            };
            return div()
                .id("subtitle-grid-empty")
                .size_full()
                .track_focus(&self.focus_handle)
                .child(EmptyStateView::new(title).with_detail(detail))
                .into_any_element();
        }

        let root = div()
            .id("subtitle-grid-root")
            .size_full()
            .track_focus(&self.focus_handle)
            .key_context("SubtitleGrid")
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if !inside {
                    this.clear_hover(cx);
                }
            }))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(Self::on_key_down))
            .when(self.own_menus, |grid| {
                grid.on_action(cx.listener(|this, _: &ShowFocusedContextMenu, window, cx| {
                    this.show_row_menu_from_keyboard(window, cx);
                }))
            })
            .child(SubtitleGridElement {
                view: cx.entity().clone(),
            })
            .children(self.hover_tooltip_cell.map(|cell| {
                let gap = px(HOVER_TOOLTIP_GAP);
                let on_minimap = cell.left() >= px(self.layout.viewport_width());
                let (corner, place) = if on_minimap {
                    (Anchor::TopRight, point(cell.left() - gap, cell.top()))
                } else {
                    (Anchor::TopLeft, point(cell.left(), cell.bottom() + gap))
                };
                let text = SharedString::from(self.hover_tooltip.clone());
                let tip = anchored()
                    .anchor(corner)
                    .position(place)
                    .position_mode(AnchoredPositionMode::Local)
                    .snap_to_window()
                    .child(tooltip_body(text, window, cx));
                div().absolute().top_0().left_0().child(deferred(tip))
            }));

        if !window.is_a11y_active() {
            return root.into_any_element();
        }

        self.ensure_a11y_strings(cx);
        let a11y_state = self.a11y_state.clone();
        let weak = cx.entity().downgrade();
        let root = attach_virtual_table_a11y(
            root,
            window,
            cx,
            a11y_state,
            || self.a11y_source_from_cached(),
            move |action, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.handle_a11y_action(action, window, cx);
                });
            },
        );
        self.queue_a11y_selection_announcement(window, cx);
        root.into_any_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteFlag {
    Note,
    Review,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LayoutCacheKey {
    width_bits: u32,
    height_bits: u32,
    row_height_bits: u32,
    room_bits: u32,
    row_count: usize,
    shown_mask: u32,
    has_qc_notes: bool,
    has_source_glyphs: bool,
    has_row_marks: bool,
    is_filtered: bool,
    widths_gen: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct PreparedRowsKey {
    structure_gen: u64,
    content_gen: u64,
    draft_gen: u64,
    selection_gen: u64,
    minimap_gen: u64,
    minimap_marks_gen: u64,
    run_marks_gen: u64,
    filter_gen: u64,
    frame_gen: u64,
    theme_gen: u64,
    made_gen: u64,
    made_cursor: Option<MadeRow>,
    row_cache_epoch: u64,
    tags_mode: GridTagsMode,
    muted_columns: bool,
    columns: Vec<GridColumn>,
    widths_bits: Vec<u32>,
    viewport_width_bits: u32,
    block_strip_bits: u32,
    qc_gutter_bits: u32,
    marks_gutter_bits: u32,
    karaoke_gutter_bits: u32,
    scale_factor_bits: u32,
}

pub(crate) struct PreparedRow {
    pub(crate) line_id: Option<LineId>,
    pub(crate) text_indent: f32,
    pub(crate) fold: GridFoldState,
    pub(crate) folded_run: bool,
    pub(crate) group_closed: Option<bool>,
    pub(crate) group_depth: usize,
    pub(crate) group_count_pill: Option<GroupCountPill>,
    pub(crate) group_band_title: Option<Arc<ShapedLine>>,
    pub(crate) group_band_span: Option<Arc<ShapedLine>>,
    pub(crate) block_mark: HiddenBlockKind,
    pub(crate) selected: bool,
    pub(crate) active: bool,
    pub(crate) is_draft: bool,
    pub(crate) unplaced_runs: bool,
    pub(crate) label_bg: hikari_grid_core::Rgb,
    pub(crate) background: Colour,
    pub(crate) label_ink: Colour,
    pub(crate) line_state: u32,
    pub(crate) cps_severity: f64,
    pub(crate) bad_wraps: bool,
    pub(crate) comparison_bg: Option<Colour>,
    pub(crate) comparison_marks: Vec<(f32, ShapedLine)>,
    pub(crate) note_flag: Option<NoteFlag>,
    pub(crate) qc_current: bool,
    pub(crate) glyph: Option<&'static str>,
    pub(crate) label: Option<MadeLabel>,
    pub(crate) included: bool,
    pub(crate) strip: Option<KaraokeStrip>,
    pub(crate) marks: Vec<(ShownMark, MarkColour)>,
    pub(crate) spell_spans: Vec<(f32, f32)>,
    pub(crate) current_spell_span: Option<(f32, f32)>,
    pub(crate) review: ReviewState,
    pub(crate) review_spans: Vec<(f32, f32)>,
    pub(crate) ai_active: bool,
    pub(crate) cells: Vec<Arc<ShapedLine>>,
}

impl PreparedRow {
    /// An empty row with default colours from `palette`.
    pub(crate) fn at(palette: &GridPalette) -> Self {
        Self {
            line_id: None,
            text_indent: 0.0,
            fold: GridFoldState::NotRunFirst,
            folded_run: false,
            group_closed: None,
            group_depth: 0,
            group_count_pill: None,
            group_band_title: None,
            group_band_span: None,
            block_mark: HiddenBlockKind::None,
            selected: false,
            active: false,
            is_draft: false,
            unplaced_runs: false,
            label_bg: palette.labels[0],
            background: palette.panel,
            label_ink: palette.text,
            line_state: 0,
            cps_severity: 0.0,
            bad_wraps: false,
            comparison_bg: None,
            comparison_marks: Vec::new(),
            note_flag: None,
            qc_current: false,
            glyph: None,
            label: None,
            included: false,
            strip: None,
            marks: Vec::new(),
            spell_spans: Vec::new(),
            current_spell_span: None,
            review: ReviewState::None,
            review_spans: Vec::new(),
            ai_active: false,
            cells: Vec::new(),
        }
    }
}

struct GridPrepaint {
    palette: GridPalette,
    underline_offset: f32,
    marks_gutter: f32,
    source_glyph_inset: f32,
    qc_gutter: f32,
    block_strip: f32,
    header_block: HiddenBlockKind,
    hovered_group: Option<LineId>,
    divider_hitboxes: Vec<Hitbox>,
    label_hitboxes: Vec<Hitbox>,
    header_cells: Vec<Arc<ShapedLine>>,
    columns: Vec<GridColumn>,
    widths: Vec<f32>,
    rows: Vec<(usize, Arc<PreparedRow>)>,
    content_x: f32,
    content_y: f32,
    viewport_width: f32,
    viewport_height: f32,
    scroll_handle: (f32, f32),
    scroll_handle_held: bool,
    row_height: f32,
    header_height: f32,
    row_count: usize,
    v_scroll_shown: bool,
    h_scroll_shown: bool,
    v_scroll_room: f32,
    minimap_mode: ScrollbarMode,
    focused: bool,
}

struct SubtitleGridElement {
    view: Entity<GridView>,
}

impl Element for SubtitleGridElement {
    type RequestLayoutState = ();
    type PrepaintState = GridPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("subtitle-grid".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let t_prepaint = std::time::Instant::now();
        let theme = active_theme(cx);
        let palette = GridPalette::from_theme(&theme);
        let (muted_columns, focused) = {
            let view = self.view.read(cx);
            (
                view.muted_number_and_times,
                view.focus_handle.is_focused(window),
            )
        };
        let program_font = UiFont::current(cx);
        let muted_font = program_font.mono_font();
        let muted_font_size = px(points_to_px((program_font.points * 12.0 / 13.0).max(8.0)));
        let ui_font = program_font.font();
        let italic_ui_font = Font {
            style: FontStyle::Italic,
            ..ui_font.clone()
        };
        let folded_run_font = Font {
            weight: FontWeight::SEMIBOLD,
            ..ui_font.clone()
        };
        let pill_font = Font {
            weight: FontWeight::MEDIUM,
            features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
            ..ui_font.clone()
        };
        let pill_font_size = px(points_to_px((program_font.points * 11.0 / 13.0).max(8.0)));
        let font_size = program_font.size;

        let vw_total = f32::from(bounds.size.width).max(1.0);
        let vh_total = f32::from(bounds.size.height).max(1.0);
        let scale_factor_bits = window.scale_factor().to_bits();
        let text_system = window.text_system().clone();

        let state = self.view.update(cx, |view, cx| {
            if let Some(entity) = view.i18n.clone() {
                let i18n_gen = entity.read(cx).generation();
                let runtime = entity.read(cx).runtime();
                view.refresh_headers_from_i18n(runtime, i18n_gen);
            }
            let size_bits = f32::from(font_size).to_bits();
            let look_unchanged = view.shaped_look.as_ref().is_some_and(|prev| {
                prev.size_bits == size_bits
                    && prev.scale_factor_bits == scale_factor_bits
                    && prev.font == ui_font
                    && prev.muted_font == muted_font
                    && prev.theme == theme
            });
            if !look_unchanged {
                view.shaped_look = Some(ShapedLook {
                    theme,
                    font: ui_font.clone(),
                    muted_font: muted_font.clone(),
                    size_bits,
                    scale_factor_bits,
                });
                view.theme_gen += 1;
                view.ellipsis_widths = [None; 4];
            }
            let runs_folded = view.model.any_run_folded();
            let fit_unchanged = view.fitted_widths_key.as_ref().is_some_and(|prev| {
                prev.headers == view.header_i18n_state
                    && prev.size_bits == size_bits
                    && prev.runs_folded == runs_folded
                    && prev.font == ui_font
            });
            if !fit_unchanged {
                let fitted = fitted_column_widths(view, &ui_font, font_size, &text_system);
                view.layout.set_fitted_widths(fitted);
                view.fitted_widths_key = Some(ColumnFitKey {
                    headers: view.header_i18n_state,
                    font: ui_font.clone(),
                    size_bits,
                    runs_folded,
                });
            }
            let origin_changed = view.origin != bounds.origin;
            let size_changed = (view.layout.total_size.width - vw_total).abs() > 0.5
                || (view.layout.total_size.height - vh_total).abs() > 0.5;
            view.origin = bounds.origin;
            if size_changed {
                view.set_size(vw_total, vh_total);
            } else {
                view.ensure_layout_current();
            }
            if window.is_a11y_active() && (origin_changed || size_changed) {
                cx.notify();
            }

            let columns = view.layout.columns().to_vec();
            let widths = view.layout.widths().to_vec();
            let content_x = view.layout.content_x;
            let content_y = view.layout.content_y;
            let viewport_width = view.layout.viewport_width();
            let viewport_height = view.layout.viewport_height();
            let scroll_handle = view.layout.scroll_handle();
            let scroll_handle_held = view.scroll_handle_grab.is_some();
            let row_height = view.layout.geometry.row_height;
            let header_height = view.layout.geometry.header_height;
            let row_count = view.row_count();
            let v_scroll_shown = view.layout.vertical_scrollbar_shown();
            let h_scroll_shown = view.layout.horizontal_scrollbar_shown();
            let v_scroll_room = view.layout.v_scrollbar_room;
            let minimap_mode = view.minimap.effective_mode(vw_total, vh_total);

            if v_scroll_shown && minimap_mode == ScrollbarMode::Minimap {
                let track_h = (viewport_height - header_height).max(1.0);
                view.minimap
                    .ensure_synced(&view.model, &view.filter, view.frame_gen, track_h);
                view.minimap
                    .ensure_strips(&palette, view.theme_gen, track_h);
            }

            let first = view.layout.geometry.first_visible_row(content_y);
            let visible_count =
                view.layout
                    .geometry
                    .visible_row_count(content_y, viewport_height, row_count);
            if view.model.has_source_rows() || view.model.fold_generated() {
                view.label_rows(first..first + visible_count, cx);
            }
            if view.made.has_info() {
                view.name_made_runs(first..first + visible_count, cx);
            }
            view.forget_made_labels();
            let row_look = RowLook {
                palette: &palette,
                number_ink: number_label_ink(palette.labels[0], &theme.roles),
                font: &ui_font,
                label_size: muted_font_size,
                font_size,
                text_system: &text_system,
                theme_gen: view.theme_gen,
            };
            let qc_gutter = view.layout.qc_gutter();
            let marks_gutter = view.layout.marks_gutter();
            let karaoke_gutter = view.layout.karaoke_gutter();
            let source_glyph_inset = view.layout.source_glyph_inset();
            let native = view.model.has_source_rows();
            let block_strip = view.layout.block_strip();
            let tags_mode = view.model.tags_mode();
            let committed_content_gen = view.model.minimap_generation();
            let draft_gen = view.model.draft_generation();
            let theme_gen = view.theme_gen;
            let comp_colours = palette.comparison;

            let rows_key = PreparedRowsKey {
                structure_gen: view.model.structure_generation(),
                content_gen: view.model.content_generation(),
                draft_gen,
                selection_gen: view.model.selection_generation(),
                minimap_gen: committed_content_gen,
                minimap_marks_gen: view.model.minimap_marks_generation(),
                run_marks_gen: view.model.run_marks_generation(),
                filter_gen: view.filter.refilter_count(),
                frame_gen: view.frame_gen,
                theme_gen,
                made_gen: view.made.generation,
                made_cursor: view.made.cursor(),
                row_cache_epoch: view.row_cache_epoch,
                tags_mode,
                muted_columns,
                columns: columns.clone(),
                widths_bits: widths.iter().map(|w| w.to_bits()).collect(),
                viewport_width_bits: viewport_width.to_bits(),
                block_strip_bits: block_strip.to_bits(),
                qc_gutter_bits: qc_gutter.to_bits(),
                marks_gutter_bits: marks_gutter.to_bits(),
                karaoke_gutter_bits: karaoke_gutter.to_bits(),
                scale_factor_bits,
            };
            let prev_rows = if view.prepared_rows_key.as_ref() == Some(&rows_key) {
                std::mem::take(&mut view.prepared_rows)
            } else {
                view.prepared_rows.clear();
                view.prepared_rows_key = Some(rows_key);
                Vec::new()
            };

            let mut prepared_rows = Vec::with_capacity(visible_count);
            for proxy_row in first..(first + visible_count) {
                if let Ok(idx) = prev_rows.binary_search_by_key(&proxy_row, |&(row, _)| row) {
                    let cached = Arc::clone(&prev_rows[idx].1);
                    if let (Some(line_id), Some(label)) = (cached.line_id, cached.label.as_ref()) {
                        view.made.label_widths.insert(line_id, label.width());
                    }
                    view.prepared_rows_reused += 1;
                    prepared_rows.push((proxy_row, cached));
                    continue;
                }
                let src = match view.filter.shown_row(proxy_row) {
                    Some(ShownRow::Line(row)) => row,
                    Some(ShownRow::Made(made)) => {
                        view.prepared_rows_built += 1;
                        let built = Arc::new(view.prepare_made_row(proxy_row, made, &row_look));
                        prepared_rows.push((proxy_row, built));
                        continue;
                    }
                    None => continue,
                };
                let Some(line_id) = view.model.line_at(src) else {
                    continue;
                };
                view.prepared_rows_built += 1;
                let comment = view.model.record_at(src).is_some_and(|line| line.comment);
                let untranslated = view.model.is_untranslated(src);
                let selected = view.model.is_selected(src);
                let active = view.model.is_active(src) && view.made.cursor().is_none();
                let on_frame = view.model.is_on_frame(src);
                let is_draft = view.model.is_draft_row(src);
                let unplaced_runs = view.model.has_unplaced_runs(src);
                let slot = label_slot(view.model.line_state_at(src));
                let label_bg = palette.labels[slot as usize];
                let comp_kind = view.model.comparison_kind(src);
                let comparison_bg = comparison_background(
                    comp_kind,
                    comment,
                    selected,
                    &comp_colours,
                    palette.comparison_selection,
                );
                let label = view.prepare_made_label(line_id, &row_look);
                let label_room = label.as_ref().map_or(0.0, MadeLabel::room);
                let source = view.model.source_row(src);
                let source_kind = source.and_then(|source| source.kind.as_ref());
                let quiet_row = matches!(
                    source_kind,
                    Some(SourceKind::Included { .. } | SourceKind::KaraokePart { .. })
                );
                let open_notes = source.map_or(&[][..], |source| source.open_notes.as_slice());
                let note_flag = if !view.model.qc_notes_at(src).is_empty()
                    || open_notes.iter().any(|note| !note.review)
                {
                    Some(NoteFlag::Note)
                } else {
                    (!open_notes.is_empty()).then_some(NoteFlag::Review)
                };
                let mut strip = None;
                let marks = view
                    .model
                    .row_marks_at(src)
                    .iter()
                    .map(|mark| (mark.kind, mark.colour))
                    .collect();

                let mut cells = Vec::with_capacity(columns.len());
                let mut comparison_marks = Vec::new();
                let mut spell_spans = Vec::new();
                let mut current_spell_span = None;
                let mut review_spans = Vec::new();
                let fold = view.model.fold_state(src);
                let folded = view.model.run_folded(src);
                let group_closed = (view.model.row_kind(src) == RowKind::GroupHeader)
                    .then(|| view.model.group_closed(src));
                let is_group_header = group_closed.is_some();
                let group_depth = view.model.group_depth_at(src);
                let background = if is_group_header {
                    if selected {
                        palette.select_bg
                    } else {
                        palette.group_header_bg
                    }
                } else {
                    row_background(&palette, proxy_row, comment, selected, on_frame)
                };
                let quiet_ink = if !(comment || untranslated || muted_columns || native) {
                    palette.text
                } else if palette
                    .muted
                    .contrast_ratio(comparison_bg.unwrap_or(background))
                    >= 4.5
                {
                    palette.muted
                } else {
                    palette.text
                };
                let row_ink = if comment || quiet_row {
                    quiet_ink
                } else {
                    palette.text
                };
                let group_count_pill = if let Some(closed) = group_closed {
                    let count = view.model.group_member_count(src);
                    if count > 0 {
                        let pill_ink = if selected {
                            palette.text
                        } else if closed {
                            palette.group_pill_ink
                        } else if palette.muted.contrast_ratio(palette.panel) >= 4.5 {
                            palette.muted
                        } else {
                            palette.text
                        };
                        let count_text = count.to_string();
                        let shaped = view.text_shape_cache.get_or_shape(
                            4,
                            pill_ink.0,
                            u32::MAX,
                            theme_gen,
                            &count_text,
                            || {
                                shape_one_line(
                                    &text_system,
                                    &count_text,
                                    &pill_font,
                                    colour_to_hsla(pill_ink),
                                    pill_font_size,
                                )
                            },
                        );
                        Some(GroupCountPill::new(shaped, selected, closed, &palette))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let group_pill_room = group_count_pill.as_ref().map_or(0.0, GroupCountPill::room);
                let mut group_band_span = if is_group_header {
                    view.model.group_time_span(src).map(|(earliest, latest)| {
                        let span_text = format!(
                            "{} – {}",
                            view.model.start_time_text(earliest, None),
                            view.model.end_time_text(latest, None)
                        );
                        let span_ink =
                            if !selected && palette.muted.contrast_ratio(background) >= 4.5 {
                                palette.muted
                            } else {
                                palette.text
                            };
                        view.text_shape_cache.get_or_shape(
                            3,
                            span_ink.0,
                            u32::MAX,
                            theme_gen,
                            &span_text,
                            || {
                                shape_one_line(
                                    &text_system,
                                    &span_text,
                                    &muted_font,
                                    colour_to_hsla(span_ink),
                                    muted_font_size,
                                )
                            },
                        )
                    })
                } else {
                    None
                };
                let group_band_title = if is_group_header {
                    let title = shown_text(&view.model, &view.row_labels, src, GridColumn::Text);
                    if title.is_empty() {
                        None
                    } else {
                        let num_w = if columns.first() == Some(&GridColumn::Number) {
                            widths[0]
                        } else {
                            0.0
                        };
                        let band_indent = (group_depth as f32) * GROUP_INDENT;
                        let base_room = (viewport_width
                            - block_strip
                            - num_w
                            - CELL_PAD_X * 2.0
                            - band_indent
                            - group_pill_room)
                            .max(0.0);
                        let span_room = group_band_span
                            .as_ref()
                            .map_or(0.0, |s| f32::from(s.width) + crate::folds::GROUP_PILL_GAP);
                        let band_room = if base_room - span_room >= 40.0 {
                            base_room - span_room
                        } else {
                            group_band_span = None;
                            base_room.max(40.0)
                        };
                        let ink_colour = palette.text;
                        let ink = colour_to_hsla(ink_colour);
                        let shaped = view.text_shape_cache.get_or_shape(
                            2,
                            ink_colour.0,
                            u32::MAX,
                            theme_gen,
                            &title,
                            || {
                                shape_one_line(
                                    &text_system,
                                    &title,
                                    &folded_run_font,
                                    ink,
                                    font_size,
                                )
                            },
                        );
                        let shaped = if f32::from(shaped.width) > band_room {
                            let tail_width = *view.ellipsis_widths[2].get_or_insert_with(|| {
                                f32::from(
                                    shape_one_line(
                                        &text_system,
                                        "\u{2026}",
                                        &folded_run_font,
                                        ink,
                                        font_size,
                                    )
                                    .width,
                                )
                            });
                            view.text_shape_cache.get_or_shape(
                                2,
                                ink_colour.0,
                                band_room.to_bits(),
                                theme_gen,
                                &title,
                                || {
                                    elided_with_tail_width(
                                        &shaped,
                                        band_room,
                                        &folded_run_font,
                                        font_size,
                                        ink,
                                        &text_system,
                                        Some(tail_width),
                                    )
                                },
                            )
                        } else {
                            shaped
                        };
                        Some(shaped)
                    }
                } else {
                    None
                };
                let row_text_indent = text_indent(&view.model, src);
                let style_bits = u8::from(comment)
                    | (u8::from(is_draft) << 1)
                    | (u8::from(quiet_ink == palette.text) << 2)
                    | (u8::from(untranslated) << 3)
                    | (u8::from(folded) << 4)
                    | (u8::from(folded && selected) << 5)
                    | (u8::from(is_group_header) << 6);

                let row_content_gen = if is_draft {
                    draft_gen
                } else {
                    committed_content_gen
                };
                for (vis_col, &col) in columns.iter().enumerate() {
                    if is_group_header {
                        cells.push(Arc::clone(&view.empty_line));
                        continue;
                    }
                    let key = ShapeKey {
                        line_id,
                        column: col,
                        tags_mode,
                        style_bits,
                        content_gen: row_content_gen,
                        theme_gen,
                    };
                    let untranslated_text = col == GridColumn::Text && untranslated;
                    let muted_cell = muted_columns
                        && matches!(
                            col,
                            GridColumn::Number | GridColumn::Start | GridColumn::End
                        );
                    let ink_colour = if col == GridColumn::Number {
                        number_label_ink(label_bg, &theme.roles)
                    } else if is_group_header && col == GridColumn::Text {
                        palette.text
                    } else if muted_cell
                        || col == GridColumn::Status
                        || (col == GridColumn::Speaker
                            && (view.model.details(src))
                                .is_none_or(|details| details.speaker.is_none()))
                    {
                        quiet_ink
                    } else if folded {
                        if selected || col == GridColumn::Text {
                            palette.text
                        } else {
                            palette.muted
                        }
                    } else if untranslated_text {
                        quiet_ink
                    } else {
                        row_ink
                    };
                    let ink = colour_to_hsla(ink_colour);
                    let (cell_font, cell_font_size, font_slot) = if muted_cell {
                        (&muted_font, muted_font_size, 3usize)
                    } else if untranslated_text {
                        (&italic_ui_font, font_size, 1usize)
                    } else if (folded || is_group_header) && col == GridColumn::Text {
                        (&folded_run_font, font_size, 2usize)
                    } else {
                        (&ui_font, font_size, 0usize)
                    };
                    let (indent, gutter) = match col {
                        GridColumn::Number => (qc_gutter, marks_gutter + karaoke_gutter),
                        GridColumn::Text => (row_text_indent, label_room + group_pill_room),
                        _ => (0.0, 0.0),
                    };
                    let room = widths[vis_col] - CELL_PAD_X * 2.0 - indent - gutter;
                    if col == GridColumn::Text
                        && let Some(SourceKind::Karaoke(syllables)) = source_kind
                    {
                        let ink = colour_to_hsla(palette.text);
                        strip = Some(view.strips.strip(
                            line_id,
                            syllables,
                            theme_gen,
                            room,
                            |text| shape_one_line(&text_system, text, &ui_font, ink, font_size),
                        ));
                        cells.push(Arc::clone(&view.empty_line));
                        continue;
                    }
                    if uses_text_shape_cache(col) {
                        let text = shown_text(&view.model, &view.row_labels, src, col);
                        if text.is_empty() {
                            cells.push(Arc::clone(&view.empty_line));
                            continue;
                        }
                        let shaped = view.text_shape_cache.get_or_shape(
                            font_slot as u8,
                            ink_colour.0,
                            u32::MAX,
                            theme_gen,
                            &text,
                            || shape_one_line(&text_system, &text, cell_font, ink, cell_font_size),
                        );
                        let shaped = if f32::from(shaped.width) > room {
                            let tail_width =
                                *view.ellipsis_widths[font_slot].get_or_insert_with(|| {
                                    f32::from(
                                        shape_one_line(
                                            &text_system,
                                            "\u{2026}",
                                            cell_font,
                                            ink,
                                            cell_font_size,
                                        )
                                        .width,
                                    )
                                });
                            view.text_shape_cache.get_or_shape(
                                font_slot as u8,
                                ink_colour.0,
                                room.to_bits(),
                                theme_gen,
                                &text,
                                || {
                                    elided_with_tail_width(
                                        &shaped,
                                        room,
                                        cell_font,
                                        cell_font_size,
                                        ink,
                                        &text_system,
                                        Some(tail_width),
                                    )
                                },
                            )
                        } else {
                            shaped
                        };
                        cells.push(shaped);
                        continue;
                    }
                    let target_width = prefix_target_width(room, f32::from(cell_font_size));
                    let shaped = view.cache.get_or_shape_for_width(key, target_width, || {
                        let text = shown_text(&view.model, &view.row_labels, src, col);
                        shape_prefix_for_room(
                            &text_system,
                            &text,
                            cell_font,
                            ink,
                            cell_font_size,
                            target_width,
                        )
                    });

                    if col == GridColumn::Text {
                        let added = view.model.review_added_words(src, added_words);
                        review_spans.extend(added.into_iter().map(|words| {
                            let x = |offset| {
                                let byte = utf16_to_utf8_offset(&shaped.text, offset);
                                f32::from(shaped.x_for_index(byte))
                            };
                            (x(words.start), x(words.end))
                        }));
                    }

                    if col == GridColumn::Text && comp_kind == ComparisonKind::Mismatch {
                        let marks = view.model.comparison_marks(src);
                        if !marks.is_empty() {
                            let text = view.model.display_text(src, col);
                            let shown_u16: Vec<u16> = text.encode_utf16().collect();
                            let halo_ink = colour_to_hsla(rgb_to_colour(comp_colours[0]));
                            for (start, end) in marks {
                                let Some(marked) =
                                    marked_run(&shown_u16, start, end, LEGACY_TEXT_UNITS)
                                else {
                                    continue;
                                };
                                let b_start = utf16_to_utf8_offset(&text, marked.start);
                                let b_end =
                                    utf16_to_utf8_offset(&text, marked.start + marked.length);
                                let run = &text[b_start..b_end];
                                if run.is_empty() {
                                    continue;
                                }
                                let run = if run == " " { "_" } else { run };
                                let before = if marked.start > 0 {
                                    let shaped_byte =
                                        utf16_to_utf8_offset(&shaped.text, marked.start);
                                    f32::from(shaped.x_for_index(shaped_byte))
                                } else {
                                    0.0
                                };
                                let halo = shape_one_line(
                                    &text_system,
                                    run,
                                    cell_font,
                                    halo_ink,
                                    font_size,
                                );
                                comparison_marks.push((before, halo));
                            }
                        }
                    }

                    let shaped = if f32::from(shaped.width) > room {
                        let elided_key = ElidedKey {
                            cell: key,
                            room_bits: room.to_bits(),
                        };
                        let tail_width =
                            *view.ellipsis_widths[font_slot].get_or_insert_with(|| {
                                f32::from(
                                    shape_one_line(
                                        &text_system,
                                        "\u{2026}",
                                        cell_font,
                                        ink,
                                        cell_font_size,
                                    )
                                    .width,
                                )
                            });
                        view.elided_cache.get_or_shape(elided_key, || {
                            elided_with_tail_width(
                                &shaped,
                                room,
                                cell_font,
                                cell_font_size,
                                ink,
                                &text_system,
                                Some(tail_width),
                            )
                        })
                    } else {
                        shaped
                    };

                    if col == GridColumn::Text {
                        let marks = view.model.spell_marks_at(src);
                        let current_mark = view.model.current_spell_mark_at(src);
                        if !marks.is_empty() || current_mark.is_some() {
                            let text = view.model.display_text(src, col);
                            for (u16_start, u16_end_incl) in marks {
                                let b_start = utf16_to_utf8_offset(&shaped.text, u16_start);
                                let b_end = utf16_to_utf8_offset(&shaped.text, u16_end_incl + 1);
                                let x0 = f32::from(shaped.x_for_index(b_start));
                                let x1 = f32::from(shaped.x_for_index(b_end));
                                if x1 > x0 {
                                    spell_spans.push((x0, x1));
                                }
                            }
                            if let Some((u16_start, u16_end_incl)) = current_mark {
                                let b_start = utf16_to_utf8_offset(&text, u16_start);
                                let b_end =
                                    utf16_to_utf8_offset(&text, u16_end_incl.saturating_add(1))
                                        .max(b_start);
                                let word = text[b_start..b_end].trim_end_matches(|c: char| {
                                    c.is_ascii_whitespace() || c == '\x0b'
                                });
                                let trimmed_u16_end = u16_start + word.encode_utf16().count();
                                let s_start = utf16_to_utf8_offset(&shaped.text, u16_start);
                                let s_end = utf16_to_utf8_offset(&shaped.text, trimmed_u16_end);
                                let x0 = f32::from(shaped.x_for_index(s_start));
                                let x1 = f32::from(shaped.x_for_index(s_end));
                                if x1 > x0 {
                                    current_spell_span = Some((x0, x1));
                                }
                            }
                        }
                    }

                    cells.push(shaped);
                }

                prepared_rows.push((
                    proxy_row,
                    Arc::new(PreparedRow {
                        line_id: Some(line_id),
                        text_indent: row_text_indent,
                        fold,
                        folded_run: folded,
                        group_closed,
                        group_depth,
                        group_count_pill,
                        group_band_title,
                        group_band_span,
                        block_mark: view.model.block_mark(src),
                        selected,
                        active,
                        is_draft,
                        unplaced_runs,
                        label_bg,
                        background,
                        label_ink: if is_group_header {
                            palette.text
                        } else {
                            number_label_ink(label_bg, &theme.roles)
                        },
                        line_state: view.model.line_state_at(src),
                        cps_severity: view.model.cps_severity_at(src),
                        bad_wraps: view.model.bad_wraps_at(src),
                        comparison_bg,
                        comparison_marks,
                        note_flag,
                        qc_current: view.model.qc_current_at(src),
                        glyph: match source.and_then(|source| source.tool) {
                            Some(tool) => Some(tool_icon(tool)),
                            None => matches!(source_kind, Some(SourceKind::Karaoke(_)))
                                .then_some(KARAOKE_ICON),
                        },
                        label,
                        included: matches!(source_kind, Some(SourceKind::Included { .. })),
                        strip,
                        marks,
                        spell_spans,
                        current_spell_span,
                        review: view.model.review_state(src),
                        review_spans,
                        ai_active: view.ai_active_lines.contains(&line_id),
                        cells,
                    }),
                ));
            }
            view.prepared_rows = prepared_rows.clone();

            let header_state = view.header_i18n_state;
            if view.header_cache_key.0 != theme_gen
                || view.header_cache_key.1 != header_state
                || view.header_cache_key.2 != columns
            {
                view.header_cache = columns
                    .iter()
                    .map(|&col| {
                        Arc::new(shape_one_line(
                            &text_system,
                            view.header_text_for(col),
                            &ui_font,
                            colour_to_hsla(palette.muted),
                            font_size,
                        ))
                    })
                    .collect();
                view.header_cache_key = (theme_gen, header_state, columns.clone());
            }
            if view.header_cells_key != view.header_cache_key || view.header_cells_widths != widths
            {
                view.header_cells_cache = view
                    .header_cache
                    .iter()
                    .zip(&widths)
                    .map(|(shaped, &w)| {
                        let room = w - 2.0 * CELL_PAD_X;
                        if f32::from(shaped.width) > room {
                            Arc::new(elided(
                                shaped,
                                room,
                                &ui_font,
                                font_size,
                                colour_to_hsla(palette.muted),
                                &text_system,
                            ))
                        } else {
                            Arc::clone(shaped)
                        }
                    })
                    .collect();
                view.header_cells_widths = widths.clone();
                view.header_cells_key = view.header_cache_key.clone();
            }

            view.last_prepaint_ms = t_prepaint.elapsed().as_secs_f64() * 1000.0;
            view.last_painted_rows = prepared_rows.len();

            GridPrepaint {
                palette,
                underline_offset: f32::from(font_size) * UNDERLINE_OFFSET_EM,
                marks_gutter,
                source_glyph_inset,
                qc_gutter,
                block_strip,
                header_block: view.model.header_block(),
                hovered_group: view.hovered_group,
                divider_hitboxes: Vec::new(),
                label_hitboxes: Vec::new(),
                header_cells: view.header_cells_cache.clone(),
                columns,
                widths,
                rows: prepared_rows,
                content_x,
                content_y,
                viewport_width,
                viewport_height,
                scroll_handle,
                scroll_handle_held,
                row_height,
                header_height,
                row_count,
                v_scroll_shown,
                h_scroll_shown,
                v_scroll_room,
                minimap_mode,
                focused,
            }
        });

        let mut prepaint = state;
        let mut x = prepaint.block_strip - prepaint.content_x;
        for &w in &prepaint.widths {
            x += w;
            if x < prepaint.block_strip {
                continue;
            }
            let div_bounds = Bounds::new(
                point(bounds.origin.x + px(x - 4.0), bounds.origin.y),
                size(px(8.0), px(prepaint.header_height)),
            );
            prepaint
                .divider_hitboxes
                .push(window.insert_hitbox(div_bounds, HitboxBehavior::Normal));
        }
        let body = Bounds::new(
            point(
                bounds.origin.x,
                bounds.origin.y + px(prepaint.header_height),
            ),
            size(
                px(prepaint.viewport_width),
                px(prepaint.viewport_height - prepaint.header_height),
            ),
        );
        let labels = self.view.read(cx).made_label_bounds();
        let hitboxes = labels.map(|label| (label + bounds.origin).intersect(&body));
        prepaint.label_hitboxes = hitboxes
            .map(|label| window.insert_hitbox(label, HitboxBehavior::Normal))
            .collect();
        for &(proxy_row, ref row) in &prepaint.rows {
            let row_y = prepaint.header_height + (proxy_row as f32) * prepaint.row_height
                - prepaint.content_y;
            if row.group_closed.is_some() {
                let rect = Bounds::new(
                    point(
                        bounds.origin.x + px(prepaint.block_strip),
                        bounds.origin.y + px(row_y),
                    ),
                    size(
                        px((prepaint.viewport_width - prepaint.block_strip).max(0.0)),
                        px(prepaint.row_height),
                    ),
                )
                .intersect(&body);
                if f32::from(rect.size.width) > 0.0 && f32::from(rect.size.height) > 0.0 {
                    prepaint
                        .label_hitboxes
                        .push(window.insert_hitbox(rect, HitboxBehavior::Normal));
                }
            }
            if prepaint.block_strip > 0.0 && row.block_mark != HiddenBlockKind::None {
                let border = row_y + prepaint.row_height;
                let rect = Bounds::new(
                    point(bounds.origin.x, bounds.origin.y + px(border - 5.0)),
                    size(px(prepaint.block_strip), px(10.0)),
                )
                .intersect(&body);
                if f32::from(rect.size.width) > 0.0 && f32::from(rect.size.height) > 0.0 {
                    prepaint
                        .label_hitboxes
                        .push(window.insert_hitbox(rect, HitboxBehavior::Normal));
                }
            }
        }
        if prepaint.block_strip > 0.0 && prepaint.header_block != HiddenBlockKind::None {
            let rect = Bounds::new(
                point(
                    bounds.origin.x,
                    bounds.origin.y + px(prepaint.header_height - 5.0),
                ),
                size(px(prepaint.block_strip), px(10.0)),
            );
            prepaint
                .label_hitboxes
                .push(window.insert_hitbox(rect, HitboxBehavior::Normal));
        }

        prepaint
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let t_paint = std::time::Instant::now();
        let palette = prepaint.palette;
        let ox = f32::from(bounds.origin.x);
        let oy = f32::from(bounds.origin.y);
        let vw = prepaint.viewport_width;
        let vh = prepaint.viewport_height;
        let rh = prepaint.row_height;
        let hh = prepaint.header_height;
        let strip = prepaint.block_strip;
        let columns_left = ox + strip - prepaint.content_x;

        for hitbox in &prepaint.divider_hitboxes {
            window.set_cursor_style(CursorStyle::ResizeLeftRight, hitbox);
        }
        for hitbox in &prepaint.label_hitboxes {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }

        window.paint_quad(fill(bounds, colour_to_hsla(palette.panel)));

        let body_bounds = Bounds::new(
            point(px(ox), px(oy + hh)),
            size(px(vw), px((vh - hh).max(0.0))),
        );
        window.with_content_mask(
            Some(ContentMask {
                bounds: body_bounds,
            }),
            |window| {
                let row_y_of =
                    |proxy_row: usize| oy + hh + (proxy_row as f32) * rh - prepaint.content_y;
                let number_col = prepaint
                    .columns
                    .iter()
                    .enumerate()
                    .find_map(|(vis_col, &col)| {
                        if col != GridColumn::Number {
                            return None;
                        }
                        let col_x = columns_left + prepaint.widths[..vis_col].iter().sum::<f32>();
                        let w = prepaint.widths[vis_col];
                        (col_x + w >= ox + strip && col_x <= ox + vw).then_some((col_x, w))
                    });
                let cps_col = prepaint
                    .columns
                    .iter()
                    .enumerate()
                    .find_map(|(vis_col, &col)| {
                        if col != GridColumn::Cps {
                            return None;
                        }
                        let col_x = columns_left + prepaint.widths[..vis_col].iter().sum::<f32>();
                        let w = prepaint.widths[vis_col];
                        (col_x + w >= ox + strip && col_x <= ox + vw).then_some((col_x, w))
                    });
                let wraps_col = prepaint
                    .columns
                    .iter()
                    .enumerate()
                    .find_map(|(vis_col, &col)| {
                        if col != GridColumn::Wraps {
                            return None;
                        }
                        let col_x = columns_left + prepaint.widths[..vis_col].iter().sum::<f32>();
                        let w = prepaint.widths[vis_col];
                        (col_x + w >= ox + strip && col_x <= ox + vw).then_some((col_x, w))
                    });

                window.paint_layer(|window| {
                    for (proxy_row, row) in &prepaint.rows {
                        let row_y = row_y_of(*proxy_row);
                        let row_bounds =
                            Bounds::new(point(px(ox), px(row_y)), size(px(vw), px(rh)));
                        let bg = if row.group_closed.is_some()
                            && !row.selected
                            && prepaint.hovered_group == row.line_id
                        {
                            palette.group_header_hover_bg
                        } else {
                            row.background
                        };
                        if bg != palette.panel {
                            window.paint_quad(fill(row_bounds, colour_to_hsla(bg)));
                        }
                        if row.ai_active {
                            if palette.is_high_contrast {
                                window.paint_quad(outline(
                                    row_bounds,
                                    colour_to_hsla(palette.accent),
                                    gpui::BorderStyle::Solid,
                                ));
                            } else {
                                window.paint_quad(fill(
                                    row_bounds,
                                    colour_to_hsla(palette.accent.with_alpha(28)),
                                ));
                            }
                            window.paint_quad(fill(
                                Bounds::new(point(px(ox), px(row_y)), size(px(3.0), px(rh))),
                                colour_to_hsla(palette.accent),
                            ));
                        }
                        if let Some(comp) = row.comparison_bg {
                            let from = columns_left
                                + if prepaint.columns.first() == Some(&GridColumn::Number) {
                                    prepaint.widths[0]
                                } else {
                                    0.0
                                };
                            let from = from.max(ox + strip);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(from), px(row_y)),
                                    size(px(ox + vw - from), px(rh)),
                                ),
                                colour_to_hsla(comp),
                            ));
                        }
                    }

                    if let Some((num_x, num_w)) = number_col {
                        let mut run: Option<(f32, f32, hikari_grid_core::Rgb)> = None;
                        for (proxy_row, row) in &prepaint.rows {
                            let row_y = row_y_of(*proxy_row);
                            if row.group_closed.is_some() {
                                if let Some((start_y, end_y, bg)) = run.take() {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(num_x), px(start_y)),
                                            size(px(num_w), px(end_y - start_y)),
                                        ),
                                        rgb_to_hsla(bg),
                                    ));
                                }
                                continue;
                            }
                            match run {
                                Some((start_y, end_y, bg))
                                    if bg == row.label_bg && (row_y - end_y).abs() <= 0.5 =>
                                {
                                    run = Some((start_y, row_y + rh, bg));
                                }
                                Some((start_y, end_y, bg)) => {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(num_x), px(start_y)),
                                            size(px(num_w), px(end_y - start_y)),
                                        ),
                                        rgb_to_hsla(bg),
                                    ));
                                    run = Some((row_y, row_y + rh, row.label_bg));
                                }
                                None => run = Some((row_y, row_y + rh, row.label_bg)),
                            }
                        }
                        if let Some((start_y, end_y, bg)) = run {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(num_x), px(start_y)),
                                    size(px(num_w), px(end_y - start_y)),
                                ),
                                rgb_to_hsla(bg),
                            ));
                        }
                    }

                    if let Some((col_x, w)) = cps_col {
                        for (proxy_row, row) in &prepaint.rows {
                            if row.cps_severity > 0.0 {
                                let row_y = row_y_of(*proxy_row);
                                let alpha = f64::from(palette.grid_warning.a()) * row.cps_severity;
                                let tint = palette
                                    .grid_warning
                                    .with_alpha(alpha.round().clamp(0.0, 255.0) as u8);
                                window.paint_quad(fill(
                                    Bounds::new(point(px(col_x), px(row_y)), size(px(w), px(rh))),
                                    colour_to_hsla(tint),
                                ));
                            }
                        }
                    }
                    if let Some((col_x, w)) = wraps_col {
                        for (proxy_row, row) in &prepaint.rows {
                            if row.bad_wraps {
                                let row_y = row_y_of(*proxy_row);
                                window.paint_quad(fill(
                                    Bounds::new(point(px(col_x), px(row_y)), size(px(w), px(rh))),
                                    colour_to_hsla(palette.grid_warning),
                                ));
                            }
                        }
                    }
                });

                let mut prev_group_proxy: Option<usize> = None;
                for (proxy_row, row) in &prepaint.rows {
                    let row_y = row_y_of(*proxy_row);
                    let row_bounds = Bounds::new(point(px(ox), px(row_y)), size(px(vw), px(rh)));
                    let row_bg = if row.group_closed.is_some()
                        && !row.selected
                        && prepaint.hovered_group == row.line_id
                    {
                        palette.group_header_hover_bg
                    } else {
                        row.background
                    };

                    let mut col_x = columns_left;
                    for (vis_col, &w) in prepaint.widths.iter().enumerate() {
                        let col = prepaint.columns[vis_col];
                        if col_x + w < ox + strip || col_x > ox + vw {
                            col_x += w;
                            continue;
                        }
                        let cell_bounds =
                            Bounds::new(point(px(col_x), px(row_y)), size(px(w), px(rh)));

                        if col == GridColumn::Number {
                            paint_group_number_rail(
                                window,
                                cell_bounds,
                                row.group_closed.is_some(),
                                row.group_depth,
                                row.selected,
                                &palette,
                            );
                            paint_number_cell(
                                window,
                                cell_bounds,
                                row,
                                &palette,
                                prepaint.marks_gutter,
                            );
                            let review_colour = match row.review {
                                ReviewState::None => None,
                                ReviewState::Waiting => Some(palette.accent),
                                ReviewState::EditedSince => Some(palette.warning),
                            };
                            if let Some(colour) = review_colour {
                                window.paint_quad(fill(
                                    Bounds::new(cell_bounds.origin, size(px(3.0), px(rh))),
                                    colour_to_hsla(colour),
                                ));
                            }
                            if let Some(icon) = row.glyph {
                                let right = prepaint.source_glyph_inset;
                                paint_source_glyph(
                                    window,
                                    cell_bounds,
                                    right,
                                    icon,
                                    row.label_ink,
                                    cx,
                                );
                            }
                            if let Some(closed) = row.group_closed {
                                let chevron_bg =
                                    if !row.selected && prepaint.hovered_group == row.line_id {
                                        palette.group_header_hover_bg
                                    } else {
                                        row.background
                                    };
                                let chevron_ink = if row.selected
                                    || prepaint.hovered_group == row.line_id
                                    || palette.is_high_contrast
                                {
                                    palette.text
                                } else if palette.accent.contrast_ratio(chevron_bg) >= 4.5 {
                                    palette.accent
                                } else {
                                    palette.text
                                };
                                let right_gutter = prepaint.marks_gutter
                                    + if row.is_draft || (row.line_state & 3) != 0 {
                                        11.0
                                    } else {
                                        0.0
                                    };
                                paint_group_chevron(
                                    window,
                                    cell_bounds,
                                    prepaint.qc_gutter,
                                    right_gutter,
                                    row.group_depth,
                                    closed,
                                    chevron_ink,
                                );
                            }
                        }
                        if row.group_closed.is_some() {
                            col_x += w;
                            continue;
                        }
                        if col == GridColumn::Text && row.group_depth > 0 {
                            paint_group_text_guides(
                                window,
                                cell_bounds,
                                ox + strip,
                                row.group_depth,
                                row.fold != GridFoldState::NotRunFirst,
                                &palette,
                            );
                        }
                        let indent = match col {
                            GridColumn::Number => prepaint.qc_gutter,
                            GridColumn::Text => row.text_indent,
                            _ => 0.0,
                        };
                        let text_x = col_x + CELL_PAD_X + indent;
                        let label = row.label.as_ref().filter(|_| col == GridColumn::Text);
                        let label_room = label.map_or(0.0, MadeLabel::room);
                        let pill_room = if col == GridColumn::Text {
                            row.group_count_pill
                                .as_ref()
                                .map_or(0.0, GroupCountPill::room)
                        } else {
                            0.0
                        };
                        let text_room = w - CELL_PAD_X * 2.0 - indent - label_room - pill_room;
                        if col == GridColumn::Text && row.fold != GridFoldState::NotRunFirst {
                            let folded = row.fold == GridFoldState::Folded;
                            paint_fold_arrow(window, cell_bounds, folded, palette.text);
                        }

                        if col == GridColumn::Text && !row.review_spans.is_empty() {
                            let height = row
                                .cells
                                .get(vis_col)
                                .map_or(rh, |s| f32::from(s.ascent + s.descent));
                            let top = row_y + (rh - height) / 2.0;
                            for &(from, to) in &row.review_spans {
                                let to = to.min(text_room);
                                if to <= from {
                                    continue;
                                }
                                let mut paint = |y: f32, height: f32, colour: Colour| {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(text_x + from), px(y)),
                                            size(px(to - from), px(height)),
                                        ),
                                        colour_to_hsla(colour),
                                    ));
                                };
                                paint(top, height, palette.success.with_alpha(REVIEW_FILL_ALPHA));
                                paint(top + height - 1.0, 1.0, palette.success);
                            }
                        }

                        if col == GridColumn::Text && !row.spell_spans.is_empty() {
                            let visible_left = (ox + strip).max(text_x);
                            let visible_right = (ox + vw).min(text_x + text_room.max(0.0));
                            let wave_color = colour_to_hsla(palette.spell_wave);
                            let (ascent, descent) = row
                                .cells
                                .get(vis_col)
                                .map_or((rh, 0.0), |s| (f32::from(s.ascent), f32::from(s.descent)));
                            let baseline = row_y + (rh - ascent - descent) / 2.0 + ascent;
                            let wave_y =
                                (baseline + prepaint.underline_offset + 2.0).min(row_y + rh - 1.0);
                            for &(rel_x0, rel_x1) in &row.spell_spans {
                                let mut x = (text_x + rel_x0).max(visible_left);
                                let end_x = (text_x + rel_x1).min(visible_right);
                                if end_x <= x {
                                    continue;
                                }
                                let mut wave = PathBuilder::stroke(px(1.0));
                                wave.move_to(point(px(x), px(wave_y)));
                                let mut up = true;
                                while x < end_x {
                                    x = (x + 3.0).min(end_x);
                                    let y = if up { wave_y - 2.5 } else { wave_y };
                                    wave.line_to(point(px(x), px(y)));
                                    up = !up;
                                }
                                if let Ok(wave) = wave.build() {
                                    window.paint_path(wave, wave_color);
                                }
                            }
                        }

                        if col == GridColumn::Text
                            && let Some((rel_x0, rel_x1)) = row.current_spell_span
                            && text_room > 0.0
                        {
                            let visible_left = (ox + strip).max(text_x);
                            let visible_right = (ox + vw).min(text_x + text_room);
                            let clipped_x0 = (text_x + rel_x0).max(visible_left);
                            let clipped_x1 = (text_x + rel_x1).min(visible_right);
                            if clipped_x1 > clipped_x0 {
                                let text_bounds = Bounds::new(
                                    point(px(text_x), px(row_y)),
                                    size(px(text_room), px(rh)),
                                );
                                let font_height = row
                                    .cells
                                    .get(vis_col)
                                    .map_or(rh, |s| f32::from(s.ascent + s.descent));
                                let ring = Bounds::new(
                                    point(
                                        px(clipped_x0 - 1.0),
                                        px(row_y + (rh - font_height) / 2.0),
                                    ),
                                    size(px(clipped_x1 - clipped_x0 + 2.0), px(font_height)),
                                );
                                let (mark_bounds, border_width) = if palette.is_high_contrast {
                                    (ring, px(1.0))
                                } else {
                                    (ring.inset(px(0.5)), px(0.0))
                                };
                                window.with_content_mask(
                                    Some(ContentMask {
                                        bounds: text_bounds,
                                    }),
                                    |window| {
                                        window.paint_quad(gpui::quad(
                                            mark_bounds,
                                            px(2.0),
                                            colour_to_hsla(palette.current_spell_fill),
                                            border_width,
                                            colour_to_hsla(palette.danger),
                                            gpui::BorderStyle::Solid,
                                        ));
                                    },
                                );
                            }
                        }

                        if col == GridColumn::Text
                            && !row.comparison_marks.is_empty()
                            && text_room > 0.0
                        {
                            let text_bounds = Bounds::new(
                                point(px(text_x), px(row_y)),
                                size(px(text_room), px(rh)),
                            );
                            window.with_content_mask(
                                Some(ContentMask {
                                    bounds: text_bounds,
                                }),
                                |window| {
                                    for (before, halo) in &row.comparison_marks {
                                        let base_x = text_x + *before;
                                        for (dx, dy) in
                                            [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
                                        {
                                            let _ = halo.paint(
                                                point(px(base_x + dx), px(row_y + dy)),
                                                px(rh),
                                                TextAlign::Left,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                    }
                                },
                            );
                        }

                        if col == GridColumn::Text
                            && let Some(strip) = &row.strip
                        {
                            let area = Bounds::new(
                                point(px(text_x), px(row_y)),
                                size(px(text_room.max(0.0)), px(rh)),
                            );
                            strip.paint(area, &palette, window, cx);
                        }

                        if let Some(shaped) = row.cells.get(vis_col)
                            && !shaped.text.is_empty()
                        {
                            let origin = point(px(text_x), px(row_y));
                            if f32::from(shaped.width) > text_room.max(1.0) {
                                window.with_content_mask(
                                    Some(ContentMask {
                                        bounds: cell_bounds,
                                    }),
                                    |window| {
                                        let _ = shaped.paint(
                                            origin,
                                            px(rh),
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                    },
                                );
                            } else {
                                let _ =
                                    shaped.paint(origin, px(rh), TextAlign::Left, None, window, cx);
                            }
                        }

                        if let Some(label) = label {
                            label.paint(cell_bounds, &palette, window, cx);
                        }

                        if col == GridColumn::Text
                            && let Some(pill) = &row.group_count_pill
                        {
                            let title_width =
                                row.cells.get(vis_col).map_or(0.0, |s| f32::from(s.width));
                            pill.paint(cell_bounds, text_x, title_width, window, cx);
                        }

                        if col == GridColumn::Text && row.unplaced_runs {
                            let right = col_x + w - 1.0;
                            let mut corner = gpui::PathBuilder::fill();
                            corner.move_to(point(px(right - 7.0), px(row_y + 1.0)));
                            corner.line_to(point(px(right), px(row_y + 1.0)));
                            corner.line_to(point(px(right), px(row_y + 8.0)));
                            corner.close();
                            if let Ok(path) = corner.build() {
                                window.paint_path(path, colour_to_hsla(palette.accent));
                            }
                        }

                        col_x += w;
                    }

                    if row.group_closed.is_some() {
                        let band_x = if prepaint.columns.first() == Some(&GridColumn::Number) {
                            (columns_left + prepaint.widths[0]).max(ox + strip)
                        } else {
                            ox + strip
                        };
                        let band_w = (ox + vw - band_x).max(0.0);
                        if band_w > 0.0 {
                            let band_bounds =
                                Bounds::new(point(px(band_x), px(row_y)), size(px(band_w), px(rh)));
                            window.with_content_mask(
                                Some(ContentMask {
                                    bounds: band_bounds,
                                }),
                                |window| {
                                    if row.group_depth > 0 {
                                        paint_group_text_guides(
                                            window,
                                            band_bounds,
                                            ox + strip,
                                            row.group_depth,
                                            false,
                                            &palette,
                                        );
                                    }
                                    let title_x = band_x
                                        + CELL_PAD_X
                                        + (row.group_depth as f32) * GROUP_INDENT;
                                    let title_w = if let Some(title) = &row.group_band_title {
                                        let _ = title.paint(
                                            point(px(title_x), px(row_y)),
                                            px(rh),
                                            TextAlign::Left,
                                            None,
                                            window,
                                            cx,
                                        );
                                        f32::from(title.width)
                                    } else {
                                        0.0
                                    };
                                    let mut after_left = title_x + title_w;
                                    if let Some(pill) = &row.group_count_pill {
                                        pill.paint(band_bounds, title_x, title_w, window, cx);
                                        after_left += pill.room();
                                    }
                                    if let Some(span) = &row.group_band_span {
                                        let span_w = f32::from(span.width);
                                        let span_x = ox + vw - CELL_PAD_X - span_w;
                                        if span_x >= after_left + crate::folds::GROUP_PILL_GAP {
                                            let _ = span.paint(
                                                point(px(span_x), px(row_y)),
                                                px(rh),
                                                TextAlign::Left,
                                                None,
                                                window,
                                                cx,
                                            );
                                        }
                                    }
                                },
                            );
                        }
                    }

                    if strip > 0.0 {
                        window.paint_quad(fill(
                            Bounds::new(row_bounds.origin, size(px(strip), px(rh))),
                            colour_to_hsla(row_bg),
                        ));
                    }
                    if row.included {
                        let stripe =
                            Bounds::new(point(px(ox + strip), px(row_y)), size(px(3.0), px(rh)));
                        window.paint_quad(fill(stripe, colour_to_hsla(palette.line)));
                    }
                    if row.group_closed.is_some() {
                        let sep = colour_to_hsla(palette.line);
                        let sep_w = (vw - strip).max(0.0);
                        if prev_group_proxy != Some(proxy_row.wrapping_sub(1)) {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(ox + strip), px(row_y)),
                                    size(px(sep_w), px(1.0)),
                                ),
                                sep,
                            ));
                        }
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(ox + strip), px(row_y + rh - 1.0)),
                                size(px(sep_w), px(1.0)),
                            ),
                            sep,
                        ));
                        prev_group_proxy = Some(*proxy_row);
                    }
                    if row.folded_run {
                        paint_folded_edges(window, row_bounds, palette.line);
                    }

                    if row.active && prepaint.focused {
                        let inner = Bounds::new(
                            point(px(ox + 1.0), px(row_y + 1.0)),
                            size(px(vw - 2.0), px(rh - 2.0)),
                        );
                        window.paint_quad(outline(
                            inner,
                            colour_to_hsla(palette.focus),
                            gpui::BorderStyle::Solid,
                        ));
                    }
                    if row.selected {
                        let bar = Bounds::new(point(px(ox), px(row_y)), size(px(3.0), px(rh)));
                        window.paint_quad(fill(bar, colour_to_hsla(palette.accent)));
                    }
                    if row.active {
                        window.paint_quad(outline(
                            row_bounds,
                            colour_to_hsla(palette.accent),
                            gpui::BorderStyle::Solid,
                        ));
                    }
                }
                if strip > 0.0 {
                    for (proxy_row, row) in &prepaint.rows {
                        if row.block_mark != HiddenBlockKind::None {
                            let border = row_y_of(*proxy_row) + rh;
                            paint_block_mark(
                                window,
                                ox,
                                border,
                                strip,
                                vw,
                                row.block_mark,
                                &palette,
                            );
                        }
                    }
                }
            },
        );

        let header_bounds = Bounds::new(point(px(ox), px(oy)), size(px(vw), px(hh)));
        window.paint_quad(fill(header_bounds, colour_to_hsla(palette.raised)));
        window.with_content_mask(
            Some(ContentMask {
                bounds: header_bounds,
            }),
            |window| {
                let mut col_x = columns_left;
                for (vis_col, &w) in prepaint.widths.iter().enumerate() {
                    if let Some(shaped) = prepaint.header_cells.get(vis_col) {
                        let origin = point(px(col_x + CELL_PAD_X), px(oy));
                        let _ = shaped.paint(origin, px(hh), TextAlign::Left, None, window, cx);
                    }
                    col_x += w;
                    if vis_col + 1 < prepaint.widths.len() {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(col_x.round() - 1.0), px(oy + 4.0)),
                                size(px(1.0), px(hh - 8.0)),
                            ),
                            colour_to_hsla(palette.line),
                        ));
                    }
                }
            },
        );
        if strip > 0.0 {
            window.paint_quad(fill(
                Bounds::new(header_bounds.origin, size(px(strip), px(hh))),
                colour_to_hsla(palette.raised),
            ));
            paint_block_mark(
                window,
                ox,
                oy + hh,
                strip,
                vw,
                prepaint.header_block,
                &palette,
            );
        }

        if prepaint.v_scroll_shown {
            let track_x = ox + vw;
            let track_y = oy + hh;
            let track_w = prepaint.v_scroll_room;
            let track_h = (vh - hh).max(1.0);
            let track_bounds = Bounds::new(
                point(px(track_x), px(track_y)),
                size(px(track_w), px(track_h)),
            );
            window.paint_quad(fill(track_bounds, colour_to_hsla(palette.panel)));

            if prepaint.minimap_mode == ScrollbarMode::Minimap {
                let view_ref = self.view.read(cx);
                let strips = view_ref.minimap.cached_strips();
                if !strips.search_hits.is_empty()
                    || !strips.overlaps.is_empty()
                    || !strips.body.is_empty()
                {
                    let body_x = track_x + MINIMAP_EDGE_MARK;
                    let body_w = (track_w - 2.0 * MINIMAP_EDGE_MARK).max(2.0);
                    let search_colour = colour_to_hsla(palette.accent);
                    let overlap_colour = colour_to_hsla(palette.warning);
                    window.paint_layer(|window| {
                        for &(y_offset, height) in &strips.search_hits {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(track_x), px(track_y + y_offset)),
                                    size(px(MINIMAP_EDGE_MARK), px(height)),
                                ),
                                search_colour,
                            ));
                        }
                        for &(y_offset, height) in &strips.overlaps {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(
                                        px(track_x + track_w - MINIMAP_EDGE_MARK),
                                        px(track_y + y_offset),
                                    ),
                                    size(px(MINIMAP_EDGE_MARK), px(height)),
                                ),
                                overlap_colour,
                            ));
                        }
                        for strip in &strips.body {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(body_x), px(track_y + strip.y_offset)),
                                    size(px(body_w), px(strip.height)),
                                ),
                                colour_to_hsla(strip.colour),
                            ));
                        }
                    });
                }
            }

            let slider = {
                let view_ref = self.view.read(cx);
                MinimapState::slider_bounds(
                    track_x + 1.0,
                    track_y,
                    (track_w - 2.0).max(4.0),
                    track_h,
                    &view_ref.layout,
                    prepaint.row_count,
                )
            };
            let slider_fill = if palette.is_high_contrast {
                palette.focus.with_alpha(120)
            } else {
                palette.muted.with_alpha(96)
            };
            window.paint_quad(fill(slider, colour_to_hsla(slider_fill)));
            window.paint_quad(outline(
                slider,
                colour_to_hsla(palette.line),
                gpui::BorderStyle::Solid,
            ));
        }

        if prepaint.h_scroll_shown {
            let track_y = oy + vh;
            let track_bounds =
                Bounds::new(point(px(ox), px(track_y)), size(px(vw), px(SCROLLBAR_ROOM)));
            window.paint_quad(fill(track_bounds, colour_to_hsla(palette.panel)));
            let (left, width) = prepaint.scroll_handle;
            let handle = if prepaint.scroll_handle_held {
                palette.text.with_alpha(230)
            } else {
                palette.muted.with_alpha(140)
            };
            window.paint_quad(fill(
                Bounds::new(
                    point(px(ox + left), px(track_y + 3.0)),
                    size(px(width), px(SCROLLBAR_ROOM - 6.0)),
                ),
                colour_to_hsla(handle),
            ));
        }

        if self.view.read(cx).scroll_bar_held() {
            let view = self.view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.capture() {
                    view.update(cx, |view, cx| view.drag_scroll_bar(event, cx));
                }
            });
            let view = self.view.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                if phase.capture() && event.button == MouseButton::Left {
                    view.update(cx, |view, cx| view.release_scroll_bar(cx));
                }
            });
        }

        let elapsed = t_paint.elapsed().as_secs_f64() * 1000.0;
        self.view.update(cx, |view, _| {
            view.paint_count += 1;
            view.last_paint_ms = elapsed;
        });
    }
}

pub(crate) fn row_background(
    palette: &GridPalette,
    proxy_row: usize,
    comment: bool,
    selected: bool,
    on_frame: bool,
) -> Colour {
    let base = if proxy_row % 2 == 1 {
        palette.alternate
    } else {
        palette.panel
    };
    if comment && selected {
        palette.comparison_selection.composite(palette.comment_bg)
    } else if comment {
        palette.comment_bg
    } else if selected {
        palette.select_bg
    } else if on_frame {
        palette.warning.with_alpha(46).composite(base)
    } else {
        base
    }
}

fn paint_number_cell(
    window: &mut Window,
    cell: Bounds<Pixels>,
    row: &PreparedRow,
    palette: &GridPalette,
    marks_gutter: f32,
) {
    let ink = colour_to_hsla(row.label_ink);
    let x = f32::from(cell.origin.x);
    let y = f32::from(cell.origin.y);
    let w = f32::from(cell.size.width);
    let h = f32::from(cell.size.height);
    let cx = (x + w - marks_gutter - 6.5).round();
    let cy = (y + h / 2.0).round();
    let changed = row.line_state & 3;
    if row.is_draft {
        let mut tri = gpui::PathBuilder::fill();
        tri.move_to(point(px(cx - 2.5), px(cy - 3.5)));
        tri.line_to(point(px(cx + 3.0), px(cy)));
        tri.line_to(point(px(cx - 2.5), px(cy + 3.5)));
        tri.close();
        if let Ok(path) = tri.build() {
            window.paint_path(path, ink);
        }
    } else if changed != 0 {
        let dot = Bounds::new(point(px(cx - 2.5), px(cy - 2.5)), size(px(5.0), px(5.0)));
        let filled = changed == 1;
        window.paint_quad(gpui::quad(
            dot,
            px(2.5),
            if filled {
                ink
            } else {
                gpui::transparent_black()
            },
            px(if filled { 0.0 } else { 1.0 }),
            ink,
            gpui::BorderStyle::Solid,
        ));
    }
    if let Some(flag) = row.note_flag {
        let ink = match flag {
            NoteFlag::Note => ink,
            NoteFlag::Review => colour_to_hsla(palette.accent),
        };
        let fx = x + 4.5;
        let top = cy - 5.5;
        let pennant = |path: &mut gpui::PathBuilder| {
            path.move_to(point(px(fx), px(top + 0.5)));
            path.line_to(point(px(fx + 7.0), px(top + 0.5)));
            path.line_to(point(px(fx + 5.2), px(top + 2.75)));
            path.line_to(point(px(fx + 7.0), px(top + 5.0)));
            path.line_to(point(px(fx), px(top + 5.0)));
            path.close();
        };
        let mut pole = gpui::PathBuilder::stroke(px(1.2));
        pole.move_to(point(px(fx), px(top)));
        pole.line_to(point(px(fx), px(top + 11.0)));
        pennant(&mut pole);
        if let Ok(path) = pole.build() {
            window.paint_path(path, ink);
        }
        if row.qc_current {
            let mut filled = gpui::PathBuilder::fill();
            pennant(&mut filled);
            if let Ok(path) = filled.build() {
                window.paint_path(path, ink);
            }
        }
    }
    let is_bar = |kind| matches!(kind, ShownMark::Noted | ShownMark::Changed);
    let bars = row.marks.iter().filter(|(kind, _)| is_bar(*kind));
    let count = bars.clone().count() as f32;
    if count > 0.0 {
        let gap = 1.0;
        let bar_top = y + 3.0;
        let part = ((h - 6.0) - gap * (count - 1.0)) / count;
        for (i, &(_, mc)) in bars.enumerate() {
            let top = bar_top + i as f32 * (part + gap);
            window.paint_quad(fill(
                Bounds::new(
                    point(px(x + w - 6.0), px(top)),
                    size(px(4.0), px(part.max(1.0))),
                ),
                colour_to_hsla(palette.mark_colour(mc)),
            ));
        }
    }
    for &(kind, colour) in &row.marks {
        let edge = match kind {
            ShownMark::RemovedAbove => y,
            ShownMark::RemovedBelow => y + h,
            ShownMark::Noted | ShownMark::Changed => continue,
        };
        let tip = if kind == ShownMark::RemovedAbove {
            edge + WEDGE_HEIGHT
        } else {
            edge - WEDGE_HEIGHT
        };
        let right = x + w - 1.0;
        let mut wedge = PathBuilder::fill();
        wedge.move_to(point(px(right - WEDGE_WIDTH), px(edge)));
        wedge.line_to(point(px(right), px(edge)));
        wedge.line_to(point(px(right), px(tip)));
        wedge.close();
        if let Ok(path) = wedge.build() {
            window.paint_path(path, colour_to_hsla(palette.mark_colour(colour)));
        }
    }
}

fn uses_text_shape_cache(col: GridColumn) -> bool {
    !matches!(
        col,
        GridColumn::Number | GridColumn::Text | GridColumn::Translation
    )
}

/// What shaped cells hold besides their text; a change shapes them all again.
#[derive(PartialEq)]
struct ShapedLook {
    theme: ResolvedTheme,
    font: Font,
    muted_font: Font,
    size_bits: u32,
    scale_factor_bits: u32,
}

#[derive(PartialEq)]
struct ColumnFitKey {
    headers: Option<(u64, bool)>,
    font: Font,
    size_bits: u32,
    runs_folded: bool,
}

fn column_sample(col: GridColumn, runs_folded: bool) -> Option<(&'static str, f32)> {
    match col {
        GridColumn::Number if runs_folded => Some(("000\u{2013}000", 8.0)),
        GridColumn::Number => Some(("00000", 8.0)),
        GridColumn::Layer => Some(("000", 8.0)),
        GridColumn::Start | GridColumn::End => Some(("00:00:00,000", 12.0)),
        GridColumn::MarginLeft | GridColumn::MarginRight | GridColumn::MarginVertical => {
            Some(("Right", 8.0))
        }
        GridColumn::Cps => Some(("CPS", 10.0)),
        GridColumn::Wraps => Some(("00/00", 10.0)),
        _ => None,
    }
}

fn fitted_column_widths(
    view: &GridView,
    ui_font: &Font,
    font_size: Pixels,
    text_system: &gpui::WindowTextSystem,
) -> HashMap<GridColumn, f32> {
    let width_of = |text: &str| {
        let ink = gpui::Hsla::default();
        f32::from(shape_one_line(text_system, text, ui_font, ink, font_size).width)
    };
    let runs_folded = view.model.any_run_folded();
    GridColumn::ALL
        .into_iter()
        .filter(|col| !matches!(col, GridColumn::Text | GridColumn::Translation))
        .map(|col| {
            let header = (width_of(view.header_text_for(col)) + 2.0 * CELL_PAD_X).ceil();
            let own = column_sample(col, runs_folded).map_or_else(
                || default_column_width(col),
                |(sample, padding)| width_of(sample) + padding,
            );
            (col, own.max(header))
        })
        .collect()
}

pub(crate) fn elided(
    shaped: &ShapedLine,
    room: f32,
    font: &Font,
    font_size: Pixels,
    color: gpui::Hsla,
    text_system: &gpui::WindowTextSystem,
) -> ShapedLine {
    elided_with_tail_width(shaped, room, font, font_size, color, text_system, None)
}

pub(crate) fn elided_with_tail_width(
    shaped: &ShapedLine,
    room: f32,
    font: &Font,
    font_size: Pixels,
    color: gpui::Hsla,
    text_system: &gpui::WindowTextSystem,
    cached_tail_width: Option<f32>,
) -> ShapedLine {
    let text = shaped.text.as_ref();
    let right_to_left = hikari_shell::text_direction(text).is_rtl();
    let tail = if right_to_left {
        "\u{2026}\u{200F}"
    } else {
        "\u{2026}"
    };
    let shape = |kept: usize| {
        let mut out = String::with_capacity(kept + tail.len());
        out.push_str(&text[..kept]);
        out.push_str(tail);
        shape_sanitized_line(text_system, out, font, color, font_size)
    };
    let ends: Vec<usize> = text
        .char_indices()
        .map(|(at, ch)| at + ch.len_utf8())
        .collect();
    let mut best: Option<(usize, ShapedLine)> = None;
    let probe = |count: usize, best: &mut Option<(usize, ShapedLine)>| -> bool {
        let kept = if count == 0 { 0 } else { ends[count - 1] };
        let line = shape(kept);
        let ok = f32::from(line.width) <= room;
        if ok {
            *best = Some((count, line));
        }
        ok
    };
    let (mut lo, mut hi) = if right_to_left {
        (0, ends.len())
    } else {
        let tail_width = cached_tail_width.unwrap_or_else(|| f32::from(shape(0).width));
        let guess =
            ends.partition_point(|&end| f32::from(shaped.x_for_index(end)) + tail_width <= room);
        if probe(guess, &mut best) {
            if guess == ends.len() || !probe(guess + 1, &mut best) {
                (guess, guess)
            } else if guess + 1 == ends.len() || !probe(guess + 2, &mut best) {
                (guess + 1, guess + 1)
            } else {
                (guess + 2, ends.len())
            }
        } else if guess == 0 {
            (0, 0)
        } else if probe(guess - 1, &mut best) {
            (guess - 1, guess - 1)
        } else {
            (0, guess.saturating_sub(2))
        }
    };
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if probe(mid, &mut best) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    match best {
        Some((count, line)) if count == lo => line,
        _ => shape(if lo == 0 { 0 } else { ends[lo - 1] }),
    }
}

pub(crate) fn shape_prefix_for_room(
    text_system: &gpui::WindowTextSystem,
    text: &str,
    font: &Font,
    color: gpui::Hsla,
    font_size: Pixels,
    target_width: f32,
) -> (ShapedLine, bool) {
    if text.is_empty() {
        return (ShapedLine::default(), false);
    }
    let font_px = f32::from(font_size);
    let mut end = initial_prefix_end(text, target_width, font_px);
    if end == text.len() {
        return (
            shape_one_line(text_system, text, font, color, font_size),
            false,
        );
    }
    for attempt in 0..2 {
        let shaped = shape_one_line(text_system, &text[..end], font, color, font_size);
        let width = f32::from(shaped.width);
        if width > target_width {
            return (shaped, true);
        }
        if attempt == 1 {
            break;
        }
        end = grow_prefix_end(text, end, width, target_width);
        if end == text.len() {
            break;
        }
    }
    (
        shape_one_line(text_system, text, font, color, font_size),
        false,
    )
}

pub(crate) fn shape_one_line(
    text_system: &gpui::WindowTextSystem,
    text: &str,
    font: &Font,
    color: gpui::Hsla,
    font_size: Pixels,
) -> ShapedLine {
    let sanitized = if text.bytes().all(|b| (0x20..0x80).contains(&b)) {
        text.to_owned()
    } else {
        text.chars()
            .map(|ch| match ch {
                '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}' => ' ',
                _ => ch,
            })
            .collect()
    };
    shape_sanitized_line(text_system, sanitized, font, color, font_size)
}

fn shape_sanitized_line(
    text_system: &gpui::WindowTextSystem,
    text: String,
    font: &Font,
    color: gpui::Hsla,
    font_size: Pixels,
) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color,
        ..Default::default()
    };
    text_system.shape_line(text.into(), font_size, &[run], None)
}

fn utf16_to_utf8_offset(text: &str, u16_target: usize) -> usize {
    let mut u16_count = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_count >= u16_target {
            return byte_idx;
        }
        u16_count += ch.len_utf16();
    }
    text.len()
}

pub(crate) fn has_aegisub_folds(session: &Entity<DocumentSessionEntity>, cx: &App) -> bool {
    hikari_grid_core::fold_conversion(session.read(cx).session().document()).converted > 0
}

fn bind_spelling(grid: &Entity<GridView>, cx: &mut App) {
    let checker = window_spell_checker(grid.read(cx).window, cx);
    if !checker.is_noop() {
        grid.update(cx, |g, cx| {
            g.model.set_spelling(spell_marks_adapter(checker));
            g.invalidate_prepared_rows();
            cx.notify();
        });
    }
}

/// Dockable L3 Grid panel observing `WorkspaceHandle`, `MediaSessionHandle`, `ProblemsHandle`, and `ServiceRegistryGlobal`.
pub struct GridPanelView {
    grid: Entity<GridView>,
    title: SharedString,
    i18n: Entity<I18nEntity>,
    focus_handle: FocusHandle,
    window: WindowId,
    active_session: Option<Entity<DocumentSessionEntity>>,
    shown_document: Option<DocumentId>,
    scroll_restore_pending: bool,
    marked_while_playing: bool,
    delayed_frame_marks: Option<Task<()>>,
    filter_input: Option<Entity<InputState>>,
    comparison: Option<Arc<[LineComparison]>>,
    /// What the row marks compare with, when that isn't the last commit.
    marks_since: Option<SharedString>,
    makes_lines: bool,
    shows_generated: bool,
    ai_progress: Option<AnyView>,
    _subs: Vec<Subscription>,
    _session_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for GridPanelView {}

impl GridPanelView {
    /// `window` is the shell window whose document, settings and spelling the panel shows.
    pub fn new(i18n: &Entity<I18nEntity>, window: WindowId, cx: &mut Context<Self>) -> Self {
        let title = SharedString::from(i18n.read(cx).get("grid-grid").into_owned());
        let grid = cx.new(GridView::new);
        let announcements = cx
            .try_global::<AnnouncementHostHandle>()
            .map(|h| h.0.clone());
        let settings = cx.try_global::<SettingsHandle>().map(|h| h.0.clone());
        grid.update(cx, |g, cx| {
            g.window = window;
            g.set_i18n(i18n.clone(), cx);
            if let Some(host) = announcements {
                g.set_announcements(host);
            }
            if let Some(settings) = settings {
                g.bind_settings(settings, window, cx);
            }
        });
        let focus_handle = cx.focus_handle();
        let grid_focus = grid.focus_handle(cx);
        hikari_dock::set_panel_initial_focus(&focus_handle, &grid_focus, cx);
        let mut subs = Vec::new();
        subs.push(cx.subscribe(i18n, |this, i18n, _: &LocaleChanged, cx| {
            let (title, i18n_gen) = {
                let r = i18n.read(cx);
                (
                    SharedString::from(r.get("grid-grid").into_owned()),
                    r.generation(),
                )
            };
            this.title = title;
            this.grid.update(cx, |g, cx| {
                g.refresh_headers_from_i18n(i18n.read(cx).runtime(), i18n_gen);
                cx.notify();
            });
            if let Some(problems) = cx.try_global::<ProblemsHandle>().map(|h| h.0.clone()) {
                this.sync_problems(&problems, cx);
            }
            cx.notify();
        }));

        if cx.has_global::<ServiceRegistryGlobal>() {
            bind_spelling(&grid, cx);
        }
        subs.push(cx.observe_global::<WindowSpelling>(|this, cx| bind_spelling(&this.grid, cx)));

        let mut panel = Self {
            grid: grid.clone(),
            title,
            i18n: i18n.clone(),
            focus_handle,
            window,
            active_session: None,
            shown_document: None,
            scroll_restore_pending: false,
            marked_while_playing: false,
            delayed_frame_marks: None,
            filter_input: None,
            comparison: None,
            marks_since: None,
            makes_lines: false,
            shows_generated: true,
            ai_progress: None,
            _subs: Vec::new(),
            _session_sub: None,
        };

        subs.push(cx.observe(&grid, |this, grid, cx| {
            if let Some(doc) = this.shown_document {
                let show_only = grid.read(cx).show_only().clone();
                remember_show_only(doc, &show_only, cx);
            }
            if let Some(doc) = this.shown_document
                && !this.scroll_restore_pending
            {
                let row = grid.read(cx).top_visible_row();
                let moved = grid_scroll_position(doc, cx) != Some(row);
                record_grid_scroll_position(doc, row, cx);
                if moved && let Some(row) = grid.read(cx).document_row_at_or_above(row) {
                    cx.set_global(GridTopRow { document: doc, row });
                }
            }
        }));

        let slow = SlowLinesStore::global(cx);
        subs.push(
            cx.subscribe(&slow, |this, _, event: &SlowLinesChanged, cx| {
                if this.shown_document == Some(event.document) {
                    this.sync_generated(cx);
                }
            }),
        );

        let generated = GeneratedLinesStore::global(cx);
        subs.push(
            cx.subscribe(&generated, |this, _, event: &GeneratedLinesChanged, cx| {
                if this.shown_document == Some(event.document) {
                    this.sync_generated(cx);
                }
            }),
        );

        subs.push(cx.subscribe(&grid, |this, _, _: &GridActiveLineEvent, cx| {
            this.publish_selection(cx);
        }));

        subs.push(
            cx.subscribe(&grid, |this, _, event: &GridToggleRequested, cx| {
                let Some(session) = this.active_session.clone() else {
                    return;
                };
                session.update(cx, |s, cx| {
                    let _ = s.update_session(cx, |session| match *event {
                        GridToggleRequested::Group(description) => {
                            hikari_grid_core::toggle_group(session, description)
                        }
                        GridToggleRequested::HiddenBlock(row) => {
                            let row = row.map_or(-1, |row| row as isize);
                            hikari_grid_core::toggle_hidden_block(session, row)
                        }
                    });
                });
            }),
        );

        subs.push(cx.subscribe(&grid, |this, _, _: &GridFilterChanged, cx| {
            this.publish_selection_counts(cx);
        }));

        subs.push(cx.subscribe(&grid, |this, _, event: &GridClickEvent, cx| {
            if this.publish_selection(cx)
                && event.double_click
                && let Some(focus) = cx.try_global::<EditorFocusHandle>().map(|h| h.0.clone())
            {
                let field = if event.in_end_column {
                    EditorField::End
                } else {
                    EditorField::Text
                };
                focus.update(cx, |f, cx| {
                    f.request(
                        Some(event.line_id),
                        field,
                        None,
                        TextOffsetSpace::RawUtf8,
                        false,
                        true,
                        cx,
                    );
                });
            }
        }));

        subs.push(cx.observe_global::<GridComparisonTables>(|this, cx| {
            this.sync_comparison(cx);
        }));
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            let (initial_doc, initial) = {
                let ws = ws.read(cx);
                (ws.active_in(window), ws.active_session_in(window))
            };
            panel.bind_session(initial_doc, initial, cx);
            subs.push(
                cx.subscribe(&ws, |this, _, event: &WindowDocumentChanged, cx| {
                    if event.window == this.window {
                        this.bind_session(event.current, event.session.clone(), cx);
                    }
                }),
            );
            subs.push(cx.subscribe(&ws, |this, _, _: &ActiveDocumentChanged, cx| {
                this.publish_selection_counts(cx);
                if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
                    this.sync_playing_frame(&media, cx);
                }
            }));
        }

        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&media, |this, media, event: &MediaSessionChanged, cx| {
                    if event.timeline_changed {
                        this.grid.update(cx, |g, cx| g.sync_frame_timebase(cx));
                    }
                    if event.timeline_changed || event.frame_changed || event.clock_changed {
                        this.follow_shown_frame(&media, cx);
                    }
                }),
            );
            panel.grid.update(cx, |g, cx| g.sync_frame_timebase(cx));
            panel.sync_playing_frame(&media, cx);
            if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                subs.push(
                    cx.subscribe(&settings, move |this, _, ev: &SettingsChanged, cx| {
                        if ev.full_reload || ev.changed_ids.contains(&ids::GRID_MARK_CURRENT_FRAME)
                        {
                            this.sync_playing_frame(&media, cx);
                        }
                    }),
                );
            }
        }

        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&settings, |this, _, ev: &SettingsChanged, cx| {
                    if ev.full_reload
                        || ev
                            .changed_ids
                            .contains(&ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL)
                    {
                        this.sync_run_marks(cx);
                    }
                    if ev.full_reload || ev.changed_ids.contains(&ids::GRID_SCROLL_BAR) {
                        this.sync_scroll_bar(cx);
                    }
                }),
            );
            panel.sync_run_marks(cx);
            panel.sync_scroll_bar(cx);
        }

        if let Some(problems) = cx.try_global::<ProblemsHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&problems, |this, problems, _ev: &ProblemsChanged, cx| {
                    this.sync_problems(&problems, cx);
                }),
            );
            panel.sync_problems(&problems, cx);
        }

        subs.push(cx.observe_global::<ShownLines>(|this, cx| this.publish_selection_counts(cx)));
        subs.push(cx.observe_global::<SearchHitsGlobal>(Self::sync_search_hits));
        subs.push(cx.observe_global::<CurrentMisspellGlobal>(Self::sync_current_misspell));
        subs.push(cx.observe_global::<LineJumpGlobal>(Self::follow_line_jump));

        if let Some(lines) = cx.try_global::<LinesToReviewHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&lines, |this, _, cx| this.sync_review(cx)));
            panel.sync_review(cx);
        }

        panel._subs = subs;
        panel.register_perf_commands(cx);
        crate::commands::register_grid_commands(window, grid.downgrade(), cx);
        panel
    }

    pub fn grid(&self) -> &Entity<GridView> {
        &self.grid
    }

    pub fn set_ai_active_lines(
        &mut self,
        lines: HashSet<LineId>,
        label: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self
            .grid
            .update(cx, |g, cx| g.set_ai_active_lines(lines, label, cx));
        if changed {
            cx.notify();
        }
        changed
    }

    pub fn clear_ai_active_lines(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.grid.update(cx, |g, cx| g.clear_ai_active_lines(cx));
        if changed {
            cx.notify();
        }
        changed
    }

    /// Localized accessible description (`"Editing: <file>"` or `"No document open"`).
    pub fn accessible_description(&self, cx: &App) -> SharedString {
        let filename = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
            let ws = ws.0.read(cx);
            let doc_id = ws.active_in(self.window)?;
            ws.destination(doc_id)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        });
        format_grid_panel_description(self.i18n.read(cx).runtime(), filename.as_deref())
    }

    pub fn title_text(&self) -> &SharedString {
        &self.title
    }

    fn bind_session(
        &mut self,
        document: Option<DocumentId>,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        self.active_session = session.clone();
        self._session_sub = session.as_ref().map(|entity| {
            cx.subscribe(entity, |this, entity, ev: &DocumentSessionChanged, cx| {
                this.sync_from_session(&entity, ev, cx);
            })
        });

        match session {
            Some(entity) => {
                let (doc, sel, draft, saved) = {
                    let s = entity.read(cx);
                    (
                        s.document().clone(),
                        s.selection().clone(),
                        s.draft_record(),
                        s.session().saved_versions().clone(),
                    )
                };
                self.shown_document = document;
                self.sync_run_marks(cx);
                let shown = doc.clone();
                let comparison = self.comparison_table(cx);
                self.comparison = comparison.clone();
                let show_only = document
                    .map(|document| remembered_show_only(document, cx))
                    .unwrap_or_default();
                self.grid.update(cx, |g, cx| {
                    g.model.set_saved_versions(&saved);
                    g.invalidate_prepared_rows();
                    g.start_document();
                    g.set_show_only(show_only, cx);
                    g.set_document(doc, comparison.as_deref(), cx);
                    g.set_selection(sel, None, cx);
                    g.set_draft(draft, cx);
                });
                self.sync_generated(cx);
                self.restore_scroll(&shown, cx);
            }
            None => {
                self.shown_document = None;
                self.scroll_restore_pending = false;
                self.grid.update(cx, |g, cx| g.clear_document(cx));
                self.sync_generated(cx);
            }
        }
        self.sync_review(cx);
        if let Some(problems) = cx.try_global::<ProblemsHandle>().map(|h| h.0.clone()) {
            self.sync_problems(&problems, cx);
        }
        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            self.sync_playing_frame(&media, cx);
        }
        self.sync_search_hits(cx);
        self.sync_current_misspell(cx);
        self.publish_selection_counts(cx);
        cx.notify();
    }

    fn sync_generated(&mut self, cx: &mut Context<Self>) {
        let view = self
            .shown_document
            .and_then(|document| generated_lines(document, cx));
        let makes_lines = view.is_some();
        let document = self.shown_document;
        let shown = document.is_none_or(|document| shows_generated_lines(document, cx));
        let unseen = document.map(|document| unseen_generated_sources(document, cx));
        let slow = document.map(|document| slow_sources(document, cx));
        if (self.makes_lines, self.shows_generated) != (makes_lines, shown) {
            (self.makes_lines, self.shows_generated) = (makes_lines, shown);
            cx.notify();
        }
        self.grid.update(cx, |grid, cx| {
            grid.set_unseen_sources(unseen.unwrap_or_default(), cx);
            grid.set_slow_sources(slow.unwrap_or_default(), cx);
            grid.set_generated(view, shown, cx);
        });
    }

    fn generated_switch(&self, cx: &App) -> Option<ToolButton> {
        let label = self.i18n.read(cx).get("grid-show-generated-lines");
        self.makes_lines.then(|| {
            ToolButton::new("grid-generated-lines", "show", label.into_owned())
                .side(HEADER_SWITCH_SIDE)
                .no_focus()
                .toggle(self.shows_generated)
                .on_click(|_, window, cx| {
                    let _ = CommandRegistry::dispatch_global(
                        SHOW_GENERATED_LINES,
                        &Value::Null,
                        Some(window),
                        cx,
                    );
                })
        })
    }

    fn restore_scroll(&mut self, doc: &SubtitleDocument, cx: &mut Context<Self>) {
        let Some(document) = self.shown_document else {
            return;
        };
        self.scroll_restore_pending = self.grid.read(cx).model.row_count() == 0;
        if self.scroll_restore_pending {
            return;
        }
        let row = grid_scroll_position(document, cx).unwrap_or_else(|| {
            hikari_workspace::saved_view(doc)
                .scroll_position
                .unwrap_or(0)
                .max(0) as usize
        });
        let top = self.grid.update(cx, |g, cx| {
            g.scroll_to_top_row(row, cx);
            g.top_visible_row()
        });
        record_grid_scroll_position(document, top, cx);
    }

    fn comparison_table(&self, cx: &App) -> Option<Arc<[LineComparison]>> {
        let document = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|ws| ws.0.read(cx).active_in(self.window));
        grid_comparison(document, cx)
    }

    fn sync_comparison(&mut self, cx: &mut Context<Self>) {
        let table = self.comparison_table(cx);
        let unchanged = match (&table, &self.comparison) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if unchanged {
            return;
        }
        self.comparison = table.clone();
        let Some(session) = self.active_session.clone() else {
            return;
        };
        let doc = session.read(cx).document().clone();
        self.grid
            .update(cx, |g, cx| g.set_document(doc, table.as_deref(), cx));
        self.sync_review(cx);
    }

    fn sync_from_session(
        &mut self,
        entity: &Entity<DocumentSessionEntity>,
        ev: &DocumentSessionChanged,
        cx: &mut Context<Self>,
    ) {
        let refresh = ev.diff.document || ev.diff.save;
        let (doc, sel, draft, saved) = {
            let s = entity.read(cx);
            (
                refresh.then(|| s.document().clone()),
                ev.diff.selection.then(|| s.selection().clone()),
                (refresh || ev.diff.draft).then(|| s.draft_record()),
                refresh.then(|| s.session().saved_versions().clone()),
            )
        };
        let loaded = doc.clone().filter(|_| self.scroll_restore_pending);
        let comparison = doc.is_some().then(|| self.comparison_table(cx)).flatten();
        if doc.is_some() {
            self.comparison = comparison.clone();
        }
        self.grid.update(cx, |g, cx| {
            if let Some(saved) = saved {
                g.model.set_saved_versions(&saved);
                g.invalidate_prepared_rows();
            }
            if let Some(doc) = doc {
                g.set_document(doc, comparison.as_deref(), cx);
            }
            if let Some(sel) = sel {
                g.set_selection(sel, None, cx);
            } else if refresh && g.model.unfold_partly_selected() {
                g.sync_from_model(cx);
            }
            if let Some(draft) = draft {
                g.set_draft(draft, cx);
            }
        });
        if refresh || ev.diff.draft {
            self.sync_review(cx);
        }
        if let Some(doc) = loaded {
            self.restore_scroll(&doc, cx);
        }
        if refresh {
            cx.notify();
        }
        if (ev.diff.document || ev.diff.draft)
            && let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone())
        {
            self.sync_playing_frame(&media, cx);
        }
        if ev.diff.selection || ev.diff.document {
            self.publish_selection_counts(cx);
        }
    }

    fn sync_run_marks(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let on = settings
            .read(cx)
            .boolean(ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL, self.window);
        self.grid.update(cx, |g, cx| g.set_run_marks(on, cx));
    }

    fn sync_scroll_bar(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let mode = match settings.read(cx).integer(ids::GRID_SCROLL_BAR, self.window) {
            1 => ScrollbarMode::Standard,
            _ => ScrollbarMode::Minimap,
        };
        self.grid.update(cx, |g, cx| g.set_scrollbar_mode(mode, cx));
    }

    fn sync_search_hits(&mut self, cx: &mut Context<Self>) {
        let hits = cx
            .try_global::<SearchHitsGlobal>()
            .and_then(|hits| hits.0.clone())
            .filter(|hits| Some(hits.document) == self.shown_document);
        let lines = hits.map(|hits| hits.lines.clone()).unwrap_or_default();
        self.grid.update(cx, |g, cx| {
            g.minimap.set_search_hits(lines);
            cx.notify();
        });
    }

    fn follow_line_jump(&mut self, cx: &mut Context<Self>) {
        let LineJump { document, line } = cx.global::<LineJumpGlobal>().0;
        if Some(document) == self.shown_document {
            self.grid
                .update(cx, |grid, cx| grid.make_line_visible(line, cx));
        }
    }

    fn sync_current_misspell(&mut self, cx: &mut Context<Self>) {
        let misspell = cx
            .try_global::<CurrentMisspellGlobal>()
            .and_then(|current| current.0)
            .filter(|_| self.in_active_window(cx))
            .map(|current| CurrentMisspell {
                line: current.line,
                start: current.start,
                end: current.end,
            });
        self.grid
            .update(cx, |g, cx| g.set_current_misspell(misspell, cx));
    }

    fn in_active_window(&self, cx: &App) -> bool {
        active_window(cx) == self.window
    }

    fn publish_selection_counts(&self, cx: &mut Context<Self>) {
        let Some(status_bar) = status_bar_in(self.window, cx) else {
            return;
        };
        let (selected, hidden) = {
            let grid = self.grid.read(cx);
            (grid.selected_count(), grid.hidden_selected_count())
        };
        status_bar.update(cx, |bar, cx| bar.set_selection_counts(selected, hidden, cx));
    }

    fn follow_shown_frame(&mut self, media: &Entity<MediaSessionEntity>, cx: &mut Context<Self>) {
        let playing = media.read(cx).is_playing();
        let kept_playing = std::mem::replace(&mut self.marked_while_playing, playing) && playing;
        if !kept_playing {
            self.delayed_frame_marks = None;
            self.sync_playing_frame(media, cx);
            return;
        }
        if self.delayed_frame_marks.is_some() {
            return;
        }
        let media = media.clone();
        self.delayed_frame_marks = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(PLAYING_FRAME_MARKS_INTERVAL)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.delayed_frame_marks = None;
                this.sync_playing_frame(&media, cx);
            });
        }));
    }

    /// Computes lines active at the player's reported frame (`PlayingFrameTests::featuresReadThePlayersFrameWhilePlaying`).
    fn sync_playing_frame(&mut self, media: &Entity<MediaSessionEntity>, cx: &mut Context<Self>) {
        if !self.in_active_window(cx) {
            return;
        }
        if !self.grid.read(cx).preferences().mark_current_frame {
            self.grid.update(cx, |g, cx| g.set_lines_on_frame(&[], cx));
            return;
        }
        let pts_ms = {
            let m = media.read(cx);
            if let Some(frame) = m.current_frame() {
                m.timeline().ms_at_frame(frame)
            } else if m.is_playing() {
                Some(m.position_ms(std::time::Instant::now()))
            } else {
                None
            }
        };
        let Some(ms) = pts_ms else {
            self.grid.update(cx, |g, cx| g.set_lines_on_frame(&[], cx));
            return;
        };
        let Some(session) = &self.active_session else {
            return;
        };
        let on_frame = {
            let session = session.read(cx);
            let draft = session.draft_record();
            let ms = i32::try_from(ms).unwrap_or(i32::MAX);
            lines_shown_on_video(session.document(), |_| true, draft.as_ref(), ms)
        };
        self.grid
            .update(cx, |g, cx| g.set_lines_on_frame(&on_frame, cx));
    }

    fn sync_review(&mut self, cx: &mut Context<Self>) {
        let document = self.shown_document;
        self.grid
            .update(cx, |g, cx| g.mark_lines_to_review(document, cx));
    }

    fn sync_problems(
        &mut self,
        problems: &Entity<hikari_shell::ProblemsEntity>,
        cx: &mut Context<Self>,
    ) {
        let line_ids: Vec<LineId> = {
            let g = self.grid.read(cx);
            (0..g.model.row_count())
                .filter_map(|r| g.model.line_at(r))
                .collect()
        };
        let (row_marks, external_minimap, qc_marks) = {
            let p = problems.read(cx);
            let marks = collect_gutter_row_marks(
                p.snapshot(),
                p.row_marks(),
                line_ids.iter().copied(),
                self.i18n.read(cx).runtime(),
            );
            let mut ext = MinimapExternalMarks::default();
            for &id in &line_ids {
                if let Some(sev) = p.worst_severity(id) {
                    let level = match sev {
                        ProblemSeverity::Hint | ProblemSeverity::Info => 0,
                        ProblemSeverity::Warning => 1,
                        ProblemSeverity::Error => 2,
                    };
                    if level > 0 {
                        ext.problems.insert(id, level);
                    }
                }
                let source_control = p.marks_for_line(id).iter().find_map(|mark| {
                    Some(match &mark.kind {
                        RowMarkKind::Added => SourceControlMark::Added,
                        RowMarkKind::Changed => SourceControlMark::Changed,
                        RowMarkKind::RemovedAbove | RowMarkKind::RemovedBelow => {
                            SourceControlMark::Removed
                        }
                        RowMarkKind::ReviewThread { .. } => SourceControlMark::ReviewThread,
                        RowMarkKind::Noted { .. } => return None,
                    })
                });
                if let Some(mark) = source_control {
                    ext.source_control.insert(id, mark);
                }
            }
            (marks, ext, p.qc_marks().clone())
        };
        let since = problems.read(cx).row_marks_since().cloned();
        if self.marks_since != since {
            self.marks_since = since;
            cx.notify();
        }
        self.grid.update(cx, |g, cx| {
            g.model.set_row_marks(row_marks);
            g.model.set_qc_marks(qc_marks.notes, qc_marks.current);
            g.minimap.set_external_marks(external_minimap);
            g.sync_from_model(cx);
        });
    }

    fn filter_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = &self.filter_input {
            return input.clone();
        }
        let placeholder = self.i18n.read(cx).get("grid-filter").into_owned();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        self._subs.push(cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value().to_string();
                    this.grid.update(cx, |g, cx| g.set_filter_text(&text, cx));
                }
                InputEvent::PressEnter { .. } => this.leave_filter(true, window, cx),
                _ => {}
            },
        ));
        self._subs.push(cx.subscribe_in(
            &self.i18n,
            window,
            |this, i18n, _: &LocaleChanged, window, cx| {
                let placeholder = i18n.read(cx).get("grid-filter").into_owned();
                if let Some(input) = &this.filter_input {
                    input.update(cx, |input, cx| {
                        input.set_placeholder(placeholder, window, cx);
                    });
                }
            },
        ));
        self.filter_input = Some(input.clone());
        input
    }

    fn on_filter_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                let empty = self
                    .filter_input
                    .as_ref()
                    .is_none_or(|input| input.read(cx).value().is_empty());
                if empty {
                    self.leave_filter(false, window, cx);
                } else if let Some(input) = self.filter_input.clone() {
                    input.update(cx, |state, cx| state.set_value("", window, cx));
                    self.grid.update(cx, |g, cx| g.set_filter_text("", cx));
                }
                cx.stop_propagation();
            }
            "down" => {
                self.leave_filter(true, window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn publish_selection(&self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.active_session.clone() else {
            return false;
        };
        let wanted = self.grid.read(cx).model.selection().clone();
        let moved = session.update(cx, |session, cx| session.set_selection(wanted, cx));
        if !moved {
            let kept = session.read(cx).selection().clone();
            self.grid
                .update(cx, |grid, cx| grid.set_selection(kept, None, cx));
        }
        moved
    }

    fn leave_filter(&mut self, to_first_line: bool, window: &mut Window, cx: &mut Context<Self>) {
        if to_first_line {
            let first = self.grid.read(cx).line_at_row(0);
            if let (Some(line), Some(session)) = (first, self.active_session.clone()) {
                session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx));
            }
        }
        let focus = self.grid.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    fn register_perf_commands(&self, cx: &mut Context<Self>) {
        if !cx.has_global::<CommandRegistry>() {
            return;
        }
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler("grid.scroll", move |args, _window, cx| {
                let Some(grid) = active_grid(cx) else {
                    return Err(CommandError::Execution("grid panel closed".to_owned()));
                };
                let dy = args.get("dy").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = args.get("y").and_then(Value::as_f64);
                let new_y = grid.update(cx, |g, cx| {
                    if let Some(target_y) = y {
                        g.set_content_y(target_y as f32);
                        cx.notify();
                    } else {
                        g.wheel_scroll(0.0, dy, cx);
                    }
                    g.content_y()
                });
                Ok(json!({ "content_y": new_y }))
            });
            reg.register_handler("grid.select_generated", move |args, _window, cx| {
                let number = |name: &str| {
                    let missing = || CommandError::InvalidArgs(format!("missing `{name}`"));
                    args.get(name).and_then(Value::as_u64).ok_or_else(missing)
                };
                let row = MadeRow {
                    source: LineId(number("line")?),
                    index: number("index")? as usize,
                };
                let shown = active_grid(cx)
                    .is_some_and(|grid| grid.update(cx, |g, cx| g.select_generated(row, cx)));
                Ok(json!({ "shown": shown }))
            });
            reg.register_handler("grid.select", move |args, _window, cx| {
                let Some(grid) = active_grid(cx) else {
                    return Err(CommandError::Execution("grid panel closed".to_owned()));
                };
                let row = args
                    .get("row")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| CommandError::InvalidArgs("missing `row`".to_owned()))?
                    as usize;
                let click = args.get("click").and_then(Value::as_bool) == Some(true);
                let add = args.get("add").and_then(Value::as_bool) == Some(true);
                let line = grid.update(cx, |g, cx| {
                    let id = g.line_at_row(row)?;
                    if click {
                        let modifiers = Modifiers {
                            control: add,
                            ..Modifiers::default()
                        };
                        g.apply_row_click(row, modifiers, cx);
                    } else {
                        g.set_selection(Selection::single(id), Some(id), cx);
                        g.reveal_row(row);
                    }
                    Some(id.0)
                });
                Ok(json!({ "line_id": line }))
            });
            reg.register_handler(
                "GRID_FILTER_IGNORE_IN_ACTIONS",
                move |_args, _window, cx| {
                    let Some(grid) = active_grid(cx) else {
                        return Err(CommandError::Execution("grid panel closed".to_owned()));
                    };
                    let next = grid.update(cx, |g, cx| g.toggle_ignore_filtering(cx));
                    Ok(json!({ "ignore_filtering": next }))
                },
            );
            reg.set_checked("GRID_FILTER_IGNORE_IN_ACTIONS", move |cx| {
                active_grid(cx).is_some_and(|grid| grid.read(cx).ignore_filtering())
            });
        });
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid.focus_handle(cx);
        let in_ai_bar = !self.focus_handle.is_focused(window) && !grid.contains_focused(window, cx);
        if in_ai_bar || self.grid.read(cx).editing_group_description() {
            return;
        }
        let ks = &event.keystroke;
        let m = ks.modifiers;
        #[cfg(target_os = "macos")]
        let is_quick_action_key = m.platform && !m.control && !m.shift && !m.alt && ks.key == "k";
        #[cfg(not(target_os = "macos"))]
        let is_quick_action_key = m.control && !m.platform && !m.shift && !m.alt && ks.key == "k";
        if is_quick_action_key && let Some(host) = QuickActionsHandle::when_on(cx) {
            let allow_numpad = cx
                .try_global::<ShellPreferences>()
                .is_some_and(|p| p.allow_numpad_hotkeys);
            let claimed = cx.try_global::<KeymapHandle>().is_some_and(|h| {
                h.0.read(cx)
                    .keymap()
                    .resolve_keystroke(HotkeyWindow::Grid, ks, false, allow_numpad)
                    .is_some()
            });
            if !claimed {
                let context = self.grid.read(cx).build_quick_action_context(cx);
                host.open(context, window, cx);
                cx.stop_propagation();
                return;
            }
        }
        if m.control && !m.shift && !m.alt && !m.platform {
            let clipboard = match ks.key.as_str() {
                "c" => Some("GRID_COPY"),
                "x" => Some("GRID_CUT"),
                "v" => Some("GRID_PASTE"),
                _ => None,
            };
            if let Some(id) = clipboard {
                run_after_key(id.to_owned(), window, cx);
                cx.stop_propagation();
                return;
            }
        }
        if ks.key == "enter"
            && !m.modified()
            && asks_to_bake(&self.grid, BakeFor::Key(ks), window, cx)
        {
            cx.stop_propagation();
            return;
        }
        if ks.key == "f2" && !m.modified() && changes_made_line(&self.grid, window, cx) {
            cx.stop_propagation();
            return;
        }
        let allow_numpad = cx
            .try_global::<ShellPreferences>()
            .is_some_and(|p| p.allow_numpad_hotkeys);
        let own = cx.try_global::<KeymapHandle>().is_some_and(|h| {
            let keymap = h.0.read(cx).keymap();
            keymap.own_shortcut(HotkeyWindow::Grid, ks).is_some()
        });
        if !own && grid.is_focused(window) && self.grid.update(cx, |g, cx| g.fold_with_key(ks, cx))
        {
            cx.stop_propagation();
            return;
        }
        let action_id = cx.try_global::<KeymapHandle>().and_then(|h| {
            h.0.read(cx)
                .keymap()
                .resolve_keystroke(HotkeyWindow::Grid, &event.keystroke, false, allow_numpad)
                .map(str::to_owned)
        });
        let types = ks.key_char.is_some() || matches!(ks.key.as_str(), "backspace" | "delete");
        if types
            && !m.control
            && !m.alt
            && !m.platform
            && action_id
                .as_deref()
                .is_none_or(|id| waits_for_media(id, cx))
            && asks_to_bake(&self.grid, BakeFor::Key(ks), window, cx)
        {
            cx.stop_propagation();
            return;
        }
        let Some(action_id) = action_id else {
            return;
        };
        if !cx
            .try_global::<CommandRegistry>()
            .is_some_and(|reg| reg.has_handler(&action_id))
        {
            return;
        }
        run_after_key(action_id, window, cx);
        cx.stop_propagation();
    }
}

/// Runs `command` once the key's listener has let go of its panel, because a command may read every panel.
fn run_after_key(command: String, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        if CommandRegistry::dispatch_global(&command, &Value::Null, Some(window), cx).is_ok() {
            note_command_use(&command, CommandVia::Key, cx);
        }
    });
}

impl Focusable for GridPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for GridPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ai_progress.is_none() {
            self.ai_progress = InlineAiHandle::when_on(cx).map(|ai| ai.progress_bar(cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(Self::on_key_down))
            .children(self.ai_progress.clone())
            .child(div().flex_1().min_h_0().relative().child(self.grid.clone()))
            .children(self.marks_since_chip(cx))
    }
}

impl GridPanelView {
    fn marks_since_chip(&self, cx: &App) -> Option<gpui::Div> {
        let name = self.marks_since.as_ref()?;
        let i18n = self.i18n.read(cx).runtime();
        let mut args = FluentArgs::new();
        args.set("name", name.as_ref());
        let text = i18n.format("grid-marks-since", &args);
        let stop = i18n.format("grid-stop-marks-since", &args);
        let colours = ControlColours::active(cx);
        let close = ToolButton::new("marks-since-stop", "clear", stop)
            .side(18.0)
            .icon_size(12.0)
            .no_focus()
            .on_click(|_, window, cx| {
                let args = json!({ "with": "HEAD" });
                let compare = "source_control.compare_rows_with";
                let _ = CommandRegistry::dispatch_global(compare, &args, Some(window), cx);
            });
        let chip = div()
            .absolute()
            .top(px(1.0))
            .right(px(SCROLLBAR_ROOM + CELL_PAD_X))
            .occlude()
            .flex()
            .items_center()
            .pl(px(6.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(rgba(colours.raised))
            .border_1()
            .border_color(rgba(colours.line))
            .text_color(rgba(colours.text))
            .child(text)
            .child(close);
        Some(chip)
    }
}

impl BasePanel for GridPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_GRID
    }
}

impl Panel for GridPanelView {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.title.clone()
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let input = self.filter_input(window, cx);
        let label = self.i18n.read(cx).get("grid-filter-the-grid").into_owned();
        let progress = {
            let grid = self.grid.read(cx);
            (grid.model.translation_mode() && grid.has_document()).then(|| {
                let (translated, translatable) = grid.model.translation_counts();
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(translated as i64));
                args.set("count", FluentValue::from(translatable as i64));
                let text = self
                    .i18n
                    .read(cx)
                    .format("grid-of-line-s-translated", &args);
                let color = colour_to_hsla(GridPalette::from_theme(&active_theme(cx)).muted);
                (text, color)
            })
        };
        let tabular_digits = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
        let program_font = UiFont::current(cx);
        let progress_room = progress.as_ref().map_or(0.0, |(text, color)| {
            let ui_font = Font {
                features: tabular_digits.clone(),
                ..program_font.font()
            };
            let text_system = window.text_system();
            let shaped = shape_one_line(text_system, text, &ui_font, *color, program_font.size);
            f32::from(shaped.width).ceil() + HEADER_TOOLS_GAP
        });
        let header_room = cx
            .try_global::<DockToolbarRoom>()
            .map_or(f32::INFINITY, |room| room.0);
        let switch = self
            .generated_switch(cx)
            .filter(|_| header_room >= HEADER_SWITCH_SIDE);
        let switch_room = switch
            .as_ref()
            .map_or(0.0, |_| HEADER_SWITCH_SIDE + HEADER_TOOLS_GAP);
        let chips = {
            let i18n = self.i18n.read(cx).runtime();
            chips(i18n, self.grid.read(cx).show_only())
        };
        let chip_font = program_font.font();
        let chips_room: f32 = chips
            .iter()
            .map(|chip| {
                let ink = colour_to_hsla(active_theme(cx).roles.text());
                let text_system = window.text_system();
                let shaped =
                    shape_one_line(text_system, &chip.text, &chip_font, ink, program_font.size);
                let width = f32::from(shaped.width).ceil() + 2.0 * CHIP_PADDING + 2.0;
                width.min(CHIP_MAX_WIDTH) + HEADER_TOOLS_GAP
            })
            .sum();
        let ai_badge = {
            let grid = self.grid.read(cx);
            (!grid.ai_active_lines().is_empty()).then(|| {
                let text = grid.ai_active_label().cloned().unwrap_or_else(|| {
                    SharedString::from(self.i18n.read(cx).get("agent-ai-active").into_owned())
                });
                let accent = colour_to_hsla(active_theme(cx).roles.accent());
                let shaped = shape_one_line(
                    window.text_system(),
                    &text,
                    &chip_font,
                    accent,
                    program_font.size,
                );
                let width = f32::from(shaped.width).ceil() + 2.0 * CHIP_PADDING + 4.0;
                (text, accent, width.min(CHIP_MAX_WIDTH) + HEADER_TOOLS_GAP)
            })
        };
        let ai_badge_room = ai_badge.as_ref().map_or(0.0, |(_, _, w)| *w);
        let field_width = filter_field_width(
            header_room,
            progress_room + chips_room + switch_room + ai_badge_room,
        );
        if field_width.is_none() && chips.is_empty() && switch.is_none() && ai_badge.is_none() {
            return None;
        }
        let grid = self.grid.clone();
        let chips: Vec<_> = chips
            .into_iter()
            .map(|chip| chip_button(chip, &grid, cx).into_any_element())
            .collect();
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(HEADER_TOOLS_GAP))
                .when_some(ai_badge, |row, (text, accent, _)| {
                    row.child(
                        div()
                            .id("grid-ai-active-pill")
                            .flex_none()
                            .max_w(px(CHIP_MAX_WIDTH))
                            .overflow_hidden()
                            .text_ellipsis()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .border_1()
                            .border_color(accent)
                            .text_size(px(11.0))
                            .text_color(accent)
                            .whitespace_nowrap()
                            .child(text),
                    )
                })
                .children(switch)
                .children(chips)
                .when_some(field_width, |row, width| {
                    row.child(
                        div()
                            .id("grid-filter")
                            .w(px(width))
                            .h(px(22.0))
                            .flex_shrink_0()
                            .on_key_down(cx.listener(Self::on_filter_key))
                            .child(
                                TextField::new("grid-filter-field", &input)
                                    .height(22.0)
                                    .aria_label(label),
                            ),
                    )
                })
                .when_some(
                    progress.filter(|_| field_width.is_some()),
                    |row, (text, color)| {
                        row.child(
                            div()
                                .id("grid-translation-progress")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(program_font.size)
                                .text_color(color)
                                .font_features(tabular_digits)
                                .child(text),
                        )
                    },
                ),
        )
    }
}

/// [`PanelRegistration`] factory for the Grid panel registered by `hikari-app`.
pub struct GridPanelRegistration;

impl PanelRegistration for GridPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::core_panel(PANEL_GRID, "grid-grid");
        desc.closable = false;
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_GRID"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let mut meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let shell = shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0));
        let entity = cx.new(|cx| GridPanelView::new(i18n, shell, cx));
        meta.min_size = entity.read(cx).grid().read(cx).min_body_size();
        DockPanelEntry::new(meta, entity)
    }
}

#[cfg(test)]
mod prefix_shaping_tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, WindowTextSystem};
    use hikari_ass::load_ass;
    use hikari_document::Document;
    use hikari_grid_core::format_grid_text;
    use hikari_shell::install_shell_globals;

    struct TestRoot {
        grid: Entity<GridView>,
    }

    impl Render for TestRoot {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(1280.0)).h(px(720.0)).child(self.grid.clone())
        }
    }

    fn reference_elide(
        text_system: &WindowTextSystem,
        full: &ShapedLine,
        room: f32,
        font: &Font,
        font_size: Pixels,
        ink: gpui::Hsla,
    ) -> ShapedLine {
        if f32::from(full.width) <= room {
            return full.clone();
        }
        let text = full.text.as_ref();
        let rtl = hikari_shell::text_direction(text).is_rtl();
        let tail = if rtl { "\u{2026}\u{200F}" } else { "\u{2026}" };
        let shape = |kept: usize| {
            let mut out = String::with_capacity(kept + tail.len());
            out.push_str(&text[..kept]);
            out.push_str(tail);
            shape_one_line(text_system, &out, font, ink, font_size)
        };
        let ends: Vec<usize> = text
            .char_indices()
            .map(|(at, ch)| at + ch.len_utf8())
            .collect();
        let (mut lo, mut hi) = (0, ends.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let kept = if mid == 0 { 0 } else { ends[mid - 1] };
            if f32::from(shape(kept).width) <= room {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        shape(if lo == 0 { 0 } else { ends[lo - 1] })
    }

    fn assert_shaped_lines_equal(
        label: &str,
        room: f32,
        actual: &ShapedLine,
        expected: &ShapedLine,
    ) {
        assert_eq!(
            actual.text, expected.text,
            "{label} (room={room}): text mismatch"
        );
        assert_eq!(
            actual.width, expected.width,
            "{label} (room={room}): width mismatch"
        );
        assert_eq!(
            actual.runs.len(),
            expected.runs.len(),
            "{label} (room={room}): run count mismatch"
        );
        for (r_idx, (ar, er)) in actual.runs.iter().zip(expected.runs.iter()).enumerate() {
            assert_eq!(
                ar.font_id, er.font_id,
                "{label} (room={room}) run {r_idx}: font_id mismatch"
            );
            assert_eq!(
                ar.glyphs.len(),
                er.glyphs.len(),
                "{label} (room={room}) run {r_idx}: glyph count mismatch"
            );
            for (g_idx, (ag, eg)) in ar.glyphs.iter().zip(er.glyphs.iter()).enumerate() {
                assert_eq!(
                    (ag.id, ag.position, ag.index, ag.is_emoji),
                    (eg.id, eg.position, eg.index, eg.is_emoji),
                    "{label} (room={room}) run {r_idx} glyph {g_idx}: mismatch"
                );
            }
        }
    }

    #[test]
    fn prefix_shaping_matches_full_shaping_across_scripts_and_widths() {
        let platform = gpui_platform::current_platform(true);
        let text_system =
            WindowTextSystem::new(Arc::new(gpui::TextSystem::new(platform.text_system())));
        let font = Font {
            family: "Sans".into(),
            ..Default::default()
        };
        let font_size = px(13.0);
        let ink = gpui::white();
        let tail_width =
            f32::from(shape_one_line(&text_system, "\u{2026}", &font, ink, font_size).width);

        let long_latin = "The quick brown fox jumps over the lazy dog with official office waffle ligatures AV To We and plenty of extra dialogue text that extends well past a normal seventy character subtitle grid column width so elision triggers reliably.";
        let short_latin = "Short subtitle.";
        let narrow = "i".repeat(260);
        let wide = "W".repeat(260);
        let cjk =
            "これはとても長い日本語の字幕テキストです。漢字とひらがなとカタカナが混ざっています。"
                .repeat(6);
        let combining = "Cafe\u{0301} nai\u{0308}ve re\u{0301}sume\u{0301} ".repeat(16);
        let thai = "ภาษาไทยที่มีวรรณยุกต์และสระผสมอยู่ในประโยคยาวมาก ".repeat(8);
        let emoji_zwj = "👩\u{200D}🔬 test 🇯🇵 ".repeat(30);
        let arabic = "مرحبا بالعالم هذا نص عربي طويل جدا يتجاوز عرض العمود في جدول الترجمة بكثير للتأكد من عدم تلف التشكيل أو الاتجاه ".repeat(3);
        let hebrew =
            "שלום עולם זהו טקסט עברי ארוך מאוד שחורג מרוחב העמודה בטבלת הכתוביות ".repeat(4);
        let mixed_ltr_rtl = format!(
            "English start before العربية والكتابة المختلطة {}",
            "more English words ".repeat(15)
        );
        let bidi_control = format!(
            "Visible start \u{202E}reversed bidi override\u{202C} {}",
            "trailing words ".repeat(15)
        );
        let karaoke_raw =
            "{\\k30}ka{\\k25}ra{\\k40}o{\\k35}ke {\\k50}syl{\\k30}la{\\k45}bles ".repeat(12);
        let karaoke_sym = format_grid_text(&karaoke_raw, GridTagsMode::ReplaceWithSymbol, "◆").0;
        let karaoke_hide = format_grid_text(&karaoke_raw, GridTagsMode::Hide, "◆").0;

        let cases: &[(&str, &str, bool)] = &[
            ("long_latin", long_latin, false),
            ("short_latin", short_latin, false),
            ("narrow_i", &narrow, false),
            ("wide_W", &wide, false),
            ("cjk", &cjk, false),
            ("combining", &combining, false),
            ("thai", &thai, false),
            ("emoji_zwj", &emoji_zwj, false),
            ("arabic_rtl", &arabic, true),
            ("hebrew_rtl", &hebrew, true),
            ("mixed_ltr_rtl", &mixed_ltr_rtl, true),
            ("bidi_control", &bidi_control, true),
            ("karaoke_show", &karaoke_raw, false),
            ("karaoke_symbol", &karaoke_sym, false),
            ("karaoke_hide", &karaoke_hide, false),
        ];

        for &(label, text, expect_no_truncation) in cases {
            let full = shape_one_line(&text_system, text, &font, ink, font_size);
            for room in [48.0f32, 220.0, 480.0, 900.0, 2600.0] {
                let target = prefix_target_width(room, f32::from(font_size));
                let (prefix, truncated) =
                    shape_prefix_for_room(&text_system, text, &font, ink, font_size, target);
                if expect_no_truncation {
                    assert!(
                        !truncated,
                        "{label} (room={room}): RTL/bidi line must not be truncated"
                    );
                }
                if label == "long_latin" && room == 480.0 {
                    assert!(truncated, "long_latin at room=480 must use prefix shaping");
                    assert!(
                        prefix.text.len() < text.len(),
                        "prefix ({}) must be shorter than full ({})",
                        prefix.text.len(),
                        text.len()
                    );
                }
                let actual = if f32::from(prefix.width) > room {
                    elided_with_tail_width(
                        &prefix,
                        room,
                        &font,
                        font_size,
                        ink,
                        &text_system,
                        Some(tail_width),
                    )
                } else {
                    prefix
                };
                let expected = reference_elide(&text_system, &full, room, &font, font_size, ink);
                assert_shaped_lines_equal(label, room, &actual, &expected);
            }
        }

        let kern_lig =
            "AV To We LT VA T. V. W. Y. F. P. official office waffle ffl fi fl ".repeat(4);
        let mut sweep_fonts: Vec<(&str, Font)> = vec![("Sans", font.clone())];
        let available = text_system.all_font_names();
        for family in ["C059", "Google Sans", "Noto Serif", "Georgia"] {
            if available.iter().any(|name| name == family) {
                let candidate = Font {
                    family: family.into(),
                    ..Default::default()
                };
                let probe_lig = shape_one_line(
                    &text_system,
                    "official office waffle ffl fi fl",
                    &candidate,
                    ink,
                    font_size,
                );
                let glyph_count: usize = probe_lig.runs.iter().map(|run| run.glyphs.len()).sum();
                if glyph_count < "official office waffle ffl fi fl".len() {
                    sweep_fonts.push((family, candidate));
                    break;
                }
            }
        }
        for (font_label, sweep_font) in sweep_fonts {
            let sweep_tail = f32::from(
                shape_one_line(&text_system, "\u{2026}", &sweep_font, ink, font_size).width,
            );
            let full_kl = shape_one_line(&text_system, &kern_lig, &sweep_font, ink, font_size);
            for room_int in 120..320 {
                let room = room_int as f32;
                let target = prefix_target_width(room, f32::from(font_size));
                let (prefix, _) = shape_prefix_for_room(
                    &text_system,
                    &kern_lig,
                    &sweep_font,
                    ink,
                    font_size,
                    target,
                );
                let actual = if f32::from(prefix.width) > room {
                    elided_with_tail_width(
                        &prefix,
                        room,
                        &sweep_font,
                        font_size,
                        ink,
                        &text_system,
                        Some(sweep_tail),
                    )
                } else {
                    prefix
                };
                let expected =
                    reference_elide(&text_system, &full_kl, room, &sweep_font, font_size, ink);
                assert_shaped_lines_equal(font_label, room, &actual, &expected);
            }
        }
    }

    #[gpui::test]
    fn column_widening_and_marks_stay_exact_across_prefix_and_tag_modes(cx: &mut TestAppContext) {
        let long_text = "First mispellword appears early, and then plenty of filler dialogue keeps going well past the default column width until latebadword appears near the far end of this two hundred thirty character line for widening verification.";
        let rtl_text = "مرحبا بالعالم هذا نص عربي طويل جدا يتجاوز عرض العمود في جدول الترجمة بكثير للتأكد من عدم تلف الاتجاه في النص العربي الطويل";
        let karaoke_text = "{\\k40}First {\\k30}karaoke {\\k50}line {\\k35}with {\\k40}many {\\k30}syllable {\\k45}tags {\\k30}that {\\k50}make {\\k40}the {\\k35}raw {\\k30}display {\\k45}string {\\k40}very {\\k35}long {\\k30}across {\\k40}wide {\\k30}grid {\\k50}columns {\\k35}so {\\k40}show {\\k30}mode {\\k45}truncates {\\k30}while {\\k50}hide {\\k40}fits.";
        let ass = format!(
            "[Events]\n\
             Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{long_text}\n\
             Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,{rtl_text}\n\
             Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,{karaoke_text}\n"
        );
        let doc = Document::new(load_ass(ass.as_bytes()).document);
        cx.update(install_shell_globals);

        let mut grid_slot: Option<Entity<GridView>> = None;
        let (_root, vcx) = cx.add_window_view(|window, cx| {
            window.resize(size(px(1280.0), px(720.0)));
            let grid = cx.new(|cx| {
                let mut view = GridView::new(cx);
                view.set_size(1280.0, 720.0);
                view.set_document(doc, None, cx);
                view.model.set_spelling(Box::new(|text, _, _| {
                    let mut spans = Vec::new();
                    for needle in ["mispellword", "latebadword"] {
                        if let Some(byte_start) = text.find(needle) {
                            let u16_start = text[..byte_start].encode_utf16().count();
                            let u16_len = needle.encode_utf16().count();
                            spans.push((u16_start, u16_start + u16_len - 1));
                        }
                    }
                    spans
                }));
                view
            });
            grid_slot = Some(grid.clone());
            TestRoot { grid }
        });
        let grid = grid_slot.expect("grid");
        let vcx: &mut VisualTestContext = vcx;
        vcx.run_until_parked();

        let (long_id, rtl_id, karaoke_id) = vcx.read(|cx| {
            let g = grid.read(cx);
            (
                g.model.line_at(0).unwrap(),
                g.model.line_at(1).unwrap(),
                g.model.line_at(2).unwrap(),
            )
        });
        let early_u16 = long_text[..long_text.find("mispellword").unwrap()]
            .encode_utf16()
            .count();
        let late_u16 = long_text[..long_text.find("latebadword").unwrap()]
            .encode_utf16()
            .count();

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.layout.set_column_width(GridColumn::Text, 240.0);
                g.recompute_layout();
                g.set_current_misspell(
                    Some(CurrentMisspell {
                        line: long_id,
                        start: early_u16,
                        end: early_u16 + "mispellword".len() - 1,
                    }),
                    gcx,
                );
            });
        });

        let text_key_of = |cx: &App, id: LineId| {
            let g = grid.read(cx);
            ShapeKey {
                line_id: id,
                column: GridColumn::Text,
                tags_mode: g.model.tags_mode(),
                style_bits: 4,
                content_gen: g.model.minimap_generation(),
                theme_gen: g.theme_gen,
            }
        };

        vcx.read(|cx| {
            let g = grid.read(cx);
            let long_key = text_key_of(cx, long_id);
            let (cached_prefix, truncated) = g
                .cache
                .peek(&long_key)
                .expect("long LTR line must be cached");
            assert!(truncated, "long LTR line must be prefix-cached when narrow");
            assert!(
                cached_prefix.text.len() < long_text.len(),
                "prefix must be shorter than full line"
            );
            let text_col = g.layout.index_of(GridColumn::Text).unwrap();
            let room = g.layout.widths()[text_col] - CELL_PAD_X * 2.0;
            let elided_key = ElidedKey {
                cell: long_key,
                room_bits: room.to_bits(),
            };
            let (elided_line, _) = g
                .elided_cache
                .peek(&elided_key)
                .expect("narrow long line must be elided");
            assert!(elided_line.text.ends_with('\u{2026}'));
            let early_b0 = utf16_to_utf8_offset(long_text, early_u16);
            let early_b1 = utf16_to_utf8_offset(long_text, early_u16 + "mispellword".len());
            assert!(
                f32::from(elided_line.x_for_index(early_b1))
                    > f32::from(elided_line.x_for_index(early_b0)),
                "visible spelling mark must have positive width on elided prefix"
            );
            assert_eq!(
                elided_line.x_for_index(early_b0),
                cached_prefix.x_for_index(early_b0),
                "visible spelling mark start x must match prefix shaping"
            );
            assert_eq!(
                elided_line.x_for_index(early_b1),
                cached_prefix.x_for_index(early_b1),
                "visible spelling mark end x must match prefix shaping"
            );
            assert_eq!(
                g.cache.is_truncated(&text_key_of(cx, rtl_id)),
                Some(false),
                "RTL line must never be prefix-truncated"
            );
        });

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.layout.set_column_width(GridColumn::Text, 2600.0);
                g.recompute_layout();
                g.set_current_misspell(
                    Some(CurrentMisspell {
                        line: long_id,
                        start: late_u16,
                        end: late_u16 + "latebadword".len() - 1,
                    }),
                    gcx,
                );
            });
        });

        vcx.read(|cx| {
            let g = grid.read(cx);
            let key = text_key_of(cx, long_id);
            let (full_cached, truncated) = g.cache.peek(&key).expect("widened line cached");
            assert!(
                !truncated,
                "widening column must upgrade cached prefix to full line"
            );
            assert_eq!(full_cached.text.as_ref(), long_text);
            let late_b0 = utf16_to_utf8_offset(&full_cached.text, late_u16);
            let late_b1 = utf16_to_utf8_offset(&full_cached.text, late_u16 + "latebadword".len());
            assert!(
                f32::from(full_cached.x_for_index(late_b1))
                    > f32::from(full_cached.x_for_index(late_b0)),
                "previously off-screen spelling mark must have positive width after widening"
            );
        });

        let misses_before_narrow = vcx.read(|cx| grid.read(cx).cache.misses);
        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.layout.set_column_width(GridColumn::Text, 240.0);
                g.recompute_layout();
                gcx.notify();
            });
        });
        vcx.read(|cx| {
            let g = grid.read(cx);
            assert_eq!(
                g.cache.misses, misses_before_narrow,
                "narrowing after full shape must hit cache without re-shaping"
            );
        });

        for mode in [
            GridTagsMode::Show,
            GridTagsMode::ReplaceWithSymbol,
            GridTagsMode::Hide,
        ] {
            vcx.update(|_, cx| {
                grid.update(cx, |g, gcx| {
                    g.set_tags_mode_setting(mode, gcx);
                });
            });
            vcx.read(|cx| {
                let g = grid.read(cx);
                let shown = g.model.display_text(2, GridColumn::Text);
                let key = text_key_of(cx, karaoke_id);
                let truncated = g.cache.is_truncated(&key);
                assert!(
                    truncated.is_some(),
                    "karaoke line must be cached in {mode:?} mode"
                );
                match mode {
                    GridTagsMode::Show => {
                        assert!(shown.contains("{\\k40}"));
                        assert_eq!(truncated, Some(true));
                    }
                    GridTagsMode::ReplaceWithSymbol => assert!(!shown.contains("{\\k40}")),
                    GridTagsMode::Hide => assert!(!shown.contains('{')),
                }
            });
        }
    }

    #[gpui::test]
    fn ai_active_lines_highlight_only_invalidates_on_change_and_manual_input_notifies(
        cx: &mut TestAppContext,
    ) {
        use hikari_shell::{ManualInputSurface, register_manual_user_input_observer};
        use std::sync::Mutex;

        cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
        });
        let ass = concat!(
            "[Script Info]\nScriptType: v4.00+\n\n",
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
            "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
            "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
            "[Events]\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,First line\n",
            "Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Second line\n",
        );
        let doc = Document::new(load_ass(ass.as_bytes()).document);
        let line0 = doc.lines().next().expect("line 0").id;
        let line1 = doc.lines().nth(1).expect("line 1").id;

        let surfaces: Arc<Mutex<Vec<ManualInputSurface>>> = Arc::new(Mutex::new(Vec::new()));
        let surfaces_cb = Arc::clone(&surfaces);
        cx.update(|cx| {
            register_manual_user_input_observer(
                Arc::new(move |surface| surfaces_cb.lock().expect("surfaces").push(surface)),
                cx,
            );
        });

        let grid = cx.new(GridView::new);
        let grid_in_root = grid.clone();
        let (_, vcx) = cx.add_window_view(move |_, _| TestRoot { grid: grid_in_root });
        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| g.set_document(doc.clone(), None, gcx));
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let notifies = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let notifies_cb = Arc::clone(&notifies);
        let _obs = vcx.update(|_, cx| {
            cx.observe(&grid, move |_, _| {
                notifies_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        });

        let cleared_when_empty =
            vcx.update(|_, cx| grid.update(cx, |g, gcx| g.clear_ai_active_lines(gcx)));
        assert!(!cleared_when_empty);
        assert_eq!(notifies.load(std::sync::atomic::Ordering::SeqCst), 0);

        let set1 = HashSet::from([line0]);
        let changed1 = vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_ai_active_lines(set1.clone(), Some(SharedString::from("AI active")), gcx)
            })
        });
        assert!(changed1);
        assert_eq!(notifies.load(std::sync::atomic::Ordering::SeqCst), 1);

        let changed_dup = vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_ai_active_lines(set1, Some(SharedString::from("AI active")), gcx)
            })
        });
        assert!(
            !changed_dup,
            "identical highlight set must not re-invalidate GridView"
        );
        assert_eq!(notifies.load(std::sync::atomic::Ordering::SeqCst), 1);

        let changed2 = vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_ai_active_lines(
                    HashSet::from([line0, line1]),
                    Some(SharedString::from("AI active")),
                    gcx,
                )
            })
        });
        assert!(changed2);
        assert_eq!(notifies.load(std::sync::atomic::Ordering::SeqCst), 2);
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let cleared = vcx.update(|_, cx| grid.update(cx, |g, gcx| g.clear_ai_active_lines(gcx)));
        assert!(cleared);
        assert!(vcx.read(|cx| grid.read(cx).ai_active_lines().is_empty()));
        assert_eq!(notifies.load(std::sync::atomic::Ordering::SeqCst), 3);

        vcx.simulate_mouse_down(
            point(px(60.0), px(40.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        assert_eq!(
            *surfaces.lock().expect("surfaces"),
            vec![ManualInputSurface::Grid]
        );
    }

    #[gpui::test]
    fn grid_quick_actions_captures_exact_selection_without_invalidating_grid(
        cx: &mut gpui::TestAppContext,
    ) {
        use hikari_shell::{GRID_AI_QUICK_ACTIONS, QuickActionsHost};
        use std::rc::Rc;
        use std::sync::{Arc, Mutex};

        struct RecordingQuickActions {
            opened: Arc<Mutex<Vec<QuickActionContext>>>,
        }

        impl QuickActionsHost for RecordingQuickActions {
            fn is_on(&self, _cx: &App) -> bool {
                true
            }
            fn open(&self, context: QuickActionContext, _window: &mut Window, _cx: &mut App) {
                self.opened.lock().expect("opened").push(context);
            }
        }

        cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
        });
        let ass = concat!(
            "[Script Info]\nScriptType: v4.00+\n\n",
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
            "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
            "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
            "[Events]\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,First line\n",
            "Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Second line\n",
            "Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,Third line\n",
        );
        let doc = Document::new(load_ass(ass.as_bytes()).document);
        let line0 = doc.lines().next().expect("line 0").id;
        let line2 = doc.lines().nth(2).expect("line 2").id;

        let opened: Arc<Mutex<Vec<QuickActionContext>>> = Arc::new(Mutex::new(Vec::new()));
        cx.update(|cx| {
            cx.set_global(QuickActionsHandle(Rc::new(RecordingQuickActions {
                opened: Arc::clone(&opened),
            })));
        });

        let grid = cx.new(GridView::new);
        let grid_in_root = grid.clone();
        let (_, vcx) = cx.add_window_view(move |_, _| TestRoot { grid: grid_in_root });
        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_document(doc.clone(), None, gcx);
                let mut sel = Selection {
                    active: Some(line0),
                    ..Selection::default()
                };
                sel.selected.insert(line0);
                sel.selected.insert(line2);
                g.set_selection(sel, Some(line0), gcx);
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let notifies = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let notifies_cb = Arc::clone(&notifies);
        let _obs = vcx.update(|_, cx| {
            cx.observe(&grid, move |_, _| {
                notifies_cb.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        });

        vcx.update(|window, cx| {
            let host = QuickActionsHandle::when_on(cx).expect("quick actions installed");
            let ctx = grid.read(cx).build_quick_action_context(cx);
            host.open(ctx, window, cx);
        });

        assert_eq!(
            notifies.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "opening quick actions must not invalidate GridView's retained cache"
        );
        let recorded = opened.lock().expect("opened");
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].active_line_id, Some(line0));
        assert!(recorded[0].selected_line_ids.contains(&line0));
        assert!(recorded[0].selected_line_ids.contains(&line2));
        assert!(!recorded[0].from_editor);

        let i18n = hikari_i18n::I18n::bundled();
        let menu = grid_row_menu(&i18n, 2, GridMenuToggles::default());
        assert!(menu.iter().any(|item| matches!(
            item,
            hikari_shell::MenuItem::Command { command_id, .. } if command_id == GRID_AI_QUICK_ACTIONS
        )));

        let mut custom_keymap = hikari_shell::Keymap::with_defaults();
        custom_keymap.set_binding(HotkeyWindow::Global, "GLOBAL_HELP", "Ctrl-K");
        let ctrl_k = gpui::Keystroke::parse("ctrl-k").expect("ctrl-k");
        assert_eq!(
            custom_keymap.resolve_keystroke(HotkeyWindow::Grid, &ctrl_k, false, false),
            Some("GLOBAL_HELP"),
            "Global Ctrl-K binding must resolve under Grid scope so GridPanelView does not hijack it"
        );
        custom_keymap.clear_binding(HotkeyWindow::Global, "GLOBAL_HELP");
        custom_keymap.set_binding(HotkeyWindow::Video, "VIDEO_PLAY_PAUSE", "Ctrl-K");
        assert_eq!(
            custom_keymap.resolve_keystroke(HotkeyWindow::Grid, &ctrl_k, false, false),
            Some("VIDEO_PLAY_PAUSE"),
            "Shared Video Ctrl-K binding must resolve under Grid scope so GridPanelView does not hijack it"
        );
    }

    #[gpui::test]
    fn vertical_scroll_reuses_shifted_rows_merges_minimap_and_invalidates_on_mutations(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::fmt::Write as _;

        cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
        });

        let mut script = String::from("[Events]\n");
        for i in 0..600 {
            let _ = writeln!(
                script,
                "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line {i} content"
            );
        }
        let doc = Document::new(load_ass(script.as_bytes()).document);
        let line0 = doc.lines().next().expect("line 0").id;
        let line5 = doc.lines().nth(5).expect("line 5").id;

        let grid = cx.new(GridView::new);
        let grid_in_root = grid.clone();
        let (_, vcx) = cx.add_window_view(move |window, _| {
            window.resize(size(px(1280.0), px(400.0)));
            TestRoot { grid: grid_in_root }
        });
        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_size(1280.0, 400.0);
                g.set_document(doc.clone(), None, gcx);
            });
        });
        vcx.run_until_parked();

        let (row_h, initial_visible, initial_built, initial_text_misses, strip_count) =
            vcx.read(|cx| {
                let g = grid.read(cx);
                (
                    g.layout.geometry.row_height,
                    g.last_painted_row_count(),
                    g.prepared_rows_built,
                    g.text_shape_cache.misses,
                    g.minimap.cached_strips().body.len(),
                )
            });
        assert!(initial_visible > 5);
        assert!(initial_built >= initial_visible as u64);
        assert!(
            strip_count <= 4,
            "200 identical dialogue lines should run-length merge into at most a few minimap strips, got {strip_count}"
        );

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_content_y(row_h * 3.0);
                gcx.notify();
            });
        });
        vcx.run_until_parked();

        let (reused, built_after_scroll, text_misses_after_scroll, text_hits_after_scroll) = vcx
            .read(|cx| {
                let g = grid.read(cx);
                (
                    g.prepared_rows_reused,
                    g.prepared_rows_built,
                    g.text_shape_cache.misses,
                    g.text_shape_cache.hits,
                )
            });
        assert!(
            reused >= (initial_visible - 4) as u64,
            "shifted visible rows must be reused on vertical scroll: reused={reused} visible={initial_visible}"
        );
        assert!(
            built_after_scroll - initial_built <= 4,
            "only newly scrolled-in rows should be built: delta={}",
            built_after_scroll - initial_built
        );
        assert_eq!(
            text_misses_after_scroll, initial_text_misses,
            "repeated metadata cells (Layer/Start/End/Style) must hit text_shape_cache on scroll"
        );
        assert!(text_hits_after_scroll > 0);

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_selection(Selection::single(line5), Some(line5), gcx);
            });
        });
        vcx.run_until_parked();
        let built_after_sel = vcx.read(|cx| grid.read(cx).prepared_rows_built);
        assert!(
            built_after_sel > built_after_scroll,
            "selection change must invalidate prepared rows"
        );

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_lines_on_frame(&[line5], gcx);
            });
        });
        vcx.run_until_parked();
        let built_after_frame = vcx.read(|cx| grid.read(cx).prepared_rows_built);
        assert!(
            built_after_frame > built_after_sel,
            "set_lines_on_frame must invalidate prepared rows"
        );

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_ai_active_lines([line0].into_iter().collect(), None, gcx);
            });
        });
        vcx.run_until_parked();
        let built_after_ai = vcx.read(|cx| grid.read(cx).prepared_rows_built);
        assert!(
            built_after_ai > built_after_frame,
            "set_ai_active_lines must invalidate prepared rows"
        );
    }

    #[gpui::test]
    fn horizontal_scroll_keeps_spell_spans_text_relative_and_tags_swap_invalidates(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
        });

        let script =
            "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}badwrd ok\n";
        let doc = Document::new(load_ass(script.as_bytes()).document);
        let line0 = doc.lines().next().expect("line 0").id;

        let grid = cx.new(GridView::new);
        let grid_in_root = grid.clone();
        let (_, vcx) = cx.add_window_view(move |window, _| {
            window.resize(size(px(500.0), px(200.0)));
            TestRoot { grid: grid_in_root }
        });
        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_size(500.0, 200.0);
                g.set_document(doc.clone(), None, gcx);
                g.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "★", gcx);
                g.model.set_spelling(Box::new(|text: &str, _, _| {
                    let Some(idx) = text.find("badwrd") else {
                        return Vec::new();
                    };
                    let start = text[..idx].encode_utf16().count();
                    vec![(start, start + "badwrd".len() - 1)]
                }));
                let raw = "{\\i1}badwrd ok";
                let idx = raw.find("badwrd").expect("badwrd in raw text");
                let start = raw[..idx].encode_utf16().count();
                g.set_current_misspell(
                    Some(CurrentMisspell {
                        line: line0,
                        start,
                        end: start + "badwrd".len() - 1,
                    }),
                    gcx,
                );
            });
        });
        vcx.run_until_parked();

        let (text_col_x0, spans0, cur0, shaped0, built0, reused0) = vcx.read(|cx| {
            let g = grid.read(cx);
            let text_col = g.layout.index_of(GridColumn::Text).expect("text col");
            let row = &g.prepared_rows[0].1;
            (
                g.layout.column_x(text_col),
                row.spell_spans.clone(),
                row.current_spell_span,
                row.cells[text_col].text.to_string(),
                g.prepared_rows_built,
                g.prepared_rows_reused,
            )
        });
        assert!(
            text_col_x0 > 100.0,
            "text column starts after metadata columns"
        );
        assert_eq!(spans0.len(), 1);
        assert!(
            spans0[0].1 < text_col_x0,
            "spell_spans must be text-relative offsets, not viewport-absolute: {:?} vs col_x={text_col_x0}",
            spans0[0]
        );
        assert_eq!(cur0, Some(spans0[0]));
        assert!(shaped0.contains('★'), "expected swap char ★ in {shaped0:?}");

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_content_x(120.0);
                gcx.notify();
            });
        });
        vcx.run_until_parked();

        let (spans1, cur1, reused1) = vcx.read(|cx| {
            let g = grid.read(cx);
            let row = &g.prepared_rows[0].1;
            (
                row.spell_spans.clone(),
                row.current_spell_span,
                g.prepared_rows_reused,
            )
        });
        assert!(
            reused1 > reused0,
            "horizontal scroll must reuse PreparedRow"
        );
        assert_eq!(spans1, spans0);
        assert_eq!(cur1, cur0);

        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_tags_mode(GridTagsMode::ReplaceWithSymbol, "◆", gcx);
            });
        });
        vcx.run_until_parked();

        let (shaped2, built2) = vcx.read(|cx| {
            let g = grid.read(cx);
            let text_col = g.layout.index_of(GridColumn::Text).expect("text col");
            (
                g.prepared_rows[0].1.cells[text_col].text.to_string(),
                g.prepared_rows_built,
            )
        });
        assert!(
            built2 > built0,
            "changing tags swap char under the same GridTagsMode must invalidate prepared rows"
        );
        assert!(
            shaped2.contains('◆'),
            "expected updated swap char ◆ in {shaped2:?}"
        );
    }
}
