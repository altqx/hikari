use hikari_cmath_sys::ExactMaths;
use hikari_subtitle::{Line, LineId};

use crate::tools::{
    Family, Key, NamedHandle, Overlay, OverlayLine, OverlayPolygon, Pointer, PointerButton,
    PointerKind, PointerShape, Segment, SegmentEdit, ToolNotice, ToolOption, ToolOptionKind,
    ToolValue, ValueEdit, VisualHost, VisualTool, edge_pointer_shape, family_info, is_arrow_key,
    keys, nudge_direction, translation_mode, unit_of,
};
use crate::transform::{FindData, TagFind, TagPattern};
use crate::vector::{
    CLIP_POINT_FORMAT, DEFAULT_SMOOTHING, VectorCallbacks, VectorEditor, VectorFrame, VectorPoint,
    freehand_option, freehand_values, legacy, parse_vector_points, serialize_vector_points,
    smoothing_of,
};
use crate::view::PointF;

const LEFT: i32 = 1;
const RIGHT: i32 = 2;
const TOP: i32 = 4;
const BOTTOM: i32 = 8;
const INSIDE: i32 = 16;
const OUTSIDE: i32 = 32;

const MASK_COLOUR: u32 = 0x8800_0000;
const OUTLINE_COLOUR: u32 = 0xFFBB_0000;

fn replace_found(found: &FindData, replace_txt: &str, text: &mut String) {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        *text = format!("{{{replace_txt}}}");
        return;
    }
    let x = found.x.max(0) as usize;
    let y = found.y.max(0) as usize;
    if !found.in_bracket {
        let insert: Vec<u16> = format!("{{{replace_txt}}}").encode_utf16().collect();
        let pos = x.min(units.len());
        units.splice(pos..pos, insert);
        *text = String::from_utf16_lossy(&units);
        return;
    }
    if found.x < found.y {
        if y + 1 >= units.len() {
            units.truncate(x.min(units.len()));
        } else {
            units.drain(x..=y);
        }
    }
    let insert: Vec<u16> = replace_txt.encode_utf16().collect();
    let pos = x.min(units.len());
    units.splice(pos..pos, insert);
    *text = String::from_utf16_lossy(&units);
}

fn find_tag_start(text: &str, pattern: TagPattern<'_>) -> (FindData, bool) {
    let mut finder = TagFind::default();
    let ok = finder.find_tag(pattern, text, 1);
    (finder.result().clone(), ok)
}

fn active_record(host: &dyn VisualHost) -> Option<Line> {
    let session = host.session()?;
    let active = host.active_line()?;
    if let Some(draft) = session.draft_record()
        && draft.id == active
    {
        return Some(draft);
    }
    session.document().line(active).map(|l| (**l).clone())
}

fn edits_translation(host: &dyn VisualHost, line: &Line) -> bool {
    host.session()
        .is_some_and(|s| translation_mode(s) && !line.translation().is_empty())
}

fn edited_text(host: &dyn VisualHost, line: &Line) -> String {
    let bytes = if edits_translation(host, line) {
        line.translation()
    } else {
        &line.text
    };
    String::from_utf8_lossy(bytes).into_owned()
}

// MUST KILL: `began` with no open gesture means Esc cancelled it; false until the next press
fn ensure_gesture(host: &mut dyn VisualHost, family: Family, began: &mut bool) -> bool {
    if host.gesture().is_some() {
        return true;
    }
    if *began {
        return false;
    }
    let targets = host.batch_targets();
    let history = family_info(family).history.to_owned();
    if host.begin_gesture(targets, history).is_err() {
        return false;
    }
    *began = true;
    true
}

fn stage(host: &mut dyn VisualHost, id: LineId, tl: bool, before: &str, after: &str) {
    if let Some(g) = host.gesture_mut()
        && (after != before || g.staged(id, tl).is_some())
    {
        g.stage(id, after.as_bytes().to_vec(), tl);
    }
}

fn current_text(host: &dyn VisualHost, id: LineId) -> Option<(String, String, bool)> {
    let g = host.gesture()?;
    let before = g.before(id)?;
    let tl = edits_translation(host, before);
    let original = edited_text(host, before);
    let current = g
        .staged(id, tl)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_else(|| original.clone());
    Some((current, original, tl))
}

fn commit_invert(host: &mut dyn VisualHost, vector: bool) {
    let Some(active) = active_record(host) else {
        return;
    };
    if host.gesture().is_some() {
        return;
    }
    let name = inverted_name(&edited_text(host, &active), vector);
    if name.is_empty() {
        return;
    }
    // MUST KILL: rectangle inversions record under the vector clip's history name
    let targets = host.batch_targets();
    let history = family_info(Family::VectorClip).history.to_owned();
    if host.begin_gesture(targets, history).is_err() {
        return;
    }
    let ids: Vec<LineId> = host
        .gesture()
        .map(|g| g.targets().to_vec())
        .unwrap_or_default();
    let updates: Vec<(LineId, Vec<u8>, bool)> = ids
        .into_iter()
        .filter_map(|id| {
            let before = host.gesture()?.before(id)?;
            let tl = edits_translation(host, before);
            let renamed = rename_clips(&edited_text(host, before), &name, vector)?;
            Some((id, renamed.into_bytes(), tl))
        })
        .collect();
    if let Some(g) = host.gesture_mut() {
        for (id, text, tl) in updates {
            g.stage(id, text, tl);
        }
    }
    let _ = host.commit_gesture();
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RectangleRead {
    pub shown: Option<bool>,
    pub inverse: bool,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VectorRead {
    pub body: String,
    pub vector_scale: Option<i32>,
    pub divisor: i32,
    pub mask_tag: String,
    pub mask_body: String,
}

fn is_rect_num_char(b: u8) -> bool {
    b.is_ascii_digit() || b == b'.' || b == b'-'
}

/// Matches `\(([0-9.-]+)[, ]*([0-9.-]+)[, ]*([0-9.-]+)[, ]*([0-9.-]+)`.
fn match_rect_four(text: &str) -> Option<[i32; 4]> {
    let bytes = text.as_bytes();
    for start in 0..bytes.len() {
        if bytes[start] != b'(' {
            continue;
        }
        let mut p = start + 1;
        let mut vals = [0i32; 4];
        let mut ok = true;
        for (idx, slot) in vals.iter_mut().enumerate() {
            let num_start = p;
            while p < bytes.len() && is_rect_num_char(bytes[p]) {
                p += 1;
            }
            if p == num_start {
                ok = false;
                break;
            }
            *slot = legacy::atoi(&text[num_start..p]);
            if idx < 3 {
                while p < bytes.len() && (bytes[p] == b',' || bytes[p] == b' ') {
                    p += 1;
                }
            }
        }
        if ok {
            return Some(vals);
        }
    }
    None
}

/// Finds the next match of `\\(i?clip)\(([^)]*)\)` in `text`, returning
/// `(name_start, name_len, body_start, body_len)`.
fn find_clip_call(text: &str) -> Option<(usize, usize, usize, usize)> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let after = &text[i + 1..];
            let name_len = if after.starts_with("iclip(") {
                5
            } else if after.starts_with("clip(") {
                4
            } else {
                i += 1;
                continue;
            };
            let body_start = i + 1 + name_len + 1;
            if let Some(close_rel) = text[body_start..].find(')') {
                return Some((i + 1, name_len, body_start, close_rel));
            }
        }
        i += 1;
    }
    None
}

/// Matches `\\i?clip\(([0-9]+)[, ]*m`.
fn match_draw_scale(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let after = &text[i + 1..];
            let prefix_len = if after.starts_with("iclip(") {
                6
            } else if after.starts_with("clip(") {
                5
            } else {
                i += 1;
                continue;
            };
            let mut p = i + 1 + prefix_len;
            let num_start = p;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            if p > num_start {
                let num_end = p;
                while p < bytes.len() && (bytes[p] == b',' || bytes[p] == b' ') {
                    p += 1;
                }
                if p < bytes.len() && bytes[p] == b'm' {
                    return Some(legacy::atoi(&text[num_start..num_end]));
                }
            }
        }
        i += 1;
    }
    None
}

pub fn mask_tag(text: &str) -> String {
    let (tagged, found) = find_tag_start(text, TagPattern::ClipMaskPrefix);
    if !found || tagged.finding.is_empty() {
        return String::new();
    }
    if tagged.finding.starts_with('c') {
        "iclip(".to_owned()
    } else {
        "clip(".to_owned()
    }
}

pub fn replace_tag(mut text: String, pattern: TagPattern<'_>, tag: &str) -> String {
    let (found, _) = find_tag_start(&text, pattern);
    replace_found(&found, tag, &mut text);
    text
}

pub fn read_rectangle(text: &str, script_width: i32, script_height: i32) -> RectangleRead {
    let mut out = RectangleRead {
        shown: None,
        inverse: false,
        x1: 0,
        y1: 0,
        x2: script_width,
        y2: script_height,
    };
    let (editor, found) = find_tag_start(text, TagPattern::ClipOpen);
    let finding = &editor.finding;
    if found && finding.bytes().filter(|&b| b == b',').count() == 3 {
        if let Some([x1, y1, x2, y2]) = match_rect_four(finding) {
            out.x1 = x1;
            out.y1 = y1;
            out.x2 = x2;
            out.y2 = y2;
            out.shown = Some(true);
            out.inverse = finding.starts_with('i');
        }
    } else {
        out.shown = Some(false);
    }
    out
}

pub fn put_rectangle(text: String, x1: i32, y1: i32, x2: i32, y2: i32, inverse: bool) -> String {
    let prefix = if inverse { "\\iclip(" } else { "\\clip(" };
    let tag = format!("{prefix}{x1},{y1},{x2},{y2})");
    replace_tag(text, TagPattern::ClipAny, &tag)
}

pub fn put_vector(mut text: String, body: &str, mask_tag_out: Option<&mut String>) -> String {
    let (found, fv): (FindData, bool) = find_tag_start(&text, TagPattern::VectorClip);
    let tmp = if found.finding.is_empty() {
        "clip("
    } else {
        found.finding.as_str()
    };
    if body.is_empty() && fv {
        replace_found(&found, "", &mut text);
        while let Some(pos) = text.find("{}") {
            text.replace_range(pos..pos + 2, "");
        }
        return text;
    }
    let before = tmp.split('(').next().unwrap_or(tmp);
    let clip_name = format!("{before}(");
    let tclip = format!("\\{clip_name}{body})");
    replace_found(&found, &tclip, &mut text);
    if let Some(out) = mask_tag_out {
        *out = if clip_name.starts_with('c') {
            "iclip(".to_owned()
        } else {
            "clip(".to_owned()
        };
    }
    text
}

pub fn inverted_name(text: &str, vector: bool) -> String {
    let mut clip = String::new();
    let mut movement = 0usize;
    while movement <= text.len() {
        let clipped = &text[movement..];
        let Some((name_start, name_len, body_start, body_len)) = find_clip_call(clipped) else {
            break;
        };
        let clip_body = &clipped[body_start..body_start + body_len];
        let matches_kind = if vector {
            clip_body.contains('m')
        } else {
            clip_body.bytes().filter(|&b| b == b',').count() >= 3
        };
        if matches_kind {
            let name = &clipped[name_start..name_start + name_len];
            clip = if name.starts_with('i') {
                "clip".to_owned()
            } else {
                "iclip".to_owned()
            };
        }
        movement += body_start + body_len;
    }
    clip
}

pub fn rename_clips(source: &str, name: &str, vector: bool) -> Option<String> {
    let mut txt = source.to_owned();
    let mut changed = false;
    let mut movement = 0usize;
    while movement <= txt.len() {
        let Some((name_start, name_len, body_start, body_len)) = find_clip_call(&txt[movement..])
        else {
            break;
        };
        let clip_body = &txt[movement + body_start..movement + body_start + body_len];
        let matches_kind = if vector {
            clip_body.contains('m')
        } else {
            clip_body.bytes().filter(|&b| b == b',').count() >= 3
        };
        let (start, len) = if matches_kind {
            let abs_start = movement + name_start;
            txt.replace_range(abs_start..abs_start + name_len, name);
            changed = true;
            (name_start, name_len)
        } else {
            (body_start, body_len)
        };
        movement += start + len;
    }
    changed.then_some(txt)
}

pub fn read_vector(text: &str) -> VectorRead {
    let mut out = VectorRead {
        body: String::new(),
        vector_scale: None,
        divisor: 1,
        mask_tag: String::new(),
        mask_body: String::new(),
    };
    let mut dscale = 1i32;
    if let Some(scale) = match_draw_scale(text) {
        dscale = scale;
        out.vector_scale = Some(dscale);
    }
    if dscale > 1 {
        dscale = legacy::to_int(2.0_f32.exact_powf((dscale as f32) - 1.0));
    } else {
        dscale = 1;
    }
    out.divisor = dscale;
    let (editor, found) = find_tag_start(text, TagPattern::VectorClip);
    let mut body = editor.finding;
    let set_mask = |out: &mut VectorRead, clip_str: &str| {
        out.mask_tag.clear();
        out.mask_body.clear();
        if clip_str.is_empty() {
            return;
        }
        out.mask_tag = mask_tag(text);
        if !out.mask_tag.is_empty() {
            out.mask_body = clip_str.to_owned();
        }
    };
    if found {
        let rres = body.bytes().filter(|&b| b == b',').count();
        if rres >= 3 {
            body.clear();
            out.vector_scale = Some(1);
        } else {
            body = body
                .find('(')
                .map_or_else(String::new, |p| body[p + 1..].to_owned());
            if rres >= 1 {
                let (vscale, clip1) = match body.find(',') {
                    Some(p) => (&body[..p], body[p + 1..].to_owned()),
                    None => (body.as_str(), String::new()),
                };
                let vscale_int = legacy::atoi(vscale);
                if vscale_int > 0 {
                    out.vector_scale = Some(vscale_int);
                }
                set_mask(&mut out, &body);
                out.body = clip1;
                return out;
            }
        }
    }
    set_mask(&mut out, &body);
    out.body = body;
    out
}

pub fn mask_text(tag: &str, body: &str, nx: i32, ny: i32) -> String {
    format!(
        "{{\\p1\\bord0\\shad0\\fscx100\\fscy100\\frz0\\1c&H000000&\\1a&H77&\\pos(0,0)\\an7\\{tag}{body})}}m 0 0 l {nx} 0 {nx} {ny} 0 {ny}"
    )
}

#[derive(Clone, Debug, Default)]
pub struct RectangleClipTool {
    corner: [PointF; 2],
    inv_clip: bool,
    show_clip: bool,
    grabbed: i32,
    diffs: PointF,
    began: bool,
    key_commit: bool,
}

impl RectangleClipTool {
    pub fn new() -> Self {
        Self {
            grabbed: -1,
            ..Self::default()
        }
    }

    pub const fn corner(&self, i: usize) -> PointF {
        self.corner[i]
    }

    pub const fn shown(&self) -> bool {
        self.show_clip
    }

    pub const fn inverse(&self) -> bool {
        self.inv_clip
    }

    pub const fn grabbed(&self) -> i32 {
        self.grabbed
    }

    pub fn hit_test(&mut self, pos: PointF, diff: bool, host: &dyn VisualHost) -> i32 {
        let v = host.view();
        let (coeff_w, coeff_h) = (v.coeff_w(), v.coeff_h());
        let (zm, zs) = (v.zoom_move(), v.zoom_scale());
        let unit = unit_of(host);
        let (mut result_x, mut result_y, mut result_inside) = (0, 0, 0);
        let (mut oldpointx, mut oldpointy) = (0, 0);
        for i in 0..2 {
            let pointx = legacy::to_int(((self.corner[i].x / coeff_w) - zm.x) * zs.x);
            let pointy = legacy::to_int(((self.corner[i].y / coeff_h) - zm.y) * zs.y);
            if (pos.x - pointx as f32).abs() < 5.0 * unit {
                if diff {
                    self.diffs.x = (pointx as f32) - pos.x;
                }
                result_x |= (i as i32) + 1;
            }
            if (pos.y - pointy as f32).abs() < 5.0 * unit {
                if diff {
                    self.diffs.y = (pointy as f32) - pos.y;
                }
                result_y |= ((i as i32) + 1) * 4;
            }
            if i != 0 {
                let x_in = result_x != 0
                    || (oldpointx <= pointx
                        && (oldpointx as f32) <= pos.x
                        && (pointx as f32) >= pos.x)
                    || (oldpointx >= pointx
                        && (oldpointx as f32) >= pos.x
                        && (pointx as f32) <= pos.x);
                result_inside |= if x_in { INSIDE } else { OUTSIDE };
                // MUST KILL: the y inside test compares oldpointx, not oldpointy
                let y_in = result_y != 0
                    || (oldpointx <= pointx
                        && (oldpointy as f32) <= pos.y
                        && (pointy as f32) >= pos.y)
                    || (oldpointx >= pointx
                        && (oldpointy as f32) >= pos.y
                        && (pointy as f32) <= pos.y);
                result_inside |= if y_in { INSIDE } else { OUTSIDE };
            } else {
                oldpointx = pointx;
                oldpointy = pointy;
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

    pub fn invert(&mut self, host: &mut dyn VisualHost) {
        commit_invert(host, false);
        self.reset(host);
    }

    fn change(&self, text: String) -> String {
        let (x1, x2) = if self.corner[0].x < self.corner[1].x {
            (
                legacy::to_int(self.corner[0].x),
                legacy::to_int(self.corner[1].x),
            )
        } else {
            (
                legacy::to_int(self.corner[1].x),
                legacy::to_int(self.corner[0].x),
            )
        };
        let (y1, y2) = if self.corner[0].y < self.corner[1].y {
            (
                legacy::to_int(self.corner[0].y),
                legacy::to_int(self.corner[1].y),
            )
        } else {
            (
                legacy::to_int(self.corner[1].y),
                legacy::to_int(self.corner[0].y),
            )
        };
        put_rectangle(text, x1, y1, x2, y2, self.inv_clip)
    }

    fn apply(&mut self, host: &mut dyn VisualHost, commit: bool) {
        if !ensure_gesture(host, Family::RectangleClip, &mut self.began) {
            if commit {
                self.began = false;
            }
            return;
        }
        let targets: Vec<LineId> = host
            .gesture()
            .map(|g| g.targets().to_vec())
            .unwrap_or_default();
        let multi = targets.len() > 1;
        if !commit || multi {
            for id in targets {
                let Some((cur, original, tl)) = current_text(host, id) else {
                    continue;
                };
                // MUST KILL: one target builds on its staged text, several on their originals
                let base = if multi { original.clone() } else { cur };
                let next = self.change(base);
                stage(host, id, tl, &original, &next);
            }
        }
        if commit {
            self.began = false;
            let _ = host.commit_gesture();
        }
    }
}

impl VisualTool for RectangleClipTool {
    fn family(&self) -> Family {
        Family::RectangleClip
    }

    fn keeps_state_after_commit(&self) -> bool {
        true
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.grabbed = -1;
        self.key_commit = false;
        let text = active_record(host)
            .map(|l| edited_text(host, &l))
            .unwrap_or_default();
        let read = read_rectangle(
            &text,
            host.view().script_width(),
            host.view().script_height(),
        );
        if let Some(shown) = read.shown {
            self.show_clip = shown;
            if shown {
                self.inv_clip = read.inverse;
            }
        }
        self.corner[0] = PointF::new(read.x1 as f32, read.y1 as f32);
        self.corner[1] = PointF::new(read.x2 as f32, read.y2 as f32);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        let (coeff_w, coeff_h, zm, zs, video) = {
            let v = host.view();
            (
                v.coeff_w(),
                v.coeff_h(),
                v.zoom_move(),
                v.zoom_scale(),
                v.video_rect(),
            )
        };
        let click = event.kind == PointerKind::Press && event.button == PointerButton::Left;
        let holding = event.left_down;
        let (mut x, mut y) = (event.x, event.y);
        if event.kind == PointerKind::Press && host.gesture().is_none() {
            self.began = false;
        }
        if event.kind == PointerKind::Release {
            if self.show_clip {
                if self.corner[1].y == self.corner[0].y || self.corner[1].x == self.corner[0].x {
                    self.show_clip = false;
                }
                if self.corner[1].y < self.corner[0].y {
                    let tmp = self.corner[0].y;
                    self.corner[0].y = self.corner[1].y;
                    self.corner[1].y = tmp;
                }
                if self.corner[1].x < self.corner[0].x {
                    let tmp = self.corner[0].x;
                    self.corner[0].x = self.corner[1].x;
                    self.corner[1].x = tmp;
                }
            }
            if self.show_clip {
                self.apply(host, true);
            } else if host.gesture().is_some() && self.began {
                self.began = false;
                host.cancel_gesture();
            }
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
        }
        if !holding && self.show_clip {
            let test = self.hit_test(PointF::new(x as f32, y as f32), false, host);
            host.set_pointer_shape(if test < INSIDE {
                edge_pointer_shape(test)
            } else {
                PointerShape::Arrow
            });
        }
        if click {
            self.grabbed = OUTSIDE;
            let pointx = legacy::to_int((((x as f32) / zs.x) + zm.x) * coeff_w);
            let pointy = legacy::to_int((((y as f32) / zs.y) + zm.y) * coeff_h);
            if self.show_clip {
                self.grabbed = self.hit_test(PointF::new(x as f32, y as f32), true, host);
                if self.grabbed == INSIDE
                    && self.corner[0].x <= pointx as f32
                    && self.corner[1].x >= pointx as f32
                    && self.corner[0].y <= pointy as f32
                    && self.corner[1].y >= pointy as f32
                {
                    self.diffs = PointF::new(x as f32, y as f32);
                    self.grabbed = 100;
                }
            }
            if !self.show_clip || self.grabbed == OUTSIDE {
                self.corner[0].x = pointx as f32;
                self.corner[1].x = pointx as f32;
                self.corner[0].y = pointy as f32;
                self.corner[1].y = pointy as f32;
                self.grabbed = 1000;
                self.show_clip = true;
            }
        } else if holding && self.grabbed != -1 {
            if self.grabbed < 16 {
                if (self.grabbed & LEFT) != 0 || (self.grabbed & RIGHT) != 0 {
                    x = x.clamp(video.left, video.right);
                    let idx = usize::from((self.grabbed & RIGHT) != 0);
                    self.corner[idx].x = ((((x as f32) + self.diffs.x) / zs.x) + zm.x) * coeff_w;
                    if (self.grabbed & LEFT) != 0 && self.corner[0].x > self.corner[1].x {
                        self.corner[0].x = self.corner[1].x;
                    }
                    if (self.grabbed & RIGHT) != 0 && self.corner[1].x < self.corner[0].x {
                        self.corner[1].x = self.corner[0].x;
                    }
                }
                if (self.grabbed & TOP) != 0 || (self.grabbed & BOTTOM) != 0 {
                    y = y.clamp(video.top, video.bottom);
                    let idx = usize::from((self.grabbed & BOTTOM) != 0);
                    self.corner[idx].y = ((((y as f32) + self.diffs.y) / zs.y) + zm.y) * coeff_h;
                    if (self.grabbed & TOP) != 0 && self.corner[0].y > self.corner[1].y {
                        self.corner[0].y = self.corner[1].y;
                    }
                    if (self.grabbed & BOTTOM) != 0 && self.corner[1].y < self.corner[0].y {
                        self.corner[1].y = self.corner[0].y;
                    }
                }
            } else if self.grabbed == 100 {
                let movex = (((x as f32) - self.diffs.x) / zs.x) * coeff_w;
                let movey = (((y as f32) - self.diffs.y) / zs.y) * coeff_h;
                self.corner[0].x += movex;
                self.corner[0].y += movey;
                self.corner[1].x += movex;
                self.corner[1].y += movey;
                self.diffs = PointF::new(x as f32, y as f32);
            } else if self.grabbed == 1000 {
                let pointx = legacy::to_int((((x as f32) / zs.x) + zm.x) * coeff_w);
                let pointy = legacy::to_int((((y as f32) / zs.y) + zm.y) * coeff_h);
                self.corner[1].x = pointx as f32;
                self.corner[1].y = pointy as f32;
            }
            self.apply(host, false);
        }
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        nudge_direction(event, false).is_some()
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        if event.release {
            if !is_arrow_key(event.key) || !self.key_commit {
                return false;
            }
            if event.auto_repeat {
                return true;
            }
            self.key_commit = false;
            if host.gesture().is_some() && self.began {
                self.began = false;
                let _ = host.commit_gesture();
            }
            host.tool_changed();
            return true;
        }
        let Some(direction) = nudge_direction(event, false) else {
            return false;
        };
        if !self.show_clip {
            return false;
        }
        if host.gesture().is_none() {
            self.began = false;
        }
        let mut dx = direction.x;
        let mut dy = direction.y;
        if event.shift {
            dx /= 10.0;
            dy /= 10.0;
        }
        self.corner[1].x += dx;
        self.corner[1].y += dy;
        self.apply(host, false);
        self.key_commit = true;
        host.tool_changed();
        true
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        if !self.show_clip {
            return out;
        }
        let v = host.view();
        let (coeff_w, coeff_h) = (v.coeff_w(), v.coeff_h());
        let (zm, zs) = (v.zoom_move(), v.zoom_scale());
        let (x1, x2) = if self.corner[0].x < self.corner[1].x {
            (
                legacy::to_int(self.corner[0].x),
                legacy::to_int(self.corner[1].x),
            )
        } else {
            (
                legacy::to_int(self.corner[1].x),
                legacy::to_int(self.corner[0].x),
            )
        };
        let (y1, y2) = if self.corner[0].y < self.corner[1].y {
            (
                legacy::to_int(self.corner[0].y),
                legacy::to_int(self.corner[1].y),
            )
        } else {
            (
                legacy::to_int(self.corner[1].y),
                legacy::to_int(self.corner[0].y),
            )
        };
        let sx = v.video_rect().right as f32;
        let sy = v.video_rect().bottom as f32;
        let mut v2 = [PointF::default(); 5];
        v2[0].x = ((x1 as f32 / coeff_w) - zm.x) * zs.x;
        v2[0].y = ((y1 as f32 / coeff_h) - zm.y) * zs.y;
        v2[1].x = v2[0].x;
        v2[1].y = (((y2 as f32 / coeff_h) - zm.y) * zs.y) - 1.0;
        v2[2].x = (((x2 as f32 / coeff_w) - zm.x) * zs.x) - 1.0;
        v2[2].y = v2[1].y;
        v2[3].x = v2[2].x;
        v2[3].y = v2[0].y;
        v2[4] = v2[0];
        if v2[0].x > v2[2].x {
            v2[2].x = v2[0].x;
            v2[3].x = v2[0].x;
        }
        if v2[0].y > v2[1].y {
            v2[1].y = v2[0].y;
            v2[2].y = v2[0].y;
        }
        let mask = if !self.inv_clip {
            OverlayPolygon {
                points: vec![
                    PointF::new(0.0, 0.0),
                    PointF::new(sx, 0.0),
                    PointF::new(v2[2].x, v2[0].y),
                    PointF::new(v2[0].x, v2[0].y),
                    PointF::new(v2[0].x, v2[2].y),
                    PointF::new(0.0, sy),
                ],
                fill: MASK_COLOUR,
                border: 0,
                more: vec![vec![
                    PointF::new(sx, sy),
                    PointF::new(0.0, sy),
                    PointF::new(v2[0].x, v2[2].y),
                    PointF::new(v2[2].x, v2[2].y),
                    PointF::new(v2[2].x, v2[0].y),
                    PointF::new(sx, 0.0),
                ]],
                above: false,
            }
        } else {
            OverlayPolygon {
                points: vec![
                    PointF::new(v2[0].x, v2[0].y),
                    PointF::new(v2[2].x, v2[0].y),
                    PointF::new(v2[2].x, v2[2].y),
                    PointF::new(v2[0].x, v2[2].y),
                ],
                fill: MASK_COLOUR,
                border: 0,
                more: Vec::new(),
                above: false,
            }
        };
        out.polygons.push(mask);
        for i in 0..4 {
            out.lines.push(OverlayLine {
                from: v2[i],
                to: v2[i + 1],
                width: 1.0,
                argb: OUTLINE_COLOUR,
            });
        }
        out.named.push(NamedHandle {
            path: vec![v2[0], v2[1], v2[2], v2[3]],
            reach: 4.0 * out.unit,
            name: 0,
            closed: true,
            filled: false,
        });
        out
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        vec![ToolOption {
            name: "invert".to_owned(),
            kind: ToolOptionKind::Action,
            icon_role: "clip-invert".to_owned(),
            tooltip_key: "Invert clip".to_owned(),
            ..ToolOption::default()
        }]
    }

    fn set_option(&mut self, name: &str, _value: i32, host: &mut dyn VisualHost) -> bool {
        if name != "invert" {
            return false;
        }
        self.invert(host);
        true
    }
}

#[derive(Clone, Debug)]
struct VectorClipState {
    vector_scale: i32,
    scale: f32,
    mask_tag: String,
    mask_body: String,
    began: bool,
    in_key: bool,
    key_commit: bool,
    stroke_revision: u64,
}

impl Default for VectorClipState {
    fn default() -> Self {
        Self {
            vector_scale: 1,
            scale: 1.0,
            mask_tag: String::new(),
            mask_body: String::new(),
            began: false,
            in_key: false,
            key_commit: false,
            stroke_revision: 0,
        }
    }
}

impl VectorClipState {
    fn body(&self, points: &[VectorPoint]) -> String {
        let mut visual = String::new();
        if self.vector_scale > 1 {
            visual.push_str(&self.vector_scale.to_string());
            visual.push(',');
        }
        visual.push_str(&serialize_vector_points(
            points,
            CLIP_POINT_FORMAT,
            PointF::default(),
        ));
        visual
    }

    fn apply(&mut self, points: &[VectorPoint], host: &mut dyn VisualHost, commit: bool) {
        if commit && self.in_key {
            self.key_commit = true;
            return;
        }
        if !ensure_gesture(host, Family::VectorClip, &mut self.began) {
            if commit {
                self.began = false;
            }
            return;
        }
        let clip_body = self.body(points);
        let targets: Vec<LineId> = host
            .gesture()
            .map(|g| g.targets().to_vec())
            .unwrap_or_default();
        let multi = targets.len() > 1;
        if multi {
            for id in targets {
                let Some((_, original, tl)) = current_text(host, id) else {
                    continue;
                };
                let next = put_vector(original.clone(), &clip_body, None);
                stage(host, id, tl, &original, &next);
            }
            if !commit {
                let active = active_record(host);
                self.mask_tag = if clip_body.is_empty() {
                    String::new()
                } else {
                    active
                        .map(|a| mask_tag(&edited_text(host, &a)))
                        .unwrap_or_default()
                };
                self.mask_body = if self.mask_tag.is_empty() {
                    String::new()
                } else {
                    clip_body
                };
            }
        } else if let Some(&id) = targets.first()
            && let Some((current, original, tl)) = current_text(host, id)
        {
            // MUST KILL: an emptied clip commits mid-gesture and `began` stays set
            if clip_body.is_empty() {
                self.mask_tag.clear();
                self.mask_body.clear();
                let (_, found) = find_tag_start(&current, TagPattern::VectorClip);
                if found {
                    let next = put_vector(current, "", None);
                    stage(host, id, tl, &original, &next);
                }
                let _ = host.commit_gesture();
                return;
            } else if !commit {
                let mut tag = String::new();
                let next = put_vector(current, &clip_body, Some(&mut tag));
                stage(host, id, tl, &original, &next);
                self.mask_tag = tag;
                self.mask_body = clip_body;
            }
        }
        if commit {
            self.began = false;
            let _ = host.commit_gesture();
        }
    }
}

struct VectorClipCallbacks<'a> {
    state: &'a mut VectorClipState,
    host: &'a mut dyn VisualHost,
}

impl VectorCallbacks for VectorClipCallbacks<'_> {
    fn apply(&mut self, points: &[VectorPoint], commit: bool) {
        self.state.apply(points, self.host, commit);
    }

    fn bell(&mut self) {
        self.host.bell();
    }

    fn notice(&mut self, notice: ToolNotice) {
        self.host.notice(notice);
    }
}

#[derive(Clone, Debug, Default)]
pub struct VectorClipTool {
    editor: VectorEditor,
    state: VectorClipState,
}

impl VectorClipTool {
    pub fn new() -> Self {
        Self {
            editor: VectorEditor::new(),
            state: VectorClipState::default(),
        }
    }

    pub fn editor(&self) -> &VectorEditor {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut VectorEditor {
        &mut self.editor
    }

    pub fn frame(&self, host: &dyn VisualHost) -> VectorFrame {
        let v = host.view();
        VectorFrame {
            unit: unit_of(host),
            coeff_w: v.coeff_w() / self.state.scale,
            coeff_h: v.coeff_h() / self.state.scale,
            offset_x: 0.0,
            offset_y: 0.0,
            zoom_move: v.zoom_move(),
            zoom_scale: v.zoom_scale(),
            video_rect: v.video_rect(),
        }
    }

    pub const fn vector_scale(&self) -> i32 {
        self.state.vector_scale
    }

    pub fn body(&self) -> String {
        self.state.body(&self.editor.points)
    }

    pub fn mask(&self, host: &dyn VisualHost) -> String {
        if self.state.mask_body.is_empty() {
            return String::new();
        }
        mask_text(
            &self.state.mask_tag,
            &self.state.mask_body,
            host.view().script_width(),
            host.view().script_height(),
        )
    }

    pub fn invert(&mut self, host: &mut dyn VisualHost) {
        commit_invert(host, true);
        self.reset(host);
    }

    fn commit_points(&mut self, host: &mut dyn VisualHost) {
        self.state.began = false;
        self.state.apply(&self.editor.points, host, false);
        if host.gesture().is_some() {
            self.state.apply(&self.editor.points, host, true);
        }
        self.state.began = false;
    }
}

impl VisualTool for VectorClipTool {
    fn family(&self) -> Family {
        Family::VectorClip
    }

    fn keeps_state_after_commit(&self) -> bool {
        true
    }

    fn takes_wheel(&self, shift: bool, control: bool) -> bool {
        !shift && !control
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.editor.end_drag();
        self.state.in_key = false;
        self.state.key_commit = false;
        let text = active_record(host)
            .map(|l| edited_text(host, &l))
            .unwrap_or_default();
        let read = read_vector(&text);
        // MUST KILL: vector_scale carries over from the previous Line when a clip has no scale
        if let Some(scale) = read.vector_scale {
            self.state.vector_scale = scale;
        }
        self.state.scale = 1.0_f32 / (read.divisor as f32);
        self.state.mask_tag = read.mask_tag;
        self.state.mask_body = read.mask_body;
        self.editor.points = parse_vector_points(&read.body);
        self.editor.normalise_first();
        self.editor.forget_stroke();
        self.editor.smoothing = host
            .freehand_smoothing(self.family())
            .unwrap_or(DEFAULT_SMOOTHING);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        if event.kind == PointerKind::Wheel {
            if event.control || event.wheel_steps == 0 {
                return;
            }
            self.editor.wheel(event.wheel_steps);
            host.tool_changed();
            return;
        }
        if event.kind == PointerKind::Press && host.gesture().is_none() {
            self.state.began = false;
        }
        self.state.in_key = false;
        let stroking = self.editor.stroking();
        let frame = self.frame(host);
        {
            let mut cb = VectorClipCallbacks {
                state: &mut self.state,
                host,
            };
            self.editor.pointer(event, &frame, &mut cb);
        }
        self.editor.normalise_first();
        if stroking
            && !self.editor.stroking()
            && let Some(session) = host.session()
        {
            self.state.stroke_revision = session.revision();
        }
        host.tool_changed();
    }

    fn takes_key(&self, event: &Key) -> bool {
        nudge_direction(event, false).is_some()
    }

    fn key(&mut self, event: &Key, host: &mut dyn VisualHost) -> bool {
        let nudge = is_arrow_key(event.key) || event.key == keys::DELETE;
        if event.release {
            if !nudge || !self.state.key_commit {
                return false;
            }
            if event.auto_repeat {
                return true;
            }
            self.state.key_commit = false;
            self.state.in_key = false;
            if host.gesture().is_some() && self.state.began {
                self.state.began = false;
                let _ = host.commit_gesture();
            }
            host.tool_changed();
            return true;
        }
        if host.gesture().is_none() {
            self.state.began = false;
        }
        self.state.in_key = true;
        let frame = self.frame(host);
        let used = {
            let mut cb = VectorClipCallbacks {
                state: &mut self.state,
                host,
            };
            self.editor.key(event, &frame, &mut cb)
        };
        self.state.in_key = false;
        self.editor.normalise_first();
        if used {
            host.tool_changed();
        }
        used
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        out.unit = unit_of(host);
        self.editor.draw(&mut out, &self.frame(host));
        out
    }

    fn options(&self, _host: &dyn VisualHost) -> Vec<ToolOption> {
        const MODES: [(&str, &str); 6] = [
            ("vector-drag", "Move points"),
            ("vector-line", "Add line"),
            ("vector-bezier", "Add Bézier curve"),
            ("vector-bspline", "Add B-spline"),
            ("vector-point", "Add separate point"),
            ("vector-delete", "Delete point"),
        ];
        let mut out = Vec::with_capacity(8);
        for (i, &(icon, label)) in MODES.iter().enumerate() {
            out.push(ToolOption {
                name: format!("mode{i}"),
                kind: ToolOptionKind::Toggle,
                icon_role: icon.to_owned(),
                tooltip_key: label.to_owned(),
                checked: self.editor.mode == i as i32,
                group: "Points".to_owned(),
                ..ToolOption::default()
            });
            if i as i32 == VectorEditor::SPLINE {
                out.push(freehand_option(&self.editor, true));
            }
        }
        out.push(ToolOption {
            name: "invert".to_owned(),
            kind: ToolOptionKind::Action,
            icon_role: "clip-invert".to_owned(),
            tooltip_key: "Invert clip".to_owned(),
            checked: self.editor.mode == VectorEditor::INVERT_SLOT,
            ..ToolOption::default()
        });
        out
    }

    fn set_option(&mut self, name: &str, _value: i32, host: &mut dyn VisualHost) -> bool {
        if name == "invert" {
            self.invert(host);
            return true;
        }
        if let Some(digit) = name.strip_prefix("mode")
            && digit.len() == 1
        {
            let b = digit.as_bytes()[0];
            if (b'0'..=b'5').contains(&b) {
                self.editor.mode = i32::from(b - b'0');
                host.tool_changed();
                return true;
            }
        }
        if name == "freehand" {
            self.editor.mode = VectorEditor::FREEHAND;
            host.tool_changed();
            return true;
        }
        false
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        freehand_values(&self.editor)
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        _edit: ValueEdit,
    ) -> bool {
        let Some(smoothing) = smoothing_of(name, text) else {
            return false;
        };
        self.editor.smoothing = smoothing;
        host.set_freehand_smoothing(self.family(), smoothing);
        if self.editor.stroke_curves().is_some() && host.undo_step(self.state.stroke_revision) {
            self.editor.refit_stroke();
            self.commit_points(host);
            self.state.stroke_revision = host.session().map_or(0, |s| s.revision());
        } else {
            self.editor.forget_stroke();
        }
        host.tool_changed();
        true
    }

    fn preview_lines(&self, host: &dyn VisualHost) -> Vec<Line> {
        let text = self.mask(host);
        let Some(mut line) = active_record(host) else {
            return Vec::new();
        };
        if text.is_empty() {
            return Vec::new();
        }
        line.text = text.into_bytes();
        line.clear_translation();
        line.set_original_span(None);
        line.layer.value = i64::from(i32::MAX);
        line.layer.lexeme = b"2147483647".into();
        line.edited = true;
        vec![line]
    }

    fn segment_at(&self, pos: PointF, host: &dyn VisualHost) -> Option<Segment> {
        if host.view().has_video() {
            self.editor.segment_at(pos, &self.frame(host))
        } else {
            None
        }
    }

    fn edit_segment(
        &mut self,
        segment: Segment,
        edit: SegmentEdit,
        pos: PointF,
        host: &mut dyn VisualHost,
    ) -> bool {
        if !host.view().has_video() {
            return false;
        }
        let frame = self.frame(host);
        if !self.editor.edit_segment(segment, edit, pos, &frame) {
            return false;
        }
        self.editor.normalise_first();
        self.commit_points(host);
        host.tool_changed();
        true
    }
}
