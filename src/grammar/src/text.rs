use crate::projection::{SpanKind, project, raw_offset};
use hikari_editor_core::mapped_replace;
use hikari_subtitle::SubtitleFormat;
use std::ops::Range;

/// Grammar-checked plain text with a per-UTF-16-unit map back to raw UTF-8 byte ranges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckedText {
    pub text: String,
    /// Raw UTF-8 byte range `[start, end)` for each UTF-16 code unit of `text`.
    pub raw: Vec<(usize, usize)>,
}

impl CheckedText {
    pub fn utf16_len(&self) -> usize {
        self.raw.len()
    }
}

/// Output of [`replace`]: the updated raw text and the raw UTF-8 byte caret offset after the replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub raw: String,
    pub caret: usize,
}

fn is_projected(format: SubtitleFormat) -> bool {
    matches!(format, SubtitleFormat::Ass | SubtitleFormat::PlainText)
}

fn scanned(raw: &str, format: SubtitleFormat) -> CheckedText {
    let srt = matches!(format, SubtitleFormat::Srt);
    let open = if srt { b'<' } else { b'{' };
    let close = if srt { '>' } else { '}' };
    let mut out = CheckedText::default();
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == open {
            if let Some(rel) = raw[i + 1..].find(close) {
                i = i + 1 + rel + 1;
            } else {
                out.text.push(' ');
                out.raw.push((i, bytes.len()));
                break;
            }
        } else if !srt && b == b'|' {
            out.text.push(' ');
            out.raw.push((i, i + 1));
            i += 1;
        } else if srt
            && b == b'\\'
            && i + 1 < bytes.len()
            && matches!(bytes[i + 1], b'N' | b'n' | b'h')
        {
            out.text.push(' ');
            out.raw.push((i, i + 2));
            i += 2;
        } else {
            let ch = raw[i..].chars().next().unwrap();
            let end = i + ch.len_utf8();
            out.text.push(ch);
            for _ in 0..ch.len_utf16() {
                out.raw.push((i, end));
            }
            i = end;
        }
    }
    out
}

/// Projects `raw` into plain grammar-checkable text according to `format`.
pub fn checked_text(raw: &str, format: SubtitleFormat) -> CheckedText {
    if !is_projected(format) {
        return scanned(raw, format);
    }
    let projection = project(raw);
    let mut text = String::with_capacity(projection.text.len());
    let mut raw_map = Vec::with_capacity(projection.display_utf16_len());
    for span in &projection.spans {
        if span.display_start == span.display_end {
            continue;
        }
        if span.kind == SpanKind::Text {
            let slice = &raw[span.raw_start..span.raw_end];
            text.push_str(slice);
            for (rel_byte, ch) in slice.char_indices() {
                let b_start = span.raw_start + rel_byte;
                let b_end = b_start + ch.len_utf8();
                for _ in 0..ch.len_utf16() {
                    raw_map.push((b_start, b_end));
                }
            }
        } else {
            let count = span.display_end - span.display_start;
            for _ in 0..count {
                text.push(' ');
                raw_map.push((span.raw_start, span.raw_end));
            }
        }
    }
    CheckedText { text, raw: raw_map }
}

/// Maps checked-text UTF-16 code-unit range `[start, end)` back to its raw UTF-8 byte range.
pub fn raw_range(text: &CheckedText, start: usize, end: usize) -> Option<Range<usize>> {
    if start >= end || end > text.raw.len() {
        return None;
    }
    Some(text.raw[start].0..text.raw[end - 1].1)
}

/// Applies `replacement` over checked-text UTF-16 range `[start, end)` in `raw`, preserving tags
/// inside the range and rejecting empty/invalid/protected ranges or syntax characters.
pub fn replace(
    raw: &str,
    format: SubtitleFormat,
    start: usize,
    end: usize,
    replacement: &str,
) -> Option<Replaced> {
    if start >= end {
        return None;
    }
    if is_projected(format) {
        let replaced = mapped_replace(raw, start, end, replacement, &[]).ok()?;
        let rep_u16: usize = replacement.chars().map(char::len_utf16).sum();
        let caret = raw_offset(&project(&replaced), start + rep_u16, false);
        return Some(Replaced {
            raw: replaced,
            caret,
        });
    }
    let text = scanned(raw, format);
    let range = raw_range(&text, start, end)?;
    let srt = matches!(format, SubtitleFormat::Srt);
    let forbidden: &[char] = if srt {
        &['<', '>', '\\', '\n', '\r']
    } else {
        &['{', '}', '|', '\n', '\r']
    };
    if replacement.contains(forbidden) {
        return None;
    }
    let open_byte = if srt { b'<' } else { b'{' };
    for &(raw_start, _) in &text.raw[start..end] {
        if raw.as_bytes()[raw_start] == open_byte {
            return None;
        }
    }
    let mut out = String::with_capacity(raw.len() + replacement.len());
    out.push_str(&raw[..range.start]);
    out.push_str(replacement);
    for at in (start + 1)..end {
        let prev_end = text.raw[at - 1].1;
        let cur_start = text.raw[at].0;
        if cur_start > prev_end {
            out.push_str(&raw[prev_end..cur_start]);
        }
    }
    let caret = range.start + replacement.len();
    out.push_str(&raw[range.end..]);
    Some(Replaced { raw: out, caret })
}

/// Converts a Harper Markdown diagnostic message into plain text with curly quotation marks.
pub fn plain_message(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut rest = markdown;
    while let Some(tick) = rest.find('`') {
        out.push_str(&rest[..tick]);
        let after_open = &rest[tick + 1..];
        if let Some(close) = after_open.find('`') {
            out.push('\u{201C}');
            out.push_str(&after_open[..close]);
            out.push('\u{201D}');
            rest = &after_open[close + 1..];
        } else {
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

/// Returns the last `most` UTF-16 units of `before`, trimmed forward to a whole word with leading `…`.
pub fn context_before(before: &str, most: usize) -> String {
    let units: Vec<(usize, char)> = before.char_indices().collect();
    let total_u16: usize = before.chars().map(char::len_utf16).sum();
    if total_u16 <= most {
        return before.to_owned();
    }
    let skip_u16 = total_u16 - most;
    let mut acc = 0usize;
    let mut cut_byte = 0usize;
    let mut prev_char = '\0';
    for &(byte_idx, ch) in &units {
        if acc >= skip_u16 {
            cut_byte = byte_idx;
            break;
        }
        prev_char = ch;
        acc += ch.len_utf16();
    }
    let mut piece = &before[cut_byte..];
    if prev_char != ' '
        && let Some(space) = piece.find(' ')
        && space + 1 < piece.len()
    {
        piece = &piece[space + 1..];
    }
    format!("\u{2026}{piece}")
}

/// Returns the first `most` UTF-16 units of `after`, trimmed back to a whole word with trailing `…`.
pub fn context_after(after: &str, most: usize) -> String {
    let total_u16: usize = after.chars().map(char::len_utf16).sum();
    if total_u16 <= most {
        return after.to_owned();
    }
    let mut acc = 0usize;
    let mut cut_byte = after.len();
    let mut next_char = '\0';
    for (byte_idx, ch) in after.char_indices() {
        if acc >= most {
            cut_byte = byte_idx;
            next_char = ch;
            break;
        }
        acc += ch.len_utf16();
    }
    let mut piece = &after[..cut_byte];
    if next_char != ' '
        && let Some(space) = piece.rfind(' ')
        && space > 0
    {
        piece = &piece[..space];
    }
    format!("{piece}\u{2026}")
}
