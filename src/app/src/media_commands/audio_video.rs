use gpui::App;
use hikari_shell::{CommandError, CommandRegistry};
use hikari_video::timing::join_previous_to_audio_selection;
use serde_json::{Value, json};

use super::{enabled_if, has_editing_target, loaded_audio, write_active_session};
use crate::video_wiring::live_video;
use crate::window_media::window_audio_panel;

const COMMANDS: [&str; 3] = [
    "GLOBAL_SET_AUDIO_FROM_VIDEO",
    "GLOBAL_SET_AUDIO_MARK_FROM_VIDEO",
    "GLOBAL_JOIN_PREVIOUS_AUDIO_SELECTION",
];

pub(super) fn register(reg: &mut CommandRegistry) {
    let [show, mark, join] = COMMANDS;
    reg.register_handler(show, |_, _, cx| show_video_time(false, cx));
    reg.register_handler(mark, |_, _, cx| show_video_time(true, cx));
    reg.register_handler(join, |_, _, cx| join_previous(cx));
    for id in COMMANDS {
        reg.set_availability(id, |cx| {
            enabled_if(loaded_audio(cx).is_some() && has_editing_target(cx))
        });
    }
}

/// The start of the frame shown, or 0 without a video.
fn video_time_ms(cx: &App) -> i32 {
    live_video(cx)
        .and_then(|live| live.timing_snapshot())
        .and_then(|(timebase, _, frame)| Some(timebase.ms_at(i32::try_from(frame).ok()?)))
        .unwrap_or(0)
}

fn show_video_time(mark: bool, cx: &mut App) -> Result<Value, CommandError> {
    let ms = video_time_ms(cx);
    let panel =
        window_audio_panel(cx).ok_or_else(|| CommandError::Execution("no audio panel".into()))?;
    panel.update(cx, |panel, cx| panel.show_time(ms, mark, cx));
    Ok(json!({ "ms": ms }))
}

fn join_previous(cx: &mut App) -> Result<Value, CommandError> {
    let panel =
        window_audio_panel(cx).ok_or_else(|| CommandError::Execution("no audio panel".into()))?;
    let (start, end) = {
        let panel = panel.read(cx);
        (panel.selection_start_ms(), panel.selection_end_ms())
    };
    let joined = write_active_session(cx, |session| {
        join_previous_to_audio_selection(session, start, end).is_ok()
    })?;
    Ok(json!({ "joined": joined }))
}
