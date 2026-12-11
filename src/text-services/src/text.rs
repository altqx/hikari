use icu_segmenter::{GraphemeClusterSegmenter, LineSegmenter};

/// Locale-free Unicode case mapping and UAX #14 / grapheme break services.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextServices;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
    Lower,
    Upper,
    Title,
    Sentence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
}

impl TextServices {
    pub fn new() -> Self {
        Self
    }

    /// Full, locale-free Unicode uppercase mapping.
    pub fn upper(&self, text: &str) -> String {
        text.to_uppercase()
    }

    /// Full, locale-free Unicode lowercase mapping.
    pub fn lower(&self, text: &str) -> String {
        text.to_lowercase()
    }

    /// UAX #29 extended grapheme cluster boundaries as UTF-8 byte offsets (including `0` and `text.len()`).
    pub fn grapheme_boundaries(&self, text: &str) -> Vec<usize> {
        GraphemeClusterSegmenter::new().segment_str(text).collect()
    }

    /// UAX #14 line break opportunities (including Thai/CJK segmentation) filtered to grapheme boundaries,
    /// excluding `0` and `text.len()`.
    pub fn line_breaks(&self, text: &str) -> Vec<usize> {
        if text.is_empty() {
            return Vec::new();
        }
        let graphemes = self.grapheme_boundaries(text);
        let segmenter = LineSegmenter::new_auto(Default::default());
        segmenter
            .segment_str(text)
            .filter(|&at| at > 0 && at < text.len() && graphemes.binary_search(&at).is_ok())
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpanKind {
    Text,
    HardBreak,
    SoftBreak,
    HardSpace,
    HiddenOverride,
}

#[derive(Debug, Clone, Copy)]
struct Span {
    kind: SpanKind,
    raw_start: usize,
    raw_end: usize,
    display_start: usize,
    display_end: usize,
}

struct Projection {
    text: String,
    spans: Vec<Span>,
}

fn project_ass_text(raw: &str) -> Projection {
    let mut text = String::with_capacity(raw.len());
    let mut spans = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut text_start = 0;
    let mut text_disp_start = 0;

    let flush_text = |raw_start: usize,
                      raw_end: usize,
                      disp_start: usize,
                      disp_end: usize,
                      spans: &mut Vec<Span>| {
        if raw_end > raw_start {
            spans.push(Span {
                kind: SpanKind::Text,
                raw_start,
                raw_end,
                display_start: disp_start,
                display_end: disp_end,
            });
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel_close) = raw[i + 1..].find('}')
        {
            flush_text(text_start, i, text_disp_start, text.len(), &mut spans);
            let close = i + 1 + rel_close + 1;
            let disp = text.len();
            spans.push(Span {
                kind: SpanKind::HiddenOverride,
                raw_start: i,
                raw_end: close,
                display_start: disp,
                display_end: disp,
            });
            i = close;
            text_start = i;
            text_disp_start = text.len();
            continue;
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'N' | b'n' | b'h') {
            flush_text(text_start, i, text_disp_start, text.len(), &mut spans);
            let kind = match bytes[i + 1] {
                b'N' => SpanKind::HardBreak,
                b'n' => SpanKind::SoftBreak,
                _ => SpanKind::HardSpace,
            };
            let disp_start = text.len();
            let ch = match kind {
                SpanKind::HardBreak => '\n',
                SpanKind::SoftBreak => ' ',
                SpanKind::HardSpace => '\u{00A0}',
                _ => unreachable!(),
            };
            text.push(ch);
            spans.push(Span {
                kind,
                raw_start: i,
                raw_end: i + 2,
                display_start: disp_start,
                display_end: text.len(),
            });
            i += 2;
            text_start = i;
            text_disp_start = text.len();
            continue;
        }
        let ch = raw[i..].chars().next().unwrap();
        text.push(ch);
        i += ch.len_utf8();
    }
    flush_text(
        text_start,
        bytes.len(),
        text_disp_start,
        text.len(),
        &mut spans,
    );
    Projection { text, spans }
}

fn is_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n'..='\r')
}

fn is_white(ch: char) -> bool {
    is_space(ch) || ch == '\u{3000}'
}

fn is_flux_separator(ch: char) -> bool {
    is_space(ch)
        || matches!(
            ch,
            '`' | '~'
                | '!'
                | '@'
                | '#'
                | '$'
                | '%'
                | '^'
                | '&'
                | '*'
                | '('
                | ')'
                | '_'
                | '='
                | '+'
                | '['
                | ']'
                | '{'
                | '}'
                | ';'
                | ':'
                | '"'
                | '\\'
                | '|'
                | ','
                | '.'
                | '/'
                | '<'
                | '>'
                | '-'
        )
}

const LEAD_PUNCT: &[char] = &['\'', '‘', '“', '«', '‹', '„', '¿', '¡', '…'];
const TRAIL_PUNCT: &[char] = &['\'', '’', '”', '»', '›', '…'];
const SMALL_WORDS: &[&str] = &[
    "a", "an", "the", "at", "by", "for", "in", "of", "on", "to", "up", "and", "as", "but", "or",
    "nor", "via", "vs",
];

struct Cell {
    text: String,
    span: Option<usize>,
    run: usize,
}

struct Word {
    first: usize,
    last: usize,
    after_stop: bool,
}

fn cells_of(raw: &str, p: &Projection) -> Vec<Cell> {
    let mut cells = Vec::new();
    let mut run = 0usize;
    for (idx, span) in p.spans.iter().enumerate() {
        if span.kind != SpanKind::Text {
            run += 1;
        }
        match span.kind {
            SpanKind::Text => {
                for ch in raw[span.raw_start..span.raw_end].chars() {
                    cells.push(Cell {
                        text: ch.to_string(),
                        span: Some(idx),
                        run,
                    });
                }
            }
            SpanKind::HardBreak | SpanKind::SoftBreak | SpanKind::HardSpace => {
                cells.push(Cell {
                    text: " ".to_owned(),
                    span: None,
                    run,
                });
            }
            SpanKind::HiddenOverride => {}
        }
    }
    cells
}

fn rebuild(raw: &str, p: &Projection, cells: &[Cell]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut next = 0usize;
    for (idx, span) in p.spans.iter().enumerate() {
        if span.kind != SpanKind::Text {
            out.push_str(&raw[span.raw_start..span.raw_end]);
            continue;
        }
        while next < cells.len() && cells[next].span != Some(idx) {
            next += 1;
        }
        while next < cells.len() && cells[next].span == Some(idx) {
            out.push_str(&cells[next].text);
            next += 1;
        }
    }
    out
}

fn words_of(cells: &[Cell]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut stop = false;
    let mut i = 0;
    while i < cells.len() {
        let first_ch = cells[i].text.chars().next().unwrap_or('\0');
        if cells[i].span.is_none() || is_flux_separator(first_ch) {
            if cells[i].span.is_some() && matches!(first_ch, '.' | '!' | '?' | ':') {
                stop = true;
            }
            i += 1;
            continue;
        }
        let run = cells[i].run;
        let mut end = i;
        while end < cells.len()
            && cells[end].span.is_some()
            && cells[end].run == run
            && !is_flux_separator(cells[end].text.chars().next().unwrap_or('\0'))
        {
            end += 1;
        }
        let mut first = i;
        let mut last = end;
        while first < last
            && cells[first]
                .text
                .chars()
                .next()
                .is_some_and(|c| LEAD_PUNCT.contains(&c))
        {
            first += 1;
        }
        while last > first
            && cells[last - 1]
                .text
                .chars()
                .next()
                .is_some_and(|c| TRAIL_PUNCT.contains(&c))
        {
            last -= 1;
        }
        if first < last {
            words.push(Word {
                first,
                last,
                after_stop: stop,
            });
            stop = false;
        }
        i = end;
    }
    words
}

fn joined(cells: &[Cell], first: usize, last: usize) -> String {
    let mut out = String::new();
    for cell in &cells[first..last] {
        out.push_str(&cell.text);
    }
    out
}

fn replace_cells(cells: &mut [Cell], first: usize, last: usize, text: String) {
    cells[first].text = text;
    for cell in &mut cells[first + 1..last] {
        cell.text.clear();
    }
}

fn all_caps(cells: &[Cell], words: &[Word], s: &TextServices) -> bool {
    words.iter().all(|w| {
        let t = joined(cells, w.first, w.last);
        s.upper(&t) == t
    })
}

/// Applies locale-free case transformation to ASS text while preserving override blocks and escapes.
pub fn change_case(text: &str, kind: CaseKind, services: &TextServices) -> String {
    let p = project_ass_text(text);
    match kind {
        CaseKind::Upper | CaseKind::Lower => {
            let mut out = String::with_capacity(text.len());
            for span in &p.spans {
                let piece = &text[span.raw_start..span.raw_end];
                if span.kind == SpanKind::Text {
                    if kind == CaseKind::Upper {
                        out.push_str(&services.upper(piece));
                    } else {
                        out.push_str(&services.lower(piece));
                    }
                } else {
                    out.push_str(piece);
                }
            }
            out
        }
        CaseKind::Title => {
            let mut cells = cells_of(text, &p);
            let words = words_of(&cells);
            let caps = all_caps(&cells, &words, services);
            for (k, w) in words.iter().enumerate() {
                let word = joined(&cells, w.first, w.last);
                let lower = services.lower(&word);
                if SMALL_WORDS.contains(&lower.as_str())
                    && k > 0
                    && k + 1 < words.len()
                    && !w.after_stop
                {
                    replace_cells(&mut cells, w.first, w.last, lower);
                    continue;
                }
                let mut chars = word.chars();
                let Some(first_ch) = chars.next() else {
                    continue;
                };
                let first = first_ch.to_string();
                let mut rest = chars.as_str().to_owned();
                if caps {
                    rest = services.lower(&rest);
                } else if first == services.lower(&first) && rest != services.lower(&rest) {
                    continue;
                }
                let mut combined = services.upper(&first);
                combined.push_str(&rest);
                replace_cells(&mut cells, w.first, w.last, combined);
            }
            rebuild(text, &p, &cells)
        }
        CaseKind::Sentence => {
            let mut cells = cells_of(text, &p);
            let words = words_of(&cells);
            if all_caps(&cells, &words, services) {
                for cell in &mut cells {
                    if cell.span.is_some() {
                        cell.text = services.lower(&cell.text);
                    }
                }
            }
            let is_blank = |cells: &[Cell], idx: usize| {
                let ch = cells[idx].text.chars().next().unwrap_or('\0');
                if cells[idx].span.is_none() {
                    cells[idx].text == " "
                } else {
                    is_white(ch)
                }
            };
            let ends_lone_i = |cells: &[Cell], idx: usize| {
                idx >= cells.len()
                    || is_blank(cells, idx)
                    || cells[idx]
                        .text
                        .chars()
                        .next()
                        .is_some_and(|c| matches!(c, '\'' | '’' | '?' | '!' | '.' | ','))
            };
            let mut cap_next = true;
            let mut stop = false;
            let mut boundary = true;
            for i in 0..cells.len() {
                if is_blank(&cells, i) {
                    cap_next = cap_next || stop;
                    boundary = true;
                    continue;
                }
                let ch = cells[i].text.chars().next().unwrap_or('\0');
                let was_boundary = boundary;
                boundary = false;
                if cells[i].span.is_none() {
                    cap_next = false;
                    stop = false;
                    continue;
                }
                if matches!(ch, '.' | '?' | '!') {
                    stop = true;
                    cap_next = false;
                    continue;
                }
                if cap_next && matches!(ch, '"' | '\'' | '“' | '‘' | '«') {
                    continue;
                }
                if services.upper(&cells[i].text) != services.lower(&cells[i].text) {
                    if cap_next {
                        cells[i].text = services.upper(&cells[i].text);
                    } else if cells[i].text == "i" && was_boundary && ends_lone_i(&cells, i + 1) {
                        cells[i].text = "I".to_owned();
                    }
                }
                cap_next = false;
                stop = false;
            }
            rebuild(text, &p, &cells)
        }
    }
}

fn span_at(p: &Projection, display: usize) -> Option<&Span> {
    p.spans
        .iter()
        .find(|s| s.display_start <= display && display < s.display_end)
}

fn raw_offset(p: &Projection, display: usize) -> usize {
    for span in &p.spans {
        if span.display_start <= display && display < span.display_end {
            return match span.kind {
                SpanKind::Text => span.raw_start + (display - span.display_start),
                _ => span.raw_start,
            };
        }
    }
    p.spans.last().map_or(0, |s| s.raw_end)
}

#[derive(Debug, Clone, Copy)]
struct BreakPoint {
    raw_start: usize,
    raw_end: usize,
    display: usize,
}

fn break_points(p: &Projection, services: &TextServices) -> Vec<BreakPoint> {
    let mut out = Vec::new();
    let shown = &p.text;
    for d in services.line_breaks(shown) {
        if d == 0 || d >= shown.len() {
            continue;
        }
        let prev_char_start = shown[..d].char_indices().next_back().map_or(0, |(i, _)| i);
        let Some(prev) = span_at(p, prev_char_start) else {
            continue;
        };
        if matches!(prev.kind, SpanKind::HardBreak | SpanKind::HardSpace) {
            continue;
        }
        let (raw_start, raw_end) = if prev.kind == SpanKind::SoftBreak {
            (prev.raw_start, prev.raw_end)
        } else if shown[prev_char_start..d] == *" " {
            let start = prev.raw_start + (prev_char_start - prev.display_start);
            (start, start + 1)
        } else {
            let off = raw_offset(p, d);
            (off, off)
        };
        out.push(BreakPoint {
            raw_start,
            raw_end,
            display: d,
        });
    }
    out
}

fn apply_break(raw: &str, bp: BreakPoint) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push_str(&raw[..bp.raw_start]);
    out.push_str("\\N");
    out.push_str(&raw[bp.raw_end..]);
    out
}

fn slice_last_chars(text: &str, max_chars: usize) -> &str {
    let mut start = text.len();
    for (count, (idx, _)) in text.char_indices().rev().enumerate() {
        start = idx;
        if count + 1 >= max_chars {
            break;
        }
    }
    &text[start..]
}

fn slice_first_chars(text: &str, max_chars: usize) -> &str {
    let mut end = 0;
    for (count, (idx, ch)) in text.char_indices().enumerate() {
        if count >= max_chars {
            break;
        }
        end = idx + ch.len_utf8();
    }
    &text[..end]
}

fn remove_hard_breaks(
    raw: &str,
    p: &Projection,
    services: &TextServices,
    pick: impl Fn(&Span) -> bool,
) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut skip_spaces = false;
    for span in &p.spans {
        let mut piece = &raw[span.raw_start..span.raw_end];
        if span.kind == SpanKind::HardBreak && pick(span) {
            let spaced = out.ends_with(' ')
                || p.text[span.display_end..]
                    .chars()
                    .next()
                    .is_some_and(is_white);
            while out.ends_with(' ') {
                out.pop();
            }
            let left = slice_last_chars(&p.text[..span.display_start], 20);
            let right = slice_first_chars(&p.text[span.display_end..], 20);
            let mut needs_space = !left.is_empty() && !right.is_empty();
            if needs_space && !spaced {
                let mut both = String::with_capacity(left.len() + right.len());
                both.push_str(left);
                both.push_str(right);
                let ops = services.line_breaks(&both);
                needs_space = !ops.contains(&left.len());
            }
            if needs_space {
                out.push(' ');
            }
            skip_spaces = true;
            continue;
        }
        if skip_spaces && span.kind == SpanKind::Text {
            piece = piece.trim_start_matches(' ');
            if piece.is_empty() {
                continue;
            }
        }
        if span.kind != SpanKind::HiddenOverride {
            skip_spaces = false;
        }
        out.push_str(piece);
    }
    out
}

/// Removes all `\N` hard line breaks, inserting a space only where the script requires one.
pub fn remove_breaks(text: &str, services: &TextServices) -> String {
    let p = project_ass_text(text);
    remove_hard_breaks(text, &p, services, |_| true)
}

/// Moves the first `\N` to the next or previous UAX #14 break opportunity, or inserts one if absent.
pub fn move_break(text: &str, direction: Direction, services: &TextServices) -> String {
    let p = project_ass_text(text);
    let first_break = p.spans.iter().find(|s| s.kind == SpanKind::HardBreak);
    let current_display = first_break.map(|s| s.display_start);
    let cleaned = if let Some(hb) = first_break {
        let start = hb.raw_start;
        remove_hard_breaks(text, &p, services, |s| s.raw_start == start)
    } else {
        text.to_owned()
    };
    let clean_proj = project_ass_text(&cleaned);
    let points = break_points(&clean_proj, services);
    if points.is_empty() {
        return text.to_owned();
    }
    let chosen = match (current_display, direction) {
        (None, Direction::Right) => points.first().copied(),
        (None, Direction::Left) => points.last().copied(),
        (Some(cur), Direction::Right) => points.iter().find(|bp| bp.display > cur).copied(),
        (Some(cur), Direction::Left) => points.iter().rev().find(|bp| bp.display < cur).copied(),
    };
    match chosen {
        Some(bp) => apply_break(&cleaned, bp),
        None => cleaned,
    }
}

/// Removes existing `\N` breaks and inserts a single balanced `\N` at the break point closest to half width.
pub fn balanced_break(text: &str, services: &TextServices, width: impl Fn(&str) -> f64) -> String {
    let cleaned = remove_breaks(text, services);
    let p = project_ass_text(&cleaned);
    let points = break_points(&p, services);
    if points.is_empty() {
        return cleaned;
    }
    let total = width(&cleaned);
    let half = total * 0.5;
    let best = points
        .into_iter()
        .min_by(|a, b| {
            let da = (width(&cleaned[..a.raw_start]) - half).abs();
            let db = (width(&cleaned[..b.raw_start]) - half).abs();
            da.total_cmp(&db)
        })
        .unwrap();
    apply_break(&cleaned, best)
}
