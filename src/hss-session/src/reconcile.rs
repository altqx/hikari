use crate::binding::UnsupportedEdit;
use crate::project::{projected_line, shown_style_name};
use hikari_hss::{BlockMeta, HssBlock, HssId, LineBlock, StyleBlock, format_hss_time};
use hikari_subtitle::{DocumentTime, GroupMarker, Line, LineVisibility};
use std::collections::{HashMap, HashSet};

const TM_ORDER_KEY: &[u8] = b"_hikari_tm_order";
const PLANE_KEY: &[u8] = b"_aegi_perspective_ambient_plane";

pub(crate) fn same_line(a: &Line, b: &Line) -> bool {
    a.start.value == b.start.value && a.end.value == b.end.value && same_beyond_times(a, b)
}

/// Whether `read` is `line` as a changed block stores it, with times in whole milliseconds.
pub(crate) fn kept_line(line: &Line, read: &Line) -> bool {
    let same_time = |a: DocumentTime, b: DocumentTime| format_hss_time(a) == format_hss_time(b);
    same_time(line.start.value, read.start.value)
        && same_time(line.end.value, read.end.value)
        && same_beyond_times(line, read)
}

fn same_beyond_times(a: &Line, b: &Line) -> bool {
    a.comment == b.comment
        && a.layer.value == b.layer.value
        && a.style == b.style
        && a.actor == b.actor
        && a.bookmark == b.bookmark
        && a.visibility == b.visibility
        && a.group == b.group
        && a.outer_groups == b.outer_groups
        && a.margin_left.value == b.margin_left.value
        && a.margin_right.value == b.margin_right.value
        && a.margin_vertical.value == b.margin_vertical.value
        && a.effect == b.effect
        && a.text == b.text
        && a.translation == b.translation
        && a.extra == b.extra
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn optional_text(bytes: &[u8]) -> Option<String> {
    (!bytes.is_empty()).then(|| text(bytes))
}

struct LineExtras {
    run_order: Option<String>,
    plane: Option<String>,
}

fn line_extras(line: &Line, problems: &mut Vec<UnsupportedEdit>) -> LineExtras {
    let mut extras = LineExtras {
        run_order: None,
        plane: None,
    };
    for entry in &line.extra {
        if entry.key == TM_ORDER_KEY {
            let value = entry.value.strip_prefix(b"1;").unwrap_or(&entry.value);
            extras.run_order = Some(text(value));
        } else if entry.key == PLANE_KEY {
            extras.plane = Some(text(&entry.value));
        } else {
            problems.push(UnsupportedEdit::UnknownExtradata {
                line: line.id,
                key: entry.key.clone(),
            });
        }
    }
    extras
}

fn check_groups(line: &Line, problems: &mut Vec<UnsupportedEdit>) {
    if line.group != GroupMarker::None || !line.outer_groups.is_empty() {
        problems.push(UnsupportedEdit::GroupMarkers { line: line.id });
    }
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

    fn stored(&self, shown: &[u8]) -> String {
        let shown = text(shown);
        self.0.get(&shown).cloned().unwrap_or(shown)
    }
}

/// Writes the fields of `line` that differ from what `block` shows, so the others keep their exact values.
pub(crate) fn apply_line(
    block: &mut LineBlock,
    line: &Line,
    styles: &StyleNames,
    problems: &mut Vec<UnsupportedEdit>,
) {
    let shown = projected_line(block);
    check_groups(line, problems);
    if line.text != shown.text {
        block.text = text(&line.text);
        block.origin = None;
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
    if line.translation != shown.translation {
        block.source = optional_text(&line.translation);
    }
    if line.extra != shown.extra {
        let extras = line_extras(line, problems);
        block.run_order = extras.run_order;
        block.plane = extras.plane;
    }
    block.comment = line.comment;
    block.layer = line.layer.value;
    block.start = line.start.value;
    block.end = line.end.value;
    block.bookmark = line.bookmark;
    block.hidden = line.visibility == LineVisibility::Hidden;
    block.margin_left = line.margin_left.value;
    block.margin_right = line.margin_right.value;
    block.margin_vertical = line.margin_vertical.value;
    block.meta.edited = true;
}

pub(crate) fn new_line_block(
    id: HssId,
    line: &Line,
    styles: &StyleNames,
    problems: &mut Vec<UnsupportedEdit>,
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
        group: None,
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
    apply_line(&mut block, line, styles, problems);
    block
}

pub(crate) fn is_line_region(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Line(_) | HssBlock::Karaoke(_))
}

pub(crate) enum Slot {
    Existing(usize),
    New(Box<LineBlock>),
}

/// Lays the Line and karaoke blocks out in `order`, keeping every other block where it was.
pub(crate) fn arrange_line_blocks(blocks: Vec<HssBlock>, order: Vec<Slot>) -> Vec<HssBlock> {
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

    let mut taken: Vec<Option<HssBlock>> = blocks.into_iter().map(Some).collect();
    let placed: Vec<HssBlock> = order
        .into_iter()
        .filter_map(|slot| match slot {
            Slot::Existing(index) => taken[index].take(),
            Slot::New(line) => Some(HssBlock::Line(*line)),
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
