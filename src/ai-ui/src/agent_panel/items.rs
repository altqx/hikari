use std::borrow::Cow;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FontWeight, KeyDownEvent, SharedString,
    Window, accesskit, div, prelude::*, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind, TextField, theme_icon, tinted_icon};
use hikari_shell::{
    CommandRegistry, LayoutDirection, LocaleDirectionExt as _, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFont, UiFontStyled};
use serde_json::Value;

use super::clear;
use super::component::{ComponentResult, progress_text};
use super::sub_agent::scope_text;
use super::threads::chip;
use super::timeline::{TimelineView, card, link_button, money_text, token_text};
use crate::direction::{flow_row, padded};
use crate::widgets::ScrollBox;
use crate::{tr_cx, tr_fmt_cx};

pub(super) const TAG_SOURCES: u32 = 0;
const TAG_TOOL: u32 = 1;
pub(super) const TAG_ROWS: u32 = 2;
pub(super) const TAG_LINES: u32 = 3;
pub(super) const TAG_FILES: u32 = 4;
const TAG_COMPACTION: u32 = 5;
const TAG_THOUGHT: u32 = 6;
const TAG_TOOL_GROUP: u32 = 7;
const TAG_SEARCH_ROW: u32 = 1000;

pub(super) const DIFF_ROWS_SHOWN: usize = 5;
pub(super) const CODE_LINES_SHOWN: usize = 12;

struct SearchLine {
    icon: &'static str,
    text: String,
    urls: Vec<String>,
}

pub(super) fn s<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or("")
}

pub(super) fn b(item: &Value, key: &str) -> bool {
    item.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(super) fn arr<'a>(item: &'a Value, key: &str) -> &'a [Value] {
    item.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn num(item: &Value, key: &str) -> f64 {
    item.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

pub(super) fn ask_id(item: &Value) -> u64 {
    item.get("ask").and_then(Value::as_u64).unwrap_or(0)
}

pub(super) fn args1(arg1: impl Into<String>) -> FluentArgs<'static> {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1.into());
    args
}

pub(super) fn args2(arg1: impl Into<String>, arg2: impl Into<String>) -> FluentArgs<'static> {
    let mut args = args1(arg1);
    args.set("arg2", arg2.into());
    args
}

pub(super) fn count(n: usize) -> FluentArgs<'static> {
    let mut args = FluentArgs::new();
    args.set("count", n as i64);
    args
}

pub(super) fn service_name(id: &str) -> String {
    match id {
        "brave" => "Brave Search",
        "tavily" => "Tavily",
        "exa" => "Exa",
        "firecrawl" => "Firecrawl",
        other => other,
    }
    .to_owned()
}

/// What a text keeps beside its buttons before they move to the next row.
const TEXT_BESIDE_BUTTONS: f32 = 120.0;

pub(super) fn card_title(icon: &str, text: SharedString, window: &Window, cx: &App) -> Div {
    flow_row(cx)
        .flex_1()
        .min_w(px(TEXT_BESIDE_BUTTONS))
        .items_center()
        .gap(px(8.0))
        .child(theme_icon(icon, 14.0, true, window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .child(text),
        )
}

const ABOUT_HEIGHT: f32 = 160.0;

/// The question before a Git operation, as a Fluent id.
pub fn git_question(operation: &str) -> Option<&'static str> {
    Some(match operation {
        "vcs.stage" => "agent-git-stage",
        "vcs.unstage" => "agent-git-unstage",
        "vcs.discard" => "agent-git-discard",
        "vcs.commit" => "agent-git-commit",
        "vcs.branch_create" => "agent-git-branch",
        "vcs.switch" => "agent-git-switch",
        "vcs.stash_push" => "agent-git-stash",
        "vcs.stash_apply" => "agent-git-stash-apply",
        "vcs.fetch" => "agent-git-fetch",
        "vcs.pull" => "agent-git-pull",
        "vcs.push" => "agent-git-push",
        "hosts.pull_request_create" => "agent-git-pull-request",
        "vcs.branch_delete" => "agent-git-branch-delete",
        "vcs.stash_drop" => "agent-git-stash-drop",
        "vcs.clone" => "agent-git-clone",
        "vcs.merge_resolve" => "agent-git-merge-resolve",
        "hosts.comment" => "agent-git-comment",
        "hosts.review_submit" => "agent-git-review",
        "hosts.thread_resolve" => "agent-git-thread",
        "hosts.merge" => "agent-git-merge",
        "hosts.checks_rerun" => "agent-git-checks",
        _ => return None,
    })
}

/// What a row of a Git question is called, as a Fluent id.
pub fn about_name(what: &str) -> Option<&'static str> {
    Some(match what {
        "repository" => "agent-git-about-repository",
        "branch" => "agent-git-about-branch",
        "new_branch" => "agent-git-about-new-branch",
        "message" => "agent-git-about-message",
        "replaces" => "agent-git-about-replaces",
        "files" => "agent-git-about-files",
        "loses" => "agent-git-about-loses",
        "resolves" => "agent-git-about-resolves",
        "resolves_one_side" => "agent-git-about-resolves-one-side",
        "rebases_onto" => "agent-git-about-rebases-onto",
        "from" => "agent-git-about-from",
        "to" => "agent-git-about-to",
        "address" => "agent-git-about-address",
        "already_on" => "agent-git-about-already-on",
        "to_trash" => "agent-git-about-to-trash",
        "trusted" => "agent-git-about-trusted",
        "draft_target" => "agent-git-about-draft-target",
        "stash" => "agent-git-about-stash",
        "target" => "agent-git-about-target",
        "title" => "agent-git-about-title",
        "text" => "agent-git-about-text",
        "last_commit" => "agent-git-about-last-commit",
        "takes_yours" => "agent-git-about-takes-yours",
        "takes_theirs" => "agent-git-about-takes-theirs",
        "takes_own_text" => "agent-git-about-takes-own-text",
        "comments_on" => "agent-git-about-comments-on",
        "approves" => "agent-git-about-approves",
        "requests_changes_in" => "agent-git-about-requests-changes-in",
        "resolves_thread_in" => "agent-git-about-resolves-thread-in",
        "reopens_thread_in" => "agent-git-about-reopens-thread-in",
        "merges" => "agent-git-about-merges",
        "squashes" => "agent-git-about-squashes",
        "rebases" => "agent-git-about-rebases",
        "runs_again" => "agent-git-about-runs-again",
        "place" => "agent-git-about-place",
        "thread" => "agent-git-about-thread",
        _ => return None,
    })
}

pub(super) fn wrap_label(text: impl Into<SharedString>, ink: Colour) -> Div {
    div()
        .w_full()
        .text_color(colour_to_rgba(ink))
        .child(text.into())
}

pub(super) fn buttons_row(cx: &App) -> Div {
    flow_row(cx).w_full().flex_wrap().gap(px(6.0))
}

pub(super) fn diff_rows_view(
    controller: AgentController,
    index: usize,
    rows: &[Value],
    document: Option<u64>,
    all: bool,
    cx: &App,
) -> Div {
    let roles = active_theme(cx).roles;
    let muted = colour_to_rgba(roles.muted());
    let mut list = div().w_full().flex().flex_col().gap(px(2.0));
    let shown = if all {
        rows.len()
    } else {
        rows.len().min(DIFF_ROWS_SHOWN)
    };
    for (row, change) in rows.iter().take(shown).enumerate() {
        let line = change.get("line").and_then(Value::as_u64);
        let target = document.zip(line);
        let note = match s(change, "change") {
            "deleted" => tr_cx(cx, "agent-deleted"),
            "moved" => tr_cx(cx, "agent-moved"),
            "inserted" => tr_cx(cx, "agent-inserted"),
            "other" => SharedString::from(s(change, "what").to_owned()),
            _ if !s(change, "fields").is_empty() => {
                tr_fmt_cx(cx, "agent-changes", &args1(s(change, "fields")))
            }
            _ => SharedString::default(),
        };
        let number = change
            .get("row")
            .and_then(Value::as_i64)
            .map(|r| format!("#{r}"))
            .unwrap_or_default();
        let focus = colour_to_rgba(roles.focus());
        let controller = controller.clone();
        list = list.child(
            flow_row(cx)
                .id(ElementId::NamedInteger(
                    format!("agentDiffRow_{index}").into(),
                    row as u64,
                ))
                .w_full()
                .p(px(4.0))
                .items_start()
                .gap(px(6.0))
                .bg(colour_to_rgba(roles.field()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .when(target.is_some(), |d| {
                    d.cursor_pointer().hover(move |s| s.border_color(focus))
                })
                .child(
                    div()
                        .flex_none()
                        .w(px(34.0))
                        .text_color(muted)
                        .child(SharedString::from(number)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .when(!s(change, "before").is_empty(), |d| {
                            d.child(
                                div()
                                    .line_through()
                                    .text_color(colour_to_rgba(roles.danger()))
                                    .child(SharedString::from(s(change, "before").to_owned())),
                            )
                        })
                        .when(!s(change, "after").is_empty(), |d| {
                            d.child(
                                div()
                                    .text_color(colour_to_rgba(roles.success()))
                                    .child(SharedString::from(s(change, "after").to_owned())),
                            )
                        })
                        .when(!note.is_empty(), |d| {
                            d.child(div().text_color(muted).child(note))
                        }),
                )
                .when_some(target, |d, (document, line)| {
                    d.on_click(move |_: &ClickEvent, _, _| {
                        controller.select_line(document, line);
                    })
                }),
        );
    }
    list
}

pub(super) fn code_box_view(lines: &[&str], all: bool, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    let family = UiFont::mono_family(cx);
    let shown = if all {
        lines.len()
    } else {
        lines.len().min(CODE_LINES_SHOWN)
    };
    let mut column = div().w_full().flex().flex_col();
    for (n, line) in lines.iter().take(shown).enumerate() {
        column = column.child(
            flow_row(cx)
                .w_full()
                .gap(px(8.0))
                .child(
                    flow_row(cx)
                        .flex_none()
                        .w(px(24.0))
                        .justify_end()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from((n + 1).to_string())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_left()
                        .child(SharedString::from((*line).to_owned())),
                ),
        );
    }
    div()
        .w_full()
        .p(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.field()))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .font_family(family)
        .type_role(TypeRole::SMALL, cx)
        .child(column)
}

pub(super) fn about_rows_view(index: usize, item: &Value, cx: &App) -> Vec<Div> {
    let roles = active_theme(cx).roles;
    arr(item, "about")
        .iter()
        .enumerate()
        .filter_map(|(row, about)| {
            let name = about_name(s(about, "what"))?;
            let text = s(about, "text").to_owned();
            let box_id = ElementId::Name(format!("agentAbout-{index}-{row}").into());
            let shown = ScrollBox {
                id: box_id,
                max_height: ABOUT_HEIGHT,
                content: wrap_label(text, roles.text()).into_any_element(),
            };
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        wrap_label(tr_cx(cx, name), roles.muted()).type_role(TypeRole::SMALL, cx),
                    )
                    .child(shown),
            )
        })
        .collect()
}

pub(super) fn setting_label_of(setting: &str, cx: &App) -> String {
    hikari_settings::catalogue_label(setting, &|id| Cow::Owned(tr_cx(cx, id).to_string()))
}

pub(super) fn setting_title_of(item: &Value, cx: &App) -> String {
    let name = setting_label_of(s(item, "setting"), cx);
    if name.is_empty() {
        return tr_cx(cx, "agent-change-a-setting").to_string();
    }
    match s(item, "value") {
        "true" => tr_fmt_cx(cx, "agent-turn-on", &args1(name)).to_string(),
        "false" => tr_fmt_cx(cx, "agent-turn-off", &args1(name)).to_string(),
        value => tr_fmt_cx(cx, "agent-set-to", &args2(name, value)).to_string(),
    }
}

pub(super) fn ask_title_of(item: &Value, cx: &App) -> String {
    if item.get("fromChild").is_some() {
        return tr_fmt_cx(cx, "agent-asks-you", &args1(s(item, "fromChild"))).to_string();
    }
    match s(item, "area") {
        "setting" => setting_title_of(item, cx),
        "subtitles" => tr_cx(cx, "agent-change-the-subtitles").to_string(),
        "plugin" => tr_cx(cx, "agent-use-a-plugin").to_string(),
        "mcp" => tr_fmt_cx(cx, "agent-use", &args1(s(item, "tool"))).to_string(),
        _ => match git_question(s(item, "operation")) {
            Some(question) => tr_cx(cx, question).to_string(),
            None => tr_cx(cx, "agent-allow-this-action").to_string(),
        },
    }
}

pub(super) fn ask_summary_of(item: &Value, cx: &App) -> String {
    let rows = arr(item, "rows");
    if rows.len() == 1 && s(&rows[0], "change") == "edited" && rows[0].get("after").is_some() {
        let after = s(&rows[0], "after");
        return match rows[0].get("row").and_then(Value::as_i64) {
            Some(row) => tr_fmt_cx(cx, "agent-change-line-to", &args2(row.to_string(), after)),
            None => tr_fmt_cx(cx, "agent-change-a-line-to", &args1(after)),
        }
        .to_string();
    }
    if !rows.is_empty() {
        let mut text = tr_fmt_cx(cx, "agent-change-line-s", &count(rows.len())).to_string();
        if !s(item, "title").is_empty() {
            text.push_str(" · ");
            text.push_str(s(item, "title"));
        }
        return text;
    }
    if s(item, "area") == "setting" || !arr(item, "about").is_empty() {
        return String::new();
    }
    s(item, "summary").to_owned()
}

pub(super) fn install_trust_of(item: &Value, cx: &App) -> String {
    let key_id = s(item, "keyId");
    let pinned = s(item, "pinnedKeyId");
    if b(item, "needsRetrust") && !key_id.is_empty() {
        return tr_fmt_cx(
            cx,
            "agent-the-signing-key-changed-the",
            &args2(pinned, key_id),
        )
        .to_string();
    }
    if b(item, "needsRetrust") {
        return tr_fmt_cx(cx, "agent-this-package-isn-t-signed", &args1(pinned)).to_string();
    }
    if !key_id.is_empty() {
        return tr_fmt_cx(cx, "agent-unverified-source-signed-by-key", &args1(key_id)).to_string();
    }
    tr_cx(cx, "agent-unverified-the-package-isn-t").to_string()
}

fn mono_box(text: String, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .w_full()
        .p(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(colour_to_rgba(roles.field()))
        .font_family(UiFont::mono_family(cx))
        .type_role(TypeRole::SMALL, cx)
        .line_clamp(6)
        .text_left()
        .child(text)
}

impl TimelineView {
    fn expanded_has(&self, index: usize, tag: u32) -> bool {
        self.expanded.contains(&(index, tag))
    }

    fn toggle_expanded(&mut self, index: usize, tag: u32, cx: &mut Context<Self>) {
        self.timeline_unfolds = true;
        if !self.expanded.remove(&(index, tag)) {
            self.expanded.insert((index, tag));
        }
        cx.notify();
    }

    fn answer_button(
        &self,
        id: impl Into<ElementId>,
        label: SharedString,
        highlighted: bool,
        ask: u64,
        answer: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        let kind = if highlighted {
            ButtonKind::Highlighted
        } else {
            ButtonKind::Normal
        };
        Button::new(id, label).kind(kind).on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                this.controller.answer(ask, answer, "");
                if this.replying.take().is_some() {
                    this.focus_composer(window, cx);
                }
                cx.notify();
            },
        ))
    }

    fn tell_button(&self, id: &'static str, ask: u64, cx: &mut Context<Self>) -> Button {
        Button::new(id, tr_cx(cx, "agent-tell-the-agent-instead"))
            .flat()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.replying = Some(ask);
                clear(&this.reply, window, cx);
                this.reply.update(cx, |reply, cx| reply.focus(window, cx));
                cx.notify();
            }))
    }

    fn reply_row(
        &self,
        ask: u64,
        action_label: SharedString,
        answer: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        flow_row(cx)
            .w_full()
            .items_center()
            .gap(px(6.0))
            .child(
                div().flex_1().min_w(px(80.0)).child(
                    TextField::new("agentReplyField", &self.reply)
                        .aria_label(tr_cx(cx, "agent-what-should-it-do-instead")),
                ),
            )
            .child(
                Button::new(("agentReplySend", ask as usize), action_label).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.send_reply(ask, answer, window, cx);
                    },
                )),
            )
    }

    pub(super) fn reply_answer_for(&self, ask: u64) -> &'static str {
        let items = self.items();
        let kind = items
            .iter()
            .find(|item| ask_id(item) == ask)
            .map(|item| s(item, "kind").to_owned())
            .unwrap_or_default();
        match kind.as_str() {
            "proposal" => "decline",
            _ => "deny",
        }
    }

    fn diff_rows(
        &self,
        index: usize,
        rows: &[Value],
        document: Option<u64>,
        all: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let mut list = div().w_full().flex().flex_col().gap(px(2.0));
        let shown = if all {
            rows.len()
        } else {
            rows.len().min(DIFF_ROWS_SHOWN)
        };
        for (row, change) in rows.iter().take(shown).enumerate() {
            let line = change.get("line").and_then(Value::as_u64);
            let target = document.zip(line);
            let note = match s(change, "change") {
                "deleted" => tr_cx(cx, "agent-deleted"),
                "moved" => tr_cx(cx, "agent-moved"),
                "inserted" => tr_cx(cx, "agent-inserted"),
                "other" => SharedString::from(s(change, "what").to_owned()),
                _ if !s(change, "fields").is_empty() => {
                    tr_fmt_cx(cx, "agent-changes", &args1(s(change, "fields")))
                }
                _ => SharedString::default(),
            };
            let number = change
                .get("row")
                .and_then(Value::as_i64)
                .map(|r| format!("#{r}"))
                .unwrap_or_default();
            let focus = colour_to_rgba(roles.focus());
            list = list.child(
                flow_row(cx)
                    .id(ElementId::NamedInteger(
                        format!("agentDiffRow_{index}").into(),
                        row as u64,
                    ))
                    .w_full()
                    .p(px(4.0))
                    .items_start()
                    .gap(px(6.0))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .when(target.is_some(), |d| {
                        d.cursor_pointer().hover(move |s| s.border_color(focus))
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(px(34.0))
                            .text_color(muted)
                            .child(SharedString::from(number)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .when(!s(change, "before").is_empty(), |d| {
                                d.child(
                                    div()
                                        .line_through()
                                        .text_color(colour_to_rgba(roles.danger()))
                                        .child(SharedString::from(s(change, "before").to_owned())),
                                )
                            })
                            .when(!s(change, "after").is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(colour_to_rgba(roles.success()))
                                        .child(SharedString::from(s(change, "after").to_owned())),
                                )
                            })
                            .when(!note.is_empty(), |d| {
                                d.child(div().text_color(muted).child(note))
                            }),
                    )
                    .when_some(target, |d, (document, line)| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.controller.select_line(document, line);
                        }))
                    }),
            );
        }
        list
    }

    fn show_all_link(
        &self,
        id: impl Into<ElementId>,
        label: SharedString,
        index: usize,
        tag: u32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        flow_row(cx).child(link_button(id, "chevron-down", label, window, cx).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.timeline_unfolds = true;
                this.expanded.insert((index, tag));
                cx.notify();
            }),
        ))
    }

    fn code_box(&self, lines: &[&str], all: bool, cx: &App) -> Div {
        let roles = active_theme(cx).roles;
        let family = UiFont::mono_family(cx);
        let shown = if all {
            lines.len()
        } else {
            lines.len().min(CODE_LINES_SHOWN)
        };
        let mut column = div().w_full().flex().flex_col();
        for (n, line) in lines.iter().take(shown).enumerate() {
            column = column.child(
                flow_row(cx)
                    .w_full()
                    .gap(px(8.0))
                    .child(
                        flow_row(cx)
                            .flex_none()
                            .w(px(24.0))
                            .justify_end()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from((n + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_left()
                            .child(SharedString::from((*line).to_owned())),
                    ),
            );
        }
        div()
            .w_full()
            .p(px(4.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .font_family(family)
            .type_role(TypeRole::SMALL, cx)
            .child(column)
    }

    fn search_row(
        &self,
        index: usize,
        row: usize,
        line: SearchLine,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let SearchLine { icon, text, urls } = line;
        let roles = active_theme(cx).roles;
        let tag = TAG_SEARCH_ROW + row as u32;
        let open = self.expanded_has(index, tag);
        let has_urls = !urls.is_empty();
        let raised = colour_to_rgba(roles.raised());
        let mut column = div().w_full().flex().flex_col().gap(px(2.0)).child(
            flow_row(cx)
                .id(ElementId::NamedInteger(
                    format!("agentSearchRow_{index}").into(),
                    row as u64,
                ))
                .w_full()
                .p(px(2.0))
                .items_center()
                .gap(px(6.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .when(has_urls, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(raised))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_expanded(index, tag, cx);
                        }))
                })
                .child(theme_icon(icon, 14.0, true, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(SharedString::from(text)),
                )
                .when(has_urls, |d| {
                    d.child(theme_icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.0,
                        true,
                        window,
                        cx,
                    ))
                }),
        );
        if open {
            for (n, url) in urls.into_iter().enumerate() {
                let target = url.clone();
                column = column.child(
                    padded(flow_row(cx), 20.0, 0.0, cx).child(
                        link_button(
                            ElementId::NamedInteger(
                                format!("agentSearchUrl_{index}_{row}").into(),
                                n as u64,
                            ),
                            "open-link",
                            SharedString::from(url),
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, _| {
                                this.controller.open_link(&target);
                            },
                        )),
                    ),
                );
            }
        }
        column.into_any_element()
    }

    pub(super) fn render_search_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut column = div().w_full().flex().flex_col().gap(px(2.0));
        for (row, search) in arr(item, "searches").iter().enumerate() {
            let read = s(search, "kind") == "read";
            let text = if read {
                tr_fmt_cx(
                    cx,
                    "agent-read",
                    &args1(self.controller.site_of(s(search, "url"))),
                )
                .to_string()
            } else {
                let mut text = tr_cx(
                    cx,
                    if s(item, "by") == "google" {
                        "agent-searched-with-google"
                    } else {
                        "agent-searched-the-web"
                    },
                )
                .to_string();
                if !s(search, "query").is_empty() {
                    text.push_str(" · ");
                    text.push_str(s(search, "query"));
                }
                text
            };
            let mut urls: Vec<String> = arr(search, "urls")
                .iter()
                .filter_map(|u| u.as_str().map(str::to_owned))
                .collect();
            if urls.is_empty() && !s(search, "url").is_empty() {
                urls.push(s(search, "url").to_owned());
            }
            let line = SearchLine {
                icon: if read { "web-page-read" } else { "web-search" },
                text,
                urls,
            };
            column = column.child(self.search_row(index, row, line, window, cx));
        }
        column.into_any_element()
    }

    pub(super) fn render_thought_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let rtl = program_direction(cx) == LayoutDirection::Rtl;
        let open = self.expanded_has(index, TAG_THOUGHT);
        let text = s(item, "text");
        let duration_ms = item
            .get("durationMs")
            .or_else(|| item.get("duration_ms"))
            .and_then(Value::as_i64)
            .filter(|&ms| ms > 0);
        let label = match duration_ms {
            Some(ms) if ms >= 1000 => {
                let secs = format!("{:.1}", ms as f64 / 1000.0);
                let dur = tr_fmt_cx(cx, "agent-thought-seconds", &args1(secs));
                tr_fmt_cx(cx, "agent-thought-for", &args1(dur.to_string()))
            }
            Some(ms) => {
                let dur = tr_fmt_cx(cx, "agent-thought-ms", &args1(ms.to_string()));
                tr_fmt_cx(cx, "agent-thought-for", &args1(dur.to_string()))
            }
            None => tr_cx(cx, "agent-thought"),
        };
        let chevron = if open {
            "chevron-down"
        } else if rtl {
            "chevron-left"
        } else {
            "chevron-right"
        };
        let raised = colour_to_rgba(roles.raised());
        let line = colour_to_rgba(roles.line());
        div()
            .id(("agentThought", index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                flow_row(cx)
                    .id(("agentThoughtToggle", index))
                    .role(accesskit::Role::Button)
                    .aria_label(tr_cx(cx, "agent-toggle-thinking"))
                    .tab_index(0)
                    .w_full()
                    .p(px(3.0))
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.toggle_expanded(index, TAG_THOUGHT, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_expanded(index, TAG_THOUGHT, cx);
                    }))
                    .child(theme_icon(chevron, 12.0, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(label),
                    ),
            )
            .when(open && !text.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .px(px(10.0))
                        .py(px(6.0))
                        .when(!rtl, |d| d.border_l_2())
                        .when(rtl, |d| d.border_r_2())
                        .border_color(line)
                        .bg(raised)
                        .rounded(px(ThemeMetrics::RADIUS))
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.muted()))
                        .text_align_for(program_direction(cx))
                        .child(SharedString::from(text.to_owned())),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_tool_group_item(
        &self,
        first_index: usize,
        indices: &[usize],
        items: &[Value],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let rtl = program_direction(cx) == LayoutDirection::Rtl;
        let open = self.expanded_has(first_index, TAG_TOOL_GROUP);
        let any_running = indices
            .iter()
            .filter_map(|&idx| items.get(idx))
            .any(|item| s(item, "status") == "running");
        let label = tr_fmt_cx(
            cx,
            if any_running {
                "agent-inspecting-items"
            } else {
                "agent-inspected-items"
            },
            &count(indices.len()),
        );
        let mut names: Vec<&str> = Vec::new();
        for &idx in indices {
            if let Some(item) = items.get(idx) {
                let name = s(item, "tool");
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                    if names.len() == 3 {
                        break;
                    }
                }
            }
        }
        let summary = if names.is_empty() {
            label.to_string()
        } else {
            format!("{label} · {}", names.join(", "))
        };
        let chevron = if open {
            "chevron-down"
        } else if rtl {
            "chevron-left"
        } else {
            "chevron-right"
        };
        let raised = colour_to_rgba(roles.raised());
        let line = colour_to_rgba(roles.line());

        let mut container = div()
            .id(("agentToolGroup", first_index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                flow_row(cx)
                    .id(("agentToolGroupToggle", first_index))
                    .role(accesskit::Role::Button)
                    .aria_label(tr_cx(cx, "agent-toggle-tool-group"))
                    .tab_index(0)
                    .w_full()
                    .p(px(3.0))
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.toggle_expanded(first_index, TAG_TOOL_GROUP, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_expanded(first_index, TAG_TOOL_GROUP, cx);
                    }))
                    .child(theme_icon(
                        if any_running { "run-busy" } else { "search" },
                        14.0,
                        true,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(summary)),
                    )
                    .child(theme_icon(chevron, 12.0, true, window, cx)),
            );

        if open {
            let mut details = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .when(!rtl, |d| d.pl(px(12.0)).border_l_1())
                .when(rtl, |d| d.pr(px(12.0)).border_r_1())
                .border_color(line);
            for &idx in indices {
                if let Some(item) = items.get(idx) {
                    details = details.child(self.render_tool_item(idx, item, window, cx));
                }
            }
            container = container.child(details);
        }
        container.into_any_element()
    }

    pub(super) fn render_tool_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let status = s(item, "status");
        let failed = status == "failed";
        let busy = status == "running";
        let tool = s(item, "tool");
        let page_read = tool == "web_fetch";
        let web = (tool == "web_search" || page_read) && !failed;
        let input = item.get("input").cloned().unwrap_or(Value::Null);
        if web {
            let text = if page_read {
                let url = input.get("url").and_then(Value::as_str).unwrap_or("");
                tr_fmt_cx(cx, "agent-read", &args1(self.controller.site_of(url))).to_string()
            } else {
                let mut text = tr_fmt_cx(
                    cx,
                    "agent-searched-with",
                    &args1(service_name(s(item, "service"))),
                )
                .to_string();
                if let Some(query) = input.get("query").and_then(Value::as_str)
                    && !query.is_empty()
                {
                    text.push_str(" · ");
                    text.push_str(query);
                }
                text
            };
            let urls = arr(item, "urls")
                .iter()
                .filter_map(|u| u.as_str().map(str::to_owned))
                .collect();
            let icon = if busy {
                "run-busy"
            } else if page_read {
                "web-page-read"
            } else {
                "web-search"
            };
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(self.search_row(index, 0, SearchLine { icon, text, urls }, window, cx))
                .into_any_element();
        }
        let open = self.expanded_has(index, TAG_TOOL);
        let icon = if failed {
            "notice-error"
        } else if busy {
            "run-busy"
        } else if b(item, "read") {
            "search"
        } else {
            "run-applied"
        };
        let raised = colour_to_rgba(roles.raised());
        let input_text = if input.is_null() {
            "{}".to_owned()
        } else {
            input.to_string()
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                flow_row(cx)
                    .id(("agentTool", index))
                    .w_full()
                    .p(px(2.0))
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(raised))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_expanded(index, TAG_TOOL, cx);
                    }))
                    .child(theme_icon(icon, 14.0, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(colour_to_rgba(if failed {
                                roles.danger()
                            } else {
                                roles.muted()
                            }))
                            .child(SharedString::from(tool.to_owned())),
                    )
                    .child(theme_icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.0,
                        true,
                        window,
                        cx,
                    )),
            )
            .when(open, |d| d.child(mono_box(input_text, cx)))
            .when(open && !s(item, "output").is_empty(), |d| {
                d.child(mono_box(s(item, "output").to_owned(), cx))
            })
            .into_any_element()
    }

    pub(super) fn render_plan_item(
        &self,
        index: usize,
        item: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let mut plan = card(("agentPlan", index), roles.line(), cx).child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr_cx(cx, "agent-plan")),
        );
        for entry in arr(item, "entries") {
            let status = s(entry, "status");
            let mark = match status {
                "completed" => "☑  ",
                "in_progress" => "▶  ",
                _ => "☐  ",
            };
            plan = plan.child(
                div()
                    .w_full()
                    .when(status == "completed", |d| {
                        d.line_through().text_color(colour_to_rgba(roles.muted()))
                    })
                    .when(status == "in_progress", |d| {
                        d.font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(SharedString::from(format!("{mark}{}", s(entry, "content")))),
            );
        }
        plan.into_any_element()
    }

    pub(super) fn render_proposal_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let status = s(item, "status");
        let open = status == "open";
        let stale = status == "stale";
        let rows = arr(item, "rows");
        let ask = ask_id(item);
        let edge = if stale {
            roles.warning()
        } else if open {
            roles.accent()
        } else {
            roles.disabled()
        };
        let mut spoken = args1(s(item, "name"));
        spoken.set("count", rows.len() as i64);
        let mut proposal = card(("agentProposal", index), edge, cx)
            .role(accesskit::Role::Group)
            .aria_label(tr_fmt_cx(cx, "agent-proposal-lines", &spoken));
        if !open && !stale {
            let key = match status {
                "retried" => "agent-sent-back-to-the-agent",
                "declined" => "agent-declined-nothing-changed",
                _ => "agent-not-applied-nothing-changed",
            };
            return proposal
                .child(
                    flow_row(cx)
                        .w_full()
                        .items_start()
                        .gap(px(6.0))
                        .child(tinted_icon(
                            "run-cancelled",
                            14.0,
                            roles.muted(),
                            roles.muted(),
                            window,
                            cx,
                        ))
                        .child(wrap_label(
                            tr_fmt_cx(cx, key, &args1(s(item, "name"))),
                            roles.muted(),
                        )),
                )
                .into_any_element();
        }
        let mut title = if item.get("fromChild").is_some() {
            tr_fmt_cx(
                cx,
                "agent-proposes",
                &args2(s(item, "fromChild"), s(item, "name")),
            )
            .to_string()
        } else {
            tr_fmt_cx(cx, "agent-proposed", &args1(s(item, "name"))).to_string()
        };
        if !s(item, "title").is_empty() {
            title.push_str(" · ");
            title.push_str(s(item, "title"));
        }
        let chip_view = if stale {
            chip(tr_cx(cx, "agent-out-of-date"), roles.warning())
        } else {
            chip(
                tr_fmt_cx(cx, "agent-lines", &count(rows.len())),
                roles.muted(),
            )
        };
        let all = self.expanded_has(index, TAG_ROWS);
        let document = item.get("document").and_then(Value::as_u64);
        proposal = proposal
            .child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(card_title(
                        if stale { "notice-warning" } else { "edit" },
                        SharedString::from(title),
                        window,
                        cx,
                    ))
                    .child(chip_view),
            )
            .child(self.diff_rows(index, rows, document, all, cx));
        if !all && rows.len() > DIFF_ROWS_SHOWN {
            proposal = proposal.child(self.show_all_link(
                ("agentProposalAll", index),
                tr_fmt_cx(cx, "agent-show-all-lines", &count(rows.len())),
                index,
                TAG_ROWS,
                window,
                cx,
            ));
        }
        proposal = proposal.child(wrap_label(
            tr_cx(
                cx,
                if stale {
                    "agent-the-subtitles-changed-after-the"
                } else {
                    "agent-click-a-row-to-select"
                },
            ),
            if stale {
                roles.warning()
            } else {
                roles.muted()
            },
        ));
        if self.replying == Some(ask) {
            proposal =
                proposal.child(self.reply_row(ask, tr_cx(cx, "agent-decline"), "decline", cx));
        } else {
            let mut buttons = buttons_row(cx);
            buttons = buttons.child(if open {
                self.answer_button(
                    ("agentProposalApply", index),
                    tr_cx(cx, "agent-apply"),
                    true,
                    ask,
                    "apply",
                    cx,
                )
            } else {
                Button::new(("agentProposalApply", index), tr_cx(cx, "agent-apply")).disabled(true)
            });
            if stale {
                buttons = buttons.child(self.answer_button(
                    ("agentProposalAskAgain", index),
                    tr_cx(cx, "agent-ask-again"),
                    true,
                    ask,
                    "askAgain",
                    cx,
                ));
            }
            buttons = buttons.child(self.answer_button(
                ("agentProposalDecline", index),
                tr_cx(cx, "agent-decline"),
                false,
                ask,
                "decline",
                cx,
            ));
            if open {
                buttons = buttons.child(self.tell_button("agentProposalTell", ask, cx));
            }
            proposal = proposal.child(buttons);
        }
        proposal.into_any_element()
    }

    fn ask_title(&self, item: &Value, cx: &App) -> String {
        if item.get("fromChild").is_some() {
            return tr_fmt_cx(cx, "agent-asks-you", &args1(s(item, "fromChild"))).to_string();
        }
        match s(item, "area") {
            "setting" => self.setting_title(item, cx),
            "subtitles" => tr_cx(cx, "agent-change-the-subtitles").to_string(),
            "plugin" => tr_cx(cx, "agent-use-a-plugin").to_string(),
            "mcp" => tr_fmt_cx(cx, "agent-use", &args1(s(item, "tool"))).to_string(),
            _ => match git_question(s(item, "operation")) {
                Some(question) => tr_cx(cx, question).to_string(),
                None => tr_cx(cx, "agent-allow-this-action").to_string(),
            },
        }
    }

    /// What a Git change is about, each under its name. Long texts scroll.
    fn about_rows(&self, index: usize, item: &Value, cx: &App) -> Vec<Div> {
        let roles = active_theme(cx).roles;
        let rows = arr(item, "about").iter().enumerate();
        let rows = rows.filter_map(|(row, about)| {
            let name = about_name(s(about, "what"))?;
            let text = s(about, "text").to_owned();
            let box_id = ElementId::Name(format!("agentAbout-{index}-{row}").into());
            let shown = ScrollBox {
                id: box_id,
                max_height: ABOUT_HEIGHT,
                content: wrap_label(text, roles.text()).into_any_element(),
            };
            Some(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        wrap_label(tr_cx(cx, name), roles.muted()).type_role(TypeRole::SMALL, cx),
                    )
                    .child(shown),
            )
        });
        rows.collect()
    }

    fn setting_label(&self, setting: &str, cx: &App) -> String {
        hikari_settings::catalogue_label(setting, &|id| Cow::Owned(tr_cx(cx, id).to_string()))
    }

    fn setting_title(&self, item: &Value, cx: &App) -> String {
        let name = self.setting_label(s(item, "setting"), cx);
        if name.is_empty() {
            return tr_cx(cx, "agent-change-a-setting").to_string();
        }
        match s(item, "value") {
            "true" => tr_fmt_cx(cx, "agent-turn-on", &args1(name)).to_string(),
            "false" => tr_fmt_cx(cx, "agent-turn-off", &args1(name)).to_string(),
            value => tr_fmt_cx(cx, "agent-set-to", &args2(name, value)).to_string(),
        }
    }

    fn ask_summary(&self, item: &Value, cx: &App) -> String {
        let rows = arr(item, "rows");
        if rows.len() == 1 && s(&rows[0], "change") == "edited" && rows[0].get("after").is_some() {
            let after = s(&rows[0], "after");
            return match rows[0].get("row").and_then(Value::as_i64) {
                Some(row) => tr_fmt_cx(cx, "agent-change-line-to", &args2(row.to_string(), after)),
                None => tr_fmt_cx(cx, "agent-change-a-line-to", &args1(after)),
            }
            .to_string();
        }
        if !rows.is_empty() {
            let mut text = tr_fmt_cx(cx, "agent-change-line-s", &count(rows.len())).to_string();
            if !s(item, "title").is_empty() {
                text.push_str(" · ");
                text.push_str(s(item, "title"));
            }
            return text;
        }
        if s(item, "area") == "setting" || !arr(item, "about").is_empty() {
            return String::new();
        }
        s(item, "summary").to_owned()
    }

    pub(super) fn render_ask_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let open = s(item, "status") == "open";
        let always = s(item, "type") == "always";
        let from_child = item.get("fromChild").is_some();
        let rows = arr(item, "rows");
        let ask = ask_id(item);
        let mut card_view = card(
            ("agentAsk", index),
            if always {
                roles.danger()
            } else {
                roles.warning()
            },
            cx,
        );
        let chip_view = (always || from_child).then(|| {
            let key = if !from_child {
                "agent-asks-in-every-mode"
            } else if always {
                "agent-sub-agent-asks-in-every"
            } else {
                "agent-sub-agent-c2b47f19"
            };
            chip(
                tr_cx(cx, key),
                if always {
                    roles.danger()
                } else {
                    roles.muted()
                },
            )
        });
        card_view = card_view.child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(card_title(
                    if always {
                        "notice-error"
                    } else {
                        "notice-warning"
                    },
                    SharedString::from(self.ask_title(item, cx)),
                    window,
                    cx,
                ))
                .children(chip_view),
        );
        let summary = self.ask_summary(item, cx);
        if !summary.is_empty() {
            card_view = card_view.child(wrap_label(summary, roles.text()));
        }
        card_view = card_view.children(self.about_rows(index, item, cx));
        if s(item, "area") == "setting" && self.setting_label(s(item, "setting"), cx).is_empty() {
            card_view = card_view.child(
                wrap_label(
                    format!("{} → {}", s(item, "setting"), s(item, "value")),
                    roles.muted(),
                )
                .font_family(UiFont::mono_family(cx))
                .type_role(TypeRole::SMALL, cx),
            );
        }
        if open && rows.len() > 1 {
            let document = item.get("document").and_then(Value::as_u64);
            card_view = card_view.child(self.diff_rows(index, rows, document, false, cx));
        }
        if from_child && open {
            card_view = card_view.child(wrap_label(
                tr_cx(cx, "agent-only-you-can-answer-the"),
                roles.muted(),
            ));
        }
        let reason = s(item, "reason");
        if !reason.is_empty() {
            let text = if s(item, "type") == "judge" {
                tr_fmt_cx(cx, "agent-why", &args1(reason)).to_string()
            } else {
                reason.to_owned()
            };
            card_view = card_view.child(wrap_label(text, roles.text()));
        }
        if open {
            let details_open = self.details_expanded(ask);
            let details = format!("{}\n{}", s(item, "operation"), s(item, "params"));
            card_view = card_view.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        flow_row(cx).child(
                            link_button(
                                ("agentDetailsToggle", index),
                                if details_open {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                tr_cx(cx, "agent-details"),
                                window,
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.toggle_details(ask, cx);
                                },
                            )),
                        ),
                    )
                    .when(details_open, |d| {
                        d.child(
                            div()
                                .w_full()
                                .p(px(4.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(colour_to_rgba(roles.field()))
                                .border_1()
                                .border_color(colour_to_rgba(roles.line()))
                                .font_family(UiFont::mono_family(cx))
                                .type_role(TypeRole::SMALL, cx)
                                .text_left()
                                .child(ScrollBox {
                                    id: ("agentDetails", index).into(),
                                    max_height: 12.0 * 16.0,
                                    content: div()
                                        .child(SharedString::from(details))
                                        .into_any_element(),
                                }),
                        )
                    }),
            );
            if self.replying == Some(ask) {
                card_view =
                    card_view.child(self.reply_row(ask, tr_cx(cx, "agent-deny"), "deny", cx));
            } else {
                let mut buttons = buttons_row(cx).child(self.answer_button(
                    ("agentAllowOnce", index),
                    tr_cx(
                        cx,
                        if s(item, "type") == "judge" {
                            "agent-allow"
                        } else {
                            "agent-allow-once"
                        },
                    ),
                    true,
                    ask,
                    "allowOnce",
                    cx,
                ));
                if !always {
                    buttons = buttons.child(self.answer_button(
                        ("agentAllowInThread", index),
                        tr_cx(cx, "agent-allow-in-this-thread"),
                        false,
                        ask,
                        "allowInThread",
                        cx,
                    ));
                }
                buttons = buttons.child(self.answer_button(
                    ("agentDeny", index),
                    tr_cx(cx, "agent-deny"),
                    false,
                    ask,
                    "deny",
                    cx,
                ));
                if !always {
                    buttons = buttons.child(self.tell_button("agentAskTell", ask, cx));
                }
                card_view = card_view.child(buttons);
            }
        } else {
            let key = match (s(item, "status"), s(item, "withdrawnFor")) {
                ("allowed", _) => "agent-allowed",
                ("allowedInThread", _) => "agent-allowed-in-this-thread",
                ("denied", _) => "agent-denied",
                (_, "agent") => "agent-withdrawn-the-agent-stopped-waiting",
                (_, "turnEnded") => "agent-withdrawn-the-turn-ended-before",
                (_, "stopped") => "agent-withdrawn-you-stopped-the-turn",
                (_, "signedOut") => "agent-withdrawn-you-signed-out-of",
                (_, "cap" | "dailyCap") => "agent-withdrawn-the-cost-cap-stopped",
                _ => "agent-no-longer-needed",
            };
            card_view = card_view.child(wrap_label(tr_cx(cx, key), roles.muted()));
        }
        card_view.into_any_element()
    }

    pub(super) fn render_script_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let status = s(item, "status");
        let open = status == "open";
        let running = status == "running";
        let ask = ask_id(item);
        let edge = if open {
            roles.danger()
        } else if status == "ran" {
            roles.success()
        } else if running {
            roles.accent()
        } else {
            roles.line()
        };
        let mut lua = card(("agentScript", index), edge, cx);
        if open {
            let title = if item.get("fromChild").is_some() {
                tr_fmt_cx(
                    cx,
                    "agent-asks-to-run-this-lua",
                    &args1(s(item, "fromChild")),
                )
            } else {
                tr_cx(cx, "agent-run-this-lua-script")
            };
            lua = lua.child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(card_title("run-script", title, window, cx))
                    .child(chip(tr_cx(cx, "agent-asks-in-every-mode"), roles.danger())),
            );
            let name = if s(item, "macro").is_empty() {
                s(item, "name").to_owned()
            } else {
                tr_fmt_cx(cx, "agent-macro", &args2(s(item, "name"), s(item, "macro"))).to_string()
            };
            let on = if s(item, "title").is_empty() {
                String::new()
            } else {
                tr_fmt_cx(cx, "agent-on", &args1(s(item, "title"))).to_string()
            };
            let info = [name, on]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join("   ");
            lua = lua.child(wrap_label(info, roles.muted()));
            let script = s(item, "script");
            let script = script.strip_suffix('\n').unwrap_or(script);
            let lines: Vec<&str> = script.split('\n').collect();
            let all = self.expanded_has(index, TAG_LINES);
            lua = lua.child(self.code_box(&lines, all, cx));
            if !all && lines.len() > CODE_LINES_SHOWN {
                lua = lua.child(self.show_all_link(
                    ("agentScriptShowAll", index),
                    tr_fmt_cx(cx, "agent-show-all-lines", &count(lines.len())),
                    index,
                    TAG_LINES,
                    window,
                    cx,
                ));
            }
            for need in arr(item, "needs") {
                let installed = need.get("installed").is_some();
                let text = if installed {
                    [s(need, "module"), s(need, "installed")]
                        .into_iter()
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    tr_fmt_cx(
                        cx,
                        "agent-isn-t-installed-so-the",
                        &args1(s(need, "module")),
                    )
                    .to_string()
                };
                lua = lua.child(
                    flow_row(cx)
                        .w_full()
                        .items_start()
                        .gap(px(6.0))
                        .child(theme_icon(
                            if installed {
                                "karaoke-check"
                            } else {
                                "notice-warning"
                            },
                            14.0,
                            true,
                            window,
                            cx,
                        ))
                        .child(wrap_label(
                            text,
                            if installed {
                                roles.success()
                            } else {
                                roles.warning()
                            },
                        )),
                );
            }
            lua = lua.child(wrap_label(
                tr_cx(cx, "agent-runs-as-an-automation-macro"),
                roles.muted(),
            ));
            if self.replying == Some(ask) {
                lua = lua.child(self.reply_row(ask, tr_cx(cx, "agent-don-t-run"), "deny", cx));
            } else {
                lua = lua.child(
                    buttons_row(cx)
                        .child(self.answer_button(
                            ("agentScriptRun", index),
                            tr_cx(cx, "agent-run"),
                            true,
                            ask,
                            "allowOnce",
                            cx,
                        ))
                        .child(self.answer_button(
                            ("agentScriptDecline", index),
                            tr_cx(cx, "agent-don-t-run"),
                            false,
                            ask,
                            "deny",
                            cx,
                        ))
                        .child(self.tell_button("agentScriptTell", ask, cx)),
                );
            }
            return lua.into_any_element();
        }
        let name = s(item, "name");
        let text = match status {
            "running" => tr_fmt_cx(cx, "agent-running-0a7c1c82", &args1(name)),
            "ran" => tr_fmt_cx(cx, "agent-ran-one-undo-step", &args1(name)),
            "failed" => tr_fmt_cx(cx, "agent-didn-t-finish", &args2(name, s(item, "result"))),
            "declined" if !s(item, "message").is_empty() => tr_fmt_cx(
                cx,
                "agent-didn-t-run-ae1f78ea",
                &args2(name, s(item, "message")),
            ),
            "declined" => tr_fmt_cx(cx, "agent-didn-t-run-b7052b6f", &args1(name)),
            _ => tr_cx(cx, "agent-no-longer-needed"),
        };
        let file = s(item, "file").to_owned();
        lua.child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(theme_icon(
                    if running { "run-busy" } else { "run-script" },
                    14.0,
                    true,
                    window,
                    cx,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(TEXT_BESIDE_BUTTONS))
                        .text_color(colour_to_rgba(if status == "ran" || running {
                            roles.text()
                        } else {
                            roles.muted()
                        }))
                        .child(text),
                )
                .when(running, |d| {
                    d.child(
                        Button::new(
                            ("agentScriptForceStop", index),
                            tr_cx(cx, "agent-force-stop"),
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, _| {
                                this.controller.force_stop_script();
                            },
                        )),
                    )
                })
                .when(!file.is_empty(), |d| {
                    d.child(
                        link_button(
                            ("agentScriptOpen", index),
                            "edit",
                            tr_cx(cx, "agent-open"),
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, _| {
                                this.controller.open_script(&file);
                            },
                        )),
                    )
                }),
        )
        .into_any_element()
    }

    fn install_trust(&self, item: &Value, cx: &App) -> String {
        let key_id = s(item, "keyId");
        let pinned = s(item, "pinnedKeyId");
        if b(item, "needsRetrust") && !key_id.is_empty() {
            return tr_fmt_cx(
                cx,
                "agent-the-signing-key-changed-the",
                &args2(pinned, key_id),
            )
            .to_string();
        }
        if b(item, "needsRetrust") {
            return tr_fmt_cx(cx, "agent-this-package-isn-t-signed", &args1(pinned)).to_string();
        }
        if !key_id.is_empty() {
            return tr_fmt_cx(cx, "agent-unverified-source-signed-by-key", &args1(key_id))
                .to_string();
        }
        tr_cx(cx, "agent-unverified-the-package-isn-t").to_string()
    }

    pub(super) fn render_install_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let status = s(item, "status");
        let open = status == "open";
        let installed = status == "installed";
        let full_trust = s(item, "tier") == "unrestricted";
        let needs_retrust = b(item, "needsRetrust");
        let ask = ask_id(item);
        let edge = if open {
            roles.danger()
        } else if installed {
            roles.success()
        } else if status == "running" {
            roles.accent()
        } else {
            roles.line()
        };
        let mut install = card(("agentInstall", index), edge, cx);
        let name = s(item, "name");
        let version = s(item, "version");
        if !open {
            let text = match status {
                "running" => tr_fmt_cx(cx, "agent-installing", &args1(name)),
                "installed" if full_trust => {
                    tr_fmt_cx(cx, "agent-installed-full-trust", &args2(name, version))
                }
                "installed" => tr_fmt_cx(cx, "agent-installed-restricted", &args2(name, version)),
                "failed" => tr_fmt_cx(
                    cx,
                    "agent-didn-t-install-cb565fb6",
                    &args2(name, s(item, "result")),
                ),
                "declined" if !s(item, "message").is_empty() => tr_fmt_cx(
                    cx,
                    "agent-didn-t-install-ba137e4a",
                    &args2(name, s(item, "message")),
                ),
                "declined" => tr_fmt_cx(cx, "agent-didn-t-install-b39abba9", &args1(name)),
                _ => tr_cx(cx, "agent-no-longer-needed"),
            };
            return install
                .child(
                    flow_row(cx)
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(theme_icon(
                            if installed {
                                "plugin-installed"
                            } else {
                                "plugin-install"
                            },
                            14.0,
                            true,
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(TEXT_BESIDE_BUTTONS))
                                .text_color(colour_to_rgba(if installed || status == "running" {
                                    roles.text()
                                } else {
                                    roles.muted()
                                }))
                                .child(text),
                        )
                        .when(installed, |d| {
                            d.child(
                                link_button(
                                    ("agentInstallOpen", index),
                                    "plugins",
                                    tr_cx(cx, "agent-open-in-plugins"),
                                    window,
                                    cx,
                                )
                                .on_click(|_, window, cx| {
                                    let _ = CommandRegistry::dispatch_global(
                                        "panel.show",
                                        &serde_json::json!({ "name": "Plugins" }),
                                        Some(window),
                                        cx,
                                    );
                                }),
                            )
                        }),
                )
                .into_any_element();
        }
        install = install
            .child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(card_title(
                        if full_trust {
                            "plugin-full-access"
                        } else {
                            "plugin-install"
                        },
                        tr_cx(
                            cx,
                            if full_trust {
                                "agent-install-with-full-trust-title"
                            } else {
                                "agent-install-this-plugin"
                            },
                        ),
                        window,
                        cx,
                    ))
                    .child(chip(tr_cx(cx, "agent-asks-in-every-mode"), roles.danger())),
            )
            .child(wrap_label(
                format!("{name} {version} · {}", s(item, "plugin")),
                roles.muted(),
            ));
        let notes = [
            (
                if full_trust {
                    "plugin-full-access"
                } else {
                    "plugin-sandbox"
                },
                full_trust,
                tr_cx(
                    cx,
                    if full_trust {
                        "agent-full-trust-it-may-show"
                    } else {
                        "agent-restricted-it-runs-in-the"
                    },
                )
                .to_string(),
            ),
            (
                "notice-warning",
                needs_retrust,
                self.install_trust(item, cx),
            ),
        ];
        for (icon, danger, text) in notes {
            install = install.child(
                flow_row(cx)
                    .w_full()
                    .items_start()
                    .gap(px(6.0))
                    .child(theme_icon(icon, 14.0, true, window, cx))
                    .child(wrap_label(
                        text,
                        if danger {
                            roles.danger()
                        } else {
                            roles.warning()
                        },
                    )),
            );
        }
        let permissions = arr(item, "permissions");
        install = install.child(wrap_label(
            tr_cx(
                cx,
                if permissions.is_empty() {
                    "agent-it-asks-for-no-permissions"
                } else {
                    "agent-it-asks-for-these-permissions"
                },
            ),
            roles.text(),
        ));
        for permission in permissions {
            install = install.child(
                padded(flow_row(cx), 4.0, 0.0, cx)
                    .w_full()
                    .items_start()
                    .gap(px(6.0))
                    .child(theme_icon("notice-info", 14.0, true, window, cx))
                    .child(wrap_label(
                        permission.as_str().unwrap_or("").to_owned(),
                        roles.text(),
                    )),
            );
        }
        let commands: Vec<String> = arr(item, "commands")
            .iter()
            .filter_map(Value::as_str)
            .map(|c| format!("“{c}”"))
            .collect();
        if !commands.is_empty() {
            let key = if commands.len() == 1 {
                "agent-adds-the-command"
            } else {
                "agent-adds-the-commands"
            };
            install = install.child(wrap_label(
                tr_fmt_cx(cx, key, &args1(commands.join(", "))),
                roles.text(),
            ));
        }
        let files = arr(item, "files");
        let all = self.expanded_has(index, TAG_FILES);
        let shown = if all { files.len() } else { files.len().min(1) };
        let mut main_lines = 0;
        for (n, file) in files.iter().take(shown).enumerate() {
            let text = s(file, "text");
            let text = text.strip_suffix('\n').unwrap_or(text);
            let lines: Vec<&str> = text.split('\n').collect();
            if n == 0 {
                main_lines = lines.len();
            }
            install = install.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(s(file, "path").to_owned())),
                    )
                    .child(self.code_box(&lines, all, cx)),
            );
        }
        if !all && (files.len() > 1 || main_lines > CODE_LINES_SHOWN) {
            install = install.child(self.show_all_link(
                ("agentInstallShowAll", index),
                tr_fmt_cx(cx, "agent-show-all-files", &count(files.len())),
                index,
                TAG_FILES,
                window,
                cx,
            ));
        }
        install = install.child(wrap_label(
            tr_cx(cx, "agent-installs-as-install-from-file"),
            roles.muted(),
        ));
        if self.replying == Some(ask) {
            install =
                install.child(self.reply_row(ask, tr_cx(cx, "agent-don-t-install"), "deny", cx));
        } else {
            let mut buttons = buttons_row(cx);
            if full_trust || needs_retrust {
                let label = tr_cx(
                    cx,
                    if needs_retrust {
                        "agent-trust-and-install"
                    } else {
                        "agent-install-with-full-trust"
                    },
                );
                buttons = buttons.child(
                    Button::new(("agentInstallRisky", index), label)
                        .danger()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.answer(ask, "allowOnce", "");
                            cx.notify();
                        })),
                );
            } else {
                buttons = buttons.child(self.answer_button(
                    ("agentInstallAccept", index),
                    tr_cx(cx, "agent-install"),
                    true,
                    ask,
                    "allowOnce",
                    cx,
                ));
            }
            buttons = buttons
                .child(self.answer_button(
                    ("agentInstallDecline", index),
                    tr_cx(cx, "agent-don-t-install"),
                    false,
                    ask,
                    "deny",
                    cx,
                ))
                .child(self.tell_button("agentInstallTell", ask, cx));
            install = install.child(buttons);
        }
        install.into_any_element()
    }

    pub(super) fn render_compaction_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let summary = s(item, "summary");
        let has_summary = !summary.is_empty();
        let open = self.expanded_has(index, TAG_COMPACTION);
        let label = if item.get("from").is_some() {
            tr_fmt_cx(
                cx,
                "agent-carried-on-from-the-summary",
                &args1(s(item, "from")),
            )
        } else {
            let before = item.get("before").and_then(Value::as_i64).unwrap_or(0);
            let after = item.get("after").and_then(Value::as_i64).unwrap_or(0);
            tr_fmt_cx(
                cx,
                "agent-context-compacted-tokens",
                &args2(token_text(before), token_text(after)),
            )
        };
        let line = || div().flex_1().h(px(1.0)).bg(colour_to_rgba(roles.line()));
        let raised = colour_to_rgba(roles.raised());
        let cleaned = summary
            .lines()
            .map(|l| l.trim_start_matches('#').trim_start_matches([' ', '\t']))
            .collect::<Vec<_>>()
            .join("\n");
        div()
            .id(("agentCompaction", index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .child(line())
                    .child(
                        flow_row(cx)
                            .id(("agentCompactionToggle", index))
                            .min_w_0()
                            .p(px(2.0))
                            .items_center()
                            .gap(px(4.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .when(has_summary, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(raised))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.toggle_expanded(index, TAG_COMPACTION, cx);
                                    }))
                                    .child(theme_icon(
                                        if open {
                                            "chevron-down"
                                        } else {
                                            "chevron-right"
                                        },
                                        12.0,
                                        true,
                                        window,
                                        cx,
                                    ))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .child(label),
                            ),
                    )
                    .child(line()),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .w_full()
                        .p(px(8.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(roles.field()))
                        .border_1()
                        .border_color(colour_to_rgba(roles.line()))
                        .child(SharedString::from(cleaned)),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_notice_item(
        &self,
        index: usize,
        item: &Value,
        last: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let kind = s(item, "notice");
        let thread = self.controller.thread();
        let is_child = thread.as_ref().is_some_and(|t| t.child.is_some());
        let running = thread.as_ref().is_some_and(|t| t.running);
        let quiet = matches!(
            kind,
            "stopped"
                | "parent"
                | "signedOut"
                | "maxTokens"
                | "refusal"
                | "maxRequests"
                | "nothingToCompact"
        );
        let search_failed = matches!(kind, "searchUsedUp" | "searchKey");
        let edge = if quiet {
            roles.line()
        } else if matches!(kind, "cap" | "dailyCap") || search_failed {
            roles.warning()
        } else {
            roles.danger()
        };
        let icon = if quiet {
            "notice-info"
        } else if edge == roles.warning() {
            "notice-warning"
        } else {
            "notice-error"
        };
        let cap = thread.as_ref().map_or(0.0, |t| t.cap);
        let cost = thread.as_ref().map_or(0.0, |t| t.cost);
        let service = service_name(s(item, "service"));
        let title = match kind {
            "cap" => tr_fmt_cx(
                cx,
                "agent-this-thread-reached-its-cap",
                &args1(money_text(cap)),
            ),
            "dailyCap" => tr_fmt_cx(
                cx,
                "agent-today-s-cap-is-reached",
                &args1(money_text(self.controller.daily_cap())),
            ),
            "lost" => tr_cx(cx, "agent-ai-component-stopped"),
            "failed" => tr_cx(cx, "agent-turn-failed"),
            "stopped" => tr_cx(cx, "agent-you-stopped-the-turn"),
            "parent" => tr_cx(cx, "agent-the-parent-thread-stopped-this"),
            "signedOut" => tr_cx(cx, "agent-signed-out-of-codex-this"),
            "maxTokens" => tr_cx(cx, "agent-the-answer-reached-the-model"),
            "refusal" => tr_cx(cx, "agent-the-model-declined-to-answer"),
            "maxRequests" => tr_cx(cx, "agent-the-turn-stopped-after-its-ebdb8995"),
            "noModel" => tr_cx(cx, "agent-choose-a-chat-model-in"),
            "notOffered" => tr_cx(cx, "agent-this-agent-can-t-start"),
            "compactFailed" => tr_cx(cx, "agent-couldn-t-compact-the-conversation"),
            "nothingToCompact" => tr_cx(cx, "agent-there-s-nothing-to-compact"),
            "searchUsedUp" => tr_fmt_cx(cx, "agent-has-no-searches-left", &args1(service.clone())),
            "searchKey" => tr_fmt_cx(cx, "agent-refused-hikarisub-s-key", &args1(service.clone())),
            _ if self.download.result == ComponentResult::Ready => {
                tr_cx(cx, "agent-ai-component-is-ready")
            }
            _ => tr_cx(cx, "agent-ai-component-isn-t-ready"),
        };
        let detail = s(item, "detail");
        let body: SharedString = match kind {
            "cap" if !is_child => tr_cx(cx, "agent-the-turn-stopped-after-its-822f6dde"),
            "cap" => tr_cx(cx, "agent-the-parent-s-cost-cap"),
            "lost" if is_child => tr_cx(cx, "agent-the-sub-agent-was-interrupted"),
            "dailyCap" => tr_cx(cx, "agent-every-thread-stops-until-tomorrow"),
            "lost" => tr_cx(cx, "agent-the-turn-was-interrupted-and"),
            "failed" => SharedString::from(detail.to_owned()),
            "compactFailed" => {
                tr_fmt_cx(cx, "agent-the-summary-request-failed-twice", &args1(detail))
            }
            "noSidecar" if self.download.active => progress_text(self.controller.features(), cx),
            "noSidecar" => tr_cx(
                cx,
                match self.download.result {
                    ComponentResult::Ready => "agent-the-ai-component-is-ready",
                    ComponentResult::Failed => "agent-the-ai-component-didn-t",
                    ComponentResult::None => "agent-agents-need-the-ai-component",
                },
            ),
            "notOffered" if detail == "project" => tr_cx(cx, "agent-not-offered-its-command-is"),
            "notOffered" if detail == "channel" => tr_cx(cx, "agent-not-offered-hikarisub-can-t"),
            "notOffered" => tr_cx(cx, "agent-not-offered-this-system-can"),
            _ if search_failed => tr_fmt_cx(
                cx,
                "agent-the-search-service-answered-the",
                &args1(
                    item.get("status")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "0".into()),
                ),
            ),
            _ => SharedString::default(),
        };
        let mut notice =
            card(("agentNotice", index), edge, cx).child(card_title(icon, title, window, cx));
        if !body.is_empty() {
            notice = notice.child(wrap_label(body, roles.muted()));
        }
        if search_failed || (last && !running && !quiet) {
            let mut buttons = flow_row(cx).flex_wrap().gap(px(6.0));
            if kind == "cap" && !is_child {
                let raised = money_text(cap.max(cost) + self.controller.thread_cap());
                buttons = buttons.child(
                    Button::new(
                        ("agentRaiseCap", index),
                        tr_fmt_cx(cx, "agent-raise-to-and-continue", &args1(raised)),
                    )
                    .kind(ButtonKind::Highlighted)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.controller.raise_cap();
                        let text = tr_cx(cx, "agent-continue");
                        this.controller.send(&text);
                        cx.notify();
                    })),
                );
            }
            if matches!(kind, "lost" | "failed") && !is_child {
                buttons = buttons.child(
                    Button::new(("agentRetry", index), tr_cx(cx, "agent-retry-the-turn"))
                        .kind(ButtonKind::Highlighted)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.controller.retry();
                            cx.notify();
                        })),
                );
            }
            if kind == "compactFailed" {
                buttons = buttons
                    .child(
                        Button::new(("agentRetryCompact", index), tr_cx(cx, "agent-retry"))
                            .kind(ButtonKind::Highlighted)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.compact("");
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(
                            ("agentSummaryThread", index),
                            tr_cx(cx, "agent-new-thread-from-summary"),
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.controller.new_thread_from_summary();
                                cx.notify();
                            },
                        )),
                    );
            }
            if kind == "lost" {
                buttons = buttons.child(
                    Button::new(("agentShowLog", index), tr_cx(cx, "agent-show-the-log")).on_click(
                        |_, window, cx| {
                            let _ = CommandRegistry::dispatch_global(
                                "GLOBAL_SHOW_LOG",
                                &Value::Null,
                                Some(window),
                                cx,
                            );
                        },
                    ),
                );
            }
            if kind == "noSidecar"
                && !self.download.active
                && self.download.result != ComponentResult::Ready
            {
                buttons = buttons.child(
                    Button::new(
                        ("agentGetComponent", index),
                        tr_cx(cx, "agent-get-the-ai-component"),
                    )
                    .kind(ButtonKind::Highlighted)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.get_component(cx))),
                );
            }
            if matches!(kind, "dailyCap" | "noModel" | "noSidecar" | "notOffered") || search_failed
            {
                buttons = buttons.child(
                    Button::new(
                        ("agentOpenAiSettings", index),
                        tr_cx(cx, "agent-open-settings-ai"),
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.open_settings(hikari_settings::ids::AI_OFF, window, cx);
                        },
                    )),
                );
            }
            notice = notice.child(buttons);
        }
        notice.into_any_element()
    }

    pub(super) fn render_tasks_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let kids = arr(item, "children");
        let need = kids
            .iter()
            .filter(|k| s(k, "status") == "needs_you")
            .count();
        let running = kids.iter().filter(|k| s(k, "status") == "running").count() + need;
        let mut title = vec![tr_fmt_cx(cx, "agent-sub-agent-s", &count(kids.len())).to_string()];
        if running > 0 {
            title.push(tr_fmt_cx(cx, "agent-running-3d4def93", &count(running)).to_string());
        }
        if need > 0 {
            title.push(tr_fmt_cx(cx, "agent-need-s-you", &count(need)).to_string());
        }
        let mut tasks = card(
            ("agentTasks", index),
            if need > 0 {
                roles.warning()
            } else {
                roles.line()
            },
            cx,
        )
        .child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(card_title(
                    "ai-assistant",
                    SharedString::from(title.join(" · ")),
                    window,
                    cx,
                ))
                .when(running > 0, |d| {
                    d.child(
                        Button::new(("agentStopChildren", index), tr_cx(cx, "agent-stop-all"))
                            .icon("media-stop")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.controller.stop_children();
                                cx.notify();
                            })),
                    )
                }),
        );
        for (n, kid) in kids.iter().enumerate() {
            let status = s(kid, "status");
            let live = matches!(status, "running" | "needs_you");
            let id = s(kid, "id").to_owned();
            let stop_id = id.clone();
            let cost = if b(kid, "costUnknown") && num(kid, "cost") == 0.0 {
                tr_cx(cx, "agent-cost-not-reported").to_string()
            } else {
                money_text(num(kid, "cost"))
            };
            let (state, tint) = self.task_state(kid, cx);
            let document = s(kid, "document");
            let scope = scope_text(document, arr(kid, "lines").len(), cx).to_string();
            let title = SharedString::from(s(kid, "title").to_owned());
            let spoken = tr_fmt_cx(
                cx,
                "agent-sub-agent-f0d97283",
                &args2(title.to_string(), state.to_string()),
            );
            let opened = id.clone();
            let focus = colour_to_rgba(roles.focus());
            let rest = [s(kid, "target").to_owned(), scope]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            tasks = tasks.child(
                div()
                    .id(ElementId::NamedInteger(
                        format!("agentTask_{index}").into(),
                        n as u64,
                    ))
                    .role(accesskit::Role::Group)
                    .aria_label(spoken)
                    .tab_index(0)
                    .focus_visible(move |s| s.border_color(focus))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" {
                            this.show_thread(&opened, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .w_full()
                    .px(px(6.0))
                    .py(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(colour_to_rgba(if status == "needs_you" {
                        roles.warning()
                    } else {
                        roles.line()
                    }))
                    .child(
                        flow_row(cx)
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(TEXT_BESIDE_BUTTONS))
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .child(SharedString::from(cost)),
                            )
                            .child(
                                Button::new(
                                    ElementId::NamedInteger(
                                        format!("agentOpenTask_{index}").into(),
                                        n as u64,
                                    ),
                                    tr_cx(cx, "agent-open"),
                                )
                                .no_focus()
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.show_thread(&id, window, cx);
                                    },
                                )),
                            )
                            .when(live, |d| {
                                d.child(
                                    Button::new(
                                        ElementId::NamedInteger(
                                            format!("agentStopTask_{index}").into(),
                                            n as u64,
                                        ),
                                        tr_cx(cx, "agent-stop"),
                                    )
                                    .no_focus()
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.controller.stop_child(&stop_id);
                                            cx.notify();
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(
                        flow_row(cx)
                            .w_full()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(colour_to_rgba(tint))
                                    .child(state),
                            )
                            .when(!rest.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_color(colour_to_rgba(roles.muted()))
                                        .child(SharedString::from(format!(" · {rest}"))),
                                )
                            }),
                    ),
            );
        }
        tasks.into_any_element()
    }

    fn task_state(&self, kid: &Value, cx: &App) -> (SharedString, Colour) {
        let roles = active_theme(cx).roles;
        let status = s(kid, "status");
        let name = match status {
            "running" => tr_cx(cx, "agent-running-b51b4dc1"),
            "needs_you" => tr_cx(cx, "agent-needs-you"),
            "done" => tr_cx(cx, "agent-done"),
            "failed" => tr_cx(cx, "agent-failed"),
            "interrupted" => tr_cx(cx, "agent-interrupted"),
            _ if matches!(s(kid, "stoppedFor"), "cap" | "dailyCap") => {
                tr_cx(cx, "agent-stopped-cap")
            }
            _ => tr_cx(cx, "agent-stopped"),
        };
        let tint = match status {
            "needs_you" => roles.warning(),
            "done" => roles.success(),
            "failed" | "interrupted" => roles.danger(),
            "running" => roles.accent(),
            _ => roles.muted(),
        };
        (name, tint)
    }

    pub(super) fn render_estimate_item(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let open = s(item, "status") == "open";
        let ask = ask_id(item);
        let tokens = token_text(item.get("tokens").and_then(Value::as_i64).unwrap_or(0));
        let text = match item.get("cost").and_then(Value::as_f64) {
            Some(cost) => tr_fmt_cx(cx, "agent-about-tokens", &args2(tokens, money_text(cost))),
            None => tr_fmt_cx(cx, "agent-about-tokens-this-agent-doesn", &args1(tokens)),
        };
        let children = item.get("children").and_then(Value::as_u64).unwrap_or(0) as usize;
        let mut estimate = card(
            ("agentEstimate", index),
            if open { roles.warning() } else { roles.line() },
            cx,
        )
        .child(card_title(
            "notice-info",
            tr_fmt_cx(cx, "agent-estimate-for-sub-agent-s", &count(children)),
            window,
            cx,
        ))
        .child(wrap_label(text, roles.text()));
        if open {
            estimate = estimate.child(
                flow_row(cx)
                    .gap(px(6.0))
                    .child(self.answer_button(
                        ("agentRunEstimate", index),
                        tr_cx(cx, "agent-run"),
                        true,
                        ask,
                        "allowOnce",
                        cx,
                    ))
                    .child(self.answer_button(
                        ("agentCancelEstimate", index),
                        tr_cx(cx, "agent-cancel"),
                        false,
                        ask,
                        "deny",
                        cx,
                    )),
            );
        } else {
            let key = match s(item, "status") {
                "started" => "agent-started",
                "declined" => "agent-cancelled-no-more-sub-agents",
                _ => "agent-no-longer-needed",
            };
            estimate = estimate.child(wrap_label(tr_cx(cx, key), roles.muted()));
        }
        estimate.into_any_element()
    }
}
