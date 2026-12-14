# Performance hosts and observations

This folder holds evidence for [H3 #126](https://github.com/altqx/hikari/issues/126) under the [performance contract](../performance.md).

- `hosts/<hostname>.md` and `.json`: a bound host's inventory, written by `tools/perf/host-inventory.sh`. It records CPU, cores and threads, RAM, storage, GPU and driver, displays, OS and kernel, compositor and session, graphics and audio backends and devices, power profile and governor, and the pinned build. It also compares the host with the accepted reference class.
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

## Workloads (Rust + GPUI, `0.1.0-beta.7`)

On `main`, the `v0.1.0-beta.7` Rust + GPUI rewrite ([ADR 0040](../adr/0040-the-app-is-rust-on-gpui.md), [#1886](https://github.com/altqx/hikari/issues/1886)) measures performance with two Rust/black-box layers tracked in [`docs/rewrite/perf.md`](../rewrite/perf.md):

- **Rust crate benchmarks (`benches/`):** `benches/Cargo.toml` is a standalone Cargo workspace (`hikari-bench`) with its own `benches/Cargo.lock` and `benches/deny.toml` so `gungraun` stays out of the root `Cargo.lock`. It provides `benches/benches/callgrind.rs` (used by both the Callgrind and DHAT gates) and the wall-clock runner `hikari-perf-rust` (`benches/src/perf_rust.rs`).
- **Black-box `hikarisub` harnesses (`tools/perf/blackbox-*.py`):** drive an unmodified `hikarisub` binary built with `cargo build --profile dist --bin hikarisub` (the shipped profile; owner 2026-12-14, earlier rows used `--release`) via CLI flags (`--no-single-instance`, `--quit-after-first-frame`), `HIKARISUB_PERF_TRACE`, `HIKARISUB_PERF_QUIT_AFTER`, and `HIKARISUB_PERF_COMMANDS` / `HIKARISUB_PERF_COMMAND_OUT`, emitting JSON reports for `tools/rewrite/generate_perf.py --apply-rust`:
  - `tools/perf/blackbox-app.py`: startup (`app.startup.warm`, `app.startup.new_user_folder`), clean/unreachable-runtime quit, file opens (`app.open.{1k,10k,50k,200k}`), tab switching, editor keystrokes, and memory cycles.
  - `tools/perf/blackbox-audio.py`, `blackbox-automation.py`, `blackbox-search-export.py`, `blackbox-video-playback.py`: subsystem black-box workloads against the same `dist` `hikarisub` binary.

### Trace probes (`hikarisub`)

With `HIKARISUB_PERF_TRACE=<file>` set, `hikarisub` (`src/app/src/main.rs`) appends one line per event, `<event> <steady-clock ns>[ key=value ...]`. Unset, a probe costs one branch. `HIKARISUB_PERF_QUIT_AFTER=first_frame` (or `--quit-after-first-frame`) makes the app quit once `first_frame` is written.

| Event | Where |
| --- | --- |
| `process_start` | start of `main`, with `wall=<system-clock ns>` |
| `first_frame` | first rendered frame, with `wall=<system-clock ns>` |
| `memory.first_frame` | `rss=`, `peak=`, `pss=`, and `anon=` bytes right after `first_frame` |
| `<command-id> start` / `end` | `HIKARISUB_PERF_COMMANDS` command dispatch timing |

`first_frame` is a frame callback, not a native presentation trace, so startup results stay observations even on a bound host.

### Historical Qt/C++ baseline harness (2026-10-04 / 2026-12-08)

The 2026-10-04 and 2026-12-08 observations above were collected from the pre-rewrite Qt/C++ binaries (`hikari_core_perf`, `hikari_ui_perf`, `hikari_subtitle_perf`, `hikari_spelling_perf`, `hikari_perf_shell`, `hikari_perf_app`) via `tools/perf/run-observations.sh` and `tools/perf/summarize-observations.py` (which still default to `out/build/ubuntu-x64-release` for historical reproducibility).

## Nightly

`.github/workflows/perf-nightly.yml` is currently paused on `main` while the `0.1.0-beta.7` GPUI rewrite finishes (`#1873` / `#1886`). Its comparison helper (`tools/perf/compare-nightly.py`) and rule (failing when a clean night's p95 exceeds 1.25× the median of the last 7 clean nights on the same runner CPU model and at least 5 µs more, Q1040) remain in place for when nightly wall-time tracking resumes.

## Callgrind gate

`.github/workflows/perf-gate.yml` ("Callgrind instructions (+3 % fails)") runs on each pull request and each `main` push that touches `rust-toolchain.toml`, `Cargo.toml`, `Cargo.lock`, `src/**`, `benches/**`, or the perf/parity scripts (Q1040). It counts instructions of the Rust crates under Callgrind with [gungraun](https://github.com/gungraun/gungraun) on a hosted `ubuntu-26.04` runner.

- **Benchmarks:** `benches/` (`benches/Cargo.toml`, `benches/Cargo.lock`, `benches/benches/callgrind.rs`) covers ASS load/encode, document session undo/redo, keyframe parsing, helper framing, grid, override tags, i18n, icon cache, motion data, shape, subtitle/export, tools, and visual-tools benchmarks.
- **Base and change:** the change's `benches/` is copied into its parent commit's tree and run there with `--save-baseline=base`. Then it runs on the change with `--baseline=base --callgrind-limits='ir=3%'`, and a benchmark over +3 % instructions fails the step. If the benchmarks don't build on the parent (an API change), the run is observe-only and says so.
- **Pinned versions:** `benches/Cargo.lock` pins `gungraun`. The job installs `gungraun-runner` at the same version with `cargo install --locked`, caches it by that version, and checks that the two match.
- **Checks:** `cargo deny` checks `benches/deny.toml` (licences, bans, and sources) separately from the root `deny.toml`. `tools/perf/callgrind-summary.py` formats the job summary.
- **Local runs:** valgrind isn't installed on the hosts. Run the bench binary in a container (`podman run --memory=4g`, with valgrind inside) and set `GUNGRAUN_WORKSPACE_ROOT`. Inside a container, `setarch` can't turn off address-space randomisation, so local runs also need `GUNGRAUN_ALLOW_ASLR=yes`.

## Heap gate

`.github/workflows/perf-heap.yml` ("DHAT heap peak (+10 % and 64 KiB fails)") runs on pull requests and `main` pushes that touch `rust-toolchain.toml`, `Cargo.toml`, `Cargo.lock`, `src/**`, `benches/**`, `tools/perf/dhat-peaks.py`, `tools/perf/heap-compare.py`, or the workflow (Q1040, `#1675`, `#1920`).

- **Base and change:** runs Valgrind DHAT (`AtTGmaxBytes`) over the Rust benchmarks in `benches/` on the parent commit's crates with the change's benches, then on the change. A benchmark fails when its peak exceeds 1.10× the parent's and is at least 64 KiB higher. If the benches don't build on the parent, the run is observe-only and says so.
- **Summary & comparison:** `tools/perf/dhat-peaks.py` extracts peaks from DHAT output and `tools/perf/heap-compare.py` enforces the threshold and writes the job summary.
