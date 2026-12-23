use std::collections::{HashMap, HashSet};

use hikari_subtitle::LineId;

use crate::made_rows::ShownRow;
use crate::model::{LineFilterModel, LineTableModel, RowKind};

/// Source-control diff status for a Grid row (#1562 / #1667 hook).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SourceControlMark {
    #[default]
    None,
    Added,
    Changed,
    Removed,
    ReviewThread,
}

/// Optional per-row decorations fed into the minimap without coupling to sibling panels.
#[derive(Debug, Clone, Default)]
pub struct MinimapExternalMarks {
    pub source_control: HashMap<LineId, SourceControlMark>,
    pub problems: HashMap<LineId, u8>,
    pub search_hits: HashSet<LineId>,
}

/// Aggregated flags for one vertical pixel bucket in the Grid minimap (#1667).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MinimapBucket {
    pub has_dialogue: bool,
    pub has_comment: bool,
    pub has_selected: bool,
    pub has_active: bool,
    pub has_playing_frame: bool,
    pub has_group_header: bool,
    pub has_folded_run: bool,
    pub has_generated: bool,
    pub has_karaoke_block: bool,
    pub has_included: bool,
    pub has_bookmark: bool,
    pub has_qc_note: bool,
    pub has_plugin_mark: bool,
    pub has_overlap: bool,
    pub has_search_hit: bool,
    pub worst_problem: u8,
    pub source_control: SourceControlMark,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MinimapProjection {
    pub visible_row_count: usize,
    pub buckets: Vec<MinimapBucket>,
}

/// For each source row, whether it's a shown dialogue line that starts before an earlier one
/// ends, the rule of Select lines' "Overlapping lines".
pub fn overlapping_rows(model: &LineTableModel, filter: &LineFilterModel) -> Vec<bool> {
    let mut dialogue: Vec<(i64, i64, usize)> = (0..filter.row_count())
        .filter_map(|proxy_row| filter.source_row(proxy_row))
        .filter_map(|row| {
            let line = model.record_at(row).filter(|line| !line.comment)?;
            Some((
                line.start.value.microseconds(),
                line.end.value.microseconds(),
                row,
            ))
        })
        .collect();
    dialogue.sort_by_key(|&(start, _, _)| start);
    let mut shown_until = 0;
    let mut overlapping = vec![false; model.row_count()];
    for (start, end, row) in dialogue {
        if start >= shown_until {
            shown_until = end;
        } else {
            overlapping[row] = true;
        }
    }
    overlapping
}

impl MinimapProjection {
    /// Projects all visible rows of `filter` into `bucket_count` vertical buckets, without
    /// [`Self::mark_current`].
    pub fn build(
        model: &LineTableModel,
        filter: &LineFilterModel,
        bucket_count: usize,
        external: &MinimapExternalMarks,
        overlaps: &[bool],
    ) -> Self {
        let visible_row_count = filter.row_count();
        if visible_row_count == 0 || bucket_count == 0 {
            return Self {
                visible_row_count,
                buckets: Vec::new(),
            };
        }
        let mut buckets = vec![MinimapBucket::default(); bucket_count];
        for proxy_row in 0..visible_row_count {
            let bucket_idx = (proxy_row * bucket_count) / visible_row_count;
            let b = &mut buckets[bucket_idx];
            let source_row = match filter.shown_row(proxy_row) {
                Some(ShownRow::Line(row)) => row,
                Some(ShownRow::Made(_)) => {
                    b.has_generated = true;
                    continue;
                }
                None => continue,
            };
            match model.row_kind(source_row) {
                RowKind::Dialogue => b.has_dialogue = true,
                RowKind::Comment => b.has_comment = true,
                RowKind::GroupHeader => b.has_group_header = true,
                RowKind::FoldedRun => b.has_folded_run = true,
                RowKind::GeneratedLine => b.has_generated = true,
                RowKind::KaraokeBlock => b.has_karaoke_block = true,
                RowKind::IncludedLine => b.has_included = true,
            }
            if overlaps.get(source_row) == Some(&true) {
                b.has_overlap = true;
            }
            if let Some(rec) = model.record_at(source_row) {
                if rec.bookmark {
                    b.has_bookmark = true;
                }
                if !model.qc_notes_at(source_row).is_empty() {
                    b.has_qc_note = true;
                }
                if !model.row_marks_at(source_row).is_empty() {
                    b.has_plugin_mark = true;
                }
                if external.search_hits.contains(&rec.id) {
                    b.has_search_hit = true;
                }
                if let Some(&sev) = external.problems.get(&rec.id) {
                    b.worst_problem = b.worst_problem.max(sev);
                }
                if let Some(&sc) = external.source_control.get(&rec.id)
                    && sc != SourceControlMark::None
                {
                    b.source_control = sc;
                }
            }
        }
        Self {
            visible_row_count,
            buckets,
        }
    }

    /// Marks the selected Lines, the active one and those on the video's frame.
    pub fn mark_current(&mut self, model: &LineTableModel, filter: &LineFilterModel) {
        if self.buckets.is_empty() {
            return;
        }
        let bucket_of = |id: &LineId| {
            let row = filter.proxy_row(model.row_of(*id)?)?;
            Some(row * self.buckets.len() / self.visible_row_count)
        };
        let selection = model.selection();
        let selected: Vec<usize> = selection.selected.iter().filter_map(bucket_of).collect();
        let active = selection.active.as_ref().and_then(bucket_of);
        let on_frame = model.lines_on_frame().iter();
        let on_frame: Vec<usize> = on_frame.filter_map(bucket_of).collect();
        if let Some(at) = active {
            self.buckets[at].has_active = true;
        }
        for at in selected {
            self.buckets[at].has_selected = true;
        }
        for at in on_frame {
            self.buckets[at].has_playing_frame = true;
        }
    }
}
