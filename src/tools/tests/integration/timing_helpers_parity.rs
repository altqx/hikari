use hikari_ass::load_ass;
use hikari_document::{DocumentSession, LineId, Selection};
use hikari_tools::{
    LegacyTimebase, ShiftTimesSettings, TimingEdge, TimingReason, TimingToward, change_lead,
    extend_neighbour, nudge_edge_by_frames, nudge_edge_by_ms, snap_to_adjacent_keyframe,
    snap_to_scene, suggest_timing,
};
use std::collections::BTreeSet;

struct Spec {
    first: i32,
    after: i32,
    comment: bool,
}

fn ntsc_timecodes() -> Vec<i32> {
    (0..3000)
        .map(|f| (i64::from(f) * 1001 / 24) as i32)
        .collect()
}

fn vfr_timecodes() -> Vec<i32> {
    let mut t = Vec::with_capacity(3000);
    let mut ms = 0_i32;
    for f in 0..3000 {
        t.push(ms);
        ms += if (f + 1) % 3 == 0 { 50 } else { 33 };
    }
    t
}

fn ass_time(ms: i32) -> String {
    let cs = ms / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        cs / 6_000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}

struct Fixture {
    tb: LegacyTimebase,
    session: DocumentSession,
}

const KEYFRAMES: &[i32] = &[0, 48, 96, 130, 200, 300];

const STANDARD: &[Spec] = &[
    Spec {
        first: 24,
        after: 72,
        comment: false,
    },
    Spec {
        first: 100,
        after: 160,
        comment: false,
    },
    Spec {
        first: 160,
        after: 170,
        comment: true,
    },
    Spec {
        first: 175,
        after: 230,
        comment: false,
    },
];

impl Fixture {
    fn new(tb: LegacyTimebase, specs: &[Spec]) -> Self {
        let mut text = String::from("[Events]\n");
        for (i, spec) in specs.iter().enumerate() {
            let kind = if spec.comment { "Comment" } else { "Dialogue" };
            let start = (tb.start_time_for(spec.first) / 10) * 10;
            let end = (tb.start_time_for(spec.after) / 10) * 10;
            text.push_str(&format!(
                "{kind}: 0,{},{},Default,,0,0,0,,line {i}\n",
                ass_time(start),
                ass_time(end)
            ));
        }
        let session = DocumentSession::from_loaded(load_ass(text.as_bytes()));
        Self { tb, session }
    }

    fn start_of(&self, frame: i32) -> i32 {
        (self.tb.start_time_for(frame) / 10) * 10
    }

    fn id(&self, row: usize) -> LineId {
        self.session.document().lines().nth(row).unwrap().id
    }

    fn select(&mut self, rows: &[usize], active: usize) {
        let active_id = self.id(active);
        let selected: BTreeSet<LineId> = rows.iter().map(|&r| self.id(r)).collect();
        self.session.set_selection(Selection {
            active: Some(active_id),
            selected,
            anchor: Some(active_id),
            ..Selection::default()
        });
    }

    fn frames(&self, row: usize) -> (i32, i32) {
        let l = self.session.document().lines().nth(row).unwrap();
        (
            self.tb
                .frame_at((l.start.value.microseconds() / 1000) as i32),
            self.tb.frame_at((l.end.value.microseconds() / 1000) as i32),
        )
    }

    fn start_ms(&self, row: usize) -> i32 {
        (self
            .session
            .document()
            .lines()
            .nth(row)
            .unwrap()
            .start
            .value
            .microseconds()
            / 1000) as i32
    }

    fn end_ms(&self, row: usize) -> i32 {
        (self
            .session
            .document()
            .lines()
            .nth(row)
            .unwrap()
            .end
            .value
            .microseconds()
            / 1000) as i32
    }

    fn steps(&self) -> usize {
        self.session.history_size()
    }
}

fn for_each_timebase(mut f: impl FnMut(LegacyTimebase)) {
    f(LegacyTimebase::new(ntsc_timecodes(), 0.0));
    f(LegacyTimebase::new(vfr_timecodes(), 0.0));
}

fn assistant(rules: i32) -> ShiftTimesSettings {
    ShiftTimesSettings {
        postprocessor: rules,
        lead_in: 120,
        lead_out: 400,
        threshold_start: 620,
        keyframe_before_start: 350,
        keyframe_after_start: 100,
        keyframe_before_end: 300,
        keyframe_after_end: 900,
        ..Default::default()
    }
}

// parity: TimingHelpers.SnapsTheStartToTheKeyframeBeforeOrAfterInOneStep
#[test]
fn snaps_the_start_to_the_keyframe_before_or_after_in_one_step() {
    for_each_timebase(|tb| {
        let mut fx = Fixture::new(tb, STANDARD);
        fx.select(&[1, 3], 1);
        let before = fx.steps();
        snap_to_adjacent_keyframe(
            &mut fx.session,
            &fx.tb,
            KEYFRAMES,
            TimingEdge::Start,
            TimingToward::Previous,
        )
        .unwrap();
        assert_eq!(fx.steps(), before + 1);
        assert_eq!(fx.frames(1), (96, 160));
        assert_eq!(fx.frames(3), (130, 230));
        snap_to_adjacent_keyframe(
            &mut fx.session,
            &fx.tb,
            KEYFRAMES,
            TimingEdge::Start,
            TimingToward::Previous,
        )
        .unwrap();
        assert_eq!(fx.frames(1), (48, 160));
        assert!(fx.session.undo());
        assert!(fx.session.undo());
        assert_eq!(fx.frames(1), (100, 160));
        snap_to_adjacent_keyframe(
            &mut fx.session,
            &fx.tb,
            KEYFRAMES,
            TimingEdge::Start,
            TimingToward::Next,
        )
        .unwrap();
        assert_eq!(fx.frames(1), (130, 160));
        assert_eq!(fx.frames(3), (200, 230));
        assert_eq!(fx.start_ms(1), fx.start_of(130));
    });
}

// parity: TimingHelpers.SnapToSceneSetsOneLineToTheSceneAroundTheVideoFrame
#[test]
fn snap_to_scene_sets_one_line_to_the_scene_around_the_video_frame() {
    for_each_timebase(|tb| {
        let mut fx = Fixture::new(tb, STANDARD);
        fx.select(&[1], 1);
        let before = fx.steps();
        snap_to_scene(&mut fx.session, &fx.tb, KEYFRAMES, 140).unwrap();
        assert_eq!(fx.steps(), before + 1);
        assert_eq!(fx.frames(1), (130, 200));
        assert_eq!(fx.frames(0), (24, 72));
        snap_to_scene(&mut fx.session, &fx.tb, KEYFRAMES, 96).unwrap();
        assert_eq!(fx.frames(1), (96, 130));
    });
}

// parity: TimingHelpers.SnapToSceneRunsToTheVideoEndAfterTheLastKeyframe
#[test]
fn snap_to_scene_runs_to_the_video_end_after_the_last_keyframe() {
    for_each_timebase(|tb| {
        let mut fx = Fixture::new(
            tb,
            &[Spec {
                first: 310,
                after: 400,
                comment: false,
            }],
        );
        fx.select(&[0], 0);
        snap_to_scene(&mut fx.session, &fx.tb, KEYFRAMES, 350).unwrap();
        assert_eq!(fx.start_ms(0), fx.start_of(300));
        assert_eq!(fx.end_ms(0), fx.start_of(fx.tb.frame_count()));
    });
}

// parity: TimingHelpers.LeadInByAnAmountLandsOnAFrameStart
#[test]
fn lead_in_by_an_amount_lands_on_a_frame_start() {
    for_each_timebase(|tb| {
        let mut fx = Fixture::new(tb, STANDARD);
        fx.select(&[3], 3);
        change_lead(&mut fx.session, &fx.tb, TimingEdge::Start, true, 150).unwrap();
        let wanted = fx.tb.frame_at(fx.start_of(175) - 150);
        assert_eq!(fx.frames(3), (wanted, 230));
        assert_eq!(fx.start_ms(3), fx.start_of(wanted));
    });
}

// parity: TimingHelpers.NudgesOneEdgeByWholeFrames
#[test]
fn nudges_one_edge_by_whole_frames() {
    for_each_timebase(|tb| {
        let mut fx = Fixture::new(tb, STANDARD);
        fx.select(&[1, 3], 1);
        nudge_edge_by_frames(&mut fx.session, &fx.tb, TimingEdge::Start, -1, false).unwrap();
        assert_eq!(fx.frames(1), (99, 160));
        assert_eq!(fx.frames(3), (174, 230));
        nudge_edge_by_frames(&mut fx.session, &fx.tb, TimingEdge::End, 1, false).unwrap();
        assert_eq!(fx.frames(1), (99, 161));
        nudge_edge_by_frames(&mut fx.session, &fx.tb, TimingEdge::Start, 500, false).unwrap();
        assert_eq!(fx.frames(1), (160, 161));
        assert!(
            nudge_edge_by_frames(&mut fx.session, &fx.tb, TimingEdge::End, -500, false).is_err()
        );
        assert_eq!(fx.frames(1), (160, 161));
        fx.select(&[0], 0);
        nudge_edge_by_frames(&mut fx.session, &fx.tb, TimingEdge::Start, -100, false).unwrap();
        assert_eq!(fx.frames(0), (0, 72));
        assert!(
            nudge_edge_by_frames(&mut fx.session, &fx.tb, TimingEdge::Start, -1, false).is_err()
        );
    });
}

// parity: TimingHelpersMs.WithoutAnExactTimebaseTheEdgeMovesByMilliseconds
#[test]
fn without_an_exact_timebase_the_edge_moves_by_milliseconds() {
    let mut session = DocumentSession::from_loaded(load_ass(
        b"[Events]\n\
          Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n\
          Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n",
    ));
    let a = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(a));
    let ms = |s: &DocumentSession, row: usize, end: bool| {
        let l = s.document().lines().nth(row).unwrap();
        ((if end { l.end.value } else { l.start.value }).microseconds() / 1000) as i32
    };
    nudge_edge_by_ms(&mut session, TimingEdge::End, 10, false).unwrap();
    assert_eq!(ms(&session, 0, true), 2010);
    assert_eq!(ms(&session, 1, false), 3000);
    nudge_edge_by_ms(&mut session, TimingEdge::End, -20, true).unwrap();
    assert_eq!(ms(&session, 0, true), 1990);
    assert_eq!(ms(&session, 1, false), 2980);
    assert_eq!(ms(&session, 1, true), 3980);
    nudge_edge_by_ms(&mut session, TimingEdge::Start, 5000, false).unwrap();
    assert_eq!(ms(&session, 0, false), 1980);
    assert!(nudge_edge_by_ms(&mut session, TimingEdge::End, -10, false).is_err());
}

// parity: TimingHelpers.ExtendsTheUncommentedNeighbourToTheActiveLine
#[test]
fn extends_the_uncommented_neighbour_to_the_active_line() {
    for_each_timebase(|tb| {
        let mut fx = Fixture::new(tb, STANDARD);
        fx.select(&[3], 3);
        extend_neighbour(&mut fx.session, TimingToward::Previous).unwrap();
        assert_eq!(fx.end_ms(1), fx.start_ms(3));
        assert_eq!(fx.frames(2), (160, 170));
        assert_eq!(fx.frames(3), (175, 230));
        fx.select(&[0], 0);
        extend_neighbour(&mut fx.session, TimingToward::Next).unwrap();
        assert_eq!(fx.start_ms(1), fx.end_ms(0));
        assert!(extend_neighbour(&mut fx.session, TimingToward::Previous).is_err());
        fx.select(&[3], 3);
        assert!(extend_neighbour(&mut fx.session, TimingToward::Next).is_err());
    });
}

// parity: TimingHelpers.AssistantSnapsTheStartBackAndTheEndForward
#[test]
fn assistant_snaps_the_start_back_and_the_end_forward() {
    for_each_timebase(|tb| {
        let fx = Fixture::new(
            tb,
            &[Spec {
                first: 99,
                after: 190,
                comment: false,
            }],
        );
        let s = suggest_timing(
            fx.session.document(),
            fx.id(0),
            &fx.tb,
            KEYFRAMES,
            &assistant(15),
        )
        .unwrap();
        assert_eq!(s.start_reason, TimingReason::KeyframeBefore);
        assert_eq!(s.start_ms, fx.start_of(96));
        assert_eq!(s.start_frames, 3);
        assert_eq!(s.end_reason, TimingReason::KeyframeAfter);
        assert_eq!(s.end_ms, fx.start_of(200));
        assert_eq!(s.end_frames, 10);
        assert!(s.linked.is_none());
    });
}
