use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, Bounds, ClickEvent, Context, CursorStyle, Div, Entity, EntityId, EventEmitter,
    FocusHandle, Focusable, Global, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Render, RenderImage, ScrollEvent, SharedString, Stateful,
    Subscription, WeakEntity, Window, canvas, div, prelude::*, px,
};
use hikari_audio_core::{
    AudioAdjacent, AudioCommitRequest, AudioDisplayOptions, AudioKaraoke, AudioKaraokeMarks,
    AudioLineSpan, AudioLiveSettings, AudioMarks, AudioTiming, AudioTimingOptions,
    AudioTimingSelection, AudioVideoFrame, AudioView, DisplayAudio, KaraokeCharClass, KaraokeLine,
    KaraokeMousePort, KaraokeTap, PlayMode, PlayRange, SPECTRUM_DOUBLE_LENGTH,
    STOP_AFTER_END_SAMPLES, SpectrumCurve, TimingKeysEverywhere, WaveformColumns, audio_cursor,
    audio_scale_from_slider, audio_scene, commit_audio_times, follow_cursor, karaoke_overlay,
    karaoke_syllables_played, legacy_add_lead, legacy_inactive_lines, legacy_karaoke_zoom,
    legacy_key_from_position, legacy_play_range, legacy_play_request, legacy_waveform,
    line_selection_with_duration, touches_audio_setting,
};
use hikari_dock::{BasePanel, Panel, PanelEvent, PanelState};
use hikari_document::{DocumentId, DocumentSession, Line, LineId, Selection, SessionDiff};
use hikari_i18n::FluentArgs;
use hikari_seams::{AudioMetadata, MediaTimeline, PlaybackClock};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::line_advance::note_line_advanced;
use hikari_shell::{
    CommandError, CommandRegistry, ContextMenuEvent, ContextMenuSpec, EmptyStateView, HotkeyWindow,
    I18nEntity, I18nHandle, KeymapChanged, KeymapEntity, KeymapHandle, LocaleChanged, MenuItem,
    SettingsChanged, SettingsEntity, SettingsHandle, SharedSessionHandle, ShownLines,
    WorkspaceHandle, active_theme, colour_to_rgba, context_menu_for, open_button_shortcut_gesture,
    show_context_menu, shown_keys, shown_lines,
};
use hikari_theme::ThemeRole;

use crate::buttons;
use crate::paint::{
    TextWidth, apply_theme_audio_colours, audio_text_width, paint_audio_shapes,
    paint_spectrum_tiles,
};
use crate::spectrum_tiles::{
    MAX_CACHED_TILES, SPECTRUM_TILE_WIDTH, SpectrumTileCache, SpectrumTileKey,
};

mod level_menus;
mod mouse;
mod onsets;
mod tap;
mod tap_calibration;
mod tap_menu;

pub use level_menus::output_devices_changed;

const TIMELINE_HEIGHT: i32 = 22;
const SCROLLBAR_THICKNESS: i32 = 12;
const SPECTRUM_READ_AHEAD: i64 = SPECTRUM_DOUBLE_LENGTH as i64;
const CHROME_HEIGHT: f32 = buttons::ROW_HEIGHT + 2.0 + SCROLL_TRACK_HEIGHT + 4.0;
const SCROLL_TRACK_HEIGHT: f32 = 6.0;
const SCROLL_HOTKEY_STEP: i64 = 50;

fn is_grid_owned_audio_key(ks: &Keystroke) -> bool {
    let m = ks.modifiers;
    if m.alt || m.control || m.platform {
        return false;
    }
    matches!(
        ks.key.to_ascii_lowercase().as_str(),
        "left" | "right" | "up" | "down" | "enter" | "return"
    )
}

fn is_panel_owned_navigation_key(ks: &Keystroke) -> bool {
    let m = ks.modifiers;
    if m.alt || m.control || m.platform {
        return false;
    }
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

pub fn resolve_audio_action_with_policy(
    keymap: &KeymapEntity,
    scope: HotkeyWindow,
    ks: &Keystroke,
    policy: TimingKeysEverywhere,
    timing_layout_active: bool,
    in_text_field: bool,
) -> Option<String> {
    let allowed = match scope {
        HotkeyWindow::Audio => true,
        HotkeyWindow::Grid => !is_grid_owned_audio_key(ks),
        HotkeyWindow::Video | HotkeyWindow::Editor | HotkeyWindow::NodeGraph => {
            let m = ks.modifiers;
            let types_text = in_text_field && !(m.control || m.alt || m.platform);
            policy.allows_other_panels(timing_layout_active)
                && !is_panel_owned_navigation_key(ks)
                && !types_text
        }
        HotkeyWindow::Global => false,
    };
    allowed
        .then(|| keymap.action_for_window(HotkeyWindow::Audio, ks, true, 0))
        .flatten()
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
    pub frame: i64,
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
    Zoom,
    Output,
}

const CMD_AUTO_COMMIT: &str = "audio.auto_commit";
const CMD_NEXT_LINE_ON_COMMIT: &str = "audio.next_line_on_commit";

const PLAY_AROUNDS: [(&str, &str, &str); 7] = [
    (
        "AUDIO_PLAY_500MS_BEFORE",
        "play-before-start",
        "audio-play-500-ms-before-the",
    ),
    (
        "AUDIO_PLAY_500MS_FIRST",
        "play-after-start",
        "audio-play-the-first-500-ms",
    ),
    (
        "AUDIO_PLAY_500MS_LAST",
        "play-before-end",
        "audio-play-the-last-500-ms",
    ),
    (
        "AUDIO_PLAY_500MS_AFTER",
        "play-after-end",
        "audio-play-500-ms-after-the",
    ),
    ("AUDIO_PLAY_TO_END", "play-to-end", "audio-play-to-the-end"),
    (
        "AUDIO_PLAY_BEFORE_MARK",
        "play-before-mark",
        "audio-play-before-the-mark",
    ),
    (
        "AUDIO_PLAY_AFTER_MARK",
        "play-after-mark",
        "audio-play-after-the-mark",
    ),
];
const PLAY_AROUND_MARKS_FROM: usize = 5;

/// The app's sound output. Every call returns at once; the device is opened off the UI thread.
pub trait AudioOutputControl: Send + Sync {
    /// Starts playing and returns the play's number, which [`Self::current_play`] reports while it
    /// is the one heard.
    fn play(&self, start_sample: i64, sample_count: i64, volume: f64, speed: f64) -> u64;
    fn play_clip(&self, clip: Arc<DisplayAudio>, volume: f64) -> u64;
    fn stop(&self);
    /// Moves the end of what is playing to `end_sample`.
    fn set_end(&self, end_sample: i64);
    fn set_volume(&self, volume: f64);
    fn set_speed(&self, speed: f64);
    fn current_play(&self) -> Option<u64>;
    /// Where the sound being heard is, in milliseconds of the playing audio.
    fn position_ms(&self) -> Option<i64>;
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

/// qt-final's folded button row: transport with the play-around split, the tail, and More.
fn folded_row_width(zoom_button_width: f32) -> f32 {
    let b = buttons::BUTTON_SIZE;
    let split = b + buttons::CHEVRON_WIDTH;
    let gap = buttons::GROUP_GAP;
    let spacing = buttons::ROW_SPACING;
    let transport = [b, b, b, b, b, gap, split, gap, b, b, split];
    let transport_width = transport.iter().sum::<f32>() + (transport.len() - 1) as f32 * spacing;
    let tail_width = gap + zoom_button_width + 2.0 * b + 3.0 * spacing;
    transport_width + tail_width + b + 3.0 * spacing
}

pub fn active_audio_panel(cx: &App) -> Option<Entity<AudioPanelView>> {
    cx.try_global::<ActiveAudioPanel>()
        .and_then(|slot| slot.0.as_ref())
        .and_then(WeakEntity::upgrade)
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
    shared: AudioPanelShared,
    i18n: Entity<I18nEntity>,
    focus_handle: FocusHandle,
    view: AudioView,
    timing: AudioTiming,
    timing_options: AudioTimingOptions,
    display_options: AudioDisplayOptions,
    audio_settings: AudioLiveSettings,
    applied_spectrum_curve: SpectrumCurve,
    playback_volume: f64,
    timing_layout_active: bool,
    previous_active_index: Option<i32>,
    karaoke: AudioKaraoke,
    karaoke_tap: KaraokeTap,
    tap: tap::TapUi,
    karaoke_mode: bool,
    spectrum_mode: bool,
    spectrum_tiles: SpectrumTileCache,
    spectrum_tiles_generation: u64,
    audio_generation: u64,
    onsets: onsets::VocalOnsets,
    selection_start_ms: i32,
    selection_end_ms: i32,
    modified: bool,
    last_play_range: Option<PlayRange>,
    output_play: Option<u64>,
    output_end_ms: Option<i64>,
    reported_min_body_width: Rc<Cell<f32>>,
    open_menu: Option<AudioMenu>,
    context_menu_host: Option<EntityId>,
    play_around_face_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    commit_face_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    karaoke_face_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    tap_face_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    zoom_face_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    output_face_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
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
    scroll_track_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    scroll_drag: Option<f32>,
    _i18n_sub: Subscription,
    _release_sub: Subscription,
    _settings_sub: Option<Subscription>,
    _session_sub: Option<Subscription>,
    _keymap_sub: Option<Subscription>,
    _shown_lines_sub: Option<Subscription>,
    _context_menu_sub: Option<Subscription>,
    live: LiveSession,
    hidden_lines: HashSet<LineId>,
    hidden_lines_stale: bool,
}

/// Snapshot of the workspace's active document read by the audio display between session events.
#[derive(Default)]
struct LiveSession {
    document: Option<DocumentId>,
    seen: Option<(EntityId, LineId, u64)>,
    spans: Vec<AudioLineSpan>,
    active_idx: i32,
    active_id: Option<LineId>,
    active_span: Option<(i32, i32)>,
    active_text: Vec<u8>,
}

fn karaoke_source(line: &Line) -> &[u8] {
    if line.translation.is_empty() {
        &line.text
    } else {
        &line.translation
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
        Self::with_i18n(shared, i18n, cx)
    }

    pub fn with_i18n(
        shared: AudioPanelShared,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| {
            cx.notify();
        });
        let default_settings = AudioLiveSettings::default();
        let initial_volume = default_settings.playback_volume();
        let mut karaoke_tap = KaraokeTap::new();
        karaoke_tap.set_mode(default_settings.tap_mode());
        let entity = cx.entity();
        let entity_id = entity.entity_id();
        if active_audio_panel(cx).is_none() {
            set_active_audio_panel(&entity, cx);
        }
        let _release_sub = cx.on_release(move |_this, cx| {
            clear_active_audio_panel(entity_id, cx);
        });
        let mut panel = Self {
            shared,
            i18n,
            focus_handle: cx.focus_handle(),
            view: AudioView::new(),
            timing: AudioTiming::new(),
            timing_options: AudioTimingOptions::default(),
            display_options: AudioDisplayOptions::default(),
            audio_settings: default_settings,
            applied_spectrum_curve: SpectrumCurve::Linear,
            playback_volume: initial_volume,
            timing_layout_active: false,
            previous_active_index: None,
            karaoke: AudioKaraoke::new(),
            karaoke_tap,
            tap: tap::TapUi::default(),
            karaoke_mode: false,
            spectrum_mode: false,
            spectrum_tiles: SpectrumTileCache::new(MAX_CACHED_TILES),
            spectrum_tiles_generation: 0,
            audio_generation: 1,
            onsets: onsets::VocalOnsets::default(),
            selection_start_ms: 0,
            selection_end_ms: 0,
            modified: false,
            last_play_range: None,
            output_play: None,
            output_end_ms: None,
            reported_min_body_width: Rc::default(),
            open_menu: None,
            context_menu_host: None,
            play_around_face_bounds: Rc::default(),
            commit_face_bounds: Rc::default(),
            karaoke_face_bounds: Rc::default(),
            tap_face_bounds: Rc::default(),
            zoom_face_bounds: Rc::default(),
            output_face_bounds: Rc::default(),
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
            scroll_track_bounds: Rc::default(),
            scroll_drag: None,
            _i18n_sub,
            _release_sub,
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
        };
        panel._session_sub = cx
            .try_global::<SharedSessionHandle>()
            .map(|h| h.0.clone())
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
                cx.subscribe(&keymap, |_, _, _: &KeymapChanged, cx| {
                    cx.notify();
                })
            });
        panel._shown_lines_sub = Some(cx.observe_global::<ShownLines>(|this, cx| {
            this.hidden_lines_stale = true;
            cx.notify();
        }));
        panel.register_commit_option_commands(cx);
        panel.sync_audio_from_shared();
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

    fn apply_live_settings(
        &mut self,
        next: AudioLiveSettings,
        initial: bool,
        cx: &mut Context<Self>,
    ) {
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
            if let Some(player) = cx.try_global::<AudioPanelPlayer>() {
                player.0.set_speed(self.audio_settings.playback_rate());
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
        if let Some(video) = cx
            .try_global::<AudioPanelVideoHandle>()
            .map(|h| h.0.clone())
        {
            cx.defer(move |cx| video.follow_ms(ms as i32, cx));
        }
    }

    pub fn set_timing_layout_active(&mut self, active: bool) {
        self.timing_layout_active = active;
    }

    pub fn shared(&self) -> &AudioPanelShared {
        &self.shared
    }

    /// Marks the frame the Video panel shows; while it plays, the cursor follows it.
    pub fn set_shown_video(&mut self, shown: Option<ShownVideo>, cx: &mut Context<Self>) {
        if self.shown_video != shown {
            self.shown_video = shown;
            cx.notify();
        }
    }

    /// All of the open audio is read now.
    pub fn audio_loaded(&mut self, cx: &mut Context<Self>) {
        self.find_onsets(cx);
        cx.notify();
    }

    pub fn set_audio(&mut self, audio: Option<Arc<DisplayAudio>>, cx: &mut Context<Self>) {
        if let Ok(mut slot) = self.shared.audio.lock() {
            *slot = audio.clone();
        }
        self.audio_generation = self.audio_generation.wrapping_add(1).max(1);
        self.find_onsets_in_new_audio(cx);
        match audio {
            Some(ref a) => {
                self.view.set_source(a.sample_rate(), a.sample_count());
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

    /// Selects the active line's times, as Qt does when audio opens or the line changes.
    pub fn select_active_line(&mut self, cx: &mut Context<Self>) -> bool {
        self.refresh_live_session(cx);
        if self.active_line_record().is_none() {
            return false;
        }
        self.load_active_line_timing();
        self.view
            .centre_on(self.selection_start_ms, SCROLLBAR_THICKNESS);
        cx.notify();
        true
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
        self.play_mode(PlayMode::Selection, cx);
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

    pub fn view_state(&self) -> &AudioView {
        &self.view
    }

    pub fn play_mode(&mut self, mode: PlayMode, cx: &mut Context<Self>) -> bool {
        let mark = self.timing.has_mark().then(|| self.timing.mark_ms());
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
        self.play_range(req.start_ms, req.end_ms, cx)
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
        self.play_through_output(range, cx);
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
        let Some(player) = cx.try_global::<AudioPanelPlayer>() else {
            return;
        };
        player.0.set_end(end_sample);
        let end_ms = end_sample * 1000 / i64::from(self.view.sample_rate());
        self.output_end_ms = Some(end_ms);
    }

    fn pause_video(&self, cx: &mut Context<Self>) -> bool {
        let Some(video) = cx
            .try_global::<AudioPanelVideoHandle>()
            .map(|h| h.0.clone())
        else {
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

    pub fn stop_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(play) = self.output_play.take()
            && let Some(player) = cx.try_global::<AudioPanelPlayer>()
            && player.0.current_play() == Some(play)
        {
            player.0.stop();
        }
        let now = Instant::now();
        if let Ok(mut clock) = self.shared.clock.lock() {
            clock.pause(now);
        }
        cx.notify();
    }

    fn min_body_reporter(
        &self,
        cx: &App,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let reported = Rc::clone(&self.reported_min_body_width);
        let sink = cx.try_global::<AudioMinBodySink>().cloned();
        move |tail, window, cx| {
            let (Some(sink), Some(zoom)) = (sink.clone(), tail.first()) else {
                return;
            };
            let width = folded_row_width(f32::from(zoom.size.width));
            if (width - reported.get()).abs() < 0.5 {
                return;
            }
            reported.set(width);
            let height =
                MIN_WAVEFORM_HEIGHT + SCROLLBAR_HEIGHT + SCROLLBAR_GAP + buttons::ROW_HEIGHT;
            let body = gpui::size(px(width), px(height));
            window.defer(cx, move |window, cx| (sink.0)(body, window, cx));
        }
    }

    fn play_through_output(&mut self, range: PlayRange, cx: &App) {
        let Some(player) = cx
            .try_global::<AudioPanelPlayer>()
            .map(|p| Arc::clone(&p.0))
        else {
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
        self.output_play =
            Some(player.play(range.start, range.count.max(0), self.playback_volume, speed));
    }

    pub(crate) fn follow_output(&mut self, cx: &App) {
        let Some(play) = self.output_play else {
            return;
        };
        let Some(player) = cx.try_global::<AudioPanelPlayer>() else {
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
        let heard_ms = player.0.position_ms().or(waiting_at);
        let past_end = heard_ms
            .zip(self.output_end_ms)
            .is_some_and(|(heard, end)| heard > end + STOP_AFTER_END_SAMPLES * 1000 / rate);
        if past_end {
            player.0.stop();
        }
        if past_end || player.0.current_play() != Some(play) {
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
            self.play_range(start, end, cx);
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
            session.set_selection(Selection {
                active: Some(id),
                anchor: Some(id),
                extent: Some(id),
                selected: BTreeSet::from([id]),
            });
            Some(())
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
        cx.try_global::<WorkspaceHandle>()
            .and_then(|workspace| workspace.0.read(cx).active_session(cx))
            .is_some_and(|session| session.selection().selected.len() > 1)
    }

    fn write_session<R>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut DocumentSession) -> R,
    ) -> Option<R> {
        if let Some(session) = self.shared.session.as_ref() {
            return session.lock().ok().map(|mut session| f(&mut session));
        }
        let entity = cx
            .try_global::<WorkspaceHandle>()?
            .0
            .read(cx)
            .active_session_entity()?;
        Some(entity.update(cx, |entity, cx| entity.update_session(cx, f)))
    }

    fn refresh_hidden_lines(&mut self, cx: &App) {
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
        cx.try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).active_session_entity())
            .map_or_else(Vec::new, |entity| ids(entity.read(cx).session()))
    }

    fn refresh_live_session(&mut self, cx: &App) {
        if self.shared.session.is_some() {
            return;
        }
        let mut live = LiveSession {
            active_idx: -1,
            ..LiveSession::default()
        };
        let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx));
        live.document = workspace.and_then(|workspace| workspace.active_document());
        let entity = workspace.and_then(|workspace| workspace.active_session_entity());
        if let Some(entity) = entity {
            let session = entity.read(cx).session();
            live.active_id = session.selection().active;
            live.seen = live
                .active_id
                .map(|line| (entity.entity_id(), line, session.revision()));
            for (idx, line) in session.document().lines().enumerate() {
                let start_ms = (line.start.value.microseconds() / 1000) as i32;
                let end_ms = (line.end.value.microseconds() / 1000) as i32;
                if live.active_id == Some(line.id) {
                    live.active_idx = idx as i32;
                    live.active_span = Some((start_ms, end_ms));
                    live.active_text = karaoke_source(line).to_vec();
                }
                live.spans.push(AudioLineSpan {
                    start_ms,
                    end_ms,
                    visible: !self.hidden_lines.contains(&line.id),
                });
            }
        }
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
            return Some((
                (line.start.value.microseconds() / 1000) as i32,
                (line.end.value.microseconds() / 1000) as i32,
                karaoke_source(line).to_vec(),
            ));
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

    fn session_line_spans(&self) -> (Vec<AudioLineSpan>, i32) {
        let Some(session_arc) = self.shared.session.as_ref() else {
            return (self.live.spans.clone(), self.live.active_idx);
        };
        let Ok(session) = session_arc.lock() else {
            return (Vec::new(), -1);
        };
        let active_id = session.selection().active;
        let mut active_idx = -1i32;
        let mut spans = Vec::new();
        for (idx, line) in session.document().lines().enumerate() {
            if active_id == Some(line.id) {
                active_idx = idx as i32;
            }
            spans.push(AudioLineSpan {
                start_ms: (line.start.value.microseconds() / 1000) as i32,
                end_ms: (line.end.value.microseconds() / 1000) as i32,
                visible: !self.hidden_lines.contains(&line.id),
            });
        }
        (spans, active_idx)
    }

    fn current_video_frame(&self) -> Option<AudioVideoFrame> {
        let tl = self.shared.timeline.lock().ok()?;
        let frame = self.shown_video?.frame;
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

    pub fn handle_keystroke(
        &mut self,
        scope: HotkeyWindow,
        ks: &Keystroke,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.shared.audio.lock().is_ok_and(|audio| audio.is_some()) {
            return false;
        }
        let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) else {
            return false;
        };
        let Some(action) = resolve_audio_action_with_policy(
            keymap.read(cx),
            scope,
            ks,
            self.audio_settings.timing_keys_everywhere,
            self.timing_layout_active,
            scope == HotkeyWindow::Editor,
        ) else {
            return false;
        };
        if !action.starts_with("AUDIO_") {
            if let Some(window) = window {
                window.defer(cx, move |window, cx| {
                    let _ = CommandRegistry::dispatch_global(
                        &action,
                        &serde_json::Value::Null,
                        Some(window),
                        cx,
                    );
                });
            }
            return true;
        }
        let handled = self.dispatch_audio_action(&action, cx);
        if handled
            && scope == HotkeyWindow::Grid
            && matches!(
                action.as_str(),
                "AUDIO_PLAY"
                    | "AUDIO_PLAY_ALT"
                    | "AUDIO_PLAY_LINE"
                    | "AUDIO_PLAY_LINE_ALT"
                    | "AUDIO_PLAY_BEFORE_MARK"
                    | "AUDIO_PLAY_AFTER_MARK"
                    | "AUDIO_PLAY_500MS_BEFORE"
                    | "AUDIO_PLAY_500MS_AFTER"
                    | "AUDIO_PLAY_500MS_FIRST"
                    | "AUDIO_PLAY_500MS_LAST"
                    | "AUDIO_PLAY_TO_END"
            )
            && let Some(win) = window
        {
            win.focus(&self.focus_handle, cx);
        }
        handled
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
        if self.tap_key_down(event, cx) {
            return;
        }
        if self.handle_keystroke(HotkeyWindow::Audio, &event.keystroke, Some(window), cx) {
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

        let columns = if !self.spectrum_mode {
            if let Some(ref a) = audio {
                legacy_waveform(
                    a,
                    self.view.position_sample(),
                    self.view.width(),
                    self.view.height(),
                    self.view.samples(),
                    self.view.scale(),
                )
            } else {
                WaveformColumns::default()
            }
        } else {
            WaveformColumns::default()
        };

        let keyframes_ms: Vec<i32> = self
            .shared
            .timeline
            .lock()
            .map(|tl| tl.keyframes_ms().iter().map(|&ms| ms as i32).collect())
            .unwrap_or_default();

        let karaoke_fn = if self.karaoke_mode && self.karaoke.count() > 0 {
            let played =
                karaoke_syllables_played(self.karaoke.times(), playing.then_some(cursor_ms as f64));
            let marks = AudioKaraokeMarks {
                times: self.karaoke.times().to_vec(),
                stripped: (0..self.karaoke.count())
                    .map(|i| self.karaoke.stripped(i))
                    .collect(),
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
        let inactive =
            legacy_inactive_lines(self.display_options.inactive_lines, &spans, active_idx);
        let video_frame = self.current_video_frame();
        let marks = AudioMarks {
            start_ms: self.selection_start_ms,
            end_ms: self.selection_end_ms,
            modified: self.modified,
            inactive,
            keyframes_ms,
            video_frame,
            focused: self.focus_handle.is_focused(window),
            mark_ms: self.timing.has_mark().then(|| self.timing.mark_ms()),
            mark_text_height: 14,
            karaoke_overlay: karaoke_fn,
        };

        self.timing.drawn(
            &self.view,
            &AudioTimingSelection {
                start_ms: self.selection_start_ms,
                end_ms: self.selection_end_ms,
                modified: self.modified,
            },
        );

        let text_width = audio_text_width(window);
        self.text_width = Some(Rc::clone(&text_width));
        let mut shapes = audio_scene(
            &self.view,
            &columns,
            &marks,
            &options,
            text_width.as_ref(),
            None,
        );

        if playing || video_ms.is_some() {
            let cx_pos = self.view.x_at_ms(cursor_ms);
            if cx_pos >= 0.0 && cx_pos <= self.view.width() as f32 {
                shapes.extend(audio_cursor(
                    &self.view,
                    cx_pos,
                    true,
                    &options,
                    self.karaoke_mode,
                ));
            }
        } else if let Some(hx) = self.pointer_line_x() {
            shapes.extend(audio_cursor(
                &self.view,
                hx,
                false,
                &options,
                self.karaoke_mode,
            ));
        }

        let band_height = self.view.height().max(0) as f32;
        let spectrum_active = self.spectrum_mode && !visible_tiles.is_empty();
        let entity = cx.entity().clone();

        let panel_bg = theme.roles.get(ThemeRole::Panel).to_gpui_rgba();
        let has_audio = audio.is_some();
        let loading = self.shared.loading.lock().map_or(None, |loading| *loading);
        let spectrum_end = self.spectrum_mode.then(|| {
            visible_tiles
                .last()
                .map_or(0.0, |(left, width, _)| left + width)
        });
        let still_loading = audio
            .as_deref()
            .and_then(|audio| self.render_still_loading(audio, loading, spectrum_end, cx));
        let no_audio_text = (!has_audio).then(|| match loading {
            Some(AudioLoading::Indexing(percent)) => {
                self.tr2("audio-indexing-video", &percent.to_string(), "", cx)
            }
            _ => self.tr("audio-no-audio-open", cx),
        });
        let mut body = div()
            .id("audio-display")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_hover_move))
            .on_hover(cx.listener(Self::on_canvas_hover))
            .when_some(self.mouse_cursor, |body, cursor| body.cursor(cursor))
            .child(self.drag_tracker(cx))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let resized = entity.update(cx, |panel, cx| {
                            let resized = panel.canvas_bounds.map(|b| b.size) != Some(bounds.size);
                            if resized {
                                cx.notify();
                            }
                            panel.canvas_bounds = Some(bounds);
                            resized
                        });
                        if resized {
                            let entity = entity.clone();
                            window
                                .on_next_frame(move |_, cx| entity.update(cx, |_, cx| cx.notify()));
                        }
                    },
                    move |bounds, (), window, cx| {
                        if spectrum_active {
                            if let Some(bg) = shapes.first() {
                                paint_audio_shapes(window, cx, bounds, std::slice::from_ref(bg));
                            }
                            paint_spectrum_tiles(window, bounds, 0.0, band_height, &visible_tiles);
                            if shapes.len() > 1 {
                                paint_audio_shapes(window, cx, bounds, &shapes[1..]);
                            }
                        } else {
                            paint_audio_shapes(window, cx, bounds, &shapes);
                        }
                    },
                )
                .size_full(),
            )
            .children(still_loading)
            .children(self.render_tap_lane(window, cx));
        if let Some(empty_title) = no_audio_text {
            body = body.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(panel_bg)
                    .child(EmptyStateView::new(empty_title).with_icon("audio-waveform")),
            );
        }

        let mut root = div()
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
            .children(self.render_tap_bar(window, cx))
            .child(body);
        if has_audio {
            let ink = buttons::Ink::from_app(cx);
            root = root
                .child(self.render_scroll_track(&ink, cx))
                .child(self.render_button_row(&ink, window, cx))
                .child(self.scroll_drag_tracker(cx));
        }
        root
    }
}

impl AudioPanelView {
    fn render_scroll_track(
        &mut self,
        ink: &buttons::Ink,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let bar = self.view.scrollbar();
        let (start, size) = if bar.range > 0 {
            let size = (bar.page as f32 / bar.range as f32).clamp(0.0, 1.0);
            let start = (bar.position as f32 / bar.range as f32).clamp(0.0, 1.0 - size);
            (start, size)
        } else {
            (0.0, 1.0)
        };
        let cell = Rc::clone(&self.scroll_track_bounds);
        let thumb = active_theme(cx).roles.control();
        div()
            .id("audio-scroll")
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(SCROLL_TRACK_HEIGHT))
            .mb(px(4.0))
            .rounded(px(3.0))
            .bg(ink.field)
            .border_1()
            .border_color(ink.line)
            .child(
                canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(start))
                    .w(gpui::relative(size))
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(thumb)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = this.scroll_track_bounds.get() else {
                        return;
                    };
                    let width = f32::from(bounds.size.width).max(1.0);
                    let at = (f32::from(ev.position.x - bounds.origin.x) / width).clamp(0.0, 1.0);
                    let grab = if at >= start && at <= start + size {
                        at - start
                    } else {
                        size / 2.0
                    };
                    this.scroll_drag = Some(grab);
                    this.scroll_to_track_x(ev.position.x, cx);
                }),
            )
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
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn tr2(&self, id: &str, arg1: &str, arg2: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        let mut out = String::new();
        if self.i18n.read(cx).format_into(id, &args, &mut out) {
            SharedString::from(out)
        } else {
            self.tr(id, cx)
        }
    }

    fn shows_panel_control(&self, id: &str) -> bool {
        self.audio_settings.panel_controls.iter().any(|c| c == id)
    }

    fn bound_audio_key(&self, symbol: &str, cx: &App) -> Option<String> {
        cx.try_global::<KeymapHandle>().and_then(|h| {
            h.0.read(cx)
                .accel_of(symbol, HotkeyWindow::Audio)
                .filter(|s| !s.is_empty())
                .map(shown_keys)
        })
    }

    fn audio_key_text(&self, symbol: &str, alt: Option<&str>, cx: &App) -> Option<SharedString> {
        let primary = self.bound_audio_key(symbol, cx);
        let secondary = alt.and_then(|alt_sym| self.bound_audio_key(alt_sym, cx));
        match (primary, secondary) {
            (Some(a), Some(b)) => Some(self.tr2("audio-or", &a, &b, cx)),
            (Some(a), None) => Some(SharedString::from(a)),
            (None, Some(b)) => Some(SharedString::from(b)),
            (None, None) => None,
        }
    }

    fn audio_tip(&self, text: &str, symbol: &str, alt: Option<&str>, cx: &App) -> SharedString {
        let mut tip = match self.audio_key_text(symbol, alt, cx) {
            Some(key) if !key.is_empty() => format!("{text} ({key})"),
            _ => text.to_owned(),
        };
        tip.push('\n');
        tip.push_str(&self.tr("audio-shift-click-to-set-a", cx));
        if alt.is_some() {
            tip.push('\n');
            tip.push_str(&self.tr("audio-ctrl-click-to-set-a", cx));
        }
        SharedString::from(tip)
    }

    fn play_around_choice(&self) -> (&'static str, &'static str, &'static str) {
        PLAY_AROUNDS
            .iter()
            .copied()
            .find(|(symbol, _, _)| *symbol == self.audio_settings.play_around)
            .unwrap_or(PLAY_AROUNDS[0])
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
        match menu {
            AudioMenu::PlayAround => Rc::clone(&self.play_around_face_bounds),
            AudioMenu::Commit => Rc::clone(&self.commit_face_bounds),
            AudioMenu::Karaoke => Rc::clone(&self.karaoke_face_bounds),
            AudioMenu::Tap => Rc::clone(&self.tap_face_bounds),
            AudioMenu::Zoom => Rc::clone(&self.zoom_face_bounds),
            AudioMenu::Output => Rc::clone(&self.output_face_bounds),
        }
    }

    fn build_menu_items(&self, menu: AudioMenu, cx: &mut Context<Self>) -> Vec<MenuItem> {
        match menu {
            AudioMenu::Zoom => self.zoom_menu_rows(cx),
            AudioMenu::Output => self.output_menu_rows(true, cx),
            AudioMenu::PlayAround => {
                let chosen = self.play_around_choice().0;
                let mut items = Vec::with_capacity(PLAY_AROUNDS.len() + 1);
                for (idx, (symbol, icon, ftl)) in PLAY_AROUNDS.into_iter().enumerate() {
                    if idx == PLAY_AROUND_MARKS_FROM {
                        items.push(MenuItem::Separator);
                    }
                    let mut row = MenuItem::literal(symbol, self.tr(ftl, cx))
                        .icon(icon)
                        .enabled(true)
                        .radio(symbol == chosen)
                        .gesture(HotkeyWindow::Audio, false);
                    if let Some(key) = self.audio_key_text(symbol, None, cx) {
                        row = row.shortcut(key);
                    }
                    items.push(MenuItem::from(row));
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
                    MenuItem::from(
                        MenuItem::literal(
                            CMD_AUTO_COMMIT,
                            self.tr("audio-apply-changes-automatically", cx),
                        )
                        .icon("auto-commit"),
                    ),
                    MenuItem::from(
                        MenuItem::literal(
                            CMD_NEXT_LINE_ON_COMMIT,
                            self.tr("audio-go-to-the-next-line", cx),
                        )
                        .icon("next-after-commit"),
                    ),
                ]
            }
            AudioMenu::Karaoke => {
                let mut split = MenuItem::literal(
                    "AUDIO_KARAOKE_SPLIT",
                    self.tr("audio-split-syllable-at-the-cursor", cx),
                )
                .icon("karaoke-split")
                .enabled(true)
                .gesture(HotkeyWindow::Audio, false);
                if let Some(key) = self.audio_key_text("AUDIO_KARAOKE_SPLIT", None, cx) {
                    split = split.shortcut(key);
                }
                let mut kf = MenuItem::literal(
                    "AUDIO_KARAOKE_KF",
                    self.tr2("audio-switch-long-syllables-between-and", "\\k", "\\kf", cx),
                )
                .icon("karaoke")
                .enabled(true)
                .gesture(HotkeyWindow::Audio, false);
                if let Some(key) = self.audio_key_text("AUDIO_KARAOKE_KF", None, cx) {
                    kf = kf.shortcut(key);
                }
                vec![MenuItem::from(split), MenuItem::from(kf)]
            }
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
        if menu == AudioMenu::Commit {
            self.register_commit_option_commands(cx);
        }
        if menu == AudioMenu::Tap {
            self.register_tap_commands(cx);
        }
        self.ensure_context_menu_sub(window, cx);
        let items = self.build_menu_items(menu, cx);
        let bounds = self.split_face_bounds(menu).get();
        let anchor = bounds.map_or(fallback_anchor, |b| b.bottom_left());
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
                            let _ = this.dispatch_audio_action(symbol, cx);
                        });
                        true
                    }
                    AudioMenu::Zoom | AudioMenu::Output => entity
                        .update(cx, |this, cx| this.run_level_menu_row(symbol, args, cx))
                        .unwrap_or(false),
                    AudioMenu::Tap => entity
                        .update(cx, |this, cx| {
                            this.run_tap_menu_row(symbol, args, window, cx)
                        })
                        .unwrap_or(false),
                }
            });
        if let Some(face_bounds) = bounds {
            spec = spec.below(face_bounds);
        }
        if show_context_menu(window, cx, spec) {
            self.open_menu = Some(menu);
            self.menu_window = Some(window.window_handle());
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn split_button(
        &self,
        face: Stateful<Div>,
        menu: AudioMenu,
        chevron_id: &'static str,
        tip: SharedString,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.menu_is_open(menu, window, cx);
        let chevron = buttons::chevron(chevron_id, tip, open, true, ink).on_click(cx.listener(
            move |this, ev: &ClickEvent, window, cx| {
                this.open_split_menu(menu, ev.position(), window, cx);
            },
        ));
        let face_bounds = self.split_face_bounds(menu);
        div()
            .flex()
            .flex_row()
            .items_center()
            .on_children_prepainted(move |children, _, _| {
                if let Some(&bounds) = children.first() {
                    face_bounds.set(Some(bounds));
                }
            })
            .child(face)
            .child(chevron)
    }

    #[allow(clippy::too_many_arguments)]
    fn action_button(
        &self,
        id: &'static str,
        role: &str,
        tip_ftl: &str,
        symbol: &'static str,
        alt_symbol: Option<&'static str>,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let plain = self.tr(tip_ftl, cx);
        let tip = self.audio_tip(&plain, symbol, alt_symbol, cx);
        let has_alt = alt_symbol.is_some();
        buttons::button(id, role, plain, tip, false, ink, window, cx).on_click(cx.listener(
            move |this, ev: &ClickEvent, window, cx| {
                if ev.modifiers().shift
                    && open_button_shortcut_gesture(symbol, HotkeyWindow::Audio, false, window, cx)
                {
                    return;
                }
                if ev.modifiers().control
                    && has_alt
                    && open_button_shortcut_gesture(symbol, HotkeyWindow::Audio, true, window, cx)
                {
                    return;
                }
                this.dispatch_audio_action(symbol, cx);
            },
        ))
    }

    fn set_bool_setting(&self, id: &'static str, value: bool, cx: &mut Context<Self>) {
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(id, SettingValue::Bool(value), cx);
            });
        }
    }

    fn render_button_row(
        &mut self,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let karaoke = self.karaoke_mode;
        let spectrum = self.spectrum_mode;
        let auto_scroll = self.display_options.auto_scroll;
        let sync_video = self.audio_settings.sync_video;
        let speech = self.audio_settings.spectrum_curve == SpectrumCurve::Speech;
        let play_around = self.play_around_choice();
        let shows_play_around = self.shows_panel_control("playAround");

        let mut transport = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(buttons::ROW_SPACING))
            .child(self.action_button(
                "audio-previous",
                "audio-previous-line",
                "audio-play-the-previous-line",
                "AUDIO_PREVIOUS",
                Some("AUDIO_PREVIOUS_ALT"),
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-play",
                "audio-play",
                "audio-play-the-current-syllable-line",
                "AUDIO_PLAY",
                Some("AUDIO_PLAY_ALT"),
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-play-line",
                "play-line",
                "audio-play-the-current-line",
                "AUDIO_PLAY_LINE",
                Some("AUDIO_PLAY_LINE_ALT"),
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-stop",
                "media-stop",
                "audio-stop-playback",
                "AUDIO_STOP",
                None,
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-next",
                "audio-next-line",
                "audio-play-the-next-line",
                "AUDIO_NEXT",
                Some("AUDIO_NEXT_ALT"),
                ink,
                window,
                cx,
            ))
            .child(buttons::gap());
        if shows_play_around {
            transport = transport
                .child(self.split_button(
                    self.action_button(
                        "audio-play-around",
                        play_around.1,
                        play_around.2,
                        play_around.0,
                        None,
                        ink,
                        window,
                        cx,
                    ),
                    AudioMenu::PlayAround,
                    "audio-play-around-arrow",
                    self.tr("audio-play-around", cx),
                    ink,
                    window,
                    cx,
                ))
                .child(buttons::gap());
        }
        let transport = transport
            .child(self.action_button(
                "audio-lead-in",
                "lead-in",
                "audio-add-lead-in-to-the",
                "AUDIO_LEAD_IN",
                None,
                ink,
                window,
                cx,
            ))
            .child(self.action_button(
                "audio-lead-out",
                "lead-out",
                "audio-add-lead-out-to-the",
                "AUDIO_LEAD_OUT",
                None,
                ink,
                window,
                cx,
            ))
            .child(
                self.split_button(
                    self.action_button(
                        "audio-commit",
                        "commit",
                        "audio-apply-changes",
                        "AUDIO_COMMIT",
                        Some("AUDIO_COMMIT_ALT"),
                        ink,
                        window,
                        cx,
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(1.0))
                            .bottom(px(1.0))
                            .flex()
                            .flex_row()
                            .gap(px(1.0))
                            .when(self.audio_settings.auto_commit, |marks| {
                                marks.child(buttons::commit_mark("A", ink))
                            })
                            .when(self.audio_settings.next_line_on_commit, |marks| {
                                marks.child(buttons::commit_mark("\u{2193}", ink))
                            }),
                    ),
                    AudioMenu::Commit,
                    "audio-commit-arrow",
                    self.tr("audio-options-for-applying-changes", cx),
                    ink,
                    window,
                    cx,
                ),
            );

        let line_seg = buttons::segment(
            "audio-line-mode",
            "audio-line-mode",
            self.tr("audio-line-timing", cx),
            !karaoke,
            false,
            ink,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.set_karaoke_mode(false, cx);
        }));
        let karaoke_seg = buttons::segment(
            "audio-karaoke",
            "karaoke",
            self.tr("audio-karaoke", cx),
            karaoke,
            true,
            ink,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
            this.set_karaoke_mode(true, cx);
        }));
        let wave_seg = buttons::segment(
            "audio-waveform-mode",
            "audio-waveform",
            self.tr("audio-waveform", cx),
            !spectrum,
            false,
            ink,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.set_bool_setting(ids::AUDIO_SPECTRUM_ON, false, cx);
            this.set_spectrum_mode(false, cx);
            window.focus(&this.focus_handle, cx);
        }));
        let spectrum_seg = buttons::segment(
            "audio-spectrum-mode",
            "spectrum",
            self.tr("audio-spectrum", cx),
            spectrum,
            true,
            ink,
            window,
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            this.set_bool_setting(ids::AUDIO_SPECTRUM_ON, true, cx);
            this.set_spectrum_mode(true, cx);
            window.focus(&this.focus_handle, cx);
        }));

        let mut switches = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(buttons::ROW_SPACING))
            .child(
                buttons::switch_frame(ink)
                    .child(line_seg)
                    .child(karaoke_seg),
            );
        if karaoke {
            let split_mode = self.audio_settings.karaoke_split_mode;
            let auto_split_tip = self.tr("audio-auto-split", cx);
            let face = buttons::button(
                "audio-karaoke-split",
                "karaoke-split",
                auto_split_tip.clone(),
                auto_split_tip,
                split_mode,
                ink,
                window,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                this.set_bool_setting(ids::AUDIO_KARAOKE_SPLIT_MODE, !split_mode, cx);
            }));
            switches = switches.child(self.split_button(
                face,
                AudioMenu::Karaoke,
                "audio-karaoke-split-arrow",
                self.tr("audio-syllable-commands", cx),
                ink,
                window,
                cx,
            ));
            switches = switches.child(self.render_tap_button(ink, window, cx));
        }
        let auto_scroll_tip = self.tr("audio-auto-scroll", cx);
        let sync_video_tip = self.tr("audio-sync-with-video", cx);
        let speech_tip = self.tr("audio-speech-spectrum", cx);
        switches = switches
            .child(
                buttons::switch_frame(ink)
                    .child(wave_seg)
                    .child(spectrum_seg),
            )
            .child(buttons::gap())
            .child(
                buttons::button(
                    "audio-auto-scroll",
                    "auto-scroll",
                    auto_scroll_tip.clone(),
                    auto_scroll_tip,
                    auto_scroll,
                    ink,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.set_bool_setting(ids::AUDIO_AUTO_SCROLL, !auto_scroll, cx);
                    window.focus(&this.focus_handle, cx);
                })),
            )
            .child(
                buttons::button(
                    "audio-sync-video",
                    "audio-video-sync",
                    sync_video_tip.clone(),
                    sync_video_tip,
                    sync_video,
                    ink,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.set_bool_setting(ids::AUDIO_SYNC_VIDEO, !sync_video, cx);
                })),
            )
            .child(
                buttons::button(
                    "audio-spectrum-nonlinear",
                    "spectrum-nonlinear",
                    speech_tip.clone(),
                    speech_tip,
                    speech,
                    ink,
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let next = if speech { 0 } else { 1 };
                    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                        settings.update(cx, |settings, cx| {
                            let _ = settings.set(
                                ids::AUDIO_SPECTRUM_CURVE,
                                SettingValue::Int(next),
                                cx,
                            );
                        });
                    }
                    this.audio_settings.spectrum_curve = if speech {
                        SpectrumCurve::Linear
                    } else {
                        SpectrumCurve::Speech
                    };
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            );

        let customise_tip = self.tr("audio-more-options", cx);
        let tail = div()
            .on_children_prepainted(self.min_body_reporter(cx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(buttons::ROW_SPACING))
            .child(self.render_zoom_button(ink, window, cx))
            .child(self.render_output_button(ink, window, cx))
            .child(buttons::button(
                "audio-customise",
                "settings",
                customise_tip.clone(),
                customise_tip,
                false,
                ink,
                window,
                cx,
            ));

        div()
            .id("audio-buttons")
            .flex_shrink_0()
            .w_full()
            .h(px(buttons::ROW_HEIGHT))
            .mb(px(2.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(buttons::ROW_SPACING))
            .overflow_hidden()
            .child(transport)
            .child(div().flex_1())
            .child(switches)
            .child(tail)
    }
}
