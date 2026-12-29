use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, ElementId, FontWeight, IntoElement, Pixels, RenderOnce, SharedString, Window,
    accesskit, div, prelude::*, px,
};

use crate::controls::{
    Button, ControlColours, HkTooltip as _, LinkButton, Popover, PopoverHandler, icon_element,
    lerp_colour, rgba, text_width,
};
use crate::run_card::text;
use crate::{LocaleDirectionExt as _, program_direction, record_bounds};

const HEIGHT: f32 = 34.0;
const WARNING_TINT: f32 = 0.16;
const DETAILS_WIDTH: f32 = 320.0;

/// qt-final's `LuaTrustBar`: over an editor whose Lua may not run yet. Preview trusts the
/// document; Details says what that allows and `asking` which code asks.
#[derive(IntoElement)]
pub struct LuaTrustBar {
    id: ElementId,
    asking: SharedString,
    on_trust: PopoverHandler,
    on_guide: PopoverHandler,
}

impl LuaTrustBar {
    pub fn new(
        id: impl Into<ElementId>,
        asking: impl Into<SharedString>,
        on_trust: impl Fn(&mut Window, &mut App) + 'static,
        on_guide: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            asking: asking.into(),
            on_trust: Rc::new(on_trust),
            on_guide: Rc::new(on_guide),
        }
    }
}

type Place = Rc<Cell<Option<Bounds<Pixels>>>>;

impl RenderOnce for LuaTrustBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let open =
            window.use_keyed_state(ElementId::from((self.id.clone(), "details")), cx, |_, _| {
                false
            });
        let [message_at, details_at] = window
            .use_keyed_state(ElementId::from((self.id.clone(), "places")), cx, |_, _| {
                [Place::default(), Place::default()]
            })
            .read(cx)
            .clone();
        let message = text("lua-trust-this-file-runs-lua-code", cx);
        let trust = Rc::clone(&self.on_trust);
        let cut_off = message_at
            .get()
            .is_some_and(|at| at.size.width < text_width(&message, FontWeight::NORMAL, window, cx));
        let toggle = open.clone();
        let mut bar = div()
            .id(self.id.clone())
            .role(accesskit::Role::Alert)
            .aria_label(message.clone())
            .w_full()
            .h(px(HEIGHT))
            .flex_shrink_0()
            .ps_for(dir, px(10.0))
            .pe_for(dir, px(6.0))
            .flex()
            .flex_row_for(dir)
            .text_align_for(dir)
            .items_center()
            .gap(px(8.0))
            .bg(rgba(if c.high_contrast {
                c.panel
            } else {
                lerp_colour(c.panel, c.warning, WARNING_TINT)
            }))
            .when(c.high_contrast, |d| {
                d.border_1().border_color(rgba(c.warning))
            })
            .children(icon_element(
                "notice-warning",
                16.0,
                c.warning,
                false,
                window,
                cx,
            ))
            .child(
                div()
                    .id("lua-trust-text")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgba(c.text))
                    .child(message.clone())
                    .map(|label| {
                        if cut_off {
                            label.hk_tooltip(message)
                        } else {
                            label
                        }
                    })
                    .child(record_bounds(&message_at)),
            )
            .child(
                Button::new("lua-trust-preview", text("lua-trust-preview", cx))
                    .primary()
                    .on_click(move |_, window, cx| trust(window, cx)),
            )
            .child(
                div().relative().child(record_bounds(&details_at)).child(
                    Button::new("lua-trust-details", text("lua-trust-details", cx))
                        .flat()
                        .checked(*open.read(cx))
                        .on_click(move |_, _, cx| {
                            toggle.update(cx, |open, cx| {
                                *open = !*open;
                                cx.notify();
                            })
                        }),
                ),
            );
        if *open.read(cx) {
            let close = move |open: &gpui::Entity<bool>, cx: &mut App| {
                open.update(cx, |open, cx| {
                    *open = false;
                    cx.notify();
                });
            };
            let (kept, reverted, guided) = (open.clone(), open.clone(), open);
            let guide = Rc::clone(&self.on_guide);
            let paragraph = |text: SharedString| div().w(px(DETAILS_WIDTH)).child(text);
            bar = bar.child(
                Popover::new(
                    "lua-trust-popover",
                    details_at.get(),
                    text("lua-trust-lua-trust", cx),
                )
                .show_title(true)
                .child(paragraph(text("lua-trust-trusting-the-file-lets-its", cx)))
                .when(!self.asking.is_empty(), |p| {
                    p.child(paragraph(self.asking.clone()))
                })
                .child(
                    LinkButton::new(
                        "lua-trust-guide",
                        text("lua-trust-lua-trust-in-the-guide", cx),
                    )
                    .icon("help")
                    .on_click(move |_, window, cx| {
                        close(&guided, cx);
                        guide(window, cx);
                    }),
                )
                .on_keep(move |_, cx| close(&kept, cx))
                .on_revert(move |_, cx| close(&reverted, cx)),
            );
        }
        bar
    }
}
