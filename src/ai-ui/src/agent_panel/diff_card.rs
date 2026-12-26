use std::ops::Range;

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledText, UnderlineStyle,
    Window, div, prelude::FluentBuilder as _, px,
};
use hikari_ai::agent_controller::AgentController;
use hikari_document::DocumentId;
use hikari_shell::controls::{Button, ButtonKind, theme_icon};
use hikari_shell::{CommandRegistry, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

use super::items::{DIFF_ROWS_SHOWN, TAG_ROWS, args1, arr, count, s};
use super::threads::chip;
use super::timeline::{TimelineView, card, link_button, str_of};
use super::{TimelineAction, TimelineActionCb};
use crate::commands::CMD_SHOW_AI_REVIEW;
use crate::direction::flow_row;
use crate::review::AiReviewHub;
use crate::review_strip::DiffRun;
use crate::{tr_cx, tr_fmt_cx};

const MAX_LCS_CELLS: usize = 1 << 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeCardState {
    Kept,
    Undone,
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF
            | 0x3000..=0x303F
            | 0x3040..=0x309F
            | 0x30A0..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF01..=0xFF65
            | 0xFF66..=0xFF9F
            | 0x20000..=0x2FA1F
    )
}

fn is_latin_word_char(ch: char) -> bool {
    !is_cjk_char(ch) && (ch.is_alphanumeric() || matches!(ch, '\'' | '_'))
}

fn tokenize_utf8(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut in_override = false;

    while i < input.len() {
        let ch = input[i..].chars().next().expect("valid char boundary");
        let ch_len = ch.len_utf8();

        if ch == '{' {
            in_override = true;
            tokens.push(&input[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        if ch == '}' {
            in_override = false;
            tokens.push(&input[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        if in_override && ch == '\\' {
            let start = i;
            i += ch_len;
            while i < input.len() && bytes[i] != b'\\' && bytes[i] != b'}' && bytes[i] != b'{' {
                let next = input[i..].chars().next().expect("valid char boundary");
                i += next.len_utf8();
            }
            tokens.push(&input[start..i]);
            continue;
        }
        if !in_override && ch == '\\' && i + 1 < input.len() {
            let next = input[i + 1..].chars().next().expect("valid char boundary");
            if matches!(next, 'N' | 'n' | 'h') {
                let end = i + 1 + next.len_utf8();
                tokens.push(&input[i..end]);
                i = end;
                continue;
            }
        }
        if is_cjk_char(ch) {
            tokens.push(&input[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        if ch.is_whitespace() {
            let start = i;
            i += ch_len;
            while i < input.len() {
                let next = input[i..].chars().next().expect("valid char boundary");
                if !next.is_whitespace() {
                    break;
                }
                i += next.len_utf8();
            }
            tokens.push(&input[start..i]);
            continue;
        }
        if is_latin_word_char(ch) {
            let start = i;
            i += ch_len;
            while i < input.len() {
                let next = input[i..].chars().next().expect("valid char boundary");
                if !is_latin_word_char(next) {
                    break;
                }
                i += next.len_utf8();
            }
            tokens.push(&input[start..i]);
            continue;
        }
        tokens.push(&input[i..i + ch_len]);
        i += ch_len;
    }

    tokens
}

fn push_run(
    text: &mut String,
    runs: &mut Vec<(Range<usize>, DiffRun)>,
    slice: &str,
    kind: DiffRun,
) {
    if slice.is_empty() {
        return;
    }
    let start = text.len();
    text.push_str(slice);
    let end = text.len();
    if let Some((last_range, last_kind)) = runs.last_mut()
        && *last_kind == kind
        && last_range.end == start
    {
        last_range.end = end;
        return;
    }
    runs.push((start..end, kind));
}

/// Computes a UTF-8, CJK, and ASS-tag-aware word diff between `before` and `now`.
pub fn compute_word_diff_runs(before: &str, now: &str) -> (String, Vec<(Range<usize>, DiffRun)>) {
    if before == now {
        if before.is_empty() {
            return (String::new(), Vec::new());
        }
        return (before.to_owned(), vec![(0..before.len(), DiffRun::Same)]);
    }

    let a_all = tokenize_utf8(before);
    let b_all = tokenize_utf8(now);

    let mut prefix = 0usize;
    while prefix < a_all.len() && prefix < b_all.len() && a_all[prefix] == b_all[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix + prefix < a_all.len()
        && suffix + prefix < b_all.len()
        && a_all[a_all.len() - 1 - suffix] == b_all[b_all.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut text = String::with_capacity(before.len() + now.len());
    let mut runs = Vec::new();

    for tok in &a_all[..prefix] {
        push_run(&mut text, &mut runs, tok, DiffRun::Same);
    }

    let a = &a_all[prefix..a_all.len() - suffix];
    let b = &b_all[prefix..b_all.len() - suffix];

    if (a.len() + 1).saturating_mul(b.len() + 1) > MAX_LCS_CELLS {
        for tok in a {
            push_run(&mut text, &mut runs, tok, DiffRun::Removed);
        }
        for tok in b {
            push_run(&mut text, &mut runs, tok, DiffRun::Added);
        }
    } else if !a.is_empty() || !b.is_empty() {
        let width = b.len() + 1;
        let mut dp = vec![0u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                dp[i * width + j] = if a[i] == b[j] {
                    dp[(i + 1) * width + j + 1] + 1
                } else {
                    dp[(i + 1) * width + j].max(dp[i * width + j + 1])
                };
            }
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                push_run(&mut text, &mut runs, b[j], DiffRun::Same);
                i += 1;
                j += 1;
            } else if i < a.len()
                && (j == b.len() || dp[(i + 1) * width + j] >= dp[i * width + j + 1])
            {
                push_run(&mut text, &mut runs, a[i], DiffRun::Removed);
                i += 1;
            } else {
                push_run(&mut text, &mut runs, b[j], DiffRun::Added);
                j += 1;
            }
        }
    }

    for tok in &a_all[a_all.len() - suffix..] {
        push_run(&mut text, &mut runs, tok, DiffRun::Same);
    }

    (text, runs)
}

pub fn word_diff_styled_text(before: &str, after: &str, cx: &App) -> StyledText {
    let theme = active_theme(cx);
    let roles = theme.roles;
    let danger = roles.danger();
    let success = roles.success();
    let high_contrast = matches!(
        theme.theme_type,
        hikari_theme::ThemeType::HighContrastLight | hikari_theme::ThemeType::HighContrastDark
    );
    let (text, runs) = compute_word_diff_runs(before, after);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = runs
        .into_iter()
        .filter_map(|(range, kind)| match kind {
            DiffRun::Same => None,
            DiffRun::Removed => Some((
                range,
                HighlightStyle {
                    color: Some(colour_to_rgba(danger).into()),
                    background_color: (!high_contrast)
                        .then(|| colour_to_rgba(danger.with_alpha(32)).into()),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(colour_to_rgba(danger).into()),
                    }),
                    ..HighlightStyle::default()
                },
            )),
            DiffRun::Added => Some((
                range,
                HighlightStyle {
                    color: Some(colour_to_rgba(success).into()),
                    background_color: (!high_contrast)
                        .then(|| colour_to_rgba(success.with_alpha(44)).into()),
                    underline: high_contrast.then(|| UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(colour_to_rgba(success).into()),
                        wavy: false,
                    }),
                    ..HighlightStyle::default()
                },
            )),
        })
        .collect();
    StyledText::new(text).with_highlights(highlights)
}

pub(super) fn render_word_diff_rows(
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
        let before = s(change, "before");
        let after = s(change, "after");
        let focus = colour_to_rgba(roles.focus());
        let controller = controller.clone();

        let mut content = div().flex_1().min_w_0().flex().flex_col().gap(px(2.0));
        if !before.is_empty() && !after.is_empty() {
            content = content.child(word_diff_styled_text(before, after, cx));
        } else if !before.is_empty() {
            content = content.child(
                div()
                    .line_through()
                    .text_color(colour_to_rgba(roles.danger()))
                    .child(SharedString::from(before.to_owned())),
            );
        } else if !after.is_empty() {
            content = content.child(
                div()
                    .text_color(colour_to_rgba(roles.success()))
                    .child(SharedString::from(after.to_owned())),
            );
        }
        if !note.is_empty() {
            content = content.child(div().text_color(muted).child(note));
        }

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
                .rounded(px(ThemeMetrics::RADIUS))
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
                        .font_features(crate::widgets::tnum())
                        .text_color(muted)
                        .child(SharedString::from(number)),
                )
                .child(content)
                .when_some(target, |d, (document, line)| {
                    d.on_click(move |_: &ClickEvent, _, _| {
                        controller.select_line(document, line);
                    })
                }),
        );
    }
    list
}

fn dispatch_keep_change(
    cb: Option<&TimelineActionCb>,
    change_id: u64,
    document: Option<u64>,
    cx: &mut App,
) -> bool {
    if let Some(cb) = cb {
        return cb(
            TimelineAction::KeepChange {
                change_id,
                document,
            },
            cx,
        );
    }
    if let Some(hub) = AiReviewHub::global(cx) {
        return hub.update(cx, |hub, cx| {
            hub.keep_change(change_id, document.map(DocumentId), cx)
        });
    }
    false
}

fn dispatch_undo_change(
    cb: Option<&TimelineActionCb>,
    change_id: u64,
    document: Option<u64>,
    cx: &mut App,
) -> bool {
    if let Some(cb) = cb {
        return cb(
            TimelineAction::UndoChange {
                change_id,
                document,
            },
            cx,
        );
    }
    if let Some(hub) = AiReviewHub::global(cx) {
        return hub.update(cx, |hub, cx| {
            hub.undo_change(change_id, document.map(DocumentId), false, cx)
        });
    }
    false
}

impl TimelineView {
    pub(super) fn render_inline_change_card(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let name = str_of(item, "name");
        let title = str_of(item, "title");
        let label = if title.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {title}")
        };
        let rows = arr(item, "rows");
        let document = item.get("document").and_then(Value::as_u64);
        let change_id = item
            .get("changeId")
            .or_else(|| item.get("change"))
            .and_then(Value::as_u64);
        let resolution = self.change_card_states.get(&index).copied();
        let edge = match resolution {
            Some(ChangeCardState::Kept) => roles.success(),
            Some(ChangeCardState::Undone) => roles.muted(),
            None => roles.accent(),
        };
        let judged = item
            .get("judged")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .then(|| chip(tr_cx(cx, "agent-judge-approved"), roles.success()));
        let status_chip = match resolution {
            Some(ChangeCardState::Kept) => {
                Some(chip(tr_cx(cx, "agent-diff-kept"), roles.success()))
            }
            Some(ChangeCardState::Undone) => {
                Some(chip(tr_cx(cx, "agent-diff-undone"), roles.muted()))
            }
            None => None,
        };

        let mut view = card(("agentChange", index), edge, cx).child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(theme_icon("run-applied", 14.0, true, window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(label)),
                )
                .children(judged)
                .children(status_chip)
                .child(
                    link_button(
                        ("agentChangeReview", index),
                        "review-keep",
                        tr_cx(cx, "agent-review"),
                        window,
                        cx,
                    )
                    .on_click(|_, window, cx| {
                        let _ = CommandRegistry::dispatch_global(
                            CMD_SHOW_AI_REVIEW,
                            &Value::Null,
                            Some(window),
                            cx,
                        );
                    }),
                ),
        );

        if !rows.is_empty() {
            let all = self.expanded.contains(&(index, TAG_ROWS));
            view = view.child(render_word_diff_rows(
                self.controller.clone(),
                index,
                rows,
                document,
                all,
                cx,
            ));
            if !all && rows.len() > DIFF_ROWS_SHOWN {
                view = view.child(
                    flow_row(cx).child(
                        link_button(
                            ("agentChangeAll", index),
                            "chevron-down",
                            tr_fmt_cx(cx, "agent-show-all-lines", &count(rows.len())),
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.timeline_unfolds = true;
                                this.expanded.insert((index, TAG_ROWS));
                                cx.notify();
                            },
                        )),
                    ),
                );
            }
        }

        if resolution.is_none() {
            let scoped = change_id.is_some();
            view = view.child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new(("agentChangeKeep", index), tr_cx(cx, "agent-diff-keep"))
                            .icon("review-keep")
                            .kind(ButtonKind::Highlighted)
                            .disabled(!scoped)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let _ = this.keep_inline_change(index, change_id, document, cx);
                            })),
                    )
                    .child(
                        Button::new(("agentChangeUndo", index), tr_cx(cx, "agent-diff-undo"))
                            .icon("undo")
                            .disabled(!scoped)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let _ = this.undo_inline_change(index, change_id, document, cx);
                            })),
                    ),
            );
        }

        view.into_any_element()
    }

    pub fn keep_inline_change(
        &mut self,
        index: usize,
        change_id: Option<u64>,
        document: Option<u64>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.change_card_states.contains_key(&index) {
            return false;
        }
        let Some(change_id) = change_id else {
            return false;
        };
        let cb = self.timeline_action_cb.clone();
        let kept = dispatch_keep_change(cb.as_ref(), change_id, document, cx);
        if kept {
            self.change_card_states.insert(index, ChangeCardState::Kept);
            cx.notify();
        }
        kept
    }

    pub fn undo_inline_change(
        &mut self,
        index: usize,
        change_id: Option<u64>,
        document: Option<u64>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.change_card_states.contains_key(&index) {
            return false;
        }
        let Some(change_id) = change_id else {
            return false;
        };
        let cb = self.timeline_action_cb.clone();
        let undone = dispatch_undo_change(cb.as_ref(), change_id, document, cx);
        if undone {
            self.change_card_states
                .insert(index, ChangeCardState::Undone);
            cx.notify();
        }
        undone
    }

    pub fn inline_change_state(&self, index: usize) -> Option<ChangeCardState> {
        self.change_card_states.get(&index).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reconstruct(text: &str, runs: &[(Range<usize>, DiffRun)]) -> (String, String) {
        let mut before = String::new();
        let mut after = String::new();
        for (range, kind) in runs {
            assert!(text.is_char_boundary(range.start));
            assert!(text.is_char_boundary(range.end));
            let slice = &text[range.clone()];
            match kind {
                DiffRun::Same => {
                    before.push_str(slice);
                    after.push_str(slice);
                }
                DiffRun::Removed => before.push_str(slice),
                DiffRun::Added => after.push_str(slice),
            }
        }
        (before, after)
    }

    #[test]
    fn word_diff_runs_preserves_utf8_cjk_ass_tags_and_roundtrip_invariants() {
        let cases = [
            ("", ""),
            ("unchanged line", "unchanged line"),
            ("", "Inserted text"),
            ("Deleted text", ""),
            (
                "{\\pos(960,540)\\blur2}OPEN 24H",
                "{\\pos(812,304)\\fax-0.18\\blur2}OPEN 24H",
            ),
            ("魔王の城へ行く", "勇者の城へ行く"),
            ("Café ☕ line\\NSecond", "Café 🍵 line\\NThird"),
        ];
        for (before, after) in cases {
            let (text, runs) = compute_word_diff_runs(before, after);
            let (got_before, got_after) = reconstruct(&text, &runs);
            assert_eq!(got_before, before, "before mismatch for {before:?}");
            assert_eq!(got_after, after, "after mismatch for {after:?}");
        }

        let (cjk_text, cjk_runs) = compute_word_diff_runs("魔王の城へ行く", "勇者の城へ行く");
        let same_cjk: String = cjk_runs
            .iter()
            .filter(|(_, k)| *k == DiffRun::Same)
            .map(|(r, _)| &cjk_text[r.clone()])
            .collect();
        assert_eq!(same_cjk, "の城へ行く");

        let (ass_text, ass_runs) = compute_word_diff_runs(
            "{\\pos(960,540)\\blur2}OPEN 24H",
            "{\\pos(812,304)\\fax-0.18\\blur2}OPEN 24H",
        );
        let removed_ass: String = ass_runs
            .iter()
            .filter(|(_, k)| *k == DiffRun::Removed)
            .map(|(r, _)| &ass_text[r.clone()])
            .collect();
        let added_ass: String = ass_runs
            .iter()
            .filter(|(_, k)| *k == DiffRun::Added)
            .map(|(r, _)| &ass_text[r.clone()])
            .collect();
        assert_eq!(removed_ass, "\\pos(960,540)");
        assert_eq!(added_ass, "\\pos(812,304)\\fax-0.18");
    }
}
