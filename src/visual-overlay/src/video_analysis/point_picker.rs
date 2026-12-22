use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, Focusable,
    ImageSource, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    Pixels, Point, Render, SharedString, StyledImage as _, Subscription, Window, div, img,
    prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_shell::controls::{Button, CheckBox, FieldError, SpinBox, SpinBoxEvent, TextField};
use hikari_shell::dialog_window_handle;
use hikari_video::analysis::{FramePoint, KeyColour};

use super::{Mode, Problem, VideoAnalysis, key_rgba, problem_text};
use crate::motion_window::tr;
use crate::views::translate;
use crate::widgets::{BoundsCell, Palette, bounds_probe};

pub(super) const NATURAL_WIDTH: f32 = 584.0;
pub(super) const SPIN_WIDTH: f32 = 96.0;

type Accept = Rc<dyn Fn(&mut Window, &mut App)>;

/// qt-final `VideoPointPicker`: the video frame with the point ringed; a click, a drag or the arrow
/// keys move the point.
pub(super) struct PointPicker {
    analysis: Entity<VideoAnalysis>,
    focus: FocusHandle,
    bounds: BoundsCell,
    accept: Accept,
    _changed: Subscription,
}

impl Focusable for PointPicker {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PointPicker {
    fn new(analysis: Entity<VideoAnalysis>, accept: Accept, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            bounds: Rc::new(Cell::new(Bounds::default())),
            accept,
            _changed: cx.observe(&analysis, |_, _, cx| cx.notify()),
            analysis,
        }
    }

    fn pick_at(&self, position: Point<Pixels>, cx: &mut App) {
        let Some((width, height)) = self.still_size(cx) else {
            return;
        };
        let (zoom, left, top) = fit(self.bounds.get(), width, height);
        let x = ((f32::from(position.x) - left) / zoom).floor() as i32;
        let y = ((f32::from(position.y) - top) / zoom).floor() as i32;
        self.analysis
            .update(cx, |analysis, cx| analysis.pick(x, y, cx));
    }

    fn still_size(&self, cx: &App) -> Option<(i32, i32)> {
        let still = self.analysis.read(cx).still.as_ref()?;
        Some((still.width, still.height))
    }

    fn on_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let step = if event.keystroke.modifiers.shift {
            10
        } else {
            1
        };
        let (dx, dy) = match event.keystroke.key.as_str() {
            "left" => (-step, 0),
            "right" => (step, 0),
            "up" => (0, -step),
            "down" => (0, step),
            _ => return,
        };
        self.analysis.update(cx, |analysis, cx| {
            let FramePoint { x, y } = analysis.point;
            analysis.pick(x + dx, y + dy, cx);
        });
        cx.stop_propagation();
    }
}

fn fit(bounds: Bounds<Pixels>, width: i32, height: i32) -> (f32, f32, f32) {
    let (room_x, room_y) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let zoom = (room_x / width.max(1) as f32)
        .min(room_y / height.max(1) as f32)
        .max(f32::EPSILON);
    let left = f32::from(bounds.origin.x) + (room_x - width as f32 * zoom) / 2.0;
    let top = f32::from(bounds.origin.y) + (room_y - height as f32 * zoom) / 2.0;
    (zoom, left, top)
}

impl Render for PointPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let analysis = self.analysis.read(cx);
        let border = if self.focus.is_focused(window) {
            p.accent
        } else {
            p.line
        };
        let mut frame = div()
            .id("video-analysis-still")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .role(gpui::accesskit::Role::Image)
            .aria_label(translate(cx, "video-video-frame"))
            .relative()
            .size_full()
            .bg(p.field)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(bounds_probe(self.bounds.clone(), Some(cx.entity_id())));
        let Some(still) = &analysis.still else {
            let waiting = analysis.problem.is_none().then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.muted)
                    .child("…")
            });
            return frame.children(waiting);
        };
        let bounds = self.bounds.get();
        let (zoom, left, top) = fit(bounds, still.width, still.height);
        let x = left - f32::from(bounds.origin.x) + (analysis.point.x as f32 + 0.5) * zoom;
        let y = top - f32::from(bounds.origin.y) + (analysis.point.y as f32 + 0.5) * zoom;
        let ring = |size: f32, width: f32| {
            div()
                .absolute()
                .left(px(x - size / 2.0))
                .top(px(y - size / 2.0))
                .size(px(size))
                .rounded(px(size / 2.0))
                .border(px(width))
        };
        frame = frame
            .child(
                div().absolute().inset_0().child(
                    img(ImageSource::Render(still.image.clone()))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
            )
            .child(ring(13.0, 2.0).border_color(gpui::black()))
            .child(ring(11.0, 1.0).border_color(gpui::white()));
        frame
            .cursor(gpui::CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if event.click_count >= 2 {
                        let accept = this.accept.clone();
                        window.defer(cx, move |window, cx| accept(window, cx));
                    } else {
                        this.pick_at(event.position, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.pick_at(event.position, cx);
                }
            }))
    }
}

/// What Track colour and Find fade have in common: the picker, the point's fields and the result.
pub(super) struct SharedParts {
    pub analysis: Entity<VideoAnalysis>,
    pub picker: Entity<PointPicker>,
    x: Entity<SpinBox>,
    y: Entity<SpinBox>,
    result: Entity<InputState>,
    _changed: [Subscription; 2],
}

impl SharedParts {
    pub fn new(
        analysis: Entity<VideoAnalysis>,
        accept: Accept,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let (width, height) = analysis.read(cx).frame_size;
        let point = analysis.read(cx).point;
        let mut coordinate = |value: i32, size: i32, name: &'static str| {
            let label = translate(cx, name);
            cx.new(|cx| {
                let last = i64::from(size.max(1) - 1);
                let mut spin = SpinBox::new(i64::from(value), 0, last, window, cx);
                spin.set_aria_label(label, cx);
                spin
            })
        };
        let x = coordinate(point.x, width, "video-point-x");
        let y = coordinate(point.y, height, "video-point-y");
        let changed = [&x, &y].map(|spin| {
            let (analysis, x, y) = (analysis.clone(), x.clone(), y.clone());
            cx.subscribe(spin, move |_, _: &SpinBoxEvent, cx| {
                let (x, y) = (x.read(cx).value() as i32, y.read(cx).value() as i32);
                analysis.update(cx, |analysis, cx| analysis.pick(x, y, cx));
            })
        });
        Self {
            picker: cx.new(|cx| PointPicker::new(analysis.clone(), accept, cx)),
            result: cx.new(|cx| InputState::new(window, cx)),
            x,
            y,
            analysis,
            _changed: changed,
        }
    }

    /// Shows the analysis' current values in the fields.
    pub fn sync(&self, window: &mut Window, cx: &mut App) {
        let analysis = self.analysis.read(cx);
        let (point, ready) = (analysis.point, analysis.ready());
        let result = SharedString::from(analysis.result.clone());
        for (spin, value) in [(&self.x, point.x), (&self.y, point.y)] {
            sync_spin(spin, i64::from(value), ready, window, cx);
        }
        if self.result.read(cx).value() != result {
            self.result
                .update(cx, |input, cx| input.set_value(result, window, cx));
        }
    }

    /// Takes half-typed numbers, then writes the result to the lines and closes the window.
    pub fn apply(&self, window: &mut Window, cx: &mut App) {
        for spin in [&self.x, &self.y] {
            spin.update(cx, |spin, cx| spin.commit(window, cx));
        }
        let (x, y) = (self.x.read(cx).value(), self.y.read(cx).value());
        self.analysis
            .update(cx, |analysis, cx| analysis.pick(x as i32, y as i32, cx));
        let mode = self.analysis.read(cx).mode;
        if self.analysis.update(cx, |analysis, cx| analysis.apply(cx))
            && let Some(open) = dialog_window_handle(mode.dialog_id(), cx)
        {
            open.accept(cx);
        }
    }

    pub fn body(&self, cx: &App) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_color(Palette::of(cx).muted)
                    .child(SharedString::from(self.summary(cx))),
            )
            .child(
                div()
                    .w_full()
                    .flex_basis(px(250.0))
                    .flex_grow_1()
                    .flex_shrink_1()
                    .min_h(px(135.0))
                    .min_w(px(240.0))
                    .child(self.picker.clone()),
            )
    }

    fn summary(&self, cx: &App) -> String {
        let analysis = self.analysis.read(cx);
        let lines = &analysis.lines;
        let start = time_text(lines.iter().map(|l| l.start_ms).min().unwrap_or(0));
        let end = time_text(lines.iter().map(|l| l.end_ms).max().unwrap_or(0));
        match analysis.mode {
            Mode::TrackColour => tr(
                cx,
                "video-selected-lines-to-frames-frames",
                Some(lines.len() as i64),
                &[
                    ("arg1", start),
                    ("arg2", end),
                    ("arg3", analysis.frames.len().to_string()),
                ],
            ),
            Mode::FindFade => tr(
                cx,
                "video-line-to-frames-the-point",
                Some(lines.first().map_or(0, |l| l.frames.count)),
                &[
                    ("arg1", analysis.line_number.to_string()),
                    ("arg2", start),
                    ("arg3", end),
                ],
            ),
        }
    }

    pub fn point_row(&self) -> Div {
        row(8.0)
            .child("X")
            .child(div().w(px(SPIN_WIDTH)).child(self.x.clone()))
            .child("Y")
            .child(div().w(px(SPIN_WIDTH)).child(self.y.clone()))
    }

    pub fn follow_box(&self, tip: &'static str, cx: &App) -> CheckBox {
        let analysis = self.analysis.clone();
        CheckBox::new(
            "video-analysis-follow",
            translate(cx, "video-follow-tracking-data"),
        )
        .checked(analysis.read(cx).track.is_some())
        .disabled(!analysis.read(cx).ready())
        .tooltip(translate(cx, tip))
        .on_toggle(move |on, _, cx| analysis.update(cx, |analysis, cx| analysis.set_follow(on, cx)))
    }

    pub fn result_field(&self, cx: &App) -> TextField {
        TextField::new("video-analysis-result", &self.result)
            .read_only(true)
            .font("monospace", hikari_shell::controls::BODY_TEXT)
            .aria_label(translate(cx, "video-result"))
    }

    pub fn problem(&self, cx: &App) -> FieldError {
        let analysis = self.analysis.read(cx);
        let text = |problem: Problem| problem_text(problem, analysis.mode, cx);
        FieldError::new(
            "video-analysis-problem",
            analysis.problem.map(text).unwrap_or_default(),
        )
    }

    pub fn progress(&self, cx: &App) -> AnyElement {
        let analysis = self.analysis.read(cx);
        let (text, read) = if analysis.reading {
            ("video-reading-frame-of", analysis.frames_read + 1)
        } else {
            ("video-read-of-frames", analysis.frames_read)
        };
        let args = [
            ("arg1", read.to_string()),
            ("arg2", analysis.frames.len().to_string()),
        ];
        div()
            .text_color(Palette::of(cx).muted)
            .child(SharedString::from(tr(cx, text, None, &args)))
            .into_any_element()
    }

    pub fn buttons(&self, apply: Accept, cx: &App) -> Vec<AnyElement> {
        let analysis = self.analysis.read(cx);
        let id = analysis.mode.dialog_id();
        vec![
            Button::new("video-analysis-apply", translate(cx, "video-apply"))
                .primary()
                .disabled(!analysis.can_apply())
                .on_click(move |_, window, cx| apply(window, cx))
                .into_any_element(),
            Button::new("video-analysis-cancel", translate(cx, "video-cancel"))
                .on_click(move |_, _, cx| {
                    if let Some(open) = dialog_window_handle(id, cx) {
                        open.reject(cx);
                    }
                })
                .into_any_element(),
        ]
    }
}

pub(super) fn sync_spin(
    spin: &Entity<SpinBox>,
    value: i64,
    enabled: bool,
    window: &mut Window,
    cx: &mut App,
) {
    spin.update(cx, |spin, cx| {
        spin.set_disabled(!enabled, cx);
        if spin.value() != value {
            spin.set_value_quiet(value, window, cx);
        }
    });
}

pub(super) fn swatch(colour: Option<KeyColour>, p: &Palette) -> Div {
    div()
        .flex_none()
        .size(px(22.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(p.line)
        .when_some(colour, |swatch, colour| swatch.bg(key_rgba(colour)))
}

pub(super) fn row(gap: f32) -> Div {
    div().flex().flex_row().items_center().gap(px(gap))
}

pub(super) fn bold(text: SharedString) -> Div {
    div().font_weight(gpui::FontWeight::BOLD).child(text)
}

fn time_text(ms: i64) -> String {
    let cs = (ms / 10) % 100;
    let s = (ms / 1000) % 60;
    let m = (ms / 60_000) % 60;
    let h = ms / 3_600_000;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}
