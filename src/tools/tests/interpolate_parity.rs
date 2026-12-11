use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::StyleValues;
use hikari_tools::interpolate::{
    Change, LineIn, Options, Plan, Problem, Skip, apply_plan, cascade_transforms, plan,
    selected_run,
};
use hikari_tools::tag_lerp as lerp;
use std::collections::BTreeSet;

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

fn session_with(events: &str) -> DocumentSession {
    let data = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
         MarginV, Encoding\nStyle: Sign,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,\
         &H00000000,0,0,0,0,150,100,0,0,1,2,0,2,10,10,30,1\n\n[Events]\nFormat: \
         Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    let doc = SubtitleDocument::new(load_ass(data.as_bytes()).document);
    DocumentSession::new(doc, false)
}

fn select_all(session: &mut DocumentSession) {
    let selected: BTreeSet<_> = session.document().lines().map(|l| l.id).collect();
    let active = selected.iter().next().copied();
    session.set_selection(Selection {
        active,
        selected,
        anchor: active,
        extent: None,
    });
}

fn change_by_id<'a>(p: &'a Plan, id: &str) -> Option<&'a Change> {
    p.changes.iter().find(|c| c.id == id)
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

// parity: Interpolate.NeedsThreeLines
#[test]
fn needs_three_lines() {
    assert_eq!(
        plan(&run_lines(&["a", "b"]), &Options::default()).unwrap_err(),
        Problem::TooFewLines
    );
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

// parity: Interpolate.TakesTheStyleValueForATagOneEndLacks
#[test]
fn takes_the_style_value_for_a_tag_one_end_lacks() {
    assert_eq!(
        planned_texts(&run_lines(&["a", "a", "{\\fscx200}a"]), &Options::default())[1],
        "{\\fscx150}a"
    );
}

// parity: Interpolate.MatchesInlineBlocksByCharacters
#[test]
fn matches_inline_blocks_by_characters() {
    let out = planned_texts(
        &run_lines(&["{\\fs10}あい{\\fs10}う", "あいう", "{\\fs10}あい{\\fs30}う"]),
        &Options::default(),
    );
    assert_eq!(out[1], "あい{\\fs20}う");
    let p = plan(
        &run_lines(&["{\\fs10}あい{\\fs10}うえ", "a", "{\\fs10}あい{\\fs30}うえ"]),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(change_by_id(&p, "fs@2").unwrap().before, "うえ");
    assert_eq!(change_by_id(&p, "fs@2").unwrap().name, "fs");
}

// parity: Interpolate.UsesOnlyTheStartBlockWhenTheTextDiffers
#[test]
fn uses_only_the_start_block_when_the_text_differs() {
    let p = plan(
        &run_lines(&["{\\fs10}A{\\fs10}B", "AB", "{\\fs20}A{\\fs30}C"]),
        &Options::default(),
    )
    .unwrap();
    assert!(p.start_block_only);
    assert!(change_by_id(&p, "fs@0").is_some());
    assert!(change_by_id(&p, "fs@1").is_none());
    assert_eq!(p.texts[1], "{\\fs15}AB");
}

// parity: Interpolate.LerpsPosition
#[test]
fn lerps_position() {
    assert_eq!(
        planned_texts(
            &run_lines(&["{\\pos(0,0)}x", "{\\pos(3,3)}x", "{\\pos(100,50)}x"]),
            &Options::default()
        )[1],
        "{\\pos(50,25)}x"
    );
}

// parity: Interpolate.TakesTheMoveStartThenTheDefaultForPosition
#[test]
fn takes_the_move_start_then_the_default_for_position() {
    assert_eq!(
        planned_texts(
            &run_lines(&[
                "{\\move(0,0,10,10)}x",
                "{\\move(0,0,10,10)}x",
                "{\\pos(100,0)}x"
            ]),
            &Options::default()
        )[1],
        "{\\pos(50,0)}x"
    );
    assert_eq!(
        planned_texts(
            &run_lines(&["x", "x", "{\\pos(30,20)}x"]),
            &Options::default()
        )[1],
        "{\\pos(20,20)}x"
    );
}

// parity: Interpolate.LerpsRectAndVectorClips
#[test]
fn lerps_rect_and_vector_clips() {
    assert_eq!(
        planned_texts(
            &run_lines(&["{\\clip(0,0,100,100)}x", "x", "{\\clip(10,10,110,110)}x"]),
            &Options::default()
        )[1],
        "{\\clip(5,5,105,105)}x"
    );
    assert_eq!(
        planned_texts(
            &run_lines(&[
                "{\\iclip(m 0 0 l 100 0 100 100)}x",
                "x",
                "{\\iclip(m 10 0 l 110 0 110 100)}x",
            ]),
            &Options::default()
        )[1],
        "{\\iclip(m 5 0 l 105 0 105 100)}x"
    );
}

// parity: Interpolate.SaysWhyAClipCannotBeInterpolated
#[test]
fn says_why_a_clip_cannot_be_interpolated() {
    let shapes = plan(
        &run_lines(&[
            "{\\clip(m 0 0 l 10 0 10 10)}x",
            "x",
            "{\\clip(m 0 0 l 10 0)}x",
        ]),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(
        change_by_id(&shapes, "clip").unwrap().skip,
        Skip::DifferentShapes
    );
    assert_eq!(shapes.texts[1], "x");

    let mixed = plan(
        &run_lines(&[
            "{\\clip(0,0,10,10)\\fs1}x",
            "x",
            "{\\clip(m 0 0 l 10 0)\\fs3}x",
        ]),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(
        change_by_id(&mixed, "clip").unwrap().skip,
        Skip::RectAndDrawing
    );

    let one_sided = plan(
        &run_lines(&["{\\clip(0,0,10,10)\\fs1}x", "x", "{\\fs3}x"]),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(
        change_by_id(&one_sided, "clip").unwrap().skip,
        Skip::OneSidedClip
    );
}

// parity: Interpolate.RotatesTheShortWayWhenAsked
#[test]
fn rotates_the_short_way_when_asked() {
    let lines = run_lines(&["{\\frz350}x", "x", "{\\frz10}x"]);
    assert_eq!(planned_texts(&lines, &Options::default())[1], "{\\frz180}x");
    let o = Options {
        shortest_rotation: true,
        ..Options::default()
    };
    assert_eq!(planned_texts(&lines, &o)[1], "{\\frz0}x");
}

// parity: Interpolate.KeepsTheSpellingOfTheEnds
#[test]
fn keeps_the_spelling_of_the_ends() {
    assert_eq!(
        planned_texts(
            &run_lines(&["{\\fr10}x", "x", "{\\fr30}x"]),
            &Options::default()
        )[1],
        "{\\fr20}x"
    );
}

// parity: Interpolate.LeavesOutExcludedChanges
#[test]
fn leaves_out_excluded_changes() {
    let o = Options {
        excluded: vec![String::from("fscx@0")],
        ..Options::default()
    };
    assert_eq!(
        planned_texts(
            &run_lines(&["{\\fscx100\\fs1}a", "{\\fscx7}a", "{\\fscx200\\fs3}a"]),
            &o
        )[1],
        "{\\fscx7\\fs2}a"
    );
}

// parity: Interpolate.StripsTheTagFromTheMiddleLinesTransforms
#[test]
fn strips_the_tag_from_the_middle_lines_transforms() {
    assert_eq!(
        planned_texts(
            &run_lines(&[
                "{\\fscx100}x",
                "{\\t(0,100,\\fscx50\\bord3)}x",
                "{\\fscx200}x"
            ]),
            &Options::default()
        )[1],
        "{\\t(0,100,\\bord3)\\fscx150}x"
    );
}

// parity: Interpolate.LerpsTransformsThatHaveTheSameShape
#[test]
fn lerps_transforms_that_have_the_same_shape() {
    assert_eq!(
        planned_texts(
            &run_lines(&["{\\t(0,100,\\fscx100)}x", "x", "{\\t(100,300,\\fscx200)}x"]),
            &Options::default()
        )[1],
        "{\\t(50,200,\\fscx150)}x"
    );
    let p = plan(
        &run_lines(&["{\\t(0,100,\\fscx100)}x", "x", "{\\t(\\frz3)}x"]),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(
        change_by_id(&p, "t@0").unwrap().skip,
        Skip::DifferentTransforms
    );
}

// parity: Interpolate.CascadesTransformsOverEachLine
#[test]
fn cascades_transforms_over_each_line() {
    assert_eq!(
        cascade_transforms("{\\t(\\fscx200)\\t(0,5,2,\\frz30)}x", 1000.0),
        "{\\t(0,500,\\fscx200)\\t(500,1000,2,\\frz30)}x"
    );
    assert_eq!(cascade_transforms("{\\fs3}x", 1000.0), "{\\fs3}x");
    let o = Options {
        cascade: true,
        ..Options::default()
    };
    let out = planned_texts(
        &run_lines(&[
            "{\\t(\\fs1)\\t(\\fs2)}x",
            "{\\t(\\fs1)\\t(\\fs2)}x",
            "{\\t(\\fs1)\\t(\\fs2)}x",
        ]),
        &o,
    );
    assert_eq!(out[0], "{\\t(0,500,\\fs1)\\t(500,1000,\\fs2)}x");
}

// parity: InterpolateSession.ReadsTheSelectedRunWithItsStyleAndDefaultPosition
#[test]
fn reads_the_selected_run_with_its_style_and_default_position() {
    let mut session = session_with(
        "Dialogue: 0,0:00:01.00,0:00:01.04,Sign,,0,0,0,,{\\an7}a\n\
         Dialogue: 0,0:00:01.04,0:00:01.08,Sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.08,0:00:01.12,Sign,,0,0,0,,a\n",
    );
    select_all(&mut session);
    let run = selected_run(&session, None);
    assert_eq!(run.lines.len(), 3);
    assert_eq!(run.lines[0].default_x, 10.0);
    assert_eq!(run.lines[0].default_y, 30.0);
    assert_eq!(run.lines[1].default_x, 320.0);
    assert_eq!(run.lines[1].default_y, 330.0);
    assert_eq!(run.lines[1].duration_ms, 40.0);
    assert_eq!(
        lerp::style_default(lerp::tag_spec("fscx").unwrap(), &run.lines[1].style)
            .unwrap()
            .v[0],
        150.0
    );
}

// parity: InterpolateSession.AppliesThePlanAsOneStep
#[test]
fn applies_the_plan_as_one_step() {
    let mut session = session_with(
        "Dialogue: 0,0:00:01.00,0:00:01.04,Sign,,0,0,0,,{\\fscx100}a\n\
         Dialogue: 0,0:00:01.04,0:00:01.08,Sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.08,0:00:01.12,Sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.12,0:00:01.16,Sign,,0,0,0,,{\\fscx200}a\n",
    );
    select_all(&mut session);
    let steps = session.history_size();
    let run = selected_run(&session, None);
    let p = plan(&run.lines, &Options::default()).unwrap();
    apply_plan(&mut session, &run, &p).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Interpolate across Lines"
    );
    let lines: Vec<_> = session.document().lines().collect();
    assert_eq!(lines[1].text, b"{\\fscx133.33}a");
    assert_eq!(lines[2].text, b"{\\fscx166.67}a");
    assert_eq!(lines[3].text, b"{\\fscx200}a");
}

// parity: InterpolateSession.LeavesHiddenAndUnselectedLinesOut
#[test]
fn leaves_hidden_and_unselected_lines_out() {
    let mut session = session_with(
        "Dialogue: 0,0:00:01.00,0:00:01.04,Sign,,0,0,0,,{\\fs10}a\n\
         Dialogue: 0,0:00:01.04,0:00:01.08,Sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.08,0:00:01.12,Sign,,0,0,0,,a\n\
         Dialogue: 0,0:00:01.12,0:00:01.16,Sign,,0,0,0,,{\\fs30}a\n",
    );
    select_all(&mut session);
    let second = session.document().lines().nth(1).unwrap().id;
    let third = session.document().lines().nth(2).unwrap().id;
    let visible = |id| id != second;
    let run = selected_run(&session, Some(&visible));
    assert_eq!(run.ids.len(), 3);
    assert_eq!(run.ids[1], third);
}
