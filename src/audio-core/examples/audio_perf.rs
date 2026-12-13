#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hikari_audio_core::{
    AudioBox, AudioBoxState, AudioCacheSettings, DisplayAudio, HelperAudioClient, SpectrumCurve,
    SpectrumTileEngine, audio_peaks, legacy_waveform,
};
use hikari_audio_output::{AudioOutputPort, OutputFormat, SimulatedOutput};
use hikari_peak_pyramid::PeakHeader;
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, MINIMUM_RUNS, MINIMUM_SAMPLES_PER_RUN, WARM_WARMUP,
    run as run_bench, wants_workload, write_report,
};
use hikari_perf::host;

struct Options {
    out: PathBuf,
    reference_hosts: Option<PathBuf>,
    audio_file: Option<PathBuf>,
    helper: Option<PathBuf>,
    only: Option<String>,
    filter: Option<String>,
    quick: bool,
    list: bool,
}

const USAGE: &str = "usage: audio_perf --out <report.json> [--reference-hosts <path>] \
                     [--audio-file <path> --helper <path>] [--only <workload>] \
                     [--filter <substr>] [--quick] [--list]";

const WORKLOADS: &[&str] = &[
    "audio.open_peaks",
    "audio.waveform_scroll_zoom",
    "audio.spectrum_render",
    "audio.scrub",
];

fn parse_options() -> Result<Options, String> {
    let mut out = None;
    let mut reference_hosts = None;
    let mut audio_file = None;
    let mut helper = None;
    let mut only = None;
    let mut filter = None;
    let mut quick = false;
    let mut list = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--reference-hosts" => reference_hosts = args.next().map(PathBuf::from),
            "--audio-file" => audio_file = args.next().map(PathBuf::from),
            "--helper" => helper = args.next().map(PathBuf::from),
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
            audio_file,
            helper,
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
        audio_file,
        helper,
        only,
        filter,
        quick,
        list,
    })
}

fn spec_for(name: &str, unit: BenchUnit, quick: bool) -> BenchSpec {
    if quick {
        BenchSpec {
            name: name.to_owned(),
            runs: 1,
            samples_per_run: 1,
            warmup: Duration::ZERO,
            unit,
            heap_pass: true,
            heap_pass_ops: 3,
        }
    } else {
        BenchSpec {
            name: name.to_owned(),
            runs: MINIMUM_RUNS,
            samples_per_run: MINIMUM_SAMPLES_PER_RUN,
            warmup: WARM_WARMUP,
            unit,
            heap_pass: false,
            heap_pass_ops: 1,
        }
    }
}

fn selected(opts: &Options, name: &str) -> bool {
    wants_workload(opts.only.as_deref(), name)
        && opts.filter.as_deref().is_none_or(|sub| name.contains(sub))
}

fn synthetic_stereo_chunk(frames: usize) -> Vec<i16> {
    let mut pcm = Vec::with_capacity(frames * 2);
    let mut seed = 0x1234_5678u32;
    for i in 0..frames {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let t = i as f32 / 48_000.0;
        let tone = (t * std::f32::consts::TAU * 440.0).sin() * 12_000.0;
        let noise = (((seed >> 16) & 0x3FFF) as f32 - 8192.0) * 0.5;
        let left = (tone + noise) as i16;
        let right = (tone - noise) as i16;
        pcm.push(left);
        pcm.push(right);
    }
    pcm
}

fn build_synthetic_audio(seconds: i64) -> Arc<DisplayAudio> {
    let rate = 48_000i32;
    let total_frames = i64::from(rate) * seconds;
    let chunk = synthetic_stereo_chunk(rate as usize);
    let audio = Arc::new(DisplayAudio::new(rate, total_frames, None));
    for _ in 0..seconds {
        assert!(audio.append_frames(&chunk, i64::from(rate), 2));
    }
    audio.finish();
    audio
}

fn run_all(opts: &Options) -> Result<Vec<BenchmarkResult>, String> {
    let mut results = Vec::new();

    if selected(opts, "audio.open_peaks") {
        if let (Some(audio_file), Some(helper)) = (&opts.audio_file, &opts.helper) {
            let spec = spec_for("audio.open_peaks", BenchUnit::Ms, opts.quick);
            let dir =
                std::env::temp_dir().join(format!("hikari-perf-audio-{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let audio_path = audio_file.to_string_lossy().into_owned();
            let run_id = std::sync::atomic::AtomicU64::new(0);
            let res = run_bench(&spec, || {
                let id = run_id.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let cache = dir.join(format!("run-{id}"));
                let _ = std::fs::remove_dir_all(&cache);
                let _ = std::fs::create_dir_all(&cache);
                let port = Arc::new(HelperAudioClient::new(helper.clone()));
                let bx = AudioBox::new(port);
                let cache_for_settings = cache.clone();
                bx.set_settings(Some(Arc::new(move || AudioCacheSettings {
                    ram: true,
                    delay_ms: 0,
                    cache_files_limit: 10,
                    cache_dir: cache_for_settings.clone(),
                    index_dir: cache_for_settings.clone(),
                    accepted_streams: Vec::new(),
                })));
                let ready = Arc::new((Mutex::new(false), Condvar::new()));
                let ready_cb = Arc::clone(&ready);
                bx.set_observer(Some(Arc::new(move || {
                    let (lock, cv) = &*ready_cb;
                    let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
                    *done = true;
                    cv.notify_all();
                })));
                bx.open(&audio_path);
                loop {
                    let st = bx.state();
                    if st == AudioBoxState::Ready && bx.audio().is_some_and(|a| a.finished()) {
                        break;
                    }
                    if let Some(err) = bx.error() {
                        panic!("audio_perf open failed: {err:?}");
                    }
                    let (lock, cv) = &*ready;
                    let mut done = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if !*done {
                        let _ = cv.wait_timeout(done, Duration::from_millis(20));
                    } else {
                        *done = false;
                    }
                }
                let audio = bx.audio().expect("ready audio");
                let duration_ms = audio.sample_count().saturating_mul(1000)
                    / i64::from(audio.sample_rate().max(1));
                let peaks = audio_peaks(&audio, 0, duration_ms, 1280).expect("audio_peaks");
                bx.close();
                let _ = std::fs::remove_dir_all(&cache);
                peaks.max.len()
            })
            .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&dir);
            results.push(res);
        } else {
            let chunk = synthetic_stereo_chunk(48_000);
            let seconds = if opts.quick { 60 } else { 300 };
            let total_frames = 48_000i64 * seconds;
            let duration_ms = seconds * 1000;
            let header = PeakHeader {
                version: 1,
                path_hash: 0xDEAD_BEEF,
                track: 0,
                delay_frames: 0,
                sample_rate: 48_000,
                channels: 2,
                sample_count: total_frames,
            };
            let sidecar = std::env::temp_dir()
                .join(format!("hikari-audio-perf-{}.peaks", std::process::id()));
            let spec = spec_for("audio.open_peaks", BenchUnit::Ms, opts.quick);
            let res = run_bench(&spec, || {
                let audio = DisplayAudio::new(48_000, total_frames, None);
                for _ in 0..seconds {
                    assert!(audio.append_frames(&chunk, 48_000, 2));
                }
                audio.finish();
                assert!(audio.save_peaks_sidecar(&sidecar, &header));
                let peaks = audio_peaks(&audio, 0, duration_ms, 1280).expect("audio_peaks");
                assert_eq!(peaks.max.len(), 1280);
                peaks.max.len()
            })
            .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&sidecar);
            results.push(res);
        }
    }

    let need_audio = selected(opts, "audio.waveform_scroll_zoom")
        || selected(opts, "audio.spectrum_render")
        || selected(opts, "audio.scrub");
    let shared_audio = need_audio.then(|| build_synthetic_audio(if opts.quick { 30 } else { 120 }));

    if selected(opts, "audio.waveform_scroll_zoom") {
        let audio = shared_audio.as_ref().expect("synthetic audio");
        let spec = spec_for("audio.waveform_scroll_zoom", BenchUnit::Ms, opts.quick);
        let zoom_levels = [2048, 1440, 1024, 256, 64, 16];
        let res = run_bench(&spec, || {
            let mut checksum = 0i64;
            for (step, &spp) in zoom_levels.iter().enumerate() {
                let start = (step as i64) * 24_000;
                let cols = legacy_waveform(audio, start, 1280, 200, spp, 1.0);
                checksum += i64::from(cols.min[0]) + i64::from(cols.peak[1279]);
            }
            checksum
        })
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "audio.spectrum_render") {
        let audio = shared_audio.as_ref().expect("synthetic audio");
        let spec = spec_for("audio.spectrum_render", BenchUnit::Ms, opts.quick);
        let mut engine = SpectrumTileEngine::new();
        let res = run_bench(&spec, || {
            let mut sum = 0usize;
            for curve in [
                SpectrumCurve::Linear,
                SpectrumCurve::Speech,
                SpectrumCurve::Logarithmic,
            ] {
                engine.set_curve(curve);
                let tile = engine.render_tile_bgra(audio.as_ref(), 0, 512 * 48, 512, 256);
                sum += tile.len();
            }
            sum
        })
        .map_err(|e| e.to_string())?;
        results.push(res);
    }

    if selected(opts, "audio.scrub") {
        let audio = shared_audio.as_ref().expect("synthetic audio");
        let spec = spec_for("audio.scrub", BenchUnit::Ms, opts.quick);
        let total = audio.sample_count();
        let res = run_bench(&spec, || {
            let mut acc = 0i64;
            let mut sim = SimulatedOutput::new();
            sim.open(
                "",
                OutputFormat {
                    sample_rate: 48_000,
                    channels: 2,
                },
            )
            .expect("open simulated output");
            let mut frame_buf = vec![0i16; 512 * 2];
            let mut float_buf = vec![0.0f32; 512 * 2];
            for i in 0..50i64 {
                let pos = (i * (total / 60)).min(total - 48_000);
                let cols = legacy_waveform(audio, pos, 1280, 200, 64, 1.0);
                audio.read_frames(pos, 512, &mut frame_buf);
                for (dst, &src) in float_buf.iter_mut().zip(frame_buf.iter()) {
                    *dst = f32::from(src) / 32768.0;
                }
                let written = sim.write(&float_buf);
                let _ = sim.start();
                let clock = sim.clock();
                sim.stop();
                acc += i64::from(cols.min[0]) + (written as i64) + (clock.epoch as i64);
            }
            sim.close();
            acc
        })
        .map_err(|e| e.to_string())?;
        results.push(res);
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
            eprintln!("audio_perf: {err}");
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
