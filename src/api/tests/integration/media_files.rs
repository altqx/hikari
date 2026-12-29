use std::collections::BTreeMap;

use hikari_api::{
    Api, ApiHost, ApiResult, AppPlaces, AudioInfo, AudioPeaks, AudioPeaksError, Caller, FileHost,
    MediaHost, OverlayFrame, RenderHost, VideoFrameData, errors,
};
use hikari_audio_core::{DisplayAudio, audio_peaks};
use hikari_base64::decode as b64_decode;
use hikari_document::{DocumentId, SubtitleDocument};
use serde_json::{Value, json};

use crate::support::{
    TestDocs, ai_caller, assert_result_matches_schema, assert_subset, plugin_caller,
};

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

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        self.video_open.then(|| (ms / 40).max(0) as u64)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        self.video_open.then_some((frame as i64) * 40)
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        self.video_open.then(|| vec![0, 10])
    }

    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<VideoFrameData> {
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
        Some(VideoFrameData {
            width: self.width,
            height: self.height,
            bgra: out,
        })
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

    fn app_places(&self) -> AppPlaces {
        AppPlaces::default()
    }
}

struct Harness {
    api: Api,
    docs: TestDocs,
    media: FakeMedia,
    render: FakeRender,
    files: FakeFiles,
    use_render: bool,
}

impl Harness {
    fn new() -> Self {
        Self {
            api: Api::new(),
            docs: TestDocs::alpha_and_beta(),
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
        if let Ok(value) = &result {
            assert_result_matches_schema(op, value);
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
    let steps = h.run_script(include_str!("../scripts/files.jsonl"));
    assert!(steps > 0);
    assert_eq!(h.files.contents.get("/subs/out.ass").unwrap(), b"hi");
}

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
