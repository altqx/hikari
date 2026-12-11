use std::fs::File;
use std::io::{BufRead, BufReader};
use std::ops::{BitOr, BitOrAssign};
use std::path::Path;

/// Writing scripts recognized for multi-dictionary spell-check routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Script {
    Latin = 0,
    Cyrillic = 1,
    Greek = 2,
    Armenian = 3,
    Georgian = 4,
    Hebrew = 5,
    Arabic = 6,
    Devanagari = 7,
    Bengali = 8,
    Gurmukhi = 9,
    Gujarati = 10,
    Oriya = 11,
    Tamil = 12,
    Telugu = 13,
    Kannada = 14,
    Malayalam = 15,
    Sinhala = 16,
    Thai = 17,
    Lao = 18,
    Tibetan = 19,
    Myanmar = 20,
    Khmer = 21,
    Ethiopic = 22,
    Hangul = 23,
    Kana = 24,
    Han = 25,
}

impl Script {
    pub const ALL: [Script; 26] = [
        Script::Latin,
        Script::Cyrillic,
        Script::Greek,
        Script::Armenian,
        Script::Georgian,
        Script::Hebrew,
        Script::Arabic,
        Script::Devanagari,
        Script::Bengali,
        Script::Gurmukhi,
        Script::Gujarati,
        Script::Oriya,
        Script::Tamil,
        Script::Telugu,
        Script::Kannada,
        Script::Malayalam,
        Script::Sinhala,
        Script::Thai,
        Script::Lao,
        Script::Tibetan,
        Script::Myanmar,
        Script::Khmer,
        Script::Ethiopic,
        Script::Hangul,
        Script::Kana,
        Script::Han,
    ];

    const fn bit(self) -> u32 {
        1u32 << (self as u8)
    }
}

/// Bitset of [`Script`] values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Scripts(u32);

impl Scripts {
    pub const EMPTY: Self = Self(0);

    pub const fn from_script(script: Script) -> Self {
        Self(script.bit())
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn has(self, script: Script) -> bool {
        (self.0 & script.bit()) != 0
    }

    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl From<Script> for Scripts {
    fn from(script: Script) -> Self {
        Self::from_script(script)
    }
}

impl BitOr for Scripts {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        self.union(rhs)
    }
}

impl BitOr<Script> for Scripts {
    type Output = Self;
    fn bitor(self, rhs: Script) -> Self {
        self.union(Self::from_script(rhs))
    }
}

impl BitOr for Script {
    type Output = Scripts;
    fn bitor(self, rhs: Script) -> Scripts {
        Scripts::from_script(self).union(Scripts::from_script(rhs))
    }
}

impl BitOrAssign<Script> for Scripts {
    fn bitor_assign(&mut self, rhs: Script) {
        self.0 |= rhs.bit();
    }
}

impl BitOrAssign<Scripts> for Scripts {
    fn bitor_assign(&mut self, rhs: Scripts) {
        self.0 |= rhs.0;
    }
}

const RANGES: &[(u32, u32, Script)] = &[
    (0x0041, 0x005A, Script::Latin),
    (0x0061, 0x007A, Script::Latin),
    (0x00AA, 0x00AA, Script::Latin),
    (0x00BA, 0x00BA, Script::Latin),
    (0x00C0, 0x00D6, Script::Latin),
    (0x00D8, 0x00F6, Script::Latin),
    (0x00F8, 0x02AF, Script::Latin),
    (0x0370, 0x03FF, Script::Greek),
    (0x0400, 0x052F, Script::Cyrillic),
    (0x0531, 0x058F, Script::Armenian),
    (0x0591, 0x05FF, Script::Hebrew),
    (0x0600, 0x06FF, Script::Arabic),
    (0x0750, 0x077F, Script::Arabic),
    (0x0870, 0x08FF, Script::Arabic),
    (0x0900, 0x097F, Script::Devanagari),
    (0x0980, 0x09FF, Script::Bengali),
    (0x0A00, 0x0A7F, Script::Gurmukhi),
    (0x0A80, 0x0AFF, Script::Gujarati),
    (0x0B00, 0x0B7F, Script::Oriya),
    (0x0B80, 0x0BFF, Script::Tamil),
    (0x0C00, 0x0C7F, Script::Telugu),
    (0x0C80, 0x0CFF, Script::Kannada),
    (0x0D00, 0x0D7F, Script::Malayalam),
    (0x0D80, 0x0DFF, Script::Sinhala),
    (0x0E00, 0x0E7F, Script::Thai),
    (0x0E80, 0x0EFF, Script::Lao),
    (0x0F00, 0x0FFF, Script::Tibetan),
    (0x1000, 0x109F, Script::Myanmar),
    (0x10A0, 0x10FF, Script::Georgian),
    (0x1100, 0x11FF, Script::Hangul),
    (0x1200, 0x139F, Script::Ethiopic),
    (0x1780, 0x17FF, Script::Khmer),
    (0x1C80, 0x1C8F, Script::Cyrillic),
    (0x1C90, 0x1CBF, Script::Georgian),
    (0x1D00, 0x1D7F, Script::Latin),
    (0x1E00, 0x1EFF, Script::Latin),
    (0x1F00, 0x1FFF, Script::Greek),
    (0x2C60, 0x2C7F, Script::Latin),
    (0x2D00, 0x2D2F, Script::Georgian),
    (0x2D80, 0x2DDF, Script::Ethiopic),
    (0x2DE0, 0x2DFF, Script::Cyrillic),
    (0x2E80, 0x2FDF, Script::Han),
    (0x3005, 0x3005, Script::Han),
    (0x3007, 0x3007, Script::Han),
    (0x3021, 0x3029, Script::Han),
    (0x3041, 0x30FF, Script::Kana),
    (0x3131, 0x318E, Script::Hangul),
    (0x31F0, 0x31FF, Script::Kana),
    (0x3400, 0x4DBF, Script::Han),
    (0x4E00, 0x9FFF, Script::Han),
    (0xA640, 0xA69F, Script::Cyrillic),
    (0xA720, 0xA7FF, Script::Latin),
    (0xA8E0, 0xA8FF, Script::Devanagari),
    (0xA960, 0xA97F, Script::Hangul),
    (0xA9E0, 0xA9FF, Script::Myanmar),
    (0xAA60, 0xAA7F, Script::Myanmar),
    (0xAB30, 0xAB6F, Script::Latin),
    (0xAC00, 0xD7A3, Script::Hangul),
    (0xD7B0, 0xD7FF, Script::Hangul),
    (0xF900, 0xFAFF, Script::Han),
    (0xFB00, 0xFB06, Script::Latin),
    (0xFB13, 0xFB17, Script::Armenian),
    (0xFB1D, 0xFB4F, Script::Hebrew),
    (0xFB50, 0xFDFF, Script::Arabic),
    (0xFE70, 0xFEFF, Script::Arabic),
    (0xFF21, 0xFF3A, Script::Latin),
    (0xFF41, 0xFF5A, Script::Latin),
    (0xFF66, 0xFF9D, Script::Kana),
    (0xFFA0, 0xFFDC, Script::Hangul),
    (0x11FC0, 0x11FFF, Script::Tamil),
    (0x1B000, 0x1B16F, Script::Kana),
    (0x20000, 0x3134F, Script::Han),
];

const NUMBERS: &[(u32, u32)] = &[
    (0x0660, 0x0669),
    (0x06F0, 0x06F9),
    (0x0966, 0x096F),
    (0x09E6, 0x09EF),
    (0x0A66, 0x0A6F),
    (0x0AE6, 0x0AEF),
    (0x0B66, 0x0B6F),
    (0x0BE6, 0x0BF2),
    (0x0C66, 0x0C6F),
    (0x0CE6, 0x0CEF),
    (0x0D66, 0x0D6F),
    (0x0DE6, 0x0DEF),
    (0x0E50, 0x0E59),
    (0x0ED0, 0x0ED9),
    (0x0F20, 0x0F33),
    (0x1040, 0x1049),
    (0x1090, 0x1099),
    (0x1369, 0x137C),
    (0x17E0, 0x17E9),
    (0x17F0, 0x17F9),
    (0xA9F0, 0xA9F9),
    (0x11FC0, 0x11FD4),
];

const KANA_HAN: Scripts =
    Scripts::from_script(Script::Kana).union(Scripts::from_script(Script::Han));

const LANGUAGES: &[(&str, Scripts)] = &[
    ("am", Scripts::from_script(Script::Ethiopic)),
    ("ar", Scripts::from_script(Script::Arabic)),
    ("as", Scripts::from_script(Script::Bengali)),
    ("ba", Scripts::from_script(Script::Cyrillic)),
    ("be", Scripts::from_script(Script::Cyrillic)),
    ("bg", Scripts::from_script(Script::Cyrillic)),
    ("bn", Scripts::from_script(Script::Bengali)),
    ("bo", Scripts::from_script(Script::Tibetan)),
    ("ckb", Scripts::from_script(Script::Arabic)),
    ("cv", Scripts::from_script(Script::Cyrillic)),
    ("dz", Scripts::from_script(Script::Tibetan)),
    ("el", Scripts::from_script(Script::Greek)),
    ("fa", Scripts::from_script(Script::Arabic)),
    ("grc", Scripts::from_script(Script::Greek)),
    ("gu", Scripts::from_script(Script::Gujarati)),
    ("he", Scripts::from_script(Script::Hebrew)),
    ("hi", Scripts::from_script(Script::Devanagari)),
    ("hy", Scripts::from_script(Script::Armenian)),
    ("iw", Scripts::from_script(Script::Hebrew)),
    ("ja", KANA_HAN),
    ("ka", Scripts::from_script(Script::Georgian)),
    ("kk", Scripts::from_script(Script::Cyrillic)),
    ("km", Scripts::from_script(Script::Khmer)),
    ("kn", Scripts::from_script(Script::Kannada)),
    ("ko", Scripts::from_script(Script::Hangul)),
    ("kok", Scripts::from_script(Script::Devanagari)),
    ("ky", Scripts::from_script(Script::Cyrillic)),
    ("lo", Scripts::from_script(Script::Lao)),
    ("mai", Scripts::from_script(Script::Devanagari)),
    ("mk", Scripts::from_script(Script::Cyrillic)),
    ("ml", Scripts::from_script(Script::Malayalam)),
    ("mn", Scripts::from_script(Script::Cyrillic)),
    ("mr", Scripts::from_script(Script::Devanagari)),
    ("my", Scripts::from_script(Script::Myanmar)),
    ("ne", Scripts::from_script(Script::Devanagari)),
    ("or", Scripts::from_script(Script::Oriya)),
    ("pa", Scripts::from_script(Script::Gurmukhi)),
    ("ps", Scripts::from_script(Script::Arabic)),
    ("ru", Scripts::from_script(Script::Cyrillic)),
    ("sa", Scripts::from_script(Script::Devanagari)),
    ("si", Scripts::from_script(Script::Sinhala)),
    ("sr", Scripts::from_script(Script::Cyrillic)),
    ("ta", Scripts::from_script(Script::Tamil)),
    ("te", Scripts::from_script(Script::Telugu)),
    ("tg", Scripts::from_script(Script::Cyrillic)),
    ("th", Scripts::from_script(Script::Thai)),
    ("ti", Scripts::from_script(Script::Ethiopic)),
    ("tt", Scripts::from_script(Script::Cyrillic)),
    ("ug", Scripts::from_script(Script::Arabic)),
    ("uk", Scripts::from_script(Script::Cyrillic)),
    ("ur", Scripts::from_script(Script::Arabic)),
    ("yi", Scripts::from_script(Script::Hebrew)),
    ("zh", Scripts::from_script(Script::Han)),
];

const SCRIPT_TAGS: &[(&str, Scripts)] = &[
    ("arab", Scripts::from_script(Script::Arabic)),
    ("armn", Scripts::from_script(Script::Armenian)),
    ("beng", Scripts::from_script(Script::Bengali)),
    ("cyrl", Scripts::from_script(Script::Cyrillic)),
    ("deva", Scripts::from_script(Script::Devanagari)),
    ("ethi", Scripts::from_script(Script::Ethiopic)),
    ("geor", Scripts::from_script(Script::Georgian)),
    ("grek", Scripts::from_script(Script::Greek)),
    ("gujr", Scripts::from_script(Script::Gujarati)),
    ("guru", Scripts::from_script(Script::Gurmukhi)),
    ("hang", Scripts::from_script(Script::Hangul)),
    ("hani", Scripts::from_script(Script::Han)),
    ("hans", Scripts::from_script(Script::Han)),
    ("hant", Scripts::from_script(Script::Han)),
    ("hebr", Scripts::from_script(Script::Hebrew)),
    ("hira", Scripts::from_script(Script::Kana)),
    ("jpan", KANA_HAN),
    ("kana", Scripts::from_script(Script::Kana)),
    ("khmr", Scripts::from_script(Script::Khmer)),
    ("knda", Scripts::from_script(Script::Kannada)),
    ("kore", Scripts::from_script(Script::Hangul)),
    ("laoo", Scripts::from_script(Script::Lao)),
    ("latn", Scripts::from_script(Script::Latin)),
    ("mlym", Scripts::from_script(Script::Malayalam)),
    ("mymr", Scripts::from_script(Script::Myanmar)),
    ("orya", Scripts::from_script(Script::Oriya)),
    ("sinh", Scripts::from_script(Script::Sinhala)),
    ("taml", Scripts::from_script(Script::Tamil)),
    ("telu", Scripts::from_script(Script::Telugu)),
    ("thai", Scripts::from_script(Script::Thai)),
    ("tibt", Scripts::from_script(Script::Tibetan)),
];

const LATIN_LANGUAGES: &[&str] = &[
    "af", "an", "ast", "az", "br", "bs", "ca", "cs", "cy", "da", "de", "en", "eo", "es", "et",
    "eu", "fi", "fil", "fo", "fr", "fur", "fy", "ga", "gd", "gl", "gug", "ha", "haw", "hr", "ht",
    "hu", "ia", "id", "is", "it", "ku", "la", "lb", "lt", "lv", "mg", "mi", "ms", "mt", "nb", "nl",
    "nn", "no", "oc", "pl", "pt", "qu", "rm", "ro", "rw", "sc", "sk", "sl", "so", "sq", "sv", "sw",
    "tl", "tn", "tr", "uz", "vi", "wa", "xh", "yo", "zu",
];

fn find_tag(tag: &str, table: &[(&str, Scripts)]) -> Option<Scripts> {
    table
        .binary_search_by_key(&tag, |&(k, _)| k)
        .ok()
        .map(|i| table[i].1)
}

/// Returns the writing script of a letter code point, or `None` for digits, diacritics, and punctuation.
pub fn script_of(c: char) -> Option<Script> {
    let cp = c as u32;
    let idx = RANGES.partition_point(|&(first, _, _)| first <= cp);
    if idx == 0 {
        return None;
    }
    let &(_, last, script) = &RANGES[idx - 1];
    if cp > last {
        return None;
    }
    let num_idx = NUMBERS.partition_point(|&(first, _)| first <= cp);
    if num_idx > 0 && cp <= NUMBERS[num_idx - 1].1 {
        return None;
    }
    Some(script)
}

/// All writing scripts present among the letters of `word`.
pub fn word_scripts(word: &str) -> Scripts {
    let mut out = Scripts::EMPTY;
    for ch in word.chars() {
        if let Some(script) = script_of(ch) {
            out |= script;
        }
    }
    out
}

/// Script with the highest letter count in `text`, or `None` if `text` has no script letters.
pub fn dominant_script(text: &str) -> Option<Script> {
    let mut counts = [0usize; 26];
    for ch in text.chars() {
        if let Some(script) = script_of(ch) {
            counts[script as usize] += 1;
        }
    }
    let (best_idx, &best_count) = counts
        .iter()
        .enumerate()
        .max_by(|(i1, c1), (i2, c2)| c1.cmp(c2).then_with(|| i2.cmp(i1)))?;
    if best_count == 0 {
        None
    } else {
        Some(Script::ALL[best_idx])
    }
}

fn lower_ascii_stack<'a, const N: usize>(s: &str, buf: &'a mut [u8; N]) -> Option<&'a str> {
    if s.len() > N || !s.is_ascii() {
        return None;
    }
    for (dst, &src) in buf.iter_mut().zip(s.as_bytes()) {
        *dst = src.to_ascii_lowercase();
    }
    std::str::from_utf8(&buf[..s.len()]).ok()
}

/// Scripts implied by a dictionary symbol (e.g. `en_US`, `ko_KR`, `sr_Latn_RS`).
pub fn dictionary_scripts(symbol: &str) -> Scripts {
    let mut parts = symbol.split(['_', '-', '.', '@']);
    let first = parts.next().unwrap_or("");
    let mut stack = [0u8; 8];
    for part in parts {
        if part.len() == 4
            && let Some(lower) = lower_ascii_stack(part, &mut stack)
            && let Some(scripts) = find_tag(lower, SCRIPT_TAGS)
        {
            return scripts;
        }
    }
    if let Some(language) = lower_ascii_stack(first, &mut stack) {
        if let Some(scripts) = find_tag(language, LANGUAGES) {
            return scripts;
        }
        if LATIN_LANGUAGES.binary_search(&language).is_ok() {
            return Scripts::from_script(Script::Latin);
        }
    }
    Scripts::EMPTY
}

/// Infers scripts for a dictionary symbol, falling back to a UTF-8 `.aff` `TRY` line and then Latin.
pub fn scripts_of_dictionary(symbol: &str, aff: &Path) -> Scripts {
    let known = dictionary_scripts(symbol);
    if !known.is_empty() {
        return known;
    }
    let mut utf8 = false;
    let mut try_letters = String::new();
    if let Ok(file) = File::open(aff) {
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(rest) = line.strip_prefix(b"SET ") {
                let upper: String = rest
                    .iter()
                    .map(|&b| (b as char).to_ascii_uppercase())
                    .collect();
                utf8 = upper.starts_with("UTF-8");
            } else if let Some(rest) = line.strip_prefix(b"TRY ") {
                if let Ok(s) = std::str::from_utf8(rest) {
                    try_letters.push_str(s);
                }
                break;
            }
            line.clear();
        }
    }
    let script = if utf8 && !try_letters.is_empty() {
        dominant_script(&try_letters).unwrap_or(Script::Latin)
    } else {
        Script::Latin
    };
    Scripts::from_script(script)
}
