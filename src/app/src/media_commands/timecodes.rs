use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gpui::{App, SharedString, Window};
use hikari_document::{DocumentId, atomic_write};
use hikari_i18n::FluentArgs;
use hikari_panel_video::VideoFrameSource;
use hikari_seams::Timecodes as SeamsTimecodes;
use hikari_settings::ids;
use hikari_shell::{
    CommandError, FileDialogRole, FileFilter, SaveFileRequest, ToastLevel, picker_folder,
};
use hikari_tools::{
    AegisubFrameTimes, Timecodes, TimecodesError, TimecodesFormat, TimecodesProblem,
    TimecodesRules, parse_timecodes, timecodes_text,
};
use hikari_video::sources::is_dummy_video;
use serde_json::{Value, json};

use super::recent::{forget_recent, native_separators, remember_recent};
use super::{
    current_video_path, first_recent, folder_of, pick_file_from, pick_save_file, post_error_notice,
    post_notice, settings_list, translate, translate_args,
};
use crate::media_tabs::{document_for_media, media_path, shown_media, update_shown_media};
use crate::tab_media::{MediaFile, TabMedia, tab_media, update_tab_media};
use crate::video_wiring::live_video;
use crate::window_media::{window_audio_panel, window_session, window_video_panel};

const OPEN_TITLE_FTL: &str = "video-open-timecodes-file";
const SAVE_TITLE_FTL: &str = "video-save-timecodes-file";

fn timecodes_file(cx: &App) -> Option<PathBuf> {
    let file = &shown_media(cx)?.timecodes;
    (!file.is_empty()).then(|| PathBuf::from(file))
}

pub(super) fn has_timecodes_file(cx: &App) -> bool {
    timecodes_file(cx).is_some()
}

fn open_timecodes_times(cx: &App) -> Option<AegisubFrameTimes> {
    shown_media(cx)?.frame_times.clone()
}

pub(crate) fn active_frame_times(cx: &App) -> Option<AegisubFrameTimes> {
    open_timecodes_times(cx).or_else(|| live_video(cx).and_then(|live| live.frame_times()))
}

pub(crate) fn video_fps(cx: &App) -> Option<f64> {
    live_video(cx)?.frame_times()?;
    active_frame_times(cx).map(|times| times.fps())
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
    parse_timecodes(&text, TimecodesRules::default()).map_err(|err| parse_error_text(err, cx))
}

/// The frame times that a timecodes file gives a video, if it can be read.
pub(crate) fn timecodes_of_file(path: &Path, frame_count: i64) -> Option<SeamsTimecodes> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let codes = parse_timecodes(&text, TimecodesRules::default()).ok()?;
    let times = AegisubFrameTimes::from_timecodes(&codes);
    Some(seams_timecodes(&times, frame_count))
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
    if let Some(view) = window_video_panel(cx) {
        view.update(cx, |view, cx| {
            if view.has_video(cx) && !view.is_playing() {
                let frame = view.current_frame();
                view.seek_to_frame(frame, cx);
            } else {
                cx.notify();
            }
        });
    }
    if let Some(panel) = window_audio_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

/// Tells once when the shown video goes on after its timecodes file ends.
pub(crate) fn warn_short_timecodes(cx: &mut App) {
    let Some(frame_count) = live_video(cx)
        .and_then(|live| live.metadata())
        .map(|meta| meta.frame_count)
        .filter(|&count| count > 0)
    else {
        return;
    };
    let held = update_shown_media(cx, |media| {
        let times = media.frame_times.as_ref()?;
        std::mem::take(&mut media.timecodes_list_frames).then(|| times.held_frames())
    });
    let Some(held) = held.flatten().filter(|&held| held < frame_count) else {
        return;
    };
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

fn hold_timecodes(media: &mut TabMedia, file: String, timecodes: &Timecodes) {
    media.timecodes = file;
    media.frame_times = Some(AegisubFrameTimes::from_timecodes(timecodes));
    media.timecodes_list_frames = timecodes.format != TimecodesFormat::V1;
    media.mark_dropped(MediaFile::Timecodes, false);
}

/// Reads the timecodes file `document`'s record names, unless its frame times are already there.
pub(crate) fn read_tab_timecodes(document: DocumentId, cx: &mut App) {
    let file = tab_media(document, cx)
        .filter(|media| media.frame_times.is_none() && !media.timecodes.is_empty())
        .map(|media| media.timecodes.clone());
    let Some(file) = file else {
        return;
    };
    match read_timecodes(Path::new(&file), cx) {
        Ok(timecodes) => update_tab_media(document, cx, |media| {
            hold_timecodes(media, file, &timecodes);
        }),
        Err(problem) => {
            update_tab_media(document, cx, |media| media.timecodes.clear());
            post_error_notice(translate(OPEN_TITLE_FTL, cx), problem, cx);
        }
    }
}

/// Times the shown video by its document's timecodes file, or by its own frame times without one.
pub(crate) fn show_tab_frame_times(cx: &mut App) {
    let Some(live) = live_video(cx) else {
        return;
    };
    let Some(meta) = live.metadata() else {
        return;
    };
    let replaced = open_timecodes_times(cx).map(|times| seams_timecodes(&times, meta.frame_count));
    live.set_replaced_timecodes(replaced.clone());
    let shown = replaced.or_else(|| live.timeline_snapshot().map(|(_, _, own, _)| own));
    if let Some(media) = window_session(cx)
        && let Some(shown) = shown
    {
        media.update(cx, |media, cx| {
            media.update_timeline(|timeline| timeline.set_timecodes(shown), cx);
        });
    }
}

pub(crate) fn open_timecodes_path(path: &Path, cx: &mut App) -> bool {
    let path = media_path(path.to_path_buf());
    let file = path.to_string_lossy().into_owned();
    let parsed = match read_timecodes(&path, cx) {
        Ok(parsed) => parsed,
        Err(problem) => {
            forget_recent(ids::RECENT_TIMECODES, &file, cx);
            post_error_notice(translate(OPEN_TITLE_FTL, cx), problem, cx);
            return false;
        }
    };
    let Some(document) = document_for_media(cx) else {
        return false;
    };
    remember_recent(ids::RECENT_TIMECODES, &file, cx);
    update_tab_media(document, cx, |media| {
        hold_timecodes(media, native_separators(&file), &parsed);
    });
    show_tab_frame_times(cx);
    warn_short_timecodes(cx);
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
    let times = active_frame_times(cx);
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
    update_shown_media(cx, |media| {
        media.timecodes.clear();
        media.frame_times = None;
        media.mark_dropped(MediaFile::Timecodes, true);
    });
    show_tab_frame_times(cx);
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

    #[gpui::test]
    fn timecodes_files_of_mkvmerge_and_aegisub_open(cx: &mut gpui::TestAppContext) {
        let path =
            std::env::temp_dir().join(format!("hikari-timecodes-{}.txt", std::process::id()));
        for (text, starts_ms) in [
            ("# timestamp format v1\nassume 25\n1,1,50\n", [0, 40, 60]),
            ("# timestamp format v2\n0\n41.7\n83.4\n", [0, 42, 83]),
            ("# timestamp format v4\n0\n80\n40\n", [0, 40, 80]),
            (
                "# timecode format v2\n0\n41.7\n\n# end\n83.4\n",
                [0, 42, 83],
            ),
        ] {
            std::fs::write(&path, text).expect("written");
            let read = cx.update(|cx| read_timecodes(&path, cx));
            assert_eq!(read.map(|t| t.starts_ms), Ok(starts_ms.to_vec()), "{text}");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seams_timecodes_maps_and_extrapolates_aegisub_frame_times() {
        let parsed = parse_timecodes(
            "# timecode format v2\n100\n140\n180\n",
            TimecodesRules::default(),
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
            TimecodesRules::default(),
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
