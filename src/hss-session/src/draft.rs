use hikari_hss::{HssBlock, HssDocument, HssHeader, LineBlock, encode_with_blocks};
use std::ops::Deref;

/// A block of the file to write: one of the opened file's, or a changed or new one.
#[derive(Clone)]
pub(crate) enum DraftBlock<'a> {
    Kept(&'a HssBlock),
    Changed(Box<HssBlock>),
}

impl Deref for DraftBlock<'_> {
    type Target = HssBlock;

    fn deref(&self) -> &HssBlock {
        match self {
            Self::Kept(block) => block,
            Self::Changed(block) => block,
        }
    }
}

impl From<HssBlock> for DraftBlock<'_> {
    fn from(block: HssBlock) -> Self {
        Self::Changed(Box::new(block))
    }
}

impl From<LineBlock> for DraftBlock<'_> {
    fn from(block: LineBlock) -> Self {
        HssBlock::Line(block).into()
    }
}

/// The file to write, borrowing every block of the opened one that didn't change.
pub(crate) struct Draft<'a> {
    opened: &'a HssDocument,
    pub header: HssHeader,
    pub blocks: Vec<DraftBlock<'a>>,
}

impl<'a> Draft<'a> {
    pub(crate) fn of(opened: &'a HssDocument) -> Self {
        Self {
            opened,
            header: opened.header.clone(),
            blocks: opened.blocks.iter().map(DraftBlock::Kept).collect(),
        }
    }

    /// Adds `added`, blocks of one kind, after the last of that kind, or where the kind goes when there is none.
    pub(crate) fn insert_in_order(&mut self, added: Vec<DraftBlock<'a>>) {
        let Some(order) = added.first().map(|block| block.canonical_order()) else {
            return;
        };
        let at = self
            .blocks
            .iter()
            .rposition(|block| block.canonical_order() <= order)
            .map_or(0, |last| last + 1);
        self.blocks.splice(at..at, added);
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        encode_with_blocks(
            self.opened,
            &self.header,
            self.blocks.iter().map(Deref::deref),
        )
    }

    /// The file without the Line blocks that keep the bytes they were read from.
    pub(crate) fn encode_unread(&self) -> Vec<u8> {
        let unread = self
            .blocks
            .iter()
            .filter(|block| !matches!(block, DraftBlock::Kept(HssBlock::Line(_))));
        encode_with_blocks(self.opened, &self.header, unread.map(Deref::deref))
    }
}
