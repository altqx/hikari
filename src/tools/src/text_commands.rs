use crate::perspective::TextMeasurePort;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{Line, LineId, SharedLine, StyleValues, decode_styles, style_raw_fields};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

const PROTECTED_MARKER: u16 = 0xFFFC;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpanKind {
    Text,
    HiddenOverride,
    HardBreak,
    SoftBreak,
    HardSpace,
    DrawingPayload,
    Malformed,
}

impl SpanKind {
    fn is_protected(self) -> bool {
        matches!(self, Self::DrawingPayload | Self::Malformed)
    }
}

#[derive(Clone, Copy)]
struct ProjectionSpan {
    raw_start: usize,
    raw_end: usize,
    display_start: usize,
    display_end: usize,
    kind: SpanKind,
}

struct Projection {
    text: Vec<u16>,
    spans: Vec<ProjectionSpan>,
}

fn is_high_surrogate(c: u16) -> bool {
    (0xD800..=0xDBFF).contains(&c)
}

fn is_low_surrogate(c: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&c)
}

fn drawing_after(tag: &[u16], mut drawing: bool) -> bool {
    let mut depth = 0i32;
    let mut i = 0;
    while i < tag.len() {
        if tag[i] == b'(' as u16 {
            depth += 1;
        } else if tag[i] == b')' as u16 {
            depth = (depth - 1).max(0);
        } else if tag[i] == b'\\' as u16
            && depth == 0
            && i + 1 < tag.len()
            && tag[i + 1] == b'p' as u16
        {
            let mut j = i + 2;
            let mut value: i64 = 0;
            let mut digits = false;
            while j < tag.len() && tag[j] >= b'0' as u16 && tag[j] <= b'9' as u16 {
                value = value.saturating_mul(10) + (tag[j] - b'0' as u16) as i64;
                digits = true;
                j += 1;
            }
            if digits {
                drawing = value != 0;
            }
        }
        i += 1;
    }
    drawing
}

fn project_u16(raw: &[u16]) -> Projection {
    let mut text = Vec::new();
    let mut spans = Vec::new();
    let mut i = 0;
    let mut drawing = false;
    while i < raw.len() {
        let begin = i;
        let kind;
        if raw[i] == b'{' as u16 {
            match raw[i + 1..].iter().position(|&c| c == b'}' as u16) {
                None => {
                    i = raw.len();
                    kind = SpanKind::Malformed;
                }
                Some(rel) => {
                    let close = i + 1 + rel;
                    if raw[i + 1..close].contains(&(b'{' as u16)) {
                        i = close + 1;
                        kind = SpanKind::Malformed;
                    } else {
                        i = close + 1;
                        kind = SpanKind::HiddenOverride;
                        drawing = drawing_after(&raw[begin..i], drawing);
                    }
                }
            }
        } else if drawing {
            match raw[i..].iter().position(|&c| c == b'{' as u16) {
                Some(rel) => i += rel,
                None => i = raw.len(),
            }
            kind = SpanKind::DrawingPayload;
        } else if raw[i] == b'}' as u16 {
            i += 1;
            kind = SpanKind::Malformed;
        } else if raw[i] == b'\\' as u16
            && i + 1 < raw.len()
            && matches!(raw[i + 1], 0x4E | 0x6E | 0x68)
        {
            kind = match raw[i + 1] {
                0x4E => SpanKind::HardBreak,
                0x6E => SpanKind::SoftBreak,
                _ => SpanKind::HardSpace,
            };
            i += 2;
        } else {
            let step =
                if is_high_surrogate(raw[i]) && i + 1 < raw.len() && is_low_surrogate(raw[i + 1]) {
                    2
                } else {
                    1
                };
            i += step;
            kind = SpanKind::Text;
        }
        let display_start = text.len();
        match kind {
            SpanKind::Text => text.extend_from_slice(&raw[begin..i]),
            SpanKind::HiddenOverride => {}
            SpanKind::HardBreak => text.push(b'\n' as u16),
            SpanKind::SoftBreak => text.push(b' ' as u16),
            SpanKind::HardSpace => text.push(0x00A0),
            SpanKind::DrawingPayload | SpanKind::Malformed => text.push(PROTECTED_MARKER),
        }
        spans.push(ProjectionSpan {
            raw_start: begin,
            raw_end: i,
            display_start,
            display_end: text.len(),
            kind,
        });
    }
    Projection { text, spans }
}

fn raw_offset(p: &Projection, display: usize, after_tags: bool) -> usize {
    let mut best: Option<usize> = None;
    for s in &p.spans {
        if s.display_start == display {
            best = Some(match best {
                Some(b) => {
                    if after_tags {
                        b.max(s.raw_start)
                    } else {
                        b.min(s.raw_start)
                    }
                }
                None => s.raw_start,
            });
        }
        if s.display_end == display {
            best = Some(match best {
                Some(b) => {
                    if after_tags {
                        b.max(s.raw_end)
                    } else {
                        b.min(s.raw_end)
                    }
                }
                None => s.raw_end,
            });
        }
        if s.display_start < display && display < s.display_end {
            return s.raw_start + (display - s.display_start);
        }
    }
    best.unwrap_or(0)
}

fn to_utf16(bytes: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let (mut cp, n) = if c < 0x80 {
            (c as u32, 1usize)
        } else if (c >> 5) == 0x6 {
            ((c & 0x1F) as u32, 2usize)
        } else if (c >> 4) == 0xE {
            ((c & 0x0F) as u32, 3usize)
        } else {
            ((c & 0x07) as u32, 4usize)
        };
        let mut k = 1;
        while k < n && i + k < bytes.len() {
            cp = (cp << 6) | (bytes[i + k] & 0x3F) as u32;
            k += 1;
        }
        i += n;
        if cp >= 0x10000 {
            cp -= 0x10000;
            out.push((0xD800 + (cp >> 10)) as u16);
            out.push((0xDC00 + (cp & 0x3FF)) as u16);
        } else {
            out.push(cp as u16);
        }
    }
    out
}

fn to_utf8(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let mut cp = units[i] as u32;
        if is_high_surrogate(units[i]) && i + 1 < units.len() && is_low_surrogate(units[i + 1]) {
            cp = 0x10000 + ((cp - 0xD800) << 10) + (units[i + 1] as u32 - 0xDC00);
            i += 1;
        }
        i += 1;
        if cp < 0x80 {
            out.push(cp as u8);
        } else if cp < 0x800 {
            out.push((0xC0 | (cp >> 6)) as u8);
            out.push((0x80 | (cp & 0x3F)) as u8);
        } else if cp < 0x10000 {
            out.push((0xE0 | (cp >> 12)) as u8);
            out.push((0x80 | ((cp >> 6) & 0x3F)) as u8);
            out.push((0x80 | (cp & 0x3F)) as u8);
        } else {
            out.push((0xF0 | (cp >> 18)) as u8);
            out.push((0x80 | ((cp >> 12) & 0x3F)) as u8);
            out.push((0x80 | ((cp >> 6) & 0x3F)) as u8);
            out.push((0x80 | (cp & 0x3F)) as u8);
        }
    }
    out
}

pub struct TextServices<'a> {
    pub upper: &'a dyn Fn(&[u16]) -> Vec<u16>,
    pub lower: &'a dyn Fn(&[u16]) -> Vec<u16>,
    pub line_breaks: &'a dyn Fn(&[u16]) -> Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
    Title,
    Sentence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Full,
    Half,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextCommand {
    InsertBalancedBreak,
    MoveBreakLeft,
    MoveBreakRight,
    RemoveBreaks,
    ToggleWrapStyle2,
    Lowercase,
    Uppercase,
    TitleCase,
    SentenceCase,
    FullWidth,
    HalfWidth,
    SwapAlternatives,
}

fn code_point_len(text: &[u16], at: usize) -> usize {
    if at + 1 < text.len() && is_high_surrogate(text[at]) {
        2
    } else {
        1
    }
}

fn is_space_u16(c: u16) -> bool {
    c == b' ' as u16 || c == b'\t' as u16 || (c >= b'\n' as u16 && c <= b'\r' as u16)
}

fn is_white_u16(c: u16) -> bool {
    is_space_u16(c) || c == 0x3000
}

fn span_at(p: &Projection, display: usize) -> Option<&ProjectionSpan> {
    p.spans
        .iter()
        .find(|s| s.display_start <= display && display < s.display_end)
}

struct Cell {
    text: Vec<u16>,
    span: Option<usize>,
    run: usize,
}

fn cells_of(raw: &[u16], p: &Projection) -> Vec<Cell> {
    let mut cells = Vec::new();
    let mut run = 0usize;
    for (i, s) in p.spans.iter().enumerate() {
        if s.kind != SpanKind::Text {
            run += 1;
        }
        match s.kind {
            SpanKind::Text => {
                let mut at = s.raw_start;
                while at < s.raw_end {
                    let n = code_point_len(raw, at).min(s.raw_end - at);
                    cells.push(Cell {
                        text: raw[at..at + n].to_vec(),
                        span: Some(i),
                        run,
                    });
                    at += n;
                }
            }
            SpanKind::HardBreak | SpanKind::SoftBreak | SpanKind::HardSpace => {
                cells.push(Cell {
                    text: vec![b' ' as u16],
                    span: None,
                    run,
                });
            }
            SpanKind::DrawingPayload | SpanKind::Malformed => {
                cells.push(Cell {
                    text: vec![PROTECTED_MARKER],
                    span: None,
                    run,
                });
            }
            SpanKind::HiddenOverride => {}
        }
    }
    cells
}

fn rebuild(raw: &[u16], p: &Projection, cells: &[Cell]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut next = 0usize;
    for (i, s) in p.spans.iter().enumerate() {
        if s.kind != SpanKind::Text {
            out.extend_from_slice(&raw[s.raw_start..s.raw_end]);
            continue;
        }
        while next < cells.len() && cells[next].span != Some(i) {
            next += 1;
        }
        while next < cells.len() && cells[next].span == Some(i) {
            out.extend_from_slice(&cells[next].text);
            next += 1;
        }
    }
    out
}

fn map_text_spans(
    raw: &[u16],
    p: &Projection,
    mut map: impl FnMut(&[u16]) -> Vec<u16>,
) -> Vec<u16> {
    let mut out = Vec::new();
    for s in &p.spans {
        let piece = &raw[s.raw_start..s.raw_end];
        if s.kind == SpanKind::Text {
            out.extend_from_slice(&map(piece));
        } else {
            out.extend_from_slice(piece);
        }
    }
    out
}

fn is_flux_separator(c: u16) -> bool {
    is_space_u16(c) || (c < 0x80 && b"`~!@#$%^&*()_=+[]{};:\"\\|,./<>-".contains(&(c as u8)))
}

fn is_lead_punct(text: &[u16]) -> bool {
    text.len() == 1
        && matches!(
            text[0],
            0x0027 | 0x2018 | 0x201C | 0x00AB | 0x2039 | 0x201E | 0x00BF | 0x00A1 | 0x2026
        )
}

fn is_trail_punct(text: &[u16]) -> bool {
    text.len() == 1 && matches!(text[0], 0x0027 | 0x2019 | 0x201D | 0x00BB | 0x203A | 0x2026)
}

fn is_small_word(text: &[u16]) -> bool {
    const SMALL: [&str; 18] = [
        "a", "an", "the", "at", "by", "for", "in", "of", "on", "to", "up", "and", "as", "but",
        "or", "nor", "via", "vs",
    ];
    if text.len() > 3 || text.iter().any(|&c| c >= 0x80) {
        return false;
    }
    let mut buf = [0u8; 3];
    for (i, &c) in text.iter().enumerate() {
        buf[i] = c as u8;
    }
    let s = std::str::from_utf8(&buf[..text.len()]).unwrap_or("");
    SMALL.contains(&s)
}

struct Word {
    first: usize,
    last: usize,
    after_stop: bool,
}

fn words_of(cells: &[Cell]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut stop = false;
    let mut i = 0;
    while i < cells.len() {
        let c = &cells[i];
        if c.span.is_none() || is_flux_separator(c.text[0]) {
            if c.span.is_some() && matches!(u8::try_from(c.text[0]), Ok(b'.' | b'!' | b'?' | b':'))
            {
                stop = true;
            }
            i += 1;
            continue;
        }
        let mut end = i;
        while end < cells.len()
            && cells[end].span.is_some()
            && cells[end].run == c.run
            && !is_flux_separator(cells[end].text[0])
        {
            end += 1;
        }
        let mut first = i;
        let mut last = end;
        while first < last && is_lead_punct(&cells[first].text) {
            first += 1;
        }
        while last > first && is_trail_punct(&cells[last - 1].text) {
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

fn joined_cells(cells: &[Cell], first: usize, last: usize) -> Vec<u16> {
    let mut out = Vec::new();
    for cell in &cells[first..last] {
        out.extend_from_slice(&cell.text);
    }
    out
}

fn replace_cells(cells: &mut [Cell], first: usize, last: usize, text: Vec<u16>) {
    cells[first].text = text;
    for cell in &mut cells[first + 1..last] {
        cell.text.clear();
    }
}

fn all_caps(cells: &[Cell], words: &[Word], s: &TextServices<'_>) -> bool {
    words.iter().all(|w| {
        let t = joined_cells(cells, w.first, w.last);
        (s.upper)(&t) == t
    })
}

fn title_case(cells: &mut [Cell], s: &TextServices<'_>) {
    let words = words_of(cells);
    let caps = all_caps(cells, &words, s);
    for (k, w) in words.iter().enumerate() {
        let word = joined_cells(cells, w.first, w.last);
        let lower = (s.lower)(&word);
        if is_small_word(&lower) && k > 0 && k + 1 < words.len() && !w.after_stop {
            replace_cells(cells, w.first, w.last, lower);
            continue;
        }
        let split = code_point_len(&word, 0);
        let first = &word[..split];
        let mut rest = word[split..].to_vec();
        if caps {
            rest = (s.lower)(&rest);
        } else if first == (s.lower)(first).as_slice() && rest != (s.lower)(&rest) {
            continue;
        }
        let mut out = (s.upper)(first);
        out.extend_from_slice(&rest);
        replace_cells(cells, w.first, w.last, out);
    }
}

fn is_cased(c: &[u16], s: &TextServices<'_>) -> bool {
    (s.upper)(c) != (s.lower)(c)
}

fn sentence_case(cells: &mut [Cell], s: &TextServices<'_>) {
    let words = words_of(cells);
    if all_caps(cells, &words, s) {
        for c in cells.iter_mut() {
            if c.span.is_some() {
                c.text = (s.lower)(&c.text);
            }
        }
    }
    let is_blank = |cell: &Cell| -> bool {
        if cell.span.is_none() {
            cell.text == [b' ' as u16]
        } else {
            is_white_u16(cell.text[0])
        }
    };
    let ends_lone_i = |cells: &[Cell], i: usize| -> bool {
        i >= cells.len()
            || is_blank(&cells[i])
            || matches!(
                cells[i].text[0],
                0x0027 | 0x2019 | 0x003F | 0x0021 | 0x002E | 0x002C
            )
    };
    let mut cap_next = true;
    let mut stop = false;
    let mut boundary = true;
    for i in 0..cells.len() {
        if is_blank(&cells[i]) {
            cap_next = cap_next || stop;
            boundary = true;
            continue;
        }
        let ch = cells[i].text[0];
        let was_boundary = boundary;
        boundary = false;
        if cells[i].span.is_none() {
            cap_next = false;
            stop = false;
            continue;
        }
        if matches!(ch, 0x2E | 0x3F | 0x21) {
            stop = true;
            cap_next = false;
            continue;
        }
        if cap_next && matches!(ch, 0x0022 | 0x0027 | 0x201C | 0x2018 | 0x00AB) {
            continue;
        }
        if is_cased(&cells[i].text, s) {
            if cap_next {
                cells[i].text = (s.upper)(&cells[i].text);
            } else if cells[i].text == [b'i' as u16] && was_boundary && ends_lone_i(cells, i + 1) {
                cells[i].text = vec![b'I' as u16];
            }
        }
        cap_next = false;
        stop = false;
    }
}

fn full_width_of(c: u16) -> u16 {
    match c {
        0x0022 => 0x201D,
        0x0027 => 0x2019,
        0x0060 => 0x2018,
        0x0021..=0x007E => c + 0xFEE0,
        _ => c,
    }
}

fn half_width_of(c: u16) -> u16 {
    match c {
        0x3000 => b' ' as u16,
        0xFF3C | 0xFF5B | 0xFF5D => c,
        0xFF01..=0xFF5E => c - 0xFEE0,
        _ => c,
    }
}

fn replace_all_lua1(t: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        if t[i..].starts_with(b"{*}")
            && let Some(open_rel) = memchr::memchr(b'{', &t[i + 3..])
        {
            let open = i + 3 + open_rel;
            if t[open..].starts_with(b"{*")
                && let Some(close_rel) = memchr::memchr(b'}', &t[open + 2..])
            {
                let close = open + 2 + close_rel;
                let a = &t[i + 3..open];
                let b = &t[open + 2..close];
                out.extend_from_slice(b"{*}");
                out.extend_from_slice(b);
                out.extend_from_slice(b"{*");
                out.extend_from_slice(a);
                out.push(b'}');
                i = close + 1;
                continue;
            }
        }
        out.push(t[i]);
        i += 1;
    }
    out
}

fn replace_all_lua2(t: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        if t[i..].starts_with(b"{**")
            && let Some(close_rel) = memchr::memchr(b'}', &t[i + 3..])
            && close_rel > 0
        {
            let close = i + 3 + close_rel;
            out.extend_from_slice(b"{*}");
            out.extend_from_slice(&t[i + 3..close]);
            out.extend_from_slice(b"{*}");
            i = close + 1;
            continue;
        }
        out.push(t[i]);
        i += 1;
    }
    out
}

fn replace_all_plain(t: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        if t[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(t[i]);
            i += 1;
        }
    }
    out
}

#[derive(Clone, Copy)]
struct BreakPoint {
    raw_start: usize,
    raw_end: usize,
    display: usize,
    before: u16,
}

fn break_points(p: &Projection, s: &TextServices<'_>) -> Vec<BreakPoint> {
    let mut out = Vec::new();
    let shown = &p.text;
    for d in (s.line_breaks)(shown) {
        if d == 0 || d >= shown.len() {
            continue;
        }
        let Some(prev) = span_at(p, d - 1) else {
            continue;
        };
        let next = span_at(p, d);
        if prev.kind.is_protected()
            || next.is_some_and(|n| n.kind.is_protected())
            || prev.kind == SpanKind::HardBreak
            || prev.kind == SpanKind::HardSpace
        {
            continue;
        }
        let mut before = d - 1;
        while before > 0 && is_white_u16(shown[before]) {
            before -= 1;
        }
        let (raw_start, raw_end) = if prev.kind == SpanKind::SoftBreak {
            (prev.raw_start, prev.raw_end)
        } else if shown[d - 1] == b' ' as u16 {
            let start = prev.raw_start + (d - 1 - prev.display_start);
            (start, start + 1)
        } else {
            let off = raw_offset(p, d, false);
            (off, off)
        };
        out.push(BreakPoint {
            raw_start,
            raw_end,
            display: d,
            before: shown[before],
        });
    }
    out
}

fn apply_break(raw: &[u16], bp: BreakPoint) -> Vec<u16> {
    let mut out = Vec::with_capacity(raw.len() + 2);
    out.extend_from_slice(&raw[..bp.raw_start]);
    out.push(b'\\' as u16);
    out.push(b'N' as u16);
    out.extend_from_slice(&raw[bp.raw_end..]);
    out
}

fn ink_before(shown: &[u16], end: usize) -> usize {
    shown[..end].iter().filter(|&&c| !is_white_u16(c)).count()
}

fn ink_at(p: &Projection, bp: BreakPoint) -> usize {
    let mut end = bp.display;
    while end > 0 && is_white_u16(p.text[end - 1]) {
        end -= 1;
    }
    ink_before(&p.text, end)
}

fn remove_hard_breaks(
    raw: &[u16],
    p: &Projection,
    s: &TextServices<'_>,
    pick: impl Fn(usize, &ProjectionSpan) -> bool,
) -> Vec<u16> {
    let mut out = Vec::new();
    let mut skip_spaces = false;
    for (idx, span) in p.spans.iter().enumerate() {
        let mut piece = &raw[span.raw_start..span.raw_end];
        if span.kind == SpanKind::HardBreak && pick(idx, span) {
            let spaced = out.last() == Some(&(b' ' as u16))
                || (span.display_end < p.text.len() && is_white_u16(p.text[span.display_end]));
            while out.last() == Some(&(b' ' as u16)) {
                out.pop();
            }
            let left_start = span.display_start.saturating_sub(20);
            let left = &p.text[left_start..span.display_start];
            let right_end = (span.display_end + 20).min(p.text.len());
            let right = &p.text[span.display_end..right_end];
            let mut needs_space = !left.is_empty() && !right.is_empty();
            if needs_space && !spaced {
                let mut both = Vec::with_capacity(left.len() + right.len());
                both.extend_from_slice(left);
                both.extend_from_slice(right);
                let ops = (s.line_breaks)(&both);
                needs_space = !ops.contains(&left.len());
            }
            if needs_space {
                out.push(b' ' as u16);
            }
            skip_spaces = true;
            continue;
        }
        if skip_spaces && span.kind == SpanKind::Text {
            while piece.first() == Some(&(b' ' as u16)) {
                piece = &piece[1..];
            }
            if piece.is_empty() {
                continue;
            }
        }
        if span.kind != SpanKind::HiddenOverride {
            skip_spaces = false;
        }
        out.extend_from_slice(piece);
    }
    out
}

fn start_block_end(text: &[u8]) -> Option<usize> {
    if text.first() != Some(&b'{') {
        return None;
    }
    memchr::memchr(b'}', text)
}

fn wrap_tags(text: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let Some(end) = start_block_end(text) else {
        return out;
    };
    let mut i = 0;
    while i + 2 <= end {
        if &text[i..i + 2] == b"\\q" {
            let mut digits = i + 2;
            while digits < end && text[digits].is_ascii_digit() {
                digits += 1;
            }
            if digits > i + 2 {
                out.push((i, digits - i));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// Changes letter case on visible text spans, leaving override blocks, escapes, and drawings untouched.
pub fn change_case(text: &[u8], kind: Case, services: &TextServices<'_>) -> Vec<u8> {
    let raw = to_utf16(text);
    let p = project_u16(&raw);
    match kind {
        Case::Lower => to_utf8(&map_text_spans(&raw, &p, services.lower)),
        Case::Upper => to_utf8(&map_text_spans(&raw, &p, services.upper)),
        Case::Title => {
            let mut cells = cells_of(&raw, &p);
            title_case(&mut cells, services);
            to_utf8(&rebuild(&raw, &p, &cells))
        }
        Case::Sentence => {
            let mut cells = cells_of(&raw, &p);
            sentence_case(&mut cells, services);
            to_utf8(&rebuild(&raw, &p, &cells))
        }
    }
}

/// Converts visible text between full-width and half-width without corrupting tags, breaks, or drawings.
pub fn change_width(text: &[u8], width: Width) -> Vec<u8> {
    let raw = to_utf16(text);
    let p = project_u16(&raw);
    to_utf8(&map_text_spans(&raw, &p, |piece| {
        piece
            .iter()
            .map(|&c| match width {
                Width::Full => full_width_of(c),
                Width::Half => half_width_of(c),
            })
            .collect()
    }))
}

/// Flux.DialogSwapper's three replacements with the `*` delimiter.
pub fn swap_alternatives(text: &[u8]) -> Vec<u8> {
    let step1 = replace_all_lua1(text);
    let step2 = replace_all_lua2(&step1);
    replace_all_plain(&step2, b"{*}{*", b"{**")
}

/// Removes all `\N` hard line breaks, collapsing adjacent spaces cleanly.
pub fn remove_breaks(text: &[u8], services: &TextServices<'_>) -> Vec<u8> {
    let raw = to_utf16(text);
    let p = project_u16(&raw);
    to_utf8(&remove_hard_breaks(&raw, &p, services, |_, _| true))
}

/// Moves the first `\N` one word left or right; inserts at the first/last break when none exists.
pub fn move_break(text: &[u8], direction: Direction, services: &TextServices<'_>) -> Vec<u8> {
    let raw = to_utf16(text);
    let p = project_u16(&raw);
    let first_idx = p.spans.iter().position(|s| s.kind == SpanKind::HardBreak);
    let (ink, base) = match first_idx {
        Some(idx) => {
            let ink_val = ink_before(&p.text, p.spans[idx].display_start);
            let b = remove_hard_breaks(&raw, &p, services, |i, _| i == idx);
            (Some(ink_val), b)
        }
        None => (None, raw),
    };
    let q = project_u16(&base);
    let points = break_points(&q, services);
    let target = match direction {
        Direction::Right => points
            .iter()
            .find(|&&bp| ink.is_none_or(|k| ink_at(&q, bp) > k))
            .copied(),
        Direction::Left => points
            .iter()
            .rfind(|&&bp| ink.is_none_or(|k| ink_at(&q, bp) < k))
            .copied(),
    };
    match target {
        Some(bp) => to_utf8(&apply_break(&base, bp)),
        None => {
            if ink.is_some() {
                to_utf8(&base)
            } else {
                text.to_vec()
            }
        }
    }
}

/// Inserts a balanced `\N` break minimizing half-width difference, preferring nearby punctuation within 10% of full width.
pub fn balanced_break(
    text: &[u8],
    services: &TextServices<'_>,
    mut width: impl FnMut(&[u8]) -> f64,
) -> Vec<u8> {
    let base = to_utf16(&remove_breaks(text, services));
    let p = project_u16(&base);
    let points = break_points(&p, services);
    if points.is_empty() {
        return text.to_vec();
    }
    let full = width(&to_utf8(&base));
    let mut best: Option<(BreakPoint, f64)> = None;
    let mut best_punct: Option<(BreakPoint, f64)> = None;
    for bp in points {
        let left = width(&to_utf8(&base[..bp.raw_start]));
        let right = full - width(&to_utf8(&base[..bp.raw_end]));
        let diff = (left - right).abs();
        if best.is_none_or(|(_, d)| diff < d) {
            best = Some((bp, diff));
        }
        let is_punct = matches!(
            bp.before,
            0x002E
                | 0x002C
                | 0x003F
                | 0x0021
                | 0x003A
                | 0x003B
                | 0x3002
                | 0x3001
                | 0xFF0C
                | 0xFF1F
                | 0xFF01
                | 0xFF1A
                | 0xFF1B
        );
        if is_punct && best_punct.is_none_or(|(_, d)| diff < d) {
            best_punct = Some((bp, diff));
        }
    }
    let best = best.unwrap();
    let chosen = match best_punct {
        Some((bp, diff)) if diff - best.1 <= 0.10 * full => bp,
        _ => best.0,
    };
    to_utf8(&apply_break(&base, chosen))
}

/// True when the start override block contains `\q2`.
pub fn has_wrap_style2(text: &[u8]) -> bool {
    wrap_tags(text)
        .into_iter()
        .any(|(at, len)| &text[at..at + len] == b"\\q2")
}

/// Sets or clears `\q2` in the start override block.
pub fn set_wrap_style2(text: &[u8], on: bool) -> Vec<u8> {
    let mut out = text.to_vec();
    let tags = wrap_tags(text);
    if on {
        if has_wrap_style2(text) {
            return out;
        }
        if let Some(&(at, len)) = tags.last() {
            out.splice(at..at + len, b"\\q2".iter().copied());
            return out;
        }
        if start_block_end(text).is_some() {
            out.splice(1..1, b"\\q2".iter().copied());
            return out;
        }
        let mut prefixed = Vec::with_capacity(out.len() + 5);
        prefixed.extend_from_slice(b"{\\q2}");
        prefixed.extend_from_slice(&out);
        return prefixed;
    }
    for &(at, len) in tags.iter().rev() {
        if &out[at..at + len] == b"\\q2" {
            out.drain(at..at + len);
        }
    }
    if out.starts_with(b"{}") {
        out.drain(0..2);
    }
    out
}

/// Measures raw ASS text width in `style`, applying inline `\fscx`, `\fscy`, `\fsp`, `\fs`, `\fn`, `\b`, `\i`.
pub fn tagged_text_width(
    measure: &mut dyn TextMeasurePort,
    style: &StyleValues,
    text: &[u8],
) -> f64 {
    let mut fields: Vec<String> = style_raw_fields(style)
        .into_iter()
        .map(|f| String::from_utf8_lossy(&f).into_owned())
        .collect();
    let mut full_width = 0.0f64;
    let tokens = hikari_override_tags::tokenize_bytes(text);
    let mut in_block = false;
    for tok in tokens {
        match tok.kind {
            hikari_override_tags::TokenKind::BlockOpen => in_block = true,
            hikari_override_tags::TokenKind::BlockClose => in_block = false,
            hikari_override_tags::TokenKind::PlainText if !in_block => {
                let piece = String::from_utf8_lossy(tok.span.as_bytes(text));
                if let Some(e) = measure.measure(&fields, &piece) {
                    full_width += e.width;
                }
            }
            hikari_override_tags::TokenKind::Tag {
                name, value_span, ..
            } => {
                let v = String::from_utf8_lossy(value_span.as_bytes(text)).into_owned();
                match name {
                    hikari_override_tags::TagName::Fscx => fields[11] = v,
                    hikari_override_tags::TagName::Fscy => fields[12] = v,
                    hikari_override_tags::TagName::Fsp => fields[13] = v,
                    hikari_override_tags::TagName::Fs => fields[2] = v,
                    hikari_override_tags::TagName::Fn => fields[1] = v,
                    hikari_override_tags::TagName::B => {
                        fields[7] = if v == "1" { "-1" } else { "0" }.to_owned();
                    }
                    hikari_override_tags::TagName::I => {
                        fields[8] = if v == "1" { "-1" } else { "0" }.to_owned();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    full_width
}

fn undo_name(command: TextCommand) -> &'static [u8] {
    match command {
        TextCommand::InsertBalancedBreak => b"Insert balanced line break",
        TextCommand::MoveBreakLeft => b"Move line break left",
        TextCommand::MoveBreakRight => b"Move line break right",
        TextCommand::RemoveBreaks => b"Remove line breaks",
        TextCommand::ToggleWrapStyle2 => b"Wrap at line breaks only",
        TextCommand::Lowercase => b"lowercase",
        TextCommand::Uppercase => b"UPPERCASE",
        TextCommand::TitleCase => b"Title Case",
        TextCommand::SentenceCase => b"Sentence case",
        TextCommand::FullWidth => b"Full-width",
        TextCommand::HalfWidth => b"Half-width",
        TextCommand::SwapAlternatives => b"Swap dialogue alternatives",
    }
}

fn edited_text(line: &Line) -> &[u8] {
    if line.translation().is_empty() {
        &line.text
    } else {
        line.translation()
    }
}

/// True when the shown selection is non-empty and every line has `\q2` in its start block.
pub fn selection_wraps_at_breaks_only(
    session: &DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> bool {
    let mut any = false;
    for line in session.document().lines() {
        if !session.selection().selected.contains(&line.id) || visible.is_some_and(|v| !v(line.id))
        {
            continue;
        }
        any = true;
        if !has_wrap_style2(edited_text(line)) {
            return false;
        }
    }
    any
}

/// Runs a text command across every shown selected line as one undo step.
pub fn run(
    session: &mut DocumentSession,
    command: TextCommand,
    services: &TextServices<'_>,
    measure: &mut dyn TextMeasurePort,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let selected: Vec<SharedLine> = session
        .document()
        .lines()
        .filter(|l| session.selection().selected.contains(&l.id) && visible.is_none_or(|v| v(l.id)))
        .cloned()
        .collect();
    if selected.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let styles = decode_styles(session.document());
    let wrap_on = command == TextCommand::ToggleWrapStyle2
        && !selection_wraps_at_breaks_only(session, visible);
    struct Change {
        id: LineId,
        translation: bool,
        text: Vec<u8>,
        toggle_comment: bool,
    }
    let mut changes = Vec::new();
    for line in &selected {
        let text = edited_text(line);
        let next = match command {
            TextCommand::InsertBalancedBreak => {
                let style = styles
                    .iter()
                    .find(|s| s.name == line.style)
                    .or_else(|| styles.first());
                match style {
                    Some(st) => balanced_break(text, services, |prefix| {
                        tagged_text_width(measure, st, prefix)
                    }),
                    None => text.to_vec(),
                }
            }
            TextCommand::MoveBreakLeft => move_break(text, Direction::Left, services),
            TextCommand::MoveBreakRight => move_break(text, Direction::Right, services),
            TextCommand::RemoveBreaks => remove_breaks(text, services),
            TextCommand::ToggleWrapStyle2 => set_wrap_style2(text, wrap_on),
            TextCommand::Lowercase => change_case(text, Case::Lower, services),
            TextCommand::Uppercase => change_case(text, Case::Upper, services),
            TextCommand::TitleCase => change_case(text, Case::Title, services),
            TextCommand::SentenceCase => change_case(text, Case::Sentence, services),
            TextCommand::FullWidth => change_width(text, Width::Full),
            TextCommand::HalfWidth => change_width(text, Width::Half),
            TextCommand::SwapAlternatives => swap_alternatives(text),
        };
        let toggle = command == TextCommand::SwapAlternatives && line.effect == b"***";
        if next.as_slice() != text || toggle {
            changes.push(Change {
                id: line.id,
                translation: !line.translation().is_empty(),
                text: next,
                toggle_comment: toggle,
            });
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    let touches: BTreeSet<LineId> = changes.iter().map(|c| c.id).collect();
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run_on_unlocked(Command {
        name: undo_name(command).to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            for c in changes {
                let Some(existing) = d.line(c.id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                if c.translation {
                    next.set_translation(c.text);
                } else {
                    next.text = c.text;
                }
                if c.toggle_comment {
                    next.comment = !next.comment;
                }
                next.edited = true;
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })
}

fn tags_only(text: &[u8]) -> Vec<u8> {
    let raw = to_utf16(text);
    let p = project_u16(&raw);
    let mut kept = Vec::new();
    for span in &p.spans {
        let piece = &raw[span.raw_start..span.raw_end];
        let closed_block =
            piece.first() == Some(&(b'{' as u16)) && piece.last() == Some(&(b'}' as u16));
        if span.kind == SpanKind::HiddenOverride
            || span.kind == SpanKind::DrawingPayload
            || (span.kind == SpanKind::Malformed && closed_block)
        {
            kept.extend_from_slice(piece);
        }
    }
    to_utf8(&kept)
}

fn replace_shown_selected_text(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
    name: &[u8],
    new_text: impl Fn(&[u8]) -> Vec<u8>,
) -> Result<(), CommandRefusal> {
    let mut updates: BTreeMap<LineId, Vec<u8>> = BTreeMap::new();
    for line in session.document().lines() {
        if session.selection().selected.contains(&line.id) && visible.is_none_or(|v| v(line.id)) {
            updates.insert(line.id, new_text(&line.text));
        }
    }
    if updates.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = updates.keys().copied().collect();
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run_on_unlocked(Command {
        name: name.to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            for (id, text) in updates {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.text = text;
                next.edited = true;
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })
}

/// Empties `text` on every shown selected line in one `"Deleting text"` undo step.
pub fn delete_text(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    replace_shown_selected_text(session, visible, b"Deleting text", |_| Vec::new())
}

/// Strips non-tag text while keeping override blocks, comment blocks, and `\p` drawings in one undo step.
pub fn delete_text_keep_tags(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    replace_shown_selected_text(session, visible, b"Deleting text, keeping tags", tags_only)
}

/// Swaps the two selected lines and marks both changed.
pub fn swap_lines(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let mut rows = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if session.selection().selected.contains(&line.id) {
            rows.push(i);
        }
    }
    if rows.len() != 2 {
        return Err(CommandRefusal::Invalid);
    }
    let first_id = lines[rows[0]].id;
    let second_id = lines[rows[1]].id;
    let active_row = session
        .selection()
        .active
        .and_then(|a| lines.iter().position(|l| l.id == a));
    let after_second = lines.get(rows[1] + 1).map(|l| l.id);
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run(Command {
        name: b"Swapping lines".to_vec(),
        expected_revision: revision,
        touches: BTreeSet::from([first_id, second_id]),
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            if !d.move_line(second_id, Some(first_id)) || !d.move_line(first_id, after_second) {
                return false;
            }
            for id in [first_id, second_id] {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })?;
    let now: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let mut sel = Selection::default();
    sel.selected.insert(now[rows[0]]);
    sel.selected.insert(now[rows[1]]);
    if let Some(ar) = active_row
        && ar < now.len()
    {
        sel.active = Some(now[ar]);
        sel.anchor = Some(now[ar]);
    }
    session.set_selection(sel);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Start,
    End,
    Style,
    Actor,
    Effect,
    Layer,
    Text,
    TextWithoutTags,
}

fn without_blocks(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut in_block = false;
    for &b in text {
        if b == b'{' {
            in_block = true;
        } else if b == b'}' && in_block {
            in_block = false;
        } else if !in_block {
            out.push(b);
        }
    }
    out
}

pub type TextCompare<'a> = &'a dyn Fn(&[u8], &[u8]) -> Ordering;

/// Stable-sorts all lines (or only selected rows in place), marking only lines that land on another row.
pub fn sort_lines(
    session: &mut DocumentSession,
    key: SortKey,
    selected_only: bool,
    compare: Option<TextCompare<'_>>,
) -> Result<(), CommandRefusal> {
    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let selection = session.selection().clone();
    let mut rows = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if !selected_only || selection.selected.contains(&line.id) {
            rows.push(i);
        }
    }
    if rows.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let cmp_text = |a: &[u8], b: &[u8]| -> Ordering {
        match compare {
            Some(f) => f(a, b),
            None => a.cmp(b),
        }
    };
    let mut stripped: BTreeMap<LineId, Vec<u8>> = BTreeMap::new();
    if key == SortKey::TextWithoutTags {
        for &row in &rows {
            stripped.insert(lines[row].id, without_blocks(&lines[row].text));
        }
    }
    let mut items: Vec<usize> = rows.clone();
    items.sort_by(|&ia, &ib| {
        let a = &lines[ia];
        let b = &lines[ib];
        let sa = a.start.value.microseconds() / 1000;
        let sb = b.start.value.microseconds() / 1000;
        let ea = a.end.value.microseconds() / 1000;
        let eb = b.end.value.microseconds() / 1000;
        match key {
            SortKey::Start => sa.cmp(&sb).then(ea.cmp(&eb)),
            SortKey::End => ea.cmp(&eb).then(sa.cmp(&sb)),
            SortKey::Style => cmp_text(&a.style, &b.style).then(sa.cmp(&sb)),
            SortKey::Actor => cmp_text(&a.actor, &b.actor).then(sa.cmp(&sb)),
            SortKey::Effect => cmp_text(&a.effect, &b.effect).then(sa.cmp(&sb)),
            SortKey::Layer => a.layer.value.cmp(&b.layer.value).then(sa.cmp(&sb)),
            SortKey::Text => cmp_text(&a.text, &b.text),
            SortKey::TextWithoutTags => cmp_text(&stripped[&a.id], &stripped[&b.id]),
        }
    });
    let mut order: Vec<LineId> = lines.iter().map(|l| l.id).collect();
    let mut changed = false;
    for (k, &row) in rows.iter().enumerate() {
        let target_id = lines[items[k]].id;
        if order[row] != target_id {
            changed = true;
            order[row] = target_id;
        }
    }
    if !changed {
        return Ok(());
    }
    let mut selected_rows = BTreeSet::new();
    let mut active_row = None;
    let mut anchor_row = None;
    for (i, line) in lines.iter().enumerate() {
        if selection.selected.contains(&line.id) {
            selected_rows.insert(i);
        }
        if selection.active == Some(line.id) {
            active_row = Some(i);
        }
        if selection.anchor == Some(line.id) {
            anchor_row = Some(i);
        }
    }
    let mut moved = Vec::new();
    for &row in &rows {
        if order[row] != lines[row].id {
            moved.push(order[row]);
        }
    }
    let touches: BTreeSet<LineId> = order.iter().copied().collect();
    let revision = session.revision();
    let change_version = session.next_change_version();
    let order_for_apply = order.clone();
    session.run(Command {
        name: b"Sorting subtitles".to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            let mut current: Vec<LineId> = d.lines().map(|l| l.id).collect();
            for k in 0..order_for_apply.len() {
                if current[k] == order_for_apply[k] {
                    continue;
                }
                if !d.move_line(order_for_apply[k], Some(current[k])) {
                    return false;
                }
                if let Some(pos) = current[k..].iter().position(|&id| id == order_for_apply[k]) {
                    current.remove(k + pos);
                    current.insert(k, order_for_apply[k]);
                }
            }
            for id in moved {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })?;
    let mut next_sel = Selection::default();
    for row in selected_rows {
        next_sel.selected.insert(order[row]);
    }
    if let Some(ar) = active_row {
        next_sel.active = Some(order[ar]);
    }
    if let Some(anc) = anchor_row {
        next_sel.anchor = Some(order[anc]);
    }
    session.set_selection(next_sel);
    Ok(())
}
