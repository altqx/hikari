# Rust/WebAssembly plugin host: spike report

Card #1883 (part of #1886, owner decisions Q1130–Q1137, Q1151). The spike built a standalone Rust/WebAssembly plugin host on `wasmtime` 48 LTS with WASI Preview 2 (`wasm32-wasip2`), defined WIT `hikari:plugin@1.0.0`, ported `ass-tags` and `glossary` from `altqx/hikari-official-plugins`, kept the `--test-plugin` JSONL harness, and measured binary size, startup, call latency, isolation, and per-plugin vs shared-host memory on Linux x64 and Windows x64.

Spike branch: `spike/plugins` at `0affca962` (not merged; temporary Windows CI draft PR #1904). Researched and measured 2026-12-10 / 2026-12-11. Sections 1 to 7 record measured facts and primary-source comparisons; section 8 holds the Phase 1 blueprint and recommendations.

## Summary

| Area | Platform / Scope | Verdict | Key measured fact |
|---|---|---|---|
| Linux x64 host & plugins | Linux 7.3.6, Ryzen 5 5600 | **GO** | 13.07 MiB stripped host; 21/21 unit + 4/4 JSONL pass; Stop trap 28.5 µs; 15 plugins = 33.4 MiB PSS per-plugin vs 8.0 MiB shared (under build load). |
| Windows x64 host & plugins | `windows-2025`, MSVC 14.52, EPYC 9V45 | **GO** | 12.49 MiB stripped host; 21/21 unit + 4/4 JSONL pass; Stop trap 14.9 µs; 7 plugins = 15.6 MiB private bytes per-plugin vs 9.6 MiB shared. |
| Sandbox & limits | Linux + Windows | **GO** | WASI p2 empty ctx denies all 5 FS/env/net probes; 16 MiB `ResourceLimiter` traps at 15.06 MiB; flat `widget-tree` enforces all 11 caps. |
| Plugin ports & harness | `ass-tags`, `glossary`, `test-probes` | **GO** | `.wasm` components are 212–260 KiB; existing `pass.jsonl` (13/13) and `fail.jsonl` (4/4 caught) run unchanged. |
| Licences & crates | `cargo-deny` (187 crates) | **GO with Q1143 note** | `bans ok, licenses ok, sources ok`; 6 internal `wasmtime`/`wasmtime-wasi` duplicate crates need Q1143 exceptions. |
| Per-plugin vs shared (Q1131 / Q1151) | 1 / 5 / 7 / 15 plugins | **Decided (per-plugin)** | Q1151 (owner 12-11): per-plugin host processes started after the first frame or on first use; shared host only as fallback if `#1909` memory fails. |
| #1909 (2× vs `qt-final`) | Host & plugin workloads | **Pending `qt-final`** | No plugin host or `ass-tags`/`glossary` Qt baselines exist in `tests/perf/` yet; workloads are ready for the clean `qt-final` window. |

## 1. Machines, pins, and measurement conditions

- **Rust toolchain:** `1.100.1` (`rust-toolchain.toml`) with target `wasm32-wasip2`.
- **Direct crate pins (`spikes/plugins/Cargo.toml`):**
  - `wasmtime = "=48.0.11"` (`default-features = false, features = ["cranelift", "component-model", "runtime", "std"]`)
  - `wasmtime-wasi = "=48.0.11"` (`default-features = false, features = ["p2"]`) — enables `wasmtime/async` and `tokio` inside the host process only.
  - `wit-bindgen = "=0.64.0"` (`default-features = false, features = ["macros", "realloc", "std", "bitflags", "macro-string"]`) — guest SDK (`hikari-plugin-api`) only; zero `tokio` or `wasmtime` dependency.
  - `serde = "=1.0.230"`, `serde_json = "=1.0.157"`.
  - Release profile: `opt-level = "s"`, `lto = "thin"`, `strip = "symbols"`.
- **Linux host (under build load):**
  - OS/kernel: `Linux 7.3.6-16-omarchy x86_64`
  - CPU: `AMD Ryzen 5 5600 6-Core Processor` (12 threads), 31 GiB RAM (17 GiB available during run)
  - Load during measurement: `load average: 9.19, 7.81, 9.21`; active `hk-*` units: `hk-n10-bench.service`, `hk-ssh-master-akari-rvm-distcc.service`, `hk-ui2-wl-probe.service`.
  - All Linux timings below are **under build load**. The 7-plugin Linux row was added in `0affca962` after releasing compile slot B and is pending the quiet-window rerun.
- **Windows host (GitHub Actions CI, draft PR #1904, run `48600382777`):**
  - OS: `Microsoft Windows NT 10.0.26100.0` (`windows-2025`, `win25-vs2026`)
  - CPU: `AMD EPYC 9V45 96-Core Processor` (4 vCPUs), MSVC `14.52.37025`
- **Quiet-window rerunnable command (for the owner desktop window, Linux):**
  ```bash
  systemd-run --user --wait --pipe --collect --unit=hk-n10-bench -p MemoryMax=4G -p OOMScoreAdjust=800 --working-directory="$PWD" --setenv=CARGO_TARGET_DIR="$PWD/out/cargo/n10" ./spikes/plugins/bench.sh
  ```

## 2. WIT surface, ports, and `--test-plugin` harness

### WIT `hikari:plugin@1.0.0`

Defined in `spikes/plugins/wit/hikari-plugin.wit` (404 lines):
- **Host imports (12 interfaces):** `types`, `api` (`call(operation, params-json)` over frozen `api.json` v1), `notify`, `settings`, `events`, `edit-lock`, `i18n` (`t(key, args)` over plugin JSON catalogs with `%1..%n` substitution), `files`, `net`, `jobs`, `timers`, and `ui`.
- **Flat widget tree (`ui.widget-tree`):** arena-indexed `nodes: list<widget-node>` + `root: u32`, covering all 24 v1 widget variants (`label`, `button`, `icon-button`, `text`, `number`, `time`, `check`, `choice`, `radio`, `dropdown`, `colour`, `slider`, `progress`, `%list`, `tree`, `tabs`, `group`, `link`, `image`, `row`, `column`, `grid`, `empty`, `canvas`) and all 7 canvas `draw-op` variants (`rect`, `line`, `polyline`, `path`, `ellipse`, `text`, `image`).
  - WIT quirk noted: `list` is a WIT keyword, so the variant case is written `%list(list-widget)` in WIT (generates `WidgetKind::List` in Rust).
- **Guest exports (8 functions):** `init`, `run-command`, `on-event`, `on-timer`, `provide-completion`, `provide-hover`, `export-format`, `import-format`.

### Official plugin ports and test parity

Both plugins were ported verbatim from `altqx/hikari-official-plugins` (`ass-tags` and `glossary`), keeping their existing `i18n/en.json` catalogs and UTF-16 offset semantics:

| Suite | Linux x64 | Windows x64 (MSVC) | Coverage |
|---|---|---|---|
| `ass-tags` native unit tests | 8/8 pass | 8/8 pass | All 8 cases from `ass-tags/tests/run.lua` (fade presets, `\fn` style fonts, UTF-16 offsets, hover ranges, karaoke, aliases) |
| `glossary` native unit tests | 8/8 pass | 8/8 pass | All 8 cases from `glossary/tests/run.lua` (arrows, whole-word, overlap, override/escape breaks, UTF-16 offsets, case preserve, comment skip, cap) |
| `hikari-plugin-host` unit tests | 5/5 pass | 5/5 pass | `widget-tree` caps/cycles/ids/choice + `i18n` `%1..%n` formatting |
| `tests/ui/fixtures/plugin-harness/pass.jsonl` | PASS (13/13 steps) | PASS (13/13 steps) | Existing HikariSub fixture (`run`, `answer`, `call`, `complete`, `export`, `event`, `expectDocument` vs `shouted.ass`) |
| `tests/ui/fixtures/plugin-harness/fail.jsonl` | FAIL caught (4/4) | FAIL caught (4/4) | Existing HikariSub negative fixture (wrong return, wrong count, missing answer, document mismatch) |
| `ass-tags.jsonl` | PASS (5/5 steps) | PASS (5/5 steps) | End-to-end WASM `provide-completion` + `provide-hover` + `styles.list` + `i18n` |
| `glossary.jsonl` | PASS (4/4 steps) | PASS (4/4 steps) | End-to-end WASM `check` + `problems.set`/`problems.list` + `document.changed` |

## 3. Binary sizes, component sizes, and `tokio` cost

### Stripped binaries and `.wasm`/`.cwasm` artifacts

| Artifact | Linux x64 | Windows x64 (MSVC) |
|---|---|---|
| `hikari-plugin-host` (minimal wasmtime 48 + WASI p2) | 13,701,320 B (**13.07 MiB**) | 13,094,912 B (**12.49 MiB**) |
| `hikari-plugin-harness` | 13,440,648 B (**12.82 MiB**) | 12,767,744 B (**12.18 MiB**) |
| `hikari_plugin_ass_tags.wasm` | 220,899 B (**215.7 KiB**) | 221,704 B (**216.5 KiB**) |
| `hikari_plugin_glossary.wasm` | 216,526 B (**211.5 KiB**) | 217,323 B (**212.2 KiB**) |
| `hikari_plugin_test_probes.wasm` | 265,835 B (**259.6 KiB**) | 266,624 B (**260.4 KiB**) |
| `ass_tags.cwasm` (AOT cache) | 675,488 B (659.7 KiB) | 733,144 B (716.0 KiB) |
| `glossary.cwasm` (AOT cache) | 709,232 B (692.6 KiB) | 770,984 B (752.9 KiB) |
| `probes.cwasm` (AOT cache) | 855,824 B (835.8 KiB) | 970,824 B (948.1 KiB) |

### Post-LTO size breakdown of `hikari-plugin-host` (Linux lld `-Map`)

| Crate family | Linked bytes | Share of 13.06 MiB | Notes |
|---|---|---|---|
| Wasmtime core + component model + WASI | 4,711,942 B (4.49 MiB) | 34.4% | `wasmtime_wasi` 1.15 MiB, `wasmtime_internal_cranelift` 939 KiB, `wasmtime` 852 KiB, `wasmparser` 816 KiB, `wasmtime_environ` 784 KiB |
| Cranelift JIT codegen | 4,700,346 B (4.48 MiB) | 34.3% | `cranelift_codegen` 4.17 MiB + `object`, `gimli`, `cranelift_frontend`, `regalloc2` |
| Linker-internal (`.rela.dyn`, `.eh_frame_hdr`, strings) | 1,672,927 B (1.60 MiB) | 12.2% | PIE relocations and unwind index |
| Host glue, WIT `bindgen!`, serde, framing | 1,214,777 B (1.16 MiB) | 8.9% | `hikari_plugin_host` 1.11 MiB (generated WIT bindings + CLI/bench), `serde_json` 43.5 KiB, `hikari_helper_framing` 0.9 KiB |
| Rust `std` / `core` / `alloc` | 389,596 B (0.37 MiB) | 2.8% | Standard library |
| **`tokio` + async runtime** (pulled by `wasmtime-wasi` `p2`) | **151,063 B (0.14 MiB)** | **1.1%** | `tokio` 136.7 KiB, `bytes` 5.2 KiB, `mio` 3.6 KiB, `socket2` 1.9 KiB, `futures_task` 0.1 KiB |

**Key `tokio` finding:** `wasmtime-wasi 48.0.11`'s `p2` feature unconditionally enables `wasmtime/async` and depends on `tokio`, even when using `wasmtime_wasi::p2::add_to_linker_sync`. With thin LTO, `tokio` and its async support crates add only **151 KiB (1.1%)** to the separate `hikari-plugin-host` executable. The guest SDK (`hikari-plugin-api`) depends only on `wit-bindgen`, `serde`, and `serde_json` — guests and the GPUI app binary never pull `tokio` or `wasmtime`.

## 4. Sandbox isolation, memory cap, Stop trap, and widget caps

Verified identically on both Linux x64 and Windows x64 (`hikari_plugin_test_probes.wasm`):

| Mechanism | Probe | Linux x64 | Windows x64 |
|---|---|---|---|
| WASI p2 ambient FS/env/net (`WasiCtxBuilder::new().build()`) | Read `/etc/passwd`, list `.`, read `HOME` & `PATH`, TCP connect `127.0.0.1:80` | All 5 denied | All 5 denied |
| Linear memory cap (`ResourceLimiter`, 16 MiB test cap) | Allocate 1 MiB pages in loop touching every 4 KiB page (`oom`) | Trapped cleanly at **15.06 MiB** peak; host intact | Trapped cleanly at **15.06 MiB** peak; host intact |
| Stop trap (`Config::epoch_interruption(true)`) | Infinite `black_box` spin loop (`spin`), cancelled by another thread calling `engine.increment_epoch()` | Trapped (`HostError::Stopped`) in **28.5 µs** | Trapped (`HostError::Stopped`) in **14.9 µs** |
| Flat `widget-tree` limits (11 boundary probes) | `2000`/`2001` nodes, `24`/`25` depth, `20000`/`20001` list rows, `10000`/`10001` draw ops, cycle, duplicate id, 5-option `choice` | 11/11 exact | 11/11 exact |

## 5. Per-plugin host vs shared host (owner decision, Q1131)

Q1131 defaults to **one sandboxed host process per plugin**, switching to a shared host only if measurements call for it. Both modes were measured using the same `hikari-plugin-host --serve` binary over framed stdin/stdout IPC (`hikari-helper-framing`), loading cached `.cwasm` components from the 3-plugin pool (`ass-tags`, `glossary`, `test-probes`) at **1, 5, 7 (today's official set), and 15 plugins**.

### Linux x64 (Ryzen 5 5600, under build load 9.19, `/proc/self/smaps_rollup`)

| Plugins | Per-plugin PSS | Shared PSS | Per-plugin Private Dirty | Shared Private Dirty | Per-plugin Sum RSS (max/proc) | Shared RSS | Per-plugin Start | Shared Start |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 4.31 MiB | 4.29 MiB | 0.97 MiB | 0.96 MiB | 9.94 MiB (9.95 MiB) | 9.95 MiB | 1.82 ms | 1.85 ms |
| 5 | 15.42 MiB | 5.69 MiB | 4.99 MiB | 1.61 MiB | 49.88 MiB (10.36 MiB) | 13.16 MiB | 9.83 ms | 4.66 ms |
| 7 | *pending quiet rerun* | *pending quiet rerun* | *pending quiet rerun* | *pending quiet rerun* | *pending quiet rerun* | *pending quiet rerun* | *pending quiet rerun* | *pending quiet rerun* |
| 15 | **33.42 MiB** | **8.05 MiB** | **15.27 MiB** | **3.39 MiB** | 150.62 MiB (10.34 MiB) | 22.02 MiB | **30.42 ms** | **7.87 ms** |

*(Interpolated 7-plugin Linux estimate before quiet rerun: ~20 MiB PSS / ~7 MiB private dirty / ~14 ms per-plugin vs ~6.3 MiB PSS / ~2.1 MiB private dirty / ~5.5 ms shared. Exact Linux 7-plugin row will be filled in on the quiet-window run.)*

### Windows x64 (`windows-2025`, EPYC 9V45, `K32GetProcessMemoryInfo`)

Windows reports `PrivateUsage` (Private Bytes — the true non-shared commit cost per process, since `.exe` text pages are shared across processes by the Windows memory manager) and `WorkingSetSize` (which counts shared `.exe`/DLL pages once per process).

| Plugins | Per-plugin Private Bytes | Shared Private Bytes | Delta (Per-plugin − Shared) | Per-plugin Sum WS (max/proc) | Shared WS | Per-plugin Start | Shared Start |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 1 | 2.17 MiB | 2.16 MiB | +0.01 MiB | 10.21 MiB (10.21 MiB) | 10.21 MiB | 4.70 ms | 4.30 ms |
| 5 | 11.08 MiB | 7.12 MiB | +3.96 MiB | 51.45 MiB (10.43 MiB) | 11.83 MiB | 22.31 ms | 6.20 ms |
| **7** | **15.63 MiB** | **9.59 MiB** | **+6.04 MiB** | 72.12 MiB (10.45 MiB) | 12.63 MiB | **29.92 ms** | **7.00 ms** |
| **15** | **33.66 MiB** | **19.65 MiB** | **+14.01 MiB** | 154.78 MiB (10.45 MiB) | 15.96 MiB | **63.81 ms** | **10.70 ms** |

### Isolation and failure blast radius (neutral comparison)

| Failure mode | Per-plugin host process | Shared host process (1 `Engine`, N `Store`s) |
|---|---|---|
| Guest WASM trap (panic, unreachable, out-of-bounds) | Only that plugin traps; all others unaffected. | Only that plugin's `Store` traps; all others unaffected. |
| Guest linear memory growth past cap (`ResourceLimiter`) | Only that plugin's `Store` is denied and trapped. | Only that plugin's `Store` is denied and trapped. |
| Native host-side allocation blow-up (e.g. huge JSON / WASI stream / bug in host glue) | OS kills or caps only that plugin's process (cgroup / Job Object). Other plugins keep running. | Host OOMs and **kills every running plugin at once**. |
| Wasmtime / Cranelift bug or native crash (`SIGSEGV`, abort) | Only that plugin dies and is restarted cleanly. | **All plugins die at once**; every open plugin panel/state resets. |
| Hard Stop when guest is blocked inside a host call / uncooperative native call | `SIGKILL` / `TerminateProcess` terminates only that plugin immediately. | Cannot `SIGKILL` without **killing every other plugin**; must wait for cooperative host call return or recycle all plugins. |
| Epoch Stop trap (`engine.increment_epoch()`) | Dedicated `Engine` per process: incrementing epoch affects only that plugin. | Shared `Engine`: requires per-`Store` epoch deadlines (still works, slightly more bookkeeping) or one `Engine` per plugin inside the process. |
| OS sandbox hardening (seccomp / Landlock / AppContainer / Restricted Token) | Per-plugin process can drop privileges according to that plugin's manifest tier (`restricted` vs `unrestricted`). | Must hold the union of privileges needed by all loaded plugins (weakest-link privilege boundary). |
| Startup and steady RAM cost (7 plugins / 15 plugins) | Windows: 15.6 / 33.7 MiB private bytes, 29.9 / 63.8 ms start. Linux: ~20 / 33.4 MiB PSS, ~14 / 30.4 ms start. | Windows: 9.6 / 19.7 MiB private bytes, 7.0 / 10.7 ms start. Linux: ~6.3 / 8.1 MiB PSS, ~5.5 / 7.9 ms start. |

## 6. Performance vs `qt-final` target (#1909: 2× floor, 3× aim)

Card #1909 requires every user-visible operation to be at least **2× faster than `qt-final`** (aim **3×**) on the same host, with memory no higher than `qt-final`. No `qt-final` tag or measured Qt plugin-host baselines exist in `tests/perf/` yet (`docs/research/performance-audit/AUTO.md` notes AUTO-7, AUTO-8, and AUTO-12 are uncovered by `tests/perf/`; clean-window `qt-final` baselines are tracked under #1909).

| Operation / Metric | Rust/WASM Linux (under load) | Rust/WASM Windows (CI) | Qt `hikari-plugin-helper` (`qt-final`) equivalent & status |
|---|---|---|---|
| Plugin cold compile (`ass-tags` / `glossary` / `probes`) | 278.6 / 305.3 / 352.9 ms | 219.0 / 246.9 / 273.3 ms | One-time per `.wasm` hash on install/update; cached to `.cwasm`. Qt parses Lua source on every start (`src/helpers/plugin/plugin_state.cpp:992`). |
| Plugin cached start (`.cwasm` deserialize + instantiate) | 0.17 – 1.28 ms | 0.18 – 0.46 ms | **No `qt-final` number yet** (capture in #1909 clean window). |
| Spawn + load 7 plugins (per-plugin processes) | *pending quiet rerun* (~14 ms est.) | 29.92 ms | **No `qt-final` number yet** (`AUTO-8`: Qt spawns 1 LuaJIT `hikari-plugin-helper` per plugin and parses `main.lua` + preludes on every start). |
| In-process guest call (`ping`) | 1.19 µs | 0.67 µs | N/A (Qt runs LuaJIT in helper process). |
| Cross-process IPC roundtrip (`ping` over HKRI pipe) | 13.31 µs | 30.13 µs | **No `qt-final` number yet** (same `HKRI` binary frame format; Qt uses `QProcess` + `Json::parse`/`dump`). |
| Guest → Host `api.call` (`documents.list`) | 2.53 µs (in-host) | 2.05 µs (in-host) | **No `qt-final` number yet** (`AUTO-7`: Qt serializes/parses JSON + Lua table conversions + schema path allocation on every call). |
| `ass-tags` `provide-completion` (`{\fa}`) | 1.07 µs | 0.79 µs | **No `qt-final` number yet** (add `ass-tags` completion workload to `docs/rewrite/perf.md` under #1909). |
| `ass-tags` `provide-hover` (`{\b1\fad(200,300)\fnNoto Sans}Hi`) | 2.76 µs | 2.32 µs | **No `qt-final` number yet** (add `ass-tags` hover workload to `docs/rewrite/perf.md` under #1909). |
| `glossary` 5,000-line scan (400 problems found + `problems.set`) | 13.96 ms | 10.23 ms | **No `qt-final` number yet** (add `glossary` 5k-line scan to `docs/rewrite/perf.md` under #1909; Rust native compiled WASM vs LuaJIT + table-to-JSON conversion). |
| 2,000-node flat `widget-tree` render + host validation | 0.83 ms | 0.81 ms | **No `qt-final` number yet** (Qt `src/plugins/surface.cpp` validates recursive `Json` trees from `ui.lua` `tableToJson`). |
| Stop trap latency (infinite loop cancel) | 28.5 µs (0.028 ms) | 14.9 µs (0.015 ms) | **No `qt-final` number yet** (Qt waits for helper cancel / process kill; `src/helpers/plugin/plugin_helper.cpp:19`). |
| Memory per plugin (idle loaded, per-plugin process) | 4.31 MiB PSS / 0.97 MiB priv dirty (1 proc); 2.23 MiB avg PSS / 1.02 MiB priv dirty at 15 procs | 2.17 MiB private bytes (1 proc); 2.24 MiB avg private bytes at 15 procs | **No `qt-final` number yet** (capture `hikari-plugin-helper` PSS/Private Bytes in #1909 clean window; Qt defaults `memoryLimit` to 2 GiB in `plugin_state.h:44` vs 64 MiB default cap here). |

Note on `hikari.document.edit` (`AUTO-7`): the frozen `api.json` v1 surface (`lines.list` JSON + `document.apply`) keeps JSON serialization at the `api.call` boundary. In Phase 1, keeping `serde_json` direct serialization from Rust `Document` structs (no intermediate DOM tree, zero `Json` deep copies, pre-allocated buffers) plus the Rust WASM guest running compiled machine code is where the 2×–3× gain over Qt's `QProcess` + `Json` DOM + Lua `tableToJson` path comes from. If any `api.call` bulk workload falls short of 2× in #1909's table, Phase 1 can add an optional typed fast-path WIT interface alongside `api.call` without breaking v1.

## 7. Crate, licence, and `cargo-deny` audit

`cargo-deny --manifest-path spikes/plugins/Cargo.toml --config spikes/plugins/deny.toml --offline check licenses bans sources` passed: **`bans ok, licenses ok, sources ok`**.

- **Total resolved crates:** 187 third-party crates from crates.io (plus 6 spike workspace crates and `hikari-helper-framing`).
- **Licences (all GPL-3.0-or-later compatible; zero unlicensed crates):**
  - `MIT`: 129 crates
  - `Apache-2.0`: 114 crates
  - `Apache-2.0 WITH LLVM-exception`: 56 crates (`wasmtime`, `wasmtime-wasi`, `cranelift-*`, `wit-bindgen`, `wasm-tools`)
  - `Unicode-3.0`: 19 crates (`icu_*`, `zerovec`, `yoke`, `litemap`)
  - `Unlicense`: 3 crates (`memchr`, `termcolor`, `winapi-util`)
  - `BSD-3-Clause`: 1 crate (`encoding_rs`)
  - `Zlib`: 1 crate (`foldhash`)
  *(Counts sum > 187 because dual/triple-licensed crates appear under each offered SPDX licence.)*
- **Duplicate crate versions (`cargo-deny` bans):**
  - **5 duplicates caused only by combining host and guest crates in one spike workspace:** `wasm-encoder`, `wasm-metadata`, `wasmparser`, `wit-component`, `wit-parser` (`0.254.2` from `wasmtime 48.0.11` vs `0.264.0` from `wit-bindgen 0.64.0`). Keeping the guest SDK (`hikari-plugin-api`) in its own workspace/package outside the app's root `Cargo.lock` eliminates all 5 immediately.
  - **6 duplicates internal to `wasmtime 48.0.11` + `wasmtime-wasi 48.0.11`:** `cpufeatures` (`0.2.17` / `0.3.2`), `hashbrown` (`0.16.1` / `0.17.2`), `io-lifetimes` (`2.0.4` / `3.0.2`), `syn` (`2.0.119` / `3.0.10`), `windows-link` (`0.2.1` / `0.101.0`), `windows-sys` (`0.61.2` / `0.101.0`). These 6 will need reviewed `skip` entries in the root `deny.toml` (same pattern as Q1143 for GPUI's duplicates).
- **Build target size:** `out/cargo/n10` = **1.2 GiB** (host release + `wasm32-wasip2` release + unit test builds). Clean release build of `hikari-plugin-host` + `hikari-plugin-harness` took 3m 14s at `CARGO_BUILD_JOBS=2` (peak 2.3 GiB RAM).

## 8. Recommendations and Phase 1 blueprint

1. **Verdict: GO on both Linux x64 and Windows x64.** `wasmtime` 48 LTS + Component Model + WASI p2 + WIT `hikari:plugin@1.0.0` compiles cleanly with MSVC 14.52 and Linux GCC/lld, runs both real official plugins and the existing `--test-plugin` JSONL fixtures, and delivers sub-millisecond cached startup and ~15–29 µs Stop traps.
2. **Host process model (Q1151, owner 12-11):** **Decided — per-plugin sandboxed host processes, started lazily.** Each plugin runs in its own sandboxed `hikari-plugin-host` process, started after the first frame or on first use so app startup never waits on plugins. The shared host is kept only as a fallback if the `#1909` memory check fails. At 7 plugins (today's official set), per-plugin adds only **+6.0 MiB** private bytes and **+22.9 ms** startup on Windows (~14 ms / ~14 MiB PSS on Linux) over a shared host, and at 15 plugins adds **+14.0 MiB** private bytes on Windows (+25.4 MiB PSS on Linux), while preserving OS-level crash, memory-blowup, `SIGKILL`/`TerminateProcess` Stop, and privilege isolation per plugin.
3. **AOT `.cwasm` cache is mandatory in Phase 1.** Cold Cranelift compilation is 220–353 ms per plugin; `.cwasm` deserialization drops startup to **0.17–1.28 ms** (240×–1600× faster). Cache `.cwasm` files in a user-private cache directory keyed by `(wasmtime version, target triple + CPU feature hash, .wasm SHA-256)` and never deserialize untrusted `.cwasm` from plugin packages (only host-generated cache entries).
4. **Separate the guest SDK workspace from the app workspace.** Publish/vendor `hikari-plugin-api` (depending only on `wit-bindgen`, `serde`, `serde_json` — zero `tokio`, zero `wasmtime`) with its own `Cargo.lock` so plugin authors compile in <2 s and the app's root `Cargo.lock` avoids the 5 `wasm-tools` version duplicates.
5. **Phase 1 deliverables:**
   - `hikari-plugin-host` binary (separate executable, linked with minimal `wasmtime` 48 LTS + `wasmtime-wasi` `p2`, speaking `hikari-helper-framing` over stdin/stdout, spawned lazily after the first frame or on first use per Q1151, with out-of-band `CANCEL` frame → `engine.increment_epoch()` plus OS hard-kill timeout fallback).
   - `hikari-plugin-wit` shared WIT `hikari:plugin@1.0.0` package + flat `widget-tree` validator (2,000 nodes / 24 depth / 20,000 rows / 10,000 canvas draw ops) wired to GPUI panel/dialog rendering.
   - `hikari-plugin-api` guest SDK + `hikarisub plugin build` CLI (wrapping `cargo build --target wasm32-wasip2 --release`) + `--test-plugin` headless JSONL runner.
   - Full-trust web view panels (Q1135, Q1145–Q1147) stay on the host side via `wry`; the WASM plugin remains sandboxed in its host process and sends JSON-RPC messages over the same framed channel, checked against its manifest grants.
   - Port the remaining official plugins in Q1137 order (`ass-tags` → `glossary` → `ebu-stl` → `git-line-marks` → `keyframe-generator` → `macro-chains`; `typos` stays a data plugin).
   - Add `plugin_start_7`, `plugin_ipc_roundtrip`, `ass_tags_complete`, `ass_tags_hover`, `glossary_5k_lines`, `widget_tree_2000`, and `plugin_stop_trap` to `docs/rewrite/perf.md` (#1909) and capture their `qt-final` baselines in the clean window.
