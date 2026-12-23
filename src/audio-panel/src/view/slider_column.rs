use gpui::{Context, Div, ElementId, IntoElement, Window, div, prelude::*, px};
use hikari_shell::colour_to_rgba;
use hikari_shell::controls::{Slider, with_tooltip};

use super::AudioPanelView;
use super::button_row::SLIDERS;
use crate::buttons;

const SPACING: f32 = 2.0;
const LINK_HEIGHT: f32 = 26.0;

impl AudioPanelView {
    pub(super) fn render_slider_column(
        &self,
        ink: &buttons::Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !self.shows_panel_control(SLIDERS) {
            return None;
        }
        let settings = &self.audio_settings;
        let horizontal = self.column_slider(
            "audio-column-horizontal",
            "audio-horizontal-stretching",
            (100, 0, settings.horizontal_zoom),
            |panel, value, cx| panel.set_horizontal_zoom(value, 0.5, cx),
            cx,
        );
        let vertical = self.column_slider(
            "audio-column-vertical",
            "audio-vertical-stretching",
            (1, 100, settings.vertical_zoom),
            Self::set_vertical_zoom,
            cx,
        );
        let volume = self.column_slider(
            "audio-column-volume",
            "audio-volume-0c6d3a0e",
            (1, 100, settings.effective_volume()),
            Self::set_volume,
            cx,
        );
        let linked = settings.link;
        let link_tip = self.tr("audio-link-the-volume-and-stretch", cx);
        let link = buttons::button(
            "audio-column-link",
            "link",
            link_tip.clone(),
            link_tip,
            linked,
            ink,
            window,
            cx,
        )
        .w_full()
        .h(px(LINK_HEIGHT))
        .when(linked, |button| {
            button.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(2.0))
                    .bg(colour_to_rgba(ink.accent)),
            )
        })
        .on_click(cx.listener(move |this, _, _, cx| this.set_linked(!linked, cx)));

        Some(
            div()
                .flex_shrink_0()
                .mb(px(4.0))
                .flex()
                .flex_row()
                .gap(px(SPACING))
                .child(div().w(px(1.0)).bg(ink.line))
                .child(horizontal)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(SPACING))
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_row()
                                .gap(px(SPACING))
                                .child(vertical)
                                .child(volume),
                        )
                        .child(link),
                ),
        )
    }

    fn column_slider(
        &self,
        id: &'static str,
        tip: &str,
        (from, to, value): (i32, i32, i32),
        set: fn(&mut Self, i32, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tip = self.tr(tip, cx);
        let panel = cx.entity().downgrade();
        let slider = Slider::new(id, f64::from(value), f64::from(from), f64::from(to))
            .vertical()
            .no_focus()
            .step(1.0)
            .aria_label(tip.clone())
            .on_change(move |value, _, cx| {
                let _ = panel.update(cx, |panel, cx| set(panel, value.round() as i32, cx));
            });
        with_tooltip(
            div().id((ElementId::from(id), "tip")).flex().child(slider),
            Some(tip),
        )
    }
}
