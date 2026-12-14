use crate::binding::UnsupportedEdit;
use hikari_hss::{
    AssBlock, BlockMeta, Collisions, HssBlock, HssDocument, HssHeader, HssId, LineBlock,
    StyleBlock, parse_hss_number,
};
use hikari_subtitle::{GroupMarker, Line, LineVisibility, StyleRecord};
use std::collections::HashSet;

const TM_ORDER_KEY: &[u8] = b"_hikari_tm_order";
const PLANE_KEY: &[u8] = b"_aegi_perspective_ambient_plane";

pub(crate) fn same_line(a: &Line, b: &Line) -> bool {
    a.comment == b.comment
        && a.layer.value == b.layer.value
        && a.start.value == b.start.value
        && a.end.value == b.end.value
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

fn text(bytes: &[u8]) -> String {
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

pub(crate) fn apply_line(block: &mut LineBlock, line: &Line, problems: &mut Vec<UnsupportedEdit>) {
    check_groups(line, problems);
    let extras = line_extras(line, problems);
    let new_text = text(&line.text);
    if new_text != block.text {
        block.origin = None;
    }
    block.text = new_text;
    block.comment = line.comment;
    block.layer = line.layer.value;
    block.start = line.start.value;
    block.end = line.end.value;
    block.style = text(&line.style);
    block.actor = text(&line.actor);
    block.bookmark = line.bookmark;
    block.hidden = line.visibility == LineVisibility::Hidden;
    block.margin_left = line.margin_left.value;
    block.margin_right = line.margin_right.value;
    block.margin_vertical = line.margin_vertical.value;
    block.effect = text(&line.effect);
    block.source = optional_text(&line.translation);
    block.run_order = extras.run_order;
    block.plane = extras.plane;
    block.meta.edited = true;
}

pub(crate) fn new_line_block(
    id: HssId,
    line: &Line,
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
    apply_line(&mut block, line, problems);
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

pub(crate) fn reconcile_styles(
    hss: &mut HssDocument,
    document: &[&StyleRecord],
    baseline: &[StyleRecord],
    included_only: &HashSet<String>,
    problems: &mut Vec<UnsupportedEdit>,
) {
    let name = |record: &StyleRecord| text(&record.name);
    let own_index = |hss: &HssDocument, wanted: &str| {
        hss.blocks
            .iter()
            .position(|b| matches!(b, HssBlock::Style(s) if s.name == wanted))
    };

    for record in document {
        let style_name = name(record);
        if baseline
            .iter()
            .any(|b| name(b) == style_name && b.fields == record.fields)
        {
            continue;
        }
        let mut style = StyleBlock::from_ass_style_record(record);
        match own_index(hss, &style_name) {
            Some(index) => {
                if let HssBlock::Style(old) = &hss.blocks[index] {
                    style.srv3.clone_from(&old.srv3);
                    style.direction = old.direction;
                    style.meta = old.meta.clone();
                    style.meta.edited = true;
                }
                hss.blocks[index] = HssBlock::Style(style);
            }
            None => {
                let at = hss
                    .blocks
                    .iter()
                    .rposition(|b| matches!(b, HssBlock::Style(_)))
                    .map_or(0, |i| i + 1);
                hss.blocks.insert(at, HssBlock::Style(style));
            }
        }
    }

    for gone in baseline {
        let style_name = name(gone);
        if document.iter().any(|r| name(r) == style_name) {
            continue;
        }
        if let Some(index) = own_index(hss, &style_name) {
            hss.blocks.remove(index);
        } else if included_only.contains(&style_name) {
            problems.push(UnsupportedEdit::IncludedStyleRemoved { name: style_name });
        }
    }
}

fn parse_flag(value: &str) -> bool {
    value.eq_ignore_ascii_case("yes")
}

fn apply_info(
    header: &mut HssHeader,
    key: &str,
    value: &str,
    playres: &mut (Option<u32>, Option<u32>),
    layoutres: &mut (Option<u32>, Option<u32>),
) -> bool {
    let owned = || Some(value.to_owned());
    match key {
        "Title" => header.title = owned(),
        "Original Script" => header.original_script = owned(),
        "Original Translation" => header.original_translation = owned(),
        "Original Editing" => header.original_editing = owned(),
        "Original Timing" => header.original_timing = owned(),
        "Synch Point" => header.synch_point = owned(),
        "Script Updated By" => header.updated_by = owned(),
        "Update Details" => header.update_details = owned(),
        "PlayResX" => playres.0 = value.parse().ok(),
        "PlayResY" => playres.1 = value.parse().ok(),
        "LayoutResX" => layoutres.0 = value.parse().ok(),
        "LayoutResY" => layoutres.1 = value.parse().ok(),
        "WrapStyle" => header.wrap = value.parse().ok().filter(|w| *w <= 3).unwrap_or(0),
        "ScaledBorderAndShadow" => header.scaled_border = parse_flag(value),
        "YCbCr Matrix" => header.ycbcr = owned(),
        "Collisions" => {
            header.collisions = if value.eq_ignore_ascii_case("reverse") {
                Collisions::Reverse
            } else {
                Collisions::Normal
            };
        }
        "Kerning" => header.kerning = Some(parse_flag(value)),
        "Timer" => header.timer = parse_hss_number(value),
        "ScriptType" => {}
        _ => return false,
    }
    true
}

pub(crate) fn reconcile_info(hss: &mut HssDocument, document: &[(Vec<u8>, Vec<u8>)]) {
    let defaults = HssHeader::with_defaults();
    let mut header = hss.header.clone();
    header.title = None;
    header.original_script = None;
    header.original_translation = None;
    header.original_editing = None;
    header.original_timing = None;
    header.synch_point = None;
    header.updated_by = None;
    header.update_details = None;
    header.wrap = defaults.wrap;
    header.scaled_border = defaults.scaled_border;
    header.ycbcr = None;
    header.collisions = defaults.collisions;
    header.kerning = None;
    header.timer = None;

    let mut playres = (None, None);
    let mut layoutres = (None, None);
    let mut info = Vec::new();
    for (key, value) in document {
        let key = text(key);
        let value = text(value);
        if !apply_info(&mut header, &key, &value, &mut playres, &mut layoutres) {
            info.push(format!("{key}: {value}"));
        }
    }
    header.playres = playres.0.zip(playres.1);
    header.layoutres = layoutres.0.zip(layoutres.1);
    if header != hss.header {
        header.meta.edited = true;
        hss.header = header;
    }

    match hss.blocks.iter_mut().find_map(|b| match b {
        HssBlock::Ass(ass) => Some(ass),
        _ => None,
    }) {
        Some(ass) if ass.info != info => {
            ass.info = info;
            ass.meta.edited = true;
        }
        Some(_) => {}
        None if !info.is_empty() => hss.blocks.push(HssBlock::Ass(AssBlock {
            info,
            meta: BlockMeta::edited_default(),
            ..AssBlock::default()
        })),
        None => {}
    }
}

pub(crate) fn unused_id(used: &mut HashSet<HssId>) -> Result<HssId, hikari_hss::IdError> {
    loop {
        let id = HssId::generate()?;
        if used.insert(id.clone()) {
            return Ok(id);
        }
    }
}
