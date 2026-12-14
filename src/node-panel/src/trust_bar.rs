use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, MouseButton, SharedString, Window, anchored,
    deferred, div, prelude::*, px,
};

use crate::text::tr;
use crate::widgets::{BODY_SIZE, BorderPx as _, Pal, button, icon, popup_frame};

fn tint(base: gpui::Rgba, over: gpui::Rgba, amount: f32) -> gpui::Rgba {
    gpui::Rgba {
        r: base.r + (over.r - base.r) * amount,
        g: base.g + (over.g - base.g) * amount,
        b: base.b + (over.b - base.b) * amount,
        a: base.a,
    }
}

/// The Lua trust bar over a graph whose Lua code isn't trusted yet (`LuaTrustBar.qml`).
#[allow(clippy::too_many_arguments)]
pub fn render<V: 'static>(
    asking: &str,
    details_open: bool,
    pal: &Pal,
    window: &Window,
    cx: &mut Context<V>,
    on_trust: impl Fn(&mut V, &mut Context<V>) + 'static,
    on_details: impl Fn(&mut V, bool, &mut Context<V>) + Clone + 'static,
    on_guide: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> AnyElement {
    let bg = if pal.high_contrast {
        pal.panel
    } else {
        tint(pal.panel, pal.warning, 0.16)
    };
    let toggle = on_details.clone();
    let mut details = div().relative().child(
        button(
            "lua-trust-details",
            tr(cx, "lua-trust-details"),
            false,
            true,
            true,
            pal,
        )
        .when(details_open, |b| b.bg(pal.pressed))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            toggle(this, !details_open, cx);
            cx.notify();
        })),
    );
    if details_open {
        let close = on_details.clone();
        let mut pop = popup_frame(pal)
            .occlude()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(tr(cx, "lua-trust-lua-trust"))),
            )
            .child(div().w(px(320.0)).child(SharedString::from(tr(
                cx,
                "lua-trust-trusting-the-file-lets-its",
            ))));
        if !asking.is_empty() {
            pop = pop.child(
                div()
                    .w(px(320.0))
                    .child(SharedString::from(asking.to_owned())),
            );
        }
        let accent = pal.accent;
        pop = pop
            .child(
                div()
                    .id("lua-trust-guide")
                    .p(px(2.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .child(icon("help", 14.0, accent, accent, window, cx))
                    .child(div().text_color(accent).hover(|s| s.underline()).child(
                        SharedString::from(tr(cx, "lua-trust-lua-trust-in-the-guide")),
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        on_guide(this, cx);
                        cx.notify();
                    })),
            )
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                close(this, false, cx);
                cx.notify();
            }));
        details = details.child(
            div()
                .absolute()
                .left_0()
                .top(px(crate::widgets::CONTROL_HEIGHT + 4.0))
                .child(
                    deferred(anchored().snap_to_window_with_margin(px(8.0)).child(pop))
                        .with_priority(1),
                ),
        );
    }
    div()
        .w_full()
        .h(px(34.0))
        .flex_shrink_0()
        .pl(px(10.0))
        .pr(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .bg(bg)
        .when(pal.high_contrast, |d| {
            d.border_px(px(1.0)).border_color(pal.warning)
        })
        .text_size(px(BODY_SIZE))
        .child(icon(
            "notice-warning",
            16.0,
            pal.warning,
            pal.warning,
            window,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(pal.text)
                .child(SharedString::from(tr(
                    cx,
                    "lua-trust-this-file-runs-lua-code",
                ))),
        )
        .child(
            button(
                "lua-trust-preview",
                tr(cx, "lua-trust-preview"),
                true,
                false,
                true,
                pal,
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    on_trust(this, cx);
                    cx.notify();
                }),
            ),
        )
        .child(details)
        .into_any_element()
}
