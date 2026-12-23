use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, FocusHandle, Global, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    SharedString, Stateful, Subscription, Window, canvas, div, prelude::*, px,
};
use hikari_i18n::FluentValue;
use hikari_panel_video::{AspectChoice, video_panel_in};
use hikari_settings::WindowId;
use hikari_shell::controls::body_text;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, MediaSessionChanged, Modality,
    active_theme, command_window, dispatch_global_shortcut, media_session_in, open_dialog_window,
    program_direction,
};
use hikari_theme::{IconBridge, ThemeMetrics, TypeRole, UiFont};
use hikari_video::view_model::{aspect_from_slider, aspect_label_number, aspect_slider_value};
use hikari_visual_overlay::{close_stage_popover, show_stage_popover};

use super::kit::{DialogHandle, Palette, push_button, tr, tr_args};

const SLIDER_TALLER: i32 = 1_000_000;
const SLIDER_WIDER: i32 = 100_000;
const SLIDER_WIDTH: f32 = 400.0;
const HANDLE: f32 = 12.0;
const SLIDER_HEIGHT: f32 = 18.0;
const GROOVE: f32 = 3.0;

fn own_aspect(shell: WindowId, cx: &App) -> Option<f32> {
    let media = media_session_in(shell, cx)?;
    let meta = media.read(cx).timeline().video()?;
    if meta.width <= 0 || meta.height <= 0 {
        return None;
    }
    let shown_w =
        f64::from(meta.width) * f64::from(meta.sar_num.max(1)) / f64::from(meta.sar_den.max(1));
    Some((f64::from(meta.height) / shown_w) as f32)
}

fn current_aspect(shell: WindowId, choice: AspectChoice, cx: &App) -> Option<f32> {
    match choice.override_ratio() {
        Some(w_over_h) if w_over_h > 0.0 => Some((1.0 / w_over_h) as f32),
        _ => own_aspect(shell, cx),
    }
}

fn label(aspect: f32, cx: &App) -> String {
    tr_args(
        cx,
        "video-aspect-ratio-017109bc",
        &[("arg1", FluentValue::from(aspect_label_number(aspect)))],
    )
}

fn apply(shell: WindowId, choice: AspectChoice, cx: &mut App) {
    if let Some(panel) = video_panel_in(shell, cx).filter(|panel| panel.read(cx).has_video(cx)) {
        panel.update(cx, |view, cx| view.set_aspect_choice(choice, cx));
    }
}

#[derive(Default)]
struct OpenAspectRatio(BTreeMap<WindowId, DialogWindowHandle>);

impl Global for OpenAspectRatio {}

pub(crate) struct AspectRatioWindow {
    shell: WindowId,
    focus: FocusHandle,
    ok_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    handle: DialogHandle,
    popover: bool,
    before: AspectChoice,
    slider: i32,
    label: String,
    track: Rc<Cell<Bounds<Pixels>>>,
    dragging: bool,
    closed: bool,
    opening: u64,
    _media: Option<Subscription>,
}

fn video_opening(shell: WindowId, cx: &App) -> u64 {
    media_session_in(shell, cx).map_or(0, |media| media.read(cx).timeline().video_openings())
}

impl AspectRatioWindow {
    fn new(
        shell: WindowId,
        before: AspectChoice,
        aspect: f32,
        popover: bool,
        handle: DialogHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            shell,
            focus: cx.focus_handle(),
            ok_focus: cx.focus_handle().tab_stop(true),
            return_focus: None,
            handle,
            popover,
            before,
            slider: aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER),
            label: label(aspect, cx),
            track: Rc::new(Cell::new(Bounds::default())),
            dragging: false,
            closed: false,
            opening: video_opening(shell, cx),
            _media: None,
        }
    }

    fn video_reopened(&self, ev: &MediaSessionChanged, cx: &App) -> bool {
        ev.timeline_changed && !self.closed && video_opening(self.shell, cx) != self.opening
    }

    fn moved(&mut self, value: i32, cx: &mut Context<Self>) {
        self.slider = value.clamp(SLIDER_WIDER, SLIDER_TALLER);
        let aspect = aspect_from_slider(self.slider);
        apply(
            self.shell,
            AspectChoice::Custom(f64::from(1.0 / aspect)),
            cx,
        );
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
        apply(self.shell, AspectChoice::Auto, cx);
        let aspect = own_aspect(self.shell, cx).unwrap_or_else(|| last_aspect(self.shell, cx));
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
            apply(self.shell, self.before, cx);
            close_stage_popover(cx);
        } else if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn give_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "tab" => return,
            "escape" if self.popover => {
                self.reject(cx);
                self.give_focus_back(window, cx);
            }
            "enter" if self.popover => {
                self.accept(cx);
                self.give_focus_back(window, cx);
            }
            _ if self.popover => {
                dispatch_global_shortcut(ev, window, cx);
            }
            key => {
                let percent_wider = match key {
                    "left" | "down" => -1,
                    "right" | "up" => 1,
                    "pagedown" => -10,
                    "pageup" => 10,
                    "home" => -100,
                    "end" => 100,
                    _ => return,
                };
                let percent = (SLIDER_TALLER - SLIDER_WIDER) / 100;
                self.moved(self.slider - percent * percent_wider, cx);
            }
        }
        cx.stop_propagation();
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
        let small = UiFont::current(cx).role_size(TypeRole::NOTE);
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
                .text_size(body_text(cx))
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

fn last_aspect(shell: WindowId, cx: &App) -> f32 {
    video_panel_in(shell, cx).map_or(0.0, |panel| panel.read(cx).stage_aspect_ratio())
}

fn opening(shell: WindowId, cx: &App) -> Option<(AspectChoice, f32)> {
    let before = video_panel_in(shell, cx)?.read(cx).aspect_choice();
    Some((before, current_aspect(shell, before, cx)?))
}

pub(crate) fn open_aspect_ratio(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = command_window(Some(window), cx) else {
        return false;
    };
    if let Some(open) = cx
        .try_global::<OpenAspectRatio>()
        .and_then(|open| open.0.get(&shell).cloned())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let Some((before, aspect)) = opening(shell, cx) else {
        return false;
    };
    let handle: DialogHandle = Rc::default();
    let view_handle = handle.clone();
    let view = cx.new(|cx| {
        let mut this = AspectRatioWindow::new(shell, before, aspect, false, view_handle, cx);
        this._media = media_session_in(shell, cx).map(|m| {
            cx.subscribe(&m, |this, _, ev: &MediaSessionChanged, cx| {
                if this.video_reopened(ev, cx) {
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
    spec.on_reject = Some(Rc::new(move |_, cx| {
        apply(shell, before, cx);
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.default_global::<OpenAspectRatio>()
        .0
        .insert(shell, opened);
    true
}

/// Opens qt-final's compact "Change aspect ratio" popover under the window point `at`, with or
/// without a video.
pub(crate) fn open_aspect_ratio_popover(
    at: Point<Pixels>,
    window: Option<&mut Window>,
    cx: &mut App,
) -> bool {
    let Some(shell) = command_window(window.as_deref(), cx) else {
        return false;
    };
    let Some(panel) = video_panel_in(shell, cx) else {
        return false;
    };
    let (before, aspect) = opening(shell, cx)
        .unwrap_or_else(|| (panel.read(cx).aspect_choice(), last_aspect(shell, cx)));
    let view = cx.new(|cx| {
        let mut this = AspectRatioWindow::new(shell, before, aspect, true, Rc::default(), cx);
        this._media = media_session_in(shell, cx).map(|m| {
            cx.subscribe(&m, |this, _, ev: &MediaSessionChanged, cx| {
                if this.video_reopened(ev, cx) {
                    this.closed = true;
                    close_stage_popover(cx);
                }
            })
        });
        this
    });
    if let Some(window) = window {
        let before = window.focused(cx);
        let focus = view.update(cx, |this, _| {
            this.return_focus = before;
            this.focus.clone()
        });
        window.focus(&focus, cx);
    }
    show_stage_popover(shell, at, view.into(), cx);
    true
}
