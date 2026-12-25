use crate::draft::{Draft, DraftBlock};
use crate::line_details::apply_details;
use crate::project::{LineData, projected_line, shown_style_name};
use hikari_hss::{
    AssBlock, AssExtraDataEntry, BlockMeta, HssBlock, HssId, LineBlock, StyleBlock, format_hss_time,
};
use hikari_subtitle::{DocumentTime, Extradata, Line, LineVisibility};
use std::collections::{HashMap, HashSet};

const TM_ORDER_KEY: &[u8] = b"_hikari_tm_order";
const PLANE_KEY: &[u8] = b"_aegi_perspective_ambient_plane";

pub(crate) fn same_line(a: &Line, b: &Line) -> bool {
    a.start.value == b.start.value && a.end.value == b.end.value && same_beyond_times(a, b)
}

/// As [`same_line`], for a Line another part of the file makes: whether it is filtered out isn't stored.
pub(crate) fn same_locked_line(a: &Line, b: &Line) -> bool {
    a.start.value == b.start.value && a.end.value == b.end.value && same_fields(a, b)
}

/// Whether `read` is `line` as a changed block stores it, with times in whole milliseconds.
pub(crate) fn kept_line(line: &Line, read: &Line) -> bool {
    let same_time = |a: DocumentTime, b: DocumentTime| format_hss_time(a) == format_hss_time(b);
    same_time(line.start.value, read.start.value)
        && same_time(line.end.value, read.end.value)
        && same_beyond_times(line, read)
}

/// A filtered Line stays one while its block is opened to look at it.
fn is_filtered(line: &Line) -> bool {
    line.visibility != LineVisibility::Visible
}

/// A closed group hides its Lines, which `.hss` doesn't store.
fn same_beyond_times(a: &Line, b: &Line) -> bool {
    (is_filtered(a) == is_filtered(b) || a.is_in_closed_group() || b.is_in_closed_group())
        && same_fields(a, b)
}

/// Leaves the groups out: they are compared by id.
fn same_fields(a: &Line, b: &Line) -> bool {
    a.comment == b.comment
        && a.layer.value == b.layer.value
        && a.style == b.style
        && a.actor == b.actor
        && a.bookmark == b.bookmark
        && a.margin_left.value == b.margin_left.value
        && a.margin_right.value == b.margin_right.value
        && a.margin_vertical.value == b.margin_vertical.value
        && a.effect == b.effect
        && a.text == b.text
        && a.translation() == b.translation()
        && a.details == b.details
        && same_extradata(a.extra(), b.extra())
}

/// Extradata has no order of its own.
fn same_extradata(a: &[Extradata], b: &[Extradata]) -> bool {
    let sorted = |entries: &[Extradata]| {
        let mut out: Vec<(Vec<u8>, Vec<u8>)> = entries
            .iter()
            .map(|entry| (entry.key.clone(), entry.value.clone()))
            .collect();
        out.sort();
        out
    };
    a == b || (a.len() == b.len() && sorted(a) == sorted(b))
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Default)]
struct LineExtras {
    run_order: Option<String>,
    plane: Option<String>,
    data: Vec<Extradata>,
}

fn line_extras(line: &Line) -> LineExtras {
    let mut extras = LineExtras::default();
    for entry in line.extra() {
        let value = std::str::from_utf8(&entry.value).ok();
        match (entry.key.as_slice(), value) {
            (TM_ORDER_KEY, Some(value))
                if value.starts_with("1;") && extras.run_order.is_none() =>
            {
                extras.run_order = Some(value["1;".len()..].to_owned());
            }
            (PLANE_KEY, Some(value)) if extras.plane.is_none() => {
                extras.plane = Some(value.to_owned());
            }
            _ => extras.data.push(entry.clone()),
        }
    }
    extras
}

/// Writes `data` into the `[ass]` block, leaving the entries that didn't change as they were written.
pub(crate) fn reconcile_data(hss: &mut Draft, before: &LineData, data: LineData) {
    if *before == data {
        return;
    }
    let mut changed: Vec<(HssId, Vec<Extradata>)> = data
        .into_iter()
        .filter(|(id, wanted)| before.get(id).map_or(&[][..], Vec::as_slice) != wanted)
        .collect();
    let order: HashMap<&HssId, usize> = hss
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(i, block)| block.id().map(|id| (id, i)))
        .collect();
    changed.sort_by_key(|(id, _)| order.get(id).copied());

    let at = hss
        .blocks
        .iter()
        .position(|b| matches!(**b, HssBlock::Ass(_)))
        .unwrap_or(hss.blocks.len());
    let mut ass = match hss.blocks.get(at).map(|block| &**block) {
        Some(HssBlock::Ass(ass)) => ass.clone(),
        _ => AssBlock::default(),
    };
    ass.meta.edited = true;
    for (id, mut wanted) in changed {
        ass.data.retain(|entry| {
            if entry.line_id != id {
                return true;
            }
            let Some(held) = entry.decode() else {
                return true;
            };
            let found = wanted.iter().position(|w| *w == held);
            found.map(|i| wanted.remove(i)).is_some()
        });
        let end = ass
            .data
            .iter()
            .rposition(|entry| entry.line_id == id)
            .map_or(ass.data.len(), |i| i + 1);
        let added = wanted
            .iter()
            .map(|entry| AssExtraDataEntry::encode(id.clone(), entry));
        ass.data.splice(end..end, added);
    }
    let empty = ass.info.is_empty() && ass.data.is_empty() && ass.sections.is_empty();
    let block = (!empty).then(|| HssBlock::Ass(ass).into());
    hss.blocks.splice(at..(at + 1).min(hss.blocks.len()), block);
}

/// The `.hss` names of the styles a Document shows.
pub(crate) struct StyleNames(HashMap<String, String>);

impl StyleNames {
    pub(crate) fn of<'a>(styles: impl Iterator<Item = &'a StyleBlock>) -> Self {
        let mut names: HashMap<String, String> = HashMap::new();
        for style in styles {
            let shown = shown_style_name(&style.name);
            if shown == style.name {
                names.insert(shown, style.name.clone());
            } else {
                names.entry(shown).or_insert_with(|| style.name.clone());
            }
        }
        Self(names)
    }

    pub(crate) fn stored(&self, shown: &[u8]) -> String {
        let shown = text(shown);
        self.0.get(&shown).cloned().unwrap_or(shown)
    }
}

/// Writes the fields of `line` that differ from `shown`, the Line `block` gives, so the others keep their exact values.
pub(crate) fn apply_line(
    block: &mut LineBlock,
    shown: &Line,
    line: &Line,
    styles: &StyleNames,
    data: &mut LineData,
) {
    if line.text != shown.text || line.translation() != shown.translation() {
        let (written, source) = if line.translation().is_empty() {
            (line.text.as_slice(), None)
        } else {
            (line.translation(), Some(text(&line.text)))
        };
        let written = text(written);
        if block.text != written {
            block.text = written;
            block.origin = None;
        }
        block.source = source;
    }
    if line.style != shown.style {
        block.style = styles.stored(&line.style);
    }
    if line.actor != shown.actor {
        block.actor = text(&line.actor);
    }
    if line.effect != shown.effect {
        block.effect = text(&line.effect);
    }
    apply_details(block, &shown.details, &line.details);
    if !same_extradata(line.extra(), shown.extra()) {
        let extras = line_extras(line);
        block.run_order = extras.run_order;
        block.plane = extras.plane;
        data.insert(block.id.clone(), extras.data);
    }
    block.comment = line.comment;
    block.layer = line.layer.value;
    block.start = line.start.value;
    block.end = line.end.value;
    block.bookmark = line.bookmark;
    if !line.is_in_closed_group() {
        block.hidden = is_filtered(line);
    }
    block.margin_left = line.margin_left.value;
    block.margin_right = line.margin_right.value;
    block.margin_vertical = line.margin_vertical.value;
    block.meta.edited = true;
}

pub(crate) fn new_line_block(
    id: HssId,
    group: Option<HssId>,
    line: &Line,
    styles: &StyleNames,
    data: &mut LineData,
) -> LineBlock {
    let mut block = LineBlock {
        id,
        start: line.start.value,
        end: line.end.value,
        style: String::new(),
        layer: 0,
        actor: String::new(),
        speaker: None,
        effect: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        group,
        comment: false,
        bookmark: false,
        hidden: false,
        forced: false,
        sound: false,
        status: None,
        origin: None,
        source: None,
        run_order: None,
        plane: None,
        motion_set: None,
        motion_original: None,
        text_format: None,
        text: String::new(),
        meta: BlockMeta::edited_default(),
    };
    let shown = projected_line(&block, data);
    apply_line(&mut block, &shown, line, styles, data);
    block
}

pub(crate) fn is_line_region(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Line(_) | HssBlock::Karaoke(_))
}

pub(crate) enum Slot<'a> {
    Existing(usize),
    New(DraftBlock<'a>),
}

/// Lays the Line and karaoke blocks out in `order`, keeping every other block where it was.
pub(crate) fn arrange_line_blocks<'a>(
    blocks: Vec<DraftBlock<'a>>,
    order: Vec<Slot<'a>>,
) -> Vec<DraftBlock<'a>> {
    let slots: Vec<usize> = (0..blocks.len())
        .filter(|&i| is_line_region(&blocks[i]))
        .collect();
    let unchanged = order.len() == slots.len()
        && order
            .iter()
            .zip(&slots)
            .all(|(slot, &index)| matches!(slot, Slot::Existing(i) if *i == index));
    if unchanged {
        return blocks;
    }

    let mut taken: Vec<Option<DraftBlock>> = blocks.into_iter().map(Some).collect();
    let placed: Vec<DraftBlock> = order
        .into_iter()
        .filter_map(|slot| match slot {
            Slot::Existing(index) => taken[index].take(),
            Slot::New(line) => Some(line),
        })
        .collect();

    let first_later_kind = taken
        .iter()
        .position(|b| b.as_ref().is_some_and(|b| b.canonical_order() > 3))
        .unwrap_or(taken.len());
    let last_slot = slots.last().copied();
    let mut pending = placed.into_iter();
    let mut out = Vec::with_capacity(taken.len() + pending.len());
    for (index, block) in taken.into_iter().enumerate() {
        if last_slot.is_none() && index == first_later_kind {
            out.extend(pending.by_ref());
        }
        if Some(index) == last_slot {
            out.extend(pending.by_ref());
        } else if slots.binary_search(&index).is_ok() {
            out.extend(pending.next());
        } else {
            out.extend(block);
        }
    }
    out.extend(pending);
    out
}

pub(crate) fn unused_id(used: &mut HashSet<HssId>) -> Result<HssId, hikari_hss::IdError> {
    loop {
        let id = HssId::generate()?;
        if used.insert(id.clone()) {
            return Ok(id);
        }
    }
}
