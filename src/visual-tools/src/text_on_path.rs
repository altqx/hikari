use hikari_cmath_sys::ExactMaths;
use std::f64::consts::PI;

pub use hikari_shape::Point;
use unicode_segmentation::UnicodeSegmentation;

use crate::gradient::parse_text_pieces;
use crate::tag_lerp::parse_f64_prefix;

const TABLE_STEPS: usize = 64;
const GAUSS_X: [f64; 5] = [
    -0.906_179_845_938_664,
    -0.538_469_310_105_683_1,
    0.0,
    0.538_469_310_105_683_1,
    0.906_179_845_938_664,
];
const GAUSS_W: [f64; 5] = [
    0.236_926_885_056_189_1,
    0.478_628_670_499_366_5,
    0.568_888_888_888_888_9,
    0.478_628_670_499_366_5,
    0.236_926_885_056_189_1,
];

#[inline]
fn add(a: Point, b: Point) -> Point {
    Point {
        x: a.x + b.x,
        y: a.y + b.y,
    }
}

#[inline]
fn sub(a: Point, b: Point) -> Point {
    Point {
        x: a.x - b.x,
        y: a.y - b.y,
    }
}

#[inline]
fn mul(a: Point, k: f64) -> Point {
    Point {
        x: a.x * k,
        y: a.y * k,
    }
}

#[inline]
fn norm(a: Point) -> f64 {
    (a.x * a.x + a.y * a.y).sqrt()
}

#[inline]
fn unit(a: Point) -> Point {
    let n = norm(a);
    if n > 0.0 {
        mul(a, 1.0 / n)
    } else {
        Point { x: 1.0, y: 0.0 }
    }
}

fn numbers_from(drawing: &str, i: &mut usize, out: &mut Vec<f64>) {
    out.clear();
    let bytes = drawing.as_bytes();
    while *i < bytes.len() {
        while *i < bytes.len() && bytes[*i] == b' ' {
            *i += 1;
        }
        if *i >= bytes.len() {
            break;
        }
        let c = bytes[*i];
        if !matches!(c, b'-' | b'+' | b'.' | b'0'..=b'9') {
            break;
        }
        let end = drawing[*i..].find(' ').map_or(bytes.len(), |rel| *i + rel);
        let token = &drawing[*i..end];
        let trimmed = token.strip_prefix('+').unwrap_or(token);
        let v = parse_f64_prefix(trimmed).map_or(0.0, |(val, _)| val);
        out.push(v);
        *i = end;
    }
}

fn tag_name(tag: &str) -> &str {
    let bytes = tag.as_bytes();
    let mut i = 1;
    if i < bytes.len() && (b'1'..=b'4').contains(&bytes[i]) {
        i += 1;
    }
    let mut end = i;
    while end < bytes.len() && bytes[end].is_ascii_lowercase() {
        end += 1;
    }
    if i <= bytes.len() && end <= bytes.len() {
        &tag[i..end]
    } else {
        ""
    }
}

fn positional(name: &str, drop_rotation: bool) -> bool {
    if matches!(name, "pos" | "move" | "an" | "a" | "org" | "clip" | "iclip") {
        return true;
    }
    drop_rotation && matches!(name, "frz" | "fr")
}

fn format_number(value: f64) -> String {
    let mut s = format!("{value:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".to_owned() } else { s }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub at: Point,
    pub tangent: Point,
}

#[derive(Clone, Debug)]
struct Segment {
    p: [Point; 4],
    cubic: bool,
    start: f64,
    length: f64,
    table: [f64; TABLE_STEPS + 1],
}

#[derive(Clone, Debug, Default)]
pub struct Path {
    segments: Vec<Segment>,
    pen: Option<Point>,
    length: f64,
}

impl Path {
    pub fn from_drawing(drawing: &str, divisor: f64) -> Self {
        let mut path = Self::default();
        let k = if divisor > 0.0 { 1.0 / divisor } else { 1.0 };
        let bytes = drawing.as_bytes();
        let mut i = 0;
        let mut command: u8 = 0;
        let mut spline: Vec<Point> = Vec::new();
        let mut nums: Vec<f64> = Vec::new();
        let flush_spline = |path: &mut Self, spline: &mut Vec<Point>| {
            if !spline.is_empty() {
                path.spline_to(spline);
                spline.clear();
            }
        };
        while i < bytes.len() {
            let c = bytes[i];
            if c == b' ' {
                i += 1;
                continue;
            }
            if c.is_ascii_lowercase() {
                if command == b's' && c != b'p' {
                    flush_spline(&mut path, &mut spline);
                }
                command = c;
                i += 1;
                continue;
            }
            numbers_from(drawing, &mut i, &mut nums);
            if nums.is_empty() {
                i += 1;
                continue;
            }
            let pt = |at: usize| Point {
                x: nums[at] * k,
                y: nums[at + 1] * k,
            };
            match command {
                b'm' | b'n' => {
                    let mut at = 0;
                    while at + 1 < nums.len() {
                        path.move_to(pt(at));
                        at += 2;
                    }
                }
                b'l' => {
                    let mut at = 0;
                    while at + 1 < nums.len() {
                        path.line_to(pt(at));
                        at += 2;
                    }
                }
                b'b' => {
                    let mut at = 0;
                    while at + 5 < nums.len() {
                        path.cubic_to(pt(at), pt(at + 2), pt(at + 4));
                        at += 6;
                    }
                }
                b's' | b'p' => {
                    let mut at = 0;
                    while at + 1 < nums.len() {
                        spline.push(pt(at));
                        at += 2;
                    }
                }
                _ => {}
            }
        }
        flush_spline(&mut path, &mut spline);
        path
    }

    pub fn move_to(&mut self, at: Point) {
        self.pen = Some(at);
    }

    pub fn line_to(&mut self, to: Point) {
        let Some(pen) = self.pen else {
            self.pen = Some(to);
            return;
        };
        self.push(Segment {
            p: [pen, pen, to, to],
            cubic: false,
            start: 0.0,
            length: 0.0,
            table: [0.0; TABLE_STEPS + 1],
        });
    }

    pub fn cubic_to(&mut self, c1: Point, c2: Point, to: Point) {
        let Some(pen) = self.pen else {
            self.pen = Some(to);
            return;
        };
        self.push(Segment {
            p: [pen, c1, c2, to],
            cubic: true,
            start: 0.0,
            length: 0.0,
            table: [0.0; TABLE_STEPS + 1],
        });
    }

    pub fn spline_to(&mut self, points: &[Point]) {
        let mut control = Vec::with_capacity(points.len() + usize::from(self.pen.is_some()));
        if let Some(pen) = self.pen {
            control.push(pen);
        }
        control.extend_from_slice(points);
        if control.len() < 4 {
            return;
        }
        for s in 0..(control.len() - 3) {
            let p0 = control[s];
            let p1 = control[s + 1];
            let p2 = control[s + 2];
            let p3 = control[s + 3];
            if s == 0 {
                self.move_to(mul(add(add(p0, mul(p1, 4.0)), p2), 1.0 / 6.0));
            }
            self.cubic_to(
                mul(add(mul(p1, 2.0), p2), 1.0 / 3.0),
                mul(add(p1, mul(p2, 2.0)), 1.0 / 3.0),
                mul(add(add(p1, mul(p2, 4.0)), p3), 1.0 / 6.0),
            );
        }
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn length(&self) -> f64 {
        self.length
    }

    pub fn reversed(&self) -> Self {
        let mut out = Self::default();
        for seg in self.segments.iter().rev() {
            out.move_to(out.pen.unwrap_or(seg.p[3]));
            if seg.cubic {
                out.cubic_to(seg.p[2], seg.p[1], seg.p[0]);
            } else {
                out.line_to(seg.p[0]);
            }
        }
        out
    }

    fn push(&mut self, mut segment: Segment) {
        self.pen = Some(segment.p[3]);
        segment.start = self.length;
        if segment.cubic {
            for i in 1..=TABLE_STEPS {
                segment.table[i] = segment.table[i - 1]
                    + Self::arc_of(
                        &segment,
                        (i - 1) as f64 / TABLE_STEPS as f64,
                        i as f64 / TABLE_STEPS as f64,
                    );
            }
            segment.length = segment.table[TABLE_STEPS];
        } else {
            segment.length = norm(sub(segment.p[3], segment.p[0]));
        }
        if segment.length <= 0.0 {
            return;
        }
        self.length += segment.length;
        self.segments.push(segment);
    }

    #[inline]
    fn point_of(s: &Segment, t: f64) -> Point {
        if !s.cubic {
            return add(s.p[0], mul(sub(s.p[3], s.p[0]), t));
        }
        let u = 1.0 - t;
        add(
            add(mul(s.p[0], u * u * u), mul(s.p[1], 3.0 * t * u * u)),
            add(mul(s.p[2], 3.0 * t * t * u), mul(s.p[3], t * t * t)),
        )
    }

    #[inline]
    fn derivative_of(s: &Segment, t: f64) -> Point {
        if !s.cubic {
            return sub(s.p[3], s.p[0]);
        }
        let u = 1.0 - t;
        let d = add(
            add(
                mul(sub(s.p[1], s.p[0]), 3.0 * u * u),
                mul(sub(s.p[2], s.p[1]), 6.0 * u * t),
            ),
            mul(sub(s.p[3], s.p[2]), 3.0 * t * t),
        );
        if norm(d) > 1e-9 {
            return d;
        }
        if t < 0.5 {
            if s.p[2] == s.p[0] {
                sub(s.p[3], s.p[0])
            } else {
                sub(s.p[2], s.p[0])
            }
        } else if s.p[1] == s.p[3] {
            sub(s.p[3], s.p[0])
        } else {
            sub(s.p[3], s.p[1])
        }
    }

    #[inline]
    fn arc_of(s: &Segment, from: f64, to: f64) -> f64 {
        let half = (to - from) / 2.0;
        let mid = (to + from) / 2.0;
        let mut sum = 0.0;
        for i in 0..GAUSS_X.len() {
            sum += GAUSS_W[i] * norm(Self::derivative_of(s, mid + half * GAUSS_X[i]));
        }
        sum * half
    }

    pub fn at(&self, s: f64) -> Sample {
        if self.segments.is_empty() {
            return Sample::default();
        }
        if s <= 0.0 {
            let first = &self.segments[0];
            let d = Self::derivative_of(first, 0.0);
            return Sample {
                at: add(first.p[0], mul(unit(d), s)),
                tangent: d,
            };
        }
        if s >= self.length {
            let last = self.segments.last().unwrap();
            let d = Self::derivative_of(last, 1.0);
            return Sample {
                at: add(last.p[3], mul(unit(d), s - self.length)),
                tangent: d,
            };
        }
        let seg_idx = self
            .segments
            .partition_point(|seg| seg.start <= s)
            .saturating_sub(1);
        let seg = &self.segments[seg_idx];
        let local = s - seg.start;
        if !seg.cubic {
            let t = local / seg.length;
            return Sample {
                at: Self::point_of(seg, t),
                tangent: Self::derivative_of(seg, t),
            };
        }
        let cell = seg.table.partition_point(|&v| v <= local);
        let i = cell.saturating_sub(1).min(TABLE_STEPS - 1);
        let cell_start = i as f64 / TABLE_STEPS as f64;
        let mut lo = cell_start;
        let mut hi = (i + 1) as f64 / TABLE_STEPS as f64;
        let mut t =
            lo + (hi - lo) * (local - seg.table[i]) / (seg.table[i + 1] - seg.table[i]).max(1e-12);
        for _ in 0..30 {
            let error = seg.table[i] + Self::arc_of(seg, cell_start, t) - local;
            if error.abs() < 1e-10 {
                break;
            }
            if error > 0.0 {
                hi = t;
            } else {
                lo = t;
            }
            let speed = norm(Self::derivative_of(seg, t));
            let next = if speed > 0.0 {
                t - error / speed
            } else {
                (lo + hi) / 2.0
            };
            t = if next > lo && next < hi {
                next
            } else {
                (lo + hi) / 2.0
            };
        }
        Sample {
            at: Self::point_of(seg, t),
            tangent: Self::derivative_of(seg, t),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    pub tags: String,
    pub text: String,
    pub width: f64,
    pub space: bool,
}

pub fn units(text: &str, mut measure: impl FnMut(&str) -> f64, drop_rotation: bool) -> Vec<Unit> {
    let mut out = Vec::new();
    let mut tags = String::new();
    let mut raw_buf = String::new();
    for piece in parse_text_pieces(text) {
        if piece.block {
            for tag in &piece.tags {
                if tag.starts_with('\\') && !positional(tag_name(tag), drop_rotation) {
                    tags.push_str(tag);
                }
            }
            continue;
        }
        let text_str = piece.text.as_str();
        let bytes = text_str.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'\\'
                && at + 1 < bytes.len()
                && matches!(bytes[at + 1], b'N' | b'n' | b'h')
            {
                let w = if tags.is_empty() {
                    measure(" ")
                } else {
                    raw_buf.clear();
                    raw_buf.push('{');
                    raw_buf.push_str(&tags);
                    raw_buf.push_str("} ");
                    measure(&raw_buf)
                };
                out.push(Unit {
                    tags: tags.clone(),
                    text: " ".to_owned(),
                    width: w,
                    space: true,
                });
                at += 2;
                continue;
            }
            if bytes[at] == b' ' {
                let w = if tags.is_empty() {
                    measure(" ")
                } else {
                    raw_buf.clear();
                    raw_buf.push('{');
                    raw_buf.push_str(&tags);
                    raw_buf.push_str("} ");
                    measure(&raw_buf)
                };
                out.push(Unit {
                    tags: tags.clone(),
                    text: " ".to_owned(),
                    width: w,
                    space: true,
                });
                at += 1;
                continue;
            }
            let next_len = text_str[at..].graphemes(true).next().map_or(1, str::len);
            let shown = &text_str[at..at + next_len];
            let w = if tags.is_empty() {
                measure(shown)
            } else {
                raw_buf.clear();
                raw_buf.push('{');
                raw_buf.push_str(&tags);
                raw_buf.push('}');
                raw_buf.push_str(shown);
                measure(&raw_buf)
            };
            out.push(Unit {
                tags: tags.clone(),
                text: shown.to_owned(),
                width: w,
                space: false,
            });
            at += next_len;
        }
    }
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(usize)]
pub enum Align {
    #[default]
    Left = 0,
    Centre = 1,
    Right = 2,
    Spread = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub align: Align,
    pub offset: f64,
    pub reverse: bool,
    pub rotate: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            align: Align::Left,
            offset: 0.0,
            reverse: false,
            rotate: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placed {
    pub unit: usize,
    pub at: Point,
    pub rotation: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub glyphs: Vec<Placed>,
    pub width: f64,
    pub overflow: f64,
}

pub fn place(path: &Path, units: &[Unit], options: &Options, slide: Option<f64>) -> Layout {
    let mut out = Layout::default();
    for u in units {
        out.width += u.width;
    }
    let reversed_storage;
    let walked = if options.reverse && slide.is_none() {
        reversed_storage = path.reversed();
        &reversed_storage
    } else {
        path
    };
    let length = walked.length();
    let room = length - out.width;
    let mut start = options.offset;
    let mut gap = 0.0;
    if let Some(s) = slide {
        let frac = if options.reverse { 1.0 - s } else { s }.clamp(0.0, 1.0);
        start = options.offset + frac * room;
    } else if options.align == Align::Centre {
        start = room / 2.0 + options.offset;
    } else if options.align == Align::Right {
        start = room - options.offset;
    } else if options.align == Align::Spread && units.len() > 1 {
        gap = ((length - options.offset - out.width) / (units.len() - 1) as f64).max(0.0);
    }
    out.glyphs.reserve(units.len());
    let mut d = start;
    for (i, u) in units.iter().enumerate() {
        if !u.space {
            let sample = walked.at(d + u.width / 2.0);
            let mut theta = (sample.tangent.y / sample.tangent.x).exact_atan();
            if sample.tangent.x < 0.0 {
                theta += PI;
            }
            out.glyphs.push(Placed {
                unit: i,
                at: sample.at,
                rotation: if options.rotate {
                    -theta * 180.0 / PI
                } else {
                    0.0
                },
            });
        }
        d += u.width + if i + 1 < units.len() { gap } else { 0.0 };
    }
    out.overflow = 0.0_f64.max(d - length).max(-start);
    out
}

pub fn glyph_text(unit: &Unit, placed: &Placed, rotate: bool) -> String {
    let mut out = format!(
        "{{{}\\an2\\pos({},{})",
        unit.tags,
        format_number(placed.at.x),
        format_number(placed.at.y)
    );
    if rotate {
        out.push_str("\\frz");
        out.push_str(&format_number(placed.rotation));
    }
    out.push('}');
    out.push_str(&unit.text);
    out
}

pub fn slide_steps(frames: i32, every: i32) -> i32 {
    if frames <= 0 {
        return 0;
    }
    let every = every.max(1);
    (frames + every - 1) / every
}
