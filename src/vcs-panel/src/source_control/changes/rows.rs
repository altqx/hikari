use std::collections::BTreeSet;
use std::ops::Range;

use hikari_vcs::{AssDiff, LineDiffKind, TextHunk};

/// How many unchanged rows stay around each change.
const CONTEXT: usize = 3;

/// One line of text on each side. A side is `None` where the other one has a line more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct TextRow {
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub hunk: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum Row {
    Heading {
        section: String,
        source_line: Option<usize>,
    },
    Property(usize),
    Style(usize),
    Line(usize),
    Text(TextRow),
    /// Unchanged rows that open on a click.
    Fold(Range<usize>),
    /// What is said about the row above, by its place in the shown remarks.
    Remark(usize),
}

impl Row {
    pub fn is_change(&self, diff: Option<&AssDiff>) -> bool {
        match self {
            Self::Property(_) | Self::Style(_) => true,
            Self::Line(index) => {
                diff.is_some_and(|diff| diff.lines[*index].kind != LineDiffKind::Unchanged)
            }
            Self::Text(row) => row.hunk.is_some(),
            Self::Heading { .. } | Self::Fold(_) | Self::Remark(_) => false,
        }
    }
}

/// The next or previous one of `starts` from `at`, around the ends.
pub(in super::super) fn step(starts: &[usize], at: Option<usize>, is_next: bool) -> Option<usize> {
    let found = if is_next {
        let later = starts.iter().find(|&&start| Some(start) > at);
        later.or(starts.first())
    } else {
        let before = at.unwrap_or(0);
        let earlier = starts.iter().rfind(|&&start| start < before);
        earlier.or(starts.last())
    };
    found.copied()
}

enum Run {
    Shown(usize),
    Folded(Range<usize>),
}

fn fold(kept: &[bool], opened: &BTreeSet<usize>) -> Vec<Run> {
    let mut near = vec![false; kept.len()];
    let kept = kept.iter().enumerate().filter(|(_, is_kept)| **is_kept);
    for (index, _) in kept {
        let until = (index + CONTEXT + 1).min(near.len());
        near[index.saturating_sub(CONTEXT)..until].fill(true);
    }
    let mut runs = Vec::new();
    let mut index = 0;
    while index < near.len() {
        let end = (index..near.len()).find(|i| near[*i]).unwrap_or(near.len());
        if end - index > 1 && !opened.contains(&index) {
            runs.push(Run::Folded(index..end));
        } else {
            runs.extend((index..end).map(Run::Shown));
        }
        let next = (end..near.len()).find(|i| !near[*i]).unwrap_or(near.len());
        runs.extend((end..next).map(Run::Shown));
        index = next;
    }
    runs
}

/// `is_kept` says which unchanged Lines to show too, by their place in [`AssDiff::lines`].
pub(in super::super) fn line_rows(
    diff: &AssDiff,
    opened: &BTreeSet<usize>,
    is_kept: impl Fn(usize) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut section = None;
    let mut under = |rows: &mut Vec<Row>, name: &str, source_line: Option<usize>| {
        if section.as_deref() != Some(name) {
            rows.push(Row::Heading {
                section: name.to_owned(),
                source_line,
            });
            section = Some(name.to_owned());
        }
    };
    for (index, property) in diff.properties.iter().enumerate() {
        under(&mut rows, &property.section, property.source_line);
        rows.push(Row::Property(index));
    }
    for (index, style) in diff.styles.iter().enumerate() {
        under(&mut rows, &style.section, None);
        rows.push(Row::Style(index));
    }
    let lines = diff.lines.iter().enumerate();
    let kept: Vec<bool> = lines
        .map(|(index, line)| line.kind != LineDiffKind::Unchanged || is_kept(index))
        .collect();
    rows.extend(fold(&kept, opened).into_iter().map(|run| match run {
        Run::Shown(index) => Row::Line(index),
        Run::Folded(range) => Row::Fold(range),
    }));
    rows
}

/// The rows of two texts of `old_len` lines and of whatever the hunks make of them. Side by side,
/// a hunk's removed and added lines share rows. `is_kept` says which unchanged rows to show too.
pub(in super::super) fn text_rows(
    hunks: &[TextHunk],
    old_len: usize,
    is_side_by_side: bool,
    opened: &BTreeSet<usize>,
    is_kept: impl Fn(&TextRow) -> bool,
) -> Vec<Row> {
    let unchanged = |old: Range<usize>, new: usize| {
        old.enumerate().map(move |(at, old)| TextRow {
            old: Some(old),
            new: Some(new + at),
            hunk: None,
        })
    };
    let mut all: Vec<TextRow> = Vec::new();
    let (mut old, mut new) = (0, 0);
    for (index, hunk) in hunks.iter().enumerate() {
        all.extend(unchanged(old..hunk.old.start, new));
        let row = |old, new| TextRow {
            old,
            new,
            hunk: Some(index),
        };
        if is_side_by_side {
            for at in 0..hunk.old.len().max(hunk.new.len()) {
                all.push(row(hunk.old.clone().nth(at), hunk.new.clone().nth(at)));
            }
        } else {
            all.extend(hunk.old.clone().map(|old| row(Some(old), None)));
            all.extend(hunk.new.clone().map(|new| row(None, Some(new))));
        }
        (old, new) = (hunk.old.end, hunk.new.end);
    }
    all.extend(unchanged(old..old_len, new));

    let rows = all.iter();
    let kept: Vec<bool> = rows.map(|row| row.hunk.is_some() || is_kept(row)).collect();
    let runs = fold(&kept, opened).into_iter();
    runs.map(|run| match run {
        Run::Shown(index) => Row::Text(all[index].clone()),
        Run::Folded(range) => Row::Fold(range),
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(rows: &[Row]) -> Vec<String> {
        let number = |side: Option<usize>| side.map_or("-".to_owned(), |line| line.to_string());
        rows.iter()
            .map(|row| match row {
                Row::Text(row) => format!("{} {}", number(row.old), number(row.new)),
                Row::Fold(range) => format!("{range:?}"),
                row => format!("{row:?}"),
            })
            .collect()
    }

    #[test]
    fn far_rows_fold_and_each_side_keeps_its_own_numbers() {
        let hunks = [
            TextHunk {
                old: 5..5,
                new: 5..7,
            },
            TextHunk {
                old: 10..12,
                new: 12..13,
            },
        ];
        let closed = BTreeSet::new();
        assert_eq!(
            shown(&text_rows(&hunks, 20, true, &closed, |_| false)),
            [
                "0..2", "2 2", "3 3", "4 4", "- 5", "- 6", "5 7", "6 8", "7 9", "8 10", "9 11",
                "10 12", "11 -", "12 13", "13 14", "14 15", "17..22",
            ]
        );
        let inline = text_rows(&hunks, 20, false, &BTreeSet::from([0]), |_| false);
        let inline = shown(&inline);
        assert_eq!(inline[..3], ["0 0", "1 1", "2 2"]);
        assert_eq!(inline[12..15], ["10 -", "11 -", "- 12"]);
        let with_a_remark = text_rows(&hunks, 20, true, &closed, |row| row.old == Some(19));
        assert_eq!(
            shown(&with_a_remark)[16..],
            ["15 16", "16 17", "17 18", "18 19", "19 20"]
        );
    }
}
