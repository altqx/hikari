use std::collections::HashMap;
use std::ops::Range;

use gpui::{
    App, Bounds, Context, Edges, PathBuilder, Pixels, SharedString, Window, fill, outline, point,
    px, size,
};
use hikari_grid_core::{FoldState, GridColumn, HiddenBlockKind, LineTableModel, SourceKind};
use hikari_hss::LineStatus;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_subtitle::LineId;
use hikari_theme::Colour;

use crate::colors::colour_to_hsla;
use crate::geometry::FOLD_INDENT;
use crate::view::{CELL_PAD_X, GridActiveLineEvent, GridView};

/// Asks the host to open or close part of the document; the grid doesn't edit it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridToggleRequested {
    /// The line group with this description line.
    Group(LineId),
    /// The hidden block after this document row, or before the first line when `None`.
    HiddenBlock(Option<usize>),
}

/// The interface language's words in the shown rows.
#[derive(Default)]
pub(crate) struct RowLabels {
    /// "3 generated lines" by line count, for the runs shown so far.
    folded_runs: HashMap<usize, SharedString>,
    source: Option<SourceLabels>,
}

impl RowLabels {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }
}

struct SourceLabels {
    kanji: SharedString,
    translation: SharedString,
    draft: SharedString,
    translated: SharedString,
    edited: SharedString,
    checked: SharedString,
    finished: SharedString,
}

impl SourceLabels {
    fn new(i18n: &I18n) -> Self {
        let text = |id: &str| SharedString::from(i18n.get(id).into_owned());
        Self {
            kanji: text("grid-karaoke-kanji"),
            translation: text("grid-translation"),
            draft: text("grid-status-draft"),
            translated: text("grid-status-translated"),
            edited: text("grid-status-edited"),
            checked: text("grid-status-checked"),
            finished: text("grid-status-final"),
        }
    }

    fn status(&self, status: LineStatus) -> &SharedString {
        match status {
            LineStatus::Draft => &self.draft,
            LineStatus::Translated => &self.translated,
            LineStatus::Edited => &self.edited,
            LineStatus::Checked => &self.checked,
            LineStatus::Final => &self.finished,
        }
    }
}

pub(crate) fn shown_text(
    model: &LineTableModel,
    labels: &RowLabels,
    row: usize,
    column: GridColumn,
) -> String {
    if column == GridColumn::Text
        && model.run_folded(row)
        && let Some(label) = labels.folded_runs.get(&model.run_size(row))
    {
        return label.to_string();
    }
    let text = model.display_text(row, column);
    let Some(words) = &labels.source else {
        return text;
    };
    if column == GridColumn::Status {
        let status = model.details(row).and_then(|details| details.status);
        return status.map_or(text, |status| words.status(status).to_string());
    }
    let Some(source) = model.source_row(row) else {
        return text;
    };
    match (column, &source.kind) {
        (GridColumn::Style, Some(SourceKind::KaraokePart { translation, .. })) => {
            let part = if *translation {
                &words.translation
            } else {
                &words.kanji
            };
            format!("{part} · {text}")
        }
        _ => text,
    }
}

impl GridView {
    pub(crate) fn label_rows(&mut self, proxy_rows: Range<usize>, cx: &App) {
        if self.model.has_source_rows() && self.row_labels.source.is_none() {
            self.row_labels.source = Some(self.with_menu_i18n(cx, SourceLabels::new));
        }
        if !self.model.fold_generated() {
            return;
        }
        let missing: Vec<usize> = proxy_rows
            .filter_map(|row| self.filter.source_row(row))
            .filter(|&row| self.model.run_folded(row))
            .map(|row| self.model.run_size(row))
            .filter(|count| !self.row_labels.folded_runs.contains_key(count))
            .collect();
        if missing.is_empty() {
            return;
        }
        let labels: Vec<(usize, SharedString)> = self.with_menu_i18n(cx, |i18n| {
            missing
                .into_iter()
                .map(|count| {
                    let mut args = FluentArgs::new();
                    args.set("count", FluentValue::from(count as i64));
                    (count, i18n.format("grid-generated-lines", &args).into())
                })
                .collect()
        });
        self.row_labels.folded_runs.extend(labels);
    }

    pub fn toggle_fold(&mut self, first: LineId, cx: &mut Context<Self>) {
        let Some(row) = self.model.row_of(first) else {
            return;
        };
        let fold = match self.model.fold_state(row) {
            FoldState::NotRunFirst => return,
            FoldState::Folded => false,
            FoldState::Unfolded => true,
        };
        if fold {
            self.select_folded_whole(Some(first), cx);
        }
        self.set_run_folded(first, fold, cx);
    }

    pub(crate) fn select_folded_whole(&mut self, first: Option<LineId>, cx: &mut Context<Self>) {
        let next = self
            .model
            .folded_whole(self.model.selection().clone(), first);
        if next == *self.model.selection() {
            return;
        }
        let active = next.active;
        self.model.set_selection(next, self.model.anchor());
        if let Some(line_id) = active {
            cx.emit(GridActiveLineEvent {
                line_id,
                fallback: false,
            });
        }
    }

    pub(crate) fn fold_at_active_row(&self, state: FoldState) -> Option<LineId> {
        let row = self.filter.source_row(self.current_row()?)?;
        (self.model.fold_state(row) == state)
            .then(|| self.model.line_at(row))
            .flatten()
    }

    pub(crate) fn fold_arrow_at(&self, x: f32, proxy_row: usize) -> Option<LineId> {
        let column = self.layout.column_at(x)?;
        if self.layout.column(column) != Some(GridColumn::Text)
            || x >= self.layout.column_x(column) + CELL_PAD_X + FOLD_INDENT
        {
            return None;
        }
        let row = self.filter.source_row(proxy_row)?;
        (self.model.fold_state(row) != FoldState::NotRunFirst)
            .then(|| self.model.line_at(row))
            .flatten()
    }

    pub(crate) fn press_block_strip(&self, y: f32, cx: &mut Context<Self>) {
        let geometry = self.layout.geometry;
        if y <= geometry.header_height / 2.0 {
            return;
        }
        let border = (y - geometry.header_height + self.layout.content_y) / geometry.row_height;
        let (mark, block) = match (border + 0.5).max(0.0) as usize {
            0 => (self.model.header_block(), None),
            next_row => {
                let Some(row) = self.filter.source_row(next_row - 1) else {
                    return;
                };
                (
                    self.model.block_mark(row),
                    Some(self.model.hidden_block_row(row)),
                )
            }
        };
        if mark != HiddenBlockKind::None {
            cx.emit(GridToggleRequested::HiddenBlock(block));
        }
    }
}

fn paint_box(window: &mut Window, x: f32, y: f32, closed: bool, ink: Colour) {
    let ink = colour_to_hsla(ink);
    let part =
        |x: f32, y: f32, w: f32, h: f32| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    window.paint_quad(outline(
        part(x, y, 10.0, 10.0),
        ink,
        gpui::BorderStyle::Solid,
    ));
    window.paint_quad(fill(part(x + 2.0, y + 4.0, 6.0, 1.0), ink));
    if closed {
        window.paint_quad(fill(part(x + 4.0, y + 2.0, 1.0, 6.0), ink));
    }
}

pub(crate) fn paint_group_box(
    window: &mut Window,
    cell: Bounds<Pixels>,
    closed: bool,
    ink: Colour,
) {
    let x = f32::from(cell.origin.x).round() + CELL_PAD_X;
    let y = f32::from(cell.origin.y) + (f32::from(cell.size.height) - 9.0) / 2.0;
    paint_box(window, x, y.floor(), closed, ink);
}

/// Draws the mark of a hidden or shown filter block on the row border at `border_y`.
pub(crate) fn paint_block_mark(
    window: &mut Window,
    x: f32,
    border_y: f32,
    width: f32,
    mark: HiddenBlockKind,
    ink: Colour,
) {
    if mark == HiddenBlockKind::None {
        return;
    }
    let border_y = border_y.round();
    let closed = mark == HiddenBlockKind::Hidden;
    paint_box(window, x + 1.0, border_y - 5.0, closed, ink);
    window.paint_quad(fill(
        Bounds::new(
            point(px(x + 11.0), px(border_y - 1.0)),
            size(px((width - 11.0).max(0.0)), px(1.0)),
        ),
        colour_to_hsla(ink),
    ));
}

pub(crate) fn paint_fold_arrow(
    window: &mut Window,
    cell: Bounds<Pixels>,
    folded: bool,
    ink: Colour,
) {
    let x = f32::from(cell.origin.x) + CELL_PAD_X + FOLD_INDENT / 2.0 - 2.0;
    let y = f32::from(cell.origin.y) + f32::from(cell.size.height) / 2.0;
    paint_arrow(window, x, y, folded, ink);
}

/// The fold arrow with its middle at `cx`, `cy`.
pub(crate) fn paint_arrow(window: &mut Window, cx: f32, cy: f32, folded: bool, ink: Colour) {
    let [from, tip, to] = if folded {
        [(-2.0, -4.0), (2.0, 0.0), (-2.0, 4.0)]
    } else {
        [(-4.0, -2.0), (0.0, 2.0), (4.0, -2.0)]
    }
    .map(|(dx, dy)| point(px(cx + dx), px(cy + dy)));
    let mut arrow = PathBuilder::stroke(px(1.2));
    arrow.move_to(from);
    arrow.line_to(tip);
    arrow.line_to(to);
    if let Ok(arrow) = arrow.build() {
        window.paint_path(arrow, colour_to_hsla(ink));
    }
}

pub(crate) fn paint_folded_edges(window: &mut Window, row: Bounds<Pixels>, line: Colour) {
    window.paint_quad(gpui::quad(
        row,
        px(0.0),
        gpui::transparent_black(),
        Edges {
            top: px(1.0),
            bottom: px(1.0),
            ..Edges::default()
        },
        colour_to_hsla(line),
        gpui::BorderStyle::Dashed,
    ));
}
