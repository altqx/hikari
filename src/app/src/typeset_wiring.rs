mod list_files;

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _};
use hikari_panel_grid::{grid_action_lines, grid_ignores_filter_in_actions};
use hikari_panel_video::{SnapshotPixels, VideoFrameSource as _, VideoSnapshotMode};
use hikari_settings::WindowId;
use hikari_shell::video_still::{StillPicture, VideoStill, VideoStillSource};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, LogNoticeRequest, LogSeverity,
    WorkspaceHandle,
};
use hikari_subtitle::LineId;
use hikari_tools::timebase::LegacyTimebase;
use hikari_tools::timing_helpers::snap_to_scene;
use hikari_visual_overlay::{GridFilterSource, open_align_to_video};
use serde_json::json;

use crate::media_commands::translate;
use crate::video_wiring::LiveVideoHandle;
use crate::window_media::{window_session, window_state};

fn has_editing_target(cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .is_some_and(|h| h.0.read(cx).active_document().is_some())
}

fn has_video(cx: &App) -> bool {
    window_session(cx).is_some_and(|media| media.read(cx).timeline().video().is_some())
}

fn exact_timebase(cx: &App) -> Option<LegacyTimebase> {
    let media = window_session(cx)?.read(cx);
    let timeline = media.timeline();
    if timeline.video().is_none() || !timeline.has_exact_timebase() {
        return None;
    }
    let timecodes = timeline.timecodes();
    let count = timecodes.frame_count();
    let (start, end) = timecodes.frame_bounds_ms(0)?;
    if count <= 0 || end <= start {
        return None;
    }
    let starts = (0..count)
        .map(|f| timecodes.ms_at_frame(f).unwrap_or(0) as i32)
        .collect();
    Some(LegacyTimebase::new(starts, 1000.0 / (end - start) as f64))
}

fn shown_frame(cx: &App) -> Option<i64> {
    let live = window_state::<LiveVideoHandle>(cx)?;
    live.0.metadata()?;
    Some(live.0.metrics_snapshot().current_frame)
}

fn when_video_and_editing(cx: &App) -> CommandAvailability {
    if has_video(cx) && has_editing_target(cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

// MUST KILL: only the active window's filter is known until the Grid can be asked per window (#2340)
fn grid_lines_in(shell: WindowId, cx: &App) -> Option<HashSet<LineId>> {
    let active = cx
        .try_global::<WorkspaceHandle>()
        .is_some_and(|workspace| workspace.0.read(cx).active_window() == shell);
    active.then(|| grid_action_lines(cx))?
}

fn snap_selection_to_scene(cx: &mut App) -> bool {
    let Some(entity) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_session_entity())
    else {
        return false;
    };
    let Some(timebase) = exact_timebase(cx) else {
        return false;
    };
    let Some(media) = window_session(cx) else {
        return false;
    };
    let keyframes = media.read(cx).timeline().keyframes().to_vec();
    let frame = shown_frame(cx)
        .and_then(|f| i32::try_from(f).ok())
        .unwrap_or(0);
    entity
        .update(cx, |doc, dcx| {
            doc.update_session(dcx, |session| {
                snap_to_scene(session, &timebase, &keyframes, frame)
            })
        })
        .is_ok()
}

fn video_still(cx: &App) -> VideoStill {
    let Some(live) = window_state::<LiveVideoHandle>(cx).map(|live| Arc::clone(&live.0)) else {
        return VideoStill::NoVideo;
    };
    if live.metadata().is_none() {
        return VideoStill::NoVideo;
    }
    let Some(snapshot) = live.snapshot(VideoSnapshotMode::RawVideo) else {
        return VideoStill::Playing;
    };
    let shown = live.presented_frame();
    VideoStill::Shown {
        time_ms: shown.and_then(|f| live.frame_time_ms(f)).unwrap_or(0),
        draw: Box::new(move || {
            let picture = snapshot.draw().ok()?;
            let SnapshotPixels::Rgb(rgb) = picture.pixels else {
                return None;
            };
            Some(StillPicture {
                width: picture.width,
                height: picture.height,
                rgb,
            })
        }),
    }
}

pub(crate) fn install(cx: &mut App) {
    cx.set_global(VideoStillSource(video_still));
    cx.set_global(GridFilterSource {
        shown: grid_lines_in,
        ignored_in_actions: grid_ignores_filter_in_actions,
    });
    list_files::install(cx);
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_SNAP_TO_SCENE", |_args, _window, cx| {
            Ok(json!({ "applied": snap_selection_to_scene(cx) }))
        });
        reg.set_availability("GLOBAL_SNAP_TO_SCENE", when_video_and_editing);
        reg.register_handler("GLOBAL_ALIGN_TO_VIDEO", |_args, window, cx| {
            let Some(window) = window else {
                return Ok(json!({ "opened": false }));
            };
            open_align_to_video(shown_frame(cx), window, cx)
                .map(|opened| json!({ "opened": opened }))
                .map_err(|problem| {
                    let title = translate("video-align-to-video", cx);
                    CommandError::Failed(LogNoticeRequest::new(LogSeverity::Error, title, problem))
                })
        });
        reg.set_availability("GLOBAL_ALIGN_TO_VIDEO", when_video_and_editing);
    });
}
