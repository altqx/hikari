use hikari_ass::load_ass;
use hikari_document::{ChangeState, DocumentSession, LineId, Selection};
use hikari_tools::{
    LegacyTimebase, ShiftContext, ShiftFailure, ShiftPlan, ShiftProblem, ShiftTimesSettings,
    apply_shift_profile, change_tag_times, plan_shift, shift_profile_name, shift_profile_text,
    shift_rule, shift_times,
};
use std::collections::BTreeSet;

const K_LINES: &[u8] = concat!(
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
    "Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,b\n",
    "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n",
)
.as_bytes();

fn load_session(bytes: &[u8]) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(bytes))
}

fn times(session: &DocumentSession) -> Vec<(i32, i32)> {
    session
        .document()
        .lines()
        .map(|l| {
            (
                (l.start.value.microseconds() / 1000) as i32,
                (l.end.value.microseconds() / 1000) as i32,
            )
        })
        .collect()
}

fn timebase() -> LegacyTimebase {
    let t: Vec<i32> = (0..400).map(|i| i * 40).collect();
    LegacyTimebase::new(t, 25.0)
}

fn row_id(session: &DocumentSession, i: usize) -> LineId {
    session.document().lines().nth(i).unwrap().id
}

fn select_rows(session: &mut DocumentSession, rows: &[usize], active: usize) {
    let active_id = row_id(session, active);
    let selected: BTreeSet<LineId> = rows.iter().map(|&r| row_id(session, r)).collect();
    session.set_selection(Selection {
        active: Some(active_id),
        selected,
        anchor: Some(active_id),
        ..Selection::default()
    });
}

fn two_lines(a: &str, b: &str) -> DocumentSession {
    let text = format!(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,{a},Default,,0,0,0,,a\n\
         Dialogue: 0,{b},Default,,0,0,0,,b\n"
    );
    load_session(text.as_bytes())
}

fn states_of(session: &DocumentSession) -> Vec<ChangeState> {
    session
        .document()
        .lines()
        .map(|l| session.change_state(l))
        .collect()
}

// parity: Shift.AllLinesForwardAndBackwardAsOneStep
#[test]
fn all_lines_forward_and_backward_as_one_step() {
    let mut session = load_session(K_LINES);
    let mut s = ShiftTimesSettings {
        time_ms: 1500,
        ..Default::default()
    };
    let steps = session.history_size();
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        times(&session),
        vec![(2500, 3500), (4500, 5500), (6500, 7500)]
    );
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Shifting times"
    );
    s.forward = false;
    s.time_ms = 4000;
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(times(&session)[0], (0, 0));
    assert!(session.undo());
    assert!(session.undo());
    assert_eq!(times(&session)[0], (1000, 2000));
}

// parity: Shift.WhichLinesAndWhichTimes
#[test]
fn which_lines_and_which_times() {
    let mut session = load_session(K_LINES);
    select_rows(&mut session, &[1], 1);
    let mut s = ShiftTimesSettings {
        time_ms: 100,
        which_lines: 1,
        ..Default::default()
    };
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        times(&session),
        vec![(1000, 2000), (3100, 4100), (5000, 6000)]
    );
    s.which_lines = 2;
    s.which_times = 1;
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        times(&session),
        vec![(1000, 2000), (3200, 4100), (5100, 6000)]
    );
    s.which_lines = 4;
    s.which_times = 2;
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        times(&session),
        vec![(1000, 2100), (3200, 4200), (5100, 6000)]
    );
    s.which_lines = 5;
    s.which_times = 0;
    s.styles = b"Default".to_vec();
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        times(&session),
        vec![(1100, 2200), (3200, 4200), (5200, 6100)]
    );
    s.styles.clear();
    assert_eq!(
        shift_times(
            &mut session,
            &s,
            &ShiftContext::default(),
            None,
            b"Shifting times"
        )
        .unwrap_err(),
        ShiftFailure::Problem(ShiftProblem::NoStylesChosen)
    );
    session.set_selection(Selection::default());
    s.which_lines = 1;
    assert_eq!(
        shift_times(
            &mut session,
            &s,
            &ShiftContext::default(),
            None,
            b"Shifting times"
        )
        .unwrap_err(),
        ShiftFailure::Problem(ShiftProblem::NoLinesSelected)
    );
}

// parity: Shift.ByFramesOnTheTimebase
#[test]
fn by_frames_on_the_timebase() {
    let mut session = load_session(K_LINES);
    let tb = timebase();
    let s = ShiftTimesSettings {
        by_frames: true,
        frames: 2,
        ..Default::default()
    };
    assert_eq!(
        shift_times(
            &mut session,
            &s,
            &ShiftContext::default(),
            None,
            b"Shifting times"
        )
        .unwrap_err(),
        ShiftFailure::Problem(ShiftProblem::NoExactTimebase)
    );
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session)[0], (1060, 2060));
}

// parity: Shift.MoveToVideoTime
#[test]
fn move_to_video_time() {
    let mut session = load_session(K_LINES);
    select_rows(&mut session, &[0], 0);
    let tb = timebase();
    let s = ShiftTimesSettings {
        move_to_video_time: true,
        from_start_time: true,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        video_frame: Some(75),
        video_frame_start_ms: Some(2985),
        video_frame_end_ms: Some(3025),
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session)[0], (2980, 3980));
}

// parity: ShiftTagTimes.LegacyChangeTimes
#[test]
fn legacy_change_tag_times() {
    assert_eq!(
        change_tag_times(
            br"{\move(1,2,3,4,100,200)\t(0,500,\fs20)\fad(100,200)}x",
            10,
            20
        ),
        br"{\move(1,2,3,4,110,220)\t(10,520,\fs20)\fad(110,220)}x"
    );
    assert_eq!(
        change_tag_times(
            br"{\t(5,50,\b1)\move(1,2,3,4)\fade(1,2,3,4,5,6,7)}x",
            -10,
            -100
        ),
        br"{\t(0,0,\b1)\move(1,2,3,4)\fade(1,2,3,4,5,6,7)}x"
    );
}

// parity: Shift.TagTimesFollowTheFrames
#[test]
fn tag_times_follow_the_frames() {
    let mut tagged = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\move(1,2,3,4,100,900)}x\n",
    );
    let tb = timebase();
    let s = ShiftTimesSettings {
        time_ms: 15,
        tag_times: true,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    shift_times(&mut tagged, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(
        tagged.document().lines().next().unwrap().text,
        br"{\move(1,2,3,4,125,925)}x"
    );
}

// parity: Shift.CenteringPutsEveryShiftedTimeInTheMiddleOfItsFrame
#[test]
fn centering_puts_every_shifted_time_in_the_middle_of_its_frame() {
    let mut session = load_session(K_LINES);
    let tb = timebase();
    let s = ShiftTimesSettings {
        time_ms: 15,
        center_times: true,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let steps = session.history_size();
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(
        times(&session),
        vec![(1020, 2020), (3020, 4020), (5020, 6020)]
    );
    assert_eq!(session.history_size(), steps + 1);
}

// parity: Shift.CenteringAloneMovesNoTimeOffItsFrame
#[test]
fn centering_alone_moves_no_time_off_its_frame() {
    let mut session = load_session(K_LINES);
    let tb = timebase();
    let s = ShiftTimesSettings {
        time_ms: 0,
        center_times: true,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    let after = times(&session);
    assert_eq!(after, vec![(980, 1980), (2980, 3980), (4980, 5980)]);
    let before = [(1000, 2000), (3000, 4000), (5000, 6000)];
    for (i, &(bs, be)) in before.iter().enumerate() {
        assert_eq!(tb.frame_at(after[i].0), tb.frame_at(bs));
        assert_eq!(tb.frame_at(after[i].1), tb.frame_at(be));
    }
    let again = plan_shift(&session, &s, &ctx, None).unwrap();
    assert!(again.lines.iter().all(|l| !l.changed()));
}

// parity: Shift.CenteringFollowsWhichTimes
#[test]
fn centering_follows_which_times() {
    let mut session = load_session(K_LINES);
    let tb = timebase();
    let mut s = ShiftTimesSettings {
        time_ms: 15,
        center_times: true,
        which_times: 1,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session)[0], (1020, 2000));
    s.which_times = 2;
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session)[0], (1020, 2020));
}

// parity: Shift.CenteringKeepsTagTimesOnTheirFrames
#[test]
fn centering_keeps_tag_times_on_their_frames() {
    let mut tagged = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\move(1,2,3,4,100,900)}x\n",
    );
    let tb = timebase();
    let s = ShiftTimesSettings {
        time_ms: 15,
        tag_times: true,
        center_times: true,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    shift_times(&mut tagged, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&tagged)[0], (1020, 2020));
    assert_eq!(
        tagged.document().lines().next().unwrap().text,
        br"{\move(1,2,3,4,120,920)}x"
    );
}

// parity: Shift.CenteringWithoutATimebaseIsSkipped
#[test]
fn centering_without_a_timebase_is_skipped() {
    let mut session = load_session(K_LINES);
    let s = ShiftTimesSettings {
        time_ms: 15,
        center_times: true,
        ..Default::default()
    };
    let r = shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert!(r.centering_skipped);
    assert_eq!(times(&session)[0], (1015, 2015));
}

// parity: ShiftEndCorrection.OverlapsAndTextLength
#[test]
fn end_correction_overlaps_and_text_length() {
    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let mut a = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n",
    );
    let mut s = ShiftTimesSettings {
        time_ms: 10,
        correct_end_times: 1,
        ..Default::default()
    };
    shift_times(&mut a, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&a), vec![(1010, 3010), (3010, 4010)]);

    let mut b = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:03.00,0:00:03.20,Default,,0,0,0,,abc\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n",
    );
    s.time_ms = 0;
    s.correct_end_times = 2;
    s.time_per_character = 100;
    shift_times(&mut b, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&b), vec![(1000, 1500), (3000, 4000), (5000, 6000)]);

    let mut d = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n",
    );
    s.time_ms = 10;
    s.correct_end_times = 1;
    let r = shift_times(
        &mut d,
        &s,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert!(r.end_correction_skipped);
    assert_eq!(times(&d), vec![(1010, 3510), (3010, 4010)]);
}

// parity: ShiftProfiles.LegacyProfileText
#[test]
fn legacy_profile_text() {
    let mut s = ShiftTimesSettings {
        time_ms: 1500,
        forward: false,
        tag_times: true,
        which_lines: 5,
        styles: b"Default,Sign".to_vec(),
        correct_end_times: 1,
        ..Default::default()
    };
    let text = shift_profile_text("Fix", &s);
    assert_eq!(
        text,
        "Fix: Time: 1500 Forward: 0 Frames: 0 MoveTagTimes: 1 MoveToStartTimes: 0 MoveToVideoTime: 0 \
         MoveToVideoTime: 0 WhichLines: 5 StylesText: Default,Sign WhichTimes: 0 EndTimeCorrection: 1"
    );
    assert_eq!(shift_profile_name(&text), "Fix");
    let back = apply_shift_profile(&text, ShiftTimesSettings::default());
    assert_eq!(back.time_ms, 1500);
    assert!(!back.forward);
    assert!(back.tag_times);
    assert_eq!(back.which_lines, 5);
    assert_eq!(back.styles, b"Default,Sign");
    assert_eq!(back.correct_end_times, 1);

    s.styles = b"Main Dialogue".to_vec();
    let shifted = apply_shift_profile(
        &shift_profile_text("Odd", &s),
        ShiftTimesSettings::default(),
    );
    assert_eq!(shifted.styles, b"Main");
    assert_eq!(shifted.which_times, 0);
}

// parity: Postprocessor.LeadInAndOutReplaceTheShift
#[test]
fn postprocessor_lead_in_and_out_replace_the_shift() {
    let mut session = two_lines("0:00:01.00,0:00:02.00", "0:00:03.00,0:00:04.00");
    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let mut s = ShiftTimesSettings {
        time_ms: 5000,
        postprocessor: 16 | 1 | 2,
        lead_in: 200,
        lead_out: 300,
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session), vec![(800, 2300), (2800, 4300)]);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Shifting times"
    );

    let mut plain = two_lines("0:00:01.00,0:00:02.00", "0:00:03.00,0:00:04.00");
    s.postprocessor = 1 | 2;
    s.time_ms = 100;
    shift_times(&mut plain, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&plain)[0], (1100, 2100));

    s.postprocessor = 16 | 1;
    assert_eq!(
        shift_times(
            &mut plain,
            &s,
            &ShiftContext::default(),
            None,
            b"Shifting times"
        )
        .unwrap_err(),
        ShiftFailure::Problem(ShiftProblem::NoExactTimebase)
    );
}

// parity: Postprocessor.ContinuousTimesCloseSmallGaps
#[test]
fn postprocessor_continuous_times_close_small_gaps() {
    let mut session = two_lines("0:00:01.00,0:00:02.00", "0:00:02.30,0:00:03.00");
    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let s = ShiftTimesSettings {
        postprocessor: 16 | 4,
        threshold_start: 200,
        threshold_end: 300,
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session), vec![(1000, 2180), (2180, 3000)]);
}

// parity: Postprocessor.ContinuousTimesCloseOverlapsUpToTheMaximum
#[test]
fn postprocessor_continuous_times_close_overlaps_up_to_the_maximum() {
    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let mut s = ShiftTimesSettings {
        postprocessor: 16 | 4,
        threshold_start: 200,
        threshold_end: 300,
        ..Default::default()
    };

    let kept = two_lines("0:00:01.00,0:00:02.20", "0:00:02.00,0:00:03.00");
    assert!(!plan_shift(&kept, &s, &ctx, None).unwrap().lines[0].changed());

    s.max_overlap = 250;
    let mut session = two_lines("0:00:01.00,0:00:02.20", "0:00:02.00,0:00:03.00");
    let plan = plan_shift(&session, &s, &ctx, None).unwrap();
    assert_eq!(plan.lines[0].rules, shift_rule::OVERLAP_CLOSED);
    assert_eq!(plan.lines[1].rules, shift_rule::OVERLAP_CLOSED);
    assert!(plan.lines[0].marked);
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session), vec![(1000, 2080), (2080, 3000)]);

    let far = two_lines("0:00:01.00,0:00:02.30", "0:00:02.00,0:00:03.00");
    assert!(!plan_shift(&far, &s, &ctx, None).unwrap().lines[0].changed());

    s.threshold_start = 0;
    s.threshold_end = 0;
    let mut even = two_lines("0:00:01.00,0:00:02.20", "0:00:02.00,0:00:03.00");
    shift_times(&mut even, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&even), vec![(1000, 2100), (2100, 3000)]);
}

// parity: Postprocessor.SnapToKeyframes
#[test]
fn postprocessor_snap_to_keyframes() {
    let mut session = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
    );
    let tb = timebase();
    let kfs = [25, 50];
    let ctx = ShiftContext {
        timebase: Some(&tb),
        keyframes: &kfs,
        ..Default::default()
    };
    let s = ShiftTimesSettings {
        postprocessor: 16 | 8,
        keyframe_before_start: 100,
        keyframe_after_start: 100,
        keyframe_before_end: 100,
        keyframe_after_end: 100,
        ..Default::default()
    };
    shift_times(&mut session, &s, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(times(&session)[0], (980, 1980));
}

// parity: KeyframeFiles.LegacyFormats
#[test]
fn keyframe_files_legacy_formats() {
    assert_eq!(
        hikari_keyframes::parse(b"# keyframe format v1\nfps 23.976\n0\n120\r\n240\n"),
        vec![0, 0, 120, 240]
    );
    assert_eq!(
        hikari_keyframes::parse(b"# XviD 2pass stat file\ni 1 2\np 3\nb 4\ni 5\n#comment\np\ni\n"),
        vec![0, 3, 5]
    );
    assert_eq!(
        hikari_keyframes::parse(
            b"#options: preset=x\nin:0 out:0 type:I\nin:1 out:1 type:P\nin:2 out:2 type:b\nin:3 out:3 type:i\n"
        ),
        vec![0, 3]
    );
    assert!(hikari_keyframes::parse(b"##map version 1\nI frame\nP frame\n").is_empty());
    assert!(hikari_keyframes::parse(b"not a keyframes file\n1\n").is_empty());
}

fn planned(plan: &ShiftPlan, mut all: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    for l in &plan.lines {
        all[l.row] = (l.start, l.end);
    }
    all
}

// parity: Shift.PlanIsTheRunWithoutTheStep
#[test]
fn plan_is_the_run_without_the_step() {
    let mut session = load_session(K_LINES);
    select_rows(&mut session, &[1], 1);
    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let cases = [
        ShiftTimesSettings {
            time_ms: 1500,
            ..Default::default()
        },
        ShiftTimesSettings {
            time_ms: 100,
            which_lines: 2,
            which_times: 1,
            ..Default::default()
        },
        ShiftTimesSettings {
            by_frames: true,
            frames: 2,
            forward: false,
            ..Default::default()
        },
        ShiftTimesSettings {
            time_ms: 2500,
            correct_end_times: 1,
            ..Default::default()
        },
    ];
    for s in &cases {
        let before = times(&session);
        let steps = session.history_size();
        let plan = plan_shift(&session, s, &ctx, None).unwrap();
        assert_eq!(times(&session), before);
        assert_eq!(session.history_size(), steps);
        for l in &plan.lines {
            assert_eq!(l.start_before, before[l.row].0);
            assert_eq!(l.end_before, before[l.row].1);
        }
        shift_times(&mut session, s, &ctx, None, b"Shifting times").unwrap();
        assert_eq!(times(&session), planned(&plan, before));
    }
}

// parity: Shift.PlanCountsOnlyLinesThatMoveAndGivesTheAmount
#[test]
fn plan_counts_only_lines_that_move_and_gives_the_amount() {
    let mut session = load_session(K_LINES);
    select_rows(&mut session, &[0], 0);
    let mut s = ShiftTimesSettings {
        which_lines: 1,
        time_ms: 0,
        ..Default::default()
    };
    let plan = plan_shift(&session, &s, &ShiftContext::default(), None).unwrap();
    assert_eq!(plan.lines.len(), 1);
    assert!(!plan.lines[0].changed());

    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        video_frame: Some(75),
        video_frame_start_ms: Some(2985),
        video_frame_end_ms: Some(3025),
        ..Default::default()
    };
    s.move_to_video_time = true;
    s.from_start_time = true;
    let plan = plan_shift(&session, &s, &ctx, None).unwrap();
    assert_eq!(plan.amount, 1980);
    assert!(plan.lines[0].changed());

    s.by_frames = true;
    let plan = plan_shift(&session, &s, &ctx, None).unwrap();
    assert_eq!(plan.amount, 50);
    assert_eq!(
        plan_shift(&load_session(K_LINES), &s, &ShiftContext::default(), None).unwrap_err(),
        ShiftFailure::Problem(ShiftProblem::NoExactTimebase)
    );
}

// parity: Shift.TheStepTakesThePanelsName
#[test]
fn the_step_takes_the_panels_name() {
    let mut session = load_session(K_LINES);
    let s = ShiftTimesSettings {
        time_ms: 10,
        ..Default::default()
    };
    shift_times(
        &mut session,
        &s,
        &ShiftContext::default(),
        None,
        b"Shift times",
    )
    .unwrap();
    assert_eq!(session.history_steps().last().unwrap().name, b"Shift times");
}

// parity: Postprocessor.ThePlanNamesTheRuleThatMovedEachTime
#[test]
fn postprocessor_the_plan_names_the_rule_that_moved_each_time() {
    let tb = timebase();
    let mut ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let mut s = ShiftTimesSettings {
        postprocessor: 16 | 1 | 2,
        lead_in: 200,
        lead_out: 300,
        ..Default::default()
    };
    let session = two_lines("0:00:01.00,0:00:02.00", "0:00:03.00,0:00:04.00");
    let plan = plan_shift(&session, &s, &ctx, None).unwrap();
    assert_eq!(plan.amount, 0);
    assert_eq!(
        plan.lines[0].rules,
        shift_rule::LEAD_IN | shift_rule::LEAD_OUT
    );

    let gaps = two_lines("0:00:01.00,0:00:02.00", "0:00:02.30,0:00:03.00");
    s.postprocessor = 16 | 4;
    s.threshold_start = 200;
    s.threshold_end = 300;
    let plan = plan_shift(&gaps, &s, &ctx, None).unwrap();
    assert_eq!(plan.lines[0].rules, shift_rule::GAP_CLOSED);
    assert_eq!(plan.lines[1].rules, shift_rule::GAP_CLOSED);

    let one = load_session(
        b"[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
    );
    let kfs = [25, 50];
    ctx.keyframes = &kfs;
    s.postprocessor = 16 | 8;
    s.keyframe_before_start = 100;
    s.keyframe_after_start = 100;
    s.keyframe_before_end = 100;
    s.keyframe_after_end = 100;
    let plan = plan_shift(&one, &s, &ctx, None).unwrap();
    assert_eq!(plan.lines[0].start, 980);
    assert_eq!(
        plan.lines[0].rules,
        shift_rule::SNAPPED_START | shift_rule::SNAPPED_END
    );
}

// parity: Shift.PlanSkipsUnchangedTextCopyAndHandlesStylesAndUtf16Lengths
#[test]
fn plan_skips_unchanged_text_copy_and_handles_styles_and_utf16_lengths() {
    let session = load_session(K_LINES);
    let s = ShiftTimesSettings {
        time_ms: 100,
        ..Default::default()
    };
    let plan = plan_shift(&session, &s, &ShiftContext::default(), None).unwrap();
    assert_eq!(plan.lines.len(), 3);
    for l in &plan.lines {
        assert!(!l.text_changed);
        assert!(l.text.is_empty());
    }

    let mut utf8 = load_session(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.50,0:00:00.90,Default,,0,0,0,,head\n\
         Dialogue: 0,0:00:01.00,0:00:01.10,Default,,0,0,0,,aéあ😀\n\
         Dialogue: 0,0:00:10.00,0:00:11.00,Default2,,0,0,0,,tail\n\
         Dialogue: 0,0:00:12.00,0:00:13.00,Sign,,0,0,0,,sign\n"
            .as_bytes(),
    );
    let first_id = row_id(&utf8, 0);
    utf8.set_selection(Selection::single(first_id));
    let tb = timebase();
    let ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let end_corr = ShiftTimesSettings {
        correct_end_times: 2,
        time_per_character: 300,
        ..Default::default()
    };
    let plan = plan_shift(&utf8, &end_corr, &ctx, None).unwrap();
    assert_eq!(plan.lines[1].end, 1000 + 1500);

    let by_style = ShiftTimesSettings {
        which_lines: 5,
        styles: b"Default,Sign".to_vec(),
        time_ms: 100,
        ..Default::default()
    };
    let plan = plan_shift(&utf8, &by_style, &ShiftContext::default(), None).unwrap();
    assert_eq!(plan.lines.len(), 3);
    assert_eq!(plan.lines[0].row, 0);
    assert_eq!(plan.lines[1].row, 1);
    assert_eq!(plan.lines[2].row, 3);
}

// parity: Postprocessor.KeyframeSnapMatchesReferenceOnEdgesAndLargeKeyTables
#[test]
fn postprocessor_keyframe_snap_matches_reference_on_edges_and_large_key_tables() {
    let frame_times: Vec<i32> = (0..60_000).map(|i| i * 40).collect();
    let tb = LegacyTimebase::new(frame_times, 25.0);

    #[allow(clippy::too_many_arguments)]
    fn reference_snap(
        key_starts: &[i32],
        old_start: i32,
        old_end: i32,
        cur_start: &mut i32,
        cur_end: &mut i32,
        start_mods: &mut i32,
        end_mods: &mut i32,
        rules: &mut u32,
        s: &ShiftTimesSettings,
    ) {
        let mut start_range = *cur_start - s.keyframe_before_start;
        let mut start_range1 = old_start + s.keyframe_after_start;
        let mut end_range = old_end - s.keyframe_before_end;
        let mut end_range1 = *cur_end + s.keyframe_after_end;
        let mut start_result = i32::MAX;
        let mut end_result = -1_i32;
        for &key in key_starts {
            if key >= start_range && key <= start_range1 {
                if old_start == key {
                    start_range = -1;
                    start_range1 = -1;
                    start_result = i32::MAX;
                    *cur_start = old_start;
                    *start_mods -= 1;
                    *rules &= !shift_rule::LEAD_IN;
                }
                if start_result > key
                    && (start_result == i32::MAX
                        || (start_result - *cur_start).abs() > (key - *cur_start).abs())
                {
                    start_result = key;
                }
            }
            if key >= end_range && key <= end_range1 {
                if old_end == key {
                    end_range = -1;
                    end_range1 = -1;
                    end_result = -1;
                    *cur_end = old_end;
                    *end_mods -= 1;
                    *rules &= !shift_rule::LEAD_OUT;
                }
                if end_result < key
                    && key > *cur_start
                    && (end_result == -1 || (end_result - *cur_end).abs() > (key - *cur_end).abs())
                {
                    end_result = key;
                }
            }
        }
        if start_result != i32::MAX {
            let check_end = if end_result != -1 {
                end_result
            } else {
                *cur_end
            };
            if *cur_start != start_result && check_end - start_result > 600 {
                *cur_start = start_result;
                *start_mods += 1;
                *rules = (*rules & !shift_rule::LEAD_IN) | shift_rule::SNAPPED_START;
            }
        }
        if end_result != -1 && *cur_end != end_result && end_result - *cur_start > 600 {
            *cur_end = end_result;
            *end_mods += 1;
            *rules = (*rules & !shift_rule::LEAD_OUT) | shift_rule::SNAPPED_END;
        }
    }

    let build_doc = |ranges: &[(i32, i32)]| {
        let mut ass = String::from(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        let fmt = |ms: i32| {
            format!(
                "{}:{:02}:{:02}.{:02}",
                ms / 3_600_000,
                (ms / 60_000) % 60,
                (ms / 1_000) % 60,
                (ms / 10) % 100
            )
        };
        for (i, &(st, en)) in ranges.iter().enumerate() {
            ass.push_str(&format!(
                "Dialogue: 0,{},{},Default,,0,0,0,,L{i}\n",
                fmt(st),
                fmt(en)
            ));
        }
        load_session(ass.as_bytes())
    };

    let mut keyframes: Vec<i32> = (0..3000).map(|i| i * 15 + 5).collect();
    keyframes.extend_from_slice(&[25, 25, 50]);
    keyframes.sort_unstable();

    let key_starts: Vec<i32> = keyframes
        .iter()
        .map(|&kf| (tb.start_time_for(kf) / 10) * 10)
        .collect();

    let mut ranges = Vec::new();
    for i in 0..120_i32 {
        let base = (i + 1) * 3000;
        let start = if i % 5 == 0 {
            key_starts[(i as usize * 5) % key_starts.len()]
        } else {
            base + (i % 7) * 30
        };
        let end = if i % 6 == 0 {
            key_starts[(i as usize * 5 + 3) % key_starts.len()]
        } else {
            start + 500 + (i % 4) * 400
        };
        if end > start {
            ranges.push((start, end));
        }
    }

    let s = ShiftTimesSettings {
        postprocessor: 16 | 1 | 2 | 8,
        lead_in: 120,
        lead_out: 160,
        keyframe_before_start: 200,
        keyframe_after_start: 200,
        keyframe_before_end: 200,
        keyframe_after_end: 200,
        ..Default::default()
    };
    let ctx = ShiftContext {
        timebase: Some(&tb),
        keyframes: &keyframes,
        ..Default::default()
    };

    let doc = build_doc(&ranges);
    let plan = plan_shift(&doc, &s, &ctx, None).unwrap();
    assert_eq!(plan.lines.len(), ranges.len());

    for (i, &(old_start, old_end)) in ranges.iter().enumerate() {
        let mut cur_start = (old_start - s.lead_in).max(0);
        let mut cur_end = (old_end + s.lead_out).max(0);
        let mut start_mods = 1;
        let mut end_mods = 1;
        let mut rules = shift_rule::LEAD_IN | shift_rule::LEAD_OUT;
        reference_snap(
            &key_starts,
            old_start,
            old_end,
            &mut cur_start,
            &mut cur_end,
            &mut start_mods,
            &mut end_mods,
            &mut rules,
            &s,
        );
        assert_eq!(plan.lines[i].start, cur_start, "line {i}");
        assert_eq!(plan.lines[i].end, cur_end, "line {i}");
        assert_eq!(plan.lines[i].rules, rules, "line {i}");
    }

    let unsorted_kfs = [100, 25, 50, 10];
    let unsorted_ctx = ShiftContext {
        timebase: Some(&tb),
        keyframes: &unsorted_kfs,
        ..Default::default()
    };
    let small = build_doc(&[(1000, 2000), (3800, 4800)]);
    let unsorted_plan = plan_shift(&small, &s, &unsorted_ctx, None).unwrap();
    assert_eq!(unsorted_plan.lines.len(), 2);
}

// parity: ChangedLinesTest.ShiftingTimesMarksTheLinesOnlyWhenTheTimesMove
#[test]
fn shifting_times_marks_the_lines_only_when_the_times_move() {
    let mut session = load_session(
        b"[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,b\n\
          Comment: 0,0:00:06.50,0:00:08.00,Default,,0,0,0,,c\n",
    );
    let a = row_id(&session, 0);
    let b = row_id(&session, 1);
    assert!(session.edit_draft_text(b, b"B".to_vec()));
    assert!(session.commit_draft());
    let snap = session.prepare_save().unwrap();
    session.mark_saved(snap.content);

    let none = ShiftTimesSettings {
        tag_times: true,
        ..Default::default()
    };
    shift_times(
        &mut session,
        &none,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        states_of(&session),
        vec![
            ChangeState::Unchanged,
            ChangeState::Saved,
            ChangeState::Unchanged
        ]
    );

    let later = ShiftTimesSettings {
        time_ms: 100,
        which_lines: 1,
        ..Default::default()
    };
    session.set_selection(Selection::single(a));
    shift_times(
        &mut session,
        &later,
        &ShiftContext::default(),
        None,
        b"Shifting times",
    )
    .unwrap();
    assert_eq!(
        states_of(&session),
        vec![
            ChangeState::Modified,
            ChangeState::Saved,
            ChangeState::Unchanged
        ]
    );
}

// parity: ChangedLinesShift.EndCorrectionAndThePostprocessorMarkWhatTheyChange
#[test]
fn end_correction_and_the_postprocessor_mark_what_they_change() {
    let tb = timebase();
    let mut ctx = ShiftContext {
        timebase: Some(&tb),
        ..Default::default()
    };
    let mut cut = two_lines("0:00:01.00,0:00:03.50", "0:00:03.00,0:00:04.00");
    let correct = ShiftTimesSettings {
        correct_end_times: 1,
        ..Default::default()
    };
    shift_times(&mut cut, &correct, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(
        states_of(&cut),
        vec![ChangeState::Modified, ChangeState::Unchanged]
    );

    let mut gap = two_lines("0:00:01.00,0:00:02.00", "0:00:02.30,0:00:03.00");
    let continuous = ShiftTimesSettings {
        postprocessor: 16 | 4,
        threshold_start: 200,
        threshold_end: 300,
        ..Default::default()
    };
    shift_times(&mut gap, &continuous, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(
        states_of(&gap),
        vec![ChangeState::Modified, ChangeState::Modified]
    );

    let mut far = two_lines("0:00:01.00,0:00:02.00", "0:00:05.00,0:00:06.00");
    let kfs = [200];
    ctx.keyframes = &kfs;
    let snap = ShiftTimesSettings {
        postprocessor: 16 | 8,
        keyframe_before_start: 100,
        keyframe_after_start: 100,
        keyframe_before_end: 100,
        keyframe_after_end: 100,
        ..Default::default()
    };
    shift_times(&mut far, &snap, &ctx, None, b"Shifting times").unwrap();
    assert_eq!(
        states_of(&far),
        vec![ChangeState::Unchanged, ChangeState::Unchanged]
    );
}
