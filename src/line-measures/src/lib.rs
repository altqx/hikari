#![forbid(unsafe_code)]

use std::fmt::Write as _;
use std::sync::LazyLock;

use hikari_subtitle::SubtitleFormat;
use icu_segmenter::{WordSegmenter, WordSegmenterBorrowed};

static WORD_SEGMENTER: LazyLock<WordSegmenterBorrowed<'static>> =
    LazyLock::new(|| WordSegmenter::new_dictionary(Default::default()));

/// Character-count and wrap metrics for one subtitle line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineMeasures {
    pub chars: usize,
    pub wrap_counts: Vec<usize>,
    /// Slash-joined per-wrap counts (`"12/30"`, or `"0"` for empty text).
    pub wraps: String,
    pub bad_wraps: bool,
}

/// Options controlling how characters and wrap limits are evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeasureOptions {
    pub all_chars_for_cps: bool,
    pub all_chars_for_wraps: bool,
    pub line_length: usize,
    pub max_lines: usize,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            all_chars_for_cps: false,
            all_chars_for_wraps: false,
            line_length: 43,
            max_lines: 2,
        }
    }
}

fn word_chars(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut iter = WORD_SEGMENTER.segment_str(text);
    let Some(mut start) = iter.next() else {
        return 0;
    };
    let mut count = 0;
    for end in iter {
        let segment = &text[start..end];
        if segment.chars().any(char::is_alphanumeric) {
            count += segment.chars().count();
        }
        start = end;
    }
    count
}

/// Computes visible character count, per-wrap counts, and reading-limit warnings for `text`.
pub fn measure_line(text: &str, format: SubtitleFormat, options: MeasureOptions) -> LineMeasures {
    let line_format = matches!(
        format,
        SubtitleFormat::TmPlayer | SubtitleFormat::MicroDvd | SubtitleFormat::Mpl2
    );
    let split = if line_format { '|' } else { '\\' };
    let open = if format == SubtitleFormat::Srt {
        '<'
    } else {
        '{'
    };
    let close = if format == SubtitleFormat::Srt {
        '>'
    } else {
        '}'
    };

    let mut chars_total = 0usize;
    let mut wrap_counts = Vec::new();
    let mut bad_wraps = false;
    let mut check_text = String::new();
    let mut check_char_len = 0usize;
    let mut hard_space_offset = 0usize;
    let mut in_block = false;
    let mut in_drawing = false;

    let need_word_chars = !options.all_chars_for_cps || !options.all_chars_for_wraps;
    let mut push_wrap = |buf: &mut String, char_len: &mut usize, full_text_len: usize| {
        let counted = if need_word_chars { word_chars(buf) } else { 0 };
        chars_total += if options.all_chars_for_cps {
            full_text_len
        } else {
            counted
        };
        let wrap_chars = if options.all_chars_for_wraps {
            full_text_len
        } else {
            counted
        };
        if !bad_wraps {
            bad_wraps = wrap_chars > options.line_length || wrap_counts.len() >= options.max_lines;
        }
        wrap_counts.push(wrap_chars);
        buf.clear();
        *char_len = 0;
    };

    let mut chars = text.chars().peekable();
    let mut prev = None;
    while let Some(ch) = chars.next() {
        if in_block
            && ch == 'p'
            && prev == Some('\\')
            && let Some(&next) = chars.peek()
            && next.is_ascii_digit()
        {
            in_drawing = next != '0';
        }
        if ch == open {
            in_block = true;
        } else if ch == close {
            in_block = false;
            prev = Some(ch);
            continue;
        }
        if in_block || in_drawing {
            prev = Some(ch);
            continue;
        }
        if ch != split {
            check_text.push(ch);
            check_char_len += 1;
            prev = Some(ch);
            continue;
        }
        let full_text_len = check_char_len;
        if line_format {
            check_text.push(' ');
            check_char_len += 1;
            push_wrap(&mut check_text, &mut check_char_len, full_text_len);
            prev = Some(ch);
            continue;
        }
        let next = chars.next();
        let next_ch = next.unwrap_or(ch);
        let is_wrap = matches!(next_ch, 'N' | 'n');
        if is_wrap || next_ch == 'h' {
            check_text.push_str("  ");
            check_char_len += 2;
            if next_ch == 'h' {
                hard_space_offset += 1;
            }
        } else {
            check_text.push(ch);
            check_text.push(next_ch);
            check_char_len += 2;
        }
        if is_wrap {
            push_wrap(
                &mut check_text,
                &mut check_char_len,
                full_text_len.saturating_sub(hard_space_offset),
            );
            hard_space_offset = 0;
        }
        prev = Some(next_ch);
    }

    if !check_text.is_empty() {
        let full = check_char_len.saturating_sub(hard_space_offset);
        push_wrap(&mut check_text, &mut check_char_len, full);
    }

    if wrap_counts.is_empty() {
        wrap_counts.push(0);
    }

    let mut wraps = String::new();
    for (idx, count) in wrap_counts.iter().enumerate() {
        if idx > 0 {
            wraps.push('/');
        }
        let _ = write!(&mut wraps, "{count}");
    }

    LineMeasures {
        chars: chars_total,
        wrap_counts,
        wraps,
        bad_wraps,
    }
}

/// Legacy truncated characters-per-second count; returns `999` for negative, over-999 or undefined values.
pub fn legacy_cps(chars: usize, start_ms: i64, end_ms: i64) -> i32 {
    let seconds = (end_ms - start_ms) as f32 / 1000.0_f32;
    let value = chars as f32 / seconds;
    if !value.is_finite() || !(0.0..=999.0).contains(&value) {
        return 999;
    }
    (value as i32).min(999)
}
