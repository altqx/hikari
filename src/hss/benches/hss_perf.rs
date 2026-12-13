#![forbid(unsafe_code)]

use std::hint::black_box;
use std::time::Instant;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_hss::{CompileOptions, NoopGeneratorProvider, compile_to_ass, encode_hss, parse_hss};

const LINES: usize = 50_000;

fn ass_timestamp(ms: u64) -> String {
    let total_cs = ms / 10;
    let cs = total_cs % 100;
    let secs = total_cs / 100;
    let s = secs % 60;
    let m = (secs / 60) % 60;
    let h = secs / 3_600;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn core_perf_ass(lines: usize) -> Vec<u8> {
    let mut s = String::with_capacity(lines * 96 + 128);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let start = i as u64 * 1_000;
        let end = start + 900;
        s.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{{\\i1}}Line {i}{{\\i0}} with some text\n",
            ass_timestamp(start),
            ass_timestamp(end)
        ));
    }
    s.into_bytes()
}

fn hss_timestamp(ms: u64) -> String {
    let secs = ms / 1_000;
    let frac = ms % 1_000;
    let h = secs / 3_600;
    let m = (secs / 60) % 60;
    let sc = secs % 60;
    let mut out = if h > 0 {
        format!("{h}:{m:02}:{sc:02}")
    } else if m > 0 {
        format!("{m}:{sc:02}")
    } else {
        format!("{sc}")
    };
    if frac > 0 {
        let mut f = format!("{frac:03}");
        while f.ends_with('0') {
            f.pop();
        }
        out.push('.');
        out.push_str(&f);
    }
    out
}

fn core_perf_hss(lines: usize) -> Vec<u8> {
    const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut s = String::with_capacity(lines * 96 + 64);
    s.push_str("HikariSub Source 1\nseed: a2b3c4d5\n");
    for i in 0..lines {
        let mut id = [b'a'; 8];
        let mut v = i;
        for slot in id.iter_mut().rev() {
            *slot = BASE32[v & 31];
            v >>= 5;
        }
        let id_str = std::str::from_utf8(&id).expect("ASCII base32");
        let start = i as u64 * 1_000;
        let end = start + 900;
        s.push_str(&format!(
            "\n@{id_str} {} {}\nstyle: Default\n> {{\\i1}}Line {i}{{\\i0}} with some text\n",
            hss_timestamp(start),
            hss_timestamp(end)
        ));
    }
    s.into_bytes()
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn run_bench<T>(name: &str, runs: usize, warmup: usize, samples: usize, mut op: impl FnMut() -> T) {
    let mut run_p50s = Vec::with_capacity(runs);
    let mut run_p95s = Vec::with_capacity(runs);
    for _ in 0..runs {
        for _ in 0..warmup {
            black_box(op());
        }
        let mut times_ms = Vec::with_capacity(samples);
        for _ in 0..samples {
            let start = Instant::now();
            black_box(op());
            times_ms.push(start.elapsed().as_secs_f64() * 1_000.0);
        }
        times_ms.sort_by(f64::total_cmp);
        run_p50s.push(percentile(&times_ms, 0.50));
        run_p95s.push(percentile(&times_ms, 0.95));
    }
    run_p50s.sort_by(f64::total_cmp);
    run_p95s.sort_by(f64::total_cmp);
    let med_p50 = run_p50s[runs / 2];
    let med_p95 = run_p95s[runs / 2];
    let spread = if med_p95 > 0.0 {
        (run_p95s[runs - 1] - run_p95s[0]) / med_p95 * 100.0
    } else {
        0.0
    };
    println!("{name}: p50={med_p50:.2} ms  p95={med_p95:.2} ms  spread={spread:.1}%");
}

fn main() {
    let quick = std::env::args().any(|a| a == "--quick");
    let (runs, warmup, samples) = if quick { (3, 1, 5) } else { (5, 3, 20) };

    let ass_script = core_perf_ass(LINES);
    let ass_doc = load_ass(&ass_script).document;
    let hss_script = core_perf_hss(LINES);
    let hss_doc = parse_hss(&hss_script).document;
    let compile_opts = CompileOptions::default();

    run_bench("core.ass_load.50k_lines", runs, warmup, samples, || {
        let loaded = load_ass(&ass_script);
        assert_eq!(loaded.document.lines().count(), LINES);
        loaded
    });
    run_bench("core.ass_save.50k_lines", runs, warmup, samples, || {
        let out = encode_ass(&ass_doc, SaveOptions::default());
        assert_eq!(out.len(), ass_script.len());
        out
    });
    run_bench("core.hss_parse.50k_lines", runs, warmup, samples, || {
        let parsed = parse_hss(&hss_script);
        assert_eq!(parsed.document.blocks.len(), LINES);
        parsed
    });
    run_bench("core.hss_write.50k_lines", runs, warmup, samples, || {
        let out = encode_hss(&hss_doc);
        assert_eq!(out.len(), hss_script.len());
        out
    });
    run_bench(
        "core.hss_compile_to_ass.50k_lines",
        runs,
        warmup,
        samples,
        || {
            let compiled = compile_to_ass(&hss_doc, None, &NoopGeneratorProvider, &compile_opts)
                .expect("50k fixture compiles");
            assert!(!compiled.ass_bytes.is_empty());
            compiled
        },
    );
}
