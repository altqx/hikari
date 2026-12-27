use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, BorrowAppContext as _, SharedString};
use hikari_audio_core::{AudioTrack, legacy_audio_track_choice};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_panel_video::{CANCEL_VIDEO_OPEN_COMMAND, VideoIndexing, VideoSourceMeta};
use hikari_settings::WindowId;
use hikari_shell::{CommandRegistry, ToastLevel, dismiss_from, set_window_value};
use hikari_video::frame::{ProbedVideo, VideoDecodeError, VideoDecoder, VideoOpenStage};
use hikari_video::sources::{DummyVideoDecoder, is_dummy_video};
use serde_json::{Value, json};

use crate::audio_open::{accepted_streams, ask_track};
use crate::audio_track_menu::set_video_tracks;
use crate::audio_wiring::main_dock;
use crate::lifecycle::telemetry;
use crate::media_association::withdraw_offer;
use crate::media_commands::next_file::withdraw_walk_question;
use crate::media_commands::{
    close_timecodes, open_audio_with_track, post_notice, translate, translate_args,
};
use crate::media_tabs::{
    asked_video_not_shown, document_for_media, is_dummy_media, media_path, restore_tab_video,
    shown_media, update_shown_media, video_asked,
};
use crate::tab_media::TabMedia;
use crate::video_source::LiveVideoFrameSource;
use crate::video_wiring::{ensure_video_panel_visible, live_video, show_opened_video};
use crate::window_media::{
    default_window_state, for_window, main_window, media_window, window_session, window_state,
    window_video_panel,
};

const TRACK_QUESTION: &str = "video-audio-track";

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
    /// `None` while its tracks are read and chosen; the old video is shown until then.
    indexing: Option<VideoIndexing>,
    opened_for: OpenedFor,
    record_before: Option<(DocumentId, TabMedia)>,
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
    open_video_with_track_then(path, audio, None, then, cx);
}

pub(crate) fn open_video_with_track_then(
    path: PathBuf,
    audio: VideoAudio,
    audio_track: Option<i32>,
    then: impl FnOnce(VideoSourceMeta, &mut App) + 'static,
    cx: &mut App,
) {
    let path = media_path(path);
    cancel_video_open(cx);
    let record_before = document_for_media(cx)
        .map(|document| (document, shown_media(cx).cloned().unwrap_or_default()));
    video_asked(&path, cx);
    let audio_track =
        audio_track.filter(|&track| track >= 0 && !is_dummy_media(&path.to_string_lossy()));
    if audio == VideoAudio::Own
        && let Some(track) = audio_track
    {
        update_shown_media(cx, |media| media.audio_track = Some(track));
    }
    withdraw_offer(cx);
    close_timecodes(cx);
    let remembered = audio_track.or_else(|| remembered_video_track(&path, cx));
    start(
        path,
        audio,
        OpenedFor::User,
        record_before,
        remembered,
        then,
        cx,
    );
}

fn remembered_video_track(path: &Path, cx: &App) -> Option<i32> {
    let media = shown_media(cx)?;
    if !media.audio.is_empty() || media.video != path.to_string_lossy() {
        return None;
    }
    media.audio_track.filter(|&track| track >= 0)
}

/// Opens `path` in place of a video that is already closed.
pub(crate) fn start_video_open(
    path: PathBuf,
    audio: VideoAudio,
    opened_for: OpenedFor,
    audio_track: Option<i32>,
    then: impl FnOnce(VideoSourceMeta, &mut App) + 'static,
    cx: &mut App,
) {
    start(
        path,
        audio,
        opened_for,
        None,
        audio_track.filter(|&track| track >= 0),
        then,
        cx,
    );
}

fn start(
    path: PathBuf,
    audio: VideoAudio,
    opened_for: OpenedFor,
    record_before: Option<(DocumentId, TabMedia)>,
    remembered_track: Option<i32>,
    then: impl FnOnce(VideoSourceMeta, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(live) = live_video(cx) else {
        return;
    };
    let window = media_window(cx);
    let stop = Arc::new(AtomicBool::new(false));
    let opening = default_window_state::<VideoOpening>(cx);
    opening.current = Some(OpeningVideo {
        stop: Arc::clone(&stop),
        indexing: None,
        opened_for,
        record_before,
    });
    let request = VideoRequest {
        number: opening.request,
        window,
        live,
        path,
        audio,
        opened_for,
        remembered_track,
        stop,
        opening_since: None,
        tracks: Vec::new(),
        then: Box::new(then),
    };
    let prober = request.live.decoder_factory().prober();
    let Some(prober) = prober.filter(|_| !is_dummy_video(&request.path.to_string_lossy())) else {
        request.index(None, cx);
        return;
    };
    let (source, stop) = (request.path.clone(), Arc::clone(&request.stop));
    let probed = cx
        .background_executor()
        .spawn(async move { prober.probe(&source, &mut || !stop.load(Ordering::Relaxed)) });
    cx.spawn(async move |cx| {
        let probed = probed.await;
        cx.update(|cx| {
            for_window(window, cx, |cx| request.choose_track(probed, cx));
        });
    })
    .detach();
}

type Probed = Box<dyn ProbedVideo>;
type OnShown = Box<dyn FnOnce(VideoSourceMeta, &mut App)>;

/// One open of a video, up to the video being shown.
struct VideoRequest {
    number: u64,
    window: WindowId,
    live: Arc<LiveVideoFrameSource>,
    path: PathBuf,
    audio: VideoAudio,
    opened_for: OpenedFor,
    remembered_track: Option<i32>,
    stop: Arc<AtomicBool>,
    opening_since: Option<Instant>,
    tracks: Vec<AudioTrack>,
    then: OnShown,
}

impl VideoRequest {
    fn is_current(&self, cx: &mut App) -> bool {
        default_window_state::<VideoOpening>(cx).request == self.number
    }

    /// Asks which audio track the video comes with when the settings don't tell.
    fn choose_track(mut self, probed: Result<Probed, VideoDecodeError>, cx: &mut App) {
        if !self.is_current(cx) {
            return;
        }
        let probed = match probed {
            Ok(probed) => probed,
            Err(error) => {
                self.close_old_video(cx);
                finish(self.number, cx);
                telemetry::video_opened(&self.path, Duration::ZERO, false, cx);
                self.failed(&error, cx);
                return;
            }
        };
        let tracks = probed.tracks();
        if !tracks.has_video && !tracks.audio.is_empty() {
            let track = self.remembered_track;
            cancel_video_open(cx);
            open_audio_with_track(self.path, track, cx);
            return;
        }
        self.tracks.clone_from(&tracks.audio);
        if let Some(track) = self.remembered_track.filter(|&track| {
            tracks
                .audio
                .iter()
                .any(|candidate| candidate.index == track)
        }) {
            self.index(Some((probed, Some(track))), cx);
            return;
        }
        if self.audio == VideoAudio::KeepLoaded
            && (self.opened_for == OpenedFor::Tab
                || shown_media(cx).is_some_and(|media| !media.audio.is_empty()))
        {
            self.index(Some((probed, None)), cx);
            return;
        }
        let choice = legacy_audio_track_choice(&tracks.audio, &accepted_streams(cx));
        if choice.track.is_some() || choice.rows.is_empty() {
            self.index(Some((probed, choice.track)), cx);
            return;
        }
        let window = self.window;
        let answer = move |row: Option<usize>, cx: &mut App| {
            for_window(window, cx, |cx| {
                if !self.is_current(cx) {
                    return;
                }
                match row.and_then(|row| choice.row_tracks.get(row).copied()) {
                    Some(track) => self.index(Some((probed, Some(track))), cx),
                    None => {
                        cancel_video_open(cx);
                    }
                }
            });
        };
        ask_track(TRACK_QUESTION, choice.rows, window, answer, cx);
    }

    fn close_old_video(&self, cx: &mut App) {
        if let Some(current) = default_window_state::<VideoOpening>(cx).current.as_mut() {
            current.record_before = None;
        }
        if self.opened_for == OpenedFor::User {
            close_shown_video(cx);
            show_video_panel(cx);
        }
    }

    fn index(mut self, probed: Option<(Probed, Option<i32>)>, cx: &mut App) {
        self.close_old_video(cx);
        let probed_track = probed.as_ref().map(|(_, track)| *track);
        match self.audio {
            VideoAudio::Own => {
                update_shown_media(cx, |media| {
                    let had_standalone = !media.audio.is_empty();
                    media.audio.clear();
                    match probed_track {
                        Some(track) => media.audio_track = track,
                        None if had_standalone => media.audio_track = None,
                        None => {}
                    }
                });
            }
            VideoAudio::KeepLoaded => {
                if let Some(Some(track)) = probed_track {
                    update_shown_media(cx, |media| {
                        if media.audio.is_empty() {
                            media.audio_track = Some(track);
                        }
                    });
                }
            }
        }
        self.opening_since = Some(Instant::now());
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        let indexing = VideoIndexing {
            file_name: SharedString::from(name.to_string_lossy().into_owned()),
            fraction: None,
        };
        if let Some(current) = default_window_state::<VideoOpening>(cx).current.as_mut() {
            current.indexing = Some(indexing);
        }
        show_indexing(cx);

        let (report, mut reports) = mpsc::unbounded();
        let (factory, source) = (self.live.decoder_factory(), self.path.clone());
        let stop = Arc::clone(&self.stop);
        let opened = cx.background_executor().spawn(async move {
            let mut reported = None;
            let mut progress = |done: i64, total: i64| {
                let permille = (total > 0).then(|| done.clamp(0, total) * 1000 / total);
                if permille != reported {
                    reported = permille;
                    let _ = report.unbounded_send(permille.map(|p| p as f32 / 1000.0));
                }
                !stop.load(Ordering::Relaxed)
            };
            match probed {
                Some((video, track)) => video.open(track, &mut progress),
                None if is_dummy_video(&source.to_string_lossy()) => {
                    DummyVideoDecoder::from_spec(&source.to_string_lossy())
                        .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>)
                }
                None => factory.open_with_progress(&source, &mut progress),
            }
        });
        cx.spawn(async move |cx| {
            let (window, number) = (self.window, self.number);
            while let Some(fraction) = reports.next().await {
                cx.update(|cx| {
                    for_window(window, cx, |cx| report_progress(number, fraction, cx));
                });
            }
            let opened = opened.await;
            cx.update(|cx| {
                for_window(window, cx, |cx| self.show(opened, cx));
            });
        })
        .detach();
    }

    fn show(self, opened: Result<Box<dyn VideoDecoder>, VideoDecodeError>, cx: &mut App) {
        if !finish(self.number, cx) {
            return;
        }
        let took = self.opening_since.map_or(Duration::ZERO, |at| at.elapsed());
        let shown = opened
            .and_then(|decoder| show_opened_video(&self.live, &self.path, decoder, self.audio, cx));
        telemetry::video_opened(&self.path, took, shown.is_ok(), cx);
        match shown {
            Ok(meta) => {
                set_video_tracks(&self.path, self.tracks, cx);
                (self.then)(meta, cx);
                enter_full_screen_once(cx);
            }
            Err(error) => self.failed(&error, cx),
        }
    }

    fn failed(&self, error: &VideoDecodeError, cx: &mut App) {
        if self.opened_for == OpenedFor::User {
            asked_video_not_shown(cx);
        }
        tell_not_opened(error, cx);
    }
}

/// Stops the open that is under way. The old video stays if it is still shown, else none is open.
pub(crate) fn cancel_video_open(cx: &mut App) -> Option<OpenedFor> {
    let window = media_window(cx);
    let opening = default_window_state::<VideoOpening>(cx);
    opening.request += 1;
    let mut stopped = opening.current.take()?;
    if let Some((document, record)) = stopped.record_before.take() {
        restore_tab_video(document, record, cx);
    }
    if stopped.indexing.is_none() {
        dismiss_from(TRACK_QUESTION, window, cx);
        return None;
    }
    show_indexing(cx);
    Some(stopped.opened_for)
}

/// Whether a video was asked for and isn't shown yet.
pub(crate) fn is_opening_video(cx: &App) -> bool {
    window_state::<VideoOpening>(cx).is_some_and(|opening| opening.current.is_some())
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
    if let Some(indexing) = opening
        .current
        .as_mut()
        .and_then(|current| current.indexing.as_mut())
    {
        indexing.fraction = fraction;
    }
    show_indexing(cx);
}

fn show_indexing(cx: &mut App) {
    let indexing = default_window_state::<VideoOpening>(cx)
        .current
        .as_ref()
        .and_then(|current| current.indexing.clone());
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
