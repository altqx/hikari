use gpui::{Context, Entity};
use hikari_document::DocumentId;
use hikari_settings::WindowId;

use super::{
    ActiveDocumentChanged, DocumentSessionEntity, WindowDocumentChanged, WorkspaceChanged,
    WorkspaceEntity,
};
use crate::shell_windows::publish_active_window;

/// qt-final's `Workspace` window rules: a document is in exactly one shell window, each window has
/// its own current document, and [`WorkspaceEntity::active_document`] is the active window's.
impl WorkspaceEntity {
    pub fn active_window(&self) -> WindowId {
        self.active_window
    }

    pub fn active_in(&self, window: WindowId) -> Option<DocumentId> {
        if window == self.active_window {
            self.active
        } else {
            self.other_active.get(&window).copied()
        }
    }

    pub fn active_session_in(&self, window: WindowId) -> Option<Entity<DocumentSessionEntity>> {
        self.session_entity(self.active_in(window)?)
    }

    pub fn window_of(&self, document: DocumentId) -> Option<WindowId> {
        self.document_windows.get(&document).copied()
    }

    /// The tabs of `window`, in tab order.
    pub fn documents_in(&self, window: WindowId) -> impl Iterator<Item = DocumentId> + '_ {
        self.open_order
            .iter()
            .copied()
            .filter(move |&id| self.window_of(id) == Some(window))
    }

    /// Makes `window` the one existing single-window calls act on; false when it already was.
    pub fn activate_window(&mut self, window: WindowId, cx: &mut Context<Self>) -> bool {
        if window == self.active_window {
            return false;
        }
        let previous = self.active.take();
        if let Some(id) = previous {
            self.other_active.insert(self.active_window, id);
        }
        self.active_window = window;
        publish_active_window(window, cx);
        self.active = self.other_active.remove(&window);
        self.end_active_reference(cx);
        if previous != self.active {
            self.emit_active(previous, cx);
        }
        cx.notify();
        true
    }

    /// Shows `id` in `window` without activating the window; refused for another window's document.
    pub fn set_active_in(
        &mut self,
        window: WindowId,
        id: DocumentId,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.window_of(id) != Some(window) || self.active_in(window) == Some(id) {
            return false;
        }
        if window == self.active_window {
            return self.set_active(id, cx);
        }
        if self.reference == Some(id) && !self.reference_is_tab() {
            return false;
        }
        self.show_in(window, Some(id), cx);
        cx.notify();
        true
    }

    /// Moves the tab `id` to the end of `window`'s tabs and activates it there.
    pub fn move_document(
        &mut self,
        id: DocumentId,
        window: WindowId,
        cx: &mut Context<Self>,
    ) -> bool {
        let index = if self.window_of(id) == Some(window) {
            self.tab_index(id)
        } else {
            usize::MAX
        };
        self.move_tab(id, window, index, cx)
    }

    /// Moves the tab `id` to place `index` among `window`'s tabs, or last, and activates it there.
    pub fn move_tab(
        &mut self,
        id: DocumentId,
        window: WindowId,
        index: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(from) = self.window_of(id).filter(|_| self.open_order.contains(&id)) else {
            return false;
        };
        let was_shown = self.active_in(from) == Some(id);
        let at = self.tab_index(id);
        self.open_order.retain(|&open| open != id);
        let place = self
            .documents_in(window)
            .nth(index)
            .and_then(|next| self.open_order.iter().position(|&open| open == next))
            .unwrap_or(self.open_order.len());
        self.open_order.insert(place, id);
        self.document_windows.insert(id, window);
        if from != window && was_shown {
            let next = self.tab_taking_place(from, at);
            self.show_in(from, next, cx);
        }
        self.set_active(id, cx);
        cx.notify();
        true
    }

    /// Puts two tabs of one window in each other's place.
    pub fn swap_tabs(&mut self, a: DocumentId, b: DocumentId, cx: &mut Context<Self>) -> bool {
        let place = |id| self.open_order.iter().position(|&open| open == id);
        let (Some(first), Some(second)) = (place(a), place(b)) else {
            return false;
        };
        if self.window_of(a) != self.window_of(b) {
            return false;
        }
        self.open_order.swap(first, second);
        cx.notify();
        true
    }

    /// Closes `old` and gives the tab `new` of the same window its place.
    pub fn replace_tab(
        &mut self,
        old: DocumentId,
        new: DocumentId,
        cx: &mut Context<Self>,
    ) -> bool {
        if old == new || self.window_of(old) != self.window_of(new) {
            return false;
        }
        let Some(at) = self.open_order.iter().position(|&id| id == old) else {
            return false;
        };
        self.open_order.retain(|&id| id != new);
        self.open_order.insert(at, new);
        self.close(old, cx)
    }

    /// Closes `window`'s documents and activates `heir` if `window` was active, unless some have
    /// unsaved edits: then nothing closes and those come back as the error.
    pub fn remove_window(
        &mut self,
        window: WindowId,
        heir: WindowId,
        cx: &mut Context<Self>,
    ) -> Result<Vec<DocumentId>, Vec<DocumentId>> {
        let unsaved: Vec<DocumentId> = self
            .all_documents_in(window)
            .into_iter()
            .filter(|&id| self.session(id, cx).is_some_and(|s| s.is_dirty()))
            .collect();
        if unsaved.is_empty() {
            Ok(self.discard_window(window, heir, cx))
        } else {
            Err(unsaved)
        }
    }

    /// [`remove_window`](Self::remove_window), dropping unsaved edits.
    pub fn discard_window(
        &mut self,
        window: WindowId,
        heir: WindowId,
        cx: &mut Context<Self>,
    ) -> Vec<DocumentId> {
        let removed = self.all_documents_in(window);
        let had_shown = self.active_in(window).is_some();
        for id in &removed {
            self.sessions.remove(id);
            self.meta.remove(id);
            self.titles.remove(id);
            self.document_windows.remove(id);
        }
        self.open_order.retain(|id| !removed.contains(id));
        if self.reference.is_some_and(|id| removed.contains(&id)) {
            self.assign_reference(None, cx);
            cx.emit(WorkspaceChanged::Reference(None));
        }
        if window == self.active_window {
            self.activate_window(heir, cx);
        }
        if had_shown {
            self.show_in(window, None, cx);
        }
        for &id in &removed {
            cx.emit(WorkspaceChanged::Closed(id));
        }
        cx.notify();
        removed
    }

    fn all_documents_in(&self, window: WindowId) -> Vec<DocumentId> {
        self.documents()
            .into_iter()
            .filter(|&id| self.window_of(id) == Some(window))
            .collect()
    }

    pub(super) fn tab_index(&self, id: DocumentId) -> usize {
        self.window_of(id)
            .and_then(|window| self.documents_in(window).position(|open| open == id))
            .unwrap_or(0)
    }

    /// The tab that takes the place of a removed one: the next, else the last.
    pub(super) fn tab_taking_place(&self, window: WindowId, at: usize) -> Option<DocumentId> {
        self.documents_in(window)
            .nth(at)
            .or_else(|| self.documents_in(window).last())
    }

    pub(super) fn show_in(
        &mut self,
        window: WindowId,
        current: Option<DocumentId>,
        cx: &mut Context<Self>,
    ) {
        let previous = self.active_in(window);
        if window == self.active_window {
            self.active = current;
            self.end_active_reference(cx);
            self.emit_active(previous, cx);
        } else if let Some(id) = current {
            self.other_active.insert(window, id);
        } else {
            self.other_active.remove(&window);
        }
        cx.emit(WindowDocumentChanged {
            window,
            previous,
            current,
            session: self.active_session_in(window),
        });
    }

    fn emit_active(&self, previous: Option<DocumentId>, cx: &mut Context<Self>) {
        cx.emit(WorkspaceChanged::Activated(self.active));
        cx.emit(ActiveDocumentChanged {
            previous,
            current: self.active,
            session: self.active_session_entity(),
        });
    }

    fn end_active_reference(&mut self, cx: &mut Context<Self>) {
        if self.reference.is_some() && self.reference == self.active {
            self.end_reference(cx);
            cx.emit(WorkspaceChanged::Reference(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::{ReloadTarget, StagedOpen, text_import_file};

    use super::*;

    const FIRST: WindowId = WindowId(0);
    const SECOND: WindowId = WindowId(1);

    #[gpui::test]
    fn each_window_keeps_its_own_document_and_tabs(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        workspace.update(cx, |w, cx| {
            let a = w.create_new(cx);
            let b = w.create_new(cx);
            let c = w.create_new_in(SECOND, cx);
            let d = w.create_new_in(SECOND, cx);
            assert_eq!(
                (w.active_in(FIRST), w.active_in(SECOND)),
                (Some(b), Some(d))
            );
            assert_eq!(w.active_document(), Some(b));

            assert!(!w.set_active_in(FIRST, c, cx));
            assert!(w.set_active_in(SECOND, c, cx));
            assert_eq!((w.active_window(), w.active_document()), (FIRST, Some(b)));

            assert!(w.activate_window(SECOND, cx));
            assert_eq!(w.active_document(), Some(c));
            assert!(w.close(c, cx));
            assert_eq!(
                (w.active_in(FIRST), w.active_in(SECOND)),
                (Some(b), Some(d))
            );

            assert!(w.set_active(a, cx));
            assert_eq!((w.active_window(), w.active_in(SECOND)), (FIRST, Some(d)));
            assert!(w.move_document(a, SECOND, cx));
            assert_eq!(w.documents_in(SECOND).collect::<Vec<_>>(), vec![d, a]);
            assert_eq!(
                (w.active_in(FIRST), w.active_in(SECOND)),
                (Some(b), Some(a))
            );
            assert_eq!(w.active_window(), SECOND);

            assert!(!w.replace_tab(b, a, cx));
            let e = w.create_new_in(SECOND, cx);
            assert!(w.replace_tab(d, e, cx));
            assert_eq!(w.documents_in(SECOND).collect::<Vec<_>>(), vec![e, a]);
            assert_eq!(w.active_in(SECOND), Some(e));
        });
    }

    #[gpui::test]
    fn tabs_change_places_only_within_their_window(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        workspace.update(cx, |w, cx| {
            let a = w.create_new(cx);
            let other = w.create_new_in(SECOND, cx);
            let b = w.create_new(cx);
            let c = w.create_new(cx);
            let first = |w: &WorkspaceEntity| w.documents_in(FIRST).collect::<Vec<_>>();

            assert!(w.move_tab(a, FIRST, 1, cx));
            assert_eq!((first(w), w.active_document()), (vec![b, a, c], Some(a)));
            assert!(w.move_tab(c, FIRST, 0, cx));
            assert_eq!((first(w), w.active_document()), (vec![c, b, a], Some(c)));
            assert!(w.swap_tabs(c, a, cx));
            assert_eq!((first(w), w.active_document()), (vec![a, b, c], Some(c)));
            assert!(!w.swap_tabs(a, other, cx));

            assert!(w.move_tab(other, FIRST, 1, cx));
            assert_eq!(first(w), vec![a, other, b, c]);
            assert_eq!(w.active_in(SECOND), None);
        });
    }

    #[gpui::test]
    fn removing_a_window_never_drops_unsaved_edits_by_itself(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        workspace.update(cx, |w, cx| {
            let kept = w.create_new(cx);
            let clean = w.create_new_in(SECOND, cx);
            let document = w.session(clean, cx).expect("open").document().clone();
            let unsaved = w.create_unsaved_in(SECOND, document, cx);
            w.activate_window(SECOND, cx);

            assert_eq!(w.remove_window(SECOND, FIRST, cx), Err(vec![unsaved]));
            assert_eq!(w.documents(), vec![kept, clean, unsaved]);

            assert_eq!(w.discard_window(SECOND, FIRST, cx), vec![clean, unsaved]);
            assert_eq!(w.documents(), vec![kept]);
            assert_eq!(
                (w.active_window(), w.active_document()),
                (FIRST, Some(kept))
            );
            assert_eq!(w.active_in(SECOND), None);
        });
    }

    #[gpui::test]
    fn a_reference_outside_the_tabs_is_never_shown_and_closes_with_its_window(
        cx: &mut TestAppContext,
    ) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        workspace.update(cx, |w, cx| {
            let kept = w.create_new(cx);
            let reference = w.create_new_in(SECOND, cx);
            let tab = w.create_new_in(SECOND, cx);
            w.open_order.retain(|&id| id != reference);
            w.reference = Some(reference);

            assert!(!w.set_active_in(SECOND, reference, cx));
            assert!(!w.move_document(reference, FIRST, cx));
            assert!(w.activate_window(SECOND, cx));
            assert!(!w.set_active(reference, cx));

            let session = w.session(reference, cx).expect("open");
            assert_ne!(session.document().lines().count(), 0);
            let reload = StagedOpen {
                path: "reference.ass".into(),
                loaded: text_import_file(&[]),
                file_bytes: Vec::new(),
                replaces: Some(ReloadTarget {
                    document: reference,
                    expected_generation: w.generation(reference),
                    expected_revision: session.revision(),
                }),
            };
            assert_eq!(w.activate_staged(reload, cx), Ok(reference));
            let session = w.session(reference, cx).expect("open");
            assert_eq!(session.document().lines().count(), 0);
            assert_eq!(
                (w.active_document(), w.reference()),
                (Some(tab), Some(reference))
            );
            assert_eq!(w.documents_in(SECOND).collect::<Vec<_>>(), vec![tab]);

            assert!(w.close(tab, cx));
            assert_eq!(
                (w.active_in(SECOND), w.reference()),
                (None, Some(reference))
            );

            assert_eq!(w.remove_window(SECOND, FIRST, cx), Ok(vec![reference]));
            assert_eq!((w.reference(), w.documents()), (None, vec![kept]));
            assert_eq!(
                (w.active_window(), w.active_document()),
                (FIRST, Some(kept))
            );
        });
    }
}
