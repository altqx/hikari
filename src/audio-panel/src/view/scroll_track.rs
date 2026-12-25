use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, IntoElement, MouseButton, MouseDownEvent, Pixels, Render, StyleRefinement,
    WeakEntity, Window, canvas, div, prelude::*, px,
};
use hikari_audio_core::Scrollbar;
use hikari_shell::{active_theme, colour_to_rgba};

use super::AudioPanelView;
use crate::buttons;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ScrollTrackSnapshot {
    pub(super) bar: Scrollbar,
}

pub(super) struct AudioScrollTrackView {
    panel: WeakEntity<AudioPanelView>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    snapshot: ScrollTrackSnapshot,
    render_count: u64,
}

impl AudioScrollTrackView {
    pub(super) fn new(
        panel: WeakEntity<AudioPanelView>,
        bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    ) -> Self {
        Self {
            panel,
            bounds,
            snapshot: ScrollTrackSnapshot::default(),
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(gpui::relative(1.0).into());
        style.size.height = Some(gpui::relative(1.0).into());
        style
    }

    pub(super) fn snapshot(&self) -> ScrollTrackSnapshot {
        self.snapshot
    }

    pub(super) fn replace_snapshot(&mut self, next: ScrollTrackSnapshot) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        true
    }

    pub(super) fn sync(&mut self, next: ScrollTrackSnapshot, cx: &mut Context<Self>) -> bool {
        if !self.replace_snapshot(next) {
            return false;
        }
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }
}

impl Render for AudioScrollTrackView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let bar = self.snapshot.bar;
        let (start, size) = if bar.range > 0 {
            let size = (bar.page as f32 / bar.range as f32).clamp(0.0, 1.0);
            let start = (bar.position as f32 / bar.range as f32).clamp(0.0, 1.0 - size);
            (start, size)
        } else {
            (0.0, 1.0)
        };
        let ink = buttons::Ink::from_app(cx);
        let cell = Rc::clone(&self.bounds);
        let thumb = active_theme(cx).roles.control();
        let panel = self.panel.clone();
        div()
            .id("audio-scroll")
            .relative()
            .size_full()
            .rounded(px(3.0))
            .bg(ink.field)
            .border_1()
            .border_color(ink.line)
            .child(
                canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(start))
                    .w(gpui::relative(size))
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(thumb)),
            )
            .on_mouse_down(
                MouseButton::Left,
                move |ev: &MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    let _ = panel.update(cx, |this, cx| {
                        let Some(bounds) = this.scroll_track_bounds.get() else {
                            return;
                        };
                        let width = f32::from(bounds.size.width).max(1.0);
                        let at =
                            (f32::from(ev.position.x - bounds.origin.x) / width).clamp(0.0, 1.0);
                        let grab = if at >= start && at <= start + size {
                            at - start
                        } else {
                            size / 2.0
                        };
                        this.scroll_drag = Some(grab);
                        this.scroll_to_track_x(ev.position.x, cx);
                    });
                },
            )
    }
}
