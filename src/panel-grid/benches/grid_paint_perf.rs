#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use hikari_ass::load_ass;
use hikari_document::{Document, SubtitleDocument};
use hikari_panel_grid::GridView;
use hikari_perf::bench::{
    BenchUnit, BenchmarkResult, MINIMUM_RUNS, MINIMUM_SAMPLES_PER_RUN, RunSummary, WARM_WARMUP,
    wants_workload, write_report,
};
use hikari_perf::host;
use hikari_perf::stats::distribution_of;
use hikari_shell::install_shell_globals;

const LINES_50K: usize = 50_000;
const VIEWPORT_W: f32 = 1280.0;
const VIEWPORT_H: f32 = 720.0;

struct BenchRoot {
    grid: Entity<GridView>,
}

impl Render for BenchRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(VIEWPORT_W))
            .h(px(VIEWPORT_H))
            .child(self.grid.clone())
    }
}

fn generate_50k_ui_script() -> SubtitleDocument {
    let mut s = String::with_capacity(LINES_50K * 72 + 16);
    s.push_str("[Events]\n");
    for i in 0..LINES_50K {
        let _ = writeln!(
            s,
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\i1}}line {i}{{\\i0}} text"
        );
    }
    Document::new(load_ass(s.as_bytes()).document)
}

fn bench_grid_paint_50k() -> BenchmarkResult {
    let doc = generate_50k_ui_script();
    assert_eq!(doc.lines().count(), LINES_50K);

    let mut cx = TestAppContext::single();
    cx.update(install_shell_globals);

    let mut grid_slot: Option<Entity<GridView>> = None;
    let (_root, vcx) = cx.add_window_view(|window, cx| {
        window.resize(size(px(VIEWPORT_W), px(VIEWPORT_H)));
        let grid = cx.new(|cx| {
            let mut view = GridView::new(cx);
            view.set_size(VIEWPORT_W, VIEWPORT_H);
            view.set_document(doc, None, cx);
            view
        });
        grid_slot = Some(grid.clone());
        BenchRoot { grid }
    });
    let grid = grid_slot.expect("grid view created");
    let vcx: &mut VisualTestContext = vcx;
    vcx.run_until_parked();

    assert_eq!(vcx.read(|cx| grid.read(cx).row_count()), LINES_50K);

    let mut y = 0.0_f32;
    let mut run_step = || -> (f64, usize, f64, f64) {
        y = if y > 900_000.0 { 0.0 } else { y + 4_321.0 };
        let paints_before = vcx.read(|cx| grid.read(cx).paint_count());

        let t0 = Instant::now();
        vcx.update(|_, cx| {
            grid.update(cx, |g, gcx| {
                g.set_content_y(y);
                gcx.notify();
            });
        });
        let dt_us = t0.elapsed().as_secs_f64() * 1_000_000.0;

        let (paints_after, rows, prepaint_ms, paint_ms) = vcx.read(|cx| {
            let g = grid.read(cx);
            (
                g.paint_count(),
                g.last_painted_row_count(),
                g.last_prepaint_ms(),
                g.last_paint_ms(),
            )
        });
        assert_eq!(
            paints_after,
            paints_before + 1,
            "ui.grid_paint.50k_lines.1280x720: scroll step must trigger exactly one grid paint"
        );
        assert!(
            rows > 0,
            "ui.grid_paint.50k_lines.1280x720: painted 0 rows at content_y={y}"
        );
        black_box((paints_after, rows));
        (dt_us, rows, prepaint_ms, paint_ms)
    };

    let warm_start = Instant::now();
    while warm_start.elapsed() < WARM_WARMUP {
        let _ = run_step();
    }

    let mut run_summaries = Vec::with_capacity(MINIMUM_RUNS);
    let mut painted_rows = Vec::with_capacity(MINIMUM_RUNS * MINIMUM_SAMPLES_PER_RUN);
    let mut prepaint_samples = Vec::with_capacity(MINIMUM_RUNS * MINIMUM_SAMPLES_PER_RUN);
    let mut paint_samples = Vec::with_capacity(MINIMUM_RUNS * MINIMUM_SAMPLES_PER_RUN);

    for _ in 0..MINIMUM_RUNS {
        let mut samples_us = Vec::with_capacity(MINIMUM_SAMPLES_PER_RUN);
        for _ in 0..MINIMUM_SAMPLES_PER_RUN {
            let (dt_us, rows, prepaint_ms, paint_ms) = run_step();
            samples_us.push(dt_us);
            painted_rows.push(rows as f64);
            prepaint_samples.push(prepaint_ms);
            paint_samples.push(paint_ms);
        }
        run_summaries.push(RunSummary::from(distribution_of(samples_us)));
    }

    let p50s: Vec<f64> = run_summaries.iter().map(|r| r.p50).collect();
    let p95s: Vec<f64> = run_summaries.iter().map(|r| r.p95).collect();
    let maxs: Vec<f64> = run_summaries.iter().map(|r| r.max).collect();
    let p50_dist = distribution_of(p50s);
    let p95_dist = distribution_of(p95s.clone());
    let max_dist = distribution_of(maxs);
    let min_p95 = p95s.iter().copied().fold(f64::INFINITY, f64::min);
    let max_p95 = p95s.iter().copied().fold(0.0_f64, f64::max);
    let spread = if min_p95 > 0.0 {
        (max_p95 - min_p95) / min_p95 * 100.0
    } else {
        0.0
    };

    let mut observations = BTreeMap::new();
    observations.insert(
        "paintedRowsMedian".to_owned(),
        distribution_of(painted_rows).p50,
    );
    observations.insert(
        "prepaintMsP95".to_owned(),
        distribution_of(prepaint_samples).p95,
    );
    observations.insert("paintMsP95".to_owned(), distribution_of(paint_samples).p95);

    let result = BenchmarkResult {
        name: "ui.grid_paint.50k_lines.1280x720".to_owned(),
        unit: BenchUnit::Us,
        p50: p50_dist.p50,
        p95: p95_dist.p50,
        max: max_dist.max,
        p95_spread_percent: spread,
        runs: run_summaries,
        observations,
    };
    println!(
        "{}: p50={:.2} µs  p95={:.2} µs  max={:.2} µs  spread={:.1}%",
        result.name, result.p50, result.p95, result.max, result.p95_spread_percent
    );
    result
}

fn main() {
    let mut out_path: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out_path = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            "--bench" => {}
            _ => {}
        }
    }

    let mut results = Vec::new();
    if wants_workload(only.as_deref(), "ui.grid_paint.50k_lines.1280x720") {
        results.push(bench_grid_paint_50k());
    }

    if let Some(path) = out_path {
        let current = host::current();
        write_report(&path, &current, true, results).expect("write grid_paint_perf report");
    }
}
