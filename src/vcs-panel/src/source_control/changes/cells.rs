use std::ops::Range;

use gpui::{
    App, Div, FontWeight, HighlightStyle, Hsla, ParentElement as _, SharedString, Stateful,
    StrikethroughStyle, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, px,
};
use hikari_shell::controls::{BODY_TEXT, ControlColours, ICON, body_text, icon_element, rgba};
use hikari_shell::{LocaleDirectionExt as _, UiFont, active_theme, colour_to_rgba};
use hikari_theme::Colour;
use hikari_vcs::{
    AssDiff, AssLineSnapshot, ChangeKind, HssFieldChange, LineDiffKind, LineDiffRow, LineField,
    PropertyDiff, StyleDiff, TextDiffKind, TextDiffSpan, diff_ass_text,
};

use super::super::panel::{direction, tnum};
use super::super::text::{tr, tr_args};
use super::load::LineChanges;
use super::rows::{Row, TextRow};

const GLYPH_WIDTH: f32 = 14.0;
const NUMBER_WIDTH: f32 = 84.0;
const TEXT_NUMBER_WIDTH: f32 = 44.0;
const PADDING: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Column {
    Start,
    End,
    Style,
    Actor,
    Effect,
    Layer,
    Margins,
}

impl Column {
    const ALL: [Self; 7] = [
        Self::Start,
        Self::End,
        Self::Style,
        Self::Actor,
        Self::Effect,
        Self::Layer,
        Self::Margins,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Start => "source-control-column-start",
            Self::End => "source-control-column-end",
            Self::Style => "source-control-column-style",
            Self::Actor => "source-control-column-actor",
            Self::Effect => "source-control-column-effect",
            Self::Layer => "source-control-column-layer",
            Self::Margins => "source-control-column-margins",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Start | Self::End => 76.0,
            Self::Style | Self::Actor | Self::Effect => 100.0,
            Self::Layer => 40.0,
            Self::Margins => 72.0,
        }
    }

    fn value(self, line: &AssLineSnapshot) -> String {
        match self {
            Self::Start => time(line.start_us),
            Self::End => time(line.end_us),
            Self::Style => line.style.clone(),
            Self::Actor => line.actor.clone(),
            Self::Effect => line.effect.clone(),
            Self::Layer => line.layer.to_string(),
            Self::Margins => format!("{} {} {}", line.margin_l, line.margin_r, line.margin_v),
        }
    }

    fn is_plain(self, line: &AssLineSnapshot) -> bool {
        match self {
            Self::Start | Self::End | Self::Style => false,
            Self::Actor => line.actor.is_empty(),
            Self::Effect => line.effect.is_empty(),
            Self::Layer => line.layer == 0,
            Self::Margins => (line.margin_l, line.margin_r, line.margin_v) == (0, 0, 0),
        }
    }
}

pub(in super::super) fn columns(diff: &AssDiff) -> Vec<Column> {
    let changed = diff.lines.iter();
    let changed = changed.filter(|line| line.kind != LineDiffKind::Unchanged);
    let lines: Vec<&AssLineSnapshot> = changed
        .flat_map(|line| line.old_line.iter().chain(&line.new_line))
        .collect();
    columns_of(&lines)
}

pub(in super::super) fn columns_of(lines: &[&AssLineSnapshot]) -> Vec<Column> {
    let says_something = |column: &Column| lines.iter().any(|line| !column.is_plain(line));
    Column::ALL.into_iter().filter(says_something).collect()
}

fn time(us: i64) -> String {
    let hundredths = us.max(0) / 10_000;
    let (seconds, minutes) = (hundredths / 100, hundredths / 6_000);
    format!(
        "{}:{:02}:{:02}.{:02}",
        minutes / 60,
        minutes % 60,
        seconds % 60,
        hundredths % 100
    )
}

fn cell(width: f32, cx: &App) -> Div {
    let larger = (f32::from(body_text(cx)) / BODY_TEXT).max(1.0);
    div()
        .flex_shrink_0()
        .w(px((width * larger).ceil()))
        .py(px(PADDING))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
}

fn text_cell() -> Div {
    div().flex_1().min_w_0().py(px(PADDING))
}

pub(in super::super) fn header(columns: &[Column], cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let titles = columns
        .iter()
        .map(|column| cell(column.width(), cx).child(tr(cx, column.title())));
    div()
        .flex()
        .flex_row_for(direction(cx))
        .flex_shrink_0()
        .gap(px(8.0))
        .px(px(8.0))
        .border_b_1()
        .border_color(rgba(c.line))
        .text_color(rgba(c.muted))
        .child(cell(GLYPH_WIDTH, cx))
        .child(cell(NUMBER_WIDTH, cx).child("#"))
        .children(titles)
        .child(text_cell().child(tr(cx, "source-control-column-text")))
}

pub(in super::super) fn row(
    base: Stateful<Div>,
    row: &Row,
    changes: &LineChanges,
    columns: &[Column],
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let diff = changes.shown();
    match row {
        Row::Heading {
            section,
            source_line,
        } => base
            .items_center()
            .child(heading(section, *source_line, cx)),
        Row::Fold(hidden) => fold(base, hidden, "source-control-unchanged-lines", window, cx),
        Row::Property(at) => property(base, &diff.properties[*at], cx),
        Row::Style(at) => style(base, &diff.styles[*at], cx),
        Row::Line(at) => {
            let others = match changes {
                LineChanges::Hss(changes) => changes.other_fields(*at).collect(),
                LineChanges::Ass(_) => Vec::new(),
            };
            line(base, &diff.lines[*at], columns, &others, cx)
        }
        Row::Text(_) | Row::Remark(_) => base,
    }
}

fn heading(name: &str, source_line: Option<usize>, cx: &App) -> Div {
    div()
        .flex()
        .flex_row_for(direction(cx))
        .gap(px(PADDING))
        .py(px(PADDING))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.to_owned()),
        )
        .children(source_line.map(|line| made_from(line, cx)))
}

pub(in super::super) fn made_from(source_line: usize, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let number = (source_line + 1).into();
    let text = tr_args(cx, "source-control-made-from-line", [("number", number)]);
    div().text_color(rgba(c.muted)).child(text)
}

fn struck(value: impl Into<SharedString>, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    div()
        .line_through()
        .text_color(rgba(c.muted))
        .child(value.into())
}

fn old_value(value: &Option<String>, cx: &App) -> Option<Div> {
    let value = value.as_ref().filter(|value| !value.is_empty());
    value.map(|value| struck(value.clone(), cx))
}

fn glyph(sign: &'static str, colour: Colour, cx: &App) -> Div {
    cell(GLYPH_WIDTH, cx)
        .font_weight(FontWeight::BOLD)
        .text_color(rgba(colour))
        .child(sign)
}

fn change_glyph(kind: ChangeKind, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    match kind {
        ChangeKind::Added => glyph("+", roles.success(), cx),
        ChangeKind::Removed => glyph("−", roles.danger(), cx),
        ChangeKind::Changed => glyph("~", roles.accent(), cx),
    }
}

fn property(base: Stateful<Div>, diff: &PropertyDiff, cx: &App) -> Stateful<Div> {
    base.child(change_glyph(diff.kind, cx))
        .child(cell(160.0, cx).child(diff.key.clone()))
        .child(
            text_cell()
                .children(old_value(&diff.old_value, cx))
                .children(diff.new_value.clone().map(|new| div().child(new))),
        )
}

fn style(base: Stateful<Div>, diff: &StyleDiff, cx: &App) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let fields = diff.changed_fields.iter().map(|field| {
        div()
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(PADDING))
            .child(div().text_color(rgba(c.muted)).child(field.field.clone()))
            .child(struck(field.old_value.clone(), cx))
            .child(field.new_value.clone())
    });
    let fields = (diff.kind == ChangeKind::Changed).then(|| {
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_wrap()
            .gap_x(px(12.0))
            .children(fields)
    });
    base.child(change_glyph(diff.kind, cx))
        .child(cell(160.0, cx).child(diff.name.clone()))
        .child(text_cell().children(fields))
}

fn line(
    base: Stateful<Div>,
    diff: &LineDiffRow,
    columns: &[Column],
    others: &[&HssFieldChange],
    cx: &App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let roles = active_theme(cx).roles;
    let Some(current) = diff.new_line.as_ref().or(diff.old_line.as_ref()) else {
        return base;
    };
    let was = diff
        .old_line
        .as_ref()
        .filter(|_| diff.kind == LineDiffKind::Changed);
    let is_moved = diff.changed_fields.is_empty() && others.is_empty();
    let sign = match diff.kind {
        LineDiffKind::Unchanged => cell(GLYPH_WIDTH, cx),
        LineDiffKind::Added => glyph("+", roles.success(), cx),
        LineDiffKind::Removed => glyph("−", roles.danger(), cx),
        LineDiffKind::Changed if is_moved => glyph("↕", roles.accent(), cx),
        LineDiffKind::Changed => glyph("~", roles.accent(), cx),
    };
    let number = match (diff.old_index, diff.new_index) {
        (Some(old), Some(new)) if old != new => format!("{} → {}", old + 1, new + 1),
        (old, new) => new
            .or(old)
            .map_or_else(String::new, |at| (at + 1).to_string()),
    };
    let values = columns.iter().map(|&column| {
        let value = column.value(current);
        let old = was.map(|was| column.value(was)).filter(|old| *old != value);
        let numeric = matches!(
            column,
            Column::Start | Column::End | Column::Layer | Column::Margins
        );
        cell(column.width(), cx)
            .when(numeric, |d| d.font_features(tnum()))
            .children(old_value(&old, cx))
            .child(div().overflow_hidden().text_ellipsis().child(value))
    });
    let became = diff
        .changed_fields
        .contains(&LineField::Comment)
        .then(|| became(current, cx));
    let text = match was {
        Some(was) if was.text != current.text => div().child(changed_text(&diff.text_spans, cx)),
        _ => div().child(current.text.clone()),
    };
    let is_quiet = current.comment || diff.kind == LineDiffKind::Unchanged;
    base.child(sign)
        .child(
            cell(NUMBER_WIDTH, cx)
                .font_features(tnum())
                .text_color(rgba(c.muted))
                .child(number),
        )
        .children(values)
        .child(
            text_cell()
                .children(became)
                .child(text)
                .children(others.iter().map(|field| field_change(field, cx))),
        )
        .when(is_quiet, |row| row.text_color(rgba(c.muted)))
}

fn became(line: &AssLineSnapshot, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let id = if line.comment {
        "source-control-became-comment"
    } else {
        "source-control-became-dialogue"
    };
    div().text_color(rgba(c.accent)).child(tr(cx, id))
}

pub(in super::super) fn version(
    line: &AssLineSnapshot,
    was: Option<&AssLineSnapshot>,
    columns: &[Column],
    cx: &App,
) -> Div {
    let c = ControlColours::active(cx);
    let values = columns.iter().map(|&column| {
        let value = column.value(line);
        let old = was.map(|was| column.value(was)).filter(|old| *old != value);
        div()
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(PADDING))
            .text_color(rgba(if old.is_some() { c.text } else { c.muted }))
            .children(old.map(|old| struck(old, cx)))
            .child(value)
    });
    let is_other_kind = was.is_some_and(|was| was.comment != line.comment);
    div()
        .flex()
        .flex_col()
        .gap(px(PADDING))
        .child(
            div()
                .flex()
                .flex_row_for(direction(cx))
                .flex_wrap()
                .gap_x(px(12.0))
                .children(values),
        )
        .children(is_other_kind.then(|| became(line, cx)))
        .child(version_of_text(&line.text, was.map(|was| &*was.text), cx))
}

pub(in super::super) fn version_of_text(text: &str, was: Option<&str>, cx: &App) -> Div {
    match was {
        Some(was) if was != text => div().child(changed_text(&diff_ass_text(was, text), cx)),
        _ => div().child(text.to_owned()),
    }
}

fn field_change(field: &HssFieldChange, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    div()
        .flex()
        .flex_row_for(direction(cx))
        .flex_wrap()
        .gap_x(px(PADDING))
        .child(div().text_color(rgba(c.muted)).child(field.name.clone()))
        .children(old_value(&field.old, cx))
        .children(field.new.clone().map(|new| div().child(new)))
}

fn changed_text(spans: &[TextDiffSpan], cx: &App) -> StyledText {
    let theme = active_theme(cx);
    let on = |colour: Colour| Some(Hsla::from(colour_to_rgba(colour)));
    let removed = HighlightStyle {
        background_color: on(theme.danger_fill()),
        strikethrough: Some(StrikethroughStyle {
            thickness: px(1.0),
            color: None,
        }),
        ..HighlightStyle::default()
    };
    let added = HighlightStyle {
        background_color: on(theme.success_fill()),
        ..HighlightStyle::default()
    };
    let mut text = String::new();
    let mut marked: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        match span.kind {
            TextDiffKind::Equal => {}
            TextDiffKind::Removed => marked.push((start..text.len(), removed)),
            TextDiffKind::Added => marked.push((start..text.len(), added)),
        }
    }
    StyledText::new(text).with_highlights(marked)
}

pub(in super::super) fn text(
    base: Stateful<Div>,
    row: &TextRow,
    (old_text, new_text): (&[String], &[String]),
    is_side_by_side: bool,
    cx: &App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let theme = active_theme(cx);
    let number = |side: Option<usize>| {
        let number = side.map(|line| (line + 1).to_string());
        cell(TEXT_NUMBER_WIDTH, cx)
            .font_features(tnum())
            .text_color(rgba(c.muted))
            .children(number)
    };
    let side = |text: &[String], at: Option<usize>, tint: Colour| {
        let is_marked = row.hunk.is_some() && at.is_some();
        let line = at.and_then(|at| text.get(at)).cloned();
        text_cell()
            .font_family(UiFont::mono_family(cx))
            .when(is_marked, |cell| cell.bg(rgba(tint)))
            .children(line)
    };
    let (removed, added) = (theme.danger_fill(), theme.success_fill());
    if is_side_by_side {
        return base
            .child(number(row.old))
            .child(side(old_text, row.old, removed))
            .child(number(row.new))
            .child(side(new_text, row.new, added));
    }
    let shown = match row.new {
        Some(_) => side(new_text, row.new, added),
        None => side(old_text, row.old, removed),
    };
    base.child(number(row.old))
        .child(number(row.new))
        .child(shown)
}

pub(in super::super) fn fold(
    base: Stateful<Div>,
    hidden: &Range<usize>,
    text: &str,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let chevron = if direction(cx).is_rtl() {
        "chevron-left"
    } else {
        "chevron-right"
    };
    base.items_center()
        .text_color(rgba(c.muted))
        .children(icon_element(chevron, ICON, c.muted, false, window, cx))
        .child(tr_args(cx, text, [("count", hidden.len().into())]))
}
