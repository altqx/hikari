use gpui::App;
use hikari_document::{DocumentSession, SessionSerial};
use hikari_editor_core::{EditorTextRole, LineEditorState};
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsHandle;
use hikari_subtitle::LineId;

use crate::host::{editable_session_entity, session_entity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShownText {
    document: SessionSerial,
    line: LineId,
    pub(crate) role: EditorTextRole,
}

pub(crate) struct ActiveLine {
    shell: WindowId,
    state: LineEditorState,
}

impl ActiveLine {
    pub(crate) fn new(shell: WindowId) -> Self {
        Self {
            shell,
            state: LineEditorState::new(),
        }
    }

    pub(crate) fn refresh(&mut self, cx: &App) -> &LineEditorState {
        let Some(entity) = session_entity(self.shell, cx) else {
            self.state.close_document();
            return &self.state;
        };
        let session = entity.read(cx).session();
        self.state
            .set_editable(editable_session_entity(self.shell, cx).is_some());
        self.state.reload_from_session(session);
        if let Some(settings) = cx.try_global::<SettingsHandle>() {
            let settings = settings.0.read(cx);
            let on = |id| settings.boolean(id, self.shell);
            self.state
                .set_show_tags(!on(ids::EDITOR_HIDE_TAGS), session);
            let move_tags = on(ids::TRANSLATION_AUTO_MOVE_TAGS_FROM_ORIGINAL);
            self.state.set_move_tags_in(session, move_tags, 0);
        }
        &self.state
    }

    pub(crate) fn text(&mut self, cx: &App) -> Option<(ShownText, String)> {
        let entity = session_entity(self.shell, cx)?;
        let session = entity.read(cx).session();
        let (document, line) = (session.serial(), session.selection().active?);
        let state = self.refresh(cx);
        let (role, text) = if state.translation_mode() {
            (EditorTextRole::Translation, state.translation_text())
        } else {
            (EditorTextRole::Original, state.text())
        };
        let shown = ShownText {
            document,
            line,
            role,
        };
        Some((shown, text.to_owned()))
    }

    pub(crate) fn has_draft(&self, cx: &App) -> bool {
        session_entity(self.shell, cx)
            .is_some_and(|entity| entity.read(cx).session().draft_line().is_some())
    }

    pub(crate) fn update<R>(
        &mut self,
        cx: &mut App,
        change: impl FnOnce(&mut LineEditorState, &mut DocumentSession) -> R,
    ) -> Option<R> {
        self.refresh(cx);
        let entity = session_entity(self.shell, cx)?;
        let state = &mut self.state;
        Some(entity.update(cx, |document, cx| {
            document.update_session(cx, |session| change(state, session))
        }))
    }

    pub(crate) fn write(&mut self, role: EditorTextRole, text: &str, cx: &mut App) -> bool {
        self.update(cx, |state, session| match role {
            EditorTextRole::Original => state.text_edited(session, text, 0),
            EditorTextRole::Translation => state.translation_edited(session, text, 0),
        })
        .unwrap_or(false)
    }
}
