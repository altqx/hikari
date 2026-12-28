use std::collections::HashMap;

use gpui::accesskit::Role;
use gpui::{
    App, AppContext as _, Bounds, ClickEvent, Context, DragMoveEvent, Empty, EventEmitter,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    div, point, prelude::FluentBuilder as _, px, transparent_black,
};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{ControlColours, busy_ring, control_scope, focus_as_tab, tab_focused};
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, TabId,
    ToolButtonState, WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, active_theme,
    colour_to_rgba, icon_tool_button, text_tooltip,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

/// One tab as the title-bar tab strip shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentTab {
    pub id: TabId,
    pub name: String,
    pub title: String,
    pub icon: Option<&'static str>,
    pub tooltip: Option<SharedString>,
    pub modified: bool,
    pub unsaved_step: Option<usize>,
    pub current: bool,
    pub reference: bool,
    pub loading: bool,
}

/// The AI changes waiting for review in one document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabReview {
    pub waiting: usize,
    /// How many of them each sub-agent made.
    pub by_child: Vec<(String, usize)>,
}

const NEW_TAB_GAP: f32 = 4.0;
const TAB_ACCENT_HEIGHT: f32 = 2.0;
const TAB_ACCENT_INSET_X: f32 = 8.0;
const TAB_DIVIDER_INSET_Y: f32 = 9.0;
const TAB_MODIFIED_DOT_SIZE: f32 = 7.0;
const TAB_HOVER_INSET_X: f32 = 3.0;
const TAB_HOVER_INSET_Y: f32 = 4.0;

fn tab_group(id: TabId) -> SharedString {
    match id {
        TabId::Document(id) => format!("document-tab-{}", id.0).into(),
        TabId::View(id) => format!("view-tab-{}", id.0).into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DocumentTabBarEvent {
    CloseRequested(TabId),
    /// A tab dragged off the strip was let go at `position` of the window, which may lie outside it.
    DroppedOutside {
        tab: TabId,
        position: Point<Pixels>,
    },
    MenuRequested {
        tab: Option<TabId>,
        first_visible: Option<TabId>,
        position: Point<Pixels>,
    },
}

struct DraggedTab(TabId);

/// Qt's `startDragDistance`: how far off the strip a dragged tab has left it.
const LEAVES_STRIP_AFTER: Pixels = px(10.0);

/// Where the tab at `from` belongs with the pointer `x` from the row's start. It passes a
/// neighbour only once it would end up under the pointer, so tabs of unlike widths don't flicker.
fn dragged_place(widths: &[f32], from: usize, x: f32) -> usize {
    let own = widths[from];
    let mut place = from;
    let mut start: f32 = widths[..from].iter().sum();
    while let Some(next) = widths.get(place + 1)
        && x >= start + next.max(own)
    {
        start += next;
        place += 1;
    }
    if place > from {
        return place;
    }
    while place > 0 && x < start.min(start - widths[place - 1] + own) {
        place -= 1;
        start -= widths[place];
    }
    place
}

fn dropped_place(widths: &[f32], x: f32) -> usize {
    let mut start = 0.0;
    let passed = widths.iter().take_while(|&&width| {
        let middle = start + width / 2.0;
        start += width;
        x >= middle
    });
    passed.count()
}

/// Qt's `DocumentTabBar`: the open tabs in the title row, with the current tab's accent line,
/// modified mark, AI-review badge, close button and the new-tab button. Hidden while Home shows.
pub struct DocumentTabBar {
    window: WindowId,
    scroll: ScrollHandle,
    drawn: Vec<TabId>,
    dragged: Option<(TabId, WeakEntity<Empty>)>,
    hovered_tab: Option<TabId>,
    shown_tab: Option<TabId>,
    focus: HashMap<TabId, FocusHandle>,
    reviews: HashMap<DocumentId, TabReview>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DocumentTabBarEvent> for DocumentTabBar {}

impl DocumentTabBar {
    pub fn new(window: WindowId, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(
                cx.subscribe(&ws, |this, ws, change: &WorkspaceChanged, cx| {
                    let ws = ws.read(cx);
                    let shown = ws.current_tab(this.window);
                    let document = match change {
                        WorkspaceChanged::Activated(id) => *id,
                        WorkspaceChanged::Opened(id) => Some(*id),
                        _ => None,
                    };
                    let came_forward =
                        document.is_some_and(|id| ws.window_of(id) == Some(this.window));
                    if std::mem::replace(&mut this.shown_tab, shown) != shown || came_forward {
                        this.keep_current_in_view(cx);
                    }
                    cx.notify();
                }),
            );
            subscriptions.push(cx.observe(&ws, |_, _, cx| cx.notify()));
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            window,
            scroll: ScrollHandle::new(),
            drawn: Vec::new(),
            dragged: None,
            hovered_tab: None,
            shown_tab: None,
            focus: HashMap::new(),
            reviews: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn tabs(window: WindowId, cx: &App) -> Vec<DocumentTab> {
        let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
            return Vec::new();
        };
        let ws = ws.0.read(cx);
        let current = ws.current_tab(window);
        ws.tabs_in(window)
            .filter_map(|id| {
                let mut tab = match id {
                    TabId::Document(document) => Self::document_tab(document, ws, cx)?,
                    TabId::View(view) => {
                        let state = ws.view_state(view)?;
                        DocumentTab {
                            id,
                            name: state.title.to_string(),
                            title: state.title.to_string(),
                            icon: Some(state.icon),
                            tooltip: state.tooltip.clone(),
                            modified: state.changed,
                            unsaved_step: None,
                            current: false,
                            reference: false,
                            loading: false,
                        }
                    }
                };
                tab.current = current == Some(id);
                Some(tab)
            })
            .collect()
    }

    fn document_tab(id: DocumentId, ws: &WorkspaceEntity, cx: &App) -> Option<DocumentTab> {
        let text = ws.tab_text(id, cx)?;
        Some(DocumentTab {
            id: id.into(),
            name: text.name,
            title: ws.tab_name(id, cx)?,
            icon: None,
            tooltip: None,
            modified: text.unsaved_step.is_some(),
            unsaved_step: text.unsaved_step,
            current: false,
            reference: ws.reference() == Some(id),
            loading: ws.is_loading(id),
        })
    }

    /// Whether `window` shows the strip: Qt hides it while the window shows Home, which is whenever it has no tab.
    pub fn shown(window: WindowId, cx: &App) -> bool {
        cx.try_global::<WorkspaceHandle>()
            .is_some_and(|ws| ws.0.read(cx).tabs_in(window).next().is_some())
    }

    /// The width that shows the current tab whole beside the new-tab button, as last drawn.
    pub fn minimum_width(&self, cx: &App) -> Pixels {
        let tabs = Self::tabs(self.window, cx);
        let drawn = |index| {
            self.scroll
                .bounds_for_item(index)
                .map_or(px(0.0), |bounds| bounds.size.width)
        };
        let current = tabs.iter().position(|tab| tab.current).map(drawn);
        current.unwrap_or_default() + px(NEW_TAB_GAP) + drawn(tabs.len())
    }

    fn keep_current_in_view(&self, cx: &App) {
        if let Some(index) = Self::tabs(self.window, cx).iter().position(|t| t.current) {
            self.scroll.scroll_to_item(index);
        }
    }

    /// Where `tab` was last drawn in the window.
    pub fn tab_bounds(&self, tab: TabId) -> Option<Bounds<Pixels>> {
        let index = self.drawn.iter().position(|&drawn| drawn == tab)?;
        let mut bounds = self.scroll.bounds_for_item(index)?;
        bounds.origin.x += self.scroll.offset().x;
        Some(bounds)
    }

    /// The AI changes waiting for review, by document; documents without any can be left out.
    pub fn set_reviews(&mut self, reviews: HashMap<DocumentId, TabReview>, cx: &mut Context<Self>) {
        if self.reviews != reviews {
            self.reviews = reviews;
            cx.notify();
        }
    }

    /// The drawn tabs' widths in order, and how far `x` is from the start of the first one.
    fn drawn_row(&self, x: Pixels, rtl: bool) -> Option<(Vec<f32>, f32)> {
        let scrolled = self.scroll.offset().x;
        let first = self.scroll.bounds_for_item(0)?;
        let from_start = if rtl {
            first.right() + scrolled - x
        } else {
            x - first.left() - scrolled
        };
        let widths = (0..self.drawn.len())
            .map(|index| {
                self.scroll
                    .bounds_for_item(index)
                    .map(|b| f32::from(b.size.width))
            })
            .collect::<Option<_>>()?;
        Some((widths, f32::from(from_start)))
    }

    fn first_visible(&self, rtl: bool) -> Option<TabId> {
        let row = self.scroll.bounds();
        let (widths, hidden) = self.drawn_row(if rtl { row.right() } else { row.left() }, rtl)?;
        let mut end = 0.0_f32;
        let index = widths.iter().position(|width| {
            end += width;
            end > hidden
        });
        self.drawn.get(index.unwrap_or(0)).copied()
    }

    fn drag_over(&mut self, event: &DragMoveEvent<DraggedTab>, cx: &mut Context<Self>) {
        let at = event.event.position;
        if !event.bounds.contains(&at) {
            return;
        }
        let DraggedTab(id) = *event.drag(cx);
        let rtl = cx.global::<I18nHandle>().0.read(cx).right_to_left();
        let Some(from) = self.drawn.iter().position(|&drawn| drawn == id) else {
            return;
        };
        let Some((widths, x)) = self.drawn_row(at.x, rtl) else {
            return;
        };
        let place = dragged_place(&widths, from, x);
        let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
            return;
        };
        if place != from {
            ws.update(cx, |ws, cx| {
                if let Some(window) = ws.tab_window(id) {
                    ws.move_tab(id, window, place, cx);
                }
            });
        }
    }

    fn drag_released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((tab, drag)) = self.dragged.take() else {
            return;
        };
        let strip = self.scroll.bounds().dilate(LEAVES_STRIP_AFTER);
        if drag.upgrade().is_some() && !strip.contains(&position) {
            cx.emit(DocumentTabBarEvent::DroppedOutside { tab, position });
        }
    }

    /// The place a tab dropped at `at` in the window takes, or `None` off the strip.
    pub fn drop_index(&self, at: Point<Pixels>, cx: &App) -> Option<usize> {
        if !self.scroll.bounds().contains(&at) {
            return None;
        }
        let rtl = cx.global::<I18nHandle>().0.read(cx).right_to_left();
        let (widths, x) = self.drawn_row(at.x, rtl).unwrap_or_default();
        Some(dropped_place(&widths, x))
    }

    fn request_menu(&self, tab: Option<TabId>, position: Point<Pixels>, cx: &mut Context<Self>) {
        let rtl = cx.global::<I18nHandle>().0.read(cx).right_to_left();
        cx.emit(DocumentTabBarEvent::MenuRequested {
            tab,
            first_visible: self.first_visible(rtl),
            position,
        });
    }

    fn on_tab_key(
        &mut self,
        id: TabId,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.drawn.iter().position(|&drawn| drawn == id) else {
            return;
        };
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() {
            return;
        }
        let rtl = cx.global::<I18nHandle>().0.read(cx).right_to_left();
        match stroke.key.as_str() {
            "left" | "right" => {
                let next = if (stroke.key == "right") != rtl {
                    index.checked_add(1)
                } else {
                    index.checked_sub(1)
                };
                let focus = next
                    .and_then(|next| self.drawn.get(next))
                    .and_then(|next| self.focus.get(next));
                if let (Some(focus), Some(next)) = (focus, next) {
                    self.scroll.scroll_to_item(next);
                    focus_as_tab(focus, window, cx);
                    cx.notify();
                }
            }
            "space" => Self::select(id, cx),
            "menu" => {
                if let Some(tab) = self.tab_bounds(id) {
                    let start = if rtl { tab.right() } else { tab.left() };
                    self.request_menu(Some(id), point(start, tab.bottom()), cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Keeps one focus handle per open tab; focus on a tab that closed goes to the current one.
    fn sync_focus(&mut self, tabs: &[DocumentTab], window: &mut Window, cx: &mut Context<Self>) {
        let mut lost_focus = false;
        self.focus.retain(|id, focus| {
            let open = tabs.iter().any(|tab| tab.id == *id);
            lost_focus |= !open && focus.is_focused(window);
            open
        });
        for tab in tabs {
            let focus = self
                .focus
                .remove(&tab.id)
                .unwrap_or_else(|| cx.focus_handle());
            self.focus.insert(tab.id, focus.tab_stop(tab.current));
        }
        if lost_focus {
            let current = tabs
                .iter()
                .find(|tab| tab.current)
                .and_then(|tab| self.focus.get(&tab.id))
                .cloned();
            window.defer(cx, move |window, cx| match current {
                Some(focus) => focus_as_tab(&focus, window, cx),
                None => window.blur(cx),
            });
        }
    }

    fn select(id: TabId, cx: &mut App) {
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            ws.update(cx, |ws, cx| ws.select_tab(id, cx));
        }
    }

    fn review_text(review: &TabReview, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("count", review.waiting as i64);
        cx.global::<I18nHandle>()
            .0
            .read(cx)
            .format("review-ai-change-s-to-review", &args)
    }

    fn tip_text(tab: &DocumentTab, review: &TabReview, cx: &App) -> String {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let first = tab.tooltip.as_ref().map(ToString::to_string);
        let mut lines = vec![first.unwrap_or_else(|| tab.title.clone())];
        if let Some(step) = tab.unsaved_step {
            let mut args = FluentArgs::new();
            args.set("arg1", step.to_string());
            lines.push(i18n.format("tabs-modified-history-step", &args));
        } else if tab.modified {
            lines.push(i18n.get("tabs-modified").into_owned());
        }
        if tab.loading {
            lines.push(i18n.get("documents-loading").into_owned());
        }
        if review.waiting > 0 {
            lines.push(Self::review_text(review, cx));
            if !review.by_child.is_empty() {
                let children: Vec<String> = review
                    .by_child
                    .iter()
                    .map(|(name, count)| format!("{name}: {count}"))
                    .collect();
                let mut args = FluentArgs::new();
                args.set("arg1", children.join(", "));
                lines.push(i18n.format("review-sub-agents", &args));
            }
        }
        lines.join("\n")
    }

    fn state_text(tab: &DocumentTab, cx: &App) -> String {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        [
            (tab.modified, "tabs-modified"),
            (tab.reference, "tabs-protected-reference"),
            (tab.loading, "documents-loading"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, text)| i18n.get(text).into_owned())
        .collect::<Vec<_>>()
        .join(", ")
    }

    fn render_tab(
        &self,
        index: usize,
        tab: &DocumentTab,
        show_divider: bool,
        window_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let high_contrast = theme.theme_type.is_high_contrast();
        let rtl = cx.global::<I18nHandle>().0.read(cx).right_to_left();
        let ink = if !window_active {
            roles.disabled()
        } else if tab.current {
            roles.text()
        } else {
            roles.muted()
        };
        let hover = colour_to_rgba(roles.hover());
        let pressed = colour_to_rgba(roles.pressed());
        let id = tab.id;
        let group = tab_group(id);
        let close_label = {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            let mut args = FluentArgs::new();
            args.set("arg1", tab.title.clone());
            i18n.format("tabs-close-e51898a3", &args)
        };
        let review = id
            .document()
            .and_then(|document| self.reviews.get(&document))
            .cloned()
            .unwrap_or_default();
        let tip = Self::tip_text(tab, &review, cx);
        let state_text = Self::state_text(tab, cx);
        let focus = self.focus[&id].clone();
        let focus_frame = tab_focused(&focus, window, cx);
        let review_badge = (review.waiting > 0).then(|| {
            let (fill, border, badge_ink, icon_ink, icon_accent) = if tab.current {
                (
                    roles.accent(),
                    roles.accent(),
                    roles.on_accent(),
                    roles.on_accent(),
                    roles.on_accent(),
                )
            } else {
                let border = if high_contrast {
                    roles.accent()
                } else {
                    roles.accent().with_alpha(0x66)
                };
                (
                    theme.tint_fill(roles.accent(), 0.14),
                    border,
                    roles.text(),
                    roles.text(),
                    roles.accent(),
                )
            };
            div()
                .id("review")
                .role(Role::Label)
                .aria_label(Self::review_text(&review, cx))
                .flex()
                .flex_row_for(LayoutDirection::from_rtl(rtl))
                .items_center()
                .gap(px(3.0))
                .px(px(5.0))
                .py(px(1.0))
                .rounded_full()
                .border_1()
                .border_color(colour_to_rgba(border))
                .bg(colour_to_rgba(fill))
                .children(icon("review-keep", 12.0, icon_ink, icon_accent, window, cx))
                .child(
                    div()
                        .text_size(hikari_shell::type_role_size(11.0, cx))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(colour_to_rgba(badge_ink))
                        .child(review.waiting.to_string()),
                )
        });
        let slot_size = px(ThemeMetrics::SMALL_CONTROL_HEIGHT);
        let close = icon_tool_button(
            ("document-tab-close", index),
            "tab-close",
            ToolButtonState {
                enabled: true,
                ..Default::default()
            },
            window,
            cx,
        )
        .size(slot_size)
        .role(Role::Button)
        .aria_label(close_label.clone())
        .tooltip(text_tooltip(close_label))
        .on_mouse_down(MouseButton::Left, keep_focus_and_window)
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.stop_propagation();
            cx.emit(DocumentTabBarEvent::CloseRequested(id));
        }))
        .when(!tab.current || tab.modified, |d| {
            d.opacity(0.0)
                .group_hover(group.clone(), |s| s.opacity(1.0))
        });
        let trailing = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(slot_size)
            .when(tab.modified, |d| {
                let dot_colour = if window_active {
                    roles.accent()
                } else {
                    roles.disabled()
                };
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .group_hover(group.clone(), |s| s.opacity(0.0))
                        .child(
                            div()
                                .size(px(TAB_MODIFIED_DOT_SIZE))
                                .rounded_full()
                                .bg(colour_to_rgba(dot_colour)),
                        ),
                )
            })
            .child(close);

        div()
            .id(match id {
                TabId::Document(id) => ("document-tab", id.0),
                TabId::View(id) => ("view-tab", id.0),
            })
            .group(group.clone())
            .role(Role::Tab)
            .aria_label(tab.title.clone())
            .aria_selected(tab.current)
            .aria_position_in_set(index)
            .when(!state_text.is_empty(), |d| d.aria_description(state_text))
            .track_focus(&focus)
            .relative()
            .flex()
            .flex_row_for(LayoutDirection::from_rtl(rtl))
            .flex_none()
            .items_center()
            .h_full()
            .pl(px(if rtl { 6.0 } else { 12.0 }))
            .pr(px(if rtl { 12.0 } else { 6.0 }))
            .gap(px(6.0))
            .text_color(colour_to_rgba(ink))
            .border_t_1()
            .border_l_1()
            .border_r_1()
            .border_color(if tab.current {
                colour_to_rgba(roles.line())
            } else {
                transparent_black().into()
            })
            .when(tab.current, |d| {
                d.font_weight(FontWeight::MEDIUM)
                    .rounded_t(px(ThemeMetrics::POPUP_RADIUS))
                    .bg(colour_to_rgba(roles.panel()))
                    .child(
                        div()
                            .absolute()
                            .top(px(1.0))
                            .left(px(TAB_ACCENT_INSET_X))
                            .right(px(TAB_ACCENT_INSET_X))
                            .h(px(TAB_ACCENT_HEIGHT))
                            .rounded_full()
                            .bg(colour_to_rgba(if window_active {
                                roles.accent()
                            } else {
                                roles.disabled()
                            })),
                    )
            })
            .when(!tab.current, |d| {
                let line = colour_to_rgba(roles.line());
                d.when(window_active, |d| {
                    let active_ink = colour_to_rgba(roles.text());
                    d.hover(move |s| s.text_color(active_ink))
                })
                .child(
                    div()
                        .id(("document-tab-hover", index))
                        .absolute()
                        .left(px(TAB_HOVER_INSET_X))
                        .right(px(TAB_HOVER_INSET_X))
                        .top(px(TAB_HOVER_INSET_Y))
                        .bottom(px(TAB_HOVER_INSET_Y))
                        .rounded(px(ThemeMetrics::POPUP_RADIUS))
                        .group_hover(group.clone(), move |s| {
                            let s = s.bg(hover);
                            if high_contrast {
                                s.border_1().border_color(line)
                            } else {
                                s
                            }
                        })
                        .group_active(group.clone(), move |s| s.bg(pressed)),
                )
            })
            .when(show_divider, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(TAB_DIVIDER_INSET_Y))
                        .bottom(px(TAB_DIVIDER_INSET_Y))
                        .when(rtl, |d| d.left_0())
                        .when(!rtl, |d| d.right_0())
                        .w(px(1.0))
                        .rounded_full()
                        .bg(colour_to_rgba(roles.line()))
                        .group_hover(group.clone(), |s| s.opacity(0.0)),
                )
            })
            .when(focus_frame, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .border_1()
                        .border_color(colour_to_rgba(roles.focus())),
                )
            })
            .children(
                tab.icon
                    .and_then(|role| icon(role, 16.0, ink, ink, window, cx)),
            )
            .when(tab.loading, |d| {
                let ring = ("document-tab-loading", index);
                d.child(busy_ring(ring, 16.0, &ControlColours::active(cx)))
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(tab.name.clone())),
            )
            .children(review_badge)
            .child(trailing)
            .tooltip(text_tooltip(tip))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let next = if *hovered {
                    Some(id)
                } else if this.hovered_tab == Some(id) {
                    None
                } else {
                    return;
                };
                if this.hovered_tab != next {
                    this.hovered_tab = next;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.on_tab_key(id, event, window, cx);
            }))
            .on_mouse_down(MouseButton::Left, keep_focus_and_window)
            .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                if !matches!(event, ClickEvent::Keyboard(_)) {
                    Self::select(id, cx);
                }
            }))
            .on_drag(DraggedTab(id), {
                let bar = cx.weak_entity();
                move |&DraggedTab(id), _, _, cx| {
                    Self::select(id, cx);
                    let drag = cx.new(|_| Empty);
                    let dragged = Some((id, drag.downgrade()));
                    bar.update(cx, |bar, _| bar.dragged = dragged).ok();
                    drag
                }
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.request_menu(Some(id), event.position, cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, |_, window, _| window.prevent_default())
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |_, _: &MouseUpEvent, _, cx| {
                    cx.emit(DocumentTabBarEvent::CloseRequested(id));
                }),
            )
    }
}

/// A press on a tab neither takes the keyboard focus nor starts moving the window.
fn keep_focus_and_window(_: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    window.prevent_default();
    cx.stop_propagation();
}

impl Render for DocumentTabBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = Self::tabs(self.window, cx);
        self.sync_focus(&tabs, window, cx);
        self.drawn = tabs.iter().map(|tab| tab.id).collect();
        if let Some(hovered) = self.hovered_tab
            && !self.drawn.contains(&hovered)
        {
            self.hovered_tab = None;
        }
        if tabs.is_empty() {
            return div()
                .id("document-tab-bar")
                .size_full()
                .track_scroll(&self.scroll);
        }
        let list_label = cx
            .global::<I18nHandle>()
            .0
            .read(cx)
            .get("tabs-open-documents")
            .into_owned();
        let dir = cx.global::<I18nHandle>().0.read(cx).direction();
        let window_active = window.is_window_active();
        let new_tab_label = cx
            .global::<I18nHandle>()
            .0
            .read(cx)
            .get("tabs-open-new-tab")
            .into_owned();
        let rendered: Vec<_> = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let show_divider = !tab.current
                    && tabs.get(index + 1).is_some_and(|next| {
                        !next.current
                            && self.hovered_tab != Some(tab.id)
                            && self.hovered_tab != Some(next.id)
                    });
                self.render_tab(index, tab, show_divider, window_active, window, cx)
            })
            .collect();
        let new_tab = icon_tool_button(
            "document-tab-new",
            "tab-new",
            ToolButtonState {
                enabled: true,
                ..Default::default()
            },
            window,
            cx,
        )
        .when(dir.is_rtl(), |d| d.mr(px(NEW_TAB_GAP)))
        .when(!dir.is_rtl(), |d| d.ml(px(NEW_TAB_GAP)))
        .role(Role::Button)
        .aria_label(new_tab_label.clone())
        .tooltip(text_tooltip(new_tab_label))
        .on_mouse_down(MouseButton::Left, keep_focus_and_window)
        .on_click(|_, window, cx| {
            let _ =
                CommandRegistry::dispatch_global("GLOBAL_ADD_PAGE", &Value::Null, Some(window), cx);
        });
        control_scope(div().id("document-tab-bar"))
            .role(Role::TabList)
            .aria_label(list_label)
            .aria_size_of_set(tabs.len())
            .size_full()
            .min_w_0()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .overflow_x_scroll()
            .track_scroll(&self.scroll)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.request_menu(None, event.position, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.drag_released(event.position, cx);
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    this.drag_over(event, cx);
                }),
            )
            .children(rendered)
            .child(new_tab)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Modifiers, TestAppContext, size};
    use hikari_document::DocumentSession;
    use hikari_i18n::I18n;
    use hikari_shell::{I18nEntity, ensure_theme_initialized};

    use super::*;

    #[test]
    fn a_dragged_tab_stays_put_once_it_has_moved() {
        let widths = [60.0, 200.0, 90.0, 90.0];
        for from in 0..widths.len() {
            for x in 0..440 {
                let x = x as f32;
                let place = dragged_place(&widths, from, x);
                let mut moved = widths.to_vec();
                let own = moved.remove(from);
                moved.insert(place, own);
                assert_eq!(dragged_place(&moved, place, x), place, "from {from} at {x}");
            }
        }
        let dropped = [-5.0, 29.0, 30.0, 1000.0].map(|x| dropped_place(&widths, x));
        assert_eq!(dropped, [0, 0, 1, widths.len()]);
        assert_eq!(dragged_place(&widths, 0, 199.0), 0);
        assert_eq!(dragged_place(&widths, 0, 200.0), 1);
        assert_eq!(dragged_place(&widths, 0, 430.0), 3);
        assert_eq!(dragged_place(&widths, 1, 59.0), 0);
        assert_eq!(dragged_place(&widths, 3, 10.0), 0);
    }

    #[gpui::test]
    fn closing_an_inactive_tab_emits_close_without_activating_it(cx: &mut TestAppContext) {
        let window_id = WindowId(0);
        let events: Rc<RefCell<Vec<DocumentTabBarEvent>>> = Rc::default();
        let (ws, first, second, third) = cx.update(|cx| {
            ensure_theme_initialized(cx);
            let i18n = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(i18n));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            let (first, second, third) = ws.update(cx, |ws, cx| {
                let first = ws.create_new_in(window_id, cx);
                ws.set_title(first, "first-document.ass", cx);
                let second = ws.create_unsaved_in(
                    window_id,
                    DocumentSession::new_empty_ass().document().clone(),
                    cx,
                );
                ws.set_title(second, "second-modified.ass", cx);
                let third = ws.create_new_in(window_id, cx);
                ws.set_title(third, "third-active.ass", cx);
                (first, second, third)
            });
            (
                ws,
                TabId::Document(first),
                TabId::Document(second),
                TabId::Document(third),
            )
        });

        let (bar, vcx) = cx.add_window_view(|_, cx| DocumentTabBar::new(window_id, cx));
        let events_for_sub = Rc::clone(&events);
        vcx.update(|_, cx| {
            cx.subscribe(&bar, move |_, event: &DocumentTabBarEvent, _| {
                events_for_sub.borrow_mut().push(*event);
            })
            .detach();
        });
        vcx.simulate_resize(size(px(800.0), px(ThemeMetrics::TITLE_BAR_HEIGHT)));
        vcx.run_until_parked();

        let (first_bounds, second_bounds) = vcx.read(|cx| {
            let view = bar.read(cx);
            (
                view.tab_bounds(first).expect("first tab bounds"),
                view.tab_bounds(second).expect("second tab bounds"),
            )
        });

        let close_center = |bounds: Bounds<Pixels>| {
            point(
                bounds.right() - px(1.0 + 6.0 + ThemeMetrics::SMALL_CONTROL_HEIGHT / 2.0),
                bounds.center().y,
            )
        };

        let first_close = close_center(first_bounds);
        vcx.simulate_mouse_move(first_close, None, Modifiers::default());
        vcx.run_until_parked();
        vcx.simulate_click(first_close, Modifiers::default());
        vcx.run_until_parked();

        assert_eq!(
            *events.borrow(),
            vec![DocumentTabBarEvent::CloseRequested(first)]
        );
        assert_eq!(
            vcx.read(|cx| ws.read(cx).current_tab(window_id)),
            Some(third)
        );

        let second_close = close_center(second_bounds);
        vcx.simulate_mouse_move(second_close, None, Modifiers::default());
        vcx.run_until_parked();
        vcx.simulate_click(second_close, Modifiers::default());
        vcx.run_until_parked();

        assert_eq!(
            *events.borrow(),
            vec![
                DocumentTabBarEvent::CloseRequested(first),
                DocumentTabBarEvent::CloseRequested(second),
            ]
        );
        assert_eq!(
            vcx.read(|cx| ws.read(cx).current_tab(window_id)),
            Some(third)
        );

        let second_state = vcx.read(|cx| {
            let tabs = DocumentTabBar::tabs(window_id, cx);
            let tab = tabs.iter().find(|t| t.id == second).expect("second tab");
            (tab.modified, DocumentTabBar::state_text(tab, cx))
        });
        assert!(second_state.0);
        assert!(!second_state.1.is_empty());

        let first_label = point(first_bounds.left() + px(24.0), first_bounds.center().y);
        vcx.simulate_click(first_label, Modifiers::default());
        vcx.run_until_parked();

        assert_eq!(
            vcx.read(|cx| ws.read(cx).current_tab(window_id)),
            Some(first)
        );
        assert_eq!(events.borrow().len(), 2);
    }
}
