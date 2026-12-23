use std::collections::BTreeMap;

use unicode_segmentation::UnicodeSegmentation;

use crate::gradient_geometry::{
    Contour, MaskFrame, Point, Rect, Shape, as_rect, box_mask, format_shape, inset, linear_frame,
    parse_drawing, rect_contour, ring_mask, slab, star_mask, vignette_mask, wedge_mask,
};
use crate::style::StyleValues;
use crate::tag_lerp::{self as lerp, Blend, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(usize)]
pub enum Mode {
    #[default]
    Rect = 0,
    Rotated = 1,
    Skew = 2,
    ClipEdge = 3,
    Wedge = 4,
    ByChar = 5,
    ByLine = 6,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(usize)]
pub enum MaskShape {
    #[default]
    Wedge = 0,
    Box = 1,
    Ring = 2,
    Star = 3,
    Vignette = 4,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagStops {
    pub key: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub mode: Mode,
    pub blend: Blend,
    pub tags: Vec<TagStops>,
    pub picked_lines: bool,
    pub start: Point,
    pub end: Point,
    pub strip: f64,
    pub overlap: f64,
    pub accel: f64,
    pub skew: f64,
    pub merge: bool,
    pub measured: bool,
    pub shape: MaskShape,
    pub mask: MaskFrame,
    pub thickness: f64,
    pub spacing: f64,
    pub spikes: i32,
    pub centre: f64,
    pub hole: f64,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            mode: Mode::Rect,
            blend: Blend::Rgb,
            tags: Vec::new(),
            picked_lines: false,
            start: Point::default(),
            end: Point::default(),
            strip: 1.0,
            overlap: 0.0,
            accel: 1.0,
            skew: 0.0,
            merge: true,
            measured: true,
            shape: MaskShape::Wedge,
            mask: MaskFrame::default(),
            thickness: 0.1,
            spacing: 20.0,
            spikes: 12,
            centre: 0.5,
            hole: 0.3,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineIn {
    pub text: String,
    pub style: StyleValues,
    pub rect: Option<Rect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NoTags,
    TooFewStops,
    StopsDiffer,
    NothingDiffers,
    NoLength,
    NoArea,
    NeedsClip,
    InverseClip,
    NoText,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TextPiece {
    pub block: bool,
    pub text: String,
    pub tags: Vec<String>,
}

fn split_tags(block: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0i32;
    for ch in block.chars() {
        if ch == '\\' && depth == 0 {
            out.push(String::new());
        }
        if out.is_empty() {
            out.push(String::new());
        }
        out.last_mut().unwrap().push(ch);
        if ch == '(' {
            depth += 1;
        } else if ch == ')' && depth > 0 {
            depth -= 1;
        }
    }
    out
}

pub(crate) fn parse_text_pieces(text: &str) -> Vec<TextPiece> {
    let mut out: Vec<TextPiece> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let open = text[i..].find('{').map(|rel| i + rel);
        let close = open.and_then(|o| text[o..].find('}').map(|rel| o + rel));
        if open != Some(i) || close.is_none() {
            let end = if close.is_none() {
                text.len()
            } else {
                open.unwrap()
            };
            if let Some(last) = out.last_mut()
                && !last.block
            {
                last.text.push_str(&text[i..end]);
            } else {
                out.push(TextPiece {
                    block: false,
                    text: text[i..end].to_owned(),
                    tags: Vec::new(),
                });
            }
            i = end;
            continue;
        }
        let o = open.unwrap();
        let c = close.unwrap();
        out.push(TextPiece {
            block: true,
            text: String::new(),
            tags: split_tags(&text[o + 1..c]),
        });
        i = c + 1;
    }
    out
}

pub(crate) fn render_text_pieces(pieces: &[TextPiece]) -> String {
    let mut out = String::new();
    for p in pieces {
        if !p.block {
            out.push_str(&p.text);
            continue;
        }
        if p.tags.is_empty() {
            continue;
        }
        out.push('{');
        for t in &p.tags {
            out.push_str(t);
        }
        out.push('}');
    }
    out
}

const NAMES: &[&str] = &[
    "alpha", "xbord", "ybord", "xshad", "yshad", "iclip", "fscx", "fscy", "bord", "shad", "blur",
    "clip", "move", "pos", "org", "fsp", "frx", "fry", "frz", "fax", "fay", "fs", "fr", "be", "1c",
    "2c", "3c", "4c", "1a", "2a", "3a", "4a", "an", "c", "p", "t",
];

fn name_of(tag: &str) -> &'static str {
    let Some(rest) = tag.strip_prefix('\\') else {
        return "";
    };
    let rest = rest.trim_start_matches(' ');
    for &name in NAMES {
        if let Some(after) = rest.strip_prefix(name) {
            if name == "p"
                && after
                    .as_bytes()
                    .first()
                    .is_some_and(|b| !b.is_ascii_digit())
            {
                continue;
            }
            return name;
        }
    }
    ""
}

fn args_of(tag: &str) -> &str {
    let name = name_of(tag);
    if name.is_empty() {
        return "";
    }
    if let Some(pos) = tag.find(name) {
        &tag[pos + name.len()..]
    } else {
        ""
    }
}

fn key_of(name: &str) -> &str {
    lerp::tag_spec(name).map_or(name, |s| s.key)
}

fn with_first_block(mut pieces: Vec<TextPiece>) -> Vec<TextPiece> {
    if pieces.first().is_none_or(|p| !p.block) {
        pieces.insert(
            0,
            TextPiece {
                block: true,
                text: String::new(),
                tags: Vec::new(),
            },
        );
    }
    pieces
}

fn drop_key(block: &mut TextPiece, key: &str) {
    block.tags.retain(|t| {
        let name = name_of(t);
        name.is_empty() || name == "t" || key_of(name) != key
    });
}

fn drop_key_everywhere(pieces: &mut [TextPiece], key: &str) {
    for p in pieces {
        if p.block {
            drop_key(p, key);
        }
    }
}

struct ClipRead {
    inverse: bool,
    rect: Option<Rect>,
    shape: Shape,
}

fn atoi_prefix(s: &str) -> i32 {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    let start_digits = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start_digits {
        return 0;
    }
    s[..i].parse::<i32>().unwrap_or(0)
}

fn clip_of(pieces: &[TextPiece]) -> Option<ClipRead> {
    for p in pieces {
        if !p.block {
            continue;
        }
        for t in &p.tags {
            let name = name_of(t);
            if name != "clip" && name != "iclip" {
                continue;
            }
            let args = args_of(t).trim_start_matches(' ');
            if args.len() < 2 || !args.starts_with('(') {
                continue;
            }
            let inner = match args.rfind(')') {
                Some(end) if end >= 1 => &args[1..end],
                _ => &args[1..],
            };
            let inverse = name == "iclip";
            let wrapped = format!("({inner})");
            if let Some(rect) = lerp::parse(lerp::tag_spec("clip").unwrap(), &wrapped) {
                let v = rect.v;
                let r = Rect {
                    x1: v[0].min(v[2]),
                    y1: v[1].min(v[3]),
                    x2: v[0].max(v[2]),
                    y2: v[1].max(v[3]),
                };
                return Some(ClipRead {
                    inverse,
                    rect: Some(r),
                    shape: vec![rect_contour(r)],
                });
            }
            let mut divisor = 1.0;
            let mut draw = inner;
            if let Some(comma) = inner.find(',')
                && !inner[..comma].contains('m')
            {
                let scale = atoi_prefix(&inner[..comma]).max(1);
                divisor = 2_f64.powi(scale - 1);
                draw = &inner[comma + 1..];
            }
            return Some(ClipRead {
                inverse,
                rect: None,
                shape: parse_drawing(draw, divisor),
            });
        }
    }
    None
}

fn drop_clips(pieces: &mut [TextPiece]) {
    for p in pieces {
        if p.block {
            p.tags.retain(|t| {
                let name = name_of(t);
                name != "clip" && name != "iclip"
            });
        }
    }
}

fn clip_tag(shape: &Shape, rect: bool) -> String {
    if rect && let Some(r) = as_rect(shape) {
        return format!(
            "\\clip({},{},{},{})",
            r.x1.round() as i64,
            r.y1.round() as i64,
            r.x2.round() as i64,
            r.y2.round() as i64
        );
    }
    format!("\\clip({})", format_shape(shape, 0))
}

fn value_in(block: &TextPiece, key: &str) -> Option<Value> {
    let mut out = None;
    for t in &block.tags {
        let name = name_of(t);
        if name.is_empty() || name == "t" || key_of(name) != key {
            continue;
        }
        if let Some(spec) = lerp::tag_spec(name)
            && let Some(v) = lerp::parse(spec, args_of(t))
        {
            out = Some(v);
        }
    }
    out
}

struct Region {
    shape: Shape,
    rect: bool,
    inverse: bool,
    from_clip: bool,
}

fn region_of(line: &LineIn) -> Result<Region, Problem> {
    let pieces = parse_text_pieces(&line.text);
    if let Some(clip) = clip_of(&pieces) {
        if clip.shape.is_empty() {
            return Err(Problem::NoArea);
        }
        return Ok(Region {
            shape: clip.shape,
            rect: clip.rect.is_some(),
            inverse: clip.inverse,
            from_clip: true,
        });
    }
    let Some(b) = line.rect else {
        return Err(Problem::NoArea);
    };
    let r = Rect {
        x1: b.x1.floor(),
        y1: b.y1.floor(),
        x2: b.x2.ceil(),
        y2: b.y2.ceil(),
    };
    Ok(Region {
        shape: vec![rect_contour(r)],
        rect: true,
        inverse: false,
        from_clip: false,
    })
}

struct Span {
    from: f64,
    to: f64,
    way: OnWay,
}

const MAX_STRIPS: usize = 8_192;

/// Where a strip is on the gradient's way: the point its values are from, and the part it covers, both from 0 to 1.
#[derive(Clone, Copy)]
struct OnWay {
    t: f64,
    from: f64,
    to: f64,
}

/// One Line of a gradient in strips, with the part of the gradient's way it covers, from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub text: String,
    pub from: f64,
    pub to: f64,
}

fn linear_shapes(
    spec: &Spec,
    region: &Region,
    mut ways: Option<&mut Vec<OnWay>>,
    tags: &dyn Fn(f64) -> String,
) -> Result<Vec<Shape>, Problem> {
    if !spec.start.x.is_finite()
        || !spec.start.y.is_finite()
        || !spec.end.x.is_finite()
        || !spec.end.y.is_finite()
        || !spec.strip.is_finite()
        || spec.strip <= 0.0
    {
        return Err(Problem::NoLength);
    }
    let mut end = spec.end;
    if spec.mode == Mode::Rect {
        if (end.x - spec.start.x).abs() >= (end.y - spec.start.y).abs() {
            end.y = spec.start.y;
        } else {
            end.x = spec.start.x;
        }
    }
    let skew = if spec.mode == Mode::Skew {
        spec.skew
    } else {
        0.0
    };
    let Some(frame) = linear_frame(spec.start, end, skew) else {
        return Err(Problem::NoLength);
    };
    let raw = (frame.length / spec.strip).ceil();
    if !raw.is_finite() {
        return Err(Problem::NoLength);
    }
    let count = (raw.min(MAX_STRIPS as f64) as usize).clamp(2, MAX_STRIPS);
    let overlap_step = if spec.overlap.is_finite() {
        spec.overlap
    } else {
        0.0
    };
    let mut bounds = vec![0.0_f64; count + 1];
    bounds[0] = f64::NEG_INFINITY;
    bounds[count] = f64::INFINITY;
    for (k, slot) in bounds.iter_mut().enumerate().take(count).skip(1) {
        let mut at = k as f64 * spec.strip;
        if spec.mode == Mode::Rect {
            let horizontal = end.y == spec.start.y;
            let origin = if horizontal {
                spec.start.x
            } else {
                spec.start.y
            };
            let delta = if horizontal {
                end.x - spec.start.x
            } else {
                end.y - spec.start.y
            };
            let sign = if delta < 0.0 { -1.0 } else { 1.0 };
            at = ((origin + sign * at).round() - origin).abs();
        }
        *slot = at;
    }
    let way = |k: usize| (bounds[k] / frame.length).clamp(0.0, 1.0);
    let mut pieces: Vec<Span> = Vec::new();
    let mut last = String::new();
    for k in 0..count {
        let t = lerp::accelerate(k as f64 / (count - 1) as f64, spec.accel);
        let text = tags(t);
        let overlap = if k + 1 < count { overlap_step } else { 0.0 };
        if spec.merge && !pieces.is_empty() && text == last {
            let last = pieces.last_mut().unwrap();
            last.to = bounds[k + 1] + overlap;
            last.way.to = way(k + 1);
            continue;
        }
        pieces.push(Span {
            from: bounds[k],
            to: bounds[k + 1] + overlap,
            way: OnWay {
                t,
                from: way(k),
                to: way(k + 1),
            },
        });
        last = text;
    }
    let mut out = Vec::new();
    for p in pieces {
        let shape = slab(&region.shape, frame, p.from, p.to);
        if shape.is_empty() {
            continue;
        }
        out.push(shape);
        if let Some(ref mut ways) = ways {
            ways.push(p.way);
        }
    }
    if out.is_empty() {
        return Err(Problem::NoArea);
    }
    Ok(out)
}

fn edge_shapes(
    spec: &Spec,
    region: &Region,
    mut ways: Option<&mut Vec<OnWay>>,
    tags: &dyn Fn(f64) -> String,
) -> Result<Vec<Shape>, Problem> {
    if !region.from_clip {
        return Err(Problem::NeedsClip);
    }
    if region.inverse {
        return Err(Problem::InverseClip);
    }
    if !spec.strip.is_finite() || spec.strip <= 0.0 {
        return Err(Problem::NoLength);
    }
    let mut insets = Vec::new();
    for k in 0..512usize {
        let s = inset(&region.shape, k as f64 * spec.strip);
        if s.is_empty() {
            break;
        }
        insets.push(s);
    }
    if insets.is_empty() {
        return Err(Problem::NoArea);
    }
    let count = insets.len();
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut group_t: Vec<f64> = Vec::new();
    let mut last = String::new();
    for k in 0..count {
        let t = lerp::accelerate(
            if count < 2 {
                0.0
            } else {
                k as f64 / (count - 1) as f64
            },
            spec.accel,
        );
        let text = tags(t);
        if spec.merge && !groups.is_empty() && text == last {
            groups.last_mut().unwrap().1 = k;
            continue;
        }
        groups.push((k, k));
        group_t.push(t);
        last = text;
    }
    let mut out = Vec::with_capacity(groups.len());
    for (g, &(first, second)) in groups.iter().enumerate() {
        let mut band = insets[first].clone();
        if second + 1 < count {
            for c in &insets[second + 1] {
                let mut rev: Contour = c.clone();
                rev.reverse();
                band.push(rev);
            }
        }
        out.push(band);
        if let Some(ref mut ways) = ways {
            ways.push(OnWay {
                t: group_t[g],
                from: first as f64 / count as f64,
                to: (second + 1) as f64 / count as f64,
            });
        }
    }
    Ok(out)
}

fn shapes_for(
    spec: &Spec,
    line: &LineIn,
    ways: Option<&mut Vec<OnWay>>,
    tags: &dyn Fn(f64) -> String,
) -> Result<(Vec<Shape>, bool), Problem> {
    let region = region_of(line)?;
    if spec.mode != Mode::ClipEdge && region.inverse {
        return Err(Problem::InverseClip);
    }
    let rect = region.rect && spec.mode == Mode::Rect;
    let shapes = if spec.mode == Mode::ClipEdge {
        edge_shapes(spec, &region, ways, tags)?
    } else {
        linear_shapes(spec, &region, ways, tags)?
    };
    Ok((shapes, rect))
}

fn values_text(spec: &Spec, t: f64) -> String {
    let mut out = String::new();
    for stop in &spec.tags {
        if let Some(s) = lerp::tag_spec(&stop.key) {
            out.push_str(&lerp::format(
                s,
                lerp::lerp(s, stop.from, stop.to, t, spec.blend),
            ));
        }
    }
    out
}

fn with_tags(pieces: Vec<TextPiece>, tags: &[(String, String)], clip: &str) -> String {
    let mut pieces = with_first_block(pieces);
    drop_clips(&mut pieces);
    for (key, _) in tags {
        drop_key_everywhere(&mut pieces, key);
    }
    for (_, tag) in tags {
        pieces[0].tags.push(tag.clone());
    }
    if !clip.is_empty() {
        pieces[0].tags.push(clip.to_owned());
    }
    render_text_pieces(&pieces)
}

fn formatted_tags(spec: &Spec, t: f64) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for stop in &spec.tags {
        if let Some(s) = lerp::tag_spec(&stop.key) {
            out.push((
                stop.key.clone(),
                lerp::format(s, lerp::lerp(s, stop.from, stop.to, t, spec.blend)),
            ));
        }
    }
    out
}

struct Unit {
    piece: usize,
    from: usize,
    to: usize,
    space: bool,
    breaks: bool,
}

fn units_of(pieces: &[TextPiece]) -> Vec<Unit> {
    let mut out = Vec::new();
    for (p, piece) in pieces.iter().enumerate() {
        if piece.block {
            continue;
        }
        let text = piece.text.as_str();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\\'
                && i + 1 < bytes.len()
                && matches!(bytes[i + 1], b'N' | b'n' | b'h')
            {
                out.push(Unit {
                    piece: p,
                    from: i,
                    to: i + 2,
                    space: bytes[i + 1] == b'h',
                    breaks: bytes[i + 1] != b'h',
                });
                i += 2;
                continue;
            }
            let next_len = text[i..].graphemes(true).next().map_or(1, str::len);
            let j = i + next_len;
            let space = bytes[i] == b' ' || bytes[i] == b'\t';
            out.push(Unit {
                piece: p,
                from: i,
                to: j,
                space,
                breaks: false,
            });
            i = j;
        }
    }
    out
}

pub fn replace_tag(text: &str, key: &str, tag: &str) -> String {
    let mut pieces = with_first_block(parse_text_pieces(text));
    drop_key_everywhere(&mut pieces, key);
    pieces[0].tags.push(tag.to_owned());
    render_text_pieces(&pieces)
}

pub fn vector_clip(text: &str) -> Option<Shape> {
    let clip = clip_of(&parse_text_pieces(text))?;
    if clip.rect.is_some() || clip.inverse {
        return None;
    }
    Some(clip.shape)
}

pub fn start_value(text: &str, key: &str, style: &StyleValues) -> Option<Value> {
    let pieces = parse_text_pieces(text);
    if let Some(first) = pieces.first()
        && first.block
        && let Some(v) = value_in(first, key)
    {
        return Some(v);
    }
    let spec = lerp::tag_spec(key)?;
    lerp::style_default(spec, style)
}

pub fn strip_shapes(spec: &Spec, line: &LineIn) -> Result<Vec<Shape>, Problem> {
    let (shapes, _) = shapes_for(spec, line, None, &|t| values_text(spec, t))?;
    Ok(shapes)
}

pub fn strips(spec: &Spec, line: &LineIn) -> Result<Vec<Strip>, Problem> {
    if spec.tags.is_empty() {
        return Err(Problem::NoTags);
    }
    let mut ways = Vec::new();
    let (shapes, rect) = shapes_for(spec, line, Some(&mut ways), &|t| values_text(spec, t))?;
    let pieces = parse_text_pieces(&line.text);
    let mut out = Vec::with_capacity(shapes.len());
    for (shape, &OnWay { t, from, to }) in shapes.iter().zip(&ways) {
        let text = with_tags(
            pieces.clone(),
            &formatted_tags(spec, t),
            &clip_tag(shape, rect),
        );
        out.push(Strip { text, from, to });
    }
    Ok(out)
}

pub fn strips_from_stops(spec: &Spec, stops: &[LineIn]) -> Result<Vec<Strip>, Problem> {
    if stops.len() < 2 {
        return Err(Problem::TooFewStops);
    }
    let layouts: Vec<Vec<TextPiece>> = stops
        .iter()
        .map(|s| with_first_block(parse_text_pieces(&s.text)))
        .collect();
    let first_layout = &layouts[0];
    for l in &layouts {
        if l.len() != first_layout.len() {
            return Err(Problem::StopsDiffer);
        }
        for (a, b) in l.iter().zip(first_layout) {
            if a.block != b.block || (!a.block && a.text != b.text) {
                return Err(Problem::StopsDiffer);
            }
        }
    }
    struct Graded {
        block: usize,
        key: String,
        values: Vec<Value>,
    }
    let mut graded = Vec::new();
    let mut carried: Vec<BTreeMap<String, Value>> = vec![BTreeMap::new(); stops.len()];
    for j in 0..first_layout.len() {
        if !first_layout[j].block {
            continue;
        }
        let mut keys: Vec<String> = Vec::new();
        for s in 0..stops.len() {
            for t in &layouts[s][j].tags {
                let name = name_of(t);
                if name.is_empty()
                    || name == "t"
                    || name == "clip"
                    || name == "iclip"
                    || lerp::tag_spec(name).is_none()
                {
                    continue;
                }
                let key = key_of(name).to_owned();
                if let Some(v) = value_in(&layouts[s][j], &key) {
                    carried[s].insert(key.clone(), v);
                    if !keys.contains(&key) {
                        keys.push(key);
                    }
                }
            }
        }
        for key in keys {
            let mut g = Graded {
                block: j,
                key: key.clone(),
                values: Vec::with_capacity(stops.len()),
            };
            let tag_spec = lerp::tag_spec(&key).unwrap();
            for s in 0..stops.len() {
                let v = carried[s]
                    .get(&key)
                    .copied()
                    .or_else(|| lerp::style_default(tag_spec, &stops[s].style));
                let Some(v) = v else {
                    break;
                };
                g.values.push(v);
            }
            if g.values.len() == stops.len() && g.values.iter().any(|&v| v != g.values[0]) {
                graded.push(g);
            }
        }
    }
    if graded.is_empty() {
        return Err(Problem::NothingDiffers);
    }
    let tags_at = |t: f64| -> Vec<(usize, String)> {
        let at = lerp::stop_at(t, stops.len());
        graded
            .iter()
            .map(|g| {
                let tag = lerp::tag_spec(&g.key).unwrap();
                (
                    g.block,
                    lerp::format(
                        tag,
                        lerp::lerp(
                            tag,
                            g.values[at.index],
                            g.values[at.index + 1],
                            at.t,
                            spec.blend,
                        ),
                    ),
                )
            })
            .collect()
    };
    let mut ways = Vec::new();
    let (shapes, rect) = shapes_for(spec, &stops[0], Some(&mut ways), &|t| {
        let mut all = String::new();
        for (block, tag) in tags_at(t) {
            all.push_str(&block.to_string());
            all.push_str(&tag);
        }
        all
    })?;
    let mut out = Vec::with_capacity(shapes.len());
    for (shape, &OnWay { t, from, to }) in shapes.iter().zip(&ways) {
        let mut pieces = first_layout.clone();
        drop_clips(&mut pieces);
        for g in &graded {
            drop_key(&mut pieces[g.block], &g.key);
        }
        for (block, tag) in tags_at(t) {
            pieces[block].tags.push(tag);
        }
        pieces[0].tags.push(clip_tag(shape, rect));
        let text = render_text_pieces(&pieces);
        out.push(Strip { text, from, to });
    }
    Ok(out)
}

pub type WidthMeasurer<'a> = &'a dyn Fn(&str) -> Option<f64>;

pub fn by_char_text(
    spec: &Spec,
    line: &LineIn,
    measure: Option<WidthMeasurer<'_>>,
) -> Result<String, Problem> {
    let active_tags: Vec<(&TagStops, &lerp::TagSpec)> = spec
        .tags
        .iter()
        .filter_map(|tag| lerp::tag_spec(&tag.key).map(|s| (tag, s)))
        .collect();
    if active_tags.is_empty() {
        return Err(Problem::NoTags);
    }
    let mut pieces = with_first_block(parse_text_pieces(&line.text));
    let units = units_of(&pieces);
    let counted: Vec<usize> = units
        .iter()
        .enumerate()
        .filter_map(|(i, u)| (!u.breaks).then_some(i))
        .collect();
    if counted.is_empty() {
        return Err(Problem::NoText);
    }
    let mut place = vec![0.0_f64; counted.len()];
    let mut measured_ok = false;
    if spec.measured
        && let Some(measure_fn) = measure
        && counted.len() > 1
    {
        let mut prefix = String::new();
        let mut centres = Vec::with_capacity(counted.len());
        let mut before = 0.0;
        measured_ok = true;
        for &i in &counted {
            let u = &units[i];
            let unit_text = &pieces[u.piece].text[u.from..u.to];
            if unit_text == "\\h" {
                prefix.push(' ');
            } else {
                prefix.push_str(unit_text);
            }
            let Some(after) = measure_fn(&prefix) else {
                measured_ok = false;
                break;
            };
            centres.push((before + after) / 2.0);
            before = after;
        }
        if measured_ok && *centres.last().unwrap() > centres[0] {
            let span = *centres.last().unwrap() - centres[0];
            for (slot, &c) in place.iter_mut().zip(&centres) {
                *slot = (c - centres[0]) / span;
            }
        } else {
            measured_ok = false;
        }
    }
    if !measured_ok {
        for (k, slot) in place.iter_mut().enumerate() {
            *slot = if counted.len() < 2 {
                0.0
            } else {
                k as f64 / (counted.len() - 1) as f64
            };
        }
    }
    struct Stop {
        at: f64,
        value: Value,
    }
    let mut stops = Vec::with_capacity(active_tags.len());
    for &(tag, _) in &active_tags {
        let mut list = vec![Stop {
            at: 0.0,
            value: tag.from,
        }];
        let mut k = 0;
        for (p, piece) in pieces.iter().enumerate() {
            if piece.block && p > 0 {
                while k < counted.len() && units[counted[k]].piece < p {
                    k += 1;
                }
                if k > 0
                    && k < counted.len()
                    && let Some(v) = value_in(piece, &tag.key)
                {
                    list.push(Stop {
                        at: place[k],
                        value: v,
                    });
                }
            }
        }
        list.push(Stop {
            at: 1.0,
            value: tag.to,
        });
        stops.push(list);
    }
    for &(tag, _) in &active_tags {
        drop_key_everywhere(&mut pieces, &tag.key);
    }
    let value_at = |tag_idx: usize, at: f64| -> String {
        let list = &stops[tag_idx];
        let mut i = 0;
        while i + 2 < list.len() && at > list[i + 1].at {
            i += 1;
        }
        let span = list[i + 1].at - list[i].at;
        let local = lerp::accelerate(
            if span > 0.0 {
                (at - list[i].at) / span
            } else {
                0.0
            },
            spec.accel,
        );
        let s = active_tags[tag_idx].1;
        lerp::format(
            s,
            lerp::lerp(s, list[i].value, list[i + 1].value, local, spec.blend),
        )
    };
    let mut out: Vec<TextPiece> = Vec::new();
    let mut shown = vec![String::new(); active_tags.len()];
    let mut k = 0;
    for (p, piece) in pieces.iter().enumerate() {
        if piece.block {
            out.push(piece.clone());
            continue;
        }
        let text = piece.text.as_str();
        let mut done = 0;
        for u in &units {
            if u.piece != p {
                continue;
            }
            if u.breaks || u.space {
                if !u.breaks {
                    k += 1;
                }
                continue;
            }
            let mut tags = Vec::new();
            for (t, prev) in shown.iter_mut().enumerate().take(active_tags.len()) {
                let tag = value_at(t, place[k]);
                if tag != *prev {
                    *prev = tag.clone();
                    tags.push(tag);
                }
            }
            k += 1;
            if tags.is_empty() {
                continue;
            }
            if u.from > done {
                out.push(TextPiece {
                    block: false,
                    text: text[done..u.from].to_owned(),
                    tags: Vec::new(),
                });
                done = u.from;
            }
            if out.last().is_none_or(|last| !last.block) {
                out.push(TextPiece {
                    block: true,
                    text: String::new(),
                    tags: Vec::new(),
                });
            }
            out.last_mut().unwrap().tags.extend(tags);
        }
        if done < text.len() {
            out.push(TextPiece {
                block: false,
                text: text[done..].to_owned(),
                tags: Vec::new(),
            });
        }
    }
    Ok(render_text_pieces(&out))
}

pub fn by_line_text(
    spec: &Spec,
    line: &LineIn,
    index: usize,
    count: usize,
) -> Result<String, Problem> {
    if spec.tags.is_empty() {
        return Err(Problem::NoTags);
    }
    let t = lerp::accelerate(
        if count < 2 {
            0.0
        } else {
            index as f64 / (count - 1) as f64
        },
        spec.accel,
    );
    let mut text = line.text.clone();
    for (key, tag) in formatted_tags(spec, t) {
        text = replace_tag(&text, &key, &tag);
    }
    Ok(text)
}

pub fn mask_text(spec: &Spec, line: &LineIn) -> Result<String, Problem> {
    let drawing = match spec.shape {
        MaskShape::Wedge => wedge_mask(spec.mask, spec.thickness, spec.spacing),
        MaskShape::Box => box_mask(spec.mask, spec.spacing),
        MaskShape::Ring => ring_mask(spec.mask.p1, spec.mask.p2, spec.spacing),
        MaskShape::Star => star_mask(spec.mask.p1, spec.mask.p2, spec.spikes, spec.centre),
        MaskShape::Vignette => vignette_mask(spec.mask.p1, spec.mask.p2, spec.spacing, spec.hole),
    };
    if drawing.is_empty() {
        return Err(Problem::NoLength);
    }
    let pieces = parse_text_pieces(&line.text);
    let mut first = if pieces.first().is_some_and(|p| p.block) {
        pieces[0].clone()
    } else {
        TextPiece {
            block: true,
            text: String::new(),
            tags: Vec::new(),
        }
    };
    const DROPPED: &[&str] = &[
        "xbord", "ybord", "xshad", "yshad", "fax", "fay", "frx", "fry", "pos", "move", "an",
        "fscx", "fscy", "bord", "shad", "p",
    ];
    first.tags.retain(|t| {
        let name = name_of(t);
        if DROPPED.contains(&name) {
            return false;
        }
        !((name == "clip" || name == "iclip") && t.contains('m'))
    });
    for tag in [
        "\\an7",
        "\\pos(0,0)",
        "\\fscx100",
        "\\fscy100",
        "\\bord0",
        "\\shad0",
        "\\p1",
    ] {
        first.tags.push(tag.to_owned());
    }
    let mut out = render_text_pieces(&[first]);
    out.push_str(&drawing);
    Ok(out)
}
