use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{App, BorrowAppContext as _, Global, SharedString, Window};
use hikari_audio_panel::active_audio_panel;
use hikari_panel_video::active_video_panel;
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole, FileDialogService,
    FileFilter, I18nHandle, LastDirMemory, MediaSessionHandle, OpenFileRequest, audio_filters,
    keyframes_filters, video_filters,
};
use hikari_video::sources::{NextFileStep, NextFileWalker};
use serde_json::{Value, json};

use crate::audio_wiring::{AppAudioHandle, main_dock, open_audio_file_in_background};
use crate::video_wiring::{LiveVideoHandle, open_video_file};

#[derive(Default)]
struct NextVideoFile(Mutex<NextFileWalker>);

impl Global for NextVideoFile {}

type Handler = fn(&Value, Option<&mut Window>, &mut App) -> Result<Value, CommandError>;

/// Registers the Video and Audio menu commands that open, reload, unload and walk media files.
pub fn register_media_commands(cx: &mut App) {
    cx.set_global(NextVideoFile::default());
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let handlers: [(&str, Handler); 14] = [
        ("GLOBAL_OPEN_VIDEO", open_video_command),
        ("GLOBAL_RELOAD_VIDEO", reload_video_command),
        ("VIDEO_DELETE_FILE", unload_video_command),
        ("VIDEO_NEXT_FILE", |_, window, cx| {
            walk_video_files(true, window, cx)
        }),
        ("VIDEO_PREVIOUS_FILE", |_, window, cx| {
            walk_video_files(false, window, cx)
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
    });
}

fn live_video(cx: &App) -> Option<Arc<crate::video_source::LiveVideoFrameSource>> {
    cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0))
}

fn current_video_path(cx: &App) -> Option<PathBuf> {
    live_video(cx)?.path()
}

fn open_video_path(
    path: &Path,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let dock = main_dock(cx);
    let meta = match (dock.as_ref(), window) {
        (Some(dock), Some(window)) => open_video_file(path, Some(dock), Some(window), cx),
        _ => match (dock.as_ref(), cx.active_window()) {
            (Some(dock), Some(handle)) => handle
                .update(cx, |_, window, cx| {
                    open_video_file(path, Some(dock), Some(window), cx)
                })
                .unwrap_or_else(|_| Err("main window is gone".to_owned())),
            _ => open_video_file(path, None, None, cx),
        },
    }
    .map_err(CommandError::Execution)?;
    Ok(json!({ "width": meta.width, "height": meta.height, "frame_count": meta.frame_count }))
}

fn pick_file(
    role: FileDialogRole,
    prompt_ftl: &'static str,
    filters: Vec<FileFilter>,
    cx: &mut App,
    on_pick: impl FnOnce(PathBuf, &mut App) + 'static,
) -> Result<Value, CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let initial_dir = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(role))
        .map(PathBuf::from)
        .unwrap_or_default();
    let prompt = cx
        .try_global::<I18nHandle>()
        .map(|h| SharedString::from(h.0.read(cx).get(prompt_ftl).into_owned()))
        .unwrap_or_default();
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
                on_pick(path, cx);
            }
        }),
    );
    Ok(json!({ "picker": true }))
}

fn open_video_command(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return open_video_path(Path::new(file), window, cx);
    }
    pick_file(
        FileDialogRole::Video,
        "main-window-open-video-b48333f4",
        video_filters(),
        cx,
        |path, cx| {
            if let Err(err) = open_video_path(&path, None, cx) {
                eprintln!("video open skipped: {err:?}");
            }
        },
    )
}

fn reload_video_command(
    _: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path =
        current_video_path(cx).ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    open_video_path(&path, window, cx)
}

fn unload_video_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let live = live_video(cx).ok_or_else(|| CommandError::Execution("no video source".into()))?;
    live.close(Instant::now());
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        media.update(cx, |media, cx| {
            media.update_timeline(|timeline| timeline.clear_video(), cx);
        });
    }
    if let Some(view) = active_video_panel(cx) {
        view.update(cx, |view, cx| {
            view.set_keyframes(Vec::new(), cx);
            view.stop_playback(cx);
        });
    }
    Ok(json!({ "unloaded": true }))
}

fn walk_video_files(
    next: bool,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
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
        NextFileStep::Open(path) => open_video_path(Path::new(&path), window, cx),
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
        open_audio_file_in_background(PathBuf::from(file), cx);
        return Ok(json!({ "opening": file }));
    }
    pick_file(
        FileDialogRole::Audio,
        "main-window-open-audio-3fbfe0dd",
        audio_filters(),
        cx,
        open_audio_file_in_background,
    )
}

fn audio_from_video_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path =
        current_video_path(cx).ok_or_else(|| CommandError::Execution("no video is open".into()))?;
    open_audio_file_in_background(path, cx);
    Ok(json!({ "opening": true }))
}

fn reload_audio_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path = cx
        .try_global::<AppAudioHandle>()
        .and_then(|h| h.path.clone())
        .ok_or_else(|| CommandError::Execution("no audio is open".into()))?;
    open_audio_file_in_background(path, cx);
    Ok(json!({ "opening": true }))
}

fn close_audio_command(
    _: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    crate::audio_wiring::close_audio(cx);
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

fn open_keyframes_command(
    args: &Value,
    _: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let load = |path: PathBuf, cx: &mut App| match hikari_keyframes::parse_file(&path) {
        Ok(keyframes) => apply_keyframes(keyframes, cx),
        Err(err) => eprintln!("keyframes open skipped: {}: {err}", path.display()),
    };
    if let Some(file) = args
        .get("file")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        load(PathBuf::from(file), cx);
        return Ok(json!({ "opened": file }));
    }
    pick_file(
        FileDialogRole::Keyframes,
        "main-window-open-keyframes-4d60f3c2",
        keyframes_filters(),
        cx,
        load,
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
