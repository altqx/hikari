// Ported from libaegisub/common/vfr.cpp (Aegisub 3.5.1):
// Copyright (c) 2010, Thomas Goyne <plorkyeran@aegisub.org>
//
// Permission to use, copy, modify, and distribute this software for any
// purpose with or without fee is hereby granted, provided that the above
// copyright notice and this permission notice appear in all copies.
//
// THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
// WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
// MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
// ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
// WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
// ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
// OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

use crate::aegisub_frame_times::AegisubFrameTimes;

pub const TIMECODES_DENOMINATOR: i64 = 1_000_000_000;
const MAX_TIMECODES: i64 = 10_000_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimecodesFormat {
    V1,
    #[default]
    V2,
    V4,
}

/// A timecodes file's frame times as Aegisub 3.5.1 holds them: each listed frame's start in ms
/// from 0, with later frames continuing at `numerator / TIMECODES_DENOMINATOR` fps from `last`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Timecodes {
    pub format: TimecodesFormat,
    pub starts_ms: Vec<i64>,
    pub numerator: i64,
    pub last: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimecodesProblem {
    #[default]
    UnknownFormat,
    MalformedLine,
    TooFewTimes,
    TooManyTimes,
    OutOfOrder,
    AllIdentical,
    NegativeFrame,
    EndBeforeStart,
    RangeTooLarge,
    FpsNotPositive,
    FpsAbove1000,
    Overlap,
    TimeOutOfRange,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimecodesError {
    pub problem: TimecodesProblem,
    pub line: i32,
}

/// mkvmerge rules beyond Aegisub 3.5.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimecodesRules {
    pub timestamp_headers: bool,
    pub v4: bool,
    pub round_fractions: bool,
    pub mkvmerge_lines: bool,
}

impl Default for TimecodesRules {
    fn default() -> Self {
        Self {
            timestamp_headers: true,
            v4: true,
            round_fractions: true,
            mkvmerge_lines: true,
        }
    }
}

impl TimecodesRules {
    pub const AEGISUB: Self = Self {
        timestamp_headers: false,
        v4: false,
        round_fractions: false,
        mkvmerge_lines: false,
    };
}

struct Line<'a> {
    text: &'a str,
    number: i32,
}

fn lines_of(mut text: &str) -> Vec<Line<'_>> {
    if let Some(stripped) = text.strip_prefix('\u{FEFF}') {
        text = stripped;
    }
    let mut lines = Vec::new();
    let mut number = 0;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let end = bytes[at..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |pos| at + pos);
        let mut line = &text[at..end];
        if let Some(stripped) = line.strip_suffix('\r') {
            line = stripped;
        }
        number += 1;
        lines.push(Line { text: line, number });
        at = end + 1;
    }
    lines
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0c | 0x0b)
}

fn trimmed(s: &str) -> &str {
    let bytes = s.as_bytes();
    let start = bytes
        .iter()
        .position(|&b| !is_space(b))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|&b| !is_space(b))
        .map_or(start, |i| i + 1);
    &s[start..end]
}

fn skippable(line: &str) -> bool {
    let t = trimmed(line);
    t.is_empty() || t.starts_with('#')
}

fn after_spaces(s: &str) -> &str {
    let bytes = s.as_bytes();
    let start = bytes
        .iter()
        .position(|&b| !is_space(b))
        .unwrap_or(bytes.len());
    &s[start..]
}

fn leading_i32(s: &mut &str) -> Option<i32> {
    let mut rest = after_spaces(s);
    if let Some(after_plus) = rest.strip_prefix('+')
        && !after_plus.is_empty()
        && !after_plus.starts_with('-')
        && !after_plus.starts_with('+')
    {
        rest = after_plus;
    }
    let bytes = rest.as_bytes();
    let mut idx = 0;
    if idx < bytes.len() && bytes[idx] == b'-' {
        idx += 1;
    }
    let digit_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx == digit_start {
        return None;
    }
    let value = rest[..idx].parse::<i32>().ok()?;
    *s = &rest[idx..];
    Some(value)
}

// Mirrors C++ std::from_chars<double> prefix scanning (decimal, scientific, inf, nan).
fn leading_f64(s: &mut &str) -> Option<f64> {
    let mut rest = after_spaces(s);
    if let Some(after_plus) = rest.strip_prefix('+')
        && !after_plus.is_empty()
        && !after_plus.starts_with('-')
        && !after_plus.starts_with('+')
    {
        rest = after_plus;
    }
    let bytes = rest.as_bytes();
    let mut idx = 0;
    if idx < bytes.len() && bytes[idx] == b'-' {
        idx += 1;
    }
    let after_sign = &bytes[idx..];
    let starts_with_word = |word: &[u8]| {
        after_sign
            .get(..word.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(word))
    };
    if starts_with_word(b"infinity") {
        let len = idx + 8;
        let value = rest[..len].parse::<f64>().ok()?;
        *s = &rest[len..];
        return Some(value);
    }
    if starts_with_word(b"inf") {
        let len = idx + 3;
        let value = rest[..len].parse::<f64>().ok()?;
        *s = &rest[len..];
        return Some(value);
    }
    if starts_with_word(b"nan") {
        let mut len = idx + 3;
        if bytes.get(len) == Some(&b'(') {
            let mut close = len + 1;
            while close < bytes.len()
                && (bytes[close].is_ascii_alphanumeric() || bytes[close] == b'_')
            {
                close += 1;
            }
            if bytes.get(close) == Some(&b')') {
                len = close + 1;
            }
        }
        *s = &rest[len..];
        return Some(f64::NAN);
    }

    let mut has_digits = false;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        has_digits = true;
        idx += 1;
    }
    if bytes.get(idx) == Some(&b'.') {
        idx += 1;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            has_digits = true;
            idx += 1;
        }
    }
    if !has_digits {
        return None;
    }
    let exp_start = idx;
    if matches!(bytes.get(idx), Some(b'e' | b'E')) {
        idx += 1;
        if matches!(bytes.get(idx), Some(b'+' | b'-')) {
            idx += 1;
        }
        let exp_digits = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == exp_digits {
            idx = exp_start;
        }
    }
    let value = rest[..idx].parse::<f64>().ok()?;
    *s = &rest[idx..];
    Some(value)
}

fn whole_f64(s: &str) -> Option<f64> {
    let mut rest = s;
    let value = leading_f64(&mut rest)?;
    if !after_spaces(rest).is_empty() {
        return None;
    }
    Some(value)
}

fn header_format(mut header: &str, rules: TimecodesRules) -> Option<TimecodesFormat> {
    if rules.mkvmerge_lines {
        header = trimmed(header);
    }
    for word in ["timecode", "timestamp"] {
        if word == "timestamp" && !rules.timestamp_headers {
            continue;
        }
        let Some(rest) = header.strip_prefix("# ") else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(word) else {
            continue;
        };
        match rest {
            " format v1" => return Some(TimecodesFormat::V1),
            " format v2" => return Some(TimecodesFormat::V2),
            " format v4" if rules.v4 => return Some(TimecodesFormat::V4),
            _ => {}
        }
    }
    None
}

fn from_times(mut out: Timecodes) -> Result<Timecodes, TimecodesError> {
    if out.format == TimecodesFormat::V4 {
        out.starts_ms.sort();
    }
    if out.starts_ms.len() <= 1 {
        return Err(TimecodesError {
            problem: TimecodesProblem::TooFewTimes,
            line: 0,
        });
    }
    if !out.starts_ms.windows(2).all(|w| w[0] <= w[1]) {
        return Err(TimecodesError {
            problem: TimecodesProblem::OutOfOrder,
            line: 0,
        });
    }
    if out.starts_ms.first() == out.starts_ms.last() {
        return Err(TimecodesError {
            problem: TimecodesProblem::AllIdentical,
            line: 0,
        });
    }
    let first = out.starts_ms[0];
    for time in &mut out.starts_ms {
        *time -= first;
    }
    let frames = out.starts_ms.len() as i64 - 1;
    if frames > i64::MAX / (TIMECODES_DENOMINATOR * 1000) {
        return Err(TimecodesError {
            problem: TimecodesProblem::TooManyTimes,
            line: 0,
        });
    }
    let back = *out.starts_ms.last().expect("length > 1 checked above");
    out.numerator = frames * TIMECODES_DENOMINATOR * 1000 / back;
    out.last = frames * TIMECODES_DENOMINATOR * 1000;
    Ok(out)
}

fn parse_v2(
    lines: &[Line<'_>],
    format: TimecodesFormat,
    rules: TimecodesRules,
) -> Result<Timecodes, TimecodesError> {
    let mut out = Timecodes {
        format,
        ..Timecodes::default()
    };
    for line in lines.iter().skip(1) {
        let time = if rules.mkvmerge_lines {
            if skippable(line.text) {
                continue;
            }
            let Some(value) = whole_f64(line.text) else {
                return Err(TimecodesError {
                    problem: TimecodesProblem::MalformedLine,
                    line: line.number,
                });
            };
            if !value.is_finite() {
                return Err(TimecodesError {
                    problem: TimecodesProblem::MalformedLine,
                    line: line.number,
                });
            }
            let ms = if rules.round_fractions {
                value.round()
            } else {
                value.trunc()
            };
            if ms.abs() > i32::MAX as f64 {
                return Err(TimecodesError {
                    problem: TimecodesProblem::TimeOutOfRange,
                    line: line.number,
                });
            }
            ms as i64
        } else {
            let mut rest = line.text;
            let Some(value) = leading_i32(&mut rest) else {
                continue;
            };
            i64::from(value)
        };
        if out.starts_ms.len() as i64 >= MAX_TIMECODES {
            return Err(TimecodesError {
                problem: TimecodesProblem::TooManyTimes,
                line: line.number,
            });
        }
        out.starts_ms.push(time);
    }
    from_times(out)
}

struct Range {
    start: i32,
    end: i32,
    fps: f64,
    line: i32,
}

fn range_of(line: &Line<'_>, rules: TimecodesRules) -> Result<Option<Range>, TimecodesError> {
    if line.text.is_empty()
        || line.text.starts_with('#')
        || (rules.mkvmerge_lines && skippable(line.text))
    {
        return Ok(None);
    }
    let malformed = TimecodesError {
        problem: TimecodesProblem::MalformedLine,
        line: line.number,
    };
    let mut rest = if rules.mkvmerge_lines {
        trimmed(line.text)
    } else {
        line.text
    };
    let start = leading_i32(&mut rest).ok_or(malformed)?;
    rest = after_spaces(rest);
    rest = rest.strip_prefix(',').ok_or(malformed)?;
    let end = leading_i32(&mut rest).ok_or(malformed)?;
    rest = after_spaces(rest);
    rest = rest.strip_prefix(',').ok_or(malformed)?;
    let fps = leading_f64(&mut rest).ok_or(malformed)?;
    if !rest.is_empty() {
        return Err(malformed);
    }
    let invalid = |problem| {
        Err(TimecodesError {
            problem,
            line: line.number,
        })
    };
    if start < 0 || end < 0 {
        return invalid(TimecodesProblem::NegativeFrame);
    }
    if end < start {
        return invalid(TimecodesProblem::EndBeforeStart);
    }
    if i64::from(end) > MAX_TIMECODES - 2 {
        return invalid(TimecodesProblem::RangeTooLarge);
    }
    if !fps.is_finite() || fps <= 0.0 {
        return invalid(TimecodesProblem::FpsNotPositive);
    }
    if fps > 1000.0 {
        return invalid(TimecodesProblem::FpsAbove1000);
    }
    Ok(Some(Range {
        start,
        end,
        fps,
        line: line.number,
    }))
}

fn append_v1(times: &mut Vec<i64>, time: f64) -> bool {
    if !time.is_finite() || time < 0.0 || time > i32::MAX as f64 - 0.5 {
        return false;
    }
    times.push(i64::from((time + 0.5) as i32));
    true
}

fn assumed_fps_text<'a>(line: &Line<'a>, rules: TimecodesRules) -> Option<&'a str> {
    if !rules.mkvmerge_lines {
        return Some(trimmed(line.text.get(7..).unwrap_or_default()));
    }
    let t = trimmed(line.text);
    const WORD: &[u8] = b"assume";
    let bytes = t.as_bytes();
    if bytes.len() <= WORD.len()
        || !is_space(bytes[WORD.len()])
        || !bytes[..WORD.len()].eq_ignore_ascii_case(WORD)
    {
        return None;
    }
    Some(trimmed(&t[WORD.len()..]))
}

fn parse_v1(lines: &[Line<'_>], rules: TimecodesRules) -> Result<Timecodes, TimecodesError> {
    let mut at = 0;
    if lines[0].text.starts_with('#') {
        at = 1;
        while rules.mkvmerge_lines && at < lines.len() && skippable(lines[at].text) {
            at += 1;
        }
    }
    let assume = if at < lines.len() {
        Line {
            text: lines[at].text,
            number: lines[at].number,
        }
    } else {
        Line {
            text: "",
            number: lines.last().map_or(1, |l| l.number + 1),
        }
    };
    let Some(fps_text) = assumed_fps_text(&assume, rules) else {
        return Err(TimecodesError {
            problem: TimecodesProblem::MalformedLine,
            line: assume.number,
        });
    };
    let Some(fps) = whole_f64(fps_text) else {
        return Err(TimecodesError {
            problem: TimecodesProblem::FpsNotPositive,
            line: assume.number,
        });
    };
    let numerator = (fps * (TIMECODES_DENOMINATOR as f64)) as i64;
    if !fps.is_finite() || numerator <= 0 {
        return Err(TimecodesError {
            problem: TimecodesProblem::FpsNotPositive,
            line: assume.number,
        });
    }
    if fps > 1000.0 {
        return Err(TimecodesError {
            problem: TimecodesProblem::FpsAbove1000,
            line: assume.number,
        });
    }

    let mut ranges = Vec::new();
    for line in lines.iter().skip(at + 1) {
        if let Some(range) = range_of(line, rules)? {
            ranges.push(range);
        }
    }
    ranges.sort_by_key(|r| r.start);

    let mut out = Timecodes {
        format: TimecodesFormat::V1,
        ..Timecodes::default()
    };
    let out_of_range = TimecodesError {
        problem: TimecodesProblem::TimeOutOfRange,
        line: 0,
    };
    if let Some(last_range) = ranges.last() {
        out.starts_ms.reserve(last_range.end as usize + 2);
    }
    let mut time = 0.0_f64;
    let mut frame = 0_i32;
    for range in &ranges {
        if frame > range.start {
            return Err(TimecodesError {
                problem: TimecodesProblem::Overlap,
                line: range.line,
            });
        }
        while frame < range.start {
            if !append_v1(&mut out.starts_ms, time) {
                return Err(out_of_range);
            }
            time += 1000.0 / fps;
            frame += 1;
        }
        while frame <= range.end {
            if !append_v1(&mut out.starts_ms, time) {
                return Err(out_of_range);
            }
            time += 1000.0 / range.fps;
            frame += 1;
        }
    }
    if !append_v1(&mut out.starts_ms, time) {
        return Err(out_of_range);
    }
    let last = time * fps * (TIMECODES_DENOMINATOR as f64);
    if !last.is_finite() || last >= 2.0_f64.powi(63) {
        return Err(out_of_range);
    }
    out.last = last as i64;
    out.numerator = numerator;
    Ok(out)
}

pub fn parse_timecodes(text: &str, rules: TimecodesRules) -> Result<Timecodes, TimecodesError> {
    let lines = lines_of(text);
    let Some(first) = lines.first() else {
        return Err(TimecodesError {
            problem: TimecodesProblem::UnknownFormat,
            line: 1,
        });
    };
    match header_format(first.text, rules) {
        Some(fmt @ (TimecodesFormat::V2 | TimecodesFormat::V4)) => parse_v2(&lines, fmt, rules),
        Some(TimecodesFormat::V1) => parse_v1(&lines, rules),
        None if first.text.starts_with("Assume ") => parse_v1(&lines, rules),
        None => Err(TimecodesError {
            problem: TimecodesProblem::UnknownFormat,
            line: 1,
        }),
    }
}

/// Formats Aegisub's `# timecode format v2` output through at least `frame_count` frames.
pub fn timecodes_text(times: &AegisubFrameTimes, frame_count: i32) -> String {
    let count = times.held_frames().max(i64::from(frame_count));
    let mut out = String::from("# timecode format v2\n");
    for frame in 0..count {
        out.push_str(&times.start_of(frame).to_string());
        out.push('\n');
    }
    out
}
