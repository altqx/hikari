#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod clipper;
pub mod yutils;

use hikari_cmath_sys::ExactMaths;
use std::fmt::Write;

pub use clipper::{CombineOp, JoinType, PureRustClipper, ShapeClipper, combine, offset};

const MAX_CURVE_DEPTH: u32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlatContours {
    pub points: Vec<Point>,
    pub lengths: Vec<u32>,
}

impl FlatContours {
    pub fn clear(&mut self) {
        self.points.clear();
        self.lengths.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.lengths.is_empty()
    }

    pub fn len(&self) -> usize {
        self.lengths.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &[Point]> {
        let mut offset = 0usize;
        self.lengths.iter().map(move |&len| {
            let end = offset.saturating_add(len as usize).min(self.points.len());
            let slice = &self.points[offset..end];
            offset = end;
            slice
        })
    }

    pub fn to_nested(&self) -> Vec<Vec<Point>> {
        self.iter().map(|contour| contour.to_vec()).collect()
    }
}

#[derive(Debug, Default)]
pub struct DrawingScratch {
    spline: Vec<Point>,
}

impl DrawingScratch {
    pub fn new() -> Self {
        Self::default()
    }
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn peek_word(input: &[u8], mut pos: usize) -> Option<(&[u8], usize)> {
    while pos < input.len() && is_space(input[pos]) {
        pos += 1;
    }
    if pos >= input.len() {
        return None;
    }
    let start = pos;
    while pos < input.len() && !is_space(input[pos]) {
        pos += 1;
    }
    Some((&input[start..pos], pos))
}

fn next_word<'a>(input: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let (word, end) = peek_word(input, *pos)?;
    *pos = end;
    Some(word)
}

fn parse_number(word: &[u8]) -> Option<f64> {
    let trimmed = word.strip_prefix(b"+").unwrap_or(word);
    if trimmed.is_empty() || trimmed.starts_with(b"+") {
        return None;
    }
    let text = std::str::from_utf8(trimmed).ok()?;
    let value = text.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn chord_distance(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = dx.exact_hypot(dy);
    if len == 0.0 {
        return (p.x - a.x).exact_hypot(p.y - a.y);
    }
    ((p.x - a.x) * dy - (p.y - a.y) * dx).abs() / len
}

fn mid_coord(a: f64, b: f64) -> f64 {
    let m = (a + b) / 2.0;
    if m.is_finite() { m } else { a * 0.5 + b * 0.5 }
}

fn mid(a: Point, b: Point) -> Point {
    Point {
        x: mid_coord(a.x, b.x),
        y: mid_coord(a.y, b.y),
    }
}

fn spline_weight_141(a: f64, b: f64, c: f64) -> f64 {
    let v = (a + 4.0 * b + c) / 6.0;
    if v.is_finite() {
        v
    } else {
        a / 6.0 + (2.0 / 3.0) * b + c / 6.0
    }
}

fn spline_weight_21(a: f64, b: f64) -> f64 {
    let v = (2.0 * a + b) / 3.0;
    if v.is_finite() {
        v
    } else {
        (2.0 / 3.0) * a + b / 3.0
    }
}

fn flatten_bezier(
    p0: Point,
    p1: Point,
    p2: Point,
    p3: Point,
    tolerance: f64,
    depth: u32,
    out: &mut Vec<Point>,
) {
    let d1 = chord_distance(p1, p0, p3);
    let d2 = chord_distance(p2, p0, p3);
    let max_d = if d1 < d2 { d2 } else { d1 };
    let span = [p0.x, p0.y, p1.x, p1.y, p2.x, p2.y, p3.x, p3.y]
        .into_iter()
        .map(f64::abs)
        .fold(0.0f64, f64::max);
    let effective_tolerance = tolerance.max(span * 1e-6);
    if !d1.is_finite()
        || !d2.is_finite()
        || !tolerance.is_finite()
        || tolerance <= 0.0
        || depth >= MAX_CURVE_DEPTH
        || max_d <= effective_tolerance
    {
        out.push(p3);
        return;
    }
    let p01 = mid(p0, p1);
    let p12 = mid(p1, p2);
    let p23 = mid(p2, p3);
    let p012 = mid(p01, p12);
    let p123 = mid(p12, p23);
    let m = mid(p012, p123);
    flatten_bezier(p0, p01, p012, m, effective_tolerance, depth + 1, out);
    flatten_bezier(m, p123, p23, p3, effective_tolerance, depth + 1, out);
}

fn flatten_spline(
    a: Point,
    b: Point,
    c: Point,
    d: Point,
    tolerance: f64,
    contour_start: usize,
    out: &mut Vec<Point>,
) {
    let p0 = Point {
        x: spline_weight_141(a.x, b.x, c.x),
        y: spline_weight_141(a.y, b.y, c.y),
    };
    let p1 = Point {
        x: spline_weight_21(b.x, c.x),
        y: spline_weight_21(b.y, c.y),
    };
    let p2 = Point {
        x: spline_weight_21(c.x, b.x),
        y: spline_weight_21(c.y, b.y),
    };
    let p3 = Point {
        x: spline_weight_141(b.x, c.x, d.x),
        y: spline_weight_141(b.y, c.y, d.y),
    };
    if out.len() == contour_start || out.last() != Some(&p0) {
        out.push(p0);
    }
    flatten_bezier(p0, p1, p2, p3, tolerance, 0, out);
}

pub fn append_number(out: &mut String, value: f64, decimals: i32) {
    if !value.is_finite() {
        out.push('0');
        return;
    }
    let prec = decimals.clamp(0, 15);
    let scale = 10f64.powi(prec);
    let scaled = value * scale;
    let mut v = if scaled.is_finite() {
        scaled.round() / scale
    } else {
        value
    };
    if v == 0.0 {
        v = 0.0;
    }
    let start = out.len();
    let _ = write!(out, "{v:.precision$}", precision = prec as usize);
    if out[start..].contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
}

pub fn read_drawing_flat_into(
    drawing: &[u8],
    tolerance: f64,
    scratch: &mut DrawingScratch,
    out: &mut FlatContours,
) {
    out.clear();
    scratch.spline.clear();
    let mut contour_start = 0usize;
    let mut cursor = Point::default();
    let mut command = 0u8;
    let mut pending = [Point::default(); 3];
    let mut pending_len = 0usize;
    let mut has_move = false;

    let finish = |contour_start: &mut usize, out: &mut FlatContours| {
        let count = out.points.len() - *contour_start;
        if count > 1 {
            out.lengths.push(count as u32);
        } else {
            out.points.truncate(*contour_start);
        }
        *contour_start = out.points.len();
    };

    let end_spline = |close: bool,
                      spline: &mut Vec<Point>,
                      contour_start: usize,
                      points: &mut Vec<Point>,
                      cursor: &mut Point| {
        if close && spline.len() >= 4 {
            for i in 0..3 {
                spline.push(spline[i]);
            }
        }
        let mut i = 0;
        while i + 3 < spline.len() {
            flatten_spline(
                spline[i],
                spline[i + 1],
                spline[i + 2],
                spline[i + 3],
                tolerance,
                contour_start,
                points,
            );
            i += 1;
        }
        if spline.len() >= 4
            && points.len() > contour_start
            && let Some(&last) = points.last()
        {
            *cursor = last;
        }
        spline.clear();
    };

    let mut pos = 0usize;
    while let Some(w) = next_word(drawing, &mut pos) {
        if w.len() == 1 && matches!(w[0], b'm' | b'n' | b'l' | b'b' | b's' | b'p' | b'c') {
            if (command == b's' || command == b'p') && w[0] != b'p' {
                end_spline(
                    w[0] == b'c',
                    &mut scratch.spline,
                    contour_start,
                    &mut out.points,
                    &mut cursor,
                );
            }
            command = w[0];
            pending_len = 0;
            if command == b'c' {
                command = 0;
            }
            if command == b's' {
                scratch.spline.clear();
                scratch.spline.push(cursor);
            }
            continue;
        }
        let Some(x) = parse_number(w) else {
            continue;
        };
        let Some((w2, next_pos)) = peek_word(drawing, pos) else {
            break;
        };
        let Some(y) = parse_number(w2) else {
            continue;
        };
        pos = next_pos;
        let p = Point { x, y };
        match command {
            b'm' | b'n' => {
                finish(&mut contour_start, out);
                out.points.push(p);
                cursor = p;
                has_move = true;
            }
            b'l' if has_move => {
                out.points.push(p);
                cursor = p;
            }
            b'b' if has_move => {
                pending[pending_len] = p;
                pending_len += 1;
                if pending_len == 3 {
                    flatten_bezier(
                        cursor,
                        pending[0],
                        pending[1],
                        pending[2],
                        tolerance,
                        0,
                        &mut out.points,
                    );
                    cursor = pending[2];
                    pending_len = 0;
                }
            }
            b's' | b'p' if has_move && !scratch.spline.is_empty() => {
                scratch.spline.push(p);
            }
            _ => {}
        }
    }
    if command == b's' || command == b'p' {
        end_spline(
            false,
            &mut scratch.spline,
            contour_start,
            &mut out.points,
            &mut cursor,
        );
    }
    finish(&mut contour_start, out);
}

pub fn read_drawing_into(
    drawing: &[u8],
    tolerance: f64,
    scratch: &mut DrawingScratch,
    flat: &mut FlatContours,
    out: &mut Vec<Vec<Point>>,
) {
    read_drawing_flat_into(drawing, tolerance, scratch, flat);
    let needed = flat.len();
    if out.len() < needed {
        out.resize_with(needed, Vec::new);
    } else {
        out.truncate(needed);
    }
    for (slot, slice) in out.iter_mut().zip(flat.iter()) {
        slot.clear();
        slot.extend_from_slice(slice);
    }
}

pub fn read_drawing(drawing: &[u8], tolerance: f64) -> Vec<Vec<Point>> {
    let mut scratch = DrawingScratch::new();
    let mut flat = FlatContours::default();
    read_drawing_flat_into(drawing, tolerance, &mut scratch, &mut flat);
    flat.to_nested()
}

pub fn write_drawing_into(contours: &[Vec<Point>], decimals: i32, out: &mut String) {
    out.clear();
    for contour in contours {
        if contour.len() < 2 {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str("m ");
        append_number(out, contour[0].x, decimals);
        out.push(' ');
        append_number(out, contour[0].y, decimals);
        out.push_str(" l");
        for point in &contour[1..] {
            out.push(' ');
            append_number(out, point.x, decimals);
            out.push(' ');
            append_number(out, point.y, decimals);
        }
    }
}

pub fn write_drawing(contours: &[Vec<Point>], decimals: i32) -> String {
    let mut out = String::new();
    write_drawing_into(contours, decimals, &mut out);
    out
}

pub fn write_flat_drawing_into(points: &[Point], lengths: &[u32], decimals: i32, out: &mut String) {
    out.clear();
    let mut offset = 0usize;
    for &len in lengths {
        let count = len as usize;
        let end = offset.saturating_add(count).min(points.len());
        let contour = &points[offset..end];
        offset = end;
        if contour.len() < 2 {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str("m ");
        append_number(out, contour[0].x, decimals);
        out.push(' ');
        append_number(out, contour[0].y, decimals);
        out.push_str(" l");
        for point in &contour[1..] {
            out.push(' ');
            append_number(out, point.x, decimals);
            out.push(' ');
            append_number(out, point.y, decimals);
        }
    }
}

pub fn write_flat_drawing(points: &[Point], lengths: &[u32], decimals: i32) -> String {
    let mut out = String::new();
    write_flat_drawing_into(points, lengths, decimals, &mut out);
    out
}

pub fn shifted(mut contours: Vec<Vec<Point>>, dx: f64, dy: f64) -> Vec<Vec<Point>> {
    for contour in &mut contours {
        for point in contour {
            point.x += dx;
            point.y += dy;
        }
    }
    contours
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lines_curves_splines_and_vertical_tab_whitespace() {
        let sq = read_drawing(b"m\x0b0\t0\x0cl\r10\n0 10 10 0 10", 0.25);
        assert_eq!(sq.len(), 1);
        assert_eq!(sq[0].len(), 4);
        assert_eq!(write_drawing(&sq, 2), "m 0 0 l 10 0 10 10 0 10");

        let curve = read_drawing(b"m 0 0 b 0 -10 10 -10 10 0", 0.1);
        assert_eq!(curve.len(), 1);
        assert!(curve[0].len() > 4);
        assert_eq!(curve[0].last(), Some(&Point { x: 10.0, y: 0.0 }));

        let spline = read_drawing(b"m 0 0 s 10 0 10 10 0 10 c", 0.25);
        assert_eq!(spline.len(), 1);
        assert!(spline[0].len() > 4);

        let open_spline = read_drawing(b"m 0 0 s 10 0 20 10 p 30 0", 0.25);
        assert_eq!(open_spline.len(), 1);
        assert!(open_spline[0].len() > 4);

        assert!(read_drawing(b"l 5 5 10 10", 0.25).is_empty());
    }

    #[test]
    fn handles_multiple_contours_n_move_and_flat_writer() {
        let multi = read_drawing(b"m 0 0 l 5 5 n 10 10 l 20 20 m 30 30", 0.25);
        assert_eq!(multi.len(), 2);
        let text = write_drawing(&multi, 2);
        assert_eq!(text, "m 0 0 l 5 5 m 10 10 l 20 20");

        let flat_points: Vec<Point> = multi.iter().flatten().copied().collect();
        let lengths: Vec<u32> = multi.iter().map(|c| c.len() as u32).collect();
        assert_eq!(write_flat_drawing(&flat_points, &lengths, 2), text);
        assert_eq!(
            write_flat_drawing(&flat_points, &[1, 999], 2),
            "m 5 5 l 10 10 20 20"
        );

        let moved = shifted(
            vec![vec![Point { x: 1.0, y: 1.0 }, Point { x: 2.0, y: 2.0 }]],
            1.0,
            -1.0,
        );
        assert_eq!(write_drawing(&moved, 2), "m 2 0 l 3 1");
    }

    #[test]
    fn scratch_buffers_reuse_capacity_without_reallocating() {
        let input = b"m 0 0 b 0 -10 10 -10 10 0 s 20 0 20 20 0 20 c";
        let mut scratch = DrawingScratch::new();
        let mut flat = FlatContours::default();
        let mut text = String::new();

        read_drawing_flat_into(input, 0.25, &mut scratch, &mut flat);
        write_flat_drawing_into(&flat.points, &flat.lengths, 2, &mut text);

        let points_ptr = flat.points.as_ptr();
        let lengths_ptr = flat.lengths.as_ptr();
        let spline_ptr = scratch.spline.as_ptr();
        let text_ptr = text.as_ptr();

        for _ in 0..10 {
            read_drawing_flat_into(input, 0.25, &mut scratch, &mut flat);
            write_flat_drawing_into(&flat.points, &flat.lengths, 2, &mut text);
            assert_eq!(flat.points.as_ptr(), points_ptr);
            assert_eq!(flat.lengths.as_ptr(), lengths_ptr);
            assert_eq!(scratch.spline.as_ptr(), spline_ptr);
            assert_eq!(text.as_ptr(), text_ptr);
        }
    }

    #[test]
    fn formats_numbers_and_handles_edge_cases() {
        let mut s = String::new();
        append_number(&mut s, 10.125, 2);
        assert_eq!(s, "10.13");
        s.clear();
        append_number(&mut s, -0.0001, 2);
        assert_eq!(s, "0");
        s.clear();
        append_number(&mut s, f64::NAN, 2);
        assert_eq!(s, "0");
        s.clear();
        append_number(&mut s, f64::INFINITY, 2);
        assert_eq!(s, "0");
        s.clear();
        append_number(&mut s, 1.5, -3);
        assert_eq!(s, "2");
        s.clear();
        append_number(&mut s, 1e308, 2);
        assert!(!s.is_empty());
    }

    #[test]
    fn handles_non_utf8_bytes_invalid_tokens_and_extreme_floats() {
        let out = read_drawing(b"m 0 0 \xff\xfe l ++1 +-2 5 6", 0.25);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0],
            vec![Point { x: 0.0, y: 0.0 }, Point { x: -2.0, y: 5.0 }]
        );

        let extreme = read_drawing(
            b"m 1e308 -1e308 b -1e308 1e308 1e308 -1e308 0 0 s 1e308 -1e308 -1e308 1e308 1e308 1e308 c",
            0.25,
        );
        assert_eq!(extreme.len(), 1);
        assert!(
            extreme[0]
                .iter()
                .all(|p| p.x.is_finite() && p.y.is_finite())
        );
        assert!(extreme[0].len() < 4096);
        let written = write_drawing(&extreme, 2);
        assert_eq!(read_drawing(written.as_bytes(), 0.25).len(), extreme.len());
    }
}
