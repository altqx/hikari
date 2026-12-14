use std::sync::Arc;

use gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    anchored, deferred, div, point, px,
};
use hikari_ai::model_picker::{
    ModelPickerItem, ModelPickerRow, ModelPickerRowKind, filter_model_picker_rows,
};
use hikari_shell::{I18nHandle, LocaleChanged, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

use crate::tr_cx;
use crate::widgets::themed_icon;

const ROW_PX: f32 = 24.0;
const HEADING_PX: f32 = 20.0;
const VISIBLE_ROWS: f32 = 12.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerEvent {
    Chosen(String),
    ActionRequested { action: String, key: String },
    Cancelled,
}

pub type ModelPickerItems = Arc<dyn Fn(&str) -> Vec<ModelPickerItem>>;

/// ModelPicker.qml: a QuickPick of models that opens under (or over) its control and stays
/// within its panel.
pub struct ModelPickerView {
    focus_handle: FocusHandle,
    items_for: ModelPickerItems,
    filter: String,
    rows: Vec<ModelPickerRow>,
    current: Option<usize>,
    anchor: Bounds<Pixels>,
    within: Bounds<Pixels>,
    open: bool,
    wants_focus: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ModelPickerEvent> for ModelPickerView {}

impl Focusable for ModelPickerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ModelPickerView {
    pub fn new(items_for: ModelPickerItems, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            focus_handle: cx.focus_handle(),
            items_for,
            filter: String::new(),
            rows: Vec::new(),
            current: None,
            anchor: Bounds::default(),
            within: Bounds::default(),
            open: false,
            wants_focus: false,
            _subs: subs,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens at `control` (window coordinates), kept inside `within` (the owning panel).
    pub fn open_at(
        &mut self,
        control: Bounds<Pixels>,
        within: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.anchor = control;
        self.within = within;
        self.filter.clear();
        self.open = true;
        self.wants_focus = true;
        self.refresh();
        cx.notify();
    }

    pub fn refresh(&mut self) {
        let items = (self.items_for)(&self.filter);
        self.rows = filter_model_picker_rows(&items, &self.filter);
        self.current = self.first_selectable(0, 1);
    }

    fn selectable(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(|r| {
            r.kind == ModelPickerRowKind::Item
                && r.item
                    .as_ref()
                    .is_some_and(|it| it.disabled.as_deref().unwrap_or("").is_empty())
        })
    }

    fn first_selectable(&self, from: usize, step: isize) -> Option<usize> {
        let mut i = from as isize;
        while i >= 0 && (i as usize) < self.rows.len() {
            if self.selectable(i as usize) {
                return Some(i as usize);
            }
            i += step;
        }
        None
    }

    fn move_current(&mut self, step: isize) {
        let start = match self.current {
            Some(c) => c as isize + step,
            None => 0,
        };
        if start < 0 {
            return;
        }
        if let Some(next) = self.first_selectable(start as usize, step) {
            self.current = Some(next);
        }
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.finish(cx);
            cx.emit(ModelPickerEvent::Cancelled);
        }
    }

    fn accept(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.rows.get(index).and_then(|r| r.item.clone()) else {
            return;
        };
        if !item.disabled.as_deref().unwrap_or("").is_empty() {
            return;
        }
        if let Some(action) = item.action.clone() {
            let key = item.key.clone().unwrap_or_default();
            if action != "retry" {
                self.finish(cx);
            }
            cx.emit(ModelPickerEvent::ActionRequested { action, key });
            return;
        }
        if let Some(value) = item.value {
            self.finish(cx);
            cx.emit(ModelPickerEvent::Chosen(value));
        }
    }

    fn on_key(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        let m = ks.modifiers;
        match ks.key.as_str() {
            "escape" => self.cancel(cx),
            "up" => self.move_current(-1),
            "down" => self.move_current(1),
            "enter" => {
                if let Some(c) = self.current {
                    self.accept(c, cx);
                }
            }
            "backspace" => {
                self.filter.pop();
                self.refresh();
            }
            _ if m.control || m.alt || m.platform => {}
            _ => {
                if let Some(ch) = ks
                    .key_char
                    .as_deref()
                    .filter(|c| !c.chars().any(char::is_control))
                {
                    self.filter.push_str(ch);
                    self.refresh();
                }
            }
        }
        cx.notify();
    }
}

impl Render for ModelPickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id("modelPickerClosed").into_any_element();
        }
        if self.wants_focus {
            self.wants_focus = false;
            window.focus(&self.focus_handle, cx);
        }
        let roles = active_theme(cx).roles;
        let viewport = window.viewport_size();
        let within = if self.within.size.width > px(0.0) {
            self.within
        } else {
            Bounds::new(point(px(0.0), px(0.0)), viewport)
        };
        let width = px(280.0).max(px(360.0).min(within.size.width - px(16.0)));
        let list_rows: f32 = self
            .rows
            .iter()
            .map(|r| {
                if r.kind == ModelPickerRowKind::Heading {
                    HEADING_PX
                } else {
                    ROW_PX
                }
            })
            .sum::<f32>()
            .min(VISIBLE_ROWS * ROW_PX);
        let height = px(6.0 + 28.0 + 6.0 + list_rows.max(ROW_PX) + 6.0);
        let anchor_top = self.anchor.origin.y;
        let anchor_bottom = self.anchor.origin.y + self.anchor.size.height;
        let opens_above = anchor_top >= viewport.height - anchor_bottom;
        let x = (within.origin.x + px(8.0)).max(
            self.anchor
                .origin
                .x
                .min(within.origin.x + within.size.width - width - px(8.0)),
        );
        let y = if opens_above {
            (anchor_top - height - px(4.0)).max(px(0.0))
        } else {
            anchor_bottom + px(4.0)
        };

        let mut list = div()
            .id("quickPickList")
            .w_full()
            .max_h(px(VISIBLE_ROWS * ROW_PX))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let mut first_heading = true;
        for (index, row) in self.rows.iter().enumerate() {
            match row.kind {
                ModelPickerRowKind::Heading => {
                    let mut heading = div()
                        .h(px(HEADING_PX))
                        .w_full()
                        .flex()
                        .items_center()
                        .pl(px(6.0))
                        .text_size(px(12.0))
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(row.label.clone()));
                    if !first_heading {
                        heading = heading
                            .border_t_1()
                            .border_color(colour_to_rgba(roles.line()));
                    }
                    first_heading = false;
                    list = list.child(heading);
                }
                ModelPickerRowKind::Item => {
                    let Some(item) = &row.item else {
                        continue;
                    };
                    let unavailable = !item.disabled.as_deref().unwrap_or("").is_empty();
                    let current = self.current == Some(index);
                    let raised = roles.raised();
                    let mut el = div()
                        .id(("quickPickRow", index))
                        .h(px(ROW_PX))
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .pr(px(6.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .text_color(colour_to_rgba(if unavailable {
                            roles.disabled()
                        } else {
                            roles.text()
                        }))
                        .child(
                            div()
                                .size(px(24.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .children(
                                    item.icon
                                        .as_deref()
                                        .map(|i| themed_icon(i, 16.0, !unavailable, window, cx)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(item.label.clone())),
                        );
                    if !item.description.is_empty() {
                        el = el.child(
                            div()
                                .flex_shrink_0()
                                .pl(px(8.0))
                                .text_color(colour_to_rgba(roles.muted()))
                                .child(SharedString::from(item.description.clone())),
                        );
                    }
                    if current {
                        el = el.bg(colour_to_rgba(roles.select()));
                    } else {
                        el = el.hover(move |s| s.bg(colour_to_rgba(raised)));
                    }
                    if !unavailable {
                        el = el
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.current = Some(index);
                                this.accept(index, cx);
                            }));
                    }
                    list = list.child(el);
                }
            }
        }
        let field_text = if self.filter.is_empty() {
            div()
                .text_color(colour_to_rgba(roles.muted()))
                .child(tr_cx(cx, "agent-search-models"))
        } else {
            div().child(SharedString::from(self.filter.clone()))
        };
        let mut body = div()
            .id("modelPicker")
            .occlude()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(width)
            .p(px(6.0))
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .shadow_md()
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .id("quickPickField")
                    .h(px(28.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .px(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.accent()))
                    .child(field_text),
            )
            .child(div().h(px(6.0)))
            .child(list);
        if self.rows.is_empty() {
            body = body.child(
                div()
                    .h(px(ROW_PX))
                    .pl(px(6.0))
                    .flex()
                    .items_center()
                    .text_color(colour_to_rgba(roles.muted()))
                    .font_weight(FontWeight::NORMAL)
                    .child(tr_cx(cx, "agent-no-matching-models")),
            );
        }
        deferred(
            anchored().position(point(px(0.0), px(0.0))).child(
                div()
                    .id("modelPickerBackdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.cancel(cx)),
                    )
                    .child(anchored().position(point(x, y)).child(body)),
            ),
        )
        .with_priority(3)
        .into_any_element()
    }
}
