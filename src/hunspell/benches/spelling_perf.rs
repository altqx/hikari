use hikari_hunspell::{HunspellBackend, hunspell_spelling_loader};
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, RunSummary, WARM_WARMUP, run as run_bench,
    wants_workload, write_report,
};
use hikari_perf::host;
use hikari_spelling::{
    SpellChecker, SpellMarks, SpellScratch, SpellStatus, available_dictionaries,
    legacy_spelling_text,
};
use hikari_subtitle::SubtitleFormat;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const ENGLISH: &[&str] = &[
    "the",
    "quick",
    "brown",
    "fox",
    "jumps",
    "over",
    "lazy",
    "dog",
    "you",
    "know",
    "what",
    "happened",
    "yesterday",
    "night",
    "we",
    "should",
    "leave",
    "before",
    "they",
    "come",
    "back",
    "teh",
    "wrold",
    "recieve",
];
const POLISH: &[&str] = &[
    "nie",
    "wiem",
    "co",
    "się",
    "stało",
    "wczoraj",
    "dziękuję",
    "bardzo",
    "musimy",
    "iść",
    "zanim",
    "wrócą",
    "dziekuje",
    "wczorja",
];
const KOREAN: &[&str] = &[
    "안녕하세요",
    "감사합니다",
    "사랑해요",
    "괜찮아요",
    "어제",
    "무슨",
    "일이",
    "있었어요",
    "안녕하세묘",
];
const TAMIL: &[&str] = &["வணக்கம்", "நன்றி", "நேற்று", "என்ன", "நடந்தது", "வணக்கமம்"];
const THAI: &[&str] = &["สวัสดี", "ขอบคุณ", "เมื่อวาน", "เกิด", "อะไร", "ขึ้น"];
const SYLLABLES: &[&str] = &[
    "ka", "zu", "ki", "ta", "ke", "shi", "mi", "no", "ru", "ha", "ya", "to", "ri", "se", "na",
];

// Standard MT19937 matching C++ std::mt19937(474) so the 5,000-line corpus is identical to qt-final.
struct Mt19937 {
    mt: [u32; 624],
    index: usize,
}

impl Mt19937 {
    fn new(seed: u32) -> Self {
        let mut mt = [0u32; 624];
        mt[0] = seed;
        for i in 1..624 {
            mt[i] = 1812433253u32
                .wrapping_mul(mt[i - 1] ^ (mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        Self { mt, index: 624 }
    }

    fn twist(&mut self) {
        for i in 0..624 {
            let y = (self.mt[i] & 0x8000_0000) | (self.mt[(i + 1) % 624] & 0x7fff_ffff);
            let mut x = self.mt[(i + 397) % 624] ^ (y >> 1);
            if y & 1 != 0 {
                x ^= 0x9908_b0df;
            }
            self.mt[i] = x;
        }
        self.index = 0;
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            self.twist();
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }
}

fn generate_lines(count: usize) -> Vec<String> {
    let mut rng = Mt19937::new(474);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let mut name = String::with_capacity(12);
        for _ in 0..3 {
            let s = SYLLABLES[(rng.next_u32() as usize) % SYLLABLES.len()];
            name.push_str(s);
        }
        let first = name.as_bytes()[0].to_ascii_uppercase();
        let capitalized = format!("{}{}", first as char, &name[1..]);
        let mut line = String::with_capacity(128);
        if i % 7 == 0 {
            line.push_str(r"{\i1}");
        }
        line.push_str(&capitalized);
        line.push(',');
        let kind = rng.next_u32() % 20;
        let other = if kind < 4 {
            POLISH
        } else if kind < 6 {
            KOREAN
        } else if kind < 7 {
            TAMIL
        } else if kind < 8 {
            THAI
        } else {
            ENGLISH
        };
        for w in 0..8 {
            let words = if w % 3 == 2 { ENGLISH } else { other };
            line.push(' ');
            line.push_str(words[(rng.next_u32() as usize) % words.len()]);
        }
        line.push_str(r"!\N");
        line.push_str(ENGLISH[(rng.next_u32() as usize) % ENGLISH.len()]);
        line.push(' ');
        line.push_str(other[(rng.next_u32() as usize) % other.len()]);
        line.push('.');
        out.push(line);
    }
    out
}

fn once_ms(
    name: String,
    milliseconds: f64,
    observations: BTreeMap<String, f64>,
) -> BenchmarkResult {
    BenchmarkResult {
        name,
        unit: BenchUnit::Ms,
        p50: milliseconds,
        p95: milliseconds,
        max: milliseconds,
        p95_spread_percent: 0.0,
        runs: vec![RunSummary {
            samples: 1,
            p50: milliseconds,
            p95: milliseconds,
            max: milliseconds,
        }],
        observations,
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

struct Options {
    out: Option<PathBuf>,
    reference_hosts: Option<PathBuf>,
    folder: PathBuf,
    only: Option<String>,
}

fn parse_options() -> Result<Options, String> {
    let mut out = None;
    let mut reference_hosts = None;
    let mut folder = repo_root().join("tests/fixtures/spelling");
    let mut only = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--reference-hosts" => reference_hosts = args.next().map(PathBuf::from),
            "--dir" => {
                if let Some(dir) = args.next() {
                    folder = PathBuf::from(dir);
                }
            }
            "--only" => only = args.next(),
            "--bench" => {}
            _ => {
                return Err(
                    "usage: spelling_perf [--out <report.json>] [--reference-hosts <path>] \
                     [--dir <dictionary-folder>] [--only <workload>]"
                        .to_owned(),
                );
            }
        }
    }
    Ok(Options {
        out,
        reference_hosts,
        folder,
        only,
    })
}

fn main() -> ExitCode {
    let opts = match parse_options() {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };
    let primary = if opts.folder.join("en_US.dic").exists() {
        "en_US"
    } else {
        "en_TEST"
    };
    let mut results = Vec::new();

    let mut symbols = available_dictionaries(&opts.folder);
    symbols.sort();
    for symbol in symbols {
        let name = format!("spelling.load.{symbol}");
        if !wants_workload(opts.only.as_deref(), &name) {
            continue;
        }
        let aff = opts.folder.join(format!("{symbol}.aff"));
        let dic = opts.folder.join(format!("{symbol}.dic"));
        let start = Instant::now();
        let (backend, c_elapsed) =
            HunspellBackend::open_timed(&aff, &dic).expect("open hunspell dict");
        let total_ms = start.elapsed().as_secs_f64() * 1000.0;
        let c_ms = c_elapsed.as_secs_f64() * 1000.0;
        black_box(backend);
        let mut obs = BTreeMap::new();
        obs.insert("hunspellCreateMs".to_owned(), c_ms);
        obs.insert("rustWrapperMs".to_owned(), (total_ms - c_ms).max(0.0));
        results.push(once_ms(name, total_ms, obs));
    }

    let chain = [
        "spelling.start",
        "spelling.first_pass_5000",
        "spelling.first_pass_waiting_5000",
        "spelling.cached_pass_5000",
        "spelling.cached_line",
    ];
    if chain
        .iter()
        .any(|w| wants_workload(opts.only.as_deref(), w))
    {
        let spelling = legacy_spelling_text(true);
        let file = generate_lines(5000);
        let mut scratch = SpellScratch::new();
        let mut marks_buf = SpellMarks::default();

        let mut grid =
            SpellChecker::from_folder(opts.folder.clone(), Some(hunspell_spelling_loader()));
        let start = Instant::now();
        if grid.initialize(primary) != SpellStatus::Ready {
            eprintln!("failed to initialize primary dictionary {primary}");
            return ExitCode::FAILURE;
        }
        let start_ms = start.elapsed().as_secs_f64() * 1000.0;
        if wants_workload(opts.only.as_deref(), "spelling.start") {
            results.push(once_ms(
                "spelling.start".to_owned(),
                start_ms,
                BTreeMap::new(),
            ));
        }

        let mut pass5000 = |checker: &mut SpellChecker, wait: bool| -> usize {
            let mut count = 0usize;
            for line in &file {
                checker.editor_marks_into(
                    line,
                    SubtitleFormat::Ass,
                    &spelling,
                    wait,
                    &mut scratch,
                    &mut marks_buf,
                );
                count += marks_buf.len();
            }
            count
        };

        let start = Instant::now();
        let grid_marks = pass5000(&mut grid, false);
        let first_pass_ms = start.elapsed().as_secs_f64() * 1000.0;
        if wants_workload(opts.only.as_deref(), "spelling.first_pass_5000") {
            results.push(once_ms(
                "spelling.first_pass_5000".to_owned(),
                first_pass_ms,
                BTreeMap::new(),
            ));
        }

        let mut checker =
            SpellChecker::from_folder(opts.folder.clone(), Some(hunspell_spelling_loader()));
        if checker.initialize(primary) != SpellStatus::Ready {
            eprintln!("failed to initialize primary dictionary {primary}");
            return ExitCode::FAILURE;
        }
        let start = Instant::now();
        let first_marks = pass5000(&mut checker, true);
        let first_wait_ms = start.elapsed().as_secs_f64() * 1000.0;
        if wants_workload(opts.only.as_deref(), "spelling.first_pass_waiting_5000") {
            results.push(once_ms(
                "spelling.first_pass_waiting_5000".to_owned(),
                first_wait_ms,
                BTreeMap::new(),
            ));
        }

        let mut cached_ms = f64::INFINITY;
        let mut cached_marks = 0usize;
        for _ in 0..5 {
            let start = Instant::now();
            cached_marks = pass5000(&mut checker, false);
            cached_ms = cached_ms.min(start.elapsed().as_secs_f64() * 1000.0);
        }
        if wants_workload(opts.only.as_deref(), "spelling.cached_pass_5000") {
            results.push(once_ms(
                "spelling.cached_pass_5000".to_owned(),
                cached_ms,
                BTreeMap::new(),
            ));
        }

        if wants_workload(opts.only.as_deref(), "spelling.cached_line") {
            let mut at = 0usize;
            let spec = BenchSpec {
                name: "spelling.cached_line".to_owned(),
                runs: 5,
                samples_per_run: 1000,
                warmup: WARM_WARMUP,
                unit: BenchUnit::Us,
                heap_pass: false,
                heap_pass_ops: 1,
            };
            let res = run_bench(&spec, || {
                let line = &file[at % file.len()];
                at += 1;
                checker.editor_marks_into(
                    line,
                    SubtitleFormat::Ass,
                    &spelling,
                    false,
                    &mut scratch,
                    &mut marks_buf,
                );
                assert!(marks_buf.len() <= 1000);
                marks_buf.len()
            })
            .expect("spelling.cached_line bench");
            results.push(res);
        }

        println!(
            "marked words, first pass: {grid_marks}, waiting: {first_marks}, cached pass: {cached_marks}"
        );
    }

    if results.is_empty() {
        eprintln!("spelling_perf: no workloads matched");
        return ExitCode::from(2);
    }

    if let Some(out) = &opts.out {
        let host_info = host::current();
        let calibrated = opts
            .reference_hosts
            .as_deref()
            .is_some_and(|p| host::is_calibrated(&host_info, p));
        if let Err(err) = write_report(out, &host_info, calibrated, results.clone()) {
            eprintln!("{}: {err}", out.display());
            return ExitCode::FAILURE;
        }
    }

    for r in &results {
        print!(
            "{}: p95 {:.3} {} (p50 {:.3} {})",
            r.name,
            r.p95,
            r.unit.as_str(),
            r.p50,
            r.unit.as_str()
        );
        if let Some(c_ms) = r.observations.get("hunspellCreateMs") {
            let rust_ms = r.observations.get("rustWrapperMs").copied().unwrap_or(0.0);
            print!(" [Hunspell_create: {c_ms:.3} ms, Rust wrapper: {rust_ms:.3} ms]");
        }
        println!();
    }
    ExitCode::SUCCESS
}
