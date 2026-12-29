use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hikari_seams::{
    AudioMetadata, AudioTrackMeta, ChapterMarker, EditorField, EditorFocusChannel, FontEnvironment,
    MediaIndex, MediaTimeline, MemoryFont, MemoryFontSource, PlaybackClock, PlaybackRangeUs,
    Point2D, ProblemFix, ProblemMarker, ProblemMarkersSnapshot, ProblemMarkersStore,
    ProblemSeverity, Rect2D, RowMark, RowMarkKind, RowMarksStore, SERVICE_SLOTS, ServiceRegistry,
    TextMeasureStyle, TextOffsetSpace, Timecodes, VideoMetadata, VideoViewport,
};
use hikari_subtitle::{DocumentTime, LineId};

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
    assert_eq!(timeline.ms_at_frame(0), Some(0));
    assert_eq!(timeline.ms_at_frame(24), Some(1_001));
    assert_eq!(timeline.frame_at_ms(1_001), Some(24));
    assert_eq!(timeline.timecodes().frame_at_ms_for(1_001, true), Some(23));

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
fn video_viewport_maps_a_screen_point_to_the_script() {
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
    assert!(vp.contains_video(Point2D::new(100.0, 100.0)));
    assert!(!vp.contains_video(Point2D::new(10.0, 10.0)));

    let script_pt = vp.screen_to_script(Point2D::new(370.0, 220.0)).unwrap();
    assert!((script_pt.x - 640.0).abs() < 1e-9);
    assert!((script_pt.y - 360.0).abs() < 1e-9);
}

#[test]
fn editor_focus_problems_and_row_marks_isolate_sources() {
    let mut focus = EditorFocusChannel::new();
    let seq = focus.request(
        Some(LineId(42)),
        EditorField::Text,
        Some(3..9),
        TextOffsetSpace::RawUtf8,
        false,
        true,
    );
    let req = focus.latest().expect("new request");
    assert_eq!(req.seq, seq);
    assert_eq!(req.line, Some(LineId(42)));
    assert_eq!(req.byte_range, Some(3..9));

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

    store.clear_source("grammar");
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
    );
    assert_eq!(
        store.snapshot().worst_severity(LineId(11)),
        Some(ProblemSeverity::Hint)
    );
    assert_eq!(store.snapshot().counts_by_severity().hint, 1);
    assert_eq!(store.snapshot().counts_by_severity().total(), 2);
}

#[test]
fn empty_registry_misses_every_slot_and_fonts_match_by_face_name() {
    assert_eq!(ServiceRegistry::new().missing(), SERVICE_SLOTS.to_vec());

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
fn text_measure_style_reads_positional_ass_style_fields() {
    let fields = "Default,Noto Sans,24,,,,,-1,1,0,0,110,95,1.5,0,1,2,2,2,10,10,10,128"
        .split(',')
        .map(ToOwned::to_owned)
        .collect::<Vec<String>>();
    assert_eq!(
        TextMeasureStyle::from_ass_style_fields(&fields),
        TextMeasureStyle {
            font_family: "Noto Sans".to_owned(),
            font_size: 24.0,
            bold: true,
            italic: true,
            underline: false,
            strikeout: false,
            scale_x: 110.0,
            scale_y: 95.0,
            spacing: 1.5,
            encoding: 128,
        }
    );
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
