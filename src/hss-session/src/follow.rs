use crate::binding::HssBinding;
use crate::change_follow::{follow_changes, note_left_out};
use crate::edit::edit_hss;
use crate::effects::{insert_block, release_sources};
use crate::project::OriginKind;
use crate::split_groups::join_parts;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, EffectBlock, HssBlock, HssDocument, HssId, MotionBlock, encode_block, parse_hss,
};
use hikari_subtitle::LineId;
use std::collections::{HashMap, HashSet};

/// The copies of each original, in the order they were made.
type Copies = HashMap<HssId, Vec<HssId>>;

fn sources_of(block: &HssBlock) -> &[HssId] {
    match block {
        HssBlock::Effect(effect) => &effect.sources,
        HssBlock::Motion(motion) => &motion.sources,
        _ => &[],
    }
}

fn effect_sources(hss: &HssDocument) -> HashSet<&HssId> {
    hss.blocks.iter().flat_map(sources_of).collect()
}

/// The sources of each copy of a whole effect: every source was copied as often. Else the copies join the block itself.
fn whole_copies(effect: &EffectBlock, copies: &Copies) -> Option<Vec<Vec<HssId>>> {
    let made = effect.sources.iter().map(|source| copies.get(source));
    let made: Vec<&Vec<HssId>> = made.collect::<Option<_>>()?;
    let count = made.first()?.len();
    let nth = |nth: usize| made.iter().map(|copies| copies[nth].clone()).collect();
    let is_whole = made.iter().all(|copies| copies.len() == count);
    is_whole.then(|| (0..count).map(nth).collect())
}

fn with_copies(sources: &mut Vec<HssId>, copies: &Copies) {
    let before = std::mem::take(sources);
    for source in before {
        let copied = copies.get(&source).cloned().unwrap_or_default();
        sources.push(source);
        sources.extend(copied);
    }
}

/// Keeps the blocks that are about Lines right after an edit of them: see [`hikari_subtitle::NativeFormat::follow`].
pub(crate) fn follow(before: &SubtitleDocument, after: &mut SubtitleDocument) -> bool {
    follow_effects(before, after) && follow_changes(before, after) && join_parts(before, after)
}

fn follow_effects(before: &SubtitleDocument, after: &mut SubtitleDocument) -> bool {
    let (Some(was), Some(binding)) = (HssBinding::of(before), HssBinding::of(after)) else {
        return true;
    };
    let sources = effect_sources(&binding.hss);
    if sources.is_empty() {
        return true;
    }

    let is_part = |line: &LineId| {
        let origin = was.origin(*line);
        origin.is_some_and(|origin| matches!(origin.kind, OriginKind::KaraokePart(_)))
    };
    let removed: Vec<HssId> = after
        .touched()
        .iter()
        .filter(|&&line| after.line(line).is_none() && before.line(line).is_some())
        .filter(|line| !is_part(line))
        .filter_map(|&line| was.hss_id(line))
        .filter(|id| sources.contains(id))
        .collect();
    let copied: Vec<(LineId, HssId)> = after
        .copies()
        .iter()
        .filter(|&&(copy, _)| after.line(copy).is_some())
        .filter(|(copy, _)| {
            binding
                .hss_id(*copy)
                .is_none_or(|id| !sources.contains(&id))
        })
        .filter_map(|&(copy, of)| Some((copy, binding.hss_id(of)?)))
        .filter(|(_, of)| sources.contains(of))
        .collect();
    if removed.is_empty() && copied.is_empty() {
        return true;
    }

    let lines: Vec<LineId> = copied.iter().map(|(line, _)| *line).collect();
    let Ok((line_ids, mut block_ids)) = binding.ids_for(&lines, copied.len()) else {
        return false;
    };
    let mut copies = Copies::new();
    for ((_, of), copy) in copied.into_iter().zip(line_ids) {
        copies.entry(of).or_default().push(copy);
    }
    let joins_an_effect = binding.hss.blocks.iter().any(|block| {
        matches!(block, HssBlock::Effect(effect)
            if whole_copies(effect, &copies).is_none()
                && effect.sources.iter().any(|source| copies.contains_key(source)))
    });
    let rows: HashMap<HssId, usize> = if joins_an_effect {
        let ids = after.lines().map(|line| binding.hss_id(line.id));
        let ids = ids.enumerate().filter_map(|(row, id)| Some((id?, row)));
        ids.collect()
    } else {
        HashMap::new()
    };

    let edited = edit_hss(after, |hss| {
        for mut block in std::mem::take(&mut hss.blocks) {
            let mut added = Vec::new();
            match &mut block {
                HssBlock::Motion(motion) => with_copies(&mut motion.sources, &copies),
                HssBlock::Effect(effect) => match whole_copies(effect, &copies) {
                    Some(copied) => {
                        for sources in copied {
                            let id = block_ids.pop().ok_or(())?;
                            added.push(HssBlock::Effect(EffectBlock {
                                id,
                                sources,
                                meta: BlockMeta::edited_default(),
                                ..effect.clone()
                            }));
                        }
                    }
                    None if effect.sources.iter().any(|of| copies.contains_key(of)) => {
                        with_copies(&mut effect.sources, &copies);
                        effect.sources.sort_by_key(|source| rows.get(source));
                    }
                    None => {}
                },
                _ => {}
            }
            hss.blocks.push(block);
            hss.blocks.append(&mut added);
        }
        release_sources(hss, &removed, |_| true);
        Ok::<(), ()>(())
    });
    edited.is_ok()
}

const NO_SOURCE: &str = "-";

/// The effects, the motion and the changed generated Lines of the Lines `is_copied` picks, for [`paste_effects`]. Empty when they have none.
pub fn copied_effects(document: &SubtitleDocument, is_copied: impl Fn(LineId) -> bool) -> String {
    let Some(binding) = HssBinding::of(document) else {
        return String::new();
    };
    let sources = clipboard_sources(&binding.hss);
    if sources.is_empty() {
        return String::new();
    }
    let rows: Vec<Option<HssId>> = document
        .lines()
        .filter(|line| is_copied(line.id))
        .map(|line| {
            let origin = binding.origin(line.id);
            let is_part =
                origin.is_some_and(|origin| matches!(origin.kind, OriginKind::KaraokePart(_)));
            let id = binding.hss_id(line.id).filter(|_| !is_part);
            id.filter(|id| sources.contains(id))
        })
        .collect();
    let copied: HashSet<&HssId> = rows.iter().flatten().collect();
    let mut blocks = Vec::new();
    for block in &binding.hss.blocks {
        let mut block = block.clone();
        let is_copied = match &mut block {
            HssBlock::Effect(EffectBlock { sources, .. })
            | HssBlock::Motion(MotionBlock { sources, .. }) => {
                sources.retain(|source| copied.contains(source));
                !sources.is_empty()
            }
            HssBlock::Change(change) => copied.contains(&change.source),
            _ => false,
        };
        if is_copied {
            blocks.push(encode_block(&block));
        }
    }
    if blocks.is_empty() {
        return String::new();
    }
    let ids = rows
        .iter()
        .map(|id| id.as_ref().map_or(NO_SOURCE, HssId::as_str));
    let ids: Vec<&str> = ids.collect();
    let blocks = String::from_utf8_lossy(&blocks.join(&b'\n')).into_owned();
    format!("{}\nHikariSub Source 1\n\n{blocks}", ids.join(" "))
}

fn clipboard_sources(hss: &HssDocument) -> HashSet<&HssId> {
    let changed = hss.blocks.iter().filter_map(|block| match block {
        HssBlock::Change(change) => Some(&change.source),
        _ => None,
    });
    effect_sources(hss).into_iter().chain(changed).collect()
}

fn is_same_track(a: &MotionBlock, b: &MotionBlock) -> bool {
    let as_b = MotionBlock {
        id: b.id.clone(),
        sources: b.sources.clone(),
        meta: b.meta.clone(),
        ..a.clone()
    };
    as_b == *b
}

/// Adds `block`, a copy of an effect or motion block, as the block `id` of `sources`. Motion joins the block of the
/// file that has the same track. Gives the id of the block that has them now.
pub fn give_copy(
    hss: &mut HssDocument,
    mut block: HssBlock,
    id: HssId,
    sources: Vec<HssId>,
) -> HssId {
    match &mut block {
        HssBlock::Effect(effect) => {
            effect.id = id.clone();
            effect.sources = sources;
            effect.meta = BlockMeta::edited_default();
        }
        HssBlock::Motion(motion) => {
            let held = hss.blocks.iter_mut().find_map(|held| match held {
                HssBlock::Motion(held) if is_same_track(motion, held) => Some(held),
                _ => None,
            });
            if let Some(held) = held {
                held.sources.extend(sources);
                return held.id.clone();
            }
            motion.id = id.clone();
            motion.sources = sources;
            motion.meta = BlockMeta::edited_default();
        }
        _ => return id,
    }
    insert_block(hss, block);
    id
}

/// Gives `lines`, the Lines just pasted, the effects [`copied_effects`] put in `copied`. `false` when there is nothing
/// to give, or the file isn't a `.hss`. Run it in a Command.
pub fn paste_effects(document: &mut SubtitleDocument, lines: &[LineId], copied: &str) -> bool {
    let Some(binding) = HssBinding::of(document) else {
        return false;
    };
    let Some((rows, file)) = copied.split_once('\n') else {
        return false;
    };
    let rows: Vec<&str> = rows.split(' ').collect();
    let file = parse_hss(file.as_bytes()).document;
    if rows.len() != lines.len() || file.is_read_only() {
        return false;
    }
    let sources = clipboard_sources(&file);
    let from = rows
        .iter()
        .map(|row| sources.iter().find(|id| id.as_str() == *row));
    let pasted: Vec<(LineId, HssId)> = lines
        .iter()
        .zip(from)
        .filter_map(|(line, from)| Some((*line, (**from?).clone())))
        .collect();
    let new_lines: Vec<LineId> = pasted.iter().map(|(line, _)| *line).collect();
    let Ok((ids, mut block_ids)) = binding.ids_for(&new_lines, file.blocks.len()) else {
        return false;
    };
    let new_ids: HashMap<HssId, HssId> =
        pasted.into_iter().map(|(_, from)| from).zip(ids).collect();
    let mut changed = false;
    let mut left_out = 0;
    let mut makers: HashMap<HssId, HssId> = HashMap::new();
    let (changes, blocks): (Vec<HssBlock>, Vec<HssBlock>) = file
        .blocks
        .into_iter()
        .partition(|block| matches!(block, HssBlock::Change(_)));
    let edited = edit_hss(document, |hss| {
        for block in blocks {
            let sources = sources_of(&block).iter();
            let sources: Vec<HssId> = sources.filter_map(|id| new_ids.get(id).cloned()).collect();
            let Some(old_id) = block.id().filter(|_| !sources.is_empty()).cloned() else {
                continue;
            };
            let id = block_ids.pop().ok_or(())?;
            makers.insert(old_id, give_copy(hss, block, id, sources));
            changed = true;
        }
        for block in changes {
            let HssBlock::Change(mut change) = block else {
                continue;
            };
            let Some(source) = new_ids.get(&change.source) else {
                continue;
            };
            let is_shared = matches!(
                hss.block_by_id(&change.by),
                Some(HssBlock::Template(_) | HssBlock::Graph(_))
            );
            let by = makers.get(&change.by).cloned();
            let Some(by) = by.or_else(|| is_shared.then(|| change.by.clone())) else {
                left_out += 1;
                continue;
            };
            change.id = block_ids.pop().ok_or(())?;
            change.source = source.clone();
            change.by = by;
            change.meta = BlockMeta::edited_default();
            changed = true;
            insert_block(hss, HssBlock::Change(change));
        }
        Ok::<(), ()>(())
    });
    note_left_out(document, left_out);
    changed && edited.is_ok()
}
