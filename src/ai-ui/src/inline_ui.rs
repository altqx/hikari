use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    Focusable, FontWeight, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeystrokeEvent, ListAlignment, ListSizingBehavior, ListState, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    WindowId, anchored, canvas, deferred, div, list, point, px,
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
    BODY_TEXT, Button, CheckBox, ControlColours, EditableComboBox, FieldLook, FooterRole,
    HkTooltip as _, ProgressBar, ScrollBar, ToolButton, control_focus, control_scope, field_frame,
    footer_order, rgba, tab_focused,
};
use hikari_shell::{
    CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle,
    LocaleChanged, Modality, TextMenu, active_theme, colour_to_rgba, command_window, dialog_body,
    escape_is_free, open_dialog_window, shell_window_handle, shell_window_of,
};
use hikari_theme::ThemeMetrics;

use crate::direction::{flow_row, padded};
use crate::review_strip::word_diff_runs;
use crate::translation_run::TranslationFailures;
use crate::widgets::{ICON_PX, icon, themed_icon, tnum};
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
    let not_written = by_why("notWritten");
    if !not_written.is_empty() {
        parts.push(rows_part("inline-ai-answer-not-written", &not_written));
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
    retrying: bool,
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
            retrying: false,
            results: None,
            window: None,
            bounds: Rc::new(Cell::new(None)),
            _subs: subs,
        };
        bar.follow(cx);
        bar
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let run = self.layer.read(cx).run();
        let count = run.results.len();
        self.retrying &= run.progress.running;
        if count == 0 && !self.retrying {
            self.unticked.clear();
        }
        match &self.results {
            _ if count == 0 => self.results = None,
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
        padded(control_scope(div().id("inlineAiProgress")), 8.0, 4.0, cx)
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
            .bg(colour_to_rgba(roles.select()))
            .border_1()
            .border_color(colour_to_rgba(roles.accent()))
            .rounded(px(2.0))
            .child(
                flow_row(cx)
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
        let mut actions = flow_row(cx).items_center().gap(px(8.0));
        if !notice.failed.is_empty() {
            actions = actions.child(
                Button::new("inlineAiRetry", tr_cx(cx, "inline-ai-retry")).on_click(cx.listener(
                    |this, _, _, _| {
                        this.retrying = this.controller.retry();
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
        padded(
            control_scope(flow_row(cx).id("inlineAiNotice")),
            10.0,
            6.0,
            cx,
        )
        .w_full()
        .items_center()
        .gap(px(8.0))
        .pt(px(6.0))
        .pb(px(6.0))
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
        flow_row(cx)
            .id(("inlineAiResultRow", index))
            .w_full()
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
                    .font_features(tnum())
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
        let header = flow_row(cx)
            .m(px(10.0))
            .items_center()
            .gap(px(8.0))
            .child(themed_icon("ai-assistant", ICON_PX, window, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_features(tnum())
                    .font_weight(FontWeight::BOLD)
                    .child(title.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(muted)
                    .child(tr_cx(cx, "inline-ai-manual")),
            )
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
        let footer = flow_row(cx)
            .m(px(10.0))
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_features(tnum())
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

const INLINE_BOX_WIDTH: f32 = 460.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    Box,
    Instruction,
    Language,
}

/// Asks for an inline AI instruction or language, shows the plan, and confirms costly runs.
pub struct InlineAiBoxView {
    focus_handle: FocusHandle,
    run_focus: FocusHandle,
    controller: InlineAiController,
    catch_up: CatchUp,
    ask: InlineAsk,
    editor: bool,
    span: (Option<usize>, Option<usize>),
    field_text: Option<String>,
    plan: InlinePlan,
    confirming: bool,
    opener_window: Option<WindowId>,
    fields_window: Option<WindowId>,
    instruction: Option<Entity<TextareaState>>,
    language: Option<Entity<InputState>>,
    pending_instruction: Option<String>,
    pending_language: Option<String>,
    pending_focus: Option<FocusTarget>,
    placeholders_dirty: bool,
    open: bool,
    dialog: Option<DialogWindowHandle>,
    dialog_generation: u64,
    _field_subs: Vec<Subscription>,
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
                if let Some(dialog) = this.dialog.clone()
                    && dialog.is_open(cx)
                {
                    dialog.set_title(this.title(cx), cx);
                }
                cx.notify();
            }));
        }
        Self {
            focus_handle: cx.focus_handle(),
            run_focus: cx.focus_handle().tab_stop(true),
            controller,
            catch_up,
            ask: InlineAsk::default(),
            editor: false,
            span: (None, None),
            field_text: None,
            plan: InlinePlan::default(),
            confirming: false,
            opener_window: None,
            fields_window: None,
            instruction: None,
            language: None,
            pending_instruction: None,
            pending_language: None,
            pending_focus: None,
            placeholders_dirty: false,
            open: false,
            dialog: None,
            dialog_generation: 0,
            _field_subs: Vec::new(),
            _subs: subs,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn title(&self, cx: &App) -> SharedString {
        if self.confirming || !self.editor {
            self.verb_lines(cx)
        } else {
            self.verb(cx)
        }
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
        let here = window.window_handle().window_id();
        let instruction_placeholder = tr_cx(cx, "inline-ai-how-to-rewrite-for-example");
        if self.fields_window != Some(here) {
            if self.pending_instruction.is_none()
                && let Some(prev) = &self.instruction
            {
                self.pending_instruction = Some(prev.read(cx).value().to_string());
            }
            if self.pending_language.is_none()
                && let Some(prev) = &self.language
            {
                self.pending_language = Some(prev.read(cx).value().to_string());
            }
            self.instruction = None;
            self.language = None;
            self._field_subs.clear();
            self.fields_window = Some(here);
        }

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
                let sub =
                    cx.subscribe_in(&state, window, |this, _, ev: &InputEvent, _, cx| match ev {
                        InputEvent::Change | InputEvent::Focus | InputEvent::Blur => {
                            cx.notify();
                        }
                        InputEvent::PressEnter { shift: false, .. } => this.run(cx),
                        InputEvent::PressEnter { shift: true, .. } => {}
                    });
                self._field_subs.push(sub);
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
                let sub =
                    cx.subscribe_in(&state, window, |this, _, ev: &InputEvent, _, cx| match ev {
                        InputEvent::Change => {
                            this.refresh(cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.run(cx),
                        InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    });
                self._field_subs.push(sub);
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
            self.close(cx);
        }
        cx.notify();
    }

    fn present(&mut self, opener: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let title = self.title(cx);
        if let Some(dialog) = self.dialog.clone()
            && dialog.is_open(cx)
        {
            dialog.set_title(title, cx);
            dialog.raise(cx);
            cx.notify();
            return;
        }
        self.opener_window = Some(opener.window_handle().window_id());
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        let generation = self.dialog_generation;
        let mut spec = DialogWindowSpec::new(INLINE_AI_OVERLAY_ID, title);
        spec.modality = Modality::Window;
        let enter_view = cx.entity().downgrade();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            let _ = enter_view.update(cx, |this, cx| {
                if this.confirming {
                    this.run(cx);
                }
            });
        }));
        let close_view = cx.entity().downgrade();
        let on_done = move || {
            let view = close_view.clone();
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |this, cx| {
                    if this.dialog_generation == generation {
                        this.open = false;
                        this.pending_focus = None;
                        this.dialog = None;
                        cx.notify();
                    }
                });
            })
        };
        spec.on_accept = Some(on_done());
        spec.on_reject = Some(on_done());
        let entity = cx.entity();
        self.dialog = open_dialog_window(opener, cx, entity, spec);
        if self.dialog.is_none() {
            self.open = false;
            self.pending_focus = None;
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        let dialog = self.dialog.take();
        if !self.open && dialog.is_none() {
            return;
        }
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        self.open = false;
        self.pending_focus = None;
        if let Some(dialog) = dialog
            && dialog.is_open(cx)
        {
            cx.defer(move |cx| dialog.reject(cx));
        }
        cx.notify();
    }

    fn can_run(&self, cx: &App) -> bool {
        self.plan.send > 0
            && self.plan.ready
            && (!self.typed() || !self.instruction_text(cx).is_empty())
            && (!self.translating() || !self.language_text(cx).is_empty())
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        if (self.typed() && self.instruction_text(cx).is_empty())
            || (self.translating() && self.language_text(cx).is_empty())
            || self.plan.send == 0
        {
            return;
        }
        if self.plan.confirm && !self.confirming {
            self.confirming = true;
            self.pending_focus = Some(FocusTarget::Box);
            if let Some(dialog) = self.dialog.clone()
                && dialog.is_open(cx)
            {
                dialog.set_title(self.title(cx), cx);
            }
            cx.notify();
            return;
        }
        self.dialog_generation = self.dialog_generation.wrapping_add(1);
        self.start(cx);
        let dialog = self.dialog.take();
        self.open = false;
        self.pending_focus = None;
        if let Some(dialog) = dialog
            && dialog.is_open(cx)
        {
            cx.defer(move |cx| dialog.accept(cx));
        }
        cx.notify();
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
        let mut body = div()
            .id("inlineAiBox")
            .track_focus(&self.focus_handle)
            .on_action(|_: &InputEnter, _, _| {})
            .flex()
            .flex_col()
            .gap(px(10.0))
            .text_color(colour_to_rgba(roles.text()));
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
                            .font_features(tnum())
                            .child(SharedString::from(cost)),
                    )
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "inline-ai-the-run-stops-if-it")),
                    ),
            );
        } else {
            let mut fields = div().flex().flex_col().gap(px(6.0));
            if self.typed()
                && let Some(instruction) = &self.instruction
            {
                fields = fields.child(self.render_instruction(instruction, window, cx));
            }
            let recent = self.controller.recent_instructions();
            if self.rewriting() && !recent.is_empty() {
                let mut flow = flow_row(cx).id("inlineAiRecent").flex_wrap().gap(px(6.0));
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
                flow_row(cx)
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
                            .font_features(tnum())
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
        body = body.child(
            div()
                .id("inlineAiMode")
                .text_color(colour_to_rgba(roles.muted()))
                .child(mode),
        );
        dialog_body(INLINE_BOX_WIDTH, body).into_any_element()
    }
}

impl Render for InlineAiBoxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().id("inlineAiBoxClosed").into_any_element();
        }
        let here = window.window_handle().window_id();
        self.ensure_fields(window, cx);
        if self.opener_window != Some(here)
            && let Some(target) = self.pending_focus.take()
        {
            match target {
                FocusTarget::Box => {
                    let focus = self.focus_handle.clone();
                    window.defer(cx, move |window, cx| window.focus(&focus, cx));
                }
                FocusTarget::Instruction => {
                    if let Some(instruction) = self.instruction.clone() {
                        window.defer(cx, move |window, cx| {
                            instruction.update(cx, |s, cx| s.focus(window, cx));
                        });
                    }
                }
                FocusTarget::Language => {
                    if let Some(language) = self.language.clone() {
                        window.defer(cx, move |window, cx| {
                            language.update(cx, |s, cx| s.focus(window, cx));
                        });
                    }
                }
            }
        }
        self.render_box(window, cx)
    }
}

impl DialogContent for InlineAiBoxView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let run_label = if self.confirming {
            self.verb_lines(cx)
        } else {
            self.verb(cx)
        };
        let can_run = self.can_run(cx);
        let buttons = [
            Button::new("inlineAiCancel", tr_cx(cx, "inline-ai-cancel"))
                .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                .into_any_element(),
            Button::new("inlineAiRun", run_label)
                .primary()
                .disabled(!can_run)
                .track_focus(&self.run_focus)
                .on_click(cx.listener(|this, _, _, cx| this.run(cx)))
                .into_any_element(),
        ];
        let mut slots: Vec<Option<AnyElement>> = buttons.into_iter().map(Some).collect();
        footer_order(&[FooterRole::Reject, FooterRole::Accept])
            .into_iter()
            .filter_map(|i| slots[i].take())
            .collect()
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
                let _ = layer.update(cx, |layer, cx| {
                    if let Some(shown) = layer.boxes.remove(&closed) {
                        shown.update(cx, |b, cx| b.close(cx));
                    }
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

    /// Asks in a dialog window over the main window of `window`, or over the active one.
    pub fn begin(
        &mut self,
        window: Option<&Window>,
        request: InlineBoxRequest,
        editor: bool,
        field: Option<InlineTextField>,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) =
            command_window(window, cx).and_then(|shell| shell_window_handle(shell, cx))
        else {
            return;
        };
        let main = shell.window_id();
        let view = self.box_of(main, cx);
        view.update(cx, |b, cx| b.begin(request, editor, field, cx));
        if view.read(cx).open {
            cx.defer(move |cx| {
                let _ = shell.update(cx, |_, window, cx| {
                    view.update(cx, |b, cx| b.present(window, cx));
                });
            });
        }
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
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("inlineAiLayer").size_0()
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

    #[gpui::test]
    fn inline_ai_box_single_enter_stops_at_cost_confirmation_and_guards_lifecycle(
        cx: &mut TestAppContext,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};

        use gpui::VisualTestContext;
        use hikari_ai::config_store::JsonConfigStore;
        use hikari_ai::features::{AiFeaturePorts, AiFeatures};
        use hikari_ai::inline_controller::{
            InlineDocumentHost, InlineLineEdit, InlineRequestsPort,
        };
        use hikari_ai::providers::{Model, Preset, Role, StreamId, preset_provider};
        use hikari_ai::requests::{EventSink, TranslateSink};
        use hikari_ass::load_ass;
        use hikari_document::{LineId, SubtitleDocument};
        use hikari_settings::{Defaults, ids as setting_ids};
        use hikari_shell::{DialogHost, SettingsEntity, ensure_theme_initialized};

        use crate::settings_bridge::new_ai_settings_store;

        struct CountingRequests(Arc<AtomicUsize>);
        impl InlineRequestsPort for CountingRequests {
            fn complete(
                &self,
                _role: Role,
                _request: serde_json::Value,
                _sink: EventSink,
                _project: &str,
            ) -> StreamId {
                self.0.fetch_add(1, Ordering::SeqCst);
                1
            }

            fn request_translation(
                &self,
                _params: serde_json::Value,
                _sink: TranslateSink,
                _project: &str,
            ) -> StreamId {
                self.0.fetch_add(1, Ordering::SeqCst);
                1
            }

            fn cancel(&self, _id: StreamId) {}
        }

        struct CostlyDocHost {
            script: String,
            selected: Vec<LineId>,
            requests: Arc<dyn InlineRequestsPort>,
        }
        impl InlineDocumentHost for CostlyDocHost {
            fn editing_target(&self) -> Option<u64> {
                Some(1)
            }
            fn document(&self, doc_id: u64) -> Option<SubtitleDocument> {
                (doc_id == 1)
                    .then(|| SubtitleDocument::new(load_ass(self.script.as_bytes()).document))
            }
            fn selection(&self, _doc_id: u64) -> (Option<LineId>, Vec<LineId>) {
                (self.selected.first().copied(), self.selected.clone())
            }
            fn revision(&self, _doc_id: u64) -> i64 {
                1
            }
            fn translation_mode(&self, _doc_id: u64) -> bool {
                false
            }
            fn apply_edits(
                &self,
                _doc_id: u64,
                _revision: i64,
                _history_name: &str,
                _review_turn: &str,
                _edits: &[InlineLineEdit],
            ) -> bool {
                true
            }
            fn requests_override(&self) -> Option<Arc<dyn InlineRequestsPort>> {
                Some(Arc::clone(&self.requests))
            }
        }

        let i18n = cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            let entity = cx.new(|_| I18nEntity::new(I18n::bundled()));
            cx.set_global(I18nHandle(entity.clone()));
            entity
        });

        let mut script = String::from(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        for idx in 0..55 {
            script.push_str(&format!(
                "Dialogue: 0,0:00:{:02}.00,0:00:{:02}.50,Default,,0,0,0,,Subtitle line {idx}\n",
                idx % 60,
                idx % 60,
            ));
        }
        let parsed = SubtitleDocument::new(load_ass(script.as_bytes()).document);
        let selected: Vec<LineId> = parsed.lines().map(|line| line.id).collect();
        assert_eq!(selected.len(), 55);

        let starts = Arc::new(AtomicUsize::new(0));
        let host = Arc::new(CostlyDocHost {
            script,
            selected,
            requests: Arc::new(CountingRequests(Arc::clone(&starts))),
        });

        let cfg_dir =
            std::env::temp_dir().join(format!("hikari-inline-box-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&cfg_dir);
        let cfg_path = cfg_dir.join("providers.json");
        let _ = std::fs::remove_file(&cfg_path);

        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let store = cx.read(|cx| new_ai_settings_store(settings.read(cx)));
        store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, false)
            .expect("ai on");
        let ports = AiFeaturePorts {
            config_store: Some(Arc::new(move || {
                Box::new(JsonConfigStore::new(cfg_path.clone()))
            })),
            ..AiFeaturePorts::default()
        };
        let features = AiFeatures::new(Arc::clone(&store), ports);
        if let Some(providers) = features.providers() {
            let mut provider = preset_provider(Preset::OpenAI, "openai", "OpenAI");
            provider.needs_key = false;
            provider.models.push(Model {
                id: "gpt-test".to_owned(),
                name: "GPT Test".to_owned(),
                ..Model::default()
            });
            providers
                .lock()
                .expect("providers")
                .add(provider, "")
                .expect("add provider");
        }
        let controller = InlineAiController::new(features, store, host);
        let catch_up: CatchUp = Rc::new(|_| {});

        let request = InlineBoxRequest {
            ask: InlineAsk {
                action: "rewrite".to_owned(),
                instruction: "Tighten phrasing".to_owned(),
                ..InlineAsk::default()
            },
            ..InlineBoxRequest::default()
        };

        let (bare_box, bare_vcx) = cx.add_window_view(|_, cx| {
            InlineAiBoxView::new(controller.clone(), Rc::clone(&catch_up), cx)
        });
        bare_vcx.update(|window, cx| {
            bare_box.update(cx, |b, cx| {
                b.begin(request.clone(), false, None, cx);
                assert!(b.is_open());
                b.present(window, cx);
            });
        });
        assert!(
            !bare_vcx.read(|cx| bare_box.read(cx).is_open()),
            "present without a DialogHost must reset open to false"
        );

        struct DialogOpener {
            dialogs: Entity<DialogHost>,
        }
        impl Render for DialogOpener {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.dialogs.clone())
            }
        }

        let (opener, vcx) = cx.add_window_view(|_, cx| DialogOpener {
            dialogs: cx.new(|_| DialogHost::new(i18n.clone())),
        });
        let dialogs = vcx.read(|cx| opener.read(cx).dialogs.clone());
        let settle = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        settle(vcx);

        let box_view = vcx.new(|cx| InlineAiBoxView::new(controller.clone(), catch_up, cx));
        vcx.update(|window, cx| {
            box_view.update(cx, |b, cx| {
                b.begin(request.clone(), false, None, cx);
                assert!(b.plan.confirm);
                b.present(window, cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some(INLINE_AI_OVERLAY_ID.to_owned())
        );

        let dialog_win = vcx.read(|cx| dialogs.read(cx).dialog_windows()[0]);
        let mut in_dialog = VisualTestContext::from_window(dialog_win, vcx);
        in_dialog.run_until_parked();
        in_dialog.update(|window, cx| window.draw(cx).clear(cx));
        in_dialog.run_until_parked();
        in_dialog.simulate_keystrokes("enter");
        in_dialog.run_until_parked();
        in_dialog.update(|window, cx| window.draw(cx).clear(cx));
        in_dialog.run_until_parked();
        settle(vcx);

        assert!(
            vcx.read(|cx| box_view.read(cx).confirming),
            "first Enter must transition to cost confirmation"
        );
        assert!(
            vcx.read(|cx| box_view.read(cx).is_open()),
            "first Enter must keep dialog open for confirmation"
        );
        assert_eq!(
            starts.load(Ordering::SeqCst),
            0,
            "single Enter must not bypass cost confirmation and start the request"
        );

        in_dialog.simulate_keystrokes("enter");
        in_dialog.run_until_parked();
        settle(vcx);
        assert!(starts.load(Ordering::SeqCst) >= 1);
        assert!(!vcx.read(|cx| box_view.read(cx).is_open()));
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);

        vcx.update(|window, cx| {
            box_view.update(cx, |b, cx| {
                b.begin(request.clone(), false, None, cx);
                b.present(window, cx);
                let first_handle = b.dialog.clone().expect("first dialog handle");
                first_handle.reject(cx);
                b.begin(request.clone(), false, None, cx);
                b.present(window, cx);
            });
        });
        settle(vcx);
        assert!(
            vcx.read(|cx| box_view.read(cx).is_open()),
            "stale deferred on_done from closed dialog must not clobber reopened InlineAiBoxView"
        );
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
    }
}
