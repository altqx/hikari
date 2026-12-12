use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{Command, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::SharedLine;
use hikari_visual_tools::perspective::{
    PLANE_KEY, TextMeasure, convex, extradata_value, parse_plane, with_extradata,
};
use hikari_visual_tools::perspective_tracking::{
    PowerPin, PowerPinProblem, TrackingOptions, TrackingProblem, apply_tracking, check_tracking,
    derive_power_pin_track, parse_power_pin, write_power_pin,
};
use hikari_visual_tools::{LegacyTimebase, PointF};

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let size = style.font_size;
        let points = text.chars().count() as f64;
        Some(TextExtents {
            width: points * size / 2.0,
            height: size,
            descent: size / 5.0,
            ext_lead: 0.0,
        })
    }
}

fn corpus_video() -> LegacyTimebase {
    let starts: Vec<i32> = (0..2398)
        .map(|i| (i64::from(i) * 1001 / 24) as i32)
        .collect();
    LegacyTimebase::new(starts, 24000.0 / 1001.0)
}

fn signs(lines: &[&str]) -> String {
    let mut out = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Sign,Arial,48,&H0000FFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,1,0,8,\
10,10,10,1\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn select_all(session: &mut DocumentSession) {
    let ids: BTreeSet<_> = session.document().lines().map(|l| l.id).collect();
    let first = session.document().lines().next().map(|l| l.id);
    session.set_selection(Selection {
        active: first,
        selected: ids,
        anchor: first,
        extent: None,
    });
}

fn text_at(d: &SubtitleDocument, row: usize) -> String {
    String::from_utf8(d.lines().nth(row).unwrap().text.clone()).unwrap()
}

fn tag_val(text: &str, name: &str, initial: f64) -> f64 {
    let head = match text.find('}') {
        Some(end) => &text[..end],
        None => text,
    };
    let mut pos = 0;
    while let Some(rel) = head[pos..].find('\\') {
        let at = pos + rel;
        let rest = &head[at + 1..];
        if let Some(after) = rest.strip_prefix(name)
            && let Some(&b) = after.as_bytes().first()
            && (b.is_ascii_digit() || b == b'-' || b == b'(')
        {
            let slice = if b == b'(' { &after[1..] } else { after };
            let mut end = 0;
            let bs = slice.as_bytes();
            if end < bs.len() && (bs[end] == b'-' || bs[end] == b'+') {
                end += 1;
            }
            while end < bs.len() && (bs[end].is_ascii_digit() || bs[end] == b'.') {
                end += 1;
            }
            if let Ok(v) = slice[..end].parse::<f64>() {
                return v;
            }
        }
        pos = at + 1;
    }
    initial
}

fn second_val(text: &str, name: &str) -> f64 {
    let needle = format!("\\{name}(");
    let Some(at) = text.find(&needle) else {
        return f64::NAN;
    };
    let Some(rel) = text[at..].find(',') else {
        return f64::NAN;
    };
    let slice = &text[at + rel + 1..];
    let bs = slice.as_bytes();
    let mut end = 0;
    if end < bs.len() && (bs[end] == b'-' || bs[end] == b'+') {
        end += 1;
    }
    while end < bs.len() && (bs[end].is_ascii_digit() || bs[end] == b'.') {
        end += 1;
    }
    slice[..end].parse::<f64>().unwrap_or(f64::NAN)
}

fn pin(corner: i32, xs: &[i32], y: i32) -> String {
    let mut out = format!(
        "Effects\tCC Power Pin #1\tCC Power Pin-000{corner}\n\tFrame\tX pixels\tY pixels\n"
    );
    for (i, &x) in xs.iter().enumerate() {
        out.push_str(&format!("\t{i}\t{x}\t{y}\n"));
    }
    out.push('\n');
    out
}

fn power_pin(width: i32, height: i32, scale: i32) -> String {
    let s = |v: &[i32]| -> Vec<i32> { v.iter().map(|&x| x / scale).collect() };
    format!(
        "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t23.976\n\
\tSource Width\t{width}\n\tSource Height\t{height}\n\
\tSource Pixel Aspect Ratio\t1\n\tComp Pixel Aspect Ratio\t1\n\n{}{}{}{}End of Keyframe Data\n",
        pin(2, &s(&[600, 610, 620, 630, 640]), 300 / scale),
        pin(3, &s(&[1000, 1010, 1020, 1030, 1040]), 300 / scale),
        pin(4, &s(&[600, 610, 620, 630, 640]), 500 / scale),
        pin(5, &s(&[1000, 1010, 1020, 1030, 1040]), 500 / scale),
    )
}

fn parsed(data: &str) -> PowerPin {
    parse_power_pin(data.as_bytes()).expect("valid power pin")
}

fn options<'a>(m: &'a FixedMeasure) -> TrackingOptions<'a> {
    TrackingOptions {
        measure: TextMeasure {
            port: Some(m),
            ..TextMeasure::default()
        },
        video_width: 1920,
        video_height: 1080,
        ..TrackingOptions::default()
    }
}

const CORPUS_LINE: &str =
    "Dialogue: 3,0:00:14.00,0:00:14.21,Sign,,0,0,0,,{\\fad(80,0)\\pos(800,400)\\frx10\\fry-5}fbf";

fn expect_corpus_output(d: &SubtitleDocument) {
    let pos = [800.0, 810.01, 819.965, 829.864, 839.707];
    let fscx = [100.0, 99.443, 98.888, 98.334, 97.781];
    let fscy = [100.0, 99.728, 99.457, 99.185, 98.914];
    let fry = [-5.0, -5.014, -5.028, -5.042, -5.056];
    let frx = [10.0, 10.027, 10.055, 10.082, 10.11];
    let fax = [0.0, -0.005, -0.011, -0.017, -0.022];
    let xbord = [1.0, 0.99, 0.99, 0.98, 0.98];
    let ybord = [1.0, 1.0, 0.99, 0.99, 0.99];
    let alpha: [Option<&str>; 5] = [Some("\\alpha&HD3&"), Some("\\alpha&H50&"), None, None, None];
    let starts = [13993.0, 14035.0, 14076.0, 14118.0, 14160.0];
    assert_eq!(d.lines().count(), 5);
    for i in 0..5 {
        let out = text_at(d, i);
        assert!((tag_val(&out, "pos", 0.0) - pos[i]).abs() < 0.006, "{out}");
        assert!((second_val(&out, "pos") - 400.0).abs() < 0.006, "{out}");
        assert!((tag_val(&out, "org", 0.0) - 800.0).abs() < 0.006, "{out}");
        assert!((second_val(&out, "org") - 400.0).abs() < 0.006, "{out}");
        assert!(
            (tag_val(&out, "fscx", 100.0) - fscx[i]).abs() < 0.006,
            "{out}"
        );
        assert!(
            (tag_val(&out, "fscy", 100.0) - fscy[i]).abs() < 0.006,
            "{out}"
        );
        assert!((tag_val(&out, "fry", 0.0) - fry[i]).abs() < 0.0006, "{out}");
        assert!((tag_val(&out, "frx", 0.0) - frx[i]).abs() < 0.0006, "{out}");
        assert!((tag_val(&out, "fax", 0.0) - fax[i]).abs() < 0.0006, "{out}");
        assert!((tag_val(&out, "frz", 0.0) - 0.0).abs() < 0.0006, "{out}");
        assert!(
            (tag_val(&out, "xbord", 1.0) - xbord[i]).abs() < 0.006,
            "{out}"
        );
        assert!(
            (tag_val(&out, "ybord", 1.0) - ybord[i]).abs() < 0.006,
            "{out}"
        );
        assert!(!out.contains("\\fad"), "{out}");
        if let Some(a) = alpha[i] {
            assert!(out.contains(a), "{out}");
        } else {
            assert!(!out.contains("\\alpha"), "{out}");
        }
        assert!(out.ends_with("}fbf"), "{out}");
        let line = d.lines().nth(i).unwrap();
        assert!((line.start.value.microseconds() as f64 / 1000.0 - starts[i]).abs() < 10.0);
        let plane = parse_plane(extradata_value(&line.extra, PLANE_KEY).unwrap_or(b"")).unwrap();
        let x = 600.0 + 10.0 * i as f32;
        assert_eq!(plane[0].x, x);
        assert_eq!(plane[0].y, 300.0);
        assert_eq!(plane[2].x, x + 400.0);
        assert_eq!(plane[2].y, 500.0);
    }
}

fn set_plane(session: &mut DocumentSession, row: usize, plane: &[u8]) {
    let id = session.document().lines().nth(row).unwrap().id;
    let mut touched = BTreeSet::new();
    touched.insert(id);
    let rev = session.revision();
    let plane_vec = plane.to_vec();
    assert!(
        session
            .run(Command::new(
                b"Plane".to_vec(),
                rev,
                touched,
                false,
                move |d| {
                    let Some(mut line) = d.line(id).map(|l| (**l).clone()) else {
                        return false;
                    };
                    line.extra = with_extradata(line.extra, PLANE_KEY, plane_vec.clone());
                    d.replace_line(SharedLine::new(line))
                }
            ))
            .is_ok()
    );
}

// parity: PowerPinData.ReadsTheFourCornersAndTheSource
#[test]
fn power_pin_data_reads_the_four_corners_and_the_source() {
    let data = parsed(&power_pin(1920, 1080, 1));
    assert_eq!(data.frames.len(), 5);
    assert!((data.fps - 23.976).abs() < 1e-9);
    assert_eq!(data.width, 1920);
    assert_eq!(data.height, 1080);
    let second = [
        PointF::new(610.0, 300.0),
        PointF::new(1010.0, 300.0),
        PointF::new(1010.0, 500.0),
        PointF::new(610.0, 500.0),
    ];
    assert_eq!(data.frames[1], second);
}

// parity: PowerPinData.AnythingElseIsRefused
#[test]
fn power_pin_data_anything_else_is_refused() {
    assert!(parse_power_pin(b"").is_none());
    assert!(
        parse_power_pin(
            b"Effects\tADBE Corner Pin #1\tADBE Corner Pin-0001\n\tFrame\tX pixels\tY pixels\n\t0\t600\t300\n"
        )
        .is_none()
    );
    let mismatched = format!(
        "{}{}{}{}",
        pin(2, &[1, 2], 0),
        pin(3, &[1, 2], 0),
        pin(4, &[1, 2], 0),
        pin(5, &[1], 0)
    );
    assert!(parse_power_pin(mismatched.as_bytes()).is_none());
    let missing = format!("{}{}{}", pin(2, &[1], 0), pin(3, &[1], 0), pin(4, &[1], 0));
    assert!(parse_power_pin(missing.as_bytes()).is_none());
}

// parity: PerspectiveTracking.TracksTheCorpusLineAsPerspectiveMotionDoes
#[test]
fn perspective_tracking_tracks_the_corpus_line_as_perspective_motion_does() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    assert!(
        apply_tracking(
            &mut session,
            &corpus_video(),
            &parsed(&power_pin(1920, 1080, 1)),
            &options(&m),
            None
        )
        .is_ok()
    );
    expect_corpus_output(session.document());
}

// parity: PerspectiveTracking.DataTrackedAtAnotherSizeIsScaledToTheVideo
#[test]
fn perspective_tracking_data_tracked_at_another_size_is_scaled_to_the_video() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    assert!(
        apply_tracking(
            &mut session,
            &corpus_video(),
            &parsed(&power_pin(960, 540, 2)),
            &options(&m),
            None
        )
        .is_ok()
    );
    expect_corpus_output(session.document());
}

// parity: PerspectiveTracking.IsOneUndoStepAndSelectsTheTrackedLines
#[test]
fn perspective_tracking_is_one_undo_step_and_selects_the_tracked_lines() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    let before = session.document().lines().next().unwrap().text.clone();
    assert!(
        apply_tracking(
            &mut session,
            &corpus_video(),
            &parsed(&power_pin(1920, 1080, 1)),
            &options(&m),
            None
        )
        .is_ok()
    );
    assert_eq!(
        String::from_utf8_lossy(&session.history_steps().last().unwrap().name),
        "Perspective tracking"
    );
    assert_eq!(session.selection().selected.len(), 5);
    assert!(session.undo());
    assert_eq!(session.document().lines().count(), 1);
    assert_eq!(session.document().lines().next().unwrap().text, before);
    assert!(session.document().lines().next().unwrap().extra.is_empty());
}

// parity: PerspectiveTracking.TheDataMustCoverTheSelectedFrames
#[test]
fn perspective_tracking_the_data_must_cover_the_selected_frames() {
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    let data = parsed(&power_pin(1920, 1080, 1));
    let mut longer = data.clone();
    longer.frames.push(*data.frames.last().unwrap());
    let check = check_tracking(&session, &corpus_video(), &longer, 1, None);
    assert_eq!(check.problem, Some(TrackingProblem::Length));
    assert_eq!(check.frames.count, 5);
    assert!(
        check_tracking(&session, &corpus_video(), &data, 1, None)
            .problem
            .is_none()
    );
    let m = FixedMeasure;
    assert!(apply_tracking(&mut session, &corpus_video(), &longer, &options(&m), None).is_err());
    assert_eq!(session.document().lines().count(), 1);
}

// parity: PerspectiveTracking.OverlappingLinesMustAllShowAtTheRelativeFrame
#[test]
fn perspective_tracking_overlapping_lines_must_all_show_at_the_relative_frame() {
    let mut session = DocumentSession::new(
        load(&signs(&[
            "Dialogue: 0,0:00:14.00,0:00:14.21,Sign,,0,0,0,,{\\pos(800,400)}a",
            "Dialogue: 0,0:00:14.10,0:00:14.21,Sign,,0,0,0,,{\\pos(800,450)}b",
        ])),
        false,
    );
    select_all(&mut session);
    let data = parsed(&power_pin(1920, 1080, 1));
    let first = check_tracking(&session, &corpus_video(), &data, 1, None);
    assert_eq!(first.problem, Some(TrackingProblem::Overlap));
    assert_eq!(first.row, 2);
    assert!(
        check_tracking(&session, &corpus_video(), &data, 4, None)
            .problem
            .is_none()
    );
}

// parity: PerspectiveTracking.ClipsFollowThePlane
#[test]
fn perspective_tracking_clips_follow_the_plane() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(
        load(&signs(&[
            "Dialogue: 3,0:00:14.00,0:00:14.21,Sign,,0,0,0,,{\\pos(800,400)\\frx10\\clip(700,350,900,450)}fbf",
        ])),
        false,
    );
    select_all(&mut session);
    assert!(
        apply_tracking(
            &mut session,
            &corpus_video(),
            &parsed(&power_pin(1920, 1080, 1)),
            &options(&m),
            None
        )
        .is_ok()
    );
    let t0 = text_at(session.document(), 0);
    let t4 = text_at(session.document(), 4);
    assert!(
        t0.contains("\\clip(m 700 350 l 900 350 900 450 700 450)"),
        "{t0}"
    );
    assert!(
        t4.contains("\\clip(m 740 350 l 940 350 940 450 740 450)"),
        "{t4}"
    );
}

// parity: PerspectiveTracking.OutlinesCanKeepTheirSize
#[test]
fn perspective_tracking_outlines_can_keep_their_size() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    let mut o = options(&m);
    o.scale_borders = false;
    assert!(
        apply_tracking(
            &mut session,
            &corpus_video(),
            &parsed(&power_pin(1920, 1080, 1)),
            &o,
            None
        )
        .is_ok()
    );
    let last = text_at(session.document(), 4);
    assert!((tag_val(&last, "xbord", 1.0) - 1.0).abs() < 1e-9, "{last}");
    assert!(
        (tag_val(&last, "fscx", 100.0) - 97.781).abs() < 0.006,
        "{last}"
    );
}

// parity: PerspectiveTracking.PowerPinFromTrackedLinesReadsBackAsTheirPlanes
#[test]
fn perspective_tracking_power_pin_from_tracked_lines_reads_back_as_their_planes() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    assert!(
        apply_tracking(
            &mut session,
            &corpus_video(),
            &parsed(&power_pin(1920, 1080, 1)),
            &options(&m),
            None
        )
        .is_ok()
    );
    select_all(&mut session);
    let text = derive_power_pin_track(
        &session,
        &corpus_video(),
        23.976,
        1080,
        options(&m).measure,
        None,
    )
    .unwrap();
    let back = parsed(&String::from_utf8(text).unwrap());
    assert_eq!(back.width, 1920);
    assert_eq!(back.height, 1080);
    assert_eq!(back.fps, 23.976);
    assert_eq!(back.frames.len(), session.document().lines().count());
    for (i, frame) in back.frames.iter().enumerate() {
        let line = session.document().lines().nth(i).unwrap();
        let plane = parse_plane(extradata_value(&line.extra, PLANE_KEY).unwrap()).unwrap();
        for c in 0..4 {
            assert_eq!(frame[c].x, plane[c].x);
            assert_eq!(frame[c].y, plane[c].y);
        }
    }
}

// parity: PerspectiveTracking.PowerPinIsWrittenAsDerivePerspectiveTrackWritesIt
#[test]
fn perspective_tracking_power_pin_is_written_as_derive_perspective_track_writes_it() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(
        load(&signs(&[
            "Dialogue: 0,0:00:14.00,0:00:14.05,Sign,,0,0,0,,{\\pos(800,400)}a",
            "Dialogue: 0,0:00:14.13,0:00:14.17,Sign,,0,0,0,,{\\pos(800,400)}b",
        ])),
        false,
    );
    set_plane(&mut session, 0, b"600.5;300|1000;300.25|1000;500|600;500");
    set_plane(&mut session, 1, b"610;-3|1010;300|1010;500|610;500");
    select_all(&mut session);
    let text = derive_power_pin_track(
        &session,
        &corpus_video(),
        23.976,
        1080,
        options(&m).measure,
        None,
    )
    .unwrap();
    let expected = "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t23.976\n\
\tSource Width\t1920\n\tSource Height\t1080\n\tSource Pixel Aspect Ratio\t1\n\
\tComp Pixel Aspect Ratio\t1\n\n\
Effects\tCC Power Pin #1\tCC Power Pin-0002\n\tFrame\tX pixels\tY pixels\n\
\t0\t600.5\t300\n\t1\t600.5\t300\n\t2\t600.5\t300\n\t3\t610\t-3\n\n\
Effects\tCC Power Pin #1\tCC Power Pin-0003\n\tFrame\tX pixels\tY pixels\n\
\t0\t1000\t300.25\n\t1\t1000\t300.25\n\t2\t1000\t300.25\n\t3\t1010\t300\n\n\
Effects\tCC Power Pin #1\tCC Power Pin-0004\n\tFrame\tX pixels\tY pixels\n\
\t0\t600\t500\n\t1\t600\t500\n\t2\t600\t500\n\t3\t610\t500\n\n\
Effects\tCC Power Pin #1\tCC Power Pin-0005\n\tFrame\tX pixels\tY pixels\n\
\t0\t1000\t500\n\t1\t1000\t500\n\t2\t1000\t500\n\t3\t1010\t500\n\n\
End of Keyframe Data";
    assert_eq!(String::from_utf8(text).unwrap(), expected);
}

// parity: PerspectiveTracking.PowerPinFallsBackToTheTagsAndRefusesWhatItCannotRead
#[test]
fn perspective_tracking_power_pin_falls_back_to_the_tags_and_refuses_what_it_cannot_read() {
    let m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut session);
    let text = derive_power_pin_track(
        &session,
        &corpus_video(),
        23.976,
        1080,
        options(&m).measure,
        None,
    )
    .unwrap();
    let p = parsed(&String::from_utf8(text).unwrap());
    assert_eq!(p.frames.len(), 5);
    assert!(convex(&p.frames[0]));
    assert_eq!(p.frames[0], *p.frames.last().unwrap());
    assert_eq!(
        parsed(&String::from_utf8(write_power_pin(&p)).unwrap()).frames,
        p.frames
    );

    let mut moving = DocumentSession::new(
        load(&signs(&[
            "Dialogue: 0,0:00:14.00,0:00:14.21,Sign,,0,0,0,,{\\move(1,2,3,4)}a",
        ])),
        false,
    );
    select_all(&mut moving);
    assert_eq!(
        derive_power_pin_track(
            &moving,
            &corpus_video(),
            23.976,
            1080,
            options(&m).measure,
            None
        )
        .unwrap_err()
        .problem,
        PowerPinProblem::Move
    );

    let mut overlapping = DocumentSession::new(load(&signs(&[CORPUS_LINE, CORPUS_LINE])), false);
    select_all(&mut overlapping);
    let overlap = derive_power_pin_track(
        &overlapping,
        &corpus_video(),
        23.976,
        1080,
        options(&m).measure,
        None,
    )
    .unwrap_err();
    assert_eq!(overlap.problem, PowerPinProblem::Overlap);
    assert_eq!(overlap.row, 2);

    let mut unmeasured = DocumentSession::new(load(&signs(&[CORPUS_LINE])), false);
    select_all(&mut unmeasured);
    assert_eq!(
        derive_power_pin_track(
            &unmeasured,
            &corpus_video(),
            23.976,
            1080,
            TextMeasure::default(),
            None
        )
        .unwrap_err()
        .problem,
        PowerPinProblem::Unmeasured
    );
}
