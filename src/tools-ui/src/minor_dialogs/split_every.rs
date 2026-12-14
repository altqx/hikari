use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_grid_core::{SplitUnit, split_every};
use hikari_settings::ids;
use serde_json::{Value, json};

use super::kit::{
    self, DialogBody, Palette, body_column, button, footer, label, new_input, parse_int, segmented,
    set_input, spin_box, tr,
};
use super::{active_session, set_setting_text, setting_text, video_timebase};

const DIALOG_ID: &str = "splitEvery";
const MAX_COUNT: i64 = 100_000;
const DEFAULT_COUNT: i64 = 10;

pub(super) fn open(cx: &mut App) {
    kit::open_dialog(DIALOG_ID, true, (360.0, 150.0), cx, SplitEveryDialog::new);
}

struct SplitEveryDialog {
    focus: FocusHandle,
    count: Entity<InputState>,
    seconds: bool,
    _count_sub: gpui::Subscription,
}

fn remembered(cx: &App) -> (i64, bool) {
    let raw = setting_text(ids::GRID_SPLIT_EVERY, cx);
    let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&raw) else {
        return (DEFAULT_COUNT, false);
    };
    let count = o
        .get("count")
        .and_then(Value::as_i64)
        .filter(|n| *n > 0)
        .map_or(DEFAULT_COUNT, |n| n.min(MAX_COUNT));
    let seconds = o.get("unit").and_then(Value::as_str) == Some("seconds");
    (count, seconds)
}

impl SplitEveryDialog {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (count, seconds) = remembered(cx);
        let count = new_input(count.to_string(), None, window, cx);
        let sub = cx.subscribe(&count, |_, _, _: &InputEvent, cx| cx.notify());
        count.update(cx, |s, cx| s.focus(window, cx));
        Self {
            focus: cx.focus_handle(),
            count,
            seconds,
            _count_sub: sub,
        }
    }

    fn usable(&self, cx: &App) -> bool {
        self.seconds || video_timebase(cx).is_some()
    }

    fn value(&self, cx: &App) -> i64 {
        parse_int(&self.count, cx)
            .unwrap_or(DEFAULT_COUNT)
            .clamp(1, MAX_COUNT)
    }

    fn step(&mut self, delta: i64, window: &mut Window, cx: &mut Context<Self>) {
        let next = (self.value(cx) + delta).clamp(1, MAX_COUNT);
        set_input(&self.count, next.to_string(), window, cx);
        cx.notify();
    }

    fn split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.usable(cx) {
            return;
        }
        let count = self.value(cx);
        let unit = if self.seconds {
            SplitUnit::Seconds
        } else {
            SplitUnit::Frames
        };
        set_setting_text(
            ids::GRID_SPLIT_EVERY,
            json!({ "count": count, "unit": if self.seconds { "seconds" } else { "frames" } })
                .to_string(),
            cx,
        );
        let timebase = video_timebase(cx).unwrap_or_default();
        if let Some((_, session)) = active_session(cx) {
            session
                .update(cx, |s, cx| {
                    s.update_session(cx, |session| {
                        split_every(session, &timebase, count as i32, unit, None)
                    })
                })
                .ok();
        }
        window.remove_window();
    }
}

impl Focusable for SplitEveryDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for SplitEveryDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "grid-split-every")
    }

    fn natural_width(&self) -> f32 {
        0.0
    }

    fn press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.split(window, cx);
    }
}

impl Render for SplitEveryDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let usable = self.usable(cx);
        let p = Palette::of(cx);
        let row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(label(tr(cx, "grid-every")))
            .child(spin_box(
                &self.count,
                120.0,
                true,
                window,
                cx,
                cx.listener(|this, delta: &i64, window, cx| this.step(*delta, window, cx)),
            ))
            .child(segmented(
                "splitEveryUnit",
                vec![tr(cx, "grid-frames"), tr(cx, "grid-seconds")],
                usize::from(self.seconds),
                cx,
                cx.listener(|this, index: &usize, _, cx| {
                    this.seconds = *index == 1;
                    cx.notify();
                }),
            ));
        let body = body_column().child(div().flex().flex_col().gap(px(10.0)).child(row).when(
            !usable,
            |d| {
                d.child(
                    div()
                        .text_color(p.muted)
                        .child(tr(cx, "grid-frames-need-a-video")),
                )
            },
        ));
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .child(body)
            .child(footer(
                Vec::new(),
                vec![
                    button(
                        "splitEveryApply",
                        tr(cx, "grid-split"),
                        true,
                        usable,
                        cx,
                        cx.listener(|this, _, window, cx| this.split(window, cx)),
                    )
                    .into_any_element(),
                    button(
                        "splitEveryCancel",
                        tr(cx, "grid-cancel"),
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
