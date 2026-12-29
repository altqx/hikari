use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_subtitle::{Line, LineId};

use crate::format::{atoi_str, float_text, time_text};
use crate::script::{
    ScriptState, calc_move_position, change_text, draw_arrow, draw_circle, draw_cross,
    draw_helper_line, draw_rect, edits_translation, end_ms, find_first_pos_or_move_tag,
    line_position, line_text, move_interval, move_times, posn_scale, replace_tag, script_line,
    start_ms, text_size, zeroit,
};
use crate::tools::{
    Family, Gesture, Key, LineWarning, NamedHandle, Overlay, OverlayLine, Pointer, PointerButton,
    PointerKind, PointerShape, ToolNotice, ToolOption, ToolOptionKind, ToolValue, ValueEdit,
    VisualHost, VisualTool, edge_pointer_shape, family_info, is_arrow_key, nudge_direction,
    parse_value, unit_of,
};
use crate::view::PointF;

const LEFT: i32 = 1;
const RIGHT: i32 = 2;
const TOP: i32 = 4;
const BOTTOM: i32 = 8;
const INSIDE: i32 = 16;
const OUTSIDE: i32 = 32;

const TWO_POINTS_ICON: &str = "two-points";
const FRAME_TO_SCALE_ICON: &str = "frame-to-scale";
const SCALE_X_ICON: &str = "scale-x";
const SCALE_Y_ICON: &str = "scale-y";

static POSITION_ALIGNMENT_KEYS: [&str; 21] = [
    "position-align-bottom-left",
    "position-align-bottom-centre",
    "position-align-bottom-right",
    "position-align-middle-left",
    "position-align-centre",
    "position-align-middle-right",
    "position-align-top-left",
    "position-align-top-centre",
    "position-align-top-right",
    "position-align-left-below",
    "position-align-centre-below",
    "position-align-right-below",
    "position-align-left-above",
    "position-align-centre-above",
    "position-align-right-above",
    "position-align-before-top",
    "position-align-before-centre",
    "position-align-before-bottom",
    "position-align-after-top",
    "position-align-after-centre",
    "position-align-after-bottom",
];

pub fn position_alignment_keys() -> &'static [&'static str; 21] {
    &POSITION_ALIGNMENT_KEYS
}

fn sub(a: PointF, b: PointF) -> PointF {
    PointF::new(a.x - b.x, a.y - b.y)
}

fn is_in_pos(x: i32, y: i32, x2: i32, y2: i32, diff: f32) -> bool {
    ((x - x2).abs() as f32) < diff && ((y - y2).abs() as f32) < diff
}

fn staged_record(
    document: Option<&SubtitleDocument>,
    gesture: &Gesture,
    id: LineId,
) -> Option<Line> {
    let mut rec = gesture.before(id)?.clone();
    let tl = edits_translation(document, &rec);
    if let Some(staged) = gesture.staged(id, tl) {
        if tl {
            rec.set_translation(staged.to_vec());
        } else {
            rec.text = staged.to_vec();
        }
    }
    Some(rec)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PositionData {
    pub line: LineId,
    pub pos: PointF,
    pub lastpos: PointF,
    pub text_start: usize,
    pub text_length: usize,
    pub put_in_bracket: bool,
    pub mov: Option<[f64; 4]>,
}

#[derive(Clone, Debug)]
pub struct PositionTool {
    data: Vec<PositionData>,
    helper_x: i32,
    helper_y: i32,
    has_helper_line: bool,
    moving_helper_line: bool,
    firstmove: PointF,
    axis: u8,
    rectangle: [PointF; 2],
    text_size: PointF,
    border: [PointF; 2],
    extlead: PointF,
    drawing_position: PointF,
    diffs: PointF,
    cur_line_position: PointF,
    has_rectangle: bool,
    has_x: bool,
    has_y: bool,
    rectangle_visible: bool,
    grabbed: i32,
    alignment: u8,
    cur_line_alignment: u8,
    move_values: [f64; 7],
    toggled: [bool; 3],
    an: i32,
    in_gesture: bool,
    cancelled: bool,
    key_nudge: bool,
    data_from_staged: bool,
    value_edit: bool,
    dummy_commit: bool,
    skip_reset: bool,
    committed_revision: u64,
}

impl Default for PositionTool {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            helper_x: 0,
            helper_y: 0,
            has_helper_line: false,
            moving_helper_line: false,
            firstmove: PointF::default(),
            axis: 0,
            rectangle: [PointF::default(); 2],
            text_size: PointF::default(),
            border: [PointF::default(); 2],
            extlead: PointF::default(),
            drawing_position: PointF::default(),
            diffs: PointF::default(),
            cur_line_position: PointF::default(),
            has_rectangle: false,
            has_x: false,
            has_y: false,
            rectangle_visible: false,
            grabbed: -1,
            alignment: 1,
            cur_line_alignment: u8::MAX,
            move_values: [0.0; 7],
            toggled: [false, true, true],
            an: 0,
            in_gesture: false,
            cancelled: false,
            key_nudge: false,
            data_from_staged: false,
            value_edit: false,
            dummy_commit: false,
            skip_reset: false,
            committed_revision: 0,
        }
    }
}

impl PositionTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn data(&self) -> &[PositionData] {
        &self.data
    }

    pub fn tool_value(&self) -> i32 {
        let mut result = self.an + 1;
        for (i, &on) in self.toggled.iter().enumerate() {
            if on {
                result |= 32 << i;
            }
        }
        result
    }

    pub const fn rectangle_visible(&self) -> bool {
        self.rectangle_visible
    }

    pub const fn rectangle(&self) -> &[PointF; 2] {
        &self.rectangle
    }

    pub const fn alignment(&self) -> i32 {
        self.alignment as i32
    }

    pub const fn line_alignment(&self) -> i32 {
        self.cur_line_alignment as i32
    }

    pub fn apply_tool_value(&mut self, value: i32, host: &mut dyn VisualHost) {
        self.an = ((value & 31) - 1).clamp(0, POSITION_ALIGNMENT_KEYS.len() as i32 - 1);
        for (i, slot) in self.toggled.iter_mut().enumerate() {
            *slot = (value & (32 << i)) != 0;
        }
        self.change_tool(value, false, host);
        host.tool_changed();
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost, from_gesture: bool) {
        let oldalignment = self.cur_line_alignment as i32;
        let mut notices = Vec::new();
        {
            let state = ScriptState::from_host(host);
            let gesture = if from_gesture { host.gesture() } else { None };
            self.data_from_staged = gesture.is_some();
            if let Some(active) = &state.active {
                let edit = match gesture {
                    Some(g) if g.targets().contains(&active.id) => {
                        staged_record(state.document, g, active.id)
                            .unwrap_or_else(|| active.clone())
                    }
                    _ => active.clone(),
                };
                let mut an = 0;
                let mut log = |n: ToolNotice| notices.push(n);
                let _ = posn_scale(
                    &state,
                    Family::Position,
                    &edit,
                    &line_text(state.document, &edit),
                    Some(&mut an),
                    Some(&mut self.move_values),
                    &mut log,
                );
                self.cur_line_alignment = an as u8;
            }
            self.data.clear();
            let targets = match gesture {
                Some(g) => g.targets().to_vec(),
                None => host.batch_targets(),
            };
            let view = host.view();
            for id in targets {
                let rec = match gesture {
                    Some(g) => staged_record(state.document, g, id),
                    None => script_line(&state, id).cloned(),
                };
                let Some(rec) = rec else {
                    continue;
                };
                if rec.comment {
                    continue;
                }
                let mut log = |n: ToolNotice| notices.push(n);
                let lp = line_position(&state, &rec, true, &mut log);
                let pos = view.script_to_view(lp.pos);
                let mov = lp.mov.filter(|m| m.count != 0).map(|m| {
                    let mut table = m.values;
                    let end = view.script_to_view(PointF::new(table[0] as f32, table[1] as f32));
                    table[0] = f64::from(end.x);
                    table[1] = f64::from(end.y);
                    table
                });
                self.data.push(PositionData {
                    line: id,
                    pos,
                    lastpos: pos,
                    text_start: lp.text_start,
                    text_length: lp.text_length,
                    put_in_bracket: lp.put_in_bracket,
                    mov,
                });
            }
        }
        for notice in notices {
            host.log(notice);
        }
        if self.has_rectangle {
            self.get_positioning_data(host);
            // MUST KILL: oldalignment comes from u8, so != -1 always holds (matches legacy)
            if self.rectangle_visible
                && oldalignment != self.cur_line_alignment as i32
                && oldalignment != -1
            {
                self.sort_points();
                self.set_position(host);
                if host.gesture().is_none() {
                    self.dummy_commit = true;
                    let committed = self.commit_all(host);
                    self.dummy_commit = false;
                    if committed {
                        self.set_cur_visual(host, false);
                    }
                    if let Some(session) = host.session() {
                        self.skip_reset = true;
                        self.committed_revision = session.revision();
                    }
                }
            }
        }
        host.tool_changed();
    }

    fn change_tool(&mut self, tool: i32, block_set_cur_visual: bool, host: &mut dyn VisualHost) {
        if !self.has_rectangle && (tool & 32) != 0 {
            if !block_set_cur_visual {
                self.get_positioning_data(host);
            }
            self.rectangle_visible = false;
        }
        self.has_rectangle = (tool & 32) != 0;
        self.has_x = (tool & 64) != 0;
        self.has_y = (tool & 128) != 0;
        let reset = 32 | 64 | 128;
        let newalignment = (tool | reset) ^ reset;
        if newalignment != self.alignment as i32 {
            self.alignment = newalignment as u8;
            self.sort_points();
            self.set_position(host);
            let _ = self.commit_all(host);
        } else {
            host.tool_changed();
        }
    }

    fn ensure_gesture(&mut self, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return self.in_gesture;
        }
        self.skip_reset = false;
        let targets = host.batch_targets();
        self.in_gesture = host
            .begin_gesture(targets, family_info(Family::Position).history.to_owned())
            .is_ok();
        self.in_gesture
    }

    fn stage_all(&mut self, host: &mut dyn VisualHost) -> bool {
        if self.data.is_empty() || !self.ensure_gesture(host) {
            return false;
        }
        let view = host.view().clone();
        let data_from_staged = self.data_from_staged;
        let mut updates = Vec::new();
        {
            let document = host.session().map(DocumentSession::document);
            let Some(gesture) = host.gesture() else {
                return false;
            };
            let targets = gesture.targets();
            for d in &self.data {
                if !targets.contains(&d.line) {
                    continue;
                }
                let base = if data_from_staged {
                    staged_record(document, gesture, d.line)
                } else {
                    gesture.before(d.line).cloned()
                };
                let Some(base) = base else {
                    continue;
                };
                let out = view.view_to_script(d.pos);
                let mut visual = format!("\\pos({},{})", float_text(out.x), float_text(out.y));
                let mut txt = line_text(document, &base);
                if d.put_in_bracket {
                    visual = format!("{{{visual}}}");
                }
                let at = d.text_start.min(txt.len());
                let len = d.text_length.min(txt.len() - at);
                txt.replace_range(at..at + len, &visual);
                let tl = edits_translation(document, &base);
                updates.push((d.line, txt.into_bytes(), tl));
            }
        }
        if let Some(gesture) = host.gesture_mut() {
            for (line, bytes, tl) in updates {
                gesture.stage(line, bytes, tl);
            }
        }
        host.tool_changed();
        true
    }

    fn commit_all(&mut self, host: &mut dyn VisualHost) -> bool {
        if !self.stage_all(host) {
            return false;
        }
        self.in_gesture = false;
        self.key_nudge = false;
        host.commit_gesture().is_ok()
    }

    fn set_move_position(data: &mut PositionData, time: i32) {
        let Some(mov) = data.mov else {
            return;
        };
        data.pos = calc_move_position(data.pos, &mov, time);
        data.lastpos = calc_move_position(data.lastpos, &mov, time);
        data.mov = None;
    }

    fn save_position(&mut self, host: &mut dyn VisualHost) {
        let _ = self.commit_all(host);
        let time = host.video_time_ms() as i32;
        for d in &mut self.data {
            Self::set_move_position(d, time);
            d.lastpos = d.pos;
        }
        if !host.has_arrow() {
            host.set_pointer_shape(PointerShape::Arrow);
        }
    }

    fn set_point_for(&mut self, active: LineId, point: PointF) {
        let Some(idx) = self.data.iter().position(|d| d.line == active) else {
            return;
        };
        self.data[idx].pos = point;
        let diff = sub(self.data[idx].pos, self.data[idx].lastpos);
        self.data[idx].lastpos = self.data[idx].pos;
        self.data[idx].mov = None;
        for (j, posj) in self.data.iter_mut().enumerate() {
            if j == idx {
                continue;
            }
            posj.pos = PointF::new(posj.pos.x + diff.x, posj.pos.y + diff.y);
            posj.lastpos = posj.pos;
            posj.mov = None;
        }
    }

    fn cancelled_by_host(&mut self, host: &dyn VisualHost) -> bool {
        if self.in_gesture && host.gesture().is_none() {
            self.in_gesture = false;
            self.cancelled = true;
            self.key_nudge = false;
        }
        self.cancelled
    }

    fn rectangle_pointer(&mut self, evt: &Pointer, host: &mut dyn VisualHost) {
        let click = evt.kind == PointerKind::Press && evt.button == PointerButton::Left;
        let dclick = evt.kind == PointerKind::DoubleClick && evt.button == PointerButton::Left;
        let holding = evt.left_down;
        let mut x = evt.x;
        let mut y = evt.y;
        let view = host.view().clone();
        let coeff_w = view.coeff_w();
        let coeff_h = view.coeff_h();
        let zoom_scale = view.zoom_scale();
        let zoom_move = view.zoom_move();

        if evt.kind == PointerKind::Release {
            if self.rectangle_visible {
                if self.rectangle[1].y == self.rectangle[0].y
                    || self.rectangle[1].x == self.rectangle[0].x
                {
                    self.rectangle_visible = false;
                }
                self.sort_points();
            }
            if self.rectangle_visible {
                self.set_position(host);
                let _ = self.commit_all(host);
            } else if self.in_gesture && host.gesture().is_some() {
                self.in_gesture = false;
                host.cancel_gesture();
            }
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
        }
        if !holding && self.rectangle_visible {
            let test = self.hit_test(PointF::new(x as f32, y as f32), false, host);
            host.set_pointer_shape(if test < INSIDE {
                edge_pointer_shape(test)
            } else {
                PointerShape::Arrow
            });
        }
        if click || dclick {
            self.grabbed = OUTSIDE;
            let pointx = ((x as f32 / zoom_scale.x) + zoom_move.x) * coeff_w;
            let pointy = ((y as f32 / zoom_scale.y) + zoom_move.y) * coeff_h;
            if self.rectangle_visible {
                self.grabbed = self.hit_test(PointF::new(x as f32, y as f32), true, host);
                if self.grabbed == INSIDE
                    && self.rectangle[0].x <= pointx
                    && self.rectangle[1].x >= pointx
                    && self.rectangle[0].y <= pointy
                    && self.rectangle[1].y >= pointy
                {
                    self.diffs = PointF::new(x as f32, y as f32);
                }
            }
            if !self.rectangle_visible || self.grabbed == OUTSIDE {
                self.rectangle[0] = PointF::new(pointx, pointy);
                self.rectangle[1] = PointF::new(pointx, pointy);
                self.grabbed = OUTSIDE;
                self.rectangle_visible = true;
            }
            if click {
                let _ = self.ensure_gesture(host);
            }
        } else if holding && self.grabbed != -1 && evt.kind != PointerKind::Release {
            let video = view.video_rect();
            if self.grabbed < INSIDE {
                if (self.grabbed & LEFT) != 0 || (self.grabbed & RIGHT) != 0 {
                    x = x.clamp(video.left, video.right);
                    let idx = usize::from((self.grabbed & RIGHT) != 0);
                    self.rectangle[idx].x =
                        (((x as f32 + self.diffs.x) / zoom_scale.x) + zoom_move.x) * coeff_w;
                    if (self.grabbed & LEFT) != 0 && self.rectangle[0].x > self.rectangle[1].x {
                        self.rectangle[0].x = self.rectangle[1].x;
                    }
                    if (self.grabbed & RIGHT) != 0 && self.rectangle[1].x < self.rectangle[0].x {
                        self.rectangle[1].x = self.rectangle[0].x;
                    }
                }
                if (self.grabbed & TOP) != 0 || (self.grabbed & BOTTOM) != 0 {
                    y = y.clamp(video.top, video.bottom);
                    let idx = usize::from((self.grabbed & BOTTOM) != 0);
                    self.rectangle[idx].y =
                        (((y as f32 + self.diffs.y) / zoom_scale.y) + zoom_move.y) * coeff_h;
                    if (self.grabbed & TOP) != 0 && self.rectangle[0].y > self.rectangle[1].y {
                        self.rectangle[0].y = self.rectangle[1].y;
                    }
                    if (self.grabbed & BOTTOM) != 0 && self.rectangle[1].y < self.rectangle[0].y {
                        self.rectangle[1].y = self.rectangle[0].y;
                    }
                }
            } else if self.grabbed == INSIDE {
                let movex = ((x as f32 - self.diffs.x) / zoom_scale.x) * coeff_w;
                let movey = ((y as f32 - self.diffs.y) / zoom_scale.y) * coeff_h;
                self.rectangle[0].x += movex;
                self.rectangle[0].y += movey;
                self.rectangle[1].x += movex;
                self.rectangle[1].y += movey;
                self.diffs = PointF::new(x as f32, y as f32);
            } else if self.grabbed == OUTSIDE {
                self.rectangle[1].x = ((x as f32 / zoom_scale.x) + zoom_move.x) * coeff_w;
                self.rectangle[1].y = ((y as f32 / zoom_scale.y) + zoom_move.y) * coeff_h;
            }
            self.set_position(host);
            if self.rectangle_visible {
                let _ = self.stage_all(host);
            }
        }
        host.tool_changed();
    }

    fn hit_test(&mut self, pos: PointF, diff: bool, host: &dyn VisualHost) -> i32 {
        let mut result_x = 0;
        let mut result_y = 0;
        let mut result_inside = 0;
        let mut oldpointx = 0;
        let mut oldpointy = 0;
        let reach = 5.0 * unit_of(host);
        for i in 0..2 {
            let point = host.view().script_to_view(self.rectangle[i]);
            let pointx = point.x;
            let pointy = point.y;
            if (pos.x - pointx).abs() < reach {
                if diff {
                    self.diffs.x = pointx - pos.x;
                }
                result_x |= (i as i32) + 1;
            }
            if (pos.y - pointy).abs() < reach {
                if diff {
                    self.diffs.y = pointy - pos.y;
                }
                result_y |= ((i as i32) + 1) * 4;
            }
            if i == 1 {
                result_inside |= if result_x != 0
                    || (oldpointx as f32 <= pointx && oldpointx as f32 <= pos.x && pointx >= pos.x)
                    || (oldpointx as f32 >= pointx && oldpointx as f32 >= pos.x && pointx <= pos.x)
                {
                    INSIDE
                } else {
                    OUTSIDE
                };
                // MUST KILL: the y test compares oldpointx with pointx, not the y values
                result_inside |= if result_y != 0
                    || (oldpointx as f32 <= pointx && oldpointy as f32 <= pos.y && pointy >= pos.y)
                    || (oldpointx as f32 >= pointx && oldpointy as f32 >= pos.y && pointy <= pos.y)
                {
                    INSIDE
                } else {
                    OUTSIDE
                };
            } else {
                oldpointx = pointx as i32;
                oldpointy = pointy as i32;
            }
        }
        let mut result_final = if (result_inside & OUTSIDE) != 0 {
            OUTSIDE
        } else {
            INSIDE
        };
        if result_final == INSIDE {
            result_final |= result_x;
            result_final |= result_y;
            if result_final > INSIDE {
                result_final ^= INSIDE;
            }
        }
        result_final
    }

    fn sort_points(&mut self) {
        if self.rectangle[1].y < self.rectangle[0].y {
            let tmp = self.rectangle[0].y;
            self.rectangle[0].y = self.rectangle[1].y;
            self.rectangle[1].y = tmp;
        }
        if self.rectangle[1].x < self.rectangle[0].x {
            let tmp = self.rectangle[0].x;
            self.rectangle[0].x = self.rectangle[1].x;
            self.rectangle[1].x = tmp;
        }
    }

    fn position_to_video(
        point: PointF,
        change_x: bool,
        change_y: bool,
        host: &dyn VisualHost,
    ) -> PointF {
        let converted = host.view().script_to_view(point);
        PointF::new(
            if change_x { converted.x } else { point.x },
            if change_y { converted.y } else { point.y },
        )
    }

    fn set_position(&mut self, host: &dyn VisualHost) {
        if !(self.has_rectangle && self.rectangle_visible) {
            return;
        }
        let an = self.alignment as i32;
        let bordery = self.border[0].y;
        let borderx = self.border[0].x;
        let bordery1 = self.border[1].y;
        let borderx1 = self.border[1].x;
        let rectx = self.rectangle[0].x.min(self.rectangle[1].x);
        let recty = self.rectangle[0].y.min(self.rectangle[1].y);
        let rectx1 = self.rectangle[0].x.max(self.rectangle[1].x);
        let recty1 = self.rectangle[0].y.max(self.rectangle[1].y);
        let mut x = rectx;
        let mut y = recty;
        if an <= 15 {
            if an % 3 == 0 {
                x = rectx1 - (self.text_size.x + borderx1 - 2.0);
            } else if an % 3 == 1 {
                x += borderx + 2.0;
            } else if an % 3 == 2 {
                x += (rectx1 - (rectx + self.text_size.x) + borderx) / 2.0;
            }
        } else if an <= 18 {
            x = rectx - (self.text_size.x + borderx1 - 2.0);
        } else if an <= 21 {
            x = rectx1 + borderx;
        }
        if an <= 3 {
            y = recty1 - bordery;
        } else if an <= 6 {
            y += ((recty1 - recty) + self.text_size.y + self.extlead.y) / 2.0;
        } else if an <= 9 {
            y += self.text_size.y + bordery1 - (self.extlead.x - self.extlead.y);
        } else if an <= 12 {
            y = recty1 + self.text_size.y + bordery;
        } else if an <= 15 {
            y = recty;
        } else if an <= 21 {
            if an % 3 == 0 {
                y = recty1 - bordery;
            } else if an % 3 == 2 {
                y += ((recty1 - recty) + self.text_size.y + self.extlead.y) / 2.0;
            } else if an % 3 == 1 {
                y += self.text_size.y + bordery1 - (self.extlead.x - self.extlead.y);
            }
        }
        let Some(active) = host.active_line() else {
            return;
        };
        let Some(idx) = self.data.iter().position(|d| d.line == active) else {
            return;
        };
        if self.has_x {
            self.data[idx].pos.x = x + self.cur_line_position.x;
        }
        if self.has_y {
            self.data[idx].pos.y = y + self.cur_line_position.y;
        }
        self.data[idx].pos =
            Self::position_to_video(self.data[idx].pos, self.has_x, self.has_y, host);
        let diff = sub(self.data[idx].pos, self.data[idx].lastpos);
        self.data[idx].lastpos = self.data[idx].pos;
        self.data[idx].mov = None;
        for (j, posj) in self.data.iter_mut().enumerate() {
            if j == idx {
                continue;
            }
            posj.pos = PointF::new(posj.pos.x + diff.x, posj.pos.y + diff.y);
            posj.lastpos = posj.pos;
            posj.mov = None;
        }
    }

    fn get_positioning_data(&mut self, host: &mut dyn VisualHost) {
        let mut notices = Vec::new();
        {
            let state = ScriptState::from_host(host);
            let Some(active) = &state.active else {
                return;
            };
            let mut log = |n: ToolNotice| notices.push(n);
            let size = text_size(&state, active, None, true, &mut log);
            self.text_size = size.size;
            self.extlead = size.extra_lead;
            self.drawing_position = size.drawing_position;
            self.border = size.bord_shad;
            self.cur_line_position = self.drawing_position;
            if self.cur_line_alignment.is_multiple_of(3) {
                self.cur_line_position.x += self.text_size.x;
            } else if self.cur_line_alignment % 3 == 2 {
                self.cur_line_position.x += self.text_size.x / 2.0;
            }
            if self.cur_line_alignment <= 3 {
            } else if self.cur_line_alignment <= 6 {
                self.cur_line_position.y -= self.text_size.y / 2.0;
            } else if self.cur_line_alignment <= 9 {
                self.cur_line_position.y -= self.text_size.y;
            }
        }
        for notice in notices {
            host.log(notice);
        }
    }
}

impl VisualTool for PositionTool {
    fn family(&self) -> Family {
        Family::Position
    }

    fn selected(&mut self, host: &mut dyn VisualHost) {
        self.data.clear();
        self.helper_x = 0;
        self.helper_y = 0;
        self.has_helper_line = false;
        self.moving_helper_line = false;
        self.firstmove = PointF::default();
        self.axis = 0;
        self.rectangle = [PointF::default(); 2];
        self.text_size = PointF::default();
        self.border = [PointF::default(); 2];
        self.extlead = PointF::default();
        self.drawing_position = PointF::default();
        self.diffs = PointF::default();
        self.cur_line_position = PointF::default();
        self.has_rectangle = false;
        self.has_x = false;
        self.has_y = false;
        self.rectangle_visible = false;
        self.grabbed = -1;
        self.alignment = 1;
        self.cur_line_alignment = u8::MAX;
        self.move_values = [0.0; 7];
        self.in_gesture = false;
        self.cancelled = false;
        self.key_nudge = false;
        self.data_from_staged = false;
        self.dummy_commit = false;
        self.skip_reset = false;
        let tv = self.tool_value();
        self.change_tool(tv, true, host);
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        if self.in_gesture && host.gesture().is_none() {
            self.cancelled = true;
            self.key_nudge = false;
        }
        self.in_gesture = host.gesture().is_some() && self.in_gesture;
        if self.dummy_commit {
            return;
        }
        if self.skip_reset
            && let Some(session) = host.session()
            && session.revision() == self.committed_revision
        {
            self.skip_reset = false;
            return;
        }
        self.skip_reset = false;
        let tv = self.tool_value();
        self.change_tool(tv, true, host);
        self.set_cur_visual(host, false);
    }

    fn pointer(&mut self, evt: &Pointer, host: &mut dyn VisualHost) {
        if evt.kind == PointerKind::Press || evt.kind == PointerKind::DoubleClick {
            self.cancelled = false;
        } else if self.cancelled_by_host(host) {
            return;
        }
        let click = evt.kind == PointerKind::Press && evt.button == PointerButton::Left;
        let dclick = evt.kind == PointerKind::DoubleClick && evt.button == PointerButton::Left;
        let holding = evt.left_down;
        let x = evt.x;
        let y = evt.y;

        if self.has_rectangle {
            self.rectangle_pointer(evt, host);
            return;
        }
        let right_down = evt.kind == PointerKind::Press && evt.button == PointerButton::Right;
        if right_down || dclick {
            if let Some(active) = host.active_line() {
                self.set_point_for(active, PointF::new(x as f32, y as f32));
                if right_down {
                    let _ = self.commit_all(host);
                } else {
                    let _ = self.stage_all(host);
                }
            }
            host.tool_changed();
            return;
        }
        if evt.kind == PointerKind::Release && evt.button == PointerButton::Left {
            if self.moving_helper_line {
                self.moving_helper_line = false;
                host.tool_changed();
                return;
            }
            self.save_position(host);
        }
        if self.moving_helper_line {
            self.helper_x = x;
            self.helper_y = y;
            host.tool_changed();
            return;
        }
        if click {
            if self.has_helper_line
                && is_in_pos(x, y, self.helper_x, self.helper_y, 4.0 * unit_of(host))
            {
                self.moving_helper_line = true;
                return;
            }
            host.set_pointer_shape(PointerShape::Sizing);
            if host.batch_targets().len() != self.data.len() {
                self.set_cur_visual(host, false);
            }
            self.firstmove = PointF::new(x as f32, y as f32);
            self.axis = 0;
            let _ = self.ensure_gesture(host);
        } else if holding && evt.kind != PointerKind::Release && self.ensure_gesture(host) {
            let time = host.video_time_ms() as i32;
            for d in &mut self.data {
                Self::set_move_position(d, time);
                d.pos.x = d.lastpos.x - (self.firstmove.x - x as f32);
                d.pos.y = d.lastpos.y - (self.firstmove.y - y as f32);
                if evt.shift {
                    let diffx = (self.firstmove.x - x as f32).abs() as i32;
                    let diffy = (self.firstmove.y - y as f32).abs() as i32;
                    if diffx != diffy {
                        self.axis = if diffx > diffy { 2 } else { 1 };
                    }
                    if self.axis == 1 {
                        d.pos.x = d.lastpos.x;
                    } else if self.axis == 2 {
                        d.pos.y = d.lastpos.y;
                    }
                }
            }
            let _ = self.stage_all(host);
        }
        if evt.kind == PointerKind::Press && evt.button == PointerButton::Middle {
            self.has_helper_line = !(self.has_helper_line
                && is_in_pos(x, y, self.helper_x, self.helper_y, 4.0 * unit_of(host)));
            self.helper_x = x;
            self.helper_y = y;
        }
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        nudge_direction(event, false).is_some()
    }

    fn key(&mut self, evt: &Key, host: &mut dyn VisualHost) -> bool {
        if evt.release {
            if !is_arrow_key(evt.key) {
                return false;
            }
            if evt.auto_repeat || !self.key_nudge {
                return self.key_nudge;
            }
            let _ = self.commit_all(host);
            return true;
        }
        let Some(direction) = nudge_direction(evt, false) else {
            return false;
        };
        let mut direction_x = direction.x;
        let mut direction_y = direction.y;
        if evt.shift {
            direction_x /= 10.0;
            direction_y /= 10.0;
        }
        let view = host.view();
        direction_x = (direction_x / view.coeff_w()) * view.zoom_scale().x;
        direction_y = (direction_y / view.coeff_h()) * view.zoom_scale().y;
        if !self.ensure_gesture(host) {
            return true;
        }
        if !self.key_nudge {
            self.set_cur_visual(host, true);
        }
        let time = host.video_time_ms() as i32;
        for d in &mut self.data {
            Self::set_move_position(d, time);
            d.pos.x = d.lastpos.x + direction_x;
            d.pos.y = d.lastpos.y + direction_y;
        }
        let _ = self.stage_all(host);
        self.key_nudge = true;
        self.set_cur_visual(host, true);
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let Some(session) = host.session() else {
            return out;
        };
        let time = host.video_time_ms() as i32;
        let mut nothing_to_show = true;
        for pos in &self.data {
            let Some(dial) = session.document().line(pos.line) else {
                continue;
            };
            let line: &Line = dial;
            if time >= start_ms(line) && time < end_ms(line) {
                let mut conv = pos.pos;
                if let Some(mov) = pos.mov {
                    conv = calc_move_position(conv, &mov, time);
                }
                let beside = host.view().script_to_view(host.shown_beside(pos.line));
                let origin = host.view().script_to_view(PointF::default());
                conv.x += beside.x - origin.x;
                conv.y += beside.y - origin.y;
                draw_cross(&mut out, conv, 0xFFFF_0000);
                draw_rect(&mut out, conv, false, 5.0);
                out.named.push(NamedHandle {
                    path: vec![conv],
                    reach: 7.0 * out.unit,
                    name: 0,
                    closed: false,
                    filled: false,
                });
                nothing_to_show = false;
            }
        }
        if self.has_rectangle && !nothing_to_show && self.rectangle_visible {
            let p1 = host.view().script_to_view(self.rectangle[0]);
            let p2 = host.view().script_to_view(self.rectangle[1]);
            let v = [p1, PointF::new(p2.x, p1.y), p2, PointF::new(p1.x, p2.y), p1];
            for pair in v.windows(2) {
                out.lines.push(OverlayLine {
                    from: pair[0],
                    to: pair[1],
                    width: 2.0,
                    argb: out.handles.border,
                });
            }
        }
        if !nothing_to_show && self.has_helper_line {
            draw_helper_line(&mut out, self.helper_x, self.helper_y, host.view());
            out.named.push(NamedHandle {
                path: vec![PointF::new(self.helper_x as f32, self.helper_y as f32)],
                reach: 6.0 * out.unit,
                name: 1,
                closed: false,
                filled: false,
            });
        }
        out
    }

    fn warning(&self, host: &dyn VisualHost) -> Option<LineWarning> {
        let Some(session) = host.session() else {
            return Some(LineWarning::None);
        };
        let time = host.video_time_ms() as i32;
        for pos in &self.data {
            if let Some(l) = session.document().line(pos.line) {
                let line: &Line = l;
                if time >= start_ms(line) && time < end_ms(line) {
                    return Some(LineWarning::None);
                }
            }
        }
        let mut comment = false;
        if let Some(active) = host.active_line() {
            if let Some(draft) = session.draft_record()
                && draft.id == active
            {
                comment = draft.comment;
            } else if let Some(l) = session.document().line(active) {
                comment = l.comment;
            }
        }
        Some(if comment {
            LineWarning::Comment
        } else {
            LineWarning::NotVisible
        })
    }

    fn blocked(&mut self, _host: &mut dyn VisualHost) {
        self.moving_helper_line = false;
    }

    fn values(&self, host: &dyn VisualHost) -> Vec<ToolValue> {
        let Some(active) = host.active_line() else {
            return Vec::new();
        };
        for d in &self.data {
            if d.line == active {
                let out = host.view().view_to_script(d.pos);
                return vec![
                    ToolValue {
                        name: "x".to_owned(),
                        label: "X".to_owned(),
                        text: float_text(out.x),
                        editable: true,
                        ..ToolValue::default()
                    },
                    ToolValue {
                        name: "y".to_owned(),
                        label: "Y".to_owned(),
                        text: float_text(out.y),
                        editable: true,
                        ..ToolValue::default()
                    },
                ];
            }
        }
        Vec::new()
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        edit: ValueEdit,
    ) -> bool {
        if host.gesture().is_none() {
            self.value_edit = false;
        }
        if (name != "x" && name != "y") || (host.gesture().is_some() && !self.value_edit) {
            return false;
        }
        let Some(active) = host.active_line() else {
            return false;
        };
        let Some(value) = parse_value(text) else {
            return false;
        };
        let Some(pos) = self.data.iter().find(|d| d.line == active).map(|d| d.pos) else {
            return false;
        };
        let mut script = host.view().view_to_script(pos);
        if name == "x" {
            script.x = value as f32;
        } else {
            script.y = value as f32;
        }
        let target_view = host.view().script_to_view(script);
        self.set_point_for(active, target_view);
        if edit == ValueEdit::Sample {
            self.value_edit = self.stage_all(host);
            return self.value_edit;
        }
        self.value_edit = false;
        self.commit_all(host)
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        vec![
            ToolOption {
                name: "byRectangle".to_owned(),
                icon_role: FRAME_TO_SCALE_ICON.to_owned(),
                tooltip_key: "visual-position-by-rectangle".to_owned(),
                checked: self.toggled[0],
                group: "Rectangle".to_owned(),
                ..ToolOption::default()
            },
            ToolOption {
                name: "x".to_owned(),
                icon_role: SCALE_X_ICON.to_owned(),
                tooltip_key: "visual-position-axis-x".to_owned(),
                checked: self.toggled[1],
                enabled: self.toggled[0],
                group: "Rectangle".to_owned(),
                ..ToolOption::default()
            },
            ToolOption {
                name: "y".to_owned(),
                icon_role: SCALE_Y_ICON.to_owned(),
                tooltip_key: "visual-position-axis-y".to_owned(),
                checked: self.toggled[2],
                enabled: self.toggled[0],
                group: "Rectangle".to_owned(),
                ..ToolOption::default()
            },
            ToolOption {
                name: "alignment".to_owned(),
                kind: ToolOptionKind::Choice,
                tooltip_key: "visual-position-alignment".to_owned(),
                choices: POSITION_ALIGNMENT_KEYS
                    .iter()
                    .map(|&s| s.to_owned())
                    .collect(),
                index: self.an,
                group: "Rectangle".to_owned(),
                ..ToolOption::default()
            },
        ]
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if host.gesture().is_some() {
            return false;
        }
        if name == "alignment" {
            if value < 0 || value >= POSITION_ALIGNMENT_KEYS.len() as i32 {
                return false;
            }
            self.an = value;
        } else {
            let elem = match name {
                "byRectangle" => 0,
                "x" => 1,
                "y" => 2,
                _ => return false,
            };
            if elem > 0 && !self.toggled[0] {
                return false;
            }
            if self.toggled[elem] == (value != 0) {
                return true;
            }
            self.toggled[elem] = !self.toggled[elem];
            if (elem == 1 || elem == 2) && !self.toggled[1] && !self.toggled[2] {
                self.toggled[if elem == 1 { 2 } else { 1 }] = true;
            }
        }
        let tv = self.tool_value();
        self.apply_tool_value(tv, host);
        true
    }
}

#[derive(Clone, Debug)]
pub struct MoveTool {
    from: PointF,
    to: PointF,
    last_from: PointF,
    last_to: PointF,
    firstmove: PointF,
    lastmove: PointF,
    move_distance: PointF,
    move_start: i32,
    move_end: i32,
    kind: u8,
    grabbed: i32,
    diffs_x: i32,
    diffs_y: i32,
    axis: u8,
    move_values: [f64; 7],
    helper_x: i32,
    helper_y: i32,
    has_helper_line: bool,
    moving_helper_line: bool,
    has_line_to_move: bool,
    line_to_move_start: PointF,
    line_to_move_end: PointF,
    line_to_move_visibility: [bool; 2],
    last_video_time: i32,
    line_start_time: i32,
    in_gesture: bool,
    cancelled: bool,
    key_nudge: bool,
    value_edit: bool,
    skip_reset: bool,
    committing: bool,
    committed_revision: u64,
    committed_active: Option<LineId>,
    typed_times: [Option<i32>; 2],
}

impl Default for MoveTool {
    fn default() -> Self {
        Self {
            from: PointF::default(),
            to: PointF::default(),
            last_from: PointF::default(),
            last_to: PointF::default(),
            firstmove: PointF::default(),
            lastmove: PointF::default(),
            move_distance: PointF::default(),
            move_start: 0,
            move_end: 0,
            kind: 0,
            grabbed: -1,
            diffs_x: 0,
            diffs_y: 0,
            axis: 0,
            move_values: [0.0; 7],
            helper_x: 0,
            helper_y: 0,
            has_helper_line: false,
            moving_helper_line: false,
            has_line_to_move: false,
            line_to_move_start: PointF::default(),
            line_to_move_end: PointF::default(),
            line_to_move_visibility: [false, false],
            last_video_time: -1,
            line_start_time: -1,
            in_gesture: false,
            cancelled: false,
            key_nudge: false,
            value_edit: false,
            skip_reset: false,
            committing: false,
            committed_revision: 0,
            committed_active: None,
            typed_times: [None, None],
        }
    }
}

impl MoveTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn from(&self) -> PointF {
        self.from
    }

    pub const fn to(&self) -> PointF {
        self.to
    }

    pub const fn move_start(&self) -> i32 {
        self.move_start
    }

    pub const fn move_end(&self) -> i32 {
        self.move_end
    }

    pub const fn has_two_points(&self) -> bool {
        self.has_line_to_move
    }

    pub const fn line_to_move_start(&self) -> PointF {
        self.line_to_move_start
    }

    pub const fn line_to_move_end(&self) -> PointF {
        self.line_to_move_end
    }

    pub fn set_two_points(&mut self, on: bool) {
        self.has_line_to_move = on;
    }

    fn commit(&mut self, host: &mut dyn VisualHost) {
        self.in_gesture = false;
        self.key_nudge = false;
        self.skip_reset = false;
        self.committing = true;
        let done = host.commit_gesture().is_ok();
        self.committing = false;
        if done && let Some(session) = host.session() {
            self.skip_reset = true;
            self.committed_revision = session.revision();
            self.committed_active = host.active_line();
        }
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost) {
        let mut notices = Vec::new();
        {
            let state = ScriptState::from_host(host);
            let Some(active) = &state.active else {
                return;
            };
            let edit = match host.gesture() {
                Some(g) if g.targets().contains(&active.id) => {
                    staged_record(state.document, g, active.id).unwrap_or_else(|| active.clone())
                }
                _ => active.clone(),
            };
            let mut log = |n: ToolNotice| notices.push(n);
            let linepos = posn_scale(
                &state,
                Family::Move,
                &edit,
                &line_text(state.document, &edit),
                None,
                Some(&mut self.move_values),
                &mut log,
            );
            let view = host.view();
            self.from = view.script_to_view(linepos);
            self.to = if self.move_values[6] > 3.0 {
                view.script_to_view(PointF::new(
                    self.move_values[2] as f32,
                    self.move_values[3] as f32,
                ))
            } else {
                self.from
            };
            self.move_distance = sub(self.to, self.from);
            let (ms, me) = move_interval(&self.move_values, &edit);
            self.move_start = ms;
            self.move_end = me;
        }
        for notice in notices {
            host.log(notice);
        }
        host.tool_changed();
    }

    fn change_visual_batch(
        &self,
        text: &str,
        line: &Line,
        state: &ScriptState<'_>,
        edit_line: &Line,
        host: &dyn VisualHost,
        log: &mut dyn FnMut(ToolNotice),
    ) -> String {
        let mut txt = text.to_owned();
        let lp = line_position(state, line, false, log);
        let move_from = sub(self.last_from, self.from);
        let move_to = sub(self.last_to, self.to);
        let tag_before = if !lp.put_in_bracket && lp.text_start < txt.len() {
            let end = (lp.text_start + lp.text_length).min(txt.len());
            &txt[lp.text_start..end]
        } else {
            ""
        };
        let values: Vec<&str> = tag_before.split(',').filter(|s| !s.is_empty()).collect();
        let (move_start_time, move_end_time, tag_start, tag_end) =
            if lp.put_in_bracket || values.len() < 6 {
                let (s, e) = move_times(state, edit_line);
                (s, e, String::new(), String::new())
            } else {
                let t1 = values[4].to_owned();
                let t2 = values[5].replace(')', "");
                (atoi_str(&t1), atoi_str(&t2), t1, t2)
            };
        let mut start_text = move_start_time.to_string();
        let mut end_text = move_end_time.to_string();
        if self.typed_times[0].is_some() || self.typed_times[1].is_some() {
            start_text = match self.typed_times[0] {
                Some(t) => t.to_string(),
                None if !tag_start.is_empty() => tag_start,
                None => start_text,
            };
            end_text = match self.typed_times[1] {
                Some(t) => t.to_string(),
                None if !tag_end.is_empty() => tag_end,
                None => end_text,
            };
        }
        let view = host.view();
        let coeff_w = view.coeff_w();
        let coeff_h = view.coeff_h();
        let zoom_scale = view.zoom_scale();
        let tag = format!(
            "\\move({},{},{},{},{},{})",
            float_text(lp.pos.x - (move_from.x / zoom_scale.x) * coeff_w),
            float_text(lp.pos.y - (move_from.y / zoom_scale.y) * coeff_h),
            float_text(lp.pos.x + ((self.move_distance.x - move_to.x) / zoom_scale.x) * coeff_w),
            float_text(lp.pos.y + ((self.move_distance.y - move_to.y) / zoom_scale.y) * coeff_h),
            start_text,
            end_text
        );
        let x = lp.text_start as isize;
        let y = lp.text_length as isize + x - 1;
        let _ = change_text(&mut txt, &tag, !lp.put_in_bracket, x, y);
        txt
    }

    fn set_visual(&mut self, dummy: bool, host: &mut dyn VisualHost) {
        if host.gesture().is_none() {
            let targets = host.batch_targets();
            self.in_gesture = host
                .begin_gesture(targets, family_info(Family::Move).history.to_owned())
                .is_ok();
            self.skip_reset = false;
            if !self.in_gesture {
                return;
            }
        } else if !self.in_gesture {
            return;
        }
        let mut updates = Vec::new();
        let mut notices = Vec::new();
        {
            let state = ScriptState::from_host(host);
            let Some(gesture) = host.gesture() else {
                return;
            };
            let targets = gesture.targets();
            if targets.len() > 1 {
                let edit_line = state
                    .active
                    .clone()
                    .or_else(|| gesture.before(targets[0]).cloned());
                if let Some(edit_line) = edit_line {
                    let mut log = |n: ToolNotice| notices.push(n);
                    for &id in targets {
                        let Some(before) = gesture.before(id) else {
                            continue;
                        };
                        let txt = self.change_visual_batch(
                            &line_text(state.document, before),
                            before,
                            &state,
                            &edit_line,
                            host,
                            &mut log,
                        );
                        let tl = edits_translation(state.document, before);
                        updates.push((id, txt.into_bytes(), tl));
                    }
                }
            } else if !targets.is_empty() && !dummy {
                if let Some(before) = gesture.before(targets[0]) {
                    let tl = edits_translation(state.document, before);
                    if gesture.staged(before.id, tl).is_none() {
                        let raw = if tl {
                            before.translation().to_vec()
                        } else {
                            before.text.clone()
                        };
                        updates.push((before.id, raw, tl));
                    }
                }
            } else if !targets.is_empty()
                && let Some(before) = gesture.before(targets[0])
            {
                let edit_line = match &state.active {
                    Some(a) if a.id == before.id => before.clone(),
                    Some(a) => a.clone(),
                    None => before.clone(),
                };
                let mut txt = line_text(state.document, before);
                let (in_bracket, px, py) = find_first_pos_or_move_tag(&txt);
                let start_time = zeroit(start_ms(&edit_line));
                let view = host.view();
                let from = view.view_to_script(self.from);
                let to = view.view_to_script(self.to);
                let visual = format!(
                    "\\move({},{},{},{},{},{})",
                    float_text(from.x),
                    float_text(from.y),
                    float_text(to.x),
                    float_text(to.y),
                    time_text(self.move_values[4] - f64::from(start_time)),
                    time_text(self.move_values[5] - f64::from(start_time))
                );
                let _ = replace_tag(&mut txt, &visual, in_bracket, px, py);
                let tl = edits_translation(state.document, before);
                updates.push((before.id, txt.into_bytes(), tl));
            }
        }
        for notice in notices {
            host.log(notice);
        }
        if let Some(gesture) = host.gesture_mut() {
            for (id, bytes, tl) in updates {
                gesture.stage(id, bytes, tl);
            }
        }
        if !dummy {
            self.commit(host);
        }
        host.tool_changed();
    }

    fn set_move(&mut self, host: &mut dyn VisualHost) -> bool {
        let time = host.video_time_ms() as i32;
        if !self.line_to_move_visibility[1]
            || time == self.line_start_time
            || self.line_start_time == -1
        {
            if time == self.line_start_time {
                host.log(ToolNotice::MoveNeedsLaterFrame);
            }
            return false;
        }
        // MUST KILL: last_video_time is set once and never updated
        if self.last_video_time == -1 {
            self.last_video_time = time;
        }
        let t1 = (self.last_video_time - self.move_start) as f32;
        let t2 = (self.move_end - self.move_start) as f32;
        let current_time = t2 / t1;
        let d = sub(self.line_to_move_end, self.line_to_move_start);
        self.to = PointF::new(
            self.from.x + d.x * current_time,
            self.from.y + d.y * current_time,
        );
        true
    }

    fn cancelled_by_host(&mut self, host: &dyn VisualHost) -> bool {
        if self.in_gesture && host.gesture().is_none() {
            self.in_gesture = false;
            self.cancelled = true;
            self.key_nudge = false;
        }
        self.cancelled
    }

    fn mark_edit_start(&mut self) {
        self.lastmove = self.to;
        self.last_to = self.to;
        self.firstmove = self.from;
        self.last_from = self.from;
        self.move_distance = sub(self.to, self.from);
    }

    fn active_start(host: &dyn VisualHost) -> i32 {
        let state = ScriptState::from_host(host);
        state.active.as_ref().map_or(0, |a| zeroit(start_ms(a)))
    }
}

impl VisualTool for MoveTool {
    fn family(&self) -> Family {
        Family::Move
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        self.from = PointF::default();
        self.to = PointF::default();
        self.last_from = PointF::default();
        self.last_to = PointF::default();
        self.firstmove = PointF::default();
        self.lastmove = PointF::default();
        self.move_distance = PointF::default();
        self.move_start = 0;
        self.move_end = 0;
        self.kind = 0;
        self.grabbed = -1;
        self.diffs_x = 0;
        self.diffs_y = 0;
        self.axis = 0;
        self.move_values = [0.0; 7];
        self.helper_x = 0;
        self.helper_y = 0;
        self.has_helper_line = false;
        self.moving_helper_line = false;
        self.line_to_move_start = PointF::default();
        self.line_to_move_end = PointF::default();
        self.line_to_move_visibility = [false, false];
        self.last_video_time = -1;
        self.line_start_time = -1;
        self.in_gesture = false;
        self.cancelled = false;
        self.key_nudge = false;
        self.skip_reset = false;
        self.committing = false;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        if host.gesture().is_none() {
            self.typed_times = [None, None];
        }
        if self.in_gesture && host.gesture().is_none() {
            self.cancelled = true;
            self.key_nudge = false;
        }
        self.in_gesture = host.gesture().is_some() && self.in_gesture;
        if self.committing {
            return;
        }
        if self.skip_reset
            && let Some(session) = host.session()
            && session.revision() == self.committed_revision
            && host.active_line() == self.committed_active
        {
            self.skip_reset = false;
            return;
        }
        self.skip_reset = false;
        self.set_cur_visual(host);
    }

    fn pointer(&mut self, evt: &Pointer, host: &mut dyn VisualHost) {
        if evt.kind == PointerKind::Press || evt.kind == PointerKind::DoubleClick {
            self.cancelled = false;
        } else if self.cancelled_by_host(host) {
            return;
        }
        let press = evt.kind == PointerKind::Press;
        let leftc = press && evt.button == PointerButton::Left;
        let rightc = press && evt.button == PointerButton::Right;
        let click = leftc || rightc;
        let holding = (evt.left_down || evt.right_down) && evt.kind != PointerKind::Release;
        let shift = evt.shift;
        let button_up = evt.kind == PointerKind::Release;
        let x = evt.x;
        let y = evt.y;
        let grab = 8.0 * unit_of(host);
        let near8 = |p: PointF, px: i32, py: i32| {
            (p.x - px as f32).abs() < grab && (p.y - py as f32).abs() < grab
        };

        if self.has_line_to_move {
            if button_up {
                let time = host.video_time_ms() as i32;
                if !self.line_to_move_visibility[1]
                    || time == self.line_start_time
                    || self.line_start_time == -1
                {
                    if self.in_gesture && host.gesture().is_some() {
                        self.in_gesture = false;
                        host.cancel_gesture();
                    }
                } else if self.in_gesture {
                    self.set_visual(false, host);
                }
                if !host.has_arrow() {
                    host.set_pointer_shape(PointerShape::Arrow);
                }
                self.grabbed = -1;
                self.move_distance = sub(self.to, self.from);
                self.moving_helper_line = false;
            }
            if self.moving_helper_line {
                self.helper_x = x;
                self.helper_y = y;
                host.tool_changed();
                return;
            }
            if click {
                if self.has_helper_line
                    && is_in_pos(x, y, self.helper_x, self.helper_y, 4.0 * unit_of(host))
                {
                    self.moving_helper_line = true;
                    return;
                }
                self.kind = 0;
                if !self.line_to_move_visibility[0] {
                    self.line_to_move_visibility[0] = true;
                    self.line_to_move_start = PointF::new(x as f32, y as f32);
                    if self.line_start_time == -1 {
                        self.line_start_time = host.video_time_ms() as i32;
                    }
                    host.tool_changed();
                    return;
                } else if near8(self.line_to_move_start, x, y) {
                    self.diffs_x = (self.line_to_move_start.x - x as f32) as i32;
                    self.diffs_y = (self.line_to_move_start.y - y as f32) as i32;
                    self.grabbed = 0;
                } else if !self.line_to_move_visibility[1] {
                    self.line_to_move_visibility[1] = true;
                    self.line_to_move_end = PointF::new(x as f32, y as f32);
                    if shift {
                        if (self.line_to_move_start.x - self.line_to_move_end.x).abs()
                            < (self.line_to_move_start.y - self.line_to_move_end.y).abs()
                        {
                            self.line_to_move_end.x = self.line_to_move_start.x;
                        } else {
                            self.line_to_move_end.y = self.line_to_move_start.y;
                        }
                    }
                    self.kind = 1;
                } else if near8(self.line_to_move_end, x, y) {
                    self.diffs_x = (self.line_to_move_end.x - x as f32) as i32;
                    self.diffs_y = (self.line_to_move_end.y - y as f32) as i32;
                    self.grabbed = 1;
                    self.kind = 1;
                } else {
                    return;
                }
                self.lastmove = self.to;
                self.last_to = self.to;
                self.firstmove = self.from;
                self.last_from = self.from;
                host.set_pointer_shape(PointerShape::Sizing);
                if self.set_move(host) {
                    self.set_visual(true, host);
                } else {
                    host.tool_changed();
                }
            }
            if holding && self.grabbed != -1 {
                let mut shift_type = 0;
                if shift && self.line_to_move_visibility[1] {
                    shift_type = if (self.line_to_move_start.x - self.line_to_move_end.x).abs()
                        < (self.line_to_move_start.y - self.line_to_move_end.y).abs()
                    {
                        1
                    } else {
                        2
                    };
                }
                if self.grabbed == 0 {
                    self.line_to_move_start.x = if shift_type == 1 {
                        self.line_to_move_end.x
                    } else {
                        (x + self.diffs_x) as f32
                    };
                    self.line_to_move_start.y = if shift_type == 2 {
                        self.line_to_move_end.y
                    } else {
                        (y + self.diffs_y) as f32
                    };
                } else {
                    self.line_to_move_end.x = if shift_type == 1 {
                        self.line_to_move_start.x
                    } else {
                        (x + self.diffs_x) as f32
                    };
                    self.line_to_move_end.y = if shift_type == 2 {
                        self.line_to_move_start.y
                    } else {
                        (y + self.diffs_y) as f32
                    };
                }
                if self.set_move(host) {
                    self.set_visual(true, host);
                } else {
                    host.tool_changed();
                }
            }
            return;
        }

        if button_up {
            if self.in_gesture {
                self.set_visual(false, host);
            }
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
            self.grabbed = -1;
            self.move_distance = sub(self.to, self.from);
            self.moving_helper_line = false;
        }
        if self.moving_helper_line {
            self.helper_x = x;
            self.helper_y = y;
            host.tool_changed();
            return;
        }
        if click {
            if self.has_helper_line
                && is_in_pos(x, y, self.helper_x, self.helper_y, 4.0 * unit_of(host))
            {
                self.moving_helper_line = true;
                return;
            }
            host.set_pointer_shape(PointerShape::Sizing);
            if leftc {
                self.kind = 0;
            }
            if rightc {
                self.kind = 1;
            }
            if near8(self.from, x, y) && leftc {
                self.grabbed = 0;
                self.kind = 0;
                self.diffs_x = (self.from.x - x as f32) as i32;
                self.diffs_y = (self.from.y - y as f32) as i32;
            } else if near8(self.to, x, y) {
                self.grabbed = 1;
                self.kind = 1;
                self.diffs_x = (self.to.x - x as f32) as i32;
                self.diffs_y = (self.to.y - y as f32) as i32;
            } else if !shift {
                self.grabbed = -1;
                if self.kind == 1 {
                    self.to = PointF::new(x as f32, y as f32);
                } else {
                    self.from = PointF::new(x as f32, y as f32);
                }
                self.diffs_x = 0;
                self.diffs_y = 0;
            }
            self.lastmove = self.to;
            self.last_to = self.to;
            self.firstmove = self.from;
            self.last_from = self.from;
            self.set_visual(true, host);
            self.axis = 0;
        }
        if holding {
            if self.kind == 0 {
                self.from = PointF::new((x + self.diffs_x) as f32, (y + self.diffs_y) as f32);
            } else {
                self.to = PointF::new((x + self.diffs_x) as f32, (y + self.diffs_y) as f32);
            }
            if shift {
                let diffx = (if self.kind == 0 {
                    self.firstmove.x - x as f32
                } else {
                    self.lastmove.x - x as f32
                })
                .abs() as i32;
                let diffy = (if self.kind == 0 {
                    self.firstmove.y - y as f32
                } else {
                    self.lastmove.y - y as f32
                })
                .abs() as i32;
                if diffx != diffy {
                    self.axis = if diffx > diffy { 2 } else { 1 };
                }
                if self.kind == 0 {
                    if self.axis == 1 {
                        self.from.x = self.firstmove.x;
                    }
                    if self.axis == 2 {
                        self.from.y = self.firstmove.y;
                    }
                } else {
                    if self.axis == 1 {
                        self.to.x = self.lastmove.x;
                    }
                    if self.axis == 2 {
                        self.to.y = self.lastmove.y;
                    }
                }
            }
            self.set_visual(true, host);
        }
        if press && evt.button == PointerButton::Middle {
            self.has_helper_line = !(self.has_helper_line
                && is_in_pos(x, y, self.helper_x, self.helper_y, 4.0 * unit_of(host)));
            self.helper_x = x;
            self.helper_y = y;
        }
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        nudge_direction(event, true).is_some()
    }

    fn key(&mut self, evt: &Key, host: &mut dyn VisualHost) -> bool {
        if evt.release {
            if !is_arrow_key(evt.key) {
                return false;
            }
            if evt.auto_repeat || !self.key_nudge {
                return self.key_nudge;
            }
            if host.gesture().is_some() && self.in_gesture {
                self.commit(host);
            }
            self.key_nudge = false;
            return true;
        }
        let Some(direction) = nudge_direction(evt, true) else {
            return false;
        };
        let second_shortcut = evt.alt;
        let mut direction_x = direction.x;
        let mut direction_y = direction.y;
        if evt.shift {
            direction_x /= 10.0;
            direction_y /= 10.0;
        }
        direction_x /= host.view().coeff_w();
        direction_y /= host.view().coeff_h();
        if host.gesture().is_none() {
            self.mark_edit_start();
        }
        if second_shortcut {
            self.to.x += direction_x;
            self.to.y += direction_y;
        } else {
            self.from.x += direction_x;
            self.from.y += direction_y;
        }
        self.set_visual(true, host);
        if host.gesture().is_some() {
            self.key_nudge = true;
        }
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let time = host.video_time_ms() as i32;
        if self.has_line_to_move && self.line_to_move_visibility[0] {
            draw_rect(&mut out, self.line_to_move_start, false, 5.0);
            out.named.push(NamedHandle {
                path: vec![self.line_to_move_start],
                reach: 7.0 * out.unit,
                name: 4,
                closed: false,
                filled: false,
            });
            if self.line_to_move_visibility[1] {
                let end = draw_arrow(&mut out, self.line_to_move_start, self.line_to_move_end, 6);
                out.lines.push(OverlayLine {
                    from: self.line_to_move_start,
                    to: end,
                    width: 2.0,
                    argb: out.handles.border,
                });
                draw_circle(&mut out, self.line_to_move_end, false, 6.0);
                out.named.push(NamedHandle {
                    path: vec![self.line_to_move_end],
                    reach: 8.0 * out.unit,
                    name: 5,
                    closed: false,
                    filled: false,
                });
            }
        }
        if self.has_helper_line {
            draw_helper_line(&mut out, self.helper_x, self.helper_y, host.view());
            out.named.push(NamedHandle {
                path: vec![PointF::new(self.helper_x as f32, self.helper_y as f32)],
                reach: 6.0 * out.unit,
                name: 6,
                closed: false,
                filled: false,
            });
        }
        let end = draw_arrow(&mut out, self.from, self.to, 6);
        let tmpt = (time - self.move_start) as f32;
        let tmpt1 = (self.move_end - self.move_start) as f32;
        let actime = if tmpt1 == 0.0 { 0.0 } else { tmpt / tmpt1 };
        let dist = if time < self.move_start {
            self.from
        } else if time > self.move_end {
            self.to
        } else {
            PointF::new(
                self.from.x - ((self.from.x - self.to.x) * actime),
                self.from.y - ((self.from.y - self.to.y) * actime),
            )
        };
        out.lines.push(OverlayLine {
            from: self.from,
            to: end,
            width: 2.0,
            argb: out.handles.border,
        });
        let border = out.handles.border;
        draw_cross(&mut out, dist, border);
        draw_rect(&mut out, self.from, false, 5.0);
        draw_circle(&mut out, self.to, false, 6.0);
        if !self.has_line_to_move {
            out.named.push(NamedHandle {
                path: vec![self.from, self.to],
                reach: 4.0 * out.unit,
                name: 2,
                closed: false,
                filled: false,
            });
            out.named.push(NamedHandle {
                path: vec![dist],
                reach: 8.0 * out.unit,
                name: 3,
                closed: false,
                filled: false,
            });
            out.named.push(NamedHandle {
                path: vec![self.from],
                reach: 7.0 * out.unit,
                name: 0,
                closed: false,
                filled: false,
            });
            out.named.push(NamedHandle {
                path: vec![self.to],
                reach: 8.0 * out.unit,
                name: 1,
                closed: false,
                filled: false,
            });
        }
        out
    }

    fn values(&self, host: &dyn VisualHost) -> Vec<ToolValue> {
        let from = host.view().view_to_script(self.from);
        let to = host.view().view_to_script(self.to);
        let start_time = Self::active_start(host);
        vec![
            ToolValue {
                name: "x1".to_owned(),
                label: "X".to_owned(),
                text: float_text(from.x),
                editable: true,
                group: "Start".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "y1".to_owned(),
                label: "Y".to_owned(),
                text: float_text(from.y),
                editable: true,
                group: "Start".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "t1".to_owned(),
                label: "T".to_owned(),
                text: time_text(self.move_values[4] - f64::from(start_time)),
                editable: true,
                group: "Start".to_owned(),
                unit: "ms".to_owned(),
                step: 10.0,
                ..ToolValue::default()
            },
            ToolValue {
                name: "x2".to_owned(),
                label: "X".to_owned(),
                text: float_text(to.x),
                editable: true,
                group: "End".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "y2".to_owned(),
                label: "Y".to_owned(),
                text: float_text(to.y),
                editable: true,
                group: "End".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "t2".to_owned(),
                label: "T".to_owned(),
                text: time_text(self.move_values[5] - f64::from(start_time)),
                editable: true,
                group: "End".to_owned(),
                unit: "ms".to_owned(),
                step: 10.0,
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
        if host.gesture().is_none() {
            self.value_edit = false;
        }
        let nb = name.as_bytes();
        if nb.len() != 2
            || !matches!(nb[0], b'x' | b'y' | b't')
            || !matches!(nb[1], b'1' | b'2')
            || (host.gesture().is_some() && !self.value_edit)
            || host.active_line().is_none()
        {
            return false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        if host.gesture().is_none() {
            self.mark_edit_start();
        }
        let start = nb[1] == b'1';
        if nb[0] == b't' {
            let typed = value.round() as i32;
            self.move_values[if start { 4 } else { 5 }] =
                f64::from(Self::active_start(host) + typed);
            self.typed_times[usize::from(!start)] = Some(typed);
        } else {
            let mut script = host
                .view()
                .view_to_script(if start { self.from } else { self.to });
            if nb[0] == b'x' {
                script.x = value as f32;
            } else {
                script.y = value as f32;
            }
            let view_pt = host.view().script_to_view(script);
            if start {
                self.from = view_pt;
            } else {
                self.to = view_pt;
            }
        }
        if edit == ValueEdit::Sample {
            self.set_visual(true, host);
            self.value_edit = host.gesture().is_some();
            return self.value_edit;
        }
        self.value_edit = false;
        let before = host.session().map_or(0, |s| s.revision());
        self.set_visual(true, host);
        self.set_visual(false, host);
        self.typed_times = [None, None];
        host.session().is_some_and(|s| s.revision() != before)
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        vec![ToolOption {
            name: "twoPoints".to_owned(),
            icon_role: TWO_POINTS_ICON.to_owned(),
            tooltip_key: "visual-move-two-points".to_owned(),
            checked: self.has_line_to_move,
            ..ToolOption::default()
        }]
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if name != "twoPoints" || host.gesture().is_some() {
            return false;
        }
        self.has_line_to_move = value != 0;
        host.tool_changed();
        true
    }
}
