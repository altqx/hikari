use std::collections::BTreeSet;

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_seams::{CombineOp, JoinType, ShapeClipper};
use hikari_shape::Point;
use hikari_subtitle::{Line, LineId, SharedLine};
use hikari_visual_tools::{
    EdgeRect, FAMILY_COUNT, Family, Gesture, HikariShapeClipper, IntRect, Key, NamedHandle,
    Overlay, PointF, PreviewLines, SourceGeometry, VideoView, ZoomModel, families,
    family_of_hotkey, keys, make_visual_tool, named_handle_at, source_aspect_ratio,
    wheel_zoom_percent,
};

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
    "[Events]\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n",
    "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second\n",
    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,third\n",
    "Comment: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,note\n",
);

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
}

fn ids(s: &DocumentSession) -> Vec<LineId> {
    s.document().lines().map(|l| l.id).collect()
}

fn line_of(s: &DocumentSession, id: LineId) -> &Line {
    s.document().line(id).unwrap()
}

#[test]
fn hikari_shape_clipper_implements_seams_contract() {
    let clipper = HikariShapeClipper::new();
    assert!(!clipper.is_noop());
    let a = vec![vec![
        Point { x: 0.0, y: 0.0 },
        Point { x: 10.0, y: 0.0 },
        Point { x: 10.0, y: 10.0 },
        Point { x: 0.0, y: 10.0 },
    ]];
    let b = vec![vec![
        Point { x: 5.0, y: 0.0 },
        Point { x: 15.0, y: 0.0 },
        Point { x: 15.0, y: 10.0 },
        Point { x: 5.0, y: 10.0 },
    ]];
    let united = clipper.combine(&a, &b, CombineOp::Unite);
    assert_eq!(united.len(), 1);
    let expanded = clipper.offset(&a, 2.0, JoinType::Miter, 4.0);
    assert_eq!(expanded.len(), 1);
}

#[test]
fn visual_families_are_indexed_by_their_discriminant() {
    for (i, info) in families().iter().enumerate() {
        assert_eq!(info.family as usize, i);
    }
}

#[test]
fn visual_families_each_has_a_video_command_named_as_the_rail() {
    let mut commands = BTreeSet::new();
    for info in families() {
        assert!(info.hotkey.starts_with("VIDEO_TOOL_"), "{}", info.hotkey);
        assert_eq!(family_of_hotkey(info.hotkey), Some(info.family));
        commands.insert(info.hotkey);
    }
    assert_eq!(commands.len(), FAMILY_COUNT);
    assert_eq!(family_of_hotkey("VIDEO_PLAY_PAUSE"), None);
    assert_eq!(family_of_hotkey(""), None);
}

#[test]
fn crosshair_position_move_key_acceptance() {
    let cross = make_visual_tool(Family::Crosshair).unwrap();
    let pos = make_visual_tool(Family::Position).unwrap();
    let mov = make_visual_tool(Family::Move).unwrap();
    for arrow in [keys::LEFT, keys::RIGHT, keys::UP, keys::DOWN] {
        let k = Key {
            key: arrow,
            ..Key::default()
        };
        assert!(!cross.takes_key(&k));
        assert!(pos.takes_key(&k));
        assert!(mov.takes_key(&k));
        let alt = Key {
            key: arrow,
            alt: true,
            ..Key::default()
        };
        assert!(!pos.takes_key(&alt));
        assert!(mov.takes_key(&alt));
    }
}

#[test]
fn named_handles_a_dot_beats_a_path_then_the_nearest_wins() {
    let mut overlay = Overlay::default();
    overlay.named.push(NamedHandle {
        path: vec![
            PointF::new(0.0, 0.0),
            PointF::new(100.0, 0.0),
            PointF::new(100.0, 100.0),
            PointF::new(0.0, 100.0),
        ],
        reach: 4.0,
        name: 3,
        closed: true,
        filled: false,
    });
    overlay.named.push(NamedHandle {
        path: vec![PointF::new(100.0, 0.0)],
        reach: 7.0,
        name: 0,
        closed: false,
        filled: false,
    });
    overlay.named.push(NamedHandle {
        path: vec![PointF::new(40.0, 50.0)],
        reach: 7.0,
        name: 2,
        closed: false,
        filled: false,
    });
    overlay.named.push(NamedHandle {
        path: vec![PointF::new(52.0, 50.0)],
        reach: 7.0,
        name: 1,
        closed: false,
        filled: false,
    });

    assert_eq!(named_handle_at(&overlay, PointF::new(102.0, 3.0)), Some(0));
    assert_eq!(named_handle_at(&overlay, PointF::new(50.0, 2.0)), Some(3));
    assert_eq!(named_handle_at(&overlay, PointF::new(2.0, 50.0)), Some(3));
    assert_eq!(named_handle_at(&overlay, PointF::new(45.0, 50.0)), Some(2));
    assert_eq!(named_handle_at(&overlay, PointF::new(47.0, 50.0)), Some(1));
    assert_eq!(named_handle_at(&overlay, PointF::new(70.0, 50.0)), None);
    assert_eq!(named_handle_at(&overlay, PointF::new(100.0, 120.0)), None);

    overlay.named[0].closed = false;
    assert_eq!(named_handle_at(&overlay, PointF::new(2.0, 50.0)), None);
}

#[test]
fn visual_view_source_aspect_follows_provider_ffms2() {
    assert_eq!(
        source_aspect_ratio(SourceGeometry::new(720, 480, 32, 27)),
        480.0 / 853.0
    );
    assert_eq!(
        source_aspect_ratio(SourceGeometry::new(1280, 720, 0, 1)),
        9.0 / 16.0
    );
    assert_eq!(source_aspect_ratio(SourceGeometry::new(0, 720, 0, 1)), 0.0);
}

#[test]
fn visual_gesture_one_undo_step_per_gesture() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    let steps = session.history_size();
    let mut g = Gesture::begin(&session, vec![all[0], all[2]], "Visual positioning tool").unwrap();
    for i in 0..20 {
        g.stage(
            all[0],
            format!("{{\\pos({},0)}}first", i % 10).into_bytes(),
            false,
        );
        g.stage(all[2], b"{\\pos(1,1)}third".to_vec(), false);
        assert_eq!(line_of(&session, all[0]).text, b"first");
    }
    g.commit(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Visual positioning tool"
    );
    assert_eq!(line_of(&session, all[0]).text, b"{\\pos(9,0)}first");
    assert_eq!(line_of(&session, all[2]).text, b"{\\pos(1,1)}third");
    assert!(session.undo());
    assert_eq!(line_of(&session, all[0]).text, b"first");
    assert_eq!(line_of(&session, all[2]).text, b"third");

    let empty = Gesture::begin(&session, vec![all[0]], "Visual positioning tool").unwrap();
    let before = session.history_size();
    empty.commit(&mut session).unwrap();
    assert_eq!(session.history_size(), before);
}

#[test]
fn visual_gesture_preview_holds_only_the_shown_lines() {
    let session = load_session(SCRIPT);
    let all = ids(&session);
    let mut g = Gesture::begin(&session, vec![all[0], all[2]], "Visual positioning tool").unwrap();
    g.stage(all[0], b"{\\pos(1,1)}first".to_vec(), false);
    g.stage(all[2], b"{\\pos(3,3)}third".to_vec(), false);
    let mut kept = PreviewLines::default();
    let mut shown = |g: &Gesture, document: &SubtitleDocument, time: i64, playing: bool| {
        let preview = g.preview(document, time, playing, &mut kept);
        let texts = preview.lines().map(|l| l.text.clone());
        texts
            .map(|text| String::from_utf8(text).expect("UTF-8"))
            .collect::<Vec<_>>()
    };
    let mut texts = |time, playing| shown(&g, session.document(), time, playing);
    assert_eq!(texts(1500, false), vec!["{\\pos(1,1)}first"]);
    assert_eq!(texts(1994, false), vec!["{\\pos(1,1)}first"]);
    assert_eq!(texts(1995, false), vec!["{\\pos(1,1)}first", "second"]);
    assert_eq!(texts(2000, false), vec!["{\\pos(1,1)}first", "second"]);
    assert_eq!(texts(2001, false), vec!["second"]);
    assert_eq!(texts(3004, false), vec!["second", "{\\pos(3,3)}third"]);
    assert_eq!(texts(4500, false), vec!["note"]);
    assert_eq!(
        texts(1500, true),
        vec!["{\\pos(1,1)}first", "second", "{\\pos(3,3)}third", "note"]
    );
    assert_eq!(
        texts(3500, true),
        vec!["{\\pos(1,1)}first", "{\\pos(3,3)}third", "note"]
    );
    assert_eq!(session.document().lines().count(), 4);

    assert_eq!(texts(1995, false), vec!["{\\pos(1,1)}first", "second"]);
    g.stage(all[0], b"{\\pos(2,2)}first".to_vec(), false);
    let mut edited = session.document().clone();
    let mut second = line_of(&session, all[1]).clone();
    second.text = b"edited".to_vec();
    assert!(edited.replace_line(SharedLine::new(second)));
    assert_eq!(
        shown(&g, session.document(), 1995, false),
        vec!["{\\pos(2,2)}first", "second"]
    );
    assert_eq!(
        shown(&g, &edited, 1995, false),
        vec!["{\\pos(2,2)}first", "edited"]
    );
}

#[test]
fn draw_dashed_line_guards_extreme_coordinates_and_non_positive_dash() {
    let mut out = Overlay::default();
    hikari_visual_tools::script::draw_dashed_line(
        &mut out,
        &[PointF::new(0.0, 0.0), PointF::new(200_000_000.0, 0.0)],
        4,
        0xFFFF_FFFF,
    );
    assert_eq!(out.lines.len(), 1);
    assert_eq!(out.lines[0].to, PointF::new(200_000_000.0, 0.0));

    out.lines.clear();
    hikari_visual_tools::script::draw_dashed_line(
        &mut out,
        &[PointF::new(0.0, 0.0), PointF::new(100.0, 0.0)],
        0,
        0xFFFF_FFFF,
    );
    hikari_visual_tools::script::draw_dashed_line(
        &mut out,
        &[PointF::new(0.0, 0.0), PointF::new(100.0, 0.0)],
        -4,
        0xFFFF_FFFF,
    );
    hikari_visual_tools::script::draw_dashed_line(
        &mut out,
        &[PointF::new(0.0, 0.0), PointF::new(f32::NAN, 0.0)],
        4,
        0xFFFF_FFFF,
    );
    assert!(out.lines.is_empty());
}

#[test]
fn legacy_timebase_guards_zero_and_non_finite_fps() {
    let bad_cfr =
        hikari_visual_tools::LegacyTimebase::from_timecodes(&hikari_seams::Timecodes::Cfr {
            fps_num: 24,
            fps_den: 0,
            frame_count: 100,
        });
    assert!(bad_cfr.is_empty());
    assert_eq!(bad_cfr.frame_at(1000), 0);

    let nan_fps = hikari_visual_tools::LegacyTimebase::new(Vec::new(), f64::NAN);
    assert!(nan_fps.is_empty());
    assert_eq!(nan_fps.frame_at(1000), 0);

    let vfr_no_default = hikari_visual_tools::LegacyTimebase::new(vec![0, 40, 80], 0.0);
    assert!(!vfr_no_default.is_empty());
    assert_eq!(vfr_no_default.frame_at(500), 2);
}

#[test]
fn source_aspect_guards_non_positive_sar_and_dimensions() {
    let zero_den = hikari_visual_tools::source_aspect(SourceGeometry {
        width: 1920,
        height: 1080,
        sar_num: 1,
        sar_den: 0,
    });
    assert_eq!(zero_den.width, 16);
    assert_eq!(zero_den.height, 9);

    let neg_sar = hikari_visual_tools::source_aspect(SourceGeometry {
        width: 1920,
        height: 1080,
        sar_num: -1,
        sar_den: 1,
    });
    assert_eq!(neg_sar.width, 16);
    assert_eq!(neg_sar.height, 9);

    let zero_dim = hikari_visual_tools::source_aspect(SourceGeometry {
        width: 0,
        height: 1080,
        sar_num: 1,
        sar_den: 1,
    });
    assert_eq!(zero_dim.width, 0);
    assert_eq!(zero_dim.height, 0);
}

fn legacy_view(client_width: i32, client_height: i32) -> VideoView {
    let mut view = VideoView::default();
    view.set_zoom_model(ZoomModel::Legacy);
    view.set_client(client_width, client_height, 40);
    view.open(SourceGeometry::new(1280, 720, 0, 1));
    view
}

fn content_zoom_view_at_double_density() -> VideoView {
    let mut view = VideoView::default();
    view.set_zoom_model(ZoomModel::Aegisub35);
    view.set_device_pixel_ratio(2.0);
    view.set_client(1280, 720, 0);
    view.open(SourceGeometry::new(1280, 720, 1, 1));
    view
}

#[test]
fn video_zoom_wheel_steps_are_tenths_between_one_and_ten() {
    assert!((wheel_zoom_percent(1.0, 1) - 1.1).abs() < 1e-6);
    assert_eq!(wheel_zoom_percent(1.0, -1), 1.0);
    assert_eq!(wheel_zoom_percent(9.95, 3), 10.0);
    assert_eq!(wheel_zoom_percent(1.0, 15), 2.5);
    assert_eq!(
        wheel_zoom_percent(wheel_zoom_percent(1.0, 1), 1),
        1.0 + 0.1 + 0.1
    );
}

#[test]
fn video_zoom_wheel_at_a_point_matches_legacy() {
    let mut v = legacy_view(640, 400);
    v.zoom_at(wheel_zoom_percent(v.zoom_percent(), 15), 200, 120);
    assert_eq!(v.source_rect(), IntRect::new(144, 96, 656, 384));
    assert_eq!(v.zoom_rect(), EdgeRect::new(72.0, 48.0, 328.0, 192.0));
    assert_eq!(v.zoom_percent(), 2.5);
    assert!(!v.zoom_mode());
}

#[test]
fn video_zoom_reset_gives_whole_frame_at_every_size() {
    for width in (40..=700).step_by(11) {
        let mut v = legacy_view(width, 1000);
        v.zoom_at(2.0, width / 2, 10);
        v.reset_zoom();
        assert_eq!(v.source_rect(), IntRect::new(0, 0, 1280, 720));
    }
}

#[test]
fn video_zoom_drags_wheel_and_display_scale() {
    let mut v = legacy_view(640, 400);
    v.toggle_zoom(0);
    v.zoom_press(320, 180);
    v.zoom_drag(200, 120);
    v.toggle_zoom(0);
    assert_eq!(v.source_rect(), IntRect::new(80, 60, 720, 420));

    let mut w = legacy_view(640, 400);
    w.toggle_zoom(0);
    w.zoom_wheel(2);
    assert_eq!(w.zoom_rect().x, 150.0);

    let ds = content_zoom_view_at_double_density();
    assert!((ds.display_scale() - 0.5).abs() < 1e-9);
}

#[test]
fn video_zoom_levels() {
    let mut v = content_zoom_view_at_double_density();
    v.zoom_to_percent(100.0);
    assert_eq!(v.readout_percent(), 100);
    v.zoom_to_device_pixels();
    assert!((v.content_zoom() - 1.0).abs() < 1e-6);
    v.zoom_step(1);
    assert!((v.content_zoom() - 1.125).abs() < 1e-6);

    let mut leg = legacy_view(640, 400);
    leg.zoom_to_percent(200.0);
    assert_eq!(leg.readout_percent(), 200);
}
