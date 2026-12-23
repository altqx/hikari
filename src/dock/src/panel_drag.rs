use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, App, AppContext as _, Axis, Bounds, Context, Entity, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Render, SharedString, Size,
    StatefulInteractiveElement, Styled as _, Task, Window, WindowBackgroundAppearance, WindowId,
    canvas, div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::Placement;
use gpui_component::dock::{AnyDrag, DropTarget, NodeId, PaneNode, PaneRef, PanelId};

use crate::error::DockError;
use crate::floating::{FloatingEntry, FloatingHost, places_windows, with_shadow, without_shadow};
use crate::focus::workspace_for_window;
use crate::group_header::DragTitle;
use crate::header::DOCK_HEADER_HEIGHT;
use crate::panel::{DockArea, DockPanelEntry, DockPlacement, InsertTarget};
use crate::place::docked_rect;
use crate::workspace::{DockWorkspace, middle_bounds};

/// How much of a dragged window shows, so the place it would dock at is seen through it.
pub(crate) const DRAGGED_OPACITY: f32 = 0.7;

const NOWHERE: Point<Pixels> = Point {
    x: px(-100_000.0),
    y: px(-100_000.0),
};

/// What a header drags.
#[derive(Clone)]
pub(crate) enum Dragged {
    /// Panels of one group, and which of them is shown.
    Panels { names: Vec<String>, shown: usize },
    /// The floating window the header is in.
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

pub(crate) struct PanelDrag {
    panels: Vec<String>,
    shown: usize,
    source: WindowId,
    /// Whether the panels follow the pointer in a floating window of their own.
    floats: bool,
    window: Option<AnyWindowHandle>,
    /// The pointer inside the frame of the dragged window.
    grab: Point<Pixels>,
    at: ScreenPoint,
    over: Option<AnyWindowHandle>,
    asked: Option<AskedMove>,
    passing_on: bool,
    released: bool,
    drop: Option<PanelDrop>,
}

impl PanelDrag {
    pub(crate) fn moves(&self, window: WindowId) -> bool {
        self.window.is_some_and(|w| w.window_id() == window)
    }
}

/// Where dragged panels were released.
#[derive(Clone, Copy)]
pub(crate) struct PanelDrop {
    pub(crate) window: AnyWindowHandle,
    pub(crate) node: NodeId,
    pub(crate) spot: DropSpot,
}

impl PanelDrop {
    pub(crate) fn on(target: DropTarget, window: &Window) -> Self {
        Self {
            window: window.window_handle(),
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
}

/// A point of the screen in device pixels, the same for windows of any scale.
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

/// A move of the window that also reports the pointer. Until it is done, pointer positions may
/// still count from the old place.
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

/// Makes `handle` drag `dragged`. Where windows can't place themselves, `title` follows the pointer.
pub(crate) fn drag_handle<E: StatefulInteractiveElement>(
    handle: E,
    dragged: Dragged,
    title: SharedString,
) -> E {
    handle.on_drag(AnyDrag::new(DraggedPanels), move |_, _, window, cx| {
        let source = window.window_handle();
        let dragged = dragged.clone();
        cx.defer(move |cx| begin(source, dragged, cx));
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

/// Follows a drag that started in this window. Goes before the dock area, so it hears the pointer
/// first.
pub(crate) fn drag_tracker(host: Entity<FloatingHost>) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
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

/// Notes where the dock area of `window` says a drag was released.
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

fn begin(source: AnyWindowHandle, dragged: Dragged, cx: &mut App) {
    let id = source.window_id();
    let Some(ws) = workspace_for_window(id, cx) else {
        return;
    };
    let host = ws.read(cx).floating_host().clone();
    let Some(area) = host.read(cx).area_in(id) else {
        return;
    };
    let in_window = area_panels(area.read(cx), cx);
    let (names, shown) = match dragged {
        Dragged::Window => (in_window.clone(), 0),
        Dragged::Panels { names, shown } => (names, shown),
    };
    let whole = in_window.iter().all(|name| names.contains(name));
    let from_main = id == ws.read(cx).main_window_id();
    if names.is_empty() || (whole && from_main) {
        return;
    }
    let floats = places_windows(cx) && names.iter().all(|name| ws.read(cx).floatable(name));
    let place = docked_rect(
        &area.read(cx).dump(cx),
        middle_bounds(area.read(cx)),
        &names[shown.min(names.len() - 1)],
    );
    let covers_group = group_size(area.read(cx), &names, cx).is_none_or(|size| size == names.len());
    let measured = source.update(cx, |_, window, _| {
        let pointer = window.mouse_position();
        let frame = if whole {
            without_shadow(Bounds::new(Point::default(), window.bounds().size), window)
        } else {
            place.unwrap_or_else(|| Bounds::new(pointer - DEFAULT_GRAB, Size::default()))
        };
        let mut on_screen = Bounds::new(window.bounds().origin + frame.origin, frame.size);
        if !covers_group {
            on_screen.size.height -= px(DOCK_HEADER_HEIGHT);
        }
        (
            ScreenPoint::of(pointer, window),
            pointer - frame.origin,
            on_screen,
        )
    });
    let Ok((at, grab, frame)) = measured else {
        return;
    };
    host.update(cx, |host, cx| {
        host.drag = Some(PanelDrag {
            panels: names.clone(),
            shown,
            source: id,
            floats,
            window: (floats && whole).then_some(source),
            grab,
            at,
            over: None,
            asked: None,
            passing_on: false,
            released: false,
            drop: None,
        });
        cx.notify();
    });
    if !floats {
        return;
    }
    if whole {
        show_through(source, true, cx);
        return;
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
}

/// Where the pointer holds a window whose panel has no measured place.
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
    let id = window.window_handle().window_id();
    let Some(before) = follow_pointer(host, event.position, window, cx) else {
        return;
    };
    if event.pressed_button != Some(MouseButton::Left) {
        abandon(host, window, cx);
        return;
    }
    let target = target_at(host, event.position, window, cx);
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

/// Ends a drag whose release went elsewhere. The panels stay where they are.
fn abandon(host: &Entity<FloatingHost>, window: &mut Window, cx: &mut App) {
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

fn pointer_released(
    host: &Entity<FloatingHost>,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let id = window.window_handle().window_id();
    let Some(before) = follow_pointer(host, event.position, window, cx) else {
        return;
    };
    let target = target_at(host, event.position, window, cx);
    if let Some(left) = before {
        leave(host, left, cx);
    }
    host.update(cx, |host, _| {
        if let Some(drag) = &mut host.drag {
            drag.over = None;
            drag.released = true;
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
    // The dock areas report the drop in events, which are handled before this.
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

/// Moves the dragged window with the pointer. Returns the window the pointer was over, or nothing
/// when this event isn't part of a drag from `window`.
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
        let settled = !drag.moves(id) || drag.asked.is_none_or(|asked| asked.is_done(origin));
        if settled {
            drag.asked = None;
            drag.at = at;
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

/// The window whose dock area would take the panels at `position` of `window`.
fn target_at(
    host: &Entity<FloatingHost>,
    position: Point<Pixels>,
    window: &Window,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    let source = window.window_handle();
    let (floats, dragged, at) = {
        let drag = host.read(cx).drag.as_ref()?;
        (drag.floats, drag.window.map(|w| w.window_id()), drag.at)
    };
    if !floats {
        let inside = Bounds::new(Point::default(), window.viewport_size()).contains(&position);
        return inside.then_some(source);
    }
    let ours = host.read(cx).windows_from_front(cx);
    let front = cx
        .window_stack()
        .filter(|stack| !stack.is_empty())
        .unwrap_or_else(|| ours.clone());
    front
        .into_iter()
        .filter(|w| Some(w.window_id()) != dragged)
        .find(|w| {
            if w.window_id() == source.window_id() {
                at.is_on(window)
            } else {
                w.update(cx, |_, window, _| at.is_on(window))
                    .unwrap_or(false)
            }
        })
        .filter(|w| ours.iter().any(|own| own.window_id() == w.window_id()))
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

/// Gives the window under the pointer an event that the window system sent to the drag's source.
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

/// Clears the drop place shown in `window`, which may be the one handling an event now.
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

/// How a panel goes next to one that is already in place.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Beside {
    Tab,
    Split(Placement, Option<Pixels>),
}

/// The panels under `node` after its first, each with the one it goes next to.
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
                };
                put(area, entry, target.node, insert, window, cx);
            }
            for (panel, next_to, beside) in steps {
                let (Some(entry), Some(node)) = (entry_of(panel), group_of(area, next_to)) else {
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
                put(area, entry, node, insert, window, cx);
            }
            for panel in &shown {
                area.select_panel(*panel, window, cx);
            }
        });
        window.activate_window();
    });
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

/// Whether the group the panels were released on would lose its last panel, or already holds them.
fn stays_put(area: &DockArea, target: PanelDrop, dragged: &[PanelId]) -> bool {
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

/// How many panels the group of `names` holds.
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

fn group_of(area: &DockArea, panel: PanelId) -> Option<NodeId> {
    REGIONS
        .into_iter()
        .filter_map(|region| area.layout(region))
        .find_map(|tree| tree.find_panel_node(panel))
}

/// Puts `entry` at `insert`. The kit only adds panels to a region's first group, so a new one goes
/// there first, and that group shows its old tab again.
fn put(
    area: &mut DockArea,
    entry: &DockPanelEntry,
    node: NodeId,
    insert: InsertTarget,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let panel = entry.panel_id(cx);
    let region = REGIONS.into_iter().find(|region| {
        area.layout(*region)
            .is_some_and(|tree| tree.find_node(node).is_some())
    });
    let Some(region) = region else {
        return;
    };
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
