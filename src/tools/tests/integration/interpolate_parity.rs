use hikari_subtitle::StyleValues;
use hikari_tools::interpolate::{LineIn, Options, Problem, plan};
use hikari_tools::tag_lerp as lerp;

fn run_lines(texts: &[&str]) -> Vec<LineIn> {
    texts
        .iter()
        .map(|&t| LineIn {
            text: t.to_owned(),
            style: StyleValues::default(),
            duration_ms: 1000.0,
            default_x: 10.0,
            default_y: 20.0,
        })
        .collect()
}

fn planned_texts(lines: &[LineIn], options: &Options) -> Vec<String> {
    plan(lines, options).expect("valid plan").texts
}

#[test]
fn parses_lerps_and_formats_point_by_point() {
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
fn keeps_the_scale_and_rounds_to_whole_points() {
    let d = lerp::parse_drawing("(2,m 0 0 l 10.6 -3.2)").unwrap();
    assert_eq!(d.scale, 2);
    assert_eq!(
        lerp::format_drawing("iclip", &d),
        "\\iclip(2,m 0 0 l 11 -3)"
    );
}

#[test]
fn refuses_different_shapes_and_scales() {
    let square = lerp::parse_drawing("(m 0 0 l 10 0 10 10)").unwrap();
    let triangle = lerp::parse_drawing("(m 0 0 l 10 0)").unwrap();
    let scaled = lerp::parse_drawing("(2,m 0 0 l 10 0 10 10)").unwrap();
    assert!(lerp::lerp_drawing(&square, &triangle, 0.5).is_none());
    assert!(lerp::lerp_drawing(&square, &scaled, 0.5).is_none());
    assert!(lerp::parse_drawing("(0,0,10,10)").is_none());
}

// parity: Interpolate.RefusesARunWhereNothingChanges
#[test]
fn refuses_a_run_where_nothing_changes() {
    assert_eq!(
        plan(
            &run_lines(&["{\\bord2}a", "{\\bord5}a", "{\\bord2}a"]),
            &Options::default()
        )
        .unwrap_err(),
        Problem::NothingChanges
    );
}

// parity: Interpolate.WritesEachMiddleLineByItsPlaceInTheRun
#[test]
fn writes_each_middle_line_by_its_place_in_the_run() {
    let out = planned_texts(
        &run_lines(&[
            "{\\fscx100}Hi",
            "{\\fscx100\\bord2}Hi",
            "Hi",
            "{\\fscx3}Hi",
            "{\\fscx200}Hi",
        ]),
        &Options::default(),
    );
    assert_eq!(
        out,
        vec![
            "{\\fscx100}Hi",
            "{\\bord2\\fscx125}Hi",
            "{\\fscx150}Hi",
            "{\\fscx175}Hi",
            "{\\fscx200}Hi",
        ]
    );
}

// parity: Interpolate.LeavesTagsThatDoNotChangeAlone
#[test]
fn leaves_tags_that_do_not_change_alone() {
    assert_eq!(
        planned_texts(
            &run_lines(&["{\\bord2\\fs10}a", "{\\bord5}a", "{\\bord2\\fs30}a"]),
            &Options::default()
        )[1],
        "{\\bord5\\fs20}a"
    );
}

// parity: Interpolate.LerpsColourAndAlphaPerChannelInTheirSpelling
#[test]
fn lerps_colour_and_alpha_per_channel_in_their_spelling() {
    let out = planned_texts(
        &run_lines(&[
            "{\\c&H000000&\\alpha&H00&}a",
            "a",
            "{\\c&HFF40FF&\\alpha&HFF&}a",
        ]),
        &Options::default(),
    );
    assert_eq!(out[1], "{\\c&H802080&\\alpha&H80&}a");
}

// parity: Interpolate.AppliesAcceleration
#[test]
fn applies_acceleration() {
    let o = Options {
        accel: 2.0,
        ..Options::default()
    };
    assert_eq!(
        planned_texts(&run_lines(&["{\\fscx100}a", "a", "{\\fscx200}a"]), &o)[1],
        "{\\fscx125}a"
    );
}
