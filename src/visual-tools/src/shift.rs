use hikari_cmath_sys::ExactMaths;
use std::cell::Cell;

use crate::format::formatted_2dp;
use crate::position_commands::{Geometry, ShiftParts, shifted_text};
use crate::script::{draw_circle, draw_cross, draw_rect, end_ms, start_ms};
use crate::tools::{
    Family, Key, NamedHandle, Overlay, OverlayLine, Pointer, PointerButton, PointerKind,
    ToolOption, ToolOptionKind, ToolValue, ValueEdit, VisualHost, VisualTool, family_info,
    nudge_direction, parse_value, translation_mode, unit_of,
};
use crate::transform::{
    CLIP_POINT_FORMAT, ClipPoint, Context, TagFind, TagPattern, atof, atoi, calc_move_pos,
    edits_translation, flatten_curve, getfloat, getfloat3, line_style, line_text,
    parse_drawing_tags, posn_scale, several_lines, to_double, vector_points,
};
use crate::view::{PointF, VideoView};

pub mod shift_kind {
    pub const POSITION: i32 = 1;
    pub const MOVE_START: i32 = 2;
    pub const MOVE_END: i32 = 4;
    pub const CLIP: i32 = 8;
    pub const DRAWING: i32 = 16;
    pub const ORIGIN: i32 = 32;
}

use shift_kind::*;

struct ItemInfo {
    name: &'static str,
    icon: &'static str,
    tooltip_key: &'static str,
}

static ITEMS: [ItemInfo; 6] = [
    ItemInfo {
        name: "positions",
        icon: "shift-position",
        tooltip_key: "visual-shift-positions",
    },
    ItemInfo {
        name: "moveStarts",
        icon: "shift-move-start",
        tooltip_key: "visual-shift-move-starts",
    },
    ItemInfo {
        name: "moveEnds",
        icon: "shift-move-end",
        tooltip_key: "visual-shift-move-ends",
    },
    ItemInfo {
        name: "clips",
        icon: "shift-clips",
        tooltip_key: "visual-shift-clips",
    },
    ItemInfo {
        name: "drawings",
        icon: "shift-drawings",
        tooltip_key: "visual-shift-drawings",
    },
    ItemInfo {
        name: "origins",
        icon: "shift-origins",
        tooltip_key: "visual-shift-origins",
    },
];

fn is_blank(c: char) -> bool {
    c == ' ' || ('\t'..='\r').contains(&c)
}

fn trim(text: &str) -> &str {
    text.trim_matches(is_blank)
}

fn strtok(text: &str, delimiter: char) -> Vec<&str> {
    text.split(delimiter).filter(|s| !s.is_empty()).collect()
}

fn is_num_char(b: u8) -> bool {
    b.is_ascii_digit() || b == b'.' || b == b'-'
}

fn match_vector_first_m(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'm' && bytes[i + 1] == b' ' {
            let s1 = i + 2;
            let l1 = bytes[s1..].iter().take_while(|&&b| is_num_char(b)).count();
            if l1 > 0 && s1 + l1 < bytes.len() && bytes[s1 + l1] == b' ' {
                let s2 = s1 + l1 + 1;
                let l2 = bytes[s2..].iter().take_while(|&&b| is_num_char(b)).count();
                if l2 > 0 {
                    return Some((&text[s1..s1 + l1], &text[s2..s2 + l2]));
                }
            }
        }
        i += 1;
    }
    None
}

fn match_rect_clip(text: &str) -> Option<[&str; 4]> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' {
            let mut cur = i + 1;
            let mut out = [""; 4];
            let mut ok = true;
            for (k, slot) in out.iter_mut().enumerate() {
                let len = bytes[cur..].iter().take_while(|&&b| is_num_char(b)).count();
                if len == 0 {
                    ok = false;
                    break;
                }
                *slot = &text[cur..cur + len];
                cur += len;
                if k < 3 {
                    let sep = bytes[cur..]
                        .iter()
                        .take_while(|&&b| b == b',' || b == b' ')
                        .count();
                    cur += sep;
                }
            }
            if ok {
                return Some(out);
            }
        }
        i += 1;
    }
    None
}

fn search_shift_pattern(kind: i32, text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &text[i..];
        let matched = match kind {
            POSITION => rest.strip_prefix("pos(").and_then(|after| {
                let len = after.bytes().take_while(|&b| b != b')').count();
                (len > 0).then_some((i + 4, len))
            }),
            ORIGIN => rest.strip_prefix("org(").and_then(|after| {
                let len = after.bytes().take_while(|&b| b != b')').count();
                (len > 0).then_some((i + 4, len))
            }),
            CLIP => {
                if let Some(after) = rest.strip_prefix("iclip(") {
                    let len = after.bytes().take_while(|&b| b != b')').count();
                    (len > 0).then_some((i + 6, len))
                } else if let Some(after) = rest.strip_prefix("clip(") {
                    let len = after.bytes().take_while(|&b| b != b')').count();
                    (len > 0).then_some((i + 5, len))
                } else {
                    None
                }
            }
            DRAWING => {
                if bytes[i] == b'p' {
                    let mut p = i + 1;
                    let digits = bytes[p..]
                        .iter()
                        .take_while(|&&b| b.is_ascii_digit() || b == b'-')
                        .count();
                    if digits > 0 {
                        p += digits;
                        while p < bytes.len() && bytes[p] != b'}' {
                            p += 1;
                        }
                        if p < bytes.len() && bytes[p] == b'}' {
                            p += 1;
                            if p < bytes.len() && bytes[p] == b' ' {
                                p += 1;
                            }
                            if p + 2 <= bytes.len() && &bytes[p..p + 2] == b"m " {
                                let g_start = p + 2;
                                let len =
                                    bytes[g_start..].iter().take_while(|&&b| b != b'{').count();
                                (len > 0).then_some((g_start, len))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            _ => rest.strip_prefix("move(").and_then(|after| {
                let len = after.bytes().take_while(|&b| b != b')').count();
                (len > 0).then_some((i + 5, len))
            }),
        };
        if matched.is_some() {
            return matched;
        }
        i += 1;
    }
    None
}

fn calc_drawing_size(alignment: i32, points: &[ClipPoint]) -> PointF {
    if alignment == 7 || points.is_empty() {
        return PointF::new(0.0, 0.0);
    }
    let mut minx = f32::MAX;
    let mut miny = f32::MAX;
    let mut maxx = -f32::MAX;
    let mut maxy = -f32::MAX;
    for p in points {
        if p.x < minx {
            minx = p.x;
        }
        if p.y < miny {
            miny = p.y;
        }
        if p.x > maxx {
            maxx = p.x;
        }
        if p.y > maxy {
            maxy = p.y;
        }
    }
    let sizes = PointF::new(maxx - minx, maxy - miny);
    let mut result = PointF::new(0.0, 0.0);
    if alignment % 3 == 2 {
        result.x = (f64::from(sizes.x) / 2.0) as f32;
    } else if alignment % 3 == 0 {
        result.x = sizes.x;
    }
    if alignment < 4 {
        result.y = sizes.y;
    } else if alignment < 7 {
        result.y = (f64::from(sizes.y) / 2.0) as f32;
    }
    result
}

fn rotate_drawing(point: &mut ClipPoint, sin_of_angle: f32, cos_of_angle: f32, orgpivot: PointF) {
    let x = point.x + orgpivot.x;
    let y = point.y + orgpivot.y;
    point.x = (x * cos_of_angle) - (y * sin_of_angle) - orgpivot.x;
    point.y = (x * sin_of_angle) + (y * cos_of_angle) - orgpivot.y;
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShiftElement {
    pub kind: i32,
    pub elem: PointF,
    pub points: Option<Vec<ClipPoint>>,
}

#[derive(Clone, Debug)]
pub struct PositionShifterTool {
    toggled: [bool; 6],
    shift_x: f64,
    shift_y: f64,
    coeff_w: f32,
    coeff_h: f32,
    zoom_move: PointF,
    zoom_scale: PointF,
    from: PointF,
    to: PointF,
    lastmove: PointF,
    firstmove: PointF,
    axis: i32,
    move_values: [f64; 7],
    start: i32,
    end: i32,
    find: TagFind,
    elems: Vec<ShiftElement>,
    num_elem: i32,
    dragging: bool,
    selected_tags: i32,
    diffs_x: f32,
    diffs_y: f32,
    before_move: PointF,
    // MUST KILL: the const overlay() moves a \move drawing's position to the video's time
    drawing_pos: Cell<PointF>,
    drawing_original_pos: PointF,
    drawing_scale: PointF,
    scale: PointF,
    vector_clip_scale: f32,
    vector_draw_scale: f32,
}

impl Default for PositionShifterTool {
    fn default() -> Self {
        Self {
            toggled: [true, false, false, false, false, false],
            shift_x: 0.0,
            shift_y: 0.0,
            coeff_w: 1.0,
            coeff_h: 1.0,
            zoom_move: PointF::new(0.0, 0.0),
            zoom_scale: PointF::new(1.0, 1.0),
            from: PointF::default(),
            to: PointF::default(),
            lastmove: PointF::default(),
            firstmove: PointF::default(),
            axis: 0,
            move_values: [0.0; 7],
            start: 0,
            end: 0,
            find: TagFind::default(),
            elems: Vec::new(),
            num_elem: -1,
            dragging: false,
            selected_tags: 1,
            diffs_x: 0.0,
            diffs_y: 0.0,
            before_move: PointF::default(),
            drawing_pos: Cell::new(PointF::new(0.0, 0.0)),
            drawing_original_pos: PointF::new(0.0, 0.0),
            drawing_scale: PointF::new(0.0, 0.0),
            scale: PointF::new(0.0, 0.0),
            vector_clip_scale: 1.0,
            vector_draw_scale: 1.0,
        }
    }
}

impl PositionShifterTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn toggled(&self) -> i32 {
        let mut result = 0;
        for (i, &on) in self.toggled.iter().enumerate() {
            if on {
                result |= 1 << i;
            }
        }
        result
    }

    pub fn set_toggled(&mut self, bits: i32, host: Option<&mut dyn VisualHost>) {
        for (i, slot) in self.toggled.iter_mut().enumerate() {
            *slot = (bits & (1 << i)) != 0;
        }
        if let Some(h) = host {
            let tv = self.toggled();
            self.change_tool(tv, h);
        }
    }

    pub fn elements(&self) -> &[ShiftElement] {
        &self.elems
    }

    pub const fn num_elem(&self) -> i32 {
        self.num_elem
    }

    pub const fn selected_tags(&self) -> i32 {
        self.selected_tags
    }

    pub const fn from(&self) -> PointF {
        self.from
    }

    pub fn drawing_pos(&self) -> PointF {
        self.drawing_pos.get()
    }

    pub const fn drawing_original_pos(&self) -> PointF {
        self.drawing_original_pos
    }

    pub const fn drawing_scale(&self) -> PointF {
        self.drawing_scale
    }

    pub const fn scale(&self) -> PointF {
        self.scale
    }

    pub const fn before_move(&self) -> PointF {
        self.before_move
    }

    pub const fn vector_clip_scale(&self) -> f32 {
        self.vector_clip_scale
    }

    pub const fn move_values(&self) -> &[f64; 7] {
        &self.move_values
    }

    fn take_view(&mut self, view: &VideoView) {
        self.coeff_w = view.coeff_w();
        self.coeff_h = view.coeff_h();
        self.zoom_move = view.zoom_move();
        self.zoom_scale = view.zoom_scale();
    }

    fn in_x(&self, x: f32) -> f32 {
        ((x / self.coeff_w) - self.zoom_move.x) * self.zoom_scale.x
    }

    fn in_y(&self, y: f32) -> f32 {
        ((y / self.coeff_h) - self.zoom_move.y) * self.zoom_scale.y
    }

    fn change_tool(&mut self, tool: i32, host: &mut dyn VisualHost) {
        if self.selected_tags == tool {
            return;
        }
        self.selected_tags = tool;
        if ((tool & POSITION) != 0 || (tool & MOVE_START) != 0 || (tool & MOVE_END) != 0)
            && (tool & DRAWING) != 0
        {
            self.selected_tags ^= DRAWING;
        }
        host.tool_changed();
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost) {
        let ctx = Context::from_host(host, true);
        let Some(ref active) = ctx.active else {
            return;
        };
        let editor = ctx.editor_text.clone();
        let mut alignment = 1;
        let mut drawing_pos = posn_scale(
            &ctx,
            &mut self.find,
            true,
            Some(&mut self.scale),
            Some(&mut alignment),
            Some(&mut self.move_values),
        );
        if self.move_values[6] > 3.0 {
            drawing_pos = calc_move_pos(&ctx, &mut self.move_values, self.start, self.end);
        }
        self.drawing_pos.set(drawing_pos);
        self.from = PointF::new(self.in_x(drawing_pos.x), self.in_y(drawing_pos.y));
        self.to = self.from;
        self.elems.clear();
        self.vector_clip_scale = 1.0;

        let mut orx = f64::from(drawing_pos.x);
        let mut ory = f64::from(drawing_pos.y);
        if self.find.find_tag(TagPattern::OrgOpen, &editor, 0)
            && let Some((ox, oy)) = self.find.get_two_value_double()
        {
            orx = ox;
            ory = oy;
            self.elems.push(ShiftElement {
                kind: ORIGIN,
                elem: PointF::new(self.in_x(orx as f32), self.in_y(ory as f32)),
                points: None,
            });
        }

        if self.find.find_tag(TagPattern::ClipOpen, &editor, 1) {
            let finding = self.find.result().finding.clone();
            let mut elem = ShiftElement {
                kind: CLIP,
                elem: PointF::default(),
                points: None,
            };
            self.drawing_original_pos = PointF::new(0.0, 0.0);
            let repl = finding.bytes().filter(|&b| b == b',').count();
            if let Some((gx, gy)) = match_vector_first_m(&finding) {
                elem.elem = PointF::new(self.in_x(atoi(gx) as f32), self.in_y(atoi(gy) as f32));
                if repl > 0 {
                    let vscalestr = finding.split(',').next().unwrap_or("");
                    let after_open = vscalestr.split_once('(').map_or("", |(_, r)| r);
                    let vscale = atoi(after_open);
                    if vscale > 1 {
                        self.vector_clip_scale = 2.0_f64.powi(vscale - 1) as f32;
                    }
                }
                let mut points = vector_points(&finding);
                if !points.is_empty() {
                    for p in &mut points {
                        p.x = (((p.x / self.coeff_w) * self.zoom_scale.x) / self.vector_clip_scale)
                            - (self.zoom_move.x * self.zoom_scale.x);
                        p.y = (((p.y / self.coeff_h) * self.zoom_scale.y) / self.vector_clip_scale)
                            - (self.zoom_move.y * self.zoom_scale.y);
                    }
                    elem.points = Some(points);
                }
            } else if repl >= 3
                && let Some([g1, g2, g3, g4]) = match_rect_clip(&finding)
            {
                let pt1 = atof(g1) as f32;
                let pt2 = atof(g2) as f32;
                let mut pt3 = atof(g3) as f32;
                let mut pt4 = atof(g4) as f32;
                elem.elem = PointF::new(self.in_x(pt1), self.in_y(pt2));
                pt3 = self.in_x(pt3);
                pt4 = self.in_y(pt4);
                elem.points = Some(vec![
                    ClipPoint {
                        x: elem.elem.x,
                        y: elem.elem.y,
                        kind: "m",
                        start: true,
                    },
                    ClipPoint {
                        x: pt3,
                        y: elem.elem.y,
                        kind: "l",
                        start: true,
                    },
                    ClipPoint {
                        x: pt3,
                        y: pt4,
                        kind: "l",
                        start: true,
                    },
                    ClipPoint {
                        x: elem.elem.x,
                        y: pt4,
                        kind: "l",
                        start: true,
                    },
                ]);
            }
            self.elems.push(elem);
            drawing_pos = PointF::new(0.0, 0.0);
            self.drawing_pos.set(drawing_pos);
        }

        if self.find.find_tag(TagPattern::DigitsTag("p"), &editor, 1) {
            let mut res = String::new();
            let tags = parse_drawing_tags(&line_text(active), &["p"], false);
            if tags.len() >= 2 {
                // MUST KILL: skips the first parsed tag
                for tag in tags.iter().skip(1) {
                    if tag.name == "p" {
                        let vscale = atoi(&tag.value);
                        if vscale > 1 {
                            self.vector_draw_scale = 2.0_f64.powi(vscale - 1) as f32;
                        }
                    }
                    if tag.name == "pvector" {
                        res = tag.value.clone();
                        break;
                    }
                }
            }
            if let Some((gx, gy)) = match_vector_first_m(&res) {
                let mut elem = ShiftElement {
                    kind: DRAWING,
                    elem: PointF::default(),
                    points: None,
                };
                let mut points = vector_points(&res);
                let first_point_x = atof(gx) as f32;
                let first_point_y = atof(gy) as f32;
                self.drawing_scale =
                    PointF::new(self.coeff_w / self.scale.x, self.coeff_h / self.scale.y);
                drawing_pos.x /= self.scale.x;
                drawing_pos.y /= self.scale.y;
                if !points.is_empty() {
                    self.drawing_original_pos = PointF::new(0.0, 0.0);
                    let frz = if self.find.find_tag(TagPattern::FrzOpt, &editor, 0) {
                        self.find.get_double().unwrap_or(0.0) as f32
                    } else {
                        let angle_bytes = line_style(&ctx, &active.style).angle;
                        to_double(&String::from_utf8_lossy(&angle_bytes)).unwrap_or(0.0) as f32
                    };
                    let offsetxy = calc_drawing_size(alignment, &points);
                    let rad = 0.017453292_f32;
                    let orgpivot = PointF::new(
                        ((orx as f32 / self.scale.x) - drawing_pos.x).abs(),
                        ((ory as f32 / self.scale.y) - drawing_pos.y).abs(),
                    );
                    let s = (-frz * rad).exact_sin();
                    let c = (-frz * rad).exact_cos();
                    for p in &mut points {
                        p.x -= offsetxy.x;
                        p.y -= offsetxy.y;
                        if frz != 0.0 {
                            rotate_drawing(p, s, c, orgpivot);
                        }
                        p.x = (((p.x / self.drawing_scale.x) - self.zoom_move.x)
                            * self.zoom_scale.x)
                            / self.vector_clip_scale;
                        p.y = (((p.y / self.drawing_scale.y) - self.zoom_move.y)
                            * self.zoom_scale.y)
                            / self.vector_clip_scale;
                    }
                }
                if !points.is_empty() {
                    elem.points = Some(points);
                }
                elem.elem = PointF::new(
                    (((first_point_x + drawing_pos.x) / self.drawing_scale.x) - self.zoom_move.x)
                        * self.zoom_scale.x,
                    (((first_point_y + drawing_pos.y) / self.drawing_scale.y) - self.zoom_move.y)
                        * self.zoom_scale.y,
                );
                self.elems.push(elem);
                drawing_pos.x = (drawing_pos.x / self.drawing_scale.x) * self.zoom_scale.x;
                drawing_pos.y = (drawing_pos.y / self.drawing_scale.y) * self.zoom_scale.y;
                self.drawing_pos.set(drawing_pos);
            }
        }

        if self.move_values[6] == 2.0 {
            self.elems.push(ShiftElement {
                kind: POSITION,
                elem: PointF::new(
                    self.in_x(self.move_values[0] as f32),
                    self.in_y(self.move_values[1] as f32),
                ),
                points: None,
            });
        }
        if self.move_values[6] >= 4.0 {
            self.elems.push(ShiftElement {
                kind: MOVE_START,
                elem: PointF::new(
                    self.in_x(self.move_values[0] as f32),
                    self.in_y(self.move_values[1] as f32),
                ),
                points: None,
            });
            self.elems.push(ShiftElement {
                kind: MOVE_END,
                elem: PointF::new(
                    self.in_x(self.move_values[2] as f32),
                    self.in_y(self.move_values[3] as f32),
                ),
                points: None,
            });
        }
    }

    fn begin_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return true;
        }
        let targets: Vec<_> = {
            let shown = host.shown_lines();
            host.batch_targets()
                .into_iter()
                .filter(|&id| shown.as_ref().is_none_or(|f| f(id)))
                .collect()
        };
        if targets.is_empty() {
            return false;
        }
        host.begin_gesture(
            targets,
            family_info(Family::PositionShifter).history.to_owned(),
        )
        .is_ok()
    }

    fn shift_by(&mut self, dx: f64, dy: f64, host: &mut dyn VisualHost) -> bool {
        if (dx == 0.0 && dy == 0.0) || host.gesture().is_some() || !self.begin_edit(host) {
            return false;
        }
        let staged: Vec<_> = {
            let ctx = Context::from_host(host, true);
            let tl_mode = host.session().is_some_and(translation_mode);
            let parts = ShiftParts {
                position: (self.selected_tags & POSITION) != 0,
                move_start: (self.selected_tags & MOVE_START) != 0,
                move_end: (self.selected_tags & MOVE_END) != 0,
                clip: (self.selected_tags & CLIP) != 0,
                drawing: (self.selected_tags & DRAWING) != 0,
                origin: (self.selected_tags & ORIGIN) != 0,
            };
            let style_fn = |line: &hikari_subtitle::Line| line_style(&ctx, &line.style);
            let no_size = |_: &hikari_subtitle::Line| None;
            let geometry = Geometry {
                width: ctx.width,
                height: ctx.height,
                style: &style_fn,
                size: &no_size,
            };
            let Some(g) = host.gesture() else {
                return false;
            };
            g.targets()
                .iter()
                .filter_map(|&id| {
                    let before = g.before(id)?;
                    let mut edited = before.clone();
                    let translation = tl_mode && !before.translation().is_empty();
                    edited.text = if translation {
                        before.translation().to_vec()
                    } else {
                        before.text.clone()
                    };
                    edited.clear_translation();
                    let out = shifted_text(&edited, dx, dy, &geometry, parts);
                    Some((id, out, edits_translation(before)))
                })
                .collect()
        };
        if let Some(g) = host.gesture_mut() {
            for (id, bytes, is_tl) in staged {
                g.stage(id, bytes, is_tl);
            }
            if !g.changes_any_line() {
                host.cancel_gesture();
                return false;
            }
        }
        host.commit_gesture().is_ok()
    }

    // MUST KILL: `all` means commit, not every Line
    fn change_in_lines(&mut self, all: bool, host: &mut dyn VisualHost) {
        if host.gesture().is_none()
            || self.num_elem < 0
            || (self.num_elem as usize) >= self.elems.len()
        {
            return;
        }
        let cur_elem = self.elems[self.num_elem as usize].elem;
        self.drawing_original_pos = PointF::new(
            cur_elem.x - self.before_move.x,
            cur_elem.y - self.before_move.y,
        );
        let tl_mode = host.session().is_some_and(translation_mode);
        let items: Vec<_> = {
            let Some(g) = host.gesture() else {
                return;
            };
            g.targets()
                .iter()
                .filter_map(|&id| g.before(id).map(|b| (id, b.clone())))
                .collect()
        };
        let mut staged = Vec::with_capacity(items.len());
        for (id, line) in items {
            let istexttl = tl_mode && !line.translation().is_empty();
            let mut txt = String::from_utf8_lossy(if istexttl {
                line.translation()
            } else {
                &line.text
            })
            .into_owned();
            for k in 0..6 {
                let kind = self.selected_tags & (1 << k);
                if kind == 0 {
                    continue;
                }
                let vector = kind == CLIP || kind == DRAWING;
                let newcoeff_w = if kind == DRAWING {
                    self.coeff_w / self.scale.x
                } else {
                    self.coeff_w
                };
                let newcoeff_h = if kind == DRAWING {
                    self.coeff_h / self.scale.y
                } else {
                    self.coeff_h
                };
                let mut delimiter = if vector { ' ' } else { ',' };
                let mut text_position = 0usize;
                while text_position <= txt.len()
                    && let Some((start_match, len_match)) =
                        search_shift_pattern(kind, &txt[text_position..])
                {
                    let mut moving = self.drawing_original_pos;
                    let mut visual = String::new();
                    let abs_start = text_position + start_match;
                    let mut tmp = txt[abs_start..abs_start + len_match].to_owned();
                    if kind == CLIP {
                        let replacements = tmp.bytes().filter(|&b| b == b',').count();
                        if replacements == 1 {
                            let (clip_scale, rest) = tmp.split_once(',').unwrap();
                            visual.push_str(clip_scale);
                            visual.push(',');
                            let cscale = atoi(clip_scale);
                            let vector_scale = 2.0_f64.powi(cscale - 1) as f32;
                            moving = PointF::new(
                                self.drawing_original_pos.x * vector_scale,
                                self.drawing_original_pos.y * vector_scale,
                            );
                            tmp = rest.to_owned();
                        } else if replacements > 1 {
                            delimiter = ',';
                        }
                    }
                    let mut count = 0i32;
                    for raw in strtok(&tmp, delimiter) {
                        let token = trim(raw);
                        if let Some(mut val) = to_double(token) {
                            if count % 2 == 0 {
                                val += f64::from((moving.x / self.zoom_scale.x) * newcoeff_w);
                            } else {
                                val += f64::from((moving.y / self.zoom_scale.y) * newcoeff_h);
                            }
                            if kind == MOVE_START && count > 1 {
                                visual.push_str(token);
                                visual.push(delimiter);
                                continue;
                            } else if kind == MOVE_END && count != 2 && count != 3 {
                                visual.push_str(token);
                                visual.push(delimiter);
                                count += 1;
                                continue;
                            }
                            if vector {
                                let fmt = if kind == CLIP && delimiter == ',' {
                                    "6.0f"
                                } else {
                                    CLIP_POINT_FORMAT
                                };
                                visual.push_str(&getfloat(val as f32, fmt));
                            } else {
                                visual.push_str(&getfloat3(val as f32));
                            }
                            visual.push(delimiter);
                            count += 1;
                        } else {
                            visual.push_str(token);
                            visual.push(delimiter);
                            if !vector {
                                count += 1;
                            }
                        }
                    }
                    if !visual.is_empty() {
                        visual.pop();
                    }
                    txt.replace_range(abs_start..abs_start + len_match, &visual);
                    let mut next_pos = (text_position + start_match + len_match).min(txt.len());
                    while next_pos < txt.len() && !txt.is_char_boundary(next_pos) {
                        next_pos += 1;
                    }
                    text_position = next_pos;
                }
            }
            staged.push((id, txt.into_bytes(), edits_translation(&line)));
        }
        if let Some(g) = host.gesture_mut() {
            for (id, bytes, is_tl) in staged {
                g.stage(id, bytes, is_tl);
            }
        }
        if all {
            if !host
                .gesture()
                .is_some_and(crate::tools::Gesture::changes_any_line)
            {
                host.cancel_gesture();
                return;
            }
            let _ = host.commit_gesture();
        }
    }

    fn vector_point(&self, point: &ClipPoint, drawing_pos: PointF) -> PointF {
        PointF::new(
            point.x + drawing_pos.x + self.drawing_original_pos.x,
            point.y + drawing_pos.y + self.drawing_original_pos.y,
        )
    }

    fn draw_shape(&self, out: &mut Overlay, shape: &[ClipPoint], drawing_pos: PointF, name: i32) {
        let mut points = shape.to_vec();
        let size = points.len();
        if size == 0 {
            return;
        }
        if points[0].kind != "m" {
            points[0].kind = "m";
        }
        let mut line = |a: PointF, b: PointF, colour: u32| {
            out.lines.push(OverlayLine {
                from: a,
                to: b,
                width: 2.0,
                argb: colour,
            });
            out.named.push(NamedHandle {
                path: vec![a, b],
                reach: 4.0 * out.unit,
                name,
                closed: false,
                filled: false,
            });
        };
        let curve = |pts: &[ClipPoint],
                     pos: isize,
                     bspline: bool,
                     n_bspline_points: isize,
                     mut current_point: isize| {
            let mut control = [PointF::default(); 4];
            for slot in &mut control {
                if current_point > n_bspline_points - 1 {
                    current_point = 0;
                }
                *slot = self.vector_point(&pts[(pos + current_point) as usize], drawing_pos);
                current_point += 1;
            }
            flatten_curve(&control, bspline)
        };
        let mut g = if size < 2 { 0 } else { 1 };
        let mut last_m = 0usize;
        while g < size {
            if points[g].kind == "l" {
                let mut diff = 1usize;
                if points[g - 1].kind == "s" {
                    let mut j = g as isize - 2;
                    while j >= 0 && points[j as usize].kind == "s" {
                        j -= 1;
                    }
                    diff = ((g as isize - j) - 2) as usize;
                }
                line(
                    self.vector_point(&points[g - diff], drawing_pos),
                    self.vector_point(&points[g], drawing_pos),
                    0xFFBB0000,
                );
                g += 1;
            } else if points[g].kind == "b" || points[g].kind == "s" {
                let i = g as isize;
                let bspline = points[g].kind == "s";
                let mut v4 = Vec::new();
                let mut pts = 3usize;
                if bspline {
                    let acpos = i - 1;
                    let mut bssize = 1isize;
                    let mut spos = i + 1;
                    while spos < size as isize {
                        if points[spos as usize].start {
                            break;
                        }
                        bssize += 1;
                        spos += 1;
                    }
                    pts = bssize as usize;
                    bssize += 1;
                    for k in 0..bssize {
                        v4.extend(curve(&points, acpos, true, bssize, k));
                    }
                    let mut v2 = Vec::with_capacity(pts + 2);
                    for j in 0..bssize {
                        v2.push(self.vector_point(&points[(i - 1 + j) as usize], drawing_pos));
                    }
                    v2.push(self.vector_point(&points[(i - 1) as usize], drawing_pos));
                    for seg in v2.windows(2) {
                        line(seg[0], seg[1], 0xFFAA33AA);
                    }
                    let iplus1 = if i + bssize - 2 < size as isize - 1 {
                        (i + 1) as usize
                    } else {
                        0
                    };
                    if i - 1 != 0 || iplus1 != 0 {
                        let p0 = self.vector_point(&points[(i - 1) as usize], drawing_pos);
                        let p1 = v4[0];
                        let p2 = self.vector_point(&points[iplus1], drawing_pos);
                        line(p0, p1, 0xFFBB0000);
                        line(p1, p2, 0xFFBB0000);
                    }
                } else {
                    let tmp = points[g - 1].clone();
                    if tmp.kind == "s" {
                        let mut j = i - 2;
                        while j >= 0 && points[j as usize].kind == "s" {
                            j -= 1;
                        }
                        let diff = (i - j) - 2;
                        points[g - 1] = points[(i - diff) as usize].clone();
                    }
                    v4 = curve(&points, i - 1, false, 4, 0);
                    points[g - 1] = tmp;
                }
                for seg in v4.windows(2) {
                    line(seg[0], seg[1], 0xFFBB0000);
                }
                g += pts;
            } else if points[g].kind != "m" {
                g += 1;
            }
            if g >= size || points[g].kind == "m" {
                if g > 1 {
                    line(
                        self.vector_point(&points[g - 1], drawing_pos),
                        self.vector_point(&points[last_m], drawing_pos),
                        0xFFBB0000,
                    );
                }
                last_m = g;
                g += 1;
            }
        }
    }
}

impl VisualTool for PositionShifterTool {
    fn family(&self) -> Family {
        Family::PositionShifter
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        let keep = self.toggled;
        *self = Self::default();
        self.toggled = keep;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        let (has_video, width, height) = {
            let ctx = Context::from_host(host, false);
            if let Some(ref active) = ctx.active {
                self.start = start_ms(active);
                self.end = end_ms(active);
            }
            (host.view().has_video(), ctx.width, ctx.height)
        };
        let view = host.view().clone();
        self.take_view(&view);
        if !has_video || width <= 0 || height <= 0 {
            self.coeff_w = 1.0;
            self.coeff_h = 1.0;
            host.tool_changed();
            return;
        }
        self.find
            .set_several_lines(several_lines(&host.batch_targets(), host.active_line()));
        let (sel_from, sel_to) = host.editor_selection();
        self.find.set_selection(sel_from as isize, sel_to as isize);
        if self.dragging {
            self.num_elem = -1;
        }
        self.dragging = false;
        let tv = self.toggled();
        self.change_tool(tv, host);
        self.set_cur_visual(host);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        let view = host.view().clone();
        self.take_view(&view);
        let press = event.kind == PointerKind::Press;
        let click = press && event.button == PointerButton::Left;
        let right_down = press && event.button == PointerButton::Right;
        let holding = matches!(event.kind, PointerKind::Press | PointerKind::Move)
            && (event.left_down || event.right_down || click || right_down);
        let x = event.x;
        let y = event.y;

        if event.kind == PointerKind::Release {
            self.dragging = false;
            self.drawing_original_pos = PointF::new(0.0, 0.0);
            if self.num_elem >= 0 {
                if self.begin_edit(host) {
                    self.change_in_lines(true, host);
                }
            } else if host.gesture().is_some() {
                host.cancel_gesture();
            }
            self.num_elem = -1;
        }

        if click {
            let grab = 8.0 * unit_of(host);
            let count = self.elems.len();
            for i in 0..count {
                if (self.selected_tags & self.elems[i].kind) == 0 {
                    continue;
                }
                if ((self.elems[i].elem.x - x as f32).abs() < grab
                    && (self.elems[i].elem.y - y as f32).abs() < grab)
                    || i == count - 1
                {
                    self.num_elem = i as i32;
                    self.before_move = self.elems[i].elem;
                    self.lastmove = self.elems[i].elem;
                    self.diffs_x = self.elems[i].elem.x - x as f32;
                    self.diffs_y = self.elems[i].elem.y - y as f32;
                }
            }
            self.firstmove = PointF::new(x as f32, y as f32);
            self.axis = 0;
            self.dragging = self.num_elem >= 0;
            if self.num_elem >= 0 {
                let _ = self.begin_edit(host);
            }
        } else if right_down {
            for i in 0..self.elems.len() {
                if (self.selected_tags & self.elems[i].kind) == 0 {
                    continue;
                }
                self.num_elem = i as i32;
                self.before_move = self.elems[i].elem;
                self.lastmove = self.elems[i].elem;
                self.diffs_x = self.elems[i].elem.x - x as f32;
                self.diffs_y = self.elems[i].elem.y - y as f32;
                break;
            }
            self.firstmove = PointF::new(x as f32, y as f32);
            self.axis = 0;
            self.dragging = self.num_elem >= 0;
            if self.num_elem >= 0 {
                let _ = self.begin_edit(host);
            }
        } else if holding && self.num_elem >= 0 {
            let held_idx = self.num_elem as usize;
            if event.shift {
                let diffx = (self.firstmove.x as i32 - x).abs();
                let diffy = (self.firstmove.y as i32 - y).abs();
                if diffx != diffy {
                    self.axis = if diffx > diffy { 1 } else { 2 };
                }
                self.lastmove = self.elems[held_idx].elem;
                if self.axis == 1 {
                    self.elems[held_idx].elem.x = x as f32 + self.diffs_x;
                    self.elems[held_idx].elem.y = self.before_move.y;
                } else if self.axis == 2 {
                    self.elems[held_idx].elem.y = y as f32 + self.diffs_y;
                    self.elems[held_idx].elem.x = self.before_move.x;
                }
                let moving = PointF::new(
                    self.elems[held_idx].elem.x - self.lastmove.x,
                    self.elems[held_idx].elem.y - self.lastmove.y,
                );
                for j in 0..self.elems.len() {
                    if j == held_idx || (self.selected_tags & self.elems[j].kind) == 0 {
                        continue;
                    }
                    if self.axis == 1 {
                        self.elems[j].elem.x += moving.x;
                    } else if self.axis == 2 {
                        self.elems[j].elem.y += moving.y;
                    }
                }
            } else {
                self.lastmove = self.elems[held_idx].elem;
                self.elems[held_idx].elem.x = x as f32 + self.diffs_x;
                self.elems[held_idx].elem.y = y as f32 + self.diffs_y;
                let moving = PointF::new(
                    self.elems[held_idx].elem.x - self.lastmove.x,
                    self.elems[held_idx].elem.y - self.lastmove.y,
                );
                for j in 0..self.elems.len() {
                    if j == held_idx || (self.selected_tags & self.elems[j].kind) == 0 {
                        continue;
                    }
                    self.elems[j].elem.x += moving.x;
                    self.elems[j].elem.y += moving.y;
                }
            }
            self.change_in_lines(false, host);
        }
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        nudge_direction(event, false).is_some()
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        if event.release {
            return false;
        }
        let Some(direction) = nudge_direction(event, false) else {
            return false;
        };
        let view = host.view().clone();
        self.take_view(&view);
        let mut direction_x = direction.x;
        let mut direction_y = direction.y;
        if event.shift {
            direction_x /= 10.0;
            direction_y /= 10.0;
        }
        direction_x /= self.coeff_w;
        direction_y /= self.coeff_h;
        self.num_elem = -1;
        for j in 0..self.elems.len() {
            if (self.selected_tags & self.elems[j].kind) == 0 {
                continue;
            }
            if self.num_elem == -1 {
                self.num_elem = j as i32;
                self.before_move = self.elems[j].elem;
            }
            self.elems[j].elem.x += direction_x;
            self.elems[j].elem.y += direction_y;
        }
        if self.num_elem != -1 && self.begin_edit(host) {
            self.change_in_lines(true, host);
        }
        host.tool_changed();
        true
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        ITEMS
            .iter()
            .enumerate()
            .map(|(i, item)| ToolOption {
                name: item.name.to_owned(),
                kind: ToolOptionKind::Toggle,
                icon_role: item.icon.to_owned(),
                tooltip_key: item.tooltip_key.to_owned(),
                checked: self.toggled[i],
                group: "Move".to_owned(),
                ..ToolOption::default()
            })
            .collect()
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        for (i, item) in ITEMS.iter().enumerate() {
            if name != item.name {
                continue;
            }
            if self.toggled[i] == (value != 0) {
                return false;
            }
            self.toggled[i] = !self.toggled[i];
            let tv = self.toggled();
            self.change_tool(tv, host);
            return true;
        }
        false
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        [
            ("shiftX", "X", self.shift_x, "shift-by-x"),
            ("shiftY", "Y", self.shift_y, "shift-by-y"),
        ]
        .into_iter()
        .map(|(name, label, value, icon)| ToolValue {
            name: name.to_owned(),
            label: label.to_owned(),
            text: formatted_2dp(value),
            editable: true,
            group: "Shift".to_owned(),
            icon_role: icon.to_owned(),
            ..ToolValue::default()
        })
        .collect()
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        edit: ValueEdit,
    ) -> bool {
        if (name != "shiftX" && name != "shiftY") || edit != ValueEdit::Commit {
            return false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        if name == "shiftX" {
            self.shift_x = value;
        } else {
            self.shift_y = value;
        }
        host.tool_changed();
        self.shift_by(self.shift_x, self.shift_y, host)
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let mut drawing_pos = self.drawing_pos.get();
        for e in &self.elems {
            let kind = e.kind;
            if (self.selected_tags & kind) == 0 {
                continue;
            }
            if kind == POSITION || kind == MOVE_START {
                draw_rect(&mut out, e.elem, false, 5.0);
                out.named.push(NamedHandle {
                    path: vec![e.elem],
                    reach: 7.0 * out.unit,
                    name: 0,
                    closed: false,
                    filled: false,
                });
            } else if kind == MOVE_END {
                draw_circle(&mut out, e.elem, false, 6.0);
                out.named.push(NamedHandle {
                    path: vec![e.elem],
                    reach: 8.0 * out.unit,
                    name: 1,
                    closed: false,
                    filled: false,
                });
            } else if kind == ORIGIN {
                draw_cross(&mut out, e.elem, 0xFF8800FF);
                out.named.push(NamedHandle {
                    path: vec![e.elem],
                    reach: 8.0 * out.unit,
                    name: 2,
                    closed: false,
                    filled: false,
                });
            } else {
                let name = if kind == CLIP { 3 } else { 4 };
                if let Some(ref pts) = e.points
                    && !pts.is_empty()
                {
                    if kind == DRAWING && self.move_values[6] > 2.0 {
                        let mut table = self.move_values;
                        let ctx = Context::from_host(host, false);
                        let move_pos = calc_move_pos(&ctx, &mut table, self.start, self.end);
                        drawing_pos.x = (move_pos.x / self.drawing_scale.x) * self.zoom_scale.x;
                        drawing_pos.y = (move_pos.y / self.drawing_scale.y) * self.zoom_scale.y;
                        self.drawing_pos.set(drawing_pos);
                    }
                    self.draw_shape(&mut out, pts, drawing_pos, name);
                }
                draw_cross(
                    &mut out,
                    e.elem,
                    if kind == CLIP { 0xFF0000FF } else { 0xFFFF00FF },
                );
                out.named.push(NamedHandle {
                    path: vec![e.elem],
                    reach: 8.0 * out.unit,
                    name,
                    closed: false,
                    filled: false,
                });
            }
        }
        out
    }
}
