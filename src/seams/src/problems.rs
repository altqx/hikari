use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use hikari_subtitle::LineId;

use crate::editor::EditorField;

/// Severity of a diagnostic marker attached to a subtitle line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProblemSeverity {
    Hint = 0,
    Info = 1,
    Warning = 2,
    Error = 3,
}

/// Aggregate marker counts for status bar and Problems header rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProblemCounts {
    pub hint: usize,
    pub info: usize,
    pub warning: usize,
    pub error: usize,
}

impl ProblemCounts {
    pub const fn total(self) -> usize {
        self.hint + self.info + self.warning + self.error
    }
}

/// Quick-fix action attached to a diagnostic marker (for example grammar or QC autofix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemFix {
    pub label: String,
    pub replacement: String,
}

/// Single diagnostic marker emitted by Problems/QC, Grammar, FontCollector, or Template Editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemMarker {
    pub line: LineId,
    pub field: EditorField,
    pub byte_range: Option<Range<usize>>,
    pub severity: ProblemSeverity,
    pub code: Cow<'static, str>,
    pub message_ftl: Cow<'static, str>,
    pub fallback_text: String,
    /// Who reported it, for problems the line editor marks in its text.
    pub source_name: Option<String>,
    pub fixes: Vec<ProblemFix>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineSpan {
    start: usize,
    end: usize,
    worst: ProblemSeverity,
}

/// Revision-stamped diagnostic snapshot indexed for O(1), allocation-free Grid gutter lookups.
#[derive(Clone, Debug)]
pub struct ProblemMarkersSnapshot {
    generation: u64,
    document_revision: u64,
    markers: Vec<ProblemMarker>,
    by_line: HashMap<LineId, LineSpan>,
    counts: ProblemCounts,
}

impl Default for ProblemMarkersSnapshot {
    fn default() -> Self {
        Self::empty(1, 0)
    }
}

impl ProblemMarkersSnapshot {
    pub fn empty(generation: u64, document_revision: u64) -> Self {
        Self {
            generation,
            document_revision,
            markers: Vec::new(),
            by_line: HashMap::new(),
            counts: ProblemCounts::default(),
        }
    }

    pub fn build(generation: u64, document_revision: u64, mut markers: Vec<ProblemMarker>) -> Self {
        markers.sort_by(|a, b| {
            a.line
                .cmp(&b.line)
                .then_with(|| b.severity.cmp(&a.severity))
                .then_with(|| a.code.cmp(&b.code))
        });

        let mut counts = ProblemCounts::default();
        let mut by_line = HashMap::new();
        let mut i = 0;
        while i < markers.len() {
            let line = markers[i].line;
            let start = i;
            let worst = markers[i].severity;
            while i < markers.len() && markers[i].line == line {
                match markers[i].severity {
                    ProblemSeverity::Hint => counts.hint += 1,
                    ProblemSeverity::Info => counts.info += 1,
                    ProblemSeverity::Warning => counts.warning += 1,
                    ProblemSeverity::Error => counts.error += 1,
                }
                i += 1;
            }
            by_line.insert(
                line,
                LineSpan {
                    start,
                    end: i,
                    worst,
                },
            );
        }

        Self {
            generation,
            document_revision,
            markers,
            by_line,
            counts,
        }
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub const fn document_revision(&self) -> u64 {
        self.document_revision
    }

    pub fn total_count(&self) -> usize {
        self.markers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }

    pub const fn counts_by_severity(&self) -> ProblemCounts {
        self.counts
    }

    pub fn all(&self) -> &[ProblemMarker] {
        &self.markers
    }

    #[inline]
    pub fn worst_severity(&self, line: LineId) -> Option<ProblemSeverity> {
        self.by_line.get(&line).map(|span| span.worst)
    }

    #[inline]
    pub fn for_line(&self, line: LineId) -> &[ProblemMarker] {
        match self.by_line.get(&line) {
            Some(span) => &self.markers[span.start..span.end],
            None => &[],
        }
    }
}

/// Source-namespaced diagnostic aggregator so Problems (B6b), Grammar/Fonts (B7), and Template Editor (B10) do not clobber each other.
#[derive(Clone, Debug)]
pub struct ProblemMarkersStore {
    sources: BTreeMap<Cow<'static, str>, Vec<ProblemMarker>>,
    generation: u64,
    document_revision: u64,
    snapshot: ProblemMarkersSnapshot,
}

impl Default for ProblemMarkersStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ProblemMarkersStore {
    pub fn new() -> Self {
        Self {
            sources: BTreeMap::new(),
            generation: 1,
            document_revision: 0,
            snapshot: ProblemMarkersSnapshot::empty(1, 0),
        }
    }

    pub fn snapshot(&self) -> &ProblemMarkersSnapshot {
        &self.snapshot
    }

    pub fn replace_source(
        &mut self,
        source: impl Into<Cow<'static, str>>,
        markers: Vec<ProblemMarker>,
        document_revision: u64,
    ) -> &ProblemMarkersSnapshot {
        self.sources.insert(source.into(), markers);
        self.rebuild(document_revision)
    }

    pub fn clear_source(
        &mut self,
        source: &str,
        document_revision: u64,
    ) -> &ProblemMarkersSnapshot {
        self.sources.remove(source);
        self.rebuild(document_revision)
    }

    fn rebuild(&mut self, document_revision: u64) -> &ProblemMarkersSnapshot {
        self.generation = self.generation.wrapping_add(1);
        self.document_revision = document_revision;
        let total: usize = self.sources.values().map(Vec::len).sum();
        let mut combined = Vec::with_capacity(total);
        for items in self.sources.values() {
            combined.extend(items.iter().cloned());
        }
        self.snapshot = ProblemMarkersSnapshot::build(self.generation, document_revision, combined);
        &self.snapshot
    }
}

/// Visual gutter/minimap mark kind published by Source Control (B9) or plugins for Grid (B1).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RowMarkKind {
    Added,
    Changed,
    /// Lines were removed between this one and the one before it.
    RemovedAbove,
    /// Lines were removed after this one, the last.
    RemovedBelow,
    ReviewThread {
        thread_id: String,
    },
    Noted {
        colour: MarkColour,
    },
}

/// A theme role a plugin colours its Grid row mark with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkColour {
    #[default]
    Accent,
    Warning,
    Danger,
    Success,
    Muted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowMark {
    pub line: LineId,
    pub kind: RowMarkKind,
    /// What the mark says when it is pointed at.
    pub note: String,
    pub command_id: Option<Cow<'static, str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RowMarkSpan {
    start: usize,
    end: usize,
}

/// Indexed snapshot of gutter/minimap row marks for O(1), allocation-free Grid paint lookups.
#[derive(Clone, Debug)]
pub struct RowMarksSnapshot {
    generation: u64,
    marks: Vec<RowMark>,
    by_line: HashMap<LineId, RowMarkSpan>,
}

impl Default for RowMarksSnapshot {
    fn default() -> Self {
        Self::empty(1)
    }
}

impl RowMarksSnapshot {
    pub fn empty(generation: u64) -> Self {
        Self {
            generation,
            marks: Vec::new(),
            by_line: HashMap::new(),
        }
    }

    pub fn build(generation: u64, mut marks: Vec<RowMark>) -> Self {
        marks.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.kind.cmp(&b.kind)));
        let mut by_line = HashMap::new();
        let mut i = 0;
        while i < marks.len() {
            let line = marks[i].line;
            let start = i;
            while i < marks.len() && marks[i].line == line {
                i += 1;
            }
            by_line.insert(line, RowMarkSpan { start, end: i });
        }
        Self {
            generation,
            marks,
            by_line,
        }
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    #[inline]
    pub fn has_marks(&self, line: LineId) -> bool {
        self.by_line.contains_key(&line)
    }

    #[inline]
    pub fn for_line(&self, line: LineId) -> &[RowMark] {
        match self.by_line.get(&line) {
            Some(span) => &self.marks[span.start..span.end],
            None => &[],
        }
    }
}

/// Source-namespaced store of Grid row marks decoupling Source Control (B9) and plugins from Grid (B1).
#[derive(Clone, Debug)]
pub struct RowMarksStore {
    sources: BTreeMap<Cow<'static, str>, Vec<RowMark>>,
    generation: u64,
    snapshot: RowMarksSnapshot,
}

impl Default for RowMarksStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RowMarksStore {
    pub fn new() -> Self {
        Self {
            sources: BTreeMap::new(),
            generation: 1,
            snapshot: RowMarksSnapshot::empty(1),
        }
    }

    pub fn snapshot(&self) -> &RowMarksSnapshot {
        &self.snapshot
    }

    pub fn replace_source(
        &mut self,
        source: impl Into<Cow<'static, str>>,
        marks: Vec<RowMark>,
    ) -> &RowMarksSnapshot {
        self.sources.insert(source.into(), marks);
        self.rebuild()
    }

    pub fn clear_source(&mut self, source: &str) -> &RowMarksSnapshot {
        self.sources.remove(source);
        self.rebuild()
    }

    fn rebuild(&mut self) -> &RowMarksSnapshot {
        self.generation = self.generation.wrapping_add(1);
        let total: usize = self.sources.values().map(Vec::len).sum();
        let mut combined = Vec::with_capacity(total);
        for items in self.sources.values() {
            combined.extend(items.iter().cloned());
        }
        self.snapshot = RowMarksSnapshot::build(self.generation, combined);
        &self.snapshot
    }
}

/// Read-only subtitle comparison state for a single line in [`ComparisonSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineComparisonMarks {
    pub matched_row: Option<usize>,
    pub differences: bool,
    pub diff_ranges: Vec<Range<usize>>,
}

impl LineComparisonMarks {
    pub fn is_mismatch(&self) -> bool {
        !self.diff_ranges.is_empty()
    }

    pub const fn is_match(&self) -> bool {
        !self.differences
    }
}

/// Indexed snapshot of subtitle comparison marks for O(1), allocation-free Grid paint lookups.
#[derive(Clone, Debug)]
pub struct ComparisonSnapshot {
    generation: u64,
    active: bool,
    entries: Vec<LineComparisonMarks>,
    by_line: HashMap<LineId, usize>,
}

impl Default for ComparisonSnapshot {
    fn default() -> Self {
        Self::inactive(1)
    }
}

impl ComparisonSnapshot {
    pub fn inactive(generation: u64) -> Self {
        Self {
            generation,
            active: false,
            entries: Vec::new(),
            by_line: HashMap::new(),
        }
    }

    pub fn build(generation: u64, rows: Vec<(LineId, LineComparisonMarks)>) -> Self {
        let mut entries = Vec::with_capacity(rows.len());
        let mut by_line = HashMap::with_capacity(rows.len());
        for (line, marks) in rows {
            let idx = entries.len();
            entries.push(marks);
            by_line.insert(line, idx);
        }
        Self {
            generation,
            active: true,
            entries,
            by_line,
        }
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub const fn is_active(&self) -> bool {
        self.active
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[inline]
    pub fn for_line(&self, line: LineId) -> Option<&LineComparisonMarks> {
        let &idx = self.by_line.get(&line)?;
        self.entries.get(idx)
    }
}
