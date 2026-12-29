use hikari_subtitle::StyleValues;
use hikari_tools::interpolate::{LineIn, Options, Problem, plan};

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
