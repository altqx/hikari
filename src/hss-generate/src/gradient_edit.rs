use crate::gradient::{blends_its_sources, gradient_spec, write_gradient};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::{BlockMeta, EffectBlock, EffectKind, HssBlock, HssDocument, HssId};
use hikari_hss_session::{HssBinding, edit_hss, generator_of, insert_block, release_sources};
use hikari_subtitle::LineId;
use hikari_visual_tools::{GradientRefusal, GradientSpec, KeptGradient, gradient_shares_a_block};
use std::collections::{BTreeSet, HashMap, HashSet};

fn as_gradient(block: &HssBlock) -> Option<&EffectBlock> {
    match block {
        HssBlock::Effect(effect) if effect.kind == EffectKind::Gradient => Some(effect),
        _ => None,
    }
}

fn is_gradient(block: &HssBlock) -> bool {
    as_gradient(block).is_some()
}

/// The gradient block of each of `lines`, as the gradient tool shows it. `None` when it has none, or one the tool can't use.
pub fn kept_gradients(document: &SubtitleDocument, lines: &[LineId]) -> Vec<Option<KeptGradient>> {
    let none = || vec![None; lines.len()];
    let Some(binding) = HssBinding::of(document) else {
        return none();
    };
    let mut gradients = binding
        .hss()
        .blocks
        .iter()
        .filter_map(as_gradient)
        .peekable();
    if gradients.peek().is_none() {
        return none();
    }
    let of = |&line: &LineId| Some((binding.hss_id(line)?, line));
    let mut shown: HashMap<HssId, LineId> = lines.iter().filter_map(of).collect();
    let gradients: Vec<&EffectBlock> = gradients
        .filter(|effect| effect.sources.iter().any(|id| shown.contains_key(id)))
        .collect();
    let others: HashSet<&HssId> = gradients
        .iter()
        .flat_map(|effect| &effect.sources)
        .filter(|id| !shown.contains_key(*id))
        .collect();
    if !others.is_empty() {
        let all = document.lines().filter_map(|line| of(&line.id));
        let others: Vec<_> = all.filter(|(id, _)| others.contains(id)).collect();
        shown.extend(others);
    }
    let mut kept = none();
    for effect in gradients {
        let from: Vec<LineId> = effect
            .sources
            .iter()
            .filter_map(|id| shown.get(id).copied())
            .collect();
        let places = lines.iter().zip(&mut kept);
        let empty: Vec<_> = places
            .filter(|(line, kept)| kept.is_none() && from.contains(line))
            .collect();
        if empty.is_empty() {
            continue;
        }
        let Ok(spec) = gradient_spec(effect) else {
            continue;
        };
        for (_, kept) in empty {
            *kept = Some(KeptGradient {
                spec: spec.clone(),
                lines: from.clone(),
            });
        }
    }
    kept
}

/// Makes a `.hss` keep `spec` for `lines`: as one block when the gradient runs from Line to Line, else one for each Line.
pub fn set_gradient(
    session: &mut DocumentSession,
    name: &str,
    lines: &[LineId],
    spec: &GradientSpec,
) -> Result<(), GradientRefusal> {
    let refused = GradientRefusal::NotEditable;
    let binding = HssBinding::of(session.document())
        .filter(|_| !lines.is_empty())
        .ok_or(refused)?;
    let sources: Vec<HssId> = lines
        .iter()
        .map(|&line| binding.id_for(line))
        .collect::<Result<_, _>>()
        .map_err(|_| refused)?;
    let is_locked = lines.iter().any(|&line| session.line_lock(line).is_some());
    let is_other_block = binding.hss().blocks.iter().any(|block| {
        !matches!(block, HssBlock::Line(_)) && block.id().is_some_and(|id| sources.contains(id))
    });
    if is_locked || is_other_block {
        return Err(GradientRefusal::NotOwnLine);
    }
    let made_by = |id: &HssId| generator_of(binding.hss(), id);
    let chosen = binding.hss().lines_chosen_by_graphs();
    let is_others = |id: &HssId| made_by(id).map_or(chosen.contains(id), |by| !is_gradient(by));
    if sources.iter().any(is_others) {
        return Err(GradientRefusal::AnotherTool);
    }
    let new_ids: Vec<HssId> = sources
        .iter()
        .map(|_| binding.id_for_block())
        .collect::<Result<_, _>>()
        .map_err(|_| refused)?;
    let touched: BTreeSet<LineId> = lines.iter().copied().collect();
    let revision = session.revision();
    let edit = |document: &mut SubtitleDocument| {
        let edited = edit_hss(document, |hss| {
            write_blocks(hss, &sources, new_ids, spec);
            Ok::<(), ()>(())
        });
        edited.is_ok()
    };
    session
        .run(Command::new(name, revision, touched, true, edit))
        .map_err(|_| refused)
}

fn write_blocks(
    hss: &mut HssDocument,
    sources: &[HssId],
    new_ids: Vec<HssId>,
    spec: &GradientSpec,
) {
    let mut old: Vec<EffectBlock> = hss
        .blocks
        .iter()
        .filter_map(as_gradient)
        .filter(|effect| effect.sources.iter().all(|id| sources.contains(id)))
        .cloned()
        .collect();
    let blending: Vec<HssId> = hss
        .blocks
        .iter()
        .filter_map(as_gradient)
        .filter(|effect| blends_its_sources(effect))
        .map(|effect| effect.id.clone())
        .collect();
    let size = if gradient_shares_a_block(spec) {
        sources.len()
    } else {
        1
    };
    let groups = sources.chunks(size);
    let effects: Vec<EffectBlock> = groups
        .zip(new_ids)
        .map(|(group, id)| {
            let known = old
                .iter()
                .position(|effect| effect.sources == group)
                .or_else(|| old.iter().position(|e| e.sources.contains(&group[0])));
            let mut effect = known.map_or_else(
                || EffectBlock {
                    id,
                    kind: EffectKind::Gradient,
                    sources: Vec::new(),
                    seed: None,
                    items: Vec::new(),
                    meta: BlockMeta::edited_default(),
                },
                |at| old.remove(at),
            );
            effect.sources = group.to_vec();
            write_gradient(&mut effect, spec);
            effect
        })
        .collect();

    let is_rewritten =
        |block: &HssBlock| effects.iter().any(|effect| block.id() == Some(&effect.id));
    release_sources(hss, sources, |block| {
        is_gradient(block) && !is_rewritten(block)
    });
    hss.blocks.retain(|block| {
        as_gradient(block).is_none_or(|effect| {
            let has_nothing_to_blend_with =
                effect.sources.len() == 1 && blending.contains(&effect.id);
            is_rewritten(block) || !has_nothing_to_blend_with
        })
    });
    for effect in effects {
        let place = hss
            .blocks
            .iter_mut()
            .find(|block| block.id() == Some(&effect.id));
        match place {
            Some(block) => *block = HssBlock::Effect(effect),
            None => insert_block(hss, HssBlock::Effect(effect)),
        }
    }
}
