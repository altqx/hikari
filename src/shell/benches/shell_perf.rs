#![forbid(unsafe_code)]

use std::hint::black_box;
use std::sync::Arc;
use std::time::Instant;

use hikari_i18n::I18n;
use hikari_perf::stats::distribution_of;
use hikari_shell::{CrashScrubber, HotkeyWindow, Keymap, default_menu_bar, parse_accel};

const FILES: usize = 3;
const LINES_PER_FILE: usize = 10_000;
const RUNS: usize = 5;
const SAMPLES: usize = 200;
const WARMUP: usize = 20;

struct BenchLine {
    text: String,
    translation: String,
}

fn open_files() -> Arc<Vec<Vec<BenchLine>>> {
    let mut files = Vec::with_capacity(FILES);
    for f in 0..FILES {
        let mut lines = Vec::with_capacity(LINES_PER_FILE);
        for i in 0..LINES_PER_FILE {
            let text = if i % 4 == 0 {
                format!("{{\\an8}}Kenta waits at the station, line {f}.{i}")
            } else {
                format!("Kenta waits at the station, line {f}.{i}")
            };
            let translation = format!("Kenta attend à la gare, ligne {f}.{i}");
            lines.push(BenchLine { text, translation });
        }
        files.push(lines);
    }
    Arc::new(files)
}

fn strip_tags(s: &str) -> Option<String> {
    if !s.contains('{') {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '{' => in_tag = true,
            '}' if in_tag => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    (out != s).then_some(out)
}

fn texts_as_the_app_gives_them(files: &[Vec<BenchLine>]) -> Vec<String> {
    let mut out = Vec::with_capacity(FILES * LINES_PER_FILE * 2 + FILES * LINES_PER_FILE / 4);
    for file in files {
        for line in file {
            for body in [&line.text, &line.translation] {
                out.push(body.clone());
                if let Some(plain) = strip_tags(body) {
                    out.push(plain);
                }
            }
        }
    }
    out
}

fn run_scrub_bench(name: &str, keyed: bool) {
    let files = open_files();
    let mut scrubber = CrashScrubber::new();
    scrubber.set_known_names(Box::new(|| {
        vec![
            "Episode 01.ass".to_owned(),
            "Episode 02.ass".to_owned(),
            "Episode 03.ass".to_owned(),
        ]
    }));
    let files_for_cb = Arc::clone(&files);
    scrubber.set_known_texts(
        Box::new(move || texts_as_the_app_gives_them(&files_for_cb)),
        keyed.then(|| Box::new(|| vec![1u64, 1, 0, 2, 1, 0, 3, 1, 0]) as _),
    );

    let mut run_p95_us = Vec::with_capacity(RUNS);
    let mut run_p50_us = Vec::with_capacity(RUNS);
    let mut counter = 0usize;

    for _ in 0..RUNS {
        for _ in 0..WARMUP {
            let msg = format!(
                "macro printed: Kenta waits at the station, line 1.{}",
                counter % LINES_PER_FILE
            );
            let out = scrubber.scrub(&msg);
            assert!(!out.contains("Kenta waits"));
            black_box(out);
            counter += 1;
        }
        let mut samples_us = Vec::with_capacity(SAMPLES);
        for _ in 0..SAMPLES {
            let msg = format!(
                "macro printed: Kenta waits at the station, line 1.{}",
                counter % LINES_PER_FILE
            );
            let start = Instant::now();
            let title = scrubber.scrub("Automation");
            let body = scrubber.scrub(&msg);
            let details = scrubber.scrub("details line one\ndetails line two");
            let elapsed_us = start.elapsed().as_secs_f64() * 1e6;
            black_box((title, body, details));
            samples_us.push(elapsed_us);
            counter += 1;
        }
        let dist = distribution_of(samples_us);
        run_p50_us.push(dist.p50);
        run_p95_us.push(dist.p95);
    }

    let p50_med = distribution_of(run_p50_us).p50;
    let p95_med = distribution_of(run_p95_us.clone()).p50;
    println!("{name}: p50={p50_med:.2} us  p95={p95_med:.2} us  (runs p95: {run_p95_us:.2?})");
}

fn run_keymap_bench() {
    let keymap = Keymap::with_defaults();
    let ks = parse_accel("Ctrl-Shift-O").unwrap();
    let mut samples_ns = Vec::with_capacity(1000);
    for _ in 0..1000 {
        let start = Instant::now();
        let hit = keymap.resolve_keystroke(HotkeyWindow::Grid, &ks, false, false);
        black_box(hit);
        samples_ns.push(start.elapsed().as_nanos() as f64);
    }
    let dist = distribution_of(samples_ns);
    println!(
        "shell.keymap.resolve_keystroke: p50={:.1} ns  p95={:.1} ns",
        dist.p50, dist.p95
    );
}

fn run_menu_i18n_bench() {
    let i18n = I18n::bundled();
    let bar = default_menu_bar();
    let mut ids = Vec::new();
    bar.collect_fluent_ids(&mut ids);
    let mut samples_us = Vec::with_capacity(200);
    for _ in 0..200 {
        let start = Instant::now();
        let mut total = 0usize;
        for &id in &ids {
            total += i18n.get(id).len();
        }
        black_box(total);
        samples_us.push(start.elapsed().as_secs_f64() * 1e6);
    }
    let dist = distribution_of(samples_us);
    println!(
        "shell.menu_bar.resolve_all_fluent ({} ids): p50={:.2} us  p95={:.2} us",
        ids.len(),
        dist.p50,
        dist.p95
    );
}

fn main() {
    run_scrub_bench("app.crash_reports.notice_3x10k_lines_keyed", true);
    run_scrub_bench("app.crash_reports.notice_3x10k_lines_unkeyed", false);
    run_keymap_bench();
    run_menu_i18n_bench();
}
