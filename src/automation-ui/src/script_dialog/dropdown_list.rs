use gpui::{
    AnyWindowHandle, App, Context, Entity, FocusHandle, Focusable as _, FontWeight, KeyDownEvent,
    Pixels, Render, ScrollStrategy, SharedString, Size, Subscription, UniformListScrollHandle,
    WeakEntity, Window, accesskit, div, prelude::*, px, size, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{
    ControlColours, FocusNext, FocusPrevious, ScrollBar, TextField, control_scope, popover_surface,
    rgba,
};
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _, widest_text};
use hikari_theme::{UiFont, UiFontStyled as _};

use super::dropdown::{ScriptDropdown, starting_with, typed};
use super::model::tr;

const FILTERED_ABOVE: usize = 10;
const PAGE: isize = 8;
const PADDING: f32 = 4.0;
const ROW_PADDING: f32 = 6.0;
const LEAST_WIDTH: f32 = 180.0;
const FILTER_HEIGHT: f32 = 24.0;
const SCROLL_BAR_ROOM: f32 = 12.0;

/// What a [`DropdownList`] shows.
pub(super) struct ListContent {
    pub items: std::rc::Rc<[SharedString]>,
    pub selected: Option<usize>,
    pub name: SharedString,
    pub dir: LayoutDirection,
}

/// The open list of a [`ScriptDropdown`], in its own window.
pub(super) struct DropdownList {
    owner: WeakEntity<ScriptDropdown>,
    host: AnyWindowHandle,
    content: ListContent,
    focus: FocusHandle,
    matches: Vec<usize>,
    row: usize,
    scroll: UniformListScrollHandle,
    filter: Option<(Entity<InputState>, Subscription)>,
}

pub(super) fn has_filter(items: &[SharedString]) -> bool {
    items.len() > FILTERED_ABOVE
}

fn row_height(cx: &App) -> f32 {
    f32::from(UiFont::label_height(cx)) + 12.0
}

fn height_for(rows: usize, filter: bool, cx: &App) -> Pixels {
    let filter = if filter { FILTER_HEIGHT + PADDING } else { 0.0 };
    px(row_height(cx) * rows as f32 + 2.0 * PADDING + filter)
}

/// The room a list of all `items` takes.
pub(super) fn room_for(items: &[SharedString], window: &Window, cx: &App) -> Size<Pixels> {
    let text = f32::from(widest_text(items, FontWeight::NORMAL, window, cx));
    size(
        px((text + 2.0 * (ROW_PADDING + PADDING) + SCROLL_BAR_ROOM).max(LEAST_WIDTH)),
        height_for(items.len(), has_filter(items), cx),
    )
}

/// The height the list of `items` has under `filter`.
pub(super) fn height_with(filter: &str, items: &[SharedString], cx: &App) -> Pixels {
    height_for(matching(items, filter).len(), has_filter(items), cx)
}

/// What a key adds to the filter.
pub(super) fn filter_text(event: &KeyDownEvent) -> Option<&str> {
    typed(event).or_else(|| (event.keystroke.key == "space").then_some(" "))
}

/// For letters that joined the filter after the window got its size and before it opened.
fn fit_when_shown(window: &Window, cx: &mut Context<DropdownList>) {
    let this = cx.weak_entity();
    window.on_next_frame(move |window, cx| {
        let _ = this.update(cx, |this, cx| this.fit(window, cx));
    });
}

fn matching(items: &[SharedString], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    (0..items.len())
        .filter(|&index| filter.is_empty() || items[index].to_lowercase().contains(&filter))
        .collect()
}

impl DropdownList {
    pub fn new(
        owner: WeakEntity<ScriptDropdown>,
        host: AnyWindowHandle,
        content: ListContent,
        filter: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let matches = matching(&content.items, filter);
        let row = matches
            .iter()
            .position(|index| Some(*index) == content.selected)
            .filter(|_| filter.is_empty())
            .unwrap_or(0);
        let field = has_filter(&content.items).then(|| {
            let state = cx.new(|cx| {
                let mut state =
                    InputState::new(window, cx).placeholder(tr("automation-type-to-filter"));
                state.set_value(SharedString::from(filter.to_owned()), window, cx);
                state
            });
            let changes = cx.subscribe_in(
                &state,
                window,
                |this, state, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let filter = state.read(cx).value();
                        this.filter_by(&filter, window, cx);
                    }
                },
            );
            (state, changes)
        });
        let focus = cx.focus_handle();
        let first = match &field {
            Some((state, _)) => state.read(cx).focus_handle(cx),
            None => focus.clone(),
        };
        window.focus(&first, cx);
        if !filter.is_empty() {
            fit_when_shown(window, cx);
        }
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(row, ScrollStrategy::Top);
        Self {
            owner,
            host,
            content,
            focus,
            matches,
            row,
            scroll,
            filter: field,
        }
    }

    fn filter_by(&mut self, filter: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.matches = matching(&self.content.items, filter);
        self.row = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.fit(window, cx);
        cx.notify();
    }

    fn fit(&self, window: &mut Window, cx: &App) {
        if let Some(own) = (self.owner.upgrade()).and_then(|owner| owner.read(cx).list_window()) {
            own.fit(height_for(self.matches.len(), true, cx), window);
        }
    }

    fn pick(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&index) = self.matches.get(row) {
            let _ = self.owner.update(cx, |owner, cx| owner.select(index, cx));
        }
        window.remove_window();
    }

    fn move_row(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(last) = self.matches.len().checked_sub(1) {
            self.show_row(self.row.saturating_add_signed(delta).min(last), cx);
        }
    }

    fn show_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.row = row;
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match event.keystroke.key.as_str() {
            "up" => self.move_row(-1, cx),
            "down" => self.move_row(1, cx),
            "pageup" => self.move_row(-PAGE, cx),
            "pagedown" => self.move_row(PAGE, cx),
            "enter" => self.pick(self.row, window, cx),
            "space" if self.filter.is_none() => self.pick(self.row, window, cx),
            "escape" => window.remove_window(),
            _ => {
                let Some(letter) = typed(event).filter(|_| self.filter.is_none()) else {
                    return false;
                };
                let items = &self.content.items;
                if let Some(row) = starting_with(items, &self.matches, Some(self.row), letter) {
                    self.show_row(row, cx);
                }
            }
        }
        true
    }

    /// A key that still reached the dialog because this window had no focus yet.
    pub fn early_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.key(event, window, cx) {
            return;
        }
        if let (Some(text), Some((field, _))) = (filter_text(event), &self.filter) {
            let filter = field.update(cx, |field, cx| {
                field.insert(text.to_owned(), window, cx);
                field.value()
            });
            self.filter_by(&filter, window, cx);
        }
    }

    fn tab_out(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        let owner = self.owner.clone();
        let _ = self.host.update(cx, |_, window, cx| {
            owner.update(cx, |owner, cx| owner.leave(back, window, cx))
        });
        cx.stop_propagation();
    }

    fn rows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let height = row_height(cx);
        uniform_list(
            "dropdownList",
            self.matches.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|row| {
                        let index = this.matches[row];
                        let text = this.content.items[index].clone();
                        let lit = row == this.row;
                        div()
                            .id(("dropdownRow", row))
                            .role(accesskit::Role::ListBoxOption)
                            .aria_label(text.clone())
                            .aria_selected(this.content.selected == Some(index))
                            .when(lit, |row| row.aria_active_descendant())
                            .w_full()
                            .h(px(height))
                            .px(px(ROW_PADDING))
                            .flex()
                            .flex_row_for(this.content.dir)
                            .items_center()
                            .cursor_pointer()
                            .bg(rgba(if lit { c.accent } else { c.field }))
                            .when(!lit, |row| row.hover(move |s| s.bg(rgba(c.hover))))
                            .text_color(rgba(if lit { c.on_accent } else { c.text }))
                            .child(div().min_w_0().truncate().child(text))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick(row, window, cx);
                            }))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
    }
}

impl Render for DropdownList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let filter = self.filter.as_ref().map(|(state, _)| {
            div()
                .flex_none()
                .mb(px(PADDING))
                .child(TextField::new("dropdownFilter", state))
        });
        let handle = self.scroll.0.borrow().base_handle.clone();
        control_scope(popover_surface(&c))
            .id("dropdownPopup")
            .role(accesskit::Role::ListBox)
            .aria_label(self.content.name.clone())
            .track_focus(&self.focus)
            .size_full()
            .rounded_none()
            .ui_font(cx)
            .p(px(PADDING - 1.0))
            .flex()
            .flex_col()
            .capture_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.tab_out(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                this.tab_out(true, window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(filter)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(self.rows(cx))
                    .child(ScrollBar::vertical("dropdownBar", &handle).at_edge()),
            )
    }
}
