use gpui::{App, Div, div, prelude::*, px};
use hikari_shell::{LayoutDirection, LocaleDirectionExt as _, program_direction};

/// A row that starts on the side the program language is read from.
pub(crate) fn flow_row(cx: &App) -> Div {
    div().flex().flex_row_for(program_direction(cx))
}

pub(crate) fn padded<E: Styled>(element: E, start: f32, end: f32, cx: &App) -> E {
    match program_direction(cx) {
        LayoutDirection::Ltr => element.pl(px(start)).pr(px(end)),
        LayoutDirection::Rtl => element.pr(px(start)).pl(px(end)),
    }
}
