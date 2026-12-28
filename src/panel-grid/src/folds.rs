use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, Edges, PathBuilder, Pixels, ShapedLine, SharedString, TextAlign, Window,
    fill, point, px, size,
};
use hikari_grid_core::{
    FoldState, GridColumn, HiddenBlockKind, LineTableModel, RowKind, SourceKind,
};
use hikari_hss::LineStatus;
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_subtitle::LineId;
use hikari_theme::Colour;

use crate::colors::{GridPalette, colour_to_hsla};
use crate::geometry::{FOLD_INDENT, GROUP_INDENT};
use crate::view::{CELL_PAD_X, GridActiveLineEvent, GridView};

pub(crate) const GROUP_PILL_PAD_X: f32 = 6.0;
pub(crate) const GROUP_PILL_MIN_WIDTH: f32 = 18.0;
pub(crate) const GROUP_PILL_GAP: f32 = 8.0;
const GROUP_DEPTH_STEP_X: f32 = 6.0;
const GROUP_ACCENT_BAR_WIDTH: f32 = 3.0;
const GROUP_MEMBER_RAIL_WIDTH: f32 = 2.0;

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
    if model.row_kind(row) == RowKind::GroupHeader && column != GridColumn::Text {
        return String::new();
    }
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

pub(crate) struct GroupCountPill {
    text: Arc<ShapedLine>,
    width: f32,
    bg: Colour,
    border: Colour,
}

impl GroupCountPill {
    pub(crate) fn new(
        text: Arc<ShapedLine>,
        selected: bool,
        closed: bool,
        palette: &GridPalette,
    ) -> Self {
        let width = (f32::from(text.width) + GROUP_PILL_PAD_X * 2.0).max(GROUP_PILL_MIN_WIDTH);
        let (bg, border) = if selected || !closed {
            (
                palette.panel,
                if palette.is_high_contrast {
                    palette.text
                } else {
                    palette.line
                },
            )
        } else {
            (palette.group_pill_bg, palette.group_pill_border)
        };
        Self {
            text,
            width,
            bg,
            border,
        }
    }

    pub(crate) fn room(&self) -> f32 {
        self.width + GROUP_PILL_GAP
    }

    pub(crate) fn paint(
        &self,
        cell: Bounds<Pixels>,
        text_x: f32,
        title_width: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        let col_right = f32::from(cell.origin.x) + f32::from(cell.size.width);
        let start_x = if title_width > 0.0 {
            text_x + title_width + GROUP_PILL_GAP
        } else {
            text_x
        };
        let pill_x = start_x.min(col_right - CELL_PAD_X - self.width);
        if pill_x < text_x - 0.5 || pill_x + self.width > col_right - CELL_PAD_X + 0.5 {
            return;
        }
        let rh = f32::from(cell.size.height);
        let row_y = f32::from(cell.origin.y);
        let pill_h = (rh - 6.0).clamp(14.0, (rh - 2.0).max(14.0));
        let pill_y = row_y + (rh - pill_h) / 2.0;
        window.paint_quad(gpui::quad(
            Bounds::new(
                point(px(pill_x), px(pill_y)),
                size(px(self.width), px(pill_h)),
            ),
            px(pill_h / 2.0),
            colour_to_hsla(self.bg),
            px(1.0),
            colour_to_hsla(self.border),
            gpui::BorderStyle::Solid,
        ));
        let label_x = pill_x + (self.width - f32::from(self.text.width)) / 2.0;
        let _ = self.text.paint(
            point(px(label_x), cell.origin.y),
            cell.size.height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

pub(crate) fn paint_group_number_rail(
    window: &mut Window,
    cell: Bounds<Pixels>,
    is_header: bool,
    depth: usize,
    selected: bool,
    palette: &GridPalette,
) {
    if is_header {
        let colour = if selected {
            palette.accent
        } else {
            palette.group_accent
        };
        window.paint_quad(fill(
            Bounds::new(
                cell.origin,
                size(px(GROUP_ACCENT_BAR_WIDTH), cell.size.height),
            ),
            colour_to_hsla(colour),
        ));
    } else if depth > 0 {
        window.paint_quad(fill(
            Bounds::new(
                cell.origin,
                size(px(GROUP_MEMBER_RAIL_WIDTH), cell.size.height),
            ),
            colour_to_hsla(palette.group_rail),
        ));
    }
}

pub(crate) fn paint_group_chevron(
    window: &mut Window,
    cell: Bounds<Pixels>,
    qc_gutter: f32,
    right_gutter: f32,
    depth: usize,
    closed: bool,
    ink: Colour,
) {
    let x = f32::from(cell.origin.x);
    let y = f32::from(cell.origin.y);
    let w = f32::from(cell.size.width);
    let h = f32::from(cell.size.height);
    let min_cx = x + qc_gutter + 12.0;
    let max_cx = (x + w - right_gutter - 7.0).max(min_cx.min(x + w / 2.0));
    let cx = (min_cx + (depth as f32) * GROUP_DEPTH_STEP_X).min(max_cx);
    let cy = y + h / 2.0;
    paint_chevron_stroke(window, cx, cy, closed, 1.5, ink);
}

pub(crate) fn paint_group_text_guides(
    window: &mut Window,
    cell: Bounds<Pixels>,
    min_x: f32,
    depth: usize,
    has_fold_arrow: bool,
    palette: &GridPalette,
) {
    if depth == 0 {
        return;
    }
    let col_x = f32::from(cell.origin.x);
    let col_right = col_x + f32::from(cell.size.width);
    let fold_offset = if has_fold_arrow { FOLD_INDENT } else { 0.0 };
    let rail = colour_to_hsla(palette.group_rail);
    for level in 0..depth {
        let gx = (col_x + CELL_PAD_X + fold_offset + (level as f32) * GROUP_INDENT + 4.0).round();
        if gx + 1.0 > col_right {
            break;
        }
        if gx >= min_x {
            window.paint_quad(fill(
                Bounds::new(
                    point(px(gx), cell.origin.y),
                    size(px(1.0), cell.size.height),
                ),
                rail,
            ));
        }
    }
}

/// Draws the hairline divider and compact strip indicator of a filter-hidden or revealed block at `border_y`.
pub(crate) fn paint_block_mark(
    window: &mut Window,
    x: f32,
    border_y: f32,
    strip_width: f32,
    width: f32,
    mark: HiddenBlockKind,
    palette: &GridPalette,
) {
    if mark == HiddenBlockKind::None || strip_width <= 0.0 {
        return;
    }
    let border_y = border_y.round();
    let closed = mark == HiddenBlockKind::Hidden;
    let rule_colour = if closed {
        if palette.is_high_contrast {
            palette.accent
        } else {
            palette.group_rail
        }
    } else {
        palette.line
    };
    let rule_left = x + strip_width;
    let rule_width = (width - strip_width).max(0.0);
    if rule_width > 0.0 {
        window.paint_quad(fill(
            Bounds::new(
                point(px(rule_left), px(border_y - 1.0)),
                size(px(rule_width), px(1.0)),
            ),
            colour_to_hsla(rule_colour),
        ));
    }
    let pill_w = (strip_width - 4.0).clamp(8.0, 10.0);
    let pill_h = 8.0;
    let pill_x = (x + (strip_width - pill_w) / 2.0).round();
    let pill_y = border_y - pill_h / 2.0;
    let pill_bg = if closed && !palette.is_high_contrast {
        palette.group_pill_bg
    } else {
        palette.raised
    };
    let pill_border = if closed {
        palette.accent
    } else {
        palette.muted
    };
    let glyph_ink = if closed {
        if palette.is_high_contrast {
            palette.text
        } else {
            palette.group_pill_ink
        }
    } else {
        palette.muted
    };
    window.paint_quad(gpui::quad(
        Bounds::new(point(px(pill_x), px(pill_y)), size(px(pill_w), px(pill_h))),
        px(pill_h / 2.0),
        colour_to_hsla(pill_bg),
        px(1.0),
        colour_to_hsla(pill_border),
        gpui::BorderStyle::Solid,
    ));
    let cx = pill_x + pill_w / 2.0;
    let cy = pill_y + pill_h / 2.0;
    let glyph = colour_to_hsla(glyph_ink);
    window.paint_quad(fill(
        Bounds::new(point(px(cx - 2.0), px(cy - 0.5)), size(px(4.0), px(1.0))),
        glyph,
    ));
    if closed {
        window.paint_quad(fill(
            Bounds::new(point(px(cx - 0.5), px(cy - 2.0)), size(px(1.0), px(4.0))),
            glyph,
        ));
    }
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

fn paint_chevron_stroke(
    window: &mut Window,
    cx: f32,
    cy: f32,
    folded: bool,
    stroke_width: f32,
    ink: Colour,
) {
    let [from, tip, to] = if folded {
        [(-2.0, -3.5), (2.0, 0.0), (-2.0, 3.5)]
    } else {
        [(-3.5, -2.0), (0.0, 2.0), (3.5, -2.0)]
    }
    .map(|(dx, dy)| point(px(cx + dx), px(cy + dy)));
    let mut arrow = PathBuilder::stroke(px(stroke_width));
    arrow.move_to(from);
    arrow.line_to(tip);
    arrow.line_to(to);
    if let Ok(arrow) = arrow.build() {
        window.paint_path(arrow, colour_to_hsla(ink));
    }
}

/// The fold arrow with its middle at `cx`, `cy`.
pub(crate) fn paint_arrow(window: &mut Window, cx: f32, cy: f32, folded: bool, ink: Colour) {
    paint_chevron_stroke(window, cx, cy, folded, 1.2, ink);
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
