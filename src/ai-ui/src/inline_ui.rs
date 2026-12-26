use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    Focusable, FontWeight, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeystrokeEvent, ListAlignment, ListSizingBehavior, ListState, MouseButton, ParentElement as _,
    Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakFocusHandle, Window, WindowId, anchored, canvas, deferred, div, list, point, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Enter as InputEnter, InputEvent, InputState, Textarea, TextareaState};
use hikari_a11y::ControlA11yExt as _;
use hikari_ai::inline_controller::{
    InlineAiController, InlineAsk, InlineNotice, InlinePlan, InlineProgress, InlineResultRow,
    without_stop,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, Button, CheckBox, ControlColours, EditableComboBox, FieldLook, HkTooltip as _,
    ProgressBar, ScrollBar, ToolButton, control_focus, control_scope, field_frame, rgba,
    tab_focused,
};
use hikari_shell::{
    CommandRegistry, I18nHandle, LocaleChanged, TextMenu, active_theme, colour_to_rgba,
    command_window, escape_is_free, shell_window_handle, shell_window_of,
};
use hikari_theme::ThemeMetrics;

use crate::review_strip::word_diff_runs;
use crate::translation_run::TranslationFailures;
use crate::widgets::{ICON_PX, icon, themed_icon};
use crate::{tr_cx, tr_fmt_cx};

pub const INLINE_AI_OVERLAY_ID: &str = "inline-ai-box";

pub const INLINE_LANGUAGES: [&str; 20] = [
    "English",
    "Japanese",
    "Korean",
    "Chinese (Simplified)",
    "Chinese (Traditional)",
    "Thai",
    "Indonesian",
    "Vietnamese",
    "Spanish",
    "Portuguese (Brazil)",
    "French",
    "German",
    "Italian",
    "Polish",
    "Russian",
    "Ukrainian",
    "Turkish",
    "Arabic",
    "Tamil",
    "Hindi",
];

const RECENT_SHOWN_CHARS: usize = 40;
const RESULTS_HEIGHT: f32 = 320.0;
const RESULT_ROW_HEIGHT: f32 = 34.0;

/// Tells the controller's document host about the editing target as it is now; run before the
/// controller is asked about it.
pub type CatchUp = Rc<dyn Fn(&App)>;

/// One inline AI request as the menu or Repeat asks for it: `choose` asks for a language,
/// `ask_each` asks for an instruction, `repeat` runs without asking.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineBoxRequest {
    pub ask: InlineAsk,
    pub choose: bool,
    pub ask_each: bool,
    pub repeat: bool,
}

/// The text field an inline action runs from (the Line text box), with its selection in bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineTextField {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl InlineTextField {
    fn span(&self) -> (Option<usize>, Option<usize>) {
        if self.end > self.start {
            (Some(self.start), Some(self.end))
        } else {
            (None, None)
        }
    }
}

pub fn format_inline_money(dollars: f64) -> String {
    if dollars < 0.1 {
        format!("${dollars:.3}")
    } else {
        format!("${dollars:.2}")
    }
}

pub fn format_inline_doing(progress: &InlineProgress, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", progress.total as i64);
    match progress.action.as_str() {
        "rewrite" => tr_fmt_cx(cx, "inline-ai-rewriting-line-s", &args),
        "shorten" => tr_fmt_cx(cx, "inline-ai-shortening-line-s", &args),
        "spelling" => tr_fmt_cx(cx, "inline-ai-fixing-spelling-in-line-s", &args),
        "translate" => tr_fmt_cx(cx, "inline-ai-translating-line-s", &args),
        _ => {
            args.set("arg1", progress.label.as_str());
            tr_fmt_cx(cx, "inline-ai-line-s-a0d5ea07", &args)
        }
    }
}

fn rows_text(rows: &[usize]) -> String {
    rows.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// InlineAiBar.qml's `noticeText`, localised.
pub fn format_inline_notice(notice: &InlineNotice, cx: &App) -> String {
    let mut parts: Vec<String> = Vec::new();
    match notice.end.as_str() {
        "noModel" => parts.push(tr_cx(cx, "inline-ai-no-model-for-this-action").to_string()),
        "dailyCap" => parts.push(tr_cx(cx, "inline-ai-stopped-at-today-s-cost").to_string()),
        "stopped" => parts.push(tr_cx(cx, "inline-ai-stopped").to_string()),
        _ => {}
    }
    let rows_part = |id: &str, rows: &[usize]| {
        let mut args = FluentArgs::new();
        args.set("count", rows.len() as i64);
        args.set("arg1", rows_text(rows));
        tr_fmt_cx(cx, id, &args).to_string()
    };
    let by_why = |why: &str| -> Vec<usize> {
        notice
            .failed
            .iter()
            .filter(|f| f.why == why)
            .map(|f| f.row)
            .collect()
    };
    let tags = by_why("tag");
    let empty = by_why("empty");
    let errors: Vec<_> = notice.failed.iter().filter(|f| f.why == "failed").collect();
    if !tags.is_empty() {
        parts.push(rows_part(
            "inline-ai-not-changed-because-the-answer-b6ad0c4c",
            &tags,
        ));
    }
    if !empty.is_empty() {
        parts.push(rows_part(
            "inline-ai-not-changed-because-the-answer-b3a71be3",
            &empty,
        ));
    }
    if !errors.is_empty() {
        let rows: Vec<usize> = errors.iter().map(|f| f.row).collect();
        let mut args = FluentArgs::new();
        args.set("count", rows.len() as i64);
        args.set("arg1", rows_text(&rows));
        args.set("arg2", without_stop(&errors[0].detail));
        parts.push(tr_fmt_cx(cx, "inline-ai-line-failed", &args).to_string());
    }
    if !notice.same.is_empty() {
        parts.push(rows_part("inline-ai-came-back-the-same-line", &notice.same));
    }
    if !notice.edited.is_empty() {
        parts.push(rows_part(
            "inline-ai-you-edited-line-first-so",
            &notice.edited,
        ));
    }
    if !notice.review.is_empty() {
        parts.push(rows_part(
            if notice.unconfirmed {
                "inline-ai-the-reviewer-didn-t-approve-d37dfff5"
            } else {
                "inline-ai-the-reviewer-didn-t-approve-2bfbaa73"
            },
            &notice.review,
        ));
    }
    if notice.models_wait_for_trust {
        parts.push(tr_cx(cx, "inline-ai-this-project-s-translator-and").to_string());
    }
    if notice.skipped > 0 {
        let mut args = FluentArgs::new();
        args.set("count", notice.skipped as i64);
        parts.push(tr_fmt_cx(cx, "inline-ai-line-s-weren-t-sent", &args).to_string());
    }
    parts.join(" ")
}

pub fn attach_inline_notify(
    controller: &InlineAiController,
    on_change: Arc<dyn Fn() + Send + Sync>,
) {
    controller.on_changed(Arc::clone(&on_change));
    controller.on_run_changed(Arc::clone(&on_change));
    controller.on_synonyms_changed(on_change);
}

pub fn open_ai_settings(window: Option<&mut Window>, cx: &mut App) {
    let link = format!("hikarisub://settings/{}", hikari_settings::ids::AI_OFF);
    let _ = CommandRegistry::dispatch_global(
        "GLOBAL_SETTINGS",
        &serde_json::json!({ "link": link }),
        window,
        cx,
    );
}

fn diff_label(before: &str, after: &str, cx: &App) -> gpui::StyledText {
    let roles = active_theme(cx).roles;
    let (text, runs) = word_diff_runs(before, after);
    let highlights = runs.into_iter().filter_map(|(range, kind)| match kind {
        crate::review_strip::DiffRun::Same => None,
        crate::review_strip::DiffRun::Removed => Some((
            range,
            gpui::HighlightStyle {
                color: Some(colour_to_rgba(roles.danger()).into()),
                strikethrough: Some(gpui::StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(colour_to_rgba(roles.danger()).into()),
                }),
                ..gpui::HighlightStyle::default()
            },
        )),
        crate::review_strip::DiffRun::Added => Some((
            range,
            gpui::HighlightStyle {
                background_color: Some(colour_to_rgba(roles.success().with_alpha(56)).into()),
                ..gpui::HighlightStyle::default()
            },
        )),
    });
    gpui::StyledText::new(text).with_highlights(highlights.collect::<Vec<_>>())
}

/// The bar above the Grid: run progress, the end-of-run notice, and in Manual mode the results popup.
pub(crate) struct InlineAiBarView {
    controller: InlineAiController,
    layer: Entity<InlineAiLayer>,
    unticked: HashSet<u64>,
    results: Option<OpenResults>,
    window: Option<AnyWindowHandle>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subs: Vec<Subscription>,
}

struct OpenResults {
    list: ListState,
    _escape_discards: Subscription,
}

impl InlineAiBarView {
    pub(crate) fn new(layer: Entity<InlineAiLayer>, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        subs.push(cx.observe(&layer, |this, _, cx| this.follow(cx)));
        let mut bar = Self {
            controller: layer.read(cx).controller().clone(),
            layer,
            unticked: HashSet::new(),
            results: None,
            window: None,
            bounds: Rc::new(Cell::new(None)),
            _subs: subs,
        };
        bar.follow(cx);
        bar
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let count = self.layer.read(cx).run().results.len();
        match &self.results {
            _ if count == 0 => {
                self.results = None;
                self.unticked.clear();
            }
            Some(open) if open.list.item_count() == count => {}
            Some(open) => open
                .list
                .reset_with_uniform_height(count, px(RESULT_ROW_HEIGHT)),
            None => {
                let list = ListState::new(count, ListAlignment::Top, px(RESULTS_HEIGHT))
                    .with_uniform_item_height(px(RESULT_ROW_HEIGHT));
                let bar = cx.weak_entity();
                let escape = cx.intercept_keystrokes(move |event, window, cx| {
                    let _ = bar.update(cx, |bar, cx| bar.discard_on_escape(event, window, cx));
                });
                self.unticked.clear();
                self.results = Some(OpenResults {
                    list,
                    _escape_discards: escape,
                });
            }
        }
        cx.notify();
    }

    fn discard_on_escape(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_here = self.window == Some(window.window_handle());
        let is_escape = event.keystroke.key == "escape" && !event.keystroke.modifiers.modified();
        let main = main_window_of(window, cx);
        let asks = self.layer.read(cx).asks_in(main, cx);
        if is_escape && is_here && !asks && escape_is_free(&event.context_stack, window, cx) {
            self.controller.discard();
            cx.stop_propagation();
        }
    }

    fn is_ticked(&self, row: &InlineResultRow) -> bool {
        !row.stale && !self.unticked.contains(&row.key)
    }

    fn apply_ticked(&mut self, cx: &mut Context<Self>) {
        let run = self.layer.read(cx).run();
        let ticked = run.results.iter().filter(|row| self.is_ticked(row));
        let keys: Vec<u64> = ticked.map(|row| row.key).collect();
        self.unticked.clear();
        self.controller.apply(&keys);
    }

    fn render_progress(
        &self,
        progress: &InlineProgress,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let mut of = FluentArgs::new();
        of.set("arg1", progress.done as i64);
        of.set("arg2", progress.total as i64);
        let mut text = format!(
            "{} · {}",
            format_inline_doing(progress, cx),
            tr_fmt_cx(cx, "inline-ai-of-done", &of)
        );
        if progress.cost_known {
            text = format!("{text} · {}", format_inline_money(progress.cost));
        }
        let done = progress.done as f32 / progress.total.max(1) as f32;
        control_scope(div().id("inlineAiProgress"))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.controller.stop();
                    cx.stop_propagation();
                }
            }))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .pt(px(4.0))
            .pb(px(4.0))
            .pl(px(8.0))
            .pr(px(4.0))
            .bg(colour_to_rgba(roles.select()))
            .border_1()
            .border_color(colour_to_rgba(roles.accent()))
            .rounded(px(2.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(themed_icon("ai-assistant", ICON_PX, window, cx))
                    .child(
                        div()
                            .id("inlineAiProgressText")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(text)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(progress.model.clone())),
                    )
                    .child(
                        Button::new("inlineAiStop", tr_cx(cx, "inline-ai-stop"))
                            .icon("media-stop")
                            .on_click(cx.listener(|this, _, _, _| this.controller.stop())),
                    ),
            )
            .child(
                ProgressBar::new("progress", Some(done))
                    .fusion()
                    .aria_label(tr_cx(cx, "inline-ai-progress")),
            )
            .into_any_element()
    }

    fn render_notice(
        &self,
        notice: &InlineNotice,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let icon_el = if notice.warns() {
            let ink = roles.warning();
            icon("notice-warning", ICON_PX, ink, ink, window, cx)
        } else {
            themed_icon("notice-info", ICON_PX, window, cx)
        };
        let mut actions = div().flex().flex_row().items_center().gap(px(8.0));
        if !notice.failed.is_empty() {
            actions = actions.child(
                Button::new("inlineAiRetry", tr_cx(cx, "inline-ai-retry")).on_click(cx.listener(
                    |this, _, _, _| {
                        this.controller.retry();
                    },
                )),
            );
        }
        if notice.end == "noModel" {
            actions = actions.child(
                Button::new(
                    "inlineAiOpenSettings",
                    tr_cx(cx, "inline-ai-open-settings-ai"),
                )
                .on_click(|_, window, cx| open_ai_settings(Some(window), cx)),
            );
        }
        control_scope(div().id("inlineAiNotice"))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .pt(px(6.0))
            .pb(px(6.0))
            .pl(px(10.0))
            .pr(px(6.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_t_1()
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(icon_el)
            .child(
                div()
                    .id("inlineBarText")
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(format_inline_notice(notice, cx))),
            )
            .child(actions)
            .child(
                ToolButton::new(
                    "inlineBarClose",
                    "tab-close",
                    tr_cx(cx, "main-window-close"),
                )
                .on_click(cx.listener(|this, _, _, _| this.controller.dismiss())),
            )
            .into_any_element()
    }

    fn render_result(
        &mut self,
        index: usize,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let run = self.layer.read(cx).run();
        let Some(row) = run.results.get(index) else {
            return div().into_any_element();
        };
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let key = row.key;
        let mut line = FluentArgs::new();
        line.set("arg1", row.row as i64);
        let mut text = div().flex_1().min_w_0().flex().flex_col().gap(px(2.0));
        if row.stale {
            text = text.child(div().text_color(muted).child(tr_fmt_cx(
                cx,
                "inline-ai-out-of-date-you-edited",
                &line,
            )));
        } else {
            text = text.child(diff_label(&row.before, &row.after, cx));
            if row.needs_review {
                let mut issues = FluentArgs::new();
                issues.set("arg1", row.issues.join(" "));
                text = text.child(div().text_color(muted).child(tr_fmt_cx(
                    cx,
                    "inline-ai-not-approved-by-the-reviewer",
                    &issues,
                )));
            }
        }
        let tick = CheckBox::new(("inlineAiTick", index), "")
            .aria_label(tr_fmt_cx(cx, "inline-ai-apply-line", &line))
            .checked(self.is_ticked(row))
            .disabled(row.stale)
            .on_toggle(cx.processor(move |this, ticked: bool, _, cx| {
                cx.stop_propagation();
                if ticked {
                    this.unticked.remove(&key);
                } else {
                    this.unticked.insert(key);
                }
                cx.notify();
            }));
        div()
            .id(("inlineAiResultRow", index))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .p(px(5.0))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .hover(|s| s.bg(colour_to_rgba(roles.select())))
            .on_click(cx.listener(move |this, _, _, _| this.controller.show(key)))
            .child(tick)
            .child(
                div()
                    .w(px(32.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .text_color(muted)
                    .child(SharedString::from(row.row.to_string())),
            )
            .child(text)
            .into_any_element()
    }

    fn render_results(
        &self,
        list_state: &ListState,
        run: &InlineRunState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let count = run.results.len();
        let ticked = run.results.iter().filter(|row| self.is_ticked(row)).count();
        let mut title_args = FluentArgs::new();
        title_args.set("count", count as i64);
        title_args.set("arg1", run.progress.label.as_str());
        let title = tr_fmt_cx(cx, "inline-ai-result-s", &title_args);
        let mut footer_args = FluentArgs::new();
        footer_args.set("arg1", ticked as i64);
        footer_args.set("arg2", count as i64);
        let mut apply_args = FluentArgs::new();
        apply_args.set("arg1", ticked as i64);

        let bounds = self.bounds.get();
        let parent_w = bounds.map_or(px(656.0), |b| b.size.width);
        let width = px(640.0).min(parent_w - px(16.0)).max(px(240.0));
        let origin = bounds.map_or(point(px(8.0), px(8.0)), |b| {
            point(
                b.origin.x + ((b.size.width - width) / 2.0).max(px(0.0)),
                b.origin.y + px(8.0),
            )
        });
        let header = div()
            .m(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(themed_icon("ai-assistant", ICON_PX, window, cx))
            .child(div().font_weight(FontWeight::BOLD).child(title.clone()))
            .child(div().text_color(muted).child(tr_cx(cx, "inline-ai-manual")))
            .child(div().flex_1())
            .child(
                ToolButton::new(
                    "inlineAiResultsClose",
                    "window-close",
                    tr_cx(cx, "inline-ai-discard"),
                )
                .on_click(cx.listener(|this, _, _, _| this.controller.discard())),
            );
        let rows = div()
            .relative()
            .mx(px(10.0))
            .child(
                list(list_state.clone(), cx.processor(Self::render_result))
                    .with_sizing_behavior(ListSizingBehavior::Infer)
                    .w_full()
                    .max_h(px(RESULTS_HEIGHT)),
            )
            .child(ScrollBar::vertical("inlineAiResultsScrollBar", list_state).at_edge());
        let footer = div()
            .m(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(tr_fmt_cx(
                        cx,
                        "inline-ai-of-ticked-click-a-row",
                        &footer_args,
                    )),
            )
            .child(
                Button::new("inlineAiDiscard", tr_cx(cx, "inline-ai-discard"))
                    .on_click(cx.listener(|this, _, _, _| this.controller.discard())),
            )
            .child(
                Button::new(
                    "inlineAiApply",
                    tr_fmt_cx(cx, "inline-ai-apply", &apply_args),
                )
                .primary()
                .disabled(ticked == 0)
                .on_click(cx.listener(|this, _, _, cx| this.apply_ticked(cx))),
            );
        let popup = control_scope(div().id("inlineAiResults"))
            .a11y_dialog(title, false, false)
            .occlude()
            .w(width)
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(header)
            .child(rows)
            .child(footer);
        deferred(anchored().position(origin).child(popup))
            .with_priority(1)
            .into_any_element()
    }
}

impl Render for InlineAiBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window = Some(window.window_handle());
        let bounds = Rc::clone(&self.bounds);
        let root = div()
            .id("inlineAiBar")
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .text_color(colour_to_rgba(active_theme(cx).roles.text()))
            .child(
                canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        if !self.controller.on() {
            return root;
        }
        let layer = self.layer.read(cx);
        let run = layer.run();
        let shown_elsewhere = run.progress.action == "translate"
            && main_window_of(window, cx)
                .is_some_and(|main| layer.translation_shown_elsewhere.contains(&main));
        let bar = if shown_elsewhere {
            None
        } else if run.progress.running {
            Some(self.render_progress(&run.progress, window, cx))
        } else if !run.notice.is_empty() {
            Some(self.render_notice(&run.notice, window, cx))
        } else {
            None
        };
        let list = self.results.as_ref().map(|open| open.list.clone());
        root.children(bar)
            .children(list.map(|list| self.render_results(&list, &run, window, cx)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    Box,
    Instruction,
    Language,
}

/// InlineAiBox.qml: asks for an instruction or language, shows the plan, confirms costly runs.
pub struct InlineAiBoxView {
    focus_handle: FocusHandle,
    focus_before: Option<WeakFocusHandle>,
    controller: InlineAiController,
    catch_up: CatchUp,
    ask: InlineAsk,
    editor: bool,
    span: (Option<usize>, Option<usize>),
    field_text: Option<String>,
    plan: InlinePlan,
    confirming: bool,
    instruction: Option<Entity<TextareaState>>,
    language: Option<Entity<InputState>>,
    pending_instruction: Option<String>,
    pending_language: Option<String>,
    pending_focus: Option<FocusTarget>,
    placeholders_dirty: bool,
    open: bool,
    _subs: Vec<Subscription>,
}

impl Focusable for InlineAiBoxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InlineAiBoxView {
    fn new(controller: InlineAiController, catch_up: CatchUp, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                this.placeholders_dirty = true;
                cx.notify();
            }));
        }
        Self {
            focus_handle: cx.focus_handle(),
            focus_before: None,
            controller,
            catch_up,
            ask: InlineAsk::default(),
            editor: false,
            span: (None, None),
            field_text: None,
            plan: InlinePlan::default(),
            confirming: false,
            instruction: None,
            language: None,
            pending_instruction: None,
            pending_language: None,
            pending_focus: None,
            placeholders_dirty: false,
            open: false,
            _subs: subs,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn translating(&self) -> bool {
        self.ask.action == "translate"
    }

    fn rewriting(&self) -> bool {
        self.ask.action == "rewrite"
    }

    fn typed(&self) -> bool {
        self.rewriting() || self.ask.action == "custom"
    }

    fn instruction_text(&self, cx: &App) -> String {
        if let Some(pending) = &self.pending_instruction {
            return pending.trim().to_owned();
        }
        self.instruction
            .as_ref()
            .map(|state| state.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    fn language_text(&self, cx: &App) -> String {
        if let Some(pending) = &self.pending_language {
            return pending.trim().to_owned();
        }
        self.language
            .as_ref()
            .map(|state| state.read(cx).value().trim().to_owned())
            .unwrap_or_default()
    }

    fn ask_now(&self, cx: &App) -> InlineAsk {
        let mut a = self.ask.clone();
        if self.typed() {
            a.instruction = self.instruction_text(cx);
        }
        if self.translating() {
            a.language = self.language_text(cx);
        }
        a
    }

    fn refresh(&mut self, cx: &App) {
        (self.catch_up)(cx);
        self.plan = self.controller.plan(&self.ask_now(cx), self.editor);
    }

    fn start(&mut self, cx: &App) {
        (self.catch_up)(cx);
        let (s, e) = self.span;
        self.controller.start(
            &self.ask_now(cx),
            self.editor,
            s,
            e,
            self.field_text.as_deref(),
        );
    }

    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let instruction_placeholder = tr_cx(cx, "inline-ai-how-to-rewrite-for-example");
        let instruction = match &self.instruction {
            Some(state) => {
                if self.placeholders_dirty {
                    state.update(cx, |s, cx| {
                        s.set_placeholder(instruction_placeholder, window, cx)
                    });
                }
                state.clone()
            }
            None => {
                let state = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .placeholder(instruction_placeholder)
                        .submit_on_enter(true)
                });
                let sub = cx.subscribe_in(
                    &state,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        InputEvent::Change | InputEvent::Focus | InputEvent::Blur => {
                            cx.notify();
                        }
                        InputEvent::PressEnter { shift: false, .. } => this.run(window, cx),
                        InputEvent::PressEnter { shift: true, .. } => {}
                    },
                );
                self._subs.push(sub);
                self.instruction = Some(state.clone());
                state
            }
        };
        if let Some(text) = self.pending_instruction.take() {
            instruction.update(cx, |s, cx| s.set_value(text, window, cx));
        }

        let language = match &self.language {
            Some(state) => state.clone(),
            None => {
                let state = cx.new(|cx| InputState::new(window, cx));
                let sub = cx.subscribe_in(
                    &state,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        InputEvent::Change => {
                            this.refresh(cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.run(window, cx),
                        InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    },
                );
                self._subs.push(sub);
                self.language = Some(state.clone());
                state
            }
        };
        if let Some(text) = self.pending_language.take() {
            language.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        self.placeholders_dirty = false;
    }

    fn set_instruction(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_instruction = None;
        if let Some(instruction) = &self.instruction {
            instruction.update(cx, |s, cx| {
                s.set_value(text, window, cx);
                s.focus(window, cx);
            });
        } else {
            self.pending_instruction = Some(text);
            self.pending_focus = Some(FocusTarget::Instruction);
        }
        cx.notify();
    }

    /// `InlineAiBox.begin`: opens to ask when it must, confirms costly runs, else starts at once.
    pub fn begin(
        &mut self,
        request: InlineBoxRequest,
        editor: bool,
        field: Option<InlineTextField>,
        cx: &mut Context<Self>,
    ) {
        self.ask = request.ask.clone();
        self.editor = editor;
        self.span = field.as_ref().map_or((None, None), InlineTextField::span);
        self.field_text = field.map(|f| f.text);
        self.confirming = false;
        self.pending_instruction = Some(request.ask.instruction.clone());
        self.pending_language = Some(if request.ask.language.is_empty() {
            self.controller.translate_to()
        } else {
            request.ask.language.clone()
        });
        let asks = !request.repeat
            && (self.ask.action == "rewrite"
                || (self.ask.action == "custom" && request.ask_each)
                || (self.ask.action == "translate" && request.choose));
        self.refresh(cx);
        if asks {
            self.open = true;
            self.pending_focus = Some(if self.translating() {
                FocusTarget::Language
            } else {
                FocusTarget::Instruction
            });
        } else if self.plan.confirm {
            self.confirming = true;
            self.open = true;
            self.pending_focus = Some(FocusTarget::Box);
        } else {
            self.start(cx);
            self.open = false;
            self.pending_focus = None;
        }
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.pending_focus = None;
        let before = self.focus_before.take();
        if let Some(before) = before.and_then(|focus| focus.upgrade()) {
            window.focus(&before, cx);
        }
        cx.notify();
    }

    fn can_run(&self, cx: &App) -> bool {
        self.plan.send > 0
            && self.plan.ready
            && (!self.typed() || !self.instruction_text(cx).is_empty())
            && (!self.translating() || !self.language_text(cx).is_empty())
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if (self.typed() && self.instruction_text(cx).is_empty())
            || (self.translating() && self.language_text(cx).is_empty())
            || self.plan.send == 0
        {
            return;
        }
        if self.plan.confirm && !self.confirming {
            self.confirming = true;
            self.pending_focus = Some(FocusTarget::Box);
            cx.notify();
            return;
        }
        self.start(cx);
        self.close(window, cx);
    }

    fn verb(&self, cx: &App) -> SharedString {
        match self.ask.action.as_str() {
            "rewrite" => tr_cx(cx, "inline-ai-rewrite-979d8d07"),
            "translate" => tr_cx(cx, "inline-ai-translate"),
            "shorten" => tr_cx(cx, "inline-ai-shorten"),
            "spelling" => tr_cx(cx, "inline-ai-fix-spelling"),
            _ => self
                .ask
                .custom
                .and_then(|i| self.controller.actions().get(i).map(|a| a.name.clone()))
                .map(SharedString::from)
                .unwrap_or_default(),
        }
    }

    fn role_name(&self, cx: &App) -> SharedString {
        match self.plan.role.as_str() {
            "chat" => tr_cx(cx, "inline-ai-chat"),
            "translator" => tr_cx(cx, "inline-ai-translator"),
            "reviewer" => tr_cx(cx, "inline-ai-reviewer"),
            _ => SharedString::default(),
        }
    }

    fn verb_lines(&self, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", self.verb(cx).to_string());
        args.set("count", self.plan.send as i64);
        tr_fmt_cx(cx, "inline-ai-line-s-b7bd305a", &args)
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" if self.confirming && self.focus_handle.is_focused(window) => {
                self.run(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn render_instruction(
        &self,
        instruction: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let focus = instruction.read(cx).focus_handle(cx);
        let menu = TextMenu::new(instruction, window, cx);
        let editing = focus.is_focused(window) && !menu.is_open(cx);
        let look = FieldLook {
            disabled: false,
            editing,
            keyboard_focus: editing && tab_focused(&focus, window, cx),
            error: false,
            hover_fill: None,
        };
        let input = Textarea::new(instruction)
            .small()
            .appearance(false)
            .aria_label(tr_cx(cx, "inline-ai-instruction"))
            .size_full()
            .text_size(px(BODY_TEXT))
            .text_color(rgba(c.text))
            .selection_colors(rgba(c.accent), rgba(c.on_accent));
        menu.attach(field_frame(look, &c), cx)
            .id("inlineAiInstruction")
            .w_full()
            .h(px(64.0))
            .py(px(2.0))
            .child(input)
            .into_any_element()
    }

    fn recent_chip(
        &self,
        index: usize,
        instruction: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let id = gpui::ElementId::from(("inlineAiRecentChip", index));
        let focus = control_focus(&id, None, true, window, cx);
        let is_cut = instruction.chars().count() > RECENT_SHOWN_CHARS;
        let shown = if is_cut {
            let start: String = instruction.chars().take(RECENT_SHOWN_CHARS - 1).collect();
            format!("{start}…")
        } else {
            instruction.clone()
        };
        let chip = div()
            .id(id)
            .a11y_button(instruction.clone())
            .track_focus(&focus)
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .px(px(12.0))
            .flex()
            .items_center()
            .rounded(px(ThemeMetrics::CONTROL_HEIGHT / 2.0))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .cursor_pointer()
            .hover(|s| s.bg(colour_to_rgba(roles.select())))
            .child(SharedString::from(shown));
        let chip = if is_cut {
            chip.hk_tooltip(instruction.clone())
        } else {
            chip
        };
        chip.on_click(cx.listener(move |this, _, window, cx| {
            this.set_instruction(instruction.clone(), window, cx);
        }))
    }

    fn render_box(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let title_icon = if self.translating() {
            "language"
        } else if self.rewriting() {
            "edit"
        } else {
            "ai-assistant"
        };
        let title = if self.confirming || !self.editor {
            self.verb_lines(cx)
        } else {
            self.verb(cx)
        };
        let mut body = control_scope(div().id("inlineAiBox"))
            .a11y_dialog(title.clone(), false, false)
            .occlude()
            .track_focus(&self.focus_handle)
            .on_action(|_: &InputEnter, _, _| {})
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(px(480.0).min(window.viewport_size().width - px(24.0)))
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .mt(px(10.0))
                    .mx(px(10.0))
                    .mb(px(4.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(themed_icon(title_icon, ICON_PX, window, cx))
                    .child(
                        div()
                            .id("inlineAiBoxTitle")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(
                        ToolButton::new(
                            "inlineAiBoxClose",
                            "window-close",
                            tr_cx(cx, "inline-ai-close"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            );
        if self.confirming {
            let mut send = FluentArgs::new();
            send.set("count", self.plan.send as i64);
            send.set("arg1", self.plan.provider.as_str());
            send.set("arg2", self.role_name(cx).to_string());
            send.set("arg3", self.plan.model.as_str());
            let mut cost = if self.plan.estimate >= 0.0 {
                let mut about = FluentArgs::new();
                about.set("arg1", format_inline_money(self.plan.estimate));
                tr_fmt_cx(cx, "inline-ai-about", &about).to_string()
            } else {
                tr_cx(cx, "inline-ai-the-model-has-no-price").to_string()
            };
            if self.plan.daily_left >= 0.0 {
                let mut left = FluentArgs::new();
                left.set("arg1", format_inline_money(self.plan.daily_left));
                left.set("arg2", format_inline_money(self.plan.daily_cap));
                cost = format!(
                    "{cost} {}",
                    tr_fmt_cx(cx, "inline-ai-left-of-today-s-cap", &left)
                );
            }
            body = body.child(
                div()
                    .mx(px(10.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(div().id("inlineAiConfirmText").child(tr_fmt_cx(
                        cx,
                        "inline-ai-this-sends-request-s-to",
                        &send,
                    )))
                    .child(
                        div()
                            .id("inlineAiConfirmCost")
                            .child(SharedString::from(cost)),
                    )
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "inline-ai-the-run-stops-if-it")),
                    ),
            );
        } else {
            let mut fields = div().mx(px(10.0)).flex().flex_col().gap(px(6.0));
            if self.typed()
                && let Some(instruction) = &self.instruction
            {
                fields = fields.child(self.render_instruction(instruction, window, cx));
            }
            let recent = self.controller.recent_instructions();
            if self.rewriting() && !recent.is_empty() {
                let mut flow = div()
                    .id("inlineAiRecent")
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0));
                for (i, item) in recent.into_iter().enumerate() {
                    flow = flow.child(self.recent_chip(i, item, window, cx));
                }
                fields = fields.child(flow);
            }
            if self.translating()
                && let Some(language) = &self.language
            {
                let items: Vec<SharedString> = INLINE_LANGUAGES
                    .into_iter()
                    .map(SharedString::from)
                    .collect();
                let this = cx.entity().downgrade();
                let combo = EditableComboBox::new("inlineAiLanguage", language, items)
                    .aria_label(tr_cx(cx, "inline-ai-language"))
                    .on_select(move |_, _, cx| {
                        let _ = this.update(cx, |view, cx| {
                            view.refresh(cx);
                            cx.notify();
                        });
                    });
                fields = fields.child(div().w_full().child(combo));
            }
            let model_text = if self.plan.ready {
                SharedString::from(format!("{} · {}", self.role_name(cx), self.plan.model))
            } else {
                tr_cx(cx, "inline-ai-no-model-for-this-role")
            };
            let mut est = FluentArgs::new();
            est.set("count", self.plan.send as i64);
            let estimate = if self.plan.estimate >= 0.0 {
                est.set("arg1", format_inline_money(self.plan.estimate));
                tr_fmt_cx(cx, "inline-ai-request-s-about", &est)
            } else {
                tr_fmt_cx(cx, "inline-ai-request-s", &est)
            };
            fields = fields.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(themed_icon("ai-assistant", 14.0, window, cx))
                    .child(
                        div()
                            .id("inlineAiModel")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(model_text),
                    )
                    .child(
                        div()
                            .id("inlineAiEstimate")
                            .flex_shrink_0()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(estimate),
                    ),
            );
            if self.plan.skipped > 0 {
                let mut args = FluentArgs::new();
                args.set("count", self.plan.skipped as i64);
                fields = fields.child(
                    div()
                        .id("inlineAiSkipped")
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_fmt_cx(cx, "inline-ai-line-s-aren-t-sent", &args)),
                );
            }
            body = body.child(fields);
        }
        let mode = match self.controller.mode().as_str() {
            "manual" => tr_cx(cx, "inline-ai-results-wait-for-you-to"),
            "full" => tr_cx(cx, "inline-ai-changes-go-into-the-review-8b015fcb"),
            _ => tr_cx(cx, "inline-ai-changes-go-into-the-review-d1a5d10c"),
        };
        let run_label = if self.confirming {
            self.verb_lines(cx)
        } else {
            self.verb(cx)
        };
        let can_run = self.can_run(cx);
        body = body.child(
            div()
                .m(px(10.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("inlineAiMode")
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(mode),
                )
                .child(
                    Button::new("inlineAiCancel", tr_cx(cx, "inline-ai-cancel"))
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                )
                .child(
                    Button::new("inlineAiRun", run_label)
                        .primary()
                        .disabled(!can_run)
                        .on_click(cx.listener(|this, _, window, cx| this.run(window, cx))),
                ),
        );
        body.into_any_element()
    }
}

impl Render for InlineAiBoxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id("inlineAiBoxClosed").into_any_element();
        }
        self.ensure_fields(window, cx);
        if let Some(target) = self.pending_focus.take() {
            if self.focus_before.is_none() {
                self.focus_before = window.focused(cx).map(|focus| focus.downgrade());
            }
            match target {
                FocusTarget::Box => window.focus(&self.focus_handle, cx),
                FocusTarget::Instruction => {
                    if let Some(instruction) = &self.instruction {
                        instruction.update(cx, |s, cx| s.focus(window, cx));
                    }
                }
                FocusTarget::Language => {
                    if let Some(language) = &self.language {
                        language.update(cx, |s, cx| s.focus(window, cx));
                    }
                }
            }
        }
        let viewport = window.viewport_size();
        let body = self.render_box(window, cx);
        // MUST KILL: ComboPopupList uses priority 1, so this overlay must stay at priority 1 to paint behind it.
        deferred(
            anchored().position(point(px(0.0), px(0.0))).child(
                div()
                    .id("inlineAiBoxBackdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.close(window, cx)),
                    )
                    .child(body),
            ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// The last run as the views show it, read once for each change.
#[derive(Debug, Default)]
pub(crate) struct InlineRunState {
    pub(crate) progress: InlineProgress,
    pub(crate) notice: InlineNotice,
    pub(crate) results: Vec<InlineResultRow>,
}

impl InlineRunState {
    fn of(controller: &InlineAiController) -> Self {
        Self {
            progress: controller.progress(),
            notice: controller.notice(),
            results: controller.results(),
        }
    }
}

fn main_window_of(window: &Window, cx: &App) -> Option<WindowId> {
    let shell = shell_window_of(window.window_handle().window_id(), cx)?;
    Some(shell_window_handle(shell, cx)?.window_id())
}

/// Window-level host for the inline AI box, and the state its menus work on. Render it once in each
/// main window.
pub struct InlineAiLayer {
    controller: InlineAiController,
    catch_up: CatchUp,
    /// By main window: the text fields of a box belong to one window.
    boxes: HashMap<WindowId, Entity<InlineAiBoxView>>,
    run: Rc<InlineRunState>,
    edited: Option<InlineTextField>,
    translation_shown_elsewhere: HashSet<WindowId>,
    failures: TranslationFailures,
}

pub struct InlineAiLayerHandle(pub Entity<InlineAiLayer>);

impl Global for InlineAiLayerHandle {}

impl InlineAiLayer {
    pub fn install(
        controller: InlineAiController,
        catch_up: CatchUp,
        cx: &mut App,
    ) -> Entity<Self> {
        let layer = cx.new(|cx| Self::new(controller, catch_up, cx));
        cx.set_global(InlineAiLayerHandle(layer.clone()));
        crate::inline_menu::install(&layer, cx);
        layer
    }

    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<InlineAiLayerHandle>().map(|h| h.0.clone())
    }

    fn new(controller: InlineAiController, catch_up: CatchUp, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        attach_inline_notify(
            &controller,
            Arc::new(move || {
                let _ = tx.unbounded_send(());
            }),
        );
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                if this.update(cx, Self::follow_run).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.on_window_closed({
            let layer = cx.weak_entity();
            move |cx, closed| {
                let _ = layer.update(cx, |layer, _| {
                    layer.boxes.remove(&closed);
                    layer.translation_shown_elsewhere.remove(&closed);
                });
            }
        })
        .detach();
        Self {
            controller,
            catch_up,
            boxes: HashMap::new(),
            run: Rc::default(),
            edited: None,
            translation_shown_elsewhere: HashSet::new(),
            failures: TranslationFailures::default(),
        }
    }

    fn follow_run(&mut self, cx: &mut Context<Self>) {
        self.run = Rc::new(InlineRunState::of(&self.controller));
        for shown in self.boxes.values() {
            shown.update(cx, |_, cx| cx.notify());
        }
        self.failures.follow(&self.run, cx);
        cx.notify();
    }

    pub(crate) fn run(&self) -> Rc<InlineRunState> {
        Rc::clone(&self.run)
    }

    pub fn controller(&self) -> &InlineAiController {
        &self.controller
    }

    pub(crate) fn catch_up(&self, cx: &App) {
        (self.catch_up)(cx);
    }

    /// Set while the Original text panel of the main window `main` shows AI translations, so its
    /// Grid's bar doesn't.
    pub fn set_translation_shown_elsewhere(
        &mut self,
        main: WindowId,
        shown: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = if shown {
            self.translation_shown_elsewhere.insert(main)
        } else {
            self.translation_shown_elsewhere.remove(&main)
        };
        if changed {
            cx.notify();
        }
    }

    fn box_of(&mut self, main: WindowId, cx: &mut Context<Self>) -> Entity<InlineAiBoxView> {
        let (controller, catch_up) = (&self.controller, &self.catch_up);
        let made = self.boxes.entry(main).or_insert_with(|| {
            cx.new(|cx| InlineAiBoxView::new(controller.clone(), Rc::clone(catch_up), cx))
        });
        made.clone()
    }

    fn asks_in(&self, main: Option<WindowId>, cx: &App) -> bool {
        main.and_then(|main| self.boxes.get(&main))
            .is_some_and(|shown| shown.read(cx).open)
    }

    pub fn has_last(&self) -> bool {
        self.controller.on() && self.controller.ready().any && self.controller.last().is_some()
    }

    /// The text the line editor's AI menu works on.
    pub fn edited(&self) -> Option<&InlineTextField> {
        self.edited.as_ref()
    }

    pub fn set_edited(&mut self, edited: InlineTextField) {
        self.edited = Some(edited);
    }

    /// Asks in the main window of `window`, or in the active one without a window.
    pub fn begin(
        &mut self,
        window: Option<&Window>,
        request: InlineBoxRequest,
        editor: bool,
        field: Option<InlineTextField>,
        cx: &mut Context<Self>,
    ) {
        let shell = command_window(window, cx).and_then(|shell| shell_window_handle(shell, cx));
        let Some(main) = shell.map(|main| main.window_id()) else {
            return;
        };
        self.box_of(main, cx)
            .update(cx, |b, cx| b.begin(request, editor, field, cx));
        cx.notify();
    }

    pub fn repeat(
        &mut self,
        window: Option<&Window>,
        editor: bool,
        field: Option<InlineTextField>,
        cx: &mut Context<Self>,
    ) {
        let Some(last) = self.controller.last() else {
            return;
        };
        self.begin(
            window,
            InlineBoxRequest {
                ask: last,
                repeat: true,
                ..InlineBoxRequest::default()
            },
            editor,
            field,
            cx,
        );
    }
}

impl Render for InlineAiLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = window.window_handle().window_id();
        div()
            .id("inlineAiLayer")
            .absolute()
            .top_0()
            .left_0()
            .size_0()
            .child(self.box_of(main, cx))
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_i18n::{I18n, Pseudo};
    use hikari_shell::I18nEntity;

    use super::*;

    #[gpui::test]
    fn format_inline_doing_follows_active_locale_and_live_switch(cx: &mut TestAppContext) {
        let i18n = cx.update(|cx| {
            let entity = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });

        let cases = [
            ("rewrite", "", 3usize),
            ("shorten", "", 1usize),
            ("spelling", "", 2usize),
            ("translate", "", 4usize),
            ("custom", "Polish tone", 2usize),
        ];

        let en_outputs: Vec<String> = cx.read(|cx| {
            cases
                .iter()
                .map(|&(action, label, total)| {
                    let progress = InlineProgress {
                        action: action.to_owned(),
                        label: label.to_owned(),
                        total,
                        ..InlineProgress::default()
                    };
                    format_inline_doing(&progress, cx).to_string()
                })
                .collect()
        });

        cx.update(|cx| {
            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::Accents, cx));
        });

        let pseudo_outputs: Vec<String> = cx.read(|cx| {
            cases
                .iter()
                .map(|&(action, label, total)| {
                    let progress = InlineProgress {
                        action: action.to_owned(),
                        label: label.to_owned(),
                        total,
                        ..InlineProgress::default()
                    };
                    format_inline_doing(&progress, cx).to_string()
                })
                .collect()
        });

        for ((&(action, _, _), en), pseudo) in cases.iter().zip(&en_outputs).zip(&pseudo_outputs) {
            assert_ne!(
                pseudo, en,
                "format_inline_doing for {action} must follow active pseudo-locale"
            );
        }

        cx.update(|cx| {
            i18n.update(cx, |entity, cx| entity.set_pseudo(Pseudo::None, cx));
        });
        let restored: Vec<String> = cx.read(|cx| {
            cases
                .iter()
                .map(|&(action, label, total)| {
                    let progress = InlineProgress {
                        action: action.to_owned(),
                        label: label.to_owned(),
                        total,
                        ..InlineProgress::default()
                    };
                    format_inline_doing(&progress, cx).to_string()
                })
                .collect()
        });
        assert_eq!(restored, en_outputs);
    }
}
