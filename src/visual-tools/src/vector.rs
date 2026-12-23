use crate::tools::{
    Key, NamedHandle, Overlay, OverlayLine, OverlayPolygon, Pointer, PointerButton, PointerKind,
    Segment, SegmentEdit, ToolNotice, ToolOption, ToolOptionKind, ToolValue, keys, nudge_direction,
    parse_value,
};
use crate::view::{IntRect, PointF};
use hikari_cmath_sys::ExactMaths;

pub const CLIP_POINT_FORMAT: &str = "6.2f";
pub const DEFAULT_SMOOTHING: i32 = 45;

const RED: u32 = 0xFFBB_0000;
const BEZIER_ARMS: u32 = 0xFF00_00FF;
const SPLINE_HULL: u32 = 0xFFAA_33AA;
const HOVER_FILL: u32 = 0xAACC_8748;
const CROSS: u32 = 0xFFFF_00FF;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorPoint {
    pub x: f32,
    pub y: f32,
    pub kind: char,
    pub start: bool,
    pub selected: bool,
}

impl Default for VectorPoint {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            kind: 'm',
            start: true,
            selected: false,
        }
    }
}

pub mod legacy {
    fn parse_hex_float(s: &str) -> Option<f64> {
        let bytes = s.as_bytes();
        let mut i = 0usize;
        let mut mantissa: f64 = 0.0;
        let mut any_digit = false;
        while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
            let d = (bytes[i] as char).to_digit(16)? as f64;
            mantissa = mantissa * 16.0 + d;
            any_digit = true;
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
            let mut scale = 1.0 / 16.0;
            while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                let d = (bytes[i] as char).to_digit(16)? as f64;
                mantissa += d * scale;
                scale /= 16.0;
                any_digit = true;
                i += 1;
            }
        }
        if !any_digit {
            return None;
        }
        let mut exp: i32 = 0;
        if i < bytes.len() && (bytes[i] == b'p' || bytes[i] == b'P') {
            i += 1;
            let mut exp_neg = false;
            if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                exp_neg = bytes[i] == b'-';
                i += 1;
            }
            let exp_start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                exp = exp
                    .saturating_mul(10)
                    .saturating_add(i32::from(bytes[i] - b'0'));
                i += 1;
            }
            if i == exp_start {
                return None;
            }
            if exp_neg {
                exp = -exp;
            }
        }
        if i != bytes.len() {
            return None;
        }
        let out = mantissa * 2.0_f64.powi(exp);
        out.is_finite().then_some(out)
    }

    pub fn c_double(text: &str) -> Option<f64> {
        if !text.is_ascii() {
            return None;
        }
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
            i += 1;
        }
        let mut negative = false;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            negative = bytes[i] == b'-';
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let rest = &text[i..];
        if rest.len() > 2
            && (rest.starts_with("0x") || rest.starts_with("0X"))
            && (rest.as_bytes()[2].is_ascii_hexdigit() || rest.as_bytes()[2] == b'.')
        {
            let value = parse_hex_float(&rest[2..])?;
            return Some(if negative { -value } else { value });
        }
        if rest.starts_with('+') || rest.starts_with('-') {
            return None;
        }
        let first = rest.as_bytes()[0];
        if !first.is_ascii_digit() && first != b'.' {
            return None;
        }
        let value: f64 = rest.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        Some(if negative { -value } else { value })
    }

    pub fn atoi(text: &str) -> i32 {
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
            i += 1;
        }
        let mut negative = false;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            negative = bytes[i] == b'-';
            i += 1;
        }
        let mut value: i64 = 0;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            value = value * 10 + i64::from(bytes[i] - b'0');
            if value > i64::from(i32::MAX) + 1 {
                value = i64::from(i32::MAX) + 1;
            }
            i += 1;
        }
        if negative {
            if value > i64::from(i32::MAX) {
                i32::MIN
            } else {
                -(value as i32)
            }
        } else if value > i64::from(i32::MAX) {
            i32::MAX
        } else {
            value as i32
        }
    }

    pub fn getfloat(value: f32, format: &str) -> String {
        let prec = format
            .rfind('.')
            .and_then(|dot| {
                let after = &format[dot + 1..];
                let digits = after.trim_end_matches(|c: char| !c.is_ascii_digit());
                digits.parse::<usize>().ok()
            })
            .unwrap_or(6);
        let mut s = format!("{:.*}", prec, f64::from(value));
        if !format.ends_with(".0f") {
            let mut remove = 0usize;
            let bytes = s.as_bytes();
            let mut i = bytes.len().saturating_sub(1);
            while i > 0 {
                if bytes[i] == b'0' {
                    remove += 1;
                } else if bytes[i] == b'.' {
                    remove += 1;
                    break;
                } else {
                    break;
                }
                i -= 1;
            }
            s.truncate(s.len() - remove);
        }
        s.trim_start_matches([' ', '\t', '\r', '\n']).to_owned()
    }

    pub fn to_int(value: f32) -> i32 {
        if !(value > -2_147_483_904.0 && value < 2_147_483_648.0) {
            i32::MIN
        } else {
            value as i32
        }
    }
}

fn is_command(token: &str) -> bool {
    matches!(token, "m" | "l" | "b" | "s")
}

fn sub(a: PointF, b: PointF) -> PointF {
    PointF::new(a.x - b.x, a.y - b.y)
}

fn mul(a: PointF, f: f32) -> PointF {
    PointF::new(a.x * f, a.y * f)
}

fn divide(a: PointF, f: f32) -> PointF {
    let inv = 1.0_f32 / f;
    PointF::new(a.x * inv, a.y * inv)
}

fn line(out: &mut Overlay, from: PointF, to: PointF, argb: u32, width: f32) {
    out.lines.push(OverlayLine {
        from,
        to,
        width,
        argb,
    });
}

pub fn parse_vector_points(vector: &str) -> Vec<VectorPoint> {
    let mut points = Vec::new();
    let mut tmpx = 0.0_f64;
    let mut gotx = false;
    let mut start = false;
    let mut points_after_start = 1i32;
    let mut kind = 'm';
    let bytes = vector.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() {
        if bytes[at] == b' ' {
            at += 1;
            continue;
        }
        let end = vector[at..].find(' ').map_or(bytes.len(), |rel| at + rel);
        let mut token = &vector[at..end];
        at = end;
        if token == "p" {
            token = "s";
        }
        if is_command(token) {
            kind = token.chars().next().unwrap_or('m');
            start = true;
            points_after_start = 1;
        } else if token == "c" {
            start = true;
            continue;
        } else if gotx {
            let Some(tmpy) = legacy::c_double(token) else {
                gotx = false;
                continue;
            };
            points.push(VectorPoint {
                x: tmpx as f32,
                y: tmpy as f32,
                kind,
                start,
                selected: false,
            });
            gotx = false;
            if (kind == 'l' || (kind == 'm' && points_after_start == 1))
                || (kind == 'b' && points_after_start == 3)
            {
                if kind == 'm' {
                    kind = 'l';
                }
                start = true;
                points_after_start = 0;
            } else {
                start = false;
            }
            points_after_start += 1;
        } else if let Some(v) = legacy::c_double(token) {
            tmpx = v;
            gotx = true;
        }
    }
    points
}

pub fn serialize_vector_points(points: &[VectorPoint], format: &str, offset: PointF) -> String {
    let mut visual = String::new();
    let mut last_type = '\0';
    let mut count_b = 0i32;
    let mut spline = false;
    let psize = points.len();
    for (i, pos) in points.iter().enumerate() {
        let x = pos.x + offset.x;
        let y = pos.y + offset.y;
        if count_b != 0 && !pos.start {
            visual.push_str(&legacy::getfloat(x, format));
            visual.push(' ');
            visual.push_str(&legacy::getfloat(y, format));
            visual.push(' ');
            count_b += 1;
        } else {
            if spline {
                visual.push_str("c ");
                spline = false;
            }
            if last_type != pos.kind || pos.kind == 'm' {
                visual.push(pos.kind);
                visual.push(' ');
                last_type = pos.kind;
            }
            visual.push_str(&legacy::getfloat(x, format));
            visual.push(' ');
            visual.push_str(&legacy::getfloat(y, format));
            visual.push(' ');
            if pos.kind == 'b' || pos.kind == 's' {
                count_b = 1;
                if pos.kind == 's' {
                    spline = true;
                }
            }
        }
        if pos.kind == 'm'
            && psize > 1
            && (i >= psize - 1 || (i + 1 < psize && points[i + 1].kind == 'm'))
        {
            visual.push_str("l ");
            visual.push_str(&legacy::getfloat(x, format));
            visual.push(' ');
            visual.push_str(&legacy::getfloat(y, format));
            visual.push(' ');
        }
    }
    if spline {
        visual.push_str("c ");
    }
    while visual.ends_with([' ', '\t', '\r', '\n']) {
        visual.pop();
    }
    visual
}

pub fn flatten_curve(control: &[PointF; 4], bspline: bool) -> Vec<PointF> {
    let mut table = Vec::new();
    let x = [control[0].x, control[1].x, control[2].x, control[3].x];
    let y = [control[0].y, control[1].y, control[2].y, control[3].y];
    let (a, b) = if bspline {
        (
            [
                ((f64::from(x[0]) + 4.0 * f64::from(x[1]) + f64::from(x[2])) / 6.0) as f32,
                ((-3.0 * f64::from(x[0]) + 3.0 * f64::from(x[2])) / 6.0) as f32,
                ((3.0 * f64::from(x[0]) - 6.0 * f64::from(x[1]) + 3.0 * f64::from(x[2])) / 6.0)
                    as f32,
                ((-f64::from(x[0]) + 3.0 * f64::from(x[1]) - 3.0 * f64::from(x[2])
                    + f64::from(x[3]))
                    / 6.0) as f32,
            ],
            [
                ((f64::from(y[0]) + 4.0 * f64::from(y[1]) + f64::from(y[2])) / 6.0) as f32,
                ((-3.0 * f64::from(y[0]) + 3.0 * f64::from(y[2])) / 6.0) as f32,
                ((3.0 * f64::from(y[0]) - 6.0 * f64::from(y[1]) + 3.0 * f64::from(y[2])) / 6.0)
                    as f32,
                ((-f64::from(y[0]) + 3.0 * f64::from(y[1]) - 3.0 * f64::from(y[2])
                    + f64::from(y[3]))
                    / 6.0) as f32,
            ],
        )
    } else {
        (
            [
                x[0],
                -3.0 * x[0] + 3.0 * x[1],
                3.0 * x[0] - 6.0 * x[1] + 3.0 * x[2],
                -x[0] + 3.0 * x[1] - 3.0 * x[2] + x[3],
            ],
            [
                y[0],
                -3.0 * y[0] + 3.0 * y[1],
                3.0 * y[0] - 6.0 * y[1] + 3.0 * y[2],
                -y[0] + 3.0 * y[1] - 3.0 * y[2] + y[3],
            ],
        )
    };
    let maxaccel1 = (2.0 * b[2]).abs() + (6.0 * b[3]).abs();
    let maxaccel2 = (2.0 * a[2]).abs() + (6.0 * a[3]).abs();
    let maxaccel = if maxaccel1 > maxaccel2 {
        maxaccel1
    } else {
        maxaccel2
    };
    let mut h = 1.0_f32;
    if maxaccel > 4.0 {
        h = (4.0_f32 / maxaccel).sqrt();
    }
    if h.is_nan() || h < 1.0_f32 / 1024.0 {
        h = 1.0_f32 / 1024.0;
    }
    let mut t = 0.0_f32;
    while f64::from(t) < 1.0 {
        let px = a[0] + t * (a[1] + t * (a[2] + t * a[3]));
        let py = b[0] + t * (b[1] + t * (b[2] + t * b[3]));
        table.push(PointF::new(px, py));
        t += h;
    }
    let px = a[0] + a[1] + a[2] + a[3];
    let py = b[0] + b[1] + b[2] + b[3];
    table.push(PointF::new(px, py));
    table
}

pub fn dashed_lines(out: &mut Overlay, vector: &[PointF], dash_len: i32, argb: u32, width: f32) {
    if vector.len() < 2 {
        return;
    }
    for i in 0..vector.len() - 1 {
        let i_plus_1 = i + 1;
        let pdiff = sub(vector[i], vector[i_plus_1]);
        let len = (pdiff.x * pdiff.x + pdiff.y * pdiff.y).sqrt();
        if len == 0.0 {
            return;
        }
        let diff_units = divide(pdiff, len);
        let dash = (dash_len as f32) * out.unit;
        let single_movement = 1.0_f32 / (len / (dash * 2.0));
        let mut p0 = vector[i];
        let mut p1 = p0;
        let mut j = 0.0_f32;
        while j <= 1.0 {
            p1 = sub(p1, mul(diff_units, dash));
            if j + single_movement >= 1.0 {
                p1 = vector[i_plus_1];
            }
            line(out, p0, p1, argb, width);
            p1 = sub(p1, mul(diff_units, dash));
            p0 = sub(p0, mul(mul(diff_units, dash), 2.0));
            j += single_movement;
        }
    }
}

pub fn point_square(out: &mut Overlay, pos: PointF, sel: bool, rcsize: f32) {
    out.polygons.push(OverlayPolygon {
        points: vec![
            PointF::new(pos.x - rcsize, pos.y - rcsize),
            PointF::new(pos.x + rcsize, pos.y - rcsize),
            PointF::new(pos.x + rcsize, pos.y + rcsize),
            PointF::new(pos.x - rcsize, pos.y + rcsize),
        ],
        fill: if sel {
            out.handles.selected_fill
        } else {
            out.handles.fill
        },
        border: out.handles.border,
        more: Vec::new(),
        above: true,
    });
}

pub fn point_circle(out: &mut Overlay, pos: PointF, sel: bool, crsize: f32) {
    let rad = std::f32::consts::PI / 180.0;
    let mut points = Vec::with_capacity(18);
    for j in 0..18 {
        let angle = ((j * 20) as f32) * rad;
        points.push(PointF::new(
            pos.x + crsize * angle.exact_sin(),
            pos.y + crsize * angle.exact_cos(),
        ));
    }
    out.polygons.push(OverlayPolygon {
        points,
        fill: if sel {
            out.handles.selected_fill
        } else {
            out.handles.fill
        },
        border: out.handles.border,
        more: Vec::new(),
        above: true,
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VectorFrame {
    pub coeff_w: f32,
    pub coeff_h: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom_move: PointF,
    pub zoom_scale: PointF,
    pub video_rect: IntRect,
    pub unit: f32,
}

impl Default for VectorFrame {
    fn default() -> Self {
        Self {
            coeff_w: 1.0,
            coeff_h: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
            zoom_move: PointF::new(0.0, 0.0),
            zoom_scale: PointF::new(1.0, 1.0),
            video_rect: IntRect::default(),
            unit: 1.0,
        }
    }
}

impl VectorFrame {
    #[inline]
    pub fn point_area(&self) -> f32 {
        if self.zoom_scale.x == 1.0 {
            4.0 * self.unit
        } else {
            4.0 * self.unit / self.zoom_scale.x
        }
    }

    pub fn to_view(&self, p: VectorPoint) -> PointF {
        PointF::new(
            (((p.x + self.offset_x) / self.coeff_w) - self.zoom_move.x) * self.zoom_scale.x,
            (((p.y + self.offset_y) / self.coeff_h) - self.zoom_move.y) * self.zoom_scale.y,
        )
    }
}

pub trait VectorCallbacks {
    fn apply(&mut self, points: &[VectorPoint], commit: bool);
    fn bell(&mut self);
    fn notice(&mut self, notice: ToolNotice);
}

struct DynCallbacks<'a>(&'a mut dyn VectorCallbacks);

impl VectorCallbacks for DynCallbacks<'_> {
    fn apply(&mut self, points: &[VectorPoint], commit: bool) {
        self.0.apply(points, commit);
    }
    fn bell(&mut self) {
        self.0.bell();
    }
    fn notice(&mut self, notice: ToolNotice) {
        self.0.notice(notice);
    }
}

#[derive(Clone, Debug)]
struct Stroke {
    before: Vec<VectorPoint>,
    samples: Vec<PointF>,
    view_pixel: f32,
    curves: i32,
}

#[derive(Clone, Debug)]
pub struct VectorEditor {
    pub points: Vec<VectorPoint>,
    pub mode: i32,
    pub drawing: bool,
    pub mode_count: i32,
    pub smoothing: i32,
    stroke: Vec<PointF>,
    stroking: bool,
    last_stroke: Option<Stroke>,
    acpoint: VectorPoint,
    lastpoint: VectorPoint,
    grabbed: i32,
    x: i32,
    y: i32,
    lastpos: i32,
    draw_selection: bool,
    draw_tool_lines: bool,
    draw_cross: bool,
    selection: IntRect,
    diff_x: i32,
    diff_y: i32,
    firstmove: PointF,
    axis: u8,
}

impl Default for VectorEditor {
    fn default() -> Self {
        Self::new()
    }
}

impl VectorEditor {
    // MUST KILL: MOVE adds a separate "m" point (DRAG moves points); INVERT_SLOT is a button index
    pub const DRAG: i32 = 0;
    pub const LINE: i32 = 1;
    pub const BEZIER: i32 = 2;
    pub const SPLINE: i32 = 3;
    pub const MOVE: i32 = 4;
    pub const DELETE: i32 = 5;
    pub const INVERT_SLOT: i32 = 6;
    pub const FREEHAND: i32 = 7;
    pub const MODE_COUNT: i32 = 7;

    pub fn new() -> Self {
        Self {
            points: Vec::new(),
            mode: Self::LINE,
            drawing: false,
            mode_count: Self::MODE_COUNT,
            smoothing: DEFAULT_SMOOTHING,
            stroke: Vec::new(),
            stroking: false,
            last_stroke: None,
            acpoint: VectorPoint::default(),
            lastpoint: VectorPoint::default(),
            grabbed: -1,
            x: 0,
            y: 0,
            lastpos: -1,
            draw_selection: false,
            draw_tool_lines: false,
            draw_cross: false,
            selection: IntRect::default(),
            diff_x: 0,
            diff_y: 0,
            firstmove: PointF::default(),
            axis: 0,
        }
    }

    pub fn normalise_first(&mut self) {
        if let Some(first) = self.points.first_mut()
            && first.kind != 'm'
        {
            first.kind = 'm';
        }
    }

    pub fn end_drag(&mut self) {
        self.grabbed = -1;
        self.draw_selection = false;
    }

    pub fn forget_stroke(&mut self) {
        self.last_stroke = None;
    }

    pub fn stroke_curves(&self) -> Option<i32> {
        self.last_stroke.as_ref().map(|s| s.curves)
    }

    pub const fn stroking(&self) -> bool {
        self.stroking
    }

    pub const fn grabbed(&self) -> i32 {
        self.grabbed
    }

    pub const fn hovered(&self) -> i32 {
        self.lastpos
    }

    pub const fn selecting(&self) -> bool {
        self.draw_selection
    }

    pub const fn shows_cross(&self) -> bool {
        self.draw_cross
    }

    pub const fn shows_tool_lines(&self) -> bool {
        self.draw_tool_lines
    }

    pub const fn selection(&self) -> IntRect {
        self.selection
    }

    pub fn wheel(&mut self, steps: i32) {
        // MUST KILL: the wheel cycles legacy's buttons only, so it leaves Freehand as if from beside Spline
        if self.mode == Self::FREEHAND {
            self.mode = if steps > 0 {
                Self::SPLINE + 1
            } else {
                Self::SPLINE
            };
        }
        self.mode -= steps;
        if self.mode < 0 {
            self.mode = self.mode_count - 1;
        } else if self.mode >= self.mode_count {
            self.mode = 0;
        }
    }

    #[inline]
    pub fn check_pos(&self, mut pos: PointF, frame: &VectorFrame, retlast: bool) -> i32 {
        pos.x = (pos.x * frame.coeff_w) - frame.offset_x;
        pos.y = (pos.y * frame.coeff_h) - frame.offset_y;
        let coeff_point_area = frame.point_area() * frame.coeff_w;
        for (i, pt) in self.points.iter().enumerate() {
            if (pos.x - pt.x).abs() < coeff_point_area && (pos.y - pt.y).abs() < coeff_point_area {
                return i as i32;
            }
        }
        if retlast {
            self.points.len() as i32
        } else {
            -1
        }
    }

    pub fn add_curve(
        &mut self,
        mut pos: PointF,
        mut whereis: i32,
        kind: char,
        frame: &VectorFrame,
    ) {
        pos.x = (pos.x * frame.coeff_w) - frame.offset_x;
        pos.y = (pos.y * frame.coeff_h) - frame.offset_y;
        let prev_point = if whereis == 0 {
            0
        } else {
            (whereis - 1) as usize
        };
        if whereis != self.points.len() as i32 {
            whereis += 1;
        }
        let oldx = legacy::to_int(self.points[prev_point].x) as f32;
        let oldy = legacy::to_int(self.points[prev_point].y) as f32;
        let diffx = legacy::to_int((pos.x - oldx) / 3.0) as f32;
        let diffy = legacy::to_int((pos.y - oldy) / 3.0) as f32;
        let w = whereis as usize;
        self.points.insert(
            w,
            VectorPoint {
                x: pos.x - diffx * 2.0,
                y: pos.y - diffy * 2.0,
                kind,
                start: true,
                selected: false,
            },
        );
        self.points.insert(
            w + 1,
            VectorPoint {
                x: pos.x - diffx,
                y: pos.y - diffy,
                kind,
                start: false,
                selected: false,
            },
        );
        self.points.insert(
            w + 2,
            VectorPoint {
                x: pos.x,
                y: pos.y,
                kind,
                start: false,
                selected: false,
            },
        );
        self.acpoint = self.points[w + 2];
    }

    pub fn add_curve_point(&mut self, pos: PointF, whereis: i32, frame: &VectorFrame) -> bool {
        let mut isstart = false;
        let w = whereis as usize;
        let is_in_range = self.points.len() > w;
        let prev = if whereis == 0 { 0 } else { w - 1 };
        if self.points[prev].kind == 's' || (is_in_range && self.points[w].kind == 's') {
            if is_in_range && self.points[w].start {
                self.points[w].start = false;
                isstart = true;
            }
            self.points.insert(
                w,
                VectorPoint {
                    x: (pos.x * frame.coeff_w) - frame.offset_x,
                    y: (pos.y * frame.coeff_h) - frame.offset_y,
                    kind: 's',
                    start: isstart,
                    selected: false,
                },
            );
            return true;
        }
        false
    }

    pub fn add_line(&mut self, pos: PointF, whereis: i32, frame: &VectorFrame) {
        let w = whereis as usize;
        self.points.insert(
            w,
            VectorPoint {
                x: (pos.x * frame.coeff_w) - frame.offset_x,
                y: (pos.y * frame.coeff_h) - frame.offset_y,
                kind: 'l',
                start: true,
                selected: false,
            },
        );
        self.acpoint = self.points[w];
    }

    pub fn add_move(&mut self, pos: PointF, whereis: i32, frame: &VectorFrame) {
        let w = whereis as usize;
        self.points.insert(
            w,
            VectorPoint {
                x: (pos.x * frame.coeff_w) - frame.offset_x,
                y: (pos.y * frame.coeff_h) - frame.offset_y,
                kind: 'm',
                start: true,
                selected: false,
            },
        );
        self.acpoint = self.points[w];
    }

    #[inline]
    pub fn select_points(&mut self, frame: &VectorFrame) {
        let x = self.selection.left.min(self.selection.right) as f32;
        let y = self.selection.top.min(self.selection.bottom) as f32;
        let r = self.selection.left.max(self.selection.right) as f32;
        let b = self.selection.top.max(self.selection.bottom) as f32;
        let sx = if frame.zoom_scale.x == frame.coeff_w {
            1.0
        } else {
            frame.zoom_scale.x / frame.coeff_w
        };
        let sy = if frame.zoom_scale.y == frame.coeff_h {
            1.0
        } else {
            frame.zoom_scale.y / frame.coeff_h
        };
        let ox = frame.offset_x;
        let oy = frame.offset_y;
        let mx = frame.zoom_move.x * frame.zoom_scale.x;
        let my = frame.zoom_move.y * frame.zoom_scale.y;
        for p in &mut self.points {
            let ptx = (p.x + ox) * sx - mx;
            let pty = (p.y + oy) * sy - my;
            p.selected = ptx >= x && ptx <= r && pty >= y && pty <= b;
        }
    }

    #[inline]
    pub fn update_selection_drag(&mut self, x: i32, y: i32, frame: &VectorFrame) {
        self.x = x;
        self.y = y;
        self.selection.right = x;
        self.selection.bottom = y;
        self.select_points(frame);
    }

    #[inline]
    pub fn hover_move(&mut self, x: i32, y: i32, frame: &VectorFrame) {
        self.x = x;
        self.y = y;
        let zx = if frame.zoom_scale.x == 1.0 {
            x as f32 + frame.zoom_move.x
        } else {
            (x as f32 / frame.zoom_scale.x) + frame.zoom_move.x
        };
        let zy = if frame.zoom_scale.y == 1.0 {
            y as f32 + frame.zoom_move.y
        } else {
            (y as f32 / frame.zoom_scale.y) + frame.zoom_move.y
        };
        let pos = self.check_pos(PointF::new(zx, zy), frame, false);
        if pos != -1 {
            self.acpoint = self.points[pos as usize];
            self.lastpos = pos;
        } else if self.lastpos >= 0 && (self.lastpos as usize) < self.points.len() {
            self.lastpos = -1;
        }
        if self.mode >= 1 && self.mode <= 3 && pos == -1 {
            if self.points.is_empty() {
                return;
            }
            self.draw_tool_lines = true;
        } else if self.draw_tool_lines {
            self.draw_tool_lines = false;
        }
        if self.mode == 0 || pos != -1 || self.mode > 3 {
            self.draw_cross = true;
        }
    }

    pub fn change_selection(&mut self, select: bool) {
        for p in &mut self.points {
            p.selected = select;
        }
    }

    pub fn find_point(&self, pos: i32, kind: char, next_start: bool, from_end: bool) -> i32 {
        let mut j = pos;
        let size = self.points.len() as i32;
        while if from_end { j >= 0 } else { j < size } {
            let p = self.points[j as usize];
            if if next_start { p.start } else { p.kind == kind } {
                break;
            }
            if from_end {
                j -= 1;
            } else {
                j += 1;
            }
        }
        j
    }

    pub fn find_snap_point(&self, pos: VectorPoint, point_to_skip: usize) -> VectorPoint {
        let mut xfound = false;
        let mut yfound = false;
        let mut mod_x = pos.x;
        let mut mod_y = pos.y;
        let maxdiff = 10.0_f32;
        for (i, p) in self.points.iter().enumerate() {
            if i == point_to_skip {
                continue;
            }
            if !xfound && (p.x - mod_x).abs() <= maxdiff {
                xfound = true;
                mod_x = p.x;
            }
            if !yfound && (p.y - mod_y).abs() <= maxdiff {
                yfound = true;
                mod_y = p.y;
            }
        }
        VectorPoint {
            x: mod_x,
            y: mod_y,
            ..pos
        }
    }

    pub fn check_curve(&self, pos: i32, check_spline: bool) -> i32 {
        let points_size = self.points.len();
        if pos < 0 || (pos as usize) > points_size {
            return points_size as i32;
        }
        if pos < 2 || (pos as usize) >= points_size {
            return pos;
        }
        if self.points[pos as usize].kind == 'b' {
            let mut start = 1i32;
            let mut end = (points_size as i32) - 1;
            let mut result = -1i32;
            for i in (1..pos).rev() {
                if self.points[i as usize].kind != 'b' {
                    start = i + 1;
                    break;
                }
            }
            for i in (pos + 1)..(points_size as i32) {
                if self.points[i as usize].kind != 'b' {
                    end = i;
                    break;
                }
            }
            if end - start > 4 || start == pos {
                let mut i = start;
                while i <= end {
                    if pos == i {
                        result = i;
                    } else if i > pos {
                        break;
                    }
                    i += 3;
                }
            }
            return result;
        }
        if check_spline && self.points[pos as usize].kind == 's' {
            return -1;
        }
        pos
    }

    pub fn remove_points(
        &mut self,
        selected_point: i32,
        cb: &mut dyn VectorCallbacks,
        from_keyboard: bool,
    ) {
        let mut sels: Vec<usize> = self
            .points
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.selected.then_some(i))
            .collect();
        if selected_point != -1 {
            let sp = selected_point as usize;
            if !sels.contains(&sp) {
                sels.push(sp);
                sels.sort_unstable();
            }
        }
        if sels.is_empty() {
            return;
        }
        let mut last_remove_i = usize::MAX;
        for &j in sels.iter().rev() {
            if j >= last_remove_i || j >= self.points.len() {
                continue;
            }
            let kind = self.points[j].kind;
            let mut num_removed = 1usize;
            let mut remove_i = j;
            if kind == 'b' {
                while remove_i > 0 && !self.points[remove_i].start {
                    remove_i -= 1;
                }
                num_removed = 2;
                if remove_i + 2 == j {
                    num_removed = 3;
                } else if remove_i + 2 < self.points.len() {
                    self.points[remove_i + 2].kind = 'l';
                    self.points[remove_i + 2].start = true;
                }
            }
            if kind == 's' {
                let mut first_point = j;
                while first_point > 0 && !self.points[first_point].start {
                    first_point -= 1;
                }
                let mut last_point = j + 1;
                while last_point < self.points.len() {
                    if self.points[last_point].start {
                        last_point -= 1;
                        break;
                    }
                    last_point += 1;
                }
                if (last_point - first_point) < 4 {
                    remove_i = first_point;
                    num_removed = last_point - first_point;
                }
            }
            let remove_end = self.points.len().min(remove_i + num_removed);
            self.points.drain(remove_i..remove_end);
            if kind == 'm' && j < self.points.len() && self.points[j].kind != 'm' {
                let is_bezier = self.points[j].kind == 'b';
                self.points[j].kind = 'm';
                self.points[j].start = true;
                if is_bezier && j == 0 && j + 2 < self.points.len() {
                    self.points[2].kind = 'l';
                    self.points.drain(1..2);
                }
            }
            last_remove_i = remove_i;
        }
        cb.apply(&self.points, false);
        if from_keyboard {
            cb.apply(&self.points, true);
        }
    }

    pub fn move_selected(&mut self, x: f32, y: f32, cb: &mut dyn VectorCallbacks) {
        let mut modified = false;
        for p in &mut self.points {
            if p.selected {
                p.x += x;
                p.y += y;
                modified = true;
            }
        }
        if modified {
            cb.apply(&self.points, false);
            cb.apply(&self.points, true);
        }
    }

    pub fn key(&mut self, event: &Key, _frame: &VectorFrame, cb: &mut dyn VectorCallbacks) -> bool {
        if event.release {
            return false;
        }
        if event.control && event.key == keys::A {
            self.change_selection(true);
            return true;
        }
        if event.key == keys::DELETE {
            self.forget_stroke();
            self.remove_points(-1, cb, true);
            return true;
        }
        if let Some(direction) = nudge_direction(event, false) {
            self.forget_stroke();
            let increase = if event.shift && self.drawing {
                0.1
            } else {
                1.0
            };
            self.move_selected(direction.x * increase, direction.y * increase, cb);
            return true;
        }
        false
    }

    pub fn pointer(&mut self, event: &Pointer, frame: &VectorFrame, cb: &mut dyn VectorCallbacks) {
        self.pointer_with(event, frame, &mut DynCallbacks(cb));
    }

    #[inline]
    pub fn pointer_with<C: VectorCallbacks>(
        &mut self,
        event: &Pointer,
        frame: &VectorFrame,
        cb: &mut C,
    ) {
        self.x = event.x;
        self.y = event.y;
        if event.kind == PointerKind::Move
            && self.draw_selection
            && !self.stroking
            && self.grabbed == -1
        {
            if !event.left_down {
                let zx = if frame.zoom_scale.x == 1.0 {
                    self.x as f32 + frame.zoom_move.x
                } else {
                    (self.x as f32 / frame.zoom_scale.x) + frame.zoom_move.x
                };
                let zy = if frame.zoom_scale.y == 1.0 {
                    self.y as f32 + frame.zoom_move.y
                } else {
                    (self.y as f32 / frame.zoom_scale.y) + frame.zoom_move.y
                };
                let pos = self.check_pos(PointF::new(zx, zy), frame, false);
                if pos != -1 {
                    self.acpoint = self.points[pos as usize];
                    self.lastpos = pos;
                } else if self.lastpos >= 0 && (self.lastpos as usize) < self.points.len() {
                    self.lastpos = -1;
                }
                if self.mode >= 1 && self.mode <= 3 && pos == -1 {
                    if self.points.is_empty() {
                        return;
                    }
                    self.draw_tool_lines = true;
                } else if self.draw_tool_lines {
                    self.draw_tool_lines = false;
                }
            }
            self.selection.right = self.x;
            self.selection.bottom = self.y;
            self.select_points(frame);
            return;
        }
        let mut zx = if frame.zoom_scale.x == 1.0 {
            self.x as f32 + frame.zoom_move.x
        } else {
            (self.x as f32 / frame.zoom_scale.x) + frame.zoom_move.x
        };
        let mut zy = if frame.zoom_scale.y == 1.0 {
            self.y as f32 + frame.zoom_move.y
        } else {
            (self.y as f32 / frame.zoom_scale.y) + frame.zoom_move.y
        };
        let xy = PointF::new(zx, zy);
        let press = event.kind == PointerKind::Press;
        let click = press && event.button == PointerButton::Left;
        let leftisdown = event.left_down;
        let right = press && event.button == PointerButton::Right;
        let ctrl = event.control;
        let leaving = event.kind == PointerKind::Leave;
        let psize = self.points.len();

        if !press && !leftisdown {
            let pos = self.check_pos(xy, frame, false);
            if pos != -1 {
                self.acpoint = self.points[pos as usize];
                self.lastpos = pos;
            } else if self.lastpos >= 0 && (self.lastpos as usize) < psize {
                self.lastpos = -1;
            }
            if self.mode >= 1 && self.mode <= 3 && pos == -1 && !leaving {
                if psize < 1 {
                    return;
                }
                self.draw_tool_lines = true;
            } else if self.draw_tool_lines {
                self.draw_tool_lines = false;
            }
            if !self.draw_selection && (self.mode == 0 || pos != -1 || self.mode > 3) {
                self.draw_cross = true;
            }
            if leaving && self.draw_cross {
                self.draw_cross = false;
            }
            if event.kind == PointerKind::Move && !self.stroking && !self.draw_selection {
                return;
            }
        }

        if self.stroking {
            if leftisdown {
                let pixel = frame.coeff_w / frame.zoom_scale.x;
                let p = PointF::new(
                    (zx * frame.coeff_w) - frame.offset_x,
                    (zy * frame.coeff_h) - frame.offset_y,
                );
                if let Some(&back) = self.stroke.last()
                    && (p.x - back.x).exact_hypot(p.y - back.y) >= pixel
                {
                    self.stroke.push(p);
                }
                return;
            }
            self.stroking = false;
            let samples = std::mem::take(&mut self.stroke);
            self.last_stroke = Some(Stroke {
                before: self.points.clone(),
                samples,
                view_pixel: frame.coeff_w / frame.zoom_scale.x,
                curves: 0,
            });
            self.place_stroke();
            if self.last_stroke.as_ref().is_none_or(|s| s.curves == 0) {
                self.last_stroke = None;
                return;
            }
            cb.apply(&self.points, false);
            cb.apply(&self.points, true);
            return;
        }
        if press {
            self.forget_stroke();
        }
        if self.mode == Self::FREEHAND && click {
            self.grabbed = -1;
            self.draw_cross = false;
            self.stroking = true;
            self.stroke = vec![PointF::new(
                (zx * frame.coeff_w) - frame.offset_x,
                (zy * frame.coeff_h) - frame.offset_y,
            )];
            return;
        }

        if event.kind == PointerKind::Release {
            if event.button == PointerButton::None {
                return;
            }
            if !self.draw_selection {
                cb.apply(&self.points, true);
            } else {
                self.draw_selection = false;
            }
            return;
        }
        if (press && event.button == PointerButton::Middle) || (self.mode == Self::DELETE && click)
        {
            self.grabbed = -1;
            let pos = self.check_pos(xy, frame, false);
            self.remove_points(pos, cb, false);
            return;
        }

        if click || right {
            self.grabbed = -1;
            self.axis = 0;
            for i in 0..psize {
                let pointx = (self.points[i].x + frame.offset_x) / frame.coeff_w;
                let pointy = (self.points[i].y + frame.offset_y) / frame.coeff_h;
                if (pointx - zx).abs() < frame.point_area()
                    && (pointy - zy).abs() < frame.point_area()
                {
                    self.acpoint = self.points[i];
                    self.lastpoint = self.acpoint;
                    if !self.acpoint.selected && !ctrl {
                        self.change_selection(false);
                    }
                    self.points[i].selected = if right {
                        false
                    } else if ctrl {
                        !self.points[i].selected
                    } else {
                        true
                    };
                    self.grabbed = i as i32;
                    self.diff_x = legacy::to_int(pointx - zx);
                    self.diff_y = legacy::to_int(pointy - zy);
                    self.firstmove = PointF::new(zx, zy);
                    break;
                }
            }

            if self.mode >= 1 && self.mode <= 3 && (self.grabbed == -1 || right) {
                if self.points.is_empty() {
                    self.add_move(xy, 0, frame);
                    cb.apply(&self.points, false);
                    return;
                }
                let mut pos = self.check_pos(xy, frame, true);
                match self.mode {
                    Self::LINE => {
                        if right && self.grabbed != -1 {
                            pos += 1;
                            pos = self.check_curve(pos, true);
                            if pos < 0 {
                                cb.bell();
                                return;
                            }
                        }
                        self.add_line(xy, pos, frame);
                    }
                    Self::BEZIER => {
                        self.add_curve(xy, pos, 'b', frame);
                    }
                    Self::SPLINE => {
                        if right && self.grabbed != -1 {
                            pos += 1;
                            pos = self.check_curve(pos, false);
                            if pos < 0 {
                                cb.bell();
                                return;
                            }
                        }
                        let check_idx = if pos == psize as i32 {
                            psize - 1
                        } else {
                            pos as usize
                        };
                        if self.points[check_idx].kind == 's' {
                            if !self.add_curve_point(xy, pos, frame) {
                                cb.bell();
                            }
                        } else {
                            self.add_curve(xy, pos, 's', frame);
                        }
                    }
                    _ => {}
                }
                cb.apply(&self.points, false);
                return;
            }

            if self.mode == Self::MOVE && self.grabbed == -1 {
                let pos = self.check_pos(xy, frame, true);
                if psize > 0 {
                    let check_idx = if pos == psize as i32 {
                        psize - 1
                    } else {
                        pos as usize
                    };
                    if self.points[check_idx].kind == 'm' {
                        cb.notice(ToolNotice::DoubleMBlocked);
                        return;
                    }
                }
                self.add_move(xy, pos, frame);
                cb.apply(&self.points, false);
                self.mode = Self::LINE;
            } else if self.grabbed == -1 {
                self.draw_selection = true;
                self.draw_cross = false;
                self.selection = IntRect {
                    left: self.x,
                    top: self.y,
                    right: self.x,
                    bottom: self.y,
                };
                self.select_points(frame);
            }
            return;
        }

        if leftisdown
            && self.grabbed != -1
            && (self.grabbed as usize) < psize
            && event.kind == PointerKind::Move
        {
            let w = (frame.video_rect.right - frame.video_rect.left) as f32;
            let h = (frame.video_rect.bottom - frame.video_rect.top) as f32;
            let cx = if zx < w { zx } else { w };
            zx = if 0.0 > cx { 0.0 } else { cx };
            let cy = if zy < h { zy } else { h };
            zy = if 0.0 > cy { 0.0 } else { cy };
            let grabbed_idx = self.grabbed as usize;
            let mut g = self.points[grabbed_idx];
            g.x = ((zx + self.diff_x as f32) * frame.coeff_w) - frame.offset_x;
            g.y = ((zy + self.diff_y as f32) * frame.coeff_h) - frame.offset_y;
            if event.alt {
                g = self.find_snap_point(g, grabbed_idx);
            }
            if !g.selected {
                g.selected = true;
            }
            if event.shift {
                let diffx = legacy::to_int((self.firstmove.x - zx).abs());
                let diffy = legacy::to_int((self.firstmove.y - zy).abs());
                if diffx != diffy {
                    self.axis = if diffx > diffy { 2 } else { 1 };
                }
                if self.axis == 1 {
                    g.x = self.lastpoint.x;
                }
                if self.axis == 2 {
                    g.y = self.lastpoint.y;
                }
            }
            self.points[grabbed_idx] = g;
            if g.selected {
                let movementx = self.acpoint.x - g.x;
                let movementy = self.acpoint.y - g.y;
                for (i, pt) in self.points.iter_mut().enumerate() {
                    if pt.selected && i != grabbed_idx {
                        pt.x -= movementx;
                        pt.y -= movementy;
                    }
                }
            }
            self.acpoint = g;
            cb.apply(&self.points, false);
            self.lastpos = -1;
        }
        if self.draw_selection {
            self.selection.right = self.x;
            self.selection.bottom = self.y;
            self.select_points(frame);
        }
    }

    fn place_stroke(&mut self) {
        let Some(stroke) = self.last_stroke.as_mut() else {
            return;
        };
        self.points = stroke.before.clone();
        let curves = fit_stroke(
            &stroke.samples,
            freehand_tolerance(self.smoothing) * f64::from(stroke.view_pixel),
        );
        stroke.curves = curves.len() as i32;
        if curves.is_empty() {
            return;
        }
        self.points.push(VectorPoint {
            x: curves[0][0].x,
            y: curves[0][0].y,
            kind: 'm',
            start: true,
            selected: false,
        });
        for c in &curves {
            self.points.push(VectorPoint {
                x: c[1].x,
                y: c[1].y,
                kind: 'b',
                start: true,
                selected: false,
            });
            self.points.push(VectorPoint {
                x: c[2].x,
                y: c[2].y,
                kind: 'b',
                start: false,
                selected: false,
            });
            self.points.push(VectorPoint {
                x: c[3].x,
                y: c[3].y,
                kind: 'b',
                start: false,
                selected: false,
            });
        }
    }

    pub fn refit_stroke(&mut self) -> bool {
        if self.last_stroke.is_none() {
            return false;
        }
        self.place_stroke();
        true
    }

    fn draw_rect(&self, out: &mut Overlay, frame: &VectorFrame, i: usize) {
        let p = frame.to_view(self.points[i]);
        point_square(out, p, self.points[i].selected, 3.0 * frame.unit);
        out.named.push(NamedHandle {
            path: vec![p],
            reach: 5.0 * frame.unit,
            name: 0,
            closed: false,
            filled: false,
        });
    }

    fn draw_circle(&self, out: &mut Overlay, frame: &VectorFrame, i: usize) {
        let p = frame.to_view(self.points[i]);
        point_circle(out, p, self.points[i].selected, 3.0 * frame.unit);
        out.named.push(NamedHandle {
            path: vec![p],
            reach: 5.0 * frame.unit,
            name: 1,
            closed: false,
            filled: false,
        });
    }

    fn draw_line(&self, out: &mut Overlay, frame: &VectorFrame, i: usize) {
        let mut diff = 1usize;
        if self.points[i - 1].kind == 's' {
            let mut j = (i as i32) - 2;
            while j >= 0 {
                if self.points[j as usize].kind != 's' {
                    break;
                }
                j -= 1;
            }
            diff = ((i as i32) - j - 2) as usize;
        }
        line(
            out,
            frame.to_view(self.points[i - diff]),
            frame.to_view(self.points[i]),
            RED,
            1.0,
        );
        if i > 1 {
            self.draw_rect(out, frame, i - 1);
        }
    }

    fn draw_curve(&self, out: &mut Overlay, frame: &VectorFrame, i: usize, bspline: bool) -> usize {
        let mut v4: Vec<PointF> = Vec::new();
        let mut pts = 3usize;
        let size = self.points.len();
        if bspline {
            let acpos = i - 1;
            let mut bssize = 1usize;
            let mut spos = i + 1;
            while spos < size {
                if self.points[spos].start {
                    break;
                }
                bssize += 1;
                spos += 1;
            }
            pts = bssize;
            bssize += 1;
            for k in 0..bssize {
                let mut control = [PointF::default(); 4];
                let mut acpt = k;
                for slot in &mut control {
                    if acpt > bssize - 1 {
                        acpt = 0;
                    }
                    *slot = frame.to_view(self.points[acpos + acpt]);
                    acpt += 1;
                }
                v4.extend(flatten_curve(&control, true));
            }
            let mut hull = Vec::with_capacity(bssize + 1);
            for j in 0..bssize {
                hull.push(frame.to_view(self.points[i - 1 + j]));
            }
            hull.push(frame.to_view(self.points[i - 1]));
            for pair in hull.windows(2) {
                line(out, pair[0], pair[1], SPLINE_HULL, 1.0);
            }
            let iplus1 = if i + bssize - 2 < size - 1 { i + 1 } else { 0 };
            if i - 1 != 0 || iplus1 != 0 {
                line(out, frame.to_view(self.points[i - 1]), v4[0], RED, 1.0);
                line(out, v4[0], frame.to_view(self.points[iplus1]), RED, 1.0);
            }
        } else {
            if i + 2 >= size {
                return size - i;
            }
            let mut first = self.points[i - 1];
            if self.points[i - 1].kind == 's' {
                let mut j = (i as i32) - 2;
                while j >= 0 {
                    if self.points[j as usize].kind != 's' {
                        break;
                    }
                    j -= 1;
                }
                let diff = ((i as i32) - j - 2) as usize;
                first = self.points[i - diff];
            }
            let control = [
                frame.to_view(first),
                frame.to_view(self.points[i]),
                frame.to_view(self.points[i + 1]),
                frame.to_view(self.points[i + 2]),
            ];
            v4 = flatten_curve(&control, false);
            line(out, control[0], control[1], BEZIER_ARMS, 1.0);
            line(out, control[2], control[3], BEZIER_ARMS, 1.0);
        }
        for pair in v4.windows(2) {
            line(out, pair[0], pair[1], RED, 1.0);
        }
        if i > 1 {
            self.draw_rect(out, frame, i - 1);
        }
        for j in 1..pts {
            self.draw_circle(out, frame, i + j - 1);
        }
        pts
    }

    pub fn draw(&self, out: &mut Overlay, frame: &VectorFrame) {
        if self.draw_selection {
            let s = self.selection;
            let v5 = [
                PointF::new(s.left as f32, s.top as f32),
                PointF::new(s.right as f32, s.top as f32),
                PointF::new(s.right as f32, s.bottom as f32),
                PointF::new(s.left as f32, s.bottom as f32),
                PointF::new(s.left as f32, s.top as f32),
            ];
            dashed_lines(out, &v5, 4, RED, 2.0);
        }
        if self.stroking {
            for pair in self.stroke.windows(2) {
                let a = VectorPoint {
                    x: pair[0].x,
                    y: pair[0].y,
                    ..VectorPoint::default()
                };
                let b = VectorPoint {
                    x: pair[1].x,
                    y: pair[1].y,
                    ..VectorPoint::default()
                };
                line(out, frame.to_view(a), frame.to_view(b), RED, 1.0);
            }
        }
        if self.points.is_empty() {
            return;
        }
        let mut copy = self.clone();
        copy.normalise_first();
        copy.draw_points(out, frame);
    }

    fn draw_points(&self, out: &mut Overlay, frame: &VectorFrame) {
        let size = self.points.len();
        if self.draw_tool_lines {
            let m_point = self.find_point((size as i32) - 1, 'm', false, true);
            if m_point >= 0 && (m_point as usize) < size - 1 {
                let mut v3 = vec![
                    frame.to_view(self.points[m_point as usize]),
                    PointF::new(self.x as f32, self.y as f32),
                    frame.to_view(self.points[size - 1]),
                ];
                if self.points[size - 1].kind == 'm' {
                    v3.pop();
                }
                dashed_lines(out, &v3, 4, RED, 1.0);
            }
        }
        let mut g = if size < 2 || self.points[1].kind == 'm' {
            0usize
        } else {
            1usize
        };
        let mut last_m = 0usize;
        while g < size {
            match self.points[g].kind {
                'l' => {
                    self.draw_line(out, frame, g);
                    g += 1;
                }
                'b' | 's' => {
                    g += self.draw_curve(out, frame, g, self.points[g].kind == 's');
                }
                'm' => {}
                _ => {
                    g += 1;
                }
            }
            if g >= size || self.points[g].kind == 'm' {
                if g < size && self.points[g].kind == 'm' {
                    self.draw_rect(out, frame, g);
                }
                if g > 1 {
                    line(
                        out,
                        frame.to_view(self.points[g - 1]),
                        frame.to_view(self.points[last_m]),
                        RED,
                        1.0,
                    );
                    self.draw_rect(out, frame, last_m);
                    self.draw_rect(out, frame, g - 1);
                }
                last_m = g;
                g += 1;
            }
        }
        if self.lastpos >= 0 && (self.lastpos as usize) < size {
            let pos = frame.to_view(self.points[self.lastpos as usize]);
            let rcsize = 3.0 * frame.unit;
            out.polygons.push(OverlayPolygon {
                points: vec![
                    PointF::new(pos.x - rcsize, pos.y - rcsize),
                    PointF::new(pos.x + rcsize, pos.y - rcsize),
                    PointF::new(pos.x + rcsize, pos.y + rcsize),
                    PointF::new(pos.x - rcsize, pos.y + rcsize),
                ],
                fill: HOVER_FILL,
                border: 0,
                more: Vec::new(),
                above: true,
            });
        }
        if self.draw_cross {
            let x = self.x as f32;
            let y = self.y as f32;
            dashed_lines(
                out,
                &[
                    PointF::new(x, 0.0),
                    PointF::new(x, frame.video_rect.bottom as f32),
                ],
                4,
                CROSS,
                1.0,
            );
            dashed_lines(
                out,
                &[
                    PointF::new(0.0, y),
                    PointF::new(frame.video_rect.right as f32, y),
                ],
                4,
                CROSS,
                1.0,
            );
        }
    }

    fn segments(&self) -> Vec<Segment> {
        let mut out = Vec::new();
        let size = self.points.len();
        let mut run = 0usize;
        for i in 1..size {
            if self.points[i].kind != 'b' || self.points[i - 1].kind != 'b' {
                run = i;
            }
            if self.points[i - 1].kind == 's' {
                continue;
            }
            if self.points[i].kind == 'l' {
                out.push(Segment {
                    index: i as i32,
                    curve: false,
                });
            } else if self.points[i].kind == 'b'
                && (i - run).is_multiple_of(3)
                && i + 2 < size
                && self.points[i + 1].kind == 'b'
                && self.points[i + 2].kind == 'b'
            {
                out.push(Segment {
                    index: i as i32,
                    curve: true,
                });
            }
        }
        out
    }

    fn to_points(&self, device: PointF, frame: &VectorFrame) -> PointF {
        let zx = (device.x / frame.zoom_scale.x) + frame.zoom_move.x;
        let zy = (device.y / frame.zoom_scale.y) + frame.zoom_move.y;
        PointF::new(
            (zx * frame.coeff_w) - frame.offset_x,
            (zy * frame.coeff_h) - frame.offset_y,
        )
    }

    pub fn segment_at(&self, pos: PointF, frame: &VectorFrame) -> Option<Segment> {
        let zoomed_out = PointF::new(
            (pos.x / frame.zoom_scale.x) + frame.zoom_move.x,
            (pos.y / frame.zoom_scale.y) + frame.zoom_move.y,
        );
        if self.check_pos(zoomed_out, frame, false) != -1 {
            return None;
        }
        let at = self.to_points(pos, frame);
        let p = Vec2::new(f64::from(at.x), f64::from(at.y));
        let reach = f64::from(frame.point_area()) * f64::from(frame.coeff_w);
        let mut best = None;
        let mut best_distance = reach;
        for s in self.segments() {
            let idx = s.index as usize;
            let distance = if s.curve {
                let c = cubic_at(&self.points, idx);
                (bezier(&c, nearest_t(&c, p)) - p).length()
            } else {
                distance_to_line(p, vec_of(self.points[idx - 1]), vec_of(self.points[idx]))
            };
            if distance <= best_distance {
                best_distance = distance;
                best = Some(s);
            }
        }
        best
    }

    pub fn edit_segment(
        &mut self,
        segment: Segment,
        edit: SegmentEdit,
        pos: PointF,
        frame: &VectorFrame,
    ) -> bool {
        if !self.segments().contains(&segment) {
            return false;
        }
        self.forget_stroke();
        let i = segment.index as usize;
        let at = |v: Vec2, kind: char, start: bool| VectorPoint {
            x: v.x as f32,
            y: v.y as f32,
            kind,
            start,
            selected: false,
        };
        match edit {
            SegmentEdit::MakeCurve => {
                if segment.curve {
                    return false;
                }
                let a = vec_of(self.points[i - 1]);
                let b = vec_of(self.points[i]);
                self.points[i] = at(b, 'b', false);
                let p1 = at(a + (b - a) * (1.0 / 3.0), 'b', true);
                let p2 = at(a + (b - a) * (2.0 / 3.0), 'b', false);
                self.points.splice(i..i, [p1, p2]);
                if i + 3 < self.points.len() && self.points[i + 3].kind == 'l' {
                    self.points[i + 3].start = true;
                }
                true
            }
            SegmentEdit::MakeStraight => {
                if !segment.curve {
                    return false;
                }
                self.points.drain(i..i + 2);
                self.points[i].kind = 'l';
                self.points[i].start = true;
                true
            }
            SegmentEdit::InsertPoint => {
                let click = self.to_points(pos, frame);
                if !segment.curve {
                    self.points.insert(
                        i,
                        at(Vec2::new(f64::from(click.x), f64::from(click.y)), 'l', true),
                    );
                    return true;
                }
                let c = cubic_at(&self.points, i);
                let t = nearest_t(&c, Vec2::new(f64::from(click.x), f64::from(click.y))).clamp(
                    1.0 / (CURVE_SAMPLES as f64),
                    1.0 - 1.0 / (CURVE_SAMPLES as f64),
                );
                let mix = |u: Vec2, v: Vec2| u + (v - u) * t;
                let q0 = mix(c[0], c[1]);
                let q1 = mix(c[1], c[2]);
                let q2 = mix(c[2], c[3]);
                let r0 = mix(q0, q1);
                let r1 = mix(q1, q2);
                let split = mix(r0, r1);
                self.points[i] = at(q0, 'b', true);
                self.points[i + 1] = at(r0, 'b', false);
                self.points[i + 2] = at(split, 'b', false);
                self.points.splice(
                    i + 3..i + 3,
                    [at(r1, 'b', true), at(q2, 'b', false), at(c[3], 'b', false)],
                );
                true
            }
            SegmentEdit::Delete => {
                let mut m = i;
                if segment.curve {
                    self.points.drain(i..i + 2);
                }
                self.points[m].kind = 'm';
                self.points[m].start = true;
                if self.points[m - 1].kind == 'm' {
                    self.points.remove(m - 1);
                    m -= 1;
                }
                if m + 1 == self.points.len() || self.points[m + 1].kind == 'm' {
                    self.points.remove(m);
                }
                true
            }
        }
    }
}

pub fn freehand_option(editor: &VectorEditor, enabled: bool) -> ToolOption {
    ToolOption {
        name: "freehand".to_owned(),
        kind: ToolOptionKind::Toggle,
        icon_role: "vector-freehand".to_owned(),
        tooltip_key: "Freehand".to_owned(),
        checked: enabled && editor.mode == VectorEditor::FREEHAND,
        enabled,
        group: "Points".to_owned(),
        ..ToolOption::default()
    }
}

pub fn freehand_values(editor: &VectorEditor) -> Vec<ToolValue> {
    if editor.mode != VectorEditor::FREEHAND {
        return Vec::new();
    }
    let mut out = vec![ToolValue {
        name: "smoothing".to_owned(),
        label: "Smoothing".to_owned(),
        text: legacy::getfloat(editor.smoothing as f32, ".0f"),
        editable: true,
        group: "Freehand".to_owned(),
        ..ToolValue::default()
    }];
    if let Some(curves) = editor.stroke_curves() {
        out.push(ToolValue {
            name: "strokePoints".to_owned(),
            label: "Points".to_owned(),
            text: legacy::getfloat((curves + 1) as f32, ".0f"),
            group: "Freehand".to_owned(),
            ..ToolValue::default()
        });
        out.push(ToolValue {
            name: "strokeCurves".to_owned(),
            label: "Curves".to_owned(),
            text: legacy::getfloat(curves as f32, ".0f"),
            group: "Freehand".to_owned(),
            ..ToolValue::default()
        });
    }
    out
}

pub fn smoothing_of(name: &str, text: &str) -> Option<i32> {
    if name != "smoothing" {
        return None;
    }
    let value = parse_value(text)?;
    Some(value.clamp(0.0, 100.0).round() as i32)
}

#[derive(Clone, Copy, Default)]
struct Vec2 {
    x: f64,
    y: f64,
}

impl Vec2 {
    const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y
    }

    fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    fn unit(self) -> Self {
        let l = self.length();
        if l > 0.0 {
            self * (1.0 / l)
        } else {
            Self::default()
        }
    }
}

impl std::ops::Add for Vec2 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl std::ops::Sub for Vec2 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl std::ops::Mul<f64> for Vec2 {
    type Output = Self;
    fn mul(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s)
    }
}

type Cubic = [Vec2; 4];

fn bezier(c: &Cubic, t: f64) -> Vec2 {
    let s = 1.0 - t;
    c[0] * (s * s * s) + c[1] * (3.0 * s * s * t) + c[2] * (3.0 * s * t * t) + c[3] * (t * t * t)
}

fn newton_root(c: &Cubic, p: Vec2, t: f64) -> f64 {
    let d1 = [
        (c[1] - c[0]) * 3.0,
        (c[2] - c[1]) * 3.0,
        (c[3] - c[2]) * 3.0,
    ];
    let d2 = [(d1[1] - d1[0]) * 2.0, (d1[2] - d1[1]) * 2.0];
    let s = 1.0 - t;
    let q = bezier(c, t) - p;
    let q1 = d1[0] * (s * s) + d1[1] * (2.0 * s * t) + d1[2] * (t * t);
    let q2 = d2[0] * s + d2[1] * t;
    let denominator = q1.dot(q1) + q.dot(q2);
    if denominator == 0.0 {
        t
    } else {
        t - q.dot(q1) / denominator
    }
}

struct Fitter<'a> {
    p: &'a [Vec2],
    squared_tolerance: f64,
    out: Vec<Cubic>,
}

impl<'a> Fitter<'a> {
    fn new(samples: &'a [Vec2], tolerance: f64) -> Self {
        Self {
            p: samples,
            squared_tolerance: tolerance * tolerance,
            out: Vec::new(),
        }
    }

    fn run(mut self) -> Vec<Cubic> {
        let last = self.p.len() - 1;
        let t1 = (self.p[1] - self.p[0]).unit();
        let t2 = (self.p[last - 1] - self.p[last]).unit();
        self.fit(0, last, t1, t2);
        self.out
    }

    fn straight(&self, first: usize, last: usize, t1: Vec2, t2: Vec2) -> Cubic {
        let third = (self.p[last] - self.p[first]).length() / 3.0;
        [
            self.p[first],
            self.p[first] + t1 * third,
            self.p[last] + t2 * third,
            self.p[last],
        ]
    }

    fn generate(&self, first: usize, last: usize, u: &[f64], t1: Vec2, t2: Vec2) -> Cubic {
        let (mut c00, mut c01, mut c11, mut x0, mut x1) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let (a, b) = (self.p[first], self.p[last]);
        for i in first..=last {
            let t = u[i - first];
            let s = 1.0 - t;
            let a1 = t1 * (3.0 * s * s * t);
            let a2 = t2 * (3.0 * s * t * t);
            c00 += a1.dot(a1);
            c01 += a1.dot(a2);
            c11 += a2.dot(a2);
            let rest =
                self.p[i] - (a * (s * s * s + 3.0 * s * s * t) + b * (3.0 * s * t * t + t * t * t));
            x0 += a1.dot(rest);
            x1 += a2.dot(rest);
        }
        let det = c00 * c11 - c01 * c01;
        let alpha1 = if det == 0.0 {
            0.0
        } else {
            (x0 * c11 - x1 * c01) / det
        };
        let alpha2 = if det == 0.0 {
            0.0
        } else {
            (c00 * x1 - c01 * x0) / det
        };
        let epsilon = 1e-6 * (b - a).length();
        if alpha1 < epsilon || alpha2 < epsilon {
            return self.straight(first, last, t1, t2);
        }
        [a, a + t1 * alpha1, b + t2 * alpha2, b]
    }

    fn chord_lengths(&self, first: usize, last: usize) -> Vec<f64> {
        let mut u = Vec::with_capacity(last - first + 1);
        u.push(0.0);
        for i in (first + 1)..=last {
            let prev = *u.last().unwrap();
            u.push(prev + (self.p[i] - self.p[i - 1]).length());
        }
        let total = *u.last().unwrap();
        if total > 0.0 {
            for v in &mut u {
                *v /= total;
            }
        } else {
            u.fill(0.0);
        }
        u
    }

    fn max_error(&self, first: usize, last: usize, c: &Cubic, u: &[f64]) -> (f64, usize) {
        let mut worst = 0.0;
        let mut split = (first + last) / 2;
        for i in (first + 1)..last {
            let d = bezier(c, u[i - first]) - self.p[i];
            let err = d.dot(d);
            if err >= worst {
                worst = err;
                split = i;
            }
        }
        (worst, split)
    }

    fn fit(&mut self, first: usize, last: usize, t1: Vec2, t2: Vec2) {
        if last - first == 1 {
            let s = self.straight(first, last, t1, t2);
            self.out.push(s);
            return;
        }
        let mut u = self.chord_lengths(first, last);
        let mut c = self.generate(first, last, &u, t1, t2);
        let (mut error, mut split) = self.max_error(first, last, &c, &u);
        if error <= self.squared_tolerance {
            self.out.push(c);
            return;
        }
        if error <= self.squared_tolerance * 16.0 {
            for _ in 0..4 {
                for i in first..=last {
                    u[i - first] = newton_root(&c, self.p[i], u[i - first]);
                }
                c = self.generate(first, last, &u, t1, t2);
                (error, split) = self.max_error(first, last, &c, &u);
                if error <= self.squared_tolerance {
                    self.out.push(c);
                    return;
                }
            }
        }
        let mut centre = (self.p[split - 1] - self.p[split + 1]).unit();
        if centre.length() == 0.0 {
            let diff = self.p[split + 1] - self.p[split];
            centre = Vec2::new(-diff.y, diff.x).unit();
        }
        self.fit(first, split, t1, centre);
        self.fit(split, last, centre * -1.0, t2);
    }
}

fn distance_to_line(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let l = ab.dot(ab);
    let t = if l > 0.0 {
        ((p - a).dot(ab) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + ab * t)).length()
}

fn vec_of(p: VectorPoint) -> Vec2 {
    Vec2::new(f64::from(p.x), f64::from(p.y))
}

fn cubic_at(points: &[VectorPoint], i: usize) -> Cubic {
    [
        vec_of(points[i - 1]),
        vec_of(points[i]),
        vec_of(points[i + 1]),
        vec_of(points[i + 2]),
    ]
}

const CURVE_SAMPLES: usize = 64;

fn nearest_t(c: &Cubic, p: Vec2) -> f64 {
    let mut best = 0.0;
    let mut best_distance = f64::INFINITY;
    for k in 0..=CURVE_SAMPLES {
        let t = (k as f64) / (CURVE_SAMPLES as f64);
        let d = bezier(c, t) - p;
        let dist2 = d.dot(d);
        if dist2 < best_distance {
            best_distance = dist2;
            best = t;
        }
    }
    best
}

pub fn freehand_tolerance(smoothing: i32) -> f64 {
    let s = f64::from(smoothing.clamp(0, 100));
    0.5 + s * s / 400.0
}

pub fn fit_stroke(stroke: &[PointF], tolerance: f64) -> Vec<[PointF; 4]> {
    let mut samples: Vec<Vec2> = Vec::new();
    for &p in stroke {
        let v = Vec2::new(f64::from(p.x), f64::from(p.y));
        if samples
            .last()
            .is_none_or(|prev| prev.x != v.x || prev.y != v.y)
        {
            samples.push(v);
        }
    }
    if samples.len() < 2 {
        return Vec::new();
    }
    let to_point = |v: Vec2| PointF::new(v.x as f32, v.y as f32);
    Fitter::new(&samples, tolerance.max(1e-3))
        .run()
        .into_iter()
        .map(|c| {
            [
                to_point(c[0]),
                to_point(c[1]),
                to_point(c[2]),
                to_point(c[3]),
            ]
        })
        .collect()
}
