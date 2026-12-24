use hikari_document::{Selection, SubtitleDocument};
use hikari_subtitle::{DocumentTime, Line, LineId, Record, SharedLine};

pub(crate) const US_PER_MS: i64 = 1_000;

#[inline]
pub(crate) fn ms(value: i64) -> DocumentTime {
    DocumentTime::from_microseconds(value.max(0) * US_PER_MS)
}

#[inline]
pub(crate) fn ms_of(t: DocumentTime) -> i64 {
    t.microseconds() / US_PER_MS
}

#[inline]
pub(crate) fn zero_it(value: i64) -> i64 {
    value / 10 * 10
}

pub(crate) fn edit_line(doc: &mut SubtitleDocument, id: LineId, f: impl FnOnce(&mut Line)) -> bool {
    let Some(mut line) = doc.line(id).cloned() else {
        return false;
    };
    let inner = line.make_mut();
    f(inner);
    inner.edited = true;
    line.refresh_meta();
    doc.replace_line(line)
}

pub(crate) fn edit_line_versioned(
    doc: &mut SubtitleDocument,
    id: LineId,
    version: u64,
    f: impl FnOnce(&mut Line),
) -> bool {
    let Some(mut line) = doc.line(id).cloned() else {
        return false;
    };
    let inner = line.make_mut();
    f(inner);
    inner.edited = true;
    inner.change_version = version;
    line.refresh_meta();
    doc.replace_line(line)
}

pub(crate) fn edit_line_kept(
    doc: &mut SubtitleDocument,
    id: LineId,
    f: impl FnOnce(&mut Line),
) -> bool {
    let Some(mut line) = doc.line(id).cloned() else {
        return false;
    };
    let inner = line.make_mut();
    f(inner);
    inner.edited = true;
    line.refresh_meta();
    doc.replace_line(line)
}

pub(crate) fn mark_line_changed(doc: &mut SubtitleDocument, id: LineId, version: u64) -> bool {
    edit_line_versioned(doc, id, version, |_| {})
}

pub(crate) fn style_names(doc: &SubtitleDocument) -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    for section in doc.parts().sections.iter() {
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                names.push(style.name.clone());
            }
        }
    }
    names
}

pub(crate) fn select_only(id: LineId) -> Selection {
    Selection {
        active: Some(id),
        selected: [id].into_iter().collect(),
        anchor: Some(id),
        extent: None,
    }
}

pub(crate) fn select_all_ids(ids: &[LineId]) -> Selection {
    let first = ids.first().copied();
    Selection {
        active: first,
        selected: ids.iter().copied().collect(),
        anchor: first,
        extent: None,
    }
}

pub(crate) fn without_blocks(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        if text[i] == b'{' {
            let mut close = None;
            for (j, &b) in text.iter().enumerate().skip(i + 1) {
                if b == b'{' || b == b'}' {
                    close = Some((j, b));
                    break;
                }
            }
            if let Some((j, b'}')) = close {
                i = j + 1;
                continue;
            }
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

pub(crate) fn insert_shared_before(
    doc: &mut SubtitleDocument,
    before: LineId,
    line: Line,
) -> Option<LineId> {
    doc.insert_line_before(before, &SharedLine::new(line))
}

pub(crate) fn insert_shared_after(
    doc: &mut SubtitleDocument,
    after: LineId,
    line: Line,
) -> Option<LineId> {
    doc.insert_line_after(after, &SharedLine::new(line))
}

/// Inserts `line`, a copy or a part of the Line whose id it still has.
pub(crate) fn insert_copy_before(
    doc: &mut SubtitleDocument,
    before: LineId,
    line: Line,
) -> Option<LineId> {
    let of = line.id;
    let added = insert_shared_before(doc, before, line)?;
    doc.mark_copy(added, of);
    Some(added)
}

/// As [`insert_copy_before`], after `after`.
pub(crate) fn insert_copy_after(
    doc: &mut SubtitleDocument,
    after: LineId,
    line: Line,
) -> Option<LineId> {
    let of = line.id;
    let added = insert_shared_after(doc, after, line)?;
    doc.mark_copy(added, of);
    Some(added)
}

pub(crate) fn append_shared(doc: &mut SubtitleDocument, line: Line) -> Option<LineId> {
    doc.append_line(&SharedLine::new(line))
}
