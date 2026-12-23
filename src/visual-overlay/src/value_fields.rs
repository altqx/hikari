use std::collections::HashMap;

use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, Focusable as _, SharedString,
    Subscription, TextRun, Window, div, prelude::*, px,
};
use gpui_component::input::{Escape, InputEvent, InputState};
use hikari_shell::controls::{FieldAlign, TextField};
use hikari_theme::UiFont;

use crate::dialog_kit::InputsHome;
use crate::widgets::Palette;

const START_PADDING: f32 = 8.0;
const END_PADDING: f32 = 6.0;
const UNIT_SPACING: f32 = 4.0;
const HEIGHT: f32 = 24.0;

struct ValueField {
    input: Entity<InputState>,
    edited: bool,
    _events: Subscription,
}

pub(crate) struct ShownValue<'a> {
    pub(crate) name: &'a str,
    pub(crate) text: &'a str,
    pub(crate) label: SharedString,
    pub(crate) unit: &'a str,
    pub(crate) enabled: bool,
    pub(crate) width: Option<f32>,
}

pub(crate) trait HasValueFields: Sized + 'static {
    fn value_fields(&mut self) -> &mut ValueFields;
    fn value_focused(&mut self, _name: &str, _cx: &mut Context<Self>) {}
    fn value_entered(&mut self, name: &str, text: &str, cx: &mut Context<Self>);
    fn escape_without_edit(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        false
    }
}

#[derive(Default)]
pub(crate) struct ValueFields {
    home: InputsHome,
    fields: HashMap<String, ValueField>,
}

impl ValueFields {
    pub(crate) fn drop_edit(&mut self, name: &str) -> bool {
        self.fields
            .get_mut(name)
            .is_some_and(|field| std::mem::take(&mut field.edited))
    }

    pub(crate) fn drop_edits(&mut self) {
        for field in self.fields.values_mut() {
            field.edited = false;
        }
    }

    pub(crate) fn focus<V>(&self, name: &str, window: &mut Window, cx: &mut Context<V>) {
        if let Some(field) = self.fields.get(name) {
            let focus = field.input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    fn input<V: HasValueFields>(
        &mut self,
        name: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Entity<InputState> {
        if self.home.moves_to(window) {
            self.fields.clear();
        }
        let field = self.fields.entry(name.to_owned()).or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx));
            let name = name.to_owned();
            let events = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
                on_input_event(view, &name, &input, event, cx);
            });
            ValueField {
                input,
                edited: false,
                _events: events,
            }
        });
        let typing = field.edited || field.input.read(cx).is_composing();
        if !typing && field.input.read(cx).value() != text {
            let text = text.to_owned();
            field
                .input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        field.input.clone()
    }
}

fn on_input_event<V: HasValueFields>(
    view: &mut V,
    name: &str,
    input: &Entity<InputState>,
    event: &InputEvent,
    cx: &mut Context<V>,
) {
    match event {
        InputEvent::Change => {
            if let Some(field) = view.value_fields().fields.get_mut(name) {
                field.edited = true;
            }
        }
        InputEvent::PressEnter { .. } => {
            let text = input.read(cx).value();
            view.value_fields().drop_edit(name);
            view.value_entered(name, &text, cx);
        }
        InputEvent::Focus => view.value_focused(name, cx),
        InputEvent::Blur => {
            view.value_fields().drop_edit(name);
        }
    }
    cx.notify();
}

fn text_width(text: &str, window: &Window, cx: &App) -> f32 {
    let font = UiFont::current(cx);
    let run = TextRun {
        len: text.len(),
        font: gpui::font(font.family),
        ..TextRun::default()
    };
    let text = SharedString::from(text.to_owned());
    let line = window
        .text_system()
        .shape_line(text, font.size, &[run], None);
    f32::from(line.width).ceil()
}

struct Room {
    end_padding: f32,
    width: f32,
}

fn room_of(value: &ShownValue, window: &Window, cx: &App) -> Room {
    let unit = match value.unit {
        "" => 0.0,
        unit => text_width(unit, window, cx) + UNIT_SPACING,
    };
    let end_padding = END_PADDING + unit;
    let number = || text_width("-00000.00", window, cx) + START_PADDING + end_padding;
    Room {
        end_padding,
        width: value.width.unwrap_or_else(number),
    }
}

pub(crate) fn value_field_room(value: &ShownValue, window: &Window, cx: &App) -> AnyElement {
    let width = room_of(value, window, cx).width;
    div()
        .w(px(width))
        .h(px(HEIGHT))
        .flex_none()
        .into_any_element()
}

pub(crate) fn value_field<V: HasValueFields>(
    view: &mut V,
    value: ShownValue,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let Room { end_padding, width } = room_of(&value, window, cx);
    let mut fields = std::mem::take(view.value_fields());
    let input = fields.input(value.name, value.text, window, cx);
    *view.value_fields() = fields;
    let unit = div()
        .pr(px(END_PADDING - 2.0))
        .text_color(Palette::of(cx).muted)
        .child(SharedString::from(value.unit.to_owned()));
    let name = value.name.to_owned();
    div()
        .w(px(width))
        .flex_none()
        .capture_action(cx.listener(move |view, _: &Escape, window, cx| {
            if view.value_fields().drop_edit(&name) || view.escape_without_edit(window, cx) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .child(
            TextField::new(
                ElementId::Name(format!("visual-value-{}", value.name).into()),
                &input,
            )
            .align(FieldAlign::Right)
            .height(HEIGHT)
            .trailing(unit, end_padding)
            .disabled(!value.enabled)
            .aria_label(value.label)
            .aria_description(value.unit.to_owned()),
        )
        .into_any_element()
}
