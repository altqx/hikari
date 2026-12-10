use crate::extradata::{extradata_line, extradata_prefix_text, plan_extradata};
use crate::reader::UNCONFIRMED_EFFECT;
use hikari_subtitle::{
    DocumentParts, GroupMarker, LineFields, LineView, LineVisibility, Record, Section, SectionKind,
    SourceSpan, TextEncoding,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SaveOptions {
    /// Writes a TLMode original as a Comment; an unchanged pair with a translation or Unconfirmed is then rewritten
    /// too, keeping its translation line's bytes.
    pub hide_original_on_video: bool,
    /// The script the video renderer reads: TLMode pairs become their original and translation lines, `[Fonts]` is
    /// left out, and Lines outside `[Events]` move into one.
    pub renderer: bool,
}

/// `h:mm:ss.cc` from milliseconds, truncated to centiseconds, as legacy's `%01i:%02i:%02i.%02i`.
pub fn ass_time_text(milliseconds: i64) -> String {
    let (csec, sec, min, hours) = (
        milliseconds / 10,
        milliseconds / 1000,
        milliseconds / 60_000,
        milliseconds / 3_600_000,
    );
    format!("{hours}:{:02}:{:02}.{:02}", min % 60, sec % 60, csec % 100)
}

fn group_marker_text(marker: GroupMarker) -> &'static [u8] {
    match marker {
        GroupMarker::Description => b"[tree_description]",
        GroupMarker::Opened => b"[tree_opened]",
        GroupMarker::Closed => b"[tree_closed]",
        GroupMarker::None => b"",
    }
}

fn push_u64(out: &mut Vec<u8>, mut value: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[i..]);
}

fn push_i64(out: &mut Vec<u8>, value: i64) {
    if value < 0 {
        out.push(b'-');
    }
    push_u64(out, value.unsigned_abs());
}

fn push_two_digits(out: &mut Vec<u8>, value: u8) {
    out.push(b'0' + value / 10);
    out.push(b'0' + value % 10);
}

fn push_ass_time(out: &mut Vec<u8>, milliseconds: i64) {
    if milliseconds < 0 {
        out.extend_from_slice(ass_time_text(milliseconds).as_bytes());
        return;
    }
    let ms = milliseconds as u64;
    let csec = (ms / 10) % 100;
    let sec = (ms / 1000) % 60;
    let min = (ms / 60_000) % 60;
    let hours = ms / 3_600_000;
    push_u64(out, hours);
    out.push(b':');
    push_two_digits(out, min as u8);
    out.push(b':');
    push_two_digits(out, sec as u8);
    out.push(b'.');
    push_two_digits(out, csec as u8);
}

/// One event line without its terminator, from `v` (the Line's fields, possibly swapped). `text_prefix` goes before
/// the text, such as an extradata block.
pub fn ass_line_text<L: LineFields + Clone>(
    line: &L,
    v: &LineView<'_>,
    text_prefix: &[u8],
    out: &mut Vec<u8>,
) {
    out.extend_from_slice(if v.comment {
        b"Comment: "
    } else {
        b"Dialogue: "
    });
    push_i64(out, v.layer);
    out.push(b',');
    push_ass_time(out, v.start.microseconds() / 1000);
    out.push(b',');
    push_ass_time(out, v.end.microseconds() / 1000);
    out.push(b',');
    out.extend_from_slice(v.style);
    out.push(b',');
    if v.group == GroupMarker::None {
        match v.visibility {
            LineVisibility::Hidden => out.extend_from_slice(b"[hidden]"),
            LineVisibility::VisibleBlock => out.extend_from_slice(b"[visible]"),
            LineVisibility::Visible => {}
        }
    } else {
        for marker in line.outer_groups() {
            out.extend_from_slice(group_marker_text(marker));
        }
        out.extend_from_slice(group_marker_text(v.group));
    }
    if v.bookmark {
        out.extend_from_slice(b"[bookmark]");
    }
    out.extend_from_slice(v.actor);
    out.push(b',');
    push_i64(out, v.margin_left);
    out.push(b',');
    push_i64(out, v.margin_right);
    out.push(b',');
    push_i64(out, v.margin_vertical);
    out.push(b',');
    out.extend_from_slice(v.effect);
    out.push(b',');
    out.extend_from_slice(text_prefix);
    out.extend_from_slice(v.text);
}

fn record_span<L: LineFields + Clone>(record: &Record<L>) -> SourceSpan {
    match record {
        Record::Line(line) => line.span(),
        Record::Style(r) => r.span,
        Record::Property(r) => r.span,
        Record::Format(r) => r.span,
        Record::Opaque(r) => r.span,
    }
}

fn source_newline(source: &[u8]) -> &'static [u8] {
    match source.iter().position(|&c| c == b'\n') {
        Some(i) if i > 0 && source[i - 1] == b'\r' => b"\r\n",
        _ => b"\n",
    }
}

fn starts_with_comment(source: &[u8], span: &SourceSpan) -> bool {
    span.length >= b"Comment".len() && source[span.offset..].starts_with(b"Comment")
}

fn ends_with_blank_line(out: &[u8]) -> bool {
    matches!(out, [.., b'\n', b'\n'] | [.., b'\n', b'\r', b'\n'])
}

struct Newlines {
    newline: &'static [u8],
    open_end: bool,
}

impl Newlines {
    fn see(&mut self, span: &SourceSpan) {
        match span.terminator_length {
            2 => self.newline = b"\r\n",
            1 => self.newline = b"\n",
            _ => {}
        }
        if span.full_len() > 0 {
            self.open_end = span.terminator_length == 0;
        }
    }
}

struct Writer<'a, L: Clone> {
    document: &'a DocumentParts<L>,
    options: SaveOptions,
    out: Vec<u8>,
    held: Vec<u8>,
    to_held: bool,
    pending_copy: Option<(usize, usize)>,
    newlines: Newlines,
}

impl<L: LineFields + Clone> Writer<'_, L> {
    fn flush_copy(&mut self) {
        if let Some((from, count)) = self.pending_copy.take() {
            let source = &self.document.source;
            let sink = if self.to_held {
                &mut self.held
            } else {
                &mut self.out
            };
            sink.extend_from_slice(&source[from..from + count]);
        }
    }

    fn set_to_held(&mut self, to_held: bool) {
        if self.to_held != to_held {
            self.flush_copy();
            self.to_held = to_held;
        }
    }

    fn sink(&mut self) -> &mut Vec<u8> {
        self.flush_copy();
        if self.to_held {
            &mut self.held
        } else {
            &mut self.out
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        self.sink().extend_from_slice(bytes);
    }

    fn copy(&mut self, from: usize, count: usize) {
        if count == 0 {
            return;
        }
        if let Some((start, len)) = self.pending_copy
            && start + len == from
        {
            self.pending_copy = Some((start, len + count));
            return;
        }
        self.flush_copy();
        self.pending_copy = Some((from, count));
    }

    fn copy_terminator(&mut self, span: &SourceSpan) {
        self.copy(span.end(), usize::from(span.terminator_length));
    }

    fn wrap(&mut self, body: &[u8]) {
        let newline = self.newlines.newline;
        if self.newlines.open_end {
            self.append(newline);
            self.append(body);
        } else {
            self.append(body);
            self.append(newline);
        }
    }

    fn flush_held(&mut self) {
        self.flush_copy();
        if self.held.is_empty() {
            return;
        }
        if self.newlines.open_end {
            self.append(self.newlines.newline);
        }
        let held = std::mem::take(&mut self.held);
        self.out.extend_from_slice(&held);
        self.newlines.open_end = false;
    }

    fn start_appended_section(&mut self) {
        self.flush_copy();
        if self.newlines.open_end {
            self.append(self.newlines.newline);
        }
        if !self.out.is_empty() && !ends_with_blank_line(&self.out) {
            self.append(self.newlines.newline);
        }
    }
}

struct Tl<'a> {
    mode: &'a [u8],
    style: &'a [u8],
}

impl Tl<'_> {
    fn yes(&self) -> bool {
        self.mode == b"Yes"
    }

    fn pairs(&self) -> bool {
        !self.mode.is_empty() && self.mode != b"Translated"
    }
}

fn estimated_capacity<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    options: SaveOptions,
) -> usize {
    let mut fonts = false;
    let mut kept_records = 0usize;
    for section in &document.sections {
        fonts = section.kind == SectionKind::Fonts || (fonts && section.continues_attachment());
        if (options.renderer && fonts) || (options.renderer && section.kind == SectionKind::Hikari)
        {
            continue;
        }
        kept_records += section.records.len();
        if kept_records > 256 {
            return document.source.len() + 64;
        }
    }
    let mut bytes = 256usize;
    fonts = false;
    for section in &document.sections {
        fonts = section.kind == SectionKind::Fonts || (fonts && section.continues_attachment());
        if (options.renderer && fonts) || (options.renderer && section.kind == SectionKind::Hikari)
        {
            continue;
        }
        bytes += section
            .header_span
            .map_or(section.header.len() + 2, |sp| sp.full_len());
        for record in section.records.iter() {
            let full_len = record_span(record).full_len();
            bytes += if full_len > 0 { full_len } else { 128 };
        }
    }
    bytes
}

fn verbatim_source<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    options: SaveOptions,
) -> bool {
    if options.renderer || options.hide_original_on_video {
        return false;
    }
    let mut cursor = match document.encoding {
        TextEncoding::Utf8 => 0,
        TextEncoding::Utf8WithBom => 3,
    };
    if document.source.len() < cursor {
        return false;
    }
    for section in &document.sections {
        if let Some(h) = section.header_span {
            if h.offset != cursor {
                return false;
            }
            cursor = h.full_end();
        } else if !section.header.is_empty() {
            return false;
        }
        for record in section.records.iter() {
            let span = match record {
                Record::Line(line) if line.is_plain() => line.span(),
                Record::Style(s) if !s.inserted && !s.edited => s.span,
                Record::Property(p) if !p.inserted && !p.edited => p.span,
                Record::Format(f) => f.span,
                Record::Opaque(o) if o.inserted.is_none() => o.span,
                _ => return false,
            };
            if span.offset != cursor {
                return false;
            }
            cursor = span.full_end();
        }
    }
    cursor == document.source.len()
}

/// Every record whose source span is still valid is copied byte for byte, terminator included. An edited Line is
/// regenerated and keeps its terminator. An unchanged Document encodes to exactly its input.
pub fn encode_ass<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    options: SaveOptions,
) -> Vec<u8> {
    if verbatim_source(document, options) {
        return document.source.to_vec();
    }
    let tl = Tl {
        mode: document.script_info(b"TLMode").unwrap_or_default(),
        style: document.script_info(b"TLMode Style").unwrap_or_default(),
    };
    let mut w = Writer {
        document,
        options,
        out: Vec::with_capacity(estimated_capacity(document, options)),
        held: Vec::new(),
        to_held: false,
        pending_copy: None,
        newlines: Newlines {
            newline: b"\n",
            open_end: false,
        },
    };
    if document.encoding == TextEncoding::Utf8WithBom {
        w.copy(0, 3);
    }
    let plan = if options.renderer {
        Default::default()
    } else {
        plan_extradata(document)
    };
    let event_text = |line: &L, v: &LineView<'_>| {
        let prefix = plan
            .ids
            .get(&v.id)
            .map(|ids| extradata_prefix_text(ids))
            .unwrap_or_default();
        let mut text = Vec::new();
        ass_line_text(line, v, &prefix, &mut text);
        text
    };
    let sections = &document.sections;
    let extradata_section = sections
        .iter()
        .rposition(|s| s.kind == SectionKind::AegisubExtradata);
    let last_entry = extradata_section.and_then(|i| {
        sections[i]
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| record_span(r).length > 0)
            .last()
            .map(|(r, _)| (i, r))
    });
    let before_embedded = sections
        .iter()
        .rposition(|s| {
            s.kind != SectionKind::Fonts
                && s.kind != SectionKind::Graphics
                && !s.continues_attachment()
        })
        .map_or(Some(0), |i| Some(i + 1))
        .filter(|i| *i < sections.len());
    let write_added_extradata = |w: &mut Writer<'_, L>| {
        for entry in &plan.added {
            w.wrap(&extradata_line(entry));
            w.newlines.open_end = false;
        }
    };
    let write_new_extradata_section = |w: &mut Writer<'_, L>| {
        if extradata_section.is_some() || plan.added.is_empty() {
            return;
        }
        w.start_appended_section();
        let header = [b"[Aegisub Extradata]".as_slice(), w.newlines.newline].concat();
        w.append(&header);
        w.newlines.open_end = false;
        write_added_extradata(w);
        if before_embedded.is_some() {
            w.append(w.newlines.newline);
        }
    };

    let mut fonts = false;
    let mut in_events = false;
    for (section_index, section) in sections.iter().enumerate() {
        if Some(section_index) == before_embedded {
            write_new_extradata_section(&mut w);
        }
        fonts = section.kind == SectionKind::Fonts || (fonts && section.continues_attachment());
        if options.renderer && fonts {
            continue;
        }
        let editor_only = options.renderer && section.kind == SectionKind::Hikari;
        if !editor_only && (section.header_span.is_some() || !section.header.is_empty()) {
            in_events = section.kind == SectionKind::Events;
        }
        let takes_held = options.renderer && !editor_only && section.kind == SectionKind::Events;
        let formatted = takes_held
            && section
                .records
                .iter()
                .any(|r| matches!(r, Record::Format(_)));
        let mut holds_own = formatted && !w.held.is_empty();
        let added = section.header_span.is_none() && !section.header.is_empty();
        if !editor_only {
            write_header(&mut w, section, added);
        }
        for (record_index, record) in section.records.iter().enumerate() {
            let line = match record {
                Record::Line(line) => Some(line),
                _ => None,
            };
            if editor_only && line.is_none() {
                continue;
            }
            let format = matches!(record, Record::Format(_));
            if format {
                holds_own = false;
            }
            if takes_held && !formatted && line.is_some() {
                w.flush_held();
            }
            let hold = options.renderer && line.is_some() && (!in_events || holds_own);
            let open_before = w.newlines.open_end;
            if hold {
                w.set_to_held(true);
                w.newlines.open_end = false;
            }
            let finish = write_record(&mut w, &tl, section, record, &event_text);
            if finish == Finish::Full && Some((section_index, record_index)) == last_entry {
                write_added_extradata(&mut w);
            }
            if hold {
                w.flush_copy();
                if w.held.last().is_some_and(|&c| c != b'\n') {
                    w.append(w.newlines.newline);
                }
                w.set_to_held(false);
                w.newlines.open_end = open_before;
            } else if takes_held && format {
                w.flush_held();
            }
        }
        if Some(section_index) == extradata_section && last_entry.is_none() {
            write_added_extradata(&mut w);
        }
        if takes_held {
            w.flush_held();
        }
        let trailing = matches!(
            section.kind,
            SectionKind::Hikari | SectionKind::Fonts | SectionKind::Graphics
        );
        if added && !editor_only && (!trailing || section_index + 1 != sections.len()) {
            w.append(w.newlines.newline);
        }
    }
    if before_embedded.is_none() {
        write_new_extradata_section(&mut w);
    }
    if !w.held.is_empty() {
        w.start_appended_section();
        let header = [b"[Events]".as_slice(), w.newlines.newline].concat();
        w.append(&header);
        w.newlines.open_end = false;
        w.flush_held();
    }
    w.flush_copy();
    w.out
}

fn write_header<L: LineFields + Clone>(w: &mut Writer<'_, L>, section: &Section<L>, added: bool) {
    if let Some(header_span) = &section.header_span {
        w.copy(header_span.offset, header_span.full_len());
        w.newlines.see(header_span);
    } else if added
        && matches!(
            section.kind,
            SectionKind::Hikari | SectionKind::Unknown | SectionKind::Fonts | SectionKind::Graphics
        )
    {
        w.start_appended_section();
        w.append(&section.header);
        w.append(w.newlines.newline);
        w.newlines.open_end = false;
    } else if added {
        w.newlines.newline = source_newline(&w.document.source);
        w.wrap(&section.header);
        w.newlines.open_end = false;
    }
}

fn tl_original<'a>(v: &LineView<'a>, tl_style: &'a [u8], comment: bool) -> LineView<'a> {
    let mut original = *v;
    original.style = tl_style;
    original.comment = comment;
    if v.unconfirmed {
        original.effect = UNCONFIRMED_EFFECT;
    }
    original
}

fn translated<'a>(v: &LineView<'a>) -> LineView<'a> {
    LineView {
        text: v.translation,
        ..*v
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finish {
    Early,
    Full,
}

fn write_record<L: LineFields + Clone>(
    w: &mut Writer<'_, L>,
    tl: &Tl<'_>,
    section: &Section<L>,
    record: &Record<L>,
    event_text: &impl Fn(&L, &LineView<'_>) -> Vec<u8>,
) -> Finish {
    let options = w.options;
    let span = record_span(record);
    if matches!(record, Record::Line(line) if line.is_plain()) {
        w.newlines.see(&span);
        w.copy(span.offset, span.full_len());
        return Finish::Full;
    }
    let generated: Option<Vec<u8>> = match record {
        Record::Property(p) if p.inserted || p.edited => {
            let separator: &[u8] = if section.kind == SectionKind::Hikari {
                b"="
            } else {
                b": "
            };
            Some([p.key.as_slice(), separator, &p.value].concat())
        }
        Record::Style(s) if s.inserted || s.edited => {
            Some([b"Style: ".as_slice(), &s.fields.join(&b","[..])].concat())
        }
        Record::Opaque(o) => o.inserted.as_deref().map(<[u8]>::to_vec),
        _ => None,
    };
    let inserted = match record {
        Record::Property(p) => p.inserted,
        Record::Style(s) => s.inserted,
        Record::Opaque(o) => o.inserted.is_some(),
        _ => false,
    };
    if inserted {
        w.wrap(generated.as_deref().unwrap_or_default());
        w.newlines.open_end = false;
        return Finish::Early;
    }
    let line = match record {
        Record::Line(line) => Some(line),
        _ => None,
    };
    if let Some(line) = line {
        let v = line.view();
        let has_translation = !v.translation.is_empty();
        let renderer_pair = if tl.yes() {
            v.original_span.is_some() || has_translation || v.unconfirmed
        } else {
            has_translation
        };
        if options.renderer && renderer_pair {
            let newline = w.newlines.newline;
            if v.inserted {
                let open_end = w.newlines.open_end;
                let sink = w.sink();
                if open_end {
                    sink.extend_from_slice(newline);
                }
                if tl.yes() && has_translation {
                    if !options.hide_original_on_video {
                        let mut original = v;
                        if !tl.style.is_empty() {
                            original.style = tl.style;
                            if v.unconfirmed {
                                original.effect = UNCONFIRMED_EFFECT;
                            }
                        }
                        ass_line_text(line, &original, &[], sink);
                        sink.extend_from_slice(newline);
                    }
                    ass_line_text(line, &translated(&v), &[], sink);
                } else {
                    ass_line_text(line, &v, &[], sink);
                }
                if !open_end {
                    sink.extend_from_slice(newline);
                }
                w.newlines.open_end = false;
            } else {
                w.newlines.see(&span);
                let sink = w.sink();
                if tl.yes() && has_translation {
                    if !options.hide_original_on_video {
                        let mut original = v;
                        if !tl.style.is_empty() {
                            original.style = tl.style;
                            if v.unconfirmed {
                                original.effect = UNCONFIRMED_EFFECT;
                            }
                        }
                        ass_line_text(line, &original, &[], sink);
                        sink.extend_from_slice(newline);
                    }
                    ass_line_text(line, &translated(&v), &[], sink);
                } else {
                    ass_line_text(line, &v, &[], sink);
                }
                w.copy_terminator(&span);
            }
            return Finish::Early;
        }
        if v.inserted {
            if tl.pairs() && (has_translation || v.unconfirmed) {
                let mut original = Vec::new();
                ass_line_text(
                    line,
                    &tl_original(&v, tl.style, v.comment || options.hide_original_on_video),
                    &[],
                    &mut original,
                );
                w.wrap(&original);
                w.newlines.open_end = false;
                w.wrap(&event_text(line, &translated(&v)));
            } else {
                let single = if !tl.mode.is_empty() && has_translation {
                    translated(&v)
                } else {
                    v
                };
                w.wrap(&event_text(line, &single));
            }
            w.newlines.open_end = false;
            return Finish::Early;
        }
    }
    w.newlines.see(&span);
    if let Some(generated) = generated {
        w.append(&generated);
        w.copy_terminator(&span);
        return Finish::Early;
    }
    match line.map(|line| (line, line.view())) {
        Some((line, v))
            if v.edited
                && (v.original_span.is_some() || !v.translation.is_empty())
                && !tl.mode.is_empty() =>
        {
            let has_translation = !v.translation.is_empty();
            if tl.pairs() && (has_translation || v.unconfirmed) {
                let mut original = Vec::new();
                ass_line_text(
                    line,
                    &tl_original(&v, tl.style, v.comment || options.hide_original_on_video),
                    &[],
                    &mut original,
                );
                w.append(&original);
                match v.original_span {
                    Some(original_span) => w.copy_terminator(&original_span),
                    None => w.append(if span.terminator_length == 1 {
                        b"\n"
                    } else {
                        b"\r\n"
                    }),
                }
                w.append(&event_text(line, &translated(&v)));
            } else {
                let single = if has_translation { translated(&v) } else { v };
                w.append(&event_text(line, &single));
            }
            w.copy_terminator(&span);
        }
        Some((line, v)) if v.edited => {
            w.append(&event_text(line, &v));
            w.copy_terminator(&span);
        }
        Some((line, v))
            if options.hide_original_on_video
                && tl.pairs()
                && (!v.translation.is_empty() || v.unconfirmed)
                && v.original_span.is_some_and(|original| {
                    !starts_with_comment(&w.document.source, &original)
                }) =>
        {
            let original_span = v.original_span.expect("checked by the guard");
            let mut original = Vec::new();
            ass_line_text(line, &tl_original(&v, tl.style, true), &[], &mut original);
            w.append(&original);
            let from = original_span.end();
            w.copy(from, span.full_end() - from);
        }
        _ => w.copy(span.offset, span.full_len()),
    }
    Finish::Full
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_ass_time_matches_ass_time_text_for_edge_values() {
        for ms in [
            -3_661_230,
            -10,
            0,
            9,
            10,
            999,
            1_000,
            59_999,
            60_000,
            3_599_999,
            3_600_000,
            35_999_990,
            360_000_000,
        ] {
            let mut out = Vec::new();
            push_ass_time(&mut out, ms);
            assert_eq!(out, ass_time_text(ms).as_bytes(), "ms={ms}");
        }
    }

    #[test]
    fn push_i64_matches_display_for_edge_values() {
        for value in [i64::MIN, -9999, -1, 0, 1, 42, 9999, i64::MAX] {
            let mut out = Vec::new();
            push_i64(&mut out, value);
            assert_eq!(out, value.to_string().as_bytes(), "value={value}");
        }
    }
}
