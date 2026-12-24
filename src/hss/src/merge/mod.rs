mod diff;
mod order;
mod same_line;
mod sequence;
mod side;
mod units;

pub use diff::{HssChangeKind, HssDiff, HssDiffRow, HssFieldChange, diff_hss, stage_row};

use crate::diagnostics::HssSeverity;
use crate::generated_change::LineChange;
use crate::id::HssId;
use crate::merge::order::{Weave, moved_keys};
use crate::merge::same_line::match_changes_of_one_line;
use crate::merge::side::{Entry, Side, read_block, text, times};
use crate::merge::units::{BlockShape, HEAD, changed_keys, merge_units, units};
use crate::model::HssBlock;
use crate::parser::parse_hss;
use crate::writer::{encode_block, write_canonical_header};
use std::collections::HashSet;

/// What a block is matched by between versions of a file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BlockKey {
    /// One header field, by its key.
    Header(String),
    Id(HssId),
    Style(String),
    Mux,
    MuxTrack(String),
    MuxAttachment(String),
    Plugin(String),
    Ass,
    /// A block of a kind this version doesn't know.
    Unknown {
        kind: String,
        label: Option<String>,
    },
    /// A comment that stands alone, by its text and its number among equal ones.
    Comment {
        text: String,
        nth: usize,
    },
}

impl BlockKey {
    fn of(block: &HssBlock) -> Self {
        if let Some(id) = block.id() {
            return Self::Id(id.clone());
        }
        match block {
            HssBlock::Style(b) => Self::Style(b.name.clone()),
            HssBlock::MuxTrack(b) => Self::MuxTrack(b.key.clone()),
            HssBlock::MuxAttachment(b) => Self::MuxAttachment(b.name.clone()),
            HssBlock::Plugin(b) => Self::Plugin(b.plugin_id.clone()),
            HssBlock::Ass(_) => Self::Ass,
            HssBlock::Unknown(b) => Self::Unknown {
                kind: b.kind.clone(),
                label: b.label.clone(),
            },
            HssBlock::Comment(b) => Self::Comment {
                text: b.lines.join("\n"),
                nth: 1,
            },
            _ => Self::Mux,
        }
    }
}

/// Why a version can't be matched by block, so the file is left to a text merge or diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HssMergeRefusal {
    NewerVersion(u32),
    UnknownRequires(String),
    /// The first error, counted from 1.
    Errors {
        line: usize,
        column: usize,
    },
    /// Two blocks have the same id or name.
    RepeatedBlock {
        line: usize,
    },
}

/// One block, or one header field, that both sides changed differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HssConflict {
    pub key: BlockKey,
    /// The fields both sides changed differently. Empty when one side removed the block.
    pub fields: Vec<String>,
    /// The block's canonical text, or `None` where that version doesn't have it.
    pub base: Option<String>,
    /// The text that choosing ours gives: our fields, with every edit of theirs that doesn't conflict.
    pub ours: Option<String>,
    /// The text that choosing theirs gives, with every edit of ours that doesn't conflict.
    pub theirs: Option<String>,
    pub allows_both: bool,
    /// The row among Lines and karaoke, counted from 0.
    pub base_row: Option<usize>,
    pub ours_row: Option<usize>,
    pub theirs_row: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Ours,
    Theirs,
    /// Ours, then theirs under a new id.
    Both,
    /// The block or header field written by hand.
    Custom(String),
}

/// Why a merge can't be written, with the index of the conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HssResolutionError {
    Unanswered(usize),
    BothNotAllowed(usize),
    InvalidText(usize),
}

#[derive(Debug, Clone)]
enum Piece {
    Text(String),
    Conflict(usize),
}

/// The outcome of [`merge_hss`].
#[derive(Debug, Clone)]
pub struct HssMerge {
    pub conflicts: Vec<HssConflict>,
    /// Blocks and header fields that a side changed and that merged without a conflict.
    pub merged_alone: usize,
    header: Vec<Piece>,
    blocks: Vec<Piece>,
    ids: HashSet<HssId>,
}

impl HssMerge {
    pub fn is_clean(&self) -> bool {
        self.conflicts.is_empty()
    }

    pub fn render_resolved(
        &self,
        resolutions: &[Resolution],
    ) -> Result<String, HssResolutionError> {
        let mut ids = self.ids.clone();
        let mut answers = Vec::with_capacity(self.conflicts.len());
        for (index, conflict) in self.conflicts.iter().enumerate() {
            let resolution = resolutions
                .get(index)
                .ok_or(HssResolutionError::Unanswered(index))?;
            answers.push(match resolution {
                Resolution::Ours => conflict.ours.clone(),
                Resolution::Theirs => conflict.theirs.clone(),
                Resolution::Both => Some(
                    conflict
                        .both(&mut ids)
                        .ok_or(HssResolutionError::BothNotAllowed(index))?,
                ),
                Resolution::Custom(custom) => Some(
                    conflict
                        .custom(custom)
                        .ok_or(HssResolutionError::InvalidText(index))?,
                ),
            });
        }
        Ok(self.render(|index| answers[index].clone()))
    }

    /// The merged file with Git's markers around the conflicting blocks and header fields only.
    pub fn render_with_conflict_markers(
        &self,
        ours_label: &str,
        theirs_label: &str,
        marker_size: usize,
    ) -> String {
        let marker = |sign: &str, label: &str| {
            let line = format!("{} {label}", sign.repeat(marker_size));
            format!("{}\n", line.trim_end())
        };
        self.render(|index| {
            let conflict = &self.conflicts[index];
            Some(
                [
                    marker("<", ours_label),
                    conflict.ours.clone().unwrap_or_default(),
                    marker("=", ""),
                    conflict.theirs.clone().unwrap_or_default(),
                    marker(">", theirs_label),
                ]
                .concat(),
            )
        })
    }

    fn render(&self, conflict: impl Fn(usize) -> Option<String>) -> String {
        let write = |piece: &Piece| match piece {
            Piece::Text(text) => Some(text.clone()),
            Piece::Conflict(index) => conflict(*index),
        };
        let mut out: String = self.header.iter().filter_map(write).collect();
        for block in self.blocks.iter().filter_map(write) {
            out.push('\n');
            out.push_str(&block);
        }
        out
    }
}

impl HssConflict {
    fn both(&self, ids: &mut HashSet<HssId>) -> Option<String> {
        let (BlockKey::Id(id), true) = (&self.key, self.allows_both) else {
            return None;
        };
        let fresh = id.derived_apart_from(ids);
        let theirs = with_head_id(self.theirs.as_ref()?, id, &fresh);
        ids.insert(fresh);
        Some(format!("{}\n{theirs}", self.ours.as_ref()?))
    }

    fn custom(&self, custom: &str) -> Option<String> {
        let mut custom = custom.replace("\r\n", "\n");
        if !custom.ends_with('\n') {
            custom.push('\n');
        }
        if let BlockKey::Header(key) = &self.key {
            let fields = header_units(&custom)?;
            return (fields.len() == 1 && fields[0].key == *key).then_some(custom);
        }
        (BlockKey::of(&read_block(&custom)?) == self.key).then_some(custom)
    }
}

/// Replaces the id in the block's head. The comments before it may name the id too.
fn with_head_id(block: &str, id: &HssId, fresh: &HssId) -> String {
    let comments: usize = block
        .split_inclusive('\n')
        .take_while(|row| row.starts_with('#'))
        .map(str::len)
        .sum();
    let (comments, block) = block.split_at(comments);
    comments.to_owned() + &block.replacen(id.as_str(), fresh.as_str(), 1)
}

fn header_units(fields: &str) -> Option<Vec<units::Unit>> {
    let parsed = parse_hss(format!("HikariSub Source 1\n{fields}").as_bytes());
    let valid = parsed.document.blocks.is_empty()
        && parsed
            .diagnostics
            .iter()
            .all(|d| d.severity != HssSeverity::Error);
    let mut canonical = Vec::new();
    write_canonical_header(&mut canonical, 1, &parsed.document.header);
    let mut found = units(BlockShape::Header, &text(canonical));
    found.retain(|unit| unit.key != HEAD);
    valid.then_some(found)
}

/// Merges two edits of a `.hss` file, matching blocks by id or name and merging each by field.
pub fn merge_hss(base: &[u8], ours: &[u8], theirs: &[u8]) -> Result<HssMerge, HssMergeRefusal> {
    let [mut base, ours, mut theirs] = [Side::read(base)?, Side::read(ours)?, Side::read(theirs)?];
    match_changes_of_one_line(&mut base, &ours, &mut theirs);
    let mut merge = HssMerge {
        conflicts: Vec::new(),
        merged_alone: 0,
        header: Vec::new(),
        blocks: Vec::new(),
        ids: [&base, &ours, &theirs]
            .iter()
            .flat_map(|side| &side.order)
            .filter_map(|key| match key {
                BlockKey::Id(id) => Some(id.clone()),
                _ => None,
            })
            .collect(),
    };
    merge.merge_headers(&base, &ours, &theirs);
    merge.merge_blocks(&base, &ours, &theirs);
    Ok(merge)
}

impl HssMerge {
    fn add_conflict(&mut self, conflict: HssConflict) -> Piece {
        self.conflicts.push(conflict);
        Piece::Conflict(self.conflicts.len() - 1)
    }

    fn merge_headers(&mut self, base: &Side, ours: &Side, theirs: &Side) {
        let merged = merge_units(&base.header, &ours.header, &theirs.header);
        self.merged_alone += changed_keys(&base.header, &ours.header)
            .into_iter()
            .chain(changed_keys(&base.header, &theirs.header))
            .collect::<HashSet<_>>()
            .len();
        let whole = if theirs.header == base.header {
            Some(if ours.header_source == base.header_source {
                &theirs.header_source
            } else {
                &ours.header_source
            })
        } else if ours.header == base.header {
            Some(&theirs.header_source)
        } else {
            None
        };
        if let Some(whole) = whole {
            self.header.push(Piece::Text(whole.clone()));
            return;
        }
        for unit in merged {
            let piece = if unit.conflicts() {
                self.merged_alone -= 1;
                self.add_conflict(HssConflict {
                    fields: vec![unit.key.clone()],
                    key: BlockKey::Header(unit.key),
                    base: unit.base,
                    ours: unit.ours,
                    theirs: unit.theirs,
                    allows_both: false,
                    base_row: None,
                    ours_row: None,
                    theirs_row: None,
                })
            } else {
                Piece::Text(unit.ours.unwrap_or_default())
            };
            self.header.push(piece);
        }
    }

    fn merge_blocks(&mut self, base: &Side, ours: &Side, theirs: &Side) {
        let mut moved = moved_keys(&base.order, &theirs.order);
        for key in moved_keys(&base.order, &ours.order) {
            moved.remove(&key);
        }
        let kept: HashSet<BlockKey> = ours
            .order
            .iter()
            .chain(&theirs.order)
            .filter(|key| {
                let [b, o, t] = [base, ours, theirs].map(|side| side.entries.get(*key));
                match (b, o, t) {
                    (Some(b), None, Some(left)) | (Some(b), Some(left), None) => {
                        left.canonical != b.canonical
                    }
                    _ => true,
                }
            })
            .cloned()
            .collect();
        self.merged_alone += base.order.iter().filter(|key| !kept.contains(*key)).count();
        let order = Weave {
            ours: &ours.order,
            theirs: &theirs.order,
            kept: &kept,
            taken_from_theirs: &moved,
        }
        .keys(
            |key| !base.entries.contains_key(key) && !theirs.entries.contains_key(key),
            |mine, other| ours.stays_before(theirs, mine, other),
        );
        for key in order {
            let sides = [base, ours, theirs].map(|side| side.entries.get(&key));
            let piece = self.merge_block(key, sides);
            self.blocks.push(piece);
        }
    }

    fn merge_block(&mut self, key: BlockKey, sides: [Option<&Entry>; 3]) -> Piece {
        let [base, ours, theirs] = sides;
        let was = base.map(|entry| &entry.canonical);
        let (mine, other) = match (ours, theirs) {
            (Some(ours), Some(theirs)) => (ours, theirs),
            (Some(only), None) | (None, Some(only)) if base.is_none() => {
                self.merged_alone += 1;
                return Piece::Text(only.source.clone());
            }
            _ => return self.block_conflict(key, sides, Vec::new(), None),
        };
        if mine.canonical == other.canonical || was == Some(&other.canonical) {
            self.merged_alone += usize::from(was != Some(&mine.canonical));
            let same_source = base.is_some_and(|base| base.source == mine.source);
            let take_theirs = same_source && mine.canonical == other.canonical;
            let entry = if take_theirs { other } else { mine };
            return Piece::Text(entry.source.clone());
        }
        if was == Some(&mine.canonical) {
            self.merged_alone += 1;
            return Piece::Text(other.source.clone());
        }
        let Some(base) = base.filter(|b| b.mergeable_with(mine) && b.mergeable_with(other)) else {
            let fields = changed_keys(&mine.units(), &other.units());
            return self.block_conflict(key, sides, fields, None);
        };

        let merged = merge_units(&base.units(), &mine.units(), &other.units());
        let fields: Vec<String> = merged
            .iter()
            .filter(|unit| unit.conflicts())
            .map(|unit| unit.key.clone())
            .collect();
        let our_text: String = merged.iter().filter_map(|u| u.ours.clone()).collect();
        let their_text: String = merged.iter().filter_map(|u| u.theirs.clone()).collect();
        match (
            sound(&our_text, mine, other),
            sound(&their_text, mine, other),
        ) {
            (Some(text), _) if fields.is_empty() => {
                self.merged_alone += 1;
                Piece::Text(text)
            }
            (Some(ours), Some(theirs)) => {
                self.block_conflict(key, sides, fields, Some((ours, theirs)))
            }
            _ => {
                let fields = merged
                    .into_iter()
                    .filter(|unit| unit.changed)
                    .map(|unit| unit.key)
                    .collect();
                self.block_conflict(key, sides, fields, None)
            }
        }
    }

    fn block_conflict(
        &mut self,
        key: BlockKey,
        [base, ours, theirs]: [Option<&Entry>; 3],
        fields: Vec<String>,
        merged: Option<(String, String)>,
    ) -> Piece {
        let canonical = |entry: Option<&Entry>| entry.map(|e| e.canonical.clone());
        let row = |entry: Option<&Entry>| entry.and_then(|e| e.row);
        let (our_text, their_text) = match merged {
            Some((ours, theirs)) => (Some(ours), Some(theirs)),
            None => (canonical(ours), canonical(theirs)),
        };
        self.add_conflict(HssConflict {
            key,
            fields,
            base: canonical(base),
            ours: our_text,
            theirs: their_text,
            allows_both: row(ours).is_some() && row(theirs).is_some(),
            base_row: row(base),
            ours_row: row(ours),
            theirs_row: row(theirs),
        })
    }
}

/// The merged block in canonical layout, unless merging the fields made it wrong where neither side was.
fn sound(merged: &str, ours: &Entry, theirs: &Entry) -> Option<String> {
    let block = read_block(merged)?;
    let sides = [read_block(&ours.canonical)?, read_block(&theirs.canonical)?];
    let backwards = |block: &HssBlock| times(block).is_some_and(|(start, end)| end < start);
    let broken_graph = |block: &HssBlock| match block {
        HssBlock::Graph(graph) => {
            serde_json::from_str::<serde_json::Value>(&graph.body.join("\n")).is_err()
        }
        _ => false,
    };
    let changes_a_removed_line = |block: &HssBlock| match block {
        HssBlock::Change(block) => {
            let only_removed = LineChange {
                removed: true,
                ..LineChange::default()
            };
            block.change.removed && block.change != only_removed
        }
        _ => false,
    };
    let newly = |wrong: &dyn Fn(&HssBlock) -> bool| wrong(&block) && !sides.iter().any(wrong);
    (!newly(&backwards) && !newly(&broken_graph) && !newly(&changes_a_removed_line))
        .then(|| text(encode_block(&block)))
}
