use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{App, Entity};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_settings::WindowId;

use crate::adapters::DocumentSessionEntity;
use crate::seams_adapters::{MediaSessionHandle, WorkspaceHandle};

/// Who shows a change on the video before it is written to the document. Of several, the video shows
/// the first one here, with the visual tool's change on top of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreviewSource {
    VisualTool(WindowId),
    VideoAnalysis(WindowId),
    Layers(WindowId),
    NodeEffects(WindowId),
    TemplateEditor(WindowId),
    Interpolate(WindowId),
}

/// Makes the changed document from the one the video would show without the change.
pub type VideoChange = Rc<dyn Fn(&SubtitleDocument, &App) -> SubtitleDocument>;

#[derive(Default)]
pub(crate) struct VideoPreviews(BTreeMap<PreviewSource, (DocumentId, VideoChange)>);

impl VideoPreviews {
    /// Whether the video can look different now.
    pub(crate) fn set(
        &mut self,
        source: PreviewSource,
        change: Option<(DocumentId, VideoChange)>,
    ) -> bool {
        match change {
            Some(change) => {
                self.0.insert(source, change);
                true
            }
            None => self.0.remove(&source).is_some(),
        }
    }

    fn shown(&self, document: DocumentId) -> impl Iterator<Item = &VideoChange> {
        let of = |tool: bool| {
            self.0
                .iter()
                .find(move |(source, (owner, _))| {
                    *owner == document && matches!(source, PreviewSource::VisualTool(_)) == tool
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
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        media.update(cx, |media, cx| media.set_video_change(source, change, cx));
    }
}

/// `document` with the changes the video shows for it.
pub fn document_on_video(id: DocumentId, document: SubtitleDocument, cx: &App) -> SubtitleDocument {
    let Some(media) = cx.try_global::<MediaSessionHandle>() else {
        return document;
    };
    media
        .0
        .read(cx)
        .video_previews()
        .shown(id)
        .fold(document, |document, change| change(&document, cx))
}
