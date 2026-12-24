use crate::binding::HssBinding;
use crate::edit::{HssEditError, edit_hss};
use crate::project::OriginKind;
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::{
    BlockMeta, EffectBlock, EffectKind, ExtraItem, HssBlock, HssDocument, HssId, IdError,
};
use hikari_subtitle::{GroupMarker, LineId};
use std::collections::BTreeSet;

/// Why a tool can't make a Line the source of its effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectRefusal {
    /// It is karaoke, from an included file, or the name of a group.
    NotALine(LineId),
    /// Another effect or motion, see [`generator_of`], or a graph makes Lines from it.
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

/// Takes `sources` out of every effect and motion block, with the changes of their generated Lines, but for those of
/// a block that `still_makes` picks. Gives how many changes went, for [`note_left_out`](crate::note_left_out).
pub fn release_effects(
    hss: &mut HssDocument,
    sources: &[HssId],
    still_makes: impl Fn(&HssBlock) -> bool,
) -> usize {
    let still: BTreeSet<HssId> = hss
        .blocks
        .iter()
        .filter(|block| still_makes(block))
        .filter_map(|block| block.id().cloned())
        .collect();
    release_sources(hss, sources, |_| true);
    let before = hss.blocks.len();
    hss.blocks.retain(|block| match block {
        HssBlock::Change(change) => !sources.contains(&change.source) || still.contains(&change.by),
        _ => true,
    });
    before - hss.blocks.len()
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

/// Whether an effect or motion can be on `line`: not on karaoke, an included Line or the name of a group.
pub fn is_effect_line(document: &SubtitleDocument, binding: &HssBinding, line: LineId) -> bool {
    let names_group = document
        .line(line)
        .is_some_and(|line| line.group == GroupMarker::Description);
    let origin = binding.origin(line).map(|origin| &origin.kind);
    !names_group && matches!(origin, None | Some(OriginKind::Own { .. }))
}

/// Whether [`set_effect`] can give each of `lines` an effect of this kind.
pub fn check_effect(
    document: &SubtitleDocument,
    lines: &[LineId],
    kind: &EffectKind,
) -> Result<(), EffectRefusal> {
    let Some(binding) = HssBinding::of(document) else {
        return Ok(());
    };
    let chosen = binding.hss.lines_chosen_by_graphs();
    for &line in lines {
        if !is_effect_line(document, binding, line) {
            return Err(EffectRefusal::NotALine(line));
        }
        let id = binding.hss_id(line);
        let made_by = id.as_ref();
        let made_by = made_by.and_then(|id| generator_of(&binding.hss, id));
        let same = |made_by: &HssBlock| matches!(made_by, HssBlock::Effect(e) if e.kind == *kind);
        let by_other = match made_by {
            Some(made_by) => !same(made_by),
            None => id.is_some_and(|id| chosen.contains(&id)),
        };
        if by_other {
            return Err(EffectRefusal::OtherGenerator(line));
        }
    }
    Ok(())
}

/// Gives each of `lines` an effect with these settings: changes the one of this kind it has, or adds one.
/// `false` when every Line had it already. Run it in a Command.
pub fn set_effect(
    document: &mut SubtitleDocument,
    lines: &[LineId],
    kind: &EffectKind,
    items: &[ExtraItem],
) -> Result<bool, HssEditError<EffectRefusal>> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    let binding = binding.clone();
    check_effect(document, lines, kind).map_err(HssEditError::Edit)?;
    let ids = binding.ids_for(lines, lines.len());
    let (sources, new_ids) = ids.map_err(|error| HssEditError::Edit(EffectRefusal::Id(error)))?;
    let mut new_ids = new_ids.into_iter();
    let mut changed = false;
    edit_hss(document, |hss| {
        for (&line, source) in lines.iter().zip(sources) {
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
            let Some(id) = new_ids.next() else {
                break;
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

/// [`set_effect`] as one undo step called `name`, or none when nothing changes.
pub fn apply_effect(
    session: &mut DocumentSession,
    name: &str,
    lines: &[LineId],
    kind: &EffectKind,
    items: &[ExtraItem],
) -> Result<(), HssEditError<EffectRefusal>> {
    let mut outcome = Err(HssEditError::ReadOnly);
    let command = Command::new(name, session.revision(), BTreeSet::new(), true, |doc| {
        outcome = set_effect(doc, lines, kind, items);
        outcome == Ok(true)
    });
    let ran = session.run(command);
    if outcome? && ran.is_err() {
        return Err(HssEditError::ReadOnly);
    }
    Ok(())
}
