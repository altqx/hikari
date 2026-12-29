use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{
    DocumentTime, FrameRate, Line, LineId, Rounding, SharedLine, SubtitleFormat, TimeField, mul_div,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const CENTISECOND_MARGIN: i32 = 5;
const US_PER_MS: i64 = 1_000;

fn saturate_i32(v: f64) -> i32 {
    if v >= f64::from(i32::MAX) {
        i32::MAX
    } else if v <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

/// Frame starts in whole milliseconds matching Aegisub/HikariSub legacy rounding.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyTimebase {
    timecodes: Vec<i32>,
    fps: f32,
}

impl LegacyTimebase {
    pub fn new(timecodes_ms: Vec<i32>, fps: f64) -> Self {
        Self {
            timecodes: timecodes_ms,
            fps: fps as f32,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.timecodes.is_empty() && self.fps <= 0.0
    }

    pub fn is_exact(&self) -> bool {
        !self.timecodes.is_empty()
    }

    pub fn frame_count(&self) -> i32 {
        self.timecodes.len() as i32
    }

    pub fn frame_duration(&self) -> f32 {
        if self.fps > 0.0 {
            1000.0 / self.fps
        } else {
            0.0
        }
    }

    pub fn ms_at(&self, frame: i32) -> i32 {
        if frame < 0 || self.is_empty() {
            return 0;
        }
        if self.timecodes.is_empty() {
            return saturate_i32(f64::from(frame) * f64::from(self.frame_duration()));
        }
        let last = self.timecodes.len() as i32 - 1;
        if frame <= last {
            return self.timecodes[frame as usize];
        }
        saturate_i32(
            f64::from(self.timecodes[last as usize])
                + f64::from(frame - last) * f64::from(self.frame_duration()),
        )
    }

    pub fn frame_at(&self, ms: i32) -> i32 {
        if ms <= 0 || self.is_empty() {
            return 0;
        }
        let estimate = if !self.timecodes.is_empty() {
            let idx = self.timecodes.partition_point(|&t| t < ms);
            if idx < self.timecodes.len() {
                return idx as i32;
            }
            let last = self.timecodes.len() as i32 - 1;
            f64::from(last)
                + (f64::from(ms - self.timecodes[last as usize]) / f64::from(self.frame_duration()))
                    .ceil()
        } else {
            (f64::from(ms) / f64::from(self.frame_duration())).ceil()
        };
        let mut frame = saturate_i32(estimate);
        while frame < i32::MAX && self.ms_at(frame) < ms {
            frame += 1;
        }
        while frame > 0 && self.ms_at(frame - 1) >= ms {
            frame -= 1;
        }
        frame
    }

    pub fn frame_shown_at(&self, ms: i32) -> i32 {
        if ms < 0 {
            return 0;
        }
        let next = if ms < i32::MAX { ms + 1 } else { ms };
        (self.frame_at(next) - 1).max(0)
    }

    pub fn clamp_frame(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        if !self.timecodes.is_empty() && frame >= self.timecodes.len() as i32 {
            return self.timecodes.len() as i32 - 1;
        }
        frame
    }

    pub fn start_time_for(&self, frame: i32) -> i32 {
        if frame <= 0 {
            return 0;
        }
        let frame_time = self.ms_at(frame);
        let prev_time = self.ms_at(frame - 1);
        (prev_time + (frame_time - prev_time) / 2 + CENTISECOND_MARGIN).min(frame_time)
    }

    pub fn end_time_for(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        let frame_time = self.ms_at(frame);
        let next_time = self.ms_at(frame + 1);
        (frame_time + (next_time - frame_time) / 2 + CENTISECOND_MARGIN).min(next_time)
    }
}

pub fn zero_it(ms: i32) -> i32 {
    (ms / 10) * 10
}

fn ms_of(t: DocumentTime) -> i32 {
    (t.microseconds() / US_PER_MS) as i32
}

pub fn legacy_frame_time(timebase: &LegacyTimebase, tell_ms: i32, start: bool) -> i32 {
    let frame = timebase.frame_shown_at(tell_ms);
    if start {
        timebase.start_time_for(frame)
    } else {
        timebase.end_time_for(frame)
    }
}

pub fn legacy_insert_time_from_video(
    timebase: &LegacyTimebase,
    tell_ms: i32,
    start: bool,
    offset_ms: i32,
) -> i32 {
    zero_it(legacy_frame_time(timebase, tell_ms, start) + offset_ms)
}

#[derive(Clone, Copy, Debug, Default)]
struct Retime {
    start_ms: Option<i32>,
    end_ms: Option<i32>,
}

fn microdvd_rate(doc: &SubtitleDocument) -> Option<FrameRate> {
    doc.parts()
        .frame_rate
        .filter(|rate| doc.parts().format == SubtitleFormat::MicroDvd && rate.numerator > 0)
}

fn set_time_field(
    field: &mut TimeField,
    frame: &mut Option<i64>,
    ms: i32,
    microdvd: Option<FrameRate>,
) {
    let clamped = i64::from(ms.max(0));
    field.value = DocumentTime::from_microseconds(clamped * US_PER_MS);
    if let Some(rate) = microdvd
        && let Ok(at) = mul_div(
            clamped,
            rate.numerator,
            rate.denominator,
            1000,
            Rounding::Ceil,
        )
    {
        *frame = Some(at);
    }
}

fn retime_lines(
    session: &mut DocumentSession,
    name: &str,
    times: BTreeMap<LineId, Retime>,
) -> Result<(), CommandRefusal> {
    let touches: BTreeSet<LineId> = times.keys().copied().collect();
    let rate = microdvd_rate(session.document());
    let selection = session.selection().clone();
    let rev = session.revision();
    let mut any_changed = false;
    let res = session.run(Command::new(name.as_bytes(), rev, touches, true, |doc| {
        let mut changed = false;
        for (&id, &t) in &times {
            let Some(existing) = doc.line(id) else {
                return false;
            };
            let mut updated: Line = (**existing).clone();
            let before = (
                updated.start.value,
                updated.end.value,
                updated.start_frame(),
                updated.end_frame(),
            );
            if let Some(s) = t.start_ms {
                let mut frame = updated.start_frame();
                set_time_field(&mut updated.start, &mut frame, s, rate);
                updated.set_start_frame(frame);
            }
            if let Some(e) = t.end_ms {
                let mut frame = updated.end_frame();
                set_time_field(&mut updated.end, &mut frame, e, rate);
                updated.set_end_frame(frame);
            }
            if before
                != (
                    updated.start.value,
                    updated.end.value,
                    updated.start_frame(),
                    updated.end_frame(),
                )
            {
                changed = true;
                doc.replace_line(Arc::new(updated).into());
            }
        }
        any_changed = changed;
        changed
    }));
    if !any_changed && matches!(res, Err(CommandRefusal::Invalid)) {
        return Ok(());
    }
    res?;
    session.set_selection(selection);
    Ok(())
}

pub fn set_times_from_video(
    session: &mut DocumentSession,
    end: bool,
    ms: i32,
) -> Result<(), CommandRefusal> {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let selected = session.selection().selected.clone();
    let mut times: BTreeMap<LineId, Retime> = BTreeMap::new();
    for l in &lines {
        if !selected.contains(&l.id) {
            continue;
        }
        let t = times.entry(l.id).or_default();
        if !end {
            t.start_ms = Some(ms);
            if ms_of(l.end.value) < ms {
                t.end_ms = Some(ms);
            }
        } else {
            t.end_ms = Some(ms);
            if ms_of(l.start.value) > ms {
                t.start_ms = Some(ms);
            }
        }
    }
    if times.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    for (i, l) in lines.iter().enumerate() {
        if !selected.contains(&l.id) {
            continue;
        }
        if !end && i > 0 {
            let before = &lines[i - 1];
            if !selected.contains(&before.id) && before.end.value == l.start.value {
                let t = times.entry(before.id).or_default();
                t.end_ms = Some(ms);
                if ms_of(before.start.value) > ms {
                    t.start_ms = Some(ms);
                }
            }
        } else if end && i + 1 < lines.len() {
            let after = &lines[i + 1];
            if !selected.contains(&after.id) && after.start.value == l.end.value {
                let t = times.entry(after.id).or_default();
                t.start_ms = Some(ms);
                if ms_of(after.end.value) < ms {
                    t.end_ms = Some(ms);
                }
            }
        }
    }
    retime_lines(
        session,
        if end {
            "Setting end time"
        } else {
            "Setting start time"
        },
        times,
    )
}

pub fn join_previous_to_audio_selection(
    session: &mut DocumentSession,
    start_ms: i32,
    end_ms: i32,
) -> Result<(), CommandRefusal> {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
    let active = session.selection().active.ok_or(CommandRefusal::Invalid)?;
    if end_ms < start_ms {
        return Err(CommandRefusal::Invalid);
    }
    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let pos = lines
        .iter()
        .position(|l| l.id == active)
        .ok_or(CommandRefusal::Invalid)?;
    let mut times = BTreeMap::new();
    times.insert(
        active,
        Retime {
            start_ms: Some(start_ms),
            end_ms: Some(end_ms),
        },
    );
    if pos > 0 {
        let before = &lines[pos - 1];
        let t = times.entry(before.id).or_default();
        t.end_ms = Some(start_ms);
        if ms_of(before.start.value) > start_ms {
            t.start_ms = Some(start_ms);
        }
    }
    retime_lines(session, "Joining with previous", times)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameShift {
    pub video_frame: i32,
    pub by_end: bool,
    pub following: bool,
}

pub fn shift_frames_to_video(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    shift: FrameShift,
) -> Result<(), CommandRefusal> {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
    let active = session.selection().active.ok_or(CommandRefusal::Invalid)?;
    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let active_line = lines
        .iter()
        .find(|l| l.id == active)
        .ok_or(CommandRefusal::Invalid)?;
    let frame_of = |t: DocumentTime| timebase.frame_at(ms_of(t));
    let delta = if shift.by_end {
        shift.video_frame + 1 - frame_of(active_line.end.value)
    } else {
        shift.video_frame - frame_of(active_line.start.value)
    };
    let shifted = |t: DocumentTime| zero_it(timebase.start_time_for(frame_of(t) + delta));
    let active_start = active_line.start.value;
    let selected = session.selection().selected.clone();
    let mut times = BTreeMap::new();
    for l in &lines {
        let moves = if shift.following {
            l.start.value >= active_start
        } else {
            selected.contains(&l.id)
        };
        if moves || l.id == active {
            times.insert(
                l.id,
                Retime {
                    start_ms: Some(shifted(l.start.value)),
                    end_ms: Some(shifted(l.end.value)),
                },
            );
        }
    }
    retime_lines(session, "Shifting times by frames", times)
}

pub fn line_at_video_time(
    document: &SubtitleDocument,
    shown: impl Fn(LineId) -> bool,
    tell_ms: i32,
    duration_ms: i32,
) -> Option<LineId> {
    let lines: Vec<&SharedLine> = document.lines().collect();
    let first_shown = lines.iter().position(|l| shown(l.id))?;
    let mut prev_time = 0i32;
    let mut dur_time = duration_ms;
    let mut idr = first_shown;
    let mut ip = first_shown;
    for (i, dial) in lines.iter().enumerate() {
        if !shown(dial.id) {
            continue;
        }
        if !dial.comment && (!dial.text.is_empty() || !dial.translation().is_empty()) {
            let start = ms_of(dial.start.value);
            let end = ms_of(dial.end.value);
            if tell_ms >= start && tell_ms <= end {
                return Some(dial.id);
            }
            if start > prev_time && start < tell_ms {
                prev_time = start;
                ip = i;
            }
            if start < dur_time && start > tell_ms {
                dur_time = start;
                idr = i;
            }
        }
    }
    if (tell_ms - prev_time) > (dur_time - tell_ms) {
        Some(lines[idr].id)
    } else {
        Some(lines[ip].id)
    }
}

pub fn lines_shown_on_video(
    document: &SubtitleDocument,
    shown: impl Fn(LineId) -> bool,
    active: Option<&Line>,
    tell_ms: i32,
) -> Vec<LineId> {
    let mut found = Vec::new();
    for line in document.lines() {
        if !shown(line.id) || line.unparsed || line.comment {
            continue;
        }
        let dial: &Line = match active {
            Some(a) if a.id == line.id => a,
            _ => line,
        };
        if tell_ms >= ms_of(dial.start.value) - 5 && tell_ms < ms_of(dial.end.value) - 5 {
            found.push(dial.id);
        }
    }
    found
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioLineSpan {
    pub start_ms: i32,
    pub end_ms: i32,
    pub visible: bool,
}

pub fn legacy_key_from_position(lines: &[AudioLineSpan], active: i32, step: i32) -> i32 {
    let count = lines.len() as i32;
    let mut pos = active + step;
    while pos >= 0 && pos < count {
        if lines[pos as usize].visible {
            return pos;
        }
        pos += step;
    }
    active.clamp(0, count.saturating_sub(1))
}

#[derive(Clone, Copy, Debug)]
pub struct KeyframeSnapContext<'a> {
    pub keyframes_ms: &'a [i32],
    pub keyframe_snap_ms: &'a [i32],
    pub lines: &'a [AudioLineSpan],
    pub active: i32,
    pub inactive_lines_mode: i32,
}

pub fn legacy_keyframe_snap(
    context: &KeyframeSnapContext<'_>,
    start_ms: i32,
    end_ms: i32,
    snap_start: bool,
) -> Option<i32> {
    let time = if snap_start { start_ms } else { end_ms };
    let time2 = if snap_start { end_ms } else { start_ms };
    let mut snaptime = time;
    let mut last_diff = i32::MAX;
    for (k, &key_ms) in context.keyframes_ms.iter().enumerate() {
        if key_ms >= time - 5000 && key_ms < time + 5000 {
            let raw = context.keyframe_snap_ms.get(k).copied().unwrap_or(key_ms);
            let frame_time = zero_it(raw);
            let diff = (time - frame_time).abs();
            if diff < last_diff && diff > 0 {
                if (snap_start && frame_time >= time2) || (!snap_start && frame_time <= time2) {
                    continue;
                }
                snaptime = frame_time;
                last_diff = diff;
            }
        }
    }
    let count = context.lines.len() as i32;
    if context.inactive_lines_mode > 0 {
        let (shade_from, shade_to) = if context.inactive_lines_mode == 1 {
            (
                legacy_key_from_position(context.lines, context.active, -1),
                legacy_key_from_position(context.lines, context.active, 1),
            )
        } else {
            (0, count)
        };
        let last = if context.inactive_lines_mode == 1 {
            shade_to
        } else {
            shade_to - 1
        };
        let blocked = |target: i32| {
            if snap_start {
                target >= time2
            } else {
                target <= time2
            }
        };
        let mut j = shade_from.max(0);
        while j <= last && j < count {
            let shade = context.lines[j as usize];
            if shade.visible && j != context.active {
                let start_diff = (time - shade.start_ms).abs();
                if start_diff < last_diff && start_diff > 0 && !blocked(shade.start_ms) {
                    snaptime = shade.start_ms;
                    last_diff = start_diff;
                }
                let end_diff = (time - shade.end_ms).abs();
                if end_diff < last_diff && end_diff > 0 && !blocked(shade.end_ms) {
                    snaptime = shade.end_ms;
                    last_diff = end_diff;
                }
            }
            j += 1;
        }
    }
    if time != snaptime && (time - snaptime).abs() < 5000 {
        let out_of_bounds = if snap_start {
            snaptime >= time2
        } else {
            snaptime <= time2
        };
        if !out_of_bounds {
            return Some(snaptime);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeekAfter {
    DoubleClick = 0,
    EveryLineChange = 1,
    ClickOrEditWhenPaused = 2,
    ClickOrEdit = 3,
    EditWhenPaused = 4,
    Edit = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PlayAfter {
    Nothing = 0,
    AudioToEnd = 1,
    VideoToEnd = 2,
    VideoToNextStart = 3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoState {
    None,
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FollowedLine {
    pub start_ms: i32,
    pub end_ms: i32,
    pub next_start_ms: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridPress {
    pub double_click: bool,
    pub row_changed: bool,
    pub change_active: bool,
    pub ctrl: bool,
    pub end_column: bool,
    pub tm_player: bool,
    pub audio_box: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoFollow {
    pub play_then_pause: bool,
    pub pause: bool,
    pub seek_ms: Option<i32>,
    pub seek_start: bool,
    pub seek_while_playing: bool,
    pub play_audio: bool,
    pub play_video: Option<(i32, i32)>,
    pub audio_update: Option<bool>,
}

impl Default for VideoFollow {
    fn default() -> Self {
        Self {
            play_then_pause: false,
            pause: false,
            seek_ms: None,
            seek_start: true,
            seek_while_playing: false,
            play_audio: false,
            play_video: None,
            audio_update: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn follow_shown_line(
    seek: SeekAfter,
    play: PlayAfter,
    state: VideoState,
    row_changed: bool,
    no_change_line: bool,
    auto_play: bool,
    audio_box: bool,
    line: FollowedLine,
) -> VideoFollow {
    let mut follow = VideoFollow::default();
    if seek == SeekAfter::EveryLineChange
        && play < PlayAfter::VideoToEnd
        && !no_change_line
        && row_changed
        && state != VideoState::None
    {
        follow.pause = state == VideoState::Playing;
        follow.seek_ms = Some(line.start_ms);
    }
    if play > PlayAfter::Nothing && auto_play {
        if play == PlayAfter::AudioToEnd {
            follow.play_audio = audio_box;
        } else if state != VideoState::None {
            let playend = if line.next_start_ms > line.end_ms && play > PlayAfter::VideoToEnd {
                line.next_start_ms
            } else {
                line.end_ms
            };
            follow.play_video = Some((line.start_ms, playend));
        }
    }
    follow
}

pub fn follow_grid_press(
    seek: SeekAfter,
    play: PlayAfter,
    state: VideoState,
    press: GridPress,
    line: FollowedLine,
) -> VideoFollow {
    let mut follow = VideoFollow::default();
    let choice = seek as i32;
    let seeks = press.double_click
        || (press.row_changed
            && (press.change_active || !press.ctrl)
            && choice > 0
            && choice < 4
            && play < PlayAfter::VideoToEnd);
    if !seeks || state == VideoState::None {
        return follow;
    }
    if state == VideoState::Stopped {
        follow.play_then_pause = true;
    } else if state == VideoState::Playing && choice != 0 {
        follow.pause = true;
    }
    let get_end = press.end_column && !press.tm_player;
    let mut vczas = if get_end { line.end_ms } else { line.start_ms };
    if press.double_click && press.ctrl {
        vczas -= 1000;
    }
    follow.seek_ms = Some(vczas.max(0));
    follow.seek_start = !get_end;
    follow.seek_while_playing = state == VideoState::Playing && !follow.pause;
    if press.audio_box {
        follow.audio_update = Some(get_end);
    }
    follow
}

pub fn follow_edit(
    seek: SeekAfter,
    state: VideoState,
    visual_tool: bool,
    line: FollowedLine,
) -> VideoFollow {
    let mut follow = VideoFollow::default();
    if visual_tool || seek <= SeekAfter::EveryLineChange {
        return follow;
    }
    let playing_seeks = matches!(seek, SeekAfter::ClickOrEdit | SeekAfter::Edit);
    if state == VideoState::Paused || (state == VideoState::Playing && playing_seeks) {
        follow.seek_ms = Some(line.start_ms);
        follow.seek_while_playing = state == VideoState::Playing;
    }
    follow
}
