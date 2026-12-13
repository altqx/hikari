use hikari_font_sys::LibassFontService;
use hikari_fonts::CachedTextMeasurePort;
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, run as run_bench, wants_workload, write_report,
};
use hikari_perf::host;
use hikari_seams::{TextMeasurePort, TextMeasureStyle};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::process::ExitCode;

fn sample_style() -> TextMeasureStyle {
    TextMeasureStyle {
        font_family: "DejaVu Sans".to_owned(),
        font_size: 40.0,
        bold: false,
        italic: false,
        underline: false,
        strikeout: false,
        scale_x: 100.0,
        scale_y: 100.0,
        spacing: 0.0,
        encoding: 1,
    }
}

fn sample_syllables(count: usize) -> Vec<String> {
    const PARTS: &[&str] = &[
        "ka", "ra", "o", "ke", "hi", "ka", "ri", "sub", "no", "de", "ef", "fe", "ct", "sha", "pe",
        "path", "mi", "ra", "i", "to", "ki", "me", "gu", "ru",
    ];
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(format!("{}{}", PARTS[i % PARTS.len()], i % 100));
    }
    out
}

fn main() -> ExitCode {
    let mut only: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--only" {
            let Some(val) = args.next() else {
                eprintln!("--only requires a workload name");
                return ExitCode::from(2);
            };
            only = Some(val);
        } else if arg == "--bench" {
            continue;
        } else if arg.starts_with("--") {
            eprintln!("unknown option: {arg}");
            return ExitCode::from(2);
        } else {
            positional.push(arg);
        }
    }
    if positional.is_empty() || positional.len() > 2 {
        eprintln!("usage: text_measure_perf [--only NAME] <report.json> [reference-hosts.json]");
        return ExitCode::from(2);
    }

    let report_path = PathBuf::from(&positional[0]);
    let style = sample_style();
    let syllables = sample_syllables(1_000);
    let syllable_refs: Vec<&str> = syllables.iter().map(String::as_str).collect();
    let service = LibassFontService::new();
    let mut results: Vec<BenchmarkResult> = Vec::new();

    if wants_workload(only.as_deref(), "fx.text_measure.1k_syllables") {
        CachedTextMeasurePort::clear_shared_cache();
        let port = service.text_measure_port();
        let mut sink = 0.0_f64;
        let spec = BenchSpec::standard("fx.text_measure.1k_syllables", BenchUnit::Us);
        let mut result = match run_bench(&spec, || {
            for _ in 0..2 {
                for syl in &syllables {
                    if let Some(ext) = port.measure(&style, syl) {
                        sink += ext.width;
                    }
                }
            }
            black_box(sink)
        }) {
            Ok(result) => result,
            Err(err) => {
                eprintln!("{err}");
                return ExitCode::from(1);
            }
        };
        assert!(sink > 0.0, "text_measure_perf produced zero width");
        let mut obs = BTreeMap::new();
        obs.insert("sink".to_owned(), if sink > 0.0 { 1.0 } else { 0.0 });
        obs.insert("shapedCalls".to_owned(), port.shaped_calls() as f64);
        result.observations = obs;
        results.push(result);
    }

    if wants_workload(only.as_deref(), "fx.text_measure.many_1k_syllables") {
        CachedTextMeasurePort::clear_shared_cache();
        let port = service.text_measure_port();
        let mut scratch = Vec::with_capacity(syllables.len());
        let mut sink = 0.0_f64;
        let spec = BenchSpec::standard("fx.text_measure.many_1k_syllables", BenchUnit::Us);
        let mut result = match run_bench(&spec, || {
            for _ in 0..2 {
                port.measure_many(&style, &syllable_refs, &mut scratch);
                for e in scratch.iter().flatten() {
                    sink += e.width;
                }
            }
            black_box(sink)
        }) {
            Ok(result) => result,
            Err(err) => {
                eprintln!("{err}");
                return ExitCode::from(1);
            }
        };
        assert!(sink > 0.0, "text_measure_perf produced zero width");
        let mut obs = BTreeMap::new();
        obs.insert("sink".to_owned(), if sink > 0.0 { 1.0 } else { 0.0 });
        obs.insert("shapedCalls".to_owned(), port.shaped_calls() as f64);
        result.observations = obs;
        results.push(result);
    }

    for r in &results {
        println!(
            "{}: p50={:.2} {} p95={:.2} {} max={:.2} {} (spread={:.1}%, sink={:?}, shaped={:?})",
            r.name,
            r.p50,
            r.unit.as_str(),
            r.p95,
            r.unit.as_str(),
            r.max,
            r.unit.as_str(),
            r.p95_spread_percent,
            r.observations.get("sink"),
            r.observations.get("shapedCalls"),
        );
    }
    let host_info = host::current();
    if let Err(err) = write_report(&report_path, &host_info, false, results) {
        eprintln!("failed to write report: {err}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
