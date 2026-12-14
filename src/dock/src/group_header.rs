use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Font, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextRun, Window, accesskit, canvas, div, font,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::dock::{AnyDrag, BasePanelView, DragPanel, PanelHandle, TabGroupContext};
use hikari_theme::{HikariTheme, IconBridge};

use crate::chrome::DockPalette;
use crate::header::{
    DOCK_HEADER_HEIGHT, DOCK_MENU_BUTTON_SIZE, DOCK_MENU_INSET, DockToolbarRoom, HeaderMode,
    MenuTrigger, PanelHeaderDescriptor, TabMeasurement, ToolbarSpec, compute_group_header_layout,
};

pub(crate) const HEADER_FONT_SIZE: f32 = 12.0;
pub(crate) const TITLE_X: f32 = 12.0;
const TAB_LABEL_X: f32 = 10.0;
const UNDERLINE: f32 = 2.0;
const MENU_ICON: f32 = 16.0;

pub(crate) type MenuRequester =
    Rc<dyn Fn(String, MenuTrigger, Point<Pixels>, Option<Bounds<Pixels>>, &mut Window, &mut App)>;

#[derive(Default)]
pub(crate) struct HeaderState {
    pub(crate) menu_requester: RefCell<Option<MenuRequester>>,
    pub(crate) descriptors: RefCell<HashMap<String, PanelHeaderDescriptor>>,
    pub(crate) rtl: Cell<bool>,
    bounds: RefCell<HashMap<u64, Bounds<Pixels>>>,
    suffix_widths: RefCell<HashMap<(u64, String), f32>>,
}

struct DragTitle {
    title: SharedString,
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
            .text_size(px(HEADER_FONT_SIZE))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.text)
            .child(self.title.clone())
    }
}

fn ui_font(weight: FontWeight) -> Font {
    Font {
        weight,
        ..font(".SystemUIFont")
    }
}

fn label_width(text: &str, weight: FontWeight, window: &mut Window) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let run = TextRun {
        len: text.len(),
        font: ui_font(weight),
        ..Default::default()
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(HEADER_FONT_SIZE),
        &[run],
        None,
    );
    f32::from(line.width).ceil()
}

pub(crate) struct HeaderTab {
    pub(crate) name: String,
    pub(crate) title: SharedString,
}

pub(crate) fn render_group_header(
    group: &TabGroupContext,
    tabs: Vec<HeaderTab>,
    state: &Rc<HeaderState>,
    more_options: SharedString,
    open_menu: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = DockPalette::from_app(cx);
    let node = group.node().as_u64();
    let active_ix = group.active_ix().min(tabs.len().saturating_sub(1));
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
                label_width(&tab.title, FontWeight::SEMIBOLD, window),
            )
        })
        .collect();
    let active_name = tabs
        .get(active_ix)
        .map(|t| t.name.clone())
        .unwrap_or_default();
    let suffix_key = (node, active_name.clone());
    let mut descriptor = state
        .descriptors
        .borrow()
        .get(&active_name)
        .cloned()
        .unwrap_or_default();
    if descriptor.toolbar.is_none()
        && let Some(&measured) = state.suffix_widths.borrow().get(&suffix_key)
    {
        descriptor.toolbar = Some(ToolbarSpec::new(active_name.clone(), measured));
    }
    let layout = compute_group_header_layout(&measurements, active_ix, &descriptor, width);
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
                window.refresh();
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
    let menu_button = {
        let requester = requester.clone();
        let name = active_name.clone();
        let expanded = open_menu.as_deref() == Some(active_name.as_str());
        let inset = (DOCK_HEADER_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0;
        let button_bounds = Bounds::new(
            point(
                header_bounds.origin.x + px(menu_x),
                header_bounds.origin.y + px(inset),
            ),
            size(px(DOCK_MENU_BUTTON_SIZE), px(DOCK_MENU_BUTTON_SIZE)),
        );
        div()
            .id(("hikari-dock-menu", node))
            .role(accesskit::Role::Button)
            .aria_label(more_options)
            .aria_expanded(expanded)
            .absolute()
            .top(px((DOCK_HEADER_HEIGHT - DOCK_MENU_BUTTON_SIZE) / 2.0))
            .left(px(menu_x))
            .size(px(DOCK_MENU_BUTTON_SIZE))
            .flex()
            .items_center()
            .justify_center()
            .rounded(palette.radius)
            .hover(|s| s.bg(palette.hover))
            .children(menu_icon)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                if let Some(request) = requester.as_ref() {
                    let anchor = event.position();
                    request(
                        name.clone(),
                        MenuTrigger::MenuButtonClick,
                        anchor,
                        Some(button_bounds),
                        window,
                        cx,
                    );
                }
            })
    };

    let draggable = group.is_draggable();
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
        let requester = requester.clone();
        let names: Vec<(String, f32, f32)> = layout
            .tabs
            .iter()
            .map(|t| (t.panel_name.clone(), t.x, t.width))
            .collect();
        let mode = layout.mode;
        let fallback = active_name.clone();
        let group_for_select = group.clone();
        header = header.on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            let Some(request) = requester.as_ref() else {
                return;
            };
            let target = match mode {
                HeaderMode::Title => fallback.clone(),
                HeaderMode::Tab => {
                    let local_x = f32::from(event.position.x) - origin_x;
                    names
                        .iter()
                        .position(|(_, x, w)| local_x >= *x && local_x < x + w)
                        .map(|ix| {
                            group_for_select.select_tab(ix, window, cx);
                            names[ix].0.clone()
                        })
                        .unwrap_or_else(|| fallback.clone())
                }
            };
            request(
                target,
                MenuTrigger::HeaderRightClick,
                event.position,
                None,
                window,
                cx,
            );
        });
    }

    if droppable {
        let group_for_drop = group.clone();
        let group_for_item = group.clone();
        header = header
            .drag_over::<DragPanel>(move |s, _, _, _| s.bg(palette.drop_fill))
            .on_drop(move |drag: &DragPanel, window, cx| {
                group_for_drop.drop_panel(drag.clone(), None, true, window, cx);
            })
            .drag_over::<AnyDrag>(move |s, _, _, _| s.bg(palette.drop_fill))
            .on_drop(move |item: &AnyDrag, window, cx| {
                group_for_item.drop_item(item.clone(), None, window, cx);
            });
    }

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
                .text_size(px(HEADER_FONT_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text)
                .child(title.clone());
            if draggable && let Some(drag) = group.drag_panel(active_ix, cx) {
                title_el = title_el.on_drag(drag, move |drag, offset, _, cx| {
                    drag.set_drag_offset(offset);
                    drag.set_preview_size(size(px(96.0), px(DOCK_HEADER_HEIGHT)));
                    let title = title.clone();
                    cx.new(|_| DragTitle { title })
                });
            }
            header = header.child(title_el);
        }
        HeaderMode::Tab => {
            if let Some(active) = tabs.get(active_ix) {
                header = header
                    .role(accesskit::Role::TabList)
                    .aria_label(active.title.clone());
            }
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
                    .aria_size_of_set(tab_count)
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
                            .text_size(px(HEADER_FONT_SIZE))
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
                let group_for_click = group.clone();
                tab_el = tab_el.on_click(move |_, window, cx| {
                    group_for_click.select_tab(ix, window, cx);
                });
                if draggable && let Some(drag) = group.drag_panel(ix, cx) {
                    tab_el = tab_el.on_drag(drag, move |drag, offset, _, cx| {
                        drag.set_drag_offset(offset);
                        drag.set_preview_size(size(px(96.0), px(DOCK_HEADER_HEIGHT)));
                        let title = title.clone();
                        cx.new(|_| DragTitle { title })
                    });
                }
                if droppable {
                    let group_for_drop = group.clone();
                    tab_el = tab_el
                        .drag_over::<DragPanel>(move |s, _, _, _| {
                            s.border_l(px(2.0)).border_color(palette.accent)
                        })
                        .on_drop(move |drag: &DragPanel, window, cx| {
                            cx.stop_propagation();
                            group_for_drop.drop_panel(drag.clone(), Some(ix), true, window, cx);
                        });
                }
                header = header.child(tab_el);
            }
        }
    }

    let toolbar_slot = suffix.map(|suffix| {
        let state = state.clone();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let measured = f32::from(bounds.size.width).ceil();
                let mut widths = state.suffix_widths.borrow_mut();
                if widths
                    .get(&suffix_key)
                    .is_none_or(|old| (old - measured).abs() > 0.5)
                {
                    widths.insert(suffix_key.clone(), measured);
                    window.refresh();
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
    cx: &App,
) -> Vec<HeaderTab> {
    panels
        .iter()
        .map(|panel| HeaderTab {
            name: panel.panel_name(cx).to_owned(),
            title: title(panel, cx),
        })
        .collect()
}
