use crate::compile::GeneratedAssLine;
use crate::id::HssId;
use crate::model::{BlockMeta, HssBlock};
use crate::text_merge::merge_text;
use crate::time::{format_hss_number, parse_hss_number};
use hikari_subtitle::DocumentTime;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt;

const UNITS: [&str; 5] = ["syl", "word", "char", "furi", "highlight"];
const NTH: &str = "nth";
const TIME: &str = "time";

/// A number in `at:`, kept in millionths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PlaceNumber(i64);

impl PlaceNumber {
    pub const fn from_millionths(millionths: i64) -> Self {
        Self(millionths)
    }

    pub const fn millionths(self) -> i64 {
        self.0
    }

    pub fn whole(number: usize) -> Self {
        Self(i64::try_from(number).map_or(i64::MAX, |number| number.saturating_mul(1_000_000)))
    }

    fn parse(text: &str) -> Option<Self> {
        let number = parse_hss_number(text).filter(|number| (0.0..=1e9).contains(number))?;
        Some(Self((number * 1e6).round() as i64))
    }
}

impl fmt::Display for PlaceNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_hss_number(self.0 as f64 / 1e6))
    }
}

/// One part of `at:`, such as `syl 3` or `loop:spark 2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacePart {
    pub word: String,
    pub name: Option<String>,
    pub number: Option<PlaceNumber>,
}

impl PlacePart {
    fn is_unit(&self) -> bool {
        UNITS.contains(&self.word.as_str())
    }
}

impl fmt::Display for PlacePart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.word)?;
        if let Some(name) = &self.name {
            write!(f, ":{}", name.replace('%', "%25").replace(' ', "%20"))?;
        }
        self.number.map_or(Ok(()), |number| write!(f, " {number}"))
    }
}

/// The parts in the value of `at:`. `None` when it isn't a list of parts.
pub(crate) fn parse_place(value: &str) -> Option<Vec<PlacePart>> {
    let mut parts: Vec<PlacePart> = Vec::new();
    for token in value.split(' ') {
        if token.starts_with(|first: char| first.is_ascii_digit()) {
            let part = parts.last_mut().filter(|part| part.number.is_none())?;
            part.number = Some(PlaceNumber::parse(token)?);
            continue;
        }
        let (word, name) = match token.split_once(':') {
            Some((word, name)) => (word, Some(name)),
            None => (token, None),
        };
        let is_word = word.starts_with(|first: char| first.is_ascii_lowercase())
            && word
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        if !is_word || name.is_some_and(str::is_empty) {
            return None;
        }
        parts.push(PlacePart {
            word: word.to_owned(),
            name: name.map(|name| name.replace("%20", " ").replace("%25", "%")),
            number: None,
        });
    }
    Some(parts)
}

pub(crate) fn place_text(parts: &[PlacePart]) -> String {
    let parts: Vec<String> = parts.iter().map(PlacePart::to_string).collect();
    parts.join(" ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceTimes {
    pub start: DocumentTime,
    pub end: DocumentTime,
}

impl SourceTimes {
    /// `None` for a block that nothing is made from.
    pub fn of(source: &HssBlock) -> Option<Self> {
        let (start, end) = match source {
            HssBlock::Line(line) => (line.start, line.end),
            HssBlock::Karaoke(karaoke) => (karaoke.start, karaoke.end),
            _ => return None,
        };
        Some(Self { start, end })
    }
}

/// Which generated Line of its source and block a change is for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangePlace {
    pub node: Option<String>,
    pub parts: Vec<PlacePart>,
    pub unit: Option<String>,
    pub source_times: Option<SourceTimes>,
}

impl ChangePlace {
    /// Counts the moments in it from the start the source has now. Without a way to, it stays as it is.
    pub fn follow_times(&mut self, now: SourceTimes) {
        let Some(was) = self.source_times else {
            return;
        };
        let mut parts = self.parts.clone();
        for part in parts.iter_mut().filter(|part| part.word == TIME) {
            let point = part
                .number
                .and_then(|point| point_now(point, Some(was), now));
            if point.is_none() {
                return;
            }
            part.number = point;
        }
        self.parts = parts;
        self.source_times = Some(now);
    }

    fn has_time(&self) -> bool {
        self.parts.iter().any(|part| part.word == TIME)
    }

    /// This moment in the one of `parts` that shows it, each a source with its times. `None` for a place without a moment.
    pub fn moment_in(&self, parts: &[SourceTimes]) -> Option<(usize, Self)> {
        let was = self.source_times.filter(|_| self.has_time())?;
        let from = |start: DocumentTime| (milliseconds(was.start) - milliseconds(start)) * 1000;
        let part = parts.iter().position(|part| {
            let length = (milliseconds(part.end) - milliseconds(part.start)) * 1000;
            let mut times = self.parts.iter().filter(|part| part.word == TIME);
            times.all(|time| {
                let point = time.number.map(|point| point.0 + from(part.start));
                point.is_some_and(|point| (0..length).contains(&point))
            })
        })?;
        let mut place = self.clone();
        for time in place.parts.iter_mut().filter(|part| part.word == TIME) {
            let point = time.number.map(|point| point.0 + from(parts[part].start));
            time.number = point.map(PlaceNumber);
        }
        place.source_times = Some(parts[part]);
        Some((part, place))
    }

    /// Its first unit in the one of `parts` that has it, where `parts` are the units of `before`, taken apart in order.
    /// Tags don't count, nor does empty text that the cut left.
    pub fn unit_in(&self, before: &[String], parts: &[Vec<String>]) -> Option<(usize, Self)> {
        let (text, number) = (self.unit.as_ref()?, self.unit_number()?);
        if before.get(number - 1) != Some(text) {
            return None;
        }
        if !before.iter().eq(parts.iter().flatten()) {
            return self.unit_with_its_first_character(before, number, parts);
        }
        let mut left = number;
        let part = parts.iter().position(|part| {
            let is_in = left <= part.len();
            left -= if is_in { 0 } else { part.len() };
            is_in
        })?;
        Some((part, self.with_unit_number(left)))
    }

    fn unit_with_its_first_character(
        &self,
        before: &[String],
        number: usize,
        parts: &[Vec<String>],
    ) -> Option<(usize, Self)> {
        let all: String = before.iter().map(|unit| seen(unit)).collect();
        let still: String = parts.iter().flatten().map(|unit| seen(unit)).collect();
        if all != still || seen(&before[number - 1]).is_empty() {
            return None;
        }
        let at: usize = before[..number - 1].iter().map(|u| seen(u).len()).sum();
        let units = parts.iter().enumerate();
        let units = units.flat_map(|(part, units)| (1..).zip(units).map(move |unit| (part, unit)));
        let mut end = 0;
        let mut units = units.filter(|(_, (_, unit))| {
            end += seen(unit).len();
            at < end
        });
        let (part, (number, unit)) = units.next()?;
        let mut place = self.with_unit_number(number);
        place.unit = Some(unit.clone());
        Some((part, place))
    }

    /// Its first unit where `joined` ends with the units it was counted in.
    pub fn unit_at_end_of(&self, joined: &[String], units: &[String]) -> Option<Self> {
        let number = self.unit_number()?;
        let is_counted = units.get(number - 1) == self.unit.as_ref();
        (is_counted && joined.ends_with(units))
            .then(|| self.with_unit_number(number + joined.len() - units.len()))
    }

    /// The number of its first unit.
    pub fn unit_number(&self) -> Option<usize> {
        let unit = self.parts.iter().find(|part| part.is_unit())?;
        let number = usize::try_from(unit.number?.0 / 1_000_000).ok()?;
        Some(number).filter(|number| *number > 0)
    }

    fn with_unit_number(&self, number: usize) -> Self {
        let mut place = self.clone();
        if let Some(unit) = place.parts.iter_mut().find(|part| part.is_unit()) {
            unit.number = Some(PlaceNumber::whole(number));
        }
        place
    }

    /// The word of its first unit, such as `syl`.
    pub fn unit_word(&self) -> Option<&str> {
        let unit = self.parts.iter().find(|part| part.is_unit())?;
        Some(&unit.word)
    }

    /// Follows its first unit, one of `before`, to where an edit put it in `after`. A unit that went stays named. `false`
    /// when it isn't one of `before`.
    pub fn follow_units(&mut self, before: &[String], after: &[String]) -> bool {
        let Some(text) = &self.unit else {
            return false;
        };
        let Some(part) = self.parts.iter_mut().find(|part| part.is_unit()) else {
            return false;
        };
        let at = part.number.and_then(|number| {
            let at = usize::try_from(number.0 / 1_000_000).ok()?.checked_sub(1)?;
            let mut near = [Some(at), at.checked_sub(1), Some(at + 1)].into_iter();
            let found = near.find(|at| at.is_some_and(|at| before.get(at) == Some(text)));
            Some((at, found??))
        });
        let Some((counted, at)) = at else {
            return false;
        };
        if let Some(now) = unit_now(before, after, at) {
            let number = (now + counted + 1).saturating_sub(at).max(1);
            part.number = Some(PlaceNumber::whole(number));
            self.unit = Some(after[now].clone());
        }
        true
    }
}

/// The text without its tags and spaces.
fn seen(text: &str) -> String {
    let mut parts = text.split('{');
    let first = parts.next().unwrap_or_default().to_owned();
    let shown = parts.fold(first, |shown, part| {
        shown + part.split_once('}').map_or(part, |(_, text)| text)
    });
    shown.split_whitespace().collect()
}

/// Where the unit `at` of `before` is in `after`.
fn unit_now(before: &[String], after: &[String], at: usize) -> Option<usize> {
    let same = |(a, b): &(&String, &String)| a == b;
    let head = before.iter().zip(after).take_while(same).count();
    let most = before.len().min(after.len()) - head;
    let ends = before.iter().rev().zip(after.iter().rev());
    let tail = ends.take(most).take_while(same).count();
    if at < head {
        return Some(at);
    }
    if at >= before.len() - tail {
        return Some(at + after.len() - before.len());
    }
    let (was, now) = (
        &before[head..before.len() - tail],
        &after[head..after.len() - tail],
    );
    let same = now
        .iter()
        .enumerate()
        .filter(|(_, unit)| **unit == before[at]);
    if let Some((now, _)) = same.min_by_key(|(now, _)| (head + now).abs_diff(at)) {
        return Some(head + now);
    }
    if was.concat() == now.concat() {
        let start: usize = was[..at - head].iter().map(String::len).sum();
        let mut end = 0;
        let covers = |unit: &String| {
            end += unit.len();
            start < end
        };
        return Some(head + now.iter().position(covers)?);
    }
    (was.len() == now.len()).then_some(at)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed<T> {
    pub was: T,
    pub now: T,
}

impl<T: PartialEq + Clone> Changed<T> {
    fn between(was: &T, now: &T) -> Option<Self> {
        (was != now).then(|| Self {
            was: was.clone(),
            now: now.clone(),
        })
    }
}

/// What the user changed in one generated Line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineChange {
    pub removed: bool,
    /// How much later than made.
    pub start: Option<DocumentTime>,
    /// How much later than made.
    pub end: Option<DocumentTime>,
    pub style: Option<Changed<String>>,
    pub layer: Option<Changed<i64>>,
    pub actor: Option<Changed<String>>,
    pub effect: Option<Changed<String>>,
    pub margins: Option<Changed<[i64; 3]>>,
    pub comment: Option<bool>,
    pub text: Option<Changed<String>>,
}

fn time_between(was: DocumentTime, now: DocumentTime) -> Option<DocumentTime> {
    let by = now.microseconds().saturating_sub(was.microseconds());
    (by != 0).then(|| DocumentTime::from_microseconds(by))
}

fn moved(time: DocumentTime, by: Option<DocumentTime>) -> DocumentTime {
    let by = by.map_or(0, DocumentTime::microseconds);
    DocumentTime::from_microseconds(time.microseconds().saturating_add(by))
}

fn margins(line: &GeneratedAssLine) -> [i64; 3] {
    [line.margin_left, line.margin_right, line.margin_vertical]
}

impl LineChange {
    /// What makes `edited` of `made`. Extradata isn't something the user changes.
    pub fn between(made: &GeneratedAssLine, edited: &GeneratedAssLine) -> Self {
        Self {
            removed: false,
            start: time_between(made.start, edited.start),
            end: time_between(made.end, edited.end),
            style: Changed::between(&made.style, &edited.style),
            layer: Changed::between(&made.layer, &edited.layer),
            actor: Changed::between(&made.actor, &edited.actor),
            effect: Changed::between(&made.effect, &edited.effect),
            margins: Changed::between(&margins(made), &margins(edited)),
            comment: (made.comment != edited.comment).then_some(edited.comment),
            text: Changed::between(&made.text, &edited.text),
        }
    }

    /// This change of `made` after an edit of the Line as this shows it, `shown`, to `edited`. What the edit left alone
    /// stays the user's, also when it is made like that now.
    #[must_use]
    pub fn after_edit(
        &self,
        made: &GeneratedAssLine,
        shown: &GeneratedAssLine,
        edited: &GeneratedAssLine,
    ) -> Self {
        fn either<T>(is_kept: bool, kept: &Option<T>, new: Option<T>) -> Option<T>
        where
            T: Clone,
        {
            if is_kept { kept.clone() } else { new }
        }
        let new = Self::between(made, edited);
        Self {
            removed: false,
            start: either(shown.start == edited.start, &self.start, new.start),
            end: either(shown.end == edited.end, &self.end, new.end),
            style: either(shown.style == edited.style, &self.style, new.style),
            layer: either(shown.layer == edited.layer, &self.layer, new.layer),
            actor: either(shown.actor == edited.actor, &self.actor, new.actor),
            effect: either(shown.effect == edited.effect, &self.effect, new.effect),
            margins: either(
                margins(shown) == margins(edited),
                &self.margins,
                new.margins,
            ),
            comment: either(shown.comment == edited.comment, &self.comment, new.comment),
            text: either(shown.text == edited.text, &self.text, new.text),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether `line` has every value the user gave. Times and a removed Line can't be told from it.
    pub fn shows_in(&self, line: &GeneratedAssLine) -> bool {
        fn has<T: PartialEq>(change: &Option<Changed<T>>, value: &T) -> bool {
            change.as_ref().is_none_or(|change| change.now == *value)
        }
        !self.removed
            && self.start.or(self.end).is_none()
            && has(&self.style, &line.style)
            && has(&self.layer, &line.layer)
            && has(&self.actor, &line.actor)
            && has(&self.effect, &line.effect)
            && has(&self.margins, &margins(line))
            && self.comment.is_none_or(|comment| comment == line.comment)
            && has(&self.text, &line.text)
    }

    /// `made` with this change laid over it, also when it isn't made as it was. `None` when the change removes it.
    pub fn laid_over(&self, made: &GeneratedAssLine) -> Option<GeneratedAssLine> {
        if self.removed {
            return None;
        }
        let mut line = made.clone();
        line.start = moved(line.start, self.start);
        line.end = moved(line.end, self.end);
        if let Some(style) = &self.style {
            line.style.clone_from(&style.now);
        }
        if let Some(layer) = &self.layer {
            line.layer = layer.now;
        }
        if let Some(actor) = &self.actor {
            line.actor.clone_from(&actor.now);
        }
        if let Some(effect) = &self.effect {
            line.effect.clone_from(&effect.now);
        }
        if let Some(margins) = &self.margins {
            [line.margin_left, line.margin_right, line.margin_vertical] = margins.now;
        }
        if let Some(comment) = self.comment {
            line.comment = comment;
        }
        if let Some(text) = &self.text {
            line.text = merge_text(&text.was, &text.now, &made.text);
        }
        Some(line)
    }
}

/// A `[change id]` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeBlock {
    pub id: HssId,
    pub source: HssId,
    pub by: HssId,
    pub place: ChangePlace,
    pub change: LineChange,
    pub meta: BlockMeta,
}

/// Where a generated Line is in what its block makes from one source, by "Places" in `docs/formats/hss.md`.
/// It must not depend on the Lines of other sources or other blocks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MadePlace {
    by: HssId,
    node: Option<String>,
    parts: Vec<MadePart>,
    unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct MadePart {
    word: String,
    name: Option<String>,
    covers: Covers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum Covers {
    Nothing,
    Number(PlaceNumber),
    Stretch(PlaceNumber, PlaceNumber),
    /// The first and the last number.
    Run(PlaceNumber, PlaceNumber),
}

impl Covers {
    fn has(self, number: Option<PlaceNumber>) -> bool {
        match (self, number) {
            (Self::Nothing, None) => true,
            (Self::Number(own), Some(number)) => own == number,
            (Self::Stretch(from, to), Some(point)) => from <= point && point < to,
            (Self::Run(first, last), Some(number)) => first <= number && number <= last,
            _ => false,
        }
    }

    fn number(self) -> Option<PlaceNumber> {
        match self {
            Self::Nothing => None,
            Self::Number(number) | Self::Run(number, _) => Some(number),
            Self::Stretch(from, to) => {
                let middle = from.0 + (to.0 - from.0) / 2;
                let rounded = [10_000, 1000, 100, 10]
                    .into_iter()
                    .map(|step| PlaceNumber((middle + step / 2) / step * step));
                let mut inside = rounded.filter(|point| self.has(Some(*point)));
                Some(inside.next().unwrap_or(PlaceNumber(middle)))
            }
        }
    }
}

impl MadePlace {
    /// `by` is the block that makes the Line. This is enough when it makes only one from the source.
    pub const fn new(by: HssId) -> Self {
        Self {
            by,
            node: None,
            parts: Vec::new(),
            unit: None,
        }
    }

    /// The Emit node of a graph.
    #[must_use]
    pub fn node(self, node: impl Into<String>) -> Self {
        Self {
            node: Some(node.into()),
            ..self
        }
    }

    fn part(mut self, word: &str, name: Option<&str>, covers: Covers) -> Self {
        self.parts.push(MadePart {
            word: word.to_owned(),
            name: name.map(str::to_owned),
            covers,
        });
        self
    }

    /// A part without a number, such as `kanji`.
    #[must_use]
    pub fn word(self, word: &str) -> Self {
        self.part(word, None, Covers::Nothing)
    }

    /// Whether `other` is the same Line of a unit with the same text, whatever the number of that unit is.
    pub fn is_in_same_unit(&self, other: &Self) -> bool {
        (&self.by, &self.node, &self.unit) == (&other.by, &other.node, &other.unit)
            && self.parts_in_unit().eq(other.parts_in_unit())
    }

    /// Its parts, without the number of the first unit.
    fn parts_in_unit(&self) -> impl Iterator<Item = (&str, Option<&str>, Option<Covers>)> {
        let is_unit = |part: &MadePart| UNITS.contains(&part.word.as_str());
        let unit = self.parts.iter().position(is_unit);
        self.parts.iter().enumerate().map(move |(at, part)| {
            let covers = (Some(at) != unit).then_some(part.covers);
            (part.word.as_str(), part.name.as_deref(), covers)
        })
    }

    /// Whether `other` is this place, whatever the text of its unit is.
    pub fn is_at(&self, other: &Self) -> bool {
        (&self.by, &self.node, &self.parts) == (&other.by, &other.node, &other.parts)
    }

    pub fn has_word(&self, word: &str) -> bool {
        let covers_nothing = |part: &&MadePart| part.covers == Covers::Nothing;
        let mut words = self.parts.iter().filter(covers_nothing);
        words.any(|part| part.word == word)
    }

    /// A part with its number, counted from 1.
    #[must_use]
    pub fn number(self, word: &str, number: usize) -> Self {
        self.part(word, None, Covers::Number(PlaceNumber::whole(number)))
    }

    /// As [`number`](Self::number), for a loop with a name or a graph's node.
    #[must_use]
    pub fn named(self, word: &str, name: &str, number: usize) -> Self {
        let covers = Covers::Number(PlaceNumber::whole(number));
        self.part(word, Some(name), covers)
    }

    /// The Line covers the points from `from` up to `to`, in millionths: `along` a gradient, or the `time` in seconds
    /// from the source's start.
    #[must_use]
    pub fn stretch(self, word: &str, from: i64, to: i64) -> Self {
        let covers = Covers::Stretch(PlaceNumber(from), PlaceNumber(to));
        self.part(word, None, covers)
    }

    /// As [`number`](Self::number), for one Line that stands for all from `first` to `last`.
    #[must_use]
    pub fn run(self, word: &str, first: usize, last: usize) -> Self {
        let (first, last) = (PlaceNumber::whole(first), PlaceNumber::whole(last));
        self.part(word, None, Covers::Run(first, last))
    }

    /// The text of the first unit.
    #[must_use]
    pub fn unit(self, text: impl Into<String>) -> Self {
        Self {
            unit: Some(text.into()),
            ..self
        }
    }
}

/// Each Line's number among those with the same place, from 1.
fn numbers_at_place(made: &[GeneratedAssLine]) -> Vec<usize> {
    let mut seen: HashMap<&MadePlace, usize> = HashMap::new();
    made.iter()
        .map(|line| {
            let Some(place) = &line.place else {
                return 0;
            };
            let nth = seen.entry(place).or_default();
            *nth += 1;
            *nth
        })
        .collect()
}

/// The place of `made[at]`, for a new change to it. `None` when its maker gave it none: it can only be baked.
pub fn change_place(
    made: &[GeneratedAssLine],
    at: usize,
    source: SourceTimes,
) -> Option<(HssId, ChangePlace)> {
    let place = made.get(at)?.place.as_ref()?;
    let same = |line: &&GeneratedAssLine| line.place.as_ref() == Some(place);
    let nth = made[..=at].iter().filter(same).count();
    let mut parts: Vec<PlacePart> = place
        .parts
        .iter()
        .map(|part| PlacePart {
            word: part.word.clone(),
            name: part.name.clone(),
            number: part.covers.number(),
        })
        .collect();
    if nth > 1 {
        parts.push(PlacePart {
            word: NTH.to_owned(),
            name: None,
            number: Some(PlaceNumber::whole(nth)),
        });
    }
    let has_time = parts.iter().any(|part| part.word == TIME);
    let sought = ChangePlace {
        node: place.node.clone(),
        parts,
        unit: place.unit.clone(),
        source_times: has_time.then_some(source),
    };
    Some((place.by.clone(), sought))
}

fn milliseconds(time: DocumentTime) -> i64 {
    (time.microseconds() + 500).div_euclid(1000)
}

/// `point`, counted from the start the source had, as counted from the start it has now.
fn point_now(
    point: PlaceNumber,
    was: Option<SourceTimes>,
    now: SourceTimes,
) -> Option<PlaceNumber> {
    let Some(was) = was else {
        return Some(point);
    };
    let by_start = milliseconds(now.start) - milliseconds(was.start);
    let by_end = milliseconds(now.end) - milliseconds(was.end);
    if by_start == by_end || by_start == 0 {
        Some(point)
    } else if by_end == 0 {
        Some(PlaceNumber(point.0 - by_start * 1000)).filter(|point| point.0 >= 0)
    } else {
        None
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Same,
    /// How far away its unit is, and the unit's number.
    Near(u64, i64),
}

/// A change's place as it is looked for in the Lines made now.
struct Sought<'a> {
    change: &'a ChangeBlock,
    parts: Vec<PlacePart>,
    nth: usize,
}

impl<'a> Sought<'a> {
    fn of(change: &'a ChangeBlock, source: SourceTimes) -> Option<Self> {
        let mut parts = change.place.parts.clone();
        let nth = match parts.pop_if(|part| part.word == NTH) {
            Some(part) => usize::try_from(part.number?.0 / 1_000_000).ok()?,
            None => 1,
        };
        for part in parts.iter_mut().filter(|part| part.word == TIME) {
            let point = part.number?;
            part.number = Some(point_now(point, change.place.source_times, source)?);
        }
        Some(Self { change, parts, nth })
    }

    fn fit(&self, made: &GeneratedAssLine, nth: usize) -> Option<Fit> {
        let place = made.place.as_ref()?;
        let sought = &self.change.place;
        let is_it = place.by == self.change.by
            && place.node == sought.node
            && place.parts.len() == self.parts.len()
            && nth == self.nth;
        if !is_it {
            return None;
        }
        let first_unit = self.parts.iter().position(PlacePart::is_unit);
        let mut fit = Fit::Same;
        for (at, (part, own)) in self.parts.iter().zip(&place.parts).enumerate() {
            if part.word != own.word || part.name != own.name {
                return None;
            }
            let has = own.covers.has(part.number);
            if Some(at) != first_unit {
                if !has {
                    return None;
                }
                let is_first = own.covers.number() == part.number;
                if matches!(own.covers, Covers::Stretch(..) | Covers::Run(..)) && !is_first {
                    fit = fit.max(Fit::Near(0, 0));
                }
                continue;
            }
            if place.unit != sought.unit || (!has && sought.unit.is_none()) {
                return None;
            }
            if !has {
                let (own, sought) = (own.covers.number()?, part.number?);
                fit = fit.max(Fit::Near(own.0.abs_diff(sought.0), own.0));
            }
        }
        Some(fit)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaidLine {
    pub line: GeneratedAssLine,
    /// Its number among the made Lines, from 0.
    pub made: usize,
    pub change: Option<HssId>,
}

/// Generated Lines with their changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Laid {
    pub lines: Vec<LaidLine>,
    /// The made Lines that a change removes, by number, with the change.
    pub removed: Vec<(usize, HssId)>,
    /// The changes that found no Line. They stay in the file, and the user is told.
    pub without_line: Vec<HssId>,
}

/// Lays `changes`, those of one source in file order, over the Lines `made` from it by every block.
pub fn lay_changes<'a>(
    made: &[GeneratedAssLine],
    source: SourceTimes,
    changes: impl IntoIterator<Item = &'a ChangeBlock>,
) -> Laid {
    let changes: Vec<&'a ChangeBlock> = changes.into_iter().collect();
    let mut change_of: HashMap<usize, &ChangeBlock> = HashMap::new();
    let mut placed: HashSet<&HssId> = HashSet::new();
    if !changes.is_empty() {
        let numbers = numbers_at_place(made);
        let best_line = |change: &'a ChangeBlock| {
            let sought = Sought::of(change, source)?;
            let lines = made.iter().zip(&numbers).enumerate();
            let fits = lines.filter_map(|(at, (line, &nth))| Some((sought.fit(line, nth)?, at)));
            fits.min().map(|(fit, at)| (change, fit, at))
        };
        let (same, near): (Vec<_>, Vec<_>) = changes
            .iter()
            .filter_map(|change| best_line(change))
            .partition(|(_, fit, _)| *fit == Fit::Same);
        for (change, _, at) in same.into_iter().chain(near) {
            if let Entry::Vacant(line) = change_of.entry(at) {
                line.insert(change);
                placed.insert(&change.id);
            }
        }
    }

    let mut laid = Laid::default();
    for (at, line) in made.iter().enumerate() {
        let change = change_of.get(&at);
        let shown = match change {
            Some(change) => change.change.laid_over(line),
            None => Some(line.clone()),
        };
        match (shown, change) {
            (Some(line), change) => laid.lines.push(LaidLine {
                line,
                made: at,
                change: change.map(|change| change.id.clone()),
            }),
            (None, Some(change)) => laid.removed.push((at, change.id.clone())),
            (None, None) => {}
        }
    }
    laid.without_line = changes
        .iter()
        .filter(|change| !placed.contains(&change.id))
        .map(|change| change.id.clone())
        .collect();
    laid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> HssId {
        HssId::parse(text).expect("an id")
    }

    fn times(start: i64, end: i64) -> SourceTimes {
        let at = |ms: i64| DocumentTime::from_microseconds(ms * 1000);
        SourceTimes {
            start: at(start),
            end: at(end),
        }
    }

    fn made(text: &str, place: MadePlace) -> GeneratedAssLine {
        GeneratedAssLine {
            comment: false,
            layer: 0,
            start: DocumentTime::from_microseconds(0),
            end: DocumentTime::from_microseconds(0),
            style: "Romaji".to_owned(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: "fx".to_owned(),
            text: text.to_owned(),
            extradata: Vec::new(),
            place: Some(place),
        }
    }

    fn syllables(texts: &[&str]) -> Vec<GeneratedAssLine> {
        let place = |at| MadePlace::new(id("t5k2m7qa")).number("syl", at + 1);
        let lines = texts.iter().enumerate();
        lines
            .map(|(at, text)| made(text, place(at).unit(*text)))
            .collect()
    }

    /// A change to `made[at]` that puts `!` after its text.
    fn mark(made: &[GeneratedAssLine], at: usize, source: SourceTimes, own: &str) -> ChangeBlock {
        let (by, place) = change_place(made, at, source).expect("a place");
        let mut edited = made[at].clone();
        edited.text.push('!');
        ChangeBlock {
            id: id(own),
            source: id("r6m2q4za"),
            by,
            place,
            change: LineChange::between(&made[at], &edited),
            meta: BlockMeta::default(),
        }
    }

    fn texts(laid: &Laid) -> Vec<&str> {
        laid.lines.iter().map(|laid| &*laid.line.text).collect()
    }

    #[test]
    fn a_change_follows_its_syllable_and_is_told_when_it_is_gone() {
        let source = times(0, 1000);
        let before = syllables(&["ki", "la", "la", "no"]);
        let second_la = mark(&before, 2, source, "c3p6m2qa");
        let no = mark(&before, 3, source, "c3p6m2qb");
        let changes = [&second_la, &no];
        let lay = |now: &[&str]| lay_changes(&syllables(now), source, changes);

        assert_eq!(
            texts(&lay(&["ki", "la", "la", "no"])),
            ["ki", "la", "la!", "no!"]
        );
        assert_eq!(
            texts(&lay(&["ki", "la", "ta", "la", "no"])),
            ["ki", "la!", "ta", "la", "no!"]
        );
        let without = lay(&["ki", "ta", "mo", "no"]);
        assert_eq!(
            texts(&without),
            ["ki", "ta", "mo", "no!"],
            "never on another syllable"
        );
        assert_eq!(without.without_line, std::slice::from_ref(&second_la.id));

        let twin = ChangeBlock {
            id: id("c3p6m2qc"),
            ..second_la.clone()
        };
        let laid = lay_changes(&before, source, [&second_la, &twin]);
        assert_eq!(
            texts(&laid),
            ["ki", "la", "la!", "no"],
            "not on the other la"
        );
        assert_eq!(laid.without_line, [twin.id]);
    }

    #[test]
    fn a_place_follows_the_edits_of_its_syllable() {
        let units = |texts: &str| -> Vec<String> { texts.split(' ').map(str::to_owned).collect() };
        let before = units("ki la la no");
        for (at, after, now) in [
            (2, "ki la ra la no", Some((4, "la"))),
            (2, "ki la lu no", Some((3, "lu"))),
            (3, "la no", Some((2, "no"))),
            (0, "k i la la no", Some((1, "k"))),
            (3, "ki la lano", Some((3, "lano"))),
            (2, "la ki no", Some((1, "la"))),
            (0, "mo na ri la la no", None),
        ] {
            let lines = syllables(&["ki", "la", "la", "no"]);
            let (_, mut place) = change_place(&lines, at, times(0, 1000)).expect("a place");
            let was = place.clone();
            place.follow_units(&before, &units(after));
            let expected = now.map_or(was, |(number, text)| {
                let line = MadePlace::new(id("t5k2m7qa"))
                    .number("syl", number)
                    .unit(text);
                let (_, place) =
                    change_place(&[made("", line)], 0, times(0, 1000)).expect("a place");
                place
            });
            assert_eq!(place, expected, "{after}");
        }
    }

    #[test]
    fn a_point_stays_in_the_picture_when_strips_or_the_sources_times_change() {
        let source = times(60_000, 60_400);
        let strips = |count: i64| -> Vec<_> {
            let edge = |at: i64| at * 1_000_000 / count;
            let place =
                |at| MadePlace::new(id("f4m2c7qa")).stretch("along", edge(at), edge(at + 1));
            (0..count)
                .map(|at| made(&at.to_string(), place(at)))
                .collect()
        };
        let change = mark(&strips(8), 5, source, "c3p6m2qa");
        let laid = lay_changes(&strips(4), source, [&change]);
        assert_eq!(texts(&laid), ["0", "1", "5!", "3"]);

        let frames = |from: i64, to: i64, start: i64| -> Vec<_> {
            let at = |frame: i64| (frame * 100 - start) * 1000;
            let place =
                |frame| MadePlace::new(id("f4m2c7qa")).stretch("time", at(frame), at(frame + 1));
            (from..to)
                .map(|frame| made(&frame.to_string(), place(frame)))
                .collect()
        };
        let runs = |edges: &[usize]| -> Vec<_> {
            let place =
                |edge: &[usize]| MadePlace::new(id("m4m2c7qa")).run("frame", edge[0], edge[1] - 1);
            let lines = edges
                .windows(2)
                .map(|edge| made(&edge[0].to_string(), place(edge)));
            lines.collect()
        };
        let still = mark(&runs(&[1, 4, 6]), 0, source, "c3p6m2qa");
        let third = mark(&runs(&[1, 2, 3, 4]), 2, source, "c3p6m2qb");
        let laid = lay_changes(&runs(&[1, 2, 4, 6]), source, [&still, &third]);
        assert_eq!(
            texts(&laid),
            ["1!", "3!", "4"],
            "the Line that covers the frame"
        );

        let change = mark(&frames(600, 604, 60_000), 2, source, "c3p6m2qa");
        let shown = |from: i64, to: i64| {
            let (start, end) = (from * 100, to * 100);
            let laid = lay_changes(&frames(from, to, start), times(start, end), [&change]);
            let marked = laid.lines.iter().position(|laid| laid.change.is_some());
            marked.map(|at| from + at as i64)
        };
        assert_eq!(shown(601, 604), Some(602), "its start was trimmed");
        assert_eq!(shown(600, 603), Some(602), "its end was trimmed");
        assert_eq!(shown(700, 704), Some(702), "it moved");
        assert_eq!(shown(603, 604), None, "the moment was trimmed away");
        assert_eq!(shown(610, 617), None, "nobody can tell");
    }
}
