use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{App, BorrowAppContext as _, Global, SharedString, Window};
use hikari_audio_core::{AudioBox, DisplayAudio, SaveAudioError, save_selected_audio_wav};
use hikari_audio_panel::active_audio_panel;
use hikari_document::{DocumentSession, Selection, atomic_write};
use hikari_i18n::FluentArgs;
use hikari_panel_video::{active_video_panel, video_loaded};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, I18nHandle, LastDirMemory, MediaSessionHandle, Need,
    OpenFileRequest, SaveFileRequest, SettingsHandle, ToastHandle, ToastLevel, WorkspaceHandle,
    audio_filters, keyframes_filters, picker_folder, video_filters, with_picker_folder,
};
use hikari_subtitle::{LineId, LineVisibility};
use hikari_tools::center_times_in_frames;
use hikari_tools::subtitle_boundary::{
    LineFrames, next_boundary_in_line, previous_boundary_in_line,
};
use hikari_video::sources::{NextFileStep, NextFileWalker, is_dummy_video};
use hikari_video::timing::{
    FrameShift, LegacyTimebase, legacy_insert_time_from_video, set_times_from_video,
    shift_frames_to_video,
};
use serde_json::{Value, json};

mod audio_video;
mod recent;
mod timecodes;

pub(crate) use recent::remember_recent;
pub(crate) use timecodes::{
    active_frame_times, close_timecodes, open_timecodes_path, read_tab_timecodes,
    show_tab_frame_times, warn_short_timecodes,
};

use crate::audio_wiring::{AppAudioHandle, open_audio_file_in_background};
use crate::media_tabs::{
    audio_asked, audio_closed_by_user, audio_of_video, keep_keyframes_for_next_video, media_path,
    seek_shown_video, shown_media, update_shown_media, video_is_shown,
};
use crate::tab_media::MediaFile;
use crate::video_open::{
    VideoAudio, cancel_video_open, close_shown_video, open_video, open_video_then,
    register_video_open_commands,
};
use crate::video_wiring::LiveVideoHandle;

#[derive(Default)]
struct NextVideoFile(Mutex<NextFileWalker>);

impl Global for NextVideoFile {}

type Handler = fn(&Value, Option<&mut Window>, &mut App) -> Result<Value, CommandError>;

/// Registers the Video and Audio menu commands that open, reload, unload and walk media files.
pub fn register_media_commands(cx: &mut App) {
    cx.set_global(NextVideoFile::default());
    crate::media_tabs::install_media_tabs(cx);
    crate::video_follow::install_video_follow(cx);
    crate::project_garbage::install_project_garbage(cx);
    crate::media_association::install_media_association(cx);
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    register_video_open_commands(cx);
    let handlers: [(&str, Handler); 14] = [
        ("GLOBAL_OPEN_VIDEO", open_video_command),
        ("GLOBAL_RELOAD_VIDEO", reload_video_command),
        ("VIDEO_DELETE_FILE", unload_video_command),
        ("VIDEO_NEXT_FILE", |_, _, cx| walk_video_files(true, cx)),
        ("VIDEO_PREVIOUS_FILE", |_, _, cx| {
            walk_video_files(false, cx)
        }),
        ("GLOBAL_OPEN_AUDIO", open_audio_command),
        ("GLOBAL_AUDIO_FROM_VIDEO", audio_from_video_command),
        ("GLOBAL_RELOAD_AUDIO", reload_audio_command),
        ("GLOBAL_CLOSE_AUDIO", close_audio_command),
        ("GLOBAL_OPEN_KEYFRAMES", open_keyframes_command),
        ("GLOBAL_CLOSE_KEYFRAMES", close_keyframes_command),
        ("GLOBAL_GO_TO_NEXT_KEYFRAME", |_, _, cx| {
            step_keyframe(true, cx)
        }),
        ("GLOBAL_GO_TO_PREVIOUS_KEYFRAME", |_, _, cx| {
            step_keyframe(false, cx)
        }),
        ("GLOBAL_SET_VIDEO_AT_START_TIME", |_, _, cx| {
            seek_to_line(true, cx)
        }),
    ];
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for (id, handler) in handlers {
            reg.register_handler(id, handler);
        }
        reg.register_handler("GLOBAL_SET_VIDEO_AT_END_TIME", |_, _, cx| {
            seek_to_line(false, cx)
        });
        let timing: [(&str, Handler); 10] = [
            ("GLOBAL_SELECT_FROM_VIDEO", |_, _, cx| {
                let selected = crate::video_wiring::select_line_from_video(cx);
                Ok(json!({ "selected": selected }))
            }),
            ("GLOBAL_SET_START_TIME", |_, _, cx| {
                set_time_from_video(false, cx)
            }),
            ("GLOBAL_SET_END_TIME", |_, _, cx| {
                set_time_from_video(true, cx)
            }),
            ("GLOBAL_SHIFT_FRAMES_TO_VIDEO_START", |_, _, cx| {
                shift_frames(false, false, cx)
            }),
            ("GLOBAL_SHIFT_FRAMES_TO_VIDEO_END", |_, _, cx| {
                shift_frames(true, false, cx)
            }),
            (
                "GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_START",
                |_, _, cx| shift_frames(false, true, cx),
            ),
            ("GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_END", |_, _, cx| {
                shift_frames(true, true, cx)
            }),
            ("GLOBAL_CENTER_TIMES_IN_FRAMES", |_, _, cx| centre_times(cx)),
            ("GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY", |_, _, cx| {
                step_subtitle_boundary(false, cx)
            }),
            ("GLOBAL_NEXT_SUBTITLE_BOUNDARY", |_, _, cx| {
                step_subtitle_boundary(true, cx)
            }),
        ];
        for (id, handler) in timing {
            reg.register_handler(id, handler);
        }
        for id in [
            "GLOBAL_OPEN_KEYFRAMES",
            "GLOBAL_GO_TO_NEXT_KEYFRAME",
            "GLOBAL_GO_TO_PREVIOUS_KEYFRAME",
            "GLOBAL_SET_VIDEO_AT_START_TIME",
            "GLOBAL_SET_VIDEO_AT_END_TIME",
            "GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY",
            "GLOBAL_NEXT_SUBTITLE_BOUNDARY",
            "VIDEO_DELETE_FILE",
            "GLOBAL_AUDIO_FROM_VIDEO",
            "GLOBAL_SAVE_KEYFRAMES",
        ] {
            reg.set_availability(id, |cx| enabled_if(video_loaded(cx)));
        }
        for id in [
            "GLOBAL_SELECT_FROM_VIDEO",
            "GLOBAL_SET_START_TIME",
            "GLOBAL_SET_END_TIME",
            "GLOBAL_SHIFT_FRAMES_TO_VIDEO_START",
            "GLOBAL_SHIFT_FRAMES_TO_VIDEO_END",
            "GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_START",
            "GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_END",
            "GLOBAL_CENTER_TIMES_IN_FRAMES",
        ] {
            reg.set_availability(id, |cx| {
                enabled_if(video_loaded(cx) && has_editing_target(cx))
            });
        }
        reg.set_availability("GLOBAL_RELOAD_VIDEO", |cx| {
            let is_file =
                current_video_path(cx).is_some_and(|path| !is_dummy_video(&path.to_string_lossy()));
            enabled_if(video_loaded(cx) && is_file)
        });
        reg.set_needs("GLOBAL_CLOSE_AUDIO", &[Need::Audio]);
        reg.set_availability("GLOBAL_RELOAD_AUDIO", |cx| {
            enabled_if(
                open_audio_path(cx)
                    .is_some_and(|path| !AudioBox::is_dummy_name(&path.to_string_lossy())),
            )
        });
        reg.register_handler("GLOBAL_SAVE_KEYFRAMES", |_, _, cx| {
            save_keyframes_command(cx)
        });
        audio_video::register(reg);
        reg.register_handler("GLOBAL_SAVE_SELECTED_AUDIO", |_, _, cx| {
            save_selected_audio_command(cx)
        });
        reg.set_availability("GLOBAL_SAVE_SELECTED_AUDIO", |cx| {
            enabled_if(
                loaded_audio(cx).is_some()
                    && active_session(cx).is_some_and(|s| !s.selection().selected.is_empty()),
            )
        });
        reg.set_availability("GLOBAL_CLOSE_KEYFRAMES", |cx| {
            enabled_if(shown_media(cx).is_some_and(|media| !media.keyframes.is_empty()))
        });
        reg.register_handler("GLOBAL_OPEN_TIMECODES", timecodes::open_timecodes_command);
        reg.register_handler("GLOBAL_SAVE_TIMECODES", timecodes::save_timecodes_command);
        reg.register_handler("GLOBAL_CLOSE_TIMECODES", timecodes::close_timecodes_command);
        reg.set_availability("GLOBAL_SAVE_TIMECODES", |cx| {
            enabled_if(video_loaded(cx) || timecodes::has_timecodes_file(cx))
        });
        reg.set_availability("GLOBAL_CLOSE_TIMECODES", |cx| {
            enabled_if(timecodes::has_timecodes_file(cx))
        });
    });
}

fn enabled_if(enabled: bool) -> CommandAvailability {
    if enabled {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

fn has_editing_target(cx: &App) -> bool {
    active_session(cx).is_some()
}

fn write_active_session<R>(
    cx: &mut App,
    f: impl FnOnce(&mut DocumentSession) -> R,
) -> Result<R, CommandError> {
    let entity = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_session_entity())
        .ok_or_else(|| CommandError::Execution("no subtitle document".into()))?;
    Ok(entity.update(cx, |entity, cx| entity.update_session(cx, f)))
}

fn active_session(cx: &App) -> Option<&DocumentSession> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session(cx)
}

fn loaded_audio(cx: &App) -> Option<Arc<DisplayAudio>> {
    cx.try_global::<AppAudioHandle>()?
        .shared
        .audio
        .lock()
        .ok()?
        .clone()
}

const AUDIO_CLIP_ROLE: FileDialogRole = FileDialogRole::Custom("audioClip");
const SAVE_AUDIO_TITLE_FTL: &str = "audio-save-audio-of-selected-lines";

fn save_selected_audio_command(cx: &mut App) -> Result<Value, CommandError> {
    let start = audio_dialog_folder(cx).or_else(|| {
        settings_list(ids::WORKSPACE_PICKER_FOLDERS, cx)
            .and_then(|rows| picker_folder(&rows, AUDIO_CLIP_ROLE.key()))
    });
    pick_save_file(
        SaveFileRequest {
            role: AUDIO_CLIP_ROLE,
            prompt_ftl: Cow::Borrowed(SAVE_AUDIO_TITLE_FTL),
            filters: vec![FileFilter::new("audio-wav-audio-wav", ["wav"])],
            suggested_name: None,
            default_extension: Some("wav".into()),
            initial_dir: None,
        },
        start,
        cx,
        |path, cx| save_selected_audio_to(&path, cx),
    )
}

fn save_selected_audio_to(path: &Path, cx: &mut App) {
    let audio = loaded_audio(cx);
    let saved = active_session(cx).map_or(Err(SaveAudioError::NoAudioOrSelection), |session| {
        save_selected_audio_wav(session, audio.as_deref(), path)
    });
    let problem_ftl = match saved {
        Ok(()) => return,
        Err(SaveAudioError::NoAudioOrSelection) => "audio-open-audio-and-select-lines",
        Err(SaveAudioError::StillLoading) => "audio-the-audio-is-still-loading",
        Err(SaveAudioError::TooLarge | SaveAudioError::InvalidTarget | SaveAudioError::Io(_)) => {
            "audio-the-audio-couldn-t-be"
        }
    };
    let (title, message) = (
        translate(SAVE_AUDIO_TITLE_FTL, cx),
        translate(problem_ftl, cx),
    );
    post_error_notice(title, message, cx);
}

pub(crate) fn post_notice(
    level: ToastLevel,
    title: SharedString,
    message: SharedString,
    cx: &mut App,
) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |toasts, cx| {
            toasts.push_notice(level, title, message, cx);
        });
    }
}

pub(crate) fn post_error_notice(title: SharedString, message: SharedString, cx: &mut App) {
    post_notice(ToastLevel::Error, title, message, cx);
}

fn audio_dialog_folder(cx: &App) -> Option<PathBuf> {
    let video = current_video_path(cx).or_else(|| first_recent(ids::RECENT_VIDEO, cx))?;
    if is_dummy_video(&video.to_string_lossy()) {
        return None;
    }
    folder_of(&video)
}

fn keyframes_dialog_folder(cx: &App) -> Option<PathBuf> {
    let video = current_video_path(cx).filter(|v| !is_dummy_video(&v.to_string_lossy()));
    folder_of(&video.or_else(|| first_recent(ids::RECENT_KEYFRAMES, cx))?)
}

pub(super) fn first_recent(id: &str, cx: &App) -> Option<PathBuf> {
    settings_list(id, cx)?.into_iter().next().map(PathBuf::from)
}

pub(super) fn folder_of(file: &Path) -> Option<PathBuf> {
    std::path::absolute(file).ok()?.parent().map(PathBuf::from)
}

fn save_keyframes_command(cx: &mut App) -> Result<Value, CommandError> {
    let start = keyframes_dialog_folder(cx).or_else(|| {
        settings_list(ids::WORKSPACE_PICKER_FOLDERS, cx)
            .and_then(|rows| picker_folder(&rows, FileDialogRole::Keyframes.key()))
    });
    pick_save_file(
        SaveFileRequest {
            role: FileDialogRole::Keyframes,
            prompt_ftl: Cow::Borrowed("video-save-keyframes-file"),
            filters: vec![
                FileFilter::new("video-keyframes-file-txt", ["txt"]),
                FileFilter::new("video-all-files", ["*"]),
            ],
            suggested_name: None,
            default_extension: Some("txt".into()),
            initial_dir: None,
        },
        start,
        cx,
        |path, cx| {
            let frames: Vec<i64> = cx
                .try_global::<MediaSessionHandle>()
                .map(|media| {
                    let keyframes = media.0.read(cx).timeline().keyframes();
                    keyframes.iter().copied().map(i64::from).collect()
                })
                .unwrap_or_default();
            let problem = if frames.is_empty() {
                Some(translate("video-there-are-no-keyframes-to", cx))
            } else {
                match atomic_write(&path, hikari_keyframes::format(&frames).as_bytes(), None) {
                    Ok(_) => {
                        remember_recent(ids::RECENT_KEYFRAMES, &path.to_string_lossy(), cx);
                        None
                    }
                    Err(_) => {
                        let mut args = FluentArgs::new();
                        args.set("arg1", path.display().to_string());
                        Some(translate_args(
                            "video-could-not-save-the-keyframes",
                            &args,
                            cx,
                        ))
                    }
                }
            };
            if let Some(problem) = problem {
                post_error_notice(translate("video-save-keyframes-file", cx), problem, cx);
            }
        },
    )
}

pub(super) fn pick_save_file(
    request: SaveFileRequest,
    start: Option<PathBuf>,
    cx: &mut App,
    on_pick: impl FnOnce(PathBuf, &mut App) + 'static,
) -> Result<Value, CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let kind = request.role.key();
    let prompt = translate(&request.prompt_ftl, cx);
    backend.save_file(
        request,
        start.unwrap_or_default(),
        prompt,
        cx,
        Box::new(move |outcome, cx| {
            if let FileDialogOutcome::Selected(paths) = outcome
                && let Some(path) = paths.into_iter().next()
            {
                remember_picker_folder(kind, &path, cx);
                on_pick(path, cx);
            }
        }),
    );
    Ok(json!({ "picker": true }))
}

pub(super) fn settings_list(id: &str, cx: &App) -> Option<Vec<String>> {
    let settings = cx.try_global::<SettingsHandle>()?;
    Some(settings.0.read(cx).list(id, WindowId(0)))
}

fn remember_picker_folder(kind: &str, file: &Path, cx: &mut App) {
    let Some(folder) = file.parent().filter(|dir| dir.is_dir()) else {
        return;
    };
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let rows = settings.list(ids::WORKSPACE_PICKER_FOLDERS, WindowId(0));
        let _ = settings.set(
            ids::WORKSPACE_PICKER_FOLDERS,
            with_picker_folder(rows, kind, folder),
            cx,
        );
    });
}

pub(crate) fn translate_args(ftl: &str, args: &FluentArgs, cx: &App) -> SharedString {
    cx.try_global::<I18nHandle>()
        .map(|h| SharedString::from(h.0.read(cx).runtime().format(ftl, args)))
        .unwrap_or_default()
}

pub(crate) fn translate(ftl: &str, cx: &App) -> SharedString {
    cx.try_global::<I18nHandle>()
        .map(|h| SharedString::from(h.0.read(cx).get(ftl).into_owned()))
        .unwrap_or_default()
}

fn timing_snapshot(cx: &App) -> Result<(LegacyTimebase, i32, i64), CommandError> {
    live_video(cx)
        .and_then(|live| live.timing_snapshot())
        .ok_or_else(|| CommandError::Execution("no video is open".into()))
}

fn set_time_from_video(end: bool, cx: &mut App) -> Result<Value, CommandError> {
    let (timebase, tell_ms, _) = timing_snapshot(cx)?;
    let offset_id = if end {
        ids::GRID_INSERT_END_OFFSET
    } else {
        ids::GRID_INSERT_START_OFFSET
    };
    let offset = cx
        .try_global::<SettingsHandle>()
        .map_or(0, |h| h.0.read(cx).integer(offset_id, WindowId(0)));
    let ms =
        legacy_insert_time_from_video(&timebase, tell_ms, !end, i32::try_from(offset).unwrap_or(0));
    let done = write_active_session(cx, |session| set_times_from_video(session, end, ms))?;
    Ok(json!({ "done": done.is_ok() }))
}

fn shift_frames(by_end: bool, following: bool, cx: &mut App) -> Result<Value, CommandError> {
    let (timebase, tell_ms, _) = timing_snapshot(cx)?;
    let shift = FrameShift {
        video_frame: timebase.frame_shown_at(tell_ms),
        by_end,
        following,
    };
    let done = write_active_session(cx, |session| {
        shift_frames_to_video(session, &timebase, shift)
    })?;
    Ok(json!({ "done": done.is_ok() }))
}

fn centre_times(cx: &mut App) -> Result<Value, CommandError> {
    let (starts, fps) = live_video(cx)
        .and_then(|live| live.timebase_parts())
        .ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    let timebase = hikari_tools::LegacyTimebase::new(starts, fps);
    let done = write_active_session(cx, |session| center_times_in_frames(session, &timebase))?;
    Ok(json!({ "done": done.is_ok() }))
}

fn active_line_ms(cx: &App) -> Option<(i64, i64)> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = ws.active_session(cx)?;
    let line = session.document().line(session.selection().active?)?;
    Some((
        line.start.value.microseconds() / 1_000,
        line.end.value.microseconds() / 1_000,
    ))
}

fn step_subtitle_boundary(forward: bool, cx: &mut App) -> Result<Value, CommandError> {
    let live = live_video(cx).ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    let view =
        active_video_panel(cx).ok_or_else(|| CommandError::Execution("no video panel".into()))?;
    let (_, _, shown) = timing_snapshot(cx)?;
    let in_line = active_line_ms(cx)
        .and_then(|(start, end)| live.line_frames(start, end))
        .and_then(|(first, last)| {
            let line = LineFrames { first, last };
            if forward {
                next_boundary_in_line(line, shown)
            } else {
                previous_boundary_in_line(line, shown)
            }
        });
    let target = match in_line {
        Some(frame) => Some(frame),
        None => {
            let moved = write_active_session(cx, |session| step_active_line(session, forward))?;
            if !moved {
                return Ok(json!({ "frame": Value::Null }));
            }
            active_line_ms(cx)
                .and_then(|(start, end)| live.line_frames(start, end))
                .map(|(first, last)| if forward { first } else { last })
        }
    };
    if let Some(frame) = target {
        view.update(cx, |view, cx| view.seek_to_frame(frame, cx));
    }
    Ok(json!({ "frame": target }))
}

fn step_active_line(session: &mut DocumentSession, forward: bool) -> bool {
    let Some(target) = shown_line_beside_active(session, forward) else {
        return false;
    };
    if !session.navigate_to(target) {
        return false;
    }
    session.set_selection(Selection::single(target));
    true
}

fn shown_line_beside_active(session: &DocumentSession, forward: bool) -> Option<LineId> {
    let active = session.selection().active?;
    let lines: Vec<_> = session.document().lines().collect();
    let mut at = lines.iter().position(|line| line.id == active)?;
    loop {
        at = if forward { at + 1 } else { at.checked_sub(1)? };
        let line = lines.get(at)?;
        if line.visibility != LineVisibility::Hidden {
            return Some(line.id);
        }
    }
}

pub(super) fn live_video(cx: &App) -> Option<Arc<crate::video_source::LiveVideoFrameSource>> {
    cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0))
}

pub(super) fn current_video_path(cx: &App) -> Option<PathBuf> {
    live_video(cx)?.path()
}

fn pick_file(
    role: FileDialogRole,
    prompt_ftl: &'static str,
    filters: Vec<FileFilter>,
    cx: &mut App,
    on_pick: impl FnOnce(PathBuf, &mut App) + 'static,
) -> Result<Value, CommandError> {
    pick_file_from(role, prompt_ftl, filters, None, cx, on_pick)
}

pub(super) fn pick_file_from(
    role: FileDialogRole,
    prompt_ftl: &'static str,
    filters: Vec<FileFilter>,
    start: Option<PathBuf>,
    cx: &mut App,
    on_pick: impl FnOnce(PathBuf, &mut App) + 'static,
) -> Result<Value, CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let initial_dir = start
        .or_else(|| {
            cx.try_global::<LastDirMemory>()
                .and_then(|mem| mem.directory_for(role))
                .map(PathBuf::from)
        })
        .unwrap_or_default();
    let kind = role.key();
    let prompt = translate(prompt_ftl, cx);
    let request = OpenFileRequest {
        role,
        prompt_ftl: Cow::Borrowed(prompt_ftl),
        filters,
        multiple: false,
        initial_dir: None,
    };
    backend.open_files(
        request,
        initial_dir,
        prompt,
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            if let Some(path) = paths.into_iter().next() {
                if cx.has_global::<LastDirMemory>() {
                    cx.update_global::<LastDirMemory, _>(|mem, _| {
                        mem.remember_chosen(role, &path, false);
                    });
                }
                remember_picker_folder(kind, &path, cx);
                on_pick(path, cx);
            }
        }),
    );
    Ok(json!({ "picker": true }))
}

fn open_video_command(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        open_video(PathBuf::from(file), cx);
        return Ok(json!({ "opening": file }));
    }
    pick_file(
        FileDialogRole::Video,
        "main-window-open-video-b48333f4",
        video_filters(),
        cx,
        open_video,
    )
}

fn reload_video_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path =
        current_video_path(cx).ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    let frame = active_video_panel(cx).map(|panel| panel.read(cx).current_frame());
    let back_to_frame = move |cx: &mut App| {
        if let Some(frame) = frame {
            seek_shown_video(frame, cx);
        }
    };
    let opening = path.to_string_lossy().into_owned();
    open_video_then(path, VideoAudio::Own, move |_, cx| back_to_frame(cx), cx);
    Ok(json!({ "opening": opening }))
}

fn unload_video_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    cancel_video_open(cx);
    close_shown_video(cx);
    update_shown_media(cx, |media| {
        let had_video = !media.video.is_empty();
        media.set_video(String::new());
        media.keyframes.clear();
        media.mark_dropped(MediaFile::Video, had_video);
    });
    Ok(json!({ "unloaded": true }))
}

fn walk_video_files(next: bool, cx: &mut App) -> Result<Value, CommandError> {
    let current =
        current_video_path(cx).ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    let listing = current
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .map(|e| e.path().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        });
    let step = {
        let walker = &cx.global::<NextVideoFile>().0;
        let mut walker = walker.lock().unwrap_or_else(|e| e.into_inner());
        walker.step(listing, &current.to_string_lossy(), next)
    };
    match step {
        NextFileStep::Open(path) => {
            open_video(PathBuf::from(&path), cx);
            Ok(json!({ "opening": path }))
        }
        NextFileStep::Restart => {
            if let Some(view) = active_video_panel(cx) {
                view.update(cx, |view, cx| view.seek_to_frame(0, cx));
            }
            Ok(json!({ "restarted": true }))
        }
    }
}

fn open_audio_command(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        open_audio(PathBuf::from(file), cx);
        return Ok(json!({ "opening": file }));
    }
    pick_file(
        FileDialogRole::Audio,
        "main-window-open-audio-3fbfe0dd",
        audio_filters(),
        cx,
        open_audio,
    )
}

pub(crate) fn open_audio(path: PathBuf, cx: &mut App) {
    let path = media_path(path);
    audio_asked(&path, cx);
    open_audio_file_in_background(path, cx);
}

fn audio_from_video_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path =
        current_video_path(cx).ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    open_audio(PathBuf::from(audio_of_video(&path.to_string_lossy())), cx);
    update_shown_media(cx, |media| media.audio_from_video = true);
    Ok(json!({ "opening": true }))
}

fn open_audio_path(cx: &App) -> Option<PathBuf> {
    cx.try_global::<AppAudioHandle>()?.path.clone()
}

fn reload_audio_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path =
        open_audio_path(cx).ok_or_else(|| CommandError::Execution("no audio is open".into()))?;
    open_audio_file_in_background(path, cx);
    Ok(json!({ "opening": true }))
}

fn close_audio_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    crate::audio_wiring::close_audio(cx);
    audio_closed_by_user(cx);
    Ok(json!({ "closed": true }))
}

fn apply_keyframes(keyframes: Vec<i32>, cx: &mut App) {
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        let kfs = keyframes.clone();
        media.update(cx, |media, cx| {
            media.update_timeline(|timeline| timeline.set_keyframes(kfs), cx);
        });
    }
    if let Some(view) = active_video_panel(cx) {
        let frames = keyframes.iter().map(|&k| i64::from(k)).collect();
        view.update(cx, |view, cx| view.set_keyframes(frames, cx));
    }
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

fn load_keyframes_file(path: &Path, cx: &mut App) -> Result<(), String> {
    let path = media_path(path.to_path_buf());
    let read = read_keyframes_file(&path, cx);
    remember_recent(ids::RECENT_KEYFRAMES, &path.to_string_lossy(), cx);
    read
}

fn read_keyframes_file(path: &Path, cx: &mut App) -> Result<(), String> {
    let keyframes = hikari_keyframes::parse_file(path).map_err(|err| err.to_string())?;
    apply_keyframes(keyframes, cx);
    keep_keyframes_file(path, cx);
    Ok(())
}

fn keep_keyframes_file(path: &Path, cx: &mut App) {
    if !video_is_shown(cx) {
        keep_keyframes_for_next_video(cx);
    }
    let file = path.to_string_lossy().into_owned();
    update_shown_media(cx, |media| {
        media.keyframes = file;
        media.mark_dropped(MediaFile::Keyframes, false);
    });
}

/// Opens a keyframes file that was dropped or sent to the app. With neither video nor audio
/// open, it waits for the next video.
pub(crate) fn open_dropped_keyframes(path: PathBuf, cx: &mut App) {
    let path = media_path(path);
    if !video_is_shown(cx) && loaded_audio(cx).is_none() {
        keep_keyframes_file(&path, cx);
    } else if read_keyframes_file(&path, cx).is_err() {
        tell_invalid_keyframes(ToastLevel::Error, cx);
    }
}

pub(crate) fn open_keyframes(path: PathBuf, cx: &mut App) {
    if load_keyframes_file(&path, cx).is_err() {
        tell_invalid_keyframes(ToastLevel::Warning, cx);
    }
}

/// Shows the keyframes file of the shown document instead of its video's own keyframes.
pub(crate) fn show_tab_keyframes(cx: &mut App) {
    let file = shown_media(cx).map(|media| media.keyframes.clone());
    let Some(file) = file.filter(|file| !file.is_empty()) else {
        return;
    };
    match hikari_keyframes::parse_file(Path::new(&file)) {
        Ok(keyframes) => apply_keyframes(keyframes, cx),
        Err(_) => tell_invalid_keyframes(ToastLevel::Warning, cx),
    }
}

fn tell_invalid_keyframes(level: ToastLevel, cx: &mut App) {
    let title = translate("main-window-open-keyframes-34f85b9c", cx);
    let problem = translate("video-invalid-keyframes-format", cx);
    post_notice(level, title, problem, cx);
}

/// Why [`replace_keyframes`] kept the old keyframes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ReplaceKeyframesError {
    NoVideo,
    NotWritten,
    NotOpened(String),
}

/// Replaces the open video's keyframes. With `file`, writes them there first and opens that file.
#[allow(dead_code)]
pub fn replace_keyframes(
    frames: &[i32],
    file: Option<&Path>,
    cx: &mut App,
) -> Result<(), ReplaceKeyframesError> {
    if live_video(cx)
        .and_then(|live| live.timeline_snapshot())
        .is_none()
    {
        return Err(ReplaceKeyframesError::NoVideo);
    }
    let Some(path) = file else {
        update_shown_media(cx, |media| media.keyframes.clear());
        apply_keyframes(frames.to_vec(), cx);
        return Ok(());
    };
    let rows: Vec<i64> = frames.iter().copied().map(i64::from).collect();
    atomic_write(path, hikari_keyframes::format(&rows).as_bytes(), None)
        .map_err(|_| ReplaceKeyframesError::NotWritten)?;
    load_keyframes_file(path, cx).map_err(ReplaceKeyframesError::NotOpened)
}

fn open_keyframes_command(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        open_keyframes(PathBuf::from(file), cx);
        return Ok(json!({ "opened": file }));
    }
    pick_file(
        FileDialogRole::Keyframes,
        "main-window-open-keyframes-4d60f3c2",
        keyframes_filters(),
        cx,
        open_keyframes,
    )
}

fn close_keyframes_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let own = live_video(cx)
        .and_then(|live| live.timeline_snapshot())
        .map(|(_, _, _, keyframes)| keyframes)
        .unwrap_or_default();
    apply_keyframes(own, cx);
    update_shown_media(cx, |media| {
        let had_file = !media.keyframes.is_empty();
        media.keyframes.clear();
        media.mark_dropped(MediaFile::Keyframes, had_file);
    });
    Ok(json!({ "closed": true }))
}

fn step_keyframe(next: bool, cx: &mut App) -> Result<Value, CommandError> {
    let view =
        active_video_panel(cx).ok_or_else(|| CommandError::Execution("no video panel".into()))?;
    let frame = view.update(cx, |view, cx| {
        let target = view.adjacent_keyframe(next);
        if let Some(target) = target {
            view.seek_to_frame(target, cx);
        }
        target
    });
    Ok(json!({ "frame": frame }))
}

fn seek_to_line(start: bool, cx: &mut App) -> Result<Value, CommandError> {
    let view =
        active_video_panel(cx).ok_or_else(|| CommandError::Execution("no video panel".into()))?;
    let moved = view.update(cx, |view, cx| view.seek_to_active_line(start, cx));
    Ok(json!({ "moved": moved }))
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;

    use super::*;

    #[test]
    fn stepping_to_another_line_skips_hidden_ones() {
        let event =
            |name: &str| format!("Dialogue: 0,0:00:01.00,0:00:02.00,Default,{name},0,0,0,,\n");
        let ass = format!(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{}{}{}{}",
            event(""),
            event("[hidden]"),
            event(""),
            event("[hidden]"),
        );
        let document = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
        let lines: Vec<_> = document.lines().map(|line| line.id).collect();
        let mut session = DocumentSession::new(document, false);
        session.set_selection(Selection::single(lines[0]));

        assert!(step_active_line(&mut session, true));
        assert_eq!(*session.selection(), Selection::single(lines[2]));
        assert!(!step_active_line(&mut session, true));
        assert!(step_active_line(&mut session, false));
        assert_eq!(*session.selection(), Selection::single(lines[0]));
    }
}
