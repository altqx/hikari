# Spike `#1879`: Audio Waveform, Spectrum, and Playback in GPUI

- **Tracker:** `#1886` / card `#1879`
- **Spike branch (not merged):** `spike/audio` (`4d8f0726f`, standalone Cargo workspace in `spikes/audio/`, draft Windows MSVC CI PR `#1902` to be closed when this report lands)
- **Status:** **Preliminary (under build load, `vx11` readback)** — Windows MSVC compile and unit tests passed on CI (`#1902`); Linux go/no-go frame-pacing and real-device PipeWire audio drift await the planned batched quiet/owner window; Windows WASAPI device behavior awaits the Winix VM window; macOS awaits platform verification.

## Machine, Toolchain, Load, and GPU Adapter

- **Host:** Linux `7.3.6-16-omarchy` x86_64, AMD Ryzen 5 5600 (6 cores / 12 threads), 31 GiB RAM
- **Load during measurement (under build load):** `uptime` load average `8.73, 8.80, 10.16`; concurrent `hk-*` units active (`hk-n10-host-build`, `hk-ph-gpui-host`, `hk-ui-grid-bench2`, `hk-ui2-wl-probe`, `hk-ssh-master-akari-rvm-dis…`). All numbers below must be rerun in a quiet window before final go/no-go.
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1`
- **Display harness:** `/home/altq/Work/hikari-wt/bin/vx11` (private Xvfb + D-Bus; owner desktop untouched)
- **`window.gpu_specs()`:** `device_name = "NVIDIA GeForce GTX 1070 Ti"`, `is_software_emulated = false`, `driver_name = "NVIDIA"`, `driver_info = "580.196.11"` (real Vulkan GPU inside `vx11`). Because Xvfb lacks DRI3, NVIDIA Vulkan present reads back every frame and caps presentation at `48.0 ms` (~20.8 Hz); frame-interval numbers under `vx11` are **not** go/no-go evidence. Query and paint numbers below measure CPU + GPUI scene submission inside `prepaint`/`paint`.

## Rerunnable Quiet / Owner-Window Command

```bash
# Batched owner window (all builds paused, real desktop + PipeWire output, silent PCM):
systemd-run --user --wait --pipe --collect --unit hk-bf-audio-owner -p MemoryMax=4G -p OOMScoreAdjust=800 \
  "$PWD/out/cargo/bf/release/hikari-spike-audio" --bench --width 1920 --height 322 --duration-secs 1440 --frames 75 --real-device
```

Passing `--real-device` without `--audible` opens the default PipeWire/WASAPI sink with `gain = 0.0` (silent PCM) to measure real paced DAC latency and cursor drift without emitting sound; add `--audible` only when audible verification is desired. Without `--real-device`, Linux runs strictly open ALSA `null` PCM.

## What Was Tried

1. **Runtime synthetic 24-minute stereo audio + `hikari-peak-pyramid`:** generated 69,120,000 stereo 48 kHz `i16` frames (~276.5 MiB PCM) in memory at startup with multi-tone sweeps plus 1 s click impulses, populated `PeakPyramid` (`L0=256`, `L1=4096`, `L2=65536`), and queried `PeakPyramid::range` zoomed out (`>= 1024 samples/px`) vs raw PCM zoomed in.
2. **GPUI waveform canvas (`Quads` vs `Path`):** implemented interactive zoom (wheel around cursor pivot), horizontal scroll (drag and wheel), and scripted benchmarks comparing:
   - **Quads:** one `window.paint_quad(fill(...))` vertical bar per pixel column (`1,280` or `1,920` quads/frame).
   - **Path:** one closed upper/lower envelope polygon (`2,560` or `3,840` vertices) built with `PathBuilder::fill()` and drawn with `window.paint_path(...)`.
3. **GPUI tiled spectrum (`RenderImage`):** computed `512x256` BGRA STFT tiles (`rustfft`, 512-point Hann window) off the UI thread on GPUI's background executor, painted visible tiles with `window.paint_image(...)` (`<= 512 px` stays in the shared wgpu atlas rather than allocating per-tile dedicated textures), and evicted stale tiles from a 16-tile LRU via `window.drop_image(...)`.
4. **`cpal` playback + lock-free SPSC ring + seqlock clock + `rubato` resampling:** `#![forbid(unsafe_code)]` SPSC ring (`Box<[AtomicU32]>`) and odd/even seqlock `ClockEstimate` (matching `src/backends/audio_output_engine.cpp`), zero allocation or mutex locking in the `cpal` callback, and `rubato::Fft<f32>` resampling on the feeder thread. Automated runs strictly selected ALSA's `null` PCM (`cpal::DeviceId::new(HostId::Alsa, "null")`) and never opened the owner's PipeWire/default device.

## Measurements

### Build and Footprint (`CARGO_BUILD_JOBS=2`, `MemoryMax=6G`)

| Metric | Value |
| --- | --- |
| Cold release build (`spikes/audio`, 667 locked packages, Linux `-j2`) | `380 s` (`6m 19s`), `2.7 GiB` memory peak |
| Cold release build (`spikes/audio`, `windows-2025` MSVC `14.52.37025`, PR `#1902`) | `308.9 s` (`0` warnings), `7/7` unit tests pass in `0.02 s` |
| Incremental release rebuild (1 crate edit) | `10.06 – 11.46 s`, `536 – 836 MiB` peak |
| Target directory size (`out/cargo/bf`) | `1.6 GiB` |
| Unit tests (`cargo test --release`, 7 tests) | `7/7` pass in `0.03 s` (`374.9 MiB` peak) |
| Runtime RSS peak (24-min stereo PCM + GPUI + Vulkan + spectrum + `cpal`) | `350.9 – 394.3 MiB` (`0 B` swap) |
| 24-min 48 kHz stereo `PeakPyramid` build | `22.99 – 25.35 ms` |

### GPUI Waveform and Spectrum Paint Timings (`vx11`, under build load, GTX 1070 Ti, `is_software_emulated=false`)

All query and paint times are CPU + GPUI scene submission times per frame (45 frames/phase at `1280x202`, 75 frames/phase at `1920x301`), taken **under build load** (see above). Xvfb Vulkan readback capped frame presentation at `48.0 ms` (`p50`) across every phase; real-GPU frame pacing will be recorded in the batched owner window.

| Phase | Mode | Spectrum | Size | `samples/px` | Pyramid | Query p50 | Paint p50 | Paint p95 | Paint p99 |
| --- | --- | --- | --- | ---: | :---: | ---: | ---: | ---: | ---: |
| `quads_wide_scroll` | Quads | No | `1280x202` | `36,000` | Yes | `0.157 ms` | `0.129 ms` | `0.166 ms` | `0.179 ms` |
| `path_wide_scroll` | Path | No | `1280x202` | `36,000` | Yes | `0.164 ms` | `0.297 ms` | `0.382 ms` | `0.479 ms` |
| `quads_mid_zoom` | Quads | No | `1280x202` | `1,536` | Yes | `0.036 ms` | `0.137 ms` | `0.168 ms` | `0.173 ms` |
| `path_mid_zoom` | Path | No | `1280x202` | `1,536` | Yes | `0.037 ms` | `0.239 ms` | `0.299 ms` | `0.526 ms` |
| `quads_sample_zoom` | Quads | No | `1280x202` | `16` | No | `0.049 ms` | `0.142 ms` | `0.159 ms` | `0.220 ms` |
| `path_sample_zoom` | Path | No | `1280x202` | `16` | No | `0.046 ms` | `0.246 ms` | `0.293 ms` | `0.296 ms` |
| `quads_spectrum_scroll_evict` | Quads | Yes | `1280x202` | `2,048` | Yes | `0.038 ms` | `0.418 ms` | `1.486 ms` | `2.663 ms` |
| `quads_spectrum_playback_sync` | Quads | Yes | `1280x202` | `2,048` | Yes | `0.041 ms` | `0.434 ms` | `0.497 ms` | `0.618 ms` |
| `quads_wide_scroll` | Quads | No | `1920x301` | `36,000` | Yes | `0.221 ms` | `0.216 ms` | `0.244 ms` | `0.401 ms` |
| `path_wide_scroll` | Path | No | `1920x301` | `36,000` | Yes | `0.221 ms` | `0.446 ms` | `0.523 ms` | `0.564 ms` |
| `quads_mid_zoom` | Quads | No | `1920x301` | `1,536` | Yes | `0.051 ms` | `0.216 ms` | `0.248 ms` | `0.255 ms` |
| `path_mid_zoom` | Path | No | `1920x301` | `1,536` | Yes | `0.051 ms` | `0.370 ms` | `0.407 ms` | `0.416 ms` |
| `quads_sample_zoom` | Quads | No | `1920x301` | `16` | No | `0.066 ms` | `0.216 ms` | `0.244 ms` | `0.251 ms` |
| `path_sample_zoom` | Path | No | `1920x301` | `16` | No | `0.066 ms` | `0.416 ms` | `0.473 ms` | `0.513 ms` |
| `quads_spectrum_scroll_evict` | Quads | Yes | `1920x301` | `2,048` | Yes | `0.052 ms` | `0.525 ms` | `0.730 ms` | `0.746 ms` |
| `quads_spectrum_playback_sync` | Quads | Yes | `1920x301` | `2,048` | Yes | `0.053 ms` | `0.559 ms` | `0.887 ms` | `0.969 ms` |

- **Quads vs Path:** `paint_quad` is consistently ~1.8–2.3× faster than `PathBuilder::fill` + `paint_path` (`0.216 ms` vs `0.370–0.446 ms` p50 at 1920 px), because `paint_quad` avoids CPU Lyon polygon tessellation. Both stay well below 1 ms/frame.
- **Spectrum tiles and eviction:** off-thread `512x256` BGRA FFT generation averaged `3.30 – 3.88 ms/tile`. At `1920x301`, `28` tiles were computed and `12` were evicted live via `window.drop_image(...)` while scrolling, keeping paint time at `0.525 – 0.559 ms` p50 (`0.746 – 0.969 ms` p99) and total process RSS at `350.9 MiB`.

### `cpal` Playback (`alsa:null`) and `rubato` Resampling

| Probe | Result |
| --- | --- |
| `cpal 0.18.2` open `alsa:null` (`48000 Hz`, 2 ch, `f32`) | `13.17 – 19.40 ms` open/start latency, `0` stream errors, `0` discontinuities |
| Stress under unpaced `alsa:null` (headless 1 s / GUI 1920 px) | `1.12M` / `4.30M` lock-free callbacks (`21.9M` / `66.2M` frames), `524` / `1,696` expected underruns detected cleanly without panics or locks |
| `rubato 5.1.0` `Fft<f32>` (`48,000 -> 44,100 Hz`, 2 ch, 10 s = 480k frames) | `7.985 ms` (`1,252.4x` realtime; `< 0.08%` of one CPU core) |

**Important finding on ALSA `null` PCM:** ALSA's `null` plugin is **unpaced** — it discards buffers as fast as the CPU runs (~455× realtime here) and reports `dac_latency_ms = 0.000`. It validates device selection, `cpal` stream lifecycle, safe SPSC ring throughput, seqlock publication, and underrun detection under extreme callback rates without touching the owner's PipeWire device, **but it cannot measure real wall-clock cursor drift or DAC latency**. Real-device latency and cursor drift require a paced output device (PipeWire/ALSA hardware on Linux, WASAPI on Windows, CoreAudio on macOS) in a scheduled owner/VM window.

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
| **Linux (X11/Wayland, Vulkan)** | **Go** (`0.22 ms` quads, `0.53 ms` with spectrum tiles at 1920 px on GTX 1070 Ti) | **Go (engine)**; **Pending owner window** for real PipeWire/hardware latency & drift | Unblocked for Phase 1 |
| **Windows (D3D11 + WASAPI)** | **Compile + unit tests Go** (`windows-2025` MSVC `14.52.37025` / SDK `10.0.26100.0`, `308.9 s` cold release, `0` warnings, `7/7` tests in `0.02 s`, PR `#1902` run `48598344688`) | **Pending next VM window (unscheduled)** — WASAPI shared-mode timestamps, latency/drift, and sample-rate fallback via `rubato` | Add to next scheduled Winix VM window |
| **macOS (Metal + CoreAudio)** | **Expected Go** | **Pending hardware proof** (CoreAudio `mach_absolute_time` `StreamInstant`) | Verify when macOS CI/host is available |

## What Phase 1 Should Build

1. **Waveform rendering:** default to **`window.paint_quad`** (one vertical bar per pixel column) backed by `hikari-peak-pyramid` zoomed out and raw PCM zoomed in. Use `PathBuilder::stroke` only when zoomed past 1 pixel per sample (polyline connecting individual samples).
2. **Spectrum rendering:** keep **`512x256` BGRA `RenderImage` tiles** (`<= 512 px` so wgpu packs them in the shared atlas without per-tile texture creation), computed off-thread on GPUI's background executor with `rustfft` and evicted via `window.drop_image(...)` from a bounded LRU cache. Reuse `FftPlanner` per worker task rather than per tile to shave tile build cost further.
3. **Audio output crate (`hikari-audio-output`, `#![forbid(unsafe_code)]`):** build on `cpal = "=0.18.2"` + `rubato = "=5.1.0"` using the lock-free `AtomicU32` SPSC ring and odd/even seqlock `ClockEstimate` proven here. Keep stream pause/drop on idle, handle `StreamError` / device-change reconnects cleanly on a supervisor thread, and wire into `hikari-audio-library` (`#1871`).
4. **Hitting `#1909` (`2x` floor / `3x` aim vs `qt-final`, memory `<= qt-final`) across all four `docs/rewrite/perf.md` audio rows:**
   - `blackbox.audio.open_peaks`: build `PeakPyramid` incrementally on the decode thread (`~23–25 ms` for 24-min stereo), persist the `.peaks` sidecar for warm reopens, share decoded sources across tabs via `hikari-audio-library`, and use positional `pread`/`ReadFile` (no mutex-serialized seeks on disk cache).
   - `blackbox.audio.waveform_scroll_zoom`: paint via `window.paint_quad` (`0.22 ms` p50 at 1920 px) from `PeakPyramid::range` (`0.05–0.22 ms` p50) into a reused column buffer (zero per-frame heap allocations, no QML scene-graph churn).
   - `blackbox.audio.spectrum_render`: compute `512x256` BGRA `RenderImage` tiles off-thread using `realfft` (real-to-complex FFT halves work vs complex FFT, reusing the planner per worker thread), keep tiles `<= 512 px` for shared wgpu atlas packing (`0.53 ms` p50 paint), and enforce bounded LRU eviction via `window.drop_image(...)` so `Pss` stays below `qt-final`.
   - `blackbox.audio.scrub`: keep the `cpal` device handle/stream reusable across seeks (never rescan host audio devices on play/scrub), flush the lock-free `AtomicU32` ring via `seek_gen` in O(1), and repaint the cursor/waveform directly on GPUI canvas.
5. **Pending verifications before removing draft / closing `#1879`:**
   - **Owner desktop window (Linux PipeWire + real GPU):** run the `--real-device` one-liner above with all builds paused to capture real-GPU frame pacing and paced PipeWire start latency / cursor drift.
   - **Next VM window (Windows WASAPI, unscheduled):** run `hikari-spike-audio` on the Winix VM to verify WASAPI shared-mode stream timestamps, latency/drift, device hot-unplug, and `rubato` resampling when the endpoint rate differs from 48 kHz.
