use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, Focusable,
    IntoElement, Render, SharedString, Subscription, Window, div, prelude::*, px, size,
};
use hikari_a11y::ControlA11yExt;
use hikari_settings::WindowId;
use hikari_shell::controls::{CheckBox, SpinBox, SpinBoxEvent};
use hikari_shell::{AppDialog, DialogContent, dialog_body, program_direction, show_dialog_window};
use hikari_video::analysis::{FadeOptions, KeyColour};

use super::fade_chart::FadeChart;
use super::point_picker::{NATURAL_WIDTH, SPIN_WIDTH, SharedParts, bold, swatch};
use super::{Mode, VideoAnalysis, colour_name, open, problem_text, raise_open};
use crate::dialog_kit::sync_spin;
use crate::host::commit_typed_text;
use crate::motion_window::tr;
use crate::views::translate;
use crate::widgets::{BoundsCell, Palette, bounds_probe, row, tip_builder};

const FARTHEST_COLOUR: i64 = 442;

/// qt-final `FindFadeDialog`: finds where the point reaches and leaves its colour and writes that as
/// `\fad`.
struct FindFadeView {
    parts: SharedParts,
    tolerance: Entity<SpinBox>,
    chart: BoundsCell,
    _subscriptions: [Subscription; 2],
}

impl Focusable for FindFadeView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.parts.picker.focus_handle(cx)
    }
}

impl FindFadeView {
    fn new(analysis: Entity<VideoAnalysis>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tolerance_label = translate(cx, "video-tolerance");
        let start = analysis.read(cx).fade_options.tolerance as i64;
        let tolerance = cx.new(|cx| {
            let mut spin = SpinBox::new(start, 0, FARTHEST_COLOUR, window, cx);
            spin.set_aria_label(tolerance_label, cx);
            spin
        });
        let subscriptions = [
            cx.observe_in(&analysis, window, |this, _, window, cx| {
                this.sync(window, cx);
                cx.notify();
            }),
            cx.subscribe(&tolerance, |this, _, _: &SpinBoxEvent, cx| {
                this.take_tolerance(cx);
            }),
        ];
        let this = cx.weak_entity();
        let accept = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.apply(window, cx));
        });
        let view = Self {
            parts: SharedParts::new(analysis, accept, window, cx),
            tolerance,
            chart: Rc::new(Cell::new(Bounds::default())),
            _subscriptions: subscriptions,
        };
        view.sync(window, cx);
        view
    }

    fn sync(&self, window: &mut Window, cx: &mut App) {
        self.parts.sync(window, cx);
        let analysis = self.parts.analysis.read(cx);
        let (ready, tolerance) = (analysis.ready(), analysis.fade_options.tolerance as i64);
        sync_spin(&self.tolerance, tolerance, ready, window, cx);
    }

    fn change(&self, cx: &mut App, change: impl FnOnce(&mut FadeOptions)) {
        self.parts
            .analysis
            .update(cx, |analysis, cx| analysis.set_fade_options(cx, change));
    }

    fn take_tolerance(&self, cx: &mut App) {
        let tolerance = self.tolerance.read(cx).value() as f64;
        self.change(cx, |options| options.tolerance = tolerance);
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tolerance
            .update(cx, |spin, cx| spin.commit(window, cx));
        self.take_tolerance(cx);
        self.parts.apply(window, cx);
    }

    fn fade_box(
        &self,
        id: &'static str,
        text: &'static str,
        of: fn(&mut FadeOptions) -> &mut bool,
        cx: &Context<Self>,
    ) -> CheckBox {
        let analysis = self.parts.analysis.read(cx);
        let mut options = analysis.fade_options;
        let weak = cx.weak_entity();
        CheckBox::new(id, translate(cx, text))
            .checked(*of(&mut options))
            .disabled(!analysis.ready())
            .on_toggle(move |on, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.change(cx, |options| *of(options) = on);
                });
            })
    }

    fn options(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let colour = self.parts.analysis.read(cx).colour();
        let label = |text: &'static str| div().child(translate(cx, text));
        let KeyColour { r, g, b } = colour.unwrap_or_default();
        let labels = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(label("video-point").h(px(26.0)).flex().items_center())
            .child(label("video-find").h(px(26.0)).flex().items_center());
        let point = self
            .parts
            .point_row(cx)
            .h(px(26.0))
            .child(label("video-colour-afb30090"))
            .child(
                swatch(colour, p)
                    .id("find-fade-colour")
                    .a11y_static_text(colour_name([r, g, b], cx)),
            )
            .child(
                self.parts
                    .follow_box("video-moves-the-point-with-after-0a37482b", cx),
            );
        let tip = translate(cx, "video-how-far-in-rgb-a");
        let find = row(8.0, program_direction(cx))
            .h(px(26.0))
            .child(self.fade_box("find-fade-in", "video-fade-in", |o| &mut o.fade_in, cx))
            .child(self.fade_box("find-fade-out", "video-fade-out", |o| &mut o.fade_out, cx))
            .child(label("video-tolerance"))
            .child(
                div()
                    .id("find-fade-tolerance")
                    .w(px(SPIN_WIDTH))
                    .tooltip(tip_builder(tip))
                    .child(self.tolerance.clone()),
            );
        row(8.0, program_direction(cx))
            .items_start()
            .child(labels)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(point)
                    .child(find),
            )
    }

    fn chart(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let analysis = self.parts.analysis.read(cx);
        let mark = |frame: Option<i64>, text: &'static str| {
            let index = analysis.fade_index(frame)?;
            let args = [("arg1", (index + 1).to_string())];
            Some((index, SharedString::from(tr(cx, text, None, &args))))
        };
        let chart = FadeChart {
            distances: if analysis.reading {
                Vec::new()
            } else {
                analysis.distances()
            },
            tolerance: analysis.fade_options.tolerance,
            fade_in: mark(analysis.fade.in_frame, "video-fade-in-ends-frame"),
            fade_out: mark(analysis.fade.out_frame, "video-fade-out-starts-frame"),
        };
        let title = translate(cx, "video-distance-from-the-colour-on");
        let probe = bounds_probe(self.chart.clone(), Some(cx.entity_id()));
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(bold(title))
            .child(chart.element(self.chart.clone(), probe, p))
    }
}

impl Render for FindFadeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let result = row(8.0, program_direction(cx))
            .child(bold(translate(cx, "video-result")))
            .child(div().flex_1().min_w_0().child(self.parts.result_field(cx)));
        let body = self
            .parts
            .body(cx)
            .child(self.options(&p, cx))
            .child(self.chart(&p, cx))
            .child(result)
            .children(self.parts.problem(cx));
        dialog_body(NATURAL_WIDTH, body)
    }
}

impl AppDialog for FindFadeView {
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(window, cx);
    }
}

impl DialogContent for FindFadeView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.parts.progress(cx)]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = cx.weak_entity();
        let apply = Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.apply(window, cx));
        });
        self.parts.buttons(apply, cx)
    }
}

/// Opens Find fade for the active line, or returns the reason it can't.
pub fn open_find_fade(shell: WindowId, cx: &mut App) -> Result<(), SharedString> {
    let mode = Mode::FindFade;
    if raise_open(mode, cx) {
        return Ok(());
    }
    commit_typed_text(shell, cx);
    let analysis = open(shell, mode, cx).map_err(|problem| problem_text(problem, mode, cx))?;
    let mut spec = super::dialog_spec(&analysis, cx);
    spec.shrink = size(px(0.0), px(115.0));
    show_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| FindFadeView::new(analysis.clone(), window, cx)),
        cx,
    );
    Ok(())
}
