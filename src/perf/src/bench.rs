use std::collections::BTreeMap;
use std::fmt;
use std::hint::black_box;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::host::Host;
use crate::stats::{Distribution, distribution_of};

pub const MINIMUM_RUNS: usize = 5;
pub const MINIMUM_SAMPLES_PER_RUN: usize = 200;
pub const WARM_WARMUP: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BenchUnit {
    #[serde(rename = "µs")]
    Us,
    #[serde(rename = "ms")]
    Ms,
    #[serde(rename = "MiB")]
    MiB,
}

impl BenchUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Us => "µs",
            Self::Ms => "ms",
            Self::MiB => "MiB",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BenchSpec {
    pub name: String,
    pub runs: usize,
    pub samples_per_run: usize,
    pub warmup: Duration,
    pub unit: BenchUnit,
    pub heap_pass: bool,
    pub heap_pass_ops: usize,
}

impl BenchSpec {
    pub fn standard(name: impl Into<String>, unit: BenchUnit) -> Self {
        Self {
            name: name.into(),
            runs: MINIMUM_RUNS,
            samples_per_run: MINIMUM_SAMPLES_PER_RUN,
            warmup: WARM_WARMUP,
            unit,
            heap_pass: false,
            heap_pass_ops: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BenchError {
    TooFewRuns { name: String, minimum: usize },
    TooFewSamples { name: String, minimum: usize },
    ZeroOps { name: String },
}

impl fmt::Display for BenchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFewRuns { name, minimum } => {
                write!(f, "{name}: needs at least {minimum} runs")
            }
            Self::TooFewSamples { name, minimum } => {
                write!(f, "{name}: needs at least {minimum} samples per run")
            }
            Self::ZeroOps { name } => write!(f, "{name}: heap pass needs at least 1 op"),
        }
    }
}

impl std::error::Error for BenchError {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub samples: usize,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
}

impl From<Distribution> for RunSummary {
    fn from(d: Distribution) -> Self {
        Self {
            samples: d.samples,
            p50: d.p50,
            p95: d.p95,
            max: d.max,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkResult {
    pub name: String,
    pub unit: BenchUnit,
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
    pub p95_spread_percent: f64,
    pub runs: Vec<RunSummary>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub observations: BTreeMap<String, f64>,
}

impl BenchmarkResult {
    pub fn from_runs(
        name: impl Into<String>,
        unit: BenchUnit,
        runs: Vec<RunSummary>,
        observations: BTreeMap<String, f64>,
    ) -> Self {
        let p50s: Vec<f64> = runs.iter().map(|r| r.p50).collect();
        let p95s: Vec<f64> = runs.iter().map(|r| r.p95).collect();
        let maxs: Vec<f64> = runs.iter().map(|r| r.max).collect();
        let min_p95 = p95s.iter().copied().fold(f64::INFINITY, f64::min);
        let max_p95 = p95s.iter().copied().fold(0.0_f64, f64::max);
        let p95_spread_percent = if min_p95 > 0.0 {
            (max_p95 - min_p95) / min_p95 * 100.0
        } else {
            0.0
        };
        Self {
            name: name.into(),
            unit,
            p50: distribution_of(p50s).p50,
            p95: distribution_of(p95s).p50,
            max: distribution_of(maxs).max,
            p95_spread_percent,
            runs,
            observations,
        }
    }
}

fn validate(spec: &BenchSpec) -> Result<(), BenchError> {
    if spec.heap_pass {
        if spec.heap_pass_ops == 0 {
            return Err(BenchError::ZeroOps {
                name: spec.name.clone(),
            });
        }
        return Ok(());
    }
    if spec.runs < MINIMUM_RUNS {
        return Err(BenchError::TooFewRuns {
            name: spec.name.clone(),
            minimum: MINIMUM_RUNS,
        });
    }
    if spec.samples_per_run < MINIMUM_SAMPLES_PER_RUN {
        return Err(BenchError::TooFewSamples {
            name: spec.name.clone(),
            minimum: MINIMUM_SAMPLES_PER_RUN,
        });
    }
    Ok(())
}

fn duration_in_unit(elapsed: Duration, unit: BenchUnit) -> f64 {
    let secs = elapsed.as_secs_f64();
    match unit {
        BenchUnit::Us => secs * 1_000_000.0,
        BenchUnit::Ms => secs * 1_000.0,
        BenchUnit::MiB => secs * 1_000.0,
    }
}

/// Runs `op` under the contract minimums (5 runs × 200 samples after warmup) and returns
/// the median run's p50/p95/max plus p95 spread across runs.
pub fn run<T>(spec: &BenchSpec, mut op: impl FnMut() -> T) -> Result<BenchmarkResult, BenchError> {
    run_with_setup(spec, || (), |()| op())
}

/// Like [`run`], running `setup` outside each timed sample.
pub fn run_with_setup<S, T>(
    spec: &BenchSpec,
    mut setup: impl FnMut() -> S,
    mut op: impl FnMut(S) -> T,
) -> Result<BenchmarkResult, BenchError> {
    validate(spec)?;

    if spec.heap_pass {
        let mut samples = Vec::with_capacity(spec.heap_pass_ops);
        for _ in 0..spec.heap_pass_ops {
            let state = setup();
            let start = Instant::now();
            let out = black_box(op(state));
            let elapsed = start.elapsed();
            drop(out);
            samples.push(duration_in_unit(elapsed, spec.unit));
        }
        let dist = distribution_of(samples);
        return Ok(BenchmarkResult {
            name: spec.name.clone(),
            unit: spec.unit,
            p50: dist.p50,
            p95: dist.p95,
            max: dist.max,
            p95_spread_percent: 0.0,
            runs: vec![dist.into()],
            observations: BTreeMap::new(),
        });
    }

    if !spec.warmup.is_zero() {
        let warm_start = Instant::now();
        while warm_start.elapsed() < spec.warmup {
            let state = setup();
            let out = black_box(op(state));
            drop(out);
        }
    }

    let mut run_summaries = Vec::with_capacity(spec.runs);
    for _ in 0..spec.runs {
        let mut samples = Vec::with_capacity(spec.samples_per_run);
        for _ in 0..spec.samples_per_run {
            let state = setup();
            let start = Instant::now();
            let out = black_box(op(state));
            let elapsed = start.elapsed();
            drop(out);
            samples.push(duration_in_unit(elapsed, spec.unit));
        }
        run_summaries.push(RunSummary::from(distribution_of(samples)));
    }

    Ok(BenchmarkResult::from_runs(
        spec.name.clone(),
        spec.unit,
        run_summaries,
        BTreeMap::new(),
    ))
}

pub fn memory_result(
    name: impl Into<String>,
    p50_mib: f64,
    p95_mib: f64,
    max_mib: f64,
    observations: BTreeMap<String, f64>,
) -> BenchmarkResult {
    BenchmarkResult {
        name: name.into(),
        unit: BenchUnit::MiB,
        p50: p50_mib,
        p95: p95_mib,
        max: max_mib,
        p95_spread_percent: 0.0,
        runs: vec![RunSummary {
            samples: 1,
            p50: p50_mib,
            p95: p95_mib,
            max: max_mib,
        }],
        observations,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchHost {
    pub cpu: String,
    pub logical_cores: usize,
    pub os: String,
    pub compiler: String,
    pub fingerprint: String,
}

impl From<&Host> for BenchHost {
    fn from(host: &Host) -> Self {
        Self {
            cpu: host.cpu.clone(),
            logical_cores: host.logical_cores,
            os: host.os.clone(),
            compiler: host.compiler.clone(),
            fingerprint: host.fingerprint(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReport {
    pub host: BenchHost,
    pub calibrated: bool,
    pub benchmarks: Vec<BenchmarkResult>,
}

pub fn write_report(
    path: &Path,
    host: &Host,
    calibrated: bool,
    benchmarks: Vec<BenchmarkResult>,
) -> io::Result<()> {
    let report = BenchReport {
        host: BenchHost::from(host),
        calibrated,
        benchmarks,
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&report)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    std::fs::write(path, json + "\n")
}

#[derive(Debug, Default)]
pub struct BenchArgs {
    pub out: Option<PathBuf>,
    pub only: Option<String>,
}

impl BenchArgs {
    pub fn parse() -> Self {
        let mut parsed = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--out" => parsed.out = args.next().map(PathBuf::from),
                "--only" => parsed.only = args.next(),
                _ => {}
            }
        }
        parsed
    }
}

pub fn wants_workload(only: Option<&str>, workload: &str) -> bool {
    only.is_none_or(|filter| filter == workload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_specs_below_contract_minimums() {
        let mut short_runs = BenchSpec::standard("demo.short_runs", BenchUnit::Us);
        short_runs.runs = 4;
        assert!(matches!(
            run(&short_runs, || 1usize),
            Err(BenchError::TooFewRuns { minimum: 5, .. })
        ));

        let mut short_samples = BenchSpec::standard("demo.short_samples", BenchUnit::Us);
        short_samples.samples_per_run = 199;
        assert!(matches!(
            run(&short_samples, || 1usize),
            Err(BenchError::TooFewSamples { minimum: 200, .. })
        ));
    }

    #[test]
    fn heap_pass_runs_a_fixed_count_without_warmup_or_minimums() {
        let spec = BenchSpec {
            name: "demo.heap_pass".into(),
            runs: 1,
            samples_per_run: 1,
            warmup: Duration::from_secs(60),
            unit: BenchUnit::Us,
            heap_pass: true,
            heap_pass_ops: 3,
        };
        let mut calls = 0usize;
        let result = run(&spec, || {
            calls += 1;
            calls
        })
        .expect("heap pass succeeds");
        assert_eq!(calls, 3);
        assert_eq!(result.runs.len(), 1);
        assert_eq!(result.runs[0].samples, 3);
    }

    #[test]
    fn runs_standard_benchmark_and_writes_json_report() {
        let mut spec = BenchSpec::standard("demo.noop", BenchUnit::Us);
        spec.warmup = Duration::ZERO;
        let result = run(&spec, || 42u64).expect("runs");
        assert_eq!(result.runs.len(), MINIMUM_RUNS);
        assert!(
            result
                .runs
                .iter()
                .all(|r| r.samples == MINIMUM_SAMPLES_PER_RUN)
        );
        assert!(result.p95 >= result.p50);

        let dir = std::env::temp_dir().join(format!("hikari-bench-test-{}", std::process::id()));
        let path = dir.join("bench.json");
        write_report(&path, &Host::default(), false, vec![result]).expect("writes report");
        let parsed: BenchReport =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("reads report"))
                .expect("valid json");
        assert_eq!(parsed.benchmarks.len(), 1);
        assert_eq!(parsed.benchmarks[0].name, "demo.noop");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
