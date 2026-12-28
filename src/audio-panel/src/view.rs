use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, Bounds, Context, CursorStyle, Div, Entity, EntityId, EventEmitter,
    FocusHandle, Focusable, Global, KeyDownEvent, Keystroke, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, RenderImage, ScrollEvent, SharedString, Subscription, Task,
    WeakEntity, Window, accesskit, canvas, div, prelude::*, px,
};
use hikari_audio_core::{
    AudioAdjacent, AudioCommitRequest, AudioDisplayOptions, AudioKaraoke, AudioKaraokeMarks,
    AudioLineSpan, AudioLiveSettings, AudioTiming, AudioTimingOptions, AudioTimingSelection,
    AudioVideoFrame, AudioView, DisplayAudio, KaraokeCharClass, KaraokeLine, KaraokeMousePort,
    KaraokeTap, PlayMode, PlayRange, SPECTRUM_BACKGROUND_DEFAULT, SPECTRUM_DOUBLE_LENGTH,
    SPECTRUM_ECHO_DEFAULT, SPECTRUM_INNER_DEFAULT, STOP_AFTER_END_SAMPLES, SpectrumCurve,
    TimingKeysEverywhere, audio_cursor, audio_scale_from_slider, commit_audio_times, follow_cursor,
    karaoke_overlay, karaoke_syllables_played, legacy_add_lead, legacy_inactive_lines,
    legacy_karaoke_zoom, legacy_key_from_position, legacy_play_range, legacy_play_request,
    line_selection_with_duration, touches_audio_setting,
};
use hikari_dock::{BasePanel, Panel, PanelEvent, PanelState};
use hikari_document::{
    DocumentId, DocumentSession, Line, LineId, Selection, SessionDiff, SessionSerial,
};
use hikari_hss_session::HssBinding;
use hikari_i18n::FluentArgs;
use hikari_seams::{AudioMetadata, MediaTimeline, PlaybackClock};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::line_advance::note_line_advanced;
use hikari_shell::{
    CommandError, CommandRegistry, ContextMenuEvent, ContextMenuSpec, EmptyStateView, HotkeyWindow,
    I18nEntity, I18nHandle, KeymapChanged, KeymapHandle, LocaleChanged, MenuItem, PanelCommands,
    PlayingWindow, SettingsChanged, SettingsEntity, SettingsHandle, SharedSessionHandle,
    ShownLines, WorkspaceHandle, active_shell_window, active_theme, context_menu_for,
    is_playback_taken, offer_panel_commands, panel_in, shared_session, show_context_menu,
    shown_keys, shown_lines, shown_session, take_playback, window_of_panel, window_or_app_value,
    window_value,
};
use hikari_theme::ThemeRole;

use crate::buttons;
use crate::paint::{AudioTextCache, TextWidth, apply_theme_audio_colours, audio_text_width_cached};
use crate::spectrum_tiles::{
    MAX_CACHED_TILES, SPECTRUM_TILE_WIDTH, SpectrumTileCache, SpectrumTileKey,
};

mod back_to_line;
mod button_row;
mod canvas_cache;
mod level_menus;
mod mouse;
mod onsets;
mod panel_menus;
mod scroll_track;
mod slider_column;
mod syllable_edit;
mod tap;
mod tap_calibration;
mod tap_menu;
mod waveform_cache;

pub use level_menus::output_devices_changed;

use button_row::{
    AudioButtonRowView, ButtonRowSnapshot, OutputDeviceLabel, PLAY_AROUNDS, RowFold, SLIDERS,
    SplitFaceBounds,
};
use canvas_cache::{
    AudioBackdropView, AudioGridlinesView, BackdropSnapshot, ForegroundOverlayData,
    GridlinesSnapshot, WaveformImageCache, WaveformImageKey, WaveformLayerData,
    build_karaoke_shapes, compute_video_frame_overlay, paint_foreground_overlay,
    paint_waveform_layer,
};
use scroll_track::{AudioScrollTrackView, ScrollTrackSnapshot};
use slider_column::{AudioSliderColumnView, SliderColumnSnapshot};
use waveform_cache::{WaveformCache, canonical_scale_bits};

const TIMELINE_HEIGHT: i32 = 22;
const SCROLLBAR_THICKNESS: i32 = 12;
const SPECTRUM_READ_AHEAD: i64 = SPECTRUM_DOUBLE_LENGTH as i64;
const CHROME_HEIGHT: f32 = buttons::ROW_HEIGHT + 2.0 + SCROLL_TRACK_HEIGHT + 4.0;
const SCROLL_TRACK_HEIGHT: f32 = 6.0;
const SCROLL_HOTKEY_STEP: i64 = 50;

fn moves_in_panels(ks: &Keystroke) -> bool {
    matches!(
        ks.key.to_ascii_lowercase().as_str(),
        "left"
            | "right"
            | "up"
            | "down"
            | "pageup"
            | "pagedown"
            | "home"
            | "end"
            | "enter"
            | "return"
            | "tab"
            | "escape"
    )
}

/// Whether other panels leave `ks` to the audio panel's shortcuts.
pub(crate) fn other_panels_pass(
    ks: &Keystroke,
    typing: bool,
    policy: TimingKeysEverywhere,
    timing_layout_active: bool,
) -> bool {
    let m = ks.modifiers;
    policy.allows_other_panels(timing_layout_active)
        && !moves_in_panels(ks)
        && (!typing || m.control || m.alt || m.platform)
}

/// Whether an audio command moves the keyboard focus to the waveform.
fn takes_focus(action: &str) -> bool {
    !["AUDIO_SCROLL_", "AUDIO_SPEED_", "AUDIO_KARAOKE_"]
        .iter()
        .any(|kind| action.starts_with(kind))
}

/// Audio that is still being opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioLoading {
    /// How much of the file is indexed, in percent.
    Indexing(i64),
    /// How much of the sound is read, from 0 to 1.
    Reading(f32),
}

#[derive(Clone)]
pub struct AudioPanelShared {
    pub loading: Arc<Mutex<Option<AudioLoading>>>,
    pub clock: Arc<Mutex<PlaybackClock>>,
    pub timeline: Arc<Mutex<MediaTimeline>>,
    pub session: Option<Arc<Mutex<DocumentSession>>>,
    pub audio: Arc<Mutex<Option<Arc<DisplayAudio>>>>,
}

/// What the Video panel shows, as the Audio panel marks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShownVideo {
    /// The frame a paused video shows. A stopped one shows none.
    pub paused_frame: Option<i64>,
    /// The time being shown while the video plays.
    pub playing_ms: Option<i64>,
}

impl Default for AudioPanelShared {
    fn default() -> Self {
        Self {
            loading: Arc::default(),
            clock: Arc::new(Mutex::new(PlaybackClock::default())),
            timeline: Arc::new(Mutex::new(MediaTimeline::default())),
            session: None,
            audio: Arc::new(Mutex::new(None)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AudioMenu {
    PlayAround,
    Commit,
    Karaoke,
    Tap,
    More,
    Zoom,
    Output,
    Customise,
}

const CMD_AUTO_COMMIT: &str = "audio.auto_commit";
const CMD_NEXT_LINE_ON_COMMIT: &str = "audio.next_line_on_commit";

const PLAY_AROUND_MARKS_FROM: usize = 5;

/// The app's sound output. Every call returns at once; the device is opened off the UI thread.
pub trait AudioOutputControl: Send + Sync {
    /// Starts playing and returns the play's number, which [`Self::current_play`] reports while it
    /// is the one heard.
    fn play(&self, start_sample: i64, sample_count: i64, volume: f64, speed: f64) -> u64;
    /// [`Self::play`] for a play that the user didn't press play for, such as one on a line change.
    fn play_unasked(&self, start_sample: i64, sample_count: i64, volume: f64, speed: f64) -> u64 {
        self.play(start_sample, sample_count, volume, speed)
    }
    fn play_clip(&self, clip: Arc<DisplayAudio>, volume: f64) -> u64;
    fn stop(&self);
    /// Moves the end of what is playing to `end_sample`.
    fn set_end(&self, end_sample: i64);
    fn set_volume(&self, volume: f64);
    fn set_speed(&self, speed: f64);
    fn current_play(&self) -> Option<u64>;
    /// Where the sound being heard is, in milliseconds of the playing audio.
    fn position_ms(&self) -> Option<i64>;
    /// Where the sound being heard is, in microseconds of the playing audio.
    fn position_us(&self) -> Option<i64> {
        self.position_ms().map(|ms| ms.saturating_mul(1_000))
    }
    /// Live heard audio position in microseconds, `None` before the audio device renders.
    fn heard_position_us(&self) -> Option<i64> {
        self.position_us()
    }
}

/// The installed [`AudioOutputControl`]. Without it the panel only moves its cursor.
pub struct AudioPanelPlayer(pub Arc<dyn AudioOutputControl>);

impl Global for AudioPanelPlayer {}

/// The video the panel moves and pauses.
pub trait AudioPanelVideo {
    fn show_ms(&self, ms: i32, cx: &mut App);
    fn follow_ms(&self, ms: i32, cx: &mut App);
    fn is_playing(&self, cx: &App) -> bool;
    fn pause(&self, cx: &mut App);
}

/// The installed [`AudioPanelVideo`]. Without it the panel works on audio alone.
pub struct AudioPanelVideoHandle(pub Rc<dyn AudioPanelVideo>);

impl Global for AudioPanelVideoHandle {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlayedBy {
    User,
    LineChange,
}

#[derive(Default)]
struct TimingCommit {
    next_line: bool,
    save: bool,
    move_to_end: bool,
    adjacent: AudioAdjacent,
    karaoke: bool,
    active_only: bool,
    keep_view: bool,
}

#[derive(Default)]
struct ActiveAudioPanel(Option<WeakEntity<AudioPanelView>>);

impl Global for ActiveAudioPanel {}

/// Receives the Audio panel's smallest body (inside the panel margins and header) when it changes.
#[derive(Clone)]
pub struct AudioMinBodySink(pub MinBodyCallback);

pub type MinBodyCallback = Rc<dyn Fn(gpui::Size<Pixels>, &mut Window, &mut App)>;

impl Global for AudioMinBodySink {}

const MIN_WAVEFORM_HEIGHT: f32 = 64.0;
const SCROLLBAR_HEIGHT: f32 = 6.0;
const SCROLLBAR_GAP: f32 = 4.0;

/// The active window's Audio panel, or the last used one when that was built for no window.
pub fn active_audio_panel(cx: &App) -> Option<Entity<AudioPanelView>> {
    audio_panel_in(active_shell_window(cx), cx).or_else(|| {
        cx.try_global::<ActiveAudioPanel>()
            .and_then(|slot| slot.0.as_ref())
            .and_then(WeakEntity::upgrade)
            .filter(|panel| window_of_panel(panel, cx).is_none())
    })
}

/// The Audio panel of the shell window `window`, shown or not.
pub fn audio_panel_in(window: WindowId, cx: &App) -> Option<Entity<AudioPanelView>> {
    panel_in(window, cx)
}

fn set_active_audio_panel(panel: &Entity<AudioPanelView>, cx: &mut App) {
    cx.set_global(ActiveAudioPanel(Some(panel.downgrade())));
}

fn clear_active_audio_panel(entity_id: EntityId, cx: &mut App) {
    if !cx.has_global::<ActiveAudioPanel>() {
        return;
    }
    let slot = cx.global_mut::<ActiveAudioPanel>();
    if slot
        .0
        .as_ref()
        .is_some_and(|weak| weak.entity_id() == entity_id)
    {
        slot.0 = None;
    }
}

pub struct AudioPanelView {
    shell: WindowId,
    shared: AudioPanelShared,
    i18n: Entity<I18nEntity>,
    focus_handle: FocusHandle,
    view: AudioView,
    timing: AudioTiming,
    timing_options: AudioTimingOptions,
    display_options: AudioDisplayOptions,
    audio_settings: AudioLiveSettings,
    applied_spectrum_curve: SpectrumCurve,
    applied_spectrum_scale_bits: u32,
    applied_spectrum_colours: (u32, u32, u32),
    playback_volume: f64,
    last_key_action: Option<(String, Instant)>,
    previous_active_index: Option<i32>,
    karaoke: AudioKaraoke,
    syllable_edit: Option<syllable_edit::SyllableEdit>,
    karaoke_tap: KaraokeTap,
    tap: tap::TapUi,
    karaoke_mode: bool,
    spectrum_mode: bool,
    spectrum_tiles: SpectrumTileCache,
    spectrum_tiles_generation: u64,
    waveform_cache: WaveformCache,
    waveform_image_cache: WaveformImageCache,
    backdrop_view: Entity<AudioBackdropView>,
    gridlines_view: Entity<AudioGridlinesView>,
    backdrop_render_gen: u64,
    gridlines_render_gen: u64,
    cached_keyframes_gen: u64,
    cached_keyframes_ms: Arc<[i32]>,
    cached_keyframe_snap_ms: Arc<[i32]>,
    cached_audio_file_name: (u64, String),
    cached_display_label: (u64, SharedString),
    pending_level_stores: Vec<(&'static str, i32)>,
    level_store_task: Option<Task<()>>,
    text_cache: Rc<RefCell<AudioTextCache>>,
    audio_generation: u64,
    onsets: onsets::VocalOnsets,
    selection_start_ms: i32,
    selection_end_ms: i32,
    modified: bool,
    last_play_range: Option<PlayRange>,
    output_play: Option<u64>,
    output_end_ms: Option<i64>,
    open_menu: Option<AudioMenu>,
    context_menu_host: Option<EntityId>,
    face_bounds: SplitFaceBounds,
    row_fold: Rc<RefCell<RowFold>>,
    button_row_view: Entity<AudioButtonRowView>,
    slider_column_view: Entity<AudioSliderColumnView>,
    scroll_track_view: Entity<AudioScrollTrackView>,
    button_row_render_gen: u64,
    scroll_render_gen: u64,
    locale_gen: u64,
    keymap_gen: u64,
    output_device_label: OutputDeviceLabel,
    menu_window: Option<gpui::AnyWindowHandle>,
    speaker_wheel_rest: f32,
    zoom_wheel_rest: f32,
    hover_x: Option<f32>,
    pointer_over: bool,
    held: mouse::HeldButtons,
    split_hover: bool,
    mouse_cursor: Option<CursorStyle>,
    text_width: Option<TextWidth>,
    plays_to_end: bool,
    stopped_at_ms: i32,
    last_play_end_ms: i32,
    zoom_before_karaoke: i32,
    shown_video: Option<ShownVideo>,
    canvas_bounds: Option<Bounds<Pixels>>,
    line_waits_for_canvas: bool,
    kept_sample: Option<i64>,
    scroll_track_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroll_drag: Option<f32>,
    _i18n_sub: Subscription,
    _release_sub: Subscription,
    _playing_sub: Subscription,
    _chrome_sync_sub: Subscription,
    _settings_sub: Option<Subscription>,
    _session_sub: Option<Subscription>,
    _keymap_sub: Option<Subscription>,
    _shown_lines_sub: Option<Subscription>,
    _context_menu_sub: Option<Subscription>,
    live: LiveSession,
    hidden_lines: HashSet<LineId>,
    hidden_lines_stale: bool,
    shown_in: Option<AnyWindowHandle>,
    last_window: Option<AnyWindowHandle>,
}

/// Snapshot of the workspace's active document read by the audio display between session events.
#[derive(Default)]
struct LiveSession {
    document: Option<DocumentId>,
    seen: Option<(EntityId, LineId, u64)>,
    spans: Arc<Vec<AudioLineSpan>>,
    spans_of: Option<DocumentState>,
    active_idx: i32,
    active_id: Option<LineId>,
    active_span: Option<(i32, i32)>,
    active_text: Vec<u8>,
    /// Whether the active line shows a karaoke block of a `.hss`.
    is_block: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DocumentState {
    session: SessionSerial,
    generation: u64,
}

impl DocumentState {
    fn of(session: &DocumentSession) -> Self {
        Self {
            session: session.serial(),
            generation: session.generations().document,
        }
    }
}

fn span_ms(line: &Line) -> (i32, i32) {
    let ms = |microseconds: i64| (microseconds / 1000) as i32;
    (
        ms(line.start.value.microseconds()),
        ms(line.end.value.microseconds()),
    )
}

fn line_spans(session: &DocumentSession, hidden: &HashSet<LineId>) -> Vec<AudioLineSpan> {
    let lines = session.document().lines();
    lines
        .map(|line| {
            let (start_ms, end_ms) = span_ms(line);
            AudioLineSpan {
                start_ms,
                end_ms,
                visible: !hidden.contains(&line.id),
            }
        })
        .collect()
}

fn active_row(session: &DocumentSession) -> i32 {
    let active = session.selection().active;
    active
        .and_then(|line| session.document().row(line))
        .map_or(-1, |row| row as i32)
}

fn karaoke_source(line: &Line) -> &[u8] {
    if line.translation().is_empty() {
        &line.text
    } else {
        line.translation()
    }
}

impl EventEmitter<PanelEvent> for AudioPanelView {}

impl BasePanel for AudioPanelView {
    fn panel_name(&self) -> &'static str {
        crate::panel::AUDIO_PANEL_ID
    }

    fn dump(&self, _: &App) -> PanelState {
        PanelState::new(crate::panel::AUDIO_PANEL_ID)
    }

    fn set_active(&mut self, active: bool, _: &mut Window, _: &mut Context<Self>) {
        if !active {
            self.shown_in = None;
        }
    }

    fn on_removed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_pending_level_stores(cx);
        self.drop_gpu_caches(window, cx);
        self.shown_in = None;
        self.last_window = None;
    }
}

impl PanelCommands for AudioPanelView {
    const PANEL: &'static str = crate::panel::AUDIO_PANEL_ID;
    const COMMANDS: &'static [&'static str] = &[
        "AUDIO_COMMIT",
        "AUDIO_COMMIT_ALT",
        "AUDIO_COMMIT_DEFAULT",
        "AUDIO_GOTO",
        "AUDIO_GOTO_END",
        "AUDIO_GOTO_START",
        "AUDIO_KARAOKE_KF",
        "AUDIO_KARAOKE_SPLIT",
        "AUDIO_LEAD_IN",
        "AUDIO_LEAD_OUT",
        "AUDIO_NEXT",
        "AUDIO_NEXT_ALT",
        "AUDIO_PLAY",
        "AUDIO_PLAY_500MS_AFTER",
        "AUDIO_PLAY_500MS_BEFORE",
        "AUDIO_PLAY_500MS_FIRST",
        "AUDIO_PLAY_500MS_LAST",
        "AUDIO_PLAY_AFTER_MARK",
        "AUDIO_PLAY_ALT",
        "AUDIO_PLAY_BEFORE_MARK",
        "AUDIO_PLAY_LINE",
        "AUDIO_PLAY_LINE_ALT",
        "AUDIO_PLAY_TO_END",
        "AUDIO_PREVIOUS",
        "AUDIO_PREVIOUS_ALT",
        "AUDIO_SCROLL_LEFT",
        "AUDIO_SCROLL_RIGHT",
        "AUDIO_SPEED_DOWN",
        "AUDIO_SPEED_UP",
        "AUDIO_STOP",
        "AUDIO_TAP",
    ];

    fn has_target(window: WindowId, cx: &App) -> bool {
        window_value::<AudioPanelShared>(window, cx)
            .is_some_and(|shared| shared.audio.lock().is_ok_and(|audio| audio.is_some()))
    }

    fn run_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.repeats_too_soon(command) || self.run_key_action(command, window, cx)
    }
}

impl Panel for AudioPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("audio-audio").into_owned())
    }
}

impl AudioPanelView {
    pub fn new(shared: AudioPanelShared, cx: &mut Context<Self>) -> Self {
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        Self::in_window(WindowId(0), shared, i18n, cx)
    }

    /// A panel for the shell window `shell`, whichever window is active.
    pub fn in_window(
        shell: WindowId,
        shared: AudioPanelShared,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _playing_sub = cx.observe_global::<PlayingWindow>(|this, cx| {
            if is_playback_taken(this.shell, cx) {
                this.give_up_playback(cx);
            }
        });
        let _i18n_sub = cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
            this.locale_gen = this.locale_gen.wrapping_add(1);
            cx.notify();
        });
        let default_settings = AudioLiveSettings::default();
        let initial_volume = default_settings.playback_volume();
        let mut karaoke_tap = KaraokeTap::new();
        karaoke_tap.set_mode(default_settings.tap_mode());
        let entity = cx.entity();
        let entity_id = entity.entity_id();
        let weak_panel = entity.downgrade();
        if active_audio_panel(cx).is_none() {
            set_active_audio_panel(&entity, cx);
        }
        let _release_sub = cx.on_release(move |this, cx| {
            let pending = std::mem::take(&mut this.pending_level_stores);
            if !pending.is_empty()
                && let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
            {
                settings.update(cx, |settings, cx| {
                    for (id, value) in pending {
                        let _ = settings.set(id, SettingValue::Int(i64::from(value)), cx);
                    }
                });
            }
            let images: Vec<_> = this
                .waveform_image_cache
                .take_images()
                .into_iter()
                .chain(this.spectrum_tiles.take_all())
                .collect();
            if !images.is_empty()
                && let Some(window_handle) = this.shown_in.take().or(this.last_window.take())
            {
                cx.defer(move |cx| {
                    let _ = window_handle.update(cx, |_, window, _| {
                        for img in images {
                            let _ = window.drop_image(img);
                        }
                    });
                });
            }
            clear_active_audio_panel(entity_id, cx);
        });
        let _chrome_sync_sub = cx.observe_self(|this, cx| {
            this.sync_chrome(None, cx);
        });
        let face_bounds = SplitFaceBounds::default();
        let row_fold = Rc::new(RefCell::new(RowFold::default()));
        let scroll_track_bounds = Rc::default();
        let text_cache = Rc::new(RefCell::new(AudioTextCache::default()));
        let backdrop_view = cx.new(|_| AudioBackdropView::new(Rc::clone(&text_cache)));
        let gridlines_view = cx.new(|_| AudioGridlinesView::new());
        let button_row_view = cx.new(|_| {
            AudioButtonRowView::new(
                shell,
                weak_panel.clone(),
                i18n.clone(),
                Rc::clone(&row_fold),
                Rc::default(),
                face_bounds.clone(),
            )
        });
        let slider_column_view =
            cx.new(|_| AudioSliderColumnView::new(weak_panel.clone(), i18n.clone()));
        let scroll_track_view =
            cx.new(|_| AudioScrollTrackView::new(weak_panel, Rc::clone(&scroll_track_bounds)));
        let output_device_label = Self::read_output_device_label(cx);
        let mut panel = Self {
            shell,
            shared,
            i18n,
            focus_handle: cx.focus_handle(),
            view: AudioView::new(),
            timing: AudioTiming::new(),
            timing_options: AudioTimingOptions::default(),
            display_options: AudioDisplayOptions::default(),
            audio_settings: default_settings,
            applied_spectrum_curve: SpectrumCurve::Linear,
            applied_spectrum_scale_bits: canonical_scale_bits(1.0),
            applied_spectrum_colours: (
                SPECTRUM_BACKGROUND_DEFAULT,
                SPECTRUM_ECHO_DEFAULT,
                SPECTRUM_INNER_DEFAULT,
            ),
            playback_volume: initial_volume,
            last_key_action: None,
            previous_active_index: None,
            karaoke: AudioKaraoke::new(),
            syllable_edit: None,
            karaoke_tap,
            tap: tap::TapUi::default(),
            karaoke_mode: false,
            spectrum_mode: false,
            spectrum_tiles: SpectrumTileCache::new(MAX_CACHED_TILES),
            spectrum_tiles_generation: 0,
            waveform_cache: WaveformCache::default(),
            waveform_image_cache: WaveformImageCache::default(),
            backdrop_view,
            gridlines_view,
            backdrop_render_gen: 0,
            gridlines_render_gen: 0,
            cached_keyframes_gen: u64::MAX,
            cached_keyframes_ms: Arc::from([]),
            cached_keyframe_snap_ms: Arc::from([]),
            cached_audio_file_name: (u64::MAX, String::new()),
            cached_display_label: (u64::MAX, SharedString::default()),
            pending_level_stores: Vec::new(),
            level_store_task: None,
            text_cache,
            audio_generation: 1,
            onsets: onsets::VocalOnsets::default(),
            selection_start_ms: 0,
            selection_end_ms: 0,
            modified: false,
            last_play_range: None,
            output_play: None,
            output_end_ms: None,
            open_menu: None,
            context_menu_host: None,
            face_bounds,
            row_fold,
            button_row_view,
            slider_column_view,
            scroll_track_view,
            button_row_render_gen: 0,
            scroll_render_gen: 0,
            locale_gen: 0,
            keymap_gen: 0,
            output_device_label,
            menu_window: None,
            speaker_wheel_rest: 0.0,
            zoom_wheel_rest: 0.0,
            hover_x: None,
            pointer_over: false,
            held: mouse::HeldButtons::default(),
            split_hover: false,
            mouse_cursor: None,
            text_width: None,
            plays_to_end: false,
            stopped_at_ms: 0,
            last_play_end_ms: 5000,
            zoom_before_karaoke: -1,
            shown_video: None,
            canvas_bounds: None,
            line_waits_for_canvas: false,
            kept_sample: None,
            scroll_track_bounds,
            scroll_drag: None,
            _i18n_sub,
            _release_sub,
            _playing_sub,
            _chrome_sync_sub,
            _settings_sub: None,
            _session_sub: None,
            _keymap_sub: None,
            _shown_lines_sub: None,
            _context_menu_sub: None,
            live: LiveSession {
                active_idx: -1,
                ..LiveSession::default()
            },
            hidden_lines: HashSet::new(),
            hidden_lines_stale: true,
            shown_in: None,
            last_window: None,
        };
        panel._session_sub = shared_session(shell, cx)
            .or_else(|| cx.try_global::<SharedSessionHandle>().map(|h| h.0.clone()))
            .map(|shared| {
                cx.subscribe(&shared, |this, _, diff: &SessionDiff, cx| {
                    if diff.document || diff.selection {
                        this.on_workspace_session_changed(cx);
                    }
                })
            });
        panel.refresh_live_session(cx);
        if panel.live.active_id.is_some() {
            panel.load_active_line_timing();
        }
        if let Some(settings_handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            panel.bind_settings(settings_handle, WindowId(0), cx);
        }
        panel._keymap_sub = cx
            .try_global::<KeymapHandle>()
            .map(|h| h.0.clone())
            .map(|keymap| {
                cx.subscribe(&keymap, |this, _, _: &KeymapChanged, cx| {
                    this.keymap_gen = this.keymap_gen.wrapping_add(1);
                    cx.notify();
                })
            });
        panel._shown_lines_sub = Some(cx.observe_global::<ShownLines>(|this, cx| {
            this.hidden_lines_stale = true;
            cx.notify();
        }));
        panel.register_commit_option_commands(cx);
        panel.sync_audio_from_shared();
        panel.sync_chrome(None, cx);
        panel
    }

    pub fn bind_settings(
        &mut self,
        settings: Entity<SettingsEntity>,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        let initial = AudioLiveSettings::from_hub(settings.read(cx).hub(), window);
        self.apply_live_settings(initial, true, cx);
        let sub = cx.subscribe(&settings, move |this, entity, ev: &SettingsChanged, cx| {
            if touches_audio_setting(&ev.changed_ids, ev.full_reload) {
                let next = AudioLiveSettings::from_hub(entity.read(cx).hub(), window);
                this.apply_live_settings(next, false, cx);
            }
        });
        self._settings_sub = Some(sub);
    }

    pub fn sync_from_settings(
        &mut self,
        settings: &SettingsEntity,
        window: WindowId,
        cx: &mut Context<Self>,
    ) {
        let next = AudioLiveSettings::from_hub(settings.hub(), window);
        self.apply_live_settings(next, false, cx);
    }

    fn drop_gpu_caches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.waveform_image_cache.clear(window);
        self.spectrum_tiles.drop_all(window);
        self.backdrop_view
            .update(cx, |view, _| view.clear_spectrum_tiles());
    }

    fn apply_live_settings(
        &mut self,
        mut next: AudioLiveSettings,
        initial: bool,
        cx: &mut Context<Self>,
    ) {
        if !initial {
            for &(id, value) in &self.pending_level_stores {
                match id {
                    ids::AUDIO_HORIZONTAL_ZOOM => next.horizontal_zoom = value,
                    ids::AUDIO_VERTICAL_ZOOM => next.vertical_zoom = value,
                    ids::AUDIO_VOLUME => next.volume = value,
                    _ => {}
                }
            }
        }
        let prev = std::mem::replace(&mut self.audio_settings, next);
        self.audio_settings
            .apply_to_display_options(&mut self.display_options);
        self.audio_settings
            .apply_to_timing_options(&mut self.timing_options);

        if initial || prev.horizontal_zoom != self.audio_settings.horizontal_zoom {
            self.view.set_samples_percent(
                self.audio_settings.horizontal_zoom,
                true,
                0.5,
                SCROLLBAR_THICKNESS,
            );
        }
        if initial || prev.vertical_zoom != self.audio_settings.vertical_zoom {
            self.view
                .set_scale(audio_scale_from_slider(self.audio_settings.vertical_zoom));
        }
        if initial || prev.spectrum_on != self.audio_settings.spectrum_on {
            self.spectrum_mode = self.audio_settings.spectrum_on;
        }
        let karaoke_rules_changed = prev.karaoke_split_mode
            != self.audio_settings.karaoke_split_mode
            || prev.merge_every_n_with_syllable != self.audio_settings.merge_every_n_with_syllable
            || prev.karaoke_double_consonant_apart
                != self.audio_settings.karaoke_double_consonant_apart
            || prev.karaoke_thai_clusters != self.audio_settings.karaoke_thai_clusters;
        if initial {
            self.karaoke_mode = self.audio_settings.karaoke;
            if self.karaoke_mode {
                self.reload_karaoke_from_active_line();
            }
        } else if self.karaoke_mode != self.audio_settings.karaoke {
            self.set_karaoke_mode(self.audio_settings.karaoke, cx);
        } else if karaoke_rules_changed && self.karaoke_mode {
            self.reload_karaoke_from_active_line();
        }
        if (initial || prev.speed_percent != self.audio_settings.speed_percent)
            && let Ok(mut clock) = self.shared.clock.lock()
        {
            clock.set_rate(self.audio_settings.playback_rate(), Instant::now());
            if let Some(player) = self.player(cx) {
                player.set_speed(self.audio_settings.playback_rate());
            }
        }
        if initial
            || prev.volume != self.audio_settings.volume
            || prev.link != self.audio_settings.link
            || (self.audio_settings.link && prev.vertical_zoom != self.audio_settings.vertical_zoom)
        {
            self.push_volume(cx);
        }
        if initial || prev.tap_hold != self.audio_settings.tap_hold {
            self.karaoke_tap.set_mode(self.audio_settings.tap_mode());
        }
        self.output_device_label = Self::read_output_device_label(cx);
        self.find_onsets(cx);
        cx.notify();
    }

    pub fn audio_settings(&self) -> &AudioLiveSettings {
        &self.audio_settings
    }

    pub fn display_options(&self) -> &AudioDisplayOptions {
        &self.display_options
    }

    pub fn timing_options(&self) -> &AudioTimingOptions {
        &self.timing_options
    }

    pub fn playback_volume(&self) -> f64 {
        self.playback_volume
    }

    pub fn is_linked(&self) -> bool {
        self.audio_settings.link
    }

    pub fn visible_panel_controls(&self) -> &[String] {
        &self.audio_settings.panel_controls
    }

    pub fn karaoke_tap(&self) -> &KaraokeTap {
        &self.karaoke_tap
    }

    pub fn karaoke_tap_mut(&mut self) -> &mut KaraokeTap {
        &mut self.karaoke_tap
    }

    pub fn selection_start_ms(&self) -> i32 {
        self.selection_start_ms
    }

    pub fn selection_end_ms(&self) -> i32 {
        self.selection_end_ms
    }

    pub fn play_around(&mut self, cx: &mut Context<Self>) -> bool {
        let action = self.audio_settings.play_around.clone();
        self.dispatch_audio_action(&action, cx)
    }

    fn show_video_at(&self, ms: i64, cx: &mut Context<Self>) {
        if !self.audio_settings.sync_video {
            return;
        }
        if let Some(video) = self.video(cx) {
            cx.defer(move |cx| video.follow_ms(ms as i32, cx));
        }
    }

    pub fn shared(&self) -> &AudioPanelShared {
        &self.shared
    }

    /// Marks the frame the Video panel shows; while it plays, the cursor follows it.
    pub fn set_shown_video(&mut self, shown: Option<ShownVideo>, cx: &mut Context<Self>) {
        if self.shown_video == shown {
            return;
        }
        let prev_paused = self.shown_video.and_then(|s| s.paused_frame);
        let prev_followed = self.followed_video_ms();
        self.shown_video = shown;
        let next_paused = self.shown_video.and_then(|s| s.paused_frame);
        let next_followed = self.followed_video_ms();
        if !self.has_audio() {
            return;
        }
        let cursor_moved = match (prev_followed, next_followed) {
            (Some(prev_ms), Some(next_ms)) if prev_ms != next_ms => {
                self.video_cursor_needs_redraw(prev_ms, next_ms)
            }
            (a, b) => a != b,
        };
        if prev_paused != next_paused || cursor_moved {
            cx.notify();
        }
    }

    fn video_cursor_needs_redraw(&self, prev_ms: i64, next_ms: i64) -> bool {
        if !self.view.has_source() || self.view.samples() <= 0 || self.view.width() <= 0 {
            return true;
        }
        let prev_x = self.view.x_at_ms(prev_ms);
        let next_x = self.view.x_at_ms(next_ms);
        let edge = 50.0_f32;
        let width = self.view.width() as f32;
        prev_x.round() != next_x.round() || next_x < edge || next_x > width - edge
    }

    /// All of the open audio is read now.
    pub fn audio_loaded(&mut self, cx: &mut Context<Self>) {
        self.output_device_label = Self::read_output_device_label(cx);
        self.find_onsets(cx);
        cx.notify();
    }

    pub fn set_audio(&mut self, audio: Option<Arc<DisplayAudio>>, cx: &mut Context<Self>) {
        if let Ok(mut slot) = self.shared.audio.lock() {
            *slot = audio.clone();
        }
        self.audio_generation = self.audio_generation.wrapping_add(1).max(1);
        self.waveform_cache.clear();
        self.find_onsets_in_new_audio(cx);
        match audio {
            Some(ref a) => {
                self.view.set_source(a.sample_rate(), a.sample_count());
                self.view.update_samples();
                if let Ok(mut tl) = self.shared.timeline.lock() {
                    let duration_ms = if a.sample_rate() > 0 {
                        a.sample_count().saturating_mul(1000) / i64::from(a.sample_rate())
                    } else {
                        0
                    };
                    tl.set_audio(
                        None,
                        AudioMetadata {
                            sample_rate: a.sample_rate(),
                            channels: a.channels(),
                            sample_count: a.sample_count(),
                            duration_ms,
                            track: 0,
                            delay_frames: 0,
                        },
                    );
                }
            }
            None => {
                self.view.clear_source();
                self.view.set_position(0);
                self.kept_sample = None;
                if let Ok(mut tl) = self.shared.timeline.lock() {
                    tl.clear_audio();
                }
                self.leave_tap_mode(cx);
            }
        }
        cx.notify();
    }

    pub fn set_spectrum_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.spectrum_mode != enabled {
            self.spectrum_mode = enabled;
            cx.notify();
        }
    }

    pub fn is_spectrum_mode(&self) -> bool {
        self.spectrum_mode
    }

    pub fn set_karaoke_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.karaoke_mode == enabled {
            return;
        }
        if !enabled {
            self.leave_tap_mode(cx);
        }
        self.karaoke_mode = enabled;
        self.audio_settings.karaoke = enabled;
        self.set_bool_setting(ids::AUDIO_KARAOKE, enabled, cx);
        if enabled {
            self.reload_karaoke_from_active_line();
        }
        let zoom = legacy_karaoke_zoom(
            enabled,
            self.audio_settings.horizontal_zoom,
            &mut self.zoom_before_karaoke,
        );
        self.set_horizontal_zoom(zoom, 0.5, cx);
        self.make_dialogue_visible(false, false);
        self.find_onsets(cx);
    }

    pub fn is_karaoke_mode(&self) -> bool {
        self.karaoke_mode
    }

    /// Starts the audio that opens next at `sample`; `keep` holds that place even when the active
    /// line is elsewhere.
    pub fn start_next_audio_at(&mut self, sample: i64, keep: bool) {
        let column = sample.checked_div(i64::from(self.view.samples()));
        self.view.set_position(column.unwrap_or(0) as i32);
        self.kept_sample = keep.then_some(sample);
    }

    /// Selects the active line's times, as Qt does when audio opens or the line changes.
    pub fn select_active_line(&mut self, cx: &mut Context<Self>) -> bool {
        let kept_sample = self.kept_sample.take();
        self.refresh_live_session(cx);
        let has_line = self.active_line_record().is_some();
        if has_line {
            self.load_active_line_timing();
            if self.display_options.auto_scroll {
                self.make_dialogue_visible(false, false);
                self.line_waits_for_canvas = self.canvas_bounds.is_none();
            }
        }
        if let Some(sample) = kept_sample {
            self.view.update_position(sample, true, SCROLLBAR_THICKNESS);
            self.line_waits_for_canvas = false;
        }
        cx.notify();
        has_line
    }

    /// Shows the selection's start, or its end, when the waveform scrolls by itself.
    pub fn scroll_to_line(&mut self, to_end: bool, cx: &mut Context<Self>) {
        if self.display_options.auto_scroll {
            let ms = if to_end {
                self.selection_end_ms
            } else {
                self.selection_start_ms
            };
            self.view.centre_on(ms, SCROLLBAR_THICKNESS);
            cx.notify();
        }
    }

    /// Takes over the line that is active now, then plays its selection.
    pub fn play_shown_line(&mut self, cx: &mut Context<Self>) {
        self.on_workspace_session_changed(cx);
        self.play_mode_by(PlayedBy::LineChange, PlayMode::Selection, cx);
    }

    /// Scrolls `ms` to the middle of the waveform, and puts the mark there when `mark` is set.
    pub fn show_time(&mut self, ms: i32, mark: bool, cx: &mut Context<Self>) {
        let samples = i64::from(self.view.samples());
        if !self.view.has_source() || samples <= 0 {
            return;
        }
        if mark {
            self.timing.set_mark(ms);
        }
        let column =
            self.view.sample_at_ms(i64::from(ms)) / samples - i64::from(self.view.width() / 2);
        self.view
            .update_position(column, false, SCROLLBAR_THICKNESS);
        cx.notify();
    }

    pub fn set_selection_ms(&mut self, start_ms: i32, end_ms: i32, cx: &mut Context<Self>) {
        self.selection_start_ms = start_ms.max(0);
        self.selection_end_ms = end_ms.max(self.selection_start_ms);
        self.modified = false;
        if self.karaoke_mode {
            self.reload_karaoke_from_active_line();
        }
        cx.notify();
    }

    /// Focuses an audio time range only if audio is loaded and the range differs from the current selection.
    pub fn follow_focus_range_ms(
        &mut self,
        start_ms: i32,
        end_ms: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.view.has_source() {
            return false;
        }
        let start = start_ms.max(0);
        let end = end_ms.max(start);
        if self.selection_start_ms == start && self.selection_end_ms == end {
            return false;
        }
        self.set_selection_ms(start, end, cx);
        self.show_time(start, false, cx);
        true
    }

    pub fn scroll_to_sample(&mut self, sample: i64, cx: &mut Context<Self>) {
        self.view
            .update_position(sample.max(0), true, SCROLLBAR_THICKNESS);
        cx.notify();
    }

    pub fn set_scroll_position(&mut self, scroll: i64, cx: &mut Context<Self>) {
        self.view
            .update_position(scroll.max(0) * 12, false, SCROLLBAR_THICKNESS);
        cx.notify();
    }

    pub fn set_zoom_percent(&mut self, percent: i32, cx: &mut Context<Self>) {
        self.view
            .set_samples_percent(percent, true, 0.5, SCROLLBAR_THICKNESS);
        cx.notify();
    }

    pub fn set_auto_commit(&mut self, enabled: bool) {
        self.timing_options.auto_commit = enabled;
    }

    pub fn is_modified(&self) -> bool {
        self.modified
    }

    pub fn last_play_range(&self) -> Option<PlayRange> {
        self.last_play_range
    }

    pub fn spectrum_cached_tiles(&self) -> usize {
        self.spectrum_tiles.len()
    }

    pub fn spectrum_dropped_tiles(&self) -> usize {
        self.spectrum_tiles.dropped_count()
    }

    pub fn karaoke(&self) -> &AudioKaraoke {
        &self.karaoke
    }

    pub fn karaoke_mut(&mut self) -> &mut AudioKaraoke {
        &mut self.karaoke
    }

    /// The mark set on the waveform, if there is one.
    pub fn mark_ms(&self) -> Option<i32> {
        self.timing.has_mark().then(|| self.timing.mark_ms())
    }

    pub fn view_state(&self) -> &AudioView {
        &self.view
    }

    pub fn play_mode(&mut self, mode: PlayMode, cx: &mut Context<Self>) -> bool {
        self.play_mode_by(PlayedBy::User, mode, cx)
    }

    /// Plays what was played last once more.
    pub fn play_again(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(range) = self.last_play_range else {
            return false;
        };
        let start_ms = range.start * 1000 / i64::from(self.view.sample_rate().max(1));
        self.play_range(start_ms as i32, self.last_play_end_ms, cx)
    }

    fn play_mode_by(&mut self, by: PlayedBy, mode: PlayMode, cx: &mut Context<Self>) -> bool {
        let mark = self.mark_ms();
        let (start, end) = match mode {
            PlayMode::Line | PlayMode::BeforeMark | PlayMode::AfterMark => {
                (self.selection_start_ms, self.selection_end_ms)
            }
            _ => self.times_selection(false),
        };
        let Some(req) = legacy_play_request(
            mode,
            start,
            end,
            mark,
            self.audio_settings.mark_play_time_ms,
        ) else {
            return false;
        };
        self.play_range_by(by, req.start_ms, req.end_ms, cx)
    }

    /// The current syllable's times in karaoke, else the selection's.
    fn times_selection(&mut self, with_neighbours: bool) -> (i32, i32) {
        let (start, end) = (self.selection_start_ms, self.selection_end_ms);
        let count = self.karaoke.count();
        if !self.karaoke_mode || count <= 0 {
            return (start, end);
        }
        let current = self.karaoke.current().clamp(0, count - 1);
        self.karaoke.set_current(current);
        if with_neighbours {
            self.karaoke.visible_times(current, start, end)
        } else {
            self.karaoke.syllable_times(current, start)
        }
    }

    fn make_dialogue_visible(&mut self, force: bool, move_to_end: bool) {
        let (start, end) = self.times_selection(true);
        if self.karaoke_mode {
            self.view
                .make_visible_karaoke(start, end, SCROLLBAR_THICKNESS);
        } else {
            self.view
                .make_visible(start, end, force, move_to_end, SCROLLBAR_THICKNESS);
        }
    }

    fn play_range(&mut self, start_ms: i32, end_ms: i32, cx: &mut Context<Self>) -> bool {
        self.play_range_by(PlayedBy::User, start_ms, end_ms, cx)
    }

    fn play_range_by(
        &mut self,
        by: PlayedBy,
        start_ms: i32,
        end_ms: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tap_blocks_play() {
            return false;
        }
        self.pause_video(cx);
        let audio = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let Some(audio) = audio else {
            return false;
        };
        self.plays_to_end = end_ms < 0;
        self.last_play_end_ms = end_ms;
        let range = legacy_play_range(audio.sample_rate(), audio.sample_count(), start_ms, end_ms);
        self.last_play_range = Some(range);
        self.play_through_output(by, range, cx);
        let now = Instant::now();
        if let Ok(mut clock) = self.shared.clock.lock() {
            let start = i64::from(start_ms.max(0));
            let end = i64::from(end_ms);
            let wraps = self.output_play.is_none() && end > start;
            clock.set_loop_range_ms(wraps.then_some((start, end)));
            clock.play_ms(start, now);
        }
        cx.notify();
        true
    }

    fn move_play_end(&mut self, end_sample: i64, cx: &App) {
        if self.output_play.is_none() || self.plays_to_end || self.view.sample_rate() <= 0 {
            return;
        }
        let Some(player) = self.player(cx) else {
            return;
        };
        player.set_end(end_sample);
        let end_ms = end_sample * 1000 / i64::from(self.view.sample_rate());
        self.output_end_ms = Some(end_ms);
    }

    fn pause_video(&self, cx: &mut Context<Self>) -> bool {
        let Some(video) = self.video(cx) else {
            return false;
        };
        let playing = video.is_playing(cx);
        if playing {
            video.pause(cx);
        }
        playing
    }

    fn followed_video_ms(&self) -> Option<i64> {
        self.shown_video
            .and_then(|shown| shown.playing_ms)
            .filter(|_| self.audio_settings.sync_video)
    }

    /// The Stop command: pauses a playing video, else stops the audio, else plays on from where it
    /// was last stopped.
    pub fn stop_or_resume(&mut self, cx: &mut Context<Self>) {
        if self.pause_video(cx) {
            return;
        }
        if self.is_clock_playing() {
            if let Ok(clock) = self.shared.clock.lock() {
                self.stopped_at_ms = clock.position_ms(Instant::now()) as i32;
            }
            self.stop_playback(cx);
        } else {
            self.play_range(self.stopped_at_ms, self.last_play_end_ms, cx);
        }
    }

    fn player(&self, cx: &App) -> Option<Arc<dyn AudioOutputControl>> {
        window_or_app_value::<AudioPanelPlayer>(self.shell, cx).map(|player| Arc::clone(&player.0))
    }

    fn video(&self, cx: &App) -> Option<Rc<dyn AudioPanelVideo>> {
        window_or_app_value::<AudioPanelVideoHandle>(self.shell, cx).map(|video| video.0.clone())
    }

    fn give_up_playback(&mut self, cx: &mut Context<Self>) {
        if self.is_clock_playing() || self.output_play.is_some() {
            self.stop_playback(cx);
        }
        if self.tap.calibration_play.is_some() {
            self.stop_calibration(cx);
        }
    }

    pub fn stop_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(play) = self.output_play.take()
            && let Some(player) = self.player(cx)
            && player.current_play() == Some(play)
        {
            player.stop();
        }
        let now = Instant::now();
        if let Ok(mut clock) = self.shared.clock.lock() {
            clock.pause(now);
        }
        cx.notify();
    }

    fn play_through_output(&mut self, by: PlayedBy, range: PlayRange, cx: &mut Context<Self>) {
        take_playback(self.shell, cx);
        let Some(player) = self.player(cx) else {
            return;
        };
        let speed = self.shared.clock.lock().map_or(1.0, |clock| clock.rate());
        let rate = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|audio| i64::from(audio.sample_rate())))
            .filter(|rate| *rate > 0);
        self.output_end_ms = rate.map(|rate| (range.start + range.count.max(0)) * 1000 / rate);
        let (start, count) = (range.start, range.count.max(0));
        self.output_play = Some(match by {
            PlayedBy::User => player.play(start, count, self.playback_volume, speed),
            PlayedBy::LineChange => player.play_unasked(start, count, self.playback_volume, speed),
        });
    }

    pub(crate) fn follow_output(&mut self, cx: &App) {
        let Some(play) = self.output_play else {
            return;
        };
        let Some(player) = self.player(cx) else {
            return;
        };
        let now = Instant::now();
        let Ok(mut clock) = self.shared.clock.lock() else {
            return;
        };
        let rate = i64::from(self.view.sample_rate().max(1));
        let waiting_at = self
            .last_play_range
            .map(|range| range.start * 1000 / rate)
            .filter(|start| (clock.anchor_ms() - start).abs() <= 1);
        let heard_ms = player.position_ms().or(waiting_at);
        let past_end = heard_ms
            .zip(self.output_end_ms)
            .is_some_and(|(heard, end)| heard > end + STOP_AFTER_END_SAMPLES * 1000 / rate);
        if past_end {
            player.stop();
        }
        if past_end || player.current_play() != Some(play) {
            self.output_play = None;
            clock.pause(now);
            if let Some(end_ms) = self.output_end_ms.take() {
                clock.seek_ms(end_ms, now);
            }
            return;
        }
        if let Some(ms) = heard_ms {
            clock.sync_audio_master_ms(self.output_end_ms.map_or(ms, |end| ms.min(end)), now);
        }
    }

    pub fn commit_current_timing(&mut self, cx: &mut Context<Self>) -> bool {
        self.commit_timing(false, cx)
    }

    pub fn commit_timing(&mut self, next_line: bool, cx: &mut Context<Self>) -> bool {
        self.commit_changes(
            TimingCommit {
                next_line,
                save: true,
                ..TimingCommit::default()
            },
            cx,
        )
    }

    fn commit_karaoke(&mut self, cx: &mut Context<Self>) -> bool {
        self.commit_changes(
            TimingCommit {
                save: self.timing_options.auto_commit,
                karaoke: true,
                active_only: true,
                keep_view: true,
                ..TimingCommit::default()
            },
            cx,
        )
    }

    /// Moves the end of the current syllable; `None` when there is none to move.
    pub fn nudge_syllable_end(
        &mut self,
        delta_ms: i32,
        shift_following: bool,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        if self.is_tapping() || !self.karaoke_mode || !self.has_audio() || self.karaoke.count() <= 0
        {
            return None;
        }
        let start = self.committed_start(cx);
        let moved = self.karaoke.move_syllable_end(
            self.karaoke.current(),
            delta_ms,
            shift_following,
            start,
        );
        if moved {
            self.commit_karaoke(cx);
        }
        Some(moved)
    }

    fn committed_start(&self, cx: &App) -> i32 {
        self.field_time(cx)
            .map_or(self.selection_start_ms, |f| f.at(self.selection_start_ms))
    }

    fn committed_karaoke_text(&mut self, cx: &App) -> Vec<u8> {
        let start = self.committed_start(cx);
        if start > self.selection_start_ms {
            self.karaoke.move_start(self.selection_start_ms, start);
        }
        self.karaoke.text_utf8(start)
    }

    /// Writes the times to the active line's draft, and to the document when `commit.save` is set.
    fn commit_changes(&mut self, commit: TimingCommit, cx: &mut Context<Self>) -> bool {
        if !self.has_audio() {
            return false;
        }
        if commit.save {
            self.modified = false;
        }
        let with_syllables = commit.karaoke && self.karaoke_mode && self.karaoke.count() > 0;
        let karaoke_text = with_syllables.then(|| self.committed_karaoke_text(cx));
        let written = karaoke_text.clone();
        let request = AudioCommitRequest {
            start_ms: self.selection_start_ms,
            end_ms: self.selection_end_ms,
            save: commit.save,
            next_line: commit.next_line,
            holding: self.timing.hold() != 0,
            adjacent: commit.adjacent,
            karaoke_text,
            active_only: commit.active_only,
            append_duration_ms: self.audio_settings.default_duration_ms,
            ..AudioCommitRequest::default()
        };
        self.refresh_hidden_lines(cx);
        let hidden = self.hidden_lines.clone();
        let shown = move |id: LineId| !hidden.contains(&id);
        let outcome = self.write_session(cx, |session| {
            let out = commit_audio_times(session, &request, Some(&shown)).ok()?;
            if let Some(next_id) = out.next {
                session.set_selection(Selection {
                    active: Some(next_id),
                    anchor: Some(next_id),
                    extent: Some(next_id),
                    selected: BTreeSet::from([next_id]),
                });
            }
            Some(out)
        });
        self.refresh_live_session(cx);
        let outcome = outcome.flatten();
        let shows_other_syllables = commit.save
            && self.karaoke.readings_apart()
            && written.is_some_and(|written| written != self.live.active_text);
        if shows_other_syllables && outcome.as_ref().is_some_and(|out| out.next.is_none()) {
            let current = self.karaoke.current();
            self.reload_karaoke_from_active_line();
            self.karaoke
                .set_current(current.min(self.karaoke.count() - 1));
        }
        if outcome.as_ref().is_some_and(|out| out.next.is_some()) {
            note_line_advanced(cx);
            self.load_active_line_timing();
            self.on_active_line_changed(cx);
        } else {
            if self.karaoke_mode {
                self.selection_start_ms = self.committed_start(cx);
            }
            if self.display_options.auto_scroll && !commit.keep_view {
                self.make_dialogue_visible(false, commit.move_to_end);
            }
        }
        cx.notify();
        outcome.is_some()
    }

    /// Moves to the next or previous syllable in karaoke, else line, and plays it unless the
    /// setting says not to.
    pub fn step_active_line(&mut self, delta: i32, cx: &mut Context<Self>) -> bool {
        let play = !self.timing_options.dont_play_when_line_changes;
        let mut moved = true;
        if self.karaoke_mode && (delta > 0 || play) {
            let current = self.karaoke.current() + delta;
            if (0..self.karaoke.count()).contains(&current) {
                self.karaoke.set_current(current);
            } else {
                moved = self.change_line(delta, cx);
                let edge = if delta > 0 {
                    0
                } else {
                    self.karaoke.count() - 1
                };
                self.karaoke.set_current(edge.max(0));
                if delta < 0 {
                    self.make_dialogue_visible(false, false);
                }
            }
        } else {
            moved = self.change_line(delta, cx);
        }
        if play {
            let (start, end) = self.times_selection(false);
            self.play_range_by(PlayedBy::LineChange, start, end, cx);
        }
        cx.notify();
        moved
    }

    fn change_line(&mut self, delta: i32, cx: &mut Context<Self>) -> bool {
        self.refresh_hidden_lines(cx);
        let (spans, active) = self.session_line_spans();
        let last = spans.len() as i32 - 1;
        if active < 0 || (active == 0 && delta < 0) || (active == last && delta > 0) {
            return false;
        }
        let target = legacy_key_from_position(&spans, active, delta);
        let selected = self.write_session(cx, |session| {
            let id = session.document().lines().nth(target.max(0) as usize)?.id;
            session.move_selection(Selection::single(id)).then_some(())
        });
        if selected.flatten().is_none() {
            return false;
        }
        self.previous_active_index = Some(active);
        self.refresh_live_session(cx);
        self.load_active_line_timing();
        self.on_active_line_changed(cx);
        true
    }

    fn commit_with_default_timing(&mut self, cx: &mut Context<Self>) -> bool {
        let before = self.session_line_spans().1;
        let end_ms = self.selection_end_ms;
        if !self.commit_timing(true, cx) {
            return false;
        }
        if self.karaoke_mode || self.session_line_spans().1 == before {
            return true;
        }
        self.selection_start_ms = end_ms;
        self.selection_end_ms = end_ms + self.audio_settings.default_duration_ms;
        self.draft_changed_times(false, cx);
        true
    }

    /// Drafts the times on the panel, then writes them to the document with auto commit on.
    fn draft_changed_times(&mut self, karaoke: bool, cx: &mut Context<Self>) {
        self.commit_changes(
            TimingCommit {
                karaoke,
                keep_view: true,
                ..TimingCommit::default()
            },
            cx,
        );
        self.modified = true;
        if self.timing_options.auto_commit {
            self.commit_changes(
                TimingCommit {
                    save: true,
                    ..TimingCommit::default()
                },
                cx,
            );
        }
    }

    fn add_lead(&mut self, lead_in: bool, lead_out: bool, cx: &mut Context<Self>) {
        let start_before = self.selection_start_ms;
        let committed_before = self.committed_start(cx);
        (self.selection_start_ms, self.selection_end_ms) = legacy_add_lead(
            self.selection_start_ms,
            self.selection_end_ms,
            lead_in,
            lead_out,
            self.timing_options.lead_in,
            self.timing_options.lead_out,
        );
        let mut rewrites_syllables = false;
        if self.karaoke_mode && self.selection_start_ms != start_before {
            let several = self.several_lines_selected(cx);
            self.selection_start_ms = self.committed_start(cx);
            rewrites_syllables = self.karaoke.apply_lead_in_shift(
                committed_before,
                self.selection_start_ms,
                several,
            );
        }
        self.draft_changed_times(rewrites_syllables, cx);
        if self.display_options.auto_scroll {
            self.make_dialogue_visible(false, false);
        }
        cx.notify();
    }

    fn several_lines_selected(&self, cx: &App) -> bool {
        if let Some(session) = self.shared.session.as_ref() {
            return session
                .lock()
                .is_ok_and(|session| session.selection().selected.len() > 1);
        }
        shown_session(self.shell, cx)
            .is_some_and(|session| session.read(cx).session().selection().selected.len() > 1)
    }

    fn write_session<R>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentSession) -> R,
    ) -> Option<R> {
        if let Some(session) = self.shared.session.as_ref() {
            return session.lock().ok().map(|mut session| f(&mut session));
        }
        let entity = shown_session(self.shell, cx)?;
        Some(entity.update(cx, |entity, cx| entity.update_session(cx, f)))
    }

    // MUST KILL: the grid tells only the active window's lines
    fn refresh_hidden_lines(&mut self, cx: &App) {
        if self.shell != active_shell_window(cx) {
            return;
        }
        self.hidden_lines_stale = false;
        let hidden = match shown_lines(cx) {
            None => HashSet::new(),
            Some(shown) => self
                .line_ids(cx)
                .into_iter()
                .filter(|id| !shown.contains(id))
                .collect(),
        };
        if hidden != self.hidden_lines {
            self.hidden_lines = hidden;
            self.live.spans_of = None;
            self.refresh_live_session(cx);
        }
    }

    fn line_ids(&self, cx: &App) -> Vec<LineId> {
        let ids = |session: &DocumentSession| {
            let lines = session.document().lines();
            lines.map(|line| line.id).collect()
        };
        if let Some(session) = self.shared.session.as_ref() {
            return session.lock().map_or_else(|_| Vec::new(), |s| ids(&s));
        }
        shown_session(self.shell, cx).map_or_else(Vec::new, |entity| ids(entity.read(cx).session()))
    }

    fn refresh_live_session(&mut self, cx: &App) {
        if self.shared.session.is_some() {
            return;
        }
        let mut live = LiveSession {
            active_idx: -1,
            ..LiveSession::default()
        };
        live.document = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|workspace| workspace.0.read(cx).active_in(self.shell));
        if let Some(entity) = shown_session(self.shell, cx) {
            let session = entity.read(cx).session();
            live.active_id = session.selection().active;
            live.seen = live
                .active_id
                .map(|line| (entity.entity_id(), line, session.revision()));
            live.active_idx = active_row(session);
            let active = live.active_id.and_then(|id| session.document().line(id));
            if let Some(line) = active {
                live.active_span = Some(span_ms(line));
                live.active_text = karaoke_source(line).to_vec();
                let block = HssBinding::of(session.document());
                live.is_block = block.is_some_and(|hss| hss.karaoke_block(line.id).is_some());
            }
            let state = Some(DocumentState::of(session));
            live.spans = if self.live.spans_of == state {
                Arc::clone(&self.live.spans)
            } else {
                Arc::new(line_spans(session, &self.hidden_lines))
            };
            live.spans_of = state;
        }
        self.karaoke.set_readings_apart(live.is_block);
        self.live = live;
    }

    fn on_workspace_session_changed(&mut self, cx: &mut Context<Self>) {
        let seen = self.live.seen;
        let previous = (self.live.document, self.live.active_id);
        let previous_idx = self.live.active_idx;
        self.hidden_lines_stale = true;
        self.refresh_live_session(cx);
        let line_changed = (self.live.document, self.live.active_id) != previous;
        if line_changed {
            self.previous_active_index =
                (previous_idx >= 0 && self.live.document == previous.0).then_some(previous_idx);
        }
        if line_changed || self.live.seen != seen {
            self.load_active_line_timing();
            if self.display_options.auto_scroll && self.live.active_id.is_some() {
                self.make_dialogue_visible(false, false);
            }
        }
        cx.notify();
    }

    /// Text and span of the active line, from the private test session or the workspace snapshot.
    fn active_line_record(&self) -> Option<(i32, i32, Vec<u8>)> {
        if let Some(session) = self.shared.session.as_ref() {
            let session = session.lock().ok()?;
            let line = session.document().line(session.selection().active?)?;
            let (start_ms, end_ms) = span_ms(line);
            return Some((start_ms, end_ms, karaoke_source(line).to_vec()));
        }
        let (start, end) = self.live.active_span?;
        Some((start, end, self.live.active_text.clone()))
    }

    fn on_active_line_changed(&mut self, cx: &mut Context<Self>) {
        if self.display_options.auto_scroll {
            self.make_dialogue_visible(false, false);
        }
        self.tap_line_changed(cx);
    }

    fn session_line_spans(&self) -> (Arc<Vec<AudioLineSpan>>, i32) {
        let Some(session) = self.shared.session.as_ref() else {
            return (Arc::clone(&self.live.spans), self.live.active_idx);
        };
        let Ok(session) = session.lock() else {
            return (Arc::default(), -1);
        };
        let spans = line_spans(&session, &self.hidden_lines);
        (Arc::new(spans), active_row(&session))
    }

    fn current_video_frame(&self) -> Option<AudioVideoFrame> {
        let tl = self.shared.timeline.lock().ok()?;
        let frame = self.shown_video?.paused_frame?;
        let start_ms = tl.ms_at_frame(frame)? as i32;
        let previous_ms = if frame > 0 {
            tl.ms_at_frame(frame - 1).unwrap_or(i64::from(start_ms)) as i32
        } else {
            0
        };
        let next_ms = tl.ms_at_frame(frame + 1).unwrap_or(i64::from(start_ms)) as i32;
        let start_snap_ms = if frame <= 0 {
            0
        } else {
            (previous_ms + (start_ms - previous_ms) / 2 + 5).min(start_ms)
        };
        let end_snap_ms = (start_ms + (next_ms - start_ms) / 2 + 5).min(next_ms);
        Some(AudioVideoFrame {
            previous_ms,
            start_ms,
            next_ms,
            start_snap_ms,
            end_snap_ms,
        })
    }

    fn load_active_line_timing(&mut self) {
        let (spans, active_idx) = self.session_line_spans();
        if active_idx < 0 || active_idx as usize >= spans.len() {
            return;
        }
        let prev_active = self.previous_active_index.unwrap_or(-1);
        let (start_ms, end_ms) = line_selection_with_duration(
            &spans,
            active_idx,
            prev_active,
            self.audio_settings.default_duration_ms,
        );
        self.previous_active_index = Some(active_idx);
        self.karaoke.set_current(0);
        self.selection_start_ms = start_ms;
        self.selection_end_ms = end_ms;
        self.modified = false;
        let Some((_, _, line_text)) = self.active_line_record() else {
            return;
        };
        let text: Vec<u16> = String::from_utf8_lossy(&line_text).encode_utf16().collect();
        self.karaoke.split(
            &KaraokeLine {
                text,
                start_ms: self.selection_start_ms,
                end_ms: self.selection_end_ms,
            },
            self.audio_settings.karaoke_split_mode,
            &self.audio_settings.karaoke_split_rules(),
            &KaraokeCharClass::default(),
        );
    }

    /// The panel's shortcut for `ks`, while audio is open.
    fn key_action(&self, ks: &Keystroke, cx: &App) -> Option<String> {
        if !self.shared.audio.lock().is_ok_and(|audio| audio.is_some()) {
            return None;
        }
        cx.try_global::<KeymapHandle>()?
            .0
            .read(cx)
            .action_for_window(HotkeyWindow::Audio, ks, true, 0)
    }

    /// The shortcut that `ks`, pressed in another panel, runs here.
    pub fn timing_key_action(
        &self,
        ks: &Keystroke,
        typing: bool,
        timing_layout_active: bool,
        cx: &App,
    ) -> Option<String> {
        let policy = self.audio_settings.timing_keys_everywhere;
        other_panels_pass(ks, typing, policy, timing_layout_active)
            .then(|| self.key_action(ks, cx))
            .flatten()
    }

    pub fn handle_keystroke(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.key_action(ks, cx) else {
            return false;
        };
        self.run_key_action(&action, window, cx)
    }

    pub fn run_key_action(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if action.starts_with("AUDIO_") {
            if self.shown_in == Some(window.window_handle()) && takes_focus(action) {
                window.focus(&self.focus_handle, cx);
            }
            return self.dispatch_audio_action(action, cx);
        }
        let action = action.to_owned();
        window.defer(cx, move |window, cx| {
            let _ = CommandRegistry::dispatch_global(
                &action,
                &serde_json::Value::Null,
                Some(window),
                cx,
            );
        });
        true
    }

    /// Whether `action` ran less than a tenth of a second ago, as while its key is held down.
    pub fn repeats_too_soon(&mut self, action: &str) -> bool {
        const LEAST: Duration = Duration::from_millis(100);
        let now = Instant::now();
        let too_soon = action.starts_with("AUDIO_")
            && self
                .last_key_action
                .as_ref()
                .is_some_and(|(last, at)| last == action && now.duration_since(*at) < LEAST);
        if !too_soon {
            self.last_key_action = Some((action.to_owned(), now));
        }
        too_soon
    }

    pub fn dispatch_audio_action(&mut self, action: &str, cx: &mut Context<Self>) -> bool {
        if let Some(handled) = self.tap_intercept(action, cx) {
            return handled;
        }
        match action {
            "AUDIO_SCROLL_RIGHT" => {
                let next = (self.view.position() - SCROLL_HOTKEY_STEP).max(0);
                self.view.update_position(next, false, SCROLLBAR_THICKNESS);
                cx.notify();
                true
            }
            "AUDIO_SCROLL_LEFT" => {
                let next = self.view.position() + SCROLL_HOTKEY_STEP;
                self.view.update_position(next, false, SCROLLBAR_THICKNESS);
                cx.notify();
                true
            }
            "AUDIO_PLAY" | "AUDIO_PLAY_ALT" => self.play_mode(PlayMode::Selection, cx),
            "AUDIO_PLAY_LINE" | "AUDIO_PLAY_LINE_ALT" => self.play_mode(PlayMode::Line, cx),
            "AUDIO_PLAY_500MS_BEFORE" => self.play_mode(PlayMode::Before500, cx),
            "AUDIO_PLAY_500MS_AFTER" => self.play_mode(PlayMode::After500, cx),
            "AUDIO_PLAY_500MS_FIRST" => self.play_mode(PlayMode::First500, cx),
            "AUDIO_PLAY_500MS_LAST" => self.play_mode(PlayMode::Last500, cx),
            "AUDIO_PLAY_BEFORE_MARK" => self.play_mode(PlayMode::BeforeMark, cx),
            "AUDIO_PLAY_AFTER_MARK" => self.play_mode(PlayMode::AfterMark, cx),
            "AUDIO_PLAY_TO_END" => self.play_mode(PlayMode::ToEnd, cx),
            "AUDIO_STOP" => {
                self.stop_or_resume(cx);
                true
            }
            "AUDIO_COMMIT" | "AUDIO_COMMIT_ALT" => {
                self.commit_timing(self.audio_settings.next_line_on_commit, cx)
            }
            "AUDIO_COMMIT_DEFAULT" => self.commit_with_default_timing(cx),
            "AUDIO_KARAOKE_SPLIT" => {
                if !self.karaoke_mode || self.karaoke.count() <= 0 {
                    return false;
                }
                let start_ms = self.committed_start(cx);
                let split = self.karaoke.split_at_cursor(
                    &self.view,
                    self.shown_cursor_x().map(|x| x as i32),
                    self.pointer_over,
                    start_ms,
                );
                if split {
                    self.commit_karaoke(cx);
                }
                split
            }
            "AUDIO_KARAOKE_KF" => {
                if !self.karaoke_mode || self.karaoke.count() <= 0 {
                    return false;
                }
                if self.karaoke.readings_apart() {
                    self.switch_block_tag(cx);
                    return true;
                }
                let start_ms = self.committed_start(cx);
                let changed = self
                    .karaoke
                    .switch_long_to_kf(self.audio_settings.karaoke_kf_threshold_ms(), start_ms);
                if changed {
                    self.commit_karaoke(cx);
                }
                changed
            }
            "AUDIO_PREVIOUS" | "AUDIO_PREVIOUS_ALT" => self.step_active_line(-1, cx),
            "AUDIO_NEXT" | "AUDIO_NEXT_ALT" => self.step_active_line(1, cx),
            "AUDIO_GOTO" => {
                self.make_dialogue_visible(true, false);
                cx.notify();
                true
            }
            "AUDIO_GOTO_START" => {
                self.view
                    .centre_on(self.selection_start_ms, SCROLLBAR_THICKNESS);
                cx.notify();
                true
            }
            "AUDIO_GOTO_END" => {
                self.view
                    .centre_on(self.selection_end_ms, SCROLLBAR_THICKNESS);
                cx.notify();
                true
            }
            "AUDIO_LEAD_IN" | "AUDIO_LEAD_OUT" if !self.has_audio() => true,
            "AUDIO_LEAD_IN" => {
                self.add_lead(true, false, cx);
                true
            }
            "AUDIO_LEAD_OUT" => {
                self.add_lead(false, true, cx);
                true
            }
            "AUDIO_SPEED_DOWN" => {
                self.step_speed(-1, cx);
                true
            }
            "AUDIO_SPEED_UP" => {
                self.step_speed(1, cx);
                true
            }
            _ => false,
        }
    }

    fn sync_audio_from_shared(&mut self) {
        if let Ok(slot) = self.shared.audio.lock()
            && let Some(ref audio) = *slot
        {
            self.view
                .set_source(audio.sample_rate(), audio.sample_count());
        }
        self.reload_karaoke_from_active_line();
    }

    fn reload_karaoke_from_active_line(&mut self) {
        let Some((start_ms, end_ms, line_text)) = self.active_line_record() else {
            return;
        };
        if self.selection_end_ms == 0 && end_ms > start_ms {
            self.selection_start_ms = start_ms;
            self.selection_end_ms = end_ms;
        }
        let text: Vec<u16> = String::from_utf8_lossy(&line_text).encode_utf16().collect();
        self.karaoke.split(
            &KaraokeLine {
                text,
                start_ms,
                end_ms,
            },
            self.audio_settings.karaoke_split_mode,
            &self.audio_settings.karaoke_split_rules(),
            &KaraokeCharClass::default(),
        );
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !event.keystroke.is_modifier_key() {
            hikari_shell::note_manual_user_input(hikari_shell::ManualInputSurface::Audio, cx);
        }
        if self.is_typing_in_a_field() || self.tap_key_down(event, cx) {
            return;
        }
        let Some(action) = self.key_action(&event.keystroke, cx) else {
            return;
        };
        if self.repeats_too_soon(&action) || self.run_key_action(&action, window, cx) {
            cx.stop_propagation();
        }
    }

    /// Covers the part of the waveform whose sound is not read yet.
    fn render_still_loading(
        &self,
        audio: &DisplayAudio,
        loading: Option<AudioLoading>,
        spectrum_end: Option<f32>,
        cx: &App,
    ) -> Option<Div> {
        let samples = i64::from(self.view.samples().max(1));
        let first = self.view.position_sample();
        if audio.is_decoded(first, i64::from(self.view.width()) * samples) {
            return None;
        }
        let left =
            spectrum_end.unwrap_or_else(|| ((audio.decoded() - first).max(0) / samples) as f32);
        let percent = match loading {
            Some(AudioLoading::Reading(progress)) => (progress * 100.0) as i32,
            _ => 0,
        };
        let theme = active_theme(cx);
        let mut cover = theme.roles.get(ThemeRole::Panel).to_gpui_rgba();
        cover.a = 0.85;
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .left(px(left))
                .h(px(self.view.height() as f32))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .bg(cover)
                .text_color(theme.roles.get(ThemeRole::Muted).to_gpui_rgba())
                .child(self.tr2("audio-loading-audio", &percent.to_string(), "", cx)),
        )
    }

    pub(super) fn cached_keyframes(&mut self) -> (u64, Arc<[i32]>, Arc<[i32]>) {
        if let Ok(tl) = self.shared.timeline.lock() {
            let generation = tl.generation();
            if self.cached_keyframes_gen != generation {
                self.cached_keyframes_ms = tl
                    .keyframes_ms()
                    .iter()
                    .map(|&ms| ms as i32)
                    .collect::<Vec<_>>()
                    .into();
                self.cached_keyframe_snap_ms = tl
                    .keyframe_snap_ms()
                    .iter()
                    .map(|&ms| ms as i32)
                    .collect::<Vec<_>>()
                    .into();
                self.cached_keyframes_gen = generation;
            }
        }
        (
            self.cached_keyframes_gen,
            Arc::clone(&self.cached_keyframes_ms),
            Arc::clone(&self.cached_keyframe_snap_ms),
        )
    }

    fn cached_audio_file_name(&mut self) -> String {
        if let Ok(tl) = self.shared.timeline.lock() {
            let generation = tl.generation();
            if self.cached_audio_file_name.0 != generation {
                let name = tl
                    .audio_path()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.cached_audio_file_name = (generation, name);
            }
        }
        self.cached_audio_file_name.1.clone()
    }

    fn cached_display_label(&mut self, cx: &App) -> SharedString {
        if self.cached_display_label.0 != self.locale_gen {
            self.cached_display_label = (self.locale_gen, self.tr("audio-audio-display", cx));
        }
        self.cached_display_label.1.clone()
    }

    fn prepare_visible_spectrum_tiles(
        &mut self,
        audio: &DisplayAudio,
        canvas_w: f32,
        window: &mut Window,
    ) -> Vec<(f32, f32, Arc<RenderImage>)> {
        let mut out = Vec::new();
        let spp = self.view.samples().max(1);
        let tile_span = i64::from(SPECTRUM_TILE_WIDTH) * i64::from(spp);
        if tile_span <= 0 {
            return out;
        }
        let start_sample = self.view.position_sample().max(0);
        let end_sample = start_sample + (canvas_w.max(1.0).ceil() as i64) * i64::from(spp);
        let first_tile = start_sample / tile_span;
        let last_tile = end_sample / tile_span;
        let generation = self.audio_generation;
        for ti in first_tile..=last_tile {
            if ti < 0 {
                continue;
            }
            let key = SpectrumTileKey {
                generation,
                samples_per_px: spp,
                tile_index: ti,
            };
            if !audio.is_decoded(ti * tile_span, tile_span + SPECTRUM_READ_AHEAD) {
                break;
            }
            if let Some(img) = self.spectrum_tiles.get_or_render(key, audio, window) {
                let tile_start = ti * tile_span;
                let rel_x = ((tile_start - start_sample) as f64 / f64::from(spp)) as f32;
                out.push((rel_x, SPECTRUM_TILE_WIDTH as f32, img));
            }
        }
        out
    }
}

impl Focusable for AudioPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AudioPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        offer_panel_commands(window, cx);
        let handle = window.window_handle();
        self.shown_in = Some(handle);
        self.last_window = Some(handle);
        let theme = active_theme(cx);
        apply_theme_audio_colours(&theme, &mut self.display_options);
        let options = self.display_options.clone();

        let (canvas_w, canvas_h) = match self.canvas_bounds {
            Some(bounds) => (
                f32::from(bounds.size.width).max(1.0),
                f32::from(bounds.size.height).max(32.0),
            ),
            None => {
                let viewport = window.viewport_size();
                (
                    f32::from(viewport.width).max(1.0),
                    (f32::from(viewport.height) - CHROME_HEIGHT).max(32.0),
                )
            }
        };
        self.view.resize(
            canvas_w.round() as i32,
            canvas_h.round() as i32,
            TIMELINE_HEIGHT,
            SCROLLBAR_THICKNESS,
        );
        if self.canvas_bounds.is_some() && std::mem::take(&mut self.line_waits_for_canvas) {
            self.make_dialogue_visible(false, false);
        }

        let audio = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.clone());

        self.follow_output(cx);
        self.tap_frame(window, cx);
        let (playing, cursor_ms) = self
            .shared
            .clock
            .lock()
            .map(|clock| {
                let now = Instant::now();
                (clock.is_playing(), clock.position_ms(now))
            })
            .unwrap_or((false, 0));

        if playing {
            if self.audio_settings.lock_scroll_on_cursor
                && let Some(ref a) = audio
                && a.sample_rate() > 0
            {
                let cursor_sample =
                    cursor_ms.max(0).saturating_mul(i64::from(a.sample_rate())) / 1000;
                let _ = follow_cursor(&mut self.view, cursor_sample, SCROLLBAR_THICKNESS);
            }
            if self.output_end_ms.is_none_or(|end| cursor_ms < end) {
                self.show_video_at(cursor_ms, cx);
            }
            window.request_animation_frame();
        }

        let video_ms = self.followed_video_ms().filter(|_| !playing);
        if let Some(ms) = video_ms
            && let Some(ref a) = audio
        {
            let sample = ms.max(0).saturating_mul(i64::from(a.sample_rate())) / 1000;
            let _ = follow_cursor(&mut self.view, sample, SCROLLBAR_THICKNESS);
        }
        let cursor_ms = video_ms.unwrap_or(cursor_ms);

        if self.applied_spectrum_curve != self.audio_settings.spectrum_curve {
            self.spectrum_tiles
                .set_curve(self.audio_settings.spectrum_curve, window);
            self.applied_spectrum_curve = self.audio_settings.spectrum_curve;
        }

        let scale = self.view.scale();
        let scale_bits = canonical_scale_bits(scale);
        if self.applied_spectrum_scale_bits != scale_bits {
            self.spectrum_tiles.set_scaling(scale, window);
            self.applied_spectrum_scale_bits = scale_bits;
        }

        let spectrum_colours = (
            options.spectrum_background,
            options.spectrum_echo,
            options.spectrum_inner,
        );
        if self.applied_spectrum_colours != spectrum_colours {
            self.spectrum_tiles.set_colours(
                spectrum_colours.0,
                spectrum_colours.1,
                spectrum_colours.2,
                window,
            );
            self.applied_spectrum_colours = spectrum_colours;
        }

        if (!self.spectrum_mode
            || audio.is_none()
            || self.spectrum_tiles_generation != self.audio_generation)
            && !self.spectrum_tiles.is_empty()
        {
            self.spectrum_tiles.drop_all(window);
        }
        self.spectrum_tiles_generation = self.audio_generation;

        let visible_tiles = if self.spectrum_mode {
            if let Some(ref a) = audio {
                self.prepare_visible_spectrum_tiles(a, canvas_w, window)
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        if !self.spectrum_mode
            && let Some(ref a) = audio
        {
            self.waveform_cache
                .update(self.audio_generation, a, &self.view);
        } else {
            self.waveform_cache.clear();
            self.waveform_image_cache.clear(window);
        }

        let (keyframes_gen, keyframes_ms, _) = self.cached_keyframes();

        let karaoke_fn = if self.karaoke_mode && self.karaoke.count() > 0 {
            let played =
                karaoke_syllables_played(self.karaoke.times(), playing.then_some(cursor_ms as f64));
            let apart = self.karaoke.readings_apart();
            let marks = AudioKaraokeMarks {
                times: self.karaoke.times().to_vec(),
                stripped: (0..self.karaoke.count())
                    .map(|i| {
                        if apart && self.karaoke.is_highlight(i) {
                            Vec::new()
                        } else {
                            self.karaoke.sung(i)
                        }
                    })
                    .collect(),
                readings: apart.then(|| {
                    let readings = (0..self.karaoke.count()).map(|i| self.karaoke.reading(i));
                    readings.map(Option::unwrap_or_default).collect()
                }),
                highlights: (0..self.karaoke.count())
                    .map(|i| apart && self.karaoke.is_highlight(i))
                    .collect(),
                selected: self.karaoke.selected(),
                current: self.karaoke.current(),
                hover: self.karaoke.hover(),
                character: self.karaoke.character(),
                cur_start_ms: self.selection_start_ms,
                played,
            };
            Some(karaoke_overlay(marks))
        } else {
            None
        };

        if self.hidden_lines_stale {
            self.refresh_hidden_lines(cx);
        }
        let (spans, active_idx) = self.session_line_spans();
        let out_of_view = self
            .line_out_of_view(active_idx, spans.len())
            .filter(|_| !playing && video_ms.is_none());
        let inactive =
            legacy_inactive_lines(self.display_options.inactive_lines, &spans, active_idx);
        let video_frame = self.current_video_frame();

        self.timing.drawn(
            &self.view,
            &AudioTimingSelection {
                start_ms: self.selection_start_ms,
                end_ms: self.selection_end_ms,
                modified: self.modified,
            },
        );

        let w = self.view.width();
        let h = self.view.height();
        let line_start = self.view.x_at_ms(i64::from(self.selection_start_ms)) as i64;
        let line_end = self.view.x_at_ms(i64::from(self.selection_end_ms)) as i64;
        let sel_start_cap = line_start.clamp(0, i64::from((w - 1).max(0)));
        let sel_end_cap = line_end.clamp(0, i64::from((w - 1).max(0)));

        let mut inactive_ranges = Vec::new();
        if options.inactive_lines != 0 && !inactive.is_empty() {
            let sel_x1 = self
                .view
                .x_at_ms(i64::from(self.selection_start_ms))
                .max(0.0) as i32;
            let sel_x2 = self
                .view
                .x_at_ms(i64::from(self.selection_end_ms))
                .min(w as f32) as i32;
            for &(start_ms, end_ms) in &inactive {
                let shade_x1 = self.view.x_at_ms(i64::from(start_ms)) as i32;
                let shade_x2 = self.view.x_at_ms(i64::from(end_ms)) as i32;
                if shade_x2 < 0 || shade_x1 > w {
                    continue;
                }
                let mut x1 = shade_x1.max(0);
                let mut x2 = shade_x2.min(w);
                let x3 = x1.max(sel_x2);
                let x4 = x2.max(sel_x2);
                x1 = x1.min(sel_x1);
                x2 = x2.min(sel_x1);
                inactive_ranges.push((shade_x1, shade_x2, x1, x2, x3, x4));
            }
        }

        let waveform_sel = if options.draw_selection_background {
            if self.modified {
                options.waveform_modified
            } else {
                options.waveform_selected
            }
        } else {
            options.waveform
        };
        let spectrum_active = self.spectrum_mode && !visible_tiles.is_empty();
        let promoted = if !self.spectrum_mode
            && let Some(ref a) = audio
        {
            let wave_key = WaveformImageKey {
                audio_generation: self.audio_generation,
                decoded_samples: a.decoded(),
                finished: a.finished(),
                position_sample: self.view.position_sample(),
                width: w,
                height: h,
                samples_per_px: self.view.samples(),
                scale_bits,
                waveform_colour: options.waveform,
                selected_colour: waveform_sel,
                inactive_colour: options.waveform_inactive,
            };
            self.waveform_image_cache.prepare(
                wave_key,
                self.waveform_cache.columns_arc(),
                sel_end_cap > sel_start_cap,
                !inactive_ranges.is_empty(),
                window,
            )
        } else {
            None
        };
        let waveform_columns = if !self.spectrum_mode && promoted.is_none() {
            Some(Arc::clone(self.waveform_cache.columns_arc()))
        } else {
            None
        };

        let spectrum_end = self.spectrum_mode.then(|| {
            visible_tiles
                .last()
                .map_or(0.0, |(left, width, _)| left + width)
        });

        let backdrop_snap = BackdropSnapshot {
            width: w,
            height: h,
            timeline_height: self.view.timeline_height(),
            position: self.view.position(),
            samples: self.view.samples(),
            sample_rate: self.view.sample_rate(),
            background: options.background,
            timescale_background: options.timescale_background,
            timescale_text: options.timescale_text,
            spectrum_mode: spectrum_active,
            spectrum_tiles: visible_tiles,
            scale_factor_bits: window.scale_factor().to_bits(),
            font_family: window.text_style().font_family,
        };
        if self.backdrop_view.read(cx).snapshot() != &backdrop_snap
            && self
                .backdrop_view
                .update(cx, |view, _| view.replace_snapshot(backdrop_snap))
        {
            self.backdrop_render_gen = self.backdrop_render_gen.wrapping_add(1);
        }

        let gridlines_snap = GridlinesSnapshot {
            width: w,
            height: h,
            position: self.view.position(),
            samples: self.view.samples(),
            sample_rate: self.view.sample_rate(),
            draw_second_boundaries: options.draw_second_boundaries,
            second_boundaries: options.second_boundaries,
            draw_keyframes: options.draw_keyframes,
            keyframe_colour: options.keyframe,
            keyframes_gen,
            keyframes_ms,
        };
        if self.gridlines_view.read(cx).snapshot() != &gridlines_snap
            && self
                .gridlines_view
                .update(cx, |view, _| view.replace_snapshot(gridlines_snap))
        {
            self.gridlines_render_gen = self.gridlines_render_gen.wrapping_add(1);
        }

        let karaoke_shapes = if let Some(ref overlay) = karaoke_fn {
            let text_width = audio_text_width_cached(window, Rc::clone(&self.text_cache));
            self.text_width = Some(Rc::clone(&text_width));
            build_karaoke_shapes(
                Some(overlay),
                &self.view,
                line_start,
                text_width.as_ref(),
                &options,
            )
        } else {
            if self.text_width.is_none() {
                self.text_width =
                    Some(audio_text_width_cached(window, Rc::clone(&self.text_cache)));
            }
            Vec::new()
        };

        let cursor_shapes = if playing || video_ms.is_some() {
            let cx_pos = self.view.x_at_ms(cursor_ms);
            if cx_pos >= 0.0 && cx_pos <= w as f32 {
                audio_cursor(&self.view, cx_pos, true, &options, self.karaoke_rows())
            } else {
                Vec::new()
            }
        } else if let Some(hx) = self.pointer_line_x() {
            audio_cursor(&self.view, hx, false, &options, self.karaoke_rows())
        } else {
            Vec::new()
        };

        let waveform_layer = WaveformLayerData {
            width: w,
            height: h,
            spectrum_mode: spectrum_active,
            line_start,
            line_end,
            sel_start_cap,
            sel_end_cap,
            draw_selection_background: options.draw_selection_background,
            selection_bg_colour: if self.modified {
                options.selection_modified
            } else {
                options.selection_background
            },
            waveform_colour: options.waveform,
            waveform_sel_colour: waveform_sel,
            inactive_bg_colour: options.inactive_background,
            inactive_waveform_colour: options.waveform_inactive,
            inactive_boundary_colour: options.inactive_boundary,
            line_boundary_width: options.line_boundary_width as f32,
            inactive_ranges,
            promoted,
            columns: waveform_columns,
        };

        let foreground_layer = ForegroundOverlayData {
            width: w,
            height: h,
            line_start,
            line_end,
            line_boundary_width: options.line_boundary_width,
            line_start_colour: options.line_start,
            line_end_colour: options.line_end,
            cursor_colour: options.cursor,
            waveform_colour: options.waveform,
            line_boundary_mark: options.line_boundary_mark,
            modified: self.modified,
            focused: self.focus_handle.is_focused(window),
            mark: self.timing.has_mark().then(|| {
                let ms = self.timing.mark_ms();
                (self.view.x_at_ms(i64::from(ms)) as i64, ms)
            }),
            video_frame: compute_video_frame_overlay(&self.view, &options, video_frame),
            karaoke_shapes,
            cursor_shapes,
        };

        let entity = cx.entity().clone();
        let text_cache = Rc::clone(&self.text_cache);

        let panel_bg = theme.roles.get(ThemeRole::Panel).to_gpui_rgba();
        let has_audio = audio.is_some();
        let loading = self.shared.loading.lock().map_or(None, |loading| *loading);
        let still_loading = audio
            .as_deref()
            .and_then(|audio| self.render_still_loading(audio, loading, spectrum_end, cx));
        let no_audio_text = (!has_audio).then(|| match loading {
            Some(AudioLoading::Indexing(percent)) => {
                self.tr2("audio-indexing-video", &percent.to_string(), "", cx)
            }
            _ => self.tr("audio-no-audio-open", cx),
        });
        let display_label = has_audio.then(|| self.cached_display_label(cx));
        let file_name = has_audio.then(|| self.cached_audio_file_name());
        let mut body = div()
            .id("audio-display")
            .when_some(display_label.zip(file_name), |body, (label, desc)| {
                body.role(accesskit::Role::Image)
                    .aria_label(label)
                    .aria_description(desc)
            })
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .w_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_hover_move))
            .on_hover(cx.listener(Self::on_canvas_hover))
            .when_some(self.mouse_cursor, |body, cursor| body.cursor(cursor))
            .child(self.drag_tracker(cx))
            .child(
                div()
                    .id(("audio-backdrop-host", self.backdrop_render_gen))
                    .absolute()
                    .inset_0()
                    .child(
                        self.backdrop_view
                            .clone()
                            .cached(AudioBackdropView::cached_style()),
                    ),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |panel, cx| {
                            if panel.canvas_bounds.map(|b| b.size) != Some(bounds.size) {
                                window.redraw_before_present();
                                cx.notify();
                            }
                            panel.canvas_bounds = Some(bounds);
                        });
                    },
                    move |bounds, (), window, _| {
                        paint_waveform_layer(window, bounds, &waveform_layer);
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .id(("audio-gridlines-host", self.gridlines_render_gen))
                    .absolute()
                    .inset_0()
                    .child(
                        self.gridlines_view
                            .clone()
                            .cached(AudioGridlinesView::cached_style()),
                    ),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        paint_foreground_overlay(
                            window,
                            cx,
                            bounds,
                            &foreground_layer,
                            &mut text_cache.borrow_mut(),
                        );
                    },
                )
                .absolute()
                .inset_0(),
            )
            .children(still_loading)
            .children(self.render_tap_lane(window, cx))
            .children(out_of_view.map(|side| self.render_back_to_line(side, window, cx)))
            .children(self.syllable_edit_popover(cx));
        if let Some(empty_title) = no_audio_text {
            body = body.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(panel_bg)
                    .child(EmptyStateView::new(empty_title).with_icon("audio-waveform")),
            );
        }

        let root = div()
            .id("hikari-audio-panel")
            .key_context(hikari_shell::AUDIO_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(panel_bg)
            .text_color(theme.roles.get(ThemeRole::Text).to_gpui_rgba())
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| this.on_wheel(event, cx)))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::tap_key_up))
            .children(self.render_tap_bar(window, cx));
        if !has_audio {
            return root.child(body);
        }
        self.sync_chrome_in_render(window, cx);
        let scroll_track = div()
            .id(("audio-scroll-host", self.scroll_render_gen))
            .flex_shrink_0()
            .w_full()
            .h(px(SCROLL_TRACK_HEIGHT))
            .mb(px(4.0))
            .child(
                self.scroll_track_view
                    .clone()
                    .cached(AudioScrollTrackView::cached_style()),
            );
        let slider_column = self.shows_panel_control(SLIDERS).then(|| {
            self.slider_column_view
                .clone()
                .cached(AudioSliderColumnView::cached_style())
        });
        let button_row = div()
            .id(("audio-buttons-host", self.button_row_render_gen))
            .flex_shrink_0()
            .w_full()
            .h(px(buttons::ROW_HEIGHT))
            .mb(px(2.0))
            .child(
                self.button_row_view
                    .clone()
                    .cached(AudioButtonRowView::cached_style()),
            );
        let display = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(body)
            .child(scroll_track);
        root.child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(display)
                .children(slider_column),
        )
        .child(button_row)
        .child(self.scroll_drag_tracker(cx))
    }
}

pub(super) fn tr_i18n(i18n: &Entity<I18nEntity>, id: &str, cx: &App) -> SharedString {
    SharedString::from(i18n.read(cx).get(id).into_owned())
}

pub(super) fn tr1_i18n(i18n: &Entity<I18nEntity>, id: &str, arg1: &str, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    let mut out = String::new();
    if i18n.read(cx).format_into(id, &args, &mut out) {
        SharedString::from(out)
    } else {
        tr_i18n(i18n, id, cx)
    }
}

pub(super) fn tr2_i18n(
    i18n: &Entity<I18nEntity>,
    id: &str,
    arg1: &str,
    arg2: &str,
    cx: &App,
) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    args.set("arg2", arg2);
    let mut out = String::new();
    if i18n.read(cx).format_into(id, &args, &mut out) {
        SharedString::from(out)
    } else {
        tr_i18n(i18n, id, cx)
    }
}

pub(super) fn bound_audio_key_from(symbol: &str, cx: &App) -> Option<String> {
    cx.try_global::<KeymapHandle>().and_then(|h| {
        h.0.read(cx)
            .accel_of(symbol, HotkeyWindow::Audio)
            .filter(|s| !s.is_empty())
            .map(shown_keys)
    })
}

pub(super) fn audio_key_text_from(
    i18n: &Entity<I18nEntity>,
    symbol: &str,
    alt: Option<&str>,
    cx: &App,
) -> Option<SharedString> {
    let primary = bound_audio_key_from(symbol, cx);
    let secondary = alt.and_then(|alt_sym| bound_audio_key_from(alt_sym, cx));
    match (primary, secondary) {
        (Some(a), Some(b)) => Some(tr2_i18n(i18n, "audio-or", &a, &b, cx)),
        (Some(a), None) => Some(SharedString::from(a)),
        (None, Some(b)) => Some(SharedString::from(b)),
        (None, None) => None,
    }
}

pub(super) fn audio_tip_from(
    i18n: &Entity<I18nEntity>,
    text: &str,
    symbol: &str,
    alt: Option<&str>,
    cx: &App,
) -> SharedString {
    let mut tip = match audio_key_text_from(i18n, symbol, alt, cx) {
        Some(key) if !key.is_empty() => format!("{text} ({key})"),
        _ => text.to_owned(),
    };
    tip.push('\n');
    tip.push_str(&tr_i18n(i18n, "audio-shift-click-to-set-a", cx));
    if alt.is_some() {
        tip.push('\n');
        tip.push_str(&tr_i18n(i18n, "audio-ctrl-click-to-set-a", cx));
    }
    SharedString::from(tip)
}

impl AudioPanelView {
    fn open_menu_for_chrome(&self, window: Option<&Window>, cx: &App) -> Option<AudioMenu> {
        let menu = self.open_menu?;
        let window_id = window
            .map(|w| w.window_handle().window_id())
            .or_else(|| self.shown_in.map(|h| h.window_id()))?;
        context_menu_for(window_id, cx)
            .is_some_and(|host| host.read(cx).is_open())
            .then_some(menu)
    }

    fn slider_column_snapshot(&self) -> SliderColumnSnapshot {
        SliderColumnSnapshot {
            horizontal_zoom: self.audio_settings.horizontal_zoom,
            vertical_zoom: self.audio_settings.vertical_zoom,
            effective_volume: self.audio_settings.effective_volume(),
            linked: self.audio_settings.link,
            locale_gen: self.locale_gen,
        }
    }

    fn button_row_matches(
        &self,
        current: &ButtonRowSnapshot,
        open_menu: Option<AudioMenu>,
    ) -> bool {
        current.matches(
            &self.audio_settings.panel_controls,
            &self.audio_settings.play_around,
            self.audio_settings.auto_commit,
            self.audio_settings.next_line_on_commit,
            self.karaoke_mode,
            self.audio_settings.karaoke_split_mode,
            self.tap_on(),
            self.spectrum_mode,
            self.display_options.auto_scroll,
            self.audio_settings.sync_video,
            self.audio_settings.spectrum_curve == SpectrumCurve::Speech,
            self.view.samples_percent().clamp(1, 100),
            self.audio_settings.effective_volume(),
            self.audio_settings.speed_percent,
            &self.output_device_label,
            open_menu,
            self.locale_gen,
            self.keymap_gen,
        )
    }

    fn build_button_row_snapshot(&self, open_menu: Option<AudioMenu>) -> ButtonRowSnapshot {
        ButtonRowSnapshot {
            panel_controls: self.audio_settings.panel_controls.clone(),
            play_around: self.audio_settings.play_around.clone(),
            auto_commit: self.audio_settings.auto_commit,
            next_line_on_commit: self.audio_settings.next_line_on_commit,
            karaoke_mode: self.karaoke_mode,
            karaoke_split_mode: self.audio_settings.karaoke_split_mode,
            tap_on: self.tap_on(),
            spectrum_mode: self.spectrum_mode,
            auto_scroll: self.display_options.auto_scroll,
            sync_video: self.audio_settings.sync_video,
            speech_spectrum: self.audio_settings.spectrum_curve == SpectrumCurve::Speech,
            samples_percent: self.view.samples_percent().clamp(1, 100),
            effective_volume: self.audio_settings.effective_volume(),
            speed_percent: self.audio_settings.speed_percent,
            output_device: self.output_device_label.clone(),
            open_menu,
            locale_gen: self.locale_gen,
            keymap_gen: self.keymap_gen,
        }
    }

    fn sync_chrome(&mut self, window: Option<&Window>, cx: &mut Context<Self>) {
        let scroll_snap = ScrollTrackSnapshot {
            bar: self.view.scrollbar(),
        };
        if self.scroll_track_view.read(cx).snapshot() != scroll_snap {
            self.scroll_track_view
                .update(cx, |view, cx| view.sync(scroll_snap, cx));
        }

        let slider_snap = self.slider_column_snapshot();
        if self.slider_column_view.read(cx).snapshot() != slider_snap {
            self.slider_column_view
                .update(cx, |view, cx| view.sync(slider_snap, cx));
        }

        let open_menu = self.open_menu_for_chrome(window, cx);
        if !self.button_row_matches(self.button_row_view.read(cx).snapshot(), open_menu) {
            let next = self.build_button_row_snapshot(open_menu);
            self.button_row_view
                .update(cx, |view, cx| view.sync(next, cx));
        }
    }

    fn sync_chrome_in_render(&mut self, window: &Window, cx: &mut Context<Self>) {
        let scroll_snap = ScrollTrackSnapshot {
            bar: self.view.scrollbar(),
        };
        if self.scroll_track_view.read(cx).snapshot() != scroll_snap
            && self
                .scroll_track_view
                .update(cx, |view, _| view.replace_snapshot(scroll_snap))
        {
            self.scroll_render_gen = self.scroll_render_gen.wrapping_add(1);
        }

        let slider_snap = self.slider_column_snapshot();
        if self.slider_column_view.read(cx).snapshot() != slider_snap
            && self
                .slider_column_view
                .update(cx, |view, cx| view.sync(slider_snap, cx))
        {
            window.request_animation_frame();
        }

        let open_menu = self.open_menu_for_chrome(window.into(), cx);
        if !self.button_row_matches(self.button_row_view.read(cx).snapshot(), open_menu) {
            let next = self.build_button_row_snapshot(open_menu);
            if self
                .button_row_view
                .update(cx, |view, _| view.replace_snapshot(next))
            {
                self.button_row_render_gen = self.button_row_render_gen.wrapping_add(1);
            }
        }
    }

    fn scroll_to_track_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let (Some(grab), Some(bounds)) = (self.scroll_drag, self.scroll_track_bounds.get()) else {
            return;
        };
        let bar = self.view.scrollbar();
        let width = f32::from(bounds.size.width).max(1.0);
        let at = f32::from(x - bounds.origin.x) / width - grab;
        let position = (at * bar.range as f32).round() as i64;
        self.set_scroll_position(position.clamp(0, i64::from(bar.range.max(0))), cx);
    }

    fn scroll_drag_tracker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let on_move = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.dragging() {
                        let _ = on_move
                            .update(cx, |this, cx| this.scroll_to_track_x(ev.position.x, cx));
                    }
                });
                let on_up = entity.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let _ = on_up.update(cx, |this, cx| {
                            if this.scroll_drag.take().is_some() {
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        tr_i18n(&self.i18n, id, cx)
    }

    fn tr2(&self, id: &str, arg1: &str, arg2: &str, cx: &App) -> SharedString {
        tr2_i18n(&self.i18n, id, arg1, arg2, cx)
    }

    fn shows_panel_control(&self, id: &str) -> bool {
        self.audio_settings.panel_controls.iter().any(|c| c == id)
    }

    fn bound_audio_key(&self, symbol: &str, cx: &App) -> Option<String> {
        bound_audio_key_from(symbol, cx)
    }

    fn audio_key_text(&self, symbol: &str, alt: Option<&str>, cx: &App) -> Option<SharedString> {
        audio_key_text_from(&self.i18n, symbol, alt, cx)
    }

    fn audio_tip(&self, text: &str, symbol: &str, alt: Option<&str>, cx: &App) -> SharedString {
        audio_tip_from(&self.i18n, text, symbol, alt, cx)
    }

    fn register_commit_option_commands(&self, cx: &mut Context<Self>) {
        if !cx.has_global::<CommandRegistry>() {
            return;
        }
        let auto_run = cx.entity().downgrade();
        let auto_check = cx.entity().downgrade();
        let next_run = cx.entity().downgrade();
        let next_check = cx.entity().downgrade();
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(CMD_AUTO_COMMIT, move |_args, window, cx| {
                let Some(panel) = auto_run.upgrade() else {
                    return Err(CommandError::Execution("audio panel closed".to_owned()));
                };
                panel.update(cx, |this, cx| {
                    let next = !this.audio_settings.auto_commit;
                    this.set_commit_option(ids::AUDIO_AUTO_COMMIT, next, window, cx);
                });
                Ok(Default::default())
            });
            reg.set_checked(CMD_AUTO_COMMIT, move |cx| {
                auto_check
                    .upgrade()
                    .is_some_and(|panel| panel.read(cx).audio_settings.auto_commit)
            });
            reg.register_handler(CMD_NEXT_LINE_ON_COMMIT, move |_args, window, cx| {
                let Some(panel) = next_run.upgrade() else {
                    return Err(CommandError::Execution("audio panel closed".to_owned()));
                };
                panel.update(cx, |this, cx| {
                    let next = !this.audio_settings.next_line_on_commit;
                    this.set_commit_option(ids::AUDIO_NEXT_LINE_ON_COMMIT, next, window, cx);
                });
                Ok(Default::default())
            });
            reg.set_checked(CMD_NEXT_LINE_ON_COMMIT, move |cx| {
                next_check
                    .upgrade()
                    .is_some_and(|panel| panel.read(cx).audio_settings.next_line_on_commit)
            });
        });
    }

    fn set_commit_option(
        &mut self,
        id: &'static str,
        on: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.set_bool_setting(id, on, cx);
        match id {
            ids::AUDIO_AUTO_COMMIT => {
                self.audio_settings.auto_commit = on;
                self.timing_options.auto_commit = on;
            }
            ids::AUDIO_NEXT_LINE_ON_COMMIT => {
                self.audio_settings.next_line_on_commit = on;
            }
            _ => {}
        }
        if let Some(window) = window {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn choose_play_around(&mut self, symbol: &str, cx: &mut Context<Self>) {
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(
                    ids::AUDIO_PLAY_AROUND,
                    SettingValue::Text(symbol.to_owned()),
                    cx,
                );
            });
        }
        self.audio_settings.play_around = symbol.to_owned();
        let _ = self.dispatch_audio_action(symbol, cx);
        cx.notify();
    }

    fn split_face_bounds(&self, menu: AudioMenu) -> Rc<Cell<Option<Bounds<Pixels>>>> {
        self.face_bounds.get(menu)
    }

    fn build_menu_items(&self, menu: AudioMenu, cx: &mut Context<Self>) -> Vec<MenuItem> {
        match menu {
            AudioMenu::Zoom => self.zoom_menu_rows(cx),
            AudioMenu::Output => self.output_menu_rows(true, cx),
            AudioMenu::PlayAround => {
                let chosen = self.play_around_choice().symbol;
                let mut items = Vec::with_capacity(PLAY_AROUNDS.len() + 1);
                for (idx, play) in PLAY_AROUNDS.iter().enumerate() {
                    if idx == PLAY_AROUND_MARKS_FROM {
                        items.push(MenuItem::Separator);
                    }
                    items.push(MenuItem::from(
                        self.play_row(play, cx).radio(play.symbol == chosen),
                    ));
                }
                items
            }
            AudioMenu::Commit => {
                let mut apply =
                    MenuItem::literal("AUDIO_COMMIT", self.tr("audio-apply-changes", cx))
                        .icon("commit")
                        .enabled(true)
                        .gesture(HotkeyWindow::Audio, true);
                if let Some(key) = self.audio_key_text("AUDIO_COMMIT", Some("AUDIO_COMMIT_ALT"), cx)
                {
                    apply = apply.shortcut(key);
                }
                vec![
                    MenuItem::from(apply),
                    MenuItem::Separator,
                    self.auto_commit_row(cx),
                    self.next_line_row(cx),
                ]
            }
            AudioMenu::Karaoke => self.syllable_rows(cx),
            AudioMenu::More => self.more_menu_rows(cx),
            AudioMenu::Customise => self.customise_menu_rows(cx),
            AudioMenu::Tap => self.tap_menu_rows(cx),
        }
    }

    fn ensure_context_menu_sub(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(host) = context_menu_for(window.window_handle().window_id(), cx) else {
            return;
        };
        if self.context_menu_host == Some(host.entity_id()) {
            return;
        }
        self.context_menu_host = Some(host.entity_id());
        self._context_menu_sub = Some(cx.subscribe(&host, |this, _, ev: &ContextMenuEvent, cx| {
            if *ev == ContextMenuEvent::Closed && this.open_menu.take().is_some() {
                cx.notify();
            }
        }));
    }

    fn open_split_menu(
        &mut self,
        menu: AudioMenu,
        fallback_anchor: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(menu, AudioMenu::Commit | AudioMenu::More) {
            self.register_commit_option_commands(cx);
        }
        if matches!(menu, AudioMenu::Tap | AudioMenu::More) {
            self.register_tap_commands(cx);
        }
        let bounds = self.split_face_bounds(menu).get();
        let anchor = bounds.map_or(fallback_anchor, |b| b.bottom_left());
        self.open_menu_at(menu, anchor, bounds, window, cx);
    }

    /// Opens the menu of volume, speed and output device at `anchor` of any window.
    pub fn open_output_menu(
        &mut self,
        anchor: gpui::Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu_at(AudioMenu::Output, anchor, None, window, cx);
    }

    fn open_menu_at(
        &mut self,
        menu: AudioMenu,
        anchor: gpui::Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_context_menu_sub(window, cx);
        let items = self.build_menu_items(menu, cx);
        let entity = cx.entity().downgrade();
        let mut spec =
            ContextMenuSpec::new(anchor, items).on_activate(move |symbol, args, window, cx| {
                match menu {
                    AudioMenu::PlayAround => {
                        let _ = entity.update(cx, |this, cx| this.choose_play_around(symbol, cx));
                        true
                    }
                    AudioMenu::Commit => {
                        if symbol == "AUDIO_COMMIT" {
                            let _ = entity.update(cx, |this, cx| {
                                let _ = this.dispatch_audio_action(symbol, cx);
                            });
                            true
                        } else {
                            false
                        }
                    }
                    AudioMenu::Karaoke => {
                        let _ = entity.update(cx, |this, cx| {
                            let _ = this.run_block_row(symbol, window, cx)
                                || this.dispatch_audio_action(symbol, cx);
                        });
                        true
                    }
                    AudioMenu::Zoom | AudioMenu::Output => entity
                        .update(cx, |this, cx| this.run_level_menu_row(symbol, args, cx))
                        .unwrap_or(false),
                    AudioMenu::More => entity
                        .update(cx, |this, cx| {
                            this.run_more_menu_row(symbol, args, window, cx)
                        })
                        .unwrap_or(false),
                    AudioMenu::Customise => entity
                        .update(cx, |this, cx| {
                            this.run_customise_menu_row(symbol, args, window, cx)
                        })
                        .unwrap_or(false),
                    AudioMenu::Tap => entity
                        .update(cx, |this, cx| {
                            this.run_tap_menu_row(symbol, args, window, cx)
                        })
                        .unwrap_or(false),
                }
            });
        if let Some(face_bounds) = below {
            spec = spec.below(face_bounds);
        }
        if show_context_menu(window, cx, spec) {
            self.open_menu = Some(menu);
            self.menu_window = Some(window.window_handle());
            cx.notify();
        }
    }

    fn set_bool_setting(&self, id: &'static str, value: bool, cx: &mut Context<Self>) {
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(id, SettingValue::Bool(value), cx);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::Entity;
    use hikari_document::{Command, DocumentTime, SharedLine, SubtitleDocument};
    use hikari_shell::{DocumentSessionEntity, WorkspaceEntity, install_shell_globals};
    use hikari_test_support::{run_headless_no_gpu, viewport};

    use super::*;

    struct Filter(HashSet<LineId>);

    impl gpui::Global for Filter {}

    fn edit(
        session: &Entity<DocumentSessionEntity>,
        cx: &mut App,
        change: impl FnOnce(&mut SubtitleDocument) -> bool,
    ) {
        session.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                let command =
                    Command::new("Edit", session.revision(), BTreeSet::new(), false, change);
                session.run(command).expect("the edit applies");
            });
        });
    }

    fn select(session: &Entity<DocumentSessionEntity>, line: LineId, cx: &mut App) {
        session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| s.set_selection(Selection::single(line)));
        });
    }

    #[test]
    fn line_spans_stay_while_only_the_selection_changes_and_follow_every_other_change() {
        run_headless_no_gpu(|app| async move {
            let (workspace, first, second) = app.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let ids = workspace.update(cx, |workspace, cx| {
                    [(); 2].map(|()| workspace.create_new(cx))
                });
                let [first, second] = ids.map(|id| {
                    let session = workspace.read(cx).session_entity(id).expect("open");
                    (id, session)
                });
                workspace.update(cx, |workspace, cx| workspace.set_active(first.0, cx));
                (workspace, first, second)
            });
            let lines = |cx: &App| -> Vec<LineId> {
                let session = first.1.read(cx).session();
                session.document().lines().map(|line| line.id).collect()
            };
            app.update(|cx| {
                let only = lines(cx)[0];
                edit(&first.1, cx, |document| {
                    let mut line = document.line(only).expect("a line").clone();
                    for start_s in 1..4 {
                        let line = line.make_mut();
                        line.start.value = DocumentTime::from_microseconds(start_s * 1_000_000);
                        line.end.value = DocumentTime::from_microseconds(start_s * 1_500_000);
                        document.append_line(&SharedLine::new(line.clone()));
                    }
                    true
                });
            });
            let win = app
                .open_window(viewport(400, 200), |_, cx| {
                    cx.new(|cx| AudioPanelView::new(AudioPanelShared::default(), cx))
                })
                .await?;
            let shown = || {
                app.update_window(win, |view, _, cx| {
                    let panel = view.downcast::<AudioPanelView>().expect("the Audio panel");
                    panel.update(cx, |panel, cx| {
                        panel.refresh_hidden_lines(cx);
                        let session = shown_session(panel.shell, cx).expect("a document");
                        let session = session.read(cx).session();
                        let fresh = line_spans(session, &panel.hidden_lines);
                        assert_eq!(*panel.live.spans, fresh);
                        assert_eq!(panel.live.active_idx, active_row(session));
                        Arc::clone(&panel.live.spans)
                    })
                })
            };

            let ids = app.update(|cx| lines(cx));
            let before = shown()?;
            assert_eq!(before.len(), 4);
            app.update(|cx| select(&first.1, ids[2], cx));
            assert!(Arc::ptr_eq(&shown()?, &before));

            app.update(|cx| {
                edit(&first.1, cx, |document| {
                    let mut line = document.line(ids[1]).expect("a line").clone();
                    line.make_mut().end.value = DocumentTime::from_microseconds(9_000_000);
                    document.replace_line(line)
                });
            });
            assert_eq!(shown()?[1].end_ms, 9_000);
            app.update(|cx| {
                first.1.update(cx, |entity, cx| {
                    assert!(entity.update_session(cx, DocumentSession::undo));
                });
            });
            assert_eq!(shown()?[1].end_ms, before[1].end_ms);
            app.update(|cx| {
                edit(&first.1, cx, |document| {
                    document.move_line(ids[3], Some(ids[0])) && document.remove_line(ids[1])
                });
            });
            let moved = shown()?;
            assert_eq!((moved.len(), moved[0].start_ms), (3, before[3].start_ms));

            app.update(|cx| {
                cx.set_global(Filter(HashSet::from([ids[0], ids[2]])));
                cx.set_global(ShownLines(|cx| Some(cx.global::<Filter>().0.clone())));
            });
            let visible: Vec<_> = shown()?.iter().map(|span| span.visible).collect();
            assert_eq!(visible, [false, true, true]);

            app.update(|cx| {
                workspace.update(cx, |workspace, cx| workspace.set_active(second.0, cx));
            });
            assert_eq!(shown()?.len(), 1);
            Ok(())
        })
        .expect("headless Audio panel");
    }

    #[gpui::test]
    fn audio_panel_caches_waveform_text_and_static_chrome_across_scrub_and_invalidates_cleanly(
        cx: &mut gpui::TestAppContext,
    ) {
        use hikari_audio_core::{legacy_waveform, ram_audio_store};

        fn tone(freq: f64) -> Arc<DisplayAudio> {
            let rate = 48_000;
            let count = i64::from(rate) * 30;
            let audio = Arc::new(DisplayAudio::new(rate, count, Some(ram_audio_store(1))));
            let mut chunk = vec![0i16; 4096];
            let mut written = 0i64;
            while written < count {
                let n = (count - written).min(chunk.len() as i64) as usize;
                for (i, sample) in chunk.iter_mut().take(n).enumerate() {
                    let t = (written + i as i64) as f64 / f64::from(rate);
                    *sample = ((2.0 * std::f64::consts::PI * freq * t).sin() * 20_000.0) as i16;
                }
                audio.append_frames(&chunk[..n], n as i64, 1);
                written += n as i64;
            }
            audio.finish();
            audio
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        struct Counters {
            wave_comp: u64,
            wave_hits: u64,
            wave_promotions: u64,
            wave_img_hits: u64,
            text_line_misses: u64,
            backdrop_renders: u64,
            gridlines_renders: u64,
            button_renders: u64,
            slider_renders: u64,
            scroll_renders: u64,
        }

        cx.update(install_shell_globals);
        let audio1 = tone(440.0);
        let audio2 = tone(880.0);
        let shared = AudioPanelShared {
            audio: Arc::new(Mutex::new(Some(Arc::clone(&audio1)))),
            ..AudioPanelShared::default()
        };
        let clock = Arc::clone(&shared.clock);
        let (panel, cx) = cx.add_window_view(|_, cx| {
            let mut panel = AudioPanelView::new(shared, cx);
            panel.audio_settings.panel_controls =
                vec![button_row::PLAY_AROUND.to_owned(), SLIDERS.to_owned()];
            panel.set_horizontal_zoom(50, 0.5, cx);
            panel.set_selection_ms(500, 2500, cx);
            panel
        });
        cx.simulate_resize(gpui::size(px(640.0), px(200.0)));
        for _ in 0..2 {
            panel.update(cx, |_, cx| cx.notify());
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
        }

        let read_counters = |cx: &mut gpui::VisualTestContext| {
            panel.read_with(cx, |p, cx| {
                let text = p.text_cache.borrow();
                Counters {
                    wave_comp: p.waveform_cache.computations(),
                    wave_hits: p.waveform_cache.hits(),
                    wave_promotions: p.waveform_image_cache.promotions(),
                    wave_img_hits: p.waveform_image_cache.image_hits(),
                    text_line_misses: text.line_misses(),
                    backdrop_renders: p.backdrop_view.read(cx).render_count(),
                    gridlines_renders: p.gridlines_view.read(cx).render_count(),
                    button_renders: p.button_row_view.read(cx).render_count(),
                    slider_renders: p.slider_column_view.read(cx).render_count(),
                    scroll_renders: p.scroll_track_view.read(cx).render_count(),
                }
            })
        };

        let base = read_counters(cx);
        assert!(base.wave_comp >= 1);
        assert!(base.backdrop_renders >= 1);
        assert!(base.gridlines_renders >= 1);
        assert!(base.button_renders >= 1);
        assert!(base.slider_renders >= 1);
        assert!(base.scroll_renders >= 1);

        for (hx, sel_start, sel_end, play_ms) in [
            (120.0, 600, 2400, 700),
            (180.0, 650, 2350, 950),
            (240.0, 700, 2300, 1200),
        ] {
            clock.lock().unwrap().seek_ms(play_ms, Instant::now());
            panel.update(cx, |p, cx| {
                p.hover_x = Some(hx);
                p.set_selection_ms(sel_start, sel_end, cx);
            });
            cx.run_until_parked();
        }

        let after_scrub = read_counters(cx);
        assert_eq!(after_scrub.wave_comp, base.wave_comp);
        assert!(after_scrub.wave_hits >= base.wave_hits + 3);
        assert_eq!(after_scrub.backdrop_renders, base.backdrop_renders);
        assert_eq!(after_scrub.gridlines_renders, base.gridlines_renders);
        assert!(after_scrub.wave_promotions >= 1);
        assert!(after_scrub.wave_img_hits > base.wave_img_hits);
        assert_eq!(after_scrub.button_renders, base.button_renders);
        assert_eq!(after_scrub.slider_renders, base.slider_renders);
        assert_eq!(after_scrub.scroll_renders, base.scroll_renders);

        panel.update(cx, |p, cx| p.scroll_to_sample(96_000, cx));
        cx.run_until_parked();
        assert!(panel.read_with(cx, |p, _| p.view.scrollbar().position) > 0);
        let after_scroll = read_counters(cx);
        assert_eq!(after_scroll.wave_comp, after_scrub.wave_comp + 1);
        assert_eq!(
            after_scroll.backdrop_renders,
            after_scrub.backdrop_renders + 1
        );
        assert_eq!(
            after_scroll.gridlines_renders,
            after_scrub.gridlines_renders + 1
        );
        assert_eq!(after_scroll.scroll_renders, after_scrub.scroll_renders + 1);
        assert_eq!(after_scroll.button_renders, after_scrub.button_renders);
        assert_eq!(after_scroll.slider_renders, after_scrub.slider_renders);

        panel.update(cx, |p, cx| p.set_horizontal_zoom(35, 0.5, cx));
        cx.run_until_parked();
        let after_hzoom = read_counters(cx);
        assert_eq!(after_hzoom.wave_comp, after_scroll.wave_comp + 1);
        assert_eq!(
            after_hzoom.backdrop_renders,
            after_scroll.backdrop_renders + 1
        );
        assert_eq!(after_hzoom.button_renders, after_scroll.button_renders + 1);
        assert_eq!(after_hzoom.slider_renders, after_scroll.slider_renders + 1);
        assert_eq!(after_hzoom.scroll_renders, after_scroll.scroll_renders + 1);

        panel.update(cx, |p, cx| p.set_vertical_zoom(80, cx));
        cx.run_until_parked();
        let after_vzoom = read_counters(cx);
        assert_eq!(after_vzoom.wave_comp, after_hzoom.wave_comp + 1);
        assert_eq!(after_vzoom.slider_renders, after_hzoom.slider_renders + 1);
        assert_eq!(after_vzoom.scroll_renders, after_hzoom.scroll_renders);

        panel.update(cx, |p, cx| p.set_spectrum_mode(true, cx));
        cx.run_until_parked();
        let in_spectrum = read_counters(cx);
        assert_eq!(in_spectrum.button_renders, after_vzoom.button_renders + 1);
        assert_eq!(in_spectrum.wave_comp, after_vzoom.wave_comp);

        panel.update(cx, |p, cx| p.set_spectrum_mode(false, cx));
        cx.run_until_parked();
        let back_wave = read_counters(cx);
        assert_eq!(back_wave.button_renders, in_spectrum.button_renders + 1);
        assert_eq!(back_wave.wave_comp, in_spectrum.wave_comp + 1);

        cx.simulate_resize(gpui::size(px(800.0), px(240.0)));
        for _ in 0..2 {
            panel.update(cx, |_, cx| cx.notify());
            cx.executor().advance_clock(Duration::from_millis(20));
            cx.run_until_parked();
        }
        let after_resize = read_counters(cx);
        assert!(after_resize.wave_comp > back_wave.wave_comp);
        assert!(after_resize.backdrop_renders > back_wave.backdrop_renders);
        assert!(after_resize.button_renders > back_wave.button_renders);

        let next_scale = cx.update(|window, _| {
            if window.scale_factor() == 1.0 {
                2.0
            } else {
                1.0
            }
        });
        cx.simulate_scale_factor_change(next_scale);
        panel.update(cx, |_, cx| cx.notify());
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        let after_dpi = read_counters(cx);
        assert!(after_dpi.backdrop_renders > after_resize.backdrop_renders);
        assert!(after_dpi.text_line_misses > after_resize.text_line_misses);

        panel.update(cx, |p, cx| p.set_audio(Some(Arc::clone(&audio2)), cx));
        cx.run_until_parked();
        let after_reload = read_counters(cx);
        assert_eq!(after_reload.wave_comp, after_dpi.wave_comp + 1);
        panel.read_with(cx, |p, _| {
            let expected = legacy_waveform(
                &audio2,
                p.view.position_sample(),
                p.view.width(),
                p.view.height(),
                p.view.samples(),
                p.view.scale(),
            );
            assert_eq!(p.waveform_cache.columns(), &expected);
        });

        let before_render_sync = read_counters(cx);
        let before_scroll_gen = panel.read_with(cx, |p, _| p.scroll_render_gen);
        panel.update(cx, |p, cx| {
            p.shown_video = Some(ShownVideo {
                paused_frame: None,
                playing_ms: Some(15_000),
            });
            p.audio_settings.sync_video = true;
            p.hover_x = Some(150.0);
            cx.notify();
        });
        cx.run_until_parked();
        let after_render_sync = read_counters(cx);
        assert_eq!(
            panel.read_with(cx, |p, _| p.scroll_render_gen),
            before_scroll_gen + 1
        );
        assert_eq!(
            after_render_sync.scroll_renders,
            before_render_sync.scroll_renders + 1
        );

        panel.update(cx, |p, cx| {
            p.shown_video = None;
            p.hover_x = Some(190.0);
            cx.notify();
        });
        cx.run_until_parked();
        let after_followup_scrub = read_counters(cx);
        assert_eq!(
            after_followup_scrub.scroll_renders,
            after_render_sync.scroll_renders
        );
        assert_eq!(
            after_followup_scrub.button_renders,
            after_render_sync.button_renders
        );

        panel.update(cx, |p, cx| {
            p.audio_settings.sync_video = false;
            p.set_shown_video(
                Some(ShownVideo {
                    paused_frame: None,
                    playing_ms: Some(100),
                }),
                cx,
            );
        });
        cx.run_until_parked();
        let before_unsynced_video = read_counters(cx);
        for ms in [200, 300, 400] {
            panel.update(cx, |p, cx| {
                p.set_shown_video(
                    Some(ShownVideo {
                        paused_frame: None,
                        playing_ms: Some(ms),
                    }),
                    cx,
                );
            });
            cx.run_until_parked();
        }
        let after_unsynced_video = read_counters(cx);
        assert_eq!(
            after_unsynced_video.wave_hits, before_unsynced_video.wave_hits,
            "playing_ms updates with sync_video disabled must not re-render AudioPanelView"
        );
    }

    #[test]
    fn straight_bgra_preserves_rgb_and_second_gridlines_match_timescale() {
        use canvas_cache::{rasterize_waveform_image, second_boundary_xs, straight_bgra};
        use hikari_audio_core::WaveformColumns;

        assert_eq!(straight_bgra(0x80C8_6432), [0x32, 0x64, 0xC8, 0x80]);
        assert_eq!(straight_bgra(0x00FF_8040), [0, 0, 0, 0]);
        assert_eq!(straight_bgra(0xFF10_2030), [0x30, 0x20, 0x10, 0xFF]);

        let cols = WaveformColumns {
            min: vec![0; 4],
            peak: vec![1; 4],
        };
        assert!(
            rasterize_waveform_image(&cols, i32::MAX, i32::MAX, 0xFF_FF_FF_FF, false).is_none()
        );

        for (rate, samples, w) in [
            (48_000i64, 100i32, 640i32),
            (48_000, 137, 500),
            (44_100, 512, 800),
            (48_000, 1000, 320),
        ] {
            let s64 = i64::from(samples);
            for start in [
                0i64,
                1,
                s64 - 1,
                s64,
                s64 + 1,
                rate - 1,
                rate,
                rate + 1,
                rate + s64 - 1,
                rate + s64,
                rate * 7 + 333,
            ] {
                let expected: Vec<i32> = (0..w)
                    .filter(|&x| (i64::from(x) * s64 + start) % rate < s64)
                    .collect();
                assert_eq!(
                    second_boundary_xs(start, w, samples, rate),
                    expected,
                    "mismatch for rate={rate} samples={samples} start={start}"
                );
            }
        }
    }

    #[gpui::test]
    fn debounced_wheel_zoom_survives_concurrent_settings_and_panel_removal_drops_gpu_caches(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::px;
        use hikari_audio_core::{DisplayAudio, ram_audio_store};
        use hikari_settings::Defaults;

        let settings = cx.update(|cx| {
            install_shell_globals(cx);
            let s = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(s.clone()));
            s
        });

        let rate = 48_000i32;
        let total = i64::from(rate) * 10;
        let audio = Arc::new(DisplayAudio::new(rate, total, Some(ram_audio_store(1))));
        let buf = vec![8_000i16; 4096];
        let mut written = 0i64;
        while written < total {
            let n = (total - written).min(buf.len() as i64) as usize;
            audio.append_frames(&buf[..n], n as i64, 1);
            written += n as i64;
        }
        audio.finish();

        let shared = AudioPanelShared {
            audio: Arc::new(Mutex::new(Some(audio))),
            ..AudioPanelShared::default()
        };
        let (panel, vcx) = cx.add_window_view(|_, cx| AudioPanelView::new(shared, cx));
        vcx.simulate_resize(gpui::size(px(640.0), px(200.0)));
        for _ in 0..3 {
            panel.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
        }
        assert!(
            panel.read_with(vcx, |p, _| p.waveform_image_cache.has_images()),
            "waveform image cache must be promoted after steady frames"
        );

        panel.update(vcx, |p, cx| {
            p.scroll_to_sample(96_000, cx);
            p.set_horizontal_zoom_live(35, 0.25, cx);
        });
        vcx.run_until_parked();
        let (zoom_samples, zoom_pos) =
            panel.read_with(vcx, |p, _| (p.view.samples(), p.view.position_sample()));

        settings.update(vcx, |s, cx| {
            let _ = s.set(
                ids::AUDIO_LOCK_SCROLL_ON_CURSOR,
                SettingValue::Bool(true),
                cx,
            );
        });
        vcx.run_until_parked();

        panel.read_with(vcx, |p, _| {
            assert_eq!(p.audio_settings.horizontal_zoom, 35);
            assert_eq!(
                p.view.samples(),
                zoom_samples,
                "concurrent SettingsChanged must not revert debounced horizontal zoom"
            );
            assert_eq!(
                p.view.position_sample(),
                zoom_pos,
                "concurrent SettingsChanged must not clobber wheel-zoom anchor position"
            );
        });

        panel.update(vcx, |p, cx| {
            p.store_setting(ids::AUDIO_SPECTRUM_ON, SettingValue::Bool(true), cx);
        });
        vcx.run_until_parked();

        let stored_hzoom = settings.read_with(vcx, |s, _| {
            s.hub().integer(ids::AUDIO_HORIZONTAL_ZOOM, WindowId(0))
        });
        assert_eq!(
            stored_hzoom, 35,
            "store_setting must flush pending debounced wheel-zoom writes"
        );
        panel.read_with(vcx, |p, _| {
            assert_eq!(p.view.samples(), zoom_samples);
            assert_eq!(p.view.position_sample(), zoom_pos);
        });

        panel.update(vcx, |p, cx| p.set_spectrum_mode(false, cx));
        for _ in 0..3 {
            panel.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
        }
        assert!(panel.read_with(vcx, |p, _| p.waveform_image_cache.has_images()));

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| BasePanel::on_removed(p, window, cx));
        });
        panel.read_with(vcx, |p, _| {
            assert!(
                !p.waveform_image_cache.has_images(),
                "Panel::on_removed must drop promoted waveform GPU images"
            );
            assert!(p.spectrum_tiles.is_empty());
        });
    }

    #[gpui::test]
    fn spectrum_vertical_zoom_and_theme_colours_rerender_tiles_and_preserve_cache_when_unchanged(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{Modifiers, ScrollDelta, point};
        use hikari_audio_core::ram_audio_store;
        use hikari_shell::set_active_theme;
        use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};

        fn rich_audio() -> Arc<DisplayAudio> {
            let rate = 48_000i32;
            let count = i64::from(rate) * 6;
            let audio = Arc::new(DisplayAudio::new(rate, count, Some(ram_audio_store(1))));
            let mut chunk = vec![0i16; 4096];
            let mut seed = 12_345u32;
            let mut written = 0i64;
            while written < count {
                let n = (count - written).min(chunk.len() as i64) as usize;
                for (i, sample) in chunk.iter_mut().take(n).enumerate() {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    let t = (written + i as i64) as f64 / f64::from(rate);
                    let tone = 180.0 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()
                        + 90.0 * (2.0 * std::f64::consts::PI * 3150.0 * t).sin()
                        + (f64::from((seed >> 16) & 0x7FFF) - 16_384.0) / 160.0;
                    *sample = tone.round() as i16;
                }
                audio.append_frames(&chunk[..n], n as i64, 1);
                written += n as i64;
            }
            audio.finish();
            audio
        }

        fn tile_luma_sum(img: &RenderImage) -> u64 {
            img.as_bytes(0)
                .expect("BGRA tile bytes")
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| u64::from(px[0]) + u64::from(px[1]) + u64::from(px[2]))
                .sum()
        }

        cx.update(install_shell_globals);
        let shared = AudioPanelShared {
            audio: Arc::new(Mutex::new(Some(rich_audio()))),
            ..AudioPanelShared::default()
        };
        let (panel, vcx) = cx.add_window_view(|_, cx| {
            let mut panel = AudioPanelView::new(shared, cx);
            panel.set_spectrum_mode(true, cx);
            panel.set_horizontal_zoom(50, 0.5, cx);
            panel
        });
        vcx.simulate_resize(gpui::size(px(640.0), px(200.0)));
        for _ in 0..2 {
            panel.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
        }

        let first_tile = |vcx: &mut gpui::VisualTestContext| {
            panel.read_with(vcx, |p, cx| {
                let tiles = &p.backdrop_view.read(cx).snapshot().spectrum_tiles;
                assert!(!tiles.is_empty(), "expected visible spectrum tiles");
                Arc::clone(&tiles[0].2)
            })
        };

        for (curve_index, curve) in [
            (0_i64, SpectrumCurve::Linear),
            (1_i64, SpectrumCurve::Speech),
            (2_i64, SpectrumCurve::Logarithmic),
        ] {
            panel.update(vcx, |p, cx| {
                p.set_spectrum_curve(curve_index, cx);
                p.set_vertical_zoom(15, cx);
            });
            vcx.run_until_parked();
            let low_tile = first_tile(vcx);
            let low_bytes = low_tile.as_bytes(0).expect("low bytes").to_vec();
            let low_luma = tile_luma_sum(&low_tile);
            let (computed_low, dropped_low, backdrop_low) = panel.read_with(vcx, |p, cx| {
                (
                    p.spectrum_tiles.computed_count(),
                    p.spectrum_tiles.dropped_count(),
                    p.backdrop_view.read(cx).render_count(),
                )
            });

            panel.update(vcx, |p, cx| {
                p.hover_x = Some(120.0);
                cx.notify();
            });
            vcx.run_until_parked();
            let cached_tile = first_tile(vcx);
            assert!(
                Arc::ptr_eq(&low_tile, &cached_tile),
                "re-render at unchanged scale must reuse cached tile for {curve:?}"
            );
            panel.read_with(vcx, |p, cx| {
                assert_eq!(
                    p.spectrum_tiles.computed_count(),
                    computed_low,
                    "unchanged vertical zoom must not recompute tiles for {curve:?}"
                );
                assert_eq!(
                    p.spectrum_tiles.dropped_count(),
                    dropped_low,
                    "unchanged vertical zoom must not drop tiles for {curve:?}"
                );
                assert_eq!(
                    p.backdrop_view.read(cx).render_count(),
                    backdrop_low,
                    "unchanged vertical zoom must not thrash backdrop view for {curve:?}"
                );
            });

            panel.update(vcx, |p, cx| p.set_vertical_zoom(50, cx));
            vcx.run_until_parked();
            let mid_tile = first_tile(vcx);
            let mid_bytes = mid_tile.as_bytes(0).expect("mid bytes").to_vec();
            let mid_luma = tile_luma_sum(&mid_tile);
            let (computed_mid, dropped_mid) = panel.read_with(vcx, |p, _| {
                (
                    p.spectrum_tiles.computed_count(),
                    p.spectrum_tiles.dropped_count(),
                )
            });
            assert!(computed_mid > computed_low);
            assert!(dropped_mid > dropped_low);
            assert_ne!(
                mid_bytes, low_bytes,
                "mid vs low vertical zoom must change pixels for {curve:?}"
            );
            assert!(
                mid_luma > low_luma,
                "expected mid zoom luma ({mid_luma}) > low zoom luma ({low_luma}) for {curve:?}"
            );

            panel.update(vcx, |p, cx| p.set_vertical_zoom(90, cx));
            vcx.run_until_parked();
            let high_tile = first_tile(vcx);
            let high_bytes = high_tile.as_bytes(0).expect("high bytes").to_vec();
            let high_luma = tile_luma_sum(&high_tile);
            let (computed_high, dropped_high) = panel.read_with(vcx, |p, _| {
                (
                    p.spectrum_tiles.computed_count(),
                    p.spectrum_tiles.dropped_count(),
                )
            });
            assert!(computed_high > computed_mid);
            assert!(dropped_high > dropped_mid);
            assert_ne!(
                high_bytes, mid_bytes,
                "high vs mid vertical zoom must change pixels for {curve:?}"
            );
            assert!(
                high_luma > mid_luma,
                "expected high zoom luma ({high_luma}) > mid zoom luma ({mid_luma}) for {curve:?}"
            );
        }

        let before_wheel = first_tile(vcx);
        let wheel_pos = panel.read_with(vcx, |p, _| {
            let bounds = p.canvas_bounds.expect("canvas bounds after layout");
            point(
                bounds.origin.x + bounds.size.width * 0.5,
                bounds.origin.y + bounds.size.height * 0.5,
            )
        });
        panel.update(vcx, |p, cx| {
            p.on_wheel(
                &ScrollEvent {
                    position: wheel_pos,
                    delta: ScrollDelta::Lines(point(0.0, -9.0)),
                    modifiers: Modifiers::control(),
                    ..Default::default()
                },
                cx,
            );
        });
        vcx.run_until_parked();
        let after_wheel = first_tile(vcx);
        assert_eq!(
            panel.read_with(vcx, |p, _| p.audio_settings.vertical_zoom),
            87
        );
        assert!(!Arc::ptr_eq(&before_wheel, &after_wheel));
        assert_ne!(
            before_wheel.as_bytes(0).expect("before wheel"),
            after_wheel.as_bytes(0).expect("after wheel")
        );

        panel.update(vcx, |p, cx| {
            assert!(p.run_level_menu_row("audio.reset_zoom", &serde_json::Value::Null, cx));
        });
        vcx.run_until_parked();
        let after_reset = first_tile(vcx);
        assert_eq!(
            panel.read_with(vcx, |p, _| p.audio_settings.vertical_zoom),
            50
        );
        assert!(!Arc::ptr_eq(&after_wheel, &after_reset));

        let before_theme_bytes = after_reset.as_bytes(0).expect("before theme").to_vec();
        let (computed_before_theme, dropped_before_theme) = panel.read_with(vcx, |p, _| {
            (
                p.spectrum_tiles.computed_count(),
                p.spectrum_tiles.dropped_count(),
            )
        });
        vcx.update(|_, cx| {
            let mut themed = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
            themed.content.audio.spectrum_background = Colour(0xFF10_2030);
            themed.content.audio.spectrum_echo = Colour(0xFF20_C080);
            themed.content.audio.spectrum_inner = Colour(0xFFFF_D040);
            set_active_theme("custom-spectrum", themed, cx);
        });
        panel.update(vcx, |_, cx| cx.notify());
        vcx.run_until_parked();
        let after_theme = first_tile(vcx);
        assert_ne!(
            after_theme.as_bytes(0).expect("after theme"),
            before_theme_bytes.as_slice(),
            "theme spectrum colour change must re-render tiles with the new palette"
        );
        let (computed_after_theme, dropped_after_theme) = panel.read_with(vcx, |p, _| {
            (
                p.spectrum_tiles.computed_count(),
                p.spectrum_tiles.dropped_count(),
            )
        });
        assert!(computed_after_theme > computed_before_theme);
        assert!(dropped_after_theme > dropped_before_theme);

        panel.update(vcx, |p, cx| {
            p.hover_x = Some(200.0);
            cx.notify();
        });
        vcx.run_until_parked();
        assert!(Arc::ptr_eq(&after_theme, &first_tile(vcx)));
        assert_eq!(
            panel.read_with(vcx, |p, _| p.spectrum_tiles.computed_count()),
            computed_after_theme
        );
    }
}
