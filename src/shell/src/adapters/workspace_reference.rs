use gpui::{AppContext as _, Context};
use hikari_document::{DocumentId, LoadError, StagedOpen};

use super::{
    DocumentMeta, DocumentSessionEntity, WorkspaceChanged, WorkspaceEntity, opened_session,
};

/// The protected, read-only reference document, per qt-final's `Workspace` reference rules: one
/// opened with Open reference sits outside the tabs; a tab made the reference stays a tab; a
/// reference that ends becomes an ordinary tab again.
impl WorkspaceEntity {
    pub fn reference(&self) -> Option<DocumentId> {
        self.reference
    }

    pub fn reference_is_tab(&self) -> bool {
        self.reference
            .is_some_and(|id| self.open_order.contains(&id))
    }

    /// Every open document, the reference included, in tab order with a tab-less reference last.
    pub fn documents(&self) -> Vec<DocumentId> {
        let mut out = self.open_order.clone();
        if let Some(id) = self.reference.filter(|id| !out.contains(id)) {
            out.push(id);
        }
        out
    }

    /// Adds a loaded file as the reference without making it a tab or the active document.
    pub fn activate_staged_as_reference(
        &mut self,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<DocumentId, LoadError> {
        let id = self.take_document_id();
        let (destination, imported_from) = if staged.is_import() {
            (None, Some(staged.path))
        } else {
            (Some(staged.path), None)
        };
        let entity = cx.new(|_| DocumentSessionEntity::new(opened_session(staged.loaded)));
        self.sessions.insert(id, entity);
        self.meta.insert(
            id,
            DocumentMeta {
                destination,
                imported_from,
                suggested_path: None,
                track_of: None,
                known_bytes: Some(staged.file_bytes),
                generation: 1,
                last_save: None,
            },
        );
        self.document_windows.insert(id, self.active_window);
        self.end_reference(cx);
        self.assign_reference(Some(id), cx);
        cx.emit(WorkspaceChanged::Reference(self.reference));
        cx.notify();
        Ok(id)
    }

    /// Ends the reference; its document stays open as a tab.
    pub fn close_reference(&mut self, cx: &mut Context<Self>) -> bool {
        if self.reference.is_none() {
            return false;
        }
        self.end_reference(cx);
        cx.emit(WorkspaceChanged::Reference(None));
        cx.notify();
        true
    }

    /// Makes the tab `id` the reference; refused for the active document.
    pub fn set_tab_reference(&mut self, id: DocumentId, cx: &mut Context<Self>) -> bool {
        if self.active == Some(id) || !self.open_order.contains(&id) {
            return false;
        }
        self.end_reference(cx);
        self.assign_reference(Some(id), cx);
        cx.emit(WorkspaceChanged::Reference(self.reference));
        cx.notify();
        true
    }

    pub(super) fn assign_reference(&mut self, id: Option<DocumentId>, cx: &mut Context<Self>) {
        let previous = std::mem::replace(&mut self.reference, id);
        for (document, protected) in [(previous, false), (id, true)] {
            if let Some(session) = document.and_then(|id| self.sessions.get(&id)) {
                session.update(cx, |session, cx| {
                    session.update_session(cx, |session| session.set_protected(protected));
                });
            }
        }
    }

    pub(super) fn end_reference(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.reference else {
            return;
        };
        self.assign_reference(None, cx);
        if self.open_order.contains(&id) || !self.sessions.contains_key(&id) {
            return;
        }
        let at = self
            .tab_order
            .iter()
            .position(|tab| tab.document().is_some_and(|other| other > id))
            .unwrap_or(self.tab_order.len());
        self.edit_tabs(|tabs| tabs.insert(at, id.into()));
    }

    pub(super) fn reference_lets_activate(
        &mut self,
        id: DocumentId,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.reference != Some(id) {
            return true;
        }
        if !self.open_order.contains(&id) {
            return false;
        }
        self.assign_reference(None, cx);
        cx.emit(WorkspaceChanged::Reference(None));
        true
    }

    pub(super) fn reference_after_close(&mut self, closed: DocumentId, cx: &mut Context<Self>) {
        if self.reference == Some(closed)
            || (self.reference.is_some() && self.reference == self.active)
        {
            self.assign_reference(None, cx);
            cx.emit(WorkspaceChanged::Reference(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};

    use super::WorkspaceEntity;

    #[gpui::test]
    fn ending_a_reference_keeps_its_document_as_a_tab_like_qt_final(cx: &mut TestAppContext) {
        let ws = cx.new(|_| WorkspaceEntity::new());
        ws.update(cx, |w, cx| {
            let a = w.create_new(cx);
            let reference = w.create_new(cx);
            let c = w.create_new(cx);
            w.set_active(a, cx);
            w.edit_tabs(|tabs| tabs.retain(|&tab| tab != reference.into()));
            w.reference = Some(reference);
            assert_eq!(w.open_order, vec![a, c]);
            assert!(!w.set_active(reference, cx));
            assert_eq!(w.documents(), vec![a, c, reference]);

            assert!(!w.set_tab_reference(a, cx));
            assert!(w.set_tab_reference(c, cx));
            assert_eq!(w.open_order, vec![a, reference, c]);
            assert!(w.reference_is_tab());

            assert!(w.set_active(c, cx));
            assert_eq!(w.reference(), None);

            assert!(w.set_tab_reference(reference, cx));
            assert!(w.close(c, cx));
            assert_eq!(w.active, Some(reference));
            assert_eq!(w.reference(), None);
            assert_eq!(w.open_order, vec![a, reference]);
        });
    }
}
