// Ports arch1t3cht's Perspective-Motion 0.4.1, under its licence:
//
// MIT License
//
// Copyright (c) 2022 arch1t3cht
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use hikari_cmath_sys::ExactMaths;
use std::collections::{BTreeMap, BTreeSet};

use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{DocumentTime, Line, LineId, LineVisibility, SharedLine};

use crate::frame_bake::{BakeFrame, bake_animations};
use crate::perspective::{
    LineState, OrgMode, PLANE_KEY, Quad, Reader, StyleCache, TextMeasure, Transform,
    extradata_value, from_uv, plane_value, quad_to_transform, read_line, screen_z, text_to_quad,
    to_uv, with_extradata, write_transform_line,
};
use crate::script::{edits_translation, zeroit};
use crate::script_resolution::{Resolution, script_resolution, stamp_script_resolution};
use crate::style::{StyleValues, decode_styles};
use crate::timebase::LegacyTimebase;
use crate::transform::{TagFind, map_clip};
use crate::view::PointF;

pub type LineVisible<'a> = &'a dyn Fn(LineId) -> bool;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerPin {
    pub frames: Vec<Quad>,
    pub fps: f64,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerPinProblem {
    NoLines,
    Overlap,
    Move,
    Unmeasured,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerPinFailure {
    pub problem: PowerPinProblem,
    pub row: i32,
}

#[derive(Clone, Copy)]
pub struct TrackingOptions<'a> {
    pub relative_frame: i32,
    pub org_mode: OrgMode,
    pub fit_flat: bool,
    pub move_clips: bool,
    pub scale_borders: bool,
    pub video_width: i32,
    pub video_height: i32,
    pub measure: TextMeasure<'a>,
}

impl Default for TrackingOptions<'_> {
    fn default() -> Self {
        Self {
            relative_frame: 1,
            org_mode: OrgMode::Keep,
            fit_flat: false,
            move_clips: true,
            scale_borders: true,
            video_width: 0,
            video_height: 0,
            measure: TextMeasure::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrackedFrames {
    pub first: i32,
    pub count: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackingProblem {
    NoLines,
    Length,
    NoLineAtFrame,
    Overlap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrackingCheck {
    pub problem: Option<TrackingProblem>,
    pub frames: TrackedFrames,
    pub row: i32,
}

fn words(line: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        while i < line.len() && matches!(line[i], b' ' | b'\t' | b'\r') {
            i += 1;
        }
        let start = i;
        while i < line.len() && !matches!(line[i], b' ' | b'\t' | b'\r') {
            i += 1;
        }
        if i > start {
            out.push(&line[start..i]);
        }
    }
    out
}

fn number(text: &[u8]) -> Option<f64> {
    let s = std::str::from_utf8(text).ok()?;
    if s.starts_with('+') {
        return None;
    }
    let v: f64 = s.parse().ok()?;
    v.is_finite().then_some(v)
}

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push(b' ');
        }
        out.extend_from_slice(part);
    }
    out
}

fn corner(lines: &[&[u8]], marker: &[u8]) -> Option<Vec<PointF>> {
    let mut header = b"Effects CC Power Pin #1 CC Power Pin-".to_vec();
    header.extend_from_slice(marker);
    let mut at = None;
    for (i, line) in lines.iter().enumerate() {
        if joined(&words(line)) == header {
            if at.is_some() {
                return None;
            }
            at = Some(i);
        }
    }
    let at = at?;
    let mut out = Vec::new();
    for &line in lines.iter().skip(at + 2) {
        if line.is_empty() || (line[0] != b' ' && line[0] != b'\t') {
            break;
        }
        let values = words(line);
        if values.is_empty() || !values[0][0].is_ascii_digit() {
            break;
        }
        let x = values.get(1).and_then(|v| number(v))?;
        let y = values.get(2).and_then(|v| number(v))?;
        out.push(PointF::new(x as f32, y as f32));
    }
    Some(out)
}

fn setting(lines: &[&[u8]], name: &[u8]) -> Option<f64> {
    for &line in lines {
        let parts = words(line);
        if parts.len() < 2 {
            continue;
        }
        if joined(&parts[..parts.len() - 1]) == name {
            return number(parts[parts.len() - 1]);
        }
    }
    None
}

fn ms_of(t: DocumentTime) -> i32 {
    (t.microseconds() / 1000) as i32
}

fn shown_selected<'a>(s: &'a DocumentSession, visible: Option<LineVisible<'_>>) -> Vec<&'a Line> {
    s.document()
        .lines()
        .filter(|l| {
            s.selection().selected.contains(&l.id)
                && l.visibility != LineVisibility::Hidden
                && visible.is_none_or(|f| f(l.id))
        })
        .map(std::ops::Deref::deref)
        .collect()
}

fn row_of(d: &SubtitleDocument, id: LineId) -> i32 {
    d.row(id).map_or(0, |r| r as i32 + 1)
}

fn layout_res_y(d: &SubtitleDocument) -> i32 {
    let Some(text) = d.script_info(b"LayoutResY") else {
        return 0;
    };
    let s = String::from_utf8_lossy(text);
    crate::transform::atoi(&s)
}

fn alignment_shift(an: i32) -> PointF {
    PointF::new(
        ((an - 1) % 3) as f32 / 2.0,
        1.0 - ((an - 1) / 3) as f32 / 2.0,
    )
}

fn rect_at(plane: &Quad, uv_pos: PointF, an: i32, size: PointF) -> Quad {
    let shift = alignment_shift(an);
    let mut out = [
        PointF::new(0.0, 0.0),
        PointF::new(1.0, 0.0),
        PointF::new(1.0, 1.0),
        PointF::new(0.0, 1.0),
    ];
    for p in &mut out {
        *p = from_uv(
            plane,
            PointF::new(
                (p.x - shift.x) * size.x + uv_pos.x,
                (p.y - shift.y) * size.y + uv_pos.y,
            ),
        );
    }
    out
}

fn fit_to_plane(line: &LineState, plane: &Quad, mode: OrgMode, z: f64) -> Option<Transform> {
    let t = &line.transform;
    let source = text_to_quad(t, &line.box_rect, z);
    let uv_pos = to_uv(plane, t.pos);
    let unit = quad_to_transform(
        &rect_at(plane, uv_pos, t.an, PointF::new(1.0, 1.0)),
        &line.box_rect,
        mode,
        t,
        z,
    )?;
    if unit.fscx == 0.0 || unit.fscy == 0.0 {
        return None;
    }
    let target = rect_at(
        plane,
        uv_pos,
        t.an,
        PointF::new((t.fscx / unit.fscx) as f32, (t.fscy / unit.fscy) as f32),
    );
    let shift = alignment_shift(t.an);
    let w = line.box_rect.width() as f32;
    let h = line.box_rect.height() as f32;
    let left = t.pos.x - shift.x * w;
    let top = t.pos.y - shift.y * h;
    let flat = [
        PointF::new(left, top),
        PointF::new(left + w, top),
        PointF::new(left + w, top + h),
        PointF::new(left, top + h),
    ];
    let mut on_plane = [PointF::default(); 4];
    for i in 0..4 {
        on_plane[i] = from_uv(&target, to_uv(&flat, source[i]));
    }
    let mut out = quad_to_transform(&on_plane, &line.box_rect, mode, &unit, z)?;
    out.bord = t.bord;
    out.shad = t.shad;
    Some(out)
}

fn style_for<'a>(styles: &'a [StyleValues], name: &[u8]) -> Option<&'a StyleValues> {
    styles
        .iter()
        .find(|s| s.name == name)
        .or_else(|| styles.first())
}

fn line_frames(
    line: &Line,
    timebase: &LegacyTimebase,
    styles: &[StyleValues],
    resolution: Resolution,
) -> Vec<Line> {
    const US_PER_MS: i64 = 1000;
    let start_ms = ms_of(line.start.value);
    let end_ms = ms_of(line.end.value);
    let style = style_for(styles, &line.style);
    let mut out = Vec::new();
    let first = timebase.frame_at(start_ms);
    let end = timebase.frame_at(end_ms);
    for j in first..end {
        let mut part = line.clone();
        if let Some(st) = style {
            part.text = bake_animations(
                &line.text,
                st,
                styles,
                BakeFrame {
                    now: f64::from(timebase.ms_at(j) - start_ms),
                    duration: f64::from(end_ms - start_ms),
                    play_res_x: resolution.width,
                    play_res_y: resolution.height,
                },
            );
        }
        part.start.value = DocumentTime::from_microseconds(
            i64::from(zeroit(timebase.start_time_for(j))) * US_PER_MS,
        );
        part.end.value = DocumentTime::from_microseconds(
            i64::from(zeroit(timebase.end_time_for(j))) * US_PER_MS,
        );
        out.push(part);
    }
    out
}

pub fn parse_power_pin(text: &[u8]) -> Option<PowerPin> {
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut start = 0;
    while start <= text.len() {
        let end = text[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(text.len(), |rel| start + rel);
        let mut line = &text[start..end];
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        lines.push(line);
        start = end + 1;
    }
    let tl = corner(&lines, b"0002")?;
    let tr = corner(&lines, b"0003")?;
    let br = corner(&lines, b"0005")?;
    let bl = corner(&lines, b"0004")?;
    if tl.is_empty() || tr.len() != tl.len() || br.len() != tl.len() || bl.len() != tl.len() {
        return None;
    }
    let frames = (0..tl.len())
        .map(|i| [tl[i], tr[i], br[i], bl[i]])
        .collect();
    Some(PowerPin {
        frames,
        fps: setting(&lines, b"Units Per Second").unwrap_or(0.0),
        width: setting(&lines, b"Source Width").unwrap_or(0.0) as i32,
        height: setting(&lines, b"Source Height").unwrap_or(0.0) as i32,
    })
}

type Corners = [[String; 2]; 4];

fn shortest(v: f32) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    format!("{v}")
}

fn corners_of(q: &Quad) -> Corners {
    [
        [shortest(q[0].x), shortest(q[0].y)],
        [shortest(q[1].x), shortest(q[1].y)],
        [shortest(q[2].x), shortest(q[2].y)],
        [shortest(q[3].x), shortest(q[3].y)],
    ]
}

fn plane_corners(value: &[u8]) -> Option<Corners> {
    let text = std::str::from_utf8(value).ok()?;
    let mut out: Corners = Default::default();
    let mut at = 0;
    for i in 0..8usize {
        let stop = if i == 7 {
            text.len()
        } else {
            let sep = if i % 2 == 0 { ';' } else { '|' };
            at + text[at..].find(sep)?
        };
        if stop == at {
            return None;
        }
        let part = &text[at..stop];
        if !part
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
        {
            return None;
        }
        out[i / 2][i % 2] = part.to_owned();
        at = stop + 1;
    }
    Some(out)
}

fn format_g6(v: f64) -> String {
    if v == 0.0 {
        return "0".to_owned();
    }
    let abs = v.abs();
    let exp = abs.exact_log10().floor() as i32;
    if !(-4..6).contains(&exp) {
        let mantissa = v / 10_f64.powi(exp);
        let mut m = format!("{mantissa:.5}");
        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }
            if m.ends_with('.') {
                m.pop();
            }
        }
        format!("{m}e{exp:+03}")
    } else {
        let dec = (5 - exp).max(0) as usize;
        let mut s = format!("{v:.dec$}");
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        s
    }
}

fn power_pin_text(frames: &[Corners], fps: f64, width: i32, height: i32) -> Vec<u8> {
    let mut out = String::from("Adobe After Effects 6.0 Keyframe Data\n\n");
    out.push_str(&format!("\tUnits Per Second\t{}\n", format_g6(fps)));
    out.push_str(&format!(
        "\tSource Width\t{width}\n\tSource Height\t{height}\n\tSource Pixel Aspect Ratio\t1\n\tComp Pixel Aspect Ratio\t1\n\n"
    ));
    const CORNER_ORDER: [usize; 4] = [0, 1, 3, 2];
    for (c, &idx) in CORNER_ORDER.iter().enumerate() {
        out.push_str(&format!(
            "Effects\tCC Power Pin #1\tCC Power Pin-000{}\n\tFrame\tX pixels\tY pixels\n",
            c + 2
        ));
        for (f, frame) in frames.iter().enumerate() {
            out.push_str(&format!("\t{f}\t{}\t{}\n", frame[idx][0], frame[idx][1]));
        }
        out.push('\n');
    }
    out.push_str("End of Keyframe Data");
    out.into_bytes()
}

pub fn write_power_pin(pin: &PowerPin) -> Vec<u8> {
    let frames: Vec<Corners> = pin.frames.iter().map(corners_of).collect();
    power_pin_text(&frames, pin.fps, pin.width, pin.height)
}

pub fn derive_power_pin_track(
    session: &DocumentSession,
    timebase: &LegacyTimebase,
    fps: f64,
    video_height: i32,
    measure: TextMeasure<'_>,
    visible: Option<LineVisible<'_>>,
) -> Result<Vec<u8>, PowerPinFailure> {
    let lines = shown_selected(session, visible);
    if lines.is_empty() {
        return Err(PowerPinFailure {
            problem: PowerPinProblem::NoLines,
            row: 0,
        });
    }
    let doc = session.document();
    let res = script_resolution(doc);
    let layout = layout_res_y(doc);
    let z = screen_z(
        res.height,
        if layout > 0 {
            layout
        } else if video_height > 0 {
            video_height
        } else {
            res.height
        },
    );
    let reader = Reader {
        document: Some(doc),
        width: res.width,
        height: res.height,
        time_ms: None,
        measure,
        ignore_filtered: false,
        session: 0,
        revision: 0,
    };
    let mut styles = StyleCache::default();
    let mut quads: BTreeMap<i32, Corners> = BTreeMap::new();
    for l in lines {
        let corners = extradata_value(l.extra(), PLANE_KEY)
            .and_then(plane_corners)
            .map_or_else(
                || {
                    let state = read_line(&reader, l, &mut styles).ok_or(PowerPinFailure {
                        problem: PowerPinProblem::Unmeasured,
                        row: row_of(doc, l.id),
                    })?;
                    if state.has_move {
                        return Err(PowerPinFailure {
                            problem: PowerPinProblem::Move,
                            row: row_of(doc, l.id),
                        });
                    }
                    Ok(corners_of(&text_to_quad(
                        &state.transform,
                        &state.box_rect,
                        z,
                    )))
                },
                Ok,
            )?;
        let first = timebase.frame_at(ms_of(l.start.value));
        let end = timebase.frame_at(ms_of(l.end.value));
        for f in first..end {
            if quads.contains_key(&f) {
                return Err(PowerPinFailure {
                    problem: PowerPinProblem::Overlap,
                    row: row_of(doc, l.id),
                });
            }
            quads.insert(f, corners.clone());
        }
    }
    if quads.is_empty() {
        return Err(PowerPinFailure {
            problem: PowerPinProblem::NoLines,
            row: 0,
        });
    }
    let first_f = *quads.keys().next().unwrap();
    let last_f = *quads.keys().next_back().unwrap();
    let span = i64::from(last_f) - i64::from(first_f) + 1;
    let Ok(count) = usize::try_from(span) else {
        return Err(PowerPinFailure {
            problem: PowerPinProblem::NoLines,
            row: 0,
        });
    };
    let mut frames = Vec::with_capacity(count.min(1_000_000));
    let mut last = quads[&first_f].clone();
    for f in first_f..=last_f {
        if let Some(c) = quads.get(&f) {
            last = c.clone();
        }
        frames.push(last.clone());
    }
    Ok(power_pin_text(&frames, fps, res.width, res.height))
}

pub fn tracked_frames(
    session: &DocumentSession,
    timebase: &LegacyTimebase,
    visible: Option<LineVisible<'_>>,
) -> Option<TrackedFrames> {
    let lines = shown_selected(session, visible);
    if lines.is_empty() || !timebase.exact() {
        return None;
    }
    let mut first = 0;
    let mut end = 0;
    let mut any = false;
    for l in lines {
        let a = timebase.frame_at(ms_of(l.start.value));
        let b = timebase.frame_at(ms_of(l.end.value));
        first = if any { first.min(a) } else { a };
        end = if any { end.max(b) } else { b };
        any = true;
    }
    Some(TrackedFrames {
        first,
        count: (end - first).max(0),
    })
}

pub fn check_tracking(
    session: &DocumentSession,
    timebase: &LegacyTimebase,
    data: &PowerPin,
    relative_frame: i32,
    visible: Option<LineVisible<'_>>,
) -> TrackingCheck {
    let mut out = TrackingCheck::default();
    let Some(frames) = tracked_frames(session, timebase, visible) else {
        out.problem = Some(TrackingProblem::NoLines);
        return out;
    };
    if frames.count == 0 {
        out.problem = Some(TrackingProblem::NoLines);
        return out;
    }
    out.frames = frames;
    if data.frames.len() as i32 != frames.count {
        out.problem = Some(TrackingProblem::Length);
        return out;
    }
    let at = frames.first + relative_frame.clamp(1, frames.count) - 1;
    let mut covered = BTreeSet::new();
    let mut overlap = false;
    let mut any_at = false;
    let mut missing: Option<LineId> = None;
    for l in shown_selected(session, visible) {
        let a = timebase.frame_at(ms_of(l.start.value));
        let b = timebase.frame_at(ms_of(l.end.value));
        for f in a..b {
            if !covered.insert(f) {
                overlap = true;
            }
        }
        if a <= at && at < b {
            any_at = true;
        } else if missing.is_none() {
            missing = Some(l.id);
        }
    }
    if overlap && let Some(mid) = missing {
        out.problem = Some(TrackingProblem::Overlap);
        out.row = row_of(session.document(), mid);
    } else if !any_at {
        out.problem = Some(TrackingProblem::NoLineAtFrame);
    }
    out
}

struct Part {
    line: Line,
    frame: i32,
    relative_part: usize,
}

struct Plan {
    id: LineId,
    parts: Vec<Part>,
}

pub fn apply_tracking(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    data: &PowerPin,
    options: &TrackingOptions<'_>,
    visible: Option<LineVisible<'_>>,
) -> Result<(), CommandRefusal> {
    let check = check_tracking(session, timebase, data, options.relative_frame, visible);
    if check.problem.is_some() {
        return Err(CommandRefusal::Invalid);
    }
    let (plans, touched, prev_active) = {
        let doc = session.document();
        let res = script_resolution(doc);
        let denom_w = if data.width > 0 {
            data.width
        } else if options.video_width > 0 {
            options.video_width
        } else {
            res.width
        };
        let denom_h = if data.height > 0 {
            data.height
        } else if options.video_height > 0 {
            options.video_height
        } else {
            res.height
        };
        let sx = res.width as f32 / denom_w as f32;
        let sy = res.height as f32 / denom_h as f32;
        let mut quads = data.frames.clone();
        for q in &mut quads {
            for p in q {
                *p = PointF::new(p.x * sx, p.y * sy);
            }
        }
        let layout = layout_res_y(doc);
        let z = screen_z(
            res.height,
            if layout > 0 {
                layout
            } else if options.video_height > 0 {
                options.video_height
            } else {
                res.height
            },
        );
        let rel_frame = options.relative_frame.clamp(1, check.frames.count);
        let at = check.frames.first + rel_frame - 1;
        let plane = quads[(rel_frame - 1) as usize];

        let reader = Reader {
            document: Some(doc),
            width: res.width,
            height: res.height,
            time_ms: None,
            measure: options.measure,
            ignore_filtered: false,
            session: 0,
            revision: 0,
        };
        let mut styles = StyleCache::default();
        let style_values = decode_styles(doc);

        let lines = shown_selected(session, visible);
        let mut plans: Vec<Plan> = Vec::with_capacity(lines.len());
        let mut all_at_rel = true;
        for &l in &lines {
            let first = timebase.frame_at(ms_of(l.start.value));
            let b = timebase.frame_at(ms_of(l.end.value));
            all_at_rel = all_at_rel && first <= at && at < b;
            let mut frame = first;
            let parts = line_frames(l, timebase, &style_values, res)
                .into_iter()
                .map(|part| {
                    let f = frame;
                    frame += 1;
                    Part {
                        line: part,
                        frame: f,
                        relative_part: 0,
                    }
                })
                .collect();
            plans.push(Plan { id: l.id, parts });
        }

        let mut rel_indices: Vec<(usize, usize)> = Vec::new();
        for (pi, plan) in plans.iter_mut().enumerate() {
            if let Some(own_idx) = plan.parts.iter().position(|p| p.frame == at)
                && (all_at_rel || rel_indices.is_empty())
            {
                rel_indices.push((pi, own_idx));
            }
            let rel_slot = if all_at_rel {
                rel_indices.len().saturating_sub(1)
            } else {
                0
            };
            for part in &mut plan.parts {
                part.relative_part = rel_slot;
            }
        }

        let mut rel_quads = Vec::with_capacity(rel_indices.len());
        for &(pi, oi) in &rel_indices {
            let rel_line = &mut plans[pi].parts[oi].line;
            let mut state =
                read_line(&reader, rel_line, &mut styles).ok_or(CommandRefusal::Invalid)?;
            if options.fit_flat {
                let fit = fit_to_plane(&state, &plane, options.org_mode, z)
                    .ok_or(CommandRefusal::Invalid)?;
                let text = write_transform_line(&reader, &mut styles, rel_line, &fit).into_bytes();
                if edits_translation(Some(doc), rel_line) {
                    rel_line.set_translation(text);
                } else {
                    rel_line.text = text;
                }
                state = read_line(&reader, rel_line, &mut styles).ok_or(CommandRefusal::Invalid)?;
            }
            rel_quads.push(text_to_quad(&state.transform, &state.box_rect, z));
        }

        for plan in &mut plans {
            for part in &mut plan.parts {
                let frame_quad = quads[(part.frame - check.frames.first) as usize];
                let state =
                    read_line(&reader, &part.line, &mut styles).ok_or(CommandRefusal::Invalid)?;
                let mut target = [PointF::default(); 4];
                for i in 0..4 {
                    target[i] =
                        from_uv(&frame_quad, to_uv(&plane, rel_quads[part.relative_part][i]));
                }
                let mut t = quad_to_transform(
                    &target,
                    &state.box_rect,
                    options.org_mode,
                    &state.transform,
                    z,
                )
                .ok_or(CommandRefusal::Invalid)?;
                if !options.scale_borders {
                    t.bord = state.transform.bord;
                    t.shad = state.transform.shad;
                }
                let mut text = write_transform_line(&reader, &mut styles, &part.line, &t);
                if options.move_clips {
                    let mut find = TagFind::default();
                    map_clip(&mut find, &mut text, |p| {
                        from_uv(&frame_quad, to_uv(&plane, p))
                    });
                }
                let bytes = text.into_bytes();
                if edits_translation(Some(doc), &part.line) {
                    part.line.set_translation(bytes);
                } else {
                    part.line.text = bytes;
                }
                let next_extra = with_extradata(
                    part.line.extra().to_vec(),
                    PLANE_KEY,
                    plane_value(&frame_quad),
                );
                part.line.set_extra(next_extra);
            }
        }
        let touched: BTreeSet<LineId> = plans.iter().map(|p| p.id).collect();
        (plans, touched, session.selection().active)
    };

    let expected_revision = session.revision();
    let mut selected = BTreeSet::new();
    let ran = session.run(Command::new(
        b"Perspective tracking".to_vec(),
        expected_revision,
        touched,
        false,
        |d| {
            let res = script_resolution(d);
            stamp_script_resolution(d, res);
            selected.clear();
            for plan in &plans {
                let Some(first) = plan.parts.first() else {
                    continue;
                };
                let Some(mut line) = d.line(plan.id).map(|l| (**l).clone()) else {
                    return false;
                };
                line.text = first.line.text.clone();
                line.set_translation(first.line.translation().to_vec());
                line.start.value = first.line.start.value;
                line.end.value = first.line.end.value;
                line.set_extra(first.line.extra().to_vec());
                line.edited = true;
                if !d.replace_line(SharedLine::new(line)) {
                    return false;
                }
                selected.insert(plan.id);
                let mut previous = plan.id;
                for part in &plan.parts[1..] {
                    let shared = SharedLine::new(part.line.clone());
                    let Some(id) = d.insert_line_after(previous, &shared) else {
                        return false;
                    };
                    selected.insert(id);
                    previous = id;
                }
            }
            true
        },
    ));
    ran?;
    if !selected.is_empty() {
        let mut active = *selected.iter().next().unwrap();
        for plan in &plans {
            if prev_active == Some(plan.id) {
                active = plan.id;
            }
        }
        session.set_selection(Selection {
            active: Some(active),
            selected,
            anchor: Some(active),
            extent: None,
        });
    }
    Ok(())
}
