use std::sync::Arc;

use hikari_subtitle::{
    Chunked, Diagnostic, DiagnosticKind, Document, DocumentParts, DocumentTime, FrameRate, Line,
    LineId, MICROS_PER_SECOND, OpaqueRecord, Record, Rounding, Section, SectionKind, Severity,
    SharedLine, SourceSpan, SubtitleFormat, TextEncoding, TimeField, VideoFrameIndex, mul_div,
};

use crate::legacy::atoi;
use crate::reader::{Loaded, SubtitleLoadError, load_ass};
use crate::srt::load_srt;
use crate::text::{find, find_byte, trim_left, trim_right, valid_utf8, wx_sub_string};

fn digits_or_dash(s: &[u8], pos: usize, min: usize) -> Option<usize> {
    let mut e = pos;
    while e < s.len() && (s[e].is_ascii_digit() || s[e] == b'-') {
        e += 1;
    }
    (e - pos >= min).then_some(e)
}

struct Timed<'a> {
    start: &'a [u8],
    end: &'a [u8],
    text: &'a [u8],
}

fn match_bracketed(line: &[u8], open: u8, close: u8) -> Option<Timed<'_>> {
    if line.first().copied() != Some(open) {
        return None;
    }
    let e1 = digits_or_dash(line, 1, 1)?;
    if line.get(e1).copied() != Some(close) || line.get(e1 + 1).copied() != Some(open) {
        return None;
    }
    let e2 = digits_or_dash(line, e1 + 2, 0)?;
    if line.get(e2).copied() != Some(close) {
        return None;
    }
    Some(Timed {
        start: &line[1..e1],
        end: &line[e1 + 2..e2],
        text: &line[e2 + 1..],
    })
}

struct TmpMatch<'a> {
    start_lexeme: Vec<u8>,
    text: &'a [u8],
}

fn match_tmp(line: &[u8]) -> Option<TmpMatch<'_>> {
    let mut p = 0usize;
    let mut groups: [&[u8]; 3] = [&[], &[], &[]];
    for (g, slot) in groups.iter_mut().enumerate() {
        let from = p;
        while p < line.len() && line[p].is_ascii_digit() {
            p += 1;
        }
        if p == from || p >= line.len() {
            return None;
        }
        *slot = &line[from..p];
        let sep = line[p];
        let ok = if g < 2 {
            sep == b':' || sep == b';'
        } else {
            matches!(sep, b':' | b';' | b',' | b' ')
        };
        if !ok {
            return None;
        }
        p += 1;
    }
    let mut start_lexeme =
        Vec::with_capacity(groups[0].len() + groups[1].len() + groups[2].len() + 2);
    start_lexeme.extend_from_slice(groups[0]);
    start_lexeme.push(b':');
    start_lexeme.extend_from_slice(groups[1]);
    start_lexeme.push(b':');
    start_lexeme.extend_from_slice(groups[2]);
    Some(TmpMatch {
        start_lexeme,
        text: &line[p..],
    })
}

fn tmp_milliseconds(raw: &[u8]) -> i64 {
    let raw = trim_right(raw);
    if raw.is_empty() {
        return 0;
    }
    let colon = find_byte(raw, b':').unwrap_or(usize::MAX);
    let at = |from: usize, to: usize| atoi(wx_sub_string(raw, from, to));
    let hours = at(0, colon.wrapping_sub(1));
    let minutes = at(colon.wrapping_add(1), colon.wrapping_add(2));
    let seconds = at(colon.wrapping_add(4), colon.wrapping_add(5));
    hours
        .saturating_mul(3_600_000)
        .saturating_add(minutes.saturating_mul(60_000))
        .saturating_add(seconds.saturating_mul(1_000))
}

fn is_ass_event(line: &[u8]) -> bool {
    if !line.starts_with(b"Dialogue") && !line.starts_with(b"Comment") {
        return false;
    }
    line.iter().filter(|&&c| c == b',').count() >= 8
}

fn is_non_dialogue(line: &[u8]) -> bool {
    if line.starts_with(b";") {
        return true;
    }
    if line.first().copied() != Some(b'{') || line.last().copied() != Some(b'}') {
        return false;
    }
    let open = line.iter().filter(|&&c| c == b'{').count();
    let close = line.iter().filter(|&&c| c == b'}').count();
    open == 1 && close == 1
}

struct NewlineTracker {
    newline: &'static [u8],
    open_end: bool,
}

impl Default for NewlineTracker {
    fn default() -> Self {
        Self {
            newline: b"\n",
            open_end: false,
        }
    }
}

impl NewlineTracker {
    fn see(&mut self, span: SourceSpan) {
        if span.terminator_length == 2 {
            self.newline = b"\r\n";
        } else if span.terminator_length == 1 {
            self.newline = b"\n";
        }
        if span.full_len() > 0 {
            self.open_end = span.terminator_length == 0;
        }
    }

    fn end_open_line(&mut self, out: &mut Vec<u8>) {
        if self.open_end {
            out.extend_from_slice(self.newline);
            self.open_end = false;
        }
    }

    fn wrap(&self, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + self.newline.len());
        if self.open_end {
            out.extend_from_slice(self.newline);
            out.extend_from_slice(body);
        } else {
            out.extend_from_slice(body);
            out.extend_from_slice(self.newline);
        }
        out
    }
}

/// Formats milliseconds as TMPlayer `HH:MM:SS`.
pub fn tmp_time_text(milliseconds: i64) -> Vec<u8> {
    format!(
        "{:02}:{:02}:{:02}",
        milliseconds / 3_600_000,
        (milliseconds / 60_000) % 60,
        (milliseconds / 1_000) % 60,
    )
    .into_bytes()
}

/// Fallibly loads line-oriented subtitle formats up to `max_bytes`.
pub fn try_load_line_formats(bytes: &[u8], max_bytes: usize) -> Result<Loaded, SubtitleLoadError> {
    if bytes.len() > max_bytes {
        return Err(SubtitleLoadError::InputTooLarge {
            bytes: bytes.len(),
            max_bytes,
        });
    }
    Ok(load_line_formats(bytes))
}

/// Loads line-oriented subtitle formats (MicroDVD, MPL2, TMPlayer, PlainText), delegating ASS or SRT content to their loaders.
pub fn load_line_formats(bytes: &[u8]) -> Loaded {
    let mut diagnostics = Vec::new();
    let (encoding, mut pos) = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (TextEncoding::Utf8WithBom, 3)
    } else {
        (TextEncoding::Utf8, 0)
    };
    let mut records = Chunked::default();
    let mut detected: Option<SubtitleFormat> = None;
    let mut next_line_id = 1u64;

    while pos < bytes.len() {
        let end = find_byte(&bytes[pos..], b'\n').map_or(bytes.len(), |n| pos + n);
        let mut span = SourceSpan {
            offset: pos,
            length: end - pos,
            terminator_length: u8::from(end < bytes.len()),
        };
        if span.terminator_length == 1 && span.length > 0 && bytes[end - 1] == b'\r' {
            span.length -= 1;
            span.terminator_length = 2;
        }
        pos = if end < bytes.len() { end + 1 } else { end };

        let raw = &bytes[span.offset..span.offset + span.length];
        if !valid_utf8(raw) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                kind: DiagnosticKind::InvalidUtf8,
                byte_offset: span.offset,
                excerpt: Vec::new(),
            });
            records.push(Record::Opaque(OpaqueRecord {
                span,
                inserted: None,
            }));
            continue;
        }

        let token = trim_right(raw);
        if span.length == 0 && span.terminator_length != 2 {
            records.push(Record::Opaque(OpaqueRecord {
                span,
                inserted: None,
            }));
            continue;
        }
        if is_ass_event(token) || find(token, b" --> ").is_some() {
            if detected.is_none() {
                detected = Some(if is_ass_event(token) {
                    SubtitleFormat::Ass
                } else {
                    SubtitleFormat::Srt
                });
            }
            records.push(Record::Opaque(OpaqueRecord {
                span,
                inserted: None,
            }));
            continue;
        }

        let mut line = Line {
            style: hikari_subtitle::SharedBytes::from_bytes(b"Default"),
            span,
            ..Line::default()
        };
        let format;
        if let Some(m) = match_bracketed(token, b'{', b'}') {
            format = SubtitleFormat::MicroDvd;
            let s = atoi(m.start);
            let e = atoi(m.end);
            line.start.lexeme = m.start.into();
            line.end.lexeme = m.end.into();
            line.set_start_frame(Some(s.max(0)));
            line.set_end_frame(Some(e.max(0)));
            line.text = trim_left(m.text).to_vec();
        } else if let Some(m) = match_bracketed(token, b'[', b']') {
            format = SubtitleFormat::Mpl2;
            line.start = TimeField::new(
                DocumentTime::from_microseconds(atoi(m.start).saturating_mul(100_000)),
                m.start,
            );
            line.end = TimeField::new(
                DocumentTime::from_microseconds(atoi(m.end).saturating_mul(100_000)),
                m.end,
            );
            line.text = trim_left(m.text).to_vec();
        } else if let Some(t) = match_tmp(token) {
            format = SubtitleFormat::TmPlayer;
            let ms = tmp_milliseconds(&t.start_lexeme);
            line.start = TimeField::new(
                DocumentTime::from_microseconds(ms.saturating_mul(1_000)),
                t.start_lexeme,
            );
            line.text = trim_left(t.text).to_vec();
        } else if is_non_dialogue(token) {
            records.push(Record::Opaque(OpaqueRecord {
                span,
                inserted: None,
            }));
            continue;
        } else {
            format = SubtitleFormat::PlainText;
            line.text = token.to_vec();
        }

        if detected.is_none() && format != SubtitleFormat::PlainText {
            detected = Some(format);
        }
        line.id = LineId(next_line_id);
        next_line_id += 1;
        records.push(Record::Line(SharedLine::new(line)));
    }

    if detected == Some(SubtitleFormat::Ass) {
        return load_ass(bytes);
    }
    if detected == Some(SubtitleFormat::Srt) {
        return load_srt(bytes);
    }

    let section = Section {
        kind: SectionKind::Cues,
        header: Vec::new(),
        header_span: None,
        records,
    };
    Loaded {
        document: DocumentParts {
            source: Arc::from(bytes),
            encoding,
            format: detected.unwrap_or(SubtitleFormat::PlainText),
            sections: vec![section].into(),
            extradata: Vec::new(),
            next_line_id,
            frame_rate: None,
            native: None,
        },
        diagnostics,
    }
}

/// Sets `rate` on `document` and resolves frame-timed line timestamps from their stored raw frames.
pub fn apply_frame_rate(document: &mut Document<SharedLine>, rate: FrameRate) {
    document.set_frame_rate(Some(rate));
    let resolve = |frame: Option<i64>, field: &mut TimeField| {
        let Some(frame) = frame else {
            return;
        };
        let Ok(seconds) = rate.seconds_at(VideoFrameIndex::new(frame)) else {
            return;
        };
        if let Ok(us) = mul_div(
            seconds.numerator(),
            MICROS_PER_SECOND,
            seconds.denominator(),
            1,
            Rounding::NearestTiesAway,
        ) {
            field.value = DocumentTime::from_microseconds(us);
        }
    };
    document.restore_lines(|line| {
        if line.start_frame().is_none() && line.end_frame().is_none() {
            return None;
        }
        let mut updated = (**line).clone();
        resolve(updated.start_frame(), &mut updated.start);
        resolve(updated.end_frame(), &mut updated.end);
        Some(SharedLine::new(updated))
    });
}

/// Encodes MicroDVD, MPL2, TMPlayer, or PlainText documents, copying unchanged spans verbatim.
pub fn encode_line_format(parts: &DocumentParts<SharedLine>) -> Vec<u8> {
    let src: &[u8] = &parts.source;
    let mut out = Vec::with_capacity(src.len());
    if parts.encoding == TextEncoding::Utf8WithBom && src.len() >= 3 {
        out.extend_from_slice(&src[..3]);
    }
    let mut newlines = NewlineTracker::default();

    for section in parts.sections.iter() {
        for record in section.records.iter() {
            let span = record_span(record);
            if span.full_len() > 0 {
                newlines.end_open_line(&mut out);
            }
            let Record::Line(line) = record else {
                out.extend_from_slice(&src[span.offset..span.full_end()]);
                newlines.see(span);
                continue;
            };
            if !line.edited {
                out.extend_from_slice(&src[span.offset..span.full_end()]);
                newlines.see(span);
                continue;
            }
            let start_ms = line.start.value.microseconds() / 1_000;
            let end_ms = line.end.value.microseconds() / 1_000;
            let mut body = Vec::new();
            match parts.format {
                SubtitleFormat::MicroDvd => {
                    body.push(b'{');
                    body.extend_from_slice(line.start_frame().unwrap_or(0).to_string().as_bytes());
                    body.extend_from_slice(b"}{");
                    if let Some(end_frame) = line.end_frame() {
                        body.extend_from_slice(end_frame.to_string().as_bytes());
                    }
                    body.push(b'}');
                    body.extend_from_slice(&line.text);
                }
                SubtitleFormat::Mpl2 => {
                    body.push(b'[');
                    body.extend_from_slice((start_ms / 100).to_string().as_bytes());
                    body.extend_from_slice(b"][");
                    body.extend_from_slice((end_ms / 100).to_string().as_bytes());
                    body.push(b']');
                    body.extend_from_slice(&line.text);
                }
                SubtitleFormat::TmPlayer => {
                    body.extend_from_slice(&tmp_time_text(start_ms));
                    body.push(b':');
                    body.extend_from_slice(&line.text);
                }
                _ => {
                    body.extend_from_slice(&line.text);
                }
            }
            if line.inserted {
                out.extend_from_slice(&newlines.wrap(&body));
                continue;
            }
            out.extend_from_slice(&body);
            out.extend_from_slice(&src[span.end()..span.full_end()]);
            newlines.see(span);
        }
    }
    out
}

fn record_span(record: &Record<SharedLine>) -> SourceSpan {
    match record {
        Record::Line(l) => l.span,
        Record::Style(r) => r.span,
        Record::Property(r) => r.span,
        Record::Format(r) => r.span,
        Record::Opaque(r) => r.span,
    }
}
