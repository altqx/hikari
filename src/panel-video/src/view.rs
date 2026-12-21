use std::borrow::Cow;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, DispatchPhase, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent,
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    Pixels, Point, Render, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, canvas, div, px, size,
};
use hikari_a11y::ControlA11yExt;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelInfo,
    PanelState,
};
use hikari_i18n::FluentArgs;
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    EmptyStateView, HotkeyCaptureConflict, HotkeyCaptureHandle, HotkeyCaptureMode, HotkeyWindow,
    I18nEntity, Keymap, KeymapChanged, KeymapHandle, LocaleChanged, MediaSessionChanged,
    MediaSessionHandle, PanelDescriptor, PanelRegistration, PanelRegistrationStore,
    SettingsChanged, SettingsHandle, ShellPreferences, VideoFullscreenControl,
    VideoFullscreenRequest, VideoFullscreenState, VideoOverlayOutcome, VideoOverlayRegistry,
    VideoPointerEvent, VideoPointerKind, VideoToolChrome, VideoToolChromeFactory, active_theme,
    colour_to_rgba, hotkey_id_of, keymap_data::HotkeyAnswer,
};
use hikari_video::follow::{
    LineSelectionTrigger, VideoFollowDecision, VideoFollowPlaySpan, VideoFollowPolicy,
};
use hikari_video::fullscreen::{
    FullscreenBarMode, FullscreenBarPosition, FullscreenBarState, FullscreenMode,
    fullscreen_bar_mode, fullscreen_bar_position, fullscreen_bar_shown, fullscreen_mode,
    fullscreen_pointer_hidden, fullscreen_strip_reserved, next_fullscreen_bar_mode,
};
use hikari_video::properties::{
    LayoutResMismatch, Resolution, SubtitleDocument, VideoColour, VideoOpenPlan, VideoOpenPolicy,
    VideoPropertyAction, evaluate_video_open_checks,
};
use hikari_video::selection::{LIBASS_PROVIDER, ordered_providers, resolve_provider};
use hikari_video::view_model::{
    video_volume_gain, video_volume_key_step, video_volume_wheel_step, wheel_zoom_percent,
};
use hikari_video_panel_fit::{Size as FitSize, has_no_bars};
use hikari_visual_tools::{ScrollAction, ZoomModel};
use serde_json::json;

use crate::commands::{active_video_panel, clear_active_video_panel, set_active_video_panel};
use crate::context_menu::{
    VideoContextMenuInputs, VideoContextMenuModel, VideoFilterEntry, VideoSnapshotClipboardHandle,
    VideoSnapshotMode, build_video_context_menu, capture_video_snapshot, video_panel_menu,
};
use crate::fit::{
    CHROME_BOTTOM_HEIGHT, CHROME_TOP_HEIGHT, VideoResizeSink, VideoResizeSinkHandle,
    VideoScrollSettings, compute_snapped_panel_size, compute_wheel_panel_size,
};
use crate::hud::{
    JumpToFieldState, RenderCostOverlayState, RenderCostSample, TransportIconDescriptor,
    build_transport_icons, format_video_timecode,
};
use crate::source::{
    DummyVideoFrameSource, VideoFrameSource, VideoFrameSourceHandle, VideoMatrixChoice,
    VideoSourceMeta,
};
use crate::stage::{StagePaintInput, StagePaintStats, StageShared, VideoStageElement};

/// Stable dock registration name for the core Video panel.
pub const PANEL_VIDEO: &str = "video";

const MIN_ZOOM: f64 = 0.125;
const MAX_ZOOM: f64 = 10.0;

/// Selectable zoom presets exposed in the Video panel chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ZoomPreset {
    #[default]
    Fit,
    Percent50,
    Percent100,
    Percent200,
    Custom(f64),
}

impl ZoomPreset {
    pub fn zoom_factor(self) -> f64 {
        match self {
            Self::Fit | Self::Percent100 => 1.0,
            Self::Percent50 => 0.5,
            Self::Percent200 => 2.0,
            Self::Custom(z) => z.clamp(MIN_ZOOM, MAX_ZOOM),
        }
    }

    pub const fn cycle_next(self) -> Self {
        match self {
            Self::Fit => Self::Percent50,
            Self::Percent50 => Self::Percent100,
            Self::Percent100 => Self::Percent200,
            Self::Percent200 | Self::Custom(_) => Self::Fit,
        }
    }

    pub fn from_start_percent(percent: i64) -> Self {
        match percent {
            p if p <= 0 => Self::Fit,
            50 => Self::Percent50,
            100 => Self::Percent100,
            200 => Self::Percent200,
            p => Self::Custom((p as f64 / 100.0).clamp(MIN_ZOOM, MAX_ZOOM)),
        }
    }
}

/// Live fullscreen presentation settings synced from `video.fullscreen*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FullscreenSettings {
    pub bar_position: FullscreenBarPosition,
    pub bar_mode: FullscreenBarMode,
    pub hide_pointer: bool,
    pub show_overlays: bool,
}

impl Default for FullscreenSettings {
    fn default() -> Self {
        Self {
            bar_position: FullscreenBarPosition::Below,
            bar_mode: FullscreenBarMode::Auto,
            hide_pointer: true,
            show_overlays: true,
        }
    }
}

impl FullscreenSettings {
    pub fn from_settings(settings: &hikari_shell::SettingsEntity) -> Self {
        let win = WindowId(0);
        Self {
            bar_position: fullscreen_bar_position(
                settings.integer(ids::VIDEO_FULLSCREEN_BAR_POSITION, win),
            ),
            bar_mode: fullscreen_bar_mode(settings.integer(ids::VIDEO_FULLSCREEN_BAR, win)),
            hide_pointer: settings.boolean(ids::VIDEO_FULLSCREEN_HIDE_POINTER, win),
            show_overlays: settings.boolean(ids::VIDEO_FULLSCREEN_OVERLAYS, win),
        }
    }
}

/// Active video playback backend (DirectShow was dropped in Q1154; FFMS2 is the sole backend).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackPlayerBackend {
    #[default]
    Ffms2 = 0,
}

/// Reads the seven video-open property and warning settings fresh from `settings`.
pub fn video_open_policy_from_settings(settings: &hikari_shell::SettingsEntity) -> VideoOpenPolicy {
    let win = WindowId(0);
    VideoOpenPolicy {
        dont_ask_for_bad_resolution: settings.boolean(ids::VIDEO_DONT_ASK_FOR_BAD_RESOLUTION, win),
        untagged_matrix_warning: settings.boolean(ids::VIDEO_UNTAGGED_MATRIX_WARNING, win),
        hdr_warning: settings.boolean(ids::VIDEO_HDR_WARNING, win),
        missing_matrix: VideoPropertyAction::from_setting(
            settings.integer(ids::VIDEO_MISSING_MATRIX, win),
        ),
        matrix_mismatch: VideoPropertyAction::from_setting(
            settings.integer(ids::VIDEO_MATRIX_MISMATCH, win),
        ),
        missing_layout_res: VideoPropertyAction::from_setting(
            settings.integer(ids::VIDEO_MISSING_LAYOUT_RES, win),
        ),
        layout_res_mismatch: LayoutResMismatch::from_setting(
            settings.integer(ids::VIDEO_LAYOUT_RES_MISMATCH, win),
        ),
    }
}

/// Resolves `video.playbackPlayer` to FFMS2, logging once if legacy DirectShow (`1`) was set.
pub fn resolve_playback_player(
    setting: i64,
    logged_directshow_fallback: &mut bool,
) -> (PlaybackPlayerBackend, Option<String>) {
    if setting == 1 && !*logged_directshow_fallback {
        *logged_directshow_fallback = true;
        return (
            PlaybackPlayerBackend::Ffms2,
            Some("DirectShow playback backend is unavailable; FFMS2 is used.".to_owned()),
        );
    }
    if setting != 1 {
        *logged_directshow_fallback = false;
    }
    (PlaybackPlayerBackend::Ffms2, None)
}

/// Resolves `video.subtitleProvider` against available providers, falling back to `libass` and
/// logging once per distinct missing provider name.
pub fn resolve_subtitle_provider(
    requested: &str,
    last_missing_logged: &mut String,
) -> (String, Option<String>) {
    let available = ordered_providers(&[]);
    let chosen = resolve_provider(requested, &available).to_owned();
    if requested.is_empty() || chosen == requested {
        last_missing_logged.clear();
        return (chosen, None);
    }
    if requested != last_missing_logged.as_str() {
        *last_missing_logged = requested.to_owned();
        let notice = format!(
            "The subtitle renderer {requested} is not installed; {LIBASS_PROVIDER} is used."
        );
        return (chosen, Some(notice));
    }
    (chosen, None)
}

/// Selectable display aspect ratio overrides exposed in the Video panel chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AspectChoice {
    #[default]
    Auto,
    Standard4x3,
    Wide16x9,
    Scope235,
    Custom(f64),
}

impl AspectChoice {
    pub fn override_ratio(self) -> Option<f64> {
        match self {
            Self::Auto => None,
            Self::Standard4x3 => Some(4.0 / 3.0),
            Self::Wide16x9 => Some(16.0 / 9.0),
            Self::Scope235 => Some(2.35),
            Self::Custom(r) if r.is_finite() && r > 0.0 => Some(r),
            Self::Custom(_) => None,
        }
    }

    pub const fn cycle_next(self) -> Self {
        match self {
            Self::Auto => Self::Standard4x3,
            Self::Standard4x3 => Self::Wide16x9,
            Self::Wide16x9 => Self::Scope235,
            Self::Scope235 | Self::Custom(_) => Self::Auto,
        }
    }

    pub fn code(self) -> String {
        match self {
            Self::Auto => String::from("1:1"),
            Self::Standard4x3 => String::from("4:3"),
            Self::Wide16x9 => String::from("16:9"),
            Self::Scope235 => String::from("2.35:1"),
            Self::Custom(r) => format!("{r:.2}:1"),
        }
    }
}

/// Dockable L3 GPUI Video panel hosting GPU YUV video, subtitle overlays, visual-tool overlays,
/// `#1672` wheel resize/snap, and transport chrome.
pub struct VideoPanelView {
    focus_handle: FocusHandle,
    i18n: Entity<I18nEntity>,
    stage: Rc<RefCell<StageShared>>,
    local_source: Option<Arc<dyn VideoFrameSource>>,
    local_resize_sink: Option<Arc<dyn VideoResizeSink>>,
    local_keymap: Option<Keymap>,
    scroll_settings: VideoScrollSettings,
    fullscreen_settings: FullscreenSettings,
    fullscreen_mode: FullscreenMode,
    fullscreen_bar_awake: bool,
    fullscreen_pointer_over_bar: bool,
    pause_on_click: bool,
    show_progress_bar: bool,
    start_zoom_percent: i64,
    using_start_zoom: bool,
    follow_policy: VideoFollowPolicy,
    last_follow_play_span: Option<VideoFollowPlaySpan>,
    last_video_open_plan: VideoOpenPlan,
    logged_directshow_fallback: bool,
    last_missing_subtitle_provider: String,
    backend_fallback_logs: Vec<String>,
    script_size: (f64, f64),
    zoom_preset: ZoomPreset,
    zoom: f64,
    pan: Point2D,
    aspect_choice: AspectChoice,
    matrix_choice: VideoMatrixChoice,
    fullscreen: bool,
    playing: bool,
    current_frame: i64,
    pts_ms: i64,
    volume: f32,
    volume_steps: i32,
    middle_drag_anchor: Option<Point2D>,
    stage_grab: bool,
    stage_hovered: bool,
    middle_drag_moved: bool,
    render_cost: RenderCostOverlayState,
    jump_to: JumpToFieldState,
    zoom_menu_open: bool,
    context_menu_open: bool,
    filters: Vec<VideoFilterEntry>,
    keyframes: Vec<i64>,
    recent_subtitles: Vec<String>,
    recent_videos: Vec<String>,
    monitor_count: usize,
    vsync_scheduled: bool,
    released: bool,
    tool_chrome: Option<VideoToolChrome>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for VideoPanelView {}

impl Focusable for VideoPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VideoPanelView {
    pub fn new(i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        subscriptions.push(
            cx.subscribe(&i18n, |_this, _i18n, _event: &LocaleChanged, cx| {
                cx.notify();
            }),
        );

        let (
            scroll_settings,
            fullscreen_settings,
            pause_on_click,
            show_progress_bar,
            initial_render_cost_visible,
            initial_volume,
            start_zoom_percent,
            follow_policy,
        ) = if let Some(settings_handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(
                &settings_handle,
                |this, entity, _event: &SettingsChanged, cx| {
                    let s = entity.read(cx);
                    this.sync_from_settings(s, cx);
                    cx.notify();
                },
            ));
            let s = settings_handle.read(cx);
            let win = WindowId(0);
            (
                VideoScrollSettings::from_settings(s),
                FullscreenSettings::from_settings(s),
                s.boolean(ids::VIDEO_PAUSE_ON_CLICK, win),
                s.boolean(ids::VIDEO_PROGRESS_BAR, win),
                s.boolean(ids::VIDEO_RENDER_COST, win),
                (s.integer(ids::VIDEO_VOLUME, win).clamp(0, 100) as f32) / 100.0,
                s.integer(ids::VIDEO_ZOOM_PERCENT, win),
                VideoFollowPolicy::from_settings(
                    s.integer(ids::VIDEO_MOVE_TO_ACTIVE_LINE, win),
                    s.integer(ids::VIDEO_PLAY_AFTER_SELECTION, win),
                ),
            )
        } else {
            (
                VideoScrollSettings::default(),
                FullscreenSettings::default(),
                false,
                true,
                false,
                1.0,
                0,
                VideoFollowPolicy::default(),
            )
        };
        let initial_zoom_preset = ZoomPreset::from_start_percent(start_zoom_percent);
        let initial_zoom = initial_zoom_preset.zoom_factor();
        let mut render_cost = RenderCostOverlayState::default();
        render_cost.set_visible(initial_render_cost_visible);

        if let Some(media_handle) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(
                &media_handle,
                |this, entity, _event: &MediaSessionChanged, cx| {
                    let media = entity.read(cx);
                    this.playing = media.is_playing();
                    if let Some(frame) = media.current_frame() {
                        this.current_frame = frame;
                    }
                    this.pts_ms = media.position_ms(Instant::now());
                    cx.notify();
                },
            ));
        }

        if let Some(keymap_handle) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(
                &keymap_handle,
                |_this, _entity, _event: &KeymapChanged, cx| {
                    cx.notify();
                },
            ));
        }

        let entity = cx.entity();
        let entity_id = entity.entity_id();
        if active_video_panel(cx).is_none() {
            set_active_video_panel(&entity, cx);
        }

        cx.on_release(move |this, cx| {
            this.teardown();
            clear_active_video_panel(entity_id, cx);
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            i18n,
            stage: Rc::new(RefCell::new(StageShared::default())),
            local_source: None,
            local_resize_sink: None,
            local_keymap: None,
            scroll_settings,
            fullscreen_settings,
            fullscreen_mode: FullscreenMode::Simple,
            fullscreen_bar_awake: true,
            fullscreen_pointer_over_bar: false,
            pause_on_click,
            show_progress_bar,
            start_zoom_percent,
            using_start_zoom: true,
            follow_policy,
            last_follow_play_span: None,
            last_video_open_plan: VideoOpenPlan::default(),
            logged_directshow_fallback: false,
            last_missing_subtitle_provider: String::new(),
            backend_fallback_logs: Vec::new(),
            script_size: (1280.0, 720.0),
            zoom_preset: initial_zoom_preset,
            zoom: initial_zoom,
            pan: Point2D::default(),
            aspect_choice: AspectChoice::Auto,
            matrix_choice: VideoMatrixChoice::Auto,
            fullscreen: false,
            playing: false,
            current_frame: 0,
            pts_ms: 0,
            volume: initial_volume,
            volume_steps: 0,
            middle_drag_anchor: None,
            stage_grab: false,
            stage_hovered: false,
            middle_drag_moved: false,
            render_cost,
            jump_to: JumpToFieldState::default(),
            zoom_menu_open: false,
            context_menu_open: false,
            filters: Vec::new(),
            keyframes: Vec::new(),
            recent_subtitles: Vec::new(),
            recent_videos: Vec::new(),
            monitor_count: 1,
            vsync_scheduled: false,
            released: false,
            tool_chrome: None,
            _subscriptions: subscriptions,
        }
    }

    fn teardown(&mut self) {
        self.released = true;
        self.playing = false;
        self.vsync_scheduled = false;
        self.local_source = None;
        self.local_resize_sink = None;
    }

    fn sync_from_settings(&mut self, settings: &hikari_shell::SettingsEntity, cx: &App) {
        let prev_snap = self.scroll_settings.snap_enabled();
        let prev_volume = self.volume;
        let win = WindowId(0);
        self.scroll_settings = VideoScrollSettings::from_settings(settings);
        self.fullscreen_settings = FullscreenSettings::from_settings(settings);
        self.pause_on_click = settings.boolean(ids::VIDEO_PAUSE_ON_CLICK, win);
        self.show_progress_bar = settings.boolean(ids::VIDEO_PROGRESS_BAR, win);
        self.render_cost
            .set_visible(settings.boolean(ids::VIDEO_RENDER_COST, win));
        self.volume = (settings.integer(ids::VIDEO_VOLUME, win).clamp(0, 100) as f32) / 100.0;
        if (self.volume - prev_volume).abs() > f32::EPSILON
            && let Some(source) = self.active_source(cx)
        {
            source.on_volume_changed(self.volume);
        }
        let next_start_zoom = settings.integer(ids::VIDEO_ZOOM_PERCENT, win);
        if next_start_zoom != self.start_zoom_percent {
            self.start_zoom_percent = next_start_zoom;
            if self.using_start_zoom {
                let preset = ZoomPreset::from_start_percent(self.start_zoom_percent);
                self.zoom_preset = preset;
                self.zoom = preset.zoom_factor();
                if matches!(preset, ZoomPreset::Fit) {
                    self.pan = Point2D::default();
                }
            }
        }
        self.follow_policy = VideoFollowPolicy::from_settings(
            settings.integer(ids::VIDEO_MOVE_TO_ACTIVE_LINE, win),
            settings.integer(ids::VIDEO_PLAY_AFTER_SELECTION, win),
        );
        if !prev_snap && self.scroll_settings.snap_enabled() {
            let last = self.stage.borrow().last_stage_size;
            self.stage.borrow_mut().pending_snap_stage = last;
        }
    }

    /// Replaces the panel-local [`VideoFrameSource`]; pass `None` to fall back to the global
    /// [`VideoFrameSourceHandle`].
    pub fn set_frame_source(
        &mut self,
        source: Option<Arc<dyn VideoFrameSource>>,
        cx: &mut Context<Self>,
    ) {
        let opening = source.is_some();
        self.local_source = source;
        if opening {
            let _ = self.resolve_active_backends(cx);
            if self.using_start_zoom {
                let preset = ZoomPreset::from_start_percent(self.start_zoom_percent);
                self.zoom_preset = preset;
                self.zoom = preset.zoom_factor();
                self.pan = Point2D::default();
            }
        } else {
            self.using_start_zoom = true;
        }
        let last = self.stage.borrow().last_stage_size;
        self.stage.borrow_mut().pending_snap_stage = last;
        cx.notify();
    }

    /// Installs a solid in-memory [`DummyVideoFrameSource`] for headless tests and `overlay_drag`
    /// benchmarks with zero FFMS2 dependency.
    pub fn set_dummy_video(
        &mut self,
        width: i32,
        height: i32,
        cx: &mut Context<Self>,
    ) -> Arc<DummyVideoFrameSource> {
        let dummy = Arc::new(DummyVideoFrameSource::with_solid_frame(width, height));
        self.set_frame_source(Some(Arc::clone(&dummy) as Arc<dyn VideoFrameSource>), cx);
        dummy
    }

    /// Replaces the panel-local [`VideoResizeSink`]; pass `None` to fall back to the global
    /// [`VideoResizeSinkHandle`].
    pub fn set_resize_sink(
        &mut self,
        sink: Option<Arc<dyn VideoResizeSink>>,
        cx: &mut Context<Self>,
    ) {
        self.local_resize_sink = sink;
        cx.notify();
    }

    pub fn set_script_resolution(&mut self, width: f64, height: f64, cx: &mut Context<Self>) {
        self.script_size = (width.max(1.0), height.max(1.0));
        cx.notify();
    }

    pub fn set_scroll_settings(&mut self, settings: VideoScrollSettings, cx: &mut Context<Self>) {
        let newly_snapping = !self.scroll_settings.snap_enabled() && settings.snap_enabled();
        self.scroll_settings = settings;
        if newly_snapping {
            let last = self.stage.borrow().last_stage_size;
            self.stage.borrow_mut().pending_snap_stage = last;
        }
        cx.notify();
    }

    pub fn scroll_settings(&self) -> VideoScrollSettings {
        self.scroll_settings
    }

    pub fn viewport(&self) -> VideoViewport {
        self.stage.borrow().viewport
    }

    pub fn paint_stats(&self) -> StagePaintStats {
        self.stage.borrow().stats.clone()
    }

    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    pub fn zoom_preset(&self) -> ZoomPreset {
        self.zoom_preset
    }

    pub fn pan(&self) -> Point2D {
        self.pan
    }

    pub fn aspect_choice(&self) -> AspectChoice {
        self.aspect_choice
    }

    pub fn matrix_choice(&self) -> VideoMatrixChoice {
        self.matrix_choice
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn fullscreen_settings(&self) -> FullscreenSettings {
        self.fullscreen_settings
    }

    pub fn fullscreen_mode(&self) -> FullscreenMode {
        self.fullscreen_mode
    }

    fn fullscreen_bar_state(&self) -> FullscreenBarState {
        FullscreenBarState {
            awake: self.fullscreen_bar_awake,
            playing: self.playing,
            menu_open: self.context_menu_open || self.zoom_menu_open,
            pointer_over_bar: self.fullscreen_pointer_over_bar,
        }
    }

    pub fn fullscreen_bar_shown(&self) -> bool {
        self.fullscreen
            && fullscreen_bar_shown(
                self.fullscreen_settings.bar_mode,
                self.fullscreen_bar_state(),
            )
    }

    pub fn fullscreen_bar_over_video(&self) -> bool {
        self.fullscreen
            && matches!(
                self.fullscreen_settings.bar_position,
                FullscreenBarPosition::Over
            )
    }

    pub fn fullscreen_strip_reserved(&self) -> bool {
        self.fullscreen
            && fullscreen_strip_reserved(
                self.fullscreen_settings.bar_position,
                self.fullscreen_settings.bar_mode,
            )
    }

    pub fn fullscreen_pointer_hidden(&self) -> bool {
        self.fullscreen
            && self.fullscreen_mode == FullscreenMode::Simple
            && fullscreen_pointer_hidden(
                self.fullscreen_settings.hide_pointer,
                self.fullscreen_bar_state(),
            )
    }

    pub fn fullscreen_overlays_shown(&self) -> bool {
        !self.fullscreen || self.fullscreen_settings.show_overlays
    }

    pub fn set_fullscreen_bar_awake(&mut self, awake: bool, cx: &mut Context<Self>) {
        if self.fullscreen_bar_awake != awake {
            self.fullscreen_bar_awake = awake;
            cx.notify();
        }
    }

    pub fn set_fullscreen_pointer_over_bar(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.fullscreen_pointer_over_bar != over {
            self.fullscreen_pointer_over_bar = over;
            cx.notify();
        }
    }

    pub fn start_zoom_percent(&self) -> i64 {
        self.start_zoom_percent
    }

    pub fn follow_policy(&self) -> VideoFollowPolicy {
        self.follow_policy
    }

    pub fn last_follow_play_span(&self) -> Option<VideoFollowPlaySpan> {
        self.last_follow_play_span
    }

    pub fn last_video_open_plan(&self) -> &VideoOpenPlan {
        &self.last_video_open_plan
    }

    pub fn backend_fallback_logs(&self) -> &[String] {
        &self.backend_fallback_logs
    }

    /// Evaluates the seven video-open property and colour-warning settings fresh from live
    /// settings for `document` and caches the resulting plan.
    pub fn evaluate_video_open_for_document(
        &mut self,
        document: &SubtitleDocument,
        video: Resolution,
        colour: VideoColour,
        cx: &mut Context<Self>,
    ) -> VideoOpenPlan {
        let policy = cx
            .try_global::<SettingsHandle>()
            .map(|h| video_open_policy_from_settings(h.0.read(cx)))
            .unwrap_or_default();
        let plan = evaluate_video_open_checks(document, video, colour, policy);
        self.last_video_open_plan = plan.clone();
        plan
    }

    /// Reads `video.playbackPlayer` and `video.subtitleProvider` fresh from settings, resolving
    /// to FFMS2 and `libass` with log-once fallback notices for dropped legacy backends.
    pub fn resolve_active_backends(
        &mut self,
        cx: &mut Context<Self>,
    ) -> (PlaybackPlayerBackend, String) {
        let (player_setting, provider_setting) = cx
            .try_global::<SettingsHandle>()
            .map(|h| {
                let s = h.0.read(cx);
                let win = WindowId(0);
                (
                    s.integer(ids::VIDEO_PLAYBACK_PLAYER, win),
                    s.text(ids::VIDEO_SUBTITLE_PROVIDER, win),
                )
            })
            .unwrap_or_else(|| (0, String::new()));
        let (backend, player_log) =
            resolve_playback_player(player_setting, &mut self.logged_directshow_fallback);
        if let Some(msg) = player_log {
            self.backend_fallback_logs.push(msg);
        }
        let (provider, provider_log) =
            resolve_subtitle_provider(&provider_setting, &mut self.last_missing_subtitle_provider);
        if let Some(msg) = provider_log {
            self.backend_fallback_logs.push(msg);
        }
        (backend, provider)
    }

    pub fn pause_on_click(&self) -> bool {
        self.pause_on_click
    }

    pub fn progress_bar_visible(&self) -> bool {
        self.show_progress_bar
    }

    /// Shows or hides the video seek progress bar and persists `video.progressBar` when changed.
    pub fn set_progress_bar_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.show_progress_bar = visible;
        if let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
            && handle
                .read(cx)
                .boolean(ids::VIDEO_PROGRESS_BAR, WindowId(0))
                != visible
        {
            handle.update(cx, |settings, cx| {
                let _ = settings.set(ids::VIDEO_PROGRESS_BAR, SettingValue::Bool(visible), cx);
            });
        }
        cx.notify();
    }

    /// Reads `video.alignTolerance` fresh from settings, clamped to `0..=100` (default `20`).
    pub fn align_tolerance(&self, cx: &App) -> i32 {
        cx.try_global::<SettingsHandle>().map_or(20, |h| {
            h.0.read(cx)
                .integer(ids::VIDEO_ALIGN_TOLERANCE, WindowId(0))
                .clamp(0, 100) as i32
        })
    }

    /// Persists `video.alignTolerance` (clamped to `0..=100`) when the stored value differs.
    pub fn set_align_tolerance(&self, tolerance: i32, cx: &mut Context<Self>) -> i32 {
        let clamped = tolerance.clamp(0, 100);
        if let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
            && handle
                .read(cx)
                .integer(ids::VIDEO_ALIGN_TOLERANCE, WindowId(0))
                != i64::from(clamped)
        {
            handle.update(cx, |settings, cx| {
                let _ = settings.set(
                    ids::VIDEO_ALIGN_TOLERANCE,
                    SettingValue::Int(i64::from(clamped)),
                    cx,
                );
            });
        }
        clamped
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn current_frame(&self) -> i64 {
        self.current_frame
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn volume_steps(&self) -> i32 {
        self.volume_steps
    }

    pub fn step_volume_key(&mut self, up: bool, cx: &mut Context<Self>) -> bool {
        let Some(next) = video_volume_key_step(self.volume_steps, up) else {
            return false;
        };
        self.volume_steps = next;
        self.set_volume(video_volume_gain(next) as f32, cx);
        true
    }

    pub fn step_volume_wheel(&mut self, steps: i32, cx: &mut Context<Self>) -> bool {
        let Some(next) = video_volume_wheel_step(self.volume_steps, steps) else {
            return false;
        };
        self.volume_steps = next;
        self.set_volume(video_volume_gain(next) as f32, cx);
        true
    }

    pub fn is_zoomed_or_panned(&self) -> bool {
        !matches!(self.zoom_preset, ZoomPreset::Fit)
            || (self.zoom - 1.0).abs() > 1e-6
            || self.pan.x.abs() > 1e-6
            || self.pan.y.abs() > 1e-6
    }

    pub fn zoom_readout_percent(&self) -> i32 {
        (self.zoom * 100.0).round() as i32
    }

    pub fn zoom_readout_text(&self, cx: &App) -> String {
        self.zoom_label(cx).to_string()
    }

    pub fn is_zoom_menu_open(&self) -> bool {
        self.zoom_menu_open
    }

    pub fn toggle_zoom_menu(&mut self, cx: &mut Context<Self>) {
        self.zoom_menu_open = !self.zoom_menu_open;
        cx.notify();
    }

    pub fn close_zoom_menu(&mut self, cx: &mut Context<Self>) {
        self.zoom_menu_open = false;
        cx.notify();
    }

    pub fn timecode_text(&self) -> String {
        format_video_timecode(self.pts_ms)
    }

    pub fn frame_status_text(&self, cx: &App) -> String {
        let frame_count = self.active_meta(cx).map_or(0, |m| m.frame_count);
        self.t2(
            "video-frame-e9268061",
            &self.current_frame.to_string(),
            &frame_count.to_string(),
            cx,
        )
        .to_string()
    }

    pub fn jump_to_state(&self) -> &JumpToFieldState {
        &self.jump_to
    }

    pub fn open_jump_to(&mut self, cx: &mut Context<Self>) {
        let tc = self.timecode_text();
        self.jump_to.open(&tc);
        cx.notify();
    }

    pub fn type_jump_to(&mut self, input: &str, cx: &mut Context<Self>) {
        self.jump_to.type_text(input);
        cx.notify();
    }

    pub fn cancel_jump_to(&mut self, cx: &mut Context<Self>) {
        self.jump_to.cancel();
        cx.notify();
    }

    pub fn submit_jump_to(&mut self, cx: &mut Context<Self>) -> Result<i64, String> {
        let meta = self.active_meta(cx);
        let frame_count = meta.as_ref().map_or(0, |m| m.frame_count);
        let fps = meta.as_ref().map_or(24_000.0 / 1_001.0, |m| m.fps);
        let tc = self.timecode_text();
        let res = {
            let i18n = self.i18n.read(cx);
            self.jump_to
                .submit(self.current_frame, frame_count, fps, &tc, i18n.runtime())
        };
        if let Ok(target) = res {
            self.seek_to_frame(target, cx);
        } else {
            cx.notify();
        }
        res
    }

    pub fn render_cost_overlay(&self) -> &RenderCostOverlayState {
        &self.render_cost
    }

    pub fn toggle_render_cost(&mut self, cx: &mut Context<Self>) -> bool {
        let visible = self.render_cost.toggle();
        if let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
            && handle.read(cx).boolean(ids::VIDEO_RENDER_COST, WindowId(0)) != visible
        {
            handle.update(cx, |settings, cx| {
                let _ = settings.set(ids::VIDEO_RENDER_COST, SettingValue::Bool(visible), cx);
            });
        }
        cx.notify();
        visible
    }

    pub fn record_render_cost(&mut self, sample: RenderCostSample, cx: &mut Context<Self>) {
        self.render_cost.record(sample);
        if self.render_cost.is_visible() {
            cx.notify();
        }
    }

    pub fn render_cost_text(&self, cx: &App) -> String {
        self.render_cost
            .formatted_text(self.i18n.read(cx).runtime())
    }

    /// Returns the 5 transport button icons tinted with the live theme foreground colour.
    pub fn transport_icons(&self, cx: &App) -> [TransportIconDescriptor; 5] {
        let tint = active_theme(cx).roles.text();
        build_transport_icons(self.playing, tint, self.i18n.read(cx).runtime())
    }

    pub fn set_keyframes(&mut self, mut keyframes: Vec<i64>, cx: &mut Context<Self>) {
        keyframes.sort_unstable();
        keyframes.dedup();
        self.keyframes = keyframes;
        cx.notify();
    }

    pub fn set_filters(&mut self, filters: Vec<VideoFilterEntry>, cx: &mut Context<Self>) {
        self.filters = filters;
        cx.notify();
    }

    pub fn set_recent_files(
        &mut self,
        subtitles: Vec<String>,
        videos: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.recent_subtitles = subtitles;
        self.recent_videos = videos;
        cx.notify();
    }

    pub fn set_monitor_count(&mut self, count: usize, cx: &mut Context<Self>) {
        self.monitor_count = count.max(1);
        cx.notify();
    }

    pub fn open_context_menu(&mut self, cx: &mut Context<Self>) {
        self.context_menu_open = true;
        cx.notify();
    }

    pub fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        self.context_menu_open = false;
        cx.notify();
    }

    /// Builds the structured context menu model reflecting live video/keymap/recent/filter state.
    pub fn context_menu_model(&self, cx: &App) -> VideoContextMenuModel {
        let default_km = Keymap::with_defaults();
        let km_ref = if let Some(local) = self.local_keymap.as_ref() {
            local
        } else if let Some(handle) = cx.try_global::<KeymapHandle>() {
            handle.0.read(cx).keymap()
        } else {
            &default_km
        };
        build_video_context_menu(VideoContextMenuInputs {
            opened: self.context_menu_open,
            has_video: self.active_meta(cx).is_some(),
            is_playing: self.playing,
            is_zoomed: self.is_zoomed_or_panned(),
            is_fullscreen: self.fullscreen,
            render_cost_visible: self.render_cost.is_visible(),
            monitor_count: self.monitor_count,
            recent_subtitles: &self.recent_subtitles,
            recent_videos: &self.recent_videos,
            filters: &self.filters,
            keymap: km_ref,
            i18n: self.i18n.read(cx).runtime(),
        })
    }

    /// Captures a snapshot in `mode` and writes it to the installed [`VideoSnapshotClipboardHandle`].
    pub fn copy_snapshot(&self, mode: VideoSnapshotMode, cx: &App) -> Result<(u32, u32), String> {
        let source = self
            .active_source(cx)
            .ok_or_else(|| "no active video source".to_owned())?;
        let vf = source.current_video_frame();
        let sf = source.current_subtitle_overlay();
        let snap = capture_video_snapshot(vf.as_deref(), sf.as_deref(), mode)
            .ok_or_else(|| "no video frame available for snapshot".to_owned())?;
        let dims = (snap.width, snap.height);
        if let Some(cb) = cx.try_global::<VideoSnapshotClipboardHandle>() {
            cb.0.write_snapshot(&snap)?;
        }
        Ok(dims)
    }

    /// Captures a snapshot in `mode` and writes a PNG atomically to `path` (refusing symlinks).
    pub fn save_snapshot_png(
        &self,
        mode: VideoSnapshotMode,
        path: &Path,
        cx: &App,
    ) -> Result<(u32, u32), String> {
        let source = self
            .active_source(cx)
            .ok_or_else(|| "no active video source".to_owned())?;
        let vf = source.current_video_frame();
        let sf = source.current_subtitle_overlay();
        let snap = capture_video_snapshot(vf.as_deref(), sf.as_deref(), mode)
            .ok_or_else(|| "no video frame available for snapshot".to_owned())?;
        snap.save_png_atomic(path)?;
        Ok((snap.width, snap.height))
    }

    /// Handles keyboard navigation while the seek bar slider has focus (`Right`, `Left`, `Home`,
    /// `End`, `PageDown` -> next keyframe, `PageUp` -> previous keyframe).
    pub fn seek_bar_handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let max_frame = self
            .active_meta(cx)
            .map_or(0, |m| m.frame_count.saturating_sub(1).max(0));
        match ev.keystroke.key.as_str() {
            "right" => {
                self.step_frame(1, cx);
                true
            }
            "left" => {
                self.step_frame(-1, cx);
                true
            }
            "home" => {
                self.seek_to_frame(0, cx);
                true
            }
            "end" => {
                self.seek_to_frame(max_frame, cx);
                true
            }
            "pagedown" => {
                if let Some(&next) = self.keyframes.iter().find(|&&k| k > self.current_frame) {
                    self.seek_to_frame(next, cx);
                }
                true
            }
            "pageup" => {
                if let Some(&prev) = self
                    .keyframes
                    .iter()
                    .rev()
                    .find(|&&k| k < self.current_frame)
                {
                    self.seek_to_frame(prev, cx);
                }
                true
            }
            _ => false,
        }
    }

    fn active_source(&self, cx: &App) -> Option<Arc<dyn VideoFrameSource>> {
        self.local_source.clone().or_else(|| {
            cx.try_global::<VideoFrameSourceHandle>()
                .map(|h| Arc::clone(&h.0))
        })
    }

    fn active_resize_sink(&self, cx: &App) -> Option<Arc<dyn VideoResizeSink>> {
        self.local_resize_sink.clone().or_else(|| {
            cx.try_global::<VideoResizeSinkHandle>()
                .map(|h| Arc::clone(&h.0))
        })
    }

    fn active_meta(&self, cx: &App) -> Option<VideoSourceMeta> {
        self.active_source(cx).and_then(|s| s.metadata())
    }

    /// Overrides the panel keymap used when resolving Video / Global keystrokes; pass `None` to
    /// follow the live global [`KeymapHandle`].
    pub fn set_keymap(&mut self, keymap: Option<Keymap>, cx: &mut Context<Self>) {
        self.local_keymap = keymap;
        cx.notify();
    }

    /// Formats a video chrome button tooltip with its live shortcut (if any) and the Shift+click
    /// shortcut gesture hint.
    pub fn button_tooltip(&self, base_ftl: &str, action: &str, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        let base_text = i18n.get(base_ftl);
        if self.local_keymap.is_none()
            && let Some(keymap_handle) = cx.try_global::<KeymapHandle>()
        {
            return keymap_handle.0.read(cx).tooltip_with_gesture(
                &base_text,
                action,
                Some(HotkeyWindow::Video),
                i18n.runtime(),
            );
        }
        let hint = i18n.get("hotkeys-shift-click-to-set-a");
        let display = self
            .local_keymap
            .as_ref()
            .and_then(|km| km.display_shortcut_for(action, Some(HotkeyWindow::Video)));
        match display {
            Some(key) if !key.is_empty() => format!("{base_text} ({key})\n{hint}"),
            _ => format!("{base_text}\n{hint}"),
        }
    }

    /// Returns the live tooltip for the Video Stop button (`VIDEO_STOP`).
    pub fn stop_button_tooltip(&self, cx: &App) -> String {
        self.button_tooltip("video-stop", "VIDEO_STOP", cx)
    }

    /// Handles a Shift+click shortcut-assignment gesture on a video button, opening the shared
    /// [`HotkeyCapturePopup`] defaulted to [`HotkeyWindow::Video`]. Returns `true` if a gesture
    /// was handled (suppressing normal button activation).
    pub fn trigger_button_gesture(
        &mut self,
        action: &str,
        modifiers: Modifiers,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !modifiers.shift {
            return false;
        }
        let Some(command_id) = hotkey_id_of(action) else {
            return false;
        };
        let Some(capture_handle) = cx.try_global::<HotkeyCaptureHandle>().map(|h| h.0.clone())
        else {
            return false;
        };
        let Some(keymap_handle) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) else {
            return false;
        };
        let keymap_for_capture = keymap_handle.clone();
        let keymap_for_clear = keymap_handle;
        capture_handle.update(cx, |popup, cx| {
            popup.capture_for_command(
                command_id,
                HotkeyWindow::Video,
                true,
                HotkeyCaptureMode::Anchored(anchor),
                Box::new(move |accel, chosen_window, popup, cx| {
                    if let Some(conflict) = keymap_for_capture.read(cx).map_gesture_conflict(
                        command_id,
                        &accel,
                        chosen_window,
                    ) {
                        let keymap_for_answer = keymap_for_capture.clone();
                        let accel_for_answer = accel.clone();
                        popup.ask(
                            HotkeyCaptureConflict::from(&conflict),
                            Box::new(move |answer, cx| {
                                keymap_for_answer.update(cx, |km, cx| {
                                    let _ = km.map_gesture(
                                        command_id,
                                        &accel_for_answer,
                                        chosen_window,
                                        answer,
                                        cx,
                                    );
                                });
                            }),
                            cx,
                        );
                    } else {
                        keymap_for_capture.update(cx, |km, cx| {
                            let _ = km.map_gesture(
                                command_id,
                                &accel,
                                chosen_window,
                                HotkeyAnswer::Cancel,
                                cx,
                            );
                        });
                    }
                }),
                Some(Box::new(move |cx| {
                    keymap_for_clear.update(cx, |km, cx| {
                        let _ = km.map_gesture(
                            command_id,
                            "",
                            HotkeyWindow::Video,
                            HotkeyAnswer::Cancel,
                            cx,
                        );
                    });
                })),
                Some(window),
                cx,
            );
        });
        true
    }

    pub fn set_zoom_preset(&mut self, preset: ZoomPreset, cx: &mut Context<Self>) {
        self.using_start_zoom = false;
        self.zoom_preset = preset;
        self.zoom = preset.zoom_factor();
        if matches!(preset, ZoomPreset::Fit) {
            self.pan = Point2D::default();
        }
        cx.notify();
    }

    pub fn set_zoom(&mut self, zoom: f64, cx: &mut Context<Self>) {
        self.using_start_zoom = false;
        let clamped = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom = clamped;
        self.zoom_preset = ZoomPreset::Custom(clamped);
        cx.notify();
    }

    pub fn apply_start_zoom(&mut self, cx: &mut Context<Self>) {
        self.using_start_zoom = true;
        let preset = ZoomPreset::from_start_percent(self.start_zoom_percent);
        self.zoom_preset = preset;
        self.zoom = preset.zoom_factor();
        self.pan = Point2D::default();
        cx.notify();
    }

    pub fn set_zoom_device_pixels(&mut self, scale_factor: f32, cx: &mut Context<Self>) {
        let scale = f64::from(scale_factor.max(0.25));
        self.set_zoom(1.0 / scale, cx);
    }

    pub fn zoom_by_step(&mut self, notches: f64, cx: &mut Context<Self>) {
        let factor = (1.0 + 0.125 * notches).clamp(MIN_ZOOM, MAX_ZOOM);
        self.set_zoom(self.zoom * factor, cx);
    }

    pub fn reset_zoom_and_pan(&mut self, cx: &mut Context<Self>) {
        self.using_start_zoom = false;
        self.zoom_preset = ZoomPreset::Fit;
        self.zoom = 1.0;
        self.pan = Point2D::default();
        cx.notify();
    }

    pub fn set_pan(&mut self, pan: Point2D, cx: &mut Context<Self>) {
        self.pan = pan;
        cx.notify();
    }

    pub fn set_aspect_choice(&mut self, choice: AspectChoice, cx: &mut Context<Self>) {
        self.aspect_choice = choice;
        if let Some(source) = self.active_source(cx) {
            source.on_aspect_override_changed(choice.override_ratio());
        }
        if self.scroll_settings.snap_enabled() {
            let last = self.stage.borrow().last_stage_size;
            self.stage.borrow_mut().pending_snap_stage = last;
        }
        cx.notify();
    }

    pub fn set_matrix_choice(&mut self, choice: VideoMatrixChoice, cx: &mut Context<Self>) {
        self.matrix_choice = choice;
        if let Some(source) = self.active_source(cx) {
            source.on_color_matrix_changed(choice);
        }
        cx.notify();
    }

    pub fn toggle_fullscreen(&mut self, cx: &mut Context<Self>) {
        self.toggle_fullscreen_in_window(None, cx);
    }

    /// Enters fullscreen, reading `video.fullscreenOpensIn` fresh from live settings.
    pub fn enter_fullscreen_in_window(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = cx.try_global::<SettingsHandle>() {
            self.fullscreen_mode = fullscreen_mode(
                settings
                    .0
                    .read(cx)
                    .integer(ids::VIDEO_FULLSCREEN_OPENS_IN, WindowId(0)),
            );
        }
        self.fullscreen = true;
        self.fullscreen_bar_awake = true;
        if let Some(win) = window
            && !win.is_fullscreen()
        {
            win.toggle_fullscreen();
        }
        cx.notify();
    }

    /// Toggles fullscreen state and mirrors the change to the host GPUI [`Window`] when present.
    pub fn toggle_fullscreen_in_window(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if self.fullscreen {
            self.exit_fullscreen_in_window(window, cx);
        } else {
            self.enter_fullscreen_in_window(window, cx);
        }
    }

    /// Cycles `video.fullscreenBar` (Auto → Always → Never → Auto) and persists to settings.
    pub fn cycle_fullscreen_bar_mode(&mut self, cx: &mut Context<Self>) -> FullscreenBarMode {
        let next = next_fullscreen_bar_mode(self.fullscreen_settings.bar_mode);
        self.fullscreen_settings.bar_mode = next;
        if let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            handle.update(cx, |settings, cx| {
                let _ = settings.set(
                    ids::VIDEO_FULLSCREEN_BAR,
                    SettingValue::Int(next as i64),
                    cx,
                );
            });
        }
        cx.notify();
        next
    }

    /// Applies `video.fullScreenOnStart` when a video is opened from the shell context menu.
    pub fn open_video_from_context_menu(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let should_enter = cx.try_global::<SettingsHandle>().is_some_and(|h| {
            h.0.read(cx)
                .boolean(ids::VIDEO_FULL_SCREEN_ON_START, WindowId(0))
        });
        if should_enter {
            self.enter_fullscreen_in_window(window, cx);
        }
        should_enter
    }

    /// Seeks the video to `ms` using the active metadata frame rate.
    pub fn seek_to_ms(&mut self, ms: i64, cx: &mut Context<Self>) {
        let clamped_ms = ms.max(0);
        let fps = self
            .active_meta(cx)
            .filter(|m| m.fps.is_finite() && m.fps > 0.0)
            .map_or(24_000.0 / 1_001.0, |m| m.fps);
        let frame = ((clamped_ms as f64) * fps / 1_000.0).round() as i64;
        self.pts_ms = clamped_ms;
        self.seek_to_frame(frame, cx);
    }

    /// Applies `video.openAtActiveLine` fresh from settings when a video opens with an active line.
    pub fn apply_open_at_active_line(
        &mut self,
        active_line_start_ms: Option<i64>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(start_ms) = active_line_start_ms else {
            return false;
        };
        if self.active_meta(cx).is_none() {
            return false;
        }
        let enabled = cx.try_global::<SettingsHandle>().is_some_and(|h| {
            h.0.read(cx)
                .boolean(ids::VIDEO_OPEN_AT_ACTIVE_LINE, WindowId(0))
        });
        if !enabled {
            return false;
        }
        self.seek_to_ms(start_ms, cx);
        true
    }

    /// Applies live `video.moveToActiveLine` and `video.playAfterSelection` policies when the
    /// active subtitle line changes.
    pub fn on_active_line_changed(
        &mut self,
        trigger: LineSelectionTrigger,
        line_start_ms: i64,
        line_end_ms: i64,
        next_line_start_ms: Option<i64>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> VideoFollowDecision {
        let decision = self.follow_policy.decide(
            trigger,
            self.playing,
            line_start_ms,
            line_end_ms,
            next_line_start_ms,
        );
        self.last_follow_play_span = decision.play_span;
        if let Some(ms) = decision.seek_ms {
            self.seek_to_ms(ms, cx);
        }
        if matches!(
            decision.play_span,
            Some(VideoFollowPlaySpan::VideoAndAudio { .. })
        ) {
            let was_playing = self.playing;
            self.set_playing(true, window, cx);
            if !was_playing && let Some(source) = self.active_source(cx) {
                source.on_play_pause_requested();
            }
        }
        decision
    }

    pub fn exit_fullscreen_in_window(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if !self.fullscreen {
            return;
        }
        self.fullscreen = false;
        if let Some(win) = window
            && win.is_fullscreen()
        {
            win.toggle_fullscreen();
        }
        cx.notify();
    }

    fn typesetting_fullscreen(&self) -> bool {
        self.fullscreen && self.fullscreen_mode == FullscreenMode::Typesetting
    }

    pub fn fullscreen_state(&self, cx: &App) -> VideoFullscreenState {
        let meta = self.active_meta(cx);
        VideoFullscreenState {
            has_video: meta.is_some(),
            active: self.fullscreen,
            typesetting: self.typesetting_fullscreen(),
            playing: self.playing,
            frame: self.current_frame,
            frame_count: meta.as_ref().map_or(0, |m| m.frame_count.max(0)),
            position_ms: self.pts_ms,
            width: meta.as_ref().map_or(0, |m| m.width),
            height: meta.as_ref().map_or(0, |m| m.height),
            zoom_text: self.zoom_label(cx),
        }
    }

    pub fn apply_fullscreen_request(
        &mut self,
        request: VideoFullscreenRequest,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> VideoFullscreenState {
        match request {
            VideoFullscreenRequest::ToggleTypesetting => {
                if self.typesetting_fullscreen() {
                    self.exit_fullscreen_in_window(window, cx);
                } else if self.active_meta(cx).is_some() {
                    if !self.fullscreen {
                        self.enter_fullscreen_in_window(window, cx);
                    }
                    self.fullscreen_mode = FullscreenMode::Typesetting;
                    cx.notify();
                }
            }
            VideoFullscreenRequest::Simple => {
                if self.fullscreen {
                    self.fullscreen_mode = FullscreenMode::Simple;
                    self.fullscreen_bar_awake = true;
                    cx.notify();
                }
            }
            VideoFullscreenRequest::Leave => self.exit_fullscreen_in_window(window, cx),
            VideoFullscreenRequest::FocusPicture => {
                if let Some(window) = window {
                    window.focus(&self.focus_handle, cx);
                }
            }
        }
        self.fullscreen_state(cx)
    }

    pub fn set_playing(
        &mut self,
        playing: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.playing = playing;
        if playing && let Some(win) = window {
            self.schedule_vsync_tick(win, cx);
        }
        cx.notify();
    }

    pub fn toggle_play_pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_play_pause_opt(Some(window), cx);
    }

    pub fn toggle_play_pause_opt(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.playing = !self.playing;
        if let Some(source) = self.active_source(cx) {
            source.on_play_pause_requested();
        }
        if self.playing
            && let Some(win) = window
        {
            self.schedule_vsync_tick(win, cx);
        }
        cx.notify();
    }

    pub fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.playing = false;
        if let Some(source) = self.active_source(cx) {
            source.on_stop_requested();
        }
        cx.notify();
    }

    pub fn step_frame(&mut self, delta: i64, cx: &mut Context<Self>) {
        let max_frame = self
            .active_meta(cx)
            .map_or(i64::MAX, |m| m.frame_count.saturating_sub(1).max(0));
        self.current_frame = self.current_frame.saturating_add(delta).clamp(0, max_frame);
        if let Some(source) = self.active_source(cx) {
            source.on_step_frame(delta);
        }
        cx.notify();
    }

    pub fn seek_delta_ms(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        let fps = self
            .active_meta(cx)
            .filter(|m| m.fps.is_finite() && m.fps > 0.0)
            .map_or(24_000.0 / 1_001.0, |m| m.fps);
        let delta_frames = ((delta_ms as f64) * fps / 1_000.0).round() as i64;
        self.pts_ms = self.pts_ms.saturating_add(delta_ms).max(0);
        let target_frame = self.current_frame.saturating_add(delta_frames);
        self.seek_to_frame(target_frame, cx);
    }

    pub fn execute_video_action(
        &mut self,
        action: &str,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            "VIDEO_PLAY_PAUSE" => self.toggle_play_pause_opt(window, cx),
            "VIDEO_STOP" => self.stop_playback(cx),
            "GLOBAL_NEXT_FRAME" => self.step_frame(1, cx),
            "GLOBAL_PREVIOUS_FRAME" => self.step_frame(-1, cx),
            "VIDEO_5_SECONDS_FORWARD" => self.seek_delta_ms(5_000, cx),
            "VIDEO_5_SECONDS_BACKWARD" => self.seek_delta_ms(-5_000, cx),
            "VIDEO_MINUTE_FORWARD" => self.seek_delta_ms(60_000, cx),
            "VIDEO_MINUTE_BACKWARD" => self.seek_delta_ms(-60_000, cx),
            "VIDEO_FULL_SCREEN" => self.toggle_fullscreen_in_window(window, cx),
            "VIDEO_FULLSCREEN_BAR" => {
                let _ = self.cycle_fullscreen_bar_mode(cx);
            }
            "VIDEO_ASPECT_RATIO" => {
                let next = self.aspect_choice.cycle_next();
                self.set_aspect_choice(next, cx);
            }
            "GLOBAL_RESET_VIDEO_ZOOM" => self.reset_zoom_and_pan(cx),
            "GLOBAL_VIDEO_ZOOM_FIT" => self.set_zoom_preset(ZoomPreset::Fit, cx),
            "GLOBAL_VIDEO_ZOOM_50" => self.set_zoom_preset(ZoomPreset::Percent50, cx),
            "GLOBAL_VIDEO_ZOOM_100" => self.set_zoom_preset(ZoomPreset::Percent100, cx),
            "GLOBAL_VIDEO_ZOOM_200" => self.set_zoom_preset(ZoomPreset::Percent200, cx),
            "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS" => {
                let scale = window.map_or(1.0, |w| w.scale_factor());
                self.set_zoom_device_pixels(scale, cx);
            }
            "GLOBAL_VIDEO_ZOOM_IN" => self.zoom_by_step(1.0, cx),
            "GLOBAL_VIDEO_ZOOM_OUT" => self.zoom_by_step(-1.0, cx),
            visual if is_visual_tool_command(visual) => {
                let Some(window) = window else {
                    return false;
                };
                let action = action.to_owned();
                window.defer(cx, move |window, cx| {
                    let _ = hikari_shell::CommandRegistry::dispatch_global(
                        &action,
                        &serde_json::Value::Null,
                        Some(window),
                        cx,
                    );
                });
            }
            _ => return false,
        }
        true
    }

    pub fn seek_to_frame(&mut self, frame: i64, cx: &mut Context<Self>) {
        let meta = self.active_meta(cx);
        let max_frame = meta
            .as_ref()
            .map_or(i64::MAX, |m| m.frame_count.saturating_sub(1).max(0));
        let clamped = frame.clamp(0, max_frame);
        self.current_frame = clamped;
        if let Some(m) = meta
            && m.fps.is_finite()
            && m.fps > 0.0
        {
            self.pts_ms = ((clamped as f64) * 1_000.0 / m.fps).round() as i64;
        }
        if let Some(source) = self.active_source(cx) {
            source.on_seek_requested(clamped);
        }
        cx.notify();
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(source) = self.active_source(cx) {
            source.on_volume_changed(self.volume);
        }
        cx.notify();
    }

    pub fn is_vsync_scheduled(&self) -> bool {
        self.vsync_scheduled
    }

    /// Runs one vsync poll against the active [`VideoFrameSource`] using
    /// `MediaSessionEntity::position_us(now)` and notifies the view if a new frame is ready.
    pub fn poll_vsync_now(&mut self, cx: &mut Context<Self>) -> bool {
        if self.released {
            return false;
        }
        let now = Instant::now();
        let (pts_us, playing) = if let Some(media) = cx.try_global::<MediaSessionHandle>() {
            let m = media.0.read(cx);
            (m.position_us(now), m.is_playing() || self.playing)
        } else {
            (self.pts_ms.saturating_mul(1000), self.playing)
        };
        let ready = self
            .active_source(cx)
            .is_some_and(|source| source.poll_vsync(now, pts_us, playing));
        if ready {
            cx.notify();
        }
        ready
    }

    /// Drives a vsync poll through [`VideoFrameSource::poll_vsync`] from `window.on_next_frame`
    /// while playing (no sleep timer).
    pub fn schedule_vsync_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vsync_scheduled || self.released || !self.playing {
            return;
        }
        self.vsync_scheduled = true;
        let weak = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let Some(entity) = weak.upgrade() else {
                return;
            };
            entity.update(cx, |view, cx| {
                view.vsync_scheduled = false;
                if view.released {
                    return;
                }
                let _ = view.poll_vsync_now(cx);
                if view.playing {
                    view.schedule_vsync_tick(window, cx);
                }
            });
        });
    }

    /// Snaps the Video panel to eliminate bars when `#1672` snap is enabled and a video is open.
    pub fn apply_snap_if_enabled(
        &mut self,
        stage_size: FitSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.scroll_settings.snap_enabled() {
            return false;
        }
        let Some(meta) = self.active_meta(cx) else {
            return false;
        };
        let Some(aspect) = meta.fit_aspect_height_over_width(self.aspect_choice.override_ratio())
        else {
            return false;
        };
        if has_no_bars(stage_size, aspect) {
            return false;
        }
        let Some(sink) = self.active_resize_sink(cx) else {
            return false;
        };
        let Some(ctx) = sink.resize_context(PANEL_VIDEO, window, cx) else {
            return false;
        };
        let target_panel = compute_snapped_panel_size(stage_size, aspect, ctx);
        sink.apply_panel_size(PANEL_VIDEO, target_panel, window, cx)
    }

    /// Injects a [`VideoPointerEvent`] into `VideoOverlayRegistry` against the current
    /// [`VideoViewport`]; also used directly by N5's headless `overlay_drag` benchmarks.
    pub fn inject_pointer(
        &mut self,
        event: VideoPointerEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> VideoOverlayOutcome {
        self.stage.borrow_mut().last_pointer = event.position;
        let viewport = self.viewport();
        let outcome = if cx.has_global::<VideoOverlayRegistry>() {
            cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                reg.dispatch_pointer(&event, &viewport, window, cx)
            })
        } else {
            VideoOverlayOutcome::Ignored
        };
        if outcome.needs_repaint() {
            cx.notify();
        }
        outcome
    }

    /// Injects a scroll wheel action at `position` with `modifiers` and `(notches_x, notches_y)`.
    /// Yields to `VideoOverlayRegistry::takes_wheel` first, then applies `#1672` resize/zoom/pan.
    pub fn handle_wheel_notches(
        &mut self,
        position: Point2D,
        modifiers: Modifiers,
        notches_x: f64,
        notches_y: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let viewport = self.viewport();
        if let Some(reg) = cx.try_global::<VideoOverlayRegistry>()
            && reg.takes_wheel(&viewport, position, modifiers)
        {
            return false;
        }

        let Some(meta) = self.active_meta(cx) else {
            return false;
        };

        let action = self.scroll_settings.action_for_modifiers(modifiers);
        let notches = if notches_y != 0.0 {
            notches_y
        } else {
            notches_x
        };
        if !notches.is_finite() || notches == 0.0 {
            return false;
        }

        match action {
            ScrollAction::ResizeBox | ScrollAction::ResizeBoxReversed => {
                let signed = if action == ScrollAction::ResizeBox {
                    notches
                } else {
                    -notches
                };
                let Some(aspect) =
                    meta.fit_aspect_height_over_width(self.aspect_choice.override_ratio())
                else {
                    return false;
                };
                let Some(sink) = self.active_resize_sink(cx) else {
                    return false;
                };
                let Some(ctx) = sink.resize_context(PANEL_VIDEO, window, cx) else {
                    return false;
                };
                let displayed = if viewport.image_rect.is_valid() {
                    FitSize {
                        width: viewport.image_rect.width.round().max(1.0) as i32,
                        height: viewport.image_rect.height.round().max(1.0) as i32,
                    }
                } else {
                    FitSize {
                        width: meta.width.max(1),
                        height: meta.height.max(1),
                    }
                };
                let target_panel = compute_wheel_panel_size(displayed, aspect, signed, ctx);
                let applied = sink.apply_panel_size(PANEL_VIDEO, target_panel, window, cx);
                if applied {
                    self.stage.borrow_mut().suppress_next_snap = !ctx.floating;
                    cx.notify();
                }
                applied
            }
            ScrollAction::Zoom | ScrollAction::ZoomReversed => {
                let signed = if action == ScrollAction::Zoom {
                    notches
                } else {
                    -notches
                };
                let next_zoom = if self.scroll_settings.model == ZoomModel::Aegisub35 {
                    self.zoom + 0.125 * signed
                } else {
                    f64::from(wheel_zoom_percent(self.zoom as f32, signed.round() as i32))
                };
                self.set_zoom(next_zoom, cx);
                true
            }
            ScrollAction::Pan => {
                let step = if self.scroll_settings.model == ZoomModel::Aegisub35 {
                    5.0
                } else {
                    20.0
                };
                self.set_pan(
                    Point2D::new(self.pan.x + step * notches_x, self.pan.y + step * notches_y),
                    cx,
                );
                true
            }
            ScrollAction::PanSwapped => {
                let step = if self.scroll_settings.model == ZoomModel::Aegisub35 {
                    5.0
                } else {
                    20.0
                };
                self.set_pan(
                    Point2D::new(self.pan.x + step * notches_y, self.pan.y + step * notches_x),
                    cx,
                );
                true
            }
            ScrollAction::Nothing => {
                if self.scroll_settings.model == ZoomModel::Legacy
                    && !modifiers.control
                    && !modifiers.shift
                {
                    let next_zoom =
                        f64::from(wheel_zoom_percent(self.zoom as f32, notches.round() as i32));
                    self.set_zoom(next_zoom, cx);
                    return true;
                }
                false
            }
        }
    }

    fn handle_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_active_video_panel(&cx.entity(), cx);
        window.focus(&self.focus_handle, cx);
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        let kind = if ev.click_count >= 2 {
            VideoPointerKind::DoubleClick
        } else {
            VideoPointerKind::Down
        };
        let outcome = self.inject_pointer(
            VideoPointerEvent {
                kind,
                position: pos,
                button: Some(ev.button),
                modifiers: ev.modifiers,
            },
            window,
            cx,
        );
        if outcome.is_consumed() {
            self.stage_grab = true;
            cx.notify();
            return;
        }
        if ev.button == MouseButton::Middle {
            self.middle_drag_anchor = Some(pos);
            self.middle_drag_moved = false;
        } else if ev.button == MouseButton::Left && self.pause_on_click && ev.click_count == 1 {
            self.toggle_play_pause(window, cx);
        }
    }

    fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fullscreen && !self.fullscreen_bar_awake {
            self.fullscreen_bar_awake = true;
            cx.notify();
        }
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        if let Some(anchor) = self.middle_drag_anchor {
            let dx = pos.x - anchor.x;
            let dy = pos.y - anchor.y;
            if dx.abs() > 0.5 || dy.abs() > 0.5 {
                self.middle_drag_moved = true;
            }
            self.middle_drag_anchor = Some(pos);
            self.set_pan(Point2D::new(self.pan.x + dx, self.pan.y + dy), cx);
            return;
        }
        let _ = self.inject_pointer(
            VideoPointerEvent {
                kind: VideoPointerKind::Move,
                position: pos,
                button: ev.pressed_button,
                modifiers: ev.modifiers,
            },
            window,
            cx,
        );
    }

    fn handle_mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.stage_grab = false;
        if ev.button == MouseButton::Middle
            && self.middle_drag_anchor.take().is_some()
            && self.middle_drag_moved
        {
            self.middle_drag_moved = false;
            return;
        }
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        let outcome = self.inject_pointer(
            VideoPointerEvent {
                kind: VideoPointerKind::Up,
                position: pos,
                button: Some(ev.button),
                modifiers: ev.modifiers,
            },
            window,
            cx,
        );
        if ev.button == MouseButton::Right && !outcome.is_consumed() {
            self.show_context_menu_at(ev.position, window, cx);
        }
    }

    /// Opens the Video menu in the window's shared context-menu host.
    pub fn show_context_menu_at(
        &mut self,
        anchor: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_meta(cx).is_none() {
            return;
        }
        self.context_menu_open = true;
        let model = self.context_menu_model(cx);
        let items = video_panel_menu(&model, self.i18n.read(cx).runtime());
        let weak = cx.entity().downgrade();
        let spec = hikari_shell::ContextMenuSpec::new(anchor, items).on_activate(
            move |id, _args, window, cx| {
                weak.update(cx, |video, cx| {
                    video.context_menu_open = false;
                    video.execute_video_action(id, Some(window), cx)
                })
                .unwrap_or(false)
            },
        );
        hikari_shell::show_context_menu(window, cx, spec);
    }

    fn release_grab(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage_grab {
            self.handle_mouse_up(ev, window, cx);
        }
    }

    fn handle_hover(&mut self, hovered: &bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stage_hovered = *hovered;
        if !hovered && !self.stage_grab {
            let pos = self.stage.borrow().last_pointer;
            let _ = self.inject_pointer(
                VideoPointerEvent {
                    kind: VideoPointerKind::Leave,
                    position: pos,
                    button: None,
                    modifiers: Modifiers::default(),
                },
                window,
                cx,
            );
        }
    }

    fn handle_scroll_wheel(
        &mut self,
        ev: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        let (nx, ny) = match ev.delta {
            ScrollDelta::Lines(delta) => (f64::from(delta.x), f64::from(delta.y)),
            ScrollDelta::Pixels(delta) => (f64::from(delta.x) / 40.0, f64::from(delta.y) / 40.0),
        };
        let _ = self.handle_wheel_notches(pos, ev.modifiers, nx, ny, window, cx);
    }

    pub fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_active_video_panel(&cx.entity(), cx);
        let viewport = self.viewport();
        if cx.has_global::<VideoOverlayRegistry>() {
            let outcome = cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                reg.dispatch_key_down(ev, &viewport, window, cx)
            });
            if outcome.is_consumed() {
                if outcome.needs_repaint() {
                    cx.notify();
                }
                cx.stop_propagation();
                return;
            }
        }
        if ev.keystroke.key == "menu" || (ev.keystroke.key == "f10" && ev.keystroke.modifiers.shift)
        {
            let p = self.stage.borrow().last_pointer;
            let anchor = gpui::point(gpui::px(p.x as f32), gpui::px(p.y as f32));
            self.show_context_menu_at(anchor, window, cx);
            cx.stop_propagation();
            return;
        }
        let allow_numpad = cx
            .try_global::<ShellPreferences>()
            .is_some_and(|prefs| prefs.allow_numpad_hotkeys);
        let resolved = if let Some(local) = self.local_keymap.as_ref() {
            local
                .resolve_keystroke(HotkeyWindow::Video, &ev.keystroke, false, allow_numpad)
                .map(str::to_owned)
        } else if let Some(keymap_handle) = cx.try_global::<KeymapHandle>() {
            keymap_handle
                .0
                .read(cx)
                .resolve_keystroke(HotkeyWindow::Video, &ev.keystroke, false, allow_numpad)
                .map(str::to_owned)
        } else {
            Keymap::with_defaults()
                .resolve_keystroke(HotkeyWindow::Video, &ev.keystroke, false, allow_numpad)
                .map(str::to_owned)
        };
        if let Some(action) = resolved
            && self.execute_video_action(&action, Some(window), cx)
        {
            cx.stop_propagation();
            return;
        }
        if ev.keystroke.key.as_str() == "escape" && self.fullscreen {
            self.exit_fullscreen_in_window(Some(window), cx);
        }
    }

    pub fn handle_key_up(&mut self, ev: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = self.viewport();
        if cx.has_global::<VideoOverlayRegistry>() {
            let outcome = cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                reg.dispatch_key_up(ev, &viewport, window, cx)
            });
            if outcome.needs_repaint() {
                cx.notify();
            }
        }
    }

    fn t(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn t1(&self, id: &str, arg1: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        let mut out = String::new();
        if self.i18n.read(cx).format_into(id, &args, &mut out) {
            SharedString::from(out)
        } else {
            self.t(id, cx)
        }
    }

    fn t2(&self, id: &str, arg1: &str, arg2: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        args.set("arg2", arg2);
        let mut out = String::new();
        if self.i18n.read(cx).format_into(id, &args, &mut out) {
            SharedString::from(out)
        } else {
            self.t(id, cx)
        }
    }

    fn zoom_label(&self, cx: &App) -> SharedString {
        match self.zoom_preset {
            ZoomPreset::Fit => self.t("video-fit", cx),
            ZoomPreset::Percent50 => self.t("video-50", cx),
            ZoomPreset::Percent100 => self.t("video-100", cx),
            ZoomPreset::Percent200 => self.t("video-200", cx),
            ZoomPreset::Custom(z) => {
                let pct = (z * 100.0).round() as i32;
                self.t1("video-text-19116db0", &pct.to_string(), cx)
            }
        }
    }
}

impl BasePanel for VideoPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_VIDEO
    }

    fn dump(&self, _cx: &App) -> PanelState {
        let mut state = PanelState::new(PANEL_VIDEO);
        state.info = PanelInfo::panel(json!({
            "zoom": self.zoom,
            "fullscreen": self.fullscreen,
            "fullscreen_mode": self.fullscreen_mode as i64,
            "matrix": self.matrix_choice.code(),
        }));
        state
    }
}

impl Panel for VideoPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.t("options-video", cx)
    }
}

impl Render for VideoPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending_stage = self.stage.borrow_mut().pending_snap_stage.take();
        if let Some(pending_stage) = pending_stage {
            let _ = self.apply_snap_if_enabled(pending_stage, window, cx);
        }

        if self.tool_chrome.is_none() {
            self.tool_chrome = VideoToolChromeFactory::build(cx);
        }
        let tool_chrome = self.tool_chrome.clone();

        let theme = active_theme(cx);
        let roles = theme.roles;
        let panel_bg = colour_to_rgba(roles.panel());
        let control_bg = colour_to_rgba(roles.control());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let matte = colour_to_rgba(roles.background());

        let source = self.active_source(cx);
        let meta = source.as_ref().and_then(|s| s.metadata());
        let video_frame = source.as_ref().and_then(|s| s.current_video_frame());
        let subtitle_frame = source.as_ref().and_then(|s| s.current_subtitle_overlay());
        let frame_count = meta.as_ref().map_or(0, |m| m.frame_count.max(0));
        let has_video = meta.is_some();

        let zoom_text = self.zoom_label(cx);
        let aspect_code = self.aspect_choice.code();
        let aspect_text = self.t1("video-aspect-ratio-017109bc", &aspect_code, cx);
        let matrix_text = self.t("video-colour-matrix", cx);
        let fs_text = if self.fullscreen {
            self.t("video-full-screen-on", cx)
        } else {
            self.t("video-full-screen", cx)
        };
        let play_text = if self.playing {
            self.t("video-pause", cx)
        } else {
            self.t("video-play", cx)
        };
        let stop_text = self.t("video-stop", cx);
        let prev_text = self.t("video-previous-frame", cx);
        let next_text = self.t("video-next-frame", cx);
        let seek_label = self.t("video-seek-bar", cx);
        let vol_label = self.t("video-volume", cx);
        let no_video_text = self.t("video-no-video-open", cx);
        let frame_text = self.t2(
            "video-frame-of-9ef0ff38",
            &self.current_frame.to_string(),
            &frame_count.to_string(),
            cx,
        );
        let seek_ratio = if frame_count > 1 {
            (self.current_frame as f32 / (frame_count - 1) as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let vol_pct = (self.volume * 100.0).round() as i32;
        let vol_text = self.t1("video-text-19116db0", &vol_pct.to_string(), cx);

        let top_bar = div()
            .h(px(CHROME_TOP_HEIGHT as f32))
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .bg(panel_bg)
            .border_b_1()
            .border_color(border)
            .text_color(text)
            .child(
                div()
                    .id("video-zoom-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(zoom_text.clone())
                    .child(zoom_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _window, cx| {
                            let next = this.zoom_preset.cycle_next();
                            this.set_zoom_preset(next, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id("video-aspect-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(aspect_text.clone())
                    .child(aspect_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if !this.trigger_button_gesture(
                                "VIDEO_ASPECT_RATIO",
                                ev.modifiers,
                                ev.position,
                                window,
                                cx,
                            ) {
                                let next = this.aspect_choice.cycle_next();
                                this.set_aspect_choice(next, cx);
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .id("video-matrix-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(matrix_text.clone())
                    .child(matrix_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _window, cx| {
                            let next = this.matrix_choice.next();
                            this.set_matrix_choice(next, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .id("video-fullscreen-btn")
                    .ml_auto()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(if self.fullscreen { accent } else { control_bg })
                    .text_color(if self.fullscreen { on_accent } else { text })
                    .cursor_pointer()
                    .a11y_button(fs_text.clone())
                    .child(fs_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if !this.trigger_button_gesture(
                                "VIDEO_FULL_SCREEN",
                                ev.modifiers,
                                ev.position,
                                window,
                                cx,
                            ) {
                                this.toggle_fullscreen_in_window(Some(window), cx);
                            }
                        }),
                    ),
            );

        let fs_bar_shown = self.fullscreen_bar_shown();
        let fs_bar_over = self.fullscreen_bar_over_video();
        let fs_hide_pointer = self.fullscreen_pointer_hidden();
        let show_render_cost = self.render_cost.is_visible() && self.fullscreen_overlays_shown();

        let stage_el = VideoStageElement::new(StagePaintInput {
            shared: Rc::clone(&self.stage),
            matte,
            meta,
            aspect_override: self.aspect_choice.override_ratio(),
            script_size: self.script_size,
            zoom: self.zoom,
            pan: self.pan,
            frame: has_video.then_some(self.current_frame),
            pts_ms: self.pts_ms,
            video_frame,
            subtitle_frame,
            source,
            force_hide_cursor: fs_hide_pointer,
        });

        let mut stage_wrap = div()
            .id("video-stage-host")
            .relative()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::handle_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release_grab))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::release_grab))
            .on_hover(cx.listener(Self::handle_hover))
            .on_scroll(cx.listener(Self::handle_scroll_wheel))
            .child(stage_el);
        if self.stage_grab {
            let view = cx.entity().downgrade();
            stage_wrap = stage_wrap.child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble {
                                let _ = view.update(cx, |v, cx| {
                                    if !v.stage_hovered {
                                        v.handle_mouse_move(ev, window, cx);
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            );
        }

        if !has_video {
            stage_wrap = stage_wrap.child(
                div()
                    .absolute()
                    .inset_0()
                    .child(EmptyStateView::new(no_video_text).with_icon("open-video")),
            );
        }
        if let Some(chrome) = &tool_chrome
            && has_video
        {
            stage_wrap = stage_wrap.child(chrome.stage.clone());
        }
        if show_render_cost {
            let hud_text = SharedString::from(self.render_cost_text(cx));
            stage_wrap = stage_wrap.child(
                div()
                    .id("video-render-cost-hud")
                    .absolute()
                    .top(px(8.0))
                    .left(px(8.0))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(panel_bg)
                    .border_1()
                    .border_color(border)
                    .text_color(text)
                    .child(hud_text),
            );
        }

        let bottom_bar = div()
            .id("video-bottom-bar")
            .h(px(CHROME_BOTTOM_HEIGHT as f32))
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .bg(panel_bg)
            .border_t_1()
            .border_color(border)
            .text_color(text)
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                this.set_fullscreen_pointer_over_bar(*hovered, cx);
            }))
            .child(
                div()
                    .id("video-play-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(accent)
                    .text_color(on_accent)
                    .cursor_pointer()
                    .a11y_button(play_text.clone())
                    .child(play_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if !this.trigger_button_gesture(
                                "VIDEO_PLAY_PAUSE",
                                ev.modifiers,
                                ev.position,
                                window,
                                cx,
                            ) {
                                this.toggle_play_pause(window, cx);
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .id("video-stop-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(stop_text.clone())
                    .child(stop_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if !this.trigger_button_gesture(
                                "VIDEO_STOP",
                                ev.modifiers,
                                ev.position,
                                window,
                                cx,
                            ) {
                                this.stop_playback(cx);
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .id("video-prev-frame-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(prev_text.clone())
                    .child(prev_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if !this.trigger_button_gesture(
                                "GLOBAL_PREVIOUS_FRAME",
                                ev.modifiers,
                                ev.position,
                                window,
                                cx,
                            ) {
                                this.step_frame(-1, cx);
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .id("video-next-frame-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(next_text.clone())
                    .child(next_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if !this.trigger_button_gesture(
                                "GLOBAL_NEXT_FRAME",
                                ev.modifiers,
                                ev.position,
                                window,
                                cx,
                            ) {
                                this.step_frame(1, cx);
                            }
                        }),
                    ),
            )
            .child(if self.show_progress_bar {
                div()
                    .id("video-seek-bar")
                    .flex_1()
                    .h(px(8.0))
                    .rounded_sm()
                    .bg(control_bg)
                    .role(gpui::accesskit::Role::Slider)
                    .aria_label(seek_label)
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(seek_ratio))
                            .rounded_sm()
                            .bg(accent),
                    )
            } else {
                div().id("video-seek-bar-spacer").flex_1()
            })
            .child(div().text_color(muted).child(frame_text))
            .children(tool_chrome.as_ref().map(|c| c.readout.clone()))
            .child(
                div()
                    .id("video-volume-btn")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(control_bg)
                    .cursor_pointer()
                    .a11y_button(vol_label)
                    .child(vol_text)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev, _window, cx| {
                            let next = if this.volume > 0.0 { 0.0 } else { 1.0 };
                            this.set_volume(next, cx);
                        }),
                    ),
            );

        let mut panel = div()
            .id("video-panel")
            .key_context(hikari_shell::VIDEO_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(panel_bg)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up));

        if !self.fullscreen {
            panel = panel.child(top_bar);
            match tool_chrome {
                Some(chrome) => {
                    panel = panel
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .flex()
                                .flex_row()
                                .child(chrome.rail)
                                .child(stage_wrap),
                        )
                        .child(chrome.bar);
                }
                None => panel = panel.child(stage_wrap),
            }
            panel = panel.child(bottom_bar);
        } else if let Some(ts) = tool_chrome
            .map(|c| c.typesetting)
            .filter(|_| self.typesetting_fullscreen())
        {
            let split = || div().flex_shrink_0().bg(border);
            let viewport = window.viewport_size();
            panel = panel.child(gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(gpui::point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .id("video-fullscreen-typesetting")
                            .occlude()
                            .w(viewport.width)
                            .h(viewport.height)
                            .flex()
                            .flex_col()
                            .bg(panel_bg)
                            .child(ts.top)
                            .child(split().h(px(1.0)).w_full())
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .child(ts.rail)
                                    .child(split().w(px(1.0)).h_full())
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .h_full()
                                            .flex()
                                            .flex_col()
                                            .child(stage_wrap.min_h_0())
                                            .child(split().h(px(1.0)).w_full())
                                            .child(ts.line_box),
                                    )
                                    .child(split().w(px(1.0)).h_full())
                                    .child(ts.inspector),
                            )
                            .child(split().h(px(1.0)).w_full())
                            .child(ts.status),
                    ),
            ));
        } else if fs_bar_shown && fs_bar_over {
            stage_wrap = stage_wrap.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .child(bottom_bar),
            );
            panel = panel.child(stage_wrap);
        } else if fs_bar_shown {
            panel = panel.child(stage_wrap).child(bottom_bar);
        } else {
            panel = panel.child(stage_wrap);
        }
        panel
    }
}

/// Lazy [`PanelRegistration`] for the core Video panel (`PANEL_VIDEO`).
pub struct VideoPanelRegistration;

impl PanelRegistration for VideoPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::core_panel(PANEL_VIDEO, "options-video");
        desc.preferred_placement = DockPlacement::Left;
        desc.minimum_body_hint = size(px(240.0), px(180.0));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let title = SharedString::from(i18n.read(cx).get("options-video").into_owned());
        let mut meta = DockPanelMeta::core_panel(PANEL_VIDEO, title);
        meta.min_size = size(px(240.0), px(180.0));
        meta.preferred_placement = DockPlacement::Left;
        let i18n = i18n.clone();
        let entity = cx.new(|cx| VideoPanelView::new(i18n, cx));
        DockPanelEntry::new(meta, entity)
    }
}

/// Registers [`VideoPanelRegistration`] in [`PanelRegistrationStore`].
pub fn register_video_panel(cx: &mut App) {
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(VideoPanelRegistration);
        });
    }
    cx.set_global(VideoFullscreenControl {
        request: Rc::new(|request, window, cx| {
            let view = active_video_panel(cx)?;
            Some(view.update(cx, |v, cx| v.apply_fullscreen_request(request, window, cx)))
        }),
        state: Rc::new(|cx| Some(active_video_panel(cx)?.read(cx).fullscreen_state(cx))),
    });
}

/// Convenience helper returning the Fluent message ID for a [`ScrollAction`] option.
pub const fn scroll_action_label_ftl(action: ScrollAction) -> Cow<'static, str> {
    Cow::Borrowed(match action {
        ScrollAction::Zoom => "options-zooms-the-video",
        ScrollAction::ZoomReversed => "options-zooms-the-video-reversed",
        ScrollAction::Pan => "options-pans-the-video",
        ScrollAction::PanSwapped => "options-pans-the-video-x-and",
        ScrollAction::Nothing => "options-does-nothing",
        ScrollAction::ResizeBox => "options-resizes-the-video-box",
        ScrollAction::ResizeBoxReversed => "options-resizes-the-video-box-reversed",
    })
}

fn is_visual_tool_command(action: &str) -> bool {
    action.starts_with("VIDEO_TOOL_")
        || action.starts_with("VIDEO_VECTOR_CLIP_")
        || action == "VIDEO_COPY_COORDS"
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
    use hikari_settings::{Defaults, SettingValue, ids};
    use hikari_shell::{
        I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, install_shell_globals,
    };
    use hikari_video::follow::{
        LineSelectionTrigger, MoveToActiveLine, PlayAfterSelection, VideoFollowPlaySpan,
    };
    use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition, FullscreenMode};
    use hikari_visual_tools::ZoomModel;

    use super::{VideoPanelView, ZoomPreset};
    use crate::source::{VideoFrameSource, VideoSourceMeta};

    struct RecordingSource {
        meta: VideoSourceMeta,
        seeks: Mutex<Vec<i64>>,
        volumes: Mutex<Vec<f32>>,
        play_toggles: Mutex<usize>,
    }

    impl RecordingSource {
        fn new() -> Self {
            let mut meta = VideoSourceMeta::dummy(1280, 720);
            meta.frame_count = 1_000;
            meta.fps = 25.0;
            Self {
                meta,
                seeks: Mutex::new(Vec::new()),
                volumes: Mutex::new(Vec::new()),
                play_toggles: Mutex::new(0),
            }
        }
    }

    impl VideoFrameSource for RecordingSource {
        fn metadata(&self) -> Option<VideoSourceMeta> {
            Some(self.meta.clone())
        }

        fn current_video_frame(&self) -> Option<Arc<gpui::VideoFrameData>> {
            None
        }

        fn current_subtitle_overlay(&self) -> Option<Arc<gpui::VideoFrameData>> {
            None
        }

        fn on_seek_requested(&self, frame: i64) {
            self.seeks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(frame);
        }

        fn on_play_pause_requested(&self) {
            *self.play_toggles.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        }

        fn on_volume_changed(&self, volume: f32) {
            self.volumes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(volume);
        }
    }

    fn setup_video_panel_window(
        cx: &mut TestAppContext,
    ) -> (
        Entity<SettingsEntity>,
        Entity<VideoPanelView>,
        &mut VisualTestContext,
    ) {
        let (settings, i18n) = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings.clone()));
            cx.set_global(I18nHandle(i18n.clone()));
            (settings, i18n)
        });
        let (view, vcx) = cx.add_window_view(|_window, cx| VideoPanelView::new(i18n, cx));
        (settings, view, vcx)
    }

    #[gpui::test]
    fn fullscreen_settings_apply_live_and_on_entry(cx: &mut TestAppContext) {
        let (settings, view, vcx) = setup_video_panel_window(cx);

        settings.update(vcx, |s, cx| {
            s.set(ids::VIDEO_FULLSCREEN_OPENS_IN, SettingValue::Int(1), cx)
                .unwrap();
        });
        view.update(vcx, |v, cx| {
            let _ = v.toggle_render_cost(cx);
            v.toggle_fullscreen(cx);
            v.set_playing(true, None, cx);
            v.set_fullscreen_bar_awake(false, cx);
        });
        vcx.run_until_parked();

        view.read_with(vcx, |v, _| {
            assert!(v.is_fullscreen());
            assert_eq!(v.fullscreen_mode(), FullscreenMode::Typesetting);
            assert!(!v.fullscreen_bar_shown());
            assert!(!v.fullscreen_pointer_hidden());
            assert!(v.fullscreen_overlays_shown());
            assert!(!v.paint_stats().cursor_hidden);
        });

        settings.update(vcx, |s, cx| {
            s.set(ids::VIDEO_FULLSCREEN_BAR, SettingValue::Int(1), cx)
                .unwrap();
            s.set(ids::VIDEO_FULLSCREEN_BAR_POSITION, SettingValue::Int(1), cx)
                .unwrap();
            s.set(
                ids::VIDEO_FULLSCREEN_HIDE_POINTER,
                SettingValue::Bool(false),
                cx,
            )
            .unwrap();
            s.set(
                ids::VIDEO_FULLSCREEN_OVERLAYS,
                SettingValue::Bool(false),
                cx,
            )
            .unwrap();
            s.set(ids::VIDEO_FULLSCREEN_OPENS_IN, SettingValue::Int(0), cx)
                .unwrap();
        });
        vcx.run_until_parked();

        view.read_with(vcx, |v, _| {
            assert_eq!(v.fullscreen_settings().bar_mode, FullscreenBarMode::Always);
            assert_eq!(
                v.fullscreen_settings().bar_position,
                FullscreenBarPosition::Over
            );
            assert!(v.fullscreen_bar_shown());
            assert!(v.fullscreen_bar_over_video());
            assert!(!v.fullscreen_strip_reserved());
            assert!(!v.fullscreen_pointer_hidden());
            assert!(!v.fullscreen_overlays_shown());
            assert!(!v.paint_stats().cursor_hidden);
            assert_eq!(v.fullscreen_mode(), FullscreenMode::Typesetting);
        });

        view.update(vcx, |v, cx| {
            v.toggle_fullscreen(cx);
            v.toggle_fullscreen(cx);
        });
        view.read_with(vcx, |v, _| {
            assert_eq!(v.fullscreen_mode(), FullscreenMode::Simple);
        });
    }

    #[gpui::test]
    fn view_follow_and_open_settings_apply_live_and_forward_source_events(cx: &mut TestAppContext) {
        let (settings, view, vcx) = setup_video_panel_window(cx);
        let source = Arc::new(RecordingSource::new());
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as Arc<dyn VideoFrameSource>), cx);
        });

        settings.update(vcx, |s, cx| {
            s.set(ids::VIDEO_ZOOM_PERCENT, SettingValue::Int(200), cx)
                .unwrap();
            s.set(ids::VIDEO_PAUSE_ON_CLICK, SettingValue::Bool(true), cx)
                .unwrap();
            s.set(ids::VIDEO_VOLUME, SettingValue::Int(40), cx).unwrap();
            s.set(ids::VIDEO_ZOOM_MODEL, SettingValue::Int(1), cx)
                .unwrap();
            s.set(ids::VIDEO_MOVE_TO_ACTIVE_LINE, SettingValue::Int(1), cx)
                .unwrap();
            s.set(ids::VIDEO_PLAY_AFTER_SELECTION, SettingValue::Int(3), cx)
                .unwrap();
            s.set(ids::VIDEO_OPEN_AT_ACTIVE_LINE, SettingValue::Bool(true), cx)
                .unwrap();
            s.set(
                ids::VIDEO_FULL_SCREEN_ON_START,
                SettingValue::Bool(true),
                cx,
            )
            .unwrap();
        });
        vcx.run_until_parked();

        view.read_with(vcx, |v, _| {
            assert_eq!(v.zoom_preset(), ZoomPreset::Percent200);
            assert!((v.zoom() - 2.0).abs() < 1e-6);
            assert!(v.pause_on_click());
            assert!((v.volume() - 0.4).abs() < 1e-6);
            assert_eq!(v.scroll_settings().model, ZoomModel::Legacy);
            assert_eq!(
                v.follow_policy().move_to_active_line,
                MoveToActiveLine::EveryLineChange
            );
            assert_eq!(
                v.follow_policy().play_after_selection,
                PlayAfterSelection::VideoAndAudioToNextLineStart
            );
        });
        assert_eq!(
            source
                .volumes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_slice(),
            &[0.4]
        );

        view.update(vcx, |v, cx| {
            assert!(v.apply_open_at_active_line(Some(2_000), cx));
            assert_eq!(v.current_frame(), 50);

            let decision = v.on_active_line_changed(
                LineSelectionTrigger::Keyboard,
                4_000,
                5_000,
                Some(6_400),
                None,
                cx,
            );
            assert_eq!(decision.seek_ms, Some(4_000));
            assert_eq!(
                decision.play_span,
                Some(VideoFollowPlaySpan::VideoAndAudio {
                    start_ms: 4_000,
                    end_ms: 6_400,
                })
            );
            assert_eq!(v.current_frame(), 100);
            assert!(v.is_playing());
            assert!(v.open_video_from_context_menu(None, cx));
            assert!(v.is_fullscreen());
        });
        assert_eq!(
            source
                .seeks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_slice(),
            &[50, 100]
        );
        assert_eq!(
            *source
                .play_toggles
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            1
        );

        settings.update(vcx, |s, cx| {
            s.set(ids::VIDEO_PLAYBACK_PLAYER, SettingValue::Int(1), cx)
                .unwrap();
            s.set(
                ids::VIDEO_SUBTITLE_PROVIDER,
                SettingValue::Text("vsfiltermod".to_owned()),
                cx,
            )
            .unwrap();
            s.set(
                ids::VIDEO_DONT_ASK_FOR_BAD_RESOLUTION,
                SettingValue::Bool(true),
                cx,
            )
            .unwrap();
            s.set(
                ids::VIDEO_UNTAGGED_MATRIX_WARNING,
                SettingValue::Bool(false),
                cx,
            )
            .unwrap();
            s.set(ids::VIDEO_HDR_WARNING, SettingValue::Bool(false), cx)
                .unwrap();
            s.set(ids::VIDEO_MISSING_MATRIX, SettingValue::Int(2), cx)
                .unwrap();
            s.set(ids::VIDEO_MATRIX_MISMATCH, SettingValue::Int(0), cx)
                .unwrap();
            s.set(ids::VIDEO_MISSING_LAYOUT_RES, SettingValue::Int(2), cx)
                .unwrap();
            s.set(ids::VIDEO_LAYOUT_RES_MISMATCH, SettingValue::Int(0), cx)
                .unwrap();
        });
        vcx.run_until_parked();

        view.update(vcx, |v, cx| {
            let (backend1, provider1) = v.resolve_active_backends(cx);
            let (backend2, provider2) = v.resolve_active_backends(cx);
            assert_eq!(backend1, super::PlaybackPlayerBackend::Ffms2);
            assert_eq!(backend2, super::PlaybackPlayerBackend::Ffms2);
            assert_eq!(provider1, "libass");
            assert_eq!(provider2, "libass");
            assert_eq!(v.backend_fallback_logs().len(), 2);

            let policy =
                super::video_open_policy_from_settings(cx.global::<SettingsHandle>().0.read(cx));
            assert!(policy.dont_ask_for_bad_resolution);
            assert!(!policy.untagged_matrix_warning);
            assert!(!policy.hdr_warning);
            assert_eq!(
                policy.missing_matrix,
                hikari_video::properties::VideoPropertyAction::Set
            );
            assert_eq!(
                policy.matrix_mismatch,
                hikari_video::properties::VideoPropertyAction::Ignore
            );
            assert_eq!(
                policy.missing_layout_res,
                hikari_video::properties::VideoPropertyAction::Set
            );
            assert_eq!(
                policy.layout_res_mismatch,
                hikari_video::properties::LayoutResMismatch::Never
            );

            assert!(v.progress_bar_visible());
            assert!(!v.render_cost_overlay().is_visible());
            assert_eq!(v.align_tolerance(cx), 20);
            assert_eq!(v.set_align_tolerance(140, cx), 100);
            assert_eq!(v.align_tolerance(cx), 100);
            v.set_progress_bar_visible(false, cx);
            assert!(v.toggle_render_cost(cx));
        });
        vcx.run_until_parked();

        settings.read_with(vcx, |s, _| {
            assert!(!s.boolean(ids::VIDEO_PROGRESS_BAR, hikari_settings::WindowId(0)));
            assert!(s.boolean(ids::VIDEO_RENDER_COST, hikari_settings::WindowId(0)));
            assert_eq!(
                s.integer(ids::VIDEO_ALIGN_TOLERANCE, hikari_settings::WindowId(0)),
                100
            );
        });
        settings.update(vcx, |s, cx| {
            s.set(ids::VIDEO_PROGRESS_BAR, SettingValue::Bool(true), cx)
                .unwrap();
            s.set(ids::VIDEO_RENDER_COST, SettingValue::Bool(false), cx)
                .unwrap();
            s.set(ids::VIDEO_ALIGN_TOLERANCE, SettingValue::Int(12), cx)
                .unwrap();
        });
        vcx.run_until_parked();

        view.read_with(vcx, |v, cx| {
            assert!(v.progress_bar_visible());
            assert!(!v.render_cost_overlay().is_visible());
            assert_eq!(v.align_tolerance(cx), 12);
        });
    }
}
