use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Bounds, BoxShadow, Context, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Window, anchored,
    deferred, div, point, prelude::*, px, relative,
};
use gpui_component::input::{Input, InputEvent, InputState};
use hikari_a11y::AnnouncementHostHandle;
use hikari_ai::model_picker::{ModelCapabilityBadge, ModelPickerItem, ModelPickerTexts};
use hikari_ai::providers::ReasoningEffort;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, ControlColours, HkTooltip as _, ICON, RADIUS, ScrollBar, icon_element, list_surface,
    rgba, with_opacity,
};
use hikari_shell::{
    I18nHandle, LocaleChanged, LocaleDirectionExt as _, TextMenu, active_theme, menu_is_open,
    program_direction,
};
use hikari_theme::Colour;
use hikari_workspace::quick_pick::{
    QuickPickItem, QuickPickMatchField, QuickPickModel, QuickPickRow,
};

use crate::direction::{flow_row, padded};
use crate::{tr_cx, tr_fmt_cx};

const ROW: f32 = 24.0;
const HEADING: f32 = 20.0;
const VISIBLE_ROWS: usize = 12;
const FIELD: f32 = 28.0;
const FIELD_INSET: f32 = 14.0;
const PADDING: f32 = 6.0;
const SMALL_TEXT: f32 = 12.0;
const BADGE_TEXT: f32 = 10.0;
const EFFORT_BAR: f32 = 28.0;
const TIP_DELAY: Duration = Duration::from_millis(600);
const BUSY_SWEEP: Duration = Duration::from_millis(900);
const COUNT_DELAY: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerEvent {
    /// The picker closes and drops its `return_focus`, so the host moves the focus itself.
    Chosen(String),
    EffortChanged(ReasoningEffort),
    ActionRequested {
        action: String,
        key: String,
    },
    Cancelled,
}

pub fn capability_badge_label_id(badge: ModelCapabilityBadge) -> &'static str {
    match badge {
        ModelCapabilityBadge::Vision => "agent-cap-vision",
        ModelCapabilityBadge::VideoAudio => "agent-cap-video-audio",
        ModelCapabilityBadge::Reasoning => "agent-cap-reasoning",
        ModelCapabilityBadge::Fast => "agent-cap-fast",
    }
}

pub fn reasoning_effort_label_id(effort: ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Low => "agent-effort-low",
        ReasoningEffort::Medium => "agent-effort-medium",
        ReasoningEffort::High => "agent-effort-high",
    }
}

/// The picker's items for what is typed in its field.
pub type ModelPickerItems = Rc<dyn Fn(&str, &mut App) -> Vec<ModelPickerItem>>;

/// The words of the picker's own rows, in the app's language.
pub fn model_picker_texts(cx: &App) -> ModelPickerTexts {
    let tr = |id| tr_cx(cx, id).to_string();
    ModelPickerTexts {
        recent: tr("agent-recent"),
        agent_default: tr("agent-agent-default"),
        loading: tr("agent-loading-models"),
        failed: tr("agent-couldn-t-load-models"),
        retry: tr("agent-try-again"),
        settings: tr("agent-settings-ai"),
        current: tr("agent-current-model"),
    }
}

/// qt-final's `ModelPicker`: a searchable list of models under its control, or over it when there
/// is more room there, kept inside the control's panel.
pub struct ModelPickerView {
    items_for: ModelPickerItems,
    items: Vec<ModelPickerItem>,
    model: QuickPickModel,
    field: Entity<InputState>,
    scroll: ScrollHandle,
    control: Bounds<Pixels>,
    within: Bounds<Pixels>,
    open: bool,
    busy: bool,
    effort: ReasoningEffort,
    show_effort: bool,
    takes_effort: bool,
    return_focus: Option<FocusHandle>,
    count_announcement: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ModelPickerEvent> for ModelPickerView {}

impl Focusable for ModelPickerView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl ModelPickerView {
    pub fn new(items_for: ModelPickerItems, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&field, window, |this, _, event, _, cx| {
                if this.open && matches!(event, InputEvent::Change) {
                    this.refresh(cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.cancel(window, cx);
                }
            }),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe_in(
                &i18n,
                window,
                |this, _, _: &LocaleChanged, window, cx| {
                    if this.open {
                        let placeholder = tr_cx(cx, "agent-search-models");
                        this.field.update(cx, |field, cx| {
                            field.set_placeholder(placeholder, window, cx);
                        });
                        this.refresh(cx);
                    }
                },
            ));
        }
        let mut model = QuickPickModel::new();
        model.set_keep_order(true);
        model.set_match_on(vec![QuickPickMatchField::Description]);
        Self {
            items_for,
            items: Vec::new(),
            model,
            field,
            scroll: ScrollHandle::new(),
            control: Bounds::default(),
            within: Bounds::default(),
            open: false,
            busy: false,
            effort: ReasoningEffort::Medium,
            show_effort: false,
            takes_effort: false,
            return_focus: None,
            count_announcement: 0,
            _subscriptions: subscriptions,
        }
    }

    /// Shows that models are loading, under the search field.
    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    /// Updates the reasoning effort level shown in the picker footer when supported.
    pub fn set_effort(
        &mut self,
        effort: ReasoningEffort,
        show_effort: bool,
        cx: &mut Context<Self>,
    ) {
        if self.effort != effort || self.show_effort != show_effort {
            self.effort = effort;
            self.show_effort = show_effort;
            cx.notify();
        }
    }

    pub fn set_takes_effort(&mut self, takes_effort: bool, cx: &mut Context<Self>) {
        if self.takes_effort != takes_effort {
            self.takes_effort = takes_effort;
            cx.notify();
        }
    }

    pub fn effort(&self) -> ReasoningEffort {
        self.effort
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens at `control`, kept inside the panel `within`; both in window coordinates.
    pub fn open_at(
        &mut self,
        control: Bounds<Pixels>,
        within: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.control = control;
        self.within = within;
        self.return_focus = window.focused(cx);
        self.open = true;
        let placeholder = tr_cx(cx, "agent-search-models");
        self.field.update(cx, |field, cx| {
            field.set_placeholder(placeholder, window, cx);
            field.set_value("", window, cx);
            field.focus(window, cx);
        });
        self.refresh(cx);
    }

    /// Asks for the items again, as when an agent's models have loaded.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let filter = self.field.read(cx).value().to_string();
        let items_for = Rc::clone(&self.items_for);
        self.items = items_for(&filter, cx);
        let count = self.model.count();
        let current = self.model.current_id().map(str::to_owned);
        self.model.set_filter(filter.clone());
        self.model.set_items(
            self.items
                .iter()
                .map(|item| quick_pick_item(item, &filter))
                .collect(),
        );
        if self.model.current_id() != current.as_deref() {
            self.announce_current(cx);
        }
        if self.model.count() != count {
            self.announce_count(cx);
        }
        self.show_current();
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(window, cx);
            cx.emit(ModelPickerEvent::Cancelled);
        }
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .model
            .current_id()
            .and_then(|id| self.items.iter().find(|item| item.id == id))
            .filter(|item| item.disabled.as_deref().unwrap_or_default().is_empty())
            .cloned()
        else {
            return;
        };
        if let Some(action) = item.action {
            if action != "retry" {
                self.close(window, cx);
            }
            let key = item.key.unwrap_or_default();
            cx.emit(ModelPickerEvent::ActionRequested { action, key });
        } else if let Some(value) = item.value {
            self.return_focus = None;
            self.close(window, cx);
            cx.emit(ModelPickerEvent::Chosen(value));
        }
    }

    fn move_current(&mut self, change: impl FnOnce(&mut QuickPickModel), cx: &mut Context<Self>) {
        let before = self.model.current();
        change(&mut self.model);
        if self.model.current() != before {
            self.announce_current(cx);
        }
        self.show_current();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let plain = !modifiers.modified();
        match event.keystroke.key.as_str() {
            "up" if plain => self.move_current(|model| model.move_by(-1), cx),
            "down" if plain => self.move_current(|model| model.move_by(1), cx),
            "pageup" if plain => self.move_current(|model| model.page(-1, VISIBLE_ROWS), cx),
            "pagedown" if plain => self.move_current(|model| model.page(1, VISIBLE_ROWS), cx),
            "enter" if plain => self.choose(window, cx),
            "enter" if modifiers.shift && modifiers.number_of_modifiers() == 1 => {}
            "escape" => self.cancel(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn announce_current(&self, cx: &mut Context<Self>) {
        let Some(item) = self.model.current_item() else {
            return;
        };
        let mut parts = vec![item.label.clone()];
        if !item.description.is_empty() {
            parts.push(item.description.clone());
        }
        if !item.disabled.is_empty() {
            parts.push(unavailable_text(&item.disabled, cx));
        }
        announce(parts.join(", "), cx);
    }

    fn announce_count(&mut self, cx: &mut Context<Self>) {
        self.count_announcement += 1;
        let latest = self.count_announcement;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COUNT_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.open && this.count_announcement == latest && this.model.count() == 0 {
                    announce(tr_cx(cx, "agent-no-matching-models").to_string(), cx);
                }
            });
        })
        .detach();
    }

    fn row_height(row: &QuickPickRow) -> f32 {
        match row {
            QuickPickRow::Heading { .. } => HEADING,
            QuickPickRow::Item { .. } => ROW,
        }
    }

    fn row_top(&self, index: usize) -> f32 {
        self.model.rows()[..index]
            .iter()
            .map(Self::row_height)
            .sum()
    }

    fn list_height(&self) -> f32 {
        self.row_top(self.model.rows().len())
            .min(VISIBLE_ROWS as f32 * ROW)
    }

    fn show_current(&self) {
        let Some(index) = self.model.current() else {
            self.scroll.set_offset(point(px(0.0), px(0.0)));
            return;
        };
        let top = self.row_top(index);
        let bottom = top + Self::row_height(&self.model.rows()[index]);
        let shown = -f32::from(self.scroll.offset().y);
        let end = self.row_top(self.model.rows().len()) - self.list_height();
        let offset = shown
            .max(bottom - self.list_height())
            .min(top)
            .clamp(0.0, end.max(0.0));
        self.scroll.set_offset(point(px(0.0), px(-offset)));
    }

    fn heading(label: &str, first: bool, c: &ControlColours, cx: &App) -> AnyElement {
        padded(flow_row(cx), PADDING, 0.0, cx)
            .size_full()
            .items_center()
            .text_size(px(SMALL_TEXT))
            .text_color(rgba(c.muted))
            .child(div().truncate().child(SharedString::from(label.to_owned())))
            .when(!first, |heading| {
                heading.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(1.0))
                        .bg(rgba(c.line)),
                )
            })
            .into_any_element()
    }

    fn item(
        &self,
        index: usize,
        width: f32,
        c: &ControlColours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let QuickPickRow::Item {
            label_match,
            description_match,
            ..
        } = self.model.rows().get(index)?
        else {
            return None;
        };
        let item = self.model.item_at(index)?;
        let picker_item = self.items.iter().find(|it| it.id == item.id);
        let badges: &[ModelCapabilityBadge] = picker_item
            .map(|it| it.badges.as_slice())
            .unwrap_or_default();
        let unavailable = !item.disabled.is_empty();
        let current = self.model.current() == Some(index);
        let (description, description_match) = if unavailable {
            (&item.disabled, &[][..])
        } else {
            (&item.description, description_match.as_slice())
        };
        let hover = rgba(c.raised);
        let icon = (!item.icon.is_empty())
            .then(|| icon_element(&item.icon, ICON, c.text, unavailable, window, cx))
            .flatten();
        let text = width - ROW - PADDING;
        let badge_row = (!badges.is_empty() && !unavailable).then(|| {
            let theme = active_theme(cx);
            let mut row = padded(flow_row(cx), 0.0, 4.0, cx)
                .flex_none()
                .items_center()
                .gap(px(3.0));
            for &badge in badges {
                let (tint_colour, ink) = match badge {
                    ModelCapabilityBadge::VideoAudio => (c.accent, c.text),
                    ModelCapabilityBadge::Reasoning => (c.warning, c.text),
                    ModelCapabilityBadge::Vision | ModelCapabilityBadge::Fast => (c.muted, c.muted),
                };
                let fill = theme.tint_fill(tint_colour, 0.14);
                let border = if c.high_contrast { tint_colour } else { c.line };
                let pill = div()
                    .flex_none()
                    .h(px(16.0))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .rounded(px(3.0))
                    .bg(rgba(fill))
                    .border_1()
                    .border_color(rgba(border))
                    .text_size(px(BADGE_TEXT))
                    .text_color(rgba(ink))
                    .child(tr_cx(cx, capability_badge_label_id(badge)));
                row = row.child(pill);
            }
            row
        });
        let mut row = flow_row(cx)
            .id(("quickPickRow", index))
            .size_full()
            .items_center()
            .rounded(px(RADIUS))
            .child(
                div()
                    .size(px(ROW))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(icon),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px((text - 18.0).max(80.0)))
                    .truncate()
                    .text_color(rgba(if unavailable { c.disabled } else { c.text }))
                    .child(matched_text(&item.label, label_match)),
            )
            .child(
                padded(div(), 8.0, 6.0, cx).flex_1().min_w_0().child(
                    div()
                        .truncate()
                        .text_color(rgba(c.muted))
                        .child(matched_text(description, description_match)),
                ),
            )
            .children(badge_row)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.model.set_current(Some(index));
                this.choose(window, cx);
                cx.notify();
            }));
        row = if current {
            row.bg(rgba(c.select))
        } else {
            row.hover(move |row| row.bg(hover))
        };
        if current && c.high_contrast {
            row = row.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(RADIUS))
                    .border_1()
                    .border_color(rgba(c.accent)),
            );
        }
        if !item.tooltip.is_empty() {
            row = row.hk_tooltip_after(item.tooltip.clone(), TIP_DELAY);
        }
        Some(row.into_any_element())
    }

    fn list(&self, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let height = self.list_height();
        let from = -f32::from(self.scroll.offset().y);
        let mut content = div().relative().w_full();
        let mut top = 0.0;
        for (index, row) in self.model.rows().iter().enumerate() {
            let row_height = Self::row_height(row);
            if top + row_height > from && top < from + height {
                let shown = match row {
                    QuickPickRow::Heading {
                        label,
                        first_heading,
                    } => Some(Self::heading(label, *first_heading, &c, cx)),
                    QuickPickRow::Item { .. } => self.item(index, width, &c, window, cx),
                };
                content = content.child(
                    div()
                        .absolute()
                        .top(px(top))
                        .left_0()
                        .w_full()
                        .h(px(row_height))
                        .children(shown),
                );
            }
            top += row_height;
        }
        div()
            .relative()
            .w_full()
            .h(px(height))
            .child(
                div()
                    .id("quickPickList")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
                    .child(content.h(px(top))),
            )
            .when(top > height, |list| {
                list.child(
                    ScrollBar::vertical("quickPickScrollBar", &self.scroll)
                        .thickness(2.0)
                        .always_on()
                        .at_edge(),
                )
            })
            .into_any_element()
    }

    /// The left edge, top edge and width, as `ModelPicker.qml` places it.
    fn placed(&self, height: f32, window: &Window) -> (f32, f32, f32) {
        let (control, within) = (self.control, self.within);
        let width = (f32::from(within.size.width) - 16.0).clamp(300.0, 400.0);
        let left = f32::from(control.left())
            .min(f32::from(within.right()) - width - 8.0)
            .max(f32::from(within.left()) + 8.0);
        let above = f32::from(control.top());
        let below = f32::from(window.viewport_size().height - control.bottom());
        let top = if above >= below {
            (above - height - 4.0).max(0.0)
        } else {
            f32::from(control.bottom()) + 4.0
        };
        (left, top, width)
    }

    fn effort_bar_visible(&self) -> bool {
        let current_supports_effort = || {
            self.model
                .current_id()
                .and_then(|id| self.items.iter().find(|it| it.id == id))
                .is_some_and(|it| it.supports_effort)
        };
        self.takes_effort && (self.show_effort || current_supports_effort())
    }

    fn render_effort_bar(&self, c: &ControlColours, cx: &mut Context<Self>) -> AnyElement {
        let hover = rgba(c.raised);
        let mut choices = flow_row(cx).flex_none().items_center().gap(px(4.0));
        for (idx, level) in ReasoningEffort::ALL.into_iter().enumerate() {
            let active = self.effort == level;
            let btn = div()
                .id(("modelEffort", idx))
                .h(px(20.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .rounded(px(RADIUS))
                .cursor_pointer()
                .text_size(px(SMALL_TEXT))
                .border_1()
                .border_color(rgba(if active { c.accent } else { c.line }))
                .bg(rgba(if active { c.select } else { c.panel }))
                .text_color(rgba(if active { c.text } else { c.muted }))
                .when(!active, |d| d.hover(move |s| s.bg(hover)))
                .child(tr_cx(cx, reasoning_effort_label_id(level)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.effort = level;
                    cx.emit(ModelPickerEvent::EffortChanged(level));
                    cx.notify();
                }));
            choices = choices.child(btn);
        }
        padded(flow_row(cx), PADDING, PADDING, cx)
            .id("modelEffortBar")
            .flex_none()
            .w_full()
            .h(px(EFFORT_BAR))
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .border_t_1()
            .border_color(rgba(c.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(SMALL_TEXT))
                    .text_color(rgba(c.muted))
                    .child(tr_cx(cx, "agent-reasoning-effort")),
            )
            .child(choices)
            .into_any_element()
    }
}

impl Render for ModelPickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let c = ControlColours::active(cx);
        let empty = self.model.count() == 0;
        let show_effort = self.effort_bar_visible();
        let list_height = self.list_height();
        let height = 2.0 * PADDING
            + FIELD
            + PADDING
            + list_height
            + if empty { ROW } else { 0.0 }
            + if show_effort {
                EFFORT_BAR + PADDING
            } else {
                0.0
            };
        let (left, top, width) = self.placed(height, window);
        let inner = width - 2.0 * PADDING;
        let menu = TextMenu::new(&self.field, window, cx);
        let focused = self.field.focus_handle(cx).is_focused(window) && !menu.is_open(cx);
        let field = menu
            .attach(div(), cx)
            .id("quickPickField")
            .relative()
            .w_full()
            .h(px(FIELD))
            .px(px(FIELD_INSET - 1.0))
            .flex()
            .items_center()
            .rounded(px(RADIUS))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(if focused { c.accent } else { c.line }))
            .child(
                Input::new(&self.field)
                    .appearance(false)
                    .px(px(0.0))
                    .py(px(0.0))
                    .h_full()
                    .selection_colors(rgba(c.accent), rgba(c.on_accent))
                    .text_size(px(BODY_TEXT))
                    .text_color(rgba(c.text))
                    .aria_label(tr_cx(cx, "agent-model")),
            )
            .when(self.busy, |field| field.child(busy_bar(&c)));
        let panel = list_surface(&c)
            .id("modelPicker")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .w(px(width))
            .h(px(height))
            .p(px(PADDING - 1.0))
            .flex()
            .flex_col()
            .text_align_for(program_direction(cx))
            .text_size(px(BODY_TEXT))
            .text_color(rgba(c.text))
            .when(!c.high_contrast, |panel| panel.shadow(vec![drop_shadow()]))
            .capture_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                if !menu_is_open(window.window_handle().window_id(), cx) {
                    this.cancel(window, cx);
                }
            }))
            .child(field)
            .child(div().h(px(PADDING)).flex_none())
            .child(self.list(inner, window, cx))
            .when(empty, |panel| {
                panel.child(
                    padded(flow_row(cx), PADDING, 0.0, cx)
                        .h(px(ROW))
                        .items_center()
                        .text_color(rgba(c.muted))
                        .child(
                            div()
                                .truncate()
                                .child(tr_cx(cx, "agent-no-matching-models")),
                        ),
                )
            })
            .when(show_effort, |panel| {
                panel
                    .child(div().h(px(PADDING)).flex_none())
                    .child(self.render_effort_bar(&c, cx))
            });
        deferred(anchored().position(point(px(left), px(top))).child(panel))
            .with_priority(3)
            .into_any_element()
    }
}

fn busy_bar(c: &ControlColours) -> impl IntoElement {
    div()
        .absolute()
        .bottom_0()
        .h(px(2.0))
        .w(relative(1.0 / 3.0))
        .bg(rgba(c.accent))
        .with_animation(
            "quickPickBusy",
            Animation::new(BUSY_SWEEP).repeat(),
            |bar, at| bar.left(relative(at * 2.0 / 3.0)),
        )
}

fn drop_shadow() -> BoxShadow {
    BoxShadow {
        color: rgba(with_opacity(Colour::from_rgb(0, 0, 0), 0.25)).into(),
        offset: point(px(0.0), px(2.0)),
        blur_radius: px(0.0),
        spread_radius: px(0.0),
        inset: false,
    }
}

fn badge_matches_filter(item: &ModelPickerItem, filter: &str) -> bool {
    let trimmed = filter.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return false;
    }
    item.badges.iter().any(|badge| {
        badge
            .search_keywords()
            .iter()
            .any(|kw| kw.contains(trimmed.as_str()))
    })
}

fn quick_pick_item(item: &ModelPickerItem, filter: &str) -> QuickPickItem {
    QuickPickItem {
        id: item.id.clone(),
        label: item.label.clone(),
        description: item.description.clone(),
        icon: item.icon.clone().unwrap_or_default(),
        group: Some(item.group.clone()),
        disabled: item.disabled.clone().unwrap_or_default(),
        always_show: item.always_show || badge_matches_filter(item, filter),
        tooltip: item.tooltip.clone().unwrap_or_default(),
        ..QuickPickItem::default()
    }
}

/// `text` with the characters at `matched` in bold.
fn matched_text(text: &str, matched: &[usize]) -> StyledText {
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    let mut ranges: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for (index, (start, ch)) in text.char_indices().enumerate() {
        if matched.binary_search(&index).is_ok() {
            ranges.push((start..start + ch.len_utf8(), bold));
        }
    }
    StyledText::new(text.to_owned()).with_highlights(ranges)
}

fn unavailable_text(reason: &str, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", reason.to_owned());
    tr_fmt_cx(cx, "quick-pick-unavailable", &args).to_string()
}

fn announce(text: String, cx: &mut App) {
    if let Some(host) = cx
        .try_global::<AnnouncementHostHandle>()
        .map(|handle| handle.0.clone())
    {
        host.update(cx, |host, cx| host.announce_polite(text, cx));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, size};
    use hikari_ai::model_picker::{
        ModelPickerGroup, ModelPickerModel, ModelPickerRequest, model_picker_items,
    };

    use super::*;

    fn items(filter: &str) -> Vec<ModelPickerItem> {
        let model = |name: &str| ModelPickerModel {
            value: format!("p\t{name}"),
            name: name.to_owned(),
            id: format!("vendor/{name}"),
            source: "Provider".to_owned(),
            ..ModelPickerModel::default()
        };
        model_picker_items(&ModelPickerRequest {
            groups: vec![ModelPickerGroup {
                name: "Provider".to_owned(),
                key: "p".to_owned(),
                models: ["Opus", "Sonnet", "Haiku"].map(model).to_vec(),
                failure: Some("Offline".to_owned()),
                ..ModelPickerGroup::default()
            }],
            filter: filter.to_owned(),
            settings_row: true,
            ..ModelPickerRequest::default()
        })
    }

    #[gpui::test]
    fn keys_search_choose_and_close(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
        });
        let (picker, cx) = cx.add_window_view(|window, cx| {
            ModelPickerView::new(Rc::new(|filter, _| items(filter)), window, cx)
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&events);
        cx.update(|_, cx| {
            cx.subscribe(&picker, move |_, event: &ModelPickerEvent, _| {
                log.borrow_mut().push(event.clone());
            })
            .detach();
        });

        let chosen = |value: &str| ModelPickerEvent::Chosen(value.to_owned());
        let action = |action: &str, key: &str| ModelPickerEvent::ActionRequested {
            action: action.to_owned(),
            key: key.to_owned(),
        };
        for (keys, event, stays_open) in [
            ("down enter", chosen("p\tSonnet"), false),
            ("h k u enter", chosen("p\tHaiku"), false),
            ("v e n d o r down enter", chosen("p\tSonnet"), false),
            ("t r y enter", action("retry", "p"), true),
            ("up enter", action("settings", "ai"), false),
            ("escape", ModelPickerEvent::Cancelled, false),
        ] {
            events.borrow_mut().clear();
            picker.update_in(cx, |picker, window, cx| {
                let within = Bounds::new(point(px(0.0), px(0.0)), size(px(400.0), px(600.0)));
                picker.model.set_items(Vec::new());
                picker.open_at(Bounds::default(), within, window, cx);
            });
            cx.run_until_parked();
            cx.simulate_keystrokes(keys);
            assert_eq!(*events.borrow(), [event], "{keys}");
            assert_eq!(
                cx.read(|cx| picker.read(cx).is_open()),
                stays_open,
                "{keys}"
            );
        }
    }

    #[gpui::test]
    fn capability_badges_filter_and_reasoning_effort_selector_work(cx: &mut TestAppContext) {
        use hikari_ai::providers::Capabilities;

        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
        });
        let make_items = |filter: &str| {
            model_picker_items(&ModelPickerRequest {
                groups: vec![ModelPickerGroup {
                    name: "Providers".to_owned(),
                    key: "p".to_owned(),
                    models: vec![
                        ModelPickerModel {
                            value: "p\tgemini-2.5-pro".to_owned(),
                            name: "Gemini 2.5 Pro".to_owned(),
                            id: "gemini-2.5-pro".to_owned(),
                            source: "Gemini".to_owned(),
                            capabilities: Capabilities {
                                tools: true,
                                vision: true,
                                video: true,
                                audio: true,
                                reasoning: true,
                                fast: false,
                            },
                            context_tokens: Some(1_000_000),
                            supports_effort: true,
                        },
                        ModelPickerModel {
                            value: "p\tclaude-haiku".to_owned(),
                            name: "Claude Haiku".to_owned(),
                            id: "claude-haiku".to_owned(),
                            source: "Anthropic".to_owned(),
                            capabilities: Capabilities {
                                tools: true,
                                vision: true,
                                video: false,
                                audio: false,
                                reasoning: false,
                                fast: true,
                            },
                            context_tokens: Some(200_000),
                            supports_effort: false,
                        },
                    ],
                    ..ModelPickerGroup::default()
                }],
                filter: filter.to_owned(),
                ..ModelPickerRequest::default()
            })
        };
        let (picker, cx) = cx.add_window_view(|window, cx| {
            ModelPickerView::new(Rc::new(move |filter, _| make_items(filter)), window, cx)
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&events);
        cx.update(|_, cx| {
            cx.subscribe(&picker, move |_, event: &ModelPickerEvent, _| {
                log.borrow_mut().push(event.clone());
            })
            .detach();
        });

        picker.update_in(cx, |picker, window, cx| {
            let within = Bounds::new(point(px(0.0), px(0.0)), size(px(420.0), px(600.0)));
            picker.set_effort(ReasoningEffort::High, true, cx);
            picker.open_at(Bounds::default(), within, window, cx);
        });
        cx.run_until_parked();
        assert_eq!(
            cx.read(|cx| picker.read(cx).effort()),
            ReasoningEffort::High
        );
        assert!(!cx.read(|cx| picker.read(cx).effort_bar_visible()));
        picker.update(cx, |picker, cx| picker.set_takes_effort(true, cx));
        assert!(cx.read(|cx| picker.read(cx).effort_bar_visible()));

        cx.simulate_keystrokes("v i d e o enter");
        assert_eq!(
            *events.borrow(),
            [ModelPickerEvent::Chosen("p\tgemini-2.5-pro".to_owned())]
        );

        events.borrow_mut().clear();
        picker.update_in(cx, |picker, window, cx| {
            let within = Bounds::new(point(px(0.0), px(0.0)), size(px(420.0), px(600.0)));
            picker.open_at(Bounds::default(), within, window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("f a s t enter");
        assert_eq!(
            *events.borrow(),
            [ModelPickerEvent::Chosen("p\tclaude-haiku".to_owned())]
        );
    }

    #[gpui::test]
    fn locale_change_refreshes_open_picker_items_and_skips_when_closed(cx: &mut TestAppContext) {
        use std::cell::Cell;

        let i18n = cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
            let entity = cx.new(|_| hikari_shell::I18nEntity::new(hikari_i18n::I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });
        let calls = Rc::new(Cell::new(0usize));
        let calls_for = Rc::clone(&calls);
        let (picker, cx) = cx.add_window_view(|window, cx| {
            ModelPickerView::new(
                Rc::new(move |filter, cx| {
                    calls_for.set(calls_for.get() + 1);
                    model_picker_items(&ModelPickerRequest {
                        texts: model_picker_texts(cx),
                        filter: filter.to_owned(),
                        settings_row: true,
                        ..ModelPickerRequest::default()
                    })
                }),
                window,
                cx,
            )
        });

        cx.update(|_, cx| {
            assert!(i18n.update(cx, |e, cx| e.set_language("pl", cx)));
        });
        cx.run_until_parked();
        assert_eq!(
            calls.get(),
            0,
            "closed picker must not refresh on locale switch"
        );

        picker.update_in(cx, |picker, window, cx| {
            let within = Bounds::new(point(px(0.0), px(0.0)), size(px(400.0), px(600.0)));
            picker.open_at(Bounds::default(), within, window, cx);
        });
        cx.run_until_parked();
        let pl_settings = cx.read(|cx| {
            picker
                .read(cx)
                .items
                .iter()
                .find(|item| item.action.as_deref() == Some("settings"))
                .expect("settings row")
                .label
                .clone()
        });
        let pl_expected = cx.read(|cx| model_picker_texts(cx).settings);
        assert_eq!(pl_settings, pl_expected);

        cx.update(|_, cx| {
            assert!(i18n.update(cx, |e, cx| e.set_language("en", cx)));
        });
        cx.run_until_parked();
        let en_settings = cx.read(|cx| {
            picker
                .read(cx)
                .items
                .iter()
                .find(|item| item.action.as_deref() == Some("settings"))
                .expect("settings row")
                .label
                .clone()
        });
        let en_expected = cx.read(|cx| model_picker_texts(cx).settings);
        assert_eq!(en_settings, en_expected);
        assert_ne!(pl_settings, en_settings);
    }
}
