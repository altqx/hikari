use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, DraftChange, Selection, SubtitleDocument};
use hikari_motion_data::Track as MotionTrack;
use hikari_subtitle::{DocumentTime, Line, LineId};
use hikari_video::analysis::{
    AegisubFrameTimes, ColourTrackOptions, FadeOptions, FadeProblem, FramePoint, KeyColour,
    PointPath, ass_colour, colour_distance, colour_track_tags, find_fade, line_frames, point_clip,
    replace_texts, tracked_alpha, with_colour_track, with_fade,
};
use hikari_video::timing::{
    AudioLineSpan, FollowedLine, FrameShift, GridPress, KeyframeSnapContext, LegacyTimebase,
    PlayAfter, SeekAfter, VideoFollow, VideoState, follow_edit, follow_grid_press,
    follow_shown_line, join_previous_to_audio_selection, legacy_frame_time,
    legacy_insert_time_from_video, legacy_key_from_position, legacy_keyframe_snap,
    line_at_video_time, lines_shown_on_video, set_times_from_video, shift_frames_to_video,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::Arc;

fn two_line_session() -> DocumentSession {
    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n",
        "Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Two\n",
        "Dialogue: 0,0:00:05.00,0:00:07.00,Default,,0,0,0,,Three\n",
    );
    DocumentSession::from_loaded(load_ass(script.as_bytes()))
}

fn select_rows(session: &mut DocumentSession, indices: &[usize]) {
    let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
    let mut selected = BTreeSet::new();
    for &i in indices {
        selected.insert(ids[i]);
    }
    let active = indices.first().map(|&i| ids[i]);
    session.set_selection(Selection {
        active,
        selected,
        anchor: active,
        extent: indices.last().map(|&i| ids[i]),
    });
}

// parity: VideoTimingInsert.NegativeTimesClampAtZeroAfterTruncation
// parity: VideoTimingSelect.FallsBackToTheFirstShownLine
// parity: VideoTimingSnap.ModeOneReachesTheNextLine
// parity: VideoTimingSnap.ABlockedStartLeavesTheEndATarget
// parity: VideoFollowPress.TheGridPressSeeksOnlyWhenLegacyDid
#[test]
fn video_timing_insert_select_snap_and_follow() {
    let tb = LegacyTimebase::new(vec![0, 40, 80, 120], 25.0);
    assert_eq!(legacy_insert_time_from_video(&tb, 0, true, -50).max(0), 0);

    let session = two_line_session();
    let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
    assert_eq!(
        line_at_video_time(session.document(), |_| true, 1500, 10_000),
        Some(ids[0])
    );
    assert_eq!(
        line_at_video_time(session.document(), |id| id == ids[2], 500, 10_000),
        Some(ids[2])
    );
    assert_eq!(
        lines_shown_on_video(session.document(), |_| true, None, 1500),
        vec![ids[0]]
    );

    let spans = [
        AudioLineSpan {
            start_ms: 0,
            end_ms: 1000,
            visible: true,
        },
        AudioLineSpan {
            start_ms: 1200,
            end_ms: 2000,
            visible: true,
        },
        AudioLineSpan {
            start_ms: 2100,
            end_ms: 3000,
            visible: true,
        },
    ];
    let ctx = KeyframeSnapContext {
        keyframes_ms: &[],
        keyframe_snap_ms: &[],
        lines: &spans,
        active: 1,
        inactive_lines_mode: 1,
    };
    assert_eq!(legacy_keyframe_snap(&ctx, 1200, 2000, false), Some(2100));
    assert_eq!(legacy_keyframe_snap(&ctx, 1000, 1050, false), Some(2100));

    let line = FollowedLine {
        start_ms: 1000,
        end_ms: 2000,
        next_start_ms: 2500,
    };
    let press = GridPress {
        double_click: true,
        row_changed: true,
        change_active: true,
        ctrl: false,
        end_column: false,
        tm_player: false,
        audio_box: true,
    };
    let followed = follow_grid_press(
        SeekAfter::DoubleClick,
        PlayAfter::Nothing,
        VideoState::Paused,
        press,
        line,
    );
    assert_eq!(followed.seek_ms, Some(1000));
    assert_eq!(followed.audio_update, Some(false));

    let shown = follow_shown_line(
        SeekAfter::EveryLineChange,
        PlayAfter::VideoToNextStart,
        VideoState::Paused,
        true,
        false,
        true,
        false,
        line,
    );
    assert_eq!(shown.play_video, Some((1000, 2500)));

    let edit = follow_edit(SeekAfter::Edit, VideoState::Playing, false, line);
    assert_eq!(edit.seek_ms, Some(1000));
    assert!(edit.seek_while_playing);
}

fn fixture_session() -> (DocumentSession, [LineId; 3]) {
    let script = concat!(
        "[Events]\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n",
        "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n",
    );
    let session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
    let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
    (session, [ids[0], ids[1], ids[2]])
}

fn select_ids(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    let selected: BTreeSet<LineId> = lines.iter().copied().collect();
    session.set_selection(Selection {
        active: Some(active),
        selected,
        anchor: Some(active),
        extent: None,
    });
}

fn line_times_ms(session: &DocumentSession, index: usize) -> (i64, i64) {
    let line = session.document().lines().nth(index).expect("line index");
    (
        line.start.value.microseconds() / 1000,
        line.end.value.microseconds() / 1000,
    )
}

// parity: Fixture.SetStartTimeIsOneNamedStepThatUndoRestores
#[test]
fn set_start_time_is_one_named_step_that_undo_restores() {
    let (mut session, [a, b, _c]) = fixture_session();
    select_ids(&mut session, &[a, b], b);
    let steps = session.history_size();
    set_times_from_video(&mut session, false, 3500).expect("set start time");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(b"Setting start time".as_slice())
    );
    assert_eq!(line_times_ms(&session, 0), (3500, 3500));
    assert_eq!(line_times_ms(&session, 1), (3500, 4000));
    assert_eq!(line_times_ms(&session, 2), (5000, 6000));
    assert_eq!(
        session.selection().selected,
        [a, b].into_iter().collect::<BTreeSet<_>>()
    );
    assert!(session.undo());
    assert_eq!(line_times_ms(&session, 0), (1000, 2000));
}

// parity: Fixture.UnchangedTimesStillCommitThePendingDraft
#[test]
fn unchanged_times_still_commit_the_pending_draft() {
    let (mut session, [a, _b, _c]) = fixture_session();
    select_ids(&mut session, &[a], a);
    assert!(session.edit_draft_text(a, b"typed".to_vec()));
    let steps = session.history_size();
    set_times_from_video(&mut session, false, 1000).expect("set unchanged start");
    assert_eq!(session.history_size(), steps + 1);
    let line0 = session.document().lines().next().expect("line 0");
    assert_eq!(line0.text.as_slice(), b"typed");
    assert_eq!(session.draft_line(), None);
}

// parity: Fixture.NothingSelectedIsRefusedWithoutAStep
#[test]
fn nothing_selected_is_refused_without_a_step() {
    let (mut session, [a, _b, _c]) = fixture_session();
    session.set_selection(Selection {
        active: Some(a),
        selected: BTreeSet::new(),
        anchor: None,
        extent: None,
    });
    let steps = session.history_size();
    assert_eq!(
        set_times_from_video(&mut session, false, 1500),
        Err(CommandRefusal::Invalid)
    );
    assert_eq!(session.history_size(), steps);
}

// parity: Joined.SetStartTimeMovesTheJoinedLineBeforeInTheSameStep
// parity: Joined.SetEndTimeMovesTheJoinedLineAfter
// parity: Joined.AnUnjoinedNeighbourStays
// parity: Joined.ASelectedNeighbourTakesOnlyTheSelectionsTime
// parity: Joined.ANeighbourPassedByTheSnapCollapsesOntoIt
// parity: Joined.JoinPreviousTakesTheAudioSelectionAndEndsTheLineBefore
// parity: Joined.ShiftByFramesPutsTheActiveStartOnTheVideoFrame
// parity: Joined.ShiftByFramesByTheEndPutsTheActiveLastFrameOnTheVideoFrame
// parity: Joined.ShiftFollowingMovesEveryLineFromTheActiveOneOn
// parity: Joined.ShiftByFramesKeepsFramesOnVariableTimecodes
// parity: Joined.ShiftByFramesIsRefusedWithoutAnActiveLine
#[test]
fn video_timing_joined_and_frame_shifts() {
    let mut s = two_line_session();
    select_rows(&mut s, &[1]);
    let before_steps = s.history_size();
    set_times_from_video(&mut s, false, 2500).expect("set start");
    assert_eq!(s.history_size(), before_steps + 1);
    let lines: Vec<_> = s.document().lines().collect();
    assert_eq!(lines[0].end.value.microseconds(), 2_500_000);
    assert_eq!(lines[1].start.value.microseconds(), 2_500_000);

    set_times_from_video(&mut s, true, 4500).expect("set end");
    let lines: Vec<_> = s.document().lines().collect();
    assert_eq!(lines[2].start.value.microseconds(), 5_000_000);

    let mut s2 = two_line_session();
    select_rows(&mut s2, &[0, 1]);
    set_times_from_video(&mut s2, false, 1500).expect("both selected");
    let l2: Vec<_> = s2.document().lines().collect();
    assert_eq!(l2[0].start.value.microseconds(), 1_500_000);
    assert_eq!(l2[0].end.value.microseconds(), 2_000_000);
    assert_eq!(l2[1].start.value.microseconds(), 1_500_000);

    let mut s3 = two_line_session();
    select_rows(&mut s3, &[1]);
    join_previous_to_audio_selection(&mut s3, 1800, 3200).expect("join prev");
    let l3: Vec<_> = s3.document().lines().collect();
    assert_eq!(l3[0].end.value.microseconds(), 1_800_000);
    assert_eq!(l3[1].start.value.microseconds(), 1_800_000);
    assert_eq!(l3[1].end.value.microseconds(), 3_200_000);

    let tb = LegacyTimebase::new((0..200).map(|f| f * 40).collect(), 25.0);
    let mut s4 = two_line_session();
    s4.set_selection(Selection::default());
    assert_eq!(
        shift_frames_to_video(&mut s4, &tb, FrameShift::default()),
        Err(CommandRefusal::Invalid)
    );
    select_rows(&mut s4, &[0]);
    shift_frames_to_video(
        &mut s4,
        &tb,
        FrameShift {
            video_frame: 50,
            by_end: false,
            following: true,
        },
    )
    .expect("shift following");
    let l4: Vec<_> = s4.document().lines().collect();
    assert!(l4[0].start.value.microseconds() >= 1_980_000);
    assert!(l4[2].start.value.microseconds() > 5_000_000);
}

// parity: VideoAnalysis.AssColourIsBlueGreenRed
// parity: VideoAnalysis.LineFramesFollowFrameFromMs
// parity: VideoAnalysis.ColourTagsMatchColorTrackFrameByFrame
// parity: VideoAnalysis.SkipRepeatedColoursDropsTransformsThatChangeNothing
// parity: VideoAnalysis.AlphaGoesBySignAndBackgroundBrightness
// parity: VideoAnalysis.AlphaTagsUseAlphaOrTheTickedLayers
// parity: VideoAnalysis.TrackTagsCloseTheFirstBlockAfterRemovingWhatTheyReplace
// parity: VideoAnalysis.AlphaRemovesEveryAlphaWhenAllIsTicked
// parity: VideoAnalysis.PointPathFollowsTheTrackFromTheReferenceRow
// parity: VideoAnalysis.FindFadeTakesTheMiddleOfTheFirstMatchingFrames
// parity: VideoAnalysis.FindFadeChecksEveryFrameAfterTheCurrentOne
// parity: VideoAnalysis.FindFadeIgnoresFadesUnderHalfAFrameAndExactTolerance
// parity: VideoAnalysis.PointClipReadsOnlySinglePointVectorClips
// parity: VideoAnalysis.FadeReplacesOrOpensTheFirstBlockAndKeepsTheOtherEnd
// parity: VideoAnalysis.ReplaceTextsIsOneStepAndSkipsUnchangedLines
#[test]
fn video_analysis_colour_track_fade_and_replace() {
    assert_eq!(
        ass_colour(KeyColour {
            r: 0x11,
            g: 0x22,
            b: 0x33,
        }),
        "&H332211&"
    );
    let times = AegisubFrameTimes::cfr(25, 1);
    let lf = line_frames(&times, 1000, 2000);
    assert_eq!((lf.first, lf.count), (25, 25));

    let c1 = KeyColour { r: 255, g: 0, b: 0 };
    let c2 = KeyColour { r: 0, g: 255, b: 0 };
    let opts = ColourTrackOptions::default();
    let tags = colour_track_tags(&[Some(c1), Some(c1), Some(c2)], &[0, 40, 80], &opts);
    assert_eq!(tags, "\\c&H0000FF&\\t(80,80,\\c&H00FF00&)");
    assert_eq!(
        with_colour_track("{\\c&H111111&\\pos(1,2)}Hi", "\\c&H0000FF&", &opts),
        "{\\pos(1,2)\\c&H0000FF&}Hi"
    );

    let black = KeyColour { r: 0, g: 0, b: 0 };
    let white = KeyColour {
        r: 255,
        g: 255,
        b: 255,
    };
    assert_eq!(tracked_alpha(black, white, black), "00");
    assert_eq!(tracked_alpha(black, white, white), "FF");
    let alpha_opts = ColourTrackOptions {
        alpha: true,
        all_alpha: true,
        sign: black,
        background: white,
        ..ColourTrackOptions::default()
    };
    assert_eq!(
        with_colour_track("{\\alpha&H80&\\1a&H40&}Hi", "\\alpha&H00&", &alpha_opts),
        "{\\alpha&H00&}Hi"
    );

    let track = MotionTrack {
        x: vec![10.0, 12.5, 15.0],
        y: vec![20.0, 21.0, 22.0],
        ..MotionTrack::default()
    };
    let path = PointPath::tracked(FramePoint { x: 100, y: 200 }, track, 10, 11);
    assert_eq!(path.at(10), Some(FramePoint { x: 97, y: 199 }));
    assert_eq!(path.at(11), Some(FramePoint { x: 100, y: 200 }));
    assert_eq!(path.at(12), Some(FramePoint { x: 102, y: 201 }));
    assert_eq!(path.at(13), None);

    assert!((colour_distance(black, white) - (255.0_f64 * 255.0 * 3.0).sqrt()).abs() < 1e-6);

    let dists = [Some(20.0), Some(10.0), Some(2.0), Some(1.0), Some(15.0)];
    let fade = find_fade(&times, &dists, 10, 13, 400, 600, FadeOptions::default()).expect("fade");
    assert_eq!(fade.in_frame, Some(12));
    assert_eq!(fade.out_frame, Some(14));
    assert_eq!(
        find_fade(
            &times,
            &[Some(20.0), Some(20.0)],
            10,
            11,
            400,
            480,
            FadeOptions::default()
        ),
        Err(FadeProblem::InNotFound)
    );

    assert_eq!(
        point_clip("{\\clip(m 12 34)}Hi"),
        Some(FramePoint { x: 12, y: 34 })
    );
    assert_eq!(point_clip("{\\clip(0,0,10,10)}Hi"), None);
    assert_eq!(
        with_fade("{\\clip(m 1 2)\\fad(100,200)}Hi", Some(50), None, true),
        "{\\fad(50,200)}Hi"
    );

    let mut session = two_line_session();
    let ids: Vec<_> = session.document().lines().map(|l| l.id).collect();
    let steps = session.history_size();
    replace_texts(
        &mut session,
        "Apply analysis",
        &[(ids[0], b"One".to_vec()), (ids[1], b"Updated".to_vec())],
    )
    .expect("replace");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.document().line(ids[1]).expect("line").text,
        b"Updated"
    );
}

struct LegacyLineSpec {
    start: i32,
    end: i32,
    flags: String,
}

impl LegacyLineSpec {
    fn has(&self, c: char) -> bool {
        self.flags.contains(c)
    }
}

struct LegacyCase {
    name: String,
    fps: f32,
    timecodes: Vec<i32>,
    keyframes: Vec<i32>,
    lines: Vec<LegacyLineSpec>,
    active: i32,
    has_edit_line: bool,
    edit_start: i32,
    edit_end: i32,
    state: VideoState,
    tell: i32,
    duration: i32,
    format: String,
    inactive: i32,
    ops: Vec<String>,
}

fn read_legacy_cases(path: &Path) -> Vec<LegacyCase> {
    let text = fs::read_to_string(path).expect("read video-timing-cases.txt");
    let mut cases = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let mut parts = line.split_whitespace();
        let Some(op) = parts.next() else {
            continue;
        };
        if op.starts_with('#') {
            continue;
        }
        if op == "case" {
            cases.push(LegacyCase {
                name: parts.next().unwrap().to_string(),
                fps: 0.0,
                timecodes: Vec::new(),
                keyframes: Vec::new(),
                lines: Vec::new(),
                active: 0,
                has_edit_line: false,
                edit_start: 0,
                edit_end: 0,
                state: VideoState::None,
                tell: 0,
                duration: 0,
                format: "ass".to_string(),
                inactive: 1,
                ops: Vec::new(),
            });
            continue;
        }
        let c = cases.last_mut().expect("case before directives");
        match op {
            "timebase" => {
                c.fps = parts.next().unwrap().parse().unwrap();
                c.timecodes.extend(parts.map(|p| p.parse::<i32>().unwrap()));
            }
            "keyframes" => {
                c.keyframes.extend(parts.map(|p| p.parse::<i32>().unwrap()));
            }
            "line" => {
                let start = parts.next().unwrap().parse().unwrap();
                let end = parts.next().unwrap().parse().unwrap();
                let flags = parts.next().unwrap_or("").to_string();
                c.lines.push(LegacyLineSpec { start, end, flags });
            }
            "active" => c.active = parts.next().unwrap().parse().unwrap(),
            "editline" => {
                c.has_edit_line = true;
                c.edit_start = parts.next().unwrap().parse().unwrap();
                c.edit_end = parts.next().unwrap().parse().unwrap();
            }
            "video" => {
                let s = parts.next().unwrap();
                c.tell = parts.next().unwrap().parse().unwrap();
                c.duration = parts.next().unwrap().parse().unwrap();
                c.state = match s {
                    "playing" => VideoState::Playing,
                    "paused" => VideoState::Paused,
                    "stopped" => VideoState::Stopped,
                    _ => VideoState::None,
                };
            }
            "format" => c.format = parts.next().unwrap().to_string(),
            "inactive" => c.inactive = parts.next().unwrap().parse().unwrap(),
            "end" => {}
            _ => c.ops.push(line.to_string()),
        }
    }
    cases
}

fn timebase_of(c: &LegacyCase) -> LegacyTimebase {
    let mut fps = c.fps;
    if fps <= 0.0 && c.timecodes.len() > 1 {
        let first = *c.timecodes.first().unwrap();
        let last = *c.timecodes.last().unwrap();
        if last > first {
            fps = 1000.0 * ((c.timecodes.len() - 1) as f32) / ((last - first) as f32);
        }
    }
    LegacyTimebase::new(c.timecodes.clone(), f64::from(fps))
}

struct BuiltCase {
    session: DocumentSession,
    ids: Vec<LineId>,
    hidden: BTreeSet<LineId>,
}

fn build_legacy_case(c: &LegacyCase) -> BuiltCase {
    let mut script = String::from("[Events]\n");
    for i in 0..c.lines.len() {
        script.push_str(&format!(
            "Dialogue: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,line {i}\n"
        ));
    }
    let loaded = load_ass(script.as_bytes());
    let mut doc = SubtitleDocument::new(loaded.document);
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    let mut hidden = BTreeSet::new();
    let mut selected = BTreeSet::new();
    for (i, spec) in c.lines.iter().enumerate() {
        let mut line: Line = (**doc.line(ids[i]).unwrap()).clone();
        line.start.value = DocumentTime::from_microseconds(i64::from(spec.start) * 1000);
        line.end.value = DocumentTime::from_microseconds(i64::from(spec.end) * 1000);
        line.comment = spec.has('C');
        line.unparsed = spec.has('N');
        if spec.has('E') || spec.has('T') {
            line.text.clear();
        }
        if spec.has('T') {
            line.translation = b"tl".to_vec();
        }
        doc.replace_line(Arc::new(line).into());
        if spec.has('H') {
            hidden.insert(ids[i]);
        }
        if spec.has('S') {
            selected.insert(ids[i]);
        }
    }
    let mut session = DocumentSession::new(doc, false);
    session.set_selection(Selection {
        active: Some(ids[c.active as usize]),
        selected,
        anchor: None,
        extent: None,
    });
    if c.has_edit_line {
        let draft = DraftChange {
            start: Some(DocumentTime::from_microseconds(
                i64::from(c.edit_start) * 1000,
            )),
            end: Some(DocumentTime::from_microseconds(
                i64::from(c.edit_end) * 1000,
            )),
            ..DraftChange::default()
        };
        session.edit_draft(ids[c.active as usize], &draft);
    }
    BuiltCase {
        session,
        ids,
        hidden,
    }
}

fn spans_of(c: &LegacyCase) -> Vec<AudioLineSpan> {
    c.lines
        .iter()
        .map(|l| AudioLineSpan {
            start_ms: l.start,
            end_ms: l.end,
            visible: !l.has('H'),
        })
        .collect()
}

fn followed_line(c: &LegacyCase, row: i32, edit_line: bool) -> FollowedLine {
    let spans = spans_of(c);
    let mut line = FollowedLine {
        start_ms: c.lines[row as usize].start,
        end_ms: c.lines[row as usize].end,
        next_start_ms: 0,
    };
    if edit_line && c.has_edit_line {
        line.start_ms = c.edit_start;
        line.end_ms = c.edit_end;
    }
    let next = legacy_key_from_position(&spans, row, 1);
    line.next_start_ms = if next >= 0 {
        spans[next as usize].start_ms
    } else {
        line.start_ms
    };
    line
}

fn seek_after_from_i32(v: i32) -> SeekAfter {
    match v {
        0 => SeekAfter::DoubleClick,
        1 => SeekAfter::EveryLineChange,
        2 => SeekAfter::ClickOrEditWhenPaused,
        3 => SeekAfter::ClickOrEdit,
        4 => SeekAfter::EditWhenPaused,
        5 => SeekAfter::Edit,
        other => panic!("unexpected SeekAfter value: {other}"),
    }
}

fn play_after_from_i32(v: i32) -> PlayAfter {
    match v {
        0 => PlayAfter::Nothing,
        1 => PlayAfter::AudioToEnd,
        2 => PlayAfter::VideoToEnd,
        3 => PlayAfter::VideoToNextStart,
        other => panic!("unexpected PlayAfter value: {other}"),
    }
}

fn follow_from_calls(calls: &[String], state: VideoState) -> VideoFollow {
    let mut f = VideoFollow::default();
    let mut played = false;
    for call in calls {
        let mut parts = call.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        match name {
            "Play" => played = true,
            "Pause" => {
                if played {
                    f.play_then_pause = true;
                } else {
                    f.pause = true;
                }
            }
            "Seek" => {
                let t: i32 = parts.next().unwrap().parse().unwrap();
                let start: i32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(1);
                f.seek_ms = Some(t);
                f.seek_start = start != 0;
            }
            "PlayLine" => {
                let a: i32 = parts.next().unwrap().parse().unwrap();
                let b: i32 = parts.next().unwrap().parse().unwrap();
                if state != VideoState::None {
                    f.play_video = Some((a, b));
                }
            }
            "OnPlaySelection" => f.play_audio = true,
            "audio" => {
                let what = parts.next().unwrap_or("");
                let at_end: i32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
                if what == "Update" {
                    f.audio_update = Some(at_end != 0);
                }
            }
            _ => {}
        }
    }
    f.seek_while_playing = f.seek_ms.is_some() && state == VideoState::Playing && !f.pause;
    f
}

fn row_of(ids: &[LineId], id: LineId) -> i32 {
    ids.iter().position(|&x| x == id).unwrap() as i32
}

fn json_i32_vec(v: &serde_json::Value) -> Vec<i32> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap() as i32)
        .collect()
}

// parity: VideoTimingCapture.ReplaysTheLegacyObservations
#[test]
fn replays_the_legacy_observations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cases =
        read_legacy_cases(&root.join("tests/fixtures/legacy-cases/inputs/video-timing-cases.txt"));
    assert!(cases.len() >= 40);

    let obs_text = fs::read_to_string(root.join(
        "tests/fixtures/legacy-observations/local-v6-video-timing-20261005/observations.jsonl",
    ))
    .expect("read observations.jsonl");
    let mut observed: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for line in obs_text.lines().filter(|l| !l.trim().is_empty()) {
        let obj: serde_json::Value = serde_json::from_str(line).expect("parse observation line");
        let name = obj["case"].as_str().unwrap().to_string();
        let ops = obj["ops"].as_array().unwrap().clone();
        observed.insert(name, ops);
    }
    assert_eq!(observed.len(), cases.len());

    let departures: BTreeMap<(&str, &str), Option<i32>> = BTreeMap::from([
        (
            ("select-from-video-first-hidden", "at 200 selvideo"),
            Some(1),
        ),
        (("select-from-video-all-hidden", "selvideo"), None),
        (("snap-first-line-mode-1", "snap end 1"), Some(950)),
        (("snap-end-blocked-start", "snap end 1"), Some(1990)),
        (("insert-times-unchanged", "setstart 0"), None),
        (("insert-times-unchanged", "setend 0"), None),
    ]);

    let mut compared: BTreeMap<String, usize> = BTreeMap::new();
    let mut departed: BTreeSet<(String, String)> = BTreeSet::new();

    for c in &cases {
        let ops = observed.get(&c.name).expect("observed case");
        assert_eq!(ops.len(), c.ops.len(), "case {}", c.name);
        let timebase = timebase_of(c);

        for (i, op_text) in c.ops.iter().enumerate() {
            let legacy = &ops[i];
            assert_eq!(legacy["op"].as_str().unwrap(), op_text, "case {}", c.name);
            let mut parts = op_text.split_whitespace();
            let mut op = parts.next().unwrap();
            let mut tell = c.tell;
            if op == "at" {
                tell = parts.next().unwrap().parse().unwrap();
                op = parts.next().unwrap();
            }
            let calls: Vec<String> = legacy["calls"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            let called = |prefix: &str| calls.iter().any(|s| s.starts_with(prefix));

            let mut b = build_legacy_case(c);
            let dep = departures
                .get(&(c.name.as_str(), op_text.as_str()))
                .copied();
            if dep.is_some() {
                departed.insert((c.name.clone(), op_text.clone()));
            }

            match op {
                "frametime" => {
                    assert_eq!(
                        legacy_frame_time(&timebase, tell, true),
                        legacy["start"].as_i64().unwrap() as i32,
                        "{}: {}",
                        c.name,
                        op_text
                    );
                    assert_eq!(
                        legacy_frame_time(&timebase, tell, false),
                        legacy["end"].as_i64().unwrap() as i32,
                        "{}: {}",
                        c.name,
                        op_text
                    );
                }
                "setstart" | "setend" => {
                    let offset: i32 = parts.next().unwrap().parse().unwrap();
                    let end = op == "setend";
                    let before = b.session.history_size();
                    if c.state != VideoState::None {
                        let value = legacy_insert_time_from_video(&timebase, tell, !end, offset);
                        let done = set_times_from_video(&mut b.session, end, value);
                        assert_eq!(
                            done.is_ok(),
                            called("SetModified"),
                            "{}: {}",
                            c.name,
                            op_text
                        );
                    }
                    if dep.is_some() {
                        assert!(called("SetModified"), "{}: {}", c.name, op_text);
                        assert_eq!(b.session.history_size(), before, "{}: {}", c.name, op_text);
                    } else {
                        assert_eq!(
                            b.session.history_size(),
                            before + usize::from(called("SetModified")),
                            "{}: {}",
                            c.name,
                            op_text
                        );
                    }
                    let lines: Vec<_> = b.session.document().lines().collect();
                    let times = legacy["lines"].as_array().unwrap();
                    assert_eq!(times.len(), lines.len(), "{}: {}", c.name, op_text);
                    for (r, l) in lines.iter().enumerate() {
                        assert_eq!(
                            (l.start.value.microseconds() / 1000) as i32,
                            times[r][0].as_i64().unwrap() as i32,
                            "{}: {} row {r} start",
                            c.name,
                            op_text
                        );
                        assert_eq!(
                            (l.end.value.microseconds() / 1000) as i32,
                            times[r][1].as_i64().unwrap() as i32,
                            "{}: {} row {r} end",
                            c.name,
                            op_text
                        );
                    }
                }
                "selvideo" => {
                    if c.state == VideoState::None {
                        assert_eq!(
                            legacy["current"].as_i64().unwrap() as i32,
                            c.active,
                            "{}: {}",
                            c.name,
                            op_text
                        );
                    } else if let Some(expected_row) = dep {
                        let id = line_at_video_time(
                            b.session.document(),
                            |id| !b.hidden.contains(&id),
                            tell,
                            c.duration,
                        );
                        let row = id.map(|x| row_of(&b.ids, x));
                        assert_eq!(row, expected_row, "{}: {}", c.name, op_text);
                        let legacy_current = legacy["current"].as_i64().unwrap() as i32;
                        assert_ne!(row, Some(legacy_current), "{}: {}", c.name, op_text);
                        assert!(
                            b.hidden.contains(&b.ids[legacy_current as usize]),
                            "{}: {}",
                            c.name,
                            op_text
                        );
                    } else {
                        let id = line_at_video_time(
                            b.session.document(),
                            |id| !b.hidden.contains(&id),
                            tell,
                            c.duration,
                        )
                        .expect("line at video time");
                        let row = row_of(&b.ids, id);
                        assert_eq!(
                            row,
                            legacy["current"].as_i64().unwrap() as i32,
                            "{}: {}",
                            c.name,
                            op_text
                        );
                        assert_eq!(
                            vec![row],
                            json_i32_vec(&legacy["selected"]),
                            "{}: {}",
                            c.name,
                            op_text
                        );
                    }
                }
                "selvisible" => {
                    let ignore: i32 = parts.next().unwrap().parse().unwrap();
                    let time = if c.state == VideoState::None { 0 } else { tell };
                    let active_line = b.session.draft_record().unwrap_or_else(|| {
                        (**b.session.document().lines().nth(c.active as usize).unwrap()).clone()
                    });
                    let found = lines_shown_on_video(
                        b.session.document(),
                        |id| ignore != 0 || !b.hidden.contains(&id),
                        Some(&active_line),
                        time,
                    );
                    let rows: Vec<i32> = found.iter().map(|&id| row_of(&b.ids, id)).collect();
                    assert_eq!(
                        rows,
                        json_i32_vec(&legacy["selected"]),
                        "{}: {}",
                        c.name,
                        op_text
                    );
                    assert_eq!(
                        rows.first().copied().unwrap_or(c.active),
                        legacy["current"].as_i64().unwrap() as i32,
                        "{}: {}",
                        c.name,
                        op_text
                    );
                }
                "snap" => {
                    let which = parts.next().unwrap();
                    let abox: i32 = parts.next().unwrap().parse().unwrap();
                    let start = which == "start";
                    let edit = json_i32_vec(&legacy["edit"]);
                    let start_ms = if c.has_edit_line {
                        c.edit_start
                    } else {
                        c.lines[c.active as usize].start
                    };
                    let end_ms = if c.has_edit_line {
                        c.edit_end
                    } else {
                        c.lines[c.active as usize].end
                    };
                    if abox == 0 {
                        assert!(!called("Send"), "{}: {}", c.name, op_text);
                    } else {
                        let snap_times: Vec<i32> = c
                            .keyframes
                            .iter()
                            .map(|&k| timebase.start_time_for(timebase.frame_at(k)))
                            .collect();
                        let spans = spans_of(c);
                        let ctx = KeyframeSnapContext {
                            keyframes_ms: &c.keyframes,
                            keyframe_snap_ms: &snap_times,
                            lines: &spans,
                            active: c.active,
                            inactive_lines_mode: c.inactive,
                        };
                        let snapped = legacy_keyframe_snap(&ctx, start_ms, end_ms, start);
                        if let Some(expected_val) = dep {
                            assert!(
                                !called("Send Snapping to keyframe"),
                                "{}: {}",
                                c.name,
                                op_text
                            );
                            assert_eq!(edit[0], start_ms, "{}: {}", c.name, op_text);
                            assert_eq!(edit[1], end_ms, "{}: {}", c.name, op_text);
                            assert_eq!(snapped, expected_val, "{}: {}", c.name, op_text);
                        } else {
                            assert_eq!(
                                snapped.is_some(),
                                called("Send Snapping to keyframe"),
                                "{}: {}",
                                c.name,
                                op_text
                            );
                            assert_eq!(
                                if start {
                                    snapped.unwrap_or(start_ms)
                                } else {
                                    start_ms
                                },
                                edit[0],
                                "{}: {}",
                                c.name,
                                op_text
                            );
                            assert_eq!(
                                if start {
                                    end_ms
                                } else {
                                    snapped.unwrap_or(end_ms)
                                },
                                edit[1],
                                "{}: {}",
                                c.name,
                                op_text
                            );
                        }
                    }
                }
                "setline" => {
                    let row: i32 = parts.next().unwrap().parse().unwrap();
                    let seek: i32 = parts.next().unwrap().parse().unwrap();
                    let play: i32 = parts.next().unwrap().parse().unwrap();
                    let no_change_line: i32 = parts.next().unwrap().parse().unwrap();
                    let auto_play: i32 = parts.next().unwrap().parse().unwrap();
                    let abox: i32 = parts.next().unwrap().parse().unwrap();
                    let row_changed = row != c.active;
                    let line = followed_line(c, row, no_change_line != 0 && !row_changed);
                    let mut follow = follow_shown_line(
                        seek_after_from_i32(seek),
                        play_after_from_i32(play),
                        c.state,
                        row_changed,
                        no_change_line != 0,
                        auto_play != 0,
                        abox != 0,
                        line,
                    );
                    if let Some((_, ref mut end_ms)) = follow.play_video {
                        *end_ms = timebase.ms_at(timebase.frame_at(*end_ms) - 1);
                    }
                    assert_eq!(
                        follow,
                        follow_from_calls(&calls, c.state),
                        "{}: {}",
                        c.name,
                        op_text
                    );
                }
                "press" => {
                    let seek: i32 = parts.next().unwrap().parse().unwrap();
                    let play: i32 = parts.next().unwrap().parse().unwrap();
                    let dclick: i32 = parts.next().unwrap().parse().unwrap();
                    let ctrl: i32 = parts.next().unwrap().parse().unwrap();
                    let end_column: i32 = parts.next().unwrap().parse().unwrap();
                    let row_changed: i32 = parts.next().unwrap().parse().unwrap();
                    let abox: i32 = parts.next().unwrap().parse().unwrap();
                    let press = GridPress {
                        double_click: dclick != 0,
                        ctrl: ctrl != 0,
                        row_changed: row_changed != 0,
                        change_active: true,
                        end_column: end_column != 0,
                        tm_player: c.format == "tmp",
                        audio_box: abox != 0,
                    };
                    let follow = follow_grid_press(
                        seek_after_from_i32(seek),
                        play_after_from_i32(play),
                        c.state,
                        press,
                        followed_line(c, c.active, true),
                    );
                    assert_eq!(
                        follow,
                        follow_from_calls(&calls, c.state),
                        "{}: {}",
                        c.name,
                        op_text
                    );
                }
                "edit" => {
                    let seek: i32 = parts.next().unwrap().parse().unwrap();
                    let visual: i32 = parts.next().unwrap().parse().unwrap();
                    let follow = follow_edit(
                        seek_after_from_i32(seek),
                        c.state,
                        visual > 0,
                        followed_line(c, c.active, true),
                    );
                    assert_eq!(
                        follow,
                        follow_from_calls(&calls, c.state),
                        "{}: {}",
                        c.name,
                        op_text
                    );
                }
                other => panic!("unknown op {other}"),
            }
            *compared.entry(op.to_string()).or_default() += 1;
        }
    }

    assert_eq!(departed.len(), departures.len());
    for op in [
        "frametime",
        "setstart",
        "setend",
        "selvideo",
        "selvisible",
        "snap",
        "setline",
        "press",
        "edit",
    ] {
        assert!(*compared.get(op).unwrap_or(&0) > 0, "missing op {op}");
    }
}

fn virtual_clock_origin() -> std::time::Instant {
    std::time::Instant::now()
}

fn synthetic_video_and_timebase(
    spec: &str,
    fps: f64,
) -> (Box<dyn hikari_video::frame::VideoDecoder>, LegacyTimebase) {
    let spec_data = hikari_video::sources::parse_dummy_video(spec).expect("valid video spec");
    let tb = LegacyTimebase::new(
        hikari_video::sources::dummy_video_timecodes(&spec_data),
        fps,
    );
    let decoder = hikari_video::sources::DummyVideoDecoder::new(spec_data);
    (Box::new(decoder), tb)
}

// parity: video_timing_workflow
#[test]
fn video_timing_workflow_steps_frames_times_lines_selects_and_undoes() {
    use hikari_video::playback::VideoSession;
    use hikari_video::sources::resolve_media_associations;
    use hikari_video::timing::zero_it;

    let script = concat!(
        "[Script Info]\r\n",
        "ScriptType: v4.00+\r\n",
        "PlayResX: 320\r\n",
        "PlayResY: 240\r\n",
        "Video File: ep1.mkv\r\n",
        "\r\n",
        "[V4+ Styles]\r\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
        "MarginR, MarginV, Encoding\r\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\r\n",
        "\r\n",
        "[Events]\r\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
        "Dialogue: 0,0:00:00.00,0:00:00.10,Default,,0,0,0,,first\r\n",
        "Dialogue: 0,0:00:00.20,0:00:00.30,Default,,0,0,0,,second\r\n",
    );
    let mut session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
    let assoc = resolve_media_associations(
        session.document(),
        "/work/ep1.ass",
        |p| p == "/work/ep1.mkv",
        false,
    );
    assert_eq!(
        assoc.video.and_then(|r| r.resolved).as_deref(),
        Some("/work/ep1.mkv")
    );

    let (decoder, tb) =
        synthetic_video_and_timebase("?dummy:24000/1001:48:320:240:0:0:0:", 24_000.0 / 1001.0);
    let t0 = virtual_clock_origin();
    let mut video = VideoSession::new(t0);
    video.open_decoder(decoder, t0).expect("open");
    assert_eq!(video.frame_count(), 48);
    assert_eq!(video.current_frame(), 0);

    let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    assert_eq!(ids.len(), 2);
    select_ids(&mut session, &[ids[0]], ids[0]);

    for _ in 0..12 {
        video.step_frames(1, t0).expect("step next");
    }
    assert_eq!(video.current_frame(), 12);
    let frame12_ms = (video.frame_start_us(12).expect("f12") / 1_000) as i32;
    set_times_from_video(
        &mut session,
        false,
        zero_it(legacy_frame_time(&tb, frame12_ms, true)),
    )
    .expect("set line 0 start");

    for _ in 0..12 {
        video.step_frames(1, t0).expect("step next");
    }
    assert_eq!(video.current_frame(), 24);
    let frame24_ms = (video.frame_start_us(24).expect("f24") / 1_000) as i32;
    set_times_from_video(
        &mut session,
        true,
        zero_it(legacy_frame_time(&tb, frame24_ms, false)),
    )
    .expect("set line 0 end");

    select_ids(&mut session, &[ids[1]], ids[1]);
    set_times_from_video(
        &mut session,
        false,
        zero_it(legacy_frame_time(&tb, frame24_ms, true)),
    )
    .expect("set line 1 start");

    for _ in 0..12 {
        video.step_frames(1, t0).expect("step next");
    }
    assert_eq!(video.current_frame(), 36);
    let frame36_ms = (video.frame_start_us(36).expect("f36") / 1_000) as i32;
    set_times_from_video(
        &mut session,
        true,
        zero_it(legacy_frame_time(&tb, frame36_ms, false)),
    )
    .expect("set line 1 end");

    for _ in 0..24 {
        video.step_frames(-1, t0).expect("step prev");
    }
    assert_eq!(video.current_frame(), 12);
    let selected = line_at_video_time(session.document(), |_| true, frame12_ms, tb.ms_at(47))
        .expect("line at frame 12");
    select_ids(&mut session, &[selected], selected);
    assert_eq!(session.selection().active, Some(ids[0]));

    assert_eq!(line_times_ms(&session, 0), (480, 1020));
    assert_eq!(line_times_ms(&session, 1), (980, 1520));

    let step_names: Vec<String> = session
        .history_steps()
        .iter()
        .map(|s| String::from_utf8_lossy(&s.name).into_owned())
        .collect();
    assert_eq!(step_names.len(), 5);
    assert_eq!(step_names[1], "Setting start time");
    assert_eq!(step_names[2], "Setting end time");
    assert_eq!(step_names[3], "Setting start time");
    assert_eq!(step_names[4], "Setting end time");

    assert!(session.undo());
    assert_eq!(line_times_ms(&session, 1), (980, 980));
}
