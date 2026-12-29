use std::borrow::Cow;
use std::sync::Arc;

use hikari_subtitle::{
    Chunked, Diagnostic, DiagnosticKind, DocumentParts, DocumentTime, Line, LineId, OpaqueRecord,
    Record, Section, SectionKind, Severity, SharedLine, SourceSpan, SubtitleFormat, TextEncoding,
    TimeField,
};

use crate::legacy::atoi;
use crate::reader::{Loaded, SubtitleLoadError, try_reserve_vec};
use crate::text::{find, find_byte, split_all, trim, trim_right, valid_utf8, wx_sub_string};
use crate::writer::{ends_with_blank_line, source_newline};

struct PhysicalLine<'a> {
    span: SourceSpan,
    valid: bool,
    text: &'a [u8],
}

fn is_token(line: &PhysicalLine<'_>) -> bool {
    !line.valid || !trim(line.text).is_empty()
}

fn trim_last_number(text: &mut Vec<u8>) {
    if text.len() < 3 {
        text.clear();
        return;
    }
    const DIGITS: &[u8] = b"0123456789\r\n";
    let mut i = text.len() - 2;
    while i > 0 {
        let ch = text[i - 1];
        match DIGITS.iter().position(|&b| b == ch) {
            None => {
                text.truncate(i);
                break;
            }
            Some(10) => {
                text.truncate(i - 1);
                break;
            }
            Some(_) => {
                if i == 1 {
                    text.clear();
                }
            }
        }
        i -= 1;
    }
}

#[derive(Default)]
struct LegacyCue {
    start_lexeme: Vec<u8>,
    end_lexeme: Vec<u8>,
    text: Vec<u8>,
}

fn parse_cue(raw: &[u8]) -> LegacyCue {
    let first_space = find_byte(raw, b' ');
    let start_lexeme = match first_space {
        Some(pos) => raw[..pos].to_vec(),
        None => raw.to_vec(),
    };
    let rest = match first_space {
        Some(pos) => &raw[pos + 1..],
        None => &[],
    };
    let second_space = find_byte(rest, b' ');
    let rest = match second_space {
        Some(pos) => &rest[pos + 1..],
        None => &[],
    };
    let newline = find_byte(rest, b'\n');
    let end_lexeme = match newline {
        Some(pos) => trim_right(&rest[..pos]).to_vec(),
        None => trim_right(rest).to_vec(),
    };
    let body = match newline {
        Some(pos) => &rest[pos + 1..],
        None => &[],
    };
    let mut text = try_reserve_vec(body.len()).unwrap_or_default();
    for &c in body {
        if c == b'\r' {
            continue;
        }
        if c == b'\n' {
            text.extend_from_slice(b"\\N");
        } else {
            text.push(c);
        }
    }
    LegacyCue {
        start_lexeme,
        end_lexeme,
        text,
    }
}

fn newline_of(span: SourceSpan) -> Option<&'static [u8]> {
    match span.terminator_length {
        2 => Some(b"\r\n"),
        1 => Some(b"\n"),
        _ => None,
    }
}

fn end_open_line(out: &mut Vec<u8>, text_start: usize, newline: &[u8]) {
    if out.len() > text_start && !out.ends_with(b"\n") {
        out.extend_from_slice(newline);
    }
}

fn separate_cue(out: &mut Vec<u8>, text_start: usize, newline: &[u8]) {
    end_open_line(out, text_start, newline);
    if out.len() > text_start && !ends_with_blank_line(out) {
        out.extend_from_slice(newline);
    }
}

fn number_before_first_cue(parts: &DocumentParts<SharedLine>) -> Option<i64> {
    match parts.lines().find(|line| !line.inserted) {
        Some(first) => first.cue_number().map(|n| atoi(n).saturating_sub(1)),
        None => Some(0),
    }
}

fn replace_hard_breaks(text: &[u8], nl: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = find(rest, b"\\N") {
        out.extend_from_slice(&rest[..pos]);
        out.extend_from_slice(nl);
        rest = &rest[pos + 2..];
    }
    out.extend_from_slice(rest);
    out
}

fn with_unreadable_lines(source: &[u8], text: &[u8], nl: &[u8]) -> Vec<u8> {
    let shown = replace_hard_breaks(text, b"\n");
    let mut lines: Vec<&[u8]> = split_all(&shown, b'\n');
    let cue_text = split_all(source, b'\n')
        .into_iter()
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .skip_while(|line| !valid_utf8(line) || find(line, b" --> ").is_none())
        .skip(1)
        .filter(|line| !trim(line).is_empty());
    for (at, line) in cue_text.enumerate() {
        if valid_utf8(line) {
            continue;
        }
        match lines.get_mut(at) {
            Some(gap) if gap.is_empty() => *gap = line,
            _ => lines.push(line),
        }
    }
    lines.join(nl)
}

/// Positional fields around the first `:`, matching HikariSub legacy SRT time parsing.
pub fn srt_time_milliseconds(lexeme: &[u8]) -> i64 {
    let raw = trim_right(lexeme);
    if raw.is_empty() {
        return 0;
    }
    let colon = find_byte(raw, b':').unwrap_or(usize::MAX);
    let at = |from: usize, to: usize| atoi(wx_sub_string(raw, from, to));
    let hours = at(0, colon.wrapping_sub(1));
    let minutes = at(colon.wrapping_add(1), colon.wrapping_add(2));
    let seconds = at(colon.wrapping_add(4), colon.wrapping_add(5));
    let millis = at(colon.wrapping_add(7), colon.wrapping_add(9));
    hours
        .saturating_mul(3_600_000)
        .saturating_add(minutes.saturating_mul(60_000))
        .saturating_add(seconds.saturating_mul(1_000))
        .saturating_add(millis)
}

/// Formats milliseconds as `HH:MM:SS,mmm`.
pub fn srt_time_text(milliseconds: i64) -> Vec<u8> {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        milliseconds / 3_600_000,
        (milliseconds / 60_000) % 60,
        (milliseconds / 1_000) % 60,
        milliseconds % 1_000,
    )
    .into_bytes()
}

/// Fallibly parses an SRT byte buffer up to `max_bytes`, returning a typed error on oversized inputs or OOM.
pub fn try_load_srt(bytes: &[u8], max_bytes: usize) -> Result<Loaded, SubtitleLoadError> {
    if bytes.len() > max_bytes {
        return Err(SubtitleLoadError::InputTooLarge {
            bytes: bytes.len(),
            max_bytes,
        });
    }
    let lines = try_reserve_vec(bytes.len() / 64)?;
    Ok(load_srt_with_lines(bytes, lines))
}

/// Parses an SRT byte buffer while keeping every input byte in a record span.
pub fn load_srt(bytes: &[u8]) -> Loaded {
    let lines = try_reserve_vec(bytes.len() / 64).unwrap_or_default();
    load_srt_with_lines(bytes, lines)
}

fn load_srt_with_lines<'a>(bytes: &'a [u8], mut lines: Vec<PhysicalLine<'a>>) -> Loaded {
    let mut diagnostics = Vec::new();
    let (encoding, mut pos) = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (TextEncoding::Utf8WithBom, 3)
    } else {
        (TextEncoding::Utf8, 0)
    };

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
        let slice = &bytes[span.offset..span.offset + span.length];
        let valid = valid_utf8(slice);
        if !valid {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                kind: DiagnosticKind::InvalidUtf8,
                byte_offset: span.offset,
                excerpt: Vec::new(),
            });
        }
        lines.push(PhysicalLine {
            span,
            valid,
            text: if valid { slice } else { &[] },
        });
        pos = if end < bytes.len() { end + 1 } else { end };
    }

    struct Cue {
        timing_line: usize,
        number_line: Option<usize>,
        legacy: LegacyCue,
    }

    let mut cues: Vec<Cue> = Vec::new();
    let mut text1 = Vec::new();
    let mut open_timing: Option<usize> = None;
    let mut last_token_line: Option<usize> = None;

    for (i, line) in lines.iter().enumerate() {
        if !is_token(line) {
            continue;
        }
        let token = trim_right(line.text);
        if find(token, b" --> ").is_some() {
            let before = text1.len();
            trim_last_number(&mut text1);
            let mut number = None;
            if let Some(prev_idx) = last_token_line
                && text1.len() < before
            {
                let prev = trim_right(lines[prev_idx].text);
                if !prev.is_empty() && prev.iter().all(u8::is_ascii_digit) {
                    number = Some(prev_idx);
                }
            }
            if open_timing.is_some() {
                if !text1.is_empty() {
                    if let Some(last) = cues.last_mut() {
                        last.legacy = parse_cue(&text1);
                    }
                } else {
                    cues.pop();
                }
            }
            cues.push(Cue {
                timing_line: i,
                number_line: number,
                legacy: LegacyCue::default(),
            });
            open_timing = Some(i);
            text1.clear();
        }
        text1.extend_from_slice(token);
        text1.extend_from_slice(b"\r\n");
        last_token_line = Some(i);
    }

    if open_timing.is_some() {
        let final_text = trim_right(&text1);
        if !final_text.is_empty() {
            if let Some(last) = cues.last_mut() {
                last.legacy = parse_cue(final_text);
            }
        } else {
            cues.pop();
        }
    }

    let mut records = Chunked::default();
    let mut next_line_id = 1u64;
    let mut next = 0usize;

    for (c, cue) in cues.iter().enumerate() {
        let first = cue.number_line.unwrap_or(cue.timing_line);
        while next < first {
            records.push(Record::Opaque(OpaqueRecord {
                span: lines[next].span,
                inserted: None,
            }));
            next += 1;
        }
        let mut last = if c + 1 < cues.len() {
            cues[c + 1].number_line.unwrap_or(cues[c + 1].timing_line)
        } else {
            lines.len()
        };
        while last > first + 1 && lines[last - 1].valid && trim(lines[last - 1].text).is_empty() {
            last -= 1;
        }
        let a = lines[first].span;
        let z = lines[last - 1].span;
        let id = LineId(next_line_id);
        next_line_id += 1;
        let start_ms = srt_time_milliseconds(&cue.legacy.start_lexeme);
        let end_ms = srt_time_milliseconds(&cue.legacy.end_lexeme);
        let cue_number = cue
            .number_line
            .map(|idx| trim_right(lines[idx].text).to_vec());
        let line = Line {
            id,
            style: hikari_subtitle::SharedBytes::from_bytes(b"Default"),
            start: TimeField::new(
                DocumentTime::from_microseconds(start_ms.saturating_mul(1_000)),
                cue.legacy.start_lexeme.as_slice(),
            ),
            end: TimeField::new(
                DocumentTime::from_microseconds(end_ms.saturating_mul(1_000)),
                cue.legacy.end_lexeme.as_slice(),
            ),
            text: cue.legacy.text.clone(),
            span: SourceSpan {
                offset: a.offset,
                length: z.offset + z.length - a.offset,
                terminator_length: z.terminator_length,
            },
            ..Line::default()
        }
        .with_cue_number(cue_number);
        records.push(Record::Line(SharedLine::new(line)));
        next = last;
    }

    while next < lines.len() {
        records.push(Record::Opaque(OpaqueRecord {
            span: lines[next].span,
            inserted: None,
        }));
        next += 1;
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
            format: SubtitleFormat::Srt,
            sections: vec![section].into(),
            extradata: Vec::new(),
            next_line_id,
            frame_rate: None,
            native: None,
        },
        diagnostics,
    }
}

/// Encodes an SRT document, copying unchanged spans verbatim and preserving cue numbers and newlines on edits.
pub fn encode_srt(parts: &DocumentParts<SharedLine>) -> Vec<u8> {
    let src: &[u8] = &parts.source;
    let mut out = Vec::with_capacity(src.len());
    if parts.encoding == TextEncoding::Utf8WithBom && src.len() >= 3 {
        out.extend_from_slice(&src[..3]);
    }
    let text_start = out.len();
    let mut nl = source_newline(src);
    let mut last_number = number_before_first_cue(parts);
    let mut renumbering = false;
    let mut source_end = None;

    for section in parts.sections.iter() {
        for record in section.records.iter() {
            let span = record_span(record);
            if let Record::Line(line) = record
                && line.inserted
            {
                separate_cue(&mut out, text_start, nl);
                if let Some(ref mut num) = last_number {
                    *num = num.saturating_add(1);
                    out.extend_from_slice(num.to_string().as_bytes());
                    out.extend_from_slice(nl);
                    renumbering = true;
                }
                out.extend_from_slice(&srt_time_text(line.start.value.microseconds() / 1_000));
                out.extend_from_slice(b" --> ");
                out.extend_from_slice(&srt_time_text(line.end.value.microseconds() / 1_000));
                out.extend_from_slice(nl);
                out.extend_from_slice(&replace_hard_breaks(&line.text, nl));
                out.extend_from_slice(nl);
                source_end = None;
                continue;
            }
            nl = newline_of(span).unwrap_or(nl);
            let follows_its_source = source_end.replace(span.full_end()) == Some(span.offset);
            let Record::Line(line) = record else {
                if !follows_its_source {
                    end_open_line(&mut out, text_start, nl);
                }
                out.extend_from_slice(&src[span.offset..span.full_end()]);
                continue;
            };
            if !follows_its_source {
                separate_cue(&mut out, text_start, nl);
            }
            let number = line.cue_number().map(|written| {
                let next = last_number.map_or(1, |last| last.saturating_add(1));
                let own = atoi(written);
                renumbering &= own < next;
                last_number = Some(if renumbering { next } else { own });
                if renumbering {
                    Cow::Owned(next.to_string().into_bytes())
                } else {
                    Cow::Borrowed(written)
                }
            });
            if let Some(number) = &number {
                out.extend_from_slice(number);
            }
            if !line.edited {
                let number_length = line.cue_number().map_or(0, <[u8]>::len);
                out.extend_from_slice(&src[span.offset + number_length..span.full_end()]);
                continue;
            }
            if number.is_some() {
                out.extend_from_slice(nl);
            }
            out.extend_from_slice(&srt_time_text(line.start.value.microseconds() / 1_000));
            out.extend_from_slice(b" --> ");
            out.extend_from_slice(&srt_time_text(line.end.value.microseconds() / 1_000));
            out.extend_from_slice(nl);
            let source = &src[span.offset..span.end()];
            if valid_utf8(source) {
                out.extend_from_slice(&replace_hard_breaks(&line.text, nl));
            } else {
                out.extend_from_slice(&with_unreadable_lines(source, &line.text, nl));
            }
            out.extend_from_slice(&src[span.end()..span.full_end()]);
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
