use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, Focusable as _, IntoElement,
    KeyDownEvent, Render, ScrollDelta, ScrollWheelEvent, SharedString, Subscription, Window, div,
    prelude::*,
};
use gpui_component::input::{Backspace, Copy, Cut, Delete, InputEvent, InputState, Paste};
use hikari_editor_core::{
    TIME_FIELD_DIGITS, TimeCtrlForm, TimeFieldEdit, TimeFieldForm, TimeFieldMouse, TimeFieldState,
    backspace_time_field, paste_into_time_field, to_utf8, to_utf16, type_into_time_field,
    wheel_time_field,
};
use hikari_shell::controls::TextField;

/// The user changed the field to a text its form holds, or finished with it.
pub struct TimeFieldChanged;

/// qt-final's `TimeField`: a time whose digits are typed over, or a whole number of frames.
pub struct TimeField {
    input: Entity<InputState>,
    frames: bool,
    label: SharedString,
    _input: Subscription,
}

impl EventEmitter<TimeFieldChanged> for TimeField {}

fn form(frames: bool) -> TimeFieldForm {
    if frames {
        TimeFieldForm::Number
    } else {
        TimeFieldForm::Ass
    }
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
            _input: changes,
        }
    }

    pub fn text(&self, cx: &gpui::App) -> SharedString {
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

    fn state(&self, cx: &gpui::App) -> TimeFieldState {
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

    fn on_wheel(&mut self, event: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let notches = match event.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 20.0,
        } as i32;
        let input = self.input.read(cx);
        let (column, _) = input.index_for_mouse_position(event.position);
        let mouse = TimeFieldMouse {
            form: TimeCtrlForm::Ass,
            frames: self.frames,
        };
        if let Some(text) = wheel_time_field(mouse, &to_utf16(&input.value()), column, notches) {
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
        cx.stop_propagation();
    }
}

impl gpui::Focusable for TimeField {
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for TimeField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .on_scroll_wheel(cx.listener(Self::on_wheel))
            .child(TextField::new("time-field-text", &self.input).aria_label(self.label.clone()))
    }
}
