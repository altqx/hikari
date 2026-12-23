use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, IntoElement, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::controls::{Button, TextField, rgba};
use hikari_shell::{
    DialogWindowHandle, I18nHandle, LayoutDirection, LocaleDirectionExt as _, program_direction,
};
use hikari_theme::{Colour, UiFont};

pub(crate) type DialogHandle = Rc<RefCell<Option<DialogWindowHandle>>>;

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => SharedString::from(i18n.0.read(cx).get(id).into_owned()),
        None => SharedString::from(id.to_owned()),
    }
}

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, FluentValue<'static>)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    i18n.0.read(cx).format(id, &fluent)
}

pub(crate) fn push_button(
    id: impl Into<ElementId>,
    text: SharedString,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id, text).disabled(!enabled);
    if primary { button.primary() } else { button }
}

/// Children keep their own width and stand where a line starts.
pub(crate) fn column(gap: f32, dir: LayoutDirection) -> Div {
    let column = div().flex().flex_col().gap(px(gap)).text_align_for(dir);
    match dir {
        LayoutDirection::Ltr => column.items_start(),
        LayoutDirection::Rtl => column.items_end(),
    }
}

/// Labels in a column as wide as the widest, each beside its field.
pub(crate) fn form<const N: usize>(rows: [(SharedString, AnyElement); N], cx: &App) -> Div {
    let dir = program_direction(cx);
    let cells = rows.into_iter().flat_map(|(label, field)| {
        let label = div()
            .pt(px(6.0))
            .text_align_for(dir)
            .whitespace_nowrap()
            .child(label)
            .into_any_element();
        match dir {
            LayoutDirection::Ltr => [label, field],
            LayoutDirection::Rtl => [field, label],
        }
    });
    div().flex().flex_row_for(dir).child(
        div()
            .grid()
            .grid_cols_max_content(2)
            .gap(px(12.0))
            .children(cells),
    )
}

pub(crate) fn note(text: impl Into<SharedString>, colour: Colour) -> Div {
    div().text_color(rgba(colour)).child(text.into())
}

/// A text field's state in the view `V`, which is drawn again when the text changes.
pub(crate) fn text_input<V: 'static>(
    text: &str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> (Entity<InputState>, Subscription) {
    let text = SharedString::from(text.to_owned());
    let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
    let changes = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    (input, changes)
}

pub(crate) fn accept_only(input: &Entity<InputState>, allowed: fn(char) -> bool, cx: &mut App) {
    input.update(cx, |input, cx| {
        input.set_validator(move |text, _| text.chars().all(allowed), cx);
    });
}

pub(crate) fn monospace_field(
    id: impl Into<ElementId>,
    input: &Entity<InputState>,
    cx: &App,
) -> TextField {
    let font = UiFont::current(cx);
    TextField::new(id, input).font(font.mono_family, f32::from(font.size))
}
