use gpui::App;
use hikari_document::{DocumentSession, SharedLine, SubtitleDocument};
use hikari_settings::{WindowId, ids};

use crate::SettingsHandle;

/// Whether the picture and the generated Lines follow the typing.
pub fn shows_typing(cx: &App) -> bool {
    let settings = cx.try_global::<SettingsHandle>();
    settings.is_none_or(|settings| {
        let settings = settings.0.read(cx);
        !settings.boolean(ids::VIDEO_DISABLE_LIVE_EDITING, WindowId(0))
    })
}

/// The Document of `session` with the Line being typed as it is now.
pub fn typed_document(session: &DocumentSession, cx: &App) -> SubtitleDocument {
    let mut document = session.document().clone();
    if shows_typing(cx)
        && let Some(draft) = session.draft_record()
    {
        let _ = document.replace_line(SharedLine::from(draft));
    }
    document
}

/// Takes the typed karaoke of a [`typed_document`] into its block.
pub fn take_typed_karaoke(document: &mut SubtitleDocument) {
    if let Some(native) = document.parts().native.clone() {
        native.format().take_edits(document);
    }
}
