use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{Command, CommandRefusal, DocumentSession, Selection};
use hikari_seams::{CombineOp, JoinType, ShapeClipper};
use hikari_shape::Point;
use hikari_subtitle::{Extradata, Line, LineId, SharedLine};
use hikari_visual_tools::{
    BatchPicker, CrosshairTool, EdgeRect, FAMILY_COUNT, Family, Gesture, HikariShapeClipper,
    IntRect, Key, LEGACY_FAMILY_COUNT, LineWarning, NamedHandle, Overlay, PointD, PointF, Pointer,
    PointerButton, PointerKind, ScrollAction, SourceGeometry, VideoView, VisualHost, VisualTool,
    ZoomModel, copy_coordinates_text, cross_coefficients, cross_script_point, families,
    family_info, family_of_hotkey, keys, line_warning, make_visual_tool, named_handle_at,
    source_aspect_ratio, vector_clip_option_of_hotkey,
};
use serde_json::Value;

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n",
    "[Events]\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n",
    "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,second\n",
    "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,third\n",
    "Comment: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,note\n",
);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn load_session(text: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(text.as_bytes()))
}

fn load_protected_session(text: &str) -> DocumentSession {
    let loaded = load_ass(text.as_bytes());
    DocumentSession::new(hikari_subtitle::Document::new(loaded.document), true)
}

fn ids(s: &DocumentSession) -> Vec<LineId> {
    s.document().lines().map(|l| l.id).collect()
}

fn line_of(s: &DocumentSession, id: LineId) -> &Line {
    s.document().line(id).unwrap()
}

#[derive(Default)]
struct TestHost {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    picker: BatchPicker,
    changes: i32,
}

impl VisualHost for TestHost {
    fn view(&self) -> &VideoView {
        &self.v
    }
    fn session(&self) -> Option<&DocumentSession> {
        self.s.as_ref()
    }
    fn active_line(&self) -> Option<LineId> {
        self.s.as_ref().and_then(|s| s.selection().active)
    }
    fn batch_targets(&self) -> Vec<LineId> {
        self.s
            .as_ref()
            .map(|s| self.picker.targets(s))
            .unwrap_or_default()
    }
    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        if self.s.is_none() || self.g.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let g = Gesture::begin(self.s.as_ref().unwrap(), targets, history)?;
        self.g = Some(g);
        Ok(())
    }
    fn gesture(&self) -> Option<&Gesture> {
        self.g.as_ref()
    }
    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.g.as_mut()
    }
    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let g = self.g.take().ok_or(CommandRefusal::Invalid)?;
        g.commit(self.s.as_mut().unwrap())
    }
    fn cancel_gesture(&mut self) {
        self.g = None;
    }
    fn measure_label(&self, text: &str) -> (i32, i32) {
        (7 * text.chars().count() as i32, 14)
    }
    fn tool_changed(&mut self) {
        self.changes += 1;
    }
}

#[derive(Clone, Default)]
struct Case {
    name: String,
    client_w: i32,
    client_h: i32,
    panel: i32,
    frame: SourceGeometry,
    aspect: Option<f32>,
    script_w: i32,
    script_h: i32,
    dpr: f64,
    ops: Vec<String>,
}

fn read_cases() -> Vec<Case> {
    let path = repo_root().join("tests/fixtures/legacy-cases/inputs/visual-cases.txt");
    let content = fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    let mut c = Case {
        dpr: 1.0,
        ..Case::default()
    };
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        match key {
            "case" => {
                c = Case {
                    name: parts.next().unwrap().to_owned(),
                    dpr: 1.0,
                    ..Case::default()
                };
            }
            "client" => {
                c.client_w = parts.next().unwrap().parse().unwrap();
                c.client_h = parts.next().unwrap().parse().unwrap();
                c.panel = parts.next().unwrap().parse().unwrap();
            }
            "frame" => {
                c.frame = SourceGeometry::new(
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                    parts.next().unwrap().parse().unwrap(),
                );
            }
            "aspect" => {
                c.aspect = Some(parts.next().unwrap().parse().unwrap());
            }
            "script" => {
                c.script_w = parts.next().unwrap().parse().unwrap();
                c.script_h = parts.next().unwrap().parse().unwrap();
            }
            "dpr" => {
                c.dpr = parts.next().unwrap().parse().unwrap();
            }
            "zoom" | "zoomtoggle" | "resetzoom" | "drag" | "setvisual" => {
                c.ops.push(line.to_owned());
            }
            "end" => {
                out.push(c.clone());
            }
            _ => {}
        }
    }
    out
}

fn read_observations() -> BTreeMap<String, Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-t1-visual-20261005/observations.jsonl");
    let content = fs::read_to_string(path).unwrap();
    let mut out = BTreeMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(trimmed).unwrap();
        let name = v["case"].as_str().unwrap().to_owned();
        out.insert(name, v);
    }
    out
}

fn f(v: &Value) -> f32 {
    v.as_f64().unwrap() as f32
}

fn rect(v: &Value) -> IntRect {
    let a = v.as_array().unwrap();
    IntRect::new(
        a[0].as_i64().unwrap() as i32,
        a[1].as_i64().unwrap() as i32,
        a[2].as_i64().unwrap() as i32,
        a[3].as_i64().unwrap() as i32,
    )
}

fn pair(v: &Value) -> PointF {
    let a = v.as_array().unwrap();
    PointF::new(f(&a[0]), f(&a[1]))
}

fn entry_at<'a>(o: &'a Value, key: &str, at: &Value) -> &'a Value {
    for v in o[key].as_array().unwrap() {
        if &v["at"] == at {
            return v;
        }
    }
    panic!("no {key} entry at {at}");
}

fn set_up(host: &mut TestHost, c: &Case) {
    host.v.set_device_pixel_ratio(c.dpr);
    let device = |px: i32| host.v.to_device(f64::from(px) / c.dpr);
    host.v
        .set_client(device(c.client_w), device(c.client_h), device(c.panel));
    host.v.set_script(c.script_w, c.script_h);
    host.v.open(c.frame);
    if let Some(a) = c.aspect {
        host.v.set_aspect_ratio(a);
    }
    for op in &c.ops {
        let mut parts = op.split_whitespace();
        let kind = parts.next().unwrap();
        match kind {
            "zoom" => {
                let percent: f32 = parts.next().unwrap().parse().unwrap();
                let x: i32 = parts.next().unwrap().parse().unwrap();
                let y: i32 = parts.next().unwrap().parse().unwrap();
                host.v.zoom_at(percent, x, y);
            }
            "zoomtoggle" => host.v.toggle_zoom(0),
            "resetzoom" => host.v.reset_zoom(),
            "setvisual" => host.v.refresh_tool_transform(),
            "drag" => {
                let x0: i32 = parts.next().unwrap().parse().unwrap();
                let y0: i32 = parts.next().unwrap().parse().unwrap();
                let x1: i32 = parts.next().unwrap().parse().unwrap();
                let y1: i32 = parts.next().unwrap().parse().unwrap();
                host.v.zoom_press(x0, y0);
                host.v.zoom_drag(x1, y1);
            }
            _ => {}
        }
    }
}

fn open_aegisub35(host: &mut TestHost, dpr: f64) {
    host.v.set_zoom_model(ZoomModel::Aegisub35);
    host.v.set_device_pixel_ratio(dpr);
    host.v.set_client(960, 600, 60);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry::new(1920, 1080, 0, 1));
}

fn assert_near_pt(a: PointF, b: PointF, tol: f32) {
    assert!((a.x - b.x).abs() <= tol, "x: {} vs {}", a.x, b.x);
    assert!((a.y - b.y).abs() <= tol, "y: {} vs {}", a.y, b.y);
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
    assert_eq!(
        vector_clip_option_of_hotkey("VIDEO_VECTOR_CLIP_BEZIER").as_deref(),
        Some("mode2")
    );
    assert_eq!(
        vector_clip_option_of_hotkey("VIDEO_VECTOR_CLIP_INVERT").as_deref(),
        Some("invert")
    );
}

// parity: VisualFamilies.AreLegacysElevenRailItems
#[test]
fn visual_families_are_legacys_eleven_rail_items() {
    for i in 0..LEGACY_FAMILY_COUNT {
        assert_eq!(families()[i].family as usize, i);
    }
    assert_eq!(
        family_info(Family::Crosshair).history,
        "Visual positioning tool"
    );
    assert_eq!(family_info(Family::Hydra).history, "Visual Hydra tool");
    assert!(make_visual_tool(Family::Crosshair).is_some());
}

// parity: VisualFamilies.EachHasAVideoCommandNamedAsTheRail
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

// parity: VisualNamedHandles.ADotBeatsAPathThenTheNearestWins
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

// parity: VisualNamedHandles.AFilledPathTakesItsInside
#[test]
fn named_handles_a_filled_path_takes_its_inside() {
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
        filled: true,
    });
    overlay.named.push(NamedHandle {
        path: vec![
            PointF::new(200.0, 0.0),
            PointF::new(300.0, 0.0),
            PointF::new(300.0, 100.0),
            PointF::new(200.0, 100.0),
        ],
        reach: 4.0,
        name: 1,
        closed: true,
        filled: false,
    });
    overlay.named.push(NamedHandle {
        path: vec![PointF::new(50.0, 50.0)],
        reach: 6.0,
        name: 0,
        closed: false,
        filled: false,
    });

    assert_eq!(named_handle_at(&overlay, PointF::new(20.0, 30.0)), Some(3));
    assert_eq!(named_handle_at(&overlay, PointF::new(98.0, 50.0)), Some(3));
    assert_eq!(named_handle_at(&overlay, PointF::new(52.0, 50.0)), Some(0));
    assert_eq!(named_handle_at(&overlay, PointF::new(250.0, 50.0)), None);
    assert_eq!(named_handle_at(&overlay, PointF::new(202.0, 50.0)), Some(1));
}

// parity: VisualNamedHandles.ALaterHandleWinsATie
#[test]
fn named_handles_a_later_handle_wins_a_tie() {
    let mut overlay = Overlay::default();
    overlay.named.push(NamedHandle {
        path: vec![PointF::new(50.0, 0.0)],
        reach: 6.0,
        name: 2,
        closed: false,
        filled: false,
    });
    overlay.named.push(NamedHandle {
        path: vec![PointF::new(50.0, 0.0)],
        reach: 6.0,
        name: 0,
        closed: false,
        filled: false,
    });
    assert_eq!(named_handle_at(&overlay, PointF::new(52.0, 1.0)), Some(0));
    assert_eq!(
        named_handle_at(&Overlay::default(), PointF::new(50.0, 0.0)),
        None
    );
}

// parity: VisualView.SourceAspectFollowsProviderFFMS2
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

// parity: VisualCapture.ReplaysTheLegacyProbe
#[test]
fn visual_capture_replays_the_legacy_probe() {
    let observations = read_observations();
    let cases = read_cases();
    assert_eq!(cases.len(), observations.len());
    let mut copy_departures = 0;
    for c in &cases {
        let stale_zoom = c.name == "zoom-wheel-stale";
        let legacy = &observations[&c.name];
        let o = if stale_zoom {
            &observations["zoom-at-point"]
        } else {
            legacy
        };
        let mut host = TestHost::default();
        let mut session = load_session(SCRIPT);
        let active = ids(&session)[0];
        session.set_selection(Selection {
            active: Some(active),
            selected: BTreeSet::from([active]),
            anchor: Some(active),
            extent: None,
        });
        host.s = Some(session);
        set_up(&mut host, c);

        assert_eq!(host.v.frame_width(), o["width"].as_i64().unwrap() as i32);
        assert_eq!(host.v.frame_height(), o["height"].as_i64().unwrap() as i32);
        assert_eq!(host.v.aspect_ratio(), f(&o["aspect"]));
        assert_eq!(host.v.window_rect(), rect(&o["window"]));
        assert_eq!(host.v.video_rect(), rect(&o["videoRect"]));
        assert_eq!(host.v.source_rect(), rect(&o["sourceRect"]));
        assert_eq!(host.v.zoom_percent(), f(&o["zoomPercent"]));
        assert_eq!(host.v.zoom_mode(), o["hasZoom"].as_bool().unwrap());
        let zr = o["zoomRect"].as_array().unwrap();
        assert_eq!(
            host.v.zoom_rect(),
            EdgeRect::new(f(&zr[0]), f(&zr[1]), f(&zr[2]), f(&zr[3]))
        );
        assert_eq!(host.v.zoom_move(), pair(&o["zoomMove"]));
        assert_eq!(host.v.zoom_scale(), pair(&o["zoomScale"]));
        assert_eq!(
            PointF::new(host.v.coeff_w(), host.v.coeff_h()),
            pair(&o["coeff"])
        );

        let mut cross = CrosshairTool::new();
        cross.reset(&mut host);
        for lv in legacy["points"].as_array().unwrap() {
            let p = entry_at(o, "points", &lv["at"]);
            let x = p["at"][0].as_i64().unwrap() as i32;
            let y = p["at"][1].as_i64().unwrap() as i32;
            let dx = host.v.to_device(f64::from(x) / c.dpr);
            let dy = host.v.to_device(f64::from(y) / c.dpr);
            assert_eq!(dx, x);
            assert_eq!(dy, y);
            cross.pointer(
                &Pointer {
                    kind: PointerKind::Move,
                    x: dx,
                    y: dy,
                    ..Pointer::default()
                },
                &mut host,
            );
            assert_eq!(
                host.v.view_to_script(PointF::new(x as f32, y as f32)),
                pair(&p["out"])
            );
            assert_eq!(cross.label(), p["label"].as_str().unwrap());
            let vr = host.v.video_rect();
            let on_edge = x == vr.right || y == vr.bottom;
            assert_eq!(
                cross.on_video(),
                p["onVideo"].as_bool().unwrap() && !on_edge
            );
            assert_eq!(cross.on_video(), host.v.on_picture(x, y));
            assert_eq!(cross.cross_on(), p["shown"].as_bool().unwrap());
            assert_eq!(cross.coefficients(), pair(&p["crossCoeff"]));
            if cross.on_video() {
                assert_eq!(cross.label_rect(), rect(&p["labelRect"]));
                let lines = p["lines"].as_array().unwrap();
                for (line_pt, val) in cross.lines().iter().zip(lines.iter()) {
                    assert_eq!(*line_pt, pair(val));
                }
                assert!(!cross.overlay(&host).is_empty());
            } else {
                assert!(cross.overlay(&host).is_empty());
            }
            let copied = p["label"].as_str().unwrap().replace(", ", ",");
            assert_eq!(copy_coordinates_text(&host.v, x, y), copied);
            if copied != lv["copy"].as_str().unwrap() {
                copy_departures += 1;
            }
        }
        for lv in legacy["scriptPoints"].as_array().unwrap() {
            let p = entry_at(o, "scriptPoints", &lv["at"]);
            assert_eq!(host.v.script_to_view(pair(&p["at"])), pair(&p["in"]));
        }
        for k in legacy["clicks"].as_array().unwrap() {
            let want = if stale_zoom {
                entry_at(o, "clicks", &k["at"])
            } else {
                k
            };
            let x = k["at"][0].as_i64().unwrap() as i32;
            let y = k["at"][1].as_i64().unwrap() as i32;
            let tl = k["tlMode"].as_bool().unwrap();
            let mut session = load_session(SCRIPT);
            let id = ids(&session)[0];
            session.set_selection(Selection {
                active: Some(id),
                selected: BTreeSet::from([id]),
                anchor: Some(id),
                extent: None,
            });
            let text = k["text"].as_str().unwrap().as_bytes().to_vec();
            let translation = k["tl"].as_str().unwrap().as_bytes().to_vec();
            let rev = session.revision();
            session
                .run(Command::new(
                    b"set up",
                    rev,
                    BTreeSet::from([id]),
                    false,
                    move |d| {
                        if tl {
                            d.set_script_info(b"TLMode", b"Yes".to_vec());
                        }
                        let mut l = (**d.line(id).unwrap()).clone();
                        l.text = text;
                        l.translation = translation;
                        d.replace_line(SharedLine::new(l))
                    },
                ))
                .unwrap();
            let steps = session.history_size();
            host.s = Some(session);
            let mut press = Pointer {
                kind: PointerKind::Press,
                x,
                y,
                ..Pointer::default()
            };
            if k["button"].as_str().unwrap() == "middle" {
                press.button = PointerButton::Middle;
            } else {
                press.button = PointerButton::Left;
                press.control = true;
            }
            cross.pointer(
                &Pointer {
                    kind: PointerKind::Move,
                    x,
                    y,
                    ..Pointer::default()
                },
                &mut host,
            );
            cross.pointer(&press, &mut host);
            let new_text = want["newText"]
                .as_str()
                .unwrap()
                .replace(want["text"].as_str().unwrap(), k["text"].as_str().unwrap());
            let s = host.s.as_ref().unwrap();
            assert_eq!(String::from_utf8_lossy(&line_of(s, id).text), new_text);
            assert_eq!(
                String::from_utf8_lossy(&line_of(s, id).translation),
                k["newTl"].as_str().unwrap()
            );
            assert_eq!(s.history_size(), steps + 1);
            assert_eq!(
                s.history_steps().last().unwrap().name,
                b"Visual positioning tool"
            );
        }
        if stale_zoom {
            assert_ne!(host.v.zoom_scale(), pair(&legacy["zoomScale"]));
            assert_ne!(host.v.zoom_move(), pair(&legacy["zoomMove"]));
        }
    }
    assert!(copy_departures > 0);
}

// parity: VisualView.ForwardAndInverseRoundTrip
#[test]
fn visual_view_forward_and_inverse_round_trip() {
    for c0 in read_cases() {
        for dpr in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let mut c = c0.clone();
            c.dpr = dpr;
            let mut host = TestHost::default();
            set_up(&mut host, &c);
            for sx in [
                0.0,
                0.5 * c.script_w as f32,
                0.25 * c.script_w as f32 + 0.5,
                (c.script_w - 1) as f32,
            ] {
                for sy in [
                    0.0,
                    0.5 * c.script_h as f32,
                    0.75 * c.script_h as f32 + 0.25,
                    (c.script_h - 1) as f32,
                ] {
                    let view = host.v.script_to_view(PointF::new(sx, sy));
                    let back = host.v.view_to_script(view);
                    assert!((back.x - sx).abs() <= 1e-3 * sx.abs().max(1.0));
                    assert!((back.y - sy).abs() <= 1e-3 * sy.abs().max(1.0));
                }
            }
            for px in [0, 1, 7, 99, 333, 641, 1023] {
                assert_eq!(host.v.to_device(host.v.to_logical(f64::from(px))), px);
            }
        }
    }
}

// parity: VisualView.Aegisub35ZoomKeepsThePointUnderThePointer
#[test]
fn visual_view_aegisub35_zoom_keeps_the_point_under_the_pointer() {
    let mut host = TestHost::default();
    open_aegisub35(&mut host, 1.0);
    let script = host.v.view_to_script(PointF::new(300.0, 200.0));
    host.v.wheel_zoom(2.0, 300.0, 200.0);
    assert_eq!(host.v.content_zoom(), 1.25);
    assert_near_pt(
        host.v.view_to_script(PointF::new(300.0, 200.0)),
        script,
        1e-2,
    );
    assert_near_pt(
        host.v.script_to_view(script),
        PointF::new(300.0, 200.0),
        1e-2,
    );
    host.v.begin_pinch(500.0, 100.0);
    let pinched = host.v.view_to_script(PointF::new(500.0, 100.0));
    host.v.pinch(3.0, 500.0, 100.0);
    assert_eq!(host.v.content_zoom(), 3.75);
    assert_near_pt(
        host.v.view_to_script(PointF::new(500.0, 100.0)),
        pinched,
        1e-2,
    );
}

// parity: VisualView.Aegisub35PanMovesThePictureAndTheToolsTogether
#[test]
fn visual_view_aegisub35_pan_moves_the_picture_and_the_tools_together() {
    for dpr in [1.0, 1.5, 2.0] {
        let mut host = TestHost::default();
        open_aegisub35(&mut host, dpr);
        host.v.wheel_zoom(8.0, 480.0, 270.0);
        let before = host.v.frame_rect();
        let centre = host.v.script_to_view(PointF::new(960.0, 540.0));
        host.v.pan_by(40.0, -30.0);
        let after = host.v.frame_rect();
        assert_eq!(after.left - before.left, 40.0);
        assert_eq!(after.top - before.top, -30.0);
        assert_near_pt(
            host.v.script_to_view(PointF::new(960.0, 540.0)),
            PointF::new(centre.x + 40.0, centre.y - 30.0),
            1e-2,
        );
        assert_near_pt(
            host.v.script_to_view(PointF::new(0.0, 0.0)),
            PointF::new(after.left as f32, after.top as f32),
            1e-2,
        );
        assert_near_pt(
            host.v.script_to_view(PointF::new(1920.0, 1080.0)),
            PointF::new(
                (after.left + after.width) as f32,
                (after.top + after.height) as f32,
            ),
            1e-2,
        );
        for script in [
            PointF::new(0.0, 0.0),
            PointF::new(123.5, 987.25),
            PointF::new(1919.0, 1079.0),
        ] {
            let back = host.v.view_to_script(host.v.script_to_view(script));
            assert_near_pt(back, script, 1e-2);
        }
    }
}

// parity: VisualView.Aegisub35KeepsZoomAndPanInBounds
#[test]
fn visual_view_aegisub35_keeps_zoom_and_pan_in_bounds() {
    let mut host = TestHost::default();
    open_aegisub35(&mut host, 1.0);
    host.v.wheel_zoom(-100.0, 480.0, 270.0);
    assert_eq!(host.v.content_zoom(), 0.125);
    host.v.zoom_and_pan(1000.0, PointD::default(), 480.0, 270.0);
    assert_eq!(host.v.content_zoom(), 10.0);
    host.v.reset_zoom();
    host.v.pan_by(100_000.0, -100_000.0);
    assert_eq!(host.v.pan().x, 0.5 * 960.0 + 0.4 * 960.0);
    assert_eq!(host.v.pan().y, -(0.5 * 540.0 + 0.4 * 540.0));
}

// parity: VisualView.Aegisub35ScrollActions
#[test]
fn visual_view_aegisub35_scroll_actions() {
    let mut host = TestHost::default();
    open_aegisub35(&mut host, 2.0);
    assert!(host.v.scroll(ScrollAction::Pan, 0.0, 1.0, 100.0, 100.0));
    assert_eq!(host.v.pan(), PointD::new(0.0, 10.0));
    assert!(host.v.scroll(ScrollAction::Pan, -2.0, 0.0, 100.0, 100.0));
    assert_eq!(host.v.pan(), PointD::new(-20.0, 10.0));
    assert!(
        host.v
            .scroll(ScrollAction::PanSwapped, 0.0, 1.0, 100.0, 100.0)
    );
    assert_eq!(host.v.pan(), PointD::new(-10.0, 10.0));
    assert!(host.v.scroll(ScrollAction::Zoom, 0.0, 1.0, 100.0, 100.0));
    assert_eq!(host.v.content_zoom(), 1.125);
    assert!(
        host.v
            .scroll(ScrollAction::ZoomReversed, 0.0, 1.0, 100.0, 100.0)
    );
    assert_eq!(host.v.content_zoom(), 1.125 * 0.875);
    assert!(!host.v.scroll(ScrollAction::Nothing, 0.0, 1.0, 100.0, 100.0));
    host.v.set_zoom_model(ZoomModel::Legacy);
    assert!(!host.v.scroll(ScrollAction::Zoom, 0.0, 1.0, 100.0, 100.0));
    assert!(!host.v.scroll(ScrollAction::Pan, 0.0, 1.0, 100.0, 100.0));
}

// parity: VisualView.Aegisub35KeepsThePicturesSizeWhenTheWindowResizes
#[test]
fn visual_view_aegisub35_keeps_the_pictures_size_when_the_window_resizes() {
    let mut host = TestHost::default();
    open_aegisub35(&mut host, 1.0);
    host.v.wheel_zoom(8.0, 480.0, 270.0);
    let height = host.v.frame_rect().height;
    host.v.set_client(480, 330, 60);
    assert_eq!(host.v.frame_rect().height, height);
    assert_eq!(host.v.content_zoom(), 4.0);
}

// parity: VisualView.ResetZoomResetsZoomAndPanInBothModels
#[test]
fn visual_view_reset_zoom_resets_zoom_and_pan_in_both_models() {
    let mut host = TestHost::default();
    open_aegisub35(&mut host, 1.0);
    let whole = host.v.frame_rect();
    host.v.wheel_zoom(4.0, 100.0, 100.0);
    host.v.pan_by(25.0, 35.0);
    assert_ne!(host.v.frame_rect(), whole);
    host.v.reset_zoom();
    assert_eq!(host.v.content_zoom(), 1.0);
    assert_eq!(host.v.pan(), PointD::default());
    assert_eq!(host.v.frame_rect(), whole);
    assert_near_pt(
        host.v.script_to_view(PointF::new(0.0, 0.0)),
        PointF::new(0.0, 0.0),
        1e-2,
    );

    host.v.set_zoom_model(ZoomModel::Legacy);
    host.v.zoom_at(2.0, 200, 100);
    assert_ne!(host.v.source_rect(), IntRect::new(0, 0, 1920, 1080));
    host.v.reset_zoom();
    assert_eq!(host.v.zoom_percent(), 1.0);
    assert_eq!(host.v.source_rect(), IntRect::new(0, 0, 1920, 1080));
    assert_eq!(host.v.frame_rect(), whole);
}

// parity: VisualView.ZoomVideoTogglesTheAegisub35Zoom
#[test]
fn visual_view_zoom_video_toggles_the_aegisub35_zoom() {
    let mut host = TestHost::default();
    open_aegisub35(&mut host, 1.0);
    host.v.toggle_zoom(300);
    assert_eq!(host.v.content_zoom(), 3.0);
    assert!(!host.v.zoom_mode());
    host.v.toggle_zoom(300);
    assert_eq!(host.v.content_zoom(), 1.0);
    host.v.toggle_zoom(0);
    assert_eq!(host.v.content_zoom(), 2.0);
}

// parity: VisualCrosshair.PutsThePositionUnderThePointerWhilePannedAndZoomed
#[test]
fn visual_crosshair_puts_the_position_under_the_pointer_while_panned_and_zoomed() {
    let mut host = TestHost::default();
    let mut session = load_session(SCRIPT);
    let id = ids(&session)[1];
    session.set_selection(Selection {
        active: Some(id),
        selected: BTreeSet::from([id]),
        anchor: Some(id),
        extent: None,
    });
    host.s = Some(session);
    host.v.set_zoom_model(ZoomModel::Aegisub35);
    host.v.set_client(640, 400, 40);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry::new(1280, 720, 0, 1));
    host.v.wheel_zoom(8.0, 100.0, 50.0);
    host.v.pan_by(-30.0, 12.0);
    let mut cross = CrosshairTool::new();
    cross.reset(&mut host);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 320,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    cross.pointer(
        &Pointer {
            kind: PointerKind::Press,
            x: 320,
            y: 180,
            button: PointerButton::Middle,
            ..Pointer::default()
        },
        &mut host,
    );
    let coeff = cross_coefficients(&host.v);
    let expected = cross_script_point(&host.v, coeff.x, coeff.y, 320, 180);
    let unquirked = host.v.view_to_script(PointF::new(320.0, 180.0));
    assert!((expected.x - unquirked.x * 640.0 / 639.0).abs() <= 0.01);
    assert!((expected.y - unquirked.y * 360.0 / 359.0).abs() <= 0.01);
    let text = String::from_utf8_lossy(&line_of(host.s.as_ref().unwrap(), id).text).into_owned();
    let start = text.find("\\pos(").unwrap() + 5;
    let end = text[start..].find(')').unwrap() + start;
    let coords: Vec<f32> = text[start..end]
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    assert!((coords[0] - expected.x).abs() <= 0.01, "{text}");
    assert!((coords[1] - expected.y).abs() <= 0.01, "{text}");
}

// parity: VisualCrosshair.HiddenWithoutVideoAndAfterLeaveOrRightRelease
#[test]
fn visual_crosshair_hidden_without_video_and_after_leave_or_right_release() {
    let mut host = TestHost {
        s: Some(load_session(SCRIPT)),
        ..TestHost::default()
    };
    host.v.set_client(640, 400, 40);
    host.v.set_script(1920, 1080);
    let mut cross = CrosshairTool::new();
    cross.reset(&mut host);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Enter,
            x: 10,
            y: 10,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(!(cross.shown() && !cross.overlay(&host).is_empty()));
    host.v.open(SourceGeometry::new(1280, 720, 0, 1));
    cross.reset(&mut host);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Enter,
            x: 10,
            y: 10,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(cross.shown());
    cross.pointer(
        &Pointer {
            kind: PointerKind::Leave,
            x: 10,
            y: 10,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(!cross.shown());
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 20,
            y: 20,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(cross.shown());
    cross.pointer(
        &Pointer {
            kind: PointerKind::Release,
            x: 20,
            y: 20,
            button: PointerButton::Right,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(!cross.shown());
    assert!(!cross.values(&host)[0].text.is_empty());
    assert!(cross.options(&host).is_empty());
    cross.reset(&mut host);
    assert!(cross.values(&host)[0].text.is_empty());
    assert!(cross.values(&host)[1].text.is_empty());
    host.v.set_client(640, 400, 40);
    assert_eq!(host.v.video_rect(), IntRect::new(0, 0, 640, 360));
    assert!(host.v.on_picture(0, 0));
    assert!(host.v.on_picture(639, 359));
    assert!(!host.v.on_picture(640, 100));
    assert!(!host.v.on_picture(100, 360));
    assert!(!host.v.on_picture(-1, 100));
    assert!(!host.v.on_picture(100, 380));
    host.v.set_client(840, 400, 40);
    assert_eq!(host.v.video_rect(), IntRect::new(100, 0, 740, 360));
    assert!(!host.v.on_picture(50, 180));
    assert!(!host.v.on_picture(99, 180));
    assert!(host.v.on_picture(100, 180));
    assert!(host.v.on_picture(739, 180));
    assert!(!host.v.on_picture(740, 180));
    assert!(!host.v.on_picture(790, 180));
    cross.reset(&mut host);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 400,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(cross.shown());
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 50,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(!cross.shown());
    assert!(cross.overlay(&host).is_empty());
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 740,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(!cross.shown());
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 739,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(cross.shown());
    host.v.close();
    assert!(!host.v.on_picture(400, 180));
    host.v.open(SourceGeometry::new(1280, 720, 0, 1));
    host.v.set_client(640, 400, 40);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 20,
            y: 20,
            ..Pointer::default()
        },
        &mut host,
    );
    cross.reset(&mut host);
    assert!(!cross.shown());
}

// parity: VisualCrosshair.ClickUsesThePendingDraftAndCommitsItFirst
#[test]
fn visual_crosshair_click_uses_the_pending_draft_and_commits_it_first() {
    let mut host = TestHost::default();
    let mut session = load_session(SCRIPT);
    let id = ids(&session)[1];
    session.set_selection(Selection {
        active: Some(id),
        selected: BTreeSet::from([id]),
        anchor: Some(id),
        extent: None,
    });
    assert!(session.edit_draft_text(id, b"{\\b1}typed".to_vec()));
    host.s = Some(session);
    host.v.set_client(640, 400, 40);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry::new(1280, 720, 0, 1));
    let mut cross = CrosshairTool::new();
    cross.reset(&mut host);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 320,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    cross.pointer(
        &Pointer {
            kind: PointerKind::Press,
            x: 320,
            y: 180,
            button: PointerButton::Middle,
            ..Pointer::default()
        },
        &mut host,
    );
    let s = host.s.as_ref().unwrap();
    assert_eq!(line_of(s, id).text, b"{\\pos(961.502,541.504)\\b1}typed");
    let history = s.history_steps();
    assert!(history.len() >= 3);
    assert_eq!(history[history.len() - 2].name, b"Edit Line");
    assert_eq!(history.last().unwrap().name, b"Visual positioning tool");
    assert!(s.draft_line().is_none());
}

// parity: VisualGesture.OneUndoStepPerGesture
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

// parity: VisualGesture.ExtradataIsCommittedWithTheTextInOneStep
#[test]
fn visual_gesture_extradata_is_committed_with_the_text_in_one_step() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    let steps = session.history_size();
    let plane = vec![Extradata {
        key: b"_aegi_perspective_ambient_plane".to_vec(),
        value: b"1.00;2.00|3.00;2.00|3.00;4.00|1.00;4.00".to_vec(),
    }];
    let mut g = Gesture::begin(&session, vec![all[0]], "Perspective").unwrap();
    g.stage_extradata(all[0], plane.clone());
    assert!(g.changes_any_line());
    assert!(line_of(&session, all[0]).extra.is_empty());
    g.stage(all[0], b"{\\pos(1,1)}first".to_vec(), false);
    g.commit(&mut session).unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(line_of(&session, all[0]).extra, plane);
    assert_eq!(line_of(&session, all[0]).text, b"{\\pos(1,1)}first");
    assert!(session.undo());
    assert!(line_of(&session, all[0]).extra.is_empty());

    let mut same = Gesture::begin(&session, vec![all[0]], "Perspective").unwrap();
    same.stage_extradata(all[0], Vec::new());
    assert!(!same.changes_any_line());
}

// parity: VisualGesture.PreviewHoldsOnlyTheShownLines
#[test]
fn visual_gesture_preview_holds_only_the_shown_lines() {
    let session = load_session(SCRIPT);
    let all = ids(&session);
    let mut g = Gesture::begin(&session, vec![all[0], all[2]], "Visual positioning tool").unwrap();
    g.stage(all[0], b"{\\pos(1,1)}first".to_vec(), false);
    g.stage(all[2], b"{\\pos(3,3)}third".to_vec(), false);
    let texts = |time: i64, playing: bool| -> Vec<String> {
        let preview = g.preview(session.document(), time, playing);
        preview
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect()
    };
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
}

#[test]
fn visual_gesture_preview_from_base_matches_preview_across_staged_edits() {
    let session = load_session(SCRIPT);
    let all = ids(&session);
    let mut g = Gesture::begin(&session, vec![all[0], all[2]], "Visual positioning tool").unwrap();
    let base = g.preview_base(session.document(), 1995, false);
    for step in 1..=3 {
        let updated = format!("{{\\pos({step},{step})}}first").into_bytes();
        g.stage(all[0], updated, false);
        let via_base: Vec<Vec<u8>> = g
            .preview_from_base(&base)
            .lines()
            .map(|l| l.text.clone())
            .collect();
        let via_full: Vec<Vec<u8>> = g
            .preview(session.document(), 1995, false)
            .lines()
            .map(|l| l.text.clone())
            .collect();
        assert_eq!(via_base, via_full);
        assert_eq!(via_base.len(), 2);
    }
}

// parity: VisualGesture.CancelLeavesThePreGestureDraft
#[test]
fn visual_gesture_cancel_leaves_the_pre_gesture_draft() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    session.set_selection(Selection {
        active: Some(all[1]),
        selected: BTreeSet::from([all[1]]),
        anchor: Some(all[1]),
        extent: None,
    });
    assert!(session.edit_draft_text(all[1], b"draft text".to_vec()));
    let steps = session.history_size();
    let revision = session.revision();
    {
        let mut g = Gesture::begin(&session, vec![all[1]], "Visual positioning tool").unwrap();
        assert_eq!(g.before(all[1]).unwrap().text, b"draft text");
        g.stage(all[1], b"{\\pos(5,5)}draft text".to_vec(), false);
    }
    assert_eq!(session.draft_text(), Some(b"draft text".as_slice()));
    assert_eq!(session.draft_line(), Some(all[1]));
    assert_eq!(session.history_size(), steps);
    assert_eq!(session.revision(), revision);
    assert_eq!(line_of(&session, all[1]).text, b"second");
}

// parity: VisualGesture.ProtectedReferenceRefusesWrites
#[test]
fn visual_gesture_protected_reference_refuses_writes() {
    let reference = load_protected_session(SCRIPT);
    let all = ids(&reference);
    assert_eq!(
        Gesture::begin(&reference, vec![all[0]], "x").unwrap_err(),
        CommandRefusal::Protected
    );
    let mut host = TestHost::default();
    let mut session = load_protected_session(SCRIPT);
    let id = ids(&session)[0];
    session.set_selection(Selection {
        active: Some(id),
        selected: BTreeSet::from([id]),
        anchor: Some(id),
        extent: None,
    });
    host.s = Some(session);
    host.v.set_client(640, 400, 40);
    host.v.set_script(1920, 1080);
    host.v.open(SourceGeometry::new(1280, 720, 0, 1));
    let mut cross = CrosshairTool::new();
    cross.reset(&mut host);
    cross.pointer(
        &Pointer {
            kind: PointerKind::Move,
            x: 320,
            y: 180,
            ..Pointer::default()
        },
        &mut host,
    );
    assert!(cross.shown());
    assert_eq!(cross.label(), "961, 541");
    cross.pointer(
        &Pointer {
            kind: PointerKind::Press,
            x: 320,
            y: 180,
            button: PointerButton::Middle,
            ..Pointer::default()
        },
        &mut host,
    );
    assert_eq!(line_of(host.s.as_ref().unwrap(), id).text, b"first");
    assert_eq!(host.s.as_ref().unwrap().history_size(), 1);
    assert!(host.g.is_none());
}

// parity: VisualGesture.RefusedWhileAMacroHoldsTheDocumentOrTargetsAreGone
#[test]
fn visual_gesture_refused_while_a_macro_holds_the_document_or_targets_are_gone() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    session.set_read_only(true);
    assert_eq!(
        Gesture::begin(&session, vec![all[0]], "x").unwrap_err(),
        CommandRefusal::ReadOnly
    );
    session.set_read_only(false);
    assert_eq!(
        Gesture::begin(&session, Vec::new(), "x").unwrap_err(),
        CommandRefusal::Invalid
    );
    assert_eq!(
        Gesture::begin(&session, vec![LineId(999_999)], "x").unwrap_err(),
        CommandRefusal::UnknownLine
    );
}

// parity: VisualGesture.TargetsAreFixedAndNeverRetargeted
#[test]
fn visual_gesture_targets_are_fixed_and_never_retargeted() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    session.set_selection(Selection {
        active: Some(all[0]),
        selected: BTreeSet::from([all[0]]),
        anchor: Some(all[0]),
        extent: None,
    });
    let mut picker = BatchPicker::default();
    picker.pick(vec![all[2], all[0]]);
    let mut g = Gesture::begin(
        &session,
        picker.targets(&session),
        "Visual position adjustment tool",
    )
    .unwrap();
    assert_eq!(g.targets(), &[all[0], all[2]]);
    picker.pick(vec![all[1]]);
    session.set_selection(Selection {
        active: Some(all[1]),
        selected: BTreeSet::from([all[1]]),
        anchor: Some(all[1]),
        extent: None,
    });
    g.stage(all[0], b"A".to_vec(), false);
    g.stage(all[2], b"C".to_vec(), false);
    g.stage(all[1], b"not a target".to_vec(), false);
    g.commit(&mut session).unwrap();
    assert_eq!(line_of(&session, all[0]).text, b"A");
    assert_eq!(line_of(&session, all[1]).text, b"second");
    assert_eq!(line_of(&session, all[2]).text, b"C");

    assert!(session.edit_draft_text(all[1], b"pending".to_vec()));
    let mut h = Gesture::begin(&session, vec![all[0]], "Visual positioning tool").unwrap();
    h.stage(all[0], b"AA".to_vec(), false);
    h.commit(&mut session).unwrap();
    assert_eq!(session.draft_line(), Some(all[1]));
    assert_eq!(session.draft_text(), Some(b"pending".as_slice()));
    assert_eq!(line_of(&session, all[1]).text, b"second");
}

// parity: VisualGesture.StaleGestureIsRefusedNotRetargeted
#[test]
fn visual_gesture_stale_gesture_is_refused_not_retargeted() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    let mut g = Gesture::begin(&session, vec![all[0]], "Visual positioning tool").unwrap();
    g.stage(all[0], b"late".to_vec(), false);
    let rev = session.revision();
    let target2 = all[2];
    session
        .run(Command::new(
            b"other",
            rev,
            BTreeSet::from([target2]),
            false,
            move |d| {
                let mut l = (**d.line(target2).unwrap()).clone();
                l.text = b"changed meanwhile".to_vec();
                d.replace_line(SharedLine::new(l))
            },
        ))
        .unwrap();
    let steps = session.history_size();
    assert_eq!(
        g.commit(&mut session).unwrap_err(),
        CommandRefusal::StaleRevision
    );
    assert_eq!(session.history_size(), steps);
    assert_eq!(line_of(&session, all[0]).text, b"first");
}

// parity: VisualBatchPicker.PickedLinesInDocumentOrderElseTheActiveLine
#[test]
fn visual_batch_picker_picked_lines_in_document_order_else_the_active_line() {
    let mut session = load_session(SCRIPT);
    let all = ids(&session);
    let mut picker = BatchPicker::default();
    assert!(picker.targets(&session).is_empty());
    session.set_selection(Selection {
        active: Some(all[1]),
        selected: BTreeSet::from([all[1], all[2]]),
        anchor: Some(all[1]),
        extent: None,
    });
    assert_eq!(picker.targets(&session), vec![all[1]]);
    picker.pick(vec![all[3], all[0], all[3]]);
    assert_eq!(picker.picked(), &[all[3], all[0]]);
    assert_eq!(picker.targets(&session), vec![all[0], all[3]]);
    let rev = session.revision();
    let del = all[0];
    session
        .run(Command::new(
            b"delete",
            rev,
            BTreeSet::from([del]),
            false,
            move |d| d.remove_line(del),
        ))
        .unwrap();
    assert_eq!(picker.targets(&session), vec![all[3]]);
    picker.clear();
    assert_eq!(picker.targets(&session), vec![all[1]]);
}

// parity: VisualWarnings.FollowVisualsDraw
#[test]
fn visual_warnings_follow_visuals_draw() {
    let session = load_session(SCRIPT);
    let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    let dialogue = lines[0];
    let comment = lines[3];
    assert_eq!(
        line_warning(Family::Position, dialogue, 1000),
        LineWarning::None
    );
    assert_eq!(
        line_warning(Family::Position, dialogue, 1999),
        LineWarning::None
    );
    assert_eq!(
        line_warning(Family::Position, dialogue, 2000),
        LineWarning::NotVisible
    );
    assert_eq!(
        line_warning(Family::Position, dialogue, 999),
        LineWarning::NotVisible
    );
    assert_eq!(
        line_warning(Family::Position, comment, 4500),
        LineWarning::Comment
    );
    assert_eq!(
        line_warning(Family::VectorClip, comment, 4500),
        LineWarning::None
    );
    assert_eq!(
        line_warning(Family::Drawing, comment, 4500),
        LineWarning::None
    );
    assert_eq!(
        line_warning(Family::Drawing, comment, 100),
        LineWarning::Comment
    );
    let cross = CrosshairTool::new();
    assert!(!cross.warns_outside_line());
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

// parity: VisualFamilies.TheToolsThatNudgeTakeTheArrows
#[test]
fn visual_families_the_tools_that_nudge_take_the_arrows() {
    use hikari_visual_tools::{Key, keys, make_visual_tool};
    let nudging = [
        Family::Position,
        Family::Move,
        Family::Scale,
        Family::RectangleClip,
        Family::VectorClip,
        Family::Drawing,
        Family::PositionShifter,
        Family::Perspective,
        Family::TextOnPath,
    ];
    for info in families() {
        let tool = make_visual_tool(info.family).expect("every family instantiated");
        let nudges = nudging.contains(&info.family);
        for arrow in [keys::LEFT, keys::RIGHT, keys::UP, keys::DOWN] {
            let mut key = Key {
                key: arrow,
                ..Key::default()
            };
            assert_eq!(tool.takes_key(&key), nudges, "{:?} plain", info.family);
            key.shift = true;
            assert_eq!(tool.takes_key(&key), nudges, "{:?} shift", info.family);
            key.release = true;
            assert_eq!(tool.takes_key(&key), nudges, "{:?} release", info.family);

            let mut control = Key {
                key: arrow,
                control: true,
                ..Key::default()
            };
            assert!(!tool.takes_key(&control), "{:?} ctrl", info.family);
            control.shift = true;
            assert!(!tool.takes_key(&control), "{:?} ctrl+shift", info.family);

            let mut alt = Key {
                key: arrow,
                alt: true,
                ..Key::default()
            };
            assert_eq!(
                tool.takes_key(&alt),
                info.family == Family::Move,
                "{:?} alt",
                info.family
            );
            alt.shift = true;
            assert_eq!(
                tool.takes_key(&alt),
                info.family == Family::Move,
                "{:?} alt+shift",
                info.family
            );
        }
        for letter in b"ADWSJLIK" {
            let key = Key {
                key: i32::from(*letter),
                ..Key::default()
            };
            assert!(
                !tool.takes_key(&key),
                "{:?} letter {}",
                info.family,
                *letter as char
            );
        }
    }
}
