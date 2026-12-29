use std::collections::BTreeMap;

use hikari_api::{
    Api, ApiHost, ApiResult, Caller, MediaHost, OverlayFrame, RenderHost, VideoFrameData, errors,
};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use crate::support::{RecordingReview, TestDocs, ai_caller, assert_result_matches_schema};

const SIGNS: &[u8] = concat!(
    "[Script Info]\n",
    "ScriptType: v4.00+\n",
    "PlayResX: 1920\n",
    "PlayResY: 1080\n",
    "\n",
    "[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
    "MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,200)}Shop\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(300,400)\\clip(0,0,50,50)}Cafe\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an7\\pos(10,20)\\bord0\\shad0\\p1}m 0 0 l 100 0 100 40 0 40{\\p0}\n",
)
.as_bytes();

struct FakeMedia {
    video_open: bool,
}

impl Default for FakeMedia {
    fn default() -> Self {
        Self { video_open: true }
    }
}

impl MediaHost for FakeMedia {
    fn video_open(&self) -> bool {
        self.video_open
    }

    fn video_size(&self) -> (u32, u32) {
        (64, 36)
    }

    fn video_aspect(&self) -> (u32, u32) {
        (16, 9)
    }

    fn frame_shown(&self) -> u64 {
        7
    }

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        self.video_open.then(|| (ms / 40).max(0) as u64)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        self.video_open.then_some((frame as i64) * 40)
    }

    fn frame_bgra(&mut self, frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
        if !self.video_open || frame > 99 {
            return None;
        }
        Some(VideoFrameData {
            width: 64,
            height: 36,
            bgra: vec![0u8; 64 * 36 * 4],
        })
    }
}

#[derive(Default)]
struct FakeRender;

impl RenderHost for FakeRender {
    fn render(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        let w = width as usize;
        let h = height as usize;
        let mut pixels = vec![0u8; w * h * 4];
        let mut empty = true;
        let us = (frame as i64) * 40_000;
        for line in subtitle_doc.lines() {
            if line.comment
                || line.start.value.microseconds() > us
                || line.end.value.microseconds() <= us
            {
                continue;
            }
            let x0 = (line.id.0 as usize) * 4;
            for y in 2..4.min(h) {
                for x in x0..(x0 + 3).min(w) {
                    let off = (y * w + x) * 4;
                    pixels[off..off + 4].fill(255);
                }
            }
            empty = false;
        }
        Some(OverlayFrame {
            width,
            height,
            stride: w * 4,
            pixels,
            empty,
            bounds: None,
        })
    }
}

struct Harness {
    api: Api,
    docs: TestDocs,
    media: FakeMedia,
    render: FakeRender,
    review: RecordingReview,
}

impl Harness {
    fn new() -> Self {
        Self {
            api: Api::new(),
            docs: TestDocs::from_ass(SIGNS),
            media: FakeMedia::default(),
            render: FakeRender,
            review: RecordingReview::default(),
        }
    }

    fn call_as(&mut self, caller: &Caller, op: &str, params: Value) -> ApiResult {
        let mut host = ApiHost {
            documents: Some(&mut self.docs),
            media: Some(&mut self.media),
            render: Some(&mut self.render),
            review: Some(&mut self.review),
            ..ApiHost::default()
        };
        let result = self.api.call(&mut host, caller, op, &params);
        if let Ok(value) = &result {
            assert_result_matches_schema(op, value);
        }
        result
    }

    fn call(&mut self, op: &str, params: Value) -> ApiResult {
        self.call_as(&ai_caller(), op, params)
    }

    fn text(&mut self, op: &str, params: Value) -> String {
        match self.call(op, params) {
            Ok(v) => v["text"].as_str().unwrap().to_owned(),
            Err(e) => format!("error {}: {}", e.code, e.message),
        }
    }

    fn lines(&mut self, op: &str, params: Value) -> BTreeMap<u64, String> {
        let res = self.call(op, params).unwrap();
        res["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["line"].as_u64().unwrap(),
                    l["text"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn line_text(&self, id: u64) -> String {
        let line = self.docs.target().document().line(LineId(id)).unwrap();
        String::from_utf8_lossy(&line.text).into_owned()
    }
}

#[test]
fn a_rectangle_clip_replaces_the_first_clip() {
    let mut h = Harness::new();
    assert_eq!(
        h.text(
            "typeset.clip",
            json!({ "line": 2, "rect": { "x1": 120, "y1": 80, "x2": 20, "y2": 10.6 } })
        ),
        "{\\pos(300,400)\\clip(20,11,120,80)}Cafe"
    );
    assert_eq!(
        h.text(
            "typeset.clip",
            json!({ "line": 1, "rect": { "x1": 0, "y1": 0, "x2": 10, "y2": 10 }, "inverse": true })
        ),
        "{\\iclip(0,0,10,10)\\pos(100,200)}Shop"
    );
}

#[test]
fn a_vector_clip_can_be_inverse() {
    let mut h = Harness::new();
    assert_eq!(
        h.text(
            "typeset.clip",
            json!({ "line": 1, "vector": "m 0 0 l 50 0 50 50", "inverse": true })
        ),
        "{\\iclip(m 0 0 l 50 0 50 50)\\pos(100,200)}Shop"
    );
}

#[test]
fn a_drawing_replaces_the_lines_drawing_and_keeps_its_place() {
    let mut h = Harness::new();
    assert_eq!(
        h.text(
            "typeset.drawing",
            json!({ "line": 3, "shape": "m 0 0 l 20 0 20 20 0 20" })
        ),
        "{\\an7\\pos(10,20)\\bord0\\shad0\\p1}m 0 0 l 20 0 20 20 0 20{\\p0}"
    );
}

#[test]
fn the_shifter_moves_positions_and_rectangle_clips_in_whole_units() {
    let mut h = Harness::new();
    let moved = h.lines(
        "typeset.shift",
        json!({ "lines": [1, 2], "dx": 12.5, "dy": -3 }),
    );
    assert_eq!(moved.len(), 2);
    assert_eq!(moved[&1], "{\\pos(112.5,197)}Shop");
    assert_eq!(moved[&2], "{\\pos(312.5,397)\\clip(12,-3,62,47)}Cafe");
    assert_eq!(h.line_text(1), "{\\pos(100,200)}Shop");
}

#[test]
fn the_shifter_moves_only_the_kinds_asked() {
    let mut h = Harness::new();
    let moved = h.lines(
        "typeset.shift",
        json!({ "lines": [2], "dx": 10, "dy": 0, "kinds": ["clip"] }),
    );
    assert_eq!(moved[&2], "{\\pos(300,400)\\clip(10,0,60,50)}Cafe");
}

#[test]
fn hydra_sets_a_tag_on_every_line() {
    let mut h = Harness::new();
    let set = h.lines(
        "typeset.hydra",
        json!({ "lines": [1, 2], "tag": "fax", "change": "set", "values": [0.25] }),
    );
    assert_eq!(set.len(), 2);
    assert_eq!(set[&1], "{\\fax0.25\\pos(100,200)}Shop");
    assert_eq!(set[&2], "{\\fax0.25\\pos(300,400)\\clip(0,0,50,50)}Cafe");
    assert_eq!(h.line_text(1), "{\\pos(100,200)}Shop");
}

#[test]
fn hydra_multiplies_by_line_number() {
    let mut h = Harness::new();
    let set = h.lines(
        "typeset.hydra",
        json!({
            "lines": [1, 2],
            "tag": "blur",
            "change": "multiply",
            "values": [1],
            "perLine": [2],
        }),
    );
    assert_eq!(set[&1], "{\\blur1\\pos(100,200)}Shop");
    assert_eq!(set[&2], "{\\blur3\\pos(300,400)\\clip(0,0,50,50)}Cafe");
}

#[test]
fn hydra_names_the_tags_it_knows() {
    let mut h = Harness::new();
    let err = h
        .call(
            "typeset.hydra",
            json!({ "lines": [1], "tag": "nope", "change": "set", "values": [1] }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::INVALID_PARAMS);
    assert!(err.message.contains("blur, bord"));
}

#[test]
fn perspective_puts_a_drawing_on_a_quad() {
    let mut h = Harness::new();
    let result = h
        .call(
            "typeset.perspective",
            json!({
                "line": 3,
                "quad": [
                    { "x": 200, "y": 100 },
                    { "x": 400, "y": 100 },
                    { "x": 400, "y": 180 },
                    { "x": 200, "y": 180 }
                ]
            }),
        )
        .unwrap();
    let t = &result["transform"];
    assert!((t["fscx"].as_f64().unwrap() - 200.0).abs() < 1e-6);
    assert!((t["fscy"].as_f64().unwrap() - 200.0).abs() < 1e-6);
    assert!(t["frz"].as_f64().unwrap().abs() < 1e-6);
    assert!((t["pos"]["x"].as_f64().unwrap() - 200.0).abs() < 1e-3);
    assert!((t["pos"]["y"].as_f64().unwrap() - 100.0).abs() < 1e-3);
    assert!(result["text"].as_str().unwrap().contains("\\fscx200"));
}

#[test]
fn perspective_refuses_a_folded_quad_and_text_it_cannot_measure() {
    let mut h = Harness::new();
    let folded = h
        .call(
            "typeset.perspective",
            json!({
                "line": 3,
                "quad": [
                    { "x": 0, "y": 0 },
                    { "x": 100, "y": 100 },
                    { "x": 100, "y": 0 },
                    { "x": 0, "y": 100 }
                ]
            }),
        )
        .unwrap_err();
    assert_eq!(folded.code, errors::INVALID_PARAMS);

    let text = h
        .call(
            "typeset.perspective",
            json!({
                "line": 1,
                "quad": [
                    { "x": 0, "y": 0 },
                    { "x": 100, "y": 0 },
                    { "x": 100, "y": 40 },
                    { "x": 0, "y": 40 }
                ]
            }),
        )
        .unwrap_err();
    assert_eq!(text.code, errors::REFUSED);
    assert_eq!(text.data["reason"], json!("unmeasured"));
}

#[test]
fn the_check_compares_the_ink_with_the_target() {
    let mut h = Harness::new();
    let hit = h
        .call(
            "typeset.check",
            json!({ "line": 1, "target": { "box": { "x": 120, "y": 60, "width": 90, "height": 60 } } }),
        )
        .unwrap();
    assert_eq!(hit["pass"], json!(true));
    assert_eq!(hit["error"].as_f64(), Some(0.0));

    let miss = h
        .call(
            "typeset.check",
            json!({ "line": 1, "target": { "box": { "x": 600, "y": 60, "width": 90, "height": 60 } } }),
        )
        .unwrap();
    assert_eq!(miss["pass"], json!(false));
    assert_eq!(miss["error"].as_f64(), Some(16.0));
}

#[test]
fn apply_refuses_every_line_when_one_misses_its_target() {
    let mut h = Harness::new();
    let revision = h.docs.target().revision();
    let err = h
        .call(
            "typeset.apply",
            json!({
                "revision": revision,
                "name": "Typeset the signs",
                "lines": [
                    {
                        "line": 1,
                        "text": "{\\pos(1,1)}Shop",
                        "target": { "box": { "x": 120, "y": 60, "width": 90, "height": 60 } }
                    },
                    {
                        "line": 2,
                        "text": "{\\pos(2,2)}Cafe",
                        "target": { "box": { "x": 900, "y": 60, "width": 90, "height": 60 } }
                    }
                ]
            }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
    assert_eq!(
        err.message,
        "1 Line(s) do not land on their target within 4 video pixels; nothing was applied. Fix the placement and check again."
    );
    assert_eq!(err.data["reason"], json!("check_failed"));
    let failed = err.data["lines"].as_array().unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["line"], json!(2));
    assert_eq!(h.docs.target().revision(), revision);
    assert_eq!(h.line_text(1), "{\\pos(100,200)}Shop");
}

#[test]
fn apply_commits_one_reviewed_step_when_every_line_passes() {
    let mut h = Harness::new();
    let revision = h.docs.target().revision();
    let mut reviewed = ai_caller();
    reviewed.reviewed = true;
    let result = h
        .call_as(
            &reviewed,
            "typeset.apply",
            json!({
                "revision": revision,
                "name": "Typeset the shop sign",
                "lines": [{
                    "line": 1,
                    "text": "{\\pos(1,1)}Shop",
                    "target": { "box": { "x": 120, "y": 60, "width": 90, "height": 60 } }
                }]
            }),
        )
        .unwrap();
    assert_eq!(result["changed"], json!(true));
    assert_eq!(result["checks"][0]["pass"], json!(true));
    assert_eq!(h.line_text(1), "{\\pos(1,1)}Shop");
    assert_eq!(h.review.edits.len(), 1);
}

#[test]
fn checks_need_a_video() {
    let mut h = Harness::new();
    h.media.video_open = false;
    let err = h
        .call(
            "typeset.check",
            json!({ "line": 1, "target": { "box": { "x": 0, "y": 0, "width": 1, "height": 1 } } }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::UNAVAILABLE);
}
