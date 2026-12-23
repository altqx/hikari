use std::sync::Arc;

use crate::karaoke_split::{
    KaraokeCharClass, KaraokeSplitRules, from_u16, grapheme_end, karaoke_auto_split,
    karaoke_weight, to_u16,
};
use crate::scene::{
    AudioDisplayOptions, AudioShape, AudioShapeAlign, AudioShapeFont, AudioShapeKind,
    KARAOKE_ROW_HEIGHT, KaraokeOverlayFn, READINGS_ROW_HEIGHT,
};
use crate::timing::{KaraokeMousePort, legacy_zero_it};
use crate::view::AudioView;

pub type KaraokeMeasure<'a> = &'a dyn Fn(&[u16]) -> i32;

fn wx_mid(s: &[u16], first: usize, count: usize) -> Vec<u16> {
    if first > s.len() {
        return Vec::new();
    }
    let len = count.min(s.len() - first);
    s[first..first + len].to_vec()
}

fn wx_sub_string(s: &[u16], from: usize, to: usize) -> Vec<u16> {
    if from > to || from > s.len() {
        return Vec::new();
    }
    wx_mid(s, from, to - from + 1)
}

fn lowered(s: &[u16], classes: &KaraokeCharClass) -> Vec<u16> {
    s.iter().map(|&c| classes.to_lower(c)).collect()
}

fn has_karaoke_tag(low: &[u16]) -> bool {
    let Some(last_close) = low.iter().rposition(|&c| c == b'}' as u16) else {
        return false;
    };
    let mut open = false;
    for q in 0..low.len() {
        if low[q] == b'{' as u16 {
            open = true;
        } else if low[q] == b'}' as u16 {
            open = false;
        }
        if !open || low[q] != b'\\' as u16 || q + 1 >= low.len() || low[q + 1] != b'k' as u16 {
            continue;
        }
        let mut r = q + 2;
        if r < low.len() && low[r] == b'f' as u16 {
            r += 1;
        }
        if r < low.len() && low[r] == b'o' as u16 {
            r += 1;
        }
        if r < low.len() && (b'0' as u16..=b'9' as u16).contains(&low[r]) && last_close > r {
            return true;
        }
    }
    false
}

fn next_char(j: &mut usize, text: &[u16]) -> u16 {
    let mut block = false;
    for (i, &ch) in text.iter().enumerate().skip(*j) {
        if ch == b'{' as u16 {
            block = true;
        } else if ch == b'}' as u16 {
            block = false;
        } else if !block {
            *j = i + 1;
            return ch;
        }
    }
    *j = text.len();
    b'\t' as u16
}

fn number_u16(value: i32) -> Vec<u16> {
    to_u16(&value.to_string())
}

fn find_u16(haystack: &[u16], needle: u16, from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .iter()
        .position(|&c| c == needle)
        .map(|p| from + p)
}

fn letter_end(text: &[u16], at: usize) -> usize {
    if text[at] == b'\\' as u16 && at + 1 < text.len() && matches!(text[at + 1], 0x4E | 0x6E | 0x68)
    {
        return at + 2;
    }
    let ge = grapheme_end(text, at);
    let mut end = text[at + 1..ge]
        .iter()
        .position(|&c| c == b'{' as u16)
        .map_or(ge, |p| at + 1 + p);
    if end == text.len() || text[end] != b'{' as u16 {
        return end;
    }
    const MAX_BLOCKS: i32 = 16;
    let mut seen = text[at..end].to_vec();
    let mut window = 64usize;
    let mut blocks = 0;
    while end < text.len() && text[end] == b'{' as u16 {
        let mut from = end;
        while from < text.len() && text[from] == b'{' as u16 {
            let Some(shut) = find_u16(text, b'}' as u16, from + 1) else {
                return end;
            };
            blocks += 1;
            if blocks > MAX_BLOCKS {
                return end;
            }
            from = shut + 1;
        }
        let mut probe;
        let mut length;
        loop {
            let last = text.len().min(from + window);
            let stop = text[from..last]
                .iter()
                .position(|&c| c == b'{' as u16)
                .map_or(last, |p| from + p);
            probe = Vec::with_capacity(seen.len() + (stop - from));
            probe.extend_from_slice(&seen);
            probe.extend_from_slice(&text[from..stop]);
            length = grapheme_end(&probe, 0);
            if stop != last || last == text.len() || length + 2 <= probe.len() {
                break;
            }
            window = window.saturating_mul(2);
        }
        if length <= seen.len() {
            return end;
        }
        end = from + (length - seen.len());
        if length < probe.len() {
            return end;
        }
        seen = probe;
    }
    end
}

fn is_reading_mark(c: u16) -> bool {
    c == b'|' as u16 || c == 0xFF5C
}

fn hash_in(syl: &[u16]) -> Option<usize> {
    let mut at = None;
    let mut block = false;
    for (c, &ch) in syl.iter().enumerate() {
        if ch == b'{' as u16 {
            block = true;
        } else if ch == b'}' as u16 {
            block = false;
        } else if !block {
            if at.is_some() || (ch != b'#' as u16 && ch != 0xFF03) {
                return None;
            }
            at = Some(c);
        }
    }
    if block { None } else { at }
}

pub fn legacy_text_extent(measure: Option<KaraokeMeasure<'_>>, text: &[u16]) -> i32 {
    let mut x = measure.map_or(0, |f| f(text));
    if text.first() == Some(&(b' ' as u16)) {
        x += 4;
    }
    if text.last() == Some(&(b' ' as u16)) {
        x += 4;
    }
    x
}

pub fn legacy_atoi(text: &[u16]) -> i32 {
    let mut i = 0usize;
    while i < text.len() && (text[i] == b' ' as u16 || (9..=13).contains(&text[i])) {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'+' as u16 || text[i] == b'-' as u16) {
        negative = text[i] == b'-' as u16;
        i += 1;
    }
    let mut value = 0i64;
    while i < text.len() && (b'0' as u16..=b'9' as u16).contains(&text[i]) {
        value = (value * 10 + i64::from(text[i] - b'0' as u16)).min(i64::from(i32::MAX) + 1);
        i += 1;
    }
    if negative {
        value = -value;
    }
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[derive(Debug, Clone, Default)]
pub struct KaraokeLine {
    pub text: Vec<u16>,
    pub start_ms: i32,
    pub end_ms: i32,
}

#[derive(Debug, Clone, Default)]
struct Place {
    at: usize,
    number: Vec<u16>,
    cs: Option<i32>,
}

#[derive(Clone)]
pub struct AudioKaraoke {
    syls: Vec<Vec<u16>>,
    tags: Vec<Vec<u16>>,
    times: Vec<i32>,
    places: Vec<Place>,
    classes: KaraokeCharClass,
    readings_apart: bool,
    /// Where the selection starts, and the current syllable it reached.
    selection: Option<(i32, i32)>,
    pub current: i32,
    pub hover: i32,
    pub character: i32,
}

impl Default for AudioKaraoke {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioKaraoke {
    pub fn new() -> Self {
        Self {
            syls: Vec::new(),
            tags: Vec::new(),
            times: Vec::new(),
            places: Vec::new(),
            classes: KaraokeCharClass::ascii(),
            readings_apart: false,
            selection: None,
            current: 0,
            hover: -1,
            character: -1,
        }
    }

    /// Whether readings are kept out of the syllable's own text, as for a karaoke block of a `.hss`.
    pub const fn readings_apart(&self) -> bool {
        self.readings_apart
    }

    pub fn set_readings_apart(&mut self, apart: bool) {
        self.readings_apart = apart;
    }

    /// Selects from the syllable the selection started at to `syllable`, which becomes the current one.
    pub fn extend_selection(&mut self, syllable: i32) {
        self.selection = Some((self.selection_start(), syllable));
        self.current = syllable;
    }

    fn selection_start(&self) -> i32 {
        let reached_current = self.selection.filter(|&(_, to)| to == self.current);
        reached_current.map_or(self.current, |(from, _)| from)
    }

    /// The first and last selected syllables: the current one alone when no more are.
    pub fn selected(&self) -> (i32, i32) {
        let last = (self.count() - 1).max(0);
        let from = self.selection_start().clamp(0, last);
        let current = self.current.clamp(0, last);
        (from.min(current), from.max(current))
    }

    /// Whether syllable `i` is a highlight of the one before it.
    pub fn is_highlight(&self, i: i32) -> bool {
        i > 0 && hash_in(&self.sung(i)).is_some()
    }

    /// The reading of syllable `i`, when readings are kept apart.
    pub fn reading(&self, i: i32) -> Option<Vec<u16>> {
        if !self.readings_apart {
            return None;
        }
        let text = self.stripped(i);
        let bar = text.iter().position(|&c| is_reading_mark(c))?;
        Some(text[bar + 1..].to_vec())
    }

    /// The text of syllable `i` without its tags, and without its reading when those are kept apart.
    pub fn sung(&self, i: i32) -> Vec<u16> {
        let mut text = self.stripped(i);
        if self.readings_apart
            && let Some(bar) = text.iter().position(|&c| is_reading_mark(c))
        {
            text.truncate(bar);
        }
        text
    }

    fn take_reading(&mut self, i: usize) -> Vec<u16> {
        let syl = &mut self.syls[i];
        let mut block = false;
        let bar = syl.iter().position(|&c| {
            block = (block || c == b'{' as u16) && c != b'}' as u16;
            !block && is_reading_mark(c)
        });
        match bar {
            Some(bar) if self.readings_apart => syl.split_off(bar),
            _ => Vec::new(),
        }
    }

    fn put_reading(&mut self, i: usize, reading: &[u16]) {
        self.syls[i].extend_from_slice(reading);
    }

    fn new_place(syl: &[u16]) -> Place {
        let at = if syl.first() == Some(&(b'{' as u16)) && find_u16(syl, b'}' as u16, 1).is_some() {
            1
        } else {
            0
        };
        Place {
            at,
            number: Vec::new(),
            cs: None,
        }
    }

    fn insert_syllable(&mut self, at: usize, text: Vec<u16>, end_ms: i32) {
        self.places.insert(at, Self::new_place(&text));
        self.syls.insert(at, text);
        self.tags.insert(at, to_u16("k"));
        self.times.insert(at, end_ms);
    }

    fn erase_syllable(&mut self, at: usize) {
        self.syls.remove(at);
        self.tags.remove(at);
        self.times.remove(at);
        self.places.remove(at);
    }

    pub fn clear(&mut self) {
        self.selection = None;
        self.syls.clear();
        self.times.clear();
        self.tags.clear();
        self.places.clear();
    }

    pub fn split(
        &mut self,
        line: &KaraokeLine,
        auto_split: bool,
        rules: &KaraokeSplitRules<'_>,
        classes: &KaraokeCharClass,
    ) {
        self.clear();
        self.classes = classes.clone();
        self.hover = -1;
        self.character = -1;
        let text = &line.text;
        let textlow = lowered(text, classes);

        if has_karaoke_tag(&textlow) {
            self.split_tags(line, None);
            return;
        }

        let starts = if auto_split {
            karaoke_auto_split(text, rules, classes)
        } else {
            Vec::new()
        };
        if !starts.is_empty() {
            for s in 0..starts.len() {
                let end = starts.get(s + 1).copied().unwrap_or(text.len());
                self.syls.push(text[starts[s]..end].to_vec());
            }
        } else {
            // MUST KILL: sentinel " X" appended only to force the last split
            let mut low = Vec::with_capacity(textlow.len() + 2);
            low.extend_from_slice(&textlow);
            low.push(b' ' as u16);
            low.push(b'X' as u16);
            let end = low.len() - 1;
            let mut start = 0usize;
            let mut i = 0usize;
            while i < end {
                let mut previ = i.saturating_sub(1);
                let pch = next_char(&mut previ, &low);
                let ch = next_char(&mut i, &low);
                if (pch == b'\\' as u16 && ch == b'h' as u16)
                    || classes.is_space(ch)
                    || (pch == b'\\' as u16 && (ch == b'h' as u16 || ch == b'n' as u16))
                {
                    self.syls.push(wx_sub_string(text, start, i - 1));
                    start = i;
                }
            }
            if !self.syls.is_empty() && start < text.len() {
                self.syls.push(text[start..].to_vec());
            }
            if self.syls.is_empty() {
                self.syls.push(text.clone());
            }
        }

        let mut weights = Vec::with_capacity(self.syls.len());
        let mut total = 0i64;
        for syl in &self.syls {
            let w = i64::from(karaoke_weight(syl, classes).max(1));
            weights.push(w);
            total += w;
        }
        let dur = i64::from(line.end_ms) - i64::from(line.start_ms);
        let mut before = 0i64;
        for s in 0..self.syls.len() {
            self.tags.push(to_u16("k"));
            self.places.push(Self::new_place(&self.syls[s]));
            if s + 1 == self.syls.len() {
                self.times.push(line.end_ms);
                break;
            }
            before += weights[s];
            self.times.push(legacy_zero_it(
                (i64::from(line.start_ms) + dur * before / total) as i32,
            ));
        }
    }

    pub fn split_tags(&mut self, line: &KaraokeLine, mut carried: Option<&mut Vec<Vec<u16>>>) {
        self.clear();
        if let Some(ref mut c) = carried {
            self.tags = std::mem::take(c);
        }
        let len = line.text.len();
        let mut stime = line.start_ms;

        let pad = |syls: &Vec<Vec<u16>>,
                   times: &mut Vec<i32>,
                   tags: &mut Vec<Vec<u16>>,
                   places: &mut Vec<Place>| {
            while times.len() < syls.len() {
                times.push(line.end_ms);
            }
            while tags.len() < syls.len() {
                tags.push(to_u16("k"));
            }
            while places.len() < syls.len() {
                let idx = places.len();
                places.push(Self::new_place(&syls[idx]));
            }
            places.truncate(syls.len());
        };
        let carry = |syls: &Vec<Vec<u16>>,
                     tags: &mut Vec<Vec<u16>>,
                     carried: &mut Option<&mut Vec<Vec<u16>>>| {
            if let Some(c) = carried.as_deref_mut()
                && tags.len() > syls.len()
            {
                *c = tags.drain(syls.len()..).collect();
            }
        };

        // MUST KILL: sentinel "{" appended so text[i + 1] stays in range
        let mut text = Vec::with_capacity(len + 1);
        text.extend_from_slice(&line.text);
        text.push(b'{' as u16);

        let mut in_brackets = false;
        let mut last_start_bracket = 0usize;
        let mut kpart = false;
        let mut tagged = false;
        let mut res = Vec::<u16>::new();
        let mut kres = Vec::<u16>::new();

        for i in 0..len {
            let ch = text[i];
            let nch = text[i + 1];
            if i + 1 == len {
                res.push(ch);
                self.syls.push(res);
                if self.times.is_empty() {
                    self.times.push(line.end_ms);
                    self.tags.push(to_u16("k"));
                }
                pad(
                    &self.syls,
                    &mut self.times,
                    &mut self.tags,
                    &mut self.places,
                );
                carry(&self.syls, &mut self.tags, &mut carried);
                return;
            }
            if ch == b'{' as u16 {
                in_brackets = true;
            } else if ch == b'}' as u16 {
                in_brackets = false;
            }

            let kt = nch == b'k' as u16 && i + 2 < text.len() && text[i + 2] == b't' as u16;
            if in_brackets
                && ch == b'\\' as u16
                && (nch == b'k' as u16 || nch == b'K' as u16)
                && !kt
            {
                if tagged {
                    self.syls.push(wx_mid(&res, 0, last_start_bracket));
                    let drop = last_start_bracket.min(res.len());
                    res.drain(..drop);
                    last_start_bracket = 0;
                }
                tagged = true;
                self.places.push(Place {
                    at: res.len(),
                    number: Vec::new(),
                    cs: None,
                });
                kpart = true;
                continue;
            } else if kpart {
                if (nch == b'o' as u16 || nch == b'f' as u16) && ch == b'k' as u16 {
                    self.tags.push(vec![b'k' as u16, nch]);
                    continue;
                } else if ch == b'k' as u16 || ch == b'K' as u16 {
                    self.tags.push(vec![ch]);
                }
                if nch == b'}' as u16 || nch == b'\\' as u16 {
                    // MUST KILL: unsigned casts emulate 32-bit int wraparound
                    let cs = legacy_atoi(&kres);
                    stime = (stime as u32).wrapping_add((cs as u32).wrapping_mul(10)) as i32;
                    self.times.push(stime);
                    if let Some(p) = self.places.last_mut() {
                        p.number = kres.clone();
                        p.cs = Some(cs);
                    }
                    kres.clear();
                    kpart = false;
                    continue;
                }
                kres.push(nch);
            } else {
                res.push(ch);
                if nch == b'{' as u16 {
                    last_start_bracket = res.len();
                }
            }
        }
        pad(
            &self.syls,
            &mut self.times,
            &mut self.tags,
            &mut self.places,
        );
        carry(&self.syls, &mut self.tags, &mut carried);
    }

    pub fn assign(&mut self, syllables: Vec<Vec<u16>>, tags: Vec<Vec<u16>>, times: Vec<i32>) {
        self.syls = syllables;
        self.tags = tags;
        self.times = times;
        self.places = self.syls.iter().map(|s| Self::new_place(s)).collect();
        self.current = 0;
        self.hover = -1;
        self.character = -1;
    }

    pub fn text(&self, cur_start_ms: i32) -> Vec<u16> {
        let place_of = |i: usize| -> Place {
            self.places
                .get(i)
                .cloned()
                .unwrap_or_else(|| Self::new_place(&self.syls[i]))
        };
        let place_at = |i: usize| -> usize {
            self.places
                .get(i)
                .map_or_else(|| Self::new_place(&self.syls[i]).at, |p| p.at)
        };
        let tag_of = |i: usize| -> Vec<u16> {
            let diff = if i == 0 {
                self.times[i] - cur_start_ms
            } else {
                self.times[i] - self.times[i - 1]
            };
            let cs = diff / 10;
            let place = place_of(i);
            let mut out = Vec::new();
            out.push(b'\\' as u16);
            out.extend_from_slice(&self.tags[i]);
            if place.cs == Some(cs) && !place.number.is_empty() {
                out.extend_from_slice(&place.number);
            } else {
                out.extend_from_slice(&number_u16(cs));
            }
            out
        };

        let mut all = Vec::new();
        let mut ordered = true;
        let mut last = 0usize;
        for (i, syl) in self.syls.iter().enumerate() {
            let wanted = all.len() + place_at(i);
            ordered = ordered && wanted >= last;
            last = wanted;
            all.extend_from_slice(syl);
        }
        let mut order: Vec<(usize, usize)> = Vec::new();
        if !ordered {
            let mut base = 0usize;
            for (i, syl) in self.syls.iter().enumerate() {
                order.push((base + place_at(i), i));
                base += syl.len();
            }
            order.sort_by_key(|&(pos, _)| pos);
        }

        let mut scanned = 0usize;
        let mut open: Option<usize> = None;
        let mut shut: Option<usize> = None;
        let last_shut = all.iter().rposition(|&c| c == b'}' as u16);
        let mut text = Vec::with_capacity(all.len() + self.syls.len() * 6);
        let mut from = 0usize;
        let mut base = 0usize;
        for k in 0..self.syls.len() {
            let (i, wanted) = if ordered {
                (k, base + place_at(k))
            } else {
                (order[k].1, order[k].0)
            };
            base += self.syls[k].len();
            let tag = tag_of(i);
            let mut at = wanted.clamp(from, all.len());
            while scanned < at {
                if all[scanned] == b'{' as u16 {
                    open = Some(scanned);
                } else if all[scanned] == b'}' as u16 {
                    shut = Some(scanned);
                }
                scanned += 1;
            }
            let mut inside = open.is_some_and(|o| shut.is_none_or(|s| s < o));
            if inside && last_shut.is_none_or(|ls| ls < at) {
                inside = false;
                at = open.unwrap().max(from);
            }
            text.extend_from_slice(&all[from..at]);
            if inside {
                text.extend_from_slice(&tag);
            } else {
                text.push(b'{' as u16);
                text.extend_from_slice(&tag);
                text.push(b'}' as u16);
            }
            from = at;
        }
        text.extend_from_slice(&all[from..]);
        text
    }

    pub fn join(&mut self, i: i32) -> bool {
        if i < 0 || (i as usize) + 1 >= self.syls.len() {
            return false;
        }
        let at = i as usize;
        let mut reading = self.take_reading(at);
        let second_reading = self.take_reading(at + 1);
        let skipped = usize::from(!reading.is_empty());
        reading.extend_from_slice(second_reading.get(skipped..).unwrap_or_default());
        let mut joined = Vec::with_capacity(self.syls[at].len() + self.syls[at + 1].len());
        joined.extend_from_slice(&self.syls[at]);
        joined.extend_from_slice(&self.syls[at + 1]);
        let mut place = self.places[at].at;
        let second = hash_in(&self.syls[at + 1]);
        let first = if second.is_some() {
            None
        } else {
            hash_in(&self.syls[at])
        };
        if let Some(drop) = second.map(|s| self.syls[at].len() + s).or(first) {
            joined.remove(drop);
            if place > drop {
                place -= 1;
            }
        }
        let mut out = Vec::with_capacity(joined.len());
        let mut removed = 0usize;
        let mut moved = None;
        let mut c = 0usize;
        while c < joined.len() {
            if joined[c] == b'{' as u16 && c + 1 < joined.len() && joined[c + 1] == b'}' as u16 {
                if place == c + 1 {
                    moved = Some(c - removed);
                } else if place >= c + 2 {
                    removed += 2;
                }
                c += 2;
                continue;
            }
            out.push(joined[c]);
            c += 1;
        }
        self.places[at].at = moved.unwrap_or(place - removed);
        self.syls[at] = out;
        self.put_reading(at, &reading);
        self.times[at] = self.times[at + 1];
        self.erase_syllable(at + 1);
        true
    }

    pub fn letters(&self, i: i32, nletters: i32) -> (Vec<u16>, Vec<u16>) {
        let syl = &self.syls[i as usize];
        if nletters == 0 {
            return (Vec::new(), syl.clone());
        }
        let mut block = false;
        let mut counter = 0;
        let mut c = 0usize;
        while c < syl.len() {
            if counter == nletters {
                return (syl[..c].to_vec(), syl[c..].to_vec());
            }
            let ch = syl[c];
            if ch == b'{' as u16 {
                block = true;
            } else if ch == b'}' as u16 {
                block = false;
            } else if !block {
                counter += 1;
                c = letter_end(syl, c);
                continue;
            }
            c += 1;
        }
        let mut after = syl.len();
        block = false;
        for (idx, &ch) in syl.iter().enumerate() {
            if ch == b'{' as u16 {
                block = true;
            } else if ch == b'}' as u16 {
                block = false;
            } else if !block {
                after = idx + 1;
            }
        }
        (syl[..after].to_vec(), syl[after..].to_vec())
    }

    pub fn stripped(&self, i: i32) -> Vec<u16> {
        let syl = &self.syls[i as usize];
        let mut block = false;
        let mut out = Vec::new();
        for &ch in syl {
            if ch == b'{' as u16 {
                block = true;
            } else if ch == b'}' as u16 {
                block = false;
            } else if !block {
                out.push(ch);
            }
        }
        // MUST KILL: an unclosed "{" appends the whole syllable again
        if block && syl.len() > 1 {
            out.extend_from_slice(syl);
        }
        out
    }

    fn cut_syllable(
        &mut self,
        i: usize,
        first: Vec<u16>,
        second: Vec<u16>,
        boundary: i32,
        reading: &[u16],
    ) {
        let reads_second = !second.is_empty();
        if self.places[i].at >= first.len() {
            self.places[i].at = 0;
        }
        self.syls[i] = first;
        let end_ms = self.times[i];
        self.insert_syllable(i + 1, second, end_ms);
        self.times[i] = boundary;
        self.put_reading(i + usize::from(reads_second), reading);
    }

    pub fn split_syllable(&mut self, i: i32, nletters: i32, cur_start_ms: i32) -> bool {
        if i < 0 || i >= self.count() || self.syls[i as usize].is_empty() {
            return false;
        }
        let reading = self.take_reading(i as usize);
        let (first, second) = self.letters(i, nletters);
        let (start, end) = self.syllable_times(i, cur_start_ms);
        let w1 = i64::from(karaoke_weight(&first, &self.classes).max(1));
        let w2 = i64::from(karaoke_weight(&second, &self.classes).max(1));
        let boundary =
            legacy_zero_it(start + ((i64::from(end) - i64::from(start)) * w1 / (w1 + w2)) as i32);
        self.cut_syllable(i as usize, first, second, boundary, &reading);
        true
    }

    pub fn split_at(&mut self, i: i32, ms: i32, cur_start_ms: i32) -> bool {
        if i < 0 || i >= self.count() {
            return false;
        }
        let (start, end) = self.syllable_times(i, cur_start_ms);
        let boundary = legacy_zero_it(ms);
        if boundary <= start || boundary >= end {
            return false;
        }
        let reading = self.take_reading(i as usize);
        let text = self.stripped(i);
        let mut at = 0usize;
        let mut count = 0;
        let mut total = 0;
        while at < text.len() {
            let next = letter_end(&text, at);
            if karaoke_weight(&text[at..next], &self.classes) > 0 {
                total += 1;
            }
            at = next;
            count += 1;
        }
        let span = i64::from(end) - i64::from(start);
        let target =
            ((i64::from(total) * i64::from(boundary - start) * 2 + span) / (span * 2)) as i32;
        let mut nletters = 0;
        if target >= total {
            nletters = count;
        } else if target > 0 {
            let mut seen = 0;
            let mut pos = 0usize;
            while nletters < count && seen < target {
                let next = letter_end(&text, pos);
                if karaoke_weight(&text[pos..next], &self.classes) > 0 {
                    seen += 1;
                }
                pos = next;
                nletters += 1;
            }
            while nletters < count {
                let next = letter_end(&text, pos);
                if karaoke_weight(&text[pos..next], &self.classes) > 0 {
                    break;
                }
                pos = next;
                nletters += 1;
            }
        }
        let (first, second) = self.letters(i, nletters);
        self.cut_syllable(i as usize, first, second, boundary, &reading);
        true
    }

    pub fn move_start(&mut self, old_start_ms: i32, new_start_ms: i32) {
        if self.syls.is_empty() || old_start_ms == new_start_ms {
            return;
        }
        let lead_empty = self.stripped(0).is_empty();
        if new_start_ms < old_start_ms {
            if !lead_empty {
                self.insert_syllable(0, Vec::new(), old_start_ms);
                self.current += 1;
            }
            return;
        }
        let lead_before = self.times[0] - old_start_ms;
        for t in &mut self.times {
            *t = (*t).max(new_start_ms);
        }
        if self.syls.len() > 1 && lead_empty && lead_before > 0 && self.times[0] == new_start_ms {
            self.erase_syllable(0);
            self.current = (self.current - 1).max(0);
        }
    }

    pub fn move_syllable_end(
        &mut self,
        i: i32,
        delta_ms: i32,
        shift_following: bool,
        cur_start_ms: i32,
    ) -> bool {
        let last = self.count() - 1;
        if i < 0 || i >= last {
            return false;
        }
        let end = |j: i32| -> i32 {
            if j < 0 {
                cur_start_ms
            } else {
                self.times[j as usize]
            }
        };
        let moved = if shift_following { last - 1 } else { i };
        let delta = if delta_ms > 0 {
            delta_ms.min(end(moved + 1) - end(moved))
        } else {
            delta_ms.max(end(i - 1) - end(i))
        };
        if delta == 0 {
            return false;
        }
        for j in i..=moved {
            self.times[j as usize] += delta;
        }
        true
    }

    pub fn switch_long_to_kf(&mut self, threshold_ms: i32, cur_start_ms: i32) -> bool {
        let mut long_ones = Vec::new();
        let mut any_k = false;
        let k_tag = to_u16("k");
        let kf_tag = to_u16("kf");
        for i in 0..self.count() {
            let (start, end) = self.syllable_times(i, cur_start_ms);
            let tag = &self.tags[i as usize];
            if end - start >= threshold_ms && (tag == &k_tag || tag == &kf_tag) {
                long_ones.push(i as usize);
                if tag == &k_tag {
                    any_k = true;
                }
            }
        }
        let target = if any_k { kf_tag } else { k_tag };
        for i in &long_ones {
            self.tags[*i] = target.clone();
        }
        !long_ones.is_empty()
    }

    pub fn split_at_cursor(
        &mut self,
        view: &AudioView,
        cursor_x: Option<i32>,
        pointer_over: bool,
        line_start_ms: i32,
    ) -> bool {
        if self.count() <= 0 {
            return false;
        }
        let mut under = -1;
        let mut ms = 0;
        if let Some(x) = cursor_x
            && view.has_source()
        {
            ms = view.ms_at_x(i64::from(x));
            for i in 0..self.count() {
                let (start, end) = self.syllable_times(i, line_start_ms);
                if ms > start && ms < end {
                    under = i;
                    break;
                }
            }
        }
        if pointer_over && self.hover >= 0 && self.character >= 0 && self.hover < self.count() {
            let hover = self.hover;
            let character = self.character;
            let split = self.split_syllable(hover, character, line_start_ms);
            if split {
                self.current = hover;
            }
            self.hover = -1;
            self.character = -1;
            split
        } else if under >= 0 {
            let split = self.split_at(under, ms, line_start_ms);
            if split {
                self.current = under + 1;
            }
            split
        } else {
            let i = self.current.clamp(0, self.count() - 1);
            let (start, end) = self.syllable_times(i, line_start_ms);
            let split = self.split_at(i, start + (end - start) / 2, line_start_ms);
            if split {
                self.current = i + 1;
            }
            split
        }
    }

    pub fn apply_lead_in_shift(
        &mut self,
        committed_before: i32,
        committed_after: i32,
        several_selected: bool,
    ) -> bool {
        if self.count() <= 0 || committed_after == committed_before {
            return false;
        }
        if !several_selected {
            self.move_start(committed_before, committed_after);
            return true;
        }
        let by = committed_after - committed_before;
        for time in &mut self.times {
            *time += by;
        }
        false
    }

    pub fn text_utf8(&self, cur_start_ms: i32) -> Vec<u8> {
        from_u16(&self.text(cur_start_ms)).into_bytes()
    }

    pub fn syllable_times(&self, i: i32, cur_start_ms: i32) -> (i32, i32) {
        let start = if i < 1 {
            cur_start_ms
        } else {
            self.times[(i - 1) as usize]
        };
        (start, self.times[i as usize])
    }

    pub fn visible_times(&self, i: i32, cur_start_ms: i32, cur_end_ms: i32) -> (i32, i32) {
        let start = if i < 1 {
            cur_start_ms
        } else {
            self.times[(i - 1) as usize]
        };
        let end = if (i as usize) + 1 < self.times.len() {
            self.times[(i + 1) as usize]
        } else {
            cur_end_ms
        };
        (start, end)
    }

    pub fn boundary_at(&self, x: i32, view: &AudioView) -> i32 {
        for (i, &t) in self.times.iter().enumerate().take(self.syls.len()) {
            if (x as f32 - view.x_at_ms(i64::from(t))).abs() < 6.0 {
                return i as i32;
            }
        }
        -1
    }

    pub fn syllable_at(&self, x: i32, view: &AudioView, cur_start_ms: i32) -> i32 {
        for i in 0..self.syls.len() {
            let from = if i == 0 {
                cur_start_ms
            } else {
                self.times[i - 1]
            };
            if (x + 2) as f32 > view.x_at_ms(i64::from(from))
                && (x - 2) as f32 <= view.x_at_ms(i64::from(self.times[i]))
                && (x - 2) as f32 != view.x_at_ms(i64::from(self.times[i]))
            {
                return i as i32;
            }
        }
        -1
    }

    pub fn letter_at(
        &self,
        x: i32,
        view: &AudioView,
        cur_start_ms: i32,
        measure: Option<KaraokeMeasure<'_>>,
    ) -> Option<(i32, i32)> {
        let syl = self.syllable_at(x, view, cur_start_ms);
        if syl < 0 {
            return None;
        }
        let text = self.sung(syl);
        let tw = legacy_text_extent(measure, &text);
        let (s_ms, e_ms) = self.syllable_times(syl, cur_start_ms);
        let start = view.x_at_ms(i64::from(s_ms)) as i32;
        let end = view.x_at_ms(i64::from(e_ms)) as i32;
        let mut center = start + (((end - start) - tw) / 2);
        let mut letter = 0;
        let mut at = 0usize;
        while at < text.len() {
            let next = letter_end(&text, at);
            let lw = legacy_text_extent(measure, &text[at..next]);
            center += lw / 2;
            if x < center {
                return Some((syl, letter));
            }
            center += lw / 2;
            at = next;
            letter += 1;
        }
        Some((syl, letter))
    }

    pub fn split_point_at(
        &self,
        x: i32,
        view: &AudioView,
        cur_start_ms: i32,
        measure: Option<KaraokeMeasure<'_>>,
    ) -> Option<(i32, i32)> {
        let letter = self.letter_at(x, view, cur_start_ms, measure)?;
        if letter.0 != self.current || (self.readings_apart && self.is_highlight(letter.0)) {
            return None;
        }
        let width = legacy_text_extent(measure, &self.sung(self.current));
        let (s_ms, e_ms) = self.syllable_times(self.current, cur_start_ms);
        let left = view.x_at_ms(i64::from(s_ms)) as i32;
        let right = view.x_at_ms(i64::from(e_ms)) as i32;
        let from = left + ((right - left) - width) / 2;
        if x < from - 2 || x > from + width + 2 {
            return None;
        }
        Some(letter)
    }

    pub fn count(&self) -> i32 {
        self.syls.len() as i32
    }

    pub fn syllables(&self) -> &[Vec<u16>] {
        &self.syls
    }

    pub fn tags(&self) -> &[Vec<u16>] {
        &self.tags
    }

    pub fn times(&self) -> &[i32] {
        &self.times
    }

    pub fn times_mut(&mut self) -> &mut [i32] {
        &mut self.times
    }
}

impl KaraokeMousePort for AudioKaraoke {
    fn count(&self) -> i32 {
        AudioKaraoke::count(self)
    }

    fn times(&self) -> &[i32] {
        AudioKaraoke::times(self)
    }

    fn times_mut(&mut self) -> &mut [i32] {
        AudioKaraoke::times_mut(self)
    }

    fn current(&self) -> i32 {
        self.current
    }

    fn set_current(&mut self, current: i32) {
        self.current = current;
    }

    fn set_hover(&mut self, hover: i32) {
        self.hover = hover;
    }

    fn hover(&self) -> i32 {
        self.hover
    }

    fn character(&self) -> i32 {
        self.character
    }

    fn set_character(&mut self, character: i32) {
        self.character = character;
    }

    fn boundary_at(&self, x: i32, view: &AudioView) -> i32 {
        AudioKaraoke::boundary_at(self, x, view)
    }

    fn syllable_at(&self, x: i32, view: &AudioView, start_ms: i32) -> i32 {
        AudioKaraoke::syllable_at(self, x, view, start_ms)
    }

    fn syllable_times(&self, syllable: i32, start_ms: i32) -> (i32, i32) {
        AudioKaraoke::syllable_times(self, syllable, start_ms)
    }

    fn join(&mut self, boundary: i32) -> bool {
        AudioKaraoke::join(self, boundary)
    }

    fn split_point_at(
        &self,
        x: i32,
        view: &AudioView,
        start_ms: i32,
        measure: Option<&dyn Fn(&[u16]) -> i32>,
    ) -> Option<(i32, i32)> {
        AudioKaraoke::split_point_at(self, x, view, start_ms, measure)
    }

    fn split_syllable(&mut self, syllable: i32, character: i32, start_ms: i32) -> bool {
        AudioKaraoke::split_syllable(self, syllable, character, start_ms)
    }

    fn move_start(&mut self, from_ms: i32, to_ms: i32) {
        AudioKaraoke::move_start(self, from_ms, to_ms);
    }
}

pub fn karaoke_letter_end(text: &[u16], at: usize) -> usize {
    if at < text.len() {
        letter_end(text, at)
    } else {
        text.len()
    }
}

pub fn karaoke_grapheme_prefix(text: &[u16], graphemes: i32) -> usize {
    let mut at = 0usize;
    let mut g = 0;
    while g < graphemes && at < text.len() {
        at = letter_end(text, at);
        g += 1;
    }
    at
}

fn karaoke_piece_end(text: &[u16], from: usize, tags: i32, most: i64) -> Option<usize> {
    let tag_at = |i: usize| -> bool {
        i + 1 < text.len()
            && text[i] == b'\\' as u16
            && (text[i + 1] == b'k' as u16 || text[i + 1] == b'K' as u16)
            && !(text[i + 1] == b'k' as u16 && i + 2 < text.len() && text[i + 2] == b't' as u16)
    };
    let mut in_brackets = false;
    let mut seen = 0i64;
    for (i, &ch) in text.iter().enumerate().skip(from) {
        if ch == b'{' as u16 {
            if !in_brackets && i > from && seen >= i64::from(tags) && tag_at(i + 1) {
                return Some(i);
            }
            in_brackets = true;
        } else if ch == b'}' as u16 {
            in_brackets = false;
        } else if in_brackets && tag_at(i) {
            seen += 1;
            if seen > most {
                return None;
            }
        }
    }
    Some(text.len())
}

pub fn karaoke_keep_syllables(
    text: &[u16],
    old_start_ms: i32,
    new_start_ms: i32,
    end_ms: i32,
    piece_tags: i32,
) -> Option<Vec<u16>> {
    if old_start_ms == new_start_ms || !has_karaoke_tag(&lowered(text, &KaraokeCharClass::ascii()))
    {
        return None;
    }
    if let Some(open) = text.iter().rposition(|&c| c == b'{' as u16)
        && find_u16(text, b'}' as u16, open).is_none()
    {
        let rest = &text[open..];
        let mut i = 0;
        while let Some(pos) = find_u16(rest, b'\\' as u16, i) {
            if pos + 1 < rest.len()
                && (rest[pos + 1] == b'k' as u16 || rest[pos + 1] == b'K' as u16)
            {
                return None;
            }
            i = pos + 1;
        }
    }
    // MUST KILL: at least 2 tags so the first piece's lead syllable is never its only one
    let piece_tags = piece_tags.max(2);
    let most = i64::from(piece_tags.max(1024)) * 16;
    let mut out = Vec::with_capacity(text.len());
    let mut read = old_start_ms;
    let mut written = new_start_ms;
    let mut carried = Vec::new();
    let mut from = 0usize;
    while from < text.len() {
        let to = karaoke_piece_end(text, from, piece_tags, most)?;
        let mut karaoke = AudioKaraoke::new();
        karaoke.split_tags(
            &KaraokeLine {
                text: text[from..to].to_vec(),
                start_ms: read,
                end_ms,
            },
            Some(&mut carried),
        );
        read = *karaoke.times().last().unwrap();
        if from == 0 {
            karaoke.move_start(old_start_ms, new_start_ms);
        } else {
            for t in karaoke.times_mut() {
                *t = (*t).max(new_start_ms);
            }
        }
        out.extend_from_slice(&karaoke.text(written));
        written = *karaoke.times().last().unwrap();
        from = to;
    }
    Some(out)
}

pub fn karaoke_keep_syllables_utf8(
    bytes: &[u8],
    old_start_ms: i32,
    new_start_ms: i32,
    end_ms: i32,
) -> Option<Vec<u8>> {
    let s = std::str::from_utf8(bytes).ok()?;
    let kept = karaoke_keep_syllables(&to_u16(s), old_start_ms, new_start_ms, end_ms, 1024)?;
    Some(from_u16(&kept).into_bytes())
}

pub fn legacy_karaoke_zoom(on: bool, slider: i32, last_horizontal_zoom: &mut i32) -> i32 {
    if on {
        *last_horizontal_zoom = slider;
        return (*last_horizontal_zoom - 20).max(30);
    }
    if *last_horizontal_zoom > -1 {
        return *last_horizontal_zoom;
    }
    (slider + 20).min(70)
}

#[derive(Debug, Clone, Default)]
pub struct AudioKaraokeMarks {
    pub times: Vec<i32>,
    pub stripped: Vec<Vec<u16>>,
    /// The readings row's texts, when it is shown.
    pub readings: Option<Vec<Vec<u16>>>,
    pub highlights: Vec<bool>,
    pub selected: (i32, i32),
    pub current: i32,
    pub hover: i32,
    pub character: i32,
    pub cur_start_ms: i32,
    pub played: i32,
}

impl AudioKaraokeMarks {
    pub fn new() -> Self {
        Self {
            times: Vec::new(),
            stripped: Vec::new(),
            readings: None,
            highlights: Vec::new(),
            selected: (0, 0),
            current: 0,
            hover: -1,
            character: -1,
            cur_start_ms: 0,
            played: 0,
        }
    }
}

pub fn karaoke_label_measure(
    text_width: &dyn Fn(AudioShapeFont, &str) -> i32,
    text: &[u16],
) -> i32 {
    let Some(first) = text.iter().position(|&c| c != b' ' as u16) else {
        return 0;
    };
    let last = text.iter().rposition(|&c| c != b' ' as u16).unwrap();
    let utf8 = from_u16(&text[first..=last]);
    text_width(AudioShapeFont::CurrentSyllable, &utf8)
}

const HIGHLIGHT_INSET: f32 = 8.0;

/// The height of the syllable bar, with the readings row under it when that is shown.
pub const fn karaoke_rows_height(with_readings: bool) -> i32 {
    KARAOKE_ROW_HEIGHT
        + if with_readings {
            READINGS_ROW_HEIGHT
        } else {
            0
        }
}

pub fn karaoke_shapes(
    out: &mut Vec<AudioShape>,
    view: &AudioView,
    line_start: i64,
    marks: &AudioKaraokeMarks,
    measure: Option<KaraokeMeasure<'_>>,
    options: &AudioDisplayOptions,
) {
    let h = view.height();
    let row = KARAOKE_ROW_HEIGHT as f32;
    let rows = karaoke_rows_height(marks.readings.is_some()) as f32;
    let push_line =
        |out: &mut Vec<AudioShape>, x1: f32, y1: f32, x2: f32, y2: f32, colour: u32, width: f32| {
            out.push(AudioShape {
                kind: AudioShapeKind::Line,
                colour,
                x1,
                y1,
                x2,
                y2,
                width,
                ..AudioShape::default()
            });
        };
    let push_fill = |out: &mut Vec<AudioShape>, x1: f32, y1: f32, x2: f32, y2: f32, colour: u32| {
        out.push(AudioShape {
            kind: AudioShapeKind::Fill,
            colour,
            x1,
            y1,
            x2,
            y2,
            ..AudioShape::default()
        });
    };
    let push_frame = |out: &mut Vec<AudioShape>, l: f32, t: f32, r: f32, b: f32, colour: u32| {
        if (colour >> 24) == 0 {
            return;
        }
        push_fill(out, l, t, r, t + 1.0, colour);
        push_fill(out, l, b - 1.0, r, b, colour);
        push_fill(out, l, t + 1.0, l + 1.0, b - 1.0, colour);
        push_fill(out, r - 1.0, t + 1.0, r, b - 1.0, colour);
    };

    let mut karstart = line_start as i32;
    for j in 0..marks.times.len() {
        let acsyl = marks.stripped.get(j).map(Vec::as_slice).unwrap_or(&[]);
        let current = j as i32 == marks.current;
        let selected = current || (marks.selected.0..=marks.selected.1).contains(&(j as i32));
        let inset = if marks.highlights.get(j).copied().unwrap_or(false) {
            HIGHLIGHT_INSET
        } else {
            1.0
        };
        let xx = view.x_at_ms(i64::from(marks.times[j]));
        if xx >= 0.0 {
            push_line(
                out,
                xx,
                rows,
                xx,
                h as f32,
                options.syllable_boundaries,
                1.0,
            );
        }
        let l = (karstart + 1) as f32;
        let r = xx - 1.0;
        if r > l {
            push_fill(
                out,
                l,
                inset,
                r,
                row - inset,
                if selected {
                    options.current_syllable
                } else {
                    options.syllable_box
                },
            );
            push_frame(
                out,
                l,
                inset,
                r,
                row - inset,
                if current {
                    options.current_syllable_edge
                } else {
                    options.syllable_box_edge
                },
            );
        }
        let reading = marks.readings.as_ref().and_then(|readings| readings.get(j));
        if let Some(reading) = reading.filter(|reading| !reading.is_empty()) {
            out.push(AudioShape {
                kind: AudioShapeKind::Text,
                colour: if (j as i32) < marks.played {
                    options.syllable_done
                } else {
                    options.syllable_label
                },
                x1: karstart as f32,
                y1: row,
                x2: xx,
                y2: rows,
                text: from_u16(reading),
                font: AudioShapeFont::Syllable,
                align: AudioShapeAlign::Center,
                ..AudioShape::default()
            });
        }
        if !acsyl.is_empty() {
            out.push(AudioShape {
                kind: AudioShapeKind::Text,
                colour: if (j as i32) < marks.played {
                    options.syllable_done
                } else {
                    options.syllable_label
                },
                x1: karstart as f32,
                y1: 0.0,
                x2: xx,
                y2: row,
                text: from_u16(acsyl),
                font: if current {
                    AudioShapeFont::CurrentSyllable
                } else {
                    AudioShapeFont::Syllable
                },
                align: AudioShapeAlign::Center,
                ..AudioShape::default()
            });
            if current && marks.character >= 0 && marks.hover == marks.current {
                let fw = legacy_text_extent(measure, acsyl);
                let fwl = if marks.character == 0 {
                    0
                } else {
                    let p = karaoke_grapheme_prefix(acsyl, marks.character);
                    legacy_text_extent(measure, &acsyl[..p])
                };
                let from = if j == 0 {
                    marks.cur_start_ms
                } else {
                    marks.times[j - 1]
                };
                let start = view.x_at_ms(i64::from(from)) as i32;
                let end = view.x_at_ms(i64::from(marks.times[j])) as i32;
                let c = start + ((end - start - fw) / 2);
                push_line(
                    out,
                    (c + fwl) as f32,
                    4.0,
                    (c + fwl) as f32,
                    row - 4.0,
                    options.current_syllable_edge,
                    1.0,
                );
            }
        }
        if current {
            let l = (karstart + 2) as f32;
            let r = xx - 2.0;
            let t = rows + 1.0;
            let b = (h - 2) as f32;
            push_line(out, l, t, l, b, options.syllable_text, 1.0);
            push_line(out, l, b, r, b, options.syllable_text, 1.0);
            push_line(out, r, b, r, t, options.syllable_text, 1.0);
            push_line(out, r, t, l, t, options.syllable_text, 1.0);
        }
        karstart = xx as i32;
    }
}

pub fn karaoke_overlay(marks: AudioKaraokeMarks) -> KaraokeOverlayFn {
    Arc::new(move |out, view, line_start, text_width, options| {
        let measure = |text: &[u16]| karaoke_label_measure(text_width, text);
        karaoke_shapes(out, view, line_start, &marks, Some(&measure), options);
    })
}

pub fn karaoke_syllables_played(end_times: &[i32], playing_ms: Option<f64>) -> i32 {
    let Some(ms) = playing_ms else {
        return 0;
    };
    end_times.partition_point(|&t| f64::from(t) <= ms) as i32
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Arc;

    use serde_json::{Map, Value, json};

    use super::*;

    use crate::karaoke_split::ascii_punct;

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 16);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    fn seven_pixels(text: &[u16]) -> i32 {
        (text.len() as i32) * 7
    }

    fn strings(values: &[Vec<u16>]) -> Vec<String> {
        values.iter().map(|v| from_u16(v)).collect()
    }

    fn split_helper(
        text: &str,
        start: i32,
        end: i32,
        auto_split: bool,
        every_n: bool,
    ) -> AudioKaraoke {
        let mut k = AudioKaraoke::new();
        k.split(
            &KaraokeLine {
                text: to_u16(text),
                start_ms: start,
                end_ms: end,
            },
            auto_split,
            &KaraokeSplitRules {
                every_n,
                ..KaraokeSplitRules::default()
            },
            &KaraokeCharClass::ascii(),
        );
        k
    }

    struct Case {
        name: String,
        text: String,
        tl: String,
        start: i32,
        end: i32,
        auto_split: bool,
        every_n: bool,
        ops: Vec<String>,
    }

    fn read_cases(path: &Path) -> Vec<Case> {
        let content = std::fs::read_to_string(path).expect("karaoke-cases.txt");
        let mut cases = Vec::<Case>::new();
        for raw_line in content.lines() {
            let line = raw_line.trim_end_matches('\r');
            let (op, rest) = match line.find(' ') {
                Some(idx) => (&line[..idx], &line[idx + 1..]),
                None => (line, ""),
            };
            match op {
                "case" => cases.push(Case {
                    name: rest.to_string(),
                    text: String::new(),
                    tl: String::new(),
                    start: 0,
                    end: 0,
                    auto_split: false,
                    every_n: false,
                    ops: Vec::new(),
                }),
                "text" => cases.last_mut().unwrap().text = rest.to_string(),
                "tl" => cases.last_mut().unwrap().tl = rest.to_string(),
                "times" => {
                    let mut it = rest.split_whitespace();
                    let c = cases.last_mut().unwrap();
                    c.start = it.next().unwrap().parse().unwrap();
                    c.end = it.next().unwrap().parse().unwrap();
                }
                "auto" => cases.last_mut().unwrap().auto_split = rest == "1",
                "everyn" => cases.last_mut().unwrap().every_n = rest == "1",
                "end" | "" => {}
                _ => cases.last_mut().unwrap().ops.push(line.to_string()),
            }
        }
        cases
    }

    fn state_json(k: &AudioKaraoke, cur_start: i32) -> Map<String, Value> {
        let mut out = Map::new();
        let syls: Vec<Value> = (0..k.count())
            .map(|i| Value::String(from_u16(&k.syllables()[i as usize])))
            .collect();
        let stripped: Vec<Value> = (0..k.count())
            .map(|i| Value::String(from_u16(&k.stripped(i))))
            .collect();
        let tags: Vec<Value> = k
            .tags()
            .iter()
            .map(|t| Value::String(from_u16(t)))
            .collect();
        let times: Vec<Value> = k.times().iter().map(|&t| json!(t)).collect();
        out.insert("stripped".into(), Value::Array(stripped));
        out.insert("syls".into(), Value::Array(syls));
        out.insert("tags".into(), Value::Array(tags));
        out.insert("text".into(), Value::String(from_u16(&k.text(cur_start))));
        out.insert("times".into(), Value::Array(times));
        out
    }

    struct Departure {
        state: Map<String, Value>,
        result: Option<Value>,
    }

    fn departures() -> BTreeMap<(&'static str, &'static str), Departure> {
        let obj = |v: Value| match v {
            Value::Object(m) => m,
            _ => unreachable!(),
        };
        let mut t = BTreeMap::new();
        t.insert(
            ("k-unclosed-end", "split"),
            Departure {
                state: obj(json!({"times": [200, 1000], "text": "{\\k20}ka{\\k80}{0"})),
                result: None,
            },
        );
        t.insert(
            ("kf-ko-K", "splitsyl 1 1"),
            Departure {
                state: obj(json!({
                    "syls": ["kara", "{}o", "", "{}ke"],
                    "stripped": ["kara", "o", "", "ke"],
                    "text": "{\\kf50}kara{\\K25}o{\\k25}{\\k40}ke"
                })),
                result: None,
            },
        );
        t.insert(
            ("letters-quirk", "letters 0 2"),
            Departure {
                state: Map::new(),
                result: Some(json!(["{}ka", ""])),
            },
        );
        t.insert(
            ("letters-quirk", "letters 1 2"),
            Departure {
                state: Map::new(),
                result: Some(json!(["{}ra", ""])),
            },
        );
        t.insert(
            ("k-with-tags", "split"),
            Departure {
                state: obj(
                    json!({"text": "{\\k20\\fs20}ka{\\fs30\\k30}ra{\\k10}{\\i1}o{\\k40}ke{\\i0}"}),
                ),
                result: None,
            },
        );
        t.insert(
            ("k-with-tags", "splitsyl 0 2"),
            Departure {
                state: obj(json!({
                    "times": [240, 600, 1000],
                    "text": "{\\k24\\fs20}ka{\\k36\\fs30}ra{\\i1}o{\\k40}ke{\\i0}"
                })),
                result: None,
            },
        );
        t.insert(
            ("k-leading-text", "split"),
            Departure {
                state: obj(json!({"text": "ab{\\k20}cd{\\k30}ef"})),
                result: None,
            },
        );
        t.insert(
            ("k-leading-text", "splitsyl 0 1"),
            Departure {
                state: obj(
                    json!({"times": [550, 700, 1000], "text": "{\\k5}a{\\k15}b{}cd{\\k30}ef"}),
                ),
                result: None,
            },
        );
        t.insert(
            ("k-drawing", "split"),
            Departure {
                state: obj(json!({"text": "{\\k20\\p1}m 0 0 l 10 0 10 10{\\p0\\k30}ra"})),
                result: None,
            },
        );
        t.insert(
            ("k-drawing", "splitsyl 0 3"),
            Departure {
                state: obj(json!({
                    "times": [30, 200, 500],
                    "text": "{\\k3\\p1}m 0{\\k17} 0 l 10 0 10 10{\\p0\\k30}ra"
                })),
                result: None,
            },
        );
        t.insert(
            ("k-split-end", "splitsyl 0 2"),
            Departure {
                state: obj(json!({
                    "syls": ["{}ka", ""],
                    "times": [130, 200],
                    "stripped": ["ka", ""],
                    "text": "{\\k13}ka{\\k7}"
                })),
                result: None,
            },
        );
        t.insert(
            ("k-split-end", "splitsyl 0 0"),
            Departure {
                state: obj(json!({
                    "syls": ["", "{}ka", ""],
                    "times": [40, 130, 200],
                    "stripped": ["", "ka", ""],
                    "text": "{\\k4}{\\k9}ka{\\k7}"
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-kara", "split"),
            Departure {
                state: obj(json!({"times": [280, 570, 710, 1000], "text": "{\\k28}ka{\\k29}ra{\\k14}o{\\k29}ke"})),
                result: None,
            },
        );
        t.insert(
            ("auto-konnichiwa", "split"),
            Departure {
                state: obj(json!({
                    "times": [220, 330, 550, 880, 1110, 1330, 1550, 1770, 2000],
                    "text": "{\\k22}ko{\\k11}n{\\k22}ni{\\k33}chi{\\k23}wa {\\k22}sa{\\k22}yo{\\k22}na{\\k23}ra"
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-n-everyn-off", "split"),
            Departure {
                state: obj(json!({
                    "times": [360, 540, 1090, 1270, 1630, 2000],
                    "text": "{\\k36}ka{\\k18}n{\\k55}tan {\\k18}a{\\k36}ni{\\k37}me"
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-n-everyn-on", "split"),
            Departure {
                state: obj(json!({
                    "times": [540, 1090, 1270, 1630, 2000],
                    "text": "{\\k54}kan{\\k55}tan {\\k18}a{\\k36}ni{\\k37}me"
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-punct", "split"),
            Departure {
                state: obj(json!({
                    "syls": ["hello, ", "world! ", "\"quoted\" ", "end."],
                    "tags": ["k", "k", "k", "k"],
                    "times": [780, 1570, 2520, 3000],
                    "stripped": ["hello, ", "world! ", "\"quoted\" ", "end."],
                    "text": "{\\k78}hello, {\\k79}world! {\\k95}\"quoted\" {\\k48}end."
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-breaks", "split"),
            Departure {
                state: obj(json!({
                    "syls": ["ka\\N", "ra\\h", "o", "ke\\n", "end"],
                    "tags": ["k", "k", "k", "k", "k"],
                    "times": [400, 800, 1000, 1400, 2000],
                    "stripped": ["ka\\N", "ra\\h", "o", "ke\\n", "end"],
                    "text": "{\\k40}ka\\N{\\k40}ra\\h{\\k20}o{\\k40}ke\\n{\\k60}end"
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-tags", "split"),
            Departure {
                state: obj(json!({
                    "times": [280, 570, 710, 1000],
                    "text": "{\\k28\\b1}ka{\\k29\\b0}ra {\\k14\\i1}o{\\k29}ke{\\i0}"
                })),
                result: None,
            },
        );
        t.insert(
            ("auto-unclosed", "split"),
            Departure {
                state: obj(
                    json!({"syls": ["ab{c"], "stripped": ["abab{c"], "text": "{\\k100}ab{c"}),
                ),
                result: None,
            },
        );
        t.insert(
            ("auto-uppercase", "split"),
            Departure {
                state: obj(json!({
                    "times": [180, 360, 450, 630, 810, 1000],
                    "text": "{\\k18}KA{\\k18}RA{\\k9}O{\\k18}KE {\\k18}Na{\\k19}ni"
                })),
                result: None,
            },
        );
        t.insert(
            ("manual-spaces", "split"),
            Departure {
                state: obj(json!({
                    "times": [370, 750, 870, 1500],
                    "text": "{\\k37}one {\\k38}two {\\k12} {\\k63}three"
                })),
                result: None,
            },
        );
        t.insert(
            ("manual-breaks", "split"),
            Departure {
                state: obj(json!({
                    "times": [400, 800, 1460, 2000],
                    "text": "{\\k40}one\\N{\\k40}two\\h{\\k66}three\\n{\\k54}four"
                })),
                result: None,
            },
        );
        t.insert(
            ("manual-tags", "split"),
            Departure {
                state: obj(json!({
                    "times": [240, 490, 900],
                    "text": "{\\k24\\b1}one {\\k25\\i1}two{\\i0} {\\k41}three"
                })),
                result: None,
            },
        );
        t.insert(
            ("manual-tags", "splitsyl 1 1"),
            Departure {
                state: obj(json!({
                    "times": [240, 320, 490, 900],
                    "text": "{\\k24\\b1}one {\\k8\\i1}t{\\k17}wo{\\i0} {\\k41}three"
                })),
                result: None,
            },
        );
        t.insert(
            ("manual-nonascii", "split"),
            Departure {
                state: obj(json!({
                    "syls": ["żółw ", "é ", "café ", "naïve"],
                    "tags": ["k", "k", "k", "k"],
                    "times": [280, 350, 640, 1000],
                    "stripped": ["żółw ", "é ", "café ", "naïve"],
                    "text": "{\\k28}żółw {\\k7}é {\\k29}café {\\k36}naïve"
                })),
                result: None,
            },
        );
        t
    }

    #[test]
    fn replays_the_legacy_observations() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let cases = read_cases(&root.join("tests/fixtures/legacy-cases/inputs/karaoke-cases.txt"));
        assert!(cases.len() >= 30);
        let obs_text = std::fs::read_to_string(root.join(
            "tests/fixtures/legacy-observations/local-a5-karaoke-20261005/observations.jsonl",
        ))
        .expect("observations.jsonl");
        let mut observed = BTreeMap::<String, Vec<Value>>::new();
        for line in obs_text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let obj: Value = serde_json::from_str(line).unwrap();
            let name = obj["case"].as_str().unwrap().to_string();
            let ops = obj["ops"].as_array().unwrap().clone();
            observed.insert(name, ops);
        }
        assert_eq!(observed.len(), cases.len());
        let view = minute_view();
        let deps = departures();
        let mut compared = 0;
        let mut departed = 0;
        for c in &cases {
            let ops = observed.get(&c.name).unwrap();
            let src = if c.tl.is_empty() { &c.text } else { &c.tl };
            let mut k = split_helper(src, c.start, c.end, c.auto_split, c.every_n);
            let mut cur_start = c.start;
            let mut compare = |k: &AudioKaraoke,
                               cur_start: i32,
                               expected: &Value,
                               op: &str,
                               result: Option<Value>| {
                let mut actual = state_json(k, cur_start);
                let mut legacy = expected["state"].as_object().unwrap().clone();
                if let Some(d) = deps.get(&(c.name.as_str(), op)) {
                    departed += 1;
                    for (key, val) in &d.state {
                        assert_ne!(legacy.get(key), Some(val), "{} {} {}", c.name, op, key);
                        assert_eq!(actual.get(key), Some(val), "{} {} {}", c.name, op, key);
                        actual.remove(key);
                        legacy.remove(key);
                    }
                    if let Some(ref dres) = d.result {
                        assert_ne!(expected.get("result"), Some(dres));
                        assert_eq!(result.as_ref(), Some(dres), "{} {}", c.name, op);
                    } else if let Some(exp_res) = expected.get("result") {
                        assert_eq!(result.as_ref(), Some(exp_res), "{} {}", c.name, op);
                    }
                } else if let Some(exp_res) = expected.get("result") {
                    assert_eq!(result.as_ref(), Some(exp_res), "{} {}", c.name, op);
                }
                assert_eq!(
                    Value::Object(actual),
                    Value::Object(legacy),
                    "{} {}",
                    c.name,
                    op
                );
                compared += 1;
            };
            assert_eq!(ops.len(), c.ops.len() + 1);
            compare(&k, cur_start, &ops[0], "split", None);
            for (i, op_line) in c.ops.iter().enumerate() {
                let parts: Vec<&str> = op_line.split_whitespace().collect();
                let op = parts[0];
                let expected = &ops[i + 1];
                let result = match op {
                    "join" => {
                        let at: i32 = parts[1].parse().unwrap();
                        k.join(at);
                        None
                    }
                    "splitsyl" => {
                        let at: i32 = parts[1].parse().unwrap();
                        let n: i32 = parts[2].parse().unwrap();
                        Some(json!(k.split_syllable(at, n, cur_start)))
                    }
                    "settime" => {
                        let at: usize = parts[1].parse().unwrap();
                        let ms: i32 = parts[2].parse().unwrap();
                        k.times_mut()[at] = ms;
                        None
                    }
                    "curstart" => {
                        cur_start = parts[1].parse().unwrap();
                        None
                    }
                    "letters" => {
                        let at: i32 = parts[1].parse().unwrap();
                        let n: i32 = parts[2].parse().unwrap();
                        let (first, second) = k.letters(at, n);
                        Some(json!([from_u16(&first), from_u16(&second)]))
                    }
                    "sylat" | "over" | "letterat" => {
                        let x: i32 = parts[1].parse().unwrap();
                        let (syl, r) = match op {
                            "sylat" => (-1, k.syllable_at(x, &view, cur_start)),
                            "over" => (-1, k.boundary_at(x, &view)),
                            _ => k
                                .letter_at(x, &view, cur_start, Some(&seven_pixels))
                                .unwrap_or((-1, -1)),
                        };
                        Some(json!([r >= 0, syl, r]))
                    }
                    _ => panic!("unknown op {op}"),
                };
                compare(&k, cur_start, expected, op_line, result);
            }
        }
        assert!(compared >= 60);
        assert_eq!(departed, deps.len());
    }

    #[test]
    fn k_tags_give_the_times_and_tag_kinds() {
        let k = split_helper(
            "{\\kf20}ka{\\ko30}ra{\\K50}o{\\k40}ke",
            1000,
            3000,
            false,
            false,
        );
        assert_eq!(strings(k.syllables()), vec!["{}ka", "{}ra", "{}o", "{}ke"]);
        assert_eq!(strings(k.tags()), vec!["kf", "ko", "K", "k"]);
        assert_eq!(k.times(), &[1200, 1500, 2000, 2400]);
        assert_eq!(
            from_u16(&k.text(1000)),
            "{\\kf20}ka{\\ko30}ra{\\K50}o{\\k40}ke"
        );
        assert_eq!(
            from_u16(&k.text(900)),
            "{\\kf30}ka{\\ko30}ra{\\K50}o{\\k40}ke"
        );
        assert_eq!(
            split_helper("{\\K15}ka", 0, 500, false, false).times(),
            &[150]
        );
    }

    #[test]
    fn a_syllable_end_moves_between_its_neighbours() {
        let mut k = split_helper(
            "{\\k20}ka{\\k30}ra{\\k50}o{\\k40}ke",
            1000,
            2400,
            false,
            false,
        );
        assert!(k.move_syllable_end(1, 10, false, 1000));
        assert_eq!(k.times(), &[1200, 1510, 2000, 2400]);
        assert!(k.move_syllable_end(0, -500, false, 1000));
        assert_eq!(k.times(), &[1000, 1510, 2000, 2400]);
        assert!(!k.move_syllable_end(0, -10, false, 1000));
        assert!(k.move_syllable_end(1, 900, false, 1000));
        assert_eq!(k.times(), &[1000, 2000, 2000, 2400]);
        assert!(!k.move_syllable_end(3, 10, false, 1000));
        assert_eq!(
            from_u16(&k.text(1000)),
            "{\\k0}ka{\\k100}ra{\\k0}o{\\k40}ke"
        );
    }

    #[test]
    fn shifting_also_moves_every_later_syllable_end_but_not_the_line_end() {
        let mut k = split_helper(
            "{\\k20}ka{\\k30}ra{\\k50}o{\\k40}ke",
            1000,
            2400,
            false,
            false,
        );
        assert!(k.move_syllable_end(1, 10, true, 1000));
        assert_eq!(k.times(), &[1200, 1510, 2010, 2400]);
        assert!(k.move_syllable_end(0, 900, true, 1000));
        assert_eq!(k.times(), &[1590, 1900, 2400, 2400]);
        assert!(k.move_syllable_end(1, -2000, true, 1000));
        assert_eq!(k.times(), &[1590, 1590, 2090, 2400]);
    }

    #[test]
    fn multi_highlight_hash_syllables_are_labelled_as_written() {
        let line = "{\\k9}撃、{\\k7}#{\\k6}腐{\\kf9}#{\\K9}＃";
        let k = split_helper(line, 0, 400, false, false);
        assert_eq!(k.count(), 5);
        let labels: Vec<String> = (0..k.count()).map(|i| from_u16(&k.stripped(i))).collect();
        assert_eq!(labels, vec!["撃、", "#", "腐", "#", "＃"]);
        assert_eq!(strings(k.tags()), vec!["k", "k", "k", "kf", "K"]);
        assert_eq!(k.times(), &[90, 160, 220, 310, 400]);
        assert_eq!(from_u16(&k.text(0)), line);
    }

    #[test]
    fn assigned_syllables_take_their_own_places() {
        let mut k = split_helper("{\\b1}ki{\\k30}mi{\\k40}no", 0, 1000, false, false);
        k.assign(
            vec![to_u16("ki"), to_u16("mi"), to_u16("no")],
            vec![to_u16("k"), to_u16("k"), to_u16("kf")],
            vec![150, 400, 1000],
        );
        assert_eq!(from_u16(&k.text(0)), "{\\k15}ki{\\k25}mi{\\kf60}no");
    }

    #[test]
    fn retiming_and_the_get_text_rounding() {
        let mut k = split_helper("{\\k20}ka{\\k30}ra", 1000, 2000, false, false);
        k.times_mut()[0] = 1055;
        assert_eq!(from_u16(&k.text(1000)), "{\\k5}ka{\\k44}ra");
        k.times_mut()[0] = 990;
        assert_eq!(from_u16(&k.text(1000)), "{\\k-1}ka{\\k51}ra");
    }

    #[test]
    fn the_character_classes_come_from_the_caller() {
        let ascii = split_helper("ka·ra", 0, 1000, true, false);
        assert_eq!(strings(ascii.syllables()), vec!["ka", "·ra"]);
        let mut classes = KaraokeCharClass::ascii();
        classes.punct = Some(Arc::new(|c| c == 0x00B7 || ascii_punct(c)));
        let mut k = AudioKaraoke::new();
        k.split(
            &KaraokeLine {
                text: to_u16("ka·ra"),
                start_ms: 0,
                end_ms: 1000,
            },
            true,
            &KaraokeSplitRules::default(),
            &classes,
        );
        assert_eq!(strings(k.syllables()), vec!["ka·", "ra"]);
    }

    #[test]
    fn readings_kept_apart_follow_their_letters_through_split_and_join() {
        let mut karaoke = AudioKaraoke::new();
        karaoke.set_readings_apart(true);
        let line = KaraokeLine {
            text: to_u16("{\\k20}ka|か{\\k20}#|あ{\\k40}ri"),
            start_ms: 0,
            end_ms: 800,
        };
        karaoke.split_tags(&line, None);
        assert!(karaoke.is_highlight(1) && !karaoke.is_highlight(2));
        assert_eq!(from_u16(&karaoke.sung(0)), "ka");
        assert!(karaoke.split_syllable(0, 1, 0));
        let text = |karaoke: &AudioKaraoke| from_u16(&karaoke.text(0));
        assert_eq!(text(&karaoke), "{\\k10}k{\\k10}a|か{\\k20}#|あ{\\k40}ri");
        assert!(karaoke.join(0));
        assert!(karaoke.join(0));
        assert_eq!(text(&karaoke), "{\\k40}ka|かあ{\\k40}ri");
        assert!(karaoke.split_syllable(0, 2, 0));
        assert_eq!(from_u16(&karaoke.sung(1)), "");
        assert_eq!(from_u16(&karaoke.reading(0).unwrap()), "かあ");
    }
}
