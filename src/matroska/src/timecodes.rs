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

/// Fixed rational denominator used by Aegisub VFR frame-time extrapolation.
pub const TIMECODES_DENOMINATOR: i64 = 1_000_000;

const MAX_TIMECODES: usize = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimecodesFormat {
    V1,
    V2,
    V4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimecodesProblem {
    Empty,
    UnknownFormat,
    MalformedLine,
    NegativeFrame,
    EndBeforeStart,
    RangeTooLarge,
    Overlap,
    FpsNotPositive,
    FpsAbove1000,
    TimeOutOfRange,
    TooFewTimes,
    TooManyTimes,
    OutOfOrder,
    AllIdentical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimecodesError {
    pub problem: TimecodesProblem,
    pub line: usize,
}

impl TimecodesError {
    pub const fn new(problem: TimecodesProblem, line: usize) -> Self {
        Self { problem, line }
    }
}

/// Dialect rules controlling mkvmerge vs Aegisub timecode file parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimecodesRules {
    pub timestamp_headers: bool,
    pub v4: bool,
    pub mkvmerge_lines: bool,
    pub round_fractions: bool,
}

impl Default for TimecodesRules {
    fn default() -> Self {
        Self {
            timestamp_headers: true,
            v4: true,
            mkvmerge_lines: true,
            round_fractions: true,
        }
    }
}

/// Parsed timecode table with normalized zero-based frame start times in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timecodes {
    pub format: TimecodesFormat,
    pub starts_ms: Vec<i64>,
    pub numerator: i64,
    pub last: i64,
}

impl Timecodes {
    /// Builds a constant-frame-rate timecode table for positive `fps <= 1000.0`.
    pub fn from_fps(fps: f64) -> Option<Self> {
        if !fps.is_finite() || fps <= 0.0 || fps > 1000.0 {
            return None;
        }
        let numerator = (fps * TIMECODES_DENOMINATOR as f64).round() as i64;
        if numerator <= 0 {
            return None;
        }
        Some(Self {
            format: TimecodesFormat::V1,
            starts_ms: vec![0],
            numerator,
            last: 0,
        })
    }

    /// Snaps `time_ms` to the start of its frame, rounded to milliseconds as mkvmerge writes (Q933).
    pub fn snap_ms_to_frame_start(&self, time_ms: i64) -> i64 {
        if time_ms <= 0 || self.numerator <= 0 {
            return 0;
        }
        let ft = AegisubFrameTimes::from_timecodes(self);
        if self.starts_ms.len() > 1 {
            let last_table_ms = *self.starts_ms.last().unwrap_or(&0);
            if time_ms <= last_table_ms {
                let idx = self.starts_ms.partition_point(|&s| s <= time_ms);
                return self.starts_ms[idx.saturating_sub(1)];
            }
        }
        let base_frames = self.starts_ms.len().saturating_sub(1) as i64;
        let base_ms = *self.starts_ms.last().unwrap_or(&0);
        let extra_ms = (time_ms - base_ms).max(0);
        let approx_extra = (i128::from(extra_ms) * i128::from(self.numerator))
            / (1000 * i128::from(TIMECODES_DENOMINATOR));
        let mut frame = base_frames + approx_extra as i64;
        while ft.start_of(frame + 1) <= time_ms {
            frame += 1;
        }
        while frame > 0 && ft.start_of(frame) > time_ms {
            frame -= 1;
        }
        ft.start_of(frame).max(0)
    }
}

/// Frame↔millisecond mapping matching libaegisub's `Framerate` VFR behaviour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AegisubFrameTimes {
    starts: Vec<i64>,
    numerator: i64,
    last: i64,
}

impl AegisubFrameTimes {
    pub fn from_timecodes(timecodes: &Timecodes) -> Self {
        Self {
            starts: timecodes.starts_ms.clone(),
            numerator: timecodes.numerator,
            last: timecodes.last,
        }
    }

    pub fn from_frame_starts(mut starts_ms: Vec<i64>) -> Option<Self> {
        if starts_ms.len() < 2
            || !starts_ms.windows(2).all(|w| w[0] <= w[1])
            || starts_ms.last() <= starts_ms.first()
        {
            return None;
        }
        let first = starts_ms[0];
        for s in &mut starts_ms {
            *s -= first;
        }
        let frames = (starts_ms.len() - 1) as i64;
        let back = *starts_ms.last()?;
        let last = frames * TIMECODES_DENOMINATOR * 1000;
        Some(Self {
            starts: starts_ms,
            numerator: last / back,
            last,
        })
    }

    pub fn start_of(&self, frame: i64) -> i64 {
        if frame < 0 {
            return frame * TIMECODES_DENOMINATOR * 1000 / self.numerator;
        }
        let size = self.starts.len() as i64;
        if frame >= size {
            return ((frame - size + 1) * 1000 * TIMECODES_DENOMINATOR
                + self.last
                + self.numerator / 2)
                / self.numerator;
        }
        self.starts[frame as usize]
    }
}

struct RawLine<'a> {
    text: &'a str,
    number: usize,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0B | 0x0C)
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
        .map_or(0, |i| i + 1);
    if start >= end { "" } else { &s[start..end] }
}

fn after_spaces(s: &str) -> &str {
    let bytes = s.as_bytes();
    let start = bytes
        .iter()
        .position(|&b| !is_space(b))
        .unwrap_or(bytes.len());
    &s[start..]
}

fn skippable(line: &str) -> bool {
    let t = trimmed(line);
    t.is_empty() || t.starts_with('#')
}

fn leading_i32(s: &mut &str) -> Option<i32> {
    let cur = after_spaces(s);
    let bytes = cur.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let start_digits = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start_digits {
        return None;
    }
    let token = &cur[..i];
    let val = token.parse::<i32>().ok()?;
    *s = &cur[i..];
    Some(val)
}

fn leading_f64(s: &mut &str) -> Option<f64> {
    let cur = after_spaces(s);
    let bytes = cur.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut digits = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let exp_start = i;
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp_digits = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_digits {
            i = exp_start;
        }
    }
    let val = cur[..i].parse::<f64>().ok()?;
    *s = &cur[i..];
    Some(val)
}

fn whole_f64(s: &str) -> Option<f64> {
    let mut rest = s;
    let val = leading_f64(&mut rest)?;
    if !after_spaces(rest).is_empty() {
        return None;
    }
    Some(val)
}

fn header_format(header: &str, rules: TimecodesRules) -> Option<TimecodesFormat> {
    let h = if rules.mkvmerge_lines {
        trimmed(header)
    } else {
        header
    };
    let words: &[&str] = if rules.timestamp_headers {
        &["timecode", "timestamp"]
    } else {
        &["timecode"]
    };
    for word in words {
        if h == format!("# {word} format v1") {
            return Some(TimecodesFormat::V1);
        }
        if h == format!("# {word} format v2") {
            return Some(TimecodesFormat::V2);
        }
        if rules.v4 && h == format!("# {word} format v4") {
            return Some(TimecodesFormat::V4);
        }
    }
    None
}

fn from_times(mut out: Timecodes) -> Result<Timecodes, TimecodesError> {
    if out.format == TimecodesFormat::V4 {
        out.starts_ms.sort();
    }
    if out.starts_ms.len() <= 1 {
        return Err(TimecodesError::new(TimecodesProblem::TooFewTimes, 0));
    }
    if !out.starts_ms.windows(2).all(|w| w[0] <= w[1]) {
        return Err(TimecodesError::new(TimecodesProblem::OutOfOrder, 0));
    }
    if out.starts_ms.first() == out.starts_ms.last() {
        return Err(TimecodesError::new(TimecodesProblem::AllIdentical, 0));
    }
    let first = out.starts_ms[0];
    for t in &mut out.starts_ms {
        *t -= first;
    }
    let frames = (out.starts_ms.len() - 1) as i64;
    if frames > i64::MAX / (TIMECODES_DENOMINATOR * 1000) {
        return Err(TimecodesError::new(TimecodesProblem::TooManyTimes, 0));
    }
    let back = *out.starts_ms.last().unwrap();
    out.last = frames * TIMECODES_DENOMINATOR * 1000;
    out.numerator = out.last / back;
    Ok(out)
}

fn parse_v2(
    lines: &[RawLine<'_>],
    format: TimecodesFormat,
    rules: TimecodesRules,
) -> Result<Timecodes, TimecodesError> {
    let mut starts_ms = Vec::new();
    for line in &lines[1..] {
        let time = if rules.mkvmerge_lines {
            if skippable(line.text) {
                continue;
            }
            let Some(val) = whole_f64(line.text) else {
                return Err(TimecodesError::new(
                    TimecodesProblem::MalformedLine,
                    line.number,
                ));
            };
            if !val.is_finite() {
                return Err(TimecodesError::new(
                    TimecodesProblem::MalformedLine,
                    line.number,
                ));
            }
            let ms = if rules.round_fractions {
                val.round()
            } else {
                val.trunc()
            };
            if ms.abs() > i32::MAX as f64 {
                return Err(TimecodesError::new(
                    TimecodesProblem::TimeOutOfRange,
                    line.number,
                ));
            }
            ms as i64
        } else {
            let mut rest = line.text;
            let Some(val) = leading_i32(&mut rest) else {
                continue;
            };
            i64::from(val)
        };
        if starts_ms.len() >= MAX_TIMECODES {
            return Err(TimecodesError::new(
                TimecodesProblem::TooManyTimes,
                line.number,
            ));
        }
        starts_ms.push(time);
    }
    from_times(Timecodes {
        format,
        starts_ms,
        numerator: 0,
        last: 0,
    })
}

struct V1Range {
    start: i32,
    end: i32,
    fps: f64,
    line: usize,
}

fn parse_v1_range(
    line: &RawLine<'_>,
    rules: TimecodesRules,
) -> Result<Option<V1Range>, TimecodesError> {
    if line.text.is_empty()
        || line.text.starts_with('#')
        || (rules.mkvmerge_lines && skippable(line.text))
    {
        return Ok(None);
    }
    let malformed = || TimecodesError::new(TimecodesProblem::MalformedLine, line.number);
    let mut rest = if rules.mkvmerge_lines {
        trimmed(line.text)
    } else {
        line.text
    };
    let start = leading_i32(&mut rest).ok_or_else(malformed)?;
    rest = after_spaces(rest).strip_prefix(',').ok_or_else(malformed)?;
    let end = leading_i32(&mut rest).ok_or_else(malformed)?;
    rest = after_spaces(rest).strip_prefix(',').ok_or_else(malformed)?;
    let fps = leading_f64(&mut rest).ok_or_else(malformed)?;
    if !rest.is_empty() {
        return Err(malformed());
    }
    if start < 0 || end < 0 {
        return Err(TimecodesError::new(
            TimecodesProblem::NegativeFrame,
            line.number,
        ));
    }
    if end < start {
        return Err(TimecodesError::new(
            TimecodesProblem::EndBeforeStart,
            line.number,
        ));
    }
    if end as usize > MAX_TIMECODES - 2 {
        return Err(TimecodesError::new(
            TimecodesProblem::RangeTooLarge,
            line.number,
        ));
    }
    if !fps.is_finite() || fps <= 0.0 {
        return Err(TimecodesError::new(
            TimecodesProblem::FpsNotPositive,
            line.number,
        ));
    }
    if fps > 1000.0 {
        return Err(TimecodesError::new(
            TimecodesProblem::FpsAbove1000,
            line.number,
        ));
    }
    Ok(Some(V1Range {
        start,
        end,
        fps,
        line: line.number,
    }))
}

fn append_v1(times: &mut Vec<i64>, time: f64) -> bool {
    if !time.is_finite() || time < 0.0 || time > (i32::MAX as f64) - 0.5 {
        return false;
    }
    times.push((time + 0.5) as i32 as i64);
    true
}

fn parse_v1(lines: &[RawLine<'_>], rules: TimecodesRules) -> Result<Timecodes, TimecodesError> {
    let mut at = 0usize;
    if lines[0].text.starts_with('#') {
        at = 1;
        while rules.mkvmerge_lines && at < lines.len() && skippable(lines[at].text) {
            at += 1;
        }
    }
    let assume = if at < lines.len() {
        &lines[at]
    } else {
        return Err(TimecodesError::new(
            TimecodesProblem::MalformedLine,
            lines.last().map_or(1, |l| l.number + 1),
        ));
    };
    let fps_text = if rules.mkvmerge_lines {
        let t = trimmed(assume.text);
        if t.len() <= 6 || !is_space(t.as_bytes()[6]) || !t[..6].eq_ignore_ascii_case("assume") {
            return Err(TimecodesError::new(
                TimecodesProblem::MalformedLine,
                assume.number,
            ));
        }
        trimmed(&t[6..])
    } else if assume.text.len() < 7 {
        ""
    } else {
        trimmed(&assume.text[7..])
    };
    let Some(assumed_fps) = whole_f64(fps_text) else {
        return Err(TimecodesError::new(
            TimecodesProblem::FpsNotPositive,
            assume.number,
        ));
    };
    if !assumed_fps.is_finite() || assumed_fps <= 0.0 {
        return Err(TimecodesError::new(
            TimecodesProblem::FpsNotPositive,
            assume.number,
        ));
    }
    if assumed_fps > 1000.0 {
        return Err(TimecodesError::new(
            TimecodesProblem::FpsAbove1000,
            assume.number,
        ));
    }

    let mut ranges = Vec::new();
    for line in &lines[at + 1..] {
        if let Some(r) = parse_v1_range(line, rules)? {
            ranges.push(r);
        }
    }
    ranges.sort_by_key(|r| r.start);

    let mut starts_ms = Vec::new();
    let mut time = 0.0f64;
    let mut frame = 0i32;
    for r in &ranges {
        if frame > r.start {
            return Err(TimecodesError::new(TimecodesProblem::Overlap, r.line));
        }
        while frame < r.start {
            if !append_v1(&mut starts_ms, time) {
                return Err(TimecodesError::new(TimecodesProblem::TimeOutOfRange, 0));
            }
            time += 1000.0 / assumed_fps;
            frame += 1;
        }
        while frame <= r.end {
            if !append_v1(&mut starts_ms, time) {
                return Err(TimecodesError::new(TimecodesProblem::TimeOutOfRange, 0));
            }
            time += 1000.0 / r.fps;
            frame += 1;
        }
    }
    if !append_v1(&mut starts_ms, time) {
        return Err(TimecodesError::new(TimecodesProblem::TimeOutOfRange, 0));
    }
    let last = time * assumed_fps * (TIMECODES_DENOMINATOR as f64);
    if !last.is_finite() || last >= (2.0_f64).powi(63) {
        return Err(TimecodesError::new(TimecodesProblem::TimeOutOfRange, 0));
    }
    Ok(Timecodes {
        format: TimecodesFormat::V1,
        starts_ms,
        numerator: (assumed_fps * (TIMECODES_DENOMINATOR as f64)) as i64,
        last: last as i64,
    })
}

/// Parses an mkvmerge/Aegisub v1, v2, or v4 timecodes file.
pub fn parse_timecodes(text: &str, rules: TimecodesRules) -> Result<Timecodes, TimecodesError> {
    let body = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut lines = Vec::new();
    for (idx, raw) in body.split('\n').enumerate() {
        let stripped = raw.strip_suffix('\r').unwrap_or(raw);
        lines.push(RawLine {
            text: stripped,
            number: idx + 1,
        });
    }
    if body.is_empty() || lines.is_empty() {
        return Err(TimecodesError::new(TimecodesProblem::Empty, 0));
    }
    let first = &lines[0];
    let Some(format) = header_format(first.text, rules) else {
        if !rules.mkvmerge_lines && first.text.starts_with("Assume ") {
            return parse_v1(&lines, rules);
        }
        return Err(TimecodesError::new(
            TimecodesProblem::UnknownFormat,
            first.number,
        ));
    };
    match format {
        TimecodesFormat::V1 => parse_v1(&lines, rules),
        TimecodesFormat::V2 | TimecodesFormat::V4 => parse_v2(&lines, format, rules),
    }
}
