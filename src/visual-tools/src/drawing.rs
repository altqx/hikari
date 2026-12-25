use hikari_cmath_sys::ExactMaths;
use std::cell::Cell;

use hikari_seams::{CombineOp, JoinType};
use hikari_shape::{Point, read_drawing};
use hikari_subtitle::{Document, IntField, Line, LineId, SharedLine};

use crate::clip;
use crate::shape_presets::{ShapePreset, shape_list_choices};
use crate::style::{StyleValues, decode_styles};
use crate::tools::{
    Family, Key, NamedHandle, Overlay, OverlayLine, OverlayPolygon, Pointer, PointerButton,
    PointerKind, PointerShape, Segment, SegmentEdit, ToolNotice, ToolOption, ToolOptionKind,
    ToolValue, ValueEdit, VisualHost, VisualTool, edge_pointer_shape, family_info, is_arrow_key,
    keys, nudge_direction, parse_value, translation_mode, unit_of,
};
use crate::transform::{DrawingTag, FindData, TagFind, TagPattern, parse_drawing_tags};
use crate::vector::{
    DEFAULT_SMOOTHING, VectorCallbacks, VectorEditor, VectorFrame, VectorPoint, freehand_option,
    freehand_values, legacy, parse_vector_points, serialize_vector_points, smoothing_of,
};
use crate::view::PointF;

const LEFT: i32 = 1;
const RIGHT: i32 = 2;
const TOP: i32 = 4;
const BOTTOM: i32 = 8;
const INSIDE: i32 = 16;
const OUTSIDE: i32 = 32;

const SHAPE_RECTANGLE_COLOUR: u32 = 0xFFBB_0000;
const PREVIEW_BORDER: u32 = 0xFF00_C8FF;
const PREVIEW_FILL: u32 = 0x4000_C8FF;
const CURVE_TOLERANCE: f64 = 0.1;
const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;
const NO_PRESET_READ: i32 = -2;

const PATHFINDER_OPS: [CombineOp; 4] = [
    CombineOp::Unite,
    CombineOp::Subtract,
    CombineOp::Intersect,
    CombineOp::Exclude,
];

const JOIN_TYPES: [JoinType; 3] = [JoinType::Miter, JoinType::Round, JoinType::Square];

fn find_tag_start(text: &str, pattern: TagPattern<'_>) -> (FindData, bool) {
    let mut finder = TagFind::default();
    let ok = finder.find_tag(pattern, text, 1);
    (finder.result().clone(), ok)
}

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

fn style_scale(value: &[u8]) -> f64 {
    let text = String::from_utf8_lossy(value);
    legacy::c_double(&text).unwrap_or_else(|| f64::from(legacy::atoi(&text)))
}

fn line_style(document: &Document<SharedLine>, name: &[u8]) -> StyleValues {
    let styles = decode_styles(document);
    if let Some(found) = styles.iter().find(|s| s.name == name) {
        return found.clone();
    }
    if let Some(first) = styles.into_iter().next() {
        return first;
    }
    StyleValues {
        name: b"Default".to_vec(),
        fontname: b"Garamond".to_vec(),
        fontsize: b"40".to_vec(),
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        spacing: b"0".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"2".to_vec(),
        alignment: b"2".to_vec(),
        margin_left: b"20".to_vec(),
        margin_right: b"20".to_vec(),
        margin_vertical: b"20".to_vec(),
        encoding: b"1".to_vec(),
        complete: true,
        ..StyleValues::default()
    }
}

fn margin_or(field: &IntField, style_value: &[u8]) -> i32 {
    if field.value != 0 {
        field.value as i32
    } else {
        legacy::atoi(&String::from_utf8_lossy(style_value))
    }
}

fn default_position(line: &Line, style: &StyleValues, an: i32, width: i32, height: i32) -> PointF {
    let x = if an % 3 == 2 {
        let ml = margin_or(&line.margin_left, &style.margin_left);
        let mr = margin_or(&line.margin_right, &style.margin_right);
        ((width + ml - mr) as f32) / 2.0
    } else if an % 3 == 0 {
        (width as f32) - (margin_or(&line.margin_right, &style.margin_right) as f32)
    } else {
        margin_or(&line.margin_left, &style.margin_left) as f32
    };
    let y = if an < 4 {
        (height as f32) - (margin_or(&line.margin_vertical, &style.margin_vertical) as f32)
    } else if an < 7 {
        (height as f32) / 2.0
    } else {
        margin_or(&line.margin_vertical, &style.margin_vertical) as f32
    };
    PointF::new(x, y)
}

fn tokens(text: &str, delimiter: char) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    loop {
        match text[start..].find(delimiter) {
            None => {
                out.push(&text[start..]);
                break;
            }
            Some(rel) => {
                let at = start + rel;
                out.push(&text[start..at]);
                start = at + delimiter.len_utf8();
                if start == text.len() {
                    break;
                }
            }
        }
    }
    out
}

fn start_ms(line: &Line) -> i32 {
    (line.start.value.microseconds() / 1000) as i32
}

fn end_ms(line: &Line) -> i32 {
    (line.end.value.microseconds() / 1000) as i32
}

fn record_of(host: &dyn VisualHost, id: LineId) -> Option<Line> {
    let session = host.session()?;
    if let Some(draft) = session.draft_record()
        && draft.id == id
    {
        return Some(draft);
    }
    session.document().line(id).map(|l| (**l).clone())
}

fn active_record(host: &dyn VisualHost) -> Option<Line> {
    record_of(host, host.active_line()?)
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

fn ensure_gesture(host: &mut dyn VisualHost, began: &mut bool) -> bool {
    if host.gesture().is_some() {
        return true;
    }
    if *began {
        return false;
    }
    let targets = host.batch_targets();
    let history = family_info(Family::Drawing).history.to_owned();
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

pub mod drawing_tags {
    use super::{
        DrawingTag, TagPattern, default_position, end_ms, find_tag_start, line_style,
        parse_drawing_tags, replace_found, start_ms, style_scale, tokens,
    };
    use crate::vector::{VectorPoint, legacy};
    use crate::view::PointF;
    use hikari_cmath_sys::ExactMaths;
    use hikari_subtitle::{Document, Line, SharedLine};

    pub fn parse_tags(txt: &str, names: &[&str], plain_text: bool) -> Vec<DrawingTag> {
        parse_drawing_tags(txt, names, plain_text)
    }

    pub fn drawing_size(alignment: i32, points: &[VectorPoint], without_alignment: bool) -> PointF {
        if (alignment == 7 && !without_alignment) || points.is_empty() {
            return PointF::new(0.0, 0.0);
        }
        let (mut minx, mut miny) = (f32::MAX, f32::MAX);
        let (mut maxx, mut maxy) = (-f32::MAX, -f32::MAX);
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
        if without_alignment {
            return sizes;
        }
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

    pub fn rotate(point: &mut VectorPoint, sin_angle: f32, cos_angle: f32, orgpivot: PointF) {
        let x = point.x + orgpivot.x;
        let y = point.y + orgpivot.y;
        point.x = (x * cos_angle) - (y * sin_angle) - orgpivot.x;
        point.y = (x * sin_angle) + (y * cos_angle) - orgpivot.y;
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct LineDrawing {
        pub position: PointF,
        pub scale: PointF,
        pub alignment: i32,
        pub vector_scale: Option<i32>,
        pub move_vals: [f64; 7],
        pub body: String,
        pub frz: f32,
        pub org: Option<PointF>,
        pub start: i32,
        pub end: i32,
    }

    impl Default for LineDrawing {
        fn default() -> Self {
            Self {
                position: PointF::default(),
                scale: PointF::new(1.0, 1.0),
                alignment: 2,
                vector_scale: None,
                move_vals: [0.0; 7],
                body: String::new(),
                frz: 0.0,
                org: None,
                start: 0,
                end: 0,
            }
        }
    }

    /// Matches `\\(pos|move)\(([^\)]+)\)`, returning the inner group 2 slice.
    fn match_pos_or_move(txt: &str) -> Option<&str> {
        let bytes = txt.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                let after = &txt[i + 1..];
                let prefix = if after.starts_with("pos(") {
                    4
                } else if after.starts_with("move(") {
                    5
                } else {
                    i += 1;
                    continue;
                };
                let start = i + 1 + prefix;
                if let Some(close_rel) = txt[start..].find(')')
                    && close_rel > 0
                {
                    return Some(&txt[start..start + close_rel]);
                }
            }
            i += 1;
        }
        None
    }

    /// Matches `\\<prefix>([0-9]+)`, returning the digit slice.
    fn match_backslash_digits<'a>(txt: &'a str, prefix: &str) -> Option<&'a str> {
        let bytes = txt.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'\\'
                && let Some(rest) = txt[i + 1..].strip_prefix(prefix)
            {
                let len = rest.bytes().take_while(u8::is_ascii_digit).count();
                if len > 0 {
                    return Some(&rest[..len]);
                }
            }
            i += 1;
        }
        None
    }

    pub fn read_line(
        document: &Document<SharedLine>,
        line: &Line,
        txt: &str,
        line_text: &str,
        script_width: i32,
        script_height: i32,
        move_table: [f64; 7],
    ) -> LineDrawing {
        let mut out = LineDrawing {
            move_vals: move_table,
            start: start_ms(line),
            end: end_ms(line),
            ..LineDrawing::default()
        };
        let current_style = line_style(document, &line.style);

        let mut ppos = PointF::new(0.0, 0.0);
        let mut foundpos = false;
        if let Some(txtpos) = match_pos_or_move(txt) {
            let mut ipos = 0usize;
            for token in tokens(txtpos, ',') {
                if ipos >= 6 {
                    break;
                }
                out.move_vals[ipos] = legacy::c_double(token).unwrap_or(0.0);
                ipos += 1;
            }
            out.move_vals[4] += f64::from(out.start);
            out.move_vals[5] += f64::from(out.start);
            out.move_vals[6] = ipos as f64;
            if ipos > 1 {
                ppos.x = out.move_vals[0] as f32;
                ppos.y = out.move_vals[1] as f32;
                foundpos = true;
            }
        } else {
            out.move_vals[6] = 0.0;
        }
        if out.move_vals[6] < 4.0 {
            // MUST KILL: dead stores, move_position replaces these times
            out.move_vals[4] = f64::from((out.start / 10) * 10);
            out.move_vals[5] = f64::from((out.start / 10) * 10);
        }

        let fscx = {
            let (f, found) = find_tag_start(txt, TagPattern::NumberTag("fscx"));
            if found {
                legacy::c_double(&f.finding).unwrap_or_else(|| style_scale(&current_style.scale_x))
            } else {
                style_scale(&current_style.scale_x)
            }
        };
        let fscy = {
            let (f, found) = find_tag_start(txt, TagPattern::NumberTag("fscy"));
            if found {
                legacy::c_double(&f.finding).unwrap_or_else(|| style_scale(&current_style.scale_y))
            } else {
                style_scale(&current_style.scale_y)
            }
        };
        out.scale.x = (fscx / 100.0) as f32;
        out.scale.y = (fscy / 100.0) as f32;

        let mut dscale = 1i32;
        if let Some(digits) = match_backslash_digits(txt, "p") {
            dscale = legacy::atoi(digits);
            out.vector_scale = Some(dscale);
        }
        if dscale > 1 {
            dscale = legacy::to_int(2.0_f32.exact_powf((dscale as f32) - 1.0));
        } else {
            dscale = 1;
        }
        out.scale.x /= dscale as f32;
        out.scale.y /= dscale as f32;

        let mut tmpan = legacy::atoi(&String::from_utf8_lossy(&current_style.alignment));
        if let Some(digits) = match_backslash_digits(txt, "an") {
            tmpan = legacy::atoi(digits);
        }
        out.alignment = i32::from(tmpan as u8);
        out.position = if foundpos {
            ppos
        } else {
            default_position(line, &current_style, tmpan, script_width, script_height)
        };

        let tags = parse_tags(line_text, &["p"], false);
        if tags.len() >= 2 {
            for tag in &tags[1..] {
                if tag.name == "p" {
                    let vscale = legacy::atoi(&tag.value);
                    if vscale > 0 {
                        out.vector_scale = Some(vscale);
                    }
                } else if tag.name == "pvector" {
                    out.body = tag.value.clone();
                    break;
                }
            }
        }

        let (f, found) = find_tag_start(txt, TagPattern::FrzOpt);
        if found {
            out.frz = legacy::c_double(&f.finding).unwrap_or(0.0) as f32;
        } else {
            out.frz = legacy::c_double(&String::from_utf8_lossy(&current_style.angle))
                .unwrap_or(0.0) as f32;
        }

        let (f, found) = find_tag_start(txt, TagPattern::OrgWithParen);
        if found {
            // MUST KILL: \org never parses, the finding keeps its "("
            let (fval, sval) = match f.finding.find(',') {
                Some(c) => (&f.finding[..c], &f.finding[c + 1..]),
                None => (f.finding.as_str(), ""),
            };
            if let (Some(orx), Some(ory)) = (legacy::c_double(fval), legacy::c_double(sval)) {
                out.org = Some(PointF::new(orx as f32, ory as f32));
            }
        }
        out
    }

    pub fn move_position(move_values: &mut [f64; 7], start: i32, end: i32, time: i32) -> PointF {
        if move_values[6] < 6.0 {
            move_values[4] = f64::from(start);
            move_values[5] = f64::from(end);
        }
        let tmpt = (f64::from(time) - move_values[4]) as f32;
        let tmpt1 = (move_values[5] - move_values[4]) as f32;
        let actime = tmpt / tmpt1;
        let (distx, disty) = if f64::from(time) < move_values[4] {
            (move_values[0] as f32, move_values[1] as f32)
        } else if f64::from(time) > move_values[5] {
            (move_values[2] as f32, move_values[3] as f32)
        } else {
            (
                (move_values[0] - ((move_values[0] - move_values[2]) * f64::from(actime))) as f32,
                (move_values[1] - ((move_values[1] - move_values[3]) * f64::from(actime))) as f32,
            )
        };
        PointF::new(distx, disty)
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct PutResult {
        pub text: String,
        pub start: usize,
        // MUST KILL: `end` is the replaced length, not an end position
        pub end: i32,
    }

    pub type SetScale<'a> = &'a mut dyn FnMut(&mut String, usize, &mut i32);

    pub fn put_drawing(
        mut txt: String,
        clip_body: &str,
        position: PointF,
        alignment: i32,
        mut set_scale: Option<SetScale<'_>>,
    ) -> PutResult {
        let mut has_p1 = true;
        let (found, isf) = find_tag_start(&txt, TagPattern::DigitsTag("p"));
        if !isf {
            replace_found(&found, "\\p1", &mut txt);
            has_p1 = false;
        }
        let (found, isf) = find_tag_start(&txt, TagPattern::PosOrMove);
        if !isf {
            let tag = format!(
                "\\pos({},{})",
                legacy::getfloat(position.x, "5.3f"),
                legacy::getfloat(position.y, "5.3f")
            );
            replace_found(&found, &tag, &mut txt);
        }
        let (found, isf) = find_tag_start(&txt, TagPattern::SingleDigitTag("an"));
        if !isf {
            let tag = format!("\\an{}", legacy::getfloat(alignment as f32, "1.0f"));
            replace_found(&found, &tag, &mut txt);
        }

        let mut units: Vec<u16> = txt.encode_utf16().collect();
        let mut bracket_pos: usize = 0;
        while let Some(rel) = units[bracket_pos..].iter().position(|&c| c == b'}' as u16) {
            bracket_pos += rel;
            if bracket_pos + 1 >= units.len() {
                break;
            }
            bracket_pos += 1;
            let starts_m = bracket_pos + 1 < units.len()
                && units[bracket_pos] == b'm' as u16
                && units[bracket_pos + 1] == b' ' as u16;
            let starts_brace = units[bracket_pos] == b'{' as u16;
            if !starts_m && !starts_brace {
                units.insert(bracket_pos, b'{' as u16);
                bracket_pos += 1;
                if let Some(open_rel) = units[bracket_pos..].iter().position(|&c| c == b'{' as u16)
                {
                    bracket_pos += open_rel;
                    units.insert(bracket_pos, b'}' as u16);
                } else {
                    units.push(b'}' as u16);
                    break;
                }
            }
        }

        let position_y = found.y as usize;
        let after_p1 = if position_y <= units.len() {
            &units[position_y..]
        } else {
            &[]
        };
        let after_bracket = match after_p1.iter().position(|&c| c == b'}' as u16) {
            Some(p) => (p + 1) as i32,
            None => 0,
        };
        let mut m_pos = after_bracket;
        if has_p1 {
            let ab = after_bracket.max(0) as usize;
            let after_p1_bracket = if ab <= after_p1.len() {
                &after_p1[ab..]
            } else {
                &[]
            };
            if let Some(rel) = after_p1_bracket
                .windows(2)
                .position(|w| w == [b'm' as u16, b' ' as u16])
            {
                m_pos = after_bracket + (rel as i32);
            } else {
                m_pos = after_bracket;
            }
        }
        let m_pos_u = m_pos.max(0) as usize;
        let start_m = if m_pos_u <= after_p1.len() {
            &after_p1[m_pos_u..]
        } else {
            &[]
        };
        let mut end_drawing = start_m
            .iter()
            .position(|&c| c == b'{' as u16)
            .map_or(-1i32, |p| p as i32);
        let mut p0 = "";
        if end_drawing == -1 {
            end_drawing = if has_p1 { start_m.len() as i32 } else { 0 };
            p0 = "{\\p0}";
        } else if !has_p1 {
            p0 = "{\\p0}";
        }
        let mut start_of_drawing = position_y.wrapping_add(m_pos as usize);
        let replace_len = end_drawing.max(0) as usize;
        let replacement: Vec<u16> = format!("{clip_body}{p0}").encode_utf16().collect();
        let s_clamped = start_of_drawing.min(units.len());
        let e_clamped = (s_clamped + replace_len).min(units.len());
        units.splice(s_clamped..e_clamped, replacement);
        txt = String::from_utf16_lossy(&units);
        if let Some(ref mut cb) = set_scale {
            let mut diff = 0i32;
            cb(&mut txt, start_of_drawing, &mut diff);
            start_of_drawing = ((start_of_drawing as isize) + (diff as isize)) as usize;
            end_drawing += diff;
        }
        PutResult {
            text: txt,
            start: start_of_drawing,
            end: end_drawing,
        }
    }
}

struct Placed {
    origin: PointF,
    scale: PointF,
    points: Vec<VectorPoint>,
}

fn place_drawing(line: &drawing_tags::LineDrawing) -> Placed {
    let origin = PointF::new(
        line.position.x / line.scale.x,
        line.position.y / line.scale.y,
    );
    let org = line.org.map_or(origin, |o| {
        PointF::new(o.x / line.scale.x, o.y / line.scale.y)
    });
    let mut points = parse_vector_points(&line.body);
    if points.is_empty() {
        return Placed {
            origin,
            scale: line.scale,
            points,
        };
    }
    let offsetxy = drawing_tags::drawing_size(line.alignment, &points, false);
    let orgpivot = PointF::new((org.x - origin.x).abs(), (org.y - origin.y).abs());
    let s = (-line.frz * DEG_TO_RAD).exact_sin();
    let c = (-line.frz * DEG_TO_RAD).exact_cos();
    for p in &mut points {
        p.x -= offsetxy.x;
        p.y -= offsetxy.y;
        if line.frz != 0.0 {
            p.x *= line.scale.x;
            p.y *= line.scale.y;
            drawing_tags::rotate(p, s, c, orgpivot);
            p.x /= line.scale.x;
            p.y /= line.scale.y;
        }
    }
    Placed {
        origin,
        scale: line.scale,
        points,
    }
}

fn contours_of(points: &[VectorPoint]) -> Vec<Vec<Point>> {
    let text = serialize_vector_points(points, "6.2f", PointF::default());
    read_drawing(text.as_bytes(), CURVE_TOLERANCE)
}

fn points_of(contours: &[Vec<Point>]) -> Vec<VectorPoint> {
    let mut out = Vec::new();
    for c in contours {
        if c.len() < 3 {
            continue;
        }
        for (i, pt) in c.iter().enumerate() {
            out.push(VectorPoint {
                x: pt.x as f32,
                y: pt.y as f32,
                kind: if i == 0 { 'm' } else { 'l' },
                start: i < 2,
                selected: false,
            });
        }
    }
    out
}

#[derive(Clone, Debug)]
struct DrawingState {
    scale: PointF,
    alignment: i32,
    // MUST KILL: const overlay() moves these for a \move drawing
    x: Cell<f32>,
    y: Cell<f32>,
    frz: f32,
    org: PointF,
    vector_scale: i32,
    move_vals: Cell<[f64; 7]>,
    start: i32,
    end: i32,
    shape_selection: i32,
    shape: i32,
    current: ShapePreset,
    shape_points: Vec<VectorPoint>,
    shape_size: PointF,
    shape_scale: PointF,
    rect: [PointF; 2],
    rect_visible: bool,
    shape_grabbed: i32,
    diff_x: i32,
    diff_y: i32,
    placed: bool,
    stroke_revision: u64,
    placed_start: usize,
    placed_end: usize,
    began: bool,
    in_key: bool,
    key_commit: bool,
    preview: Vec<Vec<Point>>,
    offset: f64,
    join: JoinType,
}

impl Default for DrawingState {
    fn default() -> Self {
        Self {
            scale: PointF::new(1.0, 1.0),
            alignment: 0,
            x: Cell::new(0.0),
            y: Cell::new(0.0),
            frz: 0.0,
            org: PointF::default(),
            vector_scale: 1,
            move_vals: Cell::new([0.0; 7]),
            start: 0,
            end: 0,
            shape_selection: 0,
            shape: -1,
            current: ShapePreset::default(),
            shape_points: Vec::new(),
            shape_size: PointF::default(),
            shape_scale: PointF::new(1.0, 1.0),
            rect: [PointF::default(); 2],
            rect_visible: false,
            shape_grabbed: -1,
            diff_x: 0,
            diff_y: 0,
            placed: false,
            stroke_revision: 0,
            placed_start: 0,
            placed_end: 0,
            began: false,
            in_key: false,
            key_commit: false,
            preview: Vec::new(),
            offset: 0.0,
            join: JoinType::Round,
        }
    }
}

impl DrawingState {
    fn frame(&self, host: &dyn VisualHost) -> VectorFrame {
        let v = host.view();
        VectorFrame {
            unit: unit_of(host),
            coeff_w: v.coeff_w() / self.scale.x,
            coeff_h: v.coeff_h() / self.scale.y,
            offset_x: self.x.get(),
            offset_y: self.y.get(),
            zoom_move: v.zoom_move(),
            zoom_scale: v.zoom_scale(),
            video_rect: v.video_rect(),
        }
    }

    fn sync_move(&self, host: &dyn VisualHost) {
        let mut mv = self.move_vals.get();
        if self.shape < 0 && mv[6] > 2.0 {
            let move_pos = drawing_tags::move_position(
                &mut mv,
                self.start,
                self.end,
                host.video_time_ms() as i32,
            );
            self.move_vals.set(mv);
            self.x.set(move_pos.x / self.scale.x);
            self.y.set(move_pos.y / self.scale.y);
        }
    }

    fn drawing_body(&self, editor_points: &[VectorPoint]) -> String {
        let mut points = editor_points.to_vec();
        if self.frz != 0.0 {
            let orgpivot = PointF::new(
                (self.org.x - self.x.get()).abs(),
                (self.org.y - self.y.get()).abs(),
            );
            let s = (self.frz * DEG_TO_RAD).exact_sin();
            let c = (self.frz * DEG_TO_RAD).exact_cos();
            for p in &mut points {
                p.x *= self.scale.x;
                p.y *= self.scale.y;
                drawing_tags::rotate(p, s, c, orgpivot);
                p.x /= self.scale.x;
                p.y /= self.scale.y;
            }
        }
        let offsetxy = drawing_tags::drawing_size(self.alignment, &points, false);
        serialize_vector_points(&points, "6.2f", offsetxy)
    }

    fn drawing_anchor(&self) -> PointF {
        if self.shape_points.is_empty() {
            return PointF::new(0.0, 0.0);
        }
        let (mut minx, mut miny) = (f32::MAX, f32::MAX);
        for &p in &self.shape_points {
            let px = p.x * self.shape_scale.x;
            let py = p.y * self.shape_scale.y;
            if px < minx {
                minx = px;
            }
            if py < miny {
                miny = py;
            }
        }
        PointF::new(-minx, -miny)
    }

    fn shape_body(&self) -> String {
        if !(self.shape_scale.x > 0.0 && self.rect_visible) {
            return String::new();
        }
        let mut offsetxy = self.drawing_anchor();
        let rectx = self.rect[0].x.min(self.rect[1].x);
        let recty = self.rect[0].y.min(self.rect[1].y);
        let rectx1 = self.rect[0].x.max(self.rect[1].x);
        let recty1 = self.rect[0].y.max(self.rect[1].y);
        offsetxy.x -= (self.x.get() - rectx) - 1.0;
        offsetxy.y -= (self.y.get() - recty) - 1.0;
        if self.alignment % 3 == 2 {
            offsetxy.x += (rectx1 - rectx) / 2.0;
        } else if self.alignment % 3 == 0 {
            offsetxy.x += rectx1 - rectx;
        }
        if self.alignment < 4 {
            offsetxy.y += recty1 - recty;
        } else if self.alignment < 7 {
            offsetxy.y += (recty1 - recty) / 2.0;
        }
        let mut points = self.shape_points.clone();
        for p in &mut points {
            p.x *= self.shape_scale.x;
            p.y *= self.shape_scale.y;
        }
        serialize_vector_points(&points, "6.2f", offsetxy)
    }

    fn body(&self, editor_points: &[VectorPoint]) -> String {
        if self.shape >= 0 {
            self.shape_body()
        } else {
            self.drawing_body(editor_points)
        }
    }

    fn set_scale_tags(&self, txt: &mut String, _position: usize, diff: &mut i32) {
        let old_len = txt.encode_utf16().count();
        if self.current.scaling_mode == ShapePreset::CHANGE_SCALE && self.shape_scale.x > 0.0 {
            let (f, _) = find_tag_start(txt, TagPattern::NumberTag("fscx"));
            let new_tag = format!(
                "\\fscx{}",
                legacy::getfloat(self.shape_scale.x * 100.0, "5.3f")
            );
            replace_found(&f, &new_tag, txt);
            if self.current.mode != ShapePreset::ONLY_SCALE_X {
                let (f, _) = find_tag_start(txt, TagPattern::NumberTag("fscy"));
                let new_tag = format!(
                    "\\fscy{}",
                    legacy::getfloat(self.shape_scale.y * 100.0, "5.3f")
                );
                replace_found(&f, &new_tag, txt);
            }
        }
        *diff = (txt.encode_utf16().count() as i32) - (old_len as i32);
    }

    fn apply(&mut self, editor_points: &[VectorPoint], host: &mut dyn VisualHost, commit: bool) {
        if commit && self.in_key {
            self.key_commit = true;
            return;
        }
        if !ensure_gesture(host, &mut self.began) {
            if commit {
                self.began = false;
            }
            return;
        }
        let clip_body = self.body(editor_points);
        let position = PointF::new(self.x.get() * self.scale.x, self.y.get() * self.scale.y);
        let targets: Vec<LineId> = host
            .gesture()
            .map(|g| g.targets().to_vec())
            .unwrap_or_default();
        let has_shape_selection = self.shape_selection != 0;
        if targets.len() > 1 {
            for id in targets {
                let Some((_, original, tl)) = current_text(host, id) else {
                    continue;
                };
                let next = if has_shape_selection {
                    let mut cb =
                        |t: &mut String, p: usize, d: &mut i32| self.set_scale_tags(t, p, d);
                    drawing_tags::put_drawing(
                        original.clone(),
                        &clip_body,
                        position,
                        self.alignment,
                        Some(&mut cb),
                    )
                    .text
                } else {
                    drawing_tags::put_drawing(
                        original.clone(),
                        &clip_body,
                        position,
                        self.alignment,
                        None,
                    )
                    .text
                };
                stage(host, id, tl, &original, &next);
            }
        } else if !commit
            && let Some(&id) = targets.first()
            && let Some((mut current, original, tl)) = current_text(host, id)
        {
            let cur_u16_len = current.encode_utf16().count();
            let clip_u16_len = clip_body.encode_utf16().count();
            if !self.placed || self.placed_start > cur_u16_len {
                let put = if has_shape_selection {
                    let mut cb =
                        |t: &mut String, p: usize, d: &mut i32| self.set_scale_tags(t, p, d);
                    drawing_tags::put_drawing(
                        current,
                        &clip_body,
                        position,
                        self.alignment,
                        Some(&mut cb),
                    )
                } else {
                    drawing_tags::put_drawing(current, &clip_body, position, self.alignment, None)
                };
                current = put.text;
                self.placed = true;
                self.placed_start = put.start;
                self.placed_end = put.start + clip_u16_len;
            } else {
                let mut units: Vec<u16> = current.encode_utf16().collect();
                let start = self.placed_start.min(units.len());
                let end = self.placed_end.min(units.len());
                let rep: Vec<u16> = clip_body.encode_utf16().collect();
                units.splice(start..end, rep);
                current = String::from_utf16_lossy(&units);
                self.placed_end = self.placed_start + clip_u16_len;
            }
            stage(host, id, tl, &original, &current);
        }
        if commit {
            self.began = false;
            let _ = host.commit_gesture();
        }
    }

    fn point_to_video(&self, point: PointF, host: &dyn VisualHost) -> PointF {
        let f = self.frame(host);
        PointF::new(
            ((point.x / f.coeff_w) - f.zoom_move.x) * f.zoom_scale.x,
            ((point.y / f.coeff_h) - f.zoom_move.y) * f.zoom_scale.y,
        )
    }

    fn point_to_subtitles(&self, x: f32, y: f32, host: &dyn VisualHost) -> PointF {
        let f = self.frame(host);
        PointF::new(
            ((x / f.zoom_scale.x) + f.zoom_move.x) * f.coeff_w,
            ((y / f.zoom_scale.y) + f.zoom_move.y) * f.coeff_h,
        )
    }

    fn hit_test(&mut self, pos: PointF, diff: bool, host: &dyn VisualHost) -> i32 {
        let (mut result_x, mut result_y, mut result_inside) = (0, 0, 0);
        let (mut oldpointx, mut oldpointy) = (0, 0);
        let grab = 5.0 * unit_of(host);
        for i in 0..2 {
            let point = self.point_to_video(self.rect[i], host);
            if (pos.x - point.x).abs() < grab {
                if diff {
                    self.diff_x = legacy::to_int(point.x - pos.x);
                }
                result_x |= (i as i32) + 1;
            }
            if (pos.y - point.y).abs() < grab {
                if diff {
                    self.diff_y = legacy::to_int(point.y - pos.y);
                }
                result_y |= ((i as i32) + 1) * 4;
            }
            if i != 0 {
                let x_in = result_x != 0
                    || ((oldpointx as f32) <= point.x
                        && (oldpointx as f32) <= pos.x
                        && point.x >= pos.x)
                    || ((oldpointx as f32) >= point.x
                        && (oldpointx as f32) >= pos.x
                        && point.x <= pos.x);
                result_inside |= if x_in { INSIDE } else { OUTSIDE };
                // MUST KILL: the y test compares oldpointx with point.x
                let y_in = result_y != 0
                    || ((oldpointx as f32) <= point.x
                        && (oldpointy as f32) <= pos.y
                        && point.y >= pos.y)
                    || ((oldpointx as f32) >= point.x
                        && (oldpointy as f32) >= pos.y
                        && point.y <= pos.y);
                result_inside |= if y_in { INSIDE } else { OUTSIDE };
            } else {
                oldpointx = legacy::to_int(point.x);
                oldpointy = legacy::to_int(point.y);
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
        if self.rect[1].y < self.rect[0].y {
            let tmp = self.rect[0].y;
            self.rect[0].y = self.rect[1].y;
            self.rect[1].y = tmp;
        }
        if self.rect[1].x < self.rect[0].x {
            let tmp = self.rect[0].x;
            self.rect[0].x = self.rect[1].x;
            self.rect[1].x = tmp;
        }
    }

    fn set_drawing_scale(&mut self) {
        if self.rect_visible {
            let rectx = self.rect[0].x.min(self.rect[1].x);
            let recty = self.rect[0].y.min(self.rect[1].y);
            let rectx1 = self.rect[0].x.max(self.rect[1].x);
            let recty1 = self.rect[0].y.max(self.rect[1].y);
            if rectx >= rectx1 - 10.0 {
                self.shape_scale.x = 0.0;
            } else {
                self.shape_scale.x = (rectx1 - rectx) / self.shape_size.x;
            }
            if recty >= recty1 - 10.0 {
                self.shape_scale.y = 0.0;
            } else {
                self.shape_scale.y = (recty1 - recty) / self.shape_size.y;
            }
        }
    }

    // MUST KILL: keeps the preset's proportions, not a square
    fn set_square_shape(&mut self, axis_x: bool) {
        let rectx = self.rect[0].x.min(self.rect[1].x);
        let rectx1 = self.rect[0].x.max(self.rect[1].x);
        let recty = self.rect[0].y.min(self.rect[1].y);
        let recty1 = self.rect[0].y.max(self.rect[1].y);
        let aspect_ratio = if self.shape_size.y == 0.0 {
            1.0
        } else {
            self.shape_size.x / self.shape_size.y
        };
        if axis_x {
            let height = recty + ((rectx1 - rectx) / aspect_ratio);
            if self.rect[0].y > self.rect[1].y {
                self.rect[0].y = height;
            } else {
                self.rect[1].y = height;
            }
        } else {
            let width = rectx + ((recty1 - recty) * aspect_ratio);
            if self.rect[0].x > self.rect[1].x {
                self.rect[0].x = width;
            } else {
                self.rect[1].x = width;
            }
        }
    }

    fn offset_result(
        &self,
        editor_points: &[VectorPoint],
        host: &dyn VisualHost,
    ) -> Vec<Vec<Point>> {
        if self.shape >= 0 || editor_points.is_empty() {
            return Vec::new();
        }
        let scale = f64::from(self.scale.x + self.scale.y) / 2.0;
        let delta = if scale > 0.0 {
            self.offset / scale
        } else {
            self.offset
        };
        host.shape_clipper()
            .offset(&contours_of(editor_points), delta, self.join, 2.0)
    }

    fn pathfinder_operand(&self, host: &dyn VisualHost) -> Option<(Vec<Vec<Point>>, bool)> {
        let active = active_record(host)?;
        let session = host.session()?;
        let sx = f64::from(self.scale.x);
        let sy = f64::from(self.scale.y);
        let mx = f64::from(self.x.get());
        let my = f64::from(self.y.get());
        let to_editor = |mut contours: Vec<Vec<Point>>, origin: PointF, scale: PointF| {
            for c in &mut contours {
                for p in c {
                    p.x = (f64::from(origin.x) + p.x) * f64::from(scale.x) / sx - mx;
                    p.y = (f64::from(origin.y) + p.y) * f64::from(scale.y) / sy - my;
                }
            }
            contours
        };
        let clipped = clip::read_vector(&edited_text(host, &active));
        if !clipped.body.is_empty() {
            let unit = 1.0_f32 / (clipped.divisor as f32);
            let contours = to_editor(
                contours_of(&parse_vector_points(&clipped.body)),
                PointF::new(0.0, 0.0),
                PointF::new(unit, unit),
            );
            return Some((contours, true));
        }
        let mut operands = Vec::new();
        let mut count = 0usize;
        for id in host.batch_targets() {
            if id == active.id {
                continue;
            }
            let Some(record) = record_of(host, id) else {
                continue;
            };
            let text = edited_text(host, &record);
            let line = drawing_tags::read_line(
                session.document(),
                &record,
                &text,
                &text,
                host.view().script_width(),
                host.view().script_height(),
                [0.0; 7],
            );
            let placed = place_drawing(&line);
            if placed.points.is_empty() {
                continue;
            }
            count += 1;
            operands.extend(to_editor(
                contours_of(&placed.points),
                placed.origin,
                placed.scale,
            ));
            operands.push(Vec::new());
        }
        if count == 0 {
            None
        } else {
            Some((operands, false))
        }
    }

    fn pathfinder_result(
        &self,
        editor_points: &[VectorPoint],
        op: i32,
        host: &dyn VisualHost,
    ) -> Option<(Vec<Vec<Point>>, bool)> {
        if op < 0
            || (op as usize) >= PATHFINDER_OPS.len()
            || self.shape >= 0
            || editor_points.is_empty()
        {
            return None;
        }
        let (operands, from_clip) = self.pathfinder_operand(host)?;
        let clipper = host.shape_clipper();
        let combine_op = PATHFINDER_OPS[op as usize];
        let mut result = contours_of(editor_points);
        let mut next = Vec::new();
        for c in operands {
            if !c.is_empty() {
                next.push(c);
                continue;
            }
            result = clipper.combine(&result, &next, combine_op);
            next.clear();
        }
        if !next.is_empty() {
            result = clipper.combine(&result, &next, combine_op);
        }
        Some((result, from_clip))
    }
}

struct DrawingCallbacks<'a> {
    state: &'a mut DrawingState,
    host: &'a mut dyn VisualHost,
}

impl VectorCallbacks for DrawingCallbacks<'_> {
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

#[derive(Clone, Debug)]
pub struct DrawingTool {
    editor: VectorEditor,
    state: DrawingState,
}

impl Default for DrawingTool {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawingTool {
    pub fn new() -> Self {
        let mut editor = VectorEditor::new();
        editor.drawing = true;
        editor.mode_count = 6;
        Self {
            editor,
            state: DrawingState::default(),
        }
    }

    pub fn editor(&self) -> &VectorEditor {
        &self.editor
    }

    pub fn editor_mut(&mut self) -> &mut VectorEditor {
        &mut self.editor
    }

    pub fn frame(&self, host: &dyn VisualHost) -> VectorFrame {
        self.state.frame(host)
    }

    pub fn position(&self) -> PointF {
        PointF::new(self.state.x.get(), self.state.y.get())
    }

    pub const fn scale(&self) -> PointF {
        self.state.scale
    }

    pub const fn alignment(&self) -> i32 {
        self.state.alignment
    }

    pub const fn frz(&self) -> f32 {
        self.state.frz
    }

    pub const fn org(&self) -> PointF {
        self.state.org
    }

    pub const fn vector_scale(&self) -> i32 {
        self.state.vector_scale
    }

    pub fn move_values(&self) -> [f64; 7] {
        self.state.move_vals.get()
    }

    pub const fn shape_selection(&self) -> i32 {
        self.state.shape_selection
    }

    pub const fn shape(&self) -> i32 {
        self.state.shape
    }

    pub fn shape_points(&self) -> &[VectorPoint] {
        &self.state.shape_points
    }

    pub const fn shape_size(&self) -> PointF {
        self.state.shape_size
    }

    pub const fn shape_scale(&self) -> PointF {
        self.state.shape_scale
    }

    pub const fn rectangle(&self, i: usize) -> PointF {
        self.state.rect[i]
    }

    pub const fn rectangle_visible(&self) -> bool {
        self.state.rect_visible
    }

    pub const fn shape_grabbed(&self) -> i32 {
        self.state.shape_grabbed
    }

    pub fn body(&self) -> String {
        self.state.body(&self.editor.points)
    }

    pub fn preview(&self) -> &[Vec<Point>] {
        &self.state.preview
    }

    pub const fn offset_width(&self) -> f64 {
        self.state.offset
    }

    pub const fn offset_join(&self) -> JoinType {
        self.state.join
    }

    fn read_active(&mut self, host: &dyn VisualHost) {
        self.editor.points.clear();
        let Some(active) = active_record(host) else {
            return;
        };
        let Some(session) = host.session() else {
            return;
        };
        let text = edited_text(host, &active);
        let line = drawing_tags::read_line(
            session.document(),
            &active,
            &text,
            &text,
            host.view().script_width(),
            host.view().script_height(),
            self.state.move_vals.get(),
        );
        self.state.scale = line.scale;
        self.state.alignment = line.alignment;
        if let Some(vs) = line.vector_scale {
            self.state.vector_scale = vs;
        }
        self.state.move_vals.set(line.move_vals);
        self.state.start = line.start;
        self.state.end = line.end;
        let mx = line.position.x / self.state.scale.x;
        let my = line.position.y / self.state.scale.y;
        self.state.x.set(mx);
        self.state.y.set(my);
        self.state.frz = line.frz;
        self.state.org = line.org.map_or(PointF::new(mx, my), |o| {
            PointF::new(o.x / self.state.scale.x, o.y / self.state.scale.y)
        });
        self.editor.points = place_drawing(&line).points;
    }

    pub fn change_shape(&mut self, list_selection: i32, from_toolbar: bool, host: &dyn VisualHost) {
        let shape_selection_new = list_selection;
        if let Some(shapes) = host.shape_presets()
            && !shapes.is_empty()
            && shape_selection_new - 1 != self.state.shape
        {
            if shape_selection_new <= 0 {
                self.state.shape = -1;
            } else {
                self.state.shape = if (shape_selection_new as usize) > shapes.len() {
                    (shapes.len() - 1) as i32
                } else {
                    shape_selection_new - 1
                };
                self.state.current = shapes[self.state.shape as usize].clone();
                self.state.shape_points = parse_vector_points(&self.state.current.shape);
                self.state.shape_size = drawing_tags::drawing_size(
                    self.state.alignment,
                    &self.state.shape_points,
                    true,
                );
            }
        }
        if shape_selection_new == 0 && self.state.shape_selection != 0 && from_toolbar {
            self.state.shape_selection = shape_selection_new;
            self.read_active(host);
            self.editor.normalise_first();
        }
        self.state.shape_selection = shape_selection_new;
    }

    pub fn presets_changed(&mut self, list_selection: i32, host: &mut dyn VisualHost, shown: bool) {
        if self.state.shape >= 0 {
            self.state.shape = NO_PRESET_READ;
        }
        self.change_shape(list_selection, shown, host);
        if self.state.shape == NO_PRESET_READ {
            self.state.shape = -1;
        }
        if shown {
            host.tool_changed();
        }
    }

    fn shape_pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        let click = event.kind == PointerKind::Press && event.button == PointerButton::Left;
        let holding = event.left_down && event.kind != PointerKind::Release;
        let (mut x, mut y) = (event.x, event.y);
        let f = self.state.frame(host);
        if event.kind == PointerKind::Release {
            if self.state.rect_visible {
                if self.state.rect[1].y == self.state.rect[0].y
                    || self.state.rect[1].x == self.state.rect[0].x
                {
                    self.state.rect_visible = false;
                }
                self.state.sort_points();
            }
            if self.state.rect_visible {
                self.state.set_drawing_scale();
                self.state.apply(&self.editor.points, host, true);
            } else if host.gesture().is_some() && self.state.began {
                self.state.began = false;
                host.cancel_gesture();
            }
            if !host.has_arrow() {
                host.set_pointer_shape(PointerShape::Arrow);
            }
        }
        if !event.left_down && self.state.rect_visible {
            let test = self
                .state
                .hit_test(PointF::new(x as f32, y as f32), false, host);
            host.set_pointer_shape(if test < INSIDE {
                edge_pointer_shape(test)
            } else {
                PointerShape::Arrow
            });
        }
        if event.kind == PointerKind::Press
            && event.button == PointerButton::Left
            && host.gesture().is_none()
        {
            self.state.began = false;
        }
        if click {
            self.state.shape_grabbed = OUTSIDE;
            let point = self.state.point_to_subtitles(x as f32, y as f32, host);
            if self.state.rect_visible {
                self.state.shape_grabbed =
                    self.state
                        .hit_test(PointF::new(x as f32, y as f32), true, host);
                if self.state.shape_grabbed == INSIDE
                    && self.state.rect[0].x <= point.x
                    && self.state.rect[1].x >= point.x
                    && self.state.rect[0].y <= point.y
                    && self.state.rect[1].y >= point.y
                {
                    self.state.diff_x = x;
                    self.state.diff_y = y;
                }
            }
            if !self.state.rect_visible || self.state.shape_grabbed == OUTSIDE {
                self.state.rect[0] = point;
                self.state.rect[1] = point;
                self.state.shape_grabbed = OUTSIDE;
                self.state.rect_visible = true;
            }
        } else if holding && self.state.shape_grabbed != -1 {
            let mut axis_x = true;
            let grabbed = self.state.shape_grabbed;
            if grabbed < INSIDE {
                if (grabbed & LEFT) != 0 || (grabbed & RIGHT) != 0 {
                    x = x.clamp(f.video_rect.left, f.video_rect.right);
                    let pos_in_table = usize::from((grabbed & RIGHT) != 0);
                    self.state.rect[pos_in_table].x =
                        ((((x + self.state.diff_x) as f32) / f.zoom_scale.x) + f.zoom_move.x)
                            * f.coeff_w;
                    if (grabbed & LEFT) != 0 && self.state.rect[0].x > self.state.rect[1].x {
                        self.state.rect[0].x = self.state.rect[1].x;
                    }
                    if (grabbed & RIGHT) != 0 && self.state.rect[1].x < self.state.rect[0].x {
                        self.state.rect[1].x = self.state.rect[0].x;
                    }
                }
                if (grabbed & TOP) != 0 || (grabbed & BOTTOM) != 0 {
                    axis_x = false;
                    y = y.clamp(f.video_rect.top, f.video_rect.bottom);
                    let pos_in_table = usize::from((grabbed & BOTTOM) != 0);
                    self.state.rect[pos_in_table].y =
                        ((((y + self.state.diff_y) as f32) / f.zoom_scale.y) + f.zoom_move.y)
                            * f.coeff_h;
                    if (grabbed & TOP) != 0 && self.state.rect[0].y > self.state.rect[1].y {
                        self.state.rect[0].y = self.state.rect[1].y;
                    }
                    if (grabbed & BOTTOM) != 0 && self.state.rect[1].y < self.state.rect[0].y {
                        self.state.rect[1].y = self.state.rect[0].y;
                    }
                }
            } else if grabbed == INSIDE {
                let movex = (((x - self.state.diff_x) as f32) / f.zoom_scale.x) * f.coeff_w;
                let movey = (((y - self.state.diff_y) as f32) / f.zoom_scale.y) * f.coeff_h;
                self.state.rect[0].x += movex;
                self.state.rect[0].y += movey;
                self.state.rect[1].x += movex;
                self.state.rect[1].y += movey;
                self.state.diff_x = x;
                self.state.diff_y = y;
            } else if grabbed == OUTSIDE {
                self.state.rect[1] = self.state.point_to_subtitles(x as f32, y as f32, host);
            }
            let both_scale_x = self.state.current.mode == ShapePreset::BOTH_SCALE_X;
            if ((both_scale_x && !event.shift) || (!both_scale_x && event.shift))
                && grabbed != INSIDE
            {
                self.state.set_square_shape(axis_x);
            }
            self.state.set_drawing_scale();
            if self.state.rect_visible {
                self.state.apply(&self.editor.points, host, false);
            }
        }
    }

    fn commit_points(&mut self, host: &mut dyn VisualHost) {
        self.state.began = false;
        self.state.apply(&self.editor.points, host, false);
        if host.gesture().is_some() {
            self.state.apply(&self.editor.points, host, true);
        }
        self.state.began = false;
    }

    fn commit_contours(
        &mut self,
        result: &[Vec<Point>],
        drop_clip: bool,
        host: &mut dyn VisualHost,
    ) {
        let Some(active) = host.active_line() else {
            return;
        };
        let history = family_info(Family::Drawing).history.to_owned();
        if host.begin_gesture(vec![active], history).is_err() {
            host.bell();
            return;
        }
        self.editor.points = points_of(result);
        let Some((_, text, tl)) = current_text(host, active) else {
            host.cancel_gesture();
            return;
        };
        let pos = PointF::new(
            self.state.x.get() * self.state.scale.x,
            self.state.y.get() * self.state.scale.y,
        );
        let mut after =
            drawing_tags::put_drawing(text.clone(), &self.body(), pos, self.state.alignment, None)
                .text;
        if drop_clip {
            after = clip::put_vector(after, "", None);
        }
        stage(host, active, tl, &text, &after);
        self.state.preview.clear();
        self.state.placed = false;
        let _ = host.commit_gesture();
        host.tool_changed();
    }
}

impl VisualTool for DrawingTool {
    fn family(&self) -> Family {
        Family::Drawing
    }

    fn presets_changed(&mut self, selection: i32, host: &mut dyn VisualHost, shown: bool) {
        Self::presets_changed(self, selection, host, shown);
    }

    fn takes_wheel(&self, shift: bool, control: bool) -> bool {
        !shift && !control
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.editor.end_drag();
        self.state.in_key = false;
        self.state.key_commit = false;
        self.state.placed = false;
        self.change_shape(self.state.shape_selection, false, host);
        self.read_active(host);
        if self.state.shape < 0 {
            self.editor.normalise_first();
        }
        self.state.sync_move(host);
        self.state.preview = if self.state.offset != 0.0 {
            self.state.offset_result(&self.editor.points, host)
        } else {
            Vec::new()
        };
        self.editor.forget_stroke();
        self.editor.smoothing = host
            .freehand_smoothing(self.family())
            .unwrap_or(DEFAULT_SMOOTHING);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        self.state.sync_move(host);
        if self.state.shape >= 0 {
            self.shape_pointer(event, host);
            host.tool_changed();
            return;
        }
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
        let frame = self.state.frame(host);
        {
            let mut cb = DrawingCallbacks {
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
        // MUST KILL: with a shape chosen, keys move the Line's points but write the shape
        self.state.sync_move(host);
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
        let frame = self.state.frame(host);
        let used = {
            let mut cb = DrawingCallbacks {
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
        if self.state.shape < 0 {
            self.state.sync_move(host);
            self.editor.draw(&mut out, &self.state.frame(host));
            if !self.state.preview.is_empty() {
                let mut polygon = OverlayPolygon {
                    points: Vec::new(),
                    fill: PREVIEW_FILL,
                    border: PREVIEW_BORDER,
                    more: Vec::new(),
                    above: true,
                };
                let (mx, my) = (self.state.x.get(), self.state.y.get());
                for c in &self.state.preview {
                    let pts: Vec<PointF> = c
                        .iter()
                        .map(|p| {
                            self.state
                                .point_to_video(PointF::new(p.x as f32 + mx, p.y as f32 + my), host)
                        })
                        .collect();
                    if polygon.points.is_empty() {
                        polygon.points = pts;
                    } else {
                        polygon.more.push(pts);
                    }
                }
                out.polygons.push(polygon);
            }
            return out;
        }
        if self.state.rect_visible {
            let p1 = self.state.point_to_video(self.state.rect[0], host);
            let p2 = self.state.point_to_video(self.state.rect[1], host);
            let v4 = [p1, PointF::new(p2.x, p1.y), p2, PointF::new(p1.x, p2.y), p1];
            for i in 0..4 {
                out.lines.push(OverlayLine {
                    from: v4[i],
                    to: v4[i + 1],
                    width: 1.0,
                    argb: SHAPE_RECTANGLE_COLOUR,
                });
            }
            out.named.push(NamedHandle {
                path: vec![v4[0], v4[1], v4[2], v4[3]],
                reach: 5.0 * out.unit,
                name: 2,
                closed: true,
                filled: true,
            });
        }
        out
    }

    fn options(&self, host: &dyn VisualHost) -> Vec<ToolOption> {
        const MODES: [(&str, &str); 6] = [
            ("vector-drag", "Move points"),
            ("vector-line", "Add line"),
            ("vector-bezier", "Add Bézier curve"),
            ("vector-bspline", "Add B-spline"),
            ("vector-point", "Add separate point"),
            ("vector-delete", "Delete point"),
        ];
        let free = self.state.shape_selection == 0;
        let mut out = Vec::with_capacity(11);
        for (i, &(icon, label)) in MODES.iter().enumerate() {
            out.push(ToolOption {
                name: format!("mode{i}"),
                kind: ToolOptionKind::Toggle,
                icon_role: icon.to_owned(),
                tooltip_key: label.to_owned(),
                checked: free && self.editor.mode == i as i32,
                enabled: free,
                group: "Points".to_owned(),
                ..ToolOption::default()
            });
            if i as i32 == VectorEditor::SPLINE {
                out.push(freehand_option(&self.editor, free));
            }
        }
        let presets = host.shape_presets().unwrap_or(&[]);
        out.push(ToolOption {
            name: "shape".to_owned(),
            kind: ToolOptionKind::Choice,
            icon_role: "shape-presets".to_owned(),
            list_ends: true,
            group: "Shape".to_owned(),
            tooltip_key: concat!(
                "List of ASS drawings with an edit option.\n",
                "After choosing a drawing from the list, put the cursor\n",
                "where the drawing should start, then hold the left mouse button and drag."
            )
            .to_owned(),
            choices: shape_list_choices(presets),
            index: self.state.shape_selection,
            ..ToolOption::default()
        });
        if !free {
            return out;
        }
        let drawn =
            self.state.shape < 0 && !self.editor.points.is_empty() && host.session().is_some();
        out.push(ToolOption {
            name: "pathfinder".to_owned(),
            kind: ToolOptionKind::Choice,
            icon_role: "shape-unite".to_owned(),
            tooltip_key: "Pathfinder: combine the drawing with the line’s clip, or with the other picked lines in Grid order".to_owned(),
            choices: vec![
                "Unite".to_owned(),
                "Subtract".to_owned(),
                "Intersect".to_owned(),
                "Exclude".to_owned(),
            ],
            choice_roles: vec![
                "shape-unite".to_owned(),
                "shape-subtract".to_owned(),
                "shape-intersect".to_owned(),
                "shape-exclude".to_owned(),
            ],
            index: -1,
            enabled: drawn && self.state.pathfinder_operand(host).is_some(),
            group: "Shape".to_owned(),
            ..ToolOption::default()
        });
        let join_index = JOIN_TYPES
            .iter()
            .position(|&j| j == self.state.join)
            .unwrap_or(1) as i32;
        out.push(ToolOption {
            name: "join".to_owned(),
            kind: ToolOptionKind::Switch,
            tooltip_key: "Offset corners".to_owned(),
            choices: vec!["Miter".to_owned(), "Round".to_owned(), "Square".to_owned()],
            index: join_index,
            group: "Offset".to_owned(),
            after_values: true,
            ..ToolOption::default()
        });
        out.push(ToolOption {
            name: "offset".to_owned(),
            kind: ToolOptionKind::Action,
            icon_role: "shape-offset".to_owned(),
            tooltip_key: "Apply offset".to_owned(),
            enabled: drawn && self.state.offset != 0.0,
            after_values: true,
            ..ToolOption::default()
        });
        out
    }

    fn set_option(&mut self, name: &str, value: i32, host: &mut dyn VisualHost) -> bool {
        if name == "shape" {
            self.change_shape(value, true, host);
            host.tool_changed();
            return true;
        }
        if self.state.shape_selection != 0 {
            return false;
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
        if name == "join" && value >= 0 && (value as usize) < JOIN_TYPES.len() {
            self.state.join = JOIN_TYPES[value as usize];
            self.state.preview = if self.state.offset != 0.0 {
                self.state.offset_result(&self.editor.points, host)
            } else {
                Vec::new()
            };
            host.tool_changed();
            return true;
        }
        if name == "pathfinder" || name == "offset" {
            if self.state.shape >= 0 || self.editor.points.is_empty() {
                return false;
            }
            let (result, from_clip) = if name == "offset" {
                if self.state.offset == 0.0 {
                    return false;
                }
                (self.state.offset_result(&self.editor.points, host), false)
            } else {
                let Some(pair) = self
                    .state
                    .pathfinder_result(&self.editor.points, value, host)
                else {
                    return false;
                };
                pair
            };
            if result.is_empty() {
                host.bell();
                host.notice(ToolNotice::EmptyDrawingResult);
                return false;
            }
            if name == "offset" {
                self.state.offset = 0.0;
            }
            self.commit_contours(&result, from_clip, host);
            return true;
        }
        false
    }

    fn values(&self, host: &dyn VisualHost) -> Vec<ToolValue> {
        if self.state.shape_selection != 0 || host.session().is_none() {
            return Vec::new();
        }
        let mut out = freehand_values(&self.editor);
        out.push(ToolValue {
            name: "offset".to_owned(),
            label: "Offset".to_owned(),
            text: legacy::getfloat(self.state.offset as f32, "5.2f"),
            editable: true,
            group: "Offset".to_owned(),
            step: 0.1,
            ..ToolValue::default()
        });
        out
    }

    fn set_value(
        &mut self,
        name: &str,
        text: &str,
        host: &mut dyn VisualHost,
        _edit: ValueEdit,
    ) -> bool {
        if self.state.shape_selection == 0
            && let Some(smoothing) = smoothing_of(name, text)
        {
            self.editor.smoothing = smoothing;
            host.set_freehand_smoothing(self.family(), smoothing);
            if self.editor.stroke_curves().is_some() && host.undo_step(self.state.stroke_revision) {
                self.editor.refit_stroke();
                self.state.placed = false;
                self.commit_points(host);
                self.state.stroke_revision = host.session().map_or(0, |s| s.revision());
            } else {
                self.editor.forget_stroke();
            }
            host.tool_changed();
            return true;
        }
        if name != "offset" || self.state.shape_selection != 0 {
            return false;
        }
        let Some(value) = parse_value(text) else {
            return false;
        };
        self.state.offset = value;
        self.state.preview = if self.state.offset != 0.0 {
            self.state.offset_result(&self.editor.points, host)
        } else {
            Vec::new()
        };
        host.tool_changed();
        true
    }

    fn preview_option(&mut self, name: &str, index: i32, host: &mut dyn VisualHost) {
        if name != "pathfinder" {
            return;
        }
        let result = if index >= 0 {
            self.state
                .pathfinder_result(&self.editor.points, index, host)
                .map(|(r, _)| r)
        } else {
            None
        };
        self.state.preview = result.unwrap_or_else(|| {
            if self.state.offset != 0.0 {
                self.state.offset_result(&self.editor.points, host)
            } else {
                Vec::new()
            }
        });
    }

    fn segment_at(&self, pos: PointF, host: &dyn VisualHost) -> Option<Segment> {
        if self.state.shape_selection != 0 || self.state.shape >= 0 || !host.view().has_video() {
            return None;
        }
        self.editor.segment_at(pos, &self.state.frame(host))
    }

    fn edit_segment(
        &mut self,
        segment: Segment,
        edit: SegmentEdit,
        pos: PointF,
        host: &mut dyn VisualHost,
    ) -> bool {
        if self.state.shape_selection != 0 || self.state.shape >= 0 || !host.view().has_video() {
            return false;
        }
        let frame = self.state.frame(host);
        if !self.editor.edit_segment(segment, edit, pos, &frame) {
            return false;
        }
        self.editor.normalise_first();
        self.commit_points(host);
        host.tool_changed();
        true
    }
}
