use hikari_cmath_sys::ExactMaths;
use std::f64::consts::PI;
use std::sync::Arc;

use crate::eval::TextureLook;
use crate::image_source::DecodedImage;
use crate::random;

pub(crate) const MAX_GENERATED_LINE_BYTES: usize = 256 * 1024;
const MAX_SAMPLES: usize = 4_000_000;
const MAX_PIECES: usize = 200_000;
const POLYGON_SIDES: usize = 64;
const LOOK_HEIGHT: usize = 64;
const MAX_LOOK_WIDTH: usize = 640;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Pt {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rect {
    pub(crate) left: f64,
    pub(crate) top: f64,
    pub(crate) right: f64,
    pub(crate) bottom: f64,
}

impl Rect {
    fn is_empty(&self) -> bool {
        !(self.right > self.left && self.bottom > self.top)
    }

    fn corners(&self) -> [Pt; 4] {
        [
            Pt {
                x: self.left,
                y: self.top,
            },
            Pt {
                x: self.left,
                y: self.bottom,
            },
            Pt {
                x: self.right,
                y: self.bottom,
            },
            Pt {
                x: self.right,
                y: self.top,
            },
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoiseKind {
    Gradient,
    Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatternShape {
    Stripes,
    Checkers,
    Rings,
    Linear,
    Radial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CellsOutput {
    Distance,
    Edge,
    Cell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MixOp {
    Mix,
    Add,
    Multiply,
    Minimum,
    Maximum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageChannel {
    Luma,
    Alpha,
    Red,
    Green,
    Blue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageRepeat {
    None,
    Tile,
}

/// The fields of a texture source node, read once when the graph compiles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TextureFields {
    Noise {
        kind: NoiseKind,
        size: f64,
        octaves: u32,
        roughness: f64,
        detail: f64,
        period: f64,
        unit_space: bool,
    },
    Pattern {
        shape: PatternShape,
        size: f64,
        ratio: f64,
        cos: f64,
        sin: f64,
        from: Pt,
        to: Pt,
        unit_space: bool,
    },
    Cells {
        size: f64,
        jitter: f64,
        output: CellsOutput,
        unit_space: bool,
    },
    Image {
        image: Arc<DecodedImage>,
        scale: f64,
        channel: ImageChannel,
        repeat: ImageRepeat,
        unit_space: bool,
    },
}

impl TextureFields {
    pub(crate) fn unit_space(&self) -> bool {
        match self {
            Self::Noise { unit_space, .. }
            | Self::Pattern { unit_space, .. }
            | Self::Cells { unit_space, .. }
            | Self::Image { unit_space, .. } => *unit_space,
        }
    }

    pub(crate) fn seeded(&self) -> bool {
        !matches!(self, Self::Pattern { .. } | Self::Image { .. })
    }
}

/// What a texture node gives, read once when the graph compiles: a source, or how it combines the textures wired in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TextureRecipe {
    Source(TextureFields),
    Mix(MixOp),
    Adjust { low: f64, high: f64, invert: bool },
}

/// A texture where it is used: a source with its seed, time and the screen point its origin sits on, or a mix or adjustment of others.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Texture {
    Source {
        fields: TextureFields,
        seed: u64,
        time: f64,
        origin: Pt,
    },
    Mix {
        op: MixOp,
        amount: f64,
        a: Box<Texture>,
        b: Box<Texture>,
    },
    Adjust {
        low: f64,
        high: f64,
        invert: bool,
        input: Box<Texture>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TraceOptions {
    pub(crate) levels: usize,
    pub(crate) cell: f64,
    pub(crate) tolerance: f64,
    pub(crate) blocky: bool,
    pub(crate) banded: bool,
    pub(crate) scale: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TraceRefusal {
    TooManySamples,
    TooManyPieces,
}

fn millionths(v: f64) -> f64 {
    (v * 1e6 + 0.5).floor() / 1e6
}

pub(crate) fn turn_of(degrees: f64) -> (f64, f64) {
    let a = degrees * PI / 180.0;
    (millionths(a.exact_cos()), millionths(a.exact_sin()))
}

pub(crate) fn permutation(seed: u64) -> [u8; 256] {
    let mut p = [0u8; 256];
    for (i, v) in p.iter_mut().enumerate() {
        *v = i as u8;
    }
    for i in (1..256usize).rev() {
        let draw = random::unit_draw(random::mix(seed, i as u64));
        let j = ((draw * (i + 1) as f64).floor() as usize).min(i);
        p.swap(i, j);
    }
    p
}

fn lattice(floored: f64) -> usize {
    ((floored as i64) & 255) as usize
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn grad(h: u8, x: f64, y: f64, z: f64) -> f64 {
    let h = h & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

fn lattice_noise(perm: &[u8; 256], kind: NoiseKind, x: f64, y: f64, z: f64) -> f64 {
    let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
    let (xi, yi, zi) = (lattice(fx), lattice(fy), lattice(fz));
    let (x, y, z) = (x - fx, y - fy, z - fz);
    let (u, v, w) = (fade(x), fade(y), fade(z));
    let h = |i: usize| perm[i & 255] as usize;
    let a = h(xi) + yi;
    let aa = h(a) + zi;
    let ab = h(a + 1) + zi;
    let b = h(xi + 1) + yi;
    let ba = h(b) + zi;
    let bb = h(b + 1) + zi;
    let corner = |i: usize, dx: f64, dy: f64, dz: f64| match kind {
        NoiseKind::Gradient => grad(perm[i & 255], dx, dy, dz),
        NoiseKind::Value => f64::from(perm[i & 255]) / 255.0,
    };
    lerp(
        w,
        lerp(
            v,
            lerp(u, corner(aa, x, y, z), corner(ba, x - 1.0, y, z)),
            lerp(
                u,
                corner(ab, x, y - 1.0, z),
                corner(bb, x - 1.0, y - 1.0, z),
            ),
        ),
        lerp(
            v,
            lerp(
                u,
                corner(aa + 1, x, y, z - 1.0),
                corner(ba + 1, x - 1.0, y, z - 1.0),
            ),
            lerp(
                u,
                corner(ab + 1, x, y - 1.0, z - 1.0),
                corner(bb + 1, x - 1.0, y - 1.0, z - 1.0),
            ),
        ),
    )
}

fn frac(v: f64) -> f64 {
    v - v.floor()
}

fn bit(on: bool) -> f64 {
    if on { 1.0 } else { 0.0 }
}

fn clamp01(v: f64) -> f64 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

fn fbm(
    perm: &[u8; 256],
    kind: NoiseKind,
    (x, y, z): (f64, f64, f64),
    octaves: u32,
    roughness: f64,
    detail: f64,
) -> f64 {
    let mut total = 0.0;
    let mut norm = 0.0;
    let mut amp = 1.0;
    let mut freq = 1.0;
    for _ in 0..octaves {
        total += amp * lattice_noise(perm, kind, x * freq, y * freq, z * freq);
        norm += amp;
        amp *= roughness;
        freq *= detail;
    }
    let v = if norm > 0.0 { total / norm } else { 0.0 };
    match kind {
        NoiseKind::Gradient => v * 0.5 + 0.5,
        NoiseKind::Value => v,
    }
}

fn cells_at(perm: &[u8; 256], jitter: f64, output: CellsOutput, x: f64, y: f64) -> f64 {
    let (fx, fy) = (x.floor(), y.floor());
    let (mut d1, mut d2, mut cell) = (f64::INFINITY, f64::INFINITY, 0.0);
    for dy in [-1.0, 0.0, 1.0] {
        for dx in [-1.0, 0.0, 1.0] {
            let (cx, cy) = (fx + dx, fy + dy);
            let h = perm[(perm[lattice(cx)] as usize + lattice(cy)) & 255] as usize;
            let px = cx + 0.5 + jitter * (f64::from(perm[h]) / 255.0 - 0.5);
            let py = cy + 0.5 + jitter * (f64::from(perm[(h + 85) & 255]) / 255.0 - 0.5);
            let d = (px - x) * (px - x) + (py - y) * (py - y);
            if d < d1 {
                d2 = d1;
                d1 = d;
                cell = f64::from(perm[(h + 170) & 255]) / 255.0;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    match output {
        CellsOutput::Distance => d1.sqrt(),
        CellsOutput::Edge => d2.sqrt() - d1.sqrt(),
        CellsOutput::Cell => cell,
    }
}

/// Works a texture out at screen points.
pub(crate) enum Sampler<'a> {
    Source {
        fields: &'a TextureFields,
        time: f64,
        origin: Pt,
        perm: Box<[u8; 256]>,
    },
    Mix {
        op: MixOp,
        amount: f64,
        a: Box<Sampler<'a>>,
        b: Box<Sampler<'a>>,
    },
    Adjust {
        low: f64,
        high: f64,
        invert: bool,
        input: Box<Sampler<'a>>,
    },
}

impl<'a> Sampler<'a> {
    pub(crate) fn new(texture: &'a Texture) -> Self {
        match texture {
            Texture::Source {
                fields,
                seed,
                time,
                origin,
            } => Self::Source {
                fields,
                time: *time,
                origin: *origin,
                perm: Box::new(if fields.seeded() {
                    permutation(*seed)
                } else {
                    [0; 256]
                }),
            },
            Texture::Mix { op, amount, a, b } => Self::Mix {
                op: *op,
                amount: *amount,
                a: Box::new(Self::new(a)),
                b: Box::new(Self::new(b)),
            },
            Texture::Adjust {
                low,
                high,
                invert,
                input,
            } => Self::Adjust {
                low: *low,
                high: *high,
                invert: *invert,
                input: Box::new(Self::new(input)),
            },
        }
    }

    pub(crate) fn at(&self, x: f64, y: f64) -> f64 {
        match self {
            Self::Source {
                fields,
                time,
                origin,
                perm,
            } => clamp01(source_at(fields, perm, *time, x - origin.x, y - origin.y)),
            Self::Mix { op, amount, a, b } => {
                let (a, b) = (a.at(x, y), b.at(x, y));
                clamp01(match op {
                    MixOp::Mix => lerp(*amount, a, b),
                    MixOp::Add => a + b,
                    MixOp::Multiply => a * b,
                    MixOp::Minimum => {
                        if a < b {
                            a
                        } else {
                            b
                        }
                    }
                    MixOp::Maximum => {
                        if a > b {
                            a
                        } else {
                            b
                        }
                    }
                })
            }
            Self::Adjust {
                low,
                high,
                invert,
                input,
            } => {
                let v = input.at(x, y);
                let v = clamp01(if high == low {
                    bit(v >= *low)
                } else {
                    (v - low) / (high - low)
                });
                if *invert { 1.0 - v } else { v }
            }
        }
    }
}

fn source_at(fields: &TextureFields, perm: &[u8; 256], time: f64, qx: f64, qy: f64) -> f64 {
    match fields {
        TextureFields::Noise {
            kind,
            size,
            octaves,
            roughness,
            detail,
            period,
            ..
        } => {
            let z = if *period > 0.0 { time / *period } else { 0.0 };
            fbm(
                perm,
                *kind,
                (qx / *size, qy / *size, z),
                *octaves,
                *roughness,
                *detail,
            )
        }
        TextureFields::Pattern {
            shape,
            size,
            ratio,
            cos,
            sin,
            from,
            to,
            ..
        } => pattern_at(*shape, *size, *ratio, *cos, *sin, *from, *to, qx, qy),
        TextureFields::Cells {
            size,
            jitter,
            output,
            ..
        } => cells_at(perm, *jitter, *output, qx / *size, qy / *size),
        TextureFields::Image {
            image,
            scale,
            channel,
            repeat,
            ..
        } => image_at(image, *scale, *channel, *repeat, qx, qy),
    }
}

fn image_pixel(image: &DecodedImage, x: u32, y: u32, channel: ImageChannel) -> f64 {
    let idx = (y as usize * image.width as usize + x as usize) * 4;
    let r = f64::from(image.rgba[idx]) / 255.0;
    let g = f64::from(image.rgba[idx + 1]) / 255.0;
    let b = f64::from(image.rgba[idx + 2]) / 255.0;
    let a = f64::from(image.rgba[idx + 3]) / 255.0;
    match channel {
        ImageChannel::Luma => (0.2126 * r + 0.7152 * g + 0.0722 * b) * a,
        ImageChannel::Alpha => a,
        ImageChannel::Red => r * a,
        ImageChannel::Green => g * a,
        ImageChannel::Blue => b * a,
    }
}

fn image_at(
    image: &DecodedImage,
    scale: f64,
    channel: ImageChannel,
    repeat: ImageRepeat,
    qx: f64,
    qy: f64,
) -> f64 {
    if image.width == 0 || image.height == 0 || scale <= 0.0 {
        return 0.0;
    }
    let s = scale / 100.0;
    let w = f64::from(image.width);
    let h = f64::from(image.height);
    let ix = qx / s;
    let iy = qy / s;
    match repeat {
        ImageRepeat::None => {
            if ix < 0.0 || ix >= w || iy < 0.0 || iy >= h {
                return 0.0;
            }
            let fx = (ix - 0.5).clamp(0.0, w - 1.0);
            let fy = (iy - 0.5).clamp(0.0, h - 1.0);
            let x0 = fx.floor() as u32;
            let y0 = fy.floor() as u32;
            let x1 = (x0 + 1).min(image.width - 1);
            let y1 = (y0 + 1).min(image.height - 1);
            let tx = fx - f64::from(x0);
            let ty = fy - f64::from(y0);
            let top = lerp(
                tx,
                image_pixel(image, x0, y0, channel),
                image_pixel(image, x1, y0, channel),
            );
            let bot = lerp(
                tx,
                image_pixel(image, x0, y1, channel),
                image_pixel(image, x1, y1, channel),
            );
            lerp(ty, top, bot)
        }
        ImageRepeat::Tile => {
            let fx = (ix - 0.5).rem_euclid(w);
            let fy = (iy - 0.5).rem_euclid(h);
            let x0 = (fx.floor() as u32) % image.width;
            let y0 = (fy.floor() as u32) % image.height;
            let x1 = (x0 + 1) % image.width;
            let y1 = (y0 + 1) % image.height;
            let tx = fx - fx.floor();
            let ty = fy - fy.floor();
            let top = lerp(
                tx,
                image_pixel(image, x0, y0, channel),
                image_pixel(image, x1, y0, channel),
            );
            let bot = lerp(
                tx,
                image_pixel(image, x0, y1, channel),
                image_pixel(image, x1, y1, channel),
            );
            lerp(ty, top, bot)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pattern_at(
    shape: PatternShape,
    size: f64,
    ratio: f64,
    cos: f64,
    sin: f64,
    from: Pt,
    to: Pt,
    qx: f64,
    qy: f64,
) -> f64 {
    match shape {
        PatternShape::Stripes => bit(frac((qx * cos - qy * sin) / size) < ratio),
        PatternShape::Checkers => {
            let u = frac((qx * cos - qy * sin) / size) < ratio;
            let w = frac((qx * sin + qy * cos) / size) < ratio;
            bit(u != w)
        }
        PatternShape::Rings => {
            let (dx, dy) = (qx - from.x, qy - from.y);
            bit(frac((dx * dx + dy * dy).sqrt() / size) < ratio)
        }
        PatternShape::Linear => {
            let (ex, ey) = (to.x - from.x, to.y - from.y);
            let len2 = ex * ex + ey * ey;
            if len2 > 0.0 {
                ((qx - from.x) * ex + (qy - from.y) * ey) / len2
            } else {
                0.0
            }
        }
        PatternShape::Radial => {
            let (ex, ey) = (to.x - from.x, to.y - from.y);
            let len = (ex * ex + ey * ey).sqrt();
            let (dx, dy) = (qx - from.x, qy - from.y);
            if len > 0.0 {
                (dx * dx + dy * dy).sqrt() / len
            } else {
                0.0
            }
        }
    }
}

fn threshold(level: usize, levels: usize) -> f64 {
    (level - 1) as f64 / levels as f64
}

pub(crate) fn level_of(v: f64, levels: usize) -> usize {
    ((v * levels as f64).floor() as usize + 1).min(levels)
}

/// Samples a texture over `region`, or over the left of a very wide one.
pub(crate) fn look(texture: &Texture, region: Rect, shade: impl Fn(f64) -> [u8; 3]) -> TextureLook {
    if region.is_empty() {
        return TextureLook::default();
    }
    let step = (region.bottom - region.top) / LOOK_HEIGHT as f64;
    let width = ((region.right - region.left) / step).ceil() as usize;
    let width = width.clamp(1, MAX_LOOK_WIDTH);
    let sampler = Sampler::new(texture);
    let middle = |start: f64, at: usize| start + (at as f64 + 0.5) * step;
    let rgb = (0..LOOK_HEIGHT * width)
        .map(|at| {
            let (row, column) = (at / width, at % width);
            shade(sampler.at(middle(region.left, column), middle(region.top, row)))
        })
        .collect();
    TextureLook {
        width,
        height: LOOK_HEIGHT,
        rgb,
        drawing_bytes: None,
    }
}

/// Traces a texture over `region` into one drawing per level; `None` for a level with no area.
pub(crate) fn trace_levels(
    texture: &Texture,
    region: Rect,
    o: &TraceOptions,
) -> Result<Vec<Option<String>>, TraceRefusal> {
    if region.is_empty() || o.levels == 0 {
        return Ok(vec![None; o.levels]);
    }
    let loops = if o.blocky {
        let n = o.levels;
        blocky_loops(&Sampler::new(texture), region, o.cell, n, |k, v| {
            let q = level_of(v, n);
            if o.banded { q == k } else { q >= k }
        })?
    } else if let Some(pieces) = exact_loops(texture, region, &level_covers(o.levels, o.banded))? {
        pieces
    } else {
        smooth_levels(&Sampler::new(texture), region, o)?
    };
    Ok(loops.iter().map(|l| drawing_of(l, o.scale)).collect())
}

/// Traces where a texture is at or above `thr` over `region` into one drawing; `None` when that has no area.
pub(crate) fn trace_above(
    texture: &Texture,
    region: Rect,
    thr: f64,
    o: &TraceOptions,
) -> Result<Option<String>, TraceRefusal> {
    if region.is_empty() {
        return Ok(None);
    }
    let mut loops = if o.blocky {
        blocky_loops(&Sampler::new(texture), region, o.cell, 1, |_, v| v >= thr)?
    } else if let Some(pieces) = exact_loops(texture, region, &[(thr, None)])? {
        pieces
    } else {
        let grid = sample_grid(&Sampler::new(texture), region, o.cell)?;
        vec![
            trace_threshold(&grid, thr)
                .iter()
                .map(|l| simplify_closed(l, o.tolerance))
                .collect(),
        ]
    };
    Ok(drawing_of(&loops.swap_remove(0), o.scale))
}

fn grid_edges(lo: f64, hi: f64, cell: f64) -> Vec<f64> {
    let n = ((hi - lo) / cell).ceil().max(1.0) as usize;
    let mut out: Vec<f64> = (0..n).map(|i| lo + i as f64 * cell).collect();
    out.push(hi);
    out
}

fn grid(region: Rect, cell: f64) -> Result<(Vec<f64>, Vec<f64>), TraceRefusal> {
    let columns = ((region.right - region.left) / cell).ceil() + 3.0;
    let rows = ((region.bottom - region.top) / cell).ceil() + 3.0;
    let fits = columns * rows <= MAX_SAMPLES as f64;
    if !fits {
        return Err(TraceRefusal::TooManySamples);
    }
    Ok((
        grid_edges(region.left, region.right, cell),
        grid_edges(region.top, region.bottom, cell),
    ))
}

fn rect_loop(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Pt> {
    vec![
        Pt { x: x0, y: y0 },
        Pt { x: x0, y: y1 },
        Pt { x: x1, y: y1 },
        Pt { x: x1, y: y0 },
    ]
}

fn blocky_loops(
    sampler: &Sampler<'_>,
    region: Rect,
    cell: f64,
    sets: usize,
    wanted: impl Fn(usize, f64) -> bool,
) -> Result<Vec<Vec<Vec<Pt>>>, TraceRefusal> {
    let (xs, ys) = grid(region, cell)?;
    let mut out = vec![Vec::new(); sets];
    let mut row = vec![0.0; xs.len() - 1];
    for j in 0..ys.len() - 1 {
        let (y0, y1) = (ys[j], ys[j + 1]);
        let cy = (y0 + y1) / 2.0;
        for (i, v) in row.iter_mut().enumerate() {
            *v = sampler.at((xs[i] + xs[i + 1]) / 2.0, cy);
        }
        for (k, set) in out.iter_mut().enumerate() {
            let wanted = |v: f64| wanted(k + 1, v);
            let mut i = 0;
            while i < row.len() {
                if !wanted(row[i]) {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < row.len() && wanted(row[i]) {
                    i += 1;
                }
                set.push(rect_loop(xs[start], y0, xs[i], y1));
            }
        }
    }
    Ok(out)
}

struct Grid {
    xs: Vec<f64>,
    ys: Vec<f64>,
    values: Vec<f64>,
}

impl Grid {
    fn columns(&self) -> usize {
        self.xs.len() + 2
    }

    fn rows(&self) -> usize {
        self.ys.len() + 2
    }

    fn sample(&self, i: usize, j: usize) -> Option<(Pt, f64)> {
        if i == 0 || j == 0 || i > self.xs.len() || j > self.ys.len() {
            return None;
        }
        let p = Pt {
            x: self.xs[i - 1],
            y: self.ys[j - 1],
        };
        Some((p, self.values[(j - 1) * self.xs.len() + (i - 1)]))
    }

    fn inside(&self, i: usize, j: usize, thr: f64) -> bool {
        self.sample(i, j).is_some_and(|(_, v)| v >= thr)
    }

    fn edge_corners(&self, edge: usize) -> ((usize, usize), (usize, usize)) {
        let w = self.columns();
        let at = edge / 2;
        let (i, j) = (at % w, at / w);
        if edge.is_multiple_of(2) {
            ((i, j), (i + 1, j))
        } else {
            ((i, j), (i, j + 1))
        }
    }

    fn crossing(&self, edge: usize, thr: f64) -> Pt {
        let (a, b) = self.edge_corners(edge);
        let (inner, outer) = if self.inside(a.0, a.1, thr) {
            (a, b)
        } else {
            (b, a)
        };
        let (pin, vin) = self.sample(inner.0, inner.1).unwrap_or_default();
        let Some((pout, vout)) = self.sample(outer.0, outer.1) else {
            return pin;
        };
        let t = (thr - vin) / (vout - vin);
        Pt {
            x: pin.x + t * (pout.x - pin.x),
            y: pin.y + t * (pout.y - pin.y),
        }
    }
}

fn sample_grid(sampler: &Sampler<'_>, region: Rect, cell: f64) -> Result<Grid, TraceRefusal> {
    let (xs, ys) = grid(region, cell)?;
    let mut values = Vec::with_capacity(xs.len() * ys.len());
    for &y in &ys {
        for &x in &xs {
            values.push(sampler.at(x, y));
        }
    }
    Ok(Grid { xs, ys, values })
}

fn smooth_levels(
    sampler: &Sampler<'_>,
    region: Rect,
    o: &TraceOptions,
) -> Result<Vec<Vec<Vec<Pt>>>, TraceRefusal> {
    let grid = sample_grid(sampler, region, o.cell)?;
    let stacked: Vec<Vec<Vec<Pt>>> = (1..=o.levels)
        .map(|k| {
            trace_threshold(&grid, threshold(k, o.levels))
                .iter()
                .map(|l| simplify_closed(l, o.tolerance))
                .collect()
        })
        .collect();
    if !o.banded {
        return Ok(stacked);
    }
    Ok((0..o.levels)
        .map(|k| {
            let mut loops = stacked[k].clone();
            if let Some(above) = stacked.get(k + 1) {
                loops.extend(above.iter().map(|l| l.iter().rev().copied().collect()));
            }
            loops
        })
        .collect())
}

fn trace_threshold(grid: &Grid, thr: f64) -> Vec<Vec<Pt>> {
    const NONE: usize = usize::MAX;
    let (w, h) = (grid.columns(), grid.rows());
    let horizontal = |i: usize, j: usize| 2 * (j * w + i);
    let vertical = |i: usize, j: usize| 2 * (j * w + i) + 1;
    let mut next = vec![NONE; 2 * w * h];
    for j in 0..h - 1 {
        for i in 0..w - 1 {
            let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let inside = corners.map(|(ci, cj)| grid.inside(ci, cj, thr));
            let edges = [
                horizontal(i, j),
                vertical(i + 1, j),
                horizontal(i, j + 1),
                vertical(i, j),
            ];
            let mut enters = [0usize; 2];
            let mut exits = [0usize; 2];
            let (mut ne, mut nx) = (0, 0);
            for k in 0..4 {
                let (a, b) = (inside[k], inside[(k + 1) % 4]);
                if !a && b {
                    enters[ne] = k;
                    ne += 1;
                } else if a && !b {
                    exits[nx] = k;
                    nx += 1;
                }
            }
            match ne {
                1 => next[edges[enters[0]]] = edges[exits[0]],
                2 => {
                    let mean = corners
                        .iter()
                        .map(|&(ci, cj)| grid.sample(ci, cj).map_or(0.0, |(_, v)| v))
                        .sum::<f64>()
                        / 4.0;
                    let step = if mean >= thr { 3 } else { 1 };
                    for &k in &enters {
                        next[edges[k]] = edges[(k + step) % 4];
                    }
                }
                _ => {}
            }
        }
    }
    let mut loops = Vec::new();
    for start in 0..next.len() {
        if next[start] == NONE {
            continue;
        }
        let mut pts = Vec::new();
        let mut at = start;
        while next[at] != NONE {
            pts.push(grid.crossing(at, thr));
            let to = next[at];
            next[at] = NONE;
            at = to;
        }
        loops.push(pts);
    }
    loops
}

fn simplify_closed(pts: &[Pt], tolerance: f64) -> Vec<Pt> {
    let n = pts.len();
    if n < 4 || tolerance <= 0.0 {
        return pts.to_vec();
    }
    let d2 = |a: Pt, b: Pt| (a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y);
    let mut far = 0;
    for i in 1..n {
        if d2(pts[0], pts[i]) > d2(pts[0], pts[far]) {
            far = i;
        }
    }
    if far == 0 {
        return vec![pts[0]];
    }
    let tol2 = tolerance * tolerance;
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[far] = true;
    let mut spans = vec![(0, far), (far, n)];
    while let Some((a, b)) = spans.pop() {
        if b - a < 2 {
            continue;
        }
        let (pa, pb) = (pts[a], pts[b % n]);
        let (ex, ey) = (pb.x - pa.x, pb.y - pa.y);
        let len2 = ex * ex + ey * ey;
        let mut worst = a;
        let mut worst_score = 0.0;
        for (i, &p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let score = if len2 > 0.0 {
                let cross = ex * (p.y - pa.y) - ey * (p.x - pa.x);
                cross * cross / len2
            } else {
                d2(p, pa)
            };
            if score > worst_score {
                worst_score = score;
                worst = i;
            }
        }
        if worst_score > tol2 {
            keep[worst] = true;
            spans.push((worst, b));
            spans.push((a, worst));
        }
    }
    pts.iter()
        .zip(keep)
        .filter_map(|(&p, k)| k.then_some(p))
        .collect()
}

fn signed_area2(pts: &[Pt]) -> f64 {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            b.x * a.y - a.x * b.y
        })
        .sum()
}

fn as_outer(mut pts: Vec<Pt>) -> Vec<Pt> {
    if signed_area2(&pts) < 0.0 {
        pts.reverse();
    }
    pts
}

fn as_hole(pts: Vec<Pt>) -> Vec<Pt> {
    let mut pts = as_outer(pts);
    pts.reverse();
    pts
}

type Keeps = fn(Pt, Rect) -> bool;
type Cut = fn(Pt, Pt, Rect) -> Pt;

fn clip_convex(poly: &[Pt], r: Rect) -> Vec<Pt> {
    let mut pts = poly.to_vec();
    let edges: [(Keeps, Cut); 4] = [
        (
            |p, r| p.x >= r.left,
            |a, b, r| {
                let t = (r.left - a.x) / (b.x - a.x);
                Pt {
                    x: r.left,
                    y: a.y + t * (b.y - a.y),
                }
            },
        ),
        (
            |p, r| p.x <= r.right,
            |a, b, r| {
                let t = (r.right - a.x) / (b.x - a.x);
                Pt {
                    x: r.right,
                    y: a.y + t * (b.y - a.y),
                }
            },
        ),
        (
            |p, r| p.y >= r.top,
            |a, b, r| {
                let t = (r.top - a.y) / (b.y - a.y);
                Pt {
                    x: a.x + t * (b.x - a.x),
                    y: r.top,
                }
            },
        ),
        (
            |p, r| p.y <= r.bottom,
            |a, b, r| {
                let t = (r.bottom - a.y) / (b.y - a.y);
                Pt {
                    x: a.x + t * (b.x - a.x),
                    y: r.bottom,
                }
            },
        ),
    ];
    for (keeps, cut) in edges {
        if pts.is_empty() {
            break;
        }
        let mut out = Vec::with_capacity(pts.len() + 2);
        for k in 0..pts.len() {
            let a = pts[(k + pts.len() - 1) % pts.len()];
            let b = pts[k];
            match (keeps(a, r), keeps(b, r)) {
                (true, true) => out.push(b),
                (true, false) => out.push(cut(a, b, r)),
                (false, true) => {
                    out.push(cut(a, b, r));
                    out.push(b);
                }
                (false, false) => {}
            }
        }
        pts = out;
    }
    pts
}

#[derive(Default)]
struct Pieces {
    loops: Vec<Vec<Pt>>,
    count: usize,
}

impl Pieces {
    fn add(&mut self, outer: &[Pt], hole: Option<&[Pt]>, r: Rect) -> Result<(), TraceRefusal> {
        self.count += 1;
        if self.count > MAX_PIECES {
            return Err(TraceRefusal::TooManyPieces);
        }
        let o = clip_convex(outer, r);
        if o.len() < 3 {
            return Ok(());
        }
        self.loops.push(as_outer(o));
        if let Some(h) = hole {
            let h = clip_convex(h, r);
            if h.len() >= 3 {
                self.loops.push(as_hole(h));
            }
        }
        Ok(())
    }
}

pub(crate) fn polygon_turns() -> impl Iterator<Item = (f64, f64)> {
    (0..POLYGON_SIDES).map(|i| {
        let a = 2.0 * PI * i as f64 / POLYGON_SIDES as f64;
        (millionths(a.exact_cos()), millionths(a.exact_sin()))
    })
}

fn polygon(centre: Pt, radius: f64) -> Vec<Pt> {
    polygon_turns()
        .map(|(cos, sin)| Pt {
            x: centre.x + radius * cos,
            y: centre.y + radius * sin,
        })
        .collect()
}

type Cover = (f64, Option<f64>);

fn level_covers(levels: usize, banded: bool) -> Vec<Cover> {
    (1..=levels)
        .map(|k| {
            let hi = (banded && k < levels).then(|| threshold(k + 1, levels));
            (threshold(k, levels), hi)
        })
        .collect()
}

fn covers_value(&(lo, hi): &Cover, v: f64) -> bool {
    lo <= v && hi.is_none_or(|h| v < h)
}

fn exact_loops(
    texture: &Texture,
    region: Rect,
    covers: &[Cover],
) -> Result<Option<Vec<Vec<Vec<Pt>>>>, TraceRefusal> {
    let Texture::Source {
        fields:
            TextureFields::Pattern {
                shape,
                size,
                ratio,
                cos,
                sin,
                from,
                to,
                ..
            },
        origin: o,
        ..
    } = texture
    else {
        return Ok(None);
    };
    let (shape, size, ratio, cos, sin, from, to, o) =
        (*shape, *size, *ratio, *cos, *sin, *from, *to, *o);
    if shape == PatternShape::Linear {
        return Ok(None);
    }
    let at = |q: Pt| Pt {
        x: o.x + q.x,
        y: o.y + q.y,
    };
    let mut out = Vec::with_capacity(covers.len());
    for cover in covers {
        let mut pieces = Pieces::default();
        let (lo, hi) = *cover;
        let whole = region.corners();
        if shape == PatternShape::Radial {
            let (ex, ey) = (to.x - from.x, to.y - from.y);
            let len = (ex * ex + ey * ey).sqrt();
            let centre = at(from);
            let hole = (lo > 0.0).then(|| polygon(centre, lo * len));
            if len <= 0.0 {
                if covers_value(cover, 0.0) {
                    pieces.add(&whole, None, region)?;
                }
            } else if lo <= 1.0 {
                let outer = hi.map_or_else(|| whole.to_vec(), |hi| polygon(centre, hi * len));
                pieces.add(&outer, hole.as_deref(), region)?;
            }
        } else {
            let (zeros, ones) = (covers_value(cover, 0.0), covers_value(cover, 1.0));
            if zeros && ones {
                pieces.add(&whole, None, region)?;
            } else if zeros || ones {
                binary_pieces(
                    shape,
                    size,
                    ratio,
                    cos,
                    sin,
                    from,
                    o,
                    region,
                    ones,
                    &mut pieces,
                )?;
            }
        }
        out.push(pieces.loops);
    }
    Ok(Some(out))
}

fn span_of(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

#[allow(clippy::too_many_arguments)]
fn binary_pieces(
    shape: PatternShape,
    size: f64,
    ratio: f64,
    cos: f64,
    sin: f64,
    from: Pt,
    origin: Pt,
    region: Rect,
    ones: bool,
    pieces: &mut Pieces,
) -> Result<(), TraceRefusal> {
    let corners = region.corners().map(|c| Pt {
        x: c.x - origin.x,
        y: c.y - origin.y,
    });
    let to_screen = |u: f64, w: f64| Pt {
        x: origin.x + u * size * cos + w * size * sin,
        y: origin.y - u * size * sin + w * size * cos,
    };
    let (umin, umax) = span_of(corners.iter().map(|q| (q.x * cos - q.y * sin) / size));
    let (wmin, wmax) = span_of(corners.iter().map(|q| (q.x * sin + q.y * cos) / size));
    let band = |lo: f64, hi: f64| {
        if ones {
            (lo, lo + ratio)
        } else {
            (lo + ratio, hi)
        }
    };
    match shape {
        PatternShape::Stripes => {
            let (w0, w1) = (wmin.floor() - 1.0, wmax.ceil() + 1.0);
            for m in umin.floor() as i64..=umax.floor() as i64 {
                let (u0, u1) = band(m as f64, m as f64 + 1.0);
                let quad = [
                    to_screen(u0, w0),
                    to_screen(u0, w1),
                    to_screen(u1, w1),
                    to_screen(u1, w0),
                ];
                pieces.add(&quad, None, region)?;
            }
        }
        PatternShape::Checkers => {
            for m in umin.floor() as i64..=umax.floor() as i64 {
                for n in wmin.floor() as i64..=wmax.floor() as i64 {
                    let (m, n) = (m as f64, n as f64);
                    let cells = if ones {
                        [
                            (m + ratio, m + 1.0, n, n + ratio),
                            (m, m + ratio, n + ratio, n + 1.0),
                        ]
                    } else {
                        [
                            (m, m + ratio, n, n + ratio),
                            (m + ratio, m + 1.0, n + ratio, n + 1.0),
                        ]
                    };
                    for (u0, u1, v0, v1) in cells {
                        let quad = [
                            to_screen(u0, v0),
                            to_screen(u0, v1),
                            to_screen(u1, v1),
                            to_screen(u1, v0),
                        ];
                        pieces.add(&quad, None, region)?;
                    }
                }
            }
        }
        PatternShape::Rings => {
            let centre = Pt {
                x: origin.x + from.x,
                y: origin.y + from.y,
            };
            let rmax = region
                .corners()
                .iter()
                .map(|c| {
                    ((c.x - centre.x) * (c.x - centre.x) + (c.y - centre.y) * (c.y - centre.y))
                        .sqrt()
                })
                .fold(0.0, f64::max)
                / size;
            for m in 0..=rmax.floor() as i64 {
                let (r0, r1) = band(m as f64, m as f64 + 1.0);
                if r1 <= r0 {
                    continue;
                }
                let hole = (r0 > 0.0).then(|| polygon(centre, r0 * size));
                pieces.add(&polygon(centre, r1 * size), hole.as_deref(), region)?;
            }
        }
        PatternShape::Linear | PatternShape::Radial => {}
    }
    Ok(())
}

fn drawing_of(loops: &[Vec<Pt>], scale: i32) -> Option<String> {
    let mult = 2.0_f64.powi(scale - 1);
    let mut out = String::new();
    let mut area: i128 = 0;
    for l in loops {
        let mut pts: Vec<(i64, i64)> = Vec::with_capacity(l.len());
        for p in l {
            let q = (
                (p.x * mult + 0.5).floor() as i64,
                (p.y * mult + 0.5).floor() as i64,
            );
            if pts.last() != Some(&q) {
                pts.push(q);
            }
        }
        while pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() < 3 {
            continue;
        }
        let n = pts.len();
        let twice: i128 = (0..n)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                i128::from(b.0) * i128::from(a.1) - i128::from(a.0) * i128::from(b.1)
            })
            .sum();
        if twice == 0 {
            continue;
        }
        area += twice;
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("m {} {} l", pts[0].0, pts[0].1));
        for p in &pts[1..] {
            out.push_str(&format!(" {} {}", p.0, p.1));
        }
    }
    (area > 0).then_some(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageTraceChannel {
    Luma,
    Alpha,
    Red,
    Green,
    Blue,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImageTraceMode {
    Threshold(f64),
    Levels { levels: usize, banded: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageTraceConfig {
    pub channel: ImageTraceChannel,
    pub mode: ImageTraceMode,
    pub scale_percent: f64,
    pub cell: f64,
    pub tolerance: f64,
    pub blocky: bool,
    pub invert: bool,
    pub drawing_scale: i32,
}

impl Default for ImageTraceConfig {
    fn default() -> Self {
        Self {
            channel: ImageTraceChannel::Luma,
            mode: ImageTraceMode::Threshold(0.5),
            scale_percent: 100.0,
            cell: 4.0,
            tolerance: 1.5,
            blocky: false,
            invert: false,
            drawing_scale: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageTraceError {
    TooManySamples,
    TooManyPieces,
    LineTooLarge { bytes: usize, limit: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageTraceLayer {
    pub level: usize,
    pub threshold: f64,
    pub drawing: String,
    pub drawing_bytes: usize,
    pub contours: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageTraceOutput {
    pub width: u32,
    pub height: u32,
    pub scaled_width: f64,
    pub scaled_height: f64,
    pub sha256: String,
    pub drawing_scale: i32,
    pub layers: Vec<ImageTraceLayer>,
}

/// Traces a decoded raster image using the `#1626` `textures.image` sampler and contour tracer.
pub fn trace_decoded_image(
    image: Arc<DecodedImage>,
    config: &ImageTraceConfig,
) -> Result<ImageTraceOutput, ImageTraceError> {
    let channel = match config.channel {
        ImageTraceChannel::Luma => ImageChannel::Luma,
        ImageTraceChannel::Alpha => ImageChannel::Alpha,
        ImageTraceChannel::Red => ImageChannel::Red,
        ImageTraceChannel::Green => ImageChannel::Green,
        ImageTraceChannel::Blue => ImageChannel::Blue,
    };
    let scale_percent = config.scale_percent.clamp(1.0, 1000.0);
    let scale_factor = scale_percent / 100.0;
    let scaled_width = f64::from(image.width) * scale_factor;
    let scaled_height = f64::from(image.height) * scale_factor;
    let width = image.width;
    let height = image.height;
    let sha256 = image.sha256.clone();

    let source = Texture::Source {
        fields: TextureFields::Image {
            image,
            scale: scale_percent,
            channel,
            repeat: ImageRepeat::None,
            unit_space: false,
        },
        seed: 0,
        time: 0.0,
        origin: Pt::default(),
    };
    let texture = if config.invert {
        Texture::Adjust {
            low: 0.0,
            high: 1.0,
            invert: true,
            input: Box::new(source),
        }
    } else {
        source
    };

    let region = Rect {
        left: 0.0,
        top: 0.0,
        right: scaled_width,
        bottom: scaled_height,
    };
    let drawing_scale = config.drawing_scale.clamp(1, 4);
    let cell = config.cell.clamp(0.5, 64.0);
    let tolerance = config.tolerance.clamp(0.0, 32.0);
    let map_refusal = |refusal| match refusal {
        TraceRefusal::TooManySamples => ImageTraceError::TooManySamples,
        TraceRefusal::TooManyPieces => ImageTraceError::TooManyPieces,
    };

    let mut layers = Vec::new();
    match config.mode {
        ImageTraceMode::Threshold(thr) => {
            let thr = thr.clamp(0.0, 1.0);
            let options = TraceOptions {
                levels: 1,
                cell,
                tolerance,
                blocky: config.blocky,
                banded: false,
                scale: drawing_scale,
            };
            if let Some(drawing) =
                trace_above(&texture, region, thr, &options).map_err(map_refusal)?
            {
                let drawing_bytes = drawing.len();
                if drawing_bytes > MAX_GENERATED_LINE_BYTES {
                    return Err(ImageTraceError::LineTooLarge {
                        bytes: drawing_bytes,
                        limit: MAX_GENERATED_LINE_BYTES,
                    });
                }
                let contours = drawing.bytes().filter(|&b| b == b'm').count();
                layers.push(ImageTraceLayer {
                    level: 1,
                    threshold: thr,
                    drawing,
                    drawing_bytes,
                    contours,
                });
            }
        }
        ImageTraceMode::Levels { levels, banded } => {
            let count = levels.clamp(1, 16);
            let options = TraceOptions {
                levels: count,
                cell,
                tolerance,
                blocky: config.blocky,
                banded,
                scale: drawing_scale,
            };
            let traced = trace_levels(&texture, region, &options).map_err(map_refusal)?;
            for (idx, maybe_drawing) in traced.into_iter().enumerate() {
                let Some(drawing) = maybe_drawing else {
                    continue;
                };
                let drawing_bytes = drawing.len();
                if drawing_bytes > MAX_GENERATED_LINE_BYTES {
                    return Err(ImageTraceError::LineTooLarge {
                        bytes: drawing_bytes,
                        limit: MAX_GENERATED_LINE_BYTES,
                    });
                }
                let contours = drawing.bytes().filter(|&b| b == b'm').count();
                layers.push(ImageTraceLayer {
                    level: idx + 1,
                    threshold: threshold(idx + 1, count),
                    drawing,
                    drawing_bytes,
                    contours,
                });
            }
        }
    }

    Ok(ImageTraceOutput {
        width,
        height,
        scaled_width,
        scaled_height,
        sha256,
        drawing_scale,
        layers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: u64) -> Texture {
        Texture::Source {
            fields: TextureFields::Noise {
                kind: NoiseKind::Gradient,
                size: 40.0,
                octaves: 3,
                roughness: 0.5,
                detail: 2.0,
                period: 1000.0,
                unit_space: false,
            },
            seed,
            time: 0.0,
            origin: Pt::default(),
        }
    }

    fn pattern(shape: PatternShape) -> Texture {
        Texture::Source {
            fields: TextureFields::Pattern {
                shape,
                size: 20.0,
                ratio: 0.5,
                cos: 1.0,
                sin: 0.0,
                from: Pt { x: 50.0, y: 50.0 },
                to: Pt { x: 100.0, y: 50.0 },
                unit_space: false,
            },
            seed: 0,
            time: 0.0,
            origin: Pt::default(),
        }
    }

    fn opts(blocky: bool, banded: bool) -> TraceOptions {
        TraceOptions {
            levels: 4,
            cell: 4.0,
            tolerance: 1.0,
            blocky,
            banded,
            scale: 1,
        }
    }

    const BOX: Rect = Rect {
        left: 0.0,
        top: 0.0,
        right: 100.0,
        bottom: 100.0,
    };

    fn areas(d: &Option<String>) -> i128 {
        let Some(d) = d else { return 0 };
        let mut total = 0;
        for chunk in d.split('m').filter(|c| !c.trim().is_empty()) {
            let nums: Vec<i128> = chunk
                .split_whitespace()
                .filter(|t| *t != "l")
                .map(|t| t.parse().unwrap())
                .collect();
            let pts: Vec<(i128, i128)> = nums.chunks(2).map(|c| (c[0], c[1])).collect();
            let n = pts.len();
            total += (0..n)
                .map(|i| pts[(i + 1) % n].0 * pts[i].1 - pts[i].0 * pts[(i + 1) % n].1)
                .sum::<i128>();
        }
        total / 2
    }

    #[test]
    fn noise_is_in_range_and_depends_only_on_the_seed() {
        let a = noise(7);
        let s = Sampler::new(&a);
        let other = noise(8);
        let t = Sampler::new(&other);
        let mut differs = false;
        for i in 0..200 {
            let (x, y) = (f64::from(i) * 3.7 - 300.0, f64::from(i) * 1.3 + 11.0);
            let v = s.at(x, y);
            assert!((0.0..=1.0).contains(&v));
            assert_eq!(v.to_bits(), Sampler::new(&a).at(x, y).to_bits());
            differs |= v != t.at(x, y);
        }
        assert!(differs);
        let p = permutation(7);
        let mut sorted = p;
        sorted.sort_unstable();
        assert!(sorted.iter().enumerate().all(|(i, &v)| v as usize == i));
    }

    #[test]
    fn stacked_levels_nest_and_cover_the_region_at_level_one() {
        for blocky in [false, true] {
            let levels = trace_levels(&noise(3), BOX, &opts(blocky, false)).unwrap();
            assert_eq!(levels.len(), 4);
            assert_eq!(areas(&levels[0]), 100 * 100, "blocky {blocky}");
            for pair in levels.windows(2) {
                assert!(areas(&pair[1]) <= areas(&pair[0]));
            }
        }
    }

    #[test]
    fn banded_levels_partition_the_region() {
        for blocky in [false, true] {
            let levels = trace_levels(&noise(3), BOX, &opts(blocky, true)).unwrap();
            let total: i128 = levels.iter().map(areas).sum();
            assert!((total - 100 * 100).abs() <= 100, "blocky {blocky}: {total}");
        }
    }

    #[test]
    fn exact_patterns_cover_their_share_of_the_region() {
        let o = TraceOptions {
            levels: 2,
            ..opts(false, true)
        };
        let stripes = trace_levels(&pattern(PatternShape::Stripes), BOX, &o).unwrap();
        assert_eq!(areas(&stripes[0]), 5000);
        assert_eq!(areas(&stripes[1]), 5000);
        assert_eq!(stripes[1].as_deref().unwrap().matches('m').count(), 5);
        let checkers = trace_levels(&pattern(PatternShape::Checkers), BOX, &o).unwrap();
        assert_eq!(areas(&checkers[0]) + areas(&checkers[1]), 10000);
        assert_eq!(areas(&checkers[1]), 5000);
        let rings = trace_levels(&pattern(PatternShape::Rings), BOX, &o).unwrap();
        let total = areas(&rings[0]) + areas(&rings[1]);
        assert!((total - 10000).abs() <= 60, "{total}");
    }

    #[test]
    fn radial_levels_are_polygons_around_the_centre() {
        let levels =
            trace_levels(&pattern(PatternShape::Radial), BOX, &opts(false, false)).unwrap();
        assert_eq!(areas(&levels[0]), 10000);
        let disc = |r: f64| PI * r * r;
        for (k, level) in levels.iter().enumerate().skip(1) {
            let hole = disc(50.0 * k as f64 / 4.0);
            let expect = 10000.0 - hole;
            assert!((areas(level) as f64 - expect).abs() < hole * 0.01 + 40.0);
        }
    }

    #[test]
    fn a_level_with_no_area_gives_nothing() {
        let o = TraceOptions {
            levels: 4,
            ..opts(false, true)
        };
        let stripes = trace_levels(&pattern(PatternShape::Stripes), BOX, &o).unwrap();
        assert!(stripes[1].is_none() && stripes[2].is_none());
    }

    #[test]
    fn simplification_keeps_a_square_from_many_points() {
        let mut pts = Vec::new();
        for i in 0..10 {
            pts.push(Pt {
                x: 0.0,
                y: f64::from(i),
            });
        }
        for i in 0..10 {
            pts.push(Pt {
                x: f64::from(i),
                y: 10.0,
            });
        }
        for i in 0..10 {
            pts.push(Pt {
                x: 10.0,
                y: 10.0 - f64::from(i),
            });
        }
        for i in 0..10 {
            pts.push(Pt {
                x: 10.0 - f64::from(i),
                y: 0.0,
            });
        }
        assert_eq!(simplify_closed(&pts, 0.5).len(), 4);
    }

    fn cells(output: CellsOutput) -> Texture {
        Texture::Source {
            fields: TextureFields::Cells {
                size: 10.0,
                jitter: 0.0,
                output,
                unit_space: false,
            },
            seed: 5,
            time: 0.0,
            origin: Pt::default(),
        }
    }

    #[test]
    fn unjittered_cells_measure_from_each_cells_centre() {
        let at = |output, x, y| Sampler::new(&cells(output)).at(x, y);
        assert_eq!(at(CellsOutput::Distance, 5.0, 5.0), 0.0);
        assert_eq!(at(CellsOutput::Distance, 10.0, 5.0), 0.5);
        assert_eq!(at(CellsOutput::Edge, 10.0, 5.0), 0.0);
        assert_eq!(at(CellsOutput::Edge, 5.0, 5.0), 1.0);
        assert_eq!(
            at(CellsOutput::Cell, 1.0, 1.0),
            at(CellsOutput::Cell, 9.0, 9.0)
        );
        let jittered = Texture::Source {
            fields: TextureFields::Cells {
                size: 10.0,
                jitter: 1.0,
                output: CellsOutput::Edge,
                unit_space: false,
            },
            seed: 5,
            time: 0.0,
            origin: Pt::default(),
        };
        let s = Sampler::new(&jittered);
        for i in 0..400 {
            let v = s.at(f64::from(i) * 1.7 - 300.0, f64::from(i % 37) * 2.3);
            assert!((0.0..=1.0).contains(&v));
        }
    }

    #[test]
    fn mix_and_adjust_combine_values_point_by_point_and_clamp() {
        let linear = || {
            Box::new(Texture::Source {
                fields: TextureFields::Pattern {
                    shape: PatternShape::Linear,
                    size: 1.0,
                    ratio: 0.5,
                    cos: 1.0,
                    sin: 0.0,
                    from: Pt::default(),
                    to: Pt { x: 100.0, y: 0.0 },
                    unit_space: false,
                },
                seed: 0,
                time: 0.0,
                origin: Pt::default(),
            })
        };
        let adjust = |low, high, invert| Texture::Adjust {
            low,
            high,
            invert,
            input: linear(),
        };
        let mix = |op| Texture::Mix {
            op,
            amount: 0.25,
            a: linear(),
            b: Box::new(adjust(0.0, 1.0, true)),
        };
        let at30 = |t: &Texture| Sampler::new(t).at(30.0, 0.0);
        let cases = [
            (mix(MixOp::Mix), 0.4),
            (mix(MixOp::Add), 1.0),
            (mix(MixOp::Multiply), 0.21),
            (mix(MixOp::Minimum), 0.3),
            (mix(MixOp::Maximum), 0.7),
            (adjust(0.2, 0.4, false), 0.5),
            (adjust(0.2, 0.4, true), 0.5),
            (adjust(0.5, 0.9, false), 0.0),
            (adjust(0.3, 0.3, false), 1.0),
            (adjust(0.0, 0.2, false), 1.0),
        ];
        for (texture, want) in cases {
            assert!((at30(&texture) - want).abs() < 1e-12, "{texture:?}");
        }
    }

    #[test]
    fn tracing_at_a_levels_threshold_gives_that_stacked_level() {
        let o = opts(false, false);
        let mixed = Texture::Mix {
            op: MixOp::Maximum,
            amount: 0.5,
            a: Box::new(noise(3)),
            b: Box::new(pattern(PatternShape::Rings)),
        };
        let sources = [
            noise(3),
            pattern(PatternShape::Stripes),
            pattern(PatternShape::Radial),
            mixed,
        ];
        for texture in &sources {
            let levels = trace_levels(texture, BOX, &o).unwrap();
            for (k, level) in levels.iter().enumerate() {
                let thr = threshold(k + 1, o.levels);
                assert_eq!(&trace_above(texture, BOX, thr, &o).unwrap(), level);
            }
        }
        assert_eq!(
            trace_above(&pattern(PatternShape::Stripes), BOX, 1.5, &o).unwrap(),
            None
        );
    }

    #[test]
    fn huge_grids_are_refused() {
        let o = TraceOptions {
            cell: 0.01,
            ..opts(false, false)
        };
        assert_eq!(
            trace_levels(&noise(1), BOX, &o),
            Err(TraceRefusal::TooManySamples)
        );
    }
}
