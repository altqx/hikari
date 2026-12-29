use crate::scripts::{Script, script_of};
use icu_segmenter::{
    WordSegmenter as IcuWordSegmenter, WordSegmenterBorrowed as IcuWordSegmenterBorrowed,
};
use std::sync::{Arc, LazyLock};
use unicode_segmentation::UnicodeSegmentation;

static SEA_WORD_SEGMENTER: LazyLock<IcuWordSegmenterBorrowed<'static>> =
    LazyLock::new(|| IcuWordSegmenter::new_auto(Default::default()));

/// A word-boundary segment with UTF-8 byte offsets `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordSegment {
    pub start: usize,
    pub end: usize,
    pub letters: bool,
}

impl WordSegment {
    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    pub const fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

pub(crate) fn upper_char(c: char) -> char {
    let mut iter = c.to_uppercase();
    match (iter.next(), iter.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

pub(crate) fn lower_char(c: char) -> char {
    let mut iter = c.to_lowercase();
    match (iter.next(), iter.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

/// Custom segmenter callback writing UTF-8 byte segments into `out`.
pub type CustomSegmenter = Arc<dyn Fn(&str, &mut Vec<WordSegment>) + Send + Sync>;

/// Word segmentation strategy.
#[derive(Clone, Default)]
pub enum WordSegmenter {
    #[default]
    Icu,
    Custom(CustomSegmenter),
}

impl WordSegmenter {
    pub fn segment_into(&self, text: &str, out: &mut Vec<WordSegment>) {
        out.clear();
        match self {
            Self::Icu => icu_word_segments_into(text, out),
            Self::Custom(f) => f(text, out),
        }
    }

    pub fn segment(&self, text: &str) -> Vec<WordSegment> {
        let mut out = Vec::new();
        self.segment_into(text, &mut out);
        out
    }
}

/// Word segmenter used by spell checking and walks.
#[derive(Clone, Default)]
pub struct SpellingText {
    pub segment: WordSegmenter,
}

/// Standard ICU-compatible word segmentation.
pub fn legacy_spelling_text() -> SpellingText {
    SpellingText {
        segment: WordSegmenter::Icu,
    }
}

pub(crate) fn is_sea_script(script: Script) -> bool {
    matches!(
        script,
        Script::Thai | Script::Lao | Script::Myanmar | Script::Khmer
    )
}

pub(crate) fn is_sea_non_letter_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0E2F}'
            | '\u{0E3F}'
            | '\u{0E46}'
            | '\u{0E4F}'
            | '\u{0E5A}'
            | '\u{0E5B}'
            | '\u{0EC6}'
            | '\u{104A}'
            | '\u{104B}'
            | '\u{17D4}'..='\u{17DB}'
    )
}

fn mergeable_script(s: &str) -> Option<Script> {
    let mut found = None;
    for ch in s.chars() {
        if is_sea_non_letter_mark(ch) {
            return None;
        }
        let script = script_of(ch)?;
        if script != Script::Han && !is_sea_script(script) {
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

fn is_icu_letter_segment(seg: &str) -> bool {
    // ICU assigns a mixed word its last rule's status: "abc123" is a number, "4ever" is letters.
    for ch in seg.chars().rev() {
        if ch.is_numeric() {
            return false;
        }
        if ch.is_alphabetic() && !is_sea_non_letter_mark(ch) {
            return true;
        }
    }
    false
}

fn emit_sea_run(run: &str, run_start: usize, out: &mut Vec<WordSegment>) {
    if run.is_empty() {
        return;
    }
    let mut graphemes: Vec<usize> = run.grapheme_indices(true).map(|(idx, _)| idx).collect();
    graphemes.push(run.len());

    let mut prev = 0;
    for bp in SEA_WORD_SEGMENTER.segment_str(run) {
        if bp <= prev || bp > run.len() || graphemes.binary_search(&bp).is_err() {
            continue;
        }
        out.push(WordSegment {
            start: run_start + prev,
            end: run_start + bp,
            letters: is_icu_letter_segment(&run[prev..bp]),
        });
        prev = bp;
    }
    if prev < run.len() {
        out.push(WordSegment {
            start: run_start + prev,
            end: run_start + run.len(),
            letters: is_icu_letter_segment(&run[prev..]),
        });
    }
}

/// Splits `text` into ICU-compatible word segments using UAX #29, Han grouping, and ICU4X
/// word segmentation for spaceless Southeast Asian scripts (Thai, Lao, Myanmar, Khmer).
pub fn icu_word_segments_into(text: &str, out: &mut Vec<WordSegment>) {
    out.clear();
    if text.is_empty() {
        return;
    }
    const THAI_ETC: &str = "\u{0E2F}\u{0E25}\u{0E2F}";
    let mut prev_han = false;
    let mut sea_run: Option<(Script, usize, usize)> = None;
    let mut skip_until = 0;

    for (start, seg) in text.split_word_bound_indices() {
        if seg.is_empty() || start < skip_until {
            continue;
        }
        let end = start + seg.len();
        let merge = mergeable_script(seg);

        if let Some(script) = merge
            && is_sea_script(script)
        {
            prev_han = false;
            match &mut sea_run {
                Some((run_script, _, run_end)) if *run_script == script && *run_end == start => {
                    *run_end = end;
                }
                _ => {
                    if let Some((_, run_start, run_end)) = sea_run.take() {
                        emit_sea_run(&text[run_start..run_end], run_start, out);
                    }
                    sea_run = Some((script, start, end));
                }
            }
            continue;
        }

        if let Some((_, run_start, run_end)) = sea_run.take() {
            emit_sea_run(&text[run_start..run_end], run_start, out);
        }

        if seg == "\u{0E2F}" && text[start..].starts_with(THAI_ETC) {
            prev_han = false;
            let etc_end = start + THAI_ETC.len();
            out.push(WordSegment {
                start,
                end: etc_end,
                letters: false,
            });
            skip_until = etc_end;
            continue;
        }

        if merge == Some(Script::Han) {
            if prev_han
                && let Some(last) = out.last_mut()
                && last.end == start
            {
                last.end = end;
                continue;
            }
            out.push(WordSegment {
                start,
                end,
                letters: true,
            });
            prev_han = true;
            continue;
        }

        prev_han = false;
        out.push(WordSegment {
            start,
            end,
            letters: is_icu_letter_segment(seg),
        });
    }

    if let Some((_, run_start, run_end)) = sea_run {
        emit_sea_run(&text[run_start..run_end], run_start, out);
    }
}
