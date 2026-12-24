use crate::bake::{GeneratedEditError, without_direction_marks};
use crate::binding::HssBinding;
use crate::change_follow::syllable_of;
use crate::edit::edit_hss;
use crate::effects::insert_block;
use crate::generated::{BlockLines, GeneratedView, MadeLines, SourceState};
use crate::project::{OriginKind, shown_style_name};
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, ChangeBlock, GeneratedAssLine, GeneratedOrigin, HssBlock, HssDocument, HssId,
    LineChange, MadePlace, SourceTimes, change_place,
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

    /// The block that made the shown Line `index`.
    pub(crate) fn block_of(&self, index: usize) -> Option<&HssId> {
        let mut left = self.origins.get(index)?.made;
        let lines = |call: &BlockLines| call.lines.as_ref().map_or(0, Vec::len);
        let call = self.calls.iter().find(|call| {
            let is_in_it = left < lines(call);
            left = left.saturating_sub(lines(call));
            is_in_it
        });
        call.map(|call| &call.block)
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

/// The only one of `places` that is in the unit of `place`, as its Line is.
fn only_in_unit_of(place: &MadePlace, places: &[Option<&MadePlace>]) -> Option<usize> {
    let is_it = |at: &usize| places[*at].is_some_and(|other| other.is_in_same_unit(place));
    let mut found = (0..places.len()).filter(is_it);
    found.next().filter(|_| found.next().is_none())
}

impl GeneratedView {
    /// Which Line of `source` in `now`, made after an edit, is the one that has `index` here. `None` when it is gone or
    /// can't be told from others.
    pub fn index_in(&self, now: &Self, source: &HssId, index: usize) -> Option<usize> {
        let (before, places) = (self.places_of(source), now.places_of(source));
        let Some(place) = before.get(index).copied().flatten() else {
            let line = |view: &Self| view.lines.get(source)?.get(index).cloned();
            let (was, is) = (line(self)?, line(now)?);
            return ((was.text, was.layer) == (is.text, is.layer)).then_some(index);
        };
        let same_row = places.get(index).copied().flatten();
        if same_row == Some(place) {
            return Some(index);
        }
        let is_known = only_in_unit_of(place, &before).is_some();
        let moved = only_in_unit_of(place, &places).filter(|_| is_known);
        let is_renamed =
            before.len() == places.len() && same_row.is_some_and(|now| now.is_at(place));
        moved.or(is_renamed.then_some(index))
    }

    /// The place of each shown Line of `source`, which the shown Lines themselves don't have.
    fn places_of(&self, source: &HssId) -> Vec<Option<&MadePlace>> {
        let Some(made) = self.made.get(source) else {
            return Vec::new();
        };
        let place = |origin: &GeneratedOrigin| {
            let (lines, at) = made.made(origin.made)?;
            lines[at].place.as_ref()
        };
        made.origins.iter().map(place).collect()
    }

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

    fn shown(&self) -> GeneratedAssLine {
        let made = &self.made[self.at];
        let laid = self.change.map(|block| block.change.laid_over(made));
        laid.flatten().unwrap_or_else(|| made.clone())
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

/// A generated Line as a change of it starts: how it shows, but without direction marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditableLine {
    pub line: GeneratedAssLine,
    pub change: Option<HssId>,
}

/// The generated Line `index` of `source` for [`change_generated_line`], with the same errors.
pub fn editable_line(
    document: &SubtitleDocument,
    view: &GeneratedView,
    source: LineId,
    index: usize,
) -> Result<EditableLine, GeneratedEditError> {
    let target = Target::of(document, view, source, index)?;
    let line = target.shown();
    target.block(document, LineChange::default())?;
    Ok(EditableLine {
        line,
        change: target.change.map(|change| change.id.clone()),
    })
}

/// The syllable of the karaoke Line `source`, counted from 0, that its generated Line `index` is made for. `None` when it
/// is for the whole Line, or its maker doesn't say.
pub fn syllable_of_line(
    document: &SubtitleDocument,
    view: &GeneratedView,
    source: LineId,
    index: usize,
) -> Option<usize> {
    let karaoke = HssBinding::of(document)?.karaoke_block(source)?;
    let target = Target::of(document, view, source, index).ok()?;
    let (_, place) = change_place(target.made, target.at, target.times)?;
    syllable_of(karaoke, &place)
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
    let shown = target.shown();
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
