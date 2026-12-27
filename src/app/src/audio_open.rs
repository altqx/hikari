use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use futures::channel::mpsc::unbounded;
use futures::{FutureExt, StreamExt};
use gpui::{App, Task};
use hikari_audio_core::{
    AudioBox, AudioBoxState, AudioCacheSettings, DisplayAudio, HelperAudioClient, LogLevel,
    SourceError, audio_box::ChooserAnswerFn, delete_old_audio_cache, legacy_accepted_streams,
};
use hikari_seams::MediaIndex;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nHandle, LogSeverity, PickRequest, QuickPickItem, SettingsHandle, dismiss_from, log_notice,
    pick_from,
};

use crate::window_media::media_window;

const TRACK_QUESTION: &str = "audio-track";

/// Where audio is read and kept: the media helper program, and the user's cache folders.
#[derive(Clone, Default)]
pub struct AudioSources {
    pub helper: PathBuf,
    pub folders: Option<AudioFolders>,
}

#[derive(Clone)]
pub struct AudioFolders {
    pub cache: PathBuf,
    pub indices: PathBuf,
}

/// Audio being opened. Dropping it cancels.
pub(crate) struct AudioOpen {
    _follow: Task<()>,
}

pub(crate) enum AudioStep {
    Indexing {
        percent: i64,
    },
    Reading {
        audio: Arc<DisplayAudio>,
        progress: f32,
        track: i32,
    },
    Ready {
        audio: Arc<DisplayAudio>,
        track: i32,
    },
    Failed {
        declined: bool,
        error: Option<SourceError>,
    },
}

enum BoxEvent {
    Changed,
    Log(String, LogLevel),
    ChooseTrack(Vec<String>, ChooserAnswerFn),
}

/// Which audio track of a file to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackToOpen {
    AskIfSeveral,
    Chosen(i32),
    Remembered(i32),
}

pub(crate) fn cache_settings(folders: Option<&AudioFolders>, cx: &App) -> AudioCacheSettings {
    let mut settings = AudioCacheSettings::default();
    match folders {
        Some(folders) => {
            settings.cache_dir.clone_from(&folders.cache);
            settings.index_dir.clone_from(&folders.indices);
        }
        None => settings.ram = true,
    }
    if let Some(store) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) {
        let window = WindowId(0);
        settings.ram |= store.boolean(ids::AUDIO_RAM_CACHE, window);
        settings.delay_ms = store.integer(ids::AUDIO_DELAY, window) as i32;
        settings.cache_files_limit = store.integer(ids::AUDIO_CACHE_FILES_LIMIT, window) as i32;
    }
    settings.accepted_streams = accepted_streams(cx);
    settings
}

/// The languages whose audio track is opened without a question.
pub(crate) fn accepted_streams(cx: &App) -> Vec<String> {
    cx.try_global::<SettingsHandle>()
        .map(|h| {
            h.0.read(cx)
                .text(ids::VIDEO_ACCEPTED_AUDIO_STREAM, WindowId(0))
        })
        .map(|streams| legacy_accepted_streams(&streams))
        .unwrap_or_default()
}

fn new_box(helper: &Path, settings: &AudioCacheSettings) -> AudioBox {
    let audio_box = AudioBox::new(Arc::new(HelperAudioClient::new(helper)));
    let settings = settings.clone();
    audio_box.set_settings(Some(Arc::new(move || settings.clone())));
    audio_box
}

fn trim_cache(in_use: &Path, settings: &AudioCacheSettings) {
    if !settings.cache_dir.as_os_str().is_empty() {
        delete_old_audio_cache(
            &settings.cache_dir,
            Some(in_use),
            settings.cache_files_limit,
        );
    }
}

/// Opens `path` in a media helper of its own. The last step is `Ready` or `Failed`.
///
/// `video_index` is the index of the video in `path`; its file stays until the audio is read.
pub(crate) fn open_in_background(
    path: &Path,
    track: TrackToOpen,
    video_index: Option<MediaIndex>,
    helper: &Path,
    settings: AudioCacheSettings,
    mut on_step: impl FnMut(AudioStep, &mut App) + 'static,
    cx: &mut App,
) -> AudioOpen {
    let window = media_window(cx);
    let audio_box = Arc::new(new_box(helper, &settings));
    let (events, mut heard) = unbounded();
    let (log, ask) = (events.clone(), events.clone());
    audio_box.set_observer(Some(Arc::new(move || {
        let _ = events.unbounded_send(BoxEvent::Changed);
    })));
    audio_box.set_log(Some(Arc::new(move |text, level| {
        let _ = log.unbounded_send(BoxEvent::Log(text.to_owned(), level));
    })));
    audio_box.set_chooser(Some(Arc::new(move |rows, answer| {
        let _ = ask.unbounded_send(BoxEvent::ChooseTrack(rows, answer));
    })));
    let (opened, path) = (Arc::clone(&audio_box), path.to_string_lossy().into_owned());
    let track_index = video_index.as_ref().and_then(|index| {
        let file = index.file().to_string_lossy().into_owned();
        Some((index.audio_track()?, file))
    });
    let fallback_path = path.clone();
    let fallback_index = track_index.clone();
    cx.background_executor()
        .spawn(async move {
            match track {
                TrackToOpen::AskIfSeveral => opened.open_with_index(&path, track_index),
                TrackToOpen::Chosen(track) | TrackToOpen::Remembered(track) => {
                    let index = track_index.filter(|(indexed, _)| *indexed == track);
                    let index_file = index.map(|(_, file)| file).unwrap_or_default();
                    opened.open_from_video(&path, track, false, &index_file);
                }
            }
        })
        .detach();
    let follow = cx.spawn(async move |cx| {
        let _kept_until_read = video_index;
        let mut fallback = matches!(track, TrackToOpen::Remembered(_));
        let mut ignore_serial: Option<u64> = None;
        let mut held_logs: Vec<(String, LogLevel)> = Vec::new();
        let last = loop {
            let state = match heard.next().await {
                None => return,
                Some(BoxEvent::Log(text, level)) => {
                    if fallback {
                        held_logs.push((text, level));
                    } else {
                        cx.update(|cx| report(text, level, cx));
                    }
                    continue;
                }
                Some(BoxEvent::ChooseTrack(rows, answer)) => {
                    let answer = |row: Option<usize>, _: &mut App| {
                        answer(row.and_then(|row| i32::try_from(row).ok()));
                    };
                    cx.update(|cx| ask_track(TRACK_QUESTION, rows, window, answer, cx));
                    continue;
                }
                Some(BoxEvent::Changed) => {
                    if ignore_serial.is_some_and(|serial| audio_box.serial() == serial) {
                        continue;
                    }
                    ignore_serial = None;
                    audio_box.state()
                }
            };
            let step = match (state, audio_box.audio()) {
                (AudioBoxState::Opening, _) => {
                    let (done, total) = audio_box.indexing();
                    AudioStep::Indexing {
                        percent: (done * 100).checked_div(total).unwrap_or(0),
                    }
                }
                (AudioBoxState::Loading, Some(audio)) => {
                    if fallback {
                        fallback = false;
                        for (text, level) in held_logs.drain(..) {
                            cx.update(|cx| report(text, level, cx));
                        }
                    }
                    AudioStep::Reading {
                        audio,
                        progress: audio_box.progress(),
                        track: audio_box.track(),
                    }
                }
                (AudioBoxState::Loading, None) => continue,
                (AudioBoxState::Ready, Some(audio)) => {
                    for (text, level) in held_logs.drain(..) {
                        cx.update(|cx| report(text, level, cx));
                    }
                    break AudioStep::Ready {
                        audio,
                        track: audio_box.track(),
                    };
                }
                (AudioBoxState::Ready, None) | (AudioBoxState::Closed, _) => {
                    if fallback
                        && !audio_box.declined()
                        && !matches!(
                            audio_box.error(),
                            Some(
                                SourceError::Cancelled
                                    | SourceError::HelperLost
                                    | SourceError::MissingDependency
                            )
                        )
                    {
                        fallback = false;
                        held_logs.clear();
                        ignore_serial = Some(audio_box.serial());
                        let retry = Arc::clone(&audio_box);
                        let retry_path = fallback_path.clone();
                        let retry_index = fallback_index.clone();
                        cx.background_executor()
                            .spawn(async move { retry.open_with_index(&retry_path, retry_index) })
                            .detach();
                        continue;
                    }
                    for (text, level) in held_logs.drain(..) {
                        cx.update(|cx| report(text, level, cx));
                    }
                    break AudioStep::Failed {
                        declined: audio_box.declined(),
                        error: audio_box.error(),
                    };
                }
            };
            cx.update(|cx| on_step(step, cx));
        };
        while let Some(event) = heard.next().now_or_never().flatten() {
            if let BoxEvent::Log(text, level) = event {
                cx.update(|cx| report(text, level, cx));
            }
        }
        let in_use = audio_box.cache_file();
        cx.background_executor()
            .spawn(async move { trim_cache(&in_use, &settings) })
            .detach();
        cx.update(|cx| on_step(last, cx));
    });
    AudioOpen { _follow: follow }
}

/// Follows audio that is read already, as if it had just been opened.
pub(crate) fn share_in_background(
    audio: Arc<DisplayAudio>,
    track: i32,
    mut on_step: impl FnMut(AudioStep, &mut App) + 'static,
    cx: &mut App,
) -> AudioOpen {
    AudioOpen {
        _follow: cx
            .spawn(async move |cx| cx.update(|cx| on_step(AudioStep::Ready { audio, track }, cx))),
    }
}

/// Opens `path` and waits until all of it is read.
pub(crate) fn open_and_wait(
    path: &Path,
    helper: &Path,
    settings: &AudioCacheSettings,
) -> Result<Arc<DisplayAudio>, String> {
    let audio_box = new_box(helper, settings);
    let (changed, changes) = mpsc::channel();
    let reason = Arc::new(Mutex::new(format!("cannot open audio {}", path.display())));
    let last_reason = Arc::clone(&reason);
    audio_box.set_observer(Some(Arc::new(move || {
        let _ = changed.send(());
    })));
    audio_box.set_log(Some(Arc::new(move |text, _| {
        if let Ok(mut reason) = last_reason.lock() {
            text.clone_into(&mut reason);
        }
    })));
    audio_box.open(&path.to_string_lossy());
    while changes.recv().is_ok() {
        match audio_box.state() {
            AudioBoxState::Opening | AudioBoxState::Loading => {}
            AudioBoxState::Ready => {
                trim_cache(&audio_box.cache_file(), settings);
                return audio_box
                    .audio()
                    .ok_or_else(|| "the audio was closed".to_owned());
            }
            AudioBoxState::Closed => break,
        }
    }
    Err(reason.lock().map_or_else(
        |reason| reason.into_inner().clone(),
        |reason| reason.clone(),
    ))
}

fn report(text: String, level: LogLevel, cx: &mut App) {
    let severity = match level {
        LogLevel::Shown => LogSeverity::Error,
        LogLevel::Warning => LogSeverity::Warning,
        LogLevel::Debug => return,
    };
    let title = translated("main-window-open-audio-ad926a47", cx);
    log_notice(cx, severity, title, text);
}

fn translated(id: &str, cx: &App) -> String {
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).get(id).into_owned())
        .unwrap_or_default()
}

/// Asks in `window` which of the audio tracks `rows` to open; `None` when the user picks none.
pub(crate) fn ask_track(
    asker: &'static str,
    rows: Vec<String>,
    window: WindowId,
    answer: impl FnOnce(Option<usize>, &mut App) + 'static,
    cx: &mut App,
) {
    let items = rows
        .into_iter()
        .enumerate()
        .map(|(row, label)| QuickPickItem::new(row.to_string(), label))
        .collect();
    let request = PickRequest {
        asker,
        title: translated("audio-choose-the-audio-track", cx),
        items,
        window: Some(window),
        ..PickRequest::default()
    };
    pick_from(
        request,
        |row, cx| answer(row.and_then(|row| row.parse().ok()), cx),
        cx,
    );
}

pub(crate) fn dismiss_track_question(cx: &mut App) {
    dismiss_from(TRACK_QUESTION, media_window(cx), cx);
}
