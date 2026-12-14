use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::DocumentId;
use hikari_grid_core::set_new_fps;
use hikari_i18n::FluentValue;

use super::active_session;
use super::kit::{
    self, DialogBody, Palette, body_column, button, editable_combo, footer, input_text, label,
    set_input, tr, tr_args,
};

const DIALOG_ID: &str = "setNewFps";
const PRESETS: [&str; 6] = ["23.976", "24", "25", "29.97", "30", "60"];

pub(super) fn open(cx: &mut App) {
    kit::open_dialog(DIALOG_ID, true, (300.0, 150.0), cx, SetNewFpsWindow::new);
}

fn rate(text: &str) -> Option<f64> {
    let t = text.trim();
    let well_formed = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.matches('.').count() <= 1
        && t != ".";
    if !well_formed {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| *v > 0.0)
}

struct SetNewFpsWindow {
    focus: FocusHandle,
    opened_for: Option<DocumentId>,
    old_fps: Entity<InputState>,
    new_fps: Entity<InputState>,
    open_combo: Option<&'static str>,
    _subs: Vec<Subscription>,
}

impl SetNewFpsWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let digits = |window: &mut Window, cx: &mut Context<Self>, value: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .validate(|text, _| text.chars().all(|c| c.is_ascii_digit() || c == '.'))
            })
        };
        let old_fps = digits(window, cx, PRESETS[0]);
        let new_fps = digits(window, cx, PRESETS[2]);
        let subs = [&old_fps, &new_fps]
            .map(|state| {
                cx.subscribe(state, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .into_iter()
            .collect();
        Self {
            focus: cx.focus_handle(),
            opened_for: active_session(cx).map(|(id, _)| id),
            old_fps,
            new_fps,
            open_combo: None,
            _subs: subs,
        }
    }

    fn rates(&self, cx: &App) -> (Option<f64>, Option<f64>) {
        (
            rate(&input_text(&self.old_fps, cx)),
            rate(&input_text(&self.new_fps, cx)),
        )
    }

    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(old), Some(new)) = self.rates(cx) else {
            return;
        };
        let Some((id, session)) = active_session(cx) else {
            window.remove_window();
            return;
        };
        if Some(id) != self.opened_for {
            window.remove_window();
            return;
        }
        let done = session.update(cx, |s, cx| {
            s.update_session(cx, |session| set_new_fps(session, old, new))
        });
        if done.is_ok() {
            window.remove_window();
        }
    }

    fn field(
        &self,
        id: &'static str,
        state: &Entity<InputState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let presets: Vec<SharedString> = PRESETS
            .iter()
            .map(|p| SharedString::new_static(p))
            .collect();
        let target = state.clone();
        editable_combo(
            id,
            state,
            &presets,
            112.0,
            self.open_combo == Some(id),
            window,
            cx,
            cx.listener(move |this, open: &bool, _, cx| {
                this.open_combo = open.then_some(id);
                cx.notify();
            }),
            cx.listener(move |_, i: &usize, window, cx| {
                set_input(&target, PRESETS[*i], window, cx);
                cx.notify();
            }),
        )
    }
}

impl Focusable for SetNewFpsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for SetNewFpsWindow {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "conversion-set-new-fps")
    }

    fn natural_width(&self) -> f32 {
        0.0
    }

    fn press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx);
    }
}

impl Render for SetNewFpsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let (old, new) = self.rates(cx);
        let problem = |cx: &App| {
            div()
                .text_color(p.danger)
                .child(tr(cx, "conversion-type-a-frame-rate-such"))
        };
        let caption = |text: SharedString| label(text).pt(px(6.0));
        let old_column = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.field("oldFps", &self.old_fps.clone(), window, cx))
            .when(old.is_none(), |d| d.child(problem(cx)));
        let scale = old.zip(new).map(|(o, n)| {
            tr_args(
                cx,
                "conversion-every-start-and-end-time",
                &[("arg1", FluentValue::from(format!("{:.3}", o / n)))],
            )
        });
        let new_column = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(self.field("newFps", &self.new_fps.clone(), window, cx))
            .when(new.is_none(), |d| d.child(problem(cx)))
            .when_some(scale, |d, text| {
                d.child(div().text_color(p.muted).child(text))
            });
        let usable = old.is_some() && new.is_some();
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .child(
                body_column().child(
                    div()
                        .grid()
                        .grid_cols_max_content(2)
                        .gap_x(px(12.0))
                        .gap_y(px(12.0))
                        .child(caption(tr(cx, "conversion-subtitles-fps")))
                        .child(old_column)
                        .child(caption(tr(cx, "conversion-new-fps")))
                        .child(new_column),
                ),
            )
            .child(footer(
                Vec::new(),
                vec![
                    button(
                        "fpsOk",
                        tr(cx, "conversion-change-fps"),
                        true,
                        usable,
                        cx,
                        cx.listener(|this, _, window, cx| this.change(window, cx)),
                    )
                    .into_any_element(),
                    button(
                        "fpsCancel",
                        tr(cx, "conversion-cancel"),
                        false,
                        true,
                        cx,
                        |_, window, _| window.remove_window(),
                    )
                    .into_any_element(),
                ],
            ))
    }
}
