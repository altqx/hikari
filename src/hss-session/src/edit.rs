use crate::binding::HssBinding;
use crate::notes::is_property;
use crate::project::OriginKind;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssDocument, HssHeader};
use hikari_subtitle::NativeSource;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HssEditError<E> {
    NotHss,
    ReadOnly,
    /// The edit changed something the Document has its own copy of, such as a Line, a style or a note that is a property.
    OtherBlocks,
    Edit(E),
}

fn is_editable(block: &HssBlock) -> bool {
    match block {
        HssBlock::Edition(_)
        | HssBlock::Chapter(_)
        | HssBlock::Mux(_)
        | HssBlock::MuxTrack(_)
        | HssBlock::MuxAttachment(_)
        | HssBlock::Template(_)
        | HssBlock::Graph(_)
        | HssBlock::Effect(_)
        | HssBlock::Motion(_)
        | HssBlock::Change(_) => true,
        HssBlock::Note(note) => !is_property(note),
        _ => false,
    }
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
        if (is_editable(block) || matches!(block, HssBlock::Karaoke(_)))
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

/// Changes a `.hss` Document's templates, graphs, effects, motion, chapters, editions, mux blocks, karaoke and the
/// notes that aren't properties, and the header's `seed:` and `engine:`. Run it in a Command, so that undo brings
/// them back.
///
/// Karaoke blocks can change but not come, go or move to another group; their Lines in the Document follow.
/// [`HssBinding::hss`] then gives the changed blocks. On an error the Document is unchanged.
pub fn edit_hss<E>(
    document: &mut SubtitleDocument,
    edit: impl FnOnce(&mut HssDocument) -> Result<(), E>,
) -> Result<(), HssEditError<E>> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    if binding.hss.is_read_only() {
        return Err(HssEditError::ReadOnly);
    }
    let before = binding.with_edited_karaoke();
    let mut hss = before.clone();
    edit(&mut hss).map_err(HssEditError::Edit)?;
    if !is_allowed(&before, &hss) {
        return Err(HssEditError::OtherBlocks);
    }
    mark_changed(&before, &mut hss);

    let mut changed = binding.clone();
    let mut places = HashMap::new();
    let mut karaoke = Vec::new();
    for ((at, before), (now_at, after)) in placed_blocks(&before).zip(placed_blocks(&hss)) {
        places.insert(at, now_at);
        if let (HssBlock::Karaoke(before), HssBlock::Karaoke(after)) = (before, after)
            && before != after
        {
            let known = &mut Arc::make_mut(&mut changed.karaoke).blocks;
            let known = known.entry(before.id.clone());
            known.or_insert_with(|| Arc::new(HssBlock::Karaoke(before.clone())));
            karaoke.push(after.clone());
        }
    }
    for origin in changed.opened_origins_mut() {
        match &mut origin.kind {
            OriginKind::Own { block }
            | OriginKind::Karaoke { block: Some(block) }
            | OriginKind::Group { block } => *block = places[&*block],
            OriginKind::Karaoke { block: None }
            | OriginKind::KaraokePart(_)
            | OriginKind::Included { .. } => {}
        }
    }
    changed.hss = Arc::new(hss);
    for block in karaoke {
        changed.show_block(document, block);
    }
    document.set_native(Some(NativeSource::new(changed)));
    Ok(())
}
