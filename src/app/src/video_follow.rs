use gpui::App;
use hikari_document::{DocumentId, DocumentSession, Line, LineId, SubtitleFormat};
use hikari_panel_grid::{GridClickEvent, GridView, grid_action_lines};
use hikari_settings::{WindowId, ids};
use hikari_shell::line_advance::take_line_advanced;
use hikari_shell::{SettingsHandle, WorkspaceHandle};
use hikari_video::timing::{
    FollowedLine, GridPress, PlayAfter, SeekAfter, VideoFollow, VideoState, follow_edit,
    follow_grid_press, follow_shown_line,
};
use hikari_visual_overlay::VisualToolsHandle;
use hikari_visual_tools::Family;

use crate::audio_wiring::AppAudioHandle;
use crate::window_media::{
    default_window_state, for_window, main_window, media_window, window_audio_panel, window_state,
    window_video_panel,
};

/// The active line as the video last followed it.
#[derive(Default)]
struct LineFollow {
    document: Option<DocumentId>,
    line: Option<Line>,
}

#[derive(Clone, Copy, Default)]
struct LineChangeOrigin {
    grid_click: bool,
    auto_play: bool,
}

/// Moves the video to the lines the user clicks in the grid.
pub(crate) fn install_video_follow(cx: &mut App) {
    cx.observe_new(|_: &mut GridView, _, cx| {
        cx.subscribe_self(|_, press: &GridClickEvent, cx| {
            let press = *press;
            let window = media_window(cx);
            let before = active_line(cx).map(|(_, line)| line.id);
            cx.defer(move |cx| {
                for_window(window, cx, |cx| grid_pressed(press, before, cx));
            });
        })
        .detach();
    })
    .detach();
}

/// Follows a new active line, or an edit of the one that is active.
pub(crate) fn follow_line_change(cx: &mut App) {
    let origin = LineChangeOrigin {
        grid_click: false,
        auto_play: take_line_advanced(cx),
    };
    follow_active_line(origin, cx);
}

fn grid_pressed(press: GridClickEvent, before: Option<LineId>, cx: &mut App) {
    let ctrl = press.modifiers.control || press.modifiers.platform;
    let shift = press.modifiers.shift;
    let change_active = setting_on(ids::GRID_CHANGE_ACTIVE_ON_SELECTION, cx);
    let moves_active = if press.double_click {
        ctrl
    } else {
        change_active || !ctrl
    };
    let origin = LineChangeOrigin {
        grid_click: true,
        auto_play: !ctrl,
    };
    if shift || !moves_active {
        follow_active_line(LineChangeOrigin::default(), cx);
    } else if !follow_active_line(origin, cx) {
        follow_shown(false, origin, cx);
    }
    if shift {
        return;
    }
    let Some((line, tm_player)) = with_session(cx, |session, cx| {
        let active = session.selection().active?;
        let tm_player = session.parts().format == SubtitleFormat::TmPlayer;
        Some((followed_line(session, active, cx)?, tm_player))
    }) else {
        return;
    };
    let grid_press = GridPress {
        double_click: press.double_click,
        row_changed: before != Some(press.line_id),
        change_active,
        ctrl,
        end_column: press.in_end_column,
        tm_player,
        audio_box: has_audio(cx),
    };
    let follow = follow_grid_press(
        seek_after(cx),
        play_after(cx),
        video_state(cx),
        grid_press,
        line,
    );
    apply(follow, cx);
}

/// Returns whether another line has become active.
fn follow_active_line(origin: LineChangeOrigin, cx: &mut App) -> bool {
    let Some((document, line)) = active_line(cx) else {
        return false;
    };
    let id = line.id;
    let last = default_window_state::<LineFollow>(cx);
    let same_document = last.document.replace(document) == Some(document);
    let Some(seen) = last.line.replace(line.clone()).filter(|_| same_document) else {
        return false;
    };
    if seen.id == id {
        if seen != line {
            follow_edited(id, cx);
        }
        return false;
    }
    if !origin.auto_play || origin.grid_click {
        let left_edited = with_session(cx, |session, _| {
            Some(**session.document().line(seen.id)? != seen)
        });
        if left_edited == Some(true) {
            follow_edited(seen.id, cx);
        }
    }
    follow_shown(true, origin, cx);
    true
}

fn follow_shown(row_changed: bool, origin: LineChangeOrigin, cx: &mut App) {
    let Some(line) = with_session(cx, |session, cx| {
        followed_line(session, session.selection().active?, cx)
    }) else {
        return;
    };
    let follow = follow_shown_line(
        seek_after(cx),
        play_after(cx),
        video_state(cx),
        row_changed,
        origin.grid_click,
        origin.auto_play,
        has_audio(cx),
        line,
    );
    apply(follow, cx);
}

fn follow_edited(line: LineId, cx: &mut App) {
    let Some(line) = with_session(cx, |session, cx| followed_line(session, line, cx)) else {
        return;
    };
    let visual_tool = cx
        .try_global::<VisualToolsHandle>()
        .is_some_and(|tools| tools.0.read(cx).active_family() != Family::Crosshair);
    apply(
        follow_edit(seek_after(cx), video_state(cx), visual_tool, line),
        cx,
    );
}

fn apply(follow: VideoFollow, cx: &mut App) {
    if follow == VideoFollow::default() {
        return;
    }
    if let Some(panel) = window_video_panel(cx) {
        let followed = main_window(cx).is_some_and(|window| {
            window
                .update(cx, |_, window, cx| {
                    panel.update(cx, |panel, cx| panel.follow(&follow, Some(window), cx));
                })
                .is_ok()
        });
        if !followed {
            panel.update(cx, |panel, cx| panel.follow(&follow, None, cx));
        }
    }
    if let Some(panel) = window_audio_panel(cx) {
        panel.update(cx, |panel, cx| {
            if let Some(to_end) = follow.audio_update {
                panel.scroll_to_line(to_end, cx);
            }
            if follow.play_audio {
                panel.play_shown_line(cx);
            }
        });
    }
}

fn with_session<R>(cx: &App, read: impl FnOnce(&DocumentSession, &App) -> Option<R>) -> Option<R> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let document = workspace.active_in(media_window(cx))?;
    read(workspace.session(document, cx)?, cx)
}

fn line_now(session: &DocumentSession, id: LineId) -> Option<Line> {
    session
        .draft_record()
        .filter(|draft| draft.id == id)
        .or_else(|| session.document().line(id).map(|line| (**line).clone()))
}

fn active_line(cx: &App) -> Option<(DocumentId, Line)> {
    let document = cx
        .try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_in(media_window(cx))?;
    let line = with_session(cx, |session, _| {
        line_now(session, session.selection().active?)
    })?;
    Some((document, line))
}

fn followed_line(session: &DocumentSession, id: LineId, cx: &App) -> Option<FollowedLine> {
    let line = line_now(session, id)?;
    let shown = grid_action_lines(cx);
    let next = session
        .document()
        .lines()
        .skip_while(|line| line.id != id)
        .skip(1)
        .find(|line| shown.as_ref().is_none_or(|shown| shown.contains(&line.id)));
    let ms = |line: &Line, end: bool| {
        let time = if end {
            line.end.value
        } else {
            line.start.value
        };
        i32::try_from(time.microseconds() / 1_000).unwrap_or(i32::MAX)
    };
    Some(FollowedLine {
        start_ms: ms(&line, false),
        end_ms: ms(&line, true),
        next_start_ms: ms(next.map_or(&line, |next| &**next), false),
    })
}

/// The start of the active line of a document that is saved in a file, when a video is to open there.
pub(crate) fn line_to_open_video_at(cx: &App) -> Option<i64> {
    if !setting_on(ids::VIDEO_OPEN_AT_ACTIVE_LINE, cx) {
        return None;
    }
    let (document, line) = active_line(cx)?;
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    workspace
        .destination(document)
        .filter(|path| !path.as_os_str().is_empty())?;
    Some(line.start.value.microseconds() / 1_000)
}

fn setting_on(id: &str, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|settings| settings.0.read(cx).boolean(id, WindowId(0)))
}

fn setting_number(id: &str, cx: &App) -> i64 {
    cx.try_global::<SettingsHandle>()
        .map_or(0, |settings| settings.0.read(cx).integer(id, WindowId(0)))
}

fn seek_after(cx: &App) -> SeekAfter {
    match setting_number(ids::VIDEO_MOVE_TO_ACTIVE_LINE, cx) {
        1 => SeekAfter::EveryLineChange,
        2 => SeekAfter::ClickOrEditWhenPaused,
        3 => SeekAfter::ClickOrEdit,
        4 => SeekAfter::EditWhenPaused,
        5 => SeekAfter::Edit,
        _ => SeekAfter::DoubleClick,
    }
}

fn play_after(cx: &App) -> PlayAfter {
    match setting_number(ids::VIDEO_PLAY_AFTER_SELECTION, cx) {
        1 => PlayAfter::AudioToEnd,
        2 => PlayAfter::VideoToEnd,
        3 => PlayAfter::VideoToNextStart,
        _ => PlayAfter::Nothing,
    }
}

fn video_state(cx: &App) -> VideoState {
    match window_video_panel(cx) {
        Some(panel) if panel.read(cx).has_video(cx) => {
            let panel = panel.read(cx);
            if panel.is_playing() {
                VideoState::Playing
            } else if panel.is_stopped() {
                VideoState::Stopped
            } else {
                VideoState::Paused
            }
        }
        _ => VideoState::None,
    }
}

fn has_audio(cx: &App) -> bool {
    window_state::<AppAudioHandle>(cx).is_some_and(|audio| audio.path.is_some())
}
