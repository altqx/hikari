use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use gpui::{
    App, BorrowAppContext, Context, Entity, Global, KeyDownEvent, WeakEntity, Window,
    WindowId as GpuiWindowId,
};
use hikari_audio_core::{AudioBox, DisplayAudio, PlayMode, SharedAudioPeaks, ram_audio_store};
use hikari_audio_panel::{
    AUDIO_PANEL_ID, AudioMinBodySink, AudioPanelShared, AudioPanelVideo, AudioPanelVideoHandle,
    AudioPanelView, ShownVideo, register_audio_panel,
};
use hikari_dock::DockWorkspace;
use hikari_document::DocumentTime;
use hikari_ffms2::IndexFileOf;
use hikari_panel_video::{VideoPanelView, video_panel_in};
use hikari_seams::{AudioMetadata, AudioPeaksPort, MediaTimeline};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, MediaSessionChanged, MediaSessionEntity,
    PanelRegistrationStore, TimingKeys, active_shell_window, media_session_in, shell_window_of,
    window_of_panel, window_value, windows_with_value,
};
use hikari_tools_ui::set_audio_mark;
use serde_json::{Value, json};

use crate::media_tabs::{audio_of_video, audio_settled};
use crate::panels::{PRESET_TIMING, current_preset};
use crate::window_media::{
    for_window, main_window, media_window, set_window_state, window_audio_panel, window_session,
    window_state, window_state_mut, window_video_panel,
};

const MAX_WAV_BYTES: u64 = 256 << 20;
const DECODE_CHUNK_FRAMES: usize = 16_384;
const SCRUB_READ_FRAMES: i64 = 512;
const MAX_PEAK_BUCKETS: usize = 65_536;

/// The audio a shell window has open, and its dock.
pub struct AppAudioHandle {
    pub shared: AudioPanelShared,
    pub path: Option<PathBuf>,
    modified: Option<SystemTime>,
    open_request: u64,
    opening: bool,
    dock: Option<(WeakEntity<DockWorkspace>, GpuiWindowId)>,
}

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
        self.opening
    }

    pub(crate) fn loaded(&self) -> Option<Arc<DisplayAudio>> {
        self.shared.audio.lock().ok()?.clone()
    }
}

struct AudioServices {
    /// The active window's audio, for plugins.
    peaks: Arc<SharedAudioPeaks>,
    index_file: Option<IndexFileOf>,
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
pub fn install_audio_wiring(
    cx: &mut App,
    peaks: Arc<SharedAudioPeaks>,
    index_file: Option<IndexFileOf>,
) {
    let shared = AudioPanelShared::default();
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
            register_audio_panel(panels, shared.clone());
        });
    }
    cx.set_global(AudioServices { peaks, index_file });
    cx.set_global(TimingKeys(Rc::new(run_in_audio_panel)));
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
            modified: None,
            open_request: 0,
            opening: false,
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
        services.peaks.set_audio(audio);
    }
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
            for_window(window, cx, |cx| copy_media_timeline(&media, cx));
        }
    })
    .detach();
}

fn mark_shown_video(video: &mut VideoPanelView, cx: &mut Context<VideoPanelView>) {
    let panel = cx.entity();
    let window = window_of_panel(&panel, cx).unwrap_or_else(|| media_window(cx));
    let frame = video.shown_frame(cx);
    let shown = video
        .time_and_length_ms(cx)
        .zip(frame)
        .map(|((ms, _), frame)| ShownVideo {
            frame,
            playing_ms: video.is_playing().then_some(ms),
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

/// Drops an audio open that is still decoding.
pub(crate) fn cancel_audio_open(cx: &mut App) {
    begin_open(cx);
}

/// Unloads the open audio from the peaks port, media timeline and Audio panel.
pub fn close_audio(cx: &mut App) {
    let Some(handle) = window_state_mut::<AppAudioHandle>(cx) else {
        return;
    };
    handle.path = None;
    handle.open_request += 1;
    handle.opening = false;
    handle.unload();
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
    dock.update(cx, |dock, cx| {
        let _ = dock.show_panel(AUDIO_PANEL_ID, window, cx);
    });
}

fn regular_file_metadata(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::metadata(path).map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("not a regular file: {}", path.display()));
    }
    Ok(meta)
}

fn decode_wav_pcm16(path: &Path) -> Result<Arc<DisplayAudio>, String> {
    let meta = regular_file_metadata(path)?;
    if meta.len() > MAX_WAV_BYTES {
        return Err(format!(
            "WAV file {} exceeds {} byte safety limit",
            path.display(),
            MAX_WAV_BYTES
        ));
    }
    let file = File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_WAV_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_WAV_BYTES {
        return Err(format!(
            "WAV file {} exceeds {} byte safety limit",
            path.display(),
            MAX_WAV_BYTES
        ));
    }
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("invalid RIFF/WAVE header in {}", path.display()));
    }

    let mut fmt_channels: Option<u16> = None;
    let mut fmt_sample_rate: Option<u32> = None;
    let mut fmt_bits: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    let mut offset: usize = 12;
    while let Some(header) = bytes.get(offset..offset.saturating_add(8)) {
        let chunk_id = &header[0..4];
        let chunk_size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let payload_start = offset
            .checked_add(8)
            .ok_or_else(|| "WAV chunk offset overflow".to_owned())?;
        let payload_end = payload_start
            .checked_add(chunk_size)
            .ok_or_else(|| "WAV chunk size overflow".to_owned())?;
        let payload = bytes
            .get(payload_start..payload_end)
            .ok_or_else(|| "truncated WAV chunk payload".to_owned())?;

        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err("WAV fmt chunk too short".to_owned());
            }
            let audio_format = u16::from_le_bytes([payload[0], payload[1]]);
            if audio_format != 1 {
                return Err(format!(
                    "unsupported WAV audio format {audio_format} (expected PCM 1)"
                ));
            }
            fmt_channels = Some(u16::from_le_bytes([payload[2], payload[3]]));
            fmt_sample_rate = Some(u32::from_le_bytes([
                payload[4], payload[5], payload[6], payload[7],
            ]));
            fmt_bits = Some(u16::from_le_bytes([payload[14], payload[15]]));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        let padded = chunk_size
            .checked_add(chunk_size & 1)
            .ok_or_else(|| "WAV chunk padding overflow".to_owned())?;
        offset = payload_start
            .checked_add(padded)
            .ok_or_else(|| "WAV cursor overflow".to_owned())?;
    }

    let channels = fmt_channels.ok_or_else(|| "WAV missing fmt chunk".to_owned())?;
    if !(1..=8).contains(&channels) {
        return Err(format!("unsupported WAV channel count {channels}"));
    }
    let sample_rate_u32 = fmt_sample_rate.ok_or_else(|| "WAV missing sample rate".to_owned())?;
    let sample_rate = i32::try_from(sample_rate_u32)
        .ok()
        .filter(|&r| r > 0)
        .ok_or_else(|| format!("invalid WAV sample rate {sample_rate_u32}"))?;
    let bits = fmt_bits.ok_or_else(|| "WAV missing bit depth".to_owned())?;
    if bits != 16 {
        return Err(format!("unsupported WAV bit depth {bits} (expected 16)"));
    }
    let data = data_slice.ok_or_else(|| "WAV missing data chunk".to_owned())?;

    let frame_bytes = usize::from(channels)
        .checked_mul(2)
        .ok_or_else(|| "WAV frame size overflow".to_owned())?;
    if frame_bytes == 0 || !data.len().is_multiple_of(frame_bytes) {
        return Err("WAV data size is not frame-aligned".to_owned());
    }
    let frame_count = (data.len() / frame_bytes) as i64;
    if frame_count <= 0 {
        return Err("WAV file contains zero audio frames".to_owned());
    }

    let ch = i32::from(channels);
    let display = Arc::new(DisplayAudio::new(
        sample_rate,
        frame_count,
        Some(ram_audio_store(ch)),
    ));
    let mut pcm = Vec::with_capacity(DECODE_CHUNK_FRAMES * usize::from(channels));
    for chunk in data.chunks(DECODE_CHUNK_FRAMES * frame_bytes) {
        pcm.clear();
        for pair in chunk.as_chunks::<2>().0 {
            pcm.push(i16::from_le_bytes(*pair));
        }
        let frames = (chunk.len() / frame_bytes) as i64;
        if !display.append_frames(&pcm, frames, ch) {
            return Err("failed appending decoded WAV frames".to_owned());
        }
    }
    display.finish();
    Ok(display)
}

#[cfg(feature = "vcpkg")]
pub fn decode_ffms2_audio(
    path: &Path,
    index_file: Option<&IndexFileOf>,
) -> Result<Arc<DisplayAudio>, String> {
    use hikari_ffms2::index_file::{first_audio_track, read_or_index};
    use hikari_ffms2::media::{AudioSource, Delay, Indexer, init};

    regular_file_metadata(path)?;
    let path_str = path
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 audio path: {}", path.display()))?;
    let path_bytes = path_str.as_bytes();
    init();

    let indexer = Indexer::open(path_bytes).map_err(|e| {
        format!(
            "FFMS2 indexer open failed: {}",
            String::from_utf8_lossy(&e.0)
        )
    })?;
    let track = first_audio_track(&indexer)
        .ok_or_else(|| format!("no audio track in {}", path.display()))?;
    let file = index_file.map(|name| name(path, track));
    let index = read_or_index(
        path,
        indexer,
        Some(track),
        file.as_deref(),
        true,
        &mut |_, _| true,
    )
    .map_err(|e| format!("FFMS2 indexing failed: {}", String::from_utf8_lossy(&e.0)))?;
    let mut source = AudioSource::open(path_bytes, track, &index, Delay::FirstVideoTrack)
        .map_err(|e| format!("FFMS2 audio open failed: {}", String::from_utf8_lossy(&e.0)))?;
    source.output_display().map_err(|e| {
        format!(
            "FFMS2 output_display failed: {}",
            String::from_utf8_lossy(&e.0)
        )
    })?;
    let props = source.properties();
    if props.sample_rate <= 0 || props.sample_count <= 0 {
        return Err(format!(
            "invalid FFMS2 audio properties in {}",
            path.display()
        ));
    }
    let out_channels: i32 = if props.channels > 1 { 2 } else { 1 };
    let frame_bytes = source.frame_bytes();
    if frame_bytes == 0 {
        return Err("FFMS2 reported zero audio frame bytes".to_owned());
    }

    let display = Arc::new(DisplayAudio::new(
        props.sample_rate,
        props.sample_count,
        Some(ram_audio_store(out_channels)),
    ));
    let mut raw = vec![0u8; DECODE_CHUNK_FRAMES * frame_bytes];
    let mut pcm = Vec::with_capacity(DECODE_CHUNK_FRAMES * out_channels as usize);
    let mut cursor: i64 = 0;
    while cursor < props.sample_count {
        let count = (props.sample_count - cursor).min(DECODE_CHUNK_FRAMES as i64);
        let byte_len = count as usize * frame_bytes;
        source
            .read(&mut raw[..byte_len], cursor, count)
            .map_err(|e| format!("FFMS2 audio read failed: {}", String::from_utf8_lossy(&e.0)))?;
        pcm.clear();
        for pair in raw[..byte_len].as_chunks::<2>().0 {
            pcm.push(i16::from_le_bytes(*pair));
        }
        if !display.append_frames(&pcm, count, out_channels) {
            return Err("failed appending FFMS2 audio frames".to_owned());
        }
        cursor += count;
    }
    display.finish();
    Ok(display)
}

#[cfg(not(feature = "vcpkg"))]
pub fn decode_ffms2_audio(
    path: &Path,
    _index_file: Option<&IndexFileOf>,
) -> Result<Arc<DisplayAudio>, String> {
    regular_file_metadata(path)?;
    Err(format!(
        "container audio decoding for {} requires the hikari-ffms2/vcpkg feature; use a 16-bit PCM .wav file",
        path.display()
    ))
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

fn decode_audio(
    path: &Path,
    index_file: Option<&IndexFileOf>,
) -> Result<Arc<DisplayAudio>, String> {
    if let Some(dummy) = AudioBox::dummy_audio(&path.to_string_lossy()) {
        return Ok(Arc::new(dummy));
    }
    let is_wav = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    if is_wav {
        decode_wav_pcm16(path)
    } else {
        decode_ffms2_audio(path, index_file)
    }
}

/// Decodes `path` into [`DisplayAudio`], updates `SharedAudioPeaks` + `MediaSessionEntity`, and mounts/updates `AudioPanelView`.
pub fn open_audio_file(
    path: &Path,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<AudioMetadata, String> {
    let index_file = begin_open(cx).1;
    let audio = match audio_of_another_window(path, cx) {
        Some(audio) => audio,
        None => decode_audio(path, index_file.as_ref())?,
    };
    install_loaded_audio(path, audio, window, cx)
}

/// Makes every earlier open that is still decoding stale.
fn begin_open(cx: &mut App) -> (u64, Option<IndexFileOf>) {
    let Some(handle) = window_state_mut::<AppAudioHandle>(cx) else {
        return (0, None);
    };
    handle.open_request += 1;
    handle.opening = false;
    let request = handle.open_request;
    let services = cx.try_global::<AudioServices>();
    let index_file = services.and_then(|services| services.index_file.clone());
    (request, index_file)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// The same file as decoded for another window, unless it has changed since.
fn audio_of_another_window(path: &Path, cx: &App) -> Option<Arc<DisplayAudio>> {
    let modified = Some(modified(path)?);
    windows_with_value::<AppAudioHandle>(cx)
        .into_iter()
        .filter(|&window| window != media_window(cx))
        .filter_map(|window| window_value::<AppAudioHandle>(window, cx))
        .find(|other| other.path.as_deref() == Some(path) && other.modified == modified)?
        .loaded()
}

/// Decodes `path` on the background executor, then installs it in the main window's Audio panel,
/// unless other audio was opened or the audio was closed meanwhile.
pub fn open_audio_file_in_background(path: PathBuf, cx: &mut App) {
    decode_in_background(path, |_| {}, cx);
}

/// Opens the audio of a video, or closes the audio when the video has none.
pub(crate) fn open_audio_of_video(video: &Path, cx: &mut App) {
    let audio = audio_of_video(&video.to_string_lossy());
    decode_in_background(PathBuf::from(audio), close_audio, cx);
}

pub(crate) fn decode_in_background(path: PathBuf, on_failure: fn(&mut App), cx: &mut App) {
    let (request, index_file) = begin_open(cx);
    if let Some(handle) = window_state_mut::<AppAudioHandle>(cx) {
        handle.opening = true;
    }
    let window = media_window(cx);
    let shared = audio_of_another_window(&path, cx);
    cx.spawn(async move |cx| {
        let decoded = match shared {
            Some(audio) => Ok(audio),
            None => {
                let decode_path = path.clone();
                cx.background_executor()
                    .spawn(async move { decode_audio(&decode_path, index_file.as_ref()) })
                    .await
            }
        };
        cx.update(|cx| {
            for_window(window, cx, |cx| {
                show_decoded(request, &path, decoded, on_failure, cx);
            });
        });
    })
    .detach();
}

fn show_decoded(
    request: u64,
    path: &Path,
    decoded: Result<Arc<DisplayAudio>, String>,
    on_failure: fn(&mut App),
    cx: &mut App,
) {
    match window_state_mut::<AppAudioHandle>(cx) {
        Some(handle) if handle.open_request == request => handle.opening = false,
        _ => return,
    }
    let audio = match decoded {
        Ok(audio) => audio,
        Err(err) => {
            eprintln!("audio open skipped: {err}");
            on_failure(cx);
            audio_settled(cx);
            return;
        }
    };
    let installed = match main_window(cx) {
        Some(window) => window
            .update(cx, |_, window, cx| {
                install_loaded_audio(path, Arc::clone(&audio), Some(window), cx)
            })
            .unwrap_or_else(|_| install_loaded_audio(path, audio, None, cx)),
        None => install_loaded_audio(path, audio, None, cx),
    };
    if let Err(err) = installed {
        eprintln!("audio open skipped: {err}");
    }
}

fn install_loaded_audio(
    path: &Path,
    audio: Arc<DisplayAudio>,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<AudioMetadata, String> {
    let meta = audio_metadata(&audio);

    let handle = window_state_mut::<AppAudioHandle>(cx)
        .ok_or_else(|| "AppAudioHandle is not installed".to_owned())?;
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
    use std::path::PathBuf;

    use gpui::AppContext as _;
    use hikari_audio_core::wav_bytes_16bit_mono;
    use hikari_shell::{
        WorkspaceEntity, WorkspaceHandle, install_shell_globals, register_shell_window,
    };

    use super::*;
    use crate::window_media;

    fn write_temp_wav(name: &str, sample_rate: i32, frames: usize) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hikari-audio-wiring-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("tone.wav");
        let samples: Vec<i16> = (0..frames)
            .map(|i| ((i as f64 * 0.08).sin() * 18_000.0) as i16)
            .collect();
        let bytes = wav_bytes_16bit_mono(sample_rate, &samples).expect("valid wav");
        fs::write(&path, bytes).expect("write wav");
        path
    }

    #[gpui::test]
    fn audio_commands_open_a_linked_wav_query_peaks_and_scrub(cx: &mut gpui::TestAppContext) {
        let wav_path = write_temp_wav("commands", 48_000, 48_000);
        #[cfg(unix)]
        let wav_path = {
            let path = wav_path.with_file_name("link.wav");
            let _ = fs::remove_file(&path);
            std::os::unix::fs::symlink(&wav_path, &path).expect("create symlink");
            path
        };

        cx.update(|cx| {
            install_shell_globals(cx);
            let peaks = Arc::new(SharedAudioPeaks::new());
            install_audio_wiring(cx, peaks, None);
            register_app_audio_commands(cx);

            let opened = CommandRegistry::dispatch_global(
                "audio.open",
                &json!({ "path": wav_path.to_string_lossy() }),
                None,
                cx,
            )
            .expect("audio.open");
            assert_eq!(opened["sample_rate"], 48_000);
            assert_eq!(opened["channels"], 1);
            assert_eq!(opened["sample_count"], 48_000);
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
            assert_eq!(scrub["sample"], 12_000);
            assert_eq!(scrub["frames_read"], SCRUB_READ_FRAMES);

            let played = CommandRegistry::dispatch_global("audio.play_line", &json!({}), None, cx)
                .expect("audio.play_line");
            assert_eq!(played["playing"], true);
            let stopped = CommandRegistry::dispatch_global("audio.stop", &json!({}), None, cx)
                .expect("audio.stop");
            assert_eq!(stopped["playing"], false);
        });

        let _ = fs::remove_dir_all(wav_path.parent().expect("temp dir"));
    }

    #[gpui::test]
    fn windows_with_the_same_audio_share_it_until_the_last_of_them_closes(
        cx: &mut gpui::TestAppContext,
    ) {
        let wav_path = write_temp_wav("shared", 48_000, 4_800);
        let windows = [0, 1, 2].map(|_| cx.add_window(|_, _| gpui::Empty));
        let workspace = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            cx.set_global(WorkspaceHandle(workspace.clone()));
            window_media::install(cx);
            install_audio_wiring(cx, Arc::new(SharedAudioPeaks::new()), None);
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
        let [first, second] = [shells[0], shells[1]].map(|shell| {
            let opened = cx.update(|cx| {
                for_window(shell, cx, |cx| {
                    open_audio_file(&wav_path, None, cx).expect("audio opens");
                    Arc::downgrade(&loaded_audio(cx).expect("audio"))
                })
            });
            opened.expect("the window is open")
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
        let _ = fs::remove_dir_all(wav_path.parent().expect("temp dir"));
    }
}
