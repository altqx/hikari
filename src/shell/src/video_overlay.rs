use std::borrow::Cow;
use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, CursorStyle, Entity, FocusHandle, Global,
    KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, SharedString, Window,
};
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::WindowId;

/// Visual-tool views the Video panel mounts: the tool rail beside the stage, the option bar
/// above the transport, the pointer readout in the transport row, and the stage overlay.
#[derive(Clone)]
pub struct VideoToolChrome {
    pub rail: AnyView,
    pub bar: AnyView,
    pub readout: AnyView,
    pub stage: AnyView,
    pub typesetting: FullscreenTypesettingChrome,
}

pub type FocusLookup = Rc<dyn Fn(&App) -> Option<FocusHandle>>;

/// The panes full-screen typesetting lays around the frame: top bar, named tool rail, tool
/// inspector, active-line box, and status row.
#[derive(Clone)]
pub struct FullscreenTypesettingChrome {
    pub top: AnyView,
    pub rail: AnyView,
    pub rail_focus: FocusHandle,
    pub inspector: AnyView,
    pub line_box: AnyView,
    pub line_text_focus: FocusLookup,
    pub status: AnyView,
}

/// What the active Video panel reports about its full-screen state and playback.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoFullscreenState {
    pub has_video: bool,
    pub active: bool,
    pub typesetting: bool,
    pub playing: bool,
    pub frame: i64,
    pub frame_count: i64,
    pub position_ms: i64,
    pub width: i32,
    pub height: i32,
    pub zoom_text: SharedString,
}

/// A full-screen change asked of the active Video panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoFullscreenRequest {
    ToggleTypesetting,
    Simple,
    Leave,
    FocusPicture,
}

pub type VideoFullscreenRequestFn =
    dyn Fn(VideoFullscreenRequest, Option<&mut Window>, &mut App) -> Option<VideoFullscreenState>;
pub type VideoFullscreenStateFn = dyn Fn(WindowId, &App) -> Option<VideoFullscreenState>;
pub type VideoFullscreenTimeFieldFn = dyn Fn(WindowId, &App) -> Option<AnyView>;

/// Installed by the Video panel; reads and changes the full-screen state of a shell window's panel,
/// giving `None` when that window has no Video panel.
#[derive(Clone)]
pub struct VideoFullscreenControl {
    pub request: Rc<VideoFullscreenRequestFn>,
    pub state: Rc<VideoFullscreenStateFn>,
    pub time_field: Rc<VideoFullscreenTimeFieldFn>,
}

impl Global for VideoFullscreenControl {}

impl VideoFullscreenControl {
    pub fn request(
        request: VideoFullscreenRequest,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Option<VideoFullscreenState> {
        let control = cx.try_global::<Self>()?.request.clone();
        control(request, window, cx)
    }

    pub fn state(shell: WindowId, cx: &App) -> Option<VideoFullscreenState> {
        (cx.try_global::<Self>()?.state)(shell, cx)
    }

    /// The Video panel's editable time, for the status row of full-screen typesetting.
    pub fn time_field(shell: WindowId, cx: &App) -> Option<AnyView> {
        (cx.try_global::<Self>()?.time_field)(shell, cx)
    }
}

pub type VideoToolChromeFn = dyn Fn(WindowId, &mut App) -> VideoToolChrome;

/// Builds a fresh [`VideoToolChrome`] for each Video panel, given the shell window it is in.
#[derive(Clone)]
pub struct VideoToolChromeFactory(pub Rc<VideoToolChromeFn>);

impl Global for VideoToolChromeFactory {}

impl VideoToolChromeFactory {
    pub fn build(shell: WindowId, cx: &mut App) -> Option<VideoToolChrome> {
        let factory = cx.try_global::<Self>()?.0.clone();
        Some(factory(shell, cx))
    }
}

/// Kind of pointer interaction routed from the Video panel to active overlays and visual tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoPointerKind {
    Down,
    Move,
    Up,
    Leave,
    DoubleClick,
}

/// Pointer event delivered in logical stage/screen coordinates alongside [`VideoViewport`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoPointerEvent {
    pub kind: VideoPointerKind,
    pub position: Point2D,
    pub button: Option<MouseButton>,
    pub modifiers: Modifiers,
}

/// A mouse wheel turn over the video; `steps` is positive when turned away from the user.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoWheelEvent {
    pub position: Point2D,
    pub modifiers: Modifiers,
    pub steps: i32,
}

/// Dispatch result returned by [`VideoOverlay::handle_pointer`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VideoOverlayOutcome {
    #[default]
    Ignored,
    /// The overlay changed what it draws; the event is still the Video panel's.
    NeedsRepaint,
    Consumed,
    ConsumedAndNeedsRepaint,
}

impl VideoOverlayOutcome {
    pub const fn is_consumed(self) -> bool {
        matches!(self, Self::Consumed | Self::ConsumedAndNeedsRepaint)
    }

    pub const fn needs_repaint(self) -> bool {
        matches!(self, Self::NeedsRepaint | Self::ConsumedAndNeedsRepaint)
    }

    /// The same outcome with the event left to the Video panel.
    pub const fn unclaimed(self) -> Self {
        if self.needs_repaint() {
            Self::NeedsRepaint
        } else {
            Self::Ignored
        }
    }
}

/// Overlay layer drawn on top of the Video panel canvas (B3) by sibling crates (such as B4 visual tools).
pub trait VideoOverlay: Send + 'static {
    fn id(&self) -> &str;

    fn z_order(&self) -> i32 {
        0
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn hit_test(&self, _pos: Point2D, _viewport: &VideoViewport) -> bool {
        false
    }

    /// Returns `true` when this overlay consumes wheel events at `pos` instead of Video zoom/pan.
    fn takes_wheel(
        &self,
        _viewport: &VideoViewport,
        _pos: Point2D,
        _mods: Modifiers,
        _window: &Window,
        _cx: &App,
    ) -> bool {
        false
    }

    /// Gets the wheel turns that [`VideoOverlay::takes_wheel`] claims and those the video has no use for.
    fn handle_wheel(
        &mut self,
        _event: &VideoWheelEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        VideoOverlayOutcome::Ignored
    }

    fn handle_pointer(
        &mut self,
        _event: &VideoPointerEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        VideoOverlayOutcome::Ignored
    }

    fn paint(&mut self, viewport: &VideoViewport, window: &mut Window, cx: &mut App);
}

/// Interactive visual editing tool active on the Video canvas (one active tool at a time).
pub trait VisualTool: VideoOverlay {
    fn tool_id(&self) -> &str;

    fn cursor(
        &self,
        _pos: Point2D,
        _viewport: &VideoViewport,
        _window: &Window,
        _cx: &App,
    ) -> CursorStyle {
        CursorStyle::Arrow
    }

    /// Returns `true` when this tool draws its own reticle and wants the platform cursor hidden at `pos`.
    fn hides_cursor(
        &self,
        _pos: Point2D,
        _viewport: &VideoViewport,
        _window: &Window,
        _cx: &App,
    ) -> bool {
        false
    }

    fn handle_key_down(
        &mut self,
        _event: &KeyDownEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        VideoOverlayOutcome::Ignored
    }

    fn handle_key_up(
        &mut self,
        _event: &KeyUpEvent,
        _viewport: &VideoViewport,
        _window: &mut Window,
        _cx: &mut App,
    ) -> VideoOverlayOutcome {
        VideoOverlayOutcome::Ignored
    }

    fn activate(&mut self, _cx: &mut App) {}

    fn deactivate(&mut self, _cx: &mut App) {}

    fn cancel(&mut self, _cx: &mut App) {}
}

/// Callback invoked once when a one-shot video point-pick finishes (`Some(script_point)`) or cancels (`None`).
pub type PointPickCallback = Box<dyn FnOnce(Option<Point2D>, &mut App) + 'static>;

/// Pending one-shot video canvas point-pick request (for example from Node Effects B8).
pub struct PointPickRequest {
    pub id: u64,
    pub label_ftl: Option<Cow<'static, str>>,
    pub on_complete: PointPickCallback,
}

struct OverlaySlot {
    overlay: Box<dyn VideoOverlay>,
    insertion_order: usize,
}

struct OverlayRevision;

/// Global registry decoupling Video (B3) from Visual tools (B4) and point-pick callers (B8).
#[derive(Default)]
pub struct VideoOverlayRegistry {
    overlays: Vec<OverlaySlot>,
    tools: Vec<Box<dyn VisualTool>>,
    active_tool: Option<String>,
    active_point_pick: Option<PointPickRequest>,
    suppress_post_pick_drag: bool,
    suppress_post_pick_double_click: bool,
    next_order: usize,
    next_pick_id: u64,
    revision: Option<Entity<OverlayRevision>>,
}

impl Global for VideoOverlayRegistry {}

impl VideoOverlayRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_revision(&mut self, cx: &mut App) -> Entity<OverlayRevision> {
        self.revision
            .get_or_insert_with(|| cx.new(|_| OverlayRevision))
            .clone()
    }

    fn notify_changed(&mut self, cx: &mut App) {
        let rev = self.ensure_revision(cx);
        cx.notify(rev.entity_id());
    }

    /// Subscribes the currently prepainting cached view to registry state changes without
    /// firing global observers during paint.
    pub fn track_invalidation(cx: &mut App) {
        let Some(existing) = cx.try_global::<Self>().map(|reg| reg.revision.clone()) else {
            return;
        };
        let rev = match existing {
            Some(rev) => rev,
            None => cx.update_global::<Self, _>(|reg, cx| reg.ensure_revision(cx)),
        };
        let _ = rev.read(cx);
    }

    pub fn overlay_count(&self) -> usize {
        self.overlays.len()
    }

    pub fn tool_count(&self) -> usize {
        self.tools.len()
    }

    pub fn register_overlay(&mut self, overlay: Box<dyn VideoOverlay>, cx: &mut App) {
        let id = overlay.id().to_owned();
        self.overlays.retain(|slot| slot.overlay.id() != id);
        let insertion_order = self.next_order;
        self.next_order += 1;
        self.overlays.push(OverlaySlot {
            overlay,
            insertion_order,
        });
        self.overlays
            .sort_by_key(|slot| (slot.overlay.z_order(), slot.insertion_order));
        self.notify_changed(cx);
    }

    pub fn unregister_overlay(&mut self, id: &str, cx: &mut App) -> bool {
        let before = self.overlays.len();
        self.overlays.retain(|slot| slot.overlay.id() != id);
        let removed = self.overlays.len() != before;
        if removed {
            self.notify_changed(cx);
        }
        removed
    }

    pub fn overlay_ids(&self) -> Vec<&str> {
        self.overlays.iter().map(|slot| slot.overlay.id()).collect()
    }

    pub fn register_tool(&mut self, tool: Box<dyn VisualTool>) {
        let id = tool.tool_id().to_owned();
        self.tools.retain(|existing| existing.tool_id() != id);
        self.tools.push(tool);
    }

    pub fn unregister_tool(&mut self, tool_id: &str, cx: &mut App) -> bool {
        if self.active_tool.as_deref() == Some(tool_id) {
            self.set_active_tool(None, cx);
        }
        let before = self.tools.len();
        self.tools.retain(|tool| tool.tool_id() != tool_id);
        self.tools.len() != before
    }

    pub fn tool_ids(&self) -> Vec<&str> {
        self.tools.iter().map(|tool| tool.tool_id()).collect()
    }

    pub fn active_tool_id(&self) -> Option<&str> {
        self.active_tool.as_deref()
    }

    pub fn set_active_tool(&mut self, tool_id: Option<&str>, cx: &mut App) -> bool {
        if self.active_tool.as_deref() == tool_id {
            return false;
        }
        let deactivated = if let Some(prev_id) = self.active_tool.take() {
            if let Some(prev) = self.tools.iter_mut().find(|t| t.tool_id() == prev_id) {
                prev.deactivate(cx);
            }
            true
        } else {
            false
        };
        let Some(next_id) = tool_id else {
            if deactivated {
                self.notify_changed(cx);
            }
            return true;
        };
        if let Some(next) = self.tools.iter_mut().find(|t| t.tool_id() == next_id) {
            self.active_tool = Some(next_id.to_owned());
            next.activate(cx);
            self.notify_changed(cx);
            true
        } else {
            if deactivated {
                self.notify_changed(cx);
            }
            false
        }
    }

    pub fn cancel_active_tool(&mut self, cx: &mut App) -> bool {
        if self.cancel_point_pick(cx) {
            return true;
        }
        let Some(active_id) = self.active_tool.as_deref() else {
            return false;
        };
        if let Some(tool) = self.tools.iter_mut().find(|t| t.tool_id() == active_id) {
            tool.cancel(cx);
            self.notify_changed(cx);
            true
        } else {
            false
        }
    }

    pub fn begin_point_pick(
        &mut self,
        label_ftl: Option<Cow<'static, str>>,
        on_complete: PointPickCallback,
        cx: &mut App,
    ) -> u64 {
        if let Some(prev) = self.active_point_pick.take() {
            cx.defer(move |cx| (prev.on_complete)(None, cx));
        }
        self.next_pick_id = self.next_pick_id.wrapping_add(1).max(1);
        let id = self.next_pick_id;
        self.active_point_pick = Some(PointPickRequest {
            id,
            label_ftl,
            on_complete,
        });
        self.notify_changed(cx);
        id
    }

    /// Starts a one-shot point-pick through the global [`VideoOverlayRegistry`], cancelling any prior
    /// pick synchronously after releasing the global borrow so callbacks may access the registry.
    pub fn begin_point_pick_global(
        label_ftl: Option<Cow<'static, str>>,
        on_complete: PointPickCallback,
        cx: &mut App,
    ) -> Option<u64> {
        if !cx.has_global::<Self>() {
            return None;
        }
        let (prev, id) = cx.update_global::<Self, _>(|reg, cx| {
            let prev = reg.active_point_pick.take();
            reg.next_pick_id = reg.next_pick_id.wrapping_add(1).max(1);
            let id = reg.next_pick_id;
            reg.active_point_pick = Some(PointPickRequest {
                id,
                label_ftl,
                on_complete,
            });
            reg.notify_changed(cx);
            (prev, id)
        });
        if let Some(prev) = prev {
            (prev.on_complete)(None, cx);
        }
        Some(id)
    }

    pub fn is_point_pick_active(&self) -> bool {
        self.active_point_pick.is_some()
    }

    pub fn active_point_pick_id(&self) -> Option<u64> {
        self.active_point_pick.as_ref().map(|req| req.id)
    }

    pub fn active_point_pick_label_ftl(&self) -> Option<&str> {
        self.active_point_pick
            .as_ref()
            .and_then(|req| req.label_ftl.as_deref())
    }

    pub fn complete_point_pick(&mut self, point: Point2D, cx: &mut App) -> bool {
        let Some(req) = self.active_point_pick.take() else {
            return false;
        };
        self.notify_changed(cx);
        cx.defer(move |cx| (req.on_complete)(Some(point), cx));
        true
    }

    /// Completes the active point-pick through the global [`VideoOverlayRegistry`] and runs its callback
    /// synchronously after releasing the global borrow.
    pub fn complete_point_pick_global(point: Point2D, cx: &mut App) -> bool {
        if !cx.has_global::<Self>() {
            return false;
        }
        let Some(req) = cx.update_global::<Self, _>(|reg, cx| {
            let req = reg.active_point_pick.take();
            if req.is_some() {
                reg.notify_changed(cx);
            }
            req
        }) else {
            return false;
        };
        (req.on_complete)(Some(point), cx);
        true
    }

    pub fn cancel_point_pick(&mut self, cx: &mut App) -> bool {
        let Some(req) = self.active_point_pick.take() else {
            return false;
        };
        self.notify_changed(cx);
        cx.defer(move |cx| (req.on_complete)(None, cx));
        true
    }

    /// Cancels the active point-pick through the global [`VideoOverlayRegistry`] and runs its callback
    /// synchronously after releasing the global borrow.
    pub fn cancel_point_pick_global(cx: &mut App) -> bool {
        if !cx.has_global::<Self>() {
            return false;
        }
        let Some(req) = cx.update_global::<Self, _>(|reg, cx| {
            let req = reg.active_point_pick.take();
            if req.is_some() {
                reg.notify_changed(cx);
            }
            req
        }) else {
            return false;
        };
        (req.on_complete)(None, cx);
        true
    }

    pub fn cursor(
        &self,
        pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> CursorStyle {
        if self.active_point_pick.is_some() {
            return CursorStyle::Crosshair;
        }
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            return tool.cursor(pos, viewport, window, cx);
        }
        CursorStyle::Arrow
    }

    pub fn hides_cursor(
        &self,
        pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> bool {
        if self.active_point_pick.is_some() {
            return false;
        }
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            return tool.hides_cursor(pos, viewport, window, cx);
        }
        false
    }

    pub fn dispatch_key_down(
        &mut self,
        event: &KeyDownEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if self.active_point_pick.is_some() && event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.cancel_point_pick(cx);
            return VideoOverlayOutcome::ConsumedAndNeedsRepaint;
        }
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter_mut().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            return tool.handle_key_down(event, viewport, window, cx);
        }
        VideoOverlayOutcome::Ignored
    }

    pub fn dispatch_key_up(
        &mut self,
        event: &KeyUpEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter_mut().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            return tool.handle_key_up(event, viewport, window, cx);
        }
        VideoOverlayOutcome::Ignored
    }

    pub fn takes_wheel(
        &self,
        viewport: &VideoViewport,
        pos: Point2D,
        mods: Modifiers,
        window: &Window,
        cx: &App,
    ) -> bool {
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
            && tool.takes_wheel(viewport, pos, mods, window, cx)
        {
            return true;
        }
        self.overlays.iter().rev().any(|slot| {
            slot.overlay.is_enabled() && slot.overlay.takes_wheel(viewport, pos, mods, window, cx)
        })
    }

    pub fn dispatch_wheel(
        &mut self,
        event: &VideoWheelEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter_mut().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            let outcome = tool.handle_wheel(event, viewport, window, cx);
            if outcome.is_consumed() {
                return outcome;
            }
        }
        for slot in self.overlays.iter_mut().rev() {
            if slot.overlay.is_enabled() {
                let outcome = slot.overlay.handle_wheel(event, viewport, window, cx);
                if outcome.is_consumed() {
                    return outcome;
                }
            }
        }
        VideoOverlayOutcome::Ignored
    }

    pub fn dispatch_pointer(
        &mut self,
        event: &VideoPointerEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if self.active_point_pick.is_some() {
            match event.kind {
                VideoPointerKind::Down if event.button == Some(MouseButton::Left) => {
                    let picked = viewport
                        .screen_to_script(event.position)
                        .unwrap_or(event.position);
                    self.suppress_post_pick_drag = true;
                    self.suppress_post_pick_double_click = true;
                    self.complete_point_pick(picked, cx);
                    return VideoOverlayOutcome::ConsumedAndNeedsRepaint;
                }
                VideoPointerKind::Down if event.button == Some(MouseButton::Right) => {
                    self.suppress_post_pick_drag = true;
                    self.suppress_post_pick_double_click = true;
                    self.cancel_point_pick(cx);
                    return VideoOverlayOutcome::ConsumedAndNeedsRepaint;
                }
                VideoPointerKind::Down | VideoPointerKind::Up | VideoPointerKind::DoubleClick => {
                    return VideoOverlayOutcome::Consumed;
                }
                VideoPointerKind::Move | VideoPointerKind::Leave => {
                    return VideoOverlayOutcome::Ignored;
                }
            }
        }

        if self.suppress_post_pick_drag {
            match event.kind {
                VideoPointerKind::Move => return VideoOverlayOutcome::Consumed,
                VideoPointerKind::Up => {
                    self.suppress_post_pick_drag = false;
                    return VideoOverlayOutcome::Consumed;
                }
                VideoPointerKind::DoubleClick => {
                    self.suppress_post_pick_double_click = false;
                    return VideoOverlayOutcome::Consumed;
                }
                VideoPointerKind::Leave => {
                    self.suppress_post_pick_drag = false;
                    self.suppress_post_pick_double_click = false;
                }
                VideoPointerKind::Down => {
                    self.suppress_post_pick_drag = false;
                    self.suppress_post_pick_double_click = false;
                }
            }
        } else if self.suppress_post_pick_double_click {
            match event.kind {
                VideoPointerKind::DoubleClick => {
                    self.suppress_post_pick_double_click = false;
                    self.suppress_post_pick_drag = true;
                    return VideoOverlayOutcome::Consumed;
                }
                VideoPointerKind::Down | VideoPointerKind::Leave => {
                    self.suppress_post_pick_double_click = false;
                }
                VideoPointerKind::Move | VideoPointerKind::Up => {}
            }
        }

        let mut repaint = false;
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter_mut().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            let outcome = tool.handle_pointer(event, viewport, window, cx);
            if outcome.is_consumed() {
                return outcome;
            }
            repaint |= outcome.needs_repaint();
        }

        for slot in self.overlays.iter_mut().rev() {
            if !slot.overlay.is_enabled() {
                continue;
            }
            let outcome = slot.overlay.handle_pointer(event, viewport, window, cx);
            if outcome.is_consumed() {
                return outcome;
            }
            repaint |= outcome.needs_repaint();
        }
        if repaint {
            VideoOverlayOutcome::NeedsRepaint
        } else {
            VideoOverlayOutcome::Ignored
        }
    }

    pub fn paint_all(&mut self, viewport: &VideoViewport, window: &mut Window, cx: &mut App) {
        for slot in &mut self.overlays {
            if slot.overlay.is_enabled() {
                slot.overlay.paint(viewport, window, cx);
            }
        }
        if let Some(active_id) = self.active_tool.as_deref()
            && let Some(tool) = self.tools.iter_mut().find(|t| t.tool_id() == active_id)
            && tool.is_enabled()
        {
            tool.paint(viewport, window, cx);
        }
    }
}
