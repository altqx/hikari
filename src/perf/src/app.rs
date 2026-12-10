#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use hikari_perf::fresh::{
    FreshCommand, FreshSpec, MINIMUM_FRESH_SAMPLES, PROCESS_START_EVENT, SPAWN_EVENT, run_fresh,
};
use hikari_perf::report::FreshResult;
use hikari_perf::{host, report};

struct Options {
    report: PathBuf,
    reference_hosts: PathBuf,
    app: PathBuf,
    work: PathBuf,
    samples: usize,
    quit_samples: usize,
    drop_caches: bool,
}

const USAGE: &str = "usage: hikari-perf-app <report.json> <reference-hosts.json> --app <hikarisub> [--work <dir>] \
                     [--samples N] [--quit-samples N] [--drop-caches]";

fn options() -> Result<Options, String> {
    let mut positional = Vec::new();
    let (mut app, mut work, mut drop_caches) = (None, None, false);
    let (mut samples, mut quit_samples) = (MINIMUM_FRESH_SAMPLES, MINIMUM_FRESH_SAMPLES);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--app") => app = arguments.next().map(PathBuf::from),
            Some("--work") => work = arguments.next().map(PathBuf::from),
            Some("--samples") => {
                samples = arguments
                    .next()
                    .and_then(|n| n.to_str()?.parse().ok())
                    .ok_or("--samples needs a number")?;
            }
            Some("--quit-samples") => {
                quit_samples = arguments
                    .next()
                    .and_then(|n| n.to_str()?.parse().ok())
                    .ok_or("--quit-samples needs a number")?;
            }
            Some("--drop-caches") => drop_caches = true,
            _ => positional.push(PathBuf::from(argument)),
        }
    }
    let [report, reference_hosts]: [PathBuf; 2] =
        positional.try_into().map_err(|_| USAGE.to_owned())?;
    let app = app.ok_or(USAGE)?;
    let work = work.unwrap_or_else(|| {
        report.parent().map_or_else(
            || PathBuf::from("perf-app"),
            |folder| folder.join("perf-app"),
        )
    });
    Ok(Options {
        report,
        reference_hosts,
        app,
        work,
        samples,
        quit_samples,
        drop_caches,
    })
}

fn startup_spans() -> Vec<(String, String)> {
    [
        (SPAWN_EVENT, "first_frame"),
        (PROCESS_START_EVENT, "first_frame"),
        ("qguiapp_ready", "window_complete"),
        ("window_complete", "first_frame"),
    ]
    .into_iter()
    .map(|(from, to)| (from.to_owned(), to.to_owned()))
    .collect()
}

fn fresh_folder(path: PathBuf) -> PathBuf {
    let _ = fs::remove_dir_all(&path);
    let _ = fs::create_dir_all(&path);
    path
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Runtime {
    Linked,
    Unreachable,
}

fn user_folder_environment(root: &Path, runtime: Runtime) -> Vec<(String, String)> {
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    let mut environment = vec![
        ("HIKARISUB_USER_DIR".to_owned(), text(root.join("user"))),
        ("XDG_CACHE_HOME".to_owned(), text(root.join("cache"))),
        (
            "HIKARISUB_PERF_QUIT_AFTER".to_owned(),
            "memory.first_frame".to_owned(),
        ),
    ];
    if cfg!(windows) {
        environment.push(("LOCALAPPDATA".to_owned(), text(root.join("local"))));
    } else {
        environment.push((
            "XDG_RUNTIME_DIR".to_owned(),
            text(private_runtime(root, runtime)),
        ));
    }
    environment
}

/// The single-instance socket lives in XDG_RUNTIME_DIR. A private one that links everything else (Wayland,
/// PipeWire, Pulse, the session bus) keeps a running HikariSub from taking the launch.
#[cfg(unix)]
fn private_runtime(root: &Path, runtime: Runtime) -> PathBuf {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let own = root.join("runtime");
    let _ = fs::create_dir_all(&own);
    let _ = fs::set_permissions(&own, fs::Permissions::from_mode(0o700));
    let real = std::env::var_os("XDG_RUNTIME_DIR").filter(|_| runtime == Runtime::Linked);
    if let Some(entries) = real.and_then(|real| fs::read_dir(real).ok()) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name
                .to_string_lossy()
                .starts_with("io.github.altqx.HikariSub")
            {
                let _ = symlink(entry.path(), own.join(&name));
            }
        }
    }
    own
}

#[cfg(not(unix))]
fn private_runtime(root: &Path, _: Runtime) -> PathBuf {
    root.join("runtime")
}

fn drop_page_cache() {
    if cfg!(target_os = "linux") {
        let dropped = std::process::Command::new("sh")
            .args([
                "-c",
                "sync && echo 3 | sudo -n tee /proc/sys/vm/drop_caches >/dev/null",
            ])
            .status()
            .is_ok_and(|status| status.success());
        if !dropped {
            eprintln!("--drop-caches: sudo -n could not drop the page cache");
        }
    }
}

type Commands<'a> = Box<dyn FnMut(i64) -> FreshCommand + 'a>;

fn startup_spec<'a>(options: &'a Options, name: &str, command: Commands<'a>) -> FreshSpec<'a> {
    FreshSpec {
        name: name.to_owned(),
        samples: options.samples,
        minimum_samples: MINIMUM_FRESH_SAMPLES,
        priming_runs: 0,
        command,
        spans: startup_spans(),
        memory_event: Some("first_frame".to_owned()),
        timeout: Duration::from_secs(120),
        trace_folder: options.work.join("traces"),
    }
}

fn warm_startup(options: &Options) -> Result<FreshResult, String> {
    let name = "app.startup.warm";
    let root = fresh_folder(options.work.join(name));
    let command = Box::new(move |_| FreshCommand {
        program: options.app.clone(),
        arguments: vec![],
        environment: user_folder_environment(&root, Runtime::Linked),
    });
    let mut spec = startup_spec(options, name, command);
    spec.priming_runs = 1;
    run_fresh(&mut spec).map_err(|e| e.to_string())
}

fn startup_with_new_user_folders(options: &Options) -> Result<FreshResult, String> {
    let name = if options.drop_caches {
        "app.startup.cold"
    } else {
        "app.startup.new_user_folder"
    };
    let command = Box::new(move |sample: i64| {
        let root = fresh_folder(options.work.join(name).join(sample.to_string()));
        if options.drop_caches {
            drop_page_cache();
        }
        FreshCommand {
            program: options.app.clone(),
            arguments: vec![],
            environment: user_folder_environment(&root, Runtime::Linked),
        }
    });
    let mut spec = startup_spec(options, name, command);
    run_fresh(&mut spec).map_err(|e| e.to_string())
}

/// https://github.com/altqx/hikari/issues/1717: with PipeWire unreachable the app can hang on quit.
fn quit_with_unreachable_runtime(options: &Options) -> Result<FreshResult, String> {
    let name = "app.quit.unreachable_runtime";
    let command = Box::new(move |sample: i64| {
        let root = fresh_folder(options.work.join(name).join(sample.to_string()));
        FreshCommand {
            program: options.app.clone(),
            arguments: vec![],
            environment: user_folder_environment(&root, Runtime::Unreachable),
        }
    });
    let mut spec = startup_spec(options, name, command);
    spec.samples = options.quit_samples;
    spec.minimum_samples = 1;
    spec.spans = vec![(SPAWN_EVENT.to_owned(), "first_frame".to_owned())];
    spec.memory_event = None;
    spec.timeout = Duration::from_secs(20);
    run_fresh(&mut spec).map_err(|e| e.to_string())
}

fn print(result: &FreshResult) {
    println!("{}: {} failed", result.name, result.failures);
    for span in &result.spans {
        println!(
            "  {} -> {}: p50 {} ms, p95 {} ms, max {} ms ({} samples)",
            span.from, span.to, span.ms.p50, span.ms.p95, span.ms.max, span.ms.samples
        );
    }
    println!(
        "  memory at {}: peak RSS p50 {} MiB, private p50 {} MiB",
        result.memory_event, result.peak_resident_mib.p50, result.private_mib.p50
    );
}

fn run(options: &Options) -> Result<bool, String> {
    let measured = [
        warm_startup(options)?,
        startup_with_new_user_folders(options)?,
    ];
    let quit = if cfg!(windows) {
        None
    } else {
        Some(quit_with_unreachable_runtime(options)?)
    };
    let host = host::current();
    let calibrated = host::is_calibrated(&host, &options.reference_hosts);
    let reported: Vec<FreshResult> = measured.iter().chain(&quit).cloned().collect();
    report::write(&options.report, &host, calibrated, &reported)
        .map_err(|e| format!("{}: {e}", options.report.display()))?;
    measured.iter().for_each(print);
    if let Some(quit) = &quit {
        println!(
            "{}: {} of {} starts did not quit within 20 s (#1717; reported, not failed)",
            quit.name, quit.failures, options.quit_samples
        );
    }
    println!(
        "{}",
        if calibrated {
            "calibrated host"
        } else {
            "uncalibrated host: observations only"
        }
    );
    Ok(measured.iter().all(|r| r.failures == 0))
}

fn main() -> ExitCode {
    let options = match options() {
        Ok(options) => options,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("hikari-perf-app: {error}");
            ExitCode::FAILURE
        }
    }
}
