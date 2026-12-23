use crate::bake::{GeneratedEditError, without_direction_marks};
use crate::binding::HssBinding;
use crate::edit::edit_hss;
use crate::effects::insert_block;
use crate::generated::{GeneratedView, MadeLines, SourceState};
use crate::project::{OriginKind, shown_style_name};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, ChangeBlock, GeneratedAssLine, HssBlock, HssDocument, HssId, KaraokeBlock,
    LineChange, SourceTimes, change_place,
};
use hikari_subtitle::LineId;
use std::collections::HashSet;

impl MadeLines {
    /// The made Line `number` with the others its block made.
    fn made(&self, number: usize) -> Option<(&[GeneratedAssLine], usize)> {
        let mut left = number;
        for lines in self.calls.iter().filter_map(|call| call.lines.as_deref()) {
            if left < lines.len() {
                return Some((lines, left));
            }
            left -= lines.len();
        }
        None
    }

    fn has_change(&self, change: &HssId) -> bool {
        let shown = self.origins.iter().filter_map(|line| line.change.as_ref());
        let removed = self.removed.iter().map(|(_, change)| change);
        shown.chain(removed).any(|id| id == change)
    }
}

/// The changes of `source` that are in its Lines as `view` has them, so that baked Lines have them for good.
pub(crate) fn changes_in_lines(
    binding: &HssBinding,
    view: &GeneratedView,
    source: &HssId,
) -> Vec<HssId> {
    let made = view.made.get(source);
    let lines = view.lines.get(source).map_or(&[][..], Vec::as_slice);
    let is_in = |change: &&ChangeBlock| match made {
        Some(made) if !made.read_with.contains(&change.id) => made.has_change(&change.id),
        _ => lines.iter().any(|line| change.change.shows_in(line)),
    };
    let changes = binding.changes().filter(|change| change.source == *source);
    changes
        .filter(is_in)
        .map(|change| change.id.clone())
        .collect()
}

impl GeneratedView {
    /// The change that is laid over the generated Line `index` of `source`.
    pub fn change_of(&self, source: &HssId, index: usize) -> Option<&HssId> {
        self.made.get(source)?.origins.get(index)?.change.as_ref()
    }
}

impl HssBinding {
    pub fn changes(&self) -> impl Iterator<Item = &ChangeBlock> {
        self.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Change(change) => Some(change),
            _ => None,
        })
    }

    /// The changes that no generated Line has any more. Those of a source whose Lines aren't ready aren't in it.
    /// `view` is the finished one of the Document as it is now, or an empty one when nothing in it makes Lines.
    pub fn changes_without_line<'a>(
        &'a self,
        view: &'a GeneratedView,
    ) -> impl Iterator<Item = &'a ChangeBlock> {
        self.changes().filter(|change| {
            let state = view.sources.get(&change.source);
            let made = view.made.get(&change.source);
            match (state, made) {
                (None, _) => true,
                (Some(SourceState::Ready), Some(made)) => {
                    !made.has_change(&change.id) && !made.read_with.contains(&change.id)
                }
                _ => false,
            }
        })
    }
}

/// One generated Line of a source, ready to be changed.
struct Target<'a> {
    line: LineId,
    source: HssId,
    times: SourceTimes,
    made: &'a [GeneratedAssLine],
    at: usize,
    change: Option<&'a ChangeBlock>,
}

impl<'a> Target<'a> {
    fn of(
        document: &'a SubtitleDocument,
        view: &'a GeneratedView,
        source: LineId,
        index: usize,
    ) -> Result<Self, GeneratedEditError> {
        let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
        let none = GeneratedEditError::NothingGenerated(source);
        let origin = binding.origin(source).map(|origin| &origin.kind);
        if matches!(origin, Some(OriginKind::Included { .. })) {
            return Err(GeneratedEditError::Included(source));
        }
        let (Some(id), Some(line)) = (binding.hss_id(source), document.line(source)) else {
            return Err(none);
        };
        let not_made = || GeneratedEditError::NotMade(id.clone());
        if view.sources.get(&id) != Some(&SourceState::Ready) {
            return Err(not_made());
        }
        let lines = view.made.get(&id).ok_or_else(not_made)?;
        let origin = lines.origins.get(index).ok_or(none)?;
        let (made, at) = lines.made(origin.made).ok_or_else(not_made)?;
        let change = origin.change.as_ref();
        Ok(Self {
            line: source,
            times: SourceTimes {
                start: line.start.value,
                end: line.end.value,
            },
            made,
            at,
            change: match change {
                Some(change) => Some(
                    binding
                        .changes()
                        .find(|block| block.id == *change)
                        .ok_or_else(not_made)?,
                ),
                None => None,
            },
            source: id,
        })
    }

    /// The change block that says `change`, in the place the Line has now.
    fn block(
        &self,
        document: &SubtitleDocument,
        change: LineChange,
    ) -> Result<ChangeBlock, GeneratedEditError> {
        let place = change_place(self.made, self.at, self.times);
        let (by, place) = place.ok_or_else(|| {
            if self.made.iter().any(|line| line.place.is_some()) {
                GeneratedEditError::NoPlace(self.line)
            } else {
                GeneratedEditError::NotMade(self.source.clone())
            }
        })?;
        let binding = HssBinding::of(document).ok_or(GeneratedEditError::NotHss)?;
        Ok(match self.change {
            Some(block) => ChangeBlock {
                by,
                place,
                change,
                ..block.clone()
            },
            None => ChangeBlock {
                id: binding.id_for_block()?,
                source: self.source.clone(),
                by,
                place,
                change,
                meta: BlockMeta::edited_default(),
            },
        })
    }
}

fn put_change(
    document: &mut SubtitleDocument,
    block: ChangeBlock,
) -> Result<(), GeneratedEditError> {
    edit_hss(document, |hss| {
        let own = hss.blocks.iter_mut().find_map(|held| match held {
            HssBlock::Change(held) if held.id == block.id => Some(held),
            _ => None,
        });
        match own {
            Some(own) => *own = block,
            None => insert_block(hss, HssBlock::Change(block)),
        }
        Ok(())
    })?;
    Ok(())
}

/// Changes the generated Line `index` of `source`, as `view` shows it, and keeps the block that makes it. `edit` gets the
/// Line without direction marks. Gives whether anything is different.
///
/// `view` must be about `document` as it is now. [`GeneratedEditError::NotMade`] also means that the Lines are from a
/// compiled ASS, which doesn't say where they belong: they have to be made again first. Run it in a Command.
pub fn change_generated_line(
    document: &mut SubtitleDocument,
    view: &GeneratedView,
    source: LineId,
    index: usize,
    edit: impl FnOnce(&mut GeneratedAssLine),
) -> Result<bool, GeneratedEditError> {
    let target = Target::of(document, view, source, index)?;
    let made = &target.made[target.at];
    let before = target.change.map(|block| block.change.clone());
    let before = before.unwrap_or_default();
    let shown = before.laid_over(made).unwrap_or_else(|| made.clone());
    let mut edited = shown.clone();
    edit(&mut edited);
    if let Some(binding) = HssBinding::of(document) {
        if edited.style != shown.style {
            edited.style = binding.style_names().stored(edited.style.as_bytes());
        }
        if edited.text != shown.text {
            let directions = binding.directions();
            let direction = directions.get(&*shown_style_name(&edited.style)).copied();
            edited.text = without_direction_marks(&edited.text, direction.unwrap_or_default());
        }
    }
    let change = before.after_edit(made, &shown, &edited);
    if change == before {
        return Ok(false);
    }
    if change.is_empty() {
        let own = target.change.map(|block| block.id.clone());
        remove_changes(document, &Vec::from_iter(own))?;
    } else {
        let block = target.block(document, change)?;
        put_change(document, block)?;
    }
    Ok(true)
}

/// Leaves the generated Line `index` of `source` out, as [`change_generated_line`] changes one.
pub fn remove_generated_line(
    document: &mut SubtitleDocument,
    view: &GeneratedView,
    source: LineId,
    index: usize,
) -> Result<(), GeneratedEditError> {
    let target = Target::of(document, view, source, index)?;
    let change = LineChange {
        removed: true,
        ..LineChange::default()
    };
    let block = target.block(document, change)?;
    put_change(document, block)
}

/// Takes `changes` out of the file, so their Lines show as they are made. Gives how many there were.
pub fn remove_changes(
    document: &mut SubtitleDocument,
    changes: &[HssId],
) -> Result<usize, GeneratedEditError> {
    let removed: HashSet<HssId> = changes.iter().cloned().collect();
    let mut count = 0;
    edit_hss(document, |hss| {
        let before = hss.blocks.len();
        take_changes(hss, &removed);
        count = before - hss.blocks.len();
        Ok(())
    })?;
    Ok(count)
}

pub(crate) fn take_changes(hss: &mut HssDocument, removed: &HashSet<HssId>) {
    let is_removed = |block: &HssBlock| match block {
        HssBlock::Change(change) => removed.contains(&change.id),
        _ => false,
    };
    hss.blocks.retain(|block| !is_removed(block));
}

/// What the places in a source count: its text and its times.
pub(crate) enum Counted<'a> {
    Karaoke(&'a KaraokeBlock),
    Line { text: String, times: SourceTimes },
}

impl Counted<'_> {
    fn times(&self) -> SourceTimes {
        match self {
            Self::Karaoke(karaoke) => SourceTimes {
                start: karaoke.start,
                end: karaoke.end,
            },
            Self::Line { times, .. } => *times,
        }
    }

    /// Its units of the kind `word`, in each way that a block may count or show them.
    fn units(&self, word: &str) -> Vec<Vec<String>> {
        let characters = |text: &str| {
            let all = text.chars().map(String::from).collect();
            let seen = text.chars().filter(|c| !c.is_whitespace());
            vec![all, seen.map(String::from).collect()]
        };
        match self {
            Self::Karaoke(karaoke) => {
                let as_written = syllables(karaoke);
                let (sung, furigana): (Vec<String>, Vec<String>) = as_written
                    .iter()
                    .map(|syllable| syllable.split_once('|').unwrap_or((syllable, "")))
                    .map(|(sung, furigana)| (sung.to_owned(), furigana.to_owned()))
                    .unzip();
                let trimmed = |texts: &[String]| -> Vec<String> {
                    texts.iter().map(|text| text.trim().to_owned()).collect()
                };
                match word {
                    "syl" => vec![as_written, trimmed(&sung), sung],
                    "furi" => vec![
                        furigana
                            .into_iter()
                            .filter(|text| !text.is_empty())
                            .collect(),
                    ],
                    "word" => {
                        let words = words(karaoke, &sung);
                        vec![trimmed(&words), words]
                    }
                    "char" => characters(&sung.concat()),
                    _ => Vec::new(),
                }
            }
            Self::Line { text, .. } if word == "char" => characters(text),
            Self::Line { .. } => Vec::new(),
        }
    }
}

fn syllables(karaoke: &KaraokeBlock) -> Vec<String> {
    let is_late = karaoke.syllables.first().is_some_and(|it| it.offset_cs > 0);
    let before = is_late.then(String::new);
    let texts = karaoke.syllables.iter().map(|it| it.text.clone());
    before.into_iter().chain(texts).collect()
}

fn words(karaoke: &KaraokeBlock, sung: &[String]) -> Vec<String> {
    let mut words = vec![String::new()];
    let late = sung.len() - karaoke.syllables.len();
    for (syllable, text) in karaoke.syllables.iter().zip(&sung[late..]) {
        if let Some(word) = words.last_mut() {
            word.push_str(text);
        }
        if syllable.word_break_after {
            words.push(String::new());
        }
    }
    words
}

/// Keeps the changes of `source` on their generated Lines when the source was `before` and is `after` now.
pub(crate) fn follow_source(
    hss: &mut HssDocument,
    source: &HssId,
    before: &Counted<'_>,
    after: &Counted<'_>,
) {
    for block in &mut hss.blocks {
        let HssBlock::Change(change) = block else {
            continue;
        };
        if change.source != *source {
            continue;
        }
        let mut place = change.place.clone();
        place.follow_times(after.times());
        if let Some(word) = place.unit_word().map(str::to_owned) {
            let ways = before.units(&word).into_iter().zip(after.units(&word));
            for (before, after) in ways {
                if place.follow_units(&before, &after) {
                    break;
                }
            }
        }
        if place != change.place {
            change.place = place;
            change.meta.edited = true;
        }
    }
}
