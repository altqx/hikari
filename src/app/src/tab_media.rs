use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{App, Global};
use hikari_document::DocumentId;
use hikari_shell::{WorkspaceChanged, WorkspaceHandle};
use hikari_tools::AegisubFrameTimes;
use hikari_workspace::TabMediaPaths;

use crate::media_tabs::{audio_of_video, media_document, shown_document_replaced};
use crate::video_wiring::LiveVideoHandle;
use crate::window_media::window_state;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaFile {
    Audio,
    Video,
    Keyframes,
    Timecodes,
}

/// The media that belongs to one document, whether its tab is shown or not.
///
/// Paths are text because a dummy video or audio has a name but no file; empty means none.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TabMedia {
    pub(crate) video: String,
    pub(crate) position_ms: i64,
    /// Empty when the audio is the video's own.
    pub(crate) audio: String,
    pub(crate) keyframes: String,
    pub(crate) timecodes: String,
    pub(crate) frame_times: Option<AegisubFrameTimes>,
    /// The timecodes file lists every frame, so it can end before the video does.
    pub(crate) timecodes_list_frames: bool,
    pub(crate) audio_from_video: bool,
    /// The audio loaded for this document, the video's own included.
    pub(crate) opened_audio: String,
    pub(crate) audio_track: Option<i32>,
    /// Files the user closed, so a save removes their rows from the subtitle file.
    pub(crate) dropped: Vec<MediaFile>,
    /// The frame and width / height the subtitle file names for its video, until that video opens.
    pub(crate) file_frame: Option<i32>,
    pub(crate) file_aspect: Option<f64>,
}

impl TabMedia {
    fn paths(&self) -> TabMediaPaths {
        let audio = if self.audio.is_empty() && self.audio_from_video {
            &self.video
        } else {
            &self.audio
        };
        TabMediaPaths {
            video: self.video.clone(),
            audio: audio.clone(),
            keyframes: self.keyframes.clone(),
            timecodes: self.timecodes.clone(),
        }
    }

    pub(crate) fn set_video(&mut self, video: String) {
        if !video.is_empty() {
            self.mark_dropped(MediaFile::Video, false);
        }
        if self.video != video && self.audio.is_empty() {
            self.audio_track = None;
        }
        self.video = video;
        self.position_ms = 0;
        self.file_frame = None;
        self.file_aspect = None;
    }

    pub(crate) fn take_video_of(&mut self, other: Self) {
        self.mark_dropped(MediaFile::Video, other.dropped.contains(&MediaFile::Video));
        self.video = other.video;
        self.position_ms = other.position_ms;
        self.keyframes = other.keyframes;
        self.file_frame = other.file_frame;
        self.file_aspect = other.file_aspect;
        if self.audio.is_empty() && other.audio.is_empty() {
            self.audio_track = other.audio_track;
        }
    }

    pub(crate) fn wanted_audio(&self) -> String {
        if self.audio.is_empty() {
            audio_of_video(&self.video)
        } else {
            self.audio.clone()
        }
    }

    /// Records the audio that is loaded, which may be the video's own.
    pub(crate) fn set_audio(&mut self, audio: String) {
        let from_video = !audio.is_empty() && audio == audio_of_video(&self.video);
        if !audio.is_empty() {
            self.mark_dropped(MediaFile::Audio, false);
        }
        if audio.is_empty() || audio != self.wanted_audio() {
            self.audio_track = None;
        }
        self.audio_from_video &= from_video;
        self.audio = if from_video {
            String::new()
        } else {
            audio.clone()
        };
        self.opened_audio = audio;
    }

    pub(crate) fn mark_dropped(&mut self, file: MediaFile, dropped: bool) {
        self.dropped.retain(|&kept| kept != file);
        if dropped {
            self.dropped.push(file);
        }
    }
}

#[derive(Default)]
struct TabMediaStore(HashMap<DocumentId, TabMedia>);

impl Global for TabMediaStore {}

/// Drops a document's media when it closes, or hands it to the document that replaces it.
pub(crate) fn install(cx: &mut App) {
    cx.default_global::<TabMediaStore>();
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&workspace, |_, event: &WorkspaceChanged, cx| match event {
            WorkspaceChanged::Closed(document) => {
                cx.global_mut::<TabMediaStore>().0.remove(document);
            }
            WorkspaceChanged::Replaced {
                old,
                new,
                keeps_video: true,
            } => hand_over_tab_media(*old, *new, cx),
            _ => {}
        })
        .detach();
    }
}

/// `None` for a document no media was ever recorded for, which isn't the same as one without media.
pub(crate) fn tab_media(document: DocumentId, cx: &App) -> Option<&TabMedia> {
    cx.try_global::<TabMediaStore>()?.0.get(&document)
}

/// The video of every document that has one, whether its tab is shown or not.
pub(crate) fn tab_videos(cx: &App) -> HashMap<DocumentId, PathBuf> {
    let store = cx.try_global::<TabMediaStore>();
    let media = store.into_iter().flat_map(|store| &store.0);
    media
        .filter(|(_, media)| !media.video.is_empty())
        .map(|(&document, media)| (document, PathBuf::from(&media.video)))
        .collect()
}

/// The files to show for a document; audio that comes from the video has the video's path.
pub(crate) fn tab_media_paths(document: DocumentId, cx: &App) -> TabMediaPaths {
    tab_media(document, cx)
        .map(TabMedia::paths)
        .unwrap_or_default()
}

/// Changes a document's media, starting an empty record if it has none. The workspace notifies when
/// a path changed, so call this outside any update of the workspace entity.
pub(crate) fn update_tab_media<R>(
    document: DocumentId,
    cx: &mut App,
    change: impl FnOnce(&mut TabMedia) -> R,
) -> R {
    let media = cx
        .default_global::<TabMediaStore>()
        .0
        .entry(document)
        .or_default();
    let before = media.paths();
    let result = change(media);
    if media.paths() != before
        && let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
    {
        workspace.update(cx, |_, cx| cx.notify());
    }
    result
}

/// Gives the empty document that takes `old`'s place its media, without the video.
pub(crate) fn carry_tab_media(old: DocumentId, replacement: DocumentId, cx: &mut App) {
    let media = tab_media(old, cx).cloned().unwrap_or_default();
    update_tab_media(replacement, cx, |carried| {
        *carried = TabMedia {
            video: String::new(),
            position_ms: 0,
            audio: media.opened_audio.clone(),
            ..media
        };
    });
}

fn hand_over_tab_media(old: DocumentId, new: DocumentId, cx: &mut App) {
    let Some(mut media) = tab_media(old, cx).cloned() else {
        return;
    };
    if let Some(position_ms) = shown_video_position(old, cx) {
        media.position_ms = position_ms;
    }
    update_tab_media(new, cx, |handed_over| *handed_over = media);
    shown_document_replaced(old, new, cx);
}

/// Where the loaded video stands, if it is this document's.
pub(crate) fn shown_video_position(document: DocumentId, cx: &App) -> Option<i64> {
    if media_document(cx) != Some(document) {
        return None;
    }
    let live = &window_state::<LiveVideoHandle>(cx)?.0;
    if live.path()? != Path::new(&tab_media(document, cx)?.video) {
        return None;
    }
    let (timebase, _, frame) = live.timing_snapshot()?;
    Some(i64::from(timebase.ms_at(i32::try_from(frame).ok()?)))
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::{SubtitleDocument, text_import_file};
    use hikari_shell::WorkspaceEntity;

    use super::*;

    #[gpui::test]
    fn a_replaced_document_leaves_its_media_to_the_new_one(cx: &mut TestAppContext) {
        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            install(cx);
            workspace
        });
        let old = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let recorded = TabMedia {
            video: "episode.mkv".into(),
            position_ms: 1500,
            keyframes: "episode.key".into(),
            audio_track: Some(2),
            ..TabMedia::default()
        };
        cx.update(|cx| update_tab_media(old, cx, |media| *media = recorded.clone()));

        let new = workspace.update(cx, |ws, cx| {
            ws.replace_with_unsaved(
                old,
                SubtitleDocument::new(text_import_file(&[]).document),
                cx,
            )
        });
        cx.run_until_parked();

        cx.update(|cx| {
            assert_eq!(tab_media(new.expect("open"), cx), Some(&recorded));
            assert_eq!(tab_media(old, cx), None);
        });
    }

    #[gpui::test]
    fn audio_track_resets_only_when_the_media_file_changes_and_carries_across_replacements(
        cx: &mut TestAppContext,
    ) {
        let mut media = TabMedia::default();
        media.set_video("/v/ep1.mkv".into());
        media.audio_track = Some(2);
        media.set_video("/v/ep1.mkv".into());
        assert_eq!(media.audio_track, Some(2));
        media.set_audio("/v/ep1.mkv".into());
        assert_eq!(media.audio_track, Some(2));

        let saved = media.clone();
        media.set_video("/v/ep2.mkv".into());
        assert_eq!(media.audio_track, None);
        media.take_video_of(saved);
        assert_eq!(media.audio_track, Some(2));

        media.audio = "/a/dub.mka".into();
        media.audio_track = Some(1);
        media.set_video("/v/ep3.mkv".into());
        assert_eq!(media.audio_track, Some(1));
        media.set_audio("/a/dub.mka".into());
        assert_eq!(media.audio_track, Some(1));
        media.set_audio("/a/other.mka".into());
        assert_eq!(media.audio_track, None);

        media.audio_track = Some(3);
        media.set_audio(String::new());
        assert_eq!(media.audio_track, None);

        let workspace = cx.update(|cx| {
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            install(cx);
            workspace
        });
        let old = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let replacement = workspace.update(cx, |ws, cx| ws.create_new(cx));
        cx.update(|cx| {
            update_tab_media(old, cx, |media| {
                media.set_video("/v/ep1.mkv".into());
                media.audio_track = Some(2);
                media.set_audio("/v/ep1.mkv".into());
            });
            carry_tab_media(old, replacement, cx);
            let carried = tab_media(replacement, cx).expect("carried media");
            assert_eq!(carried.video, "");
            assert_eq!(carried.audio, "/v/ep1.mkv");
            assert_eq!(carried.audio_track, Some(2));
        });
    }
}
