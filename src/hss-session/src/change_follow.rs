use crate::bake::generators;
use crate::binding::HssBinding;
use crate::edit::edit_hss;
use crate::effects::insert_block;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    BlockMeta, ChangeBlock, ChangePlace, HssBlock, HssDocument, HssId, KaraokeBlock, SourceTimes,
};
use hikari_subtitle::{Line, LineId, NativeSource};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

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
        static LAST: AtomicU64 = AtomicU64::new(0);
        (changes > 0).then(|| Self {
            changes,
            edit: LAST.fetch_add(1, Ordering::Relaxed),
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
    makers: HashMap<HssId, HssId>,
    followed: Followed,
}

impl<'a> Follower<'a> {
    /// The block that makes of `source` what `by` makes of another one, for a change that moves there.
    fn maker(&self, by: &HssId, source: &HssId) -> Option<HssId> {
        let is_shared = |block: &HssBlock| {
            block.id() == Some(by) && matches!(block, HssBlock::Template(_) | HssBlock::Graph(_))
        };
        if self.now.hss.blocks.iter().any(is_shared) {
            return Some(by.clone());
        }
        let is_of_one = |block: &HssBlock| {
            block.id() == Some(by) && matches!(block, HssBlock::Effect(_) | HssBlock::Motion(_))
        };
        if self.was.hss.blocks.iter().any(is_of_one) {
            self.makers.get(source).cloned()
        } else {
            Some(by.clone())
        }
    }

    fn put(&mut self, change: &ChangeBlock, source: LineId, place: ChangePlace, is_new: bool) {
        let Ok(id) = self.now.id_for(source) else {
            self.followed.has_failed = true;
            return;
        };
        let Some(by) = self.maker(&change.by, &id) else {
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
            let place = &change.place;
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

    /// The Line that `line`, which is gone, was joined to: it now covers the times of both.
    fn joined_to(&self, line: &Line) -> Option<LineId> {
        let covers = |other: &Line| {
            other.start.value <= line.start.value && line.end.value <= other.end.value
        };
        let mut others = self.after.touched().iter();
        let found = others.find(|&&other| {
            let (was, now) = (self.before.line(other), self.after.line(other));
            was.zip(now)
                .is_some_and(|(was, now)| !covers(was) && covers(now))
        });
        found.copied()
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
            let is_same_maker = source
                .as_ref()
                .is_some_and(|source| self.maker(&change.by, source).as_ref() == Some(&change.by));
            match by_time.or_else(by_unit).filter(|_| is_same_maker) {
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
            if is_edited && self.now.karaoke_block(line).is_none() {
                let (before, after) = (counted(self.was, was), counted(self.now, now));
                let place = followed(&change.place, &before, &after);
                self.put(change, line, place, false);
            }
        }
    }
}

/// Keeps the changes of generated Lines right after an edit of the Lines, where `copies` are its new Lines, each with the
/// one it has everything from. `false` when the system gives no ids.
pub(crate) fn follow_changes(
    before: &SubtitleDocument,
    after: &mut SubtitleDocument,
    copies: &[(LineId, LineId)],
) -> bool {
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
    for (copy, of) in copies {
        if after.line(*copy).is_some() {
            copies_of.entry(*of).or_default().push(*copy);
        }
    }
    let makers = generators(&now.hss).into_iter();
    let makers =
        makers.filter_map(|(source, at)| Some((source.clone(), now.hss.blocks[at].id()?.clone())));
    let mut follower = Follower {
        before,
        after,
        was,
        now,
        makers: makers.collect(),
        followed: Followed::default(),
    };
    let touched: BTreeSet<LineId> = after
        .touched()
        .iter()
        .chain(copies_of.keys())
        .copied()
        .collect();
    for line in touched {
        let of_line = now.hss_id(line).and_then(|id| changes.get(&id));
        if let Some(changes) = of_line {
            let copies = copies_of.get(&line).map_or(&[][..], Vec::as_slice);
            follower.line(changes, line, copies);
        }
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
    let new: Result<Vec<ChangeBlock>, _> = {
        let mut used = BTreeSet::new();
        let with_id = |change: ChangeBlock| loop {
            let id = now.id_for_block()?;
            if used.insert(id.clone()) {
                return Ok::<_, hikari_hss::IdError>(ChangeBlock { id, ..change });
            }
        };
        new.into_iter().map(with_id).collect()
    };
    let Ok(new) = new else {
        return false;
    };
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
    use crate::open_hss;
    use hikari_subtitle::{DocumentTime, SharedLine, TimeField};

    const FILE: &str = "HikariSub Source 1

[style Sign]
font: 48 Arial

@s2d4n2ce 0:01 0:05
style: Sign
> {\\b1}Hello wo

@s2d4n2cf 0:01 0:05
style: Sign
> other

[graph g2b3c4d5] Sparkles
style: Sign
body:
  {}

[effect e2b3c4d5] frames
source: s2d4n2ce
source: s2d4n2cf

[change c2aaaaaa]
source: s2d4n2ce
by: g2b3c4d5
at: char 7
unit: w
was-layer: 0
layer: 1

[change c2bbbbbb]
source: s2d4n2ce
by: e2b3c4d5
at: time 3
source-times: 0:01 0:05
was-layer: 0
layer: 2

[change c2cccccc]
source: s2d4n2ce
by: g2b3c4d5
was-layer: 0
layer: 3
";

    /// Each change as its source, its place and its layer.
    fn places(document: &SubtitleDocument) -> Vec<String> {
        let binding = HssBinding::of(document).expect("an .hss");
        let first = document
            .lines()
            .next()
            .and_then(|line| binding.hss_id(line.id));
        let place = |change: &ChangeBlock| {
            let parts = change.place.parts.iter().map(ToString::to_string);
            let parts: Vec<String> = parts.collect();
            let layer = change.change.layer.as_ref().expect("a layer").now;
            let line = if Some(&change.source) == first.as_ref() {
                "first"
            } else {
                "second"
            };
            format!("{layer} {line} {}", parts.join(" "))
                .trim_end()
                .to_owned()
        };
        let mut places: Vec<String> = binding.changes().map(place).collect();
        places.sort();
        places
    }

    fn timed(line: &Line, start: i64, end: i64, text: &str) -> SharedLine {
        let at = |seconds: i64| TimeField {
            lexeme: Vec::new(),
            value: DocumentTime::from_microseconds(seconds * 1_000_000),
        };
        SharedLine::new(Line {
            start: at(start),
            end: at(end),
            text: text.into(),
            ..line.clone()
        })
    }

    fn give_effect(document: &mut SubtitleDocument, line: LineId) {
        let binding = HssBinding::of(document).expect("an .hss");
        let id = binding.id_for(line).expect("an id");
        edit_hss(document, |hss| {
            for block in &mut hss.blocks {
                if let HssBlock::Effect(effect) = block {
                    effect.sources.push(id.clone());
                }
            }
            Ok::<(), ()>(())
        })
        .expect("an editable file");
    }

    #[test]
    fn changes_go_with_the_part_of_the_line_they_are_for() {
        let opened = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
        let line = opened.lines().next().expect("a Line").clone();
        let all = ["1 first char 7", "2 first time 3", "3 first"];
        assert_eq!(places(&opened), all);

        let mut doubled = opened.clone();
        let copy = doubled.insert_line_after(line.id, &line).expect("a copy");
        give_effect(&mut doubled, copy);
        assert!(follow_changes(&opened, &mut doubled, &[(copy, line.id)]));
        let twice = [all, ["1 second char 7", "2 second time 3", "3 second"]].concat();
        let mut twice = twice;
        twice.sort_unstable();
        assert_eq!(places(&doubled), twice);

        let mut split = opened.clone();
        split.replace_line(timed(&line, 1, 3, "{\\b1}Hello "));
        let rest = timed(&line, 3, 5, "{\\b1}wo");
        let copy = split.insert_line_after(line.id, &rest).expect("the rest");
        give_effect(&mut split, copy);
        assert!(follow_changes(&opened, &mut split, &[(copy, line.id)]));
        assert_eq!(
            places(&split),
            ["1 second char 1", "2 second time 1", "3 first", "3 second"]
        );

        split.take_touched();
        let mut joined = split.clone();
        joined.remove_line(copy);
        joined.replace_line(timed(&line, 1, 5, "{\\b1}Hello wo"));
        assert!(follow_changes(&split, &mut joined, &[]));
        assert_eq!(places(&joined), all);
        let left_out = HssBinding::of(&joined).and_then(HssBinding::left_out);
        assert_eq!(left_out.map(|left_out| left_out.changes), Some(1));

        let mut typed = opened.clone();
        typed.replace_line(timed(&line, 2, 5, "Oh, hello wo"));
        assert!(follow_changes(&opened, &mut typed, &[]));
        assert_eq!(
            places(&typed),
            ["1 first char 11", "2 first time 2", "3 first"]
        );

        let mut without = opened.clone();
        without.remove_line(line.id);
        assert!(follow_changes(&opened, &mut without, &[]));
        assert_eq!(places(&without), [""; 0]);
        assert_eq!(
            HssBinding::of(&without).and_then(HssBinding::left_out),
            None
        );
    }
}
