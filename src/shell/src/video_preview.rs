use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{App, Entity, Global};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_settings::WindowId;

use crate::adapters::DocumentSessionEntity;
use crate::seams_adapters::WorkspaceHandle;
use crate::shell_windows::media_session_in;

/// Who shows a change on the video before it is written to the document. Of several, the video shows
/// the first one here, with the visual tool's change on top of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreviewSource {
    VisualTool,
    VideoAnalysis,
    Layers,
    NodeEffects(WindowId),
    TemplateEditor(WindowId),
    Interpolate,
}

/// Makes the changed document from the one the video would show without the change.
pub type VideoChange = Rc<dyn Fn(&SubtitleDocument, &App) -> SubtitleDocument>;

#[derive(Default)]
struct VideoPreviews(BTreeMap<PreviewSource, (DocumentId, VideoChange)>);

impl Global for VideoPreviews {}

impl VideoPreviews {
    fn shown(&self, document: DocumentId) -> impl Iterator<Item = &VideoChange> {
        let of = |tool: bool| {
            self.0
                .iter()
                .find(move |(source, (owner, _))| {
                    *owner == document && (**source == PreviewSource::VisualTool) == tool
                })
                .map(|(_, (_, change))| change)
        };
        of(false).into_iter().chain(of(true))
    }
}

/// Shows `change` on the video while the video belongs to `session`'s document.
pub fn show_on_video(
    source: PreviewSource,
    session: &Entity<DocumentSessionEntity>,
    change: VideoChange,
    cx: &mut App,
) {
    let document = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).document_of(session));
    set_change(source, document.map(|document| (document, change)), cx);
}

pub fn hide_from_video(source: PreviewSource, cx: &mut App) {
    set_change(source, None, cx);
}

fn set_change(source: PreviewSource, change: Option<(DocumentId, VideoChange)>, cx: &mut App) {
    let shown_for = change.as_ref().map(|(document, _)| *document);
    let previews = &mut cx.default_global::<VideoPreviews>().0;
    let before = match change {
        Some(change) => previews.insert(source, change),
        None => previews.remove(&source),
    };
    let replaced_for = before
        .map(|(document, _)| document)
        .filter(|&document| shown_for != Some(document));
    for document in replaced_for.into_iter().chain(shown_for) {
        cx.defer(move |cx| redraw_video_of(document, cx));
    }
}

fn redraw_video_of(document: DocumentId, cx: &mut App) {
    let media = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).window_of(document))
        .and_then(|window| media_session_in(window, cx));
    if let Some(media) = media {
        media.update(cx, |media, cx| media.note_changed_preview(cx));
    }
}

/// `document` with the changes the video shows for it.
pub fn document_on_video(id: DocumentId, document: SubtitleDocument, cx: &App) -> SubtitleDocument {
    let Some(previews) = cx.try_global::<VideoPreviews>() else {
        return document;
    };
    previews
        .shown(id)
        .fold(document, |document, change| change(&document, cx))
}
