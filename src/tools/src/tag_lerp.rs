use hikari_cmath_sys::ExactMaths;
use hikari_subtitle::{Colour, StyleValues};

const INTERPOLATION_NOISE: f64 = 1e-7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number,
    Colour,
    Alpha,
    Point,
    Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    Rgb,
    Hsl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagSpec {
    pub key: &'static str,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Value {
    pub v: [f64; 4],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub scale: i32,
    pub shape: String,
    pub numbers: Vec<f64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StopAt {
    pub index: usize,
    pub t: f64,
}

const NAMES: [(&str, TagSpec); 31] = [
    (
        "c",
        TagSpec {
            key: "1c",
            kind: Kind::Colour,
        },
    ),
    (
        "1c",
        TagSpec {
            key: "1c",
            kind: Kind::Colour,
        },
    ),
    (
        "2c",
        TagSpec {
            key: "2c",
            kind: Kind::Colour,
        },
    ),
    (
        "3c",
        TagSpec {
            key: "3c",
            kind: Kind::Colour,
        },
    ),
    (
        "4c",
        TagSpec {
            key: "4c",
            kind: Kind::Colour,
        },
    ),
    (
        "alpha",
        TagSpec {
            key: "alpha",
            kind: Kind::Alpha,
        },
    ),
    (
        "1a",
        TagSpec {
            key: "1a",
            kind: Kind::Alpha,
        },
    ),
    (
        "2a",
        TagSpec {
            key: "2a",
            kind: Kind::Alpha,
        },
    ),
    (
        "3a",
        TagSpec {
            key: "3a",
            kind: Kind::Alpha,
        },
    ),
    (
        "4a",
        TagSpec {
            key: "4a",
            kind: Kind::Alpha,
        },
    ),
    (
        "fs",
        TagSpec {
            key: "fs",
            kind: Kind::Number,
        },
    ),
    (
        "fsp",
        TagSpec {
            key: "fsp",
            kind: Kind::Number,
        },
    ),
    (
        "fscx",
        TagSpec {
            key: "fscx",
            kind: Kind::Number,
        },
    ),
    (
        "fscy",
        TagSpec {
            key: "fscy",
            kind: Kind::Number,
        },
    ),
    (
        "bord",
        TagSpec {
            key: "bord",
            kind: Kind::Number,
        },
    ),
    (
        "xbord",
        TagSpec {
            key: "xbord",
            kind: Kind::Number,
        },
    ),
    (
        "ybord",
        TagSpec {
            key: "ybord",
            kind: Kind::Number,
        },
    ),
    (
        "shad",
        TagSpec {
            key: "shad",
            kind: Kind::Number,
        },
    ),
    (
        "xshad",
        TagSpec {
            key: "xshad",
            kind: Kind::Number,
        },
    ),
    (
        "yshad",
        TagSpec {
            key: "yshad",
            kind: Kind::Number,
        },
    ),
    (
        "blur",
        TagSpec {
            key: "blur",
            kind: Kind::Number,
        },
    ),
    (
        "be",
        TagSpec {
            key: "be",
            kind: Kind::Number,
        },
    ),
    (
        "fax",
        TagSpec {
            key: "fax",
            kind: Kind::Number,
        },
    ),
    (
        "fay",
        TagSpec {
            key: "fay",
            kind: Kind::Number,
        },
    ),
    (
        "fr",
        TagSpec {
            key: "frz",
            kind: Kind::Number,
        },
    ),
    (
        "frz",
        TagSpec {
            key: "frz",
            kind: Kind::Number,
        },
    ),
    (
        "frx",
        TagSpec {
            key: "frx",
            kind: Kind::Number,
        },
    ),
    (
        "fry",
        TagSpec {
            key: "fry",
            kind: Kind::Number,
        },
    ),
    (
        "pos",
        TagSpec {
            key: "pos",
            kind: Kind::Point,
        },
    ),
    (
        "org",
        TagSpec {
            key: "org",
            kind: Kind::Point,
        },
    ),
    (
        "clip",
        TagSpec {
            key: "clip",
            kind: Kind::Rect,
        },
    ),
];

pub fn tag_spec(name: &str) -> Option<&'static TagSpec> {
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, spec)| spec)
}

fn trimmed(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

fn parse_prefix_number(s: &str) -> Option<(f64, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    let mut digits = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        digits = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            digits = true;
            i += 1;
        }
    }
    if !digits {
        return None;
    }
    let mut end = i;
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut e = i + 1;
        if e < bytes.len() && (bytes[e] == b'-' || bytes[e] == b'+') {
            e += 1;
        }
        let d0 = e;
        while e < bytes.len() && bytes[e].is_ascii_digit() {
            e += 1;
        }
        if e > d0 {
            end = e;
        }
    }
    let v = s[..end].parse::<f64>().ok()?;
    v.is_finite().then_some((v, end))
}

fn number(s: &str) -> Option<f64> {
    let s = trimmed(s);
    let s = s.strip_prefix('+').unwrap_or(s);
    parse_prefix_number(s).map(|(v, _)| v)
}

fn hex(s: &str) -> Option<u64> {
    let s = trimmed(s).trim_start_matches(['&', 'H', 'h']);
    let mut end = 0;
    while end < s.len() && s.as_bytes()[end].is_ascii_hexdigit() {
        end += 1;
    }
    if end == 0 {
        return None;
    }
    u64::from_str_radix(&s[..end], 16).ok()
}

fn numbers(args: &str, count: usize) -> Option<Vec<f64>> {
    let args = trimmed(args);
    let mut inner = args.strip_prefix('(')?.strip_suffix(')')?;
    let mut out = Vec::with_capacity(count);
    loop {
        let (head, rest) = match inner.find(',') {
            Some(comma) => (&inner[..comma], Some(&inner[comma + 1..])),
            None => (inner, None),
        };
        out.push(number(head)?);
        match rest {
            Some(r) => inner = r,
            None => break,
        }
    }
    (out.len() == count).then_some(out)
}

fn round_half_up(v: f64) -> f64 {
    (v + 0.5 + INTERPOLATION_NOISE).floor()
}

fn byte_channel(v: f64) -> u8 {
    (round_half_up(v) as i64).clamp(0, 255) as u8
}

fn trimmed_number(v: f64, decimals: i32) -> String {
    let scale = 10.0f64.powi(decimals);
    let mut r = round_half_up(v.abs() * scale) / scale;
    if v < 0.0 {
        r = -r;
    }
    if r == 0.0 {
        r = 0.0;
    }
    let prec = decimals.max(0) as usize;
    let mut out = format!("{r:.prec$}");
    if out.contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
    out
}

#[derive(Clone, Copy, Default)]
struct Hsl {
    h: f64,
    s: f64,
    l: f64,
}

fn to_hsl(mut r: f64, mut g: f64, mut b: f64) -> Hsl {
    r /= 255.0;
    g /= 255.0;
    b /= 255.0;
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let mut out = Hsl {
        h: 0.0,
        s: 0.0,
        l: (hi + lo) / 2.0,
    };
    let d = hi - lo;
    if d == 0.0 {
        return out;
    }
    out.s = if out.l > 0.5 {
        d / (2.0 - hi - lo)
    } else {
        d / (hi + lo)
    };
    if hi == r {
        out.h = (g - b) / d + if g < b { 6.0 } else { 0.0 };
    } else if hi == g {
        out.h = (b - r) / d + 2.0;
    } else {
        out.h = (r - g) / d + 4.0;
    }
    out.h /= 6.0;
    out
}

fn hue_channel(p: f64, q: f64, mut t: f64) -> f64 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

fn from_hsl(c: Hsl) -> [f64; 3] {
    if c.s == 0.0 {
        return [c.l * 255.0; 3];
    }
    let q = if c.l < 0.5 {
        c.l * (1.0 + c.s)
    } else {
        c.l + c.s - c.l * c.s
    };
    let p = 2.0 * c.l - q;
    [
        hue_channel(p, q, c.h + 1.0 / 3.0) * 255.0,
        hue_channel(p, q, c.h) * 255.0,
        hue_channel(p, q, c.h - 1.0 / 3.0) * 255.0,
    ]
}

pub fn parse(spec: &TagSpec, args: &str) -> Option<Value> {
    let mut out = Value::default();
    match spec.kind {
        Kind::Number => {
            out.v[0] = number(args)?;
            Some(out)
        }
        Kind::Colour => {
            let v = hex(args)?;
            out.v = [
                ((v >> 16) & 0xFF) as f64,
                ((v >> 8) & 0xFF) as f64,
                (v & 0xFF) as f64,
                0.0,
            ];
            Some(out)
        }
        Kind::Alpha => {
            let v = hex(args)?;
            out.v[0] = (v & 0xFF) as f64;
            Some(out)
        }
        Kind::Point | Kind::Rect => {
            let count = if spec.kind == Kind::Point { 2 } else { 4 };
            let vals = numbers(args, count)?;
            for (i, &val) in vals.iter().enumerate() {
                out.v[i] = val;
            }
            Some(out)
        }
    }
}

pub fn format(spec: &TagSpec, value: Value) -> String {
    let key = spec.key;
    match spec.kind {
        Kind::Number => format!("\\{key}{}", trimmed_number(value.v[0], 2)),
        Kind::Colour => format!(
            "\\{key}&H{:02X}{:02X}{:02X}&",
            byte_channel(value.v[0]),
            byte_channel(value.v[1]),
            byte_channel(value.v[2])
        ),
        Kind::Alpha => format!("\\{key}&H{:02X}&", byte_channel(value.v[0])),
        Kind::Point => format!(
            "\\{key}({},{})",
            trimmed_number(value.v[0], 2),
            trimmed_number(value.v[1], 2)
        ),
        Kind::Rect => format!(
            "\\{key}({},{},{},{})",
            trimmed_number(value.v[0], 0),
            trimmed_number(value.v[1], 0),
            trimmed_number(value.v[2], 0),
            trimmed_number(value.v[3], 0)
        ),
    }
}

pub fn lerp(spec: &TagSpec, from: Value, to: Value, t: f64, blend: Blend) -> Value {
    let mut out = Value::default();
    if spec.kind == Kind::Colour && blend == Blend::Hsl {
        let a = to_hsl(from.v[2], from.v[1], from.v[0]);
        let b = to_hsl(to.v[2], to.v[1], to.v[0]);
        let mut dh = b.h - a.h;
        if dh > 0.5 {
            dh -= 1.0;
        } else if dh < -0.5 {
            dh += 1.0;
        }
        let mut mid = Hsl {
            h: a.h + dh * t,
            s: a.s + (b.s - a.s) * t,
            l: a.l + (b.l - a.l) * t,
        };
        mid.h -= mid.h.floor();
        let rgb = from_hsl(mid);
        out.v = [rgb[2], rgb[1], rgb[0], 0.0];
        return out;
    }
    for i in 0..4 {
        out.v[i] = from.v[i] + (to.v[i] - from.v[i]) * t;
    }
    out
}

pub fn style_default(spec: &TagSpec, style: &StyleValues) -> Option<Value> {
    let colour = |c: Colour| Value {
        v: [c.b as f64, c.g as f64, c.r as f64, 0.0],
    };
    let num = |text: &[u8], fallback: f64| -> Value {
        let v = if text.is_empty() {
            fallback
        } else {
            std::str::from_utf8(text)
                .ok()
                .and_then(|s| parse_prefix_number(s.trim_start()).map(|(v, _)| v))
                .unwrap_or(0.0)
        };
        Value {
            v: [v, 0.0, 0.0, 0.0],
        }
    };
    match spec.key {
        "1c" => Some(colour(style.primary)),
        "2c" => Some(colour(style.secondary)),
        "3c" => Some(colour(style.outline)),
        "4c" => Some(colour(style.back)),
        "alpha" | "1a" => Some(Value {
            v: [style.primary.a as f64, 0.0, 0.0, 0.0],
        }),
        "2a" => Some(Value {
            v: [style.secondary.a as f64, 0.0, 0.0, 0.0],
        }),
        "3a" => Some(Value {
            v: [style.outline.a as f64, 0.0, 0.0, 0.0],
        }),
        "4a" => Some(Value {
            v: [style.back.a as f64, 0.0, 0.0, 0.0],
        }),
        "fs" => Some(num(&style.fontsize, 0.0)),
        "fsp" => Some(num(&style.spacing, 0.0)),
        "fscx" => Some(num(&style.scale_x, 100.0)),
        "fscy" => Some(num(&style.scale_y, 100.0)),
        "bord" | "xbord" | "ybord" => Some(num(&style.outline_width, 0.0)),
        "shad" | "xshad" | "yshad" => Some(num(&style.shadow, 0.0)),
        "frz" => Some(num(&style.angle, 0.0)),
        _ if spec.kind == Kind::Number => Some(Value::default()),
        _ => None,
    }
}

pub fn parse_drawing(args: &str) -> Option<Drawing> {
    let args = trimmed(args);
    let mut inner = trimmed(args.strip_prefix('(')?.strip_suffix(')')?);
    let mut out = Drawing::default();
    if let Some(comma) = inner.find(',') {
        let scale = number(&inner[..comma])?;
        if scale < 1.0 || scale != scale.floor() {
            return None;
        }
        out.scale = scale as i32;
        inner = &inner[comma + 1..];
    }
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b' ' || c == b'\t' {
            i += 1;
        } else if matches!(c, b'm' | b'n' | b'l' | b'b' | b's' | b'p' | b'c') {
            out.shape.push(c as char);
            i += 1;
        } else {
            if out.shape.is_empty() {
                return None;
            }
            let slice = &inner[i..];
            let (v, consumed) = parse_prefix_number(slice)?;
            out.shape.push('#');
            out.numbers.push(v);
            i += consumed;
        }
    }
    (!out.numbers.is_empty()).then_some(out)
}

pub fn lerp_drawing(from: &Drawing, to: &Drawing, t: f64) -> Option<Drawing> {
    if from.shape != to.shape || from.scale != to.scale {
        return None;
    }
    let mut out = from.clone();
    for i in 0..out.numbers.len() {
        out.numbers[i] = from.numbers[i] + (to.numbers[i] - from.numbers[i]) * t;
    }
    Some(out)
}

pub fn format_drawing(name: &str, drawing: &Drawing) -> String {
    let mut out = format!("\\{name}(");
    if drawing.scale > 0 {
        out.push_str(&drawing.scale.to_string());
        out.push(',');
    }
    let mut n = 0usize;
    for (i, ch) in drawing.shape.chars().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if ch == '#' {
            out.push_str(&trimmed_number(drawing.numbers[n], 0));
            n += 1;
        } else {
            out.push(ch);
        }
    }
    out.push(')');
    out
}

pub fn accelerate(t: f64, accel: f64) -> f64 {
    let clamped = t.clamp(0.0, 1.0);
    if accel == 1.0 {
        clamped
    } else {
        clamped.exact_powf(accel)
    }
}

pub fn stop_at(t: f64, stops: usize) -> StopAt {
    if stops < 2 {
        return StopAt::default();
    }
    let at = t.clamp(0.0, 1.0) * (stops - 1) as f64;
    let index = (at as usize).min(stops - 2);
    StopAt {
        index,
        t: at - index as f64,
    }
}
