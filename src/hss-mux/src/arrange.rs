use hikari_hss::{HssBlock, HssId};
use std::collections::HashSet;

pub(crate) enum Placed {
    /// The file's block with this id, changed or not.
    Kept(HssBlock),
    New(HssBlock),
}

/// Puts `placed` where the blocks of the same kind are, and drops the ones it leaves out.
/// Kept blocks fill the places of kept blocks, so other blocks and comments don't move. New ones directly follow the block before them.
pub(crate) fn arrange(
    mut blocks: Vec<HssBlock>,
    placed: Vec<Placed>,
    is_kind: fn(&HssBlock) -> bool,
    rank: u8,
) -> Vec<HssBlock> {
    let kept: HashSet<HssId> = placed
        .iter()
        .filter(|p| !p.is_new())
        .filter_map(|p| p.block().id().cloned())
        .collect();
    let mut placed = placed.into_iter().peekable();
    if kept.is_empty() {
        blocks.retain(|b| !is_kind(b));
        let at = blocks
            .iter()
            .rposition(|b| b.canonical_order() <= rank)
            .map_or(0, |i| i + 1);
        blocks.splice(at..at, placed.map(Placed::into_block));
        return blocks;
    }
    let mut out = Vec::with_capacity(blocks.len() + placed.len());
    for block in blocks {
        if !block.id().is_some_and(|id| kept.contains(id)) {
            if !is_kind(&block) {
                out.push(block);
            }
            continue;
        }
        while let Some(new) = placed.next_if(Placed::is_new) {
            out.push(new.into_block());
        }
        out.extend(placed.next().map(Placed::into_block));
        while let Some(new) = placed.next_if(Placed::is_new) {
            out.push(new.into_block());
        }
    }
    out
}

impl Placed {
    pub(crate) fn block(&self) -> &HssBlock {
        match self {
            Self::Kept(block) | Self::New(block) => block,
        }
    }

    fn is_new(&self) -> bool {
        matches!(self, Self::New(_))
    }

    fn into_block(self) -> HssBlock {
        match self {
            Self::Kept(block) | Self::New(block) => block,
        }
    }
}
