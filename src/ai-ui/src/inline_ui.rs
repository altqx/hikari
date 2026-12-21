use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Global, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton,
    ParentElement as _, Pixels, Point, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, anchored, canvas, deferred, div, point, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Enter as InputEnter, InputEvent, InputState, Textarea, TextareaState};
use hikari_ai::inline_controller::{
    InlineAiController, InlineAsk, InlineNotice, InlinePlan, InlineProgress, InlineResultRow,
    SynonymsState, make_custom_ask, make_inline_ask, make_rewrite_ask, make_translate_ask,
    without_stop,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, ControlColours, EditableComboBox, FieldLook, field_frame, rgba, tab_focused,
};
use hikari_shell::{CommandRegistry, I18nHandle, LocaleChanged, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

use crate::review_strip::word_diff_runs;
use crate::widgets::{
    Button, check_box, icon, icon_tool_button, primary_button, progress_bar, themed_icon,
};
use crate::{tr_cx, tr_fmt_cx};

pub const INLINE_AI_OVERLAY_ID: &str = "inline-ai-box";
const MENU_ROW_PX: f32 = 30.0;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiMenuAction {
    Choose(InlineBoxRequest),
    Synonym(String),
    Repeat,
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiMenuItem {
    Action {
        id: String,
        icon: &'static str,
        label: String,
        detail: String,
        help: String,
        enabled: bool,
        action: InlineAiMenuAction,
    },
    Synonyms {
        id: String,
        label: String,
        enabled: bool,
    },
    Separator,
}

/// The AI actions menu rows, in the order and with the enablement of InlineAiMenu.qml.
pub fn build_inline_ai_menu(
    controller: &InlineAiController,
    editor: bool,
    line_count: usize,
    synonym_word: Option<&str>,
    cx: &App,
) -> Vec<InlineAiMenuItem> {
    if !controller.on() {
        return Vec::new();
    }
    let ready = controller.ready();
    let max_cps = controller.max_cps();
    let translate_to = controller.translate_to();
    let mut cps = FluentArgs::new();
    cps.set("arg1", i64::from(max_cps));
    let mut lines = FluentArgs::new();
    lines.set("count", line_count as i64);
    let mut to = FluentArgs::new();
    to.set("arg1", translate_to.as_str());
    let action = |id: &str,
                  icon: &'static str,
                  label: SharedString,
                  detail: String,
                  help: String,
                  enabled: bool,
                  action: InlineAiMenuAction| InlineAiMenuItem::Action {
        id: id.to_owned(),
        icon,
        label: label.to_string(),
        detail,
        help,
        enabled,
        action,
    };
    let choose = |ask: InlineAsk| {
        InlineAiMenuAction::Choose(InlineBoxRequest {
            ask,
            ..InlineBoxRequest::default()
        })
    };
    let mut items = vec![
        action(
            "inlineAiRewrite",
            "edit",
            tr_cx(cx, "inline-ai-rewrite-2c9969e5"),
            if editor {
                String::new()
            } else {
                tr_fmt_cx(cx, "inline-ai-line-s-72ff3084", &lines).to_string()
            },
            String::new(),
            ready.chat,
            choose(make_rewrite_ask("")),
        ),
        action(
            "inlineAiShorten",
            "compact",
            tr_fmt_cx(cx, "inline-ai-shorten-to-cps", &cps),
            String::new(),
            tr_fmt_cx(cx, "inline-ai-rewrites-each-line-over-characters", &cps).to_string(),
            ready.chat,
            choose(make_inline_ask("shorten")),
        ),
        action(
            "inlineAiSpelling",
            "dictionary",
            tr_cx(cx, "inline-ai-fix-spelling-and-grammar"),
            String::new(),
            String::new(),
            ready.reviewer,
            choose(make_inline_ask("spelling")),
        ),
    ];
    if synonym_word.is_some_and(|w| !w.is_empty()) {
        items.push(InlineAiMenuItem::Synonyms {
            id: "inlineAiSynonyms".to_owned(),
            label: tr_cx(cx, "inline-ai-suggest-synonyms").to_string(),
            enabled: ready.chat,
        });
    }
    items.push(action(
        "inlineAiTranslate",
        "language",
        tr_fmt_cx(cx, "inline-ai-translate-to-53957e44", &to),
        String::new(),
        String::new(),
        ready.translator,
        choose(make_translate_ask(translate_to.clone())),
    ));
    items.push(action(
        "inlineAiTranslateTo",
        "language",
        tr_cx(cx, "inline-ai-translate-to-bd4422fb"),
        String::new(),
        String::new(),
        ready.translator,
        InlineAiMenuAction::Choose(InlineBoxRequest {
            ask: make_translate_ask(""),
            choose: true,
            ..InlineBoxRequest::default()
        }),
    ));
    let custom = controller.actions();
    if !custom.is_empty() {
        items.push(InlineAiMenuItem::Separator);
    }
    for (idx, a) in custom.iter().enumerate() {
        let enabled = match a.parsed_role() {
            hikari_ai::providers::Role::Translator => ready.translator,
            hikari_ai::providers::Role::Reviewer => ready.reviewer,
            _ => ready.chat,
        };
        let label = if a.ask {
            let mut args = FluentArgs::new();
            args.set("arg1", a.name.as_str());
            tr_fmt_cx(cx, "inline-ai-text", &args)
        } else {
            SharedString::from(a.name.clone())
        };
        items.push(action(
            &format!("inlineAiCustom{idx}"),
            "ai-assistant",
            label,
            String::new(),
            a.instruction.clone(),
            enabled,
            InlineAiMenuAction::Choose(InlineBoxRequest {
                ask: make_custom_ask(idx, if a.ask { "" } else { a.instruction.as_str() }),
                ask_each: a.ask,
                ..InlineBoxRequest::default()
            }),
        ));
    }
    items.push(InlineAiMenuItem::Separator);
    let last = controller.last();
    items.push(action(
        "inlineAiRepeat",
        "repeat-run",
        tr_cx(cx, "hotkeys-repeat-last-ai-action"),
        last.as_ref().map(|l| l.label.clone()).unwrap_or_default(),
        String::new(),
        ready.any && last.is_some(),
        InlineAiMenuAction::Repeat,
    ));
    items.push(action(
        "inlineAiSettings",
        "settings",
        if ready.any {
            tr_cx(cx, "inline-ai-edit-actions")
        } else {
            tr_cx(cx, "inline-ai-add-a-model-in-settings")
        },
        String::new(),
        String::new(),
        true,
        InlineAiMenuAction::Settings,
    ));
    items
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiBarEvent {
    SettingsRequested,
    Applied(Vec<u64>),
    Discarded,
    Dismissed,
    ShowLine(u64),
}

/// The bar above the Grid: run progress, the end-of-run notice, and in Manual mode the results popup.
pub struct InlineAiBarView {
    controller: InlineAiController,
    translation_shown_elsewhere: bool,
    unticked: Vec<u64>,
    results_open: bool,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<InlineAiBarEvent> for InlineAiBarView {}

impl InlineAiBarView {
    pub fn new(controller: InlineAiController, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        if let Some(layer) = InlineAiLayer::global(cx) {
            subs.push(cx.observe(&layer, |_, _, cx| cx.notify()));
        }
        Self {
            controller,
            translation_shown_elsewhere: false,
            unticked: Vec::new(),
            results_open: false,
            bounds: Rc::new(Cell::new(None)),
            _subs: subs,
        }
    }

    pub fn set_translation_shown_elsewhere(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.translation_shown_elsewhere = shown;
        cx.notify();
    }

    pub fn controller(&self) -> &InlineAiController {
        &self.controller
    }

    pub fn is_visible(&self) -> bool {
        if !self.controller.on() {
            return false;
        }
        let progress = self.controller.progress();
        let notice = self.controller.notice();
        let running = progress.running;
        let noticed = !running && !notice.is_empty();
        let shown_here = !(self.translation_shown_elsewhere && progress.action == "translate");
        (running || noticed) && shown_here
    }

    fn ticked_keys(&self, results: &[InlineResultRow]) -> Vec<u64> {
        results
            .iter()
            .filter(|r| !r.stale && !self.unticked.contains(&r.key))
            .map(|r| r.key)
            .collect()
    }

    pub fn apply_ticked(&mut self, cx: &mut Context<Self>) -> bool {
        let keys = self.ticked_keys(&self.controller.results());
        self.unticked.clear();
        let ok = self.controller.apply(&keys);
        if ok {
            cx.emit(InlineAiBarEvent::Applied(keys));
        }
        cx.notify();
        ok
    }

    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.controller.discard();
        self.unticked.clear();
        cx.emit(InlineAiBarEvent::Discarded);
        cx.notify();
    }

    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.controller.dismiss();
        cx.emit(InlineAiBarEvent::Dismissed);
        cx.notify();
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
        div()
            .id("inlineAiProgress")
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
                    .child(themed_icon("ai-assistant", 16.0, true, window, cx))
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
                            .on_click({
                                let controller = self.controller.clone();
                                move |_, _, _| controller.stop()
                            })
                            .render(window, cx),
                    ),
            )
            .child(progress_bar(progress.done, progress.total, cx))
            .into_any_element()
    }

    fn render_notice(
        &self,
        notice: &InlineNotice,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let warns = notice.warns();
        let (icon_role, ink) = if warns {
            ("notice-warning", roles.warning())
        } else {
            ("notice-info", roles.text())
        };
        let icon_el = if warns {
            icon(icon_role, 16.0, ink, ink, window, cx)
        } else {
            themed_icon(icon_role, 16.0, true, window, cx)
        };
        let mut actions = div().flex().flex_row().items_center().gap(px(8.0));
        if !notice.failed.is_empty() {
            let controller = self.controller.clone();
            actions = actions.child(
                Button::new("inlineAiRetry", tr_cx(cx, "inline-ai-retry"))
                    .on_click(move |_, _, _| {
                        controller.retry();
                    })
                    .render_without_icon(cx),
            );
        }
        if notice.end == "noModel" {
            let this = cx.entity().downgrade();
            actions = actions.child(
                Button::new(
                    "inlineAiOpenSettings",
                    tr_cx(cx, "inline-ai-open-settings-ai"),
                )
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(InlineAiBarEvent::SettingsRequested));
                    open_ai_settings(Some(window), cx);
                })
                .render_without_icon(cx),
            );
        }
        div()
            .id("inlineAiNotice")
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
                icon_tool_button("inlineBarClose", "tab-close", true, window, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
            )
            .into_any_element()
    }

    fn render_results(
        &self,
        results: &[InlineResultRow],
        progress: &InlineProgress,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let ticked = self.ticked_keys(results).len();
        let mut title_args = FluentArgs::new();
        title_args.set("count", results.len() as i64);
        title_args.set("arg1", progress.label.as_str());
        let mut list = div()
            .id("inlineAiResultList")
            .mx(px(10.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .flex()
            .flex_col();
        for (index, row) in results.iter().enumerate() {
            let key = row.key;
            let checked = !row.stale && !self.unticked.contains(&key);
            let mut row_args = FluentArgs::new();
            row_args.set("arg1", row.row as i64);
            let mut text_col = div().flex_1().min_w_0().flex().flex_col().gap(px(2.0));
            if row.stale {
                text_col = text_col.child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_fmt_cx(cx, "inline-ai-out-of-date-you-edited", &row_args)),
                );
            } else {
                text_col = text_col.child(div().child(diff_label(&row.before, &row.after, cx)));
            }
            if !row.stale && row.needs_review {
                let mut issues = FluentArgs::new();
                issues.set("arg1", row.issues.join(" "));
                text_col = text_col.child(
                    div()
                        .id(SharedString::from(format!("inlineAiNeedsReview{index}")))
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(tr_fmt_cx(
                            cx,
                            "inline-ai-not-approved-by-the-reviewer",
                            &issues,
                        )),
                );
            }
            let controller = self.controller.clone();
            list = list.child(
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
                    .cursor_pointer()
                    .hover(|s| s.bg(colour_to_rgba(roles.select())))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        controller.show(key);
                        cx.emit(InlineAiBarEvent::ShowLine(key));
                    }))
                    .child(
                        check_box(
                            SharedString::from(format!("inlineAiTick{index}")),
                            checked,
                            !row.stale,
                            None,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(pos) = this.unticked.iter().position(|k| *k == key) {
                                this.unticked.remove(pos);
                            } else {
                                this.unticked.push(key);
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_shrink_0()
                            .flex()
                            .justify_end()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(row.row.to_string())),
                    )
                    .child(text_col),
            );
        }
        let mut footer_args = FluentArgs::new();
        footer_args.set("arg1", ticked as i64);
        footer_args.set("arg2", results.len() as i64);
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
        let popup = div()
            .id("inlineAiResults")
            .occlude()
            .w(width)
            .flex()
            .flex_col()
            .bg(colour_to_rgba(roles.panel()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .m(px(10.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(themed_icon("ai-assistant", 16.0, true, window, cx))
                    .child(
                        div()
                            .id("inlineAiResultsTitle")
                            .font_weight(FontWeight::BOLD)
                            .child(tr_fmt_cx(cx, "inline-ai-result-s", &title_args)),
                    )
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_cx(cx, "inline-ai-manual")),
                    )
                    .child(div().flex_1())
                    .child(
                        icon_tool_button("inlineAiResultsClose", "window-close", true, window, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.discard(cx))),
                    ),
            )
            .child(list)
            .child(
                div()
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
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_fmt_cx(
                                cx,
                                "inline-ai-of-ticked-click-a-row",
                                &footer_args,
                            )),
                    )
                    .child(
                        Button::new("inlineAiDiscard", tr_cx(cx, "inline-ai-discard"))
                            .on_click({
                                let this = cx.entity().downgrade();
                                move |_, _, cx| {
                                    let _ = this.update(cx, |v, cx| v.discard(cx));
                                }
                            })
                            .render_without_icon(cx),
                    )
                    .child(
                        primary_button(
                            "inlineAiApply",
                            tr_fmt_cx(cx, "inline-ai-apply", &apply_args),
                            ticked > 0,
                            cx,
                        )
                        .when_enabled(
                            ticked > 0,
                            cx.listener(|this, _, _, cx| {
                                this.apply_ticked(cx);
                            }),
                        ),
                    ),
            )
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.discard(cx);
                }
            }));
        deferred(anchored().position(origin).child(popup))
            .with_priority(1)
            .into_any_element()
    }
}

trait WhenEnabled {
    fn when_enabled(
        self,
        enabled: bool,
        f: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
}

impl WhenEnabled for gpui::Stateful<gpui::Div> {
    fn when_enabled(
        self,
        enabled: bool,
        f: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        if enabled { self.on_click(f) } else { self }
    }
}

impl Render for InlineAiBarView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = Rc::clone(&self.bounds);
        let progress = self.controller.progress();
        let notice = self.controller.notice();
        let results = if self.controller.on() {
            self.controller.results()
        } else {
            Vec::new()
        };
        if results.is_empty() {
            self.results_open = false;
            self.unticked.clear();
        } else if !self.results_open {
            self.results_open = true;
            self.unticked.clear();
        }
        let roles = active_theme(cx).roles;
        let mut root = div()
            .id("inlineAiBar")
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .text_color(colour_to_rgba(roles.text()))
            .child(
                canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        if self.is_visible() {
            if progress.running {
                root = root.child(self.render_progress(&progress, window, cx));
            } else if !notice.is_empty() {
                root = root.child(self.render_notice(&notice, window, cx));
            }
        }
        if self.results_open {
            root = root.child(self.render_results(&results, &progress, window, cx));
        }
        root
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    Box,
    Instruction,
    Language,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiBoxEvent {
    Closed,
}

/// InlineAiBox.qml: asks for an instruction or language, shows the plan, confirms costly runs.
pub struct InlineAiBoxView {
    focus_handle: FocusHandle,
    controller: InlineAiController,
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

impl EventEmitter<InlineAiBoxEvent> for InlineAiBoxView {}

impl Focusable for InlineAiBoxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InlineAiBoxView {
    pub fn new(controller: InlineAiController, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |this, _, _: &LocaleChanged, cx| {
                this.placeholders_dirty = true;
                cx.notify();
            }));
        }
        Self {
            focus_handle: cx.focus_handle(),
            controller,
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
        self.plan = self.controller.plan(&self.ask_now(cx), self.editor);
    }

    fn start(&mut self, cx: &App) {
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
        let language_placeholder = tr_cx(cx, "inline-ai-language");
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
                        InputEvent::Change | InputEvent::Focus | InputEvent::Blur => cx.notify(),
                        InputEvent::PressEnter { shift: false, .. } => this.run(cx),
                        InputEvent::PressEnter { shift: true, .. } => {}
                    });
                self._subs.push(sub);
                self.instruction = Some(state.clone());
                state
            }
        };
        if let Some(text) = self.pending_instruction.take() {
            instruction.update(cx, |s, cx| s.set_value(text, window, cx));
        }

        let language = match &self.language {
            Some(state) => {
                if self.placeholders_dirty {
                    state.update(cx, |s, cx| {
                        s.set_placeholder(language_placeholder, window, cx)
                    });
                }
                state.clone()
            }
            None => {
                let state =
                    cx.new(|cx| InputState::new(window, cx).placeholder(language_placeholder));
                let sub =
                    cx.subscribe_in(&state, window, |this, _, ev: &InputEvent, _, cx| match ev {
                        InputEvent::Change => {
                            this.refresh(cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.run(cx),
                        InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    });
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

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.open = false;
            self.pending_focus = None;
            cx.emit(InlineAiBoxEvent::Closed);
            cx.notify();
        }
    }

    fn can_run(&self, cx: &App) -> bool {
        self.plan.send > 0
            && self.plan.ready
            && (!self.typed() || !self.instruction_text(cx).is_empty())
            && (!self.translating() || !self.language_text(cx).is_empty())
    }

    fn run(&mut self, cx: &mut Context<Self>) {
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
        self.close(cx);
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

    fn on_key(&mut self, e: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => {
                self.close(cx);
                cx.stop_propagation();
            }
            "enter" if self.confirming => {
                self.run(cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn render_instruction(
        &self,
        instruction: &Entity<TextareaState>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let focus = instruction.read(cx).focus_handle(cx);
        let editing = focus.is_focused(window);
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
            .text_color(rgba(c.text));
        field_frame(look, &c)
            .id("inlineAiInstruction")
            .w_full()
            .h(px(64.0))
            .py(px(2.0))
            .child(input)
            .into_any_element()
    }

    fn render_box(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
        let mut body = div()
            .id("inlineAiBox")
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
                    .child(themed_icon(title_icon, 16.0, true, window, cx))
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
                        icon_tool_button("inlineAiBoxClose", "window-close", true, window, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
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
                    let shown = if item.chars().count() > 40 {
                        let mut s: String = item.chars().take(39).collect();
                        s.push('…');
                        s
                    } else {
                        item.clone()
                    };
                    let hover = roles.select();
                    flow = flow.child(
                        div()
                            .id(("inlineAiRecentChip", i))
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .px(px(12.0))
                            .flex()
                            .items_center()
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(colour_to_rgba(roles.line()))
                            .cursor_pointer()
                            .hover(move |s| s.bg(colour_to_rgba(hover)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_instruction(item.clone(), window, cx);
                            }))
                            .child(SharedString::from(shown)),
                    );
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
                    .child(themed_icon("ai-assistant", 14.0, true, window, cx))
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
                        .on_click({
                            let this = cx.entity().downgrade();
                            move |_, _, cx| {
                                let _ = this.update(cx, |v, cx| v.close(cx));
                            }
                        })
                        .render_without_icon(cx),
                )
                .child(
                    primary_button("inlineAiRun", run_label, can_run, cx)
                        .when_enabled(can_run, cx.listener(|this, _, _, cx| this.run(cx))),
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
                        cx.listener(|this, _, _, cx| this.close(cx)),
                    )
                    .child(body),
            ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineAiMenuEvent {
    Chosen(InlineBoxRequest),
    Synonym(String),
    Repeat,
    Settings,
    Closed,
}

struct MenuState {
    position: Point<Pixels>,
    editor: bool,
    line_count: usize,
    field: Option<InlineTextField>,
    synonym_word: Option<String>,
    synonyms_open: bool,
}

/// InlineAiMenu.qml as a popup at a window point.
pub struct InlineAiMenuView {
    focus_handle: FocusHandle,
    controller: InlineAiController,
    state: Option<MenuState>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<InlineAiMenuEvent> for InlineAiMenuView {}

impl Focusable for InlineAiMenuView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InlineAiMenuView {
    pub fn new(controller: InlineAiController, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            focus_handle: cx.focus_handle(),
            controller,
            state: None,
            _subs: subs,
        }
    }

    pub fn is_open(&self) -> bool {
        self.state.is_some()
    }

    pub fn open(
        &mut self,
        position: Point<Pixels>,
        editor: bool,
        line_count: usize,
        field: Option<InlineTextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.controller.on() {
            return;
        }
        let synonym_word = field
            .as_ref()
            .filter(|_| editor)
            .and_then(|f| self.controller.synonym_word(f.start, f.end, &f.text));
        self.state = Some(MenuState {
            position,
            editor,
            line_count: line_count.max(1),
            field,
            synonym_word,
            synonyms_open: false,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.state.take().is_some() {
            self.controller.cancel_synonyms();
            cx.emit(InlineAiMenuEvent::Closed);
            cx.notify();
        }
    }

    fn trigger(&mut self, action: InlineAiMenuAction, cx: &mut Context<Self>) {
        let event = match action {
            InlineAiMenuAction::Choose(r) => InlineAiMenuEvent::Chosen(r),
            InlineAiMenuAction::Synonym(w) => {
                self.controller.use_synonym(&w);
                InlineAiMenuEvent::Synonym(w)
            }
            InlineAiMenuAction::Repeat => InlineAiMenuEvent::Repeat,
            InlineAiMenuAction::Settings => InlineAiMenuEvent::Settings,
        };
        self.close(cx);
        cx.emit(event);
    }

    fn open_synonyms(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if state.synonyms_open {
            return;
        }
        state.synonyms_open = true;
        if let Some(f) = &state.field {
            self.controller.suggest_synonyms(f.start, f.end, &f.text);
        }
        cx.notify();
    }

    fn menu_row(&self, row: MenuRow, window: &Window, cx: &App) -> gpui::Stateful<gpui::Div> {
        let MenuRow {
            id,
            icon: icon_role,
            label,
            detail,
            enabled,
            arrow,
        } = row;
        let roles = active_theme(cx).roles;
        let group: SharedString = format!("{id}-row").into();
        let mut row = div()
            .id(id)
            .group(group.clone())
            .h(px(MENU_ROW_PX))
            .pl(px(28.0))
            .pr(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .text_color(colour_to_rgba(roles.text()))
            .child(themed_icon(icon_role, 16.0, enabled, window, cx))
            .child(div().flex_1().min_w_0().truncate().child(label));
        if !detail.is_empty() {
            let mut detail_el = div()
                .pl(px(24.0))
                .flex_shrink_0()
                .italic()
                .text_color(colour_to_rgba(roles.muted()));
            if enabled {
                let on_accent = roles.on_accent();
                detail_el =
                    detail_el.group_hover(group, move |s| s.text_color(colour_to_rgba(on_accent)));
            }
            row = row.child(detail_el.child(detail));
        }
        if arrow {
            row = row.child(themed_icon("chevron-right", 12.0, enabled, window, cx));
        }
        if enabled {
            let accent = roles.accent();
            let on_accent = roles.on_accent();
            row = row.cursor_pointer().hover(move |s| {
                s.bg(colour_to_rgba(accent))
                    .text_color(colour_to_rgba(on_accent))
            });
        }
        row
    }

    fn render_synonyms(
        &self,
        synonyms: Option<SynonymsState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let mut panel = menu_frame("inlineAiSynonymsMenu", cx);
        let state = synonyms.unwrap_or_default();
        if state.state != "found" {
            let mut args = FluentArgs::new();
            let (icon_role, text) = match state.state.as_str() {
                "none" => {
                    args.set("arg1", state.word.as_str());
                    (
                        "notice-info",
                        tr_fmt_cx(cx, "inline-ai-no-synonyms-for", &args),
                    )
                }
                "failed" => {
                    args.set("arg1", state.error.as_str());
                    (
                        "notice-warning",
                        tr_fmt_cx(cx, "inline-ai-couldn-t-suggest-synonyms", &args),
                    )
                }
                "dailyCap" => ("notice-warning", tr_cx(cx, "inline-ai-today-s-cost-cap-is")),
                _ => ("run-busy", tr_cx(cx, "inline-ai-finding-synonyms")),
            };
            panel = panel.child(self.menu_row(
                MenuRow {
                    id: "inlineAiSynonymsState".into(),
                    icon: icon_role,
                    label: text,
                    detail: SharedString::default(),
                    enabled: false,
                    arrow: false,
                },
                window,
                cx,
            ));
        }
        for (i, word) in state.words.iter().enumerate() {
            let w = word.clone();
            panel = panel.child(
                self.menu_row(
                    MenuRow {
                        id: SharedString::from(format!("inlineAiSynonym{i}")),
                        icon: "dictionary",
                        label: SharedString::from(word.clone()),
                        detail: SharedString::default(),
                        enabled: true,
                        arrow: false,
                    },
                    window,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.trigger(InlineAiMenuAction::Synonym(w.clone()), cx);
                })),
            );
        }
        let _ = roles;
        panel.into_any_element()
    }
}

fn menu_frame(id: &'static str, cx: &App) -> gpui::Stateful<gpui::Div> {
    let roles = active_theme(cx).roles;
    div()
        .id(id)
        .occlude()
        .min_w(px(200.0))
        .max_w(px(480.0))
        .py(px(4.0))
        .flex()
        .flex_col()
        .bg(colour_to_rgba(roles.panel()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .rounded(px(ThemeMetrics::POPUP_RADIUS))
        .shadow_md()
        .text_color(colour_to_rgba(roles.text()))
}

impl Render for InlineAiMenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.state.as_ref() else {
            return div().id("inlineAiMenuClosed").into_any_element();
        };
        let roles = active_theme(cx).roles;
        let items = build_inline_ai_menu(
            &self.controller,
            state.editor,
            state.line_count,
            state.synonym_word.as_deref(),
            cx,
        );
        let position = state.position;
        let synonyms_open = state.synonyms_open;
        let mut menu = menu_frame("inlineAiMenu", cx)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.close(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        for item in items {
            match item {
                InlineAiMenuItem::Separator => {
                    menu = menu.child(
                        div()
                            .h(px(1.0))
                            .my(px(4.0))
                            .bg(colour_to_rgba(roles.background())),
                    );
                }
                InlineAiMenuItem::Synonyms { id, label, enabled } => {
                    let mut holder = div().relative().child(
                        self.menu_row(
                            MenuRow {
                                id: SharedString::from(id),
                                icon: "dictionary",
                                label: SharedString::from(label),
                                detail: SharedString::default(),
                                enabled,
                                arrow: true,
                            },
                            window,
                            cx,
                        )
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered && enabled {
                                this.open_synonyms(cx);
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if enabled {
                                this.open_synonyms(cx);
                            }
                        })),
                    );
                    if synonyms_open {
                        let panel = self.render_synonyms(self.controller.synonyms(), window, cx);
                        holder = holder.child(
                            deferred(
                                anchored().child(div().ml(px(196.0)).mt(px(-4.0)).child(panel)),
                            )
                            .with_priority(4),
                        );
                    }
                    menu = menu.child(holder);
                }
                InlineAiMenuItem::Action {
                    id,
                    icon: icon_role,
                    label,
                    detail,
                    help,
                    enabled,
                    action,
                } => {
                    let mut row = self.menu_row(
                        MenuRow {
                            id: SharedString::from(id),
                            icon: icon_role,
                            label: SharedString::from(label),
                            detail: SharedString::from(detail),
                            enabled,
                            arrow: false,
                        },
                        window,
                        cx,
                    );
                    if !help.is_empty() {
                        row = row.tooltip(crate::widgets::tip(SharedString::from(help)));
                    }
                    if enabled {
                        row = row.on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger(action.clone(), cx);
                        }));
                    }
                    menu = menu.child(row);
                }
            }
        }
        let viewport = window.viewport_size();
        deferred(
            anchored().position(point(px(0.0), px(0.0))).child(
                div()
                    .id("inlineAiMenuBackdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close(cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| this.close(cx)),
                    )
                    .child(
                        anchored()
                            .position(position)
                            .snap_to_window_with_margin(px(4.0))
                            .child(menu),
                    ),
            ),
        )
        .with_priority(3)
        .into_any_element()
    }
}

struct MenuRow<'a> {
    id: SharedString,
    icon: &'a str,
    label: SharedString,
    detail: SharedString,
    enabled: bool,
    arrow: bool,
}

/// Finds where the inline AI menu opens in a window, or `None` to open it at the mouse.
pub type MenuAnchor = Arc<dyn Fn(&Window, &App) -> Option<Point<Pixels>>>;

/// Window-level host for the inline AI menu and box, and the entry point the AI commands, the
/// Grid and the line editor call. Render it once in each main window.
pub struct InlineAiLayer {
    controller: InlineAiController,
    menu: Entity<InlineAiMenuView>,
    inline_box: Entity<InlineAiBoxView>,
    menu_editor: bool,
    menu_field: Option<InlineTextField>,
    anchor: Option<MenuAnchor>,
    _subs: Vec<Subscription>,
}

pub struct InlineAiLayerHandle(pub Entity<InlineAiLayer>);

impl Global for InlineAiLayerHandle {}

impl InlineAiLayer {
    pub fn install(controller: InlineAiController, cx: &mut App) -> Entity<Self> {
        let layer = cx.new(|cx| Self::new(controller, cx));
        cx.set_global(InlineAiLayerHandle(layer.clone()));
        layer
    }

    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<InlineAiLayerHandle>().map(|h| h.0.clone())
    }

    fn new(controller: InlineAiController, cx: &mut Context<Self>) -> Self {
        let menu = cx.new(|cx| InlineAiMenuView::new(controller.clone(), cx));
        let inline_box = cx.new(|cx| InlineAiBoxView::new(controller.clone(), cx));
        let (tx, rx) = futures::channel::mpsc::unbounded::<()>();
        attach_inline_notify(
            &controller,
            Arc::new(move || {
                let _ = tx.unbounded_send(());
            }),
        );
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            let mut rx = rx;
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                let alive = this.update(cx, |layer, cx| {
                    layer.menu.update(cx, |_, cx| cx.notify());
                    layer.inline_box.update(cx, |_, cx| cx.notify());
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let subs = vec![cx.subscribe(&menu, |layer, _, e: &InlineAiMenuEvent, cx| {
            let editor = layer.menu_editor;
            let field = layer.menu_field.clone();
            match e {
                InlineAiMenuEvent::Chosen(request) => {
                    let request = request.clone();
                    layer.begin(request, editor, field, cx);
                }
                InlineAiMenuEvent::Repeat => layer.repeat(editor, field, cx),
                InlineAiMenuEvent::Settings => {
                    cx.defer(|cx| open_ai_settings(None, cx));
                }
                InlineAiMenuEvent::Synonym(_) | InlineAiMenuEvent::Closed => {}
            }
        })];
        Self {
            controller,
            menu,
            inline_box,
            menu_editor: false,
            menu_field: None,
            anchor: None,
            _subs: subs,
        }
    }

    pub fn controller(&self) -> &InlineAiController {
        &self.controller
    }

    pub fn has_last(&self) -> bool {
        self.controller.on() && self.controller.ready().any && self.controller.last().is_some()
    }

    /// Where `GLOBAL_AI_ACTIONS` opens the menu (the Grid's active row, or the line editor's AI
    /// button); without one it opens at the mouse.
    pub fn set_anchor(&mut self, anchor: MenuAnchor) {
        self.anchor = Some(anchor);
    }

    pub fn open_menu(
        &mut self,
        position: Point<Pixels>,
        editor: bool,
        line_count: usize,
        field: Option<InlineTextField>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_editor = editor;
        self.menu_field = field.clone();
        self.menu.update(cx, |m, cx| {
            m.open(position, editor, line_count, field, window, cx)
        });
        cx.notify();
    }

    pub fn open_menu_at_anchor(
        &mut self,
        line_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = self
            .anchor
            .as_ref()
            .and_then(|a| a(window, cx))
            .unwrap_or_else(|| window.mouse_position());
        self.open_menu(position, false, line_count, None, window, cx);
    }

    pub fn begin(
        &mut self,
        request: InlineBoxRequest,
        editor: bool,
        field: Option<InlineTextField>,
        cx: &mut Context<Self>,
    ) {
        self.inline_box
            .update(cx, |b, cx| b.begin(request, editor, field, cx));
        cx.notify();
    }

    pub fn repeat(&mut self, editor: bool, field: Option<InlineTextField>, cx: &mut Context<Self>) {
        let Some(last) = self.controller.last() else {
            return;
        };
        self.begin(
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("inlineAiLayer")
            .absolute()
            .top_0()
            .left_0()
            .size_0()
            .child(self.menu.clone())
            .child(self.inline_box.clone())
            .children(
                cx.try_global::<crate::restore_dialog::RestoreCheckpointHandle>()
                    .map(|h| h.0.clone()),
            )
    }
}
