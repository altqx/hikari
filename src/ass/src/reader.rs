use crate::extradata::{
    extradata_by_id, extradata_prefix, link_generated_lines, parse_extradata_line,
    resolve_extradata,
};
use crate::legacy::{actor_markers, atoi, parse_ass_time};
use crate::text::{
    eq_ignore_ascii_case, find_byte, split_all, trim, trim_left, trim_right, valid_utf8,
};
use hikari_subtitle::{
    Chunked, Diagnostic, DiagnosticKind, DocumentParts, DocumentTime, FormatRecord, IntField, Line,
    LineId, OpaqueRecord, PropertyRecord, Record, Section, SectionKind, Severity, SharedBytes,
    SharedLine, SourceSpan, StyleRecord, SubtitleFormat, TextEncoding, TimeField,
};
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const UNCONFIRMED_EFFECT: &[u8] = br"\fD";
const LEGACY_UNCONFIRMED_EFFECT: &[u8] = b"\x0cD";

fn is_unconfirmed_effect(effect: &[u8]) -> bool {
    effect == UNCONFIRMED_EFFECT || effect == LEGACY_UNCONFIRMED_EFFECT
}

const EXCERPT_LIMIT: usize = 80;
const CANCEL_STRIDE: usize = 1024;
const MAX_STYLE_POOL: usize = 4096;
/// Default ceiling for fallible subtitle input loaders (256 MiB).
pub const MAX_SUBTITLE_INPUT_BYTES: usize = 256 * 1024 * 1024;

/// Failure returned by fallible subtitle loaders when untrusted inputs exceed size or memory limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleLoadError {
    InputTooLarge { bytes: usize, max_bytes: usize },
    AllocationFailed { requested_bytes: usize },
}

pub(crate) fn try_reserve_vec<T>(len: usize) -> Result<Vec<T>, SubtitleLoadError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| SubtitleLoadError::AllocationFailed {
            requested_bytes: len.saturating_mul(std::mem::size_of::<T>()),
        })?;
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub document: DocumentParts<SharedLine>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Fallibly loads an ASS buffer up to `max_bytes`, returning a typed error instead of aborting on OOM.
pub fn try_load_ass(bytes: &[u8], max_bytes: usize) -> Result<Loaded, SubtitleLoadError> {
    if bytes.len() > max_bytes {
        return Err(SubtitleLoadError::InputTooLarge {
            bytes: bytes.len(),
            max_bytes,
        });
    }
    let spans = try_reserve_vec::<SourceSpan>(bytes.len() / 64)?;
    Ok(Loader::with_spans(bytes, spans)
        .run(None, None)
        .expect("uncancellable ASS load never cancels"))
}

/// Keeps every byte: sections and records in authored order, each with its source span. What it can't
/// interpret stays opaque with a diagnostic. An unchanged result encodes to exactly `bytes`.
pub fn load_ass(bytes: &[u8]) -> Loaded {
    Loader::new(bytes)
        .run(None, None)
        .expect("uncancellable ASS load never cancels")
}

/// Like [`load_ass`], checking `cancel` and publishing byte offsets to `progress` periodically.
/// Returns `None` when cancelled.
pub fn load_ass_cancellable(
    bytes: &[u8],
    cancel: &AtomicBool,
    progress: &AtomicU64,
) -> Option<Loaded> {
    Loader::new(bytes).run(Some(cancel), Some(progress))
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

fn header_kind(header: &[u8]) -> SectionKind {
    if eq_ignore_ascii_case(header, b"[Aegisub Extradata]") {
        return SectionKind::AegisubExtradata;
    }
    // Prefix matches, as HikariSub legacy reads headers.
    const PREFIXES: [(&[u8], SectionKind); 7] = [
        (b"[Script Info]", SectionKind::ScriptInfo),
        (b"[V4+", SectionKind::Styles),
        (b"[V4", SectionKind::SsaStyles),
        (b"[Eve", SectionKind::Events),
        (b"[Fonts]", SectionKind::Fonts),
        (b"[Graphics]", SectionKind::Graphics),
        (b"[Hikari]", SectionKind::Hikari),
    ];
    PREFIXES
        .iter()
        .find(|(prefix, _)| header.starts_with(prefix))
        .map_or(SectionKind::Unknown, |(_, kind)| *kind)
}

fn fields(rest: &[u8]) -> Vec<Vec<u8>> {
    split_all(rest, b',')
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect()
}

fn int_field(lexeme: &[u8]) -> IntField {
    IntField::new(atoi(lexeme), lexeme)
}

fn split_event_prefix(view: &[u8]) -> Option<([&[u8]; 9], &[u8])> {
    let mut parts: [&[u8]; 9] = [&[]; 9];
    let mut pos = 0;
    for slot in &mut parts[..8] {
        let comma = find_byte(&view[pos..], b',')?;
        *slot = &view[pos..pos + comma];
        pos += comma + 1;
    }
    match find_byte(&view[pos..], b',') {
        Some(comma) => {
            parts[8] = &view[pos..pos + comma];
            Some((parts, &view[pos + comma + 1..]))
        }
        None => {
            parts[8] = &view[pos..];
            Some((parts, &[]))
        }
    }
}

struct Loader {
    source: Arc<[u8]>,
    encoding: TextEncoding,
    sections: Vec<Section<SharedLine>>,
    extradata: Vec<hikari_subtitle::ExtradataEntry>,
    has_extradata_refs: bool,
    next_line_id: u64,
    diagnostics: Vec<Diagnostic>,
    seen_kinds: BTreeSet<SectionKind>,
    spans: Vec<SourceSpan>,
    next: usize,
    tl_style: Option<Vec<u8>>,
    style_pool: HashSet<SharedBytes>,
}

impl Loader {
    fn new(bytes: &[u8]) -> Self {
        let spans = try_reserve_vec(bytes.len() / 64).unwrap_or_default();
        Self::with_spans(bytes, spans)
    }

    fn with_spans(bytes: &[u8], spans: Vec<SourceSpan>) -> Self {
        Self {
            source: Arc::from(bytes),
            encoding: TextEncoding::Utf8,
            sections: Vec::new(),
            extradata: Vec::new(),
            has_extradata_refs: false,
            next_line_id: 1,
            diagnostics: Vec::new(),
            seen_kinds: BTreeSet::new(),
            spans,
            next: 0,
            tl_style: None,
            style_pool: HashSet::new(),
        }
    }

    #[inline]
    fn intern_style(&mut self, style: &[u8]) -> SharedBytes {
        if style.is_empty() || style == b"Default" {
            return SharedBytes::from_bytes(style);
        }
        if let Some(shared) = self.style_pool.get(style) {
            return shared.clone();
        }
        let shared = SharedBytes::from_bytes(style);
        if self.style_pool.len() < MAX_STYLE_POOL {
            self.style_pool.insert(shared.clone());
        }
        shared
    }

    fn run(mut self, cancel: Option<&AtomicBool>, progress: Option<&AtomicU64>) -> Option<Loaded> {
        if is_cancelled(cancel) {
            return None;
        }
        let b = Arc::clone(&self.source);
        let mut pos = 0;
        if b.starts_with(&[0xef, 0xbb, 0xbf]) {
            self.encoding = TextEncoding::Utf8WithBom;
            pos = 3;
        } else if b.starts_with(&[0xff, 0xfe]) || b.starts_with(&[0xfe, 0xff]) {
            self.diagnose(Severity::Error, DiagnosticKind::UnsupportedEncoding, 0, &[]);
            let span = SourceSpan {
                offset: 0,
                length: b.len(),
                terminator_length: 0,
            };
            self.current().records.push(Record::Opaque(OpaqueRecord {
                span,
                inserted: None,
            }));
            if let Some(p) = progress {
                p.store(b.len() as u64, Ordering::Relaxed);
            }
            return Some(self.finish());
        }
        let all_utf8 = valid_utf8(&b[pos..]);
        let mut scanned = 0usize;
        while pos < b.len() {
            if scanned.is_multiple_of(CANCEL_STRIDE) && is_cancelled(cancel) {
                return None;
            }
            scanned += 1;
            let end = find_byte(&b[pos..], b'\n').map_or(b.len(), |n| pos + n);
            let mut span = SourceSpan {
                offset: pos,
                length: end - pos,
                terminator_length: u8::from(end < b.len()),
            };
            if span.terminator_length == 1 && span.length > 0 && b[end - 1] == b'\r' {
                span.length -= 1;
                span.terminator_length = 2;
            }
            self.spans.push(span);
            pos = if end < b.len() { end + 1 } else { end };
        }
        let mut parsed = 0usize;
        while self.next < self.spans.len() {
            let span = self.spans[self.next];
            if parsed.is_multiple_of(CANCEL_STRIDE) {
                if is_cancelled(cancel) {
                    return None;
                }
                if let Some(p) = progress {
                    p.store(span.offset as u64, Ordering::Relaxed);
                }
            }
            parsed += 1;
            self.next += 1;
            self.line(&b, span, all_utf8);
        }
        if is_cancelled(cancel) {
            return None;
        }
        self.resolve_extra();
        if let Some(p) = progress {
            p.store(b.len() as u64, Ordering::Relaxed);
        }
        Some(self.finish())
    }

    fn finish(self) -> Loaded {
        Loaded {
            document: DocumentParts {
                source: self.source,
                encoding: self.encoding,
                format: SubtitleFormat::Ass,
                sections: self.sections.into(),
                extradata: self.extradata,
                next_line_id: self.next_line_id,
                frame_rate: None,
                native: None,
            },
            diagnostics: self.diagnostics,
        }
    }

    fn current(&mut self) -> &mut Section<SharedLine> {
        if self.sections.is_empty() {
            self.sections.push(Section::default());
        }
        self.sections.last_mut().expect("a section was just added")
    }

    fn new_line_id(&mut self) -> LineId {
        let id = LineId(self.next_line_id);
        self.next_line_id += 1;
        id
    }

    fn resolve_extra(&mut self) {
        if !self.has_extradata_refs {
            return;
        }
        let by_id = extradata_by_id(&self.extradata);
        let mut touched = Vec::new();
        for (s_idx, section) in self.sections.iter_mut().enumerate() {
            for (r_idx, record) in section.records.iter_mut().enumerate() {
                if let Record::Line(line) = record
                    && !line.extradata_ids().is_empty()
                {
                    let inner = line.make_mut();
                    let extra = resolve_extradata(&by_id, inner.extradata_ids());
                    inner.set_extra(extra);
                    touched.push((s_idx, r_idx));
                }
            }
        }
        let lines = self
            .sections
            .iter_mut()
            .flat_map(|s| s.records.iter_mut())
            .filter_map(|record| match record {
                Record::Line(line) if !line.extradata_ids().is_empty() => Some(line.make_mut()),
                _ => None,
            });
        link_generated_lines(lines);
        for (s_idx, r_idx) in touched {
            if let Some(Record::Line(line)) = self.sections[s_idx].records.get_mut(r_idx) {
                line.refresh_meta();
            }
        }
    }

    fn diagnose(
        &mut self,
        severity: Severity,
        kind: DiagnosticKind,
        offset: usize,
        excerpt: &[u8],
    ) {
        let excerpt = excerpt[..excerpt.len().min(EXCERPT_LIMIT)].to_vec();
        self.diagnostics.push(Diagnostic {
            severity,
            kind,
            byte_offset: offset,
            excerpt,
        });
    }

    fn script_info(&self, key: &[u8]) -> Option<&[u8]> {
        self.sections
            .iter()
            .filter(|section| section.kind == SectionKind::ScriptInfo)
            .flat_map(|section| section.records.iter())
            .filter_map(|record| match record {
                Record::Property(p) if p.key == key => Some(p.value.as_slice()),
                _ => None,
            })
            .next_back()
    }

    fn line(&mut self, source: &[u8], span: SourceSpan, all_utf8: bool) {
        let raw = &source[span.offset..span.end()];
        if !all_utf8 && !valid_utf8(raw) {
            self.diagnose(
                Severity::Warning,
                DiagnosticKind::InvalidUtf8,
                span.offset,
                &[],
            );
            self.current().records.push(Record::Opaque(OpaqueRecord {
                span,
                inserted: None,
            }));
            return;
        }
        let view = trim_left(raw);
        if view.first() == Some(&b'[') {
            self.header(trim_right(view), span);
            return;
        }
        let kind = self.current().kind;
        // Events count in every section but [Fonts] and [Graphics], as HikariSub legacy loads them.
        if (view.starts_with(b"Dial") || view.starts_with(b"Comm"))
            && kind != SectionKind::Fonts
            && kind != SectionKind::Graphics
        {
            self.event(source, view, span, all_utf8);
            return;
        }
        let record = match kind {
            SectionKind::ScriptInfo
                if view.first().is_some_and(|&c| c != b';') && !view.starts_with(b"Format") =>
            {
                find_byte(view, b':').map(|colon| property(view, colon, span))
            }
            SectionKind::Hikari if view.first().is_some_and(|&c| c != b';') => {
                find_byte(view, b'=').map(|equals| property(view, equals, span))
            }
            SectionKind::Styles | SectionKind::SsaStyles if view.starts_with(b"Format:") => {
                Some(Record::Format(Box::new(FormatRecord {
                    fields: fields(&view[7..]),
                    span,
                })))
            }
            SectionKind::Styles | SectionKind::SsaStyles if view.starts_with(b"Style:") => {
                let parts = fields(&view[6..]);
                let name = parts
                    .first()
                    .map(|first| trim(first).to_vec())
                    .unwrap_or_default();
                Some(Record::Style(Box::new(StyleRecord {
                    name,
                    fields: parts,
                    span,
                    inserted: false,
                    edited: false,
                })))
            }
            SectionKind::Events if view.starts_with(b"Format:") => {
                Some(Record::Format(Box::new(FormatRecord {
                    fields: fields(&view[7..]),
                    span,
                })))
            }
            SectionKind::AegisubExtradata => {
                if let Some(entry) = parse_extradata_line(view) {
                    self.extradata.push(entry);
                }
                None
            }
            _ => None,
        };
        let record = record.unwrap_or(Record::Opaque(OpaqueRecord {
            span,
            inserted: None,
        }));
        self.current().records.push(record);
    }

    fn header(&mut self, text: &[u8], span: SourceSpan) {
        let kind = header_kind(text);
        if kind == SectionKind::Unknown {
            self.diagnose(
                Severity::Info,
                DiagnosticKind::UnknownSection,
                span.offset,
                text,
            );
        } else if !self.seen_kinds.insert(kind) {
            self.diagnose(
                Severity::Info,
                DiagnosticKind::RepeatedSection,
                span.offset,
                text,
            );
        }
        if kind == SectionKind::SsaStyles {
            self.diagnose(Severity::Info, DiagnosticKind::SsaStyles, span.offset, text);
        }
        if kind == SectionKind::Events {
            let yes = self.script_info(b"TLMode") == Some(b"Yes");
            self.tl_style = self
                .script_info(b"TLMode Style")
                .filter(|style| yes && !style.is_empty())
                .map(<[u8]>::to_vec);
        }
        self.sections.push(Section {
            kind,
            header: text.to_vec(),
            header_span: Some(span),
            records: Chunked::default(),
        });
    }

    fn time(&mut self, lexeme: &[u8], offset: usize) -> TimeField {
        let (ms, canonical) = parse_ass_time(lexeme);
        if !canonical {
            self.diagnose(
                Severity::Warning,
                DiagnosticKind::MalformedTime,
                offset,
                lexeme,
            );
        }
        TimeField::new(DocumentTime::from_microseconds(ms * 1000), lexeme)
    }

    fn event(&mut self, source: &[u8], view: &[u8], span: SourceSpan, all_utf8: bool) {
        let mut line = self.parse_event(view, span);
        if line.unparsed {
            self.diagnose(
                Severity::Warning,
                DiagnosticKind::MalformedEvent,
                span.offset,
                view,
            );
        }
        if self.tl_style.as_deref() == Some(line.style.as_slice())
            && self.pair(source, &mut line, view, all_utf8)
        {
            return;
        }
        line.id = self.new_line_id();
        self.current()
            .records
            .push(Record::Line(SharedLine::new(line)));
    }

    fn parse_event(&mut self, view: &[u8], span: SourceSpan) -> Line {
        let mut line = Line {
            span,
            ..Line::default()
        };
        let Some((parts, rest)) = split_event_prefix(view) else {
            line.unparsed = true;
            line.style = SharedBytes::from_bytes(b"Default");
            line.text = trim_right(view)
                .iter()
                .copied()
                .filter(|&c| c != b'\r')
                .collect();
            return line;
        };
        if !(view.starts_with(b"Dialogue") || view.starts_with(b"Comment")) {
            line.unparsed = true;
            line.style = SharedBytes::from_bytes(b"Default");
            line.text = trim_right(view)
                .iter()
                .copied()
                .filter(|&c| c != b'\r')
                .collect();
            return line;
        }
        let first = parts[0];
        line.comment = !first.starts_with(b"Dialogue");
        let layer: &[u8] =
            if find_byte(first, b'=').is_none() || crate::text::find(first, b"arked=").is_none() {
                find_byte(first, b' ').map_or(&[], |space| &first[space + 1..])
            } else {
                let equals = memchr::memrchr(b'=', first).expect("\"arked=\" holds an '='");
                &first[equals + 1..]
            };
        line.layer = int_field(layer);
        line.start = self.time(parts[1], span.offset);
        line.end = self.time(parts[2], span.offset);
        line.style = self.intern_style(parts[3]);
        line.actor = actor_markers(parts[4], &mut line);
        line.margin_left = int_field(parts[5]);
        line.margin_right = int_field(parts[6]);
        line.margin_vertical = int_field(parts[7]);
        line.effect = trim(parts[8]).to_vec();
        let mut text = rest;
        if let Some((ids, length)) = extradata_prefix(text) {
            self.has_extradata_refs = true;
            line.set_extradata_ids(ids);
            text = &text[length..];
        }
        line.text = trim(text).to_vec();
        line
    }

    fn pair(
        &mut self,
        source: &[u8],
        original: &mut Line,
        original_view: &[u8],
        all_utf8: bool,
    ) -> bool {
        let mut j = self.next;
        while j < self.spans.len()
            && self.spans[j].length == 0
            && self.spans[j].terminator_length != 2
        {
            j += 1;
        }
        let candidate = self
            .spans
            .get(j)
            .copied()
            .filter(|ps| all_utf8 || valid_utf8(&source[ps.offset..ps.end()]));
        let mut merged = match candidate {
            Some(ps) => {
                let raw = &source[ps.offset..ps.end()];
                let count = |c: u8| raw.iter().filter(|&&x| x == c).count();
                let braces = raw.starts_with(b"{")
                    && raw.ends_with(b"}")
                    && count(b'{') == 1
                    && count(b'}') == 1;
                if raw.starts_with(b";") || braces {
                    self.diagnose(
                        Severity::Warning,
                        DiagnosticKind::MalformedPair,
                        original.span.offset,
                        &original.text,
                    );
                    return false;
                }
                let mut merged = self.parse_event(raw, ps);
                merged.span = SourceSpan {
                    offset: original.span.offset,
                    length: ps.end() - original.span.offset,
                    terminator_length: ps.terminator_length,
                };
                self.next = j + 1;
                merged
            }
            None => Line {
                unparsed: true,
                style: SharedBytes::from_bytes(b"Default"),
                span: original.span,
                ..Line::default()
            },
        };
        if merged.unparsed {
            self.diagnose(
                Severity::Warning,
                DiagnosticKind::MalformedPair,
                original.span.offset,
                &original.text,
            );
        }
        merged.id = self.new_line_id();
        merged.set_original_span(Some(original.span));
        let translated_text = std::mem::take(&mut merged.text);
        merged.set_translation(translated_text);
        merged.text = std::mem::take(&mut original.text);
        if merged.extradata_ids().is_empty() && !original.extradata_ids().is_empty() {
            merged.set_extradata_ids(original.take_extradata_ids());
        }
        merged.unconfirmed = split_event_prefix(original_view)
            .is_some_and(|(parts, _)| is_unconfirmed_effect(parts[8]));
        self.current()
            .records
            .push(Record::Line(SharedLine::new(merged)));
        true
    }
}

fn property(view: &[u8], separator: usize, span: SourceSpan) -> Record<SharedLine> {
    Record::Property(Box::new(PropertyRecord {
        key: trim(&view[..separator]).to_vec(),
        value: trim(&view[separator + 1..]).to_vec(),
        span,
        edited: false,
        inserted: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line_formats::try_load_line_formats;
    use crate::srt::try_load_srt;

    #[test]
    fn fallible_loaders_reject_oversized_inputs_and_unallocatable_capacities() {
        let ass = b"[Events]\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hi\n";
        assert_eq!(
            try_load_ass(ass, 16).err(),
            Some(SubtitleLoadError::InputTooLarge {
                bytes: ass.len(),
                max_bytes: 16,
            })
        );
        assert_eq!(
            try_load_ass(ass, ass.len())
                .unwrap()
                .document
                .lines()
                .count(),
            1
        );

        let srt = b"1\n00:00:00,000 --> 00:00:01,000\nHi\n";
        assert_eq!(
            try_load_srt(srt, 8).err(),
            Some(SubtitleLoadError::InputTooLarge {
                bytes: srt.len(),
                max_bytes: 8,
            })
        );
        assert_eq!(
            try_load_srt(srt, srt.len())
                .unwrap()
                .document
                .lines()
                .count(),
            1
        );

        let microdvd = b"{0}{25}Hi\n";
        assert_eq!(
            try_load_line_formats(microdvd, 4).err(),
            Some(SubtitleLoadError::InputTooLarge {
                bytes: microdvd.len(),
                max_bytes: 4,
            })
        );

        assert_eq!(
            try_reserve_vec::<SourceSpan>(usize::MAX / std::mem::size_of::<SourceSpan>()),
            Err(SubtitleLoadError::AllocationFailed {
                requested_bytes: (usize::MAX / std::mem::size_of::<SourceSpan>())
                    .saturating_mul(std::mem::size_of::<SourceSpan>()),
            })
        );
    }
}
