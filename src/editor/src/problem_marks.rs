use std::ops::Range;
use std::time::Duration;

use gpui::{
    Bounds, Context, Pixels, Point, SharedString, Task, Window, anchored, deferred, fill, point,
    prelude::*, px, size,
};
use hikari_seams::ProblemSeverity;
use hikari_shell::controls::tooltip_body;
use hikari_theme::{Colour, Roles};

use crate::ass_input::AssTextInput;

const TIP_DELAY: Duration = Duration::from_millis(600);
pub(crate) const TIP_BELOW_POINTER: Pixels = px(18.0);
const STROKE: f32 = 1.2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemMark {
    /// UTF-8 range in the shown text.
    pub range: Range<usize>,
    pub severity: ProblemSeverity,
    pub tip: SharedString,
}

#[derive(Default)]
pub(crate) struct ProblemHover {
    range: Option<Range<usize>>,
    pointer: Point<Pixels>,
    tip: Option<SharedString>,
    delay: Option<Task<()>>,
}

pub(crate) struct MarkedRow {
    pub(crate) origin: Point<Pixels>,
    pub(crate) width: Pixels,
    pub(crate) severity: ProblemSeverity,
}

fn colour(severity: ProblemSeverity, roles: &Roles) -> Colour {
    match severity {
        ProblemSeverity::Error => roles.danger(),
        ProblemSeverity::Warning => roles.warning(),
        ProblemSeverity::Info => roles.accent(),
        ProblemSeverity::Hint => roles.muted(),
    }
}

impl MarkedRow {
    pub(crate) fn paint(&self, line_height: Pixels, roles: &Roles, window: &mut Window) {
        let colour = colour(self.severity, roles).to_hsla();
        let bottom = self.origin.y + line_height;
        let offset = (line_height * 0.14).clamp(px(1.5), px(5.0));
        let stroke = (f32::from(line_height) * 0.065).clamp(STROKE, 3.0);
        if self.severity != ProblemSeverity::Hint {
            window.paint_underline(
                point(self.origin.x, bottom - offset),
                self.width,
                &gpui::UnderlineStyle {
                    color: Some(colour),
                    thickness: px(stroke),
                    wavy: true,
                },
            );
            return;
        }
        let dots = (self.width / px(stroke * 3.0)).ceil() as usize;
        for dot in 0..dots {
            let left = self.origin.x + px(dot as f32 * stroke * 3.0);
            window.paint_quad(fill(
                Bounds::new(
                    point(
                        left,
                        bottom - (offset * 0.5).max(px(1.0)) - px(stroke / 2.0),
                    ),
                    size(px(stroke), px(stroke)),
                ),
                colour,
            ));
        }
    }
}

impl AssTextInput {
    pub fn set_problem_marks(&mut self, marks: Vec<ProblemMark>, cx: &mut Context<Self>) {
        if self.problem_marks == marks {
            return;
        }
        self.problem_marks = marks;
        self.leave_problem(cx);
        cx.notify();
    }

    pub(crate) fn hover_problem(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        self.problem_hover.pointer = pointer;
        let mark = self
            .text_index_under(pointer)
            .and_then(|at| self.problem_marks.iter().find(|m| m.range.contains(&at)));
        let Some(mark) = mark else {
            return self.leave_problem(cx);
        };
        if self.problem_hover.range.as_ref() == Some(&mark.range) {
            if self.problem_hover.tip.is_some() {
                cx.notify();
            }
            return;
        }
        let tip = mark.tip.clone();
        self.problem_hover.range = Some(mark.range.clone());
        self.problem_hover.tip = None;
        self.problem_hover.delay = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TIP_DELAY).await;
            this.update(cx, |this, cx| {
                this.problem_hover.tip = Some(tip);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn leave_problem(&mut self, cx: &mut Context<Self>) {
        if self.problem_hover.range.take().is_some() {
            self.problem_hover.tip = None;
            self.problem_hover.delay = None;
            cx.notify();
        }
    }

    pub(crate) fn over_a_problem(&self) -> bool {
        self.problem_hover.range.is_some()
    }

    pub(crate) fn problem_tip(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let tip = self.problem_hover.tip.clone()?;
        let at = self.problem_hover.pointer + point(px(0.0), TIP_BELOW_POINTER);
        Some(deferred(
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(6.0))
                .child(tooltip_body(tip, window, cx)),
        ))
    }
}
