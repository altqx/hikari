use hikari_cmath_sys::ExactMaths;
use std::collections::BTreeMap;
use std::f64::consts::PI;

pub use hikari_shape::Point;

pub type Contour = Vec<Point>;
pub type Shape = Vec<Contour>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinearFrame {
    pub start: Point,
    pub dir: Point,
    pub edge: Point,
    pub length: f64,
}

impl LinearFrame {
    pub fn at(&self, p: Point) -> f64 {
        cross(sub(p, self.start), self.edge) / cross(self.dir, self.edge)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Band {
    pub shape: Shape,
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaskFrame {
    pub p1: Point,
    pub p2: Point,
    pub p3: Point,
}

const SNAP: f64 = 1e-6;
const KAPPA: f64 = 0.552_284_749_8;

fn add(a: Point, b: Point) -> Point {
    Point {
        x: a.x + b.x,
        y: a.y + b.y,
    }
}

fn sub(a: Point, b: Point) -> Point {
    Point {
        x: a.x - b.x,
        y: a.y - b.y,
    }
}

fn mul(a: Point, k: f64) -> Point {
    Point {
        x: a.x * k,
        y: a.y * k,
    }
}

fn dot(a: Point, b: Point) -> f64 {
    a.x * b.x + a.y * b.y
}

fn cross(a: Point, b: Point) -> f64 {
    a.x * b.y - a.y * b.x
}

fn norm(a: Point) -> f64 {
    a.x.exact_hypot(a.y)
}

fn unit(a: Point) -> Point {
    let n = norm(a);
    if n > 0.0 {
        mul(a, 1.0 / n)
    } else {
        Point::default()
    }
}

fn left_normal(d: Point) -> Point {
    Point { x: -d.y, y: d.x }
}

fn key_of(p: Point) -> (i64, i64) {
    ((p.x / SNAP).round() as i64, (p.y / SNAP).round() as i64)
}

fn without_repeats(c: &[Point]) -> Contour {
    let mut out: Contour = Vec::new();
    for &p in c {
        if out.last().is_none_or(|&last| norm(sub(p, last)) > SNAP) {
            out.push(p);
        }
    }
    while out.len() > 1 && norm(sub(out[0], *out.last().unwrap())) <= SNAP {
        out.pop();
    }
    out
}

fn reversed_contour(mut c: Contour) -> Contour {
    c.reverse();
    c
}

fn reversed_shape(shape: &Shape) -> Shape {
    shape.iter().map(|c| reversed_contour(c.clone())).collect()
}

fn offset_contour(c: &[Point], d: f64) -> Contour {
    let mut out = Vec::new();
    let n = c.len();
    if n < 3 {
        return out;
    }
    for i in 0..n {
        let prev = c[(i + n - 1) % n];
        let v = c[i];
        let next = c[(i + 1) % n];
        let e0 = unit(sub(v, prev));
        let e1 = unit(sub(next, v));
        let n0 = left_normal(e0);
        let n1 = left_normal(e1);
        let turn = cross(e0, e1);
        if turn.abs() <= 1e-12 && dot(e0, e1) > 0.0 {
            out.push(add(v, mul(n0, d)));
            continue;
        }
        if turn > 0.0 {
            out.push(add(v, mul(n0, d)));
            out.push(v);
            out.push(add(v, mul(n1, d)));
            continue;
        }
        let a0 = n0.y.exact_atan2(n0.x);
        let mut a1 = n1.y.exact_atan2(n1.x);
        while a1 > a0 {
            a1 -= 2.0 * PI;
        }
        let steps = (((a0 - a1) / (PI / 16.0)).ceil() as i32).max(1);
        for s in 0..=steps {
            let a = a0 + (a1 - a0) * f64::from(s) / f64::from(steps);
            out.push(add(
                v,
                mul(
                    Point {
                        x: a.exact_cos(),
                        y: a.exact_sin(),
                    },
                    d,
                ),
            ));
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Segment {
    a: Point,
    b: Point,
}

fn segments_of(shape: &Shape) -> Vec<Segment> {
    let mut out = Vec::new();
    for c in shape {
        for i in 0..c.len() {
            let a = c[i];
            let b = c[(i + 1) % c.len()];
            if norm(sub(b, a)) > SNAP {
                out.push(Segment { a, b });
            }
        }
    }
    out
}

fn split_at_crossings(segments: &[Segment]) -> Vec<Segment> {
    let mut cuts: Vec<Vec<f64>> = vec![Vec::new(); segments.len()];
    for i in 0..segments.len() {
        for j in (i + 1)..segments.len() {
            let p = segments[i].a;
            let r = sub(segments[i].b, p);
            let q = segments[j].a;
            let s = sub(segments[j].b, q);
            let denom = cross(r, s);
            let rr = dot(r, r);
            let ss = dot(s, s);
            if denom.abs() <= 1e-12 * (rr * ss).sqrt() {
                if cross(sub(q, p), r).abs() > 1e-9 * rr.sqrt() {
                    continue;
                }
                for e in [q, segments[j].b] {
                    let t = dot(sub(e, p), r) / rr;
                    if t > 0.0 && t < 1.0 {
                        cuts[i].push(t);
                    }
                }
                for e in [p, segments[i].b] {
                    let u = dot(sub(e, q), s) / ss;
                    if u > 0.0 && u < 1.0 {
                        cuts[j].push(u);
                    }
                }
                continue;
            }
            let t = cross(sub(q, p), s) / denom;
            let u = cross(sub(q, p), r) / denom;
            let eps = 1e-12;
            if t < -eps || t > 1.0 + eps || u < -eps || u > 1.0 + eps {
                continue;
            }
            if t > eps && t < 1.0 - eps {
                cuts[i].push(t);
            }
            if u > eps && u < 1.0 - eps {
                cuts[j].push(u);
            }
        }
    }
    let mut out = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        let c = &mut cuts[i];
        c.sort_by(f64::total_cmp);
        let mut from = seg.a;
        let d = sub(seg.b, seg.a);
        for &t in c.iter() {
            let to = add(seg.a, mul(d, t));
            if norm(sub(to, from)) > SNAP {
                out.push(Segment { a: from, b: to });
            }
            from = to;
        }
        if norm(sub(seg.b, from)) > SNAP {
            out.push(Segment { a: from, b: seg.b });
        }
    }
    out
}

fn clip_value(a: Point, c: f64, p: Point) -> f64 {
    dot(a, p) + c
}

fn clip_contour(input: &[Point], a: Point, c: f64) -> Contour {
    let mut out = Vec::new();
    let n = input.len();
    for i in 0..n {
        let p = input[i];
        let q = input[(i + 1) % n];
        let fp = clip_value(a, c, p);
        let fq = clip_value(a, c, q);
        if fp >= 0.0 {
            out.push(p);
        }
        if (fp >= 0.0) != (fq >= 0.0) {
            out.push(add(p, mul(sub(q, p), fp / (fp - fq))));
        }
    }
    without_repeats(&out)
}

fn number(v: f64, decimals: usize) -> String {
    let scale = 10_f64.powi(decimals as i32);
    let mut r = (v.abs() * scale + 0.5).floor() / scale;
    if v < 0.0 && r != 0.0 {
        r = -r;
    }
    let mut out = format!("{r:.decimals$}");
    if out.contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
    if out == "-0" { "0".to_owned() } else { out }
}

fn point_text(p: Point, decimals: usize) -> String {
    format!("{} {}", number(p.x, decimals), number(p.y, decimals))
}

fn polygon_text(c: &[Point]) -> String {
    let mut out = String::new();
    for (i, &pt) in c.iter().enumerate() {
        if i == 0 {
            out.push_str("m ");
        } else if i == 1 {
            out.push_str(" l ");
        } else {
            out.push(' ');
        }
        out.push_str(&point_text(pt, 3));
    }
    out
}

fn ellipse_text(c: Point, rx: f64, ry: f64, reverse: bool) -> String {
    let k = if reverse { -1.0 } else { 1.0 };
    let start = Point {
        x: c.x + rx,
        y: c.y,
    };
    let pts = [
        Point {
            x: c.x + rx,
            y: c.y - k * KAPPA * ry,
        },
        Point {
            x: c.x + KAPPA * rx,
            y: c.y - k * ry,
        },
        Point {
            x: c.x,
            y: c.y - k * ry,
        },
        Point {
            x: c.x - KAPPA * rx,
            y: c.y - k * ry,
        },
        Point {
            x: c.x - rx,
            y: c.y - k * KAPPA * ry,
        },
        Point {
            x: c.x - rx,
            y: c.y,
        },
        Point {
            x: c.x - rx,
            y: c.y + k * KAPPA * ry,
        },
        Point {
            x: c.x - KAPPA * rx,
            y: c.y + k * ry,
        },
        Point {
            x: c.x,
            y: c.y + k * ry,
        },
        Point {
            x: c.x + KAPPA * rx,
            y: c.y + k * ry,
        },
        Point {
            x: c.x + rx,
            y: c.y + k * KAPPA * ry,
        },
        start,
    ];
    let mut out = format!("m {} b", point_text(start, 3));
    for p in pts {
        out.push(' ');
        out.push_str(&point_text(p, 3));
    }
    out
}

struct LocalFrame {
    origin: Point,
    u: Point,
    n: Point,
    length: f64,
    height: f64,
}

impl LocalFrame {
    fn at(&self, a: f64, c: f64) -> Point {
        add(add(self.origin, mul(self.u, a)), mul(self.n, c))
    }
}

const MAX_MASK_STEPS: i32 = 4_096;

fn finite_point(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

fn frame_of(f: MaskFrame) -> Option<LocalFrame> {
    if !finite_point(f.p1) || !finite_point(f.p2) || !finite_point(f.p3) {
        return None;
    }
    let length = norm(sub(f.p2, f.p1));
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let u = mul(sub(f.p2, f.p1), 1.0 / length);
    let mut n = left_normal(u);
    if dot(sub(f.p3, f.p1), n) < 0.0 {
        n = mul(n, -1.0);
    }
    let height = dot(sub(f.p3, f.p1), n).abs();
    if !height.is_finite() {
        return None;
    }
    Some(LocalFrame {
        origin: f.p1,
        u,
        n,
        length,
        height,
    })
}

fn duty(extent: f64, spacing: f64) -> Vec<(f64, f64)> {
    if !extent.is_finite() || !spacing.is_finite() || extent <= 0.0 || spacing <= 0.0 {
        return Vec::new();
    }
    let raw = (extent / spacing).ceil();
    if !raw.is_finite() {
        return Vec::new();
    }
    let count = (raw.min(f64::from(MAX_MASK_STEPS)) as i32).clamp(1, MAX_MASK_STEPS);
    let sigma = extent / (f64::from(count) * f64::from(count + 1));
    let mut out = Vec::with_capacity(count as usize);
    let mut at = 0.0;
    for k in 1..=count {
        let band = f64::from(count - k + 1) * sigma;
        out.push((at, at + band));
        at += band + f64::from(k) * sigma;
    }
    out
}

fn round4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

pub fn contour_signed_area(c: &[Point]) -> f64 {
    let mut a = 0.0;
    for i in 0..c.len() {
        a += cross(c[i], c[(i + 1) % c.len()]);
    }
    a / 2.0
}

pub fn signed_area(shape: &Shape) -> f64 {
    shape.iter().map(|c| contour_signed_area(c)).sum()
}

pub fn winding(shape: &Shape, p: Point) -> i32 {
    let mut w = 0;
    for c in shape {
        for i in 0..c.len() {
            let a = c[i];
            let b = c[(i + 1) % c.len()];
            if a.y <= p.y {
                if b.y > p.y && cross(sub(b, a), sub(p, a)) > 0.0 {
                    w += 1;
                }
            } else if b.y <= p.y && cross(sub(b, a), sub(p, a)) < 0.0 {
                w -= 1;
            }
        }
    }
    w
}

pub fn clip_half_plane(shape: &Shape, a: Point, c: f64) -> Shape {
    let mut out = Vec::new();
    for contour in shape {
        let clipped = clip_contour(contour, a, c);
        if clipped.len() >= 3 && contour_signed_area(&clipped).abs() > SNAP {
            out.push(clipped);
        }
    }
    out
}

pub fn clip_convex(subject: &Shape, convex: &[Point]) -> Shape {
    let hull = without_repeats(convex);
    if hull.len() < 3 {
        return Vec::new();
    }
    let sign = if contour_signed_area(&hull) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let mut out = subject.clone();
    for i in 0..hull.len() {
        if out.is_empty() {
            break;
        }
        let p = hull[i];
        let q = hull[(i + 1) % hull.len()];
        let a = mul(left_normal(sub(q, p)), sign);
        out = clip_half_plane(&out, a, -dot(a, p));
    }
    out
}

pub fn positive_region(raw: &Shape) -> Shape {
    let pieces = split_at_crossings(&segments_of(raw));
    let mut starts: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut kept = Vec::new();
    for s in pieces {
        let mid = mul(add(s.a, s.b), 0.5);
        let side = mul(unit(left_normal(sub(s.b, s.a))), 1e-4);
        let left = winding(raw, add(mid, side)) > 0;
        let right = winding(raw, sub(mid, side)) > 0;
        if left == right {
            continue;
        }
        let seg = if left { s } else { Segment { a: s.b, b: s.a } };
        let idx = kept.len();
        kept.push(seg);
        starts.entry(key_of(seg.a)).or_default().push(idx);
    }
    let mut used = vec![false; kept.len()];
    let mut out = Vec::new();
    for first in 0..kept.len() {
        if used[first] {
            continue;
        }
        let mut loop_pts = Vec::new();
        let mut at = first;
        while !used[at] {
            used[at] = true;
            loop_pts.push(kept[at].a);
            let dir = sub(kept[at].b, kept[at].a);
            let mut next = kept.len();
            let mut best = f64::NEG_INFINITY;
            if let Some(candidates) = starts.get(&key_of(kept[at].b)) {
                for &idx in candidates {
                    if used[idx] && idx != first {
                        continue;
                    }
                    let d = sub(kept[idx].b, kept[idx].a);
                    let turn = cross(dir, d).exact_atan2(dot(dir, d));
                    if turn > best {
                        best = turn;
                        next = idx;
                    }
                }
            }
            if next == kept.len() || next == first {
                break;
            }
            at = next;
        }
        let loop_pts = without_repeats(&loop_pts);
        if loop_pts.len() >= 3 && contour_signed_area(&loop_pts).abs() > 1e-6 {
            out.push(loop_pts);
        }
    }
    out
}

pub fn inset(shape: &Shape, distance: f64) -> Shape {
    let mut oriented: Shape = shape
        .iter()
        .map(|c| without_repeats(c))
        .filter(|c| c.len() >= 3)
        .collect();
    if oriented.is_empty() {
        return Vec::new();
    }
    if signed_area(&oriented) < 0.0 {
        oriented = reversed_shape(&oriented);
    }
    oriented = positive_region(&oriented);
    if distance <= 0.0 {
        return oriented;
    }
    let raw: Shape = oriented
        .iter()
        .map(|c| offset_contour(c, distance))
        .collect();
    positive_region(&raw)
}

pub fn inset_bands(shape: &Shape, step: f64, max_bands: usize) -> Vec<Band> {
    let mut out = Vec::new();
    if step <= 0.0 {
        return out;
    }
    let mut outer = inset(shape, 0.0);
    for k in 0..max_bands {
        if outer.is_empty() {
            break;
        }
        let from = k as f64 * step;
        let to = from + step;
        let inner = inset(shape, to);
        let mut band_shape = outer;
        for c in &inner {
            band_shape.push(reversed_contour(c.clone()));
        }
        out.push(Band {
            shape: band_shape,
            from,
            to,
        });
        outer = inner;
    }
    out
}

pub fn linear_frame(start: Point, end: Point, skew_degrees: f64) -> Option<LinearFrame> {
    if !finite_point(start) || !finite_point(end) || !skew_degrees.is_finite() {
        return None;
    }
    let length = norm(sub(end, start));
    if !length.is_finite() || length <= 0.0 || skew_degrees.abs() >= 90.0 {
        return None;
    }
    let dir = mul(sub(end, start), 1.0 / length);
    let a = skew_degrees * PI / 180.0;
    let square = left_normal(dir);
    let edge = unit(add(mul(square, a.exact_cos()), mul(dir, a.exact_sin())));
    Some(LinearFrame {
        start,
        dir,
        edge,
        length,
    })
}

pub fn slab(region: &Shape, frame: LinearFrame, from: f64, to: f64) -> Shape {
    let k = cross(frame.dir, frame.edge);
    let a = Point {
        x: frame.edge.y / k,
        y: -frame.edge.x / k,
    };
    let c0 = -dot(a, frame.start);
    let mut out = region.clone();
    if from.is_finite() {
        out = clip_half_plane(&out, a, c0 - from);
    }
    if to.is_finite() && !out.is_empty() {
        out = clip_half_plane(&out, mul(a, -1.0), to - c0);
    }
    out
}

pub fn rect_contour(r: Rect) -> Contour {
    vec![
        Point { x: r.x1, y: r.y1 },
        Point { x: r.x2, y: r.y1 },
        Point { x: r.x2, y: r.y2 },
        Point { x: r.x1, y: r.y2 },
    ]
}

pub fn as_rect(shape: &Shape) -> Option<Rect> {
    if shape.len() != 1 {
        return None;
    }
    let c = without_repeats(&shape[0]);
    if c.len() != 4 {
        return None;
    }
    let mut r = Rect {
        x1: c[0].x,
        y1: c[0].y,
        x2: c[0].x,
        y2: c[0].y,
    };
    for &p in &c {
        r.x1 = r.x1.min(p.x);
        r.y1 = r.y1.min(p.y);
        r.x2 = r.x2.max(p.x);
        r.y2 = r.y2.max(p.y);
    }
    for &p in &c {
        if ((p.x - r.x1).abs() > SNAP && (p.x - r.x2).abs() > SNAP)
            || ((p.y - r.y1).abs() > SNAP && (p.y - r.y2).abs() > SNAP)
        {
            return None;
        }
    }
    if r.x2 - r.x1 <= SNAP || r.y2 - r.y1 <= SNAP {
        return None;
    }
    Some(r)
}

pub fn parse_drawing(drawing: &str, divisor: f64) -> Shape {
    let mut out: Shape = Vec::new();
    let mut op: u8 = 0;
    let mut pen = Point::default();
    let mut pending: Vec<f64> = Vec::new();
    let flush = |out: &mut Shape| {
        if out.last().is_some_and(|c| c.len() < 3) {
            out.pop();
        }
    };
    let bytes = drawing.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if matches!(ch, b'm' | b'n' | b'l' | b'b' | b's' | b'p' | b'c') {
            op = if matches!(ch, b's' | b'p' | b'c') {
                0
            } else {
                ch
            };
            pending.clear();
            i += 1;
            continue;
        }
        if matches!(ch, b'-' | b'+' | b'.' | b'0'..=b'9') {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j] == b'.' || bytes[j] == b'e' || bytes[j].is_ascii_digit())
            {
                j += 1;
            }
            let start = if ch == b'+' { i + 1 } else { i };
            let v =
                crate::tag_lerp::parse_f64_prefix(&drawing[start..j]).map_or(0.0, |(val, _)| val);
            pending.push(v / divisor);
            match op {
                b'm' | b'n' => {
                    if pending.len() >= 2 {
                        pen = Point {
                            x: pending[0],
                            y: pending[1],
                        };
                        pending.clear();
                        flush(&mut out);
                        out.push(vec![pen]);
                        op = b'l';
                    }
                }
                b'l' => {
                    if pending.len() >= 2 {
                        pen = Point {
                            x: pending[0],
                            y: pending[1],
                        };
                        pending.clear();
                        if out.is_empty() {
                            out.push(Vec::new());
                        }
                        out.last_mut().unwrap().push(pen);
                    }
                }
                b'b' => {
                    if pending.len() >= 6 {
                        let p0 = pen;
                        let p1 = Point {
                            x: pending[0],
                            y: pending[1],
                        };
                        let p2 = Point {
                            x: pending[2],
                            y: pending[3],
                        };
                        let p3 = Point {
                            x: pending[4],
                            y: pending[5],
                        };
                        pending.clear();
                        if out.is_empty() {
                            out.push(vec![p0]);
                        }
                        let contour = out.last_mut().unwrap();
                        for s in 1..=16 {
                            let t = f64::from(s) / 16.0;
                            let u = 1.0 - t;
                            contour.push(add(
                                add(mul(p0, u * u * u), mul(p1, 3.0 * u * u * t)),
                                add(mul(p2, 3.0 * u * t * t), mul(p3, t * t * t)),
                            ));
                        }
                        pen = p3;
                    }
                }
                _ => pending.clear(),
            }
            i = j;
            continue;
        }
        i += 1;
    }
    flush(&mut out);
    for c in &mut out {
        *c = without_repeats(c);
    }
    out.retain(|c| c.len() >= 3);
    out
}

pub fn format_shape(shape: &Shape, decimals: usize) -> String {
    let mut out = String::new();
    for c in shape {
        for (i, &p) in c.iter().enumerate() {
            if !out.is_empty() {
                out.push(' ');
            }
            if i == 0 {
                out.push_str("m ");
            } else if i == 1 {
                out.push_str("l ");
            }
            out.push_str(&number(p.x, decimals));
            out.push(' ');
            out.push_str(&number(p.y, decimals));
        }
    }
    out
}

pub fn wedge_mask(f: MaskFrame, thickness: f64, spacing: f64) -> String {
    let Some(frame) = frame_of(f) else {
        return String::new();
    };
    if !thickness.is_finite() || !spacing.is_finite() || spacing <= 0.0 {
        return String::new();
    }
    let raw = (frame.length / spacing).floor();
    if !raw.is_finite() {
        return String::new();
    }
    let t = thickness.clamp(0.0, 1.0) * frame.height;
    let teeth = (raw.min(f64::from(MAX_MASK_STEPS)) as i32).clamp(0, MAX_MASK_STEPS);
    let mut c = Vec::with_capacity(3 + teeth as usize * 2);
    c.push(frame.at(0.0, 0.0));
    c.push(frame.at(0.0, t));
    for k in 1..=teeth {
        c.push(frame.at((f64::from(k) - 0.5) * spacing, frame.height));
        c.push(frame.at(f64::from(k) * spacing, t));
    }
    c.push(frame.at(frame.length, 0.0));
    polygon_text(&c)
}

pub fn box_mask(f: MaskFrame, spacing: f64) -> String {
    let Some(frame) = frame_of(f) else {
        return String::new();
    };
    if !spacing.is_finite() || spacing <= 0.0 {
        return String::new();
    }
    let mut out = String::new();
    for (from, to) in duty(frame.height, spacing) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&polygon_text(&[
            frame.at(0.0, from),
            frame.at(frame.length, from),
            frame.at(frame.length, to),
            frame.at(0.0, to),
        ]));
    }
    out
}

pub fn ring_mask(p1: Point, p2: Point, spacing: f64) -> String {
    if !finite_point(p1) || !finite_point(p2) || !spacing.is_finite() || spacing <= 0.0 {
        return String::new();
    }
    let c = mul(add(p1, p2), 0.5);
    let radius = norm(sub(p2, p1)) / 2.0;
    if !radius.is_finite() || radius <= 0.0 {
        return String::new();
    }
    let mut out = String::new();
    for (from, to) in duty(radius, spacing) {
        if !out.is_empty() {
            out.push(' ');
        }
        let r_to = round4(to);
        out.push_str(&ellipse_text(c, r_to, r_to, false));
        let r_from = round4(from);
        if r_from > 0.0 {
            out.push(' ');
            out.push_str(&ellipse_text(c, r_from, r_from, true));
        }
    }
    out
}

pub fn star_mask(p1: Point, p2: Point, spikes: i32, centre: f64) -> String {
    if !finite_point(p1) || !finite_point(p2) || !centre.is_finite() || spikes < 2 {
        return String::new();
    }
    let c = mul(add(p1, p2), 0.5);
    let outer = norm(sub(p2, p1)) / 2.0;
    if !outer.is_finite() || outer <= 0.0 {
        return String::new();
    }
    let spikes = spikes.min(MAX_MASK_STEPS);
    let inner = outer * centre.clamp(0.0, 1.0);
    let step = 2.0 * PI / f64::from(spikes);
    let mut star = Vec::with_capacity((spikes as usize) * 2);
    for i in 0..spikes {
        let a0 = f64::from(i) * step;
        let a1 = (f64::from(i) + 0.5) * step;
        star.push(add(
            c,
            mul(
                Point {
                    x: a0.exact_cos(),
                    y: a0.exact_sin(),
                },
                inner,
            ),
        ));
        star.push(add(
            c,
            mul(
                Point {
                    x: a1.exact_cos(),
                    y: a1.exact_sin(),
                },
                outer,
            ),
        ));
    }
    polygon_text(&star)
}

pub fn vignette_mask(p1: Point, p2: Point, spacing: f64, hole: f64) -> String {
    if !finite_point(p1)
        || !finite_point(p2)
        || !spacing.is_finite()
        || spacing <= 0.0
        || !hole.is_finite()
    {
        return String::new();
    }
    let lo = Point {
        x: p1.x.min(p2.x),
        y: p1.y.min(p2.y),
    };
    let hi = Point {
        x: p1.x.max(p2.x),
        y: p1.y.max(p2.y),
    };
    let c = mul(add(lo, hi), 0.5);
    let a = (hi.x - lo.x) / 2.0;
    let b = (hi.y - lo.y) / 2.0;
    let most = a.max(b);
    if !most.is_finite() || most <= 0.0 {
        return String::new();
    }
    let width = most * (1.0 - hole.clamp(0.0, 0.95));
    let mut out = String::new();
    for (from, to) in duty(width, spacing) {
        let u = 1.0 - round4(from) / most;
        let v = 1.0 - round4(to) / most;
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&ellipse_text(c, a * u, b * u, false));
        out.push(' ');
        out.push_str(&ellipse_text(c, a * v, b * v, true));
    }
    out
}
