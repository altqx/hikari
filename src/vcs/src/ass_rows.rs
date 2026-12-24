use std::borrow::Cow;
use std::collections::HashMap;

use hikari_ass::load_ass;
use hikari_hss::is_view_state_key;
use hikari_subtitle::{LineFields as _, Record, Section, SectionKind, SharedLine, SourceSpan};

use crate::ass_diff::{AssLineSnapshot, line_snapshot_from_doc};
use crate::ass_merge::VIEW_STATE;
use crate::porcelain::decode_text_bytes;

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];

/// How a file holds its text. A file that isn't in Unicode counts as [`TextForm::Bytes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextForm {
    Bytes,
    Utf8WithBom,
    Utf16Le,
    Utf16Be,
}

impl TextForm {
    pub(crate) fn of(file: &[u8]) -> Self {
        if file.starts_with(UTF8_BOM) {
            Self::Utf8WithBom
        } else if decode_text_bytes(file).is_none() {
            Self::Bytes
        } else if file.starts_with(UTF16_LE_BOM) {
            Self::Utf16Le
        } else if file.starts_with(UTF16_BE_BOM) {
            Self::Utf16Be
        } else {
            Self::Bytes
        }
    }

    /// The text without its BOM, in UTF-8 when the file is in Unicode.
    pub(crate) fn decode(file: &[u8]) -> Cow<'_, [u8]> {
        match Self::of(file) {
            Self::Bytes => Cow::Borrowed(file),
            Self::Utf8WithBom => Cow::Borrowed(&file[UTF8_BOM.len()..]),
            Self::Utf16Le | Self::Utf16Be => {
                Cow::Owned(decode_text_bytes(file).unwrap_or_default().into_bytes())
            }
        }
    }

    /// Whether another BOM follows the first one, which the reader would drop.
    pub(crate) fn repeats_bom(file: &[u8]) -> bool {
        [UTF8_BOM, UTF16_LE_BOM, UTF16_BE_BOM]
            .iter()
            .any(|bom| file.starts_with(&bom.repeat(2)))
    }

    pub(crate) fn can_hold(self, text: &[u8]) -> bool {
        match self {
            Self::Bytes | Self::Utf8WithBom => true,
            Self::Utf16Le | Self::Utf16Be => std::str::from_utf8(text).is_ok(),
        }
    }

    pub(crate) fn encode(self, text: Vec<u8>) -> Vec<u8> {
        let units = |to_bytes: fn(u16) -> [u8; 2]| {
            let text = String::from_utf8_lossy(&text);
            text.encode_utf16().flat_map(to_bytes).collect::<Vec<_>>()
        };
        match self {
            Self::Bytes => text,
            Self::Utf8WithBom => [UTF8_BOM, &text].concat(),
            Self::Utf16Le => [UTF16_LE_BOM, &units(u16::to_le_bytes)].concat(),
            Self::Utf16Be => [UTF16_BE_BOM, &units(u16::to_be_bytes)].concat(),
        }
    }
}

/// What a row is called in its section, such as a key, a Style or a font, and which one of that
/// name it is. A comment or an unknown row is called by its whole text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RowName {
    pub kind: u8,
    pub text: Vec<u8>,
    pub count: usize,
}

const KEY: u8 = 0;
const STYLE: u8 = 1;
const FIELDS: u8 = 2;
const ATTACHMENT: u8 = 3;
const EXTRADATA: u8 = 4;
const OTHER: u8 = 5;
const SECTION: u8 = 6;
const LINE: u8 = 7;

/// One row of the file as it is there. An embedded font or picture is one row.
#[derive(Debug, Clone)]
pub(crate) struct AssRow {
    pub name: RowName,
    /// The Line in this row, and its number among all of them.
    pub line: Option<(usize, AssLineSnapshot)>,
    pub text: Vec<u8>,
    pub line_end: Vec<u8>,
}

impl AssRow {
    /// Whether this is a comment, a blank line or another row without a name.
    pub(crate) fn is_nameless(&self) -> bool {
        self.name.kind == OTHER
    }

    /// Whether the text is the same to the byte, and both or neither end their line.
    pub(crate) fn is_exactly(&self, other: &Self) -> bool {
        self.text == other.text && self.line_end.is_empty() == other.line_end.is_empty()
    }

    pub(crate) fn is_same_as(&self, other: &Self) -> bool {
        match (&self.line, &other.line) {
            (Some((_, line)), Some((_, other))) => line.semantic_eq(other),
            _ => self.text.trim_ascii() == other.text.trim_ascii(),
        }
    }

    pub(crate) fn start(&self) -> i64 {
        self.line.as_ref().map_or(0, |(_, line)| line.start_us)
    }

    pub(crate) fn use_line_ends(&mut self, eol: &[u8]) {
        if !self.line_end.is_empty() {
            self.line_end = eol.to_vec();
        }
        if self.text.contains(&b'\n') {
            let lines = self.text.split(|&b| b == b'\n');
            let lines: Vec<_> = lines
                .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
                .collect();
            self.text = lines.join(eol);
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct AssSection {
    pub name: RowName,
    kind: SectionKind,
    pub header: Option<AssRow>,
    pub rows: Vec<AssRow>,
}

impl AssSection {
    pub(crate) fn is_events(&self) -> bool {
        self.kind == SectionKind::Events
    }

    pub(crate) fn is_view_state(&self, row: &AssRow) -> bool {
        let is_key =
            || row.name.kind == KEY && is_view_state_key(&String::from_utf8_lossy(&row.name.text));
        self.name.text.eq_ignore_ascii_case(VIEW_STATE)
            || (self.kind == SectionKind::ScriptInfo && is_key())
    }

    pub(crate) fn is_exactly(&self, other: &Self) -> bool {
        let (rows, others) = (self.all_rows(), other.all_rows());
        rows.clone().count() == others.clone().count()
            && rows.zip(others).all(|(row, other)| row.is_exactly(other))
    }

    pub(crate) fn all_rows(&self) -> impl Iterator<Item = &AssRow> + Clone {
        self.header.iter().chain(&self.rows)
    }

    pub(crate) fn is_same_as(&self, other: &Self) -> bool {
        self.rows.len() == other.rows.len()
            && self
                .rows
                .iter()
                .zip(&other.rows)
                .all(|(row, other)| row.is_same_as(other))
    }

    pub(crate) fn field_order(&self) -> Option<Vec<u8>> {
        let fields = self.rows.iter().find(|row| row.name.kind == FIELDS)?;
        let letters = fields.text.iter().filter(|b| !b.is_ascii_whitespace());
        Some(letters.map(u8::to_ascii_lowercase).collect())
    }
}

/// Every row of `text`, in order: written one after the other they are `text` again.
pub(crate) fn read_sections(text: &[u8]) -> Vec<AssSection> {
    let document = load_ass(text).document;
    let mut reader = Reader {
        text: &document.source,
        lines: 0,
    };
    let mut sections_of_name = HashMap::new();
    let sections = document.sections.iter();
    sections
        .map(|section| reader.section(section, &mut sections_of_name))
        .collect()
}

struct Reader<'a> {
    text: &'a [u8],
    lines: usize,
}

impl Reader<'_> {
    fn section(
        &mut self,
        section: &Section<SharedLine>,
        sections_of_name: &mut HashMap<(u8, Vec<u8>), usize>,
    ) -> AssSection {
        let name = section.header.to_ascii_lowercase();
        let name = counted(SECTION, name, sections_of_name);
        let header = section
            .header_span
            .map(|span| self.row(name.clone(), None, span));
        let mut rows_of_name = HashMap::new();
        let mut rows: Vec<AssRow> = Vec::new();
        for record in section.records.iter() {
            let (span, line) = match record {
                Record::Format(record) => (record.span, None),
                Record::Property(record) => (record.span, None),
                Record::Style(record) => (record.span, None),
                Record::Opaque(record) => (record.span, None),
                Record::Line(line) => {
                    let number = self.lines;
                    self.lines += 1;
                    let line = line_snapshot_from_doc(self.text, line);
                    (line_span(record), Some((number, line)))
                }
            };
            let text = &self.text[span.offset..span.end()];
            let (kind, name) = name_of(record, section.kind, &section.header, text);
            if kind == OTHER
                && is_attachments(section.kind)
                && !text.is_empty()
                && let Some(attachment) = rows.last_mut().filter(|row| row.name.kind == ATTACHMENT)
            {
                attachment.text.append(&mut attachment.line_end);
                attachment.text.extend_from_slice(text);
                attachment.line_end = self.text[span.end()..span.full_end()].to_vec();
                continue;
            }
            let name = counted(kind, name, &mut rows_of_name);
            rows.push(self.row(name, line, span));
        }
        AssSection {
            name,
            kind: section.kind,
            header,
            rows,
        }
    }

    fn row(
        &self,
        name: RowName,
        line: Option<(usize, AssLineSnapshot)>,
        span: SourceSpan,
    ) -> AssRow {
        AssRow {
            name,
            line,
            text: self.text[span.offset..span.end()].to_vec(),
            line_end: self.text[span.end()..span.full_end()].to_vec(),
        }
    }
}

fn line_span(record: &Record<SharedLine>) -> SourceSpan {
    match record {
        Record::Line(line) => line.view().span,
        _ => SourceSpan::default(),
    }
}

fn is_attachments(kind: SectionKind) -> bool {
    matches!(kind, SectionKind::Fonts | SectionKind::Graphics)
}

fn name_of(
    record: &Record<SharedLine>,
    section: SectionKind,
    header: &[u8],
    text: &[u8],
) -> (u8, Vec<u8>) {
    let before = |end: u8| {
        let end = text.iter().position(|&b| b == end)?;
        Some(text[..end].trim_ascii().to_vec())
    };
    let starts_with = |word: &[u8]| {
        text.get(..word.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(word))
    };
    let is_view_state = header.eq_ignore_ascii_case(VIEW_STATE);
    let other = (OTHER, text.trim_ascii().to_vec());
    match record {
        Record::Format(_) => (FIELDS, Vec::new()),
        Record::Property(property) => (KEY, property.key.clone()),
        Record::Style(style) => (STYLE, style.name.clone()),
        Record::Line(_) => (LINE, Vec::new()),
        Record::Opaque(_) if is_view_state => before(b':').map_or(other, |key| (KEY, key)),
        Record::Opaque(_) if section == SectionKind::AegisubExtradata => {
            before(b',').map_or(other, |id| (EXTRADATA, id))
        }
        Record::Opaque(_)
            if is_attachments(section)
                && (starts_with(b"fontname:") || starts_with(b"filename:")) =>
        {
            (ATTACHMENT, text.trim_ascii().to_vec())
        }
        Record::Opaque(_) => other,
    }
}

fn counted(kind: u8, text: Vec<u8>, counts: &mut HashMap<(u8, Vec<u8>), usize>) -> RowName {
    let count = counts.entry((kind, text.clone())).or_default();
    *count += 1;
    RowName {
        kind,
        text,
        count: *count,
    }
}
