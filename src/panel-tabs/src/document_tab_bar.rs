use gpui::{
    App, Context, EventEmitter, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    ToolButtonState, WorkspaceChanged, WorkspaceHandle, active_theme, colour_to_rgba,
    icon_tool_button, text_tooltip,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

/// One open document as the title-bar tab strip shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentTab {
    pub id: DocumentId,
    pub name: String,
    pub history_step: Option<String>,
    pub tip: String,
    pub current: bool,
    pub review: usize,
}

const NEW_TAB_GAP: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DocumentTabBarEvent {
    CloseRequested(DocumentId),
    MenuRequested {
        tab: Option<DocumentId>,
        position: Point<Pixels>,
    },
}

/// Qt's `DocumentTabBar`: the open documents in the title row, with the current tab's accent line,
/// modified mark, AI-review badge, close button and the new-tab button. Hidden while Home shows.
pub struct DocumentTabBar {
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DocumentTabBarEvent> for DocumentTabBar {}

impl DocumentTabBar {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&ws, |this, _, change: &WorkspaceChanged, cx| {
                if matches!(
                    change,
                    WorkspaceChanged::Activated(_) | WorkspaceChanged::Opened(_)
                ) {
                    this.keep_current_in_view(cx);
                }
                cx.notify();
            }));
            subscriptions.push(cx.observe(&ws, |_, _, cx| cx.notify()));
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn tabs(cx: &App) -> Vec<DocumentTab> {
        let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
            return Vec::new();
        };
        let ws = ws.0.read(cx);
        let active = ws.active_document();
        ws.open_documents()
            .iter()
            .filter_map(|&id| {
                let label = ws.tab_label(id, cx)?;
                let history_step = ws
                    .session(id, cx)
                    .filter(|session| session.is_dirty())
                    .map(|session| session.history_steps().len().to_string());
                let name = history_step
                    .as_ref()
                    .and_then(|step| label.strip_prefix(&format!("{step}*")))
                    .map_or_else(|| label.clone(), str::to_owned);
                Some(DocumentTab {
                    id,
                    name,
                    history_step,
                    tip: ws
                        .destination(id)
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                    current: active == Some(id),
                    review: 0,
                })
            })
            .collect()
    }

    /// Whether the strip shows: Qt hides it while the window shows Home, which is whenever no document is open.
    pub fn shown(cx: &App) -> bool {
        cx.try_global::<WorkspaceHandle>()
            .is_some_and(|ws| !ws.0.read(cx).open_documents().is_empty())
    }

    /// The width that shows the current tab whole beside the new-tab button, as last drawn.
    pub fn minimum_width(&self, cx: &App) -> Pixels {
        let tabs = Self::tabs(cx);
        let drawn = |index| {
            self.scroll
                .bounds_for_item(index)
                .map_or(px(0.0), |bounds| bounds.size.width)
        };
        let current = tabs.iter().position(|tab| tab.current).map(drawn);
        current.unwrap_or_default() + px(NEW_TAB_GAP) + drawn(tabs.len())
    }

    fn keep_current_in_view(&self, cx: &App) {
        if let Some(index) = Self::tabs(cx).iter().position(|t| t.current) {
            self.scroll.scroll_to_item(index);
        }
    }

    fn select(id: DocumentId, cx: &mut App) {
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            ws.update(cx, |ws, cx| ws.set_active(id, cx));
        }
    }

    fn tip_text(tab: &DocumentTab, cx: &App) -> String {
        let i18n = cx.global::<I18nHandle>().0.read(cx);
        let mut lines = Vec::new();
        if !tab.tip.is_empty() {
            lines.push(tab.tip.clone());
        }
        if let Some(step) = &tab.history_step {
            let mut args = FluentArgs::new();
            args.set("arg1", step.clone());
            lines.push(i18n.format("tabs-modified-history-step", &args));
        }
        if tab.review > 0 {
            let mut args = FluentArgs::new();
            args.set("count", tab.review as i64);
            lines.push(i18n.format("review-ai-change-s-to-review", &args));
        }
        lines.join("\n")
    }

    fn render_tab(
        &self,
        index: usize,
        tab: &DocumentTab,
        window_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        let roles = theme.roles;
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
        let close_label = {
            let i18n = cx.global::<I18nHandle>().0.read(cx);
            let mut args = FluentArgs::new();
            args.set("arg1", tab.name.clone());
            i18n.format("tabs-close-e51898a3", &args)
        };
        let tip = Self::tip_text(tab, cx);
        let review_badge = (tab.review > 0).then(|| {
            let (fill, badge_ink, icon_ink, icon_accent) = if tab.current {
                (
                    Some(roles.accent()),
                    roles.on_accent(),
                    roles.on_accent(),
                    roles.on_accent(),
                )
            } else {
                (None, roles.text(), roles.text(), roles.accent())
            };
            div()
                .flex()
                .flex_row_for(LayoutDirection::from_rtl(rtl))
                .items_center()
                .gap(px(2.0))
                .px(px(4.0))
                .py(px(1.0))
                .rounded_full()
                .border_1()
                .border_color(colour_to_rgba(roles.accent()))
                .when_some(fill, |d, fill| d.bg(colour_to_rgba(fill)))
                .children(icon("review-keep", 12.0, icon_ink, icon_accent, window, cx))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(colour_to_rgba(badge_ink))
                        .child(tab.review.to_string()),
                )
        });
        let close = icon_tool_button(
            ("document-tab-close", index),
            "tab-close",
            ToolButtonState {
                enabled: tab.current,
                ..Default::default()
            },
            window,
            cx,
        )
        .size(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
        .when(!tab.current, |d| d.opacity(0.0))
        .when(tab.current, |d| {
            d.on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(DocumentTabBarEvent::CloseRequested(id));
            }))
            .tooltip(text_tooltip(close_label))
        });

        div()
            .id(("document-tab", tab.id.0))
            .relative()
            .flex()
            .flex_row_for(LayoutDirection::from_rtl(rtl))
            .flex_none()
            .items_center()
            .h_full()
            .pl(px(if rtl { 4.0 } else { 12.0 }))
            .pr(px(if rtl { 12.0 } else { 4.0 }))
            .gap(px(4.0))
            .text_color(colour_to_rgba(ink))
            .when(tab.current, |d| {
                d.bg(colour_to_rgba(roles.panel())).child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(colour_to_rgba(if window_active {
                            roles.accent()
                        } else {
                            roles.disabled()
                        })),
                )
            })
            .when(tab.current && theme.theme_type.is_high_contrast(), |d| {
                d.border_1().border_color(colour_to_rgba(roles.line()))
            })
            .when(!tab.current, |d| {
                d.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed))
            })
            .when(tab.history_step.is_some(), |d| {
                d.children(icon("document-modified", 16.0, ink, ink, window, cx))
            })
            .child(SharedString::from(tab.name.clone()))
            .children(review_badge)
            .child(close)
            .when(!tip.is_empty(), |d| d.tooltip(text_tooltip(tip)))
            .on_click(cx.listener(move |_, _, _, cx| Self::select(id, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(DocumentTabBarEvent::MenuRequested {
                        tab: Some(id),
                        position: event.position,
                    });
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |_, _: &MouseUpEvent, _, cx| {
                    cx.emit(DocumentTabBarEvent::CloseRequested(id));
                }),
            )
    }
}

impl Render for DocumentTabBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = Self::tabs(cx);
        if tabs.is_empty() {
            return div().id("document-tab-bar").size_full();
        }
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
            .map(|(index, tab)| self.render_tab(index, tab, window_active, window, cx))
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
        .tooltip(text_tooltip(new_tab_label))
        .on_click(|_, window, cx| {
            let _ =
                CommandRegistry::dispatch_global("GLOBAL_ADD_PAGE", &Value::Null, Some(window), cx);
        });
        div()
            .id("document-tab-bar")
            .size_full()
            .min_w_0()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .overflow_x_scroll()
            .track_scroll(&self.scroll)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|_, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(DocumentTabBarEvent::MenuRequested {
                        tab: None,
                        position: event.position,
                    });
                }),
            )
            .children(rendered)
            .child(new_tab)
    }
}
