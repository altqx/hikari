use crate::binding::HssBinding;
use crate::project::OriginKind;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssDocument};
use hikari_subtitle::NativeSource;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HssEditError<E> {
    NotHss,
    ReadOnly,
    /// The edit changed something other than chapters, editions, mux blocks and generators.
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

/// The blocks the Document has its own copy of, with their places.
fn other_blocks(hss: &HssDocument) -> impl Iterator<Item = (usize, &HssBlock)> {
    let blocks = hss.blocks.iter().enumerate();
    blocks.filter(|(_, block)| !is_editable(block))
}

fn same_beyond_editable(before: &HssDocument, after: &HssDocument) -> bool {
    before.source == after.source
        && before.encoding == after.encoding
        && before.version == after.version
        && before.read_only == after.read_only
        && before.header == after.header
        && other_blocks(before)
            .map(|(_, block)| block)
            .eq(other_blocks(after).map(|(_, block)| block))
}

/// A block that isn't marked keeps the bytes it was read from, so a change to it would be lost.
fn mark_changed(before: &HssDocument, after: &mut HssDocument) {
    let read: HashMap<usize, &HssBlock> = before
        .blocks
        .iter()
        .filter_map(|block| Some((block.meta()?.span.offset, block)))
        .collect();
    for block in after.blocks.iter_mut().filter(|block| is_editable(block)) {
        let offset = block.meta().map(|meta| meta.span.offset);
        let as_read = offset.and_then(|offset| read.get(&offset));
        if as_read.is_none_or(|read| **read != *block)
            && let Some(meta) = block.meta_mut()
        {
            meta.edited = true;
        }
    }
}

/// Changes the chapters, editions, mux blocks, templates, graphs, effects and motion of a `.hss` Document. Run it in a Command, so that undo brings them back.
///
/// [`HssBinding::hss`] then gives the changed blocks. On an error the Document is unchanged.
pub fn edit_hss<E>(
    document: &mut SubtitleDocument,
    edit: impl FnOnce(&mut HssDocument) -> Result<(), E>,
) -> Result<(), HssEditError<E>> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    if binding.hss.is_read_only() {
        return Err(HssEditError::ReadOnly);
    }
    let mut hss = HssDocument::clone(&binding.hss);
    edit(&mut hss).map_err(HssEditError::Edit)?;
    if !same_beyond_editable(&binding.hss, &hss) {
        return Err(HssEditError::OtherBlocks);
    }
    mark_changed(&binding.hss, &mut hss);

    let mut changed = binding.clone();
    let places: HashMap<usize, usize> = other_blocks(&binding.hss)
        .zip(other_blocks(&hss))
        .map(|((before, _), (after, _))| (before, after))
        .collect();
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
    document.set_native(Some(NativeSource::new(changed)));
    Ok(())
}
