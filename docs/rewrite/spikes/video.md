# GPUI video playback spike (#1874)

**Status:** Draft — Linux Vulkan (`wgpu`) and Windows `D3D11` (Winix VM, WARP software rasterizer) both verified bit-exact; 5-minute quiet real-GPU owner window (X11 + Wayland) pending.

**Decision:** **GO on path (b)** (GPU YUV video primitive in GPUI) on both Linux (`wgpu`) and Windows (`D3D11`). **NO-GO on path (a)** (CPU YUV→BGRA into `gpui::RenderImage`), which misses frame budget structurally at 1080p60 and 4K30 due to per-frame texture allocation and UI-thread copies.

- **Spike code branches (not for merge):** `spike/video` (`8cd5dd4dc`) and `spike/subtitles-over-video` (`966bd860f`)
- **GPUI patch diff:** [`gpui-0.3.0-yuv.patch`](./gpui-0.3.0-yuv.patch) (12 files, `+1409/-22` against `gpui 0.3.0` + `gpui_renderer_wgpu 0.3.0` + `gpui_renderer_d3d11 0.3.0`; includes `Rgba8Premul` + `dirty_rect` used by #1875 and `headless` verification helpers; 0 new crates)

## Platform verdict

| Platform / backend | Path (a): CPU BGRA `RenderImage` | Path (b): GPU YUV primitive | Notes |
|---|---|---|---|
| Linux X11 (`wgpu` / Vulkan) | **NO-GO** | **GO** (pending quiet 5-min owner window) | Bit-exact (`max_diff=0`) on 4 clips; 0.67 ms 1080p / 3.24 ms 4K full GPU completion headless |
| Linux Wayland (`wgpu` / Vulkan) | **NO-GO** | **Pending** (owner window) | Headless Hyprland (`AQ_BACKENDS=headless`) crashes on NVIDIA host (`CBackend::create() failed!`); uses same `wgpu` renderer |
| Windows (`D3D11`) | **NO-GO** | **GO** (verified on Winix VM WARP) | Bit-exact (`max_diff=0`) on all 4 clips including 10-bit `R16_UNORM` + strided `1918×1080`; live 4K30 hits 33.6 ms p50 even on software WARP |

## Machine, adapter, and test conditions

- **Host:** Linux x86_64, NVIDIA GeForce GTX 1070 Ti, driver `580.196.11`, `is_software_emulated = false`, `MemoryMax=4G` systemd cgroup per run.
- **Load label:** All Linux numbers below were measured **under build load** (1-min load average 6.6–9.3 across concurrent Phase 0 builds). Quiet 5-minute numbers will replace/augment the X11 and Wayland tables after the batched owner window.
- **Test clips (synthetic ffmpeg H.264, never committed):**
  - `1080p24_bt709_lim_8bit.mkv`: 1920×1080, 23.976 fps, 15 s (360 frames), H.264 High@4.1, `yuv420p`, BT.709 limited
  - `1080p60_bt709_lim_8bit.mkv`: 1920×1080, 60 fps, 15 s (900 frames), H.264 High@4.2, `yuv420p`, BT.709 limited
  - `4k30_bt709_lim_8bit.mkv`: 3840×2160, 30 fps, 15 s (450 frames), H.264 High@5.1, `yuv420p`, BT.709 limited
  - Colour & stride verification clips (`#C04020` = RGB 192,64,32 lossless CRF 0): `verify_bt601_lim_8bit.mkv` (640×360), `verify_bt709_full_8bit.mkv` (640×360), `verify_bt2020_lim_10bit.mkv` (640×360 `yuv420p10le`), `verify_strided_solid_1918x1080.mkv` (1918×1080, `linesize=[1920,960,960]`)

## What was tried

### Path (a): FFMS2 planar → `yuv` crate → `gpui::RenderImage`

Decode on a worker thread via a spike-only C11 FFMS2 planar shim (exposing native `Data[0..3]`, `Linesize[0..3]`, `AVPixelFormat`, `ColorSpace`, `ColorRange` without swscale BGRA conversion), convert to BGRA with `yuv 0.8.21` (SIMD, honouring real matrix, range, bit depth, and row strides), wrap in `Arc<RenderImage>`, paint via `window.paint_image`, and drop the previous frame via `cx.drop_image`.

**Why path (a) fails structurally:**
1. `gpui::RenderImage::data` (`gpui-0.3.0/src/assets.rs:48`) is private with no `into_inner`, so painted 8.3 MiB (1080p) / 33.2 MiB (4K) BGRA buffers cannot be returned to a recycle pool; every painted frame allocates a fresh `Vec<u8>`.
2. `WgpuAtlas::get_or_insert_with` (`gpui_renderer_wgpu-0.3.0/src/wgpu_atlas.rs:444-555`) misses the atlas on every new `ImageId`, creates a dedicated full-frame `wgpu::Texture`, synchronously copies 8.3 / 33.2 MiB on the UI thread via `swizzle_upload_data(...).into_owned()` (plus CPU R/B swap when targeting `Rgba8Unorm`), calls `queue.write_texture`, and then `cx.drop_image` destroys the texture and schedules `device.poll(PollType::Poll)`.
3. This puts `ui_paint_us` alone at **42.6 ms p50 / 69.5 ms p99** at 4K/30 (budget 33.33 ms) and **5.3 ms p50 / 10.6 ms p99** at 1080p/60 (budget 16.67 ms) before `WgpuRenderer::draw()` or `vkQueuePresentKHR` runs.

### Path (b): GPU YUV video primitive in GPUI

Added a platform-neutral `PaintVideoFrame` primitive and `Window::paint_video_frame(bounds, surface_id, frame)` to `gpui` (`scene.rs`, `window.rs`) and a persistent planar-texture pipeline to `gpui_renderer_wgpu` (`wgpu_context.rs`, `shaders.wgsl`, `wgpu_renderer.rs`):

- **Supported formats:** 8-bit planar (`Yuv420p8`, `Yuv422p8`, `Yuv444p8`), 8-bit semi-planar (`Nv12`), 10-bit LSB planar (`Yuv420p10Le`, `Yuv422p10Le`, `Yuv444p10Le`), and 10-bit MSB semi-planar (`P010Le`).
- **Colour accuracy:** Matrix (`Bt601`, `Bt709`, `Bt2020`), range (`Limited`, `Full`), and bit-depth sample scaling are precomputed into an 80-byte `VideoFrameParams` uniform (`range_params`, `matrix_coeffs`, `sample_scale`, `layout_flags`) — zero colour-space branches in `fs_video_frame`.
- **10-bit hardware textures:** Requests `wgpu::Features::TEXTURE_FORMAT_16BIT_NORM` when supported and filterable (`R16Unorm` / `Rg16Unorm`, enabled on GTX 1070 Ti Vulkan); falls back to packed `Rg8Unorm` / `Rgba8Unorm` with `textureLoad` unpacking on adapters without 16-bit norm support (e.g. GLES/WebGL).
- **Zero per-frame allocation:** Persistent `(y_texture, u_texture, v_texture)`, `params_buffer`, and `BindGroup` keyed by `VideoSurfaceId`, reallocated only on `(width, height, format)` change, updated in place via `queue.write_texture` passing FFMS2's `linesize[i]` directly as `bytes_per_row` (2.67× less upload bandwidth than BGRA for 4:2:0). Re-paints with an unchanged `frame.generation` skip `queue.write_texture` completely; unused surfaces are evicted after 2 frames. On the CPU side, `VideoFrameData::planes` is public so `Arc::try_unwrap` recycles the planar `Vec<u8>` pool back to the decode worker (4 initial allocations total per run, 0 steady-state allocations).
- **Scene z-order:** Participates in `PrimitiveBatch::VideoFrames` with GPUI's standard quad depth cursor, so opaque backgrounds behind and alpha-blended GPUI elements / libass subtitles (#1875) on top composite natively.

## Measurements (Linux, under build load)

### 1. Real Vulkan GPU colour and z-order verification (`--verify-gpu`)

Rendered through `WgpuHeadlessRenderer` on NVIDIA GeForce GTX 1070 Ti and compared against path (a)'s CPU `yuv 0.8.21` output, plus an opaque background quad behind and a semi-transparent overlay quad (`rgba(0x0040ff80)`) painted above the video frame:

| Clip | Format / Matrix / Range | Strides | GPU RGBA | CPU RGB | Max diff | Overlay RGBA |
|---|---|---|---|---|---:|---|
| `verify_bt601_lim_8bit.mkv` | 640×360 `Yuv420p8` BT.601 Limited | `[640,320,320]` | `(193,64,32,255)` | `(193,64,32)` | **0** | `(96,64,144,255)` |
| `verify_bt709_full_8bit.mkv` | 640×360 `Yuv420p8` BT.709 Full | `[640,320,320]` | `(191,62,29,255)` | `(191,62,29)` | **0** | `(95,63,142,255)` |
| `verify_bt2020_lim_10bit.mkv` | 640×360 `Yuv420p10Le` BT.2020 Limited (`R16Unorm`) | `[1280,640,640]` | `(193,63,31,255)` | `(193,63,31)` | **0** | `(96,64,143,255)` |
| `verify_strided_solid_1918x1080.mkv` | 1918×1080 `Yuv420p8` BT.709 Limited | `[1920,960,960]` | `(191,62,30,255)` | `(191,62,30)` | **0** | `(95,63,143,255)` |

### 2. Headless Vulkan upload + YUV shader benchmark (`--bench-gpu`, load avg 9.3, cgroup peak 323 MiB)

Measures decode, planar buffer copy, `WgpuRendererCore::render_frame` (`queue.write_texture` + shader draw + `queue.submit`), and full GPU completion (`device.poll(Wait)`) without Xvfb present readback:

| Stream (target) | Frame budget | `decode` p50 | `plane_copy` p50 | `gpu_submit` p50 / p95 | `gpu_complete` p50 / p95 / p99 |
|---|---:|---:|---:|---:|---:|
| 1080p24 (n=120, 2 th) | 41.67 ms | 1.51 ms | 0.21 ms | 0.39 / 0.59 ms | **0.67 / 0.95 / 1.51 ms** |
| 1080p60 (n=120, 2 th) | 16.67 ms | 1.80 ms | 0.31 ms | 0.47 / 1.02 ms | **0.79 / 1.34 / 3.27 ms** |
| 4K30 → 1080p (n=90, 4 th) | 33.33 ms | 0.10 ms | 1.69 ms | 2.27 / 3.25 ms | **3.24 / 4.28 / 9.98 ms** |

### 3. Side-by-side 10 s `vx11` A/B runs (same binary `8cd5dd4dc`, load avg 6.6–9.0, VRAM flat 50 MiB)

| Stream | Path | `convert`/`copy` p50 | `ui_paint` p50 / p95 / p99 | `interval` p50 | `fresh` allocs | RSS peak / cgroup peak |
|---|---|---:|---:|---:|---:|---:|
| `--solid-quad` control | — | — | 0.000 ms | 64.0 ms | 0 | 205 / 117 MiB |
| 1080p24 (2 th) | **(a)** | 0.90 ms | 7.17 / 10.80 / 15.56 ms | 80.0 ms | 127 | 339 / 279 MiB |
| 1080p24 (2 th) | **(b)** | **0.36 ms** | **0.026 / 0.037 / 0.055 ms** | **64.0 ms** | **4** | **302 / 230 MiB** |
| 1080p60 (2 th) | **(a)** | 0.87 ms | 5.29 / 9.83 / 10.57 ms | 80.0 ms | 128 | 341 / 231 MiB |
| 1080p60 (2 th) | **(b)** | **0.36 ms** | **0.026 / 0.044 / 0.057 ms** | **64.0 ms** | **4** | **304 / 194 MiB** |
| 4K30 (4 th) | **(a)** | 3.50 ms | 42.59 / 50.18 / 69.50 ms | 112.0 ms | 91 | 537 / 458 MiB |
| 4K30 (4 th) | **(b)** | **1.66 ms** | **0.025 / 0.042 / 0.066 ms** | **64.0 ms** | **4** | **371 / 262 MiB** |

Note on `ui_paint_us` boundary: path (a) performs texture creation, swizzle copy, and `queue.write_texture` synchronously inside `window.paint_image` (`ui_paint_us`); path (b) queues `PaintVideoFrame` in ~25 µs and runs in-place `queue.write_texture` during `WgpuRenderer::render_frame` (measured in section 2 above).

### Environment artefacts noted

- **Xvfb DRI3 readback:** `vx11` uses Xvfb without DRI3 (`DRI3 error: Could not get DRI3 device`), causing NVIDIA Vulkan WSI to read back every presented 1920×1080 frame over PCIe. Even a blank `--solid-quad` caps at 64.0 ms (15.6 Hz) and ~88.5% CPU, so `vx11` frame-interval and dropped-frame numbers are not go/no-go evidence. Path (b) rides cleanly on that 64.0 ms ceiling at all three resolutions, whereas path (a) slips to 80–112 ms and ~2× memory.
- **Headless Wayland on NVIDIA:** Isolated headless Hyprland (`AQ_BACKENDS=headless` with private `XDG_RUNTIME_DIR` and `dbus-run-session`) fails with `CBackend::create() failed!` on this NVIDIA host (same failure seen in the IME spike). Real-GPU Wayland and X11 numbers come from the batched owner window.

## Pending measurements

### Quiet 5-minute real-GPU owner window (X11 + Wayland)

One-line command (run from the `spike/video` worktree root with all builds paused):

```bash
DURATION=300 LABEL=owner-real-gpu bash out/spike-video/run-owner-bench.sh
```

| Backend | Stream | Path | Dropped % | `interval` p50 / p95 / p99 | CPU % | RSS start / 60s / end | VRAM |
|---|---|---|---|---|---|---|---|
| X11 | 1080p24 / 1080p60 / 4K30 | (b) vs (a) | *pending* | *pending* | *pending* | *pending* | *pending* |
| Wayland | 1080p24 / 1080p60 / 4K30 | (b) vs (a) | *pending* | *pending* | *pending* | *pending* | *pending* |

### Windows D3D11 VM window (completed, software WARP adapter)

- **Guest:** Windows 11 x64 (`windows-dev`, 6 vCPU, 12 GiB RAM), MSVC 14.51.36231, Windows SDK `fxc.exe` 10.0.26100.0 (`vs_4_1` / `ps_4_1`), `rustc 1.100.1`.
- **Adapter:** `Microsoft Basic Render Driver` (`driver=Unknown Vendor (ID: 0x1414) (10.0.26100.9818)`) — **WARP software D3D11 rasterizer** (note: `gpu_specs().is_software_emulated` reported `false` because the virtualized Basic Render Driver does not set `DXGI_ADAPTER_FLAG_SOFTWARE`, so all numbers below are explicitly labelled **software / WARP**).

#### D3D11 colour, 10-bit `R16_UNORM`, stride, and z-order verification (`--verify-gpu`, staging readback)

| Clip | Format / Matrix / Range | Strides | D3D11 RGBA | CPU RGB | Max diff | Overlay RGBA |
|---|---|---|---|---|---:|---|
| `verify_bt601_lim_8bit.mkv` | 640×360 `Yuv420p8` BT.601 Limited | `[640,320,320]` | `(193,64,32,255)` | `(193,64,32)` | **0** | `(96,64,144,255)` |
| `verify_bt709_full_8bit.mkv` | 640×360 `Yuv420p8` BT.709 Full | `[640,320,320]` | `(191,62,29,255)` | `(191,62,29)` | **0** | `(95,63,142,255)` |
| `verify_bt2020_lim_10bit.mkv` | 640×360 `Yuv420p10Le` BT.2020 Limited (`R16_UNORM`) | `[1280,640,640]` | `(193,63,31,255)` | `(193,63,31)` | **0** | `(96,64,143,255)` |
| `verify_strided_solid_1918x1080.mkv` | 1918×1080 `Yuv420p8` BT.709 Limited | `[1920,960,960]` | `(191,62,30,255)` | `(191,62,30)` | **0** | `(95,63,143,255)` |

#### D3D11 offscreen upload + shader draw (`--bench-gpu`, software WARP, no present)

| Stream (target) | Frame budget | `decode` p50 | `plane_copy` p50 | `d3d11_render` p50 / p95 / p99 | `frame_total` p50 / p99 | Working set HWM |
|---|---:|---:|---:|---:|---:|---:|
| 1080p24 (n=60, 2 th) | 41.67 ms | 0.16 ms | 0.29 ms | 7.70 / 11.79 / 17.45 ms | 8.29 / 18.20 ms | 127 MiB |
| 1080p60 (n=60, 2 th) | 16.67 ms | 0.12 ms | 0.27 ms | 7.31 / 8.77 / 10.96 ms | 7.81 / 11.52 ms | 127 MiB |
| 4K30 → 1080p (n=30, 4 th) | 33.33 ms | 0.34 ms | 1.61 ms | 10.91 / 15.55 / 22.13 ms | 12.97 / 23.81 ms | 191 MiB |

#### Live 10 s D3D11 window checks (software WARP)

| Stream | Path | `convert`/`copy` p50 | `ui_paint` p50 / p99 | `interval` p50 | Dropped % | `fresh` allocs | CPU mean | Peak WS |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `--solid-quad` control | — | — | 0.008 / 0.074 ms | 36.1 ms | 0.42% | 0 | 14.0% | 85 MiB |
| 1080p24 (2 th) | **(a)** | 0.69 ms | 1.668 / 2.845 ms | 46.2 ms | 2.50% | 235 | 53.2% | 195 MiB |
| 1080p24 (2 th) | **(b)** | **0.27 ms** | **0.042 / 0.218 ms** | **46.4 ms** | **1.25%** | **3** | 60.6% | **146 MiB** |
| 4K30 (4 th) | **(b)** | **0.99 ms** | **0.044 / 0.360 ms** | **33.6 ms** | **4.67%** | **4** | 89.2% | **239 MiB** |

Even on CPU-emulated WARP D3D11, path (b) renders bit-exact YUV (including 10-bit `DXGI_FORMAT_R16_UNORM` and strided `1918×1080`), cuts `ui_paint` by **40×** (1.67 ms → 42 µs) and fresh buffer allocations from **235 → 3**, and sustains **~29.8 fps** live at 4K/30 with 239 MiB peak working set. Hardware D3D11 GPUs will drop the WARP pixel-shader cost from 7–11 ms to sub-millisecond.

## D3D11 renderer implementation

`PrimitiveBatch::VideoFrames` is implemented in `gpui_renderer_d3d11-0.3.0` (included in [`gpui-0.3.0-yuv.patch`](./gpui-0.3.0-yuv.patch)) using the exact same `gpui` types (`PaintVideoFrame`, `VideoFrameData`, `VideoPixelFormat`, `VideoColorMatrix`, `VideoColorRange`):

1. **`gpui_renderer_d3d11/build.rs` (+2/-1 lines):** adds `"video_frame"` to `SHADER_MODULES` so `fxc.exe` compiles `video_frame_vertex` (`vs_4_1`) and `video_frame_fragment` (`ps_4_1`) into `.cso` objects automatically on Windows.
2. **`gpui_renderer_d3d11/src/shaders.hlsl` (+67 lines):** `cbuffer VideoFrameParams : register(b2)` (same 80-byte layout as WGSL), `Texture2D t_video_y / t_video_u / t_video_v` (`t0`/`t1`/`t2`), `video_frame_vertex` (4-vertex triangle strip clipped to `content_mask`), and `video_frame_fragment` (exact same range + matrix math + `Rgba8Premul` pass-through).
3. **`gpui_renderer_d3d11/src/directx_renderer.rs` (+430/-7 lines):**
   - `VideoFramePipeline` with premultiplied blend state (`ONE / INV_SRC_ALPHA`) + depth compare `GREATER` (no depth write).
   - `FxHashMap<VideoSurfaceId, VideoSurfaceEntry>` holding persistent `ID3D11Texture2D` + `ID3D11ShaderResourceView` in `DXGI_FORMAT_R8_UNORM`, `DXGI_FORMAT_R8G8_UNORM`, `DXGI_FORMAT_R8G8B8A8_UNORM`, `DXGI_FORMAT_R16_UNORM`, and `DXGI_FORMAT_R16G16_UNORM` (all guaranteed filterable on D3D11 feature level 10.0+, so no 16-bit software unpack fallback is needed).
   - In-place upload (and `dirty_rect` sub-rect upload) via `ID3D11DeviceContext::UpdateSubresource` with `RowPitch = plane.stride`, skipped when `frame.generation` is unchanged; evicted after 2 unused frames and cleared in `handle_device_lost_impl`.
   - `PrimitiveBatch::VideoFrames(range)` draws in scene z-order with `D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP`, `Draw(4, 0)`.

## Crates and licences

| Crate | Version | Licence | Role |
|---|---|---|---|
| `gpui` | `=0.3.0` (patched) | Apache-2.0 | UI framework + `PaintVideoFrame` scene primitive |
| `gpui_platform` | `=0.3.0` | Apache-2.0 | Windowing / event loop (`x11`, `wayland`, Windows) |
| `gpui_renderer_wgpu` | `=0.3.0` (patched) | Apache-2.0 | Persistent YUV textures + WGSL shader |
| `yuv` | `=0.8.21` | BSD-3-Clause OR Apache-2.0 | Path (a) baseline & CPU reference (not needed for path (b) runtime) |
| `image` | `=0.25.10` | MIT OR Apache-2.0 | Path (a) `RenderImage` wrapper & headless pixel readback |
| `smallvec` | `=1.16.6` | MIT OR Apache-2.0 | Path (a) `RenderImage` frame list |
| `cc` (build) | `=1.13.0` | MIT OR Apache-2.0 | Compiles spike-only C11 FFMS2 planar shim |

All licences are GPL-3.0-compatible. Path (b) adds **zero** new crates beyond GPUI itself.

## Recommendations for Phase 1

1. **Fork GPUI (`altqx/gpui`) at `v0.3.0` + YUV primitive** (once D3D11 passes on the VM) and open the upstream Discussion for a cross-platform `PaintVideoFrame` primitive.
2. **Move the FFMS2 planar shim into `rust/bridges/ffms2`:** add a `get_planar_frame` method returning native `Data[0..3]`, `Linesize[0..3]`, `AVPixelFormat`, `ColorSpace`, and `ColorRange` without swscale BGRA conversion. Keeps zero new C/C++ dependencies and feeds path (b) directly.
3. **Recycle planar buffers via `Arc::try_unwrap`** in the Phase 1 video player so steady-state playback allocates 0 bytes/frame on both CPU and GPU.
4. **Build #1875 (libass subtitles over video)** on top of path (b), compositing subtitle bitmaps in the same GPUI scene above `PaintVideoFrame`.
