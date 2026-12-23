use crate::binding::HssBinding;
use crate::edit::{HssEditError, edit_hss};
use crate::project::OriginKind;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, EffectBlock, EffectKind, ExtraItem, HssBlock, HssDocument, HssId, IdError,
};
use hikari_subtitle::LineId;

/// Why a tool can't make a Line the source of its effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectRefusal {
    Karaoke(LineId),
    /// Another effect or motion makes Lines from it, see [`generator_of`].
    OtherGenerator(LineId),
    Id(IdError),
}

fn makes_lines_of(block: &HssBlock, source: &HssId) -> bool {
    match block {
        HssBlock::Effect(effect) => effect.sources.contains(source),
        HssBlock::Motion(motion) => motion.sources.contains(source),
        _ => false,
    }
}

/// The effect or motion block that `source` is a source of.
pub fn generator_of<'a>(hss: &'a HssDocument, source: &HssId) -> Option<&'a HssBlock> {
    let mut blocks = hss.blocks.iter();
    blocks.find(|block| makes_lines_of(block, source))
}

/// The effect of this kind that `line` is a source of.
pub fn effect_of<'a>(
    document: &'a SubtitleDocument,
    line: LineId,
    kind: &EffectKind,
) -> Option<&'a EffectBlock> {
    let binding = HssBinding::of(document)?;
    match generator_of(&binding.hss, &binding.hss_id(line)?)? {
        HssBlock::Effect(effect) if effect.kind == *kind => Some(effect),
        _ => None,
    }
}

/// Adds `block` after the last one of its kind.
pub fn insert_block(hss: &mut HssDocument, block: HssBlock) {
    let order = block.canonical_order();
    let last = hss
        .blocks
        .iter()
        .rposition(|other| other.canonical_order() <= order);
    hss.blocks.insert(last.map_or(0, |last| last + 1), block);
}

/// Takes `sources` out of the effect and motion blocks `of` picks, and out of the file each block with no source left.
pub fn release_sources(hss: &mut HssDocument, sources: &[HssId], of: impl Fn(&HssBlock) -> bool) {
    hss.blocks.retain_mut(|block| {
        if !of(block) {
            return true;
        }
        let from = match block {
            HssBlock::Effect(effect) => &mut effect.sources,
            HssBlock::Motion(motion) => &mut motion.sources,
            _ => return true,
        };
        let before = from.len();
        from.retain(|source| !sources.contains(source));
        from.len() == before || !from.is_empty()
    });
}

fn with_comments_of(items: &[ExtraItem], before: &[ExtraItem]) -> Vec<ExtraItem> {
    let mut before: Vec<&ExtraItem> = before.iter().collect();
    let mut comments_of = |key: &str| {
        let at = before.iter().position(|item| item.key() == key)?;
        match before.remove(at) {
            ExtraItem::Field { comments, .. } | ExtraItem::Flag { comments, .. } => {
                Some(comments.clone())
            }
        }
    };
    let mut items = items.to_vec();
    for item in &mut items {
        if let Some(kept) = comments_of(item.key()) {
            match item {
                ExtraItem::Field { comments, .. } | ExtraItem::Flag { comments, .. } => {
                    *comments = kept;
                }
            }
        }
    }
    items
}

/// Gives each of `lines` an effect with these settings: changes the one of this kind it has, or adds one.
/// `false` when every Line had it already. Run it in a Command.
pub fn set_effect(
    document: &mut SubtitleDocument,
    lines: &[LineId],
    kind: &EffectKind,
    items: &[ExtraItem],
) -> Result<bool, HssEditError<EffectRefusal>> {
    let binding = HssBinding::of(document)
        .ok_or(HssEditError::NotHss)?
        .clone();
    let mut changed = false;
    edit_hss(document, |hss| {
        for &line in lines {
            let origin = binding.origins.get(&line).map(|origin| &origin.kind);
            if matches!(
                origin,
                Some(OriginKind::Karaoke { .. } | OriginKind::KaraokePart(_))
            ) {
                return Err(EffectRefusal::Karaoke(line));
            }
            let source = binding.id_for(line).map_err(EffectRefusal::Id)?;
            let made_by = hss.blocks.iter().position(|b| makes_lines_of(b, &source));
            match made_by.map(|at| &mut hss.blocks[at]) {
                Some(HssBlock::Effect(effect)) if effect.kind == *kind => {
                    let items = with_comments_of(items, &effect.items);
                    changed |= items != effect.items;
                    effect.items = items;
                    continue;
                }
                Some(_) => return Err(EffectRefusal::OtherGenerator(line)),
                None => {}
            }
            let id = loop {
                let id = binding.id_for_block().map_err(EffectRefusal::Id)?;
                if hss.block_by_id(&id).is_none() {
                    break id;
                }
            };
            insert_block(
                hss,
                HssBlock::Effect(EffectBlock {
                    id,
                    kind: kind.clone(),
                    sources: vec![source],
                    seed: None,
                    items: items.to_vec(),
                    meta: BlockMeta::edited_default(),
                }),
            );
            changed = true;
        }
        Ok(())
    })?;
    Ok(changed)
}
