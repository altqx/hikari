/// Placeholder character emitted in place of protected spans (drawings and malformed braces).
pub const PROTECTED_MARKER: char = '\u{25A1}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Text,
    HiddenOverride,
    HardBreak,
    SoftBreak,
    HardSpace,
    DrawingPayload,
    Malformed,
}

impl SpanKind {
    pub const fn is_protected(self) -> bool {
        matches!(self, Self::DrawingPayload | Self::Malformed)
    }
}

/// One projected span mapping raw UTF-8 bytes `[raw_start, raw_end)` to display UTF-16 units `[display_start, display_end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionSpan {
    pub raw_start: usize,
    pub raw_end: usize,
    pub display_start: usize,
    pub display_end: usize,
    pub kind: SpanKind,
}

/// Hidden-tag projection of an ASS subtitle line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Projection {
    pub text: String,
    pub spans: Vec<ProjectionSpan>,
}

impl Projection {
    pub fn display_utf16_len(&self) -> usize {
        self.spans.last().map_or(0, |s| s.display_end)
    }
}

/// Why [`mapped_replace`] refused a projected edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapRefusal {
    SplitsCharacter,
    AssSyntax,
    Protected,
    SplitsToken,
    Reinterpreted,
}

/// Converts a UTF-16 code-unit offset into a UTF-8 byte offset in `text`, or `None` if out of bounds or mid-surrogate.
pub fn utf16_to_byte(text: &str, utf16_offset: usize) -> Option<usize> {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_pos == utf16_offset {
            return Some(byte_idx);
        }
        u16_pos += ch.len_utf16();
        if u16_pos > utf16_offset {
            return None;
        }
    }
    (u16_pos == utf16_offset).then_some(text.len())
}

/// Converts a UTF-8 byte offset (on a char boundary) into a UTF-16 code-unit offset in `text`.
pub fn byte_to_utf16(text: &str, byte_offset: usize) -> usize {
    text[..byte_offset.min(text.len())]
        .chars()
        .map(char::len_utf16)
        .sum()
}

fn drawing_after(tag: &str, mut drawing: bool) -> bool {
    let bytes = tag.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'\\' if depth == 0 && i + 1 < bytes.len() && bytes[i + 1] == b'p' => {
                let mut j = i + 2;
                let mut value = 0u64;
                let mut digits = false;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    value = value
                        .saturating_mul(10)
                        .saturating_add(u64::from(bytes[j] - b'0'));
                    digits = true;
                    j += 1;
                }
                if digits {
                    drawing = value != 0;
                }
            }
            _ => {}
        }
        i += 1;
    }
    drawing
}

/// Computes the hidden-tag projection of an ASS line.
pub fn project(raw: &str) -> Projection {
    let mut out = Projection::default();
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut display_u16 = 0usize;
    let mut drawing = false;

    while i < bytes.len() {
        let begin = i;
        let kind;
        if bytes[i] == b'{' {
            if let Some(rel_close) = raw[i + 1..].find('}') {
                let close = i + 1 + rel_close;
                if raw[i + 1..close].contains('{') {
                    i = close + 1;
                    kind = SpanKind::Malformed;
                } else {
                    i = close + 1;
                    kind = SpanKind::HiddenOverride;
                    drawing = drawing_after(&raw[begin..i], drawing);
                }
            } else {
                i = bytes.len();
                kind = SpanKind::Malformed;
            }
        } else if drawing {
            i = raw[i..].find('{').map_or(bytes.len(), |rel| i + rel);
            kind = SpanKind::DrawingPayload;
        } else if bytes[i] == b'}' {
            i += 1;
            kind = SpanKind::Malformed;
        } else if bytes[i] == b'\\'
            && i + 1 < bytes.len()
            && matches!(bytes[i + 1], b'N' | b'n' | b'h')
        {
            kind = match bytes[i + 1] {
                b'N' => SpanKind::HardBreak,
                b'n' => SpanKind::SoftBreak,
                _ => SpanKind::HardSpace,
            };
            i += 2;
        } else {
            let ch = raw[i..].chars().next().unwrap();
            i += ch.len_utf8();
            kind = SpanKind::Text;
        }

        let display_start = display_u16;
        match kind {
            SpanKind::Text => {
                let slice = &raw[begin..i];
                out.text.push_str(slice);
                display_u16 += slice.chars().map(char::len_utf16).sum::<usize>();
            }
            SpanKind::HiddenOverride => {}
            SpanKind::HardBreak => {
                out.text.push('\n');
                display_u16 += 1;
            }
            SpanKind::SoftBreak => {
                out.text.push(' ');
                display_u16 += 1;
            }
            SpanKind::HardSpace => {
                out.text.push('\u{00A0}');
                display_u16 += 1;
            }
            SpanKind::DrawingPayload | SpanKind::Malformed => {
                out.text.push(PROTECTED_MARKER);
                display_u16 += 1;
            }
        }
        out.spans.push(ProjectionSpan {
            raw_start: begin,
            raw_end: i,
            display_start,
            display_end: display_u16,
            kind,
        });
    }
    out
}

fn kept_tokens<'a>(raw: &'a str, p: &Projection) -> Vec<&'a str> {
    p.spans
        .iter()
        .filter(|s| s.kind == SpanKind::HiddenOverride || s.kind.is_protected())
        .map(|s| &raw[s.raw_start..s.raw_end])
        .collect()
}

/// Replaces display UTF-16 range `[start, end)` in `raw` with `inserted_text`, preserving hidden
/// override blocks and rejecting edits that touch protected spans or introduce ASS syntax.
pub fn mapped_replace(
    raw: &str,
    mut start: usize,
    mut end: usize,
    inserted_text: &str,
) -> Result<String, MapRefusal> {
    let p = project(raw);
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    let Some(start_byte) = utf16_to_byte(&p.text, start) else {
        return Err(MapRefusal::SplitsCharacter);
    };
    let Some(end_byte) = utf16_to_byte(&p.text, end) else {
        return Err(MapRefusal::SplitsCharacter);
    };

    let mut inserted = String::with_capacity(inserted_text.len());
    let mut chars = inserted_text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            inserted.push('\n');
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
        } else {
            inserted.push(c);
        }
    }
    if inserted.chars().any(|c| {
        matches!(
            c,
            '{' | '}' | '\\' | PROTECTED_MARKER | '\u{2028}' | '\u{2029}'
        )
    }) {
        return Err(MapRefusal::AssSyntax);
    }

    let selected: Vec<&ProjectionSpan> = p
        .spans
        .iter()
        .filter(|s| {
            s.display_end > s.display_start && s.display_start < end && s.display_end > start
        })
        .collect();
    for s in &selected {
        if s.kind.is_protected() {
            return Err(MapRefusal::Protected);
        }
        if s.display_start < start || s.display_end > end {
            return Err(MapRefusal::SplitsToken);
        }
    }

    let mut where_byte = 0usize;
    let mut found = p.spans.is_empty() && start == 0;
    for s in &p.spans {
        if s.display_start == start {
            where_byte = if found {
                where_byte.max(s.raw_start)
            } else {
                s.raw_start
            };
            found = true;
        }
        if s.display_end == start {
            where_byte = if found {
                where_byte.max(s.raw_end)
            } else {
                s.raw_end
            };
            found = true;
        }
    }
    if !found {
        return Err(MapRefusal::SplitsToken);
    }

    let mut encoded = String::with_capacity(inserted.len());
    for c in inserted.chars() {
        match c {
            '\n' => encoded.push_str(r"\N"),
            '\u{00A0}' => encoded.push_str(r"\h"),
            other => encoded.push(other),
        }
    }

    let mut result = raw.to_owned();
    let mut removed_before = 0usize;
    for s in selected.iter().rev() {
        result.replace_range(s.raw_start..s.raw_end, "");
        if s.raw_end <= where_byte {
            removed_before += s.raw_end - s.raw_start;
        }
    }
    result.insert_str(where_byte - removed_before, &encoded);

    let after = project(&result);
    let mut desired = String::with_capacity(p.text.len() + inserted.len());
    desired.push_str(&p.text[..start_byte]);
    desired.push_str(&inserted);
    desired.push_str(&p.text[end_byte..]);
    if after.text != desired || kept_tokens(raw, &p) != kept_tokens(&result, &after) {
        return Err(MapRefusal::Reinterpreted);
    }
    Ok(result)
}

/// Maps a display UTF-16 offset back to a raw UTF-8 byte offset (`after_tags` chooses after or before adjacent tags).
pub fn raw_offset(p: &Projection, display: usize, after_tags: bool) -> usize {
    let mut best: Option<usize> = None;
    for s in &p.spans {
        if s.display_start == display {
            best = Some(match best {
                Some(b) if after_tags => b.max(s.raw_start),
                Some(b) => b.min(s.raw_start),
                None => s.raw_start,
            });
        }
        if s.display_end == display {
            best = Some(match best {
                Some(b) if after_tags => b.max(s.raw_end),
                Some(b) => b.min(s.raw_end),
                None => s.raw_end,
            });
        }
        if s.display_start < display && display < s.display_end {
            return s.raw_start;
        }
    }
    best.unwrap_or(0)
}

/// Maps a raw UTF-8 byte offset to a display UTF-16 offset.
pub fn display_offset(p: &Projection, raw_byte: usize) -> usize {
    for s in &p.spans {
        if raw_byte < s.raw_end || (raw_byte == s.raw_end && s.raw_end == s.raw_start) {
            return s.display_start;
        }
    }
    p.display_utf16_len()
}
