use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, ElementId, FontStyle, FontWeight,
    HighlightStyle, KeyDownEvent, SharedString, StrikethroughStyle, StyledText, Window, accesskit,
    div, prelude::*, px,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::Button;
use hikari_shell::{
    LayoutDirection, LocaleDirectionExt as _, active_theme, colour_to_rgba, program_direction,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};

use super::TimelineAction;
use super::timeline::TimelineView;
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading {
        level: u8,
        inlines: Vec<InlineSpan>,
    },
    Paragraph(Vec<InlineSpan>),
    BulletList(Vec<Vec<InlineSpan>>),
    OrderedList {
        start: u32,
        items: Vec<Vec<InlineSpan>>,
    },
    Blockquote(Vec<InlineSpan>),
    Table {
        headers: Vec<Vec<InlineSpan>>,
        rows: Vec<Vec<Vec<InlineSpan>>>,
    },
    CodeBlock {
        language: Option<String>,
        code: String,
        closed: bool,
    },
    HorizontalRule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Italic(String),
    Strike(String),
    Code(String),
    Link { label: String, url: String },
    TimestampPill { label: String, ms: i64 },
    LinePill { label: String, line_number: u32 },
}

pub fn parse_markdown(input: &str) -> Vec<MarkdownBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            let mut closed = false;
            while i < lines.len() {
                if is_fence_close(lines[i].trim(), fence_char, fence_len) {
                    closed = true;
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MarkdownBlock::CodeBlock {
                language: lang,
                code: code_lines.join("\n"),
                closed,
            });
            continue;
        }

        if is_horizontal_rule(trimmed) {
            blocks.push(MarkdownBlock::HorizontalRule);
            i += 1;
            continue;
        }

        if let Some((level, rest)) = parse_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                inlines: parse_inlines(rest),
            });
            i += 1;
            continue;
        }

        if i + 1 < lines.len() && looks_like_table_row(line) && is_table_separator(lines[i + 1]) {
            let headers = split_table_cells(line)
                .into_iter()
                .map(|c| parse_inlines(&c))
                .collect();
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() && looks_like_table_row(lines[i]) && !lines[i].trim().is_empty() {
                let cells = split_table_cells(lines[i])
                    .into_iter()
                    .map(|c| parse_inlines(&c))
                    .collect();
                rows.push(cells);
                i += 1;
            }
            blocks.push(MarkdownBlock::Table { headers, rows });
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if let Some(rest) = t.strip_prefix('>') {
                    quote_lines.push(rest.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::Blockquote(parse_inlines(
                &quote_lines.join("\n"),
            )));
            continue;
        }

        if parse_bullet_item(line).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some(rest) = parse_bullet_item(lines[i]) {
                    items.push(parse_inlines(rest));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::BulletList(items));
            continue;
        }

        if let Some((start, _)) = parse_ordered_item(line) {
            let mut items = Vec::new();
            while i < lines.len() {
                if let Some((_, rest)) = parse_ordered_item(lines[i]) {
                    items.push(parse_inlines(rest));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::OrderedList { start, items });
            continue;
        }

        let mut para_lines = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            let t = l.trim();
            if t.is_empty()
                || parse_fence_open(t).is_some()
                || is_horizontal_rule(t)
                || parse_heading(t).is_some()
                || t.starts_with('>')
                || parse_bullet_item(l).is_some()
                || parse_ordered_item(l).is_some()
                || (i + 1 < lines.len()
                    && looks_like_table_row(l)
                    && is_table_separator(lines[i + 1]))
            {
                break;
            }
            para_lines.push(l);
            i += 1;
        }
        blocks.push(MarkdownBlock::Paragraph(parse_inlines(
            &para_lines.join("\n"),
        )));
    }

    blocks
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = trimmed.chars().take_while(|&c| c == first).count();
    if len < 3 {
        return None;
    }
    let rest = trimmed[len..].trim();
    if first == '`' && rest.contains('`') {
        return None;
    }
    let lang = rest
        .split_whitespace()
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some((first, len, lang))
}

fn is_fence_close(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let len = trimmed.chars().take_while(|&c| c == fence_char).count();
    len >= min_len && trimmed[len..].trim().is_empty()
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(ch, '-' | '*' | '_') {
            if let Some(m) = marker
                && m != ch
            {
                return false;
            }
            marker = Some(ch);
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &trimmed[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let trimmed_rest = rest.trim();
    let without_hashes = trimmed_rest.trim_end_matches('#');
    let content = if without_hashes.is_empty() {
        ""
    } else if without_hashes.len() < trimmed_rest.len() && without_hashes.ends_with([' ', '\t']) {
        without_hashes.trim_end()
    } else {
        trimmed_rest
    };
    Some((hashes as u8, content))
}

fn parse_bullet_item(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let first = trimmed.as_bytes().first().copied()?;
    if !matches!(first, b'-' | b'*' | b'+') {
        return None;
    }
    let rest = &trimmed[1..];
    if rest.starts_with(' ') || rest.starts_with('\t') {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn parse_ordered_item(line: &str) -> Option<(u32, &str)> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 6 {
        return None;
    }
    let num: u32 = trimmed[..digits].parse().ok()?;
    let after = &trimmed[digits..];
    let rest = after
        .strip_prefix(". ")
        .or_else(|| after.strip_prefix(".\t"))
        .or_else(|| after.strip_prefix(") "))
        .or_else(|| after.strip_prefix(")\t"))?;
    Some((num, rest.trim_start()))
}

fn looks_like_table_row(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.contains('|') && split_table_cells(trimmed).len() >= 2
}

fn is_table_separator(line: &str) -> bool {
    let cells = split_table_cells(line);
    if cells.len() < 2 {
        return false;
    }
    cells.iter().all(|cell| {
        let t = cell.trim();
        let inner = t
            .strip_prefix(':')
            .unwrap_or(t)
            .strip_suffix(':')
            .unwrap_or(t.strip_prefix(':').unwrap_or(t));
        !inner.is_empty() && inner.bytes().all(|b| b == b'-')
    })
}

fn split_table_cells(line: &str) -> Vec<String> {
    let mut trimmed = line.trim();
    if let Some(stripped) = trimmed.strip_prefix('|') {
        trimmed = stripped;
    }
    if let Some(stripped) = trimmed.strip_suffix('|') {
        trimmed = stripped;
    }
    trimmed
        .split('|')
        .map(|cell| cell.trim().to_owned())
        .collect()
}

pub fn parse_inlines(input: &str) -> Vec<InlineSpan> {
    let mut out: Vec<InlineSpan> = Vec::new();
    let mut buf = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    let flush_text = |buf: &mut String, out: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(buf)));
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        if b == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            if let Some(close_rel) = find_closing_ticks(&input[i + ticks..], ticks) {
                flush_text(&mut buf, &mut out);
                let code = &input[i + ticks..i + ticks + close_rel];
                out.push(InlineSpan::Code(code.trim().to_owned()));
                i += ticks + close_rel + ticks;
                continue;
            }
        }

        if b == b'['
            && let Some((label, url, next_i)) = parse_markdown_link(input, i)
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::Link { label, url });
            i = next_i;
            continue;
        }

        if (b == b'*' || b == b'_')
            && i + 1 < bytes.len()
            && bytes[i + 1] == b
            && let Some((inner, next_i)) = parse_delimited(input, i, &[b, b])
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::Bold(inner.to_owned()));
            i = next_i;
            continue;
        }

        if b == b'~'
            && i + 1 < bytes.len()
            && bytes[i + 1] == b'~'
            && let Some((inner, next_i)) = parse_delimited(input, i, b"~~")
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::Strike(inner.to_owned()));
            i = next_i;
            continue;
        }

        if (b == b'*' || (b == b'_' && is_word_boundary_before(input, i)))
            && let Some((inner, next_i)) = parse_single_emphasis(input, i, b)
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::Italic(inner.to_owned()));
            i = next_i;
            continue;
        }

        if b.is_ascii_digit()
            && let Some((end, ms)) = parse_timestamp_at(input, i)
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::TimestampPill {
                label: input[i..end].to_owned(),
                ms,
            });
            i = end;
            continue;
        }

        if (b == b'L' || b == b'#')
            && let Some((end, line_number)) = parse_line_pill_at(input, i)
        {
            flush_text(&mut buf, &mut out);
            out.push(InlineSpan::LinePill {
                label: input[i..end].to_owned(),
                line_number,
            });
            i = end;
            continue;
        }

        let ch = input[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    flush_text(&mut buf, &mut out);
    out
}

fn find_closing_ticks(rest: &str, ticks: usize) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            if run == ticks {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn parse_markdown_link(input: &str, start: usize) -> Option<(String, String, usize)> {
    let rest = &input[start + 1..];
    let close_bracket = rest.find(']')?;
    let label = &rest[..close_bracket];
    if label.is_empty() || label.contains('\n') || label.contains('[') {
        return None;
    }
    let after_bracket = &rest[close_bracket + 1..];
    let after_paren = after_bracket.strip_prefix('(')?;
    let close_paren = after_paren.find(')')?;
    let url = after_paren[..close_paren].trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.contains('\n') {
        return None;
    }
    let next_i = start + 1 + close_bracket + 1 + 1 + close_paren + 1;
    Some((label.to_owned(), url.to_owned(), next_i))
}

fn parse_delimited<'a>(input: &'a str, start: usize, delim: &[u8]) -> Option<(&'a str, usize)> {
    let dlen = delim.len();
    let rest = &input[start + dlen..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        return None;
    }
    let delim_str = std::str::from_utf8(delim).ok()?;
    let close = rest.find(delim_str)?;
    if close == 0 {
        return None;
    }
    let inner = &rest[..close];
    if inner.ends_with(char::is_whitespace) || inner.contains('\n') {
        return None;
    }
    Some((inner, start + dlen + close + dlen))
}

fn is_word_boundary_before(input: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    let prev = input[..pos].chars().next_back().unwrap();
    !prev.is_alphanumeric() && prev != '_'
}

fn parse_single_emphasis(input: &str, start: usize, marker: u8) -> Option<(&str, usize)> {
    let rest = &input[start + 1..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            return None;
        }
        if bytes[i] == marker {
            if i == 0 {
                return None;
            }
            if marker == b'_'
                && i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_alphanumeric() || bytes[i + 1] == b'_')
            {
                i += 1;
                continue;
            }
            let inner = &rest[..i];
            if inner.ends_with(char::is_whitespace) {
                return None;
            }
            return Some((inner, start + 1 + i + 1));
        }
        i += 1;
    }
    None
}

/// Parses an ASS/media timestamp at `pos` (`04:12.40`, `0:04:12.40`, `01:02:03.456`, `0:04:12`).
pub fn parse_timestamp_at(input: &str, pos: usize) -> Option<(usize, i64)> {
    let bytes = input.as_bytes();
    if pos > 0 {
        let prev = bytes[pos - 1];
        if prev.is_ascii_alphanumeric() || matches!(prev, b':' | b'.' | b'_' | b'/') {
            return None;
        }
    }

    let mut i = pos;
    let d1_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d1_len = i - d1_start;
    if !(1..=2).contains(&d1_len) || i >= bytes.len() || bytes[i] != b':' {
        return None;
    }
    let part1: i64 = input[d1_start..i].parse().ok()?;
    i += 1;

    let d2_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i - d2_start != 2 {
        return None;
    }
    let part2: i64 = input[d2_start..i].parse().ok()?;

    let (hours, minutes, seconds, has_hours) = if i < bytes.len() && bytes[i] == b':' {
        i += 1;
        let d3_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i - d3_start != 2 {
            return None;
        }
        let part3: i64 = input[d3_start..i].parse().ok()?;
        (part1, part2, part3, true)
    } else {
        (0, part1, part2, false)
    };

    if minutes >= 60 || seconds >= 60 {
        return None;
    }

    let frac_ms = if i < bytes.len()
        && bytes[i] == b'.'
        && i + 1 < bytes.len()
        && bytes[i + 1].is_ascii_digit()
    {
        i += 1;
        let f_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let f_len = i - f_start;
        if !(1..=3).contains(&f_len) {
            return None;
        }
        let raw: i64 = input[f_start..i].parse().ok()?;
        match f_len {
            1 => raw * 100,
            2 => raw * 10,
            _ => raw,
        }
    } else if has_hours {
        0
    } else {
        return None;
    };

    if i < bytes.len() {
        let next = bytes[i];
        if next.is_ascii_alphanumeric()
            || matches!(next, b':' | b'_')
            || (next == b'.' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            return None;
        }
    }

    let total_ms = (hours * 3600 + minutes * 60 + seconds) * 1000 + frac_ms;
    Some((i, total_ms))
}

/// Parses a 1-based subtitle line reference (`L142` or `#142`) at `pos`.
pub fn parse_line_pill_at(input: &str, pos: usize) -> Option<(usize, u32)> {
    let bytes = input.as_bytes();
    let prefix = *bytes.get(pos)?;
    if prefix != b'L' && prefix != b'#' {
        return None;
    }
    if pos > 0 {
        let prev = bytes[pos - 1];
        if prev.is_ascii_alphanumeric() || matches!(prev, b'_' | b'&' | b'\\' | b'#') {
            return None;
        }
    }
    let mut i = pos + 1;
    let d_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let d_len = i - d_start;
    if d_len == 0 || d_len > 5 {
        return None;
    }
    if i < bytes.len() {
        let next = bytes[i];
        if next.is_ascii_alphanumeric() || next == b'_' {
            return None;
        }
    }
    let line_number: u32 = input[d_start..i].parse().ok()?;
    if line_number == 0 {
        return None;
    }
    Some((i, line_number))
}

fn has_interactive_span(spans: &[InlineSpan]) -> bool {
    spans.iter().any(|span| {
        matches!(
            span,
            InlineSpan::Link { .. }
                | InlineSpan::TimestampPill { .. }
                | InlineSpan::LinePill { .. }
        )
    })
}

fn build_styled_text(spans: &[InlineSpan], cx: &gpui::App) -> StyledText {
    let roles = active_theme(cx).roles;
    let mut text = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();

    for span in spans {
        let start = text.len();
        match span {
            InlineSpan::Text(s) => text.push_str(s),
            InlineSpan::Bold(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..HighlightStyle::default()
                    },
                ));
            }
            InlineSpan::Italic(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        font_style: Some(FontStyle::Italic),
                        ..HighlightStyle::default()
                    },
                ));
            }
            InlineSpan::Strike(s) => {
                text.push_str(s);
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        strikethrough: Some(StrikethroughStyle {
                            thickness: px(1.0),
                            color: None,
                        }),
                        ..HighlightStyle::default()
                    },
                ));
            }
            InlineSpan::Code(s) => {
                text.push('\u{a0}');
                text.push_str(s);
                text.push('\u{a0}');
                highlights.push((
                    start..text.len(),
                    HighlightStyle {
                        background_color: Some(colour_to_rgba(roles.raised()).into()),
                        ..HighlightStyle::default()
                    },
                ));
            }
            InlineSpan::Link { label, .. }
            | InlineSpan::TimestampPill { label, .. }
            | InlineSpan::LinePill { label, .. } => {
                text.push_str(label);
            }
        }
    }

    StyledText::new(SharedString::from(text)).with_highlights(highlights)
}

impl TimelineView {
    pub(super) fn render_markdown_answer(
        &self,
        item_index: usize,
        raw: &str,
        streaming: bool,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = if streaming {
            format!("{raw} ▍")
        } else {
            raw.to_owned()
        };
        let blocks = parse_markdown(&content);
        let mut col = div()
            .id(("agentMarkdown", item_index))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .text_align_for(program_direction(cx));

        for (block_ix, block) in blocks.into_iter().enumerate() {
            col = col.child(self.render_markdown_block(item_index, block_ix, block, cx));
        }
        col.into_any_element()
    }

    fn render_markdown_block(
        &self,
        item_index: usize,
        block_ix: usize,
        block: MarkdownBlock,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let rtl = program_direction(cx) == LayoutDirection::Rtl;
        match block {
            MarkdownBlock::Heading { level, inlines } => {
                let role = if level <= 2 {
                    TypeRole::DIALOG_TITLE
                } else {
                    TypeRole::BODY_STRONG
                };
                div()
                    .w_full()
                    .pt(px(if level <= 2 { 4.0 } else { 2.0 }))
                    .type_role(role, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colour_to_rgba(roles.text()))
                    .child(self.render_inline_spans(item_index, block_ix, 0, &inlines, cx))
                    .into_any_element()
            }
            MarkdownBlock::Paragraph(inlines) => {
                self.render_inline_spans(item_index, block_ix, 0, &inlines, cx)
            }
            MarkdownBlock::BulletList(items) => {
                let mut list_el = div().w_full().flex().flex_col().gap(px(3.0));
                for (row_ix, spans) in items.into_iter().enumerate() {
                    list_el = list_el.child(
                        flow_row(cx)
                            .w_full()
                            .items_start()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .child(SharedString::from("•")),
                            )
                            .child(div().flex_1().min_w_0().child(self.render_inline_spans(
                                item_index,
                                block_ix,
                                row_ix + 1,
                                &spans,
                                cx,
                            ))),
                    );
                }
                list_el.into_any_element()
            }
            MarkdownBlock::OrderedList { start, items } => {
                let mut list_el = div().w_full().flex().flex_col().gap(px(3.0));
                for (row_ix, spans) in items.into_iter().enumerate() {
                    let num = start.saturating_add(row_ix as u32);
                    list_el = list_el.child(
                        flow_row(cx)
                            .w_full()
                            .items_start()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .child(SharedString::from(format!("{num}."))),
                            )
                            .child(div().flex_1().min_w_0().child(self.render_inline_spans(
                                item_index,
                                block_ix,
                                row_ix + 1,
                                &spans,
                                cx,
                            ))),
                    );
                }
                list_el.into_any_element()
            }
            MarkdownBlock::Blockquote(inlines) => div()
                .w_full()
                .py(px(2.0))
                .when(!rtl, |d| d.pl(px(10.0)).border_l_2())
                .when(rtl, |d| d.pr(px(10.0)).border_r_2())
                .border_color(colour_to_rgba(roles.line()))
                .text_color(colour_to_rgba(roles.muted()))
                .child(self.render_inline_spans(item_index, block_ix, 0, &inlines, cx))
                .into_any_element(),
            MarkdownBlock::Table { headers, rows } => {
                let line = colour_to_rgba(roles.line());
                let mut table = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .border_1()
                    .border_color(line)
                    .overflow_hidden();

                let mut header_row = flow_row(cx)
                    .w_full()
                    .bg(colour_to_rgba(roles.raised()))
                    .border_b_1()
                    .border_color(line)
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colour_to_rgba(roles.muted()));
                for (col_ix, cell) in headers.iter().enumerate() {
                    header_row =
                        header_row.child(div().flex_1().min_w_0().px(px(6.0)).py(px(4.0)).child(
                            self.render_inline_spans(item_index, block_ix, col_ix + 1, cell, cx),
                        ));
                }
                table = table.child(header_row);

                let col_count = headers.len();
                let row_count = rows.len();
                for (row_ix, row) in rows.into_iter().enumerate() {
                    let mut tr = flow_row(cx)
                        .w_full()
                        .bg(colour_to_rgba(roles.panel()))
                        .when(row_ix + 1 < row_count, |d| {
                            d.border_b_1().border_color(line)
                        });
                    for col_ix in 0..col_count {
                        let cell_el = match row.get(col_ix) {
                            Some(cell) => self.render_inline_spans(
                                item_index,
                                block_ix,
                                (row_ix + 2) * 32 + col_ix,
                                cell,
                                cx,
                            ),
                            None => div().into_any_element(),
                        };
                        tr = tr.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(6.0))
                                .py(px(4.0))
                                .child(cell_el),
                        );
                    }
                    table = table.child(tr);
                }
                table.into_any_element()
            }
            MarkdownBlock::CodeBlock {
                language,
                code,
                closed: _,
            } => self.render_code_block(item_index, block_ix, language.as_deref(), &code, cx),
            MarkdownBlock::HorizontalRule => div()
                .w_full()
                .h(px(1.0))
                .my(px(4.0))
                .bg(colour_to_rgba(roles.line()))
                .into_any_element(),
        }
    }

    fn render_code_block(
        &self,
        item_index: usize,
        block_ix: usize,
        language: Option<&str>,
        code: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let line = colour_to_rgba(roles.line());
        let lang_label = match language {
            Some(lang) if !lang.is_empty() => SharedString::from(lang.to_owned()),
            _ => tr_cx(cx, "agent-code-plain"),
        };
        let copy_key = (item_index, block_ix);
        let copied = self.copied_code_block == Some(copy_key);
        let copy_label = tr_cx(
            cx,
            if copied {
                "agent-code-copied"
            } else {
                "agent-copy-code"
            },
        );
        let code_for_copy = code.to_owned();
        let copy_id = ElementId::Name(format!("agentCodeCopy_{item_index}_{block_ix}").into());

        div()
            .id(ElementId::Name(
                format!("agentCodeBlock_{item_index}_{block_ix}").into(),
            ))
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(line)
            .overflow_hidden()
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_b_1()
                    .border_color(line)
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(lang_label),
                    )
                    .child(
                        Button::new(copy_id, copy_label)
                            .flat()
                            .icon("edit-copy")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    code_for_copy.clone(),
                                ));
                                this.copied_code_block = Some(copy_key);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .font_family(UiFont::mono_family(cx))
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.text()))
                    .text_left()
                    .child(SharedString::from(code.to_owned())),
            )
            .into_any_element()
    }

    fn render_inline_spans(
        &self,
        item_index: usize,
        block_ix: usize,
        sub_ix: usize,
        spans: &[InlineSpan],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !has_interactive_span(spans) {
            return div()
                .w_full()
                .min_w_0()
                .child(build_styled_text(spans, cx))
                .into_any_element();
        }

        let roles = active_theme(cx).roles;
        let accent = colour_to_rgba(roles.accent());
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let hover_bg = colour_to_rgba(roles.select());
        let mono = UiFont::mono_family(cx);

        let mut row = flow_row(cx)
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.0))
            .gap_y(px(2.0));

        let mut text_chunk: Vec<InlineSpan> = Vec::new();
        let flush_chunk = |chunk: &mut Vec<InlineSpan>, row: gpui::Div, cx: &gpui::App| {
            if chunk.is_empty() {
                return row;
            }
            let styled = build_styled_text(chunk, cx);
            chunk.clear();
            row.child(div().max_w_full().min_w_0().child(styled))
        };

        for (span_ix, span) in spans.iter().enumerate() {
            match span {
                InlineSpan::TimestampPill { label, ms } => {
                    row = flush_chunk(&mut text_chunk, row, cx);
                    let ms = *ms;
                    let mut args = FluentArgs::new();
                    args.set("arg1", label.clone());
                    let spoken = tr_fmt_cx(cx, "agent-seek-timestamp", &args);
                    let pill_id = ElementId::Name(
                        format!("agentTimePill_{item_index}_{block_ix}_{sub_ix}_{span_ix}").into(),
                    );
                    row = row.child(
                        div()
                            .id(pill_id)
                            .role(accesskit::Role::Button)
                            .aria_label(spoken)
                            .tab_index(0)
                            .flex_none()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(raised)
                            .border_1()
                            .border_color(border)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg).border_color(accent))
                            .font_family(mono.clone())
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(accent)
                            .child(SharedString::from(label.clone()))
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    this.dispatch_timeline_action(
                                        TimelineAction::SeekVideoMs(ms),
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }
                            }))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                if !matches!(event, ClickEvent::Keyboard(_)) {
                                    this.dispatch_timeline_action(
                                        TimelineAction::SeekVideoMs(ms),
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                InlineSpan::LinePill { label, line_number } => {
                    row = flush_chunk(&mut text_chunk, row, cx);
                    let line_number = *line_number;
                    let mut args = FluentArgs::new();
                    args.set("arg1", line_number.to_string());
                    let spoken = tr_fmt_cx(cx, "agent-select-line", &args);
                    let pill_id = ElementId::Name(
                        format!("agentLinePill_{item_index}_{block_ix}_{sub_ix}_{span_ix}").into(),
                    );
                    row = row.child(
                        div()
                            .id(pill_id)
                            .role(accesskit::Role::Button)
                            .aria_label(spoken)
                            .tab_index(0)
                            .flex_none()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(raised)
                            .border_1()
                            .border_color(border)
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg).border_color(accent))
                            .font_family(mono.clone())
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(accent)
                            .child(SharedString::from(label.clone()))
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    this.dispatch_timeline_action(
                                        TimelineAction::SelectGridLine { line_number },
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }
                            }))
                            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                                if !matches!(event, ClickEvent::Keyboard(_)) {
                                    this.dispatch_timeline_action(
                                        TimelineAction::SelectGridLine { line_number },
                                        cx,
                                    );
                                }
                            })),
                    );
                }
                InlineSpan::Link { label, url } => {
                    row = flush_chunk(&mut text_chunk, row, cx);
                    let target = url.clone();
                    let link_id = ElementId::Name(
                        format!("agentMdLink_{item_index}_{block_ix}_{sub_ix}_{span_ix}").into(),
                    );
                    row = row.child(
                        div()
                            .id(link_id)
                            .role(accesskit::Role::Link)
                            .aria_label(SharedString::from(label.clone()))
                            .flex_none()
                            .cursor_pointer()
                            .text_color(accent)
                            .hover(|s| s.underline())
                            .child(SharedString::from(label.clone()))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                                this.controller.open_link(&target);
                            })),
                    );
                }
                other => text_chunk.push(other.clone()),
            }
        }
        row = flush_chunk(&mut text_chunk, row, cx);
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_blocks_code_fences_tables_lists_and_excludes_pills_in_code() {
        let doc = "\
# Timing Pass

Check `04:12.40` and `L142` in code, then jump to 04:12.40 or 0:04:12.40 on L142 and #99.

- First **bold** item at 1:02:03.456
- Second *italic* item on L7

1. Step one
2. Step two

| Line | Time |
| --- | --- |
| L12 | 00:05.50 |

```lua
-- 04:12.40 and L142 and #99 inside code must stay raw
local t = '0:04:12.40'
```

> Quoted note with #42";

        let blocks = parse_markdown(doc);
        assert_eq!(blocks.len(), 7);
        assert_eq!(
            blocks[0],
            MarkdownBlock::Heading {
                level: 1,
                inlines: vec![InlineSpan::Text("Timing Pass".into())],
            }
        );

        let MarkdownBlock::Paragraph(para) = &blocks[1] else {
            panic!("expected paragraph");
        };
        assert!(para.contains(&InlineSpan::Code("04:12.40".into())));
        assert!(para.contains(&InlineSpan::Code("L142".into())));
        assert!(para.contains(&InlineSpan::TimestampPill {
            label: "04:12.40".into(),
            ms: 252_400,
        }));
        assert!(para.contains(&InlineSpan::TimestampPill {
            label: "0:04:12.40".into(),
            ms: 252_400,
        }));
        assert!(para.contains(&InlineSpan::LinePill {
            label: "L142".into(),
            line_number: 142,
        }));
        assert!(para.contains(&InlineSpan::LinePill {
            label: "#99".into(),
            line_number: 99,
        }));

        let MarkdownBlock::BulletList(bullets) = &blocks[2] else {
            panic!("expected bullet list");
        };
        assert_eq!(bullets.len(), 2);
        assert!(bullets[0].contains(&InlineSpan::Bold("bold".into())));
        assert!(bullets[0].contains(&InlineSpan::TimestampPill {
            label: "1:02:03.456".into(),
            ms: 3_723_456,
        }));
        assert!(bullets[1].contains(&InlineSpan::Italic("italic".into())));
        assert!(bullets[1].contains(&InlineSpan::LinePill {
            label: "L7".into(),
            line_number: 7,
        }));

        let MarkdownBlock::OrderedList { start, items } = &blocks[3] else {
            panic!("expected ordered list");
        };
        assert_eq!(*start, 1);
        assert_eq!(items.len(), 2);

        let MarkdownBlock::Table { headers, rows } = &blocks[4] else {
            panic!("expected table");
        };
        assert_eq!(headers.len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0][0],
            vec![InlineSpan::LinePill {
                label: "L12".into(),
                line_number: 12,
            }]
        );
        assert_eq!(
            rows[0][1],
            vec![InlineSpan::TimestampPill {
                label: "00:05.50".into(),
                ms: 5_500,
            }]
        );

        let MarkdownBlock::CodeBlock {
            language,
            code,
            closed,
        } = &blocks[5]
        else {
            panic!("expected code block");
        };
        assert_eq!(language.as_deref(), Some("lua"));
        assert!(*closed);
        assert!(code.contains("04:12.40 and L142 and #99"));

        let MarkdownBlock::Blockquote(quote) = &blocks[6] else {
            panic!("expected blockquote");
        };
        assert!(quote.contains(&InlineSpan::LinePill {
            label: "#42".into(),
            line_number: 42,
        }));
    }

    #[test]
    fn pill_parser_rejects_false_positives_and_handles_edge_cases() {
        assert_eq!(parse_timestamp_at("04:12.40.", 0), Some((8, 252_400)));
        assert_eq!(parse_timestamp_at("0:04:12", 0), Some((7, 252_000)));
        assert_eq!(parse_timestamp_at("04:12.5", 0), Some((7, 252_500)));
        assert_eq!(parse_timestamp_at("14:22", 0), None);
        assert_eq!(parse_timestamp_at("04:75.00", 0), None);
        assert_eq!(parse_timestamp_at("v04:12.40", 1), None);

        assert_eq!(parse_line_pill_at("L142.", 0), Some((4, 142)));
        assert_eq!(parse_line_pill_at("#142,", 0), Some((4, 142)));
        assert_eq!(parse_line_pill_at("L0", 0), None);
        assert_eq!(parse_line_pill_at("#0", 0), None);
        assert_eq!(parse_line_pill_at("fooL142", 3), None);
        assert_eq!(parse_line_pill_at("#112233", 0), None);
        assert_eq!(parse_line_pill_at("#123abc", 0), None);
        assert_eq!(parse_line_pill_at("&#142;", 1), None);
        assert_eq!(parse_line_pill_at("snake_case_name", 0), None);

        let streaming_fence = parse_markdown("```ass\nDialogue: 0,0:00:01.00");
        assert_eq!(
            streaming_fence,
            vec![MarkdownBlock::CodeBlock {
                language: Some("ass".into()),
                code: "Dialogue: 0,0:00:01.00".into(),
                closed: false,
            }]
        );

        assert_eq!(
            parse_markdown("## C#\n\n## Title ##"),
            vec![
                MarkdownBlock::Heading {
                    level: 2,
                    inlines: vec![InlineSpan::Text("C#".into())],
                },
                MarkdownBlock::Heading {
                    level: 2,
                    inlines: vec![InlineSpan::Text("Title".into())],
                },
            ]
        );
    }
}
