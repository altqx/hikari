use crate::style::{Colour, StyleValues};
use hikari_cmath_sys::ExactMaths;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Number,
    Colour,
    Alpha,
    Point,
    Rect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Rgb,
    Hsl,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Value {
    pub v: [f64; 4],
}

impl Value {
    pub const fn new(v: [f64; 4]) -> Self {
        Self { v }
    }

    pub const fn scalar(x: f64) -> Self {
        Self {
            v: [x, 0.0, 0.0, 0.0],
        }
    }

    pub const fn colour(b: f64, g: f64, r: f64) -> Self {
        Self { v: [b, g, r, 0.0] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagSpec {
    pub key: &'static str,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub scale: i32,
    pub shape: String,
    pub numbers: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StopAt {
    pub index: usize,
    pub t: f64,
}

struct NameEntry {
    name: &'static str,
    spec: TagSpec,
}

const NAMES: &[NameEntry] = &[
    NameEntry {
        name: "c",
        spec: TagSpec {
            key: "1c",
            kind: Kind::Colour,
        },
    },
    NameEntry {
        name: "1c",
        spec: TagSpec {
            key: "1c",
            kind: Kind::Colour,
        },
    },
    NameEntry {
        name: "2c",
        spec: TagSpec {
            key: "2c",
            kind: Kind::Colour,
        },
    },
    NameEntry {
        name: "3c",
        spec: TagSpec {
            key: "3c",
            kind: Kind::Colour,
        },
    },
    NameEntry {
        name: "4c",
        spec: TagSpec {
            key: "4c",
            kind: Kind::Colour,
        },
    },
    NameEntry {
        name: "alpha",
        spec: TagSpec {
            key: "alpha",
            kind: Kind::Alpha,
        },
    },
    NameEntry {
        name: "1a",
        spec: TagSpec {
            key: "1a",
            kind: Kind::Alpha,
        },
    },
    NameEntry {
        name: "2a",
        spec: TagSpec {
            key: "2a",
            kind: Kind::Alpha,
        },
    },
    NameEntry {
        name: "3a",
        spec: TagSpec {
            key: "3a",
            kind: Kind::Alpha,
        },
    },
    NameEntry {
        name: "4a",
        spec: TagSpec {
            key: "4a",
            kind: Kind::Alpha,
        },
    },
    NameEntry {
        name: "fs",
        spec: TagSpec {
            key: "fs",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fsp",
        spec: TagSpec {
            key: "fsp",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fscx",
        spec: TagSpec {
            key: "fscx",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fscy",
        spec: TagSpec {
            key: "fscy",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "bord",
        spec: TagSpec {
            key: "bord",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "xbord",
        spec: TagSpec {
            key: "xbord",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "ybord",
        spec: TagSpec {
            key: "ybord",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "shad",
        spec: TagSpec {
            key: "shad",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "xshad",
        spec: TagSpec {
            key: "xshad",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "yshad",
        spec: TagSpec {
            key: "yshad",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "blur",
        spec: TagSpec {
            key: "blur",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "be",
        spec: TagSpec {
            key: "be",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fax",
        spec: TagSpec {
            key: "fax",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fay",
        spec: TagSpec {
            key: "fay",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fr",
        spec: TagSpec {
            key: "frz",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "frz",
        spec: TagSpec {
            key: "frz",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "frx",
        spec: TagSpec {
            key: "frx",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "fry",
        spec: TagSpec {
            key: "fry",
            kind: Kind::Number,
        },
    },
    NameEntry {
        name: "pos",
        spec: TagSpec {
            key: "pos",
            kind: Kind::Point,
        },
    },
    NameEntry {
        name: "org",
        spec: TagSpec {
            key: "org",
            kind: Kind::Point,
        },
    },
    NameEntry {
        name: "clip",
        spec: TagSpec {
            key: "clip",
            kind: Kind::Rect,
        },
    },
];

const INTERPOLATION_NOISE: f64 = 1e-7;

fn trimmed(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

pub(crate) fn parse_f64_prefix(s: &str) -> Option<(f64, usize)> {
    scan_f64_prefix(s).filter(|(value, _)| value.is_finite())
}

pub(crate) fn scan_f64_prefix(s: &str) -> Option<(f64, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && bytes[i] == b'-' {
        i += 1;
    }
    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - digits_start;
    let mut frac_digits = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let f_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        frac_digits = i - f_start;
    }
    if int_digits == 0 && frac_digits == 0 {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let save = i;
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp_start {
            i = save;
        }
    }
    Some((s[..i].parse().ok()?, i))
}

fn number(s: &str) -> Option<f64> {
    let s = trimmed(s);
    let s = s.strip_prefix('+').unwrap_or(s);
    parse_f64_prefix(s).map(|(v, _)| v)
}

// libass reads "&H", then hex digits up to anything else.
fn hex(s: &str) -> Option<u64> {
    let s = trimmed(s).trim_start_matches(['&', 'H', 'h']);
    let len = s.bytes().take_while(u8::is_ascii_hexdigit).count();
    if len == 0 {
        return None;
    }
    u64::from_str_radix(&s[..len], 16).ok()
}

fn numbers(args: &str, count: usize) -> Option<Vec<f64>> {
    let args = trimmed(args);
    let inner = args.strip_prefix('(')?.strip_suffix(')')?;
    let mut out = Vec::with_capacity(count);
    for part in inner.split(',') {
        out.push(number(part)?);
    }
    (out.len() == count).then_some(out)
}

fn round_half_up(v: f64) -> f64 {
    (v + 0.5 + INTERPOLATION_NOISE).floor()
}

fn byte(v: f64) -> u8 {
    (round_half_up(v) as i64).clamp(0, 255) as u8
}

fn trimmed_number(v: f64, decimals: usize) -> String {
    let scale = 10_f64.powi(decimals as i32);
    let mut r = round_half_up(v.abs() * scale) / scale;
    if v < 0.0 {
        r = -r;
    }
    if r == 0.0 {
        r = 0.0;
    }
    let mut out = format!("{r:.decimals$}");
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

fn to_hsl(r: f64, g: f64, b: f64) -> Hsl {
    let r = r / 255.0;
    let g = g / 255.0;
    let b = b / 255.0;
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
    out.h = if hi == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if hi == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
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
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

fn from_hsl(c: Hsl) -> [f64; 3] {
    if c.s == 0.0 {
        return [c.l * 255.0, c.l * 255.0, c.l * 255.0];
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

pub fn tag_spec(name: &str) -> Option<&'static TagSpec> {
    NAMES
        .iter()
        .find(|entry| entry.name == name)
        .map(|entry| &entry.spec)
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
            for (slot, val) in out.v.iter_mut().zip(vals) {
                *slot = val;
            }
            Some(out)
        }
    }
}

pub fn format(spec: &TagSpec, value: Value) -> String {
    let name = spec.key;
    match spec.kind {
        Kind::Number => format!("\\{name}{}", trimmed_number(value.v[0], 2)),
        Kind::Colour => format!(
            "\\{name}&H{:02X}{:02X}{:02X}&",
            byte(value.v[0]),
            byte(value.v[1]),
            byte(value.v[2])
        ),
        Kind::Alpha => format!("\\{name}&H{:02X}&", byte(value.v[0])),
        Kind::Point => format!(
            "\\{name}({},{})",
            trimmed_number(value.v[0], 2),
            trimmed_number(value.v[1], 2)
        ),
        Kind::Rect => format!(
            "\\{name}({},{},{},{})",
            trimmed_number(value.v[0], 0),
            trimmed_number(value.v[1], 0),
            trimmed_number(value.v[2], 0),
            trimmed_number(value.v[3], 0)
        ),
    }
}

pub fn lerp(spec: &TagSpec, from: Value, to: Value, t: f64, blend: Blend) -> Value {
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
        return Value::new([rgb[2], rgb[1], rgb[0], 0.0]);
    }
    let mut out = Value::default();
    for i in 0..4 {
        out.v[i] = from.v[i] + (to.v[i] - from.v[i]) * t;
    }
    out
}

pub fn style_default(spec: &TagSpec, style: &StyleValues) -> Option<Value> {
    let colour = |c: Colour| Value::colour(c.b as f64, c.g as f64, c.r as f64);
    let num = |text: &[u8], fallback: f64| {
        if text.is_empty() {
            Value::scalar(fallback)
        } else {
            let s = String::from_utf8_lossy(text);
            Value::scalar(number(&s).unwrap_or(0.0))
        }
    };
    match spec.key {
        "1c" => Some(colour(style.primary)),
        "2c" => Some(colour(style.secondary)),
        "3c" => Some(colour(style.outline)),
        "4c" => Some(colour(style.back)),
        "alpha" | "1a" => Some(Value::scalar(style.primary.a as f64)),
        "2a" => Some(Value::scalar(style.secondary.a as f64)),
        "3a" => Some(Value::scalar(style.outline.a as f64)),
        "4a" => Some(Value::scalar(style.back.a as f64)),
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
    let mut args = trimmed(args.strip_prefix('(')?.strip_suffix(')')?);
    let mut out = Drawing::default();
    if let Some(comma) = args.find(',') {
        let scale = number(&args[..comma])?;
        if scale < 1.0 || scale != scale.floor() {
            return None;
        }
        out.scale = scale as i32;
        args = &args[comma + 1..];
    }
    let bytes = args.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b' ' || c == b'\t' {
            i += 1;
        } else if matches!(c, b'm' | b'n' | b'l' | b'b' | b's' | b'p' | b'c') {
            out.shape.push(c as char);
            i += 1;
        } else {
            let start = if c == b'+' { i + 1 } else { i };
            let (v, len) = parse_f64_prefix(&args[start..])?;
            if out.shape.is_empty() {
                return None;
            }
            out.shape.push('#');
            out.numbers.push(v);
            i = start + len;
        }
    }
    (!out.numbers.is_empty()).then_some(out)
}

pub fn lerp_drawing(from: &Drawing, to: &Drawing, t: f64) -> Option<Drawing> {
    if from.shape != to.shape || from.scale != to.scale {
        return None;
    }
    let mut out = from.clone();
    for (slot, (&a, &b)) in out
        .numbers
        .iter_mut()
        .zip(from.numbers.iter().zip(&to.numbers))
    {
        *slot = a + (b - a) * t;
    }
    Some(out)
}

pub fn format_drawing(name: &str, drawing: &Drawing) -> String {
    let mut out = format!("\\{name}(");
    if drawing.scale > 0 {
        out.push_str(&drawing.scale.to_string());
        out.push(',');
    }
    let mut n = 0;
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
    let t = t.clamp(0.0, 1.0);
    if accel == 1.0 { t } else { t.exact_powf(accel) }
}

pub fn stop_at(t: f64, stops: usize) -> StopAt {
    if stops < 2 {
        return StopAt { index: 0, t: 0.0 };
    }
    let at = t.clamp(0.0, 1.0) * (stops - 1) as f64;
    let index = (at as usize).min(stops - 2);
    StopAt {
        index,
        t: at - index as f64,
    }
}
