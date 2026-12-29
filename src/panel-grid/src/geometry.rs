use std::collections::HashMap;

use gpui::{App, Bounds, Pixels, Point, Size, point, px, size};
use hikari_grid_core::{FoldState, GridColumn, LineFilterModel, LineTableModel, SourceKind};
use hikari_theme::UiFont;

use crate::karaoke_strip::KARAOKE_GUTTER;

pub const SCROLLBAR_ROOM: f32 = 14.0;
pub const MINIMAP_WIDTH: f32 = 44.0;
pub(crate) const MINIMAP_EDGE_MARK: f32 = 3.0;
pub const MINIMAP_MIN_PANEL_WIDTH: f32 = 280.0;
pub const MINIMAP_MIN_PANEL_HEIGHT: f32 = 120.0;
pub const MIN_COLUMN_WIDTH: f32 = 28.0;
pub const MIN_TEXT_COLUMN_WIDTH: f32 = 120.0;
pub const QC_GUTTER_EXTRA: f32 = 12.0;
pub const ROW_MARKS_GUTTER_EXTRA: f32 = 8.0;
pub const BLOCK_MARK_STRIP_WIDTH: f32 = 14.0;
pub const GROUP_INDENT: f32 = 12.0;
pub const FOLD_INDENT: f32 = 14.0;
pub const FILTER_FIELD_WIDTH: f32 = 240.0;
pub const FILTER_FIELD_MIN_WIDTH: f32 = 120.0;

/// Width of the header's filter field, or `None` when the header has no room for it and `beside`.
pub fn filter_field_width(header_room: f32, beside: f32) -> Option<f32> {
    let left = header_room.floor() - beside;
    (left >= FILTER_FIELD_MIN_WIDTH).then(|| left.min(FILTER_FIELD_WIDTH))
}

/// Pure vertical scroll-to-row geometry matching `LineGridTest::geometryMapsScrollToRows`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridGeometry {
    pub header_height: f32,
    pub row_height: f32,
}

/// Height of a Grid row and of the header: a line of the program font and 6 px.
pub fn grid_row_height(cx: &App) -> f32 {
    f32::from(UiFont::label_height(cx)).ceil() + 6.0
}

impl GridGeometry {
    pub const fn new(header_height: f32, row_height: f32) -> Self {
        Self {
            header_height,
            row_height,
        }
    }

    pub fn first_visible_row(self, content_y: f32) -> usize {
        if self.row_height <= 0.0 || content_y <= 0.0 {
            return 0;
        }
        (content_y / self.row_height).floor() as usize
    }

    pub fn visible_row_count(
        self,
        content_y: f32,
        viewport_height: f32,
        row_count: usize,
    ) -> usize {
        if self.row_height <= 0.0 || viewport_height <= self.header_height || row_count == 0 {
            return 0;
        }
        let first = self.first_visible_row(content_y);
        if first >= row_count {
            return 0;
        }
        let body_height = viewport_height - self.header_height;
        let top_offset = content_y.max(0.0) - (first as f32) * self.row_height;
        let fit = ((body_height + top_offset) / self.row_height).ceil() as usize;
        fit.min(row_count - first)
    }

    pub fn row_at(self, y: f32, content_y: f32, row_count: usize) -> Option<usize> {
        if self.row_height <= 0.0 || y < self.header_height || row_count == 0 {
            return None;
        }
        let row = ((y - self.header_height + content_y.max(0.0)) / self.row_height).floor();
        if row < 0.0 {
            return None;
        }
        let idx = row as usize;
        (idx < row_count).then_some(idx)
    }

    pub fn content_height(self, row_count: usize) -> f32 {
        self.header_height + (row_count as f32) * self.row_height
    }
}

/// Default width in logical pixels for each column before user overrides or autofit.
pub fn default_column_width(col: GridColumn) -> f32 {
    match col {
        GridColumn::Number => 44.0,
        GridColumn::Layer => 30.0,
        GridColumn::Start | GridColumn::End => 88.0,
        GridColumn::Style | GridColumn::Actor | GridColumn::Speaker => 90.0,
        GridColumn::MarginLeft | GridColumn::MarginRight | GridColumn::MarginVertical => 38.0,
        GridColumn::Effect => 60.0,
        GridColumn::Status => 72.0,
        GridColumn::Cps => 36.0,
        GridColumn::Wraps => 46.0,
        GridColumn::Text | GridColumn::Translation => MIN_TEXT_COLUMN_WIDTH,
    }
}

pub(crate) fn text_indent(model: &LineTableModel, row: usize) -> f32 {
    let fold = if model.fold_state(row) == FoldState::NotRunFirst {
        0.0
    } else {
        FOLD_INDENT
    };
    let part = match model
        .source_row(row)
        .and_then(|source| source.kind.as_ref())
    {
        Some(SourceKind::KaraokePart { .. }) => FOLD_INDENT + GROUP_INDENT,
        _ => 0.0,
    };
    fold + part + GROUP_INDENT * model.group_depth_at(row) as f32
}

/// Manages visible columns, user/autofit widths, horizontal/vertical scroll offsets, and cell bounds.
#[derive(Debug, Clone)]
pub struct ColumnLayout {
    pub geometry: GridGeometry,
    pub total_size: Size<f32>,
    pub content_x: f32,
    pub content_y: f32,
    pub v_scrollbar_room: f32,
    columns: Vec<GridColumn>,
    widths: Vec<f32>,
    saved_widths: HashMap<GridColumn, f32>,
    fitted_widths: HashMap<GridColumn, f32>,
    widths_gen: u64,
    qc_gutter_extra: f32,
    marks_gutter_extra: f32,
    karaoke_gutter_extra: f32,
    block_strip: f32,
    v_scroll_shown: bool,
    h_scroll_shown: bool,
}

impl ColumnLayout {
    pub fn new(row_height: f32) -> Self {
        Self {
            geometry: GridGeometry::new(row_height, row_height),
            total_size: size(800.0, 400.0),
            content_x: 0.0,
            content_y: 0.0,
            v_scrollbar_room: SCROLLBAR_ROOM,
            columns: Vec::new(),
            widths: Vec::new(),
            saved_widths: HashMap::new(),
            fitted_widths: HashMap::new(),
            widths_gen: 0,
            qc_gutter_extra: 0.0,
            marks_gutter_extra: 0.0,
            karaoke_gutter_extra: 0.0,
            block_strip: 0.0,
            v_scroll_shown: false,
            h_scroll_shown: false,
        }
    }

    pub fn marks_gutter(&self) -> f32 {
        self.marks_gutter_extra
    }

    pub fn karaoke_gutter(&self) -> f32 {
        self.karaoke_gutter_extra
    }

    fn number_gutters(&self) -> f32 {
        self.qc_gutter_extra + self.marks_gutter_extra + self.karaoke_gutter_extra
    }

    /// From the right edge of the # cell to a source's glyph. The row's state mark is between them.
    pub(crate) fn source_glyph_inset(&self) -> f32 {
        self.marks_gutter_extra + self.karaoke_gutter_extra - 4.0
    }

    pub fn qc_gutter(&self) -> f32 {
        self.qc_gutter_extra
    }

    /// Width of the strip left of the columns that holds the hidden blocks' marks; 0 without filtering.
    pub fn block_strip(&self) -> f32 {
        self.block_strip
    }

    pub fn columns(&self) -> &[GridColumn] {
        &self.columns
    }

    pub fn widths(&self) -> &[f32] {
        &self.widths
    }

    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    pub fn column(&self, vis_idx: usize) -> Option<GridColumn> {
        self.columns.get(vis_idx).copied()
    }

    pub fn index_of(&self, col: GridColumn) -> Option<usize> {
        self.columns.iter().position(|&c| c == col)
    }

    pub fn text_column_index(&self) -> Option<usize> {
        self.index_of(GridColumn::Text)
    }

    pub fn vertical_scrollbar_shown(&self) -> bool {
        self.v_scroll_shown
    }

    pub fn horizontal_scrollbar_shown(&self) -> bool {
        self.h_scroll_shown
    }

    pub fn viewport_width(&self) -> f32 {
        let room = if self.v_scroll_shown {
            self.v_scrollbar_room
        } else {
            0.0
        };
        (self.total_size.width - room).max(1.0)
    }

    pub fn viewport_height(&self) -> f32 {
        let room = if self.h_scroll_shown {
            SCROLLBAR_ROOM
        } else {
            0.0
        };
        (self.total_size.height - room).max(1.0)
    }

    pub fn content_width(&self) -> f32 {
        self.block_strip + self.widths.iter().sum::<f32>()
    }

    pub fn content_height(&self, row_count: usize) -> f32 {
        self.geometry.content_height(row_count)
    }

    pub fn max_scroll_x(&self) -> f32 {
        (self.content_width() - self.viewport_width()).max(0.0)
    }

    pub fn max_scroll_y(&self, row_count: usize) -> f32 {
        (self.content_height(row_count) - self.viewport_height()).max(0.0)
    }

    pub fn saved_widths(&self) -> &HashMap<GridColumn, f32> {
        &self.saved_widths
    }

    pub(crate) fn widths_generation(&self) -> u64 {
        self.widths_gen
    }

    /// Unsaved widths of fixed columns, already widened to fit their header labels.
    pub fn set_fitted_widths(&mut self, widths: HashMap<GridColumn, f32>) {
        self.fitted_widths = widths;
        self.widths_gen = self.widths_gen.wrapping_add(1);
    }

    pub fn load_saved_widths(&mut self, widths: HashMap<GridColumn, f32>) {
        self.saved_widths = widths;
        self.widths_gen = self.widths_gen.wrapping_add(1);
    }

    pub fn set_column_width(&mut self, col: GridColumn, width: f32) {
        let min = if matches!(col, GridColumn::Text | GridColumn::Translation) {
            MIN_TEXT_COLUMN_WIDTH
        } else {
            MIN_COLUMN_WIDTH
        };
        self.saved_widths.insert(col, width.max(min));
        self.widths_gen = self.widths_gen.wrapping_add(1);
    }

    pub fn reset_column_width(&mut self, col: GridColumn) {
        self.saved_widths.remove(&col);
        self.widths_gen = self.widths_gen.wrapping_add(1);
    }

    /// Recomputes visible columns, widths, scrollbar visibility, and clamped scroll offsets.
    pub fn recompute(&mut self, model: &LineTableModel, row_count: usize, v_scrollbar_room: f32) {
        self.v_scrollbar_room = v_scrollbar_room;
        self.columns.clear();
        for col in GridColumn::ALL {
            if model.column_shown(col) {
                self.columns.push(col);
            }
        }

        let room_if = |needed: bool, room: f32| if needed { room } else { 0.0 };
        self.qc_gutter_extra = room_if(
            model.has_qc_notes() || model.has_source_notes(),
            QC_GUTTER_EXTRA,
        );
        self.karaoke_gutter_extra = room_if(model.has_source_glyphs(), KARAOKE_GUTTER);
        self.marks_gutter_extra = room_if(model.has_row_marks(), ROW_MARKS_GUTTER_EXTRA);
        self.block_strip = room_if(model.is_filtered(), BLOCK_MARK_STRIP_WIDTH);

        let content_h = self.content_height(row_count);
        let mut v_shown = content_h > self.total_size.height + 0.5;
        let mut h_shown = false;

        for _ in 0..2 {
            let vw =
                (self.total_size.width - if v_shown { v_scrollbar_room } else { 0.0 }).max(1.0);
            self.compute_widths_for_viewport(vw);
            let cw = self.content_width();
            h_shown = cw > vw + 0.5;
            let vh = (self.total_size.height - if h_shown { SCROLLBAR_ROOM } else { 0.0 }).max(1.0);
            let next_v = content_h > vh + 0.5;
            if next_v == v_shown {
                break;
            }
            v_shown = next_v;
        }
        self.v_scroll_shown = v_shown;
        self.h_scroll_shown = h_shown;
        let vw = self.viewport_width();
        self.compute_widths_for_viewport(vw);
        self.clamp_scroll(row_count);
    }

    fn compute_widths_for_viewport(&mut self, viewport_width: f32) {
        self.widths.clear();
        self.widths.reserve(self.columns.len());

        let mut fixed_sum = 0.0f32;
        let mut text_idx = None;
        let mut translation_idx = None;

        for (idx, &col) in self.columns.iter().enumerate() {
            let mut w = self
                .saved_widths
                .get(&col)
                .copied()
                .or_else(|| self.fitted_widths.get(&col).copied())
                .unwrap_or_else(|| default_column_width(col));
            if col == GridColumn::Number {
                w += self.number_gutters();
            }
            if col == GridColumn::Text {
                text_idx = Some(idx);
            } else if col == GridColumn::Translation {
                translation_idx = Some(idx);
            } else {
                fixed_sum += w;
            }
            self.widths.push(w);
        }

        let remaining = (viewport_width - self.block_strip - fixed_sum).max(0.0);
        match (text_idx, translation_idx) {
            (Some(ti), None) => {
                let target = self
                    .saved_widths
                    .get(&GridColumn::Text)
                    .copied()
                    .map(|saved| saved.max(remaining))
                    .unwrap_or(remaining);
                self.widths[ti] = target.max(MIN_TEXT_COLUMN_WIDTH);
            }
            (Some(ti), Some(tri)) => {
                let text_base = self
                    .saved_widths
                    .get(&GridColumn::Text)
                    .copied()
                    .unwrap_or(MIN_TEXT_COLUMN_WIDTH)
                    .max(MIN_TEXT_COLUMN_WIDTH);
                let trans_base = self
                    .saved_widths
                    .get(&GridColumn::Translation)
                    .copied()
                    .unwrap_or(MIN_TEXT_COLUMN_WIDTH)
                    .max(MIN_TEXT_COLUMN_WIDTH);
                if remaining >= text_base + trans_base {
                    let extra = remaining - (text_base + trans_base);
                    self.widths[ti] = text_base + extra * 0.5;
                    self.widths[tri] = trans_base + extra * 0.5;
                } else {
                    let text_w = text_base.max(remaining);
                    self.widths[ti] = text_w;
                    self.widths[tri] = trans_base;
                }
            }
            (None, Some(tri)) => {
                self.widths[tri] = remaining.max(MIN_TEXT_COLUMN_WIDTH);
            }
            (None, None) => {}
        }
    }

    pub fn clamp_scroll(&mut self, row_count: usize) {
        self.content_x = self.content_x.clamp(0.0, self.max_scroll_x());
        self.content_y = self.content_y.clamp(0.0, self.max_scroll_y(row_count));
    }

    /// Left edge and width of the horizontal scroll bar's handle.
    pub(crate) fn scroll_handle(&self) -> (f32, f32) {
        let track = self.viewport_width();
        let width = (track / self.content_width().max(1.0) * track).clamp(track.min(24.0), track);
        let scrolled = (self.content_x / self.max_scroll_x().max(1.0)).clamp(0.0, 1.0);
        (scrolled * (track - width), width)
    }

    pub(crate) fn move_scroll_handle(&mut self, left: f32) {
        let room = self.viewport_width() - self.scroll_handle().1;
        if room > 0.0 {
            self.set_content_x(left / room * self.max_scroll_x());
        }
    }

    pub(crate) fn on_horizontal_bar(&self, y: f32) -> bool {
        self.h_scroll_shown && y >= self.viewport_height()
    }

    pub fn set_content_x(&mut self, x: f32) {
        self.content_x = x.clamp(0.0, self.max_scroll_x());
    }

    pub fn set_content_y(&mut self, y: f32, row_count: usize) {
        self.content_y = y.clamp(0.0, self.max_scroll_y(row_count));
    }

    pub fn scroll_by(&mut self, dx: f32, dy: f32, row_count: usize) {
        self.set_content_x(self.content_x + dx);
        self.set_content_y(self.content_y + dy, row_count);
    }

    pub fn column_x(&self, vis_col: usize) -> f32 {
        let mut x = self.block_strip - self.content_x;
        for &w in self.widths.iter().take(vis_col) {
            x += w;
        }
        x
    }

    pub fn column_at(&self, x: f32) -> Option<usize> {
        if x < self.block_strip || x > self.viewport_width() {
            return None;
        }
        let mut cur = self.block_strip - self.content_x;
        for (idx, &w) in self.widths.iter().enumerate() {
            if x >= cur && x < cur + w {
                return Some(idx);
            }
            cur += w;
        }
        None
    }

    pub fn divider_at(&self, x: f32, y: f32) -> Option<usize> {
        if y < 0.0
            || y > self.geometry.header_height
            || x < self.block_strip
            || x > self.viewport_width()
        {
            return None;
        }
        let mut edge = self.block_strip - self.content_x;
        for (idx, &w) in self.widths.iter().enumerate() {
            edge += w;
            if (x - edge).abs() <= 4.0 {
                return Some(idx);
            }
        }
        None
    }

    pub fn cell_rect(&self, proxy_row: usize, vis_col: usize) -> Bounds<Pixels> {
        let x = self.column_x(vis_col);
        let w = self.widths.get(vis_col).copied().unwrap_or(0.0);
        let y = self.geometry.header_height + (proxy_row as f32) * self.geometry.row_height
            - self.content_y;
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(self.geometry.row_height)),
        }
    }

    pub fn header_cell_rect(&self, vis_col: usize) -> Bounds<Pixels> {
        let x = self.column_x(vis_col);
        let w = self.widths.get(vis_col).copied().unwrap_or(0.0);
        Bounds {
            origin: point(px(x), px(0.0)),
            size: size(px(w), px(self.geometry.header_height)),
        }
    }

    pub fn ensure_row_visible(&mut self, proxy_row: usize, row_count: usize) {
        let body_h = (self.viewport_height() - self.geometry.header_height).max(0.0);
        if body_h <= 0.0 {
            return;
        }
        let row_top = (proxy_row as f32) * self.geometry.row_height;
        let row_bottom = row_top + self.geometry.row_height;
        if row_top < self.content_y {
            self.set_content_y(row_top, row_count);
        } else if row_bottom > self.content_y + body_h {
            self.set_content_y(row_bottom - body_h, row_count);
        }
    }

    /// Leaves the view alone when the row is in it, else puts the row near the middle.
    pub fn make_row_visible(&mut self, proxy_row: usize, row_count: usize) {
        let rows = (self.viewport_height() / self.geometry.row_height) as usize;
        let top = self.geometry.first_visible_row(self.content_y);
        if top > proxy_row || top + rows < proxy_row + 2 {
            let new_top = (proxy_row + 1).saturating_sub(rows / 2);
            self.set_content_y(new_top as f32 * self.geometry.row_height, row_count);
        }
    }

    pub fn reveal_row(&mut self, proxy_row: usize, row_count: usize, center: bool) {
        if !center {
            self.ensure_row_visible(proxy_row, row_count);
            return;
        }
        let body_h = (self.viewport_height() - self.geometry.header_height).max(0.0);
        if body_h <= 0.0 {
            return;
        }
        let row_top = (proxy_row as f32) * self.geometry.row_height;
        let row_bottom = row_top + self.geometry.row_height;
        if row_top < self.content_y || row_bottom > self.content_y + body_h {
            let centered = (row_top - (body_h - self.geometry.row_height) * 0.5).max(0.0);
            self.set_content_y(centered, row_count);
        }
    }

    pub fn ensure_column_visible(&mut self, vis_col: usize) {
        let Some(&w) = self.widths.get(vis_col) else {
            return;
        };
        let left: f32 = self.widths.iter().take(vis_col).sum();
        let right = left + w;
        let room = self.viewport_width() - self.block_strip;
        if left < self.content_x {
            self.set_content_x(left);
        } else if right > self.content_x + room {
            self.set_content_x((right - room).min(left));
        }
    }

    /// Computes content-fitted width for `vis_col` (double-clicking a divider).
    pub fn autofit_column(
        &mut self,
        vis_col: usize,
        model: &LineTableModel,
        filter: &LineFilterModel,
        char_width_px: f32,
    ) -> Option<f32> {
        let col = *self.columns.get(vis_col)?;
        let mut content_width = model.header_text(col).chars().count() as f32 * char_width_px;
        let sample_limit = filter.row_count().min(512);
        for proxy in 0..sample_limit {
            if let Some(src) = filter.source_row(proxy) {
                let text_width =
                    model.display_text(src, col).chars().count() as f32 * char_width_px;
                let indent = if col == GridColumn::Text {
                    text_indent(model, src)
                } else {
                    0.0
                };
                content_width = content_width.max(text_width + indent);
            }
        }
        let min_w = if matches!(col, GridColumn::Text | GridColumn::Translation) {
            MIN_TEXT_COLUMN_WIDTH
        } else {
            MIN_COLUMN_WIDTH
        };
        let fitted = (content_width + 16.0).clamp(min_w, 640.0);
        self.set_column_width(col, fitted);
        Some(fitted)
    }

    pub fn resize_left_of_divider(&mut self, vis_col: usize, new_width: f32) -> bool {
        let Some(&col) = self.columns.get(vis_col) else {
            return false;
        };
        let base_width = if col == GridColumn::Number {
            new_width - self.number_gutters()
        } else {
            new_width
        };
        self.set_column_width(col, base_width);
        true
    }

    pub fn cell_origin_point(&self, proxy_row: usize, vis_col: usize) -> Point<Pixels> {
        self.cell_rect(proxy_row, vis_col).origin
    }
}
