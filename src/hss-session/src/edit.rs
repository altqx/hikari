use crate::binding::HssBinding;
use crate::project::{KaraokePart, Origin, OriginKind, karaoke_lines};
use crate::reconcile::same_locked_line;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssDocument, HssHeader, HssId, KaraokeBlock, NoteBlock};
use hikari_subtitle::{Line, LineId, NativeSource, SharedLine};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HssEditError<E> {
    NotHss,
    ReadOnly,
    /// The edit changed something the Document has its own copy of, such as a Line or a style.
    OtherBlocks,
    Edit(E),
}

fn is_editable(block: &HssBlock) -> bool {
    matches!(
        block,
        HssBlock::Edition(_)
            | HssBlock::Chapter(_)
            | HssBlock::Mux(_)
            | HssBlock::MuxTrack(_)
            | HssBlock::MuxAttachment(_)
            | HssBlock::Template(_)
            | HssBlock::Graph(_)
            | HssBlock::Effect(_)
            | HssBlock::Motion(_)
    )
}

/// The blocks that stay where they are, with their places.
fn placed_blocks(hss: &HssDocument) -> impl Iterator<Item = (usize, &HssBlock)> {
    let blocks = hss.blocks.iter().enumerate();
    blocks.filter(|(_, block)| !is_editable(block))
}

fn same_placed_block(before: &HssBlock, after: &HssBlock) -> bool {
    match (before, after) {
        (HssBlock::Karaoke(before), HssBlock::Karaoke(after)) => {
            before.id == after.id && before.group == after.group
        }
        (HssBlock::Note(before), HssBlock::Note(after)) => {
            let line = after.line.clone();
            *after
                == NoteBlock {
                    line,
                    ..before.clone()
                }
        }
        _ => before == after,
    }
}

fn same_header(before: &HssHeader, after: &HssHeader) -> bool {
    let mut allowed = before.clone();
    allowed.seed.clone_from(&after.seed);
    allowed.engine = after.engine;
    allowed == *after
}

fn is_allowed(before: &HssDocument, after: &HssDocument) -> bool {
    before.source == after.source
        && before.encoding == after.encoding
        && before.version == after.version
        && before.read_only == after.read_only
        && same_header(&before.header, &after.header)
        && placed_blocks(before).count() == placed_blocks(after).count()
        && placed_blocks(before)
            .zip(placed_blocks(after))
            .all(|((_, before), (_, after))| same_placed_block(before, after))
}

/// A block that isn't marked keeps the bytes it was read from, so a change to it would be lost.
fn mark_changed(before: &HssDocument, after: &mut HssDocument) {
    let read: HashMap<usize, &HssBlock> = before
        .blocks
        .iter()
        .filter_map(|block| Some((block.meta()?.span.offset, block)))
        .collect();
    for block in &mut after.blocks {
        let offset = block.meta().map(|meta| meta.span.offset);
        let as_read = offset.and_then(|offset| read.get(&offset));
        if (is_editable(block) || matches!(block, HssBlock::Karaoke(_) | HssBlock::Note(_)))
            && as_read.is_none_or(|read| **read != *block)
            && let Some(meta) = block.meta_mut()
        {
            meta.edited = true;
        }
    }
    if before.header != after.header {
        after.header.meta.edited = true;
    }
}

/// Changes a `.hss` Document's templates, graphs, effects, motion, chapters, editions, mux blocks and karaoke, and
/// the header's `seed:` and `engine:`. Run it in a Command, so that undo brings them back.
///
/// Karaoke blocks can change but not come, go or move to another group; their Lines in the Document follow. Of a note
/// only its `line:` can change.
/// [`HssBinding::hss`] then gives the changed blocks. On an error the Document is unchanged.
pub fn edit_hss<E>(
    document: &mut SubtitleDocument,
    edit: impl FnOnce(&mut HssDocument) -> Result<(), E>,
) -> Result<(), HssEditError<E>> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    if binding.hss.is_read_only() {
        return Err(HssEditError::ReadOnly);
    }
    let mut hss = binding.hss.clone();
    edit(&mut hss).map_err(HssEditError::Edit)?;
    if !is_allowed(&binding.hss, &hss) {
        return Err(HssEditError::OtherBlocks);
    }
    mark_changed(&binding.hss, &mut hss);

    let mut changed = binding.clone();
    let mut places = HashMap::new();
    let mut karaoke = Vec::new();
    for ((at, before), (now_at, after)) in placed_blocks(&binding.hss).zip(placed_blocks(&hss)) {
        places.insert(at, now_at);
        if let HssBlock::Karaoke(after) = after
            && !matches!(before, HssBlock::Karaoke(before) if before == after)
        {
            karaoke.push(after.clone());
        }
    }
    for origin in changed.origins.values_mut() {
        match &mut origin.kind {
            OriginKind::Own { block }
            | OriginKind::Karaoke { block }
            | OriginKind::Group { block } => *block = places[&*block],
            OriginKind::KaraokePart(_) | OriginKind::Included { .. } => {}
        }
    }
    changed.hss = hss;
    show_karaoke(document, &mut changed.origins, &karaoke);
    document.set_native(Some(NativeSource::new(changed)));
    Ok(())
}

/// The Lines that show each karaoke block of the file itself, by part.
fn karaoke_shown(
    origins: &HashMap<LineId, Origin>,
) -> HashMap<HssId, HashMap<Option<KaraokePart>, LineId>> {
    let mut shown: HashMap<HssId, HashMap<_, _>> = HashMap::new();
    for (line, origin) in origins {
        let part = match origin.kind {
            OriginKind::Karaoke { .. } => None,
            OriginKind::KaraokePart(part) => Some(part),
            _ => continue,
        };
        shown
            .entry(origin.id.clone())
            .or_default()
            .insert(part, *line);
    }
    shown
}

fn show_karaoke(
    document: &mut SubtitleDocument,
    origins: &mut HashMap<LineId, Origin>,
    blocks: &[KaraokeBlock],
) {
    if blocks.is_empty() {
        return;
    }
    let mut shown = karaoke_shown(origins);
    for block in blocks {
        let mut lines = shown.remove(&block.id).unwrap_or_default();
        let Some(mut last) = lines.get(&None).copied() else {
            continue;
        };
        let group = origins.get(&last).and_then(|origin| origin.group.clone());
        for (wanted, part) in karaoke_lines(block) {
            let known = lines.remove(&part);
            let Some(near) = document.line(known.unwrap_or(last)) else {
                continue;
            };
            let line = Line {
                id: near.id,
                visibility: near.visibility,
                group: near.group,
                outer_groups: near.outer_groups.clone(),
                ..wanted
            };
            match (known, part) {
                (Some(known), _) => {
                    last = known;
                    if !same_locked_line(near, &line) {
                        document.replace_line(SharedLine::new(line));
                    }
                }
                (None, Some(part)) => {
                    let Some(added) = document.insert_line_after(last, &SharedLine::new(line))
                    else {
                        continue;
                    };
                    last = added;
                    let origin = Origin {
                        id: block.id.clone(),
                        kind: OriginKind::KaraokePart(part),
                        group: group.clone(),
                        shown: Arc::default(),
                    };
                    origins.insert(last, origin);
                }
                (None, None) => {}
            }
            if let (Some(line), Some(origin)) = (document.line(last), origins.get_mut(&last)) {
                origin.shown = Arc::clone(line.as_arc());
            }
        }
        for line in lines.into_values() {
            document.remove_line(line);
            origins.remove(&line);
        }
    }
}
