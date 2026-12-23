use crate::binding::HssBinding;
use crate::edit::edit_hss;
use crate::effects::insert_block;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, IdError, TemplateBlock, TemplaterKind};
use hikari_subtitle::{LineFields, LineId};
use std::collections::HashSet;

/// Puts the template and code Lines of a Document that was converted from an `.ass` into blocks, as ASS import does.
/// Run it in a Command, after [`karaoke_to_blocks`](crate::karaoke_to_blocks), which reads them. Gives how many it put
/// in.
pub fn templates_to_blocks(document: &mut SubtitleDocument, templater: TemplaterKind) -> usize {
    let Some(binding) = HssBinding::of(document) else {
        return 0;
    };
    let lines: Vec<_> = document
        .lines()
        .filter(|line| TemplateBlock::is_aegisub_line(&line.view()))
        .collect();
    let blocks = lines.iter().map(|line| {
        let id = binding.id_for_block()?;
        Ok(TemplateBlock::from_aegisub_line(
            id,
            &line.view(),
            templater,
        ))
    });
    let Ok(blocks) = blocks.collect::<Result<Vec<_>, IdError>>() else {
        return 0;
    };
    let taken: HashSet<LineId> = lines.iter().map(|line| line.id).collect();
    let added = edit_hss(document, |hss| {
        for block in blocks {
            insert_block(hss, HssBlock::Template(block));
        }
        Ok::<_, IdError>(())
    });
    if added.is_err() {
        return 0;
    }
    document.remove_lines_if(|line| taken.contains(&line.id))
}
