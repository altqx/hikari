use crate::karaoke::read_karaoke_text;
use crate::model::KaraokeSyllable;
use crate::{HssId, KaraokeBlock};
use hikari_subtitle::DocumentTime;

const SEPARATORS: [char; 2] = ['|', '｜'];
const MARKS: [char; 5] = ['|', '｜', '_', '[', ']'];
/// Above this many pairs of characters only the separators are compared.
const MAX_COMPARED: usize = 1_000_000;
const SEPARATOR_WEIGHT: u32 = 2;

/// The text of a Line with `\k` tags, and its times.
#[derive(Debug, Clone, Copy)]
pub struct TimedKaraoke<'a> {
    pub text: &'a str,
    pub start: DocumentTime,
    pub end: DocumentTime,
}

/// The main Line of a karaoke block as syllable text, such as `明日[あした]|ま|た_`: `|` between syllables, `_` for a word
/// break, a reading in brackets. A backslash before `_`, `[` or `]` makes it text, and before `|` too in a reading;
/// elsewhere the format would take a `|` for the start of the reading, so there it always separates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyllableText {
    text: String,
    karaoke: String,
    drawn: String,
    /// UTF-16 offsets that are the same place in `text` and in `karaoke`.
    places: Vec<(usize, usize)>,
    cuts: Vec<(usize, SyllableCut)>,
}

/// The place between two syllables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyllableCut {
    /// The UTF-16 offset in [`SyllableText::karaoke`], before the tag of the second one.
    pub at: usize,
    /// When the second one starts, from the start of the Line.
    pub offset_cs: u64,
}

impl SyllableText {
    pub fn of(line: TimedKaraoke) -> Self {
        let block = block_of(line);
        let mut text = String::new();
        for (i, syllable) in block.syllables.iter().enumerate() {
            let has_next = i + 1 < block.syllables.len();
            let reading = syllable.reading();
            let marks_follow = has_next || syllable.word_break_after;
            push_escaped(
                &mut text,
                syllable.base(),
                marks_follow || reading.is_some(),
            );
            if let Some(reading) = reading {
                text.push('[');
                push_escaped(&mut text, reading, true);
                text.push(']');
            }
            if syllable.word_break_after {
                text.push('_');
            }
            if has_next {
                text.push('|');
            }
        }
        Self::joined(text, &block)
    }

    /// `text`, typed in place of the syllable text of `was`, for a Line from `start` to `end`. Each syllable of `was`
    /// that is still there keeps its time; a new one shares the time of the one it was split from by text length.
    /// The karaoke text of a whole ASS Line, as it is pasted, brings its own times.
    pub fn typed(text: &str, was: TimedKaraoke, start: DocumentTime, end: DocumentTime) -> Self {
        let pasted = read_karaoke_text(text);
        if !pasted.tags.is_empty() {
            let is_line = pasted
                .pieces
                .iter()
                .all(|piece| piece.duration.is_some() && piece.text.matches('|').count() <= 1);
            if is_line {
                return Self::of(TimedKaraoke { text, start, end });
            }
            let untimed: String = pasted.pieces.into_iter().map(|it| it.text).collect();
            return Self::typed(&untimed, was, start, end);
        }
        let mut block = block_of(was);
        let typed = read(text);
        let mut kept = kept_syllables(
            block.syllables.iter().map(KaraokeSyllable::base),
            typed.iter().map(|syllable| syllable.base.text.as_str()),
        );
        let total = block.duration_cs();
        for (kept, typed) in kept.iter_mut().zip(&typed).skip(1) {
            let had_no_time = kept.is_some_and(|at| is_untimed(&block.syllables, at, total));
            if had_no_time && !typed.base.text.is_empty() {
                *kept = None;
            }
        }
        block.syllables = retimed(&block.syllables, &typed, &kept, total);
        block.start = start;
        block.end = end;
        Self::joined(text.to_owned(), &block)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The Line's text with `\k` tags.
    pub fn karaoke(&self) -> &str {
        &self.karaoke
    }

    /// The Line's text as the picture shows it, with `\k` tags and without readings.
    pub fn drawn(&self) -> &str {
        &self.drawn
    }

    /// Where the UTF-16 offset `at` of the syllable text is in [`Self::karaoke`].
    pub fn to_karaoke(&self, at: usize) -> usize {
        let next = self.places.partition_point(|place| place.0 < at);
        let place = self.places.get(next).or(self.places.last());
        place.map_or(0, |place| place.1)
    }

    /// Where the UTF-16 offset `at` of [`Self::karaoke`] is in the syllable text.
    pub fn from_karaoke(&self, at: usize) -> usize {
        let next = self.places.partition_point(|place| place.1 < at);
        let place = self.places.get(next).or(self.places.last());
        place.map_or(0, |place| place.0)
    }

    /// The cut between two syllables when the UTF-16 offset `at` of the syllable text is beside their separator.
    pub fn cut_at(&self, at: usize) -> Option<SyllableCut> {
        let found = self
            .cuts
            .iter()
            .find(|(start, _)| at == *start || at + 1 == *start);
        found.map(|(_, cut)| *cut)
    }

    fn joined(text: String, block: &KaraokeBlock) -> Self {
        let karaoke = block.source_text();
        let (places, cuts) = places(&read(&text), block, &karaoke);
        Self {
            text,
            karaoke,
            drawn: block.rendered_text(),
            places,
            cuts,
        }
    }
}

fn block_of(line: TimedKaraoke) -> KaraokeBlock {
    let unused = HssId::parse("aaaaaaaa").expect("a valid id");
    KaraokeBlock::from_source_text(unused, line.start, line.end, line.text)
}

/// The end of the override block that starts `text`, if one does.
fn override_block(text: &str) -> Option<usize> {
    text.starts_with('{')
        .then(|| text.find('}').map(|end| end + 1))
        .flatten()
}

fn push_escaped(out: &mut String, text: &str, mark_follows: bool) {
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if let Some(end) = override_block(rest) {
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let after = rest.trim_start_matches('\\');
        let backslashes = &rest[..rest.len() - after.len()];
        let next = after.chars().next();
        if !backslashes.is_empty() {
            let before_mark = next.map_or(mark_follows, |next| MARKS.contains(&next));
            out.push_str(backslashes);
            if before_mark {
                out.push_str(backslashes);
            }
            rest = after;
            continue;
        }
        if MARKS.contains(&first) {
            out.push('\\');
        }
        out.push(first);
        rest = &rest[first.len_utf8()..];
    }
}

/// Characters with the UTF-16 offsets of their start in the syllable text, and of the end of the last one.
#[derive(Debug, Default)]
struct Placed {
    text: String,
    starts: Vec<usize>,
    end: usize,
}

impl Placed {
    fn push(&mut self, token: &Token) {
        self.text.push(token.shown);
        self.starts.push(token.start);
        self.end = token.end;
    }
}

#[derive(Debug, Default)]
struct TypedSyllable {
    start: usize,
    base: Placed,
    word_break: bool,
    reading: Option<Placed>,
}

struct Token {
    shown: char,
    is_mark: bool,
    start: usize,
    end: usize,
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(text.len());
    let mut at = 0;
    let mut push = |shown: char, is_mark: bool, units: usize| {
        out.push(Token {
            shown,
            is_mark,
            start: at,
            end: at + units,
        });
        at += units;
    };
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        if let Some(end) = override_block(rest) {
            for c in rest[..end].chars() {
                push(c, false, c.len_utf16());
            }
            rest = &rest[end..];
            continue;
        }
        let after = rest.trim_start_matches('\\');
        let backslashes = rest.len() - after.len();
        let mark = after.chars().next().filter(|c| MARKS.contains(c));
        rest = after;
        match mark {
            Some(mark) => {
                for _ in 0..backslashes / 2 {
                    push('\\', false, 2);
                }
                let is_escaped = backslashes % 2 == 1;
                push(mark, !is_escaped, 1 + usize::from(is_escaped));
                rest = &rest[mark.len_utf8()..];
            }
            None if backslashes > 0 => {
                for _ in 0..backslashes {
                    push('\\', false, 1);
                }
            }
            None => {
                push(first, false, first.len_utf16());
                rest = &rest[first.len_utf8()..];
            }
        }
    }
    out
}

fn read(text: &str) -> Vec<TypedSyllable> {
    let tokens = tokens(text);
    let mut out = vec![TypedSyllable::default()];
    let mut i = 0;
    while let Some(token) = tokens.get(i) {
        let syllable = out.last_mut().expect("starts with one");
        let mark = token.is_mark.then_some(token.shown);
        let is_escaped_separator =
            SEPARATORS.contains(&token.shown) && token.end - token.start == 2;
        let reading_end = (mark == Some('['))
            .then(|| reading_end(&tokens[i..]))
            .flatten();
        if let Some(end) = reading_end {
            let reading = syllable.reading.get_or_insert_default();
            tokens[i + 1..i + end]
                .iter()
                .for_each(|token| reading.push(token));
            reading.end = tokens[i + end].start;
            i += end;
        } else if is_escaped_separator || mark.is_some_and(|mark| SEPARATORS.contains(&mark)) {
            if is_escaped_separator {
                syllable.base.push(&Token {
                    shown: '\\',
                    end: token.end - 1,
                    ..*token
                });
            }
            let mut next = TypedSyllable {
                start: token.end,
                ..TypedSyllable::default()
            };
            next.base.end = token.end;
            out.push(next);
        } else if mark == Some('_') {
            syllable.base.push(&Token {
                shown: ' ',
                ..*token
            });
        } else {
            syllable.base.push(token);
        }
        i += 1;
    }
    for syllable in &mut out {
        let base = &mut syllable.base;
        let sung = base.text.trim_end_matches(' ').len();
        if sung < base.text.len() {
            syllable.word_break = true;
            base.text.truncate(sung);
            let count = base.text.chars().count();
            base.end = base.starts[count];
            base.starts.truncate(count);
        }
    }
    out
}

/// Where the reading that the bracket at the start of `tokens` opens is closed, if it is.
fn reading_end(tokens: &[Token]) -> Option<usize> {
    let end = tokens
        .iter()
        .position(|token| token.is_mark && matches!(token.shown, ']' | '|' | '｜'))?;
    (tokens[end].shown == ']').then_some(end)
}

/// For each new syllable the old one that starts at the same separator, if one does.
fn kept_syllables<'a>(
    old: impl Iterator<Item = &'a str>,
    new: impl Iterator<Item = &'a str>,
) -> Vec<Option<usize>> {
    let joined = |syllables: &mut dyn Iterator<Item = &'a str>| -> Vec<Option<char>> {
        let mut out = Vec::new();
        for (i, syllable) in syllables.enumerate() {
            out.extend((i > 0).then_some(None));
            out.extend(syllable.chars().map(Some));
        }
        out
    };
    let old = joined(&mut { old });
    let new = joined(&mut { new });
    let is_same = |(a, b): &(&Option<char>, &Option<char>)| a == b;
    let ends = old.iter().rev().zip(new.iter().rev());
    let after = ends.take_while(is_same).count();
    let (old_end, new_end) = (old.len() - after, new.len() - after);
    let starts = old[..old_end].iter().zip(&new[..new_end]);
    let before = starts.take_while(is_same).count();
    let between = common(&old[before..old_end], &new[before..new_end]);
    let pairs = (0..before)
        .map(|i| (i, i))
        .chain(between.into_iter().map(|(a, b)| (before + a, before + b)))
        .chain((0..after).map(|i| (old_end + i, new_end + i)));

    let separators =
        |text: &[Option<char>], until: usize| text[..=until].iter().filter(|c| c.is_none()).count();
    let count = new.iter().filter(|c| c.is_none()).count() + 1;
    let mut kept = vec![None; count];
    kept[0] = Some(0);
    for (a, b) in pairs.filter(|&(a, _)| old[a].is_none()) {
        kept[separators(&new, b)] = Some(separators(&old, a));
    }
    kept
}

/// The longest common subsequence of `old` and `new` as pairs of indices; a separator counts more than a character.
fn common(old: &[Option<char>], new: &[Option<char>]) -> Vec<(usize, usize)> {
    if old.len() * new.len() > MAX_COMPARED {
        let separators = |text: &[Option<char>]| -> Vec<usize> {
            (0..text.len()).filter(|&i| text[i].is_none()).collect()
        };
        return separators(old).into_iter().zip(separators(new)).collect();
    }
    let width = new.len() + 1;
    let mut best = vec![0u32; (old.len() + 1) * width];
    let weight = |c: &Option<char>| c.map_or(SEPARATOR_WEIGHT, |_| 1);
    for (a, c) in old.iter().enumerate() {
        for (b, d) in new.iter().enumerate() {
            let skipped = best[a * width + b + 1].max(best[(a + 1) * width + b]);
            let paired = if c == d {
                best[a * width + b] + weight(c)
            } else {
                0
            };
            best[(a + 1) * width + b + 1] = skipped.max(paired);
        }
    }
    let mut out = Vec::new();
    let (mut a, mut b) = (old.len(), new.len());
    while a > 0 && b > 0 {
        let here = best[a * width + b];
        let is_pair =
            old[a - 1] == new[b - 1] && here == best[(a - 1) * width + b - 1] + weight(&old[a - 1]);
        if is_pair {
            out.push((a - 1, b - 1));
            (a, b) = (a - 1, b - 1);
        } else if here == best[(a - 1) * width + b] {
            a -= 1;
        } else {
            b -= 1;
        }
    }
    out.reverse();
    out
}

/// Whether the syllable `at` is an empty one that a separator typed at the end of another left.
fn is_untimed(syllables: &[KaraokeSyllable], at: usize, total_cs: u64) -> bool {
    let end = syllables
        .get(at + 1)
        .map_or(total_cs, |next| next.offset_cs);
    syllables
        .get(at)
        .is_some_and(|it| it.text.is_empty() && it.highlights.is_empty() && it.offset_cs == end)
}

fn retimed(
    old: &[KaraokeSyllable],
    typed: &[TypedSyllable],
    kept: &[Option<usize>],
    total_cs: u64,
) -> Vec<KaraokeSyllable> {
    let start_of = |i: usize| old.get(i).map_or(total_cs, |syllable| syllable.offset_cs);
    let mut out: Vec<KaraokeSyllable> = Vec::with_capacity(typed.len());
    let mut fx_of_joined = None;
    let mut first = 0;
    while first < typed.len() {
        let end = (first + 1..typed.len())
            .find(|&i| kept[i].is_some())
            .unwrap_or(typed.len());
        let was = kept[first].unwrap_or(0);
        let was_end = kept.get(end).copied().flatten().unwrap_or(old.len());
        let start = start_of(was);
        let span = start_of(was_end).saturating_sub(start);
        let lengths: Vec<u64> = typed[first..end]
            .iter()
            .map(|syllable| sung_chars(&syllable.base.text))
            .collect();
        let (length, count) = (lengths.iter().sum::<u64>(), lengths.len() as u64);
        let mut before = 0;
        for (i, typed) in typed[first..end].iter().enumerate() {
            let by_length = (span * before + length / 2).checked_div(length);
            let share = by_length.unwrap_or(span * i as u64 / count);
            before += lengths[i];
            let mut syllable = KaraokeSyllable::new(start + share, typed.base.text.as_str());
            syllable.set_reading(typed.reading.as_ref().map(|reading| reading.text.as_str()));
            syllable.word_break_after = typed.word_break;
            out.push(syllable);
        }
        let split = &mut out[first..];
        split[0].fx = old
            .get(was)
            .and_then(|old| old.fx.clone())
            .or(fx_of_joined.take());
        for joined in old.get(was..was_end).into_iter().flatten() {
            for highlight in &joined.highlights {
                let at = split.partition_point(|new| new.offset_cs <= highlight.offset_cs);
                split[at.max(1) - 1].highlights.push(highlight.clone());
            }
        }
        let joined = old.get(was + 1..was_end).into_iter().flatten();
        fx_of_joined = joined.rev().find_map(|joined| joined.fx.clone());
        first = end;
    }
    out
}

/// How many characters `text` has outside override blocks.
fn sung_chars(text: &str) -> u64 {
    let mut count = 0;
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let block = override_block(rest);
        count += u64::from(block.is_none());
        rest = &rest[block.unwrap_or(first.len_utf8())..];
    }
    count
}

type Cuts = Vec<(usize, SyllableCut)>;

fn places(
    typed: &[TypedSyllable],
    block: &KaraokeBlock,
    karaoke: &str,
) -> (Vec<(usize, usize)>, Cuts) {
    struct Walk<'a> {
        rest: &'a str,
        at: usize,
        places: Vec<(usize, usize)>,
    }
    impl Walk<'_> {
        fn skip(&mut self, text: &str) {
            if let Some(rest) = self.rest.strip_prefix(text) {
                self.at += text.encode_utf16().count();
                self.rest = rest;
            }
        }
        fn skip_tag(&mut self) {
            let rest = self.rest;
            self.skip(&rest[..override_block(rest).unwrap_or(0)]);
        }
        fn pair(&mut self, typed: &Placed) {
            for (c, &start) in typed.text.chars().zip(&typed.starts) {
                self.places.push((start, self.at));
                self.skip(c.encode_utf8(&mut [0; 4]));
            }
            self.places.push((typed.end, self.at));
        }
    }
    let mut walk = Walk {
        rest: karaoke,
        at: 0,
        places: Vec::new(),
    };
    if block.syllables.first().is_some_and(|it| it.offset_cs > 0) {
        walk.skip_tag();
    }
    let mut cuts = Cuts::new();
    for (i, (typed, syllable)) in typed.iter().zip(&block.syllables).enumerate() {
        if i > 0 {
            let cut = SyllableCut {
                at: walk.at,
                offset_cs: syllable.offset_cs,
            };
            cuts.push((typed.start, cut));
        }
        walk.skip_tag();
        walk.pair(&typed.base);
        if typed.word_break {
            walk.skip(" ");
        }
        if let Some(reading) = &typed.reading {
            walk.skip("|");
            walk.pair(reading);
        }
        for highlight in &syllable.highlights {
            walk.skip_tag();
            walk.skip("#");
            if let Some(reading) = &highlight.reading {
                walk.skip("|");
                walk.skip(reading);
            }
        }
    }
    let mut last = (0, 0);
    walk.places.retain(|&place| {
        let follows = place.0 >= last.0 && place.1 >= last.1;
        if follows {
            last = place;
        }
        follows
    });
    (walk.places, cuts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> TimedKaraoke<'_> {
        TimedKaraoke {
            text,
            start: DocumentTime::from_microseconds(1_000_000),
            end: DocumentTime::from_microseconds(3_000_000),
        }
    }

    fn typed(was: &str, text: &str) -> String {
        let was = line(was);
        SyllableText::typed(text, was, was.start, was.end)
            .karaoke()
            .to_owned()
    }

    #[test]
    fn a_line_shows_as_syllable_text_and_the_same_text_typed_changes_nothing() {
        let cases = [
            (
                "{\\k80}明日|あした{\\k40}ま{\\k80}た ",
                "明日[あした]|ま|た_",
            ),
            (
                "{\\kf20}{\\kf30\\-paint}a |あ{\\kf50}#|し{\\kf100}{\\c&HFF_|&}t\\Na",
                "a[あ]_|{\\c&HFF_|&}t\\Na",
            ),
            (
                "{\\k50}a_b\\{\\k50}[c]\\_{\\k60}d|]|{\\k40}",
                "a\\_b\\\\|\\[c\\]\\\\\\_|d[\\]\\|]|",
            ),
        ];
        for (karaoke, text) in cases {
            let shown = SyllableText::of(line(karaoke));
            assert_eq!(shown.text(), text);
            assert_eq!(shown.karaoke(), karaoke);
            assert_eq!(typed(karaoke, text), karaoke);
        }
    }

    #[test]
    fn typing_keeps_the_time_of_every_syllable_it_leaves() {
        let was = "{\\k40}kimi{\\k20\\-x}no{\\k60}na{\\k20}#{\\k60}wa";
        for (text, expected) in [
            (
                "kimi|na|nya|wa",
                "{\\k40}kimi{\\k20\\-x}na{\\k60}nya{\\k20}#{\\k60}wa",
            ),
            (
                "ki|mi|no|na|w|a",
                "{\\k20}ki{\\k20}mi{\\k20\\-x}no{\\k60}na{\\k20}#{\\k30}w{\\k30}a",
            ),
            (
                "kimino|na_|wa",
                "{\\k60}kimino{\\k60\\-x}na {\\k20}#{\\k60}wa",
            ),
            (
                "kimi|ga|no|na|wa",
                "{\\k27}kimi{\\k13}ga{\\k20\\-x}no{\\k60}na{\\k20}#{\\k60}wa",
            ),
            ("wa", "{\\k120}wa{\\k80}#"),
        ] {
            let now = typed(was, text);
            assert_eq!(now, expected, "{text}");
        }
        assert_eq!(
            typed("{\\k40}kimi{\\k0}{\\k160}wa", "kimi|no|wa"),
            "{\\k27}kimi{\\k13}no{\\k160}wa",
            "a syllable that was applied before it had text"
        );
        assert_eq!(
            typed(was, "kimi|no[の|na|wa"),
            typed(was, "kimi|no\\[の|na|wa")
        );
    }

    #[test]
    fn pasted_karaoke_tags_give_syllables() {
        let was = "{\\k80}ki{\\k120}ra";
        let pasted = "{\\k50}ka{\\k150}ri|り";
        assert_eq!(typed(was, pasted), pasted);
        let between = "ki|{\\k5}no{\\k5}na|ra";
        assert_eq!(typed(was, between), typed(was, "ki|nona|ra"));
    }

    #[test]
    fn a_bar_outside_a_reading_always_separates() {
        let was = "{\\k80}a{\\k120}b";
        for (text, sung) in [
            ("a\\|xyz|漢", ["a\\", "xyz", "漢"].as_slice()),
            ("a\\|bc[んん]", &["a\\", "bc|んん"]),
            ("a\\_漢|\\[漢\\]漢", &["a_漢", "[漢]漢"]),
            ("a｜漢[x\\|\\｜漢]", &["a", "漢|x|｜漢"]),
        ] {
            let line = line(was);
            let now = SyllableText::typed(text, line, line.start, line.end);
            let block = block_of(TimedKaraoke {
                text: now.karaoke(),
                ..line
            });
            let found: Vec<&str> = block.syllables.iter().map(|it| it.text.as_str()).collect();
            assert_eq!(found, sung, "{text}");
        }
    }

    #[test]
    fn any_typed_text_keeps_its_characters_and_its_places() {
        const TYPED: [char; 14] = [
            'a', 'k', '漢', '𠮷', 'é', '|', '｜', '_', '[', ']', '\\', '{', '}', '#',
        ];
        let mut seed = 1u32;
        let mut next = |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize % below
        };
        let mut was = "{\\k80}a漢{\\k40}#|x{\\k80}b ".to_owned();
        for _ in 0..20_000 {
            let text: String = (0..next(14)).map(|_| TYPED[next(TYPED.len())]).collect();
            let line = line(&was);
            let now = SyllableText::typed(&text, line, line.start, line.end);
            let karaoke: Vec<u16> = now.karaoke().encode_utf16().collect();
            for at in 0..=text.encode_utf16().count() + 1 {
                let there = now.to_karaoke(at);
                assert!(String::from_utf16(&karaoke[..there]).is_ok(), "{text} {at}");
            }
            let units: Vec<u16> = text.encode_utf16().collect();
            for at in 0..=karaoke.len() + 1 {
                let here = now.from_karaoke(at);
                assert!(String::from_utf16(&units[..here]).is_ok(), "{text} {at}");
            }
            for c in ['a', '漢', '𠮷', 'é', '#', '{', '}'] {
                let count = |text: &str| text.matches(c).count();
                assert!(
                    count(now.karaoke()) >= count(&text),
                    "{text}: {}",
                    now.karaoke()
                );
            }
            if !text.contains(['{', '}', '#']) {
                let shown = SyllableText::of(self::line(now.karaoke()));
                assert_eq!(shown.karaoke(), now.karaoke(), "{text}");
                assert_eq!(typed(now.karaoke(), shown.text()), now.karaoke(), "{text}");
                was = now.karaoke().to_owned();
            }
        }
    }

    #[test]
    fn a_place_in_the_syllable_text_is_found_in_the_karaoke_text_and_back() {
        let shown = SyllableText::of(line("{\\k80}明日|あした{\\k40}ま{\\k80}た "));
        let karaoke: Vec<u16> = shown.karaoke().encode_utf16().collect();
        for (at, c) in shown.text().encode_utf16().enumerate() {
            if !"[]|_".encode_utf16().any(|mark| mark == c) {
                let there = shown.to_karaoke(at);
                assert_eq!(karaoke[there], c, "{at}");
                assert_eq!(shown.from_karaoke(there), at);
            }
        }
    }
}
