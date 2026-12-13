#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use hikari_api::{
    Api, ApiHost, Caller, DocumentHost, MediaHost, OverlayFrame, PixelRect, RenderHost,
    WorkspaceDocument,
};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_libass::renderer::LibassRenderer;
use hikari_video::overlay::{FontLease, RenderSnapshot};
use serde_json::{Value, json};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
const TEST_FONT_FAMILY: &str = "ForkTest Sym0020";

fn test_font() -> Arc<Vec<u8>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .join("tests/fixtures/libass-fork/forktest-sym0020.ttf");
    Arc::new(fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display())))
}

const SIGNS_ASS: &str = "\
[Script Info]\n\
ScriptType: v4.00+\n\
PlayResX: 640\n\
PlayResY: 360\n\
ScaledBorderAndShadow: yes\n\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, \
Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\\pos(20,20)\\p1}m 0 0 l 100 0 100 40 0 40{\\p0}\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\\pos(20,80)\\p1}m 0 0 l 100 0 100 40 0 40{\\p0}\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Sign,,0,0,0,,{\\pos(20,140)\\p1}m 0 0 l 100 0 100 40 0 40{\\p0}\n";

struct Sign {
    line: u64,
    corners: [[f64; 2]; 4],
}

fn turned(cx: f64, cy: f64, w: f64, h: f64, degrees: f64) -> [[f64; 2]; 4] {
    let a = degrees * PI / 180.0;
    let c = a.cos();
    let s = a.sin();
    let xs = [-w / 2.0, w / 2.0, w / 2.0, -w / 2.0];
    let ys = [-h / 2.0, -h / 2.0, h / 2.0, h / 2.0];
    let mut out = [[0.0; 2]; 4];
    for i in 0..4 {
        out[i] = [cx + xs[i] * c - ys[i] * s, cy + xs[i] * s + ys[i] * c];
    }
    out
}

fn flat_sign() -> Sign {
    Sign {
        line: 1,
        corners: [[100.0, 50.0], [260.0, 50.0], [260.0, 110.0], [100.0, 110.0]],
    }
}

fn turned_sign() -> Sign {
    Sign {
        line: 2,
        corners: turned(420.0, 90.0, 140.0, 50.0, -12.0),
    }
}

fn poster_sign() -> Sign {
    Sign {
        line: 3,
        corners: [
            [300.0, 200.0],
            [520.0, 180.0],
            [520.0, 320.0],
            [300.0, 290.0],
        ],
    }
}

fn quad_value(sign: &Sign, dx: f64) -> Value {
    Value::Array(
        sign.corners
            .iter()
            .map(|&[x, y]| json!({ "x": x + dx, "y": y }))
            .collect(),
    )
}

struct FakeDocs {
    sessions: BTreeMap<DocumentId, DocumentSession>,
    target: DocumentId,
}

impl FakeDocs {
    fn new(doc: SubtitleDocument) -> Self {
        let id = DocumentId(1);
        let mut sessions = BTreeMap::new();
        sessions.insert(id, DocumentSession::new(doc, false));
        Self {
            sessions,
            target: id,
        }
    }
}

impl DocumentHost for FakeDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.sessions
            .keys()
            .copied()
            .map(|id| WorkspaceDocument {
                id,
                title: "signs.ass".to_owned(),
                path: None,
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(self.target)
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&id)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&id)
    }

    fn select(&mut self, id: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.sessions.get_mut(&id) else {
            return false;
        };
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, _id: DocumentId) {}
}

struct FakeMedia;

impl MediaHost for FakeMedia {
    fn video_open(&self) -> bool {
        true
    }

    fn video_size(&self) -> (u32, u32) {
        (WIDTH, HEIGHT)
    }

    fn frame_count(&self) -> u64 {
        250
    }

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        Some((ms.max(0) / 40) as u64)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        Some((frame * 40) as i64)
    }

    fn frame_bgra(&mut self, _frame: u64, _subtitles: bool) -> Option<Vec<u8>> {
        None
    }
}

struct LibassRenderHost {
    renderer: LibassRenderer,
    font: Arc<Vec<u8>>,
}

impl LibassRenderHost {
    fn new() -> Self {
        Self {
            renderer: LibassRenderer::new(),
            font: test_font(),
        }
    }
}

impl RenderHost for LibassRenderHost {
    fn render(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        let script = encode_ass(
            subtitle_doc.parts(),
            SaveOptions {
                renderer: true,
                ..SaveOptions::default()
            },
        );
        self.renderer
            .prepare_shared(RenderSnapshot {
                script,
                fonts: vec![FontLease {
                    family: TEST_FONT_FAMILY.to_owned(),
                    bytes: Arc::clone(&self.font),
                }],
                default_family: TEST_FONT_FAMILY.to_owned(),
                system_fonts: false,
            })
            .ok()?;
        let drawn = self
            .renderer
            .render_shared((frame as i64) * 40_000, width as i32, height as i32)
            .ok()?;
        let bounds = drawn.bounds.filter(|b| !b.is_empty()).map(|b| PixelRect {
            x: b.x,
            y: b.y,
            width: b.width,
            height: b.height,
        });
        Some(OverlayFrame {
            width: drawn.width as u32,
            height: drawn.height as u32,
            stride: drawn.stride,
            pixels: drawn.pixels.as_slice().to_vec(),
            empty: drawn.empty,
            bounds,
        })
    }
}

struct Harness {
    api: Api,
    docs: FakeDocs,
    media: FakeMedia,
    render: LibassRenderHost,
    caller: Caller,
}

impl Harness {
    fn new() -> Self {
        let doc = SubtitleDocument::new(load_ass(SIGNS_ASS.as_bytes()).document);
        Self {
            api: Api::new(),
            docs: FakeDocs::new(doc),
            media: FakeMedia,
            render: LibassRenderHost::new(),
            caller: Caller {
                id: "ai:test".to_owned(),
                label: "AI".to_owned(),
                reviewed: true,
                ..Caller::default()
            },
        }
    }

    fn call(&mut self, operation: &str, params: Value) -> Result<Value, String> {
        self.call_raw(operation, params)
            .map_err(|e| format!("{}: {} ({})", e.code, e.message, e.data))
    }

    fn call_raw(&mut self, operation: &str, params: Value) -> hikari_api::ApiResult {
        let mut host = ApiHost {
            documents: Some(&mut self.docs),
            media: Some(&mut self.media),
            render: Some(&mut self.render),
            ..ApiHost::default()
        };
        self.api.call(&mut host, &self.caller, operation, &params)
    }

    fn solve(&mut self, sign: &Sign) -> String {
        let solved = self
            .call(
                "typeset.perspective",
                json!({ "line": sign.line, "quad": quad_value(sign, 0.0) }),
            )
            .expect("typeset.perspective");
        solved["text"].as_str().expect("solved text").to_owned()
    }

    fn check(&mut self, sign: &Sign, text: &str, dx: f64) -> Value {
        self.call(
            "typeset.check",
            json!({
                "line": sign.line,
                "text": text,
                "target": { "quad": quad_value(sign, dx) },
            }),
        )
        .expect("typeset.check")
    }

    fn revision(&self) -> u64 {
        self.docs.sessions[&DocumentId(1)].revision()
    }

    fn line_text(&self, id: u64) -> String {
        self.docs.sessions[&DocumentId(1)]
            .document()
            .lines()
            .find(|l| l.id.0 == id)
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .unwrap_or_default()
    }
}

// parity: TypesetTools.FixtureSignsAreTypesetWithinTolerance
#[test]
fn fixture_signs_are_typeset_within_tolerance() {
    let mut h = Harness::new();
    for sign in [flat_sign(), turned_sign(), poster_sign()] {
        let text = h.solve(&sign);
        let checked = h.check(&sign, &text, 0.0);
        assert!(
            checked["pass"].as_bool().unwrap_or(false),
            "Line {}: {text} {checked}",
            sign.line
        );
        assert!(
            checked["error"].as_f64().unwrap_or(f64::INFINITY) <= 2.0,
            "Line {}: {checked}",
            sign.line
        );
    }
}

// parity: TypesetTools.TheRenderCheckRejectsABadPlacement
#[test]
fn the_render_check_rejects_a_bad_placement() {
    let mut h = Harness::new();
    let poster = poster_sign();
    let text = h.solve(&poster);
    let off = h.check(&poster, &text, 20.0);
    assert!(!off["pass"].as_bool().unwrap_or(true), "{off}");
    assert!(off["error"].as_f64().unwrap_or(0.0) >= 18.0, "{off}");

    let before = h.line_text(poster.line);
    let refused = h.call_raw(
        "typeset.apply",
        json!({
            "revision": h.revision(),
            "name": "Typeset the poster",
            "lines": [{
                "line": poster.line,
                "text": text,
                "target": { "quad": quad_value(&poster, 20.0) },
            }],
        }),
    );
    let err = refused.expect_err("off-target placement must be refused");
    assert_eq!(err.data["reason"].as_str(), Some("check_failed"));
    assert_eq!(h.line_text(poster.line), before);

    let applied = h.call(
        "typeset.apply",
        json!({
            "revision": h.revision(),
            "name": "Typeset the poster",
            "lines": [{
                "line": poster.line,
                "text": text,
                "target": { "quad": quad_value(&poster, 0.0) },
            }],
        }),
    );
    assert!(applied.is_ok(), "{applied:?}");
    assert_eq!(h.line_text(poster.line), text);
}

// parity: TypesetTools.AShiftedSignLandsOnTheShiftedTarget
#[test]
fn a_shifted_sign_lands_on_the_shifted_target() {
    let mut h = Harness::new();
    let flat = flat_sign();
    let text = h.solve(&flat);
    h.call(
        "document.apply",
        json!({
            "revision": h.revision(),
            "name": "Typeset the board",
            "edits": [{
                "op": "set_line",
                "line": 1,
                "fields": { "text": text },
            }],
        }),
    )
    .expect("document.apply");

    let shifted = h
        .call("typeset.shift", json!({ "lines": [1], "dx": 30, "dy": 0 }))
        .expect("typeset.shift");
    let shifted_lines = shifted["lines"].as_array().expect("lines array");
    assert_eq!(shifted_lines.len(), 1);
    let shifted_text = shifted_lines[0]["text"].as_str().expect("shifted text");
    let checked = h.check(&flat, shifted_text, 30.0);
    assert!(checked["pass"].as_bool().unwrap_or(false), "{checked}");
}
