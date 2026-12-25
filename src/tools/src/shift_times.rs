use crate::center_times::centered_time;
use crate::retime::{US_PER_MS, micro_dvd_fps, ms_of, zero_it};
use crate::timebase::LegacyTimebase;
use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_subtitle::{
    DocumentTime, LineId, Record, SectionKind, SharedLine, SubtitleFormat, TimeField,
};
use std::collections::{BTreeSet, HashSet};

pub mod shift_rule {
    pub const LEAD_IN: u32 = 1;
    pub const LEAD_OUT: u32 = 2;
    pub const GAP_CLOSED: u32 = 4;
    pub const SNAPPED_START: u32 = 8;
    pub const SNAPPED_END: u32 = 16;
    pub const OVERLAP_CLOSED: u32 = 32;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftTimesSettings {
    pub forward: bool,
    pub by_frames: bool,
    pub time_ms: i32,
    pub frames: i32,
    pub from_start_time: bool,
    pub move_to_video_time: bool,
    pub move_to_audio_time: bool,
    pub tag_times: bool,
    pub center_times: bool,
    pub which_lines: i32,
    pub which_times: i32,
    pub correct_end_times: i32,
    pub time_per_character: i32,
    pub styles: Vec<u8>,
    pub postprocessor: i32,
    pub lead_in: i32,
    pub lead_out: i32,
    pub threshold_start: i32,
    pub threshold_end: i32,
    pub max_overlap: i32,
    pub keyframe_before_start: i32,
    pub keyframe_after_start: i32,
    pub keyframe_before_end: i32,
    pub keyframe_after_end: i32,
}

impl Default for ShiftTimesSettings {
    fn default() -> Self {
        Self {
            forward: true,
            by_frames: false,
            time_ms: 0,
            frames: 0,
            from_start_time: false,
            move_to_video_time: false,
            move_to_audio_time: false,
            tag_times: false,
            center_times: false,
            which_lines: 0,
            which_times: 0,
            correct_end_times: 0,
            time_per_character: 0,
            styles: Vec::new(),
            postprocessor: 0,
            lead_in: 0,
            lead_out: 0,
            threshold_start: 0,
            threshold_end: 0,
            max_overlap: 0,
            keyframe_before_start: 0,
            keyframe_after_start: 0,
            keyframe_before_end: 0,
            keyframe_after_end: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ShiftContext<'a> {
    pub timebase: Option<&'a LegacyTimebase>,
    pub video_frame: Option<i32>,
    pub video_frame_start_ms: Option<i32>,
    pub video_frame_end_ms: Option<i32>,
    pub audio_mark_ms: Option<i32>,
    pub keyframes: &'a [i32],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftProblem {
    NoStylesChosen,
    NoLinesSelected,
    NoExactTimebase,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShiftOutcome {
    pub end_correction_skipped: bool,
    pub centering_skipped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShiftedLine {
    pub id: LineId,
    pub row: usize,
    pub start_before: i32,
    pub end_before: i32,
    pub start: i32,
    pub end: i32,
    pub text: Vec<u8>,
    pub text_changed: bool,
    pub marked: bool,
    pub rules: u32,
}

impl ShiftedLine {
    pub fn changed(&self) -> bool {
        self.start != self.start_before || self.end != self.end_before || self.text_changed
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShiftPlan {
    pub lines: Vec<ShiftedLine>,
    pub amount: i32,
    pub outcome: ShiftOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftFailure {
    Problem(ShiftProblem),
    Refusal(CommandRefusal),
}

impl From<ShiftProblem> for ShiftFailure {
    fn from(problem: ShiftProblem) -> Self {
        Self::Problem(problem)
    }
}

impl From<CommandRefusal> for ShiftFailure {
    fn from(refusal: CommandRefusal) -> Self {
        Self::Refusal(refusal)
    }
}

fn c_atoi_utf16(slice: &[u16]) -> i32 {
    let mut i = 0;
    while i < slice.len() && matches!(slice[i], 0x20 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0d) {
        i += 1;
    }
    let mut sign = 1_i64;
    if i < slice.len() {
        if slice[i] == b'-' as u16 {
            sign = -1;
            i += 1;
        } else if slice[i] == b'+' as u16 {
            i += 1;
        }
    }
    let mut value = 0_i64;
    while i < slice.len() && (b'0' as u16..=b'9' as u16).contains(&slice[i]) {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(slice[i] - b'0' as u16));
        i += 1;
    }
    (value * sign).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Shifts the first two times of `\move` (after its four coordinates), `\t`, and `\fad` by
/// `start` and `end`, floored at 0.
pub fn change_tag_times(text_utf8: &[u8], start: i32, end: i32) -> Vec<u8> {
    let s = String::from_utf8_lossy(text_utf8);
    let mut text: Vec<u16> = s.encode_utf16().collect();

    const MOVE: &[u16] = &[b'm' as u16, b'o' as u16, b'v' as u16, b'e' as u16];
    const T: &[u16] = &[b't' as u16];
    const FAD: &[u16] = &[b'f' as u16, b'a' as u16, b'd' as u16];

    struct Found {
        name: &'static [u16],
        value_start: usize,
        value: Vec<u16>,
    }

    let mut found = Vec::new();
    let mut block = false;
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c == b'{' as u16 {
            block = true;
        } else if c == b'}' as u16 {
            block = false;
        } else if block && c == b'\\' as u16 {
            let mut end_idx = i + 1;
            while end_idx < text.len()
                && text[end_idx] != b'\\' as u16
                && text[end_idx] != b'}' as u16
            {
                end_idx += 1;
            }
            let mut tag = &text[i + 1..end_idx];
            if tag.last() == Some(&(b')' as u16)) {
                tag = &tag[..tag.len() - 1];
            }
            for name in [MOVE, T, FAD] {
                if tag.len() > name.len() && tag.starts_with(name) && tag[name.len()] == b'(' as u16
                {
                    let mut value = &tag[name.len() + 1..];
                    if let Some(close) = value.iter().position(|&ch| ch == b')' as u16) {
                        value = &value[..close];
                    }
                    found.push(Found {
                        name,
                        value_start: i + 1 + name.len() + 1,
                        value: value.to_vec(),
                    });
                    break;
                }
            }
            i = end_idx;
            continue;
        }
        i += 1;
    }

    let mut mismatch = 0_isize;
    for f in &found {
        let mut tokens = Vec::new();
        let mut p = 0;
        while p < f.value.len() {
            let comma = f.value[p..]
                .iter()
                .position(|&ch| ch == b',' as u16)
                .map_or(f.value.len(), |off| p + off);
            if comma > p {
                tokens.push((p, comma - p));
            }
            p = comma + 1;
        }
        let first = if f.name == MOVE { 4 } else { 0 };
        let needed = if f.name == MOVE {
            5
        } else if f.name == T {
            2
        } else {
            1
        };
        if tokens.len() < needed || tokens.len() < first + 2 {
            continue;
        }
        let (a_pos, a_len) = tokens[first];
        let (b_pos, b_len) = tokens[first + 1];
        let t1 = (c_atoi_utf16(&f.value[a_pos..a_pos + a_len]) + start).max(0);
        let t2 = (c_atoi_utf16(&f.value[b_pos..b_pos + b_len]) + end).max(0);
        let rep_str = format!("{t1},{t2}");
        let replacement: Vec<u16> = rep_str.encode_utf16().collect();
        let at = (f.value_start + a_pos) as isize - mismatch;
        let total = a_len + b_len + 1;
        if at < 0 || (at as usize) + total > text.len() {
            continue;
        }
        let at_u = at as usize;
        text.splice(at_u..at_u + total, replacement.iter().copied());
        mismatch += total as isize - replacement.len() as isize;
    }

    String::from_utf16_lossy(&text).into_bytes()
}

fn utf16_length(s: &[u8]) -> usize {
    let mut units = 0;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        let (mut cp, n) = if c < 0x80 {
            (u32::from(c), 1)
        } else if (c >> 5) == 0x6 {
            (u32::from(c & 0x1F), 2)
        } else if (c >> 4) == 0xE {
            (u32::from(c & 0x0F), 3)
        } else {
            (u32::from(c & 0x07), 4)
        };
        for k in 1..n {
            if i + k >= s.len() {
                break;
            }
            cp = (cp << 6) | u32::from(s[i + k] & 0x3F);
        }
        i += n;
        units += if cp >= 0x10000 { 2 } else { 1 };
    }
    units
}

enum StyleFilter<'a> {
    None,
    Small {
        items: Vec<&'a [u8]>,
        first_byte_lo: u128,
        first_byte_hi: u128,
        has_empty: bool,
        min_comma_len: usize,
        wrapped: Vec<u8>,
    },
    Set {
        set: HashSet<&'a [u8]>,
        min_comma_len: usize,
        wrapped: Vec<u8>,
    },
}

impl<'a> StyleFilter<'a> {
    fn build(styles: &'a [u8]) -> Self {
        let mut wrapped = Vec::with_capacity(styles.len() + 2);
        wrapped.push(b',');
        wrapped.extend_from_slice(styles);
        wrapped.push(b',');
        let items: Vec<&'a [u8]> = styles.split(|&b| b == b',').collect();
        let min_comma_len = items
            .windows(2)
            .map(|w| w[0].len() + 1 + w[1].len())
            .min()
            .unwrap_or(usize::MAX);
        if items.len() <= 8 {
            let mut first_byte_lo = 0_u128;
            let mut first_byte_hi = 0_u128;
            let mut has_empty = false;
            for &item in &items {
                if let Some(&b) = item.first() {
                    if b < 128 {
                        first_byte_lo |= 1_u128 << b;
                    } else {
                        first_byte_hi |= 1_u128 << (b - 128);
                    }
                } else {
                    has_empty = true;
                }
            }
            Self::Small {
                items,
                first_byte_lo,
                first_byte_hi,
                has_empty,
                min_comma_len,
                wrapped,
            }
        } else {
            let set = items.into_iter().collect();
            Self::Set {
                set,
                min_comma_len,
                wrapped,
            }
        }
    }

    #[inline]
    fn contains(&self, style: &[u8]) -> bool {
        match self {
            Self::None => false,
            Self::Small {
                items,
                first_byte_lo,
                first_byte_hi,
                has_empty,
                min_comma_len,
                wrapped,
            } => {
                let quick_hit = match style.first() {
                    Some(&b) => {
                        if b < 128 {
                            (*first_byte_lo & (1_u128 << b)) != 0
                        } else {
                            (*first_byte_hi & (1_u128 << (b - 128))) != 0
                        }
                    }
                    None => *has_empty,
                };
                if quick_hit && items.contains(&style) {
                    return true;
                }
                style.len() >= *min_comma_len
                    && style.contains(&b',')
                    && contains_wrapped(wrapped, style)
            }
            Self::Set {
                set,
                min_comma_len,
                wrapped,
            } => {
                if set.contains(style) {
                    return true;
                }
                style.len() >= *min_comma_len
                    && style.contains(&b',')
                    && contains_wrapped(wrapped, style)
            }
        }
    }
}

fn contains_wrapped(wrapped: &[u8], style: &[u8]) -> bool {
    let mut needle = Vec::with_capacity(style.len() + 2);
    needle.push(b',');
    needle.extend_from_slice(style);
    needle.push(b',');
    wrapped.windows(needle.len()).any(|w| w == needle)
}

#[inline]
fn gallop_lower_bound(slice: &[i32], target: i32, hint: &mut usize) -> usize {
    let len = slice.len();
    let mut pos = (*hint).min(len);
    if pos < len && slice[pos] < target {
        let mut step = 1_usize;
        while pos + step < len && slice[pos + step] < target {
            pos += step;
            step <<= 1;
        }
        let hi = (pos + step).min(len);
        pos += slice[pos..hi].partition_point(|&v| v < target);
    } else if pos > 0 && slice[pos - 1] >= target {
        let mut step = 1_usize;
        while step <= pos && slice[pos - step] >= target {
            pos -= step;
            step <<= 1;
        }
        let lo = pos.saturating_sub(step);
        pos = lo + slice[lo..pos].partition_point(|&v| v < target);
    }
    *hint = pos;
    pos
}

fn pick_end_in_sorted_range(slice: &[i32], min_key: i32, target: i32, end_result: &mut i32) {
    let valid = slice.partition_point(|&v| v <= min_key);
    let slice = &slice[valid..];
    if slice.is_empty() {
        return;
    }
    let mut consider = |key: i32| {
        if *end_result < key
            && (*end_result == -1 || (*end_result - target).abs() > (key - target).abs())
        {
            *end_result = key;
        }
    };
    let above = slice.partition_point(|&v| v <= target);
    if above > 0 {
        consider(slice[above - 1]);
    }
    if above < slice.len() {
        consider(slice[above]);
    }
}

#[allow(clippy::too_many_arguments)]
fn snap_sorted_keyframes(
    key_starts: &[i32],
    start_hint: &mut usize,
    end_hint: &mut usize,
    old_start: i32,
    old_end: i32,
    s: &ShiftTimesSettings,
    cur_start: &mut i32,
    cur_end: &mut i32,
    start_mods: &mut i32,
    end_mods: &mut i32,
    rules: &mut u32,
    start_result: &mut i32,
    end_result: &mut i32,
) {
    let cur_start_before = *cur_start;
    let start_range = *cur_start - s.keyframe_before_start;
    let start_range1 = old_start + s.keyframe_after_start;
    let mut hit_old_start = false;
    if start_range <= start_range1 {
        let lo = gallop_lower_bound(key_starts, start_range, start_hint);
        if lo < key_starts.len() && key_starts[lo] <= start_range1 {
            let k0 = key_starts[lo];
            if lo + 1 == key_starts.len() || key_starts[lo + 1] > start_range1 {
                if old_start == k0 {
                    hit_old_start = true;
                    *cur_start = old_start;
                    *start_mods -= 1;
                    *rules &= !shift_rule::LEAD_IN;
                    if old_start < i32::MAX {
                        *start_result = old_start;
                    }
                } else if k0 < i32::MAX {
                    *start_result = k0;
                }
            } else {
                let hi = lo + key_starts[lo..].partition_point(|&v| v <= start_range1);
                let window = &key_starts[lo..hi];
                if old_start >= start_range
                    && old_start <= start_range1
                    && window.binary_search(&old_start).is_ok()
                {
                    hit_old_start = true;
                    *cur_start = old_start;
                    *start_mods -= 1;
                    *rules &= !shift_rule::LEAD_IN;
                    if old_start < i32::MAX {
                        *start_result = old_start;
                    }
                } else if k0 < i32::MAX {
                    *start_result = k0;
                }
            }
        }
    }

    let end_range = old_end - s.keyframe_before_end;
    let end_range1 = *cur_end + s.keyframe_after_end;
    if end_range <= end_range1 {
        let elo = gallop_lower_bound(key_starts, end_range, end_hint);
        if elo < key_starts.len() && key_starts[elo] <= end_range1 {
            let ek0 = key_starts[elo];
            if elo + 1 == key_starts.len() || key_starts[elo + 1] > end_range1 {
                if old_end == ek0 {
                    *cur_end = old_end;
                    *end_mods -= 1;
                    *rules &= !shift_rule::LEAD_OUT;
                    let start_at_end = if hit_old_start && old_end >= old_start {
                        old_start
                    } else {
                        cur_start_before
                    };
                    if old_end > start_at_end && old_end > -1 {
                        *end_result = old_end;
                    }
                } else {
                    let min_key =
                        if hit_old_start && cur_start_before != *cur_start && ek0 < old_start {
                            cur_start_before
                        } else {
                            *cur_start
                        };
                    if ek0 > min_key && *end_result < ek0 {
                        *end_result = ek0;
                    }
                }
            } else {
                let ehi = elo + key_starts[elo..].partition_point(|&v| v <= end_range1);
                let window = &key_starts[elo..ehi];
                if old_end >= end_range
                    && old_end <= end_range1
                    && window.binary_search(&old_end).is_ok()
                {
                    *cur_end = old_end;
                    *end_mods -= 1;
                    *rules &= !shift_rule::LEAD_OUT;
                    let start_at_end = if hit_old_start && old_end >= old_start {
                        old_start
                    } else {
                        cur_start_before
                    };
                    if old_end > start_at_end && old_end > -1 {
                        *end_result = old_end;
                    }
                } else if !hit_old_start || cur_start_before == *cur_start {
                    pick_end_in_sorted_range(window, *cur_start, *cur_end, end_result);
                } else {
                    let split = window.partition_point(|&v| v < old_start);
                    pick_end_in_sorted_range(
                        &window[..split],
                        cur_start_before,
                        *cur_end,
                        end_result,
                    );
                    pick_end_in_sorted_range(&window[split..], *cur_start, *cur_end, end_result);
                }
            }
        }
    }
}

fn frame_offsets(timebase: &LegacyTimebase, start: i32, end: i32) -> (i32, i32) {
    (
        timebase.ms_at(timebase.frame_at(start)) - start,
        timebase.ms_at(timebase.frame_at(end)) - end,
    )
}

fn center_shifted(
    l: &mut ShiftedLine,
    timebase: &LegacyTimebase,
    which_times: i32,
    tag_times: bool,
) {
    let start = if which_times != 2 {
        centered_time(timebase, l.start)
    } else {
        l.start
    };
    let end = if which_times != 1 {
        centered_time(timebase, l.end)
    } else {
        l.end
    };
    if start == l.start && end == l.end {
        return;
    }
    if tag_times {
        let before = frame_offsets(timebase, l.start, l.end);
        let after = frame_offsets(timebase, start, end);
        let text = change_tag_times(&l.text, after.0 - before.0, after.1 - before.1);
        l.text_changed = l.text_changed || text != l.text;
        l.text = text;
    }
    l.start = start;
    l.end = end;
    l.marked = true;
}

fn is_sorted_by_time(lines: &[ShiftedLine]) -> bool {
    lines
        .windows(2)
        .all(|w| (w[0].start, w[0].end) <= (w[1].start, w[1].end))
}

fn sorted_indices(lines: &[ShiftedLine]) -> Option<Vec<usize>> {
    if is_sorted_by_time(lines) {
        return None;
    }
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&idx| (lines[idx].start, lines[idx].end));
    Some(order)
}

pub fn plan_shift(
    session: &DocumentSession,
    s: &ShiftTimesSettings,
    context: &ShiftContext<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<ShiftPlan, ShiftFailure> {
    let doc = session.document();
    let empty_tb = LegacyTimebase::default();
    let timebase = context.timebase.unwrap_or(&empty_tb);
    let exact = timebase.is_exact();
    if s.by_frames && !exact {
        return Err(ShiftProblem::NoExactTimebase.into());
    }
    let fps = micro_dvd_fps(doc);
    if fps.is_some_and(|v| v <= 0.0) {
        return Err(CommandRefusal::Invalid.into());
    }
    let mut pp = s.postprocessor;
    if pp != 0 {
        if doc.parts().format == SubtitleFormat::TmPlayer || pp < 16 {
            pp = 0;
        } else if (pp & 8) != 0 && !exact {
            pp ^= 8;
        }
    }
    let mut time = if s.by_frames { 0 } else { s.time_ms };
    let mut frame = if s.by_frames { s.frames } else { 0 };
    let which_lines = s.which_lines.max(0);
    let mut which_times = s.which_times.max(0);
    if s.styles.is_empty() && which_lines == 5 {
        return Err(ShiftProblem::NoStylesChosen.into());
    }
    let style_filter = if which_lines == 5 {
        StyleFilter::build(&s.styles)
    } else {
        StyleFilter::None
    };
    if !s.forward {
        time = -time;
        frame = -frame;
    }
    if doc.parts().format == SubtitleFormat::TmPlayer {
        which_times = 1;
    }

    let selected = &session.selection().selected;
    let first_selection = if which_lines != 0 {
        let found = if selected.is_empty() {
            None
        } else if let Some(&target) = selected.first().filter(|_| selected.len() == 1) {
            doc.lines().position(|line| line.id == target)
        } else {
            doc.lines().position(|line| selected.contains(&line.id))
        };
        if found.is_none() {
            return Err(ShiftProblem::NoLinesSelected.into());
        }
        found
    } else {
        None
    };

    let difftime = if s.move_to_video_time || s.move_to_audio_time {
        let marked = session
            .selection()
            .active
            .and_then(|id| doc.line(id))
            .or_else(|| doc.lines().next());
        marked.map_or(0, |l| {
            if s.from_start_time {
                ms_of(l.start.value)
            } else {
                ms_of(l.end.value)
            }
        })
    } else {
        0
    };

    if s.move_to_video_time
        && let Some(vf) = context.video_frame
    {
        if s.by_frames {
            frame += vf - timebase.frame_at(difftime);
        } else if let Some(at) = if s.from_start_time {
            context.video_frame_start_ms
        } else {
            context.video_frame_end_ms
        } {
            let mut added = at - difftime;
            if added < 0 {
                added -= 10;
            }
            time += zero_it(added);
        }
    } else if s.move_to_audio_time
        && let Some(mark_ms) = context.audio_mark_ms
    {
        if s.by_frames {
            frame += timebase.frame_at(mark_ms - difftime);
        } else {
            let mut added = mark_ms - difftime;
            if added < 0 {
                added -= 10;
            }
            time += zero_it(added);
        }
    }

    let firsttime = if which_lines == 3 || which_lines == 4 {
        first_selection
            .and_then(|row| doc.lines().nth(row))
            .map_or(0, |l| ms_of(l.start.value))
    } else {
        0
    };

    let mut correct_end_times = s.correct_end_times;
    if pp != 0 {
        time = 0;
        frame = 0;
        which_times = 0;
        correct_end_times = 0;
    }
    let amount = if s.by_frames { frame } else { time };
    if pp > 16 && !exact {
        return Err(ShiftProblem::NoExactTimebase.into());
    }

    let start_end_delay = |start: i32, end: i32| {
        if timebase.is_empty() {
            (0, 0)
        } else {
            frame_offsets(timebase, start, end)
        }
    };

    let event_cap: usize = doc
        .parts()
        .sections
        .iter()
        .filter(|sec| sec.kind == SectionKind::Events)
        .map(|sec| sec.records.len())
        .sum();
    let mut shifted = Vec::new();
    if which_lines == 0 && visible.is_none() {
        shifted.reserve(event_cap);
    } else if which_lines == 5 && visible.is_none() {
        shifted.reserve((event_cap / 4).min(16_384));
    }
    let mut text_lengths: Vec<usize> = Vec::new();
    let mut is_sorted = true;
    let mut prev_sort_key = (i32::MIN, i32::MIN);
    let mut row_index = 0_usize;

    if which_lines == 5
        && visible.is_none()
        && !s.tag_times
        && time != 0
        && which_times == 0
        && correct_end_times == 0
        && !s.center_times
        && pp == 0
    {
        for section in doc.parts().sections.iter() {
            for chunk in section.records.chunks() {
                for record in chunk.iter() {
                    if let Record::Line(line) = record {
                        let i = row_index;
                        row_index += 1;
                        if style_filter.contains(&line.style) {
                            let start_before = ms_of(line.start.value);
                            let end_before = ms_of(line.end.value);
                            shifted.push(ShiftedLine {
                                id: line.id,
                                row: i,
                                start_before,
                                end_before,
                                start: (start_before + time).max(0),
                                end: (end_before + time).max(0),
                                text: Vec::new(),
                                text_changed: false,
                                marked: true,
                                rules: 0,
                            });
                        }
                    }
                }
            }
        }
        return Ok(ShiftPlan {
            lines: shifted,
            amount,
            outcome: ShiftOutcome::default(),
        });
    } else if which_lines == 0
        && visible.is_none()
        && !s.tag_times
        && time == 0
        && frame == 0
        && correct_end_times == 0
    {
        for section in doc.parts().sections.iter() {
            for chunk in section.records.chunks() {
                for record in chunk.iter() {
                    if let Record::Line(line) = record {
                        let i = row_index;
                        row_index += 1;
                        let line_start = ms_of(line.start.value);
                        let line_end = ms_of(line.end.value);
                        let sort_key = (line_start, line_end);
                        if sort_key < prev_sort_key {
                            is_sorted = false;
                        }
                        prev_sort_key = sort_key;
                        shifted.push(ShiftedLine {
                            id: line.id,
                            row: i,
                            start_before: line_start,
                            end_before: line_end,
                            start: line_start,
                            end: line_end,
                            text: Vec::new(),
                            text_changed: false,
                            marked: false,
                            rules: 0,
                        });
                    }
                }
            }
        }
    } else {
        for section in doc.parts().sections.iter() {
            for chunk in section.records.chunks() {
                for record in chunk.iter() {
                    let Record::Line(line) = record else {
                        continue;
                    };
                    let i = row_index;
                    row_index += 1;
                    if let Some(vis) = visible
                        && !vis(line.id)
                    {
                        continue;
                    }
                    let chosen = match which_lines {
                        0 => true,
                        1 => selected.contains(&line.id),
                        2 => first_selection.is_some_and(|first| i >= first),
                        3 => firsttime <= ms_of(line.start.value),
                        4 => firsttime >= ms_of(line.start.value),
                        5 => style_filter.contains(&line.style),
                        _ => false,
                    };
                    if !chosen {
                        continue;
                    }
                    let line_start = ms_of(line.start.value);
                    let line_end = ms_of(line.end.value);
                    let mut l = ShiftedLine {
                        id: line.id,
                        row: i,
                        start_before: line_start,
                        end_before: line_end,
                        start: line_start,
                        end: line_end,
                        text: if s.tag_times {
                            if line.translation().is_empty() {
                                line.text.clone()
                            } else {
                                line.translation().to_vec()
                            }
                        } else {
                            Vec::new()
                        },
                        text_changed: false,
                        marked: false,
                        rules: 0,
                    };
                    if correct_end_times > 1 {
                        text_lengths.push(utf16_length(&line.text));
                    }
                    let before = if s.tag_times {
                        start_end_delay(l.start, l.end)
                    } else {
                        (0, 0)
                    };
                    let mut duration = 0;
                    if time != 0 {
                        if which_times != 2 {
                            l.start = (l.start + time).max(0);
                        }
                        if which_times != 1 {
                            l.end = (l.end + time).max(0);
                        }
                        l.marked = true;
                    } else if frame != 0 {
                        l.marked = true;
                        if which_times == 0 {
                            duration = l.end - l.start;
                        }
                        if which_times != 2 {
                            l.start = zero_it(
                                timebase.start_time_for(timebase.frame_at(l.start) + frame),
                            )
                            .max(0);
                        }
                        if which_times != 1 {
                            l.end =
                                zero_it(timebase.start_time_for(timebase.frame_at(l.end) + frame))
                                    .max(0);
                        }
                    }
                    if s.tag_times {
                        let mut after = start_end_delay(l.start, l.end);
                        if s.by_frames {
                            after.1 += (l.end - l.start) - duration;
                        }
                        let text =
                            change_tag_times(&l.text, after.0 - before.0, after.1 - before.1);
                        l.text_changed = text != l.text;
                        l.text = text;
                    }
                    let sort_key = (l.start, l.end);
                    if sort_key < prev_sort_key {
                        is_sorted = false;
                    }
                    prev_sort_key = sort_key;
                    shifted.push(l);
                }
            }
        }
    }

    let mut outcome = ShiftOutcome::default();
    if correct_end_times > 0 {
        if !exact {
            outcome.end_correction_skipped = true;
        } else {
            let order = if is_sorted {
                None
            } else {
                sorted_indices(&shifted)
            };
            let len = shifted.len();
            let idx_of = |k: usize| order.as_ref().map_or(k, |o| o[k]);
            for k in 0..len.saturating_sub(1) {
                let cur_i = idx_of(k);
                let next_i = idx_of(k + 1);
                let next_start = shifted[next_i].start;
                let next_end = shifted[next_i].end;
                let cur = &mut shifted[cur_i];
                let end_greater = cur.end > next_start || cur.end == next_end || k == 0;
                if correct_end_times > 1 {
                    if end_greater {
                        continue;
                    }
                    let mut new_end = s.time_per_character * text_lengths[cur_i] as i32;
                    if new_end < 1000 {
                        new_end = 1000;
                    }
                    cur.end = (new_end + cur.start).max(0);
                    cur.marked = true;
                }
                if cur.end > next_start {
                    cur.end = next_start;
                    cur.marked = true;
                }
            }
        }
    }

    if s.center_times && pp == 0 {
        if !exact {
            outcome.centering_skipped = true;
        } else {
            for l in &mut shifted {
                center_shifted(l, timebase, which_times, s.tag_times);
            }
        }
    }

    if pp > 16 {
        let order = if is_sorted {
            None
        } else {
            sorted_indices(&shifted)
        };
        let len = shifted.len();
        let mut key_starts = Vec::with_capacity(context.keyframes.len());
        for &kf in context.keyframes {
            key_starts.push(zero_it(timebase.start_time_for(kf)));
        }
        let sorted_keys = key_starts.windows(2).all(|w| w[0] <= w[1])
            && key_starts.first().is_none_or(|&v| v >= 0);
        let mut start_hint = 0_usize;
        let mut end_hint = 0_usize;
        let mut is_previous_end_greater = false;
        let mut is_end_greater = false;
        let mut previous_is_key_frame = true;
        let mut is_previous_end_edited = false;

        for k in 0..len {
            let cur_i = match &order {
                None => k,
                Some(o) => o[k],
            };
            // MUST KILL: `it_i` is the next line for k == 0 and the previous line for k > 0
            let mut it_i = if k + 1 < len {
                match &order {
                    None => k + 1,
                    Some(o) => o[k + 1],
                }
            } else {
                cur_i
            };
            if k + 1 < len {
                let cur_end = shifted[cur_i].end;
                let next = &shifted[it_i];
                is_end_greater = cur_end > next.start || cur_end == next.end || k == 0;
            }
            let mut found_start_keyframe = false;
            let mut found_end_keyframe = false;
            let old_start = shifted[cur_i].start;
            let old_end = shifted[cur_i].end;
            let mut start_mods = 0_i32;
            let mut end_mods = 0_i32;
            let mut previous_end = 0_i32;
            if k != 0 {
                it_i = match &order {
                    None => k - 1,
                    Some(o) => o[k - 1],
                };
                previous_end = shifted[it_i].end;
            }
            let mut cur_start = old_start;
            let mut cur_end = old_end;
            let mut cur_rules = shifted[cur_i].rules;

            if (pp & 1) != 0 {
                cur_start = (cur_start - s.lead_in).max(0);
                start_mods += 1;
                cur_rules |= shift_rule::LEAD_IN;
            }
            if (pp & 2) != 0 {
                cur_end = (cur_end + s.lead_out).max(0);
                end_mods += 1;
                cur_rules |= shift_rule::LEAD_OUT;
            }
            if (pp & 8) != 0 {
                let mut start_result = i32::MAX;
                let mut end_result = -1_i32;
                if sorted_keys {
                    snap_sorted_keyframes(
                        &key_starts,
                        &mut start_hint,
                        &mut end_hint,
                        old_start,
                        old_end,
                        s,
                        &mut cur_start,
                        &mut cur_end,
                        &mut start_mods,
                        &mut end_mods,
                        &mut cur_rules,
                        &mut start_result,
                        &mut end_result,
                    );
                } else {
                    let mut start_range = cur_start - s.keyframe_before_start;
                    let mut start_range1 = old_start + s.keyframe_after_start;
                    let mut end_range = old_end - s.keyframe_before_end;
                    let mut end_range1 = cur_end + s.keyframe_after_end;
                    for &key in &key_starts {
                        if key >= start_range && key <= start_range1 {
                            if old_start == key {
                                start_range = -1;
                                start_range1 = -1;
                                start_result = i32::MAX;
                                cur_start = old_start;
                                start_mods -= 1;
                                cur_rules &= !shift_rule::LEAD_IN;
                            }
                            if start_result > key
                                && (start_result == i32::MAX
                                    || (start_result - cur_start).abs() > (key - cur_start).abs())
                            {
                                start_result = key;
                            }
                        }
                        if key >= end_range && key <= end_range1 {
                            if old_end == key {
                                end_range = -1;
                                end_range1 = -1;
                                end_result = -1;
                                cur_end = old_end;
                                end_mods -= 1;
                                cur_rules &= !shift_rule::LEAD_OUT;
                            }
                            if end_result < key
                                && key > cur_start
                                && (end_result == -1
                                    || (end_result - cur_end).abs() > (key - cur_end).abs())
                            {
                                end_result = key;
                            }
                        }
                    }
                }
                if start_result != i32::MAX {
                    let check_end = if end_result != -1 {
                        end_result
                    } else {
                        cur_end
                    };
                    if cur_start != start_result && check_end - start_result > 600 {
                        cur_start = start_result;
                        start_mods += 1;
                        cur_rules = (cur_rules & !shift_rule::LEAD_IN) | shift_rule::SNAPPED_START;
                    }
                    found_start_keyframe = true;
                }
                if end_result != -1 {
                    if cur_end != end_result && end_result - cur_start > 600 {
                        cur_end = end_result;
                        end_mods += 1;
                        cur_rules = (cur_rules & !shift_rule::LEAD_OUT) | shift_rule::SNAPPED_END;
                    }
                    found_end_keyframe = true;
                }
                if cur_start < previous_end
                    && !is_previous_end_greater
                    && previous_end < old_end
                    && is_previous_end_edited
                {
                    if it_i == cur_i {
                        cur_end = cur_start;
                        cur_rules |= shift_rule::SNAPPED_END;
                    } else {
                        shifted[it_i].end = cur_start;
                        shifted[it_i].rules |= shift_rule::SNAPPED_END;
                    }
                }
            }
            if (pp & 4) != 0 {
                let cdiff = s.threshold_end + s.threshold_start;
                let it_end = if it_i == cur_i {
                    cur_end
                } else {
                    shifted[it_i].end
                };
                let tdiff = cur_start - it_end;
                let mut new_start_time = -1_i32;
                let gap = tdiff <= cdiff && tdiff > 0;
                let overlap = tdiff < 0 && -tdiff <= s.max_overlap;
                let rule = if gap {
                    shift_rule::GAP_CLOSED
                } else {
                    shift_rule::OVERLAP_CLOSED
                };
                if (gap || overlap) && !previous_is_key_frame {
                    let coeff = if cdiff > 0 {
                        ((tdiff as f32 / cdiff as f32) * (s.threshold_end as f32)) as i32
                    } else {
                        tdiff / 2
                    };
                    let adjusted = (it_end + zero_it(coeff)).max(0);
                    if it_i == cur_i {
                        cur_end = adjusted;
                        cur_rules |= rule;
                        shifted[cur_i].marked = true;
                    } else {
                        shifted[it_i].end = adjusted;
                        shifted[it_i].marked = true;
                        shifted[it_i].rules |= rule;
                    }
                    new_start_time = adjusted;
                }
                if !found_start_keyframe && new_start_time != -1 {
                    cur_start = new_start_time.max(0);
                    start_mods += 1;
                    cur_rules |= rule;
                }
            }
            shifted[cur_i].start = cur_start;
            shifted[cur_i].end = cur_end;
            shifted[cur_i].rules = cur_rules;
            if start_mods > 0 || end_mods > 0 {
                shifted[cur_i].marked = true;
            }
            previous_is_key_frame = found_end_keyframe;
            is_previous_end_greater = is_end_greater;
            is_previous_end_edited = end_mods > 0;
        }
    }

    Ok(ShiftPlan {
        lines: shifted,
        amount,
        outcome,
    })
}

pub fn shift_times(
    session: &mut DocumentSession,
    s: &ShiftTimesSettings,
    context: &ShiftContext<'_>,
    visible: Option<&dyn Fn(LineId) -> bool>,
    step_name: &[u8],
) -> Result<ShiftOutcome, ShiftFailure> {
    let plan = plan_shift(session, s, context, visible)?;
    let fps = micro_dvd_fps(session.document());
    let touched: BTreeSet<LineId> = plan.lines.iter().map(|l| l.id).collect();
    let version = if plan.lines.iter().any(|l| l.marked) {
        Some(session.next_change_version())
    } else {
        None
    };
    let lines = plan.lines;
    let command = Command::new(
        step_name.to_vec(),
        session.revision(),
        touched,
        false,
        move |doc| {
            for l in &lines {
                let Some(existing) = doc.line(l.id) else {
                    return false;
                };
                let mut updated = (**existing).clone();
                let set = |field: &mut TimeField, frame_field: &mut Option<i64>, ms: i32| {
                    field.value = DocumentTime::from_microseconds(i64::from(ms) * US_PER_MS);
                    if let Some(fps) = fps {
                        *frame_field = Some(((ms as f32) * ((fps as f32) / 1000.0)).ceil() as i64);
                    }
                };
                let mut sf = updated.start_frame();
                let mut ef = updated.end_frame();
                set(&mut updated.start, &mut sf, l.start);
                set(&mut updated.end, &mut ef, l.end);
                updated.set_start_frame(sf);
                updated.set_end_frame(ef);
                if l.text_changed {
                    if updated.translation().is_empty() {
                        updated.text = l.text.clone();
                    } else {
                        updated.set_translation(l.text.clone());
                    }
                }
                updated.edited = true;
                if l.marked
                    && let Some(v) = version
                {
                    updated.change_version = v;
                }
                doc.replace_line(SharedLine::new(updated));
            }
            true
        },
    );
    session.run_on_unlocked_keeping_marks(command)?;
    Ok(plan.outcome)
}

pub fn shift_profile_text(name: &str, s: &ShiftTimesSettings) -> String {
    let flag = |b: bool| if b { "1" } else { "0" };
    let styles = String::from_utf8_lossy(&s.styles);
    // Legacy profiles on disk carry the audio flag under a second "MoveToVideoTime" label.
    format!(
        "{name}: Time: {} Forward: {} Frames: {} MoveTagTimes: {} MoveToStartTimes: {} MoveToVideoTime: {} MoveToVideoTime: {} WhichLines: {} StylesText: {styles} WhichTimes: {} EndTimeCorrection: {}",
        s.time_ms,
        flag(s.forward),
        flag(s.by_frames),
        flag(s.tag_times),
        flag(s.from_start_time),
        flag(s.move_to_video_time),
        flag(s.move_to_audio_time),
        s.which_lines,
        s.which_times,
        s.correct_end_times,
    )
}

pub fn shift_profile_name(text: &str) -> &str {
    match text.find(':') {
        Some(pos) => &text[..pos],
        None => text,
    }
}

fn c_atoi_str(s: &str) -> i32 {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut sign = 1_i64;
    if i < bytes.len() {
        if bytes[i] == b'-' {
            sign = -1;
            i += 1;
        } else if bytes[i] == b'+' {
            i += 1;
        }
    }
    let mut value = 0_i64;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[i] - b'0'));
        i += 1;
    }
    (value * sign).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub fn apply_shift_profile(text: &str, mut s: ShiftTimesSettings) -> ShiftTimesSettings {
    let rest = match text.find(':') {
        Some(colon) => {
            let after = &text[colon + 1..];
            if after.is_empty() { "" } else { &after[1..] }
        }
        None => "",
    };
    let tokens: Vec<&str> = rest.split(' ').collect();
    let mut k = 1_usize;
    let mut next = || -> Option<&str> {
        let v = *tokens.get(k)?;
        k += 2;
        Some(v)
    };
    if let Some(v) = next() {
        s.time_ms = c_atoi_str(v);
    }
    if let Some(v) = next() {
        s.forward = v == "1";
    }
    if let Some(v) = next() {
        s.by_frames = v == "1";
    }
    if let Some(v) = next() {
        s.tag_times = v == "1";
    }
    if let Some(v) = next() {
        s.from_start_time = v == "1";
    }
    if let Some(v) = next() {
        s.move_to_video_time = v == "1";
    }
    if let Some(v) = next() {
        s.move_to_audio_time = v == "1";
    }
    if let Some(v) = next() {
        s.which_lines = c_atoi_str(v);
    }
    if let Some(v) = next() {
        s.styles = v.as_bytes().to_vec();
    }
    if let Some(v) = next() {
        s.which_times = c_atoi_str(v);
    }
    if let Some(v) = next() {
        s.correct_end_times = c_atoi_str(v);
    }
    s
}
