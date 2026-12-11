use crate::retime::{Retime, ms_of, retime, zero_it};
use crate::shift_times::ShiftTimesSettings;
use crate::timebase::LegacyTimebase;
use hikari_document::{CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{LineId, SharedLine};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimingEdge {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimingToward {
    Previous,
    Next,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimingReason {
    #[default]
    Kept,
    OnKeyframe,
    KeyframeBefore,
    KeyframeAfter,
    Linked,
    LeadIn,
    LeadOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingSuggestion {
    pub line: LineId,
    pub start_before: i32,
    pub end_before: i32,
    pub start_ms: i32,
    pub end_ms: i32,
    pub start_reason: TimingReason,
    pub end_reason: TimingReason,
    pub start_frames: i32,
    pub end_frames: i32,
    pub linked: Option<LineId>,
    pub linked_end_before: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSpanMs {
    pub start_ms: i32,
    pub end_ms: i32,
}

fn commit_pending(session: &mut DocumentSession) {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
}

fn frame_start(timebase: &LegacyTimebase, frame: i32) -> i32 {
    zero_it(timebase.start_time_for(frame.max(0)))
}

fn uncommented_neighbour<'a>(
    lines: &'a [&'a SharedLine],
    at: usize,
    toward: TimingToward,
) -> Option<&'a SharedLine> {
    match toward {
        TimingToward::Previous => lines[..at].iter().rev().copied().find(|l| !l.comment),
        TimingToward::Next => lines[at + 1..].iter().copied().find(|l| !l.comment),
    }
}

fn apply(
    session: &mut DocumentSession,
    name: &[u8],
    times: &BTreeMap<LineId, Retime>,
) -> Result<(), CommandRefusal> {
    if times.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    if !retime(session, name, times)? {
        return Err(CommandRefusal::Invalid);
    }
    Ok(())
}

fn sorted_keyframes(keyframes: &[i32]) -> Vec<i32> {
    let mut sorted = keyframes.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
}

fn keyframe_before(sorted: &[i32], frame: i32) -> Option<i32> {
    let idx = sorted.partition_point(|&kf| kf < frame);
    idx.checked_sub(1).map(|i| sorted[i])
}

fn keyframe_after(sorted: &[i32], frame: i32) -> Option<i32> {
    let idx = sorted.partition_point(|&kf| kf <= frame);
    sorted.get(idx).copied()
}

fn for_each_nudged(
    session: &DocumentSession,
    shift_following: bool,
    mut visit: impl FnMut(&SharedLine, bool),
) {
    let lines: Vec<&SharedLine> = session.document().lines().collect();
    let selected = &session.selection().selected;
    let Some(last_selected) = lines.iter().rposition(|l| selected.contains(&l.id)) else {
        return;
    };
    let below = last_selected + 1;
    for (i, line) in lines.iter().enumerate() {
        if selected.contains(&line.id) {
            visit(line, true);
        } else if shift_following && i >= below {
            visit(line, false);
        }
    }
}

pub fn snap_to_adjacent_keyframe(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    keyframes: &[i32],
    edge: TimingEdge,
    toward: TimingToward,
) -> Result<(), CommandRefusal> {
    commit_pending(session);
    let sorted = sorted_keyframes(keyframes);
    let selected = &session.selection().selected;
    let mut times = BTreeMap::new();
    for l in session.document().lines() {
        if !selected.contains(&l.id) {
            continue;
        }
        let first = timebase.frame_at(ms_of(l.start.value));
        let after = timebase.frame_at(ms_of(l.end.value));
        let from = match edge {
            TimingEdge::Start => first,
            TimingEdge::End => after,
        };
        let kf = match toward {
            TimingToward::Previous => keyframe_before(&sorted, from),
            TimingToward::Next => keyframe_after(&sorted, from),
        };
        let Some(kf) = kf else {
            continue;
        };
        if edge == TimingEdge::Start && kf < after {
            times.entry(l.id).or_insert_with(Retime::default).start_ms =
                Some(frame_start(timebase, kf));
        } else if edge == TimingEdge::End && kf > first {
            times.entry(l.id).or_insert_with(Retime::default).end_ms =
                Some(frame_start(timebase, kf));
        }
    }
    apply(session, b"Snapping to the adjacent keyframe", &times)
}

pub fn snap_to_scene(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    keyframes: &[i32],
    video_frame: i32,
) -> Result<(), CommandRefusal> {
    commit_pending(session);
    let sorted = sorted_keyframes(keyframes);
    if sorted.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let selected = &session.selection().selected;
    let mut times = BTreeMap::new();
    for l in session.document().lines() {
        if !selected.contains(&l.id) {
            continue;
        }
        let frame = if selected.len() < 2 {
            video_frame
        } else {
            timebase.frame_at(ms_of(l.start.value))
        };
        let at = sorted.partition_point(|&kf| kf <= frame);
        let first = if at == 0 { 0 } else { sorted[at - 1] };
        let after = if at == sorted.len() {
            timebase.frame_count().max(first + 1)
        } else {
            sorted[at]
        };
        times.insert(
            l.id,
            Retime {
                start_ms: Some(frame_start(timebase, first)),
                end_ms: Some(frame_start(timebase, after)),
            },
        );
    }
    apply(session, b"Snapping to the scene", &times)
}

pub fn change_lead(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    edge: TimingEdge,
    add: bool,
    amount_ms: i32,
) -> Result<(), CommandRefusal> {
    commit_pending(session);
    let lines: Vec<&SharedLine> = session.document().lines().collect();
    let selected = &session.selection().selected;
    let mut times = BTreeMap::new();
    for (i, &l) in lines.iter().enumerate() {
        if !selected.contains(&l.id) {
            continue;
        }
        let start = ms_of(l.start.value);
        let end = ms_of(l.end.value);
        let first = timebase.frame_at(start);
        let after = timebase.frame_at(end);
        match edge {
            TimingEdge::Start => {
                let target = if add {
                    start - amount_ms
                } else {
                    start + amount_ms
                };
                let mut frame = timebase.frame_at(target.max(0));
                if add {
                    if let Some(before) = uncommented_neighbour(&lines, i, TimingToward::Previous)
                        && ms_of(before.end.value) <= start
                    {
                        frame = frame.max(timebase.frame_at(ms_of(before.end.value)));
                    }
                } else {
                    frame = frame.min(after - 1);
                }
                times.entry(l.id).or_insert_with(Retime::default).start_ms =
                    Some(frame_start(timebase, frame));
            }
            TimingEdge::End => {
                let target = if add {
                    end + amount_ms
                } else {
                    end - amount_ms
                };
                let mut frame = timebase.frame_at(target.max(0));
                if add {
                    if let Some(next) = uncommented_neighbour(&lines, i, TimingToward::Next)
                        && ms_of(next.start.value) >= end
                    {
                        frame = frame.min(timebase.frame_at(ms_of(next.start.value)));
                    }
                } else {
                    frame = frame.max(first + 1);
                }
                times.entry(l.id).or_insert_with(Retime::default).end_ms =
                    Some(frame_start(timebase, frame));
            }
        }
    }
    let name: &[u8] = match (edge, add) {
        (TimingEdge::Start, true) => b"Adding lead-in",
        (TimingEdge::Start, false) => b"Removing lead-in",
        (TimingEdge::End, true) => b"Adding lead-out",
        (TimingEdge::End, false) => b"Removing lead-out",
    };
    apply(session, name, &times)
}

pub fn nudge_edge_by_frames(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    edge: TimingEdge,
    frames: i32,
    shift_following: bool,
) -> Result<(), CommandRefusal> {
    commit_pending(session);
    let mut times = BTreeMap::new();
    for_each_nudged(session, shift_following, |l, is_selected| {
        let first = timebase.frame_at(ms_of(l.start.value));
        let after = timebase.frame_at(ms_of(l.end.value));
        if !is_selected {
            times.insert(
                l.id,
                Retime {
                    start_ms: Some(frame_start(timebase, first + frames)),
                    end_ms: Some(frame_start(timebase, after + frames)),
                },
            );
        } else if edge == TimingEdge::Start {
            times.entry(l.id).or_insert_with(Retime::default).start_ms = Some(frame_start(
                timebase,
                (first + frames).clamp(0, (after - 1).max(0)),
            ));
        } else {
            times.entry(l.id).or_insert_with(Retime::default).end_ms =
                Some(frame_start(timebase, (after + frames).max(first + 1)));
        }
    });
    let name: &[u8] = match edge {
        TimingEdge::Start => b"Moving the start by frames",
        TimingEdge::End => b"Moving the end by frames",
    };
    apply(session, name, &times)
}

pub fn nudge_edge_by_ms(
    session: &mut DocumentSession,
    edge: TimingEdge,
    ms: i32,
    shift_following: bool,
) -> Result<(), CommandRefusal> {
    const SHORTEST: i32 = 10;
    commit_pending(session);
    let mut times = BTreeMap::new();
    for_each_nudged(session, shift_following, |l, is_selected| {
        let start = ms_of(l.start.value);
        let end = ms_of(l.end.value);
        if !is_selected {
            times.insert(
                l.id,
                Retime {
                    start_ms: Some(start + ms),
                    end_ms: Some(end + ms),
                },
            );
        } else if edge == TimingEdge::Start {
            times.entry(l.id).or_insert_with(Retime::default).start_ms =
                Some((start + ms).clamp(0, (end - SHORTEST).max(0)));
        } else {
            times.entry(l.id).or_insert_with(Retime::default).end_ms =
                Some((end + ms).max(start + SHORTEST));
        }
    });
    let name: &[u8] = match edge {
        TimingEdge::Start => b"Moving the start",
        TimingEdge::End => b"Moving the end",
    };
    apply(session, name, &times)
}

pub fn extend_neighbour(
    session: &mut DocumentSession,
    toward: TimingToward,
) -> Result<(), CommandRefusal> {
    commit_pending(session);
    let active = session.selection().active.ok_or(CommandRefusal::Invalid)?;
    let lines: Vec<&SharedLine> = session.document().lines().collect();
    let at = lines
        .iter()
        .position(|l| l.id == active)
        .ok_or(CommandRefusal::Invalid)?;
    let other = uncommented_neighbour(&lines, at, toward).ok_or(CommandRefusal::Invalid)?;
    let mut times = BTreeMap::new();
    match toward {
        TimingToward::Previous => {
            let to = ms_of(lines[at].start.value);
            if ms_of(other.start.value) > to {
                return Err(CommandRefusal::Invalid);
            }
            times.insert(
                other.id,
                Retime {
                    start_ms: None,
                    end_ms: Some(to),
                },
            );
        }
        TimingToward::Next => {
            let to = ms_of(lines[at].end.value);
            if ms_of(other.end.value) < to {
                return Err(CommandRefusal::Invalid);
            }
            times.insert(
                other.id,
                Retime {
                    start_ms: Some(to),
                    end_ms: None,
                },
            );
        }
    }
    let name: &[u8] = match toward {
        TimingToward::Previous => b"Extending the previous line",
        TimingToward::Next => b"Extending the next line",
    };
    apply(session, name, &times)
}

pub fn suggest_timing(
    document: &SubtitleDocument,
    line: LineId,
    timebase: &LegacyTimebase,
    keyframes: &[i32],
    settings: &ShiftTimesSettings,
) -> Option<TimingSuggestion> {
    let lines: Vec<&SharedLine> = document.lines().collect();
    let at = lines.iter().position(|l| l.id == line)?;
    if lines[at].comment {
        return None;
    }
    let rules = settings.postprocessor;
    let lead_in = (rules & 1) != 0;
    let lead_out = (rules & 2) != 0;
    let link = (rules & 4) != 0;
    let snap = (rules & 8) != 0;

    let keys: Vec<(i32, i32)> = sorted_keyframes(keyframes)
        .into_iter()
        .map(|kf| (frame_start(timebase, kf), kf))
        .collect();
    let on_keyframe = |ms: i32| keys.iter().any(|&(t, _)| t == ms);
    let rounded = |ms: i32| frame_start(timebase, timebase.frame_at(ms.max(0)));

    let start = ms_of(lines[at].start.value);
    let end = ms_of(lines[at].end.value);
    let start_frame = timebase.frame_at(start);
    let end_frame = timebase.frame_at(end);

    let mut s = TimingSuggestion {
        line,
        start_before: start,
        end_before: end,
        start_ms: start,
        end_ms: end,
        start_reason: TimingReason::Kept,
        end_reason: TimingReason::Kept,
        start_frames: 0,
        end_frames: 0,
        linked: None,
        linked_end_before: 0,
    };

    if snap && on_keyframe(start) {
        s.start_reason = TimingReason::OnKeyframe;
    } else {
        if snap {
            for &(time, frame) in keys.iter().rev() {
                if time < start && start - time <= settings.keyframe_before_start {
                    s.start_ms = time;
                    s.start_reason = TimingReason::KeyframeBefore;
                    s.start_frames = start_frame - frame;
                    break;
                }
            }
            if s.start_reason == TimingReason::Kept {
                for &(time, frame) in &keys {
                    if time > start
                        && time - start <= settings.keyframe_after_start
                        && frame < end_frame
                    {
                        s.start_ms = time;
                        s.start_reason = TimingReason::KeyframeAfter;
                        s.start_frames = frame - start_frame;
                        break;
                    }
                }
            }
        }
        let before = uncommented_neighbour(&lines, at, TimingToward::Previous);
        if s.start_reason == TimingReason::Kept
            && link
            && let Some(before) = before
        {
            let before_end = ms_of(before.end.value);
            let linked = if lead_in {
                rounded(start - settings.lead_in)
            } else {
                start
            };
            if (start - before_end).abs() <= settings.threshold_start
                && !on_keyframe(before_end)
                && linked > ms_of(before.start.value)
            {
                s.start_ms = linked;
                s.start_reason = TimingReason::Linked;
                s.linked = Some(before.id);
                s.linked_end_before = before_end;
            }
        }
        if s.start_reason == TimingReason::Kept && lead_in {
            s.start_ms = rounded(start - settings.lead_in);
            s.start_reason = TimingReason::LeadIn;
        }
    }

    if snap && on_keyframe(end) {
        s.end_reason = TimingReason::OnKeyframe;
    } else {
        if snap {
            for &(time, frame) in keys.iter().rev() {
                if time < end && end - time <= settings.keyframe_before_end && time > s.start_ms {
                    s.end_ms = time;
                    s.end_reason = TimingReason::KeyframeBefore;
                    s.end_frames = end_frame - frame;
                    break;
                }
            }
            if s.end_reason == TimingReason::Kept {
                for &(time, frame) in &keys {
                    if time > end && time - end <= settings.keyframe_after_end {
                        s.end_ms = time;
                        s.end_reason = TimingReason::KeyframeAfter;
                        s.end_frames = frame - end_frame;
                        break;
                    }
                }
            }
        }
        if s.end_reason == TimingReason::Kept && lead_out {
            s.end_ms = rounded(end + settings.lead_out);
            s.end_reason = TimingReason::LeadOut;
        }
    }

    Some(s)
}

pub fn accept_timing(
    session: &mut DocumentSession,
    suggestion: &TimingSuggestion,
) -> Result<(), CommandRefusal> {
    if suggestion.end_ms < suggestion.start_ms {
        return Err(CommandRefusal::Invalid);
    }
    commit_pending(session);
    let mut times = BTreeMap::new();
    times.insert(
        suggestion.line,
        Retime {
            start_ms: Some(suggestion.start_ms),
            end_ms: Some(suggestion.end_ms),
        },
    );
    if let Some(linked) = suggestion.linked {
        times.entry(linked).or_insert_with(Retime::default).end_ms = Some(suggestion.start_ms);
    }
    retime(session, b"Timing assistant", &times)?;
    Ok(())
}

pub fn selected_lines_span(session: &DocumentSession) -> Option<TimeSpanMs> {
    let selected = &session.selection().selected;
    let mut span: Option<TimeSpanMs> = None;
    for l in session.document().lines() {
        if !selected.contains(&l.id) {
            continue;
        }
        let start = ms_of(l.start.value);
        let end = ms_of(l.end.value);
        span = Some(match span {
            Some(cur) => TimeSpanMs {
                start_ms: cur.start_ms.min(start),
                end_ms: cur.end_ms.max(end),
            },
            None => TimeSpanMs {
                start_ms: start,
                end_ms: end,
            },
        });
    }
    span.filter(|s| s.end_ms > s.start_ms)
}
