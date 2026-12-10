#![forbid(unsafe_code)]

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{
    App, AsyncApp, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb,
    size,
};

struct Config {
    quit_after_first_frame: bool,
    idle_ms: u64,
    trace_path: Option<PathBuf>,
}

impl Config {
    fn from_env() -> Self {
        let mut quit_after_first_frame = false;
        let mut idle_ms = 0;
        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--quit-after-first-frame" => quit_after_first_frame = true,
                "--idle-ms" => {
                    if let Some(v) = args.next() {
                        idle_ms = v.parse().unwrap_or(0);
                    }
                }
                _ => {}
            }
        }
        let trace_path = env::var_os("HIKARISUB_PERF_TRACE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        Self {
            quit_after_first_frame,
            idle_ms,
            trace_path,
        }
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

#[derive(Default, Clone, Copy)]
struct MemorySample {
    rss_bytes: u64,
    peak_bytes: u64,
    pss_bytes: u64,
    anon_bytes: u64,
}

#[cfg(target_os = "linux")]
fn process_memory() -> MemorySample {
    let parse_kib = |rest: &str| {
        rest.split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    let mut sample = MemorySample::default();
    if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                sample.rss_bytes = parse_kib(rest);
            } else if let Some(rest) = line.strip_prefix("VmHWM:") {
                sample.peak_bytes = parse_kib(rest);
            } else if let Some(rest) = line.strip_prefix("RssAnon:") {
                sample.anon_bytes = parse_kib(rest);
            }
        }
    }
    if let Ok(text) = std::fs::read_to_string("/proc/self/smaps_rollup") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Pss:") {
                sample.pss_bytes = parse_kib(rest);
                break;
            }
        }
    }
    sample
}

#[cfg(not(target_os = "linux"))]
fn process_memory() -> MemorySample {
    MemorySample::default()
}

struct SpikeView;

impl Render for SpikeView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .bg(rgb(0x18181b))
            .text_color(rgb(0xf4f4f5))
            .justify_center()
            .items_center()
            .child("HikariSub GPUI build spike")
    }
}

fn main() {
    let start = Instant::now();
    let config = Config::from_env();
    write_trace(
        &config.trace_path,
        &format!("process_start 0 wall={}", wall_ns()),
    );

    let trace_path = config.trace_path.clone();
    let quit_after_first = config.quit_after_first_frame;
    let idle_ms = config.idle_ms;

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(800.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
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
                            let _ = cx.update(|cx| cx.quit());
                        })
                        .detach();
                    }
                });
                cx.new(|_| SpikeView)
            },
        );
        cx.spawn(async move |cx: &mut AsyncApp| {
            if let Err(err) = opened.await {
                eprintln!("open_window failed: {err:#}");
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
