use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{App, BorrowAppContext, Context, Entity, Global, KeyDownEvent, WeakEntity, Window};
use hikari_audio_core::{AudioBox, AudioCacheSettings, DisplayAudio, PlayMode, SharedAudioPeaks};
use hikari_audio_panel::{
    AUDIO_PANEL_ID, AudioLoading, AudioMinBodySink, AudioPanelShared, AudioPanelVideo,
    AudioPanelVideoHandle, AudioPanelView, ShownVideo, active_audio_panel, register_audio_panel,
};
use hikari_dock::DockWorkspace;
use hikari_document::DocumentTime;
use hikari_ffms2::IndexFileOf;
use hikari_panel_video::{VideoPanelView, active_video_panel};
use hikari_seams::{AudioMetadata, AudioPeaksPort, MediaTimeline};
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, MediaSessionChanged, MediaSessionEntity,
    MediaSessionHandle, PanelRegistrationStore, TimingKeys,
};
use hikari_tools_ui::AudioMark;
use serde_json::{Value, json};

use crate::audio_open::{
    AudioOpen, AudioSources, AudioStep, cache_settings, dismiss_track_question, open_and_wait,
    open_in_background,
};
use crate::media_tabs::{audio_of_video, audio_settled};
use crate::panels::{PRESET_TIMING, current_preset};

const SCRUB_READ_FRAMES: i64 = 512;
const MAX_PEAK_BUCKETS: usize = 65_536;

/// GPUI global retaining the app-wide audio panel shared state, peaks port, and weak dock handle.
pub struct AppAudioHandle {
    pub shared: AudioPanelShared,
    pub peaks: Arc<SharedAudioPeaks>,
    pub path: Option<PathBuf>,
    sources: AudioSources,
    opening: Option<AudioOpen>,
    dock: Option<WeakEntity<DockWorkspace>>,
}

impl Global for AppAudioHandle {}

/// qt-final's `Indices` folder, shared by a video and its audio.
pub fn index_files_in(cache: &Path) -> IndexFileOf {
    let folder = cache.join("Indices");
    Arc::new(move |media, track| {
        hikari_audio_core::index_file(&folder, &media.to_string_lossy(), track)
    })
}

/// Registers [`AUDIO_PANEL_ID`] in `PanelRegistrationStore` and installs [`AppAudioHandle`].
pub fn install_audio_wiring(cx: &mut App, peaks: Arc<SharedAudioPeaks>, sources: AudioSources) {
    let shared = AudioPanelShared::default();
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
            register_audio_panel(panels, shared.clone());
        });
    }
    cx.set_global(AudioPanelVideoHandle(Rc::new(ActiveVideo)));
    cx.set_global(TimingKeys(Rc::new(run_in_audio_panel)));
    cx.set_global(AppAudioHandle {
        shared,
        peaks,
        path: None,
        sources,
        opening: None,
        dock: None,
    });
}

fn run_in_audio_panel(
    event: &KeyDownEvent,
    typing: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(panel) = active_audio_panel(cx) else {
        return false;
    };
    let timing_layout = current_preset(cx).as_deref() == Some(PRESET_TIMING);
    let action = panel
        .read(cx)
        .timing_key_action(&event.keystroke, typing, timing_layout, cx);
    let Some(action) = action else {
        return false;
    };
    window.defer(cx, move |window, cx| {
        panel.update(cx, |panel, cx| {
            if !panel.repeats_too_soon(&action) {
                panel.run_key_action(&action, window, cx);
            }
        });
    });
    true
}

/// The active Video panel, as the Audio panel moves and pauses it.
struct ActiveVideo;

impl ActiveVideo {
    fn show_frame(cx: &mut App, frame: impl FnOnce(&MediaTimeline, i64) -> Option<i64>) {
        let Some(video) = active_video_panel(cx) else {
            return;
        };
        let target = cx.try_global::<MediaSessionHandle>().and_then(|media| {
            let timeline = media.0.read(cx).timeline();
            let last = timeline.frame_timeline()?.frame_count()? - 1;
            Some(frame(timeline, last)?.min(last).max(0))
        });
        if let Some(target) = target
            && video.read(cx).current_frame() != target
        {
            video.update(cx, |video, cx| video.seek_to_frame(target, cx));
        }
    }
}

impl AudioPanelVideo for ActiveVideo {
    fn show_ms(&self, ms: i32, cx: &mut App) {
        Self::show_frame(cx, |timeline, last| {
            let at = DocumentTime::from_microseconds(i64::from(ms.max(0)) * 1000);
            let frame = timeline.frame_timeline()?.frame_at_or_after(at);
            Some(frame.map_or(last, |frame| frame.value()))
        });
    }

    fn follow_ms(&self, ms: i32, cx: &mut App) {
        if !self.is_playing(cx) {
            Self::show_frame(cx, |timeline, _| timeline.frame_at_ms(i64::from(ms)));
        }
    }

    fn is_playing(&self, cx: &App) -> bool {
        active_video_panel(cx).is_some_and(|video| video.read(cx).is_playing())
    }

    fn pause(&self, cx: &mut App) {
        if let Some(video) = active_video_panel(cx) {
            video.update(cx, |video, cx| {
                if video.is_playing() {
                    video.toggle_play_pause_opt(None, cx);
                }
            });
        }
    }
}

/// Keeps the Audio panel's frame times, keyframes and video marker up with the open video.
pub fn follow_media_timeline(cx: &mut App) {
    let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
        return;
    };
    copy_media_timeline(&media, cx);
    cx.subscribe(&media, |media, event: &MediaSessionChanged, cx| {
        if event.timeline_changed {
            copy_media_timeline(&media, cx);
        }
    })
    .detach();
    cx.observe_new(|_: &mut VideoPanelView, _, cx| {
        cx.observe_self(mark_shown_video).detach();
    })
    .detach();
    cx.observe_new(|_: &mut AudioPanelView, _, cx| {
        cx.observe_self(copy_audio_mark).detach();
    })
    .detach();
}

fn copy_audio_mark(audio: &mut AudioPanelView, cx: &mut Context<AudioPanelView>) {
    let mark = audio.mark_ms();
    if cx.try_global::<AudioMark>().and_then(|known| known.0) != mark {
        cx.set_global(AudioMark(mark));
    }
}

fn mark_shown_video(video: &mut VideoPanelView, cx: &mut Context<VideoPanelView>) {
    if active_video_panel(cx).is_none_or(|active| active.entity_id() != cx.entity_id()) {
        return;
    }
    let frame = video.shown_frame(cx);
    let shown = video
        .time_and_length_ms(cx)
        .zip(frame)
        .map(|((ms, _), frame)| ShownVideo {
            frame,
            playing_ms: video.is_playing().then_some(ms),
        });
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |panel, cx| panel.set_shown_video(shown, cx));
    }
}

fn copy_media_timeline(media: &Entity<MediaSessionEntity>, cx: &mut App) {
    let Some(shared) = cx.try_global::<AppAudioHandle>().map(|h| h.shared.clone()) else {
        return;
    };
    let timeline = media.read(cx).timeline().clone();
    if let Ok(mut slot) = shared.timeline.lock() {
        *slot = timeline;
    }
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

/// Binds a weak reference to the main window's [`DockWorkspace`] so audio commands can show the panel.
pub fn bind_audio_dock(dock: &Entity<DockWorkspace>, cx: &mut App) {
    if cx.has_global::<AppAudioHandle>() {
        cx.global_mut::<AppAudioHandle>().dock = Some(dock.downgrade());
    }
    let dock = dock.downgrade();
    cx.set_global(AudioMinBodySink(Rc::new(move |body, window, cx| {
        if let Some(dock) = dock.upgrade() {
            dock.update(cx, |dock, cx| {
                dock.set_panel_min_size(AUDIO_PANEL_ID, Some(body), window, cx);
            });
        }
    })));
}

pub fn main_dock(cx: &App) -> Option<Entity<DockWorkspace>> {
    cx.try_global::<AppAudioHandle>()?
        .dock
        .as_ref()
        .and_then(WeakEntity::upgrade)
}

/// Drops an audio open that is still decoding.
pub(crate) fn cancel_audio_open(cx: &mut App) {
    if cx.has_global::<AppAudioHandle>() {
        cx.global_mut::<AppAudioHandle>().opening = None;
        dismiss_track_question(cx);
        show_audio_loading(None, cx);
    }
}

/// Unloads the open audio from the peaks port, media timeline and Audio panel.
pub fn close_audio(cx: &mut App) {
    let Some((shared, peaks)) = cx
        .try_global::<AppAudioHandle>()
        .map(|h| (h.shared.clone(), Arc::clone(&h.peaks)))
    else {
        return;
    };
    cancel_audio_open(cx);
    cx.global_mut::<AppAudioHandle>().path = None;
    peaks.set_audio(None);
    if let Ok(mut slot) = shared.audio.lock() {
        *slot = None;
    }
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        media.update(cx, |m, cx| m.update_timeline(|tl| tl.clear_audio(), cx));
    }
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |view, cx| {
            view.stop_playback(cx);
            view.set_audio(None, cx);
        });
    }
}

/// Replaces the [`SharedAudioPeaks`] slot so [`AppAudioHandle`] shares the same instance as `ServiceRegistry`.
pub fn replace_audio_peaks(cx: &mut App, peaks: Arc<SharedAudioPeaks>) {
    if cx.has_global::<AppAudioHandle>() {
        cx.global_mut::<AppAudioHandle>().peaks = peaks;
    }
}

fn ensure_audio_panel_visible(window: Option<&mut Window>, cx: &mut App) {
    let Some(window) = window else {
        return;
    };
    let dock = cx
        .try_global::<AppAudioHandle>()
        .and_then(|handle| handle.dock.as_ref())
        .and_then(WeakEntity::upgrade);
    let Some(dock) = dock else {
        return;
    };
    if dock.read(cx).is_panel_shown(AUDIO_PANEL_ID, cx) {
        return;
    }
    if !dock.read(cx).catalog().contains(AUDIO_PANEL_ID) {
        let factory = cx
            .try_global::<PanelRegistrationStore>()
            .and_then(|store| store.get(AUDIO_PANEL_ID).cloned());
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        if let (Some(factory), Some(i18n)) = (factory, i18n) {
            let entry = factory.build_entry(&i18n, window, cx);
            dock.read(cx).catalog().insert(entry);
        }
    }
    dock.update(cx, |dock, cx| {
        let _ = dock.show_panel(AUDIO_PANEL_ID, window, cx);
    });
}

fn audio_metadata(audio: &DisplayAudio) -> AudioMetadata {
    let duration_ms = if audio.sample_rate() > 0 {
        audio.sample_count().saturating_mul(1000) / i64::from(audio.sample_rate())
    } else {
        0
    };
    AudioMetadata {
        sample_rate: audio.sample_rate(),
        channels: audio.channels(),
        sample_count: audio.sample_count(),
        duration_ms,
        track: 0,
        delay_frames: 0,
    }
}

/// Reads all of `path`, then shows it in the Audio panel.
pub fn open_audio_file(
    path: &Path,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<AudioMetadata, String> {
    cancel_audio_open(cx);
    let (helper, settings) = open_settings(cx);
    let audio = open_and_wait(path, &helper, &settings)?;
    install_loaded_audio(path, audio, window, cx)
}

fn open_settings(cx: &App) -> (PathBuf, AudioCacheSettings) {
    let sources = cx
        .try_global::<AppAudioHandle>()
        .map(|handle| handle.sources.clone())
        .unwrap_or_default();
    let settings = cache_settings(sources.folders.as_ref(), cx);
    (sources.helper, settings)
}

/// Closes the open audio and opens `path` in the main window's Audio panel, unless other audio is
/// opened or closed meanwhile.
pub fn open_audio_file_in_background(path: PathBuf, cx: &mut App) {
    decode_in_background(path, |_| {}, cx);
}

/// Opens the audio of a video. A video without audio leaves none open.
pub(crate) fn open_audio_of_video(video: &Path, cx: &mut App) {
    let audio = audio_of_video(&video.to_string_lossy());
    decode_in_background(PathBuf::from(audio), |_| {}, cx);
}

pub(crate) fn decode_in_background(path: PathBuf, on_failure: fn(&mut App), cx: &mut App) {
    if !cx.has_global::<AppAudioHandle>() {
        return;
    }
    close_audio(cx);
    let (helper, settings) = open_settings(cx);
    let source = path.clone();
    let mut installed = false;
    let on_step = move |step: AudioStep, cx: &mut App| match step {
        AudioStep::Indexing { percent } => {
            show_audio_loading(Some(AudioLoading::Indexing(percent)), cx);
        }
        AudioStep::Reading(audio, progress) => {
            if !installed {
                installed = true;
                install_in_main_window(&path, &audio, cx);
            }
            show_audio_loading(Some(AudioLoading::Reading(progress)), cx);
        }
        AudioStep::Ready(audio) => {
            show_audio_loading(None, cx);
            if installed {
                audio_is_read(audio, cx);
            } else {
                install_in_main_window(&path, &audio, cx);
            }
        }
        AudioStep::Failed { declined } => {
            close_audio(cx);
            if !declined {
                on_failure(cx);
            }
            audio_settled(cx);
        }
    };
    let opening = open_in_background(&source, &helper, settings, on_step, cx);
    cx.global_mut::<AppAudioHandle>().opening = Some(opening);
}

fn install_in_main_window(path: &Path, audio: &Arc<DisplayAudio>, cx: &mut App) {
    let window = cx.active_window().or_else(|| cx.windows().first().copied());
    let in_window = window.and_then(|window| {
        window
            .update(cx, |_, window, cx| {
                install_loaded_audio(path, Arc::clone(audio), Some(window), cx)
            })
            .ok()
    });
    let installed =
        in_window.unwrap_or_else(|| install_loaded_audio(path, Arc::clone(audio), None, cx));
    if let Err(err) = installed {
        eprintln!("audio open skipped: {err}");
    }
}

fn audio_is_read(audio: Arc<DisplayAudio>, cx: &mut App) {
    if let Some(handle) = cx.try_global::<AppAudioHandle>() {
        handle.peaks.set_audio(Some(audio));
    }
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |panel, cx| panel.audio_loaded(cx));
    }
}

fn show_audio_loading(loading: Option<AudioLoading>, cx: &mut App) {
    let Some(shared) = cx.try_global::<AppAudioHandle>().map(|h| h.shared.clone()) else {
        return;
    };
    if let Ok(mut slot) = shared.loading.lock() {
        *slot = loading;
    }
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

fn install_loaded_audio(
    path: &Path,
    audio: Arc<DisplayAudio>,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<AudioMetadata, String> {
    let meta = audio_metadata(&audio);

    let (shared, peaks) = cx
        .try_global::<AppAudioHandle>()
        .map(|h| (h.shared.clone(), Arc::clone(&h.peaks)))
        .ok_or_else(|| "AppAudioHandle is not installed".to_owned())?;

    if audio.finished() {
        peaks.set_audio(Some(Arc::clone(&audio)));
    } else {
        peaks.set_loading();
    }
    cx.global_mut::<AppAudioHandle>().path = Some(path.to_path_buf());
    if let Ok(mut slot) = shared.audio.lock() {
        *slot = Some(Arc::clone(&audio));
    }
    if let Ok(mut tl) = shared.timeline.lock() {
        tl.set_audio(Some(path.to_path_buf()), meta);
    }
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        media.update(cx, |m, cx| {
            m.update_timeline(|tl| tl.set_audio(Some(path.to_path_buf()), meta), cx);
        });
    }

    ensure_audio_panel_visible(window, cx);
    if let Some(panel) = active_audio_panel(cx) {
        panel.update(cx, |view, cx| {
            view.set_audio(Some(Arc::clone(&audio)), cx);
            if !view.select_active_line(cx) {
                let default_end = meta.duration_ms.min(5_000) as i32;
                view.set_selection_ms(0, default_end, cx);
            }
        });
    }
    let path_str = path.to_string_lossy();
    if !AudioBox::is_dummy_name(&path_str) {
        crate::media_commands::remember_recent(hikari_settings::ids::RECENT_AUDIO, &path_str, cx);
    }
    audio_settled(cx);

    Ok(meta)
}

fn loaded_audio(cx: &App) -> Option<Arc<DisplayAudio>> {
    cx.try_global::<AppAudioHandle>()
        .and_then(|h| h.shared.audio.lock().ok().and_then(|g| g.clone()))
}

/// Registers L4 audio commands (`audio.open`, `audio.info`, `audio.peaks`, `audio.set_spectrum`,
/// `audio.scroll_zoom`, `audio.scrub`, `audio.play_line`, `audio.stop`) in `CommandRegistry`.
pub fn register_app_audio_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("audio.open", |args: &Value, window, cx| {
            let path = args
                .get("path")
                .or_else(|| args.get("file"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CommandError::Execution("audio.open requires non-empty string `path`".into())
                })?;
            let meta =
                open_audio_file(Path::new(path), window, cx).map_err(CommandError::Execution)?;
            Ok(json!({
                "sample_rate": meta.sample_rate,
                "channels": meta.channels,
                "sample_count": meta.sample_count,
                "duration_ms": meta.duration_ms,
            }))
        });

        reg.register_handler("audio.info", |_args, _window, cx| {
            if let Some(audio) = loaded_audio(cx) {
                let meta = audio_metadata(&audio);
                Ok(json!({
                    "ready": audio.finished(),
                    "sample_rate": meta.sample_rate,
                    "channels": meta.channels,
                    "sample_count": meta.sample_count,
                    "duration_ms": meta.duration_ms,
                }))
            } else {
                Ok(json!({ "ready": false }))
            }
        });

        reg.register_handler("audio.peaks", |args: &Value, _window, cx| {
            let audio = loaded_audio(cx)
                .ok_or_else(|| CommandError::Execution("no audio loaded".into()))?;
            let meta = audio_metadata(&audio);
            let start_ms = args.get("start_ms").and_then(Value::as_i64).unwrap_or(0);
            let end_ms = args
                .get("end_ms")
                .and_then(Value::as_i64)
                .unwrap_or(meta.duration_ms);
            let buckets = args
                .get("buckets")
                .and_then(Value::as_u64)
                .map(|v| (v as usize).clamp(1, MAX_PEAK_BUCKETS))
                .unwrap_or(1024);
            let peaks_port = cx
                .try_global::<AppAudioHandle>()
                .map(|h| Arc::clone(&h.peaks))
                .ok_or_else(|| CommandError::Execution("AppAudioHandle is not installed".into()))?;
            let result = peaks_port
                .peaks(start_ms, end_ms, buckets)
                .map_err(|e| CommandError::Execution(format!("audio.peaks failed: {e:?}")))?;
            Ok(json!({
                "buckets": result.min.len(),
                "min_len": result.min.len(),
                "max_len": result.max.len(),
            }))
        });

        reg.register_handler("audio.set_spectrum", |args: &Value, window, cx| {
            let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            ensure_audio_panel_visible(window, cx);
            if let Some(panel) = active_audio_panel(cx) {
                panel.update(cx, |view, cx| view.set_spectrum_mode(enabled, cx));
            }
            Ok(json!({ "enabled": enabled }))
        });

        reg.register_handler("audio.scroll_zoom", |args: &Value, window, cx| {
            let audio = loaded_audio(cx)
                .ok_or_else(|| CommandError::Execution("no audio loaded".into()))?;
            let scroll_ms = args.get("scroll_ms").and_then(Value::as_i64).unwrap_or(0);
            let zoom_percent = args
                .get("zoom_percent")
                .and_then(Value::as_i64)
                .map(|v| v.clamp(1, 100) as i32);
            let sample = scroll_ms
                .max(0)
                .saturating_mul(i64::from(audio.sample_rate().max(1)))
                / 1000;
            ensure_audio_panel_visible(window, cx);
            if let Some(panel) = active_audio_panel(cx) {
                panel.update(cx, |view, cx| {
                    if let Some(z) = zoom_percent {
                        view.set_zoom_percent(z, cx);
                    }
                    view.scroll_to_sample(sample, cx);
                });
            }
            Ok(json!({
                "scroll_sample": sample,
                "zoom_percent": zoom_percent,
            }))
        });

        reg.register_handler("audio.scrub", |args: &Value, window, cx| {
            let audio = loaded_audio(cx)
                .ok_or_else(|| CommandError::Execution("no audio loaded".into()))?;
            let ms = args.get("ms").and_then(Value::as_i64).unwrap_or(0).max(0);
            let rate = i64::from(audio.sample_rate().max(1));
            let sample =
                (ms.saturating_mul(rate) / 1000).min(audio.sample_count().saturating_sub(1).max(0));
            let channels = audio.channels().max(1) as usize;
            let frames_read = (audio.sample_count() - sample).clamp(0, SCRUB_READ_FRAMES);
            if !audio.is_decoded(sample, frames_read) {
                return Err(CommandError::Execution("the audio is still loading".into()));
            }
            let mut buf = vec![0i16; SCRUB_READ_FRAMES as usize * channels];
            audio.read_frames(sample, SCRUB_READ_FRAMES, &mut buf);

            if let Some(handle) = cx.try_global::<AppAudioHandle>()
                && let Ok(mut clock) = handle.shared.clock.lock()
            {
                clock.seek_ms(ms, Instant::now());
            }
            ensure_audio_panel_visible(window, cx);
            if let Some(panel) = active_audio_panel(cx) {
                panel.update(cx, |view, cx| view.scroll_to_sample(sample, cx));
            }
            Ok(json!({
                "ms": ms,
                "sample": sample,
                "frames_read": frames_read,
            }))
        });

        reg.register_handler("audio.play_line", |_args, window, cx| {
            ensure_audio_panel_visible(window, cx);
            if let Some(panel) = active_audio_panel(cx) {
                let played = panel.update(cx, |view, cx| view.play_mode(PlayMode::Line, cx));
                let range = panel.read(cx).last_play_range();
                Ok(json!({
                    "playing": played,
                    "start_sample": range.map(|r| r.start),
                    "count_samples": range.map(|r| r.count),
                }))
            } else if let Some(handle) = cx.try_global::<AppAudioHandle>() {
                if let Ok(mut clock) = handle.shared.clock.lock() {
                    clock.play_ms(0, Instant::now());
                }
                Ok(json!({ "playing": true }))
            } else {
                Err(CommandError::Execution(
                    "AppAudioHandle is not installed".into(),
                ))
            }
        });

        reg.register_handler("audio.stop", |_args, _window, cx| {
            if let Some(panel) = active_audio_panel(cx) {
                panel.update(cx, |view, cx| view.stop_playback(cx));
            } else if let Some(handle) = cx.try_global::<AppAudioHandle>()
                && let Ok(mut clock) = handle.shared.clock.lock()
            {
                clock.pause(Instant::now());
            }
            Ok(json!({ "playing": false }))
        });
    });
}

#[cfg(test)]
mod tests {
    use hikari_shell::install_shell_globals;

    use super::*;

    #[gpui::test]
    fn audio_commands_open_query_peaks_and_scrub(cx: &mut gpui::TestAppContext) {
        let one_second = AudioBox::dummy_name(44_100);
        cx.update(|cx| {
            install_shell_globals(cx);
            let peaks = Arc::new(SharedAudioPeaks::new());
            install_audio_wiring(cx, peaks, AudioSources::default());
            register_app_audio_commands(cx);

            let opened = CommandRegistry::dispatch_global(
                "audio.open",
                &json!({ "path": one_second }),
                None,
                cx,
            )
            .expect("audio.open");
            assert_eq!(opened["sample_rate"], 44_100);
            assert_eq!(opened["channels"], 1);
            assert_eq!(opened["sample_count"], 44_100);
            assert_eq!(opened["duration_ms"], 1000);

            let info = CommandRegistry::dispatch_global("audio.info", &json!({}), None, cx)
                .expect("audio.info");
            assert_eq!(info["ready"], true);
            assert_eq!(info["duration_ms"], 1000);

            let peaks_val = CommandRegistry::dispatch_global(
                "audio.peaks",
                &json!({ "start_ms": 0, "end_ms": 1000, "buckets": 64 }),
                None,
                cx,
            )
            .expect("audio.peaks");
            assert_eq!(peaks_val["buckets"], 64);

            let scrub =
                CommandRegistry::dispatch_global("audio.scrub", &json!({ "ms": 250 }), None, cx)
                    .expect("audio.scrub");
            assert_eq!(scrub["sample"], 11_025);
            assert_eq!(scrub["frames_read"], SCRUB_READ_FRAMES);

            let played = CommandRegistry::dispatch_global("audio.play_line", &json!({}), None, cx)
                .expect("audio.play_line");
            assert_eq!(played["playing"], true);
            let stopped = CommandRegistry::dispatch_global("audio.stop", &json!({}), None, cx)
                .expect("audio.stop");
            assert_eq!(stopped["playing"], false);
        });
    }
}
