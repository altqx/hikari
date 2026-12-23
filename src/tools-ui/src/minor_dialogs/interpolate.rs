use std::collections::BTreeMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::{DocumentId, LineId};
use hikari_i18n::FluentValue;
use hikari_settings::WindowId;
use hikari_shell::{
    DialogContent, DocumentSessionChanged, LocaleDirectionExt as _, program_direction,
};
use hikari_theme::{TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::interpolate::{self, Change, Options, Plan, Problem, Skip};
use hikari_tools::tag_lerp::{Kind, tag_spec};

use super::active_session;
use hikari_shell::controls::HkTooltip as _;

use super::kit::{
    self, DialogBody, Palette, body_column, button, checkbox, input_text, label, list_bar,
    list_frame, mirrored_row, new_input, notice, text_field, tr, tr_args,
};

const DIALOG_ID: &str = "interpolateLines";
const MONO_CHAR_PX: f32 = 7.8;

pub(super) fn open(shell: WindowId, cx: &mut App) {
    kit::open_dialog(DIALOG_ID, false, shell, cx, move |window, cx| {
        InterpolateLinesWindow::new(shell, window, cx)
    });
}

#[derive(Default)]
struct PlanView {
    count: usize,
    first_row: usize,
    last_row: usize,
    problem: Option<SharedString>,
    changes: Vec<Change>,
    start_block_only: bool,
    results: Vec<(usize, String)>,
}

struct InterpolateLinesWindow {
    shell: WindowId,
    focus: FocusHandle,
    results_scroll: ScrollHandle,
    document: Option<DocumentId>,
    accel: Entity<InputState>,
    shortest: bool,
    cascade: bool,
    excluded: Vec<String>,
    failure: Option<SharedString>,
    plan: PlanView,
    _subs: Vec<Subscription>,
}

fn problem_text(problem: Problem, cx: &App) -> SharedString {
    match problem {
        Problem::TooFewLines => tr(cx, "interpolate-select-at-least-three-lines"),
        Problem::NothingChanges => tr(cx, "interpolate-the-first-and-last-lines-edee4f77"),
    }
}

fn skip_text(skip: Skip, cx: &App) -> Option<SharedString> {
    match skip {
        Skip::None => None,
        Skip::DifferentShapes => Some(tr(cx, "interpolate-the-clips-have-different-shapes")),
        Skip::RectAndDrawing => Some(tr(cx, "interpolate-one-clip-is-a-rectangle")),
        Skip::OneSidedClip => Some(tr(cx, "interpolate-only-one-of-the-two")),
        Skip::DifferentTransforms => {
            Some(tr(cx, "interpolate-the-transforms-have-different-shapes"))
        }
    }
}

fn value_of(tag: &str, name: &str) -> String {
    tag.get(1 + name.len()..).unwrap_or_default().to_owned()
}

fn swatch(value: &str) -> Option<Hsla> {
    let hex: String = value
        .chars()
        .filter(|c| !matches!(c, '&' | 'H' | 'h'))
        .collect();
    let bgr = u32::from_str_radix(&hex, 16).ok()?;
    let rgb = ((bgr & 0xFF) << 16) | (bgr & 0xFF00) | ((bgr >> 16) & 0xFF);
    Some(gpui::rgb(rgb).into())
}

impl InterpolateLinesWindow {
    fn new(shell: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let accel = new_input("1", None, window, cx);
        let mut subs = vec![cx.subscribe(&accel, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.replan(cx);
            }
        })];
        let active = active_session(shell, cx);
        if let Some((_, entity)) = &active {
            subs.push(
                cx.subscribe(entity, |this, _, _: &DocumentSessionChanged, cx| {
                    this.replan(cx)
                }),
            );
        }
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            results_scroll: ScrollHandle::new(),
            document: active.map(|(id, _)| id),
            accel,
            shortest: false,
            cascade: false,
            excluded: Vec::new(),
            failure: None,
            plan: PlanView::default(),
            _subs: subs,
        };
        this.replan(cx);
        this
    }

    fn options(&self, cx: &App) -> Options {
        let accel = input_text(&self.accel, cx)
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| *v != 0.0)
            .unwrap_or(1.0)
            .clamp(0.01, 10.0);
        Options {
            accel,
            shortest_rotation: self.shortest,
            cascade: self.cascade,
            excluded: self.excluded.clone(),
        }
    }

    fn replan(&mut self, cx: &mut Context<Self>) {
        let options = self.options(cx);
        let Some((id, entity)) = active_session(self.shell, cx) else {
            self.plan = PlanView::default();
            cx.notify();
            return;
        };
        if Some(id) != self.document {
            self.plan = PlanView::default();
            cx.notify();
            return;
        }
        let session = entity.read(cx).session();
        let run = interpolate::selected_run(session, None);
        let rows: BTreeMap<LineId, usize> = session
            .document()
            .lines()
            .enumerate()
            .map(|(i, l)| (l.id, i + 1))
            .collect();
        let mut view = PlanView {
            count: run.ids.len(),
            first_row: run.ids.first().map_or(0, |id| rows[id]),
            last_row: run.ids.last().map_or(0, |id| rows[id]),
            ..PlanView::default()
        };
        match interpolate::plan(&run.lines, &options) {
            Err(problem) => view.problem = Some(problem_text(problem, cx)),
            Ok(Plan {
                changes,
                start_block_only,
                texts,
            }) => {
                view.changes = changes;
                view.start_block_only = start_block_only;
                view.results = run
                    .ids
                    .iter()
                    .zip(run.lines.iter())
                    .zip(texts)
                    .filter(|((_, line), text)| *text != line.text)
                    .map(|((id, _), text)| (rows[id], text))
                    .collect();
            }
        }
        self.plan = view;
        cx.notify();
    }

    fn can_apply(&self) -> bool {
        self.plan.problem.is_none()
            && self
                .plan
                .changes
                .iter()
                .any(|c| c.skip == Skip::None && !self.excluded.contains(&c.id))
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if !self.can_apply() {
            return;
        }
        let options = self.options(cx);
        let Some((id, entity)) = active_session(self.shell, cx) else {
            return;
        };
        if Some(id) != self.document {
            return;
        }
        let outcome = entity.update(cx, |s, cx| {
            s.update_session(cx, |session| {
                let run = interpolate::selected_run(session, None);
                match interpolate::plan(&run.lines, &options) {
                    Err(problem) => Err(Some(problem)),
                    Ok(plan) => interpolate::apply_plan(session, &run, &plan).map_err(|_| None),
                }
            })
        });
        match outcome {
            Ok(()) => kit::finish(DIALOG_ID, self.shell, true, cx),
            Err(Some(problem)) => self.failure = Some(problem_text(problem, cx)),
            Err(None) => self.failure = Some(tr(cx, "interpolate-nothing-would-change-with-these")),
        }
        cx.notify();
    }

    fn toggle(&mut self, id: String, on: bool, cx: &mut Context<Self>) {
        self.excluded.retain(|e| *e != id);
        if !on {
            self.excluded.push(id);
        }
        self.replan(cx);
    }

    fn value_label(value: String, colour: Option<Hsla>, muted: bool, cx: &App) -> AnyElement {
        let p = Palette::of(cx);
        mirrored_row(cx)
            .items_center()
            .gap(px(4.0))
            .min_w_0()
            .when_some(colour, |d, c| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(12.0))
                        .bg(c)
                        .border_1()
                        .border_color(p.line),
                )
            })
            .child(
                div()
                    .font_family(UiFont::mono_family(cx))
                    .text_color(if muted { p.muted } else { p.text })
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(value),
            )
            .into_any_element()
    }

    fn tags_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = Palette::of(cx);
        let tag_labels: Vec<String> = self
            .plan
            .changes
            .iter()
            .map(|c| {
                let tag = format!("\\{}", c.name);
                if c.before.is_empty() {
                    tag
                } else {
                    tr_args(
                        cx,
                        "interpolate-before",
                        &[
                            ("arg1", FluentValue::from(tag)),
                            ("arg2", FluentValue::from(c.before.clone())),
                        ],
                    )
                }
            })
            .collect();
        let tag_col = tag_labels
            .iter()
            .map(|t| t.chars().count() as f32 * MONO_CHAR_PX)
            .fold(28.0_f32, f32::max)
            .ceil();
        let head = |text: SharedString| {
            div()
                .text_color(p.muted)
                .type_role(TypeRole::SMALL_STRONG, cx)
                .child(text)
        };
        let header = mirrored_row(cx)
            .gap(px(12.0))
            .child(div().w(px(18.0)).flex_none())
            .child(head(tr(cx, "interpolate-tag")).w(px(tag_col)).flex_none())
            .child(head(tr(cx, "interpolate-first-line")).flex_1())
            .child(head(tr(cx, "interpolate-last-line")).flex_1());
        let rows: Vec<AnyElement> = self
            .plan
            .changes
            .iter()
            .zip(tag_labels)
            .enumerate()
            .map(|(i, (c, tag_label))| {
                let skip = skip_text(c.skip, cx);
                let colour = tag_spec(&c.name).is_some_and(|s| s.kind == Kind::Colour);
                let from = value_of(&c.from, &c.name);
                let to = value_of(&c.to, &c.name);
                let enabled = skip.is_none();
                let checked = enabled && !self.excluded.contains(&c.id);
                let id = c.id.clone();
                let toggle = div().w(px(18.0)).flex_none().child(checkbox(
                    ("interpolateTag", i),
                    None,
                    checked,
                    enabled,
                    cx.listener(move |this, on: &bool, _, cx| this.toggle(id.clone(), *on, cx)),
                ));
                let tag = div()
                    .w(px(tag_col))
                    .flex_none()
                    .font_family(UiFont::mono_family(cx))
                    .text_color(if enabled { p.text } else { p.muted })
                    .child(tag_label);
                let row = mirrored_row(cx)
                    .items_start()
                    .gap(px(12.0))
                    .child(toggle)
                    .child(tag);
                match skip {
                    Some(skip) => {
                        let none = tr(cx, "interpolate-none").to_string();
                        let pair = tr_args(
                            cx,
                            "interpolate-text",
                            &[
                                (
                                    "arg1",
                                    FluentValue::from(if from.is_empty() {
                                        none.clone()
                                    } else {
                                        from
                                    }),
                                ),
                                (
                                    "arg2",
                                    FluentValue::from(if to.is_empty() { none } else { to }),
                                ),
                            ],
                        );
                        row.child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(Self::value_label(pair, None, true, cx))
                                .child(
                                    div()
                                        .text_color(p.muted)
                                        .type_role(TypeRole::SMALL, cx)
                                        .child(skip),
                                ),
                        )
                    }
                    None => row
                        .child(div().flex_1().min_w_0().child(Self::value_label(
                            from.clone(),
                            colour.then(|| swatch(&from)).flatten(),
                            false,
                            cx,
                        )))
                        .child(div().flex_1().min_w_0().child(Self::value_label(
                            to.clone(),
                            colour.then(|| swatch(&to)).flatten(),
                            false,
                            cx,
                        ))),
                }
                .into_any_element()
            })
            .collect();
        div()
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(header)
            .children(rows)
            .into_any_element()
    }
}

impl Focusable for InterpolateLinesWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for InterpolateLinesWindow {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "interpolate-interpolate-across-lines")
    }

    fn natural_width(&self) -> f32 {
        608.0
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.apply(cx);
    }
}

impl DialogContent for InterpolateLinesWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "interpolateLinesApply",
                tr(cx, "interpolate-apply"),
                true,
                self.can_apply(),
                cx.listener(|this, _, _, cx| this.apply(cx)),
            )
            .into_any_element(),
            button(
                "interpolateLinesCancel",
                tr(cx, "interpolate-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for InterpolateLinesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let range = (self.plan.count > 0).then(|| {
            div().text_color(p.muted).child(tr_args(
                cx,
                "interpolate-line-s-from-line-to",
                &[
                    ("count", FluentValue::from(self.plan.count)),
                    ("arg1", FluentValue::from(self.plan.first_row)),
                    ("arg2", FluentValue::from(self.plan.last_row)),
                ],
            ))
        });
        let (notice_text, error) = match (&self.failure, &self.plan.problem) {
            (Some(f), _) => (Some(f.clone()), true),
            (None, Some(problem)) => (Some(problem.clone()), true),
            (None, None) if self.plan.start_block_only => (
                Some(tr(cx, "interpolate-the-first-and-last-lines-1b1aa7e3")),
                false,
            ),
            _ => (None, false),
        };
        let accel_row = mirrored_row(cx)
            .items_center()
            .gap(px(10.0))
            .child(label(tr(cx, "interpolate-acceleration")))
            .child(
                div()
                    .id("interpolateLinesAccel")
                    .hk_tooltip(tr(cx, "interpolate-1-is-even-above-1"))
                    .child(text_field(
                        tr(cx, "interpolate-acceleration"),
                        &self.accel,
                        Some(80.0),
                        false,
                        true,
                        cx,
                    )),
            );
        let shortest = checkbox(
            "interpolateLinesShortest",
            Some(tr(cx, "interpolate-rotate-the-shortest-way")),
            self.shortest,
            true,
            cx.listener(|this, on: &bool, _, cx| {
                this.shortest = *on;
                this.replan(cx);
            }),
        );
        let cascade = checkbox(
            "interpolateLinesCascade",
            Some(tr(cx, "interpolate-cascade-transforms")),
            self.cascade,
            true,
            cx.listener(|this, on: &bool, _, cx| {
                this.cascade = *on;
                this.replan(cx);
            }),
        )
        .tooltip(tr_args(
            cx,
            "interpolate-each-line-s-tags-run",
            &[("arg1", FluentValue::from("\\t"))],
        ));
        let results = (!self.plan.results.is_empty()).then(|| {
            let rows = self
                .plan
                .results
                .iter()
                .enumerate()
                .map(|(i, (row, text))| {
                    div()
                        .id(("interpolateResult", i))
                        .flex()
                        .flex_row_for(program_direction(cx))
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(32.0))
                                .flex_none()
                                .text_align_for(program_direction(cx).flipped())
                                .text_color(p.muted)
                                .child(row.to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(UiFont::mono_family(cx))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_align_by(text)
                                .child(text.clone()),
                        )
                });
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .type_role(TypeRole::SMALL_STRONG, cx)
                        .child(tr(cx, "interpolate-result")),
                )
                .child(
                    list_frame(cx)
                        .h(px(120.0))
                        .relative()
                        .child(
                            div()
                                .id("interpolateLinesResults")
                                .size_full()
                                .track_scroll(&self.results_scroll)
                                .overflow_y_scroll()
                                .children(rows),
                        )
                        .child(list_bar(
                            "interpolateLinesResultsBar",
                            &self.results_scroll,
                            cx,
                        )),
                )
        });
        let column = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .children(range)
            .when_some(notice_text, |d, text| {
                d.child(notice(text, error, window, cx))
            })
            .when(!self.plan.changes.is_empty(), |d| {
                d.child(self.tags_table(cx))
            })
            .child(accel_row)
            .child(shortest)
            .child(cascade)
            .children(results);
        div()
            .track_focus(&self.focus)
            .w(px(self.body_width()))
            .flex()
            .flex_col()
            .child(body_column(cx).child(column))
    }
}
