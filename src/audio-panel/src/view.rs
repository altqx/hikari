use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, Bounds, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, Global,
    KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Render, RenderImage, ScrollDelta, ScrollEvent, SharedString, Subscription, WeakEntity, Window,
    canvas, div, prelude::*, px,
};
use hikari_audio_core::{
    AudioCommitRequest, AudioDisplayOptions, AudioKaraoke, AudioKaraokeMarks, AudioKaraokeMouse,
    AudioLineSpan, AudioLiveSettings, AudioMarks, AudioMouse, AudioMouseButton, AudioMouseType,
    AudioShapeFont, AudioSnapContext, AudioTiming, AudioTimingOptions, AudioTimingSelection,
    AudioVideoFrame, AudioView, DisplayAudio, KaraokeCharClass, KaraokeLine, KaraokeMousePort,
    KaraokeTap, PlayMode, PlayRange, SpectrumCurve, TimingKeysEverywhere, WaveformColumns,
    audio_cursor, audio_scale_from_slider, audio_scene, commit_audio_times, detect_vocal_onsets,
    follow_cursor, karaoke_overlay, karaoke_syllables_played, legacy_add_lead,
    legacy_inactive_lines, legacy_play_range, legacy_play_request, legacy_waveform,
    line_selection_with_duration, touches_audio_setting,
};
use hikari_dock::{BasePanel, Panel, PanelEvent, PanelState};
use hikari_document::{DocumentSession, Selection};
use hikari_seams::{AudioMetadata, MediaTimeline, PlaybackClock};
use hikari_settings::WindowId;
use hikari_shell::{
    EmptyStateView, HotkeyWindow, I18nEntity, I18nHandle, Keymap, LocaleChanged, SettingsChanged,
    SettingsEntity, SettingsHandle, active_theme,
};
use hikari_theme::ThemeRole;

use crate::paint::{apply_theme_audio_colours, paint_audio_shapes, paint_spectrum_tiles};
use crate::spectrum_tiles::{
    MAX_CACHED_TILES, SPECTRUM_TILE_WIDTH, SpectrumTileCache, SpectrumTileKey,
};

const TIMELINE_HEIGHT: i32 = 22;
const SCROLLBAR_THICKNESS: i32 = 12;
const TOOLBAR_HEIGHT: f32 = 26.0;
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
    keymap: &Keymap,
    scope: HotkeyWindow,
    ks: &Keystroke,
    policy: TimingKeysEverywhere,
    timing_layout_active: bool,
    in_text_field: bool,
) -> Option<String> {
    match scope {
        HotkeyWindow::Audio => keymap
            .resolve_keystroke(HotkeyWindow::Audio, ks, false, true)
            .filter(|action| action.starts_with("AUDIO_"))
            .map(str::to_owned),
        HotkeyWindow::Grid => {
            if is_grid_owned_audio_key(ks) {
                return None;
            }
            keymap
                .resolve_keystroke(HotkeyWindow::Audio, ks, false, true)
                .filter(|action| action.starts_with("AUDIO_"))
                .map(str::to_owned)
        }
        HotkeyWindow::Video | HotkeyWindow::Editor | HotkeyWindow::NodeGraph => {
            if !policy.allows_other_panels(timing_layout_active) {
                return None;
            }
            if is_panel_owned_navigation_key(ks) {
                return None;
            }
            let m = ks.modifiers;
            if in_text_field && !(m.control || m.alt || m.platform) {
                return None;
            }
            keymap
                .resolve_keystroke(HotkeyWindow::Audio, ks, false, true)
                .filter(|action| action.starts_with("AUDIO_"))
                .map(str::to_owned)
        }
        HotkeyWindow::Global => None,
    }
}

pub fn resolve_audio_action(
    keymap: &Keymap,
    scope: HotkeyWindow,
    ks: &Keystroke,
) -> Option<String> {
    resolve_audio_action_with_policy(keymap, scope, ks, TimingKeysEverywhere::Never, false, false)
}

#[derive(Clone)]
pub struct AudioPanelShared {
    pub clock: Arc<Mutex<PlaybackClock>>,
    pub timeline: Arc<Mutex<MediaTimeline>>,
    pub session: Option<Arc<Mutex<DocumentSession>>>,
    pub audio: Arc<Mutex<Option<Arc<DisplayAudio>>>>,
    pub keymap: Arc<Mutex<Keymap>>,
}

impl Default for AudioPanelShared {
    fn default() -> Self {
        Self {
            clock: Arc::new(Mutex::new(PlaybackClock::default())),
            timeline: Arc::new(Mutex::new(MediaTimeline::default())),
            session: None,
            audio: Arc::new(Mutex::new(None)),
            keymap: Arc::new(Mutex::new(Keymap::with_defaults())),
        }
    }
}

#[derive(Default)]
struct ActiveAudioPanel(Option<WeakEntity<AudioPanelView>>);

impl Global for ActiveAudioPanel {}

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
    karaoke_mode: bool,
    spectrum_mode: bool,
    spectrum_tiles: SpectrumTileCache,
    spectrum_tiles_generation: u64,
    audio_generation: u64,
    cached_onsets: Vec<i32>,
    onsets_generation: u64,
    selection_start_ms: i32,
    selection_end_ms: i32,
    modified: bool,
    last_play_range: Option<PlayRange>,
    hover_x: Option<f32>,
    canvas_bounds: Option<Bounds<Pixels>>,
    _i18n_sub: Subscription,
    _release_sub: Subscription,
    _settings_sub: Option<Subscription>,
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
            karaoke_mode: false,
            spectrum_mode: false,
            spectrum_tiles: SpectrumTileCache::new(MAX_CACHED_TILES),
            spectrum_tiles_generation: 0,
            audio_generation: 1,
            cached_onsets: Vec::new(),
            onsets_generation: 0,
            selection_start_ms: 0,
            selection_end_ms: 0,
            modified: false,
            last_play_range: None,
            hover_x: None,
            canvas_bounds: None,
            _i18n_sub,
            _release_sub,
            _settings_sub: None,
        };
        if let Some(settings_handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            panel.bind_settings(settings_handle, WindowId(0), cx);
        }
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
        if initial || prev.karaoke != self.audio_settings.karaoke {
            self.karaoke_mode = self.audio_settings.karaoke;
            if self.karaoke_mode {
                self.reload_karaoke_from_active_line();
            }
        } else if karaoke_rules_changed && self.karaoke_mode {
            self.reload_karaoke_from_active_line();
        }
        if (initial || prev.speed_percent != self.audio_settings.speed_percent)
            && let Ok(mut clock) = self.shared.clock.lock()
        {
            clock.set_rate(self.audio_settings.playback_rate(), Instant::now());
        }
        if initial
            || prev.volume != self.audio_settings.volume
            || prev.link != self.audio_settings.link
            || (self.audio_settings.link && prev.vertical_zoom != self.audio_settings.vertical_zoom)
        {
            self.playback_volume = self.audio_settings.playback_volume();
        }
        if initial || prev.tap_hold != self.audio_settings.tap_hold {
            self.karaoke_tap.set_mode(self.audio_settings.tap_mode());
        }
        if !self.audio_settings.onset_snap {
            self.cached_onsets.clear();
            self.onsets_generation = 0;
        }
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

    pub fn vocal_onsets(&mut self) -> &[i32] {
        self.ensure_vocal_onsets();
        &self.cached_onsets
    }

    fn ensure_vocal_onsets(&mut self) {
        if !self.audio_settings.onset_snap {
            self.cached_onsets.clear();
            self.onsets_generation = 0;
            return;
        }
        if self.onsets_generation == self.audio_generation {
            return;
        }
        let audio = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        self.cached_onsets = audio
            .and_then(|a| detect_vocal_onsets(a.as_ref(), None))
            .unwrap_or_default();
        self.onsets_generation = self.audio_generation;
    }

    fn sync_video_to_ms(&self, ms: i64) {
        if !self.audio_settings.sync_video {
            return;
        }
        if let Ok(mut tl) = self.shared.timeline.lock()
            && let Some(frame) = tl.frame_at_ms(ms.max(0))
        {
            tl.set_current_frame(Some(frame));
        }
    }

    pub fn set_timing_layout_active(&mut self, active: bool) {
        self.timing_layout_active = active;
    }

    pub fn shared(&self) -> &AudioPanelShared {
        &self.shared
    }

    pub fn set_audio(&mut self, audio: Option<Arc<DisplayAudio>>, cx: &mut Context<Self>) {
        if let Ok(mut slot) = self.shared.audio.lock() {
            *slot = audio.clone();
        }
        self.audio_generation = self.audio_generation.wrapping_add(1).max(1);
        self.cached_onsets.clear();
        self.onsets_generation = 0;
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
        if self.karaoke_mode != enabled {
            self.karaoke_mode = enabled;
            if enabled {
                self.reload_karaoke_from_active_line();
            }
            cx.notify();
        }
    }

    pub fn is_karaoke_mode(&self) -> bool {
        self.karaoke_mode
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
        let Some(req) = legacy_play_request(
            mode,
            self.selection_start_ms,
            self.selection_end_ms,
            mark,
            self.audio_settings.mark_play_time_ms,
        ) else {
            return false;
        };
        let audio = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let Some(audio) = audio else {
            return false;
        };
        let range = legacy_play_range(
            audio.sample_rate(),
            audio.sample_count(),
            req.start_ms,
            req.end_ms,
        );
        self.last_play_range = Some(range);
        let now = Instant::now();
        if let Ok(mut clock) = self.shared.clock.lock() {
            let start = i64::from(req.start_ms.max(0));
            let end = i64::from(req.end_ms);
            if end > start {
                clock.set_loop_range_ms(Some((start, end)));
            } else {
                clock.set_loop_range_ms(None);
            }
            clock.play_ms(start, now);
        }
        self.sync_video_to_ms(i64::from(req.start_ms.max(0)));
        cx.notify();
        true
    }

    pub fn play_selection(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Ok(mut clock) = self.shared.clock.lock() {
            let start = i64::from(self.selection_start_ms);
            let end = i64::from(self.selection_end_ms);
            if end > start {
                clock.set_loop_range_ms(Some((start, end)));
            } else {
                clock.set_loop_range_ms(None);
            }
            clock.play_ms(start, now);
        }
        self.sync_video_to_ms(i64::from(self.selection_start_ms));
        cx.notify();
    }

    pub fn stop_playback(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Ok(mut clock) = self.shared.clock.lock() {
            clock.pause(now);
        }
        cx.notify();
    }

    pub fn commit_current_timing(&mut self, cx: &mut Context<Self>) -> bool {
        self.commit_timing(false, cx)
    }

    pub fn commit_timing(&mut self, next_line: bool, cx: &mut Context<Self>) -> bool {
        let Some(session_arc) = self.shared.session.as_ref().cloned() else {
            return false;
        };
        let outcome = {
            let Ok(mut session) = session_arc.lock() else {
                return false;
            };
            let karaoke_text = if self.karaoke_mode && self.karaoke.count() > 0 {
                let text_u16 = self.karaoke.text(self.selection_start_ms);
                Some(String::from_utf16_lossy(&text_u16).into_bytes())
            } else {
                None
            };
            let req = AudioCommitRequest {
                start_ms: self.selection_start_ms,
                end_ms: self.selection_end_ms,
                save: true,
                next_line,
                karaoke_text,
                append_duration_ms: self.audio_settings.default_duration_ms,
                ..AudioCommitRequest::default()
            };
            match commit_audio_times(&mut session, &req, None) {
                Ok(out) => {
                    if let Some(next_id) = out.next {
                        session.set_selection(Selection {
                            active: Some(next_id),
                            anchor: Some(next_id),
                            extent: Some(next_id),
                            selected: BTreeSet::from([next_id]),
                        });
                    }
                    Some(out)
                }
                Err(_) => None,
            }
        };
        let Some(outcome) = outcome else {
            return false;
        };
        self.modified = false;
        if outcome.next.is_some() {
            self.load_active_line_timing();
            self.on_active_line_changed(cx);
        }
        cx.notify();
        true
    }

    pub fn step_active_line(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(session_arc) = self.shared.session.as_ref().cloned() else {
            return false;
        };
        let moved = {
            let Ok(mut session) = session_arc.lock() else {
                return false;
            };
            let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
            let Some(active) = session.selection().active else {
                return false;
            };
            let Some(pos) = ids.iter().position(|&id| id == active) else {
                return false;
            };
            self.previous_active_index = Some(pos as i32);
            let target = pos as isize + delta;
            if target < 0 || target as usize >= ids.len() {
                false
            } else {
                let id = ids[target as usize];
                session.set_selection(Selection {
                    active: Some(id),
                    anchor: Some(id),
                    extent: Some(id),
                    selected: BTreeSet::from([id]),
                });
                true
            }
        };
        if moved {
            self.load_active_line_timing();
            self.on_active_line_changed(cx);
            cx.notify();
        }
        moved
    }

    fn on_active_line_changed(&mut self, cx: &mut Context<Self>) {
        if self.display_options.auto_scroll {
            self.view
                .centre_on(self.selection_start_ms, SCROLLBAR_THICKNESS);
        }
        self.sync_video_to_ms(i64::from(self.selection_start_ms));
        if !self.timing_options.dont_play_when_line_changes {
            let _ = self.play_mode(PlayMode::Line, cx);
        }
    }

    fn session_line_spans(&self) -> (Vec<AudioLineSpan>, i32) {
        let Some(session_arc) = self.shared.session.as_ref() else {
            return (Vec::new(), -1);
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
                visible: true,
            });
        }
        (spans, active_idx)
    }

    fn current_video_frame(&self) -> Option<AudioVideoFrame> {
        let tl = self.shared.timeline.lock().ok()?;
        let frame = tl.current_frame()?;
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
        let Some(session_arc) = self.shared.session.as_ref() else {
            return;
        };
        let Ok(session) = session_arc.lock() else {
            return;
        };
        let Some(active_id) = session.selection().active else {
            return;
        };
        let Some(line) = session.document().line(active_id) else {
            return;
        };
        let text: Vec<u16> = String::from_utf8_lossy(&line.text).encode_utf16().collect();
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
        let action = self.shared.keymap.lock().ok().and_then(|keymap| {
            resolve_audio_action_with_policy(
                &keymap,
                scope,
                ks,
                self.audio_settings.timing_keys_everywhere,
                self.timing_layout_active,
                scope == HotkeyWindow::Editor,
            )
        });
        let Some(action) = action else {
            return false;
        };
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
                self.stop_playback(cx);
                true
            }
            "AUDIO_COMMIT" | "AUDIO_COMMIT_ALT" => {
                self.commit_timing(self.audio_settings.next_line_on_commit, cx)
            }
            "AUDIO_COMMIT_DEFAULT" => self.commit_timing(true, cx),
            "AUDIO_KARAOKE_KF" => {
                if !self.karaoke_mode || self.karaoke.count() <= 0 {
                    return false;
                }
                let changed = self.karaoke.switch_long_to_kf(
                    self.audio_settings.karaoke_kf_threshold_ms(),
                    self.selection_start_ms,
                );
                if changed {
                    self.modified = true;
                    if self.timing_options.auto_commit {
                        self.commit_current_timing(cx);
                    }
                    cx.notify();
                }
                changed
            }
            "AUDIO_PREVIOUS" | "AUDIO_PREVIOUS_ALT" => self.step_active_line(-1, cx),
            "AUDIO_NEXT" | "AUDIO_NEXT_ALT" => self.step_active_line(1, cx),
            "AUDIO_GOTO" => {
                self.view
                    .centre_on(self.selection_start_ms, SCROLLBAR_THICKNESS);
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
            "AUDIO_LEAD_IN" => {
                let (s, e) = legacy_add_lead(
                    self.selection_start_ms,
                    self.selection_end_ms,
                    true,
                    false,
                    self.timing_options.lead_in,
                    self.timing_options.lead_out,
                );
                self.selection_start_ms = s;
                self.selection_end_ms = e;
                self.modified = true;
                if self.timing_options.auto_commit {
                    self.commit_current_timing(cx);
                }
                cx.notify();
                true
            }
            "AUDIO_LEAD_OUT" => {
                let (s, e) = legacy_add_lead(
                    self.selection_start_ms,
                    self.selection_end_ms,
                    false,
                    true,
                    self.timing_options.lead_in,
                    self.timing_options.lead_out,
                );
                self.selection_start_ms = s;
                self.selection_end_ms = e;
                self.modified = true;
                if self.timing_options.auto_commit {
                    self.commit_current_timing(cx);
                }
                cx.notify();
                true
            }
            "AUDIO_SPEED_DOWN" => {
                if let Ok(mut clock) = self.shared.clock.lock() {
                    let rate = (clock.rate() - 0.1).clamp(0.25, 1.0);
                    clock.set_rate(rate, Instant::now());
                }
                cx.notify();
                true
            }
            "AUDIO_SPEED_UP" => {
                if let Ok(mut clock) = self.shared.clock.lock() {
                    let rate = (clock.rate() + 0.1).clamp(0.25, 1.0);
                    clock.set_rate(rate, Instant::now());
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle_canvas_mouse(
        &mut self,
        kind: AudioMouseType,
        button: AudioMouseButton,
        local_x: f32,
        local_y: f32,
        shift: bool,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) {
        if self.karaoke_mode && self.audio_settings.onset_snap {
            self.ensure_vocal_onsets();
        }
        let mut selection = AudioTimingSelection {
            start_ms: self.selection_start_ms,
            end_ms: self.selection_end_ms,
            modified: self.modified,
        };
        let keyframes: Vec<i32> = self
            .shared
            .timeline
            .lock()
            .map(|tl| tl.keyframes_ms().iter().map(|&ms| ms as i32).collect())
            .unwrap_or_default();
        let (spans, active_idx) = self.session_line_spans();
        let video_frame = self.current_video_frame();
        let snap = AudioSnapContext {
            view: Some(&self.view),
            snap_to_keyframes: self.timing_options.snap_to_keyframes,
            snap_to_other_lines: self.timing_options.snap_to_other_lines,
            draw_keyframes: self.display_options.draw_keyframes,
            inactive_lines: self.display_options.inactive_lines,
            keyframes_ms: &keyframes,
            keyframe_snap_ms: &keyframes,
            lines: &spans,
            active: active_idx,
            video_frame,
        };
        let event = AudioMouse {
            kind,
            button,
            x: local_x.round() as i32,
            y: local_y.round() as i32,
            left_held: button == AudioMouseButton::Left
                && matches!(kind, AudioMouseType::Press | AudioMouseType::Move),
            right_held: button == AudioMouseButton::Right
                && matches!(kind, AudioMouseType::Press | AudioMouseType::Move),
            middle_held: button == AudioMouseButton::Middle
                && matches!(kind, AudioMouseType::Press | AudioMouseType::Move),
            shift,
            ctrl,
            alt: false,
        };
        let kara_mouse = if self.karaoke_mode {
            AudioKaraokeMouse {
                karaoke: Some(&mut self.karaoke),
                move_on_click: self.audio_settings.karaoke_move_on_click,
                measure: None,
                field_time: None,
                onsets_ms: if self.audio_settings.onset_snap {
                    &self.cached_onsets
                } else {
                    &[]
                },
            }
        } else {
            AudioKaraokeMouse::default()
        };
        let mut view = self.view.clone();
        let result = self.timing.mouse(
            &event,
            &mut view,
            &mut selection,
            &snap,
            &self.timing_options,
            SCROLLBAR_THICKNESS,
            kara_mouse,
        );
        self.view = view;
        self.selection_start_ms = selection.start_ms;
        self.selection_end_ms = selection.end_ms;
        self.modified = selection.modified;
        let commit_requested = result.commit.is_some();
        if commit_requested && self.timing_options.auto_commit {
            self.commit_current_timing(cx);
        }
        if result.redraw || commit_requested {
            cx.notify();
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
        let Some(session_arc) = self.shared.session.as_ref() else {
            return;
        };
        let Ok(session) = session_arc.lock() else {
            return;
        };
        let Some(active_id) = session.selection().active else {
            return;
        };
        let Some(line) = session.document().line(active_id) else {
            return;
        };
        let start_ms = (line.start.value.microseconds() / 1000) as i32;
        let end_ms = (line.end.value.microseconds() / 1000) as i32;
        if self.selection_end_ms == 0 && end_ms > start_ms {
            self.selection_start_ms = start_ms;
            self.selection_end_ms = end_ms;
        }
        let text: Vec<u16> = String::from_utf8_lossy(&line.text).encode_utf16().collect();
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

    fn on_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let delta = match event.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
            ScrollDelta::Lines(l) => (l.x * 24.0, l.y * 24.0),
        };
        let zoom_scroll = event.modifiers.control ^ self.audio_settings.wheel_default_to_zoom;
        if zoom_scroll {
            let step = if delta.1 > 0.0 { 5 } else { -5 };
            let next = (self.view.samples_percent() + step).clamp(1, 100);
            self.view
                .set_samples_percent(next, true, 0.5, SCROLLBAR_THICKNESS);
        } else {
            let dx = if delta.0.abs() > 0.01 {
                delta.0
            } else {
                delta.1
            };
            let shift_cols = (-dx / 4.0).round() as i64;
            let next_pos = (self.view.position() + shift_cols).max(0);
            self.view
                .update_position(next_pos, false, SCROLLBAR_THICKNESS);
        }
        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some(bounds) = self.canvas_bounds else {
            return;
        };
        let lx = f32::from(event.position.x - bounds.origin.x);
        let ly = f32::from(event.position.y - bounds.origin.y);
        if lx < 0.0 || ly < 0.0 {
            return;
        }
        let button = match event.button {
            MouseButton::Left => AudioMouseButton::Left,
            MouseButton::Right => AudioMouseButton::Right,
            MouseButton::Middle => AudioMouseButton::Middle,
            _ => AudioMouseButton::None,
        };
        self.handle_canvas_mouse(
            AudioMouseType::Press,
            button,
            lx,
            ly,
            event.modifiers.shift,
            event.modifiers.control,
            cx,
        );
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.canvas_bounds else {
            return;
        };
        let lx = f32::from(event.position.x - bounds.origin.x);
        let ly = f32::from(event.position.y - bounds.origin.y);
        self.hover_x = if lx >= 0.0 && ly >= 0.0 && lx <= f32::from(bounds.size.width) {
            Some(lx)
        } else {
            None
        };
        if self.hover_x.is_some()
            && self.audio_settings.auto_focus
            && !self.focus_handle.is_focused(window)
        {
            window.focus(&self.focus_handle, cx);
        }
        let button = match event.pressed_button {
            Some(MouseButton::Left) => AudioMouseButton::Left,
            Some(MouseButton::Right) => AudioMouseButton::Right,
            Some(MouseButton::Middle) => AudioMouseButton::Middle,
            _ => AudioMouseButton::None,
        };
        if button != AudioMouseButton::None || self.timing.holding() {
            self.handle_canvas_mouse(
                AudioMouseType::Move,
                button,
                lx,
                ly,
                event.modifiers.shift,
                event.modifiers.control,
                cx,
            );
        } else {
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds else {
            return;
        };
        let lx = f32::from(event.position.x - bounds.origin.x);
        let ly = f32::from(event.position.y - bounds.origin.y);
        let button = match event.button {
            MouseButton::Left => AudioMouseButton::Left,
            MouseButton::Right => AudioMouseButton::Right,
            MouseButton::Middle => AudioMouseButton::Middle,
            _ => AudioMouseButton::None,
        };
        self.handle_canvas_mouse(
            AudioMouseType::Release,
            button,
            lx,
            ly,
            event.modifiers.shift,
            event.modifiers.control,
            cx,
        );
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_keystroke(HotkeyWindow::Audio, &event.keystroke, Some(window), cx) {
            cx.stop_propagation();
        }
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

        let viewport = window.viewport_size();
        let canvas_w = f32::from(viewport.width).max(1.0);
        let canvas_h = (f32::from(viewport.height) - TOOLBAR_HEIGHT).max(32.0);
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
            self.sync_video_to_ms(cursor_ms);
            window.request_animation_frame();
        }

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

        let measure_text = |_font: AudioShapeFont, text: &str| (text.chars().count() as i32) * 7;
        let mut shapes = audio_scene(&self.view, &columns, &marks, &options, &measure_text, None);

        if playing || cursor_ms > 0 {
            let cx_pos = self.view.x_at_ms(cursor_ms);
            if cx_pos >= 0.0 && cx_pos <= self.view.width() as f32 {
                shapes.extend(audio_cursor(
                    &self.view,
                    cx_pos,
                    playing,
                    &options,
                    self.karaoke_mode,
                ));
            }
        } else if let Some(hx) = self.hover_x {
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

        let toolbar_bg = theme.roles.get(ThemeRole::Panel).to_gpui_rgba();
        let toolbar_fg = theme.roles.get(ThemeRole::Text).to_gpui_rgba();
        let toolbar_border = theme.roles.get(ThemeRole::Line).to_gpui_rgba();
        let summary = {
            let i18n = self.i18n.read(cx);
            let display_label = i18n.get(if self.spectrum_mode {
                "audio-spectrum"
            } else {
                "audio-waveform"
            });
            let mode_label = i18n.get(if self.karaoke_mode {
                "audio-karaoke"
            } else {
                "audio-line-timing"
            });
            format!(
                "{display_label} | {}ms..{}ms | {}% | {mode_label}",
                self.selection_start_ms,
                self.selection_end_ms,
                self.view.samples_percent(),
            )
        };

        let has_audio = audio.is_some();
        let no_audio_text = if has_audio {
            None
        } else {
            Some(self.i18n.read(cx).get("audio-no-audio-open").into_owned())
        };
        let mut body = div().relative().flex_1().size_full().child(
            canvas(
                move |bounds, _window, cx| {
                    entity.update(cx, |panel, _| {
                        panel.canvas_bounds = Some(bounds);
                    });
                },
                move |bounds, (), window, _cx| {
                    if spectrum_active {
                        if let Some(bg) = shapes.first() {
                            paint_audio_shapes(window, bounds, std::slice::from_ref(bg));
                        }
                        paint_spectrum_tiles(window, bounds, 0.0, band_height, &visible_tiles);
                        if shapes.len() > 1 {
                            paint_audio_shapes(window, bounds, &shapes[1..]);
                        }
                    } else {
                        paint_audio_shapes(window, bounds, &shapes);
                    }
                },
            )
            .size_full(),
        );
        if let Some(empty_title) = no_audio_text {
            body = body.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(EmptyStateView::new(empty_title).with_icon("audio-waveform")),
            );
        }

        div()
            .id("hikari-audio-panel")
            .key_context(hikari_shell::AUDIO_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.content.audio.background.to_gpui_rgba())
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .h(px(TOOLBAR_HEIGHT))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .bg(toolbar_bg)
                    .border_b_1()
                    .border_color(toolbar_border)
                    .text_color(toolbar_fg)
                    .text_xs()
                    .child(summary),
            )
            .child(body)
    }
}
