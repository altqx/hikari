use std::collections::HashMap;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

use crate::audio_karaoke::karaoke_letter_end;

pub const KARAOKE_AUTO_SPLIT_MOST: usize = 4096;

pub(crate) fn to_u16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub(crate) fn from_u16(units: &[u16]) -> String {
    char::decode_utf16(units.iter().copied())
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .collect()
}

pub(crate) fn grapheme_end(text: &[u16], at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    let c0 = text[at];
    if c0 < 0x80 {
        if at + 1 >= text.len() {
            return at + 1;
        }
        let c1 = text[at + 1];
        if c1 < 0x80 && !(c0 == 0x0D && c1 == 0x0A) {
            return at + 1;
        }
    }
    if (0xDC00..=0xDFFF).contains(&c0) {
        return at + 1;
    }
    if (0xD800..=0xDBFF).contains(&c0)
        && (at + 1 >= text.len() || !(0xDC00..=0xDFFF).contains(&text[at + 1]))
    {
        return at + 1;
    }

    let rest = text.len() - at;
    let mut window = 64usize;
    loop {
        let mut len = rest.min(window);
        if len < rest && (0xD800..=0xDBFF).contains(&text[at + len - 1]) {
            len -= 1;
        }
        let mut valid_len = 0usize;
        let mut hit_lone = false;
        let mut buf = String::with_capacity(len * 2);
        let mut i = 0usize;
        while i < len {
            let u = text[at + i];
            if (0xD800..=0xDBFF).contains(&u) {
                if i + 1 < len && (0xDC00..=0xDFFF).contains(&text[at + i + 1]) {
                    let cp = 0x10000
                        + ((u32::from(u) - 0xD800) << 10)
                        + (u32::from(text[at + i + 1]) - 0xDC00);
                    buf.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                    i += 2;
                    valid_len = i;
                } else {
                    hit_lone = true;
                    break;
                }
            } else if (0xDC00..=0xDFFF).contains(&u) {
                hit_lone = true;
                break;
            } else {
                buf.push(char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}'));
                i += 1;
                valid_len = i;
            }
        }
        if valid_len == 0 {
            return at + 1;
        }
        let first_len = buf
            .graphemes(true)
            .next()
            .map_or(1, |g| g.chars().map(char::len_utf16).sum::<usize>())
            .max(1);
        if first_len + 2 <= valid_len || valid_len == rest || hit_lone {
            return at + first_len;
        }
        window = window.saturating_mul(2);
    }
}

#[derive(Clone)]
pub struct KaraokeCharClass {
    pub space: Option<Arc<dyn Fn(u16) -> bool + Send + Sync>>,
    pub punct: Option<Arc<dyn Fn(u32) -> bool + Send + Sync>>,
    pub symbol: Option<Arc<dyn Fn(u32) -> bool + Send + Sync>>,
    pub lower: Option<Arc<dyn Fn(u16) -> u16 + Send + Sync>>,
}

impl Default for KaraokeCharClass {
    fn default() -> Self {
        Self::ascii()
    }
}

pub(crate) fn lower_ascii(c: u16) -> u16 {
    if (b'A' as u16..=b'Z' as u16).contains(&c) {
        c - b'A' as u16 + b'a' as u16
    } else {
        c
    }
}

pub fn ascii_space(c: u16) -> bool {
    c == b' ' as u16 || (9..=13).contains(&c)
}

pub fn ascii_punct(c: u32) -> bool {
    c > 32
        && c < 127
        && !(b'0' as u32..=b'9' as u32).contains(&c)
        && !(b'a' as u32..=b'z' as u32).contains(&c)
        && !(b'A' as u32..=b'Z' as u32).contains(&c)
}

pub fn ascii_symbol(c: u32) -> bool {
    matches!(
        c,
        0x24 | 0x2B | 0x3C | 0x3D | 0x3E | 0x5E | 0x60 | 0x7C | 0x7E
    )
}

impl KaraokeCharClass {
    pub fn ascii() -> Self {
        Self {
            space: Some(Arc::new(ascii_space)),
            punct: Some(Arc::new(ascii_punct)),
            symbol: Some(Arc::new(ascii_symbol)),
            lower: Some(Arc::new(lower_ascii)),
        }
    }

    pub(crate) fn is_space(&self, c: u16) -> bool {
        self.space.as_ref().is_some_and(|f| f(c))
    }

    pub(crate) fn is_punct(&self, c: u32) -> bool {
        self.punct.as_ref().is_some_and(|f| f(c))
    }

    pub(crate) fn is_symbol(&self, c: u32) -> bool {
        self.symbol.as_ref().is_some_and(|f| f(c))
    }

    pub(crate) fn to_lower(&self, c: u16) -> u16 {
        self.lower.as_ref().map_or_else(|| lower_ascii(c), |f| f(c))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Hyphenation {
    patterns: HashMap<Vec<u16>, Vec<u8>>,
    longest: usize,
}

fn trimmed_line(mut line: &str) -> &str {
    while let Some(last) = line.as_bytes().last() {
        if matches!(last, b'\r' | b' ' | b'\t') {
            line = &line[..line.len() - 1];
        } else {
            break;
        }
    }
    while let Some(first) = line.as_bytes().first() {
        if matches!(first, b' ' | b'\t') {
            line = &line[1..];
        } else {
            break;
        }
    }
    line
}

impl Hyphenation {
    pub fn from_patterns(utf8: &str) -> Self {
        let mut out = Self::default();
        let mut first = true;
        for raw_line in utf8.split('\n') {
            let line = trimmed_line(raw_line);
            if first {
                first = false;
                continue;
            }
            if line.is_empty() || line.starts_with('%') {
                continue;
            }
            if line == "NEXTLEVEL" {
                break;
            }
            if line.contains(' ') || line.contains('/') {
                continue;
            }
            let pattern = to_u16(line);
            let mut letters = Vec::new();
            let mut values = vec![0u8];
            for c in pattern {
                if (b'0' as u16..=b'9' as u16).contains(&c) {
                    *values.last_mut().unwrap() = (c - b'0' as u16) as u8;
                } else {
                    letters.push(c);
                    values.push(0);
                }
            }
            if letters.is_empty() {
                continue;
            }
            out.longest = out.longest.max(letters.len());
            out.patterns.insert(letters, values);
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    pub fn breaks(&self, word: &[u16]) -> Vec<usize> {
        const LEFT: usize = 2;
        const RIGHT: usize = 2;
        let mut out = Vec::new();
        if self.patterns.is_empty() || word.len() < LEFT + RIGHT {
            return out;
        }
        let mut dotted = Vec::with_capacity(word.len() + 2);
        dotted.push(b'.' as u16);
        dotted.extend_from_slice(word);
        dotted.push(b'.' as u16);
        let mut points = vec![0u8; dotted.len() + 1];
        for i in 0..dotted.len() {
            let max_len = self.longest.min(dotted.len() - i);
            for len in 1..=max_len {
                if let Some(vals) = self.patterns.get(&dotted[i..i + len]) {
                    for (k, &v) in vals.iter().enumerate() {
                        points[i + k] = points[i + k].max(v);
                    }
                }
            }
        }
        for p in LEFT..=(word.len() - RIGHT) {
            if points[p + 1] % 2 == 1 {
                out.push(p);
            }
        }
        out
    }
}

#[derive(Clone, Copy, Default)]
pub struct KaraokeSplitRules<'a> {
    pub every_n: bool,
    pub double_consonant_apart: bool,
    pub hyphenation: Option<&'a Hyphenation>,
    pub thai_clusters: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Space,
    Punct,
    Kana,
    Han,
    Hangul,
    Thai,
    Latin,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Unit {
    at: usize,
    len: usize,
    cp: u32,
    mark: u32,
    kind: Kind,
}

fn in_range(c: u32, from: u32, to: u32) -> bool {
    c >= from && c <= to
}

fn is_kana_unit(c: u32) -> bool {
    in_range(c, 0x3041, 0x3096)
        || in_range(c, 0x309D, 0x309F)
        || in_range(c, 0x30A1, 0x30FA)
        || in_range(c, 0x30FC, 0x30FF)
        || in_range(c, 0x31F0, 0x31FF)
        || in_range(c, 0xFF66, 0xFF9F)
        || in_range(c, 0x1AFF0, 0x1AFFF)
        || in_range(c, 0x1B000, 0x1B16F)
}

fn is_han(c: u32) -> bool {
    c == 0x3005
        || c == 0x3007
        || c == 0x303B
        || in_range(c, 0x3400, 0x4DBF)
        || in_range(c, 0x4E00, 0x9FFF)
        || in_range(c, 0xF900, 0xFAFF)
        || in_range(c, 0x20000, 0x323AF)
}

fn is_hangul(c: u32) -> bool {
    in_range(c, 0xAC00, 0xD7A3)
        || in_range(c, 0x1100, 0x11FF)
        || in_range(c, 0x3130, 0x318F)
        || in_range(c, 0xA960, 0xA97C)
        || in_range(c, 0xD7B0, 0xD7FB)
        || in_range(c, 0xFFA0, 0xFFDC)
}

fn is_thai(c: u32) -> bool {
    in_range(c, 0x0E01, 0x0E3A) || in_range(c, 0x0E40, 0x0E4E)
}

fn is_latin(c: u32) -> bool {
    in_range(c, b'a' as u32, b'z' as u32)
        || in_range(c, b'A' as u32, b'Z' as u32)
        || (in_range(c, 0x00C0, 0x024F) && c != 0x00D7 && c != 0x00F7)
        || in_range(c, 0x1E00, 0x1EFF)
        || in_range(c, 0xFB00, 0xFB06)
        || in_range(c, 0x0250, 0x02AF)
        || in_range(c, 0x2C60, 0x2C7F)
        || in_range(c, 0xA720, 0xA7FF)
        || in_range(c, 0xAB30, 0xAB6F)
        || in_range(c, 0x10780, 0x107BF)
        || in_range(c, 0x1DF00, 0x1DFFF)
}

fn is_apostrophe(c: u32) -> bool {
    c == b'\'' as u32 || c == 0x2019
}

fn code_point_at(text: &[u16], at: usize) -> (u32, usize) {
    let c = text[at];
    if (0xD800..=0xDBFF).contains(&c)
        && at + 1 < text.len()
        && (0xDC00..=0xDFFF).contains(&text[at + 1])
    {
        (
            0x10000 + ((u32::from(c) - 0xD800) << 10) + (u32::from(text[at + 1]) - 0xDC00),
            2,
        )
    } else {
        (u32::from(c), 1)
    }
}

fn find_u16(haystack: &[u16], needle: u16, from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .iter()
        .position(|&c| c == needle)
        .map(|p| from + p)
}

fn each_unit(text: &[u16], classes: &KaraokeCharClass, mut take: impl FnMut(&Unit) -> bool) {
    let mut held: Option<Unit> = None;
    let mut before: Option<Kind> = None;
    let mut hand = |unit: Unit| -> bool {
        if let Some(ref mut h) = held
            && before == Some(Kind::Latin)
            && h.kind == Kind::Punct
            && is_apostrophe(h.cp)
            && unit.kind == Kind::Latin
        {
            h.kind = Kind::Latin;
        }
        if let Some(ref h) = held
            && !take(h)
        {
            return false;
        }
        before = held.map(|h| h.kind);
        held = Some(unit);
        true
    };

    let mut i = 0usize;
    while i < text.len() {
        if text[i] == b'{' as u16 {
            let Some(close) = find_u16(text, b'}' as u16, i + 1) else {
                break;
            };
            i = close + 1;
            continue;
        }
        if text[i] == b'\\' as u16
            && i + 1 < text.len()
            && matches!(text[i + 1], 0x4E | 0x6E | 0x68)
        {
            let unit = Unit {
                at: i,
                len: 2,
                cp: b' ' as u32,
                mark: 0,
                kind: Kind::Space,
            };
            if !hand(unit) {
                return;
            }
            i += 2;
            continue;
        }
        let (cp, base) = code_point_at(text, i);
        let len = base.max(karaoke_letter_end(text, i) - i);
        let mut mark = 0u32;
        let mut m = i + base;
        while m < i + len {
            if text[m] == b'{' as u16 {
                m = find_u16(text, b'}' as u16, m).map_or(i + len, |c| c + 1);
                continue;
            }
            let (mcp, mlen) = code_point_at(text, m);
            mark = if mark != 0 { 0xFFFD } else { mcp };
            m += mlen;
        }
        let bmp = cp < 0x10000;
        let kind = if bmp && classes.is_space(cp as u16) {
            Kind::Space
        } else if is_kana_unit(cp) {
            Kind::Kana
        } else if is_han(cp) {
            Kind::Han
        } else if is_hangul(cp) {
            Kind::Hangul
        } else if classes.is_symbol(cp) {
            Kind::Other
        } else if classes.is_punct(cp) {
            Kind::Punct
        } else if is_thai(cp) {
            Kind::Thai
        } else if is_latin(cp) {
            Kind::Latin
        } else {
            Kind::Other
        };
        let unit = Unit {
            at: i,
            len,
            cp,
            mark,
            kind,
        };
        if !hand(unit) {
            return;
        }
        i += len;
    }
    if let Some(ref h) = held {
        take(h);
    }
}

fn collect_units(text: &[u16], classes: &KaraokeCharClass, most: usize) -> Vec<Unit> {
    let mut out = Vec::new();
    each_unit(text, classes, |u| {
        out.push(*u);
        out.len() <= most
    });
    out
}

fn is_word(kind: Kind) -> bool {
    kind != Kind::Space && kind != Kind::Punct
}

fn opens_quote(c: u32) -> bool {
    matches!(
        c,
        0x28 | 0x5B
            | 0x7B
            | 0x3C
            | 0x22
            | 0x27
            | 0x2018
            | 0x201C
            | 0x00AB
            | 0x300C
            | 0x300E
            | 0x3010
            | 0x3008
            | 0x300A
            | 0xFF08
            | 0xFF3B
    )
}

fn small_kana(c: u32) -> bool {
    matches!(
        c,
        0x3041
            | 0x3043
            | 0x3045
            | 0x3047
            | 0x3049
            | 0x3083
            | 0x3085
            | 0x3087
            | 0x308E
            | 0x30A1
            | 0x30A3
            | 0x30A5
            | 0x30A7
            | 0x30A9
            | 0x30E3
            | 0x30E5
            | 0x30E7
            | 0x30EE
            | 0xFF67..=0xFF6E
            | 0xFF9E
            | 0xFF9F
            | 0x3095
            | 0x3096
            | 0x30F5
            | 0x30F6
            | 0x31F0..=0x31FF
            | 0x1B132
            | 0x1B150..=0x1B152
            | 0x1B155
            | 0x1B164..=0x1B167
    )
}

fn sokuon(c: u32) -> bool {
    matches!(c, 0x3063 | 0x30C3 | 0xFF6F)
}

fn syllabic_n(c: u32) -> bool {
    matches!(c, 0x3093 | 0x30F3 | 0xFF9D)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mora {
    Plain,
    Double,
    N,
}

fn is_vowel(c: u16) -> bool {
    matches!(c, 0x61 | 0x69 | 0x75 | 0x65 | 0x6F)
}

fn romaji_syllable(s: &[u16]) -> bool {
    const TABLE: &[&[u8]] = &[
        b"ka", b"ki", b"ku", b"ke", b"ko", b"kya", b"kyu", b"kyo", b"ga", b"gi", b"gu", b"ge",
        b"go", b"gya", b"gyu", b"gyo", b"sa", b"su", b"se", b"so", b"shi", b"sha", b"shu", b"sho",
        b"she", b"za", b"zu", b"ze", b"zo", b"ji", b"ja", b"ju", b"jo", b"je", b"ta", b"te", b"to",
        b"tsu", b"chi", b"cha", b"chu", b"cho", b"che", b"da", b"de", b"do", b"di", b"na", b"ni",
        b"nu", b"ne", b"no", b"nya", b"nyu", b"nyo", b"ha", b"hi", b"he", b"ho", b"hya", b"hyu",
        b"hyo", b"fu", b"fa", b"fi", b"fe", b"fo", b"ba", b"bi", b"bu", b"be", b"bo", b"bya",
        b"byu", b"byo", b"pa", b"pi", b"pu", b"pe", b"po", b"pya", b"pyu", b"pyo", b"ma", b"mi",
        b"mu", b"me", b"mo", b"mya", b"myu", b"myo", b"ya", b"yu", b"yo", b"ra", b"ri", b"ru",
        b"re", b"ro", b"rya", b"ryu", b"ryo", b"wa", b"wo",
    ];
    TABLE.iter().any(|entry| {
        entry.len() == s.len() && entry.iter().zip(s.iter()).all(|(&a, &b)| u16::from(a) == b)
    })
}

struct MoraAt {
    at: usize,
    kind: Mora,
}

fn romaji_morae(s: &[u16]) -> Option<Vec<MoraAt>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i];
        let next = s.get(i + 1).copied().unwrap_or(0);
        if is_vowel(c) {
            out.push(MoraAt {
                at: i,
                kind: Mora::Plain,
            });
            i += 1;
            continue;
        }
        if c == b'n' as u16
            && (next == 0 || next == b'\'' as u16 || (!is_vowel(next) && next != b'y' as u16))
        {
            out.push(MoraAt {
                at: i,
                kind: Mora::N,
            });
            i += if next == b'\'' as u16 { 2 } else { 1 };
            continue;
        }
        if c == b'm' as u16 && matches!(next, 0x62 | 0x70 | 0x6D) {
            out.push(MoraAt {
                at: i,
                kind: Mora::N,
            });
            i += 1;
            continue;
        }
        if (next == c
            && matches!(
                c,
                0x6B | 0x67 | 0x73 | 0x7A | 0x74 | 0x64 | 0x62 | 0x70 | 0x66 | 0x6A | 0x63
            ))
            || (c == b't' as u16 && next == b'c' as u16)
        {
            out.push(MoraAt {
                at: i,
                kind: Mora::Double,
            });
            i += 1;
            continue;
        }
        if i + 3 <= s.len() && romaji_syllable(&s[i..i + 3]) {
            out.push(MoraAt {
                at: i,
                kind: Mora::Plain,
            });
            i += 3;
        } else if i + 2 <= s.len() && romaji_syllable(&s[i..i + 2]) {
            out.push(MoraAt {
                at: i,
                kind: Mora::Plain,
            });
            i += 2;
        } else {
            return None;
        }
    }
    Some(out)
}

fn romaji_letter(c: u32, classes: &KaraokeCharClass) -> u16 {
    if c >= 0x10000 {
        return b'?' as u16;
    }
    let mut low = classes.to_lower(c as u16);
    low = lower_ascii(low);
    match low {
        0x00E2 | 0x0101 | 0x00C2 | 0x0100 => b'a' as u16,
        0x00EE | 0x012B | 0x00CE | 0x012A => b'i' as u16,
        0x00FB | 0x016B | 0x00DB | 0x016A => b'u' as u16,
        0x00EA | 0x0113 | 0x00CA | 0x0112 => b'e' as u16,
        0x00F4 | 0x014D | 0x00D4 | 0x014C => b'o' as u16,
        _ if is_apostrophe(c) => b'\'' as u16,
        _ => low,
    }
}

fn latin_letters(
    all: &[Unit],
    from: usize,
    to: usize,
    classes: &KaraokeCharClass,
) -> (Vec<u16>, i32) {
    let mut letters = Vec::with_capacity(to - from);
    let mut count = 0;
    for u in &all[from..to] {
        let letter = romaji_letter(u.cp, classes);
        let long_vowel = (u.mark == 0x0302 || u.mark == 0x0304) && is_vowel(letter);
        letters.push(if u.mark != 0 && !long_vowel {
            0xFFFD
        } else {
            letter
        });
        if !is_apostrophe(u.cp) {
            count += 1;
        }
    }
    (letters, count)
}

fn english_line(all: &[Unit], classes: &KaraokeCharClass) -> bool {
    let mut romaji = 0;
    let mut english = 0;
    let mut k = 0;
    while k < all.len() {
        if all[k].kind != Kind::Latin {
            k += 1;
            continue;
        }
        let mut end = k + 1;
        while end < all.len() && all[end].kind == Kind::Latin {
            end += 1;
        }
        let (letters, count) = latin_letters(all, k, end, classes);
        if count > 2 {
            if romaji_morae(&letters).is_some() {
                romaji += count - 2;
            } else {
                english += count - 2;
            }
        }
        k = end;
    }
    english > romaji
}

fn split_word(
    all: &[Unit],
    from: usize,
    to: usize,
    rules: &KaraokeSplitRules<'_>,
    classes: &KaraokeCharClass,
    english: bool,
    starts: &mut Vec<usize>,
) {
    let mut run_start = from;
    let mut opens = from;
    while run_start < to {
        let mut run_end = run_start + 1;
        while run_end < to && all[run_end].kind == all[run_start].kind {
            run_end += 1;
        }
        if all[run_start].kind == Kind::Other
            || (all[run_start].kind == Kind::Thai && !rules.thai_clusters)
        {
            run_start = run_end;
            continue;
        }
        if opens != from {
            starts.push(opens);
        }
        opens = run_end;
        let last_run = run_end == to;
        match all[run_start].kind {
            Kind::Han | Kind::Hangul | Kind::Thai => {
                for k in (run_start + 1)..run_end {
                    starts.push(k);
                }
            }
            Kind::Kana => {
                for (k, u) in all.iter().enumerate().take(run_end).skip(run_start + 1) {
                    let c = u.cp;
                    if small_kana(c) || (sokuon(c) && !rules.double_consonant_apart) {
                        continue;
                    }
                    if syllabic_n(c) && (rules.every_n || (last_run && k + 1 == run_end)) {
                        continue;
                    }
                    starts.push(k);
                }
            }
            Kind::Latin => {
                let (letters, _) = latin_letters(all, run_start, run_end, classes);
                let morae = if english {
                    None
                } else {
                    romaji_morae(&letters)
                };
                if let Some(morae) = morae {
                    for (m, mora) in morae.iter().enumerate().skip(1) {
                        if mora.kind == Mora::Double && !rules.double_consonant_apart {
                            continue;
                        }
                        if mora.kind == Mora::N
                            && (rules.every_n || (last_run && m + 1 == morae.len()))
                        {
                            continue;
                        }
                        starts.push(run_start + mora.at);
                    }
                } else if let Some(hyph) = rules.hyphenation {
                    for at in hyph.breaks(&letters) {
                        starts.push(run_start + at);
                    }
                }
            }
            _ => {}
        }
        run_start = run_end;
    }
}

pub fn karaoke_continues_grapheme(text: &[u16], at: usize) -> bool {
    if at == 0 || at >= text.len() {
        return false;
    }
    let mut start = 0;
    while start < at {
        start = grapheme_end(text, start);
    }
    start != at
}

pub fn karaoke_weight(text: &[u16], classes: &KaraokeCharClass) -> i32 {
    let mut weight = 0;
    each_unit(text, classes, |unit| {
        if is_word(unit.kind) {
            weight += 1;
        }
        true
    });
    weight
}

pub fn karaoke_auto_split(
    text: &[u16],
    rules: &KaraokeSplitRules<'_>,
    classes: &KaraokeCharClass,
) -> Vec<usize> {
    let all = collect_units(text, classes, KARAOKE_AUTO_SPLIT_MOST);
    if all.len() > KARAOKE_AUTO_SPLIT_MOST {
        return Vec::new();
    }
    let english = english_line(&all, classes);
    let mut start_units = Vec::new();
    let mut word_end = 0;
    let mut first_word = true;
    let mut k = 0;
    while k < all.len() {
        if !is_word(all[k].kind) {
            k += 1;
            continue;
        }
        let mut end = k + 1;
        while end < all.len() && is_word(all[end].kind) {
            end += 1;
        }
        if !first_word {
            let mut at = k;
            let mut last_space = None;
            for (s, u) in all.iter().enumerate().take(k).skip(word_end) {
                if u.kind == Kind::Space {
                    last_space = Some(s);
                }
            }
            if let Some(ls) = last_space {
                at = ls + 1;
            } else {
                while at > word_end && opens_quote(all[at - 1].cp) {
                    at -= 1;
                }
                if at == word_end {
                    at = k;
                }
            }
            start_units.push(at);
        }
        first_word = false;
        split_word(&all, k, end, rules, classes, english, &mut start_units);
        word_end = end;
        k = end;
    }
    let mut starts = vec![0usize];
    for unit in start_units {
        let at = if unit == 0 {
            0
        } else {
            all[unit - 1].at + all[unit - 1].len
        };
        if at > *starts.last().unwrap() {
            starts.push(at);
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::audio_karaoke::{
        AudioKaraoke, KaraokeLine, karaoke_grapheme_prefix, karaoke_keep_syllables,
        karaoke_letter_end,
    };

    fn english() -> &'static Hyphenation {
        static PATTERNS: OnceLock<Hyphenation> = OnceLock::new();
        PATTERNS.get_or_init(|| {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .parent()
                .unwrap();
            let text = std::fs::read_to_string(root.join("assets/hyphenation/hyph_en_US.dic"))
                .expect("hyph_en_US.dic");
            Hyphenation::from_patterns(&text)
        })
    }

    #[derive(Clone, Copy)]
    struct Rules {
        every_n: bool,
        double_apart: bool,
        hyphenate: bool,
        thai: bool,
    }

    impl Default for Rules {
        fn default() -> Self {
            Self {
                every_n: false,
                double_apart: false,
                hyphenate: true,
                thai: false,
            }
        }
    }

    fn syllables(text: &str, rules: Rules) -> String {
        let t = to_u16(text);
        let split = KaraokeSplitRules {
            every_n: rules.every_n,
            double_consonant_apart: rules.double_apart,
            hyphenation: if rules.hyphenate {
                Some(english())
            } else {
                None
            },
            thai_clusters: rules.thai,
        };
        let starts = karaoke_auto_split(&t, &split, &KaraokeCharClass::ascii());
        let mut out = String::new();
        for i in 0..starts.len() {
            let end = starts.get(i + 1).copied().unwrap_or(t.len());
            if i > 0 {
                out.push('|');
            }
            out.push_str(&from_u16(&t[starts[i]..end]));
        }
        out
    }

    fn kara(text: &str, start: i32, end: i32) -> AudioKaraoke {
        let mut k = AudioKaraoke::new();
        k.split(
            &KaraokeLine {
                text: to_u16(text),
                start_ms: start,
                end_ms: end,
            },
            false,
            &KaraokeSplitRules::default(),
            &KaraokeCharClass::ascii(),
        );
        k
    }

    fn strings(values: &[Vec<u16>]) -> Vec<String> {
        values.iter().map(|v| from_u16(v)).collect()
    }

    // parity: KaraokeAutoSplit.RomajiSplitsByMora
    #[test]
    fn romaji_splits_by_mora() {
        let d = Rules::default();
        assert_eq!(syllables("karaoke", d), "ka|ra|o|ke");
        assert_eq!(syllables("kyou wa", d), "kyo|u |wa");
        assert_eq!(syllables("shinjitsu", d), "shi|n|ji|tsu");
        assert_eq!(syllables("sempai", d), "se|m|pa|i");
        assert_eq!(syllables("T\u{014D}ky\u{014D}", d), "T\u{014D}|ky\u{014D}");
        assert_eq!(syllables("Toukyou", d), "To|u|kyo|u");
        assert_eq!(syllables("hon", d), "hon");
        assert_eq!(syllables("zen'in", d), "ze|n'|in");
    }

    // parity: KaraokeAutoSplit.TheNOption
    #[test]
    fn the_n_option() {
        let d = Rules::default();
        let en = Rules { every_n: true, ..d };
        assert_eq!(syllables("konnichiwa", d), "ko|n|ni|chi|wa");
        assert_eq!(syllables("konnichiwa", en), "kon|ni|chi|wa");
        assert_eq!(syllables("shinjitsu", en), "shin|ji|tsu");
        assert_eq!(syllables("sempai", en), "sem|pa|i");
        assert_eq!(syllables("zen'in", en), "zen'|in");
        assert_eq!(syllables("ほんとう", d), "ほ|ん|と|う");
        assert_eq!(syllables("ほんとう", en), "ほん|と|う");
    }

    // parity: KaraokeAutoSplit.TheDoubleConsonantOption
    #[test]
    fn the_double_consonant_option() {
        let d = Rules::default();
        let da = Rules {
            double_apart: true,
            ..d
        };
        assert_eq!(syllables("somatta", d), "so|mat|ta");
        assert_eq!(syllables("gakkou", d), "gak|ko|u");
        assert_eq!(syllables("matcha", d), "mat|cha");
        assert_eq!(syllables("がっこう", d), "がっ|こ|う");
        assert_eq!(syllables("somatta", da), "so|ma|t|ta");
        assert_eq!(syllables("gakkou", da), "ga|k|ko|u");
        assert_eq!(syllables("matcha", da), "ma|t|cha");
        assert_eq!(syllables("がっこう", da), "が|っ|こ|う");
    }

    // parity: KaraokeAutoSplit.KanaSplitsByMora
    #[test]
    fn kana_splits_by_mora() {
        let d = Rules::default();
        assert_eq!(syllables("からおけ", d), "か|ら|お|け");
        assert_eq!(syllables("きょう", d), "きょ|う");
        assert_eq!(syllables("かヶう", d), "かヶ|う");
        assert_eq!(syllables("一ヶ月", d), "一|ヶ|月");
        assert_eq!(syllables("\u{1B002}\u{1B003}", d), "\u{1B002}|\u{1B003}");
        assert_eq!(syllables("か\u{1B150}う", d), "か\u{1B150}|う");
        assert_eq!(syllables("ラーメン", d), "ラ|ー|メン");
        assert_eq!(syllables("ｶﾞﾗ", d), "ｶﾞ|ﾗ");
    }

    // parity: KaraokeAutoSplit.KanjiAndHangulOneCharacterEach
    #[test]
    fn kanji_and_hangul_one_character_each() {
        let d = Rules::default();
        assert_eq!(syllables("\u{31350}\u{31351}", d), "\u{31350}|\u{31351}");
        assert_eq!(syllables("東京", d), "東|京");
        assert_eq!(syllables("사랑해", d), "사|랑|해");
        assert_eq!(syllables("\u{FFA1}\u{FFC2}", d), "\u{FFA1}|\u{FFC2}");
        assert_eq!(syllables("君の名は", d), "君|の|名|は");
        assert_eq!(syllables("\u{20BB7}野", d), "\u{20BB7}|野");
        assert_eq!(
            syllables("\u{1109}\u{1161}\u{1105}\u{1161}\u{11BC}", d),
            "\u{1109}\u{1161}|\u{1105}\u{1161}\u{11BC}"
        );
    }

    // parity: KaraokeAutoSplit.EnglishByHyphenation
    #[test]
    fn english_by_hyphenation() {
        let d = Rules::default();
        assert!(!english().is_empty());
        assert_eq!(english().breaks(&to_u16("hyphenation")), vec![2, 6]);
        assert!(english().breaks(&to_u16("cat")).is_empty());
        assert!(english().breaks(&to_u16("dreams")).is_empty());
        assert_eq!(syllables("beautiful", d), "beau|ti|ful");
        assert_eq!(
            syllables("I want to hold your hand", d),
            "I |want |to |hold |your |hand"
        );
        assert_eq!(
            syllables("Take me home tonight", d),
            "Take |me |home |tonight"
        );
        assert_eq!(syllables("happy story", d), "hap|py |sto|ry");
        assert_eq!(syllables("a\u{FB03}nity", d), "a\u{FB03}n|i|ty");
        assert_eq!(syllables("a\u{A7B5}a", d), "a\u{A7B5}a");
        assert_eq!(syllables("ka\u{0250}ra", d), "ka\u{0250}ra");
        assert_eq!(
            syllables(
                "beautiful",
                Rules {
                    hyphenate: false,
                    ..d
                }
            ),
            "beautiful"
        );
    }

    // parity: KaraokeAutoSplit.MixedLines
    #[test]
    fn mixed_lines() {
        let d = Rules::default();
        assert_eq!(
            syllables("kimi wo love shiteru", d),
            "ki|mi |wo |love |shi|te|ru"
        );
        assert_eq!(
            syllables("dakishimete beautiful", d),
            "da|ki|shi|me|te |beau|ti|ful"
        );
        assert_eq!(syllables("君とdance", d), "君|と|dance");
        assert_eq!(syllables("東京 love story", d), "東|京 |love |sto|ry");
        assert_eq!(syllables("KARAOKE nani", d), "KA|RA|O|KE |na|ni");
        let decomposed = |text: &str| -> String {
            text.replace('\u{00E9}', "e\u{0301}")
                .replace('\u{014D}', "o\u{0304}")
                .replace('\u{00FB}', "u\u{0302}")
        };
        for line in [
            "caf\u{00E9} caf\u{00E9} take",
            "t\u{014D}ky\u{014D}",
            "k\u{00FB}ki",
        ] {
            assert_eq!(
                syllables(&decomposed(line), d),
                decomposed(&syllables(line, d))
            );
        }
        assert!(!syllables("caf\u{00E9} caf\u{00E9} take", d).contains("ta|ke"));
    }

    // parity: KaraokeAutoSplit.SpacesPunctuationAndBlocks
    #[test]
    fn spaces_punctuation_and_blocks() {
        let d = Rules::default();
        assert_eq!(syllables("sakura, sakura", d), "sa|ku|ra, |sa|ku|ra");
        assert_eq!(syllables("kimi \"ai\"", d), "ki|mi |\"a|i\"");
        assert_eq!(syllables("ka\\Nra", d), "ka\\N|ra");
        assert_eq!(syllables("{\\b1}ka{\\b0}ra", d), "{\\b1}ka|{\\b0}ra");
        assert_eq!(syllables("I don'{\\i1}t know", d), "I |don'{\\i1}t |know");
        assert_eq!(syllables("I don't know", d), "I |don't |know");
        assert_eq!(syllables("kara{ke", d), "ka|ra{ke");
        assert_eq!(syllables("2kara", d), "2ka|ra");
        assert_eq!(syllables("ka$ra", d), "ka|$ra");
        let mut classes = KaraokeCharClass::ascii();
        classes.punct = Some(Arc::new(|c| c == 0x10100 || ascii_punct(c)));
        let aegean = to_u16("ka\u{10100} ra");
        assert_eq!(
            karaoke_auto_split(&aegean, &KaraokeSplitRules::default(), &classes),
            vec![0, 5]
        );
        assert_eq!(karaoke_weight(&aegean, &classes), 4);
    }

    // parity: KaraokeAutoSplit.ThaiByCharacterCluster
    #[test]
    fn thai_by_character_cluster() {
        let thai = Rules {
            thai: true,
            ..Rules::default()
        };
        assert_eq!(syllables("กิน", thai), "กิ|น");
        assert_eq!(syllables("น้ำ", thai), "น้ำ");
        assert_eq!(syllables("กินน้ำ", thai), "กิ|น|น้ำ");
        assert_eq!(syllables("ดูที่นี่", thai), "ดู|ที่|นี่");
        assert_eq!(syllables("สวัสดีครับ", thai), "ส|วั|ส|ดี|ค|รั|บ");
        assert_eq!(syllables("ขึ้นคำ", thai), "ขึ้|น|คำ");
        assert_eq!(syllables("เร็วๆ", thai), "เ|ร็|ว|ๆ");
        assert_eq!(syllables("กิน ข้าว", thai), "กิ|น |ข้|า|ว");
        assert_eq!(syllables("{\\b1}กิ{\\b0}น", thai), "{\\b1}กิ|{\\b0}น");
    }

    // parity: KaraokeAutoSplit.ThaiInMixedLines
    #[test]
    fn thai_in_mixed_lines() {
        let thai = Rules {
            thai: true,
            ..Rules::default()
        };
        assert_eq!(syllables("กินน้ำ love story", thai), "กิ|น|น้ำ |love |sto|ry");
        assert_eq!(syllables("kimi กิน", thai), "ki|mi |กิ|น");
        assert_eq!(syllables("กินok", thai), "กิ|น|ok");
        assert_eq!(syllables("君กิน", thai), "君|กิ|น");
        assert_eq!(syllables("กิน๑๒", thai), "กิ|น๑๒");
        assert_eq!(syllables("กิน, น้ำ", thai), "กิ|น, |น้ำ");
    }

    // parity: KaraokeAutoSplit.ThaiWordsStayWholeWithTheOptionOff
    #[test]
    fn thai_words_stay_whole_with_the_option_off() {
        let d = Rules::default();
        assert_eq!(syllables("กินข้าว น้ำ", d), "กินข้าว |น้ำ");
        assert_eq!(syllables("กินok", d), "กินok");
        assert_eq!(syllables("kimi กินน้ำ", d), "ki|mi |กินน้ำ");
    }

    // parity: KaraokeAutoSplit.TheThaiOptionLeavesOtherTextAsItWas
    #[test]
    fn the_thai_option_leaves_other_text_as_it_was() {
        let d = Rules::default();
        let dt = Rules { thai: true, ..d };
        let all = Rules {
            every_n: true,
            double_apart: true,
            ..d
        };
        let allt = Rules { thai: true, ..all };
        for line in [
            "karaoke",
            "kyou wa",
            "zen'in",
            "konnichiwa",
            "somatta",
            "ほんとう",
            "東京 love story",
            "kimi wo love shiteru",
            "dakishimete beautiful",
            "sakura, sakura",
            "kimi \"ai\"",
            "ka\\Nra",
            "{\\b1}ka{\\b0}ra",
            "I don'{\\i1}t know",
            "kara{ke",
            "2kara",
            "ka$ra",
            "e\u{0301}te caf\u{00E9}",
            "한국어 \u{1F44D}\u{1F3FD}",
            "مرحبا नमस्ते",
        ] {
            assert_eq!(syllables(line, dt), syllables(line, d));
            assert_eq!(syllables(line, allt), syllables(line, all));
        }
    }

    // parity: KaraokeTimeByCharacter.ThaiClustersShareTheLineEqually
    #[test]
    fn thai_clusters_share_the_line_equally() {
        let mut k = AudioKaraoke::new();
        let line = KaraokeLine {
            text: to_u16("กินน้ำ"),
            start_ms: 0,
            end_ms: 900,
        };
        k.split(
            &line,
            true,
            &KaraokeSplitRules {
                thai_clusters: true,
                ..KaraokeSplitRules::default()
            },
            &KaraokeCharClass::ascii(),
        );
        assert_eq!(strings(k.syllables()), vec!["กิ", "น", "น้ำ"]);
        assert_eq!(k.times(), &[300, 600, 900]);
        k.split(
            &line,
            true,
            &KaraokeSplitRules::default(),
            &KaraokeCharClass::ascii(),
        );
        assert_eq!(strings(k.syllables()), vec!["กินน้ำ"]);
    }

    // parity: KaraokeAutoSplit.ALongerLineSplitsAtSpaces
    #[test]
    fn a_longer_line_splits_at_spaces() {
        let d = Rules::default();
        let mut most = String::from("{\\b1}");
        for _ in 0..(KARAOKE_AUTO_SPLIT_MOST / 2) {
            most.push_str("ka");
        }
        let split = syllables(&most, d);
        assert_eq!(
            split.bytes().filter(|&b| b == b'|').count(),
            KARAOKE_AUTO_SPLIT_MOST / 2 - 1
        );
        let mut over = most;
        over.push('k');
        assert_eq!(syllables(&over, d), "");
        let mut longer = "a".repeat(4_000_000);
        longer.push_str(" kara");
        let began = Instant::now();
        assert_eq!(syllables(&longer, d), "");
        let mut k = AudioKaraoke::new();
        k.split(
            &KaraokeLine {
                text: to_u16(&longer),
                start_ms: 0,
                end_ms: 1000,
            },
            true,
            &KaraokeSplitRules::default(),
            &KaraokeCharClass::ascii(),
        );
        assert_eq!(k.count(), 2);
        assert_eq!(from_u16(&k.syllables()[1]), "kara");
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    // parity: KaraokeWeight.VisibleCharactersOnly
    #[test]
    fn visible_characters_only() {
        let ascii = KaraokeCharClass::ascii();
        assert_eq!(karaoke_weight(&to_u16("ka, ra"), &ascii), 4);
        assert_eq!(karaoke_weight(&to_u16("{\\b1}ka"), &ascii), 2);
        assert_eq!(karaoke_weight(&to_u16("ka\\Nra\\h"), &ascii), 4);
        assert_eq!(karaoke_weight(&to_u16("don't"), &ascii), 5);
        assert_eq!(karaoke_weight(&to_u16("'ka'"), &ascii), 2);
        assert_eq!(karaoke_weight(&to_u16("ka$"), &ascii), 3);
        assert_eq!(karaoke_weight(&to_u16(" \u{1F44D}\u{1F3FD}a"), &ascii), 2);
        assert_eq!(karaoke_weight(&to_u16("e\u{0301}"), &ascii), 1);
    }

    // parity: KaraokeTimeByCharacter.NewSyllablesShareTheLineByCharacter
    #[test]
    fn new_syllables_share_the_line_by_character() {
        let mut k = AudioKaraoke::new();
        let ascii = KaraokeCharClass::ascii();
        let rules = KaraokeSplitRules::default();
        k.split(
            &KaraokeLine {
                text: to_u16("sakura saku"),
                start_ms: 0,
                end_ms: 1000,
            },
            true,
            &rules,
            &ascii,
        );
        assert_eq!(strings(k.syllables()), vec!["sa", "ku", "ra ", "sa", "ku"]);
        assert_eq!(k.times(), &[200, 400, 600, 800, 1000]);
        k.split(
            &KaraokeLine {
                text: to_u16("ka ra\\Nkiss"),
                start_ms: 0,
                end_ms: 800,
            },
            false,
            &rules,
            &ascii,
        );
        assert_eq!(k.times(), &[200, 400, 800]);
        k.split(
            &KaraokeLine {
                text: to_u16("... ka"),
                start_ms: 0,
                end_ms: 1000,
            },
            false,
            &rules,
            &ascii,
        );
        assert_eq!(k.times(), &[330, 1000]);
    }

    // parity: KaraokeGraphemes.ALetterIsNeverHalfACharacter
    #[test]
    fn a_letter_is_never_half_a_character() {
        assert!(karaoke_continues_grapheme(&to_u16("\u{20BB7}"), 1));
        assert!(karaoke_continues_grapheme(&to_u16("e\u{0301}"), 1));
        assert!(karaoke_continues_grapheme(&to_u16("\u{2764}\u{FE0F}"), 1));
        assert!(karaoke_continues_grapheme(
            &to_u16("\u{1F468}\u{200D}\u{1F469}"),
            3
        ));
        assert!(!karaoke_continues_grapheme(&to_u16("ab"), 1));
        assert!(karaoke_continues_grapheme(
            &to_u16("\u{1112}\u{1161}\u{11AB}"),
            1
        ));
        assert!(karaoke_continues_grapheme(
            &to_u16("\u{1112}\u{1161}\u{11AB}"),
            2
        ));
        assert!(karaoke_continues_grapheme(&to_u16("\u{D558}\u{11AB}"), 1));
        assert!(!karaoke_continues_grapheme(&to_u16("\u{D55C}\u{1161}"), 1));
        assert!(!karaoke_continues_grapheme(&to_u16("\u{11AB}\u{1112}"), 1));
        assert!(karaoke_continues_grapheme(&to_u16("\u{0915}\u{093E}"), 1));
        assert!(karaoke_continues_grapheme(&to_u16("\u{0B95}\u{0BCA}"), 1));
        assert!(karaoke_continues_grapheme(&to_u16("\u{1F1EF}\u{1F1F5}"), 2));
        assert!(!karaoke_continues_grapheme(
            &to_u16("\u{1F1EF}\u{1F1F5}\u{1F1F0}\u{1F1F7}"),
            4
        ));
        assert!(!karaoke_continues_grapheme(&to_u16("\u{0915}\u{0916}"), 1));
        let mut marked = vec![b'a' as u16];
        marked.extend(std::iter::repeat_n(0x0301u16, 200));
        marked.push(b'b' as u16);
        assert_eq!(karaoke_grapheme_prefix(&marked, 1), 201);
        assert_eq!(karaoke_grapheme_prefix(&marked, 2), 202);
        assert_eq!(karaoke_grapheme_prefix(&to_u16("\u{20BB7}a"), 1), 2);
        assert_eq!(karaoke_grapheme_prefix(&to_u16("e\u{0301}x"), 1), 2);

        let mut k = kara("{\\k20}\u{20BB7}野", 0, 1000);
        assert_eq!(k.letters(0, 1), (to_u16("{}\u{20BB7}"), to_u16("野")));
        assert!(k.split_syllable(0, 1, 0));
        assert_eq!(from_u16(&k.text(0)), "{\\k10}\u{20BB7}{\\k10}野");
        let jamo = kara(
            "{\\k20}\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}",
            0,
            1000,
        );
        assert_eq!(
            jamo.letters(0, 1),
            (
                to_u16("{}\u{1112}\u{1161}\u{11AB}"),
                to_u16("\u{1100}\u{116E}\u{11A8}")
            )
        );
        let hindi = kara("{\\k30}नमस्ते", 0, 1000);
        assert_eq!(hindi.letters(0, 1), (to_u16("{}न"), to_u16("मस्ते")));
        assert_eq!(hindi.letters(0, 2).0, to_u16("{}नम"));
        let blocked = kara("{\\k20}a{\\b1}\u{0301}b", 0, 1000);
        assert_eq!(
            blocked.letters(0, 1),
            (to_u16("{}a{\\b1}\u{0301}"), to_u16("b"))
        );
        assert_eq!(
            karaoke_weight(&to_u16("a{\\b1}\u{0301}b"), &KaraokeCharClass::ascii()),
            2
        );
        assert_eq!(karaoke_letter_end(&to_u16("a{\\b1}b"), 0), 1);
        assert_eq!(karaoke_letter_end(&to_u16("a{\\b1"), 0), 1);
        let marks: String = std::iter::repeat_n('\u{0301}', 60).collect();
        let joined = to_u16(&format!("\u{1F600}{marks}\u{200D}\u{1F600}b"));
        assert_eq!(karaoke_grapheme_prefix(&joined, 1), joined.len() - 1);
        let marks62: String = std::iter::repeat_n('\u{0301}', 62).collect();
        let blocked2 = to_u16(&format!("\u{1F600}{{\\b1}}{marks62}\u{200D}\u{1F600}b"));
        assert_eq!(karaoke_letter_end(&blocked2, 0), blocked2.len() - 1);
        let breaks = kara("{\\k20}a\\Nb", 0, 1000);
        assert_eq!(breaks.letters(0, 2), (to_u16("{}a\\N"), to_u16("b")));
    }

    // parity: KaraokeRoundTrip.TaggedLinesComeBackUnchanged
    #[test]
    fn tagged_lines_come_back_unchanged() {
        let lines = [
            "{\\k20}ka{\\k30}ra{\\k50}o{\\k40}ke",
            "{\\kf20}ka{\\ko30}ra{\\K50}o{\\k40}ke",
            "{\\k20\\fs20}ka{\\fs30\\k30}ra{\\k10}{\\i1}o{\\k40}ke{\\i0}",
            "{\\an8\\k20}ka{\\k30}ra",
            "{\\an8}{\\k20}ka{\\k30}ra",
            "{\\k20}{\\b1}ka{\\k30}{\\b0}ra",
            "{\\k20}ka {\\k30}ra\\N{\\k25}o",
            "{\\k0}{\\k20}ka{\\k0}",
            "{\\k20\\-singer1}ka{\\k30\\1c&H0000FF&}ra",
            "{\\k20}ka{\\b1}{\\k30}ra",
            "ab{\\k20}cd{\\k30}ef",
            "{\\kf150}long{\\k5}",
            "{\\K15}ka{\\K25}ra",
            "{\\k020}ka{\\k30}ra",
            "{\\k10\\k20}x",
            "{\\k20}か{\\k30}ら",
            "{\\k20}ka{note}{\\k30}ra",
            "{\\k20}ka{\\k30}ra{\\i1}",
            "{\\k12.5}ka{\\k30}ra",
            "{\\k20}ka{}ra{\\k30}to",
            "{\\k20}ka{\\k30}ra{\\kt10}",
        ];
        for line in lines {
            let mut k = AudioKaraoke::new();
            k.split(
                &KaraokeLine {
                    text: to_u16(line),
                    start_ms: 1000,
                    end_ms: 9000,
                },
                true,
                &KaraokeSplitRules::default(),
                &KaraokeCharClass::ascii(),
            );
            assert_eq!(from_u16(&k.text(1000)), line);
        }
    }

    // parity: KaraokeRoundTrip.OnlyTheChangedTimesAreWrittenAgain
    #[test]
    fn only_the_changed_times_are_written_again() {
        let mut k = kara("{\\k020}ka{\\k12.5}ra{\\k30}o", 1000, 9000);
        k.times_mut()[1] += 100;
        assert_eq!(from_u16(&k.text(1000)), "{\\k020}ka{\\k22}ra{\\k20}o");
    }

    // parity: KaraokeRoundTrip.KtIsNoSyllable
    #[test]
    fn kt_is_no_syllable() {
        let k = kara("{\\k20}ka{\\kt10}{\\k30}ra", 1000, 9000);
        assert_eq!(strings(k.tags()), vec!["k", "k"]);
        assert_eq!(k.times(), &[1200, 1500]);
        assert_eq!(from_u16(&k.text(1000)), "{\\k20}ka{\\kt10}{\\k30}ra");
    }

    // parity: KaraokeSplitAt.TheTimeChoosesTheLetter
    #[test]
    fn the_time_chooses_the_letter() {
        let mut k = kara("{\\k100}sakura", 0, 2000);
        assert!(k.split_at(0, 334, 0));
        assert_eq!(strings(k.syllables()), vec!["{}sa", "kura"]);
        assert_eq!(k.times(), &[330, 1000]);
        assert_eq!(from_u16(&k.text(0)), "{\\k33}sa{\\k67}kura");
        let mut spaced = kara("{\\k100}ka, ra", 0, 2000);
        assert!(spaced.split_at(0, 500, 0));
        assert_eq!(strings(spaced.syllables()), vec!["{}ka, ", "ra"]);
        let mut edge = kara("{\\k100}sakura", 0, 2000);
        assert!(edge.split_at(0, 40, 0));
        assert_eq!(from_u16(&edge.text(0)), "{\\k4}{\\k96}sakura");
    }

    // parity: KaraokeSplitAt.OnlyInsideTheSyllable
    #[test]
    fn only_inside_the_syllable() {
        let mut k = kara("{\\k50}ka{\\k50}ra", 0, 2000);
        assert!(!k.split_at(0, 0, 0));
        assert!(!k.split_at(0, 500, 0));
        assert!(!k.split_at(0, 5, 0));
        assert!(!k.split_at(1, 300, 0));
        assert!(!k.split_at(2, 800, 0));
        assert_eq!(k.count(), 2);
    }

    // parity: KaraokeMoveStart.AnEarlierStartIsALeadSyllable
    #[test]
    fn an_earlier_start_is_a_lead_syllable() {
        let mut k = kara("{\\k50}ka{\\k50}ra", 1000, 2000);
        k.current = 1;
        k.move_start(1000, 800);
        assert_eq!(strings(k.syllables()), vec!["", "{}ka", "{}ra"]);
        assert_eq!(k.times(), &[1000, 1500, 2000]);
        assert_eq!(k.current, 2);
        assert_eq!(from_u16(&k.text(800)), "{\\k20}{\\k50}ka{\\k50}ra");
        k.move_start(800, 600);
        assert_eq!(k.count(), 3);
        assert_eq!(from_u16(&k.text(600)), "{\\k40}{\\k50}ka{\\k50}ra");
        k.move_start(600, 1000);
        assert_eq!(from_u16(&k.text(1000)), "{\\k50}ka{\\k50}ra");
        assert_eq!(k.current, 1);
    }

    // parity: KaraokeMoveStart.ALaterStartCutsTheSyllablesItPasses
    #[test]
    fn a_later_start_cuts_the_syllables_it_passes() {
        let mut k = kara("{\\k50}ka{\\k50}ra", 1000, 2000);
        k.move_start(1000, 1600);
        assert_eq!(k.times(), &[1600, 2000]);
        assert_eq!(from_u16(&k.text(1600)), "{\\k0}ka{\\k40}ra");
        let mut lead = kara("{\\k30}{\\k50}ka", 1000, 2000);
        lead.move_start(1000, 1100);
        assert_eq!(from_u16(&lead.text(1100)), "{\\k20}{\\k50}ka");
    }

    // parity: KaraokeMoveStart.ALineReadInPiecesIsTheWholeLine
    #[test]
    fn a_line_read_in_pieces_is_the_whole_line() {
        let parts: Vec<Vec<u16>> = [
            "{\\k10}",
            "{\\K25}",
            "{\\kf7}",
            "{\\ko0}",
            "{\\k0}",
            "{\\b1}",
            "{\\b1\\k12}",
            "{\\k3\\i1}",
            "{\\kt50}",
            "{\\k}",
            "{\\kx}",
            "{\\k5\\k6}",
            "ka",
            "ra",
            " ",
            "{",
            "}",
            "\\k5",
            "\\N",
            "o\u{0301}",
        ]
        .into_iter()
        .map(to_u16)
        .collect();
        let starts = [
            (1000, 800),
            (1000, 1010),
            (1000, 1500),
            (1000, 995),
            (1000, 3000),
        ];
        let mut state = 276u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 33) as usize
        };
        for _ in 0..4000 {
            let mut text = to_u16("{\\k20}");
            let count = next() % 24;
            for _ in 0..count {
                text.extend_from_slice(&parts[next() % parts.len()]);
            }
            let (from, to) = starts[next() % starts.len()];
            assert_eq!(
                karaoke_keep_syllables(&text, from, to, 9000, 2),
                karaoke_keep_syllables(&text, from, to, 9000, i32::MAX)
            );
        }
        let mut text = to_u16("{\\b1}");
        for i in 0..3000 {
            text.extend_from_slice(&to_u16(if i % 3 != 0 { "{\\k0}" } else { "{\\k2}ka" }));
        }
        for (from, to) in starts {
            assert_eq!(
                karaoke_keep_syllables(&text, from, to, 9000, 1024),
                karaoke_keep_syllables(&text, from, to, 9000, i32::MAX)
            );
        }
    }

    // parity: KaraokeMoveStart.OneHugeBlockLeavesTheTextAsItIs
    #[test]
    fn one_huge_block_leaves_the_text_as_it_is() {
        let mut fits = String::from("{");
        for _ in 0..(16 * 1024) {
            fits.push_str("\\k0");
        }
        fits.push_str("}x");
        assert!(karaoke_keep_syllables(&to_u16(&fits), 1000, 800, 9000, 1024).is_some());
        let mut block = String::from("{");
        for _ in 0..1_000_000 {
            block.push_str("\\k0");
        }
        block.push_str("}x");
        let block_u16 = to_u16(&block);
        let began = Instant::now();
        assert_eq!(
            karaoke_keep_syllables(&block_u16, 1000, 800, 9000, 1024),
            None
        );
        assert_eq!(karaoke_keep_syllables(&block_u16, 1000, 800, 9000, 2), None);
        assert!(began.elapsed() < Duration::from_secs(1));
    }

    // parity: KaraokeMoveStart.TheLinesTextKeepsItsSyllables
    #[test]
    fn the_lines_text_keeps_its_syllables() {
        assert_eq!(
            karaoke_keep_syllables(&to_u16("{\\k50}ka{\\k50}ra"), 1000, 800, 9000, 1024),
            Some(to_u16("{\\k20}{\\k50}ka{\\k50}ra"))
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("{\\b1}ka{\\k50}ra"), 1000, 800, 9000, 1024),
            Some(to_u16("{\\k20}{\\b1}ka{\\k50}ra"))
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("karaoke"), 1000, 800, 9000, 1024),
            None
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("{\\k50}ka"), 1000, 1000, 9000, 1024),
            None
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("\\k50 ka{\\b1}"), 1000, 800, 9000, 1024),
            None
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("{\\b1}{\\k50 ka"), 1000, 800, 9000, 1024),
            None
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("{\\k20}ka{\\k30"), 1000, 800, 2000, 1024),
            None
        );
        assert_eq!(
            karaoke_keep_syllables(&to_u16("{\\k20}ka{\\k30"), 1000, 1300, 2000, 1024),
            None
        );
        assert!(
            karaoke_keep_syllables(&to_u16("{\\k20}ka{\\k30}ra{"), 1000, 800, 2000, 1024).is_some()
        );
        let mut unclosed = String::from("{");
        for _ in 0..100_000 {
            unclosed.push_str("\\k0");
        }
        let unclosed_u16 = to_u16(&unclosed);
        let began = Instant::now();
        assert_eq!(
            karaoke_keep_syllables(&unclosed_u16, 1000, 800, 9000, 1024),
            None
        );
        assert!(began.elapsed() < Duration::from_secs(1));
    }

    // parity: KaraokeRoundTrip.LongLinesAreReadAndWrittenInOnePass
    #[test]
    fn long_lines_are_read_and_written_in_one_pass() {
        let mut prefixed = "a".repeat(2_000_000);
        prefixed.push('{');
        for _ in 0..16384 {
            prefixed.push_str("\\k0");
        }
        prefixed.push_str("}x");
        let prefixed_u16 = to_u16(&prefixed);
        let start = Instant::now();
        assert!(karaoke_keep_syllables(&prefixed_u16, 1000, 800, 9000, 1024).is_some());
        assert!(start.elapsed() < Duration::from_secs(2));

        let mut block = String::from("{");
        for _ in 0..20_000 {
            block.push_str("\\k0\\bord1");
        }
        block.push_str("}x");
        let began = Instant::now();
        let tags = kara(&block, 0, 1000);
        assert_eq!(from_u16(&tags.text(0)), block);
        assert!(began.elapsed() < Duration::from_secs(2));

        let letters = "a".repeat(200_000);
        let began = Instant::now();
        let plain = kara(&format!("{{\\k100}}{letters}"), 0, 1000);
        assert_eq!(plain.letters(0, 100_000).1.len(), 100_000);
        assert_eq!(
            karaoke_weight(&to_u16(&letters), &KaraokeCharClass::ascii()),
            200_000
        );
        assert!(began.elapsed() < Duration::from_secs(2));

        let mut cut = String::from("a");
        for _ in 0..100_000 {
            cut.push_str("{x}\u{0301}");
        }
        let cut_u16 = to_u16(&cut);
        let began = Instant::now();
        assert!(karaoke_letter_end(&cut_u16, 0) > 4 * 16);
        assert!(karaoke_weight(&cut_u16, &KaraokeCharClass::ascii()) > 0);
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    // parity: KaraokeKfSwitch.LongSyllablesSwitchInOneStep
    #[test]
    fn long_syllables_switch_in_one_step() {
        let mut k = kara("{\\k20}ka{\\k150}raa{\\k120}o{\\K150}ke", 0, 9000);
        assert!(k.switch_long_to_kf(1000, 0));
        assert_eq!(strings(k.tags()), vec!["k", "kf", "kf", "K"]);
        assert_eq!(
            from_u16(&k.text(0)),
            "{\\k20}ka{\\kf150}raa{\\kf120}o{\\K150}ke"
        );
        assert!(k.switch_long_to_kf(1000, 0));
        assert_eq!(
            from_u16(&k.text(0)),
            "{\\k20}ka{\\k150}raa{\\k120}o{\\K150}ke"
        );
        let mut mixed = kara("{\\kf150}a{\\k150}b", 0, 9000);
        assert!(mixed.switch_long_to_kf(1000, 0));
        assert_eq!(strings(mixed.tags()), vec!["kf", "kf"]);
        let mut short = kara("{\\k20}ka{\\k30}ra", 0, 9000);
        assert!(!short.switch_long_to_kf(1000, 0));
        assert_eq!(strings(short.tags()), vec!["k", "k"]);
    }
}
