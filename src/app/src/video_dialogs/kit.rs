use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, ElementId, Entity, IntoElement, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentValue;
pub(crate) use hikari_shell::controls::push_button;
use hikari_shell::controls::{TextField, rgba};
pub(crate) use hikari_shell::i18n_layout::column;
pub(crate) use hikari_shell::tr;
use hikari_shell::{
    DialogWindowHandle, LayoutDirection, LocaleDirectionExt as _, program_direction,
};
use hikari_theme::{Colour, UiFont};

pub(crate) type DialogHandle = Rc<RefCell<Option<DialogWindowHandle>>>;

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, FluentValue<'static>)]) -> String {
    hikari_shell::tr_args(cx, id, args)
}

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
