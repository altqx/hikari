use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, BorrowAppContext as _, SharedString};
use hikari_i18n::FluentArgs;
use hikari_panel_video::{CANCEL_VIDEO_OPEN_COMMAND, VideoIndexing, VideoSourceMeta};
use hikari_settings::WindowId;
use hikari_shell::{CommandRegistry, ToastLevel, set_window_value};
use hikari_video::frame::{VideoDecodeError, VideoDecoder, VideoOpenStage};
use hikari_video::sources::{DummyVideoDecoder, is_dummy_video};
use serde_json::{Value, json};

use crate::audio_wiring::main_dock;
use crate::media_association::withdraw_offer;
use crate::media_commands::next_file::withdraw_walk_question;
use crate::media_commands::{close_timecodes, post_notice, translate, translate_args};
use crate::media_tabs::{asked_video_not_shown, media_path, video_asked};
use crate::video_wiring::{ensure_video_panel_visible, live_video, show_opened_video};
use crate::window_media::{
    default_window_state, for_window, main_window, media_window, window_session, window_video_panel,
};

/// The audio an opened video comes with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoAudio {
    Own,
    KeepLoaded,
}

/// Whether the user is opening a video, or its tab is being shown again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenedFor {
    User,
    Tab,
}

struct OpeningVideo {
    stop: Arc<AtomicBool>,
    indexing: VideoIndexing,
    opened_for: OpenedFor,
}

impl Drop for OpeningVideo {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct VideoOpening {
    request: u64,
    current: Option<OpeningVideo>,
}

#[derive(Default)]
struct FirstVideoFullScreen(bool);

/// The next video shown in `window` goes to full screen with the typesetting tools.
pub(crate) fn full_screen_on_first_video(window: WindowId, cx: &mut App) {
    set_window_value(window, FirstVideoFullScreen(true), cx);
}

fn enter_full_screen_once(cx: &mut App) {
    let FirstVideoFullScreen(due) = std::mem::take(default_window_state(cx));
    let Some(main) = main_window(cx).filter(|_| due) else {
        return;
    };
    let command = "GLOBAL_FULL_SCREEN_TYPESETTING";
    let entered = main.update(cx, |_, window, cx| {
        CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx)
    });
    if let Ok(Err(error)) = entered {
        eprintln!("{command}: {error}");
    }
}

pub fn register_video_open_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(CANCEL_VIDEO_OPEN_COMMAND, |_, _, cx| {
            if cancel_video_open(cx) == Some(OpenedFor::User) {
                asked_video_not_shown(cx);
            }
            Ok(json!({ "cancelled": true }))
        });
    });
}

/// Closes the shown video and opens `path` without blocking the window.
pub fn open_video(path: PathBuf, cx: &mut App) {
    open_video_then(path, VideoAudio::Own, |_, _| {}, cx);
}

/// As [`open_video`], then runs `then` once the video is shown. A later open, a cancel or a failure
/// drops it.
pub fn open_video_then(
    path: PathBuf,
    audio: VideoAudio,
    then: impl FnOnce(VideoSourceMeta, &mut App) + 'static,
    cx: &mut App,
) {
    let path = media_path(path);
    cancel_video_open(cx);
    video_asked(&path, cx);
    withdraw_offer(cx);
    close_timecodes(cx);
    close_shown_video(cx);
    show_video_panel(cx);
    start_video_open(path, audio, OpenedFor::User, then, cx);
}

/// Opens `path` in place of a video that is already closed.
pub(crate) fn start_video_open(
    path: PathBuf,
    audio: VideoAudio,
    opened_for: OpenedFor,
    then: impl FnOnce(VideoSourceMeta, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(live) = live_video(cx) else {
        return;
    };
    let window = media_window(cx);
    let stop = Arc::new(AtomicBool::new(false));
    let opening = default_window_state::<VideoOpening>(cx);
    let request = opening.request;
    let name = path.file_name().unwrap_or(path.as_os_str());
    let indexing = VideoIndexing {
        file_name: SharedString::from(name.to_string_lossy().into_owned()),
        fraction: None,
    };
    opening.current = Some(OpeningVideo {
        stop: Arc::clone(&stop),
        indexing,
        opened_for,
    });
    show_indexing(cx);

    let (report, mut reports) = mpsc::unbounded();
    let (factory, source) = (live.decoder_factory(), path.clone());
    let opened = cx.background_executor().spawn(async move {
        if is_dummy_video(&source.to_string_lossy()) {
            return DummyVideoDecoder::from_spec(&source.to_string_lossy())
                .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>);
        }
        let mut reported = None;
        factory.open_with_progress(&source, &mut |done, total| {
            let permille = (total > 0).then(|| done.clamp(0, total) * 1000 / total);
            if permille != reported {
                reported = permille;
                let _ = report.unbounded_send(permille.map(|p| p as f32 / 1000.0));
            }
            !stop.load(Ordering::Relaxed)
        })
    });
    cx.spawn(async move |cx| {
        while let Some(fraction) = reports.next().await {
            cx.update(|cx| {
                for_window(window, cx, |cx| report_progress(request, fraction, cx));
            });
        }
        let opened = opened.await;
        cx.update(|cx| {
            for_window(window, cx, |cx| {
                if !finish(request, cx) {
                    return;
                }
                let shown =
                    opened.and_then(|decoder| show_opened_video(&live, &path, decoder, audio, cx));
                match shown {
                    Ok(meta) => {
                        then(meta, cx);
                        enter_full_screen_once(cx);
                    }
                    Err(error) => {
                        if opened_for == OpenedFor::User {
                            asked_video_not_shown(cx);
                        }
                        tell_not_opened(&error, cx);
                    }
                }
            });
        });
    })
    .detach();
}

/// Stops the open that is under way, leaving no video open.
pub(crate) fn cancel_video_open(cx: &mut App) -> Option<OpenedFor> {
    let opening = default_window_state::<VideoOpening>(cx);
    opening.request += 1;
    let stopped_for = opening.current.take()?.opened_for;
    show_indexing(cx);
    Some(stopped_for)
}

fn finish(request: u64, cx: &mut App) -> bool {
    let opening = default_window_state::<VideoOpening>(cx);
    if opening.request != request {
        return false;
    }
    opening.current = None;
    show_indexing(cx);
    true
}

fn report_progress(request: u64, fraction: Option<f32>, cx: &mut App) {
    let opening = default_window_state::<VideoOpening>(cx);
    if opening.request != request {
        return;
    }
    if let Some(current) = opening.current.as_mut() {
        current.indexing.fraction = fraction;
    }
    show_indexing(cx);
}

fn show_indexing(cx: &mut App) {
    let indexing = default_window_state::<VideoOpening>(cx)
        .current
        .as_ref()
        .map(|current| current.indexing.clone());
    if let Some(panel) = window_video_panel(cx) {
        panel.update(cx, |panel, cx| panel.set_indexing(indexing, cx));
    }
}

fn show_video_panel(cx: &mut App) {
    let Some((dock, window)) = main_dock(cx).zip(main_window(cx)) else {
        return;
    };
    let shell = media_window(cx);
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            ensure_video_panel_visible(&dock, window, cx);
        });
        for_window(shell, cx, show_indexing);
    });
}

/// Closes the video that is shown. Its document keeps the record of it.
pub fn close_shown_video(cx: &mut App) {
    if let Some(live) = live_video(cx) {
        live.close(Instant::now());
        live.set_replaced_timecodes(None);
    }
    if let Some(media) = window_session(cx) {
        media.update(cx, |media, cx| {
            media.update_timeline(|timeline| timeline.clear_video(), cx);
        });
    }
    if let Some(view) = window_video_panel(cx) {
        view.update(cx, |view, cx| {
            view.set_keyframes(Vec::new(), cx);
            view.set_unavailable(None, cx);
            view.stop_playback(cx);
        });
    }
    withdraw_walk_question(cx);
}

fn tell_not_opened(error: &VideoDecodeError, cx: &mut App) {
    let with = |id: &'static str, value: String| {
        let mut args = FluentArgs::new();
        args.set("arg1", value);
        translate_args(id, &args, cx)
    };
    let reason = match error {
        VideoDecodeError::Open(VideoOpenStage::Read, _) => "video-the-file-could-not-be",
        VideoDecodeError::Open(VideoOpenStage::NoVideoTrack, _) => "video-the-file-has-no-usable",
        VideoDecodeError::Open(VideoOpenStage::HelperEnded, _) => "video-the-media-helper-ended",
        VideoDecodeError::Open(VideoOpenStage::HelperMissing, _) => {
            "video-a-media-component-is-missing"
        }
        _ => "video-the-video-could-not-be",
    };
    let text = match error {
        VideoDecodeError::Open(VideoOpenStage::Indexing, why) => {
            with("video-indexing-error-occurred", why.clone())
        }
        VideoDecodeError::Open(VideoOpenStage::Source, _) => {
            translate("video-cannot-create-videosource", cx)
        }
        VideoDecodeError::Open(VideoOpenStage::Convert, _) => {
            translate("video-cannot-convert-video-to-rgba", cx)
        }
        _ => with("video-video-unavailable", translate(reason, cx).to_string()),
    };
    let title = translate("video-open-video-2904ad10", cx);
    post_notice(ToastLevel::Error, title, text, cx);
    if let Some(panel) = window_video_panel(cx) {
        panel.update(cx, |panel, cx| panel.set_unavailable(Some(reason), cx));
    }
}
