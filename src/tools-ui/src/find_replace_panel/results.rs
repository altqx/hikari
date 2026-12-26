use std::collections::HashSet;
use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, KeyDownEvent, MouseDownEvent, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, div, px, uniform_list,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::controls::{Button, CheckBox, ScrollBar, ToolButton};
use hikari_shell::{
    LocaleDirectionExt as _, PANEL_CONTENT_PADDING, active_theme, colour_to_rgba, panel_padding_px,
    program_direction,
};
use hikari_tools::find_replace::FindResult;

use super::FindReplacePanelView;

pub(super) struct ResultsList {
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    current: usize,
}

impl ResultsList {
    pub(super) fn new(cx: &mut Context<FindReplacePanelView>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            current: 0,
        }
    }
}

fn shown_rows(results: &[FindResult]) -> Vec<usize> {
    results
        .iter()
        .enumerate()
        .filter(|(_, result)| result.header || result.visible)
        .map(|(row, _)| row)
        .collect()
}

fn count_text(i18n: &I18n, key: &str, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    i18n.format(key, &args)
}

/// "5 matches in 3 lines", or "in 2 files" when the matches are in files.
fn summary(results: &[FindResult], i18n: &I18n) -> String {
    let mut groups = 0;
    let mut lines = HashSet::new();
    let mut matches = 0;
    let mut in_files = false;
    for result in results {
        if result.header {
            groups += 1;
        } else {
            matches += 1;
            lines.insert((groups, result.id_line));
            in_files |= result.document.is_none();
        }
    }
    let (key, count) = if in_files {
        ("search-in-file-s", groups)
    } else {
        ("search-in-line-s", lines.len())
    };
    let mut args = FluentArgs::new();
    args.set("arg1", count_text(i18n, "search-match-es", matches));
    args.set("count", count as i64);
    i18n.format(key, &args)
}

/// The text before the match, the match and the text after it.
fn split_at_match(result: &FindResult) -> [String; 3] {
    let length = result.text.len();
    let start = result.start.min(length);
    let end = (result.start + result.length).min(length);
    [
        &result.text[..start],
        &result.text[start..end],
        &result.text[end..],
    ]
    .map(String::from_utf16_lossy)
}

fn keep_keyboard_focus(_: &MouseDownEvent, window: &mut Window, _: &mut App) {
    window.prevent_default();
}

impl FindReplacePanelView {
    fn checked_results_count(&self) -> usize {
        self.engine
            .results()
            .iter()
            .filter(|result| !result.header && result.checked)
            .count()
    }

    /// How many files the results are in, or `None` when they are in open documents.
    pub(super) fn files_in_results(&self) -> Option<usize> {
        let results = self.engine.results();
        let in_files = results
            .iter()
            .any(|result| !result.header && result.document.is_none());
        in_files.then(|| results.iter().filter(|result| result.header).count())
    }

    fn toggle_result(&mut self, row: usize, cx: &mut Context<Self>) {
        self.engine.toggle_checked(row);
        cx.notify();
    }

    fn toggle_result_group(&mut self, header: usize, cx: &mut Context<Self>) {
        self.engine.toggle_group(header);
        cx.notify();
    }

    fn check_all_results(&mut self, check: bool, cx: &mut Context<Self>) {
        self.engine.check_all(check);
        cx.notify();
    }

    /// Goes to the text of result `row`, opening its file first when it isn't open.
    pub fn show_result(&mut self, row: usize, cx: &mut Context<Self>) {
        self.run_with_host(cx, |engine, host, _| engine.show_result(host, row));
    }

    pub fn replace_checked(&mut self, cx: &mut Context<Self>) {
        let replacement = self.opts.replace.clone();
        self.run_with_host(cx, |engine, host, _| {
            engine.replace_checked(host, &replacement);
        });
    }

    fn results_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let rows = shown_rows(self.engine.results());
        let at = rows
            .iter()
            .position(|&row| row >= self.results_list.current)
            .unwrap_or(rows.len().saturating_sub(1));
        let Some(&current) = rows.get(at) else {
            return;
        };
        let moved = match event.keystroke.key.as_str() {
            "up" => at.saturating_sub(1),
            "down" => (at + 1).min(rows.len() - 1),
            "space" => {
                cx.stop_propagation();
                self.toggle_result(current, cx);
                return;
            }
            "enter" => {
                cx.stop_propagation();
                self.show_result(current, cx);
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        self.results_list.current = rows[moved];
        self.results_list
            .scroll
            .scroll_to_item(moved, ScrollStrategy::Nearest);
        cx.notify();
    }

    pub(super) fn results_pane(&self, below_controls: bool, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let tr = |key: &str| SharedString::from(self.i18n.read(cx).get(key).into_owned());
        let summary = summary(self.engine.results(), self.i18n.read(cx).runtime());
        let checked = self.checked_results_count();
        let replace_label = count_text(
            self.i18n.read(cx).runtime(),
            "search-replace-checked",
            checked,
        );
        let busy = self.engine.busy();
        let dir = program_direction(cx);
        let header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .mx(panel_padding_px())
            .my(px(6.0))
            .gap(px(5.0))
            .child(
                div()
                    .id("findResultsSummary")
                    .role(gpui::accesskit::Role::Label)
                    .aria_label(summary.clone())
                    .flex_1()
                    .min_w_0()
                    .text_align_for(dir)
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(summary),
            )
            .child(
                ToolButton::new(
                    "findResultsClose",
                    "window-close",
                    tr("search-close-results"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.close_results(cx))),
            );
        let footer = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .mx(panel_padding_px())
            .my(px(6.0))
            .gap(px(5.0))
            .child(
                Button::new("findCheckAll", tr("search-check-all"))
                    .icon("select-all")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.check_all_results(true, cx))),
            )
            .child(
                Button::new("findUncheckAll", tr("search-uncheck-all"))
                    .icon("clear")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.check_all_results(false, cx))),
            )
            .child(div().flex_1())
            .when(self.opts.replace_shown, |footer| {
                footer.child(
                    Button::new("replaceCheckedButton", replace_label)
                        .primary()
                        .disabled(busy || checked == 0 || !self.engine.can_replace_checked())
                        .on_click(cx.listener(|this, _, _, cx| this.replace_checked(cx))),
                )
            });
        div()
            .id("findResultsPane")
            .role(gpui::accesskit::Role::Pane)
            .aria_label(tr("search-results"))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(below_controls, |pane| {
                pane.child(
                    div()
                        .h(px(1.0))
                        .w_full()
                        .flex_none()
                        .bg(colour_to_rgba(roles.line())),
                )
            })
            .child(header)
            .child(self.results_rows(cx))
            .child(footer)
            .into_any_element()
    }

    fn results_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = shown_rows(self.engine.results());
        let bar = self.results_list.scroll.0.borrow().base_handle.clone();
        let list = uniform_list(
            "findResultsRows",
            rows.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|at| this.result_row(*rows.get(at)?, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.results_list.scroll)
        .size_full();
        div()
            .id("findResultsList")
            .role(gpui::accesskit::Role::List)
            .aria_label(SharedString::from(
                self.i18n.read(cx).get("search-results").into_owned(),
            ))
            .track_focus(&self.results_list.focus)
            .on_key_down(cx.listener(|this, event, _, cx| this.results_key(event, cx)))
            .capture_any_mouse_down(keep_keyboard_focus)
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .end_for(program_direction(cx), px(0.0))
                    .h_full()
                    .child(ScrollBar::vertical("findResultsBar", &bar)),
            )
    }

    fn result_row(&self, row: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let result = self.engine.results().get(row)?;
        let text = String::from_utf16_lossy(&result.text);
        let name = if result.header {
            text.clone()
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", result.id_line as i64);
            args.set("arg2", text.clone());
            self.i18n.read(cx).format("search-line", &args)
        };
        let check = CheckBox::new(("findResultCheck", row), "")
            .checked(result.checked)
            .no_focus()
            .aria_label(name.clone())
            .on_toggle({
                let panel = cx.weak_entity();
                move |_, _, cx| {
                    let _ = panel.update(cx, |this, cx| this.toggle_result(row, cx));
                }
            });
        let roles = active_theme(cx).roles;
        let is_current = self.results_list.current == row;
        let hover = colour_to_rgba(roles.hover());
        let dir = program_direction(cx);
        let indent = px(PANEL_CONTENT_PADDING + if result.header { 0.0 } else { 16.0 });
        let line = div()
            .id(("findResult", row))
            .role(gpui::accesskit::Role::ListItem)
            .aria_label(name)
            .aria_selected(is_current)
            .w_full()
            .flex()
            .flex_row_for(dir)
            .ps_for(dir, indent)
            .pe_for(dir, panel_padding_px())
            .items_center()
            .gap(px(4.0))
            .whitespace_nowrap()
            .cursor_pointer()
            .when(is_current, |d| d.bg(colour_to_rgba(roles.select())))
            .when(!is_current, |d| d.hover(move |s| s.bg(hover)));
        if result.header {
            return Some(
                line.child(check)
                    .child(
                        div()
                            .id(("findResultGroup", row))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis_middle()
                            .text_align_by(&text)
                            .font_weight(gpui::FontWeight::BOLD)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.results_list.current = row;
                                this.toggle_result_group(row, cx)
                            }))
                            .child(text),
                    )
                    .into_any_element(),
            );
        }
        let [before, found, after] = split_at_match(result);
        let replaces = self.opts.replace_shown;
        let words = div()
            .id(("findResultText", row))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row_for(dir)
            .overflow_hidden()
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                this.results_list.current = row;
                if event.click_count() == 2 {
                    this.show_result(row, cx);
                } else {
                    cx.notify();
                }
            }))
            .child(div().flex_none().child(before))
            .child(
                div()
                    .flex_none()
                    .bg(colour_to_rgba(roles.accent()))
                    .text_color(colour_to_rgba(roles.on_accent()))
                    .when(replaces, |d| d.line_through())
                    .child(found),
            )
            .when(replaces, |d| {
                d.child(
                    div()
                        .flex_none()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colour_to_rgba(roles.accent()))
                        .child(self.replace_text()),
                )
            })
            .child(div().flex_none().child(after));
        Some(
            line.child(check)
                .child(
                    div()
                        .w(px(40.0))
                        .flex_none()
                        .text_align_for(dir.flipped())
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(result.id_line.to_string()),
                )
                .child(words)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use hikari_document::DocumentId;

    use super::*;

    fn result(
        header: bool,
        text: &str,
        id_line: usize,
        document: Option<DocumentId>,
    ) -> FindResult {
        FindResult {
            header,
            text: text.encode_utf16().collect(),
            start: 3,
            length: 2,
            id_line,
            document,
            ..FindResult::default()
        }
    }

    #[test]
    fn the_summary_counts_lines_per_document_and_files_as_groups() {
        let one = Some(DocumentId(1));
        let two = Some(DocumentId(2));
        let open = [
            result(true, "a", 0, one),
            result(false, "x", 4, one),
            result(false, "x", 4, one),
            result(true, "b", 0, two),
            result(false, "x", 4, two),
        ];
        let i18n = I18n::bundled();
        let plain = |text: String| text.replace(['\u{2068}', '\u{2069}'], "");
        assert_eq!(plain(summary(&open, &i18n)), "3 matches in 2 lines");
        let files = [
            result(true, "a.ass", 0, None),
            result(false, "x", 1, None),
            result(false, "x", 2, None),
        ];
        assert_eq!(plain(summary(&files, &i18n)), "2 matches in 1 file");
        assert_eq!(
            split_at_match(&result(false, "あ𝄞猫犬z", 1, one)),
            ["あ𝄞", "猫犬", "z"]
        );
    }
}
