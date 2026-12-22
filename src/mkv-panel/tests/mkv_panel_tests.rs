use std::path::PathBuf;

use hikari_matroska::Timecodes;
use hikari_matroska::mux::runner::MuxJobState;
use hikari_matroska::mux::{
    ChapterSourceChoice, MkvToolNixVersion, MuxError, MuxPlan, MuxSource, MuxTrackPlan,
    SourceTrack, TrackFlags, TrackType,
};
use hikari_mkv_panel::{
    ChaptersController, FontCheckSummary, MuxQueueController, MuxStepSeverity, MuxWindowController,
};

fn sample_source() -> MuxSource {
    MuxSource {
        file_name: "ep04.mkv".to_owned(),
        supported: true,
        container_type: "Matroska".to_owned(),
        title: Some("Episode 04".to_owned()),
        duration_ns: Some(1_440_000_000_000),
        tracks: vec![
            SourceTrack {
                id: 0,
                track_type: TrackType::Video,
                codec: "HEVC".to_owned(),
                name: Some("1080p".to_owned()),
                language_bcp47: Some("und".to_owned()),
                language_legacy: None,
                flags: TrackFlags::default(),
                pixel_width: Some(1920),
                pixel_height: Some(1080),
                bytes: None,
                from_earlier_hikarisub_mux: false,
            },
            SourceTrack {
                id: 1,
                track_type: TrackType::Audio,
                codec: "FLAC".to_owned(),
                name: Some("Japanese".to_owned()),
                language_bcp47: Some("ja".to_owned()),
                language_legacy: Some("jpn".to_owned()),
                flags: TrackFlags {
                    default: Some(true),
                    ..TrackFlags::default()
                },
                pixel_width: None,
                pixel_height: None,
                bytes: None,
                from_earlier_hikarisub_mux: false,
            },
        ],
        attachments: Vec::new(),
        chapter_count: 6,
        global_tags_count: 0,
    }
}

fn sample_plan(video_path: &str, out_path: &str) -> MuxPlan {
    MuxPlan {
        output_path: PathBuf::from(out_path),
        title: Some("Episode 04".to_owned()),
        deterministic_seed: Some(42),
        tracks: vec![
            MuxTrackPlan {
                from_source: true,
                name: Some("1080p".to_owned()),
                language: Some("und".to_owned()),
                flags: TrackFlags::default(),
                ..MuxTrackPlan::new(video_path, 0, TrackType::Video, "HEVC")
            },
            MuxTrackPlan {
                from_source: true,
                name: Some("Japanese".to_owned()),
                language: Some("ja".to_owned()),
                flags: TrackFlags {
                    default: Some(true),
                    ..TrackFlags::default()
                },
                ..MuxTrackPlan::new(video_path, 1, TrackType::Audio, "FLAC")
            },
            MuxTrackPlan {
                from_source: false,
                name: Some("English".to_owned()),
                language: Some("en".to_owned()),
                flags: TrackFlags {
                    default: Some(true),
                    ..TrackFlags::default()
                },
                ..MuxTrackPlan::new("/tmp/ep04.compiled.ass", 0, TrackType::Subtitles, "ASS")
            },
        ],
        chapters_choice: ChapterSourceChoice::Video,
        ..MuxPlan::default()
    }
}

#[test]
fn mux_window_controller_enforces_safety_hss_rejection_and_edit_in_place() {
    let mut ctrl = MuxWindowController::new();
    assert!(!ctrl.can_mux());
    assert_eq!(
        ctrl.video_step_notice().map(|n| n.severity),
        Some(MuxStepSeverity::Error)
    );

    ctrl.source_path = Some(PathBuf::from("/media/ep04.mkv"));
    ctrl.source = Some(sample_source());
    ctrl.plan = sample_plan("/media/ep04.mkv", "/media/mux/ep04.mkv");
    ctrl.font_summary = FontCheckSummary {
        found: 14,
        missing: 1,
        ..FontCheckSummary::default()
    };

    assert!(ctrl.can_mux(), "warnings must not disable Mux");
    assert_eq!(
        ctrl.subtitles_step_notice().map(|n| n.severity),
        Some(MuxStepSeverity::Warning)
    );
    assert!(ctrl.video_summary().contains("1 video, 1 audio (ja) kept"));
    assert!(ctrl.subtitles_summary().contains("1 subtitle track"));

    let err = ctrl
        .add_attachment(PathBuf::from("/work/ep04.hss"), None)
        .expect_err(".hss attachments must be refused");
    assert!(matches!(err, MuxError::HssForbidden { .. }));

    ctrl.add_attachment(
        PathBuf::from("/fonts/NotoSans.ttf"),
        Some("Main".to_owned()),
    )
    .expect("font attachment succeeds");
    assert_eq!(ctrl.plan.attachments[0].mime_type, "font/ttf");

    assert!(!ctrl.can_edit_in_place());
    ctrl.plan.output_path = PathBuf::from("/media/ep04.mkv");
    assert!(
        !ctrl.can_mux(),
        "output replacing an input must block full mux"
    );

    ctrl.plan.tracks.pop();
    assert!(
        ctrl.can_edit_in_place(),
        "header-only edit on source with unchanged track layout enables edit in place"
    );

    assert!(ctrl.reorder_track(0, 1));
    assert!(
        !ctrl.can_edit_in_place(),
        "reordering tracks requires a full mux"
    );

    ctrl.plan.output_path = PathBuf::from("/media/mux/ep04.mkv");
    let preset = ctrl.save_as_preset(Some("mux/{video}.mkv".to_owned()));
    assert_eq!(preset.output.as_deref(), Some("mux/{video}.mkv"));
    let exported = ctrl
        .export_recipe("mkvmerge", MkvToolNixVersion::new(104, 0))
        .expect("recipe bundle exports cleanly");
    assert!(!exported.options_json.is_empty());
    assert!(exported.command_txt.contains("mkvmerge"));
}

#[test]
fn mux_queue_and_chapters_controllers_manage_jobs_and_editions() {
    let mut queue = MuxQueueController::new();
    queue.set_max_concurrent_jobs(9);
    assert_eq!(queue.max_concurrent_jobs, 4);

    let id1 = queue.enqueue(
        "ep04.mkv",
        sample_plan("/media/ep04.mkv", "/media/mux/ep04.mkv"),
    );
    let id2 = queue.enqueue(
        "ep05.mkv",
        sample_plan("/media/ep05.mkv", "/media/mux/ep05.mkv"),
    );
    assert_eq!(queue.badge_count(), 2);

    assert!(queue.cancel_job(id1));
    assert_eq!(queue.badge_count(), 1);
    assert!(queue.retry_job(id1));
    assert_eq!(queue.badge_count(), 2);

    queue.queue.jobs[1].state = MuxJobState::Done;
    queue.clear_finished();
    assert_eq!(queue.queue.jobs.len(), 1);
    assert!(queue.take_for_edit(id2).is_none());
    assert!(queue.take_for_edit(id1).is_some());
    queue.record_batch_run("Mux changed episodes", 3, 9);
    assert_eq!(
        queue.last_batch_summary.as_deref(),
        Some("Mux changed episodes: 3 queued · 9 up to date, skipped")
    );

    let mut ch = ChaptersController::new();
    let tc = Timecodes::from_fps(24_000.0 / 1_001.0).unwrap();
    ch.add_chapter_at_ms(0, Some("Intro".to_owned()), Some(&tc));
    ch.add_chapter_at_ms(90_000, Some("OP".to_owned()), Some(&tc));
    assert_eq!(ch.rows().len(), 2);
    ch.renumber("Part {n}");
    assert_eq!(ch.rows()[0].title, "Part 1");
    assert_eq!(ch.rows()[1].title, "Part 2");
    ch.shift_ms(1_000);
    assert!(ch.rows()[0].start_ns >= 1_000_000_000);
    assert!(ch.remove_chapter(0));
    assert_eq!(ch.rows().len(), 1);
}
