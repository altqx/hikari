use std::collections::{HashMap, HashSet};

use hikari_subtitle::LineId;

use crate::model::{FoldState, LineTableModel};

/// Lines that the blocks of a `.hss` made for one source. They are never Lines of the Document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MadeRun {
    pub source: LineId,
    /// The source itself, or the last part of its karaoke block.
    pub last: LineId,
    pub count: usize,
}

/// One of the Lines made for a source, shown below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MadeRow {
    pub source: LineId,
    pub index: usize,
}

impl MadeRow {
    const TAG: u64 = 1 << 63;
    const INDEX_BITS: u32 = 24;

    /// A number for this row that no Line has.
    pub fn key(self) -> u64 {
        Self::TAG | (self.source.0 << Self::INDEX_BITS) | self.index as u64
    }

    pub fn from_key(key: u64) -> Option<Self> {
        (key & Self::TAG != 0).then_some(Self {
            source: LineId((key & !Self::TAG) >> Self::INDEX_BITS),
            index: (key & ((1 << Self::INDEX_BITS) - 1)) as usize,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownRow {
    /// A row of the Document.
    Line(usize),
    Made(MadeRow),
}

#[derive(Debug)]
struct PlacedRun {
    source: LineId,
    lines_above: usize,
    first: usize,
    height: usize,
}

/// Made runs between the shown Lines.
#[derive(Debug, Default)]
pub(crate) struct MadeRows {
    runs: HashMap<LineId, MadeRun>,
    open: HashSet<LineId>,
    placed: Vec<PlacedRun>,
    placed_by_source: HashMap<LineId, usize>,
    height: usize,
}

impl MadeRows {
    pub fn set(&mut self, runs: Vec<MadeRun>) {
        self.runs = runs.into_iter().map(|run| (run.source, run)).collect();
    }

    pub fn close_all(&mut self) {
        self.open.clear();
    }

    pub fn set_open(&mut self, source: LineId, open: bool) -> bool {
        if open {
            self.open.insert(source)
        } else {
            self.open.remove(&source)
        }
    }

    pub fn fold_state(&self, source: LineId) -> FoldState {
        match self.runs.get(&source) {
            Some(run) if run.count > 0 => {
                if self.open.contains(&source) {
                    FoldState::Unfolded
                } else {
                    FoldState::Folded
                }
            }
            _ => FoldState::NotRunFirst,
        }
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// `shown_lines` are the shown rows of the Document in order. A source that isn't shown hides its run.
    pub fn place(&mut self, model: &LineTableModel, shown_lines: &[usize]) {
        self.placed.clear();
        for run in self.open.iter().filter_map(|source| self.runs.get(source)) {
            let Some(row) = model.row_of(run.source) else {
                continue;
            };
            if shown_lines.binary_search(&row).is_err() {
                continue;
            }
            let last = model.row_of(run.last).unwrap_or(row);
            self.placed.push(PlacedRun {
                source: run.source,
                lines_above: shown_lines.partition_point(|&shown| shown <= last),
                first: 0,
                height: run.count,
            });
        }
        self.placed.sort_unstable_by_key(|run| run.lines_above);
        self.placed_by_source.clear();
        self.height = 0;
        for (at, run) in self.placed.iter_mut().enumerate() {
            run.first = run.lines_above + self.height;
            self.height += run.height;
            self.placed_by_source.insert(run.source, at);
        }
    }

    /// The made row at `row`, or which of the shown Lines is there.
    pub fn at(&self, row: usize) -> Result<MadeRow, usize> {
        let above = self.placed.partition_point(|run| run.first <= row);
        let Some(run) = above.checked_sub(1).map(|at| &self.placed[at]) else {
            return Err(row);
        };
        let below = row - run.first;
        if below < run.height {
            Ok(MadeRow {
                source: run.source,
                index: below,
            })
        } else {
            Err(run.lines_above + below - run.height)
        }
    }

    pub fn row_of_line(&self, shown_line: usize) -> usize {
        let above = self
            .placed
            .partition_point(|run| run.lines_above <= shown_line);
        match above.checked_sub(1).map(|at| &self.placed[at]) {
            Some(run) => run.first + run.height + shown_line - run.lines_above,
            None => shown_line,
        }
    }

    pub fn row_of(&self, row: MadeRow) -> Option<usize> {
        let run = &self.placed[*self.placed_by_source.get(&row.source)?];
        (row.index < run.height).then_some(run.first + row.index)
    }
}
