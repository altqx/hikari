// The quad's maths port arch1t3cht's Aegisub perspective tool, under its licence:
//
// Copyright (c) 2022, arch1t3cht <arch1t3cht@gmail.com>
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

use hikari_cmath_sys::ExactMaths;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::PI;
use std::rc::Rc;

use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_seams::TextMeasurePort;
use hikari_subtitle::{Extradata, Line, LineId, LineVisibility};

use crate::script::{draw_circle, draw_dashed_line, draw_rect};
use crate::style::{StyleValues, decode_styles};
use crate::tools::{
    Family, Key, NamedHandle, Overlay, OverlayLine, Pointer, PointerButton, PointerKind,
    PointerShape, ToolOption, ToolOptionKind, ToolValue, ValueEdit, VisualHost, VisualTool,
    family_info, is_arrow_key, nudge_direction, parse_value, unit_of,
};
use crate::transform::{self, Context};
use crate::view::{PointF, VideoView};

pub type Quad = [PointF; 4];

pub const PLANE_KEY: &[u8] = b"_aegi_perspective_ambient_plane";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub pos: PointF,
    pub org: PointF,
    pub frx: f64,
    pub fry: f64,
    pub frz: f64,
    pub fax: f64,
    pub fay: f64,
    pub fscx: f64,
    pub fscy: f64,
    pub bord: PointF,
    pub shad: PointF,
    pub an: i32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            pos: PointF::new(0.0, 0.0),
            org: PointF::new(0.0, 0.0),
            frx: 0.0,
            fry: 0.0,
            frz: 0.0,
            fax: 0.0,
            fay: 0.0,
            fscx: 100.0,
            fscy: 100.0,
            bord: PointF::new(0.0, 0.0),
            shad: PointF::new(0.0, 0.0),
            an: 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxRect {
    pub top_left: PointF,
    pub bottom_right: PointF,
    pub line_height: f64,
}

impl Default for BoxRect {
    fn default() -> Self {
        Self {
            top_left: PointF::new(0.0, 0.0),
            bottom_right: PointF::new(0.0, 0.0),
            line_height: -1.0,
        }
    }
}

impl BoxRect {
    pub fn width(&self) -> f64 {
        f64::from(self.bottom_right.x) - f64::from(self.top_left.x)
    }

    pub fn height(&self) -> f64 {
        f64::from(self.bottom_right.y) - f64::from(self.top_left.y)
    }

    pub fn layout_height(&self) -> f64 {
        if self.line_height >= 0.0 {
            self.line_height
        } else {
            self.height()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum OrgMode {
    #[default]
    Center = 0,
    NoFax = 1,
    Keep = 2,
}

pub type LeasedFn<'a> = &'a dyn Fn(&str) -> bool;
pub type FallsBackFn<'a> = &'a dyn Fn(&str, bool, bool, &str) -> bool;

#[derive(Clone, Copy, Default)]
pub struct TextMeasure<'a> {
    pub port: Option<&'a dyn TextMeasurePort>,
    pub leased: Option<LeasedFn<'a>>,
    pub falls_back_to_leased: Option<FallsBackFn<'a>>,
}

#[derive(Clone, Copy, Default)]
pub struct Reader<'a> {
    pub document: Option<&'a SubtitleDocument>,
    pub width: i32,
    pub height: i32,
    pub time_ms: Option<i64>,
    pub measure: TextMeasure<'a>,
    pub ignore_filtered: bool,
    pub session: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineState {
    pub transform: Transform,
    pub box_rect: BoxRect,
    pub has_move: bool,
    pub move_pts: [f64; 4],
    pub move_times: String,
    pub stacks: bool,
    pub own_org: bool,
}

const DEG: f64 = 180.0 / PI;
const MAX_STYLE_BYTES: usize = 64 * 1024;
const MAX_PARSED: usize = 512 * 1024;

#[derive(Clone, Copy, Default)]
struct V2 {
    x: f64,
    y: f64,
}

impl V2 {
    const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
    fn mul(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k)
    }
    fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y
    }
}

fn v2(p: PointF) -> V2 {
    V2::new(f64::from(p.x), f64::from(p.y))
}

fn pf(p: V2) -> PointF {
    PointF::new(p.x as f32, p.y as f32)
}

#[derive(Clone, Copy, Default)]
struct V3 {
    x: f64,
    y: f64,
    z: f64,
}

impl V3 {
    const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    fn mul(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }
    fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
}

// libass's turns (calc_transform_matrix): \frz and \frx with -sin, \fry with sin, about the origin.
fn turn_z(p: V3, frz: f64) -> V3 {
    let c = frz.exact_cos();
    let s = -frz.exact_sin();
    V3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z)
}

fn turn_x(p: V3, frx: f64) -> V3 {
    let c = frx.exact_cos();
    let s = -frx.exact_sin();
    V3::new(p.x, p.y * c - p.z * s, p.y * s + p.z * c)
}

fn turn_y(p: V3, fry: f64) -> V3 {
    let c = fry.exact_cos();
    let s = fry.exact_sin();
    V3::new(p.x * c - p.z * s, p.y, p.x * s + p.z * c)
}

fn solve2x2(
    mut a11: f64,
    mut a12: f64,
    mut a21: f64,
    mut a22: f64,
    mut b1: f64,
    mut b2: f64,
) -> (f64, f64) {
    if a11.abs() < a21.abs() {
        std::mem::swap(&mut b1, &mut b2);
        std::mem::swap(&mut a11, &mut a21);
        std::mem::swap(&mut a12, &mut a22);
    }
    a21 /= a11;
    a22 -= a21 * a12;
    let z1 = b1;
    let z2 = b2 - a21 * z1;
    let x2 = z2 / a22;
    let x1 = (z1 - a12 * x2) / a11;
    (x1, x2)
}

type M3 = [[f64; 3]; 3];

fn unit_to_quad(q: &Quad) -> M3 {
    let (x0, y0) = (f64::from(q[0].x), f64::from(q[0].y));
    let (x1, y1) = (f64::from(q[1].x), f64::from(q[1].y));
    let (x2, y2) = (f64::from(q[2].x), f64::from(q[2].y));
    let (x3, y3) = (f64::from(q[3].x), f64::from(q[3].y));
    let sx = x0 - x1 + x2 - x3;
    let sy = y0 - y1 + y2 - y3;
    let dx1 = x1 - x2;
    let dx2 = x3 - x2;
    let dy1 = y1 - y2;
    let dy2 = y3 - y2;
    let den = dx1 * dy2 - dx2 * dy1;
    let g = (sx * dy2 - dx2 * sy) / den;
    let h = (dx1 * sy - sx * dy1) / den;
    [
        [x1 - x0 + g * x1, x3 - x0 + h * x3, x0],
        [y1 - y0 + g * y1, y3 - y0 + h * y3, y0],
        [g, h, 1.0],
    ]
}

fn apply_m3(m: &M3, p: V2) -> V2 {
    let w = m[2][0] * p.x + m[2][1] * p.y + m[2][2];
    V2::new(
        (m[0][0] * p.x + m[0][1] * p.y + m[0][2]) / w,
        (m[1][0] * p.x + m[1][1] * p.y + m[1][2]) / w,
    )
}

fn inverse_m3(m: &M3) -> M3 {
    let (a, b, c) = (m[0][0], m[0][1], m[0][2]);
    let (d, e, f) = (m[1][0], m[1][1], m[1][2]);
    let (g, h, i) = (m[2][0], m[2][1], m[2][2]);
    let ca = e * i - f * h;
    let cb = -(d * i - f * g);
    let cc = d * h - e * g;
    let det = a * ca + b * cb + c * cc;
    [
        [ca / det, -(b * i - c * h) / det, (b * f - c * e) / det],
        [cb / det, (a * i - c * g) / det, -(a * f - c * d) / det],
        [cc / det, -(a * h - b * g) / det, (a * e - b * d) / det],
    ]
}

pub fn extradata_value<'a>(extra: &'a [Extradata], key: &[u8]) -> Option<&'a [u8]> {
    extra
        .iter()
        .rev()
        .find(|e| e.key == key)
        .map(|e| e.value.as_slice())
}

pub fn with_extradata(mut extra: Vec<Extradata>, key: &[u8], value: Vec<u8>) -> Vec<Extradata> {
    if extra.iter().filter(|e| e.key == key).count() == 1
        && extra
            .last()
            .is_some_and(|e| e.key == key && e.value == value)
    {
        return extra;
    }
    extra.retain(|e| e.key != key);
    extra.push(Extradata {
        key: key.to_vec(),
        value,
    });
    extra
}

fn parse_strtod_prefix(s: &str) -> Option<(f64, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    let d0 = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - d0;
    let mut frac_digits = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let f0 = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - f0;
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let save = i;
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let e0 = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == e0 {
            i = save;
        }
    }
    let token = s[start..i].strip_prefix('+').unwrap_or(&s[start..i]);
    let v: f64 = token.parse().ok()?;
    Some((v, i))
}

fn number(s: &str) -> Option<f64> {
    let s = s.trim_start_matches(' ');
    let (v, _) = parse_strtod_prefix(s)?;
    v.is_finite().then_some(v)
}

fn trim_end(s: &str) -> &str {
    s.trim_end_matches([' ', '\t'])
}

fn arguments(mut value: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let Some(rest) = value.strip_prefix('(') else {
        return out;
    };
    value = rest;
    if let Some(close) = value.find(')') {
        value = &value[..close];
    }
    loop {
        value = value.trim_start_matches([' ', '\t']);
        let comma = value
            .find([',', '\\'])
            .filter(|&pos| value.as_bytes()[pos] != b'\\');
        let part = match comma {
            Some(c) => trim_end(&value[..c]),
            None => trim_end(value),
        };
        if !part.is_empty() {
            out.push(number(part).unwrap_or(f64::NAN));
        }
        match comma {
            Some(c) => value = &value[c + 1..],
            None => break,
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Tag<'a> {
    name: &'a str,
    value: &'a str,
    from: usize,
    to: usize,
}

const NAMES: &[&str] = &[
    "xbord", "ybord", "xshad", "yshad", "fscx", "fscy", "bord", "shad", "move", "pos", "org",
    "frx", "fry", "frz", "fax", "fay", "an", "fr", "fs", "fn", "p", "a", "t", "r", "q", "fsp", "b",
    "i", "pbo", "fsc",
];

const OUTLINE_TAGS: &[&str] = &["bord", "xbord", "ybord", "shad", "xshad", "yshad"];

fn name_of(token: &str) -> &'static str {
    for &name in NAMES {
        let Some(rest) = token.strip_prefix(name) else {
            continue;
        };
        if matches!(name, "move" | "pos" | "org" | "t") {
            if rest.starts_with('(') {
                return name;
            }
            continue;
        }
        if matches!(name, "fn" | "r") {
            return name;
        }
        if rest
            .as_bytes()
            .first()
            .is_none_or(|b| !b.is_ascii_alphabetic())
        {
            return name;
        }
    }
    ""
}

fn tags_of(block: &str) -> Vec<Tag<'_>> {
    let mut out = Vec::new();
    let bytes = block.as_bytes();
    let Some(mut i) = block.find('\\') else {
        return out;
    };
    while i < bytes.len() {
        let mut j = i + 1;
        let mut depth = 0i32;
        while j < bytes.len() {
            let c = bytes[j];
            if c == b'(' {
                depth += 1;
            } else if c == b')' && depth > 0 {
                depth -= 1;
            } else if c == b'\\' && depth == 0 {
                break;
            }
            j += 1;
        }
        let mut token = &block[i + 1..j];
        token = token.trim_start_matches([' ', '\t']);
        let name = name_of(token);
        out.push(Tag {
            name,
            value: &token[name.len()..],
            from: i,
            to: j,
        });
        i = j;
    }
    out
}

fn brace_escape(bytes: &[u8], i: usize) -> bool {
    bytes[i] == b'\\' && i + 1 < bytes.len() && (bytes[i + 1] == b'{' || bytes[i + 1] == b'}')
}

fn blocks_of(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if brace_escape(bytes, i) {
            i += 2;
        } else if bytes[i] == b'{' {
            let Some(rel) = text[i..].find('}') else {
                break;
            };
            let close = i + rel;
            out.push((i, close));
            i = close + 1;
        } else {
            i += 1;
        }
    }
    out
}

fn positional(tag: &Tag<'_>) -> Option<Vec<f64>> {
    let mut a = arguments(tag.value);
    let fits = if tag.name == "move" {
        a.len() == 4 || a.len() == 6
    } else {
        a.len() == 2
    };
    if !fits {
        return None;
    }
    for v in &mut a {
        if !v.is_finite() {
            *v = 0.0;
        }
    }
    Some(a)
}

fn tail_of<'a>(tag: &Tag<'a>) -> &'a str {
    let v = tag.value;
    if v.starts_with('(') {
        return v.find(')').map_or("", |close| &v[close + 1..]);
    }
    let bytes = v.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let consumed = parse_strtod_prefix(&v[i..]).map_or(0, |(_, len)| len);
    &v[i + consumed..]
}

fn fmt(v: f64, precision: usize) -> String {
    let mut s = format!("{v:.precision$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { "0".to_owned() } else { s }
}

fn alignment_of_a(mut a: i32) -> i32 {
    if (a & 3) == 0 {
        a = 5;
    }
    let h = a & 3;
    if (a & 4) != 0 {
        return h + 6;
    }
    if (a & 8) != 0 {
        return h + 3;
    }
    h
}

fn anchor_shift(an: i32) -> PointF {
    let h = if an % 3 == 0 {
        1.0
    } else if an % 3 == 2 {
        0.5
    } else {
        0.0
    };
    let v = if an <= 3 {
        1.0
    } else if an <= 6 {
        0.5
    } else {
        0.0
    };
    PointF::new(h, v)
}

pub fn screen_z(script_height: i32, layout_height: i32) -> f64 {
    if script_height <= 0 || layout_height <= 0 {
        return 312.5;
    }
    312.5 * f64::from(script_height) / f64::from(layout_height)
}

pub fn text_to_quad(t: &Transform, b: &BoxRect, z: f64) -> Quad {
    let shift = anchor_shift(t.an);
    let w = b.width();
    let h = b.layout_height();
    let corners = [
        V2::new(f64::from(b.top_left.x), f64::from(b.top_left.y)),
        V2::new(f64::from(b.bottom_right.x), f64::from(b.top_left.y)),
        V2::new(f64::from(b.bottom_right.x), f64::from(b.bottom_right.y)),
        V2::new(f64::from(b.top_left.x), f64::from(b.bottom_right.y)),
    ];
    let mut out = [PointF::default(); 4];
    for i in 0..4 {
        let mut p = corners[i];
        p = V2::new(p.x + p.y * t.fax, p.x * t.fay + p.y);
        p = p.add(V2::new(-w * f64::from(shift.x), -h * f64::from(shift.y)));
        p = V2::new(p.x * t.fscx / 100.0, p.y * t.fscy / 100.0);
        p = p.add(v2(t.pos)).sub(v2(t.org));
        let mut q = V3::new(p.x, p.y, 0.0);
        q = turn_z(q, t.frz / DEG);
        q = turn_x(q, t.frx / DEG);
        q = turn_y(q, t.fry / DEG);
        let k = z / (q.z + z);
        out[i] = pf(V2::new(q.x * k, q.y * k).add(v2(t.org)));
    }
    out
}

pub fn shown_position(t: &Transform, z: f64) -> PointF {
    let p = v2(t.pos).sub(v2(t.org));
    let q = turn_y(
        turn_x(turn_z(V3::new(p.x, p.y, 0.0), t.frz / DEG), t.frx / DEG),
        t.fry / DEG,
    );
    let k = z / (q.z + z);
    pf(V2::new(q.x * k, q.y * k).add(v2(t.org)))
}

pub fn centre(q: &Quad) -> PointF {
    let d1 = v2(q[2]).sub(v2(q[0]));
    let d2 = v2(q[1]).sub(v2(q[3]));
    let b = v2(q[3]).sub(v2(q[0]));
    let (la1, _) = solve2x2(d1.x, d2.x, d1.y, d2.y, b.x, b.y);
    pf(v2(q[0]).add(d1.mul(la1)))
}

pub fn convex(q: &Quad) -> bool {
    let d1 = v2(q[2]).sub(v2(q[0]));
    let d2 = v2(q[1]).sub(v2(q[3]));
    let b = v2(q[3]).sub(v2(q[0]));
    let (la1, la2) = solve2x2(d1.x, d2.x, d1.y, d2.y, b.x, b.y);
    if !la1.is_finite() || !la2.is_finite() {
        return false;
    }
    la1 > 0.0 && la1 < 1.0 && -la2 > 0.0 && -la2 < 1.0
}

pub fn plane_value(quad: &Quad) -> Vec<u8> {
    let mut out = String::new();
    for corner in quad {
        if !out.is_empty() {
            out.push('|');
        }
        let x = f64::from(corner.x);
        let y = f64::from(corner.y);
        if !x.is_finite() || !y.is_finite() {
            return Vec::new();
        }
        out.push_str(&format!("{x:.2};{y:.2}"));
    }
    out.into_bytes()
}

pub fn parse_plane(value: &[u8]) -> Option<Quad> {
    let text = std::str::from_utf8(value).ok()?;
    let mut quad = [PointF::default(); 4];
    let mut from = 0;
    for (i, slot) in quad.iter_mut().enumerate() {
        let to = if i + 1 < 4 {
            from + text[from..].find('|')?
        } else {
            text.len()
        };
        let pair = &text[from..to];
        let semi = pair.find(';')?;
        if pair[semi + 1..].contains(';') {
            return None;
        }
        let x_str = &pair[..semi];
        let y_str = &pair[semi + 1..];
        if x_str.is_empty() || y_str.is_empty() || x_str.starts_with('+') || y_str.starts_with('+')
        {
            return None;
        }
        let x: f64 = x_str.parse().ok()?;
        let y: f64 = y_str.parse().ok()?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        *slot = PointF::new(x as f32, y as f32);
        from = to + 1;
    }
    Some(quad)
}

pub fn to_uv(quad: &Quad, xy: PointF) -> PointF {
    pf(apply_m3(&inverse_m3(&unit_to_quad(quad)), v2(xy)))
}

pub fn from_uv(quad: &Quad, uv: PointF) -> PointF {
    pf(apply_m3(&unit_to_quad(quad), v2(uv)))
}

pub fn sub_quad(quad: &Quad, a: PointF, b: PointF) -> Quad {
    let m = unit_to_quad(quad);
    let ax = f64::from(a.x);
    let ay = f64::from(a.y);
    let bx = f64::from(b.x);
    let by = f64::from(b.y);
    [
        pf(apply_m3(&m, V2::new(ax, ay))),
        pf(apply_m3(&m, V2::new(bx, ay))),
        pf(apply_m3(&m, V2::new(bx, by))),
        pf(apply_m3(&m, V2::new(ax, by))),
    ]
}

pub fn plane_holds(inner: &Quad, c1: PointF, c2: PointF) -> bool {
    if !c1.x.is_finite()
        || !c1.y.is_finite()
        || !c2.x.is_finite()
        || !c2.y.is_finite()
        || !(c1.x < c2.x && c1.y < c2.y)
    {
        return false;
    }
    let a = PointF::new(-c1.x / (c2.x - c1.x), -c1.y / (c2.y - c1.y));
    let b = PointF::new((1.0 - c1.x) / (c2.x - c1.x), (1.0 - c1.y) / (c2.y - c1.y));
    // MUST KILL: magic 0.01 floor on the projective divisor at the outer corners
    let m = unit_to_quad(inner);
    let w = |u: f64, v: f64| m[2][0] * u + m[2][1] * v + m[2][2];
    let mid = w(0.5, 0.5);
    let corners = [
        V2::new(f64::from(a.x), f64::from(a.y)),
        V2::new(f64::from(b.x), f64::from(a.y)),
        V2::new(f64::from(b.x), f64::from(b.y)),
        V2::new(f64::from(a.x), f64::from(b.y)),
    ];
    for p in corners {
        let ratio = w(p.x, p.y) / mid;
        if !ratio.is_finite() || ratio <= 0.01 {
            return false;
        }
    }
    let outer = sub_quad(inner, a, b);
    for p in outer {
        if !p.x.is_finite() || !p.y.is_finite() {
            return false;
        }
    }
    convex(&outer)
}

pub fn quad_to_transform(
    quad: &Quad,
    b: &BoxRect,
    mode: OrgMode,
    from: &Transform,
    f: f64,
) -> Option<Transform> {
    let mut q0 = v2(quad[0]);
    let mut q1 = v2(quad[1]);
    let mut q2 = v2(quad[2]);
    let mut q3 = v2(quad[3]);

    let diag = q2.sub(q0);
    let side2 = q1.sub(q2);
    let side3 = q3.sub(q2);
    let (z1, z3) = solve2x2(side2.x, side3.x, side2.y, side3.y, -diag.x, -diag.y);

    let midpoint = v2(centre(quad));
    let mut org = v2(from.org);
    if mode == OrgMode::Center {
        org = midpoint;
    } else if mode == OrgMode::NoFax {
        let v1 = q1.sub(q0);
        let v3 = q3.sub(q0);
        let a = (1.0 - z1) * (1.0 - z3);
        let bv = v1.mul(z1).add(v3.mul(z3)).sub(v1.add(v3).mul(z1 * z3));
        let c = z1 * z3 * v1.dot(v3) + (z1 - 1.0) * (z3 - 1.0) * f * f;
        let mut tv = q0.sub(midpoint);
        if a == 0.0 {
            let bb = bv.dot(bv);
            if bb != 0.0 {
                tv = tv.add(bv.mul((c - tv.dot(bv)) / bb));
            }
        } else {
            let circle_centre = bv.mul(1.0 / (2.0 * a));
            let sqradius = (bv.dot(bv) / (4.0 * a) - c) / a;
            if sqradius <= 0.0 {
                tv = circle_centre;
            } else {
                let radius = sqradius.sqrt();
                let to_t = tv.sub(circle_centre);
                let len = to_t.dot(to_t).sqrt();
                tv = if len == 0.0 {
                    circle_centre.add(V2::new(radius, 0.0))
                } else {
                    circle_centre.add(to_t.mul(radius / len))
                };
            }
        }
        org = q0.sub(tv);
    }

    q0 = q0.sub(org);
    q1 = q1.sub(org);
    q2 = q2.sub(org);
    q3 = q3.sub(org);
    let mut r = [
        V3::new(q0.x, q0.y, f),
        V3::new(q1.x, q1.y, f).mul(z1),
        V3::new(q2.x, q2.y, f).mul(z1 + z3 - 1.0),
        V3::new(q3.x, q3.y, f).mul(z3),
    ];

    let side0 = r[1].sub(r[0]);
    let side1 = r[3].sub(r[0]);
    let (la0, la1) = solve2x2(side0.x, side1.x, side0.y, side1.y, -r[0].x, -r[0].y);
    let orgz = r[0].add(side0.mul(la0)).add(side1.mul(la1)).z;
    for p in &mut r {
        *p = p.mul(f / orgz).sub(V3::new(0.0, 0.0, f));
    }

    let mut n = r[1].sub(r[0]).cross(r[3].sub(r[0]));
    let mut fry = (-n.x / n.z).exact_atan();
    if n.z < 0.0 {
        fry += PI;
    }
    n = turn_y(n, -fry);
    let frx = (n.y / n.z).exact_atan();
    for p in &mut r {
        *p = turn_x(turn_y(*p, -fry), -frx);
    }
    let mut ab = r[1].sub(r[0]);
    let mut frz = (-ab.y / ab.x).exact_atan();
    if ab.x < 0.0 {
        frz += PI;
    }
    for p in &mut r {
        *p = turn_z(*p, -frz);
    }

    ab = r[1].sub(r[0]);
    let ad = r[3].sub(r[0]);
    let rawfax = ad.x / ad.y;
    let quadwidth = (ab.x * ab.x + ab.y * ab.y).sqrt();
    let quadheight = ad.y.abs();
    if !b.width().is_finite() || b.width() <= 0.0 || !b.height().is_finite() || b.height() <= 0.0 {
        return None;
    }
    let scalex = quadwidth / b.width();
    let scaley = quadheight / b.height();

    let mut t = *from;
    t.org = pf(org);
    t.frx = frx * DEG;
    t.fry = fry * DEG;
    t.frz = frz * DEG;
    t.fax = rawfax * scaley / scalex;
    t.fay = 0.0;
    t.fscx = 100.0 * scalex;
    t.fscy = 100.0 * scaley;
    let shift = anchor_shift(from.an);
    let start = V2::new(
        f64::from(b.top_left.x) + f64::from(b.top_left.y) * t.fax,
        f64::from(b.top_left.y),
    );
    t.pos = pf(org
        .add(V2::new(r[0].x, r[0].y))
        .sub(V2::new(scalex * start.x, scaley * start.y))
        .add(V2::new(
            quadwidth * f64::from(shift.x),
            scaley * b.layout_height() * f64::from(shift.y),
        )));
    let kx = if from.fscx != 0.0 {
        t.fscx / from.fscx
    } else {
        1.0
    };
    let ky = if from.fscy != 0.0 {
        t.fscy / from.fscy
    } else {
        1.0
    };
    t.bord = pf(V2::new(
        f64::from(from.bord.x) * kx,
        f64::from(from.bord.y) * ky,
    ));
    t.shad = pf(V2::new(
        f64::from(from.shad.x) * kx,
        f64::from(from.shad.y) * ky,
    ));

    let checks = [
        t.frx,
        t.fry,
        t.frz,
        t.fax,
        t.fscx,
        t.fscy,
        f64::from(t.pos.x),
        f64::from(t.pos.y),
        f64::from(t.org.x),
        f64::from(t.org.y),
        f64::from(t.bord.x),
        f64::from(t.bord.y),
        f64::from(t.shad.x),
        f64::from(t.shad.y),
    ];
    if checks.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(t)
}

struct Leading<'a> {
    tags: Vec<Tag<'a>>,
    drawing: &'a str,
    p: i32,
    pbo: f64,
    more: bool,
}

fn leading_of(text: &str) -> Leading<'_> {
    let mut out = Leading {
        tags: Vec::new(),
        drawing: "",
        p: 0,
        pbo: 0.0,
        more: false,
    };
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b'{' {
        let Some(rel) = text[i..].find('}') else {
            break;
        };
        let close = i + rel;
        out.tags.extend(tags_of(&text[i + 1..close]));
        i = close + 1;
    }
    for tag in &out.tags {
        if tag.name == "p" {
            out.p = number(tag.value).unwrap_or(0.0) as i32;
        } else if tag.name == "pbo" {
            out.pbo = number(tag.value).unwrap_or(0.0);
        }
    }
    if out.p > 0 {
        let end = text[i..].find('{').map(|rel| i + rel);
        out.drawing = match end {
            Some(e) => &text[i..e],
            None => &text[i..],
        };
        if let Some(e) = end {
            let rest = &text[e..];
            let mut k = 0;
            for (open, close) in blocks_of(rest) {
                if open != k {
                    break;
                }
                k = close + 1;
            }
            out.more = k < rest.len();
        }
    }
    out
}

fn style_bytes(s: &StyleValues) -> usize {
    s.name.len()
        + s.fontname.len()
        + s.fontsize.len()
        + s.scale_x.len()
        + s.scale_y.len()
        + s.spacing.len()
        + s.angle.len()
        + s.outline_width.len()
        + s.shadow.len()
        + s.alignment.len()
        + s.margin_left.len()
        + s.margin_right.len()
        + s.margin_vertical.len()
        + s.encoding.len()
}

#[derive(Default)]
pub struct DecodedStyles {
    all: Vec<StyleValues>,
    oversized: HashSet<usize>,
    last: HashMap<Vec<u8>, usize>,
}

#[derive(Default)]
pub struct StyleCache {
    session: u64,
    revision: u64,
    document_addr: usize,
    decoded: Option<Rc<DecodedStyles>>,
}

impl StyleCache {
    pub fn get(&mut self, reader: &Reader<'_>) -> Rc<DecodedStyles> {
        let Some(document) = reader.document else {
            return Rc::new(DecodedStyles::default());
        };
        let addr = (document as *const SubtitleDocument) as usize;
        if let Some(ref cached) = self.decoded
            && self.session == reader.session
            && self.revision == reader.revision
            && self.document_addr == addr
        {
            return Rc::clone(cached);
        }
        let all = decode_styles(document);
        let mut oversized = HashSet::new();
        let mut last = HashMap::new();
        for (idx, s) in all.iter().enumerate() {
            if style_bytes(s) > MAX_STYLE_BYTES {
                oversized.insert(idx);
            }
            let key = if s.name.is_empty() {
                b"Default".to_vec()
            } else {
                s.name.clone()
            };
            last.insert(key, idx);
        }
        let decoded = Rc::new(DecodedStyles {
            all,
            oversized,
            last,
        });
        self.session = reader.session;
        self.revision = reader.revision;
        self.document_addr = addr;
        self.decoded = Some(Rc::clone(&decoded));
        decoded
    }
}

fn builtin_style() -> &'static StyleValues {
    static BUILTIN: std::sync::OnceLock<StyleValues> = std::sync::OnceLock::new();
    BUILTIN.get_or_init(|| StyleValues {
        name: b"Default".to_vec(),
        fontname: b"Arial".to_vec(),
        fontsize: b"18".to_vec(),
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        spacing: b"0".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"3".to_vec(),
        alignment: b"2".to_vec(),
        margin_left: b"20".to_vec(),
        margin_right: b"20".to_vec(),
        margin_vertical: b"20".to_vec(),
        complete: true,
        ..StyleValues::default()
    })
}

struct StyleIndex<'a> {
    decoded: &'a DecodedStyles,
}

impl<'a> StyleIndex<'a> {
    fn new(decoded: &'a DecodedStyles) -> Self {
        Self { decoded }
    }

    fn find_idx(&self, mut name: &[u8]) -> Option<usize> {
        while let Some(rest) = name.strip_prefix(b"*") {
            name = rest;
        }
        let is_default = name.eq_ignore_ascii_case(b"default");
        let lookup = if is_default {
            b"Default".as_slice()
        } else {
            name
        };
        if let Some(&idx) = self.decoded.last.get(lookup) {
            return Some(idx);
        }
        self.decoded.last.get(b"Default".as_slice()).copied()
    }

    fn find(&self, name: &[u8]) -> Option<&'a StyleValues> {
        self.find_idx(name).map(|i| &self.decoded.all[i])
    }

    fn line(&self, name: &[u8]) -> &'a StyleValues {
        self.find(name).unwrap_or_else(|| builtin_style())
    }

    fn idx_too_large(&self, idx: Option<usize>) -> bool {
        idx.is_some_and(|i| self.decoded.oversized.contains(&i))
    }

    fn reset_target(&self, name: &str) -> Option<(&'a StyleValues, Option<usize>)> {
        let name = trim_end(name);
        if name.is_empty() {
            return None;
        }
        let wanted = name.as_bytes();
        if let Some(&idx) = self.decoded.last.get(wanted) {
            return Some((&self.decoded.all[idx], Some(idx)));
        }
        if wanted == b"Default" {
            return Some((builtin_style(), None));
        }
        None
    }
}

fn after_last_reset(tags: &[Tag<'_>]) -> usize {
    let mut from = tags.len();
    while from > 0 && tags[from - 1].name != "r" {
        from -= 1;
    }
    from
}

fn animates_the_quad(tag: &Tag<'_>) -> bool {
    const STILL: &[&str] = &[
        "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "alpha", "blur", "be", "clip", "iclip", "c",
    ];
    if tag.name != "t" {
        return false;
    }
    let Some(first) = tag.value.find('\\') else {
        return false;
    };
    for inner in tags_of(&tag.value[first..]) {
        // MUST KILL: relies on NAMES holding none of STILL
        let still = inner.name.is_empty() && STILL.iter().any(|n| inner.value.starts_with(n));
        if !still {
            return true;
        }
    }
    false
}

fn animates_the_box(text: &str) -> bool {
    for (open, close) in blocks_of(text) {
        for tag in tags_of(&text[open + 1..close]) {
            if animates_the_quad(&tag) {
                return true;
            }
        }
    }
    false
}

fn rendered_size(document: Option<&SubtitleDocument>, line: &Line) -> usize {
    if transform::edits_translation(document, line) {
        line.translation().len()
    } else {
        line.text.len()
    }
}

struct MeasureBudget {
    rows: usize,
    shown: usize,
    drawn: usize,
    parsed: usize,
}

impl Default for MeasureBudget {
    fn default() -> Self {
        Self {
            rows: 64,
            shown: 4096,
            drawn: 256 * 1024,
            parsed: MAX_PARSED,
        }
    }
}

impl MeasureBudget {
    fn parse(&mut self, document: Option<&SubtitleDocument>, line: &Line) -> bool {
        let size = rendered_size(document, line);
        if size > self.parsed {
            return false;
        }
        self.parsed -= size;
        true
    }
}

fn drawing_number(code: &str, i: &mut usize) -> Option<f64> {
    let bytes = code.as_bytes();
    let mut k = *i;
    while k < bytes.len() && (bytes[k] == b' ' || (b'\t'..=b'\r').contains(&bytes[k])) {
        k += 1;
    }
    let number_start = k;
    if k < bytes.len() && (bytes[k] == b'-' || bytes[k] == b'+') {
        k += 1;
    }
    let mut digits = false;
    let mut point = false;
    while k < bytes.len() {
        if bytes[k].is_ascii_digit() {
            digits = true;
        } else if bytes[k] == b'.' && !point {
            point = true;
        } else {
            break;
        }
        k += 1;
    }
    if !digits {
        return None;
    }
    if k < bytes.len() && (bytes[k] == b'e' || bytes[k] == b'E') {
        let mut e = k + 1;
        if e < bytes.len() && (bytes[e] == b'-' || bytes[e] == b'+') {
            e += 1;
        }
        if e < bytes.len() && bytes[e].is_ascii_digit() {
            while e < bytes.len() && bytes[e].is_ascii_digit() {
                e += 1;
            }
            k = e;
        }
    }
    let start = if bytes[number_start] == b'+' {
        number_start + 1
    } else {
        number_start
    };
    let out = code[start..k].parse::<f64>().unwrap_or(0.0);
    *i = k;
    Some(out)
}

fn drawing_bounds(code: &str) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    let mut add = |x: f64, y: f64| match b {
        None => b = Some([x, y, x, y]),
        Some(ref mut bb) => {
            bb[0] = bb[0].min(x);
            bb[1] = bb[1].min(y);
            bb[2] = bb[2].max(x);
            bb[3] = bb[3].max(y);
        }
    };
    let point = |i: &mut usize| -> Option<(f64, f64)> {
        let mut k = *i;
        let x = drawing_number(code, &mut k)?;
        let y = drawing_number(code, &mut k)?;
        *i = k;
        Some((x, y))
    };
    let mut points = 0usize;
    let bytes = code.as_bytes();
    let mut root = false;
    let mut m_seen = false;
    let mut i = 0;
    while i < bytes.len() {
        let cmd = bytes[i];
        i += 1;
        let many =
            |i: &mut usize, batch: usize, points: &mut usize, add: &mut dyn FnMut(f64, f64)| {
                let mut buf = [(0.0_f64, 0.0_f64); 3];
                let mut n = 0;
                while *i < bytes.len()
                    && let Some((x, y)) = point(i)
                {
                    buf[n] = (x, y);
                    n += 1;
                    if n != batch {
                        continue;
                    }
                    for &(bx, by) in &buf[..n] {
                        add(bx, by);
                    }
                    *points += n;
                    n = 0;
                }
            };
        match cmd {
            b'm' | b'n' => {
                if cmd == b'm' {
                    m_seen = true;
                }
                if !root {
                    let Some((x, y)) = point(&mut i) else {
                        continue;
                    };
                    if !m_seen {
                        return None;
                    }
                    add(x, y);
                    points += 1;
                    root = true;
                }
                many(&mut i, 1, &mut points, &mut add);
            }
            b'l' => {
                if root {
                    many(&mut i, 1, &mut points, &mut add);
                }
            }
            b'b' => {
                if root {
                    many(&mut i, 3, &mut points, &mut add);
                }
            }
            b's' => {
                if !root {
                    continue;
                }
                let mut pts = [(0.0_f64, 0.0_f64); 3];
                let mut k = i;
                let mut three = true;
                for slot in &mut pts {
                    if let Some(p) = point(&mut k) {
                        *slot = p;
                    } else {
                        three = false;
                        break;
                    }
                }
                if !three {
                    for _ in 0..3 {
                        if point(&mut i).is_none() {
                            break;
                        }
                    }
                    continue;
                }
                i = k;
                for (px, py) in pts {
                    add(px, py);
                }
                points += 3;
                if points >= 3 {
                    many(&mut i, 1, &mut points, &mut add);
                }
            }
            b'p' if points >= 3 => {
                many(&mut i, 1, &mut points, &mut add);
            }
            _ => {}
        }
    }
    if root { b } else { None }
}

fn measure_box(
    reader: &Reader<'_>,
    styles: &StyleIndex<'_>,
    line: &Line,
    text: &str,
    style: &StyleValues,
    edited: bool,
    budget: &mut MeasureBudget,
) -> Option<BoxRect> {
    if animates_the_box(text) {
        return None;
    }
    let lead = leading_of(text);
    if lead.p > 0 {
        if lead.more || lead.drawing.len() > budget.drawn {
            return None;
        }
        budget.drawn -= lead.drawing.len();
        let k = 2_f64.powi(1 - lead.p);
        let bounds = drawing_bounds(lead.drawing)?;
        let minx = bounds[0] * k;
        let miny = bounds[1] * k;
        let maxx = bounds[2] * k;
        let maxy = bounds[3] * k;
        let height = maxy - miny;
        let pbo = lead.pbo * k;
        let dy = (pbo - height).max(0.0);
        let mut b = BoxRect {
            top_left: PointF::new(minx as f32, (miny + dy) as f32),
            bottom_right: PointF::new(maxx as f32, (maxy + dy) as f32),
            line_height: -1.0,
        };
        if pbo < 0.0 || pbo > height {
            b.line_height = (height - pbo).max(0.0) + pbo.max(0.0);
        }
        return Some(b);
    }
    let measure = reader.measure.port?;
    let from = after_last_reset(&lead.tags);
    let mut builtin = styles.find(&line.style).is_none();
    let mut current = style;
    if from > 0
        && let Some((reset, idx)) = styles.reset_target(lead.tags[from - 1].value)
    {
        current = reset;
        builtin = idx.is_none();
    }
    let style_spacing =
        || fmt(transform::style_number(&current.spacing, 0.0).max(0.0), 4).into_bytes();
    let mut s = current.clone();
    s.spacing = style_spacing();
    let mut size = transform::style_number(&current.fontsize, 0.0);
    let style_scale_x = transform::style_number(&current.scale_x, 100.0).max(0.0);
    let mut scale_x = style_scale_x;
    for tag in &lead.tags[from..] {
        let n = number(tag.value);
        match tag.name {
            "fsp" => {
                s.spacing = match n {
                    Some(v) => fmt(v, 4).into_bytes(),
                    None => style_spacing(),
                };
            }
            "b" => {
                let w = n.map_or(-1, |v| v as i32);
                if matches!(w, 0 | 1 | 400 | 700) {
                    s.bold = w == 1 || w == 700;
                    builtin = false;
                } else if w >= 100 {
                    return None;
                } else {
                    s.bold = current.bold;
                }
            }
            "i" => {
                let v = n.map_or(-1, |v| v as i32);
                s.italic = if v == 0 || v == 1 {
                    v == 1
                } else {
                    current.italic
                };
            }
            "fscx" => {
                scale_x = n.map_or(style_scale_x, |v| v.max(0.0));
            }
            "fsc" => {
                scale_x = style_scale_x;
            }
            "fs" => {
                let mut v = tag.value;
                let relative = v.starts_with('+') || v.starts_with('-');
                v = v.trim_start_matches(' ');
                let mut val = number(v).unwrap_or(0.0);
                if relative {
                    val = size * (1.0 + val / 10.0);
                }
                size = if val > 0.0 {
                    val
                } else {
                    transform::style_number(&current.fontsize, 0.0)
                };
            }
            "fn" => {
                let name = trim_end(tag.value).trim_start_matches([' ', '\t']);
                s.fontname = if name.is_empty() || name == "0" {
                    current.fontname.clone()
                } else {
                    name.as_bytes().to_vec()
                };
            }
            _ => {}
        }
    }
    let font_str = String::from_utf8_lossy(&s.fontname).into_owned();
    if builtin
        || s.fontname.starts_with(b"@")
        || reader.measure.leased.is_some_and(|f| f(&font_str))
    {
        return None;
    }
    s.fontsize = fmt(size, 4).into_bytes();
    s.scale_x = b"100".to_vec();
    s.scale_y = b"100".to_vec();
    let measure_style = s.to_text_measure_style();

    let wrap_of = || -> i32 {
        let v = reader.document.and_then(|d| d.script_info(b"WrapStyle"));
        let n = v.map_or(0, |b| {
            let s = String::from_utf8_lossy(b);
            transform::atoi(&s)
        });
        if (0..=3).contains(&n) { n } else { 0 }
    };
    let mut wrap = wrap_of();
    if budget.rows == 0 {
        return None;
    }
    let mut shown = 0usize;
    let mut lines: Vec<String> = vec![String::new()];
    let last_close = text.rfind('}');
    const GLYPH_TAGS: &[&str] = &[
        "fs", "fn", "fscx", "fscy", "fsc", "fsp", "b", "i", "frx", "fry", "frz", "fr", "fax",
        "fay", "r",
    ];
    let mut started = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'{' && last_close.is_some_and(|lc| i < lc) {
            let close = i + text[i..].find('}').unwrap();
            for tag in tags_of(&text[i + 1..close]) {
                if tag.name == "q" {
                    let n = number(tag.value);
                    wrap = match n {
                        Some(v) if (0.0..=3.0).contains(&v) => v as i32,
                        _ => wrap_of(),
                    };
                } else if (tag.name == "p" && number(tag.value).unwrap_or(0.0) > 0.0)
                    || (started && GLYPH_TAGS.contains(&tag.name))
                    || (started && edited && OUTLINE_TAGS.contains(&tag.name))
                {
                    return None;
                }
            }
            i = close + 1;
            continue;
        }
        if ch == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if next == b'N' || (next == b'n' && wrap == 2) {
                if lines.len() == budget.rows {
                    return None;
                }
                lines.push(String::new());
                started = true;
                i += 2;
                continue;
            }
            if matches!(next, b'n' | b'h' | b'{' | b'}') {
                let c = match next {
                    b'n' => ' ',
                    b'h' => '\u{00A0}',
                    b'{' => '{',
                    _ => '}',
                };
                lines.last_mut().unwrap().push(c);
                started = true;
                i += 2;
                shown += 1;
                if shown > budget.shown {
                    return None;
                }
                continue;
            }
        }
        let c = text[i..].chars().next().unwrap();
        let ch_len = c.len_utf8();
        let u16_units = c.len_utf16();
        lines
            .last_mut()
            .unwrap()
            .push(if c == '\t' { ' ' } else { c });
        started = true;
        i += ch_len;
        shown += u16_units;
        if shown > budget.shown {
            return None;
        }
    }
    budget.rows -= lines.len();
    budget.shown -= shown;
    for piece in &mut lines {
        let trimmed = piece.trim_matches(' ').to_owned();
        *piece = trimmed;
    }
    let spaced = transform::style_number(&s.spacing, 0.0) != 0.0;
    let mut all = String::new();
    for piece in &lines {
        if spaced && piece.chars().any(|c| c as u32 > 0xFFFF) {
            return None;
        }
        all.push_str(piece);
    }
    if reader
        .measure
        .falls_back_to_leased
        .is_some_and(|f| f(&font_str, s.bold, s.italic, &all))
    {
        return None;
    }
    let mut width = 0.0_f64;
    let mut height = 0.0_f64;
    for piece in &lines {
        let probe = if piece.is_empty() {
            " "
        } else {
            piece.as_str()
        };
        let e = measure.measure(&measure_style, probe)?;
        if !piece.is_empty() {
            width = width.max(e.width);
        }
        height += e.height;
    }
    if wrap != 2 {
        let margin = |own: i64, style_margin: &[u8]| -> f64 {
            if own != 0 {
                own as f64
            } else {
                transform::style_number(style_margin, 0.0)
            }
        };
        let room = f64::from(reader.width)
            - margin(line.margin_left.value, &style.margin_left)
            - margin(line.margin_right.value, &style.margin_right);
        if width * scale_x / 100.0 > room {
            return None;
        }
    }
    Some(BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(width as f32, height as f32),
        line_height: -1.0,
    })
}

fn after_text(text: &str, tags: &[&str]) -> bool {
    let mut k = 0;
    let mut leading = true;
    for (open, close) in blocks_of(text) {
        leading = leading && open == k;
        k = close + 1;
        if leading {
            continue;
        }
        for tag in tags_of(&text[open + 1..close]) {
            if tags.contains(&tag.name) {
                return true;
            }
        }
    }
    false
}

fn outline_after_text(text: &str) -> bool {
    after_text(text, OUTLINE_TAGS)
}

fn scrolls(line: &Line) -> bool {
    let e = &line.effect;
    if e.starts_with(b"Banner;") {
        return true;
    }
    if !e.starts_with(b"Scroll up;") && !e.starts_with(b"Scroll down;") {
        return false;
    }
    e.iter().filter(|&&b| b == b';').count() >= 3
}

fn styles_too_large(reader: &Reader<'_>, styles: &StyleIndex<'_>, line: &Line) -> bool {
    if styles.idx_too_large(styles.find_idx(&line.style)) {
        return true;
    }
    let text = transform::line_text(reader.document, line);
    let lead = leading_of(&text);
    let from = after_last_reset(&lead.tags);
    if from > 0
        && let Some((_, idx)) = styles.reset_target(lead.tags[from - 1].value)
    {
        return styles.idx_too_large(idx);
    }
    false
}

fn stack_offset(
    reader: &Reader<'_>,
    styles: &StyleIndex<'_>,
    line: &Line,
    t: &Transform,
    b: &BoxRect,
    budget: &mut MeasureBudget,
) -> Option<f64> {
    let Some(doc) = reader.document else {
        return Some(0.0);
    };
    let Some(time) = reader.time_ms else {
        return Some(0.0);
    };
    let shown = |l: &Line| {
        time >= i64::from(crate::script::start_ms(l)) && time < i64::from(crate::script::end_ms(l))
    };
    if !shown(line) {
        return Some(0.0);
    }
    let rect = |l: &Line, st: &StyleValues, lt: &Transform, bx: &BoxRect| -> [f64; 4] {
        let w = bx.width() * lt.fscx / 100.0 + 2.0 * f64::from(lt.bord.x);
        let h = bx.layout_height() * lt.fscy / 100.0 + 2.0 * f64::from(lt.bord.y);
        let a = lt.an;
        let p = transform::default_position(l, st, a, reader.width, reader.height);
        let mut x = f64::from(p.x);
        let mut y = f64::from(p.y);
        if a % 3 == 2 {
            x -= w / 2.0;
        } else if a % 3 == 0 {
            x -= w;
        }
        if a < 4 {
            y -= h;
        } else if a < 7 {
            y -= h / 2.0;
        }
        [x, y, x + w, y + h]
    };
    let mine = rect(line, styles.line(&line.style), t, b);
    if mine[2] <= mine[0] || mine[3] <= mine[1] {
        return Some(0.0);
    }
    let mut used: Vec<[f64; 4]> = Vec::new();
    let fit = |used: &mut Vec<[f64; 4]>, r: [f64; 4], an: i32| -> f64 {
        let mut shift = 0.0_f64;
        let meets = |f: &[f64; 4], shift: f64| {
            !(r[3] + shift <= f[1] || r[1] + shift >= f[3] || r[2] <= f[0] || r[0] >= f[2])
        };
        if an >= 4 {
            for f in used.iter() {
                if meets(f, shift) {
                    shift = f[3] - r[1];
                }
            }
        } else {
            for f in used.iter().rev() {
                if meets(f, shift) {
                    shift = f[1] - r[3];
                }
            }
        }
        let placed = [r[0], r[1] + shift, r[2], r[3] + shift];
        let pos = used.partition_point(|f| f[1] <= placed[1]);
        used.insert(pos, placed);
        shift
    };
    const MAX_MEASURED: i32 = 256;
    const MAX_CANDIDATES: i32 = 4096;
    let mut measured = 0;
    let mut candidates = 0;
    for dial in doc.lines() {
        if (!reader.ignore_filtered && dial.visibility == LineVisibility::Hidden) || dial.unparsed {
            continue;
        }
        if dial.id == line.id {
            break;
        }
        if dial.comment || !shown(dial) || dial.layer.value != line.layer.value {
            continue;
        }
        candidates += 1;
        if candidates > MAX_CANDIDATES
            || !budget.parse(reader.document, dial)
            || styles_too_large(reader, styles, dial)
        {
            return None;
        }
        let other = read_tags_in(reader, styles, dial);
        if !other.stacks {
            continue;
        }
        let text = transform::line_text(reader.document, dial);
        let style = styles.line(&dial.style);
        const BORDER_TAGS: &[&str] = &["bord", "xbord", "ybord"];
        let other_box = measure_box(reader, styles, dial, &text, style, false, budget)?;
        if after_text(&text, BORDER_TAGS) {
            return None;
        }
        if other_box.width() <= 0.0 {
            continue;
        }
        let r = rect(dial, style, &other.transform, &other_box);
        if r[2] <= r[0] || r[3] <= r[1] {
            continue;
        }
        measured += 1;
        if measured > MAX_MEASURED {
            return None;
        }
        fit(&mut used, r, other.transform.an);
    }
    Some(fit(&mut used, mine, t.an))
}

fn read_tags_in(reader: &Reader<'_>, styles: &StyleIndex<'_>, line: &Line) -> LineState {
    let text = transform::line_text(reader.document, line);
    let style = styles.line(&line.style);
    let mut out = LineState::default();
    let t = &mut out.transform;
    t.an = transform::style_number(&style.alignment, 2.0) as i32;
    if !(1..=9).contains(&t.an) {
        t.an = 2;
    }
    let apply_style = |t: &mut Transform, st: &StyleValues| {
        t.frx = 0.0;
        t.fry = 0.0;
        t.fax = 0.0;
        t.fay = 0.0;
        t.frz = transform::style_number(&st.angle, 0.0);
        t.fscx = transform::style_number(&st.scale_x, 100.0).max(0.0);
        t.fscy = transform::style_number(&st.scale_y, 100.0).max(0.0);
        let bord = transform::style_number(&st.outline_width, 0.0).max(0.0) as f32;
        let shad = transform::style_number(&st.shadow, 0.0).max(0.0) as f32;
        t.bord = PointF::new(bord, bord);
        t.shad = PointF::new(shad, shad);
    };
    apply_style(t, style);

    let mut pos: Option<V2> = None;
    let mut org: Option<V2> = None;
    let mut have_an = false;
    let mut timed = false;
    for (open, close) in blocks_of(&text) {
        for tag in tags_of(&text[open + 1..close]) {
            timed = timed || tag.name == "t" || (tag.name.is_empty() && tag.value.starts_with('t'));
            if (tag.name == "pos" || tag.name == "move") && pos.is_none() {
                let Some(a) = positional(&tag) else {
                    continue;
                };
                if tag.name == "pos" {
                    pos = Some(V2::new(a[0], a[1]));
                    continue;
                }
                out.has_move = true;
                out.move_pts = [a[0], a[1], a[2], a[3]];
                if a.len() == 6 {
                    out.move_times = format!(",{},{}", fmt(a[4].trunc(), 0), fmt(a[5].trunc(), 0));
                }
                let mut t1 = 0.0;
                let mut t2 = 0.0;
                if a.len() == 6 {
                    t1 = a[4].trunc();
                    t2 = a[5].trunc();
                }
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }
                if t1 <= 0.0 && t2 <= 0.0 {
                    t1 = 0.0;
                    t2 = (crate::script::end_ms(line) - crate::script::start_ms(line)) as f64;
                }
                let now = reader.time_ms.map_or(0.0, |tm| {
                    (tm - i64::from(crate::script::start_ms(line))) as f64
                });
                let k = if now <= t1 {
                    0.0
                } else if now >= t2 {
                    1.0
                } else {
                    (now - t1) / (t2 - t1)
                };
                pos = Some(V2::new(a[0] + (a[2] - a[0]) * k, a[1] + (a[3] - a[1]) * k));
            } else if tag.name == "org" && org.is_none() {
                if let Some(a) = positional(&tag) {
                    org = Some(V2::new(a[0], a[1]));
                }
            } else if (tag.name == "an" || tag.name == "a") && !have_an {
                have_an = true;
                let n = number(tag.value).unwrap_or(0.0) as i32;
                if tag.name == "an" {
                    if (1..=9).contains(&n) {
                        t.an = n;
                    }
                } else if (1..=11).contains(&n) {
                    t.an = alignment_of_a(n);
                }
            }
        }
    }

    let lead = leading_of(&text);
    let from = after_last_reset(&lead.tags);
    let current = if from > 0 {
        styles
            .reset_target(lead.tags[from - 1].value)
            .map_or(style, |(s, _)| s)
    } else {
        style
    };
    if from > 0 {
        apply_style(t, current);
    }
    for tag in &lead.tags[from..] {
        if tag.name == "fsc" {
            t.fscx = transform::style_number(&current.scale_x, 100.0).max(0.0);
            t.fscy = transform::style_number(&current.scale_y, 100.0).max(0.0);
            continue;
        }
        let mut v = match number(tag.value) {
            Some(v) => v,
            None => match tag.name {
                "frx" | "fry" | "fax" | "fay" => 0.0,
                "frz" | "fr" => transform::style_number(&current.angle, 0.0),
                "fscx" => transform::style_number(&current.scale_x, 100.0),
                "fscy" => transform::style_number(&current.scale_y, 100.0),
                "bord" | "xbord" | "ybord" => transform::style_number(&current.outline_width, 0.0),
                "shad" | "xshad" | "yshad" => transform::style_number(&current.shadow, 0.0),
                _ => continue,
            },
        };
        if matches!(
            tag.name,
            "fscx" | "fscy" | "bord" | "xbord" | "ybord" | "shad"
        ) {
            v = v.max(0.0);
        }
        match tag.name {
            "frx" => t.frx = v,
            "fry" => t.fry = v,
            "frz" | "fr" => t.frz = v,
            "fax" => t.fax = v,
            "fay" => t.fay = v,
            "fscx" => t.fscx = v,
            "fscy" => t.fscy = v,
            "bord" => t.bord = PointF::new(v as f32, v as f32),
            "xbord" => t.bord.x = v as f32,
            "ybord" => t.bord.y = v as f32,
            "shad" => t.shad = PointF::new(v as f32, v as f32),
            "xshad" => t.shad.x = v as f32,
            "yshad" => t.shad.y = v as f32,
            _ => {}
        }
    }

    let final_pos = match pos {
        Some(p) => p,
        None => {
            out.stacks = org.is_none() && !timed && !scrolls(line);
            v2(transform::default_position(
                line,
                style,
                t.an,
                reader.width,
                reader.height,
            ))
        }
    };
    t.pos = pf(final_pos);
    t.org = org.map_or(t.pos, pf);
    out.own_org = org.is_some();
    out
}

pub fn with_host_reader<R>(host: &dyn VisualHost, f: impl FnOnce(&Reader<'_>) -> R) -> R {
    let leased = |name: &str| host.font_leased(name);
    let falls_back = |font: &str, bold: bool, italic: bool, text: &str| {
        host.falls_back_to_leased(font, bold, italic, text)
    };
    let mut r = Reader {
        document: None,
        width: host.view().script_width(),
        height: host.view().script_height(),
        time_ms: Some(host.video_time_ms()),
        measure: TextMeasure {
            port: host.text_measure(),
            leased: Some(&leased),
            falls_back_to_leased: Some(&falls_back),
        },
        ignore_filtered: host.ignore_filtered(),
        session: 0,
        revision: 0,
    };
    if let Some(session) = host.session() {
        r.document = Some(session.document());
        r.session = session.serial().0;
        r.revision = session.revision();
    }
    f(&r)
}

pub fn read_tags_host(host: &dyn VisualHost, line: &Line) -> LineState {
    let mut cache = StyleCache::default();
    with_host_reader(host, |r| read_tags(r, line, &mut cache))
}

pub fn read_tags(reader: &Reader<'_>, line: &Line, cache: &mut StyleCache) -> LineState {
    let decoded = cache.get(reader);
    read_tags_in(reader, &StyleIndex::new(&decoded), line)
}

pub fn read_line_host(host: &dyn VisualHost, line: &Line) -> Option<LineState> {
    let mut cache = StyleCache::default();
    with_host_reader(host, |r| read_line(r, line, &mut cache))
}

pub fn read_line_host_cached(
    host: &dyn VisualHost,
    line: &Line,
    cache: &mut StyleCache,
) -> Option<LineState> {
    with_host_reader(host, |r| read_line(r, line, cache))
}

pub fn read_line(reader: &Reader<'_>, line: &Line, cache: &mut StyleCache) -> Option<LineState> {
    let mut budget = MeasureBudget::default();
    if scrolls(line) || !budget.parse(reader.document, line) {
        return None;
    }
    let decoded = cache.get(reader);
    let styles = StyleIndex::new(&decoded);
    if styles_too_large(reader, &styles, line) {
        return None;
    }
    let mut out = read_tags_in(reader, &styles, line);
    let text = transform::line_text(reader.document, line);
    let b = measure_box(
        reader,
        &styles,
        line,
        &text,
        styles.line(&line.style),
        true,
        &mut budget,
    )?;
    out.box_rect = b;
    if out.stacks {
        let offset = stack_offset(reader, &styles, line, &out.transform, &b, &mut budget)?;
        out.transform.pos.y += offset as f32;
        out.transform.org = out.transform.pos;
    }
    Some(out)
}

pub fn write_transform(
    text: &str,
    t: &Transform,
    style: &StyleValues,
    moved_from: Option<PointF>,
    explicit_org: bool,
) -> String {
    let mut out = text.to_owned();
    if !out.starts_with('{') || !out.contains('}') {
        out.insert_str(0, "{}");
    }

    let mut moved = false;
    let mut own_org = false;
    for (open, close) in blocks_of(&out) {
        for tag in tags_of(&out[open + 1..close]) {
            if tag.name == "org" && positional(&tag).is_some() {
                own_org = true;
            }
        }
    }
    let move_edit: Option<(usize, usize, String)> = (|| {
        for (open, close) in blocks_of(&out) {
            for tag in tags_of(&out[open + 1..close]) {
                if tag.name != "pos" && tag.name != "move" {
                    continue;
                }
                let Some(a) = positional(&tag) else {
                    continue;
                };
                if tag.name == "move"
                    && let Some(mf) = moved_from
                {
                    let dx = f64::from(t.pos.x) - f64::from(mf.x);
                    let dy = f64::from(t.pos.y) - f64::from(mf.y);
                    let mut mv = format!(
                        "\\move({},{},{},{}",
                        fmt(a[0] + dx, 2),
                        fmt(a[1] + dy, 2),
                        fmt(a[2] + dx, 2),
                        fmt(a[3] + dy, 2)
                    );
                    if a.len() == 6 {
                        mv.push(',');
                        mv.push_str(&fmt(a[4].trunc(), 0));
                        mv.push(',');
                        mv.push_str(&fmt(a[5].trunc(), 0));
                    }
                    mv.push(')');
                    mv.push_str(tail_of(&tag));
                    return Some((open + 1 + tag.from, open + 1 + tag.to, mv));
                }
                return None;
            }
        }
        None
    })();
    if let Some((start, end, replacement)) = move_edit {
        out.replace_range(start..end, &replacement);
        moved = true;
    }

    let mut leading: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < out.len() && out.as_bytes()[i] == b'{' {
        let Some(rel) = out[i..].find('}') else {
            break;
        };
        let close = i + rel;
        leading.push((i, close));
        i = close + 1;
    }
    let mut target = 0usize;
    let mut after_reset = false;
    for (b, &(open, close)) in leading.iter().enumerate() {
        for tag in tags_of(&out[open + 1..close]) {
            if tag.name == "r" {
                target = b;
                after_reset = true;
            }
        }
    }

    let mut tags = String::new();
    let put = |tags: &mut String, name: &str, value: f64, precision: usize, initial: f64| {
        let v = fmt(value, precision);
        if after_reset || v != fmt(initial, precision) {
            tags.push('\\');
            tags.push_str(name);
            tags.push_str(&v);
        }
    };
    if !moved {
        tags.push_str(&format!(
            "\\pos({},{})",
            fmt(f64::from(t.pos.x), 2),
            fmt(f64::from(t.pos.y), 2)
        ));
    }
    let turns = fmt(t.frx, 4) != "0" || fmt(t.fry, 4) != "0" || fmt(t.frz, 4) != "0";
    let about_position = fmt(f64::from(t.org.x), 2) == fmt(f64::from(t.pos.x), 2)
        && fmt(f64::from(t.org.y), 2) == fmt(f64::from(t.pos.y), 2);
    if explicit_org || !(moved && !own_org && (!turns || about_position)) {
        tags.push_str(&format!(
            "\\org({},{})",
            fmt(f64::from(t.org.x), 2),
            fmt(f64::from(t.org.y), 2)
        ));
    }
    put(&mut tags, "fax", t.fax, 6, 0.0);
    put(
        &mut tags,
        "fscx",
        t.fscx,
        2,
        transform::style_number(&style.scale_x, 100.0).max(0.0),
    );
    put(
        &mut tags,
        "fscy",
        t.fscy,
        2,
        transform::style_number(&style.scale_y, 100.0).max(0.0),
    );
    put(
        &mut tags,
        "frz",
        t.frz,
        4,
        transform::style_number(&style.angle, 0.0),
    );
    put(&mut tags, "frx", t.frx, 4, 0.0);
    put(&mut tags, "fry", t.fry, 4, 0.0);
    let bord = transform::style_number(&style.outline_width, 0.0).max(0.0);
    let shad = transform::style_number(&style.shadow, 0.0).max(0.0);
    put(&mut tags, "xbord", f64::from(t.bord.x), 2, bord);
    put(&mut tags, "ybord", f64::from(t.bord.y), 2, bord);
    put(&mut tags, "xshad", f64::from(t.shad.x), 2, shad);
    put(&mut tags, "yshad", f64::from(t.shad.y), 2, shad);

    const WRITTEN: &[&str] = &[
        "fax", "fay", "fscx", "fscy", "fsc", "frx", "fry", "frz", "fr", "bord", "xbord", "ybord",
        "shad", "xshad", "yshad", "pos", "org",
    ];
    let mut head = String::new();
    for (b, &(open, close)) in leading.iter().enumerate() {
        let block = &out[open + 1..close];
        let first_tag = block.find('\\').unwrap_or(block.len());
        let mut lead = block[..first_tag].to_owned();
        let mut kept = String::new();
        let mut insert_at: Option<usize> = None;
        for tag in tags_of(block) {
            if WRITTEN.contains(&tag.name) || (!moved && tag.name == "move") {
                lead.push_str(tail_of(&tag));
                continue;
            }
            if !after_reset && tag.name == "t" && insert_at.is_none() {
                insert_at = Some(kept.len());
            }
            kept.push_str(&block[tag.from..tag.to]);
            if after_reset && tag.name == "r" {
                insert_at = Some(kept.len());
            }
        }
        if b == target {
            match insert_at {
                None => kept.push_str(&tags),
                Some(at) => kept.insert_str(at, &tags),
            }
        }
        if b != target && lead.is_empty() && kept.is_empty() {
            continue;
        }
        head.push('{');
        head.push_str(&lead);
        head.push_str(&kept);
        head.push('}');
    }
    let rest = leading.last().map_or(0, |&(_, close)| close + 1);
    head.push_str(&out[rest..]);
    head
}

pub fn write_transform_line(
    reader: &Reader<'_>,
    cache: &mut StyleCache,
    line: &Line,
    t: &Transform,
) -> String {
    let decoded = cache.get(reader);
    let styles = StyleIndex::new(&decoded);
    write_transform(
        &transform::line_text(reader.document, line),
        t,
        styles.line(&line.style),
        None,
        false,
    )
}

const INNER_COLOUR: u32 = 0xFFBB_0000;
const OUTER_COLOUR: u32 = 0xAAFF_0000;
const GRID_COLOUR: u32 = 0x55FF_0000;
const ORG_COLOUR: u32 = 0xFFFF_8800;
const HIT_RADIUS: f32 = 8.0;

fn add_pf(a: PointF, b: PointF) -> PointF {
    PointF::new(a.x + b.x, a.y + b.y)
}

fn sub_pf(a: PointF, b: PointF) -> PointF {
    PointF::new(a.x - b.x, a.y - b.y)
}

fn near(a: PointF, b: PointF, unit: f32) -> bool {
    (a.x - b.x).abs() < HIT_RADIUS * unit && (a.y - b.y).abs() < HIT_RADIUS * unit
}

fn inside(q: &Quad, p: PointF) -> bool {
    if !convex(q) {
        return false;
    }
    let uv = to_uv(q, p);
    uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0
}

fn layout_height(host: &dyn VisualHost) -> i32 {
    if let Some(s) = host.session()
        && let Some(v) = s.document().script_info(b"LayoutResY")
    {
        let text = String::from_utf8_lossy(v);
        let n = transform::atoi(&text);
        if n > 0 {
            return n;
        }
    }
    if host.view().frame_height() > 0 {
        return host.view().frame_height();
    }
    host.view().script_height()
}

fn in_view(a: PointF, b: PointF, view: &VideoView) -> Option<[PointF; 2]> {
    if !a.x.is_finite() || !a.y.is_finite() || !b.x.is_finite() || !b.y.is_finite() {
        return None;
    }
    const MARGIN: f64 = 16.0;
    let x0 = -MARGIN;
    let y0 = -MARGIN;
    let x1 = f64::from(view.client_width()) + MARGIN;
    let y1 = f64::from(view.client_height()) + MARGIN;
    let dx = f64::from(b.x) - f64::from(a.x);
    let dy = f64::from(b.y) - f64::from(a.y);
    let mut from = 0.0_f64;
    let mut to = 1.0_f64;
    let p = [-dx, dx, -dy, dy];
    let q = [
        f64::from(a.x) - x0,
        x1 - f64::from(a.x),
        f64::from(a.y) - y0,
        y1 - f64::from(a.y),
    ];
    for i in 0..4 {
        if p[i] == 0.0 {
            if q[i] < 0.0 {
                return None;
            }
            continue;
        }
        let r = q[i] / p[i];
        if p[i] < 0.0 {
            from = from.max(r);
        } else {
            to = to.min(r);
        }
        if from >= to {
            return None;
        }
    }
    Some([
        PointF::new(
            (f64::from(a.x) + from * dx) as f32,
            (f64::from(a.y) + from * dy) as f32,
        ),
        PointF::new(
            (f64::from(a.x) + to * dx) as f32,
            (f64::from(a.y) + to * dy) as f32,
        ),
    ])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Drag {
    #[default]
    None,
    Inner,
    Outer,
    Org,
    Body,
    Plane,
}

struct ReadState {
    valid: bool,
    state: LineState,
    inner: Quad,
    time: i64,
    read: Option<(u64, u64)>,
    c1: PointF,
    c2: PointF,
    styles: StyleCache,
    planes: BTreeMap<LineId, (Quad, Option<Vec<u8>>)>,
}

impl Default for ReadState {
    fn default() -> Self {
        Self {
            valid: false,
            state: LineState::default(),
            inner: [PointF::default(); 4],
            time: 0,
            read: None,
            c1: PointF::new(0.25, 0.25),
            c2: PointF::new(0.75, 0.75),
            styles: StyleCache::default(),
            planes: BTreeMap::new(),
        }
    }
}

impl ReadState {
    fn outer(&self) -> Quad {
        let a = PointF::new(
            -self.c1.x / (self.c2.x - self.c1.x),
            -self.c1.y / (self.c2.y - self.c1.y),
        );
        let b = PointF::new(
            (1.0 - self.c1.x) / (self.c2.x - self.c1.x),
            (1.0 - self.c1.y) / (self.c2.y - self.c1.y),
        );
        sub_quad(&self.inner, a, b)
    }

    fn saved_plane(&self, line: &Line) -> Option<Quad> {
        let saved = extradata_value(line.extra(), PLANE_KEY).map(<[u8]>::to_vec);
        if let Some((quad, kept_saved)) = self.planes.get(&line.id)
            && *kept_saved == saved
        {
            return Some(*quad);
        }
        saved.as_deref().and_then(parse_plane)
    }

    fn keep_plane(&mut self, line: &Line, active_line: Option<LineId>) {
        if self.valid && active_line == Some(line.id) {
            let o = self.outer();
            let saved = extradata_value(line.extra(), PLANE_KEY).map(<[u8]>::to_vec);
            self.planes.insert(line.id, (o, saved));
        }
    }

    fn restore_plane(&mut self, line: &Line, active_line: Option<LineId>) {
        if active_line.is_none() || !self.valid {
            return;
        }
        let Some(saved) = self.saved_plane(line) else {
            return;
        };
        let c1 = to_uv(&saved, self.inner[0]);
        let c2 = to_uv(&saved, self.inner[2]);
        if plane_holds(&self.inner, c1, c2) {
            self.c1 = c1;
            self.c2 = c2;
        }
    }

    fn fit_plane(&mut self) {
        if !self.valid || plane_holds(&self.inner, self.c1, self.c2) {
            return;
        }
        for m in [0.25_f32, 0.2, 0.15, 0.1, 0.05, 0.02, 0.0] {
            self.c1 = PointF::new(m, m);
            self.c2 = PointF::new(1.0 - m, 1.0 - m);
            if plane_holds(&self.inner, self.c1, self.c2) {
                return;
            }
        }
    }
}

pub struct PerspectiveTool {
    plane: bool,
    lock: bool,
    grid: bool,
    org_mode: OrgMode,
    read: RefCell<ReadState>,
    screen_z: f64,
    line: Option<LineId>,
    session: u64,
    drag: Drag,
    corner: i32,
    selected: i32,
    press: PointF,
    start_inner: Quad,
    start_c1: PointF,
    start_c2: PointF,
    start_org: PointF,
    start_transform: Transform,
    org_edited: bool,
    value_edit: bool,
    key_edit: bool,
}

impl Default for PerspectiveTool {
    fn default() -> Self {
        Self::new()
    }
}

impl PerspectiveTool {
    pub fn new() -> Self {
        Self {
            plane: false,
            lock: false,
            grid: false,
            org_mode: OrgMode::Center,
            read: RefCell::new(ReadState::default()),
            screen_z: 312.5,
            line: None,
            session: 0,
            drag: Drag::None,
            corner: -1,
            selected: -1,
            press: PointF::default(),
            start_inner: [PointF::default(); 4],
            start_c1: PointF::default(),
            start_c2: PointF::default(),
            start_org: PointF::default(),
            start_transform: Transform::default(),
            org_edited: false,
            value_edit: false,
            key_edit: false,
        }
    }

    pub fn has_quad(&self) -> bool {
        self.read.borrow().valid
    }

    pub fn inner(&self) -> Quad {
        self.read.borrow().inner
    }

    pub fn outer(&self) -> Quad {
        self.read.borrow().outer()
    }

    pub fn transform(&self) -> Transform {
        self.read.borrow().state.transform
    }

    pub fn plane_shown(&self) -> bool {
        self.plane
    }

    pub fn outer_locked(&self) -> bool {
        self.lock
    }

    pub fn grid_shown(&self) -> bool {
        self.grid
    }

    pub fn org_mode(&self) -> OrgMode {
        self.org_mode
    }

    pub fn selected_corner(&self) -> i32 {
        self.selected
    }

    fn start_quad(&self, outer_quad: bool) -> Quad {
        if !outer_quad {
            return self.start_inner;
        }
        let a = PointF::new(
            -self.start_c1.x / (self.start_c2.x - self.start_c1.x),
            -self.start_c1.y / (self.start_c2.y - self.start_c1.y),
        );
        let b = PointF::new(
            (1.0 - self.start_c1.x) / (self.start_c2.x - self.start_c1.x),
            (1.0 - self.start_c1.y) / (self.start_c2.y - self.start_c1.y),
        );
        sub_quad(&self.start_inner, a, b)
    }

    fn read_at(host: &dyn VisualHost) -> Option<(u64, u64)> {
        let session = host.session()?;
        Some((session.serial().0, session.revision()))
    }

    fn follow(&self, host: &dyn VisualHost) {
        let Some(active_id) = self.line else {
            return;
        };
        if self.drag != Drag::None || self.value_edit || self.key_edit {
            return;
        }
        let mut r = self.read.borrow_mut();
        if host.video_time_ms() == r.time {
            return;
        }
        r.time = host.video_time_ms();
        let current_read = Self::read_at(host);
        if r.valid
            && !r.state.has_move
            && !r.state.stacks
            && r.read.is_some()
            && r.read == current_read
        {
            return;
        }
        let ctx = Context::from_host(host, false);
        let Some(active) = ctx.active else {
            return;
        };
        if active.id != active_id {
            return;
        }
        let state = read_line_host_cached(host, &active, &mut r.styles);
        let inner = state.as_ref().map_or([PointF::default(); 4], |s| {
            text_to_quad(&s.transform, &s.box_rect, self.screen_z)
        });
        let Some(state) = state.filter(|_| convex(&inner)) else {
            if self.plane {
                r.keep_plane(&active, self.line);
            }
            r.valid = false;
            return;
        };
        let plane = if self.plane && r.valid {
            Some(r.outer())
        } else if self.plane {
            r.saved_plane(&active)
        } else {
            None
        };
        r.state = state;
        r.inner = inner;
        r.valid = true;
        r.read = current_read;
        if let Some(pl) = plane {
            let c1 = to_uv(&pl, r.inner[0]);
            let c2 = to_uv(&pl, r.inner[2]);
            if plane_holds(&r.inner, c1, c2) {
                r.c1 = c1;
                r.c2 = c2;
            }
        }
        if self.plane {
            r.fit_plane();
        }
    }

    fn begin_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return true;
        }
        let targets = host.batch_targets();
        if targets.is_empty() {
            return false;
        }
        if host
            .begin_gesture(targets, family_info(Family::Perspective).history.to_owned())
            .is_err()
        {
            return false;
        }
        self.org_edited = false;
        let mut parsed = 0usize;
        let document = host.session().map(DocumentSession::document);
        if let Some(g) = host.gesture() {
            for &id in g.targets() {
                if let Some(b) = g.before(id) {
                    parsed += rendered_size(document, b);
                }
            }
        }
        if parsed > MAX_PARSED {
            host.cancel_gesture();
            return false;
        }
        let too_large = {
            let mut read = self.read.borrow_mut();
            with_host_reader(host, |r| {
                let decoded = read.styles.get(r);
                let styles = StyleIndex::new(&decoded);
                host.gesture().is_some_and(|g| {
                    g.targets().iter().any(|&id| {
                        g.before(id)
                            .is_some_and(|l| styles_too_large(r, &styles, l))
                    })
                })
            })
        };
        if too_large {
            host.cancel_gesture();
            return false;
        }
        true
    }

    fn stage_all(&mut self, host: &mut dyn VisualHost) {
        if host.gesture().is_none() {
            return;
        }
        let staged: Vec<(LineId, Vec<u8>, bool)> = {
            let mut read = self.read.borrow_mut();
            let base_t = read.state.transform;
            with_host_reader(host, |r| {
                let decoded = read.styles.get(r);
                let styles = StyleIndex::new(&decoded);
                let g = host.gesture().unwrap();
                let mut out = Vec::with_capacity(g.targets().len());
                for &id in g.targets() {
                    let Some(line) = g.before(id) else {
                        continue;
                    };
                    let mut t = base_t;
                    let own = read_tags_in(r, &styles, line);
                    let kx = if self.start_transform.fscx != 0.0 {
                        t.fscx / self.start_transform.fscx
                    } else {
                        1.0
                    };
                    let ky = if self.start_transform.fscy != 0.0 {
                        t.fscy / self.start_transform.fscy
                    } else {
                        1.0
                    };
                    t.bord = PointF::new(
                        (f64::from(own.transform.bord.x) * kx) as f32,
                        (f64::from(own.transform.bord.y) * ky) as f32,
                    );
                    t.shad = PointF::new(
                        (f64::from(own.transform.shad.x) * kx) as f32,
                        (f64::from(own.transform.shad.y) * ky) as f32,
                    );
                    let text = transform::line_text(r.document, line);
                    let style = styles.line(&line.style);
                    let written = write_transform(
                        &text,
                        &t,
                        style,
                        Some(self.start_transform.pos),
                        self.org_edited,
                    );
                    let tl = transform::edits_translation(r.document, line);
                    out.push((id, written.into_bytes(), tl));
                }
                out
            })
        };
        if let Some(g) = host.gesture_mut() {
            for (id, bytes, tl) in staged {
                g.stage(id, bytes, tl);
            }
        }
        host.tool_changed();
    }

    fn remember_plane(&mut self, host: &mut dyn VisualHost) {
        if !self.plane || host.gesture().is_none() {
            return;
        }
        let value = plane_value(&self.read.borrow().outer());
        if value.is_empty() {
            return;
        }
        let updates: Vec<(LineId, Vec<Extradata>)> = {
            let g = host.gesture().unwrap();
            let mut r = self.read.borrow_mut();
            g.targets()
                .iter()
                .filter_map(|&id| {
                    let before = g.before(id)?;
                    r.planes.remove(&id);
                    Some((
                        id,
                        with_extradata(before.extra().to_vec(), PLANE_KEY, value.clone()),
                    ))
                })
                .collect()
        };
        if let Some(g) = host.gesture_mut() {
            for (id, extra) in updates {
                g.stage_extradata(id, extra);
            }
        }
    }

    fn finish(&mut self, host: &mut dyn VisualHost) -> bool {
        self.drag = Drag::None;
        self.value_edit = false;
        self.key_edit = false;
        if host.gesture().is_none() {
            return false;
        }
        self.remember_plane(host);
        if !host.gesture().is_some_and(|g| g.changes_any_line()) {
            host.cancel_gesture();
            self.reset(host);
            return false;
        }
        let committed = host.commit_gesture().is_ok();
        if !committed {
            self.reset(host);
        }
        committed
    }

    fn keeps_moving_origins(
        &self,
        t: &Transform,
        host: &dyn VisualHost,
        explicit_org: bool,
        has_move: bool,
        own_org: bool,
        styles_cache: &mut StyleCache,
    ) -> bool {
        if t.frx.abs() < 5e-5 && t.fry.abs() < 5e-5 && t.frz.abs() < 5e-5 {
            return true;
        }
        let about = |pos: PointF| {
            (f64::from(t.org.x) - f64::from(pos.x)).abs() < 0.005
                && (f64::from(t.org.y) - f64::from(pos.y)).abs() < 0.005
        };
        if has_move && !own_org && !explicit_org && !about(t.pos) {
            return false;
        }
        let Some(g) = host.gesture() else {
            return true;
        };
        if g.targets().len() < 2 {
            return true;
        }
        with_host_reader(host, |r| {
            let decoded = styles_cache.get(r);
            let styles = StyleIndex::new(&decoded);
            for &id in g.targets() {
                if self.line == Some(id) {
                    continue;
                }
                if let Some(before) = g.before(id) {
                    let own = read_tags_in(r, &styles, before);
                    if own.has_move && !own.own_org {
                        return false;
                    }
                }
            }
            true
        })
    }

    fn scales_every_outline(&self, t: &Transform, host: &dyn VisualHost) -> bool {
        if t.fscx == self.start_transform.fscx && t.fscy == self.start_transform.fscy {
            return true;
        }
        let Some(g) = host.gesture() else {
            return true;
        };
        const RESCALED: &[&str] = &["fscx", "fscy", "fsc", "r"];
        let document = host.session().map(DocumentSession::document);
        for &id in g.targets() {
            if let Some(before) = g.before(id) {
                let text = transform::line_text(document, before);
                if outline_after_text(&text)
                    || after_text(&text, RESCALED)
                    || animates_the_box(&text)
                {
                    return false;
                }
            }
        }
        true
    }

    fn apply_inner(&mut self, inner: &Quad, host: &dyn VisualHost, explicit_org: bool) -> bool {
        let mut r = self.read.borrow_mut();
        if !convex(inner) || (self.plane && !plane_holds(inner, r.c1, r.c2)) {
            return false;
        }
        let mut from = self.start_transform;
        from.org = r.state.transform.org;
        let mode = if explicit_org {
            OrgMode::Keep
        } else {
            self.org_mode
        };
        let b = r.state.box_rect;
        let has_move = r.state.has_move;
        let own_org = r.state.own_org;
        let mut t = quad_to_transform(inner, &b, mode, &from, self.screen_z);
        if let Some(ref cand) = t
            && !explicit_org
            && has_move
            && !own_org
            && !self.keeps_moving_origins(cand, host, false, has_move, own_org, &mut r.styles)
        {
            let mut about = None;
            let mut f = from;
            let mut guess = r.state.transform.pos;
            for _ in 0..64 {
                f.org = guess;
                let Some(k) = quad_to_transform(inner, &b, OrgMode::Keep, &f, self.screen_z) else {
                    break;
                };
                if (f64::from(k.pos.x) - f64::from(guess.x))
                    .exact_hypot(f64::from(k.pos.y) - f64::from(guess.y))
                    < 1e-3
                {
                    let mut found = k;
                    found.org = found.pos;
                    about = Some(found);
                    break;
                }
                guess = k.pos;
            }
            t = about;
        }
        let Some(t) = t else {
            return false;
        };
        if !self.keeps_moving_origins(&t, host, explicit_org, has_move, own_org, &mut r.styles)
            || !self.scales_every_outline(&t, host)
        {
            return false;
        }
        r.inner = *inner;
        r.state.transform = t;
        self.org_edited = self.org_edited || explicit_org;
        true
    }

    fn plane_only(&self, corner: i32) -> bool {
        self.plane && self.lock && corner >= 4
    }

    fn apply_corner(
        &mut self,
        corner: i32,
        to: PointF,
        from_centre: bool,
        host: &dyn VisualHost,
    ) -> bool {
        let is_outer = corner >= 4;
        let i = (corner % 4) as usize;
        let start = self.start_quad(is_outer);
        let mut changed = start;
        changed[i] = to;
        if from_centre {
            let rel = sub_pf(to_uv(&start, to), PointF::new(0.5, 0.5));
            for (j, slot) in changed.iter_mut().enumerate() {
                let fx = (if i == 1 || i == 2 { -1.0 } else { 1.0 })
                    * (if j == 1 || j == 2 { -1.0 } else { 1.0 });
                let fy = (if i >= 2 { -1.0 } else { 1.0 }) * (if j >= 2 { -1.0 } else { 1.0 });
                *slot = from_uv(&start, PointF::new(0.5 + rel.x * fx, 0.5 + rel.y * fy));
            }
        }
        if !convex(&changed) {
            return false;
        }
        let mut c1 = self.start_c1;
        let mut c2 = self.start_c2;
        let mut inner = changed;
        if self.plane && !is_outer && !self.lock {
            let plane = self.start_quad(true);
            if from_centre {
                c1 = to_uv(&plane, changed[0]);
                c2 = to_uv(&plane, changed[2]);
            } else {
                let uv = to_uv(&plane, to);
                c1 = PointF::new(
                    if i == 0 || i == 3 { uv.x } else { c1.x },
                    if i < 2 { uv.y } else { c1.y },
                );
                c2 = PointF::new(
                    if i == 0 || i == 3 { c2.x } else { uv.x },
                    if i < 2 { c2.y } else { uv.y },
                );
            }
            inner = sub_quad(&plane, c1, c2);
        } else if self.plane && is_outer && self.lock {
            let mut d1 = PointF::new(-c1.x / (c2.x - c1.x), -c1.y / (c2.y - c1.y));
            let mut d2 = PointF::new((1.0 - c1.x) / (c2.x - c1.x), (1.0 - c1.y) / (c2.y - c1.y));
            if from_centre {
                d1 = to_uv(&self.start_inner, changed[0]);
                d2 = to_uv(&self.start_inner, changed[2]);
            } else {
                let uv = to_uv(&self.start_inner, to);
                d1 = PointF::new(
                    if i == 0 || i == 3 { uv.x } else { d1.x },
                    if i < 2 { uv.y } else { d1.y },
                );
                d2 = PointF::new(
                    if i == 0 || i == 3 { d2.x } else { uv.x },
                    if i < 2 { d2.y } else { uv.y },
                );
            }
            c1 = PointF::new(-d1.x / (d2.x - d1.x), -d1.y / (d2.y - d1.y));
            c2 = PointF::new((1.0 - d1.x) / (d2.x - d1.x), (1.0 - d1.y) / (d2.y - d1.y));
            let mut r = self.read.borrow_mut();
            if !(c1.x < c2.x && c1.y < c2.y)
                || !c1.x.is_finite()
                || !c1.y.is_finite()
                || !c2.x.is_finite()
                || !c2.y.is_finite()
                || !plane_holds(&r.inner, c1, c2)
            {
                return false;
            }
            r.c1 = c1;
            r.c2 = c2;
            return true;
        } else if self.plane && is_outer {
            inner = sub_quad(&changed, c1, c2);
        }
        if !(c1.x < c2.x && c1.y < c2.y)
            || !c1.x.is_finite()
            || !c1.y.is_finite()
            || !c2.x.is_finite()
            || !c2.y.is_finite()
        {
            return false;
        }
        let (keep_c1, keep_c2) = {
            let mut r = self.read.borrow_mut();
            let keep = (r.c1, r.c2);
            r.c1 = c1;
            r.c2 = c2;
            keep
        };
        if !self.apply_inner(&inner, host, false) {
            let mut r = self.read.borrow_mut();
            r.c1 = keep_c1;
            r.c2 = keep_c2;
            return false;
        }
        true
    }

    fn move_quad(&mut self, delta: PointF, host: &dyn VisualHost) -> bool {
        if self.drag == Drag::Body && self.plane && !self.lock {
            let plane = self.start_quad(true);
            let from = to_uv(&plane, centre(&self.start_inner));
            let to = to_uv(&plane, add_pf(centre(&self.start_inner), delta));
            let d = sub_pf(to, from);
            let (keep_c1, keep_c2, new_c1, new_c2) = {
                let mut r = self.read.borrow_mut();
                let keep = (r.c1, r.c2);
                r.c1 = add_pf(self.start_c1, d);
                r.c2 = add_pf(self.start_c2, d);
                (keep.0, keep.1, r.c1, r.c2)
            };
            let target = sub_quad(&plane, new_c1, new_c2);
            if !self.apply_inner(&target, host, false) {
                let mut r = self.read.borrow_mut();
                r.c1 = keep_c1;
                r.c2 = keep_c2;
                return false;
            }
            return true;
        }
        let mut inner = self.start_inner;
        for p in &mut inner {
            *p = add_pf(*p, delta);
        }
        self.apply_inner(&inner, host, false)
    }

    fn snap(&self, mut p: PointF, skip: i32) -> PointF {
        let mut handles = Vec::with_capacity(9);
        let o = self.start_quad(true);
        for i in 0..4i32 {
            if i != skip {
                handles.push(self.start_inner[i as usize]);
            }
            if self.plane && i + 4 != skip {
                handles.push(o[i as usize]);
            }
        }
        if skip != 8 {
            handles.push(self.start_org);
        }
        let mut xfound = false;
        let mut yfound = false;
        for h in handles {
            if !xfound && (h.x - p.x).abs() <= 10.0 {
                xfound = true;
                p.x = h.x;
            }
            if !yfound && (h.y - p.y).abs() <= 10.0 {
                yfound = true;
                p.y = h.y;
            }
        }
        p
    }

    fn axis_lock(&self, corner: i32, d: PointF) -> PointF {
        let q = self.start_quad(corner >= 4);
        let i = corner % 4;
        let u = if i < 2 {
            sub_pf(q[1], q[0])
        } else {
            sub_pf(q[2], q[3])
        };
        let v = if i == 0 || i == 3 {
            sub_pf(q[3], q[0])
        } else {
            sub_pf(q[2], q[1])
        };
        let project = |a: PointF| -> PointF {
            let len = f64::from(a.x).exact_hypot(f64::from(a.y));
            if len == 0.0 {
                return d;
            }
            let k =
                (f64::from(d.x) * f64::from(a.x) + f64::from(d.y) * f64::from(a.y)) / (len * len);
            PointF::new((f64::from(a.x) * k) as f32, (f64::from(a.y) * k) as f32)
        };
        let pu = project(u);
        let pv = project(v);
        let eu = (f64::from(pu.x) - f64::from(d.x)).exact_hypot(f64::from(pu.y) - f64::from(d.y));
        let ev = (f64::from(pv.x) - f64::from(d.x)).exact_hypot(f64::from(pv.y) - f64::from(d.y));
        if eu <= ev { pu } else { pv }
    }

    fn capture(&mut self) {
        let r = self.read.borrow();
        self.press = PointF::default();
        self.start_inner = r.inner;
        self.start_c1 = r.c1;
        self.start_c2 = r.c2;
        self.start_org = r.state.transform.org;
        self.start_transform = r.state.transform;
    }
}

impl VisualTool for PerspectiveTool {
    fn family(&self) -> Family {
        Family::Perspective
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        self.drag = Drag::None;
        self.selected = -1;
        self.value_edit = false;
        self.key_edit = false;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.value_edit = false;
        self.key_edit = false;
        self.drag = Drag::None;
        let ctx = Context::from_host(host, false);
        let active = ctx.active;
        {
            self.read.borrow_mut().valid = false;
        }
        let Some(active) = active else {
            self.line = None;
            host.tool_changed();
            return;
        };
        let session = host.session().map_or(0, |s| s.serial().0);
        if session != self.session {
            self.session = session;
            self.read.borrow_mut().planes.clear();
            self.line = None;
        }
        let new_line = self.line != Some(active.id);
        if new_line {
            self.selected = -1;
            self.line = Some(active.id);
            let mut r = self.read.borrow_mut();
            r.c1 = PointF::new(0.25, 0.25);
            r.c2 = PointF::new(0.75, 0.75);
        }
        self.screen_z = screen_z(host.view().script_height(), layout_height(host));
        {
            let mut r = self.read.borrow_mut();
            r.time = host.video_time_ms();
            if let Some(state) = read_line_host_cached(host, &active, &mut r.styles) {
                let inner = text_to_quad(&state.transform, &state.box_rect, self.screen_z);
                r.state = state;
                r.inner = inner;
                r.valid = convex(&inner);
                r.read = Self::read_at(host);
            }
            if new_line
                || (self.drag == Drag::None
                    && !self.value_edit
                    && !self.key_edit
                    && host.gesture().is_none())
            {
                r.restore_plane(&active, self.line);
            }
            if self.plane && host.gesture().is_none() {
                r.fit_plane();
            }
        }
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        self.follow(host);
        if event.kind == PointerKind::Wheel || !self.read.borrow().valid {
            return;
        }
        let dev = PointF::new(event.x as f32, event.y as f32);
        let at = host.view().view_to_script(dev);

        if event.kind == PointerKind::Press && event.button == PointerButton::Left {
            if host.gesture().is_some() {
                return;
            }
            self.capture();
            self.press = at;
            self.drag = Drag::None;
            let (inner, o, org) = {
                let r = self.read.borrow();
                (r.inner, r.outer(), r.state.transform.org)
            };
            let view = host.view();
            let unit = unit_of(host);
            if self.org_mode == OrgMode::Keep && near(dev, view.script_to_view(org), unit) {
                self.drag = Drag::Org;
            }
            for i in 0..4i32 {
                if self.drag != Drag::None {
                    break;
                }
                if near(dev, view.script_to_view(inner[i as usize]), unit) {
                    self.drag = Drag::Inner;
                    self.corner = i;
                }
            }
            if self.plane {
                for i in 0..4i32 {
                    if self.drag != Drag::None {
                        break;
                    }
                    if near(dev, view.script_to_view(o[i as usize]), unit) {
                        self.drag = Drag::Outer;
                        self.corner = i + 4;
                    }
                }
            }
            if self.drag == Drag::None && inside(&inner, at) {
                self.drag = Drag::Body;
            } else if self.drag == Drag::None && self.plane && inside(&o, at) {
                self.drag = Drag::Plane;
            }
            if self.drag == Drag::None {
                return;
            }
            if matches!(self.drag, Drag::Inner | Drag::Outer) {
                self.selected = self.corner;
            }
            if !self.begin_edit(host) {
                self.drag = Drag::None;
                return;
            }
            host.set_pointer_shape(PointerShape::Sizing);
            host.tool_changed();
            return;
        }

        if event.kind == PointerKind::DoubleClick && event.button == PointerButton::Left {
            if host.gesture().is_none() {
                self.capture();
                if !self.begin_edit(host) {
                    return;
                }
            }
            let use_outer = self.plane && !self.lock;
            let q = self.start_quad(use_outer);
            let mut best = 0i32;
            let mut bestd = -1.0_f64;
            for i in 0..4i32 {
                let c = q[i as usize];
                let d = (f64::from(c.x) - f64::from(at.x))
                    .exact_hypot(f64::from(c.y) - f64::from(at.y));
                if bestd < 0.0 || d < bestd {
                    bestd = d;
                    best = i;
                }
            }
            self.corner = best + if use_outer { 4 } else { 0 };
            self.selected = self.corner;
            self.drag = if use_outer { Drag::Outer } else { Drag::Inner };
            self.press = q[best as usize];
            if self.apply_corner(self.corner, at, false, host) && !self.plane_only(self.corner) {
                self.stage_all(host);
            }
            self.drag = Drag::None;
            return;
        }

        if event.kind == PointerKind::Move
            && event.left_down
            && self.drag != Drag::None
            && host.gesture().is_some()
        {
            let mut delta = sub_pf(at, self.press);
            let changed = match self.drag {
                Drag::Inner | Drag::Outer => {
                    if event.shift {
                        delta = self.axis_lock(self.corner, delta);
                    }
                    let q = self.start_quad(self.drag == Drag::Outer);
                    let mut to = add_pf(q[(self.corner % 4) as usize], delta);
                    if event.control {
                        to = self.snap(to, self.corner);
                    }
                    self.apply_corner(self.corner, to, event.alt, host)
                        && !self.plane_only(self.corner)
                }
                Drag::Org => {
                    let mut to = add_pf(self.start_org, delta);
                    if event.control {
                        to = self.snap(to, 8);
                    }
                    let (keep, inner) = {
                        let mut r = self.read.borrow_mut();
                        let keep = r.state.transform.org;
                        r.state.transform.org = to;
                        (keep, r.inner)
                    };
                    let ok = self.apply_inner(&inner, host, true);
                    if !ok {
                        self.read.borrow_mut().state.transform.org = keep;
                    }
                    ok
                }
                Drag::Body | Drag::Plane => {
                    if event.shift {
                        if delta.x.abs() >= delta.y.abs() {
                            delta.y = 0.0;
                        } else {
                            delta.x = 0.0;
                        }
                    }
                    self.move_quad(delta, host)
                }
                Drag::None => false,
            };
            if changed {
                self.stage_all(host);
            }
            return;
        }

        if event.kind == PointerKind::Release && event.button == PointerButton::Left {
            if self.drag == Drag::None && host.gesture().is_none() {
                return;
            }
            host.set_pointer_shape(PointerShape::Arrow);
            if !self.value_edit && !self.key_edit {
                let _ = self.finish(host);
            }
        }
    }

    fn takes_key(&self, event: &Key) -> bool {
        nudge_direction(event, false).is_some()
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        self.follow(host);
        if !self.read.borrow().valid {
            return false;
        }
        if event.release {
            if !is_arrow_key(event.key) || !self.key_edit {
                return false;
            }
            if !event.auto_repeat {
                let _ = self.finish(host);
            }
            return true;
        }
        let Some(dir) = nudge_direction(event, false) else {
            return false;
        };
        if host.gesture().is_some() && !self.key_edit {
            return false;
        }
        if host.gesture().is_none() {
            self.start_transform = self.read.borrow().state.transform;
            if !self.begin_edit(host) {
                return false;
            }
            self.key_edit = true;
        }
        {
            let r = self.read.borrow();
            self.start_inner = r.inner;
            self.start_c1 = r.c1;
            self.start_c2 = r.c2;
            self.start_org = r.state.transform.org;
        }
        let step = if event.shift { 0.1 } else { 1.0 };
        let delta = PointF::new(dir.x * step, dir.y * step);
        let moved = if self.selected >= 0 {
            let q = self.start_quad(self.selected >= 4);
            self.apply_corner(
                self.selected,
                add_pf(q[(self.selected % 4) as usize], delta),
                false,
                host,
            ) && !self.plane_only(self.selected)
        } else {
            self.drag = Drag::Plane;
            let ok = self.move_quad(delta, host);
            self.drag = Drag::None;
            ok
        };
        if moved {
            self.stage_all(host);
        }
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        self.follow(host);
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let r = self.read.borrow();
        if !r.valid {
            return out;
        }
        let view = host.view();
        let to_view = |q: &Quad| -> Quad {
            [
                view.script_to_view(q[0]),
                view.script_to_view(q[1]),
                view.script_to_view(q[2]),
                view.script_to_view(q[3]),
            ]
        };
        let outer_script = if self.plane {
            r.outer()
        } else {
            [PointF::default(); 4]
        };
        let inner = to_view(&r.inner);
        let o = if self.plane {
            to_view(&outer_script)
        } else {
            [PointF::default(); 4]
        };
        if self.grid {
            let g = if self.plane { &outer_script } else { &r.inner };
            let n = if self.plane { 8 } else { 4 };
            for k in 1..n {
                let s = k as f32 / n as f32;
                out.lines.push(OverlayLine {
                    from: view.script_to_view(from_uv(g, PointF::new(s, 0.0))),
                    to: view.script_to_view(from_uv(g, PointF::new(s, 1.0))),
                    width: 1.0,
                    argb: GRID_COLOUR,
                });
                out.lines.push(OverlayLine {
                    from: view.script_to_view(from_uv(g, PointF::new(0.0, s))),
                    to: view.script_to_view(from_uv(g, PointF::new(1.0, s))),
                    width: 1.0,
                    argb: GRID_COLOUR,
                });
            }
        }
        if self.plane {
            for i in 0..4 {
                if let Some(edge) = in_view(o[i], o[(i + 1) % 4], view) {
                    draw_dashed_line(&mut out, &edge, 6, OUTER_COLOUR);
                }
            }
        }
        for i in 0..4 {
            out.lines.push(OverlayLine {
                from: inner[i],
                to: inner[(i + 1) % 4],
                width: 2.0,
                argb: INNER_COLOUR,
            });
        }
        if self.plane {
            out.named.push(NamedHandle {
                path: o.to_vec(),
                reach: 4.0 * out.unit,
                name: 4,
                closed: true,
                filled: true,
            });
        }
        out.named.push(NamedHandle {
            path: inner.to_vec(),
            reach: 4.0 * out.unit,
            name: 3,
            closed: true,
            filled: true,
        });
        let org = view.script_to_view(r.state.transform.org);
        if self.org_mode == OrgMode::Keep {
            draw_circle(&mut out, org, self.drag == Drag::Org, 6.0);
        }
        out.lines.push(OverlayLine {
            from: PointF::new(org.x - 6.0, org.y),
            to: PointF::new(org.x + 6.0, org.y),
            width: 2.0,
            argb: ORG_COLOUR,
        });
        out.lines.push(OverlayLine {
            from: PointF::new(org.x, org.y - 6.0),
            to: PointF::new(org.x, org.y + 6.0),
            width: 2.0,
            argb: ORG_COLOUR,
        });
        out.named.push(NamedHandle {
            path: vec![org],
            reach: 8.0 * out.unit,
            name: 2,
            closed: false,
            filled: false,
        });
        for i in 0..4i32 {
            draw_rect(&mut out, inner[i as usize], self.selected == i, 5.0);
            out.named.push(NamedHandle {
                path: vec![inner[i as usize]],
                reach: 7.0 * out.unit,
                name: 0,
                closed: false,
                filled: false,
            });
        }
        if self.plane {
            for i in 0..4i32 {
                draw_circle(&mut out, o[i as usize], self.selected == i + 4, 6.0);
                out.named.push(NamedHandle {
                    path: vec![o[i as usize]],
                    reach: 8.0 * out.unit,
                    name: 1,
                    closed: false,
                    filled: false,
                });
            }
        }
        out
    }

    fn values(&self, host: &dyn VisualHost) -> Vec<ToolValue> {
        self.follow(host);
        let r = self.read.borrow();
        let t = r.state.transform;
        let valid = r.valid;
        let keep = self.org_mode == OrgMode::Keep;
        let text = |v: f64, p: usize| if valid { fmt(v, p) } else { String::new() };
        vec![
            ToolValue {
                name: "orgx".to_owned(),
                label: "X".to_owned(),
                text: text(f64::from(t.org.x), 2),
                editable: valid && keep,
                group: "Origin".to_owned(),
                step: 1.0,
                ..ToolValue::default()
            },
            ToolValue {
                name: "orgy".to_owned(),
                label: "Y".to_owned(),
                text: text(f64::from(t.org.y), 2),
                editable: valid && keep,
                group: "Origin".to_owned(),
                step: 1.0,
                ..ToolValue::default()
            },
            ToolValue {
                name: "frx".to_owned(),
                label: "X".to_owned(),
                text: text(t.frx, 2),
                editable: valid,
                group: "Rotation".to_owned(),
                unit: "\u{00b0}".to_owned(),
                step: 0.5,
                ..ToolValue::default()
            },
            ToolValue {
                name: "fry".to_owned(),
                label: "Y".to_owned(),
                text: text(t.fry, 2),
                editable: valid,
                group: "Rotation".to_owned(),
                unit: "\u{00b0}".to_owned(),
                step: 0.5,
                ..ToolValue::default()
            },
            ToolValue {
                name: "frz".to_owned(),
                label: "Z".to_owned(),
                text: text(t.frz, 2),
                editable: valid,
                group: "Rotation".to_owned(),
                unit: "\u{00b0}".to_owned(),
                step: 0.5,
                ..ToolValue::default()
            },
            ToolValue {
                name: "fax".to_owned(),
                label: "Shear".to_owned(),
                text: text(t.fax, 3),
                editable: valid,
                step: 0.01,
                ..ToolValue::default()
            },
        ]
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        edit: ValueEdit,
    ) -> bool {
        self.follow(host);
        if host.gesture().is_none() {
            self.value_edit = false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        if !self.read.borrow().valid || (host.gesture().is_some() && !self.value_edit) {
            return false;
        }
        let org = matches!(name, "orgx" | "orgy");
        if !org && !matches!(name, "frx" | "fry" | "frz" | "fax") {
            return false;
        }
        if org && self.org_mode != OrgMode::Keep {
            return false;
        }
        let opened = host.gesture().is_none();
        if opened {
            self.capture();
            if !self.begin_edit(host) {
                return false;
            }
        }
        if org {
            let mut o = self.start_org;
            if name == "orgx" {
                o.x = value as f32;
            } else {
                o.y = value as f32;
            }
            self.read.borrow_mut().state.transform.org = o;
            let start_inner = self.start_inner;
            if !self.apply_inner(&start_inner, host, true) {
                self.read.borrow_mut().state.transform.org = self.start_org;
                if opened {
                    host.cancel_gesture();
                }
                return false;
            }
        } else {
            let mut t = self.start_transform;
            match name {
                "frx" => t.frx = value,
                "fry" => t.fry = value,
                "frz" => t.frz = value,
                _ => t.fax = value,
            }
            t.fay = 0.0;
            let ok = {
                let mut r = self.read.borrow_mut();
                let q = text_to_quad(&t, &r.state.box_rect, self.screen_z);
                let has_move = r.state.has_move;
                let own_org = r.state.own_org;
                let keeps =
                    self.keeps_moving_origins(&t, host, false, has_move, own_org, &mut r.styles);
                if !convex(&q) || (self.plane && !plane_holds(&q, r.c1, r.c2)) || !keeps {
                    false
                } else {
                    r.state.transform = t;
                    r.inner = q;
                    true
                }
            };
            if !ok {
                if opened {
                    host.cancel_gesture();
                }
                return false;
            }
        }
        self.stage_all(host);
        if edit == ValueEdit::Sample {
            self.value_edit = host.gesture().is_some();
            return self.value_edit;
        }
        let before = host.session().map_or(0, |s| s.revision());
        self.value_edit = false;
        let _ = self.finish(host);
        host.session().is_some_and(|s| s.revision() != before)
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        vec![
            ToolOption {
                name: "plane".to_owned(),
                icon_role: "perspective-plane".to_owned(),
                tooltip_key: "Show surrounding plane\nA rectangle of the text\u{2019}s plane: match it to one in the shot, then place the text inside it".to_owned(),
                checked: self.plane,
                group: "Plane".to_owned(),
                ..ToolOption::default()
            },
            ToolOption {
                name: "lockOuter".to_owned(),
                icon_role: "perspective-lock-outer".to_owned(),
                tooltip_key: "Lock outer quad\nOff: the inner quad is resized within the plane. On: the outer quad is, and the inner one sets the perspective".to_owned(),
                checked: self.lock,
                enabled: self.plane,
                group: "Plane".to_owned(),
                ..ToolOption::default()
            },
            ToolOption {
                name: "grid".to_owned(),
                icon_role: "perspective-grid".to_owned(),
                tooltip_key: "Show grid".to_owned(),
                checked: self.grid,
                group: "Plane".to_owned(),
                ..ToolOption::default()
            },
            ToolOption {
                name: "orgMode".to_owned(),
                kind: ToolOptionKind::Choice,
                tooltip_key: "\\org mode".to_owned(),
                choices: vec![
                    "Centre".to_owned(),
                    "No \\fax".to_owned(),
                    "Keep".to_owned(),
                ],
                index: self.org_mode as i32,
                group: "Origin".to_owned(),
                ..ToolOption::default()
            },
        ]
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return false;
        }
        match name {
            "plane" => {
                if self.plane == (value != 0) {
                    return false;
                }
                let active = Context::from_host(host, false).active;
                let mut r = self.read.borrow_mut();
                if self.plane
                    && let Some(ref act) = active
                {
                    r.keep_plane(act, self.line);
                }
                if value != 0
                    && r.valid
                    && let Some(ref act) = active
                {
                    let (keep_c1, keep_c2) = (r.c1, r.c2);
                    r.restore_plane(act, self.line);
                    r.fit_plane();
                    if !plane_holds(&r.inner, r.c1, r.c2) {
                        r.c1 = keep_c1;
                        r.c2 = keep_c2;
                        return false;
                    }
                }
                self.plane = value != 0;
                if self.plane
                    && let Some(ref act) = active
                {
                    r.keep_plane(act, self.line);
                }
                if !self.plane && self.selected >= 4 {
                    self.selected = -1;
                }
            }
            "lockOuter" => {
                if !self.plane || self.lock == (value != 0) {
                    return false;
                }
                self.lock = value != 0;
            }
            "grid" => {
                if self.grid == (value != 0) {
                    return false;
                }
                self.grid = value != 0;
            }
            "orgMode" => {
                let next = match value {
                    0 => OrgMode::Center,
                    1 => OrgMode::NoFax,
                    2 => OrgMode::Keep,
                    _ => return false,
                };
                if self.org_mode == next {
                    return false;
                }
                self.org_mode = next;
            }
            _ => return false,
        }
        host.tool_changed();
        true
    }
}
