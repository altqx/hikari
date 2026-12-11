use crate::scripts::{Script, script_of};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

/// A word-boundary segment with UTF-8 byte offsets `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordSegment {
    pub start: usize,
    pub end: usize,
    pub letters: bool,
    pub number: bool,
}

impl WordSegment {
    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    pub const fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// One-character case mapping: ASCII (`"C"` locale) or full Unicode letters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CaseMapping {
    #[default]
    Ascii,
    Unicode,
}

impl CaseMapping {
    pub fn is_upper(self, c: char) -> bool {
        match self {
            Self::Ascii => c.is_ascii_uppercase(),
            Self::Unicode => c.is_uppercase(),
        }
    }

    pub fn to_upper(self, c: char) -> char {
        match self {
            Self::Ascii => c.to_ascii_uppercase(),
            Self::Unicode => {
                let mut iter = c.to_uppercase();
                match (iter.next(), iter.next()) {
                    (Some(single), None) => single,
                    _ => c,
                }
            }
        }
    }

    pub fn to_lower(self, c: char) -> char {
        match self {
            Self::Ascii => c.to_ascii_lowercase(),
            Self::Unicode => {
                let mut iter = c.to_lowercase();
                match (iter.next(), iter.next()) {
                    (Some(single), None) => single,
                    _ => c,
                }
            }
        }
    }
}

/// Returns [`CaseMapping::Unicode`] when `every_letter` is true, else [`CaseMapping::Ascii`].
pub const fn legacy_case_mapping(every_letter: bool) -> CaseMapping {
    if every_letter {
        CaseMapping::Unicode
    } else {
        CaseMapping::Ascii
    }
}

/// Custom segmenter callback writing UTF-8 byte segments into `out`.
pub type CustomSegmenter = Arc<dyn Fn(&str, &mut Vec<WordSegment>) + Send + Sync>;

/// Word segmentation strategy.
#[derive(Clone, Default)]
pub enum WordSegmenter {
    #[default]
    Icu,
    Ascii,
    Custom(CustomSegmenter),
}

impl WordSegmenter {
    pub fn segment_into(&self, text: &str, out: &mut Vec<WordSegment>) {
        out.clear();
        match self {
            Self::Icu => icu_word_segments_into(text, out),
            Self::Ascii => ascii_word_segments_into(text, out),
            Self::Custom(f) => f(text, out),
        }
    }

    pub fn segment(&self, text: &str) -> Vec<WordSegment> {
        let mut out = Vec::new();
        self.segment_into(text, &mut out);
        out
    }
}

/// Combined word segmenter and case mapping used by spell checking and walks.
#[derive(Clone, Default)]
pub struct SpellingText {
    pub segment: WordSegmenter,
    pub cases: CaseMapping,
}

/// Standard ICU-compatible word segmentation paired with [`legacy_case_mapping`].
pub fn legacy_spelling_text(every_letter: bool) -> SpellingText {
    SpellingText {
        segment: WordSegmenter::Icu,
        cases: legacy_case_mapping(every_letter),
    }
}

fn mergeable_script(s: &str) -> Option<Script> {
    let mut found = None;
    for ch in s.chars() {
        let script = script_of(ch)?;
        if !matches!(
            script,
            Script::Han | Script::Thai | Script::Lao | Script::Myanmar | Script::Khmer
        ) {
            return None;
        }
        match found {
            None => found = Some(script),
            Some(prev) if prev == script => {}
            Some(_) => return None,
        }
    }
    found
}

fn classify_icu_segment(seg: &str) -> (bool, bool) {
    // ICU assigns a mixed word its last rule's status: "abc123" is a number, "4ever" is letters.
    for ch in seg.chars().rev() {
        if ch.is_numeric() {
            return (false, true);
        }
        if ch.is_alphabetic() {
            return (true, false);
        }
    }
    (false, false)
}

/// Splits `text` into ICU-compatible word segments using UAX #29 with contiguous Han/SEA grouping.
pub fn icu_word_segments_into(text: &str, out: &mut Vec<WordSegment>) {
    out.clear();
    if text.is_empty() {
        return;
    }
    let mut prev_merge = None;
    for (start, seg) in text.split_word_bound_indices() {
        if seg.is_empty() {
            continue;
        }
        let end = start + seg.len();
        let merge = mergeable_script(seg);
        if merge.is_some()
            && merge == prev_merge
            && let Some(last) = out.last_mut()
            && last.end == start
        {
            last.end = end;
            continue;
        }
        let (letters, number) = if merge.is_some() {
            (true, false)
        } else {
            classify_icu_segment(seg)
        };
        out.push(WordSegment {
            start,
            end,
            letters,
            number,
        });
        prev_merge = merge;
    }
}

/// Splits `text` into ASCII alphanumeric runs (every other character is its own segment).
pub fn ascii_word_segments_into(text: &str, out: &mut Vec<WordSegment>) {
    out.clear();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch.is_ascii_alphabetic() || ch.is_ascii_digit() {
            let start = i;
            let mut letters = false;
            while i < bytes.len() {
                let b = bytes[i];
                if b.is_ascii_alphabetic() {
                    letters = true;
                    i += 1;
                } else if b.is_ascii_digit() {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(WordSegment {
                start,
                end: i,
                letters,
                number: !letters,
            });
        } else {
            let next = i + ch.len_utf8();
            out.push(WordSegment {
                start: i,
                end: next,
                letters: false,
                number: false,
            });
            i = next;
        }
    }
}
