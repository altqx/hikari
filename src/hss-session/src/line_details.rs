use crate::binding::HssBinding;
use hikari_document::SubtitleDocument;
use hikari_hss::LineBlock;
use hikari_subtitle::{LineDetails, LineId};
use std::collections::HashMap;

impl HssBinding {
    /// The current details of the Document's Lines, included ones too. A Line without any is left out.
    pub fn line_details(&self, document: &SubtitleDocument) -> HashMap<LineId, LineDetails> {
        document
            .lines()
            .filter(|line| !line.details.is_empty())
            .map(|line| (line.id, LineDetails::clone(&line.details)))
            .collect()
    }
}

/// Writes the details that differ from `shown`, so a blank `speaker:` stays as it was read.
pub(crate) fn apply_details(block: &mut LineBlock, shown: &LineDetails, wanted: &LineDetails) {
    if wanted.speaker != shown.speaker {
        block.speaker.clone_from(&wanted.speaker);
    }
    block.status = wanted.status;
    block.forced = wanted.forced;
    block.sound = wanted.sound;
}
