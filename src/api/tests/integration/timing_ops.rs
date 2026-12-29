use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use hikari_api::{
    AiReviewHost, AlignHost, AlignRequest, AlignResult, AlignedWord, Api, ApiHost, AudioInfo,
    AudioPeaks, AudioPeaksError, Caller, DocumentHost, MediaHost, StagedFile, VideoFrameData,
    WorkspaceDocument, errors,
};
use hikari_ass::{load_ass, load_srt};
use hikari_audio_core::{DisplayAudio, SharedAudioPeaks, ram_audio_store};
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::{AudioPeaksError as SeamPeaksError, AudioPeaksPort as _};
use hikari_subtitle::LineId;
use serde_json::json;

struct TestDocs {
    active: Option<DocumentId>,
    sessions: HashMap<DocumentId, DocumentSession>,
    committed: usize,
}

impl TestDocs {
    fn from_ass(script: &str) -> Self {
        Self::from_document(SubtitleDocument::new(load_ass(script.as_bytes()).document))
    }

    fn from_document(document: SubtitleDocument) -> Self {
        let id = DocumentId(1);
        let mut sessions = HashMap::new();
        sessions.insert(id, DocumentSession::new(document, false));
        Self {
            active: Some(id),
            sessions,
            committed: 0,
        }
    }

    fn session_ref(&self) -> &DocumentSession {
        self.sessions.get(&DocumentId(1)).unwrap()
    }

    fn session_mut_ref(&mut self) -> &mut DocumentSession {
        self.sessions.get_mut(&DocumentId(1)).unwrap()
    }

    fn line_times(&self) -> Vec<(u64, i64, i64)> {
        self.session_ref()
            .document()
            .lines()
            .map(|l| {
                (
                    l.id.0,
                    l.start.value.microseconds() / 1000,
                    l.end.value.microseconds() / 1000,
                )
            })
            .collect()
    }
}

impl DocumentHost for TestDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.sessions
            .keys()
            .map(|&id| WorkspaceDocument {
                id,
                title: "test.ass".to_owned(),
                path: Some("/tmp/test.ass".to_owned()),
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.active
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.sessions.get_mut(&document) else {
            return false;
        };
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, _document: DocumentId) {
        self.committed += 1;
    }
}

#[derive(Default)]
struct TestReview {
    edits: Vec<(DocumentId, String, ContentId, u64)>,
}

impl AiReviewHost for TestReview {
    fn stage_file(&mut self, _file: StagedFile<'_>) {}

    fn staged(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }

    fn record_document_edit(
        &mut self,
        document: DocumentId,
        _caller_id: &str,
        _caller_label: &str,
        name: &str,
        _before: &SubtitleDocument,
        previous: ContentId,
        session: &DocumentSession,
    ) {
        self.edits
            .push((document, name.to_owned(), previous, session.revision()));
    }
}

struct TestMedia {
    video_open: bool,
    fps_ms: i64,
    keyframes: Vec<i64>,
    scene_cuts: BTreeSet<i64>,
    audio: Option<Arc<SharedAudioPeaks>>,
}

impl Default for TestMedia {
    fn default() -> Self {
        Self {
            video_open: true,
            fps_ms: 40,
            keyframes: vec![0, 25, 50, 75, 100],
            scene_cuts: BTreeSet::new(),
            audio: None,
        }
    }
}

impl MediaHost for TestMedia {
    fn video_open(&self) -> bool {
        self.video_open
    }

    fn video_size(&self) -> (u32, u32) {
        (1920, 1080)
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        Some((frame as i64) * self.fps_ms)
    }

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        Some((ms.max(0) / self.fps_ms) as u64)
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        self.video_open.then(|| self.keyframes.clone())
    }

    fn keyframe_type(&self, frame: i64) -> &'static str {
        if self.scene_cuts.contains(&frame) {
            "scene_cut"
        } else {
            "keyframe"
        }
    }

    fn frame_bgra(&mut self, _frame: u64, _with_subtitles: bool) -> Option<VideoFrameData> {
        None
    }

    fn audio_open(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|a| !matches!(a.peaks(0, 0, 1), Err(SeamPeaksError::NoAudio)))
    }

    fn audio_info(&self) -> Option<AudioInfo> {
        let audio = self.audio.as_ref()?.audio()?;
        let rate = i64::from(audio.sample_rate());
        (rate > 0).then(|| AudioInfo {
            ready: audio.finished(),
            duration_ms: audio.sample_count() * 1000 / rate,
            sample_rate: rate,
            channels: audio.channels(),
        })
    }

    fn audio_peaks(
        &self,
        start_ms: i64,
        end_ms: i64,
        buckets: usize,
    ) -> Result<AudioPeaks, AudioPeaksError> {
        let audio = self.audio.as_ref().ok_or(AudioPeaksError::Unavailable)?;
        audio
            .peaks(start_ms, end_ms, buckets)
            .map(|p| AudioPeaks {
                min: p.min,
                max: p.max,
            })
            .map_err(|e| match e {
                SeamPeaksError::NoAudio => AudioPeaksError::Unavailable,
                SeamPeaksError::Loading | SeamPeaksError::TooLongWhileLoading => {
                    AudioPeaksError::Loading
                }
            })
    }
}

struct TestAligner {
    programs: Vec<String>,
    result: AlignResult,
    seen: Vec<AlignRequest>,
}

impl AlignHost for TestAligner {
    fn available_programs(&self) -> Vec<String> {
        self.programs.clone()
    }

    fn align(&mut self, request: &AlignRequest) -> AlignResult {
        self.seen.push(request.clone());
        self.result.clone()
    }
}

fn reviewed_caller() -> Caller {
    Caller {
        id: "ai:test".to_owned(),
        label: "AI".to_owned(),
        reviewed: true,
        ..Caller::default()
    }
}

fn synthetic_audio(
    rate: i32,
    duration_ms: i64,
    active_spans: &[(i64, i64, i16)],
) -> Arc<SharedAudioPeaks> {
    let total_samples = (duration_ms * i64::from(rate) / 1000) as usize;
    let mut pcm = vec![0i16; total_samples];
    for &(start_ms, end_ms, amp) in active_spans {
        let s0 = ((start_ms * i64::from(rate)) / 1000).clamp(0, total_samples as i64) as usize;
        let s1 = ((end_ms * i64::from(rate)) / 1000).clamp(0, total_samples as i64) as usize;
        for (idx, sample) in pcm[s0..s1].iter_mut().enumerate() {
            *sample = if idx % 2 == 0 { amp } else { -amp };
        }
    }
    let display = Arc::new(DisplayAudio::new(
        rate,
        total_samples as i64,
        Some(ram_audio_store(1)),
    ));
    assert!(display.append_frames(&pcm, total_samples as i64, 1));
    display.finish();
    Arc::new(SharedAudioPeaks::with_audio(display))
}

#[test]
fn video_keyframes_and_audio_peaks_windowing_details_and_db_invariants() {
    let mut api = Api::new();
    let caller = reviewed_caller();
    let audio = synthetic_audio(16_000, 2_000, &[(1_100, 2_000, 16_384)]);
    let mut media = TestMedia {
        video_open: true,
        fps_ms: 40,
        keyframes: vec![0, 10, 25, 40, 50],
        scene_cuts: BTreeSet::from([25]),
        audio: Some(audio),
    };
    let mut host = ApiHost {
        media: Some(&mut media),
        ..ApiHost::default()
    };

    let legacy_kf = api
        .call(
            &mut host,
            &caller,
            "video.keyframes",
            &json!({ "from": 400, "to": 1600 }),
        )
        .unwrap();
    assert_eq!(
        legacy_kf,
        json!({
            "keyframes": [
                { "frame": 10, "time": 400 },
                { "frame": 25, "time": 1000 },
                { "frame": 40, "time": 1600 },
            ],
            "total": 3,
        })
    );

    let detailed_kf = api
        .call(
            &mut host,
            &caller,
            "video.keyframes",
            &json!({ "startMs": 0, "endMs": 2000, "limit": 3 }),
        )
        .unwrap();
    assert_eq!(detailed_kf["total"], json!(5));
    assert_eq!(detailed_kf["keyframes"].as_array().unwrap().len(), 3);
    assert_eq!(detailed_kf["keyframes"][2]["frame"], json!(25));
    assert_eq!(detailed_kf["keyframes"][2]["ptsMs"], json!(1000));
    assert_eq!(detailed_kf["keyframes"][2]["type"], json!("scene_cut"));
    assert_eq!(detailed_kf["keyframes"][0]["type"], json!("keyframe"));

    let legacy_peaks = api
        .call(
            &mut host,
            &caller,
            "audio.peaks",
            &json!({ "start": 0, "end": 2000, "buckets": 2 }),
        )
        .unwrap();
    assert!(legacy_peaks.get("peakDb").is_none());
    assert_eq!(legacy_peaks["min"], json!([0, -16384]));
    assert_eq!(legacy_peaks["max"], json!([0, 16384]));

    let db_peaks = api
        .call(
            &mut host,
            &caller,
            "audio.peaks",
            &json!({ "startMs": 0, "endMs": 2000, "buckets": 2, "includeDb": true }),
        )
        .unwrap();
    let peak_db = db_peaks["peakDb"].as_array().unwrap();
    let rms_db = db_peaks["rmsDb"].as_array().unwrap();
    assert_eq!(peak_db[0].as_f64().unwrap(), -96.0);
    assert_eq!(rms_db[0].as_f64().unwrap(), -96.0);
    assert!((peak_db[1].as_f64().unwrap() - (-6.02)).abs() < 0.05);
    assert!(rms_db[1].as_f64().unwrap() <= peak_db[1].as_f64().unwrap());

    let bad = api
        .call(
            &mut host,
            &caller,
            "audio.peaks",
            &json!({ "startMs": 500, "endMs": 500 }),
        )
        .unwrap_err();
    assert_eq!(bad.code, errors::INVALID_PARAMS);
    assert_eq!(bad.data["pointer"], json!("/endMs"));
}

#[test]
fn audio_silence_segments_detects_speech_silence_and_enforces_thresholds() {
    let mut api = Api::new();
    let caller = reviewed_caller();
    let audio = synthetic_audio(
        16_000,
        6_000,
        &[
            (1_000, 2_200, 16_000),
            (2_350, 3_200, 16_000),
            (4_500, 4_560, 16_000),
        ],
    );
    let mut media = TestMedia {
        audio: Some(audio),
        ..TestMedia::default()
    };
    let mut host = ApiHost {
        media: Some(&mut media),
        ..ApiHost::default()
    };

    let bridged = api
        .call(
            &mut host,
            &caller,
            "audio.silence_segments",
            &json!({
                "startMs": 0,
                "endMs": 6000,
                "thresholdDb": -30.0,
                "minSilenceMs": 300,
                "minSpeechMs": 100,
                "windowMs": 20,
            }),
        )
        .unwrap();
    let segs = bridged["segments"].as_array().unwrap();
    assert_eq!(segs.len(), 3, "segments={segs:?}");
    assert_eq!(segs[0]["kind"], json!("silence"));
    assert_eq!(segs[0]["startMs"], json!(0));
    assert!((segs[0]["endMs"].as_i64().unwrap() - 1000).abs() <= 20);
    assert_eq!(segs[1]["kind"], json!("speech"));
    assert!((segs[1]["startMs"].as_i64().unwrap() - 1000).abs() <= 20);
    assert!((segs[1]["endMs"].as_i64().unwrap() - 3200).abs() <= 20);
    assert_eq!(segs[2]["kind"], json!("silence"));
    assert_eq!(segs[2]["endMs"], json!(6000));

    let split_speech = api
        .call(
            &mut host,
            &caller,
            "audio.silence_segments",
            &json!({
                "startMs": 0,
                "endMs": 6000,
                "thresholdDb": -30.0,
                "minSilenceMs": 100,
                "minSpeechMs": 100,
                "windowMs": 20,
                "kind": "speech",
                "limit": 1,
            }),
        )
        .unwrap();
    assert_eq!(split_speech["total"], json!(2));
    assert_eq!(split_speech["truncated"], json!(true));
    assert_eq!(split_speech["segments"].as_array().unwrap().len(), 1);

    let boundary_audio = synthetic_audio(16_000, 1_000, &[(100, 900, 16_000)]);
    let mut boundary_media = TestMedia {
        audio: Some(boundary_audio),
        ..TestMedia::default()
    };
    let mut boundary_host = ApiHost {
        media: Some(&mut boundary_media),
        ..ApiHost::default()
    };
    let boundary = api
        .call(
            &mut boundary_host,
            &caller,
            "audio.silence_segments",
            &json!({
                "startMs": 0,
                "endMs": 1000,
                "thresholdDb": -30.0,
                "minSilenceMs": 300,
                "minSpeechMs": 100,
                "windowMs": 20,
            }),
        )
        .unwrap();
    let bsegs = boundary["segments"].as_array().unwrap();
    assert_eq!(bsegs.len(), 3, "boundary={bsegs:?}");
    assert_eq!(bsegs[0]["kind"], json!("silence"));
    assert_eq!(bsegs[1]["kind"], json!("speech"));
    assert_eq!(bsegs[2]["kind"], json!("silence"));

    media.audio = None;
    let mut no_audio_host = ApiHost {
        media: Some(&mut media),
        ..ApiHost::default()
    };
    let err = api
        .call(
            &mut no_audio_host,
            &caller,
            "audio.silence_segments",
            &json!({}),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::UNAVAILABLE);
}

#[test]
fn timing_snap_to_keyframes_dry_run_thresholds_atomic_undo_and_ai_review() {
    let script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.12,0:00:02.92,Default,,0,0,0,,Line one
Dialogue: 0,0:00:03.10,0:00:04.88,Default,,0,0,0,,Line two
Dialogue: 0,0:00:01.12,0:00:02.92,Sign,,0,0,0,,Sign line
Comment: 0,0:00:01.12,0:00:02.92,Default,,0,0,0,,Comment line
";
    let mut api = Api::new();
    let caller = reviewed_caller();
    let mut docs = TestDocs::from_ass(script);
    let mut review = TestReview::default();
    let mut media = TestMedia {
        fps_ms: 40,
        keyframes: vec![0, 25, 75, 125],
        ..TestMedia::default()
    };
    let initial_times = docs.line_times();
    let initial_rev = docs.session_ref().revision();

    let mut host = ApiHost {
        documents: Some(&mut docs),
        media: Some(&mut media),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let preview = api
        .call(
            &mut host,
            &caller,
            "timing.snap_to_keyframes",
            &json!({
                "styles": ["Default"],
                "maxSnapMs": 200,
                "dryRun": true,
            }),
        )
        .unwrap();
    assert_eq!(preview["dryRun"], json!(true));
    assert_eq!(preview["changed"], json!(true));
    assert_eq!(preview["scannedCount"], json!(2));
    assert_eq!(preview["affectedCount"], json!(2));
    assert_eq!(preview["revision"], json!(initial_rev));
    assert_eq!(preview["changes"][0]["afterStartMs"], json!(1000));
    assert_eq!(preview["changes"][0]["afterEndMs"], json!(3000));
    assert_eq!(preview["changes"][0]["startKeyframe"], json!(25));
    assert_eq!(preview["changes"][0]["endKeyframe"], json!(75));

    assert_eq!(
        host.documents
            .as_deref()
            .unwrap()
            .session(DocumentId(1))
            .unwrap()
            .revision(),
        initial_rev
    );
    assert!(host.review.is_some());

    let stale = api
        .call(
            &mut host,
            &caller,
            "timing.snap_to_keyframes",
            &json!({ "revision": initial_rev + 99, "styles": ["Default"], "maxSnapMs": 200 }),
        )
        .unwrap_err();
    assert_eq!(stale.code, errors::STALE_REVISION);

    let applied = api
        .call(
            &mut host,
            &caller,
            "timing.snap_to_keyframes",
            &json!({
                "revision": initial_rev,
                "styles": ["Default"],
                "maxSnapMs": 200,
                "name": "Snap dialogue to cuts",
            }),
        )
        .unwrap();
    assert_eq!(applied["dryRun"], json!(false));
    assert_eq!(applied["changed"], json!(true));
    assert_eq!(applied["affectedCount"], json!(2));
    assert_eq!(applied["snappedStarts"], json!(2));
    assert_eq!(applied["snappedEnds"], json!(2));
    assert!(applied["revision"].as_u64().unwrap() > initial_rev);

    let after = docs.line_times();
    assert_eq!(after[0], (1, 1000, 3000));
    assert_eq!(after[1], (2, 3000, 5000));
    assert_eq!(after[2], initial_times[2]);
    assert_eq!(after[3], initial_times[3]);

    assert_eq!(review.edits.len(), 1);
    assert_eq!(review.edits[0].1, "Snap dialogue to cuts");
    assert!(docs.session_mut_ref().undo());
    assert_eq!(docs.line_times(), initial_times);
}

#[test]
fn timing_fix_overlaps_strategies_filters_and_atomic_undo() {
    let script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Sign,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.40,Default,,0,0,0,,First
Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Second
Dialogue: 0,0:00:02.10,0:00:04.00,Default,,0,0,0,,Dual speaker long overlap
Dialogue: 1,0:00:01.50,0:00:03.50,Sign,,0,0,0,,Overlay on layer 1
";
    let mut api = Api::new();
    let caller = reviewed_caller();

    for (strategy, expected_first, expected_second) in [
        ("trim_previous", (1000, 1950), (2000, 4000)),
        ("trim_next", (1000, 2400), (2450, 4000)),
        ("midpoint", (1000, 2170), (2220, 4000)),
        ("shift_next", (1000, 2400), (2450, 4450)),
    ] {
        let mut docs = TestDocs::from_ass(script);
        let mut review = TestReview::default();
        let before = docs.line_times();
        let mut host = ApiHost {
            documents: Some(&mut docs),
            review: Some(&mut review),
            ..ApiHost::default()
        };
        let res = api
            .call(
                &mut host,
                &caller,
                "timing.fix_overlaps",
                &json!({
                    "strategy": strategy,
                    "minGapMs": 50,
                    "maxOverlapMs": 500,
                    "sameLayerOnly": true,
                }),
            )
            .unwrap();
        assert_eq!(res["overlapsFound"], json!(2), "strategy={strategy}");
        assert_eq!(res["overlapsFixed"], json!(1), "strategy={strategy}");
        assert_eq!(res["overlapsSkipped"], json!(1), "strategy={strategy}");

        let times = docs.line_times();
        assert_eq!(
            (times[0].1, times[0].2),
            expected_first,
            "strategy={strategy}"
        );
        assert_eq!(
            (times[1].1, times[1].2),
            expected_second,
            "strategy={strategy}"
        );
        assert_eq!(times[2], before[2], "long overlap preserved for {strategy}");
        assert_eq!(times[3], before[3], "layer 1 sign preserved for {strategy}");
        assert_eq!(review.edits.len(), 1);
        assert!(docs.session_mut_ref().undo());
        assert_eq!(docs.line_times(), before);
    }

    let zero_script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Prev
Dialogue: 0,0:00:01.50,0:00:01.50,Default,,0,0,0,,Zero
";
    for strategy in ["trim_next", "midpoint"] {
        let mut docs = TestDocs::from_ass(zero_script);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.fix_overlaps",
            &json!({ "strategy": strategy }),
        )
        .unwrap();
        let times = docs.line_times();
        assert!(
            times[1].1 >= 1500,
            "zero-duration line moved earlier under {strategy}: {times:?}"
        );
    }

    let overlapping_srt = b"1\n00:00:01,234 --> 00:00:02,014\nPrev\n\n\
2\n00:00:02,005 --> 00:00:03,007\nNext\n\n";
    for (strategy, expected) in [
        ("trim_previous", [(1, 1234, 2000), (2, 2005, 3007)]),
        ("trim_next", [(1, 1234, 2014), (2, 2020, 3007)]),
        ("shift_next", [(1, 1234, 2014), (2, 2020, 3020)]),
    ] {
        let srt = load_srt(overlapping_srt);
        let mut docs = TestDocs::from_document(SubtitleDocument::new(srt.document));
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.fix_overlaps",
            &json!({ "strategy": strategy }),
        )
        .unwrap();
        assert_eq!(docs.line_times(), expected, "strategy={strategy}");
    }
}

#[test]
fn timing_apply_lead_gap_closing_tag_times_and_atomic_undo() {
    let script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\t(0,500,\\alpha&H00&)}One
Dialogue: 0,0:00:02.10,0:00:03.00,Default,,0,0,0,,Two
Dialogue: 0,0:00:03.30,0:00:04.00,Default,,0,0,0,,Three
";
    let mut api = Api::new();
    let caller = reviewed_caller();
    let mut docs = TestDocs::from_ass(script);
    let mut review = TestReview::default();
    let before = docs.line_times();

    let mut host = ApiHost {
        documents: Some(&mut docs),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let empty_err = api
        .call(&mut host, &caller, "timing.apply_lead", &json!({}))
        .unwrap_err();
    assert_eq!(empty_err.code, errors::INVALID_PARAMS);

    let res = api
        .call(
            &mut host,
            &caller,
            "timing.apply_lead",
            &json!({
                "leadInMs": 100,
                "leadOutMs": 100,
                "minGapMs": 20,
                "maxGapCloseMs": 250,
                "shiftTagTimes": true,
            }),
        )
        .unwrap();
    assert_eq!(res["changed"], json!(true));
    assert_eq!(res["affectedCount"], json!(3));

    let times = docs.line_times();
    assert_eq!(times[0], (1, 900, 2040));
    assert_eq!(times[1].1, 2060);
    assert_eq!(times[1].2, 3180);
    assert_eq!(times[2], (3, 3200, 4100));

    let text1 =
        String::from_utf8_lossy(&docs.session_ref().document().line(LineId(1)).unwrap().text)
            .into_owned();
    assert_eq!(text1, r"{\t(100,600,\alpha&H00&)}One");

    assert_eq!(review.edits.len(), 1);
    assert!(docs.session_mut_ref().undo());
    assert_eq!(docs.line_times(), before);
    let undone_text1 =
        String::from_utf8_lossy(&docs.session_ref().document().line(LineId(1)).unwrap().text)
            .into_owned();
    assert_eq!(undone_text1, r"{\t(0,500,\alpha&H00&)}One");

    let asym_script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,First
Dialogue: 0,0:00:02.10,0:00:03.00,Default,,0,0,0,,Second
";
    {
        let mut docs = TestDocs::from_ass(asym_script);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.apply_lead",
            &json!({ "leadOutMs": 200, "leadInMs": 20, "minGapMs": 0 }),
        )
        .unwrap();
        let times = docs.line_times();
        assert_eq!(times[0], (1, 980, 2080));
        assert_eq!(times[1], (2, 2080, 3200));
    }
    {
        let mut docs = TestDocs::from_ass(asym_script);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.apply_lead",
            &json!({ "leadOutMs": 20, "leadInMs": 200, "minGapMs": 0 }),
        )
        .unwrap();
        let times = docs.line_times();
        assert_eq!(times[0], (1, 800, 2020));
        assert_eq!(times[1], (2, 2020, 3020));
    }
    {
        let mut docs = TestDocs::from_ass(asym_script);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.apply_lead",
            &json!({ "lines": [1], "maxGapCloseMs": 250 }),
        )
        .unwrap();
        assert_eq!(docs.line_times(), [(1, 1000, 2100), (2, 2100, 3000)]);
    }
    {
        let srt = load_srt(b"1\n00:00:01,234 --> 00:00:02,005\nFirst\n\n");
        let mut docs = TestDocs::from_document(SubtitleDocument::new(srt.document));
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.apply_lead",
            &json!({ "leadOutMs": 100 }),
        )
        .unwrap();
        assert_eq!(docs.line_times(), [(1, 1234, 2100)]);
    }

    let subset_script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Unselected prev
Dialogue: 0,0:00:01.05,0:00:02.00,Default,,0,0,0,,Selected mid
Dialogue: 0,0:00:02.05,0:00:03.00,Default,,0,0,0,,Unselected next
";
    {
        let mut docs = TestDocs::from_ass(subset_script);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        api.call(
            &mut host,
            &caller,
            "timing.apply_lead",
            &json!({ "lines": [2], "leadInMs": 100, "leadOutMs": 100, "minGapMs": 20, "preventOverlaps": true }),
        )
        .unwrap();
        let times = docs.line_times();
        assert_eq!(times[0], (1, 0, 1000));
        assert_eq!(times[1], (2, 1020, 2030));
        assert_eq!(times[2], (3, 2050, 3000));
    }
}

#[test]
fn align_run_unavailable_validation_dry_run_and_atomic_commit() {
    let script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello world
Dialogue: 0,0:00:03.00,0:00:05.00,Default,,0,0,0,,{\\i1}Good night{\\i0}
";
    let mut api = Api::new();
    let caller = reviewed_caller();
    let mut docs = TestDocs::from_ass(script);
    let mut review = TestReview::default();
    let before = docs.line_times();

    {
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        let err = api
            .call(
                &mut host,
                &caller,
                "align.run",
                &json!({ "program": "auto" }),
            )
            .unwrap_err();
        assert_eq!(err.code, errors::UNAVAILABLE);
        assert_eq!(err.data["reason"], json!("missing"));
    }

    let mut aligner = TestAligner {
        programs: vec!["whisperx".to_owned()],
        result: AlignResult {
            outcome: "aligned".to_owned(),
            message: String::new(),
            words: vec![
                AlignedWord {
                    text: "Hello".to_owned(),
                    start_ms: 1120,
                    end_ms: 1500,
                },
                AlignedWord {
                    text: "world".to_owned(),
                    start_ms: 1540,
                    end_ms: 2180,
                },
                AlignedWord {
                    text: "Good".to_owned(),
                    start_ms: 3220,
                    end_ms: 3600,
                },
                AlignedWord {
                    text: "night".to_owned(),
                    start_ms: 3650,
                    end_ms: 4480,
                },
            ],
        },
        seen: Vec::new(),
    };

    let mut host = ApiHost {
        documents: Some(&mut docs),
        align: Some(&mut aligner),
        review: Some(&mut review),
        ..ApiHost::default()
    };

    let bad_flag = api
        .call(
            &mut host,
            &caller,
            "align.run",
            &json!({ "program": "whisperx", "language": "--exec" }),
        )
        .unwrap_err();
    assert_eq!(bad_flag.code, errors::INVALID_PARAMS);

    let bad_mfa = api
        .call(
            &mut host,
            &caller,
            "align.run",
            &json!({ "program": "mfa" }),
        )
        .unwrap_err();
    assert_eq!(bad_mfa.code, errors::INVALID_PARAMS);

    let preview = api
        .call(
            &mut host,
            &caller,
            "align.run",
            &json!({ "program": "auto", "language": "en", "paddingMs": 20, "dryRun": true }),
        )
        .unwrap();
    assert_eq!(preview["program"], json!("whisperx"));
    assert_eq!(preview["dryRun"], json!(true));
    assert_eq!(preview["changed"], json!(true));
    assert_eq!(preview["words"].as_array().unwrap().len(), 4);
    assert_eq!(preview["changes"][0]["afterStartMs"], json!(1100));
    assert_eq!(preview["changes"][0]["afterEndMs"], json!(2200));
    assert_eq!(preview["changes"][1]["afterStartMs"], json!(3200));
    assert_eq!(preview["changes"][1]["afterEndMs"], json!(4500));

    let applied = api
        .call(
            &mut host,
            &caller,
            "align.run",
            &json!({ "program": "auto", "language": "en", "paddingMs": 20 }),
        )
        .unwrap();
    assert_eq!(applied["dryRun"], json!(false));
    assert_eq!(applied["changed"], json!(true));
    assert_eq!(applied["affectedCount"], json!(2));

    assert_eq!(aligner.seen.len(), 2);
    assert_eq!(aligner.seen[0].text, "Hello world\nGood night");
    assert_eq!(docs.line_times(), vec![(1, 1100, 2200), (2, 3200, 4500)]);
    assert_eq!(review.edits.len(), 1);
    assert!(docs.session_mut_ref().undo());
    assert_eq!(docs.line_times(), before);

    let sparse_script = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.50,0:00:01.00,Default,,0,0,0,,Alpha
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Beta {tail
Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Gamma
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Delta
";
    let mut sparse_docs = TestDocs::from_ass(sparse_script);
    let mut sparse_aligner = TestAligner {
        programs: vec!["whisperx".to_owned()],
        result: AlignResult {
            outcome: "aligned".to_owned(),
            message: String::new(),
            words: vec![
                AlignedWord {
                    text: "Alpha".to_owned(),
                    start_ms: -50,
                    end_ms: 820,
                },
                AlignedWord {
                    text: "Beta".to_owned(),
                    start_ms: 1120,
                    end_ms: 1840,
                },
            ],
        },
        seen: Vec::new(),
    };
    let mut sparse_host = ApiHost {
        documents: Some(&mut sparse_docs),
        align: Some(&mut sparse_aligner),
        ..ApiHost::default()
    };
    let sparse = api
        .call(
            &mut sparse_host,
            &caller,
            "align.run",
            &json!({ "program": "auto" }),
        )
        .unwrap();
    assert_eq!(
        sparse_aligner.seen[0].text,
        "Alpha\nBeta {tail\nGamma\nDelta"
    );
    assert_eq!(sparse["words"][0]["startMs"], json!(0));
    assert_eq!(sparse["affectedCount"], json!(2));
    assert_eq!(
        sparse_docs.line_times(),
        vec![
            (1, 0, 820),
            (2, 1120, 1840),
            (3, 2000, 3000),
            (4, 3000, 4000),
        ]
    );
}
