use std::path::Path;

use gpui::{AppContext as _, Context};
use hikari_document::{DocumentId, DocumentSession, LoadError, StagedOpen};
use hikari_settings::WindowId;

use super::{DocumentSessionEntity, WorkspaceChanged, WorkspaceEntity, new_session};

impl WorkspaceEntity {
    /// Whether the tab of `id` is there only for a file that still loads.
    pub fn is_loading(&self, id: DocumentId) -> bool {
        self.loading.contains(&id)
    }

    /// Shows a tab for `path` in `window` before the file has loaded. The tab can't be edited or
    /// saved until [`Self::finish_loading`] or [`Self::stop_loading`].
    pub fn open_loading_in(
        &mut self,
        window: WindowId,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> DocumentId {
        let entity = cx.new(|_| DocumentSessionEntity::new(DocumentSession::loading()));
        let id = self.open_tab(window, entity, None, None, cx);
        self.note_loading(id, path, cx);
        id
    }

    /// Has the unused tab of `id` wait for `path`, as [`Self::open_loading_in`] does with a new one.
    pub fn start_loading(&mut self, id: DocumentId, path: &Path, cx: &mut Context<Self>) {
        let Some(session) = self.session_entity(id) else {
            return;
        };
        session.update(cx, |session, cx| {
            session.replace_session(DocumentSession::loading(), cx);
        });
        self.note_loading(id, path, cx);
    }

    fn note_loading(&mut self, id: DocumentId, path: &Path, cx: &mut Context<Self>) {
        self.loading.insert(id);
        if let Some(name) = path.file_name() {
            self.set_title(id, name.to_string_lossy(), cx);
        }
    }

    /// Puts the loaded file in its waiting tab. Each window keeps the tab it shows.
    pub fn finish_loading(
        &mut self,
        id: DocumentId,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<(), LoadError> {
        let (Some(entity), Some(window)) = (self.session_entity(id), self.window_of(id)) else {
            return Err(LoadError::UnknownDocument);
        };
        if !self.is_loading(id) || entity.read(cx).session().is_dirty() {
            return Err(LoadError::StaleTarget);
        }
        self.loading.remove(&id);
        let imported = staged.is_import();
        let session = self.session_of_opened_file(window, imported, staged.loaded, cx);
        entity.update(cx, |doc, cx| doc.replace_session(session, cx));
        if let Some(meta) = self.meta.get_mut(&id) {
            meta.generation += 1;
            if !imported {
                meta.destination = Some(staged.path.clone());
                meta.known_bytes = Some(staged.file_bytes);
            }
        }
        if imported {
            self.note_import(id, staged.path, cx);
        } else {
            self.titles.remove(&id);
        }
        if self.active_in(window) == Some(id) {
            self.show_in(window, Some(id), cx);
        }
        cx.emit(WorkspaceChanged::Opened(id));
        cx.emit(WorkspaceChanged::TabLabelsChanged);
        cx.notify();
        Ok(())
    }

    /// Leaves an untitled tab where a file didn't load.
    pub fn stop_loading(&mut self, id: DocumentId, cx: &mut Context<Self>) {
        let (Some(entity), Some(window)) = (self.session_entity(id), self.window_of(id)) else {
            return;
        };
        if !self.loading.remove(&id) {
            return;
        }
        let session = new_session(window, cx);
        entity.update(cx, |doc, cx| {
            if doc.session().is_dirty() {
                doc.update_session(cx, |session| session.set_read_only(false));
            } else {
                doc.replace_session(session, cx);
            }
        });
        self.titles.remove(&id);
        cx.emit(WorkspaceChanged::TabLabelsChanged);
        cx.notify();
    }
}
