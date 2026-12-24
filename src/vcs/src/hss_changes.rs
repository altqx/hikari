use std::collections::{HashMap, HashSet};

use hikari_hss::{
    BlockKey, HssBlock, HssChangeKind, HssDiffRow, HssFieldChange, HssId, diff_hss, parse_hss,
};

use crate::ass_diff::{
    AssDiff, AssLineSnapshot, ChangeKind, LineDiffKind, LineDiffRow, PropertyDiff, diff_ass_text,
};
use crate::history::line_of_block;

const MOST_BLOCK_LINES: usize = 12;
const WAS: &str = "was-";
/// The fields of a `[change]` block that only say which generated Line it is about.
const WHOSE_LINE: [&str; 5] = ["source", "by", "node", "unit", "source-times"];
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
    /// The source of each `[change]` block, by its id.
    sources: HashMap<HssId, HssId>,
}

impl<'a> Version<'a> {
    fn read(text: &'a str) -> Self {
        let blocks = parse_hss(text.as_bytes()).document.blocks;
        let (ids, lines): (Vec<HssId>, _) = blocks.iter().filter_map(line_of_block).unzip();
        let sources = blocks.iter().filter_map(|block| match block {
            HssBlock::Change(change) => Some((change.id.clone(), change.source.clone())),
            _ => None,
        });
        let sources = sources.collect();
        let numbered = ids.iter().cloned().enumerate().rev();
        Self {
            text: text.lines().collect(),
            rows: numbered.map(|(row, id)| (id, row)).collect(),
            ids,
            lines,
            sources,
        }
    }

    fn row_of(&self, id: &HssId) -> Option<usize> {
        self.rows.get(id).copied()
    }

    fn source_line_of(&self, key: &BlockKey) -> Option<usize> {
        let BlockKey::Id(id) = key else {
            return None;
        };
        self.row_of(self.sources.get(id)?)
    }

    fn change_at(&self, line: usize) -> Fields<'a> {
        let under = self.text.iter().skip(line).copied();
        let under = under.take_while(|line| !line.is_empty() && !line.starts_with('['));
        let fields = under.filter(|line| !line.starts_with('#'));
        let fields = fields.map(|line| match line.strip_prefix('>') {
            Some(text) => ("text", text.strip_prefix(' ').unwrap_or(text)),
            None => {
                let (key, value) = line.split_once(':').unwrap_or((line, ""));
                (key, value.trim_start())
            }
        });
        Fields(fields.collect())
    }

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

/// The fields of a `[change]` block, in its order.
struct Fields<'a>(Vec<(&'a str, &'a str)>);

impl<'a> Fields<'a> {
    fn value(&self, key: &str) -> Option<&'a str> {
        let (_, value) = self.0.iter().find(|(known, _)| *known == key)?;
        Some(value)
    }

    fn made(&self, key: &str) -> Option<&'a str> {
        self.value(&format!("{WAS}{key}"))
    }
}

/// What a `[change]` block did to its generated Line before and after. Without the block, the Line is as it was made.
fn values_changed(old: Option<&Fields<'_>>, new: Option<&Fields<'_>>) -> Vec<HssFieldChange> {
    let is_whole = old.is_none() || new.is_none();
    let fields = [new, old].into_iter().flatten().flat_map(|side| &side.0);
    let mut seen = HashSet::new();
    let keys = fields.map(|(key, _)| *key).filter(|key| {
        let is_shown = !key.starts_with(WAS) && !(is_whole && WHOSE_LINE.contains(key));
        is_shown && seen.insert(*key)
    });
    let value = |side: Option<&Fields<'_>>, other: Option<&Fields<'_>>, key: &str| {
        let value = side.and_then(|side| side.value(key));
        let value = value.or_else(|| other?.made(key));
        value.map(str::to_owned)
    };
    let values = keys.map(|key| HssFieldChange {
        name: key.to_owned(),
        old: value(old, new, key),
        new: value(new, old, key),
    });
    values.filter(|field| field.old != field.new).collect()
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
        let source_line = new.source_line_of(&row.key);
        let source_line = source_line.or_else(|| old.source_line_of(&row.key));
        let property = |key: &str, old_value, new_value| PropertyDiff {
            section: head.to_owned(),
            source_line,
            key: key.to_owned(),
            kind,
            old_value,
            new_value,
        };
        let is_change = matches!(&row.key, BlockKey::Id(id)
            if new.sources.contains_key(id) || old.sources.contains_key(id));
        let values = if is_change {
            let before = row.old_text_line.map(|line| old.change_at(line));
            let after = row.new_text_line.map(|line| new.change_at(line));
            values_changed(before.as_ref(), after.as_ref())
        } else {
            Vec::new()
        };
        let fields = if values.is_empty() {
            &row.fields
        } else {
            &values
        };
        if fields.is_empty() {
            let is_same = kind == ChangeKind::Changed;
            let text = |block: Option<(&str, String)>| block.map(|(_, text)| text);
            let (before, after) = (text(before.clone()), text(after.clone()));
            let property = property("", before.filter(|_| !is_same), after.filter(|_| !is_same));
            self.shown.properties.push(property);
            self.properties.push(row);
            return;
        }
        for field in fields {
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

    #[test]
    fn a_change_of_a_generated_line_says_its_line_and_what_became_of_each_value() {
        let file = |fields: &str| {
            let lines = line("aaaaaaaa", 1, "One") + &line("bbbbbbbb", 3, "Two");
            let place = "source: bbbbbbbb\nby: tttttttt\nat: syl 2\nunit: wo\n";
            let change = format!("[change cccccccc]\n{place}{fields}");
            HEAD.to_owned() + &lines + if fields.is_empty() { "" } else { &change }
        };
        let shown = |old: &str, new: &str| {
            let changes = HssChanges::new(old.as_bytes(), new.as_bytes()).unwrap();
            let rows = changes.shown.properties.into_iter().map(|row| {
                assert_eq!(row.section, "[change cccccccc]");
                assert_eq!(row.source_line, Some(1));
                let value = |value: Option<String>| value.unwrap_or("-".to_owned());
                format!(
                    "{}: {} > {}",
                    row.key,
                    value(row.old_value),
                    value(row.new_value)
                )
            });
            rows.collect::<Vec<_>>()
        };
        let first = file("start: -0.12\nwas-layer: 2\nlayer: 4\nwas-text: wo\n> WO\n");
        let second = file("start: -0.12\nwas-layer: 2\nlayer: 5\nwas-actor:\nactor: Ana\n");
        let added = [
            "at: - > syl 2",
            "start: - > -0.12",
            "layer: 2 > 4",
            "text: wo > WO",
        ];
        assert_eq!(shown(&file(""), &first), added);
        assert_eq!(
            shown(&first, &second),
            ["layer: 4 > 5", "actor:  > Ana", "text: WO > wo"]
        );
        assert_eq!(
            shown(&first, &file(""))[2..],
            ["layer: 4 > 2", "text: WO > wo"]
        );
        let made_anew = first.replace("was-layer: 2", "was-layer: 3");
        assert_eq!(shown(&first, &made_anew), ["was-layer: 2 > 3"]);
    }
}
