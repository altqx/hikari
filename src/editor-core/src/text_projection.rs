use icu_segmenter::GraphemeClusterSegmenter;

/// Replacement glyph shown in place of protected (drawing or malformed) ASS spans.
pub const PROTECTED_MARKER: char = '\u{25A1}';

const PROTECTED_MARKER_U16: u16 = 0x25A1;

/// Kind of span produced by [`project`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpanKind {
    Text,
    HiddenOverride,
    HardBreak,
    SoftBreak,
    HardSpace,
    DrawingPayload,
    Malformed,
}

/// Mapping between raw ASS UTF-16 offsets and display UTF-16 offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProjectionSpan {
    pub raw_start: usize,
    pub raw_end: usize,
    pub display_start: usize,
    pub display_end: usize,
    pub kind: SpanKind,
}

impl ProjectionSpan {
    pub const fn is_protected(self) -> bool {
        matches!(self.kind, SpanKind::DrawingPayload | SpanKind::Malformed)
    }
}

/// Hidden-tags display projection of one raw ASS line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    pub text: String,
    pub spans: Vec<ProjectionSpan>,
}

/// Reason [`mapped_replace`] refused an edit in hidden-tags mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MapRefusal {
    SplitsCharacter,
    AssSyntax,
    Protected,
    SplitsToken,
    Reinterpreted,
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
        if tag[i] == u16::from(b'(') {
            depth += 1;
        } else if tag[i] == u16::from(b')') {
            depth = (depth - 1).max(0);
        } else if tag[i] == u16::from(b'\\')
            && depth == 0
            && i + 1 < tag.len()
            && tag[i + 1] == u16::from(b'p')
        {
            let mut j = i + 2;
            let mut value: i64 = 0;
            let mut digits = false;
            while j < tag.len() && (u16::from(b'0')..=u16::from(b'9')).contains(&tag[j]) {
                value = value
                    .saturating_mul(10)
                    .saturating_add(i64::from(tag[j] - u16::from(b'0')));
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

pub fn project_u16(raw: &[u16], protected_marker: u16) -> (Vec<u16>, Vec<ProjectionSpan>) {
    let mut display_units = Vec::with_capacity(raw.len());
    let mut spans = Vec::new();
    let mut i = 0;
    let mut drawing = false;

    while i < raw.len() {
        let begin = i;
        let kind;
        if raw[i] == u16::from(b'{') {
            if let Some(rel_close) = raw[i + 1..].iter().position(|&c| c == u16::from(b'}')) {
                let close = i + 1 + rel_close;
                if raw[i + 1..close].contains(&u16::from(b'{')) {
                    i = close + 1;
                    kind = SpanKind::Malformed;
                } else {
                    i = close + 1;
                    kind = SpanKind::HiddenOverride;
                    drawing = drawing_after(&raw[begin..i], drawing);
                }
            } else {
                i = raw.len();
                kind = SpanKind::Malformed;
            }
        } else if drawing {
            i = raw[i..]
                .iter()
                .position(|&c| c == u16::from(b'{'))
                .map(|rel| i + rel)
                .unwrap_or(raw.len());
            kind = SpanKind::DrawingPayload;
        } else if raw[i] == u16::from(b'}') {
            i += 1;
            kind = SpanKind::Malformed;
        } else if raw[i] == u16::from(b'\\')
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
            kind = SpanKind::Text;
            i += if is_high_surrogate(raw[i]) && i + 1 < raw.len() && is_low_surrogate(raw[i + 1]) {
                2
            } else {
                1
            };
        }

        let display_start = display_units.len();
        match kind {
            SpanKind::Text => display_units.extend_from_slice(&raw[begin..i]),
            SpanKind::HiddenOverride => {}
            SpanKind::HardBreak => display_units.push(u16::from(b'\n')),
            SpanKind::SoftBreak => display_units.push(u16::from(b' ')),
            SpanKind::HardSpace => display_units.push(0x00A0),
            SpanKind::DrawingPayload | SpanKind::Malformed => {
                display_units.push(protected_marker);
            }
        }
        spans.push(ProjectionSpan {
            raw_start: begin,
            raw_end: i,
            display_start,
            display_end: display_units.len(),
            kind,
        });
    }

    (display_units, spans)
}

/// Projects `raw` ASS text into hidden-tags display text and raw↔display span mappings.
pub fn project(raw: &str) -> Projection {
    let units = to_utf16(raw);
    let (display_units, spans) = project_u16(&units, PROTECTED_MARKER_U16);
    Projection {
        text: to_utf8(&display_units),
        spans,
    }
}

/// Computes UAX #29 extended grapheme cluster boundaries in UTF-16 code units for `text`.
pub fn grapheme_boundaries_utf16(text: &str) -> Vec<usize> {
    let segmenter = GraphemeClusterSegmenter::new();
    let mut out = Vec::new();
    let mut u16_pos = 0usize;
    let mut prev_byte = 0usize;
    for byte_idx in segmenter.segment_str(text) {
        if byte_idx > prev_byte {
            u16_pos += text[prev_byte..byte_idx].encode_utf16().count();
            prev_byte = byte_idx;
        }
        out.push(u16_pos);
    }
    out
}

fn kept_tokens<'a>(raw: &'a [u16], spans: &[ProjectionSpan]) -> Vec<&'a [u16]> {
    spans
        .iter()
        .filter(|s| s.kind == SpanKind::HiddenOverride || s.is_protected())
        .map(|s| &raw[s.raw_start..s.raw_end])
        .collect()
}

/// Replaces display UTF-16 range `[start, end)` with `inserted` while preserving hidden overrides.
///
/// When `grapheme_boundaries` is empty, UTF-16 surrogate boundaries are enforced; pass
/// [`grapheme_boundaries_utf16`] on the projected text for full grapheme safety.
pub fn mapped_replace(
    raw: &str,
    mut start: usize,
    mut end: usize,
    inserted_text: &str,
    grapheme_boundaries: &[usize],
) -> Result<String, MapRefusal> {
    let raw_units = to_utf16(raw);
    let (display_units, spans) = project_u16(&raw_units, PROTECTED_MARKER_U16);

    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    if end > display_units.len() {
        return Err(MapRefusal::SplitsCharacter);
    }
    let is_boundary = |at: usize| {
        if at == 0 || at == display_units.len() {
            return true;
        }
        if !grapheme_boundaries.is_empty() {
            return grapheme_boundaries.contains(&at);
        }
        !is_low_surrogate(display_units[at])
    };
    if !is_boundary(start) || !is_boundary(end) {
        return Err(MapRefusal::SplitsCharacter);
    }

    let inserted_raw = to_utf16(inserted_text);
    let mut inserted = Vec::with_capacity(inserted_raw.len());
    let mut k = 0;
    while k < inserted_raw.len() {
        let c = inserted_raw[k];
        if c == u16::from(b'\r') {
            inserted.push(u16::from(b'\n'));
            if k + 1 < inserted_raw.len() && inserted_raw[k + 1] == u16::from(b'\n') {
                k += 1;
            }
        } else {
            inserted.push(c);
        }
        k += 1;
    }
    for &c in &inserted {
        if matches!(
            c,
            0x7B | 0x7D | 0x5C | PROTECTED_MARKER_U16 | 0x2028 | 0x2029
        ) {
            return Err(MapRefusal::AssSyntax);
        }
    }

    let selected: Vec<&ProjectionSpan> = spans
        .iter()
        .filter(|s| {
            s.display_end > s.display_start && s.display_start < end && s.display_end > start
        })
        .collect();
    for s in &selected {
        if s.is_protected() {
            return Err(MapRefusal::Protected);
        }
        if s.display_start < start || s.display_end > end {
            return Err(MapRefusal::SplitsToken);
        }
    }

    let mut where_raw = 0usize;
    let mut found = spans.is_empty() && start == 0;
    for s in &spans {
        if s.display_start == start {
            where_raw = if found {
                where_raw.max(s.raw_start)
            } else {
                s.raw_start
            };
            found = true;
        }
        if s.display_end == start {
            where_raw = if found {
                where_raw.max(s.raw_end)
            } else {
                s.raw_end
            };
            found = true;
        }
    }
    if !found {
        return Err(MapRefusal::SplitsToken);
    }

    let mut encoded = Vec::with_capacity(inserted.len());
    for &c in &inserted {
        if c == u16::from(b'\n') {
            encoded.push(u16::from(b'\\'));
            encoded.push(u16::from(b'N'));
        } else if c == 0x00A0 {
            encoded.push(u16::from(b'\\'));
            encoded.push(u16::from(b'h'));
        } else {
            encoded.push(c);
        }
    }

    let mut result = raw_units.clone();
    let mut removed_before = 0usize;
    for s in selected.iter().rev() {
        result.drain(s.raw_start..s.raw_end);
        if s.raw_end <= where_raw {
            removed_before += s.raw_end - s.raw_start;
        }
    }
    let insert_at = where_raw - removed_before;
    result.splice(insert_at..insert_at, encoded);

    let (after_display, after_spans) = project_u16(&result, PROTECTED_MARKER_U16);
    let mut desired = Vec::with_capacity(start + inserted.len() + (display_units.len() - end));
    desired.extend_from_slice(&display_units[..start]);
    desired.extend_from_slice(&inserted);
    desired.extend_from_slice(&display_units[end..]);

    if after_display != desired
        || kept_tokens(&raw_units, &spans) != kept_tokens(&result, &after_spans)
    {
        return Err(MapRefusal::Reinterpreted);
    }
    Ok(to_utf8(&result))
}

/// Maps a display UTF-16 offset to a raw UTF-16 offset; at a hidden-tag boundary, `after_tags` chooses after vs before.
pub fn raw_offset(projection: &Projection, display: usize, after_tags: bool) -> usize {
    raw_offset_in_spans(&projection.spans, display, after_tags)
}

pub fn raw_offset_in_spans(spans: &[ProjectionSpan], display: usize, after_tags: bool) -> usize {
    let mut best: Option<usize> = None;
    for s in spans {
        if s.display_start == display {
            best = Some(match best {
                Some(prev) if after_tags => prev.max(s.raw_start),
                Some(prev) => prev.min(s.raw_start),
                None => s.raw_start,
            });
        }
        if s.display_end == display {
            best = Some(match best {
                Some(prev) if after_tags => prev.max(s.raw_end),
                Some(prev) => prev.min(s.raw_end),
                None => s.raw_end,
            });
        }
        if s.display_start < display && display < s.display_end {
            return s.raw_start + (display - s.display_start);
        }
    }
    best.unwrap_or(0)
}

/// Maps a raw UTF-16 offset to a display UTF-16 offset (inside hidden/protected spans returns span start).
pub fn display_offset(projection: &Projection, raw: usize) -> usize {
    for s in &projection.spans {
        if raw < s.raw_end || (raw == s.raw_end && s.raw_end == s.raw_start) {
            if s.kind == SpanKind::Text && raw >= s.raw_start {
                return s.display_start + (raw - s.raw_start);
            }
            return s.display_start;
        }
    }
    projection.text.encode_utf16().count()
}

/// Encodes UTF-8 `text` as UTF-16 code units.
pub fn to_utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// Decodes UTF-16 code units into a UTF-8 `String`.
pub fn to_utf8(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}
