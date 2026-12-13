use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use hikari_api::{
    Api, ApiHost, ApiResult, AudioInfo, AudioPeaks, AudioPeaksError, Caller, DocumentHost,
    FileHost, MediaHost, NodePort, NodeType, OverlayFrame, RenderHost, WorkspaceDocument, errors,
    node_catalogue, validate,
};
use hikari_ass::load_ass;
use hikari_audio_core::{DisplayAudio, audio_peaks};
use hikari_base64::decode as b64_decode;
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

const ALPHA: &[u8] = concat!(
    "[Script Info]\n",
    "Title: alpha\n",
    "ScriptType: v4.00+\n",
    "PlayResX: 1920\n",
    "\n",
    "[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
    "MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
    "Style: Sign,Verdana,32,&H0000FFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,3,0,0,8,0,0,40,1\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,Ann,0,0,0,,Hello there\n",
    "Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,note,a sign note\n",
    "Dialogue: 1,0:00:05.00,0:00:06.50,Default,Bob,10,20,30,,General Kenobi\n",
)
.as_bytes();

const BETA: &[u8] = concat!(
    "[Script Info]\n",
    "Title: beta\n",
    "ScriptType: v4.00+\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,other\n",
)
.as_bytes();

fn ai_caller() -> Caller {
    Caller {
        id: "test.ai".to_owned(),
        label: "Test AI".to_owned(),
        all_documents: true,
        skills: true,
        ..Caller::default()
    }
}

fn plugin_caller() -> Caller {
    Caller {
        id: "plugin:test".to_owned(),
        label: "Test plugin".to_owned(),
        ..Caller::default()
    }
}

struct FakeDocs {
    order: Vec<DocumentId>,
    titles: BTreeMap<DocumentId, String>,
    paths: BTreeMap<DocumentId, Option<String>>,
    sessions: BTreeMap<DocumentId, DocumentSession>,
    target: Option<DocumentId>,
}

impl FakeDocs {
    fn new() -> Self {
        let mut s1 = DocumentSession::from_loaded(load_ass(ALPHA));
        s1.set_selection(Selection {
            active: Some(LineId(3)),
            selected: BTreeSet::from([LineId(1), LineId(3)]),
            anchor: Some(LineId(3)),
            extent: Some(LineId(3)),
        });
        let s2 = DocumentSession::from_loaded(load_ass(BETA));
        let mut titles = BTreeMap::new();
        titles.insert(DocumentId(1), "a.ass".to_owned());
        titles.insert(DocumentId(2), "b.ass".to_owned());
        let mut paths = BTreeMap::new();
        paths.insert(DocumentId(1), Some("/subs/a.ass".to_owned()));
        paths.insert(DocumentId(2), None);
        let mut sessions = BTreeMap::new();
        sessions.insert(DocumentId(1), s1);
        sessions.insert(DocumentId(2), s2);
        Self {
            order: vec![DocumentId(1), DocumentId(2)],
            titles,
            paths,
            sessions,
            target: Some(DocumentId(1)),
        }
    }
}

impl DocumentHost for FakeDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.order
            .iter()
            .map(|&id| WorkspaceDocument {
                id,
                title: self.titles.get(&id).cloned().unwrap_or_default(),
                path: self.paths.get(&id).cloned().flatten(),
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.target
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        if let Some(session) = self.sessions.get_mut(&document) {
            session.set_selection(selection);
            true
        } else {
            false
        }
    }

    fn committed(&mut self, _document: DocumentId) {}
}

struct FakeMedia {
    video_open: bool,
    audio_open: bool,
    audio_loading: bool,
    width: u32,
    height: u32,
    frame_shown: u64,
    last_with_subtitles: bool,
    audio: DisplayAudio,
}

impl FakeMedia {
    fn new() -> Self {
        let audio = DisplayAudio::new(2000, 2000, None);
        let ramp: Vec<i16> = (0..2000).map(|i| (i - 1000) as i16).collect();
        audio.append_frames(&ramp, ramp.len() as i64, 1);
        audio.finish();
        Self {
            video_open: true,
            audio_open: true,
            audio_loading: false,
            width: 64,
            height: 36,
            frame_shown: 7,
            last_with_subtitles: false,
            audio,
        }
    }
}

impl MediaHost for FakeMedia {
    fn video_open(&self) -> bool {
        self.video_open
    }

    fn video_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn video_aspect(&self) -> (u32, u32) {
        (16, 9)
    }

    fn frame_shown(&self) -> u64 {
        self.frame_shown
    }

    fn frame_count(&self) -> u64 {
        100
    }

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        self.video_open.then(|| (ms / 40).max(0) as u64)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        self.video_open.then_some((frame as i64) * 40)
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        self.video_open.then(|| vec![0, 10])
    }

    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<Vec<u8>> {
        self.last_with_subtitles = with_subtitles;
        if !self.video_open || frame > 99 {
            return None;
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let off = (y * w + x) * 4;
                out[off] = x as u8;
                out[off + 2] = frame as u8;
                out[off + 3] = 255;
            }
        }
        Some(out)
    }

    fn audio_open(&self) -> bool {
        self.audio_open
    }

    fn audio_info(&self) -> Option<AudioInfo> {
        if !self.audio_open || self.audio_loading {
            return None;
        }
        let rate = i64::from(self.audio.sample_rate());
        Some(AudioInfo {
            ready: self.audio.finished(),
            duration_ms: self.audio.sample_count() * 1000 / rate,
            sample_rate: rate,
            channels: self.audio.channels(),
        })
    }

    fn audio_peaks(
        &self,
        start_ms: i64,
        end_ms: i64,
        buckets: usize,
    ) -> Result<AudioPeaks, AudioPeaksError> {
        if !self.audio_open {
            return Err(AudioPeaksError::Unavailable);
        }
        if self.audio_loading {
            return Err(AudioPeaksError::Loading);
        }
        let peaks = audio_peaks(&self.audio, start_ms, end_ms, buckets as i32)
            .map_err(|_| AudioPeaksError::Loading)?;
        Ok(AudioPeaks {
            min: peaks.min,
            max: peaks.max,
        })
    }
}

#[derive(Default)]
struct FakeRender {
    drawn_lines: Vec<u64>,
    failing: bool,
}

impl RenderHost for FakeRender {
    fn render(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        self.drawn_lines.clear();
        if self.failing {
            return None;
        }
        let w = width as usize;
        let h = height as usize;
        let mut pixels = vec![0u8; w * h * 4];
        let mut empty = true;
        let us = (frame as i64) * 40_000;
        for line in subtitle_doc.lines() {
            self.drawn_lines.push(line.id.0);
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

#[derive(Default)]
struct FakeFiles {
    contents: BTreeMap<String, Vec<u8>>,
}

impl FileHost for FakeFiles {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        let data = self.contents.get(path)?;
        let len = data.len().min(at_most);
        Some(data[..len].to_vec())
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        if path.starts_with("/locked/") {
            return false;
        }
        self.contents.insert(path.to_owned(), bytes.to_vec());
        true
    }
}

struct Harness {
    api: Api,
    docs: FakeDocs,
    media: FakeMedia,
    render: FakeRender,
    files: FakeFiles,
    use_render: bool,
}

impl Harness {
    fn new() -> Self {
        Self {
            api: Api::new(),
            docs: FakeDocs::new(),
            media: FakeMedia::new(),
            render: FakeRender::default(),
            files: FakeFiles::default(),
            use_render: true,
        }
    }

    fn call(&mut self, caller: &Caller, op: &str, params: Value) -> ApiResult {
        let mut host = ApiHost {
            documents: Some(&mut self.docs),
            media: Some(&mut self.media),
            render: self.use_render.then_some(&mut self.render),
            files: Some(&mut self.files),
            ..ApiHost::default()
        };
        let result = self.api.call(&mut host, caller, op, &params);
        if let Ok(ref value) = result {
            let reg = Api::registry();
            if let Some(spec) = reg.find(op)
                && let Some(failure) = validate(&spec.result, value, reg.defs())
            {
                panic!(
                    "result schema mismatch for {op}: {} ({}) in {value}",
                    failure.path, failure.message
                );
            }
        }
        result
    }

    fn error(&mut self, op: &str, params: Value) -> String {
        match self.call(&ai_caller(), op, params) {
            Ok(_) => "ok".to_owned(),
            Err(e) => e.code,
        }
    }

    fn run_script(&mut self, text: &str) -> usize {
        let mut steps = 0usize;
        for (idx, raw_line) in text.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                continue;
            }
            let line_no = idx + 1;
            let step: Value = serde_json::from_str(trimmed)
                .unwrap_or_else(|e| panic!("line {line_no}: bad json: {e}"));
            let caller = if step.get("as").and_then(Value::as_str) == Some("plugin") {
                plugin_caller()
            } else {
                ai_caller()
            };
            let op = step["call"].as_str().expect("call");
            let params = step.get("params").cloned().unwrap_or_else(|| json!({}));
            let res = self.call(&caller, op, params);
            if let Some(expected_err) = step.get("error").and_then(Value::as_str) {
                let err = res.unwrap_or_else(|e| {
                    assert_eq!(e.code, expected_err, "line {line_no} ({op}) error code");
                    if let Some(ed) = step.get("errorData") {
                        assert_subset(ed, &e.data, &format!("line {line_no} ({op}) errorData"));
                    }
                    Value::Null
                });
                if !err.is_null() {
                    panic!("line {line_no} ({op}): expected error {expected_err}, got {err}");
                }
            } else {
                let val = res.unwrap_or_else(|e| {
                    panic!(
                        "line {line_no} ({op}): unexpected error {}: {} ({})",
                        e.code, e.message, e.data
                    )
                });
                if let Some(exact) = step.get("exact") {
                    assert_eq!(&val, exact, "line {line_no} ({op}) exact");
                }
                if let Some(subset) = step.get("result") {
                    assert_subset(subset, &val, &format!("line {line_no} ({op}) result"));
                }
            }
            steps += 1;
        }
        steps
    }
}

fn assert_subset(expected: &Value, actual: &Value, ctx: &str) {
    match (expected, actual) {
        (Value::Object(exp), Value::Object(act)) => {
            for (k, ev) in exp {
                let Some(av) = act.get(k) else {
                    panic!("{ctx}: missing key {k:?} in {actual}");
                };
                assert_subset(ev, av, &format!("{ctx}.{k}"));
            }
        }
        (Value::Array(exp), Value::Array(act)) => {
            assert_eq!(exp.len(), act.len(), "{ctx}: array length");
            for (i, (ev, av)) in exp.iter().zip(act.iter()).enumerate() {
                assert_subset(ev, av, &format!("{ctx}[{i}]"));
            }
        }
        _ => assert_eq!(expected, actual, "{ctx}"),
    }
}

// parity: MediaAndFiles.Media
#[test]
fn media_script() {
    let mut h = Harness::new();
    let steps = h.run_script(include_str!("scripts/media.jsonl"));
    assert!(steps > 0);
}

// parity: MediaAndFiles.Files
#[test]
fn files_script() {
    let mut h = Harness::new();
    h.files.contents.insert(
        "/home/u/notes.txt".to_owned(),
        "h\u{00E9}llo".as_bytes().to_vec(),
    );
    h.files
        .contents
        .insert("/bin/blob".to_owned(), vec![0xFF, 0x00]);
    assert_eq!(
        h.api.grant_file("test.ai", "/home/u/notes.txt", false),
        "f1"
    );
    assert_eq!(h.api.grant_file("test.ai", "/subs/out.ass", true), "f2");
    h.api.grant_file("test.ai", "/gone/missing.txt", false);
    h.api.grant_file("test.ai", "/bin/blob", false);
    h.api.grant_file("test.ai", "/locked/x.txt", true);
    let steps = h.run_script(include_str!("scripts/files.jsonl"));
    assert!(steps > 0);
    assert_eq!(h.files.contents.get("/subs/out.ass").unwrap(), b"hi");
}

// parity: MediaAndFiles.GrantingAgainChangesAccessAndRevokingEndsIt
#[test]
fn granting_again_changes_access_and_revoking_ends_it() {
    let mut h = Harness::new();
    h.files.contents.insert("/a.txt".to_owned(), b"a".to_vec());
    let handle = h.api.grant_file("test.ai", "/a.txt", false);
    assert_eq!(
        h.error("files.write", json!({ "file": "f1", "data": "b" })),
        "not_granted"
    );
    assert_eq!(h.api.grant_file("test.ai", "/a.txt", true), handle);
    assert_eq!(
        h.error("files.write", json!({ "file": "f1", "data": "b" })),
        "ok"
    );
    h.api.revoke_files("test.ai");
    assert_eq!(
        h.error("files.read", json!({ "file": "f1" })),
        "not_granted"
    );
}

// parity: MediaAndFiles.AFileOver16MiBIsRefused
#[test]
fn a_file_over_16_mib_is_refused() {
    let mut h = Harness::new();
    h.files
        .contents
        .insert("/big.bin".to_owned(), vec![b'a'; 16 * 1024 * 1024 + 1]);
    h.api.grant_file("test.ai", "/big.bin", true);
    let err = h
        .call(&ai_caller(), "files.read", json!({ "file": "f1" }))
        .unwrap_err();
    assert_eq!(err.data["reason"], json!("too_large"));
    h.files.contents.get_mut("/big.bin").unwrap().pop();
    assert_eq!(h.error("files.read", json!({ "file": "f1" })), "ok");
}

// parity: MediaAndFiles.NoVideoNoAudio
#[test]
fn no_video_no_audio() {
    let mut h = Harness::new();
    h.media.video_open = false;
    h.media.audio_open = false;
    assert_eq!(
        h.call(&ai_caller(), "video.info", json!({})).unwrap(),
        json!({ "open": false })
    );
    assert_eq!(
        h.error("video.frame_at_time", json!({ "time": 0 })),
        "unavailable"
    );
    assert_eq!(
        h.error("video.time_of_frame", json!({ "frame": 0 })),
        "unavailable"
    );
    assert_eq!(h.error("video.frame", json!({})), "unavailable");
    assert_eq!(h.error("video.ink_bounds", json!({})), "unavailable");
    assert_eq!(
        h.error("video.colours", json!({ "points": [{ "x": 0, "y": 0 }] })),
        "unavailable"
    );
    assert_eq!(h.error("video.keyframes", json!({})), "unavailable");
    assert_eq!(
        h.call(&ai_caller(), "audio.info", json!({})).unwrap(),
        json!({ "open": false })
    );
    assert_eq!(
        h.error("audio.peaks", json!({ "start": 0, "end": 10 })),
        "unavailable"
    );
}

// parity: MediaAndFiles.LoadingAudioIsNotReady
#[test]
fn loading_audio_is_not_ready() {
    let mut h = Harness::new();
    h.media.audio_loading = true;
    assert_eq!(
        h.call(&ai_caller(), "audio.info", json!({})).unwrap(),
        json!({ "open": true, "ready": false })
    );
    let err = h
        .call(
            &ai_caller(),
            "audio.peaks",
            json!({ "start": 0, "end": 10 }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::REFUSED);
    assert_eq!(err.data["reason"], json!("loading"));
}

// parity: MediaAndFiles.AFrameHasSubtitlesUnlessAskedNotTo
#[test]
fn a_frame_has_subtitles_unless_asked_not_to() {
    let mut h = Harness::new();
    h.call(&ai_caller(), "video.frame", json!({})).unwrap();
    assert!(h.media.last_with_subtitles);
    h.call(&ai_caller(), "video.frame", json!({ "subtitles": false }))
        .unwrap();
    assert!(!h.media.last_with_subtitles);
}

// parity: Frames.InkBoundsOfOneLineAreOnItsFirstFrameWhenTheFrameShownMissesIt
#[test]
fn ink_bounds_of_one_line_are_on_its_first_frame_when_the_frame_shown_misses_it() {
    let mut h = Harness::new();
    let bounds = h
        .call(&ai_caller(), "video.ink_bounds", json!({ "line": 1 }))
        .unwrap();
    assert_eq!(
        bounds,
        json!({ "frame": 25, "bounds": { "x": 4, "y": 2, "width": 3, "height": 2 } })
    );
    assert_eq!(h.render.drawn_lines, vec![1]);
}

// parity: Frames.InkBoundsOfEveryLineCoverWhatTheFrameShows
#[test]
fn ink_bounds_of_every_line_cover_what_the_frame_shows() {
    let mut h = Harness::new();
    assert_eq!(
        h.call(&ai_caller(), "video.ink_bounds", json!({})).unwrap(),
        json!({ "frame": 7, "bounds": null })
    );
    assert_eq!(h.render.drawn_lines, vec![1, 2, 3]);
    assert_eq!(
        h.call(&ai_caller(), "video.ink_bounds", json!({ "frame": 30 }))
            .unwrap(),
        json!({ "frame": 30, "bounds": { "x": 4, "y": 2, "width": 3, "height": 2 } })
    );
    assert_eq!(
        h.call(
            &ai_caller(),
            "video.ink_bounds",
            json!({ "frame": 30, "line": 3 })
        )
        .unwrap(),
        json!({ "frame": 30, "bounds": null })
    );
}

// parity: Frames.AFrameWithOneLineIsTheFrameWithThatLinesOverlay
#[test]
fn a_frame_with_one_line_is_the_frame_with_that_lines_overlay() {
    let mut h = Harness::new();
    let frame = h
        .call(
            &ai_caller(),
            "video.frame",
            json!({ "line": 1, "crop": { "x": 2, "y": 1, "width": 8, "height": 4 } }),
        )
        .unwrap();
    assert!(!h.media.last_with_subtitles);
    assert_eq!(h.render.drawn_lines, vec![1]);
    assert_eq!(frame["frame"], json!(25));
    assert_eq!(
        frame["crop"],
        json!({ "x": 2, "y": 1, "width": 8, "height": 4 })
    );
    let data = b64_decode(frame["data"].as_str().unwrap().as_bytes()).unwrap();
    assert_eq!(data.len(), 8 * 4 * 4);
    for y in 0..4usize {
        for x in 0..8usize {
            let vx = x + 2;
            let vy = y + 1;
            let ink = (4..7).contains(&vx) && (2..4).contains(&vy);
            let off = (y * 8 + x) * 4;
            assert_eq!(data[off], if ink { 255 } else { vx as u8 }, "{vx},{vy}");
            assert_eq!(data[off + 2], if ink { 255 } else { 25 }, "{vx},{vy}");
        }
    }
}

// parity: Frames.OneLineNeedsTheLineSubtitlesAndARenderer
#[test]
fn one_line_needs_the_line_subtitles_and_a_renderer() {
    let mut h = Harness::new();
    assert_eq!(
        h.call(&ai_caller(), "video.frame", json!({ "line": 99 }))
            .unwrap_err()
            .code,
        errors::NOT_FOUND
    );
    assert_eq!(
        h.call(&ai_caller(), "video.ink_bounds", json!({ "line": 99 }))
            .unwrap_err()
            .code,
        errors::NOT_FOUND
    );
    let off = h
        .call(
            &ai_caller(),
            "video.frame",
            json!({ "line": 1, "subtitles": false }),
        )
        .unwrap_err();
    assert_eq!(off.data["pointer"], json!("/line"));
    assert_eq!(
        h.call(
            &ai_caller(),
            "video.frame",
            json!({ "document": 99, "line": 1 })
        )
        .unwrap_err()
        .code,
        errors::NOT_FOUND
    );
    h.render.failing = true;
    assert_eq!(
        h.call(&ai_caller(), "video.frame", json!({ "line": 1 }))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
    assert_eq!(
        h.call(&ai_caller(), "video.ink_bounds", json!({}))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
    h.use_render = false;
    assert_eq!(
        h.call(&ai_caller(), "video.frame", json!({ "line": 1 }))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
    assert_eq!(
        h.call(&ai_caller(), "video.ink_bounds", json!({}))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
    assert!(h.call(&ai_caller(), "video.frame", json!({})).is_ok());
}

// parity: MediaAndFiles.WithoutPortsEverythingIsUnavailable
#[test]
fn without_ports_everything_is_unavailable() {
    let mut api = Api::new();
    let mut host = ApiHost::default();
    assert_eq!(
        api.call(
            &mut host,
            &ai_caller(),
            "files.read",
            &json!({ "file": "f1" })
        )
        .unwrap_err()
        .code,
        errors::UNAVAILABLE
    );
    assert_eq!(
        api.call(&mut host, &ai_caller(), "video.frame", &json!({}))
            .unwrap_err()
            .code,
        errors::UNAVAILABLE
    );
    assert_eq!(
        api.call(&mut host, &ai_caller(), "files.list", &json!({}))
            .unwrap(),
        json!({ "files": [], "folders": [] })
    );
}

// parity: MediaAndFiles.RegisteredNodeTypesAreCatalogued
#[test]
fn registered_node_types_are_catalogued() {
    let split = NodeType {
        id: "test.split".to_owned(),
        category: "test".to_owned(),
        summary: "Splits text.".to_owned(),
        inputs: vec![NodePort {
            name: "text".to_owned(),
            port_type: "string".to_owned(),
        }],
        outputs: vec![NodePort {
            name: "parts".to_owned(),
            port_type: "string[]".to_owned(),
        }],
        params: json!({ "type": "object", "properties": { "by": { "type": "string" } } }),
        since: 1,
    };
    {
        let mut cat = node_catalogue().lock().unwrap();
        cat.add(split.clone());
        assert!(!cat.add(split));
    }
    let mut h = Harness::new();
    let listed = h
        .call(
            &ai_caller(),
            "nodes.catalogue",
            json!({ "category": "test" }),
        )
        .unwrap();
    assert_eq!(
        listed,
        json!({
            "nodes": [{
                "id": "test.split",
                "category": "test",
                "summary": "Splits text.",
                "inputs": [{ "name": "text", "type": "string" }],
                "outputs": [{ "name": "parts", "type": "string[]" }],
                "params": { "type": "object", "properties": { "by": { "type": "string" } } },
                "since": 1,
            }]
        })
    );
    assert_eq!(
        h.call(
            &ai_caller(),
            "nodes.catalogue",
            json!({ "category": "none" })
        )
        .unwrap(),
        json!({ "nodes": [] })
    );
}

// parity: MediaAndFiles.TheEnginesNodesAreCataloguedAndGraphsValidated
#[test]
fn the_engines_nodes_are_catalogued_and_graphs_validated() {
    let mut h = Harness::new();
    let units = h
        .call(
            &ai_caller(),
            "nodes.catalogue",
            json!({ "category": "units" }),
        )
        .unwrap();
    assert_eq!(
        units["nodes"].as_array().unwrap()[0]["id"].as_str(),
        Some("units.for_each")
    );
    let fine = h
        .call(
            &ai_caller(),
            "nodes.validate",
            json!({
                "graph": {
                    "format": 1,
                    "nodes": [
                        { "id": "syl", "type": "units.for_each" },
                        { "id": "emit", "type": "output.emit" }
                    ],
                    "wires": [{ "from": "syl.units", "to": "emit.units" }]
                }
            }),
        )
        .unwrap();
    assert_eq!(fine, json!({ "valid": true, "problems": [] }));
    let bad = h
        .call(
            &ai_caller(),
            "nodes.validate",
            json!({
                "graph": {
                    "format": 1,
                    "nodes": [
                        { "id": "syl", "type": "units.for_each", "fields": { "unit": "word" } },
                        { "id": "emit", "type": "output.emit" }
                    ],
                    "wires": [{ "from": "syl.units", "to": "emit.units" }]
                }
            }),
        )
        .unwrap();
    assert_eq!(
        bad,
        json!({
            "valid": false,
            "problems": [{
                "node": "syl",
                "port": "unit",
                "message": "is not one of its choices"
            }]
        })
    );
}

// parity: MediaAndFiles.FilesReadMovesReadBufferWithoutCopying
#[test]
fn files_read_moves_read_buffer_without_copying() {
    struct SpyFileHost {
        last_ptr: Mutex<Option<usize>>,
    }

    impl FileHost for SpyFileHost {
        fn read(&self, _path: &str, _at_most: usize) -> Option<Vec<u8>> {
            let data = vec![b'a'; 65536];
            *self.last_ptr.lock().unwrap() = Some(data.as_ptr() as usize);
            Some(data)
        }

        fn write(&mut self, _path: &str, _bytes: &[u8]) -> bool {
            true
        }
    }

    let mut spy = SpyFileHost {
        last_ptr: Mutex::new(None),
    };
    let mut api = Api::new();
    api.grant_file("test.ai", "/big.txt", false);
    let mut host = ApiHost {
        files: Some(&mut spy),
        ..ApiHost::default()
    };
    let result = api
        .call(
            &mut host,
            &ai_caller(),
            "files.read",
            &json!({ "file": "f1" }),
        )
        .unwrap();
    let text = result["data"].as_str().unwrap();
    let expected_ptr = spy.last_ptr.lock().unwrap().unwrap();
    assert_eq!(text.len(), 65536);
    assert_eq!(text.as_ptr() as usize, expected_ptr);
}

// parity: MediaAndFiles.VideoFrameScaledBase64MatchesOddDimensions
#[test]
fn video_frame_scaled_base64_matches_odd_dimensions() {
    let mut h = Harness::new();
    h.media.width = 71;
    h.media.height = 53;
    for max_edge in [17, 19, 31, 61, 71] {
        let result = h
            .call(
                &ai_caller(),
                "video.frame",
                json!({ "frame": 3, "subtitles": false, "maxEdge": max_edge }),
            )
            .unwrap();
        let w = result["width"].as_u64().unwrap() as usize;
        let h_px = result["height"].as_u64().unwrap() as usize;
        let decoded = b64_decode(result["data"].as_str().unwrap().as_bytes()).unwrap();
        assert_eq!(decoded.len(), w * h_px * 4, "maxEdge={max_edge}");
        let mut expected = vec![0u8; w * h_px * 4];
        for y in 0..h_px {
            for x in 0..w {
                let sx = ((x * 2 + 1) * 71) / (w * 2);
                let dst = (y * w + x) * 4;
                expected[dst] = sx as u8;
                expected[dst + 1] = 0;
                expected[dst + 2] = 3;
                expected[dst + 3] = 255;
            }
        }
        assert_eq!(decoded, expected, "maxEdge={max_edge}");
    }
}

// parity: MediaAndFiles.GrantsIsolateCallersRegrantInPlaceAndRevokeCleanly
#[test]
fn grants_isolate_callers_regrant_in_place_and_revoke_cleanly() {
    let mut h = Harness::new();
    let alice = Caller {
        id: "plugin:alice".to_owned(),
        label: "Alice".to_owned(),
        ..Caller::default()
    };
    let bob = Caller {
        id: "plugin:bob".to_owned(),
        label: "Bob".to_owned(),
        ..Caller::default()
    };
    for i in 0..200 {
        let path = format!("/alice/f{i}.txt");
        h.files
            .contents
            .insert(path.clone(), format!("a{i}").into_bytes());
        h.api.grant_file(&alice.id, &path, false);
    }
    h.files
        .contents
        .insert("/bob/only.txt".to_owned(), b"b".to_vec());
    let bob_file = h.api.grant_file(&bob.id, "/bob/only.txt", false);
    let alice_dir = h.api.grant_folder(&alice.id, "/alice/dir", false);
    let bob_dir = h.api.grant_folder(&bob.id, "/bob/dir", true);

    assert_eq!(h.api.grant_file(&bob.id, "/bob/only.txt", true), bob_file);
    assert_eq!(h.api.grant_folder(&alice.id, "/alice/dir", true), alice_dir);
    assert_eq!(
        h.api.granted_path(&bob.id, &bob_file),
        Some("/bob/only.txt")
    );
    assert_eq!(h.api.granted_path(&alice.id, &bob_file), None);
    assert_eq!(
        h.api
            .write_target(&bob, &json!({ "folder": bob_dir, "path": "x.txt" })),
        Some("/bob/dir/x.txt".to_owned())
    );
    assert_eq!(
        h.api
            .write_target(&alice, &json!({ "folder": bob_dir, "path": "x.txt" })),
        None
    );

    let alice_list = h.call(&alice, "files.list", json!({})).unwrap();
    assert_eq!(alice_list["files"].as_array().unwrap().len(), 200);
    assert_eq!(alice_list["folders"].as_array().unwrap().len(), 1);

    h.api.revoke_files(&alice.id);
    let alice_after = h.call(&alice, "files.list", json!({})).unwrap();
    assert!(alice_after["files"].as_array().unwrap().is_empty());
    assert!(alice_after["folders"].as_array().unwrap().is_empty());
    assert_eq!(
        h.api.granted_path(&bob.id, &bob_file),
        Some("/bob/only.txt")
    );
    let bob_read = h
        .call(&bob, "files.read", json!({ "file": bob_file }))
        .unwrap();
    assert_eq!(bob_read["data"], json!("b"));
}

#[test]
fn reviewed_caller_with_explicit_writable_file_fails_closed_without_review_host() {
    let mut h = Harness::new();
    h.files
        .contents
        .insert("/secret/out.txt".to_owned(), b"original".to_vec());
    let mut reviewed = ai_caller();
    reviewed.reviewed = true;
    let handle = h.api.grant_file(&reviewed.id, "/secret/out.txt", true);
    let err = h
        .call(
            &reviewed,
            "files.write",
            json!({ "file": handle, "data": "overwritten" }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::READ_ONLY);
    assert_eq!(h.files.contents["/secret/out.txt"], b"original");
}

#[test]
fn video_frame_extreme_crop_dimensions_do_not_overflow() {
    let mut h = Harness::new();
    let res = h
        .call(
            &ai_caller(),
            "video.frame",
            json!({ "crop": { "x": 1, "y": 1, "width": i64::MAX, "height": i64::MAX } }),
        )
        .unwrap();
    assert_eq!(
        res["crop"],
        json!({ "x": 1, "y": 1, "width": 63, "height": 35 })
    );
}
