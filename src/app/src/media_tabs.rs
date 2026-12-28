use std::path::{Path, PathBuf};

use gpui::App;
use hikari_audio_core::AudioBox;
use hikari_document::DocumentId;
use hikari_panel_video::VideoFrameSource as _;
use hikari_settings::WindowId;
use hikari_shell::{
    WindowDocumentChanged, WorkspaceHandle, window_value, window_value_mut, windows_with_value,
};
use hikari_video::sources::{dummy_video_audio_frames, is_dummy_video, parse_dummy_video};

use crate::audio_wiring::{
    AppAudioHandle, close_audio, loaded_audio_track, open_audio_file_with_track_in_background,
};
use crate::media_association::show_saved_view;
use crate::media_commands::{
    read_tab_timecodes, show_tab_frame_times, show_tab_keyframes, warn_short_timecodes,
};
use crate::tab_media::{MediaFile, TabMedia, shown_video_position, tab_media, update_tab_media};
use crate::video_follow::line_to_open_video_at;
use crate::video_open::{
    OpenedFor, VideoAudio, cancel_video_open, close_shown_video, is_opening_video, start_video_open,
};
use crate::video_wiring::{LiveVideoHandle, live_video};
use crate::window_media::{
    default_window_state, for_window, media_window, window_session, window_state,
    window_video_panel,
};

#[derive(Default)]
struct MediaTabs {
    shown: Option<DocumentId>,
    /// The shown tab's keyframes file is to replace the keyframes of the next video it opens.
    keyframes_wait: bool,
    asked_by_user: bool,
}

/// Shows each tab's own video, audio, keyframes and timecodes while that tab is the current one.
pub(crate) fn install_media_tabs(cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe(&workspace, |_, event: &WindowDocumentChanged, cx| {
        for_window(event.window, cx, |cx| {
            if workspace_document(cx) == event.current {
                follow_current_tab(cx);
            }
        });
    })
    .detach();
}

/// The document whose media is loaded.
pub(crate) fn media_document(cx: &App) -> Option<DocumentId> {
    window_state::<MediaTabs>(cx)?.shown
}

/// The window whose loaded media is this document's.
pub(crate) fn window_showing(document: DocumentId, cx: &App) -> Option<WindowId> {
    windows_with_value::<MediaTabs>(cx)
        .into_iter()
        .find(|&window| {
            window_value::<MediaTabs>(window, cx).is_some_and(|tabs| tabs.shown == Some(document))
        })
}

/// Keeps the loaded media for the document that took the shown one's place.
pub(crate) fn shown_document_replaced(old: DocumentId, new: DocumentId, cx: &mut App) {
    if let Some(window) = window_showing(old, cx)
        && let Some(tabs) = window_value_mut::<MediaTabs>(window, cx)
    {
        tabs.shown = Some(new);
    }
}

pub(crate) fn shown_media(cx: &App) -> Option<&TabMedia> {
    tab_media(media_document(cx)?, cx)
}

/// Changes the record of the document whose media is loaded, if there is one.
pub(crate) fn update_shown_media<R>(
    cx: &mut App,
    change: impl FnOnce(&mut TabMedia) -> R,
) -> Option<R> {
    let document = media_document(cx)?;
    Some(update_tab_media(document, cx, change))
}

pub(crate) fn is_dummy_media(name: &str) -> bool {
    is_dummy_video(name) || AudioBox::is_dummy_name(name)
}

/// A dummy's name as it is, and any other path made absolute.
pub(crate) fn media_path(path: PathBuf) -> PathBuf {
    if is_dummy_media(&path.to_string_lossy()) {
        return path;
    }
    std::path::absolute(&path).unwrap_or(path)
}

/// The name of the audio a video comes with; empty for no video.
pub(crate) fn audio_of_video(video: &str) -> String {
    match parse_dummy_video(video) {
        Some(dummy) if is_dummy_video(video) => {
            AudioBox::dummy_name(dummy_video_audio_frames(&dummy, AudioBox::DUMMY_RATE))
        }
        _ => video.to_owned(),
    }
}

fn workspace_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_in(media_window(cx))
}

/// The document that takes media opened now. At Home that is a new one.
pub(crate) fn document_for_media(cx: &mut App) -> Option<DocumentId> {
    let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())?;
    if workspace_document(cx).is_none() {
        let window = media_window(cx);
        workspace.update(cx, |workspace, cx| workspace.create_new_in(window, cx));
    }
    follow_current_tab(cx);
    media_document(cx)
}

pub(crate) fn give_tab_video(document: DocumentId, video: PathBuf, cx: &mut App) {
    let video = media_path(video).to_string_lossy().into_owned();
    update_tab_media(document, cx, |media| media.set_video(video));
    reopen_tab_media(document, MediaFile::Video, cx);
}

/// Swaps the loaded media when another document has become the current one.
pub(crate) fn follow_current_tab(cx: &mut App) {
    let current = workspace_document(cx);
    let previous = media_document(cx);
    if previous == current {
        return;
    }
    cancel_video_open(cx);
    if let Some(previous) = previous
        && let Some(position) = shown_video_position(previous, cx)
    {
        update_tab_media(previous, cx, |media| media.position_ms = position);
    }
    close_shown_video(cx);
    let tabs = default_window_state::<MediaTabs>(cx);
    tabs.shown = current;
    tabs.keyframes_wait = false;
    tabs.asked_by_user = false;
    match current {
        Some(document) => show_media_of(document, previous.is_none(), cx),
        None => close_audio(cx),
    }
}

fn show_media_of(document: DocumentId, from_home: bool, cx: &mut App) {
    let Some(media) = tab_media(document, cx).cloned() else {
        if !from_home {
            close_audio(cx);
        }
        let audio = loaded_audio(cx);
        let track = loaded_audio_track(cx);
        update_tab_media(document, cx, |media| {
            media.set_audio(audio);
            if !media.opened_audio.is_empty() {
                media.audio_track = track;
            }
        });
        return;
    };
    read_tab_timecodes(document, cx);
    let wanted = media.wanted_audio();
    if !audio_matches_loaded(&wanted, media.audio_track, cx) {
        close_audio(cx);
        if !media.audio.is_empty() {
            open_audio_file_with_track_in_background(
                PathBuf::from(&media.audio),
                media.audio_track,
                cx,
            );
        }
    }
    show_tab_video(cx);
}

fn audio_matches_loaded(wanted: &str, wanted_track: Option<i32>, cx: &App) -> bool {
    if wanted.is_empty() || loaded_audio(cx) != wanted {
        return false;
    }
    wanted_track.is_none_or(|track| loaded_audio_track(cx) == Some(track))
}

/// Opens the shown document's video where it was left.
fn show_tab_video(cx: &mut App) {
    let Some(media) = shown_media(cx).cloned() else {
        return;
    };
    default_window_state::<MediaTabs>(cx).keyframes_wait = !media.keyframes.is_empty();
    if media.video.is_empty() {
        return;
    }
    let video_audio = audio_of_video(&media.video);
    let (audio, audio_track) = if media.audio.is_empty() {
        let mode = if audio_matches_loaded(&video_audio, media.audio_track, cx) {
            VideoAudio::KeepLoaded
        } else {
            VideoAudio::Own
        };
        (mode, media.audio_track)
    } else {
        (VideoAudio::KeepLoaded, None)
    };
    start_video_open(
        PathBuf::from(&media.video),
        audio,
        OpenedFor::Tab,
        audio_track,
        move |_, cx| {
            if media.position_ms > 0 {
                seek_shown_video_to_ms(media.position_ms, cx);
            }
        },
        cx,
    );
}

/// Loads a file that was just put in `document`'s record, if that document is shown.
pub(crate) fn reopen_tab_media(document: DocumentId, file: MediaFile, cx: &mut App) {
    if let Some(window) = window_showing(document, cx) {
        for_window(window, cx, |cx| reopen_shown_media(document, file, cx));
    }
}

fn reopen_shown_media(document: DocumentId, file: MediaFile, cx: &mut App) {
    match file {
        MediaFile::Video => {
            cancel_video_open(cx);
            close_shown_video(cx);
            show_tab_video(cx);
        }
        MediaFile::Audio => {
            let audio = shown_media(cx).map(|media| (media.audio.clone(), media.audio_track));
            if let Some((audio, track)) = audio.filter(|(audio, _)| !audio.is_empty()) {
                open_audio_file_with_track_in_background(PathBuf::from(audio), track, cx);
            }
        }
        MediaFile::Keyframes => {
            if video_is_shown(cx) {
                show_tab_keyframes(cx);
            } else {
                keep_keyframes_for_next_video(cx);
            }
        }
        MediaFile::Timecodes => {
            read_tab_timecodes(document, cx);
            show_tab_frame_times(cx);
            warn_short_timecodes(cx);
        }
    }
}

pub(crate) fn video_is_shown(cx: &App) -> bool {
    !is_opening_video(cx)
        && window_state::<LiveVideoHandle>(cx).is_some_and(|live| live.0.metadata().is_some())
}

pub(crate) fn keep_keyframes_for_next_video(cx: &mut App) {
    default_window_state::<MediaTabs>(cx).keyframes_wait = true;
}

/// Records the video the user is opening, before it is known to open.
pub(crate) fn video_asked(path: &Path, cx: &mut App) {
    let Some(document) = document_for_media(cx) else {
        return;
    };
    let shown_at = shown_video_position(document, cx);
    let tabs = default_window_state::<MediaTabs>(cx);
    tabs.asked_by_user = true;
    let keyframes_wait = tabs.keyframes_wait;
    let video = path.to_string_lossy().into_owned();
    update_tab_media(document, cx, |media| {
        let left_at = shown_at.filter(|_| media.video == video);
        media.set_video(video);
        media.position_ms = left_at.unwrap_or(0);
        if !keyframes_wait {
            media.keyframes.clear();
        }
    });
}

/// Takes back [`video_asked`] when the video isn't opened after all and the old one stays.
pub(crate) fn restore_tab_video(document: DocumentId, record: TabMedia, cx: &mut App) {
    let tabs = default_window_state::<MediaTabs>(cx);
    tabs.asked_by_user = false;
    tabs.keyframes_wait = false;
    update_tab_media(document, cx, |media| media.take_video_of(record));
}

/// Forgets a video that did not open, as it was never this document's.
pub(crate) fn asked_video_not_shown(cx: &mut App) {
    update_shown_media(cx, |media| media.set_video(String::new()));
}

/// Gives the video that has just opened what its document holds for it.
pub(crate) fn video_shown(frame_count: i64, cx: &mut App) {
    show_tab_frame_times(cx);
    warn_short_timecodes(cx);
    if std::mem::take(&mut default_window_state::<MediaTabs>(cx).keyframes_wait) {
        show_tab_keyframes(cx);
    }
    if std::mem::take(&mut default_window_state::<MediaTabs>(cx).asked_by_user)
        && let Some(ms) = line_to_open_video_at(cx)
        && let Some((frame, _)) = live_frames(ms, cx)
    {
        seek_shown_video(frame, cx);
    }
    let view = update_shown_media(cx, |media| {
        (media.file_frame.take(), media.file_aspect.take())
    });
    if let Some((frame, aspect)) = view {
        let frame = frame
            .map(i64::from)
            .filter(|frame| *frame > 0 && *frame < frame_count);
        show_saved_view(frame, aspect, cx);
    }
}

fn live_frames(ms: i64, cx: &App) -> Option<(i64, i64)> {
    window_state::<LiveVideoHandle>(cx)?.0.line_frames(ms, ms)
}

fn seek_shown_video_to_ms(ms: i64, cx: &mut App) {
    let frame = window_state::<LiveVideoHandle>(cx)
        .and_then(|live| live.0.timing_snapshot())
        .map(|(timebase, _, _)| timebase.frame_shown_at(i32::try_from(ms).unwrap_or(i32::MAX)));
    if let Some(frame) = frame {
        seek_shown_video(i64::from(frame), cx);
    }
}

/// Shows `frame` at once, without waiting for the seek to settle.
pub(crate) fn seek_shown_video(frame: i64, cx: &mut App) {
    let Some(live) = live_video(cx) else {
        return;
    };
    match window_video_panel(cx) {
        Some(panel) => panel.update(cx, |panel, cx| panel.seek_to_frame(frame, cx)),
        None => live.on_seek_requested(frame),
    }
    live.on_seek_settled();
    if let Some(media) = window_session(cx) {
        media.update(cx, |media, cx| media.set_current_frame(Some(frame), cx));
    }
}

fn loaded_audio(cx: &App) -> String {
    window_state::<AppAudioHandle>(cx)
        .and_then(|handle| handle.path.as_ref())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Records the audio the user is opening, before it is known to open.
pub(crate) fn audio_asked(path: &Path, cx: &mut App) {
    if document_for_media(cx).is_none() {
        return;
    }
    let audio = path.to_string_lossy().into_owned();
    update_shown_media(cx, |media| {
        let wanted = if audio == audio_of_video(&media.video) {
            String::new()
        } else {
            audio.clone()
        };
        if media.audio != wanted || (!media.opened_audio.is_empty() && media.opened_audio != audio)
        {
            media.audio_track = None;
        }
        media.audio = wanted;
    });
}

/// Records the audio that is loaded now, after one was opened or failed to.
pub(crate) fn audio_settled(cx: &mut App) {
    let audio = loaded_audio(cx);
    update_shown_media(cx, |media| media.set_audio(audio));
}

pub(crate) fn audio_closed_by_user(cx: &mut App) {
    update_shown_media(cx, |media| {
        let had_audio = !media.opened_audio.is_empty();
        media.set_audio(String::new());
        media.mark_dropped(MediaFile::Audio, had_audio);
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_audio_core::SharedAudioPeaks;
    use hikari_shell::{WorkspaceEntity, WorkspaceHandle, install_shell_globals};

    use super::*;
    use crate::audio_open::AudioSources;
    use crate::audio_wiring::install_audio_wiring;
    use crate::window_media::window_state_mut;

    #[gpui::test]
    fn switching_between_tabs_on_the_same_file_keeps_matching_track_and_reloads_different_track(
        cx: &mut TestAppContext,
    ) {
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            install_audio_wiring(
                cx,
                Arc::new(SharedAudioPeaks::new()),
                AudioSources::default(),
            );
            install_media_tabs(cx);
            workspace
        });
        let same = "/v/dual.mkv".to_owned();
        let tab_a1 = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let tab_a2 = workspace.update(cx, |ws, cx| ws.create_new(cx));
        let tab_b = workspace.update(cx, |ws, cx| ws.create_new(cx));
        cx.update(|cx| {
            for (tab, track) in [(tab_a1, 1), (tab_a2, 1), (tab_b, 2)] {
                update_tab_media(tab, cx, |media| {
                    media.set_video(same.clone());
                    media.audio_track = Some(track);
                    media.set_audio(same.clone());
                });
            }
        });

        workspace.update(cx, |ws, cx| ws.set_active(tab_a1, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            let handle = window_state_mut::<AppAudioHandle>(cx).expect("audio handle");
            handle.path = Some(PathBuf::from(&same));
            handle.set_track_for_test(Some(1));
        });

        workspace.update(cx, |ws, cx| ws.set_active(tab_a2, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(loaded_audio(cx), same);
            assert_eq!(loaded_audio_track(cx), Some(1));
        });

        workspace.update(cx, |ws, cx| ws.set_active(tab_b, cx));
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                loaded_audio(cx),
                "",
                "different track on same file must close previous track"
            );
            assert_eq!(loaded_audio_track(cx), None);
        });
    }
}
