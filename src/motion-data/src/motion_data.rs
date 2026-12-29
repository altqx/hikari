use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hikari_ass::{extradata_value, with_extradata, without_extradata};
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{
    DocumentTime, Line, LineId, LineVisibility, SharedLine, SubtitleFormat, decode_styles,
};

use crate::Track as MotionTrack;
use crate::motion_fit::{ExtendAt, FitConfidence, PolynomialFit, extend_values};
use crate::motion_tags::{
    self, FrameTime, LinearSpan, Move, Props, Setup, parse_strict_number, parse_text, props_of,
};

const TIMECODES_DENOMINATOR: i64 = 1_000_000;
const AMO_KEY: &[u8] = b"a-mo";
const MAX_FPS: f64 = 1000.0;
const MAX_FRAME_OUTPUTS: i64 = 100_000;

/// Frame-to-millisecond timing table matching Aegisub's VFR/CFR frame-time arithmetic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameTimes {
    starts: Vec<i64>,
    numerator: i64,
    last: i64,
}

impl FrameTimes {
    /// Everything that a frame's time is worked out from, as the Lua helper reads it: the rate and the end of the last
    /// frame in billionths, then the frame starts.
    pub fn as_numbers(&self) -> impl Iterator<Item = i64> + '_ {
        const SCALE: i64 = 1_000_000_000 / TIMECODES_DENOMINATOR;
        let ends = [self.numerator, self.last].map(|number| number.saturating_mul(SCALE));
        ends.into_iter().chain(self.starts.iter().copied())
    }

    pub fn from_frame_starts(mut starts_ms: Vec<i64>) -> Option<Self> {
        if starts_ms.len() < 2
            || !starts_ms.windows(2).all(|w| w[0] <= w[1])
            || starts_ms.last()? <= starts_ms.first()?
        {
            return None;
        }
        let first = starts_ms[0];
        for start in &mut starts_ms {
            *start -= first;
        }
        let frames = (starts_ms.len() - 1) as i64;
        let back = *starts_ms.last()?;
        let last = frames
            .checked_mul(TIMECODES_DENOMINATOR)?
            .checked_mul(1000)?;
        let numerator = last / back;
        if numerator <= 0 {
            return None;
        }
        Some(Self {
            starts: starts_ms,
            numerator,
            last,
        })
    }

    /// A constant rate from time 0.
    pub fn from_fps(fps: f64) -> Option<Self> {
        let numerator = (fps * TIMECODES_DENOMINATOR as f64).round();
        (numerator >= 1.0 && fps <= MAX_FPS).then(|| Self {
            starts: vec![0],
            numerator: numerator as i64,
            last: 0,
        })
    }

    pub fn fps(&self) -> f64 {
        self.numerator as f64 / TIMECODES_DENOMINATOR as f64
    }

    pub fn frame_at(&self, ms: i64) -> i64 {
        if ms < 0 {
            return (ms.saturating_mul(self.numerator) / TIMECODES_DENOMINATOR - 999) / 1000;
        }
        let last_start = *self.starts.last().unwrap_or(&0);
        if ms > last_start {
            return ((ms + 1).saturating_mul(self.numerator) - self.last - self.numerator / 2
                + (1000 * TIMECODES_DENOMINATOR - 1))
                / (1000 * TIMECODES_DENOMINATOR)
                + self.starts.len() as i64
                - 2;
        }
        let upper = self.starts.partition_point(|&start| start <= ms);
        upper as i64 - 1
    }

    pub fn start_of(&self, frame: i64) -> i64 {
        if frame < 0 {
            return frame.saturating_mul(TIMECODES_DENOMINATOR * 1000) / self.numerator;
        }
        let size = self.starts.len() as i64;
        if frame >= size {
            return ((frame - size + 1).saturating_mul(1000 * TIMECODES_DENOMINATOR)
                + self.last
                + self.numerator / 2)
                / self.numerator;
        }
        self.starts[frame as usize]
    }

    pub fn frame_from_ms(&self, ms: i64) -> i64 {
        let reach = (i64::MAX / self.numerator).saturating_sub(2);
        self.frame_at(ms.clamp(-reach, reach) - 1) + 1
    }

    pub fn ms_from_frame(&self, frame: i64) -> i64 {
        let reach = (i64::MAX - self.last - self.numerator) / (1000 * TIMECODES_DENOMINATOR) - 1;
        let frame = frame.clamp(-reach, self.starts.len() as i64 + reach - 1);
        let prev = self.start_of(frame - 1);
        let cur = self.start_of(frame);
        prev + (cur - prev + 1) / 2
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionFollow {
    pub relative_frame: i32,
    pub x: bool,
    pub y: bool,
    pub scale: bool,
    pub rotation: bool,
    pub rect_clips: bool,
    pub vector_clips: bool,
    pub rect_to_vector: bool,
}

impl Default for MotionFollow {
    fn default() -> Self {
        Self {
            relative_frame: 1,
            x: true,
            y: true,
            scale: true,
            rotation: false,
            rect_clips: true,
            vector_clips: true,
            rect_to_vector: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MotionOptions {
    pub main: MotionFollow,
    pub absolute: bool,
    pub origin: bool,
    pub border: bool,
    pub shadow: bool,
    pub blur: bool,
    pub blur_scale: f64,
    pub clips_only: bool,
    pub bake_transforms: bool,
    pub linear: bool,
    pub clip_track: Option<MotionTrack>,
    pub clip: MotionFollow,
}

impl Default for MotionOptions {
    fn default() -> Self {
        Self {
            main: MotionFollow::default(),
            absolute: false,
            origin: false,
            border: true,
            shadow: true,
            blur: true,
            blur_scale: 1.0,
            clips_only: false,
            bake_transforms: true,
            linear: false,
            clip_track: None,
            clip: MotionFollow::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionProblem {
    NoLines,
    Length,
    NotTracked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MotionCheck {
    pub problem: Option<MotionProblem>,
    pub first_frame: i64,
    pub frames: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeriveProblem {
    TooFewLines,
    NotFrameByFrame,
    NoPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeriveFailure {
    pub problem: DeriveProblem,
    pub row: i32,
}

/// One polynomial fit per series: x, y, scale_x, scale_y, rotation.
pub type SeriesFits = [PolynomialFit; 5];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtendedTrack {
    pub track: MotionTrack,
    pub before: Option<SeriesFits>,
    pub after: Option<SeriesFits>,
}

impl ExtendedTrack {
    pub fn confidence(&self) -> FitConfidence {
        let b = self
            .before
            .as_ref()
            .map_or(FitConfidence::Good, worst_confidence);
        let a = self
            .after
            .as_ref()
            .map_or(FitConfidence::Good, worst_confidence);
        b.max(a)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendProblem {
    TooFewLines,
    NotFrameByFrame,
    Animated,
    NoPosition,
    BeforeVideo,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtendFailure {
    pub problem: ExtendProblem,
    pub row: i32,
}

pub type LineVisible<'a> = Option<&'a dyn Fn(LineId) -> bool>;

#[derive(Clone, Copy, Default)]
struct Resolution {
    width: i32,
    height: i32,
}

fn atoi_prefix(bytes: &[u8]) -> i32 {
    let text = String::from_utf8_lossy(bytes);
    let raw = text.trim_start().as_bytes();
    if raw.is_empty() {
        return 0;
    }
    let (neg, start) = match raw[0] {
        b'-' => (true, 1),
        b'+' => (false, 1),
        _ => (false, 0),
    };
    let mut acc: i64 = 0;
    for &b in &raw[start..] {
        if !b.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if neg {
        (-acc).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    } else {
        acc.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

fn written_script_resolution(doc: &SubtitleDocument) -> Resolution {
    Resolution {
        width: doc.script_info(b"PlayResX").map_or(0, atoi_prefix),
        height: doc.script_info(b"PlayResY").map_or(0, atoi_prefix),
    }
}

fn script_resolution(doc: &SubtitleDocument) -> Resolution {
    let written = written_script_resolution(doc);
    let (mut x, mut y) = (written.width, written.height);
    if x < 1 && y < 1 {
        return Resolution {
            width: 384,
            height: 288,
        };
    }
    if x < 1 {
        x = if y == 1024 {
            1280
        } else {
            ((i64::from(y) * 4 / 3) as i32).max(1)
        };
    } else if y < 1 {
        y = if x == 1280 {
            1024
        } else {
            ((i64::from(x) * 3 / 4) as i32).max(1)
        };
    }
    Resolution {
        width: x,
        height: y,
    }
}

fn stamp_script_resolution(doc: &mut SubtitleDocument, res: Resolution) {
    let written = written_script_resolution(doc);
    if doc.parts().format != SubtitleFormat::Ass
        || res.width < 1
        || res.height < 1
        || (written.width >= 1 && written.height >= 1)
    {
        return;
    }
    let _ = doc.set_script_info(b"PlayResX", res.width.to_string().into_bytes());
    let _ = doc.set_script_info(b"PlayResY", res.height.to_string().into_bytes());
}

fn ms_of(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

fn time_of(ms: i64) -> DocumentTime {
    DocumentTime::from_microseconds(ms.saturating_mul(1000))
}

fn floor_ten(ms: i64) -> i64 {
    (ms.max(0) as f64 / 10.0).floor() as i64 * 10
}

fn midpoint(a: i64, b: i64) -> i64 {
    (0.5 * (a.saturating_add(b)) as f64).floor() as i64
}

fn tracked_lines<'a>(
    session: &'a DocumentSession,
    visible: LineVisible<'_>,
) -> Vec<&'a SharedLine> {
    session
        .document()
        .lines()
        .filter(|l| {
            session.selection().selected.contains(&l.id)
                && !l.comment
                && l.visibility != LineVisibility::Hidden
                && visible.is_none_or(|f| f(l.id))
        })
        .collect()
}

fn new_uuid() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut s = nanos
        ^ SEQ
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next_u64 = || -> u64 {
        s ^= s >> 12;
        s ^= s << 25;
        s ^= s >> 27;
        s.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let mut bytes = [0u8; 16];
    let a = next_u64().to_le_bytes();
    let b = next_u64().to_le_bytes();
    bytes[..8].copy_from_slice(&a);
    bytes[8..].copy_from_slice(&b);
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

struct Signature {
    original_text: String,
    uuid: String,
}

fn signature_of(line: &Line) -> Option<Signature> {
    let raw = extradata_value(line.extra(), AMO_KEY)?;
    let parsed: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let obj = parsed.as_object()?;
    let original_text = obj.get("originalText")?.as_str()?.to_owned();
    let uuid = obj.get("uuid")?.as_str()?.to_owned();
    Some(Signature {
        original_text,
        uuid,
    })
}

fn styles_of(doc: &SubtitleDocument) -> BTreeMap<String, Props> {
    let mut out = BTreeMap::new();
    for s in decode_styles(doc) {
        let name = String::from_utf8_lossy(&s.name).into_owned();
        out.insert(name, props_of(&s));
    }
    out
}

fn follows_rects(f: &MotionFollow) -> bool {
    f.rect_clips || f.rect_to_vector
}

fn follows_vectors(f: &MotionFollow) -> bool {
    f.vector_clips || f.rect_to_vector
}

/// Checks whether the selected lines match `data_frames` and returns their frame span.
pub fn check_motion(
    session: &DocumentSession,
    times: &FrameTimes,
    data_frames: i32,
    visible: LineVisible<'_>,
) -> MotionCheck {
    let lines = tracked_lines(session, visible);
    if lines.is_empty() {
        return MotionCheck {
            problem: Some(MotionProblem::NoLines),
            ..MotionCheck::default()
        };
    }
    let mut first = 0i64;
    let mut end = 0i64;
    for (i, line) in lines.iter().enumerate() {
        let a = times.frame_from_ms(ms_of(line.start.value));
        let b = times.frame_from_ms(ms_of(line.end.value));
        if i == 0 {
            first = a;
            end = b;
        } else {
            first = first.min(a);
            end = end.max(b);
        }
    }
    let frames = (end - first).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let problem = (frames != data_frames).then_some(MotionProblem::Length);
    MotionCheck {
        problem,
        first_frame: first,
        frames,
    }
}

fn tracked_outputs(
    doc: &SubtitleDocument,
    lines: &[&Line],
    first_frame: i64,
    times: &FrameTimes,
    track: &MotionTrack,
    options: &MotionOptions,
    new_set: &dyn Fn() -> String,
) -> Vec<Line> {
    outputs_in(
        doc,
        lines,
        first_frame,
        times,
        track,
        options,
        None,
        new_set,
    )
}

/// `only` leaves out the Lines of every other frame of the video.
#[allow(clippy::too_many_arguments)]
fn outputs_in(
    doc: &SubtitleDocument,
    lines: &[&Line],
    first_frame: i64,
    times: &FrameTimes,
    track: &MotionTrack,
    options: &MotionOptions,
    only: Option<i64>,
    new_set: &dyn Fn() -> String,
) -> Vec<Line> {
    let res = script_resolution(doc);
    let res_x = f64::from(res.width);
    let res_y = f64::from(res.height);

    let mut effective_options = options.clone();
    if !options.main.scale {
        effective_options.border = false;
        effective_options.shadow = false;
        effective_options.blur = false;
    }
    let main = motion_tags::resolve_track(track, &options.main, res_x, res_y);
    let clip = options
        .clip_track
        .as_ref()
        .map(|ct| motion_tags::resolve_track(ct, &options.clip, res_x, res_y));
    let rect = match clip.as_ref() {
        Some(c) if follows_rects(&options.clip) => Some(c),
        _ if follows_rects(&options.main) => Some(&main),
        _ => None,
    };
    let vector = match clip.as_ref() {
        Some(c) if follows_vectors(&options.clip) => Some(c),
        _ if follows_vectors(&options.main) => Some(&main),
        _ => None,
    };
    let setup = Setup {
        main: &main,
        rect,
        vector,
        options: effective_options,
        res_x,
        res_y,
        styles: styles_of(doc),
    };

    let ms = |frame: i64| times.ms_from_frame(frame);
    let mut outputs: Vec<Line> = Vec::new();
    for &line in lines {
        let text = String::from_utf8_lossy(&line.text).into_owned();
        let start = ms_of(line.start.value);
        let end = ms_of(line.end.value);
        let style_name = String::from_utf8_lossy(&line.style);
        let props = setup
            .styles
            .get(style_name.as_ref())
            .cloned()
            .unwrap_or_default();
        let prepared = motion_tags::prepare_line(
            &text,
            end - start,
            &props,
            &setup,
            line.margin_left.value as i32,
            line.margin_right.value as i32,
            line.margin_vertical.value as i32,
        );
        let mut base = line.clone();
        if signature_of(line).is_none() {
            let payload = serde_json::json!({
                "originalText": text,
                "uuid": new_set(),
            })
            .to_string();
            let next_extra = with_extradata(base.extra(), AMO_KEY, payload.as_bytes());
            base.set_extra(next_extra);
        }
        let line_first = times.frame_from_ms(start);
        let line_end = times.frame_from_ms(end);
        let rel_start = line_first - first_frame + 1;
        let rel_end = line_end - first_frame;
        if prepared.linear(&setup) {
            let span = LinearSpan {
                first: (rel_start.max(1) - 1) as usize,
                last: (rel_end.max(1) - 1) as usize,
                begin: midpoint(ms(line_first), ms(line_first + 1)) - start,
                end: midpoint(ms(line_end - 1), ms(line_end)) - start,
            };
            let mut out = base;
            out.text =
                motion_tags::finish_linear(&motion_tags::linear_text(&prepared, &setup, &span))
                    .into_bytes();
            outputs.push(out);
            continue;
        }
        let first_start = floor_ten(ms(first_frame + rel_start - 1));
        let capped_end = rel_end.min(rel_start.saturating_add(MAX_FRAME_OUTPUTS));
        let (from, to) = only.map_or((rel_start, capped_end), |only| {
            let frame = (only - first_frame + 1).min(capped_end).max(rel_start);
            (frame, frame.min(capped_end))
        });
        for frame in from..=to {
            let new_start = floor_ten(ms(first_frame + frame - 1));
            let new_end = floor_ten(ms(first_frame + frame));
            let at = times.frame_from_ms(new_start);
            let time = FrameTime {
                index: (frame - 1).max(0) as usize,
                delta: new_start - first_start,
                evaluate: midpoint(ms(at), ms(at + 1)) - new_start,
            };
            let body = motion_tags::frame_text(&prepared, &setup, &time);
            let mut out = base.clone();
            out.text =
                motion_tags::finish_frame(&body, (new_start - start) as f64 * 0.1).into_bytes();
            out.start.value = time_of(new_start);
            out.end.value = time_of(new_end);
            outputs.push(out);
        }
    }

    let mut merged: Vec<Line> = Vec::with_capacity(outputs.len());
    for out in outputs {
        if let Some(last) = merged.last_mut()
            && last.text == out.text
            && last.style == out.style
            && (last.start.value == out.end.value || last.end.value == out.start.value)
        {
            last.start.value = last.start.value.min(out.start.value);
            last.end.value = last.end.value.max(out.end.value);
            continue;
        }
        merged.push(out);
    }
    merged
}

fn replace_lines(
    session: &mut DocumentSession,
    name: &str,
    line_ids: &[LineId],
    outputs: &[Line],
) -> Result<(), CommandRefusal> {
    let Some(&anchor) = line_ids.first() else {
        return Err(CommandRefusal::Invalid);
    };
    let touched: BTreeSet<LineId> = line_ids.iter().copied().collect();
    let mut selection = Selection::default();
    let res = script_resolution(session.document());
    let revision = session.revision();
    let ran = session.run(Command::new(
        name.as_bytes().to_vec(),
        revision,
        touched.clone(),
        false,
        |doc| {
            stamp_script_resolution(doc, res);
            selection = Selection::default();
            for out in outputs {
                let Some(id) = doc.insert_line_before(anchor, &SharedLine::new(out.clone())) else {
                    return false;
                };
                selection.selected.insert(id);
                if selection.active.is_none() {
                    selection.active = Some(id);
                }
            }
            for &id in &touched {
                if !doc.remove_line(id) {
                    return false;
                }
            }
            true
        },
    ));
    ran?;
    session.set_selection(selection);
    Ok(())
}

/// The Lines [`apply_motion`] puts in the place of `line`, one of the Lines of `doc` that `track` was made for.
///
/// `track` starts at the video's frame `first_frame`. `set` names the outputs as Aegisub-Motion's uuid does. `None` when
/// `track` doesn't cover the Line's frames.
pub fn follow_track(
    doc: &SubtitleDocument,
    line: &Line,
    first_frame: i64,
    times: &FrameTimes,
    track: &MotionTrack,
    options: &MotionOptions,
    set: &str,
) -> Option<Vec<Line>> {
    let set = || set.to_owned();
    covers(line, first_frame, times, track)
        .then(|| tracked_outputs(doc, &[line], first_frame, times, track, options, &set))
}

fn covers(line: &Line, first_frame: i64, times: &FrameTimes, track: &MotionTrack) -> bool {
    let start = times.frame_from_ms(ms_of(line.start.value));
    let end = times.frame_from_ms(ms_of(line.end.value));
    start >= first_frame && end <= first_frame + i64::from(track.frames())
}

/// How far the Lines of [`follow_track`] are at `ms` from where `line` itself is then, in script pixels.
pub fn shift_at(
    doc: &SubtitleDocument,
    line: &Line,
    first_frame: i64,
    times: &FrameTimes,
    track: &MotionTrack,
    options: &MotionOptions,
    ms: i64,
) -> Option<[f64; 2]> {
    if !covers(line, first_frame, times, track) {
        return None;
    }
    let frame = Some(times.frame_at(ms));
    let place = |options: &MotionOptions| {
        let set = String::new;
        let made = outputs_in(
            doc,
            &[line],
            first_frame,
            times,
            track,
            options,
            frame,
            &set,
        );
        let made = made.first()?;
        let (start, end) = (ms_of(made.start.value), ms_of(made.end.value));
        let block = first_block_of(&String::from_utf8_lossy(&made.text), end - start);
        let moving = || block.mv.map(|mv| mv.at((ms - start) as f64));
        block.pos.or_else(moving)
    };
    let still = MotionOptions {
        clips_only: true,
        ..options.clone()
    };
    let ([x, y], [own_x, own_y]) = (place(options)?, place(&still)?);
    Some([x - own_x, y - own_y])
}

/// What [`apply_motion`] works on: the selected shown dialogue Lines, whose first frame the track starts at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionTarget {
    pub lines: Vec<LineId>,
    pub first_frame: i64,
    /// The script resolution the outputs are laid out for.
    pub play_res: (i32, i32),
}

/// `None` when [`apply_motion`] would refuse `track` and `options`.
pub fn motion_target(
    session: &DocumentSession,
    times: &FrameTimes,
    track: &MotionTrack,
    options: &MotionOptions,
    visible: LineVisible<'_>,
) -> Option<MotionTarget> {
    let check = check_motion(session, times, track.frames(), visible);
    let clip = options.clip_track.as_ref();
    if check.problem.is_some() || clip.is_some_and(|clip| clip.frames() != track.frames()) {
        return None;
    }
    let resolution = script_resolution(session.document());
    let lines = tracked_lines(session, visible).into_iter();
    Some(MotionTarget {
        lines: lines.map(|line| line.id).collect(),
        first_frame: check.first_frame,
        play_res: (resolution.width, resolution.height),
    })
}

/// Applies `track` to the selected shown dialogue lines in one undo step (`"Apply motion data"`).
pub fn apply_motion(
    session: &mut DocumentSession,
    times: &FrameTimes,
    track: &MotionTrack,
    options: &MotionOptions,
    visible: LineVisible<'_>,
) -> Result<(), CommandRefusal> {
    let target =
        motion_target(session, times, track, options, visible).ok_or(CommandRefusal::Invalid)?;
    let lines: Vec<&Line> = tracked_lines(session, visible)
        .into_iter()
        .map(|line| &**line)
        .collect();
    let merged = tracked_outputs(
        session.document(),
        &lines,
        target.first_frame,
        times,
        track,
        options,
        &new_uuid,
    );
    replace_lines(session, "Apply motion data", &target.lines, &merged)
}

/// Reverts every line sharing an `"a-mo"` UUID with a selected line back to its original line in
/// one undo step (`"Revert motion data"`).
pub fn revert_motion(
    session: &mut DocumentSession,
    visible: LineVisible<'_>,
) -> Result<(), CommandRefusal> {
    struct Group {
        line: Line,
        original_text: String,
        keep: Option<LineId>,
        members: Vec<LineId>,
        start: DocumentTime,
        end: DocumentTime,
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for line in session.document().lines() {
        if !session.selection().selected.contains(&line.id)
            || line.visibility == LineVisibility::Hidden
            || visible.is_some_and(|f| !f(line.id))
        {
            continue;
        }
        let Some(sig) = signature_of(line) else {
            continue;
        };
        if groups.contains_key(&sig.uuid) {
            continue;
        }
        groups.insert(
            sig.uuid.clone(),
            Group {
                line: (**line).clone(),
                original_text: sig.original_text,
                keep: None,
                members: Vec::new(),
                start: line.start.value,
                end: line.end.value,
            },
        );
        order.push(sig.uuid);
    }
    if groups.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let mut touched = BTreeSet::new();
    for line in session.document().lines() {
        let Some(sig) = signature_of(line) else {
            continue;
        };
        let Some(g) = groups.get_mut(&sig.uuid) else {
            continue;
        };
        g.start = g.start.min(line.start.value);
        g.end = g.end.max(line.end.value);
        if g.keep.is_some() {
            g.members.push(line.id);
        } else {
            g.keep = Some(line.id);
        }
        touched.insert(line.id);
    }
    let mut selection = Selection::default();
    let revision = session.revision();
    let ran = session.run(Command::new(
        b"Revert motion data".to_vec(),
        revision,
        touched,
        false,
        |doc| {
            selection = Selection::default();
            for uuid in &order {
                let Some(g) = groups.get(uuid) else {
                    return false;
                };
                let Some(keep_id) = g.keep else {
                    return false;
                };
                let mut updated = g.line.clone();
                updated.id = keep_id;
                updated.text = g.original_text.as_bytes().to_vec();
                updated.start.value = g.start;
                updated.end.value = g.end;
                let next_extra = without_extradata(updated.extra(), AMO_KEY);
                updated.set_extra(next_extra);
                if !doc.replace_line(SharedLine::new(updated)) {
                    return false;
                }
                selection.selected.insert(keep_id);
                if selection.active.is_none() {
                    selection.active = Some(keep_id);
                }
                for &member in &g.members {
                    if !doc.remove_line(member) {
                        return false;
                    }
                }
            }
            true
        },
    ));
    ran?;
    session.set_selection(selection);
    Ok(())
}

fn row_of(doc: &SubtitleDocument, id: LineId) -> i32 {
    for (idx, line) in doc.lines().enumerate() {
        if line.id == id {
            return (idx + 1) as i32;
        }
    }
    0
}

fn stripped_text(text: &str) -> String {
    let mut out = String::new();
    for piece in parse_text(text) {
        if piece.block {
            out.push_str("{}");
        } else {
            out.push_str(&piece.text);
        }
    }
    out
}

#[derive(Default)]
struct FirstBlock {
    pos: Option<[f64; 2]>,
    mv: Option<Move>,
    scale_x: Option<f64>,
    scale_y: Option<f64>,
    angle: Option<f64>,
}

fn first_block_of(text: &str, duration: i64) -> FirstBlock {
    let mut out = FirstBlock::default();
    let pieces = parse_text(text);
    let Some(first) = pieces.first() else {
        return out;
    };
    if !first.block {
        return out;
    }
    let value = |tag: &str, name: &str| -> Option<f64> {
        let rest = tag.strip_prefix(name)?;
        let bytes = rest.as_bytes();
        let mut n = 0;
        while n < bytes.len() && (bytes[n].is_ascii_digit() || bytes[n] == b'.' || bytes[n] == b'-')
        {
            n += 1;
        }
        parse_strict_number(rest.get(..n)?)
    };
    let args = |tag: &str, name: &str| -> Option<Vec<f64>> {
        let rest = tag.strip_prefix(name)?.strip_suffix(')')?;
        let mut vals = Vec::new();
        for part in rest.split(',') {
            vals.push(parse_strict_number(part)?);
        }
        Some(vals)
    };
    for tag in &first.tags {
        if out.pos.is_none()
            && out.mv.is_none()
            && let Some(p) = args(tag, "\\pos(")
            && p.len() == 2
        {
            out.pos = Some([p[0], p[1]]);
        }
        if out.pos.is_none()
            && out.mv.is_none()
            && let Some(m) = args(tag, "\\move(")
            && (m.len() == 4 || m.len() == 6)
        {
            out.mv = Some(Move {
                x1: m[0],
                y1: m[1],
                x2: m[2],
                y2: m[3],
                t1: if m.len() == 6 { m[4] } else { 0.0 },
                t2: if m.len() == 6 { m[5] } else { duration as f64 },
            });
        }
        if let Some(v) = value(tag, "\\fscx") {
            out.scale_x = Some(v);
        }
        if let Some(v) = value(tag, "\\fscy") {
            out.scale_y = Some(v);
        }
        if let Some(v) = value(tag, "\\frz") {
            out.angle = Some(v);
        } else if !tag.starts_with("\\frx")
            && !tag.starts_with("\\fry")
            && let Some(w) = value(tag, "\\fr")
        {
            out.angle = Some(w);
        }
    }
    out
}

/// Derives a [`MotionTrack`] from the selected frame-by-frame lines' first-block `\pos`/`\move`,
/// `\fscx`, `\fscy`, and `\frz`.
pub fn derive_motion(
    session: &DocumentSession,
    times: &FrameTimes,
    visible: LineVisible<'_>,
) -> Result<MotionTrack, DeriveFailure> {
    let lines: Vec<&SharedLine> = session
        .document()
        .lines()
        .filter(|l| {
            session.selection().selected.contains(&l.id)
                && l.visibility != LineVisibility::Hidden
                && visible.is_none_or(|f| f(l.id))
        })
        .collect();
    if lines.len() < 2 {
        return Err(DeriveFailure {
            problem: DeriveProblem::TooFewLines,
            row: 0,
        });
    }
    for i in 1..lines.len() {
        let a = lines[i - 1];
        let b = lines[i];
        let a_text = String::from_utf8_lossy(&a.text);
        let b_text = String::from_utf8_lossy(&b.text);
        if stripped_text(&a_text) != stripped_text(&b_text)
            || a.end.value != b.start.value
            || a.layer.value != b.layer.value
            || a.comment != b.comment
        {
            return Err(DeriveFailure {
                problem: DeriveProblem::NotFrameByFrame,
                row: row_of(session.document(), b.id),
            });
        }
    }
    let doc = session.document();
    let res = script_resolution(doc);
    let styles = styles_of(doc);
    let mut out = MotionTrack {
        fps: times.fps(),
        width: res.width,
        height: res.height,
        ..MotionTrack::default()
    };
    for line in lines {
        let start = ms_of(line.start.value);
        let end = ms_of(line.end.value);
        let text = String::from_utf8_lossy(&line.text);
        let block = first_block_of(&text, end - start);
        if block.pos.is_none() && block.mv.is_none() {
            return Err(DeriveFailure {
                problem: DeriveProblem::NoPosition,
                row: row_of(doc, line.id),
            });
        }
        let style_name = String::from_utf8_lossy(&line.style);
        let props = styles.get(style_name.as_ref()).cloned().unwrap_or_default();
        let first = times.frame_from_ms(start);
        let last = times.frame_from_ms(end);
        let capped_last = last.min(first.saturating_add(MAX_FRAME_OUTPUTS));
        for f in first..capped_last {
            let pos = if let Some(p) = block.pos {
                p
            } else if let Some(mv) = block.mv {
                mv.at((times.ms_from_frame(f) - start).max(0) as f64)
            } else {
                [0.0, 0.0]
            };
            out.x.push(pos[0]);
            out.y.push(pos[1]);
            out.scale_x.push(block.scale_x.unwrap_or(props.scale_x));
            out.scale_y.push(block.scale_y.unwrap_or(props.scale_y));
            out.rotation.push(-block.angle.unwrap_or(props.angle));
        }
    }
    Ok(out)
}

pub fn worst_confidence(fits: &SeriesFits) -> FitConfidence {
    fits.iter()
        .map(PolynomialFit::confidence)
        .max()
        .unwrap_or(FitConfidence::Good)
}

fn extend_series(
    out: &mut MotionTrack,
    given: &MotionTrack,
    frames: i32,
    at: ExtendAt,
    keep_given: bool,
) -> SeriesFits {
    let apply_one = |target: &mut Vec<f64>, values: &[f64]| -> PolynomialFit {
        let mut ext = extend_values(values, frames, at);
        if !keep_given {
            *target = ext.values;
        } else if at == ExtendAt::Start {
            ext.values.pop();
            target.splice(0..0, ext.values);
        } else if ext.values.len() > 1 {
            target.extend_from_slice(&ext.values[1..]);
        }
        ext.fit
    };
    [
        apply_one(&mut out.x, &given.x),
        apply_one(&mut out.y, &given.y),
        apply_one(&mut out.scale_x, &given.scale_x),
        apply_one(&mut out.scale_y, &given.scale_y),
        apply_one(&mut out.rotation, &given.rotation),
    ]
}

/// Extends `track` by `before` frames ahead of its start and `after` frames past its end.
pub fn extend_track(track: &MotionTrack, before: i32, after: i32) -> ExtendedTrack {
    let mut out = ExtendedTrack {
        track: track.clone(),
        before: None,
        after: None,
    };
    if track.frames() == 0 {
        return out;
    }
    if before > 0 {
        out.before = Some(extend_series(
            &mut out.track,
            track,
            before,
            ExtendAt::Start,
            true,
        ));
    }
    if after > 0 {
        out.after = Some(extend_series(
            &mut out.track,
            track,
            after,
            ExtendAt::End,
            true,
        ));
    }
    out
}

/// Whether a Line's text changes while it shows, which frames added to it would shift.
pub fn is_animated(text: &str) -> bool {
    for piece in parse_text(text) {
        for tag in piece.tags {
            for name in ["\\t(", "\\move(", "\\fad", "\\k", "\\K"] {
                if tag.starts_with(name) {
                    return true;
                }
            }
        }
    }
    false
}

struct ExtendPlan {
    target_id: LineId,
    grown: Line,
    track: MotionTrack,
    fits: SeriesFits,
}

fn plan_extend(
    session: &DocumentSession,
    times: &FrameTimes,
    frames: i32,
    at: ExtendAt,
    visible: LineVisible<'_>,
) -> Result<ExtendPlan, ExtendFailure> {
    let lines = tracked_lines(session, visible);
    let doc = session.document();
    if lines.len() < 2 || frames < 1 {
        return Err(ExtendFailure {
            problem: ExtendProblem::TooFewLines,
            row: 0,
        });
    }
    let styles = styles_of(doc);
    let mut given = MotionTrack::default();
    for (i, line) in lines.iter().enumerate() {
        let text = String::from_utf8_lossy(&line.text);
        let one_frame = times.frame_from_ms(ms_of(line.end.value))
            - times.frame_from_ms(ms_of(line.start.value))
            == 1;
        let prev_mismatch = i > 0 && {
            let prev = lines[i - 1];
            let prev_text = String::from_utf8_lossy(&prev.text);
            line.start.value != prev.end.value
                || line.layer.value != prev.layer.value
                || stripped_text(&text) != stripped_text(&prev_text)
        };
        if !one_frame || prev_mismatch {
            return Err(ExtendFailure {
                problem: ExtendProblem::NotFrameByFrame,
                row: row_of(doc, line.id),
            });
        }
        if is_animated(&text) {
            return Err(ExtendFailure {
                problem: ExtendProblem::Animated,
                row: row_of(doc, line.id),
            });
        }
        let block = first_block_of(&text, ms_of(line.end.value) - ms_of(line.start.value));
        let Some(pos) = block.pos else {
            return Err(ExtendFailure {
                problem: ExtendProblem::NoPosition,
                row: row_of(doc, line.id),
            });
        };
        let style_name = String::from_utf8_lossy(&line.style);
        let props = styles.get(style_name.as_ref()).cloned().unwrap_or_default();
        given.x.push(pos[0]);
        given.y.push(pos[1]);
        given.scale_x.push(block.scale_x.unwrap_or(props.scale_x));
        given.scale_y.push(block.scale_y.unwrap_or(props.scale_y));
        given.rotation.push(-block.angle.unwrap_or(props.angle));
    }
    let res = script_resolution(doc);
    let mut track = MotionTrack {
        width: res.width,
        height: res.height,
        fps: times.fps(),
        ..MotionTrack::default()
    };
    let fits = extend_series(&mut track, &given, frames, at, false);
    let target = match at {
        ExtendAt::Start => lines[0],
        ExtendAt::End => lines[lines.len() - 1],
    };
    let mut grown = (**target).clone();
    match at {
        ExtendAt::Start => {
            let frame = times.frame_from_ms(ms_of(target.start.value)) - i64::from(frames);
            if frame < 0 {
                return Err(ExtendFailure {
                    problem: ExtendProblem::BeforeVideo,
                    row: row_of(doc, target.id),
                });
            }
            grown.start.value = time_of(times.ms_from_frame(frame).max(0));
        }
        ExtendAt::End => {
            let end_frame = times.frame_from_ms(ms_of(target.end.value)) + i64::from(frames);
            grown.end.value = time_of(times.ms_from_frame(end_frame));
        }
    }
    Ok(ExtendPlan {
        target_id: target.id,
        grown,
        track,
        fits,
    })
}

/// Checks whether selected frame-by-frame lines can be extended by `frames` and returns the fits.
pub fn check_extend(
    session: &DocumentSession,
    times: &FrameTimes,
    frames: i32,
    at: ExtendAt,
    visible: LineVisible<'_>,
) -> Result<SeriesFits, ExtendFailure> {
    Ok(plan_extend(session, times, frames, at, visible)?.fits)
}

/// Extends the selected frame-by-frame lines past `at` by `frames` in one undo step
/// (`"Extend tracked lines"`).
pub fn extend_tracked_lines(
    session: &mut DocumentSession,
    times: &FrameTimes,
    frames: i32,
    at: ExtendAt,
    origin: bool,
    visible: LineVisible<'_>,
) -> Result<SeriesFits, ExtendFailure> {
    let plan = plan_extend(session, times, frames, at, visible)?;
    let first = times.frame_from_ms(ms_of(plan.grown.start.value));
    let span = times.frame_from_ms(ms_of(plan.grown.end.value)) - first;
    if span != i64::from(plan.track.frames()) {
        return Err(ExtendFailure {
            problem: ExtendProblem::Refused,
            row: row_of(session.document(), plan.target_id),
        });
    }
    let mut options = MotionOptions::default();
    options.main.relative_frame = if at == ExtendAt::Start { frames + 1 } else { 1 };
    options.main.rotation = true;
    options.origin = origin;
    let outputs = tracked_outputs(
        session.document(),
        &[&plan.grown],
        first,
        times,
        &plan.track,
        &options,
        &new_uuid,
    );
    if replace_lines(session, "Extend tracked lines", &[plan.target_id], &outputs).is_err() {
        return Err(ExtendFailure {
            problem: ExtendProblem::Refused,
            row: row_of(session.document(), plan.target_id),
        });
    }
    Ok(plan.fits)
}

/// Carries the first six-argument `\move` on at constant speed to cover the whole `duration_ms`.
pub fn extrapolate_move(text: &str, duration_ms: i64) -> Option<String> {
    let mut search_from = 0;
    while let Some(rel) = text.get(search_from..)?.find("\\move(") {
        let at = search_from + rel;
        let close = at + text.get(at..)?.find(')')?;
        let inner = text.get(at + 6..close)?;
        let mut values = Vec::new();
        let mut ok = true;
        for part in inner.split(',') {
            match parse_strict_number(part) {
                Some(n) => values.push(n),
                None => {
                    ok = false;
                    values.push(0.0);
                }
            }
        }
        if !ok || values.len() != 6 {
            search_from = at + 1;
            continue;
        }
        let length = values[5] - values[4];
        if length == 0.0 || !length.is_finite() {
            return None;
        }
        let dx = (values[2] - values[0]) / length;
        let dy = (values[3] - values[1]) / length;
        let t1 = values[4];
        let t2 = values[5];
        let duration = duration_ms as f64;
        let x1 = values[0] - dx * t1;
        let y1 = values[1] - dy * t1;
        let x2 = values[2] + dx * (duration - t2);
        let y2 = values[3] + dy * (duration - t2);
        if !(x1.is_finite() && y1.is_finite() && x2.is_finite() && y2.is_finite()) {
            return None;
        }
        return Some(format!(
            "{}\\move({x1:.2},{y1:.2},{x2:.2},{y2:.2}){}",
            &text[..at],
            &text[close + 1..]
        ));
    }
    None
}

/// Applies [`extrapolate_move`] across all selected shown lines in one undo step
/// (`"Extrapolate \move"`), returning the number of changed lines.
pub fn extrapolate_moves(
    session: &mut DocumentSession,
    visible: LineVisible<'_>,
) -> Result<i32, CommandRefusal> {
    let mut changes: BTreeMap<LineId, Vec<u8>> = BTreeMap::new();
    for line in session.document().lines() {
        if !session.selection().selected.contains(&line.id)
            || line.visibility == LineVisibility::Hidden
            || visible.is_some_and(|f| !f(line.id))
        {
            continue;
        }
        let text = String::from_utf8_lossy(&line.text);
        if let Some(updated) =
            extrapolate_move(&text, ms_of(line.end.value) - ms_of(line.start.value))
        {
            changes.insert(line.id, updated.into_bytes());
        }
    }
    if changes.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let touched: BTreeSet<LineId> = changes.keys().copied().collect();
    let res = script_resolution(session.document());
    let revision = session.revision();
    session.run(Command::new(
        b"Extrapolate \\move".to_vec(),
        revision,
        touched,
        false,
        |doc| {
            stamp_script_resolution(doc, res);
            for (&id, text) in &changes {
                let Some(existing) = doc.line(id).cloned() else {
                    return false;
                };
                let mut line = (*existing).clone();
                line.text = text.clone();
                if !doc.replace_line(SharedLine::new(line)) {
                    return false;
                }
            }
            true
        },
    ))?;
    Ok(changes.len() as i32)
}
