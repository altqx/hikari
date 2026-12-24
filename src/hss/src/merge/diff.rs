use crate::merge::order::{Weave, moved_keys};
use crate::merge::side::Side;
use crate::merge::units::{HEAD, SYLLABLES, Unit, changed_keys, changed_syllables};
use crate::merge::{BlockKey, HssMergeRefusal};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HssChangeKind {
    Added,
    Removed,
    Changed,
    /// Only its place changed.
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HssFieldChange {
    pub name: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HssDiffRow {
    pub key: BlockKey,
    pub kind: HssChangeKind,
    /// The changed fields of a block that both versions have. Empty when only its layout changed.
    pub fields: Vec<HssFieldChange>,
    /// The row among Lines and karaoke, counted from 0.
    pub old_row: Option<usize>,
    pub new_row: Option<usize>,
    /// The text line of the block's head, counted from 1.
    pub old_text_line: Option<usize>,
    pub new_text_line: Option<usize>,
}

/// The header fields and blocks that differ, in file order, with removed ones where they were.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HssDiff {
    pub rows: Vec<HssDiffRow>,
}

pub fn diff_hss(old: &[u8], new: &[u8]) -> Result<HssDiff, HssMergeRefusal> {
    let (old, new) = (Side::read(old)?, Side::read(new)?);
    let mut rows = header_rows(&old, &new);
    let moved = moved_keys(&old.order, &new.order);
    let all: HashSet<BlockKey> = old.order.iter().chain(&new.order).cloned().collect();
    let order = Weave {
        ours: &old.order,
        theirs: &new.order,
        kept: &all,
        taken_from_theirs: &moved,
    }
    .keys(|_| false, |_, _| false);
    for key in order {
        let (before, after) = (old.entries.get(&key), new.entries.get(&key));
        let mut fields = Vec::new();
        let kind = match (before, after) {
            (None, _) => HssChangeKind::Added,
            (_, None) => HssChangeKind::Removed,
            (Some(a), Some(b)) if a.source != b.source => {
                fields = field_changes(&a.units(), &b.units());
                HssChangeKind::Changed
            }
            _ if moved.contains(&key) => HssChangeKind::Moved,
            _ => continue,
        };
        rows.push(HssDiffRow {
            key,
            kind,
            fields,
            old_row: before.and_then(|e| e.row),
            new_row: after.and_then(|e| e.row),
            old_text_line: before.map(|e| e.text_line),
            new_text_line: after.map(|e| e.text_line),
        });
    }
    Ok(HssDiff { rows })
}

/// `old` with only the change that `row` of [`diff_hss`] shows.
pub fn stage_row(old: &[u8], new: &[u8], row: &HssDiffRow) -> Result<String, HssMergeRefusal> {
    let (old, new) = (Side::read(old)?, Side::read(new)?);
    if let BlockKey::Header(key) = &row.key {
        return Ok(join(
            &staged_header(&old, &new, key),
            &old,
            &old.order,
            None,
        ));
    }
    let one = HashSet::from([row.key.clone()]);
    let mut kept: HashSet<BlockKey> = old.order.iter().cloned().collect();
    match row.kind {
        HssChangeKind::Added => {
            kept.insert(row.key.clone());
        }
        HssChangeKind::Removed => {
            kept.remove(&row.key);
        }
        HssChangeKind::Changed | HssChangeKind::Moved => {}
    }
    let nothing = HashSet::new();
    let order = Weave {
        ours: &old.order,
        theirs: &new.order,
        kept: &kept,
        taken_from_theirs: if row.kind == HssChangeKind::Moved {
            &one
        } else {
            &nothing
        },
    }
    .keys(|_| false, |_, _| false);
    let replaced = matches!(row.kind, HssChangeKind::Added | HssChangeKind::Changed)
        .then(|| Some((&row.key, new.entries.get(&row.key)?.source.as_str())))
        .flatten();
    Ok(join(&old.header_source, &old, &order, replaced))
}

fn join(
    header: &str,
    side: &Side,
    order: &[BlockKey],
    replaced: Option<(&BlockKey, &str)>,
) -> String {
    let mut out = header.to_owned();
    for key in order {
        let source = match replaced {
            Some((changed, source)) if changed == key => Some(source),
            _ => side.entries.get(key).map(|entry| entry.source.as_str()),
        };
        if let Some(source) = source {
            out.push('\n');
            out.push_str(source);
        }
    }
    out
}

fn staged_header(old: &Side, new: &Side, key: &str) -> String {
    if old.header == new.header {
        return new.header_source.clone();
    }
    let keys = |units: &[Unit]| units.iter().map(|u| u.key.clone()).collect::<Vec<_>>();
    let find = |units: &[Unit], key: &str| units.iter().find(|u| u.key == key).cloned();
    let (old_keys, new_keys) = (keys(&old.header), keys(&new.header));
    let mut kept: HashSet<String> = old_keys.iter().cloned().collect();
    let changed = find(&new.header, key);
    if changed.is_some() {
        kept.insert(key.to_owned());
    } else {
        kept.remove(key);
    }
    Weave {
        ours: &old_keys,
        theirs: &new_keys,
        kept: &kept,
        taken_from_theirs: &HashSet::new(),
    }
    .keys(|_| false, |_, _| false)
    .iter()
    .filter_map(|k| {
        if k == key {
            changed.clone()
        } else {
            find(&old.header, k)
        }
    })
    .map(|unit| unit.text)
    .collect()
}

fn header_rows(old: &Side, new: &Side) -> Vec<HssDiffRow> {
    let mut changes = field_changes(&old.header, &new.header);
    if changes.is_empty() && old.header_source != new.header_source {
        changes.push(HssFieldChange {
            name: HEAD.to_owned(),
            old: None,
            new: None,
        });
    }
    changes
        .into_iter()
        .map(|field| HssDiffRow {
            key: BlockKey::Header(field.name.clone()),
            kind: match (&field.old, &field.new) {
                (None, Some(_)) => HssChangeKind::Added,
                (Some(_), None) => HssChangeKind::Removed,
                _ => HssChangeKind::Changed,
            },
            fields: vec![field],
            old_row: None,
            new_row: None,
            old_text_line: None,
            new_text_line: None,
        })
        .collect()
}

fn field_changes(old: &[Unit], new: &[Unit]) -> Vec<HssFieldChange> {
    let value = |units: &[Unit], key: &str| units.iter().find(|u| u.key == key).map(Unit::value);
    changed_keys(old, new)
        .into_iter()
        .map(|name| {
            let (old, new) = (value(old, &name), value(new, &name));
            let (old, new) = match (old, new) {
                (Some(old), Some(new)) if name == SYLLABLES => changed_syllables(&old, &new),
                both => both,
            };
            HssFieldChange { name, old, new }
        })
        .collect()
}
