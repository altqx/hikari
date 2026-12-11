use hikari_seams::{MorphAnalyzer, MorphToken};
use std::collections::HashSet;

const SPLIT_STEP_CAP: usize = 1 << 22;

/// A suggested or user-typed furigana reading over a kanji run in a subtitle line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuriganaRun {
    pub begin: usize,
    pub end: usize,
    pub base: String,
    pub suggested: String,
    pub typed: Option<String>,
}

impl FuriganaRun {
    pub fn reading(&self) -> &str {
        self.typed.as_deref().unwrap_or(&self.suggested)
    }
}

/// Returns true for CJK ideographs plus `々 〆 〇 ヵ ヶ`.
pub fn is_kanji(c: char) -> bool {
    let cp = c as u32;
    (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x20000..=0x2FA1F).contains(&cp)
        || (0x30000..=0x323AF).contains(&cp)
        || matches!(c, '々' | '〆' | '〇' | 'ヵ' | 'ヶ')
}

/// Converts katakana (`ァ..=ヶ`, `ヽ`, `ヾ`) to hiragana, leaving all other characters unchanged.
pub fn hiragana(text: &str) -> String {
    text.chars()
        .map(|c| {
            if ('ァ'..='ヶ').contains(&c) || matches!(c, 'ヽ' | 'ヾ') {
                char::from_u32(c as u32 - 0x60).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

fn has_kanji(s: &str) -> bool {
    s.chars().any(is_kanji)
}

#[derive(Clone, Copy)]
struct Segment {
    begin: usize,
    end: usize,
    kanji: bool,
}

fn segments(s: &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for (idx, ch) in s.char_indices() {
        let kanji = is_kanji(ch);
        let end = idx + ch.len_utf8();
        if let Some(last) = out.last_mut()
            && last.kanji == kanji
        {
            last.end = end;
        } else {
            out.push(Segment {
                begin: idx,
                end,
                kanji,
            });
        }
    }
    out
}

fn split_chars(surface: &str, segs: &[Segment], reading: &[char]) -> Option<Vec<String>> {
    let kana: Vec<Vec<char>> = segs
        .iter()
        .map(|seg| {
            if seg.kanji {
                Vec::new()
            } else {
                hiragana(&surface[seg.begin..seg.end]).chars().collect()
            }
        })
        .collect();

    let mut at = vec![0usize; segs.len() + 1];
    let mut taken = vec![0usize; segs.len()];
    let mut failed: HashSet<u64> = HashSet::new();
    let stride = (reading.len() + 1) as u64;
    let mut k = 0usize;
    let mut again = false;

    for _ in 0..SPLIT_STEP_CAP {
        let mut advanced = false;
        if k == segs.len() {
            if at[k] == reading.len() {
                let mut out = Vec::new();
                for (s, seg) in segs.iter().enumerate() {
                    if seg.kanji {
                        let piece: String = reading[at[s]..at[s] + taken[s]].iter().collect();
                        out.push(piece);
                    }
                }
                return Some(out);
            }
        } else if again {
            if segs[k].kanji && at[k] + taken[k] < reading.len() {
                taken[k] += 1;
                at[k + 1] = at[k] + taken[k];
                advanced = true;
            }
        } else if !failed.contains(&(k as u64 * stride + at[k] as u64)) {
            if !segs[k].kanji && reading[at[k]..].starts_with(&kana[k]) {
                at[k + 1] = at[k] + kana[k].len();
                advanced = true;
            } else if segs[k].kanji && at[k] < reading.len() {
                taken[k] = 1;
                at[k + 1] = at[k] + 1;
                advanced = true;
            }
        }
        if advanced {
            k += 1;
            again = false;
            continue;
        }
        failed.insert(k as u64 * stride + at[k] as u64);
        if k == 0 {
            return None;
        }
        k -= 1;
        again = true;
    }
    None
}

/// Splits `reading` across each kanji run of `surface`, returning `None` if the kana do not align.
pub fn split_reading(surface: &str, reading: &str) -> Option<Vec<String>> {
    let segs = segments(surface);
    let kana: Vec<char> = hiragana(reading).chars().collect();
    split_chars(surface, &segs, &kana)
}

fn plain_pieces(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{'
            && let Some(rel) = text[i + 1..].find('}')
        {
            if i > start {
                out.push((start, i));
            }
            i = i + 1 + rel + 1;
            start = i;
            continue;
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'N' | b'n' | b'h') {
            if i > start {
                out.push((start, i));
            }
            i += 2;
            start = i;
            continue;
        }
        i += 1;
    }
    if bytes.len() > start {
        out.push((start, bytes.len()));
    }
    out
}

fn word_runs(surface: &str, reading: &str, at: usize, out: &mut Vec<FuriganaRun>) {
    let segs = segments(surface);
    if segs.is_empty() {
        return;
    }
    let kana = hiragana(reading);
    let kana_chars: Vec<char> = kana.chars().collect();
    if kana.is_empty() {
        for seg in &segs {
            if seg.kanji {
                out.push(FuriganaRun {
                    begin: at + seg.begin,
                    end: at + seg.end,
                    base: surface[seg.begin..seg.end].to_owned(),
                    suggested: String::new(),
                    typed: None,
                });
            }
        }
        return;
    }
    if let Some(parts) = split_chars(surface, &segs, &kana_chars) {
        let mut parts_iter = parts.into_iter();
        for seg in &segs {
            if seg.kanji {
                out.push(FuriganaRun {
                    begin: at + seg.begin,
                    end: at + seg.end,
                    base: surface[seg.begin..seg.end].to_owned(),
                    suggested: parts_iter.next().unwrap_or_default(),
                    typed: None,
                });
            }
        }
        return;
    }
    let first = if segs.first().unwrap().kanji { 0 } else { 1 };
    let last = if segs.last().unwrap().kanji {
        segs.len() - 1
    } else {
        segs.len() - 2
    };
    let mut rest = kana.as_str();
    if first == 1 {
        let lead = hiragana(&surface[..segs[0].end]);
        if rest.starts_with(&lead) && rest.len() > lead.len() {
            rest = &rest[lead.len()..];
        }
    }
    if last + 1 < segs.len() {
        let tail = hiragana(&surface[segs.last().unwrap().begin..]);
        if rest.ends_with(&tail) && rest.len() > tail.len() {
            rest = &rest[..rest.len() - tail.len()];
        }
    }
    out.push(FuriganaRun {
        begin: at + segs[first].begin,
        end: at + segs[last].end,
        base: surface[segs[first].begin..segs[last].end].to_owned(),
        suggested: rest.to_owned(),
        typed: None,
    });
}

/// Suggests furigana readings for kanji runs in ASS text using `analyzer`.
pub fn suggest_readings(text: &str, analyzer: &dyn MorphAnalyzer) -> Vec<FuriganaRun> {
    let mut out = Vec::new();
    if !analyzer.is_available() {
        return out;
    }
    let mut tokens: Vec<MorphToken> = Vec::new();
    for (begin, end) in plain_pieces(text) {
        let piece = &text[begin..end];
        if !has_kanji(piece) {
            continue;
        }
        tokens.clear();
        analyzer.tokenize(piece, &mut tokens);
        let mut cursor = 0usize;
        for token in &tokens {
            if token.surface.is_empty() {
                continue;
            }
            let Some(rel) = piece[cursor..].find(&token.surface) else {
                continue;
            };
            let at = cursor + rel;
            cursor = at + token.surface.len();
            if has_kanji(&token.surface) {
                word_runs(&token.surface, &token.reading, begin + at, &mut out);
            }
        }
    }
    out
}

/// Carries forward user-typed readings from `previous` onto matching bases in `fresh`.
pub fn keep_typed_readings(
    mut fresh: Vec<FuriganaRun>,
    previous: &[FuriganaRun],
) -> Vec<FuriganaRun> {
    let mut next = 0usize;
    for run in &mut fresh {
        for (j, prev) in previous.iter().enumerate().skip(next) {
            if prev.base == run.base {
                run.typed = prev.typed.clone();
                next = j + 1;
                break;
            }
        }
    }
    fresh
}
