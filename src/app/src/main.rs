#![forbid(unsafe_code)]

#[cfg(not(panic = "unwind"))]
compile_error!("hikarisub must be built with panic = \"unwind\" (#1884)");

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, AsyncApp, Bounds, Context, TitlebarOptions, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    quit_after_first_frame: bool,
    idle_ms: u64,
    trace_path: Option<PathBuf>,
}

impl Config {
    fn from_args_and_env<I, S>(
        args: I,
        trace_env: Option<String>,
        quit_after_env: Option<String>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut quit_after_first_frame = quit_after_env.as_deref() == Some("first_frame");
        let mut idle_ms = 0;
        let mut iter = args.into_iter();
        while let Some(arg) = iter.next() {
            match arg.as_ref() {
                "--quit-after-first-frame" => quit_after_first_frame = true,
                "--idle-ms" => {
                    if let Some(v) = iter.next() {
                        idle_ms = v.as_ref().parse().unwrap_or(0);
                    }
                }
                _ => {}
            }
        }
        let trace_path = trace_env.filter(|v| !v.is_empty()).map(PathBuf::from);
        Self {
            quit_after_first_frame,
            idle_ms,
            trace_path,
        }
    }

    fn from_process() -> Self {
        let trace_env = env::var("HIKARISUB_PERF_TRACE").ok();
        let quit_after_env = env::var("HIKARISUB_PERF_QUIT_AFTER").ok();
        Self::from_args_and_env(env::args().skip(1), trace_env, quit_after_env)
    }
}

fn wall_ns() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn write_trace(path: &Option<PathBuf>, line: &str) {
    let Some(path) = path else {
        return;
    };
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct MemorySample {
    rss_bytes: u64,
    peak_bytes: u64,
    pss_bytes: u64,
    anon_bytes: u64,
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_memory(status: &str, smaps_rollup: &str) -> MemorySample {
    let parse_kib = |rest: &str| {
        rest.split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            .saturating_mul(1024)
    };
    let mut sample = MemorySample::default();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            sample.rss_bytes = parse_kib(rest);
        } else if let Some(rest) = line.strip_prefix("VmHWM:") {
            sample.peak_bytes = parse_kib(rest);
        } else if let Some(rest) = line.strip_prefix("RssAnon:") {
            sample.anon_bytes = parse_kib(rest);
        }
    }
    for line in smaps_rollup.lines() {
        if let Some(rest) = line.strip_prefix("Pss:") {
            sample.pss_bytes = parse_kib(rest);
            break;
        }
    }
    sample
}

#[cfg(target_os = "linux")]
fn process_memory() -> MemorySample {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    parse_proc_memory(&status, &smaps)
}

#[cfg(not(target_os = "linux"))]
fn process_memory() -> MemorySample {
    MemorySample::default()
}

struct EmptyWindow;

impl Render for EmptyWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .bg(rgb(0x18181b))
            .text_color(rgb(0xf4f4f5))
            .justify_center()
            .items_center()
            .child("HikariSub")
    }
}

fn main() -> ExitCode {
    let start = Instant::now();
    let config = Config::from_process();
    write_trace(
        &config.trace_path,
        &format!("process_start 0 wall={}", wall_ns()),
    );

    let trace_path = config.trace_path.clone();
    let quit_after_first = config.quit_after_first_frame;
    let idle_ms = config.idle_ms;
    let failed = Arc::new(AtomicBool::new(false));
    let failed_for_open = Arc::clone(&failed);

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(800.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("HikariSub".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| {
                let trace_for_frame = trace_path.clone();
                window.on_next_frame(move |window, cx| {
                    let ns = start.elapsed().as_nanos();
                    let mem = process_memory();
                    write_trace(
                        &trace_for_frame,
                        &format!("first_frame {ns} wall={}", wall_ns()),
                    );
                    write_trace(
                        &trace_for_frame,
                        &format!(
                            "memory.first_frame {ns} rss={} peak={} pss={} anon={}",
                            mem.rss_bytes, mem.peak_bytes, mem.pss_bytes, mem.anon_bytes
                        ),
                    );
                    match window.gpu_specs() {
                        Some(specs) => println!(
                            "gpu_specs: device={:?} driver={:?} info={:?} software={}",
                            specs.device_name,
                            specs.driver_name,
                            specs.driver_info,
                            specs.is_software_emulated
                        ),
                        None => println!("gpu_specs: none"),
                    }
                    println!("first_frame_ms: {:.3}", ns as f64 / 1_000_000.0);
                    println!(
                        "memory_first_frame: rss={} peak={} pss={} anon={}",
                        mem.rss_bytes, mem.peak_bytes, mem.pss_bytes, mem.anon_bytes
                    );
                    if quit_after_first && idle_ms == 0 {
                        cx.quit();
                    } else if idle_ms > 0 {
                        let trace_for_idle = trace_for_frame.clone();
                        cx.spawn(async move |cx: &mut AsyncApp| {
                            cx.background_executor()
                                .timer(Duration::from_millis(idle_ms))
                                .await;
                            let idle_ns = start.elapsed().as_nanos();
                            let idle_mem = process_memory();
                            write_trace(
                                &trace_for_idle,
                                &format!("idle {idle_ns} wall={}", wall_ns()),
                            );
                            write_trace(
                                &trace_for_idle,
                                &format!(
                                    "memory.idle {idle_ns} rss={} peak={} pss={} anon={}",
                                    idle_mem.rss_bytes,
                                    idle_mem.peak_bytes,
                                    idle_mem.pss_bytes,
                                    idle_mem.anon_bytes
                                ),
                            );
                            println!(
                                "memory_idle: rss={} peak={} pss={} anon={}",
                                idle_mem.rss_bytes,
                                idle_mem.peak_bytes,
                                idle_mem.pss_bytes,
                                idle_mem.anon_bytes
                            );
                            cx.update(|cx| cx.quit());
                        })
                        .detach();
                    }
                });
                cx.new(|_| EmptyWindow)
            },
        );
        cx.spawn(async move |cx: &mut AsyncApp| {
            if let Err(err) = opened.await {
                eprintln!("open_window failed: {err:#}");
                failed_for_open.store(true, Ordering::Relaxed);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });

    if failed.load(Ordering::Relaxed) {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_and_perf_env() {
        let cfg = Config::from_args_and_env(
            ["--quit-after-first-frame", "--idle-ms", "250"],
            Some("/tmp/trace.log".to_owned()),
            None,
        );
        assert!(cfg.quit_after_first_frame);
        assert_eq!(cfg.idle_ms, 250);
        assert_eq!(cfg.trace_path, Some(PathBuf::from("/tmp/trace.log")));

        let env_quit = Config::from_args_and_env(
            Vec::<&str>::new(),
            Some(String::new()),
            Some("first_frame".to_owned()),
        );
        assert!(env_quit.quit_after_first_frame);
        assert_eq!(env_quit.idle_ms, 0);
        assert_eq!(env_quit.trace_path, None);
    }

    #[test]
    fn parses_linux_proc_memory_fields() {
        let status =
            "Name:\thikarisub\nVmHWM:\t  128000 kB\nVmRSS:\t   96000 kB\nRssAnon:\t32000 kB\n";
        let smaps = "00400000-7fff00000000 ---p 00000000 00:00 0 [rollup]\nPss:\t   64000 kB\n";
        assert_eq!(
            parse_proc_memory(status, smaps),
            MemorySample {
                rss_bytes: 96_000 * 1024,
                peak_bytes: 128_000 * 1024,
                pss_bytes: 64_000 * 1024,
                anon_bytes: 32_000 * 1024,
            }
        );
    }

    #[test]
    fn empty_window_renders_offscreen_background_pixels() {
        let result = hikari_test_support::run_headless(|session| async move {
            let win = session
                .open_window(hikari_test_support::viewport(64, 48), |_, cx| {
                    cx.new(|_| EmptyWindow)
                })
                .await?;
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (64, 48));
            hikari_test_support::assert_pixel_near(frame.pixel(4, 4), [0x18, 0x18, 0x1b, 0xff], 2);
            Ok(())
        });
        result.expect("empty window renders offscreen");
    }
}
