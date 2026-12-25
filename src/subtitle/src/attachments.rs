use crate::line::{Line, LineFields};
use crate::parts::DocumentParts;
use crate::records::{Record, Section, SectionKind, SourceSpan};
use std::sync::Arc;

/// Maximum decoded size accepted for a single ASS `[Fonts]` or `[Graphics]` attachment (64 MiB).
pub const MAX_ASS_ATTACHMENT_BYTES: usize = 64 * 1024 * 1024;
const MAX_ENCODED_ATTACHMENT_BYTES: usize = MAX_ASS_ATTACHMENT_BYTES / 3 * 4 + 4;

/// Failure returned by [`try_decode_ass_attachment`] on malformed or oversized inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentDecodeError {
    InvalidLength,
    TooLarge {
        decoded_bytes: usize,
        max_bytes: usize,
    },
    AllocationFailed {
        requested_bytes: usize,
    },
}

fn try_reserve_attachment_buffer(len: usize) -> Result<Vec<u8>, AttachmentDecodeError> {
    let mut out = Vec::new();
    out.try_reserve_exact(len)
        .map_err(|_| AttachmentDecodeError::AllocationFailed {
            requested_bytes: len,
        })?;
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    Font,
    Graphic,
}

impl AttachmentKind {
    pub fn entry_prefix(self) -> &'static [u8] {
        match self {
            AttachmentKind::Font => b"fontname:",
            AttachmentKind::Graphic => b"filename:",
        }
    }

    pub fn of_section(kind: SectionKind) -> Option<Self> {
        match kind {
            SectionKind::Fonts => Some(AttachmentKind::Font),
            SectionKind::Graphics => Some(AttachmentKind::Graphic),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedFont {
    pub name: Vec<u8>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub kind: AttachmentKind,
    pub name: Vec<u8>,
    pub decoded_size: usize,
}

/// The sections with a Document's attached fonts, shared with that Document. Equal when an edit changed
/// none of them, which is known without reading them.
#[derive(Debug, Clone)]
pub struct AttachedFontSections<L: Clone = Line> {
    source: Arc<[u8]>,
    sections: Vec<Arc<Section<L>>>,
}

impl<L: Clone> AttachedFontSections<L> {
    pub fn of(document: &DocumentParts<L>) -> Option<Self> {
        let mut in_fonts = false;
        let sections: Vec<_> = document
            .sections
            .iter()
            .filter(|section| {
                in_fonts = match AttachmentKind::of_section(section.kind) {
                    Some(kind) => kind == AttachmentKind::Font,
                    None => in_fonts && section.continues_attachment(),
                };
                in_fonts
            })
            .map(Arc::clone)
            .collect();
        (!sections.is_empty()).then(|| Self {
            source: Arc::clone(&document.source),
            sections,
        })
    }
}

impl<L: Clone> PartialEq for AttachedFontSections<L> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
            && self.sections.len() == other.sections.len()
            && self
                .sections
                .iter()
                .zip(&other.sections)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

impl<L: Clone> Section<L> {
    /// An unknown, bracketed header of characters 33..=96 continues the attachment data before it, as libass reads
    /// uuencoded lines that start with '['.
    pub fn continues_attachment(&self) -> bool {
        self.kind == SectionKind::Unknown
            && self.header.first() == Some(&b'[')
            && self.header.iter().all(|&c| (33..=96).contains(&c))
    }
}

/// The uuencoding of an ASS attachment, in lines of 80 characters.
pub fn encode_ass_attachment(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = vec![Vec::new()];
    let mut put = |v: u8| {
        if lines.last().is_some_and(|line| line.len() == 80) {
            lines.push(Vec::new());
        }
        if let Some(line) = lines.last_mut() {
            line.push((v & 63) + 33);
        }
    };
    for (pos, chunk) in bytes.chunks(3).enumerate().map(|(i, chunk)| (i * 3, chunk)) {
        let mut src = [0u8; 3];
        src[..chunk.len()].copy_from_slice(chunk);
        let dst = [
            src[0] >> 2,
            ((src[0] & 3) << 4) | (src[1] >> 4),
            ((src[1] & 15) << 2) | (src[2] >> 6),
            src[2] & 63,
        ];
        let chars = (bytes.len() - pos + 1).min(4);
        for &d in &dst[..chars] {
            put(d);
        }
    }
    if lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

/// Fallibly decodes a uuencoded ASS attachment up to `max_decoded_bytes` without aborting on OOM.
pub fn try_decode_ass_attachment(
    text: &[u8],
    max_decoded_bytes: usize,
) -> Result<Vec<u8>, AttachmentDecodeError> {
    let size = text.len();
    if size % 4 == 1 {
        return Err(AttachmentDecodeError::InvalidLength);
    }
    let decoded_len = decoded_size(size);
    if decoded_len > max_decoded_bytes {
        return Err(AttachmentDecodeError::TooLarge {
            decoded_bytes: decoded_len,
            max_bytes: max_decoded_bytes,
        });
    }
    let mut out = try_reserve_attachment_buffer(decoded_len)?;
    let at = |i: usize| -> u8 { text[i].wrapping_sub(33) & 63 };
    let whole = size & !3;
    for i in (0..whole).step_by(4) {
        let a = at(i);
        let b = at(i + 1);
        let c = at(i + 2);
        let d = at(i + 3);
        out.push((a << 2) | (b >> 4));
        out.push(((b & 15) << 4) | (c >> 2));
        out.push(((c & 3) << 6) | d);
    }
    if size % 4 >= 2 {
        let a = at(whole);
        let b = at(whole + 1);
        out.push((a << 2) | (b >> 4));
        if size % 4 == 3 {
            out.push(((b & 15) << 4) | (at(whole + 2) >> 2));
        }
    }
    Ok(out)
}

pub fn decode_ass_attachment(text: &[u8]) -> Vec<u8> {
    try_decode_ass_attachment(text, MAX_ASS_ATTACHMENT_BYTES).unwrap_or_default()
}

pub fn attachment_name(kind: AttachmentKind, file_name: &[u8]) -> Vec<u8> {
    if kind != AttachmentKind::Font {
        return file_name.to_vec();
    }
    let Some(dot) = memchr::memrchr(b'.', file_name) else {
        let mut out = Vec::with_capacity(file_name.len() + 2);
        out.extend_from_slice(file_name);
        out.extend_from_slice(b"_0");
        return out;
    };
    let mut out = Vec::with_capacity(file_name.len() + 2);
    out.extend_from_slice(&file_name[..dot]);
    out.extend_from_slice(b"_0");
    out.extend_from_slice(&file_name[dot..]);
    out
}

fn read_be_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let slice = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub fn embedding_restricted(font: &[u8]) -> bool {
    const TTCF: u32 = u32::from_be_bytes(*b"ttcf");
    const OS2: u32 = u32::from_be_bytes(*b"OS/2");

    let base = if font.len() >= 16 && read_be_u32(font, 0) == Some(TTCF) {
        match read_be_u32(font, 12) {
            Some(off) => off as usize,
            None => return false,
        }
    } else {
        0
    };
    if base > font.len() || font.len() - base < 12 {
        return false;
    }
    let Some(tables) = read_be_u16(font, base + 4) else {
        return false;
    };
    for i in 0..usize::from(tables) {
        let Some(record) = base
            .checked_add(12)
            .and_then(|start| start.checked_add(i.checked_mul(16)?))
        else {
            return false;
        };
        if record.checked_add(16).is_none_or(|end| end > font.len()) {
            return false;
        }
        if read_be_u32(font, record) != Some(OS2) {
            continue;
        }
        let Some(table) = read_be_u32(font, record + 8).map(|v| v as usize) else {
            return false;
        };
        if table > font.len() || font.len() - table < 10 {
            return false;
        }
        let Some(fs_type) = read_be_u16(font, table + 8) else {
            return false;
        };
        return (fs_type & 0x0002) != 0 && (fs_type & 0x000C) == 0;
    }
    false
}

fn record_span<L: LineFields>(record: &Record<L>) -> SourceSpan {
    match record {
        Record::Line(line) => line.span(),
        Record::Style(r) => r.span,
        Record::Property(r) => r.span,
        Record::Format(r) => r.span,
        Record::Opaque(r) => r.span,
    }
}

fn record_text<'a, L: LineFields + Clone>(
    document: &'a DocumentParts<L>,
    record: &'a Record<L>,
) -> &'a [u8] {
    if let Record::Opaque(opaque) = record
        && let Some(inserted) = opaque.inserted.as_deref()
    {
        return inserted;
    }
    let span = record_span(record);
    let bytes = &document.source;
    span.offset
        .checked_add(span.length)
        .and_then(|end| bytes.get(span.offset..end))
        .unwrap_or(&[])
}

fn trim_attachment_line(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if !matches!(first, b' ' | b'\t' | b'\r' | b'\n') {
            break;
        }
        s = rest;
    }
    while let [rest @ .., last] = s {
        if !matches!(last, b' ' | b'\t' | b'\r' | b'\n') {
            break;
        }
        s = rest;
    }
    s
}

enum EmbeddedEvent<'a> {
    Line(AttachmentKind, &'a [u8]),
    End,
}

fn embedded_lines<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    graphics: bool,
    mut on_event: impl FnMut(EmbeddedEvent<'_>),
) {
    let mut current: Option<AttachmentKind> = None;
    for section in document.sections.iter() {
        let kind = AttachmentKind::of_section(section.kind);
        if let Some(kind) = kind.filter(|k| graphics || *k == AttachmentKind::Font) {
            if current.is_some() {
                on_event(EmbeddedEvent::End);
            }
            current = Some(kind);
        } else if let Some(in_kind) = current.filter(|_| section.continues_attachment()) {
            on_event(EmbeddedEvent::Line(in_kind, &section.header));
        } else {
            if current.is_some() {
                on_event(EmbeddedEvent::End);
            }
            current = None;
            continue;
        }
        if let Some(in_kind) = current {
            for record in section.records.iter() {
                on_event(EmbeddedEvent::Line(in_kind, record_text(document, record)));
            }
        }
    }
    if current.is_some() {
        on_event(EmbeddedEvent::End);
    }
}

fn append_bounded_encoded(data: &mut Vec<u8>, line: &[u8], overflowed: &mut bool) {
    if *overflowed {
        return;
    }
    let Some(next_len) = data.len().checked_add(line.len()) else {
        *overflowed = true;
        data.clear();
        return;
    };
    if next_len > MAX_ENCODED_ATTACHMENT_BYTES || data.try_reserve(line.len()).is_err() {
        *overflowed = true;
        data.clear();
        return;
    }
    data.extend_from_slice(line);
}

fn each_attachment<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    mut on_entry: impl FnMut(AttachmentKind, &[u8], &[u8]),
) {
    let mut kind: Option<AttachmentKind> = None;
    let mut name: Vec<u8> = Vec::new();
    let mut data: Vec<u8> = Vec::new();
    let mut overflowed = false;
    let mut finish = |kind: &mut Option<AttachmentKind>,
                      name: &mut Vec<u8>,
                      data: &mut Vec<u8>,
                      overflowed: &mut bool| {
        if let Some(k) = kind.take()
            && !*overflowed
        {
            on_entry(k, name, data);
        }
        name.clear();
        data.clear();
        *overflowed = false;
    };
    embedded_lines(document, true, |event| match event {
        EmbeddedEvent::Line(in_kind, text) => {
            let line = trim_attachment_line(text);
            if line.is_empty() {
                return;
            }
            let prefix = in_kind.entry_prefix();
            if let Some(rest) = line.strip_prefix(prefix) {
                finish(&mut kind, &mut name, &mut data, &mut overflowed);
                kind = Some(in_kind);
                name.extend_from_slice(trim_attachment_line(rest));
            } else if kind.is_some() {
                append_bounded_encoded(&mut data, line, &mut overflowed);
            }
        }
        EmbeddedEvent::End => finish(&mut kind, &mut name, &mut data, &mut overflowed),
    });
}

fn decoded_size(encoded: usize) -> usize {
    if encoded % 4 == 1 {
        0
    } else {
        encoded / 4 * 3 + if encoded % 4 >= 2 { encoded % 4 - 1 } else { 0 }
    }
}

pub fn attached_fonts<L: LineFields + Clone>(document: &DocumentParts<L>) -> Vec<AttachedFont> {
    let mut fonts = Vec::new();
    let mut in_font = false;
    let mut overflowed = false;
    let mut name = Vec::new();
    let mut data = Vec::new();
    let mut finish =
        |in_font: &mut bool, overflowed: &mut bool, name: &mut Vec<u8>, data: &mut Vec<u8>| {
            if *in_font && !*overflowed {
                let bytes = decode_ass_attachment(data);
                if !bytes.is_empty() {
                    fonts.push(AttachedFont {
                        name: std::mem::take(name),
                        bytes,
                    });
                }
            }
            *in_font = false;
            *overflowed = false;
            name.clear();
            data.clear();
        };
    embedded_lines(document, false, |event| match event {
        EmbeddedEvent::Line(_, text) => {
            let line = trim_attachment_line(text);
            if line.is_empty() {
                return;
            }
            if let Some(rest) = line.strip_prefix(b"fontname:") {
                finish(&mut in_font, &mut overflowed, &mut name, &mut data);
                in_font = true;
                name.extend_from_slice(trim_attachment_line(rest));
            } else if in_font {
                append_bounded_encoded(&mut data, line, &mut overflowed);
            }
        }
        EmbeddedEvent::End => finish(&mut in_font, &mut overflowed, &mut name, &mut data),
    });
    fonts
}

pub fn attachments<L: LineFields + Clone>(document: &DocumentParts<L>) -> Vec<AttachmentInfo> {
    let mut out = Vec::new();
    each_attachment(document, |kind, name, data| {
        out.push(AttachmentInfo {
            kind,
            name: name.to_vec(),
            decoded_size: decoded_size(data.len()),
        });
    });
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedFile {
    pub kind: AttachmentKind,
    pub name: Vec<u8>,
    pub bytes: Vec<u8>,
}

/// Every attachment, decoded, in document order.
pub fn attached_files<L: LineFields + Clone>(document: &DocumentParts<L>) -> Vec<AttachedFile> {
    let mut out = Vec::new();
    each_attachment(document, |kind, name, data| {
        out.push(AttachedFile {
            kind,
            name: name.to_vec(),
            bytes: decode_ass_attachment(data),
        });
    });
    out
}

pub fn attachment_bytes<L: LineFields + Clone>(
    document: &DocumentParts<L>,
    index: usize,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut at = 0usize;
    each_attachment(document, |_, _, data| {
        if at == index {
            bytes = decode_ass_attachment(data);
        }
        at += 1;
    });
    bytes
}

/// Whether Windows reads a file name as a device, such as `CON` or `com1.ttf`.
pub fn names_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|number| {
        let mut digits = number.chars();
        matches!(
            (digits.next(), digits.next()),
            (Some('0'..='9' | '¹' | '²' | '³'), None)
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_decode_ass_attachment_rejects_malformed_oversized_and_unallocatable_inputs() {
        assert_eq!(
            try_decode_ass_attachment(b"!!!!!", MAX_ASS_ATTACHMENT_BYTES),
            Err(AttachmentDecodeError::InvalidLength)
        );

        let payload = b"hello world";
        let encoded: Vec<u8> = encode_ass_attachment(payload)
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(
            try_decode_ass_attachment(&encoded, payload.len()),
            Ok(payload.to_vec())
        );
        assert_eq!(
            try_decode_ass_attachment(&encoded, payload.len() - 1),
            Err(AttachmentDecodeError::TooLarge {
                decoded_bytes: payload.len(),
                max_bytes: payload.len() - 1,
            })
        );

        assert_eq!(
            try_reserve_attachment_buffer(usize::MAX / 2),
            Err(AttachmentDecodeError::AllocationFailed {
                requested_bytes: usize::MAX / 2,
            })
        );
    }
}
