# XCUT: cross-cutting performance and memory audit (#1671)

Source: origin/main, detached at `c0a3032e0`. Read-only. Nothing was built or run.

Scope: the build and link settings, the allocator, the threading model, logging, the backends that the video and audio audits don't cover, `src/helpers`, `src/json`, `src/regex`, `src/minisign`, `tests/perf` and the measurement harness for #1671, and the Rust toolchain state.

Every "proves" below is quoted from the code at `c0a3032e0`. Every "infers" is my reading and needs a measurement.

---

## Findings

### XCUT-1: the shipped Linux app keeps freed memory in glibc arenas, and nothing caps or trims them

- **Where:**
  - `cmake/HikariTesting.cmake:95-96`: the xvfb test suites set `MALLOC_ARENA_MAX=2`.
  - `src/app/main.cpp`, `src/app/composition.cpp:462-466`, `packaging/linux/appimage/AppRun`: no `mallopt`, no `malloc_trim`, no allocator environment.
  - No `mimalloc`, `jemalloc`, `tcmalloc`, `mallopt` or `malloc_trim` anywhere under `src/`, `cmake/` or `vcpkg.json`.
- **What happens:**
  - glibc gives each thread that allocates its own arena, up to 8 × cores.
  - Freed memory stays in that arena and is not handed back to the OS unless it sits at the top of the heap.
  - The app has many allocating threads: the Qt Quick render thread, one thread per write (XCUT-10), the font scanner and resolver, the spectrum and node-effect fan-outs (XCUT-6), and five `FileWriteQueue` workers (`workspace_layout.h:292`, `font_catalogs_controller.h:308`, `crash_reports.h:171`, `application.h:1771`, `analytics.h:167`).
  - The user sees RSS stay at its peak after closing a big file, a video or a heavy panel. Software rendering (llvmpipe: VMs, some laptops) makes it worse.
- **Evidence:**
  - **Proves:** #1055 measured 5.2–6.4 GB held by one test process. The fix (`fe7ba7640`, #1104) put `MALLOC_ARENA_MAX=2` on the tests only, with the comment "glibc arenas keep llvmpipe's freed render-thread memory".
  - **Proves:** the shipped app sets nothing of the kind.
  - **Infers:** users on llvmpipe or with long sessions see the same retention. No field measurement exists.
- **Impact:** high. It is the largest single memory lever on Linux, and it costs no code in the hot paths.
- **Measure:**
  - Linux, release build. Run the contract's memory cycle (`docs/performance.md`): five priming cycles, then 30 cycles of: open the generated 50,000-line G script, open a V fixture, zoom the audio, close the tab. Wait 5 s after each cycle.
  - Record PSS (`/proc/self/smaps_rollup`) and `VmHWM` after each cycle.
  - Run it four times: default; `MALLOC_ARENA_MAX=2`; `MALLOC_TRIM_THRESHOLD_=…` with `malloc_trim(0)` after a tab closes; and mimalloc through `LD_PRELOAD`.
  - Run it once with `LIBGL_ALWAYS_SOFTWARE=1` to reproduce the llvmpipe case.
  - No benchmark in `tests/perf` covers memory.
- **Fix sketch:**
  - Local: call `mallopt(M_ARENA_MAX, …)` early in `main` on Linux, and `malloc_trim(0)` when a document or video closes. About 10 lines.
  - Deeper, only if the numbers say so: link mimalloc (MIT, GPL-3 compatible) into the executable. A static override is simple on Linux. On Windows it needs `mimalloc-redirect.dll` with the dynamic CRT, so measure there first. The Windows segment heap may already be good enough.
- **Risk:** behaviour doesn't change. A smaller arena cap can add lock contention when several threads allocate at once, so the playback and node-effect timings need re-measuring. No card collides.
- **Rust:** no. This is an allocator choice, not a language choice.

### XCUT-2: nothing measures the contract's endpoints today, and CI never runs a benchmark

- **Where:**
  - `tests/perf/CMakeLists.txt`: four benchmark binaries, labelled `perf`.
  - `CMakePresets.json`: the `functional` test presets exclude the `perf` label. The `*-perf` test presets exist.
  - `.github/workflows/*.yml`: no workflow calls a `*-perf` preset. `tests/perf/**` only appears as a path trigger in `linux.yml:26`, `windows.yml:25` and `fedora.yml:23`.
  - `tests/support/perf/perf_harness.cpp:33-36`: `run()` throws below 1,000 operations or below a 10 s warmup.
  - `tests/perf/reference-hosts.json`: `[]`.
  - `tools/perf/run-observations.sh:8,43-44`: runs only `hikari_core_perf` and `hikari_ui_perf`.
  - `docs/perf/hosts/sapphire.md`: the bound host was inventoried at Qt 6.11.2. The only observations (`docs/perf/observations/2026-10-04`) are two contaminated runs.
- **What happens:**
  - The benchmarks cover parts, not endpoints (table below).
  - No benchmark covers startup, end-to-end open, a keystroke, video step or seek, playback frame time, audio zoom, save, or memory.
  - `run()` can't take a fresh-process (C or W) sample. Startup and open need 20 independent samples per the contract, so they don't fit the harness.
  - The observation script skips `perf.subtitles` and `perf.spelling`.
  - The last numbers predate Qt 6.12.0 and the #1265 workaround (XCUT-3), so they are not a baseline for beta.7.
- **Evidence:** **proves** all of the above from the files listed.
- **Impact:** high. #1671 step 2 says "a change that has no measurement doesn't ship", so every other finding waits on this.
- **Measure:** not applicable. This is the measuring. See the harness proposal below.
- **Fix sketch:** a deeper module. See "Harness for #1671" below.
- **Risk:**
  - CI time.
  - Perf runs on shared GitHub runners are noisy. Keep them as observations, as `docs/perf/README.md` already does, and gate only on large regressions.
  - Collides with nothing open.
- **Rust:** no.

What each benchmark covers today:

| Binary / test | Workloads | Contract endpoint it touches | What it leaves out |
| --- | --- | --- | --- |
| `hikari_core_perf` / `perf.core` | `core.ass_load.50k_lines` (generated, one `{\i1}` tag per line); `core.frame_lookup.ntsc.x1000` | G open: parse only | File read, encoding check, the `EditSession` and undo baseline, the grid model, first paint, QC and spellcheck scans |
| `hikari_ui_perf` / `perf.ui` | `ui.grid_paint.50k_lines.1280x720` (raster `QPainter` into a `QImage`); `ui.grid_filter.select_all_toggle.50k_lines`; `ui.grid_filter.run_marks_toggle.50k_lines` | G scroll; G select | The scene graph, GPU upload and presentation. The `QImage` path is not the on-screen path |
| `hikari_subtitle_perf` / `perf.subtitles` | `subtitles.heavy.{video_1080p, screen_1080p.video_720p, screen_4k.video_1080p}`: 48 events with `\move`, `\blur`, `\clip`, `\p1` | Part of a V step: subtitle render | Decode, the YUV to BGRA step, the helper pipe, upload |
| `hikari_spelling_perf` / `perf.spelling` | dictionary load, start, first pass of 5,000 lines, cached pass, `spelling.cached_line` | Part of E (keystroke) | The UI round trip |
| `hikari_perf_harness_tests` | percentile and spec-minimum unit tests (label `control`, so CI does run it) | n/a | n/a |

### XCUT-3: the Qt 6.12.0 crash workaround turns off batch roots for the whole app

- **Where:** `src/app/qt_workarounds.cpp:12-19`, called first in `runWindow` (`src/app/composition.cpp:235`).
- **What happens:**
  - The code: `for (const char *threshold : {"QSG_RENDERER_BATCH_NODE_THRESHOLD", "QSG_RENDERER_BATCH_VERTEX_THRESHOLD"}) if (!qEnvironmentVariableIsSet(threshold)) qputenv(threshold, …INT_MAX)`, on Qt 6.12.0 only.
  - #1265 says the aim is "so no text node becomes a batch root".
  - A batch root lets the renderer apply a moved subtree's transform as a matrix. Without batch roots, a moved subtree's vertices are re-transformed and re-uploaded into the merged batch instead.
  - It runs on every frame where something moves: Flickable and ListView scrolling, panel drags, animations, docking.
  - The user would see higher frame times while scrolling lists and text-heavy panels, mostly on integrated GPUs.
- **Evidence:**
  - **Proves:** the variables are set app-wide on 6.12.0, and the pinned kit is 6.12.0 (`CMakePresets.json`: `qt-6.12.0-windows`).
  - **Infers:** the per-frame cost. Its size depends on the scene. It is not measured.
- **Impact:** medium to high. Every scroll frame is affected, but how much is unknown.
- **Measure:**
  - An A/B needs no code. The workaround leaves any value the user already set, so launch the release build once as is and once with `QSG_RENDERER_BATCH_NODE_THRESHOLD=64 QSG_RENDERER_BATCH_VERTEX_THRESHOLD=1024` (Qt's defaults).
  - Scroll the Log panel with 1,000 entries, the Styles panel and the Explorer for 30 s at a fixed speed.
  - Record frame intervals from `QQuickWindow::frameSwapped` plus `QSG_RENDER_TIMING=1`. `QSG_RENDERER_DEBUG=render` shows the batch counts.
  - Don't open the What's new card during the default-threshold run: that is the crash case.
  - No benchmark covers this.
- **Fix sketch:**
  - Local: move to a Qt 6.12.x patch release that carries qtdeclarative `c3c6897213` and delete the workaround.
  - Until then, keep the workaround but measure it, and say in #1671 what it costs.
- **Risk:** removing it without the upstream fix brings back the #1260 start crash. A Qt kit change goes through the platform-policy qualification (`docs/platform-policy.md:23`).
- **Rust:** no.

### XCUT-4: the helper framing copies every payload four or more times, and its decode buffer grows while a stream runs

- **Where:**
  - `src/backends/helper_protocol.cpp:44-53` (`Decoder::feed`), `:55-80` (`Decoder::next`), `:155-164` (`Reader::bytes`), `:28-42` (`encode`), `:102-108` (`Writer::raw`).
  - `src/backends/helper_host.cpp:84-89` (`readOutput`).
  - `src/backends/ffms_indexed_source.cpp:319-327` (`f.bgra = in.bytes();`).
- **What happens:**
  - The app-side path of one frame, all on the thread that owns the `HelperHost` (it needs a Qt event loop, `helper_host.h:29`):
    1. `m_process.readAllStandardOutput()` returns a `QByteArray`.
    2. `m_decoder.feed(...)` appends it to `m_buffer`: **copy**.
    3. `f.payload.assign(p + kHeader, …)`: **copy**.
    4. `Reader::bytes()` builds a new `std::vector`: **copy**.
    5. Then the consumer copies again into an image or texture.
  - On the helper side, `Writer::raw` copies the pixels into the payload, and `encode` copies the payload into the frame: two more copies.
  - Buffer growth: `feed` clears the buffer only when `m_offset == m_buffer.size()`. While frames stream and every read ends mid-frame, the buffer keeps every byte of the burst.
  - How often:
    - For copies: per video frame read through `Command::Frame` (`video_session.cpp:303,332`), per `FrameBatch` thumbnail, per audio block (`ffms_indexed_source.cpp:68,503`), and per Lua or plugin message.
  - What the user sees: memory traffic and allocation churn on the event-loop thread while stepping, seeking or scrubbing. RSS spikes during long bursts.
- **Evidence:**
  - **Proves:** the copies in the code above, and the clear-only-when-fully-consumed rule.
  - **Size formula:** one 1080p BGRA frame is `stride × height` ≈ 1920 × 4 × 1080 = 8,294,400 bytes. The app side copies it at least 3 times after `readAll`.
  - **Proves:** the decode buffer's worst case is the total bytes of one burst that never ends on a frame boundary, capped only when the helper goes quiet.
  - **Infers:** whether playback (not only step and seek) uses `Command::Frame`. The video audit should confirm.
- **Impact:** medium. The copies are real, but the video audit owns the frame path and decides how much of the step time they take.
- **Measure:**
  - The diagnostics `run-observations.sh --diagnostics` prints include "frame transfer". Extend that into a harness workload: step 1,000 frames through `FfmsIndexedSource::frame` on a 1080p V fixture. Record the p95 per step and `heaptrack` allocations per step.
  - For the buffer: log `m_buffer.capacity()` at the end of a 500-frame `FrameBatch`.
- **Fix sketch:**
  - Local:
    - Compact in `feed` (erase the consumed prefix when `m_offset` passes half the buffer).
    - Let `next()` hand out a view or move the bytes instead of `assign`.
    - Add `Reader::take(n)`, which moves a sub-range out.
  - Deeper, later: frames in shared memory, with only a handle in the pipe. That changes the media protocol (it stays version 1), so it is a later card.
- **Risk:** the framing is shared by the media, Lua and plugin helpers. Byte output doesn't change if only the app side changes. No open card collides. #1660 and #1572 touch the media helper's commands, not the framing.
- **Rust:** later. The framing is the best first Rust module in this area: Qt-free, it parses untrusted bytes, and a byte oracle is trivial (Q789 already names "the framing"). The copies are a design problem, though. Fix them in C++ first, or the port carries them over.

### XCUT-5: no LTO and no PGO, and LTO on Linux is blocked by the GCC + LLD pairing

- **Where:**
  - `CMakeLists.txt:11-12`: `CMAKE_LINKER_TYPE LLD` on Linux.
  - `CMakePresets.json:15`: `CMAKE_BUILD_TYPE Release` for every preset.
  - No `INTERPROCEDURAL_OPTIMIZATION`, `-flto`, `/GL`, `/LTCG` or `-fprofile-*` anywhere outside `Thirdparty/`.
  - Every `hikari_*` module is `STATIC` (`src/*/CMakeLists.txt`) and links into one executable.
- **What happens:**
  - Release is `-O3 -DNDEBUG` on GCC and `/O2 /Ob2 /DNDEBUG` on MSVC (CMake's Release defaults). That is the right level.
  - There is no inlining across the `core` → `application` → `ui` module boundaries, because each module is a separate static archive without LTO.
  - GCC's LTO objects are GIMPLE, which LLD can't read. So switching LTO on with today's toolchain gives no LTO on Linux. It needs Clang, or the BFD or mold linker.
  - MSVC can do `/GL` with `/LTCG`.
  - The vcpkg ports are release-only (`VCPKG_BUILD_TYPE release` in both triplets). They use their own defaults: libass is built with asm (`ports/libass/portfile.cmake:40-55`, NASM on x64), and FFmpeg needs NASM, which provisioning requires (`cmake/provision/Provision.cmake:20`).
  - There is no `-march`. That is correct: Windows 10 is still supported (`docs/platform-policy.md:13`) and runs on CPUs below x86-64-v2.
- **Evidence:**
  - **Proves:** the flags as listed.
  - **Infers:** the gain. A typical LTO gain on call-heavy C++ is a few percent on CPU-bound paths, plus a smaller binary. It is not measured here.
- **Impact:** medium. It is a whole-app gain with no code change, but it costs build time on shared hosts and changes crash symbolisation.
- **Measure:**
  - Build `windows-x64-release` with and without `CMAKE_INTERPROCEDURAL_OPTIMIZATION=ON`, and a Linux build with Clang + LLD ThinLTO.
  - Compare all four `perf.*` benchmarks (5 runs each), the stripped binary size, and the wall time and peak memory of the link.
  - PGO later: use `perf.*` and the new startup and open workloads as the training run.
- **Fix sketch:** a preset change (`CMAKE_INTERPROCEDURAL_OPTIMIZATION` on the package presets only). On Linux, either a Clang toolchain for packages or a BFD or mold link for LTO builds.
- **Risk:**
  - Link time and memory on the build machines, which are shared.
  - The AlmaLinux 9 floor uses `gcc-toolset-14`, so a Clang switch has to be qualified there.
  - `tools/crash/symbolize.py` and `dwarf_reduce` must still read the LTO output.
  - Collides with #1655 (rc.1 adds arm64 and macOS triplets and presets) and with #1526 / PR #1530 (the vcpkg ABI hash in the triplets). Change the presets after #1530 lands.
- **Rust:** no.

### XCUT-6: threads are made by hand, about 25 times, with no shared pool; two CPU fan-outs each assume they own every core

- **Where:**
  - `src/application/audio_spectrum.cpp:174`: `m_threads = … std::thread::hardware_concurrency()`.
  - `src/application/audio_spectrum.cpp:290-296`: a new `std::vector<std::jthread> pool` on **every** cache fill.
  - `src/application/node_effects.cpp:2226-2241`: `hardware_concurrency()` threads per apply.
  - `src/backends/ffms_indexed_source.cpp:346`: `std::clamp(QThread::idealThreadCount() / 2, 1, 4)` decoders in the helper.
  - `src/helpers/media/media_helper.cpp:217` and `frame_batch.cpp:41`: `FFMS_CreateVideoSource(…, 1, …)`, so each FFMS2 video source decodes on one thread.
  - Plus the `std::thread`/`std::jthread` sites in `src/app` (font collector ×3, font catalogs ×2, AI karaoke, hang watchdog), in `src/ui` (explorer scan, node preview and apply, onset worker, `FileWriteQueue`), and in `src/backends` (file ports, audio box, helper endpoint, MCP bridge). No `QThreadPool` or `QtConcurrent` anywhere.
- **What happens:**
  - The spectrum creates and joins up to `hardware_concurrency - 1` threads for each batch of missing cache slots.
  - A node-effect run and a spectrum fill at the same time ask for 2 × cores threads.
  - The single-threaded FFMS2 decode leaves cores idle on 1080p or 4K H.264 during playback. The video audit owns the decode, but the thread budget is cross-cutting.
  - What the user sees: stutter while the spectrum fills during a node-effect apply. CPU left idle during playback (inferred).
- **Evidence:**
  - **Proves:** the sites and the counts.
  - **Infers:** the contention and the decode headroom. Neither is measured.
- **Impact:** medium. There is no measured hang, but the model makes cost unpredictable and spreads thread lifetime bugs (XCUT-10).
- **Measure:**
  - Spectrum: scroll a one-hour A fixture in spectrum mode. Count `clone()` calls (`strace -f -c -e clone,clone3`) and time per zoom step.
  - Node effects: apply a 1,000-line node graph while the audio scrolls. Record the playback frame-time p95 with and without the apply.
  - Decode: playback CPU per core (`perf stat`) on a 1080p H.264 fixture.
- **Fix sketch:** a deeper module, a `TaskPool`.
  - **Interface:** `submit(fn) → future`, `parallelFor(n, fn)`, and one process-wide width (cores minus one, at least one).
  - **Seam:** behind `application/`, Qt-free, injected the way ports are.
  - **What moves behind it:** the spectrum and node-effect fan-outs first, then the one-shot workers.
  - **Leverage:** one thread budget for the whole app. **Locality:** shutdown and cancellation in one place.
  - The decode thread count stays a media-helper setting, sized from the same budget.
- **Risk:**
  - The node-effect order is kept by the `stable_sort` after the run (`node_effects.cpp:2220`). Keep that.
  - The Lua path forces one thread (`node_effects.cpp:2227-2228`). Keep that too.
  - Collides with #1623 and #1626 (node textures, more node CPU work). Land the pool first, so they use it.
- **Rust:** no. A pool doesn't need a new language; rayon only helps once the callers are Rust.

### XCUT-7: the JSON module deep-copies on object construction and on every API call

- **Where:**
  - `src/json/json.cpp:38-44`: `Json::object(std::initializer_list<Member>)` does `result[m.key] = m.value;`, a copy.
  - `src/json/json.cpp:52-73`: `find` and `operator[]` are linear scans of a `std::vector<Member>`.
  - `src/api/api.cpp:124`: `const Json given = params.isNull() ? Json::object() : params;`, a full copy of the parameters.
  - `src/api/document_operations.cpp:218`: `Json::object({{"revision", …}, {"lines", list}})` copies the whole lines array twice (into the initializer list, then into the object).
  - Pointer for the API area: `document_operations.cpp:209-212` (`linesGet`) runs `std::find_if` over all lines for each id.
- **What happens:**
  - Every API call (plugins, the AI agent, MCP) copies its parameter tree once.
  - Any reply built with `Json::object({...})` around a big array copies the array once or twice.
  - Building an object with k keys through `operator[]` costs O(k²).
  - `linesGet` is O(ids × lines).
  - What the user sees: slow plugin and agent calls on large documents. For example, an agent that reads or writes many lines.
- **Evidence:**
  - **Proves:** the copies and scans above.
  - **Size formula:** the reply bytes are about Σ over the lines of the line JSON. Each copy is another allocation of every string in the tree.
  - **Infers:** that it matters next to the IPC cost. Not measured.
- **Impact:** medium. It sits on every plugin and agent call, but the per-call payloads are usually small.
- **Measure:**
  - A new `perf.api` workload: call `document.lines.list` with `limit` 10,000 and `document.lines.get` with 1,000 ids on the 50,000-line G document through `Api::call`.
  - Record the time and `heaptrack` allocations per call.
  - No benchmark covers it.
- **Fix sketch:** local.
  - `Json::object` takes its members by value and moves them.
  - `Api::call` binds `const Json &given` and uses a static empty object.
  - `document_operations.cpp:218` builds `out` and moves `list` in, as `linesList` already does.
  - `linesGet` builds an id → index map once.
  - Keep the insertion-ordered vector; objects are small.
- **Risk:** none for the wire format. `dump()` output stays byte for byte, and the API stays version 1.
- **Rust:** later. serde_json would not remove these copies; they are in the interface. Q793 put JSON in the first Rust step, but #1311 is Future now. Fix the interface first, then port with a byte oracle on `dump()`.

### XCUT-8: open reads the file without a size hint, and the encoding paths hold several copies at once

- **Where:**
  - `src/backends/posix_file_reader.cpp:20-32` and `win_file_reader.cpp:25-36`: a 64 KiB loop with `bytes.insert(...)`, no `fstat` and no `reserve`.
  - `src/backends/text_encoding.cpp:44-60` (`toUtf16`: `std::u16string out(bytes.size() * 2 + 1, …)`), `:107-125` (`utf8From`: `std::vector<std::byte> out(view.size() * 3)`), `:90-104` (`suggestedEncoding`).
  - `src/backends/legacy_text_file.cpp:320-336`: `uchardet` over the whole file.
  - `src/app/application_encodings.cpp:20-33`: `encodingSuggestion()` is a `Q_PROPERTY` read by `Main.qml:9895`.
- **What happens:**
  - Read: the vector grows by doubling. With N file bytes, the peak during a realloc is about 2N plus the copy.
  - "Reopen with encoding" peaks at about N (input) + 4N (the UTF-16 buffer) + up to 6N (the UTF-8 output) before shrinking, plus the parse.
  - The first QML read of `encodingSuggestion` for each tab runs `validUtf8` over the whole file on the GUI thread. A non-UTF-8 file also gets a full `uchardet` pass and a `QByteArray` copy. It is cached afterwards.
  - It all runs on the GUI thread inside `stageOpen` (`document_files.cpp:49-90`, called from `application.cpp:2593` and 8 more sites).
  - What the user sees: part of the large-file freeze in #1664.
- **Evidence:**
  - **Proves:** the code and the formulas above.
  - **Infers:** the share of #1664's freeze. #1664 itself asks for that stage split.
- **Impact:** low to medium. Small next to the parse and model, but free to fix.
- **Measure:** #1664's step 1 already asks for per-stage times on a 200,000-line, ~100 MB file. Add the `VmHWM` delta per stage. No benchmark covers it.
- **Fix sketch:** local.
  - `fstat` / `GetFileSizeEx` with `reserve`, or read straight into the sized vector.
  - In `toUtf16`, size the output with `ucnv_toUChars(nullptr, 0, …)` first.
  - Run `suggestedEncoding` in the background stage that #1664 adds.
- **Risk:** collides with #1664 (beta.8). Do it inside that card.
- **Rust:** later. encoding_rs and chardetng could replace ICU converters and uchardet, but the legacy decode results are pinned by tests, so it needs a byte oracle. There is no speed case yet.

### XCUT-9: every packaged Linux start through the menu or PATH runs the dynamic loader twice

- **Where:**
  - `src/app/main.cpp:12-22` (`reexecFromRealPath`: `if (std::strcmp(invoked, real) != 0) execv(real, argv);`).
  - `packaging/linux/nfpm.yaml.in:43-44`: `/usr/bin/hikarisub` is a symlink.
  - `packaging/linux/aur/PKGBUILD.in:29`: same.
  - `cmake/DesktopIntegration.cmake:4`: `Exec=hikarisub`.
- **What happens:**
  - The `.deb`, `.rpm` and AUR packages start through `/usr/bin/hikarisub`, so `AT_EXECFN` differs from `/proc/self/exe` and the process re-execs.
  - The loader maps and relocates Qt, ICU and every other shared library twice, and runs the static initialisers twice. This happens once per start.
  - The AppImage and the portable tree don't use the symlink.
  - The comment says this works around a Qt 6.12.0 regression that is reverted upstream.
- **Evidence:**
  - **Proves:** the symlink, the `Exec` value and the re-exec condition.
  - **Infers:** the cost, likely tens of milliseconds. Not measured.
- **Impact:** low. It applies once per start, but on every packaged start.
- **Measure:** `hyperfine 'hikarisub --version'` vs `'/opt/hikarisub/hikarisub --version'`, plus `LD_DEBUG=statistics` for the relocation time. Then full startup (see the harness) through each path.
- **Fix sketch:** local. Write the real path into the packaged `.desktop` `Exec` (`-DHIKARI_DESKTOP_EXEC=/opt/hikarisub/hikarisub` in the package presets). Delete the re-exec when the Qt kit carries the revert.
- **Risk:** the `.desktop` path must match each package's install prefix. Collides with nothing open.
- **Rust:** no.

### XCUT-10: each document write gets its own thread, and the threads are joined only when the app quits

- **Where:**
  - `src/backends/posix_file_port.cpp:71-83` (`raw->worker = std::thread(...)`), `:54-68` (`waitIdle`).
  - `src/backends/win_file_port.cpp:77`: same.
  - `src/app/application.cpp:2541` and `:7937`: the only `waitIdle()` callers, at teardown and in the test hook `waitForWrites`.
- **What happens:**
  - Each save that goes through `WriteCoordinator` (`write_coordinator.cpp:78`) starts a thread.
  - The thread finishes, but it stays joinable, and its `Job` stays in `m_jobs` until the app quits.
  - On glibc, a finished joinable thread keeps its stack until it is joined.
  - Autosave uses a `FileWriteQueue` (`application.cpp:4541-4547`), not this port. So the growth is per user save, not every 20 s.
- **Evidence:**
  - **Proves:** the lifetime.
  - **Size formula:** retained memory ≈ saves × (touched stack pages + `Job`). Virtual memory ≈ saves × the default stack size.
  - **Infers:** that it is small in RSS terms.
- **Impact:** low. It is a slow leak, and it is a sign of XCUT-6's model.
- **Measure:** save 500 times in one session. Compare `ls /proc/<pid>/task | wc -l` and `VmSize` before and after.
- **Fix sketch:** local: reap joinable jobs whose write has completed at the start of `startWrite`. Better: one writer thread or the XCUT-6 pool.
- **Risk:** the save ordering and permit logic in `WriteCoordinator` must not change. Collides with nothing open.
- **Rust:** no. Q793 step 4 ("one file writer for the 56 save sites") would absorb it, but the fix is ten lines in C++.

### XCUT-11: logging is cheap when off, with three small exceptions

- **Where:**
  - `src/app/composition.cpp:465`: `QLoggingCategory::setFilterRules("hikari.*.debug=false\n…")`.
  - `src/backends/libass_renderer.cpp:37-47` (`logLibass`).
  - `src/ui/log_controller.cpp:49-54,133-142`.
  - `src/app/crash_reports.cpp:432-455`.
  - `src/app/crash_report.cpp:88-137`.
- **What happens:**
  - `qCDebug` checks the category before it formats, so the 57 `q*Debug`/`Info`/`Warning` sites cost nothing when off.
  - Exception 1: `logLibass` runs `std::vsnprintf(text, 512, …)` for levels 3–4 before calling `qCDebug`, which then drops it.
  - Exception 2: the Log panel model appends without a cap (`entries.push_back`).
  - Exception 3: each Log entry is scrubbed with about six case-insensitive `QRegularExpression`s and the tail is re-bounded and re-joined on the GUI thread (`m_tail.join(u'\n')` in `writeTail`, debounced by a timer).
  - The producers are event-level (about 74 sites, no per-line producer found), so the rate is low.
- **Evidence:** **proves** the code. **Infers** the low rate from the producer sites.
- **Impact:** low.
- **Measure:** none needed unless a profile shows `logLibass` or `CrashReports::entryAdded`.
- **Fix sketch:** local. Check `lcLibass().isDebugEnabled()` before `vsnprintf`. Cap the Log model (for example the last 10,000 rows, the same bound as `report::boundLog`).
- **Risk:** none. Collides with nothing.
- **Rust:** no.

### XCUT-12: the PCRE2 wrapper never JIT-compiles and allocates match data on every match

- **Where:** `src/regex/regex.cpp:54-73` (no `pcre2_jit_compile`), `:75-90` (`MatchData data(m_code->code);` and a new `std::vector<Match::Span>` per call); `src/api/schema.cpp:50-54` (`matches` compiles the pattern for each checked value).
- **What happens:**
  - Each `search`/`match` allocates a match block and a vector.
  - Schema validation compiles each `pattern` again for every string it checks.
  - The users are the API schema (small id and name fields) and one error-location pattern in the Lua helper. `aegisub.re` uses boost.regex (`lua_native.cpp:248`), not this module.
- **Evidence:** **proves** the code and the users.
- **Impact:** low. No hot caller today.
- **Measure:** fold it into `perf.api` (XCUT-7).
- **Fix sketch:** local. Cache compiled schema patterns in the `Validator`, which lives per registry. Reuse a `thread_local` match block.
- **Risk:** none. PCRE2 JIT adds W^X concerns in sandboxed helpers, so leave the JIT off.
- **Rust:** no. PCRE2 stays C per Q794.

### XCUT-13: `process_metrics` has no callers, and the harness needs it

- **Where:** `src/backends/process_metrics.cpp:16-41`; no caller anywhere under `src/` or `tests/`.
- **What happens:** `processResidentBytes` reads `VmRSS` from `/proc/<pid>/status` (Linux) or `WorkingSetSize` (Windows). Nothing calls it.
- **Evidence:** **proves** that it has no callers.
- **Impact:** low as a defect, useful as a seam.
- **Fix sketch:** extend it into `processMemory(pid) → {rss, peakRss, pss or privateBytes}` (Linux: `VmHWM` + `smaps_rollup`; Windows: `PROCESS_MEMORY_COUNTERS_EX::PrivateUsage` + `PeakWorkingSetSize`), and use it from the harness (below). Otherwise delete it.
- **Risk:** none.
- **Rust:** no.

### XCUT-14: the first sandboxed start on Windows can rewrite ACLs down whole folder trees on the calling thread

- **Where:** `src/backends/sandbox_windows.cpp:90-123` (`grant`: `SetEntriesInAclW` + `SetNamedSecurityInfoW` with `SUB_CONTAINERS_AND_OBJECTS_INHERIT` for folders); `:134-141` (`collect`).
- **What happens:**
  - `SetNamedSecurityInfoW` with an inheritable entry propagates it to every child file and folder.
  - It runs once per path, because `covered()` skips paths that are already granted.
  - **Infers:** it runs on the thread that starts the helper, which is the GUI thread for `QProcess`.
  - What the user sees: a one-time pause the first time a plugin or AI sidecar with a big read-write folder starts.
- **Evidence:** **proves** the call and the inheritance flag. **Infers** the thread and the folder sizes.
- **Impact:** low. It happens once per path.
- **Measure:** Windows, fresh profile. Time the first start of a program plugin whose granted folder holds 10,000 files, with ETW or a `QElapsedTimer` around `Launcher::prepare`.
- **Fix sketch:** local. Run the grants on a worker before the spawn.
- **Risk:** sandbox coverage must not change. Collides with nothing open. The sandbox churn the earlier audit listed is all merged.
- **Rust:** no (the earlier audit's verdict stands).

---

## Checked, no finding

- **Release flags:** `CMAKE_BUILD_TYPE=Release` on every preset, including `linux-floor-x64-release` and `windows-x64-package`. Linux packages split debug info out (`packaging/linux/make-packages.sh:83-84`). MSVC keeps `/OPT:REF /OPT:ICF` when `/DEBUG` is on (`CMakeLists.txt:37-38`).
- **`-D_GLIBCXX_ASSERTIONS`:** on only for the Ubuntu CI build (`linux.yml:101`), never in packages. That is right.
- **vcpkg:** both triplets are release-only and static, with the dynamic CRT. libass has asm on x64 and arm64. LuaJIT's JIT is on in packages.
- **Static initialisers:** about 51 namespace-scope objects with dynamic init in `src/` (small `QString`, `QStringList` and `std::set` constants), plus the rcc resource registration. Negligible next to loading the Qt libraries.
- **Single-instance IPC** (`src/app/single_instance.cpp`): the first instance does a non-blocking `flock`/mutex and a `listen`. Only a second instance waits (`waitForConnected` up to 1 s, then a 50 ms retry loop). No polling once it runs, except the 1 s `reclaim` timer when it started alone.
- **`show_in_folder`:** async D-Bus on Linux. On Windows, `SHOpenFolderAndSelectItems` runs synchronously on user action, which is acceptable.
- **minisign:** the update checker verifies only the small manifest (`update_checker.cpp:559`). Plugin and marketplace verification is per install. Not hot.
- **Hang watchdog:** a 1 s GUI heartbeat plus one watcher thread. Negligible.
- **Binary size:** not measurable without a build. The beta.6 packages are 121 MB (Windows setup) to 200 MB (Linux tar.gz); the harness should record the stripped `hikarisub` size per build.

## Pointers for other areas (not scored here)

- **Automation:** opening the Automation menu runs `startChecks` (`automation_shell.cpp:1056-1064`). That encodes a full-document `MacroSnapshot` once per checkable script (`lua_script_host.cpp:229-233`). Each check also flushes the LuaJIT trace cache (`lua_helper.cpp:2597`), so the next macro run warms the JIT again. Documents past `kMaxPayload` (64 MiB, `helper_protocol.h:15`) refuse the check silently.
- **Documents:** autosave copies the whole `core::Document` and encodes it on the GUI thread every `autosave.intervalSeconds` (default 20) while dirty (`application.cpp:4504-4521`). `DocumentSession` keeps the source bytes (`document().source().bytes`, used by `application_encodings.cpp:30`) next to the model. That is data held twice.
- **API:** the `linesGet` scan in XCUT-7.
- **Audio:** the spectrum makes threads per fill (XCUT-6).

---

## Harness for #1671

### Shape

Add one module, `hikari_perf_app`. It drives the real app the way `tests/modules/startup.cpp` does: `hikari::app::run(argc, argv, StartupMode::ExitAfterWindowCreated)` already stops once the window is created. Extend `tests/support/perf` with two things:

1. **A fresh-process sample mode.** `perf::runFresh(name, samples = 20, command)` starts the binary N times and reads a timestamp file each run writes. It reports p50, p95 and max with no warmup minimum. That matches the contract's C/W rule, which `perf::run` can't do today.
2. **Memory per sample.** XCUT-13's `processMemory` gives RSS, peak and PSS (Linux) or private bytes (Windows). Write them into the same report.

Instrument from inside the app with environment-gated probes (`HIKARISUB_PERF_TRACE=<file>`), the way `HIKARISUB_HANG_WATCHDOG_MS` works. Each probe appends one line, `<event> <steady-clock ns>`, with no formatting cost when unset. Events: `process_start` (the first line of `main`), `qguiapp_ready`, `engine_loaded`, `first_frame` (the existing `frameSwapped` hook at `composition.cpp:385-403`, which already computes `startupMs`), `open_staged`, `grid_first_paint`, `key_in`, `frame_swapped`.

### Workloads and fixtures

| Endpoint (contract) | Workload | Fixture | Metric | Where it runs |
| --- | --- | --- | --- | --- |
| Startup C / W | `hikari_perf_app --startup`: 20 fresh processes, empty user folder (C: drop caches with `echo 3 > /proc/sys/vm/drop_caches` on a bound host only; W: second run) | none | `process_start` → `first_frame` p95; `VmHWM` | bound host; CI as an observation |
| Startup, field | PostHog `app_started.startup_time` bucket (`analytics.cpp:776,868-875`: <250 ms … ≥60 s) | real users | bucket share per release | already shipping |
| G open by file size | open generated scripts at 1k, 10k, 50k, 200k lines (the `core_perf.cpp` generator plus heavy tags and `\k` karaoke for #1664), and the real `tests/fixtures/import/srv3/golden/sample2.ass` (376 KB) | generated + real | `open_staged` and `grid_first_paint` from the moment the file is handed over; per stage per #1664; PSS after | bound host |
| E keystroke | QtTest-driven (`tests/ui` style): type 200 characters into the edit box on the 50k document; G with 10,000-character lines for E | generated; a Japanese, Arabic and Thai line set from `spelling_perf.cpp`'s word lists | `key_in` → next `frame_swapped` whose grid row shows the text (a diagnostic, since the contract needs presentation traces to claim a pass) | bound host |
| V step / seek | `FfmsIndexedSource::frame` × 1,000 steps and 200 seeded seeks | `hikari_media_fixture` can only make MPEG-4 Part 2 or FFV1 at 320×240 (`media_fixture.cpp:28,238-252`), and the vcpkg FFmpeg has no H.264 encoder (`vcpkg.json:7-17`). Add a size option for 1080p MPEG-4 now; fetch a pinned 10-minute 1080p H.264 CFR + VFR pair by SHA-256 the way `cmake/HikariDictionaries.cmake` fetches dictionaries | step p95; seek p95 W and M | bound host |
| Playback frame time | play 60 s of the V fixture with the `perf.subtitles` heavy script loaded | V + the `subtitle_perf.cpp` heavy script | `frame_swapped` interval p95 and p99; dropped frames from `PlaybackPipeline`; `QSG_RENDER_TIMING=1` as a diagnostic | bound host |
| A zoom | waveform and spectrum zoom sequence | `hikari_media_fixture … longaudio` (one hour) | complete-viewport time W / M | bound host |
| Memory | the contract's 5 + 30 open/edit/zoom/close cycles | G + V + A | PSS (Linux) or private bytes (Windows) per cycle; the fitted growth; `heaptrack --record-only` peak and the top allocators for one cycle on Linux | bound host |
| Allocations per op | `heaptrack` around `perf.core`, `perf.ui`, the new `perf.api` | as in each binary | allocations per operation | CI-able |

### Running it

- Add `perf.subtitles` and `perf.spelling` to `tools/perf/run-observations.sh`.
- Run the `*-perf` presets in a nightly workflow on `ubuntu-26.04` and `windows-2025`. Upload the JSON reports as artifacts and label them "observation".
- Fail a nightly only on a large swing (for example a p95 more than 25 % worse than the previous run's on the same runner image). GitHub runners are too noisy for the contract's thresholds.
- Take the beta.7 baseline on sapphire and ruby with the host idle, per `docs/perf/README.md`. Inventory sapphire again first: its record says Qt 6.11.2.
- `reference-hosts.json` stays empty until calibration exists, as the docs say.

---

## Rust toolchain state (re-checked)

- **Rust in the tree:** only `tools/crash/dwarf_reduce` (`Cargo.toml`, `Cargo.lock`, `src/main.rs`, `tests/symcache.rs`). `release.yml:317,521` builds and tests it. No app code is Rust. There is no Corrosion, no cxx, no `cargo` call in CMake, no `cargo-deny` and no fuzzing.
- **#1311** is Future with no milestone (owner, 2026-12-01). Q775–Q797 stand. Q793's "beta.7: framing, then JSON and minisign" is therefore not scheduled.
- **The earlier collision list (`rust-migration-audit.md` §7), against today:**

| Old collision | State now |
| --- | --- |
| #1214, #1229, #1213, #1215, #1216, #1238, #1297, #1161, #1273, #1222, #1223, #1227, #1230, #1231, #1239, #1218 | all CLOSED (beta.6) |
| PRs #1272, #1275, #1277, #1280, #1284, #1285, #1308, #1309, #1292, #1310 | all MERGED |
| #1301 (#1294 fix), branches `w9-pm-1216`, `w9-pm-1216b` | #1216 closed; those branches no longer appear as open PRs |
| Helper framing, `src/json`, `src/minisign` "free now" | still free: since 2026-11-18, 0 commits to `helper_protocol.cpp`, `helper_endpoint.cpp` and `helper_host.cpp`; 0 to `src/minisign`; 1 to `src/json` (`f841bbf8f`, 11-25) |
| Media helper "free now" | still free: 0 commits since 11-18 |

- **New collisions** (open in beta.8, beta.9 or rc.1):
  - #1664: open path, file reader, encoding.
  - #859 (.hss): codec.
  - #1562: source control (`git_reader`, the VCS API).
  - #1572 and #1660: MKV mux and fonts; media helper commands and attachments.
  - #1623 and #1626: node CPU work.
  - #1668: accounts; settings sync.
  - #1526 / PR #1530: triplets and the ABI hash.
  - #1655: arm64 and macOS presets and triplets.

---

## Area map

| Module | Files read | Covered by |
| --- | --- | --- |
| Build: `CMakeLists.txt`, `CMakePresets.json`, `cmake/*.cmake` (16 + `provision/`, `manifest/`), `triplets/` (2), `ports/` (libass, luajit, hikari-ffms2 skimmed), `vcpkg.json` | about 24 | XCUT-5, checked list |
| CI: `.github/workflows/*.yml` (9) | 5 grepped in depth | XCUT-2, XCUT-5 |
| Packaging: `packaging/linux` (`make-packages.sh`, `nfpm.yaml.in`, `PKGBUILD.in`, `AppRun`, `.desktop.in`) | 5 | XCUT-9, XCUT-1 |
| Allocator and startup: `src/app/main.cpp`, `composition.cpp`, `qt_workarounds.cpp`, `hang_watchdog.cpp`, `single_instance.cpp`, `analytics.cpp` (bucket) | 6 | XCUT-1, 3, 9, checked list |
| Threading: all 40 `std::thread`/`jthread`/`QThread` sites under `src/` | 40 sites, 6 read in depth | XCUT-6, XCUT-10 |
| Logging: 16 `Q_LOGGING_CATEGORY` sites, `log_controller.cpp`, `crash_reports.cpp`, `crash_report.cpp`, `libass_renderer.cpp` (log hook) | 4 + greps | XCUT-11 |
| Backends (this area's share of 77 files in `src/backends`): `text_encoding`, `legacy_text_file`, `posix_file_reader`, `win_file_reader`, `posix_file_port`, `win_file_port`, `posix_platform_files`, `win_platform_files`, `process_metrics`, `sandbox_linux`, `sandbox_windows`, `show_in_folder`, `helper_protocol`, `helper_host`, `helper_endpoint` (part), `lua_script_host` (check path) | 16 | XCUT-4, 8, 10, 13, 14 |
| `src/helpers`: `media` (`media_helper.cpp`, `frame_batch.*`), `lua` (`lua_helper.cpp` check path, `lua_host_cache.h`, `lua_native.cpp` regex), `plugin` (`plugin_helper.cpp` JSON use), `confine` (not read) | 7 of 28 | XCUT-4, 6, pointers |
| `src/json` (2), `src/regex` (2), `src/minisign` (2) | 6 | XCUT-7, XCUT-12, checked list |
| `src/api` (JSON use: `api.cpp`, `document_operations.cpp`, `schema.cpp`) | 3 of 33 | XCUT-7, XCUT-12 |
| `tests/perf` (6), `tests/support/perf` (3), `tests/support/media` (3), `tests/modules/startup.cpp`, `tools/perf` (3), `docs/perf` and `docs/performance.md` | 18 | XCUT-2, harness |
| Rust: `git ls-files`, `rust-migration-audit.md` §7, #1311 comments, today's issue and PR states | n/a | Rust section |

**Only skimmed:**
- `src/backends/sandbox_linux.cpp`: per-spawn landlock and seccomp; nothing hot found.
- `src/helpers/confine/confine.cpp`: not read.
- `src/backends/git_reader.cpp`, `harper_client.cpp`, `lsp_connection.cpp`, `icu_text.cpp`, `mecab_readings.cpp`, `desktop_handoff.cpp`, `user_alone_*`: line counts and process-spawn greps only.
- `src/helpers/lua/kara_templater.cpp`, `lua_nodes.cpp`, `AutomationLPeg.c`, `src/helpers/plugin/plugin_state.cpp`: not read. These belong with the automation area.
- `src/plugins/*` JSON parse sites: grepped only.
- `cmake/provision/Qt.cmake` and `Vcpkg.cmake`: grepped for flags only.

## Top 5

1. **XCUT-2:** there is no harness for startup, open, keystroke, playback or memory, and CI never runs `perf`. Every other #1671 finding waits on it.
2. **XCUT-1:** the shipped Linux app keeps freed memory in glibc arenas; only the tests cap them (#1055).
3. **XCUT-3:** the Qt 6.12.0 workaround turns off batch roots app-wide. It is a per-frame cost that a user can A/B with two environment variables.
4. **XCUT-4:** helper frames are copied 4+ times on the app's event-loop thread, and the decode buffer keeps a whole burst.
5. **XCUT-6:** about 25 hand-made thread sites and two fan-outs that each take every core. A `TaskPool` module would concentrate the fix.

## Rust verdict for the area

Not now. Nothing in this area is slow because it is C++.

- The costs are interface copies (XCUT-4, XCUT-7), thread ownership (XCUT-6, XCUT-10), allocator policy (XCUT-1) and build flags (XCUT-5). A port would carry each of them over unless it is fixed first.
- The helper framing is the right first Rust module when #1311 is scheduled: Qt-free, untrusted bytes, a trivial byte oracle, and still free of collisions. Fix its copies in C++ first, so the oracle pins the better behaviour.
- JSON comes next, after XCUT-7's interface change.
- minisign has a security case, not a speed case.
- The file ports, sandbox, regex wrapper and encodings stay C++ for now.
