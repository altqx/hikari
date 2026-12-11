use std::f64::consts::PI;

use hikari_visual_tools::{
    CLIP_POINT_FORMAT, DEFAULT_SMOOTHING, IntRect, Key, PointF, Pointer, PointerButton,
    PointerKind, Segment, SegmentEdit, ToolNotice, VectorCallbacks, VectorEditor, VectorFrame,
    VectorPoint, fit_stroke, freehand_tolerance, keys, parse_vector_points,
    serialize_vector_points,
};

fn plain_frame() -> VectorFrame {
    VectorFrame {
        video_rect: IntRect {
            left: 0,
            top: 0,
            right: 640,
            bottom: 360,
        },
        ..VectorFrame::default()
    }
}

fn text(points: &[VectorPoint]) -> String {
    serialize_vector_points(points, CLIP_POINT_FORMAT, PointF::default())
}

fn normalised(drawing: &str) -> String {
    text(&parse_vector_points(drawing))
}

fn on_cubic(c: &[PointF; 4], t: f32) -> PointF {
    let s = 1.0 - t;
    PointF::new(
        s * s * s * c[0].x
            + 3.0 * s * s * t * c[1].x
            + 3.0 * s * t * t * c[2].x
            + t * t * t * c[3].x,
        s * s * s * c[0].y
            + 3.0 * s * s * t * c[1].y
            + 3.0 * s * t * t * c[2].y
            + t * t * t * c[3].y,
    )
}

fn distance_to_fit(p: PointF, fit: &[[PointF; 4]]) -> f64 {
    let mut best = f64::INFINITY;
    for c in fit {
        for k in 0..=400 {
            let q = on_cubic(c, (k as f32) / 400.0);
            best = best.min(f64::from(p.x - q.x).hypot(f64::from(p.y - q.y)));
        }
    }
    best
}

fn wave() -> Vec<PointF> {
    (0..=200)
        .map(|i| {
            PointF::new(
                (i * 2) as f32,
                (100.0 + 40.0 * (f64::from(i) * PI / 50.0).sin()) as f32,
            )
        })
        .collect()
}

#[derive(Default)]
struct Recorder {
    previews: i32,
    commits: i32,
}

impl VectorCallbacks for Recorder {
    fn apply(&mut self, _points: &[VectorPoint], commit: bool) {
        if commit {
            self.commits += 1;
        } else {
            self.previews += 1;
        }
    }

    fn bell(&mut self) {}
    fn notice(&mut self, _notice: ToolNotice) {}
}

fn press(x: i32, y: i32, button: PointerButton) -> Pointer {
    Pointer {
        kind: PointerKind::Press,
        x,
        y,
        button,
        left_down: button == PointerButton::Left,
        right_down: button == PointerButton::Right,
        ..Pointer::default()
    }
}

fn drag(x: i32, y: i32) -> Pointer {
    Pointer {
        x,
        y,
        left_down: true,
        ..Pointer::default()
    }
}

fn release(x: i32, y: i32) -> Pointer {
    Pointer {
        kind: PointerKind::Release,
        x,
        y,
        button: PointerButton::Left,
        ..Pointer::default()
    }
}

fn draw_wave(editor: &mut VectorEditor, recorder: &mut Recorder) {
    let frame = plain_frame();
    let samples = wave();
    editor.pointer(
        &press(
            samples[0].x as i32,
            samples[0].y as i32,
            PointerButton::Left,
        ),
        &frame,
        recorder,
    );
    for p in &samples {
        editor.pointer(&drag(p.x as i32, p.y as i32), &frame, recorder);
    }
    let last = *samples.last().unwrap();
    editor.pointer(&release(last.x as i32, last.y as i32), &frame, recorder);
}

// parity: FreehandFit.SmoothingSetsTheTolerance
#[test]
fn smoothing_sets_the_tolerance() {
    assert_eq!(freehand_tolerance(0), 0.5);
    assert_eq!(
        freehand_tolerance(DEFAULT_SMOOTHING),
        0.5 + 45.0 * 45.0 / 400.0
    );
    assert_eq!(freehand_tolerance(100), 25.5);
    assert_eq!(freehand_tolerance(-3), freehand_tolerance(0));
    assert_eq!(freehand_tolerance(250), freehand_tolerance(100));
}

// parity: FreehandFit.AStraightStrokeIsOneCurveBetweenItsEnds
#[test]
fn a_straight_stroke_is_one_curve_between_its_ends() {
    let line: Vec<PointF> = (0..=50)
        .map(|i| PointF::new((10 + i * 3) as f32, (20 + i) as f32))
        .collect();
    let fit = fit_stroke(&line, 1.0);
    assert_eq!(fit.len(), 1);
    assert_eq!(fit[0][0], line[0]);
    assert_eq!(fit[0][3], *line.last().unwrap());
}

// parity: FreehandFit.EverySampleIsWithinTheTolerance
#[test]
fn every_sample_is_within_the_tolerance() {
    let samples = wave();
    for tolerance in [0.5, 2.0, 8.0] {
        let fit = fit_stroke(&samples, tolerance);
        assert!(!fit.is_empty());
        assert_eq!(fit[0][0], samples[0]);
        assert_eq!(fit.last().unwrap()[3], *samples.last().unwrap());
        for i in 1..fit.len() {
            assert_eq!(fit[i][0], fit[i - 1][3]);
        }
        for &p in &samples {
            assert!(distance_to_fit(p, &fit) <= tolerance * 1.01, "{tolerance}");
        }
    }
}

// parity: FreehandFit.MoreSmoothingGivesFewerCurves
#[test]
fn more_smoothing_gives_fewer_curves() {
    let samples = wave();
    assert!(
        fit_stroke(&samples, freehand_tolerance(0)).len()
            > fit_stroke(&samples, freehand_tolerance(100)).len()
    );
}

// parity: FreehandFit.AStrokeWithoutLengthHasNoCurves
#[test]
fn a_stroke_without_length_has_no_curves() {
    assert!(fit_stroke(&[], 1.0).is_empty());
    assert!(fit_stroke(&[PointF::new(5.0, 5.0)], 1.0).is_empty());
    assert!(
        fit_stroke(
            &[
                PointF::new(5.0, 5.0),
                PointF::new(5.0, 5.0),
                PointF::new(5.0, 5.0)
            ],
            1.0
        )
        .is_empty()
    );
}

// parity: FreehandStroke.AReleaseFitsTheStrokeAsOneCommit
#[test]
fn a_release_fits_the_stroke_as_one_commit() {
    let mut editor = VectorEditor::new();
    editor.points = parse_vector_points("m 10 10 l 50 10 l 50 50");
    editor.mode = VectorEditor::FREEHAND;
    let mut recorder = Recorder::default();
    draw_wave(&mut editor, &mut recorder);
    assert!(!editor.stroking());
    assert_eq!(recorder.previews, 1);
    assert_eq!(recorder.commits, 1);
    let curves = editor.stroke_curves().unwrap();
    assert!(curves > 0);
    assert_eq!(editor.points.len(), 3 + 1 + 3 * (curves as usize));
    assert_eq!(editor.points[3].kind, 'm');
    assert_eq!(editor.points[3].x, 0.0);
    assert_eq!(editor.points[3].y, 100.0);
    for (idx, pt) in editor.points[4..].iter().enumerate() {
        assert_eq!(pt.kind, 'b');
        assert_eq!(pt.start, idx.is_multiple_of(3));
    }
}

// parity: FreehandStroke.ARefitReplacesTheStrokeAndKeepsThePointsBeforeIt
#[test]
fn a_refit_replaces_the_stroke_and_keeps_the_points_before_it() {
    let mut editor = VectorEditor::new();
    editor.points = parse_vector_points("m 10 10 l 50 10 l 50 50");
    editor.mode = VectorEditor::FREEHAND;
    editor.smoothing = 100;
    let mut recorder = Recorder::default();
    draw_wave(&mut editor, &mut recorder);
    let smooth = editor.stroke_curves().unwrap();
    editor.smoothing = 0;
    assert!(editor.refit_stroke());
    let close = editor.stroke_curves().unwrap();
    assert!(close > smooth);
    assert_eq!(editor.points.len(), 3 + 1 + 3 * (close as usize));
    assert_eq!(
        text(&editor.points[..3]),
        normalised("m 10 10 l 50 10 l 50 50")
    );
    assert_eq!(recorder.commits, 1);
}

// parity: FreehandStroke.AnotherEditEndsTheRefits
#[test]
fn another_edit_ends_the_refits() {
    let mut editor = VectorEditor::new();
    editor.mode = VectorEditor::FREEHAND;
    let mut recorder = Recorder::default();
    draw_wave(&mut editor, &mut recorder);
    assert!(editor.stroke_curves().is_some());
    let del = Key {
        key: keys::DELETE,
        ..Key::default()
    };
    editor.key(&del, &plain_frame(), &mut recorder);
    assert!(editor.stroke_curves().is_none());
    assert!(!editor.refit_stroke());

    draw_wave(&mut editor, &mut recorder);
    assert!(editor.stroke_curves().is_some());
    editor.pointer(
        &press(5, 5, PointerButton::Middle),
        &plain_frame(),
        &mut recorder,
    );
    assert!(editor.stroke_curves().is_none());
}

// parity: FreehandStroke.AClickWithoutAStrokeAddsNothing
#[test]
fn a_click_without_a_stroke_adds_nothing() {
    let mut editor = VectorEditor::new();
    editor.mode = VectorEditor::FREEHAND;
    let mut recorder = Recorder::default();
    editor.pointer(
        &press(20, 20, PointerButton::Left),
        &plain_frame(),
        &mut recorder,
    );
    assert!(editor.stroking());
    editor.pointer(&release(20, 20), &plain_frame(), &mut recorder);
    assert!(editor.points.is_empty());
    assert!(editor.stroke_curves().is_none());
    assert_eq!(recorder.commits, 0);
}

// parity: FreehandStroke.TheWheelLeavesFreehandAsFromBesideSpline
#[test]
fn the_wheel_leaves_freehand_as_from_beside_spline() {
    let mut editor = VectorEditor::new();
    editor.mode = VectorEditor::FREEHAND;
    editor.wheel(1);
    assert_eq!(editor.mode, VectorEditor::SPLINE);
    editor.mode = VectorEditor::FREEHAND;
    editor.wheel(-1);
    assert_eq!(editor.mode, VectorEditor::MOVE);
}

// parity: VectorSegments.ARightClickFindsTheSegmentUnderIt
#[test]
fn a_right_click_finds_the_segment_under_it() {
    let mut editor = VectorEditor::new();
    editor.points = parse_vector_points("m 0 0 l 60 0 b 60 20 40 40 20 40");
    let frame = plain_frame();
    assert_eq!(
        editor.segment_at(PointF::new(30.0, 2.0), &frame),
        Some(Segment {
            index: 1,
            curve: false
        })
    );
    let curve = editor.segment_at(PointF::new(48.0, 28.0), &frame);
    assert_eq!(
        curve,
        Some(Segment {
            index: 2,
            curve: true
        })
    );
    assert!(editor.segment_at(PointF::new(60.0, 0.0), &frame).is_none());
    assert!(editor.segment_at(PointF::new(10.0, 20.0), &frame).is_none());
}

// parity: VectorSegments.MakeCurveAndMakeStraight
#[test]
fn make_curve_and_make_straight() {
    let mut editor = VectorEditor::new();
    editor.points = parse_vector_points("m 0 0 l 30 0 l 30 30");
    let frame = plain_frame();
    assert!(editor.edit_segment(
        Segment {
            index: 1,
            curve: false
        },
        SegmentEdit::MakeCurve,
        PointF::default(),
        &frame
    ));
    assert_eq!(
        text(&editor.points),
        normalised("m 0 0 b 10 0 20 0 30 0 l 30 30")
    );
    assert!(!editor.edit_segment(
        Segment {
            index: 1,
            curve: false
        },
        SegmentEdit::MakeCurve,
        PointF::default(),
        &frame
    ));
    assert!(editor.edit_segment(
        Segment {
            index: 1,
            curve: true
        },
        SegmentEdit::MakeStraight,
        PointF::default(),
        &frame
    ));
    assert_eq!(text(&editor.points), normalised("m 0 0 l 30 0 l 30 30"));
}

// parity: VectorSegments.InsertPointHere
#[test]
fn insert_point_here() {
    let mut editor = VectorEditor::new();
    let frame = plain_frame();
    editor.points = parse_vector_points("m 0 0 l 30 0 l 30 30");
    assert!(editor.edit_segment(
        Segment {
            index: 1,
            curve: false
        },
        SegmentEdit::InsertPoint,
        PointF::new(15.0, 1.0),
        &frame
    ));
    assert_eq!(
        text(&editor.points),
        normalised("m 0 0 l 15 1 l 30 0 l 30 30")
    );

    editor.points = parse_vector_points("m 0 0 b 0 30 30 30 30 0");
    assert!(editor.edit_segment(
        Segment {
            index: 1,
            curve: true
        },
        SegmentEdit::InsertPoint,
        PointF::new(15.0, 22.0),
        &frame
    ));
    assert_eq!(
        text(&editor.points),
        normalised("m 0 0 b 0 15 7.5 22.5 15 22.5 b 22.5 22.5 30 15 30 0")
    );
}

// parity: VectorSegments.DeleteSegmentOpensTheContourThere
#[test]
fn delete_segment_opens_the_contour_there() {
    let mut editor = VectorEditor::new();
    let frame = plain_frame();
    let square = "m 0 0 l 30 0 l 30 30 l 0 30";
    editor.points = parse_vector_points(square);
    assert!(editor.edit_segment(
        Segment {
            index: 2,
            curve: false
        },
        SegmentEdit::Delete,
        PointF::default(),
        &frame
    ));
    assert_eq!(
        text(&editor.points),
        normalised("m 0 0 l 30 0 m 30 30 l 0 30")
    );

    editor.points = parse_vector_points(square);
    assert!(editor.edit_segment(
        Segment {
            index: 1,
            curve: false
        },
        SegmentEdit::Delete,
        PointF::default(),
        &frame
    ));
    assert_eq!(text(&editor.points), normalised("m 30 0 l 30 30 l 0 30"));

    editor.points = parse_vector_points(square);
    assert!(editor.edit_segment(
        Segment {
            index: 3,
            curve: false
        },
        SegmentEdit::Delete,
        PointF::default(),
        &frame
    ));
    assert_eq!(text(&editor.points), normalised("m 0 0 l 30 0 l 30 30"));

    editor.points = parse_vector_points("m 0 0 l 30 0 b 30 10 20 30 0 30");
    assert!(editor.edit_segment(
        Segment {
            index: 2,
            curve: true
        },
        SegmentEdit::Delete,
        PointF::default(),
        &frame
    ));
    assert_eq!(text(&editor.points), normalised("m 0 0 l 30 0"));
}

// parity: VectorSegments.AStaleSegmentIsRefused
#[test]
fn a_stale_segment_is_refused() {
    let mut editor = VectorEditor::new();
    editor.points = parse_vector_points("m 0 0 l 30 0");
    let before = editor.points.clone();
    assert!(!editor.edit_segment(
        Segment {
            index: 1,
            curve: true
        },
        SegmentEdit::MakeStraight,
        PointF::default(),
        &plain_frame()
    ));
    assert!(!editor.edit_segment(
        Segment {
            index: 4,
            curve: false
        },
        SegmentEdit::Delete,
        PointF::default(),
        &plain_frame()
    ));
    assert_eq!(editor.points, before);
}
