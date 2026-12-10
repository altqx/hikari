use crate::tags::{GridTagsMode, compute_cps};
use hikari_ass::load_ass;
use hikari_subtitle::{Document, Line, LineId, Record};
use std::collections::HashMap;
use std::fmt::Write as _;

pub const COLUMN_COUNT: usize = 9;
pub const SCROLLBAR_ROOM: f32 = 10.0;
pub const DIVIDER_GRAB_HALF: f32 = 4.0;
const MIN_COLUMN_WIDTH: f32 = 28.0;
const MIN_TEXT_WIDTH: f32 = 160.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnId {
    Number = 0,
    Layer = 1,
    Start = 2,
    End = 3,
    Style = 4,
    Actor = 5,
    Effect = 6,
    Cps = 7,
    Text = 8,
}

impl ColumnId {
    pub const ALL: [Self; COLUMN_COUNT] = [
        Self::Number,
        Self::Layer,
        Self::Start,
        Self::End,
        Self::Style,
        Self::Actor,
        Self::Effect,
        Self::Cps,
        Self::Text,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Number => "#",
            Self::Layer => "L",
            Self::Start => "Start",
            Self::End => "End",
            Self::Style => "Style",
            Self::Actor => "Actor",
            Self::Effect => "Effect",
            Self::Cps => "CPS",
            Self::Text => "Text",
        }
    }

    pub fn default_width(self) -> Option<f32> {
        match self {
            Self::Number => Some(58.0),
            Self::Layer => Some(36.0),
            Self::Start | Self::End => Some(94.0),
            Self::Style => Some(88.0),
            Self::Actor => Some(84.0),
            Self::Effect => Some(62.0),
            Self::Cps => Some(44.0),
            Self::Text => None,
        }
    }

    pub fn min_width(self) -> f32 {
        match self {
            Self::Text => MIN_TEXT_WIDTH,
            _ => MIN_COLUMN_WIDTH,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavMove {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

#[derive(Debug, Clone, Copy)]
struct RowPlace {
    id: LineId,
    section: usize,
    record: usize,
}

pub struct GridModel {
    document: Document,
    rows: Vec<RowPlace>,
    id_to_row: HashMap<LineId, usize>,
    selected: Vec<bool>,
    selected_count: usize,
    active_id: Option<LineId>,
    anchor_id: Option<LineId>,
    pub current_column: usize,
    pub tags_mode: GridTagsMode,
    pub tag_symbol: String,
    pub row_height: f32,
    pub header_height: f32,
    pub content_y: f32,
    pub content_x: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    user_widths: [Option<f32>; COLUMN_COUNT],
}

impl GridModel {
    pub fn from_ass_bytes(bytes: &[u8]) -> Self {
        let loaded = load_ass(bytes);
        let document = Document::new(loaded.document);
        Self::from_document(document)
    }

    pub fn from_document(document: Document) -> Self {
        let mut rows = Vec::new();
        for (section_idx, section) in document.parts().sections.iter().enumerate() {
            for (record_idx, record) in section.records.iter().enumerate() {
                if let Record::Line(line) = record {
                    rows.push(RowPlace {
                        id: line.id,
                        section: section_idx,
                        record: record_idx,
                    });
                }
            }
        }
        let mut id_to_row = HashMap::with_capacity(rows.len());
        for (idx, place) in rows.iter().enumerate() {
            id_to_row.insert(place.id, idx);
        }
        let row_count = rows.len();
        let mut selected = vec![false; row_count];
        let (active_id, anchor_id, selected_count) = if let Some(first) = rows.first() {
            selected[0] = true;
            (Some(first.id), Some(first.id), 1)
        } else {
            (None, None, 0)
        };
        Self {
            document,
            rows,
            id_to_row,
            selected,
            selected_count,
            active_id,
            anchor_id,
            current_column: ColumnId::Text.index(),
            tags_mode: GridTagsMode::Show,
            tag_symbol: GridTagsMode::DEFAULT_SYMBOL.to_string(),
            row_height: 22.0,
            header_height: 22.0,
            content_y: 0.0,
            content_x: 0.0,
            viewport_width: 1536.0,
            viewport_height: 768.0,
            user_widths: [None; COLUMN_COUNT],
        }
    }

    pub fn empty() -> Self {
        Self::from_ass_bytes(b"")
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn line(&self, row: usize) -> Option<&Line> {
        let place = self.rows.get(row)?;
        match self.document.parts().sections[place.section]
            .records
            .get(place.record)?
        {
            Record::Line(line) => Some(line),
            _ => None,
        }
    }

    pub fn line_id(&self, row: usize) -> Option<LineId> {
        self.rows.get(row).map(|p| p.id)
    }

    pub fn row_of(&self, id: LineId) -> Option<usize> {
        self.id_to_row.get(&id).copied()
    }

    pub fn active_line(&self) -> Option<LineId> {
        self.active_id
    }

    pub fn active_row(&self) -> Option<usize> {
        self.active_id.and_then(|id| self.row_of(id))
    }

    pub fn anchor_line(&self) -> Option<LineId> {
        self.anchor_id
    }

    pub fn selected_count(&self) -> usize {
        self.selected_count
    }

    pub fn is_row_selected(&self, row: usize) -> bool {
        self.selected.get(row).copied().unwrap_or(false)
    }

    pub fn is_line_selected(&self, id: LineId) -> bool {
        self.row_of(id).is_some_and(|row| self.is_row_selected(row))
    }

    pub fn set_row_height(&mut self, row_height: f32) {
        let clamped = row_height.max(16.0);
        self.row_height = clamped;
        self.header_height = clamped;
        self.clamp_scroll();
    }

    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport_width = width.max(1.0);
        self.viewport_height = height.max(1.0);
        self.clamp_scroll();
    }

    pub fn body_height(&self) -> f32 {
        (self.viewport_height - self.header_height).max(0.0)
    }

    pub fn content_height(&self) -> f32 {
        self.header_height + (self.rows.len() as f32) * self.row_height
    }

    pub fn max_scroll_y(&self) -> f32 {
        ((self.rows.len() as f32) * self.row_height - self.body_height()).max(0.0)
    }

    pub fn column_widths(&self) -> [f32; COLUMN_COUNT] {
        let available = (self.viewport_width - SCROLLBAR_ROOM).max(MIN_TEXT_WIDTH);
        let mut widths = [0.0f32; COLUMN_COUNT];
        let mut used = 0.0f32;
        let mut flex_count = 0usize;
        for col in ColumnId::ALL {
            let idx = col.index();
            if let Some(custom) = self.user_widths[idx] {
                widths[idx] = custom.max(col.min_width());
                used += widths[idx];
            } else if let Some(default_w) = col.default_width() {
                widths[idx] = default_w;
                used += default_w;
            } else {
                flex_count += 1;
            }
        }
        if flex_count > 0 {
            let share = ((available - used) / flex_count as f32).max(MIN_TEXT_WIDTH);
            for col in ColumnId::ALL {
                let idx = col.index();
                if self.user_widths[idx].is_none() && col.default_width().is_none() {
                    widths[idx] = share;
                }
            }
        }
        widths
    }

    pub fn content_width(&self) -> f32 {
        self.column_widths().iter().sum()
    }

    pub fn max_scroll_x(&self) -> f32 {
        (self.content_width() - (self.viewport_width - SCROLLBAR_ROOM)).max(0.0)
    }

    pub fn clamp_scroll(&mut self) {
        self.content_y = self.content_y.clamp(0.0, self.max_scroll_y());
        self.content_x = self.content_x.clamp(0.0, self.max_scroll_x());
    }

    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.content_x += dx;
        self.content_y += dy;
        self.clamp_scroll();
    }

    pub fn set_scroll_y(&mut self, y: f32) {
        self.content_y = y;
        self.clamp_scroll();
    }

    pub fn first_visible_row(&self) -> usize {
        if self.rows.is_empty() || self.row_height <= 0.0 {
            return 0;
        }
        ((self.content_y.max(0.0) / self.row_height).floor() as usize).min(self.rows.len() - 1)
    }

    pub fn visible_row_range(&self) -> std::ops::Range<usize> {
        let body = self.body_height();
        if self.rows.is_empty() || body <= 0.0 || self.row_height <= 0.0 {
            return 0..0;
        }
        let first = (self.content_y.max(0.0) / self.row_height).floor() as usize;
        if first >= self.rows.len() {
            return 0..0;
        }
        let last_exclusive = (((self.content_y.max(0.0) + body) / self.row_height).ceil() as usize)
            .min(self.rows.len());
        first..last_exclusive
    }

    pub fn page_rows(&self) -> usize {
        let body = self.body_height();
        if body <= 0.0 || self.row_height <= 0.0 {
            return 1;
        }
        ((body / self.row_height).floor() as usize)
            .saturating_sub(1)
            .max(1)
    }

    pub fn row_at(&self, local_y: f32) -> Option<usize> {
        if local_y < self.header_height || self.rows.is_empty() {
            return None;
        }
        let row = ((local_y - self.header_height + self.content_y.max(0.0)) / self.row_height)
            .floor() as isize;
        if row >= 0 && (row as usize) < self.rows.len() {
            Some(row as usize)
        } else {
            None
        }
    }

    pub fn divider_at(&self, local_x: f32, local_y: f32) -> Option<usize> {
        if local_y < 0.0 || local_y > self.header_height {
            return None;
        }
        let widths = self.column_widths();
        let mut x = -self.content_x;
        for (col, &w) in widths.iter().enumerate() {
            x += w;
            if (local_x - x).abs() <= DIVIDER_GRAB_HALF {
                return Some(col);
            }
        }
        None
    }

    pub fn resize_column(&mut self, col: usize, width: f32) {
        if let Some(id) = ColumnId::ALL.get(col) {
            self.user_widths[col] = Some(width.max(id.min_width()));
            self.clamp_scroll();
        }
    }

    pub fn reset_column_width(&mut self, col: usize) {
        if col < COLUMN_COUNT {
            self.user_widths[col] = None;
            self.clamp_scroll();
        }
    }

    pub fn scroll_to_row(&mut self, row: usize) {
        if row >= self.rows.len() {
            return;
        }
        let top = (row as f32) * self.row_height;
        let bottom = top + self.row_height;
        let body = self.body_height();
        if top < self.content_y {
            self.content_y = top;
        } else if bottom > self.content_y + body {
            self.content_y = bottom - body;
        }
        self.clamp_scroll();
    }

    pub fn scroll_to_column(&mut self, col: usize) {
        if col >= COLUMN_COUNT {
            return;
        }
        let widths = self.column_widths();
        let left: f32 = widths[..col].iter().sum();
        let right = left + widths[col];
        let view = (self.viewport_width - SCROLLBAR_ROOM).max(1.0);
        if left < self.content_x {
            self.content_x = left;
        } else if right > self.content_x + view {
            self.content_x = (right - view).min(left);
        }
        self.clamp_scroll();
    }

    fn clear_selection(&mut self) {
        if self.selected_count > 0 {
            self.selected.fill(false);
            self.selected_count = 0;
        }
    }

    fn set_selected(&mut self, row: usize, value: bool) {
        if let Some(slot) = self.selected.get_mut(row)
            && *slot != value
        {
            *slot = value;
            if value {
                self.selected_count += 1;
            } else {
                self.selected_count -= 1;
            }
        }
    }

    fn select_range(&mut self, a: usize, b: usize, clear: bool) {
        if clear {
            self.clear_selection();
        }
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let hi = hi.min(self.rows.len().saturating_sub(1));
        for row in lo..=hi {
            self.set_selected(row, true);
        }
    }

    pub fn click_row(&mut self, row: usize, shift: bool, ctrl: bool) {
        let Some(id) = self.line_id(row) else { return };
        if shift {
            let anchor = self.anchor_id.and_then(|a| self.row_of(a)).unwrap_or(row);
            if self.anchor_id.is_none() {
                self.anchor_id = Some(id);
            }
            self.select_range(anchor, row, !ctrl);
            self.active_id = Some(id);
        } else if ctrl {
            let next = !self.is_row_selected(row);
            self.set_selected(row, next);
            self.active_id = Some(id);
            self.anchor_id = Some(id);
        } else {
            self.clear_selection();
            self.set_selected(row, true);
            self.active_id = Some(id);
            self.anchor_id = Some(id);
        }
        self.scroll_to_row(row);
    }

    pub fn drag_to_row(&mut self, row: usize) {
        let Some(id) = self.line_id(row) else { return };
        let anchor = self.anchor_id.and_then(|a| self.row_of(a)).unwrap_or(row);
        self.select_range(anchor, row, true);
        self.active_id = Some(id);
        self.scroll_to_row(row);
    }

    pub fn select_all(&mut self) {
        self.selected.fill(true);
        self.selected_count = self.rows.len();
    }

    pub fn navigate(&mut self, mv: NavMove, shift: bool) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let cur = self.active_row().unwrap_or(0);
        let page = self.page_rows();
        let target = match mv {
            NavMove::Up => cur.saturating_sub(1),
            NavMove::Down => (cur + 1).min(last),
            NavMove::PageUp => cur.saturating_sub(page),
            NavMove::PageDown => (cur + page).min(last),
            NavMove::Home => 0,
            NavMove::End => last,
        };
        let target_id = self.rows[target].id;
        if shift {
            let anchor = self.anchor_id.and_then(|a| self.row_of(a)).unwrap_or(cur);
            if self.anchor_id.is_none() {
                self.anchor_id = Some(self.rows[anchor].id);
            }
            self.select_range(anchor, target, true);
            self.active_id = Some(target_id);
        } else {
            self.clear_selection();
            self.set_selected(target, true);
            self.active_id = Some(target_id);
            self.anchor_id = Some(target_id);
        }
        self.scroll_to_row(target);
    }

    pub fn move_column(&mut self, delta: isize) {
        let next = (self.current_column as isize + delta).clamp(0, (COLUMN_COUNT - 1) as isize);
        self.current_column = next as usize;
        self.scroll_to_column(self.current_column);
    }

    pub fn cell_plain_text(&self, row: usize, col: ColumnId, buf: &mut String) {
        buf.clear();
        let Some(line) = self.line(row) else { return };
        match col {
            ColumnId::Number => {
                let _ = write!(buf, "{}", row + 1);
            }
            ColumnId::Layer => {
                let _ = write!(buf, "{}", line.layer.value);
            }
            ColumnId::Start => format_microseconds(line.start.value.microseconds(), buf),
            ColumnId::End => format_microseconds(line.end.value.microseconds(), buf),
            ColumnId::Style => buf.push_str(&String::from_utf8_lossy(&line.style)),
            ColumnId::Actor => buf.push_str(&String::from_utf8_lossy(&line.actor)),
            ColumnId::Effect => buf.push_str(&String::from_utf8_lossy(&line.effect)),
            ColumnId::Cps => {
                if !line.comment
                    && let Some(cps) = compute_cps(
                        &line.text,
                        line.start.value.microseconds(),
                        line.end.value.microseconds(),
                    )
                {
                    let _ = write!(buf, "{cps}");
                }
            }
            ColumnId::Text => buf.push_str(&String::from_utf8_lossy(&line.text)),
        }
    }
}

fn format_microseconds(us: i64, out: &mut String) {
    let ms = (us / 1_000).max(0);
    let h = ms / 3_600_000;
    let m = (ms / 60_000) % 60;
    let s = (ms / 1_000) % 60;
    let cs = (ms / 10) % 100;
    let _ = write!(out, "{h}:{m:02}:{s:02}.{cs:02}");
}
