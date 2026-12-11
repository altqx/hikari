use hikari_subtitle::SubtitleFormat;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineMeasures {
    pub chars: usize,
    pub wrap_counts: Vec<usize>,
    pub wraps: String,
    pub bad_wraps: bool,
}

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
    let mut count = 0usize;
    for segment in text.split_word_bounds() {
        if segment.chars().any(char::is_alphanumeric) {
            count += segment.encode_utf16().count();
        }
    }
    count
}

pub fn measure_line(text: &str, format: SubtitleFormat, options: MeasureOptions) -> LineMeasures {
    let line_format = matches!(
        format,
        SubtitleFormat::TmPlayer | SubtitleFormat::MicroDvd | SubtitleFormat::Mpl2
    );
    let split = if line_format { '|' } else { '\\' };
    let (open, close) = if format == SubtitleFormat::Srt {
        ('<', '>')
    } else {
        ('{', '}')
    };

    let mut out = LineMeasures::default();
    let mut check_text = String::new();
    let mut hard_space_offset = 0usize;
    let mut in_block = false;
    let mut drawing = false;

    let mut flush_wrap = |buf: &mut String, full_text_len: usize| {
        let counted = word_chars(buf);
        out.chars += if options.all_chars_for_cps {
            full_text_len
        } else {
            counted
        };
        let wrap_chars = if options.all_chars_for_wraps {
            full_text_len
        } else {
            counted
        };
        if !out.bad_wraps {
            out.bad_wraps =
                wrap_chars > options.line_length || out.wrap_counts.len() >= options.max_lines;
        }
        out.wrap_counts.push(wrap_chars);
        if !out.wraps.is_empty() {
            out.wraps.push('/');
        }
        let _ = std::fmt::Write::write_fmt(&mut out.wraps, format_args!("{wrap_chars}"));
        buf.clear();
    };

    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if in_block
            && ch == 'p'
            && i > 0
            && chars[i - 1] == '\\'
            && i + 1 < chars.len()
            && chars[i + 1].is_ascii_digit()
        {
            drawing = chars[i + 1] != '0';
        }
        if ch == open {
            in_block = true;
        } else if ch == close {
            in_block = false;
            i += 1;
            continue;
        }
        if in_block || drawing {
            i += 1;
            continue;
        }
        if ch != split {
            check_text.push(ch);
            i += 1;
            continue;
        }
        let full_text_len = check_text.encode_utf16().count();
        if line_format {
            check_text.push(' ');
            flush_wrap(&mut check_text, full_text_len);
            i += 1;
            continue;
        }
        let next = if i + 1 < chars.len() {
            chars[i + 1]
        } else {
            chars[i]
        };
        let is_wrap = next == 'N' || next == 'n';
        if is_wrap || next == 'h' {
            check_text.push_str("  ");
            if next == 'h' {
                hard_space_offset += 1;
            }
        } else {
            check_text.push(ch);
            check_text.push(next);
        }
        if is_wrap {
            flush_wrap(
                &mut check_text,
                full_text_len.saturating_sub(hard_space_offset),
            );
            hard_space_offset = 0;
        }
        i += 2;
    }

    if !check_text.is_empty() {
        let full_len = check_text.encode_utf16().count();
        flush_wrap(&mut check_text, full_len.saturating_sub(hard_space_offset));
    }
    if out.wraps.is_empty() {
        out.wraps.push('0');
        out.wrap_counts.push(0);
    }
    out
}

pub fn legacy_cps(chars: usize, start_ms: i64, end_ms: i64) -> i32 {
    let seconds = (end_ms - start_ms) as f32 / 1000.0_f32;
    let value = chars as f32 / seconds;
    if !value.is_finite() || value < 0.0 || value > 999.0 {
        return 999;
    }
    (value as i32).min(999)
}
