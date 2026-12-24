use crate::binding::HssBinding;
use crate::binding::UnsupportedEdit;
use crate::draft::{Draft, DraftBlock};
use crate::edit::HssEditError;
use crate::project::shown_style_name;
use crate::reconcile::text;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, HssBlock, StyleBlock, TextDirection, canonical_ass_colour, parse_hss_number,
};
use hikari_subtitle::{NativeSource, StyleRecord};
use std::collections::HashMap;
use std::convert::Infallible;

const NAME: usize = 0;
const COLOURS: std::ops::RangeInclusive<usize> = 3..=6;
const FACE_FLAGS: std::ops::RangeInclusive<usize> = 8..=10;

fn name(record: &StyleRecord) -> String {
    text(&record.name)
}

fn same_beyond_name(a: &StyleRecord, b: &StyleRecord) -> bool {
    a.fields.get(NAME + 1..) == b.fields.get(NAME + 1..)
}

fn own_index(hss: &Draft, shown: &str) -> Option<usize> {
    hss.blocks
        .iter()
        .position(|b| matches!(&**b, HssBlock::Style(s) if shown_style_name(&s.name) == shown))
}

fn restyled(record: &StyleRecord, kept: Option<&StyleBlock>) -> StyleBlock {
    let mut style = StyleBlock::from_ass_style_record(record);
    if let Some(kept) = kept {
        if shown_style_name(&kept.name) == style.name {
            style.name.clone_from(&kept.name);
        }
        style.srv3.clone_from(&kept.srv3);
        style.direction = kept.direction;
    }
    style
}

fn mostly_same(a: &StyleRecord, b: &StyleRecord) -> bool {
    let same = a.fields.iter().zip(&b.fields).filter(|(a, b)| a == b);
    same.count() * 2 >= a.fields.len()
}

/// Pairs each new style name with the one it replaced: its Lines moved with it, only its name differs, or it is
/// much the same style in the same place.
fn renames(
    document: &[&StyleRecord],
    baseline: &[StyleRecord],
    moved_lines: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut gone: Vec<&StyleRecord> = baseline
        .iter()
        .filter(|b| !document.iter().any(|r| r.name == b.name))
        .collect();
    let mut out = HashMap::new();
    for (i, record) in document.iter().enumerate() {
        if baseline.iter().any(|b| b.name == record.name) {
            continue;
        }
        let in_place = baseline
            .get(i)
            .filter(|was| document.len() == baseline.len() && mostly_same(was, record));
        let from = moved_lines.get(&name(record));
        let found = gone
            .iter()
            .position(|g| Some(&name(g)) == from)
            .or_else(|| gone.iter().position(|g| same_beyond_name(g, record)))
            .or_else(|| {
                gone.iter()
                    .position(|g| Some(&g.name) == in_place.map(|was| &was.name))
            });
        if let Some(found) = found {
            out.insert(name(record), name(gone.remove(found)));
        }
    }
    out
}

fn arrange(hss: &mut Draft, document: &[&StyleRecord]) {
    let slots: Vec<usize> = (0..hss.blocks.len())
        .filter(|&i| matches!(*hss.blocks[i], HssBlock::Style(_)))
        .collect();
    let rank: HashMap<&[u8], usize> = document
        .iter()
        .enumerate()
        .rev()
        .map(|(i, record)| (record.name.as_slice(), i))
        .collect();
    let mut order = slots.clone();
    order.sort_by_key(|&i| match &*hss.blocks[i] {
        HssBlock::Style(s) => rank.get(shown_style_name(&s.name).as_bytes()).copied(),
        _ => None,
    });
    if order == slots {
        return;
    }
    let ordered: Vec<DraftBlock> = order.iter().map(|&i| hss.blocks[i].clone()).collect();
    for (slot, block) in slots.into_iter().zip(ordered) {
        hss.blocks[slot] = block;
    }
}

/// Writes the styles that differ, and gives the new names of renamed ones with their old ones.
pub(crate) fn reconcile_styles(
    hss: &mut Draft,
    document: &[&StyleRecord],
    baseline: &[StyleRecord],
    included: &[StyleBlock],
    moved_lines: &HashMap<String, String>,
    problems: &mut Vec<UnsupportedEdit>,
) -> HashMap<String, String> {
    let unchanged = document.len() == baseline.len()
        && document
            .iter()
            .zip(baseline)
            .all(|(a, b)| a.fields == b.fields);
    if unchanged {
        return HashMap::new();
    }
    let renamed = renames(document, baseline, moved_lines);

    for record in document {
        let shown = name(record);
        if baseline
            .iter()
            .any(|b| b.name == record.name && b.fields == record.fields)
        {
            continue;
        }
        let kept = renamed.get(&shown).unwrap_or(&shown);
        if let Some(index) = own_index(hss, kept) {
            if let HssBlock::Style(old) = &*hss.blocks[index] {
                let mut style = restyled(record, Some(old));
                style.meta = BlockMeta {
                    edited: true,
                    ..old.meta.clone()
                };
                hss.blocks[index] = HssBlock::Style(style).into();
            }
        } else {
            let base = included.iter().find(|s| shown_style_name(&s.name) == *kept);
            let at = hss
                .blocks
                .iter()
                .rposition(|b| matches!(**b, HssBlock::Style(_)))
                .map_or(0, |i| i + 1);
            hss.blocks
                .insert(at, HssBlock::Style(restyled(record, base)).into());
        }
    }

    for gone in baseline {
        if document.iter().any(|r| r.name == gone.name) {
            continue;
        }
        let shown = name(gone);
        if let Some(index) = own_index(hss, &shown) {
            hss.blocks.remove(index);
        }
        if included.iter().any(|s| shown_style_name(&s.name) == shown) {
            problems.push(UnsupportedEdit::IncludedStyleRemoved { name: shown });
        }
    }
    arrange(hss, document);
    renamed
}

fn same_field(index: usize, a: &[u8], b: &[u8]) -> bool {
    let (a, b) = (text(a), text(b));
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    if COLOURS.contains(&index) {
        let (a, b) = (canonical_ass_colour(a), canonical_ass_colour(b));
        return a.is_some() && a == b;
    }
    match (parse_hss_number(a), parse_hss_number(b)) {
        (Some(a), Some(b)) if FACE_FLAGS.contains(&index) => (a != 0.0) == (b != 0.0),
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

fn same_style(a: &StyleRecord, b: &StyleRecord) -> bool {
    a.fields.len() == b.fields.len()
        && a.fields
            .iter()
            .zip(&b.fields)
            .enumerate()
            .all(|(i, (a, b))| same_field(i, a, b))
}

/// The styles `document` shows that `read_back` doesn't show the same way.
pub(crate) fn lost_styles(
    document: &[&StyleRecord],
    read_back: &[StyleRecord],
) -> Vec<UnsupportedEdit> {
    let mut lost: Vec<UnsupportedEdit> = document
        .iter()
        .filter(|record| !read_back.iter().any(|r| same_style(record, r)))
        .map(|record| {
            let same_name = document.iter().filter(|other| other.name == record.name);
            if same_name.count() > 1 {
                UnsupportedEdit::StyleNamedTwice { name: name(record) }
            } else {
                UnsupportedEdit::StyleNotKept { name: name(record) }
            }
        })
        .collect();
    if lost.is_empty() {
        let in_order = document.len() == read_back.len()
            && document
                .iter()
                .zip(read_back)
                .all(|(a, b)| same_style(a, b));
        if !in_order {
            lost.push(UnsupportedEdit::StyleOrderNotKept);
        }
    }
    lost
}

/// Writes the directions chosen for styles, and gives an included style of another direction a block of its own.
pub(crate) fn write_directions(
    hss: &mut Draft,
    document: &[&StyleRecord],
    chosen: &HashMap<String, TextDirection>,
    renames: &HashMap<String, String>,
    included: &[StyleBlock],
) {
    if chosen.is_empty() {
        return;
    }
    for record in document {
        let shown = name(record);
        let old = renames.get(&shown);
        let Some(&direction) = chosen.get(&shown).or_else(|| chosen.get(old?)) else {
            continue;
        };
        if let Some(index) = own_index(hss, &shown) {
            if let HssBlock::Style(held) = &*hss.blocks[index]
                && held.direction != direction
            {
                let mut style = held.clone();
                style.direction = direction;
                style.meta.edited = true;
                hss.blocks[index] = HssBlock::Style(style).into();
            }
            continue;
        }
        let base = included
            .iter()
            .find(|style| shown_style_name(&style.name) == shown);
        if base.is_some_and(|base| base.direction != direction) {
            let mut style = restyled(record, base);
            style.direction = direction;
            hss.insert_in_order(vec![HssBlock::Style(style).into()]);
        }
    }
}

impl HssBinding {
    /// The text direction of the style the Document shows as `shown`.
    pub fn style_direction(&self, shown: &[u8]) -> TextDirection {
        let shown = text(shown);
        if let Some(chosen) = self.directions.get(&shown) {
            return *chosen;
        }
        let own = self.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Style(style) => Some(style),
            _ => None,
        });
        let included = self.included.iter().flat_map(|included| &included.styles);
        own.chain(included)
            .find(|style| shown_style_name(&style.name) == shown)
            .map(|style| style.direction)
            .unwrap_or_default()
    }
}

/// Chooses the direction of the style the Document shows as `shown`. Run it in a Command.
pub fn set_style_direction(
    document: &mut SubtitleDocument,
    shown: &[u8],
    direction: TextDirection,
) -> Result<(), HssEditError<Infallible>> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    if binding.hss.is_read_only() {
        return Err(HssEditError::ReadOnly);
    }
    if binding.style_direction(shown) != direction {
        let mut binding = binding.clone();
        binding.directions.insert(text(shown), direction);
        document.set_native(Some(NativeSource::new(binding)));
    }
    Ok(())
}
