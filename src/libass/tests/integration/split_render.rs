#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use crate::common::{TEST_FONT_FAMILY, fork_fixture, snapshot_of};
use hikari_ass::{ass_time_text, load_ass};
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_fonts::CachedTextMeasurePort;
use hikari_grid_core::{
    LegacyTimebase, SplitText, SplitUnit, TextExtents, TextMeasurePort, split_by_text, split_every,
};
use hikari_libass::renderer::LibassRenderer;
use hikari_seams::{TextMeasurePort as SeamTextMeasurePort, TextMeasureStyle};
use hikari_subtitle::LineId;

const WIDTH: i32 = 320;
const HEIGHT: i32 = 120;

fn test_font() -> Arc<[u8]> {
    let mut bytes = fork_fixture("forktest-sym0020.ttf").to_vec();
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
    bytes.into()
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

fn events_of(doc: &SubtitleDocument) -> String {
    let mut out = String::new();
    for line in doc.lines() {
        let text = String::from_utf8_lossy(&line.text);
        let _ = writeln!(
            out,
            "Dialogue: 0,{},{},Default,,0,0,0,,{text}",
            ass_time_text(line.start.value.microseconds() / 1000),
            ass_time_text(line.end.value.microseconds() / 1000),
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
        .prepare_shared(snapshot_of(script, test_font()))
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

struct OneFaceMeasure(CachedTextMeasurePort);

impl TextMeasurePort for OneFaceMeasure {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents> {
        let style = TextMeasureStyle::from_ass_style_fields(style_fields);
        let ext = self.0.measure(&style, text)?;
        Some(TextExtents {
            width: ext.width,
            height: ext.height,
        })
    }
}

#[test]
fn tag_block_pieces_render_where_the_line_did() {
    let cases = [
        ("colours", r"Hello {\c&H0000FF&}split{\c&H00FF00&} world"),
        ("border", r"{\bord2}one {\3c&H0000FF&\bord3}two{\r} three"),
        ("rotated", r"{\frz12}tilted {\c&H00FFFF&}line"),
        ("top left", r"{\an7\pos(20,20)}left {\c&HFF0000&}aligned"),
    ];
    let font = test_font();
    let mut measure = OneFaceMeasure(CachedTextMeasurePort::isolated_with_faces(move |_| {
        Some((Arc::clone(&font), 0))
    }));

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
