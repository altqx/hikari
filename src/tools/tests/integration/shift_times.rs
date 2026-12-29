use hikari_ass::{apply_frame_rate, load_ass, load_line_formats};
use hikari_document::{DocumentSession, LineId, Selection, SubtitleDocument};
use hikari_subtitle::{FrameRate, Provenance};
use hikari_tools::{
    LegacyTimebase, ShiftContext, ShiftFailure, ShiftPreview, ShiftProblem, ShiftTimesSettings,
    TimingEdge, change_tag_times, nudge_edge_by_ms, plan_shift, shift_times,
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

#[test]
fn microdvd_frames_are_the_exact_ceiling_of_the_new_time() {
    let mut document = SubtitleDocument::new(load_line_formats(b"{0}{0}a\n").document);
    let rate = FrameRate::make(24_000, 1_001, Provenance::Exact).unwrap();
    apply_frame_rate(&mut document, rate);
    let frames = |session: &DocumentSession| {
        let line = session.document().lines().next().unwrap();
        (line.start_frame(), line.end_frame())
    };

    let mut shifted = DocumentSession::new(document.clone(), false);
    let s = ShiftTimesSettings {
        time_ms: 1_369_660,
        ..Default::default()
    };
    let context = ShiftContext::default();
    shift_times(&mut shifted, &s, &context, None, b"Shifting times").unwrap();
    assert_eq!(frames(&shifted), (Some(32_840), Some(32_840)));

    let mut nudged = DocumentSession::new(document, false);
    select_rows(&mut nudged, &[0], 0);
    nudge_edge_by_ms(&mut nudged, TimingEdge::End, 1_369_660, false).unwrap();
    assert_eq!(frames(&nudged), (Some(0), Some(32_840)));
}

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

#[test]
fn preview_shows_the_selection_then_changed_lines_in_file_order() {
    let mut script = String::from(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..12 {
        script += &format!("Dialogue: 0,0:00:{i:02}.00,0:00:{i:02}.50,Default,,0,0,0,,line {i}\n");
    }
    let mut session = load_session(script.as_bytes());
    select_rows(&mut session, &[11], 11);
    let back = ShiftTimesSettings {
        forward: false,
        time_ms: 100,
        ..Default::default()
    };
    let not_the_last = row_id(&session, 11);
    let visible = |id| id != not_the_last;
    let context = ShiftContext::default();

    let all = plan_shift(&session, &back, &context, None).unwrap();
    let preview = ShiftPreview::new(&session, &all);
    let rows: Vec<usize> = preview.rows.iter().map(|r| r.line.row).collect();
    assert_eq!(rows, [0, 1, 2, 3, 4, 5, 6, 11]);
    assert_eq!((preview.changed, preview.total, preview.more), (12, 12, 4));
    assert_eq!(preview.rows[7].text, b"line 11");

    let filtered = plan_shift(&session, &back, &context, Some(&visible)).unwrap();
    let preview = ShiftPreview::new(&session, &filtered);
    assert_eq!((preview.changed, preview.more), (11, 3));
}
