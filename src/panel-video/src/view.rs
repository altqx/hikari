use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Bounds, Context, DispatchPhase,
    Div, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, Render, ScrollDelta, ScrollEvent, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, canvas, div, px,
    size,
};
use hikari_a11y::ControlA11yExt;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelInfo,
    PanelState,
};
use hikari_i18n::FluentArgs;
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::ProgressBar;
use hikari_shell::{
    CommandRegistry, EmptyStateView, HotkeyWindow, I18nEntity, Keymap, KeymapChanged, KeymapHandle,
    LocaleChanged, MediaSessionChanged, MediaSessionHandle, PanelDescriptor, PanelRegistration,
    PanelRegistrationStore, SettingsChanged, SettingsHandle, SharedSessionHandle, ShellPreferences,
    ShowFocusedContextMenu, VideoFullscreenControl, VideoFullscreenRequest, VideoFullscreenState,
    VideoOverlayOutcome, VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, VideoRequest,
    VideoToolChrome, VideoToolChromeFactory, WorkspaceHandle, active_theme, colour_to_rgba,
    note_window_panel, open_shortcut_gesture, run_timing_key,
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
use hikari_video::seek::SeekThrottle;
use hikari_video::selection::{LIBASS_PROVIDER, ordered_providers, resolve_provider};
use hikari_video::timing::VideoFollow;
use hikari_video::view_model::{
    video_volume_gain, video_volume_key_step, video_volume_wheel_step, wheel_zoom_percent,
};
use hikari_video_panel_fit::{Size as FitSize, has_no_bars};
use hikari_visual_tools::{ScrollAction, ZoomModel};
use serde_json::json;

use crate::commands::{active_video_panel, clear_active_video_panel, set_active_video_panel};
use crate::context_menu::{
    CapturedRgbaSnapshot, FULLSCREEN_BAR_MODE, FULLSCREEN_BAR_POSITION, FULLSCREEN_ON_MONITOR,
    FULLSCREEN_SETTINGS, VideoContextMenuInputs, VideoContextMenuModel, VideoFilterEntry,
    VideoSnapshotClipboardHandle, VideoSnapshotMode, build_video_context_menu,
    capture_video_snapshot, video_panel_menu,
};
use crate::fit::{
    VideoResizeSink, VideoResizeSinkHandle, VideoScrollSettings, compute_snapped_panel_size,
    compute_wheel_panel_size,
};
use crate::hud::{
    RenderCostOverlayState, RenderCostSample, TransportIconDescriptor, build_transport_icons,
    format_video_timecode,
};
use crate::source::{
    DummyVideoFrameSource, VideoFrameSource, VideoFrameSourceHandle, VideoMatrixChoice,
    VideoSourceMeta,
};
use crate::stage::{StagePaintInput, StagePaintStats, StageShared, VideoStageElement};
use crate::transport::{
    CONTROLS_SPACING, SEEK_SLIDER_HEIGHT, SliderBounds, TRANSPORT_MIN_HEIGHT, TransportPalette,
    VOLUME_SLIDER_WIDTH, icon, icon_button, slider, tool_separator,
};

mod fullscreen_strip;
mod fullscreen_window;
mod jump_to;
mod slider_values;

use jump_to::JumpToField;

pub use fullscreen_window::{
    FULLSCREEN_BAR_IDLE_MS, FullscreenLeave, VideoFullscreenLeaveFn, VideoFullscreenLeaveHandler,
    VideoFullscreenOpener, VideoFullscreenOpenerFn, VideoFullscreenRoot, VideoMonitors,
    install_video_fullscreen_leave_handler, install_video_fullscreen_opener, video_fullscreen_root,
};

/// Stable dock registration name for the core Video panel.
pub const PANEL_VIDEO: &str = "video";
/// gpui reports three lines for one notch of a mouse wheel.
const WHEEL_LINES_PER_NOTCH: f64 = 3.0;

const MIN_ZOOM: f64 = 0.125;
const MAX_ZOOM: f64 = 10.0;
const RECENT_FILES_SHOWN: usize = 20;
const PICTURE_POLL_INTERVAL: Duration = Duration::from_millis(8);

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

fn set_integer(id: &'static str, value: i64, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        settings.update(cx, |settings, cx| {
            let _ = settings.set(id, SettingValue::Int(value), cx);
        });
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

const VOLUME_MIN_STEPS: i32 = -86;

fn volume_steps_from_setting(value: i64) -> i32 {
    value.clamp(i64::from(VOLUME_MIN_STEPS), 0) as i32
}

fn volume_slider_ratio(steps: i32) -> f32 {
    (steps - VOLUME_MIN_STEPS) as f32 / -VOLUME_MIN_STEPS as f32
}

fn volume_steps_at_ratio(ratio: f32) -> i32 {
    (ratio.clamp(0.0, 1.0) * -VOLUME_MIN_STEPS as f32).round() as i32 + VOLUME_MIN_STEPS
}

/// Subtitle renderer names the app found at run time, beside the always-present `libass`.
#[derive(Clone, Debug, Default)]
pub struct InstalledSubtitleProviders(pub Vec<String>);

impl gpui::Global for InstalledSubtitleProviders {}

/// Resolves `video.subtitleProvider` against available providers, falling back to `libass` and
/// logging once per distinct missing provider name.
pub fn resolve_subtitle_provider(
    requested: &str,
    installed: &[String],
    last_missing_logged: &mut String,
) -> (String, Option<String>) {
    let names: Vec<&str> = installed.iter().map(String::as_str).collect();
    let available = ordered_providers(&names);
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

/// Texts of the association offer bar (qt-final `VideoController::setOffer`); an empty label hides
/// its button.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssociationOfferPrompt {
    pub text: String,
    pub associated_label: String,
    pub directory_label: String,
}

/// Command the offer bar dispatches with `{"answer": 0 | 1 | 2, "applyToAll": bool}`: load
/// associated, load from directory, or dismiss.
pub const ANSWER_ASSOCIATION_COMMAND: &str = "VIDEO_ANSWER_ASSOCIATION";

/// Command the indexing bar's Cancel button dispatches.
pub const CANCEL_VIDEO_OPEN_COMMAND: &str = "VIDEO_CANCEL_OPEN";

/// A video that is being opened; `fraction` is `None` until its size is known.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoIndexing {
    pub file_name: SharedString,
    pub fraction: Option<f32>,
}

/// Video view state written to a subtitle file's `[Aegisub Project Garbage]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectViewState {
    /// Shown width / height, including any aspect override.
    pub shown_aspect: f64,
    /// The video's own width / height.
    pub own_aspect: f64,
    /// Shown video pixels (logical) per source pixel.
    pub display_scale: f64,
    pub frame: i64,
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
    fullscreen_focus_handle: FocusHandle,
    main_window: Option<AnyWindowHandle>,
    fullscreen_window: Option<AnyWindowHandle>,
    fullscreen_idle_task: Option<Task<()>>,
    fullscreen_last_pointer: Option<Point<Pixels>>,
    i18n: Entity<I18nEntity>,
    stage: Rc<RefCell<StageShared>>,
    local_source: Option<Arc<dyn VideoFrameSource>>,
    local_resize_sink: Option<Arc<dyn VideoResizeSink>>,
    reported_min_body_width: Rc<Cell<f32>>,
    association_offer: Option<AssociationOfferPrompt>,
    indexing: Option<VideoIndexing>,
    unavailable: Option<&'static str>,
    offer_apply_to_all: bool,
    local_keymap: Option<Keymap>,
    scroll_settings: VideoScrollSettings,
    fullscreen_settings: FullscreenSettings,
    fullscreen_mode: FullscreenMode,
    fullscreen_bar_awake: bool,
    fullscreen_pointer_over_bar: bool,
    left_press_is_click: bool,
    pause_on_click: bool,
    show_progress_bar: bool,
    start_zoom_percent: i64,
    using_start_zoom: bool,
    stopped: bool,
    last_video_open_plan: VideoOpenPlan,
    logged_directshow_fallback: bool,
    last_missing_subtitle_provider: String,
    backend_fallback_logs: Vec<String>,
    zoom_preset: ZoomPreset,
    zoom: f64,
    pan: Point2D,
    aspect_choice: AspectChoice,
    matrix_choice: VideoMatrixChoice,
    fullscreen: bool,
    playing: bool,
    current_frame: i64,
    media_frame_seen: Option<i64>,
    media_playing_seen: Option<bool>,
    seek_settle: Option<Task<()>>,
    picture_wait: Option<Task<()>>,
    pts_ms: i64,
    volume: f32,
    volume_steps: i32,
    muted: bool,
    middle_drag_anchor: Option<Point2D>,
    stage_grab: bool,
    stage_hovered: bool,
    middle_drag_moved: bool,
    render_cost: RenderCostOverlayState,
    jump_to: JumpToField,
    zoom_menu_open: bool,
    zoom_mode: bool,
    zoom_menu_dismissed_at: Option<Point<Pixels>>,
    context_menu_open: bool,
    seek_bounds: SliderBounds,
    volume_bounds: SliderBounds,
    slider_drag: Option<SliderDrag>,
    play_until_ms: Option<i64>,
    loop_span_ms: Option<(i64, i64)>,
    undecodable_video: Option<String>,
    filters: Vec<VideoFilterEntry>,
    keyframes: Vec<i64>,
    fullscreen_monitor: Option<usize>,
    vsync_driver: Option<gpui::WindowId>,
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

fn top_bar(id: &'static str, pal: &TransportPalette) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .p(px(6.0))
        .bg(pal.panel)
        .border_1()
        .border_color(pal.line)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn bar_button(id: &'static str, label: SharedString, pal: &TransportPalette) -> Stateful<Div> {
    let (hover, pressed) = (pal.hover, pal.pressed);
    div()
        .id(id)
        .h(px(26.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(3.0))
        .border_1()
        .border_color(pal.line)
        .bg(pal.control)
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .child(label.clone())
        .a11y_button(label)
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
            initial_volume_steps,
            start_zoom_percent,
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
                volume_steps_from_setting(s.integer(ids::VIDEO_VOLUME, win)),
                s.integer(ids::VIDEO_ZOOM_PERCENT, win),
            )
        } else {
            (
                VideoScrollSettings::default(),
                FullscreenSettings::default(),
                false,
                true,
                false,
                0,
                0,
            )
        };
        let initial_zoom_preset = ZoomPreset::from_start_percent(start_zoom_percent);
        let initial_zoom = initial_zoom_preset.zoom_factor();
        let mut render_cost = RenderCostOverlayState::default();
        render_cost.set_visible(initial_render_cost_visible);

        if let Some(media_handle) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(
                &media_handle,
                |this, _, request: &VideoRequest, cx| {
                    this.carry_out(*request, cx);
                },
            ));
            subscriptions.push(cx.subscribe(
                &media_handle,
                |this, entity, event: &MediaSessionChanged, cx| {
                    let media = entity.read(cx);
                    if event.clock_changed {
                        this.playing = media.is_playing();
                    }
                    let clock_plays = media.is_playing();
                    let frame = media.current_frame();
                    let clock_ms = media.position_ms(Instant::now());
                    if frame != this.media_frame_seen {
                        this.media_frame_seen = frame;
                        this.media_playing_seen = None;
                        this.playing = event.clock_changed && clock_plays;
                        if let Some(frame) = frame {
                            this.current_frame = frame;
                            this.pts_ms = this.frame_pts_ms(frame, cx).unwrap_or(this.pts_ms);
                        }
                    }
                    if this.playing && clock_plays {
                        this.pts_ms = clock_ms;
                    } else if this.playing {
                        return;
                    } else if let Some(ms) = this.frame_pts_ms(this.current_frame, cx) {
                        this.pts_ms = ms;
                    }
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

        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&workspace, |_, _, cx| cx.notify()));
        }
        if let Some(shared) = cx.try_global::<SharedSessionHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&shared, |_, _, cx| cx.notify()));
        }

        subscriptions.push(cx.observe_self(|this, cx| {
            this.report_shown_frame(cx);
            this.await_picture(cx);
        }));

        let entity = cx.entity();
        let entity_id = entity.entity_id();
        if active_video_panel(cx).is_none() {
            set_active_video_panel(&entity, cx);
        }

        cx.on_release(move |this, cx| {
            this.teardown(cx);
            clear_active_video_panel(entity_id, cx);
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            fullscreen_focus_handle: cx.focus_handle(),
            main_window: None,
            fullscreen_window: None,
            fullscreen_idle_task: None,
            fullscreen_last_pointer: None,
            i18n,
            stage: Rc::new(RefCell::new(StageShared::default())),
            local_source: None,
            local_resize_sink: None,
            reported_min_body_width: Rc::default(),
            association_offer: None,
            indexing: None,
            unavailable: None,
            offer_apply_to_all: false,
            local_keymap: None,
            scroll_settings,
            fullscreen_settings,
            fullscreen_mode: FullscreenMode::Simple,
            fullscreen_bar_awake: true,
            fullscreen_pointer_over_bar: false,
            left_press_is_click: false,
            pause_on_click,
            show_progress_bar,
            start_zoom_percent,
            using_start_zoom: true,
            stopped: false,
            last_video_open_plan: VideoOpenPlan::default(),
            logged_directshow_fallback: false,
            last_missing_subtitle_provider: String::new(),
            backend_fallback_logs: Vec::new(),
            zoom_preset: initial_zoom_preset,
            zoom: initial_zoom,
            pan: Point2D::default(),
            aspect_choice: AspectChoice::Auto,
            matrix_choice: VideoMatrixChoice::Auto,
            fullscreen: false,
            playing: false,
            current_frame: 0,
            media_frame_seen: None,
            media_playing_seen: None,
            seek_settle: None,
            picture_wait: None,
            pts_ms: 0,
            volume: video_volume_gain(initial_volume_steps) as f32,
            volume_steps: initial_volume_steps,
            muted: false,
            middle_drag_anchor: None,
            stage_grab: false,
            stage_hovered: false,
            middle_drag_moved: false,
            render_cost,
            jump_to: JumpToField::default(),
            zoom_menu_open: false,
            zoom_mode: false,
            zoom_menu_dismissed_at: None,
            context_menu_open: false,
            seek_bounds: SliderBounds::default(),
            volume_bounds: SliderBounds::default(),
            slider_drag: None,
            play_until_ms: None,
            loop_span_ms: None,
            undecodable_video: None,
            filters: Vec::new(),
            keyframes: Vec::new(),
            fullscreen_monitor: None,
            vsync_driver: None,
            released: false,
            tool_chrome: None,
            _subscriptions: subscriptions,
        }
    }

    fn teardown(&mut self, cx: &mut App) {
        self.released = true;
        self.playing = false;
        self.vsync_driver = None;
        self.fullscreen_idle_task = None;
        if let Some(fs) = self.fullscreen_window.take() {
            cx.defer(move |cx| {
                let _ = fs.update(cx, |_, win, _| win.remove_window());
            });
        }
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
        self.volume_steps = volume_steps_from_setting(settings.integer(ids::VIDEO_VOLUME, win));
        self.volume = video_volume_gain(self.volume_steps) as f32;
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
        self.reported_min_body_width.set(0.0);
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
            menu_open: self.context_menu_open || self.zoom_menu_open || self.is_jump_to_open(),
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
        if awake {
            let changed = !self.fullscreen_bar_awake;
            self.fullscreen_bar_awake = true;
            self.restart_fullscreen_idle_timer(cx);
            if changed {
                cx.notify();
            }
        } else {
            self.fullscreen_idle_task = None;
            if self.fullscreen_bar_awake {
                self.fullscreen_bar_awake = false;
                cx.notify();
            }
        }
    }

    pub fn set_fullscreen_pointer_over_bar(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.fullscreen_pointer_over_bar == over {
            return;
        }
        self.fullscreen_pointer_over_bar = over;
        if !over && self.fullscreen {
            self.fullscreen_bar_awake = true;
            self.restart_fullscreen_idle_timer(cx);
        }
        cx.notify();
    }

    pub fn start_zoom_percent(&self) -> i64 {
        self.start_zoom_percent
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
        let (provider, provider_log) = resolve_subtitle_provider(
            &provider_setting,
            &cx.try_global::<InstalledSubtitleProviders>()
                .map(|p| p.0.clone())
                .unwrap_or_default(),
            &mut self.last_missing_subtitle_provider,
        );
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
        if self.zoom_menu_open {
            self.zoom_menu_open = false;
            if self.fullscreen {
                self.fullscreen_bar_awake = true;
                self.restart_fullscreen_idle_timer(cx);
            }
            cx.notify();
        }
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
        let recent = |id: &str| -> Vec<String> {
            cx.try_global::<SettingsHandle>()
                .map(|settings| settings.0.read(cx).list(id, WindowId(0)))
                .unwrap_or_default()
                .into_iter()
                .take(RECENT_FILES_SHOWN)
                .collect()
        };
        build_video_context_menu(VideoContextMenuInputs {
            opened: self.context_menu_open,
            has_video: self.active_meta(cx).is_some(),
            has_chapters: cx
                .try_global::<MediaSessionHandle>()
                .is_some_and(|media| !media.0.read(cx).timeline().chapters().is_empty()),
            is_playing: self.playing,
            is_zoomed: self.is_zoomed_or_panned(),
            is_fullscreen: self.fullscreen,
            render_cost_visible: self.render_cost.is_visible(),
            monitor_count: cx
                .try_global::<VideoMonitors>()
                .map_or(1, |m| (m.count)(cx)),
            fullscreen_monitor: self.fullscreen_monitor,
            fullscreen_bar: (
                self.fullscreen_settings.bar_position,
                self.fullscreen_settings.bar_mode,
            ),
            recent_subtitles: &recent(ids::RECENT_SUBTITLES),
            recent_videos: &recent(ids::RECENT_VIDEO),
            filters: &self.filters,
            keymap: km_ref,
            i18n: self.i18n.read(cx).runtime(),
        })
    }

    /// The shown frame in `mode`.
    pub fn capture_snapshot(
        &self,
        mode: VideoSnapshotMode,
        cx: &App,
    ) -> Result<CapturedRgbaSnapshot, String> {
        let source = self
            .active_source(cx)
            .ok_or_else(|| "no active video source".to_owned())?;
        let vf = source.current_video_frame();
        let sf = source.current_subtitle_overlay();
        capture_video_snapshot(vf.as_deref(), sf.as_deref(), mode)
            .ok_or_else(|| "no video frame available for snapshot".to_owned())
    }

    /// Captures a snapshot in `mode` and writes it to the installed [`VideoSnapshotClipboardHandle`].
    pub fn copy_snapshot(&self, mode: VideoSnapshotMode, cx: &App) -> Result<(u32, u32), String> {
        let snap = self.capture_snapshot(mode, cx)?;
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
        let snap = self.capture_snapshot(mode, cx)?;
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

    /// Handles a Shift+click shortcut-assignment gesture on a video button, opening the
    /// "Keys for" window on the command's own tab. Returns `true` if a gesture
    /// was handled (suppressing normal button activation).
    pub fn trigger_button_gesture(
        &mut self,
        action: &str,
        modifiers: Modifiers,
        _anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        modifiers.shift && open_shortcut_gesture(action, window, cx)
    }

    pub fn set_zoom_preset(&mut self, preset: ZoomPreset, cx: &mut Context<Self>) {
        self.using_start_zoom = false;
        self.zoom_preset = preset;
        self.zoom = match preset {
            ZoomPreset::Percent50 | ZoomPreset::Percent100 | ZoomPreset::Percent200 => self
                .zoom_for_source_scale(preset.zoom_factor())
                .unwrap_or_else(|| preset.zoom_factor()),
            ZoomPreset::Fit | ZoomPreset::Custom(_) => preset.zoom_factor(),
        };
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
        let zoom = self
            .zoom_for_source_scale(1.0 / scale)
            .unwrap_or(1.0 / scale);
        self.set_zoom(zoom, cx);
    }

    /// The fit-relative zoom that shows `logical_per_source` logical pixels per video pixel.
    fn zoom_for_source_scale(&self, logical_per_source: f64) -> Option<f64> {
        let viewport = self.viewport();
        if viewport.video_width <= 0 || !viewport.image_rect.is_valid() || viewport.zoom <= 0.0 {
            return None;
        }
        let fit_width = viewport.image_rect.width / viewport.zoom;
        let zoom = logical_per_source * f64::from(viewport.video_width) / fit_width;
        Some(zoom.clamp(MIN_ZOOM, MAX_ZOOM))
    }

    pub fn zoom_by_step(&mut self, notches: f64, cx: &mut Context<Self>) {
        let factor = (1.0 + 0.125 * notches).clamp(MIN_ZOOM, MAX_ZOOM);
        self.set_zoom(self.zoom * factor, cx);
    }

    pub fn set_association_offer(
        &mut self,
        prompt: Option<AssociationOfferPrompt>,
        cx: &mut Context<Self>,
    ) {
        self.association_offer = prompt;
        self.offer_apply_to_all = false;
        cx.notify();
    }

    /// Shows how far the video that is being opened has been indexed; `None` hides the bar.
    pub fn set_indexing(&mut self, indexing: Option<VideoIndexing>, cx: &mut Context<Self>) {
        if self.indexing != indexing {
            self.indexing = indexing;
            cx.notify();
        }
    }

    /// Says in the empty panel why a video didn't open, given the reason's text id.
    pub fn set_unavailable(&mut self, reason: Option<&'static str>, cx: &mut Context<Self>) {
        if self.unavailable != reason {
            self.unavailable = reason;
            cx.notify();
        }
    }

    fn no_video_text(&self, cx: &App) -> SharedString {
        match self.unavailable {
            Some(reason) => self.t1("video-video-unavailable", &self.t(reason, cx), cx),
            None => self.t("video-no-video-open", cx),
        }
    }

    fn render_indexing(&self, pal: &TransportPalette, cx: &App) -> Option<Stateful<Div>> {
        let indexing = self.indexing.as_ref()?;
        let title = self.t("video-indexing-video", cx);
        Some(
            top_bar("video-indexing", pal)
                .child(title.clone())
                .child(
                    div().flex_1().child(
                        ProgressBar::new("video-indexing-progress", indexing.fraction)
                            .aria_label(title),
                    ),
                )
                .child(
                    bar_button("video-cancel-indexing", self.t("video-cancel", cx), pal)
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            cx.stop_propagation();
                            window.defer(cx, |window, cx| {
                                let _ = CommandRegistry::dispatch_global(
                                    CANCEL_VIDEO_OPEN_COMMAND,
                                    &json!({}),
                                    Some(window),
                                    cx,
                                );
                            });
                        }),
                ),
        )
    }

    pub fn association_offer(&self) -> Option<&AssociationOfferPrompt> {
        self.association_offer.as_ref()
    }

    fn answer_association_offer(
        &mut self,
        answer: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.association_offer.take().is_none() {
            return;
        }
        let apply_to_all = std::mem::take(&mut self.offer_apply_to_all);
        cx.notify();
        window.defer(cx, move |window, cx| {
            let args = json!({ "answer": answer, "applyToAll": apply_to_all });
            let _ = CommandRegistry::dispatch_global(
                ANSWER_ASSOCIATION_COMMAND,
                &args,
                Some(window),
                cx,
            );
        });
    }

    fn render_association_offer(
        &self,
        pal: &TransportPalette,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let prompt = self.association_offer.as_ref()?;
        let report_only = prompt.associated_label.is_empty() && prompt.directory_label.is_empty();
        let mut actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        if !report_only {
            let checked = self.offer_apply_to_all;
            actions = actions.child(
                div()
                    .id("video-association-apply-to-all")
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .size(px(16.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(pal.line)
                            .bg(if checked { pal.accent } else { pal.field })
                            .flex()
                            .items_center()
                            .justify_center()
                            .children(checked.then_some("✓")),
                    )
                    .child(self.t("documents-apply-to-all", cx))
                    .a11y_checkbox(self.t("documents-apply-to-all", cx), checked)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            this.offer_apply_to_all = !this.offer_apply_to_all;
                            cx.notify();
                        }),
                    ),
            );
        }
        let dismiss = if report_only {
            self.t("documents-ok", cx)
        } else {
            self.t("documents-no", cx)
        };
        for (id, answer, label) in [
            (
                "video-association-load-associated",
                0u8,
                prompt.associated_label.clone().into(),
            ),
            (
                "video-association-load-from-directory",
                1,
                prompt.directory_label.clone().into(),
            ),
            ("video-association-dismiss", 2, dismiss),
        ] {
            let label: SharedString = label;
            if label.is_empty() {
                continue;
            }
            actions = actions.child(bar_button(id, label, pal).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.answer_association_offer(answer, window, cx);
                }),
            ));
        }
        Some(
            top_bar("video-association-offer", pal)
                .flex_wrap()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(OFFER_MIN_TEXT_WIDTH))
                        .child(SharedString::from(prompt.text.clone())),
                )
                .child(actions),
        )
    }

    pub fn has_video(&self, cx: &App) -> bool {
        self.active_meta(cx).is_some()
    }

    /// The shown view qt-final saves to `[Aegisub Project Garbage]`; `None` without a video.
    pub fn project_view_state(&self, cx: &App) -> Option<ProjectViewState> {
        let meta = self.active_meta(cx)?;
        let own = meta.fit_aspect_height_over_width(None)?;
        let shown = meta.fit_aspect_height_over_width(self.aspect_choice.override_ratio())?;
        if !(own > 0.0 && shown > 0.0) {
            return None;
        }
        let viewport = self.viewport();
        let display_scale = if viewport.video_width > 0 && viewport.image_rect.is_valid() {
            viewport.image_rect.width / f64::from(viewport.video_width)
        } else {
            1.0
        };
        Some(ProjectViewState {
            shown_aspect: 1.0 / shown,
            own_aspect: 1.0 / own,
            display_scale,
            frame: self.current_frame,
        })
    }

    pub fn is_zoom_mode(&self, cx: &App) -> bool {
        self.zoom_mode && self.has_video(cx)
    }

    /// `GLOBAL_VIDEO_ZOOM`: with the Aegisub 3.5 model, zooms to `video.zoomPercent` or resets an
    /// existing zoom; with the legacy model, enters or leaves zoom mode.
    pub fn toggle_zoom_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_video(cx) {
            return false;
        }
        let option = cx.try_global::<SettingsHandle>().map_or(200, |h| {
            h.0.read(cx).integer(ids::VIDEO_ZOOM_PERCENT, WindowId(0))
        });
        let percent = option as f64 / 100.0;
        let zoom = if (1.0..=11.0).contains(&percent) {
            percent
        } else {
            2.0
        };
        if self.scroll_settings.model == ZoomModel::Aegisub35 {
            if self.is_zoomed_or_panned() {
                self.reset_zoom_and_pan(cx);
            } else {
                self.set_zoom(zoom, cx);
            }
            return true;
        }
        self.zoom_mode = !self.zoom_mode;
        if self.zoom_mode && !self.is_zoomed_or_panned() {
            self.set_zoom(zoom, cx);
        }
        cx.notify();
        true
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

    pub fn enter_fullscreen_in_window(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.enter_fullscreen_on(0, window, cx);
    }

    /// Enters full screen on `monitor` (-1 the first, 0 the main window's, n that one), or moves
    /// there, reading `video.fullscreenOpensIn` fresh from live settings.
    pub fn enter_fullscreen_on(
        &mut self,
        monitor: i32,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if let Some(win) = window
            && !self.is_fullscreen_window(win)
        {
            self.main_window = Some(win.window_handle());
        }
        if !self.fullscreen
            && let Some(settings) = cx.try_global::<SettingsHandle>()
        {
            self.fullscreen_mode = fullscreen_mode(
                settings
                    .0
                    .read(cx)
                    .integer(ids::VIDEO_FULLSCREEN_OPENS_IN, WindowId(0)),
            );
        }
        self.fullscreen = true;
        self.fullscreen_bar_awake = true;
        self.fullscreen_last_pointer = None;
        self.stage.borrow_mut().pending_snap_stage = None;
        self.restart_fullscreen_idle_timer(cx);
        let panel = cx.entity();
        let main_window = self.main_window;
        cx.defer(move |cx| fullscreen_window::show_on_monitor(monitor, panel, main_window, cx));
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

    /// Enters full screen in Typesetting mode, or leaves it when that mode is already showing.
    pub fn toggle_typesetting_fullscreen(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active_meta(cx).is_none() {
            return false;
        }
        if self.is_typesetting_fullscreen() {
            self.exit_fullscreen_in_window(window, cx);
            return true;
        }
        if !self.fullscreen {
            self.enter_fullscreen_in_window(window, cx);
        }
        self.fullscreen_mode = FullscreenMode::Typesetting;
        cx.notify();
        true
    }

    pub fn is_typesetting_fullscreen(&self) -> bool {
        self.fullscreen && self.fullscreen_mode == FullscreenMode::Typesetting
    }

    /// Cycles `video.fullscreenBar` (Auto → Always → Never → Auto) and persists to settings.
    pub fn cycle_fullscreen_bar_mode(&mut self, cx: &mut Context<Self>) -> FullscreenBarMode {
        let next = next_fullscreen_bar_mode(self.fullscreen_settings.bar_mode);
        self.fullscreen_settings.bar_mode = next;
        set_integer(ids::VIDEO_FULLSCREEN_BAR, next as i64, cx);
        cx.notify();
        next
    }

    /// Whether Stop was pressed and nothing has played since.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// Moves and plays the video as a line change or edit asks.
    pub fn follow(
        &mut self,
        follow: &VideoFollow,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if follow.play_then_pause {
            self.stopped = false;
        }
        let was_playing = self.playing;
        if was_playing && (follow.pause || follow.seek_ms.is_some() || follow.play_video.is_some())
        {
            self.toggle_play_pause_opt(None, cx);
        }
        if let Some(ms) = follow.seek_ms.map(i64::from) {
            if follow.seek_start {
                self.seek_to_ms(ms, cx);
            } else {
                self.seek_to_end_ms(ms, cx);
            }
            if was_playing && !follow.pause {
                self.play_until_ms = None;
                self.toggle_play_pause_opt(window.as_deref_mut(), cx);
            }
        }
        if let Some((start, end)) = follow.play_video {
            self.play_span(i64::from(start), i64::from(end), window, cx);
        }
    }

    fn first_frame_at_ms(&self, ms: i64, cx: &App) -> i64 {
        let last = self
            .active_meta(cx)
            .map_or(0, |meta| (meta.frame_count - 1).max(0));
        let (mut from, mut to) = (0, last);
        while from < to {
            let middle = from + (to - from) / 2;
            if self
                .frame_pts_ms(middle, cx)
                .is_some_and(|start| start < ms)
            {
                from = middle + 1;
            } else {
                to = middle;
            }
        }
        from
    }

    /// Shows the first frame at or after `ms`.
    pub fn seek_to_ms(&mut self, ms: i64, cx: &mut Context<Self>) {
        let frame = self.first_frame_at_ms(ms, cx);
        self.seek_to_frame(frame, cx);
    }

    /// Shows the last frame before `ms`, where a line that ends then is still shown.
    pub fn seek_to_end_ms(&mut self, ms: i64, cx: &mut Context<Self>) {
        self.seek_to_frame(self.last_frame_before_ms(ms, cx), cx);
    }

    fn last_frame_before_ms(&self, ms: i64, cx: &App) -> i64 {
        let frame = match self.active_meta(cx) {
            Some(meta) if self.frame_pts_ms(meta.frame_count - 1, cx) < Some(ms) => {
                meta.frame_count - 1
            }
            _ => self.first_frame_at_ms(ms, cx) - 1,
        };
        frame.max(0)
    }

    pub fn exit_fullscreen_in_window(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if !self.fullscreen {
            return;
        }
        if self.playing {
            self.playing = false;
            self.play_on_to_the_end();
            self.vsync_driver = None;
            self.adopt_presented_frame(cx);
            if let Some(source) = self.active_source(cx) {
                source.on_play_pause_requested();
            }
        }
        self.fullscreen = false;
        self.fullscreen_monitor = None;
        self.fullscreen_idle_task = None;
        self.fullscreen_bar_awake = false;
        self.fullscreen_last_pointer = None;
        self.fullscreen_pointer_over_bar = false;
        self.context_menu_open = false;
        self.zoom_menu_open = false;
        self.slider_drag = None;
        {
            let mut stage = self.stage.borrow_mut();
            stage.pending_snap_stage = None;
            stage.suppress_next_snap = true;
        }
        let fs_win = self.fullscreen_window.take();
        let main_win = self.main_window;
        let dock_focus = self.focus_handle.clone();
        let closing_current = window
            .as_deref()
            .zip(fs_win)
            .is_some_and(|(w, fs)| w.window_handle().window_id() == fs.window_id());
        if closing_current {
            if let Some(win) = window {
                win.remove_window();
            }
            if let Some(main) = main_win {
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, win, cx| {
                        win.activate_window();
                        win.focus(&dock_focus, cx);
                    });
                });
            }
        } else if fs_win.is_some() || main_win.is_some() {
            cx.defer(move |cx| {
                if let Some(fs) = fs_win {
                    let _ = fs.update(cx, |_, win, _| win.remove_window());
                }
                if let Some(main) = main_win {
                    let _ = main.update(cx, |_, win, cx| {
                        win.activate_window();
                        win.focus(&dock_focus, cx);
                    });
                }
            });
        }
        cx.notify();
    }

    fn tool_chrome(&mut self, cx: &mut App) -> Option<VideoToolChrome> {
        if self.tool_chrome.is_none() {
            self.tool_chrome = VideoToolChromeFactory::build(cx);
        }
        self.tool_chrome.clone()
    }

    pub fn fullscreen_state(&self, cx: &App) -> VideoFullscreenState {
        let meta = self.active_meta(cx);
        VideoFullscreenState {
            has_video: meta.is_some(),
            active: self.fullscreen,
            typesetting: self.is_typesetting_fullscreen(),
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
                self.toggle_typesetting_fullscreen(window, cx);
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
                    let focus = if self.is_fullscreen_window(window) {
                        self.fullscreen_focus_handle()
                    } else {
                        self.focus_handle.clone()
                    };
                    window.focus(&focus, cx);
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
        self.stopped &= !self.playing;
        self.play_on_to_the_end();
        if !self.playing {
            self.adopt_presented_frame(cx);
        }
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

    fn play_on_to_the_end(&mut self) {
        self.play_until_ms = None;
        self.loop_span_ms = None;
    }

    pub fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.playing = false;
        self.stopped = true;
        self.play_on_to_the_end();
        if let Some(source) = self.active_source(cx) {
            source.on_stop_requested();
        }
        cx.notify();
    }

    pub fn step_frame(&mut self, delta: i64, cx: &mut Context<Self>) {
        if self.playing {
            return;
        }
        let max_frame = self
            .active_meta(cx)
            .map_or(i64::MAX, |m| m.frame_count.saturating_sub(1).max(0));
        self.current_frame = self.current_frame.saturating_add(delta).clamp(0, max_frame);
        if let Some(ms) = self.frame_pts_ms(self.current_frame, cx) {
            self.pts_ms = ms;
        }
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
            "GLOBAL_PLAY_ACTUAL_LINE" => {
                let _ = self.play_active_line(window, cx);
            }
            "GLOBAL_NEXT_FRAME" => self.step_frame(1, cx),
            "GLOBAL_PREVIOUS_FRAME" => self.step_frame(-1, cx),
            "VIDEO_5_SECONDS_FORWARD" => self.seek_delta_ms(5_000, cx),
            "VIDEO_5_SECONDS_BACKWARD" => self.seek_delta_ms(-5_000, cx),
            "VIDEO_MINUTE_FORWARD" => self.seek_delta_ms(60_000, cx),
            "VIDEO_MINUTE_BACKWARD" => self.seek_delta_ms(-60_000, cx),
            "VIDEO_FULL_SCREEN" => self.toggle_fullscreen_in_window(window, cx),
            "video.menu.openEditor" => {
                self.leave_fullscreen_for(FullscreenLeave::OpenEditor, window, cx);
            }
            "VIDEO_HIDE_PROGRESS_BAR" => self.set_progress_bar_visible(!self.show_progress_bar, cx),
            "GLOBAL_JUMP_TO" => {
                let _ = self.open_jump_to(cx);
            }
            "GLOBAL_VIDEO_ZOOM" => {
                let _ = self.toggle_zoom_mode(cx);
            }
            "GLOBAL_PLAY_PAUSE" => self.toggle_play_pause_opt(window, cx),
            "VIDEO_FULLSCREEN_BAR" => {
                let _ = self.cycle_fullscreen_bar_mode(cx);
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
            registered
                if cx
                    .try_global::<CommandRegistry>()
                    .is_some_and(|reg| reg.has_handler(registered)) =>
            {
                let Some(window) = window else {
                    return false;
                };
                let action = action.to_owned();
                window.defer(cx, move |window, cx| {
                    let _ = CommandRegistry::dispatch_global(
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

    fn is_seeking(&self, cx: &App) -> bool {
        self.active_source(cx).is_some_and(|s| s.is_seeking())
    }

    /// Collects the picture of a seek while no playback does, also when the panel is not drawn.
    fn await_picture(&mut self, cx: &mut Context<Self>) {
        if self.picture_wait.is_some() || self.playing || !self.is_seeking(cx) {
            return;
        }
        self.picture_wait = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PICTURE_POLL_INTERVAL).await;
                let waiting = this.update(cx, |view, cx| {
                    view.poll_vsync_now(cx);
                    let waiting = !view.playing && view.is_seeking(cx);
                    if !waiting {
                        view.picture_wait = None;
                    }
                    waiting
                });
                if !waiting.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    fn adopt_presented_frame(&mut self, cx: &App) {
        if self.is_seeking(cx) {
            return;
        }
        if let Some(frame) = self.active_source(cx).and_then(|s| s.presented_frame())
            && frame != self.current_frame
        {
            self.current_frame = frame;
            if let Some(ms) = self.frame_pts_ms(frame, cx) {
                self.pts_ms = ms;
            }
        }
    }

    fn frame_pts_ms(&self, frame: i64, cx: &App) -> Option<i64> {
        self.active_source(cx)
            .and_then(|source| source.frame_time_ms(frame))
            .or_else(|| self.active_meta(cx).and_then(|m| frame_ms(frame, &m)))
    }

    pub fn seek_to_frame(&mut self, frame: i64, cx: &mut Context<Self>) {
        let meta = self.active_meta(cx);
        let max_frame = meta
            .as_ref()
            .map_or(i64::MAX, |m| m.frame_count.saturating_sub(1).max(0));
        let clamped = frame.clamp(0, max_frame);
        if self.loop_span_ms.is_some() {
            self.play_on_to_the_end();
        }
        self.current_frame = clamped;
        if let Some(ms) = self.frame_pts_ms(clamped, cx) {
            self.pts_ms = ms;
        }
        if let Some(source) = self.active_source(cx) {
            source.on_seek_requested(clamped);
            self.settle_seek_soon(cx);
        }
        cx.notify();
    }

    fn settle_seek_soon(&mut self, cx: &mut Context<Self>) {
        self.seek_settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(SeekThrottle::DEFAULT_INTERVAL)
                .await;
            let _ = this.update(cx, |view, cx| {
                view.seek_settle = None;
                if let Some(source) = view.active_source(cx) {
                    source.on_seek_settled();
                }
                cx.notify();
            });
        }));
    }

    /// The frame on screen, which a seek reaches only once it is decoded.
    pub fn shown_frame(&self, cx: &App) -> Option<i64> {
        let source = self.active_source(cx)?;
        source.metadata()?;
        Some(source.presented_frame().unwrap_or(self.current_frame))
    }

    fn report_shown_frame(&mut self, cx: &mut Context<Self>) {
        if active_video_panel(cx).is_none_or(|active| active.entity_id() != cx.entity_id()) {
            return;
        }
        let loops = self.playing && self.loop_span_ms.is_some();
        if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
            media.update(cx, |media, cx| media.set_video_loops(loops, cx));
        }
        if self.is_seeking(cx) {
            return;
        }
        let Some(frame) = self.shown_frame(cx) else {
            return;
        };
        let playing = self.playing;
        if self.media_frame_seen == Some(frame) && self.media_playing_seen == Some(playing) {
            return;
        }
        let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
            return;
        };
        self.media_frame_seen = Some(frame);
        self.media_playing_seen = Some(playing);
        let pts_us = self
            .frame_pts_ms(frame, cx)
            .unwrap_or(self.pts_ms)
            .saturating_mul(1_000);
        media.update(cx, |media, cx| {
            media.show_video_frame(frame, pts_us, playing, Instant::now(), cx);
        });
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted = false;
        self.apply_volume(cx);
    }

    fn set_volume_steps(&mut self, steps: i32, cx: &mut Context<Self>) {
        self.volume_steps = steps;
        self.set_volume(video_volume_gain(steps) as f32, cx);
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        self.apply_volume(cx);
    }

    fn apply_volume(&mut self, cx: &mut Context<Self>) {
        let gain = if self.muted { 0.0 } else { self.volume };
        if let Some(source) = self.active_source(cx) {
            source.on_volume_changed(gain);
        }
        cx.notify();
    }

    pub fn is_vsync_scheduled(&self) -> bool {
        self.vsync_driver.is_some()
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
        if playing && ready {
            self.adopt_presented_frame(cx);
        }
        if self.playing
            && let Some(frame) = self.active_source(cx).and_then(|s| s.failed_frame())
        {
            self.toggle_play_pause_opt(None, cx);
            self.play_until_ms = None;
            self.report_undecodable_frame(frame, cx);
        }
        let loop_span = self.loop_span_ms;
        let mut span_ended = false;
        if self.playing && self.active_source(cx).is_some_and(|s| s.ended()) {
            span_ended = true;
            self.playing = false;
            self.play_on_to_the_end();
            self.adopt_presented_frame(cx);
            cx.notify();
        }
        let next_frame_ms = self
            .shown_frame(cx)
            .and_then(|frame| self.frame_pts_ms(frame + 1, cx))
            .unwrap_or(pts_us / 1_000);
        if let Some(end_ms) = self.play_until_ms
            && !self.is_seeking(cx)
            && next_frame_ms >= end_ms
        {
            span_ended = true;
            self.play_until_ms = None;
            if self.playing {
                self.toggle_play_pause_opt(None, cx);
            }
        }
        if span_ended && let Some((start_ms, end_ms)) = loop_span {
            self.loop_span(start_ms, end_ms, None, cx);
        }
        if ready {
            cx.notify();
        }
        ready
    }

    fn report_undecodable_frame(&mut self, frame: i64, cx: &mut Context<Self>) {
        let video = self.active_meta(cx).map(|meta| meta.path_label);
        if self.undecodable_video == video {
            return;
        }
        let name = video.as_deref().map(Path::new).and_then(Path::file_name);
        let name = name.unwrap_or_default().to_string_lossy();
        let text = self.t2("video-can-t-decode-frame-of", &frame.to_string(), &name, cx);
        let title = self.t("video-play-video", cx);
        self.undecodable_video = video;
        hikari_shell::log_notice(cx, hikari_shell::LogSeverity::Error, title, text);
    }

    /// Drives a vsync poll through [`VideoFrameSource::poll_vsync`] from `window.on_next_frame`
    /// while playing (no sleep timer).
    pub fn schedule_vsync_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let driver = window.window_handle().window_id();
        let covered = self.fullscreen_window.is_some() && !self.is_fullscreen_window(window);
        if covered || self.vsync_driver == Some(driver) || self.released || !self.playing {
            return;
        }
        self.vsync_driver = Some(driver);
        let weak = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            let Some(entity) = weak.upgrade() else {
                return;
            };
            entity.update(cx, |view, cx| {
                if view.vsync_driver != Some(driver) {
                    return;
                }
                view.vsync_driver = None;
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
                if self.fullscreen {
                    return false;
                }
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
        let focus = if self.is_fullscreen_window(window) {
            &self.fullscreen_focus_handle
        } else {
            &self.focus_handle
        };
        window.focus(focus, cx);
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
        } else if ev.button == MouseButton::Left {
            self.left_press_is_click = true;
            if ev.click_count == 2
                && !ev.modifiers.modified()
                && (self.fullscreen || self.has_video(cx))
            {
                self.left_press_is_click = false;
                if self.fullscreen {
                    self.leave_fullscreen_for(FullscreenLeave::DoubleClick, Some(window), cx);
                } else {
                    if self.pause_on_click {
                        self.toggle_play_pause(window, cx);
                    }
                    self.enter_fullscreen_in_window(Some(window), cx);
                }
            }
        }
    }

    fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fullscreen_pointer_moved(ev.position, cx);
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
        let clicked =
            ev.button == MouseButton::Left && std::mem::take(&mut self.left_press_is_click);
        if outcome.is_consumed() {
            return;
        }
        if ev.button == MouseButton::Right {
            self.show_context_menu_at(ev.position, window, cx);
        } else if clicked && self.pause_on_click && !ev.modifiers.control && self.has_video(cx) {
            self.toggle_play_pause(window, cx);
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
        let model = self.context_menu_model(cx);
        let items = video_panel_menu(&model, self.i18n.read(cx).runtime());
        let weak = cx.entity().downgrade();
        let spec = hikari_shell::ContextMenuSpec::new(anchor, items).on_activate(
            move |id, args, window, cx| {
                weak.update(cx, |video, cx| {
                    video.set_fullscreen_menu_open(false, cx);
                    video.run_menu_row(id, args, window, cx)
                })
                .unwrap_or(false)
            },
        );
        if hikari_shell::show_context_menu(window, cx, spec) {
            self.context_menu_open = true;
            cx.notify();
        }
    }

    fn run_menu_row(
        &mut self,
        id: &str,
        args: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = args.get("value").and_then(serde_json::Value::as_i64);
        match (id, value) {
            (FULLSCREEN_ON_MONITOR, Some(monitor)) => {
                let monitor = i32::try_from(monitor).ok().filter(|&m| m > 0);
                self.enter_fullscreen_on(monitor.unwrap_or(-1), Some(window), cx);
                true
            }
            (FULLSCREEN_BAR_POSITION, Some(position)) => {
                set_integer(ids::VIDEO_FULLSCREEN_BAR_POSITION, position, cx);
                true
            }
            (FULLSCREEN_BAR_MODE, Some(mode)) => {
                set_integer(ids::VIDEO_FULLSCREEN_BAR, mode, cx);
                true
            }
            (FULLSCREEN_SETTINGS, _) => {
                self.exit_fullscreen_in_window(Some(window), cx);
                false
            }
            _ if args.as_object().is_some_and(|args| !args.is_empty()) => false,
            _ => self.execute_video_action(id, Some(window), cx),
        }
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
            ScrollDelta::Lines(delta) => (
                f64::from(delta.x) / WHEEL_LINES_PER_NOTCH,
                f64::from(delta.y) / WHEEL_LINES_PER_NOTCH,
            ),
            ScrollDelta::Pixels(delta) => (f64::from(delta.x) / 40.0, f64::from(delta.y) / 40.0),
        };
        if self.is_zoom_mode(cx) {
            self.zoom_by_step(ny, cx);
            return;
        }
        let _ = self.handle_wheel_notches(pos, ev.modifiers, nx, ny, window, cx);
    }

    pub(super) fn show_focused_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_active_video_panel(&cx.entity(), cx);
        self.fullscreen_key_pressed("menu", cx);
        if self.is_jump_to_open() {
            return;
        }
        self.show_context_menu_at(window.mouse_position(), window, cx);
    }

    pub fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        set_active_video_panel(&cx.entity(), cx);
        if self.fullscreen && !ev.keystroke.is_modifier_key() {
            self.fullscreen_key_pressed(&ev.keystroke.key, cx);
        }
        if self.is_jump_to_open() {
            if ev.keystroke.key == "escape" {
                self.leave_jump_to(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if ev.keystroke.key == "escape" && self.zoom_menu_open {
            self.close_zoom_menu(cx);
            cx.stop_propagation();
            return;
        }
        if !self.fullscreen && ev.keystroke.key == "escape" && self.association_offer.is_some() {
            self.answer_association_offer(2, window, cx);
            return;
        }
        if ev.keystroke.key == "enter" && self.is_zoom_mode(cx) {
            self.toggle_zoom_mode(cx);
            return;
        }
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
        if run_timing_key(HotkeyWindow::Video, ev, window, cx) {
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
        if let Some(action) = resolved {
            if self.execute_video_action(&action, Some(window), cx) {
                cx.stop_propagation();
                return;
            }
            if self.fullscreen {
                window.defer(cx, move |window, cx| {
                    let _ = CommandRegistry::dispatch_global(
                        &action,
                        &serde_json::Value::Null,
                        Some(window),
                        cx,
                    );
                });
                cx.stop_propagation();
                return;
            }
        }
        if self.fullscreen && matches!(ev.keystroke.key.as_str(), "escape" | "b" | "f") {
            self.exit_fullscreen_in_window(Some(window), cx);
            cx.stop_propagation();
        } else if !self.fullscreen
            && ev.keystroke.key == "f"
            && !ev.keystroke.modifiers.modified()
            && self.has_video(cx)
        {
            self.enter_fullscreen_in_window(Some(window), cx);
            cx.stop_propagation();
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

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let pal = TransportPalette::from_app(cx);
        let label = self.t("video-full-screen-typesetting", cx);
        let has_video = self.active_meta(cx).is_some();
        Some(self.transport_button(
            "video-full-screen-typesetting",
            "fullscreen",
            label,
            has_video,
            "GLOBAL_FULL_SCREEN_TYPESETTING",
            &pal,
            window,
            cx,
        ))
    }
}

impl Render for VideoPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_fullscreen_window(window) {
            self.main_window = Some(window.window_handle());
        }
        self.show_asked_jump_to(window, cx);
        if !self.fullscreen {
            let pending_stage = self.stage.borrow_mut().pending_snap_stage.take();
            if let Some(pending_stage) = pending_stage {
                let _ = self.apply_snap_if_enabled(pending_stage, window, cx);
            }
        }

        let tool_chrome = self.tool_chrome(cx);
        let pal = TransportPalette::from_app(cx);
        let meta = self.active_meta(cx);
        let frame_count = meta.as_ref().map_or(0, |m| m.frame_count.max(0));
        let has_video = meta.is_some();

        let stage_slot = if self.fullscreen {
            div()
                .id("video-stage-dock-empty")
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(pal.panel)
        } else {
            self.render_stage_wrap(&pal, has_video, cx)
        };
        let controls = self.render_controls(&pal, has_video, frame_count, window, cx);

        let mut panel = div()
            .id("video-panel")
            .key_context(hikari_shell::VIDEO_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(pal.panel)
            .text_color(colour_to_rgba(pal.text))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_action(cx.listener(|this, _: &ShowFocusedContextMenu, window, cx| {
                this.show_focused_context_menu(window, cx);
            }))
            .on_key_up(cx.listener(Self::handle_key_up));
        if !self.fullscreen {
            panel = panel.child(self.slider_drag_tracker(cx));
        }

        let rail = tool_chrome.map(|chrome| chrome.rail);
        panel
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .children(rail)
                    .child(stage_slot),
            )
            .child(controls)
    }
}

impl VideoPanelView {
    pub(super) fn render_stage_wrap(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let matte = gpui::Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let source = self.active_source(cx);
        let meta = source.as_ref().and_then(|s| s.metadata());
        let video_frame = source.as_ref().and_then(|s| s.current_video_frame());
        let subtitle_frame = source.as_ref().and_then(|s| s.current_subtitle_overlay());
        let fs_hide_pointer = self.fullscreen_pointer_hidden();
        let show_render_cost = self.render_cost.is_visible() && self.fullscreen_overlays_shown();

        let stage_el = VideoStageElement::new(StagePaintInput {
            shared: Rc::clone(&self.stage),
            matte,
            meta,
            aspect_override: self.aspect_choice.override_ratio(),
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
            .min_w_0()
            .h_full()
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
                    move |stage, _, window, _| {
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble {
                                let _ = view.update(cx, |v, cx| {
                                    if !v.stage_hovered || !stage.contains(&ev.position) {
                                        v.handle_mouse_move(ev, window, cx);
                                    }
                                });
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        if !has_video {
            let empty = self
                .indexing
                .is_none()
                .then(|| EmptyStateView::new(self.no_video_text(cx)).with_icon("open-video"));
            stage_wrap = stage_wrap.child(div().absolute().inset_0().bg(pal.panel).children(empty));
        }
        if has_video && let Some(chrome) = self.tool_chrome(cx) {
            stage_wrap = stage_wrap.child(chrome.stage);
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
                    .bg(pal.panel)
                    .border_1()
                    .border_color(pal.line)
                    .text_color(colour_to_rgba(pal.text))
                    .child(hud_text),
            );
        }
        if !self.fullscreen
            && let Some(offer) = self.render_association_offer(pal, cx)
        {
            stage_wrap = stage_wrap.child(offer);
        }
        if !self.fullscreen
            && let Some(bar) = self.render_indexing(pal, cx)
        {
            stage_wrap = stage_wrap.child(bar);
        }
        stage_wrap
    }
    fn render_controls(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        frame_count: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let frame = self.current_frame;
        let seek_ratio = if frame_count > 1 {
            (frame as f32 / (frame_count - 1) as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut seek = slider(
            "video-seek-bar",
            seek_ratio,
            has_video,
            self.slider_drag == Some(SliderDrag::Seek),
            &self.seek_bounds,
            pal,
        )
        .w_full()
        .h(px(SEEK_SLIDER_HEIGHT))
        .flex_shrink_0();
        seek = self.seek_bar_value(seek, has_video, frame_count, cx);
        if has_video && self.show_progress_bar {
            seek = seek.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    this.begin_slider_drag(SliderDrag::Seek, ev.position.x, cx);
                }),
            );
        }

        let play_role = if self.playing {
            "media-pause"
        } else {
            "media-play"
        };
        let play_text = if self.playing {
            self.t("video-pause", cx)
        } else {
            self.t("video-play", cx)
        };
        let prev_text = self.t("video-previous-frame", cx);
        let next_text = self.t("video-next-frame", cx);
        let play_line_text = self.t("video-play-the-current-line", cx);
        let stop_text = self.t("video-stop", cx);

        let tool_chrome = self.tool_chrome(cx);
        let mut transport = div()
            .on_children_prepainted(self.min_body_reporter(cx))
            .id("video-transport")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(CONTROLS_SPACING))
            .w_full()
            .min_h(px(TRANSPORT_MIN_HEIGHT))
            .flex_shrink_0()
            .child(self.transport_button(
                "video-prev-frame-btn",
                "frame-previous",
                prev_text,
                has_video && frame > 0,
                "GLOBAL_PREVIOUS_FRAME",
                pal,
                window,
                cx,
            ))
            .child(self.transport_button(
                "video-play-btn",
                play_role,
                play_text,
                has_video,
                "VIDEO_PLAY_PAUSE",
                pal,
                window,
                cx,
            ))
            .child(self.transport_button(
                "video-next-frame-btn",
                "frame-next",
                next_text,
                has_video && frame + 1 < frame_count,
                "GLOBAL_NEXT_FRAME",
                pal,
                window,
                cx,
            ))
            .child(tool_separator(pal))
            .child(self.transport_button(
                "video-play-line-btn",
                "play-line",
                play_line_text,
                has_video,
                "GLOBAL_PLAY_ACTUAL_LINE",
                pal,
                window,
                cx,
            ))
            .child(self.transport_button(
                "video-stop-btn",
                "media-stop",
                stop_text,
                has_video,
                "VIDEO_STOP",
                pal,
                window,
                cx,
            ))
            .child(self.render_time_field(
                pal,
                TimeFieldProps {
                    ink: pal.text,
                    row_id: "video-time-row",
                    field_id: "video-time-field",
                    time_id: "video-time",
                    editable_here: !self.fullscreen,
                },
                has_video,
                window,
                cx,
            ));

        let readout = if has_video {
            self.frame_status_text(cx)
        } else if let Some(indexing) = &self.indexing {
            self.t1("video-indexing", &indexing.file_name, cx)
                .to_string()
        } else {
            self.no_video_text(cx).to_string()
        };
        // MUST KILL: a pointer readout without room wraps to a second line that is not shown
        transport = transport.child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(TRANSPORT_MIN_HEIGHT))
                .flex()
                .flex_wrap()
                .items_center()
                .content_start()
                .overflow_hidden()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .pl(px(8.0))
                        .pr(px(4.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(pal.muted)
                        .font_family("monospace")
                        .child(readout),
                )
                .children(tool_chrome.as_ref().map(|chrome| chrome.readout.clone())),
        );
        if has_video {
            transport = transport.child(self.render_zoom_readout(pal, pal.text, cx));
        }
        transport = transport.child(self.render_volume(pal, has_video, window, cx));

        div()
            .id("video-controls")
            .flex()
            .flex_col()
            .gap(px(CONTROLS_SPACING))
            .w_full()
            .flex_shrink_0()
            .children(tool_chrome.map(|chrome| chrome.bar))
            .child(seek)
            .child(transport)
            .children(self.render_jump_to_error(window, cx))
    }

    fn min_body_reporter(
        &self,
        cx: &App,
    ) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
        let reported = Rc::clone(&self.reported_min_body_width);
        let sink = self.active_resize_sink(cx);
        move |children, window, cx| {
            let Some(sink) = sink.clone() else {
                return;
            };
            let width = transport_min_width(&children);
            if (width - reported.get()).abs() < 0.5 {
                return;
            }
            reported.set(width);
            let body = size(px(width), px(video_min_body_height()));
            window.defer(cx, move |window, cx| {
                sink.set_min_body_size(PANEL_VIDEO, body, window, cx);
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn transport_button(
        &self,
        id: &'static str,
        role: &str,
        label: SharedString,
        enabled: bool,
        action: &'static str,
        pal: &TransportPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let button = icon_button(id, role, label, enabled, false, pal, window, cx);
        if !enabled {
            return button;
        }
        button.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !this.trigger_button_gesture(action, ev.modifiers, ev.position, window, cx) {
                    this.run_transport_action(action, window, cx);
                }
            }),
        )
    }

    fn run_transport_action(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        if action == "GLOBAL_PLAY_ACTUAL_LINE" {
            self.play_active_line(Some(window), cx);
        } else {
            self.execute_video_action(action, Some(window), cx);
        }
    }

    /// The keyframe after (or before) the shown frame, if any.
    pub fn adjacent_keyframe(&self, next: bool) -> Option<i64> {
        if next {
            self.keyframes
                .iter()
                .copied()
                .find(|&k| k > self.current_frame)
        } else {
            self.keyframes
                .iter()
                .rev()
                .copied()
                .find(|&k| k < self.current_frame)
        }
    }

    /// Seeks to the active line's start or end (`GLOBAL_SET_VIDEO_AT_START_TIME` / `_END_TIME`).
    pub fn seek_to_active_line(&mut self, start: bool, cx: &mut Context<Self>) -> bool {
        let Some((start_ms, end_ms)) = active_line_span_ms(cx) else {
            return false;
        };
        if self.active_meta(cx).is_none() {
            return false;
        }
        if start {
            self.seek_to_ms(start_ms, cx);
        } else {
            self.seek_to_end_ms(end_ms, cx);
        }
        true
    }

    /// Plays the active line from its start and pauses at its end (`GLOBAL_PLAY_ACTUAL_LINE`).
    pub fn play_active_line(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((start_ms, end_ms)) = active_line_span_ms(cx) else {
            return false;
        };
        self.play_span(start_ms, end_ms, window, cx)
    }

    /// Plays from the first frame at or after `start_ms` and pauses at `end_ms`.
    pub fn play_span(
        &mut self,
        start_ms: i64,
        end_ms: i64,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let last_shown_ms = self
            .active_meta(cx)
            .and_then(|_| self.frame_pts_ms(self.last_frame_before_ms(end_ms, cx), cx));
        if last_shown_ms.is_none_or(|last| start_ms >= last) {
            return false;
        }
        if self.playing {
            self.toggle_play_pause_opt(None, cx);
        }
        self.seek_to_ms(start_ms, cx);
        self.toggle_play_pause_opt(window, cx);
        self.play_until_ms = Some(end_ms);
        true
    }

    /// Plays that span over and over, until a pause or a seek.
    pub fn loop_span(
        &mut self,
        start_ms: i64,
        end_ms: i64,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let plays = self.play_span(start_ms, end_ms, window, cx);
        if plays {
            self.loop_span_ms = Some((start_ms, end_ms));
        }
        plays
    }

    fn carry_out(&mut self, request: VideoRequest, cx: &mut Context<Self>) {
        if active_video_panel(cx).is_none_or(|active| active.entity_id() != cx.entity_id()) {
            return;
        }
        match request {
            VideoRequest::LoopSpan { start_ms, end_ms } => {
                if self.loop_span(start_ms, end_ms, None, cx) {
                    self.draw_frames_in_main_window(cx);
                }
            }
            VideoRequest::Pause if self.playing => self.toggle_play_pause_opt(None, cx),
            VideoRequest::Pause => {}
        }
    }

    fn draw_frames_in_main_window(&self, cx: &mut Context<Self>) {
        let Some(main_window) = self.main_window else {
            return;
        };
        let view = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = main_window.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| view.schedule_vsync_tick(window, cx));
            });
        });
    }

    pub(super) fn render_time_field(
        &mut self,
        pal: &TransportPalette,
        props: TimeFieldProps,
        has_video: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let keyframe = has_video && self.keyframes.binary_search(&self.current_frame).is_ok();
        let ink = if keyframe { pal.warning } else { props.ink };
        let (hover, control) = (pal.hover, pal.control);
        let mut field = div()
            .id(props.row_id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .ml(px(4.0))
            .flex_shrink_0();
        if let Some(input) = self.render_jump_to(pal, props, window, cx) {
            field = field.child(input);
        } else {
            let time = if has_video {
                self.timecode_text()
            } else {
                "0:00:00.00".to_owned()
            };
            let mut button = div()
                .id(props.time_id)
                .px(px(4.0))
                .py(px(2.0))
                .rounded(px(2.0))
                .font_family("monospace")
                .text_size(px(20.0))
                .text_color(colour_to_rgba(ink))
                .child(SharedString::from(time));
            if has_video {
                button = button
                    .hover(move |s| s.bg(hover).border_1().border_color(control))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let _ = this.open_jump_to(cx);
                        }),
                    );
            } else {
                button = button.opacity(0.5);
            }
            field = field.child(button);
        }
        if keyframe {
            field = field.children(icon(
                "keyframe-next",
                16.0,
                pal.warning,
                pal.warning,
                window,
                cx,
            ));
        }
        field
    }

    fn render_zoom_readout(
        &mut self,
        pal: &TransportPalette,
        ink: hikari_theme::Colour,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = self.zoom_label(cx);
        let (hover, open) = (pal.hover, self.zoom_menu_open);
        let mut readout = div()
            .id("video-zoom-readout")
            .relative()
            .flex_shrink_0()
            .h(px(24.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(2.0))
            .text_color(colour_to_rgba(ink))
            .hover(move |s| s.bg(hover))
            .a11y_button(label.clone())
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    if this.zoom_menu_dismissed_at.take() == Some(ev.position) {
                        return;
                    }
                    this.toggle_zoom_menu(cx);
                }),
            );
        if open {
            readout = readout.bg(pal.hover).child(self.render_zoom_menu(pal, cx));
        }
        readout
    }

    fn render_zoom_menu(&self, pal: &TransportPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let raised = colour_to_rgba(roles.raised());
        let i18n = self.i18n.read(cx);
        let items: [(Option<&'static str>, &'static str); 8] = [
            (Some("GLOBAL_VIDEO_ZOOM_FIT"), "main-window-fit-to-panel"),
            (Some("GLOBAL_VIDEO_ZOOM_50"), "video-50"),
            (Some("GLOBAL_VIDEO_ZOOM_100"), "video-100"),
            (Some("GLOBAL_VIDEO_ZOOM_200"), "video-200"),
            (
                Some("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS"),
                "main-window-1-1-device-pixels",
            ),
            (None, ""),
            (Some("GLOBAL_VIDEO_ZOOM_IN"), "main-window-zoom-in"),
            (Some("GLOBAL_VIDEO_ZOOM_OUT"), "main-window-zoom-out"),
        ];
        let mut menu = div()
            .id("video-zoom-menu")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .flex()
            .flex_col()
            .min_w(px(180.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(raised)
            .border_1()
            .border_color(pal.line)
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                this.zoom_menu_dismissed_at = Some(ev.position);
                this.close_zoom_menu(cx);
            }));
        for (idx, (command, ftl)) in items.into_iter().enumerate() {
            let Some(command) = command else {
                menu = menu.child(div().my(px(4.0)).h(px(1.0)).w_full().bg(pal.line));
                continue;
            };
            let hover = pal.hover;
            menu = menu.child(
                div()
                    .id(("video-zoom-item", idx))
                    .h(px(24.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .hover(move |s| s.bg(hover))
                    .child(SharedString::from(i18n.get(ftl).into_owned()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.close_zoom_menu(cx);
                            this.execute_video_action(command, Some(window), cx);
                        }),
                    ),
            );
        }
        div().absolute().top_0().left_0().child(
            gpui::deferred(
                gpui::anchored()
                    .anchor(gpui::Anchor::TopLeft)
                    .snap_to_window_with_margin(px(8.0))
                    .child(div().mt(px(24.0)).child(menu)),
            )
            .with_priority(1),
        )
    }

    fn render_volume(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let role = if self.muted { "volume-muted" } else { "volume" };
        let track = self.volume_track(pal, has_video, VOLUME_SLIDER_WIDTH, cx);
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .children(icon(
                role,
                16.0,
                pal.ink(has_video),
                pal.accent_colour,
                window,
                cx,
            ))
            .child(track)
    }

    fn volume_track(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ratio = if self.muted {
            0.0
        } else {
            volume_slider_ratio(self.volume_steps)
        };
        let mut track = slider(
            "video-volume",
            ratio,
            has_video,
            self.slider_drag == Some(SliderDrag::Volume),
            &self.volume_bounds,
            pal,
        )
        .w(px(width))
        .h(px(24.0));
        track = self.volume_value(track, has_video, cx);
        if has_video {
            track = track.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    this.begin_slider_drag(SliderDrag::Volume, ev.position.x, cx);
                }),
            );
        }
        track
    }

    fn begin_slider_drag(&mut self, drag: SliderDrag, x: Pixels, cx: &mut Context<Self>) {
        cx.stop_propagation();
        self.slider_drag = Some(drag);
        self.apply_slider_drag(x, cx);
    }

    fn apply_slider_drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        match self.slider_drag {
            Some(SliderDrag::Seek) => {
                let Some(ratio) = self.seek_bounds.ratio_at(x) else {
                    return;
                };
                let count = self.active_meta(cx).map_or(0, |m| m.frame_count);
                if count > 0 {
                    let target = (ratio * (count - 1) as f32).round() as i64;
                    if target != self.current_frame {
                        self.seek_to_frame(target, cx);
                    }
                }
            }
            Some(SliderDrag::Volume) => {
                if let Some(ratio) = self.volume_bounds.ratio_at(x) {
                    self.set_volume_steps(volume_steps_at_ratio(ratio), cx);
                }
            }
            None => return,
        }
        cx.notify();
    }

    fn end_slider_drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if self.slider_drag.is_none() {
            return;
        }
        self.apply_slider_drag(x, cx);
        if self.slider_drag.take() == Some(SliderDrag::Volume)
            && let Some(handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone())
        {
            let steps = i64::from(self.volume_steps);
            handle.update(cx, |settings, cx| {
                let _ = settings.set(ids::VIDEO_VOLUME, SettingValue::Int(steps), cx);
            });
        }
        cx.notify();
    }

    fn slider_drag_tracker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let on_move = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.dragging() {
                        let _ = on_move
                            .update(cx, |this, cx| this.apply_slider_drag(ev.position.x, cx));
                    }
                });
                let on_up = entity.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _window, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        let _ =
                            on_up.update(cx, |this, cx| this.end_slider_drag(ev.position.x, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

fn active_line_span_ms(cx: &App) -> Option<(i64, i64)> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = ws.active_session(cx)?;
    let line = session.document().line(session.selection().active?)?;
    Some((
        line.start.value.microseconds() / 1_000,
        line.end.value.microseconds() / 1_000,
    ))
}

#[derive(Clone, Copy)]
pub(super) struct TimeFieldProps {
    pub ink: hikari_theme::Colour,
    pub row_id: &'static str,
    pub field_id: &'static str,
    pub time_id: &'static str,
    pub editable_here: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SliderDrag {
    Seek,
    Volume,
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
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let title = SharedString::from(i18n.read(cx).get("options-video").into_owned());
        let mut meta = DockPanelMeta::core_panel(PANEL_VIDEO, title);
        meta.min_size = size(px(240.0), px(180.0));
        meta.preferred_placement = DockPlacement::Left;
        let i18n = i18n.clone();
        let entity = cx.new(|cx| VideoPanelView::new(i18n, cx));
        note_window_panel(&entity, window, cx);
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
const TRANSPORT_READOUT_INDEX: usize = 7;
const OFFER_MIN_TEXT_WIDTH: f32 = 16.0 * 13.0;
const VISUAL_TOOL_BAR_LINE_HEIGHT: f32 = 32.0;
const VIDEO_STAGE_MIN_HEIGHT: f32 = 72.0;

fn transport_min_width(children: &[Bounds<Pixels>]) -> f32 {
    let (Some(first), Some(last)) = (children.first(), children.last()) else {
        return 0.0;
    };
    let readout = children
        .get(TRANSPORT_READOUT_INDEX)
        .map_or(0.0, |b| f32::from(b.size.width));
    f32::from(last.right() - first.left()) - readout
}

fn video_min_body_height() -> f32 {
    SEEK_SLIDER_HEIGHT
        + CONTROLS_SPACING
        + TRANSPORT_MIN_HEIGHT
        + VISUAL_TOOL_BAR_LINE_HEIGHT
        + CONTROLS_SPACING
        + VIDEO_STAGE_MIN_HEIGHT
}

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

fn frame_ms(frame: i64, meta: &VideoSourceMeta) -> Option<i64> {
    (meta.fps.is_finite() && meta.fps > 0.0)
        .then(|| ((frame as f64) * 1_000.0 / meta.fps).round() as i64)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use gpui::{
        AppContext as _, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
        PlatformInput, TestAppContext, VisualTestContext,
    };
    use hikari_settings::{Defaults, SettingValue, ids};
    use hikari_shell::{
        I18nEntity, I18nHandle, LineLoop, MediaSessionChanged, MediaSessionEntity,
        MediaSessionHandle, SettingsEntity, SettingsHandle, install_shell_globals,
    };
    use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition, FullscreenMode};
    use hikari_visual_tools::ZoomModel;

    use super::{VideoPanelView, ZoomPreset, video_volume_gain};
    use crate::source::{VideoFrameSource, VideoSourceMeta};

    struct RecordingSource {
        meta: VideoSourceMeta,
        seeks: Mutex<Vec<i64>>,
        volumes: Mutex<Vec<f32>>,
        play_toggles: Mutex<usize>,
        failed: Mutex<Option<i64>>,
        picture: Mutex<Option<SlowPicture>>,
    }

    #[derive(Clone, Copy)]
    struct SlowPicture {
        shown: i64,
        seeking: bool,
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
                failed: Mutex::new(None),
                picture: Mutex::new(None),
            }
        }

        fn show_slowly(&self, shown: i64, seeking: bool) {
            *self.picture.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(SlowPicture { shown, seeking });
        }

        fn picture(&self) -> Option<SlowPicture> {
            *self.picture.lock().unwrap_or_else(|e| e.into_inner())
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

        fn failed_frame(&self) -> Option<i64> {
            *self.failed.lock().unwrap_or_else(|e| e.into_inner())
        }

        fn poll_vsync(&self, _now: Instant, _pts_us: i64, _playing: bool) -> bool {
            self.picture().is_some_and(|p| !p.seeking)
        }

        fn is_seeking(&self) -> bool {
            self.picture().is_some_and(|p| p.seeking)
        }

        fn presented_frame(&self) -> Option<i64> {
            self.picture().map(|p| p.shown)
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
    fn the_media_session_has_the_shown_frame_and_a_playing_video_keeps_playing(
        cx: &mut TestAppContext,
    ) {
        let media = cx.update(|cx| {
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media.clone()));
            media
        });
        let (_, view, vcx) = setup_video_panel_window(cx);
        let timeline_changes = Rc::new(Cell::new(0));
        let counted = Rc::clone(&timeline_changes);
        let _sub = vcx.update(|_, cx| {
            cx.subscribe(&media, move |_, event: &MediaSessionChanged, _| {
                counted.set(counted.get() + usize::from(event.timeline_changed));
            })
        });
        let session_frame = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            media.read_with(vcx, |media, _| media.current_frame())
        };

        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::new(RecordingSource::new())), cx);
            v.seek_to_frame(40, cx);
        });
        assert_eq!(session_frame(vcx), Some(40));
        view.update(vcx, |v, cx| {
            v.step_frame(1, cx);
            v.set_playing(true, None, cx);
            v.step_frame(1, cx);
        });
        assert_eq!(session_frame(vcx), Some(41));
        media.read_with(vcx, |media, _| {
            assert!(media.is_playing());
            assert_eq!(media.clock().anchor_pts_us(), 41 * 40_000);
        });
        view.update(vcx, |v, cx| v.set_playing(false, None, cx));
        assert_eq!(session_frame(vcx), Some(41));
        media.read_with(vcx, |media, _| {
            assert!(!media.is_playing());
            assert_eq!(media.clock().anchor_pts_us(), 41 * 40_000);
        });
        view.update(vcx, |v, cx| v.set_playing(true, None, cx));
        assert_eq!(session_frame(vcx), Some(41));
        assert_eq!(timeline_changes.get(), 0);
        view.read_with(vcx, |v, _| assert!(v.is_playing()));

        media.update(vcx, |media, cx| media.set_current_frame(Some(7), cx));
        assert_eq!(session_frame(vcx), Some(7));
        view.read_with(vcx, |v, _| {
            assert_eq!(v.current_frame(), 7);
            assert!(!v.is_playing());
        });
    }

    #[gpui::test]
    fn a_played_line_and_the_media_session_wait_for_the_picture_of_a_seek(cx: &mut TestAppContext) {
        let media = cx.update(|cx| {
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media.clone()));
            media
        });
        let (_, view, vcx) = setup_video_panel_window(cx);
        let source = Arc::new(RecordingSource::new());
        let poll = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            view.update(vcx, |v, cx| {
                v.poll_vsync_now(cx);
                v.is_playing()
            })
        };

        source.show_slowly(900, true);
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as _), cx);
            assert!(v.play_span(4_000, 4_200, None, cx));
        });
        assert!(poll(vcx), "frame 900 is not part of the line");
        source.show_slowly(100, false);
        assert!(poll(vcx));
        source.show_slowly(104, false);
        assert!(!poll(vcx), "the line ends after frame 104");

        source.show_slowly(104, true);
        view.update(vcx, |v, cx| v.seek_to_frame(10, cx));
        vcx.run_until_parked();
        let session_frame =
            |vcx: &mut VisualTestContext| media.read_with(vcx, |media, _| media.current_frame());
        assert_eq!(session_frame(vcx), Some(104));
        source.show_slowly(10, false);
        vcx.executor().advance_clock(super::PICTURE_POLL_INTERVAL);
        vcx.run_until_parked();
        assert_eq!(session_frame(vcx), Some(10));
        view.read_with(vcx, |v, _| assert!(v.picture_wait.is_none()));
    }

    #[gpui::test]
    fn a_loop_asked_for_by_another_panel_plays_until_a_pause_or_a_seek(cx: &mut TestAppContext) {
        let media = cx.update(|cx| {
            let media = cx.new(|_| MediaSessionEntity::new());
            cx.set_global(MediaSessionHandle(media.clone()));
            media
        });
        let (_, view, vcx) = setup_video_panel_window(cx);
        let source = Arc::new(RecordingSource::new());
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as Arc<dyn VideoFrameSource>), cx);
        });
        let shows = |frame| source.show_slowly(frame, false);
        let state = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            let plays = view.read_with(vcx, |v, _| v.is_playing());
            (plays, media.read_with(vcx, |media, _| media.video_loops()))
        };
        let mut line = LineLoop::default();

        vcx.update(|_, cx| line.start((1_000, 2_000), cx));
        assert_eq!(state(vcx), (true, true));
        view.update(vcx, |v, cx| {
            shows(48);
            v.poll_vsync_now(cx);
            assert_eq!(*source.seeks.lock().expect("lock"), [25]);
            shows(49);
            v.poll_vsync_now(cx);
            assert_eq!(*source.seeks.lock().expect("lock"), [25, 25]);
            shows(25);
        });
        assert_eq!(state(vcx), (true, true));

        view.update(vcx, |v, cx| v.seek_to_frame(300, cx));
        assert_eq!(state(vcx), (true, false));

        vcx.update(|_, cx| line.start((1_000, 2_000), cx));
        assert_eq!(state(vcx), (true, true));
        vcx.update(|_, cx| line.stop(cx));
        assert_eq!(state(vcx), (false, false));
    }

    #[gpui::test]
    fn a_tap_on_the_seek_bar_released_before_the_next_frame_ends_the_drag(cx: &mut TestAppContext) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::new(RecordingSource::new())), cx);
        });
        vcx.run_until_parked();
        let bounds = view
            .read_with(vcx, |v, _| v.seek_bounds.bounds())
            .expect("the seek bar is drawn");
        let tapped = bounds.center();
        vcx.update(|window, cx| {
            let press = MouseDownEvent {
                button: MouseButton::Left,
                position: tapped,
                click_count: 1,
                ..Default::default()
            };
            let release = MouseUpEvent {
                button: MouseButton::Left,
                position: tapped,
                click_count: 1,
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::MouseDown(press), cx);
            window.dispatch_event(PlatformInput::MouseUp(release), cx);
        });
        vcx.run_until_parked();
        let shown = view.read_with(vcx, |v, _| {
            assert_eq!(v.slider_drag, None);
            v.current_frame()
        });
        assert!((499..=500).contains(&shown), "{shown}");
        vcx.simulate_mouse_move(bounds.origin, None, Modifiers::default());
        view.read_with(vcx, |v, _| assert_eq!(v.current_frame(), shown));
    }

    #[gpui::test]
    fn fullscreen_settings_apply_live_and_on_entry(cx: &mut TestAppContext) {
        let (settings, view, vcx) = setup_video_panel_window(cx);

        settings.update(vcx, |s, cx| {
            s.set(ids::VIDEO_FULLSCREEN_OPENS_IN, SettingValue::Int(0), cx)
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
            assert_eq!(v.fullscreen_mode(), FullscreenMode::Simple);
            assert!(!v.fullscreen_bar_shown());
            assert!(v.fullscreen_pointer_hidden());
            assert!(v.fullscreen_overlays_shown());
            assert!(v.paint_stats().cursor_hidden);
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
            s.set(ids::VIDEO_FULLSCREEN_OPENS_IN, SettingValue::Int(1), cx)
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
            assert_eq!(v.fullscreen_mode(), FullscreenMode::Simple);
        });

        view.update(vcx, |v, cx| {
            v.toggle_fullscreen(cx);
            v.toggle_fullscreen(cx);
        });
        view.read_with(vcx, |v, _| {
            assert_eq!(v.fullscreen_mode(), FullscreenMode::Typesetting);
            assert!(!v.fullscreen_pointer_hidden());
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
            s.set(ids::VIDEO_VOLUME, SettingValue::Int(-40), cx)
                .unwrap();
            s.set(ids::VIDEO_ZOOM_MODEL, SettingValue::Int(1), cx)
                .unwrap();
        });
        vcx.run_until_parked();

        view.read_with(vcx, |v, _| {
            assert_eq!(v.zoom_preset(), ZoomPreset::Percent200);
            assert!((v.zoom() - 2.0).abs() < 1e-6);
            assert!(v.pause_on_click());
            assert_eq!(v.volume_steps(), -40);
            assert!((f64::from(v.volume()) - video_volume_gain(-40)).abs() < 1e-6);
            assert_eq!(v.scroll_settings().model, ZoomModel::Legacy);
        });
        assert_eq!(
            source
                .volumes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_slice(),
            &[video_volume_gain(-40) as f32]
        );

        view.update(vcx, |v, cx| {
            v.seek_to_ms(2_001, cx);
            assert_eq!(v.current_frame(), 51);
            v.seek_to_end_ms(2_000, cx);
            assert_eq!(v.current_frame(), 49);
        });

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
    #[gpui::test]
    fn jump_to_edits_the_time_as_text_and_pauses_on_the_frame_it_names(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (_, view, vcx) = setup_video_panel_window(cx);
        let source = Arc::new(RecordingSource::new());
        view.update_in(vcx, |v, window, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as Arc<dyn VideoFrameSource>), cx);
            v.toggle_play_pause(window, cx);
            assert!(v.open_jump_to(cx));
        });
        vcx.run_until_parked();

        vcx.simulate_input("0:0x.5");
        vcx.simulate_keystrokes("enter");
        assert!(view.read_with(vcx, |v, _| v.is_jump_to_open()));
        assert!(source.seeks.lock().unwrap().is_empty());

        vcx.simulate_keystrokes("left left backspace 2 enter");
        view.read_with(vcx, |v, _| {
            assert!(!v.is_jump_to_open());
            assert!(!v.is_playing());
        });
        assert_eq!(*source.seeks.lock().unwrap(), [62]);
    }

    #[gpui::test]
    fn an_undecodable_frame_stops_playback_and_is_reported_once_per_video(cx: &mut TestAppContext) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        let notices = Rc::new(Cell::new(0));
        let posted = Rc::clone(&notices);
        vcx.update(|_, cx| {
            hikari_shell::set_app_log_sink(cx, move |_, _| posted.set(posted.get() + 1));
        });
        for (video, expected) in [("a.mkv", 1), ("a.mkv", 1), ("b.mkv", 2)] {
            let mut source = RecordingSource::new();
            source.meta.path_label = video.to_owned();
            source.failed = Mutex::new(Some(7));
            view.update(vcx, |v, cx| {
                v.set_frame_source(Some(Arc::new(source)), cx);
                v.toggle_play_pause_opt(None, cx);
                v.poll_vsync_now(cx);
                assert!(!v.is_playing());
            });
            assert_eq!(notices.get(), expected);
        }
    }
}
