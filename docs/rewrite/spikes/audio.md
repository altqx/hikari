# Spike `#1879`: Audio Waveform, Spectrum, and Playback in GPUI

- **Tracker:** `#1886` / card `#1879`
- **Spike branch (not merged):** `spike/audio` (`4d8f0726f`, standalone Cargo workspace in `spikes/audio/`, draft Windows MSVC CI PR `#1902` to be closed when this report lands)
- **Verdict:** **Go on Linux** (quiet real-GPU + real PipeWire owner window passed all 8 phases at locked 60 Hz with `0` underruns and `0` stream errors) and **Go on Windows** (MSVC compile + unit tests pass, and live Winix Windows 11 Build `26200` WASAPI verification on `hikari-audio-output` passed shared-mode timestamps, clock tracking, `rubato` resampling, and live USB hot-unplug recovery with `0` underruns and `0` stream errors; 3 minor `cpal_output.rs` device-name/default-rate/fallback bugs tracked in `#2335` for `v0.1.0-beta.8`); **macOS pending hardware verification**.

## Machine, Toolchain, and GPU Adapter

- **Host:** Linux `7.3.6-16-omarchy` x86_64, AMD Ryzen 5 5600 (6 cores / 12 threads), 31 GiB RAM
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1`
- **`window.gpu_specs()`:** `device_name = "NVIDIA GeForce GTX 1070 Ti"`, `is_software_emulated = false`, `driver_name = "NVIDIA"`, `driver_info = "580.196.11"`
- **Quiet owner-window runs (go/no-go evidence):** all builds and packs paused, run on the real Hyprland Wayland display with real PipeWire default output (`--real-device` without `--audible`, `gain = 0.0` digital silence). **Window sizing note:** Hyprland tiled the window, so both passes (`audio-1920.log` and `audio-1280.log`) ran at **`952x1022`** rather than `1920x322` / `1280x222`.
- **Supplementary `vx11` runs (width scaling only, under build load):** `uptime` `8.73, 8.80, 10.16` with 5 concurrent `hk-*` units; Xvfb lacks DRI3 so NVIDIA Vulkan present reads back every frame at `48.0 ms` (~20.8 Hz). Included below only to confirm linear column scaling out to `1920 px` width and `alsa:null` stress behavior.

## Rerunnable Command

```bash
# Quiet owner window (all builds paused, real desktop + PipeWire output, silent PCM):
systemd-run --user --wait --pipe --collect --unit hk-bf-audio-owner -p MemoryMax=4G -p OOMScoreAdjust=800 \
  "$PWD/out/cargo/bf/release/hikari-spike-audio" --bench --width 1920 --height 322 --duration-secs 1440 --frames 75 --real-device
```

Passing `--real-device` without `--audible` opens the default PipeWire/WASAPI sink with `gain = 0.0` (silent PCM) to measure real paced DAC latency and cursor sync without emitting sound; add `--audible` only when audible verification is desired. Without `--real-device`, Linux runs strictly open ALSA `null` PCM.

## What Was Tried

1. **Runtime synthetic 24-minute stereo audio + `hikari-peak-pyramid`:** generated 69,120,000 stereo 48 kHz `i16` frames (~276.5 MiB PCM) in memory at startup with multi-tone sweeps plus 1 s click impulses, populated `PeakPyramid` (`L0=256`, `L1=4096`, `L2=65536`), and queried `PeakPyramid::range` zoomed out (`>= 1024 samples/px`) vs raw PCM zoomed in.
2. **GPUI waveform canvas (`Quads` vs `Path`):** implemented interactive zoom (wheel around cursor pivot), horizontal scroll (drag and wheel), and scripted benchmarks comparing:
   - **Quads:** one `window.paint_quad(fill(...))` vertical bar per pixel column.
   - **Path:** one closed upper/lower envelope polygon (`2 * width` vertices) built with `PathBuilder::fill()` and drawn with `window.paint_path(...)`.
3. **GPUI tiled spectrum (`RenderImage`):** computed `512x256` BGRA STFT tiles (`rustfft`, 512-point Hann window) off the UI thread on GPUI's background executor, painted visible tiles with `window.paint_image(...)` (`<= 512 px` stays in the shared wgpu atlas rather than allocating per-tile dedicated textures), and evicted stale tiles from a 16-tile LRU via `window.drop_image(...)`.
4. **`cpal` playback + lock-free SPSC ring + seqlock clock + `rubato` resampling:** `#![forbid(unsafe_code)]` SPSC ring (`Box<[AtomicU32]>`) and odd/even seqlock `ClockEstimate`, zero allocation or mutex locking in the `cpal` callback, and `rubato::Fft<f32>` resampling on the feeder thread.

## Measurements

### 1. Quiet Owner Desktop Window (Real Display + Real PipeWire, Packs Paused)

Two consecutive silent `--real-device` passes (`audio-1920.log` and `audio-1280.log`, 75 frames/phase, 600 frames/pass). Because Hyprland tiled the window, both passes rendered at **`952x1022`** (canvas `952 px` wide).

#### Frame, Query, and Paint Timings (Pass 1 / Pass 2 at `952x1022`)

| Phase | Mode | Spectrum | `samples/px` | Pyramid | Query p50 | Paint p50 | Paint p99 | Frame p50 | Frame p95 | Frame p99 |
| --- | --- | :---: | ---: | :---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `quads_wide_scroll` | Quads | No | `36,000` | Yes | `0.067 / 0.060 ms` | `0.088 / 0.090 ms` | `0.148 / 0.142 ms` | `16.657 / 16.653 ms` | `16.788 / 16.780 ms` | `16.852 / 16.878 ms` |
| `path_wide_scroll` | Path | No | `36,000` | Yes | `0.057 / 0.057 ms` | `0.444 / 0.458 ms` | `0.555 / 0.570 ms` | `16.669 / 16.662 ms` | `16.835 / 16.811 ms` | `16.971 / 17.056 ms` |
| `quads_mid_zoom` | Quads | No | `1,536` | Yes | `0.025 / 0.026 ms` | `0.088 / 0.090 ms` | `0.108 / 0.104 ms` | `16.666 / 16.670 ms` | `16.809 / 16.810 ms` | `16.930 / 16.851 ms` |
| `path_mid_zoom` | Path | No | `1,536` | Yes | `0.025 / 0.026 ms` | `0.265 / 0.271 ms` | `0.282 / 0.304 ms` | `16.653 / 16.664 ms` | `16.795 / 16.806 ms` | `17.970 / 16.871 ms` |
| `quads_sample_zoom` | Quads | No | `16` | No | `0.032 / 0.033 ms` | `0.088 / 0.090 ms` | `0.116 / 0.101 ms` | `16.665 / 16.663 ms` | `16.713 / 16.779 ms` | `16.766 / 16.887 ms` |
| `path_sample_zoom` | Path | No | `16` | No | `0.032 / 0.032 ms` | `0.296 / 0.303 ms` | `0.345 / 0.424 ms` | `16.669 / 16.668 ms` | `16.754 / 16.731 ms` | `16.846 / 16.875 ms` |
| `quads_spectrum_scroll_evict` | Quads | Yes | `2,048` | Yes | `0.025 / 0.025 ms` | `0.256 / 0.254 ms` | `0.469 / 0.316 ms` | `16.666 / 16.666 ms` | `16.798 / 16.863 ms` | `17.926 / 16.919 ms` |
| `quads_spectrum_playback_sync` | Quads | Yes | `2,048` | Yes | `0.027 / 0.027 ms` | `0.254 / 0.253 ms` | `0.316 / 0.478 ms` | `16.665 / 16.675 ms` | `16.773 / 16.880 ms` | `16.870 / 16.912 ms` |

- **60 Hz lock:** every phase held `16.65 – 16.68 ms` p50 and `16.71 – 16.88 ms` p95 (`<= 17.97 ms` p99) with zero dropped frames across all 1,200 rendered frames.
- **Quads vs Path:** `paint_quad` ran at `0.088 – 0.090 ms` p50 vs `0.265 – 0.458 ms` p50 for `PathBuilder::fill` + `paint_path` (**3.0–5.1× faster** than Path because it avoids CPU Lyon polygon tessellation).
- **24-minute `PeakPyramid` build (quiet):** `21.33 – 21.44 ms`.
- **Spectrum tiles and live eviction (quiet):** `24` tiles computed, `8` evicted live via `window.drop_image(...)`, averaging `2.86 – 2.88 ms/tile` off-thread; paint stayed at `0.253 – 0.256 ms` p50 (`0.316 – 0.478 ms` p99).

#### Real-Device PipeWire Playback (`Default Audio Device`, `48000 Hz`, 2 ch, `f32`, `gain = 0.0`)

| Metric | Pass 1 (`audio-1920.log`) | Pass 2 (`audio-1280.log`) |
| --- | ---: | ---: |
| Stream open / start latency (`start_latency_ms`) | `19.134 ms` | `12.325 ms` |
| Callbacks / frames consumed | `115` / `58,368` | `116` / `58,880` |
| Underruns / discontinuities / stream errors | `0` / `0` / `0` | `0` / `0` / `0` |
| Reported DAC latency (`OutputStreamTimestamp.playback - callback`) | `37.313 ms` | `37.104 ms` |
| Raw `|heard - wall_since_play|` p50 / p99 (`73` samples) | `47.040 ms` / `52.444 ms` | `46.806 ms` / `52.277 ms` |
| Residual spread (`p99 - p50`) | `5.404 ms` | `5.471 ms` |

- **Interpreting the raw `~47 ms` offset:** `play_wall_start` was stamped when `play(0)` was called (before the first callback arrived) and `expected = wall_elapsed * rate` did not subtract `dac_latency_ms`, while `ClockEstimate::interpolated_frame` intentionally subtracts `dac_latency_ms` (`37.1 – 37.3 ms`) to return the audio frame actually reaching the DAC. Thus the `46.8 – 47.0 ms` median offset is `dac_latency` (`~37.2 ms`) plus `~9.7 ms` initial PipeWire stream priming latency (about one 512-frame / `10.67 ms` period), **not** cumulative clock drift. The residual spread (`p99 - p50 = 5.40 – 5.47 ms`, ~half an audio period) stayed flat across the run with zero underruns and zero discontinuities.

### 2. Build, Footprint, Resampling, and `vx11` Width Scaling

| Metric | Value |
| --- | --- |
| Cold release build (`spikes/audio`, 667 locked packages, Linux `-j2`) | `380 s` (`6m 19s`), `2.7 GiB` memory peak |
| Cold release build (`spikes/audio`, `windows-2025` MSVC `14.52.37025`, PR `#1902`) | `308.9 s` (`0` warnings), `7/7` unit tests pass in `0.02 s` |
| Incremental release rebuild (1 crate edit) | `10.06 – 11.46 s`, `536 – 836 MiB` peak |
| Target directory size (`out/cargo/bf`) | `1.6 GiB` |
| Unit tests (`cargo test --release`, 7 tests) | `7/7` pass in `0.03 s` (`374.9 MiB` peak) |
| Runtime RSS peak (24-min stereo PCM + GPUI + Vulkan + spectrum + `cpal`) | `350.9 – 394.3 MiB` (`0 B` swap) |
| `rubato 5.1.0` `Fft<f32>` (`48,000 -> 44,100 Hz`, 2 ch, 10 s = 480k frames) | `7.985 ms` (`1,252.4x` realtime; `< 0.08%` of one CPU core) |
| `vx11` width scaling (under build load, `1280x202` / `1920x301`, paint p50) | Quads `0.13 – 0.14 ms` / `0.22 ms`; Path `0.24 – 0.30 ms` / `0.37 – 0.45 ms`; Quads + Spectrum `0.42 – 0.43 ms` / `0.53 – 0.56 ms` (`28` tiles, `12` live evictions at `1920 px`) |
| `cpal 0.18.2` `alsa:null` stress test (unpaced ~455× realtime) | `1.12M` / `4.30M` lock-free callbacks (`0` stream errors, `0` panics); ALSA `null` is unpaced (`dac_latency_ms = 0`) so paced timing requires real hardware/PipeWire |

### 3. Windows 11 WASAPI Verification (Winix VM, `hikari-audio-output` `cpal 0.18.2` + `rubato 5.1.0`)

Verified on `origin/main` (`ef173b251`) against the Phase 1 `hikari-audio-output` crate (`cpal = "=0.18.2"`, `rubato = "=5.1.0"`) inside the Winix `dev` VM:

- **Guest:** Windows 11 Build `26200` (`winix.yaml` `vm: { audio: none, displays: 2 }` — QEMU `ich9-intel-hda` + `hda-duplex` silent backend, plus hot-pluggable QEMU `usb-audio` on `qemu-xhci`)
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1`, Visual Studio Community 2026 `18.10.3` / MSVC `14.51.36231`
- **Crate tests (`cargo test --release -p hikari-audio-output --locked`, `job-0b7f6fe7598c4fe7abd2b892e70f6cf6`):** compiled with `0` warnings; `23/23` unit tests + `1/1` `no_alloc` (`output_engine_render_never_allocates`) passed in `0.13 s`.

#### Shared-Mode WASAPI Playback, Timestamps, and Clock Sync (`Speakers (High Definition Audio Device)`, `48000 Hz`, 2 ch, `F32`, `480`-frame / `10 ms` period)

| Metric | Pass 1 (`job-755eea8c7ec0`) | Pass 2 (`job-e84af05b52a8`) |
| --- | ---: | ---: |
| Raw `cpal` `OutputStreamTimestamp` (`positive_dac`) | `149 / 150` (`0` errors) | `151 / 152` (`0` errors) |
| Raw `cpal` DAC latency (`playback - callback`) p50 / p95 / p99 | `35.458 / 35.958 / 36.000 ms` | `35.229 / 35.875 / 35.938 ms` |
| `CpalOutput::open` / `start_to_first_clock_ms` | `65.211 ms` / `16.936 ms` | `37.856 ms` / `18.411 ms` |
| Callbacks / frames consumed (~`2.58 s`) | `259` / `126,336` | `263` / `126,816` |
| Silence frames / underruns / discontinuities / `device_lost` | `0 / 0 / 0 / false` | `0 / 0 / 0 / false` |
| Hardware DAC timestamps (`dac_time_derived == false`) | `134 / 135` (1 priming cb) | `141 / 141` |
| `CpalOutput` `dac_minus_stream_ms` p50 / p95 / p99 | `35.771 / 36.396 / 36.458 ms` | `35.396 / 35.958 / 36.021 ms` |
| `stream_time` vs monotonic `Instant` (`stream_vs_mono`) p50 / p95 / p99 | `0.001 / 0.004 / 0.051 ms` | `0.002 / 0.004 / 0.008 ms` |
| Anchored `|heard_elapsed - wall_elapsed|` p50 / p95 / p99 (60 Hz) | `0.205 / 0.886 / 6.784 ms` | `4.181 / 4.221 / 4.227 ms` (`0.046 ms` spread) |
| Final signed drift over `2.58 s` | `-0.195 ms` | `+4.212 ms` (flat priming-step offset) |
| `rescan_while_open` / `stop`→`restart` (`epoch`) / moved-index reopen | Pass (`epoch 1 -> 4`) | Pass (`epoch 1 -> 4`) |

- **WASAPI QPC clock fidelity:** `cpal 0.18.2`'s WASAPI `StreamInstant` tracks `std::time::Instant` within `0.001 – 0.002 ms` p50 (`<= 0.051 ms` p99). Steady-state `OutputStreamTimestamp` always delivers non-derived hardware DAC timestamps (`~35.4 – 35.8 ms` ahead of callback time), with `0` underruns and `0` discontinuities across both passes.

#### Sample-Rate Negotiation, `rubato 5.1.0`, and Live USB Hot-Unplug

| Check | Result |
| --- | --- |
| Mismatched standard rate (`44100 Hz` on `48000 Hz` endpoint) | Opened natively (`negotiated = 44100 Hz` via WASAPI shared-mode `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM`); `102` callbacks, `45,577` frames, `0` underruns, `0` discontinuities |
| Non-standard rate (`47952 Hz`, NTSC speedup) | Fallback triggered without panic/error, but negotiated `8000 Hz` due to `cpal_output.rs` bug (tracked in `#2335`) |
| `rubato 5.1.0` `ResamplerPipe` (`10 s` stereo `48k -> 44.1k Hz`, 6-vCPU VM) | `87.913 – 115.004 ms` (`87.0 – 113.7x` realtime; `440,118` frames) |
| `rubato 5.1.0` `ResamplerPipe` (`10 s` stereo `44.1k -> 48k Hz`, 6-vCPU VM) | `69.988 – 101.915 ms` (`98.1 – 142.9x` realtime; `479,040` frames) |
| Live USB hot-unplug (`winix vm device add/remove usb-audio --id hikariusbaudio`, `job-0bcae1ef10e3`) | Opened `Speakers (Audio Device)` (`11` callbacks / `5,856` frames, `clock_valid = true`). Unplug during playback fired `cpal` error callback (`stalled_only = false`, `lost_at_ms = 3468.61 ms` incl. QEMU/PnP teardown) -> `device_lost = true`, `running = false`, `clock_valid = false`, `start() == Err(DeviceLost)` |
| Post-unplug recovery onto default ICH9 HDA endpoint | `close()` + `devices()` confirmed USB gone (`1` device left); `open("")` + `start()` recovered onto `Speakers (High Definition Audio Device)` (`48000 Hz`, `2 ch`, `20` callbacks, `10,176` frames, `clock_valid = true`, `0` underruns, `0` discontinuities) |

#### Windows WASAPI Gaps Found & Tracked (`#2335`, `v0.1.0-beta.8`)

The live VM check uncovered three concrete metadata/fallback bugs in `src/audio-output/src/cpal_output.rs` (none affect playback stability or hot-unplug recovery):

1. **`OutputDevice::name` exposes raw MMDevice GUIDs** (`{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}`) instead of `dev.description().name()` (`Speakers (High Definition Audio Device)`).
2. **`probe_device_caps()` misreports `default_sample_rate = 8000.0`** instead of `48000.0` because it reads the first discrete `supported_output_configs()` range (`8000..=8000 Hz`) before checking `dev.default_output_config()`.
3. **`negotiate_format()` falls back to `8000 Hz`** for non-standard rates (`47952 Hz`) because `f32_matching.into_iter().next()` picks the first `8000..=8000 Hz` range rather than scanning matching ranges for the device default rate (`48000 Hz`).

**Fixed in `#2342`, re-verified in the Winix `dev` VM** (Windows 11 Build `26200`, `job-dc0949df35b94666ad12def6ae1fa5a1`). `cargo test --release -p hikari-audio-output` passed (`25/25` + `1/1` `no_alloc`), and a device probe showed:

| Check | Before | After |
| --- | --- | --- |
| `OutputDevice::name` | `{0.0.0.00000000}.{046507fd-…}` | `Speakers (High Definition Audio Device)` (the GUID stays in `id`) |
| `default_sample_rate` | `8000` | `48000` |
| Open at `47952 Hz` | `8000 Hz` | `48000 Hz` |
| Open at `44100` / `48000` / `0` | `44100` / `48000` / `8000` | `44100` / `48000` / `48000` |
| Reopen by GUID id, moved index, friendly-name id | GUID id only | all three resolve to the same endpoint |

#### Verbatim Winix Transcript (`check` + `hotplug`)

```text
# Pass 2: hikari-audio-output WASAPI check (job-e84af05b52a84235bb988046dba049c2)
=== RAW CPAL HOSTS & DEVICES ===
default_host_api="WASAPI"
available_hosts=[Wasapi]
host=Wasapi default_id=Some("{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}") default_desc=Some("Speakers (High Definition Audio Device)")
  [0] desc="Speakers (High Definition Audio Device)" id="{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}" default_cfg=Some(SupportedStreamConfig { channels: 2, sample_rate: 48000, buffer_size: Range { min: 480, max: 480 }, sample_format: F32 }) ranges=[... 112 discrete 2ch ranges from 8000..=384000Hz ...]

=== RAW CPAL WASAPI OUTPUTSTREAMTIMESTAMP PROBE ===
raw_callbacks=152 play_call_ms=0.021 first_cb_ms=40.740 frames_min=480 frames_max=1056 positive_dac=151/152 dac_latency_ms_p50=35.229 p95=35.875 p99=35.938 min=0.000 max=35.938 stream_errors=0

=== HIKARI-AUDIO-OUTPUT CPALOUTPUT WASAPI CHECK ===
enumerated_count=1
  device id="WASAPI/0/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}" name="{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}" api="WASAPI" default=true max_ch=2 rate=8000
opened_default id="WASAPI/0/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}" negotiated=OutputFormat { sample_rate: 48000, channels: 2 } open_ms=37.856 est_latency_ms=5.333
prefilled_samples=24000 start_to_first_clock_ms=18.411 status=OutputStatus { open: true, running: true, device_lost: false, callbacks: 263, frames_consumed: 126816, silence_frames: 0, underruns: 0, discontinuities: 0 }
clock_samples=141 dac_derived=0 dac_hardware=141 buffer_frames=480 uncertainty_ms=10.000
dac_minus_stream_ms p50=35.396 p95=35.958 p99=36.021 max=36.021
heard_vs_wall_abs_ms samples=140 p50=4.181 p95=4.221 p99=4.227 max=4.227 final_signed_drift_ms=4.212 over_s=2.581
stream_vs_mono_abs_ms p50=0.002 p95=0.004 p99=0.008 | frames_vs_mono_abs_ms p50=17.528 p95=18.105 p99=18.214
rescan_while_open_count=1 still_running=true
stop_restart_ok epoch_before=1 epoch_after=4
reopen_moved_index_ok opened_id="WASAPI/0/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}"

=== SAMPLE-RATE FALLBACK & RUBATO RESAMPLER CHECK ===
requested_rate=44100 negotiated_rate=44100 fallback_triggered=false
nonstandard_requested_rate=47952 negotiated_rate=8000 fallback_triggered=true
rubato_10s_stereo 48000->44100Hz elapsed_ms=87.913 realtime_x=113.7x out_frames=440118
rubato_10s_stereo 44100->48000Hz elapsed_ms=69.988 realtime_x=142.9x out_frames=479040
live_resampled_stream 44100->44100Hz resampled_rms=0.1412 status=OutputStatus { open: true, running: true, device_lost: false, callbacks: 102, frames_consumed: 45577, silence_frames: 0, underruns: 0, discontinuities: 0 } clock_valid=true
PROBE PASSED (mode=check)

# Live USB audio hot-unplug & recovery (job-0bcae1ef10e34a3da8ad698fb8fe6d82)
=== WINDOWS WASAPI USB HOT-UNPLUG & RECOVERY CHECK ===
host=Wasapi default_id=Some("{0.0.0.00000000}.{f581f751-9016-451a-b1d9-60d80d21efd2}") default_desc=Some("Speakers (Audio Device)")
picked_usb_device desc="Speakers (Audio Device)" id="WASAPI/1/{0.0.0.00000000}.{f581f751-9016-451a-b1d9-60d80d21efd2}"
opened_usb fmt=OutputFormat { sample_rate: 48000, channels: 2 } open_id="WASAPI/1/{0.0.0.00000000}.{f581f751-9016-451a-b1d9-60d80d21efd2}"
pre_unplug_status=OutputStatus { open: true, running: true, device_lost: false, callbacks: 11, frames_consumed: 5856, silence_frames: 0, underruns: 0, discontinuities: 0 } clock_valid=true
HOTPLUG-READY
post_unplug lost_at_ms=Some(3468.6124999999997) stalled_only=false status=OutputStatus { open: true, running: false, device_lost: true, callbacks: 155, frames_consumed: 75456, silence_frames: 0, underruns: 0, discontinuities: 1 } clock_valid=false restart_res=Err(DeviceLost)
HOTPLUG-LOST
after_unplug_devices=1 usb_still_present=false
recovery_ok=true recovered_id="WASAPI/0/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}" fmt=OutputFormat { sample_rate: 48000, channels: 2 } status=OutputStatus { open: true, running: true, device_lost: false, callbacks: 20, frames_consumed: 10176, silence_frames: 0, underruns: 0, discontinuities: 0 } clock_valid=true
PROBE PASSED (mode=hotplug)
```

## New Crates and Verified Licences

Every new audio/DSP crate (and its transitive audio graph) was verified from crates.io `Cargo.toml` and is GPL-3.0-or-later compatible:

| Crate | Version | Licence | Role |
| --- | --- | --- | --- |
| `gpui` / `gpui_platform` | `=0.3.0` | `Apache-2.0` | UI framework (pinned per rewrite brief) |
| `cpal` | `=0.18.2` | `Apache-2.0` | Cross-platform audio output (ALSA/WASAPI/CoreAudio) |
| `alsa` / `alsa-sys` | `0.11.0` / `0.4.0` | `Apache-2.0/MIT` / `MIT` | Linux ALSA backend (via `cpal`) |
| `coreaudio-rs` / `objc2-*` | `0.14.2` / `0.3.2` | `MIT/Apache-2.0` / `Zlib OR Apache-2.0 OR MIT` | macOS audio backend (via `cpal`) |
| `rubato` | `=5.1.0` | `MIT OR Apache-2.0` | High-quality FFT resampling when device rate differs |
| `audioadapter` / `audioadapter-buffers` / `audioadapter-sample` | `5.0.0` / `5.2.0` / `5.2.0` | `MIT OR Apache-2.0` | Interleaved buffer adapters (via `rubato`) |
| `rustfft` / `realfft` | `=6.4.0` / `3.5.1` | `MIT OR Apache-2.0` / `MIT` | Spectrum STFT and FFT resampler |
| `dasp_sample` / `strength_reduce` / `transpose` / `primal-check` | `0.11.0` / `0.2.4` / `0.2.3` / `0.3.4` | `MIT OR Apache-2.0` | DSP math helpers (via `cpal` / `rustfft`) |
| `windowfunctions` / `visibility` / `audio-codec-algorithms` | `0.1.1` / `0.1.1` / `0.8.1` | `MIT` / `Zlib OR MIT OR Apache-2.0` / `0BSD OR Apache-2.0` | Windowing & audio helpers (via `rubato` / `cpal`) |
| `image` | `=0.25.10` (`default-features = false`) | `MIT OR Apache-2.0` | `Frame` / `RgbaImage` wrapper for `RenderImage` (matched to GPUI's version) |

## Go / No-Go Per Platform

| Platform | Rendering (Waveform + Spectrum) | Audio Playback (`cpal` + `rubato`) | Status |
| --- | --- | --- | --- |
| **Linux (Wayland/X11, Vulkan, PipeWire)** | **Go** (locked `16.66 ms` 60 Hz across all 8 phases at `952x1022` on GTX 1070 Ti; `0.09 ms` quads, `0.25 ms` with spectrum; scales linearly to `0.22 ms` / `0.53 ms` at `1920 px`) | **Go** (`12.3 – 19.1 ms` start latency, `37.1 – 37.3 ms` DAC latency, `0` underruns, `0` stream errors, `5.4 ms` p99–p50 jitter, `1,252x` realtime `rubato`) | Ready for Phase 1 |
| **Windows (D3D11 + WASAPI)** | **Compile + unit tests Go** (`windows-2025` MSVC `14.52.37025` / SDK `10.0.26100.0`, `308.9 s` cold release, `0` warnings, `7/7` tests in `0.02 s`, PR `#1902` run `48598344688`) | **Go** (Winix Windows 11 Build `26200` `hikari-audio-output`: `24/24` tests pass; `35.4 – 35.8 ms` hardware DAC latency, `0.001 – 0.002 ms` QPC stream-time tracking, `0` underruns/errors, `87 – 143x` realtime `rubato`, live USB hot-unplug -> `DeviceLost` + default ICH9 HDA recovery; `#2335` tracks 3 `cpal_output.rs` metadata/fallback bugs) | Verified (`#2335` for `v0.1.0-beta.8`) |
| **macOS (Metal + CoreAudio)** | **Expected Go** | **Pending hardware proof** (CoreAudio `mach_absolute_time` `StreamInstant`) | Verify when macOS CI/host is available |

## What Phase 1 Should Build

1. **Waveform rendering:** default to **`window.paint_quad`** (one vertical bar per pixel column) backed by `hikari-peak-pyramid` zoomed out and raw PCM zoomed in. It is 3–5× faster than `PathBuilder::fill` on quiet desktop runs (`0.09 ms` vs `0.27 – 0.46 ms` at `952 px`). Reserve `PathBuilder::stroke` strictly for zoomed-in sub-sample polylines (`< 1 sample/px`).
2. **Spectrum rendering:** keep **`512x256` BGRA `RenderImage` tiles** (`<= 512 px` so wgpu packs them in the shared atlas without per-tile texture creation), computed off-thread on GPUI's background executor and evicted via `window.drop_image(...)` from a bounded LRU cache. Switch from complex `rustfft` to `realfft` with a per-worker reused planner to cut tile build cost further below `2.9 ms`.
3. **Audio output crate (`hikari-audio-output`, `#![forbid(unsafe_code)]`):** build on `cpal = "=0.18.2"` + `rubato = "=5.1.0"` using the lock-free `AtomicU32` SPSC ring and odd/even seqlock `ClockEstimate` proven here. Keep stream pause/drop on idle, handle `StreamError` / device-change reconnects on a supervisor thread, and wire into `hikari-audio-library` (`#1871`). In Phase 1's playback clock tests, anchor wall-clock comparisons to the first heard DAC instant (accounting for `dac_latency_ms` and priming offset).
4. **Hitting `#1909` (`2x` floor / `3x` aim vs `qt-final`, memory `<= qt-final`) across all four `docs/rewrite/perf.md` audio rows:**
   - `blackbox.audio.open_peaks`: build `PeakPyramid` incrementally on the decode thread (`~21.4 ms` for 24-min stereo), persist the `.peaks` sidecar for warm reopens, share decoded sources across tabs via `hikari-audio-library`, and use positional `pread`/`ReadFile` (no mutex-serialized seeks on disk cache).
   - `blackbox.audio.waveform_scroll_zoom`: paint via `window.paint_quad` (`0.09 ms` at `952 px`, `0.22 ms` at `1920 px`) from `PeakPyramid::range` (`0.025 – 0.067 ms`) into a reused column buffer (zero per-frame heap allocations, no QML scene-graph churn).
   - `blackbox.audio.spectrum_render`: compute `512x256` BGRA `RenderImage` tiles off-thread using `realfft` with a reused per-worker planner, keep tiles `<= 512 px` for shared wgpu atlas packing (`0.25 ms` paint at `952 px`, `0.53 ms` at `1920 px`), and enforce bounded LRU eviction via `window.drop_image(...)` so `Pss` stays below `qt-final`.
   - `blackbox.audio.scrub`: keep the `cpal` device handle/stream reusable across seeks (never rescan host audio devices on play/scrub), flush the lock-free `AtomicU32` ring via `seek_gen` in O(1), and repaint the cursor/waveform directly on GPUI canvas.
5. **Windows WASAPI follow-up (`#2335`, `v0.1.0-beta.8`):** the Winix VM WASAPI verification is complete and confirms `cpal 0.18.2` + `rubato 5.1.0` are Go on Windows; fix the 3 `src/audio-output/src/cpal_output.rs` metadata/fallback bugs surfaced by the VM run (`OutputDevice::name` GUID exposure, `8000 Hz` default-rate reporting, and `8000 Hz` non-standard rate fallback) in `#2335`.
