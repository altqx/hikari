# GPUI subtitle Grid at 100,000 lines: spike report

Phase 0 spike for [#1876](https://github.com/altqx/hikari/issues/1876) (tracker [#1886](https://github.com/altqx/hikari/issues/1886), owner Q1148): draw the subtitle Grid directly as a custom GPUI `Element` at 100,000 lines, and measure open-to-first-paint, scroll and selection latency, and memory growth against the performance reference ([ADR 0011](../../adr/0011-performance-reference-contract.md), [performance.md](../../performance.md)).

Researched and measured 2026-12-10. Sections 1 to 6 report observed facts and measurements. Section 7 holds the verdict and Phase 1 recommendations.

## 1. Verdict

| Platform | Status | Summary |
| --- | --- | --- |
| Linux (Wayland / X11) | **Conditional go** | Direct GPUI `Element` at 100,000 lines opens in **294 ms p95** (parse 109 ms + first paint 150 ms), shapes and paints visible rows in **1.06 ms median / 5.3 ms p95 CPU** (O(viewport), flat between 50k and 100k and at 150% scale), and shows **−12.26 MiB** net PSS growth (**+0.0009 MiB/cycle** slope) over 30 open/scroll/close cycles. Wall-clock presented-frame intervals under `vx11` were **48–64 ms** because `Xvfb` has no DRI3 and forces an NVIDIA Vulkan framebuffer readback per frame; rerun `spikes/grid/bench.sh` in the owner's quiet real-GPU/Wayland window to confirm presented-frame intervals against ADR 0011's 20 / 34 ms gate. |
| Windows (D3D11) | **Not measured** | Crate graph is pure Rust on official `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` with zero Linux-only dependencies in `spikes/grid/src/` (memory sampling reads `/proc/self/smaps_rollup` and falls back cleanly to zero elsewhere). Needs a Windows D3D11 run before claiming Windows parity. |

## 2. What was built

Spike code lives on branch `spike/grid` (commit `297ceb1f8`) in its own standalone Cargo workspace `spikes/grid/` (not merged into `main`).

- **Custom GPUI `Element` (`SubtitleGridElement` + `SubtitleGridView`, `spikes/grid/src/grid.rs`):**
  - Zero per-row `div()` elements. `Render::render` returns one full-size focusable container wrapping `SubtitleGridElement`, which implements `request_layout`, `prepaint`, and `paint` directly on GPUI.
  - Only the sticky 9-column header (`#`, `L`, `Start`, `End`, `Style`, `Actor`, `Effect`, `CPS`, flexible `Text`) and the visible viewport slice (`34` rows at 1536×768 @ 100%, `32` rows at 150%) are shaped and painted per frame.
  - **ASS tag display as today (`spikes/grid/src/tags.rs`):** all three `GridTagsMode` modes (`Show`, `ReplaceWithSymbol` default `◆`, `Hide`) via a linear `{...}` brace scanner matching `LineTableModel::swapTags` semantics without regex and without mutating `Line.text`. In `Show` mode, `{...}` override blocks are styled with distinct `TextRun` ink alongside comment-row backgrounds, alternating row bands, a 3 px left accent bar on selected rows, and an active/focus row outline.
  - **Bounded `ShapedLine` cache (`spikes/grid/src/cache.rs`):** hard-capped at `1,024` entries keyed by `(LineId, column, tags_mode, comment_bit)`, keeping shaping memory strictly O(viewport). Selection changes do not invalidate shaped text; header cells are shaped once and cached.
  - **Batch-friendly clipping:** `window.with_content_mask` is pushed per cell only when `cell.width > room`, letting GPUI batch fixed columns (`#`, `L`, `Start`, `End`, `Style`, `Actor`, `Effect`, `CPS`) without splitting the sprite batch per cell.
  - **Document, selection, keyboard, and columns (`spikes/grid/src/model.rs`):** reads real ASS files through `hikari_ass::load_ass` into `hikari_subtitle::Document` with zero copying of `Line` text (indexed by `RowPlace { id, section, record }` and `HashMap<LineId, usize>`). Separate `active_id`, `anchor_id`, and dense `Vec<bool>` selection (`100 KB` for 100k rows) supporting click, `Shift+click` range, `Ctrl+click` toggle, `Ctrl+Shift+click` additive range, drag-select, `Ctrl+A`, `Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End` (+ `Shift` extensions), `Left`/`Right` column navigation, wheel scroll, and header divider drag-resize with double-click reset.
- **Reproducible one-command benchmark (`spikes/grid/bench.sh`):** generates synthetic `.ass` fixtures under `out/tmp/grid-bench/` (never committed, never owner's files), records `uptime`, `MemAvailable`, active `hk-*` units, `window.gpu_specs()`, and runs open, scroll, select, 150% DPI scale, and 30-cycle PSS measurements inside one `ui-slot vx11` session.

## 3. Environment, fixtures and caveats

- **Host:** `sapphire` (Linux `7.3.6-16-omarchy`, 6-core / 12-thread CPU, 31 GiB RAM). Exceeds ADR 0011's 4-core / 8 GiB / iGPU reference class; all numbers below are uncalibrated observations, not formal reference passes.
- **GPU adapter reported by `window.gpu_specs()`:** `NVIDIA GeForce GTX 1070 Ti`, driver `NVIDIA`, info `580.196.11`, `is_software_emulated = false`.
- **Display & load caveats (Run 2, `hk-ui-grid-bench2`, `2026-12-10T23:46:27+07:00` → `23:51:51+07:00`):**
  - **Under build load:** `load1 = 6.84 → 8.75`, `load5 = 9.32 → 8.82`, with `hk-ui2-wl-probe`, `hk-n10-host-build`, and `hk-ph-gpui-host` active alongside.
  - **Xvfb present-bound:** `vx11` runs an `Xvfb` server without DRI3 (`MESA-EGL: warning: DRI3 error: Could not get DRI3 device`), and `xrandr` reports `dot_clock = 0`, so GPUI's X11 backend falls back to a fixed `16 ms` refresh timer (`mode_refresh_rate`, `gpui_platform_linux/src/linux/x11/client.rs:2234`).
  - **Memory cap:** `systemd-run --user -p MemoryMax=4G -p OOMScoreAdjust=800`, started with `MemAvailable = 17,568 MiB`; unit cgroup memory peak was **243.6 MiB** (`0 B` swap).
- **Generated fixtures (`spikes/grid/src/generate.rs`, modelled on `tests/support/perf/generated_scripts.cpp` `ScriptKind::Mixed` plus Japanese, Korean, Arabic RTL, Thai, Tamil, combining marks, emoji, karaoke `\k`, `\N`, long wrapping lines, and comments):**
  - 100,000 lines: `14,016,294` bytes, SHA-256 `b71b90315a23503f842f19eafb955247d708b6322a09296b09a3f42adf101cbd`.
  - 50,000 lines: `6,966,953` bytes, SHA-256 `321c2a2267ebd09ef3c563ac5f6bf056fc0619539fc2849591df985d7f584527`.
- **Viewport & build:** Rust `1.100.1`, `--release --frozen`, `1536×768` logical viewport at `scale = 1.00` and `scale = 1.50` (`GPUI_X11_SCALE_FACTOR=1.5`).

## 4. Measurements against ADR 0011

All latencies are nearest-rank percentiles computed per run without pooling. Numbers below are from Run 2 (`out/logs/grid-bench-run2.out`), labelled **under build load, Xvfb present-bound**.

### 4.1 Open to parsed, selectable first paint (20 fresh warm processes after 1 priming run)

| Fixture | `read` p50 / p95 | `parse` p50 / p95 | `app_init` p50 / p95 | `first_paint` p50 / p95 | **Total p50 / p95 / max** | ADR 0011 warm gate (stretch) | Idle PSS p95 / RSS p95 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 100,000 lines (14.0 MB) | 9.53 / 12.88 ms | 101.62 / 108.75 ms | 22.72 / 25.13 ms | 134.06 / 150.23 ms | **268.77 / 294.29 / 363.77 ms** | ≤ 2,000 ms (≤ 1,000 ms) | 250.73 / 291.99 MiB |
| 50,000 lines (7.0 MB, G size) | 5.11 / 6.41 ms | 53.61 / 64.59 ms | 24.14 / 28.94 ms | 145.64 / 158.93 ms | **232.67 / 250.82 / 255.78 ms** | ≤ 2,000 ms (≤ 1,000 ms) | 191.96 / 233.83 MiB |

Even at 100,000 lines (twice fixture G) and under build load, fresh-process open-to-first-paint is **6.8× faster than the release gate** and **3.4× faster than the stretch target**.

### 4.2 Grid CPU frame cost (`prepaint` + `paint`, 2,510 frames @ 100%, 502 frames @ 150%)

Each interaction run executes 5 repetitions × 250 scroll frames (wheel scroll, PageDown, pseudo-random 100k jumps, cycling all 3 `GridTagsMode`s, and column-width drags) followed by 5 repetitions × 250 selection/keyboard ops (click, `Shift+click` 50k-row ranges, `Ctrl+click`, `Ctrl+A`, `PageDown`, `Shift+Down`, `Home`, `End`).

| Workload | Visible rows | `prepaint` p50 / p95 / max | `paint` p50 / p95 / max | `ShapeCache` hits / misses (cap 1,024) | Peak PSS / RSS |
| --- | --- | --- | --- | --- | --- |
| 100,000 lines, scale 1.00 | 34 | **0.634 / 4.633 / 8.587 ms** | **0.427 / 0.669 / 8.949 ms** | 432,798 / 338,934 | 261.14 / 303.52 MiB |
| 50,000 lines, scale 1.00 | 34 | **0.599 / 4.542 / 8.783 ms** | **0.423 / 0.655 / 2.692 ms** | 434,283 / 337,449 | 202.43 / 245.30 MiB |
| 100,000 lines, scale 1.50 | 32 | **0.569 / 5.196 / 7.981 ms** | **0.393 / 0.640 / 1.355 ms** | 83,556 / 64,476 | 267.01 / 309.71 MiB |

Doubling the document from 50,000 to 100,000 lines adds **0.035 ms** to median `prepaint` and **0.004 ms** to median `paint`. Scaling to 150% DPI (`2304×1152` physical pixels) leaves Grid CPU cost unchanged (~**0.96 ms** median, ~**5.8 ms** p95), well within a 16.67 ms 60 Hz frame budget.

### 4.3 Wall-clock scroll & select intervals (under build load, Xvfb present-bound)

| Workload | Rep 1 p50 / p95 / p99 / max | Rep 2 | Rep 3 | Rep 4 | Rep 5 | ADR 0011 gate (stretch) |
| --- | --- | --- | --- | --- | --- | --- |
| 100k scroll (scale 1.00) | 48.0 / 64.0 / 64.5 / 80.0 ms | 48.0 / 48.0 / 64.0 / 64.0 ms | 48.0 / 48.0 / 64.0 / 64.0 ms | 48.0 / 63.9 / 64.0 / 64.1 ms | 48.0 / 48.0 / 64.0 / 64.5 ms | 20 / 34 ms (17 / 25 ms) |
| 100k select/nav (scale 1.00) | 42.3 / 42.9 / 43.0 / 54.9 ms | 42.3 / 42.9 / 55.2 / 56.8 ms | 42.2 / 53.1 / 55.5 / 70.7 ms | 42.3 / 42.9 / 54.3 / 54.7 ms | 42.0 / 42.9 / 54.4 / 56.1 ms | 50 ms (25 ms) |
| 50k scroll (scale 1.00) | 48.0 / 48.0 / 48.4 / 64.0 ms | 48.0 / 48.0 / 48.0 / 48.4 ms | 48.0 / 48.0 / 48.0 / 48.0 ms | 48.0 / 48.0 / 48.1 / 64.0 ms | 48.0 / 48.0 / 48.0 / 64.6 ms | 20 / 34 ms (17 / 25 ms) |
| 50k select/nav (scale 1.00) | 43.5 / 43.9 / 43.9 / 43.9 ms | 43.3 / 43.8 / 43.8 / 43.8 ms | 43.3 / 43.8 / 56.8 / 58.3 ms | 42.6 / 43.8 / 56.3 / 59.4 ms | 43.0 / 43.8 / 56.4 / 57.3 ms | 50 ms (25 ms) |
| 100k @ 150% scale (1 rep) | Scroll: 64.0 / 80.0 / 80.3 / 96.1 ms; Select: 71.6 / 84.2 / 87.2 / 88.9 ms | — | — | — | — | — |

**Why wall-clock intervals snapped to exact `48.00 ms` (100%) and `64.00 ms` (150%):**
`Xvfb` exposes no DRI3 device, so NVIDIA Vulkan's X11 swapchain reads the rendered image back to CPU and blits via X11 on every present (~35 ms for `1536×768` → 3 × 16 ms = `48.00 ms`; ~55 ms for `2304×1152` → 4 × 16 ms = `64.00 ms`). Meanwhile `prepaint + paint` stayed `1.06 ms` / `0.96 ms` p50 across both scales. Because of this `Xvfb` presentation bottleneck, scroll/select wall-clock intervals remain **inconclusive** until `spikes/grid/bench.sh` is rerun in a quiet real-GPU/Wayland window.

### 4.4 Memory growth over 30 open/scroll/close cycles (100,000 lines, 5 priming + 30 measured)

| Metric | Measured (100k lines) | ADR 0011 release gate (stretch) |
| --- | --- | --- |
| Baseline idle PSS after 5 priming cycles (cycle 6) | 254.75 MiB (RSS 297.50 MiB) | — |
| Final idle PSS after 30 measured cycles (cycle 35) | 242.49 MiB (RSS 285.25 MiB) | — |
| Net idle growth (cycle 35 − cycle 6) | **−12.26 MiB** | ≤ +32 MiB (≤ +16 MiB) |
| Last-10-cycle OLS slope | **+0.0009 MiB/cycle** | ≤ 0.50 MiB/cycle (≤ 0.25 MiB/cycle) |
| Peak across all 35 cycles | 269.10 MiB PSS / 311.86 MiB RSS | ≤ 1,536 MiB (G+V+A combined) |

## 5. Build, crates and licences

- **Checks run on `spike/grid` (`297ceb1f8`):**
  - `cargo fmt --check` — pass.
  - `cargo clippy --release --lib --bins --frozen -- -D warnings` — pass (0 warnings, 1.40 s incremental).
  - `cargo build --release --frozen` — pass (0 warnings; cold build 6m19s, peak 2.1G; incremental 5.3 s).
- **Footprint:** `out/cargo/ui` = **1.5 GB** after release build (**1.9 GB** with clippy metadata); release binary `hikari-spike-grid` = **38 MB** unstripped.
- **New direct crates (all GPL-3.0-or-later compatible):**

| Crate | Version | Source | Licence |
| --- | --- | --- | --- |
| `gpui` | `=0.3.0` | crates.io | Apache-2.0 |
| `gpui_platform` | `=0.3.0` (`wayland`, `x11`) | crates.io | Apache-2.0 |
| `hikari-ass` | `0.1.0` | path (`rust/crates/ass`) | GPL-3.0-or-later |
| `hikari-subtitle` | `0.1.0` | path (`rust/crates/subtitle`) | GPL-3.0-or-later |

Resolved dependency graph: **684 packages** (including `gpui`'s known duplicate versions documented in `docs/research/gpui-rewrite.md` §1); every resolved package carries a GPL-3.0-compatible licence (MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, Unlicense, 0BSD, CC0-1.0, BSL-1.0, MPL-2.0, LGPL-2.1-or-later, NCSA, or `Apache-2.0 OR GPL-2.0-only` taking Apache-2.0).

## 6. GPUI 0.3.0 findings relevant to Phase 1

1. **`window.request_animation_frame()` panics outside `render`/`prepaint`/`paint`:** it calls `window.current_view().unwrap()`, which is only populated on the render stack. Code driving frames from `open_window` or `on_next_frame` must use `window.on_next_frame(...)` and `cx.notify()` directly.
2. **`on_scroll_wheel` is deprecated in GPUI 0.3.0:** use `InteractiveElement::on_scroll` with `ScrollEvent`.
3. **Avoid per-cell `ContentMask` when text fits:** skipping `window.with_content_mask` for cells whose `ShapedLine::width <= room` keeps GPUI's sprite batching intact and kept `paint` at **0.43 ms median / 0.67 ms p95** for 34 × 9 cells.
4. **Never include `selected` in the `ShapedLine` cache key:** selection changes row background only, not glyph shaping. Removing `selected` from `ShapeKey` eliminated full-viewport shaping flushes on `Shift+click` and `Ctrl+A`.
5. **X11 DPI override for automated testing:** GPUI X11 honors `GPUI_X11_SCALE_FACTOR=<f32>` directly (`gpui_platform_linux/src/linux/x11/client.rs:2631`), making 150% scale checks deterministic without `xrdb`.

## 7. What Phase 1 should build

1. **Adopt the direct GPUI `Element` architecture (Q1148):** `SubtitleGridElement` + `SubtitleGridView` over `hikari_subtitle::Document` with a hard-bounded `ShapedLine` cache (1,024–2,048 entries) and conditional per-cell `ContentMask`.
2. **Add O(1) chunk-indexed lookup or a compact row-to-chunk offset table in `hikari-subtitle`:** `Chunked::get` currently walks `self.chunks` linearly (~391 chunks at 100k lines). It stayed negligible for 34 visible rows, but a prefix-sum chunk table will keep random-access filters, sorts, and range operations O(log C).
3. **Add `ElideRight` truncation on cache miss** for overflowing cells (`ShapedLine::closest_index_for_x`) and a `text_revision` (`Line.change_version`) field in `ShapeKey` so in-place edits invalidate only the edited row.
4. **Keep `GridModel` decoupled from GPUI** (as in `spikes/grid/src/model.rs`) so filtering, sorting, grouping, folding, hidden-block markers, comparison/review/spell underlines, and `A11ySubtreeBuilder` (spike #1881) share one pure-Rust projection keyed by stable `LineId`.
5. **Quiet-window confirmation:** rerun `spikes/grid/bench.sh` on a real Wayland/Hyprland GPU session (and Windows D3D11) to replace the Xvfb present-bound scroll/select wall-clock rows in §4.3 before closing the ADR 0011 gate.

## 8. Not checked

- **Quiet real-GPU / Wayland presented-frame intervals:** deferred to the batched owner quiet window (Xvfb's lack of DRI3 dominated wall-clock present time).
- **Windows D3D11 build and run:** not run in this spike.
- **`cargo test --frozen` (`#[gpui::test]`):** unit tests and two `#[gpui::test]` suites (100k interaction and 1536×768 viewport) are committed in `spikes/grid/src/lib.rs`, but were not compiled in the small-build lane because enabling `gpui`'s `test-support` dev feature triggers a second full GPUI compile.
- **Screen readers (`A11ySubtreeBuilder` with Orca/NVDA):** covered by separate Phase 0 spike #1881.
- **Real user `.ass` corpora, filtering/sorting/grouping/folding, and inline editing:** Phase 1 work on top of this element.
