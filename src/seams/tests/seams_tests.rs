use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hikari_seams::{
    AudioMetadata, AudioPeakBuckets, AudioPeaksError, AudioPeaksPort, AudioTrackMeta,
    ChapterMarker, CombineOp, ComparisonSnapshot, CompiledRegex, CredentialStore, EditorField,
    EditorFocusChannel, FontDiagnostic, FontEnvironment, FontFaceInfo, FontQuery, FontResolver,
    GlyphOutlinePort, GlyphStyle, JoinType, LineComparisonMarks, LuaNodeExecutor, MediaIndex,
    MediaTimeline, MemoryFont, MemoryFontSource, MorphAnalyzer, MorphToken, NodeCall, NodeFailure,
    NodePluginListing, NodePluginProvider, NodePortSpec, NodePortType, NodeRows, NodeValue,
    PlaybackClock, PlaybackRangeUs, Point2D, ProblemFix, ProblemMarker, ProblemMarkersSnapshot,
    ProblemMarkersStore, ProblemSeverity, Rect2D, RegexCompileError, RegexEngine, RegexFlags,
    RegexMatch, RegexMatchError, RowMark, RowMarkKind, RowMarksStore, SERVICE_SLOTS, ServiceError,
    ServiceRegistry, ShapeClipper, SpellCheckStatus, SpellChecker, SpellMark, SpellWordTier,
    SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus, SubtitleRenderer,
    SubtitleRendererFactory, SubtitleSurface, TextExtents, TextMeasurePort, TextMeasureStyle,
    TextOffsetSpace, TextOutline, Timecodes, VideoMetadata, VideoViewport,
};
use hikari_shape::Point;
use hikari_subtitle::{DocumentTime, LineId, SubtitleFormat};

#[test]
fn playback_clock_tracks_rate_loop_and_audio_master() {
    let t0 = Instant::now();
    let mut clock = PlaybackClock::new(t0);
    assert!(!clock.is_playing());
    assert_eq!(clock.position_ms(t0), 0);

    clock.play_ms(1_000, t0);
    assert_eq!(clock.position_ms(t0 + Duration::from_millis(250)), 1_250);
    assert_eq!(
        clock.position(t0 + Duration::from_millis(250)),
        DocumentTime::from_microseconds(1_250_000)
    );

    clock.set_rate(2.0, t0 + Duration::from_millis(250));
    assert_eq!(clock.anchor_ms(), 1_250);
    assert_eq!(clock.position_ms(t0 + Duration::from_millis(750)), 2_250);

    clock.set_loop_range_us(Some(PlaybackRangeUs::from_ms(1_000, 2_000)));
    assert_eq!(clock.position_ms(t0 + Duration::from_millis(750)), 1_250);

    clock.set_audio_offset_us(15_000);
    assert_eq!(
        clock.position_us(t0 + Duration::from_millis(750)),
        1_265_000
    );

    clock.sync_audio_master_us(1_500_000, t0 + Duration::from_millis(800));
    assert_eq!(
        clock.position_us(t0 + Duration::from_millis(800)),
        1_500_000
    );

    clock.pause(t0 + Duration::from_millis(900));
    assert!(!clock.is_playing());
    assert_eq!(clock.position_ms(t0 + Duration::from_secs(5)), 1_700);
}

#[test]
fn media_timeline_maps_cfr_vfr_and_keyframes() {
    let mut timeline = MediaTimeline::new();
    let gen0 = timeline.generation();
    assert!(!timeline.has_exact_timebase());

    let cfr = Timecodes::cfr(24_000, 1_001, 240);
    let video = VideoMetadata {
        width: 1920,
        height: 1080,
        sar_num: 1,
        sar_den: 1,
        frame_count: 240,
        duration_ms: 10_010,
        ..VideoMetadata::default()
    };
    timeline.set_video(
        Some(PathBuf::from("ep01.mkv")),
        video,
        cfr,
        vec![96, 0, 48, 48],
    );
    assert!(timeline.generation() > gen0);
    assert!(timeline.has_exact_timebase());
    assert_eq!(timeline.keyframes(), &[0, 48, 96]);
    assert_eq!(timeline.keyframes_ms()[..], [0, 2_002, 4_004]);
    assert_eq!(timeline.keyframe_snap_ms()[..], [0, 1_986, 3_988]);
    assert_eq!(timeline.nearest_keyframe(50, -1), Some(48));
    assert_eq!(timeline.nearest_keyframe(50, 1), Some(96));
    assert_eq!(timeline.nearest_keyframe(50, 0), Some(48));
    assert_eq!(timeline.ms_at_frame(0), Some(0));
    assert_eq!(timeline.ms_at_frame(24), Some(1_001));
    assert_eq!(timeline.frame_at_ms(1_001), Some(24));
    assert_eq!(timeline.frame_at_ms_for(1_001, true), Some(23));

    let mut audio_only = MediaTimeline::new();
    audio_only.set_keyframes(vec![24]);
    assert_eq!(audio_only.keyframes_ms()[..], [1_000]);
    assert_eq!(audio_only.keyframe_snap_ms()[..], [970]);

    let vfr = Timecodes::vfr(vec![0, 42, 83, 125, 200], 41.7);
    timeline.set_timecodes(vfr);
    assert_eq!(timeline.frame_at_ms(0), Some(0));
    assert_eq!(timeline.frame_at_ms(41), Some(0));
    assert_eq!(timeline.frame_at_ms(42), Some(1));
    assert_eq!(timeline.frame_at_ms(199), Some(3));
    assert_eq!(timeline.frame_at_ms(500), Some(4));
    assert_eq!(timeline.frame_bounds_ms(3), Some((125, 200)));
    assert_eq!(timeline.frame_bounds_ms(4), Some((200, 242)));
    assert_eq!(timeline.ms_at_frame_for(3, true), Some(200));

    timeline.set_video_index(Some(MediaIndex::saved(
        PathBuf::from("ep01.ffindex"),
        Some(1),
    )));
    timeline.set_audio_tracks(vec![AudioTrackMeta {
        track: 1,
        language: "jpn".to_owned(),
        title: "Japanese".to_owned(),
        channels: 2,
        sample_rate: 48_000,
    }]);
    timeline.set_chapters(vec![ChapterMarker {
        start_ms: 0,
        end_ms: 90_000,
        title: "OP".to_owned(),
    }]);
    timeline.set_audio(
        Some(PathBuf::from("ep01.mkv")),
        AudioMetadata {
            sample_rate: 48_000,
            channels: 2,
            sample_count: 480_000,
            duration_ms: 10_000,
            track: 1,
            delay_frames: 0,
        },
    );
    assert_eq!(timeline.audio_tracks().len(), 1);
    assert_eq!(timeline.chapters().len(), 1);
    assert!(timeline.audio().is_some());
}

#[test]
fn video_viewport_round_trips_script_video_stage_and_device() {
    let vp = VideoViewport {
        script_width: 1280.0,
        script_height: 720.0,
        video_width: 1920,
        video_height: 1080,
        sar_num: 1,
        sar_den: 1,
        stage_rect: Rect2D::new(10.0, 20.0, 960.0, 540.0),
        image_rect: Rect2D::new(50.0, 40.0, 640.0, 360.0),
        zoom: 0.5,
        pan: Point2D::new(0.0, 0.0),
        scale_factor: 2.0,
        frame: Some(12),
        pts_ms: 500,
        generation: 3,
    };
    assert!(vp.is_valid());
    assert!((vp.coeff_w() - 0.5).abs() < 1e-9);
    assert!((vp.coeff_h() - 0.5).abs() < 1e-9);
    assert!((vp.zoom_percent() - 50.0).abs() < 1e-9);
    assert!(vp.contains_video(Point2D::new(100.0, 100.0)));
    assert!(!vp.contains_video(Point2D::new(10.0, 10.0)));

    let script_pt = Point2D::new(640.0, 360.0);
    let screen_pt = vp.script_to_screen(script_pt).unwrap();
    assert!((screen_pt.x - 370.0).abs() < 1e-9);
    assert!((screen_pt.y - 220.0).abs() < 1e-9);

    let back = vp.screen_to_script(screen_pt).unwrap();
    assert!((back.x - script_pt.x).abs() < 1e-9);
    assert!((back.y - script_pt.y).abs() < 1e-9);

    let stage_pt = vp.script_to_stage(script_pt).unwrap();
    let back_stage = vp.stage_to_script(stage_pt).unwrap();
    assert!((back_stage.x - script_pt.x).abs() < 1e-9);
    assert!((back_stage.y - script_pt.y).abs() < 1e-9);

    let dev = vp.screen_to_device(screen_pt);
    let back_dev = vp.device_to_screen(dev);
    assert!((back_dev.x - screen_pt.x).abs() < 1e-9);
    assert!((back_dev.y - screen_pt.y).abs() < 1e-9);
}

#[test]
fn editor_focus_problems_and_row_marks_isolate_sources() {
    let mut focus = EditorFocusChannel::new();
    let mut seen = 0;
    assert!(focus.take_if_newer(&mut seen).is_none());
    let seq = focus.request(
        Some(LineId(42)),
        EditorField::Text,
        Some(3..9),
        TextOffsetSpace::RawUtf8,
        false,
        true,
    );
    let req = focus.take_if_newer(&mut seen).expect("new request");
    assert_eq!(req.seq, seq);
    assert_eq!(req.line, Some(LineId(42)));
    assert_eq!(req.byte_range, Some(3..9));
    assert!(focus.take_if_newer(&mut seen).is_none());

    let mut store = ProblemMarkersStore::new();
    store.replace_source(
        "problems",
        vec![ProblemMarker {
            line: LineId(10),
            field: EditorField::Text,
            byte_range: None,
            severity: ProblemSeverity::Warning,
            code: Cow::Borrowed("cps"),
            message_ftl: Cow::Borrowed("problems-cps"),
            fallback_text: "high CPS".to_owned(),
            source_name: None,
            fixes: Vec::new(),
        }],
        1,
    );
    store.replace_source(
        "grammar",
        vec![ProblemMarker {
            line: LineId(10),
            field: EditorField::Text,
            byte_range: Some(0..4),
            severity: ProblemSeverity::Error,
            code: Cow::Borrowed("spell"),
            message_ftl: Cow::Borrowed("grammar-typo"),
            fallback_text: "typo".to_owned(),
            source_name: None,
            fixes: vec![ProblemFix {
                label: "Fix".to_owned(),
                replacement: "test".to_owned(),
            }],
        }],
        1,
    );
    let snap: ProblemMarkersSnapshot = store.snapshot().clone();
    assert_eq!(snap.total_count(), 2);
    assert_eq!(
        snap.worst_severity(LineId(10)),
        Some(ProblemSeverity::Error)
    );
    assert_eq!(snap.for_line(LineId(10)).len(), 2);
    assert_eq!(snap.counts_by_severity().error, 1);
    assert_eq!(snap.counts_by_severity().warning, 1);

    store.clear_source("grammar", 2);
    assert_eq!(
        store.snapshot().worst_severity(LineId(10)),
        Some(ProblemSeverity::Warning)
    );

    let mut marks = RowMarksStore::new();
    marks.replace_source(
        "vcs",
        vec![
            RowMark {
                line: LineId(5),
                kind: RowMarkKind::Added,
                note: String::new(),
                command_id: None,
            },
            RowMark {
                line: LineId(5),
                kind: RowMarkKind::ReviewThread {
                    thread_id: "t1".to_owned(),
                },
                note: String::new(),
                command_id: Some(Cow::Borrowed("vcs.open_thread")),
            },
        ],
    );
    assert!(marks.snapshot().has_marks(LineId(5)));
    assert_eq!(marks.snapshot().for_line(LineId(5)).len(), 2);
    assert!(!marks.snapshot().has_marks(LineId(6)));

    store.replace_source(
        "hint",
        vec![ProblemMarker {
            line: LineId(11),
            field: EditorField::Text,
            byte_range: None,
            severity: ProblemSeverity::Hint,
            code: Cow::Borrowed("hint"),
            message_ftl: Cow::Borrowed("problems-hint"),
            fallback_text: "suggestion".to_owned(),
            source_name: None,
            fixes: Vec::new(),
        }],
        3,
    );
    assert_eq!(
        store.snapshot().worst_severity(LineId(11)),
        Some(ProblemSeverity::Hint)
    );
    assert_eq!(store.snapshot().counts_by_severity().hint, 1);
    assert_eq!(store.snapshot().counts_by_severity().total(), 2);

    let inactive = ComparisonSnapshot::inactive(1);
    assert!(!inactive.is_active());
    assert!(inactive.for_line(LineId(1)).is_none());

    let cmp = ComparisonSnapshot::build(
        2,
        vec![
            (
                LineId(1),
                LineComparisonMarks {
                    matched_row: Some(0),
                    differences: false,
                    diff_ranges: Vec::new(),
                },
            ),
            (
                LineId(2),
                LineComparisonMarks {
                    matched_row: Some(1),
                    differences: true,
                    diff_ranges: vec![1..3, 5..6],
                },
            ),
        ],
    );
    assert!(cmp.is_active());
    assert_eq!(cmp.generation(), 2);
    assert!(cmp.for_line(LineId(1)).unwrap().is_match());
    assert!(cmp.for_line(LineId(2)).unwrap().is_mismatch());
    assert!(cmp.for_line(LineId(99)).is_none());
}

struct StubSpell;
impl SpellChecker for StubSpell {
    fn ready(&self) -> bool {
        true
    }
    fn generation(&self) -> u64 {
        1
    }
    fn check_word(&self, _word: &str) -> bool {
        true
    }
    fn check_text_into(
        &self,
        _text: &str,
        _format: SubtitleFormat,
        _check_spelling: bool,
        _wait: bool,
        _out: &mut Vec<SpellMark>,
    ) -> SpellCheckStatus {
        SpellCheckStatus::Ready
    }
    fn suggestions(&self, _word: &str, _neighbours: &[&str], _max: usize) -> Vec<String> {
        Vec::new()
    }
    fn add_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        true
    }
    fn remove_word(&self, _word: &str, _tier: SpellWordTier) -> bool {
        true
    }
    fn available_languages(&self) -> Vec<String> {
        vec!["en_US".to_owned()]
    }
    fn active_language(&self) -> Option<String> {
        Some("en_US".to_owned())
    }
    fn set_language(&self, _lang: &str) -> Result<(), ServiceError> {
        Ok(())
    }
}

struct StubSubRenderer;
impl SubtitleRenderer for StubSubRenderer {
    fn configure(&mut self, _cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
        Ok(())
    }
    fn add_memory_font(&mut self, _name: &str, _bytes: &Arc<[u8]>) {}
    fn clear_memory_fonts(&mut self) {}
    fn set_script(&mut self, _ass_bytes: &[u8]) -> Result<(), ServiceError> {
        Ok(())
    }
    fn render_into(
        &mut self,
        _pts_ms: i64,
        prev_dirty: Option<SubtitleDirtyRect>,
        _surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, ServiceError> {
        Ok(SubtitleRenderStatus::Empty {
            cleared_rect: prev_dirty,
        })
    }
    fn font_diagnostics(&self, _out: &mut Vec<FontDiagnostic>) {}
}

struct StubSubFactory;
impl SubtitleRendererFactory for StubSubFactory {
    fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
        Ok(Box::new(StubSubRenderer))
    }
}

struct StubClipper;
impl ShapeClipper for StubClipper {
    fn combine(&self, a: &[Vec<Point>], _b: &[Vec<Point>], _op: CombineOp) -> Vec<Vec<Point>> {
        a.to_vec()
    }
    fn offset(
        &self,
        contours: &[Vec<Point>],
        _delta: f64,
        _join: JoinType,
        _miter_limit: f64,
    ) -> Vec<Vec<Point>> {
        contours.to_vec()
    }
}

struct StubCompiled;
impl CompiledRegex for StubCompiled {
    fn find_at(&self, _text: &str, _start: usize) -> Result<Option<RegexMatch>, RegexMatchError> {
        Ok(None)
    }
    fn find_all(&self, _text: &str, _out: &mut Vec<RegexMatch>) -> Result<(), RegexMatchError> {
        Ok(())
    }
    fn replace_all(&self, text: &str, _replacement: &str) -> Result<String, RegexMatchError> {
        Ok(text.to_owned())
    }
}

struct StubRegex;
impl RegexEngine for StubRegex {
    fn compile(
        &self,
        _pattern: &str,
        _flags: RegexFlags,
    ) -> Result<Box<dyn CompiledRegex>, RegexCompileError> {
        Ok(Box::new(StubCompiled))
    }
}

struct StubMorph;
impl MorphAnalyzer for StubMorph {
    fn is_available(&self) -> bool {
        true
    }
    fn tokenize(&self, _text: &str, _out: &mut Vec<MorphToken>) {}
}

struct StubFonts;
impl FontResolver for StubFonts {
    fn list_faces(&self) -> Vec<FontFaceInfo> {
        Vec::new()
    }
    fn resolve(&self, _query: &FontQuery) -> Option<FontFaceInfo> {
        None
    }
}

struct StubTextMeasure;
impl TextMeasurePort for StubTextMeasure {
    fn measure(&self, _style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        Some(TextExtents {
            width: text.len() as f64 * 8.0,
            height: 16.0,
            descent: 3.0,
            ext_lead: 1.0,
        })
    }
}

struct StubNodePlugins;
impl NodePluginProvider for StubNodePlugins {
    fn list_nodes(&self) -> NodePluginListing {
        NodePluginListing::default()
    }
    fn generation(&self) -> u64 {
        1
    }
}

struct StubLuaNodes;
impl LuaNodeExecutor for StubLuaNodes {
    fn run(&self, call: &NodeCall) -> Result<NodeRows, NodeFailure> {
        Ok(call.rows.clone())
    }
}

struct StubCredentials;
impl CredentialStore for StubCredentials {
    fn read(&self, _service: &str, _account: &str) -> Result<Option<String>, ServiceError> {
        Ok(None)
    }
    fn write(&self, _service: &str, _account: &str, _secret: &str) -> Result<(), ServiceError> {
        Ok(())
    }
    fn remove(&self, _service: &str, _account: &str) -> Result<bool, ServiceError> {
        Ok(false)
    }
}

struct StubAudioPeaks;
impl AudioPeaksPort for StubAudioPeaks {
    fn sample_rate(&self) -> Option<u32> {
        Some(48_000)
    }
    fn peaks(
        &self,
        _start_ms: i64,
        _end_ms: i64,
        buckets: usize,
    ) -> Result<AudioPeakBuckets, AudioPeaksError> {
        Ok(AudioPeakBuckets {
            min: vec![-1000; buckets],
            max: vec![1000; buckets],
        })
    }
}

struct StubGlyphOutlines;
impl GlyphOutlinePort for StubGlyphOutlines {
    fn outline(&self, _style: &GlyphStyle, utf8: &str) -> Option<TextOutline> {
        Some(TextOutline {
            drawing: "m 0 0 l 10 0 10 10 0 10".to_owned(),
            width: utf8.len() as f64 * 10.0,
            height: 20.0,
            ascent: 16.0,
            descent: 4.0,
        })
    }
}

#[test]
fn service_registry_reports_missing_noop_slots_until_all_injected() {
    let reg = ServiceRegistry::new();
    assert_eq!(reg.missing(), SERVICE_SLOTS.to_vec());
    assert!(!reg.is_complete());
    assert_eq!(
        reg.missing_excluding(&["spell_checker", "subtitle_renderer"])
            .len(),
        SERVICE_SLOTS.len() - 2
    );

    let full = reg
        .with_spell_checker(Arc::new(StubSpell))
        .with_subtitle_renderer(Arc::new(StubSubFactory))
        .with_shape_clipper(Arc::new(StubClipper))
        .with_regex_engine(Arc::new(StubRegex))
        .with_morph_analyzer(Arc::new(StubMorph))
        .with_font_resolver(Arc::new(StubFonts))
        .with_text_measure(Arc::new(StubTextMeasure))
        .with_audio_peaks(Arc::new(StubAudioPeaks))
        .with_glyph_outlines(Arc::new(StubGlyphOutlines))
        .with_node_plugin_provider(Arc::new(StubNodePlugins))
        .with_lua_node_executor(Arc::new(StubLuaNodes))
        .with_credential_store(Arc::new(StubCredentials));

    assert!(full.missing().is_empty());
    assert!(full.is_complete());

    let mut batch = Vec::new();
    full.text_measure()
        .measure_many(&TextMeasureStyle::default(), &["hi", "world"], &mut batch);
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].unwrap().width, 16.0);

    let rows = full
        .lua_node_executor()
        .run(&NodeCall {
            node: "demo".to_owned(),
            code: "out = x".to_owned(),
            inputs: vec![NodePortSpec {
                name: "x".to_owned(),
                port_type: NodePortType::Text,
            }],
            outputs: vec![NodePortSpec {
                name: "out".to_owned(),
                port_type: NodePortType::Text,
            }],
            rows: vec![vec![NodeValue::Text("line".to_owned())]],
        })
        .unwrap();
    assert_eq!(rows, vec![vec![NodeValue::Text("line".to_owned())]]);

    let env = FontEnvironment {
        generation: 1,
        memory_fonts: Arc::from([MemoryFont {
            name: "test.ttf".to_owned(),
            sha256: [0u8; 32],
            source: MemoryFontSource::MkvAttachment,
            bytes: Arc::from(b"ttf".as_slice()),
            face_names: Arc::from(["Test Sans".to_owned()]),
        }]),
    };
    assert!(env.has_face_named("test sans"));
    assert!(!env.has_face_named("test.ttf"));
}

#[test]
fn keyframes_get_times_and_snap_points_without_a_video() {
    let mut timeline = MediaTimeline::new();
    timeline.set_keyframes(vec![0, 24, 240, 32_777]);
    assert_eq!(
        timeline.keyframes_ms().to_vec(),
        [0, 1000, 10_009, 1_367_073]
    );
    assert_eq!(timeline.keyframe_snap_ms()[..], [-20, 970, 9980, 1_367_050]);
}
