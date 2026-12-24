use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    HighlightStyle, IntoElement, KeyDownEvent, MouseButton, Render, ScrollHandle, SharedString,
    StyledText, Subscription, Task, Window, accesskit, div, point, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_workspace::quick_pick::{QuickPickButton, QuickPickItem, QuickPickModel, QuickPickRow};

use super::button::{Button, ToolButton, icon_element};
use super::focus::{CONTROL_SCOPE_CONTEXT, FocusNext, FocusPrevious};
use super::quick_frame::{
    FIELD, PADDING, QuickField, QuickPlace, SMALL_TEXT, TITLE, TitleRow, announce, forget_open,
    keep_focus, place_panel, quick_panel, replace_open, side_margins, text, text_with,
};
use super::range::ScrollBar;
use super::style::{ControlColours, ICON, RADIUS, rgba};
use super::toggle::CheckBox;
use super::tooltip::HkTooltip as _;
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};
use crate::key_router::RECORDS_KEYS_CONTEXT;

const ROW: f32 = 24.0;
const HEADING: f32 = 20.0;
const DETAILED_ROW: f32 = 40.0;
const VISIBLE_ROWS: usize = 12;
const TIP_DELAY: Duration = Duration::from_millis(600);
const COUNT_DELAY: Duration = Duration::from_millis(300);

/// What a [`QuickPick`] shows around its list.
#[derive(Debug, Clone, Default)]
pub struct QuickPickOptions {
    pub title: String,
    pub step: String,
    pub owner: String,
    pub placeholder: String,
    pub foot: String,
    /// Shown when nothing matches; `None` is "No matches".
    pub empty_text: Option<String>,
    /// Read out in place of the title.
    pub accessible_name: String,
    /// Read out when the number of matches changes; empty is "3 results".
    pub count_text: String,
    pub busy: bool,
    pub back: bool,
    pub title_buttons: Vec<QuickPickButton>,
    pub place: QuickPlace,
    /// The owner sets the model's filter on [`QuickPickEvent::Edited`], as Quick Open does for its prefixes.
    pub own_filter: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickPickEvent {
    Edited {
        before: String,
        after: String,
    },
    /// The current row changed to the item with this id.
    Current(Option<String>),
    /// An item was chosen; the pick stays open until [`QuickPick::finish`].
    Accepted(String),
    /// Shift+Enter on the current item.
    Secondary(Option<String>),
    /// OK or Enter in a pick of many.
    Picked(Vec<String>),
    /// A button of the title row, or of `item`.
    Button {
        button: String,
        item: Option<String>,
    },
    Back,
    Cancelled,
}

/// qt-final's `QuickPick`: a searchable list at the top of the window, or beside a control.
///
/// Draw it as a child of the view that owns it; it shows nothing while closed.
pub struct QuickPick {
    options: QuickPickOptions,
    model: QuickPickModel,
    field: Entity<InputState>,
    list_focus: FocusHandle,
    scroll: ScrollHandle,
    text: String,
    open: bool,
    return_focus: Option<FocusHandle>,
    count_announcement: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<QuickPickEvent> for QuickPick {}

impl Focusable for QuickPick {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl QuickPick {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = [
            cx.subscribe(&field, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.typed(cx);
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.cancel(window, cx);
                }
            }),
        ];
        Self {
            options: QuickPickOptions::default(),
            model: QuickPickModel::new(),
            field,
            list_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            text: String::new(),
            open: false,
            return_focus: None,
            count_announcement: None,
            _subscriptions: subscriptions,
        }
    }

    /// Opens with `text` in the field. Set the items with [`Self::change`] before or after.
    pub fn show(
        &mut self,
        options: QuickPickOptions,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            replace_open(
                &cx.entity(),
                self.focus_handle(cx),
                Self::cancel,
                window,
                cx,
            );
            self.return_focus = window.focused(cx);
        }
        self.configure(|current| *current = options, window, cx);
        self.open = true;
        self.set_text(text, window, cx);
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// Changes what the pick shows around its list.
    pub fn configure(
        &mut self,
        change: impl FnOnce(&mut QuickPickOptions),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.options);
        let placeholder = self.options.placeholder.clone();
        self.field.update(cx, |field, cx| {
            field.set_placeholder(placeholder, window, cx);
        });
        cx.notify();
    }

    /// Changes the list: its items, filter, order or current row.
    pub fn change(&mut self, change: impl FnOnce(&mut QuickPickModel), cx: &mut Context<Self>) {
        let current = self.model.current_id().map(str::to_owned);
        let count = self.model.count();
        change(&mut self.model);
        if self.open && self.model.current_id() != current.as_deref() {
            self.announce_current(cx);
            cx.emit(QuickPickEvent::Current(
                self.model.current_id().map(str::to_owned),
            ));
        }
        if self.open && self.model.count() != count {
            self.announce_count(cx);
        }
        self.show_current();
        cx.notify();
    }

    pub fn model(&self) -> &QuickPickModel {
        &self.model
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the typed text without an [`QuickPickEvent::Edited`].
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.field
            .update(cx, |field, cx| field.set_value(text.to_owned(), window, cx));
        self.filter_by_text(cx);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Closes after an answer.
    pub fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        forget_open(cx.entity_id(), cx);
        self.count_announcement = None;
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.finish(window, cx);
            cx.emit(QuickPickEvent::Cancelled);
        }
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let after = self.field.read(cx).value().to_string();
        if !self.open || after == self.text {
            return;
        }
        let before = std::mem::replace(&mut self.text, after.clone());
        self.filter_by_text(cx);
        cx.emit(QuickPickEvent::Edited { before, after });
    }

    fn filter_by_text(&mut self, cx: &mut Context<Self>) {
        if !self.options.own_filter {
            let filter = self.text.clone();
            self.change(|model| model.set_filter(filter), cx);
        }
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.model.many() {
            let ids = self.model.picked_ids().into_iter().map(str::to_owned);
            cx.emit(QuickPickEvent::Picked(ids.collect()));
        } else if let Some(item) = self.model.current_item()
            && item.disabled.is_empty()
        {
            cx.emit(QuickPickEvent::Accepted(item.id.clone()));
        }
    }

    fn press_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.change(
            |model| {
                model.set_current(Some(index));
                model.toggle(index);
            },
            cx,
        );
        if !self.model.many() {
            self.choose(cx);
        }
    }

    fn switch_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.list_focus.is_focused(window) {
            self.field.update(cx, |field, cx| field.focus(window, cx));
        } else if self.model.many() && !back {
            window.focus(&self.list_focus, cx);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let plain = !modifiers.modified();
        let only_one = modifiers.number_of_modifiers() == 1;
        let in_list = self.list_focus.is_focused(window);
        match event.keystroke.key.as_str() {
            "up" if plain || in_list => self.change(|model| model.move_by(-1), cx),
            "down" if plain || in_list => self.change(|model| model.move_by(1), cx),
            "pageup" if plain || in_list => self.change(|model| model.page(-1, VISIBLE_ROWS), cx),
            "pagedown" if plain || in_list => self.change(|model| model.page(1, VISIBLE_ROWS), cx),
            "home" if in_list => self.change(QuickPickModel::first, cx),
            "end" if in_list => self.change(QuickPickModel::last, cx),
            "enter" if plain || in_list => self.choose(cx),
            "enter" if modifiers.shift && only_one => cx.emit(QuickPickEvent::Secondary(
                self.model.current_id().map(str::to_owned),
            )),
            "escape" => self.cancel(window, cx),
            "left" if modifiers.alt && only_one && self.options.back => {
                cx.emit(QuickPickEvent::Back);
            }
            "tab" if plain || in_list => self.switch_focus(modifiers.shift, window, cx),
            "space" if in_list && plain => {
                if let Some(row) = self.model.current() {
                    self.change(|model| model.toggle(row), cx);
                }
            }
            "a" if in_list && modifiers.secondary(cx) && only_one => {
                self.change(QuickPickModel::pick_all_shown, cx);
            }
            _ => {
                let typed = event.keystroke.key_char.as_deref().unwrap_or_default();
                let types = !modifiers.control && !modifiers.alt && !modifiers.platform;
                if !in_list || !types || typed.is_empty() || typed.chars().any(char::is_control) {
                    return;
                }
                self.field.update(cx, |field, cx| {
                    field.focus(window, cx);
                    field.insert(typed.to_owned(), window, cx);
                });
                self.typed(cx);
            }
        }
        cx.stop_propagation();
    }

    fn announce_current(&self, cx: &mut Context<Self>) {
        let Some(item) = self.model.current_item() else {
            return;
        };
        let parts = [&item.label, &item.description, &item.shortcut]
            .into_iter()
            .cloned()
            .chain([unavailable_text(item, cx)]);
        announce(join_parts(parts), false, cx);
    }

    fn announce_count(&mut self, cx: &mut Context<Self>) {
        self.count_announcement = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COUNT_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                let text = if this.model.count() == 0 {
                    this.empty_text(cx)
                } else {
                    this.count_text(cx)
                };
                announce(text, false, cx);
            });
        }));
    }

    fn count_text(&self, cx: &App) -> SharedString {
        if !self.options.count_text.is_empty() {
            return self.options.count_text.clone().into();
        }
        let mut args = FluentArgs::new();
        args.set("count", self.model.count() as i64);
        text_with(cx, "quick-pick-results", &args)
    }

    fn empty_text(&self, cx: &App) -> SharedString {
        match &self.options.empty_text {
            Some(empty) => empty.clone().into(),
            None => text(cx, "quick-pick-no-matches"),
        }
    }

    fn row_height(&self, row: &QuickPickRow) -> f32 {
        match row {
            QuickPickRow::Heading { .. } => HEADING,
            QuickPickRow::Item { item_index, .. } => {
                if self.model.items()[*item_index].detail.is_empty() {
                    ROW
                } else {
                    DETAILED_ROW
                }
            }
        }
    }

    fn row_top(&self, index: usize) -> f32 {
        self.model.rows()[..index]
            .iter()
            .map(|row| self.row_height(row))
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
        let bottom = top + self.row_height(&self.model.rows()[index]);
        let height = self.list_height();
        let end = self.row_top(self.model.rows().len()) - height;
        let shown = -f32::from(self.scroll.offset().y);
        let offset = shown.max(bottom - height).min(top).clamp(0.0, end.max(0.0));
        self.scroll.set_offset(point(px(0.0), px(-offset)));
    }

    fn heading(label: &str, first: bool, c: &ControlColours, cx: &App) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .px(px(PADDING))
            .text_size(px(SMALL_TEXT))
            .text_color(rgba(c.muted))
            .child(div().truncate().child(SharedString::from(label.to_owned())))
            .when(!first, |heading| heading.child(rule(c)))
            .into_any_element()
    }

    fn gutter(
        &self,
        index: usize,
        item: &QuickPickItem,
        c: &ControlColours,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let unavailable = !item.disabled.is_empty();
        let checked = if self.model.many() {
            Some(self.model.is_picked(index))
        } else {
            item.checked
        };
        match checked {
            Some(checked) => Some(
                CheckBox::new(("quickPickCheck", index), "")
                    .checked(checked)
                    .disabled(unavailable)
                    .no_focus()
                    .into_any_element(),
            ),
            None if item.icon.is_empty() => None,
            None => icon_element(&item.icon, ICON, c.text, unavailable, window, cx),
        }
    }

    fn item_buttons(&self, item: &QuickPickItem, cx: &mut Context<Self>) -> Vec<ToolButton> {
        item.buttons
            .iter()
            .enumerate()
            .map(|(index, button)| {
                let pressed = QuickPickEvent::Button {
                    button: button.id.clone(),
                    item: Some(item.id.clone()),
                };
                ToolButton::new(
                    ("quickPickItemButton", index),
                    button.icon.clone(),
                    button.tooltip.clone(),
                )
                .side(22.0)
                .no_focus()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(pressed.clone());
                }))
            })
            .collect()
    }

    fn row_description(&self, index: usize, item: &QuickPickItem, cx: &App) -> String {
        let picked = self.model.many().then(|| {
            text(
                cx,
                if self.model.is_picked(index) {
                    "quick-pick-picked-f3e9644a"
                } else {
                    "quick-pick-not-picked"
                },
            )
            .to_string()
        });
        let description = if item.disabled.is_empty() {
            item.description.clone()
        } else {
            String::new()
        };
        join_parts([
            description,
            item.shortcut.clone(),
            unavailable_text(item, cx),
            picked.unwrap_or_default(),
            item.tooltip.clone(),
        ])
    }

    fn item(
        &self,
        index: usize,
        c: &ControlColours,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let QuickPickRow::Item {
            item_index,
            label_match,
            description_match,
        } = self.model.rows().get(index)?
        else {
            return None;
        };
        let item = &self.model.items()[*item_index];
        let dir = program_direction(cx);
        let unavailable = !item.disabled.is_empty();
        let current = self.model.current() == Some(index);
        let description = if unavailable {
            matched_text(&item.disabled, &[])
        } else {
            matched_text(&item.description, description_match)
        };
        let end = [&item.trailing, &item.shortcut]
            .into_iter()
            .filter(|text| !text.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("   ");
        let buttons = if current {
            self.item_buttons(item, cx)
        } else {
            Vec::new()
        };
        let line = div()
            .w_full()
            .h(px(ROW))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .child(
                div()
                    .size(px(ROW))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(self.gutter(index, item, c, window, cx)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgba(if unavailable { c.disabled } else { c.text }))
                    .child(matched_text(&item.label, label_match)),
            )
            .child(
                side_margins(div(), 12.0, 12.0, dir)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_align_by(if unavailable {
                        &item.disabled
                    } else {
                        &item.description
                    })
                    .text_color(rgba(c.muted))
                    .child(description),
            )
            .child(
                side_margins(div(), 0.0, PADDING, dir)
                    .flex_none()
                    .text_color(rgba(c.muted))
                    .child(SharedString::from(end)),
            )
            .when(!buttons.is_empty(), |line| {
                line.child(
                    side_margins(div(), 0.0, PADDING, dir)
                        .flex_none()
                        .flex()
                        .flex_row_for(dir)
                        .children(buttons),
                )
            });
        let hover = rgba(c.raised);
        let row = div()
            .id(("quickPickRow", index))
            .role(accesskit::Role::ListItem)
            .aria_label(item.label.clone())
            .aria_description(self.row_description(index, item, cx))
            .aria_selected(current)
            .size_full()
            .rounded(px(RADIUS))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, _, cx| this.press_row(index, cx)))
            .child(line)
            .map(|row| {
                if current {
                    row.bg(rgba(c.select))
                } else {
                    row.hover(move |row| row.bg(hover))
                }
            })
            .when(!item.detail.is_empty(), |row| {
                let (left, right) = if dir.is_rtl() {
                    (PADDING, ROW)
                } else {
                    (ROW, PADDING)
                };
                row.child(
                    div()
                        .absolute()
                        .top(px(20.0))
                        .left(px(left))
                        .right(px(right))
                        .truncate()
                        .text_align_by(&item.detail)
                        .text_size(px(SMALL_TEXT))
                        .text_color(rgba(c.muted))
                        .child(SharedString::from(item.detail.clone())),
                )
            })
            .when(current && c.high_contrast, |row| {
                row.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(RADIUS))
                        .border_1()
                        .border_color(rgba(c.accent)),
                )
            });
        Some(if item.tooltip.is_empty() {
            row.into_any_element()
        } else {
            row.hk_tooltip_after(item.tooltip.clone(), TIP_DELAY)
                .into_any_element()
        })
    }

    fn list(&self, c: &ControlColours, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let height = self.list_height();
        let from = -f32::from(self.scroll.offset().y);
        let mut content = div().relative().w_full();
        let mut top = 0.0;
        for (index, row) in self.model.rows().iter().enumerate() {
            let row_height = self.row_height(row);
            if top + row_height > from && top < from + height {
                let shown = match row {
                    QuickPickRow::Heading {
                        label,
                        first_heading,
                    } => Some(Self::heading(label, *first_heading, c, cx)),
                    QuickPickRow::Item { .. } => self.item(index, c, window, cx),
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
            .flex_none()
            .w_full()
            .h(px(height))
            .child(
                div()
                    .id("quickPickList")
                    .role(accesskit::Role::List)
                    .aria_label(self.accessible_name())
                    .key_context(RECORDS_KEYS_CONTEXT)
                    .track_focus(&self.list_focus)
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

    fn accessible_name(&self) -> SharedString {
        if self.options.accessible_name.is_empty() {
            self.options.title.clone().into()
        } else {
            self.options.accessible_name.clone().into()
        }
    }

    fn title_trailing(&self, c: &ControlColours, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut trailing = Vec::new();
        for (index, button) in self.options.title_buttons.iter().enumerate() {
            let pressed = QuickPickEvent::Button {
                button: button.id.clone(),
                item: None,
            };
            trailing.push(
                ToolButton::new(
                    ("quickPickTitleButton", index),
                    button.icon.clone(),
                    button.tooltip.clone(),
                )
                .no_focus()
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(pressed.clone())))
                .into_any_element(),
            );
        }
        if self.model.many() {
            let mut args = FluentArgs::new();
            args.set("count", self.model.picked_count());
            trailing.push(
                div()
                    .text_color(rgba(c.muted))
                    .child(text_with(cx, "quick-pick-picked-4bedd045", &args))
                    .into_any_element(),
            );
            trailing.push(
                Button::new("quickPickOk", text(cx, "quick-pick-ok"))
                    .primary()
                    .min_width(56.0)
                    .no_focus()
                    .on_click(cx.listener(|this, _, _, cx| this.choose(cx)))
                    .into_any_element(),
            );
        }
        trailing
    }
}

impl Render for QuickPick {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        keep_focus(window, cx);
        let c = ControlColours::active(cx);
        let place = self.options.place;
        let width = place.width(window);
        let trailing = self.title_trailing(&c, cx);
        let this = cx.entity().downgrade();
        let title = TitleRow {
            title: &self.options.title,
            step: &self.options.step,
            owner: &self.options.owner,
            back: self.options.back.then(|| {
                Rc::new(move |_: &_, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |_, cx| cx.emit(QuickPickEvent::Back));
                }) as _
            }),
            trailing,
            end_margin: 0.0,
        };
        let title = title.is_shown().then(|| title.render(&c, cx));
        let field = QuickField {
            id: "quickPickField",
            state: &self.field,
            label: self.accessible_name(),
            description: self.options.placeholder.clone().into(),
            busy: self.options.busy,
            error: false,
            trailing: None,
        }
        .render(&c, window, cx);
        let empty = Some(self.empty_text(cx))
            .filter(|empty| self.model.count() == 0 && !empty.is_empty())
            .map(|empty| note_row(empty, cx).text_color(rgba(c.muted)));
        let foot = (!self.options.foot.is_empty()).then(|| {
            note_row(self.options.foot.clone().into(), cx)
                .relative()
                .text_size(px(SMALL_TEXT))
                .text_color(rgba(c.muted))
                .child(rule(&c))
        });
        let height = 3.0 * PADDING
            + FIELD
            + self.list_height()
            + if title.is_some() { TITLE } else { 0.0 }
            + if empty.is_some() { ROW } else { 0.0 }
            + if foot.is_some() { ROW } else { 0.0 };
        let panel = quick_panel("quickPick", width, &c, cx)
            .h(px(height))
            .key_context(CONTROL_SCOPE_CONTEXT)
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.switch_focus(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                this.switch_focus(true, window, cx);
            }))
            .capture_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
            .children(title)
            .child(field)
            .child(div().h(px(PADDING)).flex_none())
            .child(self.list(&c, window, cx))
            .children(empty)
            .children(foot);
        place_panel(panel, place, width, height, window)
    }
}

fn note_row(text: SharedString, cx: &App) -> gpui::Div {
    div()
        .w_full()
        .h(px(ROW))
        .flex_none()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .px(px(PADDING))
        .child(div().truncate().child(text))
}

fn rule(c: &ControlColours) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(1.0))
        .bg(rgba(c.line))
}

/// `text` with the characters at `matched` in bold.
fn matched_text(text: &str, matched: &[usize]) -> StyledText {
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..HighlightStyle::default()
    };
    let highlights: Vec<(Range<usize>, HighlightStyle)> = text
        .char_indices()
        .enumerate()
        .filter(|(index, _)| matched.binary_search(index).is_ok())
        .map(|(_, (start, ch))| (start..start + ch.len_utf8(), bold))
        .collect();
    StyledText::new(text.to_owned()).with_highlights(highlights)
}

fn unavailable_text(item: &QuickPickItem, cx: &App) -> String {
    if item.disabled.is_empty() {
        return String::new();
    }
    let mut args = FluentArgs::new();
    args.set("arg1", item.disabled.clone());
    text_with(cx, "quick-pick-unavailable", &args).to_string()
}

fn join_parts(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::TestAppContext;

    use super::*;

    fn items() -> Vec<QuickPickItem> {
        let mut locked = QuickPickItem::new("locked", "Locked");
        locked.disabled = "Needs a video".to_owned();
        vec![
            QuickPickItem::separator("Files"),
            QuickPickItem::new("one", "Episode one"),
            QuickPickItem::new("two", "Episode two"),
            locked,
        ]
    }

    #[gpui::test]
    fn keys_type_move_choose_and_pick_many(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let (pick, cx) = cx.add_window_view(QuickPick::new);
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&events);
        cx.update(|_, cx| {
            cx.subscribe(&pick, move |_, event: &QuickPickEvent, _| {
                if !matches!(
                    event,
                    QuickPickEvent::Edited { .. } | QuickPickEvent::Current(_)
                ) {
                    log.borrow_mut().push(event.clone());
                }
            })
            .detach();
        });

        let accepted = |id: &str| vec![QuickPickEvent::Accepted(id.to_owned())];
        let picked = |ids: &[&str]| {
            vec![QuickPickEvent::Picked(
                ids.iter().map(|&id| id.to_owned()).collect(),
            )]
        };
        for (many, keys, expected, text) in [
            (false, "down enter", accepted("two"), ""),
            (false, "t w o enter", accepted("two"), "two"),
            (false, "up enter", vec![], ""),
            (false, "pagedown up enter", accepted("two"), ""),
            (
                false,
                "shift-enter",
                vec![QuickPickEvent::Secondary(Some("one".to_owned()))],
                "",
            ),
            (false, "alt-left", vec![QuickPickEvent::Back], ""),
            (false, "escape", vec![QuickPickEvent::Cancelled], ""),
            (
                true,
                "tab space down space enter",
                picked(&["one", "two"]),
                "",
            ),
            (
                true,
                "tab secondary-a home space enter",
                picked(&["two"]),
                "",
            ),
            (true, "tab space t w enter", picked(&["one"]), "tw"),
        ] {
            events.borrow_mut().clear();
            pick.update_in(cx, |pick, window, cx| {
                pick.change(
                    |model| {
                        *model = QuickPickModel::new();
                        model.set_many(many);
                        model.set_items(items());
                    },
                    cx,
                );
                let options = QuickPickOptions {
                    back: true,
                    ..QuickPickOptions::default()
                };
                pick.show(options, "", window, cx);
            });
            cx.run_until_parked();
            cx.simulate_keystrokes(keys);
            assert_eq!(*events.borrow(), expected, "{keys}");
            assert_eq!(
                cx.read(|cx| pick.read(cx).text().to_owned()),
                text,
                "{keys}"
            );
        }
    }
}
