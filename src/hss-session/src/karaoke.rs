use crate::bake::generators;
use crate::binding::HssBinding;
use crate::change_follow::{Counted, follow_source};
use crate::line_kinds::LineKind;
use crate::project::{KANJI_SKIP_KEY, KaraokePart, Origin, OriginKind, karaoke_lines};
use crate::reconcile::{StyleNames, same_locked_line, text};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, HssBlock, HssDocument, HssId, KaraokeBlock, KaraokeSources,
    KaraokeSourcesSubtitleExt, LineBlock, has_karaoke_marks, has_karaoke_tags,
};
use hikari_subtitle::{Arranged, GroupMarker, Line, LineFields, LineId, NativeSource, SharedLine};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

/// The karaoke blocks and their Lines that differ from the opened file.
#[derive(Debug, Clone, Default)]
pub(crate) struct KaraokeEdits {
    pub blocks: HashMap<HssId, Arc<HssBlock>>,
    /// `None` for a Line its block doesn't show any more.
    pub origins: HashMap<LineId, Option<Origin>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KaraokeEditError {
    ReadOnly,
    /// The Line doesn't show a karaoke block of the open file itself.
    NotKaraoke,
}

/// Puts the karaoke Lines of a Document that was converted from an `.ass` into blocks, as ASS import does. Run it in a
/// Command. Gives how many it put in.
pub fn karaoke_to_blocks(document: &mut SubtitleDocument) -> usize {
    let Some(binding) = HssBinding::of(document) else {
        return 0;
    };
    let sources = KaraokeSources::of_subtitle_lines(document.lines().map(|line| line.view()));
    let new_lines = document
        .lines()
        .filter(|line| binding.origin(line.id).is_none());
    let new = binding.new_karaoke(new_lines, &sources);
    let mut changed = binding.clone();
    let count = new.len();
    for (line, block, kind) in new {
        changed.show_new(document, line, block, kind);
    }
    if count > 0 {
        document.set_native(Some(NativeSource::new(changed)));
    }
    count
}

/// The Lines a karaoke block shows in.
#[derive(Debug, Clone, Copy)]
struct Shown {
    main: LineId,
    parts: Parts,
}

#[derive(Debug, Clone, Copy, Default)]
struct Parts {
    kanji: Option<LineId>,
    translation: Option<LineId>,
}

impl Parts {
    fn part(&mut self, part: KaraokePart) -> &mut Option<LineId> {
        match part {
            KaraokePart::Kanji => &mut self.kanji,
            KaraokePart::Translation => &mut self.translation,
        }
    }
}

/// Changes the karaoke block that `line` shows, or is a part of, and shows it again in the Document's Lines.
///
/// Run it in a Command, so that undo brings the block back. On an error the Document is unchanged.
pub fn edit_karaoke(
    document: &mut SubtitleDocument,
    line: LineId,
    edit: impl FnOnce(&mut KaraokeBlock),
) -> Result<(), KaraokeEditError> {
    let binding = HssBinding::of(document).ok_or(KaraokeEditError::NotKaraoke)?;
    if binding.hss.is_read_only() {
        return Err(KaraokeEditError::ReadOnly);
    }
    let known = binding.karaoke_block(line).zip(binding.shown_with(line));
    let (block, shown) = known.ok_or(KaraokeEditError::NotKaraoke)?;
    let mut block = block.clone();
    edit(&mut block);
    let mut changed = binding.clone();
    let replaced = changed.show(document, shown, block);
    changed.follow_changes(replaced.into_iter().collect());
    document.set_native(Some(NativeSource::new(changed)));
    Ok(())
}

/// A karaoke block's id, and the block that an edit replaced when it wasn't the opened one.
type Replaced = (HssId, Option<Arc<HssBlock>>);

impl HssBinding {
    pub(crate) fn is_own_karaoke(&self, line: LineId) -> bool {
        let kind = self.origin(line).map(|origin| &origin.kind);
        matches!(
            kind,
            Some(OriginKind::Karaoke { .. } | OriginKind::KaraokePart(_))
        )
    }

    /// The id of the open file's own karaoke block that `line` shows or is a part of.
    pub fn karaoke_id(&self, line: LineId) -> Option<&HssId> {
        let origin = self.origin(line)?;
        self.is_own_karaoke(line).then_some(&origin.id)
    }

    /// The open file's own karaoke block that `line` shows or is a part of, as it is now.
    pub fn karaoke_block(&self, line: LineId) -> Option<&KaraokeBlock> {
        let origin = self.origin(line)?;
        if !self.is_own_karaoke(line) {
            return None;
        }
        let edited = self.karaoke.blocks.get(&origin.id).map(Arc::as_ref);
        let block = edited.or_else(|| match origin.kind {
            OriginKind::Karaoke { block } => self.hss.blocks.get(block?),
            _ => self.hss.block_by_id(&origin.id),
        });
        match block? {
            HssBlock::Karaoke(block) => Some(block),
            _ => None,
        }
    }

    pub(crate) fn kanji_spans(&self, line: LineId) -> Vec<usize> {
        let is_kanji = self.origin(line).is_some_and(|origin| {
            matches!(origin.kind, OriginKind::KaraokePart(KaraokePart::Kanji))
        });
        let block = self.karaoke_block(line).filter(|_| is_kanji);
        block.map_or_else(Vec::new, KaraokeBlock::kanji_tag_spans)
    }

    pub(crate) fn shows_karaoke(&self) -> bool {
        self.origins().any(|(_, origin)| {
            matches!(
                origin.kind,
                OriginKind::Karaoke { .. }
                    | OriginKind::Included {
                        shows: LineKind::Karaoke,
                        ..
                    }
            )
        })
    }

    /// The text a compile writes for `line`, a karaoke Line as it is typed now. `None` when it is the same.
    pub(crate) fn rendered_karaoke(&self, line: &Line) -> Option<String> {
        let origin = self.origin(line.id)?;
        let is_kanji = match &origin.kind {
            OriginKind::Karaoke { .. } => false,
            OriginKind::KaraokePart(KaraokePart::Kanji) => true,
            OriginKind::Included {
                shows: LineKind::Karaoke | LineKind::KaraokePart,
                ..
            } => {
                let text = text(&line.text);
                let (start, end) = (line.start.value, line.end.value);
                return (has_karaoke_marks(&text) && has_karaoke_tags(&text)).then(|| {
                    KaraokeBlock::from_source_text(origin.id.clone(), start, end, &text)
                        .rendered_text()
                });
            }
            _ => return None,
        };
        let typed = text(&line.text);
        if !has_karaoke_marks(&typed) {
            return None;
        }
        let block = self.typed_karaoke_block(line)?;
        Some(match is_kanji {
            true => block.rendered_kanji_text(),
            false => block.rendered_text(),
        })
    }

    /// As [`karaoke_block`](Self::karaoke_block), with the times and the text of `line` as it is typed now.
    pub fn typed_karaoke_block(&self, line: &Line) -> Option<KaraokeBlock> {
        let origin = self.origin(line.id)?;
        let mut block = self.karaoke_block(line.id)?.clone();
        (block.start, block.end) = (line.start.value, line.end.value);
        if origin.shown.text != line.text {
            match origin.kind {
                OriginKind::KaraokePart(KaraokePart::Kanji) => {
                    block.set_kanji_source_text(&text(&line.text));
                }
                OriginKind::KaraokePart(KaraokePart::Translation) => {
                    block.translation = Some(text(&line.text));
                }
                _ => block.set_source_text(&text(&line.text)),
            }
        }
        Some(block)
    }

    /// The opened file's karaoke blocks whose Line was removed.
    pub(crate) fn removed_karaoke(&self) -> HashSet<&HssId> {
        let edits = self.karaoke.origins.iter();
        let removed = edits.filter(|(_, origin)| origin.is_none());
        let opened = removed.filter_map(|(line, _)| self.opened_origins().get(line));
        opened
            .filter(|origin| !matches!(origin.kind, OriginKind::KaraokePart(_)))
            .map(|origin| &origin.id)
            .collect()
    }

    /// The karaoke blocks of Lines that aren't in the opened file.
    pub(crate) fn added_karaoke(&self) -> impl Iterator<Item = &HssBlock> {
        let origins = self.karaoke.origins.values().flatten();
        let added =
            origins.filter(|origin| matches!(origin.kind, OriginKind::Karaoke { block: None }));
        added.filter_map(|origin| self.karaoke.blocks.get(&origin.id).map(Arc::as_ref))
    }

    /// The opened file with its karaoke blocks as they are now.
    pub(crate) fn with_edited_karaoke(&self) -> HssDocument {
        let mut hss = HssDocument::clone(&self.hss);
        for block in &mut hss.blocks {
            if let Some(edited) = block.id().and_then(|id| self.karaoke.blocks.get(id)) {
                *block = HssBlock::clone(edited);
            }
        }
        hss
    }

    /// Shows `block`, a changed karaoke block of the file, in the Lines of the one with its id.
    pub(crate) fn show_block(&mut self, document: &mut SubtitleDocument, block: KaraokeBlock) {
        let is_main = |origin: &Origin| {
            origin.id == block.id && matches!(origin.kind, OriginKind::Karaoke { .. })
        };
        let main = self.origins().find(|(_, origin)| is_main(origin));
        if let Some(shown) = main.and_then(|(line, _)| self.shown_with(line)) {
            let replaced = self.show(document, shown, block);
            self.follow_changes(replaced.into_iter().collect());
        }
    }

    fn shown_with(&self, line: LineId) -> Option<Shown> {
        let id = &self.origin(line)?.id;
        self.shown_by_id(HashSet::from([id])).remove(id)
    }

    /// The Lines of each of these karaoke blocks.
    fn shown_by_id<'a>(&self, ids: HashSet<&'a HssId>) -> HashMap<&'a HssId, Shown> {
        let mut found: HashMap<&'a HssId, (Option<LineId>, Parts)> = HashMap::new();
        for (line, origin) in self.origins() {
            let Some(&id) = ids.get(&origin.id) else {
                continue;
            };
            let (main, parts) = found.entry(id).or_default();
            match origin.kind {
                OriginKind::Karaoke { .. } => *main = Some(line),
                OriginKind::KaraokePart(part) => *parts.part(part) = Some(line),
                _ => {}
            }
        }
        let shown = found.into_iter().filter_map(|(id, (main, parts))| {
            let main = main?;
            Some((id, Shown { main, parts }))
        });
        shown.collect()
    }

    /// Puts the Lines of `block` in `document` in the places of those in `shown`. What it replaced is for
    /// [`follow_changes`](Self::follow_changes).
    fn show(
        &mut self,
        document: &mut SubtitleDocument,
        mut shown: Shown,
        mut block: KaraokeBlock,
    ) -> Option<Replaced> {
        let main = document.line(shown.main).cloned()?;
        let origin = self.origin(shown.main).cloned()?;
        block.meta.edited = true;
        let edits = Arc::make_mut(&mut self.karaoke);
        let mut last = shown.main;
        let mut now = vec![(shown.main, origin.kind.clone())];
        let mut unused: BTreeSet<LineId> = shown
            .parts
            .kanji
            .into_iter()
            .chain(shown.parts.translation)
            .collect();
        for (line, part) in karaoke_lines(&block) {
            let place = match part {
                None => Some(shown.main),
                Some(part) => *shown.parts.part(part),
            };
            match place.and_then(|id| document.line(id)) {
                Some(present) => {
                    let id = present.id;
                    if !same_locked_line(present, &line) {
                        let placed = in_place_of(present, line);
                        document.replace_line(placed);
                    }
                    unused.remove(&id);
                    last = id;
                }
                None => {
                    let placed = in_place_of(&main, line);
                    let Some(id) = document.insert_line_after(last, &placed) else {
                        continue;
                    };
                    last = id;
                }
            }
            if let Some(part) = part {
                now.push((last, OriginKind::KaraokePart(part)));
            }
        }
        for line in unused {
            document.remove_line(line);
            edits.origins.insert(line, None);
        }
        for (id, kind) in now {
            if let Some(line) = document.line(id) {
                let origin = Origin {
                    kind,
                    shown: line.as_arc().clone(),
                    ..origin.clone()
                };
                edits.origins.insert(id, Some(origin));
            }
        }
        let block = Arc::new(HssBlock::Karaoke(block));
        let before = edits.blocks.insert(origin.id.clone(), block);
        Some((origin.id, before))
    }

    /// Keeps the changes of generated Lines on their syllables after edits of karaoke blocks.
    fn follow_changes(&mut self, replaced: Vec<Replaced>) {
        let changed: HashSet<HssId> = self.changes().map(|change| change.source.clone()).collect();
        for (id, before) in replaced {
            if !changed.contains(&id) {
                continue;
            }
            let read = || self.hss.block_by_id(&id).cloned().map(Arc::new);
            let known = before.or_else(read).zip(self.karaoke.blocks.get(&id));
            if let Some((before, after)) = known
                && let (HssBlock::Karaoke(before), HssBlock::Karaoke(after)) = (&*before, &**after)
            {
                let hss = Arc::make_mut(&mut self.hss);
                let (before, after) = (Counted::Karaoke(before), Counted::Karaoke(after));
                follow_source(hss, &id, &before, &after);
            }
        }
    }

    pub(crate) fn take_karaoke_edits(&self, document: &mut SubtitleDocument) {
        self.take_changed_karaoke(document);
        let touched = document.touched().iter();
        let has_new = touched
            .filter(|&&line| self.origin(line).is_none())
            .any(|&line| document.line(line).is_some());
        if document.reordered() || has_new {
            Self::of(document)
                .unwrap_or(self)
                .clone()
                .keep_parts_beside_their_line(document);
        }
    }

    /// Puts the kanji line and the translation of each karaoke block right after its main Line again: the file keeps
    /// them as one block, so no other Line can be between them.
    fn keep_parts_beside_their_line(&self, document: &mut SubtitleDocument) {
        let parts = self.origins().filter_map(|(_, origin)| {
            matches!(origin.kind, OriginKind::KaraokePart(_)).then_some(&origin.id)
        });
        let shown = self.shown_by_id(parts.collect());
        let mut parts_of: HashMap<LineId, Vec<LineId>> = HashMap::new();
        for shown in shown.values() {
            let parts = shown.parts.kanji.into_iter().chain(shown.parts.translation);
            let present = parts.filter(|&part| document.line(part).is_some());
            if document.line(shown.main).is_some() {
                parts_of.insert(shown.main, present.collect());
            }
        }
        if parts_of.is_empty() {
            return;
        }
        let placed: HashSet<LineId> = parts_of.values().flatten().copied().collect();
        let now: Vec<LineId> = document.lines().map(|line| line.id).collect();
        let mut order = Vec::with_capacity(now.len());
        for &line in now.iter().filter(|line| !placed.contains(line)) {
            order.push(line);
            order.extend(parts_of.get(&line).into_iter().flatten());
        }
        if order != now {
            document.arrange_lines(order.into_iter().map(Arranged::Keep).collect());
        }
    }

    fn take_changed_karaoke(&self, document: &mut SubtitleDocument) {
        let edited: Vec<LineId> = document
            .touched()
            .iter()
            .copied()
            .filter(|&line| {
                let origin = self.origin(line).filter(|_| self.is_own_karaoke(line));
                origin.is_some_and(|origin| {
                    let now = document.line(line);
                    now.is_none_or(|now| !same_locked_line(&origin.shown, now))
                })
            })
            .collect();
        let is_new = |line: &Line| match self.origin(line.id) {
            None => true,
            Some(origin) => {
                matches!(origin.kind, OriginKind::Own { .. }) && origin.shown.text != line.text
            }
        };
        let touched = document.touched().iter();
        let lines = touched.filter_map(|&line| document.line(line));
        let new = self.new_karaoke(
            lines.filter(|line| is_new(line)),
            &KaraokeSources::default(),
        );
        if edited.is_empty() && new.is_empty() {
            return;
        }
        let mut changed = self.clone();
        let names = self.style_names();
        let ids = edited.iter().filter_map(|&line| self.origin(line));
        let mut all_shown = self.shown_by_id(ids.map(|origin| &origin.id).collect());
        let mut replaced = Vec::with_capacity(all_shown.len());
        for line in edited {
            let shown = self
                .origin(line)
                .and_then(|origin| all_shown.remove(&origin.id));
            let Some(shown) = shown else {
                continue;
            };
            let Some(block) = self.karaoke_block(shown.main) else {
                continue;
            };
            if document.line(shown.main).is_none() {
                changed.forget(document, shown);
            } else if let Some(block) = self.edited_block(document, shown, block, &names) {
                replaced.extend(changed.show(document, shown, block));
            }
        }
        changed.follow_changes(replaced);
        for (line, block, kind) in new {
            changed.show_new(document, line, block, kind);
        }
        document.set_native(Some(NativeSource::new(changed)));
    }

    /// The karaoke among `lines`, which `.hss` keeps in blocks, as ASS import reads it.
    fn new_karaoke<'a>(
        &self,
        lines: impl Iterator<Item = &'a SharedLine>,
        sources: &KaraokeSources,
    ) -> Vec<(LineId, KaraokeBlock, OriginKind)> {
        let sung: Vec<&SharedLine> = lines
            .filter(|line| line.group != GroupMarker::Description && sources.has_line(&line.view()))
            .collect();
        if sung.is_empty() {
            return Vec::new();
        }
        let added = sung.iter().map(|line| line.id);
        let added = added.filter(|&line| self.origin(line).is_none()).collect();
        let Ok(ids) = self.new_line_ids(added) else {
            return Vec::new();
        };
        let names = self.style_names();
        let makers = generators(&self.hss);
        sung.into_iter()
            .filter_map(|line| {
                let (id, group, kind) = match self.origin(line.id) {
                    Some(origin) => match origin.kind {
                        OriginKind::Own { block } => (
                            origin.id.clone(),
                            origin.group.clone(),
                            OriginKind::Karaoke { block: Some(block) },
                        ),
                        _ => return None,
                    },
                    None => {
                        let id = ids.get(&line.id)?.clone();
                        (id, None, OriginKind::Karaoke { block: None })
                    }
                };
                let read = self.own_line_block(line.id);
                if read.is_some_and(says_more_than_karaoke) || makers.contains_key(&id) {
                    return None;
                }
                let block = KaraokeBlock {
                    meta: read.map_or_else(BlockMeta::edited_default, |read| read.meta.clone()),
                    style: names.stored(&line.style),
                    layer: line.layer.value,
                    actor: text(&line.actor),
                    effect: text(&line.effect),
                    margin_left: line.margin_left.value,
                    margin_right: line.margin_right.value,
                    margin_vertical: line.margin_vertical.value,
                    kanji_skip: is_skipped(line),
                    comment: false,
                    group,
                    ..KaraokeBlock::from_source_text(
                        id,
                        line.start.value,
                        line.end.value,
                        &text(&line.text),
                    )
                };
                let (shown, _) = karaoke_lines(&block).swap_remove(0);
                let retyped = Line {
                    text: line.text.clone(),
                    comment: line.comment,
                    ..shown
                };
                let block = KaraokeBlock {
                    comment: sources.is_comment_line(&line.view()),
                    effect: String::new(),
                    ..block
                };
                same_locked_line(&retyped, line).then_some((line.id, block, kind))
            })
            .collect()
    }

    /// Whether a block that makes or changes Lines names the Line `id`.
    fn is_named(&self, id: &HssId) -> bool {
        self.hss.blocks.iter().any(|block| match block {
            HssBlock::Effect(effect) => effect.sources.contains(id),
            HssBlock::Motion(motion) => motion.sources.contains(id),
            HssBlock::Change(change) => change.source == *id,
            HssBlock::Graph(graph) => graph.body.iter().any(|line| line.contains(id.as_str())),
            _ => false,
        })
    }

    fn own_line_block(&self, line: LineId) -> Option<&LineBlock> {
        let OriginKind::Own { block } = self.origin(line)?.kind else {
            return None;
        };
        match self.hss.blocks.get(block)? {
            HssBlock::Line(block) => Some(block),
            _ => None,
        }
    }

    fn show_new(
        &mut self,
        document: &mut SubtitleDocument,
        line: LineId,
        block: KaraokeBlock,
        kind: OriginKind,
    ) {
        let Some(shown) = document.line(line) else {
            return;
        };
        let origin = Origin {
            id: block.id.clone(),
            kind,
            group: block.group.clone(),
            shown: shown.as_arc().clone(),
        };
        let edits = Arc::make_mut(&mut self.karaoke);
        edits.origins.insert(line, Some(origin));
        let shown = Shown {
            main: line,
            parts: Parts::default(),
        };
        self.show(document, shown, block);
    }

    /// Moves the text of `kanji`, a Line of its own, into the block of `karaoke`. `false` when the block couldn't say
    /// everything the Line does.
    pub(crate) fn take_kanji_line(
        &self,
        document: &mut SubtitleDocument,
        karaoke: LineId,
        kanji: LineId,
    ) -> bool {
        let is_own_line = match self.origin(kanji) {
            Some(origin) => matches!(origin.kind, OriginKind::Own { .. }),
            None => true,
        };
        let known = self.karaoke_block(karaoke).zip(self.shown_with(karaoke));
        let Some((block, mut shown)) = known else {
            return false;
        };
        let Some(line) = document.line(kanji).cloned() else {
            return false;
        };
        let says_more = |block: &LineBlock| says_more_than_karaoke(block) || has_notes(&block.meta);
        let is_own_line = is_own_line
            && !self.own_line_block(kanji).is_some_and(says_more)
            && !self.hss_id(kanji).is_some_and(|id| self.is_named(&id));
        if !is_own_line || shown.parts.kanji.is_some() || shown.main != karaoke {
            return false;
        }
        let mut block = block.clone();
        block.kanji_style = Some(self.style_names().stored(&line.style));
        block.kanji_skip |= is_skipped(&line);
        block.set_kanji_source_text(&text(&line.text));
        let parts = karaoke_lines(&block);
        let part = parts
            .iter()
            .find(|(_, part)| *part == Some(KaraokePart::Kanji));
        let holds_all = part.is_some_and(|(part, _)| {
            let same_marks = part.clone().with_extra(line.extra().to_vec());
            let has_only_skip = line.extra().iter().all(|entry| entry.key == KANJI_SKIP_KEY);
            has_only_skip && same_locked_line(&same_marks, &line)
        });
        let Some(main) = document.line(karaoke).filter(|_| holds_all) else {
            return false;
        };
        let placed = in_groups_of(main, &line);
        let next = document
            .lines()
            .skip_while(|line| line.id != karaoke)
            .nth(1)
            .map(|line| line.id);
        document.replace_line(placed);
        if next != Some(kanji) {
            document.move_line(kanji, next);
        }
        shown.parts.kanji = Some(kanji);
        let mut changed = self.clone();
        let replaced = changed.show(document, shown, block);
        changed.follow_changes(replaced.into_iter().collect());
        document.set_native(Some(NativeSource::new(changed)));
        true
    }

    fn forget(&mut self, document: &mut SubtitleDocument, shown: Shown) {
        let edits = Arc::make_mut(&mut self.karaoke);
        edits.origins.insert(shown.main, None);
        for part in shown.parts.kanji.into_iter().chain(shown.parts.translation) {
            document.remove_line(part);
            edits.origins.insert(part, None);
        }
    }

    /// `block` with what `document` changed in its Lines, or `None` when it can't hold that.
    fn edited_block(
        &self,
        document: &SubtitleDocument,
        shown: Shown,
        block: &KaraokeBlock,
        names: &StyleNames,
    ) -> Option<KaraokeBlock> {
        let was = |line: LineId| self.origin(line).map(|origin| &*origin.shown);
        let main = document.line(shown.main)?;
        let main_was = was(shown.main)?;
        let mut block = block.clone();
        apply_main(&mut block, main_was, main, names);
        if let Some(kanji) = shown.parts.kanji {
            match document.line(kanji) {
                None => {
                    block.kanji.clear();
                    block.kanji_style = None;
                }
                Some(line) => {
                    let line_was = was(kanji)?;
                    if line.style != line_was.style {
                        block.kanji_style = Some(names.stored(&line.style));
                    }
                    if line.text != line_was.text {
                        block.set_kanji_source_text(&text(&line.text));
                    }
                    if is_skipped(line) != is_skipped(line_was) {
                        block.kanji_skip = is_skipped(line);
                    }
                }
            }
        }
        if let Some(translation) = shown.parts.translation {
            match document.line(translation) {
                None => {
                    block.translation = None;
                    block.translation_style = None;
                }
                Some(line) => {
                    let line_was = was(translation)?;
                    if line.style != line_was.style {
                        block.translation_style = Some(names.stored(&line.style));
                    }
                    if line.text != line_was.text {
                        block.translation = Some(text(&line.text));
                    }
                }
            }
        }
        let holds = |line: &Line, id: LineId| {
            let Some(now) = document.line(id) else {
                return true;
            };
            let is_changed = was(id).is_none_or(|was| !same_locked_line(was, now));
            let kept = Line {
                text: now.text.clone(),
                ..line.clone()
            };
            !is_changed || same_locked_line(&kept, now)
        };
        let mut places = shown.parts;
        karaoke_lines(&block)
            .iter()
            .all(|(line, part)| {
                let id = match part {
                    None => Some(shown.main),
                    Some(part) => *places.part(*part),
                };
                id.is_none_or(|id| holds(line, id))
            })
            .then_some(block)
    }
}

/// Whether `block` has fields that a karaoke block has no place for and the Document doesn't show.
fn says_more_than_karaoke(block: &LineBlock) -> bool {
    block.speaker.is_some()
        || block.status.is_some()
        || block.forced
        || block.sound
        || block.motion_set.is_some()
        || block.motion_original.is_some()
}

fn has_notes(meta: &BlockMeta) -> bool {
    !(meta.leading_comments.is_empty()
        && meta.field_comments.is_empty()
        && meta.trailing_comments.is_empty()
        && meta.x_items.is_empty()
        && meta.unknown_items.is_empty())
}

fn is_skipped(line: &Line) -> bool {
    line.extra().iter().any(|entry| entry.key == KANJI_SKIP_KEY)
}

fn apply_main(block: &mut KaraokeBlock, was: &Line, now: &Line, names: &StyleNames) {
    block.start = now.start.value;
    block.end = now.end.value;
    block.layer = now.layer.value;
    block.margin_left = now.margin_left.value;
    block.margin_right = now.margin_right.value;
    block.margin_vertical = now.margin_vertical.value;
    block.comment = now.comment;
    if now.style != was.style {
        block.style = names.stored(&now.style);
    }
    if now.actor != was.actor {
        block.actor = text(&now.actor);
    }
    if now.effect != was.effect {
        block.effect = text(&now.effect);
    }
    if is_skipped(now) != is_skipped(was) {
        block.kanji_skip = is_skipped(now);
    }
    if now.text != was.text {
        block.set_source_text(&text(&now.text));
    }
}

fn in_groups_of(main: &Line, line: &Line) -> SharedLine {
    let mut out = Line {
        group: main.group,
        visibility: main.visibility,
        ..line.clone()
    };
    out.set_outer_groups(main.outer_groups().to_vec());
    SharedLine::new(out)
}

/// `line` as `present` stands in the Document: with its id, and in its groups.
fn in_place_of(present: &Line, line: Line) -> SharedLine {
    let mut out = Line {
        id: present.id,
        group: present.group,
        visibility: present.visibility,
        change_version: present.change_version,
        ..line
    };
    out.set_outer_groups(present.outer_groups().to_vec());
    SharedLine::new(out)
}
