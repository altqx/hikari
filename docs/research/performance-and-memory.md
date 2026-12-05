# Performance and memory: research for beta.7 (#1671)

Checked on 2026-12-05. The code references point at the read-only checkout `hikari-wt/beta7-perf-src` (origin/main `c0a3032e0`).

How to read this file:
- Every outside claim cites a primary source: official docs, source code, or a maintainer's README or changelog.
- Lines marked *inference* are my own reasoning.
- **UNVERIFIED** marks what I could not confirm.
- One item is a secondary source and is labelled as such.
- This file extends `hikari-wt/wave10/research/rust-migration-research.md` (2026-11-18) and doesn't repeat it. Where its facts still hold, I re-checked them and cite it.

## Summary

- **Qt 6.12 already gives the big Quick levers. The app uses some of them unevenly.**
  - Scene graph nodes beat QQuickPaintedItem: "Using scene graph API directly is always significantly faster" ([scene graph](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph.html)). The main subtitle grid `LineGrid` is a QQuickPaintedItem (`src/ui/line_grid.h:39`).
  - TableView recycles delegates by default ([TableView](https://doc.qt.io/qt-6/qml-qtquick-tableview.html)).
  - AOT statistics come from the `all_aotstats` target ([qmlsc](https://doc.qt.io/qt-6/qtqml-qml-script-compiler.html)).
- **The libass fork already has a single-upload atlas API (`ass_frame_pack_atlas`), and the app doesn't call it.** The app also re-parses the whole script with `ass_read_memory` on every prepare that changes the hash (`src/backends/libass_renderer.cpp:229`).
  - Upstream's `ass_render_frame` scans every event per frame (`ass_render.c` loop over `track->n_events`). The fork adds block skipping (fork commit `30131480e`).
  - Default cache caps are 10 000 glyphs/outlines plus 128 MiB of bitmaps plus 64 MiB of composites, per renderer ([ass_render.h](https://github.com/libass/libass/blob/master/libass/ass_render.h)).
- **ffms2 has no hardware decode and no frame cache beyond the last frame.** The app opens every video source with `Threads = 1` (`src/helpers/media/media_helper.cpp:217`, `frame_batch.cpp:41`). FFmpeg's frame threading adds one frame of delay per thread ([avcodec.h](https://github.com/FFmpeg/FFmpeg/blob/release/7.1/libavcodec/avcodec.h)). So raising the thread count trades seek latency for throughput. Measure it before deciding.
- **For CI regression tracking, count instructions, not time.**
  - Cachegrind counts "are highly reproducible", while execution time "might vary by several percent" ([Cachegrind](https://valgrind.org/docs/manual/cg-manual.html)).
  - QtTest's `-callgrind` backend gives "exact results" ([QTest](https://doc.qt.io/qt-6/qtest-overview.html)).
  - Wall time needs a dedicated, tuned machine ([Google Benchmark](https://github.com/google/benchmark/blob/main/docs/reducing_variance.md)). `tests/perf/reference-hosts.json` is empty today.
- **Rust: the seam is cheap. The crate ecosystem has gaps exactly where this app is special.**
  - cxx claims "zero or negligible overhead" ([cxx.rs](https://cxx.rs/)).
  - cxx-qt CI still stops at Qt 6.10.1 ([workflow](https://github.com/KDAB/cxx-qt/blob/main/.github/workflows/github-cxx-qt-tests.yml)).
  - The only ASS crates are young and small (`ass-core` 0.1.2, MIT, 260 recent downloads; [crates.io](https://crates.io/crates/ass-core)).
  - rustybuzz is archived in favour of HarfRust ([rustybuzz](https://github.com/harfbuzz/rustybuzz)).
  - Every candidate crate I list has a GPL-3-compatible licence.

---

## 1. Qt 6.12 Quick and QML performance

All Qt pages below are the **Qt 6.12.1** docs.

### 1.1 Official guidance ([Performance considerations](https://doc.qt.io/qt-6/qtquick-performance.html))

- **Frame budget.** "60 FPS means that there is approximately 16 milliseconds between each frame". "Never spend more than a couple of milliseconds per frame within blocking functions." Don't call `processEvents()`.
- **Bindings.**
  - "Binding expressions should be kept as simple as possible."
  - In loops, accumulate into a local variable and assign once.
  - "Avoid running JavaScript during animation."
  - "Property resolution takes time": cache lookups in locals.
- **Types.** Large value and sequence types are copied on change. Building a `url` from a string "can involve constructing a QUrl instance, which is costly."
- **Models.**
  - `ListModel` is "not suitable for larger amounts of data."
  - C++ models should "be as asynchronous as possible."
  - Leave dynamic roles off.
- **Delegates.** "View delegates should be kept as simple as possible." "Never enable clipping on a delegate." "Avoid using ShaderEffect elements within delegates."
- **Clipping** "is a visual effect, NOT an optimization".
- **Opacity.** Opaque content is much faster to draw than translucent. "An image with one translucent pixel is treated as fully translucent."
- **Overdraw.** Set `visible: false` on fully covered items. "Use Item as root element rather than Rectangle".
- **Images.** Set `sourceSize`, but changing it reloads the image. `asynchronous` loads on a low-priority worker thread.
- **Layout.** Anchors are cheaper than bindings for positioning.
- **Startup.** "There is no better way to reduce startup time than to avoid doing work you don't need to do." Use Loader `active`/`asynchronous`, though Loader "introduces too much overhead for loading simple things."
- **Lifetime.** `destroy()` dynamic objects yourself. `gc()` blocks the GUI thread for "a few hundred to more than a thousand milliseconds". "Since Qt 6.8, the garbage collector is incremental."

### 1.2 qmlcachegen and qmlsc: what compiles ahead of time

- **qmlcachegen** builds a compilation unit: document structure, byte code, and "native code for functions and bindings that compiler fully understands" ([qmlsc page](https://doc.qt.io/qt-6/qtqml-qml-script-compiler.html)).
  - What converts well: "value lookups on QObjects, arithmetics, simple if/else or loop constructs."
  - Functions with constructs it can't represent run as byte code. The JIT kicks in after 3 calls by default (`QV4_JIT_CALL_THRESHOLD`, [fine-tuning](https://doc.qt.io/qt-6/qtqml-javascript-finetuning.html)).
- **qmlsc** adds `--static` (assumes no shadowed properties) and `--direct-calls` (calls C++ getters directly; needs `Qt::QmlPrivate`, and a rebuild for each Qt version).
  - The page says qmlsc is "part of the commercial-only add-on Qt Quick Compiler Extensions."
  - *Inference:* a GPL-3 build on open-source Qt gets qmlcachegen only. Check which Qt licence the provisioned Qt in `HIKARI_QT_PREFIX` carries before planning on qmlsc. **UNVERIFIED** for this repo.
- **Seeing what failed to compile.**
  - AOT statistics record, per function, "whether it was successful and if not which error has caused it to fail." Build the `all_aotstats` target.
  - They are on by default. `QT_QML_GENERATE_AOTSTATS=OFF` turns them off. They cover only modules made by `qt_add_qml_module` ([qmlsc page](https://doc.qt.io/qt-6/qtqml-qml-script-compiler.html)).
  - *Fit here:* `hikari_ui` is one `qt_add_qml_module` (`src/ui/CMakeLists.txt:19`). The stats target should already exist.
- **Runtime checks.**
  - `QV4_FORCE_INTERPRETER` runs everything through the interpreter.
  - `QV4_FAIL_ON_INVALID_AOT` turns failed AOT validation into a crash instead of a silent fallback.
  - `QV4_PROFILE_WRITE_PERF_MAP` writes `/tmp/perf-<pid>.map` so `perf` can name JIT frames ([fine-tuning](https://doc.qt.io/qt-6/qtqml-javascript-finetuning.html)).
- **Memory side.** "By compiling your QML code to C++ using the Qt Quick Compiler you can avoid much of the JavaScript heap usage" ([JS memory](https://doc.qt.io/qt-6/qtqml-javascript-memory.html)).

### 1.3 Scene graph render loops ([scene graph](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph.html))

- **Variants.** `basic` is single-threaded. `threaded` renders on a dedicated thread.
- **`basic` is the default on:**
  - Windows with OpenGL, when not using the system `opengl32.dll`;
  - macOS with OpenGL. Threaded is unsupported with Xcode 10+ SDKs because views are layer-backed; Metal has no such limit;
  - WebAssembly;
  - Linux with some drivers ("mostly a precautionary measure").
- **`threaded` is the default on:**
  - Windows with D3D11, or with OpenGL through `opengl32.dll`;
  - Linux, except Mesa llvmpipe;
  - macOS with Metal;
  - Vulkan anywhere.
- "All this may change in future releases." Write code as if threaded.
- **Overrides and logs.**
  - `QSG_RENDER_LOOP=basic|threaded` forces a loop.
  - `QSG_INFO=1` enables `qt.scenegraph.general`, which prints the loop and backend chosen.
  - Timing categories: `qt.scenegraph.time.texture`, `.renderer`, `.renderloop`, `.glyph`, `.compilation`.
  - `QSG_RENDER_TIMING=1` prints timing data ([renderer](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph-renderer.html)).
- *Fit here:* our CI xvfb tests run on llvmpipe (memory: vx11 renders llvmpipe). So CI exercises the **basic** loop, while users on real GPUs get **threaded**. Timings and threading bugs in CI are therefore not representative (*inference*).

### 1.4 QQuickPaintedItem compared with QSGNode

- **QQuickPaintedItem** ([docs](https://doc.qt.io/qt-6/qquickpainteditem.html)):
  - "QPainter first renders into the image then the content is uploaded to the texture." The upload "can potentially be slow if the item is large."
  - Since 6.9, `renderTarget: FramebufferObject` paints with hardware acceleration, but only on OpenGL, at lower anti-aliasing quality. Resizing an FBO "is a costly operation."
  - Every `update()` repaints and re-uploads the whole texture, which is `textureSize` × DPR² × 4 bytes (*inference from the image-then-upload design*).
- **Scene graph nodes** ([scene graph](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph.html)):
  - "Using scene graph API directly is always significantly faster."
  - Nodes have no `paint()`. You build `QSGGeometryNode`s in `updatePaintNode()`, and the renderer batches them.
- **Batching rules** ([renderer](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph-renderer.html)):
  - Aim for "fewer than 10" batches, "at least 3-4" opaque.
  - "Clipping breaks batching."
  - Textures can share an atlas only below the size limit (`QSG_ATLAS_SIZE_LIMIT`).
  - `QSG_VISUALIZE=batches|clip|changes|overdraw` shows the problems on screen.
- **QQuickRhiItem** (since 6.7) renders with QRhi into an offscreen texture on the render thread ([docs](https://doc.qt.io/qt-6/qquickrhiitem.html)). It is the portable replacement for QQuickFramebufferObject.
  - QRhi classes carry "no source or binary compatibility guarantees", so every Qt minor bump can cost work.
- *Fit here:*
  - `LineGrid` (`src/ui/line_grid.h:39`) and `TintedSvg` (`src/ui/icon_theme.h:117`) are QQuickPaintedItems.
  - `VideoPresenter` and `AudioDisplayItem` already use `updatePaintNode`.
  - A YCbCr material exists (`src/ui/ycbcr_node.cpp`).

### 1.5 Texture upload paths for video frames

- **What the app does now** (code proves): `VideoPresenter` wraps the frame's BGRA buffer in a `QImage` (`Format_RGB32`, no copy; `src/ui/video_presenter.cpp:427`). It then either:
  - updates its own `UpdatableTexture` in place; or
  - calls `QQuickWindow::createTextureFromImage` (`:449`).
  The stats count `cpuConvertedFrames` whenever the CPU had to convert to BGRA. The YCbCr node is the other path.
- **QVideoFrame / QVideoSink** ([QVideoFrame](https://doc.qt.io/qt-6/qvideoframe.html), [QAbstractVideoBuffer](https://doc.qt.io/qt-6/qabstractvideobuffer.html)):
  - Data may live "in video memory or otherwise inaccessible memory." `map()` "may involve copying the contents around."
  - `handleType()` is either `NoHandle` (CPU) or `RhiTextureHandle`.
  - Since 6.8 you can build a frame from your own `QAbstractVideoBuffer`. For CPU buffers "the data is considered as already mapped", so the frame wraps your planes without copying.
- **Hardware decoders.** Qt Multimedia's FFmpeg backend picks hardware devices automatically. `QT_FFMPEG_DECODING_HW_DEVICE_TYPES` overrides the choice. "GPU-based conversion for decoded and rendered video frames can significantly reduce CPU usage" ([advanced FFmpeg](https://doc.qt.io/qt-6/advanced-ffmpeg-configuration.html)). Caveats:
  - On VAAPI, texture conversion is off unless `QT_XCB_GL_INTEGRATION=xcb_egl`.
  - drm, opencl, qsv, vdpau and vulkan are untested by Qt.
  - The settings are private API.
  - That path belongs to `QMediaPlayer`. It doesn't help frames that come from ffms2.
- **Bytes per frame** (*inference*, formula only): BGRA is `4 × w × h`; NV12 or 8-bit 4:2:0 planar is `1.5 × w × h`. Uploading planes and converting in the YCbCr shader cuts upload bytes and the CPU conversion by about 2.7×.
- **Zero copy.** ffms2 cannot decode in hardware (see §5), so zero copy is out of reach on the ffms2 path. The realistic win is "YUV planes straight to texture" (*inference*).

### 1.6 Layer and effect costs

- `ShaderEffectSource`, and so `layer.enabled`, renders to an offscreen target first: "This extra overhead can be quite expensive" ([performance](https://doc.qt.io/qt-6/qtquick-performance.html)).
- A fragment shader "needs to run for every pixel in the rendered shape."
- Mipmapped images don't go in the atlas and don't batch ([renderer](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph-renderer.html)).
- *Fit here:* a grep of `src/ui/*.qml` for `layer.enabled|MultiEffect|ShaderEffect` found no matches. Layers are not a lever today.

### 1.7 QAbstractItemModel and TableView

- **TableView** ([docs](https://doc.qt.io/qt-6/qml-qtquick-tableview.html)):
  - "TableView recycles delegate items by default." Flicked-out items go to a reuse pool. Setting `reuseItems: false` destroys the pool.
  - Only model-provided properties update on reuse: "Avoid storing any state inside a delegate. If you do, reset it manually on receiving the TableView::reused signal." Pause timers and animations in `pooled`.
  - Pooled items "might still be alive and respond to connected signals and bindings". That is a hidden cost when delegates bind to global state (*inference*).
  - `columnWidthProvider` is "usually called two times when a column is about to load". Setting every width up front with `setColumnWidth()` "can be suboptimal". If the size is known, set `contentWidth`/`contentHeight`.
  - Model changes are "batched so that they are handled only once per frame."
- **ListView** incubates off-screen delegates asynchronously ([QQmlIncubator](https://doc.qt.io/qt-6/qqmlincubator.html)). Without an incubation controller, creation is synchronous. Synchronous mode "is almost always incorrect".
- **Model signals** ([QAbstractItemModel](https://doc.qt.io/qt-6/qabstractitemmodel.html)):
  - After `beginResetModel`, "any previous data reported from the model is now invalid and has to be queried for again". Selection and current item are lost. Use `beginInsertRows`/`dataChanged` for local edits.
  - Pass `roles` to `dataChanged`: "An empty vector in the roles argument means that all roles should be considered modified."
  - Override `multiData()` (since 6.0) to fill several roles in one call.
  - Use `canFetchMore`/`fetchMore` for incremental loading.

### 1.8 QML profiler and scene graph stats

- **QML Profiler** ([Qt Creator](https://doc.qt.io/qtcreator/creator-qml-performance-monitor.html)):
  - It records Compiling, Creating, Binding, Handling Signal, JavaScript, Pixmap Cache, Scene Graph stages (Polish, Sync, Render, texture Upload…), Animations, Input, and JS Memory Usage.
  - It "does not profile C++ code".
  - It needs `QT_QML_DEBUG` at compile time and `-qmljsdebugger=port:…` at run time ([QML debugging](https://doc.qt.io/qt-6/qtquick-debugging.html)). The docs warn the debug service "may compromise the integrity of your application", so never ship it.
- **Environment variables:**
  - `QSG_RENDERER_DEBUG=render` prints batching stats.
  - `QSG_VISUALIZE=…` and `QSG_RENDER_TIMING=1` ([renderer](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph-renderer.html)).
  - The `qt.scenegraph.time.*` categories ([scene graph](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph.html)).
  - `qt.qml.gc.statistics` and `qt.qml.gc.allocatorStats` at Debug level ([JS memory](https://doc.qt.io/qt-6/qtqml-javascript-memory.html)).
  - `QML_IMPORT_TRACE=1` traces import resolution ([QML debugging](https://doc.qt.io/qt-6/qtquick-debugging.html)).

---

## 2. Profiling and measurement tools

| Tool | OS | What it measures | Overhead | CI fit |
|---|---|---|---|---|
| **perf** + **hotspot** | Linux | Sampled CPU stacks (`perf record --call-graph dwarf`), off-CPU wait time ([hotspot](https://github.com/KDAB/hotspot)) | Low | Good for one-off triage. Needs PMU access and `perf_event_paranoid` (**UNVERIFIED** on GitHub runners) |
| **heaptrack** | Linux collector; GUI also on macOS | Every allocation with stack: peak, leaks, "temporary allocations"; attaches with `--pid` ([heaptrack](https://github.com/KDE/heaptrack)) | "significantly" lower than massif (same README) | Good: `heaptrack_print` is CLI. Counts are deterministic for a fixed input (*inference*) |
| **Valgrind massif** | Linux, macOS | Heap only by default. `mmap`/`brk` are **not** counted, so it "may be significantly smaller than … top". Use `--pages-as-heap=yes` for all pages ([massif](https://valgrind.org/docs/manual/ms-manual.html)) | "execute (slowly)" | Poor (slow) |
| **Cachegrind / Callgrind** | Linux, macOS | Exact instruction counts. Cache simulation off by default. `cg_annotate --diff` ([Cachegrind](https://valgrind.org/docs/manual/cg-manual.html)) | "runs slowly" | **Best for CI regressions**: counts "are highly reproducible" |
| **Tracy** | All | Instrumented zones, frames, locks, GPU, allocations, context switches. BSD-3 ([Tracy](https://github.com/wolfpld/tracy)). Rust client `tracy-client` 0.19.1 | Low when instrumented | Good for frame timelines. Needs code markers |
| **VTune** | Windows, Linux hosts | Hotspots, threading, memory access ([Intel](https://www.intel.com/content/www/us/en/developer/tools/oneapi/vtune-profiler.html)) | Low | Price and AMD support not stated there (**UNVERIFIED**) |
| **WPR / WPA (ETW)** | Windows | System-wide ETW traces, built-in or XML profiles, command-line `wpr` ([WPT](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/)) | Low | Scriptable. Part of the Windows ADK |
| **Instruments / xctrace** | macOS | Allocations, Leaks, VM Tracker, Time Profiler | — | Apple's page wouldn't render for me. Details **UNVERIFIED** from a primary source |

**How stable are the numbers on shared runners?**

- Google Benchmark lists the noise sources: frequency scaling, turbo, SMT, scheduling, other CPUs' caches, NUMA. It says this is "one reason some companies maintain machines dedicated to performance testing" ([reducing variance](https://github.com/google/benchmark/blob/main/docs/reducing_variance.md)).
- Its `compare.py` uses a Mann–Whitney U test and wants "no less than 9" repetitions ([tools](https://github.com/google/benchmark/blob/main/docs/tools.md)).
- Cachegrind is the opposite trade: time "might vary by several percent", while instruction counts are "highly reproducible". But "execution time is a better metric … because it's what users perceive" ([Cachegrind](https://valgrind.org/docs/manual/cg-manual.html)).
- *Inference:* gate CI on instruction counts and heaptrack peaks. Run wall-time on a fixed reference host.

**Benchmark harnesses:**

- **QtTest `QBENCHMARK`** ([QTest overview](https://doc.qt.io/qt-6/qtest-overview.html)):
  - Backends: walltime (default; "requires many repetitions"), `-tickcounter`, `-callgrind` ("exact results, but does not take I/O waits into account"), `-perf` (Linux, default counter `cpu-cycles`), `-eventcounter`.
  - Output with `-o file,csv|xml|junitxml`.
  - One result per test function or data row.
- **Google Benchmark** ([user guide](https://github.com/google/benchmark/blob/main/docs/user_guide.md)):
  - Has `--benchmark_repetitions`, JSON output, random interleaving and the U-test.
  - `MaybeReenterWithoutASLR` turns ASLR off ([reducing variance](https://github.com/google/benchmark/blob/main/docs/reducing_variance.md)).
- *Fit here:* `tests/perf` runs its own harness (`hikari_perf_harness`) with a `reference-hosts.json` that is `[]`. No QBENCHMARK or Google Benchmark is in use.

---

## 3. Allocators

### mimalloc

- **Versions:** v3.7.2 (2026-11-30) is recommended. v2.5.5 is "stable, legacy". v1.15.5 is legacy. MIT licence ([README](https://github.com/microsoft/mimalloc)).
- **Linux:** `LD_PRELOAD`, or static linking with `mimalloc.o` first on the link line ([overrides](https://microsoft.github.io/mimalloc/overrides.html)).
- **macOS:** `DYLD_INSERT_LIBRARIES`, with "security restrictions".
- **Windows dynamic override** (the recommended way) has four requirements:
  - the `/MD` CRT, which we use;
  - linking `mimalloc.dll.lib` and forcing the load (`mi_version()` or `/include:mi_version`);
  - `mimalloc-redirect.dll` next to `mimalloc.dll`;
  - `mimalloc.dll` early in the import table, checked or patched with `minject`.
  It redirects CRT malloc "including calls from other DLLs". Non-x64 may need its own redirect DLL, which matters for the planned Windows arm64 package (memory: rc.1 platforms #1655).
- **Windows static override** needs `/MT`. That conflicts with our `/MD` triplets. CRT functions such as `_getcwd(NULL)` still use the CRT heap.
- **C++ new/delete:** include `mimalloc-new-delete.h` in one source file.
- **Tuning knobs:**
  - `MIMALLOC_PURGE_DELAY` (default 1000 ms in v3; 0 = purge now, trading speed for memory).
  - `MIMALLOC_SHOW_STATS=1`.
  - `MIMALLOC_ARENA_EAGER_COMMIT` "only increases the commit but not the actual peak resident set".
- **Published results:** last updated 2021-01-30, on AMD 5950x and Xeon c5.18xlarge, against tcmalloc, jemalloc, tbb, rpmalloc, Hoard, Mesh and glibc. Claims: "outperforms other leading allocators … and has a similar memory footprint". The README adds: "many of these allocators have improved over time as well. YMMV."
- **Rust side:** the `mimalloc` crate 0.1.52 (MIT, [crates.io](https://crates.io/crates/mimalloc)). A Rust staticlib uses the system allocator unless it sets a `#[global_allocator]` (*inference*).

### jemalloc

- **Status:** the repo was archived in June 2025. Meta unarchived it and announced a renewed commitment on 2026-03-02 ([Engineering at Meta](https://engineering.fb.com/2026/03/02/data-infrastructure/investing-in-infrastructure-metas-renewed-commitment-to-jemalloc/)).
- **Releases:** 5.3.1 (2026-04-13) and 5.4.0 (2026-09-17). Last push 2026-12-04 ([GitHub API](https://api.github.com/repos/jemalloc/jemalloc/releases)). BSD-style licence ([COPYING](https://github.com/jemalloc/jemalloc/blob/dev/COPYING)).
- **Platforms:**
  - The symbol prefix is empty by default, so it replaces `malloc` on Linux.
  - On macOS the prefix is `je_`, and it "overlays the default malloc zone" ([INSTALL](https://github.com/jemalloc/jemalloc/blob/dev/INSTALL.md)).
  - Windows builds through MSVC solutions in `msvc\`. INSTALL documents no automatic CRT redirect like mimalloc's (*inference from INSTALL*).
- **Tuning:**
  - "Low resource consumption application: `narenas:1,tcache_max:1024` … `dirty_decay_ms:1000,muzzy_decay_ms:0`" ([TUNING](https://github.com/jemalloc/jemalloc/blob/dev/TUNING.md)).
  - For a memory-first app: `background_thread:true,tcache_max:4096` with shorter decay.
- **One community reaction** (secondary: a FreeBSD mailing-list post) doubts Meta's interest in non-Linux platforms ([list](https://lists.freebsd.org/archives/freebsd-current/2026-March/009967.html)).

### glibc malloc tuning

- **Arena count.** The default limit is `8 × cores` on 64-bit (`NARENAS_FROM_NCORES`, [malloc.c](https://github.com/bminor/glibc/blob/master/malloc/malloc.c)). "The more arenas you have, the lower the per-thread contention, but the higher the memory usage" ([mallopt(3)](https://man7.org/linux/man-pages/man3/mallopt.3.html)).
  - Set it with `MALLOC_ARENA_MAX`, or `GLIBC_TUNABLES=glibc.malloc.arena_max=N`, which supersedes the variable ([tunables](https://sourceware.org/glibc/manual/latest/html_node/Memory-Allocation-Tunables.html)).
- **Trim.**
  - `M_TRIM_THRESHOLD` and `M_MMAP_THRESHOLD` default to 128 KiB and adjust dynamically. The mmap threshold rises when a large block is freed, up to `4 MiB × sizeof(long)` = 32 MiB.
  - Setting any of `M_TRIM_THRESHOLD`, `M_TOP_PAD`, `M_MMAP_THRESHOLD` or `M_MMAP_MAX` turns the dynamic adjustment off ([mallopt(3)](https://man7.org/linux/man-pages/man3/mallopt.3.html)).
  - `malloc_trim(0)` "frees memory in all arenas and in all chunks with whole free pages" (since 2.8). Only the main heap honours `pad` ([malloc_trim(3)](https://man7.org/linux/man-pages/man3/malloc_trim.3.html)).
- *Fit here:*
  - The repo already sets `MALLOC_ARENA_MAX=2` for xvfb tests, because glibc arenas kept llvmpipe's freed render-thread memory (`cmake/HikariTesting.cmake:96`, #1055).
  - The shipped app sets nothing (grep of `src` and `packaging` finds no `mallopt`, `malloc_trim` or `MALLOC_ARENA`).
  - Users on Linux get the default arena count with a threaded render loop plus worker threads.

---

## 4. libass

**Version here:** the `altqx/libass` fork at `4f5ea436` (`ports/libass/vcpkg.json`: `0.17.5-altqx-4f5ea436`). It is 67 commits ahead of upstream master and 18 behind ([compare](https://github.com/altqx/libass/compare/4f5ea43630bb89c9caacaf4742a8af4f3e26edf7...libass:libass:master)).

### Caches and knobs (upstream master)

- **Three caches**, cut after each frame by `check_cache_limits` (`ass_cache_cut` on the composite, bitmap and outline caches; [ass_render.c](https://github.com/libass/libass/blob/master/libass/ass_render.c)).
- **Defaults** ([ass_render.h](https://github.com/libass/libass/blob/master/libass/ass_render.h)):
  - `GLYPH_CACHE_MAX 10000` (outline entries);
  - `BITMAP_CACHE_MAX_SIZE 128 MiB`;
  - `COMPOSITE_CACHE_MAX_SIZE = 128 MiB / 2 = 64 MiB`.
- **`ass_set_cache_limits(renderer, glyph_max, bitmap_max_mb)`** ([ass_render_api.c](https://github.com/libass/libass/blob/master/libass/ass_render_api.c)):
  - 0 keeps the defaults.
  - A non-zero `bitmap_max` is split: composite = total / 3, bitmap = the rest.
  - The bitmap size counts key + struct + pixel bytes plus outlines (`ass_bitmap_construct`).
- **Upper bound per renderer** (*inference*): about 192 MiB of bitmap and composite at defaults, plus outlines. The app makes one renderer per font set in `Engine` (`libass_renderer.cpp:220`) and others in `libass_font_service.cpp:379,644`.
- 0.17.2 changelog: "Improve accuracy of cache limits", and "updating selective overrides now forces a cache clear" ([Changelog](https://github.com/libass/libass/blob/master/Changelog)).

### Incremental updates compared with re-reading the script

- **`ass_read_memory`** parses the whole buffer into a new `ASS_Track` ([ass.h](https://github.com/libass/libass/blob/master/libass/ass.h)).
- **`ass_process_data`** parses "full lines of subtitle stream data" into an existing track.
- **`ass_alloc_event` / `ass_free_event`** edit events in place. Freeing without fixing `n_events` before the next API call is undefined behaviour.
- **`ass_process_chunk`** is for Matroska packets. Using it means "you agree not to modify events manually".
- `ass_flush_events` and `ass_prune_events(track, deadline)` (0.17.4) drop events.
- **What upstream render does:** `ass_render_frame` loops over all `track->n_events` and checks `Start <= now < Start + Duration` (`ass_render.c`, render-frame loop). So per-frame cost grows with script length.
  - The fork adds "render: skip blocks of inactive events" (`30131480e`), with an `EVENT_BLOCK_SIZE` index rebuilt when `n_events` changes.
  - It also adds "parse: cache compiled override tags by block content" (`614f3a707`) ([fork compare](https://github.com/libass/libass/compare/master...altqx:libass:4f5ea43630bb89c9caacaf4742a8af4f3e26edf7)).
- **What the app does** (code proves): `LibassRenderer::prepare` hashes the full script. If the hash and size match a kept track, it reuses it. Otherwise it calls `ass_read_memory` on the whole script (`libass_renderer.cpp:194–233`).
  - *Inference:* every edit costs one full parse of `script.size()` bytes, plus a fresh event-block index.
  - An incremental path (`ass_alloc_event`/`ass_free_event` and edits to event fields) would make a single-line edit O(1) parse work. The catch: a rebuilt track loses the fork's compiled-tag cache entries only for changed events. **UNVERIFIED**: whether the fork's tag cache is per track or per library.
- **`detect_change`** from `ass_render_frame` reports 0 (same), 1 (positions only) or 2 (content). Use it to skip uploads.

### The fork's GPU path (not used by the app)

- `ass_frame_pack_atlas()` packs all bitmaps of a frame into R8 pages "so a GPU consumer can draw a whole frame with one texture upload and one instanced draw call instead of one upload per image" (fork `ass.h`, commit `5b481b30e`).
  - Instances are 32-byte records with `dst`, `atlas`, `page` and `color`.
- The fork also reuses image nodes across frames (`31c09292b`), reuses the blur scratch buffer (`7b3487a15`) and memoizes the blur method (`abf4a3ad5`).
- `rg ass_frame_pack_atlas src` finds nothing. Today the overlay reaches the presenter as one QImage, which is uploaded as a texture (`video_presenter.cpp:59` `setOverlay(const QImage&…)`). How that image is composed from `ASS_Image`s belongs to the VIDEO audit.

### Upstream changes 0.17.0 → 0.17.5 ([Changelog](https://github.com/libass/libass/blob/master/Changelog); dates from [releases](https://api.github.com/repos/libass/libass/releases))

| Release | Date | Changes |
|---|---|---|
| 0.17.2 | 2024-05-19 | aarch64 assembly "covering the same set as on x86"; SSSE3 paths; cache-limit accuracy |
| 0.17.3 | 2024-07-02 | "Speed up parsing of events with very long override blocks"; `ass_malloc`/`ass_free` |
| 0.17.4 | 2025-06-07 | `ass_prune_events` and `ass_configure_prune` |
| 0.17.5 | 2026-06-24 | Two CVEs (CVE-2026-61627 wrap_lines_measure, CVE-2026-61626 ReadOrder); MSVC `isnan` codegen fix "to bring performance closer to other compilers"; avoid SSE when the baseline has AVX |

---

## 5. ffms2 and FFmpeg

**Version here:** `altqx/ffms2` at `45d5f721`, `5.1.0-hikari`. That is 2 commits on top (layered decoding; Kainote metadata/attachment API) and 32 commits behind upstream master ([compare](https://github.com/FFMS/ffms2/compare/master...altqx:ffms2:45d5f72100d88c52acdd54bfedcc0315a44c735d)). The last upstream release is 5.0 (2024-05-28). The app pins FFmpeg 7.1.2 (`vcpkg.json`).

- **Indexing cost** ([indexing.cpp](https://github.com/FFMS/ffms2/blob/master/src/core/indexing.cpp)):
  - `FFMS_DoIndexing2` reads every packet of the file (`av_read_frame` loop).
  - Video packets go through `av_parser_parse2`, not a decode.
  - Indexed **audio** tracks are fully decoded (`IndexAudioPacket` → `avcodec_send_packet`/`receive_frame`).
  - "By default, all video tracks are indexed and all audio tracks are not" ([API doc](https://github.com/FFMS/ffms2/blob/master/doc/ffms2-api.md)).
  - *Inference:* index time ≈ the file's read time plus the full audio decode time for every audio track enabled.
- **Index caching:** `FFMS_WriteIndex`/`FFMS_ReadIndex` plus `FFMS_IndexBelongsToFile`. The app already does this (`media_helper.cpp:130–161`).
- **Seeking:**
  - `FFMS_SEEK_NORMAL` "bases seeking decisions on the keyframe positions reported by libavformat". The docs say "you will almost always want" it.
  - `LINEAR` decodes from 0. `UNSAFE` doesn't error on guessed positions. `AGGRESSIVE` is "only useful for testing" ([API doc](https://github.com/FFMS/ffms2/blob/master/doc/ffms2-api.md)).
  - The seek itself is `av_seek_frame(... PTS, AVSEEK_FLAG_BACKWARD)`, with a byte-position fallback ([videosource.cpp](https://github.com/FFMS/ffms2/blob/master/src/core/videosource.cpp)).
- **Threading:**
  - `Threads` "less than 1 will use threads equal to the number of CPU cores." It sets `CodecContext->thread_count` (`videosource.cpp:279`).
  - FFmpeg: "Use of FF_THREAD_FRAME will increase decoding delay by one frame per thread" ([avcodec.h](https://github.com/FFmpeg/FFmpeg/blob/release/7.1/libavcodec/avcodec.h)).
  - ffms2 accounts for it with `ThreadDelay = thread_count - 1`.
  - Frame retrieval "is not threadsafe; you may only have one request going at a time, per source context" ([API doc](https://github.com/FFMS/ffms2/blob/master/doc/ffms2-api.md)).
  - The app passes `1` (`media_helper.cpp:217`, `frame_batch.cpp:41`).
  - *Inference:* that is the right choice for single-frame scrubbing (no extra delay). It is the wrong one for playback and batch export of long-GOP H.264/HEVC/AV1. A per-use thread count (1 for seek/scrub, N for playback/batch) is the lever. dav1d has its own threads too (vcpkg feature `dav1d`).
- **Hardware decode:**
  - ffms2's docs recommend building FFmpeg with `--disable-hwaccels` ([API doc](https://github.com/FFMS/ffms2/blob/master/doc/ffms2-api.md)).
  - Neither upstream `videosource.cpp` nor the fork's sets `hw_device_ctx` (grep for `hw_device|hwaccel|av_hwframe` is empty).
  - So **ffms2 has no hardware decode**. FFmpeg supports it through `AVCodecContext.hw_device_ctx` and `hw_frames_ctx` ([avcodec.h](https://github.com/FFmpeg/FFmpeg/blob/release/7.1/libavcodec/avcodec.h)). Adding it would be a fork change.
- **Frame-cache memory:**
  - ffms2 keeps only the last decoded frame (`LastFrameNum`; `videosource.cpp:939,1014`). Any frame cache is ours.
  - Audio: `FFMS_AudioSource` keeps a block cache (`EXCESSIVE_CACHE_SIZE 400` and a small cache at the start for unseekable streams; [audiosource.cpp](https://github.com/FFMS/ffms2/blob/master/src/core/audiosource.cpp)).
  - *Inference:* per cached BGRA frame, the app holds `4 × w × h` bytes, about 8.3 MB at 1080p and 33 MB at 2160p. The cache cap belongs in the VIDEO audit (`performance-audit/VIDEO.md`).

---

## 6. Rust and C++ interop

### 6.1 Bridges and build ([earlier research](../wave10/research/rust-migration-research.md) §1–2, re-checked today)

| Item | Today (2026-12-05) | Source |
|---|---|---|
| **cxx** | 1.0.205 (2026-10-11), MIT OR Apache-2.0. "The resulting FFI bridge operates at zero or negligible overhead, i.e. no copying, no serialization, no memory allocation, no runtime checks needed." `std::string`/`std::vector` cross by reference only | [crates.io](https://crates.io/crates/cxx), [cxx.rs](https://cxx.rs/), [bindings](https://cxx.rs/bindings.html) |
| **cxx-qt** | 0.10.0 (2026-08-24), MIT OR Apache-2.0. CI tests Qt **6.10.1** max. The fixes for #1507 (reproducible rcc) and #1508 (qmlcachegen before qmltyperegistrar → "wrong method indices → crash") are closed on `main` but unreleased | [crates.io](https://crates.io/crates/cxx-qt), [workflow](https://github.com/KDAB/cxx-qt/blob/main/.github/workflows/github-cxx-qt-tests.yml), [#1508](https://github.com/KDAB/cxx-qt/issues/1508) |
| **Corrosion** | v0.6.1 (2026-01-17), still the latest. CMake ≥ 3.22; `corrosion_add_cxxbridge` | [releases](https://github.com/corrosion-rs/corrosion/releases) |
| **autocxx** | Google repo archived 2026-09-21 | [repo](https://github.com/google/autocxx) |

**Costs at the seam:**

- cxx itself is near zero ([cxx.rs](https://cxx.rs/)).
- The real costs are conversions the bridge can't avoid (*inference*):
  - **`QString` (UTF-16) ↔ Rust `String` (UTF-8):** a transcode and a copy each way. This app's core is already `std::string` and Qt-free, so the seam belongs there, not at QObject level.
  - **No `Option`, maps or templates** across cxx ([bindings](https://cxx.rs/bindings.html)). Abseil and boost types need wrapping.
  - **No cross-language inlining** without clang + lld LTO on both sides. That is unavailable with GCC or MSVC ([linker-plugin LTO](https://doc.rust-lang.org/rustc/linker-plugin-lto.html)). So per-call overhead matters for tiny functions. Batch calls: pass a slice of events, not one event per call.
  - **Panics:** a panic through `extern "C"` aborts since Rust 1.81 ([1.81](https://blog.rust-lang.org/2024/09/05/Rust-1.81.0/)).

**Real-world adopters:**

- cxx: Chromium uses it as its standard interop ([ffi.md](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/ffi.md)).
- cxx-qt: KDE's Rust + Kirigami tutorial ([KDE](https://develop.kde.org/docs/getting-started/rust/rust-app/)). The KDE wiki names no large shipped cxx-qt app ([KDE wiki](https://community.kde.org/Rust)). That still stands from 11-18. I found no new primary evidence.

### 6.2 Crates that could replace C++ parts

Licence compatibility uses the FSF list ([license-list](https://www.gnu.org/licenses/license-list.en.html)):

| Licence | FSF verdict |
|---|---|
| Apache-2.0 | "compatible with version 3 of the GNU GPL" |
| Expat/MIT | "compatible with the GNU GPL" |
| MPL-2.0 | "Section 3.3 provides indirect compatibility … and all later versions" |
| Boost | "compatible with the GNU GPL" |
| ISC | compatible |
| Unlicense | "compatible with the GNU GPL" |
| Unicode License Agreement | "compatible with all versions" of the GPL |
| 0BSD | "can operate as a free software license compatible with the GNU GPL" |

- Unicode-3.0 is the newer text of the Unicode licence. That it inherits the FSF verdict is my *inference*.
- MPL-2.0 files stay MPL. Only the combination is under GPL ([MPL FAQ](https://www.mozilla.org/en-US/MPL/2.0/FAQ/)).
- Versions and licences are from crates.io on 2026-12-05 (`https://crates.io/api/v1/crates/<name>`).

| Area | What we use now | Crate | Version (date) | Licence | GPL-3 | Notes |
|---|---|---|---|---|---|---|
| Regex | boost-regex + ICU, PCRE2 (`vcpkg.json`) | `regex` | 1.13.2 (2026-11-18) | MIT/Apache-2.0 | yes | No look-around or backreferences, so it can't replace PCRE2 semantics byte for byte |
| | | `fancy-regex` | 0.21.0 (2026-12-03) | MIT | yes | Adds backtracking features on top of `regex` |
| | | `pcre2` (bindings) | 0.2.11 (2025-09-25) | Unlicense/MIT | yes | Same engine, Rust API |
| JSON | — | `serde_json` | 1.0.154 (2026-10-11) | MIT/Apache-2.0 | yes | |
| | | `simd-json` | 0.19.0 (2026-10-27) | Apache-2.0/MIT | yes | |
| | | `sonic-rs` | 0.5.12 (2026-11-19) | Apache-2.0 | yes | |
| Text | ICU, boost-locale | `unicode-segmentation` | 1.13.3 | MIT/Apache-2.0 | yes | |
| | | `icu_segmenter` (ICU4X) | 2.4.0 | Unicode-3.0 | yes (*inference*) | |
| | | `memchr`, `aho-corasick` | 2.8.3 / 1.1.5 | Unlicense/MIT | yes | |
| Audio decode | FFmpeg via ffms2 | `symphonia` | 0.6.1 (2026-08-13) | MPL-2.0 | yes (§3.3) | AAC-LC, FLAC, MP3, Vorbis, WAV, MKV/MP4/OGG; **Opus and HE-AAC not native** (adapters to libopus/fdk-aac). "Generally +/-15% the performance of FFMpeg" ([README](https://github.com/pdeljanov/Symphonia)) |
| FFT | in `audio_spectrum.cpp` | `rustfft` | 6.4.1 (2025-09-18) | MIT/Apache-2.0 | yes | AVX/SSE4.1/NEON chosen at run time ([README](https://github.com/ejmahler/RustFFT)) |
| | | `realfft` | 3.5.1 (2026-10-26) | MIT | yes | Real-to-complex via a half-length complex FFT ([README](https://github.com/HEnquist/realfft)) |
| Spell check | Hunspell | `spellbook` (Helix) | 0.4.2 (2026-06-03) | MPL-2.0 | yes | Hunspell `.aff`/`.dic`; "should be considered to be in alpha"; compounding dictionaries "may work less well"; no phonetic suggestions ([README](https://github.com/helix-editor/spellbook)) |
| | | `zspell` | 0.5.5 (2024-06-13) | non-standard | **check** | Stale |
| Geometry | Clipper2 (C++ pin) | `clipper2-rust` | 1.3.0 (2026-11-23) | BSL-1.0 | yes | Pure-Rust port; claims "Exact behavioral match with C++ on all test cases"; made with Claude by MatterHackers ([README](https://github.com/larsbrubaker/clipper2-rust)) |
| | | `clipper2` | 0.6.1 | MIT/Apache-2.0 | yes | Bindings to the C++ library through `clipper2c-sys`, not a port |
| | | `i_overlay` | 9.2.1 | MIT/Apache-2.0 | yes | |
| | | `lyon` (tessellation) | 1.0.19 | MIT/Apache-2.0 | yes | |
| | | `kurbo` (curves) | 0.13.1 | Apache-2.0/MIT | yes | |
| Font shaping | HarfBuzz inside libass | `harfrust` | 0.16.2 (2026-11-27) | MIT | yes | "Matches HarfBuzz 15.2.0"; no FreeType/ICU integration; no graphite; malformed fonts error out ([README](https://github.com/harfbuzz/harfrust)) |
| | | `rustybuzz` | 0.20.1 (2024-11) | MIT | yes | **Archived**: "We recommend that all users switch to HarfRust"; was "1.5-2x slower than harfbuzz" ([README](https://github.com/harfbuzz/rustybuzz)) |
| | | `swash` | 0.2.10 | Apache-2.0/MIT | yes | |
| | | `skrifa`/`read-fonts` | 0.50.0 / 0.47.0 | MIT/Apache-2.0 | yes | Chrome's FreeType replacement ([Chrome](https://developer.chrome.com/blog/memory-safety-fonts)) |
| ASS parser | `src/core` | `ass-core` (ass-rs) | 0.1.2 (2026-07-04) | MIT | yes | Claims "Full libass 0.17.4+ compatibility" and "<5ms parsing"; renderer "work in progress" ([README](https://github.com/wiedymi/ass-rs)); 260 recent downloads. Too young to trust over our own parser (*inference*) |
| | | `ass_parser` | 0.2.3 (2025-04) | MIT/Apache-2.0 | yes | 104 recent downloads |
| | | `aspasia` | 0.2.1 (2024-06) | 0BSD | yes | Multi-format subtitles |
| | | `rsubs-lib` | 0.4.0 (2026-10-07) | MIT | yes | |
| | | `subparse` | 0.7.0 (2021) | MPL-2.0 | yes | Stale |
| Lua | LuaJIT | `mlua` | 0.12.3 (2026-11-22) | MIT | yes | Supports LuaJIT; its README warns of "a huge amount of unsafe code" (earlier research) |
| Profiling | — | `tracy-client` | 0.19.1 | MIT/Apache-2.0 | yes | Same Tracy server as C++ |
| | | `dhat` | 0.3.3 | MIT/Apache-2.0 | yes | Heap profiling in tests |

*Inference on fit:*
- The best Rust candidates are Qt-free and byte-checkable: ASS/SRT parsing and serialising (our own, against our fixtures as the byte oracle), FFT/spectrum, and Clipper2 geometry.
- Shaping and rendering stay in libass, because the app's output must match libass pixel for pixel.

---

## 7. Memory in Qt apps

- **QObject overhead:**
  - Every `QObject` holds a d-pointer to a separately allocated `QObjectPrivate`. Its base `QObjectData` carries `q_ptr`, `parent`, a `QObjectList children`, flag bits, `postedEvents`, `metaObject` and a `QBindingStorage` ([qobject.h](https://github.com/qt/qtbase/blob/6.12/src/corelib/kernel/qobject.h), [qobject_p.h](https://github.com/qt/qtbase/blob/6.12/src/corelib/kernel/qobject_p.h)).
  - So each QObject costs at least two heap blocks, plus more for connections and extra data when used (*inference from the source*).
  - Qt publishes no byte figure. Measure with heaptrack. Don't quote numbers.
  - A QML wrapper adds "a thin wrapper" on the JS heap ([JS memory](https://doc.qt.io/qt-6/qtqml-javascript-memory.html)).
- **Implicit sharing:**
  - Copies are cheap, and a write detaches. "Making a deep copy can be expensive in terms of memory and CPU" ([implicit sharing](https://doc.qt.io/qt-6/implicit-sharing.html)).
  - A range-for over a non-const Qt container "may perform an undesired detach … use `std::as_const()`".
  - "Avoid copying a container while iterators are active on that container" ([containers](https://doc.qt.io/qt-6/containers.html)).
  - QList grows to "the next power of two, minus 16 bytes". Use `reserve()` and `squeeze()`.
- **QImage:**
  - Size is `bytesPerLine × height` with 32-bit-aligned scanlines ([QImage](https://doc.qt.io/qt-6/qimage.html)).
  - Wrapping a buffer doesn't copy, but the buffer must outlive every copy.
  - On a const-buffer image, non-const `bits()` "will return a deep copy". Use `constBits()`.
  - Paint into `Format_RGB32` or `Format_ARGB32_Premultiplied` for speed.
- **QML engine and components:**
  - The JS heap is mmap'd in chunks of 32-byte "slots". Empty chunks are decommitted, but "the address space is retained" ([JS memory](https://doc.qt.io/qt-6/qtqml-javascript-memory.html)).
  - Instances with custom properties make implicit types, so use inline components ([performance](https://doc.qt.io/qt-6/qtquick-performance.html)).
  - Create off-frame with `QQmlIncubator` or `Loader { asynchronous: true }` ([QQmlIncubator](https://doc.qt.io/qt-6/qqmlincubator.html)).
- **RSS against heap:**
  - **Linux:** `/proc/PID/smaps_rollup` gives Rss, Pss and Private_Dirty for the whole process ([proc.rst](https://www.kernel.org/doc/Documentation/filesystems/proc.rst)). heaptrack gives malloc'd bytes. The gap is mapped files, GPU driver memory, the JS heap (mmap), and freed-but-unreturned malloc pages.
  - **Massif** misses `mmap` unless `--pages-as-heap=yes` ([massif](https://valgrind.org/docs/manual/ms-manual.html)).
  - **Windows:** `PROCESS_MEMORY_COUNTERS_EX.PrivateUsage` is "the total amount of private memory that the memory manager has committed", while `WorkingSetSize` is resident ([MS Learn](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex)).
  - **macOS:** `phys_footprint` / `footprint`. **UNVERIFIED**: Apple's page didn't render.
  - *Inference:* report Pss/Private_Dirty (Linux) and PrivateUsage (Windows) in `tests/perf` next to heaptrack peak. RSS alone mixes in shared Qt libraries and fonts.

---

## What this means for HikariSub

Ranked by expected user-visible gain over effort. Each one is a lever to **measure first**. None of these are measured results.

1. **Stop re-parsing the whole script on every edit.** The cost is in `LibassRenderer::prepare`, which calls `ass_read_memory` (`libass_renderer.cpp:229`).
   - Use libass's in-place event API (`ass_alloc_event`/`ass_free_event` plus field edits; [ass.h](https://github.com/libass/libass/blob/master/libass/ass.h)), keyed by the document's change set.
   - Measure: time from keystroke to repaint on a script with N events (`perf.subtitles` covers parsing only).
2. **Move `LineGrid` from QQuickPaintedItem to scene graph nodes, or at least cut its upload area.**
   - "Using scene graph API directly is always significantly faster" ([scene graph](https://doc.qt.io/qt-6/qtquick-visualcanvas-scenegraph.html)). The painted item re-uploads its whole image per update ([QQuickPaintedItem](https://doc.qt.io/qt-6/qquickpainteditem.html)).
   - Measure with `qt.scenegraph.time.texture` and the QML Profiler's "Texture Upload" while scrolling the grid.
3. **Draw subtitles from one atlas upload.** Use the fork's `ass_frame_pack_atlas` (fork `ass.h`, commit `5b481b30e`) with an instanced QSG material. Today the overlay goes up as one QImage (`video_presenter.cpp:59`). Use `detect_change == 0` to skip the upload entirely ([ass.h](https://github.com/libass/libass/blob/master/libass/ass.h)).
4. **Use a decode thread count per use: 1 for scrub, N for playback and batch.** The app hard-codes `Threads = 1` (`media_helper.cpp:217`, `frame_batch.cpp:41`). FFmpeg frame threads add delay per thread ([avcodec.h](https://github.com/FFmpeg/FFmpeg/blob/release/7.1/libavcodec/avcodec.h)), and ffms2 compensates ([videosource.cpp](https://github.com/FFMS/ffms2/blob/master/src/core/videosource.cpp)).
5. **Keep frames in YUV through upload.** Prefer the YCbCr node path over CPU BGRA conversion (`cpuConvertedFrames`, `video_presenter.cpp`). That is 1.5 vs 4 bytes per pixel, and it holds for frame-cache RAM as well as upload bandwidth (*inference*; formats in [QVideoFrame](https://doc.qt.io/qt-6/qvideoframe.html)).
6. **Bound the libass caches on purpose.** Call `ass_set_cache_limits` per renderer, since the defaults reach about 192 MiB of bitmaps per renderer ([ass_render.h](https://github.com/libass/libass/blob/master/libass/ass_render.h), [ass_render_api.c](https://github.com/libass/libass/blob/master/libass/ass_render_api.c)). Count how many renderers live at once (font service plus preview).
7. **Linux allocator settings in the shipped app.**
   - Cap arenas, and `malloc_trim(0)` after closing a document or video ([mallopt(3)](https://man7.org/linux/man-pages/man3/mallopt.3.html), [malloc_trim(3)](https://man7.org/linux/man-pages/man3/malloc_trim.3.html)). #1055 already showed arenas holding freed render-thread memory.
   - Then try mimalloc v3 through dynamic override on all three OSes ([overrides](https://microsoft.github.io/mimalloc/overrides.html)). Check the Windows arm64 redirect DLL before rc.1.
   - Measure Pss and PrivateUsage after open → edit → close cycles.
8. **Make CI catch regressions.**
   - Run the `tests/perf` cases under Callgrind instruction counts (QTest `-callgrind`, or Cachegrind with `cg_annotate --diff`) and heaptrack peak on every PR.
   - Keep wall-time only for a pinned reference host. `reference-hosts.json` is empty ([Cachegrind](https://valgrind.org/docs/manual/cg-manual.html), [QTest](https://doc.qt.io/qt-6/qtest-overview.html), [Google Benchmark](https://github.com/google/benchmark/blob/main/docs/reducing_variance.md)).
   - Add `all_aotstats` to CI to catch QML that falls back to byte code ([qmlsc](https://doc.qt.io/qt-6/qtqml-qml-script-compiler.html)).
9. **Audit QML delegates for reuse safety and cheap bindings.**
   - Reuse is on by default, so stale delegate state and pooled items still bound to signals are the risks ([TableView](https://doc.qt.io/qt-6/qml-qtquick-tableview.html)).
   - Emit `dataChanged` with roles, not resets ([QAbstractItemModel](https://doc.qt.io/qt-6/qabstractitemmodel.html)).
10. **Rust where it pays now:** Qt-free, byte-checkable leaf code behind cxx (`std::string`/slice seams), batched per call ([cxx.rs](https://cxx.rs/)).
    - Candidates: ASS/SRT parse and serialise (our fixtures as the oracle), FFT (`realfft`), Clipper2 (`clipper2-rust`, BSL-1.0).
    - Hold cxx-qt until a release after 0.10.0 ships the #1508 fix and CI covers Qt 6.12 ([workflow](https://github.com/KDAB/cxx-qt/blob/main/.github/workflows/github-cxx-qt-tests.yml)).
    - Don't replace Hunspell (`spellbook` is alpha) or libass shaping (HarfRust differs from HarfBuzz on malformed fonts).
