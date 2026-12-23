use hikari_document::Selection;
use hikari_subtitle::LineId;

use crate::model::{LineFilterModel, LineTableModel};

/// Document-order and displayed-order Grid selection state transitions.
pub struct GridSelection<'a> {
    document: &'a LineTableModel,
    displayed: &'a LineFilterModel,
    change_active: bool,
}

impl<'a> GridSelection<'a> {
    pub fn new(document: &'a LineTableModel, displayed: &'a LineFilterModel) -> Self {
        Self {
            document,
            displayed,
            change_active: true,
        }
    }

    pub fn set_change_active_on_selection(&mut self, on: bool) {
        self.change_active = on;
    }

    fn interval(&self, a: LineId, b: LineId) -> Vec<LineId> {
        let (Some(i), Some(j)) = (self.document.row_of(a), self.document.row_of(b)) else {
            return vec![b];
        };
        (i.min(j)..=i.max(j))
            .filter_map(|row| self.document.line_at(row))
            .collect()
    }

    pub fn displayed_from(&self, origin: Option<LineId>, rows: i64) -> Option<LineId> {
        let last = self.displayed.shown_line_count().checked_sub(1)?;
        let at = match origin.and_then(|id| self.document.row_of(id)) {
            Some(row) => match self.displayed.shown_line_of(row) {
                Some(shown) => shown as i64,
                None => match self.displayed.first_shown_line_from(row) {
                    Some(shown) if rows > 0 => shown as i64 - 1,
                    Some(shown) => shown as i64,
                    None => last as i64 + 1,
                },
            },
            None if rows > 0 => -1,
            None => 0,
        };
        let target = (at + rows).clamp(0, last as i64) as usize;
        self.document.line_at(self.displayed.shown_line(target)?)
    }

    pub fn plain(&self, current: &Selection, destination: LineId) -> Selection {
        let mut s = current.clone();
        s.active = Some(destination);
        s.selected.clear();
        s.selected.insert(destination);
        s.anchor = Some(destination);
        s.extent = None;
        s
    }

    pub fn shift_key(&self, current: &Selection, rows: i64) -> Selection {
        let Some(active) = current.active else {
            return current.clone();
        };
        let mut s = current.clone();
        if s.extent.is_none() {
            s.extent = Some(active);
            s.anchor = Some(active);
        }
        let mut range_from = active;
        let mut range_to = s.extent.unwrap_or(active);
        if self.change_active {
            let Some(dest) = self.displayed_from(s.active, rows) else {
                return current.clone();
            };
            range_from = dest;
            s.active = Some(dest);
        } else {
            let Some(dest) = self.displayed_from(s.extent, rows) else {
                return current.clone();
            };
            s.extent = Some(dest);
            s.anchor = Some(dest);
            range_to = dest;
        }
        s.selected = self.interval(range_from, range_to).into_iter().collect();
        s
    }

    pub fn ctrl_click(&self, current: &Selection, line: LineId) -> Selection {
        let mut s = current.clone();
        s.anchor = Some(line);
        let sole_active = current.active == Some(line)
            && current.selected.len() == 1
            && current.selected.contains(&line);
        if !sole_active {
            if !s.selected.remove(&line) {
                s.selected.insert(line);
            }
            if s.selected.is_empty()
                && let Some(active) = s.active
            {
                s.selected.insert(active);
            }
        }
        if self.change_active {
            s.active = Some(line);
        }
        s
    }

    pub fn shift_click(&self, current: &Selection, destination: LineId, add: bool) -> Selection {
        let mut s = current.clone();
        let from = s.anchor.or(s.active).unwrap_or(destination);
        let range = self.interval(from, destination);
        if !add {
            s.selected.clear();
        }
        s.selected.extend(range);
        s.anchor = Some(from);
        s.extent = Some(from);
        if self.change_active {
            s.active = Some(destination);
        }
        s
    }

    pub fn select_all(&self, current: &Selection) -> Selection {
        let mut s = current.clone();
        s.selected = (0..self.document.row_count())
            .filter_map(|row| self.document.line_at(row))
            .collect();
        s
    }
}
