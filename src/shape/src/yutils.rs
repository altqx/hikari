use hikari_cmath_sys::ExactMaths;
use std::f64::consts::PI;
use std::fmt::Write;

const FP_PRECISION: f64 = 1000.0;
const MITER_LIMIT: f64 = 200.0;
const MAX_CIRCUMFERENCE: f64 = 1.5;
const SUPERSAMPLING: f64 = 8.0;
const MAX_IMAGE_PIXELS: f64 = (1u64 << 28) as f64;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounding {
    pub bounds: Option<Bounds>,
}

pub type Matrix = [f64; 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineMode {
    Round,
    Bevel,
    Miter,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pixel {
    pub alpha: f64,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug)]
struct Unsupported;

type Result<T> = std::result::Result<T, Unsupported>;

fn is_lua_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

#[derive(Clone, Copy)]
struct Token {
    start: usize,
    end: usize,
}

fn next_token(bytes: &[u8], mut from: usize) -> Option<Token> {
    while from < bytes.len() && is_lua_space(bytes[from]) {
        from += 1;
    }
    if from >= bytes.len() {
        return None;
    }
    let start = from;
    while from < bytes.len() && !is_lua_space(bytes[from]) {
        from += 1;
    }
    Some(Token { start, end: from })
}

fn lua_number(token: &str) -> Result<Option<f64>> {
    let bytes = token.as_bytes();
    let neg = bytes.first() == Some(&b'-');
    let i = usize::from(neg);
    let mut digits = 0usize;
    let mut dots = 0usize;
    let mut plain = i < bytes.len();
    for &b in &bytes[i..] {
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'.' {
            dots += 1;
        } else {
            plain = false;
        }
    }
    if plain && digits > 0 && dots <= 1 {
        let mut value = token[i..].parse::<f64>().map_err(|_| Unsupported)?;
        if !value.is_finite() {
            return Err(Unsupported);
        }
        if neg {
            if value == 0.0 {
                return Err(Unsupported);
            }
            value = -value;
        }
        return Ok(Some(value));
    }
    if digits > 0 {
        return Err(Unsupported);
    }
    let word = token
        .strip_prefix('-')
        .or_else(|| token.strip_prefix('+'))
        .unwrap_or(token);
    if word.eq_ignore_ascii_case("inf")
        || word.eq_ignore_ascii_case("infinity")
        || word.eq_ignore_ascii_case("nan")
    {
        return Err(Unsupported);
    }
    Ok(None)
}

// Formats finite f64 matching LuaJIT's "%.14g" (C++ std::to_chars general, 14).
fn append_lua_number(out: &mut String, value: f64) -> Result<()> {
    if !value.is_finite() {
        return Err(Unsupported);
    }
    if value == 0.0 {
        if value.is_sign_negative() {
            out.push_str("-0");
        } else {
            out.push('0');
        }
        return Ok(());
    }
    if value.is_sign_negative() {
        out.push('-');
    }
    let abs = value.abs();
    let mut buf = String::with_capacity(32);
    let _ = write!(&mut buf, "{abs:.13e}");
    let (mantissa, exp_str) = buf.split_once('e').ok_or(Unsupported)?;
    let exp: i32 = exp_str.parse().map_err(|_| Unsupported)?;
    let mut digits = [0u8; 14];
    let mut dlen = 0usize;
    for b in mantissa.bytes() {
        if b.is_ascii_digit() && dlen < 14 {
            digits[dlen] = b;
            dlen += 1;
        }
    }
    while dlen > 1 && digits[dlen - 1] == b'0' {
        dlen -= 1;
    }
    if (-4..14).contains(&exp) {
        if exp < 0 {
            out.push_str("0.");
            for _ in 0..(-exp - 1) {
                out.push('0');
            }
            for &b in &digits[..dlen] {
                out.push(b as char);
            }
        } else {
            let int_digits = (exp as usize) + 1;
            if int_digits >= dlen {
                for &b in &digits[..dlen] {
                    out.push(b as char);
                }
                for _ in 0..(int_digits - dlen) {
                    out.push('0');
                }
            } else {
                for &b in &digits[..int_digits] {
                    out.push(b as char);
                }
                out.push('.');
                for &b in &digits[int_digits..dlen] {
                    out.push(b as char);
                }
            }
        }
    } else {
        out.push(digits[0] as char);
        if dlen > 1 {
            out.push('.');
            for &b in &digits[1..dlen] {
                out.push(b as char);
            }
        }
        out.push('e');
        if exp >= 0 {
            out.push('+');
            let _ = write!(out, "{exp:02}");
        } else {
            out.push('-');
            let _ = write!(out, "{:02}", -exp);
        }
    }
    Ok(())
}

fn round3(x: f64) -> f64 {
    (x * FP_PRECISION + 0.5).floor() / FP_PRECISION
}

fn round_int(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn lua_mod(a: f64, b: f64) -> f64 {
    a - (a / b).floor() * b
}

fn deg(x: f64) -> f64 {
    x * (180.0 / PI)
}

fn rad(x: f64) -> f64 {
    x * (PI / 180.0)
}

fn distance3(x: f64, y: f64, z: f64) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

fn degree(x1: f64, y1: f64, z1: f64, x2: f64, y2: f64, z2: f64) -> f64 {
    let d = deg(
        ((x1 * x2 + y1 * y2 + z1 * z2) / (distance3(x1, y1, z1) * distance3(x2, y2, z2)))
            .exact_acos(),
    );
    if (x1 * y2 - y1 * x2) < 0.0 { -d } else { d }
}

fn ortho(x1: f64, y1: f64, z1: f64, x2: f64, y2: f64, z2: f64) -> [f64; 2] {
    [y1 * z2 - z1 * y2, z1 * x2 - x1 * z2]
}

fn stretch(x: f64, y: f64, z: f64, length: f64) -> [f64; 2] {
    let current = distance3(x, y, z);
    if current == 0.0 {
        return [0.0, 0.0];
    }
    let factor = length / current;
    [x * factor, y * factor]
}

fn rotate2d(x: f64, y: f64, angle: f64) -> [f64; 2] {
    let ra = rad(angle);
    [
        ra.exact_cos() * x - ra.exact_sin() * y,
        ra.exact_sin() * x + ra.exact_cos() * y,
    ]
}

enum Intersection {
    None,
    Point(f64, f64),
    Outside,
}

#[allow(clippy::too_many_arguments)]
fn line_intersect(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    x3: f64,
    y3: f64,
    strict: bool,
) -> Result<Intersection> {
    let x10 = x0 - x1;
    let y10 = y0 - y1;
    let x32 = x2 - x3;
    let y32 = y2 - y3;
    if (x10 == 0.0 && y10 == 0.0) || (x32 == 0.0 && y32 == 0.0) {
        return Err(Unsupported);
    }
    let det = x10 * y32 - y10 * x32;
    if det == 0.0 {
        return Ok(Intersection::None);
    }
    let pre = x0 * y1 - y0 * x1;
    let post = x2 * y3 - y2 * x3;
    let ix = (pre * x32 - x10 * post) / det;
    let iy = (pre * y32 - y10 * post) / det;
    if strict {
        let s = if x10 != 0.0 {
            (ix - x1) / x10
        } else {
            (iy - y1) / y10
        };
        let t = if x32 != 0.0 {
            (ix - x3) / x32
        } else {
            (iy - y3) / y32
        };
        if !(0.0..=1.0).contains(&s) || !(0.0..=1.0).contains(&t) {
            return Ok(Intersection::Outside);
        }
    }
    Ok(Intersection::Point(ix, iy))
}

fn filter<F>(mut shape: String, mut callback: F) -> Result<String>
where
    F: FnMut(f64, f64, &str) -> Result<Option<[f64; 2]>>,
{
    let mut pos = 0usize;
    let mut point_start: Option<usize> = None;
    let mut typ = String::new();
    let mut has_type = false;
    let mut x: Option<f64> = None;
    while let Some(token) = next_token(shape.as_bytes(), pos) {
        let mut token_end = token.end;
        let text = &shape[token.start..token.end];
        let number = lua_number(text)?;
        if let Some(n) = number {
            if let Some(xv) = x {
                if let Some(moved) = callback(xv, n, if has_type { typ.as_str() } else { "" })? {
                    let mut point = String::new();
                    if has_type {
                        point.push_str(&typ);
                        point.push(' ');
                    }
                    append_lua_number(&mut point, round3(moved[0]))?;
                    point.push(' ');
                    append_lua_number(&mut point, round3(moved[1]))?;
                    let start = point_start.unwrap_or(token.start);
                    shape.replace_range(start..token.end, &point);
                    token_end = start + point.len();
                }
                point_start = None;
                has_type = false;
                typ.clear();
                x = None;
            } else {
                if point_start.is_none() {
                    point_start = Some(token.start);
                }
                x = Some(n);
            }
        } else {
            point_start = Some(token.start);
            typ.clear();
            typ.push_str(text);
            has_type = true;
            x = None;
        }
        pos = token_end;
    }
    Ok(shape)
}

fn bounds_of(shape: &str) -> Result<Option<Bounds>> {
    let mut b: Option<Bounds> = None;
    filter(shape.to_owned(), |x, y, _| {
        b = Some(match b {
            Some(prev) => Bounds {
                x0: prev.x0.min(x),
                y0: prev.y0.min(y),
                x1: prev.x1.max(x),
                y1: prev.y1.max(y),
            },
            None => Bounds {
                x0: x,
                y0: y,
                x1: x,
                y1: y,
            },
        });
        Ok(None)
    })?;
    Ok(b)
}

fn move_text(shape: String, dx: f64, dy: f64) -> Result<String> {
    filter(shape, |x, y, _| Ok(Some([x + dx, y + dy])))
}

type Curve = [f64; 8];

fn curve_is_flat(c: &Curve, tolerance: f64) -> bool {
    let mut vecs = [[0.0f64; 2]; 3];
    let mut n = 0usize;
    for i in 0..3 {
        let vx = c[2 * i + 2] - c[2 * i];
        let vy = c[2 * i + 3] - c[2 * i + 1];
        if !(vx == 0.0 && vy == 0.0) {
            vecs[n] = [vx, vy];
            n += 1;
        }
    }
    for i in 1..n {
        if degree(
            vecs[i - 1][0],
            vecs[i - 1][1],
            0.0,
            vecs[i][0],
            vecs[i][1],
            0.0,
        )
        .abs()
            > tolerance
        {
            return false;
        }
    }
    true
}

fn curve_to_lines(c: Curve, tolerance: f64, points: &mut Vec<f64>) {
    if curve_is_flat(&c, tolerance) {
        points.push(c[6]);
        points.push(c[7]);
        return;
    }
    const PCT: f64 = 0.5;
    let [x0, y0, x1, y1, x2, y2, x3, y3] = c;
    let x01 = (x0 + x1) * PCT;
    let y01 = (y0 + y1) * PCT;
    let x12 = (x1 + x2) * PCT;
    let y12 = (y1 + y2) * PCT;
    let x23 = (x2 + x3) * PCT;
    let y23 = (y2 + y3) * PCT;
    let x012 = (x01 + x12) * PCT;
    let y012 = (y01 + y12) * PCT;
    let x123 = (x12 + x23) * PCT;
    let y123 = (y12 + y23) * PCT;
    let x0123 = (x012 + x123) * PCT;
    let y0123 = (y012 + y123) * PCT;
    curve_to_lines(
        [x0, y0, x01, y01, x012, y012, x0123, y0123],
        tolerance,
        points,
    );
    curve_to_lines(
        [x0123, y0123, x123, y123, x23, y23, x3, y3],
        tolerance,
        points,
    );
}

fn flatten_text(mut shape: String, tolerance: f64) -> Result<String> {
    let mut curves_start = 0usize;
    loop {
        let mut found: Option<(Token, Token, usize)> = None;
        let bytes = shape.as_bytes();
        let mut a_opt = next_token(bytes, curves_start);
        while let Some(a) = a_opt {
            let Some(b) = next_token(bytes, a.end) else {
                break;
            };
            let Some(c) = next_token(bytes, b.end) else {
                break;
            };
            if c.end - c.start == 1 && bytes[c.start] == b'b' && c.end < bytes.len() {
                let mut curves_end = c.end;
                while curves_end < bytes.len() && is_lua_space(bytes[curves_end]) {
                    curves_end += 1;
                }
                found = Some((a, b, curves_end));
                break;
            }
            a_opt = next_token(bytes, a.end);
        }
        let Some((t1, t2, curves_end)) = found else {
            return Ok(shape);
        };
        let px0 = lua_number(&shape[t1.start..t1.end])?;
        let py0 = lua_number(&shape[t2.start..t2.end])?;
        let (Some(mut x0), Some(mut y0)) = (px0, py0) else {
            return Ok(shape);
        };
        if let Some(rel) = shape[t1.start..].find('b') {
            let pos = t1.start + rel;
            shape.replace_range(pos..pos + 1, "l");
        }
        let mut curve_start = curves_end;
        loop {
            let mut tokens = [Token { start: 0, end: 0 }; 6];
            let mut from = curve_start;
            let mut six = true;
            for slot in &mut tokens {
                if let Some(next) = next_token(shape.as_bytes(), from) {
                    *slot = next;
                    from = next.end;
                } else {
                    six = false;
                    break;
                }
            }
            if !six {
                break;
            }
            let mut v = [0.0f64; 6];
            let mut all_numbers = true;
            for i in 0..6 {
                if let Some(n) = lua_number(&shape[tokens[i].start..tokens[i].end])? {
                    v[i] = n;
                } else {
                    all_numbers = false;
                }
            }
            if !all_numbers {
                break;
            }
            let mut points = vec![x0, y0];
            curve_to_lines(
                [x0, y0, v[0], v[1], v[2], v[3], v[4], v[5]],
                tolerance,
                &mut points,
            );
            let mut line = String::new();
            for (idx, &val) in points.iter().enumerate() {
                if idx > 0 {
                    line.push(' ');
                }
                append_lua_number(&mut line, round3(val))?;
            }
            let start = tokens[0].start;
            shape.replace_range(start..tokens[5].end, &line);
            x0 = v[4];
            y0 = v[5];
            curve_start = start + line.len();
        }
        curves_start = curves_end;
    }
}

// Lua 5.1's auxsort (lib_table.c), which LuaJIT keeps: to_pixels' row stops depend on
// the exact unstable order it leaves equal positions in.
fn lua_sort<T: Copy, F: Fn(T, T) -> bool>(a: &mut [T], less: F) -> Result<()> {
    fn aux<T: Copy, F: Fn(T, T) -> bool>(
        a: &mut [T],
        mut l: isize,
        mut u: isize,
        less: &F,
    ) -> Result<()> {
        while l < u {
            if less(a[(u - 1) as usize], a[(l - 1) as usize]) {
                a.swap((l - 1) as usize, (u - 1) as usize);
            }
            if u - l == 1 {
                break;
            }
            let mut i = (l + u) / 2;
            if less(a[(i - 1) as usize], a[(l - 1) as usize]) {
                a.swap((i - 1) as usize, (l - 1) as usize);
            } else if less(a[(u - 1) as usize], a[(i - 1) as usize]) {
                a.swap((i - 1) as usize, (u - 1) as usize);
            }
            if u - l == 2 {
                break;
            }
            let pivot = a[(i - 1) as usize];
            a.swap((i - 1) as usize, (u - 2) as usize);
            i = l;
            let mut j = u - 1;
            loop {
                loop {
                    i += 1;
                    if i > u {
                        return Err(Unsupported);
                    }
                    if !less(a[(i - 1) as usize], pivot) {
                        break;
                    }
                }
                loop {
                    j -= 1;
                    if j < l {
                        return Err(Unsupported);
                    }
                    if !less(pivot, a[(j - 1) as usize]) {
                        break;
                    }
                }
                if j < i {
                    break;
                }
                a.swap((i - 1) as usize, (j - 1) as usize);
            }
            a.swap((u - 2) as usize, (i - 1) as usize);
            let (sub_l, sub_u);
            if i - l < u - i {
                sub_l = l;
                sub_u = i - 1;
                l = i + 1;
            } else {
                sub_l = i + 1;
                sub_u = u;
                u = i - 1;
            }
            aux(a, sub_l, sub_u, less)?;
        }
        Ok(())
    }
    aux(a, 1, a.len() as isize, &less)
}

pub fn bounding(shape: &str) -> Option<Bounding> {
    bounds_of(shape).ok().map(|bounds| Bounding { bounds })
}

pub fn move_shape(shape: &str, x: f64, y: f64) -> Option<String> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    move_text(shape.to_owned(), x, y).ok()
}

pub fn transform(shape: &str, m: &Matrix) -> Option<String> {
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    filter(shape.to_owned(), |x, y, _| {
        let tx = x * m[0] + y * m[4] + m[12];
        let ty = x * m[1] + y * m[5] + m[13];
        let tw = x * m[3] + y * m[7] + m[15];
        Ok(Some([tx / tw, ty / tw]))
    })
    .ok()
}

pub fn flatten(shape: &str, curve_tolerance: f64) -> Option<String> {
    if !curve_tolerance.is_finite() {
        return None;
    }
    flatten_text(shape.to_owned(), curve_tolerance).ok()
}

pub fn to_outline(
    shape: &str,
    width_xy: f64,
    width_y: Option<f64>,
    mode: OutlineMode,
) -> Option<String> {
    if !width_xy.is_finite() || width_y.is_some_and(|wy| !wy.is_finite()) {
        return None;
    }
    if let Some(wy) = width_y
        && (width_xy < 0.0 || wy < 0.0 || !(width_xy > 0.0 || wy > 0.0))
    {
        return None;
    }
    if width_xy <= 0.0 {
        return None;
    }
    to_outline_inner(shape, width_xy, width_y, mode).ok()
}

fn to_outline_inner(
    shape: &str,
    width_xy: f64,
    width_y: Option<f64>,
    mode: OutlineMode,
) -> Result<String> {
    let mut width = width_xy;
    let mut xscale = 1.0;
    let mut yscale = 1.0;
    if let Some(wy) = width_y
        && width_xy != wy
    {
        width = width_xy.max(wy);
        xscale = width_xy / width;
        yscale = wy / width;
    }
    let mut figures: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut figure: Vec<[f64; 2]> = Vec::new();
    let mut last_move: Option<[f64; 2]> = None;
    let close_figure = |figure: &mut Vec<[f64; 2]>,
                        last_move: Option<[f64; 2]>,
                        figures: &mut Vec<Vec<[f64; 2]>>| {
        if figure.len() > 2 {
            if last_move == figure.last().copied() {
                figure.pop();
            }
            figures.push(figure.clone());
        }
    };
    filter(shape.to_owned(), |x, y, typ| {
        if !typ.is_empty() && typ != "m" && typ != "l" {
            return Err(Unsupported);
        }
        if last_move.is_none() || typ == "m" {
            close_figure(&mut figure, last_move, &mut figures);
            figure.clear();
            last_move = Some([x, y]);
        }
        if figure.last().copied() != Some([x, y]) {
            figure.push([x, y]);
        }
        Ok(None)
    })?;
    close_figure(&mut figure, last_move, &mut figures);

    let mut stroke = String::new();
    let mut first_outline = true;
    for fig in &figures {
        let count = fig.len() as isize;
        for pass in 1..=2 {
            let mut outline: Vec<String> = Vec::new();
            let mut add = |values: &[f64], line_mark: bool| -> Result<()> {
                let mut s = String::new();
                let n = outline.len() + 1;
                if n == 1 && !line_mark {
                    s.push_str("m ");
                } else if n == 2 {
                    s.push_str("l ");
                }
                for (i, &v) in values.iter().enumerate() {
                    if i > 0 {
                        s.push(' ');
                    }
                    append_lua_number(&mut s, round3(v))?;
                }
                outline.push(s);
                Ok(())
            };
            let (begin, end, step) = if pass == 1 {
                (count, 1, -1)
            } else {
                (1, count, 1)
            };
            let mut pi = begin;
            while if step > 0 { pi <= end } else { pi >= end } {
                let fp = |idx: isize| fig[(idx - 1) as usize];
                let point = fp(pi);
                let (pre, post) = if pass == 1 {
                    if pi == 1 {
                        (fp(pi + 1), fp(count))
                    } else if pi == count {
                        (fp(1), fp(pi - 1))
                    } else {
                        (fp(pi + 1), fp(pi - 1))
                    }
                } else if pi == 1 {
                    (fp(count), fp(pi + 1))
                } else if pi == count {
                    (fp(pi - 1), fp(1))
                } else {
                    (fp(pi - 1), fp(pi + 1))
                };
                let mut vec1x = point[0] - pre[0];
                let mut vec1y = point[1] - pre[1];
                let mut vec2x = point[0] - post[0];
                let mut vec2y = point[1] - post[1];
                let [ox1, oy1] = ortho(vec1x, vec1y, 0.0, 0.0, 0.0, 1.0);
                let [o1x, o1y] = stretch(ox1, oy1, 0.0, width);
                let [ox2, oy2] = ortho(vec2x, vec2y, 0.0, 0.0, 0.0, -1.0);
                let [o2x, o2y] = stretch(ox2, oy2, 0.0, width);
                let gap = line_intersect(
                    point[0] + o1x - vec1x,
                    point[1] + o1y - vec1y,
                    point[0] + o1x,
                    point[1] + o1y,
                    point[0] + o2x - vec2x,
                    point[1] + o2y - vec2y,
                    point[0] + o2x,
                    point[1] + o2y,
                    true,
                )?;
                if let Intersection::Point(gx, gy) = gap {
                    add(
                        &[
                            point[0] + (gx - point[0]) * xscale,
                            point[1] + (gy - point[1]) * yscale,
                        ],
                        false,
                    )?;
                    pi += step;
                    continue;
                }
                add(&[point[0] + o1x * xscale, point[1] + o1y * yscale], false)?;
                match mode {
                    OutlineMode::Miter => {
                        let is = line_intersect(
                            point[0] + o1x - vec1x,
                            point[1] + o1y - vec1y,
                            point[0] + o1x,
                            point[1] + o1y,
                            point[0] + o2x - vec2x,
                            point[1] + o2y - vec2y,
                            point[0] + o2x,
                            point[1] + o2y,
                            false,
                        )?;
                        if let Intersection::Point(ix, iy) = is {
                            let ivx = ix - point[0];
                            let ivy = iy - point[1];
                            let len = (ivx * ivx + ivy * ivy).sqrt();
                            if len > MITER_LIMIT {
                                let fix = MITER_LIMIT / len;
                                add(
                                    &[
                                        point[0] + (o1x + (ivx - o1x) * fix) * xscale,
                                        point[1] + (o1y + (ivy - o1y) * fix) * yscale,
                                        point[0] + (o2x + (ivx - o2x) * fix) * xscale,
                                        point[1] + (o2y + (ivy - o2y) * fix) * yscale,
                                    ],
                                    true,
                                )?;
                            } else {
                                add(&[point[0] + ivx * xscale, point[1] + ivy * yscale], true)?;
                            }
                        } else {
                            [vec1x, vec1y] = stretch(vec1x, vec1y, 0.0, MITER_LIMIT);
                            [vec2x, vec2y] = stretch(vec2x, vec2y, 0.0, MITER_LIMIT);
                            add(
                                &[
                                    point[0] + (o1x + vec1x) * xscale,
                                    point[1] + (o1y + vec1y) * yscale,
                                    point[0] + (o2x + vec2x) * xscale,
                                    point[1] + (o2y + vec2y) * yscale,
                                ],
                                true,
                            )?;
                        }
                    }
                    OutlineMode::Round => {
                        let d = degree(o1x, o1y, 0.0, o2x, o2y, 0.0);
                        let circ = rad(d).abs() * width;
                        if circ > MAX_CIRCUMFERENCE {
                            let rest = lua_mod(circ, MAX_CIRCUMFERENCE);
                            let limit = circ - MAX_CIRCUMFERENCE;
                            let mut cur = if rest > 0.0 { rest } else { MAX_CIRCUMFERENCE };
                            while cur <= limit {
                                let [cx, cy] = rotate2d(o1x, o1y, cur / circ * d);
                                add(&[point[0] + cx * xscale, point[1] + cy * yscale], true)?;
                                cur += MAX_CIRCUMFERENCE;
                            }
                        }
                    }
                    OutlineMode::Bevel => {}
                }
                add(&[point[0] + o2x * xscale, point[1] + o2y * yscale], true)?;
                pi += step;
            }
            if !first_outline {
                stroke.push(' ');
            }
            first_outline = false;
            for (i, part) in outline.iter().enumerate() {
                if i > 0 {
                    stroke.push(' ');
                }
                stroke.push_str(part);
            }
        }
    }
    Ok(stroke)
}

pub fn to_pixels(input: &str) -> Option<Vec<Pixel>> {
    to_pixels_inner(input).ok()
}

fn to_pixels_inner(input: &str) -> Result<Vec<Pixel>> {
    let upscale = SUPERSAMPLING;
    let downscale = 1.0 / upscale;
    let shape = filter(input.to_owned(), |x, y, _| {
        Ok(Some([x * upscale, y * upscale]))
    })?;
    let box_bounds = bounds_of(&shape)?.ok_or(Unsupported)?;
    let shift_x = -(box_bounds.x0 - lua_mod(box_bounds.x0, upscale));
    let shift_y = -(box_bounds.y0 - lua_mod(box_bounds.y0, upscale));
    let shape = move_text(shape, shift_x, shift_y)?;

    let width_d = ((box_bounds.x1 + shift_x) * downscale).ceil() * upscale;
    let height_d = ((box_bounds.y1 + shift_y) * downscale).ceil() * upscale;
    if !(width_d >= 0.0 && height_d >= 0.0) || width_d * height_d > MAX_IMAGE_PIXELS {
        return Err(Unsupported);
    }
    let width = width_d as i64;
    let height = height_d as i64;
    let mut image = vec![0u8; (width * height) as usize];

    struct Line {
        x: f64,
        y: f64,
        vx: f64,
        vy: f64,
    }
    let mut lines: Vec<Line> = Vec::new();
    let mut last_point: Option<[f64; 2]> = None;
    let mut last_move: Option<[f64; 2]> = None;
    let off_image = |a: f64, b: f64| (a < 0.0 && b < 0.0) || (a > height_d && b > height_d);
    let close_figure =
        |last_move: Option<[f64; 2]>, last_point: Option<[f64; 2]>, lines: &mut Vec<Line>| {
            if let (Some(lm), Some(lp)) = (last_move, last_point)
                && lm[1] != lp[1]
                && !off_image(lp[1], lm[1])
            {
                lines.push(Line {
                    x: lp[0],
                    y: lp[1],
                    vx: lm[0] - lp[0],
                    vy: lm[1] - lp[1],
                });
            }
        };
    let flat = flatten_text(shape.clone(), 1.0)?;
    filter(flat, |x, y, typ| {
        let x = round_int(x);
        let y = round_int(y);
        if typ == "m" {
            close_figure(last_move, last_point, &mut lines);
            last_move = Some([x, y]);
        } else if let Some(lp) = last_point
            && lp[1] != y
            && !off_image(lp[1], y)
        {
            lines.push(Line {
                x: lp[0],
                y: lp[1],
                vx: x - lp[0],
                vy: y - lp[1],
            });
        }
        last_point = Some([x, y]);
        Ok(None)
    })?;
    close_figure(last_move, last_point, &mut lines);

    let moved = bounds_of(&shape)?.ok_or(Unsupported)?;
    #[derive(Clone, Copy)]
    struct Stop {
        x: f64,
        direction: i32,
    }
    let row_first = moved.y0.floor().max(0.0) as i64;
    let row_end = moved.y1.ceil().min(height_d) as i64;
    let mut stops: Vec<Stop> = Vec::new();
    for y in row_first..row_end {
        stops.clear();
        let scan = (y as f64) + 0.5;
        for l in &lines {
            if l.vy == 0.0 {
                continue;
            }
            let s = (scan - l.y) / l.vy;
            if (0.0..=1.0).contains(&s) {
                let cx = l.x + s * l.vx;
                stops.push(Stop {
                    x: cx.clamp(0.0, width_d),
                    direction: if l.vy > 0.0 { 1 } else { -1 },
                });
            }
        }
        if stops.len() < 2 {
            continue;
        }
        lua_sort(&mut stops, |a, b| a.x < b.x)?;
        let mut status = 0i32;
        for i in 0..(stops.len() - 1) {
            status += stops[i].direction;
            if status == 0 {
                continue;
            }
            let from = (stops[i].x - 0.5).ceil() as i64;
            let to = (stops[i + 1].x + 0.5).floor() as i64;
            for x in from..to {
                let index = y * width + x;
                if index >= 0 && index < width * height {
                    image[index as usize] = 1;
                }
            }
        }
    }

    let mut pixels = Vec::new();
    let up = upscale as i64;
    let mut y = 0i64;
    while y <= height - up {
        let mut x = 0i64;
        while x <= width - up {
            let mut opacity = 0.0;
            for yy in 0..up {
                for xx in 0..up {
                    if image[((y + yy) * width + (x + xx)) as usize] != 0 {
                        opacity += 255.0;
                    }
                }
            }
            if opacity > 0.0 {
                pixels.push(Pixel {
                    alpha: opacity * (downscale * downscale),
                    x: ((x as f64) - shift_x) * downscale,
                    y: ((y as f64) - shift_y) * downscale,
                });
            }
            x += up;
        }
        y += up;
    }
    Ok(pixels)
}
