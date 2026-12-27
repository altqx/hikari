use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use gpui::{
    App, BorrowAppContext, Context, Entity, Global, KeyDownEvent, WeakEntity, Window,
    WindowId as GpuiWindowId, point, px,
};
use hikari_audio_core::{
    AudioBox, AudioCacheSettings, DisplayAudio, PlayMode, SharedAudioPeaks, SourceError,
};
use hikari_audio_panel::{
    AUDIO_PANEL_ID, AudioLoading, AudioMinBodySink, AudioPanelShared, AudioPanelVideo,
    AudioPanelVideoHandle, AudioPanelView, ShownVideo, register_audio_panel,
};
use hikari_dock::DockWorkspace;
use hikari_document::DocumentTime;
use hikari_ffms2::IndexFileOf;
use hikari_panel_video::{OUTPUT_MENU_COMMAND, VideoPanelView, video_panel_in};
use hikari_seams::{AudioMetadata, AudioPeaksPort, MediaIndex, MediaTimeline};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, MediaSessionChanged, MediaSessionEntity,
    PanelRegistrationStore, TimingKeys, active_shell_window, media_session_in,
    register_panel_commands, shell_window_of, window_of_panel, window_value, windows_with_value,
};
use hikari_tools_ui::{set_audio_mark, timing_assistant::SyllableEnd};
use serde_json::{Value, json};

use crate::audio_open::{
    AudioOpen, AudioSources, AudioStep, TrackToOpen, cache_settings, dismiss_track_question,
    open_and_wait, open_in_background, share_in_background,
};
use crate::lifecycle::telemetry;
use crate::media_tabs::{audio_of_video, audio_settled, shown_media, update_shown_media};
use crate::panels::{PRESET_TIMING, current_preset, show_panel_without_focus};
use crate::window_media::{
    for_window, main_window, media_window, set_window_state, window_audio_panel, window_session,
    window_state, window_state_mut, window_video_panel,
};

const SCRUB_READ_FRAMES: i64 = 512;
const MAX_PEAK_BUCKETS: usize = 65_536;

/// The audio a shell window has open, and its dock.
pub struct AppAudioHandle {
    pub shared: AudioPanelShared,
    pub path: Option<PathBuf>,
    track: Option<i32>,
    from_video: bool,
    modified: Option<SystemTime>,
    read_with: Option<ReadOptions>,
    opening: Option<AudioOpen>,
    dock: Option<(WeakEntity<DockWorkspace>, GpuiWindowId)>,
}

/// The settings that change the audio itself: its delay in milliseconds, and whether all of it
/// is kept in memory.
type ReadOptions = (i32, bool);

impl AppAudioHandle {
    pub(crate) fn unload(&self) {
        self.set_loaded(None);
    }

    fn set_loaded(&self, audio: Option<Arc<DisplayAudio>>) {
        if let Ok(mut slot) = self.shared.audio.lock() {
            *slot = audio;
        }
    }

    pub(crate) fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    pub(crate) fn loaded(&self) -> Option<Arc<DisplayAudio>> {
        self.shared.audio.lock().ok()?.clone()
    }

    #[cfg(test)]
    pub(crate) fn set_track_for_test(&mut self, track: Option<i32>) {
        self.track = track;
    }
}

struct AudioServices {
    /// The active window's audio, for plugins.
    peaks: Arc<SharedAudioPeaks>,
    sources: AudioSources,
}

impl Global for AudioServices {}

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
    cx.set_global(AudioServices { peaks, sources });
    cx.set_global(TimingKeys(Rc::new(run_in_audio_panel)));
    cx.set_global(SyllableEnd(Rc::new(nudge_syllable_end)));
    add_window_audio(shared, cx);
}

pub(crate) fn add_window_audio(shared: AudioPanelShared, cx: &mut App) {
    set_window_state(shared.clone(), cx);
    let video = WindowVideo(media_window(cx));
    set_window_state(AudioPanelVideoHandle(Rc::new(video)), cx);
    set_window_state(
        AppAudioHandle {
            shared,
            path: None,
            track: None,
            from_video: false,
            modified: None,
            read_with: None,
            opening: None,
            dock: None,
        },
        cx,
    );
    follow_window_timeline(cx);
    crate::audio_player::add_window_sound(cx);
}

/// Makes the active window's audio the one plugins read.
pub(crate) fn publish_window_audio(cx: &mut App) {
    let audio = loaded_audio(cx);
    publish_peaks(audio, cx);
    crate::audio_player::publish_window_sound(cx);
}

/// The active window's audio, for the API.
pub(crate) fn shown_audio_peaks(cx: &App) -> Option<Arc<SharedAudioPeaks>> {
    cx.try_global::<AudioServices>()
        .map(|services| Arc::clone(&services.peaks))
}

fn publish_peaks(audio: Option<Arc<DisplayAudio>>, cx: &App) {
    if media_window(cx) == active_shell_window(cx)
        && let Some(services) = cx.try_global::<AudioServices>()
    {
        match audio {
            Some(audio) if !audio.finished() => services.peaks.set_loading(),
            audio => services.peaks.set_audio(audio),
        }
    }
}

fn nudge_syllable_end(delta_ms: i32, shift_following: bool, cx: &mut App) -> Option<bool> {
    window_audio_panel(cx)?.update(cx, |panel, cx| {
        panel.nudge_syllable_end(delta_ms, shift_following, cx)
    })
}

fn run_in_audio_panel(
    event: &KeyDownEvent,
    typing: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let panel = shell_window_of(window.window_handle().window_id(), cx)
        .and_then(|shell| for_window(shell, cx, |cx| window_audio_panel(cx)))
        .flatten();
    let Some(panel) = panel else {
        return false;
    };
    let timing_layout = shell_window_of(window.window_handle().window_id(), cx)
        .and_then(|shell| current_preset(shell, cx))
        .as_deref()
        == Some(PRESET_TIMING);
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

/// The Video panel of a shell window, as that window's Audio panel moves and pauses it.
struct WindowVideo(WindowId);

impl WindowVideo {
    fn show_frame(&self, cx: &mut App, frame: impl FnOnce(&MediaTimeline, i64) -> Option<i64>) {
        let Some(video) = video_panel_in(self.0, cx) else {
            return;
        };
        let target = media_session_in(self.0, cx).and_then(|media| {
            let timeline = media.read(cx).timeline();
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

impl AudioPanelVideo for WindowVideo {
    fn show_ms(&self, ms: i32, cx: &mut App) {
        self.show_frame(cx, |timeline, last| {
            let at = DocumentTime::from_microseconds(i64::from(ms.max(0)) * 1000);
            let frame = timeline.frame_timeline()?.frame_at_or_after(at);
            Some(frame.map_or(last, |frame| frame.value()))
        });
    }

    fn follow_ms(&self, ms: i32, cx: &mut App) {
        if !self.is_playing(cx) {
            self.show_frame(cx, |timeline, _| timeline.frame_at_ms(i64::from(ms)));
        }
    }

    fn is_playing(&self, cx: &App) -> bool {
        video_panel_in(self.0, cx).is_some_and(|video| video.read(cx).is_playing())
    }

    fn pause(&self, cx: &mut App) {
        if let Some(video) = video_panel_in(self.0, cx) {
            video.update(cx, |video, cx| {
                if video.is_playing() {
                    video.toggle_play_pause_opt(None, cx);
                }
            });
        }
    }
}

/// Keeps the Audio panels' video markers up with the video of their window.
pub fn follow_shown_video(cx: &mut App) {
    cx.observe_new(|_: &mut VideoPanelView, _, cx| {
        cx.observe_self(mark_shown_video).detach();
    })
    .detach();
    cx.observe_new(|_: &mut AudioPanelView, window, cx| {
        let Some(window) =
            window.and_then(|window| shell_window_of(window.window_handle().window_id(), cx))
        else {
            return;
        };
        cx.observe_self(move |audio, cx| set_audio_mark(window, audio.mark_ms(), cx))
            .detach();
        cx.on_release(move |_, cx| set_audio_mark(window, None, cx))
            .detach();
    })
    .detach();
}

/// Keeps the Audio panel's frame times and keyframes up with the open video.
fn follow_window_timeline(cx: &mut App) {
    let window = media_window(cx);
    let Some(media) = window_session(cx) else {
        return;
    };
    copy_media_timeline(&media, cx);
    cx.subscribe(&media, move |media, event: &MediaSessionChanged, cx| {
        if event.timeline_changed {
            for_window(window, cx, |cx| {
                copy_media_timeline(&media, cx);
                crate::generated_lines::follow_media(cx);
            });
        }
    })
    .detach();
}

fn mark_shown_video(video: &mut VideoPanelView, cx: &mut Context<VideoPanelView>) {
    let panel = cx.entity();
    let window = window_of_panel(&panel, cx).unwrap_or_else(|| media_window(cx));
    let frame = video.shown_frame(cx);
    let playing = video.is_playing();
    let shown = video
        .time_and_length_ms(cx)
        .zip(frame)
        .map(|((ms, _), frame)| ShownVideo {
            paused_frame: (!playing && !video.is_stopped()).then_some(frame),
            playing_ms: playing.then_some(ms),
        });
    for_window(window, cx, |cx| {
        if window_video_panel(cx).is_some_and(|current| current == panel)
            && let Some(audio) = window_audio_panel(cx)
        {
            audio.update(cx, |audio, cx| audio.set_shown_video(shown, cx));
        }
    });
}

fn copy_media_timeline(media: &Entity<MediaSessionEntity>, cx: &mut App) {
    let Some(shared) = window_state::<AppAudioHandle>(cx).map(|h| h.shared.clone()) else {
        return;
    };
    let timeline = media.read(cx).timeline().clone();
    if let Ok(mut slot) = shared.timeline.lock() {
        *slot = timeline;
    }
    if let Some(panel) = window_audio_panel(cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

/// Binds a weak reference to the main window's [`DockWorkspace`] so audio commands can show the panel.
pub fn bind_audio_dock(dock: &Entity<DockWorkspace>, cx: &mut App) {
    let main_window = dock.read(cx).main_window_id();
    let Some(window) = shell_window_of(main_window, cx) else {
        return;
    };
    let dock = dock.downgrade();
    for_window(window, cx, |cx| {
        if let Some(audio) = window_state_mut::<AppAudioHandle>(cx) {
            audio.dock = Some((dock.clone(), main_window));
        }
        let sink = AudioMinBodySink(Rc::new(move |body, window, cx| {
            if let Some(dock) = dock.upgrade() {
                dock.update(cx, |dock, cx| {
                    dock.set_panel_min_size(AUDIO_PANEL_ID, Some(body), window, cx);
                });
            }
        }));
        set_window_state(sink, cx);
    });
}

pub fn main_dock(cx: &App) -> Option<Entity<DockWorkspace>> {
    window_state::<AppAudioHandle>(cx)?
        .dock
        .as_ref()
        .and_then(|(dock, _)| dock.upgrade())
}

pub(crate) fn main_dock_window(cx: &App) -> Option<GpuiWindowId> {
    let (_, window) = window_state::<AppAudioHandle>(cx)?.dock.as_ref()?;
    Some(*window)
}

fn forget_audio_open(cx: &mut App) -> Option<AudioOpen> {
    window_state_mut::<AppAudioHandle>(cx)?.opening.take()
}

/// Drops an audio open that is still decoding.
fn cancel_audio_open(cx: &mut App) {
    if forget_audio_open(cx).is_some() {
        dismiss_track_question(cx);
        show_audio_loading(None, cx);
    }
}

/// Unloads the open audio from the peaks port, media timeline and Audio panel.
pub fn close_audio(cx: &mut App) {
    cancel_audio_open(cx);
    let Some(handle) = window_state_mut::<AppAudioHandle>(cx) else {
        return;
    };
    let had_audio = handle.path.take().is_some();
    handle.track = None;
    handle.from_video = false;
    handle.unload();
    crate::audio_player::silence(media_window(cx), cx);
    publish_peaks(None, cx);
    if let Some(media) = window_session(cx) {
        media.update(cx, |m, cx| m.update_timeline(|tl| tl.clear_audio(), cx));
    }
    if let Some(panel) = window_audio_panel(cx) {
        panel.update(cx, |view, cx| {
            view.stop_playback(cx);
            view.set_audio(None, cx);
        });
    }
    if had_audio {
        crate::freed_memory::return_soon(cx);
    }
}

/// Fills `peaks`, the instance in `ServiceRegistry`, from now on.
pub fn replace_audio_peaks(cx: &mut App, peaks: Arc<SharedAudioPeaks>) {
    if cx.has_global::<AudioServices>() {
        cx.global_mut::<AudioServices>().peaks = peaks;
    }
}

fn ensure_audio_panel_visible(window: Option<&mut Window>, cx: &mut App) {
    let Some(window) = window else {
        return;
    };
    let Some(dock) = main_dock(cx) else {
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
    show_panel_without_focus(&dock, AUDIO_PANEL_ID, window, cx);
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
    close_audio(cx);
    let started = Instant::now();
    let read = match audio_of_another_window(path, cx) {
        Some((audio, _)) => Ok(audio),
        None => {
            let (helper, settings) = open_settings(cx);
            open_and_wait(path, &helper, &settings)
        }
    };
    telemetry::audio_opened(usage_kind(path, false), started.elapsed(), read.is_ok(), cx);
    install_loaded_audio(path, read?, window, cx)
}

fn usage_kind(path: &Path, from_video: bool) -> &'static str {
    if AudioBox::is_dummy_name(&path.to_string_lossy()) {
        "dummy"
    } else if from_video {
        "from_video"
    } else {
        "file"
    }
}

fn open_settings(cx: &App) -> (PathBuf, AudioCacheSettings) {
    let sources = cx
        .try_global::<AudioServices>()
        .map(|services| services.sources.clone())
        .unwrap_or_default();
    let settings = cache_settings(sources.folders.as_ref(), cx);
    (sources.helper, settings)
}

fn read_options(cx: &App) -> ReadOptions {
    let settings = open_settings(cx).1;
    (settings.delay_ms, settings.ram)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// The same file as read to its end for another window, unless it or the settings that change it
/// are different now.
fn audio_of_another_window(path: &Path, cx: &App) -> Option<(Arc<DisplayAudio>, i32)> {
    let modified = Some(modified(path)?);
    let read_with = Some(read_options(cx));
    windows_with_value::<AppAudioHandle>(cx)
        .into_iter()
        .filter(|&window| window != media_window(cx))
        .filter_map(|window| window_value::<AppAudioHandle>(window, cx))
        .filter(|other| other.path.as_deref() == Some(path) && other.modified == modified)
        .filter(|other| other.read_with == read_with)
        .filter_map(|other| other.loaded().zip(other.track))
        .find(|(audio, _)| audio.finished())
}

/// Closes the open audio and opens `path` in the main window's Audio panel, unless other audio is
/// opened or closed meanwhile.
pub(crate) fn open_audio_file_with_track_in_background(
    path: PathBuf,
    track: Option<i32>,
    cx: &mut App,
) {
    decode_with_track_in_background(path, track, |_| {}, cx);
}

/// Opens the audio of a video. A video without audio leaves none open.
pub(crate) fn open_audio_of_video(video: &Path, cx: &mut App) {
    let audio = audio_of_video(&video.to_string_lossy());
    let path = PathBuf::from(&audio);
    let remembered = shown_media(cx)
        .filter(|media| {
            media.audio.is_empty() && audio_of_video(&media.video) == path.to_string_lossy()
        })
        .and_then(|media| media.audio_track)
        .filter(|&track| track >= 0);
    let track = remembered
        .or_else(|| index_of_shown_video(&path, cx).and_then(|index| index.audio_track()));
    let shared = audio_of_another_window(&path, cx)
        .filter(|(_, shared)| track.is_none_or(|track| track == *shared));
    show_when_read(
        path,
        remembered_track(&audio, track),
        shared,
        true,
        |_| {},
        cx,
    );
}

fn remembered_track(path: &str, track: Option<i32>) -> TrackToOpen {
    track
        .filter(|&track| track >= 0 && !AudioBox::is_dummy_name(path))
        .map_or(TrackToOpen::AskIfSeveral, TrackToOpen::Remembered)
}

/// Reads the open audio's track of `path` again, also when another window has it open.
pub(crate) fn reload_audio_in_background(path: PathBuf, cx: &mut App) {
    let open = window_state::<AppAudioHandle>(cx);
    let from_video = open.is_some_and(|audio| audio.from_video);
    let track = open
        .and_then(|audio| audio.track)
        .filter(|&track| track >= 0);
    let to_open = remembered_track(&path.to_string_lossy(), track);
    read_in_place(path, to_open, from_video, cx);
}

/// Switches the sound to another audio track of the shown video.
pub(crate) fn open_audio_track_of_video(video: PathBuf, track: i32, cx: &mut App) {
    let video_str = video.to_string_lossy().into_owned();
    update_shown_media(cx, |media| {
        if audio_of_video(&media.video) == video_str {
            media.audio.clear();
        }
        media.audio_track = Some(track);
    });
    read_in_place(video, TrackToOpen::Chosen(track), true, cx);
}

pub(crate) fn loaded_audio_track(cx: &App) -> Option<i32> {
    window_state::<AppAudioHandle>(cx)?
        .track
        .filter(|&track| track >= 0)
}

/// The audio track of `video` that is open or being read, if the open audio is this video's.
pub(crate) fn track_of_video_audio(video: &Path, cx: &App) -> Option<i32> {
    let audio = window_state::<AppAudioHandle>(cx)?;
    let is_of_video = match audio.path.as_deref() {
        Some(open) => open == video,
        None => audio.from_video,
    };
    audio.track.filter(|_| is_of_video)
}

/// Reads audio again and keeps the Audio panel where it is.
fn read_in_place(path: PathBuf, track: TrackToOpen, from_video: bool, cx: &mut App) {
    let place = window_audio_panel(cx).map(|panel| panel.read(cx).view_state().position_sample());
    show_when_read(path, track, None, from_video, |_| {}, cx);
    if let Some((panel, sample)) = window_audio_panel(cx).zip(place) {
        panel.update(cx, |panel, _| panel.start_next_audio_at(sample, true));
    }
}

pub(crate) fn decode_in_background(path: PathBuf, on_failure: fn(&mut App), cx: &mut App) {
    decode_with_track_in_background(path, None, on_failure, cx);
}

pub(crate) fn decode_with_track_in_background(
    path: PathBuf,
    track: Option<i32>,
    on_failure: fn(&mut App),
    cx: &mut App,
) {
    let path_str = path.to_string_lossy().into_owned();
    let track = track.filter(|&t| t >= 0 && !AudioBox::is_dummy_name(&path_str));
    let shared = audio_of_another_window(&path, cx)
        .filter(|(_, shared)| track.is_none_or(|track| track == *shared));
    let to_open = remembered_track(&path_str, track);
    show_when_read(path, to_open, shared, false, on_failure, cx);
}

fn show_when_read(
    path: PathBuf,
    track: TrackToOpen,
    shared: Option<(Arc<DisplayAudio>, i32)>,
    from_video: bool,
    on_failure: fn(&mut App),
    cx: &mut App,
) {
    if window_state::<AppAudioHandle>(cx).is_none() {
        return;
    }
    let panel = window_audio_panel(cx);
    let place = panel
        .as_ref()
        .map(|panel| panel.read(cx).view_state().position_sample());
    close_audio(cx);
    if let Some((panel, sample)) = panel.zip(place) {
        panel.update(cx, |panel, _| panel.start_next_audio_at(sample, false));
    }
    let window = media_window(cx);
    let source = path.clone();
    let kind = usage_kind(&path, from_video);
    let may_have_no_audio = from_video && !matches!(track, TrackToOpen::Chosen(_));
    let started = Instant::now();
    let mut installed = false;
    let mut follow = move |step: AudioStep, cx: &mut App| match step {
        AudioStep::Indexing { percent } => {
            show_audio_loading(Some(AudioLoading::Indexing(percent)), cx);
        }
        AudioStep::Reading {
            audio,
            progress,
            track,
        } => {
            if !installed {
                installed = true;
                install_in_main_window(&path, &audio, cx);
            }
            if track >= 0 {
                if let Some(handle) = window_state_mut::<AppAudioHandle>(cx) {
                    handle.track = Some(track);
                }
                update_shown_media(cx, |media| media.audio_track = Some(track));
            }
            show_audio_loading(Some(AudioLoading::Reading(progress)), cx);
        }
        AudioStep::Ready { audio, track } => {
            telemetry::audio_opened(kind, started.elapsed(), true, cx);
            forget_audio_open(cx);
            show_audio_loading(None, cx);
            if installed {
                audio_is_read(audio, cx);
            } else {
                install_in_main_window(&path, &audio, cx);
            }
            if let Some(handle) = window_state_mut::<AppAudioHandle>(cx) {
                handle.track = Some(track);
            }
            if track >= 0 {
                update_shown_media(cx, |media| media.audio_track = Some(track));
            }
        }
        AudioStep::Failed { declined, error } => {
            let no_failure = match error {
                None | Some(SourceError::Cancelled) => true,
                Some(SourceError::Unsupported) => may_have_no_audio,
                Some(_) => false,
            };
            if !no_failure {
                telemetry::audio_opened(kind, started.elapsed(), false, cx);
            }
            close_audio(cx);
            if !declined {
                on_failure(cx);
            }
            audio_settled(cx);
        }
    };
    let on_step = move |step: AudioStep, cx: &mut App| {
        for_window(window, cx, |cx| follow(step, cx));
    };
    let opening = match shared {
        Some((audio, track)) => share_in_background(audio, track, on_step, cx),
        None => {
            let (helper, settings) = open_settings(cx);
            let index = index_of_shown_video(&source, cx);
            open_in_background(&source, track, index, &helper, settings, on_step, cx)
        }
    };
    if let Some(handle) = window_state_mut::<AppAudioHandle>(cx) {
        handle.opening = Some(opening);
        handle.from_video = from_video;
        if let TrackToOpen::Chosen(track) | TrackToOpen::Remembered(track) = track {
            handle.track = Some(track);
        }
    }
}

fn index_of_shown_video(path: &Path, cx: &App) -> Option<MediaIndex> {
    let session = window_session(cx)?;
    let timeline = session.read(cx).timeline();
    timeline
        .video_index()
        .filter(|_| timeline.video_path() == Some(path))
        .cloned()
}

fn install_in_main_window(path: &Path, audio: &Arc<DisplayAudio>, cx: &mut App) {
    let in_window = main_window(cx).and_then(|window| {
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
    publish_peaks(Some(audio), cx);
    if let Some(panel) = window_audio_panel(cx) {
        panel.update(cx, |panel, cx| panel.audio_loaded(cx));
    }
}

fn show_audio_loading(loading: Option<AudioLoading>, cx: &mut App) {
    let Some(handle) = window_state::<AppAudioHandle>(cx) else {
        return;
    };
    if let Ok(mut slot) = handle.shared.loading.lock() {
        *slot = loading;
    }
    if let Some(panel) = window_audio_panel(cx) {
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

    let read_with = read_options(cx);
    let handle = window_state_mut::<AppAudioHandle>(cx)
        .ok_or_else(|| "AppAudioHandle is not installed".to_owned())?;
    handle.read_with = Some(read_with);
    handle.path = Some(path.to_path_buf());
    handle.modified = modified(path);
    handle.set_loaded(Some(Arc::clone(&audio)));
    if let Ok(mut tl) = handle.shared.timeline.lock() {
        tl.set_audio(Some(path.to_path_buf()), meta);
    }
    publish_peaks(Some(Arc::clone(&audio)), cx);
    if let Some(media) = window_session(cx) {
        media.update(cx, |m, cx| {
            m.update_timeline(|tl| tl.set_audio(Some(path.to_path_buf()), meta), cx);
        });
    }

    ensure_audio_panel_visible(window, cx);
    if let Some(panel) = window_audio_panel(cx) {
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
    window_state::<AppAudioHandle>(cx)?.loaded()
}

pub(crate) fn has_audio(cx: &App) -> bool {
    loaded_audio(cx).is_some()
}

/// Registers L4 audio commands (`audio.open`, `audio.info`, `audio.peaks`, `audio.set_spectrum`,
/// `audio.scroll_zoom`, `audio.scrub`, `audio.play_line`, `audio.stop`) in `CommandRegistry`.
pub fn register_app_audio_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    register_panel_commands::<AudioPanelView>(cx);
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

        reg.register_handler(OUTPUT_MENU_COMMAND, |args, window, cx| {
            let at = |axis| args.get(axis).and_then(Value::as_f64).unwrap_or_default() as f32;
            let anchor = point(px(at("x")), px(at("y")));
            if let Some((panel, window)) = window_audio_panel(cx).zip(window) {
                panel.update(cx, |panel, cx| panel.open_output_menu(anchor, window, cx));
            }
            Ok(Value::Null)
        });

        reg.register_handler("audio.info", |_args, _window, cx| {
            if let Some(audio) = loaded_audio(cx) {
                let meta = audio_metadata(&audio);
                Ok(json!({
                    "ready": true,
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
                .try_global::<AudioServices>()
                .map(|services| Arc::clone(&services.peaks))
                .ok_or_else(|| CommandError::Execution("audio is not installed".into()))?;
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
            if let Some(panel) = window_audio_panel(cx) {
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
            if let Some(panel) = window_audio_panel(cx) {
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
            let mut buf = vec![0i16; SCRUB_READ_FRAMES as usize * channels];
            audio.read_frames(sample, SCRUB_READ_FRAMES, &mut buf);

            if let Some(handle) = window_state::<AppAudioHandle>(cx)
                && let Ok(mut clock) = handle.shared.clock.lock()
            {
                clock.seek_ms(ms, Instant::now());
            }
            ensure_audio_panel_visible(window, cx);
            if let Some(panel) = window_audio_panel(cx) {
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
            if let Some(panel) = window_audio_panel(cx) {
                let played = panel.update(cx, |view, cx| view.play_mode(PlayMode::Line, cx));
                let range = panel.read(cx).last_play_range();
                Ok(json!({
                    "playing": played,
                    "start_sample": range.map(|r| r.start),
                    "count_samples": range.map(|r| r.count),
                }))
            } else if let Some(handle) = window_state::<AppAudioHandle>(cx) {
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
            if let Some(panel) = window_audio_panel(cx) {
                panel.update(cx, |view, cx| view.stop_playback(cx));
            } else if let Some(handle) = window_state::<AppAudioHandle>(cx)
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
    use gpui::AppContext as _;
    use hikari_ass::load_ass;
    use hikari_document::{LineId, Selection, SubtitleDocument};
    use hikari_shell::{
        DocumentSessionEntity, SharedSessionEntity, SharedSessionHandle, WorkspaceEntity,
        WorkspaceHandle, install_shell_globals, register_shell_window,
    };
    use hikari_tools_ui::register_timing_helper_commands;

    use super::*;
    use crate::window_media;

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

    #[gpui::test]
    fn end_frame_keys_move_the_syllable_end_and_another_line_starts_at_its_first_syllable(
        cx: &mut gpui::TestAppContext,
    ) {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,,{\\k100}ka{\\k100}ra{\\k100}o\n\
            Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,{\\k100}ke{\\k100}ko\n";
        let (panel, session, lines) = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let shared = cx.new(|cx| {
                let mut shared = SharedSessionEntity::new();
                shared.bind_workspace(&workspace, cx);
                shared
            });
            cx.set_global(SharedSessionHandle(shared));
            let session = workspace.update(cx, |workspace, cx| {
                let document = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
                let document = workspace.create_unsaved(document, cx);
                workspace.set_active(document, cx);
                workspace.session_entity(document).expect("open")
            });
            let lines: Vec<_> = {
                let session = session.read(cx).session();
                session.document().lines().map(|line| line.id).collect()
            };
            select(&session, lines[0], cx);
            let peaks = Arc::new(SharedAudioPeaks::new());
            install_audio_wiring(cx, peaks, AudioSources::default());
            cx.update_global::<CommandRegistry, _>(|commands, _| {
                register_timing_helper_commands(commands);
            });
            let shared = window_state::<AppAudioHandle>(cx).expect("audio");
            let shared = shared.shared.clone();
            let panel = cx.new(|cx| AudioPanelView::new(shared, cx));
            let audio = AudioBox::dummy_name(480_000);
            open_audio_file(Path::new(&audio), None, cx).expect("the dummy opens");
            panel.update(cx, |panel, cx| panel.set_karaoke_mode(true, cx));
            (panel, session, lines)
        });
        let run = |id: &str| {
            cx.update(|cx| {
                CommandRegistry::dispatch_global(id, &json!({}), None, cx).expect("runs");
            });
            cx.run_until_parked();
            cx.update(|cx| {
                let session = session.read(cx).session();
                let line = session.document().line(lines[0]).expect("a line");
                let end_ms = line.end.value.microseconds() / 1000;
                (String::from_utf8_lossy(&line.text).into_owned(), end_ms)
            })
        };

        let earlier = run("GLOBAL_END_FRAME_EARLIER");
        assert_eq!(earlier, (r"{\k99}ka{\k101}ra{\k100}o".to_owned(), 3_000));
        let later = run("GLOBAL_END_LATER_SHIFT_FOLLOWING");
        assert_eq!(later, (r"{\k100}ka{\k101}ra{\k99}o".to_owned(), 3_000));

        cx.update(|cx| {
            panel.update(cx, |panel, cx| panel.step_active_line(1, cx));
            assert_eq!(panel.read(cx).karaoke().current, 1);
            select(&session, lines[1], cx);
        });
        cx.run_until_parked();
        cx.update(|cx| assert_eq!(panel.read(cx).karaoke().current, 0));
    }

    fn select(session: &Entity<DocumentSessionEntity>, line: LineId, cx: &mut App) {
        session.update(cx, |session, cx| {
            session.update_session(cx, |session| session.set_selection(Selection::single(line)));
        });
    }

    #[gpui::test]
    fn windows_with_the_same_audio_share_it_until_the_last_of_them_closes(
        cx: &mut gpui::TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("hikari-shared-audio-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("shared.mka");
        fs::write(&path, "read by the first window only").expect("write");
        let read = open_and_wait(
            Path::new(&AudioBox::dummy_name(4_800)),
            Path::new(""),
            &AudioCacheSettings::default(),
        )
        .expect("the dummy opens");
        let windows = [0, 1, 2].map(|_| cx.add_window(|_, _| gpui::Empty));
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            cx.set_global(WorkspaceHandle(workspace.clone()));
            window_media::install(cx);
            install_audio_wiring(
                cx,
                Arc::new(SharedAudioPeaks::new()),
                AudioSources::default(),
            );
        });
        let shells = windows.map(|window| {
            window
                .update(cx, |_, window, cx| {
                    let shell = register_shell_window(window, cx);
                    window_media::open_window_media(shell, cx);
                    shell
                })
                .expect("open")
        });
        cx.update(|cx| {
            for_window(shells[0], cx, |cx| {
                install_loaded_audio(&path, read, None, cx).expect("the first window shows it");
                window_state_mut::<AppAudioHandle>(cx).expect("audio").track = Some(0);
            });
        });
        let opened = cx.update(|cx| {
            for_window(shells[1], cx, |cx| {
                open_audio_file(&path, None, cx).map(drop)
            })
        });
        assert_eq!(opened, Some(Ok(())));
        let [first, second] = [shells[0], shells[1]].map(|shell| {
            let audio = cx.update(|cx| for_window(shell, cx, |cx| loaded_audio(cx)));
            Arc::downgrade(&audio.flatten().expect("audio"))
        });
        assert!(first.ptr_eq(&second));
        workspace.update(cx, |workspace, cx| {
            workspace.activate_window(shells[2], cx);
        });

        for (window, still_loaded) in [(windows[0], true), (windows[1], false)] {
            window
                .update(cx, |_, window, _| window.remove_window())
                .expect("open");
            cx.run_until_parked();
            assert_eq!(first.upgrade().is_some(), still_loaded);
        }
        let _ = fs::remove_dir_all(dir);
    }
}
