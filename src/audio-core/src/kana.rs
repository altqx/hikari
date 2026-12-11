use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanaReading {
    pub length: usize,
    pub romaji: Vec<u16>,
}

struct Entry {
    kana: &'static str,
    romaji: &'static str,
}

// MUST KILL: entry order decides which kana romaji_to_hiragana gives a reading
const TABLE: &[Entry] = &[
    Entry {
        kana: "あ",
        romaji: "a",
    },
    Entry {
        kana: "い",
        romaji: "i",
    },
    Entry {
        kana: "う",
        romaji: "u",
    },
    Entry {
        kana: "え",
        romaji: "e",
    },
    Entry {
        kana: "お",
        romaji: "o",
    },
    Entry {
        kana: "か",
        romaji: "ka",
    },
    Entry {
        kana: "き",
        romaji: "ki",
    },
    Entry {
        kana: "く",
        romaji: "ku",
    },
    Entry {
        kana: "け",
        romaji: "ke",
    },
    Entry {
        kana: "こ",
        romaji: "ko",
    },
    Entry {
        kana: "が",
        romaji: "ga",
    },
    Entry {
        kana: "ぎ",
        romaji: "gi",
    },
    Entry {
        kana: "ぐ",
        romaji: "gu",
    },
    Entry {
        kana: "げ",
        romaji: "ge",
    },
    Entry {
        kana: "ご",
        romaji: "go",
    },
    Entry {
        kana: "さ",
        romaji: "sa",
    },
    Entry {
        kana: "し",
        romaji: "shi si",
    },
    Entry {
        kana: "す",
        romaji: "su",
    },
    Entry {
        kana: "せ",
        romaji: "se",
    },
    Entry {
        kana: "そ",
        romaji: "so",
    },
    Entry {
        kana: "ざ",
        romaji: "za",
    },
    Entry {
        kana: "じ",
        romaji: "ji zi",
    },
    Entry {
        kana: "ず",
        romaji: "zu",
    },
    Entry {
        kana: "ぜ",
        romaji: "ze",
    },
    Entry {
        kana: "ぞ",
        romaji: "zo",
    },
    Entry {
        kana: "た",
        romaji: "ta",
    },
    Entry {
        kana: "ち",
        romaji: "chi ti",
    },
    Entry {
        kana: "つ",
        romaji: "tsu tu",
    },
    Entry {
        kana: "て",
        romaji: "te",
    },
    Entry {
        kana: "と",
        romaji: "to",
    },
    Entry {
        kana: "だ",
        romaji: "da",
    },
    Entry {
        kana: "で",
        romaji: "de",
    },
    Entry {
        kana: "ど",
        romaji: "do",
    },
    Entry {
        kana: "な",
        romaji: "na",
    },
    Entry {
        kana: "に",
        romaji: "ni",
    },
    Entry {
        kana: "ぬ",
        romaji: "nu",
    },
    Entry {
        kana: "ね",
        romaji: "ne",
    },
    Entry {
        kana: "の",
        romaji: "no",
    },
    Entry {
        kana: "は",
        romaji: "ha wa",
    },
    Entry {
        kana: "ひ",
        romaji: "hi",
    },
    Entry {
        kana: "ふ",
        romaji: "fu hu",
    },
    Entry {
        kana: "へ",
        romaji: "he e",
    },
    Entry {
        kana: "ほ",
        romaji: "ho",
    },
    Entry {
        kana: "ば",
        romaji: "ba",
    },
    Entry {
        kana: "び",
        romaji: "bi",
    },
    Entry {
        kana: "ぶ",
        romaji: "bu",
    },
    Entry {
        kana: "べ",
        romaji: "be",
    },
    Entry {
        kana: "ぼ",
        romaji: "bo",
    },
    Entry {
        kana: "ぱ",
        romaji: "pa",
    },
    Entry {
        kana: "ぴ",
        romaji: "pi",
    },
    Entry {
        kana: "ぷ",
        romaji: "pu",
    },
    Entry {
        kana: "ぺ",
        romaji: "pe",
    },
    Entry {
        kana: "ぽ",
        romaji: "po",
    },
    Entry {
        kana: "ま",
        romaji: "ma",
    },
    Entry {
        kana: "み",
        romaji: "mi",
    },
    Entry {
        kana: "む",
        romaji: "mu",
    },
    Entry {
        kana: "め",
        romaji: "me",
    },
    Entry {
        kana: "も",
        romaji: "mo",
    },
    Entry {
        kana: "や",
        romaji: "ya",
    },
    Entry {
        kana: "ゆ",
        romaji: "yu",
    },
    Entry {
        kana: "よ",
        romaji: "yo",
    },
    Entry {
        kana: "ら",
        romaji: "ra",
    },
    Entry {
        kana: "り",
        romaji: "ri",
    },
    Entry {
        kana: "る",
        romaji: "ru",
    },
    Entry {
        kana: "れ",
        romaji: "re",
    },
    Entry {
        kana: "ろ",
        romaji: "ro",
    },
    Entry {
        kana: "わ",
        romaji: "wa",
    },
    Entry {
        kana: "を",
        romaji: "wo o",
    },
    Entry {
        kana: "ん",
        romaji: "n n' m",
    },
    Entry {
        kana: "ゔ",
        romaji: "vu",
    },
    Entry {
        kana: "きゃ",
        romaji: "kya",
    },
    Entry {
        kana: "きゅ",
        romaji: "kyu",
    },
    Entry {
        kana: "きょ",
        romaji: "kyo",
    },
    Entry {
        kana: "ぎゃ",
        romaji: "gya",
    },
    Entry {
        kana: "ぎゅ",
        romaji: "gyu",
    },
    Entry {
        kana: "ぎょ",
        romaji: "gyo",
    },
    Entry {
        kana: "しゃ",
        romaji: "sha sya",
    },
    Entry {
        kana: "しゅ",
        romaji: "shu syu",
    },
    Entry {
        kana: "しょ",
        romaji: "sho syo",
    },
    Entry {
        kana: "しぇ",
        romaji: "she sye",
    },
    Entry {
        kana: "じゃ",
        romaji: "ja zya jya",
    },
    Entry {
        kana: "じゅ",
        romaji: "ju zyu jyu",
    },
    Entry {
        kana: "じょ",
        romaji: "jo zyo jyo",
    },
    Entry {
        kana: "じぇ",
        romaji: "je zye",
    },
    Entry {
        kana: "ちゃ",
        romaji: "cha tya cya",
    },
    Entry {
        kana: "ちゅ",
        romaji: "chu tyu cyu",
    },
    Entry {
        kana: "ちょ",
        romaji: "cho tyo cyo",
    },
    Entry {
        kana: "ちぇ",
        romaji: "che tye",
    },
    Entry {
        kana: "にゃ",
        romaji: "nya",
    },
    Entry {
        kana: "にゅ",
        romaji: "nyu",
    },
    Entry {
        kana: "にょ",
        romaji: "nyo",
    },
    Entry {
        kana: "ひゃ",
        romaji: "hya",
    },
    Entry {
        kana: "ひゅ",
        romaji: "hyu",
    },
    Entry {
        kana: "ひょ",
        romaji: "hyo",
    },
    Entry {
        kana: "びゃ",
        romaji: "bya",
    },
    Entry {
        kana: "びゅ",
        romaji: "byu",
    },
    Entry {
        kana: "びょ",
        romaji: "byo",
    },
    Entry {
        kana: "ぴゃ",
        romaji: "pya",
    },
    Entry {
        kana: "ぴゅ",
        romaji: "pyu",
    },
    Entry {
        kana: "ぴょ",
        romaji: "pyo",
    },
    Entry {
        kana: "みゃ",
        romaji: "mya",
    },
    Entry {
        kana: "みゅ",
        romaji: "myu",
    },
    Entry {
        kana: "みょ",
        romaji: "myo",
    },
    Entry {
        kana: "りゃ",
        romaji: "rya",
    },
    Entry {
        kana: "りゅ",
        romaji: "ryu",
    },
    Entry {
        kana: "りょ",
        romaji: "ryo",
    },
    Entry {
        kana: "ふぁ",
        romaji: "fa",
    },
    Entry {
        kana: "ふぃ",
        romaji: "fi",
    },
    Entry {
        kana: "ふぇ",
        romaji: "fe",
    },
    Entry {
        kana: "ふぉ",
        romaji: "fo",
    },
    Entry {
        kana: "てぃ",
        romaji: "ti di",
    },
    Entry {
        kana: "でぃ",
        romaji: "di",
    },
    Entry {
        kana: "とぅ",
        romaji: "tu",
    },
    Entry {
        kana: "どぅ",
        romaji: "du",
    },
    Entry {
        kana: "うぃ",
        romaji: "wi",
    },
    Entry {
        kana: "うぇ",
        romaji: "we",
    },
    Entry {
        kana: "うぉ",
        romaji: "wo",
    },
    Entry {
        kana: "ゔぁ",
        romaji: "va",
    },
    Entry {
        kana: "ゔぃ",
        romaji: "vi",
    },
    Entry {
        kana: "ゔぇ",
        romaji: "ve",
    },
    Entry {
        kana: "ゔぉ",
        romaji: "vo",
    },
    Entry {
        kana: "つぁ",
        romaji: "tsa",
    },
    Entry {
        kana: "ぢ",
        romaji: "ji di zi",
    },
    Entry {
        kana: "づ",
        romaji: "zu du",
    },
    Entry {
        kana: "ゐ",
        romaji: "wi i",
    },
    Entry {
        kana: "ゑ",
        romaji: "we e",
    },
    Entry {
        kana: "ぢゃ",
        romaji: "ja dya",
    },
    Entry {
        kana: "ぢゅ",
        romaji: "ju dyu",
    },
    Entry {
        kana: "ぢょ",
        romaji: "jo dyo",
    },
    Entry {
        kana: "ぁ",
        romaji: "a",
    },
    Entry {
        kana: "ぃ",
        romaji: "i",
    },
    Entry {
        kana: "ぅ",
        romaji: "u",
    },
    Entry {
        kana: "ぇ",
        romaji: "e",
    },
    Entry {
        kana: "ぉ",
        romaji: "o",
    },
    Entry {
        kana: "ゃ",
        romaji: "ya",
    },
    Entry {
        kana: "ゅ",
        romaji: "yu",
    },
    Entry {
        kana: "ょ",
        romaji: "yo",
    },
    Entry {
        kana: "ゎ",
        romaji: "wa",
    },
    Entry {
        kana: "ゕ",
        romaji: "ka",
    },
    Entry {
        kana: "ゖ",
        romaji: "ke",
    },
];

const SMALL_TSU: u16 = 0x3063;
const LONG_VOWEL: u16 = 0x30FC;
const CONSONANTS: &str = "kstcpgzdbfhjmrwyv";

fn widen(ascii: &str) -> Vec<u16> {
    ascii.bytes().map(u16::from).collect()
}

fn romaji_kana_map() -> &'static BTreeMap<&'static str, Vec<u16>> {
    static MAP: OnceLock<BTreeMap<&'static str, Vec<u16>>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut out = BTreeMap::new();
        for first_only in [true, false] {
            for entry in TABLE {
                let readings: Vec<&str> = entry.romaji.split(' ').collect();
                let range = if first_only {
                    0..1.min(readings.len())
                } else {
                    1.min(readings.len())..readings.len()
                };
                for &reading in &readings[range] {
                    out.entry(reading)
                        .or_insert_with(|| entry.kana.encode_utf16().collect());
                }
            }
        }
        out
    })
}

fn is_vowel_byte(c: u8) -> bool {
    matches!(c, b'a' | b'i' | b'u' | b'e' | b'o')
}

fn romaji_letter(c: u16) -> u8 {
    if (b'A' as u16..=b'Z' as u16).contains(&c) {
        return (c as u8) - b'A' + b'a';
    }
    if (b'a' as u16..=b'z' as u16).contains(&c) || c == b'\'' as u16 || c == b'-' as u16 {
        return c as u8;
    }
    let Some(ch) = char::from_u32(u32::from(c)) else {
        return 0;
    };
    const MARKED: &[(&str, u8)] = &[
        ("āâáàĀÂÁÀ", b'a'),
        ("īîíìĪÎÍÌ", b'i'),
        ("ūûúùŪÛÚÙ", b'u'),
        ("ēêéèĒÊÉÈ", b'e'),
        ("ōôóòŌÔÓÒ", b'o'),
    ];
    for &(set, letter) in MARKED {
        if set.contains(ch) {
            return letter;
        }
    }
    0
}

pub const fn is_kana(c: u32) -> bool {
    (c >= 0x3041 && c <= 0x3096)
        || (c >= 0x309D && c <= 0x309F)
        || (c >= 0x30A1 && c <= 0x30FA)
        || (c >= 0x30FC && c <= 0x30FF)
        || (c >= 0x31F0 && c <= 0x31FF)
}

pub const fn to_hiragana(c: u16) -> u16 {
    if c >= 0x30A1 && c <= 0x30F6 {
        c - 0x60
    } else {
        c
    }
}

pub fn kana_readings(text: &[u16]) -> Vec<KanaReading> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    let first = to_hiragana(text[0]);
    if first == LONG_VOWEL {
        for v in b"aiueo" {
            out.push(KanaReading {
                length: 1,
                romaji: vec![u16::from(*v)],
            });
        }
        return out;
    }
    if first == SMALL_TSU {
        let mut consonants: Vec<u16> = Vec::new();
        let next_list = if text.len() > 1 && to_hiragana(text[1]) != SMALL_TSU {
            kana_readings(&text[1..])
        } else {
            Vec::new()
        };
        for next in next_list {
            let c = if next.romaji.is_empty() {
                0
            } else if next.romaji[0] == b'c' as u16 {
                b't' as u16
            } else {
                next.romaji[0]
            };
            if c <= 0x7F && CONSONANTS.as_bytes().contains(&(c as u8)) && !consonants.contains(&c) {
                consonants.push(c);
            }
        }
        if consonants.is_empty() {
            consonants = widen(CONSONANTS);
        }
        for c in consonants {
            out.push(KanaReading {
                length: 1,
                romaji: vec![c],
            });
        }
        return out;
    }
    for length in [2usize, 1usize] {
        if text.len() < length {
            continue;
        }
        let mut key = vec![first];
        if length == 2 {
            key.push(to_hiragana(text[1]));
        }
        for entry in TABLE {
            let mut units = entry.kana.encode_utf16();
            let matches = units.by_ref().eq(key.iter().copied());
            if matches {
                for reading in entry.romaji.split(' ') {
                    out.push(KanaReading {
                        length,
                        romaji: widen(reading),
                    });
                }
            }
        }
    }
    out
}

pub fn romaji_to_hiragana(romaji: &[u16]) -> Option<Vec<u16>> {
    let mut s = String::new();
    for &c in romaji {
        if c == b' ' as u16 || c == b'\t' as u16 || c == b'-' as u16 {
            continue;
        }
        let letter = romaji_letter(c);
        if letter == 0 {
            return None;
        }
        s.push(letter as char);
    }
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let map = romaji_kana_map();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        let next = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
        if c == b'\'' {
            i += 1;
            continue;
        }
        if c != b'n'
            && !is_vowel_byte(c)
            && ((next == c && CONSONANTS.as_bytes().contains(&c)) || (c == b't' && next == b'c'))
        {
            out.push(SMALL_TSU);
            i += 1;
            continue;
        }
        if (c == b'n' && (next == 0 || next == b'\'' || (!is_vowel_byte(next) && next != b'y')))
            || (c == b'm' && matches!(next, b'b' | b'p' | b'm'))
        {
            out.push(0x3093);
            i += if next == b'\'' { 2 } else { 1 };
            continue;
        }
        let mut found = false;
        for length in [3usize, 2usize, 1usize] {
            if i + length > bytes.len() {
                continue;
            }
            if let Some(kana) = map.get(&s[i..i + length]) {
                out.extend_from_slice(kana);
                i += length;
                found = true;
                break;
            }
        }
        if !found {
            return None;
        }
    }
    Some(out)
}
