use std::collections::HashMap;

use hikari_document::Selection;
use hikari_subtitle::LineId;

/// Document-order and displayed-order Grid selection state transitions.
pub struct GridSelection {
    document: Vec<LineId>,
    document_index: HashMap<LineId, usize>,
    displayed: Vec<LineId>,
    displayed_index: HashMap<LineId, usize>,
    change_active: bool,
}

impl GridSelection {
    pub fn new(document: Vec<LineId>, displayed: Vec<LineId>) -> Self {
        let document_index = document
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i))
            .collect();
        let displayed_index = displayed
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i))
            .collect();
        Self {
            document,
            document_index,
            displayed,
            displayed_index,
            change_active: true,
        }
    }

    pub fn set_change_active_on_selection(&mut self, on: bool) {
        self.change_active = on;
    }

    fn doc_index(&self, id: LineId) -> Option<usize> {
        self.document_index.get(&id).copied()
    }

    fn disp_index(&self, id: LineId) -> Option<usize> {
        self.displayed_index.get(&id).copied()
    }

    fn interval(&self, a: LineId, b: LineId) -> Vec<LineId> {
        let (Some(mut i), Some(mut j)) = (self.doc_index(a), self.doc_index(b)) else {
            return vec![b];
        };
        if i > j {
            std::mem::swap(&mut i, &mut j);
        }
        self.document[i..=j].to_vec()
    }

    pub fn displayed_from(&self, origin: Option<LineId>, rows: i64) -> Option<LineId> {
        if self.displayed.is_empty() {
            return None;
        }
        let at: i64 = match origin.and_then(|id| self.disp_index(id)) {
            Some(idx) => idx as i64,
            None => match origin.and_then(|id| self.doc_index(id)) {
                Some(doc) => {
                    let mut found = None;
                    for (k, &disp_id) in self.displayed.iter().enumerate() {
                        if self.doc_index(disp_id).is_some_and(|d| d >= doc) {
                            found = Some(if rows > 0 { k as i64 - 1 } else { k as i64 });
                            break;
                        }
                    }
                    found.unwrap_or(self.displayed.len() as i64)
                }
                None => {
                    if rows > 0 {
                        -1
                    } else {
                        0
                    }
                }
            },
        };
        let target = (at + rows).clamp(0, (self.displayed.len() - 1) as i64) as usize;
        Some(self.displayed[target])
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
        s.selected = self.document.iter().copied().collect();
        s
    }
}
