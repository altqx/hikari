use crate::document::{Document, LinePayload, Touched};
use crate::fxhash::FxHashMap;
use crate::line::{LineId, same_line};
use std::collections::{BTreeSet, VecDeque};

/// At most this many steps, as before the byte budget.
pub const STEP_CAPACITY: usize = 500;
/// The budget never drops a step while fewer than this many are kept.
pub const MIN_STEPS: usize = 20;
/// Unique bytes the steps after the oldest may hold before the oldest is dropped.
pub const BYTE_BUDGET: usize = 512 << 20;

/// The selection a step restores: ids only, kept sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepSelection {
    pub active: Option<LineId>,
    pub selected: Vec<LineId>,
    pub anchor: Option<LineId>,
    pub extent: Option<LineId>,
}

/// How many Lines a step added, removed, changed or moved against the step before it, and the 1-based row of the one
/// touched Line (in the step before for a removal), 0 unless exactly one was.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinesTouched {
    pub lines: usize,
    pub row: usize,
}

impl LinesTouched {
    fn touch(&mut self, row: usize) {
        self.lines += 1;
        self.row = row + 1;
    }

    fn finish(mut self) -> Self {
        if self.lines != 1 {
            self.row = 0;
        }
        self
    }
}

pub struct Step<L: Clone> {
    pub document: Document<L>,
    pub content: u64,
    pub selection: StepSelection,
    pub name: Vec<u8>,
    pub touched: LinesTouched,
    /// 1-based row of the selection's active Line in this step's Document, 0 for none.
    pub active_row: usize,
    touched_ids: BTreeSet<LineId>,
    added_bytes: usize,
    /// Contents of the steps that became part of this one, ascending.
    absorbed: Vec<u64>,
}

impl<L: Clone> Step<L> {
    fn absorb(&mut self, earlier: impl IntoIterator<Item = Step<L>>) {
        let mut absorbed = Vec::new();
        for mut step in earlier {
            if absorbed.is_empty() {
                absorbed = step.absorbed;
            } else {
                absorbed.append(&mut step.absorbed);
            }
            absorbed.push(step.content);
        }
        absorbed.append(&mut self.absorbed);
        self.absorbed = absorbed;
    }
}

/// What a jump through history did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Jump {
    Refused,
    Stayed,
    Moved(StepSelection),
}

pub struct History<L: Clone> {
    steps: VecDeque<Step<L>>,
    cursor: usize,
    next_content: u64,
    next_line_id: u64,
    budget: usize,
    history_bytes: usize,
    dropped: usize,
}

fn outside_longest_increasing_run(order: &[usize]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; order.len()];
    for (i, &value) in order.iter().enumerate() {
        let at = tails.partition_point(|&t| order[t] < value);
        if at > 0 {
            previous[i] = Some(tails[at - 1]);
        }
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut moved = vec![true; order.len()];
    let mut i = tails.last().copied();
    while let Some(n) = i {
        moved[n] = false;
        i = previous[n];
    }
    moved
}

/// Every Line `after` added, removed, changed or moved against `before`, by id.
pub fn lines_touched<L: LinePayload>(before: &Document<L>, after: &Document<L>) -> LinesTouched {
    let old: Vec<&L> = before.lines().collect();
    let old_row: FxHashMap<LineId, usize> = old
        .iter()
        .enumerate()
        .map(|(row, line)| (line.id(), row))
        .collect();
    let mut touched = LinesTouched::default();
    let mut kept = vec![false; old.len()];
    let mut kept_order = Vec::new();
    let mut kept_rows = Vec::new();
    for (row, line) in after.lines().enumerate() {
        let Some(&was) = old_row.get(&line.id()) else {
            touched.touch(row);
            continue;
        };
        kept[was] = true;
        if !same_line(old[was], line) {
            touched.touch(row);
            continue;
        }
        kept_order.push(was);
        kept_rows.push(row);
    }
    for (i, moved) in outside_longest_increasing_run(&kept_order)
        .into_iter()
        .enumerate()
    {
        if moved {
            touched.touch(kept_rows[i]);
        }
    }
    for (row, kept) in kept.into_iter().enumerate() {
        if !kept {
            touched.touch(row);
        }
    }
    touched.finish()
}

/// As [`lines_touched`], looking only at `candidates`: valid while no Line moved.
fn candidates_touched<L: LinePayload>(
    before: &Document<L>,
    after: &Document<L>,
    candidates: &BTreeSet<LineId>,
) -> LinesTouched {
    let mut touched = LinesTouched::default();
    for &id in candidates {
        match (before.line(id), after.row(id)) {
            (Some(old), Some(row)) => {
                if after.line(id).is_some_and(|new| !same_line(old, new)) {
                    touched.touch(row);
                }
            }
            (None, Some(row)) => touched.touch(row),
            (Some(_), None) => {
                if let Some(row) = before.row(id) {
                    touched.touch(row);
                }
            }
            (None, None) => {}
        }
    }
    touched.finish()
}

fn active_row<L: LinePayload>(document: &Document<L>, selection: &StepSelection) -> usize {
    selection
        .active
        .and_then(|id| document.row(id))
        .map_or(0, |row| row + 1)
}

impl<L: LinePayload> History<L> {
    /// Step 0 is the opened Document, named `name`.
    pub fn new(document: Document<L>, name: Vec<u8>) -> Self {
        let next_line_id = document.parts().next_line_id;
        let mut steps = VecDeque::new();
        steps.push_back(Step {
            document,
            content: 1,
            selection: StepSelection::default(),
            name,
            touched: LinesTouched::default(),
            active_row: 0,
            touched_ids: BTreeSet::new(),
            added_bytes: 0,
            absorbed: Vec::new(),
        });
        Self {
            steps,
            cursor: 0,
            next_content: 2,
            next_line_id,
            budget: BYTE_BUDGET,
            history_bytes: 0,
            dropped: 0,
        }
    }

    pub fn with_budget(mut self, bytes: usize) -> Self {
        self.budget = bytes;
        self
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn current(&self) -> &Step<L> {
        &self.steps[self.cursor]
    }

    pub fn document(&self) -> &Document<L> {
        &self.current().document
    }

    /// The current step's Document to edit and [`push`](Self::push). A Line added to it never gets the [`LineId`] an
    /// undone one had.
    pub fn document_to_edit(&self) -> Document<L> {
        let mut document = self.document().clone();
        document.reserve_line_ids(self.next_line_id);
        document
    }

    /// The current step's Document, changed in place with no new step, as Script Info amendments are.
    pub fn document_mut(&mut self) -> &mut Document<L> {
        &mut self.steps[self.cursor].document
    }

    /// Every step's Document, changed in place with no new step.
    pub fn documents_mut(&mut self) -> impl Iterator<Item = &mut Document<L>> {
        self.steps.iter_mut().map(|step| &mut step.document)
    }

    /// As [`documents_mut`](Self::documents_mut), for a change that adds Lines.
    pub fn amend_documents(&mut self, mut amend: impl FnMut(&mut Document<L>)) {
        let from = self.next_line_id;
        for step in &mut self.steps {
            step.document.reserve_line_ids(from);
            amend(&mut step.document);
            let next = step.document.parts().next_line_id;
            self.next_line_id = self.next_line_id.max(next);
        }
    }

    pub fn step(&self, index: usize) -> Option<&Step<L>> {
        self.steps.get(index)
    }

    pub fn steps(&self) -> impl Iterator<Item = &Step<L>> {
        self.steps.iter()
    }

    /// Oldest steps dropped so far to keep within the budget or the step capacity.
    pub fn dropped_steps(&self) -> usize {
        self.dropped
    }

    /// Bytes the steps after the oldest hold that it doesn't.
    pub fn history_bytes(&self) -> usize {
        self.history_bytes
    }

    pub fn index_of(&self, content: u64) -> Option<usize> {
        self.steps.iter().position(|step| step.content == content)
    }

    /// Whether the current Document still builds on a step made after the content `after`, up to `last`: false once
    /// those steps are undone, also when other steps took their place.
    pub fn builds_on(&self, after: u64, last: u64) -> bool {
        let at = self.steps.partition_point(|step| step.content <= after);
        if at > self.cursor {
            return false;
        }
        let step = &self.steps[at];
        let absorbed = step.absorbed.partition_point(|&content| content <= after);
        let first = step.absorbed.get(absorbed).copied();
        first.unwrap_or(step.content) <= last
    }

    fn take_content(&mut self) -> u64 {
        let content = self.next_content;
        self.next_content += 1;
        content
    }

    fn record(before: &Document<L>, step: &mut Step<L>, touched: Touched) {
        step.touched_ids.extend(touched.lines);
        step.touched = if touched.reordered {
            lines_touched(before, &step.document)
        } else {
            candidates_touched(before, &step.document, &step.touched_ids)
        };
        step.active_row = active_row(&step.document, &step.selection);
    }

    /// A new step after the cursor, dropping the steps that could be redone. With `amending` still the newest step
    /// (and not the first), that step takes the Document instead, keeping its name and selection.
    pub fn push(
        &mut self,
        mut document: Document<L>,
        name: Vec<u8>,
        selection: StepSelection,
        amending: Option<u64>,
    ) {
        self.next_line_id = self.next_line_id.max(document.parts().next_line_id);
        let touched = document.take_touched();
        if amending == Some(self.current().content)
            && self.cursor > 0
            && self.cursor + 1 == self.steps.len()
        {
            let content = self.take_content();
            let cursor = self.cursor;
            let (earlier, later) = self.steps.make_contiguous().split_at_mut(cursor);
            let (before, step) = (&earlier[cursor - 1], &mut later[0]);
            self.history_bytes -= step.added_bytes;
            if touched.reordered {
                step.touched_ids.clear();
            }
            step.document = document;
            step.absorbed.push(step.content);
            step.content = content;
            Self::record(&before.document, step, touched);
            step.added_bytes = step
                .document
                .bytes_not_shared_with(&before.document, &step.touched_ids);
            self.history_bytes += step.added_bytes;
            return;
        }
        self.truncate_to_cursor();
        let content = self.take_content();
        let before = &self.steps[self.cursor].document;
        let mut step = Step {
            document,
            content,
            selection,
            name,
            touched: LinesTouched::default(),
            active_row: 0,
            touched_ids: BTreeSet::new(),
            added_bytes: 0,
            absorbed: Vec::new(),
        };
        Self::record(before, &mut step, touched);
        step.added_bytes = step
            .document
            .bytes_not_shared_with(before, &step.touched_ids);
        self.history_bytes += step.added_bytes;
        self.steps.push_back(step);
        self.cursor = self.steps.len() - 1;
        while self.steps.len() > STEP_CAPACITY
            || (self.history_bytes > self.budget && self.steps.len() > MIN_STEPS)
        {
            self.drop_oldest();
        }
    }

    fn drop_oldest(&mut self) {
        let oldest = self.steps.pop_front();
        if let (Some(oldest), Some(front)) = (oldest, self.steps.front_mut()) {
            self.history_bytes -= front.added_bytes;
            front.added_bytes = 0;
            front.absorb([oldest]);
        }
        self.cursor = self.cursor.saturating_sub(1);
        self.dropped += 1;
    }

    /// The selection the step being undone was recorded with.
    pub fn undo(&mut self) -> Option<StepSelection> {
        if self.cursor == 0 {
            return None;
        }
        let selection = self.steps[self.cursor].selection.clone();
        self.cursor -= 1;
        Some(selection)
    }

    pub fn redo(&mut self) -> Option<StepSelection> {
        if self.cursor + 1 >= self.steps.len() {
            return None;
        }
        self.cursor += 1;
        Some(self.steps[self.cursor].selection.clone())
    }

    /// As a run of Undo or Redo would; the steps after stay.
    pub fn go_to(&mut self, step: usize) -> Jump {
        if step >= self.steps.len() {
            return Jump::Refused;
        }
        if step == self.cursor {
            return Jump::Stayed;
        }
        let selection = if step < self.cursor {
            self.steps[step + 1].selection.clone()
        } else {
            self.steps[step].selection.clone()
        };
        self.cursor = step;
        Jump::Moved(selection)
    }

    /// Drops every redo step after the cursor, updating the tracked byte budget.
    pub fn truncate_to_cursor(&mut self) {
        while self.steps.len() > self.cursor + 1 {
            if let Some(step) = self.steps.pop_back() {
                self.history_bytes -= step.added_bytes;
            }
        }
    }

    /// Makes the steps after `base` up to `last` one step named `name`. False when either left history, `last`
    /// doesn't come after `base`, or the cursor is between them.
    pub fn fold_steps(&mut self, base: u64, last: u64, name: Vec<u8>) -> bool {
        let (Some(from), Some(to)) = (self.index_of(base), self.index_of(last)) else {
            return false;
        };
        if to <= from || (self.cursor > from && self.cursor < to) {
            return false;
        }
        let touched = lines_touched(&self.steps[from].document, &self.steps[to].document);
        let folded: usize = (from + 1..to).map(|i| self.steps[i].added_bytes).sum();
        let between: Vec<Step<L>> = self.steps.drain(from + 1..to).collect();
        let step = &mut self.steps[from + 1];
        step.name = name;
        step.touched = touched;
        step.added_bytes += folded;
        step.absorb(between);
        if self.cursor >= to {
            self.cursor -= to - from - 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_increasing_run_stays() {
        assert_eq!(
            outside_longest_increasing_run(&[0, 1, 2]),
            vec![false, false, false]
        );
        assert_eq!(
            outside_longest_increasing_run(&[1, 0, 2]),
            vec![true, false, false]
        );
        assert_eq!(
            outside_longest_increasing_run(&[2, 0, 1, 3]),
            vec![true, false, false, false]
        );
        assert!(outside_longest_increasing_run(&[]).is_empty());
    }

    #[test]
    fn truncate_to_cursor_drops_redo_steps_and_bytes() {
        use crate::{DocumentParts, Line, Record, Section, SectionKind, SharedLine};
        use std::sync::Arc;

        let line = SharedLine::new(Line {
            id: LineId(1),
            text: b"a".to_vec(),
            ..Line::default()
        });
        let section = Section {
            kind: SectionKind::Events,
            header: b"[Events]".to_vec(),
            header_span: None,
            records: vec![Record::Line(line)].into(),
        };
        let doc = Document::new(DocumentParts {
            source: Arc::from([]),
            encoding: crate::TextEncoding::Utf8,
            format: crate::SubtitleFormat::Ass,
            sections: vec![section].into(),
            extradata: Vec::new(),
            next_line_id: 2,
            frame_rate: None,
            native: None,
        });
        let mut history = History::new(doc, b"Open".to_vec());
        for text in [b"b".as_slice(), b"c".as_slice()] {
            let mut next = history.document().clone();
            let mut updated = (**next.line(LineId(1)).unwrap()).clone();
            updated.text = text.to_vec();
            next.replace_line(SharedLine::new(updated));
            history.push(next, b"Edit".to_vec(), StepSelection::default(), None);
        }
        assert_eq!(history.len(), 3);
        assert!(history.undo().is_some());
        assert_eq!(history.cursor(), 1);
        let bytes_before = history.history_bytes();
        history.truncate_to_cursor();
        assert_eq!(history.len(), 2);
        assert!(history.redo().is_none());
        assert!(history.history_bytes() <= bytes_before);
    }
}
