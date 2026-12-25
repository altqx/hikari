use gpui::{
    Context, ElementId, Entity, IntoElement, Render, StyleRefinement, WeakEntity, Window, div,
    prelude::*, px,
};
use hikari_shell::controls::{Slider, with_tooltip};
use hikari_shell::{I18nEntity, colour_to_rgba};

use super::{AudioPanelView, tr_i18n};
use crate::buttons;

const SPACING: f32 = 2.0;
const LINK_HEIGHT: f32 = 26.0;
const VERTICAL_SLIDER_WIDTH: f32 = 20.0;
const SLIDER_COLUMN_WIDTH: f32 = 1.0 + 3.0 * SPACING + 3.0 * VERTICAL_SLIDER_WIDTH;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct SliderColumnSnapshot {
    pub(super) horizontal_zoom: i32,
    pub(super) vertical_zoom: i32,
    pub(super) effective_volume: i32,
    pub(super) linked: bool,
    pub(super) locale_gen: u64,
}

pub(super) struct AudioSliderColumnView {
    panel: WeakEntity<AudioPanelView>,
    i18n: Entity<I18nEntity>,
    snapshot: SliderColumnSnapshot,
    render_count: u64,
}

impl AudioSliderColumnView {
    pub(super) fn new(panel: WeakEntity<AudioPanelView>, i18n: Entity<I18nEntity>) -> Self {
        Self {
            panel,
            i18n,
            snapshot: SliderColumnSnapshot::default(),
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        StyleRefinement::default()
            .flex_shrink_0()
            .w(px(SLIDER_COLUMN_WIDTH))
            .h_full()
    }

    pub(super) fn snapshot(&self) -> SliderColumnSnapshot {
        self.snapshot
    }

    pub(super) fn sync(&mut self, next: SliderColumnSnapshot, cx: &mut Context<Self>) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }

    fn column_slider(
        &self,
        id: &'static str,
        tip: &str,
        (from, to, value): (i32, i32, i32),
        set: fn(&mut AudioPanelView, i32, &mut Context<AudioPanelView>),
        cx: &gpui::App,
    ) -> impl IntoElement + use<> {
        let tip = tr_i18n(&self.i18n, tip, cx);
        let panel = self.panel.clone();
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

impl Render for AudioSliderColumnView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let ink = buttons::Ink::from_app(cx);
        let snap = self.snapshot;
        let horizontal = self.column_slider(
            "audio-column-horizontal",
            "audio-horizontal-stretching",
            (100, 0, snap.horizontal_zoom),
            |panel, value, cx| panel.set_horizontal_zoom(value, 0.5, cx),
            cx,
        );
        let vertical = self.column_slider(
            "audio-column-vertical",
            "audio-vertical-stretching",
            (1, 100, snap.vertical_zoom),
            AudioPanelView::set_vertical_zoom,
            cx,
        );
        let volume = self.column_slider(
            "audio-column-volume",
            "audio-volume-0c6d3a0e",
            (1, 100, snap.effective_volume),
            AudioPanelView::set_volume,
            cx,
        );
        let linked = snap.linked;
        let link_tip = tr_i18n(&self.i18n, "audio-link-the-volume-and-stretch", cx);
        let panel = self.panel.clone();
        let link = buttons::button(
            "audio-column-link",
            "link",
            link_tip.clone(),
            link_tip,
            linked,
            &ink,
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
        .on_click(move |_, _, cx| {
            let _ = panel.update(cx, |this, cx| this.set_linked(!linked, cx));
        });

        div()
            .size_full()
            .pb(px(4.0))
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
            )
    }
}
