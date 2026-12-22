use std::collections::HashSet;

use gpui::App;
use hikari_document::{DraftChange, Selection};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, MediaSessionHandle, SettingsHandle, WorkspaceHandle, document_settings_window,
};
use hikari_subtitle::{DocumentTime, Line, LineId, TimeField};
use hikari_video::timing::{
    AudioLineSpan, KeyframeSnapContext, legacy_keyframe_snap, line_at_video_time,
    lines_shown_on_video,
};
use serde_json::{Value, json};

use crate::commands::{require_session, timebase, video_position_ms};

fn ms(time: &TimeField) -> i32 {
    i32::try_from(time.value.microseconds() / 1_000).unwrap_or(i32::MAX)
}

fn position(cx: &App) -> i32 {
    i32::try_from(video_position_ms(cx)).unwrap_or(i32::MAX)
}

fn answer(applied: bool) -> Result<Value, CommandError> {
    Ok(json!({ "applied": applied }))
}

fn inactive_lines_mode(cx: &App) -> i32 {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return 0;
    };
    let window = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_document())
        .map_or(WindowId(0), |document| {
            document_settings_window(document, cx)
        });
    let mode = settings
        .read(cx)
        .integer(ids::AUDIO_INACTIVE_LINES_DISPLAY_MODE, window);
    i32::try_from(mode).unwrap_or(0)
}

pub(crate) fn select_line_from_video(
    shown: impl Fn(LineId) -> bool,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let session = require_session(cx)?;
    let duration = cx.try_global::<MediaSessionHandle>().and_then(|media| {
        let media = media.0.read(cx);
        media.timeline().video().map(|video| video.duration_ms)
    });
    let Some(duration) = duration else {
        return answer(false);
    };
    let duration = i32::try_from(duration).unwrap_or(i32::MAX);
    let tell = position(cx);
    let Some(line) = line_at_video_time(session.read(cx).document(), shown, tell, duration) else {
        return answer(false);
    };
    answer(session.update(cx, |s, cx| s.set_selection(Selection::single(line), cx)))
}

pub(crate) fn select_visible_lines(
    shown: impl Fn(LineId) -> bool,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let session = require_session(cx)?;
    let tell = position(cx);
    let next = {
        let s = session.read(cx);
        let draft = s
            .draft_record()
            .filter(|draft| Some(draft.id) == s.selection().active);
        let found = lines_shown_on_video(s.document(), shown, draft.as_ref(), tell);
        let mut next = s.selection().clone();
        if let Some(&first) = found.first() {
            next.active = Some(first);
        }
        next.selected = found.into_iter().collect();
        next
    };
    answer(session.update(cx, |s, cx| s.set_selection(next, cx)))
}

/// Moves the active line's start or end to the nearest keyframe, as the audio display's snapping does.
pub(crate) fn snap_to_keyframe(
    snap_start: bool,
    shown: Option<HashSet<LineId>>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let session = require_session(cx)?;
    let frames = {
        let Some(media) = cx.try_global::<MediaSessionHandle>() else {
            return answer(false);
        };
        let timeline = media.0.read(cx).timeline();
        if timeline.audio().is_none() {
            return answer(false);
        }
        timeline.keyframes().to_vec()
    };
    let timebase = timebase(cx);
    if !timebase.exact() {
        return answer(false);
    }
    let keyframes_ms: Vec<i32> = frames.iter().map(|&frame| timebase.ms_at(frame)).collect();
    let keyframe_snap_ms: Vec<i32> = keyframes_ms
        .iter()
        .map(|&ms| timebase.start_time_for(timebase.frame_at(ms)))
        .collect();

    let (active, snapped) = {
        let s = session.read(cx);
        let Some(active) = s.selection().active else {
            return answer(false);
        };
        let Some(position) = s.document().lines().position(|line| line.id == active) else {
            return answer(false);
        };
        let draft = s.draft_record().filter(|draft| draft.id == active);
        let Some(line): Option<&Line> = draft
            .as_ref()
            .or_else(|| s.document().line(active).map(|line| &**line))
        else {
            return answer(false);
        };
        let lines: Vec<AudioLineSpan> = s
            .document()
            .lines()
            .map(|line| AudioLineSpan {
                start_ms: ms(&line.start),
                end_ms: ms(&line.end),
                visible: shown.as_ref().is_none_or(|shown| shown.contains(&line.id)),
            })
            .collect();
        let context = KeyframeSnapContext {
            keyframes_ms: &keyframes_ms,
            keyframe_snap_ms: &keyframe_snap_ms,
            lines: &lines,
            active: position as i32,
            inactive_lines_mode: inactive_lines_mode(cx),
        };
        let snapped = legacy_keyframe_snap(&context, ms(&line.start), ms(&line.end), snap_start);
        (active, snapped)
    };
    let Some(snapped) = snapped else {
        return answer(false);
    };
    let time = Some(DocumentTime::from_microseconds(i64::from(snapped) * 1_000));
    let change = if snap_start {
        DraftChange {
            start: time,
            ..DraftChange::default()
        }
    } else {
        DraftChange {
            end: time,
            ..DraftChange::default()
        }
    };
    answer(session.update(cx, |s, cx| {
        s.update_session(cx, |session| {
            session.edit_draft(active, &change) && session.commit_draft_as("Snapping to keyframe")
        })
    }))
}
