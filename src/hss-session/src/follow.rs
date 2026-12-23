use crate::binding::HssBinding;
use crate::edit::edit_hss;
use crate::effects::{insert_block, release_sources};
use crate::project::OriginKind;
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

/// How many times a whole effect was copied: every source as often. Else the copies join the block itself.
fn whole_copies(effect: &EffectBlock, copies: &Copies) -> Option<usize> {
    let mut counts = effect
        .sources
        .iter()
        .map(|source| copies.get(source).map_or(0, Vec::len));
    let first = counts.next().filter(|&count| count > 0)?;
    counts.all(|count| count == first).then_some(first)
}

fn with_copies(sources: &mut Vec<HssId>, copies: &Copies) {
    let before = std::mem::take(sources);
    for source in before {
        let copied = copies.get(&source).cloned().unwrap_or_default();
        sources.push(source);
        sources.extend(copied);
    }
}

/// Keeps the effect and motion blocks right after an edit of the Lines: see [`hikari_subtitle::NativeFormat::follow`].
pub(crate) fn follow(before: &SubtitleDocument, after: &mut SubtitleDocument) -> bool {
    let Some(binding) = HssBinding::of(after) else {
        return true;
    };
    let sources = effect_sources(&binding.hss);
    let noted = binding.hss.blocks.iter().filter_map(|block| match block {
        HssBlock::Note(note) => note.line.as_ref(),
        _ => None,
    });
    let noted: HashSet<&HssId> = noted.collect();
    if sources.is_empty() && noted.is_empty() {
        return true;
    }

    let is_part = |line: &LineId| {
        let origin = binding.origins.get(line);
        origin.is_some_and(|origin| matches!(origin.kind, OriginKind::KaraokePart(_)))
    };
    let removed: Vec<HssId> = after
        .touched()
        .iter()
        .filter(|&&line| after.line(line).is_none() && before.line(line).is_some())
        .filter(|line| !is_part(line))
        .filter_map(|&line| binding.hss_id(line))
        .filter(|id| sources.contains(id) || noted.contains(id))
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
                    Some(count) => {
                        for nth in 0..count {
                            let id = block_ids.pop().ok_or(())?;
                            let sources = effect.sources.iter().map(|of| copies[of][nth].clone());
                            added.push(HssBlock::Effect(EffectBlock {
                                id,
                                sources: sources.collect(),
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
                HssBlock::Note(note) if note.line.as_ref().is_some_and(|l| removed.contains(l)) => {
                    note.line = None;
                }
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

/// The effects and motion of the Lines `is_copied` picks, for [`paste_effects`]. Empty when they have none.
pub fn copied_effects(document: &SubtitleDocument, is_copied: impl Fn(LineId) -> bool) -> String {
    let Some(binding) = HssBinding::of(document) else {
        return String::new();
    };
    let sources = effect_sources(&binding.hss);
    if sources.is_empty() {
        return String::new();
    }
    let rows: Vec<Option<HssId>> = document
        .lines()
        .filter(|line| is_copied(line.id))
        .map(|line| {
            let origin = binding.origins.get(&line.id);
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
        let from = match &mut block {
            HssBlock::Effect(effect) => &mut effect.sources,
            HssBlock::Motion(motion) => &mut motion.sources,
            _ => continue,
        };
        from.retain(|source| copied.contains(source));
        if !from.is_empty() {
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
/// file that has the same track.
pub fn give_copy(hss: &mut HssDocument, mut block: HssBlock, id: HssId, sources: Vec<HssId>) {
    match &mut block {
        HssBlock::Effect(effect) => {
            effect.id = id;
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
                return;
            }
            motion.id = id;
            motion.sources = sources;
            motion.meta = BlockMeta::edited_default();
        }
        _ => return,
    }
    insert_block(hss, block);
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
    let sources = effect_sources(&file);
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
    let edited = edit_hss(document, |hss| {
        for block in file.blocks {
            let sources = sources_of(&block).iter();
            let sources: Vec<HssId> = sources.filter_map(|id| new_ids.get(id).cloned()).collect();
            if !sources.is_empty() {
                give_copy(hss, block, block_ids.pop().ok_or(())?, sources);
                changed = true;
            }
        }
        Ok::<(), ()>(())
    });
    changed && edited.is_ok()
}
