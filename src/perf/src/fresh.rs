use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::report::{FreshResult, SpanResult};
use crate::stats::distribution_of;
use crate::trace::{self, TraceEvent};

/// Contract C/W rule: startup and open take 20 independent fresh-process samples.
pub const MINIMUM_FRESH_SAMPLES: usize = 20;
/// The span start every fresh sample has: the moment the runner started the process.
pub const SPAWN_EVENT: &str = "spawn";
/// Written by the runner before the start, in wall-clock ns. The app's `process_start wall=` turns it into
/// `spawn` on the app's steady clock, which a Rust process cannot read without `unsafe`.
pub const SPAWN_WALL_EVENT: &str = "spawn.wall";
pub const PROCESS_START_EVENT: &str = "process_start";
pub const TRACE_VARIABLE: &str = "HIKARISUB_PERF_TRACE";

pub struct FreshCommand {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    /// Set on top of the runner's own environment.
    pub environment: Vec<(String, String)>,
}

pub struct FreshSpec<'a> {
    pub name: String,
    pub samples: usize,
    /// A check that reports only how many samples failed, with no distribution, may go below 20.
    pub minimum_samples: usize,
    /// Unmeasured runs first, for W: caches primed once. They get negative sample numbers.
    pub priming_runs: usize,
    /// Called once per sample before the spawn; anything it prepares stays out of the measurement.
    pub command: Box<dyn FnMut(i64) -> FreshCommand + 'a>,
    pub spans: Vec<(String, String)>,
    /// The `<event>` of a `memory.<event>` line with rss=, peak= and private= values.
    pub memory_event: Option<String>,
    pub timeout: Duration,
    /// Each sample keeps its trace and output here as `<name>-<sample>.trace` and `.log`.
    pub trace_folder: PathBuf,
}

#[derive(Debug)]
pub enum FreshError {
    TooFewSamples {
        name: String,
        minimum: usize,
    },
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
}

impl fmt::Display for FreshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFewSamples { name, minimum } => {
                write!(f, "{name}: needs {minimum} samples")
            }
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for FreshError {}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> FreshError + '_ {
    move |error| FreshError::Io {
        path: path.to_owned(),
        error,
    }
}

fn wall_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Adds `spawn` on the app's steady clock when the trace has `spawn.wall` and `process_start wall=`.
pub fn resolve_spawn(trace: &mut Vec<TraceEvent>) {
    if trace::first(trace, SPAWN_EVENT).is_some() {
        return;
    }
    let Some(spawn_wall) = trace::first(trace, SPAWN_WALL_EVENT).map(|e| e.ns) else {
        return;
    };
    let Some((start_ns, start_wall)) = trace::first(trace, PROCESS_START_EVENT)
        .and_then(|e| e.values.get("wall").map(|wall| (e.ns, *wall)))
    else {
        return;
    };
    trace.push(TraceEvent {
        name: SPAWN_EVENT.to_owned(),
        ns: start_ns - (start_wall - spawn_wall),
        values: Default::default(),
    });
}

enum Outcome {
    Exited(bool),
    TimedOut,
}

fn wait(child: &mut std::process::Child, timeout: Duration) -> std::io::Result<Outcome> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Outcome::Exited(status.success()));
        }
        if started.elapsed() > timeout {
            child.kill()?;
            child.wait()?;
            return Ok(Outcome::TimedOut);
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn mib(bytes: i64) -> f64 {
    bytes as f64 / 1_048_576.0
}

/// A sample that times out, fails to start, exits non-zero or misses a span's event counts as a failure and
/// adds no numbers; so does a failed priming run.
pub fn run_fresh(spec: &mut FreshSpec<'_>) -> Result<FreshResult, FreshError> {
    if spec.samples < spec.minimum_samples {
        return Err(FreshError::TooFewSamples {
            name: spec.name.clone(),
            minimum: spec.minimum_samples,
        });
    }
    fs::create_dir_all(&spec.trace_folder).map_err(io_error(&spec.trace_folder))?;
    let mut failures = 0;
    let mut spans: Vec<Vec<f64>> = vec![Vec::new(); spec.spans.len()];
    let (mut resident, mut peak, mut private) = (Vec::new(), Vec::new(), Vec::new());
    let first_sample = -i64::try_from(spec.priming_runs).unwrap_or(i64::MAX);
    let samples = i64::try_from(spec.samples).unwrap_or(i64::MAX);
    for sample in first_sample..samples {
        let command = (spec.command)(sample);
        let trace_path = spec
            .trace_folder
            .join(format!("{}-{sample}.trace", spec.name));
        let log_path = spec
            .trace_folder
            .join(format!("{}-{sample}.log", spec.name));
        let log = File::create(&log_path).map_err(io_error(&log_path))?;
        let log_err = log.try_clone().map_err(io_error(&log_path))?;
        let mut process = Command::new(&command.program);
        process
            .args(&command.arguments)
            .envs(command.environment.iter().map(|(k, v)| (k, v)))
            .env(TRACE_VARIABLE, &trace_path)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_err);
        {
            let mut trace_file = File::create(&trace_path).map_err(io_error(&trace_path))?;
            writeln!(trace_file, "{SPAWN_WALL_EVENT} {}", wall_ns())
                .map_err(io_error(&trace_path))?;
        }
        let outcome = process
            .spawn()
            .and_then(|mut child| wait(&mut child, spec.timeout));
        match outcome {
            Ok(Outcome::Exited(true)) => {}
            Ok(Outcome::Exited(false)) => {
                eprintln!(
                    "{} sample {sample}: non-zero exit; see {}",
                    spec.name,
                    log_path.display()
                );
                failures += 1;
                continue;
            }
            Ok(Outcome::TimedOut) | Err(_) => {
                eprintln!(
                    "{} sample {sample}: timed out or failed to start; see {}",
                    spec.name,
                    log_path.display()
                );
                failures += 1;
                continue;
            }
        }
        if sample < 0 {
            continue;
        }
        let mut events = trace::read(&trace_path);
        resolve_spawn(&mut events);
        let sample_spans: Option<Vec<f64>> = spec
            .spans
            .iter()
            .map(|(from, to)| {
                let start = trace::first(&events, from)?;
                let end = trace::first(&events, to)?;
                Some((end.ns - start.ns) as f64 / 1e6)
            })
            .collect();
        let Some(sample_spans) = sample_spans else {
            eprintln!(
                "{} sample {sample}: the trace misses an event; see {}",
                spec.name,
                trace_path.display()
            );
            failures += 1;
            continue;
        };
        for (all, value) in spans.iter_mut().zip(sample_spans) {
            all.push(value);
        }
        if let Some(memory) = spec
            .memory_event
            .as_ref()
            .and_then(|event| trace::first(&events, &format!("memory.{event}")))
        {
            let value = |key: &str| memory.values.get(key).copied().unwrap_or(0);
            resident.push(mib(value("rss")));
            peak.push(mib(value("peak")));
            private.push(mib(value("private")));
        }
    }
    Ok(FreshResult {
        name: spec.name.clone(),
        process: "fresh".to_owned(),
        failures,
        spans: spec
            .spans
            .iter()
            .zip(spans)
            .map(|((from, to), values)| SpanResult {
                from: from.clone(),
                to: to.clone(),
                ms: distribution_of(values),
            })
            .collect(),
        memory_event: spec.memory_event.clone().unwrap_or_default(),
        resident_mib: distribution_of(resident),
        peak_resident_mib: distribution_of(peak),
        private_mib: distribution_of(private),
        observations: Default::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("hikari-perf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    // parity: PerfFresh.RejectsFewerThanTwentySamples
    #[test]
    fn rejects_fewer_than_twenty_samples() {
        let mut spec = FreshSpec {
            name: "short".into(),
            samples: 19,
            minimum_samples: MINIMUM_FRESH_SAMPLES,
            priming_runs: 0,
            command: Box::new(|_| FreshCommand {
                program: "unused".into(),
                arguments: vec![],
                environment: vec![],
            }),
            spans: vec![],
            memory_event: None,
            timeout: Duration::from_secs(1),
            trace_folder: temp_folder("short"),
        };
        assert!(matches!(
            run_fresh(&mut spec),
            Err(FreshError::TooFewSamples { .. })
        ));
    }

    #[test]
    fn spawn_moves_to_the_apps_clock_through_process_start() {
        let mut events = trace::parse(
            "spawn.wall 1000000\nprocess_start 50000 wall=1003000\nfirst_frame 90000\n",
        );
        resolve_spawn(&mut events);
        assert_eq!(
            trace::first(&events, SPAWN_EVENT).map(|e| e.ns),
            Some(47000)
        );
    }

    #[test]
    fn a_spawn_already_on_the_apps_clock_stays() {
        let mut events =
            trace::parse("spawn 10\nspawn.wall 1000000\nprocess_start 50000 wall=1003000\n");
        resolve_spawn(&mut events);
        assert_eq!(events.iter().filter(|e| e.name == SPAWN_EVENT).count(), 1);
        assert_eq!(trace::first(&events, SPAWN_EVENT).map(|e| e.ns), Some(10));
    }

    // parity: PerfFresh.CountsFailedExitsAndMissingEventsWithoutNumbers
    #[cfg(unix)]
    #[test]
    fn counts_failed_exits_and_missing_events_without_numbers() {
        let mut commands = 0;
        let mut spec = FreshSpec {
            name: "fails".into(),
            samples: MINIMUM_FRESH_SAMPLES,
            minimum_samples: MINIMUM_FRESH_SAMPLES,
            priming_runs: 1,
            command: Box::new(|sample| {
                commands += 1;
                FreshCommand {
                    program: "/bin/sh".into(),
                    arguments: vec![
                        "-c".into(),
                        if sample % 2 != 0 { "exit 3" } else { "exit 0" }.into(),
                    ],
                    environment: vec![],
                }
            }),
            spans: vec![(SPAWN_EVENT.into(), "never".into())],
            memory_event: None,
            timeout: Duration::from_secs(10),
            trace_folder: temp_folder("fails"),
        };
        let result = run_fresh(&mut spec).expect("runs");
        drop(spec);
        assert_eq!(commands, 21);
        assert_eq!(result.failures, 21);
        assert_eq!(result.spans[0].ms.samples, 0);
    }

    // parity: PerfFresh.MeasuresFromSpawnToTheChildsEvent
    #[cfg(unix)]
    #[test]
    fn measures_from_spawn_to_the_childs_event() {
        let script = r#"read name w < "$HIKARISUB_PERF_TRACE"
s=$((w + 1000000))
echo "process_start $s wall=$s" >> "$HIKARISUB_PERF_TRACE"
echo "done $((w + 5000000))" >> "$HIKARISUB_PERF_TRACE"
echo "memory.done $((w + 6000000)) rss=1048576 peak=2097152 private=524288" >> "$HIKARISUB_PERF_TRACE""#;
        let mut spec = FreshSpec {
            name: "ok".into(),
            samples: MINIMUM_FRESH_SAMPLES,
            minimum_samples: MINIMUM_FRESH_SAMPLES,
            priming_runs: 0,
            command: Box::new(|_| FreshCommand {
                program: "/bin/sh".into(),
                arguments: vec!["-c".into(), script.into()],
                environment: vec![],
            }),
            spans: vec![(SPAWN_EVENT.into(), "done".into())],
            memory_event: Some("done".into()),
            timeout: Duration::from_secs(10),
            trace_folder: temp_folder("ok"),
        };
        let result = run_fresh(&mut spec).expect("runs");
        assert_eq!(result.failures, 0);
        assert_eq!(result.spans[0].ms.samples, 20);
        assert_eq!(result.spans[0].ms.p95, 5.0);
        assert_eq!(result.peak_resident_mib.p50, 2.0);
        assert_eq!(result.private_mib.max, 0.5);
    }

    #[cfg(unix)]
    #[test]
    fn a_child_that_outlives_the_timeout_is_killed_and_counted() {
        let mut spec = FreshSpec {
            name: "hangs".into(),
            samples: MINIMUM_FRESH_SAMPLES,
            minimum_samples: MINIMUM_FRESH_SAMPLES,
            priming_runs: 0,
            command: Box::new(|sample| FreshCommand {
                program: "/bin/sh".into(),
                arguments: vec![
                    "-c".into(),
                    if sample == 0 { "sleep 30" } else { "exit 0" }.into(),
                ],
                environment: vec![],
            }),
            spans: vec![],
            memory_event: None,
            timeout: Duration::from_millis(200),
            trace_folder: temp_folder("hangs"),
        };
        let started = Instant::now();
        let result = run_fresh(&mut spec).expect("runs");
        assert_eq!(result.failures, 1);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
