use hikari_cmath_sys::ExactMaths;
use std::collections::BTreeMap;
use std::sync::Mutex;

use hikari_seams::{
    LuaNodeExecutor, NodeCall, NodeDrawing, NodePoint, NodePortSpec, NodePortType, NodeValue,
};
use hikari_shape::read_drawing;

use crate::catalogue::PortType;
use crate::karaoke_layout::{
    ExtentsCache, Highlight, KaraSyllable, LaidLine, StyleColour, StyleInfo, Unit,
};
use crate::random::{self, RandomScope};
use crate::tags::{TagPrecision, format_tag_int, format_tag_value};

/// Sentinel byte inserted where `tags.move` shadow-move tags will be spliced once piece widths are known.
pub const MOVE_SENTINEL: char = '\x1f';

#[derive(Debug, Clone, Copy, Default)]
pub struct SeedContext<'a> {
    pub seed_offset: u64,
    pub scope: Option<RandomScope>,
    pub per: &'a str,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitKey {
    pub kind: i32,
    pub syl: i32,
    pub ch: i32,
    pub furi: i32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PieceTiming {
    pub unit: UnitKey,
    pub start_ms: f64,
    pub end_ms: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PieceGroup {
    pub pieces: Vec<usize>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub offsets: Vec<(f64, f64)>,
    pub valid: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PieceMove {
    pub node_id: String,
    pub points: Vec<NodePoint>,
    pub timing: String,
    pub t_start: f64,
    pub t_end: f64,
    pub precision: TagPrecision,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BuiltPiece {
    pub tags: String,
    pub has_explicit_text: bool,
    pub text: String,
    pub unit_text: String,
    pub unit_raw: String,
    pub drawing: Option<NodeDrawing>,
    pub piece_move: Option<PieceMove>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BuiltLine {
    pub start_ms: i64,
    pub end_ms: i64,
    pub pieces: Vec<BuiltPiece>,
    pub has_piece_moves: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MoveLuaPiece {
    pub index: f64,
    pub count: f64,
    pub t_start: f64,
    pub t_end: f64,
    pub unit_values: Vec<NodeValue>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PieceMetrics {
    pub width: f64,
    pub height: f64,
    pub origin_x: f64,
    pub origin_y: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PiecePlace {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinePlacement {
    pub pos: Option<(f64, f64)>,
    pub align: i32,
    pub raw_without_position: String,
}

/// Truncates milliseconds to ASS centiseconds (`(ms as i64 / 10) * 10`), matching `qt-final`.
pub fn to_centiseconds_ms(ms: f64) -> i64 {
    if !ms.is_finite() {
        return 0;
    }
    let clamped = ms.clamp(-1e15, 1e15) as i64;
    (clamped / 10) * 10
}

pub fn effective_scope(node_scope: RandomScope, ctx: &SeedContext<'_>) -> RandomScope {
    random::effective_scope(node_scope, ctx.scope, ctx.per)
}

pub fn effective_graph_seed(graph_seed: i64, ctx: &SeedContext<'_>) -> u64 {
    (graph_seed as u64).wrapping_add(ctx.seed_offset)
}

pub fn line_placement(text: &str, style_align: i32) -> LinePlacement {
    let mut out = LinePlacement {
        pos: None,
        align: style_align,
        raw_without_position: String::new(),
    };
    let mut pos_set = false;
    let mut an_set = false;
    let mut at = 0usize;
    while at < text.len() {
        let Some(open_rel) = text[at..].find('{') else {
            out.raw_without_position.push_str(&text[at..]);
            break;
        };
        let open = at + open_rel;
        let Some(close_rel) = text[open..].find('}') else {
            out.raw_without_position.push_str(&text[at..]);
            break;
        };
        let close = open + close_rel;
        out.raw_without_position.push_str(&text[at..open]);
        let body = &text[open + 1..close];
        let kept = scan_placement_block(body, &mut out, &mut pos_set, &mut an_set);
        if !kept.is_empty() || body.is_empty() {
            out.raw_without_position.push('{');
            out.raw_without_position.push_str(&kept);
            out.raw_without_position.push('}');
        }
        at = close + 1;
    }
    out
}

pub fn place_typesetting_line(line: &mut LaidLine) {
    let style_align = line.style.align;
    let placement = line_placement(&line.line.raw, style_align);
    line.line.raw = placement.raw_without_position.clone();
    let column = (placement.align - 1).rem_euclid(3);
    line.kara.halign = match column {
        0 => "left",
        1 => "center",
        _ => "right",
    }
    .to_owned();
    line.kara.valign = if placement.align <= 3 {
        "bottom"
    } else if placement.align <= 6 {
        "middle"
    } else {
        "top"
    }
    .to_owned();
    if !has_karaoke_tags(&line.macro_line.text) {
        one_syllable(line);
    }
    if line.syls.len() == 2 && line.syls[1].raw == line.macro_line.text {
        line.syls[1].raw = placement.raw_without_position;
    }
    let Some((px, py)) = placement.pos else {
        return;
    };
    let align = placement.align;
    let w = line.line.width;
    let h = line.line.height;
    let left = px
        - match column {
            0 => 0.0,
            1 => w / 2.0,
            _ => w,
        };
    let top = py
        - if align >= 7 {
            0.0
        } else if align >= 4 {
            h / 2.0
        } else {
            h
        };
    let dx = left - line.line.left;
    let dy = top - line.line.top;
    shift_unit(&mut line.line, dx, dy, align);
    line.line.x = px;
    line.line.y = py;
    for u in &mut line.syls {
        shift_unit(u, dx, dy, align);
    }
    for chars in &mut line.chars {
        for u in chars {
            shift_unit(u, dx, dy, align);
        }
    }
}

pub fn built_piece_places(
    pieces: &[PieceMetrics],
    line: &LaidLine,
    emit_tags: &str,
    play_res_x: f64,
    play_res_y: f64,
) -> Vec<PiecePlace> {
    if pieces.is_empty() {
        return Vec::new();
    }
    let style_align = line.style.align;
    let placement = line_placement(&format!("{{{emit_tags}}}"), style_align);
    let align = if (1..=9).contains(&placement.align) {
        placement.align
    } else {
        2
    };
    let column = (align - 1) % 3;
    let mut total_width = 0.0_f64;
    let mut max_height = 0.0_f64;
    for p in pieces {
        total_width += p.width;
        max_height = max_height.max(p.height);
    }
    let (line_left, line_top) = if let Some((px, py)) = placement.pos {
        let ll = px
            - match column {
                0 => 0.0,
                1 => total_width / 2.0,
                _ => total_width,
            };
        let lt = py
            - if align >= 7 {
                0.0
            } else if align >= 4 {
                max_height / 2.0
            } else {
                max_height
            };
        (ll, lt)
    } else {
        let margin_l = if line.macro_line.margin_l > 0 {
            line.macro_line.margin_l
        } else {
            line.style.margin_l
        };
        let margin_r = if line.macro_line.margin_r > 0 {
            line.macro_line.margin_r
        } else {
            line.style.margin_r
        };
        let margin_v = if line.macro_line.margin_v > 0 {
            line.macro_line.margin_v
        } else {
            line.style.margin_v
        };
        let ll = match column {
            0 => f64::from(margin_l),
            1 => {
                (play_res_x - f64::from(margin_l) - f64::from(margin_r) - total_width) / 2.0
                    + f64::from(margin_l)
            }
            _ => play_res_x - f64::from(margin_r) - total_width,
        };
        let lt = if align <= 3 {
            play_res_y - f64::from(margin_v) - max_height
        } else if align <= 6 {
            (play_res_y - f64::from(margin_v) - f64::from(margin_v) - max_height) / 2.0
                + f64::from(margin_v)
        } else {
            f64::from(margin_v)
        };
        (ll, lt)
    };

    let mut out = Vec::with_capacity(pieces.len());
    let mut cursor_x = line_left;
    for p in pieces {
        let piece_top = line_top + (max_height - p.height);
        let px = match column {
            0 => cursor_x,
            1 => cursor_x + p.width / 2.0,
            _ => cursor_x + p.width,
        } + p.origin_x;
        let py = if align >= 7 {
            piece_top
        } else if align >= 4 {
            piece_top + p.height / 2.0
        } else {
            piece_top + p.height
        } + p.origin_y;
        out.push(PiecePlace { x: px, y: py });
        cursor_x += p.width;
    }
    out
}

pub fn group_pieces(pieces: &[PieceTiming], per: &str) -> Vec<PieceGroup> {
    if pieces.is_empty() {
        return Vec::new();
    }
    let mut groups: Vec<PieceGroup> = Vec::new();
    if per == "unit" {
        let mut by_unit: BTreeMap<UnitKey, usize> = BTreeMap::new();
        for (i, p) in pieces.iter().enumerate() {
            let slot = *by_unit.entry(p.unit).or_insert_with(|| {
                let idx = groups.len();
                groups.push(PieceGroup {
                    valid: true,
                    ..PieceGroup::default()
                });
                idx
            });
            groups[slot].pieces.push(i);
        }
    } else {
        groups.push(PieceGroup {
            pieces: (0..pieces.len()).collect(),
            valid: true,
            ..PieceGroup::default()
        });
    }
    for g in &mut groups {
        let mut lo = 0.0_f64;
        let mut hi = 0.0_f64;
        let mut first = true;
        for &idx in &g.pieces {
            let s = pieces[idx].start_ms;
            let e = pieces[idx].end_ms;
            if !s.is_finite() || !e.is_finite() {
                g.valid = false;
                break;
            }
            if first {
                lo = s;
                hi = e;
                first = false;
            } else {
                lo = lo.min(s);
                hi = hi.max(e);
            }
        }
        if !g.valid {
            continue;
        }
        g.start_ms = to_centiseconds_ms(lo);
        g.end_ms = to_centiseconds_ms(hi);
        let base = g.start_ms as f64;
        g.offsets = g
            .pieces
            .iter()
            .map(|&idx| (pieces[idx].start_ms - base, pieces[idx].end_ms - base))
            .collect();
    }
    groups
}

pub fn format_built_line(built: &BuiltLine, emit_tags: &str, emit_unit_text: &str) -> String {
    let mut out = String::new();
    if !emit_tags.is_empty() {
        out.push('{');
        out.push_str(emit_tags);
        out.push('}');
    }
    for piece in &built.pieces {
        if let Some(drawing) = &piece.drawing {
            out.push('{');
            out.push_str(&piece.tags);
            out.push_str("\\p");
            out.push_str(&drawing.scale.to_string());
            out.push('}');
            out.push_str(&drawing.commands);
            out.push_str("{\\p0}");
            continue;
        }
        if !piece.tags.is_empty() {
            out.push('{');
            out.push_str(&piece.tags);
            out.push('}');
        }
        if piece.has_explicit_text {
            out.push_str(&piece.text);
        } else if emit_unit_text == "raw" {
            out.push_str(&piece.unit_raw);
        } else if emit_unit_text != "none" {
            out.push_str(&piece.unit_text);
        }
    }
    out
}

pub fn has_shadow_move_conflict(piece_tags: &str) -> bool {
    let bytes = piece_tags.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] != b'\\' {
            continue;
        }
        for tag in ["bord", "xbord", "ybord", "shad", "blur"] {
            if starts_tag(piece_tags, i, tag)
                && let Some(v) = parse_leading_number(&piece_tags[i + 1 + tag.len()..])
                && v > 0.0
            {
                return true;
            }
        }
        for tag in ["xshad", "yshad"] {
            if starts_tag(piece_tags, i, tag)
                && let Some(v) = parse_leading_number(&piece_tags[i + 1 + tag.len()..])
                && v != 0.0
            {
                return true;
            }
        }
    }
    false
}

pub fn drawing_metrics(drawing: &NodeDrawing) -> PieceMetrics {
    let contours = read_drawing(drawing.commands.as_bytes(), 0.25);
    let scale = if drawing.scale > 1 {
        2.0_f64.powi(1 - drawing.scale)
    } else {
        1.0
    };
    let mut any = false;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for c in &contours {
        for p in c {
            let x = p.x * scale;
            let y = p.y * scale;
            if !any {
                min_x = x;
                max_x = x;
                min_y = y;
                max_y = y;
                any = true;
            } else {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if !any {
        return PieceMetrics::default();
    }
    PieceMetrics {
        width: max_x - min_x,
        height: max_y - min_y,
        origin_x: min_x,
        origin_y: min_y,
    }
}

pub fn shadow_move_tags(
    piece_move: &PieceMove,
    place: PiecePlace,
    other_tags: &str,
    style_primary: StyleColour,
    style_primary_alpha: i32,
) -> String {
    if piece_move.points.len() < 2 {
        return String::new();
    }
    let mut out = format!(
        "\\1a&HFF&\\3a&HFF&\\bord0\\4c{}\\4a{}",
        extract_colour(other_tags, style_primary),
        extract_alpha(other_tags, style_primary_alpha)
    );
    let precision = piece_move.precision;
    let offset_tag = |p: NodePoint| {
        format!(
            "\\xshad{}\\yshad{}",
            format_tag_value("xshad", p.x - place.x, precision),
            format_tag_value("yshad", p.y - place.y, precision)
        )
    };
    out.push_str(&offset_tag(piece_move.points[0]));

    let steps = piece_move.points.len() - 1;
    let mut lengths = Vec::with_capacity(steps);
    let mut total_length = 0.0_f64;
    for i in 0..steps {
        let d = (piece_move.points[i + 1].x - piece_move.points[i].x)
            .exact_hypot(piece_move.points[i + 1].y - piece_move.points[i].y);
        lengths.push(d);
        total_length += d;
    }
    let by_length = piece_move.timing != "even" && total_length > 0.0;
    let span = piece_move.t_end - piece_move.t_start;
    let mut walked = 0.0_f64;
    for (i, &len) in lengths.iter().enumerate() {
        let f0 = if by_length {
            walked / total_length
        } else {
            i as f64 / steps as f64
        };
        walked += len;
        let f1 = if by_length {
            walked / total_length
        } else {
            (i + 1) as f64 / steps as f64
        };
        let t0 = piece_move.t_start + span * f0;
        let t1 = piece_move.t_start + span * f1;
        out.push_str(&format!(
            "\\t({},{},{})",
            format_tag_int(t0),
            format_tag_int(t1),
            offset_tag(piece_move.points[i + 1])
        ));
    }
    out
}

pub type TraceCallback<'a> = &'a mut dyn FnMut(&str, &str);

#[allow(clippy::too_many_arguments)]
pub fn format_built_line_with_moves(
    built: &BuiltLine,
    emit_tags: &str,
    emit_unit_text: &str,
    line: &LaidLine,
    mut extents: Option<&mut ExtentsCache<'_>>,
    extents_mutex: Option<&Mutex<ExtentsCache<'_>>>,
    play_res_x: f64,
    play_res_y: f64,
    x_factor: f64,
    on_problem: &mut dyn FnMut(&str, String),
    mut on_trace: Option<TraceCallback<'_>>,
) -> String {
    if !built.has_piece_moves {
        return format_built_line(built, emit_tags, emit_unit_text);
    }
    let mut metrics = Vec::with_capacity(built.pieces.len());
    for piece in &built.pieces {
        if let Some(drawing) = &piece.drawing {
            metrics.push(drawing_metrics(drawing));
            continue;
        }
        let text: &str = if piece.has_explicit_text {
            &piece.text
        } else if emit_unit_text == "raw" {
            &piece.unit_raw
        } else if emit_unit_text != "none" {
            &piece.unit_text
        } else {
            ""
        };
        if !text.is_empty() {
            let measured = if let Some(m) = extents_mutex {
                m.lock()
                    .ok()
                    .and_then(|mut guard| guard.measure(&line.style, text).extents)
            } else if let Some(ext) = extents.as_deref_mut() {
                ext.measure(&line.style, text).extents
            } else {
                None
            };
            if let Some(e) = measured {
                metrics.push(PieceMetrics {
                    width: e.width * x_factor,
                    height: e.height,
                    origin_x: 0.0,
                    origin_y: 0.0,
                });
            } else {
                metrics.push(PieceMetrics::default());
            }
        } else {
            metrics.push(PieceMetrics::default());
        }
    }
    let places = built_piece_places(&metrics, line, emit_tags, play_res_x, play_res_y);
    let primary_alpha = style_primary_alpha(&line.style);

    let mut resolved = built.clone();
    for (i, bp) in resolved.pieces.iter_mut().enumerate() {
        let Some(pm) = &bp.piece_move else {
            continue;
        };
        let clean = strip_sentinel(&bp.tags);
        if has_shadow_move_conflict(&clean) {
            on_problem(
                &pm.node_id,
                "moves pieces through their shadow, so a piece can't have its own border or shadow"
                    .to_owned(),
            );
            bp.tags = clean;
            continue;
        }
        let replacement =
            shadow_move_tags(pm, places[i], &clean, line.style.primary, primary_alpha);
        if let Some(trace) = on_trace.as_deref_mut() {
            trace(&pm.node_id, &replacement);
        }
        if let Some(at) = bp.tags.find(MOVE_SENTINEL) {
            let mut next = String::with_capacity(bp.tags.len() + replacement.len());
            next.push_str(&bp.tags[..at]);
            next.push_str(&replacement);
            next.push_str(&strip_sentinel(&bp.tags[at + 1..]));
            bp.tags = next;
        } else {
            bp.tags.push_str(&replacement);
        }
    }
    format_built_line(&resolved, emit_tags, emit_unit_text)
}

pub const MOVE_UNIT_FIELDS: &[(&str, PortType)] = &[
    ("text", PortType::Text),
    ("i", PortType::Number),
    ("n", PortType::Number),
    ("start", PortType::Time),
    ("end", PortType::Time),
    ("duration", PortType::Time),
    ("kdur", PortType::Number),
    ("mid", PortType::Time),
    ("left", PortType::Number),
    ("center", PortType::Number),
    ("right", PortType::Number),
    ("width", PortType::Number),
    ("top", PortType::Number),
    ("middle", PortType::Number),
    ("bottom", PortType::Number),
    ("height", PortType::Number),
    ("x", PortType::Number),
    ("y", PortType::Number),
    ("position", PortType::Point),
    ("layer", PortType::Number),
    ("line_index", PortType::Number),
    ("line_start", PortType::Time),
    ("line_end", PortType::Time),
    ("line_duration", PortType::Time),
    ("line_left", PortType::Number),
    ("line_center", PortType::Number),
    ("line_right", PortType::Number),
    ("line_width", PortType::Number),
    ("line_top", PortType::Number),
    ("line_middle", PortType::Number),
    ("line_bottom", PortType::Number),
    ("line_height", PortType::Number),
    ("style_fontsize", PortType::Number),
    ("style_scale_x", PortType::Number),
    ("style_scale_y", PortType::Number),
    ("style_spacing", PortType::Number),
    ("style_angle", PortType::Number),
    ("style_outline", PortType::Number),
    ("style_shadow", PortType::Number),
    ("style_alignment", PortType::Number),
    ("style_primary", PortType::Colour),
    ("style_secondary", PortType::Colour),
    ("style_outline_colour", PortType::Colour),
    ("style_back", PortType::Colour),
    ("line_alignment", PortType::Number),
];

pub fn check_move_path_expression(
    lua: Option<&dyn LuaNodeExecutor>,
    expression: &str,
) -> Option<String> {
    let lua = lua?;
    if expression.trim().is_empty() {
        return None;
    }
    let call = NodeCall {
        node: "tags.move".to_owned(),
        code: format!("return {expression}"),
        ..NodeCall::default()
    };
    match lua.run(&call) {
        Ok(_) => None,
        Err(e) => Some(name_move_chunk(e.message)),
    }
}

pub fn eval_move_path_expression(
    lua: Option<&dyn LuaNodeExecutor>,
    node_id: &str,
    expression: &str,
    pieces: &[MoveLuaPiece],
    stops_run: &mut bool,
) -> Result<Vec<Vec<NodePoint>>, String> {
    if pieces.is_empty() {
        return Ok(Vec::new());
    }
    let Some(lua) = lua else {
        return Err("has no Lua helper to run it".to_owned());
    };
    if let Some(syntax) = check_move_path_expression(Some(lua), expression) {
        return Err(syntax);
    }

    let mut inputs = vec![
        NodePortSpec {
            name: "t".to_owned(),
            port_type: NodePortType::Number,
        },
        NodePortSpec {
            name: "index".to_owned(),
            port_type: NodePortType::Number,
        },
        NodePortSpec {
            name: "count".to_owned(),
            port_type: NodePortType::Number,
        },
    ];
    for &(name, pt) in MOVE_UNIT_FIELDS {
        inputs.push(NodePortSpec {
            name: format!("_u_{name}"),
            port_type: port_type_to_protocol(pt),
        });
    }
    let outputs = vec![
        NodePortSpec {
            name: "x".to_owned(),
            port_type: NodePortType::Number,
        },
        NodePortSpec {
            name: "y".to_owned(),
            port_type: NodePortType::Number,
        },
    ];

    let mut counts = Vec::with_capacity(pieces.len());
    let mut rows = Vec::new();
    for p in pieces {
        let dur = (p.t_end - p.t_start).max(0.0);
        let steps = ((dur / 40.0).ceil() as i32).clamp(1, 60);
        counts.push((steps + 1) as usize);
        for s in 0..=steps {
            let mut row = Vec::with_capacity(inputs.len());
            row.push(NodeValue::Number(f64::from(s) / f64::from(steps)));
            row.push(NodeValue::Number(p.index));
            row.push(NodeValue::Number(p.count));
            row.extend(p.unit_values.iter().cloned());
            rows.push(row);
        }
    }

    let call = NodeCall {
        node: node_id.to_owned(),
        code: build_lua_wrapper(expression),
        inputs,
        outputs,
        rows,
    };
    let res = match lua.run(&call) {
        Ok(r) => r,
        Err(e) => {
            if e.stops_run {
                *stops_run = true;
            }
            return Err(name_move_chunk(e.message));
        }
    };
    if res.len() != call.rows.len() {
        return Err("gave a wrong number of rows".to_owned());
    }
    let mut out = Vec::with_capacity(pieces.len());
    let mut cursor = 0usize;
    for n in counts {
        let mut pts = Vec::with_capacity(n);
        for _ in 0..n {
            let r = &res[cursor];
            cursor += 1;
            if r.len() != 2 {
                return Err("path expression must give two numbers (x, y)".to_owned());
            }
            let (NodeValue::Number(x), NodeValue::Number(y)) = (&r[0], &r[1]) else {
                return Err("path expression must give two numbers (x, y)".to_owned());
            };
            if !x.is_finite() || !y.is_finite() {
                return Err("path expression must give two numbers (x, y)".to_owned());
            }
            pts.push(NodePoint { x: *x, y: *y });
        }
        out.push(pts);
    }
    Ok(out)
}

pub(crate) fn port_type_to_protocol(pt: PortType) -> NodePortType {
    match pt {
        PortType::Number => NodePortType::Number,
        PortType::Text => NodePortType::Text,
        PortType::Colour => NodePortType::Colour,
        PortType::Alpha => NodePortType::Alpha,
        PortType::Time => NodePortType::Time,
        PortType::Point => NodePortType::Point,
        PortType::Tags => NodePortType::Tags,
        PortType::Drawing => NodePortType::Drawing,
        PortType::Bool => NodePortType::Bool,
        PortType::Units => NodePortType::Units,
        PortType::Any | PortType::Texture => NodePortType::Any,
    }
}

fn name_move_chunk(message: String) -> String {
    if let Some(rest) = message.strip_prefix("code:") {
        return format!("Path expression:{rest}");
    }
    if let Some(rest) = message.strip_prefix("[string \"code\"]:") {
        return format!("Path expression:{rest}");
    }
    message
}

fn build_lua_wrapper(expr: &str) -> String {
    let mut code = String::from("local u = {");
    for (i, &(name, _)) in MOVE_UNIT_FIELDS.iter().enumerate() {
        if i > 0 {
            code.push_str(", ");
        }
        code.push_str(&format!("[\"{name}\"] = _u_{name}"));
    }
    code.push_str("}\nlocal function _move_path()\nreturn ");
    code.push_str(expr);
    code.push_str(
        "\nend\n\
         local _x, _y, _extra = _move_path()\n\
         if type(_x) ~= \"number\" or type(_y) ~= \"number\" or _extra ~= nil \
         or _x ~= _x or _y ~= _y or math.abs(_x) == math.huge or math.abs(_y) == math.huge then\n\
           error(\"path expression must give two numbers (x, y)\")\n\
         end\n\
         x, y = _x, _y\n",
    );
    code
}

fn hex_byte(v: i32) -> String {
    let c = v.clamp(0, 255) as u8;
    format!("{c:02X}")
}

fn format_ass_colour(c: StyleColour) -> String {
    format!("&H{}{}{}&", hex_byte(c.b), hex_byte(c.g), hex_byte(c.r))
}

fn format_ass_alpha(a: i32) -> String {
    format!("&H{}&", hex_byte(a))
}

fn parse_leading_number(s: &str) -> Option<f64> {
    let trimmed = s.trim_start_matches([' ', '\t']);
    if trimmed.is_empty() {
        return None;
    }
    let trimmed = trimmed.strip_prefix('+').unwrap_or(trimmed);
    let bytes = trimmed.as_bytes();
    let mut end = 0usize;
    if end < bytes.len() && bytes[end] == b'-' {
        end += 1;
    }
    let mut seen_digit = false;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        seen_digit = true;
        end += 1;
    }
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            seen_digit = true;
            end += 1;
        }
    }
    if !seen_digit {
        return None;
    }
    let v = trimmed[..end].parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

fn starts_tag(tags: &str, at: usize, name: &str) -> bool {
    let bytes = tags.as_bytes();
    if at + 1 + name.len() > bytes.len() || bytes[at] != b'\\' {
        return false;
    }
    if &bytes[at + 1..at + 1 + name.len()] != name.as_bytes() {
        return false;
    }
    if at + 1 + name.len() == bytes.len() {
        return true;
    }
    !bytes[at + 1 + name.len()].is_ascii_alphabetic()
}

fn strip_sentinel(tags: &str) -> String {
    tags.chars().filter(|&c| c != MOVE_SENTINEL).collect()
}

fn extract_colour(tags: &str, fallback: StyleColour) -> String {
    let mut result = format_ass_colour(fallback);
    let bytes = tags.as_bytes();
    let mut depth = 0i32;
    for i in 0..bytes.len() {
        if bytes[i] == b'(' {
            depth += 1;
            continue;
        }
        if bytes[i] == b')' && depth > 0 {
            depth -= 1;
            continue;
        }
        if depth > 0 || bytes[i] != b'\\' {
            continue;
        }
        let after = if starts_tag(tags, i, "1c") {
            i + 3
        } else if starts_tag(tags, i, "c") {
            i + 2
        } else {
            continue;
        };
        if after + 2 <= bytes.len()
            && bytes[after] == b'&'
            && (bytes[after + 1] == b'H' || bytes[after + 1] == b'h')
            && let Some(end_rel) = tags[after + 2..].find('&')
        {
            result = tags[after..=after + 2 + end_rel].to_owned();
        }
    }
    result
}

fn extract_alpha(tags: &str, fallback_alpha: i32) -> String {
    let mut result = format_ass_alpha(fallback_alpha);
    let bytes = tags.as_bytes();
    let mut depth = 0i32;
    for i in 0..bytes.len() {
        if bytes[i] == b'(' {
            depth += 1;
            continue;
        }
        if bytes[i] == b')' && depth > 0 {
            depth -= 1;
            continue;
        }
        if depth > 0 || bytes[i] != b'\\' {
            continue;
        }
        let after = if starts_tag(tags, i, "1a") {
            i + 3
        } else if starts_tag(tags, i, "alpha") {
            i + 6
        } else {
            continue;
        };
        if after + 2 <= bytes.len()
            && bytes[after] == b'&'
            && (bytes[after + 1] == b'H' || bytes[after + 1] == b'h')
            && let Some(end_rel) = tags[after + 2..].find('&')
        {
            result = tags[after..=after + 2 + end_rel].to_owned();
        }
    }
    result
}

fn style_primary_alpha(style: &StyleInfo) -> i32 {
    let Some(raw) = style.fields.get(3) else {
        return 0;
    };
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
        .unwrap_or(trimmed);
    let end = hex.bytes().take_while(u8::is_ascii_hexdigit).count();
    let v = u64::from_str_radix(&hex[..end], 16).unwrap_or(0);
    ((v >> 24) & 0xFF) as i32
}

fn parse_exact_number(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let v = t.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

fn point_of(inside: &str, min_args: usize) -> Option<(f64, f64)> {
    let args: Vec<&str> = inside.split(',').collect();
    if args.len() < min_args {
        return None;
    }
    Some((parse_exact_number(args[0])?, parse_exact_number(args[1])?))
}

fn scan_placement_block(
    body: &str,
    out: &mut LinePlacement,
    pos_set: &mut bool,
    an_set: &mut bool,
) -> String {
    let mut kept = String::new();
    let bytes = body.as_bytes();
    let mut at = 0usize;
    while at < bytes.len() {
        let rest = &body[at..];
        let is_pos = rest.starts_with("\\pos(");
        let is_move = rest.starts_with("\\move(");
        if is_pos || is_move {
            let open = at + if is_pos { 4 } else { 5 };
            let close = body[open..].find(')').map(|p| open + p);
            let end = close.map_or(body.len(), |c| c + 1);
            if !*pos_set {
                let inside = &body[open + 1..close.unwrap_or(body.len())];
                if let Some(p) = point_of(inside, if is_pos { 2 } else { 4 }) {
                    out.pos = Some(p);
                    *pos_set = true;
                }
            }
            at = end;
            continue;
        }
        if !*an_set
            && rest.starts_with("\\an")
            && at + 3 < bytes.len()
            && (b'1'..=b'9').contains(&bytes[at + 3])
        {
            out.align = i32::from(bytes[at + 3] - b'0');
            *an_set = true;
        }
        let ch = rest.chars().next().unwrap();
        kept.push(ch);
        at += ch.len_utf8();
    }
    kept
}

fn shift_unit(u: &mut Unit, dx: f64, dy: f64, align: i32) {
    u.left += dx;
    u.center += dx;
    u.right += dx;
    u.top += dy;
    u.middle += dy;
    u.bottom += dy;
    let column = (align - 1).rem_euclid(3);
    u.x = match column {
        0 => u.left,
        1 => u.center,
        _ => u.right,
    };
    u.y = if align >= 7 {
        u.top
    } else if align >= 4 {
        u.middle
    } else {
        u.bottom
    };
}

fn has_karaoke_tags(text: &str) -> bool {
    let mut search = 0usize;
    while let Some(open_rel) = text[search..].find('{') {
        let open = search + open_rel;
        let close = text[open..].find('}').map_or(text.len(), |c| open + c);
        let body = &text[open..close];
        let mut at = 0usize;
        while let Some(slash_rel) = body[at..].find('\\') {
            let tag_start = at + slash_rel + 1;
            let tag = &body[tag_start..];
            let after = tag
                .strip_prefix("kf")
                .or_else(|| tag.strip_prefix("ko"))
                .or_else(|| tag.strip_prefix('k'))
                .or_else(|| tag.strip_prefix('K'));
            if let Some(r) = after
                && r.as_bytes().first().is_some_and(u8::is_ascii_digit)
            {
                return true;
            }
            at = tag_start;
        }
        search = open + 1;
    }
    false
}

fn span_the_line(u: &mut Unit, line: &Unit) {
    u.start = 0.0;
    u.rel_start = 0.0;
    u.end = line.duration;
    u.rel_end = line.duration;
    u.duration = line.duration;
    u.kdur = line.kdur;
    u.mid = line.duration / 2.0;
    u.i = 1.0;
    u.blank = u.text.trim_matches([' ', '\t']).is_empty() || u.text == "\u{3000}";
}

fn one_syllable(line: &mut LaidLine) {
    if line.syls.len() == 1 {
        let sole = line.syls[0].clone();
        let style = sole.style.clone();
        line.syls[0] = Unit {
            style,
            ..Unit::default()
        };
        line.syls.push(sole);
        if !line.chars.is_empty() {
            let first = std::mem::take(&mut line.chars[0]);
            line.chars.push(first);
        }
        if !line.kara_syllables.is_empty() {
            let first = line.kara_syllables[0].clone();
            line.kara_syllables.truncate(1);
            line.kara_syllables[0] = KaraSyllable::default();
            line.kara_syllables.push(first);
        }
    }
    let line_unit = line.line.clone();
    for s in 1..line.syls.len() {
        span_the_line(&mut line.syls[s], &line_unit);
        line.syls[s].blank = line.syls[s].space_stripped.is_empty();
        if s < line.chars.len() {
            for c in &mut line.chars[s] {
                span_the_line(c, &line_unit);
            }
        }
    }
    for s in 1..line.kara_syllables.len() {
        let k = &mut line.kara_syllables[s];
        k.i = 1;
        k.start = 0.0;
        k.end = line_unit.duration;
        k.duration = line_unit.duration;
        k.kdur = line_unit.kdur;
        k.highlights = vec![Highlight {
            start: 0.0,
            end: line_unit.duration,
            duration: line_unit.duration,
        }];
        k.inline_fx.clear();
    }
    line.syln = line.syls.len() as i32 - 1;
}
