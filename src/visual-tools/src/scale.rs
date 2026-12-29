use std::cell::Cell;

use hikari_subtitle::{Line, LineId};

use crate::script::{end_ms, start_ms};
use crate::tools::{
    Family, Key, NamedHandle, Overlay, OverlayLine, Pointer, PointerKind, PointerShape, ToolNotice,
    ToolOption, ToolValue, ValueEdit, VisualHost, VisualTool, edge_pointer_shape, family_info,
    nudge_direction, parse_value, unit_of,
};
use crate::transform::{
    Context, FindData, TagFind, TagPattern, atof, calc_move_pos, change_clip_scale,
    edits_translation, getfloat3, line_position, line_style, line_text, mouse, move_text,
    posn_scale, several_lines, style_number, text_size, utf16_to_byte_index,
};
use crate::view::{PointF, VideoView};

const LEFT: i32 = 1;
const RIGHT: i32 = 2;
const TOP: i32 = 4;
const BOTTOM: i32 = 8;
const INSIDE: i32 = 16;
const OUTSIDE: i32 = 32;

struct ScaleOptionDef {
    name: &'static str,
    icon: &'static str,
    tooltip_key: &'static str,
}

static SCALE_OPTIONS: [ScaleOptionDef; 7] = [
    ScaleOptionDef {
        name: "byRectangle",
        icon: "frame-to-scale",
        tooltip_key: "visual-scale-by-rectangle",
    },
    ScaleOptionDef {
        name: "scaleX",
        icon: "scale-x",
        tooltip_key: "visual-scale-x",
    },
    ScaleOptionDef {
        name: "keepAspect",
        icon: "link",
        tooltip_key: "visual-scale-aspect",
    },
    ScaleOptionDef {
        name: "scaleY",
        icon: "scale-y",
        tooltip_key: "visual-scale-y",
    },
    ScaleOptionDef {
        name: "customRectangle",
        icon: "original-frame",
        tooltip_key: "visual-scale-custom-rectangle",
    },
    ScaleOptionDef {
        name: "changeAll",
        icon: "tool-scale-rotation",
        tooltip_key: "visual-scale-change-all",
    },
    ScaleOptionDef {
        name: "preserveProportions",
        icon: "resample",
        tooltip_key: "visual-scale-preserve-proportions",
    },
];

fn clamp_i32(lo: i32, val: i32, hi: i32) -> i32 {
    val.clamp(lo, hi)
}

#[derive(Clone, Debug)]
pub struct ScaleTool {
    toggle: [bool; 7],
    coeff_w: f32,
    coeff_h: f32,
    view_zoom_move: PointF,
    view_zoom_scale: PointF,
    from: Cell<PointF>,
    to: Cell<PointF>,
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
    kind: i32,
    grabbed: i32,
    an: i32,
    scale: PointF,
    last_scale: PointF,
    original_scale: PointF,
    diffs: PointF,
    was_used_shift: bool,
    arrow_lengths: PointF,
    sizing_rectangle: [PointF; 4],
    original_size: PointF,
    border: PointF,
    has_scale_to_rectangle: bool,
    has_original_rectangle: bool,
    has_scale_x: bool,
    has_scale_y: bool,
    preserve_aspect_ratio: bool,
    rectangle_visible: bool,
    original_rectangle_visible: bool,
    right_holding: bool,
    preserve_proportions: bool,
    change_all_tags: bool,
    value_edit: bool,
    value_ratios: bool,
}

impl Default for ScaleTool {
    fn default() -> Self {
        Self {
            toggle: [false, true, true, false, false, false, false],
            coeff_w: 1.0,
            coeff_h: 1.0,
            view_zoom_move: PointF::new(0.0, 0.0),
            view_zoom_scale: PointF::new(1.0, 1.0),
            from: Cell::new(PointF::default()),
            to: Cell::new(PointF::default()),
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
            kind: 0,
            grabbed: -1,
            an: 2,
            scale: PointF::new(1.0, 1.0),
            last_scale: PointF::new(1.0, 1.0),
            original_scale: PointF::new(1.0, 1.0),
            diffs: PointF::default(),
            was_used_shift: false,
            arrow_lengths: PointF::new(100.0, 100.0),
            sizing_rectangle: [PointF::default(); 4],
            original_size: PointF::default(),
            border: PointF::default(),
            has_scale_to_rectangle: false,
            has_original_rectangle: false,
            has_scale_x: false,
            has_scale_y: false,
            preserve_aspect_ratio: false,
            rectangle_visible: false,
            original_rectangle_visible: false,
            right_holding: false,
            preserve_proportions: false,
            change_all_tags: false,
            value_edit: false,
            value_ratios: false,
        }
    }
}

impl ScaleTool {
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

    pub const fn scale(&self) -> PointF {
        self.scale
    }

    pub const fn arrow_lengths(&self) -> PointF {
        self.arrow_lengths
    }

    pub const fn sizing_rectangle(&self) -> &[PointF; 4] {
        &self.sizing_rectangle
    }

    pub const fn original_size(&self) -> PointF {
        self.original_size
    }

    pub const fn border(&self) -> PointF {
        self.border
    }

    pub const fn rectangle_visible(&self) -> bool {
        self.rectangle_visible
    }

    pub const fn original_rectangle_visible(&self) -> bool {
        self.original_rectangle_visible
    }

    pub const fn editor_caret(&self) -> (isize, isize) {
        self.find.selection()
    }

    fn take_view(&mut self, view: &VideoView) {
        self.coeff_w = view.coeff_w();
        self.coeff_h = view.coeff_h();
        self.view_zoom_move = view.zoom_move();
        self.view_zoom_scale = view.zoom_scale();
    }

    fn change_tool(&mut self, tool: i32, block_set_cur_visual: bool, host: &mut dyn VisualHost) {
        self.has_scale_to_rectangle = (tool & 1) != 0;
        self.has_scale_x = (tool & 2) != 0;
        self.preserve_aspect_ratio = (tool & 4) != 0;
        self.has_scale_y = (tool & 8) != 0;
        let old_has_original_rect = self.has_original_rectangle;
        self.has_original_rectangle = (tool & 16) != 0;
        let old_change_all = self.change_all_tags;
        self.change_all_tags = (tool & 32) != 0;
        self.preserve_proportions = (tool & 64) != 0;
        self.replace_tags_in_cursor_position = !self.change_all_tags;

        if old_change_all != self.change_all_tags && !block_set_cur_visual {
            self.set_cur_visual(host);
        } else if self.has_scale_to_rectangle {
            let mut notices = Vec::new();
            {
                let ctx = Context::from_host(host, true);
                if let Some(ref active) = ctx.active {
                    let mut log = |n: ToolNotice| notices.push(n);
                    let ts = text_size(&ctx, active, None, false, &mut log);
                    self.original_size = ts.size;
                    self.border = ts.border;
                }
            }
            for n in notices {
                host.log(n);
            }
        }
        if old_has_original_rect != self.has_original_rectangle || self.has_original_rectangle {
            if self.has_original_rectangle {
                if old_change_all == self.change_all_tags {
                    self.set_cur_visual(host);
                }
                let view = host.view().clone();
                self.set_second_rect_scale(&view);
            } else {
                self.original_rectangle_visible = false;
            }
        }
        host.tool_changed();
    }

    fn set_cur_visual(&mut self, host: &mut dyn VisualHost) {
        let mut notices = Vec::new();
        {
            let ctx = Context::from_host(host, true);
            let view = host.view();
            let mut mv = self.move_values.get();
            let mut linepos = posn_scale(
                &ctx,
                &mut self.find,
                !self.replace_tags_in_cursor_position,
                Some(&mut self.scale),
                Some(&mut self.an),
                Some(&mut mv),
            );
            self.original_scale = self.scale;
            self.last_scale = self.scale;
            if mv[6] > 3.0 {
                linepos = calc_move_pos(&ctx, &mut mv, self.start, self.end);
            }
            self.move_values.set(mv);
            let coeff_w = view.coeff_w();
            let coeff_h = view.coeff_h();
            let zm = view.zoom_move();
            let zs = view.zoom_scale();
            let from = PointF::new(
                ((linepos.x / coeff_w) - zm.x) * zs.x,
                ((linepos.y / coeff_h) - zm.y) * zs.y,
            );
            let length = 100.0 * unit_of(host);
            self.arrow_lengths.y = if linepos.y > (ctx.height / 2) as f32 {
                -length
            } else {
                length
            };
            self.arrow_lengths.x = if linepos.x > (ctx.width / 2) as f32 {
                -length
            } else {
                length
            };
            let to = PointF::new(
                from.x + self.scale.x * self.arrow_lengths.x,
                from.y + self.scale.y * self.arrow_lengths.y,
            );
            self.from.set(from);
            self.to.set(to);
            if self.has_scale_to_rectangle
                && let Some(ref active) = ctx.active
            {
                let mut log = |n: ToolNotice| notices.push(n);
                let ts = text_size(&ctx, active, None, false, &mut log);
                self.original_size = ts.size;
                self.border = ts.border;
            }
        }
        for n in notices {
            host.log(n);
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
                family_info(Family::Scale).history.to_owned(),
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
        // MUST KILL: drags force both axes to the larger ratio unless value_ratios
        let mut scalex = self.scale.x / self.last_scale.x;
        let mut scaley = self.scale.y / self.last_scale.y;
        if !self.value_ratios && scalex > scaley {
            scaley = scalex;
        } else if !self.value_ratios && scaley > scalex {
            scalex = scaley;
        }
        if self.change_all_tags && self.preserve_proportions {
            let lp = line_position(ctx, dial, log);
            let mut pos = lp.pos;
            let zm = self.view_zoom_move;
            let zs = self.view_zoom_scale;
            let from = self.from.get();
            let active_line_pos = PointF::new(
                ((from.x / zs.x) + zm.x) * self.coeff_w,
                ((from.y / zs.y) + zm.y) * self.coeff_h,
            );
            pos.x = active_line_pos.x + ((pos.x - active_line_pos.x) * scalex);
            pos.y = active_line_pos.y + ((pos.y - active_line_pos.y) * scaley);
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
            change_clip_scale(&mut self.find, text, active_line_pos, scalex, scaley);
            self.kind = 2;
        }
        let style = self.change_all_tags.then(|| line_style(ctx, &dial.style));
        if self.kind != 1 {
            if self.change_all_tags {
                self.find.replace_all(
                    TagPattern::NumberTag("fscx"),
                    "fscx",
                    text,
                    |data: &FindData, result: &mut String| {
                        let sx = if !data.finding.is_empty() {
                            ((atof(&data.finding) / 100.0) * f64::from(scalex)) as f32
                        } else if let Some(ref s) = style {
                            ((style_number(&s.scale_x, 100.0) / 100.0) * f64::from(scalex)) as f32
                        } else {
                            scalex
                        };
                        *result = getfloat3(sx * 100.0);
                    },
                    true,
                );
            } else {
                let tag = format!("\\fscx{}", getfloat3(self.scale.x * 100.0));
                self.find.find_tag(TagPattern::NumberTag("fscx"), text, 1);
                self.find.replace(&tag, text);
            }
        }
        if self.kind != 0 {
            if self.change_all_tags {
                self.find.replace_all(
                    TagPattern::NumberTag("fscy"),
                    "fscy",
                    text,
                    |data: &FindData, result: &mut String| {
                        // MUST KILL: fallback uses scalex when style is absent (matches legacy)
                        let sy = if !data.finding.is_empty() {
                            ((atof(&data.finding) / 100.0) * f64::from(scaley)) as f32
                        } else if let Some(ref s) = style {
                            ((style_number(&s.scale_y, 100.0) / 100.0) * f64::from(scaley)) as f32
                        } else {
                            scalex
                        };
                        *result = getfloat3(sy * 100.0);
                    },
                    true,
                );
            } else {
                let tag = format!("\\fscy{}", getfloat3(self.scale.y * 100.0));
                self.find.find_tag(TagPattern::NumberTag("fscy"), text, 1);
                self.find.replace(&tag, text);
            }
        }
    }

    fn change_visual_editor(&mut self, text: &mut String) -> (isize, isize) {
        if self.kind != 1 {
            if self.change_all_tags {
                let ratio_x = self.scale.x / self.last_scale.x;
                let cur_x = self.scale.x;
                self.find.replace_all(
                    TagPattern::NumberTag("fscx"),
                    "fscx",
                    text,
                    |data: &FindData, result: &mut String| {
                        let sx = if !data.finding.is_empty() {
                            ((atof(&data.finding) / 100.0) * f64::from(ratio_x)) as f32
                        } else {
                            cur_x
                        };
                        *result = getfloat3(sx * 100.0);
                    },
                    true,
                );
            } else {
                let tag = format!("\\fscx{}", getfloat3(self.scale.x * 100.0));
                self.find.find_tag(TagPattern::NumberTag("fscx"), text, 0);
                self.find.replace(&tag, text);
            }
        }
        if self.kind != 0 {
            if self.change_all_tags {
                let ratio_y = self.scale.y / self.last_scale.y;
                let cur_y = self.scale.y;
                self.find.replace_all(
                    TagPattern::NumberTag("fscy"),
                    "fscy",
                    text,
                    |data: &FindData, result: &mut String| {
                        let sy = if !data.finding.is_empty() {
                            ((atof(&data.finding) / 100.0) * f64::from(ratio_y)) as f32
                        } else {
                            cur_y
                        };
                        *result = getfloat3(sy * 100.0);
                    },
                    true,
                );
            } else {
                let tag = format!("\\fscy{}", getfloat3(self.scale.y * 100.0));
                self.find.find_tag(TagPattern::NumberTag("fscy"), text, 0);
                self.find.replace(&tag, text);
            }
        }
        self.find.position_in_text()
    }

    fn hit_test(&mut self, pos: PointF, original_rect: bool, diff: bool, unit: f32) -> i32 {
        // MUST KILL: the vertical inside test reads the x corners
        let mut result_x = 0;
        let mut result_y = 0;
        let mut result_inside = 0;
        let mut oldpointx = 0;
        let mut oldpointy = 0;
        let tablediff = if original_rect { 2 } else { 0 };
        for i in 0..2 {
            let corner = self.sizing_rectangle[i + tablediff];
            let pointx =
                ((corner.x / self.coeff_w) - self.view_zoom_move.x) * self.view_zoom_scale.x;
            let pointy =
                ((corner.y / self.coeff_h) - self.view_zoom_move.y) * self.view_zoom_scale.y;
            if (pos.x - pointx).abs() < 5.0 * unit {
                if diff {
                    self.diffs.x = pointx - pos.x;
                }
                result_x |= (i as i32) + 1;
            }
            if (pos.y - pointy).abs() < 5.0 * unit {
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
        if self.sizing_rectangle[1].y < self.sizing_rectangle[0].y {
            let tmp = self.sizing_rectangle[0].y;
            self.sizing_rectangle[0].y = self.sizing_rectangle[1].y;
            self.sizing_rectangle[1].y = tmp;
        }
        if self.sizing_rectangle[1].x < self.sizing_rectangle[0].x {
            let tmp = self.sizing_rectangle[0].x;
            self.sizing_rectangle[0].x = self.sizing_rectangle[1].x;
            self.sizing_rectangle[1].x = tmp;
        }
        if self.original_rectangle_visible {
            if self.sizing_rectangle[3].y < self.sizing_rectangle[2].y {
                let tmp = self.sizing_rectangle[2].y;
                self.sizing_rectangle[2].y = self.sizing_rectangle[3].y;
                self.sizing_rectangle[3].y = tmp;
            }
            if self.sizing_rectangle[3].x < self.sizing_rectangle[2].x {
                let tmp = self.sizing_rectangle[2].x;
                self.sizing_rectangle[2].x = self.sizing_rectangle[3].x;
                self.sizing_rectangle[3].x = tmp;
            }
        }
    }

    fn set_scale(&mut self) {
        let r = self.sizing_rectangle;
        if self.original_rectangle_visible {
            self.scale.x = self.original_scale.x
                * (((r[1].x - r[0].x).abs() - self.border.x)
                    / ((r[3].x - r[2].x).abs() - self.border.x));
            self.scale.y = if self.preserve_aspect_ratio {
                self.scale.x
            } else {
                self.original_scale.y
                    * (((r[1].y - r[0].y).abs() - self.border.y)
                        / ((r[3].y - r[2].y).abs() - self.border.y))
            };
        } else {
            self.scale.x = self.original_scale.x
                * (((r[1].x - r[0].x).abs() - self.border.x) / self.original_size.x);
            self.scale.y = if self.preserve_aspect_ratio {
                self.scale.x
            } else {
                self.original_scale.y
                    * (((r[1].y - r[0].y).abs() - self.border.y) / self.original_size.y)
            };
        }
        if self.scale.x < 0.0 {
            self.scale.x = 0.0;
        }
        if self.scale.y < 0.0 {
            self.scale.y = 0.0;
        }
    }

    fn scale_to_video(point: PointF, view: &VideoView) -> PointF {
        let zm = view.zoom_move();
        let zs = view.zoom_scale();
        PointF::new(
            ((point.x / view.coeff_w()) - zm.x) * zs.x,
            ((point.y / view.coeff_h()) - zm.y) * zs.y,
        )
    }

    fn set_second_rect_scale(&mut self, view: &VideoView) {
        let zm = view.zoom_move();
        let zs = view.zoom_scale();
        let from = self.from.get();
        let active_line_pos = PointF::new(
            ((from.x / zs.x) + zm.x) * view.coeff_w(),
            ((from.y / zs.y) + zm.y) * view.coeff_h(),
        );
        let borderx = self.border.x / 2.0;
        let bordery = self.border.y / 2.0;
        let r = &mut self.sizing_rectangle;
        r[2].x = active_line_pos.x - borderx - 1.0;
        r[2].y = active_line_pos.y - bordery - 1.0;
        r[3].x = self.original_size.x + active_line_pos.x + borderx - 1.0;
        r[3].y = self.original_size.y + active_line_pos.y + bordery - 1.0;
        if self.an % 3 == 0 {
            r[2].x -= self.original_size.x;
            r[3].x -= self.original_size.x;
        } else if self.an % 3 == 2 {
            let half = self.original_size.x / 2.0;
            r[2].x -= half;
            r[3].x -= half;
        }
        if self.an < 4 {
            r[2].y -= self.original_size.y;
            r[3].y -= self.original_size.y;
        } else if self.an < 7 {
            let half = self.original_size.y / 2.0;
            r[2].y -= half;
            r[3].y -= half;
        }
        self.original_rectangle_visible = true;
    }
}

impl VisualTool for ScaleTool {
    fn family(&self) -> Family {
        Family::Scale
    }

    fn keeps_state_after_commit(&self) -> bool {
        true
    }

    fn takes_middle_button(&self) -> bool {
        true
    }

    fn selected(&mut self, _host: &mut dyn VisualHost) {
        let keep = self.toggle;
        *self = Self::default();
        self.toggle = keep;
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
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
        let zm = self.view_zoom_move;
        let zs = self.view_zoom_scale;
        let coeff_w = self.coeff_w;
        let coeff_h = self.coeff_h;
        let e = mouse(event);
        let mut x = e.x;
        let mut y = e.y;
        if e.click {
            let _ = self.begin_edit(host);
        }

        if self.has_scale_to_rectangle {
            self.kind = if (self.has_scale_x && self.has_scale_y) || self.preserve_aspect_ratio {
                2
            } else if self.has_scale_y {
                1
            } else {
                0
            };
            if e.button_up {
                if self.rectangle_visible {
                    if self.sizing_rectangle[1].y == self.sizing_rectangle[0].y
                        || self.sizing_rectangle[1].x == self.sizing_rectangle[0].x
                    {
                        self.rectangle_visible = false;
                    }
                    if self.original_rectangle_visible
                        && (self.sizing_rectangle[3].y == self.sizing_rectangle[2].y
                            || self.sizing_rectangle[3].x == self.sizing_rectangle[2].x)
                    {
                        self.original_rectangle_visible = false;
                    }
                    self.sort_points();
                }
                if self.rectangle_visible {
                    self.set_scale();
                    self.set_visual(false, host);
                } else {
                    let _ = self.finish_edit(host);
                }
                if !host.has_arrow() {
                    host.set_pointer_shape(PointerShape::Arrow);
                }
            }
            if !e.holding && (self.rectangle_visible || self.original_rectangle_visible) {
                let at = PointF::new(x as f32, y as f32);
                let u = unit_of(host);
                let mut setarrow = false;
                let test = self.hit_test(at, false, false, u);
                if test < INSIDE {
                    setarrow = true;
                    host.set_pointer_shape(edge_pointer_shape(test));
                }
                if self.original_rectangle_visible {
                    let test2 = self.hit_test(at, true, false, u);
                    if test2 < INSIDE {
                        setarrow = true;
                        host.set_pointer_shape(edge_pointer_shape(test2));
                    }
                }
                if !setarrow {
                    host.set_pointer_shape(PointerShape::Arrow);
                }
            }
            if e.click {
                self.right_holding = e.rightc && self.has_original_rectangle;
                self.grabbed = OUTSIDE;
                let pointx = ((x as f32 / zs.x) + zm.x) * coeff_w;
                let pointy = ((y as f32 / zs.y) + zm.y) * coeff_h;
                let u = unit_of(host);
                if self.rectangle_visible {
                    self.grabbed = self.hit_test(PointF::new(x as f32, y as f32), false, true, u);
                    if self.grabbed == INSIDE {
                        if self.sizing_rectangle[0].x <= pointx
                            && self.sizing_rectangle[1].x >= pointx
                            && self.sizing_rectangle[0].y <= pointy
                            && self.sizing_rectangle[1].y >= pointy
                        {
                            self.diffs = PointF::new(x as f32, y as f32);
                        }
                    } else if self.grabbed < INSIDE {
                        self.right_holding = false;
                    }
                }
                if self.original_rectangle_visible {
                    let grabbed1 = self.hit_test(PointF::new(x as f32, y as f32), true, true, u);
                    if grabbed1 == INSIDE {
                        let inside = |first: usize| {
                            self.sizing_rectangle[first].x <= pointx
                                && self.sizing_rectangle[first + 1].x >= pointx
                                && self.sizing_rectangle[first].y <= pointy
                                && self.sizing_rectangle[first + 1].y >= pointy
                        };
                        if inside(2) {
                            self.diffs = PointF::new(x as f32, y as f32);
                            if !(self.rectangle_visible && inside(0)) {
                                self.right_holding = true;
                            }
                        }
                        self.grabbed = grabbed1;
                    } else if grabbed1 < INSIDE {
                        self.grabbed = grabbed1;
                        self.right_holding = true;
                    }
                }
                let tablediff = if self.right_holding { 2 } else { 0 };
                let visible = if self.right_holding {
                    self.original_rectangle_visible
                } else {
                    self.rectangle_visible
                };
                if !visible || self.grabbed == OUTSIDE {
                    self.sizing_rectangle[tablediff] = PointF::new(pointx, pointy);
                    self.sizing_rectangle[1 + tablediff] = PointF::new(pointx, pointy);
                    self.grabbed = OUTSIDE;
                    if self.right_holding {
                        self.original_rectangle_visible = true;
                    } else {
                        self.rectangle_visible = true;
                    }
                }
                self.last_scale = self.scale;
            } else if e.holding && self.grabbed != -1 {
                let tablediff = if self.right_holding { 2 } else { 0 };
                let video_size = view.video_rect();
                if self.grabbed < INSIDE {
                    if (self.grabbed & LEFT) != 0 || (self.grabbed & RIGHT) != 0 {
                        x = clamp_i32(video_size.left, x, video_size.right);
                        let idx = usize::from((self.grabbed & RIGHT) != 0);
                        self.sizing_rectangle[idx + tablediff].x =
                            (((x as f32 + self.diffs.x) / zs.x) + zm.x) * coeff_w;
                        if (self.grabbed & LEFT) != 0
                            && self.sizing_rectangle[tablediff].x
                                > self.sizing_rectangle[1 + tablediff].x
                        {
                            self.sizing_rectangle[tablediff].x =
                                self.sizing_rectangle[1 + tablediff].x;
                        }
                        if (self.grabbed & RIGHT) != 0
                            && self.sizing_rectangle[1 + tablediff].x
                                < self.sizing_rectangle[tablediff].x
                        {
                            self.sizing_rectangle[1 + tablediff].x =
                                self.sizing_rectangle[tablediff].x;
                        }
                    }
                    if (self.grabbed & TOP) != 0 || (self.grabbed & BOTTOM) != 0 {
                        y = clamp_i32(video_size.top, y, video_size.bottom);
                        let idx = usize::from((self.grabbed & BOTTOM) != 0);
                        self.sizing_rectangle[idx + tablediff].y =
                            (((y as f32 + self.diffs.y) / zs.y) + zm.y) * coeff_h;
                        if (self.grabbed & TOP) != 0
                            && self.sizing_rectangle[tablediff].y
                                > self.sizing_rectangle[1 + tablediff].y
                        {
                            self.sizing_rectangle[tablediff].y =
                                self.sizing_rectangle[1 + tablediff].y;
                        }
                        if (self.grabbed & BOTTOM) != 0
                            && self.sizing_rectangle[1 + tablediff].y
                                < self.sizing_rectangle[tablediff].y
                        {
                            self.sizing_rectangle[1 + tablediff].y =
                                self.sizing_rectangle[tablediff].y;
                        }
                    }
                } else if self.grabbed == INSIDE {
                    let movex = ((x as f32 - self.diffs.x) / zs.x) * coeff_w;
                    let movey = ((y as f32 - self.diffs.y) / zs.y) * coeff_h;
                    self.sizing_rectangle[tablediff].x += movex;
                    self.sizing_rectangle[tablediff].y += movey;
                    self.sizing_rectangle[1 + tablediff].x += movex;
                    self.sizing_rectangle[1 + tablediff].y += movey;
                    self.diffs = PointF::new(x as f32, y as f32);
                } else if self.grabbed == OUTSIDE {
                    let pointx = ((x as f32 / zs.x) + zm.x) * coeff_w;
                    let pointy = ((y as f32 / zs.y) + zm.y) * coeff_h;
                    self.sizing_rectangle[1 + tablediff] = PointF::new(pointx, pointy);
                }
                self.set_scale();
                if self.rectangle_visible {
                    self.set_visual(true, host);
                } else {
                    host.tool_changed();
                }
            }
            return;
        }

        if e.button_up {
            self.set_visual(false, host);
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
            self.was_used_shift = false;
        }
        let from = self.from.get();
        let mut to = self.to.get();
        if !e.holding {
            let fx = x as f32;
            let fy = y as f32;
            let grab = 11.0 * unit_of(host);
            if (to.x - fx).abs() < grab && (to.y - fy).abs() < grab {
                if host.has_arrow() {
                    host.set_pointer_shape(PointerShape::Sizing);
                }
            } else if (to.x - fx).abs() < grab && (from.y - fy).abs() < grab {
                if host.has_arrow() {
                    host.set_pointer_shape(PointerShape::SizeWE);
                }
            } else if (to.y - fy).abs() < grab && (from.x - fx).abs() < grab {
                if host.has_arrow() {
                    host.set_pointer_shape(PointerShape::SizeNS);
                }
            } else if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
        }
        if e.click || self.was_used_shift != e.shift {
            let fx = x as f32;
            let fy = y as f32;
            if e.leftc {
                self.kind = 0;
            }
            if e.rightc {
                self.kind = 1;
            }
            if e.middlec || (e.leftc && e.shift) || self.preserve_proportions {
                self.kind = 2;
            }
            let grab = 11.0 * unit_of(host);
            if (to.x - fx).abs() < grab && (from.y - fy).abs() < grab {
                self.grabbed = 0;
                self.kind = 0;
            } else if (to.y - fy).abs() < grab && (from.x - fx).abs() < grab {
                self.grabbed = 1;
                self.kind = 1;
            } else if (to.x - fx).abs() < grab && (to.y - fy).abs() < grab {
                self.grabbed = 2;
                self.kind = 2;
            }
            self.diffs = PointF::new(to.x - fx, to.y - fy);
            let drag_shape = e.holding;
            if drag_shape && self.kind == 0 {
                host.set_pointer_shape(PointerShape::SizeWE);
            }
            if drag_shape && self.kind == 1 {
                host.set_pointer_shape(PointerShape::SizeNS);
            }
            if drag_shape && self.kind == 2 {
                host.set_pointer_shape(PointerShape::Sizing);
            }
            if ((e.leftc || e.left_is_down) && e.shift) || self.preserve_proportions {
                if drag_shape {
                    host.set_pointer_shape(PointerShape::Sizing);
                }
                self.kind = 2;
                self.diffs = PointF::new(fx, fy);
                self.was_used_shift = e.shift;
                return;
            }
            if self.grabbed == -1 {
                self.diffs.x = (from.x - fx) + (self.arrow_lengths.x * self.scale.x);
                self.diffs.y = (from.y - fy) + (self.arrow_lengths.y * self.scale.y);
            }
            self.was_used_shift = e.shift;
            self.last_scale = self.scale;
        } else if e.holding {
            if e.shift || self.preserve_proportions {
                let diffx = (x as f32 - self.diffs.x).abs() as i32;
                let diffy = (self.diffs.y - y as f32).abs() as i32;
                let mv = if diffx > diffy {
                    x as f32 - self.diffs.x
                } else {
                    self.diffs.y - y as f32
                } as i32 as f32;
                let copyto = to;
                let copydiffs = self.diffs;
                let normal_x = self.arrow_lengths.x > 0.0;
                let normal_y = self.arrow_lengths.y > 0.0;
                if ((!normal_x && !normal_y) || (normal_x && normal_y)) && diffy < diffx {
                    to.y += mv;
                    to.x += mv;
                } else if (normal_x && !normal_y) || (!normal_x && normal_y) {
                    to.y -= mv;
                    to.x += mv;
                } else {
                    to.y -= mv;
                    to.x -= mv;
                }
                self.diffs = PointF::new(x as f32, y as f32);
                if (normal_x && (to.x - from.x) < 1.0) || (!normal_x && (to.x - from.x) > -1.0) {
                    self.diffs = copydiffs;
                    to = copyto;
                }
            } else {
                if self.kind != 1 {
                    to.x = x as f32 + self.diffs.x;
                }
                if self.kind != 0 {
                    to.y = y as f32 + self.diffs.y;
                }
            }
            self.to.set(to);
            self.scale.x = ((to.x - from.x) / self.arrow_lengths.x).abs();
            self.scale.y = ((to.y - from.y) / self.arrow_lengths.y).abs();
            self.set_visual(true, host);
        }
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
        if !self.begin_edit(host) {
            return true;
        }
        let unitx = (self.arrow_lengths.x / 100.0).abs();
        let unity = (self.arrow_lengths.y / 100.0).abs();
        let mut direction_x = direction.x * unitx;
        let mut direction_y = direction.y * unity;
        self.kind = i32::from(direction_x == 0.0);
        if event.shift {
            direction_x /= 10.0;
            direction_y /= 10.0;
        }
        let from = self.from.get();
        let mut to = self.to.get();
        to.x += direction_x;
        to.y += direction_y;
        if self.change_all_tags && self.preserve_proportions {
            self.last_scale.x = self.scale.x.max(self.scale.y);
            self.last_scale.y = self.scale.y.max(self.scale.x);
            self.scale.x = if direction_x != 0.0 {
                ((to.x - from.x) / self.arrow_lengths.x).abs()
            } else {
                ((to.y - from.y) / self.arrow_lengths.y).abs()
            };
            self.scale.y = if direction_y != 0.0 {
                ((to.y - from.y) / self.arrow_lengths.y).abs()
            } else {
                ((to.x - from.x) / self.arrow_lengths.x).abs()
            };
            if direction_x != 0.0 {
                to.y += direction_x;
            } else {
                to.x += direction_y;
            }
        } else {
            self.scale.x = ((to.x - from.x) / self.arrow_lengths.x).abs();
            self.scale.y = ((to.y - from.y) / self.arrow_lengths.y).abs();
        }
        self.to.set(to);
        let view = host.view().clone();
        self.take_view(&view);
        self.set_visual(true, host);
        self.set_visual(false, host);
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        let view = host.view();
        if self.has_scale_to_rectangle {
            let mut add_rect = |a: PointF, b: PointF, colour: u32, name: i32| -> NamedHandle {
                let p1 = Self::scale_to_video(a, view);
                let p2 = Self::scale_to_video(b, view);
                let v = [p1, PointF::new(p2.x, p1.y), p2, PointF::new(p1.x, p2.y), p1];
                for pair in v.windows(2) {
                    out.lines.push(OverlayLine {
                        from: pair[0],
                        to: pair[1],
                        width: 2.0,
                        argb: colour,
                    });
                }
                NamedHandle {
                    path: vec![v[0], v[1], v[2], v[3]],
                    reach: 5.0 * out.unit,
                    name,
                    closed: true,
                    filled: true,
                }
            };
            let mut named = Vec::new();
            if self.rectangle_visible {
                named.push(add_rect(
                    self.sizing_rectangle[0],
                    self.sizing_rectangle[1],
                    0xFFBB_0000,
                    3,
                ));
            }
            if self.original_rectangle_visible {
                named.insert(
                    0,
                    add_rect(
                        self.sizing_rectangle[2],
                        self.sizing_rectangle[3],
                        0xFF00_00BB,
                        4,
                    ),
                );
            }
            out.named = named;
            return out;
        }
        let time = host.video_time_ms() as i32;
        let mut mv = self.move_values.get();
        if time != self.oldtime.get() && mv[6] > 3.0 {
            let ctx = Context::from_host(host, true);
            let mut f = calc_move_pos(&ctx, &mut mv, self.start, self.end);
            self.move_values.set(mv);
            let zm = view.zoom_move();
            let zs = view.zoom_scale();
            f.x = ((f.x / view.coeff_w()) - zm.x) * zs.x;
            f.y = ((f.y / view.coeff_h()) - zm.y) * zs.y;
            self.from.set(f);
            self.to.set(PointF::new(
                f.x + self.scale.x * self.arrow_lengths.x,
                f.y + self.scale.y * self.arrow_lengths.y,
            ));
        }
        self.oldtime.set(time);
        let from = self.from.get();
        let to = self.to.get();
        let mut v4 = [
            from,
            PointF::new(to.x, from.y),
            from,
            to,
            from,
            PointF::new(from.x, to.y),
        ];
        for i in (1..6).step_by(2) {
            v4[i] = crate::transform::draw_arrow(&mut out, v4[0], v4[i], 0);
        }
        let border = out.handles.border;
        out.lines.push(OverlayLine {
            from: v4[0],
            to: v4[1],
            width: 2.0,
            argb: border,
        });
        out.lines.push(OverlayLine {
            from: v4[2],
            to: v4[3],
            width: 2.0,
            argb: border,
        });
        out.lines.push(OverlayLine {
            from: v4[4],
            to: v4[5],
            width: 2.0,
            argb: border,
        });
        out.named.push(NamedHandle {
            path: vec![from, to],
            reach: 4.0 * out.unit,
            name: 2,
            closed: false,
            filled: false,
        });
        out.named.push(NamedHandle {
            path: vec![from, PointF::new(to.x, from.y)],
            reach: 4.0 * out.unit,
            name: 0,
            closed: false,
            filled: false,
        });
        out.named.push(NamedHandle {
            path: vec![from, PointF::new(from.x, to.y)],
            reach: 4.0 * out.unit,
            name: 1,
            closed: false,
            filled: false,
        });
        out
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        vec![
            ToolValue {
                name: "fscx".to_owned(),
                label: "X".to_owned(),
                text: getfloat3(self.scale.x * 100.0),
                editable: true,
                unit: "%".to_owned(),
                ..ToolValue::default()
            },
            ToolValue {
                name: "fscy".to_owned(),
                label: "Y".to_owned(),
                text: getfloat3(self.scale.y * 100.0),
                editable: true,
                unit: "%".to_owned(),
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
        if (name != "fscx" && name != "fscy") || (host.gesture().is_some() && !self.value_edit) {
            return false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        if value < 0.0 {
            return false;
        }
        let view = host.view().clone();
        self.take_view(&view);
        let first = host.gesture().is_none();
        let x = name == "fscx";
        let baseline = if first { self.scale } else { self.last_scale };
        let scale = (value / 100.0) as f32;
        let mut next = self.scale;
        if self.preserve_proportions {
            let pressed = if x { baseline.x } else { baseline.y };
            let ratio = if pressed != 0.0 { scale / pressed } else { 1.0 };
            next = if x {
                PointF::new(scale, baseline.y * ratio)
            } else {
                PointF::new(baseline.x * ratio, scale)
            };
        } else if x {
            next.x = scale;
        } else {
            next.y = scale;
        }
        let changes_x = self.preserve_proportions || x;
        let changes_y = self.preserve_proportions || !x;
        if !next.x.is_finite()
            || !next.y.is_finite()
            || (self.change_all_tags
                && ((changes_x && !(next.x / baseline.x).is_finite())
                    || (changes_y && !(next.y / baseline.y).is_finite())))
        {
            return false;
        }
        if !self.begin_edit(host) {
            return false;
        }
        if first {
            self.last_scale = self.scale;
        }
        self.kind = if self.preserve_proportions {
            2
        } else if x {
            0
        } else {
            1
        };
        self.scale = next;
        let from = self.from.get();
        self.to.set(PointF::new(
            from.x + self.scale.x * self.arrow_lengths.x,
            from.y + self.scale.y * self.arrow_lengths.y,
        ));
        self.value_ratios = true;
        self.set_visual(true, host);
        if edit == ValueEdit::Sample {
            self.value_ratios = false;
            self.value_edit = host.gesture().is_some();
            return self.value_edit;
        }
        self.value_edit = false;
        let before = host.session().map_or(0, |s| s.revision());
        self.set_visual(false, host);
        self.value_ratios = false;
        host.session().is_some_and(|s| s.revision() != before)
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        let t = &self.toggle;
        let mut out = Vec::with_capacity(7);
        for (elem, info) in SCALE_OPTIONS.iter().enumerate() {
            let grayed = ((elem > 0 && elem < 5) && !t[0])
                || ((elem == 1 || elem == 3) && t[2])
                || (elem == 5 && (t[6] || t[0]));
            out.push(ToolOption {
                name: info.name.to_owned(),
                icon_role: info.icon.to_owned(),
                tooltip_key: info.tooltip_key.to_owned(),
                checked: t[elem],
                enabled: !grayed,
                group: if elem < 5 { "Rectangle" } else { "Tags" }.to_owned(),
                ..ToolOption::default()
            });
        }
        out
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        let Some(elem) = SCALE_OPTIONS.iter().position(|o| o.name == name) else {
            return false;
        };
        let t = &mut self.toggle;
        let grayed = ((elem > 0 && elem < 5) && !t[0])
            || ((elem == 1 || elem == 3) && t[2])
            || (elem == 5 && (t[6] || t[0]));
        if grayed || t[elem] == (value != 0) {
            return false;
        }
        t[elem] = !t[elem];
        if (elem == 1 || elem == 3) && !t[1] && !t[3] {
            t[if elem == 1 { 3 } else { 1 }] = true;
        }
        if elem == 2 && t[elem] {
            t[1] = true;
        }
        if (elem == 6 && t[elem]) || (elem == 0 && t[elem]) {
            t[5] = true;
        }
        let tv = self.toggled();
        self.change_tool(tv, false, host);
        true
    }
}
