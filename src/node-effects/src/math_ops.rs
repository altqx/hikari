use hikari_cmath_sys::ExactMaths;

/// One input port read by a `math.calculate` operation, with its Node panel display label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationInput {
    pub port: &'static str,
    pub label: &'static str,
}

/// Metadata for one `math.calculate` operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operation {
    pub name: &'static str,
    pub inputs: &'static [OperationInput],
    pub eased: bool,
}

const TWO: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "a",
    },
    OperationInput {
        port: "b",
        label: "b",
    },
];
const ONE: &[OperationInput] = &[OperationInput {
    port: "a",
    label: "a",
}];
const CLAMP: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "value",
    },
    OperationInput {
        port: "b",
        label: "low",
    },
    OperationInput {
        port: "c",
        label: "high",
    },
];
const LERP: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "a",
    },
    OperationInput {
        port: "b",
        label: "b",
    },
    OperationInput {
        port: "c",
        label: "t",
    },
];
const MAP_RANGE: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "value",
    },
    OperationInput {
        port: "b",
        label: "from low",
    },
    OperationInput {
        port: "c",
        label: "from high",
    },
    OperationInput {
        port: "d",
        label: "to low",
    },
    OperationInput {
        port: "e",
        label: "to high",
    },
];
const SNAP: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "value",
    },
    OperationInput {
        port: "b",
        label: "step",
    },
];
const ATAN2: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "y",
    },
    OperationInput {
        port: "b",
        label: "x",
    },
];
const POINTS: &[OperationInput] = &[
    OperationInput {
        port: "p",
        label: "from",
    },
    OperationInput {
        port: "q",
        label: "to",
    },
];
const WAVE: &[OperationInput] = &[
    OperationInput {
        port: "a",
        label: "phase",
    },
    OperationInput {
        port: "b",
        label: "low",
    },
    OperationInput {
        port: "c",
        label: "high",
    },
];
const EASE: &[OperationInput] = &[OperationInput {
    port: "a",
    label: "t",
}];

const fn op(name: &'static str, inputs: &'static [OperationInput], eased: bool) -> Operation {
    Operation {
        name,
        inputs,
        eased,
    }
}

const OPERATIONS: [Operation; 33] = [
    op("add", TWO, false),
    op("subtract", TWO, false),
    op("multiply", TWO, false),
    op("divide", TWO, false),
    op("modulo", TWO, false),
    op("power", TWO, false),
    op("minimum", TWO, false),
    op("maximum", TWO, false),
    op("floor", ONE, false),
    op("ceil", ONE, false),
    op("round", ONE, false),
    op("absolute", ONE, false),
    op("negate", ONE, false),
    op("sine", ONE, false),
    op("cosine", ONE, false),
    op("clamp", CLAMP, false),
    op("lerp", LERP, false),
    op("map_range", MAP_RANGE, false),
    op("snap", SNAP, false),
    op("sign", ONE, false),
    op("fraction", ONE, false),
    op("square_root", ONE, false),
    op("log", ONE, false),
    op("exp", ONE, false),
    op("tangent", ONE, false),
    op("atan2", ATAN2, false),
    op("distance", POINTS, false),
    op("angle", POINTS, false),
    op("wave_sine", WAVE, false),
    op("wave_triangle", WAVE, false),
    op("wave_square", WAVE, false),
    op("wave_saw", WAVE, false),
    op("ease", EASE, true),
];

/// Returns all 33 built-in `math.calculate` operations in catalogue order.
pub fn operations() -> &'static [Operation] {
    &OPERATIONS
}

/// Looks up one `math.calculate` operation by name.
pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|o| o.name == name)
}

/// 2D point operand for `distance` and `angle`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MathPoint {
    pub x: f64,
    pub y: f64,
}

/// Numeric and point operands passed to [`calculated`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Operands<'a> {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub p: MathPoint,
    pub q: MathPoint,
    pub ease: &'a str,
}

/// Result of [`calculated`], including optional domain warning (`square_root` of negative, `log` of `<= 0`).
#[derive(Debug, Clone, PartialEq)]
pub struct MathResult {
    pub value: f64,
    pub problem: Option<String>,
}

/// Lua 5.1 expression operands passed to [`lua_of`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LuaPoint {
    pub x: String,
    pub y: String,
}

/// Lua 5.1 expression operands for [`lua_of`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LuaOperands<'a> {
    pub a: String,
    pub b: String,
    pub c: String,
    pub d: String,
    pub e: String,
    pub p: LuaPoint,
    pub q: LuaPoint,
    pub ease: &'a str,
}

pub fn is_point_input(port: &str) -> bool {
    port == "p" || port == "q"
}

fn millionths(v: f64) -> f64 {
    (v * 1e6 + 0.5).floor() / 1e6
}

fn lua_millionths(expr: &str) -> String {
    format!("(math.floor({expr} * 1e6 + 0.5) / 1e6)")
}

fn degrees(radians: f64) -> f64 {
    radians * 180.0 / std::f64::consts::PI
}

fn wave_shape(op: &str, phase: f64) -> f64 {
    let f = phase - phase.floor();
    match op {
        "wave_sine" => millionths((1.0 - (f * 2.0 * std::f64::consts::PI).exact_cos()) / 2.0),
        "wave_triangle" => {
            if f < 0.5 {
                2.0 * f
            } else {
                2.0 - 2.0 * f
            }
        }
        "wave_square" => {
            if f < 0.5 {
                0.0
            } else {
                1.0
            }
        }
        _ => f,
    }
}

fn lua_wave_shape(op: &str) -> String {
    match op {
        "wave_sine" => lua_millionths("((1 - math.cos(f * 2 * math.pi)) / 2)"),
        "wave_triangle" => "(f < 0.5 and 2 * f or 2 - 2 * f)".to_owned(),
        "wave_square" => "(f < 0.5 and 0 or 1)".to_owned(),
        _ => "f".to_owned(),
    }
}

fn lua_call(params: &str, body: &str, args: &[&str]) -> String {
    format!("(function({params}) {body} end)({})", args.join(", "))
}

/// Evaluates quadratic easing (`linear`, `in`, `out`, `in_out`) clamped to `[0, 1]`.
pub fn eased(t: f64, ease: &str) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match ease {
        "in" => t * t,
        "out" => 1.0 - (1.0 - t) * (1.0 - t),
        "in_out" => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                1.0 - 2.0 * (1.0 - t) * (1.0 - t)
            }
        }
        _ => t,
    }
}

/// Emits a Lua 5.1 expression matching [`eased`].
pub fn lua_eased(t: &str, ease: &str) -> String {
    let curve = match ease {
        "in" => "t * t",
        "out" => "1 - (1 - t) * (1 - t)",
        "in_out" => "(t < 0.5 and 2 * t * t or 1 - 2 * (1 - t) * (1 - t))",
        _ => "t",
    };
    lua_call(
        "t",
        &format!("t = math.max(0, math.min(1, t)); return {curve}"),
        &[t],
    )
}

/// Evaluates one `math.calculate` operation deterministically.
pub fn calculated(op: &str, input: &Operands<'_>) -> MathResult {
    let (a, b, c) = (input.a, input.b, input.c);
    let ok = |value: f64| MathResult {
        value,
        problem: None,
    };
    match op {
        "add" => ok(a + b),
        "subtract" => ok(a - b),
        "multiply" => ok(a * b),
        "divide" => ok(a / b),
        "modulo" => ok(a - (a / b).floor() * b),
        "power" => ok(a.exact_powf(b)),
        "minimum" => ok(a.min(b)),
        "maximum" => ok(a.max(b)),
        "floor" => ok(a.floor()),
        "ceil" => ok(a.ceil()),
        "round" => ok((a + 0.5).floor()),
        "absolute" => ok(a.abs()),
        "sine" => ok(millionths((a * std::f64::consts::PI / 180.0).exact_sin())),
        "cosine" => ok(millionths((a * std::f64::consts::PI / 180.0).exact_cos())),
        "clamp" => ok(a.max(b).min(c)),
        "lerp" => ok(a + (b - a) * c),
        "map_range" => ok(input.d + (a - b) * (input.e - input.d) / (c - b)),
        "snap" => ok(if b > 0.0 {
            (a / b + 0.5).floor() * b
        } else {
            a
        }),
        "sign" => ok(if a > 0.0 {
            1.0
        } else if a < 0.0 {
            -1.0
        } else {
            0.0
        }),
        "fraction" => ok(a - a.floor()),
        "square_root" => {
            if a < 0.0 {
                MathResult {
                    value: 0.0,
                    problem: Some(
                        "takes the square root of a negative number, so it gives 0".to_owned(),
                    ),
                }
            } else {
                ok(a.sqrt())
            }
        }
        "log" => {
            if a <= 0.0 {
                MathResult {
                    value: 0.0,
                    problem: Some("takes the log of 0 or less, so it gives 0".to_owned()),
                }
            } else {
                ok(millionths(a.exact_ln()))
            }
        }
        "exp" => ok(millionths(a.exact_exp())),
        "tangent" => ok(millionths((a * std::f64::consts::PI / 180.0).exact_tan())),
        "atan2" => ok(millionths(degrees(a.exact_atan2(b)))),
        "distance" => {
            let dx = input.q.x - input.p.x;
            let dy = input.q.y - input.p.y;
            ok((dx * dx + dy * dy).sqrt())
        }
        "angle" => ok(millionths(degrees(
            (input.p.y - input.q.y).exact_atan2(input.q.x - input.p.x),
        ))),
        _ if op.starts_with("wave_") => ok(b + (c - b) * wave_shape(op, a)),
        "ease" => ok(eased(a, input.ease)),
        _ => ok(-a),
    }
}

/// Emits a Lua 5.1 expression producing the same doubles as [`calculated`].
pub fn lua_of(op: &str, input: &LuaOperands<'_>) -> String {
    let (a, b, c) = (&input.a, &input.b, &input.c);
    match op {
        "add" => format!("({a} + {b})"),
        "subtract" => format!("({a} - {b})"),
        "multiply" => format!("({a} * {b})"),
        "divide" => format!("({a} / {b})"),
        "modulo" => format!("({a} % {b})"),
        "power" => format!("({a} ^ {b})"),
        "minimum" => format!("math.min({a}, {b})"),
        "maximum" => format!("math.max({a}, {b})"),
        "floor" => format!("math.floor({a})"),
        "ceil" => format!("math.ceil({a})"),
        "round" => format!("math.floor({a} + 0.5)"),
        "absolute" => format!("math.abs({a})"),
        "sine" => lua_millionths(&format!("math.sin({a} * math.pi / 180)")),
        "cosine" => lua_millionths(&format!("math.cos({a} * math.pi / 180)")),
        "clamp" => format!("math.min(math.max({a}, {b}), {c})"),
        "lerp" => format!("({a} + ({b} - {a}) * {c})"),
        "map_range" => lua_call(
            "v, fl, fh, tl, th",
            "return tl + (v - fl) * (th - tl) / (fh - fl)",
            &[a, b, c, &input.d, &input.e],
        ),
        "snap" => lua_call(
            "v, s",
            "if s > 0 then return math.floor(v / s + 0.5) * s end return v",
            &[a, b],
        ),
        "sign" => lua_call(
            "v",
            "if v > 0 then return 1 elseif v < 0 then return -1 end return 0",
            &[a],
        ),
        "fraction" => lua_call("v", "return v - math.floor(v)", &[a]),
        "square_root" => lua_call("v", "if v < 0 then return 0 end return math.sqrt(v)", &[a]),
        "log" => lua_call(
            "v",
            &format!(
                "if v <= 0 then return 0 end return {}",
                lua_millionths("math.log(v)")
            ),
            &[a],
        ),
        "exp" => lua_millionths(&format!("math.exp({a})")),
        "tangent" => lua_millionths(&format!("math.tan({a} * math.pi / 180)")),
        "atan2" => lua_millionths(&format!("(math.atan2({a}, {b}) * 180 / math.pi)")),
        "distance" => {
            let dx = format!("({} - {})", input.q.x, input.p.x);
            let dy = format!("({} - {})", input.q.y, input.p.y);
            lua_call("dx, dy", "return math.sqrt(dx * dx + dy * dy)", &[&dx, &dy])
        }
        "angle" => lua_millionths(&format!(
            "(math.atan2({} - {}, {} - {}) * 180 / math.pi)",
            input.p.y, input.q.y, input.q.x, input.p.x
        )),
        _ if op.starts_with("wave_") => lua_call(
            "p, lo, hi",
            &format!(
                "local f = p - math.floor(p); return lo + (hi - lo) * {}",
                lua_wave_shape(op)
            ),
            &[a, b, c],
        ),
        "ease" => lua_eased(a, input.ease),
        _ => format!("(-{a})"),
    }
}
