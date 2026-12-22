use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Render, ScrollStrategy, SharedString,
    Subscription, UniformListScrollHandle, Window, accesskit, anchored, canvas, deferred, div,
    point, prelude::*, px, size, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::controls::{
    ComboBox, ControlColours, FieldLook, FocusNext, FocusPrevious, ScrollBar, TextField,
    field_frame, mark_focused_as_tab, over, paint_chevron, popover_surface, rgba, visual_focus,
};
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _};
use hikari_theme::UiFont;

use super::model::tr;

const FILTERED_ABOVE: usize = 10;
const PAGE: isize = 8;
const PADDING: f32 = 4.0;
const GAP: f32 = 2.0;
const POPUP_WIDTH: f32 = 180.0;
const POPUP_HEIGHT: f32 = 320.0;
const LIST_HEIGHT: f32 = 260.0;
const FILTER_HEIGHT: f32 = 24.0;

pub struct Picked(pub usize);

struct OpenList {
    matches: Vec<usize>,
    row: usize,
    scroll: UniformListScrollHandle,
    filter: Option<(Entity<InputState>, Subscription)>,
}

/// qt-final's script dialog drop-down: a combo box whose list filters as you type when it is long.
pub struct ScriptDropdown {
    items: Rc<[SharedString]>,
    selected: Option<usize>,
    text: SharedString,
    name: SharedString,
    dir: LayoutDirection,
    focus: FocusHandle,
    face: Rc<Cell<Option<Bounds<Pixels>>>>,
    list: Option<OpenList>,
}

impl EventEmitter<Picked> for ScriptDropdown {}

impl Focusable for ScriptDropdown {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

fn matching(items: &[SharedString], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    (0..items.len())
        .filter(|&index| filter.is_empty() || items[index].to_lowercase().contains(&filter))
        .collect()
}

fn typed(event: &KeyDownEvent) -> Option<&str> {
    let modifiers = event.keystroke.modifiers;
    event.keystroke.key_char.as_deref().filter(|text| {
        !modifiers.control
            && !modifiers.alt
            && !modifiers.platform
            && text.chars().count() == 1
            && *text > " "
    })
}

impl ScriptDropdown {
    pub fn new(
        items: &[String],
        name: String,
        dir: LayoutDirection,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            items: items.iter().map(SharedString::from).collect(),
            selected: None,
            text: SharedString::default(),
            name: name.into(),
            dir,
            focus: cx.focus_handle().tab_stop(true),
            face: Rc::default(),
            list: None,
        }
    }

    pub fn show(&mut self, selected: Option<usize>, text: &str, cx: &mut Context<Self>) {
        if self.selected != selected || self.text != text {
            self.selected = selected;
            self.text = SharedString::from(text.to_owned());
            cx.notify();
        }
    }

    pub fn is_open(&self) -> bool {
        self.list.is_some()
    }

    fn filters(&self) -> bool {
        self.items.len() > FILTERED_ABOVE
    }

    fn open(&mut self, filter: &str, window: &mut Window, cx: &mut Context<Self>) {
        let matches = matching(&self.items, filter);
        let row = matches
            .iter()
            .position(|index| Some(*index) == self.selected)
            .filter(|_| filter.is_empty())
            .unwrap_or(0);
        let field = self.filters().then(|| {
            let state = cx.new(|cx| {
                let mut state =
                    InputState::new(window, cx).placeholder(tr("automation-type-to-filter"));
                state.set_value(SharedString::from(filter.to_owned()), window, cx);
                state
            });
            let focus = state.read(cx).focus_handle(cx);
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
            let changes = cx.subscribe(&state, |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(list) = &mut this.list
                {
                    list.matches = matching(&this.items, &state.read(cx).value());
                    list.row = 0;
                    list.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            });
            (state, changes)
        });
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(row, ScrollStrategy::Top);
        self.list = Some(OpenList {
            matches,
            row,
            scroll,
            filter: field,
        });
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.list.take()
            && list.filter.is_some()
        {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.text = self.items[index].clone();
        cx.emit(Picked(index));
        cx.notify();
    }

    fn pick(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.list.as_ref().and_then(|l| l.matches.get(row).copied());
        if let Some(index) = picked {
            self.select(index, cx);
        }
        self.close(window, cx);
    }

    fn move_row(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(list) = &mut self.list
            && !list.matches.is_empty()
        {
            let last = list.matches.len() - 1;
            self.show_row(|row| row.saturating_add_signed(delta).min(last), cx);
        }
    }

    fn show_row(&mut self, change: impl FnOnce(usize) -> usize, cx: &mut Context<Self>) {
        if let Some(list) = &mut self.list {
            list.row = change(list.row);
            list.scroll
                .scroll_to_item(list.row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// The next item after `from` that starts with `letter`, as an index into `rows`.
    fn starting_with(&self, rows: &[usize], from: Option<usize>, letter: &str) -> Option<usize> {
        let letter = letter.to_lowercase();
        let first = from.map_or(0, |row| row + 1);
        (0..rows.len())
            .map(|step| (first + step) % rows.len())
            .find(|&row| self.items[rows[row]].to_lowercase().starts_with(&letter))
    }

    fn list_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(list) = &self.list else {
            return false;
        };
        let row = list.row;
        match event.keystroke.key.as_str() {
            "up" => self.move_row(-1, cx),
            "down" => self.move_row(1, cx),
            "pageup" => self.move_row(-PAGE, cx),
            "pagedown" => self.move_row(PAGE, cx),
            "enter" => self.pick(row, window, cx),
            "space" if list.filter.is_none() => self.pick(row, window, cx),
            "escape" => self.close(window, cx),
            _ => {
                let Some(letter) = typed(event).filter(|_| list.filter.is_none()) else {
                    return false;
                };
                if let Some(row) = self.starting_with(&list.matches, Some(row), letter) {
                    self.show_row(|_| row, cx);
                }
            }
        }
        true
    }

    fn closed_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(last) = self.items.len().checked_sub(1) else {
            return false;
        };
        let next = match event.keystroke.key.as_str() {
            "space" => {
                self.open("", window, cx);
                return true;
            }
            "up" | "down" if event.keystroke.modifiers.alt => {
                self.open("", window, cx);
                return true;
            }
            "up" => Some(self.selected.map_or(0, |i| i.saturating_sub(1))),
            "down" => Some(self.selected.map_or(0, |i| (i + 1).min(last))),
            "home" => Some(0),
            "end" => Some(last),
            _ => {
                let Some(letter) = typed(event) else {
                    return false;
                };
                if self.filters() {
                    self.open(letter, window, cx);
                    return true;
                }
                let rows: Vec<usize> = (0..=last).collect();
                self.starting_with(&rows, self.selected, letter)
            }
        };
        if let Some(index) = next.filter(|index| Some(*index) != self.selected) {
            self.select(index, cx);
        }
        true
    }

    fn tab_out(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        window.focus(&self.focus, cx);
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        mark_focused_as_tab(window, cx);
        cx.stop_propagation();
    }

    fn popup(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.list.as_ref()?;
        let face = self.face.get()?;
        let c = ControlColours::active(cx);
        let row_height = f32::from(UiFont::label_height(cx)) + 12.0;
        let content = row_height * list.matches.len() as f32;
        let chrome = 2.0 * PADDING
            + if list.filter.is_some() {
                FILTER_HEIGHT + PADDING
            } else {
                0.0
            };
        let viewport = window.viewport_size();
        let below = f32::from(viewport.height - face.bottom()) - GAP - 4.0;
        let above = f32::from(face.top()) - GAP - 4.0;
        let wanted = (content.min(LIST_HEIGHT) + chrome).min(POPUP_HEIGHT);
        let upwards = above > below && wanted > below;
        let height = wanted.min(if upwards { above } else { below }.max(60.0));
        let width = f32::from(face.size.width)
            .max(POPUP_WIDTH)
            .min(f32::from(viewport.width - face.left()) - 8.0)
            .max(60.0);
        let y = if upwards {
            face.top() - px(GAP + height)
        } else {
            face.bottom() + px(GAP)
        };

        let current = list.row;
        let dir = self.dir;
        let rows = uniform_list(
            "dropdownList",
            list.matches.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(list) = &this.list else {
                    return Vec::new();
                };
                range
                    .map(|row| {
                        let index = list.matches[row];
                        let text = this.items[index].clone();
                        let lit = row == current;
                        div()
                            .id(("dropdownRow", row))
                            .role(accesskit::Role::ListBoxOption)
                            .aria_label(text.clone())
                            .aria_selected(this.selected == Some(index))
                            .w_full()
                            .h(px(row_height))
                            .px(px(6.0))
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .bg(rgba(if lit { c.accent } else { c.field }))
                            .text_color(rgba(if lit { c.on_accent } else { c.text }))
                            .child(div().min_w_0().truncate().child(text))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pick(row, window, cx);
                            }))
                            .into_any_element()
                    })
                    .collect()
            }),
        )
        .track_scroll(&list.scroll)
        .size_full();

        let outside = self.face.clone();
        let filter = list.filter.as_ref().map(|(state, _)| {
            div()
                .flex_none()
                .mb(px(PADDING))
                .child(TextField::new("dropdownFilter", state))
        });
        let overflows = content > height - chrome + 0.5;
        let surface = popover_surface(&c)
            .id("dropdownPopup")
            .occlude()
            .role(accesskit::Role::ListBox)
            .aria_label(self.name.clone())
            .w(px(width))
            .h(px(height))
            .p(px(PADDING - 1.0))
            .flex()
            .flex_col()
            .on_mouse_down_out(
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if !outside
                        .get()
                        .is_some_and(|face| face.contains(&event.position))
                    {
                        this.close(window, cx);
                    }
                }),
            )
            .capture_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.tab_out(false, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                this.tab_out(true, window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.list_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .children(filter)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(rows)
                    .when(overflows, |view| {
                        let handle = list.scroll.0.borrow().base_handle.clone();
                        view.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right_0()
                                .child(ScrollBar::vertical("dropdownBar", &handle)),
                        )
                    }),
            );
        Some(
            deferred(anchored().position(point(face.left(), y)).child(surface))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

impl Render for ScriptDropdown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let open = self.list.is_some();
        let look = FieldLook {
            editing: open,
            keyboard_focus: visual_focus(&self.focus, window, cx),
            hover_fill: Some(over(c.hover, Some(c.raised))),
            ..FieldLook::default()
        };
        let recorder = self.face.clone();
        let rtl = self.dir.is_rtl();
        let chevron = rgba(c.muted);
        let (start, end) = if rtl { (30.0, 12.0) } else { (12.0, 30.0) };
        let down = over(c.pressed, Some(c.raised));
        let face = field_frame(look, &c)
            .id("dropdownFace")
            .track_focus(&self.focus)
            .a11y_combobox(self.name.clone(), self.text.clone(), open)
            .w_full()
            .min_w(px(ComboBox::MIN_WIDTH))
            .bg(rgba(c.raised))
            .active(move |s| s.bg(rgba(down)))
            .pl(px(start - 1.0))
            .pr(px(end - 1.0))
            .text_color(rgba(c.text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_align_for(self.dir)
                    .child(self.text.clone()),
            )
            .child(
                canvas(
                    move |bounds, _, _| recorder.set(Some(bounds)),
                    move |bounds, _, window, _| {
                        let x = if rtl {
                            bounds.left() + px(8.0)
                        } else {
                            bounds.right() - px(18.0)
                        };
                        let y = bounds.top() + (bounds.size.height - px(5.0)) / 2.0;
                        let at = Bounds::new(point(x, y), size(px(10.0), px(5.0)));
                        paint_chevron(window, at, false, chevron);
                    },
                )
                .absolute()
                .inset(px(-1.0)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    if this.list.is_some() {
                        this.close(window, cx);
                    } else {
                        this.open("", window, cx);
                    }
                    window.prevent_default();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let handled = if this.list.is_some() {
                    this.list_key(event, window, cx)
                } else {
                    this.closed_key(event, window, cx)
                };
                if handled {
                    cx.stop_propagation();
                }
            }));
        div()
            .relative()
            .w_full()
            .child(face)
            .children(self.popup(window, cx))
    }
}
