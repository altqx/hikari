use std::ops::Range;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, FocusHandle, FontWeight, KeyDownEvent,
    ScrollHandle, SharedString, accesskit, div, point, prelude::*, px,
};
use hikari_document::LineId;
use hikari_i18n::FluentValue;
use hikari_shell::controls::{Button, ScrollBar, ToolButton, with_tooltip};
use hikari_shell::{
    LocaleDirectionExt as _, TypeRole, active_theme, colour_to_rgba, program_direction,
};

use super::ExportForm;
use super::before_export::text;
use super::layout::export_hint;
use crate::qt_controls::{POPUP_RADIUS, RADIUS, icon, mono_font_family, role_px};

const HEADER_HEIGHT: f32 = 30.0;
const HEADER_TITLE: f32 = 160.0;
const HEADING_HEIGHT: f64 = 24.0;
const LINE_HEIGHT: f64 = 22.0;
const TALLEST_LIST: f64 = 8.0 * LINE_HEIGHT + 2.0 * HEADING_HEIGHT;

/// The lines that lost one kind of thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportLossGroup {
    pub heading: SharedString,
    pub text: SharedString,
    /// Each line with its number in the document.
    pub lines: Vec<(LineId, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportReport {
    pub summary: String,
    pub skipped: String,
    pub nothing_lost_text: String,
    pub ran_before: String,
    pub srv3_saved: String,
    pub also_saved: Vec<String>,
    pub lost: Vec<ExportLossGroup>,
    pub nothing_lost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListRow {
    Heading {
        group: usize,
    },
    Line {
        group: usize,
        at: usize,
        index: usize,
    },
}

impl ExportReport {
    pub fn line(&self, index: usize) -> Option<(LineId, usize)> {
        let mut index = index;
        for group in &self.lost {
            match group.lines.get(index) {
                Some(&line) => return Some(line),
                None => index -= group.lines.len(),
            }
        }
        None
    }

    fn line_count(&self) -> usize {
        self.lost.iter().map(|group| group.lines.len()).sum()
    }

    fn list_height(&self) -> f64 {
        self.lost.len() as f64 * HEADING_HEIGHT + self.line_count() as f64 * LINE_HEIGHT
    }

    fn line_top(&self, index: usize) -> f64 {
        let mut before = 0;
        let headings = (self.lost.iter())
            .take_while(|group| {
                let starts_by = before <= index;
                before += group.lines.len();
                starts_by
            })
            .count();
        headings as f64 * HEADING_HEIGHT + index as f64 * LINE_HEIGHT
    }

    /// The rows that show between `view.start` and `view.end`, and where the first one starts.
    fn rows_in(&self, view: Range<f64>) -> (f64, Vec<ListRow>) {
        let (mut first, mut rows) = (None, Vec::new());
        let (mut top, mut before) = (0.0, 0);
        for (group, lost) in self.lost.iter().enumerate() {
            let lines_top = top + HEADING_HEIGHT;
            let bottom = lines_top + lost.lines.len() as f64 * LINE_HEIGHT;
            if lines_top > view.start && top < view.end {
                first.get_or_insert(top);
                rows.push(ListRow::Heading { group });
            }
            let line_at = |y: f64| ((y - lines_top) / LINE_HEIGHT).max(0.0);
            let from = line_at(view.start).floor() as usize;
            let to = (line_at(view.end).ceil() as usize).min(lost.lines.len());
            if from < to {
                first.get_or_insert(lines_top + from as f64 * LINE_HEIGHT);
                rows.extend((from..to).map(|at| ListRow::Line {
                    group,
                    at,
                    index: before + at,
                }));
            }
            top = bottom;
            before += lost.lines.len();
        }
        (first.unwrap_or(0.0), rows)
    }

    fn as_text(&self) -> String {
        let mut text = Vec::with_capacity(self.lost.len() + self.line_count());
        for group in &self.lost {
            text.push(group.heading.to_string());
            text.extend(
                (group.lines.iter()).map(|(_, number)| format!("{number}\t{}", group.text)),
            );
        }
        text.join("\n")
    }
}

pub(super) struct ReportList {
    focus: FocusHandle,
    scroll: ScrollHandle,
    chosen: Option<usize>,
}

impl ReportList {
    pub(super) fn new(cx: &mut Context<ExportForm>) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            chosen: None,
        }
    }

    pub(super) fn show_from_start(&mut self) {
        self.chosen = None;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
    }
}

impl ExportForm {
    pub(super) fn report_section(
        &self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let report = &self.report;
        let main = if report.lost.is_empty() {
            self.nothing_lost_banner(cx).into_any_element()
        } else {
            self.lost_panel(window, cx).into_any_element()
        };
        let select_hint = (!report.lost.is_empty())
            .then(|| export_hint(text("export-choose-a-line-to-select", cx), cx));
        let notes = [&report.ran_before, &report.skipped, &report.srv3_saved]
            .into_iter()
            .chain(&report.also_saved)
            .filter(|note| !note.is_empty())
            .map(|note| export_hint(note.clone(), cx));
        let dir = program_direction(cx);
        let row = || div().flex().flex_row_for(dir).items_center().gap(px(8.0));
        let hide = ToolButton::new("exportHideReport", "hide", text("export-hide", cx)).on_click(
            cx.listener(|this, _, window, cx| {
                this.reported = false;
                window.focus(&this.panel_focus, cx);
                cx.notify();
            }),
        );
        let show = Button::new("exportShowFile", text("export-show-in-folder", cx))
            .flat()
            .on_click(cx.listener(|this, _, _, cx| cx.reveal_path(&this.shown_file)));
        div()
            .debug_selector(|| "exportReport".into())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text("export-export-report", cx)),
                    )
                    .child(hide),
            )
            .child(main)
            .children(select_hint)
            .children(notes)
            .child(row().child(show))
    }

    fn nothing_lost_banner(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = active_theme(cx);
        div()
            .min_h(px(HEADER_HEIGHT))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS))
            .bg(colour_to_rgba(theme.success_fill()))
            .child(self.report.nothing_lost_text.clone())
    }

    fn lost_panel(
        &self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let roles = active_theme(cx).roles;
        let copy_label = crate::with_app_i18n(cx, |i| i.get("export-copy-list").into_owned());
        let copy = Button::new("exportCopyList", copy_label)
            .flat()
            .on_click(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(this.report.as_text()));
            }));
        let warning = icon("notice-warning", 16.0, roles.warning());
        titled_panel(warning, self.report.summary.clone(), copy, cx)
            .child(self.lost_list(window, cx))
            .child(div().h(px(4.0)))
    }

    fn lost_list(
        &self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let height = self.report.list_height();
        let shown = height.min(TALLEST_LIST);
        let scroll = &self.report_list.scroll;
        let top = f64::from(-f32::from(scroll.offset().y)).clamp(0.0, height - shown);
        let (first, rows) = self.report.rows_in(top..top + shown);
        let number_width = {
            let small = role_px(TypeRole::SMALL, cx);
            let digits = "00000";
            let mut run = window.text_style().to_run(digits.len());
            run.font.family = mono_font_family(cx);
            let line = window
                .text_system()
                .shape_line(digits.into(), small, &[run], None);
            line.width.ceil()
        };
        let rows: Vec<_> = (rows.into_iter())
            .map(|row| self.list_row(row, number_width, cx))
            .collect();
        let label = crate::with_app_i18n(cx, |i| i.get("export-export-report").into_owned());
        div()
            .id("exportNotes")
            .role(accesskit::Role::List)
            .aria_label(label)
            .track_focus(&self.report_list.focus)
            .on_key_down(cx.listener(Self::report_key))
            .relative()
            .h(px(shown as f32))
            .child(
                div()
                    .id("exportNotesRows")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(
                        div().relative().w_full().h(px(height as f32)).child(
                            div()
                                .absolute()
                                .top(px(first as f32))
                                .left_0()
                                .right_0()
                                .children(rows),
                        ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .end_for(program_direction(cx), px(0.0))
                    .h_full()
                    .child(ScrollBar::vertical("exportNotesBar", scroll)),
            )
    }

    fn list_row(
        &self,
        row: ListRow,
        number_width: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let (group, at, index) = match row {
            ListRow::Heading { group } => {
                return div()
                    .h(px(HEADING_HEIGHT as f32))
                    .ps_for(dir, px(8.0))
                    .pb(px(2.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_end()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.report.lost[group].heading.clone())
                    .into_any_element();
            }
            ListRow::Line { group, at, index } => (group, at, index),
        };
        let group = &self.report.lost[group];
        let number = group.lines[at].1;
        let spoken = crate::with_app_i18n(cx, |i| {
            let mut args = hikari_i18n::FluentArgs::new();
            args.set("arg1", FluentValue::from(number as i64));
            args.set("arg2", FluentValue::from(group.text.to_string()));
            i.format("export-line-67acc0fb", &args)
        });
        let chosen = self.report_list.chosen == Some(index);
        let hover = colour_to_rgba(roles.hover());
        let line = div()
            .id(("exportLostRow", index))
            .role(accesskit::Role::ListItem)
            .aria_label(spoken)
            .aria_selected(chosen)
            .h(px(LINE_HEIGHT as f32))
            .px(px(8.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .text_size(role_px(TypeRole::SMALL, cx))
            .cursor_pointer()
            .map(|row| match chosen {
                true => row.bg(colour_to_rgba(roles.select())),
                false => row.hover(move |row| row.bg(hover)),
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.report_list.focus, cx);
                this.choose_loss_row(index, cx);
            }))
            .child(
                div()
                    .min_w(number_width)
                    .flex_none()
                    .text_align_for(dir.flipped())
                    .font_family(mono_font_family(cx))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(number.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(group.text.clone()),
            );
        with_tooltip(line, Some(group.text.clone())).into_any_element()
    }

    fn choose_loss_row(&mut self, index: usize, cx: &mut Context<Self>) {
        self.report_list.chosen = Some(index);
        self.click_loss_row(index, cx);
        cx.notify();
    }

    fn report_key(&mut self, event: &KeyDownEvent, _: &mut gpui::Window, cx: &mut Context<Self>) {
        let chosen = self.report_list.chosen;
        let next = match event.keystroke.key.as_str() {
            "up" => chosen.map(|index| index.saturating_sub(1)),
            "down" => Some(
                chosen
                    .map_or(0, |index| index + 1)
                    .min(self.report.line_count() - 1),
            ),
            "enter" => {
                if let Some(index) = chosen {
                    self.click_loss_row(index, cx);
                }
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        if let Some(index) = next.filter(|&index| Some(index) != chosen) {
            self.scroll_to_line(index);
            self.choose_loss_row(index, cx);
        }
    }

    fn scroll_to_line(&self, index: usize) {
        let scroll = &self.report_list.scroll;
        let shown = self.report.list_height().min(TALLEST_LIST);
        let line = self.report.line_top(index);
        let top = f64::from(-f32::from(scroll.offset().y));
        let wanted = top.clamp(line + LINE_HEIGHT - shown, line);
        scroll.set_offset(point(px(0.0), px(-wanted as f32)));
    }
}

pub(super) fn titled_panel(
    icon: AnyElement,
    title: impl Into<SharedString>,
    action: impl IntoElement,
    cx: &App,
) -> Div {
    let roles = active_theme(cx).roles;
    let dir = program_direction(cx);
    div()
        .rounded(px(POPUP_RADIUS))
        .border_1()
        .border_color(colour_to_rgba(roles.line()))
        .flex()
        .flex_col()
        .child(
            div()
                .min_h(px(HEADER_HEIGHT))
                .ps_for(dir, px(8.0))
                .pe_for(dir, px(4.0))
                .py(px(4.0))
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .items_center()
                .justify_end_for(dir)
                .gap(px(8.0))
                .rounded_t(px(POPUP_RADIUS - 1.0))
                .bg(colour_to_rgba(roles.raised()))
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(HEADER_TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.into()),
                )
                .child(action),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(first: u64, count: u64) -> ExportLossGroup {
        ExportLossGroup {
            heading: "Font".into(),
            text: "Font removed".into(),
            lines: (first..first + count)
                .map(|id| (LineId(id), id as usize))
                .collect(),
        }
    }

    #[test]
    fn a_long_report_places_only_the_rows_in_view() {
        let report = ExportReport {
            lost: vec![group(1, 3), group(1, 200_000)],
            ..ExportReport::default()
        };
        assert_eq!(report.list_height(), 2.0 * 24.0 + 200_003.0 * 22.0);

        let line = |group, at, index| ListRow::Line { group, at, index };
        let (top, rows) = report.rows_in(50.0..120.0);
        assert_eq!(top, 46.0);
        assert_eq!(
            rows,
            [
                line(0, 1, 1),
                line(0, 2, 2),
                ListRow::Heading { group: 1 },
                line(1, 0, 3),
            ]
        );
        assert_eq!(report.line_top(1), 46.0);
        assert_eq!(report.line_top(3), 114.0);

        let end = report.list_height();
        let (_, rows) = report.rows_in(end - TALLEST_LIST..end);
        assert_eq!(rows.len(), 11);
        assert_eq!(rows.last(), Some(&line(1, 199_999, 200_002)));
        assert_eq!(report.line(200_002), Some((LineId(200_000), 200_000)));
        assert_eq!(report.line(200_003), None);
    }
}
