#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_fonts::{CachedTextMeasurePort, reload_subtitle_fonts};
use hikari_grid_core::{
    LegacyTimebase, SplitText, SplitUnit, TextExtents, TextMeasurePort, split_by_text, split_every,
};
use hikari_libass::renderer::LibassRenderer;
use hikari_seams::{TextMeasurePort as SeamTextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{DocumentTime, LineId};
use hikari_video::overlay::{FontLease, RenderSnapshot};

const WIDTH: i32 = 320;
const HEIGHT: i32 = 120;
const TEST_FONT_FAMILY: &str = "ForkTest Sym0020";

static MEASURE_LOCK: Mutex<()> = Mutex::new(());

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn read_fixture(rel: &str) -> Arc<Vec<u8>> {
    let path = repo_root().join(rel);
    Arc::new(fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display())))
}

fn test_font() -> Arc<Vec<u8>> {
    let mut bytes = (*read_fixture("tests/fixtures/libass-fork/forktest-sym0020.ttf")).clone();
    let num_tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &bytes[rec..rec + 4] == b"loca" {
            let off = u32::from_be_bytes([
                bytes[rec + 8],
                bytes[rec + 9],
                bytes[rec + 10],
                bytes[rec + 11],
            ]) as usize;
            let len = u32::from_be_bytes([
                bytes[rec + 12],
                bytes[rec + 13],
                bytes[rec + 14],
                bytes[rec + 15],
            ]) as usize;
            bytes[off + 4] = bytes[off + 2];
            bytes[off + 5] = bytes[off + 3];
            let mut sum = 0u32;
            for chunk in bytes[off..off + len].chunks(4) {
                let mut word = [0u8; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                sum = sum.wrapping_add(u32::from_be_bytes(word));
            }
            bytes[rec + 4..rec + 8].copy_from_slice(&sum.to_be_bytes());
            break;
        }
    }
    Arc::new(bytes)
}

fn fallback_font() -> Arc<[u8]> {
    let bytes = read_fixture("tests/fixtures/attachments/HikariAttachedTest.ttf");
    Arc::from(bytes.as_slice())
}

fn header() -> String {
    format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {WIDTH}\nPlayResY: {HEIGHT}\n\
         ScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, \
         Encoding\n\
         Style: Default,{TEST_FONT_FAMILY},20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,\
         0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    )
}

fn format_ass_time(t: DocumentTime) -> String {
    let cs = t.microseconds() / 10_000;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360_000,
        (cs / 6_000) % 60,
        (cs / 100) % 60,
        cs % 100
    )
}

fn events_of(doc: &SubtitleDocument) -> String {
    let mut out = String::new();
    for line in doc.lines() {
        let text = String::from_utf8_lossy(&line.text);
        let _ = writeln!(
            out,
            "Dialogue: 0,{},{},Default,,0,0,0,,{text}",
            format_ass_time(line.start.value),
            format_ass_time(line.end.value),
        );
    }
    out
}

fn session_of(dialogue: &str) -> DocumentSession {
    let script = format!("{}{dialogue}", header());
    let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
    let mut session = DocumentSession::new(doc, false);
    let all: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
    let first = *all.iter().next().expect("at least one dialogue line");
    session.set_selection(Selection {
        active: Some(first),
        selected: all,
        anchor: Some(first),
        extent: None,
    });
    session
}

fn no_words(text: &[u16]) -> Vec<(usize, bool)> {
    vec![(text.len(), true)]
}

fn render_alpha(script: &str, ms: i64) -> Vec<u8> {
    let renderer = LibassRenderer::new();
    renderer
        .prepare_shared(RenderSnapshot {
            script: script.as_bytes().to_vec(),
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: test_font(),
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("libass prepare");
    let frame = renderer
        .render_shared(ms * 1000, WIDTH, HEIGHT)
        .expect("libass render");
    let mut alpha = vec![0u8; (WIDTH * HEIGHT) as usize];
    if frame.empty || frame.pixels.is_empty() {
        return alpha;
    }
    let px = frame.pixels.as_slice();
    for y in 0..frame.height as usize {
        for x in 0..frame.width as usize {
            alpha[y * WIDTH as usize + x] = px[y * frame.stride + x * 4 + 3];
        }
    }
    alpha
}

#[derive(Debug, Default)]
struct Difference {
    ink: usize,
    differing: usize,
}

fn compare_alpha(a: &[u8], b: &[u8], slack: i32) -> Difference {
    if a.len() != b.len() {
        return Difference {
            ink: 1,
            differing: 1,
        };
    }
    let near = |from: &[u8], to: &[u8], x: i32, y: i32| -> bool {
        let value = i32::from(from[(y * WIDTH + x) as usize]);
        for dy in -slack..=slack {
            for dx in -slack..=slack {
                let nx = x + dx;
                let ny = y + dy;
                if (0..WIDTH).contains(&nx)
                    && (0..HEIGHT).contains(&ny)
                    && (value - i32::from(to[(ny * WIDTH + nx) as usize])).abs() <= 96
                {
                    return true;
                }
            }
        }
        false
    };
    let mut d = Difference::default();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let i = (y * WIDTH + x) as usize;
            if a[i] > 0 {
                d.ink += 1;
            }
            if !near(a, b, x, y) || !near(b, a, x, y) {
                d.differing += 1;
            }
        }
    }
    d
}

fn parse_style_fields(fields: &[String]) -> TextMeasureStyle {
    let mut style = TextMeasureStyle::default();
    if let Some(font) = fields.get(1)
        && !font.is_empty()
    {
        style.font_family = font.clone();
    }
    if let Some(size) = fields.get(2).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.font_size = size;
    }
    let flag = |idx: usize| {
        fields
            .get(idx)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .is_some_and(|v| v != 0)
    };
    style.bold = flag(7);
    style.italic = flag(8);
    style.underline = flag(9);
    style.strikeout = flag(10);
    if let Some(sx) = fields.get(11).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.scale_x = sx;
    }
    if let Some(sy) = fields.get(12).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.scale_y = sy;
    }
    if let Some(sp) = fields.get(13).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.spacing = sp;
    }
    if let Some(enc) = fields.get(22).and_then(|s| s.trim().parse::<i32>().ok()) {
        style.encoding = enc;
    }
    style
}

struct LeasedFontMeasure {
    leases: Arc<Mutex<Vec<FontLease>>>,
    port: CachedTextMeasurePort,
}

impl LeasedFontMeasure {
    fn new(fallback: Arc<[u8]>) -> Self {
        let leases: Arc<Mutex<Vec<FontLease>>> = Arc::new(Mutex::new(Vec::new()));
        let leases_for_lookup = Arc::clone(&leases);
        let port = CachedTextMeasurePort::shared_with_faces(move |style| {
            let guard = leases_for_lookup.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(lease) = guard
                .iter()
                .find(|l| l.family.eq_ignore_ascii_case(&style.font_family))
            {
                return Some((Arc::from(lease.bytes.as_slice()), 0));
            }
            Some((Arc::clone(&fallback), 0))
        });
        Self { leases, port }
    }

    fn hold(&self, next: Vec<FontLease>) {
        *self.leases.lock().unwrap_or_else(|e| e.into_inner()) = next;
        let _ = reload_subtitle_fonts();
    }
}

impl TextMeasurePort for LeasedFontMeasure {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents> {
        let style = parse_style_fields(style_fields);
        let ext = self.port.measure(&style, text)?;
        Some(TextExtents {
            width: ext.width,
            height: ext.height,
        })
    }
}

// parity: SplitRenderTests::tagBlockPiecesRenderWhereTheLineDid
#[test]
fn tag_block_pieces_render_where_the_line_did() {
    let _guard = MEASURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cases = [
        ("colours", r"Hello {\c&H0000FF&}split{\c&H00FF00&} world"),
        ("border", r"{\bord2}one {\3c&H0000FF&\bord3}two{\r} three"),
        ("rotated", r"{\frz12}tilted {\c&H00FFFF&}line"),
        ("top left", r"{\an7\pos(20,20)}left {\c&HFF0000&}aligned"),
    ];
    let mut measure = LeasedFontMeasure::new(fallback_font());
    measure.hold(vec![FontLease {
        family: TEST_FONT_FAMILY.to_owned(),
        bytes: test_font(),
    }]);

    for (label, text) in cases {
        let dialogue = format!("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{text}\n");
        let mut session = session_of(&dialogue);
        split_by_text(
            &mut session,
            SplitText::TagBlocks,
            &mut measure,
            &no_words,
            None,
        )
        .unwrap_or_else(|err| panic!("{label}: split_by_text refused: {err:?}"));
        assert!(
            session.document().lines().count() > 1,
            "{label}: expected split into multiple lines"
        );
        let before = render_alpha(&format!("{}{dialogue}", header()), 1000);
        let after_events = events_of(session.document());
        let after = render_alpha(&format!("{}{after_events}", header()), 1000);
        let diff = compare_alpha(&before, &after, 1);
        assert!(
            diff.ink > 200,
            "{label}: expected >200 ink pixels, got {}",
            diff.ink
        );
        assert!(
            diff.differing * 100 <= diff.ink * 3,
            "{label}: {} of {} ink pixels differ:\n{after_events}",
            diff.differing,
            diff.ink
        );
    }
}

// parity: SplitRenderTests::aLeasedFontIsMeasuredInItsOwnFaceOnlyWhileHeld
#[test]
fn a_leased_font_is_measured_in_its_own_face_only_while_held() {
    let _guard = MEASURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let style: Vec<String> = [
        "Default",
        TEST_FONT_FAMILY,
        "32",
        "&H00FFFFFF",
        "&H000000FF",
        "&H00000000",
        "&H00000000",
        "0",
        "0",
        "0",
        "0",
        "100",
        "100",
        "0",
        "0",
        "1",
        "0",
        "0",
        "2",
        "10",
        "10",
        "10",
        "1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();

    let mut measure = LeasedFontMeasure::new(fallback_font());
    let fallback = measure
        .measure(&style, "Hello split world")
        .expect("fallback measure")
        .width;
    measure.hold(vec![FontLease {
        family: TEST_FONT_FAMILY.to_owned(),
        bytes: test_font(),
    }]);
    let own = measure
        .measure(&style, "Hello split world")
        .expect("leased measure")
        .width;
    assert!(
        own > 0.0 && (own - fallback).abs() > 1e-6,
        "expected distinct leased width: own={own} vs fallback={fallback}"
    );
    measure.hold(Vec::new());
    let after_release = measure
        .measure(&style, "Hello split world")
        .expect("released measure")
        .width;
    assert!(
        (after_release - fallback).abs() < 1e-6,
        "expected fallback width after release: after_release={after_release} vs fallback={fallback}"
    );
}

// parity: SplitRenderTests::timedPiecesRenderAsTheLineDid
#[test]
fn timed_pieces_render_as_the_line_did() {
    let dialogue = "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,\
                    {\\move(40,60,280,90,500,4500)\\t(1000,3000,\\frz30\\fscx150)\\fad(400,600)}Moving\n";
    let mut session = session_of(dialogue);
    split_every(
        &mut session,
        &LegacyTimebase::default(),
        1,
        SplitUnit::Seconds,
        None,
    )
    .expect("split_every");
    assert_eq!(session.document().lines().count(), 5);
    let after_events = events_of(session.document());
    let before_script = format!("{}{dialogue}", header());
    let after_script = format!("{}{after_events}", header());
    for ms in [100, 300, 900, 1500, 2600, 3200, 4300, 4700, 4950] {
        let before = render_alpha(&before_script, ms);
        let after = render_alpha(&after_script, ms);
        let diff = compare_alpha(&before, &after, 0);
        assert!(diff.ink > 0, "{ms} ms: expected visible ink");
        assert_eq!(
            diff.differing, 0,
            "{ms} ms: {} of {} pixels differ",
            diff.differing, diff.ink
        );
    }
}
