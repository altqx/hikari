use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use hikari_seams::{GlyphStyle, TextOutline};
use skrifa::charmap::Charmap;
use skrifa::instance::{Location, Size};
use skrifa::metrics::GlyphMetrics;
use skrifa::outline::{DrawSettings, OutlineGlyphCollection, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::head::MacStyle;
use skrifa::raw::tables::kern::SubtableKind;
use skrifa::raw::tables::os2::SelectionFlags;
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

use crate::sfnt::{face_at, has_glyph, instance_of};

/// The bytes of a font and the index of a face in it.
pub type FaceBytes = (Arc<[u8]>, u32);

/// The slant that libass gives a face without an italic of its own.
const ITALIC_SHEAR: f64 = 0x5700 as f64 / 65536.0;
/// libass makes a face bold itself when it is more than 150 lighter than bold.
const BOLD_FROM: f32 = 550.0;
/// FreeType leaves a corner alone when it turns by more than about 160 degrees.
const SHARPEST_TURN: f64 = -0xF000 as f64 / 65536.0;

/// The characters of `text` that `face` has no glyph for, each once.
pub(crate) fn missing_characters(face: &FaceBytes, text: &str) -> String {
    let mut missing = String::new();
    for ch in text.chars() {
        let drawn = ch >= ' ' && ch != char::REPLACEMENT_CHARACTER;
        if drawn && !missing.contains(ch) && !has_glyph(&face.0, face.1, ch) {
            missing.push(ch);
        }
    }
    missing
}

/// Outlines `utf8` as an ASS drawing in the size, slant and weight that libass draws it in.
/// `fallback` has the faces for characters that `base` lacks.
pub fn outline_face_text(
    base: &FaceBytes,
    fallback: &HashMap<char, Option<FaceBytes>>,
    style: &GlyphStyle,
    utf8: &str,
) -> Option<TextOutline> {
    if !style.size.is_finite() || style.size <= 0.0 {
        return None;
    }
    let mut fonts = vec![OpenFont::new(base)?];
    let mut opened = vec![base];
    let mut font_of = HashMap::new();
    for ch in utf8.chars() {
        let Some(Some(face)) = fallback.get(&ch) else {
            continue;
        };
        let same = |open: &&FaceBytes| Arc::ptr_eq(&open.0, &face.0) && open.1 == face.1;
        if let Some(at) = opened.iter().position(same) {
            font_of.insert(ch, at);
        } else if let Some(font) = OpenFont::new(face) {
            font_of.insert(ch, fonts.len());
            fonts.push(font);
            opened.push(face);
        }
    }
    let mut faces = Vec::with_capacity(fonts.len());
    for font in &fonts {
        faces.push(SizedFace::new(font, style.size)?);
    }

    let base = &faces[0];
    let mut drawing = Drawing {
        out: String::new(),
        baseline: base.ascent,
        scale_x: style.scale_x / 100.0,
        scale_y: style.scale_y / 100.0,
    };
    let mut pen_x = 0.0;
    let mut previous: Option<(usize, GlyphId)> = None;
    for ch in utf8.chars() {
        let mut at = 0;
        let mut glyph = base.charmap.map(ch).unwrap_or(GlyphId::NOTDEF);
        if glyph == GlyphId::NOTDEF
            && let Some(&other) = font_of.get(&ch)
        {
            at = other;
            glyph = faces[at].charmap.map(ch).unwrap_or(GlyphId::NOTDEF);
        }
        let face = &faces[at];
        if let Some((before, left)) = previous
            && before == at
        {
            pen_x += face.kerning(left, glyph);
        }
        let Some(mut contours) = face.contours(glyph) else {
            previous = None;
            continue;
        };
        if style.bold && !face.bold {
            embolden(&mut contours, face.em * face.unit / 64.0);
        }
        if style.italic && !face.italic {
            for point in contours.iter_mut().flat_map(Contour::points_mut) {
                point.x += point.y * ITALIC_SHEAR;
            }
        }
        for contour in &contours {
            drawing.contour(contour, pen_x);
        }
        pen_x += face.advance(glyph) + style.spacing;
        previous = (glyph != GlyphId::NOTDEF).then_some((at, glyph));
    }

    if style.underline
        && let Some((centre, thickness)) = base.underline()
    {
        drawing.bar(pen_x, centre, thickness);
    }
    if style.strike_out
        && let Some((centre, thickness)) = base.strike_out()
    {
        drawing.bar(pen_x, centre, thickness);
    }
    let ascent = base.ascent * drawing.scale_y;
    let descent = base.descent * drawing.scale_y;
    Some(TextOutline {
        width: pen_x * drawing.scale_x,
        height: ascent + descent,
        ascent,
        descent,
        drawing: drawing.out,
    })
}

struct OpenFont<'a> {
    font: FontRef<'a>,
    location: Location,
    bold_instance: bool,
}

impl<'a> OpenFont<'a> {
    fn new(face: &'a FaceBytes) -> Option<Self> {
        let font = face_at(&face.0, face.1)?;
        let instance = instance_of(&font, face.1);
        let weights = font.axes().get_by_tag(Tag::new(b"wght"));
        let weight = (weights.zip(instance.as_ref()))
            .and_then(|(axis, instance)| instance.user_coords().nth(axis.index()));
        Some(Self {
            location: instance
                .map(|instance| instance.location())
                .unwrap_or_default(),
            bold_instance: weight.is_some_and(|weight| weight >= BOLD_FROM),
            font,
        })
    }
}

struct SizedFace<'a> {
    font: &'a FontRef<'a>,
    location: &'a Location,
    charmap: Charmap<'a>,
    outlines: OutlineGlyphCollection<'a>,
    metrics: GlyphMetrics<'a>,
    em: f64,
    /// Pixels for one unit of the font.
    unit: f64,
    ascent: f64,
    descent: f64,
    bold: bool,
    italic: bool,
}

impl<'a> SizedFace<'a> {
    fn new(open: &'a OpenFont<'a>, size: f64) -> Option<Self> {
        let font = &open.font;
        let head = font.head().ok()?;
        let hhea = font.hhea().ok()?;
        let em = f64::from(head.units_per_em());
        let os2 = font.os2().ok();
        let line = (
            f64::from(hhea.ascender().to_i16()),
            -f64::from(hhea.descender().to_i16()),
        );
        let win = os2.as_ref().map(|os2| {
            (
                f64::from(os2.us_win_ascent()),
                f64::from(os2.us_win_descent()),
            )
        });
        let win = win.filter(|(ascent, descent)| ascent + descent > 0.0);
        let typo = os2.as_ref().map(|os2| {
            (
                f64::from(os2.s_typo_ascender()),
                -f64::from(os2.s_typo_descender()),
            )
        });
        let prefers_typo = (os2.as_ref()).is_some_and(|os2| {
            os2.fs_selection()
                .contains(SelectionFlags::USE_TYPO_METRICS)
        });
        let freetype = if prefers_typo {
            typo.unwrap_or(line)
        } else if line != (0.0, 0.0) {
            line
        } else {
            typo.filter(|typo| *typo != (0.0, 0.0))
                .or(win)
                .unwrap_or(line)
        };
        let height = |(ascent, descent): (f64, f64)| ascent + descent;
        let shrink = win.map_or(1.0, |win| height(line) / height(win));
        let unit = size * shrink / height(freetype);
        if em <= 0.0 || !unit.is_finite() || unit <= 0.0 {
            return None;
        }
        let (ascent, descent) = match win {
            Some(win) => (size * win.0 / height(win), size * win.1 / height(win)),
            None => (freetype.0 * unit, freetype.1 * unit),
        };
        let (bold, italic) = match &os2 {
            Some(os2) => {
                let flags = os2.fs_selection();
                (
                    flags.contains(SelectionFlags::BOLD),
                    flags.intersects(SelectionFlags::ITALIC | SelectionFlags::OBLIQUE),
                )
            }
            None => (
                head.mac_style().contains(MacStyle::BOLD),
                head.mac_style().contains(MacStyle::ITALIC),
            ),
        };
        Some(Self {
            charmap: font.charmap(),
            outlines: font.outline_glyphs(),
            metrics: font.glyph_metrics(Size::unscaled(), &open.location),
            location: &open.location,
            font,
            em,
            unit,
            ascent,
            descent,
            bold: bold || open.bold_instance,
            italic,
        })
    }

    fn advance(&self, glyph: GlyphId) -> f64 {
        f64::from(self.metrics.advance_width(glyph).unwrap_or(0.0)) * self.unit
    }

    fn kerning(&self, left: GlyphId, right: GlyphId) -> f64 {
        let Ok(kern) = self.font.kern() else {
            return 0.0;
        };
        let mut units = 0;
        for table in kern.subtables().flatten() {
            if table.is_horizontal()
                && !table.is_cross_stream()
                && let Ok(SubtableKind::Format0(pairs)) = table.kind()
            {
                units += pairs.kerning(left, right).unwrap_or(0);
            }
        }
        f64::from(units) * self.unit
    }

    fn contours(&self, glyph: GlyphId) -> Option<Vec<Contour>> {
        let glyph = self.outlines.get(glyph)?;
        let mut pen = ContourPen {
            unit: self.unit,
            contours: Vec::new(),
        };
        let settings = DrawSettings::unhinted(Size::unscaled(), self.location);
        glyph.draw(settings, &mut pen).ok()?;
        Some(pen.contours)
    }

    fn underline(&self) -> Option<(f64, f64)> {
        let post = self.font.post().ok()?;
        Some(self.bar(
            post.underline_position().to_i16(),
            post.underline_thickness().to_i16(),
        ))
    }

    fn strike_out(&self) -> Option<(f64, f64)> {
        let os2 = self.font.os2().ok()?;
        Some(self.bar(os2.y_strikeout_position(), os2.y_strikeout_size()))
    }

    fn bar(&self, centre: i16, thickness: i16) -> (f64, f64) {
        (
            f64::from(centre) * self.unit,
            f64::from(thickness.max(1)) * self.unit,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

enum Segment {
    Line([Point; 1]),
    Quad([Point; 2]),
    Cubic([Point; 3]),
}

impl Segment {
    fn points(&self) -> &[Point] {
        match self {
            Self::Line(points) => points,
            Self::Quad(points) => points,
            Self::Cubic(points) => points,
        }
    }

    fn points_mut(&mut self) -> &mut [Point] {
        match self {
            Self::Line(points) => points,
            Self::Quad(points) => points,
            Self::Cubic(points) => points,
        }
    }
}

struct Contour {
    start: Point,
    segments: Vec<Segment>,
}

impl Contour {
    fn points_mut(&mut self) -> impl Iterator<Item = &mut Point> {
        let segments = self.segments.iter_mut().flat_map(Segment::points_mut);
        std::iter::once(&mut self.start).chain(segments)
    }

    /// The points in order, without the one that closes the contour.
    fn corners(&self) -> Vec<Point> {
        let segments = self.segments.iter().flat_map(Segment::points);
        let mut corners: Vec<Point> = std::iter::once(&self.start)
            .chain(segments)
            .copied()
            .collect();
        if corners.len() > 1 && corners.last() == corners.first() {
            corners.pop();
        }
        corners
    }
}

struct ContourPen {
    unit: f64,
    contours: Vec<Contour>,
}

impl ContourPen {
    fn point(&self, x: f32, y: f32) -> Point {
        Point {
            x: f64::from(x) * self.unit,
            y: f64::from(y) * self.unit,
        }
    }

    fn push(&mut self, segment: Segment) {
        if let Some(contour) = self.contours.last_mut() {
            contour.segments.push(segment);
        }
    }
}

impl OutlinePen for ContourPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Contour {
            start: self.point(x, y),
            segments: Vec::new(),
        });
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(Segment::Line([self.point(x, y)]));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.push(Segment::Quad([self.point(cx, cy), self.point(x, y)]));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.push(Segment::Cubic([
            self.point(cx0, cy0),
            self.point(cx1, cy1),
            self.point(x, y),
        ]));
    }

    fn close(&mut self) {
        if let Some(contour) = self.contours.last_mut()
            && let Some(end) = contour.segments.last().and_then(|s| s.points().last())
            && *end != contour.start
        {
            contour.segments.push(Segment::Line([contour.start]));
        }
    }
}

/// Makes the outline `strength` wider and higher, as FreeType's `FT_Outline_Embolden` does.
fn embolden(contours: &mut [Contour], strength: f64) {
    let corners: Vec<Vec<Point>> = contours.iter().map(Contour::corners).collect();
    let area: f64 = corners.iter().map(|corners| signed_area(corners)).sum();
    if area == 0.0 {
        return;
    }
    let side = if area > 0.0 { 1.0 } else { -1.0 };
    for (contour, corners) in contours.iter_mut().zip(corners) {
        let moved = embolden_corners(&corners, side, strength / 2.0);
        for (point, moved) in contour.points_mut().zip(moved.iter().cycle()) {
            *point = *moved;
        }
    }
}

fn signed_area(corners: &[Point]) -> f64 {
    let before = corners.iter().cycle().skip(corners.len().saturating_sub(1));
    corners
        .iter()
        .zip(before)
        .map(|(at, before)| (at.y - before.y) * (at.x + before.x))
        .sum()
}

/// `side` is 1 for outlines whose filled side is on the left, and -1 for the right.
fn embolden_corners(corners: &[Point], side: f64, half: f64) -> Vec<Point> {
    let count = corners.len();
    let towards = |from: usize, to: usize| {
        let (x, y) = (
            corners[to].x - corners[from].x,
            corners[to].y - corners[from].y,
        );
        let length = x.hypot(y);
        (length > 0.0).then(|| {
            let unit = Point {
                x: x / length,
                y: y / length,
            };
            (unit, length)
        })
    };
    let step = |from: usize, forward: bool| {
        let next = |at: usize| {
            if forward {
                (at + 1) % count
            } else {
                (at + count - 1) % count
            }
        };
        let mut at = next(from);
        while at != from {
            let edge = if forward {
                towards(from, at)
            } else {
                towards(at, from)
            };
            if edge.is_some() {
                return edge;
            }
            at = next(at);
        }
        None
    };
    let shifted = |at: usize| {
        let corner = corners[at];
        let (Some((into, length_in)), Some((out, length_out))) = (step(at, false), step(at, true))
        else {
            return corner;
        };
        let turn = into.x * out.x + into.y * out.y;
        let mut shift = Point::default();
        if turn > SHARPEST_TURN {
            let bisector = turn + 1.0;
            let bend = side * (out.x * into.y - out.y * into.x);
            let shortest = length_in.min(length_out);
            let reach = if half * bend <= shortest * bisector {
                half / bisector
            } else {
                shortest / bend
            };
            shift = Point {
                x: side * (into.y + out.y) * reach,
                y: -side * (into.x + out.x) * reach,
            };
        }
        Point {
            x: corner.x + half + shift.x,
            y: corner.y + half + shift.y,
        }
    };
    (0..count).map(shifted).collect()
}

struct Drawing {
    out: String,
    baseline: f64,
    scale_x: f64,
    scale_y: f64,
}

impl Drawing {
    fn command(&mut self, letter: char, points: &[Point], pen_x: f64) {
        if !self.out.is_empty() {
            self.out.push(' ');
        }
        self.out.push(letter);
        for point in points {
            self.number((pen_x + point.x) * self.scale_x);
            self.number((self.baseline - point.y) * self.scale_y);
        }
    }

    fn number(&mut self, value: f64) {
        let rounded = (value * 1000.0).round() / 1000.0;
        let _ = write!(self.out, " {}", rounded + 0.0);
    }

    fn contour(&mut self, contour: &Contour, pen_x: f64) {
        self.command('m', &[contour.start], pen_x);
        let mut from = contour.start;
        for segment in &contour.segments {
            match segment {
                Segment::Line(to) => self.command('l', to, pen_x),
                Segment::Cubic(points) => self.command('b', points, pen_x),
                Segment::Quad([control, to]) => {
                    let towards = |end: Point| Point {
                        x: end.x + 2.0 * (control.x - end.x) / 3.0,
                        y: end.y + 2.0 * (control.y - end.y) / 3.0,
                    };
                    self.command('b', &[towards(from), towards(*to), *to], pen_x);
                }
            }
            if let Some(end) = segment.points().last() {
                from = *end;
            }
        }
    }

    fn bar(&mut self, width: f64, centre: f64, thickness: f64) {
        let (low, high) = (centre - thickness / 2.0, centre + thickness / 2.0);
        let at = |x, y| Point { x, y };
        self.command('m', &[at(0.0, high)], 0.0);
        self.command('l', &[at(width, high), at(width, low), at(0.0, low)], 0.0);
    }
}
