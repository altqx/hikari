use std::f64::consts::PI;

use hikari_visual_tools::gradient::{
    self, LineIn, Mode, Problem, Spec, TagStops, by_char_text, by_line_text, mask_text,
    replace_tag, start_value, strip_shapes, strip_texts, strip_texts_from_stops,
};
use hikari_visual_tools::gradient_geometry::{
    MaskFrame, Point, Rect, Shape, as_rect, box_mask, clip_convex, format_shape, inset,
    inset_bands, linear_frame, parse_drawing, positive_region, rect_contour, ring_mask,
    signed_area, slab, star_mask, vignette_mask, wedge_mask, winding,
};
use hikari_visual_tools::style::{Colour, StyleValues};
use hikari_visual_tools::tag_lerp::{self as lerp, Blend, TagSpec, Value};

fn spec(name: &str) -> &'static TagSpec {
    lerp::tag_spec(name).expect("known tag spec")
}

fn colour(b: i32, g: i32, r: i32) -> Value {
    Value::colour(f64::from(b), f64::from(g), f64::from(r))
}

fn pt(x: f64, y: f64) -> Point {
    Point { x, y }
}

fn area(s: &Shape) -> f64 {
    signed_area(s).abs()
}

fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p.x - a.x) * dx + (p.y - a.y) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.x - (a.x + t * dx)).hypot(p.y - (a.y + t * dy))
}

fn boundary_distance(shape: &Shape, p: Point) -> f64 {
    let mut best = 1e18_f64;
    for c in shape {
        for i in 0..c.len() {
            best = best.min(segment_distance(p, c[i], c[(i + 1) % c.len()]));
        }
    }
    best
}

fn expect_bands_match_distance(drawn: &Shape, step: f64) {
    let spacing = 1.5_f64;
    let mut shape = drawn.clone();
    if signed_area(&shape) < 0.0 {
        for c in &mut shape {
            c.reverse();
        }
    }
    shape = positive_region(&shape);
    let bands = inset_bands(drawn, step, 512);
    assert!(!bands.is_empty());
    let (mut x1, mut y1, mut x2, mut y2) = (1e18_f64, 1e18_f64, -1e18_f64, -1e18_f64);
    for c in &shape {
        for &p in c {
            x1 = x1.min(p.x);
            y1 = y1.min(p.y);
            x2 = x2.max(p.x);
            y2 = y2.max(p.y);
        }
    }
    let mut checked = 0;
    let mut y = y1 - 3.0;
    while y <= y2 + 3.0 {
        let mut x = x1 - 3.0;
        while x <= x2 + 3.0 {
            let p = pt(x + 0.123, y + 0.317);
            let inside = winding(&shape, p) != 0;
            let d = boundary_distance(&shape, p);
            let in_band = if inside { d / step } else { -1.0 };
            if inside && (in_band - in_band.round()).abs() * step < 0.6 {
                x += spacing;
                continue;
            }
            let mut hits = 0;
            let mut which = -1_i32;
            for (b, band) in bands.iter().enumerate() {
                if winding(&band.shape, p) > 0 {
                    hits += 1;
                    which = b as i32;
                }
            }
            if !inside {
                assert_eq!(hits, 0, "outside sample {},{}", p.x, p.y);
                x += spacing;
                continue;
            }
            checked += 1;
            assert_eq!(hits, 1, "sample {},{} d={}", p.x, p.y, d);
            assert_eq!(
                which,
                in_band.floor() as i32,
                "sample {},{} d={}",
                p.x,
                p.y,
                d
            );
            x += spacing;
        }
        y += spacing;
    }
    assert!(checked > 20);
}

fn l_shape() -> Shape {
    vec![vec![
        pt(0.0, 0.0),
        pt(60.0, 0.0),
        pt(60.0, 20.0),
        pt(20.0, 20.0),
        pt(20.0, 80.0),
        pt(0.0, 80.0),
    ]]
}

fn c_shape() -> Shape {
    vec![vec![
        pt(0.0, 0.0),
        pt(70.0, 0.0),
        pt(70.0, 18.0),
        pt(18.0, 18.0),
        pt(18.0, 62.0),
        pt(70.0, 62.0),
        pt(70.0, 80.0),
        pt(0.0, 80.0),
    ]]
}

fn spiral() -> Shape {
    vec![vec![
        pt(0.0, 0.0),
        pt(100.0, 0.0),
        pt(100.0, 100.0),
        pt(24.0, 100.0),
        pt(24.0, 36.0),
        pt(64.0, 36.0),
        pt(64.0, 64.0),
        pt(52.0, 64.0),
        pt(52.0, 48.0),
        pt(36.0, 48.0),
        pt(36.0, 88.0),
        pt(88.0, 88.0),
        pt(88.0, 12.0),
        pt(12.0, 12.0),
        pt(12.0, 100.0),
        pt(0.0, 100.0),
    ]]
}

fn rect_spec() -> Spec {
    Spec {
        mode: Mode::Rect,
        tags: vec![TagStops {
            key: "1c".to_owned(),
            from: colour(0, 0, 255),
            to: colour(255, 0, 0),
        }],
        start: pt(0.0, 50.0),
        end: pt(100.0, 50.0),
        strip: 25.0,
        ..Spec::default()
    }
}

fn rect(x1: f64, y1: f64, x2: f64, y2: f64) -> Rect {
    Rect { x1, y1, x2, y2 }
}

fn line_in(text: &str, box_rect: Option<Rect>) -> LineIn {
    LineIn {
        text: text.to_owned(),
        style: StyleValues::default(),
        rect: box_rect,
    }
}

// parity: TagLerp.ParsesAndFormatsEachKind
#[test]
fn tag_lerp_parses_and_formats_each_kind() {
    let c = lerp::parse(spec("1c"), "&H00FF7F&").expect("parsed 1c");
    assert_eq!(lerp::format(spec("c"), c), "\\1c&H00FF7F&");
    assert_eq!(
        lerp::format(spec("1a"), lerp::parse(spec("1a"), "&H80&").unwrap()),
        "\\1a&H80&"
    );
    assert_eq!(
        lerp::format(spec("fscx"), lerp::parse(spec("fscx"), "102.500").unwrap()),
        "\\fscx102.5"
    );
    assert_eq!(
        lerp::format(
            spec("pos"),
            lerp::parse(spec("pos"), "(10.004,20)").unwrap()
        ),
        "\\pos(10,20)"
    );
    assert_eq!(
        lerp::format(
            spec("clip"),
            lerp::parse(spec("clip"), "(1.4,2.6,3,4)").unwrap()
        ),
        "\\clip(1,3,3,4)"
    );
    assert!(lerp::parse(spec("pos"), "(10)").is_none());
    assert!(lerp::parse(spec("bord"), "x").is_none());
    assert_eq!(lerp::tag_spec("fr").unwrap().key, "frz");
    assert!(lerp::tag_spec("q").is_none());
}

// parity: TagLerp.RoundsHalfUpAndBlendsInHsl
#[test]
fn tag_lerp_rounds_half_up_and_blends_in_hsl() {
    let mid = lerp::lerp(
        spec("1c"),
        colour(0, 0, 0),
        colour(255, 255, 255),
        0.5,
        Blend::Rgb,
    );
    assert_eq!(lerp::format(spec("1c"), mid), "\\1c&H808080&");
    assert_eq!(
        lerp::format(
            spec("1a"),
            lerp::lerp(
                spec("1a"),
                Value::scalar(0.0),
                Value::scalar(255.0),
                0.5,
                Blend::Rgb
            )
        ),
        "\\1a&H80&"
    );
    let hsl = lerp::lerp(
        spec("1c"),
        colour(0, 0, 255),
        colour(255, 0, 0),
        0.5,
        Blend::Hsl,
    );
    assert_eq!(lerp::format(spec("1c"), hsl), "\\1c&HFF00FF&");
}

// parity: TagLerp.StyleDefaultsAndStops
#[test]
fn tag_lerp_style_defaults_and_stops() {
    let style = StyleValues {
        primary: Colour {
            r: 255,
            g: 0,
            b: 0,
            a: 0,
        },
        scale_x: b"90".to_vec(),
        outline_width: b"2.5".to_vec(),
        ..StyleValues::default()
    };
    assert_eq!(
        lerp::format(spec("1c"), lerp::style_default(spec("1c"), &style).unwrap()),
        "\\1c&H0000FF&"
    );
    assert_eq!(
        lerp::style_default(spec("fscx"), &style).unwrap().v[0],
        90.0
    );
    assert_eq!(
        lerp::style_default(spec("xbord"), &style).unwrap().v[0],
        2.5
    );
    assert_eq!(lerp::style_default(spec("blur"), &style).unwrap().v[0], 0.0);
    assert!(lerp::style_default(spec("pos"), &style).is_none());
    let at = lerp::stop_at(0.75, 3);
    assert_eq!(at.index, 1);
    assert_eq!(at.t, 0.5);
    assert_eq!(lerp::stop_at(1.0, 3).index, 1);
    assert_eq!(lerp::stop_at(1.0, 3).t, 1.0);
    assert_eq!(lerp::accelerate(0.5, 2.0), 0.25);
}

// parity: TagLerpDrawing.ParsesLerpsAndFormatsPointByPoint
#[test]
fn tag_lerp_drawing_parses_lerps_and_formats_point_by_point() {
    let a = lerp::parse_drawing("(m 0 0 l 100 0 100 100)").unwrap();
    let b = lerp::parse_drawing("(m 10 0 l 110 0 110 100)").unwrap();
    assert_eq!(a.shape, "m##l####");
    let mid = lerp::lerp_drawing(&a, &b, 0.5).unwrap();
    assert_eq!(
        lerp::format_drawing("clip", &mid),
        "\\clip(m 5 0 l 105 0 105 100)"
    );
}

// parity: TagLerpDrawing.KeepsTheScaleAndRoundsToWholePoints
#[test]
fn tag_lerp_drawing_keeps_the_scale_and_rounds_to_whole_points() {
    let d = lerp::parse_drawing("(2,m 0 0 l 10.6 -3.2)").unwrap();
    assert_eq!(d.scale, 2);
    assert_eq!(
        lerp::format_drawing("iclip", &d),
        "\\iclip(2,m 0 0 l 11 -3)"
    );
}

// parity: TagLerpDrawing.RefusesDifferentShapesAndScales
#[test]
fn tag_lerp_drawing_refuses_different_shapes_and_scales() {
    let square = lerp::parse_drawing("(m 0 0 l 10 0 10 10)").unwrap();
    let triangle = lerp::parse_drawing("(m 0 0 l 10 0)").unwrap();
    let scaled = lerp::parse_drawing("(2,m 0 0 l 10 0 10 10)").unwrap();
    assert!(lerp::lerp_drawing(&square, &triangle, 0.5).is_none());
    assert!(lerp::lerp_drawing(&square, &scaled, 0.5).is_none());
    assert!(lerp::parse_drawing("(0,0,10,10)").is_none());
}

// parity: GradientGeometry.ClipConvexCutsAConcaveSubject
#[test]
fn gradient_geometry_clip_convex_cuts_a_concave_subject() {
    let cut = clip_convex(&l_shape(), &rect_contour(rect(10.0, 10.0, 50.0, 50.0)));
    assert!((area(&cut) - (40.0 * 10.0 + 10.0 * 30.0)).abs() < 1e-6);
    assert!(clip_convex(&l_shape(), &rect_contour(rect(200.0, 200.0, 210.0, 210.0))).is_empty());
}

// parity: GradientGeometry.LinearSlabsTileTheRegion
#[test]
fn gradient_geometry_linear_slabs_tile_the_region() {
    let region = vec![rect_contour(rect(0.0, 0.0, 100.0, 40.0))];
    let frame = linear_frame(pt(10.0, 20.0), pt(90.0, 20.0), 0.0).unwrap();
    let total = area(&slab(&region, frame, f64::NEG_INFINITY, 20.0))
        + area(&slab(&region, frame, 20.0, 40.0))
        + area(&slab(&region, frame, 40.0, f64::INFINITY));
    assert!((total - 4000.0).abs() < 1e-6);
    let r = as_rect(&slab(&region, frame, 20.0, 40.0)).unwrap();
    assert_eq!(r.x1, 30.0);
    assert_eq!(r.x2, 50.0);
    let skew = linear_frame(pt(10.0, 20.0), pt(90.0, 20.0), 30.0).unwrap();
    let piece = slab(&region, skew, 20.0, 40.0);
    assert!(as_rect(&piece).is_none());
    assert!((area(&piece) - 20.0 * 40.0).abs() < 1e-6);
    assert!(linear_frame(pt(1.0, 1.0), pt(1.0, 1.0), 0.0).is_none());
    assert!(linear_frame(pt(0.0, 0.0), pt(1.0, 0.0), 90.0).is_none());
}

// parity: GradientGeometry.PositiveRegionRemovesLoopsAndOverlaps
#[test]
fn gradient_geometry_positive_region_removes_loops_and_overlaps() {
    let bow_tie = vec![vec![
        pt(0.0, 0.0),
        pt(10.0, 10.0),
        pt(10.0, 0.0),
        pt(0.0, 10.0),
    ]];
    let kept = positive_region(&bow_tie);
    assert!((area(&kept) - 25.0).abs() < 1e-6);
    let both = vec![
        rect_contour(rect(0.0, 0.0, 10.0, 10.0)),
        rect_contour(rect(5.0, 5.0, 15.0, 15.0)),
    ];
    assert!((area(&positive_region(&both)) - 175.0).abs() < 1e-6);
}

// parity: GradientGeometry.InsetOfConvexAndHoledShapes
#[test]
fn gradient_geometry_inset_of_convex_and_holed_shapes() {
    assert!(
        (area(&inset(&vec![rect_contour(rect(0.0, 0.0, 40.0, 20.0))], 5.0)) - 30.0 * 10.0).abs()
            < 1e-6
    );
    assert!(inset(&vec![rect_contour(rect(0.0, 0.0, 40.0, 20.0))], 10.0).is_empty());
    let mut hole = rect_contour(rect(15.0, 15.0, 25.0, 25.0));
    hole.reverse();
    let frame = vec![rect_contour(rect(0.0, 0.0, 40.0, 40.0)), hole];
    let inside = inset(&frame, 2.0);
    let expected = 36.0 * 36.0 - (14.0 * 14.0 - (4.0 - PI) * 4.0);
    assert!((area(&inside) - expected).abs() < 0.5);
}

// parity: GradientGeometry.BandsFollowTheDistanceOnAnL
#[test]
fn gradient_geometry_bands_follow_the_distance_on_an_l() {
    for step in [3.0, 7.0, 11.0] {
        expect_bands_match_distance(&l_shape(), step);
    }
}

// parity: GradientGeometry.BandsFollowTheDistanceOnAC
#[test]
fn gradient_geometry_bands_follow_the_distance_on_a_c() {
    for step in [4.0, 9.0] {
        expect_bands_match_distance(&c_shape(), step);
    }
}

// parity: GradientGeometry.BandsFollowTheDistanceOnASpiral
#[test]
fn gradient_geometry_bands_follow_the_distance_on_a_spiral() {
    for step in [2.0, 5.0] {
        expect_bands_match_distance(&spiral(), step);
    }
}

// parity: GradientGeometry.BandsFollowTheDistanceOnSelfTouchingAndReversedClips
#[test]
fn gradient_geometry_bands_follow_the_distance_on_self_touching_and_reversed_clips() {
    let mut touching = vec![vec![
        pt(0.0, 0.0),
        pt(30.0, 0.0),
        pt(30.0, 30.0),
        pt(60.0, 30.0),
        pt(60.0, 60.0),
        pt(30.0, 60.0),
        pt(30.0, 30.0),
        pt(0.0, 30.0),
    ]];
    touching[0].reverse();
    expect_bands_match_distance(&touching, 4.0);
    let keyhole = vec![vec![
        pt(0.0, 0.0),
        pt(50.0, 0.0),
        pt(50.0, 50.0),
        pt(26.0, 50.0),
        pt(26.0, 20.0),
        pt(26.0, 50.0),
        pt(0.0, 50.0),
    ]];
    expect_bands_match_distance(&keyhole, 5.0);
}

// parity: GradientGeometry.ParsesAndFormatsDrawings
#[test]
fn gradient_geometry_parses_and_formats_drawings() {
    let s = parse_drawing("m 0 0 l 20 0 20 10 0 10 m 30 30 l 40 30 40 40", 1.0);
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].len(), 4);
    assert_eq!(
        format_shape(&s, 0),
        "m 0 0 l 20 0 20 10 0 10 m 30 30 l 40 30 40 40"
    );
    assert_eq!(
        parse_drawing("m 0 0 l 40 0 40 20", 2.0)[0][1],
        pt(20.0, 0.0)
    );
    let curve = parse_drawing("m 0 0 b 10 0 20 10 20 20 l 0 20", 1.0);
    assert!(curve[0].len() > 10);
}

// parity: GradientGeometry.PhosWedgeComb
#[test]
fn gradient_geometry_phos_wedge_comb() {
    assert_eq!(
        wedge_mask(
            MaskFrame {
                p1: pt(0.0, 100.0),
                p2: pt(40.0, 100.0),
                p3: pt(20.0, 80.0),
            },
            0.1,
            10.0
        ),
        "m 0 100 l 0 98 5 80 10 98 15 80 20 98 25 80 30 98 35 80 40 98 40 100"
    );
    assert_eq!(
        wedge_mask(
            MaskFrame {
                p1: pt(0.0, 0.0),
                p2: pt(0.0, 0.0),
                p3: pt(5.0, 5.0),
            },
            0.1,
            10.0
        ),
        ""
    );
    assert_eq!(
        wedge_mask(
            MaskFrame {
                p1: pt(0.0, 100.0),
                p2: pt(10.0, 100.0),
                p3: pt(5.0, 80.0),
            },
            4.0,
            10.0
        ),
        "m 0 100 l 0 80 5 80 10 80 10 100"
    );
}

// parity: GradientGeometry.PhosBoxRingStarVignette
#[test]
fn gradient_geometry_phos_box_ring_star_vignette() {
    assert_eq!(
        box_mask(
            MaskFrame {
                p1: pt(0.0, 0.0),
                p2: pt(10.0, 0.0),
                p3: pt(0.0, 20.0),
            },
            10.0
        ),
        "m 0 0 l 10 0 10 6.667 0 6.667 m 0 10 l 10 10 10 13.333 0 13.333"
    );
    let ring = ring_mask(pt(0.0, 0.0), pt(40.0, 0.0), 10.0);
    assert!(ring.starts_with("m 26.667 0 b"));
    assert!(ring.contains("m 33.333 0 b"));
    assert!(ring.contains("m 30 0 b"));
    assert!(ring_mask(pt(0.0, 0.0), pt(40.0, 0.0), 20.0).starts_with("m 30 0 b"));
    let star = star_mask(pt(0.0, 0.0), pt(20.0, 0.0), 4, 0.5);
    assert!(star.starts_with("m 15 0 l "));
    assert_eq!(
        star.bytes().filter(|&b| b == b' ').count() + 1,
        1 + 2 + 1 + 7 * 2
    );
    assert!(!vignette_mask(pt(0.0, 0.0), pt(40.0, 20.0), 10.0, 0.3).is_empty());
    assert_eq!(vignette_mask(pt(0.0, 0.0), pt(0.0, 0.0), 10.0, 0.0), "");
}

// parity: GradientPlan.RectStripsCoverTheBoxWithEndsOpen
#[test]
fn gradient_plan_rect_strips_cover_the_box_with_ends_open() {
    let line = line_in(
        "{\\pos(50,50)\\1c&H00FF00&}Text",
        Some(rect(10.0, 30.0, 90.0, 70.0)),
    );
    let out = strip_texts(&rect_spec(), &line).unwrap();
    assert_eq!(out.len(), 4);
    assert_eq!(out[0], "{\\pos(50,50)\\1c&H0000FF&\\clip(10,30,25,70)}Text");
    assert_eq!(out[1], "{\\pos(50,50)\\1c&H5500AA&\\clip(25,30,50,70)}Text");
    assert_eq!(out[2], "{\\pos(50,50)\\1c&HAA0055&\\clip(50,30,75,70)}Text");
    assert_eq!(out[3], "{\\pos(50,50)\\1c&HFF0000&\\clip(75,30,90,70)}Text");
}

// parity: GradientPlan.RectSnapsToTheLongerAxisAndKeepsARectClip
#[test]
fn gradient_plan_rect_snaps_to_the_longer_axis_and_keeps_a_rect_clip() {
    let mut s = rect_spec();
    s.start = pt(50.0, 0.0);
    s.end = pt(52.0, 40.0);
    s.strip = 20.0;
    let line = line_in("{\\clip(0,10,100,30)}A{\\1c&H00FF00&}B", None);
    let out = strip_texts(&s, &line).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(out[0], "{\\1c&H0000FF&\\clip(0,10,100,20)}AB");
    assert_eq!(out[1], "{\\1c&HFF0000&\\clip(0,20,100,30)}AB");
}

// parity: GradientPlan.MergeJoinsEqualStrips
#[test]
fn gradient_plan_merge_joins_equal_strips() {
    let mut s = rect_spec();
    s.tags = vec![TagStops {
        key: "bord".to_owned(),
        from: Value::scalar(2.0),
        to: Value::scalar(2.004),
    }];
    let line = line_in("Text", Some(rect(0.0, 0.0, 100.0, 10.0)));
    let merged = strip_texts(&s, &line).unwrap();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0], "{\\bord2\\clip(0,0,100,10)}Text");
    s.merge = false;
    assert_eq!(strip_texts(&s, &line).unwrap().len(), 4);
}

// parity: GradientPlan.RotatedStripsAreVectorClipsCutToTheLinesClip
#[test]
fn gradient_plan_rotated_strips_are_vector_clips_cut_to_the_lines_clip() {
    let mut s = rect_spec();
    s.mode = Mode::Rotated;
    s.start = pt(0.0, 0.0);
    s.end = pt(40.0, 40.0);
    s.strip = 20.0;
    s.overlap = 1.0;
    let line = line_in("{\\clip(m 0 0 l 40 0 40 40 0 40)}T", None);
    let shapes = strip_shapes(&s, &line).unwrap();
    assert_eq!(shapes.len(), 3);
    let total: f64 = shapes.iter().map(area).sum();
    assert!(total > 1600.0);
    assert!(total < 1600.0 + 2.0 * 60.0);
    let out = strip_texts(&s, &line).unwrap();
    assert!(out[0].contains("\\clip(m "));
    assert!(!out[0].contains("\\clip(m 0 0 l 40 0"));
}

// parity: GradientPlan.StripsRefuseWhatTheyCannotDo
#[test]
fn gradient_plan_strips_refuse_what_they_cannot_do() {
    let mut s = rect_spec();
    assert_eq!(
        strip_texts(&s, &line_in("Text", None)).unwrap_err(),
        Problem::NoArea
    );
    assert_eq!(
        strip_texts(
            &s,
            &line_in("{\\iclip(0,0,5,5)}T", Some(rect(0.0, 0.0, 9.0, 9.0)))
        )
        .unwrap_err(),
        Problem::InverseClip
    );
    s.end = s.start;
    assert_eq!(
        strip_texts(&s, &line_in("T", Some(rect(0.0, 0.0, 9.0, 9.0)))).unwrap_err(),
        Problem::NoLength
    );
    s = rect_spec();
    s.tags.clear();
    assert_eq!(
        strip_texts(&s, &line_in("T", Some(rect(0.0, 0.0, 9.0, 9.0)))).unwrap_err(),
        Problem::NoTags
    );
    s = rect_spec();
    s.mode = Mode::ClipEdge;
    assert_eq!(
        strip_texts(&s, &line_in("T", Some(rect(0.0, 0.0, 9.0, 9.0)))).unwrap_err(),
        Problem::NeedsClip
    );
}

// parity: GradientPlan.StripsAlongARectClip
#[test]
fn gradient_plan_strips_along_a_rect_clip() {
    let mut s = rect_spec();
    s.mode = Mode::ClipEdge;
    s.strip = 5.0;
    let line = line_in("{\\clip(0,0,40,20)}T", None);
    let out = strip_texts(&s, &line).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(
        out[0],
        "{\\1c&H0000FF&\\clip(m 0 0 l 40 0 40 20 0 20 m 5 15 l 35 15 35 5 5 5)}T"
    );
    assert_eq!(out[1], "{\\1c&HFF0000&\\clip(m 5 5 l 35 5 35 15 5 15)}T");
}

// parity: GradientPlan.PickedLinesGradeEachBlockBetweenStops
#[test]
fn gradient_plan_picked_lines_grade_each_block_between_stops() {
    let mut s = rect_spec();
    s.picked_lines = true;
    s.strip = 50.0;
    s.end = pt(100.0, 50.0);
    let style = StyleValues {
        primary: Colour {
            r: 255,
            g: 255,
            b: 255,
            a: 0,
        },
        ..StyleValues::default()
    };
    let stops = vec![
        LineIn {
            text: "{\\pos(10,10)}A{\\3c&H000000&}B".to_owned(),
            style: style.clone(),
            rect: Some(rect(0.0, 0.0, 100.0, 20.0)),
        },
        LineIn {
            text: "{\\pos(30,10)\\1c&H000000&}A{\\3c&HFFFFFF&}B".to_owned(),
            style: style.clone(),
            rect: Some(rect(0.0, 0.0, 100.0, 20.0)),
        },
    ];
    let out = strip_texts_from_stops(&s, &stops).unwrap();
    assert_eq!(out.len(), 2);
    assert_eq!(
        out[0],
        "{\\pos(10,10)\\1c&HFFFFFF&\\clip(0,0,50,20)}A{\\3c&H000000&}B"
    );
    assert_eq!(
        out[1],
        "{\\pos(30,10)\\1c&H000000&\\clip(50,0,100,20)}A{\\3c&HFFFFFF&}B"
    );
    assert_eq!(
        strip_texts_from_stops(&s, &stops[..1]).unwrap_err(),
        Problem::TooFewStops
    );
    let different = vec![
        stops[0].clone(),
        LineIn {
            text: "X".to_owned(),
            style,
            rect: Some(rect(0.0, 0.0, 1.0, 1.0)),
        },
    ];
    assert_eq!(
        strip_texts_from_stops(&s, &different).unwrap_err(),
        Problem::StopsDiffer
    );
    let same = vec![stops[0].clone(), stops[0].clone()];
    assert_eq!(
        strip_texts_from_stops(&s, &same).unwrap_err(),
        Problem::NothingDiffers
    );
}

// parity: GradientPlan.ByCharacterByCountAndByWidth
#[test]
fn gradient_plan_by_character_by_count_and_by_width() {
    let mut s = Spec {
        mode: Mode::ByChar,
        tags: vec![TagStops {
            key: "1c".to_owned(),
            from: colour(0, 0, 0),
            to: colour(0, 0, 255),
        }],
        measured: false,
        ..Spec::default()
    };
    let line = line_in("{\\b1}Ab c\\Nd", None);
    let by_count = by_char_text(&s, &line, None).unwrap();
    assert_eq!(
        by_count,
        "{\\b1\\1c&H000000&}A{\\1c&H000040&}b {\\1c&H0000BF&}c\\N{\\1c&H0000FF&}d"
    );
    s.measured = true;
    let width = |text: &str| -> Option<f64> {
        let w: f64 = text
            .bytes()
            .map(|c| if c == b'c' { 50.0 } else { 10.0 })
            .sum();
        Some(w)
    };
    let by_width = by_char_text(&s, &line, Some(&width)).unwrap();
    assert_eq!(
        by_width,
        "{\\b1\\1c&H000000&}A{\\1c&H000020&}b {\\1c&H00009F&}c\\N{\\1c&H0000FF&}d"
    );
    assert_eq!(
        by_char_text(&s, &line_in("{\\b1}", None), None).unwrap_err(),
        Problem::NoText
    );
}

// parity: GradientPlan.ByCharacterTakesInlineValuesAsStops
#[test]
fn gradient_plan_by_character_takes_inline_values_as_stops() {
    let s = Spec {
        mode: Mode::ByChar,
        tags: vec![TagStops {
            key: "1c".to_owned(),
            from: colour(0, 0, 0),
            to: colour(0, 0, 0),
        }],
        measured: false,
        ..Spec::default()
    };
    let out = by_char_text(&s, &line_in("abc{\\c&H0000FF&}def", None), None).unwrap();
    assert_eq!(
        out,
        "{\\1c&H000000&}a{\\1c&H000055&}b{\\1c&H0000AA&}c{\\1c&H0000FF&}d{\\1c&H000080&}e{\\1c&H000000&}f"
    );
}

// parity: GradientPlan.ByCharacterKeepsThaiClustersWhole
#[test]
fn gradient_plan_by_character_keeps_thai_clusters_whole() {
    let s = Spec {
        mode: Mode::ByChar,
        tags: vec![TagStops {
            key: "bord".to_owned(),
            from: Value::scalar(0.0),
            to: Value::scalar(2.0),
        }],
        measured: false,
        ..Spec::default()
    };
    let out = by_char_text(&s, &line_in("กีข", None), None).unwrap();
    assert_eq!(out, "{\\bord0}กี{\\bord2}ข");
}

// parity: GradientPlan.ByLineSetsEachLinesValue
#[test]
fn gradient_plan_by_line_sets_each_lines_value() {
    let s = Spec {
        mode: Mode::ByLine,
        tags: vec![TagStops {
            key: "fscx".to_owned(),
            from: Value::scalar(100.0),
            to: Value::scalar(200.0),
        }],
        ..Spec::default()
    };
    assert_eq!(
        by_line_text(&s, &line_in("{\\fscx80}a{\\fscx90}b", None), 1, 3).unwrap(),
        "{\\fscx150}ab"
    );
    assert_eq!(
        by_line_text(&s, &line_in("x", None), 0, 1).unwrap(),
        "{\\fscx100}x"
    );
}

// parity: GradientPlan.MaskReplacesTheTextWithTheDrawing
#[test]
fn gradient_plan_mask_replaces_the_text_with_the_drawing() {
    let mut s = Spec {
        mode: Mode::Wedge,
        mask: MaskFrame {
            p1: pt(0.0, 100.0),
            p2: pt(40.0, 100.0),
            p3: pt(20.0, 80.0),
        },
        spacing: 10.0,
        ..Spec::default()
    };
    let out = mask_text(
        &s,
        &line_in(
            "{\\frz5\\pos(1,2)\\clip(m 0 0 l 1 0 1 1)\\1c&H0000FF&\\bord3}Sign{\\i1}",
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        out,
        "{\\frz5\\1c&H0000FF&\\an7\\pos(0,0)\\fscx100\\fscy100\\bord0\\shad0\\p1}m 0 100 l 0 98 5 80 10 98 15 80 20 98 25 80 30 98 35 80 40 98 40 100"
    );
    s.mask = MaskFrame::default();
    assert_eq!(
        mask_text(&s, &line_in("x", None)).unwrap_err(),
        Problem::NoLength
    );
}

// parity: GradientPlan.ReplaceTagLeavesTransformsAlone
#[test]
fn gradient_plan_replace_tag_leaves_transforms_alone() {
    assert_eq!(
        replace_tag("{\\1c&H0&\\t(\\1c&HFF&)}a{\\c&H1&}b", "1c", "\\1c&H00FF00&"),
        "{\\t(\\1c&HFF&)\\1c&H00FF00&}ab"
    );
    let style = StyleValues {
        outline: Colour {
            r: 0,
            g: 0,
            b: 255,
            a: 0,
        },
        ..StyleValues::default()
    };
    assert_eq!(
        lerp::format(spec("3c"), start_value("{\\bord2}a", "3c", &style).unwrap()),
        "\\3c&HFF0000&"
    );
    assert_eq!(
        start_value("{\\3c&H00FF00&}a", "3c", &style).unwrap().v[1],
        255.0
    );
    let _ = gradient::Mode::Rect;
}

#[test]
fn gradient_rejects_non_finite_and_bounds_huge_strip_and_mask_counts() {
    let line = line_in(
        "{\\clip(0,0,100,100)}abc",
        Some(rect(0.0, 0.0, 100.0, 100.0)),
    );
    let nan_linear = Spec {
        mode: Mode::Rect,
        start: pt(0.0, 0.0),
        end: pt(100.0, 0.0),
        strip: f64::NAN,
        ..Spec::default()
    };
    assert_eq!(
        strip_shapes(&nan_linear, &line).unwrap_err(),
        Problem::NoLength
    );

    let inf_edge = Spec {
        mode: Mode::ClipEdge,
        strip: f64::INFINITY,
        ..Spec::default()
    };
    assert_eq!(
        strip_shapes(&inf_edge, &line).unwrap_err(),
        Problem::NoLength
    );

    let overflow_strip = Spec {
        mode: Mode::Rect,
        start: pt(0.0, 0.0),
        end: pt(100.0, 0.0),
        strip: f64::MIN_POSITIVE,
        ..Spec::default()
    };
    assert_eq!(
        strip_shapes(&overflow_strip, &line).unwrap_err(),
        Problem::NoLength
    );

    let tiny_strip = Spec {
        mode: Mode::Rect,
        start: pt(0.0, 0.0),
        end: pt(100.0, 0.0),
        strip: 1e-300,
        merge: true,
        tags: vec![TagStops {
            key: "1c".to_owned(),
            from: Value::scalar(0.0),
            to: Value::scalar(0.0),
        }],
        ..Spec::default()
    };
    let bounded = strip_shapes(&tiny_strip, &line).unwrap();
    assert!(!bounded.is_empty() && bounded.len() <= 8_192);

    let frame = MaskFrame {
        p1: pt(0.0, 100.0),
        p2: pt(100.0, 100.0),
        p3: pt(50.0, 0.0),
    };
    assert!(wedge_mask(frame, f64::NAN, 10.0).is_empty());
    assert!(wedge_mask(frame, 0.2, f64::NAN).is_empty());
    assert!(box_mask(frame, f64::NAN).is_empty());
    assert!(ring_mask(pt(0.0, 0.0), pt(100.0, 0.0), f64::NAN).is_empty());
    assert!(star_mask(pt(0.0, 0.0), pt(100.0, 0.0), 5, f64::NAN).is_empty());
    assert!(vignette_mask(pt(0.0, 0.0), pt(100.0, 100.0), f64::NAN, 0.2).is_empty());

    assert!(!wedge_mask(frame, 0.2, 1e-12).is_empty());
    assert!(!box_mask(frame, 1e-12).is_empty());
    assert!(!ring_mask(pt(0.0, 0.0), pt(100.0, 0.0), 1e-12).is_empty());
    assert!(!star_mask(pt(0.0, 0.0), pt(100.0, 0.0), i32::MAX, 0.5).is_empty());
}

#[test]
fn by_char_text_filters_unknown_tag_keys_without_panicking() {
    let line = line_in("abc", None);
    let only_unknown = Spec {
        tags: vec![TagStops {
            key: "not_a_real_tag".to_owned(),
            from: Value::scalar(0.0),
            to: Value::scalar(10.0),
        }],
        ..Spec::default()
    };
    assert_eq!(
        by_char_text(&only_unknown, &line, None).unwrap_err(),
        Problem::NoTags
    );

    let mixed = Spec {
        tags: vec![
            TagStops {
                key: "not_a_real_tag".to_owned(),
                from: Value::scalar(0.0),
                to: Value::scalar(10.0),
            },
            TagStops {
                key: "bord".to_owned(),
                from: Value::scalar(1.0),
                to: Value::scalar(3.0),
            },
        ],
        ..Spec::default()
    };
    let out = by_char_text(&mixed, &line, None).unwrap();
    assert!(out.contains("\\bord1"));
    assert!(out.contains("\\bord3"));
}
