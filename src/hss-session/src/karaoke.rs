use crate::binding::HssBinding;
use crate::change_follow::{Counted, follow_source};
use crate::project::{KANJI_SKIP_KEY, KaraokePart, Origin, OriginKind, karaoke_lines};
use crate::reconcile::{StyleNames, same_locked_line, text};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, HssBlock, HssDocument, HssId, KaraokeBlock, KaraokeSources, LineBlock,
};
use hikari_subtitle::{GroupMarker, Line, LineFields, LineId, NativeSource, SharedLine};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// The karaoke blocks and their Lines that differ from the opened file.
#[derive(Debug, Clone, Default)]
pub(crate) struct KaraokeEdits {
    pub blocks: HashMap<HssId, Arc<KaraokeBlock>>,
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
    let sources = KaraokeSources::of(document.lines().map(|line| line.view()));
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
    kanji: Option<LineId>,
    translation: Option<LineId>,
}

impl Shown {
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
    changed.show(document, shown, block);
    document.set_native(Some(NativeSource::new(changed)));
    Ok(())
}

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
        if let Some(edited) = self.karaoke.blocks.get(&origin.id) {
            return Some(edited);
        }
        let read = match origin.kind {
            OriginKind::Karaoke { block } => self.hss.blocks.get(block?),
            _ => self
                .hss
                .blocks
                .iter()
                .find(|block| block.id() == Some(&origin.id)),
        };
        match read? {
            HssBlock::Karaoke(block) => Some(block),
            _ => None,
        }
    }

    /// The opened file with its karaoke blocks as they are now.
    pub(crate) fn with_edited_karaoke(&self) -> HssDocument {
        let mut hss = HssDocument::clone(&self.hss);
        for block in &mut hss.blocks {
            if let Some(edited) = block.id().and_then(|id| self.karaoke.blocks.get(id)) {
                *block = HssBlock::Karaoke(KaraokeBlock::clone(edited));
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
            self.show(document, shown, block);
        }
    }

    fn shown_with(&self, line: LineId) -> Option<Shown> {
        let id = &self.origin(line)?.id;
        let mut main = None;
        let mut parts = Shown {
            main: line,
            kanji: None,
            translation: None,
        };
        for (line, origin) in self.origins().filter(|(_, origin)| origin.id == *id) {
            match origin.kind {
                OriginKind::Karaoke { .. } => main = Some(line),
                OriginKind::KaraokePart(part) => *parts.part(part) = Some(line),
                _ => {}
            }
        }
        Some(Shown {
            main: main?,
            ..parts
        })
    }

    /// Gives `document` the Lines of `block` in the places of those in `shown`.
    fn show(&mut self, document: &mut SubtitleDocument, mut shown: Shown, mut block: KaraokeBlock) {
        let Some(main) = document.line(shown.main).cloned() else {
            return;
        };
        let Some(origin) = self.origin(shown.main).cloned() else {
            return;
        };
        block.meta.edited = true;
        let edits = Arc::make_mut(&mut self.karaoke);
        let mut last = shown.main;
        let mut now = vec![(shown.main, origin.kind.clone())];
        let mut unused: BTreeSet<LineId> =
            shown.kanji.into_iter().chain(shown.translation).collect();
        for (line, part) in karaoke_lines(&block) {
            let place = match part {
                None => Some(shown.main),
                Some(part) => *shown.part(part),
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
        let before = edits.blocks.insert(origin.id.clone(), Arc::new(block));
        self.follow_changes(&origin.id, before.as_deref());
    }

    /// Keeps the changes of generated Lines on their syllables after an edit of the karaoke block `id`.
    fn follow_changes(&mut self, id: &HssId, before: Option<&KaraokeBlock>) {
        let read = || match self.hss.block_by_id(id)? {
            HssBlock::Karaoke(read) => Some(read.clone()),
            _ => None,
        };
        let has_changes = self.changes().any(|change| change.source == *id);
        let Some(before) = before.cloned().or_else(read).filter(|_| has_changes) else {
            return;
        };
        if let Some(after) = self.karaoke.blocks.get(id) {
            let hss = Arc::make_mut(&mut self.hss);
            let (before, after) = (Counted::Karaoke(&before), Counted::Karaoke(after));
            follow_source(hss, id, &before, &after);
        }
    }

    pub(crate) fn take_karaoke_edits(&self, document: &mut SubtitleDocument) {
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
        let mut done: BTreeSet<LineId> = BTreeSet::new();
        for line in edited {
            let known = self.karaoke_block(line).zip(self.shown_with(line));
            let Some((block, shown)) = known else {
                continue;
            };
            if !done.insert(shown.main) {
                continue;
            }
            if document.line(shown.main).is_none() {
                changed.forget(document, shown);
            } else if let Some(block) = self.edited_block(document, shown, block, &names) {
                changed.show(document, shown, block);
            }
        }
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
            .filter(|line| line.group != GroupMarker::Description && sources.has(&line.view()))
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
                if read.is_some_and(says_more_than_karaoke) {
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
                    comment: sources.is_comment(&line.view()),
                    effect: String::new(),
                    ..block
                };
                same_locked_line(&retyped, line).then_some((line.id, block, kind))
            })
            .collect()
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
            kanji: None,
            translation: None,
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
        let is_own_line = is_own_line && !self.own_line_block(kanji).is_some_and(says_more);
        if !is_own_line || shown.kanji.is_some() || shown.main != karaoke {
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
            let same_marks = Line {
                extra: line.extra.clone(),
                ..part.clone()
            };
            let has_only_skip = line.extra.iter().all(|entry| entry.key == KANJI_SKIP_KEY);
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
        shown.kanji = Some(kanji);
        let mut changed = self.clone();
        changed.show(document, shown, block);
        document.set_native(Some(NativeSource::new(changed)));
        true
    }

    fn forget(&mut self, document: &mut SubtitleDocument, shown: Shown) {
        let edits = Arc::make_mut(&mut self.karaoke);
        edits.origins.insert(shown.main, None);
        for part in shown.kanji.into_iter().chain(shown.translation) {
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
        if let Some(kanji) = shown.kanji {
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
        if let Some(translation) = shown.translation {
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
        let mut places = shown;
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
    line.extra.iter().any(|entry| entry.key == KANJI_SKIP_KEY)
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
    SharedLine::new(Line {
        group: main.group,
        outer_groups: main.outer_groups.clone(),
        visibility: main.visibility,
        ..line.clone()
    })
}

/// `line` as `present` stands in the Document: with its id, and in its groups.
fn in_place_of(present: &Line, line: Line) -> SharedLine {
    SharedLine::new(Line {
        id: present.id,
        group: present.group,
        outer_groups: present.outer_groups.clone(),
        visibility: present.visibility,
        change_version: present.change_version,
        ..line
    })
}
