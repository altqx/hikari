#![forbid(unsafe_code)]

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, Selection};
use hikari_perf::stats::distribution_of;
use hikari_subtitle::{DocumentTime, FrameRate, FrameTimeline, Provenance};
use hikari_tools::{LegacyTimebase, ShiftContext, ShiftTimesSettings, plan_shift};
use std::hint::black_box;
use std::time::Instant;

const RUNS: usize = 5;
const SAMPLES: usize = 200;
const WARMUP: usize = 20;

fn generate_shift_script(lines: usize) -> Vec<u8> {
    let mut s = String::with_capacity(lines * 96 + 128);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let start_ms = i * 2000 + 100;
        let end_ms = start_ms + 1500;
        let style = if i % 4 == 0 { "Sign" } else { "Default" };
        s.push_str(&format!(
            "Dialogue: 0,{}:{:02}:{:02}.{:02},{}:{:02}:{:02}.{:02},{style},,0,0,0,,{{\\i1}}Line {i}{{\\i0}} sample text\n",
            start_ms / 3_600_000,
            (start_ms / 60_000) % 60,
            (start_ms / 1_000) % 60,
            (start_ms / 10) % 100,
            end_ms / 3_600_000,
            (end_ms / 60_000) % 60,
            (end_ms / 1_000) % 60,
            (end_ms / 10) % 100,
        ));
    }
    s.into_bytes()
}

fn make_timebase(frames: usize) -> LegacyTimebase {
    let times: Vec<i32> = (0..frames).map(|i| (i as i32) * 40).collect();
    LegacyTimebase::new(times, 25.0)
}

struct Row {
    name: &'static str,
    p50: f64,
    p95: f64,
}

fn run_timed(name: &'static str, mut op: impl FnMut()) -> Row {
    let mut run_p50s = Vec::with_capacity(RUNS);
    let mut run_p95s = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        for _ in 0..WARMUP {
            op();
        }
        let mut samples = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            let start = Instant::now();
            op();
            samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let dist = distribution_of(samples);
        run_p50s.push(dist.p50);
        run_p95s.push(dist.p95);
    }
    run_p50s.sort_by(f64::total_cmp);
    run_p95s.sort_by(f64::total_cmp);
    let p50 = run_p50s[RUNS / 2];
    let p95 = run_p95s[RUNS / 2];
    let spread = if run_p95s[0] > 0.0 {
        (run_p95s[RUNS - 1] - run_p95s[0]) / p95 * 100.0
    } else {
        0.0
    };
    println!("{name}: p50={p50:.2} us  p95={p95:.2} us  spread={spread:.1}%");
    Row { name, p50, p95 }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let json_path = args
        .windows(2)
        .find(|w| w[0] == "--json")
        .map(|w| w[1].clone());

    let mut rows = Vec::new();

    {
        let rate = FrameRate::make(24000, 1001, Provenance::Exact).unwrap();
        let timeline = FrameTimeline::constant_rate(rate, DocumentTime::from_microseconds(0), None);
        let mut t = 0_i64;
        rows.push(run_timed("core.frame_lookup.ntsc.x1000", || {
            for _ in 0..1_000 {
                t = (t + 41_711) % 3_600_000_000;
                let frame = timeline
                    .frame_at_or_after(DocumentTime::from_microseconds(t))
                    .unwrap();
                black_box(frame);
            }
        }));
    }

    const LINES: usize = 50_000;
    const KEYFRAMES: usize = 3_000;
    let bytes = generate_shift_script(LINES);
    let mut session = DocumentSession::from_loaded(load_ass(&bytes));
    let first_id = session.document().lines().next().unwrap().id;
    session.set_selection(Selection::single(first_id));
    let tb = make_timebase(2_600_000);
    let keyframes: Vec<i32> = (0..KEYFRAMES).map(|i| (i as i32) * 800 + 50).collect();

    let ctx = ShiftContext {
        timebase: Some(&tb),
        keyframes: &keyframes,
        ..Default::default()
    };

    let snap_settings = ShiftTimesSettings {
        postprocessor: 16 | 1 | 2 | 4 | 8,
        lead_in: 120,
        lead_out: 160,
        threshold_start: 200,
        threshold_end: 300,
        keyframe_before_start: 200,
        keyframe_after_start: 200,
        keyframe_before_end: 200,
        keyframe_after_end: 200,
        ..Default::default()
    };

    let style_settings = ShiftTimesSettings {
        time_ms: 500,
        which_lines: 5,
        styles: b"Sign,Title,Caption".to_vec(),
        ..Default::default()
    };

    rows.push(run_timed(
        "application.shift_times.plan_keyframe_snap_50k_3k",
        || {
            let plan = plan_shift(&session, &snap_settings, &ctx, None).unwrap();
            assert_eq!(plan.lines.len(), LINES);
            black_box(plan);
        },
    ));

    rows.push(run_timed("application.shift_times.plan_styles_50k", || {
        let plan = plan_shift(&session, &style_settings, &ShiftContext::default(), None).unwrap();
        assert!(!plan.lines.is_empty());
        black_box(plan);
    }));

    if let Some(path) = json_path {
        let mut json = String::from("{\"benchmarks\": [\n");
        for (i, r) in rows.iter().enumerate() {
            let comma = if i + 1 < rows.len() { "," } else { "" };
            json.push_str(&format!(
                "  {{\"name\": \"{}\", \"p50\": {:.3}, \"p95\": {:.3}, \"unit\": \"us\"}}{comma}\n",
                r.name, r.p50, r.p95
            ));
        }
        json.push_str("]}\n");
        std::fs::write(&path, json).expect("write perf json");
    }
}
