use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, SharedString, Window, canvas,
    div, prelude::*, px,
};
use hikari_i18n::FluentValue;
use hikari_panel_video::{AspectChoice, VideoFrameSource as _, active_video_panel};
use hikari_theme::ThemeMetrics;
use hikari_video::view_model::{aspect_from_slider, aspect_label_number, aspect_slider_value};

use super::kit::{Palette, dialog_frame, open_dialog_window, push_button, tr, tr_args};
use crate::video_wiring::LiveVideoHandle;

const SLIDER_TALLER: i32 = 1_000_000;
const SLIDER_WIDER: i32 = 100_000;
const SLIDER_WIDTH: f32 = 400.0;
const HANDLE: f32 = 16.0;

fn own_aspect(cx: &App) -> Option<f32> {
    let meta = cx
        .try_global::<LiveVideoHandle>()
        .map(|h| Arc::clone(&h.0))?
        .metadata()?;
    if meta.width <= 0 || meta.height <= 0 {
        return None;
    }
    let shown_w =
        f64::from(meta.width) * f64::from(meta.sar_num.max(1)) / f64::from(meta.sar_den.max(1));
    Some((f64::from(meta.height) / shown_w) as f32)
}

fn current_aspect(choice: AspectChoice, cx: &App) -> Option<f32> {
    match choice.override_ratio() {
        Some(w_over_h) if w_over_h > 0.0 => Some((1.0 / w_over_h) as f32),
        _ => own_aspect(cx),
    }
}

fn label(aspect: f32, cx: &App) -> String {
    tr_args(
        cx,
        "video-aspect-ratio-017109bc",
        &[("arg1", FluentValue::from(aspect_label_number(aspect)))],
    )
}

fn apply(choice: AspectChoice, cx: &mut App) {
    if let Some(panel) = active_video_panel(cx) {
        panel.update(cx, |view, cx| view.set_aspect_choice(choice, cx));
    }
}

pub(crate) struct AspectRatioWindow {
    focus: FocusHandle,
    before: AspectChoice,
    slider: i32,
    label: String,
    track: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    closed: bool,
}

impl Focusable for AspectRatioWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AspectRatioWindow {
    fn new(before: AspectChoice, aspect: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(this) = entity.upgrade()
                && !this.read(cx).closed
            {
                apply(this.read(cx).before, cx);
            }
            true
        });
        Self {
            focus: cx.focus_handle(),
            before,
            slider: aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER),
            label: label(aspect, cx),
            track: Rc::new(Cell::new(Bounds::default())),
            dragging: false,
            closed: false,
        }
    }

    fn moved(&mut self, value: i32, cx: &mut Context<Self>) {
        self.slider = value.clamp(SLIDER_WIDER, SLIDER_TALLER);
        let aspect = aspect_from_slider(self.slider);
        apply(AspectChoice::Custom(f64::from(1.0 / aspect)), cx);
        self.label = label(aspect, cx);
        cx.notify();
    }

    fn at_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.track.get();
        let room = (f32::from(b.size.width) - HANDLE).max(1.0);
        let f = ((f32::from(x - b.origin.x) - HANDLE / 2.0) / room).clamp(0.0, 1.0);
        let value = SLIDER_TALLER as f32 - f * (SLIDER_TALLER - SLIDER_WIDER) as f32;
        self.moved(value.round() as i32, cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        apply(AspectChoice::Auto, cx);
        let aspect = own_aspect(cx).unwrap_or(aspect_from_slider(self.slider));
        self.slider = aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER);
        self.label = label(aspect, cx);
        cx.notify();
    }

    fn accept(&mut self, window: &mut Window) {
        self.closed = true;
        window.remove_window();
    }

    fn reject(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closed = true;
        apply(self.before, cx);
        window.remove_window();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let step = (SLIDER_TALLER - SLIDER_WIDER) / 100;
        match ev.keystroke.key.as_str() {
            "escape" => self.reject(window, cx),
            "enter" => self.accept(window),
            "left" | "down" => self.moved(self.slider + step, cx),
            "right" | "up" => self.moved(self.slider - step, cx),
            "pageup" => self.moved(self.slider - step * 10, cx),
            "pagedown" => self.moved(self.slider + step * 10, cx),
            "home" => self.moved(SLIDER_TALLER, cx),
            "end" => self.moved(SLIDER_WIDER, cx),
            _ => {}
        }
    }
}

impl Render for AspectRatioWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let f = (SLIDER_TALLER - self.slider) as f32 / (SLIDER_TALLER - SLIDER_WIDER) as f32;
        let track = self.track.clone();
        let filled = (SLIDER_WIDTH - HANDLE) * f;
        let mut slider = div()
            .id("aspect-ratio-slider")
            .relative()
            .w(px(SLIDER_WIDTH))
            .h(px(HANDLE + 4.0))
            .cursor_pointer()
            .child(
                canvas(move |bounds, _, _| track.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(HANDLE / 2.0))
                    .right(px(HANDLE / 2.0))
                    .top(px(HANDLE / 2.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(p.control),
            )
            .child(
                div()
                    .absolute()
                    .left(px(HANDLE / 2.0))
                    .w(px(filled))
                    .top(px(HANDLE / 2.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(p.accent),
            )
            .child(
                div()
                    .absolute()
                    .left(px(filled))
                    .top(px(2.0))
                    .w(px(HANDLE))
                    .h(px(HANDLE))
                    .rounded(px(HANDLE / 2.0))
                    .border_1()
                    .border_color(if self.dragging { p.accent } else { p.control })
                    .bg(p.raised),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.dragging = true;
                    window.focus(&this.focus, cx);
                    this.at_x(ev.position.x, cx);
                }),
            );
        if self.dragging {
            let entity = cx.entity().downgrade();
            let up = entity.clone();
            slider = slider.child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let entity = entity.clone();
                        window.on_mouse_event::<MouseMoveEvent>(move |ev, _, _, cx| {
                            if let Some(this) = entity.upgrade() {
                                this.update(cx, |this, cx| this.at_x(ev.position.x, cx));
                            }
                        });
                        let up = up.clone();
                        window.on_mouse_event::<MouseUpEvent>(move |_, _, _, cx| {
                            if let Some(this) = up.upgrade() {
                                this.update(cx, |this, cx| {
                                    this.dragging = false;
                                    cx.notify();
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        let small = px(11.0);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(SharedString::from(self.label.clone()))
            .child(slider)
            .child(
                div()
                    .w(px(SLIDER_WIDTH))
                    .flex()
                    .flex_row()
                    .text_color(p.muted)
                    .text_size(small)
                    .child(tr(cx, "video-taller"))
                    .child(div().flex_1())
                    .child(tr(cx, "video-wider")),
            );
        let reset = div()
            .id("aspect-ratio-reset")
            .h(px(28.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(div().text_color(p.muted).child("↺"))
            .child(tr(cx, "video-reset"))
            .on_click(cx.listener(|this, _, _, cx| this.reset(cx)));
        let ok = push_button("aspect-ratio-ok", tr(cx, "video-ok"), true, true, &p)
            .on_click(cx.listener(|this, _, window, _| this.accept(window)));
        let cancel = push_button(
            "aspect-ratio-cancel",
            tr(cx, "video-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, window, cx| this.reject(window, cx)));
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(dialog_frame(
                &p,
                body,
                vec![reset.into_any_element()],
                vec![ok.into_any_element(), cancel.into_any_element()],
            ))
    }
}

pub(crate) fn open_aspect_ratio(cx: &mut App) -> bool {
    let Some(panel) = active_video_panel(cx) else {
        return false;
    };
    let before = panel.read(cx).aspect_choice();
    let Some(aspect) = current_aspect(before, cx) else {
        return false;
    };
    let title = tr(cx, "video-change-aspect-ratio-069a699c");
    open_dialog_window(title, (448.0, 190.0), cx, move |window, cx| {
        AspectRatioWindow::new(before, aspect, window, cx)
    })
}
