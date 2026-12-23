use crate::bake::generators;
use crate::binding::HssBinding;
use crate::edit::edit_hss;
use crate::effects::insert_block;
use crate::project::OriginKind;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, ChangeBlock, ChangePlace, HssBlock, HssDocument, HssId, KaraokeBlock, SourceTimes,
};
use hikari_subtitle::{Line, LineId, NativeSource};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

/// The syllable of `karaoke` that `place` is about, counted from 0, or the one its word, reading or character starts in.
pub(crate) fn syllable_of(karaoke: &KaraokeBlock, place: &ChangePlace) -> Option<usize> {
    let at = place.unit_number()?.checked_sub(1)?;
    let written = syllables(karaoke);
    let late = written.len() - karaoke.syllables.len();
    let holding = |units_in: fn(&str) -> usize| {
        let mut end = 0;
        written.iter().position(|text| {
            end += units_in(text);
            at < end
        })
    };
    let sung = |text: &str| text.split('|').next().unwrap_or_default().chars().count();
    let syllable = match place.unit_word()? {
        "syl" => Some(at),
        "furi" => {
            holding(|text| usize::from(text.split_once('|').is_some_and(|(_, it)| !it.is_empty())))
        }
        "char" => holding(sung),
        "word" => {
            let breaks = karaoke.syllables.iter().map(|it| it.word_break_after);
            let mut word = 0;
            let mut words = breaks.map(|breaks| {
                let own = word;
                word += usize::from(breaks);
                own
            });
            words
                .position(|word| word == at)
                .map(|syllable| syllable + late)
        }
        _ => None,
    };
    syllable?
        .checked_sub(late)
        .filter(|at| *at < karaoke.syllables.len())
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

fn followed(place: &ChangePlace, before: &Counted<'_>, after: &Counted<'_>) -> ChangePlace {
    let mut place = place.clone();
    place.follow_times(after.times());
    if let Some(word) = place.unit_word().map(str::to_owned) {
        let ways = before.units(&word).into_iter().zip(after.units(&word));
        for (before, after) in ways {
            if place.follow_units(&before, &after) {
                break;
            }
        }
    }
    place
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
        if change.source == *source {
            let place = followed(&change.place, before, after);
            if place != change.place {
                change.place = place;
                change.meta.edited = true;
            }
        }
    }
}

/// How many changes of generated Lines an edit couldn't keep, though the user didn't ask for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftOut {
    pub changes: usize,
    /// Tells this edit from every other one.
    pub edit: u64,
}

impl LeftOut {
    fn new(changes: usize) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        (changes > 0).then(|| Self {
            changes,
            edit: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }
}

/// Notes in `document` that the edit it comes from left `changes` out.
pub(crate) fn note_left_out(document: &mut SubtitleDocument, changes: usize) {
    if let (Some(left_out), Some(binding)) = (LeftOut::new(changes), HssBinding::of(document)) {
        let mut binding = binding.clone();
        binding.left_out = Some(left_out);
        document.set_native(Some(NativeSource::new(binding)));
    }
}

fn shown_text(line: &Line) -> String {
    let text = String::from_utf8_lossy(&line.text);
    let mut parts = text.split('{');
    let first = parts.next().unwrap_or_default().to_owned();
    parts.fold(first, |shown, part| {
        shown + part.split_once('}').map_or(part, |(_, text)| text)
    })
}

fn counted<'a>(binding: &'a HssBinding, line: &Line) -> Counted<'a> {
    match binding.karaoke_block(line.id) {
        Some(karaoke) => Counted::Karaoke(karaoke),
        None => Counted::Line {
            text: shown_text(line),
            times: SourceTimes {
                start: line.start.value,
                end: line.end.value,
            },
        },
    }
}

/// What an edit makes of the changes.
#[derive(Default)]
struct Followed {
    /// `None` for one that goes.
    now: HashMap<HssId, Option<ChangeBlock>>,
    new: Vec<ChangeBlock>,
    left_out: usize,
    has_failed: bool,
}

struct Follower<'a> {
    before: &'a SubtitleDocument,
    after: &'a SubtitleDocument,
    was: &'a HssBinding,
    now: &'a HssBinding,
    makers: Makers<'a>,
    changes: &'a HashMap<HssId, Vec<&'a ChangeBlock>>,
    /// Where each change was before the edit.
    places: HashMap<&'a HssId, &'a ChangePlace>,
    joins: HashMap<LineId, LineId>,
    /// The Lines that this edit changed and kept.
    changed: Vec<LineId>,
    followed: Followed,
}

/// The blocks that make Lines.
struct Makers<'a> {
    /// Templates and graphs, which any source can have.
    shared: HashSet<&'a HssId>,
    /// Effects and motions before the edit, which only their own sources have.
    of_one: HashSet<&'a HssId>,
    by_source: HashMap<HssId, HssId>,
}

impl<'a> Makers<'a> {
    fn of(was: &'a HssBinding, now: &'a HssBinding) -> Self {
        let shared = now.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Template(_) | HssBlock::Graph(_) => block.id(),
            _ => None,
        });
        let of_one = was.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Effect(_) | HssBlock::Motion(_) => block.id(),
            _ => None,
        });
        let by_source = generators(&now.hss).into_iter();
        let by_source = by_source
            .filter_map(|(source, at)| Some((source.clone(), now.hss.blocks[at].id()?.clone())));
        Self {
            shared: shared.collect(),
            of_one: of_one.collect(),
            by_source: by_source.collect(),
        }
    }

    /// The block that makes of `source` what `by` makes of another one, for a change that moves there.
    fn like(&self, by: &HssId, source: &HssId) -> Option<HssId> {
        if self.shared.contains(by) || !self.of_one.contains(by) {
            return Some(by.clone());
        }
        self.by_source.get(source).cloned()
    }
}

impl Follower<'_> {
    fn put(&mut self, change: &ChangeBlock, source: LineId, place: ChangePlace, is_new: bool) {
        let Ok(id) = self.now.id_for(source) else {
            self.followed.has_failed = true;
            return;
        };
        let Some(by) = self.makers.like(&change.by, &id) else {
            self.followed.left_out += 1;
            return;
        };
        let mut moved = ChangeBlock {
            source: id,
            by,
            place,
            ..change.clone()
        };
        if is_new {
            moved.meta = BlockMeta::edited_default();
            self.followed.new.push(moved);
        } else if moved != *change {
            moved.meta.edited = true;
            self.followed.now.insert(change.id.clone(), Some(moved));
        }
    }

    /// `line` was taken apart into itself and `copies`.
    fn split(&mut self, changes: &[&ChangeBlock], line: LineId, copies: &[LineId]) {
        let (Some(was), after) = (self.before.line(line), self.after) else {
            return;
        };
        let mut lines: Vec<&Line> = std::iter::once(&line)
            .chain(copies)
            .filter_map(|line| after.line(*line).map(|line| &**line))
            .collect();
        lines.sort_by_key(|line| after.row(line.id));
        let before = counted(self.was, was);
        let parts: Vec<Counted<'_>> = lines.iter().map(|line| counted(self.now, line)).collect();
        let times: Vec<SourceTimes> = parts.iter().map(Counted::times).collect();
        for change in changes {
            let place = *self.places.get(&change.id).unwrap_or(&&change.place);
            let by_unit = || {
                let word = place.unit_word()?;
                let ways = before.units(word).into_iter().enumerate();
                ways.into_iter().find_map(|(way, before)| {
                    let units = parts.iter().map(|part| part.units(word));
                    let parts: Option<Vec<_>> = units
                        .map(|mut ways| (way < ways.len()).then(|| ways.swap_remove(way)))
                        .collect();
                    place.unit_in(&before, &parts?)
                })
            };
            match place.moment_in(&times).or_else(by_unit) {
                Some((part, place)) => self.put(change, lines[part].id, place, false),
                None if place.unit_word().is_some() || place.source_times.is_some() => {}
                None => {
                    for copy in copies {
                        self.put(change, *copy, place.clone(), true);
                    }
                }
            }
        }
    }

    /// The Line that `line`, which is gone, was joined to. An edit that doesn't say so made it cover the times of both.
    fn joined_to(&self, line: &Line) -> Option<LineId> {
        let covers = |other: &Line| {
            other.start.value <= line.start.value && line.end.value <= other.end.value
        };
        let covers_it_now = |other: &LineId| {
            let (was, now) = (self.before.line(*other), self.after.line(*other));
            was.zip(now)
                .is_some_and(|(was, now)| !covers(was) && covers(now))
        };
        let told = self.joins.get(&line.id).copied();
        let told = told.filter(|kept| self.after.line(*kept).is_some());
        told.or_else(|| self.changed.iter().copied().find(covers_it_now))
    }

    /// Whether `source` has a change of its own at `place`, or got one from another Line that was joined to it.
    fn is_taken(&self, source: &HssId, by: &HssId, place: &ChangePlace) -> bool {
        let is_there = |it: &ChangeBlock| {
            it.source == *source && it.by == *by && it.place.parts == place.parts
        };
        let own = self.changes.get(source).into_iter().flatten();
        let mut unmoved = own.filter(|it| !self.followed.now.contains_key(&it.id));
        let mut moved = self.followed.now.values().flatten();
        unmoved.any(|it| is_there(it)) || moved.any(is_there)
    }

    fn join(&mut self, changes: &[&ChangeBlock], line: &Line, kept: LineId) {
        let Some(now) = self.after.line(kept) else {
            return;
        };
        let (units_of, joined) = (counted(self.was, line), counted(self.now, now));
        let source = self.now.hss_id(kept);
        for change in changes {
            let place = &change.place;
            let by_unit = || {
                let word = place.unit_word()?;
                let ways = units_of.units(word).into_iter().zip(joined.units(word));
                ways.into_iter()
                    .find_map(|(units, joined)| place.unit_at_end_of(&joined, &units))
            };
            let by_time = place.moment_in(&[joined.times()]).map(|(_, place)| place);
            let is_same_maker = source.as_ref().is_some_and(|source| {
                self.makers.like(&change.by, source).as_ref() == Some(&change.by)
            });
            let is_free = |place: &ChangePlace| {
                let source = source.as_ref();
                source.is_some_and(|source| !self.is_taken(source, &change.by, place))
            };
            let place = by_time.or_else(by_unit);
            match place.filter(|_| is_same_maker).filter(is_free) {
                Some(place) => self.put(change, kept, place, false),
                None => {
                    self.followed.left_out += 1;
                    self.followed.now.insert(change.id.clone(), None);
                }
            }
        }
    }

    fn line(&mut self, changes: &[&ChangeBlock], line: LineId, copies: &[LineId]) {
        let (Some(was), now) = (self.before.line(line), self.after.line(line)) else {
            return;
        };
        let Some(now) = now else {
            match self.joined_to(was) {
                Some(kept) => self.join(changes, was, kept),
                None => {
                    let gone = changes.iter().map(|change| (change.id.clone(), None));
                    self.followed.now.extend(gone);
                }
            }
            return;
        };
        let is_edited = was.text != now.text
            || was.start.value != now.start.value
            || was.end.value != now.end.value;
        if is_edited && !copies.is_empty() {
            self.split(changes, line, copies);
            return;
        }
        for change in changes {
            for copy in copies {
                self.put(change, *copy, change.place.clone(), true);
            }
            let is_followed = self.was.karaoke_block(line).is_some();
            if is_edited && !is_followed {
                let (before, after) = (counted(self.was, was), counted(self.now, now));
                let place = followed(&change.place, &before, &after);
                self.put(change, line, place, false);
            }
        }
    }
}

/// Keeps the changes of generated Lines right after an edit of the Lines. `false` when the system gives no ids.
pub(crate) fn follow_changes(before: &SubtitleDocument, after: &mut SubtitleDocument) -> bool {
    let (Some(was), Some(now)) = (HssBinding::of(before), HssBinding::of(after)) else {
        return true;
    };
    let mut changes: HashMap<HssId, Vec<&ChangeBlock>> = HashMap::new();
    for change in now.changes() {
        changes
            .entry(change.source.clone())
            .or_default()
            .push(change);
    }
    if changes.is_empty() {
        return true;
    }
    let mut copies_of: HashMap<LineId, Vec<LineId>> = HashMap::new();
    for (copy, of) in after.copies() {
        if after.line(*copy).is_some() {
            copies_of.entry(*of).or_default().push(*copy);
        }
    }
    let touched: BTreeSet<LineId> = after
        .touched()
        .iter()
        .chain(copies_of.keys())
        .copied()
        .collect();
    let is_part = |line: LineId| {
        let origin = was.origin(line).or_else(|| now.origin(line));
        origin.is_some_and(|origin| matches!(origin.kind, OriginKind::KaraokePart(_)))
    };
    let of_line = |line: LineId| {
        let id = was.hss_id(line).or_else(|| now.hss_id(line));
        id.filter(|_| !is_part(line))
            .and_then(|id| changes.get(&id))
    };
    let mut changed: Vec<(LineId, &Vec<&ChangeBlock>)> = touched
        .iter()
        .filter_map(|line| Some((*line, of_line(*line)?)))
        .collect();
    changed.sort_by_key(|(line, _)| after.line(*line).is_none());
    if changed.is_empty() {
        return true;
    }
    let copies = changed.iter().filter_map(|(line, _)| copies_of.get(line));
    let copies: Vec<LineId> = copies.flatten().copied().collect();
    if now.ids_for(&copies, 0).is_err() {
        return false;
    }
    let is_kept = |line: &LineId| {
        before.line(*line).is_some() && after.line(*line).is_some() && !is_part(*line)
    };
    let mut follower = Follower {
        before,
        after,
        was,
        now,
        makers: Makers::of(was, now),
        changes: &changes,
        places: was.changes().map(|it| (&it.id, &it.place)).collect(),
        joins: after.joins().iter().copied().collect(),
        changed: touched.iter().copied().filter(is_kept).collect(),
        followed: Followed::default(),
    };
    for (line, changes) in changed {
        let copies = copies_of.get(&line).map_or(&[][..], Vec::as_slice);
        follower.line(changes, line, copies);
    }
    let Followed {
        now: mut followed,
        new,
        left_out,
        has_failed,
    } = follower.followed;
    if has_failed {
        return false;
    }
    if followed.is_empty() && new.is_empty() && left_out == 0 {
        return true;
    }
    let Ok((_, ids)) = now.ids_for(&[], new.len()) else {
        return false;
    };
    let new = ids.into_iter().zip(new);
    let new: Vec<ChangeBlock> = new
        .map(|(id, change)| ChangeBlock { id, ..change })
        .collect();
    let edited = edit_hss(after, |hss| {
        hss.blocks.retain_mut(|block| {
            let HssBlock::Change(change) = block else {
                return true;
            };
            match followed.remove(&change.id) {
                Some(Some(now)) => *change = now,
                Some(None) => return false,
                None => {}
            }
            true
        });
        for change in new {
            insert_block(hss, HssBlock::Change(change));
        }
        Ok::<(), ()>(())
    });
    note_left_out(after, left_out);
    edited.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::{PlaceNumber, PlacePart, parse_hss};

    #[test]
    fn a_place_says_its_syllable() {
        let file = "HikariSub Source 1\n\n[karaoke r6m2q4za] 5 7\n~ 20 a|x\n~ 50 ki\n/\n~ 90\n~ 120 ra|y\n";
        let document = parse_hss(file.as_bytes()).document;
        let HssBlock::Karaoke(karaoke) = &document.blocks[0] else {
            panic!("not karaoke");
        };
        let place = |word: &str, number| ChangePlace {
            parts: vec![PlacePart {
                word: word.to_owned(),
                name: None,
                number: Some(PlaceNumber::whole(number)),
            }],
            ..ChangePlace::default()
        };
        let syllables = |word: &str| -> Vec<Option<usize>> {
            let numbers = 1..=5;
            numbers
                .map(|number| syllable_of(karaoke, &place(word, number)))
                .collect()
        };
        assert_eq!(syllables("syl"), [None, Some(0), Some(1), Some(2), Some(3)]);
        assert_eq!(syllables("furi"), [Some(0), Some(3), None, None, None]);
        assert_eq!(syllables("word"), [Some(0), Some(2), None, None, None]);
        let of_characters = [Some(0), Some(1), Some(1), Some(3), Some(3)];
        assert_eq!(syllables("char"), of_characters);
    }
}
