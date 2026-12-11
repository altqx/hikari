use hikari_document::DocumentId;
use std::collections::BTreeMap;

/// Why a content-mutating command was refused for a document target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetRefusal {
    NoDocument,
    ProtectedReference,
    NotEditingTarget,
}

#[derive(Debug, Clone)]
struct Entry {
    id: DocumentId,
    title: String,
    window: i32,
}

/// Multi-window document tab order, editing target, and protected comparison reference model.
#[derive(Debug, Default)]
pub struct Workspace {
    documents: Vec<Entry>,
    target: Option<DocumentId>,
    active_window: i32,
    inactive_current: BTreeMap<i32, DocumentId>,
    reference: Option<DocumentId>,
    reference_is_tab: bool,
    next_id: u64,
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            documents: Vec::new(),
            target: None,
            active_window: 0,
            inactive_current: BTreeMap::new(),
            reference: None,
            reference_is_tab: false,
            next_id: 1,
        }
    }

    fn next_doc_id(&mut self) -> DocumentId {
        if self.next_id == 0 {
            self.next_id = 1;
        }
        let id = DocumentId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Adds a document to the active window; the window's first document becomes the editing target.
    pub fn add(&mut self, title: impl Into<String>) -> DocumentId {
        let id = self.next_doc_id();
        self.documents.push(Entry {
            id,
            title: title.into(),
            window: self.active_window,
        });
        if self.target.is_none() {
            self.target = Some(id);
        }
        id
    }

    /// Adds a document with an explicit id; when `as_reference` is true it never becomes the editing target.
    pub fn add_with_id(
        &mut self,
        id: DocumentId,
        title: impl Into<String>,
        as_reference: bool,
    ) -> bool {
        if self.find(id).is_some() {
            return false;
        }
        self.documents.push(Entry {
            id,
            title: title.into(),
            window: self.active_window,
        });
        self.next_id = self.next_id.max(id.0.saturating_add(1));
        if as_reference {
            self.reference = Some(id);
            self.reference_is_tab = false;
        } else if self.target.is_none() {
            self.target = Some(id);
        }
        true
    }

    /// Removes `id`, passing that window's current tab to the next tab (or last), never to a hidden reference.
    pub fn remove(&mut self, id: DocumentId) -> bool {
        let Some(doc_idx) = self.documents.iter().position(|e| e.id == id) else {
            return false;
        };
        let window = self.documents[doc_idx].window;
        let before = self.tabs_in(window);
        let position = before.iter().position(|&d| d == id).unwrap_or(before.len());
        self.documents.remove(doc_idx);
        if self.reference == Some(id) {
            self.reference = None;
            self.reference_is_tab = false;
        }
        let taking = |ws: &Self| -> Option<DocumentId> {
            let after = ws.tabs_in(window);
            if after.is_empty() {
                None
            } else {
                Some(after[position.min(after.len() - 1)])
            }
        };
        if self.target == Some(id) {
            self.target = taking(self);
            if self.target.is_some() && self.target == self.reference {
                self.reference = None;
                self.reference_is_tab = false;
            }
        } else if self.inactive_current.get(&window) == Some(&id) {
            if let Some(next) = taking(self) {
                self.inactive_current.insert(window, next);
            } else {
                self.inactive_current.remove(&window);
            }
        }
        true
    }

    /// Replaces `id` in-place with an already-added `replacement`, transferring window, position, and roles.
    pub fn replace(&mut self, id: DocumentId, replacement: DocumentId) -> bool {
        if id == replacement {
            return false;
        }
        let Some(old_pos) = self.documents.iter().position(|e| e.id == id) else {
            return false;
        };
        let Some(rep_pos) = self.documents.iter().position(|e| e.id == replacement) else {
            return false;
        };
        let old_window = self.documents[old_pos].window;
        let mut entry = self.documents.remove(rep_pos);
        entry.window = old_window;
        if let Some(slot) = self.documents.iter_mut().find(|e| e.id == id) {
            *slot = entry;
        }
        if self.target == Some(id) {
            self.target = Some(replacement);
        }
        for current in self.inactive_current.values_mut() {
            if *current == id {
                *current = replacement;
            }
        }
        if self.reference == Some(id) {
            self.reference = Some(replacement);
        }
        true
    }

    pub fn tabs(&self) -> Vec<DocumentId> {
        self.tabs_in(self.active_window)
    }

    pub fn tabs_in(&self, window: i32) -> Vec<DocumentId> {
        self.documents
            .iter()
            .filter(|e| {
                e.window == window && (Some(e.id) != self.reference || self.reference_is_tab)
            })
            .map(|e| e.id)
            .collect()
    }

    pub fn all_tabs(&self) -> Vec<DocumentId> {
        self.documents
            .iter()
            .filter(|e| Some(e.id) != self.reference || self.reference_is_tab)
            .map(|e| e.id)
            .collect()
    }

    pub fn swap_tabs(&mut self, a: usize, b: usize) -> bool {
        let order = self.tabs();
        if a >= order.len() || b >= order.len() {
            return false;
        }
        if a == b {
            return true;
        }
        let first = self
            .documents
            .iter()
            .position(|e| e.id == order[a])
            .unwrap();
        let second = self
            .documents
            .iter()
            .position(|e| e.id == order[b])
            .unwrap();
        self.documents.swap(first, second);
        true
    }

    pub fn move_tab(&mut self, id: DocumentId, window: i32, index: usize) -> bool {
        if self.reference == Some(id) && !self.reference_is_tab {
            return false;
        }
        let Some(pos) = self.documents.iter().position(|e| e.id == id) else {
            return false;
        };
        let from = self.documents[pos].window;
        let before = self.tabs_in(from);
        let tab_pos = before.iter().position(|&d| d == id).unwrap_or(before.len());
        let mut entry = self.documents.remove(pos);

        if from != window {
            let after = self.tabs_in(from);
            let next = if after.is_empty() {
                None
            } else {
                Some(after[tab_pos.min(after.len() - 1)])
            };
            if from == self.active_window && self.target == Some(id) {
                self.target = next;
                if self.target.is_some() && self.target == self.reference {
                    self.reference = None;
                    self.reference_is_tab = false;
                }
            } else if self.inactive_current.get(&from) == Some(&id) {
                if let Some(n) = next {
                    self.inactive_current.insert(from, n);
                } else {
                    self.inactive_current.remove(&from);
                }
            }
        }

        entry.window = window;
        let there = self.tabs_in(window);
        let insert_at = if index < there.len() {
            self.documents
                .iter()
                .position(|e| e.id == there[index])
                .unwrap_or(self.documents.len())
        } else if let Some(&last_id) = there.last() {
            self.documents
                .iter()
                .position(|e| e.id == last_id)
                .map_or(self.documents.len(), |i| i + 1)
        } else {
            self.documents.len()
        };
        self.documents.insert(insert_at, entry);
        self.set_editing_target(id)
    }

    pub fn editing_target(&self) -> Option<DocumentId> {
        self.target
    }

    pub fn current_tab(&self, window: i32) -> Option<DocumentId> {
        if window == self.active_window {
            self.target
        } else {
            self.inactive_current.get(&window).copied()
        }
    }

    pub fn active_window(&self) -> i32 {
        self.active_window
    }

    pub fn activate_window(&mut self, window: i32) -> bool {
        if window == self.active_window {
            return false;
        }
        self.leave_window();
        self.active_window = window;
        self.target = self.inactive_current.remove(&window);
        if self.target.is_some() && self.target == self.reference {
            self.reference = None;
            self.reference_is_tab = false;
        }
        true
    }

    pub fn remove_window(&mut self, window: i32) -> Vec<DocumentId> {
        let removed: Vec<DocumentId> = self
            .documents
            .iter()
            .filter(|e| e.window == window)
            .map(|e| e.id)
            .collect();
        self.documents.retain(|e| e.window != window);
        if let Some(r) = self.reference
            && removed.contains(&r)
        {
            self.reference = None;
            self.reference_is_tab = false;
        }
        self.inactive_current.remove(&window);
        if window == self.active_window {
            self.active_window = 0;
            self.target = self.inactive_current.remove(&0);
        }
        removed
    }

    pub fn reference(&self) -> Option<DocumentId> {
        self.reference
    }

    pub fn reference_is_tab(&self) -> bool {
        self.reference.is_some() && self.reference_is_tab
    }

    pub fn title(&self, id: DocumentId) -> Option<&str> {
        self.find(id).map(|e| e.title.as_str())
    }

    pub fn window(&self, id: DocumentId) -> Option<i32> {
        self.find(id).map(|e| e.window)
    }

    pub fn set_title(&mut self, id: DocumentId, title: impl Into<String>) -> bool {
        let Some(entry) = self.find_mut(id) else {
            return false;
        };
        entry.title = title.into();
        true
    }

    pub fn documents(&self) -> Vec<DocumentId> {
        self.documents.iter().map(|e| e.id).collect()
    }

    pub fn set_editing_target(&mut self, id: DocumentId) -> bool {
        let Some(window) = self.find(id).map(|e| e.window) else {
            return false;
        };
        if self.reference == Some(id) && !self.reference_is_tab {
            return false;
        }
        if self.reference == Some(id) {
            self.reference = None;
            self.reference_is_tab = false;
        }
        if window != self.active_window {
            self.leave_window();
            self.active_window = window;
            self.inactive_current.remove(&window);
        }
        self.target = Some(id);
        true
    }

    pub fn set_reference(&mut self, id: Option<DocumentId>) -> bool {
        if let Some(doc) = id
            && (self.find(doc).is_none() || self.target == Some(doc))
        {
            return false;
        }
        self.reference = id;
        self.reference_is_tab = false;
        true
    }

    pub fn set_tab_reference(&mut self, id: DocumentId) -> bool {
        if self.find(id).is_none() || self.target == Some(id) {
            return false;
        }
        self.reference = Some(id);
        self.reference_is_tab = true;
        true
    }

    pub fn promote_reference(&mut self) -> bool {
        let Some(ref_id) = self.reference.take() else {
            return false;
        };
        self.reference_is_tab = false;
        let active = self.active_window;
        if let Some(entry) = self.find_mut(ref_id) {
            entry.window = active;
        }
        self.target = Some(ref_id);
        true
    }

    pub fn check_content_command(&self, target: DocumentId) -> Result<(), TargetRefusal> {
        if self.find(target).is_none() {
            return Err(TargetRefusal::NoDocument);
        }
        if self.reference == Some(target) {
            return Err(TargetRefusal::ProtectedReference);
        }
        if self.target != Some(target) {
            return Err(TargetRefusal::NotEditingTarget);
        }
        Ok(())
    }

    fn find(&self, id: DocumentId) -> Option<&Entry> {
        self.documents.iter().find(|e| e.id == id)
    }

    fn find_mut(&mut self, id: DocumentId) -> Option<&mut Entry> {
        self.documents.iter_mut().find(|e| e.id == id)
    }

    fn leave_window(&mut self) {
        if let Some(target) = self.target {
            self.inactive_current.insert(self.active_window, target);
        } else {
            self.inactive_current.remove(&self.active_window);
        }
    }
}
