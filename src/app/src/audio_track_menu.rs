use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _};
use hikari_audio_core::AudioTrack;
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, HotkeyWindow,
    LiteralMenuItem, MenuItem, register_submenu_provider,
};
use hikari_video::sources::{AudioStreamInfo, audio_stream_label};
use serde_json::{Value, json};

use crate::audio_wiring::{open_audio_track_of_video, track_of_video_audio};
use crate::window_media::{set_window_state, window_session, window_state, window_video_panel};

const AUDIO_TRACK_SUBMENU: &str = "video-audio-track";
const SELECT_AUDIO_TRACK: &str = "VIDEO_SELECT_AUDIO_TRACK";

/// The audio tracks in the video a window has opened.
struct VideoTracks {
    video: PathBuf,
    tracks: Vec<AudioTrack>,
}

/// Fills Video › Audio track and switches the sound to the track chosen there.
pub(crate) fn install(cx: &mut App) {
    register_submenu_provider(cx, AUDIO_TRACK_SUBMENU, |cx: &mut App| rows(cx));
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register(CommandDescriptor::custom(
            SELECT_AUDIO_TRACK,
            HotkeyWindow::Video,
        ));
        registry.register_handler(SELECT_AUDIO_TRACK, |args, _, cx| select(args, cx));
        registry.set_availability(SELECT_AUDIO_TRACK, |cx| match shown_tracks(cx) {
            Some(_) => CommandAvailability::Enabled,
            None => CommandAvailability::Disabled(None),
        });
    });
}

pub(crate) fn set_video_tracks(video: &Path, tracks: Vec<AudioTrack>, cx: &mut App) {
    if let Some(panel) = window_video_panel(cx) {
        panel.update(cx, |panel, _| {
            panel.set_has_audio_tracks(!tracks.is_empty());
        });
    }
    let video = video.to_path_buf();
    set_window_state(VideoTracks { video, tracks }, cx);
}

fn shown_tracks(cx: &App) -> Option<&VideoTracks> {
    let media = window_session(cx)?.read(cx);
    let shown = media.timeline().video_path()?;
    window_state::<VideoTracks>(cx)
        .filter(|opened| opened.video == shown && !opened.tracks.is_empty())
}

fn rows(cx: &App) -> Vec<MenuItem> {
    let Some(VideoTracks { video, tracks }) = shown_tracks(cx) else {
        return Vec::new();
    };
    let playing = track_of_video_audio(video, cx);
    tracks
        .iter()
        .map(|track| {
            LiteralMenuItem::new(SELECT_AUDIO_TRACK, label(track))
                .args(json!({ "track": track.index }))
                .radio(playing == Some(track.index))
                .into()
        })
        .collect()
}

fn label(track: &AudioTrack) -> String {
    audio_stream_label(&AudioStreamInfo {
        has_name: track.has_name,
        name: track.name.clone(),
        has_language: track.has_language,
        language: track.language.clone(),
        codec: track.codec.clone(),
    })
}

fn select(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let asked = args.get("track").and_then(Value::as_i64);
    let (video, track) = shown_tracks(cx)
        .and_then(|VideoTracks { video, tracks }| {
            let track = tracks
                .iter()
                .find(|track| Some(i64::from(track.index)) == asked)?;
            Some((video.clone(), track.index))
        })
        .ok_or_else(|| CommandError::InvalidArgs(format!("{SELECT_AUDIO_TRACK}: no such track")))?;
    if track_of_video_audio(&video, cx) != Some(track) {
        open_audio_track_of_video(video, track, cx);
    }
    Ok(json!({ "track": track }))
}
