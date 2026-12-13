use std::sync::Arc;

use crate::karaoke_split::{
    KaraokeCharClass, KaraokeSplitRules, from_u16, grapheme_end, karaoke_auto_split,
    karaoke_weight, to_u16,
};
use crate::scene::{
    AudioDisplayOptions, AudioShape, AudioShapeAlign, AudioShapeFont, AudioShapeKind,
    KARAOKE_ROW_HEIGHT, KaraokeOverlayFn,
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
            current: 0,
            hover: -1,
            character: -1,
        }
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

    fn cut_syllable(&mut self, i: usize, first: Vec<u16>, second: Vec<u16>, boundary: i32) {
        if self.places[i].at >= first.len() {
            self.places[i].at = 0;
        }
        self.syls[i] = first;
        let end_ms = self.times[i];
        self.insert_syllable(i + 1, second, end_ms);
        self.times[i] = boundary;
    }

    pub fn split_syllable(&mut self, i: i32, nletters: i32, cur_start_ms: i32) -> bool {
        if i < 0 || i >= self.count() || self.syls[i as usize].is_empty() {
            return false;
        }
        let (first, second) = self.letters(i, nletters);
        let (start, end) = self.syllable_times(i, cur_start_ms);
        let w1 = i64::from(karaoke_weight(&first, &self.classes).max(1));
        let w2 = i64::from(karaoke_weight(&second, &self.classes).max(1));
        let boundary =
            legacy_zero_it(start + ((i64::from(end) - i64::from(start)) * w1 / (w1 + w2)) as i32);
        self.cut_syllable(i as usize, first, second, boundary);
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
        self.cut_syllable(i as usize, first, second, boundary);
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
        let text = self.stripped(syl);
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
        if letter.0 != self.current {
            return None;
        }
        let width = legacy_text_extent(measure, &self.stripped(self.current));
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
        let xx = view.x_at_ms(i64::from(marks.times[j]));
        if xx >= 0.0 {
            push_line(out, xx, row, xx, h as f32, options.syllable_boundaries, 1.0);
        }
        let l = (karstart + 1) as f32;
        let r = xx - 1.0;
        if r > l {
            push_fill(
                out,
                l,
                1.0,
                r,
                row - 1.0,
                if current {
                    options.current_syllable
                } else {
                    options.syllable_box
                },
            );
            push_frame(
                out,
                l,
                1.0,
                r,
                row - 1.0,
                if current {
                    options.current_syllable_edge
                } else {
                    options.syllable_box_edge
                },
            );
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
            let t = row + 1.0;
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

    use hikari_ass::load_ass;
    use hikari_document::{DocumentSession, LineId, Selection, SharedLine};
    use serde_json::{Map, Value, json};

    use super::*;
    use crate::display_audio::WaveformColumns;
    use crate::karaoke_split::{ascii_punct, lower_ascii};
    use crate::scene::{AudioMarks, audio_cursor, audio_scene};
    use crate::timing::{
        AudioAdjacent, AudioCommitRequest, AudioKaraokeMouse, AudioMouse, AudioMouseButton,
        AudioMouseType, AudioSnapContext, AudioTiming, AudioTimingOptions, AudioTimingSelection,
        commit_audio_times,
    };
    use crate::view::AudioLineSpan;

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

    fn press(x: i32, y: i32, button: AudioMouseButton) -> AudioMouse {
        AudioMouse {
            kind: AudioMouseType::Press,
            button,
            x,
            y,
            left_held: button == AudioMouseButton::Left,
            right_held: button == AudioMouseButton::Right,
            middle_held: button == AudioMouseButton::Middle,
            ..AudioMouse::default()
        }
    }

    fn drag(x: i32, held: AudioMouseButton, y: i32) -> AudioMouse {
        AudioMouse {
            kind: AudioMouseType::Move,
            x,
            y,
            left_held: held == AudioMouseButton::Left,
            right_held: held == AudioMouseButton::Right,
            ..AudioMouse::default()
        }
    }

    fn release(x: i32, button: AudioMouseButton, y: i32) -> AudioMouse {
        AudioMouse {
            kind: AudioMouseType::Release,
            button,
            x,
            y,
            ..AudioMouse::default()
        }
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

    // parity: AudioKaraokeCapture.ReplaysTheLegacyObservations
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

    // parity: AudioKaraoke.KTagsGiveTheTimesAndTagKinds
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

    // parity: AudioKaraoke.ASyllableEndMovesBetweenItsNeighbours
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

    // parity: AudioKaraoke.ShiftingAlsoMovesEveryLaterSyllableEndButNotTheLineEnd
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

    // parity: AudioKaraoke.TagsAndDrawingsStayWithTheirSyllables
    #[test]
    fn tags_and_drawings_stay_with_their_syllables() {
        let k = split_helper(
            "{\\k20\\p1}m 0 0 l 10 0 10 10{\\p0\\k30}ra",
            0,
            1000,
            false,
            false,
        );
        assert_eq!(
            strings(k.syllables()),
            vec!["{\\p1}m 0 0 l 10 0 10 10", "{\\p0}ra"]
        );
        assert_eq!(from_u16(&k.stripped(0)), "m 0 0 l 10 0 10 10");
        assert_eq!(
            from_u16(&k.text(0)),
            "{\\k20\\p1}m 0 0 l 10 0 10 10{\\p0\\k30}ra"
        );
        assert_eq!(
            from_u16(&split_helper("{\\fs30\\k30}ra", 0, 1000, false, false).text(0)),
            "{\\fs30\\k30}ra"
        );
    }

    // parity: AudioKaraoke.JoinTakesTheNextSyllableAndDropsEmptyBlocks
    #[test]
    fn join_takes_the_next_syllable_and_drops_empty_blocks() {
        let mut k = split_helper("{\\kf20}ka{\\ko30}ra{\\K50}o", 0, 1000, false, false);
        assert!(k.join(0));
        assert_eq!(strings(k.syllables()), vec!["kara", "{}o"]);
        assert_eq!(strings(k.tags()), vec!["kf", "K"]);
        assert_eq!(k.times(), &[500, 1000]);
        assert_eq!(from_u16(&k.text(0)), "{\\kf50}kara{\\K50}o");
        assert!(!k.join(1));
        assert!(!k.join(-1));
        assert_eq!(k.count(), 2);
    }

    // parity: AudioKaraoke.MultiHighlightHashSyllablesAreLabelledAsWritten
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

    // parity: AudioKaraoke.JoinWithAHashSyllableFoldsItsHighlightBack
    #[test]
    fn join_with_a_hash_syllable_folds_its_highlight_back() {
        let line = "{\\k9}撃{\\k7}#{\\k6}腐{\\k9}{\\1c&H0000FF&}＃{\\k9}#{\\k12}蝕";
        let mut k = split_helper(line, 0, 520, false, false);
        assert_eq!(k.count(), 6);
        assert!(k.join(0));
        assert_eq!(
            strings(k.syllables()),
            vec!["撃", "{}腐", "{}{\\1c&H0000FF&}＃", "{}#", "{}蝕"]
        );
        assert_eq!(k.times(), &[160, 220, 310, 400, 520]);
        assert!(k.join(2));
        assert_eq!(
            strings(k.syllables()),
            vec!["撃", "{}腐", "{\\1c&H0000FF&}＃", "{}蝕"]
        );
        assert!(k.join(2));
        assert_eq!(
            strings(k.syllables()),
            vec!["撃", "{}腐", "{\\1c&H0000FF&}蝕"]
        );
        assert_eq!(k.times(), &[160, 220, 520]);
        assert_eq!(
            from_u16(&k.text(0)),
            "{\\k16}撃{\\k6}腐{\\k30}{\\1c&H0000FF&}蝕"
        );
        let mut plain = split_helper("{\\k10}a{\\k10}#b", 0, 200, false, false);
        assert!(plain.join(0));
        assert_eq!(strings(plain.syllables()), vec!["a#b"]);
    }

    // parity: AudioKaraoke.ANewReadingHasNoHoveredLetter
    #[test]
    fn a_new_reading_has_no_hovered_letter() {
        let mut k = split_helper("{\\k30}hana{\\k20}ka", 1000, 2000, false, false);
        k.hover = 0;
        k.character = 1;
        k.split(
            &KaraokeLine {
                text: to_u16("{\\k30}h{\\k20}ana"),
                start_ms: 1000,
                end_ms: 2000,
            },
            false,
            &KaraokeSplitRules::default(),
            &KaraokeCharClass::ascii(),
        );
        assert_eq!(k.hover, -1);
        assert_eq!(k.character, -1);
    }

    // parity: AudioKaraoke.AssignedSyllablesTakeTheirOwnPlaces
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

    // parity: AudioKaraoke.SplittingASyllableSharesItsTimeByCharacter
    #[test]
    fn splitting_a_syllable_shares_its_time_by_character() {
        let mut k = split_helper("{\\k25}kara", 0, 1000, false, false);
        assert!(k.split_syllable(0, 2, 0));
        assert_eq!(strings(k.syllables()), vec!["{}ka", "ra"]);
        assert_eq!(k.times(), &[120, 250]);
        assert_eq!(from_u16(&k.text(0)), "{\\k12}ka{\\k13}ra");
        let mut by = split_helper("{\\k30}sakura", 0, 1000, false, false);
        assert!(by.split_syllable(0, 2, 0));
        assert_eq!(by.times(), &[100, 300]);
        let mut spaces = split_helper("{\\k40}ka, ra", 0, 1000, false, false);
        assert!(spaces.split_syllable(0, 4, 0));
        assert_eq!(strings(spaces.syllables()), vec!["{}ka, ", "ra"]);
        assert_eq!(spaces.times(), &[200, 400]);
        assert!(k.split_syllable(0, 0, 0));
        assert_eq!(from_u16(&k.syllables()[0]), "");
        assert!(!k.split_syllable(0, 0, 0));
        let mut last = split_helper("{\\k20}o", 0, 1000, false, false);
        assert!(last.split_syllable(0, 1, 0));
        assert_eq!(from_u16(&last.text(0)), "{\\k10}o{\\k10}");
        let tags = split_helper("{\\k20}ke{\\i0}", 0, 1000, false, false);
        assert_eq!(tags.letters(0, 2), (to_u16("{}ke"), to_u16("{\\i0}")));
        assert_eq!(tags.letters(0, 5), (to_u16("{}ke"), to_u16("{\\i0}")));
    }

    // parity: AudioKaraoke.RetimingAndTheGetTextRounding
    #[test]
    fn retiming_and_the_get_text_rounding() {
        let mut k = split_helper("{\\k20}ka{\\k30}ra", 1000, 2000, false, false);
        k.times_mut()[0] = 1055;
        assert_eq!(from_u16(&k.text(1000)), "{\\k5}ka{\\k44}ra");
        k.times_mut()[0] = 990;
        assert_eq!(from_u16(&k.text(1000)), "{\\k-1}ka{\\k51}ra");
    }

    // parity: AudioKaraoke.AutomaticAndSpaceSplits
    #[test]
    fn automatic_and_space_splits() {
        assert_eq!(
            strings(split_helper("karaoke", 0, 1000, true, false).syllables()),
            vec!["ka", "ra", "o", "ke"]
        );
        assert_eq!(
            strings(split_helper("kantan anime", 0, 2000, true, false).syllables()),
            vec!["ka", "n", "tan ", "a", "ni", "me"]
        );
        assert_eq!(
            strings(split_helper("kantan anime", 0, 2000, true, true).syllables()),
            vec!["kan", "tan ", "a", "ni", "me"]
        );
        let manual = split_helper("one two\\Nthree", 0, 1000, false, false);
        assert_eq!(strings(manual.syllables()), vec!["one ", "two\\N", "three"]);
        assert_eq!(manual.times(), &[270, 540, 1000]);
        assert_eq!(
            strings(split_helper("x", 0, 500, false, false).syllables()),
            vec!["x"]
        );
        assert_eq!(
            strings(split_helper("{\\k}a b", 0, 500, false, false).syllables()),
            vec!["{\\k}a ", "b"]
        );
    }

    // parity: AudioKaraoke.TheCharacterClassesComeFromTheCaller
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

    // parity: AudioKaraoke.DeparturesAndKeptLosses
    #[test]
    fn departures_and_kept_losses() {
        let unclosed = split_helper("{\\k20}ka{\\k30", 0, 1000, false, false);
        assert_eq!(unclosed.times(), &[200, 1000]);
        assert_eq!(unclosed.tags().len(), 2);
        assert_eq!(
            from_u16(&split_helper("ab{c", 0, 1000, true, false).text(0)),
            "{\\k100}ab{c"
        );
        assert_eq!(
            from_u16(&split_helper("kara{c", 0, 1000, true, false).text(0)),
            "{\\k50}ka{\\k50}ra{c"
        );
        assert_eq!(
            from_u16(&split_helper("ka{c", 0, 1000, true, false).text(0)),
            "{\\k100}ka{c"
        );
        assert_eq!(
            from_u16(&split_helper("ab{c", 0, 1000, false, false).text(0)),
            "{\\k100}ab{c"
        );
    }

    // parity: AudioKaraoke.TheSplitComparesTheCallersLowerCase
    #[test]
    fn the_split_compares_the_callers_lower_case() {
        assert_eq!(
            strings(split_helper("KARA", 0, 1000, true, false).syllables()),
            vec!["KA", "RA"]
        );
        assert_eq!(
            strings(split_helper("KÁRA", 0, 1000, true, false).syllables()),
            vec!["KÁRA"]
        );
        let mut classes = KaraokeCharClass::ascii();
        classes.lower = Some(Arc::new(|c| {
            if c == 0x0130 {
                b'i' as u16
            } else {
                lower_ascii(c)
            }
        }));
        let mut k = AudioKaraoke::new();
        k.split(
            &KaraokeLine {
                text: to_u16("\u{0130}K\u{0130}"),
                start_ms: 0,
                end_ms: 900,
            },
            true,
            &KaraokeSplitRules::default(),
            &classes,
        );
        assert_eq!(strings(k.syllables()), vec!["\u{0130}", "K\u{0130}"]);
        k.split(
            &KaraokeLine {
                text: to_u16("\u{0130}K\u{0130}"),
                start_ms: 0,
                end_ms: 900,
            },
            true,
            &KaraokeSplitRules::default(),
            &KaraokeCharClass::ascii(),
        );
        assert_eq!(k.count(), 1);
    }

    // parity: AudioKaraoke.LegacyHelpers
    #[test]
    fn legacy_helpers() {
        assert_eq!(legacy_atoi(&to_u16("20")), 20);
        assert_eq!(legacy_atoi(&to_u16(" -5x")), -5);
        assert_eq!(legacy_atoi(&to_u16("x5")), 0);
        assert_eq!(legacy_atoi(&[]), 0);
        assert_eq!(legacy_atoi(&to_u16("99999999999")), 2_147_483_647);
        assert_eq!(legacy_text_extent(Some(&seven_pixels), &to_u16("ab")), 14);
        assert_eq!(legacy_text_extent(Some(&seven_pixels), &to_u16(" ab ")), 36);
        assert_eq!(legacy_text_extent(Some(&seven_pixels), &to_u16(" ")), 15);
        let tw = |_: AudioShapeFont, t: &str| (t.len() as i32) * 10;
        assert_eq!(karaoke_label_measure(&tw, &to_u16("  ab ")), 20);
        assert_eq!(karaoke_label_measure(&tw, &to_u16("   ")), 0);
    }

    // parity: AudioKaraoke.TheKaraokeButtonsZoom
    #[test]
    fn the_karaoke_buttons_zoom() {
        let mut last = -1;
        assert_eq!(legacy_karaoke_zoom(false, 50, &mut last), 70);
        assert_eq!(legacy_karaoke_zoom(false, 60, &mut last), 70);
        assert_eq!(legacy_karaoke_zoom(true, 64, &mut last), 44);
        assert_eq!(last, 64);
        assert_eq!(legacy_karaoke_zoom(false, 44, &mut last), 64);
        assert_eq!(legacy_karaoke_zoom(true, 40, &mut last), 30);
    }

    // parity: AudioKaraoke.SyllableTimesForPlayingAndShowing
    #[test]
    fn syllable_times_for_playing_and_showing() {
        let k = split_helper("{\\k60}ka{\\k90}ra{\\k150}oke", 3000, 6000, false, false);
        assert_eq!(k.syllable_times(0, 3000), (3000, 3600));
        assert_eq!(k.syllable_times(0, 2500), (2500, 3600));
        assert_eq!(k.syllable_times(2, 3000), (4500, 6000));
        assert_eq!(k.visible_times(0, 3000, 7000), (3000, 4500));
        assert_eq!(k.visible_times(2, 3000, 7000), (4500, 7000));
    }

    // parity: AudioKaraoke.MakeVisibleCentresTheSyllable
    #[test]
    fn make_visible_centres_the_syllable() {
        let mut view = minute_view();
        view.make_visible_karaoke(3000, 4500, 16);
        assert_eq!(view.position(), 0);
        view.make_visible_karaoke(30_000, 30_600, 16);
        assert_eq!(
            view.position_sample(),
            (1_440_000 + 1_468_800 - 1000 * 1440) / 2
        );
        let before = view.position_sample();
        view.make_visible_karaoke(30_000, 30_600, 16);
        assert_eq!(view.position_sample(), before);
    }

    // parity: AudioKaraoke.TheSyllablesAreBoxesInARowOverTheWaveform
    #[test]
    fn the_syllables_are_boxes_in_a_row_over_the_waveform() {
        let view = minute_view();
        let k = split_helper("{\\k60}ka{\\k90}ra{\\k150}oke", 3000, 6000, false, false);
        let mut marks = AudioKaraokeMarks::new();
        marks.times = k.times().to_vec();
        for i in 0..k.count() {
            marks.stripped.push(k.stripped(i));
        }
        marks.current = 1;
        marks.hover = 1;
        marks.character = 1;
        marks.cur_start_ms = 3000;
        marks.played = 1;
        let options = AudioDisplayOptions {
            syllable_boundaries: 0xFF00_0001,
            syllable_text: 0xFF00_0002,
            syllable_box: 0xFF00_0003,
            syllable_label: 0xFF00_0004,
            syllable_done: 0xFF00_0005,
            current_syllable: 0xFF00_0006,
            current_syllable_edge: 0xFF00_0007,
            ..AudioDisplayOptions::default()
        };
        let mut out = Vec::new();
        karaoke_shapes(&mut out, &view, 100, &marks, Some(&seven_pixels), &options);
        assert_eq!(out.len(), 18);

        assert_eq!(out[0].kind, AudioShapeKind::Line);
        assert_eq!(out[0].x1, 120.0);
        assert_eq!(out[0].y1, 26.0);
        assert_eq!(out[0].y2, 128.0);
        assert_eq!(out[0].colour, 0xFF00_0001);
        assert_eq!(out[1].kind, AudioShapeKind::Fill);
        assert_eq!(out[1].x1, 101.0);
        assert_eq!(out[1].y1, 1.0);
        assert_eq!(out[1].x2, 119.0);
        assert_eq!(out[1].y2, 25.0);
        assert_eq!(out[1].colour, 0xFF00_0003);
        assert_eq!(out[2].kind, AudioShapeKind::Text);
        assert_eq!(out[2].text, "ka");
        assert_eq!(out[2].x1, 100.0);
        assert_eq!(out[2].x2, 120.0);
        assert_eq!(out[2].y2, 26.0);
        assert_eq!(out[2].align, AudioShapeAlign::Center);
        assert_eq!(out[2].font, AudioShapeFont::Syllable);
        assert_eq!(out[2].colour, 0xFF00_0005);

        assert_eq!(out[3].x1, 150.0);
        assert_eq!(out[4].x1, 121.0);
        assert_eq!(out[4].x2, 149.0);
        assert_eq!(out[4].colour, 0xFF00_0006);
        for edge in &out[5..9] {
            assert_eq!(edge.colour, 0xFF00_0007);
        }
        assert_eq!(out[5].y2 - out[5].y1, 1.0);
        assert_eq!(out[9].text, "ra");
        assert_eq!(out[9].font, AudioShapeFont::CurrentSyllable);
        assert_eq!(out[9].colour, 0xFF00_0004);
        assert_eq!(out[10].kind, AudioShapeKind::Line);
        assert_eq!(out[10].x1, 135.0);
        assert_eq!(out[10].y1, 4.0);
        assert_eq!(out[10].y2, 22.0);
        assert_eq!(out[10].colour, 0xFF00_0007);
        assert_eq!(out[11].x1, 122.0);
        assert_eq!(out[11].y1, 27.0);
        assert_eq!(out[11].y2, 126.0);
        assert_eq!(out[11].colour, 0xFF00_0002);

        assert_eq!(out[15].x1, 200.0);
        assert_eq!(out[16].colour, 0xFF00_0003);
        assert_eq!(out[17].text, "oke");
        assert_eq!(out[17].font, AudioShapeFont::Syllable);
        assert_eq!(out[17].colour, 0xFF00_0004);
    }

    // parity: AudioKaraoke.OnlyTheCurrentSyllableShowsWhereItSplits
    #[test]
    fn only_the_current_syllable_shows_where_it_splits() {
        let view = minute_view();
        let marks = AudioKaraokeMarks {
            times: vec![3600, 4500],
            stripped: vec![to_u16("ka"), to_u16("ra")],
            cur_start_ms: 3000,
            current: 0,
            hover: 1,
            character: 1,
            played: 0,
        };
        let mut out = Vec::new();
        karaoke_shapes(
            &mut out,
            &view,
            100,
            &marks,
            Some(&seven_pixels),
            &AudioDisplayOptions::default(),
        );
        for shape in &out {
            assert!(!(shape.kind == AudioShapeKind::Line && shape.y1 == 4.0));
        }
    }

    // parity: AudioKaraoke.ABoxGetsAnEdgeWhenItsFillIsTheBackground
    #[test]
    fn a_box_gets_an_edge_when_its_fill_is_the_background() {
        let view = minute_view();
        let marks = AudioKaraokeMarks {
            times: vec![3600, 4500],
            stripped: vec![to_u16("ka"), to_u16("ra")],
            cur_start_ms: 3000,
            ..AudioKaraokeMarks::new()
        };
        let mut options = AudioDisplayOptions::default();
        let count_fills = |opts: &AudioDisplayOptions| {
            let mut out = Vec::new();
            karaoke_shapes(&mut out, &view, 100, &marks, Some(&seven_pixels), opts);
            out.iter()
                .filter(|s| s.kind == AudioShapeKind::Fill)
                .count()
        };
        assert_eq!(count_fills(&options), 6);
        options.syllable_box_edge = 0xFF00_0008;
        assert_eq!(count_fills(&options), 10);
    }

    // parity: AudioKaraoke.SyllablesThatEndedBeforeThePlayheadArePlayed
    #[test]
    fn syllables_that_ended_before_the_playhead_are_played() {
        let ends = [3600, 4500, 6000];
        assert_eq!(karaoke_syllables_played(&ends, None), 0);
        assert_eq!(karaoke_syllables_played(&ends, Some(3000.0)), 0);
        assert_eq!(karaoke_syllables_played(&ends, Some(4000.0)), 1);
        assert_eq!(karaoke_syllables_played(&ends, Some(4500.0)), 2);
        assert_eq!(karaoke_syllables_played(&ends, Some(7000.0)), 3);
    }

    // parity: AudioKaraoke.TheCursorTimeMovesUnderTheSyllables
    #[test]
    fn the_cursor_time_moves_under_the_syllables() {
        let view = minute_view();
        let options = AudioDisplayOptions::default();
        assert_eq!(
            audio_cursor(&view, 300.0, false, &options, false)[1].y1,
            5.0
        );
        assert_eq!(
            audio_cursor(&view, 300.0, false, &options, true)[1].y1,
            28.0
        );
    }

    // parity: AudioKaraoke.TheSceneDrawsKaraokeOnlyInKaraokeMode
    #[test]
    fn the_scene_draws_karaoke_only_in_karaoke_mode() {
        let view = minute_view();
        let cols = WaveformColumns::default();
        let mut marks = AudioMarks {
            start_ms: 3000,
            end_ms: 6000,
            mark_text_height: 13,
            ..AudioMarks::default()
        };
        let width = |_: AudioShapeFont, t: &str| (t.len() as i32) * 7;
        let texts = |m: &AudioMarks| -> Vec<String> {
            audio_scene(
                &view,
                &cols,
                m,
                &AudioDisplayOptions::default(),
                &width,
                None,
            )
            .into_iter()
            .filter(|s| {
                s.kind == AudioShapeKind::Text
                    && matches!(
                        s.font,
                        AudioShapeFont::Syllable | AudioShapeFont::CurrentSyllable
                    )
            })
            .map(|s| s.text)
            .collect()
        };
        assert!(texts(&marks).is_empty());
        let mut kmarks = AudioKaraokeMarks::new();
        kmarks.times = vec![3600, 6000];
        kmarks.stripped = vec![to_u16("ka"), to_u16("ra")];
        marks.karaoke_overlay = Some(karaoke_overlay(kmarks));
        assert_eq!(texts(&marks), vec!["ka", "ra"]);
    }

    struct KaraokeMouseFixture {
        view: AudioView,
        timing: AudioTiming,
        selection: AudioTimingSelection,
        options: AudioTimingOptions,
        lines: Vec<AudioLineSpan>,
        karaoke: AudioKaraoke,
        on: bool,
        move_on_click: bool,
        field_time: Option<Box<dyn Fn(i32) -> i32>>,
        onsets: Vec<i32>,
    }

    impl KaraokeMouseFixture {
        fn new() -> Self {
            let view = minute_view();
            let selection = AudioTimingSelection {
                start_ms: 3000,
                end_ms: 6000,
                modified: false,
            };
            let mut timing = AudioTiming::new();
            timing.drawn(&view, &selection);
            Self {
                view,
                timing,
                selection,
                options: AudioTimingOptions::default(),
                lines: vec![AudioLineSpan::new(3000, 6000, true)],
                karaoke: split_helper("{\\k60}ka{\\k90}ra{\\k150}oke", 3000, 6000, false, false),
                on: true,
                move_on_click: false,
                field_time: None,
                onsets: Vec::new(),
            }
        }

        fn send(&mut self, event: AudioMouse) -> crate::timing::AudioMouseResult {
            let mut view_copy = self.view.clone();
            let snap = AudioSnapContext {
                view: Some(&self.view),
                lines: &self.lines,
                active: 0,
                ..AudioSnapContext::default()
            };
            let kara = if self.on {
                AudioKaraokeMouse {
                    karaoke: Some(&mut self.karaoke),
                    move_on_click: self.move_on_click,
                    measure: Some(&seven_pixels),
                    field_time: self.field_time.as_deref(),
                    onsets_ms: &self.onsets,
                }
            } else {
                AudioKaraokeMouse::default()
            };
            let r = self.timing.mouse(
                &event,
                &mut view_copy,
                &mut self.selection,
                &snap,
                &self.options,
                16,
                kara,
            );
            self.view = view_copy;
            self.timing.drawn(&self.view, &self.selection);
            r
        }
    }

    // parity: KaraokeMouseTest.ABoundaryIsGrabbedDraggedAndCommitted
    #[test]
    fn a_boundary_is_grabbed_dragged_and_committed() {
        let mut f = KaraokeMouseFixture::new();
        let r = f.send(drag(121, AudioMouseButton::None, 50));
        assert_eq!(f.timing.grabbed(), 0);
        assert_eq!(r.size_cursor, Some(true));
        f.send(press(121, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.hold(), 5);
        let r = f.send(drag(130, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 3900);
        assert_eq!(r.play_end, Some(3900 * 48));
        assert!(!f.selection.modified);
        assert_eq!(r.commit, None);
        f.send(drag(160, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 4500);
        let r = f.send(release(131, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 3930);
        assert_eq!(f.karaoke.current, 0);
        assert_eq!(r.commit, Some(false));
        assert_eq!(f.timing.hold(), 0);
        assert_eq!(f.timing.grabbed(), 0);
        assert_eq!(
            from_u16(&f.karaoke.text(3000)),
            "{\\k93}ka{\\k57}ra{\\k150}oke"
        );
    }

    // parity: KaraokeMouseTest.TheLastBoundaryTakesTheEndWithIt
    #[test]
    fn the_last_boundary_takes_the_end_with_it() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(200, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.hold(), 5);
        assert_eq!(f.timing.grabbed(), 2);
        f.send(drag(220, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[2], 6600);
        assert_eq!(f.selection.end_ms, 6600);
        f.send(release(220, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[2], 6600);
    }

    // parity: KaraokeMouseTest.TheRightButtonMovesTheLaterSyllablesToo
    #[test]
    fn the_right_button_moves_the_later_syllables_too() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(120, 50, AudioMouseButton::Right));
        f.send(drag(125, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times(), &[3750, 4650, 6000]);
        assert_eq!(f.selection.end_ms, 6000);
        f.send(release(125, AudioMouseButton::Right, 50));
        f.send(press(100, 50, AudioMouseButton::Right));
        assert_eq!(f.timing.hold(), 1);
        f.send(drag(110, AudioMouseButton::Right, 50));
        assert_eq!(f.selection.start_ms, 3300);
        assert_eq!(f.karaoke.times(), &[4050, 4950, 6000]);
    }

    // parity: KaraokeMouseTest.MiddleOrShiftClickJoinsAtABoundary
    #[test]
    fn middle_or_shift_click_joins_at_a_boundary() {
        let mut f = KaraokeMouseFixture::new();
        let r = f.send(press(150, 50, AudioMouseButton::Middle));
        assert_eq!(strings(f.karaoke.syllables()), vec!["{}ka", "raoke"]);
        assert_eq!(r.commit, Some(false));
        assert!(r.keep_cursor);
        assert_eq!(f.timing.hold(), 0);
        let mut shift = press(120, 50, AudioMouseButton::Left);
        shift.shift = true;
        f.send(shift);
        assert_eq!(strings(f.karaoke.syllables()), vec!["karaoke"]);
        shift.x = 200;
        let r = f.send(shift);
        assert_eq!(r.commit, None);
        assert_eq!(f.karaoke.count(), 1);
    }

    // parity: KaraokeMouseTest.AClickOnAnotherBoxChoosesItWithoutSplitting
    #[test]
    fn a_click_on_another_box_chooses_it_without_splitting() {
        let mut f = KaraokeMouseFixture::new();
        let r = f.send(drag(134, AudioMouseButton::None, 10));
        assert!(!r.split_target);
        assert_eq!(f.karaoke.hover, -1);
        let r = f.send(press(134, 10, AudioMouseButton::Left));
        assert_eq!(f.karaoke.current, 1);
        assert_eq!(f.karaoke.count(), 3);
        assert!(!r.split_target);
    }

    // parity: KaraokeMouseTest.AClickOnTheCurrentLettersSplitsTheSyllable
    #[test]
    fn a_click_on_the_current_letters_splits_the_syllable() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(134, 10, AudioMouseButton::Left));
        f.send(release(134, AudioMouseButton::Left, 10));
        let r = f.send(drag(130, AudioMouseButton::None, 10));
        assert!(r.split_target);
        assert_eq!(f.karaoke.hover, 1);
        assert_eq!(f.karaoke.character, 0);
        assert!(r.hide_cursor);
        f.send(drag(134, AudioMouseButton::None, 10));
        assert_eq!(f.karaoke.character, 1);
        let r = f.send(press(134, 10, AudioMouseButton::Left));
        assert_eq!(
            strings(f.karaoke.syllables()),
            vec!["{}ka", "{}r", "a", "{}oke"]
        );
        assert_eq!(f.karaoke.times(), &[3600, 4050, 4500, 6000]);
        assert_eq!(f.karaoke.current, 1);
        assert_eq!(r.commit, Some(false));
        assert!(r.keep_view);
        let r = f.send(drag(134, AudioMouseButton::None, 50));
        assert!(!r.split_target);
        assert!(!r.hide_cursor);
        assert_eq!(f.karaoke.hover, -1);
        assert_eq!(f.karaoke.character, -1);
    }

    // parity: KaraokeMouseTest.TheCurrentBoxSplitsOnlyOverItsLetters
    #[test]
    fn the_current_box_splits_only_over_its_letters() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(134, 10, AudioMouseButton::Left));
        f.send(release(134, AudioMouseButton::Left, 10));
        let r = f.send(drag(123, AudioMouseButton::None, 10));
        assert!(!r.split_target);
        assert_eq!(f.karaoke.hover, -1);
        f.send(press(123, 10, AudioMouseButton::Left));
        assert_eq!(f.karaoke.count(), 3);
        assert_eq!(f.karaoke.current, 1);
    }

    // parity: KaraokeMouseTest.AClickSplitsFromTheCommittedStart
    #[test]
    fn a_click_splits_from_the_committed_start() {
        let mut f = KaraokeMouseFixture::new();
        f.field_time = Some(Box::new(|ms| (ms + 39) / 40 * 40));
        f.karaoke = split_helper("{\\k56}ka{\\k90}ra{\\k150}oke", 3040, 6000, false, false);
        f.selection.start_ms = 3010;
        f.timing.drawn(&f.view, &f.selection);
        let mut x = 100;
        while x < 120 {
            f.send(drag(x, AudioMouseButton::None, 10));
            if f.karaoke.hover == 0 && f.karaoke.character == 1 {
                break;
            }
            x += 1;
        }
        assert!(x < 120);
        f.send(press(x, 10, AudioMouseButton::Left));
        assert_eq!(f.karaoke.times(), &[3320, 3600, 4500, 6000]);
        let ft = (f.field_time.as_ref().unwrap())(f.selection.start_ms);
        assert_eq!(
            from_u16(&f.karaoke.text(ft)),
            "{\\k28}k{\\k28}a{\\k90}ra{\\k150}oke"
        );
    }

    // parity: KaraokeMouseTest.AClickChoosesTheSyllableARightClickPlaysIt
    #[test]
    fn a_click_chooses_the_syllable_a_right_click_plays_it() {
        let mut f = KaraokeMouseFixture::new();
        let r = f.send(press(170, 50, AudioMouseButton::Left));
        assert_eq!(f.karaoke.current, 2);
        assert_eq!(f.timing.hold(), 0);
        assert_eq!(r.play_end, Some(f.view.sample_at_x(200)));
        f.send(release(170, AudioMouseButton::Left, 50));
        let r = f.send(press(130, 50, AudioMouseButton::Right));
        assert_eq!(r.play_ms, Some((3600, 4500)));
        assert_eq!(f.karaoke.current, 1);
        assert!(r.focus);
        f.send(release(130, AudioMouseButton::Right, 50));
        let r = f.send(press(110, 10, AudioMouseButton::Right));
        assert_eq!(r.play_ms, Some((3000, 3600)));
    }

    // parity: KaraokeMouseTest.MoveOnClickMovesTheCurrentSyllablesNearerBoundary
    #[test]
    fn move_on_click_moves_the_current_syllables_nearer_boundary() {
        let mut f = KaraokeMouseFixture::new();
        f.move_on_click = true;
        f.send(press(135, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.hold(), 5);
        assert_eq!(f.timing.grabbed(), 0);
        assert_eq!(f.karaoke.times()[0], 4050);
        f.send(release(135, AudioMouseButton::Left, 50));
        f.karaoke.current = 2;
        f.send(press(142, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.grabbed(), 1);
        assert_eq!(f.karaoke.times()[1], 4260);
        f.send(release(142, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.current, 1);
        f.karaoke.current = 0;
        f.send(press(180, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.hold(), 0);
        assert_eq!(f.karaoke.current, 2);
    }

    // parity: KaraokeMouseTest.TheEndIsGrabbedPastTheLastSyllable
    #[test]
    fn the_end_is_grabbed_past_the_last_syllable() {
        let mut f = KaraokeMouseFixture::new();
        f.karaoke = split_helper("{\\k60}ka{\\k90}ra", 3000, 6000, false, false);
        let r = f.send(press(198, 50, AudioMouseButton::Left));
        assert!(r.keep_cursor);
        assert_eq!(f.timing.hold(), 2);
        f.send(release(198, AudioMouseButton::Left, 50));
        let r = f.send(press(198, 50, AudioMouseButton::Right));
        assert!(r.keep_cursor);
        assert_eq!(f.timing.hold(), 5);
        assert_eq!(f.timing.grabbed(), 1);
        assert_eq!(f.karaoke.current, 1);
        f.send(drag(205, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times()[1], 6150);
        assert_eq!(f.selection.end_ms, 6000);
        f.send(release(205, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times()[1], 6000);
    }

    // parity: KaraokeMouseTest.TheStartIsGrabbedBeforeTheSyllables
    #[test]
    fn the_start_is_grabbed_before_the_syllables() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(102, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.hold(), 1);
        f.send(drag(90, AudioMouseButton::Left, 50));
        assert_eq!(f.selection.start_ms, 2700);
        assert_eq!(f.karaoke.times()[0], 3600);
        let r = f.send(release(90, AudioMouseButton::Left, 50));
        assert!(r.commit.is_some());
        assert_eq!(
            strings(f.karaoke.syllables()),
            vec!["", "{}ka", "{}ra", "{}oke"]
        );
        assert_eq!(f.karaoke.times(), &[3000, 3600, 4500, 6000]);
        assert_eq!(
            from_u16(&f.karaoke.text(f.selection.start_ms)),
            "{\\k30}{\\k60}ka{\\k90}ra{\\k150}oke"
        );
        f.send(press(90, 50, AudioMouseButton::Left));
        f.send(drag(100, AudioMouseButton::Left, 50));
        f.send(release(100, AudioMouseButton::Left, 50));
        assert_eq!(
            from_u16(&f.karaoke.text(f.selection.start_ms)),
            "{\\k60}ka{\\k90}ra{\\k150}oke"
        );
    }

    // parity: KaraokeMouseTest.TheRightButtonCarriesTheSyllablesWithTheStart
    #[test]
    fn the_right_button_carries_the_syllables_with_the_start() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(100, 50, AudioMouseButton::Right));
        f.send(drag(90, AudioMouseButton::Right, 50));
        f.send(release(90, AudioMouseButton::Right, 50));
        assert_eq!(f.selection.start_ms, 2700);
        assert_eq!(f.karaoke.count(), 3);
        assert_eq!(f.karaoke.times(), &[3300, 4200, 6000]);
    }

    // parity: KaraokeMouseTest.TheSyllablesMoveByTheCommittedStart
    #[test]
    fn the_syllables_move_by_the_committed_start() {
        let mut f = KaraokeMouseFixture::new();
        f.field_time = Some(Box::new(|ms| ms / 1000 * 1000));
        f.send(press(100, 50, AudioMouseButton::Left));
        f.send(drag(132, AudioMouseButton::Left, 50));
        f.send(release(132, AudioMouseButton::Left, 50));
        assert_eq!(f.selection.start_ms, 3960);
        assert_eq!(f.karaoke.times(), &[3600, 4500, 6000]);
        let ft = (f.field_time.as_ref().unwrap())(f.selection.start_ms);
        assert_eq!(
            from_u16(&f.karaoke.text(ft)),
            "{\\k60}ka{\\k90}ra{\\k150}oke"
        );
        f.send(press(132, 50, AudioMouseButton::Left));
        f.send(drag(140, AudioMouseButton::Left, 50));
        f.send(release(140, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times(), &[4000, 4500, 6000]);
        f.field_time = Some(Box::new(|ms| ms / 100 * 100));
        f.karaoke = split_helper("{\\k60}ka{\\k90}ra{\\k150}oke", 3000, 6000, false, false);
        f.selection.start_ms = 3000;
        f.timing.drawn(&f.view, &f.selection);
        f.send(press(100, 50, AudioMouseButton::Right));
        f.send(drag(101, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times(), &[3600, 4500, 6000]);
        f.send(drag(104, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times(), &[3700, 4600, 6000]);
        f.send(release(104, AudioMouseButton::Right, 50));
        let ft = (f.field_time.as_ref().unwrap())(f.selection.start_ms);
        assert_eq!(
            from_u16(&f.karaoke.text(ft)),
            "{\\k60}ka{\\k90}ra{\\k140}oke"
        );
    }

    // parity: KaraokeMouseTest.TheRightButtonKeepsTheLengthsOffTheCentisecondGrid
    #[test]
    fn the_right_button_keeps_the_lengths_off_the_centisecond_grid() {
        let mut f = KaraokeMouseFixture::new();
        f.field_time = Some(Box::new(|ms| ms / 42 * 42));
        f.karaoke = split_helper("{\\k60}ka{\\k90}ra{\\k150}oke", 3024, 6024, false, false);
        f.selection.start_ms = 3024;
        f.timing.drawn(&f.view, &f.selection);
        f.send(press(101, 50, AudioMouseButton::Right));
        f.send(drag(103, AudioMouseButton::Right, 50));
        f.send(release(103, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times(), &[3666, 4566, 6024]);
        let ft = (f.field_time.as_ref().unwrap())(f.selection.start_ms);
        assert_eq!(
            &from_u16(&f.karaoke.text(ft))[..19],
            "{\\k60}ka{\\k90}ra{\\k"
        );
    }

    // parity: KaraokeMouseTest.ALostCaptureKeepsTheSyllablesAsAReleaseDoes
    #[test]
    fn a_lost_capture_keeps_the_syllables_as_a_release_does() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(102, 50, AudioMouseButton::Left));
        f.send(drag(130, AudioMouseButton::Left, 50));
        assert_eq!(f.selection.start_ms, 3900);
        assert_eq!(f.karaoke.times()[0], 3600);
        let mut km = AudioKaraokeMouse {
            karaoke: Some(&mut f.karaoke),
            move_on_click: f.move_on_click,
            measure: Some(&seven_pixels),
            field_time: f.field_time.as_deref(),
            onsets_ms: &[],
        };
        assert!(!f.timing.lost_capture(f.selection.start_ms, &mut km));
        assert_eq!(f.timing.hold(), 0);
        assert_eq!(f.karaoke.times(), &[3900, 4500, 6000]);
        assert_eq!(
            from_u16(&f.karaoke.text(f.selection.start_ms)),
            "{\\k0}ka{\\k60}ra{\\k150}oke"
        );
        f.karaoke = split_helper("{\\k60}ka{\\k90}ra{\\k150}oke", 3000, 6000, false, false);
        f.selection.start_ms = 3000;
        f.timing.drawn(&f.view, &f.selection);
        f.send(press(100, 50, AudioMouseButton::Right));
        f.send(drag(104, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times(), &[3720, 4620, 6000]);
        let mut km = AudioKaraokeMouse {
            karaoke: Some(&mut f.karaoke),
            move_on_click: f.move_on_click,
            measure: Some(&seven_pixels),
            field_time: f.field_time.as_deref(),
            onsets_ms: &[],
        };
        assert!(f.timing.lost_capture(f.selection.start_ms, &mut km));
        assert_eq!(f.timing.hold(), 0);
        assert!(!f.timing.lost_capture(f.selection.start_ms, &mut km));
        assert_eq!(f.karaoke.times(), &[3720, 4620, 6000]);
    }

    // parity: KaraokeMouseTest.AStaleGrabKeepsTheSelectionAsItIs
    #[test]
    fn a_stale_grab_keeps_the_selection_as_it_is() {
        let mut f = KaraokeMouseFixture::new();
        f.send(drag(150, AudioMouseButton::None, 50));
        assert_eq!(f.timing.grabbed(), 1);
        f.karaoke = split_helper("x", 3000, 6000, false, false);
        f.send(press(100, 50, AudioMouseButton::Left));
        let r = f.send(drag(-5, AudioMouseButton::Left, 50));
        assert_eq!(r.play_end, Some(f.view.sample_at_x(200)));
        let mut up = release(-5, AudioMouseButton::Left, 50);
        up.alt = true;
        let r = f.send(up);
        assert_eq!(f.selection.start_ms, -150);
        assert_eq!(r.adjacent, AudioAdjacent::None);
        assert_eq!(f.karaoke.times(), &[3000, 6000]);
        f.on = false;
        f.selection.start_ms = 3000;
        f.timing.drawn(&f.view, &f.selection);
        f.send(press(100, 50, AudioMouseButton::Left));
        f.send(drag(-10, AudioMouseButton::Left, 50));
        f.send(release(-10, AudioMouseButton::Left, 50));
        assert_eq!(f.selection.start_ms, -300);
        f.on = true;
        f.send(drag(300, AudioMouseButton::None, 50));
        assert_eq!(f.timing.grabbed(), -1);
        f.selection.start_ms = 3000;
        f.timing.drawn(&f.view, &f.selection);
        f.send(press(100, 50, AudioMouseButton::Left));
        f.send(drag(-10, AudioMouseButton::Left, 50));
        f.send(release(-10, AudioMouseButton::Left, 50));
        assert_eq!(f.selection.start_ms, 0);
    }

    // parity: KaraokeMouseTest.ADraggedBoundarySnapsToTheNearestOnset
    #[test]
    fn a_dragged_boundary_snaps_to_the_nearest_onset() {
        let mut f = KaraokeMouseFixture::new();
        f.onsets = vec![3870, 4530, 5000];
        f.send(press(121, 50, AudioMouseButton::Left));
        let r = f.send(drag(130, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times(), &[3870, 4500, 6000]);
        assert_eq!(r.play_end, Some(3870 * 48));
        f.send(drag(132, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 3870);
        f.send(drag(136, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 4080);
        let r = f.send(release(132, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times(), &[3870, 4500, 6000]);
        assert_eq!(r.commit, Some(false));
        assert_eq!(
            from_u16(&f.karaoke.text(3000)),
            "{\\k87}ka{\\k63}ra{\\k150}oke"
        );
    }

    // parity: KaraokeMouseTest.AClickedBoundaryDoesNotSnap
    #[test]
    fn a_clicked_boundary_does_not_snap() {
        let mut f = KaraokeMouseFixture::new();
        f.onsets = vec![3650, 4020];
        f.send(press(120, 50, AudioMouseButton::Left));
        f.send(release(120, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 3600);
        f.move_on_click = true;
        f.send(press(135, 50, AudioMouseButton::Left));
        assert_eq!(f.timing.grabbed(), 0);
        assert_eq!(f.karaoke.times()[0], 4050);
        f.send(release(135, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 4050);
    }

    // parity: KaraokeMouseTest.SnappingKeepsBetweenTheNeighbours
    #[test]
    fn snapping_keeps_between_the_neighbours() {
        let mut f = KaraokeMouseFixture::new();
        f.onsets = vec![4520];
        f.send(press(121, 50, AudioMouseButton::Left));
        f.send(drag(149, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 4470);
        f.send(release(149, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 4470);
        f.onsets = vec![6280];
        f.send(press(200, 50, AudioMouseButton::Left));
        f.send(drag(210, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[2], 6280);
        assert_eq!(f.selection.end_ms, 6280);
        f.send(release(210, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[2], 6280);
    }

    // parity: KaraokeMouseTest.TheRightButtonMovesTheLaterOnesByTheSnap
    #[test]
    fn the_right_button_moves_the_later_ones_by_the_snap() {
        let mut f = KaraokeMouseFixture::new();
        f.onsets = vec![3700, 4620];
        f.send(press(120, 50, AudioMouseButton::Right));
        f.send(drag(123, AudioMouseButton::Right, 50));
        assert_eq!(f.karaoke.times(), &[3700, 4600, 6000]);
    }

    // parity: KaraokeMouseTest.WithoutOnsetsNothingSnaps
    #[test]
    fn without_onsets_nothing_snaps() {
        let mut f = KaraokeMouseFixture::new();
        f.send(press(121, 50, AudioMouseButton::Left));
        f.send(drag(130, AudioMouseButton::Left, 50));
        f.send(release(131, AudioMouseButton::Left, 50));
        assert_eq!(f.karaoke.times()[0], 3930);
    }

    const TWO: &str = "[Events]\n\
Dialogue: 0,0:00:03.00,0:00:06.00,Default,,0,0,0,,karaoke\n\
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,other\n";

    struct KaraokeCommitFixture {
        session: DocumentSession,
        a: LineId,
        b: LineId,
    }

    impl KaraokeCommitFixture {
        fn new() -> Self {
            let session = DocumentSession::from_loaded(load_ass(TWO.as_bytes()));
            let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
            Self {
                session,
                a: ids[0],
                b: ids[1],
            }
        }

        fn select(&mut self, lines: &[LineId], active: LineId) {
            self.session.set_selection(Selection {
                active: Some(active),
                selected: lines.iter().copied().collect(),
                anchor: Some(active),
                extent: None,
            });
        }

        fn line(&self, i: usize) -> SharedLine {
            self.session.document().lines().nth(i).unwrap().clone()
        }
    }

    // parity: KaraokeCommitTest.TheSyllablesTextIsOneStepWithTheTimes
    #[test]
    fn the_syllables_text_is_one_step_with_the_times() {
        let mut f = KaraokeCommitFixture::new();
        f.select(&[f.a], f.a);
        let steps = f.session.history_size();
        let req = AudioCommitRequest {
            start_ms: 3000,
            end_ms: 6000,
            save: true,
            next_line: false,
            karaoke_text: Some(b"{\\k25}ka{\\k25}ra{\\k25}o{\\k25}ke".to_vec()),
            ..AudioCommitRequest::default()
        };
        let outcome = commit_audio_times(&mut f.session, &req, None).unwrap();
        assert!(outcome.stepped);
        assert_eq!(f.session.history_size(), steps + 1);
        assert_eq!(
            f.session.step_name(f.session.history_size() - 1),
            Some(&b"Changing time on audio spectrum"[..])
        );
        assert_eq!(f.line(0).text, b"{\\k25}ka{\\k25}ra{\\k25}o{\\k25}ke");
        commit_audio_times(&mut f.session, &req, None).unwrap();
        assert_eq!(f.session.history_size(), steps + 2);
        let draft_req = AudioCommitRequest {
            start_ms: 3000,
            end_ms: 6000,
            save: false,
            next_line: false,
            karaoke_text: Some(b"{\\k300}karaoke".to_vec()),
            ..AudioCommitRequest::default()
        };
        commit_audio_times(&mut f.session, &draft_req, None).unwrap();
        assert_eq!(f.session.history_size(), steps + 2);
        assert_eq!(f.session.draft_text(), Some(&b"{\\k300}karaoke"[..]));
    }

    // parity: KaraokeCommitTest.SeveralSelectedLinesAllTakeTheText
    #[test]
    fn several_selected_lines_all_take_the_text() {
        let mut f = KaraokeCommitFixture::new();
        f.select(&[f.a, f.b], f.a);
        let req = AudioCommitRequest {
            start_ms: 3000,
            end_ms: 6000,
            save: true,
            next_line: false,
            karaoke_text: Some(b"{\\k300}karaoke".to_vec()),
            ..AudioCommitRequest::default()
        };
        commit_audio_times(&mut f.session, &req, None).unwrap();
        assert_eq!(f.line(0).text, b"{\\k300}karaoke");
        assert_eq!(f.line(1).text, b"{\\k300}karaoke");
    }

    // parity: KaraokeCommit.AMovedStartKeepsTheLinesSyllables
    #[test]
    fn a_moved_start_keeps_the_lines_syllables() {
        let script = "[Events]\n\
Dialogue: 0,0:00:03.00,0:00:06.00,Default,,0,0,0,,{\\k100}ka{\\k200}ra\n\
Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{\\k100}ka\n";
        let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
        let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let (a, b) = (ids[0], ids[1]);
        session.set_selection(Selection::single(a));
        let mut req = AudioCommitRequest {
            start_ms: 2500,
            end_ms: 6000,
            save: true,
            next_line: false,
            ..AudioCommitRequest::default()
        };
        commit_audio_times(&mut session, &req, None).unwrap();
        assert_eq!(
            session.document().lines().next().unwrap().text,
            b"{\\k50}{\\k100}ka{\\k200}ra"
        );
        req.start_ms = 3500;
        commit_audio_times(&mut session, &req, None).unwrap();
        assert_eq!(
            session.document().lines().next().unwrap().text,
            b"{\\k50}ka{\\k200}ra"
        );
        req.end_ms = 6500;
        commit_audio_times(&mut session, &req, None).unwrap();
        assert_eq!(
            session.document().lines().next().unwrap().text,
            b"{\\k50}ka{\\k200}ra"
        );
        session.set_selection(Selection {
            active: Some(a),
            selected: [a, b].into_iter().collect(),
            anchor: Some(a),
            extent: None,
        });
        req.start_ms = 3000;
        commit_audio_times(&mut session, &req, None).unwrap();
        let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
        assert_eq!(lines[0].text, b"{\\k50}ka{\\k200}ra");
        assert_eq!(lines[1].text, b"{\\k100}ka");
    }

    // parity: KaraokeCommit.ATranslatedFileTakesItInTheTranslation
    #[test]
    fn a_translated_file_takes_it_in_the_translation() {
        let script = "[Script Info]\nTLMode: Yes\n\n[Events]\n\
Dialogue: 0,0:00:01.00,0:00:02.00,TLMode Style,,0,0,0,,original\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,translated\n";
        let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
        let id = session.document().lines().next().unwrap().id;
        session.set_selection(Selection::single(id));
        let req = AudioCommitRequest {
            start_ms: 1000,
            end_ms: 2000,
            save: true,
            next_line: false,
            karaoke_text: Some(b"{\\k100}translated".to_vec()),
            ..AudioCommitRequest::default()
        };
        commit_audio_times(&mut session, &req, None).unwrap();
        let line = session.document().lines().next().unwrap();
        assert_eq!(line.text, b"original");
        assert_eq!(line.translation, b"{\\k100}translated");
    }
}
