use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, BorrowAppContext as _, Global, SharedString};
use hikari_i18n::FluentArgs;
use hikari_panel_video::{
    CANCEL_VIDEO_OPEN_COMMAND, VideoIndexing, VideoSourceMeta, active_video_panel,
};
use hikari_shell::{CommandRegistry, MediaSessionHandle, ToastLevel};
use hikari_video::frame::{VideoDecodeError, VideoDecoder, VideoOpenStage};
use hikari_video::sources::{DummyVideoDecoder, is_dummy_video};
use serde_json::json;

use crate::audio_wiring::main_dock;
use crate::media_commands::{
    close_timecodes, forget_keyframes_file, post_notice, translate, translate_args,
};
use crate::video_wiring::{LiveVideoHandle, ensure_video_panel_visible, show_opened_video};

/// The audio an opened video comes with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoAudio {
    Own,
    KeepLoaded,
}

#[derive(Default)]
struct VideoOpening {
    request: u64,
    current: Option<(Arc<AtomicBool>, VideoIndexing)>,
}

impl Global for VideoOpening {}

pub fn register_video_open_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(CANCEL_VIDEO_OPEN_COMMAND, |_, _, cx| {
            cancel_video_open(cx);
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
    let Some(live) = cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0)) else {
        return;
    };
    cancel_video_open(cx);
    close_timecodes(cx);
    close_shown_video(cx);

    let stop = Arc::new(AtomicBool::new(false));
    let opening = cx.default_global::<VideoOpening>();
    let request = opening.request;
    let name = path.file_name().unwrap_or(path.as_os_str());
    let indexing = VideoIndexing {
        file_name: SharedString::from(name.to_string_lossy().into_owned()),
        fraction: None,
    };
    opening.current = Some((Arc::clone(&stop), indexing));
    show_video_panel(cx);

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
            cx.update(|cx| report_progress(request, fraction, cx));
        }
        let opened = opened.await;
        cx.update(|cx| {
            if !finish(request, cx) {
                return;
            }
            match opened.and_then(|decoder| show_opened_video(&live, &path, decoder, audio, cx)) {
                Ok(meta) => then(meta, cx),
                Err(error) => tell_not_opened(&error, cx),
            }
        });
    })
    .detach();
}

/// Stops the open that is under way, leaving no video open.
pub fn cancel_video_open(cx: &mut App) {
    let opening = cx.default_global::<VideoOpening>();
    opening.request += 1;
    if let Some((stop, _)) = opening.current.take() {
        stop.store(true, Ordering::Relaxed);
        show_indexing(cx);
    }
}

fn finish(request: u64, cx: &mut App) -> bool {
    let opening = cx.default_global::<VideoOpening>();
    if opening.request != request {
        return false;
    }
    opening.current = None;
    show_indexing(cx);
    true
}

fn report_progress(request: u64, fraction: Option<f32>, cx: &mut App) {
    let opening = cx.default_global::<VideoOpening>();
    if opening.request != request {
        return;
    }
    if let Some((_, indexing)) = opening.current.as_mut() {
        indexing.fraction = fraction;
    }
    show_indexing(cx);
}

fn show_indexing(cx: &mut App) {
    let indexing = cx
        .default_global::<VideoOpening>()
        .current
        .as_ref()
        .map(|(_, indexing)| indexing.clone());
    if let Some(panel) = active_video_panel(cx) {
        panel.update(cx, |panel, cx| panel.set_indexing(indexing, cx));
    }
}

fn show_video_panel(cx: &mut App) {
    show_indexing(cx);
    let window = cx.active_window().or_else(|| cx.windows().first().copied());
    let Some((dock, window)) = main_dock(cx).zip(window) else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            ensure_video_panel_visible(&dock, window, cx);
        });
        show_indexing(cx);
    });
}

/// Closes the video that is shown, and the keyframes file that goes with it.
pub fn close_shown_video(cx: &mut App) {
    if let Some(live) = cx.try_global::<LiveVideoHandle>().map(|h| Arc::clone(&h.0)) {
        live.close(Instant::now());
    }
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
    forget_keyframes_file(cx);
}

fn tell_not_opened(error: &VideoDecodeError, cx: &mut App) {
    let with = |id: &'static str, value: String| {
        let mut args = FluentArgs::new();
        args.set("arg1", value);
        translate_args(id, &args, cx)
    };
    let unavailable =
        |reason: &'static str| with("video-video-unavailable", translate(reason, cx).to_string());
    let text = match error {
        VideoDecodeError::Open(VideoOpenStage::Read, _) => {
            unavailable("video-the-file-could-not-be")
        }
        VideoDecodeError::Open(VideoOpenStage::Indexing, why) => {
            with("video-indexing-error-occurred", why.clone())
        }
        VideoDecodeError::Open(VideoOpenStage::NoVideoTrack, _) => {
            unavailable("video-the-file-has-no-usable")
        }
        VideoDecodeError::Open(VideoOpenStage::Source, _) => {
            translate("video-cannot-create-videosource", cx)
        }
        VideoDecodeError::Open(VideoOpenStage::Convert, _) => {
            translate("video-cannot-convert-video-to-rgba", cx)
        }
        _ => unavailable("video-the-video-could-not-be"),
    };
    let title = translate("video-open-video-2904ad10", cx);
    post_notice(ToastLevel::Error, title, text, cx);
}
