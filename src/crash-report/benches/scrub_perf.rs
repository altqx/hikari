#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use hikari_crash_report::{
    CrashReports, CrashReportsConfig, LogSeverity, ReportEvents, TelemetrySink,
};
use hikari_perf::bench::{BenchSpec, BenchUnit, run, wants_workload};
use hikari_settings::{MemoryStorage, Settings};
use serde_json::{Map, Value};

const FILES: usize = 3;
const LINES_PER_FILE: usize = 10_000;

struct BenchLine {
    text: String,
    translation: String,
}

struct NullTelemetry;

impl TelemetrySink for NullTelemetry {
    fn active(&self) -> bool {
        false
    }

    fn can_send_reports(&self) -> bool {
        false
    }

    fn capture(&mut self, _event: &str, _properties: Map<String, Value>) -> bool {
        false
    }

    fn begin_send_report(&mut self, _events: ReportEvents) -> bool {
        false
    }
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

fn run_mode(name: &str, keyed: bool) {
    let files = open_files();
    let settings = Rc::new(RefCell::new(Settings::new(MemoryStorage::default())));
    let telemetry = NullTelemetry;
    let mut reports = CrashReports::new(settings, &telemetry, CrashReportsConfig::default());
    reports.set_known(
        Box::new(|| {
            vec![
                "Episode 01.ass".to_owned(),
                "Episode 02.ass".to_owned(),
                "Episode 03.ass".to_owned(),
            ]
        }),
        {
            let files = Arc::clone(&files);
            Box::new(move || texts_as_the_app_gives_them(&files))
        },
        keyed.then(|| Box::new(|| vec![1u64, 1, 0, 2, 1, 0, 3, 1, 0]) as _),
    );

    for i in 0..100 {
        let body = format!(
            "macro printed: Kenta waits at the station, line 1.{}",
            i % LINES_PER_FILE
        );
        reports.entry_added(
            "12:00:00",
            LogSeverity::Warning,
            "Automation",
            &body,
            "details line one\ndetails line two",
        );
    }
    assert!(
        !reports.log_tail().join("\n").contains("Kenta waits"),
        "known subtitle line leaked into scrubbed log tail"
    );

    let spec = BenchSpec::standard(name, BenchUnit::Us);

    let mut i = 0usize;
    let result = run(&spec, || {
        let body = format!(
            "macro printed: Kenta waits at the station, line 1.{}",
            i % LINES_PER_FILE
        );
        i += 1;
        reports.entry_added(
            "12:00:00",
            LogSeverity::Warning,
            "Automation",
            &body,
            "details line one\ndetails line two",
        );
        reports.log_tail().len()
    })
    .expect("scrub_perf run");

    let mut p50s: Vec<f64> = result.runs.iter().map(|r| r.p50).collect();
    let mut p95s: Vec<f64> = result.runs.iter().map(|r| r.p95).collect();
    p50s.sort_by(f64::total_cmp);
    p95s.sort_by(f64::total_cmp);
    let med_p50 = p50s[p50s.len() / 2];
    let med_p95 = p95s[p95s.len() / 2];
    let runs_str: Vec<String> = result
        .runs
        .iter()
        .map(|r| format!("{:.2}", r.p95))
        .collect();
    println!(
        "{name}: median p95={med_p95:.2} us  p50={med_p50:.2} us  spread={:.1}%  runs=[{}]",
        result.p95_spread_percent,
        runs_str.join(", ")
    );
}

fn main() {
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--only" {
            only = args.next();
        }
    }
    for (name, keyed) in [
        ("app.crash_reports.notice_3x10k_lines_keyed", true),
        ("app.crash_reports.notice_3x10k_lines_unkeyed", false),
    ] {
        if wants_workload(only.as_deref(), name) {
            run_mode(name, keyed);
        }
    }
}
