use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use hikari_ass::extradata_value;
use hikari_document::{
    Command, CommandRefusal, DocumentSession, LineId, SharedLine, SubtitleDocument,
};
use hikari_subtitle::Extradata;

use crate::audio_karaoke::{AudioKaraoke, KaraokeLine, karaoke_letter_end};
use crate::furigana::{
    FuriganaRun, ReadingWord, hiragana, is_kanji, split_reading, suggest_readings,
};
use crate::kana::{is_kana, kana_readings, romaji_to_hiragana, to_hiragana};
use crate::karaoke_split::KaraokeCharClass;

#[cfg(test)]
mod tests;

pub const KANJI_SKIP_KEY: &[u8] = b"_hikari_kanji_skip";

const HISTORY_LIMIT: usize = 500;
const HISTORY_BYTES: usize = 64 << 20;
const LONGEST_READING: usize = 5;
const LOOKAHEAD: usize = 3;
// MUST KILL: READING_WINDOW must cover the most kana kana_readings reads (3)
const READING_WINDOW: usize = 3;

pub type OwnedReadingAnalyzer = Arc<dyn Fn(&[u16]) -> Vec<ReadingWord> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiSyllable {
    pub text: Vec<u16>,
    pub cs: i32,
    pub tag: Vec<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KanjiGroup {
    pub syllables: usize,
    pub characters: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiTextUnit {
    pub begin: usize,
    pub end: usize,
    pub text: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiTextReading {
    pub begin: usize,
    pub end: usize,
    pub text: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiText {
    pub text: Vec<u16>,
    pub units: Vec<KanjiTextUnit>,
    pub tagged: Vec<KanjiGroup>,
    pub readings: Vec<KanjiTextReading>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanjiSuggestion {
    pub groups: Vec<KanjiGroup>,
    pub clean: bool,
}

impl Default for KanjiSuggestion {
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            clean: true,
        }
    }
}

pub type KanjiTyped = BTreeMap<(usize, usize), Vec<u16>>;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiReading {
    pub group: usize,
    pub begin: usize,
    pub end: usize,
    pub suggested: Vec<u16>,
    pub dictionary: Vec<u16>,
    pub sung: bool,
    pub differs: bool,
    pub typed: Option<Vec<u16>>,
    pub spells_from: usize,
    pub spells_to: usize,
}

impl KanjiReading {
    pub fn reading(&self) -> &[u16] {
        self.typed.as_deref().unwrap_or(&self.suggested)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiTimerLine {
    pub id: LineId,
    pub text: Vec<u16>,
    pub start_ms: i32,
    pub end_ms: i32,
    pub skipped: bool,
    /// For each `\k` tag, how many syllables of the romaji line it spans, where the file keeps the pairing.
    pub spans: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KanjiTimerStatus {
    Suggested,
    Check,
    #[default]
    ToDo,
    Done,
    Applied,
    Changed,
    NoKanji,
    NoRomaji,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiTimerPair {
    pub romaji: Option<KanjiTimerLine>,
    pub kanji: Option<KanjiTimerLine>,
    pub status: KanjiTimerStatus,
    pub skipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KanjiTimerView {
    pub syllables: Vec<KanjiSyllable>,
    pub kanji: KanjiText,
    pub linked: Vec<KanjiGroup>,
    pub selection: KanjiGroup,
    pub rest: Vec<KanjiGroup>,
    pub can_accept: bool,
    pub output: Option<Vec<u16>>,
    pub readings: Vec<KanjiReading>,
}

fn karaoke_tag_end(text: &[u16], at: usize) -> usize {
    let mut i = at + 1;
    if i >= text.len() || (text[i] != b'k' as u16 && text[i] != b'K' as u16) {
        return at;
    }
    let upper = text[i] == b'K' as u16;
    i += 1;
    if !upper && i < text.len() && (text[i] == b'f' as u16 || text[i] == b'o' as u16) {
        i += 1;
    }
    let mut number = i;
    if number < text.len() && (text[number] == b'-' as u16 || text[number] == b'+' as u16) {
        number += 1;
    }
    let digits = number;
    while number < text.len()
        && ((b'0' as u16..=b'9' as u16).contains(&text[number]) || text[number] == b'.' as u16)
    {
        number += 1;
    }
    if number == digits {
        if i < text.len() && (text[i] == b'\\' as u16 || text[i] == b'}' as u16) {
            i
        } else {
            at
        }
    } else {
        number
    }
}

fn fold_char(c: u16, classes: &KaraokeCharClass) -> u16 {
    let c = classes.lower.as_ref().map_or(c, |f| f(c));
    if let Some(ch) = char::from_u32(u32::from(c)) {
        const MARKED: &[(&str, u16)] = &[
            ("āâáàä", b'a' as u16),
            ("īîíìï", b'i' as u16),
            ("ūûúùü", b'u' as u16),
            ("ēêéèë", b'e' as u16),
            ("ōôóòö", b'o' as u16),
        ];
        for &(set, letter) in MARKED {
            if set.contains(ch) {
                return letter;
            }
        }
    }
    to_hiragana(c)
}

fn folded(text: &[u16], classes: &KaraokeCharClass) -> Vec<u16> {
    text.iter().map(|&c| fold_char(c, classes)).collect()
}

const fn is_whitespace(c: u16) -> bool {
    c == b' ' as u16 || c == b'\t' as u16 || c == 0x3000 || c == 0x00A0
}

fn is_whitespace_unit(unit: &[u16]) -> bool {
    unit == [b'\\' as u16, b'N' as u16]
        || unit == [b'\\' as u16, b'n' as u16]
        || unit == [b'\\' as u16, b'h' as u16]
        || (!unit.is_empty() && unit.iter().all(|&c| is_whitespace(c)))
}

fn is_class_space(classes: &KaraokeCharClass, c: u16) -> bool {
    classes.space.as_ref().is_some_and(|f| f(c))
}

fn is_space_unit(unit: &[u16], classes: &KaraokeCharClass) -> bool {
    is_whitespace_unit(unit)
        || (!unit.is_empty()
            && unit
                .iter()
                .all(|&c| is_whitespace(c) || is_class_space(classes, c)))
}

fn space_at(text: &[u16], at: usize, classes: &KaraokeCharClass) -> usize {
    if at < text.len() && (is_whitespace(text[at]) || is_class_space(classes, text[at])) {
        return 1;
    }
    if at + 1 < text.len()
        && text[at] == b'\\' as u16
        && (text[at + 1] == b'N' as u16
            || text[at + 1] == b'n' as u16
            || text[at + 1] == b'h' as u16)
    {
        return 2;
    }
    0
}

fn all_space(text: &[u16], classes: &KaraokeCharClass) -> bool {
    let mut i = 0;
    while i < text.len() {
        let n = space_at(text, i, classes);
        if n == 0 {
            return false;
        }
        i += n;
    }
    true
}

fn characters_from(kanji: &KanjiText, at: usize) -> Vec<u16> {
    let mut out = Vec::new();
    for unit in kanji.units.iter().skip(at).take(READING_WINDOW) {
        out.extend_from_slice(&unit.text);
    }
    out
}

fn syllables_in(groups: &[KanjiGroup]) -> usize {
    groups.iter().map(|g| g.syllables).sum()
}

fn characters_in(groups: &[KanjiGroup]) -> usize {
    groups.iter().map(|g| g.characters).sum()
}

pub fn has_karaoke_tags(text: &[u16]) -> bool {
    let mut in_block = false;
    for (i, &c) in text.iter().enumerate() {
        if c == b'{' as u16 {
            in_block = true;
        } else if c == b'}' as u16 {
            in_block = false;
        } else if in_block && c == b'\\' as u16 {
            let end = karaoke_tag_end(text, i);
            if end != i && end > 0 && (b'0' as u16..=b'9' as u16).contains(&text[end - 1]) {
                return true;
            }
        }
    }
    false
}

pub fn kanji_syllables(text: &[u16], start_ms: i32, end_ms: i32) -> Vec<KanjiSyllable> {
    let mut karaoke = AudioKaraoke::new();
    karaoke.split_tags(
        &KaraokeLine {
            text: text.to_vec(),
            start_ms,
            end_ms,
        },
        None,
    );
    let mut out = Vec::with_capacity(karaoke.count() as usize);
    let mut previous = start_ms;
    for i in 0..karaoke.count() {
        let idx = i as usize;
        let end = karaoke.times()[idx];
        let cs = (f64::from(end) - f64::from(previous)) / 10.0;
        out.push(KanjiSyllable {
            text: karaoke.stripped(i),
            cs: cs.round() as i32,
            tag: karaoke.tags()[idx].clone(),
        });
        previous = end;
    }
    out
}

fn find_u16(slice: &[u16], ch: u16, from: usize) -> Option<usize> {
    slice
        .get(from..)?
        .iter()
        .position(|&c| c == ch)
        .map(|rel| from + rel)
}

fn units_of(t: &[u16]) -> Vec<KanjiTextUnit> {
    let mut units = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i] == b'{' as u16 {
            let Some(close) = find_u16(t, b'}' as u16, i) else {
                break;
            };
            i = close + 1;
            continue;
        }
        let end = karaoke_letter_end(t, i).max(i + 1);
        let mut unit_text = Vec::new();
        let mut j = i;
        while j < end {
            if t[j] == b'{' as u16 {
                j = find_u16(t, b'}' as u16, j).map_or(end, |c| c + 1);
                continue;
            }
            unit_text.push(t[j]);
            j += 1;
        }
        if !is_whitespace_unit(&unit_text) {
            units.push(KanjiTextUnit {
                begin: i,
                end,
                text: unit_text,
            });
        }
        i = end;
    }
    units
}

fn kanji_unit(unit: &KanjiTextUnit) -> bool {
    let t = &unit.text;
    if t.is_empty() {
        return false;
    }
    if t.len() > 1 && (0xD800..0xDC00).contains(&t[0]) && (0xDC00..0xE000).contains(&t[1]) {
        let cp = 0x10000 + ((u32::from(t[0]) - 0xD800) << 10) + (u32::from(t[1]) - 0xDC00);
        return is_kanji(cp);
    }
    is_kanji(u32::from(t[0]))
}

fn kana_unit(unit: &KanjiTextUnit) -> bool {
    !unit.text.is_empty() && is_kana(u32::from(unit.text[0]))
}

fn kanji_runs_in(units: &[KanjiTextUnit], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (u, unit) in units.iter().enumerate().take(to).skip(from) {
        if !kanji_unit(unit) {
            continue;
        }
        if let Some(last) = runs.last_mut()
            && last.1 == u
        {
            last.1 += 1;
        } else {
            runs.push((u, u + 1));
        }
    }
    runs
}

fn split_over(
    units: &[KanjiTextUnit],
    from: usize,
    to: usize,
    reading: &[u16],
) -> Option<Vec<Vec<u16>>> {
    let mut surface = Vec::new();
    for unit in &units[from..to] {
        if kanji_unit(unit) || kana_unit(unit) {
            surface.extend_from_slice(&unit.text);
        }
    }
    let parts = split_reading(&surface, reading)?;
    if parts.len() != kanji_runs_in(units, from, to).len() {
        return None;
    }
    Some(parts)
}

pub fn kanji_row_text(text: &[u16]) -> Vec<u16> {
    let kanji = kanji_text(text);
    let written = &kanji.text;
    let separated = |from: usize, to: usize| -> bool {
        let mut i = from;
        while i < to {
            if written[i] == b'{' as u16 {
                let Some(close) = find_u16(written, b'}' as u16, i) else {
                    return false;
                };
                if close >= to {
                    return false;
                }
                i = close;
            } else if is_whitespace(written[i])
                || (written[i] == b'\\' as u16
                    && i + 1 < to
                    && (written[i + 1] == b'N' as u16
                        || written[i + 1] == b'n' as u16
                        || written[i + 1] == b'h' as u16))
            {
                return true;
            }
            i += 1;
        }
        false
    };
    let mut out = Vec::new();
    for u in 0..kanji.units.len() {
        if u > 0 && separated(kanji.units[u - 1].end, kanji.units[u].begin) {
            out.push(b' ' as u16);
        }
        out.extend_from_slice(&kanji.units[u].text);
    }
    out
}

pub fn kanji_text(text: &[u16]) -> KanjiText {
    read_kanji_text(text, false)
}

/// With `groups_every_tag`, `tagged` has a group for each tag of a line without `#` too.
fn read_kanji_text(text: &[u16], groups_every_tag: bool) -> KanjiText {
    let mut out = KanjiText::default();
    let mut tags: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if text[i] != b'{' as u16 {
            out.text.push(text[i]);
            i += 1;
            continue;
        }
        let close = find_u16(text, b'}' as u16, i);
        let end = close.map_or(text.len(), |c| c + 1);
        let mut block = Vec::new();
        let mut removed = 0usize;
        let mut j = i;
        while j < end {
            if text[j] == b'\\' as u16 {
                let tag_end = karaoke_tag_end(&text[..end], j);
                if tag_end != j {
                    j = tag_end;
                    removed += 1;
                    continue;
                }
            }
            block.push(text[j]);
            j += 1;
        }
        if !(removed > 0 && (block == [b'{' as u16, b'}' as u16] || block == [b'{' as u16])) {
            out.text.extend_from_slice(&block);
        }
        for _ in 0..removed {
            tags.push(out.text.len());
        }
        i = end;
    }

    struct Read {
        syllable: usize,
        begin: usize,
        end: usize,
        text: Vec<u16>,
        hash: bool,
        none: bool,
    }
    let mut read: Vec<Read> = Vec::new();
    let mut any = false;
    {
        let mut kept: Vec<u16> = Vec::new();
        let mut moved = vec![0usize; tags.len()];
        let mut copied = 0usize;
        let mut gone = 0usize;
        for t in 0..tags.len() {
            let from = tags[t];
            let to = if t + 1 < tags.len() {
                tags[t + 1]
            } else {
                out.text.len()
            };
            moved[t] = from - gone;
            let skip_block = |j: usize| -> usize {
                find_u16(&out.text, b'}' as u16, j)
                    .filter(|&c| c < to)
                    .map_or(to, |c| c + 1)
            };
            let mut bar = None;
            let mut characters = 0usize;
            let mut sole = 0u16;
            let mut j = from;
            while j < to && bar.is_none() {
                if out.text[j] == b'{' as u16 {
                    j = skip_block(j);
                } else if out.text[j] == b'|' as u16 || out.text[j] == 0xFF5C {
                    bar = Some(j);
                } else {
                    characters += 1;
                    sole = out.text[j];
                    j += 1;
                }
            }
            let hash = t > 0 && characters == 1 && (sole == b'#' as u16 || sole == 0xFF03);
            let Some(bar_pos) = bar else {
                read.push(Read {
                    syllable: t,
                    begin: from - gone,
                    end: to - gone,
                    text: Vec::new(),
                    hash,
                    none: true,
                });
                continue;
            };
            any = true;
            let mut reading = Vec::new();
            let mut blocks = Vec::new();
            let mut j = bar_pos + 1;
            while j < to {
                if out.text[j] == b'{' as u16 {
                    let close = skip_block(j);
                    blocks.extend_from_slice(&out.text[j..close]);
                    j = close;
                } else {
                    reading.push(out.text[j]);
                    j += 1;
                }
            }
            if let Some(&first) = reading.first()
                && (first == b'!' as u16
                    || first == b'<' as u16
                    || first == 0xFF01
                    || first == 0xFF1C)
            {
                reading.remove(0);
            }
            let last_non_space = reading.iter().rposition(|&c| !is_whitespace(c));
            let trimmed_len = last_non_space.map_or(0, |p| p + 1);
            let spaces = reading.len() - trimmed_len;
            let post = reading[trimmed_len..].to_vec();
            reading.truncate(trimmed_len);
            if kept.is_empty() {
                kept.reserve(out.text.len());
            }
            kept.extend_from_slice(&out.text[copied..bar_pos]);
            kept.extend_from_slice(&blocks);
            kept.extend_from_slice(&post);
            copied = to;
            read.push(Read {
                syllable: t,
                begin: from - gone,
                end: bar_pos - gone,
                text: reading,
                hash,
                none: false,
            });
            gone += to - bar_pos - blocks.len() - spaces;
        }
        if any {
            kept.extend_from_slice(&out.text[copied..]);
            out.text = kept;
            tags = moved;
        }
    }
    {
        let mut merged: Vec<Read> = Vec::new();
        for r in read {
            if !r.hash {
                if merged.last().is_some_and(|m| m.none) {
                    merged.pop();
                }
                merged.push(r);
            } else if let Some(last) = merged.last_mut()
                && last.syllable + 1 == r.syllable
            {
                last.text.extend_from_slice(&r.text);
                last.none = last.none && r.none;
                last.syllable = r.syllable;
            }
        }
        if merged.last().is_some_and(|m| m.none) {
            merged.pop();
        }
        read = if any { merged } else { Vec::new() };
    }

    let finish = |out: &mut KanjiText, read: &[Read]| {
        let mut from = 0usize;
        for r in read {
            while from < out.units.len() && out.units[from].begin < r.begin {
                from += 1;
            }
            let mut to = from;
            while to < out.units.len() && out.units[to].end <= r.end {
                to += 1;
            }
            let runs = kanji_runs_in(&out.units, from, to);
            if runs.is_empty() {
                if from < to {
                    out.readings.push(KanjiTextReading {
                        begin: from,
                        end: to,
                        text: r.text.clone(),
                    });
                }
                continue;
            }
            let parts = split_over(&out.units, from, to, &r.text);
            if let Some(parts) = parts {
                let mut at = 0usize;
                let mut k = 0usize;
                let mut u = from;
                while u < to && k < runs.len() {
                    if u == runs[k].0 {
                        let plen = parts[k].len();
                        out.readings.push(KanjiTextReading {
                            begin: runs[k].0,
                            end: runs[k].1,
                            text: r.text[at..at + plen].to_vec(),
                        });
                        at += plen;
                        u = runs[k].1;
                        k += 1;
                    } else {
                        if kana_unit(&out.units[u]) {
                            at += out.units[u].text.len();
                        }
                        u += 1;
                    }
                }
            } else {
                out.readings.push(KanjiTextReading {
                    begin: from,
                    end: to,
                    text: r.text.clone(),
                });
            }
        }
    };

    out.units = units_of(&out.text);
    let mut hash = vec![false; tags.len()];
    let mut erased: Vec<usize> = Vec::new();
    let mut u = 0usize;
    for t in 1..tags.len() {
        while u < out.units.len() && out.units[u].begin < tags[t] {
            u += 1;
        }
        let next = if t + 1 < tags.len() {
            tags[t + 1]
        } else {
            usize::MAX
        };
        if u < out.units.len()
            && (out.units[u].text == [b'#' as u16] || out.units[u].text == [0xFF03])
            && (u + 1 == out.units.len() || out.units[u + 1].begin >= next)
            && out.units[u].begin < next
        {
            hash[t] = true;
            erased.push(u);
        }
    }
    if tags.is_empty() || (erased.is_empty() && !groups_every_tag) {
        finish(&mut out, &read);
        return out;
    }
    let mut kept = Vec::with_capacity(out.text.len());
    let mut copied = 0usize;
    for &u_idx in &erased {
        kept.extend_from_slice(&out.text[copied..out.units[u_idx].begin]);
        copied = out.units[u_idx].end;
    }
    kept.extend_from_slice(&out.text[copied..]);
    let mut gone = 0usize;
    let mut e = 0usize;
    for tag in &mut tags {
        while e < erased.len() && out.units[erased[e]].end <= *tag {
            gone += out.units[erased[e]].end - out.units[erased[e]].begin;
            e += 1;
        }
        *tag -= gone;
    }
    gone = 0;
    e = 0;
    for r in &mut read {
        while e < erased.len() && out.units[erased[e]].end <= r.begin {
            gone += out.units[erased[e]].end - out.units[erased[e]].begin;
            e += 1;
        }
        r.begin -= gone;
        r.end -= gone;
    }
    out.text = kept;
    out.units = units_of(&out.text);
    if !out.units.is_empty() && out.units[0].begin < tags[0] {
        finish(&mut out, &read);
        return out;
    }
    let mut u = 0usize;
    for t in 0..tags.len() {
        if hash[t] {
            if let Some(last) = out.tagged.last_mut() {
                last.syllables += 1;
            }
            continue;
        }
        let mut next = t + 1;
        while next < tags.len() && hash[next] {
            next += 1;
        }
        let mut g = KanjiGroup {
            syllables: 1,
            characters: 0,
        };
        while u < out.units.len() && (next == tags.len() || out.units[u].begin < tags[next]) {
            g.characters += 1;
            u += 1;
        }
        out.tagged.push(g);
    }
    finish(&mut out, &read);
    out
}

fn space_syllable(syllable: &KanjiSyllable, classes: &KaraokeCharClass) -> bool {
    !syllable.text.is_empty() && all_space(&syllable.text, classes)
}

fn suggest_sung_group(
    syllables: &[KanjiSyllable],
    from: usize,
    kanji: &KanjiText,
    at: usize,
    classes: &KaraokeCharClass,
    ran_out: Option<&mut bool>,
) -> KanjiGroup {
    if from >= syllables.len() {
        return KanjiGroup::default();
    }
    let mut g = KanjiGroup {
        syllables: 1,
        characters: 0,
    };
    let n = kanji.units.len();
    let src = folded(&syllables[from].text, classes);
    let mut si = 0usize;
    let mut di = at;
    let mut ran_out = ran_out;

    macro_rules! eat_space {
        () => {{
            loop {
                let space = space_at(&src, si, classes);
                if space == 0 {
                    break;
                }
                si += space;
            }
            while di < n && is_space_unit(&kanji.units[di].text, classes) {
                di += 1;
                g.characters += 1;
            }
            if di >= n {
                g.syllables = syllables.len() - from;
                if g.syllables > 1
                    && let Some(flag) = ran_out.as_deref_mut()
                {
                    *flag = true;
                }
                true
            } else {
                si >= src.len()
            }
        }};
    }

    if eat_space!() {
        return g;
    }
    while si < src.len() {
        let unit = folded(&kanji.units[di].text, classes);
        if !unit.is_empty() && src[si..].starts_with(&unit) {
            si += unit.len();
            di += 1;
            g.characters += 1;
            if eat_space!() {
                return g;
            }
            continue;
        }
        let rest = characters_from(kanji, di);
        let readings = kana_readings(&rest);
        let mut best: Option<&crate::kana::KanaReading> = None;
        for reading in &readings {
            if src[si..].starts_with(&reading.romaji)
                && best.is_none_or(|b| {
                    (reading.length, reading.romaji.len()) > (b.length, b.romaji.len())
                })
            {
                best = Some(reading);
            }
        }
        let Some(best) = best else {
            break;
        };
        si += best.romaji.len();
        let mut taken = 0usize;
        while taken < best.length && di < n {
            taken += kanji.units[di].text.len();
            di += 1;
            g.characters += 1;
        }
        if eat_space!() {
            return g;
        }
    }
    if di + 1 == n {
        g.syllables = syllables.len() - from;
        g.characters += 1;
        return g;
    }
    for ahead in 0..LOOKAHEAD {
        let j = di + ahead + 1;
        if j >= n {
            break;
        }
        let unit = &kanji.units[j].text;
        if unit.len() != 1 || !is_kana(u32::from(unit[0])) {
            continue;
        }
        let mut readings = vec![folded(unit, classes)];
        for reading in kana_readings(&characters_from(kanji, j)) {
            readings.push(reading.romaji);
        }
        let most = (ahead + 1) * LONGEST_READING;
        let mut position = 0usize;
        for (k, syl) in syllables.iter().enumerate().skip(from) {
            if all_space(&syl.text, classes) {
                continue;
            }
            position += 1;
            if position == 1 {
                continue;
            }
            if position > most {
                break;
            }
            let syllable = folded(&syl.text, classes);
            if !readings
                .iter()
                .any(|r| !r.is_empty() && syllable.starts_with(r))
            {
                continue;
            }
            if position == 2 {
                g.characters += ahead + 1;
                g.syllables = k - from;
                return g;
            }
            g.characters += 1;
            let shared = ((position - 1) as f64 / (ahead + 1) as f64 + 0.5) as usize;
            g.syllables = 0;
            let mut counted = 0usize;
            while counted < shared {
                if !all_space(&syllables[from + g.syllables].text, classes) {
                    counted += 1;
                }
                g.syllables += 1;
            }
            return g;
        }
    }
    g.characters = g.characters.max(1);
    g
}

pub fn suggest_group(
    syllables: &[KanjiSyllable],
    from: usize,
    kanji: &KanjiText,
    at: usize,
    classes: &KaraokeCharClass,
    mut ran_out: Option<&mut bool>,
) -> KanjiGroup {
    if let Some(flag) = ran_out.as_deref_mut() {
        *flag = false;
    }
    let mut lead = 0usize;
    while from + lead < syllables.len() && space_syllable(&syllables[from + lead], classes) {
        lead += 1;
    }
    if from + lead >= syllables.len() {
        return KanjiGroup {
            syllables: lead,
            characters: 0,
        };
    }
    let mut g = suggest_sung_group(syllables, from + lead, kanji, at, classes, ran_out);
    g.syllables += lead;
    while from + g.syllables < syllables.len()
        && space_syllable(&syllables[from + g.syllables], classes)
    {
        g.syllables += 1;
    }
    g
}

pub fn suggest_groups(
    syllables: &[KanjiSyllable],
    mut from: usize,
    kanji: &KanjiText,
    mut at: usize,
    classes: &KaraokeCharClass,
) -> KanjiSuggestion {
    let mut out = KanjiSuggestion::default();
    while from < syllables.len() {
        let mut ran_out = false;
        let mut g = suggest_group(syllables, from, kanji, at, classes, Some(&mut ran_out));
        if ran_out {
            out.clean = false;
        }
        g.syllables = g.syllables.clamp(1, syllables.len() - from);
        g.characters = g
            .characters
            .min(kanji.units.len() - at.min(kanji.units.len()));
        if g.characters == 0 {
            out.clean = false;
        }
        out.groups.push(g);
        from += g.syllables;
        at += g.characters;
    }
    for unit in kanji.units.iter().skip(at) {
        if !is_space_unit(&unit.text, classes) {
            out.clean = false;
        }
    }
    out
}

fn sung_kana(syllables: &[KanjiSyllable], from: usize, count: usize) -> Option<Vec<u16>> {
    let mut romaji = Vec::new();
    let end = (from + count).min(syllables.len());
    for syl in &syllables[from..end] {
        for &c in &syl.text {
            if is_whitespace(c) {
                romaji.push(b' ' as u16);
            } else if c >= 128
                || (b'a' as u16..=b'z' as u16).contains(&c)
                || (b'A' as u16..=b'Z' as u16).contains(&c)
                || c == b'\'' as u16
            {
                romaji.push(c);
            }
        }
    }
    if romaji.is_empty() {
        return None;
    }
    romaji_to_hiragana(&romaji)
}

fn only_blocks(text: &[u16], mut from: usize, to: usize) -> bool {
    while from < to {
        let Some(close) = find_u16(text, b'}' as u16, from) else {
            return false;
        };
        if text[from] != b'{' as u16 || close >= to {
            return false;
        }
        from = close + 1;
    }
    true
}

fn dictionary_reading(
    kanji: &KanjiText,
    dictionary: &[FuriganaRun],
    word: &mut usize,
    from: usize,
    to: usize,
) -> Vec<u16> {
    let begin = kanji.units[from].begin;
    let end = kanji.units[to - 1].end;
    while *word < dictionary.len() && dictionary[*word].end <= begin {
        *word += 1;
    }
    let mut out = Vec::new();
    let mut covered = begin;
    for run in dictionary.iter().skip(*word) {
        if run.begin >= end {
            break;
        }
        if run.begin < begin || run.end > end || run.suggested.is_empty() {
            return Vec::new();
        }
        if run.begin != covered && !only_blocks(&kanji.text, covered, run.begin) {
            return Vec::new();
        }
        out.extend_from_slice(&run.suggested);
        covered = run.end;
    }
    if covered == end { out } else { Vec::new() }
}

fn runs_over(kanji: &KanjiText, groups: &[KanjiGroup]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut character = 0usize;
    for g in groups {
        let from = character.min(kanji.units.len());
        let to = (character + g.characters).min(kanji.units.len());
        out.extend(kanji_runs_in(&kanji.units, from, to));
        character += g.characters;
    }
    out
}

fn spells_kana(kanji: &KanjiText, range: (usize, usize)) -> bool {
    let to = range.1.min(kanji.units.len());
    (range.0..to).any(|u| kana_unit(&kanji.units[u]))
}

fn fit_typed(kanji: &KanjiText, runs: &[(usize, usize)], typed: &KanjiTyped) -> KanjiTyped {
    let mut out: KanjiTyped = BTreeMap::new();
    let mut r = 0usize;
    for (&range, text) in typed {
        while r < runs.len() && runs[r].1 <= range.0 {
            r += 1;
        }
        if r == runs.len() || runs[r].0 >= range.1 || spells_kana(kanji, range) {
            out.insert(range, text.clone());
            continue;
        }
        out.entry(runs[r]).or_default().extend_from_slice(text);
        while r + 1 < runs.len() && runs[r + 1].0 < range.1 {
            r += 1;
            out.entry(runs[r]).or_default();
        }
    }
    out
}

fn kanji_counts(kanji: &KanjiText) -> Vec<usize> {
    let mut out = vec![0usize; kanji.units.len() + 1];
    for (u, unit) in kanji.units.iter().enumerate() {
        out[u + 1] = out[u] + usize::from(kanji_unit(unit));
    }
    out
}

fn no_kanji(counts: &[usize], range: (usize, usize)) -> bool {
    let max_idx = counts.len() - 1;
    let from = range.0.min(max_idx);
    let to = range.1.min(max_idx);
    to <= from || counts[from] == counts[to]
}

fn bare_in(typed: &KanjiTyped, counts: &[usize], from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (&range, _) in typed.range((from, 0)..) {
        if range.0 >= to {
            break;
        }
        if no_kanji(counts, range) {
            out.push(range);
        }
    }
    out
}

fn readings_in(
    typed: &KanjiTyped,
    kanji: &KanjiText,
    from: usize,
    to: usize,
) -> Vec<(usize, usize)> {
    let mut out = kanji_runs_in(&kanji.units, from, to);
    out.extend(bare_in(typed, &kanji_counts(kanji), from, to));
    out.sort_unstable();
    out
}

fn erase_typed(typed: &mut KanjiTyped, runs: &[(usize, usize)]) {
    let mut r = 0usize;
    typed.retain(|&range, _| {
        while r < runs.len() && runs[r].1 <= range.0 {
            r += 1;
        }
        !(r < runs.len() && runs[r].0 < range.1)
    });
}

pub fn kanji_readings(
    syllables: &[KanjiSyllable],
    kanji: &KanjiText,
    groups: &[KanjiGroup],
    dictionary: &[FuriganaRun],
    typed: &KanjiTyped,
    suggest: bool,
) -> Vec<KanjiReading> {
    let mut out: Vec<KanjiReading> = Vec::new();
    let counts = kanji_counts(kanji);
    let fitted = fit_typed(kanji, &runs_over(kanji, groups), typed);
    let fitted_vec: Vec<((usize, usize), Vec<u16>)> = fitted.into_iter().collect();
    let mut entry_idx = 0usize;
    let mut syllable = 0usize;
    let mut character = 0usize;
    let mut word = 0usize;
    let mut before = 0usize;
    for (g, group) in groups.iter().enumerate() {
        let from = character.min(kanji.units.len());
        let to = (character + group.characters).min(kanji.units.len());
        let runs = kanji_runs_in(&kanji.units, from, to);
        let mut parts = None;
        if suggest
            && !runs.is_empty()
            && let Some(sung) = sung_kana(syllables, syllable, group.syllables)
        {
            parts = split_over(&kanji.units, from, to, &sung);
        }
        let push_bare = |up_to: usize, entry_idx: &mut usize, out: &mut Vec<KanjiReading>| {
            while *entry_idx < fitted_vec.len() && fitted_vec[*entry_idx].0.0 < up_to {
                let (range, ref text) = fitted_vec[*entry_idx];
                let none = no_kanji(&counts, range);
                if none && range.0 >= from {
                    out.push(KanjiReading {
                        group: g,
                        begin: range.0,
                        end: range.1,
                        typed: Some(text.clone()),
                        spells_from: range.0,
                        spells_to: range.1,
                        ..KanjiReading::default()
                    });
                } else if !none && range.1 > up_to {
                    break;
                }
                *entry_idx += 1;
            }
        };
        for (r, &run) in runs.iter().enumerate() {
            push_bare(run.0, &mut entry_idx, &mut out);
            let mut k = KanjiReading {
                group: g,
                begin: run.0,
                end: run.1,
                ..KanjiReading::default()
            };
            if suggest {
                k.dictionary = dictionary_reading(kanji, dictionary, &mut word, run.0, run.1);
                k.sung = parts.is_some();
                k.suggested = match &parts {
                    Some(p) => p[r].clone(),
                    None => k.dictionary.clone(),
                };
            }
            while entry_idx < fitted_vec.len() && fitted_vec[entry_idx].0.1 <= run.0 {
                entry_idx += 1;
            }
            let mut it = entry_idx;
            while it < fitted_vec.len() && fitted_vec[it].0.0 < run.1 {
                let (range, ref text) = fitted_vec[it];
                it += 1;
                if no_kanji(&counts, range) {
                    continue;
                }
                let typed_ref = k.typed.get_or_insert_with(Vec::new);
                if range.0 < before {
                    continue;
                }
                typed_ref.extend_from_slice(text);
                if range != run {
                    k.spells_from = if k.spells_to != 0 {
                        k.spells_from.min(range.0)
                    } else {
                        range.0
                    };
                    k.spells_to = k.spells_to.max(range.1);
                }
            }
            while entry_idx < fitted_vec.len() && fitted_vec[entry_idx].0.1 <= run.1 {
                entry_idx += 1;
            }
            before = run.1;
            if suggest || k.typed.is_some() {
                out.push(k);
            }
        }
        push_bare(to, &mut entry_idx, &mut out);
        syllable += group.syllables;
        character += group.characters;
    }
    for k in &mut out {
        k.differs = k.sung && !k.dictionary.is_empty() && k.dictionary != k.suggested;
    }
    let mut first = 0usize;
    for w in dictionary {
        if !suggest || w.suggested.is_empty() {
            continue;
        }
        while first < out.len() && kanji.units[out[first].begin].begin < w.begin {
            first += 1;
        }
        let mut last = first;
        let mut sung = Vec::new();
        let mut all_sung = true;
        while last < out.len()
            && kanji_unit(&kanji.units[out[last].begin])
            && kanji.units[out[last].end - 1].end <= w.end
            && kanji.units[out[last].begin].begin
                == if last == first {
                    w.begin
                } else {
                    kanji.units[out[last - 1].end - 1].end
                }
        {
            sung.extend_from_slice(&out[last].suggested);
            all_sung = all_sung && out[last].sung;
            last += 1;
        }
        if last - first < 2 || kanji.units[out[last - 1].end - 1].end != w.end {
            continue;
        }
        for r in &mut out[first..last] {
            r.dictionary = w.suggested.clone();
            r.differs = all_sung && sung != w.suggested;
        }
    }
    out
}

#[derive(Default)]
struct FuriganaOutput {
    groups: Vec<KanjiGroup>,
    pieces: Vec<Vec<Vec<u16>>>,
}

fn furigana_of(
    syllables: &[KanjiSyllable],
    kanji: &KanjiText,
    groups: &[KanjiGroup],
    multi: bool,
    readings: &[KanjiReading],
) -> FuriganaOutput {
    let mut out = FuriganaOutput::default();
    let mut syllable = 0usize;
    let mut character = 0usize;
    let mut next = 0usize;
    let mut spelt = 0usize;
    let mut pieces_of = |from: usize,
                         count: usize,
                         at: usize,
                         to: usize,
                         runs: &[&KanjiReading]|
     -> Vec<Vec<u16>> {
        let mut whole = Vec::new();
        let mut any = false;
        let mut r = 0usize;
        let mut u = at;
        while u < to {
            if r < runs.len() && u == runs[r].begin {
                let rd = runs[r].reading();
                whole.extend_from_slice(rd);
                any = any || !rd.is_empty();
                spelt = spelt.max(runs[r].spells_to);
                u = runs[r].end;
                r += 1;
            } else {
                if kana_unit(&kanji.units[u])
                    && u >= spelt
                    && !(r < runs.len() && runs[r].spells_from <= u && u < runs[r].spells_to)
                {
                    whole.extend_from_slice(&kanji.units[u].text);
                }
                u += 1;
            }
        }
        if !any {
            return Vec::new();
        }
        if multi && count > 1 && to > at {
            let mut each = Vec::new();
            let mut sung = Vec::new();
            for k in from..from + count {
                let Some(kana) = sung_kana(syllables, k, 1) else {
                    return vec![whole];
                };
                if kana.is_empty() {
                    return vec![whole];
                }
                sung.extend_from_slice(&kana);
                each.push(kana);
            }
            if hiragana(&whole) == sung {
                return each;
            }
        }
        vec![whole]
    };

    for (i, &g) in groups.iter().enumerate() {
        let at = character.min(kanji.units.len());
        let to = if i + 1 == groups.len() {
            kanji.units.len()
        } else {
            (character + g.characters).min(kanji.units.len())
        };
        let mut runs: Vec<&KanjiReading> = Vec::new();
        while next < readings.len() && readings[next].group <= i {
            if readings[next].group == i {
                runs.push(&readings[next]);
            }
            next += 1;
        }
        let mut split = false;
        if !runs.is_empty() && g.syllables > 1 && runs.iter().all(|r| r.sung && r.spells_to == 0) {
            let mut stretches: Vec<(usize, usize, usize)> = Vec::new();
            let own = (at + g.characters).min(kanji.units.len());
            let mut r = 0usize;
            let mut u = at;
            while u < own {
                let (end, kana) = if r < runs.len() && u == runs[r].begin {
                    let e = runs[r].end;
                    let k = runs[r].suggested.len();
                    r += 1;
                    (e, k)
                } else {
                    let mut e = u;
                    let mut k = 0usize;
                    while e < own && !(r < runs.len() && e == runs[r].begin) {
                        if kana_unit(&kanji.units[e]) {
                            k += hiragana(&kanji.units[e].text).len();
                        }
                        e += 1;
                    }
                    (e, k)
                };
                if kana == 0
                    && let Some(last) = stretches.last_mut()
                {
                    last.1 = end;
                } else if let Some(last) = stretches.last_mut()
                    && last.2 == 0
                {
                    *last = (last.0, end, kana);
                } else {
                    stretches.push((u, end, kana));
                }
                u = end;
            }
            let mut counts = Vec::new();
            let mut k = syllable;
            let mut sung_so_far = 0usize;
            let mut stretch_end = 0usize;
            let mut lined = stretches.len() > 1;
            for &(_, _, kana) in &stretches {
                stretch_end += kana;
                let mut n = 0usize;
                while lined && sung_so_far < stretch_end && k < syllable + g.syllables {
                    let sung = sung_kana(syllables, k, 1);
                    k += 1;
                    if let Some(s) = sung
                        && !s.is_empty()
                    {
                        sung_so_far += s.len();
                    } else {
                        lined = false;
                    }
                    n += 1;
                }
                lined = lined && sung_so_far == stretch_end && n > 0;
                counts.push(n);
            }
            if lined && k == syllable + g.syllables {
                split = true;
                let mut s = syllable;
                let mut rr = 0usize;
                for (t, &(from, end, _)) in stretches.iter().enumerate() {
                    let mut its = Vec::new();
                    while rr < runs.len() && runs[rr].begin < end {
                        its.push(runs[rr]);
                        rr += 1;
                    }
                    out.groups.push(KanjiGroup {
                        syllables: counts[t],
                        characters: end - from,
                    });
                    let piece = if its.is_empty() {
                        Vec::new()
                    } else {
                        pieces_of(s, counts[t], from, end, &its)
                    };
                    out.pieces.push(piece);
                    s += counts[t];
                }
            }
        }
        if !split {
            out.groups.push(g);
            let piece = if runs.is_empty() {
                Vec::new()
            } else {
                pieces_of(syllable, g.syllables, at, to, &runs)
            };
            out.pieces.push(piece);
        }
        syllable += g.syllables;
        character += g.characters;
    }
    out
}

pub fn kanji_output(
    syllables: &[KanjiSyllable],
    kanji: &KanjiText,
    written: &[KanjiGroup],
    multi: bool,
    readings: Option<&[KanjiReading]>,
) -> Vec<u16> {
    let furigana = match readings {
        Some(rs) if !rs.is_empty() => furigana_of(syllables, kanji, written, multi, rs),
        _ => FuriganaOutput::default(),
    };
    let groups = if furigana.groups.is_empty() {
        written
    } else {
        &furigana.groups
    };
    struct Tag {
        at: usize,
        tag: Vec<u16>,
        hash: bool,
        reading: bool,
    }
    let mut tags: Vec<Tag> = Vec::new();
    let tag_of = |syllable: usize, cs: i32| -> Vec<u16> {
        let letters: Vec<u16> = if syllable < syllables.len() && !syllables[syllable].tag.is_empty()
        {
            syllables[syllable].tag.clone()
        } else {
            vec![b'k' as u16]
        };
        let number = cs.to_string();
        let mut out = Vec::with_capacity(1 + letters.len() + number.len());
        out.push(b'\\' as u16);
        out.extend_from_slice(&letters);
        out.extend(number.bytes().map(u16::from));
        out
    };
    let mut syllable = 0usize;
    let mut character = 0usize;
    for (i, &g) in groups.iter().enumerate() {
        let end = (syllable + g.syllables).min(syllables.len());
        let hashes = multi && g.characters > 0 && end > syllable + 1;
        let cs_end = if hashes { syllable + 1 } else { end };
        let cs: i32 = syllables[syllable..cs_end].iter().map(|s| s.cs).sum();
        let at = if character < kanji.units.len() {
            kanji.units[character].begin
        } else {
            kanji.text.len()
        };
        tags.push(Tag {
            at,
            tag: tag_of(syllable, cs),
            hash: false,
            reading: false,
        });
        let first = character.min(kanji.units.len());
        character += g.characters;
        let last = if i + 1 == groups.len() {
            kanji.units.len()
        } else {
            character.min(kanji.units.len())
        };
        let after = if last > 0 {
            kanji.units[last - 1].end
        } else {
            0
        };
        let mut based = last;
        while based > first + 1
            && (kanji.units[based - 1].text == [b' ' as u16]
                || kanji.units[based - 1].text == [b'\t' as u16])
        {
            based -= 1;
        }
        let reading_at = if based > 0 {
            kanji.units[based - 1].end
        } else {
            0
        };
        let pieces: &[Vec<u16>] = furigana.pieces.get(i).map_or(&[], Vec::as_slice);
        let each = hashes && pieces.len() == end - syllable;
        if let Some(first_piece) = pieces.first()
            && g.characters > 0
        {
            tags.push(Tag {
                at: reading_at,
                tag: first_piece.clone(),
                hash: false,
                reading: true,
            });
        }
        if hashes {
            for (k, syl) in syllables.iter().enumerate().take(end).skip(syllable + 1) {
                tags.push(Tag {
                    at: after,
                    tag: tag_of(k, syl.cs),
                    hash: true,
                    reading: false,
                });
                if each {
                    tags.push(Tag {
                        at: after,
                        tag: pieces[k - syllable].clone(),
                        hash: false,
                        reading: true,
                    });
                }
            }
        }
        syllable += g.syllables;
    }
    let mut out = Vec::new();
    let mut copied = 0usize;
    let mut last_at = usize::MAX;
    for t in tags {
        out.extend_from_slice(&kanji.text[copied..t.at]);
        copied = t.at;
        if t.reading {
            out.push(b'|' as u16);
            out.extend_from_slice(&t.tag);
        } else if t.hash {
            out.push(b'{' as u16);
            out.extend_from_slice(&t.tag);
            out.push(b'}' as u16);
            out.push(b'#' as u16);
        } else if t.at != last_at
            && t.at > 0
            && kanji.text[t.at - 1] == b'}' as u16
            && out.last() == Some(&(b'}' as u16))
        {
            let pos = out.len() - 1;
            out.splice(pos..pos, t.tag);
        } else {
            out.push(b'{' as u16);
            out.extend_from_slice(&t.tag);
            out.push(b'}' as u16);
        }
        last_at = t.at;
    }
    out.extend_from_slice(&kanji.text[copied..]);
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Work {
    linked: Vec<KanjiGroup>,
    /// What `linked` was when the lines were read.
    opened: Vec<KanjiGroup>,
    selection: Option<KanjiGroup>,
    done: bool,
    applied: bool,
    changed: bool,
    typed: KanjiTyped,
    romaji_text: Vec<u16>,
    kanji_text: Vec<u16>,
}

type Key = (u64, u64);

#[derive(Debug, Clone, Default)]
struct State {
    skips: BTreeMap<LineId, bool>,
    works: BTreeMap<Key, Work>,
    current: Option<Key>,
}

#[derive(Debug, Clone, Default)]
struct Step {
    works: BTreeMap<Key, (Option<Work>, Option<Work>)>,
    skips: BTreeMap<LineId, (Option<bool>, Option<bool>)>,
    current_before: Option<Key>,
    current_after: Option<Key>,
    bytes: usize,
}

fn overlap(a: &KanjiTimerLine, b: &KanjiTimerLine) -> i32 {
    a.end_ms.min(b.end_ms) - a.start_ms.max(b.start_ms)
}

fn resize(value: &mut usize, by: isize, left: usize) -> bool {
    if (by < 0 && *value == 0) || (by > 0 && *value >= left) {
        return false;
    }
    *value = (*value as isize + by) as usize;
    true
}

struct CleanCacheEntry {
    romaji_text: Vec<u16>,
    start_ms: i32,
    end_ms: i32,
    kanji_text: Vec<u16>,
    linked: Vec<KanjiGroup>,
    selection: Option<KanjiGroup>,
    clean: bool,
}

pub struct KanjiTimer {
    classes: KaraokeCharClass,
    suggest: bool,
    multi: bool,
    furigana: bool,
    analyze: Option<OwnedReadingAnalyzer>,
    dictionary: Mutex<BTreeMap<Vec<u16>, Vec<FuriganaRun>>>,
    clean_cache: HashMap<Key, CleanCacheEntry>,
    romaji: Vec<KanjiTimerLine>,
    kanji: Vec<KanjiTimerLine>,
    state: State,
    pairs: Vec<KanjiTimerPair>,
    current: isize,
    open: Option<Step>,
    steps: Vec<Step>,
    // MUST KILL: undo counts the steps done
    undo: usize,
    step_bytes: usize,
}

impl Default for KanjiTimer {
    fn default() -> Self {
        Self::new(KaraokeCharClass::default())
    }
}

impl KanjiTimer {
    pub fn new(classes: KaraokeCharClass) -> Self {
        Self {
            classes,
            suggest: true,
            multi: false,
            furigana: false,
            analyze: None,
            dictionary: Mutex::new(BTreeMap::new()),
            clean_cache: HashMap::new(),
            romaji: Vec::new(),
            kanji: Vec::new(),
            state: State::default(),
            pairs: Vec::new(),
            current: -1,
            open: None,
            steps: Vec::new(),
            undo: 0,
            step_bytes: 0,
        }
    }

    fn key_of(pair: &KanjiTimerPair) -> Key {
        (
            pair.romaji.as_ref().map_or(0, |l| l.id.0),
            pair.kanji.as_ref().map_or(0, |l| l.id.0),
        )
    }

    pub fn set_lines(&mut self, romaji: Vec<KanjiTimerLine>, kanji: Vec<KanjiTimerLine>) {
        self.romaji = romaji;
        self.kanji = kanji;
        self.derive();
    }

    pub fn set_suggest(&mut self, on: bool) {
        self.suggest = on;
        self.derive();
    }

    pub fn suggest(&self) -> bool {
        self.suggest
    }

    pub fn set_multi(&mut self, on: bool) {
        self.multi = on;
    }

    pub fn multi(&self) -> bool {
        self.multi
    }

    pub fn set_furigana(&mut self, on: bool) {
        self.furigana = on;
    }

    pub fn furigana(&self) -> bool {
        self.furigana
    }

    pub fn set_dictionary(&mut self, analyze: Option<OwnedReadingAnalyzer>) {
        self.analyze = analyze;
        if let Ok(mut dict) = self.dictionary.lock() {
            dict.clear();
        }
    }

    pub fn has_dictionary(&self) -> bool {
        self.analyze.is_some()
    }

    pub fn pairs(&self) -> &[KanjiTimerPair] {
        &self.pairs
    }

    pub fn current(&self) -> isize {
        self.current
    }

    fn dictionary_of(&self, kanji: &KanjiText) -> Vec<FuriganaRun> {
        let Some(analyze) = &self.analyze else {
            return Vec::new();
        };
        let mut dict = self
            .dictionary
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        dict.entry(kanji.text.clone())
            .or_insert_with(|| suggest_readings(&kanji.text, Some(analyze.as_ref())))
            .clone()
    }

    fn readings_of(
        &self,
        work: &Work,
        syllables: &[KanjiSyllable],
        kanji: &KanjiText,
        groups: &[KanjiGroup],
    ) -> Vec<KanjiReading> {
        let dict = if self.furigana {
            self.dictionary_of(kanji)
        } else {
            Vec::new()
        };
        kanji_readings(syllables, kanji, groups, &dict, &work.typed, self.furigana)
    }

    fn output_of(
        &self,
        work: &Work,
        syllables: &[KanjiSyllable],
        kanji: &KanjiText,
        groups: &[KanjiGroup],
    ) -> Vec<u16> {
        let mut all = groups.to_vec();
        let used = characters_in(&all);
        if let Some(last) = all.last_mut()
            && used < kanji.units.len()
        {
            last.characters += kanji.units.len() - used;
        }
        let readings = self.readings_of(work, syllables, kanji, &all);
        kanji_output(syllables, kanji, &all, self.multi, Some(&readings))
    }

    fn is_skipped(&self, line: &KanjiTimerLine) -> bool {
        self.state
            .skips
            .get(&line.id)
            .copied()
            .unwrap_or(line.skipped)
    }

    fn set_skip(&mut self, line: LineId, skipped: bool) {
        let prev = self.state.skips.get(&line).copied();
        if let Some(open) = self.open.as_mut() {
            open.skips.entry(line).or_insert((prev, None));
        }
        self.state.skips.insert(line, skipped);
    }

    fn begin(&mut self) {
        self.open = Some(Step {
            current_before: self.state.current,
            ..Step::default()
        });
    }

    fn work_for(&mut self, pair: &KanjiTimerPair) -> &mut Work {
        let key = Self::key_of(pair);
        let romaji = pair.romaji.as_ref().expect("pair has romaji");
        let kanji_line = pair.kanji.as_ref().expect("pair has kanji");
        let work = self.state.works.entry(key).or_default();
        if work.romaji_text != romaji.text || work.kanji_text != kanji_line.text {
            let is_kept = work.applied && !kanji_line.spans.is_empty();
            let had = !is_kept
                && (work.done
                    || work.applied
                    || (!work.linked.is_empty() && work.linked != work.opened));
            *work = Work {
                changed: had,
                romaji_text: romaji.text.clone(),
                kanji_text: kanji_line.text.clone(),
                ..Work::default()
            };
            let kanji = read_kanji_text(&kanji_line.text, !kanji_line.spans.is_empty());
            for reading in &kanji.readings {
                work.typed
                    .insert((reading.begin, reading.end), reading.text.clone());
            }
            let mut tagged = kanji.tagged;
            let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms).len();
            if !kanji_line.spans.is_empty() {
                let mut spans = kanji_line.spans.iter();
                for group in &mut tagged {
                    group.syllables = spans.by_ref().take(group.syllables).sum();
                }
                if syllables_in(&tagged) <= syllables {
                    work.applied = !had && syllables_in(&tagged) == syllables;
                    work.linked = tagged;
                }
            } else if !tagged.is_empty() && syllables_in(&tagged) == syllables {
                work.linked = tagged;
            }
            work.opened.clone_from(&work.linked);
        }
        work
    }

    // MUST KILL: touch is work_for that also records the Work for the open step
    fn touch(&mut self, pair: &KanjiTimerPair) -> &mut Work {
        let key = Self::key_of(pair);
        if let Some(open) = self.open.as_mut()
            && !open.works.contains_key(&key)
        {
            let before = self.state.works.get(&key).cloned();
            open.works.insert(key, (before, None));
        }
        self.work_for(pair)
    }

    fn commit(&mut self) {
        let mut step = self.open.take().expect("open step");
        step.current_after = self.state.current;
        step.bytes = std::mem::size_of::<Step>();
        let mut kept_works = BTreeMap::new();
        for (key, (before, _)) in step.works {
            let after = self.state.works.get(&key).cloned();
            if before == after {
                continue;
            }
            for w in [&before, &after].into_iter().flatten() {
                step.bytes += std::mem::size_of::<Work>()
                    + (w.romaji_text.len() + w.kanji_text.len()) * std::mem::size_of::<u16>()
                    + w.linked.len() * std::mem::size_of::<KanjiGroup>();
            }
            kept_works.insert(key, (before, after));
        }
        step.works = kept_works;
        let mut kept_skips = BTreeMap::new();
        for (line, (before, _)) in step.skips {
            let after = self.state.skips.get(&line).copied();
            if before != after {
                kept_skips.insert(line, (before, after));
            }
        }
        step.skips = kept_skips;
        step.bytes += step.skips.len()
            * (std::mem::size_of::<LineId>() + 2 * std::mem::size_of::<Option<bool>>());
        while self.steps.len() > self.undo {
            if let Some(popped) = self.steps.pop() {
                self.step_bytes = self.step_bytes.saturating_sub(popped.bytes);
            }
        }
        self.step_bytes += step.bytes;
        self.steps.push(step);
        let mut oldest = 0usize;
        while self.steps.len() - oldest > 1
            && (self.steps.len() - oldest > HISTORY_LIMIT || self.step_bytes > HISTORY_BYTES)
        {
            self.step_bytes = self.step_bytes.saturating_sub(self.steps[oldest].bytes);
            oldest += 1;
        }
        if oldest > 0 {
            self.steps.drain(0..oldest);
        }
        self.undo = self.steps.len();
    }

    fn rollback(&mut self) {
        let step = self.open.take().expect("open step");
        self.replay(&step, false);
    }

    fn replay(&mut self, step: &Step, forward: bool) {
        for (&key, (before, after)) in &step.works {
            let work = if forward { after } else { before };
            if let Some(w) = work {
                self.state.works.insert(key, w.clone());
            } else {
                self.state.works.remove(&key);
            }
        }
        for (&line, &(before, after)) in &step.skips {
            let skipped = if forward { after } else { before };
            if let Some(s) = skipped {
                self.state.skips.insert(line, s);
            } else {
                self.state.skips.remove(&line);
            }
        }
        self.state.current = if forward {
            step.current_after
        } else {
            step.current_before
        };
        self.derive();
    }

    fn derive(&mut self) {
        struct Item {
            romaji: Option<KanjiTimerLine>,
            kanji: Option<KanjiTimerLine>,
            start_ms: i32,
            order: usize,
        }
        let mut items: Vec<Item> = Vec::new();
        let mut romaji: Vec<(KanjiTimerLine, usize)> = Vec::new();
        let mut kanji: Vec<(KanjiTimerLine, usize)> = Vec::new();
        for (i, line) in self.romaji.iter().enumerate() {
            if self.is_skipped(line) {
                items.push(Item {
                    romaji: Some(line.clone()),
                    kanji: None,
                    start_ms: line.start_ms,
                    order: i * 2,
                });
            } else {
                romaji.push((line.clone(), i * 2));
            }
        }
        for (i, line) in self.kanji.iter().enumerate() {
            if self.is_skipped(line) {
                items.push(Item {
                    romaji: None,
                    kanji: Some(line.clone()),
                    start_ms: line.start_ms,
                    order: i * 2 + 1,
                });
            } else {
                kanji.push((line.clone(), i * 2 + 1));
            }
        }
        let mut by_time = false;
        {
            let mut spans: Vec<(i32, i32)> = romaji
                .iter()
                .filter(|(r, _)| r.end_ms > r.start_ms)
                .map(|(r, _)| (r.start_ms, r.end_ms))
                .collect();
            spans.sort_unstable();
            let mut latest_end = vec![0i32; spans.len()];
            for s in 0..spans.len() {
                latest_end[s] = if s > 0 {
                    latest_end[s - 1].max(spans[s].1)
                } else {
                    spans[s].1
                };
            }
            for (k, _) in &kanji {
                if k.end_ms <= k.start_ms {
                    continue;
                }
                let count = spans.partition_point(|&(start, _)| start < k.end_ms);
                if count > 0 && latest_end[count - 1] > k.start_ms {
                    by_time = true;
                    break;
                }
            }
        }
        if by_time {
            romaji.sort_by_key(|(line, order)| (line.start_ms, *order));
            kanji.sort_by_key(|(line, order)| (line.start_ms, *order));
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < romaji.len() && j < kanji.len() {
            let r = &romaji[i].0;
            let k = &kanji[j].0;
            if by_time {
                let o = overlap(r, k);
                if o <= 0 {
                    if (r.start_ms, r.end_ms) <= (k.start_ms, k.end_ms) {
                        let (line, order) = romaji[i].clone();
                        i += 1;
                        items.push(Item {
                            romaji: Some(line.clone()),
                            kanji: None,
                            start_ms: line.start_ms,
                            order,
                        });
                    } else {
                        let (line, order) = kanji[j].clone();
                        j += 1;
                        items.push(Item {
                            romaji: None,
                            kanji: Some(line.clone()),
                            start_ms: line.start_ms,
                            order,
                        });
                    }
                    continue;
                }
                let mostly_outside = |line: &KanjiTimerLine| 2 * o < line.end_ms - line.start_ms;
                if i + 1 < romaji.len() && overlap(&romaji[i + 1].0, k) > o && mostly_outside(r) {
                    let (line, order) = romaji[i].clone();
                    i += 1;
                    items.push(Item {
                        romaji: Some(line.clone()),
                        kanji: None,
                        start_ms: line.start_ms,
                        order,
                    });
                    continue;
                }
                if j + 1 < kanji.len() && overlap(r, &kanji[j + 1].0) > o && mostly_outside(k) {
                    let (line, order) = kanji[j].clone();
                    j += 1;
                    items.push(Item {
                        romaji: None,
                        kanji: Some(line.clone()),
                        start_ms: line.start_ms,
                        order,
                    });
                    continue;
                }
            }
            items.push(Item {
                start_ms: r.start_ms,
                order: romaji[i].1.min(kanji[j].1),
                romaji: Some(r.clone()),
                kanji: Some(k.clone()),
            });
            i += 1;
            j += 1;
        }
        while i < romaji.len() {
            let (line, order) = romaji[i].clone();
            i += 1;
            items.push(Item {
                romaji: Some(line.clone()),
                kanji: None,
                start_ms: line.start_ms,
                order,
            });
        }
        while j < kanji.len() {
            let (line, order) = kanji[j].clone();
            j += 1;
            items.push(Item {
                romaji: None,
                kanji: Some(line.clone()),
                start_ms: line.start_ms,
                order,
            });
        }
        items.sort_by(|a, b| {
            if by_time {
                (a.start_ms, a.order).cmp(&(b.start_ms, b.order))
            } else {
                a.order.cmp(&b.order)
            }
        });

        let mut pairs: Vec<KanjiTimerPair> = items
            .into_iter()
            .map(|item| KanjiTimerPair {
                romaji: item.romaji,
                kanji: item.kanji,
                status: KanjiTimerStatus::ToDo,
                skipped: false,
            })
            .collect();
        for pair in &mut pairs {
            pair.status = self.status_of(pair);
            pair.skipped = match (&pair.romaji, &pair.kanji) {
                (Some(_), Some(_)) => false,
                (Some(r), None) => self.is_skipped(r),
                (None, Some(k)) => self.is_skipped(k),
                (None, None) => false,
            };
        }
        self.pairs = pairs;
        self.current = -1;
        for (p, pair) in self.pairs.iter().enumerate() {
            if self.state.current == Some(Self::key_of(pair)) {
                self.current = p as isize;
            }
        }
        let invalid = self.current < 0
            || self.pairs[self.current as usize].romaji.is_none()
            || self.pairs[self.current as usize].kanji.is_none();
        if invalid {
            self.current = -1;
            for (p, pair) in self.pairs.iter().enumerate() {
                if pair.romaji.is_some() && pair.kanji.is_some() {
                    self.current = p as isize;
                    break;
                }
            }
            self.state.current = if self.current < 0 {
                None
            } else {
                Some(Self::key_of(&self.pairs[self.current as usize]))
            };
        }
    }

    fn status_of(&mut self, pair: &KanjiTimerPair) -> KanjiTimerStatus {
        if pair.kanji.is_none() {
            return KanjiTimerStatus::NoKanji;
        }
        if pair.romaji.is_none() {
            return KanjiTimerStatus::NoRomaji;
        }
        let work = self.work_for(pair).clone();
        if work.applied {
            return KanjiTimerStatus::Applied;
        }
        if work.done {
            return KanjiTimerStatus::Done;
        }
        if work.changed {
            return KanjiTimerStatus::Changed;
        }
        if !self.suggest {
            return KanjiTimerStatus::ToDo;
        }
        let romaji = pair.romaji.as_ref().unwrap();
        let kanji_line = pair.kanji.as_ref().unwrap();
        let key = Self::key_of(pair);
        if let Some(entry) = self.clean_cache.get(&key)
            && entry.start_ms == romaji.start_ms
            && entry.end_ms == romaji.end_ms
            && entry.romaji_text == romaji.text
            && entry.kanji_text == kanji_line.text
            && entry.linked == work.linked
            && entry.selection == work.selection
        {
            return if entry.clean {
                KanjiTimerStatus::Suggested
            } else {
                KanjiTimerStatus::Check
            };
        }
        let mut clean = true;
        let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
        let _ = self.proposal(
            &work,
            &syllables,
            &kanji_text(&kanji_line.text),
            Some(&mut clean),
        );
        self.clean_cache.insert(
            key,
            CleanCacheEntry {
                romaji_text: romaji.text.clone(),
                start_ms: romaji.start_ms,
                end_ms: romaji.end_ms,
                kanji_text: kanji_line.text.clone(),
                linked: work.linked.clone(),
                selection: work.selection,
                clean,
            },
        );
        if clean {
            KanjiTimerStatus::Suggested
        } else {
            KanjiTimerStatus::Check
        }
    }

    fn selection_of(
        &self,
        work: &Work,
        syllables: &[KanjiSyllable],
        kanji: &KanjiText,
        ran_out: Option<&mut bool>,
    ) -> KanjiGroup {
        let from = syllables_in(&work.linked);
        let at = characters_in(&work.linked);
        let syllables_left = syllables.len() - from.min(syllables.len());
        let characters_left = kanji.units.len() - at.min(kanji.units.len());
        let g = if let Some(sel) = work.selection {
            sel
        } else if self.suggest {
            suggest_group(syllables, from, kanji, at, &self.classes, ran_out)
        } else {
            KanjiGroup {
                syllables: 1,
                characters: 1,
            }
        };
        KanjiGroup {
            syllables: g.syllables.min(syllables_left),
            characters: g.characters.min(characters_left),
        }
    }

    fn proposal(
        &self,
        work: &Work,
        syllables: &[KanjiSyllable],
        kanji: &KanjiText,
        clean: Option<&mut bool>,
    ) -> Vec<KanjiGroup> {
        let mut out = work.linked.clone();
        let mut ran_out = false;
        let selection = self.selection_of(work, syllables, kanji, Some(&mut ran_out));
        let mut ok = !ran_out;
        if selection.syllables > 0 || selection.characters > 0 {
            out.push(selection);
            ok = ok && selection.characters > 0 && selection.syllables > 0;
        }
        if self.suggest {
            let rest = suggest_groups(
                syllables,
                syllables_in(&out),
                kanji,
                characters_in(&out),
                &self.classes,
            );
            out.extend(rest.groups);
            ok = ok && rest.clean;
        } else if syllables_in(&out) < syllables.len() {
            ok = false;
        }
        if let Some(flag) = clean {
            *flag = ok;
        }
        out
    }

    pub fn view(&self) -> Option<KanjiTimerView> {
        if self.current < 0 {
            return None;
        }
        let pair = &self.pairs[self.current as usize];
        let work = self
            .state
            .works
            .get(&Self::key_of(pair))
            .cloned()
            .unwrap_or_default();
        let romaji = pair.romaji.as_ref()?;
        let kanji_line = pair.kanji.as_ref()?;
        let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
        let kanji = kanji_text(&kanji_line.text);
        let linked = work.linked.clone();
        let selection = self.selection_of(&work, &syllables, &kanji, None);
        let rest = if self.suggest {
            let mut up_to = linked.clone();
            up_to.push(selection);
            suggest_groups(
                &syllables,
                syllables_in(&up_to),
                &kanji,
                characters_in(&up_to),
                &self.classes,
            )
            .groups
        } else {
            Vec::new()
        };
        let mut all = linked.clone();
        let mut blank = false;
        if selection.syllables > 0 || selection.characters > 0 {
            all.push(selection);
            blank = selection.characters == 0;
        }
        for &g in &rest {
            all.push(g);
            blank = blank || g.characters == 0;
        }
        let covers = syllables_in(&all) >= syllables.len() && !syllables.is_empty();
        let can_accept = covers && !blank;
        let readings = if self.furigana {
            self.readings_of(&work, &syllables, &kanji, &all)
        } else {
            Vec::new()
        };
        let output = if covers {
            Some(self.output_of(&work, &syllables, &kanji, &all))
        } else {
            None
        };
        Some(KanjiTimerView {
            syllables,
            kanji,
            linked,
            selection,
            rest,
            can_accept,
            output,
            readings,
        })
    }

    fn edit_current(
        &mut self,
        edit: impl FnOnce(&Self, &mut Work, &[KanjiSyllable], &KanjiText) -> bool,
    ) -> bool {
        if self.current < 0 {
            return false;
        }
        let pair = self.pairs[self.current as usize].clone();
        let romaji = pair.romaji.as_ref().expect("romaji");
        let kanji_line = pair.kanji.as_ref().expect("kanji");
        let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
        let kanji = kanji_text(&kanji_line.text);
        self.begin();
        let mut work = self.touch(&pair).clone();
        if !edit(self, &mut work, &syllables, &kanji) {
            self.rollback();
            return false;
        }
        self.state.works.insert(Self::key_of(&pair), work);
        self.commit();
        self.derive();
        true
    }

    pub fn grow_syllables(&mut self) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            let mut s = this.selection_of(w, syllables, kanji, None);
            if !resize(
                &mut s.syllables,
                1,
                syllables.len() - syllables_in(&w.linked),
            ) {
                return false;
            }
            w.selection = Some(s);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn shrink_syllables(&mut self) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            let mut s = this.selection_of(w, syllables, kanji, None);
            if !resize(&mut s.syllables, -1, 0) {
                return false;
            }
            w.selection = Some(s);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn grow_characters(&mut self) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            let mut s = this.selection_of(w, syllables, kanji, None);
            if !resize(
                &mut s.characters,
                1,
                kanji.units.len() - characters_in(&w.linked),
            ) {
                return false;
            }
            w.selection = Some(s);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn shrink_characters(&mut self) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            let mut s = this.selection_of(w, syllables, kanji, None);
            if !resize(&mut s.characters, -1, 0) {
                return false;
            }
            w.selection = Some(s);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn link(&mut self) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            let s = this.selection_of(w, syllables, kanji, None);
            if s.syllables == 0 && s.characters == 0 {
                return false;
            }
            w.linked.push(s);
            w.selection = None;
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn unlink(&mut self) -> bool {
        self.edit_current(|_, w, _, _| {
            let Some(last) = w.linked.pop() else {
                return false;
            };
            w.selection = Some(last);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    fn accept_work(&self, pair: &KanjiTimerPair, work: &mut Work, all: bool) -> bool {
        let romaji = pair.romaji.as_ref().expect("romaji");
        let kanji_line = pair.kanji.as_ref().expect("kanji");
        let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
        let kanji = kanji_text(&kanji_line.text);
        if syllables.is_empty() {
            return false;
        }
        let mut groups = if all {
            self.proposal(work, &syllables, &kanji, None)
        } else {
            work.linked.clone()
        };
        if syllables_in(&groups) < syllables.len() {
            return false;
        }
        for g in groups.iter().skip(work.linked.len()) {
            if g.characters == 0 {
                return false;
            }
        }
        let used = characters_in(&groups);
        if used < kanji.units.len()
            && let Some(last) = groups.last_mut()
        {
            last.characters += kanji.units.len() - used;
        }
        work.linked = groups;
        work.selection = Some(KanjiGroup {
            syllables: 0,
            characters: 0,
        });
        work.done = true;
        work.applied = false;
        work.changed = false;
        true
    }

    fn move_on_from(&mut self, from: isize) {
        for pair in self.pairs.iter().skip((from + 1) as usize) {
            if pair.romaji.is_some()
                && pair.kanji.is_some()
                && pair.status != KanjiTimerStatus::Done
                && pair.status != KanjiTimerStatus::Applied
            {
                self.state.current = Some(Self::key_of(pair));
                return;
            }
        }
    }

    pub fn accept_line(&mut self) -> bool {
        if self.current < 0 {
            return false;
        }
        self.begin();
        let at = self.current;
        let pair = self.pairs[at as usize].clone();
        let mut work = self.touch(&pair).clone();
        if !self.accept_work(&pair, &mut work, true) {
            self.rollback();
            return false;
        }
        self.state.works.insert(Self::key_of(&pair), work);
        self.derive();
        self.move_on_from(at);
        self.commit();
        self.derive();
        true
    }

    pub fn enter(&mut self) -> bool {
        if self.current < 0 {
            return false;
        }
        let pair = self.pairs[self.current as usize].clone();
        let work = self.work_for(&pair).clone();
        let romaji = pair.romaji.as_ref().expect("romaji");
        let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
        if !syllables.is_empty() && syllables_in(&work.linked) >= syllables.len() {
            self.begin();
            let at = self.current;
            let mut work = self.touch(&pair).clone();
            if !self.accept_work(&pair, &mut work, false) {
                self.rollback();
                return false;
            }
            self.state.works.insert(Self::key_of(&pair), work);
            self.derive();
            self.move_on_from(at);
            self.commit();
            self.derive();
            return true;
        }
        self.link()
    }

    pub fn set_reading(&mut self, reading: &[u16]) -> bool {
        self.edit_current(|this, work, syllables, kanji| {
            let from = characters_in(&work.linked).min(kanji.units.len());
            let to = (from + this.selection_of(work, syllables, kanji, None).characters)
                .min(kanji.units.len());
            let runs = readings_in(&work.typed, kanji, from, to);
            if runs.is_empty() {
                return false;
            }
            let mut pieces: Vec<Vec<u16>> = Vec::new();
            let mut i = 0usize;
            while i <= reading.len() {
                let end = reading[i..]
                    .iter()
                    .position(|&c| is_whitespace(c))
                    .map_or(reading.len(), |r| i + r);
                if end > i {
                    pieces.push(reading[i..end].to_vec());
                }
                i = end + 1;
            }
            if pieces.len() != runs.len() {
                let mut whole = Vec::new();
                for piece in pieces {
                    whole.extend_from_slice(&piece);
                }
                pieces = vec![Vec::new(); runs.len()];
                pieces[0] = whole;
            }
            let before = work.typed.clone();
            let prop = this.proposal(work, syllables, kanji, None);
            work.typed = fit_typed(kanji, &runs_over(kanji, &prop), &work.typed);
            erase_typed(&mut work.typed, &runs);
            for (r, &run) in runs.iter().enumerate() {
                work.typed.insert(run, pieces[r].clone());
            }
            work.typed != before
        })
    }

    pub fn use_suggestion(&mut self) -> bool {
        self.edit_current(|this, work, syllables, kanji| {
            let from = characters_in(&work.linked).min(kanji.units.len());
            let to = (from + this.selection_of(work, syllables, kanji, None).characters)
                .min(kanji.units.len());
            let before = work.typed.clone();
            let prop = this.proposal(work, syllables, kanji, None);
            work.typed = fit_typed(kanji, &runs_over(kanji, &prop), &work.typed);
            let runs = readings_in(&work.typed, kanji, from, to);
            erase_typed(&mut work.typed, &runs);
            work.typed != before
        })
    }

    pub fn click_syllable(&mut self, syllable: usize) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            if syllable >= syllables.len() {
                return false;
            }
            let mut start = 0usize;
            for g in 0..w.linked.len() {
                if syllable < start + w.linked[g].syllables {
                    w.selection = Some(w.linked[g]);
                    w.linked.truncate(g);
                    w.done = false;
                    w.applied = false;
                    w.changed = false;
                    return true;
                }
                start += w.linked[g].syllables;
            }
            let mut s = this.selection_of(w, syllables, kanji, None);
            s.syllables = syllable + 1 - start;
            if w.selection == Some(s) {
                return false;
            }
            w.selection = Some(s);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn click_character(&mut self, character: usize) -> bool {
        self.edit_current(|this, w, syllables, kanji| {
            if character >= kanji.units.len() {
                return false;
            }
            let mut start = 0usize;
            for g in 0..w.linked.len() {
                if character < start + w.linked[g].characters {
                    w.selection = Some(w.linked[g]);
                    w.linked.truncate(g);
                    w.done = false;
                    w.applied = false;
                    w.changed = false;
                    return true;
                }
                start += w.linked[g].characters;
            }
            let mut s = this.selection_of(w, syllables, kanji, None);
            s.characters = character + 1 - start;
            if w.selection == Some(s) {
                return false;
            }
            w.selection = Some(s);
            w.done = false;
            w.applied = false;
            w.changed = false;
            true
        })
    }

    pub fn choose(&mut self, pair: isize) -> bool {
        if pair < 0 || (pair as usize) >= self.pairs.len() || pair == self.current {
            return false;
        }
        let p = &self.pairs[pair as usize];
        if p.romaji.is_none() || p.kanji.is_none() {
            return false;
        }
        self.state.current = Some(Self::key_of(p));
        self.derive();
        true
    }

    pub fn previous(&mut self) -> bool {
        let mut p = self.current - 1;
        while p >= 0 {
            let pair = &self.pairs[p as usize];
            if pair.romaji.is_some() && pair.kanji.is_some() {
                return self.choose(p);
            }
            p -= 1;
        }
        false
    }

    pub fn skip_romaji(&mut self) -> bool {
        if self.current < 0 {
            return false;
        }
        let pair = self.pairs[self.current as usize].clone();
        let romaji_id = pair.romaji.as_ref().expect("romaji").id;
        let kanji_id = pair.kanji.as_ref().expect("kanji").id;
        self.begin();
        self.set_skip(romaji_id, true);
        self.derive();
        for p in &self.pairs {
            if p.kanji.as_ref().is_some_and(|k| k.id == kanji_id) && p.romaji.is_some() {
                self.state.current = Some(Self::key_of(p));
            }
        }
        self.commit();
        self.derive();
        true
    }

    pub fn skip_kanji(&mut self) -> bool {
        if self.current < 0 {
            return false;
        }
        let pair = self.pairs[self.current as usize].clone();
        let romaji_id = pair.romaji.as_ref().expect("romaji").id;
        let kanji_id = pair.kanji.as_ref().expect("kanji").id;
        self.begin();
        self.set_skip(kanji_id, true);
        self.derive();
        for p in &self.pairs {
            if p.romaji.as_ref().is_some_and(|r| r.id == romaji_id) && p.kanji.is_some() {
                self.state.current = Some(Self::key_of(p));
            }
        }
        self.commit();
        self.derive();
        true
    }

    pub fn pair_again(&mut self, pair: isize) -> bool {
        if pair < 0 || (pair as usize) >= self.pairs.len() || !self.pairs[pair as usize].skipped {
            return false;
        }
        let p = &self.pairs[pair as usize];
        let id = p
            .romaji
            .as_ref()
            .map(|r| r.id)
            .or_else(|| p.kanji.as_ref().map(|k| k.id))
            .expect("skipped pair has line");
        self.begin();
        self.set_skip(id, false);
        self.commit();
        self.derive();
        true
    }

    pub fn accept_all_suggestions(&mut self) -> i32 {
        if !self.suggest {
            return 0;
        }
        let mut accepted = 0;
        self.begin();
        let snapshot = self.pairs.clone();
        for pair in &snapshot {
            if pair.status != KanjiTimerStatus::Suggested {
                continue;
            }
            let before = self.touch(pair).clone();
            let mut work = before.clone();
            if self.accept_work(pair, &mut work, true) {
                self.state.works.insert(Self::key_of(pair), work);
                accepted += 1;
            } else {
                self.state.works.insert(Self::key_of(pair), before);
            }
        }
        if accepted == 0 {
            self.rollback();
            return 0;
        }
        let at = self.current;
        self.derive();
        if at >= 0 && self.pairs[at as usize].status == KanjiTimerStatus::Done {
            self.move_on_from(at);
        }
        self.commit();
        self.derive();
        accepted
    }

    pub fn can_undo(&self) -> bool {
        self.undo > 0
    }

    pub fn can_redo(&self) -> bool {
        self.undo < self.steps.len()
    }

    pub fn undo(&mut self) -> bool {
        if !self.can_undo() {
            return false;
        }
        self.undo -= 1;
        let step = self.steps[self.undo].clone();
        self.replay(&step, false);
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.can_redo() {
            return false;
        }
        let step = self.steps[self.undo].clone();
        self.undo += 1;
        self.replay(&step, true);
        true
    }

    pub fn pending(&self) -> Vec<(LineId, Vec<u16>)> {
        let mut out = Vec::new();
        for pair in &self.pairs {
            if pair.status != KanjiTimerStatus::Done {
                continue;
            }
            let Some(work) = self.state.works.get(&Self::key_of(pair)) else {
                continue;
            };
            let romaji = pair.romaji.as_ref().expect("romaji");
            let kanji_line = pair.kanji.as_ref().expect("kanji");
            let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
            out.push((
                kanji_line.id,
                self.output_of(
                    work,
                    &syllables,
                    &kanji_text(&kanji_line.text),
                    &work.linked,
                ),
            ));
        }
        out
    }

    /// The Lines [`pending`](Self::pending) is about: the romaji and the kanji one of each pair.
    fn pending_pairs(&self) -> Vec<(LineId, LineId)> {
        let done = self.pairs.iter().filter(|pair| {
            pair.status == KanjiTimerStatus::Done
                && self.state.works.contains_key(&Self::key_of(pair))
        });
        done.filter_map(|pair| Some((pair.romaji.as_ref()?.id, pair.kanji.as_ref()?.id)))
            .collect()
    }

    pub fn pending_skips(&self) -> Vec<(LineId, bool)> {
        let mut out = Vec::new();
        for lines in [&self.romaji, &self.kanji] {
            for line in lines {
                if self.is_skipped(line) != line.skipped {
                    out.push((line.id, !line.skipped));
                }
            }
        }
        out
    }

    pub fn has_pending(&self) -> bool {
        !self.pending().is_empty() || !self.pending_skips().is_empty()
    }

    pub fn applied(&mut self) {
        for line in &mut self.romaji {
            if let Some(skipped) = self.state.skips.remove(&line.id) {
                line.skipped = skipped;
            }
        }
        for line in &mut self.kanji {
            if let Some(skipped) = self.state.skips.remove(&line.id) {
                line.skipped = skipped;
            }
        }
        let pairs = self.pairs.clone();
        for pair in &pairs {
            if pair.status != KanjiTimerStatus::Done {
                continue;
            }
            let key = Self::key_of(pair);
            let romaji = pair.romaji.as_ref().expect("romaji");
            let kanji_line = pair.kanji.as_ref().expect("kanji");
            let syllables = kanji_syllables(&romaji.text, romaji.start_ms, romaji.end_ms);
            let work_snapshot = self.state.works.get(&key).cloned().unwrap_or_default();
            let output = self.output_of(
                &work_snapshot,
                &syllables,
                &kanji_text(&kanji_line.text),
                &work_snapshot.linked,
            );
            let work = self.state.works.entry(key).or_default();
            work.kanji_text = output;
            work.typed.clear();
            for reading in &kanji_text(&work.kanji_text).readings {
                work.typed
                    .insert((reading.begin, reading.end), reading.text.clone());
            }
            work.done = false;
            work.applied = true;
        }
        self.steps.clear();
        self.step_bytes = 0;
        self.undo = 0;
    }
}

pub fn kanji_timer_lines(
    document: &SubtitleDocument,
    romaji_style: &[u8],
    kanji_style: &[u8],
) -> (Vec<KanjiTimerLine>, Vec<KanjiTimerLine>) {
    let mut romaji = Vec::new();
    let mut kanji = Vec::new();
    for line in document.lines() {
        if line.text.is_empty() || line.effect == b"fx" {
            continue;
        }
        let text: Vec<u16> = String::from_utf8_lossy(&line.text).encode_utf16().collect();
        let start_ms = (line.start.value.microseconds() / 1000) as i32;
        let end_ms = (line.end.value.microseconds() / 1000) as i32;
        let skipped = extradata_value(line.extra(), KANJI_SKIP_KEY) == Some(b"1");
        if line.style == romaji_style && has_karaoke_tags(&text) {
            romaji.push(KanjiTimerLine {
                id: line.id,
                text,
                start_ms,
                end_ms,
                skipped,
                spans: Vec::new(),
            });
        } else if line.style == kanji_style {
            let native = document.parts().native.as_ref();
            kanji.push(KanjiTimerLine {
                id: line.id,
                text,
                start_ms,
                end_ms,
                skipped,
                spans: native.map_or_else(Vec::new, |n| n.format().kanji_tag_spans(line.id)),
            });
        }
    }
    (romaji, kanji)
}

fn with_extradata(extra: &[Extradata], key: &[u8], value: &[u8]) -> Vec<Extradata> {
    let mut out: Vec<Extradata> = extra.iter().filter(|e| e.key != key).cloned().collect();
    out.push(Extradata {
        key: key.to_vec(),
        value: value.to_vec(),
    });
    out
}

fn without_extradata(extra: &[Extradata], key: &[u8]) -> Vec<Extradata> {
    extra.iter().filter(|e| e.key != key).cloned().collect()
}

pub fn apply_kanji_timer(
    timer: &KanjiTimer,
    session: &mut DocumentSession,
) -> Result<(), CommandRefusal> {
    let pending = timer.pending();
    let skips = timer.pending_skips();
    let pairs = timer.pending_pairs();
    let mut touches = BTreeSet::new();
    for &(id, _) in &skips {
        touches.insert(id);
    }
    for (id, _) in &pending {
        touches.insert(*id);
    }
    let revision = session.revision();
    session.run(Command {
        name: b"Kanji timing".to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: false,
        apply: |doc: &mut SubtitleDocument| {
            for (id, text) in &pending {
                let Some(existing) = doc.line(*id) else {
                    return false;
                };
                let mut updated = (**existing).clone();
                updated.text = String::from_utf16_lossy(text).into_bytes();
                updated.edited = true;
                if !doc.replace_line(SharedLine::new(updated)) {
                    return false;
                }
            }
            for &(id, skipped) in &skips {
                let Some(existing) = doc.line(id) else {
                    return false;
                };
                let mut updated = (**existing).clone();
                let next_extra = if skipped {
                    with_extradata(updated.extra(), KANJI_SKIP_KEY, b"1")
                } else {
                    without_extradata(updated.extra(), KANJI_SKIP_KEY)
                };
                updated.set_extra(next_extra);
                updated.edited = true;
                if !doc.replace_line(SharedLine::new(updated)) {
                    return false;
                }
            }
            for &(romaji, kanji) in &pairs {
                if let Some(native) = doc.parts().native.clone() {
                    native.format().join_kanji(doc, romaji, kanji);
                }
            }
            true
        },
    })
}
