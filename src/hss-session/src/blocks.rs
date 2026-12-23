use crate::binding::{HssBinding, HssSaveRefusal};
use crate::project::OriginKind;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssId, parse_hss};
use hikari_subtitle::LineId;
use std::collections::HashMap;

/// A block of an open `.hss`, as the Document is now.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenBlock {
    pub block: HssBlock,
    /// The Line it shows in, the main one of a karaoke block and the first one of a group.
    pub line: Option<LineId>,
    /// The file it is included from, relative to the open file.
    pub included_from: Option<String>,
}

impl HssBinding {
    /// The Lines and karaoke of the included files, then the file's own blocks as a save would write them.
    pub fn open_blocks(
        &self,
        document: &SubtitleDocument,
    ) -> Result<Vec<OpenBlock>, HssSaveRefusal> {
        let own = if self.hss.is_read_only() {
            self.hss.blocks.clone()
        } else {
            parse_hss(&self.encode(document)?.bytes).document.blocks
        };
        let mut lines: HashMap<(HssId, bool), LineId> = HashMap::new();
        for line in document.lines() {
            if let Some(id) = self.hss_id(line.id) {
                let origin = self.origins.get(&line.id).map(|origin| &origin.kind);
                let is_included = matches!(origin, Some(OriginKind::Included { .. }));
                lines.entry((id, is_included)).or_insert(line.id);
            }
        }
        let line_of = |block: &HssBlock, is_included| {
            let id = block.id()?.clone();
            lines.get(&(id, is_included)).copied()
        };
        let included = self.included.iter().flat_map(|included| &included.blocks);
        let included = included.map(|(block, file)| OpenBlock {
            line: line_of(block, true),
            block: block.clone(),
            included_from: Some(file.clone()),
        });
        let own = own.into_iter().map(|block| OpenBlock {
            line: line_of(&block, false),
            block,
            included_from: None,
        });
        Ok(included.chain(own).collect())
    }
}
