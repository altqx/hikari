use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, Decorations, DisplayId, Edges,
    ElementId, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, Pixels, PlatformDisplay, Point, Render, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TitlebarOptions, WeakEntity,
    Window, WindowBounds, WindowDecorations, WindowId, WindowKind, WindowOptions, accesskit, div,
    point, prelude::FluentBuilder as _, px, size, transparent_black,
};
use gpui_component::dock::{DockEvent, DockLayout, InsertTarget, PaneNode, PaneRef, PanelId};
use gpui_component::{Root, v_flex, window_paddings};
use hikari_theme::{HikariTheme, IconBridge, UiFontStyled as _};

use crate::chrome::{
    DockA11yShared, DockLabels, DockPalette, create_dock_area_accessible, focus_frame,
};
use crate::drag::{FloatingWindowMenuAction, ScaleSizeGuard};
use crate::envelope::{FloatingPanelState, FloatingWindowState, SavedWindowBounds};
use crate::error::DockError;
use crate::focus::panel_initial_focus;
use crate::geometry::{
    ResizeEdges, ScreenRect, reachable_on_screens, resized_from, whole_on_screens,
};
use crate::group_header::{
    FloatToggler, HeaderState, MenuRequester, TITLE_X, activates_control, header_text_size,
    window_move_strip,
};
use crate::header::{
    DOCK_HEADER_HEIGHT, DOCK_MENU_BUTTON_SIZE, DOCK_MENU_INSET, MenuTrigger, PanelHeaderDescriptor,
};
use crate::panel::{
    DockArea, DockAreaState, DockPanelEntry, DockPlacement, PanelCatalog, PanelInfo, PanelState,
    find_panel_placement, register_window_catalog, unregister_window_catalog,
};
use crate::panel_drag::{
    DRAGGED_OPACITY, DragPress, PanelDrag, PanelDrop, drag_tracker, dropped_on_area, edge_highlight,
};
use crate::pointer::report_moved_focus;
use crate::separator::border_layer;
use crate::workspace::whole_on;

/// Callback invoked when an unhandled key event reaches a floating panel window's root.
///
/// Receives `(panel_name, event, main_window, floating_window, cx)` and returns `true` if handled.
pub type FloatingKeyHandler =
    Arc<dyn Fn(&str, &KeyDownEvent, AnyWindowHandle, &mut Window, &mut App) -> bool + Send + Sync>;

/// Drop-shadow margin (logical pixels) drawn around composited frameless floating windows.
pub const FLOATING_SHADOW_PX: i32 = 8;

/// The line around a floating window, inside its bounds.
const FRAME_LINE: Pixels = px(1.0);

/// `outer`, a window's bounds, without the shadow the window draws inside them.
pub(crate) fn without_shadow(outer: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    let shadow = window_paddings(window);
    Bounds::from_corners(
        outer.origin + point(shadow.left, shadow.top),
        outer.bottom_right() - point(shadow.right, shadow.bottom),
    )
}

/// The window bounds that show a frame at `frame`, with the shadow around it.
pub(crate) fn with_shadow(frame: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    let shadow = window_paddings(window);
    Bounds::from_corners(
        frame.origin - point(shadow.left, shadow.top),
        frame.bottom_right() + point(shadow.right, shadow.bottom),
    )
}

/// The size of `window`'s frame, without its shadow.
pub fn frame_size(window: &Window) -> Size<Pixels> {
    without_shadow(window.bounds(), window).size
}

/// Resizes `window` so its frame, without the shadow, is `frame`.
pub fn resize_frame(window: &mut Window, frame: Size<Pixels>) {
    let outer = with_shadow(Bounds::new(Point::default(), frame), window);
    window.resize(outer.size);
}

/// Resizes `window` and moves it so that it reaches no further off its screen than before.
pub fn resize_on_screen(window: &mut Window, content: Size<Pixels>, cx: &App) {
    let before = window.bounds();
    let margins = window.frame_margins();
    let screen = window.display(cx).map(|display| display.visible_bounds());
    window.resize(content);
    let Some(screen) = screen else {
        return;
    };
    let origin = grown_origin(before, content, margins, screen);
    if origin != before.origin {
        window.set_position(origin);
    }
}

fn grown_origin(
    before: Bounds<Pixels>,
    content: Size<Pixels>,
    margins: Edges<Pixels>,
    screen: Bounds<Pixels>,
) -> Point<Pixels> {
    let framed = |content: Size<Pixels>| {
        let frame = Bounds::new(before.origin, content);
        Bounds::from_corners(
            frame.origin - point(margins.left, margins.top),
            frame.bottom_right() + point(margins.right, margins.bottom),
        )
    };
    let room = screen.union(&framed(before.size));
    let grown = framed(content);
    before.origin + (whole_on(grown, room).origin - grown.origin)
}

fn saved_frame(window: &Window, cx: &App) -> SavedWindowBounds {
    SavedWindowBounds::from_gpui(match window.window_bounds() {
        WindowBounds::Windowed(outer) => {
            let mut frame = without_shadow(outer, window);
            if !places_windows(cx) {
                frame.origin = outer.origin;
            }
            WindowBounds::Windowed(frame)
        }
        filled => filled,
    })
}

/// Whether windows can choose their place. The compositor places them on Wayland.
pub(crate) fn places_windows(cx: &App) -> bool {
    cx.compositor_name() != "Wayland"
}

/// On X11 windows have shadows when, and only when, a compositor runs.
fn composites(window: &Window) -> bool {
    cfg!(target_os = "windows") || window_paddings(window) != Edges::default()
}

/// Grows a window opened at `frame` by the shadow it draws, which only the open window knows.
fn make_room_for_shadow(
    window: &mut Window,
    frame: WindowBounds,
    min_frame: Size<Pixels>,
    cx: &App,
) {
    let WindowBounds::Windowed(frame) = frame else {
        return;
    };
    let outer = with_shadow(frame, window);
    if outer == frame {
        return;
    }
    window.resize(outer.size);
    // xdg_toplevel.set_min_size counts the frame without the shadow.
    if !places_windows(cx) {
        return;
    }
    let least = with_shadow(Bounds::new(frame.origin, min_frame), window);
    window.set_min_size(Some(least.size));
    window.set_position(outer.origin);
}

fn frame_reached(window: AnyWindowHandle, wanted: WindowBounds, cx: &mut App) -> bool {
    let WindowBounds::Windowed(wanted) = wanted else {
        return true;
    };
    window
        .update(cx, |_, window, _| {
            let shown = frame_size(window);
            (shown.width - wanted.size.width).abs() < px(1.0)
                && (shown.height - wanted.size.height).abs() < px(1.0)
        })
        .unwrap_or(true)
}

fn wait_for_frame(
    host: WeakEntity<FloatingHost>,
    window: AnyWindowHandle,
    wanted: WindowBounds,
    cx: &mut App,
) {
    const STEP: Duration = Duration::from_millis(50);
    const MOST_STEPS: usize = 20;
    cx.spawn(async move |cx| {
        for _ in 0..MOST_STEPS {
            cx.background_executor().timer(STEP).await;
            if cx.update(|cx| frame_reached(window, wanted, cx)) {
                break;
            }
        }
        cx.update(|cx| {
            let _ = host.update(cx, |host, _| {
                if let Some(record) = host.windows.get_mut(&window.window_id()) {
                    record.growing = false;
                }
            });
            let _ = window.update(cx, |_, window, _| window.refresh());
        });
    })
    .detach();
}

/// The sides without a line of the kit's own, which it draws where it draws a shadow.
fn unlined_sides(window: &Window) -> Edges<bool> {
    match window.window_decorations() {
        Decorations::Server => Edges::all(true),
        Decorations::Client { tiling } => Edges {
            top: tiling.top,
            right: tiling.right,
            bottom: tiling.bottom,
            left: tiling.left,
        },
    }
}

/// Gap (logical pixels) between a floating header's title text and its menu button.
pub const FLOATING_TITLE_GAP_PX: i32 = 4;

/// Server-side window frame supplied by the platform window manager or Wayland compositor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SystemFrame {
    #[default]
    None,
    Border,
    TitleBar,
}

/// Determines which server-side frame a Wayland compositor provides from its advertised globals.
pub fn server_side_frame(globals: &[&str]) -> SystemFrame {
    let border_only = globals.iter().any(|g| {
        matches!(
            *g,
            "hyprland_surface_manager_v1" | "hyprland_focus_grab_manager_v1"
        )
    });
    if border_only {
        SystemFrame::Border
    } else {
        SystemFrame::TitleBar
    }
}

/// Computed chrome and frame geometry for one floating panel window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatingChromeState {
    pub compositing: bool,
    pub system_frame: SystemFrame,
    pub multi_group: bool,
    pub tool_window: bool,
    pub frameless: bool,
    pub transparent_surface: bool,
    pub shadow_px: i32,
    pub content_inset_px: i32,
    pub title_mode: bool,
    pub system_title: bool,
    pub outer_title_visible: bool,
    pub inner_group_titles_visible: bool,
    pub menu_button_visible: bool,
    pub has_system_move_area: bool,
}

impl FloatingChromeState {
    /// Computes floating window chrome parameters from compositing state, server-side frame, and
    /// whether the floating window hosts multiple panel groups.
    pub const fn compute(compositing: bool, system_frame: SystemFrame, multi_group: bool) -> Self {
        let frameless = matches!(system_frame, SystemFrame::None);
        let shadow_px = if compositing && frameless {
            FLOATING_SHADOW_PX
        } else {
            0
        };
        let system_title = matches!(system_frame, SystemFrame::TitleBar);
        Self {
            compositing,
            system_frame,
            multi_group,
            tool_window: true,
            frameless,
            transparent_surface: compositing && frameless,
            shadow_px,
            content_inset_px: shadow_px + 1,
            title_mode: true,
            system_title,
            outer_title_visible: !system_title,
            inner_group_titles_visible: multi_group,
            menu_button_visible: true,
            has_system_move_area: false,
        }
    }

    /// Returns whether any server-side frame (`Border` or `TitleBar`) is active.
    pub const fn has_system_frame(self) -> bool {
        !matches!(self.system_frame, SystemFrame::None)
    }

    /// Right edge of the floating header's title text relative to `menu_button_x`.
    pub const fn title_right_edge(self, menu_button_x: i32) -> i32 {
        menu_button_x - FLOATING_TITLE_GAP_PX
    }
}

/// Builds a view drawn over each floating window's content, such as the window's context-menu host.
#[derive(Clone)]
pub struct FloatingOverlay(pub Rc<FloatingOverlayFn>);

pub type FloatingOverlayFn = dyn Fn(&mut Window, &mut App) -> AnyView;

impl std::fmt::Debug for FloatingOverlay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FloatingOverlay")
    }
}

/// Configuration for floating panel windows spawned by [`FloatingHost`].
#[derive(Clone, Debug, Default)]
pub struct FloatingWindowConfig {
    pub labels: DockLabels,
    pub rtl: bool,
    pub overlay: Option<FloatingOverlay>,
}

/// Live runtime record for one torn-out floating panel entry.
pub struct FloatingEntry {
    pub panel_name: String,
    pub entry: DockPanelEntry,
    pub last_placement: DockPlacement,
    pub window: AnyWindowHandle,
    pub last_bounds: SavedWindowBounds,
}

/// Live runtime record for one floating OS window and its embedded [`DockArea`].
pub struct FloatingWindowRecord {
    pub window: AnyWindowHandle,
    pub area: Entity<DockArea>,
    pub last_bounds: SavedWindowBounds,
    panels: Vec<String>,
    group_count: usize,
    header: Rc<HeaderState>,
    growing: bool,
}

enum FloatingAreaInit {
    Layout(DockLayout),
    State(Box<DockAreaState>),
}

fn panel_names_in_node(area: &DockArea, node: &PaneNode, cx: &App, out: &mut Vec<String>) {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => {
            for panel_id in panels {
                if let Some(view) = area.panel(*panel_id) {
                    let name = view.panel_name(cx);
                    if !name.is_empty() && !out.iter().any(|existing| existing == name) {
                        out.push(name.to_owned());
                    }
                }
            }
        }
        PaneRef::Split { children, .. } => {
            for child in children {
                panel_names_in_node(area, child, cx, out);
            }
        }
    }
}

fn area_panel_names(area: &DockArea, cx: &App) -> Vec<String> {
    let mut names = Vec::new();
    for placement in [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ] {
        if let Some(tree) = area.layout(placement) {
            panel_names_in_node(area, tree.root(), cx, &mut names);
        }
    }
    names
}

fn count_tab_groups(node: &PaneNode) -> usize {
    match node.kind() {
        PaneRef::Tabs { panels, .. } => usize::from(!panels.is_empty()),
        PaneRef::Split { children, .. } => children.iter().map(count_tab_groups).sum(),
    }
}

fn area_tab_group_count(area: &DockArea) -> usize {
    [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ]
    .into_iter()
    .filter_map(|placement| area.layout(placement))
    .map(|tree| count_tab_groups(tree.root()))
    .sum()
}

fn active_tab_panel(node: &PaneNode) -> Option<PanelId> {
    match node.kind() {
        PaneRef::Tabs { panels, active_ix } => panels.get(active_ix).copied(),
        PaneRef::Split { children, .. } => children.iter().find_map(active_tab_panel),
    }
}

fn single_group_title(area: &DockArea, catalog: &PanelCatalog, cx: &App) -> Option<SharedString> {
    if area_tab_group_count(area) != 1 {
        return None;
    }
    let active = [
        DockPlacement::Center,
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ]
    .into_iter()
    .filter_map(|placement| area.layout(placement))
    .find_map(|tree| active_tab_panel(tree.root()))?;
    let name = area.panel(active)?.panel_name(cx);
    catalog.get(name).map(|entry| entry.title())
}

pub(crate) fn collect_state_panel_names(state: &PanelState, out: &mut Vec<String>) {
    match state.info {
        PanelInfo::Panel(_) => {
            if !state.panel_name.is_empty() && !out.contains(&state.panel_name) {
                out.push(state.panel_name.clone());
            }
        }
        PanelInfo::Stack { .. } | PanelInfo::Tabs { .. } => {
            for child in &state.children {
                collect_state_panel_names(child, out);
            }
        }
    }
}

fn tabs_of(panels: &[(DockPanelEntry, DockPlacement)], shown: usize, cx: &App) -> DockLayout {
    panels
        .iter()
        .fold(DockLayout::tabs(), |tabs, (entry, _)| {
            tabs.panel_view(entry.panel_view(), cx)
        })
        .active_index(shown)
}

type OpenedArea = Rc<RefCell<Option<(Entity<DockArea>, Rc<HeaderState>)>>>;

struct FloatingWindowView {
    window_id: WindowId,
    shell_id: ElementId,
    header_id: ElementId,
    menu_id: ElementId,
    menu_focus: FocusHandle,
    area: Entity<DockArea>,
    a11y: Rc<DockA11yShared>,
    host: Entity<FloatingHost>,
    overlay: Option<AnyView>,
    os_title: SharedString,
    _subscriptions: [Subscription; 3],
}

impl FloatingWindowView {
    fn focus_panel_if_none(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || window.focused(cx).is_some() {
            return;
        }
        let host = self.host.read(cx);
        let panel = host
            .active_panel_in_window(self.window_id, window, cx)
            .and_then(|name| host.entries.get(&name))
            .map(|floating| floating.entry.focus_handle(cx));
        if let Some(panel) = panel {
            let target = panel_initial_focus(&panel, cx);
            window.focus(&target, cx);
        }
    }

    fn sync_os_title(&mut self, window: &mut Window, cx: &App) {
        let host = self.host.read(cx);
        let title = single_group_title(self.area.read(cx), &host.catalog, cx)
            .unwrap_or_else(|| host.config.labels.floating_window_prefix.clone());
        if self.os_title != title {
            window.set_window_title(&title);
            self.os_title = title;
        }
    }
}

impl Render for FloatingWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = DockPalette::from_app(cx);
        let (more_options, rtl, requester, expanded, system_title, title, primary_panel) = {
            let state = self.host.read(cx);
            *self.a11y.labels.borrow_mut() = state.config.labels.clone();
            self.a11y.header.rtl.set(state.config.rtl);
            *self.a11y.open_menu_panel.borrow_mut() = state.open_menu.clone();
            *self.a11y.header.menu_requester.borrow_mut() = state.menu_requester.clone();
            *self.a11y.header.float_toggler.borrow_mut() = state.float_toggler.clone();
            *self.a11y.header.descriptors.borrow_mut() = state.panel_headers.clone();
            let primary = state
                .windows
                .get(&self.window_id)
                .and_then(|record| record.panels.first().cloned())
                .unwrap_or_else(|| {
                    area_panel_names(self.area.read(cx), cx)
                        .into_iter()
                        .next()
                        .unwrap_or_default()
                });
            let title = if !state.config.labels.floating_window_prefix.is_empty() {
                state.config.labels.floating_window_prefix.clone()
            } else {
                state
                    .catalog
                    .get(&primary)
                    .map(|entry| entry.title())
                    .unwrap_or_else(|| primary.clone().into())
            };
            (
                state.config.labels.more_options.clone(),
                state.config.rtl,
                state.menu_requester.clone(),
                state.open_window_menu == Some(self.window_id),
                state.window_system_title(self.window_id),
                title,
                primary,
            )
        };

        let group_count = area_tab_group_count(self.area.read(cx));
        let docks = places_windows(cx) && !self.host.read(cx).dock_area.read(cx).is_locked();
        self.a11y.header.docks_by_drag.set(docks);
        self.a11y.header.moves_window.set(group_count == 1);
        let win_id = self.window_id;
        let header = if group_count >= 2 {
            let menu_icon = IconBridge::try_global(cx)
                .zip(HikariTheme::try_global(cx))
                .and_then(|(bridge, theme)| {
                    bridge.icon_element(
                        "panel-menu",
                        px(16.0),
                        theme.resolved.roles.text(),
                        theme.resolved.roles.accent(),
                        rtl,
                        window,
                    )
                });
            let shadow = window_paddings(window);
            let frame_width = window.viewport_size().width - shadow.left - shadow.right;
            let window_width = frame_width - FRAME_LINE * 2.0;
            let inset = (DOCK_HEADER_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0;
            let button_x = if rtl {
                px(DOCK_MENU_INSET)
            } else {
                window_width - px(DOCK_MENU_INSET + DOCK_MENU_BUTTON_SIZE)
            };
            let button_bounds = Bounds::new(
                point(
                    shadow.left + FRAME_LINE + button_x,
                    shadow.top + FRAME_LINE + px(inset),
                ),
                size(px(DOCK_MENU_BUTTON_SIZE), px(DOCK_MENU_BUTTON_SIZE)),
            );
            let title_width = (f32::from(window_width)
                - TITLE_X
                - DOCK_MENU_INSET
                - DOCK_MENU_BUTTON_SIZE
                - FLOATING_TITLE_GAP_PX as f32)
                .max(0.0);

            let move_span = if rtl {
                let menu_end = button_x + px(DOCK_MENU_BUTTON_SIZE);
                (f32::from(menu_end), f32::from(window_width))
            } else {
                (0.0, f32::from(button_x))
            };

            let menu_button = {
                let requester = requester.clone();
                let name = primary_panel.clone();
                div()
                    .id(self.menu_id.clone())
                    .role(accesskit::Role::Button)
                    .aria_label(more_options)
                    .aria_description(title.clone())
                    .aria_expanded(expanded)
                    .track_focus(&self.menu_focus)
                    .absolute()
                    .top(px(inset))
                    .left(button_x)
                    .size(px(DOCK_MENU_BUTTON_SIZE))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(palette.radius)
                    .hover(|s| s.bg(palette.hover))
                    .children(menu_icon)
                    .when(self.menu_focus.is_focused(window), |button| {
                        button.child(focus_frame(&palette))
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        if let Some(request) = requester.as_ref() {
                            request(
                                name.clone(),
                                MenuTrigger::FloatingWindowMenu,
                                event.position(),
                                Some(button_bounds),
                                window,
                                cx,
                            );
                        }
                    })
            };

            let name_for_menu = primary_panel;
            Some(
                div()
                    .id(self.header_id.clone())
                    .role(accesskit::Role::TitleBar)
                    .aria_label(title.clone())
                    .relative()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(DOCK_HEADER_HEIGHT))
                    .bg(palette.panel)
                    .when(!system_title, |header| {
                        header.child(
                            div()
                                .absolute()
                                .top_0()
                                .h_full()
                                .w(px(title_width))
                                .flex()
                                .items_center()
                                .when(rtl, |d| d.right(px(TITLE_X)).justify_end())
                                .when(!rtl, |d| d.left(px(TITLE_X)))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(header_text_size(cx))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text)
                                .child(title.clone()),
                        )
                    })
                    .child(window_move_strip(
                        "hikari-floating-move",
                        move_span,
                        self.a11y.header.move_press.clone(),
                        docks,
                    ))
                    .child(menu_button)
                    .on_mouse_down(MouseButton::Left, |event, _, cx| {
                        if event.click_count == 2 {
                            cx.stop_propagation();
                        }
                    })
                    .on_key_down(|event, _, cx| {
                        if activates_control(event) {
                            cx.stop_propagation();
                        }
                    })
                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                        cx.stop_propagation();
                        if let Some(request) = requester.as_ref() {
                            request(
                                name_for_menu.clone(),
                                MenuTrigger::FloatingWindowMenu,
                                event.position,
                                None,
                                window,
                                cx,
                            );
                        }
                    }),
            )
        } else {
            None
        };

        let host_for_key = self.host.clone();
        let unlined = unlined_sides(window);
        let dragged = self
            .host
            .read(cx)
            .drag
            .as_ref()
            .is_some_and(|drag| drag.moves(self.window_id));
        let seen_through = dragged && composites(window);
        v_flex()
            .id(self.shell_id.clone())
            .relative()
            .size_full()
            .ui_font(cx)
            .text_color(palette.text)
            .child(drag_tracker(self.host.clone()))
            .capture_any_mouse_down(report_moved_focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let (handler, main_window, active_panel) = {
                    let state = host_for_key.read(cx);
                    let active = state
                        .active_panel_in_window(win_id, window, cx)
                        .unwrap_or_default();
                    (state.key_handler.clone(), state.main_window, active)
                };
                if let Some(handler) = handler
                    && handler(&active_panel, event, main_window, window, cx)
                {
                    cx.stop_propagation();
                }
            })
            .child(
                v_flex()
                    .size_full()
                    .bg(palette.panel)
                    .when(seen_through, |frame| frame.opacity(DRAGGED_OPACITY))
                    .when(unlined.top, |frame| frame.border_t(FRAME_LINE))
                    .when(unlined.right, |frame| frame.border_r(FRAME_LINE))
                    .when(unlined.bottom, |frame| frame.border_b(FRAME_LINE))
                    .when(unlined.left, |frame| frame.border_l(FRAME_LINE))
                    .border_color(palette.line)
                    .children(header)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(self.area.clone())
                            .children(border_layer(&self.area, &HashMap::new(), cx))
                            .children(edge_highlight(&self.host, self.window_id, cx)),
                    ),
            )
            .children(self.overlay.clone())
    }
}

/// Docks a panel that stopped floating.
pub(crate) type DockHome = Rc<dyn Fn(&DockPanelEntry, &mut Window, &mut App)>;

/// Hears which panels closed with their floating window.
pub(crate) type FloatClosed = Rc<dyn Fn(Vec<String>, &mut App)>;

/// Manages secondary `WindowKind::Floating` GPUI windows for torn-out panels belonging to one main window.
pub struct FloatingHost {
    main_window: AnyWindowHandle,
    dock_area: Entity<DockArea>,
    catalog: PanelCatalog,
    config: FloatingWindowConfig,
    entries: HashMap<String, FloatingEntry>,
    remembered_bounds: HashMap<String, SavedWindowBounds>,
    windows: HashMap<WindowId, FloatingWindowRecord>,
    scale_guards: HashMap<String, ScaleSizeGuard>,
    key_handler: Option<FloatingKeyHandler>,
    compositing: bool,
    system_frame_overrides: HashMap<WindowId, SystemFrame>,
    system_frame_changes: usize,
    pub(crate) menu_requester: Option<MenuRequester>,
    pub(crate) dock_home: Option<DockHome>,
    pub(crate) float_closed: Option<FloatClosed>,
    pub(crate) float_toggler: Option<FloatToggler>,
    pub(crate) open_menu: Option<String>,
    pub(crate) open_window_menu: Option<WindowId>,
    pub(crate) panel_headers: HashMap<String, PanelHeaderDescriptor>,
    pub(crate) drag: Option<PanelDrag>,
    pub(crate) drag_press: Option<DragPress>,
    pub(crate) pressed_at: Point<Pixels>,
}

impl FloatingHost {
    pub fn new(
        main_window: AnyWindowHandle,
        dock_area: Entity<DockArea>,
        catalog: PanelCatalog,
        config: FloatingWindowConfig,
    ) -> Self {
        Self {
            main_window,
            dock_area,
            catalog,
            config,
            entries: HashMap::new(),
            remembered_bounds: HashMap::new(),
            windows: HashMap::new(),
            scale_guards: HashMap::new(),
            key_handler: None,
            compositing: true,
            system_frame_overrides: HashMap::new(),
            system_frame_changes: 0,
            menu_requester: None,
            dock_home: None,
            float_closed: None,
            float_toggler: None,
            open_menu: None,
            open_window_menu: None,
            panel_headers: HashMap::new(),
            drag: None,
            drag_press: None,
            pressed_at: Point::default(),
        }
    }

    /// Sets whether desktop compositing is active for floating window drop shadows.
    pub fn set_compositing(&mut self, compositing: bool, cx: &mut Context<Self>) {
        if self.compositing != compositing {
            self.compositing = compositing;
            cx.notify();
        }
    }

    pub fn compositing(&self) -> bool {
        self.compositing
    }

    /// Sets or clears a server-side frame override for `window_id`.
    pub fn set_window_system_frame(
        &mut self,
        window_id: WindowId,
        frame: Option<SystemFrame>,
        cx: &mut Context<Self>,
    ) {
        let prev = self.system_frame_overrides.get(&window_id).copied();
        let next = frame.filter(|f| *f != SystemFrame::None);
        if prev != next {
            if let Some(f) = next {
                self.system_frame_overrides.insert(window_id, f);
            } else {
                self.system_frame_overrides.remove(&window_id);
            }
            self.system_frame_changes += 1;
            cx.notify();
        }
    }

    pub fn system_frame_change_count(&self) -> usize {
        self.system_frame_changes
    }

    pub fn main_window(&self) -> AnyWindowHandle {
        self.main_window
    }

    pub fn floating_window_record(&self, window_id: WindowId) -> Option<&FloatingWindowRecord> {
        self.windows.get(&window_id)
    }

    /// Returns the computed chrome state for a floating (or main) window.
    pub(crate) fn window_header(&self, window_id: WindowId) -> Option<&HeaderState> {
        self.windows.get(&window_id).map(|record| &*record.header)
    }

    pub fn window_chrome_state(&self, window_id: WindowId) -> FloatingChromeState {
        let frame = self
            .system_frame_overrides
            .get(&window_id)
            .copied()
            .unwrap_or(SystemFrame::None);
        let multi_group = self
            .windows
            .get(&window_id)
            .is_some_and(|record| record.group_count > 1);
        FloatingChromeState::compute(self.compositing, frame, multi_group)
    }

    pub fn window_shadow(&self, window_id: WindowId) -> i32 {
        self.window_chrome_state(window_id).shadow_px
    }

    pub fn window_system_title(&self, window_id: WindowId) -> bool {
        self.window_chrome_state(window_id).system_title
    }

    pub fn window_system_frame(&self, window_id: WindowId) -> bool {
        self.window_chrome_state(window_id).has_system_frame()
    }

    pub fn set_key_handler(&mut self, handler: Option<FloatingKeyHandler>) {
        self.key_handler = handler;
    }

    pub fn key_handler(&self) -> Option<FloatingKeyHandler> {
        self.key_handler.clone()
    }

    pub fn set_labels(&mut self, labels: DockLabels, cx: &mut Context<Self>) {
        self.config.labels = labels;
        cx.notify();
    }

    pub fn labels(&self) -> &DockLabels {
        &self.config.labels
    }

    pub fn set_rtl(&mut self, rtl: bool, cx: &mut Context<Self>) {
        if self.config.rtl != rtl {
            self.config.rtl = rtl;
            cx.notify();
        }
    }

    pub fn is_rtl(&self) -> bool {
        self.config.rtl
    }

    pub fn is_floating(&self, panel_name: &str) -> bool {
        self.entries.contains_key(panel_name)
    }

    /// Whether `panel_name` has a floating window to itself, which is when it can dock back.
    pub fn floats_alone(&self, panel_name: &str) -> bool {
        self.floating_group_panels(panel_name).len() == 1
    }

    /// Whether the window `panel_name` floats in still grows to make room for its shadow.
    pub fn is_growing(&self, panel_name: &str) -> bool {
        self.floating_window(panel_name)
            .and_then(|window| self.windows.get(&window.window_id()))
            .is_some_and(|record| record.growing)
    }

    pub fn floating_count(&self) -> usize {
        self.entries.len()
    }

    pub fn floating_window(&self, panel_name: &str) -> Option<AnyWindowHandle> {
        self.entries.get(panel_name).map(|entry| entry.window)
    }

    pub fn floating_entry(&self, panel_name: &str) -> Option<&FloatingEntry> {
        self.entries.get(panel_name)
    }

    pub fn floating_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.entries.keys().cloned().collect();
        names.sort_unstable();
        names
    }

    pub fn remembered_bounds(&self, panel_name: &str) -> Option<&SavedWindowBounds> {
        self.remembered_bounds.get(panel_name)
    }

    /// The last bounds of every panel that floated and doesn't now.
    pub(crate) fn past_bounds(&self) -> BTreeMap<String, SavedWindowBounds> {
        self.remembered_bounds
            .iter()
            .filter(|(name, _)| !self.entries.contains_key(*name))
            .map(|(name, bounds)| (name.clone(), bounds.clone()))
            .collect()
    }

    pub(crate) fn set_past_bounds(&mut self, bounds: BTreeMap<String, SavedWindowBounds>) {
        self.remembered_bounds = bounds.into_iter().collect();
    }

    pub(crate) fn float_first_at(&mut self, panel_name: &str, bounds: Bounds<Pixels>) {
        self.remembered_bounds
            .entry(panel_name.to_owned())
            .or_insert_with(|| SavedWindowBounds::from_gpui(WindowBounds::Windowed(bounds)));
    }

    pub(crate) fn float_next_at(&mut self, panel_name: &str, mut frame: Bounds<Pixels>) {
        if frame.size.width <= px(0.0) || frame.size.height <= px(0.0) {
            let last = self.remembered_bounds.get(panel_name).cloned();
            let last = last.unwrap_or_else(|| SavedWindowBounds::default_floating(0));
            frame.size = last.to_gpui().get_bounds().size;
        }
        self.remembered_bounds.insert(
            panel_name.to_owned(),
            SavedWindowBounds::from_gpui(WindowBounds::Windowed(frame)),
        );
    }

    pub(crate) fn area_in(&self, window: WindowId) -> Option<Entity<DockArea>> {
        if window == self.main_window.window_id() {
            return Some(self.dock_area.clone());
        }
        self.windows.get(&window).map(|record| record.area.clone())
    }

    pub(crate) fn windows_from_front(&self, cx: &App) -> Vec<AnyWindowHandle> {
        let mut floats: Vec<_> = self.windows.values().map(|record| record.window).collect();
        let active = cx.active_window().map(|window| window.window_id());
        floats.sort_by_key(|window| {
            let id = window.window_id();
            (Some(id) != active, std::cmp::Reverse(id.as_u64()))
        });
        floats.push(self.main_window);
        floats
    }

    pub(crate) fn adopt(
        &mut self,
        panels: Vec<FloatingEntry>,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let win_id = window.window_id();
        let Some(record) = self.windows.get(&win_id) else {
            return;
        };
        let last_bounds = record.last_bounds.clone();
        for floating in panels {
            self.entries.insert(
                floating.panel_name.clone(),
                FloatingEntry {
                    window,
                    last_bounds: last_bounds.clone(),
                    ..floating
                },
            );
        }
        self.sync_window_record(win_id, cx);
        cx.notify();
    }

    fn active_panel_in_window(
        &self,
        win_id: WindowId,
        window: &Window,
        cx: &App,
    ) -> Option<String> {
        let record = self.windows.get(&win_id)?;
        for name in &record.panels {
            if let Some(entry) = self.entries.get(name)
                && entry.entry.focus_handle(cx).contains_focused(window, cx)
            {
                return Some(name.clone());
            }
        }
        record.panels.first().cloned()
    }

    fn sync_window_record(&mut self, win_id: WindowId, cx: &App) {
        let Some(record) = self.windows.get_mut(&win_id) else {
            return;
        };
        let area = record.area.read(cx);
        record.panels = area_panel_names(area, cx);
        record.group_count = area_tab_group_count(area);
    }

    fn on_floating_area_changed(&mut self, win_id: WindowId, cx: &mut Context<Self>) {
        if !self.windows.contains_key(&win_id) {
            return;
        }
        self.sync_window_record(win_id, cx);
        let empty = self
            .windows
            .get(&win_id)
            .is_some_and(|record| record.panels.is_empty());
        if empty && let Some(record) = self.windows.remove(&win_id) {
            self.entries
                .retain(|_, entry| entry.window.window_id() != win_id);
            unregister_window_catalog(win_id, cx);
            let win = record.window;
            cx.defer(move |cx| {
                let _ = win.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
    }

    /// Tears `panel_name` out of `dock_area` into its own `WindowKind::Floating` GPUI window.
    ///
    /// Takes `window: &mut Window` directly because GPUI temporarily removes an active window
    /// from `App::windows` during callbacks on that window.
    pub fn tear_out(
        host: Entity<Self>,
        panel_name: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        Self::tear_out_group(host, &[panel_name.to_owned()], 0, window, cx)
    }

    pub(crate) fn tear_out_group(
        host: Entity<Self>,
        panel_names: &[String],
        shown: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        let setup = (|| -> Result<_, DockError> {
            let (dock_area, catalog, bounds) = {
                let state = host.read(cx);
                if state.dock_area.read(cx).is_locked() {
                    return Err(DockError::LayoutLocked);
                }
                if let Some(name) = panel_names.iter().find(|name| state.is_floating(name)) {
                    return Err(DockError::AlreadyFloating(name.clone()));
                }
                let bounds = panel_names
                    .get(shown)
                    .and_then(|name| state.remembered_bounds.get(name))
                    .cloned()
                    .unwrap_or_else(|| SavedWindowBounds::default_floating(state.windows.len()));
                (state.dock_area.clone(), state.catalog.clone(), bounds)
            };

            let mut panels = Vec::with_capacity(panel_names.len());
            for name in panel_names {
                let entry = catalog
                    .get(name)
                    .ok_or_else(|| DockError::PanelNotFound(name.clone()))?;
                if !entry.meta().floatable {
                    return Err(DockError::NotFloatable(name.clone()));
                }
                let placement = find_panel_placement(dock_area.read(cx), entry.panel_id(cx))
                    .unwrap_or(entry.meta().preferred_placement);
                panels.push((entry, placement));
            }

            dock_area.update(cx, |area, cx| {
                for (entry, _) in &panels {
                    entry.remove_from_dock(area, window, cx);
                }
            });
            Ok((panels, reachable(bounds, window.display(cx), cx)))
        })();

        let (panels, bounds) = match setup {
            Ok(v) => v,
            Err(err) => return Task::ready(Err(err)),
        };

        // altqx/gpui v0.3.0-hikari.2 binds WindowKind::Floating to GetActiveWindow() on Windows.
        window.activate_window();
        let layout = tabs_of(&panels, shown, cx);
        let opening = Self::open_floating_layout(host.clone(), layout, panels.clone(), bounds, cx);
        cx.spawn(async move |cx| {
            let result = opening.await;
            if result.is_err() {
                cx.update(|cx| {
                    let (main_window, dock_area) = {
                        let state = host.read(cx);
                        (state.main_window, state.dock_area.clone())
                    };
                    let _ = main_window.update(cx, |_, window, cx| {
                        dock_area.update(cx, |area, cx| {
                            for (entry, placement) in panels {
                                let view = entry.panel_view();
                                area.add_panel_view(view, placement, None, window, cx);
                            }
                        });
                    });
                });
            }
            result
        })
    }

    /// Moves `panel_name` out of the floating window it shares into one of its own.
    pub fn detach(
        host: &Entity<Self>,
        panel_name: &str,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        Self::detach_group(host, &[panel_name.to_owned()], 0, cx)
    }

    pub(crate) fn detach_group(
        host: &Entity<Self>,
        panel_names: &[String],
        shown: usize,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        let detached: Vec<(FloatingEntry, SavedWindowBounds)> = host.update(cx, |host, cx| {
            panel_names
                .iter()
                .filter_map(|name| {
                    let floating = host.entries.remove(name)?;
                    host.scale_guards.remove(name);
                    let bounds = host
                        .remembered_bounds
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| floating.last_bounds.clone());
                    let win_id = floating.window.window_id();
                    host.remove_from_window_record(win_id, name, &floating.entry, true, cx);
                    Some((floating, bounds))
                })
                .collect()
        });
        let held = detached.get(shown).or(detached.first());
        let Some(bounds) = held.map(|(_, bounds)| bounds.clone()) else {
            return Task::ready(Err(DockError::PanelNotFound(panel_names.concat())));
        };
        let panels: Vec<_> = detached
            .into_iter()
            .map(|(floating, _)| (floating.entry, floating.last_placement))
            .collect();
        let layout = tabs_of(&panels, shown, cx);
        Self::open_floating_layout(host.clone(), layout, panels, bounds, cx)
    }

    /// Moves floating windows that can't be reached any more onto the main window's screen.
    pub fn keep_on_screen(&mut self, cx: &mut Context<Self>) {
        let main = display_of(self.main_window, cx);
        let Some((screens, fallback)) = screens(main, cx) else {
            return;
        };
        for record in self.windows.values() {
            let _ = record.window.update(cx, |_, window, _| {
                let frame = ScreenRect::from_gpui(without_shadow(window.bounds(), window));
                let fitted =
                    reachable_on_screens(frame, DOCK_HEADER_HEIGHT as i32, &screens, fallback);
                if fitted == frame {
                    return;
                }
                let bounds = with_shadow(fitted.to_gpui(), window);
                if bounds.size != window.bounds().size {
                    window.resize(bounds.size);
                }
                window.set_position(bounds.origin);
            });
        }
    }

    /// Opens a `WindowKind::Floating` window hosting `layout` and tracking `panels`.
    pub fn open_floating_layout(
        host: Entity<FloatingHost>,
        layout: DockLayout,
        panels: Vec<(DockPanelEntry, DockPlacement)>,
        bounds: SavedWindowBounds,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        Self::open_floating_area(host, FloatingAreaInit::Layout(layout), panels, bounds, cx)
    }

    /// Opens a `WindowKind::Floating` window hosting `entry` directly (used by tear-out and restore).
    pub fn open_floating_window(
        host: Entity<Self>,
        entry: DockPanelEntry,
        last_placement: DockPlacement,
        bounds: SavedWindowBounds,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        let layout = DockLayout::tabs().panel_view(entry.panel_view(), cx);
        Self::open_floating_layout(host, layout, vec![(entry, last_placement)], bounds, cx)
    }

    fn open_floating_area(
        host: Entity<Self>,
        init: FloatingAreaInit,
        panels: Vec<(DockPanelEntry, DockPlacement)>,
        bounds: SavedWindowBounds,
        cx: &mut App,
    ) -> Task<Result<AnyWindowHandle, DockError>> {
        if panels.is_empty() {
            return Task::ready(Err(DockError::PanelNotFound(String::new())));
        }
        let min_size = panels
            .iter()
            .fold(panels[0].0.meta().min_size, |acc, (e, _)| {
                let m = e.meta().min_size;
                size(acc.width.max(m.width), acc.height.max(m.height))
            });
        let (config, main_window, catalog) = {
            let state = host.read(cx);
            (
                state.config.clone(),
                state.main_window,
                state.catalog.clone(),
            )
        };
        let bounds = reachable(bounds, display_of(main_window, cx), cx);
        // altqx/gpui v0.3.0-hikari.2 binds WindowKind::Floating to GetActiveWindow() on Windows.
        let _ = main_window.update(cx, |_, window, _| window.activate_window());
        let opening_title = config.labels.floating_window_prefix.clone();

        let host_for_view = host.clone();
        let host_for_close = host.downgrade();
        let config_overlay = config.overlay.clone();
        let labels = config.labels.clone();
        let area_slot = OpenedArea::default();
        let area_slot_inner = area_slot.clone();
        let load_error_slot: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let load_error_inner = load_error_slot.clone();

        let frame = bounds.to_gpui();
        let min_frame = min_size + size(FRAME_LINE * 2.0, FRAME_LINE * 2.0);
        let options = WindowOptions {
            window_bounds: Some(frame),
            display_id: display_holding(frame.get_bounds(), cx),
            titlebar: Some(TitlebarOptions {
                title: Some(opening_title.clone()),
                appears_transparent: true,
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::Floating,
            is_movable: true,
            is_resizable: true,
            window_min_size: Some(min_frame),
            window_decorations: Some(WindowDecorations::Client),
            ..Default::default()
        };

        let names: Vec<String> = panels
            .iter()
            .map(|(entry, _)| entry.name().to_owned())
            .collect();
        let opening = cx.open_window(options, move |window, cx| {
            host_for_view.update(cx, |host, _| {
                if let Some(drag) = &mut host.drag {
                    drag.opens(window.window_handle(), &names);
                }
            });
            make_room_for_shadow(window, frame, min_frame, cx);
            let win_id = window.window_handle().window_id();
            register_window_catalog(win_id, &catalog, cx);
            let host_close = host_for_close.clone();
            window.on_window_should_close(cx, move |window, cx| {
                let closing_bounds = saved_frame(window, cx);
                let closing_win_id = window.window_handle().window_id();
                let host_close = host_close.clone();
                cx.defer(move |cx| {
                    let _ = host_close.update(cx, |host, cx| {
                        host.on_window_closing(closing_win_id, closing_bounds, cx);
                    });
                });
                true
            });

            let area_id = format!("hikari-floating-area-{}", win_id.as_u64());
            let (area, _skin, a11y) =
                create_dock_area_accessible(area_id, None, catalog.clone(), labels, window, cx);
            {
                let state = host_for_view.read(cx);
                *a11y.header.menu_requester.borrow_mut() = state.menu_requester.clone();
                *a11y.header.float_toggler.borrow_mut() = state.float_toggler.clone();
                a11y.header.rtl.set(state.config.rtl);
                *a11y.header.descriptors.borrow_mut() = state.panel_headers.clone();
                *a11y.open_menu_panel.borrow_mut() = state.open_menu.clone();
            }
            match init {
                FloatingAreaInit::Layout(layout) => {
                    area.update(cx, |area, cx| area.set_center(layout, window, cx));
                }
                FloatingAreaInit::State(dock_state) => {
                    if let Err(err) = area.update(cx, |area, cx| area.load(*dock_state, window, cx))
                    {
                        *load_error_inner.borrow_mut() = Some(err.to_string());
                    }
                }
            }
            *area_slot_inner.borrow_mut() = Some((area.clone(), a11y.header.clone()));

            let shell_id =
                ElementId::Name(format!("hikari-floating-shell-{}", win_id.as_u64()).into());
            let header_id =
                ElementId::Name(format!("hikari-floating-header-{}", win_id.as_u64()).into());
            let menu_id =
                ElementId::Name(format!("hikari-floating-menu-{}", win_id.as_u64()).into());
            let overlay = config_overlay.as_ref().map(|make| (make.0)(window, cx));
            let view = cx.new(|cx| {
                let host_for_layout = host_for_view.downgrade();
                let own_window = window.window_handle();
                let on_area_event =
                    move |view: &mut FloatingWindowView,
                          _: &Entity<DockArea>,
                          event: &DockEvent,
                          window: &mut Window,
                          cx: &mut Context<FloatingWindowView>| {
                        if let DockEvent::DragDrop { item, target } = event {
                            let target = PanelDrop::on(*target, own_window);
                            dropped_on_area(&view.host.clone(), item, target, cx);
                        }
                        if matches!(event, DockEvent::LayoutChanged) {
                            view.sync_os_title(window, cx);
                            let host = host_for_layout.clone();
                            cx.defer(move |cx| {
                                let _ = host.update(cx, |host, cx| {
                                    host.on_floating_area_changed(win_id, cx);
                                });
                            });
                            cx.notify();
                        }
                    };
                let area_sub = cx.subscribe_in(&area, window, on_area_event);
                let activation = cx.observe_window_activation(window, |view, window, cx| {
                    view.focus_panel_if_none(window, cx);
                });
                let host_obs = cx.observe_in(
                    &host_for_view,
                    window,
                    |view: &mut FloatingWindowView, _, window, cx| {
                        view.sync_os_title(window, cx);
                        cx.notify();
                    },
                );
                let mut view = FloatingWindowView {
                    window_id: win_id,
                    shell_id,
                    header_id,
                    menu_id,
                    menu_focus: cx.focus_handle().tab_stop(true),
                    area,
                    a11y,
                    host: host_for_view,
                    overlay,
                    os_title: opening_title,
                    _subscriptions: [host_obs, area_sub, activation],
                };
                view.sync_os_title(window, cx);
                view
            });
            cx.new(|cx| Root::new(view, window, cx).bg(transparent_black()))
        });

        cx.spawn(async move |cx| {
            let handle = opening
                .await
                .map_err(|err| DockError::WindowUnavailable(err.to_string()))?;
            let any_handle: AnyWindowHandle = handle.into();
            let win_id = any_handle.window_id();
            let (area, header) = area_slot.borrow_mut().take().ok_or_else(|| {
                DockError::WindowUnavailable("floating dock area unavailable".into())
            })?;
            if let Some(err) = load_error_slot.borrow_mut().take() {
                cx.update(|cx| {
                    unregister_window_catalog(win_id, cx);
                    let _ = any_handle.update(cx, |_, window, _| window.remove_window());
                });
                return Err(DockError::Engine(err));
            }
            cx.update(|cx| {
                let actual_bounds = any_handle
                    .update(cx, |_, window, cx| saved_frame(window, cx))
                    .unwrap_or_else(|_| bounds.clone());
                let (layout_panels, group_count) = {
                    let area_ref = area.read(cx);
                    (
                        area_panel_names(area_ref, cx),
                        area_tab_group_count(area_ref),
                    )
                };
                let growing = !frame_reached(any_handle, bounds.to_gpui(), cx);
                host.update(cx, |host, cx| {
                    host.windows.insert(
                        win_id,
                        FloatingWindowRecord {
                            window: any_handle,
                            area,
                            last_bounds: actual_bounds.clone(),
                            panels: layout_panels,
                            group_count,
                            header,
                            growing,
                        },
                    );
                    for (entry, last_placement) in panels {
                        let panel_name = entry.name().to_string();
                        host.remembered_bounds
                            .insert(panel_name.clone(), actual_bounds.clone());
                        host.entries.insert(
                            panel_name.clone(),
                            FloatingEntry {
                                panel_name,
                                entry,
                                last_placement,
                                window: any_handle,
                                last_bounds: actual_bounds.clone(),
                            },
                        );
                    }
                    cx.notify();
                });
                if growing {
                    wait_for_frame(host.downgrade(), any_handle, bounds.to_gpui(), cx);
                } else {
                    let _ = any_handle.update(cx, |_, window, _| window.refresh());
                }
            });
            Ok(any_handle)
        })
    }

    /// Docks `panel_name` back from a floating window callback or background task.
    pub fn dock_back(&mut self, panel_name: &str, cx: &mut Context<Self>) -> Result<(), DockError> {
        self.dock_back_internal(panel_name, None, cx)
    }

    /// Docks `panel_name` back when already executing inside `main_window`.
    pub fn dock_back_in_window(
        &mut self,
        panel_name: &str,
        main_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        self.dock_back_internal(panel_name, Some(main_window), cx)
    }

    /// Docks every currently floating panel back into `main_window`.
    pub fn dock_all_in_window(
        &mut self,
        main_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        for name in self.floating_names() {
            self.dock_back_internal(&name, Some(main_window), cx)?;
        }
        Ok(())
    }

    fn on_window_closing(
        &mut self,
        win_id: WindowId,
        bounds: SavedWindowBounds,
        cx: &mut Context<Self>,
    ) {
        let panels = self
            .windows
            .get(&win_id)
            .map(|record| record.panels.clone())
            .unwrap_or_default();
        for name in &panels {
            if let Some(floating) = self.entries.remove(name) {
                self.scale_guards.remove(name);
                self.remembered_bounds.insert(name.clone(), bounds.clone());
                self.remove_from_window_record(win_id, name, &floating.entry, false, cx);
            }
        }
        if self.windows.remove(&win_id).is_some() {
            unregister_window_catalog(win_id, cx);
        }
        if let Some(float_closed) = self.float_closed.clone() {
            cx.defer(move |cx| float_closed(panels, cx));
        }
        cx.notify();
    }

    fn remove_from_window_record(
        &mut self,
        win_id: WindowId,
        panel_name: &str,
        entry: &DockPanelEntry,
        close_if_empty: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((win_handle, area)) = self
            .windows
            .get(&win_id)
            .map(|record| (record.window, record.area.clone()))
        else {
            return;
        };

        let removed_sync = win_handle
            .update(cx, |_, fw, cx| {
                area.update(cx, |area, cx| entry.remove_from_dock(area, fw, cx));
            })
            .is_ok();
        if removed_sync {
            self.sync_window_record(win_id, cx);
        } else if let Some(record) = self.windows.get_mut(&win_id) {
            record.panels.retain(|p| p != panel_name);
        }

        let window_empty = self
            .windows
            .get(&win_id)
            .is_none_or(|record| record.panels.is_empty());
        if window_empty {
            self.windows.remove(&win_id);
            unregister_window_catalog(win_id, cx);
            if self.open_window_menu == Some(win_id) {
                self.open_window_menu = None;
            }
            if close_if_empty {
                cx.defer(move |cx| {
                    let _ = win_handle.update(cx, |_, window, _| window.remove_window());
                });
            }
        } else if !removed_sync {
            let entry = entry.clone();
            cx.defer(move |cx| {
                let _ = win_handle.update(cx, |_, fw, cx| {
                    area.update(cx, |area, cx| entry.remove_from_dock(area, fw, cx));
                });
            });
        }
    }

    fn dock_back_internal(
        &mut self,
        panel_name: &str,
        active_main_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let Some(floating) = self.entries.remove(panel_name) else {
            return Ok(());
        };
        self.scale_guards.remove(panel_name);
        let win_id = floating.window.window_id();
        let bounds = floating
            .window
            .update(cx, |_, window, cx| saved_frame(window, cx))
            .unwrap_or_else(|_| floating.last_bounds.clone());
        self.remembered_bounds
            .insert(floating.panel_name.clone(), bounds);

        self.remove_from_window_record(win_id, panel_name, &floating.entry, true, cx);

        let dock_area = self.dock_area.clone();
        let dock_home = self.dock_home.clone();
        let entry = floating.entry;
        let placement = floating.last_placement;
        let dock = move |window: &mut Window, cx: &mut App| match dock_home {
            Some(dock_home) => dock_home(&entry, window, cx),
            None => dock_area.update(cx, |area, cx| {
                area.add_panel_view(entry.panel_view(), placement, None, window, cx);
            }),
        };
        if let Some(window) = active_main_window {
            dock(window, cx);
        } else {
            self.main_window
                .update(cx, |_, window, cx| dock(window, cx))
                .map_err(|err| DockError::WindowUnavailable(err.to_string()))?;
        }

        cx.notify();
        Ok(())
    }

    /// Closes all floating windows without re-inserting their panels into `dock_area`.
    pub fn close_all_without_docking(&mut self, cx: &mut Context<Self>) {
        self.scale_guards.clear();
        self.open_window_menu = None;
        let drained_entries: Vec<FloatingEntry> =
            self.entries.drain().map(|(_, entry)| entry).collect();
        for floating in drained_entries {
            if let Ok(bounds) = floating
                .window
                .update(cx, |_, window, cx| saved_frame(window, cx))
            {
                self.remembered_bounds.insert(floating.panel_name, bounds);
            }
        }
        let drained_windows: Vec<(WindowId, FloatingWindowRecord)> = self.windows.drain().collect();
        for (win_id, record) in drained_windows {
            unregister_window_catalog(win_id, cx);
            let win = record.window;
            cx.defer(move |cx| {
                let _ = win.update(cx, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
    }

    /// Closes one floating panel entry without re-inserting it into `dock_area`.
    pub fn close_panel_without_docking(
        &mut self,
        panel_name: &str,
        cx: &mut Context<Self>,
    ) -> Option<FloatingEntry> {
        let floating = self.entries.remove(panel_name)?;
        self.scale_guards.remove(panel_name);
        let win = floating.window;
        let win_id = win.window_id();
        if let Ok(bounds) = win.update(cx, |_, window, cx| saved_frame(window, cx)) {
            self.remembered_bounds
                .insert(floating.panel_name.clone(), bounds);
        }
        self.remove_from_window_record(win_id, panel_name, &floating.entry, true, cx);
        cx.notify();
        Some(floating)
    }

    /// Makes a floating panel the shown tab of its group.
    pub fn select_panel(&mut self, panel_name: &str, cx: &mut Context<Self>) {
        let Some(floating) = self.entries.get(panel_name) else {
            return;
        };
        let (window, panel_id) = (floating.window, floating.entry.panel_id(cx));
        let Some(record) = self.windows.get(&window.window_id()) else {
            return;
        };
        let area = record.area.clone();
        let _ = window.update(cx, |_, window, cx| {
            area.update(cx, |area, cx| area.select_panel(panel_id, window, cx));
        });
    }

    /// Returns the current integer screen rectangle tracked for a floating panel.
    pub fn floating_bounds(&self, panel_name: &str) -> Option<ScreenRect> {
        let (x, y, w, h) = self.entries.get(panel_name)?.last_bounds.rect();
        Some(ScreenRect::new(
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        ))
    }

    /// Updates the stored bounds for a floating panel (e.g. from test geometry or a resize grip).
    pub fn set_floating_bounds(
        &mut self,
        panel_name: &str,
        rect: ScreenRect,
        cx: &mut Context<Self>,
    ) -> Result<(), DockError> {
        let win_id = self
            .entries
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?
            .window
            .window_id();
        let saved = SavedWindowBounds::Windowed {
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        };
        if let Some(record) = self.windows.get_mut(&win_id) {
            record.last_bounds = saved.clone();
        }
        for entry in self.entries.values_mut() {
            if entry.window.window_id() == win_id {
                entry.last_bounds = saved.clone();
                self.remembered_bounds
                    .insert(entry.panel_name.clone(), saved.clone());
            }
        }
        cx.notify();
        Ok(())
    }

    /// Resizes a floating panel by dragging `edges` by `(delta_x, delta_y)`, clamping at its minimum size.
    pub fn resize_floating_panel(
        &mut self,
        panel_name: &str,
        edges: ResizeEdges,
        delta_x: i32,
        delta_y: i32,
        cx: &mut Context<Self>,
    ) -> Result<ScreenRect, DockError> {
        let entry = self
            .entries
            .get(panel_name)
            .ok_or_else(|| DockError::PanelNotFound(panel_name.to_string()))?;
        let (x, y, w, h) = entry.last_bounds.rect();
        let current = ScreenRect::new(
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32,
        );
        let min_size = entry.entry.meta().min_size;
        let resized = resized_from(
            current,
            edges,
            delta_x,
            delta_y,
            f32::from(min_size.width).round() as i32,
            f32::from(min_size.height).round() as i32,
        );
        self.set_floating_bounds(panel_name, resized, cx)?;
        Ok(resized)
    }

    /// Adds `secondary` (docked or already floating) as a new tab in `primary`'s floating group.
    pub fn pair_floating_panels(
        &mut self,
        primary: &str,
        secondary: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<AnyWindowHandle, DockError> {
        let (target_window, bounds, primary_id) = {
            let p = self
                .entries
                .get(primary)
                .ok_or_else(|| DockError::PanelNotFound(primary.to_string()))?;
            (p.window, p.last_bounds.clone(), p.entry.panel_id(cx))
        };
        let target_win_id = target_window.window_id();
        let target_area = self
            .windows
            .get(&target_win_id)
            .ok_or_else(|| DockError::WindowUnavailable("floating window record missing".into()))?
            .area
            .clone();
        if primary == secondary {
            return Ok(target_window);
        }

        let (entry, last_placement) = if let Some(existing) = self.entries.remove(secondary) {
            let old_win_id = existing.window.window_id();
            if old_win_id != target_win_id {
                self.remove_from_window_record(old_win_id, secondary, &existing.entry, true, cx);
            }
            (existing.entry, existing.last_placement)
        } else {
            let entry = self
                .catalog
                .get(secondary)
                .ok_or_else(|| DockError::PanelNotFound(secondary.to_string()))?;
            let panel_id = entry.panel_id(cx);
            let placement = find_panel_placement(self.dock_area.read(cx), panel_id)
                .unwrap_or(entry.meta().preferred_placement);
            self.dock_area.update(cx, |area, cx| {
                entry.remove_from_dock(area, window, cx);
            });
            (entry, placement)
        };

        let secondary_id = entry.panel_id(cx);
        let add_into_group = |fw: &mut Window, cx: &mut App| {
            target_area.update(cx, |area, cx| {
                let target_node = find_panel_placement(area, primary_id)
                    .and_then(|placement| area.layout(placement))
                    .and_then(|tree| tree.find_panel_node(primary_id));
                if area.panel(secondary_id).is_none() {
                    area.add_panel_view(entry.panel_view(), DockPlacement::Center, None, fw, cx);
                }
                if let Some(node) = target_node {
                    let current_node = find_panel_placement(area, secondary_id)
                        .and_then(|placement| area.layout(placement))
                        .and_then(|tree| tree.find_panel_node(secondary_id));
                    if current_node != Some(node) {
                        area.move_panel(
                            secondary_id,
                            InsertTarget::Tabs {
                                node,
                                ix: None,
                                activate: true,
                            },
                            fw,
                            cx,
                        );
                    }
                }
            });
        };

        if window.window_handle() == target_window {
            add_into_group(window, cx);
        } else {
            target_window
                .update(cx, |_, fw, cx| add_into_group(fw, cx))
                .map_err(|err| DockError::WindowUnavailable(err.to_string()))?;
        }

        self.entries.insert(
            secondary.to_string(),
            FloatingEntry {
                panel_name: secondary.to_string(),
                entry,
                last_placement,
                window: target_window,
                last_bounds: bounds,
            },
        );
        self.sync_window_record(target_win_id, cx);
        cx.notify();
        Ok(target_window)
    }

    /// Returns all panel names sharing the floating window that hosts `panel_name`, in layout order.
    pub fn floating_group_panels(&self, panel_name: &str) -> Vec<String> {
        let Some(entry) = self.entries.get(panel_name) else {
            return Vec::new();
        };
        if let Some(record) = self.windows.get(&entry.window.window_id())
            && !record.panels.is_empty()
        {
            return record.panels.clone();
        }
        vec![panel_name.to_string()]
    }

    /// Returns the window-level menu items (`Dock`, separator, `Close`) for a multi-group floating window.
    pub fn floating_window_menu_items(
        &self,
        panel_name: &str,
    ) -> Vec<Option<FloatingWindowMenuAction>> {
        if self.floating_group_panels(panel_name).len() > 1 {
            vec![
                Some(FloatingWindowMenuAction::Dock),
                None,
                Some(FloatingWindowMenuAction::Close),
            ]
        } else {
            Vec::new()
        }
    }

    /// Returns or initializes the [`ScaleSizeGuard`] preserving `panel_name`'s logical size across DPI changes.
    pub fn scale_guard_mut(
        &mut self,
        panel_name: &str,
        initial_scale: f64,
        min_size: (i32, i32),
    ) -> Option<&mut ScaleSizeGuard> {
        let rect = self.floating_bounds(panel_name)?;
        Some(
            self.scale_guards
                .entry(panel_name.to_string())
                .or_insert_with(|| {
                    ScaleSizeGuard::new((rect.width, rect.height), initial_scale, min_size)
                }),
        )
    }

    /// Captures live bounds, dock layout, and per-panel state for every open floating window.
    pub fn dump_floating(host: &Entity<Self>, cx: &mut App) -> Vec<FloatingWindowState> {
        let windows_snapshot: Vec<(AnyWindowHandle, Entity<DockArea>, SavedWindowBounds)> = host
            .read(cx)
            .windows
            .values()
            .map(|record| {
                (
                    record.window,
                    record.area.clone(),
                    record.last_bounds.clone(),
                )
            })
            .collect();

        let mut states = Vec::with_capacity(windows_snapshot.len());
        for (window, area, fallback_bounds) in windows_snapshot {
            let bounds = window
                .update(cx, |_, window, cx| saved_frame(window, cx))
                .unwrap_or(fallback_bounds);
            let (dock, panel_names) = {
                let area_ref = area.read(cx);
                (area_ref.dump(cx), area_panel_names(area_ref, cx))
            };
            let panels: Vec<FloatingPanelState> = panel_names
                .into_iter()
                .filter_map(|name| {
                    let (entry, last_placement) = {
                        let state = host.read(cx);
                        let item = state.entries.get(&name)?;
                        (item.entry.clone(), item.last_placement)
                    };
                    let panel_state = match entry.dump_state(cx).info {
                        PanelInfo::Panel(value) => value,
                        _ => serde_json::Value::Null,
                    };
                    Some(FloatingPanelState {
                        panel_name: name,
                        last_placement,
                        bounds: None,
                        open: true,
                        state: panel_state,
                    })
                })
                .collect();
            states.push(FloatingWindowState {
                dock,
                bounds: Some(bounds),
                open: true,
                panels,
            });
        }

        states.sort_unstable_by(|a, b| {
            let a_key = a
                .panels
                .first()
                .map(|p| p.panel_name.as_str())
                .unwrap_or("");
            let b_key = b
                .panels
                .first()
                .map(|p| p.panel_name.as_str())
                .unwrap_or("");
            a_key.cmp(b_key)
        });
        states
    }

    /// Replaces the currently open floating windows with `floating`, optionally clamping bounds to `available`.
    pub fn restore_floating(
        host: Entity<Self>,
        floating: Vec<FloatingWindowState>,
        available: Option<Bounds<Pixels>>,
        cx: &mut App,
    ) -> Task<Result<usize, DockError>> {
        let catalog = host.read(cx).catalog.clone();
        host.update(cx, |host, cx| host.close_all_without_docking(cx));

        cx.spawn(async move |cx| {
            let mut opened = 0usize;
            for (index, item) in floating.into_iter().enumerate() {
                if !item.open {
                    continue;
                }
                let placements: HashMap<String, DockPlacement> = item
                    .panels
                    .iter()
                    .map(|fp| (fp.panel_name.clone(), fp.last_placement))
                    .collect();
                let mut names = Vec::new();
                collect_state_panel_names(&item.dock.center, &mut names);
                for dock in [
                    item.dock.left_dock.as_ref(),
                    item.dock.right_dock.as_ref(),
                    item.dock.bottom_dock.as_ref(),
                ]
                .into_iter()
                .flatten()
                {
                    collect_state_panel_names(dock.panel(), &mut names);
                }
                if names.is_empty() {
                    for fp in &item.panels {
                        if fp.open && !names.contains(&fp.panel_name) {
                            names.push(fp.panel_name.clone());
                        }
                    }
                }
                let panels: Vec<(DockPanelEntry, DockPlacement)> = names
                    .into_iter()
                    .filter_map(|name| {
                        let entry = catalog.get(&name)?;
                        let placement = placements
                            .get(&name)
                            .copied()
                            .unwrap_or(entry.meta().preferred_placement);
                        Some((entry, placement))
                    })
                    .collect();
                if panels.is_empty() {
                    continue;
                }
                let mut bounds = item
                    .bounds
                    .unwrap_or_else(|| SavedWindowBounds::default_floating(index));
                if let Some(area) = available {
                    bounds = bounds.clamp_to_bounds(area);
                }
                let task = cx.update(|cx| {
                    Self::open_floating_area(
                        host.clone(),
                        FloatingAreaInit::State(Box::new(item.dock)),
                        panels,
                        bounds,
                        cx,
                    )
                });
                task.await?;
                opened += 1;
            }
            Ok(opened)
        })
    }
}

fn display_of(window: AnyWindowHandle, cx: &mut App) -> Option<Rc<dyn PlatformDisplay>> {
    window
        .update(cx, |_, window, cx| window.display(cx))
        .ok()
        .flatten()
}

fn reachable(
    bounds: SavedWindowBounds,
    main: Option<Rc<dyn PlatformDisplay>>,
    cx: &App,
) -> SavedWindowBounds {
    match screens(main, cx) {
        Some((screens, fallback)) => bounds.reachable_on(&screens, fallback),
        None => bounds,
    }
}

/// The display to open a window at `bounds` on: gpui ignores bounds outside the one it is given.
/// `None` on Wayland, where the compositor places windows.
fn display_holding(bounds: Bounds<Pixels>, cx: &App) -> Option<DisplayId> {
    if cx.compositor_name() == "Wayland" {
        return None;
    }
    cx.displays()
        .iter()
        .find(|display| display.bounds().contains(&bounds.center()))
        .map(|display| display.id())
}

/// The screens floating windows can be on and the one to bring them back to. `None` on Wayland,
/// where the compositor places windows.
fn screens(
    main: Option<Rc<dyn PlatformDisplay>>,
    cx: &App,
) -> Option<(Vec<ScreenRect>, ScreenRect)> {
    if cx.compositor_name() == "Wayland" {
        return None;
    }
    let main = main.or_else(|| cx.primary_display());
    let rect = |display: &Rc<dyn PlatformDisplay>| ScreenRect::from_gpui(display.visible_bounds());
    let screens: Vec<_> = cx.displays().iter().map(rect).collect();
    let fallback = main
        .as_ref()
        .map(rect)
        .or_else(|| screens.first().copied())?;
    Some((screens, fallback))
}

/// Moves the bounds a window is about to open at whole onto the screen it is mostly on.
pub fn opened_on_screen(bounds: Bounds<Pixels>, cx: &App) -> Bounds<Pixels> {
    match screens(None, cx) {
        Some((screens, fallback)) => {
            whole_on_screens(ScreenRect::from_gpui(bounds), &screens, fallback).to_gpui()
        }
        None => bounds,
    }
}

/// Ensures a main window's initial bounds fit inside `available` so its title bar is never clipped off-screen.
pub fn clamp_window_to_available(
    desired: Bounds<Pixels>,
    available: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let min_w = px(240.0);
    let min_h = px(160.0);
    let width = desired
        .size
        .width
        .clamp(min_w, available.size.width.max(min_w));
    let height = desired
        .size
        .height
        .clamp(min_h, available.size.height.max(min_h));
    let max_x = (available.origin.x + available.size.width - width).max(available.origin.x);
    let max_y = (available.origin.y + available.size.height - height).max(available.origin.y);
    Bounds {
        origin: gpui::Point {
            x: desired.origin.x.clamp(available.origin.x, max_x),
            y: desired.origin.y.clamp(available.origin.y, max_y),
        },
        size: gpui::Size { width, height },
    }
}

#[cfg(test)]
mod tests {
    use gpui::{EventEmitter, FocusHandle, Focusable, TestAppContext, VisualTestContext};
    use gpui_component::dock::{BasePanel, Panel, PanelEvent};

    use super::*;
    use crate::panel::{DockPanelMeta, register_catalog_panels};

    #[test]
    fn a_growing_window_moves_only_as_far_as_its_screen_needs() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let screen = rect(0.0, 0.0, 1280.0, 752.0);
        let margins = Edges {
            top: px(31.0),
            right: px(8.0),
            bottom: px(8.0),
            left: px(8.0),
        };
        let grown = |before, content: (f32, f32)| {
            let origin = grown_origin(before, size(px(content.0), px(content.1)), margins, screen);
            (f32::from(origin.x), f32::from(origin.y))
        };
        let low = rect(252.0, 353.0, 760.0, 300.0);
        assert_eq!(grown(low, (760.0, 340.0)), (252.0, 353.0));
        assert_eq!(grown(low, (760.0, 484.0)), (252.0, 260.0));
        assert_eq!(grown(low, (760.0, 900.0)), (252.0, 31.0));
        let half_off = rect(1000.0, 500.0, 760.0, 300.0);
        assert_eq!(grown(half_off, (760.0, 400.0)), (1000.0, 400.0));
    }

    struct BlankView;

    impl Render for BlankView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct DockFixturePanel {
        name: &'static str,
        focus: FocusHandle,
    }

    impl EventEmitter<PanelEvent> for DockFixturePanel {}

    impl Focusable for DockFixturePanel {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for DockFixturePanel {
        fn panel_name(&self) -> &'static str {
            self.name
        }
    }

    impl Panel for DockFixturePanel {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.name
        }
    }

    impl Render for DockFixturePanel {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn count_more_options(vcx: &mut VisualTestContext) -> usize {
        vcx.simulate_accessibility_activation();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let json = vcx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("a11y tree captured");
        let tree: serde_json::Value = serde_json::from_str(&json).expect("a11y json");
        tree["nodes"]
            .as_object()
            .expect("a11y nodes")
            .values()
            .filter(|node| {
                node["aria"]["role"] == "Button" && node["aria"]["label"] == "More options"
            })
            .count()
    }

    #[gpui::test]
    async fn multi_group_floating_window_has_one_options_button_per_group_plus_window(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let mut host_slot = None;
        let mut entries_slot = None;
        let main_handle: AnyWindowHandle = cx
            .add_window(|window, cx| {
                let catalog = PanelCatalog::new();
                let mut entries = Vec::new();
                for name in ["Styles", "Template", "Search"] {
                    let entity = cx.new(|cx| DockFixturePanel {
                        name,
                        focus: cx.focus_handle(),
                    });
                    let entry = DockPanelEntry::new(DockPanelMeta::new(name, name), entity);
                    catalog.insert(entry.clone());
                    entries.push(entry);
                }
                register_catalog_panels(&catalog, |_, _, _, _| None, cx);
                let (dock_area, _) = crate::chrome::create_dock_area("main", None, window, cx);
                let host = cx.new(|_| {
                    FloatingHost::new(
                        window.window_handle(),
                        dock_area,
                        catalog,
                        FloatingWindowConfig::default(),
                    )
                });
                host_slot = Some(host);
                entries_slot = Some(entries);
                BlankView
            })
            .into();

        let host = host_slot.expect("host");
        let entries = entries_slot.expect("entries");
        let float_handle = cx
            .update(|cx| {
                let layout = DockLayout::h_split()
                    .child(
                        DockLayout::tabs()
                            .panel_view(entries[0].panel_view(), cx)
                            .panel_view(entries[1].panel_view(), cx)
                            .active_index(1),
                        None,
                    )
                    .child(
                        DockLayout::tabs().panel_view(entries[2].panel_view(), cx),
                        None,
                    );
                let panels = vec![
                    (entries[0].clone(), DockPlacement::Right),
                    (entries[1].clone(), DockPlacement::Right),
                    (entries[2].clone(), DockPlacement::Bottom),
                ];
                FloatingHost::open_floating_layout(
                    host.clone(),
                    layout,
                    panels,
                    SavedWindowBounds::default_floating(0),
                    cx,
                )
            })
            .await
            .expect("floating window opens");

        let mut float_vcx = VisualTestContext::from_window(float_handle, cx);
        float_vcx.simulate_resize(size(px(800.0), px(400.0)));
        assert_eq!(count_more_options(&mut float_vcx), 3);
        assert_eq!(
            cx.update(|cx| host.read(cx).floating_group_panels("Styles")),
            vec!["Styles", "Template", "Search"]
        );

        let dumped = cx.update(|cx| FloatingHost::dump_floating(&host, cx));
        assert_eq!(dumped.len(), 1);
        assert_eq!(dumped[0].panels.len(), 3);
        let restored = cx
            .update(|cx| FloatingHost::restore_floating(host.clone(), dumped, None, cx))
            .await
            .expect("restore floating");
        cx.run_until_parked();
        assert_eq!(restored, 1);
        let restored_handle = cx
            .update(|cx| host.read(cx).floating_window("Styles"))
            .expect("restored handle");
        let mut restored_vcx = VisualTestContext::from_window(restored_handle, cx);
        restored_vcx.simulate_resize(size(px(800.0), px(400.0)));
        assert_eq!(count_more_options(&mut restored_vcx), 3);

        cx.update(|cx| {
            host.update(cx, |host, cx| host.dock_back("Search", cx))
                .expect("dock back Search");
        });
        cx.run_until_parked();
        assert_eq!(count_more_options(&mut restored_vcx), 1);
        assert_eq!(restored_vcx.window_title().as_deref(), Some("Template"));
        cx.update(|cx| {
            host.update(cx, |host, cx| {
                host.catalog
                    .set_title("Template", "Template · song.ass".into());
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert_eq!(
            restored_vcx.window_title().as_deref(),
            Some("Template · song.ass")
        );

        cx.update(|cx| {
            let _ = main_handle.update(cx, |_, window, cx| {
                host.update(cx, |host, cx| {
                    host.pair_floating_panels("Styles", "Search", window, cx)
                        .expect("pair Search into Styles group")
                })
            });
        });
        cx.run_until_parked();
        assert_eq!(count_more_options(&mut restored_vcx), 1);
        assert_eq!(
            cx.update(|cx| host.read(cx).floating_group_panels("Styles")),
            vec!["Styles", "Template", "Search"]
        );

        cx.update(|cx| {
            host.update(cx, |host, cx| {
                host.dock_back("Styles", cx).expect("dock Styles");
                host.dock_back("Template", cx).expect("dock Template");
                host.dock_back("Search", cx).expect("dock Search");
            });
        });
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| host.read(cx).floating_count()), 0);
    }

    #[gpui::test]
    async fn floating_dock_panels_stay_cached_when_sibling_panel_notifies(cx: &mut TestAppContext) {
        use std::cell::Cell;

        struct CountingFloatingPanel {
            name: &'static str,
            focus: FocusHandle,
            renders: Rc<Cell<usize>>,
        }

        impl EventEmitter<PanelEvent> for CountingFloatingPanel {}

        impl Focusable for CountingFloatingPanel {
            fn focus_handle(&self, _cx: &App) -> FocusHandle {
                self.focus.clone()
            }
        }

        impl BasePanel for CountingFloatingPanel {
            fn panel_name(&self) -> &'static str {
                self.name
            }
        }

        impl Panel for CountingFloatingPanel {
            fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                self.name
            }
        }

        impl Render for CountingFloatingPanel {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                div().size_full()
            }
        }

        cx.update(crate::init);
        let a_renders = Rc::new(Cell::new(0usize));
        let b_renders = Rc::new(Cell::new(0usize));
        let mut host_slot = None;
        let mut a_slot = None;
        let mut entries_slot = None;

        cx.add_window(|window, cx| {
            let a = cx.new(|cx| CountingFloatingPanel {
                name: "FloatA",
                focus: cx.focus_handle(),
                renders: Rc::clone(&a_renders),
            });
            let b = cx.new(|cx| CountingFloatingPanel {
                name: "FloatB",
                focus: cx.focus_handle(),
                renders: Rc::clone(&b_renders),
            });
            let entry_a = DockPanelEntry::new(DockPanelMeta::new("FloatA", "FloatA"), a.clone());
            let entry_b = DockPanelEntry::new(DockPanelMeta::new("FloatB", "FloatB"), b);
            let catalog = PanelCatalog::new();
            catalog.insert(entry_a.clone());
            catalog.insert(entry_b.clone());
            register_catalog_panels(&catalog, |_, _, _, _| None, cx);
            let (dock_area, _) =
                crate::chrome::create_dock_area("main-float-cache", None, window, cx);
            let host = cx.new(|_| {
                FloatingHost::new(
                    window.window_handle(),
                    dock_area,
                    catalog,
                    FloatingWindowConfig::default(),
                )
            });
            host_slot = Some(host);
            a_slot = Some(a);
            entries_slot = Some((entry_a, entry_b));
            BlankView
        });

        let host = host_slot.expect("host");
        let panel_a = a_slot.expect("panel_a");
        let (entry_a, entry_b) = entries_slot.expect("entries");
        let float_handle = cx
            .update(|cx| {
                let layout = DockLayout::h_split()
                    .child(
                        DockLayout::tabs().panel_view(entry_a.panel_view(), cx),
                        None,
                    )
                    .child(
                        DockLayout::tabs().panel_view(entry_b.panel_view(), cx),
                        None,
                    );
                FloatingHost::open_floating_layout(
                    host,
                    layout,
                    vec![
                        (entry_a, DockPlacement::Left),
                        (entry_b, DockPlacement::Right),
                    ],
                    SavedWindowBounds::default_floating(0),
                    cx,
                )
            })
            .await
            .expect("floating window opens");

        let mut float_vcx = VisualTestContext::from_window(float_handle, cx);
        float_vcx.simulate_resize(size(px(700.0), px(400.0)));
        float_vcx.update(|window, cx| window.draw(cx).clear(cx));

        let initial_a = a_renders.get();
        let initial_b = b_renders.get();
        assert!(initial_a >= 1 && initial_b >= 1);

        float_vcx.update(|_, cx| panel_a.update(cx, |_, cx| cx.notify()));
        float_vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(a_renders.get(), initial_a + 1);
        assert_eq!(
            b_renders.get(),
            initial_b,
            "notifying floating sibling A must not re-render cached floating sibling B"
        );
    }
}
