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

use crate::script_resolution::atoi_bytes;
use hikari_cmath_sys::ExactMaths;
use hikari_document::SubtitleDocument;
use hikari_subtitle::{Line, StyleValues, decode_styles, style_raw_fields};
use std::collections::HashMap;
use std::f64::consts::PI;

const DEG: f64 = 180.0 / PI;
const MAX_STYLE_BYTES: usize = 64 * 1024;
const MAX_PARSED: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

pub type Quad = [PointF; 4];

#[derive(Debug, Clone, Copy, PartialEq)]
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
            pos: PointF::default(),
            org: PointF::default(),
            frx: 0.0,
            fry: 0.0,
            frz: 0.0,
            fax: 0.0,
            fay: 0.0,
            fscx: 100.0,
            fscy: 100.0,
            bord: PointF::default(),
            shad: PointF::default(),
            an: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxRect {
    pub top_left: PointF,
    pub bottom_right: PointF,
    pub line_height: f64,
}

impl Default for BoxRect {
    fn default() -> Self {
        Self {
            top_left: PointF::default(),
            bottom_right: PointF::default(),
            line_height: -1.0,
        }
    }
}

impl BoxRect {
    pub fn width(self) -> f64 {
        (self.bottom_right.x - self.top_left.x) as f64
    }

    pub fn height(self) -> f64 {
        (self.bottom_right.y - self.top_left.y) as f64
    }

    pub fn layout_height(self) -> f64 {
        if self.line_height >= 0.0 {
            self.line_height
        } else {
            self.height()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgMode {
    Center,
    NoFax,
    Keep,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextExtents {
    pub width: f64,
    pub height: f64,
    pub descent: f64,
    pub extlead: f64,
}

pub trait TextMeasurePort {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents>;
}

pub type LeasedFontFn<'a> = &'a dyn Fn(&str) -> bool;
pub type FallbackLeasedFn<'a> = &'a dyn Fn(&str, bool, bool, &str) -> bool;

#[derive(Default)]
pub struct TextMeasure<'a> {
    pub port: Option<&'a mut dyn TextMeasurePort>,
    pub leased: Option<LeasedFontFn<'a>>,
    pub falls_back_to_leased: Option<FallbackLeasedFn<'a>>,
}

pub struct Reader<'doc, 'm, 'opt> {
    pub document: Option<&'doc SubtitleDocument>,
    pub width: i32,
    pub height: i32,
    pub time_ms: Option<i64>,
    pub measure: Option<&'m mut TextMeasure<'opt>>,
}

#[derive(Debug, Clone, Default)]
pub struct LineState {
    pub transform: Transform,
    pub bounds: BoxRect,
    pub has_move: bool,
    pub move_points: [f64; 4],
    pub move_times: String,
    pub stacks: bool,
    pub own_org: bool,
}

#[derive(Clone, Copy, Default)]
struct V2 {
    x: f64,
    y: f64,
}

impl std::ops::Add for V2 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
        }
    }
}

impl std::ops::Sub for V2 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
        }
    }
}

impl V2 {
    fn scale(self, k: f64) -> Self {
        Self {
            x: k * self.x,
            y: k * self.y,
        }
    }

    fn dot(self, rhs: Self) -> f64 {
        self.x * rhs.x + self.y * rhs.y
    }

    fn from_pf(p: PointF) -> Self {
        Self {
            x: p.x as f64,
            y: p.y as f64,
        }
    }

    fn to_pf(self) -> PointF {
        PointF {
            x: self.x as f32,
            y: self.y as f32,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct V3 {
    x: f64,
    y: f64,
    z: f64,
}

impl std::ops::Add for V3 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
            z: self.z + rhs.z,
        }
    }
}

impl std::ops::Sub for V3 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
            z: self.z - rhs.z,
        }
    }
}

impl V3 {
    fn scale(self, k: f64) -> Self {
        Self {
            x: k * self.x,
            y: k * self.y,
            z: k * self.z,
        }
    }

    fn cross(self, rhs: Self) -> Self {
        Self {
            x: self.y * rhs.z - self.z * rhs.y,
            y: self.z * rhs.x - self.x * rhs.z,
            z: self.x * rhs.y - self.y * rhs.x,
        }
    }
}

fn turn_z(p: V3, frz: f64) -> V3 {
    let (s, c) = frz.exact_sin_cos();
    let ns = -s;
    V3 {
        x: p.x * c - p.y * ns,
        y: p.x * ns + p.y * c,
        z: p.z,
    }
}

fn turn_x(p: V3, frx: f64) -> V3 {
    let (s, c) = frx.exact_sin_cos();
    let ns = -s;
    V3 {
        x: p.x,
        y: p.y * c - p.z * ns,
        z: p.y * ns + p.z * c,
    }
}

fn turn_y(p: V3, fry: f64) -> V3 {
    let (s, c) = fry.exact_sin_cos();
    V3 {
        x: p.x * c - p.z * s,
        y: p.y,
        z: p.x * s + p.z * c,
    }
}

fn solve_2x2(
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

fn parse_prefix_f64(s: &str) -> Option<(f64, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let start = i;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut has_digits = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        has_digits = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            has_digits = true;
            i += 1;
        }
    }
    if !has_digits {
        return None;
    }
    let mut end = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut e = i + 1;
        if e < bytes.len() && (bytes[e] == b'+' || bytes[e] == b'-') {
            e += 1;
        }
        let exp_digits_start = e;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > exp_digits_start {
            end = e;
        }
    }
    let v = s[start..end].parse::<f64>().ok()?;
    v.is_finite().then_some((v, end))
}

fn number(s: &str) -> Option<f64> {
    parse_prefix_f64(s).map(|(v, _)| v)
}

fn style_number(bytes: &[u8], fallback: f64) -> f64 {
    let Ok(s) = std::str::from_utf8(bytes) else {
        return fallback;
    };
    let trimmed = s.trim_start();
    if trimmed.is_empty() {
        return fallback;
    }
    parse_prefix_f64(trimmed)
        .map(|(v, _)| v)
        .unwrap_or(fallback)
}

fn trim_end_blank(s: &str) -> &str {
    s.trim_end_matches([' ', '\t'])
}

fn trim_start_blank(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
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
        value = trim_start_blank(value);
        let comma = value
            .find([',', '\\'])
            .filter(|&pos| value.as_bytes()[pos] != b'\\');
        let raw = match comma {
            Some(c) => &value[..c],
            None => value,
        };
        let part = trim_end_blank(raw);
        if !part.is_empty() {
            out.push(number(part).unwrap_or(f64::NAN));
        }
        let Some(c) = comma else {
            break;
        };
        value = &value[c + 1..];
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

const NAMES: [&str; 30] = [
    "xbord", "ybord", "xshad", "yshad", "fscx", "fscy", "bord", "shad", "move", "pos", "org",
    "frx", "fry", "frz", "fax", "fay", "an", "fr", "fs", "fn", "p", "a", "t", "r", "q", "fsp", "b",
    "i", "pbo", "fsc",
];

const OUTLINE_TAGS: [&str; 6] = ["bord", "xbord", "ybord", "shad", "xshad", "yshad"];

fn name_of(token: &str) -> &'static str {
    for &name in &NAMES {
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
        let mut depth = 0u32;
        while j < bytes.len() {
            match bytes[j] {
                b'(' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                b'\\' if depth == 0 => break,
                _ => {}
            }
            j += 1;
        }
        let token = trim_start_blank(&block[i + 1..j]);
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

fn blocks_of(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'{' | b'}') {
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

fn shows_content(text: &str) -> bool {
    let hidden: usize = blocks_of(text)
        .iter()
        .map(|(open, close)| close + 1 - open)
        .sum();
    hidden < text.len()
}

fn positional(tag: Tag<'_>) -> Option<Vec<f64>> {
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

fn tail_of(tag: Tag<'_>) -> &str {
    let v = tag.value;
    if v.starts_with('(') {
        return match v.find(')') {
            Some(close) => &v[close + 1..],
            None => "",
        };
    }
    let bytes = v.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    match parse_prefix_f64(&v[i..]) {
        Some((_, consumed)) => &v[i + consumed..],
        None => &v[i..],
    }
}

fn fmt_num(v: f64, precision: usize) -> String {
    let mut s = format!("{v:.precision$}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s.clear();
        s.push('0');
    }
    s
}

fn alignment_of_a(mut a: i32) -> i32 {
    if (a & 3) == 0 {
        a = 5;
    }
    let h = a & 3;
    if (a & 4) != 0 {
        h + 6
    } else if (a & 8) != 0 {
        h + 3
    } else {
        h
    }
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
    PointF { x: h, y: v }
}

/// Default ASS alignment position for `line` in `style` when neither `\pos` nor `\move` is set.
pub fn default_position(
    line: &Line,
    style: &StyleValues,
    an: i32,
    width: i32,
    height: i32,
) -> PointF {
    let margin_or = |own: i64, style_margin: &[u8]| -> i32 {
        if own != 0 {
            own as i32
        } else {
            atoi_bytes(style_margin)
        }
    };
    let x = if an % 3 == 2 {
        let ml = margin_or(line.margin_left.value, &style.margin_left);
        let mr = margin_or(line.margin_right.value, &style.margin_right);
        (width + ml - mr) as f32 / 2.0
    } else if an % 3 == 0 {
        let mr = margin_or(line.margin_right.value, &style.margin_right);
        width as f32 - mr as f32
    } else {
        margin_or(line.margin_left.value, &style.margin_left) as f32
    };
    let y = if an < 4 {
        let mv = margin_or(line.margin_vertical.value, &style.margin_vertical);
        height as f32 - mv as f32
    } else if an < 7 {
        height as f32 / 2.0
    } else {
        margin_or(line.margin_vertical.value, &style.margin_vertical) as f32
    };
    PointF { x, y }
}

/// libass's camera distance in script units: `20000 / 64` in layout pixels.
pub fn screen_z(script_height: i32, layout_height: i32) -> f64 {
    if script_height <= 0 || layout_height <= 0 {
        return 312.5;
    }
    312.5 * (script_height as f64) / (layout_height as f64)
}

pub fn text_to_quad(t: &Transform, bounds: BoxRect, z: f64) -> Quad {
    let shift = anchor_shift(t.an);
    let w = bounds.width();
    let h = bounds.layout_height();
    let corners = [
        V2 {
            x: bounds.top_left.x as f64,
            y: bounds.top_left.y as f64,
        },
        V2 {
            x: bounds.bottom_right.x as f64,
            y: bounds.top_left.y as f64,
        },
        V2 {
            x: bounds.bottom_right.x as f64,
            y: bounds.bottom_right.y as f64,
        },
        V2 {
            x: bounds.top_left.x as f64,
            y: bounds.bottom_right.y as f64,
        },
    ];
    let mut out = [PointF::default(); 4];
    for (i, corner) in corners.iter().enumerate() {
        let mut p = *corner;
        p = V2 {
            x: p.x + p.y * t.fax,
            y: p.x * t.fay + p.y,
        };
        p = p + V2 {
            x: -w * shift.x as f64,
            y: -h * shift.y as f64,
        };
        p = V2 {
            x: p.x * t.fscx / 100.0,
            y: p.y * t.fscy / 100.0,
        };
        p = p + V2::from_pf(t.pos) - V2::from_pf(t.org);
        let mut q = V3 {
            x: p.x,
            y: p.y,
            z: 0.0,
        };
        q = turn_z(q, t.frz / DEG);
        q = turn_x(q, t.frx / DEG);
        q = turn_y(q, t.fry / DEG);
        let k = z / (q.z + z);
        out[i] = (V2 {
            x: q.x * k,
            y: q.y * k,
        } + V2::from_pf(t.org))
        .to_pf();
    }
    out
}

pub fn shown_position(t: &Transform, z: f64) -> PointF {
    let p = V2::from_pf(t.pos) - V2::from_pf(t.org);
    let q = turn_y(
        turn_x(
            turn_z(
                V3 {
                    x: p.x,
                    y: p.y,
                    z: 0.0,
                },
                t.frz / DEG,
            ),
            t.frx / DEG,
        ),
        t.fry / DEG,
    );
    let k = z / (q.z + z);
    (V2 {
        x: q.x * k,
        y: q.y * k,
    } + V2::from_pf(t.org))
    .to_pf()
}

pub fn centre(q: &Quad) -> PointF {
    let d1 = V2::from_pf(q[2]) - V2::from_pf(q[0]);
    let d2 = V2::from_pf(q[1]) - V2::from_pf(q[3]);
    let b = V2::from_pf(q[3]) - V2::from_pf(q[0]);
    let (la1, _) = solve_2x2(d1.x, d2.x, d1.y, d2.y, b.x, b.y);
    (V2::from_pf(q[0]) + d1.scale(la1)).to_pf()
}

pub fn quad_to_transform(
    quad: &Quad,
    bounds: BoxRect,
    mode: OrgMode,
    from: &Transform,
    f: f64,
) -> Option<Transform> {
    let mut q0 = V2::from_pf(quad[0]);
    let mut q1 = V2::from_pf(quad[1]);
    let mut q2 = V2::from_pf(quad[2]);
    let mut q3 = V2::from_pf(quad[3]);

    let diag = q2 - q0;
    let side2 = q1 - q2;
    let side3 = q3 - q2;
    let (z1, z3) = solve_2x2(side2.x, side3.x, side2.y, side3.y, -diag.x, -diag.y);

    let midpoint = V2::from_pf(centre(quad));
    let mut org = V2::from_pf(from.org);
    match mode {
        OrgMode::Center => org = midpoint,
        OrgMode::NoFax => {
            let v1 = q1 - q0;
            let v3 = q3 - q0;
            let a = (1.0 - z1) * (1.0 - z3);
            let b = v1.scale(z1) + v3.scale(z3) - (v1 + v3).scale(z1 * z3);
            let c = z1 * z3 * v1.dot(v3) + (z1 - 1.0) * (z3 - 1.0) * f * f;
            let mut t = q0 - midpoint;
            if a == 0.0 {
                let bb = b.dot(b);
                if bb != 0.0 {
                    t = t + b.scale((c - t.dot(b)) / bb);
                }
            } else {
                let circle_centre = b.scale(1.0 / (2.0 * a));
                let sqradius = (b.dot(b) / (4.0 * a) - c) / a;
                if sqradius <= 0.0 {
                    t = circle_centre;
                } else {
                    let radius = sqradius.sqrt();
                    let to_t = t - circle_centre;
                    let len = to_t.dot(to_t).sqrt();
                    t = if len == 0.0 {
                        circle_centre + V2 { x: radius, y: 0.0 }
                    } else {
                        circle_centre + to_t.scale(radius / len)
                    };
                }
            }
            org = q0 - t;
        }
        OrgMode::Keep => {}
    }

    q0 = q0 - org;
    q1 = q1 - org;
    q2 = q2 - org;
    q3 = q3 - org;
    let mut r = [
        V3 {
            x: q0.x,
            y: q0.y,
            z: f,
        },
        V3 {
            x: q1.x,
            y: q1.y,
            z: f,
        }
        .scale(z1),
        V3 {
            x: q2.x,
            y: q2.y,
            z: f,
        }
        .scale(z1 + z3 - 1.0),
        V3 {
            x: q3.x,
            y: q3.y,
            z: f,
        }
        .scale(z3),
    ];

    let side0 = r[1] - r[0];
    let side1 = r[3] - r[0];
    let (la0, la1) = solve_2x2(side0.x, side1.x, side0.y, side1.y, -r[0].x, -r[0].y);
    let orgz = (r[0] + side0.scale(la0) + side1.scale(la1)).z;
    for p in &mut r {
        *p = p.scale(f / orgz)
            - V3 {
                x: 0.0,
                y: 0.0,
                z: f,
            };
    }

    let mut n = (r[1] - r[0]).cross(r[3] - r[0]);
    let mut fry = (-n.x / n.z).exact_atan();
    if n.z < 0.0 {
        fry += PI;
    }
    n = turn_y(n, -fry);
    let frx = (n.y / n.z).exact_atan();
    for p in &mut r {
        *p = turn_x(turn_y(*p, -fry), -frx);
    }
    let mut ab = r[1] - r[0];
    let mut frz = (-ab.y / ab.x).exact_atan();
    if ab.x < 0.0 {
        frz += PI;
    }
    for p in &mut r {
        *p = turn_z(*p, -frz);
    }

    ab = r[1] - r[0];
    let ad = r[3] - r[0];
    let rawfax = ad.x / ad.y;
    let quadwidth = (ab.x * ab.x + ab.y * ab.y).sqrt();
    let quadheight = ad.y.abs();
    if !bounds.width().is_finite()
        || !bounds.height().is_finite()
        || bounds.width() <= 0.0
        || bounds.height() <= 0.0
    {
        return None;
    }
    let scalex = quadwidth / bounds.width();
    let scaley = quadheight / bounds.height();

    let mut t = *from;
    t.org = org.to_pf();
    t.frx = frx * DEG;
    t.fry = fry * DEG;
    t.frz = frz * DEG;
    t.fax = rawfax * scaley / scalex;
    t.fay = 0.0;
    t.fscx = 100.0 * scalex;
    t.fscy = 100.0 * scaley;
    let shift = anchor_shift(from.an);
    let start = V2 {
        x: bounds.top_left.x as f64 + (bounds.top_left.y as f64) * t.fax,
        y: bounds.top_left.y as f64,
    };
    t.pos =
        (org + V2 {
            x: r[0].x,
            y: r[0].y,
        } - V2 {
            x: scalex * start.x,
            y: scaley * start.y,
        } + V2 {
            x: quadwidth * shift.x as f64,
            y: scaley * bounds.layout_height() * shift.y as f64,
        })
        .to_pf();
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
    t.bord = V2 {
        x: from.bord.x as f64 * kx,
        y: from.bord.y as f64 * ky,
    }
    .to_pf();
    t.shad = V2 {
        x: from.shad.x as f64 * kx,
        y: from.shad.y as f64 * ky,
    }
    .to_pf();

    let check = [
        t.frx,
        t.fry,
        t.frz,
        t.fax,
        t.fscx,
        t.fscy,
        t.pos.x as f64,
        t.pos.y as f64,
        t.org.x as f64,
        t.org.y as f64,
        t.bord.x as f64,
        t.bord.y as f64,
        t.shad.x as f64,
        t.shad.y as f64,
    ];
    if check.iter().any(|v| !v.is_finite()) {
        return None;
    }
    Some(t)
}

pub struct StyleCache {
    styles: Vec<StyleValues>,
    last_by_name: HashMap<Vec<u8>, usize>,
    oversized: Vec<bool>,
    builtin: StyleValues,
}

impl StyleCache {
    pub fn from_document(document: Option<&SubtitleDocument>) -> Self {
        let styles = document.map(decode_styles).unwrap_or_default();
        let mut last_by_name = HashMap::with_capacity(styles.len());
        let mut oversized = Vec::with_capacity(styles.len());
        for (i, s) in styles.iter().enumerate() {
            let name = if s.name.is_empty() {
                b"Default".to_vec()
            } else {
                s.name.clone()
            };
            last_by_name.insert(name, i);
            oversized.push(style_bytes(s) > MAX_STYLE_BYTES);
        }
        let builtin = StyleValues {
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
            encoding: b"1".to_vec(),
            ..StyleValues::default()
        };
        Self {
            styles,
            last_by_name,
            oversized,
            builtin,
        }
    }

    fn find_idx(&self, mut name: &[u8]) -> Option<usize> {
        while let Some(rest) = name.strip_prefix(b"*") {
            name = rest;
        }
        self.last_by_name
            .get(name)
            .filter(|_| !name.eq_ignore_ascii_case(b"default"))
            .or_else(|| self.last_by_name.get(b"Default".as_slice()))
            .copied()
    }

    fn line_style(&self, name: &[u8]) -> &StyleValues {
        self.find_idx(name)
            .map_or(&self.builtin, |i| &self.styles[i])
    }

    fn is_oversized(&self, name: &[u8]) -> bool {
        self.find_idx(name).is_some_and(|i| self.oversized[i])
    }

    fn reset_target<'a>(&'a self, name: &str) -> Option<(&'a StyleValues, bool)> {
        let trimmed = trim_end_blank(name);
        if trimmed.is_empty() {
            return None;
        }
        if let Some(&i) = self.last_by_name.get(trimmed.as_bytes()) {
            return Some((&self.styles[i], false));
        }
        if trimmed == "Default" {
            return Some((&self.builtin, true));
        }
        None
    }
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

struct Leading<'a> {
    tags: Vec<Tag<'a>>,
    drawing: &'a str,
    p: i32,
    pbo: f64,
    more: bool,
}

fn leading_of(text: &str) -> Leading<'_> {
    let mut tags = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b'{' {
        let Some(rel) = text[i..].find('}') else {
            break;
        };
        let close = i + rel;
        tags.extend(tags_of(&text[i + 1..close]));
        i = close + 1;
    }
    let mut p = 0i32;
    let mut pbo = 0.0f64;
    for tag in &tags {
        if tag.name == "p" {
            p = number(tag.value).unwrap_or(0.0) as i32;
        } else if tag.name == "pbo" {
            pbo = number(tag.value).unwrap_or(0.0);
        }
    }
    let mut drawing = "";
    let mut more = false;
    if p > 0 {
        let end = text[i..].find('{').map(|rel| i + rel);
        drawing = match end {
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
            more = k < rest.len();
        }
    }
    Leading {
        tags,
        drawing,
        p,
        pbo,
        more,
    }
}

fn after_last_reset(tags: &[Tag<'_>]) -> usize {
    let mut from = tags.len();
    while from > 0 && tags[from - 1].name != "r" {
        from -= 1;
    }
    from
}

fn animates_the_quad(tag: Tag<'_>) -> bool {
    const STILL: [&str; 14] = [
        "1c", "2c", "3c", "4c", "1a", "2a", "3a", "4a", "alpha", "blur", "be", "clip", "iclip", "c",
    ];
    if tag.name != "t" {
        return false;
    }
    let Some(first) = tag.value.find('\\') else {
        return false;
    };
    for inner in tags_of(&tag.value[first..]) {
        let still = inner.name.is_empty() && STILL.iter().any(|&n| inner.value.starts_with(n));
        if !still {
            return true;
        }
    }
    false
}

fn animates_the_box(text: &str) -> bool {
    for (open, close) in blocks_of(text) {
        for tag in tags_of(&text[open + 1..close]) {
            if animates_the_quad(tag) {
                return true;
            }
        }
    }
    false
}

fn scrolls(line: &Line) -> bool {
    if line.effect.starts_with(b"Banner;") {
        return true;
    }
    if !line.effect.starts_with(b"Scroll up;") && !line.effect.starts_with(b"Scroll down;") {
        return false;
    }
    line.effect.iter().filter(|&&b| b == b';').count() >= 3
}

fn line_text(line: &Line) -> String {
    let raw = if line.translation().is_empty() {
        &line.text
    } else {
        line.translation()
    };
    String::from_utf8_lossy(raw).into_owned()
}

fn drawing_number(code: &str, idx: &mut usize) -> Option<f64> {
    let bytes = code.as_bytes();
    let mut k = *idx;
    while k < bytes.len() && (bytes[k] == b' ' || (bytes[k] >= b'\t' && bytes[k] <= b'\r')) {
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
            k += 1;
        } else if bytes[k] == b'.' && !point {
            point = true;
            k += 1;
        } else {
            break;
        }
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
    let slice = &code[number_start..k];
    let v = slice.parse::<f64>().unwrap_or(0.0);
    *idx = k;
    Some(v)
}

fn drawing_bounds(code: &str) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    let mut add = |x: f64, y: f64| match &mut bounds {
        None => bounds = Some([x, y, x, y]),
        Some(b) => {
            b[0] = b[0].min(x);
            b[1] = b[1].min(y);
            b[2] = b[2].max(x);
            b[3] = b[3].max(y);
        }
    };
    let read_point = |i: &mut usize| -> Option<(f64, f64)> {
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
        let read_many =
            |i: &mut usize, batch: usize, points: &mut usize, add: &mut dyn FnMut(f64, f64)| {
                let mut buf = [(0.0f64, 0.0f64); 3];
                let mut n = 0usize;
                while *i < bytes.len() {
                    let Some(pt) = read_point(i) else {
                        break;
                    };
                    buf[n] = pt;
                    n += 1;
                    if n != batch {
                        continue;
                    }
                    for &(x, y) in &buf[..n] {
                        add(x, y);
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
                    let Some((x, y)) = read_point(&mut i) else {
                        continue;
                    };
                    if !m_seen {
                        return None;
                    }
                    add(x, y);
                    points += 1;
                    root = true;
                }
                read_many(&mut i, 1, &mut points, &mut add);
            }
            b'l' if root => read_many(&mut i, 1, &mut points, &mut add),
            b'b' if root => read_many(&mut i, 3, &mut points, &mut add),
            b's' if root => {
                let mut k = i;
                let mut pts = [(0.0, 0.0); 3];
                let mut ok = true;
                for slot in &mut pts {
                    if let Some(p) = read_point(&mut k) {
                        *slot = p;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    for _ in 0..3 {
                        if read_point(&mut i).is_none() {
                            break;
                        }
                    }
                    continue;
                }
                i = k;
                for (x, y) in pts {
                    add(x, y);
                }
                points += 3;
                if points >= 3 {
                    read_many(&mut i, 1, &mut points, &mut add);
                }
            }
            b'p' if points >= 3 => read_many(&mut i, 1, &mut points, &mut add),
            _ => {}
        }
    }
    if root { bounds } else { None }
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

#[allow(clippy::too_many_arguments)]
fn measure_box(
    reader: &mut Reader<'_, '_, '_>,
    styles: &StyleCache,
    line: &Line,
    text: &str,
    style: &StyleValues,
    lead: &Leading<'_>,
    edited: bool,
    budget: &mut MeasureBudget,
) -> Option<BoxRect> {
    if animates_the_box(text) {
        return None;
    }
    if lead.p > 0 {
        if lead.more || lead.drawing.len() > budget.drawn {
            return None;
        }
        budget.drawn -= lead.drawing.len();
        let k = 2.0f64.powi(1 - lead.p);
        let bounds = drawing_bounds(lead.drawing)?;
        let minx = bounds[0] * k;
        let miny = bounds[1] * k;
        let maxx = bounds[2] * k;
        let maxy = bounds[3] * k;
        let height = maxy - miny;
        let pbo = lead.pbo * k;
        let dy = (pbo - height).max(0.0);
        let mut rect = BoxRect {
            top_left: PointF {
                x: minx as f32,
                y: (miny + dy) as f32,
            },
            bottom_right: PointF {
                x: maxx as f32,
                y: (maxy + dy) as f32,
            },
            line_height: -1.0,
        };
        if pbo < 0.0 || pbo > height {
            rect.line_height = (height - pbo).max(0.0) + pbo.max(0.0);
        }
        return Some(rect);
    }
    reader.measure.as_ref().and_then(|m| m.port.as_ref())?;
    let from = after_last_reset(&lead.tags);
    let mut builtin = styles.find_idx(&line.style).is_none();
    let current = if from > 0 {
        if let Some((reset, is_builtin)) = styles.reset_target(lead.tags[from - 1].value) {
            builtin = is_builtin;
            reset
        } else {
            style
        }
    } else {
        style
    };
    let style_spacing = || fmt_num(style_number(&current.spacing, 0.0).max(0.0), 4).into_bytes();
    let mut s = current.clone();
    s.spacing = style_spacing();
    let mut size = style_number(&current.fontsize, 0.0);
    let style_scale_x = style_number(&current.scale_x, 100.0).max(0.0);
    let mut scale_x = style_scale_x;
    for tag in &lead.tags[from..] {
        let n = number(tag.value);
        match tag.name {
            "fsp" => {
                s.spacing = match n {
                    Some(v) => fmt_num(v, 4).into_bytes(),
                    None => style_spacing(),
                };
            }
            "b" => {
                let w = n.map(|v| v as i32).unwrap_or(-1);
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
                let v = n.map(|v| v as i32).unwrap_or(-1);
                s.italic = if v == 0 || v == 1 {
                    v == 1
                } else {
                    current.italic
                };
            }
            "fscx" => scale_x = n.map(|v| v.max(0.0)).unwrap_or(style_scale_x),
            "fsc" => scale_x = style_scale_x,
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
                    style_number(&current.fontsize, 0.0)
                };
            }
            "fn" => {
                let name = trim_start_blank(trim_end_blank(tag.value));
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
        || reader
            .measure
            .as_ref()
            .and_then(|m| m.leased)
            .is_some_and(|leased| leased(&font_str))
    {
        return None;
    }
    s.fontsize = fmt_num(size, 4).into_bytes();
    s.scale_x = b"100".to_vec();
    s.scale_y = b"100".to_vec();
    let fields: Vec<String> = style_raw_fields(&s)
        .into_iter()
        .map(|f| String::from_utf8_lossy(&f).into_owned())
        .collect();

    let wrap_of = || -> i32 {
        let n = reader
            .document
            .and_then(|d| d.script_info(b"WrapStyle"))
            .map(atoi_bytes)
            .unwrap_or(0);
        if (0..=3).contains(&n) { n } else { 0 }
    };
    let mut wrap = wrap_of();
    if budget.rows == 0 {
        return None;
    }
    let mut shown = 0usize;
    let mut lines: Vec<String> = vec![String::new()];
    let last_close = text.rfind('}');
    const GLYPH_TAGS: [&str; 15] = [
        "fs", "fn", "fscx", "fscy", "fsc", "fsp", "b", "i", "frx", "fry", "frz", "fr", "fax",
        "fay", "r",
    ];
    let mut started = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'{'
            && let Some(lc) = last_close
            && i < lc
        {
            let close = i + text[i..].find('}')?;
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
        if b == b'\\' && i + 1 < bytes.len() {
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
                let ch = match next {
                    b'n' => ' ',
                    b'h' => '\u{00A0}',
                    b'{' => '{',
                    _ => '}',
                };
                lines.last_mut().unwrap().push(ch);
                started = true;
                i += 2;
                shown += 1;
                if shown > budget.shown {
                    return None;
                }
                continue;
            }
        }
        let ch = text[i..].chars().next()?;
        lines
            .last_mut()
            .unwrap()
            .push(if ch == '\t' { ' ' } else { ch });
        started = true;
        i += ch.len_utf8();
        shown += ch.len_utf16();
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
    let spaced = style_number(&s.spacing, 0.0) != 0.0;
    let mut all = String::new();
    for piece in &lines {
        if spaced && piece.chars().any(|c| c.len_utf16() > 1) {
            return None;
        }
        all.push_str(piece);
    }
    if reader
        .measure
        .as_ref()
        .and_then(|m| m.falls_back_to_leased)
        .is_some_and(|fb| fb(&font_str, s.bold, s.italic, &all))
    {
        return None;
    }
    let measure = reader.measure.as_deref_mut()?.port.as_deref_mut()?;
    let mut width = 0.0f64;
    let mut height = 0.0f64;
    for piece in &lines {
        let arg = if piece.is_empty() {
            " "
        } else {
            piece.as_str()
        };
        let e = measure.measure(&fields, arg)?;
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
                style_number(style_margin, 0.0)
            }
        };
        let room = reader.width as f64
            - margin(line.margin_left.value, &style.margin_left)
            - margin(line.margin_right.value, &style.margin_right);
        if width * scale_x / 100.0 > room {
            return None;
        }
    }
    Some(BoxRect {
        top_left: PointF { x: 0.0, y: 0.0 },
        bottom_right: PointF {
            x: width as f32,
            y: height as f32,
        },
        line_height: -1.0,
    })
}

pub fn read_tags(reader: &Reader<'_, '_, '_>, line: &Line, styles: &StyleCache) -> LineState {
    let text = line_text(line);
    let style = styles.line_style(&line.style);
    let mut out = LineState::default();
    let t = &mut out.transform;
    let raw_an = style_number(&style.alignment, 2.0) as i32;
    t.an = if (1..=9).contains(&raw_an) { raw_an } else { 2 };
    let apply_style = |t: &mut Transform, st: &StyleValues| {
        t.frx = 0.0;
        t.fry = 0.0;
        t.fax = 0.0;
        t.fay = 0.0;
        t.frz = style_number(&st.angle, 0.0);
        t.fscx = style_number(&st.scale_x, 100.0).max(0.0);
        t.fscy = style_number(&st.scale_y, 100.0).max(0.0);
        let bord = style_number(&st.outline_width, 0.0).max(0.0) as f32;
        let shad = style_number(&st.shadow, 0.0).max(0.0) as f32;
        t.bord = PointF { x: bord, y: bord };
        t.shad = PointF { x: shad, y: shad };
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
                let Some(a) = positional(tag) else {
                    continue;
                };
                if tag.name == "pos" {
                    pos = Some(V2 { x: a[0], y: a[1] });
                    continue;
                }
                out.has_move = true;
                out.move_points = [a[0], a[1], a[2], a[3]];
                if a.len() == 6 {
                    out.move_times =
                        format!(",{},{}", fmt_num(a[4].trunc(), 0), fmt_num(a[5].trunc(), 0));
                }
                let (mut t1, mut t2) = if a.len() == 6 {
                    (a[4].trunc(), a[5].trunc())
                } else {
                    (0.0, 0.0)
                };
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }
                if t1 <= 0.0 && t2 <= 0.0 {
                    t1 = 0.0;
                    t2 = ((line.end.value.microseconds() - line.start.value.microseconds()) / 1000)
                        as f64;
                }
                let now = match reader.time_ms {
                    Some(ms) => (ms - line.start.value.microseconds() / 1000) as f64,
                    None => 0.0,
                };
                let k = if now <= t1 {
                    0.0
                } else if now >= t2 {
                    1.0
                } else {
                    (now - t1) / (t2 - t1)
                };
                pos = Some(V2 {
                    x: a[0] + (a[2] - a[0]) * k,
                    y: a[1] + (a[3] - a[1]) * k,
                });
            } else if tag.name == "org" && org.is_none() {
                if let Some(a) = positional(tag) {
                    org = Some(V2 { x: a[0], y: a[1] });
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
            .map(|(st, _)| st)
            .unwrap_or(style)
    } else {
        style
    };
    if from > 0 {
        apply_style(t, current);
    }
    for tag in &lead.tags[from..] {
        if tag.name == "fsc" {
            t.fscx = style_number(&current.scale_x, 100.0).max(0.0);
            t.fscy = style_number(&current.scale_y, 100.0).max(0.0);
            continue;
        }
        let mut v = match number(tag.value) {
            Some(v) => v,
            None => match tag.name {
                "frx" | "fry" | "fax" | "fay" => 0.0,
                "frz" | "fr" => style_number(&current.angle, 0.0),
                "fscx" => style_number(&current.scale_x, 100.0),
                "fscy" => style_number(&current.scale_y, 100.0),
                "bord" | "xbord" | "ybord" => style_number(&current.outline_width, 0.0),
                "shad" | "xshad" | "yshad" => style_number(&current.shadow, 0.0),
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
            "bord" => {
                t.bord = PointF {
                    x: v as f32,
                    y: v as f32,
                }
            }
            "xbord" => t.bord.x = v as f32,
            "ybord" => t.bord.y = v as f32,
            "shad" => {
                t.shad = PointF {
                    x: v as f32,
                    y: v as f32,
                }
            }
            "xshad" => t.shad.x = v as f32,
            "yshad" => t.shad.y = v as f32,
            _ => {}
        }
    }

    let resolved_pos = match pos {
        Some(p) => p,
        None => {
            out.stacks = org.is_none() && !timed && !scrolls(line) && shows_content(&text);
            V2::from_pf(default_position(
                line,
                style,
                t.an,
                reader.width,
                reader.height,
            ))
        }
    };
    t.pos = resolved_pos.to_pf();
    t.org = org.map(V2::to_pf).unwrap_or(t.pos);
    out.own_org = org.is_some();
    out
}

pub fn read_line(
    reader: &mut Reader<'_, '_, '_>,
    line: &Line,
    styles: &StyleCache,
) -> Option<LineState> {
    let mut budget = MeasureBudget::default();
    let raw_size = if line.translation().is_empty() {
        line.text.len()
    } else {
        line.translation().len()
    };
    if scrolls(line) || raw_size > budget.parsed {
        return None;
    }
    budget.parsed -= raw_size;
    if styles.is_oversized(&line.style) {
        return None;
    }
    let mut out = read_tags(reader, line, styles);
    let text = line_text(line);
    let lead = leading_of(&text);
    let style = styles.line_style(&line.style);
    let bounds = measure_box(reader, styles, line, &text, style, &lead, true, &mut budget)?;
    out.bounds = bounds;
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
    if out.is_empty() || !out.starts_with('{') || !out.contains('}') {
        out.insert_str(0, "{}");
    }

    let mut moved = false;
    let mut own_org = false;
    for (open, close) in blocks_of(&out) {
        for tag in tags_of(&out[open + 1..close]) {
            if tag.name == "org" && positional(tag).is_some() {
                own_org = true;
            }
        }
    }
    let mut move_replace: Option<(usize, usize, String)> = None;
    'outer: for (open, close) in blocks_of(&out) {
        for tag in tags_of(&out[open + 1..close]) {
            if tag.name != "pos" && tag.name != "move" {
                continue;
            }
            let Some(a) = positional(tag) else {
                continue;
            };
            if tag.name == "move"
                && let Some(from_pt) = moved_from
            {
                let dx = t.pos.x as f64 - from_pt.x as f64;
                let dy = t.pos.y as f64 - from_pt.y as f64;
                let mut mv = format!(
                    "\\move({},{},{},{}",
                    fmt_num(a[0] + dx, 2),
                    fmt_num(a[1] + dy, 2),
                    fmt_num(a[2] + dx, 2),
                    fmt_num(a[3] + dy, 2)
                );
                if a.len() == 6 {
                    mv.push(',');
                    mv.push_str(&fmt_num(a[4].trunc(), 0));
                    mv.push(',');
                    mv.push_str(&fmt_num(a[5].trunc(), 0));
                }
                mv.push(')');
                mv.push_str(tail_of(tag));
                move_replace = Some((open + 1 + tag.from, open + 1 + tag.to, mv));
                moved = true;
            }
            break 'outer;
        }
    }
    if let Some((from, to, replacement)) = move_replace {
        out.replace_range(from..to, &replacement);
    }

    let mut leading = Vec::new();
    let mut idx = 0;
    while idx < out.len() && out.as_bytes()[idx] == b'{' {
        let Some(rel) = out[idx..].find('}') else {
            break;
        };
        let close = idx + rel;
        leading.push((idx, close));
        idx = close + 1;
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
    if !moved {
        tags.push_str(&format!(
            "\\pos({},{})",
            fmt_num(t.pos.x as f64, 2),
            fmt_num(t.pos.y as f64, 2)
        ));
    }
    let turns = fmt_num(t.frx, 4) != "0" || fmt_num(t.fry, 4) != "0" || fmt_num(t.frz, 4) != "0";
    let about_pos = fmt_num(t.org.x as f64, 2) == fmt_num(t.pos.x as f64, 2)
        && fmt_num(t.org.y as f64, 2) == fmt_num(t.pos.y as f64, 2);
    if explicit_org || !(moved && !own_org && (!turns || about_pos)) {
        tags.push_str(&format!(
            "\\org({},{})",
            fmt_num(t.org.x as f64, 2),
            fmt_num(t.org.y as f64, 2)
        ));
    }
    let mut put = |name: &str, value: f64, precision: usize, initial: f64| {
        let v = fmt_num(value, precision);
        if after_reset || v != fmt_num(initial, precision) {
            tags.push('\\');
            tags.push_str(name);
            tags.push_str(&v);
        }
    };
    put("fax", t.fax, 6, 0.0);
    put(
        "fscx",
        t.fscx,
        2,
        style_number(&style.scale_x, 100.0).max(0.0),
    );
    put(
        "fscy",
        t.fscy,
        2,
        style_number(&style.scale_y, 100.0).max(0.0),
    );
    put("frz", t.frz, 4, style_number(&style.angle, 0.0));
    put("frx", t.frx, 4, 0.0);
    put("fry", t.fry, 4, 0.0);
    let bord = style_number(&style.outline_width, 0.0).max(0.0);
    let shad = style_number(&style.shadow, 0.0).max(0.0);
    put("xbord", t.bord.x as f64, 2, bord);
    put("ybord", t.bord.y as f64, 2, bord);
    put("xshad", t.shad.x as f64, 2, shad);
    put("yshad", t.shad.y as f64, 2, shad);

    const WRITTEN: [&str; 18] = [
        "fax", "fay", "fscx", "fscy", "fsc", "frx", "fry", "frz", "fr", "bord", "xbord", "ybord",
        "shad", "xshad", "yshad", "pos", "org", "move",
    ];
    let mut head = String::new();
    for (b, &(open, close)) in leading.iter().enumerate() {
        let block = &out[open + 1..close];
        let first_tag = block.find('\\').unwrap_or(block.len());
        let mut lead_str = block[..first_tag].to_owned();
        let mut kept = String::new();
        let mut insert_at: Option<usize> = None;
        for tag in tags_of(block) {
            let strip = if tag.name == "move" {
                !moved
            } else {
                WRITTEN.contains(&tag.name)
            };
            if strip {
                lead_str.push_str(tail_of(tag));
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
                Some(at) => kept.insert_str(at, &tags),
                None => kept.push_str(&tags),
            }
        }
        if b != target && lead_str.is_empty() && kept.is_empty() {
            continue;
        }
        head.push('{');
        head.push_str(&lead_str);
        head.push_str(&kept);
        head.push('}');
    }
    let rest = leading.last().map(|&(_, close)| close + 1).unwrap_or(0);
    head.push_str(&out[rest..]);
    head
}

pub fn write_transform_for_line(styles: &StyleCache, line: &Line, t: &Transform) -> String {
    write_transform(
        &line_text(line),
        t,
        styles.line_style(&line.style),
        None,
        false,
    )
}
