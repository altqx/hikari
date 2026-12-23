use hikari_visual_tools::gradient::{
    LineIn, Mode, Problem, Spec, TagStops, by_char_text, strip_shapes, strips,
};
use hikari_visual_tools::gradient_geometry::{
    MaskFrame, Point, Rect, Shape, as_rect, box_mask, linear_frame, positive_region, rect_contour,
    ring_mask, signed_area, slab, star_mask, vignette_mask, wedge_mask,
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

#[test]
fn tag_lerp_drawing_keeps_the_scale_and_rounds_to_whole_points() {
    let d = lerp::parse_drawing("(2,m 0 0 l 10.6 -3.2)").unwrap();
    assert_eq!(d.scale, 2);
    assert_eq!(
        lerp::format_drawing("iclip", &d),
        "\\iclip(2,m 0 0 l 11 -3)"
    );
}

#[test]
fn tag_lerp_drawing_refuses_different_shapes_and_scales() {
    let square = lerp::parse_drawing("(m 0 0 l 10 0 10 10)").unwrap();
    let triangle = lerp::parse_drawing("(m 0 0 l 10 0)").unwrap();
    let scaled = lerp::parse_drawing("(2,m 0 0 l 10 0 10 10)").unwrap();
    assert!(lerp::lerp_drawing(&square, &triangle, 0.5).is_none());
    assert!(lerp::lerp_drawing(&square, &scaled, 0.5).is_none());
    assert!(lerp::parse_drawing("(0,0,10,10)").is_none());
}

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

#[test]
fn strips_cover_the_gradients_way_from_end_to_end() {
    let clipped = "{\\clip(m 0 0 l 100 0 100 100 0 100)}abc";
    let line = line_in(clipped, Some(rect(0.0, 0.0, 100.0, 100.0)));
    for mode in [Mode::Rect, Mode::Rotated, Mode::Skew, Mode::ClipEdge] {
        let spec = Spec {
            mode,
            start: pt(0.0, 0.0),
            end: pt(100.0, 0.0),
            strip: 10.0,
            overlap: 3.0,
            tags: vec![TagStops {
                key: "blur".to_owned(),
                from: Value::scalar(0.0),
                to: Value::scalar(9.0),
            }],
            ..Spec::default()
        };
        let made = strips(&spec, &line).unwrap();
        assert_eq!(made[0].from, 0.0, "{mode:?}");
        assert_eq!(made[made.len() - 1].to, 1.0, "{mode:?}");
        assert!(made.windows(2).all(|two| two[0].to == two[1].from));
    }
}
