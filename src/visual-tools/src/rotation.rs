use hikari_cmath_sys::ExactMaths;
use std::cell::Cell;

use hikari_subtitle::{Line, LineId};

use crate::script::{end_ms, start_ms};
use crate::tools::{
    Family, NamedHandle, Overlay, OverlayLine, OverlayPolygon, Pointer, PointerKind, PointerShape,
    ToolNotice, ToolOption, ToolValue, ValueEdit, VisualHost, VisualTool, family_info, parse_value,
    unit_of,
};
use crate::transform::{
    Context, FindData, TagFind, TagPattern, atof, calc_move_pos, change_clip_rotation_z,
    change_org, draw_rect, edits_translation, getfloat3, line_position, line_style, line_text,
    mouse, move_text, posn_scale, rotate_z, several_lines, to_double, utf16_to_byte_index,
};
use crate::view::{PointF, VideoView};

// MUST KILL: RAD and DEGREES use different digits of pi (matches legacy)
const RAD: f32 = 0.017_453_292;
const DEGREES: f32 = 180.0 / std::f32::consts::PI;

fn turn(degrees: f64) -> f32 {
    let t = degrees % 360.0;
    (if t < 0.0 { t + 360.0 } else { t }) as f32
}

fn in_pos(p: PointF, coeff_w: f32, coeff_h: f32, zm: PointF, zs: PointF) -> PointF {
    PointF::new(
        ((p.x / coeff_w) - zm.x) * zs.x,
        ((p.y / coeff_h) - zm.y) * zs.y,
    )
}

fn out_pos(p: PointF, coeff_w: f32, coeff_h: f32, zm: PointF, zs: PointF) -> PointF {
    PointF::new(
        ((p.x / zs.x) + zm.x) * coeff_w,
        ((p.y / zs.y) + zm.y) * coeff_h,
    )
}

fn org_offset(org: PointF, last_org: PointF, coeff_w: f32, coeff_h: f32, zs: PointF) -> PointF {
    PointF::new(
        ((org.x - last_org.x) / zs.x) * coeff_w,
        ((org.y - last_org.y) / zs.y) * coeff_h,
    )
}

struct ItemInfo {
    name: &'static str,
    icon: &'static str,
    tooltip_key: &'static str,
}

static Z_ITEMS: [ItemInfo; 3] = [
    ItemInfo {
        name: "twoPoints",
        icon: "two-points",
        tooltip_key: "visual-rotation-z-two-points",
    },
    ItemInfo {
        name: "changeAll",
        icon: "tool-scale-rotation",
        tooltip_key: "visual-rotation-z-change-all",
    },
    ItemInfo {
        name: "preserveProportions",
        icon: "resample",
        tooltip_key: "visual-rotation-z-preserve-proportions",
    },
];

#[derive(Clone, Debug)]
pub struct RotationZTool {
    toggle: [bool; 3],
    coeff_w: f32,
    coeff_h: f32,
    zoom_move: PointF,
    zoom_scale: PointF,
    from: Cell<PointF>,
    to: Cell<PointF>,
    lastmove: PointF,
    move_values: Cell<[f64; 7]>,
    oldtime: Cell<i32>,
    start: i32,
    end: i32,
    replace_tags_in_cursor_position: bool,
    current_line_text: String,
    find: TagFind,
    editor_text: String,
    editor_is_translation: bool,
    editing: Option<LineId>,
    is_org: bool,
    org: Cell<PointF>,
    last_org: PointF,
    two_points: [PointF; 2],
    diffs: PointF,
    last_angle: f32,
    has_two_points: bool,
    hover: [bool; 2],
    visibility: [bool; 2],
    preserve_proportions: bool,
    change_all_tags: bool,
    isfirst: bool,
    grabbed: i32,
    value_edit: bool,
    typed_angle: Option<f32>,
}

impl Default for RotationZTool {
    fn default() -> Self {
        Self {
            toggle: [false, false, false],
            coeff_w: 1.0,
            coeff_h: 1.0,
            zoom_move: PointF::new(0.0, 0.0),
            zoom_scale: PointF::new(1.0, 1.0),
            from: Cell::new(PointF::default()),
            to: Cell::new(PointF::default()),
            lastmove: PointF::default(),
            move_values: Cell::new([0.0; 7]),
            oldtime: Cell::new(0),
            start: 0,
            end: 0,
            replace_tags_in_cursor_position: true,
            current_line_text: String::new(),
            find: TagFind::default(),
            editor_text: String::new(),
            editor_is_translation: false,
            editing: None,
            is_org: false,
            org: Cell::new(PointF::default()),
            last_org: PointF::default(),
            two_points: [PointF::default(); 2],
            diffs: PointF::default(),
            last_angle: 0.0,
            has_two_points: false,
            hover: [false, false],
            visibility: [false, false],
            preserve_proportions: false,
            change_all_tags: false,
            isfirst: true,
            grabbed: -1,
            value_edit: false,
            typed_angle: None,
        }
    }
}

impl RotationZTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn toggled(&self) -> i32 {
        let mut result = 0;
        for (i, &on) in self.toggle.iter().enumerate() {
            if on {
                result |= 1 << i;
            }
        }
        result
    }

    pub fn set_toggled(&mut self, bits: i32, host: Option<&mut dyn VisualHost>) {
        for (i, slot) in self.toggle.iter_mut().enumerate() {
            *slot = (bits & (1 << i)) != 0;
        }
        if let Some(h) = host {
            let tv = self.toggled();
            self.change_tool(tv, false, h);
        }
    }

    pub fn from(&self) -> PointF {
        self.from.get()
    }

    pub fn to(&self) -> PointF {
        self.to.get()
    }

    pub fn org(&self) -> PointF {
        self.org.get()
    }

    pub const fn lastmove(&self) -> PointF {
        self.lastmove
    }

    pub const fn last_angle(&self) -> f32 {
        self.last_angle
    }

    pub const fn has_two_points(&self) -> bool {
        self.has_two_points
    }

    pub const fn two_points(&self) -> &[PointF; 2] {
        &self.two_points
    }

    pub const fn visibility(&self) -> [bool; 2] {
        self.visibility
    }

    pub const fn editor_caret(&self) -> (isize, isize) {
        self.find.selection()
    }

    fn take_view(&mut self, view: &VideoView) {
        self.coeff_w = view.coeff_w();
        self.coeff_h = view.coeff_h();
        self.zoom_move = view.zoom_move();
        self.zoom_scale = view.zoom_scale();
    }

    fn change_tool(&mut self, tool: i32, block_set_cur_visual: bool, host: &mut dyn VisualHost) {
        let two_points_tool = (tool & 1) != 0;
        let old_change_all = self.change_all_tags;
        self.change_all_tags = (tool & 2) != 0;
        self.replace_tags_in_cursor_position = !self.change_all_tags;
        self.preserve_proportions = (tool & 4) != 0;
        let two_points_changed = two_points_tool != self.has_two_points;
        if two_points_changed {
            self.has_two_points = two_points_tool;
            self.visibility = [false, false];
        }
        if old_change_all != self.change_all_tags {
            if !block_set_cur_visual {
                self.set_cur_visual(host);
                host.tool_changed();
            }
        } else if two_points_changed && !block_set_cur_visual {
            host.tool_changed();
        }
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost) {
        let ctx = Context::from_host(host, true);
        let mut mv = self.move_values.get();
        let mut linepos = posn_scale(
            &ctx,
            &mut self.find,
            !self.replace_tags_in_cursor_position,
            None,
            None,
            Some(&mut mv),
        );
        if mv[6] > 3.0 {
            linepos = calc_move_pos(&ctx, &mut mv, self.start, self.end);
        }
        self.move_values.set(mv);
        let from = in_pos(
            linepos,
            self.coeff_w,
            self.coeff_h,
            self.zoom_move,
            self.zoom_scale,
        );
        self.from.set(from);
        let lastfrz = f64::from(self.lastmove.y);
        self.lastmove = PointF::new(0.0, 0.0);
        let search_text = if self.current_line_text.is_empty() {
            ctx.editor_text.as_str()
        } else {
            self.current_line_text.as_str()
        };
        if self.find.find_tag(
            TagPattern::FrzOpt,
            search_text,
            i32::from(self.change_all_tags),
        ) {
            let result = self.find.get_double().unwrap_or(0.0);
            self.lastmove.y = result as f32;
            self.lastmove.x += self.lastmove.y;
        } else {
            let style = line_style(
                &ctx,
                ctx.active.as_ref().map_or(&[][..], |a| a.style.as_slice()),
            );
            let result = to_double(&String::from_utf8_lossy(&style.angle)).unwrap_or(0.0);
            self.lastmove.y = result as f32;
            self.lastmove.x += self.lastmove.y;
        }
        let org = if self.find.find_tag(TagPattern::OrgOpen, search_text, 0)
            && let Some((orx, ory)) = self.find.get_two_value_double()
        {
            in_pos(
                PointF::new(orx as f32, ory as f32),
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            )
        } else {
            from
        };
        self.org.set(org);
        self.to.set(org);
        if self.has_two_points && (lastfrz - f64::from(self.lastmove.y)).abs() > 0.01 {
            self.visibility = [false, false];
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
            .begin_gesture(
                targets.clone(),
                family_info(Family::RotationZ).history.to_owned(),
            )
            .is_err()
        {
            return false;
        }
        let several = several_lines(&targets, host.active_line());
        self.find.set_several_lines(several);
        self.editing = None;
        if !several {
            let ctx = Context::from_host(host, true);
            self.editing = Some(targets[0]);
            self.editor_text = ctx.editor_text;
            self.editor_is_translation = ctx.editor_is_translation;
            let (sel_from, sel_to) = host.editor_selection();
            self.find.set_selection(sel_from as isize, sel_to as isize);
        }
        true
    }

    fn finish_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if let Some(g) = host.gesture()
            && !g.changes_any_line()
        {
            host.cancel_gesture();
        }
        let committed = host.gesture().is_none() || host.commit_gesture().is_ok();
        self.editing = None;
        if !committed {
            self.reset(host);
        }
        committed
    }

    fn set_visual(&mut self, dummy: bool, host: &mut dyn VisualHost) {
        if host.gesture().is_none() {
            return;
        }
        if self.editing.is_none() {
            let mut updates = Vec::new();
            let mut notices = Vec::new();
            {
                let ctx = Context::from_host(host, true);
                let g = host.gesture().unwrap();
                let targets = g.targets().to_vec();
                let mut log = |n: ToolNotice| notices.push(n);
                for id in targets {
                    let Some(line) = g.before(id) else {
                        continue;
                    };
                    let mut txt = line_text(ctx.document, line);
                    self.change_visual_line(&mut txt, line, &ctx, &mut log);
                    let tl = edits_translation(ctx.document, line);
                    updates.push((id, txt.into_bytes(), tl));
                }
            }
            for n in notices {
                host.log(n);
            }
            if let Some(g) = host.gesture_mut() {
                for (id, bytes, tl) in updates {
                    g.stage(id, bytes, tl);
                }
            }
            if !dummy {
                let _ = self.finish_edit(host);
            }
        } else if dummy {
            let mut txt = if self.replace_tags_in_cursor_position {
                self.editor_text.clone()
            } else {
                self.current_line_text.clone()
            };
            let pos = self.change_visual_editor(&mut txt);
            self.editor_text = txt.clone();
            self.find.set_selection(pos.0, pos.0);
            let editing_id = self.editing.unwrap();
            let tl = self.editor_is_translation;
            if let Some(g) = host.gesture_mut() {
                g.stage(editing_id, txt.into_bytes(), tl);
            }
        } else {
            let written = self.editor_text.clone();
            let (sel_from, sel_to) = self.find.selection();
            if self.finish_edit(host) {
                self.current_line_text = written;
                self.find.set_selection(sel_from, sel_to);
                host.set_editor_selection(sel_from.max(0) as usize, sel_to.max(0) as usize);
            }
        }
        host.tool_changed();
    }

    fn current_angle(&self) -> f32 {
        let angle = if let Some(typed) = self.typed_angle {
            typed
        } else if self.has_two_points {
            let a = (self.two_points[0].y - self.two_points[1].y)
                .exact_atan2(self.two_points[0].x - self.two_points[1].x)
                * DEGREES;
            -a + 180.0
        } else {
            let org = self.org.get();
            let to = self.to.get();
            self.lastmove.x - (org.y - to.y).exact_atan2(org.x - to.x) * DEGREES
        };
        (angle + 360.0) % 360.0
    }

    fn change_visual_line(
        &mut self,
        text: &mut String,
        dial: &Line,
        ctx: &Context<'_>,
        log: &mut dyn FnMut(ToolNotice),
    ) {
        if self.has_two_points
            && self.typed_angle.is_none()
            && !self.is_org
            && (!self.visibility[0] || !self.visibility[1])
        {
            return;
        }
        if self.is_org {
            let d = org_offset(
                self.org.get(),
                self.last_org,
                self.coeff_w,
                self.coeff_h,
                self.zoom_scale,
            );
            change_org(ctx, &mut self.find, text, dial, d.x, d.y, log);
            return;
        }
        let angle = self.current_angle();
        if self.change_all_tags {
            if self.preserve_proportions {
                let pos_rotation_angle = self.last_angle - angle;
                let lp = line_position(ctx, dial, log);
                let mut pos = lp.pos;
                let mut orgpivot = out_pos(
                    self.org.get(),
                    self.coeff_w,
                    self.coeff_h,
                    self.zoom_move,
                    self.zoom_scale,
                );
                if self.find.find_tag(TagPattern::OrgOpen, &ctx.editor_text, 0)
                    && let Some((orx, ory)) = self.find.get_two_value_double()
                {
                    orgpivot = PointF::new(orx as f32, ory as f32);
                }
                let s = (pos_rotation_angle * RAD).exact_sin();
                let c = (pos_rotation_angle * RAD).exact_cos();
                pos = rotate_z(pos, s, c, orgpivot);
                let mv = self.move_values.get();
                let mut posstr = if mv[6] > 2.0
                    && let Some(ref active) = ctx.active
                {
                    move_text(pos, &mv, start_ms(active))
                } else {
                    format!("\\pos({},{})", getfloat3(pos.x), getfloat3(pos.y))
                };
                if lp.put_in_bracket {
                    posstr = format!("{{{posstr}}}");
                }
                let at = utf16_to_byte_index(text, lp.text_x.max(0) as usize);
                let end = utf16_to_byte_index(text, (lp.text_x + lp.text_y).max(0) as usize);
                text.replace_range(at..end, &posstr);
                change_clip_rotation_z(&mut self.find, text, orgpivot, s, c);
            }
            let last_angle = self.last_angle;
            let mut isfirst = self.isfirst;
            let mut lastmove_y = self.lastmove.y;
            self.find.replace_all(
                TagPattern::NumberTag("frz"),
                "frz",
                text,
                |data: &FindData, result: &mut String| {
                    let oldangle = if data.finding.is_empty() {
                        0.0
                    } else {
                        atof(&data.finding) as f32
                    };
                    let mut newangle = oldangle - (last_angle - angle);
                    newangle = (newangle + 360.0) % 360.0;
                    if isfirst {
                        lastmove_y = newangle;
                        isfirst = false;
                    }
                    *result = getfloat3(newangle);
                },
                true,
            );
            self.isfirst = isfirst;
            self.lastmove.y = lastmove_y;
        } else {
            self.lastmove.y = angle;
            let tag = format!("\\frz{}", getfloat3(angle));
            self.find.find_tag(TagPattern::FrzOpt, text, 1);
            self.find.replace(&tag, text);
        }
    }

    fn change_visual_editor(&mut self, text: &mut String) -> (isize, isize) {
        if self.has_two_points
            && self.typed_angle.is_none()
            && !self.is_org
            && (!self.visibility[0] || !self.visibility[1])
        {
            return (0, 0);
        }
        if self.is_org {
            self.find.find_tag(TagPattern::OrgClosed, text, 1);
            let o = out_pos(
                self.org.get(),
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            );
            let tag = format!("\\org({},{})", getfloat3(o.x), getfloat3(o.y));
            self.find.replace(&tag, text);
            return self.find.position_in_text();
        }
        let angle = self.current_angle();
        if self.change_all_tags {
            let last_angle = self.last_angle;
            let mut isfirst = self.isfirst;
            let mut lastmove_y = self.lastmove.y;
            self.find.replace_all(
                TagPattern::NumberTag("frz"),
                "frz",
                text,
                |data: &FindData, result: &mut String| {
                    let mut newangle = angle;
                    if !data.finding.is_empty() {
                        let oldangle = atof(&data.finding) as f32;
                        newangle = oldangle - (last_angle - angle);
                        newangle = (newangle + 360.0) % 360.0;
                    }
                    if isfirst {
                        lastmove_y = newangle;
                        isfirst = false;
                    }
                    *result = getfloat3(newangle);
                },
                true,
            );
            self.isfirst = isfirst;
            self.lastmove.y = lastmove_y;
            self.find.find_tag(TagPattern::FrzOpt, text, 0);
        } else {
            self.lastmove.y = angle;
            let tag = format!("\\frz{}", getfloat3(angle));
            self.find.find_tag(TagPattern::FrzOpt, text, 0);
            self.find.replace(&tag, text);
        }
        self.find.position_in_text()
    }
}

impl VisualTool for RotationZTool {
    fn family(&self) -> Family {
        Family::RotationZ
    }

    fn keeps_state_after_commit(&self) -> bool {
        true
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        let keep = self.toggle;
        *self = Self::default();
        self.toggle = keep;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        if self.value_edit {
            self.value_edit = false;
            self.is_org = false;
        }
        self.typed_angle = None;
        let view = host.view().clone();
        self.take_view(&view);
        {
            let ctx = Context::from_host(host, true);
            if let Some(ref active) = ctx.active {
                self.start = start_ms(active);
                self.end = end_ms(active);
            }
            self.current_line_text = ctx.editor_text;
        }
        self.find
            .set_several_lines(several_lines(&host.batch_targets(), host.active_line()));
        let (sel_from, sel_to) = host.editor_selection();
        self.find.set_selection(sel_from as isize, sel_to as isize);
        let tv = self.toggled();
        self.change_tool(tv, true, host);
        self.set_cur_visual(host);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        if event.kind == PointerKind::Wheel {
            return;
        }
        let view = host.view().clone();
        self.take_view(&view);
        let e = mouse(event);
        let x = e.x as f32;
        let y = e.y as f32;
        let point_catch = 5.0 * unit_of(host);
        if e.click {
            let _ = self.begin_edit(host);
        }

        if e.button_up {
            self.set_visual(false, host);
            let org = self.org.get();
            self.to.set(org);
            if self.is_org {
                self.lastmove.x = (org.y - y).exact_atan2(org.x - x) * DEGREES;
                self.lastmove.x += self.lastmove.y;
            }
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
            self.is_org = false;
            self.grabbed = -1;
            host.tool_changed();
        }
        if self.has_two_points && e.moving {
            if (self.two_points[0].x - x).abs() < point_catch
                && (self.two_points[0].y - y).abs() < point_catch
            {
                self.hover[0] = true;
                host.tool_changed();
            } else if (self.two_points[1].x - x).abs() < point_catch
                && (self.two_points[1].y - y).abs() < point_catch
            {
                self.hover[1] = true;
                host.tool_changed();
            } else if self.hover[0] || self.hover[1] {
                self.hover = [false, false];
                host.tool_changed();
            }
        }
        if e.click {
            if self.has_two_points {
                if !self.visibility[0] {
                    self.visibility[0] = true;
                    self.two_points[0] = PointF::new(x, y);
                    host.tool_changed();
                    return;
                } else if (self.two_points[0].x - x).abs() < point_catch
                    && (self.two_points[0].y - y).abs() < point_catch
                {
                    self.diffs = PointF::new(self.two_points[0].x - x, self.two_points[0].y - y);
                    self.grabbed = 0;
                } else if !self.visibility[1] {
                    self.visibility[1] = true;
                    self.two_points[1] = PointF::new(x, y);
                } else if (self.two_points[1].x - x).abs() < point_catch
                    && (self.two_points[1].y - y).abs() < point_catch
                {
                    self.diffs = PointF::new(self.two_points[1].x - x, self.two_points[1].y - y);
                    self.grabbed = 1;
                } else {
                    return;
                }
                if self.change_all_tags {
                    self.last_angle = self.lastmove.y;
                }
                self.isfirst = true;
                host.set_pointer_shape(PointerShape::Sizing);
                self.set_visual(true, host);
            } else {
                host.set_pointer_shape(PointerShape::Sizing);
                let org = self.org.get();
                if (org.x - x).abs() < point_catch && (org.y - y).abs() < point_catch {
                    self.is_org = true;
                    self.last_org = org;
                    self.diffs = PointF::new(org.x - x, org.y - y);
                    return;
                }
                self.lastmove.x = (org.y - y).exact_atan2(org.x - x) * DEGREES;
                self.lastmove.x += self.lastmove.y;
                if self.change_all_tags {
                    self.last_angle = self.lastmove.y;
                }
            }
        } else if e.holding {
            self.isfirst = true;
            if self.has_two_points {
                if self.grabbed != -1 {
                    self.two_points[self.grabbed as usize] =
                        PointF::new(x + self.diffs.x, y + self.diffs.y);
                    self.set_visual(true, host);
                }
            } else {
                if self.is_org {
                    self.org
                        .set(PointF::new(x + self.diffs.x, y + self.diffs.y));
                    self.set_visual(true, host);
                    return;
                }
                self.to.set(PointF::new(x, y));
                self.set_visual(true, host);
            }
        }
    }

    fn has_pending(&self) -> bool {
        self.has_two_points && self.visibility[0] && !self.visibility[1]
    }

    fn cancel_pending(&mut self, host: &mut dyn VisualHost) -> bool {
        if !self.has_pending() {
            return false;
        }
        self.visibility[0] = false;
        self.hover = [false, false];
        host.tool_changed();
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let u = out.unit;
        if self.has_two_points {
            if self.visibility[1] {
                out.lines.push(OverlayLine {
                    from: self.two_points[0],
                    to: self.two_points[1],
                    width: 2.0,
                    argb: out.handles.border,
                });
                draw_rect(&mut out, self.two_points[1], self.hover[1], 4.0);
                out.named.push(NamedHandle {
                    path: vec![self.two_points[1]],
                    reach: 6.0 * u,
                    name: 3,
                    closed: false,
                    filled: false,
                });
            }
            if self.visibility[0] {
                draw_rect(&mut out, self.two_points[0], self.hover[0], 4.0);
                out.named.push(NamedHandle {
                    path: vec![self.two_points[0]],
                    reach: 6.0 * u,
                    name: 2,
                    closed: false,
                    filled: false,
                });
            }
            return out;
        }
        let time = host.video_time_ms() as i32;
        let mut mv = self.move_values.get();
        if time != self.oldtime.get() && mv[6] > 3.0 {
            let no_org = self.org.get() == self.from.get();
            let ctx = Context::from_host(host, true);
            let f = calc_move_pos(&ctx, &mut mv, self.start, self.end);
            self.move_values.set(mv);
            let f = in_pos(
                f,
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            );
            self.from.set(f);
            self.to.set(f);
            if no_org {
                self.org.set(f);
            } else {
                self.to.set(self.org.get());
            }
        }
        self.oldtime.set(time);
        let org = self.org.get();
        let from = self.from.get();
        let dx = (org.x - from.x).abs();
        let dy = (org.y - from.y).abs();
        let radius = (dx * dx + dy * dy).sqrt() + 40.0 * u;

        let mut outer = Vec::with_capacity(181);
        let mut inner = Vec::with_capacity(181);
        for j in 0..181 {
            let a = (j * 2) as f32 * RAD;
            outer.push(PointF::new(
                org.x + ((radius + 10.0 * u) * a.exact_sin()),
                org.y + ((radius + 10.0 * u) * a.exact_cos()),
            ));
            inner.push(PointF::new(
                org.x + (radius * a.exact_sin()),
                org.y + (radius * a.exact_cos()),
            ));
        }
        let mut band_path = Vec::with_capacity(outer.len());
        for (o, i) in outer.iter().zip(&inner) {
            band_path.push(PointF::new((o.x + i.x) / 2.0, (o.y + i.y) / 2.0));
        }
        out.named.push(NamedHandle {
            path: band_path,
            reach: 6.0 * u,
            name: 1,
            closed: true,
            filled: false,
        });
        let mut ring_points = outer.clone();
        ring_points.extend(inner.iter().rev().copied());
        out.polygons.push(OverlayPolygon {
            points: ring_points,
            fill: 0xAA12_1150,
            border: 0,
            more: Vec::new(),
            above: false,
        });
        for j in 0..180 {
            out.lines.push(OverlayLine {
                from: outer[j],
                to: outer[j + 1],
                width: 1.0,
                argb: 0xAAFF_0000,
            });
            out.lines.push(OverlayLine {
                from: inner[j],
                to: inner[j + 1],
                width: 1.0,
                argb: 0xAAFF_0000,
            });
        }
        let border = out.handles.border;
        if radius != 0.0 {
            let xx1 = org.x + ((radius - 40.0 * u) * (self.lastmove.y * RAD).exact_sin());
            let yy1 = org.y + ((radius - 40.0 * u) * (self.lastmove.y * RAD).exact_cos());
            let xx2 = xx1 + (radius * ((self.lastmove.y + 90.0) * RAD).exact_sin());
            let yy2 = yy1 + (radius * ((self.lastmove.y + 90.0) * RAD).exact_cos());
            let xx3 = xx1 + (radius * ((self.lastmove.y - 90.0) * RAD).exact_sin());
            let yy3 = yy1 + (radius * ((self.lastmove.y - 90.0) * RAD).exact_cos());
            out.lines.push(OverlayLine {
                from: PointF::new(xx1 - 5.0 * u, yy1),
                to: PointF::new(xx1 + 5.0 * u, yy1),
                width: 10.0,
                argb: 0xAAFF_0000,
            });
            out.lines.push(OverlayLine {
                from: org,
                to: PointF::new(xx1, yy1),
                width: 2.0,
                argb: border,
            });
            out.lines.push(OverlayLine {
                from: PointF::new(xx2, yy2),
                to: PointF::new(xx3, yy3),
                width: 2.0,
                argb: border,
            });
            out.named.push(NamedHandle {
                path: vec![org, PointF::new(xx1, yy1)],
                reach: 4.0 * u,
                name: 1,
                closed: false,
                filled: false,
            });
            out.named.push(NamedHandle {
                path: vec![PointF::new(xx2, yy2), PointF::new(xx3, yy3)],
                reach: 4.0 * u,
                name: 1,
                closed: false,
                filled: false,
            });
        }
        out.lines.push(OverlayLine {
            from: PointF::new(org.x - 10.0 * u, org.y),
            to: PointF::new(org.x + 10.0 * u, org.y),
            width: 2.0,
            argb: border,
        });
        out.lines.push(OverlayLine {
            from: PointF::new(org.x, org.y - 10.0 * u),
            to: PointF::new(org.x, org.y + 10.0 * u),
            width: 2.0,
            argb: border,
        });
        out.lines.push(OverlayLine {
            from: org,
            to: self.to.get(),
            width: 2.0,
            argb: border,
        });
        out.named.push(NamedHandle {
            path: vec![org],
            reach: 8.0 * u,
            name: 0,
            closed: false,
            filled: false,
        });
        out
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        let o = out_pos(
            self.org.get(),
            self.coeff_w,
            self.coeff_h,
            self.zoom_move,
            self.zoom_scale,
        );
        vec![
            ToolValue {
                name: "frz".to_owned(),
                label: "Z".to_owned(),
                text: getfloat3(self.lastmove.y),
                editable: true,
                unit: "\u{00b0}".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "orgx".to_owned(),
                label: "X".to_owned(),
                text: getfloat3(o.x),
                editable: true,
                group: "Origin".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "orgy".to_owned(),
                label: "Y".to_owned(),
                text: getfloat3(o.y),
                editable: true,
                group: "Origin".to_owned(),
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
            self.typed_angle = None;
        }
        if !matches!(name, "frz" | "orgx" | "orgy")
            || (host.gesture().is_some() && !self.value_edit)
        {
            return false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        let view = host.view().clone();
        self.take_view(&view);
        let first = host.gesture().is_none();
        if !self.begin_edit(host) {
            return false;
        }
        if name == "frz" {
            if first {
                self.is_org = false;
                if self.change_all_tags {
                    self.last_angle = self.lastmove.y;
                }
            }
            self.isfirst = true;
            self.typed_angle = Some(turn(value));
        } else {
            if first {
                self.is_org = true;
                self.last_org = self.org.get();
            }
            let mut o = out_pos(
                self.org.get(),
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            );
            if name == "orgx" {
                o.x = value as f32;
            } else {
                o.y = value as f32;
            }
            self.org.set(in_pos(
                o,
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            ));
        }
        self.set_visual(true, host);
        if edit == ValueEdit::Sample {
            self.value_edit = host.gesture().is_some();
            return self.value_edit;
        }
        self.value_edit = false;
        let before = host.session().map_or(0, |s| s.revision());
        self.set_visual(false, host);
        self.typed_angle = None;
        self.to.set(self.org.get());
        self.is_org = false;
        if host.batch_targets().len() > 1 {
            let points = self.visibility;
            self.reset(host);
            self.visibility = points;
        }
        host.tool_changed();
        host.session().is_some_and(|s| s.revision() != before)
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        let mut out = Vec::with_capacity(3);
        for (elem, info) in Z_ITEMS.iter().enumerate() {
            out.push(ToolOption {
                name: info.name.to_owned(),
                icon_role: info.icon.to_owned(),
                tooltip_key: info.tooltip_key.to_owned(),
                checked: self.toggle[elem],
                enabled: !(elem == 1 && self.toggle[2]),
                group: if elem > 0 { "Tags" } else { "" }.to_owned(),
                ..ToolOption::default()
            });
        }
        out
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        let Some(elem) = Z_ITEMS.iter().position(|o| o.name == name) else {
            return false;
        };
        let grayed = elem == 1 && self.toggle[2];
        if grayed || self.toggle[elem] == (value != 0) {
            return false;
        }
        self.toggle[elem] = !self.toggle[elem];
        if elem == 2 && self.toggle[elem] {
            self.toggle[1] = true;
        }
        let tv = self.toggled();
        self.change_tool(tv, false, host);
        true
    }
}

#[derive(Clone, Debug)]
pub struct RotationXYTool {
    toggled: i32,
    coeff_w: f32,
    coeff_h: f32,
    zoom_move: PointF,
    zoom_scale: PointF,
    from: Cell<PointF>,
    to: Cell<PointF>,
    firstmove: PointF,
    lastmove: PointF,
    move_values: Cell<[f64; 7]>,
    oldtime: Cell<i32>,
    start: i32,
    end: i32,
    replace_tags_in_cursor_position: bool,
    current_line_text: String,
    find: TagFind,
    editor_text: String,
    editor_is_translation: bool,
    editing: Option<LineId>,
    is_org: bool,
    angle: PointF,
    old_angle: PointF,
    org: Cell<PointF>,
    last_org: PointF,
    // MUST KILL: kind magic ints: 0 \fry, 1 \frx, 2 both
    kind: i32,
    an: i32,
    diffs_x: i32,
    diffs_y: i32,
    change_all_tags: bool,
    value_edit: bool,
}

impl Default for RotationXYTool {
    fn default() -> Self {
        Self {
            toggled: -1,
            coeff_w: 1.0,
            coeff_h: 1.0,
            zoom_move: PointF::new(0.0, 0.0),
            zoom_scale: PointF::new(1.0, 1.0),
            from: Cell::new(PointF::default()),
            to: Cell::new(PointF::default()),
            firstmove: PointF::default(),
            lastmove: PointF::default(),
            move_values: Cell::new([0.0; 7]),
            oldtime: Cell::new(0),
            start: 0,
            end: 0,
            replace_tags_in_cursor_position: true,
            current_line_text: String::new(),
            find: TagFind::default(),
            editor_text: String::new(),
            editor_is_translation: false,
            editing: None,
            is_org: false,
            angle: PointF::default(),
            old_angle: PointF::default(),
            org: Cell::new(PointF::default()),
            last_org: PointF::default(),
            kind: 0,
            an: 2,
            diffs_x: 0,
            diffs_y: 0,
            change_all_tags: false,
            value_edit: false,
        }
    }
}

impl RotationXYTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn toggled(&self) -> i32 {
        self.toggled
    }

    pub fn set_toggled(&mut self, toggled: i32, host: Option<&mut dyn VisualHost>) {
        self.toggled = toggled;
        if let Some(h) = host {
            self.change_tool(self.toggled, false, h);
        }
    }

    pub fn from(&self) -> PointF {
        self.from.get()
    }

    pub fn to(&self) -> PointF {
        self.to.get()
    }

    pub const fn firstmove(&self) -> PointF {
        self.firstmove
    }

    pub const fn kind(&self) -> i32 {
        self.kind
    }

    pub const fn an(&self) -> i32 {
        self.an
    }

    pub fn org(&self) -> PointF {
        self.org.get()
    }

    pub const fn angle(&self) -> PointF {
        self.angle
    }

    pub const fn old_angle(&self) -> PointF {
        self.old_angle
    }

    pub const fn editor_caret(&self) -> (isize, isize) {
        self.find.selection()
    }

    fn take_view(&mut self, view: &VideoView) {
        self.coeff_w = view.coeff_w();
        self.coeff_h = view.coeff_h();
        self.zoom_move = view.zoom_move();
        self.zoom_scale = view.zoom_scale();
    }

    fn change_tool(&mut self, tool: i32, block_set_cur_visual: bool, host: &mut dyn VisualHost) {
        let old_change_all = self.change_all_tags;
        self.change_all_tags = tool == 0;
        self.replace_tags_in_cursor_position = !self.change_all_tags;
        if old_change_all != self.change_all_tags {
            if !block_set_cur_visual {
                self.set_cur_visual(host);
            }
            host.tool_changed();
        }
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost) {
        let ctx = Context::from_host(host, true);
        let mut mv = self.move_values.get();
        let mut linepos = posn_scale(
            &ctx,
            &mut self.find,
            !self.replace_tags_in_cursor_position,
            None,
            Some(&mut self.an),
            Some(&mut mv),
        );
        if mv[6] > 3.0 {
            linepos = calc_move_pos(&ctx, &mut mv, self.start, self.end);
        }
        self.move_values.set(mv);
        let from = in_pos(
            linepos,
            self.coeff_w,
            self.coeff_h,
            self.zoom_move,
            self.zoom_scale,
        );
        self.from.set(from);
        self.to.set(from);
        self.old_angle = PointF::new(0.0, 0.0);
        let text = if self.current_line_text.is_empty() {
            ctx.editor_text.as_str()
        } else {
            self.current_line_text.as_str()
        };
        let mode = i32::from(self.change_all_tags);
        if self.find.find_tag(TagPattern::NumberTag("frx"), text, mode) {
            self.old_angle.y = self.find.get_double().unwrap_or(0.0) as f32;
        }
        if self.find.find_tag(TagPattern::NumberTag("fry"), text, mode) {
            self.old_angle.x = self.find.get_double().unwrap_or(0.0) as f32;
        }
        let org = if self.find.find_tag(TagPattern::OrgOpen, text, 0)
            && let Some((orx, ory)) = self.find.get_two_value_double()
        {
            in_pos(
                PointF::new(orx as f32, ory as f32),
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            )
        } else {
            from
        };
        self.org.set(org);
        self.firstmove = from;
        self.angle = self.old_angle;
        self.lastmove = org;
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
            .begin_gesture(
                targets.clone(),
                family_info(Family::RotationXY).history.to_owned(),
            )
            .is_err()
        {
            return false;
        }
        let several = several_lines(&targets, host.active_line());
        self.find.set_several_lines(several);
        self.editing = None;
        if !several {
            let ctx = Context::from_host(host, true);
            self.editing = Some(targets[0]);
            self.editor_text = ctx.editor_text;
            self.editor_is_translation = ctx.editor_is_translation;
            let (sel_from, sel_to) = host.editor_selection();
            self.find.set_selection(sel_from as isize, sel_to as isize);
        }
        true
    }

    fn finish_edit(&mut self, host: &mut dyn VisualHost) -> bool {
        if let Some(g) = host.gesture()
            && !g.changes_any_line()
        {
            host.cancel_gesture();
        }
        let committed = host.gesture().is_none() || host.commit_gesture().is_ok();
        self.editing = None;
        if !committed {
            self.reset(host);
        }
        committed
    }

    fn set_visual(&mut self, dummy: bool, host: &mut dyn VisualHost) {
        if host.gesture().is_none() {
            return;
        }
        if self.editing.is_none() {
            let mut updates = Vec::new();
            let mut notices = Vec::new();
            {
                let ctx = Context::from_host(host, true);
                let g = host.gesture().unwrap();
                let targets = g.targets().to_vec();
                let mut log = |n: ToolNotice| notices.push(n);
                for id in targets {
                    let Some(line) = g.before(id) else {
                        continue;
                    };
                    let mut txt = line_text(ctx.document, line);
                    self.change_visual_line(&mut txt, line, &ctx, &mut log);
                    let tl = edits_translation(ctx.document, line);
                    updates.push((id, txt.into_bytes(), tl));
                }
            }
            for n in notices {
                host.log(n);
            }
            if let Some(g) = host.gesture_mut() {
                for (id, bytes, tl) in updates {
                    g.stage(id, bytes, tl);
                }
            }
            if !dummy {
                let _ = self.finish_edit(host);
            }
        } else if dummy {
            let mut txt = if self.replace_tags_in_cursor_position {
                self.editor_text.clone()
            } else {
                self.current_line_text.clone()
            };
            let pos = self.change_visual_editor(&mut txt);
            self.editor_text = txt.clone();
            self.find.set_selection(pos.0, pos.0);
            let editing_id = self.editing.unwrap();
            let tl = self.editor_is_translation;
            if let Some(g) = host.gesture_mut() {
                g.stage(editing_id, txt.into_bytes(), tl);
            }
        } else {
            let written = self.editor_text.clone();
            let (sel_from, sel_to) = self.find.selection();
            if self.finish_edit(host) {
                self.current_line_text = written;
                self.find.set_selection(sel_from, sel_to);
                host.set_editor_selection(sel_from.max(0) as usize, sel_to.max(0) as usize);
            }
        }
        host.tool_changed();
    }

    fn change_visual_line(
        &mut self,
        text: &mut String,
        dial: &Line,
        ctx: &Context<'_>,
        log: &mut dyn FnMut(ToolNotice),
    ) {
        if self.is_org {
            let d = org_offset(
                self.org.get(),
                self.last_org,
                self.coeff_w,
                self.coeff_h,
                self.zoom_scale,
            );
            change_org(ctx, &mut self.find, text, dial, d.x, d.y, log);
            return;
        }
        let to = self.to.get();
        let firstmove = self.firstmove;
        let old_angle = self.old_angle;
        if self.kind != 1 {
            if self.change_all_tags {
                let mut angle_x = self.angle.x;
                self.find.replace_all(
                    TagPattern::NumberTag("fry"),
                    "fry",
                    text,
                    |data: &FindData, result: &mut String| {
                        let old = if data.finding.is_empty() {
                            old_angle.x
                        } else {
                            atof(&data.finding) as f32
                        };
                        angle_x = ((to.x - firstmove.x) + old + 360.0) % 360.0;
                        *result = getfloat3(angle_x);
                    },
                    true,
                );
                self.angle.x = angle_x;
            } else {
                self.angle.x = ((to.x - firstmove.x) + old_angle.x + 360.0) % 360.0;
                let tag = format!("\\fry{}", getfloat3(self.angle.x));
                self.find.find_tag(TagPattern::NumberTag("fry"), text, 1);
                self.find.replace(&tag, text);
            }
        }
        if self.kind != 0 {
            if self.change_all_tags {
                let mut angle_y = self.angle.y;
                self.find.replace_all(
                    TagPattern::NumberTag("frx"),
                    "frx",
                    text,
                    |data: &FindData, result: &mut String| {
                        let old = if data.finding.is_empty() {
                            old_angle.y
                        } else {
                            atof(&data.finding) as f32
                        };
                        let angy = (to.y - firstmove.y) - old;
                        angle_y = ((-angy) + 360.0) % 360.0;
                        *result = getfloat3(angle_y);
                    },
                    true,
                );
                self.angle.y = angle_y;
            } else {
                let angy = (to.y - firstmove.y) - old_angle.y;
                self.angle.y = ((-angy) + 360.0) % 360.0;
                let tag = format!("\\frx{}", getfloat3(self.angle.y));
                self.find.find_tag(TagPattern::NumberTag("frx"), text, 1);
                self.find.replace(&tag, text);
            }
        }
    }

    fn change_visual_editor(&mut self, text: &mut String) -> (isize, isize) {
        if self.is_org {
            self.find.find_tag(TagPattern::OrgClosed, text, 1);
            let o = out_pos(
                self.org.get(),
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            );
            let tag = format!("\\org({},{})", getfloat3(o.x), getfloat3(o.y));
            self.find.replace(&tag, text);
            return self.find.position_in_text();
        }
        let to = self.to.get();
        let firstmove = self.firstmove;
        let old_angle = self.old_angle;
        if self.kind != 1 {
            if self.change_all_tags {
                let mut angle_x = self.angle.x;
                self.find.replace_all(
                    TagPattern::NumberTag("fry"),
                    "fry",
                    text,
                    |data: &FindData, result: &mut String| {
                        let old = if data.finding.is_empty() {
                            old_angle.x
                        } else {
                            atof(&data.finding) as f32
                        };
                        angle_x = ((to.x - firstmove.x) + old + 360.0) % 360.0;
                        *result = getfloat3(angle_x);
                    },
                    true,
                );
                self.angle.x = angle_x;
                self.find.find_tag(TagPattern::FrzOpt, text, 0);
            } else {
                self.angle.x = ((to.x - firstmove.x) + old_angle.x + 360.0) % 360.0;
                let tag = format!("\\fry{}", getfloat3(self.angle.x));
                self.find.find_tag(TagPattern::NumberTag("fry"), text, 0);
                self.find.replace(&tag, text);
            }
        }
        if self.kind != 0 {
            if self.change_all_tags {
                let mut angle_y = self.angle.y;
                self.find.replace_all(
                    TagPattern::NumberTag("frx"),
                    "frx",
                    text,
                    |data: &FindData, result: &mut String| {
                        let old = if data.finding.is_empty() {
                            old_angle.y
                        } else {
                            atof(&data.finding) as f32
                        };
                        let angy = (to.y - firstmove.y) - old;
                        angle_y = ((-angy) + 360.0) % 360.0;
                        *result = getfloat3(angle_y);
                    },
                    true,
                );
                self.angle.y = angle_y;
                self.find.find_tag(TagPattern::FrzOpt, text, 0);
            } else {
                let angy = (to.y - firstmove.y) - old_angle.y;
                self.angle.y = ((-angy) + 360.0) % 360.0;
                let tag = format!("\\frx{}", getfloat3(self.angle.y));
                self.find.find_tag(TagPattern::NumberTag("frx"), text, 0);
                self.find.replace(&tag, text);
            }
        }
        self.find.position_in_text()
    }
}

impl VisualTool for RotationXYTool {
    fn family(&self) -> Family {
        Family::RotationXY
    }

    fn keeps_state_after_commit(&self) -> bool {
        true
    }

    fn takes_middle_button(&self) -> bool {
        true
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        let keep = self.toggled;
        *self = Self::default();
        self.toggled = keep;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        if self.value_edit {
            self.value_edit = false;
            self.is_org = false;
        }
        let view = host.view().clone();
        self.take_view(&view);
        {
            let ctx = Context::from_host(host, true);
            if let Some(ref active) = ctx.active {
                self.start = start_ms(active);
                self.end = end_ms(active);
            }
            self.current_line_text = ctx.editor_text;
        }
        self.find
            .set_several_lines(several_lines(&host.batch_targets(), host.active_line()));
        let (sel_from, sel_to) = host.editor_selection();
        self.find.set_selection(sel_from as isize, sel_to as isize);
        self.change_tool(self.toggled, true, host);
        self.set_cur_visual(host);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        if event.kind == PointerKind::Wheel {
            return;
        }
        let view = host.view().clone();
        self.take_view(&view);
        let e = mouse(event);
        let x = e.x;
        let y = e.y;
        if e.click {
            let _ = self.begin_edit(host);
        }
        if e.button_up {
            self.set_visual(false, host);
            self.old_angle = self.angle;
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
            self.is_org = false;
            host.tool_changed();
        }
        if e.click {
            if e.leftc {
                self.kind = 0;
            }
            if e.rightc {
                self.kind = 1;
            }
            if e.middlec {
                self.kind = 2;
            }
            let grab = 8.0 * unit_of(host);
            let org = self.org.get();
            if (org.x - x as f32).abs() < grab && (org.y - y as f32).abs() < grab {
                self.is_org = true;
                self.last_org = org;
                self.diffs_x = (org.x - x as f32) as i32;
                self.diffs_y = (org.y - y as f32) as i32;
            }
            self.firstmove = PointF::new(x as f32, y as f32);
            if self.kind == 0 {
                host.set_pointer_shape(PointerShape::SizeWE);
            }
            if self.kind == 1 {
                host.set_pointer_shape(PointerShape::SizeNS);
            }
            if self.kind == 2 {
                host.set_pointer_shape(PointerShape::Sizing);
            }
        } else if e.holding {
            if self.is_org {
                self.org.set(PointF::new(
                    (x + self.diffs_x) as f32,
                    (y + self.diffs_y) as f32,
                ));
                self.set_visual(true, host);
                return;
            }
            self.to.set(PointF::new(x as f32, y as f32));
            self.set_visual(true, host);
        }
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let view = host.view();
        let time = host.video_time_ms() as i32;
        let mut mv = self.move_values.get();
        if time != self.oldtime.get() && mv[6] > 3.0 {
            let no_org = self.org.get() == self.from.get();
            let ctx = Context::from_host(host, true);
            let f = calc_move_pos(&ctx, &mut mv, self.start, self.end);
            self.move_values.set(mv);
            let f = in_pos(
                f,
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            );
            self.from.set(f);
            self.to.set(f);
            if no_org {
                self.org.set(f);
            } else {
                self.to.set(self.org.get());
            }
        }
        self.oldtime.set(time);
        let p = XYProjection {
            width: view.client_width() as f32,
            height: (view.client_height() - view.panel_height()) as f32,
            org: self.org.get(),
            from: self.from.get(),
            angle: self.angle,
        };
        if p.width > 0.0 && p.height > 0.0 {
            draw_xy_grid(&mut out, &p, self.an);
            let mut path = Vec::with_capacity(4);
            for corner in [
                PointF::new(-25.0, -25.0),
                PointF::new(25.0, -25.0),
                PointF::new(25.0, 25.0),
                PointF::new(-25.0, 25.0),
            ] {
                if let Some(at) = project_xy(&p, corner.x, corner.y, 0.0) {
                    path.push(at);
                }
            }
            if path.len() == 4 {
                out.named.push(NamedHandle {
                    path,
                    reach: 4.0 * out.unit,
                    name: 1,
                    closed: true,
                    filled: false,
                });
            }
        }
        let org = self.org.get();
        let arm = 10.0 * unit_of(host);
        let border = out.handles.border;
        out.lines.push(OverlayLine {
            from: PointF::new(org.x - arm, org.y),
            to: PointF::new(org.x + arm, org.y),
            width: 2.0,
            argb: border,
        });
        out.lines.push(OverlayLine {
            from: PointF::new(org.x, org.y - arm),
            to: PointF::new(org.x, org.y + arm),
            width: 2.0,
            argb: border,
        });
        out.named.push(NamedHandle {
            path: vec![org],
            reach: 8.0 * out.unit,
            name: 0,
            closed: false,
            filled: false,
        });
        out
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        let o = out_pos(
            self.org.get(),
            self.coeff_w,
            self.coeff_h,
            self.zoom_move,
            self.zoom_scale,
        );
        vec![
            ToolValue {
                name: "frx".to_owned(),
                label: "X".to_owned(),
                text: getfloat3(self.angle.y),
                editable: true,
                unit: "\u{00b0}".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "fry".to_owned(),
                label: "Y".to_owned(),
                text: getfloat3(self.angle.x),
                editable: true,
                unit: "\u{00b0}".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "orgx".to_owned(),
                label: "X".to_owned(),
                text: getfloat3(o.x),
                editable: true,
                group: "Origin".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "orgy".to_owned(),
                label: "Y".to_owned(),
                text: getfloat3(o.y),
                editable: true,
                group: "Origin".to_owned(),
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
        if !matches!(name, "frx" | "fry" | "orgx" | "orgy")
            || (host.gesture().is_some() && !self.value_edit)
        {
            return false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        let view = host.view().clone();
        self.take_view(&view);
        let first = host.gesture().is_none();
        if !self.begin_edit(host) {
            return false;
        }
        let v = value as f32;
        if name == "fry" || name == "frx" {
            if first {
                self.is_org = false;
                self.firstmove = self.to.get();
            }
            let angle = turn(value);
            let mut to = self.to.get();
            if name == "fry" {
                self.kind = 0;
                to.x = self.firstmove.x + (angle - self.old_angle.x);
            } else {
                self.kind = 1;
                to.y = self.firstmove.y + (self.old_angle.y - angle);
            }
            self.to.set(to);
        } else {
            if first {
                self.is_org = true;
                self.last_org = self.org.get();
            }
            let mut o = out_pos(
                self.org.get(),
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            );
            if name == "orgx" {
                o.x = v;
            } else {
                o.y = v;
            }
            self.org.set(in_pos(
                o,
                self.coeff_w,
                self.coeff_h,
                self.zoom_move,
                self.zoom_scale,
            ));
        }
        self.set_visual(true, host);
        if edit == ValueEdit::Sample {
            self.value_edit = host.gesture().is_some();
            return self.value_edit;
        }
        self.value_edit = false;
        let before = host.session().map_or(0, |s| s.revision());
        self.set_visual(false, host);
        self.old_angle = self.angle;
        self.is_org = false;
        if host.batch_targets().len() > 1 {
            self.reset(host);
        }
        host.tool_changed();
        host.session().is_some_and(|s| s.revision() != before)
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        vec![ToolOption {
            name: "changeAll".to_owned(),
            icon_role: "tool-scale-rotation".to_owned(),
            tooltip_key: "visual-rotation-xy-change-all".to_owned(),
            checked: self.toggled == 0,
            group: "Tags".to_owned(),
            ..ToolOption::default()
        }]
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if name != "changeAll" || (self.toggled == 0) == (value != 0) {
            return false;
        }
        self.toggled = if self.toggled == 0 { -1 } else { 0 };
        self.change_tool(self.toggled, false, host);
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct XYProjection {
    pub width: f32,
    pub height: f32,
    pub org: PointF,
    pub from: PointF,
    pub angle: PointF,
}

#[derive(Clone, Copy)]
struct Mat {
    m: [[f32; 4]; 4],
}

impl Mat {
    fn zero() -> Self {
        Self { m: [[0.0; 4]; 4] }
    }

    fn identity() -> Self {
        let mut r = Self::zero();
        for (i, row) in r.m.iter_mut().enumerate() {
            row[i] = 1.0;
        }
        r
    }

    fn mul(self, b: Self) -> Self {
        let mut r = Self::zero();
        for i in 0..4 {
            for j in 0..4 {
                let mut s = 0.0;
                for k in 0..4 {
                    s += self.m[i][k] * b.m[k][j];
                }
                r.m[i][j] = s;
            }
        }
        r
    }

    fn translation(x: f32, y: f32, z: f32) -> Self {
        let mut r = Self::identity();
        r.m[3][0] = x;
        r.m[3][1] = y;
        r.m[3][2] = z;
        r
    }

    fn yaw_pitch_roll(yaw: f32, pitch: f32, roll: f32) -> Self {
        let mut rz = Self::identity();
        let mut rx = Self::identity();
        let mut ry = Self::identity();
        rz.m[0][0] = roll.exact_cos();
        rz.m[0][1] = roll.exact_sin();
        rz.m[1][0] = -roll.exact_sin();
        rz.m[1][1] = roll.exact_cos();
        rx.m[1][1] = pitch.exact_cos();
        rx.m[1][2] = pitch.exact_sin();
        rx.m[2][1] = -pitch.exact_sin();
        rx.m[2][2] = pitch.exact_cos();
        ry.m[0][0] = yaw.exact_cos();
        ry.m[0][2] = -yaw.exact_sin();
        ry.m[2][0] = yaw.exact_sin();
        ry.m[2][2] = yaw.exact_cos();
        rz.mul(rx).mul(ry)
    }
}

#[derive(Clone, Copy)]
struct Clip {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

struct Pipeline {
    world: Mat,
    projection: Mat,
    width: f32,
    height: f32,
}

impl Pipeline {
    fn new(p: &XYProjection) -> Self {
        let ratio = p.width / p.height;
        let xxx = ((p.org.x / p.width) * 2.0) - 1.0;
        let yyy = ((p.org.y / p.height) * 2.0) - 1.0;
        let mut rotate =
            Mat::yaw_pitch_roll(-p.angle.x * 0.017_453_292, p.angle.y * 0.017_453_292, 0.0);
        if p.from != p.org {
            let txx = ((p.from.x / p.width) * 60.0) - 30.0;
            let tyy = ((p.from.y / p.height) * 60.0) - 30.0;
            rotate = Mat::translation(txx - (xxx * 30.0), -(tyy - (yyy * 30.0)), 0.0).mul(rotate);
        }
        let view = Mat::translation(0.0, 0.0, 17.2);
        let world = rotate.mul(view);
        let zn = 1.0_f32;
        let zf = 10_000.0_f32;
        let y_scale = 1.0 / (120.0_f32 * 0.017_453_292 / 2.0).exact_tan();
        let x_scale = y_scale / ratio;
        let mut proj = Mat::zero();
        proj.m[0][0] = x_scale;
        proj.m[1][1] = y_scale;
        proj.m[2][2] = zf / (zf - zn);
        proj.m[2][3] = 1.0;
        proj.m[3][2] = -zn * zf / (zf - zn);
        let projection = proj.mul(Mat::translation(xxx, -yyy, 0.0));
        Self {
            world,
            projection,
            width: p.width,
            height: p.height,
        }
    }

    fn clip(&self, x: f32, y: f32, z: f32) -> Clip {
        let v = [x, y, z, 1.0];
        let mut wv = [0.0; 4];
        for j in 0..4 {
            for k in 0..4 {
                wv[j] += v[k] * self.world.m[k][j];
            }
        }
        let mut c = [0.0; 4];
        for j in 0..4 {
            for k in 0..4 {
                c[j] += wv[k] * self.projection.m[k][j];
            }
        }
        Clip {
            x: c[0],
            y: c[1],
            z: c[2],
            w: c[3],
        }
    }

    fn screen(&self, c: Clip) -> PointF {
        PointF::new(
            (c.x / c.w + 1.0) * self.width / 2.0,
            (1.0 - c.y / c.w) * self.height / 2.0,
        )
    }
}

fn argb(a: i32, r: i32, g: i32, b: i32) -> u32 {
    (((a & 0xFF) as u32) << 24)
        | (((r & 0xFF) as u32) << 16)
        | (((g & 0xFF) as u32) << 8)
        | ((b & 0xFF) as u32)
}

fn line3(out: &mut Overlay, p: &Pipeline, a: [f32; 3], b: [f32; 3], colour: u32) {
    let mut ca = p.clip(a[0], a[1], a[2]);
    let mut cb = p.clip(b[0], b[1], b[2]);
    if ca.z < 0.0 && cb.z < 0.0 {
        return;
    }
    if ca.z < 0.0 || cb.z < 0.0 {
        let t = ca.z / (ca.z - cb.z);
        let m = Clip {
            x: ca.x + (cb.x - ca.x) * t,
            y: ca.y + (cb.y - ca.y) * t,
            z: 0.0,
            w: ca.w + (cb.w - ca.w) * t,
        };
        if ca.z < 0.0 {
            ca = m;
        } else {
            cb = m;
        }
    }
    if ca.w <= 0.0 || cb.w <= 0.0 {
        return;
    }
    out.lines.push(OverlayLine {
        from: p.screen(ca),
        to: p.screen(cb),
        width: 1.0,
        argb: colour,
    });
}

fn fan(out: &mut Overlay, p: &Pipeline, v: &[[f32; 3]], colour: u32) {
    for i in 1..v.len().saturating_sub(1) {
        let c0 = p.clip(v[0][0], v[0][1], v[0][2]);
        let c1 = p.clip(v[i][0], v[i][1], v[i][2]);
        let c2 = p.clip(v[i + 1][0], v[i + 1][1], v[i + 1][2]);
        if c0.z < 0.0 || c1.z < 0.0 || c2.z < 0.0 || c0.w <= 0.0 || c1.w <= 0.0 || c2.w <= 0.0 {
            continue;
        }
        out.polygons.push(OverlayPolygon {
            points: vec![p.screen(c0), p.screen(c1), p.screen(c2)],
            fill: colour,
            border: 0,
            more: Vec::new(),
            above: false,
        });
    }
}

pub fn project_xy(p: &XYProjection, x: f32, y: f32, z: f32) -> Option<PointF> {
    let pipe = Pipeline::new(p);
    let c = pipe.clip(x, y, z);
    if c.z < 0.0 || c.w <= 0.0 {
        return None;
    }
    Some(pipe.screen(c))
}

pub fn draw_xy_grid(out: &mut Overlay, p: &XYProjection, an: i32) {
    let pipe = Pipeline::new(p);
    let mm = 60.0 / 12.0;
    let mut j = 30.0 - mm;
    let gg = 1.0 / 12.0_f32;
    let mut g = gg;
    let mut ster = true;
    for i in (0..44).step_by(4) {
        let (re, gr) = if i == 20 { (255, 155) } else { (122, 57) };
        let colour = argb((g * 155.0) as i32, re, gr, 36);
        line3(out, &pipe, [j, -30.0, 0.0], [j, 0.0, 0.0], colour);
        line3(out, &pipe, [j, 0.0, 0.0], [j, 30.0, 0.0], colour);
        line3(out, &pipe, [-30.0, j, 0.0], [0.0, j, 0.0], colour);
        line3(out, &pipe, [0.0, j, 0.0], [30.0, j, 0.0], colour);
        j -= mm;
        if g == 1.0 {
            ster = false;
        }
        if ster {
            g += gg;
        } else {
            g -= gg;
        }
    }
    let addy = if an < 4 { 9.0 } else { -9.0 };
    let addx = if an % 3 == 0 { -9.0 } else { 9.0 };
    let add1y = if an < 4 { 10.0 } else { -10.0 };
    let add1x = if an % 3 == 0 { -10.0 } else { 10.0 };
    let colour = out.handles.border;
    let o = [0.0, 0.0, 0.0];
    line3(out, &pipe, [0.0, addy, 0.0], o, colour);
    line3(out, &pipe, o, [addx, 0.0, 0.0], colour);
    line3(out, &pipe, o, [0.0, 0.0, 9.0], colour);
    fan(
        out,
        &pipe,
        &[
            [0.0, add1y, 0.0],
            [0.0, addy, -0.6],
            [-0.6, addy, 0.0],
            [0.0, addy, 0.6],
            [0.6, addy, 0.0],
            [0.0, addy, -0.6],
        ],
        colour,
    );
    fan(
        out,
        &pipe,
        &[
            [add1x, 0.0, 0.0],
            [addx, 0.0, -0.6],
            [addx, -0.6, 0.0],
            [addx, 0.0, 0.6],
            [addx, 0.6, 0.0],
            [addx, 0.0, -0.6],
        ],
        colour,
    );
    fan(
        out,
        &pipe,
        &[
            [0.0, 0.0, 10.0],
            [-0.6, 0.0, 9.0],
            [0.0, 0.6, 9.0],
            [0.6, 0.0, 9.0],
            [0.0, -0.6, 9.0],
            [-0.6, 0.0, 9.0],
        ],
        colour,
    );
}
