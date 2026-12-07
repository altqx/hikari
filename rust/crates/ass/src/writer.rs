use crate::extradata::{extradata_line, extradata_prefix_text, plan_extradata};
use crate::reader::UNCONFIRMED_EFFECT;
use hikari_subtitle::{
    DocumentParts, DocumentTime, GroupMarker, LineFields, LineView, LineVisibility, Record,
    Section, SectionKind, SourceSpan, TextEncoding,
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

fn time_text(time: DocumentTime) -> String {
    ass_time_text(time.microseconds() / 1000)
}

/// One event line without its terminator, from `v` (the Line's fields, possibly swapped). `text_prefix` goes before
/// the text, such as an extradata block.
pub fn ass_line_text<L: LineFields>(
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
    out.extend_from_slice(
        format!("{},{},{},", v.layer, time_text(v.start), time_text(v.end)).as_bytes(),
    );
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
    out.extend_from_slice(
        format!(
            ",{},{},{},",
            v.margin_left, v.margin_right, v.margin_vertical
        )
        .as_bytes(),
    );
    out.extend_from_slice(v.effect);
    out.push(b',');
    out.extend_from_slice(text_prefix);
    out.extend_from_slice(v.text);
}

fn record_span<L: LineFields>(record: &Record<L>) -> SourceSpan {
    match record {
        Record::Line(line) => line.view().span,
        Record::Style(r) => r.span,
        Record::Property(r) => r.span,
        Record::Format(r) => r.span,
        Record::Opaque(r) => r.span,
    }
}

/// A section with an unknown, bracketed header of printable non-lowercase characters continues the attachment data
/// before it, as libass reads uuencoded lines that start with '['.
pub fn continues_attachment<L>(section: &Section<L>) -> bool {
    section.kind == SectionKind::Unknown
        && section.header.first() == Some(&b'[')
        && section.header.iter().all(|&c| (33..=96).contains(&c))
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
        if span.length + span.terminator_length > 0 {
            self.open_end = span.terminator_length == 0;
        }
    }
}

struct Writer<'a, L> {
    document: &'a DocumentParts<L>,
    options: SaveOptions,
    out: Vec<u8>,
    held: Vec<u8>,
    to_held: bool,
    newlines: Newlines,
}

impl<L: LineFields> Writer<'_, L> {
    fn sink(&mut self) -> &mut Vec<u8> {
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
        let source = &self.document.source;
        let sink = if self.to_held {
            &mut self.held
        } else {
            &mut self.out
        };
        sink.extend_from_slice(&source[from..from + count]);
    }

    fn copy_terminator(&mut self, span: &SourceSpan) {
        self.copy(span.end(), span.terminator_length);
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

/// Every record whose source span is still valid is copied byte for byte, terminator included. An edited Line is
/// regenerated and keeps its terminator. An unchanged Document encodes to exactly its input.
pub fn encode_ass<L: LineFields>(document: &DocumentParts<L>, options: SaveOptions) -> Vec<u8> {
    let tl = Tl {
        mode: document.script_info(b"TLMode").unwrap_or_default(),
        style: document.script_info(b"TLMode Style").unwrap_or_default(),
    };
    let source = &document.source;
    let mut w = Writer {
        document,
        options,
        out: Vec::with_capacity(source.len() + 64),
        held: Vec::new(),
        to_held: false,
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
            .rposition(|r| record_span(r).length > 0)
            .map(|r| (i, r))
    });
    let before_embedded = sections
        .iter()
        .rposition(|s| {
            s.kind != SectionKind::Fonts
                && s.kind != SectionKind::Graphics
                && !continues_attachment(s)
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
        fonts = section.kind == SectionKind::Fonts || (fonts && continues_attachment(section));
        if options.renderer && fonts {
            continue;
        }
        // The [Hikari] section's header and properties are the editor's; its Lines are drawn as the others are.
        let editor_only = options.renderer && section.kind == SectionKind::Hikari;
        if !editor_only && (section.header_span.is_some() || !section.header.is_empty()) {
            in_events = section.kind == SectionKind::Events;
        }
        // The renderers read events only under [Events]: Lines held from other sections go into the next one, after
        // its Format line, or before its first Line when it has none.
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
            // A renderer Line outside [Events] goes to `held`, ending with a line end; the output's own open end is
            // kept for what follows.
            let hold = options.renderer && line.is_some() && (!in_events || holds_own);
            let open_before = w.newlines.open_end;
            if hold {
                w.to_held = true;
                w.newlines.open_end = false;
            }
            let reached_end = write_record(&mut w, &tl, section, record, &event_text);
            if reached_end && Some((section_index, record_index)) == last_entry {
                write_added_extradata(&mut w);
            }
            if hold {
                if w.held.last().is_some_and(|&c| c != b'\n') {
                    w.append(w.newlines.newline);
                }
                w.to_held = false;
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
        // The added Script Info at the top, and an added [Hikari] before embedded data, end with a blank line before
        // the next section.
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
        // No [Events] section after them: one of their own at the end.
        w.start_appended_section();
        let header = [b"[Events]".as_slice(), w.newlines.newline].concat();
        w.append(&header);
        w.newlines.open_end = false;
        w.flush_held();
    }
    w.out
}

fn write_header<L: LineFields>(w: &mut Writer<'_, L>, section: &Section<L>, added: bool) {
    if let Some(header_span) = &section.header_span {
        w.copy(
            header_span.offset,
            header_span.length + header_span.terminator_length,
        );
        w.newlines.see(header_span);
    } else if added
        && matches!(
            section.kind,
            SectionKind::Hikari | SectionKind::Unknown | SectionKind::Fonts | SectionKind::Graphics
        )
    {
        // An added [Hikari] section (at the end, or before trailing embedded data), [Aegisub Project Garbage],
        // [Fonts] or [Graphics]: after a blank line, in the line ends of the record before it.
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

// False when the record ended early, as the C++ `continue`s do.
fn write_record<L: LineFields>(
    w: &mut Writer<'_, L>,
    tl: &Tl<'_>,
    section: &Section<L>,
    record: &Record<L>,
    event_text: &impl Fn(&L, &LineView<'_>) -> Vec<u8>,
) -> bool {
    let options = w.options;
    let span = record_span(record);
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
        Record::Opaque(o) => o.inserted.clone(),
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
        return false;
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
            let mut lines = Vec::new();
            if tl.yes() && has_translation {
                if !options.hide_original_on_video {
                    let mut original = v;
                    if !tl.style.is_empty() {
                        original.style = tl.style;
                        if v.unconfirmed {
                            original.effect = UNCONFIRMED_EFFECT;
                        }
                    }
                    ass_line_text(line, &original, &[], &mut lines);
                    lines.extend_from_slice(w.newlines.newline);
                }
                ass_line_text(line, &translated(&v), &[], &mut lines);
            } else {
                ass_line_text(line, &v, &[], &mut lines);
            }
            if v.inserted {
                w.wrap(&lines);
                w.newlines.open_end = false;
            } else {
                w.newlines.see(&span);
                w.append(&lines);
                w.copy_terminator(&span);
            }
            return false;
        }
        if v.inserted {
            // In translation mode a Line given a translation is an original line plus its translation line, as for
            // edited Lines below.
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
            return false;
        }
    }
    w.newlines.see(&span);
    if let Some(generated) = generated {
        w.append(&generated);
        w.copy_terminator(&span);
        return false;
    }
    match line.map(|line| (line, line.view())) {
        // A TLMode pair, or a Line that was given a translation, is written as an original line plus its
        // translation line.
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
            // With the option on every original is written again as a Comment; the translation line after it keeps
            // its bytes.
            let original_span = v.original_span.expect("checked by the guard");
            let mut original = Vec::new();
            ass_line_text(line, &tl_original(&v, tl.style, true), &[], &mut original);
            w.append(&original);
            let from = original_span.end();
            w.copy(from, span.end() + span.terminator_length - from);
        }
        _ => w.copy(span.offset, span.length + span.terminator_length),
    }
    true
}
