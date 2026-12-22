use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use futures::channel::mpsc::unbounded;
use futures::{FutureExt, StreamExt};
use gpui::{App, Task};
use hikari_audio_core::{
    AudioBox, AudioBoxState, AudioCacheSettings, DisplayAudio, HelperAudioClient, LogLevel,
    delete_old_audio_cache, legacy_accepted_streams,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{I18nHandle, LogSeverity, SettingsHandle, log_notice};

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
    Indexing { percent: i64 },
    Reading(Arc<DisplayAudio>, f32),
    Ready(Arc<DisplayAudio>),
    Failed,
}

enum BoxEvent {
    Changed,
    Log(String, LogLevel),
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
        settings.accepted_streams =
            legacy_accepted_streams(&store.text(ids::VIDEO_ACCEPTED_AUDIO_STREAM, window));
    }
    settings
}

fn new_box(helper: &Path, settings: &AudioCacheSettings) -> AudioBox {
    let audio_box = AudioBox::new(Arc::new(HelperAudioClient::new(helper)));
    let settings = settings.clone();
    audio_box.set_settings(Some(Arc::new(move || settings.clone())));
    audio_box
}

fn trim_cache(audio_box: &AudioBox, settings: &AudioCacheSettings) {
    if !settings.cache_dir.as_os_str().is_empty() {
        delete_old_audio_cache(
            &settings.cache_dir,
            Some(&audio_box.cache_file()),
            settings.cache_files_limit,
        );
    }
}

/// Opens `path` in a media helper of its own. The last step is `Ready` or `Failed`.
pub(crate) fn open_in_background(
    path: &Path,
    helper: &Path,
    settings: AudioCacheSettings,
    mut on_step: impl FnMut(AudioStep, &mut App) + 'static,
    cx: &mut App,
) -> AudioOpen {
    let audio_box = Arc::new(new_box(helper, &settings));
    let (events, mut heard) = unbounded();
    let log = events.clone();
    audio_box.set_observer(Some(Arc::new(move || {
        let _ = events.unbounded_send(BoxEvent::Changed);
    })));
    audio_box.set_log(Some(Arc::new(move |text, level| {
        let _ = log.unbounded_send(BoxEvent::Log(text.to_owned(), level));
    })));
    let (opened, path) = (Arc::clone(&audio_box), path.to_string_lossy().into_owned());
    cx.background_executor()
        .spawn(async move { opened.open(&path) })
        .detach();
    let follow = cx.spawn(async move |cx| {
        let last = loop {
            let state = match heard.next().await {
                None => return,
                Some(BoxEvent::Log(text, level)) => {
                    cx.update(|cx| report(text, level, cx));
                    continue;
                }
                Some(BoxEvent::Changed) => audio_box.state(),
            };
            let step = match (state, audio_box.audio()) {
                (AudioBoxState::Opening, _) => {
                    let (done, total) = audio_box.indexing();
                    AudioStep::Indexing {
                        percent: (done * 100).checked_div(total).unwrap_or(0),
                    }
                }
                (AudioBoxState::Loading, Some(audio)) => {
                    AudioStep::Reading(audio, audio_box.progress())
                }
                (AudioBoxState::Loading, None) => continue,
                (AudioBoxState::Ready, Some(audio)) => break AudioStep::Ready(audio),
                (AudioBoxState::Ready, None) | (AudioBoxState::Closed, _) => {
                    break AudioStep::Failed;
                }
            };
            cx.update(|cx| on_step(step, cx));
        };
        while let Some(event) = heard.next().now_or_never().flatten() {
            if let BoxEvent::Log(text, level) = event {
                cx.update(|cx| report(text, level, cx));
            }
        }
        trim_cache(&audio_box, &settings);
        cx.update(|cx| on_step(last, cx));
    });
    AudioOpen { _follow: follow }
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
                trim_cache(&audio_box, settings);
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
    let title = cx.try_global::<I18nHandle>().map(|h| {
        let i18n = h.0.read(cx);
        i18n.get("main-window-open-audio-ad926a47").into_owned()
    });
    log_notice(cx, severity, title.unwrap_or_default(), text);
}
