use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Bounds, ClickEvent,
    ClipboardItem, Context, DispatchPhase, Div, Entity, EventEmitter, FocusHandle, Focusable,
    Image, ImageFormat, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point,
    Render, ScrollDelta, ScrollEvent, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, Window, canvas, div, px, size,
};
use hikari_a11y::ControlA11yExt;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelInfo,
    PanelState,
};
use hikari_i18n::FluentArgs;
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, HkTooltip as _, ProgressBar, focus_outline, tab_focused,
    with_tooltip_content,
};
use hikari_shell::{
    CommandRegistry, EmptyStateView, FULLSCREEN_BAR_COMMAND, GeneratedLinesStore, HotkeyWindow,
    I18nEntity, Keymap, KeymapChanged, KeymapHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, ManualInputSurface, MediaSessionChanged, PanelDescriptor,
    PanelRegistration, PanelRegistrationStore, PlayingWindow, SELECT_GENERATED_AT,
    SHOW_GENERATED_LINES, SettingsChanged, SettingsHandle, ShellPreferences,
    ShowFocusedContextMenu, VideoFullscreenControl, VideoFullscreenRequest, VideoFullscreenState,
    VideoOverlayOutcome, VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, VideoRequest,
    VideoToolChrome, VideoToolChromeFactory, VideoWheelEvent, WorkspaceHandle, active_theme,
    colour_to_rgba, command_window, generated_lines, is_playback_taken, key_dispatch_context,
    media_session_in, note_manual_user_input, note_window_panel, open_shortcut_gesture,
    picture_shows_generated_lines, program_direction, run_timing_key, shared_session,
    shown_session, shows_generated_lines, take_playback, window_or_app_value,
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
use hikari_video::view_model::{video_volume_gain, video_volume_key_step, video_volume_wheel_step};
use hikari_video_panel_fit::{Size as FitSize, SnapAxis, has_no_bars};
use hikari_visual_tools::ScrollAction;
use hikari_workspace::RecentFiles;
use serde_json::json;

use crate::commands::video_panel_in;
use crate::context_menu::{
    FULLSCREEN_BAR_MODE, FULLSCREEN_BAR_POSITION, FULLSCREEN_ON_MONITOR, FULLSCREEN_SETTINGS,
    VideoContextMenuInputs, VideoContextMenuModel, VideoFilterEntry, build_video_context_menu,
    fullscreen_bar_rows, video_panel_menu,
};
use crate::fit::{
    VideoResizeSink, VideoResizeSinkHandle, VideoScrollSettings, compute_snapped_panel_size,
    compute_wheel_panel_size,
};
use crate::hud::{TransportIconDescriptor, build_transport_icons, format_video_timecode};
use crate::snapshot::{UnsavedSnapshot, VideoSnapshot, VideoSnapshotMode};
use crate::source::{
    DummyVideoFrameSource, VideoFrameSource, VideoFrameSourceHandle, VideoMatrixChoice,
    VideoSourceMeta,
};
use crate::stage::{FitTrigger, StagePaintInput, StagePaintStats, StageShared, VideoStageElement};
use crate::transport::{
    CONTROLS_SPACING, SEEK_SLIDER_HEIGHT, SliderBounds, TRANSPORT_MIN_HEIGHT, TransportPalette,
    icon, icon_button, slider,
};

mod chapter_marks;
mod chrome_cache;
mod cover;
mod fullscreen_overlays;
mod fullscreen_strip;
mod fullscreen_window;
mod jump_to;
mod readouts;
mod slider_values;
mod typesetting_regions;
mod zoom;

use chapter_marks::ChapterMarksCache;
pub use chapter_marks::{ChapterMark, mark_chapters};
use chrome_cache::{
    FrameReadoutCache, PaletteKey, TransportButtonsSnapshot, VideoTransportButtonsView,
    VideoVolumeView, VolumeControlSnapshot,
};
use fullscreen_overlays::FullscreenHint;
pub use fullscreen_strip::OUTPUT_MENU_COMMAND;
use jump_to::{JumpToField, TIME_TEXT_SIZE, TypesettingTime, time_line_height};
use typesetting_regions::TypesettingRegions;

pub use fullscreen_window::{
    FULLSCREEN_BAR_IDLE_MS, FullscreenLeave, VideoFullscreenLeaveFn, VideoFullscreenLeaveHandler,
    VideoFullscreenOpener, VideoFullscreenOpenerFn, VideoFullscreenRoot, VideoMonitors,
    install_video_fullscreen_leave_handler, install_video_fullscreen_opener, video_fullscreen_root,
};

/// Stable dock registration name for the core Video panel.
pub const PANEL_VIDEO: &str = "video";
/// gpui reports three lines for one notch of a mouse wheel.
const WHEEL_LINES_PER_NOTCH: f64 = 3.0;

const PAN_THRESHOLD: f64 = 3.0;
const RECENT_FILES_SHOWN: usize = 20;
const PICTURE_POLL_INTERVAL: Duration = Duration::from_millis(8);
const REST_AFTER: Duration = Duration::from_secs(3);
const SLOW_SEEK: Duration = Duration::from_millis(250);
const STEP_PAUSE: Duration = Duration::from_millis(16);

fn wheel_notches(ev: &ScrollEvent) -> (f64, f64) {
    match ev.delta {
        ScrollDelta::Lines(delta) => (
            f64::from(delta.x) / WHEEL_LINES_PER_NOTCH,
            f64::from(delta.y) / WHEEL_LINES_PER_NOTCH,
        ),
        ScrollDelta::Pixels(delta) => (f64::from(delta.x) / 40.0, f64::from(delta.y) / 40.0),
    }
}

fn whole_notches(rest: &mut f64, turned: f64) -> i32 {
    if turned * *rest < 0.0 {
        *rest = 0.0;
    }
    *rest += turned;
    let notches = rest.trunc();
    *rest -= notches;
    notches as i32
}

pub(crate) fn set_integer(id: &'static str, value: i64, cx: &mut App) {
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
    shell: WindowId,
    focus_handle: FocusHandle,
    seek_focus: FocusHandle,
    fullscreen_focus_handle: FocusHandle,
    typesetting_regions: TypesettingRegions,
    fullscreen_time: Entity<TypesettingTime>,
    copying_snapshot: Option<Task<()>>,
    main_window: Option<AnyWindowHandle>,
    fullscreen_window: Option<AnyWindowHandle>,
    fullscreen_idle_task: Option<Task<()>>,
    fullscreen_hint: FullscreenHint,
    fullscreen_hint_task: Option<Task<()>>,
    fullscreen_last_pointer: Option<Point<Pixels>>,
    i18n: Entity<I18nEntity>,
    stage: Rc<RefCell<StageShared>>,
    local_source: Option<Arc<dyn VideoFrameSource>>,
    local_resize_sink: Option<Arc<dyn VideoResizeSink>>,
    reported_min_body_width: Rc<Cell<f32>>,
    association_offer: Option<AssociationOfferPrompt>,
    has_audio_tracks: bool,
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
    stopped: bool,
    last_video_open_plan: VideoOpenPlan,
    logged_directshow_fallback: bool,
    last_missing_subtitle_provider: String,
    backend_fallback_logs: Vec<String>,
    aspect_choice: AspectChoice,
    fitted_shape: Option<f64>,
    matrix_choice: VideoMatrixChoice,
    fullscreen: bool,
    playing: bool,
    current_frame: i64,
    media_frame_seen: Option<i64>,
    media_playing_seen: Option<bool>,
    seek_settle: Option<Task<()>>,
    picture_wait: Option<Task<()>>,
    rest_wait: Option<Task<()>>,
    step_pause: Option<Task<()>>,
    held_back_steps: i64,
    seek_is_slow: bool,
    pts_ms: i64,
    volume: f32,
    volume_steps: i32,
    muted: bool,
    middle_drag_anchor: Option<Point2D>,
    stage_grab: bool,
    stage_hovered: bool,
    middle_drag_moved: bool,
    wheel_rest: f64,
    render_cost_shown: bool,
    jump_to: JumpToField,
    zoom_menu: Option<Subscription>,
    zoom_readout_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pinch_scale: f64,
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
    cover: cover::CoverState,
    locale_gen: u64,
    keymap_gen: u64,
    transport_buttons_view: Entity<VideoTransportButtonsView>,
    volume_view: Entity<VideoVolumeView>,
    transport_buttons_render_gen: u64,
    volume_render_gen: u64,
    frame_readout_cache: FrameReadoutCache,
    chapter_marks_cache: ChapterMarksCache,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for VideoPanelView {}

impl Focusable for VideoPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn top_bar(id: &'static str, dir: LayoutDirection, pal: &TransportPalette) -> Stateful<Div> {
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
        .flex_row_for(dir)
        .items_center()
        .gap(px(6.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

impl VideoPanelView {
    /// A Video panel for the shell window `shell`.
    pub fn new(shell: WindowId, i18n: Entity<I18nEntity>, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe_global::<PlayingWindow>(|this, cx| {
            if this.playing && is_playback_taken(this.shell, cx) {
                this.toggle_play_pause_opt(None, cx);
            }
        }));
        subscriptions.push(
            cx.subscribe(&i18n, |this, _i18n, _event: &LocaleChanged, cx| {
                this.locale_gen = this.locale_gen.wrapping_add(1);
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
        ) = if let Some(settings_handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(
                &settings_handle,
                |this, entity, event: &SettingsChanged, cx| {
                    if event.is_only_about("audio.") {
                        return;
                    }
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
            )
        } else {
            (
                VideoScrollSettings::default(),
                FullscreenSettings::default(),
                false,
                true,
                false,
                0,
            )
        };

        if let Some(media_handle) = media_session_in(shell, cx) {
            subscriptions.push(cx.subscribe(
                &media_handle,
                |this, _, request: &VideoRequest, cx| {
                    this.carry_out(*request, cx);
                },
            ));
            subscriptions.push(cx.subscribe(
                &media_handle,
                |this, entity, event: &MediaSessionChanged, cx| {
                    let starts = event.clock_changed && entity.read(cx).is_playing();
                    if starts && !this.playing {
                        take_playback(this.shell, cx);
                    }
                    let media = entity.read(cx);
                    if event.clock_changed {
                        this.playing = media.is_playing();
                    }
                    let clock_plays = media.is_playing();
                    let frame = media.current_frame();
                    if event.frame_changed
                        && !event.clock_changed
                        && !event.timeline_changed
                        && !event.preview_changed
                        && !event.fonts_changed
                        && frame == this.media_frame_seen
                        && this.media_playing_seen == Some(clock_plays)
                    {
                        return;
                    }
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
                |this, _entity, _event: &KeymapChanged, cx| {
                    this.keymap_gen = this.keymap_gen.wrapping_add(1);
                    cx.notify();
                },
            ));
        }

        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&workspace, |_, _, cx| cx.notify()));
        }
        if let Some(shared) = shared_session(shell, cx) {
            subscriptions.push(cx.observe(&shared, |_, _, cx| cx.notify()));
        }

        let generated = GeneratedLinesStore::global(cx);
        subscriptions.push(cx.observe(&generated, |_, _, cx| cx.notify()));

        subscriptions.push(cx.observe_self(|this, cx| {
            this.report_shown_frame(cx);
            this.await_picture(cx);
        }));

        cx.on_release(|this, cx| this.teardown(cx)).detach();

        let volume_bounds = SliderBounds::default();
        let panel_weak = cx.weak_entity();
        let transport_buttons_view =
            cx.new(|_| VideoTransportButtonsView::new(panel_weak.clone(), i18n.clone()));
        let volume_view =
            cx.new(|_| VideoVolumeView::new(panel_weak, i18n.clone(), volume_bounds.clone()));

        Self {
            shell,
            focus_handle: cx.focus_handle(),
            seek_focus: cx.focus_handle().tab_stop(true),
            fullscreen_focus_handle: cx.focus_handle(),
            typesetting_regions: TypesettingRegions::new(cx),
            fullscreen_time: {
                let panel = cx.weak_entity();
                cx.new(|_| TypesettingTime(panel))
            },
            copying_snapshot: None,
            main_window: None,
            fullscreen_window: None,
            fullscreen_idle_task: None,
            fullscreen_hint: FullscreenHint::Hidden,
            fullscreen_hint_task: None,
            fullscreen_last_pointer: None,
            i18n,
            stage: Rc::new(RefCell::new(StageShared::default())),
            local_source: None,
            local_resize_sink: None,
            reported_min_body_width: Rc::default(),
            association_offer: None,
            has_audio_tracks: false,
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
            stopped: false,
            last_video_open_plan: VideoOpenPlan::default(),
            logged_directshow_fallback: false,
            last_missing_subtitle_provider: String::new(),
            backend_fallback_logs: Vec::new(),
            aspect_choice: AspectChoice::Auto,
            fitted_shape: None,
            matrix_choice: VideoMatrixChoice::Auto,
            fullscreen: false,
            playing: false,
            current_frame: 0,
            media_frame_seen: None,
            media_playing_seen: None,
            seek_settle: None,
            picture_wait: None,
            rest_wait: None,
            step_pause: None,
            held_back_steps: 0,
            seek_is_slow: false,
            pts_ms: 0,
            volume: video_volume_gain(initial_volume_steps) as f32,
            volume_steps: initial_volume_steps,
            muted: false,
            middle_drag_anchor: None,
            stage_grab: false,
            stage_hovered: false,
            middle_drag_moved: false,
            wheel_rest: 0.0,
            render_cost_shown: initial_render_cost_visible,
            jump_to: JumpToField::default(),
            zoom_menu: None,
            zoom_readout_bounds: Rc::default(),
            pinch_scale: 1.0,
            context_menu_open: false,
            seek_bounds: SliderBounds::default(),
            volume_bounds,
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
            cover: cover::CoverState::default(),
            locale_gen: 0,
            keymap_gen: 0,
            transport_buttons_view,
            volume_view,
            transport_buttons_render_gen: 0,
            volume_render_gen: 0,
            frame_readout_cache: FrameReadoutCache::default(),
            chapter_marks_cache: ChapterMarksCache::default(),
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
        let prev_always_fit = self.scroll_settings.always_fit;
        let prev_volume = self.volume;
        let win = WindowId(0);
        self.scroll_settings = VideoScrollSettings::from_settings(settings);
        self.fullscreen_settings = FullscreenSettings::from_settings(settings);
        self.pause_on_click = settings.boolean(ids::VIDEO_PAUSE_ON_CLICK, win);
        self.show_progress_bar = settings.boolean(ids::VIDEO_PROGRESS_BAR, win);
        self.render_cost_shown = settings.boolean(ids::VIDEO_RENDER_COST, win);
        self.volume_steps = volume_steps_from_setting(settings.integer(ids::VIDEO_VOLUME, win));
        self.volume = video_volume_gain(self.volume_steps) as f32;
        if (self.volume - prev_volume).abs() > f32::EPSILON
            && let Some(source) = self.active_source(cx)
        {
            source.on_volume_changed(self.heard_volume());
        }
        if (!prev_snap && self.scroll_settings.snap_enabled())
            || (!prev_always_fit && self.scroll_settings.always_fit)
        {
            let mut stage = self.stage.borrow_mut();
            stage.window_resize_settling = false;
            stage.request_fit(FitTrigger::Explicit);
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
        }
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
        let prev_snap = self.scroll_settings.snap_enabled();
        let prev_always_fit = self.scroll_settings.always_fit;
        self.scroll_settings = settings;
        if (!prev_snap && settings.snap_enabled()) || (!prev_always_fit && settings.always_fit) {
            let mut stage = self.stage.borrow_mut();
            stage.window_resize_settling = false;
            stage.request_fit(FitTrigger::Explicit);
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
            menu_open: self.context_menu_open || self.zoom_menu.is_some() || self.is_jump_to_open(),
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
        if !self.has_video(cx) {
            return false;
        }
        let next = video_volume_key_step(self.volume_steps, up);
        self.change_volume(next, cx)
    }

    pub fn step_volume_wheel(&mut self, steps: i32, cx: &mut Context<Self>) -> bool {
        if steps == 0 || !self.has_video(cx) {
            return false;
        }
        let next = video_volume_wheel_step(self.volume_steps, steps);
        self.change_volume(next, cx)
    }

    fn change_volume(&mut self, steps: Option<i32>, cx: &mut Context<Self>) -> bool {
        let Some(steps) = steps else {
            return false;
        };
        self.set_volume_steps(steps, cx);
        set_integer(ids::VIDEO_VOLUME, i64::from(steps), cx);
        true
    }

    pub fn zoom_readout_text(&self, cx: &App) -> String {
        self.zoom_label(cx).to_string()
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

    pub fn render_cost_shown(&self) -> bool {
        self.render_cost_shown
    }

    pub fn toggle_render_cost(&mut self, cx: &mut Context<Self>) -> bool {
        let visible = !self.render_cost_shown;
        self.render_cost_shown = visible;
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
            let mut files = RecentFiles::new();
            if let Some(settings) = cx.try_global::<SettingsHandle>() {
                files.set(settings.0.read(cx).list(id, WindowId(0)));
            }
            let shown = files.entries().iter().take(RECENT_FILES_SHOWN);
            shown.cloned().collect()
        };
        build_video_context_menu(VideoContextMenuInputs {
            opened: self.context_menu_open,
            has_video: self.active_meta(cx).is_some(),
            has_audio_tracks: self.has_audio_tracks,
            has_chapters: media_session_in(self.shell, cx)
                .is_some_and(|media| !media.read(cx).timeline().chapters().is_empty()),
            is_playing: self.playing,
            is_zoomed: self.is_zoomed_or_panned(),
            is_fullscreen: self.fullscreen,
            render_cost_visible: self.render_cost_shown,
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

    /// Copies a snapshot of the shown frame and returns its size.
    pub fn copy_snapshot(&self, mode: VideoSnapshotMode, cx: &App) -> Result<(u32, u32), String> {
        let snapshot = self.capture_snapshot(mode, cx)?;
        let size = (snapshot.width, snapshot.height);
        write_picture_to_clipboard(snapshot.encode_png()?, cx);
        Ok(size)
    }

    /// Like [`Self::copy_snapshot`], but the picture reaches the clipboard a moment later unless
    /// another one is copied first.
    pub fn copy_snapshot_in_background(
        &mut self,
        mode: VideoSnapshotMode,
        cx: &mut Context<Self>,
    ) -> Result<(u32, u32), String> {
        let snapshot = self.capture_snapshot(mode, cx)?;
        let size = (snapshot.width, snapshot.height);
        let png = cx.background_spawn(async move { snapshot.encode_png() });
        self.copying_snapshot = Some(cx.spawn(async move |_, cx| match png.await {
            Ok(png) => cx.update(|cx| write_picture_to_clipboard(png, cx)),
            Err(err) => eprintln!("copying a snapshot failed: {err}"),
        }));
        Ok(size)
    }

    /// Takes a snapshot of the shown frame and creates its file beside the video.
    pub fn new_snapshot_file(
        &self,
        mode: VideoSnapshotMode,
        cx: &App,
    ) -> Result<UnsavedSnapshot, String> {
        let snapshot = self.capture_snapshot(mode, cx)?;
        let path = self
            .active_source(cx)
            .and_then(|source| source.next_snapshot_path())
            .ok_or("the video has no folder to save to")?;
        UnsavedSnapshot::create(snapshot, path)
    }

    /// The shown frame in `mode`.
    pub fn capture_snapshot(
        &self,
        mode: VideoSnapshotMode,
        cx: &App,
    ) -> Result<VideoSnapshot, String> {
        self.active_source(cx)
            .and_then(|source| source.snapshot(mode))
            .ok_or_else(|| "no paused video frame to take".to_owned())
    }

    fn seek_bar_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        note_manual_user_input(ManualInputSurface::Video, cx);
        let last_frame = self
            .active_meta(cx)
            .map_or(0, |m| m.frame_count.saturating_sub(1).max(0));
        let target = match ev.keystroke.key.as_str() {
            "left" => {
                self.step_by_key(-1, cx);
                None
            }
            "right" => {
                self.step_by_key(1, cx);
                None
            }
            "pageup" => self.adjacent_keyframe(false),
            "pagedown" => self.adjacent_keyframe(true),
            "home" => Some(0),
            "end" => Some(last_frame),
            _ => return,
        };
        if let Some(frame) = target {
            self.seek_to_frame(frame, cx);
        }
        cx.stop_propagation();
    }

    fn active_source(&self, cx: &App) -> Option<Arc<dyn VideoFrameSource>> {
        self.local_source.clone().or_else(|| {
            window_or_app_value::<VideoFrameSourceHandle>(self.shell, cx).map(|h| Arc::clone(&h.0))
        })
    }

    fn active_resize_sink(&self, cx: &App) -> Option<Arc<dyn VideoResizeSink>> {
        self.local_resize_sink.clone().or_else(|| {
            window_or_app_value::<VideoResizeSinkHandle>(self.shell, cx).map(|h| Arc::clone(&h.0))
        })
    }

    fn active_meta(&self, cx: &App) -> Option<VideoSourceMeta> {
        self.active_source(cx).and_then(|s| s.metadata())
    }

    fn shown_height_over_width(&self, cx: &App) -> Option<f64> {
        self.active_meta(cx)?
            .fit_aspect_height_over_width(self.aspect_choice.override_ratio())
    }

    fn ask_fit_for_new_shape(&mut self, cx: &App) {
        let shape = self.shown_height_over_width(cx);
        if self.fitted_shape != shape {
            self.fitted_shape = shape;
            let mut stage = self.stage.borrow_mut();
            stage.window_resize_settling = false;
            stage.request_fit(FitTrigger::Explicit);
        }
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

    fn shortcut_text(&self, action: &str, cx: &App) -> Option<String> {
        let window = Some(HotkeyWindow::Video);
        let keys = match (&self.local_keymap, cx.try_global::<KeymapHandle>()) {
            (Some(keymap), _) => keymap.display_shortcut_for(action, window),
            (None, Some(keymap)) => keymap.0.read(cx).display_shortcut_for(action, window),
            (None, None) => None,
        };
        keys.filter(|keys| !keys.is_empty())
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

    /// Whether the video's menu lists the audio tracks of the shown video.
    pub fn set_has_audio_tracks(&mut self, has_audio_tracks: bool) {
        self.has_audio_tracks = has_audio_tracks;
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
            top_bar("video-indexing", program_direction(cx), pal)
                .child(title.clone())
                .child(
                    div().flex_1().child(
                        ProgressBar::new("video-indexing-progress", indexing.fraction)
                            .aria_label(title),
                    ),
                )
                .child(
                    Button::new("video-cancel-indexing", self.t("video-cancel", cx)).on_click(
                        |_, window, cx| {
                            window.defer(cx, |window, cx| {
                                let _ = CommandRegistry::dispatch_global(
                                    CANCEL_VIDEO_OPEN_COMMAND,
                                    &json!({}),
                                    Some(window),
                                    cx,
                                );
                            });
                        },
                    ),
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
            .flex_row_for(program_direction(cx))
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        if !report_only {
            let panel = cx.entity().downgrade();
            actions = actions.child(
                CheckBox::new(
                    "video-association-apply-to-all",
                    self.t("documents-apply-to-all", cx),
                )
                .checked(self.offer_apply_to_all)
                .on_toggle(move |checked, _, cx| {
                    let _ = panel.update(cx, |panel, cx| {
                        panel.offer_apply_to_all = checked;
                        cx.notify();
                    });
                }),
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
            actions = actions.child(Button::new(id, label).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.answer_association_offer(answer, window, cx);
                },
            )));
        }
        Some(
            top_bar("video-association-offer", program_direction(cx), pal)
                .flex_wrap()
                .p(px(8.0))
                .gap(px(5.0))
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

    pub fn set_aspect_choice(&mut self, choice: AspectChoice, cx: &mut Context<Self>) {
        self.aspect_choice = choice;
        if let Some(source) = self.active_source(cx) {
            source.on_aspect_override_changed(choice.override_ratio());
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
        if !self.fullscreen {
            self.show_fullscreen_hint(cx);
            let mut stage = self.stage.borrow_mut();
            stage.docked_view = Some(stage.view.clone());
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
        self.stage.borrow_mut().clear_fit();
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

    /// Seeks to `frame` only when video is loaded and `frame` differs from the current one.
    pub fn follow_seek_to_frame(&mut self, frame: i64, cx: &mut Context<Self>) -> bool {
        if !self.has_video(cx) {
            return false;
        }
        let max_frame = self
            .active_meta(cx)
            .map_or(i64::MAX, |m| m.frame_count.saturating_sub(1).max(0));
        let clamped = frame.clamp(0, max_frame);
        if clamped == self.current_frame && !self.playing {
            return false;
        }
        self.seek_to_frame(clamped, cx);
        true
    }

    /// Seeks to the first frame at or after `ms` only when that frame differs from the current one.
    pub fn follow_seek_to_ms(&mut self, ms: i64, cx: &mut Context<Self>) -> bool {
        if !self.has_video(cx) {
            return false;
        }
        let frame = self.first_frame_at_ms(ms, cx);
        self.follow_seek_to_frame(frame, cx)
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
            self.play_on_to_the_end(cx);
            self.vsync_driver = None;
            self.adopt_presented_frame(cx);
            if let Some(source) = self.active_source(cx) {
                source.on_play_pause_requested();
            }
            self.rest_later(cx);
        }
        self.fullscreen = false;
        self.fullscreen_monitor = None;
        self.hide_fullscreen_hint();
        self.fullscreen_idle_task = None;
        self.fullscreen_bar_awake = false;
        self.fullscreen_last_pointer = None;
        self.fullscreen_pointer_over_bar = false;
        self.context_menu_open = false;
        self.zoom_menu = None;
        self.slider_drag = None;
        let shape = self.shown_height_over_width(cx);
        let same_shape = self.fitted_shape == shape;
        self.fitted_shape = shape;
        {
            let mut stage = self.stage.borrow_mut();
            stage.fit_trigger = (!same_shape).then_some(FitTrigger::Explicit);
            if let Some(mut docked_view) = stage.docked_view.take()
                && stage.view.has_video()
                && docked_view.has_video()
                && stage.view.frame_width() == docked_view.frame_width()
                && stage.view.frame_height() == docked_view.frame_height()
                && stage.view.own_aspect_ratio() == docked_view.own_aspect_ratio()
            {
                if docked_view.aspect_ratio() != stage.view.aspect_ratio() {
                    docked_view.set_aspect_ratio(stage.view.aspect_ratio());
                }
                stage.view = docked_view;
            }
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
            self.tool_chrome = VideoToolChromeFactory::build(self.shell, cx);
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
                    self.focus_picture(window, cx);
                    cx.notify();
                }
            }
            VideoFullscreenRequest::Leave => self.exit_fullscreen_in_window(window, cx),
            VideoFullscreenRequest::FocusPicture => self.focus_picture(window, cx),
        }
        self.fullscreen_state(cx)
    }

    fn focus_picture(&self, window: Option<&mut Window>, cx: &mut App) {
        let Some(window) = window else {
            return;
        };
        let focus = if self.is_fullscreen_window(window) {
            &self.fullscreen_focus_handle
        } else {
            &self.focus_handle
        };
        window.focus(focus, cx);
    }

    pub fn set_playing(
        &mut self,
        playing: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.playing = playing;
        if playing {
            take_playback(self.shell, cx);
        }
        if playing && let Some(win) = window {
            self.schedule_vsync_tick(win, cx);
        }
        cx.notify();
    }

    pub fn toggle_play_pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_play_pause_opt(Some(window), cx);
    }

    pub fn toggle_play_pause_opt(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.toggle_play_pause_bounded(None, window, cx);
    }

    fn toggle_play_pause_bounded(
        &mut self,
        end_ms: Option<i64>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if !self.playing && !self.has_video(cx) {
            return;
        }
        self.playing = !self.playing;
        self.stopped &= !self.playing;
        self.play_on_to_the_end(cx);
        if self.playing {
            take_playback(self.shell, cx);
        } else {
            self.adopt_presented_frame(cx);
        }
        if let Some(source) = self.active_source(cx) {
            source.set_play_end_ms(self.playing.then_some(end_ms).flatten());
            source.on_play_pause_requested();
        }
        if self.playing
            && let Some(win) = window
        {
            self.schedule_vsync_tick(win, cx);
        }
        cx.notify();
    }

    /// Back to the first frame: pauses a playing video there, and plays a paused one from there.
    pub fn restart_toggled(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            self.toggle_play_pause_opt(None, cx);
            self.seek_to_frame(0, cx);
        } else {
            self.seek_to_frame(0, cx);
            self.toggle_play_pause_opt(None, cx);
        }
    }

    fn play_on_to_the_end(&mut self, cx: &App) {
        self.play_until_ms = None;
        self.loop_span_ms = None;
        if let Some(source) = self.active_source(cx) {
            source.set_play_end_ms(None);
        }
    }

    pub fn stop_playback(&mut self, cx: &mut Context<Self>) {
        self.playing = false;
        self.stopped = true;
        self.play_on_to_the_end(cx);
        if let Some(source) = self.active_source(cx) {
            source.on_stop_requested();
        }
        self.held_back_steps = 0;
        self.current_frame = 0;
        self.pts_ms = self.frame_pts_ms(0, cx).unwrap_or_default();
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

    /// Steps for a key press. One that repeats faster than the window draws adds its steps up, so
    /// that pictures show while it is held.
    pub fn step_by_key(&mut self, delta: i64, cx: &mut Context<Self>) {
        if self.step_pause.is_some() {
            self.held_back_steps += delta;
            return;
        }
        self.step_frame(delta, cx);
        self.step_pause = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STEP_PAUSE).await;
            let _ = this.update(cx, |view, cx| {
                view.step_pause = None;
                let held_back = std::mem::take(&mut view.held_back_steps);
                if held_back != 0 {
                    view.step_by_key(held_back, cx);
                }
            });
        }));
    }

    pub fn seek_delta_ms(&mut self, delta_ms: i64, cx: &mut Context<Self>) {
        if let Some(from) = self.frame_pts_ms(self.current_frame, cx) {
            self.seek_to_ms(from.saturating_add(delta_ms), cx);
        }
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
            "GLOBAL_NEXT_FRAME" => self.step_by_key(1, cx),
            "GLOBAL_PREVIOUS_FRAME" => self.step_by_key(-1, cx),
            "VIDEO_5_SECONDS_FORWARD" => self.seek_delta_ms(5_000, cx),
            "VIDEO_5_SECONDS_BACKWARD" => self.seek_delta_ms(-5_000, cx),
            "VIDEO_MINUTE_FORWARD" => self.seek_delta_ms(60_000, cx),
            "VIDEO_MINUTE_BACKWARD" => self.seek_delta_ms(-60_000, cx),
            "VIDEO_VOLUME_PLUS" => {
                self.step_volume_key(true, cx);
            }
            "VIDEO_VOLUME_MINUS" => {
                self.step_volume_key(false, cx);
            }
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
            "GLOBAL_VIDEO_ZOOM_FIT" => self.reset_zoom_and_pan(cx),
            "GLOBAL_VIDEO_ZOOM_50" => self.zoom_to_percent(50.0, cx),
            "GLOBAL_VIDEO_ZOOM_100" => self.zoom_to_percent(100.0, cx),
            "GLOBAL_VIDEO_ZOOM_200" => self.zoom_to_percent(200.0, cx),
            "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS" => self.zoom_to_device_pixels(cx),
            "GLOBAL_VIDEO_ZOOM_IN" => self.zoom_step(1, cx),
            "GLOBAL_VIDEO_ZOOM_OUT" => self.zoom_step(-1, cx),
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

    fn awaits_picture(&self, cx: &App) -> bool {
        let source = self.active_source(cx);
        source.is_some_and(|s| s.is_seeking() || s.is_drawing_subtitles())
    }

    /// Collects the picture of a seek or an edit while no playback does, also when the panel is not drawn.
    fn await_picture(&mut self, cx: &mut Context<Self>) {
        if self.picture_wait.is_some() || self.playing || !self.awaits_picture(cx) {
            return;
        }
        let mut last_picture = self.active_source(cx).and_then(|s| s.presented_frame());
        let mut last_picture_at = cx.background_executor().now();
        self.picture_wait = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PICTURE_POLL_INTERVAL).await;
                let now = cx.background_executor().now();
                let waiting = this.update(cx, |view, cx| {
                    view.poll_vsync_now(cx);
                    let waiting = !view.playing && view.awaits_picture(cx);
                    let picture = view.active_source(cx).and_then(|s| s.presented_frame());
                    if last_picture != picture {
                        last_picture = picture;
                        last_picture_at = now;
                    }
                    let is_late = now - last_picture_at >= SLOW_SEEK;
                    let slow = waiting && is_late && view.is_seeking(cx);
                    if view.seek_is_slow != slow {
                        view.seek_is_slow = slow;
                        cx.notify();
                    }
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

    /// Frees what playback keeps ready once it has been over for a while.
    fn rest_later(&mut self, cx: &mut Context<Self>) {
        self.rest_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST_AFTER).await;
            let _ = this.update(cx, |view, cx| {
                view.rest_wait = None;
                let Some(source) = view.active_source(cx).filter(|_| !view.playing) else {
                    return;
                };
                if source.is_seeking() {
                    return view.rest_later(cx);
                }
                source.rest();
                cx.notify();
            });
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
        self.play_on_to_the_end(cx);
        self.held_back_steps = 0;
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

    fn is_its_windows_panel(&self, cx: &Context<Self>) -> bool {
        video_panel_in(self.shell, cx).is_none_or(|panel| panel.entity_id() == cx.entity_id())
    }

    fn report_shown_frame(&mut self, cx: &mut Context<Self>) {
        if !self.is_its_windows_panel(cx) {
            return;
        }
        let loops = self.playing && self.loop_span_ms.is_some();
        if let Some(media) = media_session_in(self.shell, cx) {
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
        let Some(media) = media_session_in(self.shell, cx) else {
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
        if let Some(source) = self.active_source(cx) {
            source.on_volume_changed(self.heard_volume());
        }
        cx.notify();
    }

    fn heard_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.volume }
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
        let (pts_us, playing) = if let Some(media) = media_session_in(self.shell, cx) {
            let m = media.read(cx);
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
        if let Some(reason) = self
            .active_source(cx)
            .and_then(|s| s.take_fallback_reason())
        {
            let title = self.t("video-play-video", cx);
            let text = self.t1("video-plays-without-graphics-card", &reason, cx);
            hikari_shell::log_line(cx, hikari_shell::LogSeverity::Info, title, text);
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
            self.play_on_to_the_end(cx);
            self.adopt_presented_frame(cx);
            cx.notify();
        }
        let next_frame_ms = self
            .shown_frame(cx)
            .and_then(|frame| self.frame_pts_ms(frame + 1, cx))
            .unwrap_or(pts_us / 1_000);
        let source_clock_us = self
            .active_source(cx)
            .and_then(|source| source.playback_position_us(now));
        if let Some(end_ms) = self.play_until_ms
            && !self.is_seeking(cx)
            && (next_frame_ms >= end_ms
                || source_clock_us.is_some_and(|us| us >= end_ms.saturating_mul(1_000)))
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

    fn video_name(&self, cx: &App) -> String {
        let label = self.active_meta(cx).map(|meta| meta.path_label);
        let name = label.as_deref().map(Path::new).and_then(Path::file_name);
        name.unwrap_or_default().to_string_lossy().into_owned()
    }

    fn report_undecodable_frame(&mut self, frame: i64, cx: &mut Context<Self>) {
        let video = self.active_meta(cx).map(|meta| meta.path_label);
        if self.undecodable_video == video {
            return;
        }
        let name = self.video_name(cx);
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
        if let Some(source) = self.active_source(cx) {
            source.use_window_memory(Some(driver), window.video_uploads());
        }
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
                let ready = view.poll_vsync_now(cx);
                if view.playing {
                    #[cfg(target_os = "linux")]
                    // Wayland falls back to a 60 Hz retry timer when a tick does not present.
                    if !ready && view.active_meta(cx).is_some_and(|m| m.fps > 55.0) {
                        cx.notify();
                    }
                    #[cfg(not(target_os = "linux"))]
                    let _ = ready;
                    view.schedule_vsync_tick(window, cx);
                } else {
                    view.rest_later(cx);
                }
            });
        });
    }

    pub(crate) fn resize_from_drawn_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The dock only stores the sizes of a border drag when it ends.
        if self.fullscreen || self.is_fullscreen_window(window) || cx.has_active_drag() {
            return;
        }
        let (stage, fit_trigger, notches) = {
            let mut shared = self.stage.borrow_mut();
            (
                shared.last_stage_size,
                shared.fit_trigger.take(),
                std::mem::take(&mut shared.wanted_notches),
            )
        };
        let Some(stage) = stage else { return };
        let resized = notches != 0.0 && self.resize_by_notches(stage, notches, window, cx);
        if let Some(trigger) = fit_trigger
            && !resized
        {
            self.apply_snap_for_trigger(stage, trigger, window, cx);
        } else if !resized && self.stage.borrow().window_resize_settling {
            if self.scroll_settings.snap_enabled() && self.has_video(cx) {
                cx.notify();
            } else {
                self.stage.borrow_mut().window_resize_settling = false;
            }
        }
    }

    fn panel_share_in_window(
        panel: FitSize,
        floating: bool,
        window: &Window,
    ) -> Option<(f64, f64)> {
        if floating {
            return None;
        }
        let win = window.viewport_size();
        let win_w = f64::from(f32::from(win.width));
        let win_h = f64::from(f32::from(win.height));
        (win_w > 1.0 && win_h > 1.0).then_some((
            f64::from(panel.width) / win_w,
            f64::from(panel.height) / win_h,
        ))
    }

    fn resize_by_notches(
        &mut self,
        stage: FitSize,
        notches: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(aspect) = self.shown_height_over_width(cx) else {
            return false;
        };
        let Some(sink) = self.active_resize_sink(cx) else {
            return false;
        };
        let Some(ctx) = sink.resize_context(PANEL_VIDEO, stage, window, cx) else {
            return false;
        };
        let shown = self.viewport().image_rect;
        let displayed = if shown.is_valid() {
            FitSize {
                width: shown.width.round().max(1.0) as i32,
                height: shown.height.round().max(1.0) as i32,
            }
        } else {
            stage
        };
        let target_panel = compute_wheel_panel_size(displayed, aspect, notches, ctx);
        let resizes = target_panel != ctx.panel_size_from_stage(stage);
        let keeps_bars = !has_no_bars(ctx.stage_size_in_panel(target_panel), aspect);
        {
            let mut stage = self.stage.borrow_mut();
            stage.suppress_next_snap = resizes && keeps_bars;
            stage.wheel_size_with_bars = keeps_bars && ctx.axis == SnapAxis::Both;
            stage.window_resize_settling = false;
            if let Some(share) = Self::panel_share_in_window(target_panel, ctx.floating, window) {
                stage.baseline_panel_share = Some(share);
            }
        }
        resize_after_update(sink, Rc::clone(&self.stage), target_panel, window, cx);
        resizes
    }

    /// Snaps the Video panel to eliminate bars when `#1672` snap is enabled and a video is open.
    pub fn apply_snap_if_enabled(
        &mut self,
        stage_size: FitSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_snap_for_trigger(stage_size, FitTrigger::Explicit, window, cx)
    }

    fn apply_snap_for_trigger(
        &mut self,
        stage_size: FitSize,
        trigger: FitTrigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.scroll_settings.snap_enabled() {
            self.stage.borrow_mut().window_resize_settling = false;
            return false;
        }
        let Some(aspect) = self.shown_height_over_width(cx) else {
            self.stage.borrow_mut().window_resize_settling = false;
            return false;
        };
        let resizable = self.active_resize_sink(cx).and_then(|sink| {
            let ctx = sink.resize_context(PANEL_VIDEO, stage_size, window, cx)?;
            Some((sink, ctx))
        });
        let Some((sink, ctx)) = resizable else {
            if !has_no_bars(stage_size, aspect) {
                self.stage.borrow_mut().request_fit(trigger);
            }
            return false;
        };
        let current_panel = FitSize {
            width: stage_size.width.saturating_add(ctx.chrome_width),
            height: stage_size.height.saturating_add(ctx.chrome_height),
        };

        let window_resize_event = match trigger {
            FitTrigger::WindowResize { from_window_event } => Some(from_window_event),
            FitTrigger::Explicit => None,
        };
        let finish_window_resize_noop =
            |stage: &Rc<RefCell<StageShared>>, cx: &mut Context<Self>| {
                if window_resize_event == Some(false) {
                    stage.borrow_mut().window_resize_settling = false;
                } else if window_resize_event == Some(true) {
                    cx.notify();
                }
            };

        let target_panel = if window_resize_event.is_some() && !ctx.floating {
            self.stage.borrow_mut().fitted_stage = Some(stage_size);
            if !self.scroll_settings.always_fit {
                finish_window_resize_noop(&self.stage, cx);
                return false;
            }
            if ctx.axis == SnapAxis::Both {
                let share = {
                    let mut stage = self.stage.borrow_mut();
                    *stage.baseline_panel_share.get_or_insert_with(|| {
                        Self::panel_share_in_window(current_panel, false, window)
                            .unwrap_or((0.5, 0.5))
                    })
                };
                let win = window.viewport_size();
                let ideal_panel_w = (share.0 * f64::from(f32::from(win.width))).round() as i32;
                let ideal_panel_h = (share.1 * f64::from(f32::from(win.height))).round() as i32;
                let ideal_stage = FitSize {
                    width: (ideal_panel_w - ctx.chrome_width).max(1),
                    height: (ideal_panel_h - ctx.chrome_height).max(1),
                };
                compute_snapped_panel_size(ideal_stage, None, aspect, ctx)
            } else {
                if has_no_bars(stage_size, aspect) {
                    finish_window_resize_noop(&self.stage, cx);
                    return false;
                }
                compute_snapped_panel_size(stage_size, None, aspect, ctx)
            }
        } else {
            let before = self.stage.borrow_mut().fitted_stage.replace(stage_size);
            if has_no_bars(stage_size, aspect) {
                if let Some(share) =
                    Self::panel_share_in_window(current_panel, ctx.floating, window)
                {
                    self.stage.borrow_mut().baseline_panel_share = Some(share);
                }
                return false;
            }
            let target_panel = compute_snapped_panel_size(stage_size, before, aspect, ctx);
            if self.stage.borrow().wheel_size_with_bars {
                if !has_no_bars(ctx.stage_size_in_panel(target_panel), aspect) {
                    return false;
                }
                self.stage.borrow_mut().wheel_size_with_bars = false;
            }
            if let Some(share) = Self::panel_share_in_window(target_panel, ctx.floating, window) {
                self.stage.borrow_mut().baseline_panel_share = Some(share);
            }
            target_panel
        };

        if target_panel == current_panel {
            finish_window_resize_noop(&self.stage, cx);
            return false;
        }
        if !has_no_bars(ctx.stage_size_in_panel(target_panel), aspect)
            && (target_panel.width - current_panel.width).abs() <= 1
            && (target_panel.height - current_panel.height).abs() <= 1
        {
            finish_window_resize_noop(&self.stage, cx);
            return false;
        }
        if window_resize_event.is_some() && !ctx.floating {
            self.stage.borrow_mut().window_resize_settling = true;
        }
        resize_after_update(sink, Rc::clone(&self.stage), target_panel, window, cx);
        true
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

    fn turn_overlay_wheel(
        &self,
        event: &VideoWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = self.viewport();
        if cx.has_global::<VideoOverlayRegistry>()
            && cx
                .update_global::<VideoOverlayRegistry, _>(|registry, cx| {
                    registry.dispatch_wheel(event, &viewport, window, cx)
                })
                .needs_repaint()
        {
            cx.notify();
        }
    }

    /// Injects a scroll wheel action at `position` with `modifiers` and `(notches_x, notches_y)`.
    /// Yields to `VideoOverlayRegistry::takes_wheel` first, then applies `#1672` resize/zoom/pan.
    pub fn handle_wheel_notches(
        &mut self,
        position: Point2D,
        modifiers: Modifiers,
        notches_x: f64,
        notches_y: f64,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let viewport = self.viewport();
        if let Some(reg) = cx.try_global::<VideoOverlayRegistry>()
            && reg.takes_wheel(&viewport, position, modifiers, window, cx)
        {
            return false;
        }

        if self.active_meta(cx).is_none() {
            return false;
        }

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
                self.stage.borrow_mut().wanted_notches += signed;
                cx.notify();
                true
            }
            _ => {
                let notches = (notches_x, notches_y);
                self.wheel_zoom_or_pan(action, position, modifiers.control, notches, cx)
            }
        }
    }

    fn handle_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        note_manual_user_input(ManualInputSurface::Video, cx);
        let focus = if self.is_fullscreen_window(window) {
            &self.fullscreen_focus_handle
        } else {
            &self.focus_handle
        };
        window.focus(focus, cx);
        if self.is_zoom_mode(cx) {
            self.press_zoom_frame(ev);
            return;
        }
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
        if self.is_zoom_mode(cx) {
            self.move_over_zoom_frame(ev, cx);
            return;
        }
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        if let Some(anchor) = self.middle_drag_anchor {
            let dx = pos.x - anchor.x;
            let dy = pos.y - anchor.y;
            if self.middle_drag_moved || dx.hypot(dy) >= PAN_THRESHOLD {
                self.middle_drag_moved = true;
                self.middle_drag_anchor = Some(pos);
                self.drag_picture(dx, dy, cx);
            }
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
        if self.is_zoom_mode(cx) {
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
            if self.has_video(cx) {
                self.show_context_menu_at(ev.position, window, cx);
            }
            return;
        }
        if clicked && !ev.modifiers.modified() {
            self.select_generated_line_at(pos, window, cx);
        }
        if clicked && self.pause_on_click && !ev.modifiers.control && self.has_video(cx) {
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
        let model = self.context_menu_model(cx);
        let items = video_panel_menu(&model, anchor, self.i18n.read(cx).runtime());
        self.open_menu_rows(anchor, items, window, cx);
    }

    /// Opens the menu of the full screen bar's own settings.
    fn show_fullscreen_bar_menu(
        &mut self,
        anchor: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = &self.fullscreen_settings;
        let bar = (settings.bar_position, settings.bar_mode);
        let items = fullscreen_bar_rows(bar, self.i18n.read(cx).runtime());
        self.open_menu_rows(anchor, items, window, cx);
    }

    fn open_menu_rows(
        &mut self,
        anchor: gpui::Point<gpui::Pixels>,
        items: Vec<hikari_shell::MenuItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        } else if ev.button == MouseButton::Middle {
            self.middle_drag_anchor = None;
            self.middle_drag_moved = false;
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
        note_manual_user_input(ManualInputSurface::Video, cx);
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        let (nx, ny) = wheel_notches(ev);
        if self.is_zoom_mode(cx) {
            let steps = whole_notches(&mut self.wheel_rest, ny);
            self.zoom_frame_wheel(steps, cx);
            return;
        }
        let video_used_it = self.handle_wheel_notches(pos, ev.modifiers, nx, ny, window, cx);
        if !video_used_it && (!ev.modifiers.control || self.fullscreen) {
            let wheel = VideoWheelEvent {
                position: pos,
                modifiers: ev.modifiers,
                steps: whole_notches(&mut self.wheel_rest, ny),
            };
            self.turn_overlay_wheel(&wheel, window, cx);
        }
    }

    /// The wheel over the controls below the picture, docked or in the full screen strip.
    fn handle_controls_wheel(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.has_video(cx) {
            return;
        }
        let steps = whole_notches(&mut self.wheel_rest, wheel_notches(ev).1);
        if self.is_zoom_mode(cx) {
            self.zoom_frame_wheel(steps, cx);
        } else if self.fullscreen || !ev.modifiers.control {
            self.step_volume_wheel(steps, cx);
        }
    }

    pub(super) fn show_focused_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        if !ev.keystroke.is_modifier_key() {
            note_manual_user_input(ManualInputSurface::Video, cx);
        }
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
        if !self.fullscreen && ev.keystroke.key == "escape" && self.association_offer.is_some() {
            self.answer_association_offer(2, window, cx);
            return;
        }
        let typing = key_dispatch_context(&window.context_stack(), cx).in_text_field;
        if !typing && ev.keystroke.key == "enter" && self.is_zoom_mode(cx) {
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
                .resolve_keystroke(HotkeyWindow::Video, &ev.keystroke, typing, allow_numpad)
                .map(str::to_owned)
        } else if let Some(keymap_handle) = cx.try_global::<KeymapHandle>() {
            keymap_handle
                .0
                .read(cx)
                .resolve_keystroke(HotkeyWindow::Video, &ev.keystroke, typing, allow_numpad)
                .map(str::to_owned)
        } else {
            Keymap::with_defaults()
                .resolve_keystroke(HotkeyWindow::Video, &ev.keystroke, typing, allow_numpad)
                .map(str::to_owned)
        };
        let resolved =
            resolved.filter(|id| id != FULLSCREEN_BAR_COMMAND || self.is_fullscreen_window(window));
        if let Some(action) = resolved {
            if action == cover::COMPARE_ACTION && self.compare_key_down(ev, window, cx) {
                cx.stop_propagation();
                return;
            }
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
        let leaves = match ev.keystroke.key.as_str() {
            "escape" => true,
            "b" | "f" => !typing,
            _ => false,
        };
        if self.fullscreen && leaves {
            self.exit_fullscreen_in_window(Some(window), cx);
            cx.stop_propagation();
        } else if !self.fullscreen
            && !typing
            && ev.keystroke.key == "f"
            && !ev.keystroke.modifiers.modified()
            && self.has_video(cx)
        {
            self.enter_fullscreen_in_window(Some(window), cx);
            cx.stop_propagation();
        }
    }

    pub fn handle_key_up(&mut self, ev: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.compare_key_up(ev, window, cx) {
            cx.stop_propagation();
            return;
        }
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
}

impl BasePanel for VideoPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_VIDEO
    }

    fn dump(&self, _cx: &App) -> PanelState {
        let mut state = PanelState::new(PANEL_VIDEO);
        state.info = PanelInfo::panel(json!({
            "zoom": self.zoom(),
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

fn resize_after_update(
    sink: Arc<dyn VideoResizeSink>,
    stage: Rc<RefCell<StageShared>>,
    panel: FitSize,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        if !sink.apply_panel_size(PANEL_VIDEO, panel, window, cx) {
            stage.borrow_mut().window_resize_settling = false;
        }
    });
}

impl Render for VideoPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_fullscreen_window(window) {
            self.main_window = Some(window.window_handle());
        }
        self.show_asked_jump_to(window, cx);
        if !self.fullscreen {
            self.ask_fit_for_new_shape(cx);
        }

        let tool_chrome = self.tool_chrome(cx);
        let pal = TransportPalette::from_app(cx);
        let source = self.active_source(cx);
        let meta = source.as_ref().and_then(|s| s.metadata());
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
            self.render_stage_wrap_with(
                &pal,
                has_video,
                false,
                source,
                meta,
                tool_chrome.as_ref(),
                cx,
            )
        };
        let controls = self.render_controls(
            &pal,
            has_video,
            frame_count,
            tool_chrome.as_ref(),
            window,
            cx,
        );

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
                    .flex_row_for(program_direction(cx))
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
        fullscreen: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let source = self.active_source(cx);
        let meta = source.as_ref().and_then(|s| s.metadata());
        let tool_chrome = self.tool_chrome(cx);
        self.render_stage_wrap_with(
            pal,
            has_video,
            fullscreen,
            source,
            meta,
            tool_chrome.as_ref(),
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stage_wrap_with(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        fullscreen: bool,
        source: Option<Arc<dyn VideoFrameSource>>,
        meta: Option<VideoSourceMeta>,
        tool_chrome: Option<&VideoToolChrome>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let matte = gpui::Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let video_frame = source.as_ref().and_then(|s| s.current_video_frame());
        let subtitle_frame = source.as_ref().and_then(|s| s.current_subtitle_overlay());
        let fs_hide_pointer = self.fullscreen_pointer_hidden();
        let show_render_cost =
            has_video && self.render_cost_shown && self.fullscreen_overlays_shown();

        let stage_el = VideoStageElement::new(StagePaintInput {
            shell: self.shell,
            view: cx.weak_entity(),
            shared: Rc::clone(&self.stage),
            matte,
            meta,
            aspect_override: self.aspect_choice.override_ratio(),
            zoom_model: self.scroll_settings.model,
            zoom_frame_ink: pal.accent,
            frame: has_video.then_some(self.current_frame),
            pts_ms: self.pts_ms,
            video_frame,
            subtitle_frame,
            source,
            force_hide_cursor: fs_hide_pointer,
            fullscreen,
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
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::release_grab))
            .on_hover(cx.listener(Self::handle_hover))
            .on_scroll(cx.listener(Self::handle_scroll_wheel))
            .on_pinch(cx.listener(Self::handle_pinch))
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
        if let Some(chrome) = tool_chrome {
            stage_wrap = stage_wrap.child(chrome.stage.clone());
        }
        if has_video && let Some(cover) = self.cover_view(cx) {
            stage_wrap = stage_wrap.child(div().absolute().inset_0().child(cover));
        }
        if show_render_cost {
            stage_wrap = stage_wrap.child(self.render_cost_overlay(cx));
        }
        stage_wrap = stage_wrap.children(self.render_source_lines_label(cx));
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
        tool_chrome: Option<&VideoToolChrome>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let dir = program_direction(cx);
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
            dir,
            pal,
        )
        .w_full()
        .h(px(SEEK_SLIDER_HEIGHT))
        .flex_shrink_0()
        .children(self.chapter_marks(frame_count, dir, pal, cx));
        seek = self.seek_bar_value(seek, has_video, frame_count, cx);
        if has_video && self.show_progress_bar {
            let ring = tab_focused(&self.seek_focus, window, cx)
                .then(|| focus_outline(0.0, 0.0, &ControlColours::active(cx)));
            seek = seek
                .track_focus(&self.seek_focus)
                .on_key_down(cx.listener(Self::seek_bar_key_down))
                .children(ring)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                        note_manual_user_input(ManualInputSurface::Video, cx);
                        window.focus(&this.focus_handle, cx);
                        window.prevent_default();
                        this.begin_slider_drag(SliderDrag::Seek, ev.position.x, cx);
                    }),
                );
        }

        let palette_key = PaletteKey::from_app(cx);
        let buttons_snap = TransportButtonsSnapshot {
            has_video,
            playing: self.playing,
            can_prev: frame > 0,
            can_next: frame + 1 < frame_count,
            dir,
            locale_gen: self.locale_gen,
            keymap_gen: self.keymap_gen,
            palette: palette_key,
        };
        if self.transport_buttons_view.read(cx).snapshot() != buttons_snap
            && self
                .transport_buttons_view
                .update(cx, |v, _| v.replace_snapshot(buttons_snap))
        {
            self.transport_buttons_render_gen = self.transport_buttons_render_gen.wrapping_add(1);
        }
        let buttons_host = div()
            .id((
                "video-transport-buttons-host",
                self.transport_buttons_render_gen,
            ))
            .flex_shrink_0()
            .child(
                self.transport_buttons_view
                    .clone()
                    .cached(VideoTransportButtonsView::cached_style()),
            );

        let volume_snap = VolumeControlSnapshot {
            has_video,
            muted: self.muted,
            volume_steps: self.volume_steps,
            dragging: self.slider_drag == Some(SliderDrag::Volume),
            dir,
            locale_gen: self.locale_gen,
            palette: palette_key,
        };
        if self.volume_view.read(cx).snapshot() != volume_snap
            && self
                .volume_view
                .update(cx, |v, _| v.replace_snapshot(volume_snap))
        {
            self.volume_render_gen = self.volume_render_gen.wrapping_add(1);
        }
        let volume_host = div()
            .id(("video-volume-host", self.volume_render_gen))
            .flex_shrink_0()
            .child(
                self.volume_view
                    .clone()
                    .cached(VideoVolumeView::cached_style()),
            );

        let mut transport = div()
            .on_children_prepainted(self.min_body_reporter(cx))
            .id("video-transport")
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(CONTROLS_SPACING))
            .w_full()
            .min_h(px(TRANSPORT_MIN_HEIGHT))
            .flex_shrink_0()
            .child(buttons_host)
            .child(margin_before(div(), 4.0, dir).child(self.render_time_field(
                pal,
                TimeFieldProps {
                    ink: pal.text,
                    row_id: "video-time-row",
                    field_id: "video-time-field",
                    time_id: "video-time",
                    editable_here: !self.fullscreen,
                    text_size: TIME_TEXT_SIZE,
                },
                has_video,
                window,
                cx,
            )));

        let readout = if has_video {
            self.frame_status_text_cached(frame_count, cx)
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
                .flex_row_for(dir)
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
                        .flex_row_for(dir)
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(pal.muted)
                        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                        .text_align_for(dir)
                        .child(
                            margin_before(div(), 4.0, dir)
                                .flex_1()
                                .min_w_0()
                                .px(px(4.0))
                                .overflow_hidden()
                                .text_ellipsis_start()
                                .child(readout),
                        ),
                )
                .children(tool_chrome.map(|chrome| chrome.readout.clone())),
        );
        let generated = self.generated_lines_buttons(pal, window, cx);
        transport = transport.children(generated.into_iter().flatten());
        if has_video {
            transport = transport.child(self.render_zoom_readout(pal, pal.text, window, cx));
        }
        transport = transport.child(volume_host);

        div()
            .id("video-controls")
            .flex()
            .flex_col()
            .gap(px(CONTROLS_SPACING))
            .w_full()
            .flex_shrink_0()
            .on_scroll(cx.listener(Self::handle_controls_wheel))
            .children(tool_chrome.map(|chrome| chrome.bar.clone()))
            .child(seek)
            .child(transport)
            .children(self.render_jump_to_error(window, cx))
    }

    fn frame_status_text_cached(&mut self, frame_count: i64, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        if let Some(formatted) =
            self.frame_readout_cache
                .format(i18n, self.current_frame, frame_count)
        {
            return formatted;
        }
        self.t2(
            "video-frame-e9268061",
            &self.current_frame.to_string(),
            &frame_count.to_string(),
            cx,
        )
        .to_string()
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

    /// The switch between generated and source Lines and the button that compares them while it is
    /// held, for a document with a block that makes Lines.
    fn generated_lines_buttons(
        &self,
        pal: &TransportPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<[Stateful<Div>; 2]> {
        let document = self.document_with_generated_lines(cx)?;
        let shown = shows_generated_lines(document, cx);
        let label = self.t("video-show-generated-lines", cx);
        let tooltip = self.button_tooltip("video-show-generated-lines", SHOW_GENERATED_LINES, cx);
        let id = "video-generated-lines-btn";
        let switch = icon_button(id, "show", label, true, shown, pal, window, cx)
            .aria_toggled(shown.into())
            .hk_tooltip(tooltip)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let (keys, at) = (ev.modifiers, ev.position);
                    if !this.trigger_button_gesture(SHOW_GENERATED_LINES, keys, at, window, cx) {
                        this.run_transport_action(SHOW_GENERATED_LINES, window, cx);
                    }
                }),
            );
        let is_compared = picture_shows_generated_lines(document, cx) != shown;
        let label = self.t("video-hold-to-compare", cx);
        let tooltip = self.button_tooltip("video-hold-to-compare", cover::COMPARE_ACTION, cx);
        let id = "video-compare-generated-lines-btn";
        let release =
            |this: &mut Self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.compare_generated_lines(false, cx);
            };
        let compare = icon_button(id, "compare", label, true, is_compared, pal, window, cx)
            .hk_tooltip(tooltip)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let (keys, at) = (ev.modifiers, ev.position);
                    if !this.trigger_button_gesture(cover::COMPARE_ACTION, keys, at, window, cx) {
                        this.compare_generated_lines(true, cx);
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release));
        Some([switch, compare])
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
        let Some((start_ms, end_ms)) = active_line_span_ms(self.shell, cx) else {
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
        let Some((start_ms, end_ms)) = active_line_span_ms(self.shell, cx) else {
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
        self.toggle_play_pause_bounded(Some(end_ms), window, cx);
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
        if !self.is_its_windows_panel(cx) {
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
        let dir = program_direction(cx);
        let mut field = div()
            .id(props.row_id)
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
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
                .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                .text_size(px(props.text_size))
                .line_height(px(time_line_height(props.text_size)))
                .text_color(colour_to_rgba(ink))
                .a11y_button(self.time_accessible_name(&time, cx))
                .child(SharedString::from(time));
            if has_video {
                let panel_weak = cx.weak_entity();
                button = with_tooltip_content(
                    button.hover(move |s| s.bg(hover).border_1().border_color(control)),
                    move |cx| {
                        let text = panel_weak
                            .upgrade()
                            .map(|panel| panel.read(cx).time_tooltip(cx))
                            .unwrap_or_default();
                        SharedString::from(text).into_any_element()
                    },
                );
                button = self.readout_button(button, props.time_id, Self::ask_jump_to, window, cx);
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
            program_direction(cx),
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
        if self.slider_drag.take() == Some(SliderDrag::Volume) {
            set_integer(ids::VIDEO_VOLUME, i64::from(self.volume_steps), cx);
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

fn write_picture_to_clipboard(png: Vec<u8>, cx: &App) {
    let picture = Image::from_bytes(ImageFormat::Png, png);
    cx.write_to_clipboard(ClipboardItem::new_image(&picture));
}

fn active_line_span_ms(shell: WindowId, cx: &App) -> Option<(i64, i64)> {
    let session = shown_session(shell, cx)?.read(cx).session();
    let line = session.document().line(session.selection().active?)?;
    Some((
        line.start.value.microseconds() / 1_000,
        line.end.value.microseconds() / 1_000,
    ))
}

#[derive(Clone, Copy)]
pub(super) struct TimeFieldProps {
    pub text_size: f32,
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
        let shell = command_window(Some(window), cx).unwrap_or(WindowId(0));
        let entity = cx.new(|cx| VideoPanelView::new(shell, i18n, cx));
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
            let view = video_panel_in(command_window(window.as_deref(), cx)?, cx)?;
            Some(view.update(cx, |v, cx| v.apply_fullscreen_request(request, window, cx)))
        }),
        state: Rc::new(|shell, cx| Some(video_panel_in(shell, cx)?.read(cx).fullscreen_state(cx))),
        time_field: Rc::new(|shell, cx| {
            let panel = video_panel_in(shell, cx)?;
            Some(panel.read(cx).fullscreen_time.clone().into())
        }),
    });
}

/// Convenience helper returning the Fluent message ID for a [`ScrollAction`] option.
const TRANSPORT_READOUT_INDEX: usize = 2;
const OFFER_MIN_TEXT_WIDTH: f32 = 16.0 * 13.0;
const VISUAL_TOOL_BAR_LINE_HEIGHT: f32 = 32.0;
const VIDEO_STAGE_MIN_HEIGHT: f32 = 72.0;

fn margin_before(element: Div, width: f32, dir: LayoutDirection) -> Div {
    if dir.is_rtl() {
        element.mr(px(width))
    } else {
        element.ml(px(width))
    }
}

fn transport_min_width(children: &[Bounds<Pixels>]) -> f32 {
    let left = children.iter().map(|b| b.left()).reduce(Pixels::min);
    let right = children.iter().map(|b| b.right()).reduce(Pixels::max);
    let (Some(left), Some(right)) = (left, right) else {
        return 0.0;
    };
    let readout = children
        .get(TRANSPORT_READOUT_INDEX)
        .map_or(0.0, |b| f32::from(b.size.width));
    f32::from(right - left) - readout
}

fn video_min_body_height() -> f32 {
    SEEK_SLIDER_HEIGHT
        + CONTROLS_SPACING
        + TRANSPORT_MIN_HEIGHT
        + VISUAL_TOOL_BAR_LINE_HEIGHT
        + CONTROLS_SPACING
        + VIDEO_STAGE_MIN_HEIGHT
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
        AnyView, App, AppContext as _, Context, EmptyView, Entity, IntoElement, Modifiers,
        MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, Render, ScrollDelta, ScrollEvent,
        Styled as _, TestAppContext, VisualTestContext, Window, div, point, px,
    };
    use hikari_settings::{Defaults, SettingValue, WindowId, ids};
    use hikari_shell::{
        FullscreenTypesettingChrome, I18nEntity, I18nHandle, LineLoop, MediaSessionChanged,
        MediaSessionEntity, MediaSessionHandle, SettingsEntity, SettingsHandle, VideoToolChrome,
        VideoToolChromeFactory, install_shell_globals,
    };
    use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition, FullscreenMode};
    use hikari_video_panel_fit::Size as FitSize;
    use hikari_visual_tools::ZoomModel;

    use super::{STEP_PAUSE, VideoPanelView, video_volume_gain};
    use crate::fit::{ResizeContext, VideoResizeSink, install_video_resize_sink};
    use crate::source::{VideoFrameSource, VideoSourceMeta};

    struct RecordingSource {
        meta: VideoSourceMeta,
        seeks: Mutex<Vec<i64>>,
        volumes: Mutex<Vec<f32>>,
        play_toggles: Mutex<usize>,
        failed: Mutex<Option<i64>>,
        picture: Mutex<Option<SlowPicture>>,
        slow_from: Option<i64>,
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
                slow_from: None,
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

        fn frame_time_ms(&self, frame: i64) -> Option<i64> {
            let slow_from = self.slow_from?;
            Some(frame * 40 + (frame - slow_from).max(0) * 40)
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
        let (view, vcx) =
            cx.add_window_view(|_window, cx| VideoPanelView::new(WindowId(0), i18n, cx));
        (settings, view, vcx)
    }

    #[gpui::test]
    fn seconds_keys_count_time_where_the_frame_rate_changes_and_stop_goes_to_the_start(
        cx: &mut TestAppContext,
    ) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        let source = RecordingSource {
            slow_from: Some(100),
            ..RecordingSource::new()
        };
        view.update(vcx, |v, cx| v.set_frame_source(Some(Arc::new(source)), cx));
        let mut press = |action: &str| {
            view.update_in(vcx, |v, window, cx| {
                v.execute_video_action(action, Some(window), cx);
                v.current_frame()
            })
        };
        assert_eq!(press("VIDEO_5_SECONDS_FORWARD"), 113);
        assert_eq!(press("VIDEO_MINUTE_FORWARD"), 863);
        assert_eq!(press("VIDEO_MINUTE_FORWARD"), 999);
        assert_eq!(press("VIDEO_MINUTE_BACKWARD"), 249);
        assert_eq!(press("VIDEO_MINUTE_BACKWARD"), 0);
        assert_eq!(press("VIDEO_5_SECONDS_FORWARD"), 113);
        assert_eq!(press("VIDEO_STOP"), 0);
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
    fn a_held_frame_key_adds_up_the_steps_that_come_too_fast(cx: &mut TestAppContext) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::new(RecordingSource::new())), cx);
            v.seek_to_frame(40, cx);
            for _ in 0..5 {
                v.step_by_key(1, cx);
            }
            assert_eq!(v.current_frame(), 41);
        });
        vcx.executor().advance_clock(STEP_PAUSE);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            assert_eq!(v.current_frame(), 45);
            v.step_by_key(-1, cx);
            v.seek_to_frame(7, cx);
        });
        vcx.executor().advance_clock(STEP_PAUSE * 2);
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| assert_eq!(v.current_frame(), 7));
    }

    #[gpui::test]
    fn play_does_nothing_without_a_video(cx: &mut TestAppContext) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        view.update_in(vcx, |v, window, cx| {
            v.toggle_play_pause(window, cx);
            assert!(!v.is_playing());
            v.set_frame_source(Some(Arc::new(RecordingSource::new())), cx);
            v.toggle_play_pause(window, cx);
            assert!(v.is_playing());
        });
    }

    struct NoResize;

    impl VideoResizeSink for NoResize {
        fn resize_context(
            &self,
            _: &str,
            _: FitSize,
            _: &Window,
            _: &App,
        ) -> Option<ResizeContext> {
            None
        }

        fn apply_panel_size(&self, _: &str, _: FitSize, _: &mut Window, _: &mut App) -> bool {
            false
        }
    }

    struct Wide(f32);

    impl Render for Wide {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex_shrink_0().w(px(self.0)).h(px(20.0))
        }
    }

    #[gpui::test]
    fn the_least_width_does_not_follow_what_the_tools_read_out(cx: &mut TestAppContext) {
        let readout = cx.update(|cx| {
            install_video_resize_sink(Arc::new(NoResize), cx);
            let readout = cx.new(|_| Wide(0.0));
            let shown = readout.clone();
            cx.set_global(VideoToolChromeFactory(Rc::new(move |_, cx| {
                let empty: AnyView = cx.new(|_| EmptyView).into();
                VideoToolChrome {
                    rail: empty.clone(),
                    bar: empty.clone(),
                    readout: shown.clone().into(),
                    stage: empty.clone(),
                    typesetting: FullscreenTypesettingChrome {
                        top: empty.clone(),
                        rail: empty.clone(),
                        rail_focus: cx.focus_handle(),
                        inspector: empty.clone(),
                        line_box: empty.clone(),
                        line_text_focus: Rc::new(|_| None),
                        status: empty,
                    },
                }
            })));
            readout
        });
        let (_, view, vcx) = setup_video_panel_window(cx);
        let mut least_width = |readout_width: f32| {
            readout.update(vcx, |readout, cx| {
                readout.0 = readout_width;
                cx.notify();
            });
            view.update(vcx, |_, cx| cx.notify());
            vcx.run_until_parked();
            view.read_with(vcx, |v, _| v.reported_min_body_width.get())
        };
        let without = least_width(0.0);
        assert!(without > 0.0);
        assert_eq!(least_width(130.0), without);
        assert_eq!(least_width(4_000.0), without);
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
        let wait = |vcx: &mut VisualTestContext, time| {
            vcx.executor().advance_clock(time);
            vcx.run_until_parked();
            view.read_with(vcx, |v, _| (v.picture_wait.is_some(), v.seek_is_slow))
        };
        assert_eq!(wait(vcx, super::PICTURE_POLL_INTERVAL), (true, false));
        assert_eq!(wait(vcx, super::SLOW_SEEK), (true, true));
        source.show_slowly(50, true);
        assert_eq!(wait(vcx, super::PICTURE_POLL_INTERVAL), (true, false));
        source.show_slowly(10, false);
        assert_eq!(wait(vcx, super::PICTURE_POLL_INTERVAL), (false, false));
        assert_eq!(session_frame(vcx), Some(10));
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
        let mut line = LineLoop::new(WindowId(0));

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
    fn a_middle_drag_ends_wherever_the_button_is_released(cx: &mut TestAppContext) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::new(RecordingSource::new())), cx);
        });
        vcx.run_until_parked();
        let (stage, controls) = view.read_with(vcx, |v, _| {
            let stage = v.viewport().stage_rect;
            let middle = point(
                px((stage.x + stage.width / 2.0) as f32),
                px((stage.y + stage.height / 2.0) as f32),
            );
            let bar = v.seek_bounds.bounds().expect("the seek bar is drawn");
            (middle, bar.center())
        });
        let none = Modifiers::none();
        vcx.simulate_mouse_down(stage, MouseButton::Middle, none);
        assert!(view.read_with(vcx, |v, _| v.middle_drag_anchor.is_some()));
        vcx.simulate_mouse_move(controls, Some(MouseButton::Middle), none);
        vcx.simulate_mouse_up(controls, MouseButton::Middle, none);
        assert!(view.read_with(vcx, |v, _| v.middle_drag_anchor.is_none()));
    }

    #[gpui::test]
    fn slow_scrolling_over_the_controls_adds_up_to_a_volume_step(cx: &mut TestAppContext) {
        let (_, view, vcx) = setup_video_panel_window(cx);
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::new(RecordingSource::new())), cx);
        });
        vcx.run_until_parked();
        let over_controls = view
            .read_with(vcx, |v, _| v.seek_bounds.bounds())
            .expect("the seek bar is drawn")
            .center();
        let start = view.read_with(vcx, |v, _| v.volume_steps());
        let mut scrolled = Vec::new();
        for _ in 0..4 {
            vcx.simulate_event(ScrollEvent {
                position: over_controls,
                delta: ScrollDelta::Pixels(point(px(0.0), px(-10.0))),
                ..Default::default()
            });
            scrolled.push(view.read_with(vcx, |v, _| v.volume_steps()) < start);
        }
        assert_eq!(scrolled, [false, false, false, true]);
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
            assert_eq!(v.zoom(), 1.0);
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
        view.update(vcx, |v, cx| v.toggle_mute(cx));
        for steps in [-30, -40] {
            settings.update(vcx, |s, cx| {
                s.set(ids::VIDEO_VOLUME, SettingValue::Int(steps), cx)
                    .unwrap();
            });
            vcx.run_until_parked();
            assert_eq!(source.volumes.lock().unwrap().last(), Some(&0.0));
        }
        view.update(vcx, |v, cx| {
            v.toggle_mute(cx);
            assert!(v.toggle_zoom_mode(cx));
            assert!(v.is_zoom_mode(cx) && (v.zoom() - 2.0).abs() < 1e-3);
            assert!(v.toggle_zoom_mode(cx) && !v.is_zoom_mode(cx));
            v.toggle_mute(cx);
            assert!(v.execute_video_action("VIDEO_VOLUME_PLUS", None, cx));
            assert!(!v.is_muted());
        });
        settings.read_with(vcx, |s, _| {
            assert_eq!(s.integer(ids::VIDEO_VOLUME, WindowId(0)), -38);
        });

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
            assert!(!v.render_cost_shown());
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
            assert!(!v.render_cost_shown());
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

    #[gpui::test]
    fn follow_seek_to_ms_deduplicates_same_frame_and_manual_input_notifies(
        cx: &mut TestAppContext,
    ) {
        use hikari_shell::{ManualInputSurface, register_manual_user_input_observer};

        let (_, view, vcx) = setup_video_panel_window(cx);
        let surfaces: Arc<Mutex<Vec<ManualInputSurface>>> = Arc::new(Mutex::new(Vec::new()));
        let surfaces_cb = Arc::clone(&surfaces);
        vcx.update(|_, cx| {
            register_manual_user_input_observer(
                Arc::new(move |surface| surfaces_cb.lock().expect("surfaces").push(surface)),
                cx,
            );
        });

        let no_video = view.update(vcx, |v, cx| v.follow_seek_to_ms(1_000, cx));
        assert!(
            !no_video,
            "follow seek without loaded video must be a no-op"
        );

        let source = Arc::new(RecordingSource::new());
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source) as Arc<dyn VideoFrameSource>), cx);
        });

        let seeks_before = source.seeks.lock().unwrap().len();
        assert!(view.update(vcx, |v, cx| v.follow_seek_to_ms(2_000, cx)));
        let seeks_after_first = source.seeks.lock().unwrap().len();
        assert_eq!(seeks_after_first, seeks_before + 1);

        assert!(
            !view.update(vcx, |v, cx| v.follow_seek_to_ms(2_000, cx)),
            "same-frame follow seek must not emit redundant seek/invalidation"
        );
        assert_eq!(source.seeks.lock().unwrap().len(), seeks_after_first);

        assert!(view.update(vcx, |v, cx| v.follow_seek_to_ms(4_000, cx)));
        assert_eq!(source.seeks.lock().unwrap().len(), seeks_after_first + 1);

        let seeks_before_frame = source.seeks.lock().unwrap().len();
        assert!(view.update(vcx, |v, cx| v.follow_seek_to_frame(50, cx)));
        assert_eq!(source.seeks.lock().unwrap().len(), seeks_before_frame + 1);
        assert!(!view.update(vcx, |v, cx| v.follow_seek_to_frame(50, cx)));
        assert_eq!(source.seeks.lock().unwrap().len(), seeks_before_frame + 1);

        vcx.simulate_mouse_down(
            gpui::point(px(80.0), px(80.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        assert!(
            surfaces
                .lock()
                .unwrap()
                .contains(&ManualInputSurface::Video),
            "manual click on Video panel must report ManualInputSurface::Video"
        );
    }

    #[gpui::test]
    fn playback_frames_keep_transport_and_volume_cached_and_skip_viewport_callback(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use gpui::size;
        use hikari_seams::VideoViewport;

        use crate::source::DummyVideoFrameSource;
        use crate::{ChapterMark, mark_chapters};

        struct CountingViewportSource {
            inner: DummyVideoFrameSource,
            fps: f64,
            viewport_callbacks: AtomicUsize,
        }

        impl VideoFrameSource for CountingViewportSource {
            fn metadata(&self) -> Option<VideoSourceMeta> {
                self.inner.metadata().map(|mut meta| {
                    meta.fps = self.fps;
                    meta
                })
            }
            fn current_video_frame(&self) -> Option<Arc<gpui::VideoFrameData>> {
                self.inner.current_video_frame()
            }
            fn current_subtitle_overlay(&self) -> Option<Arc<gpui::VideoFrameData>> {
                self.inner.current_subtitle_overlay()
            }
            fn on_viewport_changed(&self, viewport: &VideoViewport) {
                self.viewport_callbacks.fetch_add(1, Ordering::SeqCst);
                self.inner.on_viewport_changed(viewport);
            }
        }

        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
            mark_chapters(
                WindowId(0),
                vec![ChapterMark {
                    start_ms: 10_000,
                    number: 1,
                    name: Some("Ch 1".into()),
                }],
                cx,
            );
        });
        let source = Arc::new(CountingViewportSource {
            inner: DummyVideoFrameSource::with_solid_frame(1920, 1080),
            fps: 24_000.0 / 1_001.0,
            viewport_callbacks: AtomicUsize::new(0),
        });
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (view, vcx) = cx.add_window_view(|window, cx| {
            window.resize(size(px(800.0), px(520.0)));
            let mut panel = VideoPanelView::new(WindowId(0), i18n, cx);
            panel.set_frame_source(Some(Arc::clone(&source) as Arc<dyn VideoFrameSource>), cx);
            panel.seek_to_frame(5, cx);
            panel
        });
        vcx.run_until_parked();

        let read_counts = |vcx: &mut gpui::VisualTestContext| {
            view.read_with(vcx, |v, cx| {
                (
                    v.transport_buttons_view.read(cx).render_count(),
                    v.volume_view.read(cx).render_count(),
                    source.viewport_callbacks.load(Ordering::SeqCst),
                )
            })
        };

        let (base_buttons, base_volume, base_vp) = read_counts(vcx);
        assert!(base_buttons >= 1);
        assert!(base_volume >= 1);
        assert!(base_vp >= 1);

        for frame in 6..12 {
            view.update(vcx, |v, cx| {
                v.current_frame = frame;
                v.pts_ms = frame * 42;
                cx.notify();
            });
            vcx.run_until_parked();
        }
        let (after_frames_buttons, after_frames_volume, after_frames_vp) = read_counts(vcx);
        assert_eq!(
            after_frames_buttons, base_buttons,
            "mid-stream playback frames must not re-render cached transport buttons"
        );
        assert_eq!(
            after_frames_volume, base_volume,
            "mid-stream playback frames must not re-render cached volume control"
        );
        assert_eq!(
            after_frames_vp, base_vp,
            "frame/pts-only updates must not trigger source.on_viewport_changed"
        );

        view.update(vcx, |v, cx| v.toggle_play_pause_opt(None, cx));
        vcx.run_until_parked();
        let (after_play_buttons, after_play_volume, _) = read_counts(vcx);
        assert_eq!(after_play_buttons, after_frames_buttons + 1);
        assert_eq!(after_play_volume, after_frames_volume);

        view.update(vcx, |v, cx| v.toggle_mute(cx));
        vcx.run_until_parked();
        let (after_mute_buttons, after_mute_volume, _) = read_counts(vcx);
        assert_eq!(after_mute_buttons, after_play_buttons);
        assert_eq!(after_mute_volume, after_play_volume + 1);

        vcx.simulate_resize(size(px(900.0), px(560.0)));
        vcx.run_until_parked();
        let (_, _, after_resize_vp) = read_counts(vcx);
        assert!(
            after_resize_vp > after_frames_vp,
            "actual viewport resize must still notify source.on_viewport_changed"
        );

        let ratios_24fps = view.read_with(vcx, |v, _| v.chapter_marks_cache.ratios());
        assert_eq!(ratios_24fps.len(), 1);
        assert!(
            (ratios_24fps[0] - 240.0 / 999.0).abs() < 0.01,
            "unexpected 23.976fps chapter ratio: {ratios_24fps:?}"
        );

        let source2 = Arc::new(CountingViewportSource {
            inner: DummyVideoFrameSource::with_solid_frame(1920, 1080),
            fps: 60.0,
            viewport_callbacks: AtomicUsize::new(0),
        });
        view.update(vcx, |v, cx| {
            v.set_frame_source(Some(Arc::clone(&source2) as Arc<dyn VideoFrameSource>), cx);
        });
        vcx.run_until_parked();

        assert!(
            source2.viewport_callbacks.load(Ordering::SeqCst) >= 1,
            "swapping to a new same-resolution VideoFrameSource must deliver initial on_viewport_changed"
        );
        let ratios_60fps = view.read_with(vcx, |v, _| v.chapter_marks_cache.ratios());
        assert_eq!(ratios_60fps.len(), 1);
        assert!(
            (ratios_60fps[0] - 600.0 / 999.0).abs() < 0.01,
            "ChapterMarksCache must invalidate when FPS/timebase changes with same frame_count: {ratios_60fps:?}"
        );

        let vp2_before_frames = source2.viewport_callbacks.load(Ordering::SeqCst);
        for frame in 1..4 {
            view.update(vcx, |v, cx| {
                v.current_frame = frame;
                v.pts_ms = frame * 16;
                cx.notify();
            });
            vcx.run_until_parked();
        }
        assert_eq!(
            source2.viewport_callbacks.load(Ordering::SeqCst),
            vp2_before_frames,
            "mid-stream playback on swapped source must still skip redundant on_viewport_changed"
        );
    }
}
