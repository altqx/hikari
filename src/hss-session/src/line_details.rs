use crate::binding::HssBinding;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssId, LineBlock, LineStatus};
use hikari_subtitle::LineId;
use std::collections::HashMap;

/// What a `.hss` says about a Line that an ASS Line can't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineDetails {
    pub speaker: Option<String>,
    pub status: Option<LineStatus>,
    pub forced: bool,
    pub sound: bool,
}

impl LineDetails {
    fn of(block: &LineBlock) -> Self {
        Self {
            speaker: block.speaker.clone(),
            status: block.status,
            forced: block.forced,
            sound: block.sound,
        }
    }
}

impl HssBinding {
    /// The current details of the Document's Lines, included ones too. A Line without any is left out.
    pub fn line_details(&self, document: &SubtitleDocument) -> HashMap<LineId, LineDetails> {
        let included = self.included.iter().flat_map(|i| &i.blocks);
        let blocks = self.hss.blocks.iter().chain(included.map(|(b, _)| b));
        let by_id: HashMap<&HssId, LineDetails> = blocks
            .filter_map(|block| match block {
                HssBlock::Line(line) => Some((&line.id, LineDetails::of(line))),
                _ => None,
            })
            .filter(|(_, details)| *details != LineDetails::default())
            .collect();
        if by_id.is_empty() {
            return HashMap::new();
        }
        document
            .lines()
            .filter_map(|line| {
                let details = by_id.get(&self.origins.get(&line.id)?.id)?;
                Some((line.id, details.clone()))
            })
            .collect()
    }
}
