use hikari_ass::legacy::atoi_saturating;
use hikari_cmath_sys::ExactMaths;
use hikari_document::SubtitleDocument;
use hikari_subtitle::{IntField, Line, LineId, LineVisibility};

use crate::format::{atof_str, atoi_str, parse_c_double};
use crate::style::{StyleValues, text_measure_style};
use crate::tools::{
    Family, Overlay, OverlayCircle, OverlayLine, OverlayPolygon, ToolNotice, shows_translations,
};
use crate::transform::{Context, line_style, parse_drawing_tags};
use crate::vector::{flatten_curve, parse_vector_points};
use crate::view::{PointF, VideoView};

pub const HELPER_COLOUR: u32 = 0xFFFF_00FF;

pub fn script_line<'a>(state: &'a Context<'a>, id: LineId) -> Option<&'a Line> {
    if let Some(active) = &state.active
        && active.id == id
    {
        return Some(active);
    }
    state.document.and_then(|d| d.line(id).map(|l| &**l))
}

pub fn edits_translation(document: Option<&SubtitleDocument>, line: &Line) -> bool {
    document.is_some_and(shows_translations) && !line.translation().is_empty()
}

pub fn line_text(document: Option<&SubtitleDocument>, line: &Line) -> String {
    let bytes = if edits_translation(document, line) {
        line.translation()
    } else {
        &line.text
    };
    String::from_utf8_lossy(bytes).into_owned()
}

fn margin_or(field: &IntField, style_value: &[u8]) -> i32 {
    if field.value != 0 {
        field.value as i32
    } else {
        atoi_saturating(style_value)
    }
}

pub fn default_position(
    line: &Line,
    style: &StyleValues,
    an: i32,
    width: i32,
    height: i32,
) -> PointF {
    let x = if an % 3 == 2 {
        let ml = margin_or(&line.margin_left, &style.margin_left);
        let mr = margin_or(&line.margin_right, &style.margin_right);
        ((width + ml - mr) as f32) / 2.0
    } else if an % 3 == 0 {
        let mr = margin_or(&line.margin_right, &style.margin_right) as f32;
        width as f32 - mr
    } else {
        margin_or(&line.margin_left, &style.margin_left) as f32
    };
    let y = if an < 4 {
        let mv = margin_or(&line.margin_vertical, &style.margin_vertical) as f32;
        height as f32 - mv
    } else if an < 7 {
        (height as f32) / 2.0
    } else {
        margin_or(&line.margin_vertical, &style.margin_vertical) as f32
    };
    PointF::new(x, y)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PosMoveMatch<'a> {
    pub start: usize,
    pub len: usize,
    pub is_move: bool,
    pub args: &'a str,
}

pub(crate) fn find_pos_move(text: &str) -> Option<PosMoveMatch<'_>> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let (is_move, open) = if bytes[i + 1..].starts_with(b"pos(") {
                (false, i + 5)
            } else if bytes[i + 1..].starts_with(b"move(") {
                (true, i + 6)
            } else {
                i += 1;
                continue;
            };
            if let Some(rel_close) = bytes[open..].iter().position(|&b| b == b')')
                && rel_close > 0
            {
                let close = open + rel_close;
                return Some(PosMoveMatch {
                    start: i,
                    len: close + 1 - i,
                    is_move,
                    args: &text[open..close],
                });
            }
        }
        i += 1;
    }
    None
}

fn find_an(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'\\'
            && bytes[i + 1] == b'a'
            && bytes[i + 2] == b'n'
            && bytes[i + 3].is_ascii_digit()
        {
            let start = i + 3;
            let mut end = start + 1;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            return Some(&text[start..end]);
        }
        i += 1;
    }
    None
}

pub(crate) fn alignment_of(style: &StyleValues, text: &str) -> i32 {
    if let Some(digits) = find_an(text) {
        atoi_str(digits)
    } else {
        atoi_saturating(&style.alignment)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoveTable {
    pub values: [f64; 4],
    pub count: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinePosition {
    pub pos: PointF,
    pub text_start: usize,
    pub text_length: usize,
    pub put_in_bracket: bool,
    pub mov: Option<MoveTable>,
}

pub const fn zeroit(ms: i32) -> i32 {
    (ms / 10) * 10
}

pub fn start_ms(line: &Line) -> i32 {
    (line.start.value.microseconds() / 1000) as i32
}

pub fn end_ms(line: &Line) -> i32 {
    (line.end.value.microseconds() / 1000) as i32
}

pub fn line_position(
    state: &Context<'_>,
    line: &Line,
    with_move: bool,
    log: &mut dyn FnMut(ToolNotice),
) -> LinePosition {
    let mut out = LinePosition::default();
    let style = line_style(state, &line.style);
    let txt = line_text(state.document, line);
    if let Some(m) = find_pos_move(&txt) {
        let (x_str, rest) = match m.args.find(',') {
            Some(c1) => (&m.args[..c1], &m.args[c1 + 1..]),
            None => (m.args, ""),
        };
        let posx = parse_c_double(x_str);
        let (y_str, rest1) = match rest.find(',') {
            Some(c2) => (&rest[..c2], &rest[c2 + 1..]),
            None => (rest, ""),
        };
        let posy = parse_c_double(y_str);
        if with_move && m.is_move && !rest1.is_empty() {
            let mut mov = MoveTable::default();
            let mut ipos = 0usize;
            for token in rest1.split(',') {
                if ipos >= 4 {
                    break;
                }
                mov.values[ipos] = parse_c_double(token).unwrap_or(0.0);
                ipos += 1;
            }
            if ipos < 3 {
                mov.values[2] = f64::from(start_ms(line));
                mov.values[3] = f64::from(end_ms(line));
            } else {
                mov.values[2] += f64::from(start_ms(line));
                mov.values[3] += f64::from(start_ms(line));
            }
            mov.count = ipos as i32;
            out.mov = Some(mov);
        }
        out.text_start = m.start;
        out.text_length = m.len;
        out.pos = PointF::new(posx.unwrap_or(0.0) as f32, posy.unwrap_or(0.0) as f32);
        if posx.is_some() && posy.is_some() {
            return out;
        }
    }
    if txt.starts_with('{') {
        out.text_start = 1;
        out.text_length = 0;
    } else {
        out.text_start = 0;
        out.text_length = 0;
        out.put_in_bracket = true;
    }
    let an = alignment_of(&style, &txt);
    out.pos = default_position(line, &style, an, state.width, state.height);
    let additional = additional_position(state, line, log);
    out.pos.y += additional.y;
    out
}

fn lines_without_position<'a>(state: &'a Context<'a>, line: &Line) -> Vec<&'a Line> {
    let mut out = Vec::new();
    let time = state.time_ms;
    let Some(doc) = state.document else {
        return out;
    };
    if !(time >= start_ms(line) && time < end_ms(line)) {
        return out;
    }
    for shared in doc.lines() {
        let dial: &Line = shared;
        if (!state.ignore_filtered && dial.visibility == LineVisibility::Hidden) || dial.unparsed {
            continue;
        }
        if dial.id == line.id {
            break;
        }
        if time >= start_ms(dial)
            && time < end_ms(dial)
            && find_pos_move(&line_text(state.document, dial)).is_none()
        {
            out.push(dial);
        }
    }
    out
}

fn rect_from_size(
    state: &Context<'_>,
    size: PointF,
    an: i32,
    dial: &Line,
    style: &StyleValues,
) -> (PointF, PointF) {
    let mut result = default_position(dial, style, an, state.width, state.height);
    if an % 3 == 2 {
        result.x -= size.x / 2.0;
    } else if an % 3 == 0 {
        result.x -= size.x;
    }
    if an < 4 {
        result.y -= size.y;
    } else if an < 7 {
        result.y -= size.y / 2.0;
    }
    (result, PointF::new(result.x + size.x, result.y + size.y))
}

fn is_in_rect(pos: PointF, pos1: PointF, second: PointF, second1: PointF) -> bool {
    second1.x > pos.x && second.x < pos1.x && second1.y > pos.y && second.y < pos1.y
}

fn add_pt(a: PointF, b: PointF) -> PointF {
    PointF::new(a.x + b.x, a.y + b.y)
}

pub fn additional_position(
    state: &Context<'_>,
    line: &Line,
    log: &mut dyn FnMut(ToolNotice),
) -> PointF {
    let without = lines_without_position(state, line);
    let mut result = PointF::new(0.0, 0.0);
    if without.is_empty() {
        return result;
    }
    let current_style = line_style(state, &line.style);
    let curline_an = alignment_of(&current_style, &line_text(state.document, line));
    let clan = (curline_an as f32 / 3.1_f32) as i32;
    let measured = text_size(state, line, Some(&current_style), true, log);
    let size = add_pt(measured.size, measured.border);
    let (dial_pos, dial_pos1) = rect_from_size(state, size, curline_an, line, &current_style);
    let mut places_for_text = 0;
    let mut places_taken = 0;
    for dial in without {
        let style = line_style(state, &dial.style);
        let newan = alignment_of(&style, &line_text(state.document, dial));
        let nan = (newan as f32 / 3.1_f32) as i32;
        if nan == clan {
            let other = text_size(state, dial, Some(&style), true, log);
            let other_size = add_pt(other.size, other.border);
            let (newpos, newpos1) = rect_from_size(state, other_size, newan, dial, &style);
            if is_in_rect(dial_pos, dial_pos1, newpos, newpos1) {
                if clan == 2 {
                    result.y += other_size.y;
                } else if clan == 1 {
                    result.y += other_size.y / 2.0;
                } else if clan == 0 {
                    result.y -= other_size.y;
                }
                places_taken += 1;
            } else if places_taken < places_for_text && places_taken > 0 && places_for_text > 0 {
                break;
            } else {
                places_for_text += 1;
            }
        }
    }
    result
}

pub fn posn_scale(
    state: &Context<'_>,
    visual: Family,
    edit_line: &Line,
    txt: &str,
    an: Option<&mut i32>,
    mut tbl: Option<&mut [f64; 7]>,
    log: &mut dyn FnMut(ToolNotice),
) -> PointF {
    let mut ppos = PointF::new(0.0, 0.0);
    let current_style = line_style(state, &edit_line.style);
    let mut foundpos = false;
    if let Some(m) = find_pos_move(txt)
        && let Some(t) = tbl.as_deref_mut()
    {
        t[4] = 0.0;
        t[5] = 0.0;
        let mut ipos = 0usize;
        for token in m.args.split(',') {
            if ipos >= 6 {
                break;
            }
            t[ipos] = parse_c_double(token).unwrap_or(0.0);
            ipos += 1;
        }
        t[4] += f64::from(start_ms(edit_line));
        t[5] += f64::from(start_ms(edit_line));
        t[6] = ipos as f64;
        if ipos > 1 {
            ppos.x = t[0] as f32;
            ppos.y = t[1] as f32;
            foundpos = true;
        }
    } else {
        if let Some(t) = tbl.as_deref_mut() {
            t[6] = 0.0;
        }
        ppos.x = margin_or(&edit_line.margin_left, &current_style.margin_left) as f32;
        ppos.y = margin_or(&edit_line.margin_vertical, &current_style.margin_vertical) as f32;
        let additional = additional_position(state, edit_line, log);
        ppos.y += additional.y;
    }
    if let Some(t) = tbl
        && t[6] < 4.0
    {
        let start_time = zeroit(start_ms(edit_line));
        let (start, end) = move_times(state, edit_line);
        t[4] = f64::from(start_time + start);
        t[5] = f64::from(start_time + end);
    }
    if visual != Family::VectorClip {
        let tmpan = alignment_of(&current_style, txt);
        if let Some(out_an) = an {
            *out_an = tmpan;
        }
        if foundpos {
            return ppos;
        }
        ppos = default_position(edit_line, &current_style, tmpan, state.width, state.height);
    }
    ppos
}

pub fn move_times(state: &Context<'_>, edit_line: &Line) -> (i32, i32) {
    let tb = &state.timebase;
    let start_time = zeroit(start_ms(edit_line));
    let end_time = zeroit(end_ms(edit_line));
    let msstart = tb.ms_at(tb.frame_at(start_time));
    let msend = tb.ms_at(tb.frame_at(end_time) - 1);
    let diff = end_time - start_time;
    (
        (msstart - start_time).abs(),
        diff - (end_time - msend).abs(),
    )
}

pub fn move_interval(tbl: &[f64; 7], edit_line: &Line) -> (i32, i32) {
    let start = start_ms(edit_line);
    let count = tbl[6] as i32;
    let t1 = (tbl[4] - f64::from(start)).trunc();
    let t2 = (tbl[5] - f64::from(start)).trunc();
    if count == 4 || (count >= 6 && t1 <= 0.0 && t2 <= 0.0) {
        return (start, end_ms(edit_line));
    }
    let absolute = |t: f64| -> i32 {
        (f64::from(start) + t).clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    };
    (absolute(t1.min(t2)), absolute(t1.max(t2)))
}

pub fn calc_move_position(point: PointF, move_table: &[f64; 4], time: i32) -> PointF {
    let tmpt = (f64::from(time) - move_table[2]) as f32;
    let tmpt1 = (move_table[3] - move_table[2]) as f32;
    let actime = tmpt / tmpt1;
    let (distx, disty) = if f64::from(time) < move_table[2] {
        (point.x, point.y)
    } else if f64::from(time) > move_table[3] {
        (move_table[0] as f32, move_table[1] as f32)
    } else {
        (
            (f64::from(point.x) - ((f64::from(point.x) - move_table[0]) * f64::from(actime)))
                as f32,
            (f64::from(point.y) - ((f64::from(point.y) - move_table[1]) * f64::from(actime)))
                as f32,
        )
    };
    PointF::new(distx, disty)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextSize {
    pub size: PointF,
    pub border: PointF,
    pub extra_lead: PointF,
    pub drawing_position: PointF,
    pub bord_shad: [PointF; 2],
}

fn trim_space(s: &str) -> &str {
    s.trim_matches(|c: char| c == ' ' || ('\t'..='\r').contains(&c))
}

fn tag_value_to_style(style: &mut StyleValues, tag: &str, value: &str) -> bool {
    let v = value.as_bytes().to_vec();
    match tag {
        "fs" => style.fontsize = v,
        "bord" => style.outline_width = v,
        "shad" => style.shadow = v,
        "fsp" => style.spacing = v,
        "fscx" => style.scale_x = v,
        "fscy" => style.scale_y = v,
        "fn" => style.fontname = v,
        "b" => style.bold = value == "1",
        "i" => style.italic = value == "1",
        "u" => style.underline = value == "1",
        "s" => style.strike_out = value == "1",
        "fr" | "frz" => style.angle = v,
        _ => return false,
    }
    true
}

fn style_double(value: &[u8]) -> f64 {
    let s = String::from_utf8_lossy(value);
    parse_c_double(&s).unwrap_or_else(|| f64::from(atoi_saturating(value)))
}

fn line_text_extents(
    state: &Context<'_>,
    text: &str,
    style: &StyleValues,
) -> Option<(f32, f32, f32, f32)> {
    if text.is_empty() {
        return Some((0.0, 0.0, 0.0, 0.0));
    }
    let measure = state.measure?;
    let e = measure.measure(&text_measure_style(style), text)?;
    Some((
        e.width as f32,
        e.height as f32,
        e.descent as f32,
        e.ext_lead as f32,
    ))
}

pub fn drawing_size(drawing: &str, position: Option<&mut PointF>) -> PointF {
    let mut minx = f64::MAX;
    let mut miny = f64::MAX;
    let mut maxx = -f64::MAX;
    let mut maxy = -f64::MAX;
    let mut points = parse_vector_points(drawing);
    let mut i = 0usize;
    while i < points.len() {
        let p = points[i];
        if p.kind == 'b' && i > 0 {
            let tmp = points[i - 1];
            if tmp.kind == 's' {
                let mut j = i as i32 - 2;
                while j >= 0 && points[j as usize].kind == 's' {
                    j -= 1;
                }
                let diff = (i as i32 - j) - 2;
                points[i - 1] = points[i - diff as usize];
            }
            if i + 2 >= points.len() {
                points[i - 1] = tmp;
                break;
            }
            let control = std::array::from_fn(|g| {
                let point = points[i - 1 + g];
                PointF::new(point.x, point.y)
            });
            points[i - 1] = tmp;
            for pt in flatten_curve(&control, false) {
                minx = minx.min(f64::from(pt.x));
                miny = miny.min(f64::from(pt.y));
                maxx = maxx.max(f64::from(pt.x));
                maxy = maxy.max(f64::from(pt.y));
            }
            i += 3;
            continue;
        }
        minx = minx.min(f64::from(p.x));
        miny = miny.min(f64::from(p.y));
        maxx = maxx.max(f64::from(p.x));
        maxy = maxy.max(f64::from(p.y));
        i += 1;
    }
    if let Some(pos) = position {
        pos.x = (-minx) as f32;
        pos.y = (-miny) as f32;
    }
    PointF::new((maxx - minx) as f32, (maxy - miny) as f32)
}

pub fn text_size(
    state: &Context<'_>,
    line: &Line,
    style: Option<&StyleValues>,
    keep_extra_lead: bool,
    log: &mut dyn FnMut(ToolNotice),
) -> TextSize {
    const TAGS: [&str; 14] = [
        "p", "fscx", "fscy", "fsp", "fs", "fn", "bord", "xbord", "ybord", "b", "i", "shad",
        "xshad", "yshad",
    ];
    let mut out = TextSize::default();
    let mut result = PointF::new(0.0, 0.0);
    let text = line_text(state.document, line);
    if text.is_empty() {
        return out;
    }
    let mut measuring = match style {
        Some(s) => s.clone(),
        None => {
            let style_name = state
                .active
                .as_ref()
                .map_or(line.style.as_slice(), |a| a.style.as_slice());
            line_style(state, style_name)
        }
    };
    let presult = parse_drawing_tags(&text, &TAGS, true);
    let bord = style_double(&measuring.outline_width) as f32;
    let mut xbord = bord;
    let mut xbord1 = bord;
    let mut ybord1 = bord;
    let shad = style_double(&measuring.shadow) as f32;
    let mut xshad = 0.0_f32;
    let mut xshad1 = shad;
    let mut yshad = 0.0_f32;
    let mut yshad1 = shad;
    let mut drawing_text = String::new();
    let mut was_plain = false;
    let mut maxwidth = 0.0_f32;
    let mut maxheight = 0.0_f32;
    let mut extlead = 0.0_f32;
    let mut descent = 0.0_f32;
    let mut extralead = PointF::new(0.0, 0.0);
    let mut drawing_position = PointF::new(0.0, 0.0);

    for tag in presult {
        if tag.name == "p" || tag.name == "pvector" {
            if tag.name == "pvector" {
                drawing_text.push_str(&tag.value);
            } else if tag.value == "0" {
                let drawing = drawing_size(&drawing_text, Some(&mut drawing_position));
                result = add_pt(result, drawing);
                drawing_text.clear();
            }
        } else if tag.name.ends_with("ord") {
            let isx = !tag.name.starts_with('y');
            let isy = !tag.name.starts_with('x');
            let b = atof_str(&tag.value) as f32;
            if isx {
                xbord1 = b;
                if !was_plain {
                    xbord = b;
                }
            }
            if isy {
                ybord1 = b;
            }
        } else if tag.name.ends_with("shad") {
            let isx = !tag.name.starts_with('y');
            let isy = !tag.name.starts_with('x');
            let s = atof_str(&tag.value) as f32;
            if isx {
                if s < xshad {
                    xshad = s;
                } else {
                    xshad1 = s;
                }
            }
            if isy {
                if s < yshad {
                    yshad = s;
                } else {
                    yshad1 = s;
                }
            }
        } else if tag.name == "plain" {
            if !tag.value.is_empty() {
                was_plain = true;
                let mut g = 0usize;
                loop {
                    let found = tag.value[g..].find("\\N").map(|p| g + p);
                    let raw_part = match found {
                        Some(end) => &tag.value[g..end],
                        None => &tag.value[g..],
                    };
                    let pltext = trim_space(raw_part);
                    // MUST KILL: extlead and descent are swapped to preserve legacy position-by-rectangle math
                    if let Some((fwidth, mut fheight, measured_descent, measured_extlead)) =
                        line_text_extents(state, pltext, &measuring)
                    {
                        extlead = measured_descent;
                        descent = measured_extlead;
                        maxwidth += fwidth;
                        if result.y == 0.0 && !keep_extra_lead {
                            fheight -= extlead - descent;
                        }
                        if extralead.x < extlead {
                            extralead.x = extlead;
                        }
                        if extralead.y < descent {
                            extralead.y = descent;
                        }
                        if maxheight < fheight {
                            maxheight = fheight;
                        }
                        if found.is_some() {
                            if maxwidth > result.x {
                                result.x = maxwidth;
                            }
                            result.y += maxheight;
                            maxwidth = 0.0;
                            maxheight = 0.0;
                        }
                    } else {
                        log(ToolNotice::CannotMeasureText(raw_part.to_owned()));
                    }
                    match found {
                        Some(end) => g = end + 2,
                        None => break,
                    }
                }
            }
        } else if !tag_value_to_style(&mut measuring, &tag.name, &tag.value) {
            log(ToolNotice::CannotAssignStyleTag {
                tag: tag.name,
                value: tag.value,
            });
        }
    }
    if !drawing_text.is_empty() {
        let drawing = drawing_size(&drawing_text, Some(&mut drawing_position));
        result = add_pt(result, drawing);
    }
    if maxwidth != 0.0 || maxheight != 0.0 {
        if maxwidth > result.x {
            result.x = maxwidth;
        }
        result.y += maxheight;
    }
    if extralead.x < extlead {
        extralead.x = extlead;
    }
    if extralead.y < descent {
        extralead.y = descent;
    }
    out.border.x = xbord + xbord1;
    out.border.y = ybord1 * 2.0;
    if xshad != 0.0 {
        out.border.x -= xshad;
    }
    if yshad != 0.0 {
        out.border.y -= yshad;
    }
    if xshad1 != 0.0 {
        out.border.x += xshad1;
    }
    if yshad1 != 0.0 {
        out.border.y += yshad1;
    }
    out.bord_shad[0] = PointF::new(xbord - xshad, ybord1 - yshad);
    out.bord_shad[1] = PointF::new(xbord1 + xshad1, ybord1 + yshad1);
    out.size = result;
    out.extra_lead = extralead;
    out.drawing_position = drawing_position;
    out
}

pub fn change_text(txt: &mut String, what: &str, in_bracket: bool, x: isize, y: isize) -> i32 {
    let at = x.clamp(0, txt.len() as isize) as usize;
    if !in_bracket {
        let wrapped = format!("{{{what}}}");
        txt.insert_str(at, &wrapped);
        return 1;
    }
    if x < y {
        let end = ((y + 1) as usize).min(txt.len());
        txt.replace_range(at..end, what);
    } else {
        txt.insert_str(at.min(txt.len()), what);
    }
    0
}

pub fn replace_tag(
    text: &mut String,
    replace_txt: &str,
    in_bracket: bool,
    x: isize,
    y: isize,
) -> i32 {
    if text.is_empty() {
        text.push('{');
        text.push_str(replace_txt);
        text.push('}');
        return 1;
    }
    change_text(text, replace_txt, in_bracket, x, y)
}

pub fn find_last_pos_or_move_tag(text: &str) -> (bool, isize, isize) {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes[0] != b'{' {
        return (false, 0, 0);
    }
    let close = bytes.iter().position(|&b| b == b'}').unwrap_or(bytes.len());
    let mut found: Option<(isize, isize)> = None;
    let mut first_slash: Option<isize> = None;
    let mut i = 1usize;
    while i < close {
        if bytes[i] == b'\\' {
            if first_slash.is_none() {
                first_slash = Some(i as isize);
            }
            if bytes[i + 1..close].starts_with(b"t(") {
                let mut depth = 0usize;
                let mut j = i + 2;
                while j < close {
                    if bytes[j] == b'(' {
                        depth += 1;
                    } else if bytes[j] == b')' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
            let next_slash = bytes[i + 1..close]
                .iter()
                .position(|&b| b == b'\\')
                .map_or(close, |p| i + 1 + p);
            let rest = &bytes[i + 1..next_slash];
            if (rest.starts_with(b"move") && rest.len() > 4)
                || (rest.starts_with(b"pos") && rest.len() > 3)
            {
                found = Some((i as isize, (next_slash - 1) as isize));
            }
            i = next_slash;
            continue;
        }
        i += 1;
    }
    match found {
        Some((x, y)) => (true, x, y),
        None => {
            let at = first_slash.unwrap_or(close as isize);
            (true, at, at)
        }
    }
}

pub fn draw_rect(out: &mut Overlay, pos: PointF, sel: bool, size: f32) {
    let r = size * out.unit;
    out.polygons.push(OverlayPolygon {
        points: vec![
            PointF::new(pos.x - r, pos.y - r),
            PointF::new(pos.x + r, pos.y - r),
            PointF::new(pos.x + r, pos.y + r),
            PointF::new(pos.x - r, pos.y + r),
        ],
        fill: if sel {
            out.handles.selected_fill
        } else {
            out.handles.fill
        },
        border: out.handles.border,
        more: Vec::new(),
        above: false,
    });
}

pub fn draw_circle(out: &mut Overlay, pos: PointF, sel: bool, size: f32) {
    let r = size * out.unit;
    out.circles.push(OverlayCircle {
        centre: pos,
        radius: r,
        argb: if sel {
            out.handles.selected_fill
        } else {
            out.handles.fill
        },
        filled: true,
    });
    out.circles.push(OverlayCircle {
        centre: pos,
        radius: r,
        argb: out.handles.border,
        filled: false,
    });
}

pub fn draw_cross(out: &mut Overlay, position: PointF, colour: u32) {
    let arm = 15.0 * out.unit;
    out.lines.push(OverlayLine {
        from: PointF::new(position.x - arm, position.y),
        to: PointF::new(position.x + arm, position.y),
        width: 2.0,
        argb: colour,
    });
    out.lines.push(OverlayLine {
        from: PointF::new(position.x, position.y - arm),
        to: PointF::new(position.x, position.y + arm),
        width: 2.0,
        argb: colour,
    });
}

pub fn draw_arrow(out: &mut Overlay, from: PointF, to: PointF, diff: i32) -> PointF {
    let pdiff = PointF::new(from.x - to.x, from.y - to.y);
    let len = (pdiff.x * pdiff.x + pdiff.y * pdiff.y).sqrt();
    let units = if len == 0.0 {
        PointF::new(0.0, 0.0)
    } else {
        PointF::new(pdiff.x / len, pdiff.y / len)
    };
    let u = out.unit;
    let back = (12 + diff) as f32 * u;
    let pend = PointF::new(to.x + units.x * back, to.y + units.y * back);
    let halfbase = PointF::new(-units.y * 5.0 * u, units.x * 5.0 * u);
    out.polygons.push(OverlayPolygon {
        points: vec![
            PointF::new(pend.x - units.x * 12.0 * u, pend.y - units.y * 12.0 * u),
            PointF::new(pend.x + halfbase.x, pend.y + halfbase.y),
            PointF::new(pend.x - halfbase.x, pend.y - halfbase.y),
        ],
        fill: out.handles.fill,
        border: out.handles.border,
        more: Vec::new(),
        above: false,
    });
    pend
}

const MAX_DASH_SEGMENTS: usize = 4096;

pub fn draw_dashed_line(out: &mut Overlay, vector: &[PointF], dash_len: i32, colour: u32) {
    let dash = dash_len as f32 * out.unit;
    if !dash.is_finite() || dash <= 0.0 {
        return;
    }
    let stride = f64::from(dash) * 2.0;
    for pair in vector.windows(2) {
        let dx = f64::from(pair[0].x) - f64::from(pair[1].x);
        let dy = f64::from(pair[0].y) - f64::from(pair[1].y);
        let len_f64 = dx.exact_hypot(dy);
        if !len_f64.is_finite() || len_f64 <= 0.0 {
            return;
        }
        let raw_steps = (len_f64 / stride).floor() + 1.0;
        if !raw_steps.is_finite() || raw_steps > MAX_DASH_SEGMENTS as f64 {
            out.lines.push(OverlayLine {
                from: pair[0],
                to: pair[1],
                width: 2.0,
                argb: colour,
            });
            continue;
        }
        let pdiff = PointF::new(pair[0].x - pair[1].x, pair[0].y - pair[1].y);
        let len = (pdiff.x * pdiff.x + pdiff.y * pdiff.y).sqrt();
        if !len.is_finite() || len <= 0.0 {
            return;
        }
        let units = PointF::new(pdiff.x / len, pdiff.y / len);
        let single_movement = 1.0 / (len / (dash * 2.0));
        if !single_movement.is_finite() || single_movement <= 0.0 {
            out.lines.push(OverlayLine {
                from: pair[0],
                to: pair[1],
                width: 2.0,
                argb: colour,
            });
            continue;
        }
        let mut a0 = pair[0];
        let mut a1 = a0;
        let mut j = 0.0_f32;
        for _ in 0..=MAX_DASH_SEGMENTS {
            if j > 1.0 {
                break;
            }
            a1 = PointF::new(a1.x - units.x * dash, a1.y - units.y * dash);
            if j + single_movement >= 1.0 {
                a1 = pair[1];
            }
            out.lines.push(OverlayLine {
                from: a0,
                to: a1,
                width: 2.0,
                argb: colour,
            });
            a1 = PointF::new(a1.x - units.x * dash, a1.y - units.y * dash);
            a0 = PointF::new(a0.x - (units.x * dash) * 2.0, a0.y - (units.y * dash) * 2.0);
            j += single_movement;
        }
    }
}

pub fn draw_helper_line(out: &mut Overlay, x: i32, y: i32, view: &VideoView) {
    let video = view.video_rect();
    let vertical = [
        PointF::new(x as f32, 0.0),
        PointF::new(x as f32, video.bottom as f32),
    ];
    let horizontal = [
        PointF::new(0.0, y as f32),
        PointF::new(video.right as f32, y as f32),
    ];
    draw_dashed_line(out, &vertical, 4, HELPER_COLOUR);
    draw_dashed_line(out, &horizontal, 4, HELPER_COLOUR);
    draw_rect(out, PointF::new(x as f32, y as f32), false, 4.0);
}
