use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, Entity, Font, Keystroke, Modifiers, Pixels, SharedString, TextAlign,
    Window, WindowTextSystem, point, px, size,
};
use hikari_grid_core::{FoldState, GridColumn, MadeRow, MadeRun, ShownRow, SourceTool, line_state};
use hikari_hss::{EffectKind, GeneratedAssLine, GeneratorFailure, HssId};
use hikari_hss_session::{GeneratedView, Generator, HssBinding, SlowSource, SourceState};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::{
    CommandRegistry, LiteralMenuItem, MenuItem, SlowSources, TOGGLE_GENERATED_IN_PICTURE,
    generator_failure_text, slow_line_label,
};
use hikari_subtitle::LineId;
use hikari_theme::Colour;
use serde_json::json;

use crate::cache::{ElidedKey, ShapeKey};
use crate::colors::{GridPalette, colour_to_hsla};
use crate::folds::paint_arrow;
use crate::geometry::{FOLD_INDENT, GROUP_INDENT};
use crate::karaoke_strip::paint_source_glyph;
use crate::view::{
    CELL_PAD_X, GridActiveLineEvent, GridView, PreparedRow, elided, row_background, shape_one_line,
};

/// Asks to bake a generated Line, with `{"line": source, "index": Line}` and what to do afterwards:
/// `"then"`, a command, or `"key"` and `"text"`, a key press.
pub const ASK_BAKE: &str = "hss.generated.ask_bake";
const UNDO_CHANGE: &str = "hss.generated.undo_change";
const SHOW_PROBLEMS: &str = "app.hss.show_problems";
const MADE_LINE_ALPHA: u8 = 153;
const MADE_NUMBER: &str = "↳";
const LABEL_PAD: f32 = 7.0;
const LABEL_ARROW: f32 = 12.0;
const LABEL_GAP: f32 = 8.0;
const LABEL_ICON_ROOM: f32 = 17.0;
const LABEL_UNSEEN_ALPHA: u8 = 140;
const LABEL_MARGIN_Y: f32 = 3.0;
const LABEL_SHARE: f32 = 0.6;
const LABEL_MIN_ROOM: f32 = 24.0;
const LABEL_STYLE_BITS: u8 = 0x80;
/// More than any column shows, so a drawing of many kilobytes costs no more than a long sentence.
const SHAPED_CHARS: usize = 1024;

struct MadeInfo {
    id: HssId,
    generator: Generator,
}

struct MadeWords {
    label: SharedString,
    spoken: SharedString,
}

/// The label at the end of a source's Text cell: what was made from it, or why nothing was.
pub(crate) struct MadeLabel {
    text: Arc<gpui::ShapedLine>,
    width: f32,
    /// Whether its Lines are folded; `None` when it has no Lines to show.
    folded: Option<bool>,
    failed: bool,
    ink: Colour,
    /// Whether the picture shows its Lines; `None` without Lines.
    seen: Option<bool>,
    slow: bool,
}

impl MadeLabel {
    /// The part of the Text cell it takes.
    pub(crate) fn room(&self) -> f32 {
        self.width + LABEL_GAP
    }

    fn arrow_room(&self) -> f32 {
        self.folded.map_or(0.0, |_| LABEL_ARROW)
    }

    pub(crate) fn paint(
        &self,
        cell: Bounds<Pixels>,
        palette: &GridPalette,
        window: &mut Window,
        cx: &mut App,
    ) {
        let label = label_bounds(cell, self.width);
        let ink = self.ink;
        let edge = if self.failed { ink } else { palette.line };
        window.paint_quad(gpui::quad(
            label,
            label.size.height / 2.0,
            colour_to_hsla(palette.panel),
            px(1.0),
            colour_to_hsla(edge),
            gpui::BorderStyle::Solid,
        ));
        let left = f32::from(label.origin.x) + LABEL_PAD;
        if let Some(folded) = self.folded {
            let middle = f32::from(label.center().y);
            paint_arrow(window, left + LABEL_ARROW / 2.0 - 2.0, middle, folded, ink);
        }
        let origin = point(px(left + self.arrow_room()), cell.origin.y);
        let _ = self
            .text
            .paint(origin, cell.size.height, TextAlign::Left, None, window, cx);
        if let Some(seen) = self.seen {
            let icon = if seen { SEEN_ICON } else { UNSEEN_ICON };
            paint_source_glyph(window, label, LABEL_PAD, icon, ink, cx);
        }
        if self.slow {
            let right = LABEL_PAD + self.seen.map_or(0.0, |_| LABEL_ICON_ROOM);
            paint_source_glyph(window, label, right, SLOW_ICON, palette.warning, cx);
        }
    }
}

const SEEN_ICON: &str = "hikari/icons/show.svg";
const UNSEEN_ICON: &str = "hikari/icons/hide.svg";
const SLOW_ICON: &str = "hikari/icons/render-cost.svg";

fn label_bounds(cell: Bounds<Pixels>, width: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(
            cell.right() - px(CELL_PAD_X + width),
            cell.origin.y + px(LABEL_MARGIN_Y),
        ),
        size(px(width), cell.size.height - px(2.0 * LABEL_MARGIN_Y)),
    )
}

/// The made Lines of the shown Document, which one is current, and their words.
#[derive(Default)]
pub(crate) struct MadeRuns {
    view: GeneratedView,
    hidden: bool,
    info: HashMap<LineId, MadeInfo>,
    words: HashMap<LineId, MadeWords>,
    label_widths: HashMap<LineId, f32>,
    unseen: BTreeSet<HssId>,
    slow: Arc<SlowSources>,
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

    fn is_seen(&self, source: LineId) -> bool {
        let info = self.info.get(&source);
        info.is_none_or(|info| !self.unseen.contains(&info.id))
    }

    fn slow(&self, source: LineId) -> Option<&SlowSource> {
        let making = matches!(self.state(source), Some(SourceState::Making { .. }));
        let slow = self.slow.get(&self.info.get(&source)?.id);
        slow.filter(|_| !making)
    }

    /// Whether the user changed this Line after it was made.
    pub(crate) fn is_changed(&self, row: MadeRow) -> bool {
        let info = self.info.get(&row.source);
        let made = info.and_then(|info| self.view.made.get(&info.id));
        let origin = made.and_then(|made| made.origins.get(row.index));
        origin.is_some_and(|origin| origin.change.is_some())
    }

    fn line(&self, row: MadeRow) -> Option<&GeneratedAssLine> {
        let lines = self.view.lines.get(&self.info.get(&row.source)?.id)?;
        lines.get(row.index)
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
    pub font_size: Pixels,
    pub label_size: Pixels,
    pub text_system: &'a WindowTextSystem,
    pub theme_gen: u64,
}

fn made_by(i18n: &I18n, generator: &Generator) -> Option<String> {
    let named = |id: &str, key: &'static str, name: &str| {
        let mut args = FluentArgs::new();
        args.set(key, name);
        i18n.format(id, &args)
    };
    let effect = match generator {
        Generator::Template { class, .. } => {
            return Some(named("grid-made-by-template", "class", class.as_str()));
        }
        Generator::Graph { name } => return Some(named("grid-made-by-graph", "name", name)),
        Generator::Effect(EffectKind::Other(name)) => return Some(name.clone()),
        Generator::Unknown => return None,
        Generator::Effect(EffectKind::Gradient) => "grid-made-by-gradient",
        Generator::Effect(EffectKind::Layers) => "grid-made-by-layers",
        Generator::Effect(EffectKind::Frames) => "grid-made-by-frames",
        Generator::Motion { .. } => "grid-made-by-motion",
    };
    Some(i18n.get(effect).into_owned())
}

fn made_words(i18n: &I18n, generator: &Generator, state: &SourceState, count: usize) -> MadeWords {
    let same = |text: String| {
        let text = SharedString::from(text);
        MadeWords {
            label: text.clone(),
            spoken: text,
        }
    };
    match state {
        SourceState::Ready => {
            let mut args = FluentArgs::new();
            args.set("count", FluentValue::from(count as i64));
            let spoken = i18n.format("grid-generated-lines", &args);
            let Some(by) = made_by(i18n, generator) else {
                return MadeWords {
                    label: count.to_string().into(),
                    spoken: spoken.into(),
                };
            };
            args.set("by", by.as_str());
            MadeWords {
                label: i18n.format("grid-made-lines", &args).into(),
                spoken: format!("{spoken}, {by}").into(),
            }
        }
        SourceState::Making { .. } => same(i18n.get("grid-making-lines").into_owned()),
        SourceState::Stopped => same(i18n.get("grid-stopped-making-lines").into_owned()),
        SourceState::Failed(failures) => {
            let failure = failures.first();
            let reason =
                failure.map_or_else(String::new, |it| generator_failure_text(i18n, &it.failure));
            let mut args = FluentArgs::new();
            args.set("reason", reason.as_str());
            MadeWords {
                label: i18n.format("grid-couldnt-make-lines", &args).into(),
                spoken: reason.into(),
            }
        }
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
                .or_else(|| self.filter.proxy_row(self.model.row_of(row.source)?)),
            None => None,
        };
        if let Some(now) = now.filter(|&now| now != top) {
            let moved = (now as f32 - top as f32) * self.layout.geometry.row_height;
            self.set_content_y(self.layout.content_y + moved);
        }
    }

    /// The sources whose generated Lines the picture leaves out.
    pub fn set_unseen_sources(&mut self, unseen: BTreeSet<HssId>, cx: &mut Context<Self>) {
        if self.made.unseen != unseen {
            self.made.unseen = unseen;
            self.made.generation += 1;
            self.made.words.clear();
            cx.notify();
        }
    }

    pub fn set_slow_sources(&mut self, slow: Arc<SlowSources>, cx: &mut Context<Self>) {
        if self.made.slow != slow {
            self.made.slow = slow;
            self.made.words.clear();
            cx.notify();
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
            let info = MadeInfo {
                id: place.id.clone(),
                generator: place.generator,
            };
            self.made.info.insert(place.source, info);
            runs.push(MadeRun {
                source: place.source,
                last: place.last,
                count: generated.get(place.id).map_or(0, Vec::len),
            });
        }
        self.filter.set_made_runs(&self.model, runs);
        self.keep_cursor_on_a_row();
    }

    fn keep_cursor_on_a_row(&mut self) {
        let shown = |row: &MadeRow| self.filter.proxy_row_of_made(*row).is_some();
        self.made.cursor = self.made.cursor.filter(shown);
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

    /// The row's own fold, or else that of the Lines made from it.
    pub(crate) fn row_fold_state(&self, row: usize) -> FoldState {
        match self.model.fold_state(row) {
            FoldState::NotRunFirst => self
                .model
                .line_at(row)
                .map_or(FoldState::NotRunFirst, |line| {
                    self.filter.made_fold_state(line)
                }),
            own => own,
        }
    }

    pub(crate) fn made_run_words(&self, source: LineId) -> Option<String> {
        let words = self.made.words.get(&source)?;
        Some(words.spoken.to_string())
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
        let line = self.made.line(row);
        line.map(|line| self.model.made_line_text(line, column))
            .unwrap_or_default()
    }

    /// Makes a generated Line current. Its source becomes the active Line.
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

    /// Makes a generated Line current when its source is unfolded; else says `false` and changes nothing.
    pub fn select_generated(&mut self, row: MadeRow, cx: &mut Context<Self>) -> bool {
        let shown = self.filter.proxy_row_of_made(row).is_some();
        if shown {
            self.choose_made_row(row, cx);
        }
        shown
    }

    /// Where the label of this row is, if `x` is on it.
    pub(crate) fn made_label_at(&self, x: f32, proxy_row: usize) -> Option<Bounds<Pixels>> {
        let label = self.made_label_box(self.line_at_row(proxy_row)?)?;
        (f32::from(label.left())..f32::from(label.right()))
            .contains(&x)
            .then_some(label)
    }

    fn made_label_box(&self, source: LineId) -> Option<Bounds<Pixels>> {
        let width = *self.made.label_widths.get(&source)?;
        let column = self.layout.index_of(GridColumn::Text)?;
        let cell = self.layout.cell_rect(self.row_of_line(source)?, column);
        Some(label_bounds(cell, width))
    }

    pub(crate) fn made_label_bounds(&self) -> impl Iterator<Item = Bounds<Pixels>> {
        let sources = self.made.label_widths.keys();
        sources.filter_map(|&source| self.made_label_box(source))
    }

    pub(crate) fn press_made_label(
        &mut self,
        proxy_row: usize,
        source: LineId,
        x: f32,
        only: bool,
        cx: &mut Context<Self>,
    ) {
        if self.has_eye(source) && self.label_icon_at(source, x) == Some(0) {
            let args = json!({ "line": source.0, "only": only });
            cx.defer(move |cx| {
                let _ =
                    CommandRegistry::dispatch_global(TOGGLE_GENERATED_IN_PICTURE, &args, None, cx);
            });
        } else if let Some(SourceState::Failed(failures)) = self.made.state(source) {
            let failure = failures.first().map(|it| it.failure.clone());
            self.apply_row_click(proxy_row, Modifiers::default(), cx);
            self.open_what_fixes(source, failure.as_ref(), cx);
        } else {
            self.toggle_made_run(source, cx);
        }
    }

    pub(crate) fn has_eye(&self, source: LineId) -> bool {
        self.filter.made_fold_state(source) != FoldState::NotRunFirst
    }

    /// Which icon of the label is at `x`, counted from its right end.
    fn label_icon_at(&self, source: LineId, x: f32) -> Option<usize> {
        let label = self.made_label_box(source)?;
        let from_right = f32::from(label.right()) - LABEL_PAD - x;
        Some((from_right.max(0.0) / LABEL_ICON_ROOM) as usize)
    }

    /// The source whose slow-to-play warning is at this point.
    pub(crate) fn slow_warning_at(&self, x: f32, proxy_row: usize) -> Option<LineId> {
        let source = self.line_at_row(proxy_row)?;
        self.made_label_at(x, proxy_row)?;
        self.made.slow(source)?;
        let place = usize::from(self.has_eye(source));
        (self.label_icon_at(source, x) == Some(place)).then_some(source)
    }

    fn open_what_fixes(
        &self,
        source: LineId,
        failure: Option<&GeneratorFailure>,
        cx: &mut Context<Self>,
    ) {
        let asks_for_lua = failure == Some(&GeneratorFailure::LuaNotAllowed);
        let row = self.model.row_of(source);
        let tool = row
            .and_then(|row| self.model.source_row(row)?.tool)
            .filter(|_| !asks_for_lua);
        match tool {
            Some(tool) => self.open_source_tool(tool, cx),
            None => cx.defer(|cx| {
                let _ = CommandRegistry::dispatch_global(SHOW_PROBLEMS, &json!(null), None, cx);
            }),
        }
    }

    pub(crate) fn toggle_made_run(&mut self, source: LineId, cx: &mut Context<Self>) {
        let open = self.filter.made_fold_state(source) == FoldState::Folded;
        self.filter.set_made_run_open(&self.model, source, open);
        self.keep_cursor_on_a_row();
        self.after_made_rows_changed(cx);
    }

    /// Left and Right on a source or its generated Lines. True when the key did something.
    pub(crate) fn made_row_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(source) = self.model.selection().active else {
            return false;
        };
        match (key, self.filter.made_fold_state(source)) {
            ("right", FoldState::Folded) => self.toggle_made_run(source, cx),
            ("left", FoldState::Unfolded) => {
                self.toggle_made_run(source, cx);
                self.reveal_active_row(cx);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn name_made_runs(&mut self, proxy_rows: std::ops::Range<usize>, cx: &App) {
        let unnamed: Vec<LineId> = proxy_rows
            .filter_map(|row| self.line_at_row(row))
            .filter(|line| self.made.info.contains_key(line) && !self.made.words.contains_key(line))
            .collect();
        if unnamed.is_empty() {
            return;
        }
        let words: Vec<(LineId, MadeWords)> = self.with_menu_i18n(cx, |i18n| {
            let named = unnamed.iter().filter_map(|source| {
                let info = self.made.info.get(source)?;
                let count = self.made.view.lines.get(&info.id).map_or(0, Vec::len);
                let state = self.made.state(*source)?;
                let mut words = made_words(i18n, &info.generator, state, count);
                if count > 0 && !self.made.is_seen(*source) {
                    let unseen = i18n.get("grid-hidden-in-the-preview");
                    words.spoken = format!("{}\n{unseen}", words.spoken).into();
                }
                Some((*source, words))
            });
            named.collect()
        });
        for (source, mut words) in words {
            if let Some(slow) = self.made.slow(source) {
                let slow = slow_line_label(slow, cx);
                words.spoken = format!("{}\n{slow}", words.spoken).into();
            }
            self.made.words.insert(source, words);
        }
    }

    pub(crate) fn forget_made_labels(&mut self) {
        self.made.label_widths.clear();
    }

    pub(crate) fn prepare_made_label(
        &mut self,
        source: LineId,
        look: &RowLook<'_>,
    ) -> Option<MadeLabel> {
        let words = self.made.words.get(&source)?;
        let failed = matches!(self.made.state(source), Some(SourceState::Failed(_)));
        let fold = self.filter.made_fold_state(source);
        let seen = (fold != FoldState::NotRunFirst).then(|| self.made.is_seen(source));
        let slow = self.made.slow(source).is_some();
        let folded = match fold {
            FoldState::Folded if !failed => Some(true),
            FoldState::Unfolded if !failed => Some(false),
            _ => None,
        };
        let around = 2.0 * LABEL_PAD
            + folded.map_or(0.0, |_| LABEL_ARROW)
            + seen.map_or(0.0, |_| LABEL_ICON_ROOM)
            + if slow { LABEL_ICON_ROOM } else { 0.0 };
        let cell = self.layout.widths()[self.layout.index_of(GridColumn::Text)?];
        let room = ((cell - 2.0 * CELL_PAD_X) * LABEL_SHARE - around).floor();
        if room < LABEL_MIN_ROOM {
            return None;
        }
        let palette = look.palette;
        let unseen = seen == Some(false) && !palette.is_high_contrast;
        let ink = match (failed, unseen) {
            (true, _) => palette.danger,
            (false, true) => palette.muted.with_alpha(LABEL_UNSEEN_ALPHA),
            (false, false) => palette.muted,
        };
        let text_ink = colour_to_hsla(ink);
        let key = ShapeKey {
            line_id: source,
            column: GridColumn::Text,
            tags_mode: self.model.tags_mode(),
            style_bits: LABEL_STYLE_BITS,
            content_gen: self.made.generation,
            theme_gen: look.theme_gen,
        };
        let shape = |text: &str| {
            shape_one_line(look.text_system, text, look.font, text_ink, look.label_size)
        };
        let shaped = self.cache.get_or_shape(key, || shape(&words.label));
        let text = self.fitted(key, shaped, room, look.label_size, text_ink, look);
        let width = (f32::from(text.width) + around).ceil();
        self.made.label_widths.insert(source, width);
        Some(MadeLabel {
            text,
            width,
            folded,
            failed,
            ink,
            seen,
            slow,
        })
    }

    fn fitted(
        &mut self,
        key: ShapeKey,
        shaped: Arc<gpui::ShapedLine>,
        room: f32,
        text_size: Pixels,
        ink: gpui::Hsla,
        look: &RowLook<'_>,
    ) -> Arc<gpui::ShapedLine> {
        if f32::from(shaped.width) <= room {
            return shaped;
        }
        let elided_key = ElidedKey {
            cell: key,
            room_bits: room.to_bits(),
        };
        self.elided_cache.get_or_shape(elided_key, || {
            elided(&shaped, room, look.font, text_size, ink, look.text_system)
        })
    }

    pub(crate) fn prepare_made_row(
        &mut self,
        proxy_row: usize,
        row: MadeRow,
        look: &RowLook<'_>,
    ) -> PreparedRow {
        let palette = look.palette;
        let current = self.made.cursor == Some(row);
        let source = self.model.row_of(row.source);
        let depth = source.map_or(0, |source| self.model.group_depth_at(source));
        let text_indent = FOLD_INDENT + GROUP_INDENT * (depth + 1) as f32;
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
        let mut cells = Vec::with_capacity(columns.len());
        for (&column, width) in columns.iter().zip(widths) {
            let (indent, right) = match column {
                GridColumn::Number => (self.layout.qc_gutter(), gutter),
                GridColumn::Text => (text_indent, 0.0),
                _ => (0.0, 0.0),
            };
            let room = width - CELL_PAD_X * 2.0 - indent - right;
            let ink = colour_to_hsla(faded(if column == GridColumn::Number {
                look.number_ink
            } else {
                palette.text
            }));
            let key = ShapeKey {
                line_id: LineId(row.key()),
                column,
                tags_mode: self.model.tags_mode(),
                style_bits: 0,
                content_gen: self.made.generation,
                theme_gen: look.theme_gen,
            };
            let shaped = self.cache.get_or_shape(key, || {
                let mut text = if column == GridColumn::Number {
                    MADE_NUMBER.to_owned()
                } else {
                    let line = self.made.line(row);
                    line.map(|line| self.model.made_line_text(line, column))
                        .unwrap_or_default()
                };
                if let Some((end, _)) = text.char_indices().nth(SHAPED_CHARS) {
                    text.truncate(end);
                }
                if text.is_empty() {
                    return gpui::ShapedLine::default();
                }
                shape_one_line(look.text_system, &text, look.font, ink, look.font_size)
            });
            cells.push(self.fitted(key, shaped, room, look.font_size, ink, look));
        }
        let geometry = self.layout.geometry;
        let top =
            geometry.header_height + proxy_row as f32 * geometry.row_height - self.layout.content_y;
        PreparedRow {
            text_indent,
            selected: current,
            active: current,
            background: row_background(palette, proxy_row, false, current, false),
            label_ink: look.number_ink,
            line_state: if self.made.is_changed(row) {
                line_state::CHANGED
            } else {
                0
            },
            cells,
            ..PreparedRow::at(top, palette)
        }
    }

    pub(crate) fn undo_change_row(&self, cx: &App) -> Option<MenuItem> {
        let row = self.made.cursor.filter(|row| self.made.is_changed(*row))?;
        let commands = cx.try_global::<CommandRegistry>()?;
        commands.has_handler(UNDO_CHANGE).then(|| {
            let text =
                self.with_menu_i18n(cx, |i18n| i18n.get("grid-undo-this-change").into_owned());
            let args = json!({ "line": row.source.0, "index": row.index });
            let item = LiteralMenuItem::new(UNDO_CHANGE, text);
            item.args(args).enabled(true).into()
        })
    }

    pub(crate) fn open_source_tool(&self, tool: SourceTool, cx: &mut Context<Self>) {
        let command = tool_command(tool);
        cx.defer(move |cx| {
            let args = json!({ "edit": true });
            let _ = CommandRegistry::dispatch_global(command, &args, None, cx);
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

/// What to do once a generated Line is an ordinary one.
pub(crate) enum BakeFor<'a> {
    Command(&'a str),
    Key(&'a Keystroke),
}

/// Asks to bake when a generated Line is current in `grid`, instead of changing its source.
pub(crate) fn asks_to_bake(
    grid: &Entity<GridView>,
    after: BakeFor<'_>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let current = grid.read(cx).made.cursor;
    if let Some(row) = current {
        ask_to_bake(row, after, window, cx);
    }
    current.is_some()
}

pub(crate) fn ask_to_bake(row: MadeRow, after: BakeFor<'_>, window: &mut Window, cx: &mut App) {
    let MadeRow { source, index } = row;
    let args = match after {
        BakeFor::Command(then) => json!({ "line": source.0, "index": index, "then": then }),
        BakeFor::Key(key) => json!({
            "line": source.0,
            "index": index,
            "key": key.unparse(cx.platform_info().os),
            "text": key.key_char,
        }),
    };
    window.defer(cx, move |window, cx| {
        let _ = CommandRegistry::dispatch_global(ASK_BAKE, &args, Some(window), cx);
    });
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
