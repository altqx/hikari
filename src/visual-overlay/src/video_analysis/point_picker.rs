use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, Focusable,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_ass::ass_time_text;
use hikari_shell::controls::{
    Button, CheckBox, ControlColours, FieldError, SpinBox, SpinBoxEvent, TextField, busy_ring,
};
use hikari_shell::{
    LocaleDirectionExt as _, colour_to_rgba, dialog_window_handle, program_direction,
};
use hikari_video::analysis::{FramePoint, KeyColour};

use super::{Mode, VideoAnalysis, key_rgba, problem_text};
use crate::dialog_kit::sync_spin;
use crate::motion_window::tr;
use crate::read_lines::{Standing, current_frame_button, lines_bar, use_selected_button};
use crate::views::translate;
use crate::widgets::{BoundsCell, Palette, bounds_probe, fit, fitted_picture, row};

pub(super) const NATURAL_WIDTH: f32 = 584.0;
pub(super) const SPIN_WIDTH: f32 = 120.0;

type Accept = Rc<dyn Fn(&mut Window, &mut App)>;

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

impl Render for PointPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let analysis = self.analysis.read(cx);
        let border = if self.focus.is_focused(window) {
            colour_to_rgba(p.roles.focus())
        } else {
            p.line
        };
        let mut frame = div()
            .id("video-analysis-still")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .role(gpui::accesskit::Role::Image)
            .aria_label(translate(cx, "video-video-frame"))
            .aria_description(translate(cx, "video-arrow-keys-move-the-point-5956a9e4"))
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
                    .child(busy_ring(
                        "video-analysis-reading",
                        32.0,
                        &ControlColours::active(cx),
                    ))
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
            .child(fitted_picture(
                &still.image,
                bounds,
                still.width,
                still.height,
            ))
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

pub(super) struct SharedParts {
    pub analysis: Entity<VideoAnalysis>,
    pub picker: Entity<PointPicker>,
    x: Entity<SpinBox>,
    y: Entity<SpinBox>,
    result: Entity<InputState>,
    accept: Accept,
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
            picker: cx.new(|cx| PointPicker::new(analysis.clone(), accept.clone(), cx)),
            result: cx.new(|cx| InputState::new(window, cx)),
            x,
            y,
            accept,
            analysis,
            _changed: changed,
        }
    }

    pub fn sync(&self, window: &mut Window, cx: &mut App) {
        let analysis = self.analysis.read(cx);
        let (point, ready) = (analysis.point, analysis.ready());
        let result = SharedString::from(analysis.result.clone());
        let (width, height) = analysis.frame_size;
        for (spin, value, size) in [(&self.x, point.x, width), (&self.y, point.y, height)] {
            spin.update(cx, |spin, _| spin.set_max(i64::from(size.max(1) - 1)));
            sync_spin(spin, i64::from(value), ready, window, cx);
        }
        if self.result.read(cx).value() != result {
            self.result
                .update(cx, |input, cx| input.set_value(result, window, cx));
        }
    }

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
            .text_align_for(program_direction(cx))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                row(12.0, program_direction(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(Palette::of(cx).muted)
                            .child(SharedString::from(self.summary(cx))),
                    )
                    .child(self.use_current_frame(cx)),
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
        let lines = &analysis.analysed;
        let start = ass_time_text(lines.iter().map(|l| l.start_ms).min().unwrap_or(0));
        let end = ass_time_text(lines.iter().map(|l| l.end_ms).max().unwrap_or(0));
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

    pub fn point_row(&self, cx: &App) -> Div {
        row(8.0, program_direction(cx))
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
            .font(
                hikari_theme::DEFAULT_MONO_FONT_FAMILY,
                hikari_shell::controls::BODY_TEXT,
            )
            .aria_label(translate(cx, "video-result"))
    }

    pub fn problem(&self, cx: &App) -> Option<FieldError> {
        let analysis = self.analysis.read(cx);
        let text = problem_text(analysis.problem?, analysis.mode, cx);
        Some(FieldError::new("video-analysis-problem", text))
    }

    fn use_current_frame(&self, cx: &App) -> AnyElement {
        let analysis = self.analysis.read(cx);
        let enabled = analysis.lines.standing(cx) == Standing::AsRead;
        let tool = self.analysis.downgrade();
        current_frame_button(enabled, &tool, VideoAnalysis::use_current_frame, cx)
    }

    pub fn use_selected(&self, cx: &App) -> AnyElement {
        let lines = &self.analysis.read(cx).lines;
        use_selected_button(lines, &self.analysis.downgrade(), cx)
    }

    pub fn lines_bar(&self, window: &Window, cx: &App) -> Option<Div> {
        let lines = &self.analysis.read(cx).lines;
        lines_bar(lines, &self.analysis.downgrade(), window, cx)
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

    pub fn buttons(&self, cx: &App) -> Vec<AnyElement> {
        let analysis = self.analysis.read(cx);
        let accept = self.accept.clone();
        let id = analysis.mode.dialog_id();
        vec![
            Button::new("video-analysis-apply", translate(cx, "video-apply"))
                .primary()
                .disabled(!analysis.can_apply())
                .on_click(move |_, window, cx| accept(window, cx))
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

pub(super) fn swatch(colour: Option<KeyColour>, p: &Palette) -> Div {
    div()
        .flex_none()
        .size(px(22.0))
        .rounded(px(3.0))
        .border_1()
        .border_color(p.line)
        .when_some(colour, |swatch, colour| swatch.bg(key_rgba(colour)))
}

pub(super) fn bold(text: SharedString) -> Div {
    div().font_weight(gpui::FontWeight::BOLD).child(text)
}
