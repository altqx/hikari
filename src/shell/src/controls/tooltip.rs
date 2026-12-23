use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Anchor, AnyElement, AnyView, App, Bounds, Context, Div, IntoElement, Pixels, Render,
    SharedString, Stateful, Window, anchored, canvas, div, point, prelude::*, px,
};
use hikari_theme::ui_font::UiFontStyled as _;

use super::style::{ControlColours, offset_shadow, rgba};

pub const TOOLTIP_DELAY: Duration = Duration::ZERO;
const TOOLTIP_GAP: f32 = 3.0;
const TOOLTIP_MARGIN: f32 = 6.0;

/// Fusion's tool tip: panel colour, 1 px text-coloured border, 6 px padding, 1 px drop shadow,
/// centred 3 px above the control and flipped below it when there is no room.
struct ToolTip {
    content: Content,
    anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
}

type Content = Rc<dyn Fn(&App) -> AnyElement>;

pub fn tooltip_body(content: impl IntoElement, window: &Window, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let room = f32::from(window.viewport_size().width) - 2.0 * TOOLTIP_MARGIN;
    div()
        .ui_font(cx)
        .max_w(px(room.max(0.0)))
        .p(px(6.0))
        .bg(rgba(c.panel))
        .border_1()
        .border_color(rgba(c.text))
        .text_color(rgba(c.text))
        .shadow(offset_shadow(c.shadow(), 0.5))
        .child(crate::cuts_into_web_views())
        .child(content)
}

impl Render for ToolTip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = tooltip_body((self.content)(cx), window, cx);
        let Some(target) = self.anchor.get() else {
            return div().child(body);
        };
        let margin = px(TOOLTIP_MARGIN);
        div().child(
            anchored()
                .attach(target, Anchor::TopCenter)
                .anchor(Anchor::BottomCenter)
                .offset(point(px(0.0), px(-TOOLTIP_GAP)))
                .snap_to_window_with_margin(margin)
                .child(body),
        )
    }
}

/// A tool tip beside the pointer, for a part of a text.
pub fn tooltip_at_pointer(tip: impl Into<SharedString>, cx: &mut App) -> AnyView {
    let tip = tip.into();
    let tip = ToolTip {
        content: Rc::new(move |_| tip.clone().into_any_element()),
        anchor: Rc::default(),
    };
    cx.new(|_| tip).into()
}

/// Gives `element` a Qt-placed tool tip showing `tip`, when there is one.
pub fn with_tooltip(element: Stateful<Div>, tip: Option<SharedString>) -> Stateful<Div> {
    with_tooltip_after(element, tip, TOOLTIP_DELAY)
}

fn with_tooltip_after(
    element: Stateful<Div>,
    tip: Option<SharedString>,
    delay: Duration,
) -> Stateful<Div> {
    let Some(tip) = tip.filter(|t| !t.is_empty()) else {
        return element;
    };
    with_drawn_tooltip(
        element,
        delay,
        Rc::new(move |_| tip.clone().into_any_element()),
    )
}

/// Like [`with_tooltip`], for a tool tip with more than plain text in it.
pub fn with_tooltip_content(
    element: Stateful<Div>,
    content: impl Fn(&App) -> AnyElement + 'static,
) -> Stateful<Div> {
    with_drawn_tooltip(element, TOOLTIP_DELAY, Rc::new(content))
}

fn with_drawn_tooltip(element: Stateful<Div>, delay: Duration, content: Content) -> Stateful<Div> {
    let anchor: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let recorder = Rc::clone(&anchor);
    element
        .child(
            canvas(
                move |bounds, _, _| recorder.set(Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .tooltip_show_delay(delay)
        .tooltip(move |_, cx| {
            let tip = ToolTip {
                content: Rc::clone(&content),
                anchor: Rc::clone(&anchor),
            };
            cx.new(|_| tip).into()
        })
}

/// qt-final's attached `ToolTip` for any element with an id: shown on hover, Fusion-drawn,
/// centred above the element. Put a shortcut in `text` when Qt did.
pub trait HkTooltip: Sized {
    fn hk_tooltip(self, text: impl Into<SharedString>) -> Self;
    /// `ToolTip.delay`, which some Qt controls set to 500 or 600 ms.
    fn hk_tooltip_after(self, text: impl Into<SharedString>, delay: Duration) -> Self;
}

impl HkTooltip for Stateful<Div> {
    fn hk_tooltip(self, text: impl Into<SharedString>) -> Self {
        with_tooltip_after(self, Some(text.into()), TOOLTIP_DELAY)
    }

    fn hk_tooltip_after(self, text: impl Into<SharedString>, delay: Duration) -> Self {
        with_tooltip_after(self, Some(text.into()), delay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    struct ChipOverContent;

    impl Render for ChipOverContent {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let chip = div()
                .id("chip")
                .debug_selector(|| "chip".into())
                .absolute()
                .top(px(26.0))
                .left(px(8.0))
                .size(px(10.0))
                .hk_tooltip("Tip");
            div()
                .size_full()
                .child(div().h(px(100.0)).w_full())
                .child(chip)
        }
    }

    #[gpui::test]
    fn a_tooltip_leaves_an_absolute_element_in_its_place(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| ChipOverContent);
        let chip = cx.debug_bounds("chip").expect("the chip is drawn");
        assert_eq!(chip.origin, point(px(8.0), px(26.0)));
    }
}
