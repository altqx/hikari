#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_bench::{base64_payload, core_perf_ass, x264_stats};
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, MINIMUM_RUNS, MINIMUM_SAMPLES_PER_RUN, WARM_WARMUP,
    run as run_bench, wants_workload, write_report,
};
use hikari_perf::host;

struct Options {
    out: PathBuf,
    reference_hosts: Option<PathBuf>,
    only: Option<String>,
    filter: Option<String>,
    quick: bool,
    list: bool,
}

const USAGE: &str = "usage: hikari-perf-rust --out <report.json> [--reference-hosts <path>] \
                     [--only <workload>] [--filter <substr>] [--quick] [--list]";

const WORKLOADS: &[&str] = &[
    "core.ass_load.50k_lines",
    "core.ass_save.50k_lines",
    "core.ass_save.renderer.tlmode.50k_lines",
    "application.keyframes.open_50mib_x264_stats",
    "api.base64.encode.4m",
    "api.base64.decode.4m",
];

fn parse_options() -> Result<Options, String> {
    let mut out = None;
    let mut reference_hosts = None;
    let mut only = None;
    let mut filter = None;
    let mut quick = false;
    let mut list = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--reference-hosts" => reference_hosts = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            "--filter" => filter = args.next(),
            "--quick" => quick = true,
            "--list" => list = true,
            _ => return Err(USAGE.to_owned()),
        }
    }
    if list {
        return Ok(Options {
            out: PathBuf::new(),
            reference_hosts,
            only,
            filter,
            quick,
            list,
        });
    }
    let out = out.ok_or_else(|| USAGE.to_owned())?;
    Ok(Options {
        out,
        reference_hosts,
        only,
        filter,
        quick,
        list,
    })
}

fn spec_for(name: &str, quick: bool) -> BenchSpec {
    if quick {
        BenchSpec {
            name: name.to_owned(),
            runs: 1,
            samples_per_run: 1,
            warmup: Duration::ZERO,
            unit: BenchUnit::Us,
            heap_pass: true,
            heap_pass_ops: 25,
        }
    } else {
        BenchSpec {
            name: name.to_owned(),
            runs: MINIMUM_RUNS,
            samples_per_run: MINIMUM_SAMPLES_PER_RUN,
            warmup: WARM_WARMUP,
            unit: BenchUnit::Us,
            heap_pass: false,
            heap_pass_ops: 1,
        }
    }
}

fn selected(opts: &Options, name: &str) -> bool {
    wants_workload(opts.only.as_deref(), name)
        && opts.filter.as_deref().is_none_or(|sub| name.contains(sub))
}

fn run_all(opts: &Options) -> Result<Vec<BenchmarkResult>, String> {
    let mut results = Vec::new();

    if selected(opts, "core.ass_load.50k_lines") || selected(opts, "core.ass_save.50k_lines") {
        let script = core_perf_ass(50_000, false);
        if selected(opts, "core.ass_load.50k_lines") {
            let res = run_bench(&spec_for("core.ass_load.50k_lines", opts.quick), || {
                let loaded = load_ass(&script);
                assert_eq!(loaded.document.lines().count(), 50_000);
                loaded
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
        if selected(opts, "core.ass_save.50k_lines") {
            let doc = load_ass(&script).document;
            let expected_len = script.len();
            let res = run_bench(&spec_for("core.ass_save.50k_lines", opts.quick), || {
                let out = encode_ass(&doc, SaveOptions::default());
                assert_eq!(out.len(), expected_len);
                out
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if selected(opts, "core.ass_save.renderer.tlmode.50k_lines") {
        let script = core_perf_ass(50_000, true);
        let doc = load_ass(&script).document;
        let save_opts = SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        };
        let res = run_bench(
            &spec_for("core.ass_save.renderer.tlmode.50k_lines", opts.quick),
            || {
                let out = encode_ass(&doc, save_opts);
                assert!(!out.is_empty());
                out
            },
        )
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "application.keyframes.open_50mib_x264_stats") {
        let dir = std::env::temp_dir().join(format!("hikari-perf-kf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("x264_2pass.log.stats");
        let stats = x264_stats(50 * 1024 * 1024);
        std::fs::write(&path, &stats).map_err(|e| e.to_string())?;
        let res = run_bench(
            &spec_for("application.keyframes.open_50mib_x264_stats", opts.quick),
            || {
                let bytes = std::fs::read(&path).expect("reads stats fixture");
                let frames = hikari_keyframes::parse(&bytes);
                assert!(!frames.is_empty());
                frames
            },
        )
        .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        results.push(res);
    }

    if selected(opts, "api.base64.encode.4m") || selected(opts, "api.base64.decode.4m") {
        let raw = base64_payload(4 * 1024 * 1024);
        let encoded = hikari_base64::encode(&raw);
        let encoded_len = encoded.len();
        if selected(opts, "api.base64.encode.4m") {
            let res = run_bench(&spec_for("api.base64.encode.4m", opts.quick), || {
                let out = hikari_base64::encode(&raw);
                assert_eq!(out.len(), encoded_len);
                out
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
        if selected(opts, "api.base64.decode.4m") {
            let encoded_bytes = encoded.as_bytes();
            let raw_len = raw.len();
            let res = run_bench(&spec_for("api.base64.decode.4m", opts.quick), || {
                let out = hikari_base64::decode(encoded_bytes).expect("valid base64");
                assert_eq!(out.len(), raw_len);
                out
            })
            .map_err(|e| e.to_string())?;
            results.push(res);
        }
    }

    if results.is_empty() {
        return Err("no workloads matched selection".to_owned());
    }
    Ok(results)
}

fn main() -> ExitCode {
    let opts = match parse_options() {
        Ok(opts) => opts,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    if opts.list {
        for wl in WORKLOADS {
            println!("{wl}");
        }
        return ExitCode::SUCCESS;
    }
    let results = match run_all(&opts) {
        Ok(results) => results,
        Err(err) => {
            eprintln!("hikari-perf-rust: {err}");
            return ExitCode::FAILURE;
        }
    };
    let host_info = host::current();
    let calibrated = opts
        .reference_hosts
        .as_deref()
        .is_some_and(|p| host::is_calibrated(&host_info, p));
    if let Err(err) = write_report(&opts.out, &host_info, calibrated, results.clone()) {
        eprintln!("{}: {err}", opts.out.display());
        return ExitCode::FAILURE;
    }
    for r in &results {
        println!(
            "{}: p95 {:.2} {} (p50 {:.2} {}, spread {:.1}%)",
            r.name,
            r.p95,
            r.unit.as_str(),
            r.p50,
            r.unit.as_str(),
            r.p95_spread_percent
        );
    }
    ExitCode::SUCCESS
}
