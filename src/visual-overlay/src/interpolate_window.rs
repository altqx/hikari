use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable, Font, FontWeight,
    IntoElement, Pixels, Render, Rgba, ScrollHandle, SharedString, Subscription, TextRun, Window,
    div, font, prelude::*, px, rgb,
};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{CheckBox, FieldInput, ScrollBar, with_tooltip};
use hikari_shell::{
    CommandAvailability, CommandRegistry, DialogContent, DialogWindowSpec, I18nHandle,
    LocaleDirectionExt as _, Modality, PreviewSource, WorkspaceHandle, hide_from_video,
    open_dialog_window, show_on_video,
};
use hikari_subtitle::LineId;
use hikari_theme::{TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::interpolate::{
    self, Options, Plan, Problem, Run, Skip, apply_plan, selected_run,
};
use hikari_tools::tag_lerp::{Kind, tag_spec};
use serde_json::json;

use crate::dialog_kit::{DialogHandle, TextBoxes, check_box, flipping, push_button};
use crate::grid_lines::ShownLines;
use crate::host::{commit_typed_text, editable_session_entity, line_texts};
use crate::typeset_commands::has_editing_target;
use crate::views::translate;
use crate::widgets::{Palette, column, icon, row};
use crate::window_tools::{ToolDialog, dialog_opened, open_dialog, set_view_in, shell_of, view_in};

const COMMAND: &str = "GLOBAL_INTERPOLATE_LINES";

fn format(cx: &App, id: &str, count: Option<i64>, args: &[(&'static str, String)]) -> String {
    let mut fa = FluentArgs::new();
    if let Some(n) = count {
        fa.set("count", n);
    }
    for (k, v) in args {
        fa.set(*k, v.clone());
    }
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &fa))
        .unwrap_or_else(|| id.to_owned())
}

const BODY_WIDTH: f32 = 560.0;
const NOTICE_ICON: f32 = 14.0;
const NOTICE_GAP: f32 = 6.0;
const TAG_CHECK: f32 = 32.0;

fn widest(labels: &[SharedString], font: Font, size: Pixels, window: &Window) -> Pixels {
    let width = |label: &SharedString| {
        let run = TextRun {
            len: label.len(),
            font: font.clone(),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(label.clone(), size, &[run], None);
        line.width.ceil()
    };
    labels.iter().map(width).fold(px(0.0), Pixels::max)
}

fn problem_text(problem: Problem, cx: &App) -> SharedString {
    match problem {
        Problem::TooFewLines => translate(cx, "interpolate-select-at-least-three-lines"),
        Problem::NothingChanges => translate(cx, "interpolate-the-first-and-last-lines-edee4f77"),
    }
}

fn skip_text(skip: Skip, cx: &App) -> Option<SharedString> {
    Some(match skip {
        Skip::None => return None,
        Skip::DifferentShapes => translate(cx, "interpolate-the-clips-have-different-shapes"),
        Skip::RectAndDrawing => translate(cx, "interpolate-one-clip-is-a-rectangle"),
        Skip::OneSidedClip => translate(cx, "interpolate-only-one-of-the-two"),
        Skip::DifferentTransforms => {
            translate(cx, "interpolate-the-transforms-have-different-shapes")
        }
    })
}

fn value_of(tag: &str, name: &str) -> String {
    tag.get(1 + name.len()..).unwrap_or_default().to_owned()
}

fn swatch(value: &str) -> Option<Rgba> {
    let hex: String = value
        .chars()
        .filter(|c| !matches!(c, '&' | 'H' | 'h'))
        .collect();
    let bgr = u32::from_str_radix(&hex, 16).ok()?;
    Some(rgb(((bgr & 0xFF) << 16)
        | (bgr & 0xFF00)
        | ((bgr >> 16) & 0xFF)))
}

fn accel_of(text: &str) -> f64 {
    match text.trim().parse::<f64>() {
        Ok(v) if v != 0.0 && !v.is_nan() => v.clamp(0.01, 10.0),
        _ => 1.0,
    }
}

/// qt-final's `DoubleValidator { bottom: 0.01; top: 10 }`.
fn accel_input(text: &str) -> FieldInput {
    let whole = text.split('.').next().unwrap_or_default();
    let written = text.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !written || text.matches('.').count() > 1 || whole.len() > 2 {
        return FieldInput::Invalid;
    }
    match text.parse::<f64>() {
        Ok(value) if (0.01..=10.0).contains(&value) => FieldInput::Acceptable,
        _ => FieldInput::Intermediate,
    }
}

fn shown_run(shell: WindowId, cx: &App) -> Option<Run> {
    let entity = editable_session_entity(shell, cx)?;
    let filter = ShownLines::now(shell, cx);
    let shown = |id| filter.contains(id);
    Some(selected_run(entity.read(cx).session(), Some(&shown)))
}

fn active_document(shell: WindowId, cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_in(shell))
}

fn selected_count(cx: &App) -> usize {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_session(cx))
        .map_or(0, |s| s.selection().selected.len())
}

struct ChangeRow {
    id: String,
    tag: String,
    before: String,
    from: String,
    to: String,
    from_colour: Option<Rgba>,
    to_colour: Option<Rgba>,
    skip: Option<SharedString>,
}

#[derive(Default)]
struct PlanView {
    count: usize,
    first_row: usize,
    last_row: usize,
    problem: Option<SharedString>,
    changes: Vec<ChangeRow>,
    results: Vec<(usize, String)>,
    start_block_only: bool,
}

pub struct InterpolateLinesWindow {
    shell: WindowId,
    focus: FocusHandle,
    apply_focus: FocusHandle,
    handle: DialogHandle,
    document: Option<DocumentId>,
    plan: PlanView,
    excluded: Vec<String>,
    failure: String,
    results_scroll: ScrollHandle,
    accel: String,
    accel_box: TextBoxes<(), Self>,
    shortest: bool,
    cascade: bool,
    preview_shown: bool,
    closing: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for InterpolateLinesWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl InterpolateLinesWindow {
    fn new(shell: WindowId, handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&workspace, move |this, _, cx| {
                if this.document != active_document(shell, cx) {
                    this.reject(cx);
                    return;
                }
                this.replan(cx);
            }));
        }
        if let Some(session) = editable_session_entity(shell, cx) {
            subscriptions.push(cx.observe(&session, |this, _, cx| this.replan(cx)));
        }
        subscriptions.push(cx.on_release(|this, cx| {
            if this.preview_shown {
                set_preview(this.shell, None, cx);
            }
        }));
        let mut this = Self {
            shell,
            focus: cx.focus_handle(),
            apply_focus: cx.focus_handle().tab_stop(true),
            handle,
            document: None,
            plan: PlanView::default(),
            excluded: Vec::new(),
            failure: String::new(),
            results_scroll: ScrollHandle::new(),
            accel: String::new(),
            accel_box: TextBoxes::new(|this, (), text, cx| {
                this.accel = text;
                this.replan(cx);
            }),
            shortest: false,
            cascade: false,
            preview_shown: false,
            closing: false,
            _subscriptions: subscriptions,
        };
        this.open_dialog(cx);
        this
    }

    fn open_dialog(&mut self, cx: &mut Context<Self>) {
        self.excluded.clear();
        self.failure.clear();
        self.accel = "1".to_owned();
        self.shortest = false;
        self.cascade = false;
        self.document = active_document(self.shell, cx);
        self.replan(cx);
    }

    fn options(&self) -> Options {
        Options {
            accel: accel_of(&self.accel),
            shortest_rotation: self.shortest,
            cascade: self.cascade,
            excluded: self.excluded.clone(),
        }
    }

    fn can_apply(&self) -> bool {
        self.plan.problem.is_none()
            && self
                .plan
                .changes
                .iter()
                .any(|c| c.skip.is_none() && !self.excluded.contains(&c.id))
    }

    fn replan(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let (view, preview) = self.plan_now(cx);
        self.plan = view;
        if preview.is_some() || self.preview_shown {
            self.preview_shown = preview.is_some();
            set_preview(self.shell, preview, cx);
        }
        cx.notify();
    }

    fn plan_now(&self, cx: &App) -> (PlanView, Option<Vec<(LineId, String)>>) {
        let Some(entity) = editable_session_entity(self.shell, cx) else {
            return (PlanView::default(), None);
        };
        let Some(run) = shown_run(self.shell, cx) else {
            return (PlanView::default(), None);
        };
        let rows: std::collections::HashMap<LineId, usize> = entity
            .read(cx)
            .document()
            .lines()
            .enumerate()
            .map(|(i, l)| (l.id, i + 1))
            .collect();
        let row = |id: &LineId| rows.get(id).copied().unwrap_or(0);
        let mut view = PlanView {
            count: run.ids.len(),
            first_row: run.ids.first().map_or(0, row),
            last_row: run.ids.last().map_or(0, row),
            ..PlanView::default()
        };
        let plan: Plan = match interpolate::plan(&run.lines, &self.options()) {
            Ok(plan) => plan,
            Err(problem) => {
                view.problem = Some(problem_text(problem, cx));
                return (view, None);
            }
        };
        view.changes = plan
            .changes
            .iter()
            .map(|c| {
                let colour = tag_spec(&c.key).is_some_and(|s| s.kind == Kind::Colour);
                let from = value_of(&c.from, &c.name);
                let to = value_of(&c.to, &c.name);
                ChangeRow {
                    id: c.id.clone(),
                    tag: format!("\\{}", c.name),
                    before: c.before.clone(),
                    from_colour: colour.then(|| swatch(&from)).flatten(),
                    to_colour: colour.then(|| swatch(&to)).flatten(),
                    from,
                    to,
                    skip: skip_text(c.skip, cx),
                }
            })
            .collect();
        let mut preview = Vec::new();
        for ((id, line), text) in run.ids.iter().zip(&run.lines).zip(&plan.texts) {
            if *text == line.text {
                continue;
            }
            preview.push((*id, text.clone()));
            view.results.push((row(id), text.clone()));
        }
        view.start_block_only = plan.start_block_only;
        (view, (!preview.is_empty()).then_some(preview))
    }

    fn accept(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        if let Some(handle) = self.handle.borrow().clone() {
            handle.accept(cx);
        }
    }

    fn reject(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        if self.preview_shown {
            self.preview_shown = false;
            set_preview(self.shell, None, cx);
        }
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if !self.can_apply() || active_document(self.shell, cx) != self.document {
            return;
        }
        if self.preview_shown {
            self.preview_shown = false;
            set_preview(self.shell, None, cx);
        }
        self.failure = self.apply_now(cx);
        if self.failure.is_empty() {
            self.accept(cx);
        } else {
            cx.notify();
        }
    }

    fn apply_now(&self, cx: &mut App) -> String {
        let (Some(entity), Some(run)) = (
            editable_session_entity(self.shell, cx),
            shown_run(self.shell, cx),
        ) else {
            return problem_text(Problem::TooFewLines, cx).to_string();
        };
        let plan = match interpolate::plan(&run.lines, &self.options()) {
            Ok(plan) => plan,
            Err(problem) => return problem_text(problem, cx).to_string(),
        };
        let done = entity
            .update(cx, |doc, dcx| {
                doc.update_session(dcx, |session| apply_plan(session, &run, &plan))
            })
            .is_ok();
        if done {
            String::new()
        } else {
            translate(cx, "interpolate-nothing-would-change-with-these").to_string()
        }
    }

    fn toggle(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(at) = self.excluded.iter().position(|e| *e == id) {
            self.excluded.remove(at);
        } else {
            self.excluded.push(id);
        }
        self.replan(cx);
    }

    fn value_label(
        text: String,
        colour: Option<Rgba>,
        muted: bool,
        p: &Palette,
        cx: &App,
    ) -> AnyElement {
        row(4.0, p.dir)
            .min_w_0()
            .when_some(colour, |d, c| {
                d.child(
                    div()
                        .w(px(12.0))
                        .h(px(12.0))
                        .bg(c)
                        .border_1()
                        .border_color(p.line),
                )
            })
            .child(
                div()
                    .font_family(UiFont::mono_family(cx))
                    .text_color(if muted { p.muted } else { p.text })
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(SharedString::from(text)),
            )
            .into_any_element()
    }

    fn change_rows(&self, p: &Palette, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = |id: &'static str| translate(cx, id);
        let heading = |text: SharedString| {
            div()
                .type_role(TypeRole::SMALL_STRONG, cx)
                .text_color(p.muted)
                .child(text)
        };
        let labels: Vec<SharedString> = self
            .plan
            .changes
            .iter()
            .map(|c| {
                if c.before.is_empty() {
                    return c.tag.clone().into();
                }
                let args = [("arg1", c.tag.clone()), ("arg2", c.before.clone())];
                format(cx, "interpolate-before", None, &args).into()
            })
            .collect();
        let small = UiFont::current(cx).role_size(TypeRole::SMALL_STRONG);
        let heading_font = Font {
            weight: FontWeight::SEMIBOLD,
            ..font(UiFont::current(cx).family)
        };
        let mono = font(UiFont::mono_family(cx));
        let tag_column = widest(&labels, mono, UiFont::current(cx).size, window).max(widest(
            &[t("interpolate-tag")],
            heading_font,
            small,
            window,
        ));
        let mut grid = div().flex().flex_col().gap(px(4.0)).child(
            row(12.0, p.dir)
                .child(div().w(px(TAG_CHECK)).flex_none())
                .child(
                    div()
                        .w(tag_column)
                        .flex_none()
                        .child(heading(t("interpolate-tag"))),
                )
                .child(div().flex_1().child(heading(t("interpolate-first-line"))))
                .child(div().flex_1().child(heading(t("interpolate-last-line")))),
        );
        for (ix, (c, label)) in self.plan.changes.iter().zip(labels).enumerate() {
            let enabled = c.skip.is_none();
            let checked = enabled && !self.excluded.contains(&c.id);
            let id = c.id.clone();
            let check = CheckBox::new(("interpolate-tag", ix), "")
                .aria_label(c.tag.clone())
                .checked(checked)
                .disabled(!enabled)
                .on_toggle(flipping(cx, move |this: &mut Self, cx| {
                    this.toggle(id.clone(), cx);
                }));
            let tag = div()
                .w(tag_column)
                .flex_none()
                .whitespace_nowrap()
                .font_family(UiFont::mono_family(cx))
                .text_color(if enabled { p.text } else { p.muted })
                .child(label);
            let row = row(12.0, p.dir)
                .child(div().w(px(TAG_CHECK)).flex_none().child(check))
                .child(tag);
            let row = match &c.skip {
                Some(skip) => {
                    let none = t("interpolate-none").to_string();
                    let or_none = |v: &str| {
                        if v.is_empty() {
                            none.clone()
                        } else {
                            v.to_owned()
                        }
                    };
                    let span = format(
                        cx,
                        "interpolate-text",
                        None,
                        &[("arg1", or_none(&c.from)), ("arg2", or_none(&c.to))],
                    );
                    row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(Self::value_label(span, None, true, p, cx))
                            .child(
                                div()
                                    .type_role(TypeRole::SMALL, cx)
                                    .text_color(p.muted)
                                    .child(skip.clone()),
                            ),
                    )
                }
                None => row
                    .child(div().flex_1().min_w_0().child(Self::value_label(
                        c.from.clone(),
                        c.from_colour,
                        false,
                        p,
                        cx,
                    )))
                    .child(div().flex_1().min_w_0().child(Self::value_label(
                        c.to.clone(),
                        c.to_colour,
                        false,
                        p,
                        cx,
                    ))),
            };
            grid = grid.child(row);
        }
        div()
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .child(grid)
            .into_any_element()
    }
}

impl Render for InterpolateLinesWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let t = |id: &'static str, cx: &App| translate(cx, id);
        let dir = p.dir;
        let mut body = column(10.0, dir).w(px(BODY_WIDTH));

        if self.plan.count > 0 {
            body = body.child(div().w_full().text_color(p.muted).child(SharedString::from(
                format(
                    cx,
                    "interpolate-line-s-from-line-to",
                    Some(self.plan.count as i64),
                    &[
                        ("arg1", self.plan.first_row.to_string()),
                        ("arg2", self.plan.last_row.to_string()),
                    ],
                ),
            )));
        }

        let (notice, error) = if !self.failure.is_empty() {
            (Some(SharedString::from(self.failure.clone())), true)
        } else if let Some(problem) = &self.plan.problem {
            (Some(problem.clone()), true)
        } else if self.plan.start_block_only {
            (
                Some(t("interpolate-the-first-and-last-lines-1b1aa7e3", cx)),
                false,
            )
        } else {
            (None, false)
        };
        if let Some(notice) = notice {
            let tint = if error {
                p.roles.danger()
            } else {
                p.roles.warning()
            };
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(NOTICE_GAP))
                    .children(
                        icon(
                            if error {
                                "notice-error"
                            } else {
                                "notice-warning"
                            },
                            NOTICE_ICON,
                            tint,
                            window,
                            cx,
                        )
                        .map(|icon| div().mt(px(2.0)).child(icon)),
                    )
                    .child(
                        div()
                            .w(px(BODY_WIDTH - NOTICE_ICON - NOTICE_GAP))
                            .flex_none()
                            .child(notice),
                    ),
            );
        }

        if !self.plan.changes.is_empty() {
            body = body.child(self.change_rows(&p, window, cx));
        }

        let accel = self.accel.clone();
        let accel = self
            .accel_box
            .show(
                (),
                "interpolate-lines-accel",
                &accel,
                SharedString::default(),
                window,
                cx,
            )
            .aria_label(t("interpolate-acceleration", cx))
            .filter(accel_input);
        let accel = with_tooltip(
            div()
                .id("interpolate-lines-accel-tip")
                .w(px(80.0))
                .flex_none()
                .child(accel),
            Some(t("interpolate-1-is-even-above-1", cx)),
        );
        body = body.child(
            row(10.0, dir)
                .child(t("interpolate-acceleration", cx))
                .child(accel),
        );
        body = body.child(check_box(
            "interpolate-lines-shortest",
            t("interpolate-rotate-the-shortest-way", cx),
            self.shortest,
            cx,
            |this: &mut Self, cx| {
                this.shortest = !this.shortest;
                this.replan(cx);
            },
        ));
        let cascade_tip = format(
            cx,
            "interpolate-each-line-s-tags-run",
            None,
            &[("arg1", "\\t".to_owned())],
        );
        body = body.child(
            check_box(
                "interpolate-lines-cascade",
                t("interpolate-cascade-transforms", cx),
                self.cascade,
                cx,
                |this: &mut Self, cx| {
                    this.cascade = !this.cascade;
                    this.replan(cx);
                },
            )
            .tooltip(cascade_tip),
        );

        if !self.plan.results.is_empty() {
            let rows = self.plan.results.iter().map(|(number, text)| {
                row(10.0, dir)
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_none()
                            .text_align_for(dir.flipped())
                            .text_color(p.muted)
                            .child(SharedString::from(number.to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(UiFont::mono_family(cx))
                            .text_align_by(text)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(SharedString::from(text.clone())),
                    )
            });
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .type_role(TypeRole::SMALL_STRONG, cx)
                            .child(t("interpolate-result", cx)),
                    )
                    .child(
                        div()
                            .relative()
                            .h(px(120.0))
                            .bg(p.field)
                            .border_1()
                            .border_color(p.line)
                            .child(
                                div()
                                    .id("interpolate-lines-results")
                                    .size_full()
                                    .track_scroll(&self.results_scroll)
                                    .overflow_y_scroll()
                                    .children(rows),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .end_for(dir, px(0.0))
                                    .child(ScrollBar::vertical(
                                        "interpolate-lines-results-bar",
                                        &self.results_scroll,
                                    )),
                            ),
                    ),
            );
        }

        div()
            .id("interpolate-lines")
            .track_focus(&self.focus)
            .child(body)
    }
}

impl DialogContent for InterpolateLinesWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_apply = self.can_apply();
        let apply = push_button(
            "interpolate-lines-apply",
            translate(cx, "interpolate-apply"),
            true,
            can_apply,
        )
        .track_focus(&self.apply_focus);
        let apply = if can_apply {
            apply.on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
        } else {
            apply
        };
        let cancel = push_button(
            "interpolate-lines-cancel",
            translate(cx, "interpolate-cancel"),
            false,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![apply.into_any_element(), cancel.into_any_element()]
    }
}

fn set_preview(shell: WindowId, texts: Option<Vec<(LineId, String)>>, cx: &mut App) {
    match (texts, editable_session_entity(shell, cx)) {
        (Some(texts), Some(session)) => {
            let texts = texts.into_iter().map(|(id, text)| (id, text.into_bytes()));
            let change = line_texts(texts.collect());
            show_on_video(PreviewSource::Interpolate(shell), &session, change, cx);
        }
        _ => hide_from_video(PreviewSource::Interpolate(shell), cx),
    }
}

fn open_interpolate_lines(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    commit_typed_text(shell, cx);
    if let Some(open) = open_dialog(shell, ToolDialog::Interpolate, cx) {
        open.raise(cx);
        if let Some(view) = view_in::<InterpolateLinesWindow>(shell, cx) {
            view.update(cx, |w, cx| w.open_dialog(cx));
        }
        return true;
    }
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| InterpolateLinesWindow::new(shell, handle.clone(), cx));
    let enter = view.downgrade();
    let weak = view.downgrade();
    let mut spec =
        DialogWindowSpec::titled("interpolateLines", "interpolate-interpolate-across-lines");
    spec.modality = Modality::None;
    spec.resizable = false;
    spec.default_button = Some(view.read(cx).apply_focus.clone());
    if !view.read(cx).can_apply() {
        spec.initial_focus = Some(view.read(cx).focus.clone());
    }
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.apply(cx));
        }
    }));
    spec.on_reject = Some(Rc::new(move |_, cx| {
        set_preview(shell, None, cx);
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::Interpolate, opened, cx);
    set_view_in(shell, weak, cx);
    true
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    reg.register_handler(COMMAND, |_args, window, cx| {
        let opened = window.is_some_and(|w| open_interpolate_lines(w, cx));
        Ok(json!({ "opened": opened }))
    });
    reg.set_availability(COMMAND, |cx| {
        if selected_count(cx) < 3 {
            CommandAvailability::Disabled(Some("grid-select-at-least-three-lines"))
        } else if has_editing_target(cx) {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    });
}
