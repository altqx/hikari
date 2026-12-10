# GPUI subtitle Grid at 100,000 lines: spike report

Phase 0 spike for [#1876](https://github.com/altqx/hikari/issues/1876) (tracker [#1886](https://github.com/altqx/hikari/issues/1886), owner Q1148): draw the subtitle Grid directly as a custom GPUI `Element` at 100,000 lines, and measure open-to-first-paint, scroll and selection latency, and memory growth against the performance reference ([ADR 0011](../../adr/0011-performance-reference-contract.md), [performance.md](../../performance.md)).

Researched and measured 2026-12-10 – 2026-12-11. Sections 1 to 6 report observed facts and measurements. Section 7 holds the verdict and Phase 1 recommendations.

## 1. Verdict

| Platform | Status | Summary |
| --- | --- | --- |
| Linux (Wayland / Hyprland) | **Go** | On the real Wayland display (quiet window, packs paused, GTX 1070 Ti `software=false`, 60 Hz), the direct GPUI `Element` at **100,000 lines** meets every ADR 0011 **release and stretch** target: warm open **278.6 ms p95** (gate 2,000 / 1,000 ms), scroll interval **16.66 ms p50 / 16.73–16.92 ms p95 / 16.90–17.09 ms p99** across all 5 runs (gate 20/34 ms, stretch 17/25 ms), select/keyboard **14.46–14.52 ms p95** (gate 50 / 25 ms), Grid CPU **`prepaint + paint` 0.84 ms median**, peak PSS **239.1 MiB** (RSS **275.9 MiB**), and 30-cycle PSS growth **−15.83 MiB** with **−0.0001 MiB/cycle** slope (gate ≤ 32 MiB / ≤ 0.50 MiB/cycle). |
| Linux (X11 / fractional scale) | **Go (with Xvfb caveat)** | Verified `scale=1.50` (`GPUI_X11_SCALE_FACTOR=1.5`) under `vx11`: Grid CPU remained flat at **0.96 ms median / 5.8 ms p95**. Wall-clock present under `Xvfb` was bounded by `Xvfb` lacking DRI3 (48–64 ms), which disappears on a real compositor. |
| Windows (D3D11) | **Not measured** | Pure Rust on official `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` with zero Linux-only dependencies in `spikes/grid/src/` (memory sampling reads `/proc/self/smaps_rollup` and falls back cleanly to zero elsewhere). Needs a Windows D3D11 run before claiming Windows parity. |

## 2. What was built

Spike code lives on branch `spike/grid` (commit `297ceb1f8`) in its own standalone Cargo workspace `spikes/grid/` (not merged into `main`).

- **Custom GPUI `Element` (`SubtitleGridElement` + `SubtitleGridView`, `spikes/grid/src/grid.rs`):**
  - Zero per-row `div()` elements. `Render::render` returns one full-size focusable container wrapping `SubtitleGridElement`, which implements `request_layout`, `prepaint`, and `paint` directly on GPUI.
  - Only the sticky 9-column header (`#`, `L`, `Start`, `End`, `Style`, `Actor`, `Effect`, `CPS`, flexible `Text`) and the visible viewport slice (`47` rows on tiled Hyprland Wayland, `34` rows at 1536×768 @ 100%, `32` rows at 150%) are shaped and painted per frame.
  - **ASS tag display as today (`spikes/grid/src/tags.rs`):** all three `GridTagsMode` modes (`Show`, `ReplaceWithSymbol` default `◆`, `Hide`) via a linear `{...}` brace scanner matching `LineTableModel::swapTags` semantics without regex and without mutating `Line.text`. In `Show` mode, `{...}` override blocks are styled with distinct `TextRun` ink alongside comment-row backgrounds, alternating row bands, a 3 px left accent bar on selected rows, and an active/focus row outline.
  - **Bounded `ShapedLine` cache (`spikes/grid/src/cache.rs`):** hard-capped at `1,024` entries keyed by `(LineId, column, tags_mode, comment_bit)`, keeping shaping memory strictly O(viewport). Selection changes do not invalidate shaped text; header cells are shaped once and cached.
  - **Batch-friendly clipping:** `window.with_content_mask` is pushed per cell only when `cell.width > room`, letting GPUI batch fixed columns (`#`, `L`, `Start`, `End`, `Style`, `Actor`, `Effect`, `CPS`) without splitting the sprite batch per cell.
  - **Document, selection, keyboard, and columns (`spikes/grid/src/model.rs`):** reads real ASS files through `hikari_ass::load_ass` into `hikari_subtitle::Document` with zero copying of `Line` text (indexed by `RowPlace { id, section, record }` and `HashMap<LineId, usize>`). Separate `active_id`, `anchor_id`, and dense `Vec<bool>` selection (`100 KB` for 100k rows) supporting click, `Shift+click` range, `Ctrl+click` toggle, `Ctrl+Shift+click` additive range, drag-select, `Ctrl+A`, `Up`/`Down`/`PageUp`/`PageDown`/`Home`/`End` (+ `Shift` extensions), `Left`/`Right` column navigation, wheel scroll, and header divider drag-resize with double-click reset.
- **Reproducible runner (`spikes/grid/bench.sh` and generated `inner.sh`):** generates synthetic `.ass` fixtures under `out/tmp/grid-bench/` (never committed, never owner's files) and runs 1+20 fresh warm opens, 5×250 scroll + 5×250 select/nav, and 5+30 open/scroll/close PSS cycles at both 100k and 50k lines.

## 3. Environment, fixtures and conditions

- **Host:** `sapphire` (Linux `7.3.6-16-omarchy`, 6-core / 12-thread CPU, 31 GiB RAM). Exceeds ADR 0011's 4-core / 8 GiB / iGPU reference class; per ADR 0011, these are uncalibrated observations on `sapphire` rather than a formal reference-class pass.
- **GPU adapter reported by `window.gpu_specs()`:** `NVIDIA GeForce GTX 1070 Ti`, driver `NVIDIA`, info `580.196.11`, `is_software_emulated = false`.
- **Primary measurement run (quiet Wayland window):**
  - Run `2026-12-10T21:05Z–21:07Z` on the real Wayland display (Hyprland, `DISPLAY` unset, packs paused, exit 0; raw log `/home/altq/Work/hikari-wt/wave10/coord/window-1211/grid.log`).
  - Command: `inner.sh hikari-spike-grid out/tmp/grid-bench 20 5 250 5 30` using the `--release --frozen` binary from `spike/grid` (`297ceb1f8`, Rust `1.100.1`).
  - Hyprland tiled the window at native `scale = 1.00`, painting **47 visible rows** per frame (a slightly heavier row count than the 34 rows in a 768 px logical viewport).
- **150% fractional-scale check (X11 under `vx11`):**
  - Because `GPUI_X11_SCALE_FACTOR=1.5` is X11-only (ignored on Wayland, where Hyprland's monitor scale `1.00` applied), the 150% scale CPU check comes from the capped `vx11` run (`hk-ui-grid-bench2`, `MemoryMax=4G`, under build load `load1 6.84→8.75`, verified `scale = 1.50`, 32 visible rows).
- **Generated fixtures (`spikes/grid/src/generate.rs`, modelled on `tests/support/perf/generated_scripts.cpp` `ScriptKind::Mixed` plus Japanese, Korean, Arabic RTL, Thai, Tamil, combining marks, emoji, karaoke `\k`, `\N`, long wrapping lines, and comments):**
  - 100,000 lines: `14,016,294` bytes, SHA-256 `b71b90315a23503f842f19eafb955247d708b6322a09296b09a3f42adf101cbd`.
  - 50,000 lines: `6,966,953` bytes, SHA-256 `321c2a2267ebd09ef3c563ac5f6bf056fc0619539fc2849591df985d7f584527`.

## 4. Measurements against ADR 0011

All latencies are nearest-rank percentiles computed per run without pooling. Unless noted otherwise, all numbers below are from the **quiet real-Wayland run** (`21:05–21:07Z`, packs paused).

### 4.1 Open to parsed, selectable first paint (20 fresh warm processes after 1 priming run)

| Fixture | `read` p50 / p95 | `parse` p50 / p95 | `app_init` p50 / p95 | `first_paint` p50 / p95 | **Total p50 / p95 / max** | ADR 0011 warm gate (stretch) | Idle PSS p95 / RSS p95 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 100,000 lines (14.0 MB) | 9.61 / 10.87 ms | 100.47 / 106.77 ms | 21.40 / 22.34 ms | 132.06 / 145.38 ms | **266.55 / 278.56 / 281.46 ms** | ≤ 2,000 ms (≤ 1,000 ms) | 221.22 / 257.30 MiB |
| 50,000 lines (7.0 MB, G size) | 5.03 / 5.86 ms | 53.12 / 58.74 ms | 22.29 / 27.40 ms | 127.89 / 141.94 ms | **207.94 / 230.20 / 234.39 ms** | ≤ 2,000 ms (≤ 1,000 ms) | 163.24 / 199.25 MiB |

At 100,000 lines (twice fixture G), fresh-process open-to-first-paint is **7.2× faster than the release gate** and **3.6× faster than the stretch target**.

### 4.2 Scroll and select/keyboard frame intervals (real Wayland, 5 × 250 steps = 1,250 each)

Each repetition runs 250 scroll frames (wheel scroll, PageDown, pseudo-random 100k jumps, cycling all 3 `GridTagsMode`s, and column-width drags) followed by 250 selection/keyboard ops (click, `Shift+click` 50k-row ranges, `Ctrl+click`, `Ctrl+A`, `PageDown`, `Shift+Down`, `Home`, `End`).

| Workload | Rep 1 p50 / p95 / p99 / max | Rep 2 | Rep 3 | Rep 4 | Rep 5 | ADR 0011 gate (stretch) |
| --- | --- | --- | --- | --- | --- | --- |
| 100k scroll | 16.66 / **16.92** / **17.09** / 21.02 ms | 16.67 / **16.83** / **17.04** / 18.42 ms | 16.66 / **16.82** / **16.97** / 18.60 ms | 16.66 / **16.83** / **16.91** / 18.72 ms | 16.66 / **16.73** / **16.90** / 18.65 ms | 20 / 34 ms (17 / 25 ms) |
| 100k select/nav | 14.27 / **14.52** / 14.89 / 16.80 ms | 14.20 / **14.46** / 14.52 / 16.38 ms | 14.18 / **14.47** / 14.59 / 16.35 ms | 14.19 / **14.50** / 14.60 / 16.38 ms | 14.02 / **14.50** / 14.82 / 16.56 ms | 50 ms (25 ms) |
| 50k scroll | 16.66 / **16.79** / **17.08** / 18.69 ms | 16.66 / **16.78** / **16.88** / 19.72 ms | 16.66 / **16.74** / **16.90** / 18.67 ms | 16.66 / **16.82** / **16.90** / 18.68 ms | 16.66 / **16.79** / **17.02** / 18.70 ms | 20 / 34 ms (17 / 25 ms) |
| 50k select/nav | 14.63 / **14.90** / 15.16 / 16.97 ms | 14.44 / **14.85** / 15.15 / 15.56 ms | 14.64 / **14.85** / 14.92 / 16.79 ms | 14.68 / **14.90** / 15.00 / 16.57 ms | 14.65 / **14.85** / 15.05 / 16.75 ms | 50 ms (25 ms) |

Every single repetition at both 50k and 100k lines stayed locked to 60 Hz vsync (zero dropped frames across 2,500 scroll frames; worst single frame 21.02 ms), passing both the ADR 0011 release gate and the stretch target.

An extra 1×250 pass on Wayland (`SCALE_150_CHECK_100k` section of the log, running at native monitor `scale = 1.00`) reproduced the same numbers: scroll p50 **16.66 ms** / p95 **16.80 ms** / p99 **17.52 ms** / max **18.55 ms**; select p50 **14.28 ms** / p95 **14.45 ms** / max **16.26 ms**.

### 4.3 Grid CPU frame cost (`prepaint` + `paint`)

| Workload & display | Visible rows | Frames | `prepaint` p50 / p95 / max | `paint` p50 / p95 / max | `ShapeCache` hits / misses (cap 1,024) | Peak PSS / RSS |
| --- | --- | --- | --- | --- | --- | --- |
| 100,000 lines, Wayland `scale = 1.00` | 47 | 2,510 | **0.425 / 4.719 / 5.939 ms** | **0.413 / 0.487 / 1.569 ms** | 605,151 / 462,384 | 232.47 / 269.14 MiB |
| 50,000 lines, Wayland `scale = 1.00` | 47 | 2,510 | **0.424 / 4.486 / 7.441 ms** | **0.411 / 0.468 / 1.519 ms** | 607,221 / 460,314 | 174.12 / 210.78 MiB |
| 100,000 lines, X11 `vx11` `scale = 1.50` *(under build load)* | 32 | 502 | **0.569 / 5.196 / 7.981 ms** | **0.393 / 0.640 / 1.355 ms** | 83,556 / 64,476 | 267.01 / 309.71 MiB |

Doubling the document from 50,000 to 100,000 lines adds **0.001 ms** to median `prepaint` and **0.002 ms** to median `paint` — strictly O(viewport). Earlier `vx11` runs (`hk-ui-grid-bench2`) showed 48 ms (100%) and 64 ms (150%) wall-clock intervals despite identical ~1 ms Grid CPU because `Xvfb` has no DRI3 and forces an NVIDIA Vulkan framebuffer readback per present; running on the real Wayland display eliminated that overhead completely.

### 4.4 Memory growth over 30 open/scroll/close cycles (100,000 lines, 5 priming + 30 measured)

| Metric | Measured (real Wayland, 100k lines) | ADR 0011 release gate (stretch) |
| --- | --- | --- |
| Baseline idle PSS after 5 priming cycles (cycle 6) | 228.33 MiB (RSS 265.05 MiB) | — |
| Final idle PSS after 30 measured cycles (cycle 35) | 212.50 MiB (RSS 249.24 MiB) | — |
| Net idle growth (cycle 35 − cycle 6) | **−15.83 MiB** | ≤ +32 MiB (≤ +16 MiB) |
| Last-10-cycle OLS slope | **−0.0001 MiB/cycle** | ≤ 0.50 MiB/cycle (≤ 0.25 MiB/cycle) |
| Peak across all 35 cycles | 239.11 MiB PSS / 275.85 MiB RSS | ≤ 1,536 MiB (G+V+A combined) |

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
3. **Avoid per-cell `ContentMask` when text fits:** skipping `window.with_content_mask` for cells whose `ShapedLine::width <= room` keeps GPUI's sprite batching intact and kept `paint` at **0.41 ms median / 0.49 ms p95** for 47 × 9 cells.
4. **Never include `selected` in the `ShapedLine` cache key:** selection changes row background only, not glyph shaping. Removing `selected` from `ShapeKey` eliminated full-viewport shaping flushes on `Shift+click` and `Ctrl+A`.
5. **X11 DPI override for automated testing:** GPUI X11 honors `GPUI_X11_SCALE_FACTOR=<f32>` directly (`gpui_platform_linux/src/linux/x11/client.rs:2631`), making 150% scale checks deterministic under X11; Wayland uses the compositor's own monitor scale.

## 7. What Phase 1 should build

1. **Adopt the direct GPUI `Element` architecture (Q1148):** `SubtitleGridElement` + `SubtitleGridView` over `hikari_subtitle::Document` with a hard-bounded `ShapedLine` cache (1,024–2,048 entries) and conditional per-cell `ContentMask`.
2. **Add a prefix-sum chunk offset table in `hikari-subtitle`:** `Chunked::get` currently walks `self.chunks` linearly (~391 chunks at 100k lines). It stayed negligible for 47 visible rows (0.425 ms median `prepaint`), but an O(log C) index keeps random-access filters, sorts, and range operations fast too.
3. **Add `ElideRight` truncation on cache miss** for overflowing cells (`ShapedLine::closest_index_for_x`) and include `Line.change_version` in `ShapeKey` so in-place edits invalidate only the edited row.
4. **Keep `GridModel` decoupled from GPUI** (as in `spikes/grid/src/model.rs`) so filtering, sorting, grouping, folding, hidden-block markers, comparison/review/spell underlines, and `A11ySubtreeBuilder` (spike #1881) share one pure-Rust projection keyed by stable `LineId`.
5. **Windows verification:** run `spikes/grid` on Windows D3D11 in a later VM window to verify DirectWrite shaping and D3D11 present latency against ADR 0011.

## 8. Not checked

- **Windows D3D11 build and run:** not run in this spike.
- **150% fractional scale on Wayland:** `GPUI_X11_SCALE_FACTOR=1.5` is X11-only, so the Wayland monitor stayed at `scale = 1.00`; 150% layout and CPU cost were verified under X11 (`vx11`).
- **`cargo test --frozen` (`#[gpui::test]`):** unit tests and two `#[gpui::test]` suites (100k interaction and 1536×768 viewport) are committed in `spikes/grid/src/lib.rs`, but were not compiled in the small-build lane because enabling `gpui`'s `test-support` dev feature triggers a second full GPUI compile.
- **Screen readers (`A11ySubtreeBuilder` with Orca/NVDA):** covered by separate Phase 0 spike #1881.
- **Real user `.ass` corpora, filtering/sorting/grouping/folding, and inline editing:** Phase 1 work on top of this element.
