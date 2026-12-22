use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{App, Global, SharedString, Window};
use hikari_audio_panel::active_audio_panel;
use hikari_document::atomic_write;
use hikari_i18n::FluentArgs;
use hikari_panel_video::{VideoFrameSource, active_video_panel};
use hikari_seams::Timecodes as SeamsTimecodes;
use hikari_settings::ids;
use hikari_shell::{
    CommandError, FileDialogRole, FileFilter, MediaSessionHandle, SaveFileRequest, ToastLevel,
    picker_folder,
};
use hikari_tools::{
    AegisubFrameTimes, Timecodes, TimecodesError, TimecodesFormat, TimecodesProblem,
    TimecodesRules, parse_timecodes, timecodes_text,
};
use hikari_video::sources::is_dummy_video;
use serde_json::{Value, json};

use super::recent::{forget_recent, native_separators, remember_recent};
use super::{
    current_video_path, first_recent, folder_of, live_video, pick_file_from, pick_save_file,
    post_error_notice, post_notice, settings_list, translate, translate_args,
};
use crate::project_garbage::{MediaFile, media_dropped};

const OPEN_TITLE_FTL: &str = "video-open-timecodes-file";
const SAVE_TITLE_FTL: &str = "video-save-timecodes-file";

#[derive(Default)]
struct TimecodesFile {
    path: Option<PathBuf>,
    times: Option<AegisubFrameTimes>,
}

impl Global for TimecodesFile {}

pub(super) fn init_timecodes_global(cx: &mut App) {
    cx.set_global(TimecodesFile::default());
}

pub fn timecodes_file(cx: &App) -> Option<PathBuf> {
    cx.try_global::<TimecodesFile>()?.path.clone()
}

pub(super) fn has_timecodes_file(cx: &App) -> bool {
    cx.try_global::<TimecodesFile>()
        .is_some_and(|file| file.path.is_some())
}

fn open_timecodes_times(cx: &App) -> Option<AegisubFrameTimes> {
    cx.try_global::<TimecodesFile>()?.times.clone()
}

fn timecodes_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("video-timecodes-file-txt", ["txt"]),
        FileFilter::new("video-all-files", ["*"]),
    ]
}

fn timecodes_dialog_folder(cx: &App) -> Option<PathBuf> {
    let from = timecodes_file(cx)
        .or_else(|| current_video_path(cx))
        .filter(|path| !is_dummy_video(&path.to_string_lossy()))
        .or_else(|| first_recent(ids::RECENT_TIMECODES, cx))?;
    folder_of(&from)
}

fn timecodes_picker_start(cx: &App) -> Option<PathBuf> {
    timecodes_dialog_folder(cx).or_else(|| {
        settings_list(ids::WORKSPACE_PICKER_FOLDERS, cx)
            .and_then(|rows| picker_folder(&rows, FileDialogRole::Timecodes.key()))
    })
}

fn problem_ftl(problem: TimecodesProblem) -> &'static str {
    match problem {
        TimecodesProblem::UnknownFormat => "video-unknown-timecodes-format",
        TimecodesProblem::MalformedLine => "video-malformed-timecodes-line",
        TimecodesProblem::TooFewTimes => "video-must-have-at-least-two",
        TimecodesProblem::TooManyTimes => "video-timecode-file-exceeds-the-10000000",
        TimecodesProblem::OutOfOrder => "video-timecodes-are-out-of-order",
        TimecodesProblem::AllIdentical => "video-timecodes-are-all-identical",
        TimecodesProblem::NegativeFrame => "video-cannot-specify-frame-rate-for",
        TimecodesProblem::EndBeforeStart => "video-end-frame-must-be-greater",
        TimecodesProblem::RangeTooLarge => "video-v1-timecode-range-exceeds-the",
        TimecodesProblem::FpsNotPositive => "video-fps-must-be-greater-than",
        TimecodesProblem::FpsAbove1000 => "video-fps-must-not-be-greater",
        TimecodesProblem::Overlap => "video-override-ranges-must-not-overlap",
        TimecodesProblem::TimeOutOfRange => "video-timecode-exceeds-the-supported-timestamp",
    }
}

fn parse_error_text(error: TimecodesError, cx: &App) -> SharedString {
    let problem = translate(problem_ftl(error.problem), cx);
    let located = if error.line > 0 {
        let mut args = FluentArgs::new();
        args.set("arg1", i64::from(error.line));
        args.set("arg2", problem.as_str());
        translate_args("video-line", &args, cx)
    } else {
        problem
    };
    let mut args = FluentArgs::new();
    args.set("arg1", located.as_str());
    translate_args("video-failed-to-parse-timecodes-file", &args, cx)
}

fn read_timecodes(path: &Path, cx: &App) -> Result<Timecodes, SharedString> {
    let bytes = std::fs::read(path).map_err(|_| {
        let mut args = FluentArgs::new();
        args.set("arg1", native_separators(&path.to_string_lossy()));
        translate_args("video-could-not-open-the-timecodes", &args, cx)
    })?;
    let text = String::from_utf8_lossy(&bytes);
    parse_timecodes(&text, TimecodesRules::AEGISUB).map_err(|err| parse_error_text(err, cx))
}

fn seams_timecodes(times: &AegisubFrameTimes, frame_count: i64) -> SeamsTimecodes {
    let count = frame_count.max(0);
    let pts_ms: Vec<i64> = (0..count).map(|frame| times.start_of(frame)).collect();
    let fps = times.fps();
    let default_frame_ms = if fps.is_finite() && fps > 0.0 {
        1000.0 / fps
    } else {
        0.0
    };
    SeamsTimecodes::vfr(pts_ms, default_frame_ms)
}

fn refresh_media_views(cx: &mut App) {
    if let Some(view) = active_video_panel(cx) {
        view.update(cx, |view, cx| {
            if view.has_video(cx) && !view.is_playing() {
                let frame = view.current_frame();
                view.seek_to_frame(frame, cx);
            } else {
                cx.notify();
            }
        });
    }
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

fn warn_short_timecodes(times: &AegisubFrameTimes, list_frames: bool, cx: &mut App) {
    if !list_frames {
        return;
    }
    let Some(frame_count) = live_video(cx)
        .and_then(|live| live.metadata())
        .map(|meta| meta.frame_count)
        .filter(|&count| count > 0)
    else {
        return;
    };
    let held = times.held_frames();
    if held >= frame_count {
        return;
    }
    let mut args = FluentArgs::new();
    args.set("arg1", held);
    args.set("arg2", frame_count);
    post_notice(
        ToastLevel::Warning,
        translate(OPEN_TITLE_FTL, cx),
        translate_args("video-the-timecodes-file-ends-before", &args, cx),
        cx,
    );
}

fn open_timecodes_path(path: &Path, cx: &mut App) -> bool {
    let path_str = path.to_string_lossy();
    let parsed = match read_timecodes(path, cx) {
        Ok(parsed) => parsed,
        Err(problem) => {
            forget_recent(ids::RECENT_TIMECODES, &path_str, cx);
            post_error_notice(translate(OPEN_TITLE_FTL, cx), problem, cx);
            return false;
        }
    };
    let times = AegisubFrameTimes::from_timecodes(&parsed);
    let list_frames = parsed.format != TimecodesFormat::V1;
    let stored_path = PathBuf::from(native_separators(&path_str));
    cx.set_global(TimecodesFile {
        path: Some(stored_path),
        times: Some(times.clone()),
    });
    remember_recent(ids::RECENT_TIMECODES, &path_str, cx);
    if let Some(live) = live_video(cx)
        && let Some(meta) = live.metadata()
    {
        let tc = seams_timecodes(&times, meta.frame_count);
        live.set_replaced_timecodes(Some(tc.clone()));
        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            media.update(cx, |media, cx| {
                media.update_timeline(|timeline| timeline.set_timecodes(tc), cx);
            });
        }
    }
    warn_short_timecodes(&times, list_frames, cx);
    refresh_media_views(cx);
    true
}

pub(super) fn open_timecodes_command(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let opened = open_timecodes_path(Path::new(file), cx);
        return Ok(json!({ "opened": opened }));
    }
    let start = timecodes_picker_start(cx);
    pick_file_from(
        FileDialogRole::Timecodes,
        OPEN_TITLE_FTL,
        timecodes_filters(),
        start,
        cx,
        |path, cx| {
            open_timecodes_path(&path, cx);
        },
    )
}

fn save_timecodes_to(path: &Path, cx: &mut App) -> bool {
    let times =
        open_timecodes_times(cx).or_else(|| live_video(cx).and_then(|live| live.frame_times()));
    let Some(times) = times else {
        post_error_notice(
            translate(SAVE_TITLE_FTL, cx),
            translate("video-there-are-no-frame-times", cx),
            cx,
        );
        return false;
    };
    let frame_count = live_video(cx)
        .and_then(|live| live.metadata())
        .and_then(|meta| i32::try_from(meta.frame_count).ok())
        .unwrap_or(-1);
    let text = timecodes_text(&times, frame_count);
    let path_str = path.to_string_lossy();
    if atomic_write(path, text.as_bytes(), None).is_err() {
        let mut args = FluentArgs::new();
        args.set("arg1", native_separators(&path_str));
        post_error_notice(
            translate(SAVE_TITLE_FTL, cx),
            translate_args("video-could-not-save-the-timecodes", &args, cx),
            cx,
        );
        return false;
    }
    remember_recent(ids::RECENT_TIMECODES, &path_str, cx);
    true
}

pub(super) fn save_timecodes_command(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let saved = save_timecodes_to(Path::new(file), cx);
        return Ok(json!({ "saved": saved }));
    }
    let start = timecodes_picker_start(cx);
    pick_save_file(
        SaveFileRequest {
            role: FileDialogRole::Timecodes,
            prompt_ftl: Cow::Borrowed(SAVE_TITLE_FTL),
            filters: timecodes_filters(),
            suggested_name: None,
            default_extension: None,
            initial_dir: None,
        },
        start,
        cx,
        |path, cx| {
            save_timecodes_to(&path, cx);
        },
    )
}

pub(crate) fn close_timecodes(cx: &mut App) {
    if !has_timecodes_file(cx) {
        return;
    }
    media_dropped(MediaFile::Timecodes, cx);
    cx.set_global(TimecodesFile::default());
    if let Some(live) = live_video(cx) {
        live.set_replaced_timecodes(None);
        if let Some((_, _, own_timecodes, _)) = live.timeline_snapshot()
            && let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone())
        {
            media.update(cx, |media, cx| {
                media.update_timeline(|timeline| timeline.set_timecodes(own_timecodes), cx);
            });
        }
    }
    refresh_media_views(cx);
}

pub(super) fn close_timecodes_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    close_timecodes(cx);
    Ok(json!({ "closed": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seams_timecodes_maps_and_extrapolates_aegisub_frame_times() {
        let parsed = parse_timecodes(
            "# timecode format v2\n100\n140\n180\n",
            TimecodesRules::AEGISUB,
        )
        .expect("v2");
        let times = AegisubFrameTimes::from_timecodes(&parsed);
        match seams_timecodes(&times, 5) {
            SeamsTimecodes::Vfr {
                pts_ms,
                default_frame_ms,
            } => {
                assert_eq!(pts_ms, vec![0, 40, 80, 120, 160]);
                assert!((default_frame_ms - 40.0).abs() < 1e-6);
            }
            other => panic!("expected VFR timecodes, got {other:?}"),
        }

        let v1 = parse_timecodes(
            "# timecode format v1\nAssume 25\n0,1,50\n",
            TimecodesRules::AEGISUB,
        )
        .expect("v1");
        let v1_times = AegisubFrameTimes::from_timecodes(&v1);
        match seams_timecodes(&v1_times, 4) {
            SeamsTimecodes::Vfr {
                pts_ms,
                default_frame_ms,
            } => {
                assert_eq!(pts_ms, vec![0, 20, 40, 80]);
                assert!((default_frame_ms - 40.0).abs() < 1e-6);
            }
            other => panic!("expected VFR timecodes, got {other:?}"),
        }

        assert_eq!(seams_timecodes(&times, 0), SeamsTimecodes::None);
    }
}
