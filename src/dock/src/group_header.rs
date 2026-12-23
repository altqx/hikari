use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId, Empty,
    FocusHandle, Font, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseMoveEvent, ParentElement as _, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window, WindowControlArea, accesskit,
    canvas, div, font, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px,
    size,
};
use gpui_component::dock::{AnyDrag, BasePanelView, PanelHandle, TabGroupContext};
use hikari_theme::{HikariTheme, IconBridge, TypeRole, UiFont};

use crate::ShowFocusedContextMenu;
use crate::chrome::{DockLabels, DockPalette, focus_frame};
use crate::focus::mark_tab_focus;
use crate::header::{
    DOCK_HEADER_HEIGHT, DOCK_MENU_BUTTON_SIZE, DOCK_MENU_INSET, DockToolbarRoom, GroupHeaderLayout,
    HeaderFocusDirection, HeaderFocusTarget, HeaderMode, MenuTrigger, PanelHeaderDescriptor,
    TabMeasurement, ToolbarSpec, compute_group_header_layout, step_header_focus,
};
use crate::panel_drag::{Dragged, drag_handle, dropped_on_tab};
use crate::tooltip::with_dock_tooltip;

pub(crate) fn header_text_size(cx: &App) -> Pixels {
    UiFont::current(cx).role_size(TypeRole::SMALL)
}
pub(crate) const TITLE_X: f32 = 12.0;
const TAB_LABEL_X: f32 = 10.0;
const UNDERLINE: f32 = 2.0;
const MENU_ICON: f32 = 16.0;

pub(crate) type MenuRequester =
    Rc<dyn Fn(String, MenuTrigger, Point<Pixels>, Option<Bounds<Pixels>>, &mut Window, &mut App)>;
pub(crate) type LockedDragHandler = Rc<dyn Fn(&str, &mut App)>;

/// Dragged instead of a panel while the layout is locked; nothing accepts it.
struct LockedDrag;

fn refuse_drag(
    element: Stateful<Div>,
    panel: &str,
    on_locked_drag: Option<LockedDragHandler>,
) -> Stateful<Div> {
    let panel = panel.to_owned();
    element.on_drag(LockedDrag, move |_, _, _, cx| {
        if let Some(refused) = &on_locked_drag {
            refused(&panel, cx);
        }
        cx.new(|_| Empty)
    })
}

/// Floats or docks a panel whose header was double-clicked.
pub(crate) type FloatToggler = Rc<dyn Fn(String, &mut App)>;

#[derive(Default)]
pub(crate) struct HeaderState {
    pub(crate) menu_requester: RefCell<Option<MenuRequester>>,
    pub(crate) float_toggler: RefCell<Option<FloatToggler>>,
    pub(crate) on_locked_drag: RefCell<Option<LockedDragHandler>>,
    pub(crate) descriptors: RefCell<HashMap<String, PanelHeaderDescriptor>>,
    pub(crate) rtl: Cell<bool>,
    /// Whether the header moves its window, as the only header of a floating window does.
    pub(crate) moves_window: Cell<bool>,
    pub(crate) docks_by_drag: Cell<bool>,
    pub(crate) move_press: MovePress,
    bounds: RefCell<HashMap<u64, Bounds<Pixels>>>,
    suffix_widths: RefCell<HashMap<(u64, String), f32>>,
    pub(crate) stops: HeaderStops,
    toolbars: RefCell<HashMap<u64, FocusHandle>>,
    shown: RefCell<HashMap<u64, String>>,
    pub(crate) side_bar_stops: HeaderStops,
    pub(crate) side_bar_strips: RefCell<HashMap<u64, Bounds<Pixels>>>,
    pub(crate) badges: RefCell<HashMap<String, usize>>,
}

impl HeaderState {
    /// The panel shown under the header that has focus.
    pub(crate) fn focused_panel(&self, window: &Window, cx: &App) -> Option<String> {
        let owner = self
            .stops
            .focused_owner(window)
            .or_else(|| self.focused_toolbar(window, cx))?;
        self.shown.borrow().get(&owner).cloned()
    }

    fn focused_toolbar(&self, window: &Window, cx: &App) -> Option<u64> {
        self.toolbars
            .borrow()
            .iter()
            .find(|(_, toolbar)| toolbar.contains_focused(window, cx))
            .map(|(owner, _)| *owner)
    }
}

/// Focus handles of the tabs and `⋯` buttons, kept across frames by the header that owns them.
#[derive(Default)]
pub(crate) struct HeaderStops(RefCell<HashMap<(u64, Option<String>), FocusHandle>>);

impl HeaderStops {
    /// The handle of `panel`'s tab in header `owner`, or of its `⋯` button for `None`.
    /// Like Qt, a control that has focus stays in the Tab order.
    pub(crate) fn handle(
        &self,
        owner: u64,
        panel: Option<&str>,
        tab_stop: bool,
        window: &Window,
        cx: &App,
    ) -> FocusHandle {
        let handle = self
            .0
            .borrow_mut()
            .entry((owner, panel.map(str::to_owned)))
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let focused = handle.is_focused(window);
        handle.tab_stop(tab_stop || focused)
    }

    fn focused_owner(&self, window: &Window) -> Option<u64> {
        self.0
            .borrow()
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|((owner, _), _)| *owner)
    }

    #[cfg(test)]
    pub(crate) fn focused(&self, window: &Window) -> Option<Option<String>> {
        self.0
            .borrow()
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|((_, panel), _)| panel.clone())
    }
}

#[derive(Clone)]
struct HeaderFocus {
    tabs: Rc<[FocusHandle]>,
    menu: FocusHandle,
}

impl HeaderFocus {
    fn current(&self, window: &Window) -> Option<HeaderFocusTarget> {
        if self.menu.is_focused(window) {
            return Some(HeaderFocusTarget::MenuButton);
        }
        self.tabs
            .iter()
            .position(|tab| tab.is_focused(window))
            .map(HeaderFocusTarget::Tab)
    }

    fn focus(&self, target: HeaderFocusTarget, window: &mut Window, cx: &mut App) {
        let handle = match target {
            HeaderFocusTarget::Tab(ix) => self.tabs.get(ix),
            HeaderFocusTarget::MenuButton => Some(&self.menu),
        };
        if let Some(handle) = handle {
            window.focus(handle, cx);
            mark_tab_focus(window, cx);
        }
    }
}

/// Whether a focused button or tab takes this key itself, before any shortcut bound to it.
pub(crate) fn activates_control(event: &KeyDownEvent) -> bool {
    let ks = &event.keystroke;
    !ks.modifiers.modified() && matches!(ks.key.as_str(), "space" | "enter")
}

pub(crate) struct DragTitle {
    pub(crate) title: SharedString,
}

impl Render for DragTitle {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = DockPalette::from_app(cx);
        div()
            .h(px(DOCK_HEADER_HEIGHT))
            .px(px(TAB_LABEL_X))
            .flex()
            .items_center()
            .bg(palette.raised)
            .border_1()
            .border_color(palette.line)
            .rounded(palette.radius)
            .opacity(0.85)
            .text_size(header_text_size(cx))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.text)
            .child(self.title.clone())
    }
}

fn label_width(text: &str, weight: FontWeight, window: &mut Window, cx: &App) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let run = TextRun {
        len: text.len(),
        font: Font {
            weight,
            ..font(UiFont::current(cx).family)
        },
        ..Default::default()
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        header_text_size(cx),
        &[run],
        None,
    );
    f32::from(line.width).ceil()
}

pub(crate) struct HeaderTab {
    pub(crate) name: String,
    pub(crate) title: SharedString,
    pub(crate) tip: Option<SharedString>,
}

fn header_layout(
    state: &HeaderState,
    node: u64,
    measurements: &[TabMeasurement],
    active_ix: usize,
    width: f32,
) -> GroupHeaderLayout {
    let name = measurements
        .get(active_ix)
        .map(|tab| tab.panel_name.clone())
        .unwrap_or_default();
    let mut descriptor = state
        .descriptors
        .borrow()
        .get(&name)
        .cloned()
        .unwrap_or_default();
    let suffix_width = state
        .suffix_widths
        .borrow()
        .get(&(node, name.clone()))
        .copied();
    if descriptor.toolbar.is_none()
        && let Some(measured) = suffix_width
    {
        descriptor.toolbar = Some(ToolbarSpec::new(name, measured));
    }
    let mut layout = compute_group_header_layout(measurements, active_ix, &descriptor, width);
    if state.rtl.get() {
        layout.mirror_tabs(width);
    }
    layout
}

fn menu_button_bounds(header: Bounds<Pixels>, menu_x: f32) -> Bounds<Pixels> {
    let top = (DOCK_HEADER_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0;
    Bounds::new(
        header.origin + point(px(menu_x), px(top)),
        size(px(DOCK_MENU_BUTTON_SIZE), px(DOCK_MENU_BUTTON_SIZE)),
    )
}

/// The parts of a `width` wide header outside every `(start, end)` in `taken`.
fn free_spans(width: f32, mut taken: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    taken.push((width, width));
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spans = Vec::new();
    let mut from = 0.0_f32;
    for (start, end) in taken {
        if start > from {
            spans.push((from, start.min(width)));
        }
        from = from.max(end);
    }
    spans
}

/// How far the pointer goes with the button down before the window follows it.
const MOVE_THRESHOLD: f64 = 4.0;

/// Where the button went down on a strip that moves its window.
pub(crate) type MovePress = Rc<Cell<Option<Point<Pixels>>>>;

/// A strip of header, from `start` to `end`, that moves the window. When the system does the moving,
/// Windows maximises on a double-click unless the header stops that event.
pub(crate) fn window_move_strip(
    id: impl Into<ElementId>,
    (start, end): (f32, f32),
    press: MovePress,
    docks: bool,
) -> AnyElement {
    let strip = div()
        .id(id)
        .absolute()
        .top_0()
        .left(px(start))
        .w(px(end - start))
        .h_full();
    if docks {
        return drag_handle(strip, Dragged::Window, SharedString::default()).into_any_element();
    }
    let pressed = press.clone();
    // A move that starts with the press would leave the window manager holding the second click.
    let follow = canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                let Some(from) = press.get().filter(|_| phase.bubble()) else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    press.set(None);
                } else if (event.position - from).magnitude() >= MOVE_THRESHOLD {
                    press.set(None);
                    window.start_window_move();
                }
            });
        },
    );
    strip
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, move |event, _, _| {
            pressed.set((event.click_count == 1).then_some(event.position));
        })
        .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(follow)
        .into_any_element()
}

pub(crate) fn render_group_header(
    group: &TabGroupContext,
    tabs: Vec<HeaderTab>,
    state: &Rc<HeaderState>,
    labels: &DockLabels,
    open_menu: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = DockPalette::from_app(cx);
    let node = group.node().as_u64();
    let active_ix = group.active_ix().min(tabs.len().saturating_sub(1));
    if let Some(shown) = tabs.get(active_ix) {
        state.shown.borrow_mut().insert(node, shown.name.clone());
    }
    let header_bounds = state
        .bounds
        .borrow()
        .get(&node)
        .copied()
        .unwrap_or_default();
    let origin_x = f32::from(header_bounds.origin.x);
    let width = f32::from(header_bounds.size.width);
    let measurements: Vec<TabMeasurement> = tabs
        .iter()
        .map(|tab| {
            TabMeasurement::new(
                tab.name.clone(),
                tab.title.clone(),
                label_width(&tab.title, FontWeight::SEMIBOLD, window, cx),
            )
        })
        .collect();
    let active_name = tabs
        .get(active_ix)
        .map(|t| t.name.clone())
        .unwrap_or_default();
    let suffix_key = (node, active_name.clone());
    let layout = header_layout(state, node, &measurements, active_ix, width);
    let titled = layout.mode == HeaderMode::Title;
    let focus = HeaderFocus {
        tabs: tabs
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let stop = !titled && ix == active_ix;
                state.stops.handle(node, Some(&tab.name), stop, window, cx)
            })
            .collect(),
        menu: state.stops.handle(node, None, titled, window, cx),
    };
    let rtl = state.rtl.get();
    let menu_x = layout.menu_button_x;
    let suffix = (layout.mode == HeaderMode::Tab)
        .then(|| group.panels().get(active_ix).cloned())
        .flatten()
        .and_then(|panel| {
            let handle = PanelHandle::of(&panel)?;
            cx.set_global(DockToolbarRoom(layout.toolbar_room));
            handle.title_suffix(window, cx)
        });
    if suffix.is_none() {
        state.suffix_widths.borrow_mut().remove(&suffix_key);
    }

    let state_for_width = state.clone();
    let tracker = canvas(
        move |bounds: Bounds<Pixels>, window, _| {
            let mut known = state_for_width.bounds.borrow_mut();
            if known.get(&node).is_none_or(|old| {
                (f32::from(old.origin.x) - f32::from(bounds.origin.x)).abs() > 0.5
                    || (f32::from(old.origin.y) - f32::from(bounds.origin.y)).abs() > 0.5
                    || (f32::from(old.size.width) - f32::from(bounds.size.width)).abs() > 0.5
            }) {
                known.insert(node, bounds);
                window.redraw_before_present();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();

    let menu_icon = IconBridge::try_global(cx)
        .zip(HikariTheme::try_global(cx))
        .and_then(|(bridge, theme)| {
            bridge.icon_element(
                "panel-menu",
                px(MENU_ICON),
                theme.resolved.roles.text(),
                theme.resolved.roles.accent(),
                false,
                window,
            )
        });
    let requester = state.menu_requester.borrow().clone();
    let menu_top = (DOCK_HEADER_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0;
    let button_bounds = menu_button_bounds(header_bounds, menu_x);
    let menu_button = {
        let requester = requester.clone();
        let name = active_name.clone();
        let expanded = open_menu.as_deref() == Some(active_name.as_str());
        let title = tabs.get(active_ix).map(|tab| tab.title.clone());
        div()
            .id(("hikari-dock-menu", node))
            .role(accesskit::Role::Button)
            .aria_label(labels.more_options.clone())
            .when_some(title, |button, title| button.aria_description(title))
            .aria_expanded(expanded)
            .track_focus(&focus.menu)
            .absolute()
            .top(px(menu_top))
            .left(px(menu_x))
            .size(px(DOCK_MENU_BUTTON_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(palette.radius)
            .hover(|s| s.bg(palette.hover))
            .children(menu_icon)
            .when(focus.menu.is_focused(window), |button| {
                button.child(focus_frame(&palette))
            })
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                if let Some(request) = requester.as_ref() {
                    let anchor = event.position();
                    let trigger = match event {
                        ClickEvent::Keyboard(_) => MenuTrigger::MenuButtonKey,
                        _ => MenuTrigger::MenuButtonClick,
                    };
                    request(
                        name.clone(),
                        trigger,
                        anchor,
                        Some(button_bounds),
                        window,
                        cx,
                    );
                }
            })
    };

    let alone_in_window = state.moves_window.get() && tabs.len() == 1;
    let draggable = group.is_draggable() && !alone_in_window;
    let locked = group.is_locked() && !group.is_zoomed();
    let on_locked_drag = state.on_locked_drag.borrow().clone();
    let droppable = group.is_droppable();
    let mut header = div()
        .id(("hikari-dock-group-header", node))
        .relative()
        .flex_shrink_0()
        .w_full()
        .h(px(DOCK_HEADER_HEIGHT))
        .overflow_hidden()
        .bg(palette.panel)
        .child(tracker);

    {
        let focus = focus.clone();
        let group = group.clone();
        let mode = layout.mode;
        let tab_count = tabs.len();
        header = header.on_key_down(move |event: &KeyDownEvent, window, cx| {
            let Some(current) = focus.current(window) else {
                return;
            };
            if activates_control(event) {
                cx.stop_propagation();
                return;
            }
            if event.keystroke.modifiers.modified() {
                return;
            }
            let direction = match event.keystroke.key.as_str() {
                "left" => HeaderFocusDirection::Left,
                "right" => HeaderFocusDirection::Right,
                _ => return,
            };
            cx.stop_propagation();
            let next = step_header_focus(mode, tab_count, active_ix, current, direction, rtl);
            if next.focus == current {
                return;
            }
            if next.active_tab != active_ix {
                group.select_tab(next.active_tab, window, cx);
            }
            focus.focus(next.focus, window, cx);
        });
    }

    {
        let focus = focus.clone();
        let requester = requester.clone();
        let names: Vec<String> = tabs.iter().map(|tab| tab.name.clone()).collect();
        header = header.on_action(move |_: &ShowFocusedContextMenu, window, cx| {
            let ix = match focus.current(window) {
                Some(HeaderFocusTarget::Tab(ix)) => ix,
                Some(HeaderFocusTarget::MenuButton) => active_ix,
                None => return cx.propagate(),
            };
            if let (Some(request), Some(name)) = (requester.as_ref(), names.get(ix)) {
                request(
                    name.clone(),
                    MenuTrigger::ContextMenuKey,
                    button_bounds.origin,
                    Some(button_bounds),
                    window,
                    cx,
                );
            }
        });
    }

    {
        let requester = requester.clone();
        let names: Vec<(String, f32, f32)> = layout
            .tabs
            .iter()
            .map(|t| (t.panel_name.clone(), t.x, t.width))
            .collect();
        let mode = layout.mode;
        let fallback = active_name.clone();
        let group_for_select = group.clone();
        let state = state.clone();
        header = header.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let Some(request) = requester.as_ref() else {
                return;
            };
            let local_x = f32::from(event.position.x) - origin_x;
            let clicked = names
                .iter()
                .position(|(_, x, w)| local_x >= *x && local_x < x + w)
                .filter(|_| mode == HeaderMode::Tab);
            let (target, button) = match clicked {
                Some(ix) => {
                    group_for_select.select_tab(ix, window, cx);
                    let layout = header_layout(&state, node, &measurements, ix, width);
                    let button = menu_button_bounds(header_bounds, layout.menu_button_x);
                    (names[ix].0.clone(), button)
                }
                None => (fallback.clone(), button_bounds),
            };
            request(
                target,
                MenuTrigger::HeaderRightClick,
                event.position,
                Some(button),
                window,
                cx,
            );
        });
    }

    let toolbar_width = state
        .suffix_widths
        .borrow()
        .get(&(node, active_name.clone()))
        .map_or(0.0, |width| width + DOCK_MENU_INSET);
    let moves_window = state.moves_window.get();
    if moves_window {
        let mut taken = vec![(menu_x, menu_x + DOCK_MENU_BUTTON_SIZE)];
        taken.push(if rtl {
            (0.0, toolbar_width)
        } else {
            (width - toolbar_width, width)
        });
        if tabs.len() > 1 {
            taken.extend(layout.tabs.iter().map(|tab| (tab.x, tab.x + tab.width)));
        }
        let strips = free_spans(width, taken).into_iter().enumerate();
        header = header
            .on_mouse_down(MouseButton::Left, |event, _, cx| {
                if event.click_count == 2 {
                    cx.stop_propagation();
                }
            })
            .children(strips.map(|(ix, span)| {
                let id = ("hikari-dock-move", node * 64 + ix as u64);
                let docks = state.docks_by_drag.get();
                window_move_strip(id, span, state.move_press.clone(), docks)
            }));
    } else if draggable && layout.mode == HeaderMode::Tab {
        let mut taken: Vec<_> = layout
            .tabs
            .iter()
            .map(|tab| (tab.x, tab.x + tab.width))
            .collect();
        taken.push((menu_x, menu_x + DOCK_MENU_BUTTON_SIZE));
        taken.push(if rtl {
            (0.0, toolbar_width)
        } else {
            (width - toolbar_width, width)
        });
        let title = tabs.get(active_ix).map(|tab| tab.title.clone());
        header = header.children(free_spans(width, taken).into_iter().enumerate().map(
            |(ix, (start, end))| {
                let strip = div()
                    .id(("hikari-dock-group", node * 64 + ix as u64))
                    .absolute()
                    .top_0()
                    .left(px(start))
                    .w(px(end - start))
                    .h_full();
                let group = Dragged::Panels {
                    names: tabs.iter().map(|tab| tab.name.clone()).collect(),
                    shown: active_ix,
                };
                drag_handle(strip, group, title.clone().unwrap_or_default())
            },
        ));
    }

    let float_toggler = state.float_toggler.borrow().clone();
    if let ([tab], Some(toggle)) = (tabs.as_slice(), float_toggler.clone()) {
        let name = tab.name.clone();
        header = header.on_mouse_down(MouseButton::Left, move |event, _, cx| {
            let x = f32::from(event.position.x) - origin_x;
            let on_toolbar = if rtl {
                x < toolbar_width
            } else {
                x >= width - toolbar_width
            };
            if event.click_count == 2 && !on_toolbar {
                toggle(name.clone(), cx);
            }
        });
    }

    if droppable {
        let group_for_item = group.clone();
        header = header
            .drag_over::<AnyDrag>(move |s, _, _, _| s.bg(palette.drop_fill))
            .on_drop(move |item: &AnyDrag, window, cx| {
                group_for_item.drop_item(item.clone(), None, window, cx);
            });
    }

    let tip_of = |name: &str| {
        tabs.iter()
            .find(|tab| tab.name == name)
            .and_then(|tab| tab.tip.clone())
    };
    let tab_count = layout.tabs.len();
    match layout.mode {
        HeaderMode::Title => {
            let title = tabs
                .get(active_ix)
                .map(|t| t.title.clone())
                .unwrap_or_default();
            header = header
                .role(accesskit::Role::TitleBar)
                .aria_label(title.clone());
            let title_w = (layout.menu_button_x - TITLE_X - DOCK_MENU_INSET).max(0.0);
            let mut title_el = div()
                .id(("hikari-dock-title", node))
                .absolute()
                .left(px(TITLE_X))
                .top_0()
                .h_full()
                .w(px(title_w))
                .flex()
                .items_center()
                .when(rtl, |d| d.justify_end())
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(header_text_size(cx))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text)
                .child(title.clone());
            if draggable {
                title_el = drag_handle(title_el, Dragged::one(&active_name), title);
            } else if locked {
                title_el = refuse_drag(title_el, &active_name, on_locked_drag);
            }
            if let Some(tip) = tip_of(&active_name) {
                title_el = with_dock_tooltip(title_el, tip, cx);
            }
            header = header.child(title_el);
        }
        HeaderMode::Tab => {
            header = header
                .role(accesskit::Role::TabList)
                .aria_label(labels.panels.clone())
                .aria_size_of_set(tab_count);
            for (ix, tab) in layout.tabs.iter().enumerate() {
                let selected = tab.selected;
                let title = tab.title.clone();
                let label_w = if tab.cut_off {
                    None
                } else {
                    Some(
                        (tab.width - TAB_LABEL_X - TabMeasurement::trailing_space(selected))
                            .max(0.0),
                    )
                };
                let mut tab_el = div()
                    .id(("hikari-dock-tab", node * 64 + ix as u64))
                    .role(accesskit::Role::Tab)
                    .aria_label(title.clone())
                    .aria_selected(selected)
                    .aria_position_in_set(ix)
                    .track_focus(&focus.tabs[ix])
                    .absolute()
                    .left(px(tab.x))
                    .top_0()
                    .w(px(tab.width))
                    .h_full()
                    .overflow_hidden()
                    .hover(|s| s.bg(palette.hover))
                    .child(
                        div()
                            .absolute()
                            .left(px(TAB_LABEL_X))
                            .top_0()
                            .h_full()
                            .when_some(label_w, |d, w| d.w(px(w)).text_ellipsis())
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .text_size(header_text_size(cx))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if selected {
                                palette.text
                            } else {
                                palette.muted
                            })
                            .child(title.clone()),
                    );
                if let Some(tip) = tip_of(&tab.panel_name) {
                    tab_el = with_dock_tooltip(tab_el, tip, cx);
                }
                if tab.cut_off && tab.fade_width > 0.0 {
                    let mut faded = palette.panel;
                    faded.a = 0.7;
                    let mut clear = palette.panel;
                    clear.a = 0.0;
                    tab_el = tab_el.child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .h_full()
                            .w(px(tab.fade_width))
                            .bg(linear_gradient(
                                90.0,
                                linear_color_stop(clear, 0.0),
                                linear_color_stop(faded, 1.0),
                            )),
                    );
                }
                if selected {
                    tab_el = tab_el.child(
                        div()
                            .absolute()
                            .left_0()
                            .bottom_0()
                            .w_full()
                            .h(px(UNDERLINE))
                            .bg(palette.accent),
                    );
                }
                if focus.tabs[ix].is_focused(window) {
                    let right = if selected {
                        DOCK_MENU_INSET + DOCK_MENU_BUTTON_SIZE + 2.0
                    } else {
                        1.0
                    };
                    tab_el = tab_el.child(
                        div()
                            .absolute()
                            .top(px(1.0))
                            .left(px(1.0))
                            .bottom(px(1.0))
                            .right(px(right))
                            .border_1()
                            .border_color(palette.focus),
                    );
                }
                let panel_focus = group.active_panel().map(|panel| panel.focus_handle(cx));
                let toggle = (tab_count > 1).then(|| float_toggler.clone()).flatten();
                let name = tab.panel_name.clone();
                tab_el = tab_el.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    window.prevent_default();
                    if let Some(toggle) = &toggle
                        && event.click_count == 2
                    {
                        toggle(name.clone(), cx);
                        return;
                    }
                    if let Some(panel) = &panel_focus {
                        window.focus(panel, cx);
                    }
                });
                let group_for_click = group.clone();
                tab_el = tab_el.on_click(move |_, window, cx| {
                    group_for_click.select_tab(ix, window, cx);
                });
                if draggable {
                    tab_el = drag_handle(tab_el, Dragged::one(&tab.panel_name), title);
                } else if locked {
                    tab_el = refuse_drag(tab_el, &tab.panel_name, on_locked_drag.clone());
                }
                if droppable {
                    let node = group.node();
                    tab_el = tab_el
                        .drag_over::<AnyDrag>(move |s, _, _, _| {
                            let s = if rtl {
                                s.border_r(px(2.0))
                            } else {
                                s.border_l(px(2.0))
                            };
                            s.border_color(palette.accent)
                        })
                        .on_drop(move |item: &AnyDrag, window, cx| {
                            cx.stop_propagation();
                            dropped_on_tab(item, node, ix, window, cx);
                        });
                }
                header = header.child(tab_el);
            }
        }
    }

    let toolbar_slot = suffix.map(|suffix| {
        let state = state.clone();
        let toolbar_focus = state
            .toolbars
            .borrow_mut()
            .entry(node)
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let measured = f32::from(bounds.size.width).ceil();
                let mut widths = state.suffix_widths.borrow_mut();
                if widths
                    .get(&suffix_key)
                    .is_none_or(|old| (old - measured).abs() > 0.5)
                {
                    widths.insert(suffix_key.clone(), measured);
                    window.redraw_before_present();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id(("hikari-dock-toolbar", node))
            .absolute()
            .top_0()
            .map(|d| {
                if rtl {
                    d.left(px(DOCK_MENU_INSET))
                } else {
                    d.right(px(DOCK_MENU_INSET))
                }
            })
            .h_full()
            .max_w(px(layout.toolbar_room))
            .flex()
            .items_center()
            .overflow_hidden()
            .track_focus(&toolbar_focus)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(measure)
            .child(suffix)
    });

    let has_panel = !tabs.is_empty();
    header
        .children(toolbar_slot)
        .when(has_panel, |h| h.child(menu_button))
        .into_any_element()
}

pub(crate) fn header_tabs(
    panels: &[Arc<dyn BasePanelView>],
    title: impl Fn(&Arc<dyn BasePanelView>, &App) -> SharedString,
    tip: impl Fn(&Arc<dyn BasePanelView>, &App) -> Option<SharedString>,
    cx: &App,
) -> Vec<HeaderTab> {
    panels
        .iter()
        .map(|panel| HeaderTab {
            name: panel.panel_name(cx).to_owned(),
            title: title(panel, cx),
            tip: tip(panel, cx),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_moves_its_window_everywhere_but_on_its_controls() {
        let (menu, toolbar) = ((270.0, 292.0), (300.0, 300.0));
        assert_eq!(
            free_spans(300.0, vec![menu, toolbar]),
            [(0.0, 270.0), (292.0, 300.0)]
        );
        let (tabs, menu, toolbar) = ([(0.0, 90.0), (90.0, 160.0)], (60.0, 82.0), (220.0, 300.0));
        assert_eq!(
            free_spans(300.0, vec![toolbar, menu, tabs[0], tabs[1]]),
            [(160.0, 220.0)]
        );
        assert_eq!(free_spans(100.0, vec![(0.0, 140.0)]), []);
    }
}
