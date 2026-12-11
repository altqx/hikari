use hikari_shape::yutils::{self, Matrix, OutlineMode};
use hikari_shape::{
    CombineOp, JoinType, Point, combine, offset, read_drawing, shifted, write_drawing,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Default)]
struct Golden {
    head: Vec<String>,
    input: String,
    error: bool,
    out: Vec<String>,
}

fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut r = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'n' {
                r.push('\n');
            } else {
                r.push(bytes[i + 1] as char);
            }
            i += 2;
        } else {
            let ch = s[i..].chars().next().unwrap();
            r.push(ch);
            i += ch.len_utf8();
        }
    }
    r
}

fn goldens() -> &'static [Golden] {
    static ALL: OnceLock<Vec<Golden>> = OnceLock::new();
    ALL.get_or_init(|| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/shape-kernel/yutils-goldens.txt");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let mut all = Vec::new();
        let mut g = Golden::default();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("case ") {
                g = Golden {
                    head: rest.split_whitespace().map(str::to_owned).collect(),
                    ..Golden::default()
                };
            } else if let Some(rest) = line.strip_prefix("in ") {
                g.input = unescape(rest);
            } else if line == "error" {
                g.error = true;
            } else if let Some(rest) = line.strip_prefix("out ") {
                g.out.push(unescape(rest));
            } else if line == "end" {
                all.push(std::mem::take(&mut g));
            }
        }
        all
    })
}

fn number(s: &str) -> f64 {
    s.parse::<f64>().unwrap_or(0.0)
}

fn numbers(s: &str) -> Vec<f64> {
    s.split_whitespace().map(number).collect()
}

fn label(g: &Golden) -> String {
    let preview: String = g.input.chars().take(80).collect();
    format!("{} on \"{preview}\"", g.head.join(" "))
}

fn expect_text(g: &Golden, native: Option<String>) {
    if g.error {
        assert!(native.is_none(), "expected None for {}", label(g));
        return;
    }
    let got = native.unwrap_or_else(|| panic!("expected Some for {}", label(g)));
    assert_eq!(g.out.len(), 1, "{}", label(g));
    assert_eq!(got, g.out[0], "{}", label(g));
}

// parity: ShapeKernelYutils.GoldensCoverEveryRoutedFunction
#[test]
fn yutils_goldens_cover_every_routed_function() {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for g in goldens() {
        *counts.entry(g.head[0].as_str()).or_default() += 1;
    }
    for name in [
        "bounding",
        "flatten",
        "move",
        "transform",
        "to_outline",
        "to_pixels",
    ] {
        assert!(
            counts.get(name).copied().unwrap_or(0) >= 60,
            "missing goldens for {name}"
        );
    }
}

// parity: ShapeKernelYutils.BoundingMatchesTheLua
#[test]
fn yutils_bounding_matches_the_lua() {
    for g in goldens() {
        if g.head[0] != "bounding" {
            continue;
        }
        let native = yutils::bounding(&g.input).unwrap_or_else(|| panic!("{}", label(g)));
        assert_eq!(g.out.len(), 1);
        if g.out[0] == "nil" {
            assert!(native.bounds.is_none(), "{}", label(g));
            continue;
        }
        let b = native.bounds.unwrap_or_else(|| panic!("{}", label(g)));
        let v = numbers(&g.out[0]);
        assert_eq!(b.x0, v[0], "{}", label(g));
        assert_eq!(b.y0, v[1], "{}", label(g));
        assert_eq!(b.x1, v[2], "{}", label(g));
        assert_eq!(b.y1, v[3], "{}", label(g));
    }
}

// parity: ShapeKernelYutils.FlattenMatchesTheLuaToTheByte
#[test]
fn yutils_flatten_matches_the_lua_to_the_byte() {
    for g in goldens() {
        if g.head[0] == "flatten" {
            expect_text(g, yutils::flatten(&g.input, number(&g.head[1])));
        }
    }
}

// parity: ShapeKernelYutils.MoveMatchesTheLuaToTheByte
#[test]
fn yutils_move_matches_the_lua_to_the_byte() {
    for g in goldens() {
        if g.head[0] == "move" {
            expect_text(
                g,
                yutils::move_shape(&g.input, number(&g.head[1]), number(&g.head[2])),
            );
        }
    }
}

// parity: ShapeKernelYutils.TransformMatchesTheLuaToTheByte
#[test]
fn yutils_transform_matches_the_lua_to_the_byte() {
    for g in goldens() {
        if g.head[0] != "transform" {
            continue;
        }
        let mut m: Matrix = [0.0; 16];
        for (i, slot) in m.iter_mut().enumerate() {
            *slot = number(&g.head[i + 1]);
        }
        expect_text(g, yutils::transform(&g.input, &m));
    }
}

// parity: ShapeKernelYutils.ToOutlineMatchesTheLuaToTheByte
#[test]
fn yutils_to_outline_matches_the_lua_to_the_byte() {
    for g in goldens() {
        if g.head[0] != "to_outline" {
            continue;
        }
        let wy = if g.head[2] == "-" {
            None
        } else {
            Some(number(&g.head[2]))
        };
        let mode = match g.head[3].as_str() {
            "miter" => OutlineMode::Miter,
            "bevel" => OutlineMode::Bevel,
            _ => OutlineMode::Round,
        };
        expect_text(
            g,
            yutils::to_outline(&g.input, number(&g.head[1]), wy, mode),
        );
    }
}

// parity: ShapeKernelYutils.ToPixelsMatchesTheLuaCoverage
#[test]
fn yutils_to_pixels_matches_the_lua_coverage() {
    for g in goldens() {
        if g.head[0] != "to_pixels" {
            continue;
        }
        let native = yutils::to_pixels(&g.input);
        if g.error {
            assert!(native.is_none(), "{}", label(g));
            continue;
        }
        let pixels = native.unwrap_or_else(|| panic!("{}", label(g)));
        assert_eq!(pixels.len(), g.out.len(), "{}", label(g));
        for (i, (px, line)) in pixels.iter().zip(&g.out).enumerate() {
            let v = numbers(line);
            assert_eq!(px.alpha, v[0], "{} pixel {i}", label(g));
            assert_eq!(px.x, v[1], "{} pixel {i}", label(g));
            assert_eq!(px.y, v[2], "{} pixel {i}", label(g));
        }
    }
}

// parity: ShapeKernelYutils.LeavesNumbersLuaReadsDifferentlyToTheLua
#[test]
fn yutils_leaves_numbers_lua_reads_differently_to_the_lua() {
    assert!(yutils::flatten("m 0x10 0 b 1 2 3 4 5 6", 1.0).is_none());
    assert!(yutils::bounding("m 1e3 0 l 5 5").is_none());
    assert!(yutils::move_shape("m inf 0 l 5 5", 1.0, 1.0).is_none());
    assert!(yutils::move_shape("m -0 0 l 5 5", 1.0, 1.0).is_none());
    assert!(yutils::move_shape("m +1 0 l 5 5", 1.0, 1.0).is_none());
    assert_eq!(
        yutils::move_shape("m 1 2 l 3 4", 1.0, 1.0).as_deref(),
        Some("m 2 3 l 4 5")
    );
}

// parity: ShapeKernelGeometry.ReadsLinesCurvesAndSplines
#[test]
fn geometry_reads_lines_curves_and_splines() {
    let square = read_drawing(b"m 0 0 l 10 0 10 10 0 10", 0.25);
    assert_eq!(square.len(), 1);
    assert_eq!(square[0].len(), 4);
    let curve = read_drawing(b"m 0 0 b 0 -10 10 -10 10 0", 0.1);
    assert_eq!(curve.len(), 1);
    assert!(curve[0].len() > 4);
    assert_eq!(curve[0].last(), Some(&Point { x: 10.0, y: 0.0 }));
    let spline = read_drawing(b"m 0 0 s 10 0 10 10 0 10 c", 0.25);
    assert_eq!(spline.len(), 1);
    assert!(spline[0].len() > 4);
    assert!(read_drawing(b"l 5 5 10 10", 0.25).is_empty());
}

fn area(contours: &[Vec<Point>]) -> f64 {
    let mut a = 0.0;
    for c in contours {
        for i in 0..c.len() {
            let p = c[i];
            let q = c[(i + 1) % c.len()];
            a += p.x * q.y - q.x * p.y;
        }
    }
    a.abs() / 2.0
}

// parity: ShapeKernelGeometry.CombinesTwoSquares
#[test]
fn geometry_combines_two_squares() {
    let a = read_drawing(b"m 0 0 l 10 0 10 10 0 10", 0.25);
    let b = read_drawing(b"m 5 5 l 15 5 15 15 5 15", 0.25);
    assert!((area(&combine(&a, &b, CombineOp::Unite)) - 175.0).abs() < 1e-6);
    assert!((area(&combine(&a, &b, CombineOp::Intersect)) - 25.0).abs() < 1e-6);
    assert!((area(&combine(&a, &b, CombineOp::Subtract)) - 75.0).abs() < 1e-6);
    let x = combine(&a, &b, CombineOp::Exclude);
    assert_eq!(x.len(), 2);
    let sum: f64 = x.iter().map(|c| area(std::slice::from_ref(c))).sum();
    assert!((sum - 150.0).abs() < 1e-6);
}

// parity: ShapeKernelGeometry.OffsetsGrowAndShrink
#[test]
fn geometry_offsets_grow_and_shrink() {
    let square = read_drawing(b"m 0 0 l 10 0 10 10 0 10", 0.25);
    assert!((area(&offset(&square, 2.0, JoinType::Miter, 2.0)) - 196.0).abs() < 1e-6);
    assert!((area(&offset(&square, -2.0, JoinType::Miter, 2.0)) - 36.0).abs() < 1e-6);
    let round = area(&offset(&square, 2.0, JoinType::Round, 2.0));
    assert!((round - (100.0 + 80.0 + 4.0 * std::f64::consts::PI)).abs() < 0.5);
    assert!(offset(&square, -6.0, JoinType::Round, 2.0).is_empty());
    let sq = area(&offset(&square, 2.0, JoinType::Square, 2.0));
    assert!(sq > 180.0 && sq < 196.0);
}

// parity: ShapeKernelGeometry.WritesShortDrawings
#[test]
fn geometry_writes_short_drawings() {
    assert_eq!(
        write_drawing(
            &[vec![
                Point { x: 0.0, y: 0.0 },
                Point { x: 10.5, y: 0.0 },
                Point {
                    x: 10.125,
                    y: -0.0001
                }
            ]],
            2
        ),
        "m 0 0 l 10.5 0 10.13 0"
    );
    assert_eq!(
        write_drawing(
            &shifted(
                vec![vec![Point { x: 1.0, y: 1.0 }, Point { x: 2.0, y: 2.0 }]],
                1.0,
                -1.0
            ),
            2
        ),
        "m 2 0 l 3 1"
    );
}
