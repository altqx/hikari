use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::perspective::{
    BoxRect, OrgMode, PLANE_KEY, PerspectiveTool, Quad, StyleCache, Transform, centre, convex,
    from_uv, parse_plane, plane_holds, plane_value, quad_to_transform, read_line_host,
    read_line_host_cached, read_tags_host, screen_z, sub_quad, text_to_quad, to_uv,
    with_host_reader, write_transform,
};
use hikari_visual_tools::style::StyleValues;
use hikari_visual_tools::{
    Family, Gesture, Key, LegacyTimebase, PointF, Pointer, PointerButton, PointerKind,
    SourceGeometry, ToolOptionKind, ValueEdit, VideoView, VisualHost, VisualTool, family_info,
    keys, make_visual_tool, rail_order,
};

const Z: f64 = 312.5;

fn dist(a: PointF, b: PointF) -> f64 {
    (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y))
}

fn add(a: PointF, b: PointF) -> PointF {
    PointF::new(a.x + b.x, a.y + b.y)
}

fn expect_quad_near(a: &Quad, b: &Quad, tolerance: f64) {
    for i in 0..4 {
        assert!(
            dist(a[i], b[i]) < tolerance,
            "corner {i}: {},{} vs {},{}",
            a[i].x,
            a[i].y,
            b[i].x,
            b[i].y
        );
    }
}

fn sample(frx: f64, fry: f64, frz: f64, fax: f64, an: i32, pos: PointF, org: PointF) -> Transform {
    Transform {
        frx,
        fry,
        frz,
        fax,
        fscx: 120.0,
        fscy: 90.0,
        an,
        pos,
        org,
        ..Transform::default()
    }
}

fn remainder_360(a: f64) -> f64 {
    a - 360.0 * (a / 360.0).round()
}

// parity: PerspectiveMaths.ALevelBoxIsItsOwnQuad
#[test]
fn perspective_maths_a_level_box_is_its_own_quad() {
    let t = Transform {
        pos: PointF::new(320.0, 300.0),
        org: PointF::new(320.0, 300.0),
        an: 2,
        ..Transform::default()
    };
    let b = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(200.0, 40.0),
        line_height: -1.0,
    };
    let q = text_to_quad(&t, &b, Z);
    expect_quad_near(
        &q,
        &[
            PointF::new(220.0, 260.0),
            PointF::new(420.0, 260.0),
            PointF::new(420.0, 300.0),
            PointF::new(220.0, 300.0),
        ],
        1e-3,
    );
    let back = quad_to_transform(&q, &b, OrgMode::Center, &t, Z).unwrap();
    assert!(back.frx.abs() < 1e-6);
    assert!(back.fry.abs() < 1e-6);
    assert!(back.frz.abs() < 1e-6);
    assert!(back.fax.abs() < 1e-6);
    assert!((back.fscx - 100.0).abs() < 1e-4);
    assert!((back.fscy - 100.0).abs() < 1e-4);
    assert!((f64::from(back.pos.x) - 320.0).abs() < 1e-3);
    assert!((f64::from(back.pos.y) - 300.0).abs() < 1e-3);
    assert!((f64::from(back.org.x) - 320.0).abs() < 1e-3);
    assert!((f64::from(back.org.y) - 280.0).abs() < 1e-3);
}

// parity: PerspectiveMaths.ABoxUnderAUnitKeepsItsScale
#[test]
fn perspective_maths_a_box_under_a_unit_keeps_its_scale() {
    let t = Transform {
        pos: PointF::new(320.0, 200.0),
        org: PointF::new(320.0, 200.0),
        an: 7,
        fscx: 10000.0,
        fscy: 10000.0,
        ..Transform::default()
    };
    let b = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(0.5, 0.5),
        line_height: -1.0,
    };
    let q = text_to_quad(&t, &b, Z);
    let back = quad_to_transform(&q, &b, OrgMode::Keep, &t, Z).unwrap();
    assert!((back.fscx - 10000.0).abs() < 1e-2);
    assert!((back.fscy - 10000.0).abs() < 1e-2);
    expect_quad_near(&text_to_quad(&back, &b, Z), &q, 1e-3);
    assert!(
        quad_to_transform(
            &q,
            &BoxRect {
                top_left: PointF::new(0.0, 0.0),
                bottom_right: PointF::new(0.0, 0.5),
                line_height: -1.0,
            },
            OrgMode::Keep,
            &t,
            Z
        )
        .is_none()
    );
}

// parity: PerspectiveMaths.ABoxUnderAUnitIsAnchoredByItsOwnSize
#[test]
fn perspective_maths_a_box_under_a_unit_is_anchored_by_its_own_size() {
    for an in [2, 3, 5, 9] {
        let t = Transform {
            pos: PointF::new(300.0, 200.0),
            org: PointF::new(300.0, 200.0),
            an,
            fscx: 10000.0,
            fscy: 10000.0,
            ..Transform::default()
        };
        let b = BoxRect {
            top_left: PointF::new(0.0, 0.0),
            bottom_right: PointF::new(0.5, 0.5),
            line_height: -1.0,
        };
        let mut moved = text_to_quad(&t, &b, Z);
        for p in &mut moved {
            p.x += 10.0;
        }
        let back = quad_to_transform(&moved, &b, OrgMode::Keep, &t, Z).unwrap();
        expect_quad_near(&text_to_quad(&back, &b, Z), &moved, 1e-2);
    }
}

// parity: PerspectiveMaths.TheTagsAQuadGivesRenderOntoIt
#[test]
fn perspective_maths_the_tags_a_quad_gives_render_onto_it() {
    let b = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(180.0, 36.0),
        line_height: -1.0,
    };
    let cases = [
        sample(
            20.0,
            30.0,
            10.0,
            0.0,
            2,
            PointF::new(320.0, 200.0),
            PointF::new(320.0, 200.0),
        ),
        sample(
            -35.0,
            15.0,
            -20.0,
            0.2,
            7,
            PointF::new(100.0, 80.0),
            PointF::new(200.0, 120.0),
        ),
        sample(
            10.0,
            -40.0,
            45.0,
            -0.3,
            5,
            PointF::new(400.0, 180.0),
            PointF::new(380.0, 160.0),
        ),
        sample(
            0.0,
            25.0,
            0.0,
            0.0,
            3,
            PointF::new(600.0, 340.0),
            PointF::new(500.0, 300.0),
        ),
        sample(
            -15.0,
            0.0,
            170.0,
            0.1,
            9,
            PointF::new(500.0, 60.0),
            PointF::new(320.0, 180.0),
        ),
        sample(
            30.0,
            30.0,
            -60.0,
            0.0,
            1,
            PointF::new(50.0, 330.0),
            PointF::new(60.0, 300.0),
        ),
    ];
    for t in cases {
        let q = text_to_quad(&t, &b, Z);
        assert!(convex(&q));
        for mode in [OrgMode::Center, OrgMode::NoFax, OrgMode::Keep] {
            let back = quad_to_transform(&q, &b, mode, &t, Z).unwrap();
            assert_eq!(back.an, t.an);
            expect_quad_near(&text_to_quad(&back, &b, Z), &q, 1e-2);
        }
        let kept = quad_to_transform(&q, &b, OrgMode::Keep, &t, Z).unwrap();
        assert!(remainder_360(kept.frx - t.frx).abs() < 1e-3);
        assert!(remainder_360(kept.fry - t.fry).abs() < 1e-3);
        assert!(remainder_360(kept.frz - t.frz).abs() < 1e-3);
        assert!((kept.fax - t.fax).abs() < 1e-4);
        assert!((kept.fscx - t.fscx).abs() < 1e-3);
        assert!((kept.fscy - t.fscy).abs() < 1e-3);
        assert!((f64::from(kept.pos.x) - f64::from(t.pos.x)).abs() < 1e-2);
        assert!((f64::from(kept.pos.y) - f64::from(t.pos.y)).abs() < 1e-2);
    }
}

// parity: PerspectiveMaths.NoFaxFindsAnOrgWithoutShear
#[test]
fn perspective_maths_no_fax_finds_an_org_without_shear() {
    let b = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(200.0, 50.0),
        line_height: -1.0,
    };
    let t = sample(
        25.0,
        -30.0,
        12.0,
        0.0,
        7,
        PointF::new(200.0, 120.0),
        PointF::new(260.0, 210.0),
    );
    let q = text_to_quad(&t, &b, Z);
    let c = quad_to_transform(&q, &b, OrgMode::Center, &t, Z).unwrap();
    let nf = quad_to_transform(&q, &b, OrgMode::NoFax, &t, Z).unwrap();
    assert!(c.fax.abs() > 1e-3);
    assert!(nf.fax.abs() < 1e-4);
    expect_quad_near(&text_to_quad(&nf, &b, Z), &q, 1e-2);
}

// parity: PerspectiveMaths.TheBorderKeepsItsProportion
#[test]
fn perspective_maths_the_border_keeps_its_proportion() {
    let t = Transform {
        pos: PointF::new(320.0, 200.0),
        org: PointF::new(320.0, 200.0),
        bord: PointF::new(2.0, 2.0),
        shad: PointF::new(1.0, 3.0),
        ..Transform::default()
    };
    let b = BoxRect {
        top_left: PointF::new(0.0, 0.0),
        bottom_right: PointF::new(100.0, 20.0),
        line_height: -1.0,
    };
    let mut q = text_to_quad(&t, &b, Z);
    q[1].x += 100.0;
    q[2].x += 100.0;
    q[2].y -= 10.0;
    q[3].y -= 10.0;
    let back = quad_to_transform(&q, &b, OrgMode::Center, &t, Z).unwrap();
    assert!((back.fscx - 200.0).abs() < 1e-3);
    assert!((back.fscy - 50.0).abs() < 1e-3);
    assert!((f64::from(back.bord.x) - 4.0).abs() < 1e-4);
    assert!((f64::from(back.bord.y) - 1.0).abs() < 1e-4);
    assert!((f64::from(back.shad.x) - 2.0).abs() < 1e-4);
    assert!((f64::from(back.shad.y) - 1.5).abs() < 1e-4);
}

// parity: PerspectiveMaths.APlaneHoldsShortOfItsHorizon
#[test]
fn perspective_maths_a_plane_holds_short_of_its_horizon() {
    let rect = [
        PointF::new(0.0, 0.0),
        PointF::new(100.0, 0.0),
        PointF::new(100.0, 100.0),
        PointF::new(0.0, 100.0),
    ];
    assert!(plane_holds(
        &rect,
        PointF::new(0.25, 0.25),
        PointF::new(0.75, 0.75)
    ));
    let steep = [
        PointF::new(45.0, 0.0),
        PointF::new(55.0, 0.0),
        PointF::new(100.0, 100.0),
        PointF::new(0.0, 100.0),
    ];
    assert!(!plane_holds(
        &steep,
        PointF::new(0.25, 0.25),
        PointF::new(0.75, 0.75)
    ));
    assert!(plane_holds(
        &steep,
        PointF::new(0.0, 0.0),
        PointF::new(1.0, 1.0)
    ));
    assert!(!plane_holds(
        &rect,
        PointF::new(0.75, 0.25),
        PointF::new(0.25, 0.75)
    ));
}

// parity: PerspectiveMaths.ThePlaneIsWrittenAsArch1t3chtsAegisubWritesIt
#[test]
fn perspective_maths_the_plane_is_written_as_arch1t3chts_aegisub_writes_it() {
    let plane = [
        PointF::new(600.0, 300.0),
        PointF::new(1000.0, 300.5),
        PointF::new(1000.25, 500.0),
        PointF::new(-0.25, 500.0),
    ];
    assert_eq!(
        plane_value(&plane),
        b"600.00;300.00|1000.00;300.50|1000.25;500.00|-0.25;500.00"
    );
    let read = parse_plane(&plane_value(&plane)).unwrap();
    assert_eq!(read, plane);
    let bare = parse_plane(b"600;300|1000;300|1000;500|600;500").unwrap();
    assert_eq!(bare[2].x, 1000.0);
    assert!(
        plane_value(&[
            PointF::new(f32::NAN, 0.0),
            PointF::new(1.0, 0.0),
            PointF::new(1.0, 1.0),
            PointF::new(0.0, 1.0)
        ])
        .is_empty()
    );
    for bad in [
        &b"1;2|3;4|5;6"[..],
        b"1;2|3;4|5;6|7;8|9;10",
        b"1;2;3|3;4|5;6|7;8",
        b"1;x|3;4|5;6|7;8",
        b"1;inf|3;4|5;6|7;8",
        b"",
    ] {
        assert!(parse_plane(bad).is_none());
    }
}

// parity: PerspectiveMaths.QuadsAndThePlane
#[test]
fn perspective_maths_quads_and_the_plane() {
    let q = [
        PointF::new(100.0, 100.0),
        PointF::new(300.0, 120.0),
        PointF::new(280.0, 260.0),
        PointF::new(90.0, 240.0),
    ];
    assert!(convex(&q));
    assert!(!convex(&[
        PointF::new(100.0, 100.0),
        PointF::new(280.0, 260.0),
        PointF::new(300.0, 120.0),
        PointF::new(90.0, 240.0),
    ]));
    for uv in [
        PointF::new(0.0, 0.0),
        PointF::new(1.0, 0.0),
        PointF::new(1.0, 1.0),
        PointF::new(0.0, 1.0),
        PointF::new(0.3, 0.7),
    ] {
        let xy = from_uv(&q, uv);
        let back = to_uv(&q, xy);
        assert!((f64::from(back.x) - f64::from(uv.x)).abs() < 1e-4);
        assert!((f64::from(back.y) - f64::from(uv.y)).abs() < 1e-4);
    }
    expect_quad_near(
        &sub_quad(&q, PointF::new(0.0, 0.0), PointF::new(1.0, 1.0)),
        &q,
        1e-3,
    );
    assert!(dist(centre(&q), from_uv(&q, PointF::new(0.5, 0.5))) < 1e-3);
    assert_eq!(screen_z(360, 360), 312.5);
    assert_eq!(screen_z(360, 720), 156.25);
    assert_eq!(screen_z(0, 0), 312.5);
}

#[derive(Default)]
struct MeasureRecord {
    last_scale_x: f64,
    last_font: String,
    last_bold: bool,
    last_italic: bool,
    last_spacing: f64,
    last_text: String,
    calls: usize,
}

#[derive(Default)]
struct FixedMeasure {
    rec: std::sync::Mutex<MeasureRecord>,
}

impl FixedMeasure {
    fn snapshot(&self) -> (usize, f64, String, bool, bool, f64, String) {
        let r = self.rec.lock().unwrap();
        (
            r.calls,
            r.last_scale_x,
            r.last_font.clone(),
            r.last_bold,
            r.last_italic,
            r.last_spacing,
            r.last_text.clone(),
        )
    }

    fn calls(&self) -> usize {
        self.rec.lock().unwrap().calls
    }

    fn reset_calls(&self) {
        self.rec.lock().unwrap().calls = 0;
    }
}

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        let mut r = self.rec.lock().unwrap();
        r.calls += 1;
        r.last_scale_x = style.scale_x;
        r.last_font = style.font_family.clone();
        r.last_bold = style.bold;
        r.last_italic = style.italic;
        r.last_spacing = style.spacing;
        r.last_text = text.to_owned();
        let u_len = text.encode_utf16().count();
        Some(TextExtents {
            width: f64::from((u_len as f64 * style.font_size * 0.5) as f32),
            height: f64::from(style.font_size as f32),
            descent: 0.0,
            ext_lead: 0.0,
        })
    }
}

fn script_of(texts: &[&str], extra_info: &str, extra_styles: &str, with_default: bool) -> String {
    let mut s = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n{extra_info}\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
    );
    if with_default {
        s.push_str(
            "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,\
100,0,0,1,2,1,2,10,10,10,1\n",
        );
    }
    s.push_str(extra_styles);
    s.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for t in texts {
        if t.starts_with("Dialogue:") || t.starts_with("Comment:") {
            s.push_str(t);
            s.push('\n');
        } else {
            s.push_str("Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,");
            s.push_str(t);
            s.push('\n');
        }
    }
    s
}

fn apart(texts: &[&str]) -> Vec<String> {
    texts
        .iter()
        .enumerate()
        .map(|(i, t)| format!("Dialogue: {i},0:00:01.00,0:00:03.00,Default,,0,0,0,,{t}"))
        .collect()
}

struct Host {
    v: VideoView,
    s: Option<DocumentSession>,
    g: Option<Gesture>,
    targets: Vec<LineId>,
    time: i64,
    measure: FixedMeasure,
    with_measure: bool,
    changes: usize,
    script: String,
    leased: HashSet<String>,
    uncovered: String,
}

impl Host {
    fn new(texts: &[&str]) -> Self {
        Self::with_extra(texts, "", "", true)
    }

    fn from_strings(
        texts: &[String],
        extra_info: &str,
        extra_styles: &str,
        with_default: bool,
    ) -> Self {
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        Self::with_extra(&refs, extra_info, extra_styles, with_default)
    }

    fn with_extra(
        texts: &[&str],
        extra_info: &str,
        extra_styles: &str,
        with_default: bool,
    ) -> Self {
        let mut v = VideoView::default();
        v.set_client(640, 400, 40);
        v.set_script(640, 360);
        v.open(SourceGeometry {
            width: 1280,
            height: 720,
            sar_num: 0,
            sar_den: 1,
        });
        v.refresh_tool_transform();
        let mut h = Self {
            v,
            s: None,
            g: None,
            targets: Vec::new(),
            time: 1500,
            measure: FixedMeasure::default(),
            with_measure: true,
            changes: 0,
            script: script_of(texts, extra_info, extra_styles, with_default),
            leased: HashSet::new(),
            uncovered: String::new(),
        };
        h.reopen();
        h
    }

    fn reopen(&mut self) {
        let doc = SubtitleDocument::new(load_ass(self.script.as_bytes()).document);
        let mut session = DocumentSession::new(doc, false);
        let id = session.document().lines().next().unwrap().id;
        let mut sel = BTreeSet::new();
        sel.insert(id);
        session.set_selection(Selection {
            active: Some(id),
            selected: sel,
            anchor: Some(id),
            extent: None,
        });
        self.targets = vec![id];
        self.s = Some(session);
    }

    fn line_id(&self, i: usize) -> LineId {
        self.s
            .as_ref()
            .unwrap()
            .document()
            .lines()
            .nth(i)
            .unwrap()
            .id
    }

    fn line_record(&self, i: usize) -> Line {
        (**self.s.as_ref().unwrap().document().lines().nth(i).unwrap()).clone()
    }

    fn text(&self, i: usize) -> String {
        String::from_utf8(self.line_record(i).text).unwrap()
    }

    fn select_row(&mut self, i: usize) {
        let id = self.line_id(i);
        let mut sel = BTreeSet::new();
        sel.insert(id);
        self.s.as_mut().unwrap().set_selection(Selection {
            active: Some(id),
            selected: sel,
            anchor: Some(id),
            extent: None,
        });
        self.targets = vec![id];
    }
}

impl VisualHost for Host {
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
        self.targets.clone()
    }

    fn begin_gesture(
        &mut self,
        targets: Vec<LineId>,
        history: String,
    ) -> Result<(), CommandRefusal> {
        if self.g.is_some() {
            return Err(CommandRefusal::Invalid);
        }
        let gesture = Gesture::begin(self.s.as_ref().unwrap(), targets, history)?;
        self.g = Some(gesture);
        Ok(())
    }

    fn gesture(&self) -> Option<&Gesture> {
        self.g.as_ref()
    }

    fn gesture_mut(&mut self) -> Option<&mut Gesture> {
        self.g.as_mut()
    }

    fn commit_gesture(&mut self) -> Result<(), CommandRefusal> {
        let gesture = self.g.take().ok_or(CommandRefusal::Invalid)?;
        gesture.commit(self.s.as_mut().unwrap())
    }

    fn cancel_gesture(&mut self) {
        self.g = None;
    }

    fn measure_label(&self, _text: &str) -> (i32, i32) {
        (0, 0)
    }

    fn tool_changed(&mut self) {
        self.changes += 1;
    }

    fn video_time_ms(&self) -> i64 {
        self.time
    }

    fn timebase(&self) -> LegacyTimebase {
        LegacyTimebase::default()
    }

    fn text_measure(&self) -> Option<&dyn TextMeasurePort> {
        self.with_measure
            .then_some(&self.measure as &dyn TextMeasurePort)
    }

    fn font_leased(&self, name: &str) -> bool {
        self.leased.contains(&name.to_ascii_lowercase())
    }

    fn falls_back_to_leased(&self, _font: &str, _bold: bool, _italic: bool, text: &str) -> bool {
        !self.leased.is_empty() && text.chars().any(|c| self.uncovered.contains(c))
    }
}

// parity: PerspectiveTags.ReadsTheFirstBlockAndTheFirstPosition
#[test]
fn perspective_tags_reads_the_first_block_and_the_first_position() {
    let host = Host::new(&[
        "{\\an7\\frx10\\fry20\\fr30\\fax0.25\\fscx80\\fscy120\\bord3\\ybord5\\shad2}Hello{\\pos(9,9)\\frx99}",
        "{\\a6\\org(1,2)}Hi{\\pos(100,50)}",
        "{\\move(100,100,300,200,0,1000)}Moving",
    ]);
    let a = read_tags_host(&host, &host.line_record(0));
    assert_eq!(a.transform.an, 7);
    assert_eq!(a.transform.frx, 10.0);
    assert_eq!(a.transform.fry, 20.0);
    assert_eq!(a.transform.frz, 30.0);
    assert_eq!(a.transform.fax, 0.25);
    assert_eq!(a.transform.fscx, 80.0);
    assert_eq!(a.transform.fscy, 120.0);
    assert_eq!(a.transform.bord.x, 3.0);
    assert_eq!(a.transform.bord.y, 5.0);
    assert_eq!(a.transform.shad.x, 2.0);
    assert_eq!(a.transform.pos.x, 9.0);
    assert_eq!(a.transform.org.x, 9.0);

    let b = read_tags_host(&host, &host.line_record(1));
    assert_eq!(b.transform.an, 8);
    assert_eq!(b.transform.org.x, 1.0);
    assert_eq!(b.transform.org.y, 2.0);
    assert_eq!(b.transform.pos.y, 50.0);
    assert_eq!(b.transform.bord.x, 2.0);
    assert_eq!(b.transform.shad.y, 1.0);

    let c = read_tags_host(&host, &host.line_record(2));
    assert!(c.has_move);
    assert_eq!(c.transform.pos.x, 200.0);
    assert_eq!(c.transform.pos.y, 150.0);
    assert_eq!(c.move_times, ",0,1000");
}

// parity: PerspectiveTags.MeasuresTheTextAtAScaleOf100
#[test]
fn perspective_tags_measures_the_text_at_a_scale_of_100() {
    let mut host = Host::from_strings(
        &apart(&[
            "{\\fscx200\\fs20\\fnMono}Hello\\Nab",
            "{\\p1}m 10 20 l 110 20 110 70 10 70",
            "{\\p2}m 0 0 l 100 50",
        ]),
        "",
        "",
        true,
    );
    let a = read_line_host(&host, &host.line_record(0)).unwrap();
    let (_, scale_x, font, _, _, _, _) = host.measure.snapshot();
    assert_eq!(scale_x, 100.0);
    assert_eq!(font, "Mono");
    assert_eq!(a.box_rect.width(), 50.0);
    assert_eq!(a.box_rect.height(), 40.0);
    let b = read_line_host(&host, &host.line_record(1)).unwrap();
    assert_eq!(b.box_rect.top_left.x, 10.0);
    assert_eq!(b.box_rect.top_left.y, 20.0);
    assert_eq!(b.box_rect.bottom_right.x, 110.0);
    assert_eq!(b.box_rect.bottom_right.y, 70.0);
    let c = read_line_host(&host, &host.line_record(2)).unwrap();
    assert_eq!(c.box_rect.bottom_right.x, 50.0);
    host.with_measure = false;
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
}

// parity: PerspectiveTags.ABaselineOffsetMovesADrawingsBox
#[test]
fn perspective_tags_a_baseline_offset_moves_a_drawings_box() {
    let host = Host::new(&[
        "{\\pbo20\\p1}m 0 0 l 100 0 100 40 0 40",
        "{\\pbo50\\r\\p1}m 0 0 l 100 0 100 40 0 40",
        "{\\pbo-10\\p1}m 0 0 l 100 0 100 40 0 40",
        "{\\pbo100\\p2}m 0 0 l 200 0 200 80 0 80",
    ]);
    let inside = read_line_host(&host, &host.line_record(0)).unwrap();
    assert_eq!(inside.box_rect.top_left.y, 0.0);
    assert_eq!(inside.box_rect.layout_height(), 40.0);
    for i in [1, 3] {
        let below = read_line_host(&host, &host.line_record(i)).unwrap();
        assert_eq!(below.box_rect.top_left.y, 10.0);
        assert_eq!(below.box_rect.bottom_right.y, 50.0);
        assert_eq!(below.box_rect.layout_height(), 50.0);
    }
    let above = read_line_host(&host, &host.line_record(2)).unwrap();
    assert_eq!(above.box_rect.top_left.y, 0.0);
    assert_eq!(above.box_rect.layout_height(), 50.0);
}

// parity: PerspectiveTags.WritesIntoTheFirstBlock
#[test]
fn perspective_tags_writes_into_the_first_block() {
    let style = StyleValues {
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"1".to_vec(),
        ..StyleValues::default()
    };
    let mut t = Transform {
        pos: PointF::new(320.004, 180.5),
        org: PointF::new(300.0, 170.0),
        frx: 12.34567,
        fry: 0.0,
        frz: -5.0,
        fax: 0.1234567,
        fscx: 100.0,
        fscy: 87.5,
        bord: PointF::new(2.0, 3.0),
        shad: PointF::new(1.0, 1.0),
        ..Transform::default()
    };
    assert_eq!(
        write_transform(
            "{\\blur2\\frx3\\pos(1,2)\\fr9\\bord5\\t(\\frz90)\\c&HFF&}Text",
            &t,
            &style,
            None,
            false
        ),
        "{\\blur2\\pos(320,180.5)\\org(300,170)\\fax0.123457\\fscy87.5\\frz-5\\frx12.3457\\ybord3\\t(\\frz90)\\c&HFF&}Text"
    );
    t.fax = 0.0;
    t.frx = 0.0;
    t.frz = 0.0;
    t.fscy = 100.0;
    t.bord = PointF::new(2.0, 2.0);
    assert_eq!(
        write_transform("Text", &t, &style, None, false),
        "{\\pos(320,180.5)\\org(300,170)}Text"
    );
    assert_eq!(
        write_transform(
            "{\\move(100,100,300,200,0,1000)}Text",
            &t,
            &style,
            Some(PointF::new(200.0, 150.0)),
            false
        ),
        "{\\move(220,130.5,420,230.5,0,1000)}Text"
    );
}

// parity: PerspectiveTags.ReadsAStyleReset
#[test]
fn perspective_tags_reads_a_style_reset() {
    let host = Host::new(&[
        "{\\frx30\\fscx50\\r}Text",
        "{\\frx30\\rDefault\\fry5}Text",
        "{\\fax1}{\\frx30\\rNone}Text",
    ]);
    let a = read_tags_host(&host, &host.line_record(0));
    assert_eq!(a.transform.frx, 0.0);
    assert_eq!(a.transform.fscx, 100.0);
    let b = read_tags_host(&host, &host.line_record(1));
    assert_eq!(b.transform.frx, 0.0);
    assert_eq!(b.transform.fry, 5.0);
    let c = read_tags_host(&host, &host.line_record(2));
    assert_eq!(c.transform.frx, 0.0);
    assert_eq!(c.transform.fax, 0.0);
}

// parity: PerspectiveTags.MeasuresASoftBreakAsASpace
#[test]
fn perspective_tags_measures_a_soft_break_as_a_space() {
    let host = Host::new(&["ab\\ncd"]);
    let a = read_line_host(&host, &host.line_record(0)).unwrap();
    assert_eq!(a.box_rect.width(), 100.0);
    assert_eq!(a.box_rect.height(), 40.0);
    let wrap = Host::with_extra(&["ab\\ncd"], "WrapStyle: 2", "", true);
    let b = read_line_host(&wrap, &wrap.line_record(0)).unwrap();
    assert_eq!(b.box_rect.width(), 40.0);
    assert_eq!(b.box_rect.height(), 80.0);
}

// parity: PerspectiveTags.WritesAcrossTheLeadingBlocks
#[test]
fn perspective_tags_writes_across_the_leading_blocks() {
    let style = StyleValues {
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"1".to_vec(),
        ..StyleValues::default()
    };
    let t = Transform {
        pos: PointF::new(320.0, 180.5),
        org: PointF::new(300.0, 170.0),
        frx: 5.0,
        fscx: 100.0,
        fscy: 100.0,
        bord: PointF::new(2.0, 2.0),
        shad: PointF::new(1.0, 1.0),
        ..Transform::default()
    };
    assert_eq!(
        write_transform("{\\frx10}{\\frx20\\blur1}Text", &t, &style, None, false),
        "{\\pos(320,180.5)\\org(300,170)\\frx5}{\\blur1}Text"
    );
    assert_eq!(
        write_transform("{\\frx10}{\\frx20}Text", &t, &style, None, false),
        "{\\pos(320,180.5)\\org(300,170)\\frx5}Text"
    );
    assert_eq!(
        write_transform("{\\frx30\\r\\blur1}Text", &t, &style, None, false),
        "{\\r\\pos(320,180.5)\\org(300,170)\\fax0\\fscx100\\fscy100\\frz0\\frx5\\fry0\\xbord2\\ybord2\\xshad1\\yshad1\\blur1}Text"
    );
    assert_eq!(
        write_transform("{\\an7}{\\frx30\\rAlt}Text", &t, &style, None, false),
        "{\\an7}{\\rAlt\\pos(320,180.5)\\org(300,170)\\fax0\\fscx100\\fscy100\\frz0\\frx5\\fry0\\xbord2\\ybord2\\xshad1\\yshad1}Text"
    );
    assert_eq!(
        write_transform(
            "{\\pos(10,20)}a{\\move(1,2,3,4)}",
            &t,
            &style,
            Some(PointF::new(10.0, 20.0)),
            false
        ),
        "{\\pos(320,180.5)\\org(300,170)\\frx5}a{\\move(1,2,3,4)}"
    );
}

// parity: PerspectiveTags.ReadsThePositionAsLibass
#[test]
fn perspective_tags_reads_the_position_as_libass() {
    let host = Host::new(&[
        "{\\move(100,100,300,200,0,0)}Moving",
        "{\\a4}x",
        "{\\a8}x",
        "{\\a99\\an5}x",
        "{\\pos(1,2,3)\\org(1,2,3)}a{\\pos(5,6)\\org(7,8)}",
        "{\\pos(a,7)}x",
    ]);
    let a = read_tags_host(&host, &host.line_record(0));
    assert_eq!(a.transform.pos.x, 150.0);
    assert_eq!(a.transform.pos.y, 125.0);
    assert_eq!(read_tags_host(&host, &host.line_record(1)).transform.an, 7);
    assert_eq!(read_tags_host(&host, &host.line_record(2)).transform.an, 7);
    assert_eq!(read_tags_host(&host, &host.line_record(3)).transform.an, 2);
    let e = read_tags_host(&host, &host.line_record(4));
    assert_eq!(e.transform.pos.x, 5.0);
    assert_eq!(e.transform.org.x, 7.0);
    assert_eq!(
        read_tags_host(&host, &host.line_record(5)).transform.pos.x,
        0.0
    );
}

// parity: PerspectiveTags.MeasuresTheTextAsLibassShowsIt
#[test]
fn perspective_tags_measures_the_text_as_libass_shows_it() {
    let host = Host::from_strings(
        &apart(&[
            "{\\q2}ab\\ncd",
            "Hello \\{w\\}",
            "{\\fs+10}ab",
            "{\\fs0}ab",
            "{\\fs-5}ab",
            "a{b",
            "{\\p1}m 0 0 l 10 0 10 10{\\c&HFF&}l 100 100",
            "{\\p1}m 0 0 l 10 0 10 10{\\p0}",
            "ab{\\p1}m 0 0 l 1 1{\\p0}",
        ]),
        "",
        "",
        true,
    );
    let bx = |i| read_line_host(&host, &host.line_record(i));
    assert_eq!(bx(0).unwrap().box_rect.height(), 80.0);
    assert_eq!(bx(1).unwrap().box_rect.width(), 180.0);
    assert_eq!(bx(2).unwrap().box_rect.width(), 80.0);
    assert_eq!(bx(3).unwrap().box_rect.width(), 40.0);
    assert_eq!(bx(4).unwrap().box_rect.width(), 20.0);
    assert_eq!(bx(5).unwrap().box_rect.width(), 60.0);
    assert!(bx(6).is_none());
    assert_eq!(bx(7).unwrap().box_rect.bottom_right.x, 10.0);
    assert!(bx(8).is_none());
    let wrap = Host::with_extra(&["{\\q0}ab\\ncd"], "WrapStyle: 2", "", true);
    assert_eq!(
        read_line_host(&wrap, &wrap.line_record(0))
            .unwrap()
            .box_rect
            .height(),
        40.0
    );
}

// parity: PerspectiveTags.KeepsTheBlocksComments
#[test]
fn perspective_tags_keeps_the_blocks_comments() {
    let style = StyleValues {
        scale_x: b"100".to_vec(),
        scale_y: b"100".to_vec(),
        angle: b"0".to_vec(),
        outline_width: b"2".to_vec(),
        shadow: b"1".to_vec(),
        ..StyleValues::default()
    };
    let t = Transform {
        pos: PointF::new(320.0, 180.5),
        org: PointF::new(300.0, 170.0),
        frx: 5.0,
        fscx: 100.0,
        fscy: 100.0,
        bord: PointF::new(2.0, 2.0),
        shad: PointF::new(1.0, 1.0),
        ..Transform::default()
    };
    assert_eq!(
        write_transform(
            "{\\frx10 note\\blur1\\pos(1,2) here}Text",
            &t,
            &style,
            None,
            false
        ),
        "{ note here\\blur1\\pos(320,180.5)\\org(300,170)\\frx5}Text"
    );
    assert_eq!(
        write_transform(
            "{\\move(1,2,3,4,0,0) m}x",
            &t,
            &style,
            Some(PointF::new(310.0, 160.5)),
            false
        ),
        "{\\move(11,22,13,24,0,0) m\\org(300,170)\\frx5}x"
    );
    assert_eq!(
        write_transform("{\\an7}a{\\pos(1,2,3)\\pos(5,6)}", &t, &style, None, false),
        "{\\an7\\pos(320,180.5)\\org(300,170)\\frx5}a{\\pos(1,2,3)\\pos(5,6)}"
    );
}

// parity: PerspectiveTags.AHostileLineTakesLinearTime
#[test]
fn perspective_tags_a_hostile_line_takes_linear_time() {
    let braces = "{".repeat(400_000);
    let escapes = "\\h".repeat(100_000);
    let blocks = format!("{}x", "{\\frx1}".repeat(70_000));
    let host = Host::from_strings(
        &apart(&[&braces, &escapes, &blocks]),
        "WrapStyle: 2",
        "",
        true,
    );
    let started = Instant::now();
    for i in 0..3 {
        let rec = host.line_record(i);
        assert_eq!(read_line_host(&host, &rec).is_some(), i == 2);
        let state = read_tags_host(&host, &rec);
        let text = String::from_utf8_lossy(&rec.text);
        assert!(
            !write_transform(
                &text,
                &state.transform,
                &StyleValues::default(),
                None,
                false
            )
            .is_empty()
        );
    }
    assert!(started.elapsed().as_millis() < 5000);
}

// parity: PerspectiveTags.ManyResetsAndStylesTakeLinearTime
#[test]
fn perspective_tags_many_resets_and_styles_take_linear_time() {
    let mut styles = String::new();
    for i in 0..20_000 {
        styles.push_str(&format!(
            "Style: S{i},Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n"
        ));
    }
    let resets = format!("{{{}\\frx5}}x", "\\rNone".repeat(20_000));
    let host = Host::with_extra(&[&resets], "", &styles, true);
    let started = Instant::now();
    let state = read_line_host(&host, &host.line_record(0)).unwrap();
    assert_eq!(state.transform.frx, 5.0);
    assert!(started.elapsed().as_millis() < 2000);
}

// parity: PerspectiveTags.AGlyphChangeAfterTheTextIsNotMeasured
#[test]
fn perspective_tags_a_glyph_change_after_the_text_is_not_measured() {
    let host = Host::from_strings(
        &apart(&[
            "A{\\fs80}B",
            "A{\\c&HFF&}B",
            "\\N{\\fscx50}B",
            "A{\\rDefault}B",
            "{\\fs80}A",
        ]),
        "",
        "",
        true,
    );
    let bx = |i| read_line_host(&host, &host.line_record(i));
    assert!(bx(0).is_none());
    assert_eq!(bx(1).unwrap().box_rect.width(), 40.0);
    assert!(bx(2).is_none());
    assert!(bx(3).is_none());
    assert_eq!(bx(4).unwrap().box_rect.width(), 40.0);
}

// parity: PerspectiveTags.ALineLibassWrapsIsNotMeasured
#[test]
fn perspective_tags_a_line_libass_wraps_is_not_measured() {
    let wide = "a".repeat(40);
    let q2 = format!("{{\\q2}}{wide}");
    let sc50 = format!("{{\\fscx50}}{wide}");
    let host = Host::from_strings(&apart(&[&wide, &q2, &sc50]), "", "", true);
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
    let unwrapped = Host::with_extra(&[&wide], "WrapStyle: 2", "", true);
    assert!(read_line_host(&unwrapped, &unwrapped.line_record(0)).is_some());
}

// parity: PerspectiveTags.MeasuresWithTheLeadingSpacingWeightAndSlant
#[test]
fn perspective_tags_measures_with_the_leading_spacing_weight_and_slant() {
    let host = Host::new(&["{\\fsp20\\b1\\i1}AB"]);
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    let (_, _, _, bold, italic, spacing, _) = host.measure.snapshot();
    assert_eq!(spacing, 20.0);
    assert!(bold);
    assert!(italic);
    let reset = Host::new(&["{\\b1\\b\\i1\\i}AB"]);
    assert!(read_line_host(&reset, &reset.line_record(0)).is_some());
    let (_, _, _, bold2, italic2, _, _) = reset.measure.snapshot();
    assert!(!bold2);
    assert!(!italic2);
}

// parity: PerspectiveTags.AnAnimatedQuadIsNotMeasured
#[test]
fn perspective_tags_an_animated_quad_is_not_measured() {
    let host = Host::new(&[
        "{\\t(0,1000,\\frx60)}Text",
        "{\\t(0,1000,\\fs80)}Text",
        "Te{\\t(\\fscx50)}xt",
        "{\\t(0,1000,\\c&HFF&)}Text",
        "{\\p1\\t(\\frz30)}m 0 0 l 10 0 10 10",
    ]);
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_none());
    assert!(read_line_host(&host, &host.line_record(2)).is_none());
    assert!(read_line_host(&host, &host.line_record(3)).is_some());
    assert!(read_line_host(&host, &host.line_record(4)).is_none());
}

// parity: PerspectiveTags.AValuelessTagResets
#[test]
fn perspective_tags_a_valueless_tag_resets() {
    let host = Host::new(&[
        "{\\frx30\\frx\\fry20\\fry\\fax0.2\\fax}T",
        "{\\fscx50\\fscx\\frz20\\frz\\bord5\\bord\\shad3\\shad}T",
    ]);
    let a = read_tags_host(&host, &host.line_record(0));
    assert_eq!(a.transform.frx, 0.0);
    assert_eq!(a.transform.fry, 0.0);
    assert_eq!(a.transform.fax, 0.0);
    let b = read_tags_host(&host, &host.line_record(1));
    assert_eq!(b.transform.fscx, 100.0);
    assert_eq!(b.transform.frz, 0.0);
    assert_eq!(b.transform.bord.x, 2.0);
    assert_eq!(b.transform.shad.y, 1.0);
}

// parity: PerspectiveTags.AHostileLineIsMeasuredBoundedly
#[test]
fn perspective_tags_a_hostile_line_is_measured_boundedly() {
    let mut rows = "{\\pos(320,200)}a".to_owned();
    for _ in 1..64 {
        rows.push_str("\\Na");
    }
    let too_many = format!("{rows}\\Na");
    let breaks = format!("{{\\pos(320,200)}}{}", "\\N".repeat(200_000));
    let long_4097 = format!("{{\\pos(320,200)}}{}", "a".repeat(4097));
    let long_4096 = format!("{{\\pos(320,200)}}{}", "a".repeat(4096));
    let host = Host::with_extra(
        &[&rows, &too_many, &breaks, &long_4097, &long_4096],
        "WrapStyle: 2",
        "",
        true,
    );
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    assert_eq!(host.measure.calls(), 64);
    host.measure.reset_calls();
    for i in [1, 2, 3] {
        assert!(read_line_host(&host, &host.line_record(i)).is_none());
    }
    assert_eq!(host.measure.calls(), 0);
    assert!(read_line_host(&host, &host.line_record(4)).is_some());
}

// parity: PerspectiveTags.AStackIsMeasuredInOneBudget
#[test]
fn perspective_tags_a_stack_is_measured_in_one_budget() {
    let mut rows = "a".to_owned();
    for _ in 1..8 {
        rows.push_str("\\Na");
    }
    let read = |lines: usize| {
        let texts: Vec<&str> = vec![rows.as_str(); lines];
        let host = Host::with_extra(&texts, "WrapStyle: 2", "", true);
        let ok = read_line_host(&host, &host.line_record(lines - 1)).is_some();
        (ok, host.measure.calls())
    };
    assert_eq!(read(8), (true, 64));
    let (ok, calls) = read(9);
    assert!(!ok);
    assert!(calls <= 64);
}

// parity: PerspectiveTags.AHostileDrawingIsMeasuredBoundedly
#[test]
fn perspective_tags_a_hostile_drawing_is_measured_boundedly() {
    let drawing = |steps: usize| {
        format!(
            "{{\\pos(320,200)\\p1}}m 0 0 l 100 0 100 50 0 50{}",
            " l 10 10".repeat(steps)
        )
    };
    let d0 = drawing(30_000);
    let d1 = drawing(40_000);
    let host = Host::new(&[&d0, &d1]);
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    let started = Instant::now();
    assert!(read_line_host(&host, &host.line_record(1)).is_none());
    assert!(started.elapsed().as_millis() < 100);
}

// parity: PerspectiveTags.TheTextOneReadParsesIsBounded
#[test]
fn perspective_tags_the_text_one_read_parses_is_bounded() {
    let tags = |bytes: usize| {
        let mut t = "{".to_owned();
        while t.len() < bytes {
            t.push_str("\\frx0");
        }
        t.push('}');
        t
    };
    let big = format!("{{\\pos(320,200)}}{}A", tags(600 * 1024));
    let ok_s = format!("{{\\pos(320,200)}}{}A", tags(400 * 1024));
    let host = Host::from_strings(&apart(&[&big, &ok_s]), "", "", true);
    let started = Instant::now();
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(started.elapsed().as_millis() < 50);
    assert!(read_line_host(&host, &host.line_record(1)).is_some());

    let s1 = format!("{}First", tags(300 * 1024));
    let s2 = format!("{}Second", tags(300 * 1024));
    let stacked = Host::new(&[&s1, &s2]);
    assert!(read_line_host(&stacked, &stacked.line_record(1)).is_none());
    assert!(read_line_host(&stacked, &stacked.line_record(0)).is_some());
}

// parity: PerspectiveTags.TheWrapTakesTheLinesOwnStyleMargins
#[test]
fn perspective_tags_the_wrap_takes_the_lines_own_style_margins() {
    let styles = "Style: Bare,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,0,0,10,1\n\
Style: Wide,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,300,300,10,1\n";
    let a = format!("{{\\pos(320,200)\\rBare}}{}", "a".repeat(32));
    let b = format!("{{\\pos(320,200)\\rWide}}{}", "a".repeat(20));
    let host = Host::with_extra(&[&a, &b], "", styles, true);
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
}

// parity: PerspectiveTags.AMovingLineWithoutAnOriginKeepsIt
#[test]
fn perspective_tags_a_moving_line_without_an_origin_keeps_it() {
    let st = StyleValues::default();
    let t = Transform {
        pos: PointF::new(150.0, 100.0),
        org: PointF::new(150.0, 100.0),
        frx: 20.0,
        ..Transform::default()
    };
    assert!(
        !write_transform(
            "{\\move(100,100,300,200)}a",
            &t,
            &st,
            Some(PointF::new(150.0, 100.0)),
            false
        )
        .contains("\\org")
    );
    let flat = Transform {
        frx: 0.0,
        org: PointF::new(10.0, 10.0),
        ..t
    };
    assert!(
        !write_transform(
            "{\\move(100,100,300,200)}a",
            &flat,
            &st,
            Some(PointF::new(150.0, 100.0)),
            false
        )
        .contains("\\org")
    );
    let away = Transform {
        org: PointF::new(10.0, 10.0),
        ..t
    };
    assert!(
        write_transform(
            "{\\move(100,100,300,200)}a",
            &away,
            &st,
            Some(PointF::new(150.0, 100.0)),
            false
        )
        .contains("\\org(10,10)")
    );
    assert!(
        write_transform(
            "{\\move(100,100,300,200)\\org(5,5)}a",
            &t,
            &st,
            Some(PointF::new(150.0, 100.0)),
            false
        )
        .contains("\\org(150,100)")
    );
    assert!(write_transform("{\\pos(150,100)}a", &t, &st, None, false).contains("\\org(150,100)"));
}

// parity: PerspectiveTags.TheStylesAreDecodedOnceARevision
#[test]
fn perspective_tags_the_styles_are_decoded_once_a_revision() {
    let mut host = Host::new(&["{\\pos(320,200)}Text"]);
    let mut cache = StyleCache::default();
    let first = with_host_reader(&host, |r| cache.get(r));
    let second = with_host_reader(&host, |r| cache.get(r));
    assert!(Rc::ptr_eq(&first, &second));
    assert!(read_line_host_cached(&host, &host.line_record(0), &mut cache).is_some());
    let third = with_host_reader(&host, |r| cache.get(r));
    assert!(Rc::ptr_eq(&first, &third));
    let targets = host.targets.clone();
    assert!(host.begin_gesture(targets, "edit".to_owned()).is_ok());
    let id = host.line_id(0);
    host.gesture_mut()
        .unwrap()
        .stage(id, b"{\\pos(10,10)}Text".to_vec(), false);
    assert!(host.commit_gesture().is_ok());
    let fourth = with_host_reader(&host, |r| cache.get(r));
    assert!(!Rc::ptr_eq(&first, &fourth));
}

// parity: PerspectiveTags.ScalesOutlinesAndShadowsAreHeldAsLibassHoldsThem
#[test]
fn perspective_tags_scales_outlines_and_shadows_are_held_as_libass_holds_them() {
    let neg = "Style: Neg,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,-50,-20,-5,0,1,-2,-1,2,10,10,10,1\n";
    let mut host = Host::with_extra(
        &[
            "{\\pos(320,200)\\fscx-50\\fscy-1\\bord-3\\shad-2}Text",
            "{\\pos(320,200)\\xbord-1\\ybord-1\\xshad-2\\yshad-3}Text",
            "Dialogue: 0,0:00:01.00,0:00:03.00,Neg,,0,0,0,,{\\pos(320,200)}Text",
        ],
        "",
        neg,
        true,
    );
    let a = read_tags_host(&host, &host.line_record(0)).transform;
    assert_eq!(a.fscx, 0.0);
    assert_eq!(a.fscy, 0.0);
    assert_eq!(a.bord.x, 0.0);
    assert_eq!(a.bord.y, 0.0);
    assert_eq!(a.shad.x, 0.0);
    assert_eq!(a.shad.y, 0.0);
    let b = read_tags_host(&host, &host.line_record(1)).transform;
    assert_eq!(b.bord.x, 0.0);
    assert_eq!(b.bord.y, 0.0);
    assert_eq!(b.shad.x, -2.0);
    assert_eq!(b.shad.y, -3.0);
    let c = read_tags_host(&host, &host.line_record(2)).transform;
    assert_eq!(c.fscx, 0.0);
    assert_eq!(c.fscy, 0.0);
    assert_eq!(c.bord.x, 0.0);
    assert_eq!(c.shad.y, 0.0);
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
    assert_eq!(host.measure.snapshot().5, 0.0);
    let mut tool = PerspectiveTool::new();
    tool.reset(&mut host);
    assert!(!tool.has_quad());
}

// parity: PerspectiveTags.ArgumentsAreSplitAsLibassSplitsThem
#[test]
fn perspective_tags_arguments_are_split_as_libass_splits_them() {
    let host = Host::new(&[
        "{\\pos(100,)\\org(5, )}Text",
        "{\\pos( 100 , 50 )\\ frx20}Text",
        "{\\move(1,2,3,4,,0,1000)}Text",
        "{\\move(1,2,,3,4)}Text",
    ]);
    let a = read_tags_host(&host, &host.line_record(0));
    assert!(a.stacks);
    assert!(!a.own_org);
    let b = read_tags_host(&host, &host.line_record(1));
    assert_eq!(b.transform.pos.x, 100.0);
    assert_eq!(b.transform.pos.y, 50.0);
    assert_eq!(b.transform.frx, 20.0);
    let c = read_tags_host(&host, &host.line_record(2));
    assert!(c.has_move);
    assert_eq!(c.move_times, ",0,1000");
    let d = read_tags_host(&host, &host.line_record(3));
    assert!(d.has_move);
    assert_eq!(d.move_pts, [1.0, 2.0, 3.0, 4.0]);
}

// parity: PerspectiveTags.ANameEndsBeforeItsSpaces
#[test]
fn perspective_tags_a_name_ends_before_its_spaces() {
    let other = "Style: Other,Other Face,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,50,100,0,0,1,2,1,2,10,10,10,1\n";
    let host = Host::with_extra(
        &[
            "{\\pos(320,200)\\rOther \\frx20}Text",
            "{\\pos(320,200)\\fnSome Face  \\frx1}Text",
            "{\\pos(320,200)\\fn0}Text",
        ],
        "",
        other,
        true,
    );
    let a = read_tags_host(&host, &host.line_record(0));
    assert_eq!(a.transform.fscx, 50.0);
    assert_eq!(a.transform.frx, 20.0);
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    assert_eq!(host.measure.snapshot().2, "Other Face");
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
    assert_eq!(host.measure.snapshot().2, "Some Face");
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
    assert_eq!(host.measure.snapshot().2, "Arial");
}

// parity: PerspectiveTags.AWeightTheMeasureCannotTakeIsNotMeasured
#[test]
fn perspective_tags_a_weight_the_measure_cannot_take_is_not_measured() {
    let host = Host::new(&[
        "{\\pos(320,200)\\b500}AB",
        "{\\pos(320,200)\\b700}AB",
        "{\\pos(320,200)\\b400}AB",
        "{\\pos(320,200)\\b50}AB",
        "{\\pos(320,200)\\b900}AB",
    ]);
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
    assert!(host.measure.snapshot().3);
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
    assert!(!host.measure.snapshot().3);
    assert!(read_line_host(&host, &host.line_record(3)).is_some());
    assert!(!host.measure.snapshot().3);
    assert!(read_line_host(&host, &host.line_record(4)).is_none());
}

// parity: PerspectiveTags.FscResetsBothScales
#[test]
fn perspective_tags_fsc_resets_both_scales() {
    let host = Host::new(&[
        "{\\pos(320,200)\\fscx50\\fscy70\\fsc}T",
        "{\\pos(320,200)}Te{\\fsc}xt",
        "{\\pos(320,200)\\t(\\fsc)}T",
    ]);
    let a = read_tags_host(&host, &host.line_record(0));
    assert_eq!(a.transform.fscx, 100.0);
    assert_eq!(a.transform.fscy, 100.0);
    assert!(read_line_host(&host, &host.line_record(1)).is_none());
    assert!(read_line_host(&host, &host.line_record(2)).is_none());
    let t = Transform {
        pos: PointF::new(1.0, 2.0),
        org: PointF::new(1.0, 2.0),
        ..Transform::default()
    };
    let out = write_transform("{\\fscx50\\fsc}a", &t, &StyleValues::default(), None, false);
    let mut at = 0;
    while let Some(rel) = out[at..].find("\\fsc") {
        let i = at + rel;
        let next = out.as_bytes()[i + 4];
        assert!(next == b'x' || next == b'y');
        at = i + 1;
    }
}

// parity: PerspectiveTags.ATabIsMeasuredAsASpace
#[test]
fn perspective_tags_a_tab_is_measured_as_a_space() {
    let host = Host::new(&["{\\pos(320,200)}A\tB"]);
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    assert_eq!(host.measure.snapshot().6, "A B");
}

// parity: PerspectiveTags.ARowsEndSpacesAreDroppedAsLibassDropsThem
#[test]
fn perspective_tags_a_rows_end_spaces_are_dropped_as_libass_drops_them() {
    let host = Host::from_strings(
        &apart(&[
            "{\\pos(320,200)} \tA B\\n",
            "{\\pos(320,200)}\\hA ",
            "{\\pos(320,200)}A \\N B",
        ]),
        "WrapStyle: 0",
        "",
        true,
    );
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    assert_eq!(host.measure.snapshot().6, "A B");
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
    assert_eq!(host.measure.snapshot().6, "\u{00A0}A");
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
    assert_eq!(host.measure.snapshot().6, "B");
}

// parity: PerspectiveTags.AFallbackOnlyTheRendererSeesIsNotMeasured
#[test]
fn perspective_tags_a_fallback_only_the_renderer_sees_is_not_measured() {
    let mut host = Host::new(&["{\\pos(320,200)}A中", "{\\pos(320,200)}A"]);
    host.uncovered = "中".to_owned();
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    host.leased.insert("other".to_owned());
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
}

// parity: PerspectiveTags.ASpacedSurrogatePairIsNotMeasured
#[test]
fn perspective_tags_a_spaced_surrogate_pair_is_not_measured() {
    let host = Host::new(&[
        "{\\pos(320,200)\\fsp2}A\u{1F600}",
        "{\\pos(320,200)}A\u{1F600}",
        "{\\pos(320,200)\\fsp2}A",
    ]);
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
}

// parity: PerspectiveTags.ATranslationIsChargedAsTheTextItShows
#[test]
fn perspective_tags_a_translation_is_charged_as_the_text_it_shows() {
    let host = Host::new(&["{\\pos(320,200)}a"]);
    let mut line = host.line_record(0);
    let mut big = "{\\pos(320,200)".to_owned();
    while big.len() < 600 * 1024 {
        big.push_str("\\frx0");
    }
    big.push_str("}b");
    line.translation = big.into_bytes();
    assert!(read_line_host(&host, &line).is_none());
    line.translation = b"{\\pos(320,200)}b".to_vec();
    assert!(read_line_host(&host, &line).is_some());
}

// parity: PerspectiveTags.ADrawingIsReadAsLibassReadsIt
#[test]
fn perspective_tags_a_drawing_is_read_as_libass_reads_it() {
    let host = Host::from_strings(
        &apart(&[
            "{\\pos(320,200)\\p1}l 0 0 100 100",
            "{\\pos(320,200)\\p1}n 5 5 m 0 0 l 10 10",
            "{\\pos(320,200)\\p1}m 0 0 l 100 0 100 50 b 500 500 600 600",
            "{\\pos(320,200)\\p1}x l 900 900 m 0 0 l 40 0 40 20",
            "{\\pos(320,200)\\p1}m 0 0 l 30 30 s 300 300 400",
            "{\\pos(320,200)\\p1}m 0 0 s 10 0 10 10 0 10 p 70 70",
            "{\\pos(320,200)\\p1}m 0 0 l 1e1 +2.5 -.5 5",
        ]),
        "",
        "",
        true,
    );
    let bx = |i| read_line_host(&host, &host.line_record(i));
    assert!(bx(0).is_none());
    assert!(bx(1).is_none());
    let b2 = bx(2).unwrap();
    assert_eq!(b2.box_rect.width(), 100.0);
    assert_eq!(b2.box_rect.height(), 50.0);
    assert_eq!(bx(3).unwrap().box_rect.width(), 40.0);
    assert_eq!(bx(4).unwrap().box_rect.width(), 30.0);
    assert_eq!(bx(5).unwrap().box_rect.width(), 70.0);
    let b6 = bx(6).unwrap();
    assert_eq!(b6.box_rect.width(), 10.5);
    assert_eq!(b6.box_rect.height(), 5.0);
}

// parity: PerspectiveTags.ATagRunInATransformIsTheQuads
#[test]
fn perspective_tags_a_tag_run_in_a_transform_is_the_quads() {
    let host = Host::from_strings(
        &apart(&[
            "{\\t(\\pos(100,100))}Text",
            "{\\t(\\an7)}Text",
            "{\\t(0,500,\\fn Other)}Text",
            "{\\t(\\c&HFF&\\1a&H80&\\3c&H00FF00&\\alpha&H10&\\blur2\\be1\\clip(0,0,10,10))}Text",
            "{\\t(\\iclip(0,0,10,10))}Text",
        ]),
        "",
        "",
        true,
    );
    for i in [0, 1, 2] {
        assert!(read_line_host(&host, &host.line_record(i)).is_none());
    }
    for i in [3, 4] {
        assert!(read_line_host(&host, &host.line_record(i)).is_some());
    }
}

// parity: PerspectiveTags.ARelativeSizeHasItsSignFirst
#[test]
fn perspective_tags_a_relative_size_has_its_sign_first() {
    let host = Host::from_strings(
        &apart(&["{\\pos(320,200)\\fs +10}ab", "{\\pos(320,200)\\fs+10}ab"]),
        "",
        "",
        true,
    );
    let a = read_line_host(&host, &host.line_record(0)).unwrap();
    let b = read_line_host(&host, &host.line_record(1)).unwrap();
    assert_eq!(a.box_rect.height(), 10.0);
    assert_eq!(b.box_rect.height(), 80.0);
}

// parity: PerspectiveTags.TheStackIsFittedAsLibassFitsIt
#[test]
fn perspective_tags_the_stack_is_fitted_as_libass_fits_it() {
    let at = "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,";
    let text = ",,{\\bord0\\fs20}A";
    let l1 = format!("{at}285{text}");
    let l2 = format!("{at}260{text}");
    let host = Host::new(&[&l1, &l2, &l2]);
    let alone = Host::new(&[&l2]);
    let stacked = read_line_host(&host, &host.line_record(2)).unwrap();
    let nominal = read_line_host(&alone, &alone.line_record(0)).unwrap();
    assert!(
        (f64::from(stacked.transform.pos.y) - (f64::from(nominal.transform.pos.y) - 45.0)).abs()
            < 0.05
    );
    let middle = Host::new(&["{\\an5\\bord0\\fs20}A", "{\\an5\\bord0\\fs20}A"]);
    let first = read_line_host(&middle, &middle.line_record(0)).unwrap();
    let second = read_line_host(&middle, &middle.line_record(1)).unwrap();
    assert!(
        (f64::from(second.transform.pos.y) - (f64::from(first.transform.pos.y) + 20.0)).abs()
            < 0.05
    );
}

// parity: PerspectiveTags.AStyleOfTooManyBytesIsNotRead
#[test]
fn perspective_tags_a_style_of_too_many_bytes_is_not_read() {
    let big = format!(
        "Style: Big,{},40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,10,10,1\n",
        "F".repeat(70 * 1024)
    );
    let host = Host::from_strings(
        &apart(&["{\\pos(320,200)}A", "{\\pos(320,200)\\rBig}A"]),
        "",
        &big,
        true,
    );
    assert!(read_line_host(&host, &host.line_record(0)).is_some());
    assert!(read_line_host(&host, &host.line_record(1)).is_none());
    let on = Host::with_extra(
        &["Dialogue: 0,0:00:01.00,0:00:03.00,Big,,0,0,0,,{\\pos(320,200)}A"],
        "",
        &big,
        true,
    );
    assert!(read_line_host(&on, &on.line_record(0)).is_none());
}

// parity: PerspectiveTags.EveryLineShownWithItIsCounted
#[test]
fn perspective_tags_every_line_shown_with_it_is_counted() {
    let read = |banners: usize| {
        let mut texts =
            vec!["Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,Banner;10,"; banners];
        texts.push("Second");
        let host = Host::new(&texts);
        read_line_host(&host, &host.line_record(texts.len() - 1)).is_some()
    };
    assert!(read(4000));
    let started = Instant::now();
    assert!(!read(5000));
    assert!(started.elapsed().as_millis() < 2000);
}

// parity: PerspectiveTags.AWrittenPositionStaysAheadOfAMove
#[test]
fn perspective_tags_a_written_position_stays_ahead_of_a_move() {
    let t = Transform {
        pos: PointF::new(10.0, 20.0),
        org: PointF::new(10.0, 20.0),
        ..Transform::default()
    };
    for text in [
        "{\\pos(1,2)\\move(1,2,3,4)}a",
        "{\\pos(1,2)}{\\move(1,2,3,4)}a",
    ] {
        let out = write_transform(text, &t, &StyleValues::default(), None, false);
        assert!(!out.contains("\\move"));
        let host = Host::new(&[&out]);
        let read = read_tags_host(&host, &host.line_record(0));
        assert!(!read.has_move);
        assert_eq!(read.transform.pos.x, 10.0);
    }
}

// parity: PerspectiveTags.AFontOnlyTheRendererSeesIsNotMeasured
#[test]
fn perspective_tags_a_font_only_the_renderer_sees_is_not_measured() {
    let mut host = Host::new(&[
        "{\\pos(320,200)}Text",
        "{\\pos(320,200)\\fnOther}Text",
        "{\\pos(320,200)\\fn@Other}Text",
    ]);
    host.leased.insert("arial".to_owned());
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_some());
    assert!(read_line_host(&host, &host.line_record(2)).is_none());
}

// parity: PerspectiveTags.AStyleIsFoundAsLibassFindsIt
#[test]
fn perspective_tags_a_style_is_found_as_libass_finds_it() {
    let style_line = |name: &str, scale: i32| {
        format!(
            "Style: {name},Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,{scale},100,0,0,1,2,1,2,10,10,10,1\n"
        )
    };
    let at = "Dialogue: 0,0:00:01.00,0:00:03.00,";
    let styles = format!(
        "{}{}{}",
        style_line("Twice", 50),
        style_line("Twice", 70),
        style_line("Default", 90)
    );
    let read = |style_name: &str| {
        let line = format!("{at}{style_name},,0,0,0,,{{\\pos(320,200)}}T");
        let h = Host::with_extra(&[&line], "", &styles, true);
        (
            read_tags_host(&h, &h.line_record(0)).transform.fscx,
            read_line_host(&h, &h.line_record(0)).is_some(),
        )
    };
    assert_eq!(read("Twice").0, 70.0);
    assert_eq!(read("*Twice").0, 70.0);
    assert_eq!(read("dEfAuLt").0, 90.0);
    assert_eq!(read("Missing").0, 90.0);
    assert!(read("Missing").1);
    let no_default = style_line("Twice", 50);
    let bare = Host::from_strings(
        &apart(&[
            "{\\pos(320,200)}T",
            "{\\pos(320,200)\\rTwice\\rDefault}T",
            "{\\pos(320,200)\\b1}T",
            "{\\pos(320,200)\\p1}m 0 0 l 10 0 10 10",
        ]),
        "",
        &no_default,
        false,
    );
    assert!(read_line_host(&bare, &bare.line_record(0)).is_none());
    assert!(read_line_host(&bare, &bare.line_record(1)).is_none());
    assert!(read_line_host(&bare, &bare.line_record(2)).is_some());
    assert_eq!(bare.measure.snapshot().2, "Arial");
    let drawing = read_line_host(&bare, &bare.line_record(3)).unwrap();
    assert_eq!(drawing.transform.bord.x, 2.0);
    assert_eq!(drawing.transform.shad.y, 3.0);
}

// parity: PerspectiveTags.AnOutlineChangedAfterTheTextIsNotTaken
#[test]
fn perspective_tags_an_outline_changed_after_the_text_is_not_taken() {
    let host = Host::from_strings(
        &apart(&[
            "{\\pos(320,200)\\bord2}A{\\bord10}B",
            "{\\pos(320,200)\\bord2}A{\\yshad3}B",
            "{\\pos(320,200)\\bord2}A{\\c&HFF&}B",
        ]),
        "",
        "",
        true,
    );
    assert!(read_line_host(&host, &host.line_record(0)).is_none());
    assert!(read_line_host(&host, &host.line_record(1)).is_none());
    assert!(read_line_host(&host, &host.line_record(2)).is_some());
}

struct Fixture {
    host: Host,
    tool: PerspectiveTool,
}

impl Fixture {
    fn new(texts: &[&str]) -> Self {
        let mut f = Self {
            host: Host::new(texts),
            tool: PerspectiveTool::new(),
        };
        f.tool.selected(&mut f.host);
        f.tool.reset(&mut f.host);
        f
    }

    fn default_one() -> Self {
        Self::new(&["{\\pos(320,200)}Perspective"])
    }

    fn dev(&self, script: PointF) -> PointF {
        self.host.v.script_to_view(script)
    }

    fn send(&mut self, kind: PointerKind, script: PointF, shift: bool, ctrl: bool, alt: bool) {
        let d = self.dev(script);
        let p = Pointer {
            kind,
            x: d.x.round() as i32,
            y: d.y.round() as i32,
            button: if kind == PointerKind::Move {
                PointerButton::None
            } else {
                PointerButton::Left
            },
            left_down: matches!(kind, PointerKind::Press | PointerKind::Move),
            shift,
            control: ctrl,
            alt,
            ..Pointer::default()
        };
        self.tool.pointer(&p, &mut self.host);
    }

    fn drag(&mut self, from: PointF, to: PointF, shift: bool, ctrl: bool, alt: bool) {
        self.send(PointerKind::Press, from, false, false, false);
        self.send(
            PointerKind::Move,
            PointF::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0),
            shift,
            ctrl,
            alt,
        );
        self.send(PointerKind::Move, to, shift, ctrl, alt);
        self.send(PointerKind::Release, to, false, false, false);
        self.tool.reset(&mut self.host);
    }

    fn steps(&self) -> usize {
        self.host.s.as_ref().unwrap().history_steps().len()
    }
}

fn plane_extra(host: &Host, i: usize) -> Vec<u8> {
    for e in &host.line_record(i).extra {
        if e.key == PLANE_KEY {
            return e.value.clone();
        }
    }
    Vec::new()
}

fn load_saved_plane(f: &mut Fixture) {
    f.host.script.push_str(
        "\n[Aegisub Extradata]\nData: 1,_aegi_perspective_ambient_plane,e0;100#7C640;100#7C640;300#7C0;300\n",
    );
    f.host.reopen();
    f.tool.reset(&mut f.host);
}

const SAVED_PLANE: Quad = [
    PointF::new(0.0, 100.0),
    PointF::new(640.0, 100.0),
    PointF::new(640.0, 300.0),
    PointF::new(0.0, 300.0),
];

fn fixture_file(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/aegisub-extradata")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

// parity: PerspectiveTool.DrawsTheTextBoxAsTheInnerQuad
#[test]
fn perspective_tool_draws_the_text_box_as_the_inner_quad() {
    let f = Fixture::default_one();
    assert!(f.tool.has_quad());
    expect_quad_near(
        &f.tool.inner(),
        &[
            PointF::new(210.0, 160.0),
            PointF::new(430.0, 160.0),
            PointF::new(430.0, 200.0),
            PointF::new(210.0, 200.0),
        ],
        1e-3,
    );
    let o = f.tool.overlay(&f.host);
    assert!(!o.lines.is_empty());
    assert!(!o.polygons.is_empty());
}

// parity: PerspectiveTool.ACornerDragIsOneStepAndTheQuadFollows
#[test]
fn perspective_tool_a_corner_drag_is_one_step_and_the_quad_follows() {
    let mut f = Fixture::default_one();
    let before = f.steps();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), before + 1);
    assert_eq!(
        String::from_utf8_lossy(
            &f.host
                .s
                .as_ref()
                .unwrap()
                .history_steps()
                .last()
                .unwrap()
                .name
        ),
        "Visual perspective tool"
    );
    let text = f.host.text(0);
    assert!(text.contains("\\org("), "{text}");
    assert!(text.contains("\\frx"), "{text}");
    assert!(text.contains("\\fry"), "{text}");
    assert!(dist(f.tool.inner()[2], PointF::new(450.0, 230.0)) < 0.05);
    assert!(dist(f.tool.inner()[0], PointF::new(210.0, 160.0)) < 0.05);
    assert!(dist(f.tool.inner()[1], PointF::new(430.0, 160.0)) < 0.05);
}

// parity: PerspectiveTool.AClickRecordsNothing
#[test]
fn perspective_tool_a_click_records_nothing() {
    let mut f = Fixture::default_one();
    let before = f.steps();
    let text = f.host.text(0);
    f.send(
        PointerKind::Press,
        PointF::new(430.0, 200.0),
        false,
        false,
        false,
    );
    f.send(
        PointerKind::Release,
        PointF::new(430.0, 200.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), before);
    assert_eq!(f.host.text(0), text);
    assert!(f.host.gesture().is_none());
}

// parity: PerspectiveTool.EscDropsTheDrag
#[test]
fn perspective_tool_esc_drops_the_drag() {
    let mut f = Fixture::default_one();
    let text = f.host.text(0);
    f.send(
        PointerKind::Press,
        PointF::new(430.0, 200.0),
        false,
        false,
        false,
    );
    f.send(
        PointerKind::Move,
        PointF::new(460.0, 240.0),
        false,
        false,
        false,
    );
    assert!(f.host.gesture().is_some());
    assert!(f.host.gesture().unwrap().changes_any_line());
    f.host.cancel_gesture();
    f.tool.reset(&mut f.host);
    assert_eq!(f.host.text(0), text);
    assert!(dist(f.tool.inner()[2], PointF::new(430.0, 200.0)) < 1e-3);
}

// parity: PerspectiveTool.ShiftLocksTheCornerToAnEdge
#[test]
fn perspective_tool_shift_locks_the_corner_to_an_edge() {
    let mut f = Fixture::default_one();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(470.0, 207.0),
        true,
        false,
        false,
    );
    assert!((f64::from(f.tool.inner()[2].y) - 200.0).abs() < 0.05);
    assert!((f64::from(f.tool.inner()[2].x) - 470.0).abs() < 0.05);
}

// parity: PerspectiveTool.CtrlSnapsToAnotherHandle
#[test]
fn perspective_tool_ctrl_snaps_to_another_handle() {
    let mut f = Fixture::default_one();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(437.0, 226.0),
        false,
        true,
        false,
    );
    assert!((f64::from(f.tool.inner()[2].x) - 430.0).abs() < 0.05);
    assert!((f64::from(f.tool.inner()[2].y) - 226.0).abs() < 0.05);
}

// parity: PerspectiveTool.AltScalesFromTheCentre
#[test]
fn perspective_tool_alt_scales_from_the_centre() {
    let mut f = Fixture::default_one();
    let middle = centre(&f.tool.inner());
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 210.0),
        false,
        false,
        true,
    );
    assert!(dist(centre(&f.tool.inner()), middle) < 0.05);
    assert!(dist(f.tool.inner()[0], PointF::new(190.0, 150.0)) < 0.05);
}

// parity: PerspectiveTool.ADragInsideMovesTheQuad
#[test]
fn perspective_tool_a_drag_inside_moves_the_quad() {
    let mut f = Fixture::default_one();
    f.drag(
        PointF::new(320.0, 180.0),
        PointF::new(340.0, 170.0),
        false,
        false,
        false,
    );
    expect_quad_near(
        &f.tool.inner(),
        &[
            PointF::new(230.0, 150.0),
            PointF::new(450.0, 150.0),
            PointF::new(450.0, 190.0),
            PointF::new(230.0, 190.0),
        ],
        0.05,
    );
    assert!(f.host.text(0).contains("\\pos(340,190)"));
}

// parity: PerspectiveTool.ADoubleClickPutsTheNearestCornerThere
#[test]
fn perspective_tool_a_double_click_puts_the_nearest_corner_there() {
    let mut f = Fixture::default_one();
    let before = f.steps();
    let pt = PointF::new(500.0, 260.0);
    f.send(PointerKind::Press, pt, false, false, false);
    f.send(PointerKind::Release, pt, false, false, false);
    f.send(PointerKind::Press, pt, false, false, false);
    f.send(PointerKind::DoubleClick, pt, false, false, false);
    f.send(PointerKind::Release, pt, false, false, false);
    f.tool.reset(&mut f.host);
    assert_eq!(f.steps(), before + 1);
    assert!(dist(f.tool.inner()[2], pt) < 0.05);
}

// parity: PerspectiveTool.AFoldedQuadIsNotTaken
#[test]
fn perspective_tool_a_folded_quad_is_not_taken() {
    let mut f = Fixture::default_one();
    f.send(
        PointerKind::Press,
        PointF::new(430.0, 200.0),
        false,
        false,
        false,
    );
    f.send(
        PointerKind::Move,
        PointF::new(440.0, 210.0),
        false,
        false,
        false,
    );
    let last = f.tool.inner();
    f.send(
        PointerKind::Move,
        PointF::new(150.0, 120.0),
        false,
        false,
        false,
    );
    expect_quad_near(&f.tool.inner(), &last, 1e-3);
    f.send(
        PointerKind::Release,
        PointF::new(150.0, 120.0),
        false,
        false,
        false,
    );
    f.tool.reset(&mut f.host);
    assert!(dist(f.tool.inner()[2], PointF::new(440.0, 210.0)) < 0.05);
}

// parity: PerspectiveTool.EveryPickedLineGetsTheTags
#[test]
fn perspective_tool_every_picked_line_gets_the_tags() {
    let mut f = Fixture::new(&[
        "{\\pos(320,200)}Perspective",
        "{\\pos(320,200)\\bord4}Backing",
        "{\\move(0,0,100,0)\\org(5,5)}Moving",
    ]);
    f.host.targets = vec![f.host.line_id(0), f.host.line_id(1), f.host.line_id(2)];
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    let tag_of = |text: &str, tag: &str| -> String {
        let needle = format!("\\{tag}");
        let Some(at) = text.find(&needle) else {
            return String::new();
        };
        let end = text[at + 1..]
            .find(['\\', '}'])
            .map_or(text.len(), |r| at + 1 + r);
        text[at..end].to_owned()
    };
    let a = f.host.text(0);
    let b = f.host.text(1);
    let c = f.host.text(2);
    for tag in ["org", "frx", "fry", "frz", "fax", "fscx", "fscy"] {
        assert_eq!(tag_of(&a, tag), tag_of(&b, tag), "{tag}");
        assert_eq!(tag_of(&a, tag), tag_of(&c, tag), "{tag}");
    }
    assert_eq!(tag_of(&a, "pos"), tag_of(&b, "pos"));
    assert_ne!(tag_of(&a, "xbord"), tag_of(&b, "xbord"));
    assert!(!c.contains("\\pos"));
    assert!(c.contains("\\move("));
    assert_eq!(
        String::from_utf8_lossy(
            &f.host
                .s
                .as_ref()
                .unwrap()
                .history_steps()
                .last()
                .unwrap()
                .name
        ),
        "Visual perspective tool"
    );
}

// parity: PerspectiveTool.ThePlaneHoldsThePerspective
#[test]
fn perspective_tool_the_plane_holds_the_perspective() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    let outer = f.tool.outer();
    assert!(dist(outer[0], PointF::new(100.0, 140.0)) < 0.05);
    assert!(dist(outer[2], PointF::new(540.0, 220.0)) < 0.05);
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 210.0),
        false,
        false,
        false,
    );
    expect_quad_near(&f.tool.outer(), &outer, 0.1);
    assert!(f.tool.transform().frx.abs() < 0.01);
    assert!(f.tool.transform().fry.abs() < 0.01);
    f.drag(
        PointF::new(540.0, 220.0),
        PointF::new(520.0, 250.0),
        false,
        false,
        false,
    );
    assert!(f.tool.transform().frx.abs() + f.tool.transform().fry.abs() > 1.0);
    assert!(dist(f.tool.outer()[2], PointF::new(520.0, 250.0)) < 0.1);
}

// parity: PerspectiveTool.LockedTheOuterQuadIsResizedInstead
#[test]
fn perspective_tool_locked_the_outer_quad_is_resized_instead() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    assert!(f.tool.set_option("lockOuter", 1, &mut f.host));
    let inner = f.tool.inner();
    f.drag(
        PointF::new(540.0, 220.0),
        PointF::new(580.0, 240.0),
        false,
        false,
        false,
    );
    expect_quad_near(&f.tool.inner(), &inner, 0.1);
    assert!(dist(f.tool.outer()[2], PointF::new(580.0, 240.0)) < 0.1);
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(440.0, 220.0),
        false,
        false,
        false,
    );
    assert!(f.tool.transform().frx.abs() + f.tool.transform().fry.abs() > 1.0);
}

// parity: PerspectiveTool.ThePlaneIsKeptPerLine
#[test]
fn perspective_tool_the_plane_is_kept_per_line() {
    let mut f = Fixture::new(&["{\\pos(320,200)}Perspective", "{\\pos(320,100)}Other"]);
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 210.0),
        false,
        false,
        false,
    );
    let outer = f.tool.outer();
    f.host.select_row(1);
    f.tool.reset(&mut f.host);
    f.host.select_row(0);
    f.tool.reset(&mut f.host);
    assert!(f.tool.plane_shown());
    expect_quad_near(&f.tool.outer(), &outer, 0.1);
    assert!(dist(f.tool.outer()[2], PointF::new(540.0, 220.0)) < 0.1);
}

// parity: PerspectiveTool.AHiddenPlaneStaysWhereItWas
#[test]
fn perspective_tool_a_hidden_plane_stays_where_it_was() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    let outer = f.tool.outer();
    assert!(f.tool.set_option("plane", 0, &mut f.host));
    f.drag(
        PointF::new(320.0, 180.0),
        PointF::new(340.0, 170.0),
        false,
        false,
        false,
    );
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    expect_quad_near(&f.tool.outer(), &outer, 0.05);
    assert!(dist(f.tool.inner()[0], PointF::new(230.0, 150.0)) < 0.05);
}

// parity: PerspectiveTool.ALockedResizeIsKept
#[test]
fn perspective_tool_a_locked_resize_is_kept() {
    let mut f = Fixture::new(&["{\\pos(320,200)}Perspective", "{\\pos(320,100)}Other"]);
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(440.0, 205.0),
        false,
        false,
        false,
    );
    assert!(f.tool.set_option("lockOuter", 1, &mut f.host));
    let corner = f.tool.outer()[2];
    let before = f.steps();
    f.drag(
        corner,
        PointF::new(corner.x + 30.0, corner.y + 20.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), before + 1);
    let resized = f.tool.outer();
    assert!(dist(resized[2], PointF::new(corner.x + 30.0, corner.y + 20.0)) < 0.1);
    f.host.select_row(1);
    f.tool.reset(&mut f.host);
    f.host.select_row(0);
    f.tool.reset(&mut f.host);
    expect_quad_near(&f.tool.outer(), &resized, 0.1);
}

// parity: PerspectiveTool.ThePlaneIsSavedInTheLinesExtradataWithTheTags
#[test]
fn perspective_tool_the_plane_is_saved_in_the_lines_extradata_with_the_tags() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    assert!(plane_extra(&f.host, 0).is_empty());
    let before = f.steps();
    f.drag(
        PointF::new(540.0, 220.0),
        PointF::new(520.0, 250.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), before + 1);
    let value = plane_extra(&f.host, 0);
    let saved = parse_plane(&value).unwrap();
    expect_quad_near(&saved, &f.tool.outer(), 0.05);
    assert!(f.host.s.as_mut().unwrap().undo());
    f.tool.reset(&mut f.host);
    assert!(plane_extra(&f.host, 0).is_empty());
}

// parity: PerspectiveTool.ThePlaneComesBackFromTheFile
#[test]
fn perspective_tool_the_plane_comes_back_from_the_file() {
    let mut f = Fixture::new(&["{=1}{\\pos(320,200)}Perspective"]);
    load_saved_plane(&mut f);
    assert_eq!(plane_extra(&f.host, 0), b"0;100|640;100|640;300|0;300");
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    expect_quad_near(&f.tool.outer(), &SAVED_PLANE, 0.05);
}

// parity: PerspectiveTool.UndoBringsTheSavedPlaneBack
#[test]
fn perspective_tool_undo_brings_the_saved_plane_back() {
    let mut f = Fixture::new(&["{=1}{\\pos(320,200)}Perspective"]);
    load_saved_plane(&mut f);
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    f.drag(
        PointF::new(640.0, 300.0),
        PointF::new(600.0, 320.0),
        false,
        false,
        false,
    );
    assert!(dist(f.tool.outer()[2], PointF::new(640.0, 300.0)) > 1.0);
    assert_ne!(plane_extra(&f.host, 0), b"0;100|640;100|640;300|0;300");
    assert!(f.host.s.as_mut().unwrap().undo());
    f.tool.reset(&mut f.host);
    assert_eq!(plane_extra(&f.host, 0), b"0;100|640;100|640;300|0;300");
    expect_quad_near(&f.tool.outer(), &SAVED_PLANE, 0.05);
}

// parity: PerspectiveTool.ASavedPlaneIsReadAgainFromTheSavedFile
#[test]
fn perspective_tool_a_saved_plane_is_read_again_from_the_saved_file() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    f.drag(
        PointF::new(540.0, 220.0),
        PointF::new(520.0, 250.0),
        false,
        false,
        false,
    );
    let plane = f.tool.outer();
    let bytes = encode_ass(
        f.host.s.as_ref().unwrap().document().parts(),
        SaveOptions::default(),
    );
    let saved = String::from_utf8(bytes).unwrap();
    assert!(
        saved.contains(",_aegi_perspective_ambient_plane,e"),
        "{saved}"
    );
    f.host.script = saved;
    f.host.reopen();
    f.tool.reset(&mut f.host);
    assert!(f.tool.plane_shown());
    expect_quad_near(&f.tool.outer(), &plane, 0.05);
}

// parity: PerspectiveTool.AegisubsPlanesAreShown
#[test]
fn perspective_tool_aegisubs_planes_are_shown() {
    let mut f = Fixture::default_one();
    f.host.v.set_script(1920, 1080);
    f.host.v.refresh_tool_transform();
    f.host.script = fixture_file("perspective.aegisub.ass");
    assert!(!f.host.script.is_empty());
    f.host.reopen();
    f.host.time = 3500;
    f.host.select_row(2);
    f.tool.reset(&mut f.host);
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    expect_quad_near(
        &f.tool.outer(),
        &[
            PointF::new(50.0, 50.0),
            PointF::new(400.0, 50.0),
            PointF::new(400.0, 300.0),
            PointF::new(50.0, 300.0),
        ],
        0.05,
    );
}

// parity: PerspectiveTool.HikarisSaveOfAPlaneIsTheGoldenFile
#[test]
fn perspective_tool_hikaris_save_of_a_plane_is_the_golden_file() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    assert!(f.tool.set_option("lockOuter", 1, &mut f.host));
    let o0 = f.tool.outer()[0];
    f.drag(o0, PointF::new(80.0, 120.0), false, false, false);
    let o2 = f.tool.outer()[2];
    f.drag(o2, PointF::new(560.0, 250.0), false, false, false);
    let bytes = encode_ass(
        f.host.s.as_ref().unwrap().document().parts(),
        SaveOptions::default(),
    );
    let saved = String::from_utf8(bytes).unwrap();
    assert_eq!(saved, fixture_file("perspective-hikari.ass"));
}

// parity: PerspectiveTool.AegisubKeepsHikarisPlane
#[test]
fn perspective_tool_aegisub_keeps_hikaris_plane() {
    let mut f = Fixture::default_one();
    f.host.script = fixture_file("perspective-hikari.aegisub.ass");
    assert!(!f.host.script.is_empty());
    f.host.reopen();
    f.tool.reset(&mut f.host);
    assert_eq!(
        plane_extra(&f.host, 0),
        b"80.00;120.00|560.00;120.00|560.00;250.00|80.00;250.00"
    );
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    expect_quad_near(
        &f.tool.outer(),
        &[
            PointF::new(80.0, 120.0),
            PointF::new(560.0, 120.0),
            PointF::new(560.0, 250.0),
            PointF::new(80.0, 250.0),
        ],
        0.01,
    );
}

// parity: PerspectiveTool.HidingThePlaneKeepsItsValue
#[test]
fn perspective_tool_hiding_the_plane_keeps_its_value() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    f.drag(
        PointF::new(540.0, 220.0),
        PointF::new(520.0, 250.0),
        false,
        false,
        false,
    );
    let value = plane_extra(&f.host, 0);
    assert!(!value.is_empty());
    assert!(f.tool.set_option("plane", 0, &mut f.host));
    let before = f.steps();
    let c = centre(&f.tool.inner());
    f.drag(c, PointF::new(c.x + 20.0, c.y - 10.0), false, false, false);
    assert_eq!(f.steps(), before + 1);
    assert_eq!(plane_extra(&f.host, 0), value);
}

// parity: PerspectiveTool.ThePlanesAreTheSessions
#[test]
fn perspective_tool_the_planes_are_the_sessions() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    f.drag(
        PointF::new(540.0, 220.0),
        PointF::new(520.0, 250.0),
        false,
        false,
        false,
    );
    assert!(dist(f.tool.outer()[2], PointF::new(540.0, 220.0)) > 1.0);
    f.host.reopen();
    f.tool.reset(&mut f.host);
    assert!(dist(f.tool.outer()[0], PointF::new(100.0, 140.0)) < 0.05);
    assert!(dist(f.tool.outer()[2], PointF::new(540.0, 220.0)) < 0.05);
}

// parity: PerspectiveTool.AnUnpositionedLineIsWhereItIsStacked
#[test]
fn perspective_tool_an_unpositioned_line_is_where_it_is_stacked() {
    let mut f = Fixture::new(&["First", "Second"]);
    let first = f.tool.inner()[2].y;
    f.host.select_row(1);
    f.tool.reset(&mut f.host);
    assert!(f.tool.inner()[2].y < first - 1.0);
}

// parity: PerspectiveTool.AnOriginKeepsALineOutOfTheStack
#[test]
fn perspective_tool_an_origin_keeps_a_line_out_of_the_stack() {
    let mut f = Fixture::new(&["{\\org(1,1)}First", "Second"]);
    let nominal = f.tool.inner()[2].y;
    f.host.select_row(1);
    f.tool.reset(&mut f.host);
    assert!((f64::from(f.tool.inner()[2].y) - f64::from(nominal)).abs() < 0.05);
}

// parity: PerspectiveTool.AValueEditDropsTheShearItDoesNotWrite
#[test]
fn perspective_tool_a_value_edit_drops_the_shear_it_does_not_write() {
    let mut f = Fixture::new(&["{\\pos(320,200)\\fay0.1}Perspective"]);
    assert!(f.tool.set_value("frx", "5", &mut f.host, ValueEdit::Sample));
    let shown = f.tool.inner();
    assert!(f.tool.set_value("frx", "5", &mut f.host, ValueEdit::Commit));
    f.tool.reset(&mut f.host);
    assert!(!f.host.text(0).contains("\\fay"));
    expect_quad_near(&f.tool.inner(), &shown, 0.05);
}

// parity: PerspectiveTool.AShownPlaneStaysAsTheQuadMoves
#[test]
fn perspective_tool_a_shown_plane_stays_as_the_quad_moves() {
    let mut f = Fixture::new(&["{\\move(100,100,300,200,0,1000)}Moving"]);
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    let plane = f.tool.outer();
    let was = centre(&f.tool.inner());
    f.host.time = 2000;
    let _ = f.tool.overlay(&f.host);
    assert!(dist(centre(&f.tool.inner()), was) > 50.0);
    expect_quad_near(&f.tool.outer(), &plane, 0.05);
}

// parity: PerspectiveTool.AnEditOfTheLineKeepsThePlane
#[test]
fn perspective_tool_an_edit_of_the_line_keeps_the_plane() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    let plane = f.tool.outer();
    let targets = f.host.targets.clone();
    assert!(f.host.begin_gesture(targets, "Edit".to_owned()).is_ok());
    let id = f.host.line_id(0);
    f.host
        .gesture_mut()
        .unwrap()
        .stage(id, b"{\\pos(320,200)}Perspective!!".to_vec(), false);
    assert!(f.host.commit_gesture().is_ok());
    f.tool.reset(&mut f.host);
    assert!(f.tool.inner()[2].x > 431.0);
    expect_quad_near(&f.tool.outer(), &plane, 0.05);
}

// parity: PerspectiveTool.KeepLetsTheOriginBeDragged
#[test]
fn perspective_tool_keep_lets_the_origin_be_dragged() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("orgMode", 2, &mut f.host));
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    let quad = f.tool.inner();
    let org = f.tool.transform().org;
    f.drag(
        org,
        PointF::new(org.x + 30.0, org.y - 20.0),
        false,
        false,
        false,
    );
    assert!((f64::from(f.tool.transform().org.x) - (f64::from(org.x) + 30.0)).abs() < 0.05);
    assert!((f64::from(f.tool.transform().org.y) - (f64::from(org.y) - 20.0)).abs() < 0.05);
    expect_quad_near(&f.tool.inner(), &quad, 0.1);
}

// parity: PerspectiveTool.AnEditedOriginIsWrittenOnAMovingLine
#[test]
fn perspective_tool_an_edited_origin_is_written_on_a_moving_line() {
    let mut f = Fixture::new(&["{\\move(100,100,300,200)}Text"]);
    assert!(f.tool.set_option("orgMode", 2, &mut f.host));
    assert!(
        f.tool
            .set_value("orgx", "50", &mut f.host, ValueEdit::Commit)
    );
    f.tool.reset(&mut f.host);
    assert!(f.host.text(0).contains("\\org(50,"));
    assert!((f64::from(f.tool.transform().org.x) - 50.0).abs() < 0.05);
}

// parity: PerspectiveTool.TheValuesAreTheTags
#[test]
fn perspective_tool_the_values_are_the_tags() {
    let mut f = Fixture::default_one();
    let values = f.tool.values(&f.host);
    assert_eq!(values.len(), 6);
    assert_eq!(values[0].name, "orgx");
    assert!(!values[0].editable);
    assert_eq!(values[2].group, "Rotation");
    assert_eq!(values[5].label, "Shear");
    let before = f.steps();
    assert!(
        f.tool
            .set_value("fry", "30", &mut f.host, ValueEdit::Commit)
    );
    f.tool.reset(&mut f.host);
    assert_eq!(f.steps(), before + 1);
    assert!(f.host.text(0).contains("\\fry30"));
    assert!((f.tool.transform().fry - 30.0).abs() < 1e-6);
    assert!(
        !f.tool
            .set_value("orgx", "10", &mut f.host, ValueEdit::Commit)
    );
    assert!(f.tool.set_value("frx", "5", &mut f.host, ValueEdit::Sample));
    assert!(f.tool.set_value("frx", "8", &mut f.host, ValueEdit::Sample));
    assert!(
        f.tool
            .set_value("frx", "10", &mut f.host, ValueEdit::Commit)
    );
    f.tool.reset(&mut f.host);
    assert_eq!(f.steps(), before + 2);
    assert!(f.host.text(0).contains("\\frx10"));
}

// parity: PerspectiveTool.ARefusedValueLeavesNoGesture
#[test]
fn perspective_tool_a_refused_value_leaves_no_gesture() {
    let mut f = Fixture::default_one();
    let text = f.host.text(0);
    assert!(
        !f.tool
            .set_value("fry", "90", &mut f.host, ValueEdit::Commit)
    );
    assert!(f.host.gesture().is_none());
    assert!(
        !f.tool
            .set_value("fry", "90", &mut f.host, ValueEdit::Sample)
    );
    assert!(f.host.gesture().is_none());
    assert_eq!(f.host.text(0), text);
    assert!(
        f.tool
            .set_value("fry", "30", &mut f.host, ValueEdit::Commit)
    );
    assert!(f.tool.set_value("frx", "5", &mut f.host, ValueEdit::Sample));
    assert!(
        !f.tool
            .set_value("frx", "90", &mut f.host, ValueEdit::Sample)
    );
    assert!(f.host.gesture().is_some());
}

// parity: PerspectiveTool.AMovingQuadFollowsTheVideo
#[test]
fn perspective_tool_a_moving_quad_follows_the_video() {
    let mut f = Fixture::new(&["{\\move(100,100,300,200,0,1000)}Moving"]);
    assert!(dist(centre(&f.tool.inner()), PointF::new(200.0, 130.0)) < 0.05);
    f.host.time = 2000;
    let _ = f.tool.overlay(&f.host);
    assert!(dist(centre(&f.tool.inner()), PointF::new(300.0, 180.0)) < 0.05);
    f.drag(
        PointF::new(300.0, 180.0),
        PointF::new(310.0, 180.0),
        false,
        false,
        false,
    );
    assert!(f.host.text(0).contains("\\move(110,100,310,200,0,1000)"));
}

// parity: PerspectiveTool.TheArrowsNudgeTheLastCorner
#[test]
fn perspective_tool_the_arrows_nudge_the_last_corner() {
    let mut f = Fixture::default_one();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(440.0, 205.0),
        false,
        false,
        false,
    );
    assert_eq!(f.tool.selected_corner(), 2);
    let before = f.steps();
    let right = Key {
        key: keys::RIGHT,
        ..Key::default()
    };
    assert!(f.tool.takes_key(&right));
    assert!(f.tool.key(&right, &mut f.host));
    assert!(f.tool.key(
        &Key {
            key: keys::RIGHT,
            release: false,
            auto_repeat: true,
            ..Key::default()
        },
        &mut f.host
    ));
    let shift_down = Key {
        key: keys::DOWN,
        shift: true,
        ..Key::default()
    };
    assert!(f.tool.key(&shift_down, &mut f.host));
    assert!(f.tool.key(
        &Key {
            key: keys::RIGHT,
            release: true,
            ..Key::default()
        },
        &mut f.host
    ));
    f.tool.reset(&mut f.host);
    assert_eq!(f.steps(), before + 1);
    assert!((f64::from(f.tool.inner()[2].x) - 442.0).abs() < 0.05);
    assert!((f64::from(f.tool.inner()[2].y) - 205.1).abs() < 0.05);
    let ctrl = Key {
        key: keys::RIGHT,
        control: true,
        ..Key::default()
    };
    assert!(!f.tool.takes_key(&ctrl));
}

// parity: PerspectiveTool.TheOptions
#[test]
fn perspective_tool_the_options() {
    let mut f = Fixture::default_one();
    let options = f.tool.options(&f.host);
    assert_eq!(options.len(), 4);
    assert_eq!(options[0].icon_role, "perspective-plane");
    assert_eq!(options[1].icon_role, "perspective-lock-outer");
    assert!(!options[1].enabled);
    assert_eq!(options[2].icon_role, "perspective-grid");
    assert_eq!(options[3].kind, ToolOptionKind::Choice);
    assert_eq!(options[3].group, "Origin");
    assert_eq!(options[3].choices.len(), 3);
    assert!(!f.tool.set_option("lockOuter", 1, &mut f.host));
    assert!(f.tool.set_option("grid", 1, &mut f.host));
    assert!(f.tool.grid_shown());
    assert!(f.tool.set_option("orgMode", 1, &mut f.host));
    assert_eq!(f.tool.org_mode(), OrgMode::NoFax);
    f.tool.selected(&mut f.host);
    assert!(f.tool.grid_shown());
    assert_eq!(f.tool.org_mode(), OrgMode::NoFax);
}

// parity: PerspectiveTool.TheStackTakesTheOtherLinesScaleAndOutline
#[test]
fn perspective_tool_the_stack_takes_the_other_lines_scale_and_outline() {
    let second = |first: &str| {
        let mut f = Fixture::new(&[first, "Second"]);
        f.host.select_row(1);
        f.tool.reset(&mut f.host);
        f.tool.inner()[2].y
    };
    let plain = second("First");
    assert!((f64::from(plain) - f64::from(second("{\\fscy200}First")) - 40.0).abs() < 0.05);
    assert!((f64::from(plain) - f64::from(second("{\\bord6}First")) - 8.0).abs() < 0.05);
}

// parity: PerspectiveTool.ARefusedNudgeOrMoveChangesNothing
#[test]
fn perspective_tool_a_refused_nudge_or_move_changes_nothing() {
    let mut f = Fixture::new(&[
        "{\\frx20\\an2\\pos(320,200)}Perspective",
        "{\\move(0,0,100,0)}Moving",
    ]);
    f.host.targets = vec![f.host.line_id(0), f.host.line_id(1)];
    assert!(f.tool.has_quad());
    let a = f.host.text(0);
    let b = f.host.text(1);
    let before = f.steps();
    assert!(f.tool.key(
        &Key {
            key: keys::RIGHT,
            ..Key::default()
        },
        &mut f.host
    ));
    assert!(f.tool.key(
        &Key {
            key: keys::RIGHT,
            release: true,
            ..Key::default()
        },
        &mut f.host
    ));
    f.tool.reset(&mut f.host);
    let c = centre(&f.tool.inner());
    f.drag(c, add(c, PointF::new(10.0, 0.0)), false, false, false);
    let c2 = f.tool.inner()[2];
    f.drag(c2, add(c2, PointF::new(10.0, 10.0)), false, false, false);
    assert_eq!(f.steps(), before);
    assert_eq!(f.host.text(0), a);
    assert_eq!(f.host.text(1), b);
}

// parity: PerspectiveTool.AMovingLineIsTurnedAboutItsPosition
#[test]
fn perspective_tool_a_moving_line_is_turned_about_its_position() {
    let mut f = Fixture::new(&["{\\move(100,100,300,200,0,1000)}Moving"]);
    let from = f.tool.inner()[2];
    let to = add(from, PointF::new(10.0, 15.0));
    let before = f.steps();
    f.drag(from, to, false, false, false);
    assert_eq!(f.steps(), before + 1);
    let text = f.host.text(0);
    assert!(!text.contains("\\org"), "{text}");
    assert!(text.contains("\\move("), "{text}");
    assert!(text.contains("\\frx"), "{text}");
    assert!(dist(f.tool.inner()[2], to) < 0.05);
    assert_eq!(f.tool.transform().org.x, f.tool.transform().pos.x);
    assert_eq!(f.tool.transform().org.y, f.tool.transform().pos.y);
}

// parity: PerspectiveTool.ThePlaneIsShownWhereItHolds
#[test]
fn perspective_tool_the_plane_is_shown_where_it_holds() {
    let mut found = false;
    let mut frx = 40;
    while frx <= 85 && !found {
        let line = format!("{{\\an5\\pos(320,180)\\frx{frx}\\p1}}m 0 0 l 600 0 600 300 0 300");
        let mut f = Fixture::new(&[&line]);
        if !f.tool.has_quad()
            || plane_holds(
                &f.tool.inner(),
                PointF::new(0.25, 0.25),
                PointF::new(0.75, 0.75),
            )
        {
            frx += 5;
            continue;
        }
        found = true;
        assert!(f.tool.set_option("plane", 1, &mut f.host));
        let o = f.tool.outer();
        for p in o {
            assert!(p.x.is_finite() && p.y.is_finite());
        }
        assert!(convex(&o));
        let c2 = f.tool.inner()[2];
        f.drag(c2, add(c2, PointF::new(2.0, 2.0)), false, false, false);
        assert!(convex(&f.tool.outer()));
        frx += 5;
    }
    assert!(found);
}

// parity: PerspectiveTool.TheStackIsLibassCollisions
#[test]
fn perspective_tool_the_stack_is_libass_collisions() {
    let second = |first: &str, mine: &str| -> Option<f32> {
        let mut f = Fixture::new(&[first, mine]);
        f.host.select_row(1);
        f.tool.reset(&mut f.host);
        f.tool.has_quad().then(|| f.tool.inner()[2].y)
    };
    let at = "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,";
    let plain = second("First", "Second").unwrap();
    let nominal = second("{\\pos(0,0)}First", "Second").unwrap();
    assert!(plain < nominal - 1.0);
    assert!(
        (f64::from(second("{\\yshad-20}First", "Second").unwrap()) - f64::from(plain)).abs() < 0.05
    );
    assert!(
        (f64::from(second("{\\shad30}First", "Second").unwrap()) - f64::from(plain)).abs() < 0.05
    );
    assert!(
        (f64::from(
            second(
                "Dialogue: 1,0:00:01.00,0:00:03.00,Default,,0,0,0,,First",
                "Second"
            )
            .unwrap()
        ) - f64::from(nominal))
        .abs()
            < 0.05
    );
    assert!(
        (f64::from(second("{\\t(\\c&HFF&)}First", "Second").unwrap()) - f64::from(nominal)).abs()
            < 0.05
    );
    let scroll_ok = format!("{at}Scroll up;0;100;10,First");
    let scroll_bad = format!("{at}Scroll up;10,First");
    assert!((f64::from(second(&scroll_ok, "Second").unwrap()) - f64::from(nominal)).abs() < 0.05);
    assert!((f64::from(second(&scroll_bad, "Second").unwrap()) - f64::from(plain)).abs() < 0.05);
    assert!(
        (f64::from(second("First", "{\\t(\\c&HFF&)}Second").unwrap()) - f64::from(nominal)).abs()
            < 0.05
    );
    assert!((f64::from(second("{\\c&HFF&}", "Second").unwrap()) - f64::from(nominal)).abs() < 0.05);
    assert!(second("A{\\ybord20}B", "Second").is_none());
    assert!(
        (f64::from(second("{\\shad9}A{\\shad20}B", "Second").unwrap())
            - f64::from(second("AB", "Second").unwrap()))
        .abs()
            < 0.05
    );
    assert!((f64::from(second(" \t ", "Second").unwrap()) - f64::from(nominal)).abs() < 0.05);
    assert!((f64::from(second("\\h", "Second").unwrap()) - f64::from(plain)).abs() < 0.05);
    assert!(second("A{\\fs80}B", "Second").is_none());
    let banner = format!("{at}Banner;10,Second");
    assert!(second("First", &banner).is_none());
}

// parity: PerspectiveTool.OnlyObstaclesCountTowardsTheStacksBound
#[test]
fn perspective_tool_only_obstacles_count_towards_the_stacks_bound() {
    let second = |empties: usize| {
        let mut texts = vec!["{\\p1\\bord0}m 0 0 l 0 10"; empties];
        texts.push("First");
        texts.push("Second");
        let mut f = Fixture::new(&texts);
        f.host.select_row(texts.len() - 1);
        f.tool.reset(&mut f.host);
        f.tool.inner()[2].y
    };
    assert!((f64::from(second(300)) - f64::from(second(0))).abs() < 0.05);
}

// parity: PerspectiveTool.ACommentIsNoObstacle
#[test]
fn perspective_tool_a_comment_is_no_obstacle() {
    let second = |first: &str| {
        let mut f = Fixture::new(&[first, "Second"]);
        f.host.select_row(1);
        f.tool.reset(&mut f.host);
        f.tool.inner()[2].y
    };
    assert!(
        (f64::from(second(
            "Comment: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,First"
        )) - f64::from(second("{\\pos(0,0)}First")))
        .abs()
            < 0.05
    );
}

// parity: PerspectiveTool.AQuadTheTimeCannotReadIsDropped
#[test]
fn perspective_tool_a_quad_the_time_cannot_read_is_dropped() {
    let mut f = Fixture::new(&[
        "Dialogue: 0,0:00:02.00,0:00:02.50,Default,,0,0,0,,A{\\fs80}B",
        "Second",
    ]);
    f.host.select_row(1);
    f.tool.reset(&mut f.host);
    assert!(f.tool.has_quad());
    let before = f.tool.inner();
    f.host.time = 2200;
    let _ = f.tool.overlay(&f.host);
    assert!(!f.tool.has_quad());
    let steps = f.steps();
    f.drag(
        before[2],
        add(before[2], PointF::new(10.0, 10.0)),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), steps);
    f.host.time = 2700;
    let _ = f.tool.overlay(&f.host);
    assert!(f.tool.has_quad());
    expect_quad_near(&f.tool.inner(), &before, 0.05);
}

// parity: PerspectiveTool.ADroppedPlaneComesBackWhereItWas
#[test]
fn perspective_tool_a_dropped_plane_comes_back_where_it_was() {
    let mut f = Fixture::new(&[
        "Dialogue: 0,0:00:02.00,0:00:02.50,Default,,0,0,0,,A{\\fs80}B",
        "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,First",
        "Second",
    ]);
    f.host.select_row(2);
    f.tool.reset(&mut f.host);
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    assert!(f.tool.set_option("lockOuter", 1, &mut f.host));
    let corner = f.tool.outer()[0];
    f.drag(
        corner,
        PointF::new(corner.x - 20.0, corner.y - 100.0),
        false,
        false,
        false,
    );
    let plane = f.tool.outer();
    let bottom = f.tool.inner()[2].y;
    f.host.time = 2200;
    let _ = f.tool.overlay(&f.host);
    assert!(!f.tool.has_quad());
    f.host.time = 2700;
    let _ = f.tool.overlay(&f.host);
    assert!(f.tool.has_quad());
    assert!(f.tool.inner()[2].y < bottom - 1.0);
    expect_quad_near(&f.tool.outer(), &plane, 0.1);
}

// parity: PerspectiveTool.AStillLineIsNotReadEveryFrame
#[test]
fn perspective_tool_a_still_line_is_not_read_every_frame() {
    let mut f = Fixture::default_one();
    let calls = f.host.measure.calls();
    for t in [1600, 1700, 1800] {
        f.host.time = t;
        let _ = f.tool.overlay(&f.host);
    }
    assert_eq!(f.host.measure.calls(), calls);
    assert!(
        f.tool
            .set_value("frz", "10", &mut f.host, ValueEdit::Commit)
    );
    f.host.time = 1900;
    let _ = f.tool.overlay(&f.host);
    assert!(f.host.measure.calls() > calls);
    assert!((f.tool.transform().frz - 10.0).abs() < 1e-3);

    let mut g = Fixture::new(&["Unpositioned"]);
    let before = g.host.measure.calls();
    g.host.time = 1600;
    let _ = g.tool.overlay(&g.host);
    assert!(g.host.measure.calls() > before);
}

// parity: PerspectiveTool.AnEditOfTooMuchTextIsRefused
#[test]
fn perspective_tool_an_edit_of_too_much_text_is_refused() {
    let mut big = "{\\pos(320,200)".to_owned();
    while big.len() < 600 * 1024 {
        big.push_str("\\frx0");
    }
    big.push_str("}B");
    let mut f = Fixture::new(&["{\\pos(320,200)}Perspective", &big]);
    f.host.targets = vec![f.host.line_id(0), f.host.line_id(1)];
    let steps = f.steps();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), steps);
    f.host.targets = vec![f.host.line_id(0)];
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), steps + 1);
}

// parity: PerspectiveTool.ALockedResizeWritesNoTagsOnlyThePlane
#[test]
fn perspective_tool_a_locked_resize_writes_no_tags_only_the_plane() {
    let mut f = Fixture::default_one();
    assert!(f.tool.set_option("plane", 1, &mut f.host));
    assert!(f.tool.set_option("lockOuter", 1, &mut f.host));
    let text = f.host.text(0);
    let steps = f.steps();
    let corner = f.tool.outer()[2];
    f.drag(
        corner,
        PointF::new(corner.x + 30.0, corner.y + 20.0),
        false,
        false,
        false,
    );
    assert!(
        dist(
            f.tool.outer()[2],
            PointF::new(corner.x + 30.0, corner.y + 20.0)
        ) < 0.1
    );
    assert_eq!(f.host.text(0), text);
    assert_eq!(f.steps(), steps + 1);
    let saved = parse_plane(&plane_extra(&f.host, 0)).unwrap();
    assert!(dist(saved[2], PointF::new(corner.x + 30.0, corner.y + 20.0)) < 0.01);
}

// parity: PerspectiveTool.ARescaleIsRefusedWhileATargetChangesItsOutlineAfterItsText
#[test]
fn perspective_tool_a_rescale_is_refused_while_a_target_changes_its_outline_after_its_text() {
    let mut f = Fixture::new(&[
        "{\\pos(320,200)}Perspective",
        "{\\pos(320,200)\\bord2}A{\\bord10}B",
    ]);
    f.host.targets = vec![f.host.line_id(0), f.host.line_id(1)];
    let steps = f.steps();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), steps);
    assert_eq!(f.host.text(1), "{\\pos(320,200)\\bord2}A{\\bord10}B");
    assert!(
        f.tool
            .set_value("frz", "10", &mut f.host, ValueEdit::Commit)
    );
    assert_eq!(f.steps(), steps + 1);
}

// parity: PerspectiveTool.ARescaleIsRefusedWhileATargetResetsOrRescalesAfterItsText
#[test]
fn perspective_tool_a_rescale_is_refused_while_a_target_resets_or_rescales_after_its_text() {
    for other in [
        "{\\pos(320,200)}A{\\r}B",
        "{\\pos(320,200)}A{\\fscx50}B",
        "{\\pos(320,200)}A{\\fsc}B",
    ] {
        let mut f = Fixture::new(&["{\\pos(320,200)}Perspective", other]);
        f.host.targets = vec![f.host.line_id(0), f.host.line_id(1)];
        let steps = f.steps();
        f.drag(
            PointF::new(430.0, 200.0),
            PointF::new(450.0, 230.0),
            false,
            false,
            false,
        );
        assert_eq!(f.steps(), steps, "{other}");
        assert_eq!(f.host.text(1), other);
    }
}

// parity: PerspectiveTool.ARescaleIsRefusedWhileATargetAnimatesItsBox
#[test]
fn perspective_tool_a_rescale_is_refused_while_a_target_animates_its_box() {
    let other = "{\\pos(320,200)\\bord2\\t(0,1000,\\bord10)}Other";
    let mut f = Fixture::new(&["{\\pos(320,200)}Perspective", other]);
    f.host.targets = vec![f.host.line_id(0), f.host.line_id(1)];
    let steps = f.steps();
    f.drag(
        PointF::new(430.0, 200.0),
        PointF::new(450.0, 230.0),
        false,
        false,
        false,
    );
    assert_eq!(f.steps(), steps);
    assert_eq!(f.host.text(1), other);
}

// parity: PerspectiveTool.APlaneFarOffTheViewIsDashedOnlyAcrossIt
#[test]
fn perspective_tool_a_plane_far_off_the_view_is_dashed_only_across_it() {
    for line in [
        "{\\q2\\pos(320,200)\\fscx10000000}Perspective",
        "{\\pos(100000000,200)}Perspective",
        "{\\pos(320,200)\\p1}m 0 0 l 100000000 0 100000000 100 0 100",
        "{\\an7\\pos(0,0)\\p1}m 0 0 l 1e20 0 1e20 100 0 100",
    ] {
        let mut f = Fixture::new(&[line]);
        assert!(f.tool.has_quad(), "{line}");
        assert!(f.tool.set_option("plane", 1, &mut f.host), "{line}");
        assert!(f.tool.overlay(&f.host).lines.len() < 2000, "{line}");
    }
}

// parity: PerspectiveTool.IsTheTwelfthFamily
#[test]
fn perspective_tool_is_the_twelfth_family() {
    assert_eq!(
        family_info(Family::Perspective).label_key,
        "visual-tool-perspective"
    );
    assert_eq!(
        family_info(Family::Perspective).history,
        "Visual perspective tool"
    );
    assert_eq!(
        family_info(Family::Perspective).hotkey,
        "VIDEO_TOOL_PERSPECTIVE"
    );
    assert_eq!(
        make_visual_tool(Family::Perspective).unwrap().family(),
        Family::Perspective
    );
    let order = rail_order();
    assert_eq!(order[5], Family::RotationXY);
    assert_eq!(order[6], Family::Perspective);
    assert_eq!(order[7], Family::RectangleClip);
}
