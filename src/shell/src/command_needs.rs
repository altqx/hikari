use gpui::App;
use hikari_document::SubtitleFormat;

use crate::adapters::WorkspaceEntity;
use crate::commands::{CommandAvailability, CommandRegistry};
use crate::seams_adapters::{MediaSessionHandle, WorkspaceHandle};

/// What a command needs before it can do anything. See [`CommandRegistry::set_needs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Tab,
    OpenDocument,
    Document,
    AssDocument,
    /// Any open document but the protected reference.
    EditableDocument,
    ActiveLine,
    /// An active line outside the protected reference document.
    EditableLine,
    Selection,
    Video,
    Audio,
}

impl Need {
    fn is_met(self, cx: &App) -> bool {
        match self {
            Self::Tab => workspace_has(cx, |ws| ws.current_tab(ws.active_window()).is_some()),
            Self::OpenDocument => workspace_has(cx, |ws| !ws.open_documents().is_empty()),
            Self::Video => media_has(cx, |timeline| timeline.video().is_some()),
            Self::Audio => media_has(cx, |timeline| timeline.audio().is_some()),
            Self::Document
            | Self::AssDocument
            | Self::EditableDocument
            | Self::ActiveLine
            | Self::EditableLine
            | Self::Selection => {
                let shown = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
                    let ws = ws.0.read(cx);
                    let id = ws.active_document().filter(|&id| !ws.is_loading(id))?;
                    ws.session_entity(id)
                });
                let Some(session) = shown else {
                    return false;
                };
                let session = session.read(cx);
                match self {
                    Self::AssDocument => matches!(
                        session.parts().format,
                        SubtitleFormat::Ass | SubtitleFormat::PlainText
                    ),
                    Self::EditableDocument => !session.session().is_protected(),
                    Self::ActiveLine => session.selection().active.is_some(),
                    Self::EditableLine => {
                        session.selection().active.is_some() && !session.session().is_protected()
                    }
                    Self::Selection => !session.selection().selected.is_empty(),
                    _ => true,
                }
            }
        }
    }
}

fn workspace_has(cx: &App, has: impl FnOnce(&WorkspaceEntity) -> bool) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .is_some_and(|ws| has(ws.0.read(cx)))
}

fn media_has(cx: &App, has: impl FnOnce(&hikari_seams::MediaTimeline) -> bool) -> bool {
    cx.try_global::<MediaSessionHandle>()
        .is_some_and(|media| has(media.0.read(cx).timeline()))
}

/// Whether the active document and the open media meet all of `needs`, for commands whose
/// [`CommandRegistry::set_availability`] probe also checks something else.
pub fn needs_met(needs: &[Need], cx: &App) -> bool {
    needs.iter().all(|need| need.is_met(cx))
}

impl CommandRegistry {
    /// Greys the command's rows and refuses to run it until all of `needs` are met. Replaces the
    /// command's [`Self::set_availability`] probe.
    pub fn set_needs(&mut self, id: &str, needs: &'static [Need]) {
        self.set_availability(id, move |cx| {
            if needs_met(needs, cx) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
    }
}
