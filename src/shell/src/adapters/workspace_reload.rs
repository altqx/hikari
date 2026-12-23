use gpui::Context;
use hikari_document::{DocumentId, LoadError, StagedOpen};

use super::WorkspaceEntity;

impl WorkspaceEntity {
    /// Puts a reloaded file into its tab. The tab keeps its selected lines, and each window keeps
    /// the tab it shows.
    pub fn reload_in_place(
        &mut self,
        staged: StagedOpen,
        cx: &mut Context<Self>,
    ) -> Result<DocumentId, LoadError> {
        let target = staged.replaces.ok_or(LoadError::UnknownDocument)?;
        let session = self
            .session_entity(target.document)
            .ok_or(LoadError::UnknownDocument)?;
        let before = session.read(cx).document().clone();
        let selection = session.read(cx).selection().clone();
        self.replace_loaded(target, staged, cx)?;
        session.update(cx, |session, cx| {
            let kept = selection.kept_after_reload(&before, session.document());
            if kept.active.is_some() {
                session.set_selection(kept, cx);
            }
        });
        if let Some(window) = self.window_of(target.document)
            && self.active_in(window) == Some(target.document)
        {
            self.show_in(window, Some(target.document), cx);
        }
        Ok(target.document)
    }
}
