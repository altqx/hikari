#![forbid(unsafe_code)]

mod playback;
mod ring;
mod signal;
mod spectrum;
mod view;

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use gpui::{App, Bounds, QuitMode, WindowBounds, WindowOptions, prelude::*, px, size};

use crate::playback::{
    DeviceTarget, PlaybackEngine, enumerate_devices_summary, resample_48k_to_44k1_probe,
};
use crate::signal::{CHANNELS, DEFAULT_SAMPLE_RATE, SyntheticAudio};
use crate::view::{AudioSpikeView, BenchConfig, BenchReport, RenderMode, percentile};

struct CliArgs {
    bench: bool,
    alsa_null_test: bool,
    list_devices: bool,
    real_device: bool,
    audible: bool,
    mode: RenderMode,
    width: f32,
    height: f32,
    duration_secs: u64,
    frames_per_phase: usize,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            bench: false,
            alsa_null_test: false,
            list_devices: false,
            real_device: false,
            audible: false,
            mode: RenderMode::Quads,
            width: 1280.0,
            height: 222.0,
            duration_secs: 24 * 60,
            frames_per_phase: 45,
        }
    }
}

fn parse_args() -> CliArgs {
    let mut cfg = CliArgs::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench" => cfg.bench = true,
            "--alsa-null-test" => cfg.alsa_null_test = true,
            "--list-devices" => cfg.list_devices = true,
            "--real-device" => cfg.real_device = true,
            "--audible" => cfg.audible = true,
            "--mode" => {
                if let Some(m) = args.next() {
                    cfg.mode = if m == "path" {
                        RenderMode::Path
                    } else {
                        RenderMode::Quads
                    };
                }
            }
            "--width" => {
                if let Some(v) = args.next()
                    && let Ok(n) = v.parse::<f32>()
                {
                    cfg.width = n;
                }
            }
            "--height" => {
                if let Some(v) = args.next()
                    && let Ok(n) = v.parse::<f32>()
                {
                    cfg.height = n;
                }
            }
            "--duration-secs" => {
                if let Some(v) = args.next()
                    && let Ok(n) = v.parse::<u64>()
                {
                    cfg.duration_secs = n;
                }
            }
            "--frames" => {
                if let Some(v) = args.next()
                    && let Ok(n) = v.parse::<usize>()
                {
                    cfg.frames_per_phase = n.max(5);
                }
            }
            _ => {}
        }
    }
    cfg
}

fn run_alsa_null_probe(duration_secs: u64) -> Result<()> {
    let audio = Arc::new(SyntheticAudio::generate(duration_secs, DEFAULT_SAMPLE_RATE));
    let engine = PlaybackEngine::open(Arc::clone(&audio), DeviceTarget::AlsaNull, false)?;
    engine.play(0);

    let wall_t0 = Instant::now();
    let mut drifts = Vec::new();
    let mut frames_seen = Vec::new();
    for _ in 0..40 {
        thread::sleep(Duration::from_millis(25));
        let (snap, now_ns) = engine.clock_snapshot();
        if snap.valid {
            let expected = wall_t0.elapsed().as_secs_f64() * f64::from(DEFAULT_SAMPLE_RATE);
            let heard = snap.interpolated_frame(now_ns, f64::from(DEFAULT_SAMPLE_RATE));
            let drift_ms = ((heard - expected) / f64::from(DEFAULT_SAMPLE_RATE)) * 1_000.0;
            drifts.push(drift_ms);
            frames_seen.push(heard);
        }
    }
    let stats = engine.stats();
    engine.pause();

    let mut abs_drifts: Vec<f64> = drifts.iter().map(|d| d.abs()).collect();
    println!("alsa_null_device={}", stats.device_name);
    println!(
        "rate={} channels={} resampled={} start_latency_ms={:.3}",
        stats.sample_rate, stats.channels, stats.resampled, stats.start_latency_ms
    );
    println!(
        "callbacks={} frames_consumed={} underruns={} discontinuities={} stream_errors={} dac_latency_ms={:.3}",
        stats.callbacks,
        stats.frames_consumed,
        stats.underruns,
        stats.discontinuities,
        stats.stream_errors,
        stats.dac_latency_ms
    );
    println!(
        "samples={} abs_drift_p50_ms={:.3} abs_drift_p99_ms={:.3} first_frame={:.1} last_frame={:.1}",
        abs_drifts.len(),
        percentile(&mut abs_drifts, 50.0),
        percentile(&mut abs_drifts, 99.0),
        frames_seen.first().copied().unwrap_or(0.0),
        frames_seen.last().copied().unwrap_or(0.0),
    );
    let mut pcm = vec![0.0f32; audio.frames * CHANNELS];
    audio.copy_interleaved_f32(0, &mut pcm, 1.0);
    let (resampled_frames, resample_ms) = resample_48k_to_44k1_probe(&pcm)?;
    println!(
        "rubato_48k_to_44k1: in_frames={} out_frames={} elapsed_ms={:.3} realtime_x={:.1}",
        audio.frames,
        resampled_frames,
        resample_ms,
        (duration_secs as f64 * 1_000.0) / resample_ms.max(0.001)
    );
    Ok(())
}

fn print_report(report: &BenchReport) {
    match &report.gpu_specs {
        Some(g) => println!(
            "gpu_specs: device_name={:?} is_software_emulated={} driver_name={:?} driver_info={:?}",
            g.device_name, g.is_software_emulated, g.driver_name, g.driver_info
        ),
        None => println!("gpu_specs: None"),
    }
    println!(
        "audio_prep: generate_ms={:.2} pyramid_build_ms={:.2}",
        report.generate_ms, report.pyramid_build_ms
    );
    for p in &report.phases {
        println!(
            "phase={} mode={:?} spectrum={} {}x{} spp={:.1} pyramid={} frames={} query_p50={:.3}ms query_p95={:.3}ms paint_p50={:.3}ms paint_p95={:.3}ms paint_p99={:.3}ms frame_p50={:.3}ms frame_p95={:.3}ms frame_p99={:.3}ms",
            p.name,
            p.mode,
            p.spectrum,
            p.width,
            p.height,
            p.samples_per_px,
            p.used_pyramid,
            p.frames,
            p.query_p50_ms,
            p.query_p95_ms,
            p.paint_p50_ms,
            p.paint_p95_ms,
            p.paint_p99_ms,
            p.frame_p50_ms,
            p.frame_p95_ms,
            p.frame_p99_ms,
        );
    }
    println!(
        "spectrum: tiles_computed={} tiles_evicted_live={} avg_tile_ms={:.2}",
        report.spectrum_tiles_computed,
        report.spectrum_tiles_dropped,
        report.spectrum_avg_tile_ms,
    );
    if let Some(s) = &report.playback_stats {
        println!(
            "playback: device={} rate={} ch={} resampled={} start_latency_ms={:.3} callbacks={} frames_consumed={} underruns={} discontinuities={} stream_errors={} dac_latency_ms={:.3} cursor_samples={} drift_p50_ms={:.3} drift_p99_ms={:.3}",
            s.device_name,
            s.sample_rate,
            s.channels,
            s.resampled,
            s.start_latency_ms,
            s.callbacks,
            s.frames_consumed,
            s.underruns,
            s.discontinuities,
            s.stream_errors,
            s.dac_latency_ms,
            report.cursor_samples,
            report.cursor_drift_p50_ms,
            report.cursor_drift_p99_ms,
        );
    } else {
        println!("playback: unavailable");
    }
}

fn main() -> Result<()> {
    let cli = parse_args();

    if cli.list_devices {
        for d in enumerate_devices_summary() {
            println!("{d}");
        }
        return Ok(());
    }

    if cli.alsa_null_test {
        return run_alsa_null_probe(cli.duration_secs.min(30));
    }

    let audio = Arc::new(SyntheticAudio::generate(
        cli.duration_secs,
        DEFAULT_SAMPLE_RATE,
    ));
    let device_target = if cli.real_device {
        DeviceTarget::DefaultReal
    } else {
        DeviceTarget::AlsaNull
    };
    let bench_cfg = BenchConfig {
        enabled: cli.bench,
        frames_per_phase: cli.frames_per_phase,
        device_target,
        audible: cli.audible,
    };

    let report_slot: Arc<Mutex<Option<BenchReport>>> = Arc::new(Mutex::new(None));
    let run_report = Arc::clone(&report_slot);
    let win_w = cli.width;
    let win_h = cli.height;
    let mode = cli.mode;

    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(win_w), px(win_h)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                move |_window, cx| {
                    cx.new(|_| AudioSpikeView::new(audio, mode, bench_cfg, run_report))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = opening.await.context("opening GPUI spike window") {
                    eprintln!("window open error: {err:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });

    if cli.bench
        && let Ok(guard) = report_slot.lock()
        && let Some(report) = guard.as_ref()
    {
        print_report(report);
    }
    Ok(())
}
