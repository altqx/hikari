use std::collections::{BTreeSet, HashSet};

use hikari_ass::load_ass;
use hikari_document::{CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Line, LineId};
use hikari_visual_tools::perspective::{
    BoxRect, OrgMode, Quad, Transform, centre, convex, from_uv, parse_plane, plane_holds,
    plane_value, quad_to_transform, read_line_host, read_tags_host, screen_z, sub_quad,
    text_to_quad, to_uv, write_transform,
};
use hikari_visual_tools::style::StyleValues;
use hikari_visual_tools::{Gesture, LegacyTimebase, PointF, SourceGeometry, VideoView, VisualHost};

const Z: f64 = 312.5;

fn dist(a: PointF, b: PointF) -> f64 {
    (f64::from(a.x) - f64::from(b.x)).hypot(f64::from(a.y) - f64::from(b.y))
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

    fn line_record(&self, i: usize) -> Line {
        (**self.s.as_ref().unwrap().document().lines().nth(i).unwrap()).clone()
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
