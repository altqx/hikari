use std::time::{Duration, Instant};

use gpui::{
    Along as _, AnyElement, AnyWindowHandle, App, AppContext as _, Axis, Bounds, Context, Entity,
    Global, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, Render, SharedString, Size, StatefulInteractiveElement, Styled as _,
    Task, Window, WindowBackgroundAppearance, WindowId, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use gpui_component::Placement;
use gpui_component::dock::{AnyDrag, DropTarget, NodeId, PaneNode, PaneRef, PanelId};
use raw_window_handle::RawWindowHandle;

use crate::chrome::{DockPalette, drop_highlight};
use crate::error::DockError;
use crate::floating::{FloatingEntry, FloatingHost, places_windows, with_shadow, without_shadow};
use crate::focus::workspace_for_window;
use crate::group_header::DragTitle;
use crate::header::DOCK_HEADER_HEIGHT;
use crate::panel::{DockArea, DockPanelEntry, DockPlacement, InsertTarget};
use crate::place::docked_rect;
use crate::workspace::{DockWorkspace, DockWorkspaceEvent, middle_bounds};

pub(crate) const DRAGGED_OPACITY: f32 = 0.7;

const NOWHERE: Point<Pixels> = Point {
    x: px(-100_000.0),
    y: px(-100_000.0),
};

#[derive(Clone)]
pub(crate) enum Dragged {
    Panels { names: Vec<String>, shown: usize },
    Window,
}

impl Dragged {
    pub(crate) fn one(name: &str) -> Self {
        Self::Panels {
            names: vec![name.to_owned()],
            shown: 0,
        }
    }
}

struct DraggedPanels;

pub(crate) struct DragPress {
    source: AnyWindowHandle,
    from: Point<Pixels>,
    dragged: Dragged,
}

impl DragPress {
    /// Qt's `startDragDistance`.
    const DISTANCE: f64 = 10.0;
}

pub type FrontWindowFinder = fn(x: i32, y: i32, except: Option<isize>) -> Option<Option<isize>>;

struct FrontWindow(FrontWindowFinder);

impl Global for FrontWindow {}

/// Sets how to find the frontmost window of any program at a point in device pixels, leaving out
/// one window. It gives `None` where the system doesn't tell, and gpui's own order is used then.
pub fn set_front_window_finder(finder: FrontWindowFinder, cx: &mut App) {
    cx.set_global(FrontWindow(finder));
}

pub(crate) struct PanelDrag {
    panels: Vec<String>,
    shown: usize,
    source: WindowId,
    floats: bool,
    window: Option<AnyWindowHandle>,
    opening: Option<AnyWindowHandle>,
    grab: Point<Pixels>,
    size: Size<Pixels>,
    at: ScreenPoint,
    over: Option<AnyWindowHandle>,
    edge: Option<PanelDrop>,
    asked: Option<AskedMove>,
    passing_on: bool,
    released: bool,
    drop: Option<PanelDrop>,
}

impl PanelDrag {
    pub(crate) fn moves(&self, window: WindowId) -> bool {
        self.window.is_some_and(|w| w.window_id() == window)
    }

    pub(crate) fn opens(&mut self, window: AnyWindowHandle, panels: &[String]) {
        if self.floats && self.window.is_none() && self.panels == panels {
            self.opening = Some(window);
        }
    }

    fn carried(&self) -> Option<AnyWindowHandle> {
        self.window.or(self.opening)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PanelDrop {
    pub(crate) window: AnyWindowHandle,
    pub(crate) node: NodeId,
    pub(crate) spot: DropSpot,
}

impl PanelDrop {
    pub(crate) fn on(target: DropTarget, window: AnyWindowHandle) -> Self {
        Self {
            window,
            node: target.node(),
            spot: target
                .placement()
                .map_or(DropSpot::Tab(None), DropSpot::Beside),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum DropSpot {
    Tab(Option<usize>),
    Beside(Placement),
    Edge(Placement, Pixels),
}

fn edge_drop(
    area: &DockArea,
    position: Point<Pixels>,
    size: Size<Pixels>,
) -> Option<(NodeId, DropSpot)> {
    const STRIP: Pixels = px(24.0);
    let bounds = middle_bounds(area);
    let strip = STRIP.min(bounds.size.width.min(bounds.size.height) / 6.0);
    let (placement, distance) = [
        (Placement::Left, position.x - bounds.left()),
        (Placement::Right, bounds.right() - position.x),
        (Placement::Top, position.y - bounds.top()),
        (Placement::Bottom, bounds.bottom() - position.y),
    ]
    .into_iter()
    .min_by_key(|(_, distance)| *distance)?;
    let root = area.layout(DockPlacement::Center)?.root();
    let PaneRef::Split { axis, children, .. } = root.kind() else {
        return None;
    };
    if distance < px(0.0) || distance >= strip {
        return None;
    }
    let across = placement.axis();
    let beside = if axis == across { children.len() } else { 1 };
    let fair = bounds.size.along(across) / (beside + 1) as f32;
    let length = size.along(across).min(fair);
    Some((root.id(), DropSpot::Edge(placement, length)))
}

pub(crate) fn edge_highlight(
    host: &Entity<FloatingHost>,
    window: WindowId,
    cx: &App,
) -> Option<AnyElement> {
    let edge = host.read(cx).drag.as_ref()?.edge?;
    let DropSpot::Edge(placement, length) = edge.spot else {
        return None;
    };
    let strip = drop_highlight(&DockPalette::from_app(cx));
    let strip = match placement {
        Placement::Left => strip.left_0().top_0().bottom_0().w(length),
        Placement::Right => strip.right_0().top_0().bottom_0().w(length),
        Placement::Top => strip.top_0().left_0().right_0().h(length),
        Placement::Bottom => strip.bottom_0().left_0().right_0().h(length),
    };
    (edge.window.window_id() == window).then(|| strip.into_any_element())
}

#[derive(Clone, Copy, Default)]
struct ScreenPoint {
    x: f32,
    y: f32,
}

impl ScreenPoint {
    fn of(position: Point<Pixels>, window: &Window) -> Self {
        let scale = window.scale_factor();
        let at = window.bounds().origin + position;
        Self {
            x: f32::from(at.x) * scale,
            y: f32::from(at.y) * scale,
        }
    }

    fn logical(self, window: &Window) -> Point<Pixels> {
        let scale = window.scale_factor();
        point(px(self.x / scale), px(self.y / scale))
    }

    fn inside(self, window: &Window) -> Point<Pixels> {
        self.logical(window) - window.bounds().origin
    }

    fn is_on(self, window: &Window) -> bool {
        without_shadow(window.bounds(), window).contains(&self.logical(window))
    }
}

/// On X11, pointer positions count from the old place until the window has moved.
#[derive(Clone, Copy)]
struct AskedMove {
    from: Point<Pixels>,
    since: Instant,
}

impl AskedMove {
    const LONGEST: Duration = Duration::from_millis(100);

    fn is_done(self, origin: Point<Pixels>) -> bool {
        origin != self.from || self.since.elapsed() > Self::LONGEST
    }
}

pub(crate) fn drag_handle<E: StatefulInteractiveElement>(
    handle: E,
    dragged: Dragged,
    title: SharedString,
) -> E {
    handle.on_drag(AnyDrag::new(DraggedPanels), move |_, _, window, cx| {
        if let Some(ws) = workspace_for_window(window.window_handle().window_id(), cx) {
            let source = window.window_handle();
            let host = ws.read(cx).floating_host().clone();
            host.update(cx, |host, _| {
                host.drag_press = Some(DragPress {
                    source,
                    from: host.pressed_at,
                    dragged: dragged.clone(),
                });
            });
        }
        let title = title.clone();
        cx.new(|cx| DragPreview {
            title: (!places_windows(cx)).then(|| cx.new(|_| DragTitle { title })),
        })
    })
}

struct DragPreview {
    title: Option<Entity<DragTitle>>,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().when_some(self.title.clone(), |preview, title| {
            gpui::ParentElement::child(preview, title)
        })
    }
}

// MUST KILL: has to be painted before the dock area, to hear the pointer first.
pub(crate) fn drag_tracker(host: Entity<FloatingHost>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let on_press = host.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase.capture() && event.button == MouseButton::Left {
                    on_press.update(cx, |host, _| host.pressed_at = event.position);
                }
            });
            let on_move = host.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() {
                    pointer_moved(&on_move, event, window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.capture() && event.button == MouseButton::Left {
                    pointer_released(&host, event, window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

pub(crate) fn dropped_on_area(
    host: &Entity<FloatingHost>,
    item: &AnyDrag,
    target: PanelDrop,
    cx: &mut App,
) {
    if item.value().is::<DraggedPanels>() {
        host.update(cx, |host, _| {
            if let Some(drag) = &mut host.drag {
                drag.drop = Some(target);
            }
        });
    }
}

pub(crate) fn dropped_on_tab(
    item: &AnyDrag,
    node: NodeId,
    ix: usize,
    window: &Window,
    cx: &mut App,
) {
    let target = PanelDrop {
        window: window.window_handle(),
        node,
        spot: DropSpot::Tab(Some(ix)),
    };
    if let Some(ws) = workspace_for_window(target.window.window_id(), cx) {
        let host = ws.read(cx).floating_host().clone();
        dropped_on_area(&host, item, target, cx);
    }
}

fn begin(press: DragPress, cx: &mut App) {
    let source = press.source;
    if start(press, cx).is_none() {
        let _ = source.update(cx, |_, window, cx| cx.stop_active_drag(window));
    }
}

fn start(press: DragPress, cx: &mut App) -> Option<()> {
    let DragPress {
        source,
        from,
        dragged,
    } = press;
    let id = source.window_id();
    let ws = workspace_for_window(id, cx)?;
    let host = ws.read(cx).floating_host().clone();
    let area = host.read(cx).area_in(id)?;
    let in_window = area_panels(area.read(cx), cx);
    let (names, shown) = match dragged {
        Dragged::Window => (in_window.clone(), 0),
        Dragged::Panels { names, shown } => (names, shown),
    };
    let whole = in_window.iter().all(|name| names.contains(name));
    let from_main = id == ws.read(cx).main_window_id();
    let still_here = names.iter().all(|name| in_window.contains(name));
    if names.is_empty() || !still_here || (whole && from_main) {
        return None;
    }
    let floats = places_windows(cx) && names.iter().all(|name| ws.read(cx).floatable(name));
    let place = docked_rect(
        &area.read(cx).dump(cx),
        middle_bounds(area.read(cx)),
        &names[shown.min(names.len() - 1)],
    );
    let covers_group = group_size(area.read(cx), &names, cx).is_none_or(|size| size == names.len());
    let measure = |window: &mut Window| {
        let pointer = window.mouse_position();
        let frame = if whole {
            without_shadow(Bounds::new(Point::default(), window.bounds().size), window)
        } else {
            place.unwrap_or_else(|| Bounds::new(from - DEFAULT_GRAB, Size::default()))
        };
        let mut on_screen = Bounds::new(window.bounds().origin + frame.origin, frame.size);
        if !covers_group {
            on_screen.size.height -= px(DOCK_HEADER_HEIGHT);
        }
        (
            ScreenPoint::of(pointer, window),
            from - frame.origin,
            on_screen,
        )
    };
    let (at, grab, frame) = source.update(cx, |_, window, _| measure(window)).ok()?;
    host.update(cx, |host, cx| {
        host.drag = Some(PanelDrag {
            panels: names.clone(),
            shown,
            source: id,
            floats,
            window: (floats && whole).then_some(source),
            opening: None,
            grab,
            size: frame.size,
            at,
            over: None,
            edge: None,
            asked: None,
            passing_on: false,
            released: false,
            drop: None,
        });
        cx.notify();
    });
    if !floats {
        return Some(());
    }
    if whole {
        show_through(source, true, cx);
        return Some(());
    }
    host.update(cx, |host, _| {
        for name in &names {
            host.float_next_at(name, frame);
        }
    });
    let opening = float_panels(&ws, &names, shown, cx);
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| match opened {
            Ok(window) => window_opened(&ws, window, cx),
            Err(_) => {
                host.update(cx, |host, _| host.drag = None);
            }
        });
    })
    .detach();
    Some(())
}

const DEFAULT_GRAB: Point<Pixels> = Point {
    x: px(40.0),
    y: px(15.0),
};

fn float_panels(
    ws: &Entity<DockWorkspace>,
    names: &[String],
    shown: usize,
    cx: &mut App,
) -> Task<Result<AnyWindowHandle, DockError>> {
    let host = ws.read(cx).floating_host().clone();
    if names.iter().all(|name| host.read(cx).is_floating(name)) {
        return FloatingHost::detach_group(&host, names, shown, cx);
    }
    let main = ws.read(cx).main_window();
    main.update(cx, |_, window, cx| {
        DockWorkspace::tear_out_group(ws, names, shown, window, cx)
    })
    .unwrap_or_else(|err| Task::ready(Err(DockError::WindowUnavailable(err.to_string()))))
}

fn window_opened(ws: &Entity<DockWorkspace>, window: AnyWindowHandle, cx: &mut App) {
    let host = ws.read(cx).floating_host().clone();
    let released = host.update(cx, |host, cx| {
        cx.notify();
        let drag = host.drag.as_mut()?;
        drag.window = Some(window);
        Some(drag.released)
    });
    let Some(released) = released else {
        return;
    };
    show_through(window, true, cx);
    follow(&host, None, cx);
    if released {
        finish(ws, cx);
    }
}

fn pointer_moved(
    host: &Entity<FloatingHost>,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let held = event.pressed_button == Some(MouseButton::Left);
    if held && holds_still(host, event.position, window, cx) {
        cx.stop_propagation();
        return;
    }
    if !held {
        abandon(host, window, cx);
        return;
    }
    let id = window.window_handle().window_id();
    let Some(before) = follow_pointer(host, event.position, window, cx) else {
        return;
    };
    let target = target_at(host, event.position, window, cx);
    let edge = target.and_then(|target| edge_at(host, target, event.position, window, cx));
    show_edge(host, edge, window, cx);
    let target = target.filter(|_| edge.is_none());
    let target_id = target.map(|w| w.window_id());
    if let Some(left) = before.filter(|w| Some(w.window_id()) != target_id) {
        leave(host, left, cx);
    }
    host.update(cx, |host, _| {
        if let Some(drag) = &mut host.drag {
            drag.over = target;
        }
    });
    if target_id == Some(id) {
        return;
    }
    if let Some(target) = target {
        pass_on(host, target, event, cx);
    }
    cx.stop_propagation();
}

fn edge_at(
    host: &Entity<FloatingHost>,
    target: AnyWindowHandle,
    position: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Option<PanelDrop> {
    let (at, size) = host
        .read(cx)
        .drag
        .as_ref()
        .map(|drag| (drag.at, drag.size))?;
    let ws = workspace_for_window(target.window_id(), cx)?;
    if !ws.read(cx).shows_docked_panels(target.window_id()) {
        return None;
    }
    let area = host.read(cx).area_in(target.window_id())?;
    let position = if target == window.window_handle() {
        position
    } else {
        target.update(cx, |_, window, _| at.inside(window)).ok()?
    };
    let (node, spot) = edge_drop(area.read(cx), position, size)?;
    Some(PanelDrop {
        window: target,
        node,
        spot,
    })
}

fn show_edge(
    host: &Entity<FloatingHost>,
    edge: Option<PanelDrop>,
    window: &mut Window,
    cx: &mut App,
) {
    let before = host.update(cx, |host, _| {
        let drag = host.drag.as_mut()?;
        std::mem::replace(&mut drag.edge, edge)
    });
    if before == edge {
        return;
    }
    for shown in [before, edge].into_iter().flatten() {
        if shown.window == window.window_handle() {
            window.refresh();
        } else {
            let _ = shown.window.update(cx, |_, window, _| window.refresh());
        }
    }
}

fn holds_still(
    host: &Entity<FloatingHost>,
    position: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) -> bool {
    let id = window.window_handle().window_id();
    host.update(cx, |host, cx| {
        let here = |press: &DragPress| press.source.window_id() == id;
        let Some(press) = host.drag_press.take_if(|press| here(press)) else {
            return false;
        };
        if (position - press.from).magnitude() < DragPress::DISTANCE {
            host.drag_press = Some(press);
        } else {
            cx.defer(move |cx| begin(press, cx));
        }
        true
    })
}

fn abandon(host: &Entity<FloatingHost>, window: &mut Window, cx: &mut App) {
    let ended = host.update(cx, |host, _| {
        let pressed = host.drag_press.take().is_some();
        let dragged = host.drag.as_ref();
        pressed || dragged.is_some_and(|drag| !drag.passing_on && !drag.released)
    });
    if !ended {
        return;
    }
    cx.stop_active_drag(window);
    let host = host.clone();
    cx.defer(move |cx| {
        let drag = host.update(cx, |host, cx| {
            cx.notify();
            host.drag.take()
        });
        if let Some(dragged) = drag.and_then(|drag| drag.window) {
            show_through(dragged, false, cx);
        }
    });
}

fn select_clicked(press: &DragPress, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Dragged::Panels { names, shown } = &press.dragged else {
        return;
    };
    let Some(ws) = workspace_for_window(id, cx).filter(|_| press.source.window_id() == id) else {
        return;
    };
    let entry = names
        .get(*shown)
        .and_then(|name| ws.read(cx).catalog().get(name));
    let area = ws.read(cx).floating_host().read(cx).area_in(id);
    if let (Some(entry), Some(area)) = (entry, area) {
        let panel = entry.panel_id(cx);
        area.update(cx, |area, cx| area.select_panel(panel, window, cx));
    }
}

fn pointer_released(
    host: &Entity<FloatingHost>,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(press) = host.update(cx, |host, _| host.drag_press.take()) {
        cx.stop_active_drag(window);
        select_clicked(&press, window, cx);
        return;
    }
    let id = window.window_handle().window_id();
    let Some(before) = follow_pointer(host, event.position, window, cx) else {
        abandon(host, window, cx);
        return;
    };
    let target = target_at(host, event.position, window, cx);
    let edge = target.and_then(|target| edge_at(host, target, event.position, window, cx));
    show_edge(host, None, window, cx);
    let target = target.filter(|_| edge.is_none());
    if let Some(left) = before {
        leave(host, left, cx);
    }
    host.update(cx, |host, _| {
        if let Some(drag) = &mut host.drag {
            drag.over = None;
            drag.released = true;
            drag.drop = edge;
        }
    });
    if target.map(|w| w.window_id()) != Some(id) {
        if let Some(target) = target {
            let last = MouseMoveEvent {
                position: event.position,
                pressed_button: Some(event.button),
                modifiers: event.modifiers,
            };
            pass_on(host, target, &last, cx);
            pass_on(host, target, event, cx);
        }
        cx.stop_active_drag(window);
    }
    // MUST KILL: the dock areas report the drop in events that are handled before the task below.
    let Some(ws) = workspace_for_window(id, cx) else {
        return;
    };
    cx.spawn(async move |cx| {
        cx.update(|cx| {
            let host = ws.read(cx).floating_host().clone();
            let opening = host
                .read(cx)
                .drag
                .as_ref()
                .is_some_and(|drag| drag.floats && drag.window.is_none());
            if !opening {
                finish(&ws, cx);
            }
        });
    })
    .detach();
}

fn follow_pointer(
    host: &Entity<FloatingHost>,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Option<AnyWindowHandle>> {
    let id = window.window_handle().window_id();
    let at = ScreenPoint::of(position, window);
    let origin = window.bounds().origin;
    let before = host.update(cx, |host, _| {
        let drag = host.drag.as_mut()?;
        if drag.passing_on || drag.released || drag.source != id {
            return None;
        }
        drag.at = at;
        if drag.asked.is_some_and(|asked| asked.is_done(origin)) {
            drag.asked = None;
        }
        Some(drag.over)
    })?;
    follow(host, Some(window), cx);
    Some(before)
}

fn follow(host: &Entity<FloatingHost>, current: Option<&mut Window>, cx: &mut App) {
    let Some(drag) = &host.read(cx).drag else {
        return;
    };
    let (Some(dragged), at, grab, asked) = (drag.window, drag.at, drag.grab, drag.asked) else {
        return;
    };
    let place = move |window: &mut Window| {
        let frame = Bounds::new(at.logical(window) - grab, Size::default());
        let origin = with_shadow(frame, window).origin;
        let from = window.bounds().origin;
        let moves = (origin - from).magnitude() >= 1.0;
        if moves {
            window.set_position(origin);
        }
        moves.then_some(from)
    };
    match current.filter(|window| window.window_handle().window_id() == dragged.window_id()) {
        Some(_) if asked.is_some() => {}
        Some(window) => {
            if let Some(from) = place(window) {
                let since = Instant::now();
                host.update(cx, |host, _| {
                    if let Some(drag) = &mut host.drag {
                        drag.asked = Some(AskedMove { from, since });
                    }
                });
            }
        }
        None => {
            let _ = dragged.update(cx, |_, window, _| place(window));
        }
    }
}

fn target_at(
    host: &Entity<FloatingHost>,
    position: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    let source = window.window_handle();
    let (floats, dragged, at) = {
        let drag = host.read(cx).drag.as_ref()?;
        (drag.floats, drag.carried(), drag.at)
    };
    if !floats {
        let inside = Bounds::new(Point::default(), window.viewport_size()).contains(&position);
        return inside.then_some(source);
    }
    let ours = host.read(cx).windows_from_front(cx);
    frontmost_at(at, dragged, ours, window, cx)
}

/// The app's window in front at `position` of `window`, and that place in it.
pub fn window_under(
    position: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Option<(AnyWindowHandle, Point<Pixels>)> {
    let at = ScreenPoint::of(position, window);
    let over = frontmost_at(at, None, cx.windows(), window, cx)?;
    if over == window.window_handle() {
        return Some((over, position));
    }
    let inside = |window: &mut Window| at.logical(window) - window.bounds().origin;
    let position = over.update(cx, |_, window, _| inside(window)).ok()?;
    Some((over, position))
}

fn frontmost_at(
    at: ScreenPoint,
    except: Option<AnyWindowHandle>,
    ours: Vec<AnyWindowHandle>,
    window: &Window,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    let source = window.window_handle();
    if let Some(finder) = cx.try_global::<FrontWindow>().map(|finder| finder.0) {
        let mut native = |handle: &AnyWindowHandle| {
            if handle.window_id() == source.window_id() {
                native_id(window)
            } else {
                handle.update(cx, |_, window, _| native_id(window)).ok()?
            }
        };
        let left_out = except.as_ref().and_then(&mut native);
        if let Some(front) = finder(at.x as i32, at.y as i32, left_out) {
            return ours
                .into_iter()
                .find(|own| native(own) == front && front.is_some());
        }
    }
    let front = cx
        .window_stack()
        .filter(|stack| !stack.is_empty())
        .unwrap_or_else(|| ours.clone());
    front
        .into_iter()
        .filter(|w| Some(w.window_id()) != except.map(|w| w.window_id()))
        .find(|w| {
            if w.window_id() == source.window_id() {
                at.is_on(window)
            } else {
                w.update(cx, |_, window, _| at.is_on(window))
                    .unwrap_or_default()
            }
        })
        .filter(|w| ours.iter().any(|own| own.window_id() == w.window_id()))
}

fn native_id(window: &Window) -> Option<isize> {
    let handle = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get() as isize),
        _ => None,
    }
}

trait PassedOn {
    fn at(&self, position: Point<Pixels>) -> PlatformInput;
}

impl PassedOn for MouseMoveEvent {
    fn at(&self, position: Point<Pixels>) -> PlatformInput {
        PlatformInput::MouseMove(Self {
            position,
            ..self.clone()
        })
    }
}

impl PassedOn for MouseUpEvent {
    fn at(&self, position: Point<Pixels>) -> PlatformInput {
        PlatformInput::MouseUp(Self {
            position,
            ..self.clone()
        })
    }
}

fn pass_on(
    host: &Entity<FloatingHost>,
    window: AnyWindowHandle,
    event: &impl PassedOn,
    cx: &mut App,
) {
    let Some(at) = host.read(cx).drag.as_ref().map(|drag| drag.at) else {
        return;
    };
    set_passing_on(host, true, cx);
    let _ = window.update(cx, |_, window, cx| {
        let position = at.inside(window);
        window.dispatch_event(event.at(position), cx);
    });
    set_passing_on(host, false, cx);
}

fn leave(host: &Entity<FloatingHost>, window: AnyWindowHandle, cx: &mut App) {
    let host = host.clone();
    cx.defer(move |cx| {
        set_passing_on(&host, true, cx);
        let _ = window.update(cx, |_, window, cx| {
            let away = MouseMoveEvent {
                position: NOWHERE,
                pressed_button: Some(MouseButton::Left),
                modifiers: window.modifiers(),
            };
            window.dispatch_event(PlatformInput::MouseMove(away), cx);
        });
        set_passing_on(&host, false, cx);
    });
}

fn set_passing_on(host: &Entity<FloatingHost>, passing_on: bool, cx: &mut App) {
    host.update(cx, |host, _| {
        if let Some(drag) = &mut host.drag {
            drag.passing_on = passing_on;
        }
    });
}

fn show_through(window: AnyWindowHandle, on: bool, cx: &mut App) {
    let _ = window.update(cx, |_, window, _| {
        window.set_background_appearance(if on {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        });
        window.refresh();
    });
}

fn finish(ws: &Entity<DockWorkspace>, cx: &mut App) {
    let host = ws.read(cx).floating_host().clone();
    let drag = host.update(cx, |host, cx| {
        cx.notify();
        host.drag.take()
    });
    let Some(drag) = drag else {
        return;
    };
    if let Some(window) = drag.window {
        show_through(window, false, cx);
    }
    match drag.drop {
        Some(target) => dock(ws, &drag, target, cx),
        None if !drag.floats => float_panels(ws, &drag.panels, drag.shown, cx).detach(),
        None => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Beside {
    Tab,
    Split(Placement, Option<Pixels>),
}

fn arrangement(node: &PaneNode, steps: &mut Vec<(PanelId, PanelId, Beside)>) {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => {
            if let [first, others @ ..] = panels {
                steps.extend(others.iter().map(|panel| (*panel, *first, Beside::Tab)));
            }
        }
        PaneRef::Split {
            axis,
            children,
            sizes,
        } => {
            let placement = match axis {
                Axis::Horizontal => Placement::Right,
                Axis::Vertical => Placement::Bottom,
            };
            for (ix, pair) in children.windows(2).enumerate() {
                if let (Some(before), Some(panel)) = (first_panel(&pair[0]), first_panel(&pair[1]))
                {
                    let size = sizes.get(ix + 1).copied().flatten();
                    steps.push((panel, before, Beside::Split(placement, size)));
                }
            }
            for child in children {
                arrangement(child, steps);
            }
        }
    }
}

fn first_panel(node: &PaneNode) -> Option<PanelId> {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => panels.first().copied(),
        PaneRef::Split { children, .. } => children.iter().find_map(first_panel),
    }
}

fn shown_panels(node: &PaneNode) -> Vec<PanelId> {
    let mut shown = Vec::new();
    node.walk(&mut |node| {
        if let PaneRef::Tabs { panels, active_ix } = node.kind() {
            shown.extend(panels.get(active_ix));
        }
    });
    shown
}

fn area_panels(area: &DockArea, cx: &App) -> Vec<String> {
    REGIONS
        .into_iter()
        .filter_map(|region| area.layout(region))
        .flat_map(|tree| tree.panels().collect::<Vec<_>>())
        .filter_map(|id| Some(area.panel(id)?.panel_name(cx).to_owned()))
        .collect()
}

const REGIONS: [DockPlacement; 4] = [
    DockPlacement::Center,
    DockPlacement::Left,
    DockPlacement::Right,
    DockPlacement::Bottom,
];

fn dock(ws: &Entity<DockWorkspace>, drag: &PanelDrag, target: PanelDrop, cx: &mut App) {
    let host = ws.read(cx).floating_host().clone();
    let target_id = target.window.window_id();
    let Some(area) = host.read(cx).area_in(target_id) else {
        return;
    };
    let catalog = ws.read(cx).catalog().clone();
    let entries: Vec<(PanelId, DockPanelEntry)> = drag
        .panels
        .iter()
        .filter_map(|name| catalog.get(name))
        .map(|entry| (entry.panel_id(cx), entry))
        .collect();
    let still_there = match drag.window.map(|window| window.window_id()) {
        Some(window) => window != target_id && host.read(cx).area_in(window).is_some(),
        None => entries
            .iter()
            .all(|(id, _)| area.read(cx).panel(*id).is_some()),
    };
    if !still_there || region_of(area.read(cx), target).is_none() {
        return;
    }
    let mut steps = Vec::new();
    let from = drag
        .window
        .and_then(|window| host.read(cx).area_in(window.window_id()));
    let (first, shown) = if let Some(from) = from {
        let Some(tree) = from.read(cx).layout(DockPlacement::Center) else {
            return;
        };
        arrangement(tree.root(), &mut steps);
        (first_panel(tree.root()), shown_panels(tree.root()))
    } else {
        let ids: Vec<PanelId> = entries.iter().map(|(id, _)| *id).collect();
        if stays_put(area.read(cx), target, &ids) {
            return;
        }
        let first = ids.first().copied();
        steps.extend(
            ids.iter()
                .skip(1)
                .filter_map(|id| Some((*id, first?, Beside::Tab))),
        );
        (first, ids.get(drag.shown).copied().into_iter().collect())
    };
    let Some(first) = first else {
        return;
    };
    let closed: Vec<FloatingEntry> = host.update(cx, |host, cx| {
        drag.panels
            .iter()
            .filter(|_| drag.window.is_some())
            .filter_map(|name| host.close_panel_without_docking(name, cx))
            .collect()
    });
    let _ = target.window.update(cx, |_, window, cx| {
        area.update(cx, |area, cx| {
            let entry_of = |id| entries.iter().find(|(own, _)| *own == id).map(|(_, e)| e);
            if let Some(entry) = entry_of(first) {
                let insert = match target.spot {
                    DropSpot::Tab(ix) => InsertTarget::Tabs {
                        node: target.node,
                        ix,
                        activate: true,
                    },
                    DropSpot::Beside(placement) => InsertTarget::Split {
                        node: target.node,
                        placement,
                        size: None,
                    },
                    DropSpot::Edge(placement, length) => InsertTarget::Split {
                        node: target.node,
                        placement,
                        size: Some(length),
                    },
                };
                if let Some(region) = region_of(area, target) {
                    put(area, entry, region, insert, window, cx);
                }
                if let DropSpot::Edge(placement, length) = target.spot {
                    give_room_at_edge(area, placement, length, window, cx);
                }
            }
            for (panel, next_to, beside) in steps {
                let (Some(entry), Some((region, node))) =
                    (entry_of(panel), group_of(area, next_to))
                else {
                    continue;
                };
                let insert = match beside {
                    Beside::Tab => InsertTarget::Tabs {
                        node,
                        ix: None,
                        activate: true,
                    },
                    Beside::Split(placement, size) => InsertTarget::Split {
                        node,
                        placement,
                        size,
                    },
                };
                put(area, entry, region, insert, window, cx);
            }
            for panel in &shown {
                area.select_panel(*panel, window, cx);
            }
        });
        window.activate_window();
    });
    ws.update(cx, |_, cx| cx.emit(DockWorkspaceEvent::PanelsDropped));
    if target_id == ws.read(cx).main_window_id() {
        ws.update(cx, |ws, _| ws.forget_side_bar_slots(&drag.panels));
    } else {
        host.update(cx, |host, cx| host.adopt(closed, target.window, cx));
    }
    let focused = shown.first().copied().unwrap_or(first);
    if let Some((_, entry)) = entries.iter().find(|(id, _)| *id == focused) {
        let main = ws.read(cx).main_window();
        let _ = main.update(cx, |_, window, _| {
            DockWorkspace::focus_on_next_frame(ws, entry.name(), window);
        });
    }
}

fn give_room_at_edge(
    area: &mut DockArea,
    placement: Placement,
    length: Pixels,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let whole = middle_bounds(area).size.along(placement.axis());
    let Some(root) = area.layout(DockPlacement::Center).map(|tree| tree.root()) else {
        return;
    };
    let PaneRef::Split { sizes, .. } = root.kind() else {
        return;
    };
    let own = match placement {
        Placement::Left | Placement::Top => 0,
        Placement::Right | Placement::Bottom => sizes.len() - 1,
    };
    let mut lengths: Vec<Pixels> = sizes.iter().map(|size| size.unwrap_or(whole)).collect();
    lengths[own] = px(0.0);
    let others: f32 = lengths.iter().map(|length| f32::from(*length)).sum();
    let scale = f32::from(whole - length) / others.max(1.0);
    for other in &mut lengths {
        *other *= scale;
    }
    lengths[own] = length;
    let split = root.id();
    area.set_split_sizes(split, lengths, window, cx);
}

fn region_of(area: &DockArea, target: PanelDrop) -> Option<DockPlacement> {
    REGIONS.into_iter().find(|region| {
        let node = area
            .layout(*region)
            .and_then(|tree| tree.find_node(target.node));
        node.is_some_and(|node| {
            matches!(target.spot, DropSpot::Edge(..)) || matches!(node.kind(), PaneRef::Tabs { .. })
        })
    })
}

fn stays_put(area: &DockArea, target: PanelDrop, dragged: &[PanelId]) -> bool {
    if matches!(target.spot, DropSpot::Edge(..)) {
        return false;
    }
    let group = REGIONS
        .into_iter()
        .filter_map(|region| area.layout(region))
        .find_map(|tree| tree.find_node(target.node));
    let Some(PaneRef::Tabs { panels, .. }) = group.map(PaneNode::kind) else {
        return true;
    };
    let keeps_one = panels.iter().any(|panel| !dragged.contains(panel));
    let holds_all = dragged.iter().all(|panel| panels.contains(panel));
    !keeps_one || (holds_all && target.spot == DropSpot::Tab(None))
}

fn group_size(area: &DockArea, names: &[String], cx: &App) -> Option<usize> {
    let mut found = None;
    for tree in REGIONS.into_iter().filter_map(|region| area.layout(region)) {
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind()
                && panels.iter().any(|id| {
                    area.panel(*id)
                        .is_some_and(|panel| names.iter().any(|name| name == panel.panel_name(cx)))
                })
            {
                found = Some(panels.len());
            }
        });
    }
    found
}

fn group_of(area: &DockArea, panel: PanelId) -> Option<(DockPlacement, NodeId)> {
    REGIONS
        .into_iter()
        .find_map(|region| Some((region, area.layout(region)?.find_panel_node(panel)?)))
}

// MUST KILL: the kit only adds panels to a region's first group, so this moves them on from there.
fn put(
    area: &mut DockArea,
    entry: &DockPanelEntry,
    region: DockPlacement,
    insert: InsertTarget,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let panel = entry.panel_id(cx);
    let shown = area.layout(region).map(|tree| shown_panels(tree.root()));
    if area.panel(panel).is_none() {
        area.add_panel_view(entry.panel_view(), region, None, window, cx);
    }
    area.move_panel(panel, insert, window, cx);
    let own_group = group_of(area, panel);
    for shown in shown.into_iter().flatten() {
        if group_of(area, shown) != own_group {
            area.select_panel(shown, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::panel::{DockLayout, PanelInfo, PanelState};
    use crate::workspace::tests::video_and_editor;

    #[gpui::test]
    fn dragged_panels_float_and_dock_where_they_are_released(cx: &mut TestAppContext) {
        let (ws, vcx) = video_and_editor(
            |area, panels, window, cx| {
                let split = ["video", "Editor", "Grid"].into_iter().fold(
                    DockLayout::h_split(),
                    |split, name| {
                        let view = panels.get(name).unwrap().panel_view();
                        split.child(DockLayout::tabs().panel_view(view, cx), None)
                    },
                );
                area.set_center(split, window, cx);
            },
            cx,
        );
        vcx.simulate_resize(gpui::size(px(1500.0), px(800.0)));
        vcx.run_until_parked();
        let none = gpui::Modifiers::default();
        let grab = |vcx: &mut gpui::VisualTestContext, x: f32| {
            let title = point(px(x), px(15.0));
            vcx.simulate_mouse_down(title, MouseButton::Left, none);
            let started = title + point(px(6.0), px(0.0));
            vcx.simulate_mouse_move(started, MouseButton::Left, none);
            let far = title + point(px(20.0), px(0.0));
            vcx.simulate_mouse_move(far, MouseButton::Left, none);
        };
        let release = |vcx: &mut gpui::VisualTestContext, at: Point<Pixels>| {
            vcx.simulate_mouse_move(at, MouseButton::Left, none);
            vcx.simulate_mouse_up(at, MouseButton::Left, none);
            vcx.run_until_parked();
        };
        let place = |vcx: &mut gpui::VisualTestContext, name: &str| {
            ws.read_with(vcx, |ws, cx| {
                let area = ws.dock_area().read(cx);
                docked_rect(&area.dump(cx), middle_bounds(area), name).expect("docked")
            })
        };
        let groups = |vcx: &mut gpui::VisualTestContext| {
            ws.read_with(vcx, |ws, cx| {
                fn walk(state: &PanelState, out: &mut Vec<String>) {
                    if matches!(state.info, PanelInfo::Tabs { .. }) {
                        let names: Vec<_> = state
                            .children
                            .iter()
                            .map(|c| c.panel_name.clone())
                            .collect();
                        out.push(names.join("+"));
                    } else {
                        state.children.iter().for_each(|child| walk(child, out));
                    }
                }
                let mut out = Vec::new();
                walk(&ws.dock_area().read(cx).dump(cx).center, &mut out);
                out.join(" | ")
            })
        };

        let (main, editors_old_group) = ws.read_with(vcx, |ws, cx| {
            let editor = ws.catalog().get("Editor").unwrap().panel_id(cx);
            let (_, group) = group_of(ws.dock_area().read(cx), editor).expect("docked");
            (ws.main_window(), group)
        });
        grab(vcx, 540.0);
        release(vcx, point(px(4000.0), px(300.0)));
        assert_eq!(groups(vcx), "video | Grid");
        let float = ws.read_with(vcx, |ws, cx| {
            ws.floating_host().read(cx).floating_window("Editor")
        });
        let float = float.expect("a panel released outside the windows floats");

        let mut float_cx = gpui::VisualTestContext::from_window(float, vcx);
        let own_group = ws.read_with(vcx, |ws, cx| {
            let editor = ws.catalog().get("Editor").unwrap().panel_id(cx);
            let area = ws.floating_host().read(cx).area_in(float.window_id());
            group_of(area.unwrap().read(cx), editor)
                .expect("floating")
                .1
        });
        for (window, node) in [(main, editors_old_group), (float, own_group)] {
            grab(&mut float_cx, 40.0);
            float_cx.update(|_, cx| {
                let host = ws.read(cx).floating_host().clone();
                host.update(cx, |host, _| {
                    host.drag.as_mut().expect("dragging").drop = Some(PanelDrop {
                        window,
                        node,
                        spot: DropSpot::Tab(Some(0)),
                    });
                });
            });
            release(&mut float_cx, point(px(4000.0), px(300.0)));
            assert_eq!(groups(vcx), "video | Grid");
            assert!(
                ws.read_with(vcx, |ws, cx| ws
                    .floating_host()
                    .read(cx)
                    .is_floating("Editor")),
                "a drop on a group that is gone or its own leaves the panel floating"
            );
        }

        let origin = vcx.update(|_, cx| {
            float
                .update(cx, |_, window, _| window.bounds().origin)
                .unwrap()
        });
        let left_half = place(vcx, "video").origin + point(px(50.0), px(400.0));
        grab(&mut float_cx, 40.0);
        release(&mut float_cx, left_half - origin);
        assert_eq!(groups(vcx), "Editor | video | Grid");

        let grid = place(vcx, "Grid").origin;
        grab(vcx, f32::from(grid.x) + 40.0);
        let over_video = place(vcx, "video").center();
        vcx.simulate_mouse_move(over_video, MouseButton::Left, none);
        let (drawn_last, held_at) = ws.read_with(vcx, |ws, cx| {
            let drag = ws.floating_host().read(cx).drag.as_ref().unwrap();
            (drag.window.unwrap(), drag.grab)
        });
        assert_eq!(held_at, point(px(40.0), px(15.0) - grid.y));
        vcx.update(|_, cx| {
            drawn_last
                .update(cx, |_, window, _| window.refresh())
                .unwrap();
        });
        vcx.simulate_mouse_up(over_video, MouseButton::Left, none);
        vcx.run_until_parked();
        assert_eq!(groups(vcx), "Editor | video+Grid");
        assert_eq!(
            ws.read_with(vcx, |ws, cx| ws.floating_host().read(cx).floating_count()),
            0
        );

        let shows = |vcx: &mut gpui::VisualTestContext, name: &str| {
            ws.read_with(vcx, |ws, cx| {
                let panel = ws.catalog().get(name).unwrap().panel_id(cx);
                let area = ws.dock_area().read(cx);
                let tree = area.layout(DockPlacement::Center).unwrap();
                shown_panels(tree.root()).contains(&panel)
            })
        };
        assert!(shows(vcx, "Grid") && !shows(vcx, "video"));
        let tab = place(vcx, "video").origin + point(px(20.0), px(15.0));
        let shaken = tab + point(px(5.0), px(0.0));
        vcx.simulate_mouse_down(tab, MouseButton::Left, none);
        vcx.simulate_mouse_move(shaken, MouseButton::Left, none);
        vcx.simulate_mouse_up(shaken, MouseButton::Left, none);
        vcx.run_until_parked();
        assert!(
            shows(vcx, "video"),
            "a click with a shaky hand shows the tab"
        );
        let bottom = point(px(700.0), place(vcx, "Editor").bottom() - px(10.0));
        let whole_width = ws.read_with(vcx, |ws, cx| middle_bounds(ws.dock_area().read(cx)));
        grab(vcx, 40.0);
        release(vcx, bottom);
        assert_eq!(groups(vcx), "video+Grid | Editor");
        let editor = place(vcx, "Editor");
        assert_eq!(editor.size.width, whole_width.size.width);
        let half = whole_width.size.height / 2.0;
        assert!((editor.size.height - half).abs() < px(2.0), "{editor:?}");
    }
}
