use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{App, Entity};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_settings::WindowId;

use crate::adapters::DocumentSessionEntity;
use crate::seams_adapters::WorkspaceHandle;
use crate::shell_windows::media_session_in;

/// Who shows a change on the video before it is written to the document. Of several, the video shows
/// the first one here, with the visual tool's change on top of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreviewSource {
    VisualTool(WindowId),
    TrackColour(WindowId),
    FindFade(WindowId),
    Layers(WindowId),
    NodeEffects(WindowId),
    TemplateEditor(WindowId),
    Interpolate(WindowId),
}

impl PreviewSource {
    const fn window(self) -> WindowId {
        match self {
            Self::VisualTool(window)
            | Self::TrackColour(window)
            | Self::FindFade(window)
            | Self::Layers(window)
            | Self::NodeEffects(window)
            | Self::TemplateEditor(window)
            | Self::Interpolate(window) => window,
        }
    }

    const fn is_maker(self) -> bool {
        matches!(self, Self::NodeEffects(_) | Self::TemplateEditor(_))
    }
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

    fn shown(
        &self,
        document: DocumentId,
        window: WindowId,
    ) -> impl Iterator<Item = (PreviewSource, &VideoChange)> {
        let of = |tool: bool| {
            self.0
                .iter()
                .find(move |(source, (owner, _))| {
                    *owner == document
                        && source.window() == window
                        && matches!(source, PreviewSource::VisualTool(_)) == tool
                })
                .map(|(source, (_, change))| (*source, change))
        };
        of(false).into_iter().chain(of(true))
    }
}

/// Shows `change` on the video of the source's window while that video belongs to `session`'s
/// document.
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
    if let Some(media) = media_session_in(source.window(), cx) {
        media.update(cx, |media, cx| media.set_video_change(source, change, cx));
    }
}

fn changes_on_video(id: DocumentId, cx: &App) -> Vec<(PreviewSource, VideoChange)> {
    let find = || {
        let workspace = cx.try_global::<WorkspaceHandle>()?;
        let window = workspace.0.read(cx).window_of(id)?;
        let media = media_session_in(window, cx)?;
        let shown = media.read(cx).video_previews().shown(id, window);
        Some(
            shown
                .map(|(source, change)| (source, Rc::clone(change)))
                .collect(),
        )
    };
    find().unwrap_or_default()
}

/// `document` with the changes the video of its window shows for it.
pub fn document_on_video(id: DocumentId, document: SubtitleDocument, cx: &App) -> SubtitleDocument {
    let changes = changes_on_video(id, cx).into_iter();
    changes.fold(document, |document, (_, change)| change(&document, cx))
}

/// As [`document_on_video`], without the previews of graphs and templates.
pub fn document_on_video_without_makers(
    id: DocumentId,
    document: SubtitleDocument,
    cx: &App,
) -> SubtitleDocument {
    let changes = changes_on_video(id, cx).into_iter();
    let others = changes.filter(|(source, _)| !source.is_maker());
    others.fold(document, |document, (_, change)| change(&document, cx))
}

/// Whether the video shows the preview of a graph or a template. It takes the place of the Lines that one made, so
/// a `.hss` needs its generated Lines in the document first.
pub fn maker_is_on_video(id: DocumentId, cx: &App) -> bool {
    let changes = changes_on_video(id, cx);
    changes.iter().any(|(source, _)| source.is_maker())
}
