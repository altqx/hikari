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
use hikari_ai::model_picker::{ModelPickerItem, ModelPickerTexts};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, ControlColours, HkTooltip as _, ICON, RADIUS, ScrollBar, icon_element, list_surface,
    rgba, with_opacity,
};
use hikari_shell::{LocaleDirectionExt as _, TextMenu, menu_is_open, program_direction};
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
const TIP_DELAY: Duration = Duration::from_millis(600);
const BUSY_SWEEP: Duration = Duration::from_millis(900);
const COUNT_DELAY: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerEvent {
    /// The picker closes and drops its `return_focus`, so the host moves the focus itself.
    Chosen(String),
    ActionRequested {
        action: String,
        key: String,
    },
    Cancelled,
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
        let subscriptions = vec![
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
        self.model.set_filter(filter);
        self.model
            .set_items(self.items.iter().map(quick_pick_item).collect());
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
                    .max_w(px(text - 18.0))
                    .truncate()
                    .text_color(rgba(if unavailable { c.disabled } else { c.text }))
                    .child(matched_text(&item.label, label_match)),
            )
            .child(
                padded(div(), 12.0, 12.0 + PADDING, cx)
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_color(rgba(c.muted))
                            .child(matched_text(description, description_match)),
                    ),
            )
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
        let width = (f32::from(within.size.width) - 16.0).clamp(280.0, 360.0);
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
}

impl Render for ModelPickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let c = ControlColours::active(cx);
        let empty = self.model.count() == 0;
        let list_height = self.list_height();
        let height = 2.0 * PADDING + FIELD + PADDING + list_height + if empty { ROW } else { 0.0 };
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

fn quick_pick_item(item: &ModelPickerItem) -> QuickPickItem {
    QuickPickItem {
        id: item.id.clone(),
        label: item.label.clone(),
        description: item.description.clone(),
        icon: item.icon.clone().unwrap_or_default(),
        group: Some(item.group.clone()),
        disabled: item.disabled.clone().unwrap_or_default(),
        always_show: item.always_show,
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
}
