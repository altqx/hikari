use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    Bounds, Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton,
    Pixels, Render, SharedString, Window, canvas, div, point, prelude::*, px, size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::controls::{
    ComboBox, ControlColours, FieldLook, field_frame, mark_focused_as_tab, over, paint_chevron,
    rgba, tab_focused,
};
use hikari_shell::{LayoutDirection, ListPlace, ListWindow, LocaleDirectionExt as _};

use super::dropdown_list::{
    DropdownList, ListContent, filter_text, has_filter, height_with, room_for,
};

const GAP: f32 = 2.0;

pub struct Picked(pub usize);

struct OpenList {
    window: ListWindow,
    filter: Rc<RefCell<String>>,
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

/// The next of `rows` after `from` whose item starts with `letter`.
pub(super) fn starting_with(
    items: &[SharedString],
    rows: &[usize],
    from: Option<usize>,
    letter: &str,
) -> Option<usize> {
    let letter = letter.to_lowercase();
    let first = from.map_or(0, |row| row + 1);
    (0..rows.len())
        .map(|step| (first + step) % rows.len())
        .find(|&row| items[rows[row]].to_lowercase().starts_with(&letter))
}

pub(super) fn typed(event: &KeyDownEvent) -> Option<&str> {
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
        cx.on_release(|this, cx| {
            if let Some(list) = &this.list {
                list.window.close(cx);
            }
        })
        .detach();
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

    pub(super) fn list_window(&self) -> Option<ListWindow> {
        self.list.as_ref().map(|list| list.window.clone())
    }

    fn open(&mut self, filter: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(face) = self.face.get() else {
            return;
        };
        let place = ListPlace {
            face,
            wanted: room_for(&self.items, window, cx),
            height_at_first: height_with(filter, &self.items, cx),
            gap: px(GAP),
        };
        let content = ListContent {
            items: Rc::clone(&self.items),
            selected: self.selected,
            name: self.name.clone(),
            dir: self.dir,
        };
        let filter = Rc::new(RefCell::new(filter.to_owned()));
        let typed = Rc::clone(&filter);
        let (owner, host) = (cx.weak_entity(), window.window_handle());
        let closed = owner.clone();
        let window = ListWindow::open(
            place,
            move |window, cx| DropdownList::new(owner, host, content, &typed.borrow(), window, cx),
            move |cx| {
                let _ = closed.update(cx, |this, cx| {
                    this.list = None;
                    cx.notify();
                });
            },
            window,
            cx,
        );
        self.list = Some(OpenList { window, filter });
        cx.notify();
    }

    /// Opens the list once the dialog has scrolled its newly focused control into view, which it
    /// does in the first of the next two frames.
    fn open_when_in_view(&self, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.list.is_none() {
                        this.open("", window, cx);
                    }
                });
            });
        });
        window.refresh();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(list) = self.list.take() {
            list.window.close(cx);
            cx.notify();
        }
    }

    /// Hands a key to the open list, whose window may not have the focus yet.
    fn early_key(&self, list: &OpenList, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let own = list.window.window();
        let Some(own) = own.and_then(|own| own.downcast::<DropdownList>()) else {
            if has_filter(&self.items) {
                (list.filter.borrow_mut()).push_str(filter_text(event).unwrap_or_default());
            }
            return;
        };
        let event = event.clone();
        cx.defer(move |cx| {
            let _ = own.update(cx, |list, window, cx| list.early_key(&event, window, cx));
        });
    }

    pub(super) fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = Some(index);
        self.text = self.items[index].clone();
        cx.emit(Picked(index));
        cx.notify();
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
                if has_filter(&self.items) {
                    self.open(letter, window, cx);
                    return true;
                }
                let rows: Vec<usize> = (0..=last).collect();
                starting_with(&self.items, &rows, self.selected, letter)
            }
        };
        if let Some(index) = next.filter(|index| Some(*index) != self.selected) {
            self.select(index, cx);
        }
        true
    }

    pub(super) fn leave(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if back {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        mark_focused_as_tab(window, cx);
    }
}

impl Render for ScriptDropdown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let open = self.list.is_some();
        let look = FieldLook {
            editing: open,
            keyboard_focus: tab_focused(&self.focus, window, cx),
            hover_fill: Some(over(c.hover, Some(c.raised))),
            ..FieldLook::default()
        };
        let recorder = self.face.clone();
        let this = cx.weak_entity();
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
            .cursor_pointer()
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
                    move |bounds, _, cx| {
                        if recorder.replace(Some(bounds)) != Some(bounds) && open {
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |this, cx| this.close(cx));
                            });
                        }
                    },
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
                    if this.list.is_some() {
                        this.close(cx);
                    } else if this.focus.is_focused(window) {
                        this.open("", window, cx);
                    } else {
                        window.focus(&this.focus, cx);
                        this.open_when_in_view(window, cx);
                    }
                    window.prevent_default();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let handled = match &this.list {
                    Some(list) => {
                        this.early_key(list, event, cx);
                        true
                    }
                    None => this.closed_key(event, window, cx),
                };
                if handled {
                    cx.stop_propagation();
                }
            }))
            .when(open, |face| {
                face.on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
            });
        div().relative().w_full().child(face)
    }
}
