use gpui::{
    App, AppContext as _, ClipboardItem, Context, DispatchPhase, Entity, EventEmitter, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollDelta, ScrollEvent, SharedString, Subscription, Window, canvas, div, prelude::*,
};
use gpui_component::input::{Backspace, Copy, Cut, Delete, InputEvent, InputState, Paste};
use hikari_editor_core::{
    TIME_FIELD_DIGITS, TimeCtrlForm, TimeFieldDrag, TimeFieldEdit, TimeFieldForm, TimeFieldMouse,
    TimeFieldState, backspace_time_field, begin_time_field_drag, drag_time_field,
    paste_into_time_field, to_utf8, to_utf16, type_into_time_field, wheel_time_field,
};
use hikari_shell::TextMenu;
use hikari_shell::controls::TextField;

const DRAG_DISTANCE: f64 = 10.0;
/// gpui reports three lines for one notch of a mouse wheel.
const LINES_PER_NOTCH: f32 = 3.0;
const PIXELS_PER_NOTCH: f32 = 15.0;

/// The user changed the field to a text its form holds, or finished with it.
pub struct TimeFieldChanged;

/// qt-final's `TimeField`: a time whose digits are typed over, or a whole number of frames.
pub struct TimeField {
    input: Entity<InputState>,
    frames: bool,
    label: SharedString,
    right_press: Option<RightPress>,
    part_of_notch: f32,
    _input: Subscription,
}

struct RightPress {
    at: Point<Pixels>,
    drag: TimeFieldDrag,
    moved: bool,
}

impl EventEmitter<TimeFieldChanged> for TimeField {}

fn form(frames: bool) -> TimeFieldForm {
    if frames {
        TimeFieldForm::Number
    } else {
        TimeFieldForm::Ass
    }
}

fn whole_pixels(at: Point<Pixels>) -> (i32, i32) {
    (f32::from(at.x) as i32, f32::from(at.y) as i32)
}

fn holds(frames: bool, text: &str) -> bool {
    if frames {
        text.len() <= TIME_FIELD_DIGITS && text.bytes().all(|b| b.is_ascii_digit())
    } else {
        paste_into_time_field(form(false), &TimeFieldState::default(), &to_utf16(text)).changed
    }
}

impl TimeField {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let changes = cx.subscribe(&input, |_, _, event, cx| match event {
            InputEvent::Change | InputEvent::Blur | InputEvent::PressEnter { .. } => {
                cx.emit(TimeFieldChanged);
            }
            InputEvent::Focus => {}
        });
        Self {
            input,
            frames: false,
            label: SharedString::default(),
            right_press: None,
            part_of_notch: 0.0,
            _input: changes,
        }
    }

    pub fn text(&self, cx: &App) -> SharedString {
        self.input.read(cx).value()
    }

    pub fn set_label(&mut self, label: SharedString, cx: &mut Context<Self>) {
        if self.label != label {
            self.label = label;
            cx.notify();
        }
    }

    pub fn show(&mut self, text: &str, frames: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.frames = frames;
        self.input.update(cx, |input, cx| {
            input.set_validator(move |text, _| holds(frames, text), cx);
            if input.value().as_ref() != text {
                input.set_value(text.to_owned(), window, cx);
            }
        });
    }

    fn state(&self, cx: &App) -> TimeFieldState {
        let input = self.input.read(cx);
        let selected = input.selected_range();
        TimeFieldState::from_str(&input.value(), selected.start, selected.end)
    }

    fn take(&mut self, edit: TimeFieldEdit, window: &mut Window, cx: &mut Context<Self>) {
        let text = to_utf8(&edit.state.text);
        self.input.update(cx, |input, cx| {
            if input.value().as_ref() != text.as_str() {
                input.set_value(text, window, cx);
            }
            let selected = edit.state.selection_start..edit.state.selection_end;
            input.set_selected_range(selected, cx);
        });
        if edit.changed {
            cx.emit(TimeFieldChanged);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = &event.keystroke.modifiers;
        let mut typed = event
            .keystroke
            .key_char
            .as_deref()
            .unwrap_or("")
            .encode_utf16();
        let (Some(unit), None) = (typed.next(), typed.next()) else {
            return;
        };
        // AltGr arrives as Ctrl+Alt.
        if unit < u16::from(b' ') || held.control != held.alt || held.platform {
            return;
        }
        let edit = type_into_time_field(form(self.frames), &self.state(cx), unit);
        self.take(edit, window, cx);
        cx.stop_propagation();
    }

    fn on_backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if !self.frames {
            let edit = backspace_time_field(&self.state(cx));
            self.take(edit, window, cx);
            cx.stop_propagation();
        }
    }

    fn on_delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if !self.frames {
            cx.stop_propagation();
        }
    }

    fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let pasted = cx.read_from_clipboard().and_then(|item| item.text());
        let pasted = to_utf16(&pasted.unwrap_or_default());
        let edit = paste_into_time_field(form(self.frames), &self.state(cx), &pasted);
        self.take(edit, window, cx);
        cx.stop_propagation();
    }

    fn copy_whole_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.frames {
            self.input
                .update(cx, |input, cx| input.select_all(window, cx));
            let text = self.text(cx).to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.stop_propagation();
        }
    }

    fn on_wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let turned = match event.delta {
            ScrollDelta::Lines(lines) => lines.y / LINES_PER_NOTCH,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / PIXELS_PER_NOTCH,
        };
        if turned * self.part_of_notch < 0.0 {
            self.part_of_notch = 0.0;
        }
        self.part_of_notch += turned;
        let notches = self.part_of_notch.trunc();
        self.part_of_notch -= notches;
        let column = self.character_under(event.position, cx);
        let text = to_utf16(&self.text(cx));
        if let Some(text) = wheel_time_field(self.mouse(), &text, column, notches as i32) {
            self.step_to(text, window, cx);
        }
        cx.stop_propagation();
    }

    fn mouse(&self) -> TimeFieldMouse {
        TimeFieldMouse {
            form: TimeCtrlForm::Ass,
            frames: self.frames,
        }
    }

    fn character_under(&self, at: Point<Pixels>, cx: &App) -> usize {
        let input = self.input.read(cx);
        let (nearest_gap, _) = input.index_for_mouse_position(at);
        let gap_is_right_of_mouse = input
            .range_to_bounds(&(nearest_gap..nearest_gap))
            .is_some_and(|gap| gap.origin.x > at.x);
        nearest_gap.saturating_sub(usize::from(gap_is_right_of_mouse))
    }

    fn step_to(&mut self, text: Vec<u16>, window: &mut Window, cx: &mut Context<Self>) {
        let mut state = self.state(cx);
        state.selection_start = state.selection_start.min(text.len());
        state.selection_end = state.selection_end.min(text.len());
        state.text = text;
        let edit = TimeFieldEdit {
            state,
            changed: true,
            bell: false,
        };
        self.take(edit, window, cx);
    }

    fn on_right_press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let column = self.character_under(event.position, cx);
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_selected_range(column..column, cx);
        });
        let (x, y) = whole_pixels(event.position);
        let text = to_utf16(&self.text(cx));
        self.right_press = Some(RightPress {
            at: event.position,
            drag: begin_time_field_drag(self.mouse(), &text, column, x, y),
            moved: false,
        });
        cx.stop_propagation();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let still_held = event.pressed_button == Some(MouseButton::Right);
        let Some(mut press) = self.right_press.take().filter(|_| still_held) else {
            return;
        };
        let (x, y) = whole_pixels(event.position);
        let next = drag_time_field(self.mouse(), &mut press.drag, x, y);
        press.moved |= next.is_some() || (event.position - press.at).magnitude() >= DRAG_DISTANCE;
        self.right_press = Some(press);
        if let Some(text) = next {
            self.step_to(text, window, cx);
        }
    }

    fn open_menu_unless_dragged(
        &mut self,
        event: &MouseUpEvent,
        menu: &TextMenu<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Right {
            return;
        }
        if let Some(press) = self.right_press.take() {
            if !press.moved {
                menu.open(window, cx);
            }
            cx.stop_propagation();
        }
    }

    fn mouse_moves_anywhere_in_window(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let field = cx.entity();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        field.update(cx, |field, cx| field.on_mouse_move(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

impl gpui::Focusable for TimeField {
    fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for TimeField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = TextMenu::new(&self.input, window, cx);
        let field = TextField::new("time-field-text", &self.input)
            .aria_label(self.label.clone())
            .text_menu(&menu);
        div()
            .id("time-field")
            .w_full()
            .capture_key_down(cx.listener(Self::on_key))
            .capture_action(cx.listener(Self::on_backspace))
            .capture_action(cx.listener(Self::on_delete))
            .capture_action(cx.listener(Self::on_paste))
            .capture_action(cx.listener(|this, _: &Copy, window, cx| {
                this.copy_whole_time(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &Cut, window, cx| {
                this.copy_whole_time(window, cx);
            }))
            .on_scroll(cx.listener(Self::on_wheel))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_press))
            .capture_any_mouse_up(cx.listener(move |this, event, window, cx| {
                this.open_menu_unless_dragged(event, &menu, window, cx);
            }))
            .child(self.mouse_moves_anywhere_in_window(cx))
            .child(field)
    }
}
