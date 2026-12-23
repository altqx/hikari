use std::collections::{HashMap, HashSet};

use hikari_hss::{HssChangeKind, HssDiffRow, HssFieldChange, HssId, diff_hss, parse_hss};

use crate::ass_diff::{
    AssDiff, AssLineSnapshot, ChangeKind, LineDiffKind, LineDiffRow, PropertyDiff, diff_ass_text,
};
use crate::history::line_of_block;

const MOST_BLOCK_LINES: usize = 12;
/// The fields that an [`AssLineSnapshot`] has too.
const LINE_FIELDS: [&str; 9] = [
    "start", "end", "style", "layer", "actor", "effect", "margins", "comment", ">",
];

/// What differs between two versions of an `.hss` file, with a row for each unchanged Line too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HssChanges {
    /// A moved Line is [`LineDiffKind::Changed`] with the same Line on both sides.
    pub shown: AssDiff,
    properties: Vec<HssDiffRow>,
    lines: Vec<Option<HssDiffRow>>,
}

struct Version<'a> {
    text: Vec<&'a str>,
    ids: Vec<HssId>,
    rows: HashMap<HssId, usize>,
    lines: Vec<AssLineSnapshot>,
}

impl<'a> Version<'a> {
    fn read(text: &'a str) -> Self {
        let blocks = parse_hss(text.as_bytes()).document.blocks;
        let (ids, lines): (Vec<HssId>, _) = blocks.iter().filter_map(line_of_block).unzip();
        let numbered = ids.iter().cloned().enumerate().rev();
        Self {
            text: text.lines().collect(),
            rows: numbered.map(|(row, id)| (id, row)).collect(),
            ids,
            lines,
        }
    }

    fn row_of(&self, id: &HssId) -> Option<usize> {
        self.rows.get(id).copied()
    }

    /// The head of the block at `line`, counted from 1, and the text under it.
    fn block_at(&self, line: usize) -> (&'a str, String) {
        let mut lines = self.text.iter().skip(line.saturating_sub(1)).copied();
        let head = lines.next().unwrap_or_default();
        let under: Vec<&str> = lines
            .take_while(|line| !line.is_empty() && !line.starts_with('['))
            .take(MOST_BLOCK_LINES)
            .collect();
        (head, under.join("\n"))
    }
}

impl HssChanges {
    /// `None` when the two can't be compared by block.
    pub fn new(old: &[u8], new: &[u8]) -> Option<Self> {
        let rows = diff_hss(old, new).ok()?.rows;
        let (old, new) = (
            std::str::from_utf8(old).ok()?,
            std::str::from_utf8(new).ok()?,
        );
        let (old, new) = (Version::read(old), Version::read(new));
        let mut changes = Self {
            shown: AssDiff::default(),
            properties: Vec::new(),
            lines: Vec::new(),
        };
        let changed: HashSet<usize> = rows.iter().filter_map(|row| row.new_row).collect();
        let mut next = 0;
        for row in rows {
            let until = match (row.old_row, row.new_row) {
                (_, Some(at)) => at,
                (Some(at), None) => {
                    let before = old.ids[..at].iter().rev();
                    before
                        .filter_map(|id| new.row_of(id))
                        .next()
                        .map_or(0, |at| at + 1)
                }
                (None, None) => {
                    changes.push_properties(&old, &new, row);
                    continue;
                }
            };
            for at in next..until {
                if !changed.contains(&at) {
                    changes.push_unchanged(&old, &new, at);
                }
            }
            next = next.max(until);
            changes.push_line(&old, &new, row);
        }
        for at in next..new.lines.len() {
            if !changed.contains(&at) {
                changes.push_unchanged(&old, &new, at);
            }
        }
        Some(changes)
    }

    /// The change of the block that a row of [`AssDiff::properties`] belongs to.
    pub fn of_property(&self, index: usize) -> Option<&HssDiffRow> {
        self.properties.get(index)
    }

    /// The change that a row of [`AssDiff::lines`] shows.
    pub fn of_line(&self, index: usize) -> Option<&HssDiffRow> {
        self.lines.get(index)?.as_ref()
    }

    /// The changed fields of that Line which an [`AssLineSnapshot`] doesn't have.
    pub fn other_fields(&self, index: usize) -> impl Iterator<Item = &HssFieldChange> {
        let fields = self.of_line(index).map(|row| &row.fields);
        let fields = fields.into_iter().flatten();
        fields.filter(|field| !LINE_FIELDS.contains(&field.name.as_str()))
    }

    fn push_unchanged(&mut self, old: &Version<'_>, new: &Version<'_>, at: usize) {
        let line = &new.lines[at];
        self.shown.lines.push(LineDiffRow {
            kind: LineDiffKind::Unchanged,
            old_index: old.row_of(&new.ids[at]),
            new_index: Some(at),
            old_line: Some(line.clone()),
            new_line: Some(line.clone()),
            changed_fields: Vec::new(),
            text_spans: Vec::new(),
        });
        self.lines.push(None);
    }

    fn push_line(&mut self, old: &Version<'_>, new: &Version<'_>, row: HssDiffRow) {
        let old_line = row.old_row.and_then(|at| old.lines.get(at)).cloned();
        let new_line = row.new_row.and_then(|at| new.lines.get(at)).cloned();
        let both = old_line.as_ref().zip(new_line.as_ref());
        self.shown.lines.push(LineDiffRow {
            kind: match row.kind {
                HssChangeKind::Added => LineDiffKind::Added,
                HssChangeKind::Removed => LineDiffKind::Removed,
                HssChangeKind::Changed | HssChangeKind::Moved => LineDiffKind::Changed,
            },
            old_index: row.old_row,
            new_index: row.new_row,
            changed_fields: both
                .map(|(old, new)| old.changed_fields(new))
                .unwrap_or_default(),
            text_spans: both
                .filter(|(old, new)| old.text != new.text)
                .map(|(old, new)| diff_ass_text(&old.text, &new.text))
                .unwrap_or_default(),
            old_line,
            new_line,
        });
        self.lines.push(Some(row));
    }

    fn push_properties(&mut self, old: &Version<'_>, new: &Version<'_>, row: HssDiffRow) {
        let before = row.old_text_line.map(|line| old.block_at(line));
        let after = row.new_text_line.map(|line| new.block_at(line));
        let of_file = new.text.first().copied().unwrap_or_default();
        let block = after.as_ref().or(before.as_ref());
        let head = block.map_or(of_file, |(head, _)| *head);
        let kind = match row.kind {
            HssChangeKind::Added => ChangeKind::Added,
            HssChangeKind::Removed => ChangeKind::Removed,
            HssChangeKind::Changed | HssChangeKind::Moved => ChangeKind::Changed,
        };
        let property = |key: &str, old_value, new_value| PropertyDiff {
            section: head.to_owned(),
            key: key.to_owned(),
            kind,
            old_value,
            new_value,
        };
        if row.fields.is_empty() {
            let is_same = kind == ChangeKind::Changed;
            let text = |block: Option<(&str, String)>| block.map(|(_, text)| text);
            let (before, after) = (text(before.clone()), text(after.clone()));
            let property = property("", before.filter(|_| !is_same), after.filter(|_| !is_same));
            self.shown.properties.push(property);
            self.properties.push(row);
            return;
        }
        for field in &row.fields {
            let property = property(&field.name, field.old.clone(), field.new.clone());
            self.shown.properties.push(property);
            self.properties.push(row.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use hikari_hss::stage_row;

    use super::*;

    const HEAD: &str = "HikariSub Source 1\n\n[style Default]\nfont: 50 Arial\n\n";

    fn line(id: &str, second: usize, text: &str) -> String {
        format!(
            "@{id} {second} {}\nstyle: Default\n> {text}\n\n",
            second + 1
        )
    }

    #[test]
    fn lines_show_between_unchanged_ones_and_stage_by_their_own_block() {
        let [a, b, c, d] = ["aaaaaaaa", "bbbbbbbb", "cccccccc", "dddddddd"];
        let old = HEAD.to_owned() + &line(a, 1, "One") + &line(b, 3, "Two") + &line(c, 5, "Three");
        let new = HEAD.replace("50", "60")
            + &line(a, 1, "One")
            + &line(c, 5, "Three!").replace("style: Default\n", "style: Default\nspeaker: Ana\n")
            + &line(d, 7, "Four");
        let changes = HssChanges::new(old.as_bytes(), new.as_bytes()).unwrap();
        let kinds: Vec<_> = changes.shown.lines.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            [
                LineDiffKind::Unchanged,
                LineDiffKind::Removed,
                LineDiffKind::Changed,
                LineDiffKind::Added,
            ]
        );
        let property = &changes.shown.properties[0];
        assert_eq!(property.section, "[style Default]");
        assert_eq!(property.old_value.as_deref(), Some("50 Arial"));

        let others: Vec<_> = changes.other_fields(2).map(|field| &*field.name).collect();
        assert_eq!(others, ["speaker"]);
        assert!(changes.of_line(0).is_none());
        let removed = changes.of_line(1).unwrap();
        let staged = stage_row(old.as_bytes(), new.as_bytes(), removed).unwrap();
        assert!(!staged.contains("Two") && staged.contains("50 Arial"));
    }
}
