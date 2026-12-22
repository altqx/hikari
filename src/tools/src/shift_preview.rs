use std::collections::BTreeSet;

use hikari_document::DocumentSession;
use hikari_subtitle::LineId;

use crate::shift_times::{ShiftPlan, ShiftedLine, shift_rule};

const SHOWN_ROWS: usize = 8;

/// How many changed lines each postprocessor rule moved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShiftRuleCounts {
    pub lead_in: usize,
    pub lead_out: usize,
    pub gap_closed: usize,
    pub overlap_closed: usize,
    pub snapped: usize,
}

/// What a panel shows of a [`ShiftPlan`] before it runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShiftPreview {
    pub changed: usize,
    pub total: usize,
    pub amount: i32,
    pub counts: ShiftRuleCounts,
    /// The selected lines, then other changed ones, in file order.
    pub rows: Vec<ShiftPreviewRow>,
    /// Changed lines that `rows` leaves out.
    pub more: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShiftPreviewRow {
    pub line: ShiftedLine,
    /// The line's text as it is now.
    pub text: Vec<u8>,
}

impl ShiftPreview {
    pub fn new(session: &DocumentSession, plan: &ShiftPlan) -> Self {
        let changed = || plan.lines.iter().filter(|l| l.changed());
        let with = |rules: u32| changed().filter(|l| l.rules & rules != 0).count();
        let rows = shown_lines_of(plan, &session.selection().selected);
        let changed_total = changed().count();
        let changed_shown = rows.iter().filter(|l| l.changed()).count();
        let document = session.document();
        Self {
            changed: changed_total,
            total: plan.lines.len(),
            amount: plan.amount,
            counts: ShiftRuleCounts {
                lead_in: with(shift_rule::LEAD_IN),
                lead_out: with(shift_rule::LEAD_OUT),
                gap_closed: with(shift_rule::GAP_CLOSED),
                overlap_closed: with(shift_rule::OVERLAP_CLOSED),
                snapped: with(shift_rule::SNAPPED_START | shift_rule::SNAPPED_END),
            },
            rows: rows
                .into_iter()
                .map(|line| ShiftPreviewRow {
                    text: document
                        .line(line.id)
                        .map(|l| l.text.to_vec())
                        .unwrap_or_default(),
                    line: line.clone(),
                })
                .collect(),
            more: changed_total - changed_shown,
        }
    }
}

fn shown_lines_of<'a>(plan: &'a ShiftPlan, selected: &BTreeSet<LineId>) -> Vec<&'a ShiftedLine> {
    let in_selection = plan.lines.iter().filter(|l| selected.contains(&l.id));
    let others = plan
        .lines
        .iter()
        .filter(|l| !selected.contains(&l.id) && l.changed());
    let mut rows: Vec<_> = in_selection.chain(others).take(SHOWN_ROWS).collect();
    rows.sort_by_key(|l| l.row);
    rows
}
