use crate::attachments::{AttachmentKind, encode_ass_attachment};
use crate::chunked::{ChunkSet, Chunked};
use crate::fxhash::{FxBuildHasher, FxHashMap, FxHashSet};
use crate::line::{Line, LineFields, LineId, SharedLine, same_line};
use crate::native::NativeSource;
use crate::parts::DocumentParts;
use crate::records::{
    OpaqueRecord, PropertyRecord, Record, Section, SectionKind, SourceSpan, StyleRecord,
    SubtitleFormat,
};
use crate::time::FrameRate;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A Line payload the Document can place. Field changes are the caller's; the Document stamps where a new Line goes
/// and marks a changed one as edited.
pub trait LinePayload: LineFields + Clone {
    /// This Line as newly inserted with `id` at byte `offset`: no source bytes, regenerated on save, no TLMode
    /// original span.
    fn inserted_as(&self, id: LineId, offset: usize) -> Self;
    /// This Line marked as edited: a save writes its fields instead of copying its source bytes.
    fn into_edited(self) -> Self;
    /// About how many heap bytes this payload holds, for the undo budget.
    fn heap_bytes(&self) -> usize;
}

impl LinePayload for Line {
    fn inserted_as(&self, id: LineId, offset: usize) -> Self {
        let mut line = self.clone();
        line.id = id;
        line.inserted = true;
        line.edited = true;
        line.set_original_span(None);
        line.span = SourceSpan {
            offset,
            length: 0,
            terminator_length: 0,
        };
        line
    }

    fn into_edited(self) -> Self {
        Line {
            edited: true,
            ..self
        }
    }

    fn heap_bytes(&self) -> usize {
        let lexemes = self.layer.lexeme.heap_bytes()
            + self.start.lexeme.heap_bytes()
            + self.end.lexeme.heap_bytes()
            + self.margin_left.lexeme.heap_bytes()
            + self.margin_right.lexeme.heap_bytes()
            + self.margin_vertical.lexeme.heap_bytes();
        let texts = self.style.heap_bytes()
            + self.actor.capacity()
            + self.effect.capacity()
            + self.text.capacity();
        let rare = self.rare().map_or(0, crate::line::LineRare::heap_bytes);
        std::mem::size_of::<Line>() + lexemes + texts + rare
    }
}

impl LinePayload for Box<Line> {
    fn inserted_as(&self, id: LineId, offset: usize) -> Self {
        Box::new(Line::inserted_as(self, id, offset))
    }

    fn into_edited(mut self) -> Self {
        self.edited = true;
        self
    }

    fn heap_bytes(&self) -> usize {
        Line::heap_bytes(self)
    }
}

impl LinePayload for Arc<Line> {
    fn inserted_as(&self, id: LineId, offset: usize) -> Self {
        Arc::new(Line::inserted_as(self, id, offset))
    }

    fn into_edited(mut self) -> Self {
        Arc::make_mut(&mut self).edited = true;
        self
    }

    fn heap_bytes(&self) -> usize {
        Line::heap_bytes(self)
    }
}

impl LinePayload for SharedLine {
    fn inserted_as(&self, id: LineId, offset: usize) -> Self {
        SharedLine::new(Line::inserted_as(self, id, offset))
    }

    fn into_edited(mut self) -> Self {
        self.make_mut().edited = true;
        self.refresh_meta();
        self
    }

    fn heap_bytes(&self) -> usize {
        Line::heap_bytes(self)
    }
}

fn edited_since<L: LinePayload>(old: &L, new: L) -> L {
    if new.view().edited || same_line(old, &new) {
        new
    } else {
        new.into_edited()
    }
}

/// The Lines a run of mutations added, removed or changed, and whether any Line moved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Touched {
    pub lines: BTreeSet<LineId>,
    pub reordered: bool,
    /// Each Line added as a copy or a part of another, with that other Line.
    pub copies: Vec<(LineId, LineId)>,
    /// Each Line that was joined to another and removed, with that other Line.
    pub joins: Vec<(LineId, LineId)>,
}

/// An entry of [`Document::arrange_lines`]: an existing Line by id, or a new one.
#[derive(Debug, Clone)]
pub enum Arranged<L> {
    Keep(LineId),
    New(L),
}

/// One slot of [`Document::rearrange_styles`]: `from` keeps that Style (document order), `fields` replaces its
/// fields; without `from` the slot is a new Style.
#[derive(Debug, Clone, Default)]
pub struct StyleSlot {
    pub from: Option<usize>,
    pub fields: Option<Vec<Vec<u8>>>,
}

/// One slot of [`Document::rearrange_script_info`], as [`StyleSlot`] for Script Info properties.
#[derive(Debug, Clone, Default)]
pub struct PropertySlot {
    pub from: Option<usize>,
    pub property: Option<(Vec<u8>, Vec<u8>)>,
}

#[derive(Debug, Clone, Copy)]
struct Place {
    section: usize,
    record: usize,
    row: usize,
}

type Index = FxHashMap<LineId, Place>;

enum NonLineRecords<L: Clone> {
    Whole(Arc<Section<L>>),
    Filtered(Vec<(usize, Record<L>)>),
}

/// The subtitle Document. A clone shares its records and the Line payloads with the original, so an undo step costs
/// the records it changes, not a copy of the script.
pub struct Document<L: Clone = Line> {
    parts: DocumentParts<L>,
    index: OnceCell<Arc<Index>>,
    non_lines: OnceCell<Arc<Vec<NonLineRecords<L>>>>,
    touched: Touched,
}

impl<L: Clone> Clone for Document<L> {
    fn clone(&self) -> Self {
        Self {
            parts: self.parts.clone(),
            index: self.index.clone(),
            non_lines: self.non_lines.clone(),
            touched: Touched::default(),
        }
    }
}

fn span_end(span: &SourceSpan) -> usize {
    span.full_end()
}

fn header_end<L: Clone>(section: &Section<L>) -> usize {
    section.header_span.as_ref().map_or(0, span_end)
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

fn end_of_record<L: LineFields + Clone>(section: &Section<L>, count: usize) -> usize {
    section
        .records
        .iter()
        .take(count)
        .map(|r| span_end(&record_span(r)))
        .fold(header_end(section), usize::max)
}

fn end_of_section<L: LineFields + Clone>(section: &Section<L>) -> usize {
    end_of_record(section, section.records.len())
}

fn embedded_data<L: Clone>(sections: &[Arc<Section<L>>]) -> Vec<bool> {
    let mut inside = false;
    sections
        .iter()
        .map(|section| {
            match section.kind {
                SectionKind::Fonts | SectionKind::Graphics => inside = true,
                SectionKind::ScriptInfo
                | SectionKind::Styles
                | SectionKind::SsaStyles
                | SectionKind::Events => {
                    inside = false;
                }
                _ => {}
            }
            inside
        })
        .collect()
}

fn is_project_garbage<L: Clone>(section: &Section<L>) -> bool {
    section.kind == SectionKind::Unknown
        && section
            .header
            .eq_ignore_ascii_case(b"[aegisub project garbage]")
}

fn trim(s: &[u8]) -> &[u8] {
    let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c);
    let start = s.iter().position(|c| !space(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !space(c)).map_or(start, |i| i + 1);
    &s[start..end.max(start)]
}

fn new_section<L: Clone>(kind: SectionKind, header: &[u8]) -> Section<L> {
    Section {
        kind,
        header: header.to_vec(),
        header_span: None,
        records: Chunked::default(),
    }
}

fn last_index_where<T>(items: &Chunked<T>, accept: impl Fn(&T) -> bool) -> usize {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| accept(item))
        .map(|(i, _)| i + 1)
        .last()
        .unwrap_or(0)
}

fn added_property(key: &[u8], value: Vec<u8>, offset: usize) -> PropertyRecord {
    PropertyRecord {
        key: key.to_vec(),
        value,
        span: SourceSpan {
            offset,
            length: 0,
            terminator_length: 0,
        },
        edited: true,
        inserted: true,
    }
}

impl<L: LinePayload> Document<L> {
    pub fn new(parts: DocumentParts<L>) -> Self {
        Self {
            parts,
            index: OnceCell::new(),
            non_lines: OnceCell::new(),
            touched: Touched::default(),
        }
    }

    pub fn parts(&self) -> &DocumentParts<L> {
        &self.parts
    }

    /// Whether the file format saves each Line's details, as `.hss` does and `.ass` can't.
    pub fn keeps_line_details(&self) -> bool {
        self.parts.native.is_some()
    }

    /// The next new Line gets the id `next` or a later one.
    pub(crate) fn reserve_line_ids(&mut self, next: u64) {
        self.parts.next_line_id = self.parts.next_line_id.max(next);
    }

    /// For builders: a section after the last one.
    pub fn push_section(&mut self, section: Section<L>) {
        self.parts.sections.push(section);
        self.moved();
    }

    /// For builders: a record at the end of the last section, which a preamble starts when there is none.
    pub fn push_record(&mut self, record: Record<L>) {
        if self.parts.sections.is_empty() {
            self.parts.sections.push(Section::default());
        }
        if let Some(section) = self.parts.sections.last_mut() {
            section.records.push(record);
        }
        self.moved();
    }

    pub fn push_extradata(&mut self, entry: crate::records::ExtradataEntry) {
        self.parts.extradata.push(entry);
    }

    pub fn set_format(&mut self, format: SubtitleFormat) {
        self.parts.format = format;
    }

    pub fn set_native(&mut self, native: Option<NativeSource>) {
        self.parts.native = native;
    }

    /// Only the rate: callers re-time the Lines authored in frames.
    pub fn set_frame_rate(&mut self, rate: Option<FrameRate>) {
        self.parts.frame_rate = rate;
    }

    /// Payload, record and section-list bytes `self` holds that `before` doesn't share, for the undo budget.
    pub fn bytes_not_shared_with(&self, before: &Self, touched: &BTreeSet<LineId>) -> usize {
        let payloads = touched
            .iter()
            .filter_map(|id| self.line(*id))
            .map(LinePayload::heap_bytes)
            .sum::<usize>();
        if self.parts.sections.len() == before.parts.sections.len() {
            let mut records = 0usize;
            let mut unshared_sections = 0usize;
            let mut pairwise_ok = true;
            for (after_sec, before_sec) in
                self.parts.sections.iter().zip(before.parts.sections.iter())
            {
                if Arc::ptr_eq(after_sec, before_sec) {
                    continue;
                }
                let Some(diff) = after_sec
                    .records
                    .items_differing_pairwise(&before_sec.records)
                else {
                    pairwise_ok = false;
                    break;
                };
                records += diff * std::mem::size_of::<Record<L>>();
                unshared_sections += std::mem::size_of::<Section<L>>()
                    + after_sec.header.capacity()
                    + after_sec.records.chunk_count() * std::mem::size_of::<usize>();
            }
            if pairwise_ok {
                let sections =
                    self.parts.sections.len() * std::mem::size_of::<usize>() + unshared_sections;
                return records + sections + payloads;
            }
        }
        let shared = ChunkSet::of(before.parts.sections.iter().map(|s| &s.records));
        let records = self
            .parts
            .sections
            .iter()
            .map(|section| section.records.items_outside(&shared))
            .sum::<usize>()
            * std::mem::size_of::<Record<L>>();
        let shared_sections: FxHashSet<usize> = before
            .parts
            .sections
            .iter()
            .map(|section| Arc::as_ptr(section).addr())
            .collect();
        let sections = self.parts.sections.len() * std::mem::size_of::<usize>()
            + self
                .parts
                .sections
                .iter()
                .filter(|section| !shared_sections.contains(&Arc::as_ptr(section).addr()))
                .map(|section| {
                    std::mem::size_of::<Section<L>>()
                        + section.header.capacity()
                        + section.records.chunk_count() * std::mem::size_of::<usize>()
                })
                .sum::<usize>();
        records + sections + payloads
    }

    /// The Lines [`Self::take_touched`] would return, left in place.
    pub fn touched(&self) -> &BTreeSet<LineId> {
        &self.touched.lines
    }

    /// Whether Lines moved since the last [`take_touched`](Self::take_touched), or since this copy was made.
    pub fn reordered(&self) -> bool {
        self.touched.reordered
    }

    /// The new Lines given to [`mark_copy`](Self::mark_copy) since the last [`take_touched`](Self::take_touched), each
    /// with the Line it is a copy of.
    pub fn copies(&self) -> &[(LineId, LineId)] {
        &self.touched.copies
    }

    /// Says that the new Line `copy` is a copy or a part of `of`, so a [`NativeFormat`](crate::NativeFormat) can give
    /// it what the format holds for `of`.
    pub fn mark_copy(&mut self, copy: LineId, of: LineId) {
        self.touched.copies.push((copy, of));
    }

    /// The Lines given to [`mark_join`](Self::mark_join) since the last [`take_touched`](Self::take_touched), each with
    /// the Line it was joined to.
    pub fn joins(&self) -> &[(LineId, LineId)] {
        &self.touched.joins
    }

    /// Says that `gone`, a Line that this edit removes, was joined to `kept`, so a
    /// [`NativeFormat`](crate::NativeFormat) can give `kept` what the format holds for `gone`.
    pub fn mark_join(&mut self, gone: LineId, kept: LineId) {
        self.touched.joins.push((gone, kept));
    }

    /// The Lines added, removed, changed or moved since the last call, or since this copy was made.
    pub fn take_touched(&mut self) -> Touched {
        std::mem::take(&mut self.touched)
    }

    pub fn lines(&self) -> impl Iterator<Item = &L> {
        self.parts.lines()
    }

    fn index(&self) -> &Index {
        self.index.get_or_init(|| {
            let estimate: usize = self
                .parts
                .sections
                .iter()
                .filter(|s| s.kind == SectionKind::Events)
                .map(|s| s.records.len())
                .sum();
            let mut index = Index::with_capacity_and_hasher(estimate, FxBuildHasher);
            for (section, records) in self.parts.sections.iter().enumerate() {
                for (record, item) in records.records.iter().enumerate() {
                    if let Record::Line(line) = item {
                        let row = index.len();
                        index.insert(
                            line.id(),
                            Place {
                                section,
                                record,
                                row,
                            },
                        );
                    }
                }
            }
            Arc::new(index)
        })
    }

    fn moved(&mut self) {
        self.index = OnceCell::new();
        self.non_lines = OnceCell::new();
    }

    fn headers_changed(&mut self) {
        self.non_lines = OnceCell::new();
    }

    fn non_lines(&self) -> &[NonLineRecords<L>] {
        self.non_lines.get_or_init(|| {
            let sections = self
                .parts
                .sections
                .iter()
                .map(|section| {
                    let mut filtered: Option<Vec<(usize, Record<L>)>> = None;
                    for (idx, record) in section.records.iter().enumerate() {
                        match record {
                            Record::Line(_) => {
                                if filtered.is_none() {
                                    let kept = section
                                        .records
                                        .iter()
                                        .take(idx)
                                        .enumerate()
                                        .map(|(i, r)| (i, r.clone()))
                                        .collect();
                                    filtered = Some(kept);
                                }
                            }
                            other => {
                                if let Some(kept) = &mut filtered {
                                    kept.push((idx, other.clone()));
                                }
                            }
                        }
                    }
                    match filtered {
                        Some(kept) => NonLineRecords::Filtered(kept),
                        None => NonLineRecords::Whole(Arc::clone(section)),
                    }
                })
                .collect();
            Arc::new(sections)
        })
    }

    /// This Document with every Line except `id` removed, sharing non-Line sections and source bytes.
    pub fn only_line(&self, id: LineId) -> Self {
        let place = self.position(id);
        let target = place.and_then(|(s, r)| self.parts.sections[s].records.get(r).cloned());
        let skeleton = self.non_lines();
        let sections = self
            .parts
            .sections
            .iter()
            .zip(skeleton.iter())
            .enumerate()
            .map(|(s, (section, non_lines))| match non_lines {
                NonLineRecords::Whole(whole) => Arc::clone(whole),
                NonLineRecords::Filtered(items) => {
                    let records = match (place, &target) {
                        (Some((ts, tr)), Some(line_record)) if ts == s => {
                            let at = items.partition_point(|(idx, _)| *idx < tr);
                            let mut kept = Vec::with_capacity(items.len() + 1);
                            kept.extend(items[..at].iter().map(|(_, r)| r.clone()));
                            kept.push(line_record.clone());
                            kept.extend(items[at..].iter().map(|(_, r)| r.clone()));
                            Chunked::from(kept)
                        }
                        _ => {
                            Chunked::from(items.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>())
                        }
                    };
                    Arc::new(Section {
                        kind: section.kind,
                        header: section.header.clone(),
                        header_span: section.header_span,
                        records,
                    })
                }
            })
            .collect();
        Self::new(DocumentParts {
            source: Arc::clone(&self.parts.source),
            encoding: self.parts.encoding,
            format: self.parts.format,
            sections,
            extradata: self.parts.extradata.clone(),
            next_line_id: self.parts.next_line_id,
            frame_rate: self.parts.frame_rate,
            native: self.parts.native.clone(),
        })
    }

    fn position(&self, id: LineId) -> Option<(usize, usize)> {
        self.index()
            .get(&id)
            .map(|place| (place.section, place.record))
    }

    pub fn line(&self, id: LineId) -> Option<&L> {
        let (s, r) = self.position(id)?;
        match self.parts.sections[s].records.get(r)? {
            Record::Line(line) => Some(line),
            _ => None,
        }
    }

    /// The Line's 0-based place among all Lines.
    pub fn row(&self, id: LineId) -> Option<usize> {
        self.index().get(&id).map(|place| place.row)
    }

    /// Puts `line` in the place of the Line with its id, marked as edited if any saved field differs.
    pub fn replace_line(&mut self, line: L) -> bool {
        let Some(old) = self.line(line.id()) else {
            return false;
        };
        let line = edited_since(old, line);
        self.restore_line(line)
    }

    /// Puts `line` in the place of the Line with its id, its marks as they are: for a payload that still stands for its
    /// source bytes, such as an earlier state of the Line.
    pub fn restore_line(&mut self, line: L) -> bool {
        let id = line.id();
        let Some((s, r)) = self.position(id) else {
            return false;
        };
        self.parts.sections[s].records.set(r, Record::Line(line));
        self.touched.lines.insert(id);
        true
    }

    /// Calls `change` on each Line; every Line it returns a new payload for is replaced as by [`Self::replace_line`].
    pub fn update_lines(&mut self, mut change: impl FnMut(&L) -> Option<L>) -> usize {
        self.restore_lines(|line| change(line).map(|new| edited_since(line, new)))
    }

    /// Calls `change` on each Line; every Line it returns a new payload for is put back as by [`Self::restore_line`].
    pub fn restore_lines(&mut self, mut change: impl FnMut(&L) -> Option<L>) -> usize {
        let mut changed = 0;
        let touched = &mut self.touched.lines;
        for s in 0..self.parts.sections.len() {
            changed += self.parts.sections.update_records(s, |records| {
                records.update(|record| match record {
                    Record::Line(line) => change(line).map(|new| {
                        touched.insert(new.id());
                        Record::Line(new)
                    }),
                    _ => None,
                })
            });
        }
        changed
    }

    fn take_line_id(&mut self) -> LineId {
        let id = LineId(self.parts.next_line_id);
        self.parts.next_line_id += 1;
        id
    }

    fn insert_at(&mut self, s: usize, r: usize, line: &L, offset: usize) -> LineId {
        let id = self.place_new_line(s, r, line, offset);
        self.moved();
        id
    }

    fn insert_all_at(&mut self, s: usize, r: usize, lines: &[L], offset: usize) -> Vec<LineId> {
        let ids = lines
            .iter()
            .enumerate()
            .map(|(i, line)| self.place_new_line(s, r + i, line, offset))
            .collect();
        self.moved();
        ids
    }

    fn place_new_line(&mut self, s: usize, r: usize, line: &L, offset: usize) -> LineId {
        let id = self.take_line_id();
        self.parts.sections[s]
            .records
            .insert(r, Record::Line(line.inserted_as(id, offset)));
        self.touched.lines.insert(id);
        id
    }

    pub fn insert_line_after(&mut self, after: LineId, line: &L) -> Option<LineId> {
        let (s, r) = self.position(after)?;
        let offset = span_end(&self.line(after)?.span());
        Some(self.insert_at(s, r + 1, line, offset))
    }

    pub fn insert_line_before(&mut self, before: LineId, line: &L) -> Option<LineId> {
        let (s, r) = self.position(before)?;
        let offset = self.line(before)?.span().offset;
        Some(self.insert_at(s, r, line, offset))
    }

    /// Like [`Self::insert_line_before`] for each of `lines` in order, but looks the place up once. False when
    /// `before` is unknown.
    pub fn insert_lines_before(&mut self, before: LineId, lines: &[L]) -> bool {
        let Some((s, r)) = self.position(before) else {
            return false;
        };
        let Some(offset) = self.line(before).map(|line| line.span().offset) else {
            return false;
        };
        self.insert_all_at(s, r, lines, offset);
        true
    }

    fn last_events(&self) -> Option<usize> {
        self.parts
            .sections
            .iter()
            .rposition(|section| section.kind == SectionKind::Events)
    }

    /// At the end of the last Events section; `None` without one.
    pub fn append_line(&mut self, line: &L) -> Option<LineId> {
        let s = self.last_events()?;
        let section = &self.parts.sections[s];
        let (offset, r) = (end_of_section(section), section.records.len());
        Some(self.insert_at(s, r, line, offset))
    }

    pub fn put_back_line(&mut self, before: Option<LineId>, line: &L) -> bool {
        let id = line.id();
        if self.position(id).is_some() {
            return false;
        }
        let place = match before {
            Some(before) => self
                .position(before)
                .zip(self.line(before).map(|next| next.span().offset)),
            None => self.last_events().map(|s| {
                let section = &self.parts.sections[s];
                ((s, section.records.len()), end_of_section(section))
            }),
        };
        let Some(((s, r), offset)) = place else {
            return false;
        };
        self.reserve_line_ids(id.0 + 1);
        self.parts.sections[s]
            .records
            .insert(r, Record::Line(line.inserted_as(id, offset)));
        self.touched.lines.insert(id);
        self.moved();
        true
    }

    /// Like [`Self::append_line`] for each of `lines` in order, but looks the end up once. `None` without an Events
    /// section.
    pub fn append_lines(&mut self, lines: &[L]) -> Option<Vec<LineId>> {
        let s = self.last_events()?;
        let section = &self.parts.sections[s];
        let (offset, r) = (end_of_section(section), section.records.len());
        Some(self.insert_all_at(s, r, lines, offset))
    }

    pub fn remove_line(&mut self, id: LineId) -> bool {
        let Some((s, r)) = self.position(id) else {
            return false;
        };
        self.parts.sections[s].records.remove(r);
        self.touched.lines.insert(id);
        self.moved();
        true
    }

    pub fn remove_lines_if(&mut self, mut remove: impl FnMut(&L) -> bool) -> usize {
        let mut removed = 0;
        let touched = &mut self.touched.lines;
        for s in 0..self.parts.sections.len() {
            removed += self.parts.sections.update_records(s, |records| {
                records.retain(|record| match record {
                    Record::Line(line) if remove(line) => {
                        touched.insert(line.id());
                        false
                    }
                    _ => true,
                })
            });
        }
        if removed > 0 {
            self.moved();
        }
        removed
    }

    /// Keeps the Line's id and bytes. Before `before`, or at the end of the last Events section without one.
    pub fn move_line(&mut self, id: LineId, before: Option<LineId>) -> bool {
        if before == Some(id)
            || self.position(id).is_none()
            || before.is_some_and(|b| self.position(b).is_none())
            || (before.is_none() && self.last_events().is_none())
        {
            return false;
        }
        let Some((s, r)) = self.position(id) else {
            return false;
        };
        let Some(moving) = self.parts.sections[s].records.remove(r) else {
            return false;
        };
        self.moved();
        let (s, r) = match before {
            Some(before) => match self.position(before) {
                Some(at) => at,
                None => return false,
            },
            None => match self.last_events() {
                Some(s) => (s, self.parts.sections[s].records.len()),
                None => return false,
            },
        };
        self.parts.sections[s].records.insert(r, moving);
        self.touched.lines.insert(id);
        self.touched.reordered = true;
        self.moved();
        true
    }

    /// The Lines become `order`. Placed one at a time from the front: a Line already next stays, another moves before
    /// the Line now next, a new one goes right after the one before it (or before the first Line, or at the end of the
    /// last Events section when there is none). False, changing nothing, unless every Line is listed once.
    pub fn arrange_lines(&mut self, order: Vec<Arranged<L>>) -> bool {
        const NONE: usize = usize::MAX;
        struct Node<L> {
            origin: Option<(usize, usize)>,
            new_line: Option<L>,
            line: bool,
            end_of: Option<usize>,
            prev: usize,
            next: usize,
        }
        let sections = &self.parts.sections;
        let mut nodes: Vec<Node<L>> = vec![Node {
            origin: None,
            new_line: None,
            line: false,
            end_of: None,
            prev: NONE,
            next: NONE,
        }];
        let push_linked = |nodes: &mut Vec<Node<L>>, mut node: Node<L>| {
            node.prev = nodes.len() - 1;
            let n = nodes.len();
            if let Some(last) = nodes.last_mut() {
                last.next = n;
            }
            nodes.push(node);
        };
        let mut node_of_line: BTreeMap<LineId, usize> = BTreeMap::new();
        let mut end_node = vec![0; sections.len()];
        for (s, section) in sections.iter().enumerate() {
            for (r, record) in section.records.iter().enumerate() {
                let line = matches!(record, Record::Line(_));
                if let Record::Line(l) = record {
                    node_of_line.entry(l.id()).or_insert(nodes.len());
                }
                push_linked(
                    &mut nodes,
                    Node {
                        origin: Some((s, r)),
                        new_line: None,
                        line,
                        end_of: None,
                        prev: 0,
                        next: NONE,
                    },
                );
            }
            end_node[s] = nodes.len();
            push_linked(
                &mut nodes,
                Node {
                    origin: None,
                    new_line: None,
                    line: false,
                    end_of: Some(s),
                    prev: 0,
                    next: NONE,
                },
            );
        }
        let last_events = self.last_events();

        let mut listed = BTreeSet::new();
        let mut adds = false;
        for entry in &order {
            match entry {
                Arranged::Keep(id) => {
                    if !node_of_line.contains_key(id) || !listed.insert(*id) {
                        return false;
                    }
                }
                Arranged::New(_) => adds = true,
            }
        }
        if listed.len() != node_of_line.len()
            || (adds && node_of_line.is_empty() && last_events.is_none())
        {
            return false;
        }

        fn unlink<L>(nodes: &mut [Node<L>], n: usize) {
            let (prev, next) = (nodes[n].prev, nodes[n].next);
            nodes[prev].next = next;
            if next != usize::MAX {
                nodes[next].prev = prev;
            }
        }
        fn link_before<L>(nodes: &mut [Node<L>], n: usize, at: usize) {
            let prev = nodes[at].prev;
            nodes[n].prev = prev;
            nodes[n].next = at;
            nodes[prev].next = n;
            nodes[at].prev = n;
        }
        fn link_after<L>(nodes: &mut [Node<L>], n: usize, at: usize) {
            let next = nodes[at].next;
            nodes[n].prev = at;
            nodes[n].next = next;
            if next != usize::MAX {
                nodes[next].prev = n;
            }
            nodes[at].next = n;
        }
        fn next_line<L>(nodes: &[Node<L>], mut n: usize) -> usize {
            n = nodes[n].next;
            while n != usize::MAX && !nodes[n].line {
                n = nodes[n].next;
            }
            n
        }
        let span_of = |nodes: &[Node<L>], n: usize| -> SourceSpan {
            match (&nodes[n].new_line, nodes[n].origin) {
                (Some(line), _) => line.span(),
                (None, Some((s, r))) => sections[s]
                    .records
                    .get(r)
                    .map(record_span)
                    .unwrap_or_default(),
                (None, None) => SourceSpan::default(),
            }
        };

        let mut touched = BTreeSet::new();
        let mut next_id = self.parts.next_line_id;
        let mut previous = NONE;
        let mut up_next = next_line(&nodes, 0);
        for entry in order {
            match entry {
                Arranged::Keep(id) => {
                    let n = node_of_line[&id];
                    if n == up_next {
                        up_next = next_line(&nodes, n);
                    } else {
                        unlink(&mut nodes, n);
                        link_before(&mut nodes, n, up_next);
                        touched.insert(id);
                    }
                    previous = n;
                }
                Arranged::New(line) => {
                    let offset = if previous != NONE {
                        span_end(&span_of(&nodes, previous))
                    } else if up_next != NONE {
                        span_of(&nodes, up_next).offset
                    } else {
                        last_events.map_or(0, |s| end_of_section(&sections[s]))
                    };
                    let id = LineId(next_id);
                    next_id += 1;
                    touched.insert(id);
                    let n = nodes.len();
                    nodes.push(Node {
                        origin: None,
                        new_line: Some(line.inserted_as(id, offset)),
                        line: true,
                        end_of: None,
                        prev: NONE,
                        next: NONE,
                    });
                    if previous != NONE {
                        link_after(&mut nodes, n, previous);
                    } else if up_next != NONE {
                        link_before(&mut nodes, n, up_next);
                    } else if let Some(s) = last_events {
                        link_before(&mut nodes, n, end_node[s]);
                    }
                    previous = n;
                }
            }
        }

        let mut arranged: Vec<Vec<Record<L>>> = (0..sections.len()).map(|_| Vec::new()).collect();
        let mut unchanged = vec![true; sections.len()];
        let mut section = 0;
        let mut n = nodes[0].next;
        while n != NONE {
            let node = &mut nodes[n];
            if let Some(s) = node.end_of {
                section = s + 1;
            } else if let Some(line) = node.new_line.take() {
                unchanged[section] = false;
                arranged[section].push(Record::Line(line));
            } else if let Some((s, r)) = node.origin {
                if s != section || r != arranged[section].len() {
                    unchanged[section] = false;
                }
                if let Some(record) = sections[s].records.get(r) {
                    arranged[section].push(record.clone());
                }
            }
            n = nodes[n].next;
        }
        self.parts.next_line_id = next_id;
        for (s, records) in arranged.into_iter().enumerate() {
            if !unchanged[s] || records.len() != self.parts.sections[s].records.len() {
                self.parts.sections[s].records = Chunked::from(records);
            }
        }
        self.touched.lines.extend(touched);
        self.touched.reordered = true;
        self.moved();
        true
    }

    /// The last value for `key`.
    pub fn script_info(&self, key: &[u8]) -> Option<&[u8]> {
        self.parts.script_info(key)
    }

    fn set_property_value(&mut self, s: usize, r: usize, value: Vec<u8>) {
        let current = self.parts.sections[s].records.get(r);
        if matches!(current, Some(Record::Property(p)) if p.value == value) {
            return;
        }
        if let Some(Record::Property(p)) = self.parts.sections[s].records.get_mut(r) {
            p.value = value;
            p.edited = true;
            self.headers_changed();
        }
    }

    /// Replaces the key's last value, or adds it after the last property. An ASS Document without Script Info gets
    /// one at the top; false for other formats.
    pub fn set_script_info(&mut self, key: &[u8], value: Vec<u8>) -> bool {
        let mut last = None;
        let mut info = None;
        for (s, section) in self.parts.sections.iter().enumerate() {
            if section.kind != SectionKind::ScriptInfo {
                continue;
            }
            info = Some(s);
            for (r, record) in section.records.iter().enumerate() {
                if matches!(record, Record::Property(p) if p.key == key) {
                    last = Some((s, r));
                }
            }
        }
        if let Some((s, r)) = last {
            self.set_property_value(s, r, value);
            return true;
        }
        let s = match info {
            Some(s) => s,
            None if self.parts.format != SubtitleFormat::Ass => return false,
            None => {
                self.parts
                    .sections
                    .insert(0, new_section(SectionKind::ScriptInfo, b"[Script Info]"));
                self.moved();
                0
            }
        };
        self.insert_property(s, |r| matches!(r, Record::Property(_)), key, value);
        true
    }

    fn insert_property(
        &mut self,
        s: usize,
        counts: impl Fn(&Record<L>) -> bool,
        key: &[u8],
        value: Vec<u8>,
    ) {
        let section = &mut self.parts.sections[s];
        let at = last_index_where(&section.records, counts);
        let offset = end_of_record(section, at);
        section.records.insert(
            at,
            Record::Property(Box::new(added_property(key, value, offset))),
        );
        self.moved();
    }

    pub fn remove_script_info(&mut self, key: &[u8]) -> bool {
        let mut removed = 0;
        for s in 0..self.parts.sections.len() {
            if self.parts.sections[s].kind == SectionKind::ScriptInfo {
                removed += self.parts.sections.update_records(s, |records| {
                    records.retain(|r| !matches!(r, Record::Property(p) if p.key == key))
                });
            }
        }
        if removed > 0 {
            self.moved();
        }
        removed > 0
    }

    /// The last `[Hikari]` value for `key`.
    pub fn hikari_property(&self, key: &[u8]) -> Option<&[u8]> {
        self.parts
            .sections
            .iter()
            .filter(|section| section.kind == SectionKind::Hikari)
            .flat_map(|section| section.records.iter())
            .filter_map(|record| match record {
                Record::Property(p) if p.key == key => Some(p.value.as_slice()),
                _ => None,
            })
            .next_back()
    }

    fn source_of(&self, span: &SourceSpan) -> &[u8] {
        self.parts
            .source
            .get(span.offset..span.end())
            .unwrap_or_default()
    }

    fn blank_opaque(&self, record: &Record<L>) -> bool {
        match record {
            Record::Opaque(o) => self
                .source_of(&o.span)
                .iter()
                .all(|&c| c == b' ' || c == b'\t'),
            _ => false,
        }
    }

    /// Replaces the key's last value or adds it to the last `[Hikari]` section. A new section goes before trailing
    /// `[Fonts]`/`[Graphics]`, since libass reads any line after `[Fonts]` as font data. False for formats other than
    /// ASS.
    pub fn set_hikari_property(&mut self, key: &[u8], value: Vec<u8>) -> bool {
        if self.parts.format != SubtitleFormat::Ass {
            return false;
        }
        let data = embedded_data(&self.parts.sections);
        for s in (0..self.parts.sections.len()).rev() {
            if !data[s] || self.parts.sections[s].kind != SectionKind::Hikari {
                continue;
            }
            let removed = self.parts.sections[s]
                .records
                .retain(|r| !matches!(r, Record::Property(p) if p.key == key))
                > 0;
            if removed
                && self.parts.sections[s]
                    .records
                    .iter()
                    .all(|r| self.blank_opaque(r))
            {
                self.parts.sections.remove(s);
            }
            self.moved();
        }
        let data = embedded_data(&self.parts.sections);
        let mut last = None;
        let mut hikari = None;
        for (s, section) in self.parts.sections.iter().enumerate() {
            if section.kind != SectionKind::Hikari || data[s] {
                continue;
            }
            hikari = Some(s);
            for (r, record) in section.records.iter().enumerate() {
                if matches!(record, Record::Property(p) if p.key == key) {
                    last = Some((s, r));
                }
            }
        }
        if let Some((s, r)) = last {
            self.set_property_value(s, r, value);
            return true;
        }
        let s = match hikari {
            Some(s) => s,
            None => {
                let mut at = self.parts.sections.len();
                while at > 0 && data[at - 1] {
                    at -= 1;
                }
                self.parts
                    .sections
                    .insert(at, new_section(SectionKind::Hikari, b"[Hikari]"));
                self.moved();
                at
            }
        };
        self.insert_property(s, |r| matches!(r, Record::Property(_)), key, value);
        true
    }

    fn garbage_property(&self, record: &Record<L>) -> Option<PropertyRecord> {
        match record {
            Record::Property(p) => Some((**p).clone()),
            Record::Opaque(o) => {
                let line = self.source_of(&o.span);
                let colon = memchr::memchr(b':', line)?;
                if line.first() == Some(&b';') {
                    return None;
                }
                Some(PropertyRecord {
                    key: trim(&line[..colon]).to_vec(),
                    value: trim(&line[colon + 1..]).to_vec(),
                    span: o.span,
                    edited: false,
                    inserted: false,
                })
            }
            _ => None,
        }
    }

    /// The last `[Aegisub Project Garbage]` value for `key`, as Aegisub 3.5.1 reads the section.
    pub fn project_garbage(&self, key: &[u8]) -> Option<Vec<u8>> {
        let data = embedded_data(&self.parts.sections);
        let mut value = None;
        for (s, section) in self.parts.sections.iter().enumerate() {
            if data[s] || !is_project_garbage(section) {
                continue;
            }
            for record in section.records.iter() {
                if let Some(p) = self.garbage_property(record).filter(|p| p.key == key) {
                    value = Some(p.value);
                }
            }
        }
        value
    }

    pub fn set_project_garbage(&mut self, key: &[u8], value: Vec<u8>) -> bool {
        if self.parts.format != SubtitleFormat::Ass {
            return false;
        }
        let data = embedded_data(&self.parts.sections);
        let mut garbage = None;
        let mut last = None;
        for (s, section) in self.parts.sections.iter().enumerate() {
            if data[s] || !is_project_garbage(section) {
                continue;
            }
            garbage = Some(s);
            for (r, record) in section.records.iter().enumerate() {
                if self.garbage_property(record).is_some_and(|p| p.key == key) {
                    last = Some((s, r));
                }
            }
        }
        if let Some((s, r)) = last {
            let record = self.parts.sections[s].records.get(r).cloned();
            if let Some(mut property) = record.and_then(|record| self.garbage_property(&record))
                && property.value != value
            {
                property.value = value;
                property.edited = true;
                self.parts.sections[s]
                    .records
                    .set(r, Record::Property(Box::new(property)));
                self.headers_changed();
            }
            return true;
        }
        let s = match garbage {
            Some(s) => s,
            None => {
                let at = last_after(&self.parts.sections, |section| {
                    section.kind == SectionKind::ScriptInfo
                });
                self.parts.sections.insert(
                    at,
                    new_section(SectionKind::Unknown, b"[Aegisub Project Garbage]"),
                );
                self.moved();
                at
            }
        };
        let section = &self.parts.sections[s];
        let at = section
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| self.garbage_property(r).is_some())
            .map(|(i, _)| i + 1)
            .last()
            .unwrap_or(0);
        let offset = end_of_record(section, at);
        self.parts.sections[s].records.insert(
            at,
            Record::Property(Box::new(added_property(key, value, offset))),
        );
        self.moved();
        true
    }

    /// A section this Document added goes when its last key does.
    pub fn remove_project_garbage(&mut self, key: &[u8]) -> bool {
        let data = embedded_data(&self.parts.sections);
        let mut removed = false;
        for s in (0..self.parts.sections.len()).rev() {
            if data[s] || !is_project_garbage(&self.parts.sections[s]) {
                continue;
            }
            let records = self.parts.sections[s].records.clone();
            let doomed: Vec<bool> = records
                .iter()
                .map(|r| self.garbage_property(r).is_some_and(|p| p.key == key))
                .collect();
            let mut verdicts = doomed.into_iter();
            if self.parts.sections.update_records(s, |records| {
                records.retain(|_| !verdicts.next().unwrap_or(false))
            }) > 0
            {
                removed = true;
            }
            let section = &self.parts.sections[s];
            if section.header_span.is_none() && section.records.is_empty() {
                self.parts.sections.remove(s);
            }
        }
        self.moved();
        removed
    }

    fn styles_section(&self) -> Option<usize> {
        self.parts
            .sections
            .iter()
            .rposition(|section| section.kind == SectionKind::Styles)
    }

    fn style_insert_point(section: &Section<L>) -> usize {
        last_index_where(&section.records, |r| {
            matches!(r, Record::Style(_) | Record::Format(_))
        })
    }

    /// After the last Style; `fields` positional, name first. False without a Styles section.
    pub fn append_style(&mut self, fields: Vec<Vec<u8>>) -> bool {
        let Some(s) = self.styles_section() else {
            return false;
        };
        let Some(name) = fields.first().cloned() else {
            return false;
        };
        let section = &mut self.parts.sections[s];
        let at = Self::style_insert_point(section);
        let span = SourceSpan {
            offset: end_of_record(section, at),
            length: 0,
            terminator_length: 0,
        };
        section.records.insert(
            at,
            Record::Style(Box::new(StyleRecord {
                name,
                fields,
                span,
                inserted: true,
                edited: false,
            })),
        );
        self.moved();
        true
    }

    /// The first Style of that name.
    pub fn remove_style(&mut self, name: &[u8]) -> bool {
        let found = self.positions_where(
            |section| matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles),
            |record| matches!(record, Record::Style(style) if style.name == name),
        );
        let Some(&(s, r)) = found.first() else {
            return false;
        };
        self.parts.sections[s].records.remove(r);
        self.moved();
        true
    }

    /// `index` in document order; `fields` positional, name first.
    pub fn edit_style(&mut self, index: usize, fields: Vec<Vec<u8>>) -> bool {
        let Some(name) = fields.first().cloned() else {
            return false;
        };
        let Some((s, r)) = self.style_positions().into_iter().nth(index) else {
            return false;
        };
        if let Some(Record::Style(style)) = self.parts.sections[s].records.get_mut(r) {
            style.name = name;
            style.fields = fields;
            style.edited = true;
            self.headers_changed();
        }
        true
    }

    fn style_positions(&self) -> Vec<(usize, usize)> {
        self.positions_where(
            |section| matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles),
            |record| matches!(record, Record::Style(_)),
        )
    }

    fn positions_where(
        &self,
        accept_section: impl Fn(&Section<L>) -> bool,
        accept_record: impl Fn(&Record<L>) -> bool,
    ) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (s, section) in self.parts.sections.iter().enumerate() {
            if !accept_section(section) {
                continue;
            }
            for (r, record) in section.records.iter().enumerate() {
                if accept_record(record) {
                    out.push((s, r));
                }
            }
        }
        out
    }

    fn replace_and_trim(&mut self, positions: &[(usize, usize)], next: &[Record<L>]) -> usize {
        let kept = next.len().min(positions.len());
        for (i, &(s, r)) in positions.iter().enumerate().take(kept) {
            self.parts.sections[s].records.set(r, next[i].clone());
        }
        for &(s, r) in positions[kept..].iter().rev() {
            self.parts.sections[s].records.remove(r);
        }
        self.moved();
        kept
    }

    /// The Styles become `slots` in order. Slots fill the existing positions, extras go after the last Style, Styles
    /// beyond the slots are removed. False without a Styles section or for an unknown `from`.
    pub fn rearrange_styles(&mut self, slots: &[StyleSlot]) -> bool {
        let Some(styles) = self.parts.sections.iter().rposition(|section| {
            matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles)
        }) else {
            return false;
        };
        let positions = self.style_positions();
        let current: Vec<StyleRecord> = positions
            .iter()
            .filter_map(|&(s, r)| match self.parts.sections[s].records.get(r) {
                Some(Record::Style(style)) => Some((**style).clone()),
                _ => None,
            })
            .collect();
        let mut next = Vec::new();
        for slot in slots {
            if slot.from.is_some_and(|from| from >= current.len()) {
                return false;
            }
            let mut record = slot
                .from
                .map(|from| current[from].clone())
                .unwrap_or_default();
            if let Some(fields) = &slot.fields {
                let Some(name) = fields.first() else {
                    return false;
                };
                record.name = name.clone();
                record.fields = fields.clone();
                if slot.from.is_some() {
                    record.edited = true;
                } else {
                    record.inserted = true;
                }
            }
            if slot.from.is_none() && slot.fields.is_none() {
                return false;
            }
            next.push(Record::Style(Box::new(record)));
        }
        let kept = self.replace_and_trim(&positions, &next);
        let mut at = Self::style_insert_point(&self.parts.sections[styles]);
        for record in next.into_iter().skip(kept) {
            let Record::Style(mut added) = record else {
                continue;
            };
            // MUST KILL: `inserted` doubles as "write from fields" for a moved Style
            added.inserted = true;
            added.span = SourceSpan {
                offset: end_of_record(&self.parts.sections[styles], at),
                length: 0,
                terminator_length: 0,
            };
            self.parts.sections[styles]
                .records
                .insert(at, Record::Style(added));
            at += 1;
        }
        true
    }

    /// As [`Self::rearrange_styles`], for Script Info properties. Comments and blank lines stay. False without a
    /// Script Info section or for an unknown `from`.
    pub fn rearrange_script_info(&mut self, slots: &[PropertySlot]) -> bool {
        let Some(info) = self
            .parts
            .sections
            .iter()
            .rposition(|section| section.kind == SectionKind::ScriptInfo)
        else {
            return false;
        };
        let positions = self.positions_where(
            |section| section.kind == SectionKind::ScriptInfo,
            |record| matches!(record, Record::Property(_)),
        );
        let current: Vec<PropertyRecord> = positions
            .iter()
            .filter_map(|&(s, r)| match self.parts.sections[s].records.get(r) {
                Some(Record::Property(p)) => Some((**p).clone()),
                _ => None,
            })
            .collect();
        let mut next = Vec::new();
        for slot in slots {
            if slot.from.is_some_and(|from| from >= current.len())
                || (slot.from.is_none() && slot.property.is_none())
            {
                return false;
            }
            let mut record = slot
                .from
                .map(|from| current[from].clone())
                .unwrap_or_default();
            if let Some((key, value)) = &slot.property {
                record.key = key.clone();
                record.value = value.clone();
                if slot.from.is_some() {
                    record.edited = true;
                } else {
                    record.inserted = true;
                }
            }
            next.push(Record::Property(Box::new(record)));
        }
        let kept = self.replace_and_trim(&positions, &next);
        let mut at = last_index_where(&self.parts.sections[info].records, |r| {
            matches!(r, Record::Property(_))
        });
        for record in next.into_iter().skip(kept) {
            let Record::Property(mut added) = record else {
                continue;
            };
            added.inserted = true;
            added.span = SourceSpan {
                offset: end_of_record(&self.parts.sections[info], at),
                length: 0,
                terminator_length: 0,
            };
            self.parts.sections[info]
                .records
                .insert(at, Record::Property(added));
            at += 1;
        }
        true
    }

    fn record_text<'a>(&'a self, record: &'a Record<L>) -> &'a [u8] {
        if let Record::Opaque(OpaqueRecord {
            inserted: Some(text),
            ..
        }) = record
        {
            return text;
        }
        self.source_of(&record_span(record))
    }

    fn blank_record(&self, record: &Record<L>) -> bool {
        trim_blank(self.record_text(record)).is_empty()
    }

    fn merge_continuations(&mut self) {
        let sections = &mut self.parts.sections;
        let mut i = 0;
        while i < sections.len() {
            if AttachmentKind::of_section(sections[i].kind).is_some() {
                while i + 1 < sections.len() && sections[i + 1].continues_attachment() {
                    let next = sections.remove(i + 1);
                    let header = match next.header_span {
                        Some(span) => OpaqueRecord {
                            span,
                            inserted: None,
                        },
                        None => OpaqueRecord {
                            span: SourceSpan::default(),
                            inserted: Some(next.header.into_boxed_slice()),
                        },
                    };
                    sections[i].records.push(Record::Opaque(header));
                    for record in next.records.iter() {
                        sections[i].records.push(record.clone());
                    }
                    self.index = OnceCell::new();
                    self.non_lines = OnceCell::new();
                }
            }
            i += 1;
        }
    }

    /// After the last attachment of its kind, or in a section of its own at the end. False for formats other than
    /// ASS.
    pub fn add_attachment(&mut self, kind: AttachmentKind, name: &[u8], bytes: &[u8]) -> bool {
        if self.parts.format != SubtitleFormat::Ass {
            return false;
        }
        self.merge_continuations();
        let section_kind = match kind {
            AttachmentKind::Font => SectionKind::Fonts,
            AttachmentKind::Graphic => SectionKind::Graphics,
        };
        let s = match self
            .parts
            .sections
            .iter()
            .rposition(|section| section.kind == section_kind)
        {
            Some(s) => s,
            None => {
                let header: &[u8] = if kind == AttachmentKind::Font {
                    b"[Fonts]"
                } else {
                    b"[Graphics]"
                };
                self.parts.sections.push(new_section(section_kind, header));
                self.parts.sections.len() - 1
            }
        };
        let section = &self.parts.sections[s];
        let mut at = section.records.len();
        while at > 0
            && section
                .records
                .get(at - 1)
                .is_some_and(|r| self.blank_record(r))
        {
            at -= 1;
        }
        let offset = end_of_record(section, at);
        let span = SourceSpan {
            offset,
            length: 0,
            terminator_length: 0,
        };
        let entry = [kind.entry_prefix(), b" ", name].concat();
        let added = std::iter::once(entry).chain(encode_ass_attachment(bytes));
        for (i, text) in added.enumerate() {
            self.parts.sections[s].records.insert(
                at + i,
                Record::Opaque(OpaqueRecord {
                    span,
                    inserted: Some(text.into_boxed_slice()),
                }),
            );
        }
        self.moved();
        true
    }

    /// How many attachments `[Fonts]` and `[Graphics]` hold, with the sections that continue them.
    pub fn attachment_count(&self) -> usize {
        let mut count = 0;
        let mut kind = None;
        for section in &self.parts.sections {
            if let Some(k) = AttachmentKind::of_section(section.kind) {
                kind = Some(k);
            } else if !section.continues_attachment() {
                kind = None;
            }
            let Some(kind) = kind else {
                continue;
            };
            let header = std::iter::once(section.header.as_slice())
                .filter(|_| section.continues_attachment());
            count += header
                .chain(section.records.iter().map(|r| self.record_text(r)))
                .filter(|text| trim_blank(text).starts_with(kind.entry_prefix()))
                .count();
        }
        count
    }

    /// `index` as the attachments are listed in file order; a section left without attachments goes.
    pub fn remove_attachment(&mut self, index: usize) -> bool {
        self.merge_continuations();
        let mut seen = 0;
        for s in 0..self.parts.sections.len() {
            let Some(kind) = AttachmentKind::of_section(self.parts.sections[s].kind) else {
                continue;
            };
            let records = &self.parts.sections[s].records;
            let starts: Vec<usize> = records
                .iter()
                .enumerate()
                .filter(|(_, r)| trim_blank(self.record_text(r)).starts_with(kind.entry_prefix()))
                .map(|(r, _)| r)
                .collect();
            if index >= seen + starts.len() {
                seen += starts.len();
                continue;
            }
            let entry = index - seen;
            let from = starts[entry];
            let mut to = starts.get(entry + 1).copied().unwrap_or(records.len());
            if entry + 1 == starts.len() {
                while to > from + 1 && records.get(to - 1).is_some_and(|r| self.blank_record(r)) {
                    to -= 1;
                }
            }
            for r in (from..to).rev() {
                self.parts.sections[s].records.remove(r);
            }
            if starts.len() == 1 {
                self.parts.sections.remove(s);
            }
            self.moved();
            return true;
        }
        false
    }
}

fn trim_blank(s: &[u8]) -> &[u8] {
    let blank = |c: &u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
    let start = s.iter().position(|c| !blank(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !blank(c)).map_or(start, |i| i + 1);
    &s[start..end.max(start)]
}

fn last_after<T>(items: &[T], accept: impl Fn(&T) -> bool) -> usize {
    items.iter().rposition(accept).map_or(0, |i| i + 1)
}
