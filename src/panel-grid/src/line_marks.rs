use gpui::App;
use hikari_grid_core::GridColumn;
use hikari_seams::RowMarkKind;
use hikari_shell::ProblemsHandle;
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use crate::context_menu::OPEN_REVIEW_THREAD;
use crate::made_rows::SHOW_PROBLEMS;
use crate::view::GridView;

/// A mark of the number column that leads somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LineMark {
    Note,
    Problem,
    ReviewThread(String),
}

impl LineMark {
    pub(crate) fn opens(self, line: LineId) -> (&'static str, Value) {
        match self {
            Self::Note => (SHOW_PROBLEMS, json!({ "line": line.0, "notes": true })),
            Self::Problem => (SHOW_PROBLEMS, json!({ "line": line.0 })),
            Self::ReviewThread(thread) => (OPEN_REVIEW_THREAD, json!({ "thread": thread })),
        }
    }
}

/// The bars of the marks gutter from the top, `None` for one that leads nowhere.
fn bars_of(line: LineId, cx: &App) -> Vec<Option<LineMark>> {
    let Some(problems) = cx.try_global::<ProblemsHandle>() else {
        return Vec::new();
    };
    let problems = problems.0.read(cx);
    let problem = problems.worst_severity(line).map(|_| LineMark::Problem);
    let marks = problems.marks_for_line(line).iter();
    let others = marks.filter_map(|mark| match &mark.kind {
        RowMarkKind::RemovedAbove | RowMarkKind::RemovedBelow => None,
        RowMarkKind::ReviewThread { thread_id } => {
            Some(Some(LineMark::ReviewThread(thread_id.clone())))
        }
        RowMarkKind::Added | RowMarkKind::Changed | RowMarkKind::Noted { .. } => Some(None),
    });
    problem.map(Some).into_iter().chain(others).collect()
}

/// The mark pressed at `part`, 0 to 1 down the row; beside one that leads nowhere, the first that does.
fn mark_at(mut bars: Vec<Option<LineMark>>, part: f32) -> Option<LineMark> {
    let last = bars.len().checked_sub(1)?;
    let pressed = ((part * bars.len() as f32) as usize).min(last);
    bars[pressed]
        .take()
        .or_else(|| bars.into_iter().flatten().next())
}

impl GridView {
    pub(crate) fn review_thread_on(line: LineId, cx: &App) -> bool {
        let is_thread = |mark| matches!(mark, Some(LineMark::ReviewThread(_)));
        bars_of(line, cx).into_iter().any(is_thread)
    }

    pub(crate) fn has_problem(line: LineId, cx: &App) -> bool {
        bars_of(line, cx).contains(&Some(LineMark::Problem))
    }

    pub(crate) fn has_note(&self, line: LineId) -> bool {
        self.model.row_of(line).is_some_and(|row| {
            let source = self.model.source_row(row);
            !self.model.qc_notes_at(row).is_empty()
                || source.is_some_and(|source| !source.open_notes.is_empty())
        })
    }

    pub(crate) fn mark_at(&self, x: f32, y: f32, cx: &App) -> Option<(LineId, LineMark)> {
        let row = self.row_at(y)?;
        let column = self.layout.column_at(x)?;
        if self.layout.column(column) != Some(GridColumn::Number) {
            return None;
        }
        let line = self.model.line_at(self.filter.source_row(row)?)?;
        let cell = self.layout.cell_rect(row, column);
        let from_left = x - f32::from(cell.left());
        if from_left < self.layout.qc_gutter() && self.has_note(line) {
            return Some((line, LineMark::Note));
        }
        if from_left < f32::from(cell.size.width) - self.layout.marks_gutter() {
            return None;
        }
        let part = (y - f32::from(cell.top())) / f32::from(cell.size.height);
        Some((line, mark_at(bars_of(line, cx), part)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_opens_the_mark_under_it_or_else_the_one_that_leads_somewhere() {
        let thread = || LineMark::ReviewThread("t".into());
        let stacked = || vec![Some(LineMark::Problem), None, Some(thread())];
        assert_eq!(mark_at(stacked(), 0.1), Some(LineMark::Problem));
        assert_eq!(mark_at(stacked(), 0.5), Some(LineMark::Problem));
        assert_eq!(mark_at(stacked(), 1.0), Some(thread()));
        assert_eq!(mark_at(vec![None, Some(thread())], 0.0), Some(thread()));
        assert_eq!(mark_at(vec![None], 0.5), None);
        assert_eq!(mark_at(Vec::new(), 0.5), None);
    }
}
