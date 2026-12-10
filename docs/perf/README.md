# Performance hosts and observations

This folder holds evidence for [H3 #126](https://github.com/altqx/hikari/issues/126) under the [performance contract](../performance.md).

- `hosts/<hostname>.md` and `.json`: a bound host's inventory, written by `tools/perf/host-inventory.sh`. It records CPU, cores and threads, RAM, storage, GPU and driver, displays, OS and kernel, compositor and session, graphics and audio backends and devices, power profile and governor, and the pinned build (git revision, compiler, Qt, FFmpeg, FFMS2, libass, PortAudio, the harness fingerprint). It also compares the host with the accepted reference class.
- `observations/<date>/`: one folder per run from `tools/perf/run-observations.sh`. `raw/` holds the harness reports and stdout, the contention samples (load average, CPU pressure, the busiest other processes every ~2 s), and the binary hashes. `summary.md`/`summary.json` come from `tools/perf/summarize-observations.py`.

## Bound hosts

| Platform | Host | Bound | Calibration |
| --- | --- | --- | --- |
| Linux | [sapphire](hosts/sapphire.md) (Ryzen 5 5600, GTX 1070 Ti, Hyprland/Wayland, PipeWire) | 2026-10-04, by the maintainer's decision on #126 | **Uncalibrated.** There are no presentation traces and no A/V loopback capture. Results are observations. |
| Windows | [ruby](hosts/ruby.md) (Ryzen 5 5600, GTX 1070 Ti, Windows 11 Pro 26H2, WASAPI) | 2026-10-16, by the owner's decision on #126 (decision 60) | **Uncalibrated.** There is no Windows perf harness build, no presentation traces and no A/V loopback capture. Results are observations. |

sapphire exceeds the accepted reference class: 6 physical cores rather than 4, 31 GiB RAM rather than 8 GiB, and a discrete GPU rather than integrated graphics. The decision binds it anyway. ruby is the same class of machine (6 cores, 32 GiB, a discrete GPU, a 144 Hz primary display) and is bound on the same terms. A result there cannot show that a lower-class machine meets a gate.

The harness reports `calibrated: true` only for a fingerprint listed in `tests/perf/reference-hosts.json`. That list stays empty: binding records the host, while calibration needs measurement tooling that does not exist yet.

## 2026-10-04 observations

[Summary](observations/2026-10-04/summary.md). Two runs were taken. Both are **contaminated** under the rule below:

- run1: concurrent agent builds, at a load average of 6.4.
- run2: the idle Winix VM and agent-launched application instances, at a load average of 1.2–1.9 with others' median CPU at 29–33 %.

The binaries were copied from the shared build tree, with their hashes in `raw/*-run.json`. `hikari_core_perf` was built at 11:51 and `hikari_ui_perf` at 12:10. Their measured sources (`tests/perf`, `tests/support/perf`, ASS load, frame timeline, Grid model and paint) are identical at `c8db96c4`. A clean run needs the host idle, with no builds, no Winix VM and no other agents.

## 2026-12-08 beta.7 baseline (sapphire)

[Summary](observations/2026-12-08/summary.md). This is the beta.7 "before" for the PERF cards ([#1675](https://github.com/altqx/hikari/issues/1675)). It's one run, `beta7-sapphire`, taken in a quiet window with every pack's builds and tests held.

- **Build:** main `a0950612e` (Qt 6.12.1 SDK, vcpkg tree `26c30d9d3`, GCC 16.2.1, Release). The perf harness adds two commits on top: the summary changes and `--quit-samples`. `hikarisub` is main's.
- **Setup:** offscreen (`QT_QPA_PLATFORM=offscreen` under vx11), in a capped unit (4 GiB), with the governors at `performance` and no pinning.
- **Contaminated:** every workload. The start gate passed at a 1-minute load average of 1.40, with no builds, VM or shader replay running. But the agents' own CPU kept the average at 1.7–2.5, and other processes peaked at 127–348 % of a core (opencode, claude, t3, Discord). The numbers are observations, not budget results.
- **Startup is warm:** the host had been up for 22 hours, so the page cache was warm. `app.startup.cold` needs the page cache dropped (`--drop-caches`, root) and was not measured. Only `app.startup.warm` and `app.startup.new_user_folder` are here.
- **`app.quit.unreachable_runtime`:** 0 of 3 starts hung. [#1758](https://github.com/altqx/hikari/pull/1758) fixed [#1717](https://github.com/altqx/hikari/issues/1717) before this build, while a 12-05 build hung in 20 of 20 starts ([evidence](https://github.com/altqx/hikari/issues/1717#issuecomment-7506840419)). The check stays as a regression guard; it is not a "before" number. Observation runs pass `--quit-samples 3`, because the check reports a count, not a distribution.
- **Observation-only workloads:** `core.edit_session.history.*` and `app.memory_cycle.G_V` report only their readings (heap or resident MiB after N commits; growth and slope). The summary lists them under "One-shot readings", not as latency rows.
- **Not run:** `perf.video` and `perf.keyframes`, which their pack measures in its own slice. The ruby (Windows) baseline gets its own lease.

## Rules the scripts apply

- Repetitions follow the contract: five runs, at least 1,000 timed operations, 10 s warmup for W, and nearest-rank p95/p99/max per run, never pooled. The harness enforces the minimums.
- Every run records the load average and the other processes' CPU. It is **contaminated** when the 1-minute load average exceeds 1.5 at its start, or other processes use more than a median 25 % or a peak 100 % of a core while it runs. A contaminated run is still kept, and is labelled as contaminated.
- "Other processes" means processes outside the workload's own process tree: the app a workload launches and the app's helpers (such as `hikari-media-helper`) don't count. Runs recorded before 2026-12-10 excluded only the workload's own pid, so the app's children counted as contamination in them.
- A workload that measures only part of an endpoint can make the endpoint **inconclusive**, or **fail** when the part alone exceeds the bound on a clean run. It never makes the endpoint pass.
- Recorded files name no user, checkout or font folder. `tools/perf/portable-paths.sh` rewrites the source tree to `<worktree>`, the SDK root to `<sdk>`, a font folder under `~/.local/share/fonts` to `<folder>` and the home directory to `~`.
- Large raw traces stay out of git. Today's raw files are a few hundred kilobytes.

## Workloads

| Test | Binary | Workloads |
| --- | --- | --- |
| `perf.core` | `hikari_core_perf` | `core.ass_load.50k_lines`, `core.edit_session.commit.50k` (one Line's text edited and committed through `EditSession`; a new history every 50 commits, untimed, because each step holds a whole Document), `core.edit_session.history.50k` (resident MiB after 100 commits; `--history-commits 500` on a host with the memory for it), `core.frame_lookup.ntsc.x1000` |
| `perf.ui` | `hikari_ui_perf` | `ui.grid_paint.50k_lines.1280x720`, the two `ui.grid_filter.*` toggles, `ui.grid_model.commit_one_line.50k` (`ShellController::refresh` + `setDraft` + `setSelection` after one commit, the commit itself untimed), `ui.editor.keystroke.{5k,50k,200k}` (one `LineEditorController::textEdited`, then a read of every editor property as LineInspector's bindings do; no QML engine, so a component number, not keystroke to frame; observations `documentLinesCallsPerKeystroke` and `keystrokesPerCommit`) |
| `perf.subtitles` | `hikari_subtitle_perf` | `subtitles.heavy.*` |
| `perf.spelling` | `hikari_spelling_perf` | dictionary load, start, first and cached passes |
| `perf.shell` | `hikari_perf_shell` | the app's Application and Main.qml in one process, timed by existing signals (`LineGrid::painted`, `frameSwapped`): `app.open.{1k,10k,50k,200k}` (generated mixed scripts; open → Grid painted → frame swapped, 20 samples each), `app.editor.keystroke.50k` (one key into the edit box → the queued refresh → the next frame) and `app.live_edit.keystroke.20k` (karaoke with the `cfr.mkv` fixture; one character through `LineEditorController::textEdited`, as the edit box sends it, because the karaoke layout shows another editor), `app.memory_cycle.G_V` (5 priming + 30 cycles of open, video, 10 keys, commit, close, 5 s rest; PSS or private bytes per cycle, growth and the fitted slope of the last ten), `app.tab_switch.50k` (two generated 50k tabs with `--undo-steps` one-line commits each, 20 by default and recorded in the report; 2 priming switches, then `--tab-switches N` timed `selectTab` → Grid painted → frame swapped, 20 by default; private MiB every 20 switches and the growth per switch), `app.overlay_drag.{position,scale}.{1000,125}hz` (G plus a sign Line over the 1080p `slowseek.mkv` fixture at 1536×768; the handle is pressed and dragged once round a 150 px circle, for 0.5 s at 1000 Hz and 2 s at 125 Hz, with moves sent from another thread through `QWindowSystemInterface`'s asynchronous queue so they back up as a device's do; per run the presented-frame interval p95/p99 from the last frame before the drag to idle, so a stall while moves back up counts as one long interval, and moves delivered per frame, overlay updates per delivered move (1 means no move is coalesced), queue delay p95 and release-to-idle). `--only open,editor,live,tabs,overlay,memory` runs some |
| `perf.app` | `hikari_perf_app` | `app.startup.warm` (one user folder, primed once), `app.startup.new_user_folder` (a new user folder per start; `app.startup.cold` with `--drop-caches`), `app.quit.unreachable_runtime` (Linux: an empty `XDG_RUNTIME_DIR`; its Failed column counts the starts that did not quit within 20 s, [#1717](https://github.com/altqx/hikari/issues/1717), and does not fail the test; `--quit-samples N` sets its count, 20 by default and 3 in `run-observations.sh`, because it reports a count, not a distribution) |

`perf.app.rs` runs the same three workloads through the Rust runner, `hikari-perf-app` (`rust/crates/perf`, built with the tests). Both run side by side until a baseline shows the same numbers; then the C++ runner goes (Q1078).

`perf.app` starts the real `hikarisub` 20 times per workload, the contract's C/W rule, through `perf::runFresh` (`tests/support/perf/fresh_run.h`). Each start gets its own user and cache folders, and a private `XDG_RUNTIME_DIR` that links everything in the real one except HikariSub's single-instance files, so a running HikariSub never takes the launch while Wayland, PipeWire and the session bus stay reachable. It runs offscreen unless `QT_QPA_PLATFORM` says otherwise; run it inside `vx11` for xcb.

### Trace probes

With `HIKARISUB_PERF_TRACE=<file>` set, the app appends one line per event, `<event> <steady-clock ns>[ key=value ...]`. Unset, a probe costs one branch. `HIKARISUB_PERF_QUIT_AFTER=<event>` makes the app quit once that event is written.

| Event | Where |
| --- | --- |
| `spawn` | written by the C++ runner right before it starts the process |
| `spawn.wall` | written by the Rust runner right before it starts the process, in wall-clock ns; with `process_start`'s `wall=` it becomes `spawn` on the app's steady clock, which a Rust process can't read without `unsafe` |
| `process_start` | first line of `main`, with `wall=<system-clock ns>` |
| `qguiapp_ready` | the `QGuiApplication` exists |
| `window_complete` | the main window finished incubating |
| `first_frame` | the main window's first `frameSwapped` |
| `arrangement_settled` | the main window's saved layout is restored and its panels placed; since #1685 this comes before `first_frame` |
| `memory.first_frame` | `rss=`, `peak=` and `private=` bytes right after it (Linux: `VmRSS`, `VmHWM`, PSS from `smaps_rollup`; Windows: working set, peak working set, private bytes) |

`first_frame` is a frame callback, not a native presentation trace, so startup results stay observations even on a bound host.

## Running

```sh
tools/perf/host-inventory.sh                       # writes docs/perf/hosts/<hostname>.{md,json}
tools/perf/run-observations.sh --label run1 --diagnostics   # --only perf.core,perf.app runs some
tools/perf/summarize-observations.py docs/perf/observations/<date> --host-inventory docs/perf/hosts/<hostname>.json
```

`--shell-only tabs,overlay` passes `--only` to `perf.shell`. Both scripts default to `out/build/ubuntu-x64-release`; pass `--build-dir` for another tree. Stop builds and other heavy work first, and keep the machine on AC power with the recorded power profile. `--wait-idle SECONDS` holds the run until load1 < 1.5 with no `fossilize_replay` running, and exits 3 if the host is still busy at the limit. The wait goes into `environment.txt` and the summary.

## Nightly

`.github/workflows/perf-nightly.yml` runs on main at 19:23 UTC on a GitHub-hosted `ubuntu-26.04` runner. It builds only the perf targets, then runs `run-observations.sh` (the default set, after waiting up to 300 s for the build's load to settle; with `--run-if-busy` it runs anyway when it hasn't), `summarize-observations.py` and `tools/perf/compare-nightly.py`. The runner isn't a bound host, so its numbers are observations. The bound hosts keep their own baselines above.

- **Fails only on wall time:** a step named "p95 over 1.25× baseline" fails when a clean night's p95 for a workload is more than 1.25× the median of the last 7 clean nights on the same runner CPU model, and at least 5 µs more (Q1040).
- **Observe-only** until a workload has 3 clean nights on that CPU model: after the first nights, after a history cache miss, or on a new runner CPU. A contaminated night is reported but never fails.
- **Keys:** benchmarks are compared by the median of their per-run p95s. Fresh-process workloads use their main span's p95 and need at least 20 samples. Both are keyed by binary and workload (`perf.app:app.startup.warm`, `perf.app.rs:app.startup.warm`).
- **History:** one JSON line per night (date, commit, run, runner CPU, p95 and contamination per workload), the last 60 nights, kept in the actions cache `perf-nightly-history-*`. A regressed night goes into the history too, so a lasting regression turns into the baseline after about four nights.
- **Output:** the job summary starts with the verdict, then a line with each runner CPU model's nights and how many workloads already have 3 clean nights on it. A failure names the workload, tonight's p95, the baseline median and the ratio. Below that is a table with each workload's raw numbers. The raw results and the history are uploaded as an artifact for 30 days.

`tests/tools/perf_nightly_tests.py` (`ctest -R tools.perf-nightly`) covers the comparison.

## Callgrind gate

`.github/workflows/perf-gate.yml` runs on each pull request and each main push that touches `rust/`, `rust-toolchain.toml`, the workflow or its summary script (Q1040). It counts the instructions of the Qt-free Rust crates under Callgrind with [gungraun](https://github.com/gungraun/gungraun) on a hosted `ubuntu-26.04` runner.

- **Benchmarks:** `rust/bench` is its own workspace with its own `Cargo.lock`, like `rust/fuzz`, so gungraun stays out of `rust/Cargo.lock`. Its `benches/callgrind.rs` covers:
  - ASS load and encode (plain and renderer) of the 50,000-Line Mixed script, the same bytes as `tests/support/perf/generated_scripts.cpp`;
  - parsing a 120,000-frame Aegisub keyframe file;
  - decoding 10,000 helper frames.
- **Base and change:** the change's `rust/bench` is copied into its parent commit's tree and run there with `--save-baseline=base`. Then it runs on the change with `--baseline=base --callgrind-limits='ir=3%'`, and a benchmark over +3 % instructions fails the step "Instructions over +3 %". If the benchmarks don't build on the parent (an API change), the run is observe-only and says so.
- **Pinned versions:** `rust/bench/Cargo.lock` pins gungraun. The job installs `gungraun-runner` at the same version with `cargo install --locked`, caches it by that version, and checks that the two match.
- **Checks:** `rust.bench-deny` (`ctest -R rust.bench-deny`) runs cargo-deny's licences, bans and sources checks on the bench lock. Its one exception is a second `syn` for derive_more-impl. `tools.callgrind-summary` covers the job summary.
- **Local runs:** valgrind isn't installed on the hosts. Run the bench binary in a container (`podman run --memory=4g`, with valgrind inside) and set `GUNGRAUN_WORKSPACE_ROOT`. Inside a container, `setarch` can't turn off address-space randomisation, so local runs also need `GUNGRAUN_ALLOW_ASLR=yes`.

## Heap gate

`.github/workflows/perf-heap.yml` ("Heap peak (+10 % fails)") runs on pull requests that touch the non-UI sources, `rust/`, the perf sources and fixtures, the build files or the workflow (Q1040). It runs each workload under heaptrack on a hosted `ubuntu-26.04` runner and gates each workload's own peak from the `--heap-pass` counting allocator (#1822). A run takes 40–85 minutes, mostly provisioning and the base build.

- **Workloads:** `tools/perf/heap-pass.sh` runs each one as its own process with `--heap-pass --only NAME`:
  - `hikari_core_perf`: `core.ass_load.50k_lines`, `core.ass_save.50k_lines`, `core.ass_save.renderer.tlmode.50k_lines`, `core.edit_session.commit.50k` (200 commits, 4 sessions of 50), `core.edit_session.history.50k` (100 commits);
  - `hikari_spelling_perf`: `spelling.load.{en,ko,pl,ta}_TEST`.

  `--heap-pass` runs a fixed operation count with no warmup (20 by default, 200 for `core.edit_session.commit.50k`, 100 for `core.edit_session.history.50k`), so the peak doesn't depend on timing. The counting allocator resets its peak to the current live bytes after setup, so save, commit and history report their own peaks instead of the 50,000-line load's; on Linux glibc it interposes the `malloc` family and forwards via `RTLD_NEXT`, covering C++, Rust and C allocations while heaptrack still records the whole-process `.zst` profile (`heaptrack-peaks.tsv`). The gate runs on Linux only; on Windows the counter replaces only `operator new`/`delete` (so it misses the Rust heap and marks its readings as `cpp-only`), and under ASan/TSan/MSan or non-glibc Unix the counter is disabled. The threaded spelling workloads and the `*_fonts` pair stay out.
- **Base and change:** the job checks out the parent commit with the change's `tests/perf`, `tests/support/perf` and `tests/fixtures/spelling`, builds the two binaries and records the base peaks. Then it checks out the change and rebuilds in the same build folder. A workload fails when its peak is over 1.10× the base and at least 64 KiB higher. If the perf sources don't build or run on the parent, the summary's first line says the run is observe-only.
- **Checks:** `tools.heap-compare` covers the summary, the threshold and report peak extraction. `perf.heap-counter-exports` checks that `hikari_core_perf`, `hikari_spelling_perf` and `hikari_perf_harness_tests` export the interposed allocator symbols in `.dynsym` (so linker flags like `--exclude-libs,ALL` cannot silently hide them from `libstdc++`). `PerfHarness.HeapPassRunsAFixedCountWithoutWarmupOrMinimums`, `PerfHarness.OnlyPicksOneWorkloadByName`, `PerfHarness.HeapPeakResetsAfterSetup`, `PerfHarness.AlignedAllocReturnsToBaselineOnFree` and `PerfHarness.ReallocTracksGrowAndShrink` cover the flags and the allocator.
- **Local runs:** heaptrack isn't installed on the hosts. Run `tools/perf/heap-pass.sh BUILD_DIR OUT_DIR` in a container (`podman run --memory=4g`, with heaptrack inside).
