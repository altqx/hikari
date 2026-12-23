use std::collections::HashMap;
use std::sync::Arc;

use gpui::{App, Bounds, Context, Entity, Font, Pixels, SharedString, Window, WindowTextSystem};
use hikari_grid_core::{
    FoldState, GridColumn, LineFilterModel, LineTableModel, MadeRow, MadeRun, ShownRow, SourceTool,
};
use hikari_hss::{EffectKind, GeneratedAssLine, HssId};
use hikari_hss_session::{GeneratedView, Generator, HssBinding, SourceState};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::{CommandRegistry, generator_failure_text};
use hikari_subtitle::{DocumentTime, LineId};
use hikari_theme::Colour;
use serde_json::json;

use crate::cache::{ElidedKey, ShapeKey};
use crate::colors::{GridPalette, colour_to_hsla};
use crate::geometry::{FOLD_INDENT, GROUP_INDENT};
use crate::view::{
    CELL_PAD_X, GridActiveLineEvent, GridView, PreparedRow, elided, row_background, shape_one_line,
};

/// Asks to bake a generated Line, with `{"line": source, "index": Line or null, "then": command or null}`.
pub const ASK_BAKE: &str = "hss.generated.ask_bake";
const SHOW_PROBLEMS: &str = "app.hss.show_problems";
const MADE_LINE_ALPHA: u8 = 153;
const MADE_BY_GAP: f32 = 10.0;
/// More than any column shows, so a drawing of many kilobytes costs no more than a long sentence.
const SHAPED_CHARS: usize = 1024;

struct MadeInfo {
    id: HssId,
    generator: Generator,
    start: DocumentTime,
    end: DocumentTime,
}

struct MadeWords {
    text: SharedString,
    made_by: Option<SharedString>,
}

/// The made Lines of the shown Document, which one is current, and their words.
#[derive(Default)]
pub(crate) struct MadeRuns {
    view: GeneratedView,
    hidden: bool,
    info: HashMap<LineId, MadeInfo>,
    words: HashMap<LineId, MadeWords>,
    generation: u64,
    cursor: Option<MadeRow>,
}

impl MadeRuns {
    pub(crate) fn forget_words(&mut self) {
        self.words.clear();
    }

    pub(crate) fn cursor(&self) -> Option<MadeRow> {
        self.cursor
    }

    fn state(&self, source: LineId) -> Option<&SourceState> {
        self.view.sources.get(&self.info.get(&source)?.id)
    }

    fn line(&self, row: MadeRow) -> Option<&GeneratedAssLine> {
        let lines = self.view.lines.get(&self.info.get(&row.source)?.id)?;
        lines.get(row.index?)
    }

    /// Leaves the generated Lines unless their source is `active`.
    pub(crate) fn keep_cursor_for(&mut self, active: Option<LineId>) {
        self.cursor = self.cursor.filter(|row| Some(row.source) == active);
    }
}

/// How the shown rows are drawn in this frame.
pub(crate) struct RowLook<'a> {
    pub palette: &'a GridPalette,
    pub number_ink: Colour,
    pub font: &'a Font,
    pub fold_font: &'a Font,
    pub font_size: Pixels,
    pub text_system: &'a WindowTextSystem,
    pub theme_gen: u64,
}

fn made_words(i18n: &I18n, generator: &Generator, state: &SourceState, count: usize) -> MadeWords {
    let counted = |id: &str, count: usize| {
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(count as i64));
        i18n.format(id, &args)
    };
    let text = match state {
        SourceState::Ready => counted("grid-generated-lines", count),
        SourceState::Making { expected } => counted("grid-making-lines", expected.unwrap_or(count)),
        SourceState::Stopped => i18n.get("grid-stopped-making-lines").into_owned(),
        SourceState::Failed(failures) => {
            let reason = failures.first();
            let mut args = FluentArgs::new();
            args.set(
                "reason",
                reason.map_or_else(String::new, |it| generator_failure_text(i18n, &it.failure)),
            );
            i18n.format("grid-couldnt-make-lines", &args)
        }
    };
    let made_by = match generator {
        Generator::Template { class, style } => {
            let mut args = FluentArgs::new();
            args.set("class", class.as_str());
            args.set("style", style.as_str());
            Some(i18n.format("grid-made-by-template", &args))
        }
        Generator::Graph { name } => {
            let mut args = FluentArgs::new();
            args.set("name", name.as_str());
            Some(i18n.format("grid-made-by-graph", &args))
        }
        Generator::Effect(EffectKind::Gradient) => {
            Some(i18n.get("grid-made-by-gradient").into_owned())
        }
        Generator::Effect(EffectKind::Layers) => Some(i18n.get("grid-made-by-layers").into_owned()),
        Generator::Effect(EffectKind::Frames) => Some(i18n.get("grid-made-by-frames").into_owned()),
        Generator::Effect(EffectKind::Other(name)) => Some(name.clone()),
        Generator::Motion { frames } => Some(counted("grid-made-by-motion", *frames)),
        Generator::Unknown => None,
    };
    MadeWords {
        text: text.into(),
        made_by: made_by
            .filter(|_| !matches!(state, SourceState::Failed(_)))
            .map(SharedString::from),
    }
}

fn made_text(
    model: &LineTableModel,
    filter: &LineFilterModel,
    made: &MadeRuns,
    row: MadeRow,
    column: GridColumn,
) -> String {
    if row.index.is_some() {
        return made
            .line(row)
            .map(|line| model.made_line_text(line, column))
            .unwrap_or_default();
    }
    let Some(info) = made.info.get(&row.source) else {
        return String::new();
    };
    let has_lines = filter.made_fold_state(row.source) != FoldState::NotRunFirst;
    match column {
        GridColumn::Start if has_lines => model.start_time_text(info.start, None),
        GridColumn::End if has_lines => model.end_time_text(info.end, None),
        GridColumn::Text => made
            .words
            .get(&row.source)
            .map(|words| words.text.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

impl GridView {
    /// What the blocks of the Document's `.hss` made; `shown` puts it below each source.
    pub fn set_generated(
        &mut self,
        view: Option<GeneratedView>,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        let view = view.unwrap_or_default();
        if self.made.view.sources.is_empty() && view.sources.is_empty() {
            return;
        }
        self.made.view = view;
        self.made.hidden = !shown;
        let top = self.top_visible_row();
        let shown = self.filter.shown_row(top);
        self.place_made_runs();
        self.after_made_rows_changed(cx);
        let now = match shown {
            Some(ShownRow::Line(row)) => self.filter.proxy_row(row),
            Some(ShownRow::Made(row)) => self
                .filter
                .proxy_row_of_made(row)
                .or_else(|| self.filter.proxy_row_of_made(MadeRow::fold(row.source)))
                .or_else(|| self.filter.proxy_row(self.model.row_of(row.source)?)),
            None => None,
        };
        if let Some(now) = now.filter(|&now| now != top) {
            let moved = (now as f32 - top as f32) * self.layout.geometry.row_height;
            self.set_content_y(self.layout.content_y + moved);
        }
    }

    /// Finds the sources of the made Lines again, after the Document or the Lines changed.
    pub(crate) fn place_made_runs(&mut self) {
        let sources = Arc::clone(&self.made.view.sources);
        let generated = Arc::clone(&self.made.view.lines);
        let document = self.last_doc.as_ref();
        let places = document
            .filter(|_| !self.made.hidden && !sources.is_empty())
            .and_then(|doc| Some(HssBinding::of(doc)?.run_places(doc, sources.keys())))
            .unwrap_or_default();
        if places.is_empty() && self.made.info.is_empty() {
            return;
        }
        self.made.generation += 1;
        self.made.words.clear();
        self.made.info.clear();
        let mut runs = Vec::with_capacity(places.len());
        for place in places {
            let lines = generated.get(place.id).map_or(&[][..], Vec::as_slice);
            let start = lines.iter().map(|line| line.start).min();
            let end = lines.iter().map(|line| line.end).max();
            let info = MadeInfo {
                id: place.id.clone(),
                generator: place.generator,
                start: start.unwrap_or_default(),
                end: end.unwrap_or_default(),
            };
            self.made.info.insert(place.source, info);
            runs.push(MadeRun {
                source: place.source,
                last: place.last,
                count: lines.len(),
            });
        }
        self.filter.set_made_runs(&self.model, runs);
        self.keep_cursor_on_a_row();
    }

    fn keep_cursor_on_a_row(&mut self) {
        let Some(cursor) = self.made.cursor else {
            return;
        };
        if self.filter.proxy_row_of_made(cursor).is_none() {
            let fold = MadeRow::fold(cursor.source);
            self.made.cursor = self.filter.proxy_row_of_made(fold).map(|_| fold);
        }
    }

    pub(crate) fn forget_made_runs(&mut self) {
        let generation = self.made.generation + 1;
        self.made = MadeRuns {
            generation,
            ..MadeRuns::default()
        };
        self.filter.set_made_runs(&self.model, Vec::new());
        self.filter.close_made_runs(&self.model);
    }

    pub fn made_row_at(&self, proxy_row: usize) -> Option<MadeRow> {
        match self.filter.shown_row(proxy_row)? {
            ShownRow::Made(row) => Some(row),
            ShownRow::Line(_) => None,
        }
    }

    /// The fold of a source's generated Lines; `NotRunFirst` for the Lines in it.
    pub(crate) fn made_row_fold_state(&self, row: MadeRow) -> FoldState {
        match row.index {
            None => self.filter.made_fold_state(row.source),
            Some(_) => FoldState::NotRunFirst,
        }
    }

    /// The number screen readers know this row by.
    pub(crate) fn key_at_row(&self, proxy_row: usize) -> Option<u64> {
        match self.made_row_at(proxy_row) {
            Some(made) => Some(made.key()),
            None => self.line_at_row(proxy_row).map(|line| line.0),
        }
    }

    pub(crate) fn row_of_key(&self, key: u64) -> Option<usize> {
        match MadeRow::from_key(key) {
            Some(made) => self.filter.proxy_row_of_made(made),
            None => self.row_of_line(LineId(key)),
        }
    }

    /// The Document's row shown at `proxy_row`, or the source of the generated Lines there.
    pub(crate) fn document_row_at_or_above(&self, proxy_row: usize) -> Option<usize> {
        match self.filter.shown_row(proxy_row)? {
            ShownRow::Line(row) => Some(row),
            ShownRow::Made(made) => self.model.row_of(made.source),
        }
    }

    pub(crate) fn made_cell_text(&self, row: MadeRow, column: GridColumn) -> String {
        let text = made_text(&self.model, &self.filter, &self.made, row, column);
        let words = self.made.words.get(&row.source);
        match words.and_then(|words| words.made_by.as_ref()) {
            Some(made_by) if row.index.is_none() && column == GridColumn::Text => {
                format!("{text}, {made_by}")
            }
            _ => text,
        }
    }

    /// Makes the generated Line or its fold current. Its source becomes the active Line.
    pub(crate) fn choose_made_row(&mut self, row: MadeRow, cx: &mut Context<Self>) {
        self.made.cursor = Some(row);
        let next = hikari_document::Selection::single(row.source);
        self.model.set_selection(next, Some(row.source));
        self.reveal_active_row(cx);
        cx.emit(GridActiveLineEvent {
            line_id: row.source,
            fallback: false,
        });
        cx.notify();
    }

    pub(crate) fn press_made_row(
        &mut self,
        row: MadeRow,
        x: f32,
        double_click: bool,
        cx: &mut Context<Self>,
    ) {
        self.choose_made_row(row, cx);
        if double_click || row.index.is_some() {
            return;
        }
        if self.failed_to_make(row.source) {
            self.show_problems(cx);
        } else if self.on_fold_arrow(x) {
            self.toggle_made_run(row.source, cx);
        }
    }

    fn failed_to_make(&self, source: LineId) -> bool {
        matches!(self.made.state(source), Some(SourceState::Failed(_)))
    }

    fn show_problems(&self, cx: &mut Context<Self>) {
        cx.defer(|cx| {
            let _ = CommandRegistry::dispatch_global(SHOW_PROBLEMS, &json!(null), None, cx);
        });
    }

    pub(crate) fn toggle_made_run(&mut self, source: LineId, cx: &mut Context<Self>) {
        let open = self.filter.made_fold_state(source) == FoldState::Folded;
        self.filter.set_made_run_open(&self.model, source, open);
        self.keep_cursor_on_a_row();
        self.after_made_rows_changed(cx);
    }

    /// Left, Right and Enter on a source or its generated Lines. True when the key did something.
    pub(crate) fn made_row_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let cursor = self.made.cursor;
        let Some(source) = cursor
            .map(|row| row.source)
            .or_else(|| self.model.selection().active)
        else {
            return false;
        };
        match (key, self.filter.made_fold_state(source)) {
            ("enter", _) if cursor.is_some() && self.failed_to_make(source) => {
                self.show_problems(cx);
            }
            ("right", FoldState::Folded) => self.toggle_made_run(source, cx),
            ("left", FoldState::Unfolded) => {
                self.toggle_made_run(source, cx);
                self.reveal_active_row(cx);
            }
            _ => return false,
        }
        true
    }

    fn on_fold_arrow(&self, x: f32) -> bool {
        self.layout
            .index_of(GridColumn::Text)
            .is_some_and(|column| {
                let left = self.layout.column_x(column);
                (left..left + CELL_PAD_X + FOLD_INDENT).contains(&x)
            })
    }

    pub(crate) fn name_made_rows(&mut self, proxy_rows: std::ops::Range<usize>, cx: &App) {
        let unnamed: Vec<LineId> = proxy_rows
            .filter_map(|row| self.made_row_at(row))
            .filter(|row| row.index.is_none() && !self.made.words.contains_key(&row.source))
            .map(|row| row.source)
            .collect();
        if unnamed.is_empty() {
            return;
        }
        let words: Vec<(LineId, MadeWords)> = self.with_menu_i18n(cx, |i18n| {
            let named = unnamed.iter().filter_map(|source| {
                let info = self.made.info.get(source)?;
                let count = self.made.view.lines.get(&info.id).map_or(0, Vec::len);
                let state = self.made.state(*source)?;
                Some((*source, made_words(i18n, &info.generator, state, count)))
            });
            named.collect()
        });
        self.made.words.extend(words);
    }

    pub(crate) fn prepare_made_row(
        &mut self,
        proxy_row: usize,
        row: MadeRow,
        look: &RowLook<'_>,
    ) -> PreparedRow {
        let palette = look.palette;
        let is_fold = row.index.is_none();
        let current = self.made.cursor == Some(row);
        let depth = self
            .model
            .row_of(row.source)
            .map_or(0, |source| self.model.group_depth_at(source));
        let below = GROUP_INDENT * (depth + usize::from(!is_fold)) as f32;
        let text_indent = FOLD_INDENT + below;
        let background = row_background(palette, proxy_row, false, current, false);
        let faded = |ink: Colour| {
            if palette.is_high_contrast {
                ink
            } else {
                ink.with_alpha(MADE_LINE_ALPHA)
            }
        };
        let columns = self.layout.columns().to_vec();
        let widths = self.layout.widths().to_vec();
        let gutter = self.layout.marks_gutter() + self.layout.karaoke_gutter();
        let mut aside = None;
        let mut cells = Vec::with_capacity(columns.len());
        for (&column, width) in columns.iter().zip(widths) {
            let is_text = column == GridColumn::Text;
            let (indent, right) = match column {
                GridColumn::Number => (self.layout.qc_gutter(), gutter),
                GridColumn::Text => (text_indent, 0.0),
                _ => (0.0, 0.0),
            };
            let room = width - CELL_PAD_X * 2.0 - indent - right;
            let ink = colour_to_hsla(match column {
                GridColumn::Number => faded(look.number_ink),
                _ if !is_fold => faded(palette.text),
                GridColumn::Text => palette.text,
                _ if current => palette.text,
                _ => palette.muted,
            });
            let font = if is_fold && is_text {
                look.fold_font
            } else {
                look.font
            };
            let key = ShapeKey {
                line_id: LineId(row.key()),
                column,
                tags_mode: self.model.tags_mode(),
                style_bits: u8::from(current),
                content_gen: self.made.generation,
                theme_gen: look.theme_gen,
            };
            let shaped = self.cache.get_or_shape(key, || {
                let mut text = made_text(&self.model, &self.filter, &self.made, row, column);
                if let Some((end, _)) = text.char_indices().nth(SHAPED_CHARS) {
                    text.truncate(end);
                }
                if text.is_empty() {
                    return gpui::ShapedLine::default();
                }
                shape_one_line(look.text_system, &text, font, ink, look.font_size)
            });
            let mut fit = |key: ShapeKey, shaped, room: f32, font: &Font, ink| {
                let shaped: Arc<gpui::ShapedLine> = shaped;
                if f32::from(shaped.width) <= room {
                    return shaped;
                }
                let elided_key = ElidedKey {
                    cell: key,
                    room_bits: room.to_bits(),
                };
                self.elided_cache.get_or_shape(elided_key, || {
                    elided(&shaped, room, font, look.font_size, ink, look.text_system)
                })
            };
            let shaped = fit(key, shaped, room, font, ink);
            let made_by = self.made.words.get(&row.source);
            if let Some(made_by) = made_by.and_then(|words| words.made_by.as_ref())
                && is_fold
                && is_text
            {
                let before = f32::from(shaped.width) + MADE_BY_GAP;
                let ink = colour_to_hsla(if current { palette.text } else { palette.muted });
                let key = ShapeKey {
                    style_bits: key.style_bits | 2,
                    ..key
                };
                let named = self.cache.get_or_shape(key, || {
                    shape_one_line(look.text_system, made_by, look.font, ink, look.font_size)
                });
                if room > before + FOLD_INDENT {
                    aside = Some((before, fit(key, named, room - before, look.font, ink)));
                }
            }
            cells.push(shaped);
        }
        let geometry = self.layout.geometry;
        PreparedRow {
            text_indent,
            fold: self.made_row_fold_state(row),
            folded_run: is_fold,
            ink: palette.text,
            selected: current,
            active: current,
            background,
            label_ink: look.number_ink,
            aside,
            cells,
            ..PreparedRow::at(
                geometry.header_height + proxy_row as f32 * geometry.row_height
                    - self.layout.content_y,
                palette,
            )
        }
    }

    pub(crate) fn open_source_tool(&self, tool: SourceTool, cx: &mut Context<Self>) {
        let command = tool_command(tool);
        cx.defer(move |cx| {
            let _ = CommandRegistry::dispatch_global(command, &json!(null), None, cx);
        });
    }

    /// The tool whose glyph is at this point, beside the number of its source.
    pub(crate) fn source_tool_at(&self, x: f32, proxy_row: usize) -> Option<SourceTool> {
        let column = self.layout.index_of(GridColumn::Number)?;
        let cell: Bounds<Pixels> = self.layout.cell_rect(proxy_row, column);
        let right = f32::from(cell.right()) - self.layout.marks_gutter();
        let glyph = right - self.layout.karaoke_gutter()..right;
        let source = self.model.source_row(self.filter.source_row(proxy_row)?)?;
        source.tool.filter(|_| glyph.contains(&x))
    }
}

/// Asks to bake when a generated Line is current in `grid`, instead of running `then` on its source.
pub(crate) fn asks_to_bake(
    grid: &Entity<GridView>,
    then: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(row) = grid.read(cx).made.cursor else {
        return false;
    };
    let args = json!({ "line": row.source.0, "index": row.index, "then": then });
    window.defer(cx, move |window, cx| {
        let _ = CommandRegistry::dispatch_global(ASK_BAKE, &args, Some(window), cx);
    });
    true
}

pub(crate) const fn tool_icon(tool: SourceTool) -> &'static str {
    match tool {
        SourceTool::Gradient => "hikari/icons/tool-gradient.svg",
        SourceTool::Layers => "hikari/icons/layers.svg",
        SourceTool::Frames => "hikari/icons/split-frames.svg",
        SourceTool::Motion => "hikari/icons/motion-apply.svg",
    }
}

const fn tool_command(tool: SourceTool) -> &'static str {
    match tool {
        SourceTool::Gradient => "VIDEO_TOOL_GRADIENT",
        SourceTool::Layers => "GLOBAL_BLUR_AND_GLOW_LAYERS",
        SourceTool::Frames => "GRID_SPLIT_BY_FRAME",
        SourceTool::Motion => "GLOBAL_APPLY_MOTION_DATA",
    }
}
