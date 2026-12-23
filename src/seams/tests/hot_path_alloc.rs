use std::alloc::{GlobalAlloc, Layout, System};
use std::borrow::Cow;
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use hikari_seams::{
    ComparisonSnapshot, EditorField, LineComparisonMarks, MediaTimeline, PlaybackClock,
    PlaybackRangeUs, Point2D, ProblemMarker, ProblemMarkersSnapshot, ProblemSeverity, Rect2D,
    RowMark, RowMarkKind, RowMarksSnapshot, Timecodes, VideoMetadata, VideoViewport,
};
use hikari_subtitle::LineId;

struct CountingAlloc;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Every method delegates directly to `std::alloc::System` with identical invariants.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn hot_path_seams_allocate_nothing() {
    let t0 = Instant::now();
    let mut clock = PlaybackClock::new(t0);
    clock.play_ms(1_500, t0);
    clock.set_rate(1.25, t0 + Duration::from_millis(100));
    clock.set_loop_range_us(Some(PlaybackRangeUs::from_ms(1_000, 9_000)));
    clock.set_audio_offset_us(4_000);

    let pts: Vec<i64> = (0..10_000i64).map(|f| (f * 1001) / 24).collect();
    let keyframes: Vec<i32> = (0..10_000i32).step_by(48).collect();
    let mut timeline = MediaTimeline::new();
    timeline.set_video(
        None,
        VideoMetadata {
            width: 1920,
            height: 1080,
            frame_count: 10_000,
            duration_ms: 417_083,
            ..VideoMetadata::default()
        },
        Timecodes::vfr(pts, 41.7),
        keyframes,
    );

    let markers: Vec<ProblemMarker> = (0..10_000u64)
        .map(|i| ProblemMarker {
            line: LineId(i + 1),
            field: EditorField::Text,
            byte_range: Some(0..4),
            severity: if i % 5 == 0 {
                ProblemSeverity::Error
            } else {
                ProblemSeverity::Warning
            },
            code: Cow::Borrowed("qc"),
            message_ftl: Cow::Borrowed("problems-qc"),
            fallback_text: String::new(),
            source_name: None,
            fixes: Vec::new(),
        })
        .collect();
    let problems = ProblemMarkersSnapshot::build(2, 10, markers);

    let row_marks: Vec<RowMark> = (0..5_000u64)
        .map(|i| RowMark {
            line: LineId(i * 2 + 1),
            kind: RowMarkKind::Changed,
            note: String::new(),
            command_id: None,
        })
        .collect();
    let marks = RowMarksSnapshot::build(2, row_marks);

    let comparison_rows: Vec<(LineId, LineComparisonMarks)> = (0..5_000u64)
        .map(|i| {
            (
                LineId(i * 2 + 1),
                LineComparisonMarks {
                    matched_row: Some(i as usize),
                    differences: true,
                    diff_ranges: vec![0..2, 4..5],
                },
            )
        })
        .collect();
    let comparison = ComparisonSnapshot::build(2, comparison_rows);

    let viewport = VideoViewport {
        script_width: 1280.0,
        script_height: 720.0,
        video_width: 1920,
        video_height: 1080,
        stage_rect: Rect2D::new(0.0, 0.0, 960.0, 540.0),
        image_rect: Rect2D::new(0.0, 0.0, 960.0, 540.0),
        scale_factor: 2.0,
        ..VideoViewport::default()
    };

    let before = ALLOCATIONS.load(Ordering::SeqCst);
    for i in 0..5_000u64 {
        let now = t0 + Duration::from_millis(100 + i);
        let pos_ms = clock.position_ms(black_box(now));
        let frame = timeline.frame_at_ms(black_box(pos_ms));
        let back_ms = frame.and_then(|f| timeline.ms_at_frame(black_box(f)));
        let kf = timeline.nearest_keyframe(black_box((i % 9_999) as i32), -1);
        let line = LineId((i % 10_000) + 1);
        let sev = problems.worst_severity(black_box(line));
        let slice_len = problems.for_line(black_box(line)).len();
        let mark_len = marks.for_line(black_box(line)).len();
        let cmp_len = comparison
            .for_line(black_box(line))
            .map_or(0, |m| m.diff_ranges.len());
        let screen = viewport.script_to_screen(black_box(Point2D::new(320.0, 180.0)));
        let script = screen.and_then(|p| viewport.screen_to_script(black_box(p)));
        black_box((
            pos_ms, frame, back_ms, kf, sev, slice_len, mark_len, cmp_len, script,
        ));
    }
    let after = ALLOCATIONS.load(Ordering::SeqCst);

    assert_eq!(
        after - before,
        0,
        "expected 0 heap allocations across 5,000 hot-path seam iterations"
    );
}
