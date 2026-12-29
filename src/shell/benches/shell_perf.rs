#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use hikari_i18n::I18n;
use hikari_perf::stats::distribution_of;
use hikari_shell::{HotkeyWindow, Keymap, default_menu_bar, parse_accel};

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
    run_keymap_bench();
    run_menu_i18n_bench();
}
