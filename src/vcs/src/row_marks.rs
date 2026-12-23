use hikari_subtitle::{Document, LineId, SharedLine};

use crate::ass_diff::{
    AssLineSnapshot, LineDiffKind, LineField, diff_lines_q875, line_snapshot_from_doc,
};

/// The source of these marks among all marks of the Grid.
pub const VCS_ROW_MARKS_SOURCE: &str = "vcs.diff";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowChangeKind {
    Added,
    Changed(Vec<LineField>),
    /// This many Lines are gone from just before the row.
    RemovedAbove(usize),
    /// This many Lines are gone from after the row, which is the last.
    RemovedBelow(usize),
}

/// How a Line differs from an earlier version of its document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowChange {
    pub line: LineId,
    pub kind: RowChangeKind,
}

/// What changed in the Lines of `now` since `before`, in the order of its rows. `in_hundredths`
/// ignores what times lose in an `.ass` file.
pub fn rows_since(
    before: &Document<SharedLine>,
    now: &Document<SharedLine>,
    in_hundredths: bool,
) -> Vec<RowChange> {
    let ids: Vec<LineId> = now.lines().map(|line| line.id).collect();
    let rows = diff_lines_q875(
        &snapshots(before, in_hundredths),
        &snapshots(now, in_hundredths),
    );
    let mut changes = Vec::new();
    let mut removed = 0;
    for row in rows {
        let Some(line) = row.new_index.map(|index| ids[index]) else {
            removed += 1;
            continue;
        };
        if removed > 0 {
            let kind = RowChangeKind::RemovedAbove(std::mem::take(&mut removed));
            changes.push(RowChange { line, kind });
        }
        let kind = match row.kind {
            LineDiffKind::Added => RowChangeKind::Added,
            LineDiffKind::Changed => RowChangeKind::Changed(row.changed_fields),
            LineDiffKind::Unchanged | LineDiffKind::Removed => continue,
        };
        changes.push(RowChange { line, kind });
    }
    if let Some(&line) = ids.last().filter(|_| removed > 0) {
        let kind = RowChangeKind::RemovedBelow(removed);
        changes.push(RowChange { line, kind });
    }
    changes
}

pub(crate) fn snapshots(
    document: &Document<SharedLine>,
    in_hundredths: bool,
) -> Vec<AssLineSnapshot> {
    let as_saved = |us: i64| {
        if in_hundredths {
            us / 10_000 * 10_000
        } else {
            us
        }
    };
    let lines = document.lines().map(|line| {
        let line = line_snapshot_from_doc(b"", line);
        AssLineSnapshot {
            start_us: as_saved(line.start_us),
            end_us: as_saved(line.end_us),
            ..line
        }
    });
    lines.collect()
}

#[cfg(test)]
mod tests {
    use hikari_subtitle::DocumentTime;

    use super::*;

    const HEADER: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

    fn document(lines: &[(u32, &str)]) -> Document<SharedLine> {
        let mut text = HEADER.to_owned();
        for (second, line) in lines {
            text += &format!(
                "Dialogue: 0,0:00:{second:02}.00,0:00:{second:02}.50,Default,,0,0,0,,{line}\n"
            );
        }
        Document::new(hikari_ass::load_ass(text.as_bytes()).document)
    }

    #[test]
    fn rows_say_what_changed_and_where_lines_are_gone() {
        let before = document(&[
            (1, "one"),
            (2, "two"),
            (3, "three"),
            (4, "four"),
            (5, "five"),
        ]);
        let now = document(&[(1, "one!"), (3, "three"), (4, "four"), (9, "new")]);
        let ids: Vec<LineId> = now.lines().map(|line| line.id).collect();
        let changes = rows_since(&before, &now, true);
        let changes: Vec<_> = changes
            .into_iter()
            .map(|change| (ids.iter().position(|id| *id == change.line), change.kind))
            .collect();
        assert_eq!(
            changes,
            [
                (Some(0), RowChangeKind::Changed(vec![LineField::Text])),
                (Some(1), RowChangeKind::RemovedAbove(1)),
                (Some(3), RowChangeKind::RemovedAbove(1)),
                (Some(3), RowChangeKind::Added),
            ]
        );

        let cut = document(&[(1, "one"), (2, "two"), (3, "three")]);
        let changes = rows_since(&before, &cut, true);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, RowChangeKind::RemovedBelow(2));
    }

    #[test]
    fn a_time_finer_than_the_file_can_hold_is_no_change() {
        let before = document(&[(1, "one")]);
        let mut now = before.clone();
        now.update_lines(|line| {
            let mut line = (**line.as_arc()).clone();
            line.start.value = DocumentTime::from_microseconds(1_004_000);
            Some(SharedLine::new(line))
        });
        assert!(rows_since(&before, &now, true).is_empty());
        assert_eq!(rows_since(&before, &now, false).len(), 1);
    }
}
