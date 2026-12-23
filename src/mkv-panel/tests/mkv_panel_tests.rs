use std::path::PathBuf;

use hikari_matroska::Timecodes;
use hikari_matroska::mux::runner::MuxJobState;
use hikari_matroska::mux::{ChapterSourceChoice, MuxPlan, MuxTrackPlan, TrackFlags, TrackType};
use hikari_mkv_panel::{ChaptersController, MuxQueueController};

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
