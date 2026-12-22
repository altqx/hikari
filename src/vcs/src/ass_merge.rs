use std::borrow::Cow;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::ass_diff::{AssLineSnapshot, diff_lines_q875};
use crate::ass_rows::{AssRow, AssSection, RowName, TextForm, read_sections};
use crate::error::{VcsFailure, VcsProblem};

/// User choice for resolving one line conflict in the Merge tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictResolution {
    TakeOurs,
    TakeTheirs,
    TakeBoth,
    Custom(String),
}

/// User choice for resolving one header key or style conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeaderResolution {
    TakeOurs,
    TakeTheirs,
    Custom(String),
}

/// One conflicting line between base, ours, and theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineConflict {
    pub id: usize,
    pub base: Option<AssLineSnapshot>,
    pub ours: Option<AssLineSnapshot>,
    pub theirs: Option<AssLineSnapshot>,
}

/// One conflicting header property or style between base, ours, and theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderConflict {
    pub id: usize,
    pub section: String,
    pub key: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

/// Aegisub's own view state, such as the scroll position. Yours always wins.
pub(crate) const VIEW_STATE: &[u8] = b"[Aegisub Project Garbage]";

/// How a row is known on all three sides.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RowId {
    Named(RowName),
    LineOfBase(usize),
    LineOfOurs(usize),
    LineOfTheirs(usize),
}

#[derive(Debug, Clone)]
enum Merged {
    Row(AssRow),
    LineConflict(usize, Sides),
    HeaderConflict(usize, Sides),
}

#[derive(Debug, Clone)]
struct Sides {
    ours: Option<AssRow>,
    theirs: Option<AssRow>,
}

/// Result of a three-way merge of a subtitle file by Line.
#[derive(Debug, Clone)]
pub struct AssMergeResult {
    pub auto_merged_lines: usize,
    pub auto_merged_headers: usize,
    pub line_conflicts: Vec<LineConflict>,
    pub header_conflicts: Vec<HeaderConflict>,
    form: TextForm,
    eol: &'static [u8],
    rows: Vec<Merged>,
}

impl AssMergeResult {
    pub fn is_clean(&self) -> bool {
        self.line_conflicts.is_empty() && self.header_conflicts.is_empty()
    }

    pub fn conflict_count(&self) -> usize {
        self.line_conflicts.len() + self.header_conflicts.len()
    }

    /// The merged file once every conflict has a resolution.
    pub fn render_resolved(
        &self,
        line_resolutions: &[ConflictResolution],
        header_resolutions: &[HeaderResolution],
    ) -> Result<Vec<u8>, VcsFailure> {
        if line_resolutions.len() != self.line_conflicts.len()
            || header_resolutions.len() != self.header_conflicts.len()
        {
            return Err(VcsFailure::new(
                VcsProblem::Conflict,
                "Every merge conflict must be resolved before finishing.",
            ));
        }
        let mut out = RowWriter::new(self.eol);
        for merged in &self.rows {
            match merged {
                Merged::Row(row) => out.row(row),
                Merged::LineConflict(id, sides) => match &line_resolutions[*id] {
                    ConflictResolution::TakeOurs => out.rows(&sides.ours),
                    ConflictResolution::TakeTheirs => out.rows(&sides.theirs),
                    ConflictResolution::TakeBoth => {
                        out.rows(&sides.ours);
                        out.rows(&sides.theirs);
                    }
                    ConflictResolution::Custom(text) => out.text(text),
                },
                Merged::HeaderConflict(id, sides) => match &header_resolutions[*id] {
                    HeaderResolution::TakeOurs => out.rows(&sides.ours),
                    HeaderResolution::TakeTheirs => out.rows(&sides.theirs),
                    HeaderResolution::Custom(text) => out.text(text),
                },
            }
        }
        Ok(self.form.encode(out.bytes))
    }

    /// The merged file with Git's conflict markers around the conflicts only.
    pub fn render_with_conflict_markers(
        &self,
        ours_label: &str,
        theirs_label: &str,
        marker_size: usize,
    ) -> Vec<u8> {
        let marker = |sign: &str| sign.repeat(marker_size.max(7));
        let mut out = RowWriter::new(self.eol);
        for merged in &self.rows {
            match merged {
                Merged::Row(row) => out.row(row),
                Merged::LineConflict(_, sides) | Merged::HeaderConflict(_, sides) => {
                    out.text(&format!("{} {ours_label}", marker("<")));
                    out.rows(&sides.ours);
                    out.text(&marker("="));
                    out.rows(&sides.theirs);
                    out.text(&format!("{} {theirs_label}", marker(">")));
                }
            }
        }
        self.form.encode(out.bytes)
    }
}

struct RowWriter {
    bytes: Vec<u8>,
    eol: &'static [u8],
}

impl RowWriter {
    fn new(eol: &'static [u8]) -> Self {
        let bytes = Vec::new();
        Self { bytes, eol }
    }

    fn start_row(&mut self) {
        if !self.bytes.is_empty() && !self.bytes.ends_with(b"\n") {
            self.bytes.extend_from_slice(self.eol);
        }
    }

    fn row(&mut self, row: &AssRow) {
        self.start_row();
        self.bytes.extend_from_slice(&row.text);
        self.bytes.extend_from_slice(&row.line_end);
    }

    fn rows<'a>(&mut self, rows: impl IntoIterator<Item = &'a AssRow>) {
        rows.into_iter().for_each(|row| self.row(row));
    }

    fn text(&mut self, text: &str) {
        self.start_row();
        self.bytes.extend_from_slice(text.as_bytes());
        self.bytes.extend_from_slice(self.eol);
    }
}

/// Merges `ours` and `theirs`, which both come from `base`, by Line and by header key.
///
/// The result is `ours` with what `theirs` changed; everything else keeps its bytes. `None` when
/// a side has no events, such as an `.hss` file, when both changed a section whose fields they order
/// differently, or when their encodings don't fit together: such files can only be merged as text.
pub fn merge_ass_three_way(base: &[u8], ours: &[u8], theirs: &[u8]) -> Option<AssMergeResult> {
    let form = TextForm::of(ours);
    let [base, ours, theirs] = [base, ours, theirs].map(TextForm::decode);
    if !form.can_hold(&theirs) {
        return None;
    }
    let eol: &'static [u8] = match ours.iter().position(|&b| b == b'\n') {
        Some(at) if ours[..at].ends_with(b"\r") => b"\r\n",
        _ => b"\n",
    };
    let [base, ours, mut theirs] =
        [base, ours, theirs].map(|text: Cow<'_, [u8]>| read_sections(&text));
    if ![&ours, &theirs]
        .iter()
        .all(|sections| sections.iter().any(AssSection::is_events))
    {
        return None;
    }
    for row in theirs.iter_mut().flat_map(|section| &mut section.rows) {
        row.use_line_ends(eol);
    }
    for section in &mut theirs {
        if let Some(header) = &mut section.header {
            header.use_line_ends(eol);
        }
    }
    let mut merge = Merge {
        ids: LineIds::of(&base, &ours, &theirs),
        result: AssMergeResult {
            auto_merged_lines: 0,
            auto_merged_headers: 0,
            line_conflicts: Vec::new(),
            header_conflicts: Vec::new(),
            form,
            eol,
            rows: Vec::new(),
        },
    };
    merge.sections(&base, &ours, &theirs)?;
    Some(merge.result)
}

struct LineIds {
    base: Vec<RowId>,
    ours: Vec<RowId>,
    theirs: Vec<RowId>,
}

impl LineIds {
    fn of(base: &[AssSection], ours: &[AssSection], theirs: &[AssSection]) -> Self {
        let [base, ours, theirs] = [base, ours, theirs].map(|sections| {
            let rows = sections.iter().flat_map(|section| &section.rows);
            let lines = rows.filter_map(|row| row.line.clone().map(|(_, line)| line));
            lines.collect::<Vec<_>>()
        });
        let ours_places = places_in_base(&base, &ours);
        let theirs_places = places_in_base(&base, &theirs);
        let mut added_by_ours: HashMap<usize, Vec<usize>> = HashMap::new();
        for (line, place) in ours_places.iter().enumerate() {
            if let Place::AddedBefore(next) = place {
                added_by_ours.entry(*next).or_default().push(line);
            }
        }
        let theirs_ids = theirs_places.iter().enumerate().map(|(line, place)| {
            let next = match place {
                Place::Matches(line) => return RowId::LineOfBase(*line),
                Place::AddedBefore(next) => next,
            };
            let same_place = added_by_ours.entry(*next).or_default();
            let same = |&at: &usize| ours[at].semantic_eq(&theirs[line]);
            match same_place.iter().position(same) {
                Some(at) => RowId::LineOfOurs(same_place.remove(at)),
                None => RowId::LineOfTheirs(line),
            }
        });
        let theirs = theirs_ids.collect();
        let ours_ids = ours_places
            .iter()
            .enumerate()
            .map(|(line, place)| match place {
                Place::Matches(line) => RowId::LineOfBase(*line),
                Place::AddedBefore(_) => RowId::LineOfOurs(line),
            });
        Self {
            base: (0..base.len()).map(RowId::LineOfBase).collect(),
            ours: ours_ids.collect(),
            theirs,
        }
    }
}

enum Place {
    Matches(usize),
    AddedBefore(usize),
}

fn places_in_base(base: &[AssLineSnapshot], side: &[AssLineSnapshot]) -> Vec<Place> {
    let mut next = 0;
    let mut places = Vec::with_capacity(side.len());
    for row in diff_lines_q875(base, side) {
        if let Some(line) = row.old_index {
            next = line + 1;
        }
        if row.new_index.is_some() {
            places.push(match row.old_index {
                Some(line) => Place::Matches(line),
                None => Place::AddedBefore(next),
            });
        }
    }
    places
}

fn row_id(row: &AssRow, line_ids: &[RowId]) -> RowId {
    match &row.line {
        Some((line, _)) => line_ids[*line].clone(),
        None => RowId::Named(row.name.clone()),
    }
}

/// What became of one of our rows, and what theirs adds after it.
#[derive(Default)]
struct OurPlace {
    merged: Option<Merged>,
    is_ours_alone: bool,
    is_line: bool,
    start: i64,
    then: Vec<Merged>,
}

fn all_rows(section: &AssSection) -> Vec<Merged> {
    let rows = section.header.iter().chain(&section.rows);
    rows.cloned().map(Merged::Row).collect()
}

struct Merge {
    ids: LineIds,
    result: AssMergeResult,
}

impl Merge {
    fn sections(
        &mut self,
        base: &[AssSection],
        ours: &[AssSection],
        theirs: &[AssSection],
    ) -> Option<()> {
        let find = |sections: &[AssSection], name: &RowName| {
            sections.iter().position(|section| section.name == *name)
        };
        let mut merged: Vec<(RowName, Vec<Merged>)> = Vec::new();
        for our in ours {
            let was = find(base, &our.name).map(|at| &base[at]);
            let rows = match find(theirs, &our.name) {
                Some(at) => self.section(was, our, &theirs[at])?,
                None if was.is_some_and(|was| was.is_same_as(our)) => {
                    self.result.auto_merged_headers += 1;
                    Vec::new()
                }
                None => all_rows(our),
            };
            merged.push((our.name.clone(), rows));
        }
        let mut after = 0;
        for their in theirs {
            if let Some(at) = merged.iter().position(|(name, _)| *name == their.name) {
                after = at + 1;
                continue;
            }
            let was = find(base, &their.name).map(|at| &base[at]);
            self.result.auto_merged_headers += 1;
            if !was.is_some_and(|was| was.is_same_as(their)) {
                merged.insert(after, (their.name.clone(), all_rows(their)));
                after += 1;
            }
        }
        self.result.rows = merged.into_iter().flat_map(|(_, rows)| rows).collect();
        Some(())
    }

    fn section(
        &mut self,
        base: Option<&AssSection>,
        ours: &AssSection,
        theirs: &AssSection,
    ) -> Option<Vec<Merged>> {
        if ours.field_order() != theirs.field_order() {
            return match base {
                Some(base) if base.is_same_as(ours) => Some(all_rows(theirs)),
                Some(base) if base.is_same_as(theirs) => Some(all_rows(ours)),
                _ => None,
            };
        }
        let base_rows = base.map_or(&[][..], |base| &base.rows);
        let by_id = |rows: &'_ [AssRow], ids: &[RowId]| -> HashMap<RowId, usize> {
            let rows = rows.iter().enumerate();
            rows.map(|(at, row)| (row_id(row, ids), at)).collect()
        };
        let base_at = by_id(base_rows, &self.ids.base);
        let theirs_at = by_id(&theirs.rows, &self.ids.theirs);
        let ours_at = by_id(&ours.rows, &self.ids.ours);
        let header = &ours.header;

        let mut places = vec![OurPlace::default()];
        for row in &ours.rows {
            let id = row_id(row, &self.ids.ours);
            let was = base_at.get(&id).map(|&at| &base_rows[at]);
            let their = theirs_at.get(&id).map(|&at| &theirs.rows[at]);
            places.push(OurPlace {
                merged: self.row(ours, was, Some(row), their),
                is_ours_alone: was.is_none() && their.is_none(),
                is_line: row.line.is_some(),
                start: row.start(),
                then: Vec::new(),
            });
        }
        let mut after = 0;
        for row in &theirs.rows {
            let id = row_id(row, &self.ids.theirs);
            if let Some(at) = ours_at.get(&id) {
                after = at + 1;
                continue;
            }
            let was = base_at.get(&id).map(|&at| &base_rows[at]);
            if let Some(merged) = self.row(ours, was, None, Some(row)) {
                after = place_for(row, &places, after);
                places[after].then.push(merged);
            }
        }
        let rows = places
            .into_iter()
            .flat_map(|place| place.merged.into_iter().chain(place.then));
        Some(
            header
                .iter()
                .cloned()
                .map(Merged::Row)
                .chain(rows)
                .collect(),
        )
    }

    fn row(
        &mut self,
        section: &AssSection,
        base: Option<&AssRow>,
        ours: Option<&AssRow>,
        theirs: Option<&AssRow>,
    ) -> Option<Merged> {
        let same = |a: Option<&AssRow>, b: Option<&AssRow>| match (a, b) {
            (Some(a), Some(b)) => a.is_same_as(b),
            (None, None) => true,
            _ => false,
        };
        let is_line = [base, ours, theirs]
            .into_iter()
            .flatten()
            .any(|row| row.line.is_some());
        let we_changed_it = !same(ours, base);
        let they_changed_it = !same(theirs, base);
        let is_view_state = section.name.text.eq_ignore_ascii_case(VIEW_STATE);
        if we_changed_it && they_changed_it && !same(ours, theirs) && !is_view_state {
            return Some(self.conflict(section, is_line, base, ours, theirs));
        }
        if we_changed_it || they_changed_it {
            *if is_line {
                &mut self.result.auto_merged_lines
            } else {
                &mut self.result.auto_merged_headers
            } += 1;
        }
        let kept = if we_changed_it || !they_changed_it {
            ours
        } else {
            theirs
        };
        kept.cloned().map(Merged::Row)
    }

    fn conflict(
        &mut self,
        section: &AssSection,
        is_line: bool,
        base: Option<&AssRow>,
        ours: Option<&AssRow>,
        theirs: Option<&AssRow>,
    ) -> Merged {
        let sides = Sides {
            ours: ours.cloned(),
            theirs: theirs.cloned(),
        };
        if is_line {
            let id = self.result.line_conflicts.len();
            let line = |row: Option<&AssRow>| Some(row?.line.as_ref()?.1.clone());
            self.result.line_conflicts.push(LineConflict {
                id,
                base: line(base),
                ours: line(ours),
                theirs: line(theirs),
            });
            return Merged::LineConflict(id, sides);
        }
        let id = self.result.header_conflicts.len();
        let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let text = |row: Option<&AssRow>| row.map(|row| shown(&row.text));
        let header = section.header.as_ref();
        let name = ours.or(theirs).map(|row| shown(&row.name.text));
        self.result.header_conflicts.push(HeaderConflict {
            id,
            section: header.map_or_else(String::new, |header| shown(&header.text)),
            key: name.unwrap_or_default(),
            base: text(base),
            ours: text(ours),
            theirs: text(theirs),
        });
        Merged::HeaderConflict(id, sides)
    }
}

/// Where among our rows a row that only theirs has goes, at the earliest after `after`. Where
/// both sides added Lines, they are ordered by start, ours first (Q882).
fn place_for(row: &AssRow, places: &[OurPlace], after: usize) -> usize {
    let mut best = after;
    let next = places.iter().enumerate().skip(after + 1);
    for (at, place) in next.take_while(|(_, place)| place.is_ours_alone || place.merged.is_none()) {
        if !place.is_ours_alone {
            continue;
        }
        match (row.line.is_some(), place.is_line) {
            (true, true) if place.start <= row.start() => best = at,
            (true, false) => {}
            (false, false) => best = at,
            _ => break,
        }
    }
    best
}
