use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Render,
    ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, size,
};
use hikari_a11y::ControlA11yExt;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPanelMeta, DockPlacement, Panel, PanelEvent, PanelInfo,
    PanelState,
};
use hikari_i18n::FluentArgs;
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nEntity, LocaleChanged, MediaSessionChanged, MediaSessionHandle, PanelDescriptor,
    PanelRegistration, PanelRegistrationStore, SettingsChanged, SettingsHandle,
    VideoOverlayOutcome, VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, active_theme,
    colour_to_rgba,
};
use hikari_video_panel_fit::{Size as FitSize, has_no_bars};
use hikari_visual_tools::{ScrollAction, ZoomModel};
use serde_json::json;

use crate::fit::{
    CHROME_BOTTOM_HEIGHT, CHROME_TOP_HEIGHT, VideoResizeSink, VideoResizeSinkHandle,
    VideoScrollSettings, compute_snapped_panel_size, compute_wheel_panel_size,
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
    scroll_settings: VideoScrollSettings,
    pause_on_click: bool,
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
    middle_drag_anchor: Option<Point2D>,
    vsync_scheduled: bool,
    released: bool,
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

        let (scroll_settings, pause_on_click, initial_volume) =
            if let Some(settings_handle) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                subscriptions.push(cx.subscribe(
                    &settings_handle,
                    |this, entity, _event: &SettingsChanged, cx| {
                        this.sync_from_settings(entity.read(cx));
                        cx.notify();
                    },
                ));
                let s = settings_handle.read(cx);
                let win = WindowId(0);
                (
                    VideoScrollSettings::from_settings(s),
                    s.boolean(ids::VIDEO_PAUSE_ON_CLICK, win),
                    (s.integer(ids::VIDEO_VOLUME, win).clamp(0, 100) as f32) / 100.0,
                )
            } else {
                (VideoScrollSettings::default(), false, 1.0)
            };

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

        cx.on_release(|this, _cx| {
            this.teardown();
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            i18n,
            stage: Rc::new(RefCell::new(StageShared::default())),
            local_source: None,
            local_resize_sink: None,
            scroll_settings,
            pause_on_click,
            script_size: (1280.0, 720.0),
            zoom_preset: ZoomPreset::Fit,
            zoom: 1.0,
            pan: Point2D::default(),
            aspect_choice: AspectChoice::Auto,
            matrix_choice: VideoMatrixChoice::Auto,
            fullscreen: false,
            playing: false,
            current_frame: 0,
            pts_ms: 0,
            volume: initial_volume,
            middle_drag_anchor: None,
            vsync_scheduled: false,
            released: false,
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

    fn sync_from_settings(&mut self, settings: &hikari_shell::SettingsEntity) {
        let prev_snap = self.scroll_settings.snap_enabled();
        let win = WindowId(0);
        self.scroll_settings = VideoScrollSettings::from_settings(settings);
        self.pause_on_click = settings.boolean(ids::VIDEO_PAUSE_ON_CLICK, win);
        self.volume = (settings.integer(ids::VIDEO_VOLUME, win).clamp(0, 100) as f32) / 100.0;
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
        self.local_source = source;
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

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn current_frame(&self) -> i64 {
        self.current_frame
    }

    pub fn volume(&self) -> f32 {
        self.volume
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

    pub fn set_zoom_preset(&mut self, preset: ZoomPreset, cx: &mut Context<Self>) {
        self.zoom_preset = preset;
        self.zoom = preset.zoom_factor();
        if matches!(preset, ZoomPreset::Fit) {
            self.pan = Point2D::default();
        }
        cx.notify();
    }

    pub fn set_zoom(&mut self, zoom: f64, cx: &mut Context<Self>) {
        let clamped = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom = clamped;
        self.zoom_preset = ZoomPreset::Custom(clamped);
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
        self.fullscreen = !self.fullscreen;
        cx.notify();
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
        self.playing = !self.playing;
        if let Some(source) = self.active_source(cx) {
            source.on_play_pause_requested();
        }
        if self.playing {
            self.schedule_vsync_tick(window, cx);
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

    pub fn seek_to_frame(&mut self, frame: i64, cx: &mut Context<Self>) {
        let max_frame = self
            .active_meta(cx)
            .map_or(i64::MAX, |m| m.frame_count.saturating_sub(1).max(0));
        let clamped = frame.clamp(0, max_frame);
        self.current_frame = clamped;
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
        let Some(ctx) = sink.resize_context(PANEL_VIDEO, cx) else {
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
                let Some(ctx) = sink.resize_context(PANEL_VIDEO, cx) else {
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
                let factor = (1.0 + 0.125 * signed).clamp(0.125, 10.0);
                self.set_zoom(self.zoom * factor, cx);
                true
            }
            ScrollAction::Pan => {
                self.set_pan(
                    Point2D::new(self.pan.x + 20.0 * notches_x, self.pan.y + 20.0 * notches_y),
                    cx,
                );
                true
            }
            ScrollAction::PanSwapped => {
                self.set_pan(
                    Point2D::new(self.pan.x + 20.0 * notches_y, self.pan.y + 20.0 * notches_x),
                    cx,
                );
                true
            }
            ScrollAction::Nothing => {
                if self.scroll_settings.model == ZoomModel::Legacy
                    && !modifiers.control
                    && !modifiers.shift
                {
                    let factor = (1.0 + 0.125 * notches).clamp(0.125, 10.0);
                    self.set_zoom(self.zoom * factor, cx);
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
            return;
        }
        if ev.button == MouseButton::Middle {
            self.middle_drag_anchor = Some(pos);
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
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        if let Some(anchor) = self.middle_drag_anchor {
            let dx = pos.x - anchor.x;
            let dy = pos.y - anchor.y;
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
        if ev.button == MouseButton::Middle && self.middle_drag_anchor.take().is_some() {
            return;
        }
        let pos = Point2D::new(f64::from(ev.position.x), f64::from(ev.position.y));
        let _ = self.inject_pointer(
            VideoPointerEvent {
                kind: VideoPointerKind::Up,
                position: pos,
                button: Some(ev.button),
                modifiers: ev.modifiers,
            },
            window,
            cx,
        );
    }

    fn handle_hover(&mut self, hovered: &bool, window: &mut Window, cx: &mut Context<Self>) {
        if !hovered {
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
        let viewport = self.viewport();
        if cx.has_global::<VideoOverlayRegistry>() {
            let outcome = cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                reg.dispatch_key_down(ev, &viewport, window, cx)
            });
            if outcome.is_consumed() {
                if outcome.needs_repaint() {
                    cx.notify();
                }
                return;
            }
        }
        match ev.keystroke.key.as_str() {
            "left" => self.step_frame(-1, cx),
            "right" => self.step_frame(1, cx),
            "space" => self.toggle_play_pause(window, cx),
            "escape" if self.fullscreen => {
                self.fullscreen = false;
                cx.notify();
            }
            _ => {}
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
                        cx.listener(|this, _ev, _window, cx| {
                            let next = this.aspect_choice.cycle_next();
                            this.set_aspect_choice(next, cx);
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
                        cx.listener(|this, _ev, _window, cx| {
                            this.toggle_fullscreen(cx);
                        }),
                    ),
            );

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
            .on_hover(cx.listener(Self::handle_hover))
            .on_scroll(cx.listener(Self::handle_scroll_wheel))
            .child(stage_el);

        if !has_video {
            stage_wrap = stage_wrap.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(muted)
                    .child(no_video_text),
            );
        }

        let bottom_bar = div()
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
                        cx.listener(|this, _ev, window, cx| {
                            this.toggle_play_pause(window, cx);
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
                        cx.listener(|this, _ev, _window, cx| {
                            this.stop_playback(cx);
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
                        cx.listener(|this, _ev, _window, cx| {
                            this.step_frame(-1, cx);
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
                        cx.listener(|this, _ev, _window, cx| {
                            this.step_frame(1, cx);
                        }),
                    ),
            )
            .child(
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
                    ),
            )
            .child(div().text_color(muted).child(frame_text))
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

        div()
            .id("video-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(panel_bg)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_key_up(cx.listener(Self::handle_key_up))
            .child(top_bar)
            .child(stage_wrap)
            .child(bottom_bar)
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
