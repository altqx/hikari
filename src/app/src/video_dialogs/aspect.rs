use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, FocusHandle, Global, IntoElement, KeyDownEvent,
    Pixels, Point, Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_i18n::FluentValue;
use hikari_panel_video::{AspectChoice, video_panel_in};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ControlColours, Slider, body_text, rgba};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, LocaleDirectionExt as _,
    MediaSessionChanged, Modality, command_window, dispatch_global_shortcut, media_session_in,
    open_dialog_window, program_direction,
};
use hikari_theme::{TypeRole, UiFont};
use hikari_video::view_model::{aspect_from_slider, aspect_label_number, aspect_slider_value};
use hikari_visual_overlay::{close_stage_popover, show_stage_popover};

use super::kit::{DialogHandle, push_button, tr, tr_args};

const SLIDER_TALLER: i32 = 1_000_000;
const SLIDER_WIDER: i32 = 100_000;
const SLIDER_WIDTH: f32 = 400.0;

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
            focus: cx.focus_handle().tab_stop(true),
            ok_focus: cx.focus_handle().tab_stop(true),
            return_focus: None,
            handle,
            popover,
            before,
            slider: aspect_slider_value(aspect).clamp(SLIDER_WIDER, SLIDER_TALLER),
            label: label(aspect, cx),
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

    fn popover_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "tab" => return,
            "escape" => {
                self.reject(cx);
                self.give_focus_back(window, cx);
            }
            "enter" => {
                self.accept(cx);
                self.give_focus_back(window, cx);
            }
            _ if dispatch_global_shortcut(ev, window, cx) => {}
            _ => return,
        }
        cx.stop_propagation();
    }

    fn reset_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("aspect-ratio-reset", tr(cx, "video-reset"))
            .icon("restore-default")
            .on_click(cx.listener(|this, _, _, cx| this.reset(cx)))
    }

    fn form(&self, cx: &mut Context<Self>) -> Div {
        let dir = program_direction(cx);
        let view = cx.weak_entity();
        let slider = Slider::new(
            "aspect-ratio-slider",
            f64::from(self.slider),
            f64::from(SLIDER_TALLER),
            f64::from(SLIDER_WIDER),
        )
        .aria_label(tr(cx, "video-aspect-ratio-ba72cf54"))
        .track_focus(&self.focus)
        .on_change(move |value, _, cx| {
            let _ = view.update(cx, |this, cx| this.moved(value.round() as i32, cx));
        });
        div()
            .w(px(SLIDER_WIDTH))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .text_align_for(dir)
            .child(SharedString::from(self.label.clone()))
            .child(div().flex().child(slider))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .justify_between()
                    .text_color(rgba(ControlColours::active(cx).muted))
                    .text_size(UiFont::current(cx).role_size(TypeRole::NOTE))
                    .child(tr(cx, "video-taller"))
                    .child(tr(cx, "video-wider")),
            )
    }
}

impl Render for AspectRatioWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = self.form(cx);
        if !self.popover {
            return form.into_any_element();
        }
        let colours = ControlColours::active(cx);
        let dir = program_direction(cx);
        div()
            .id("aspect-ratio-popover")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .capture_key_down(cx.listener(Self::popover_key))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.accept(cx)))
            .p(px(12.0))
            .rounded(px(4.0))
            .bg(rgba(colours.panel))
            .border_1()
            .border_color(rgba(colours.line))
            .shadow_lg()
            .text_size(body_text(cx))
            .text_color(rgba(colours.text))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_align_for(dir)
                    .child(tr(cx, "video-change-aspect-ratio-069a699c")),
            )
            .child(form)
            .child(div().flex().flex_row_for(dir).child(self.reset_button(cx)))
            .into_any_element()
    }
}

impl DialogContent for AspectRatioWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.reset_button(cx).into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ok = push_button("aspect-ratio-ok", tr(cx, "video-ok"), true, true)
            .track_focus(&self.ok_focus)
            .on_click(cx.listener(|this, _, _, cx| this.accept(cx)));
        let cancel = push_button("aspect-ratio-cancel", tr(cx, "video-cancel"), false, true)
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
    let mut spec = DialogWindowSpec::titled("aspectRatio", "video-change-aspect-ratio-069a699c");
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
