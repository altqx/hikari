use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable, Global, IntoElement,
    KeyDownEvent, Render, Rgba, SharedString, Subscription, WeakEntity, Window, div, prelude::*,
    px, rgb,
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_seams::VideoPreviewOverride;
use hikari_shell::{
    CommandAvailability, CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec,
    I18nHandle, MediaSessionHandle, Modality, WorkspaceHandle, open_dialog_window,
};
use hikari_subtitle::{Line, LineId};
use hikari_theme::ThemeMetrics;
use hikari_tools::interpolate::{
    self, Options, Plan, Problem, Run, Skip, apply_plan, selected_run,
};
use hikari_tools::tag_lerp::{Kind, tag_spec};
use serde_json::json;

use crate::dialog_kit::{DialogHandle, check_box, push_button};
use crate::grid_lines::ShownLines;
use crate::host::{commit_typed_text, editable_session_entity};
use crate::typeset_commands::has_editing_target;
use crate::views::translate;
use crate::widgets::{Palette, icon, tip_builder};

const COMMAND: &str = "GLOBAL_INTERPOLATE_LINES";

static PREVIEW_REVISION: AtomicU64 = AtomicU64::new(1 << 48);

struct OpenInterpolate {
    handle: DialogWindowHandle,
    view: WeakEntity<InterpolateLinesWindow>,
}

impl Global for OpenInterpolate {}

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

fn shown_run(cx: &App) -> Option<Run> {
    let entity = editable_session_entity(cx)?;
    let filter = ShownLines::now(cx);
    let shown = |id| filter.contains(id);
    Some(selected_run(entity.read(cx).session(), Some(&shown)))
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_document())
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
    focus: FocusHandle,
    apply_focus: FocusHandle,
    handle: DialogHandle,
    document: Option<DocumentId>,
    plan: PlanView,
    excluded: Vec<String>,
    failure: String,
    accel: String,
    editing_accel: bool,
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
    fn new(handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.observe(&workspace, |this, _, cx| {
                if this.document != active_document(cx) {
                    this.reject(cx);
                    return;
                }
                this.replan(cx);
            }));
        }
        if let Some(session) = editable_session_entity(cx) {
            subscriptions.push(cx.observe(&session, |this, _, cx| this.replan(cx)));
        }
        subscriptions.push(cx.on_release(|this, cx| {
            if this.preview_shown {
                set_preview(None, cx);
            }
        }));
        let mut this = Self {
            focus: cx.focus_handle(),
            apply_focus: cx.focus_handle().tab_stop(true),
            handle,
            document: None,
            plan: PlanView::default(),
            excluded: Vec::new(),
            failure: String::new(),
            accel: String::new(),
            editing_accel: false,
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
        self.editing_accel = false;
        self.shortest = false;
        self.cascade = false;
        self.document = active_document(cx);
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
            set_preview(preview, cx);
        }
        cx.notify();
    }

    fn plan_now(&self, cx: &App) -> (PlanView, Option<Vec<(LineId, String)>>) {
        let Some(entity) = editable_session_entity(cx) else {
            return (PlanView::default(), None);
        };
        let Some(run) = shown_run(cx) else {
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
            set_preview(None, cx);
        }
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if !self.can_apply() || active_document(cx) != self.document {
            return;
        }
        if self.preview_shown {
            self.preview_shown = false;
            set_preview(None, cx);
        }
        self.failure = self.apply_now(cx);
        if self.failure.is_empty() {
            self.accept(cx);
        } else {
            cx.notify();
        }
    }

    fn apply_now(&self, cx: &mut App) -> String {
        let (Some(entity), Some(run)) = (editable_session_entity(cx), shown_run(cx)) else {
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

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" | "enter" => return,
            "backspace" if self.editing_accel => {
                self.accel.pop();
                self.replan(cx);
            }
            _ if self.editing_accel => {
                let ctrl = ks.modifiers.control || ks.modifiers.platform;
                let Some(typed) = ks.key_char.as_deref().filter(|_| !ctrl) else {
                    return;
                };
                let mut next = self.accel.clone();
                for ch in typed.chars() {
                    if ch.is_ascii_digit() || (ch == '.' && !next.contains('.')) {
                        next.push(ch);
                    }
                }
                if next == self.accel || next.len() > 8 {
                    return;
                }
                self.accel = next;
                self.replan(cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn value_label(text: String, colour: Option<Rgba>, muted: bool, p: &Palette) -> AnyElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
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
                    .font_family("monospace")
                    .text_color(if muted { p.muted } else { p.text })
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(SharedString::from(text)),
            )
            .into_any_element()
    }

    fn change_rows(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let t = |id: &'static str| translate(cx, id);
        let heading = |text: SharedString| {
            div()
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .child(text)
        };
        let mut grid = div().flex().flex_col().gap(px(4.0)).child(
            div()
                .flex()
                .flex_row()
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(150.0))
                        .pl(px(24.0))
                        .child(heading(t("interpolate-tag"))),
                )
                .child(div().flex_1().child(heading(t("interpolate-first-line"))))
                .child(div().flex_1().child(heading(t("interpolate-last-line")))),
        );
        for (ix, c) in self.plan.changes.iter().enumerate() {
            let enabled = c.skip.is_none();
            let checked = enabled && !self.excluded.contains(&c.id);
            let label = if c.before.is_empty() {
                c.tag.clone()
            } else {
                format(
                    cx,
                    "interpolate-before",
                    None,
                    &[("arg1", c.tag.clone()), ("arg2", c.before.clone())],
                )
            };
            let mut tag = check_box(
                ("interpolate-tag", ix),
                SharedString::from(label),
                checked,
                p,
            )
            .w(px(150.0))
            .font_family("monospace")
            .when(!enabled, |d| d.text_color(p.muted).opacity(0.6));
            if enabled {
                let id = c.id.clone();
                tag = tag.on_click(cx.listener(move |this, _, _, cx| this.toggle(id.clone(), cx)));
            }
            let row = div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(12.0))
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
                            .flex()
                            .flex_col()
                            .child(Self::value_label(span, None, true, p))
                            .child(
                                div()
                                    .text_size(px(12.0))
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
                    )))
                    .child(div().flex_1().min_w_0().child(Self::value_label(
                        c.to.clone(),
                        c.to_colour,
                        false,
                        p,
                    ))),
            };
            grid = grid.child(row);
        }
        div()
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
        let mut body = div().flex().flex_col().gap(px(10.0)).w(px(560.0));

        if self.plan.count > 0 {
            body = body.child(div().text_color(p.muted).child(SharedString::from(format(
                cx,
                "interpolate-line-s-from-line-to",
                Some(self.plan.count as i64),
                &[
                    ("arg1", self.plan.first_row.to_string()),
                    ("arg2", self.plan.last_row.to_string()),
                ],
            ))));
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
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .children(icon(
                        if error {
                            "notice-error"
                        } else {
                            "notice-warning"
                        },
                        14.0,
                        tint,
                        window,
                        cx,
                    ))
                    .child(div().flex_1().child(notice)),
            );
        }

        if !self.plan.changes.is_empty() {
            body = body.child(self.change_rows(&p, cx));
        }

        let accel_field = div()
            .id("interpolate-lines-accel")
            .h(px(24.0))
            .w(px(80.0))
            .px(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if self.editing_accel {
                p.accent
            } else {
                p.control
            })
            .bg(p.field)
            .cursor_text()
            .tooltip(tip_builder(t("interpolate-1-is-even-above-1", cx)))
            .child(SharedString::from(self.accel.clone()))
            .when(self.editing_accel, |d| {
                d.child(div().w(px(1.0)).h(px(14.0)).bg(p.text))
            })
            .on_click(cx.listener(|this, _, window, cx| {
                this.editing_accel = true;
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(t("interpolate-acceleration", cx))
                .child(accel_field),
        );
        body = body.child(
            check_box(
                "interpolate-lines-shortest",
                t("interpolate-rotate-the-shortest-way", cx),
                self.shortest,
                &p,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.shortest = !this.shortest;
                this.replan(cx);
            })),
        );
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
                &p,
            )
            .tooltip(tip_builder(cascade_tip))
            .on_click(cx.listener(|this, _, _, cx| {
                this.cascade = !this.cascade;
                this.replan(cx);
            })),
        );

        if !self.plan.results.is_empty() {
            let rows = self.plan.results.iter().map(|(row, text)| {
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(32.0))
                            .flex()
                            .justify_end()
                            .text_color(p.muted)
                            .child(SharedString::from(row.to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family("monospace")
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(SharedString::from(text.clone())),
                    )
            });
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(t("interpolate-result", cx)),
                    )
                    .child(
                        div()
                            .id("interpolate-lines-results")
                            .h(px(120.0))
                            .p(px(1.0))
                            .overflow_y_scroll()
                            .bg(p.field)
                            .border_1()
                            .border_color(p.line)
                            .children(rows),
                    ),
            );
        }

        div()
            .id("interpolate-lines")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .child(body)
    }
}

impl DialogContent for InterpolateLinesWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let can_apply = self.can_apply();
        let apply = push_button(
            "interpolate-lines-apply",
            translate(cx, "interpolate-apply"),
            true,
            can_apply,
            &p,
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
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![apply.into_any_element(), cancel.into_any_element()]
    }
}

fn set_preview(texts: Option<Vec<(LineId, String)>>, cx: &mut App) {
    let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let preview = match (texts, editable_session_entity(cx)) {
        (Some(texts), Some(entity)) => {
            let mut doc = entity.read(cx).document().clone();
            for (id, text) in texts {
                if let Some(existing) = doc.line(id) {
                    let mut updated: Line = (**existing).clone();
                    updated.text = text.into_bytes();
                    let _ = doc.replace_line(Arc::new(updated).into());
                }
            }
            let bytes = encode_ass(
                doc.parts(),
                SaveOptions {
                    renderer: true,
                    hide_original_on_video: false,
                },
            );
            let revision = PREVIEW_REVISION.fetch_add(1, Ordering::Relaxed);
            VideoPreviewOverride::active(Arc::from(bytes), revision)
        }
        _ => VideoPreviewOverride::inactive(),
    };
    media.update(cx, |m, mcx| {
        m.set_preview_override(preview, mcx);
    });
}

fn open_interpolate_lines(window: &mut Window, cx: &mut App) -> bool {
    commit_typed_text(cx);
    if let Some((handle, view)) = cx
        .try_global::<OpenInterpolate>()
        .map(|open| (open.handle.clone(), open.view.clone()))
        && handle.is_open(cx)
    {
        handle.raise(cx);
        if let Some(view) = view.upgrade() {
            view.update(cx, |w, cx| w.open_dialog(cx));
        }
        return true;
    }
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| InterpolateLinesWindow::new(handle.clone(), cx));
    let enter = view.downgrade();
    let weak = view.downgrade();
    let mut spec = DialogWindowSpec::new(
        "interpolateLines",
        translate(cx, "interpolate-interpolate-across-lines"),
    );
    spec.modality = Modality::None;
    spec.resizable = false;
    spec.default_button = Some(view.read(cx).apply_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.apply(cx));
        }
    }));
    spec.on_reject = Some(Rc::new(|_, cx| {
        set_preview(None, cx);
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.set_global(OpenInterpolate {
        handle: opened,
        view: weak,
    });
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
