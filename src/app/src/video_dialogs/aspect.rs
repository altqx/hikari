use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    SharedString, Stateful, Subscription, Window, canvas, div, prelude::*, px,
};
use hikari_i18n::FluentValue;
use hikari_panel_video::{AspectChoice, VideoFrameSource as _};
use hikari_settings::WindowId;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, MediaSessionChanged, MediaSessionEntity,
    Modality, active_theme, open_dialog_window, program_direction,
};
use hikari_theme::{IconBridge, ThemeMetrics};
use hikari_video::view_model::{aspect_from_slider, aspect_label_number, aspect_slider_value};
use hikari_visual_overlay::{close_stage_popover, show_stage_popover};

use super::kit::{DialogHandle, Palette, push_button, tr, tr_args};
use crate::video_wiring::live_video;
use crate::window_media::{
    for_window, media_window, set_window_state, window_session, window_state, window_video_panel,
};

const SLIDER_TALLER: i32 = 1_000_000;
const SLIDER_WIDER: i32 = 100_000;
const SLIDER_WIDTH: f32 = 400.0;
const HANDLE: f32 = 12.0;
const SLIDER_HEIGHT: f32 = 18.0;
const GROOVE: f32 = 3.0;

fn own_aspect(cx: &App) -> Option<f32> {
    let meta = live_video(cx)?.metadata()?;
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
    if let Some(panel) = window_video_panel(cx) {
        panel.update(cx, |view, cx| view.set_aspect_choice(choice, cx));
    }
}

struct OpenAspectRatio(DialogWindowHandle);

pub(crate) struct AspectRatioWindow {
    focus: FocusHandle,
    ok_focus: FocusHandle,
    handle: DialogHandle,
    popover: bool,
    before: AspectChoice,
    slider: i32,
    label: String,
    track: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    closed: bool,
    window: WindowId,
    opening: u64,
    _media: Option<Subscription>,
}

fn video_opening(cx: &App) -> u64 {
    window_session(cx).map_or(0, |media| media.read(cx).timeline().video_openings())
}

fn media(cx: &App) -> Option<Entity<MediaSessionEntity>> {
    window_session(cx)
}

impl AspectRatioWindow {
    fn new(
        before: AspectChoice,
        aspect: f32,
        popover: bool,
        handle: DialogHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            ok_focus: cx.focus_handle().tab_stop(true),
            handle,
            popover,
            before,
            slider: aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER),
            label: label(aspect, cx),
            track: Rc::new(Cell::new(Bounds::default())),
            dragging: false,
            closed: false,
            window: media_window(cx),
            opening: video_opening(cx),
            _media: None,
        }
    }

    fn video_reopened(
        &self,
        media: &Entity<MediaSessionEntity>,
        ev: &MediaSessionChanged,
        cx: &App,
    ) -> bool {
        let opening = media.read(cx).timeline().video_openings();
        ev.timeline_changed && !self.closed && opening != self.opening
    }

    fn apply(&self, choice: AspectChoice, cx: &mut App) {
        for_window(self.window, cx, |cx| apply(choice, cx));
    }

    fn moved(&mut self, value: i32, cx: &mut Context<Self>) {
        self.slider = value.clamp(SLIDER_WIDER, SLIDER_TALLER);
        let aspect = aspect_from_slider(self.slider);
        self.apply(AspectChoice::Custom(f64::from(1.0 / aspect)), cx);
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
        self.apply(AspectChoice::Auto, cx);
        let own = for_window(self.window, cx, |cx| own_aspect(cx)).flatten();
        let aspect = own.unwrap_or(aspect_from_slider(self.slider));
        self.slider = aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER);
        self.label = label(aspect, cx);
        cx.notify();
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        if self.popover {
            close_stage_popover(cx);
        } else if let Some(handle) = self.handle.borrow().clone() {
            handle.accept(cx);
        }
    }

    fn reject(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        if self.popover {
            self.apply(self.before, cx);
            close_stage_popover(cx);
        } else if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let step = (SLIDER_TALLER - SLIDER_WIDER) / 100;
        match ev.keystroke.key.as_str() {
            "escape" if self.popover => {
                self.reject(cx);
                cx.stop_propagation();
            }
            "enter" if self.popover => {
                self.accept(cx);
                cx.stop_propagation();
            }
            "left" | "down" => {
                self.moved(self.slider + step, cx);
                cx.stop_propagation();
            }
            "right" | "up" => {
                self.moved(self.slider - step, cx);
                cx.stop_propagation();
            }
            "pageup" => {
                self.moved(self.slider - step * 10, cx);
                cx.stop_propagation();
            }
            "pagedown" => {
                self.moved(self.slider + step * 10, cx);
                cx.stop_propagation();
            }
            "home" => {
                self.moved(SLIDER_TALLER, cx);
                cx.stop_propagation();
            }
            "end" => {
                self.moved(SLIDER_WIDER, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn reset_button(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = Palette::of(cx);
        let roles = active_theme(cx).roles;
        let reset_icon = IconBridge::try_global(cx).and_then(|b| {
            b.icon_element(
                "restore-default",
                px(16.0),
                roles.text(),
                roles.accent(),
                program_direction(cx).is_rtl(),
                window,
            )
        });
        div()
            .id("aspect-ratio-reset")
            .h(px(24.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(p.control)
            .bg(p.raised)
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .children(reset_icon)
            .child(tr(cx, "video-reset"))
            .on_click(cx.listener(|this, _, _, cx| this.reset(cx)))
    }
}

impl Render for AspectRatioWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let f = (SLIDER_TALLER - self.slider) as f32 / (SLIDER_TALLER - SLIDER_WIDER) as f32;
        let track = self.track.clone();
        let knob = if self.dragging { HANDLE + 2.0 } else { HANDLE };
        let slider = div()
            .id("aspect-ratio-slider")
            .relative()
            .w(px(SLIDER_WIDTH))
            .h(px(SLIDER_HEIGHT))
            .cursor_pointer()
            .child(
                canvas(move |bounds, _, _| track.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px((SLIDER_HEIGHT - GROOVE) / 2.0))
                    .h(px(GROOVE))
                    .rounded(px(GROOVE / 2.0))
                    .bg(p.line)
                    .child(
                        div()
                            .h_full()
                            .w(px(SLIDER_WIDTH * f))
                            .rounded(px(GROOVE / 2.0))
                            .bg(p.accent),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(((SLIDER_WIDTH - knob) * f).round()))
                    .top(px(((SLIDER_HEIGHT - knob) / 2.0).round()))
                    .size(px(knob))
                    .rounded(px(knob / 2.0))
                    .border_1()
                    .border_color(p.control)
                    .bg(p.text)
                    .child(
                        div()
                            .size_full()
                            .rounded(px(knob / 2.0))
                            .border_2()
                            .border_color(p.panel),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.dragging = true;
                    window.focus(&this.focus, cx);
                    this.at_x(ev.position.x, cx);
                }),
            );
        let entity = cx.entity().downgrade();
        let slider = slider.child(
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let moving = entity.clone();
                    window.on_mouse_event::<MouseMoveEvent>(move |ev, _, _, cx| {
                        let _ = moving.update(cx, |this, cx| {
                            if this.dragging && ev.dragging() {
                                this.at_x(ev.position.x, cx);
                            } else if std::mem::take(&mut this.dragging) {
                                cx.notify();
                            }
                        });
                    });
                    window.on_mouse_event::<MouseUpEvent>(move |_, _, _, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            if std::mem::take(&mut this.dragging) {
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute()
            .size_full(),
        );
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
        if self.popover {
            let reset = self.reset_button(window, cx);
            return div()
                .id("aspect-ratio-popover")
                .occlude()
                .child(hikari_shell::covers_web_views())
                .track_focus(&self.focus)
                .on_key_down(cx.listener(Self::on_key))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.accept(cx)))
                .p(px(12.0))
                .rounded(px(4.0))
                .bg(p.panel)
                .border_1()
                .border_color(p.line)
                .shadow_lg()
                .text_size(px(13.0))
                .text_color(p.text)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(tr(cx, "video-change-aspect-ratio-069a699c")),
                )
                .child(body)
                .child(div().flex().child(reset))
                .into_any_element();
        }
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(body)
            .into_any_element()
    }
}

impl DialogContent for AspectRatioWindow {
    fn leading_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.reset_button(window, cx).into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let ok = push_button("aspect-ratio-ok", tr(cx, "video-ok"), true, true, &p)
            .track_focus(&self.ok_focus)
            .on_click(cx.listener(|this, _, _, cx| this.accept(cx)));
        let cancel = push_button(
            "aspect-ratio-cancel",
            tr(cx, "video-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![ok.into_any_element(), cancel.into_any_element()]
    }
}

fn opening(cx: &App) -> Option<(AspectChoice, f32)> {
    let before = window_video_panel(cx)?.read(cx).aspect_choice();
    Some((before, current_aspect(before, cx)?))
}

pub(crate) fn open_aspect_ratio(window: &mut Window, cx: &mut App) -> bool {
    if let Some(open) = window_state::<OpenAspectRatio>(cx).map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let Some((before, aspect)) = opening(cx) else {
        return false;
    };
    let handle: DialogHandle = Rc::default();
    let view_handle = handle.clone();
    let view = cx.new(|cx| {
        let mut this = AspectRatioWindow::new(before, aspect, false, view_handle, cx);
        this._media = media(cx).map(|m| {
            cx.subscribe(&m, |this, media, ev: &MediaSessionChanged, cx| {
                if this.video_reopened(&media, ev, cx) {
                    this.accept(cx);
                }
            })
        });
        this
    });
    let enter = handle.clone();
    let mut spec =
        DialogWindowSpec::new("aspectRatio", tr(cx, "video-change-aspect-ratio-069a699c"));
    spec.modality = Modality::Window;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).ok_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(handle) = enter.borrow().clone() {
            handle.accept(cx);
        }
    }));
    let window_shown = media_window(cx);
    spec.on_reject = Some(Rc::new(move |_, cx| {
        for_window(window_shown, cx, |cx| apply(before, cx));
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    set_window_state(OpenAspectRatio(opened), cx);
    true
}

/// Opens qt-final's compact "Change aspect ratio" popover under the window point `at`.
pub(crate) fn open_aspect_ratio_popover(
    at: Point<Pixels>,
    window: Option<&mut Window>,
    cx: &mut App,
) -> bool {
    let Some((before, aspect)) = opening(cx) else {
        return false;
    };
    let view = cx.new(|cx| {
        let mut this = AspectRatioWindow::new(before, aspect, true, Rc::default(), cx);
        this._media = media(cx).map(|m| {
            cx.subscribe(&m, |this, media, ev: &MediaSessionChanged, cx| {
                if this.video_reopened(&media, ev, cx) {
                    this.closed = true;
                    close_stage_popover(cx);
                }
            })
        });
        this
    });
    if let Some(window) = window {
        let focus = view.read(cx).focus.clone();
        window.focus(&focus, cx);
    }
    show_stage_popover(at, view.into(), cx);
    true
}
