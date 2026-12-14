# Bun's Custom Rust & Allocator Optimizations — Applicability to HikariSub

Checked on **2026-12-14** against:
- **HikariSub `origin/main`** (`eefacca2e`, Rust `1.100.1` stable, edition 2024, 107 workspace crates)
- **`oven-sh/bun`** (`main`, post-v1.4 Rust rewrite + `bun_malloc` PR `#50217` through `#50550`, Dec 2026)
- **`oven-sh/mimalloc`** (`bun-dev3-v2`, synced to upstream `v3.6.0`, Oct–Dec 2026)
- **`microsoft/mimalloc`** (`v3.7.2`, Dec 1, 2026 — official `contrib/rust` MIT crate)
- **`zed-industries/zed`** (GPUI's upstream reference desktop app)

Facts are cited directly to primary sources (repo files, commits, PRs, official release posts). Projections for HikariSub are marked *inference*; unmeasured numbers are marked **UNVERIFIED (benchmark after QW8)**.

---

## Executive Summary & Verdict Matrix

Between May and December 2026, Bun rewrote ~535k lines of Zig to Rust ([Bun in Rust](https://bun.com/blog/bun-in-rust), [Bun 1.4](https://bun.com/blog/bun-v1.4)) and shipped two consecutive custom-allocator generations: first a heavily patched `mimalloc v3` fork (`oven-sh/mimalloc`, cutting HTTP RSS by **−13% to −48%** and startup peak RAM by **>50%**), and then on 2026-12-09 an ~8,000-line mostly-safe pure-Rust allocator (`bun_malloc`, [`oven-sh/bun#50217`](https://github.com/oven-sh/bun/pull/50217), cutting geomean time and peak RSS another **−4%** over patched `mimalloc`). Alongside the allocator, Bun relies heavily on aggressive Cargo/LLVM build settings, linker folding, compact data structures, out-of-line `FxHasher`, OS memory-pressure listeners, zstd-compressed static data, and workspace-wide performance lints.

Inspecting HikariSub `origin/main` (`eefacca2e`) reveals **three immediate, high-leverage gaps** where HikariSub is currently leaving major speed, RAM, and binary-size wins on the table compared to both Bun and Zed (GPUI's author):

1. **No custom `#[global_allocator]` + unused glibc trim hooks:** `hikarisub` currently runs on stock glibc `ptmalloc2` (Linux) and MSVC `HeapAlloc` (Windows). Worse, `hikari-os-hooks` already implements `cap_arenas()` (`mallopt(M_ARENA_MAX, ...)`) and `trim_freed_memory()` (`malloc_trim(0)`) (`src/os-hooks/src/freed_memory.rs`), yet **zero call sites in `src/app/` invoke them**.
2. **Zero LTO and 16 codegen units across 107 crates:** `Cargo.toml` `[profile.release]` and `[profile.dist]` set `lto = false` (default) and `codegen-units = 16` (default) — roughly **1,712 isolated LLVM codegen units** with no cross-crate inlining across `hikari-document`, `hikari-ass`, `hikari-panel-grid`, `gpui`, `gpui-component`, `taffy`, and `resvg`.
3. **SipHash 1-3 (`std::collections::HashMap`) on trusted internal hot paths** even though `rustc-hash`, `foldhash`, `ahash`, and `hashbrown` are already in `Cargo.lock`.

### Prioritized Applicability Matrix for HikariSub

| # | Bun Optimization | Primary Source | HikariSub Fit | Expected Impact (*inference*) | Tier |
|---|---|---|---|---|---|
| 1 | **`mimalloc v3` Rust `#[global_allocator]`** + idle `collect()` + wiring existing `cap_arenas`/`trim_freed_memory` | [`microsoft/mimalloc` `v3.7.2`](https://github.com/microsoft/mimalloc/releases/tag/v3.7.2), [`oven-sh/mimalloc`](https://github.com/oven-sh/mimalloc), [`zed-industries/zed`](https://github.com/zed-industries/zed/blob/main/crates/zed/src/main.rs) | **Adopt** (start Rust-only without `override`, matching Zed; pair with `mimalloc::collect(false)` + `trim_freed_memory()` on idle/close) | **−15% to −35% steady/cycle RSS** on Windows & Linux; faster allocation-heavy paths (`open.200k`, `search`, `export.srt`, `grid_paint`) | **Tier 1 (Do First)** |
| 2 | **ThinLTO + `codegen-units = 1` in `[profile.dist]`** (+ `[profile.release]` or separate `bench` profile) | [`oven-sh/bun/Cargo.toml`](https://github.com/oven-sh/bun/blob/main/Cargo.toml), [`zed-industries/zed/Cargo.toml`](https://github.com/zed-industries/zed/blob/main/Cargo.toml) | **Adopt** (`lto = "thin"`, `codegen-units = 1` for workspace deps; keep `codegen-units = 16` on `hikari-app` in local `release` if incremental relink time matters) | **−15% to −25% binary size**, **+5% to +15% CPU throughput** on cross-crate paths (`grid_paint`, `search`, `export`, `video_source`), faster cold startup | **Tier 1 (Do First)** |
| 3 | **Wire `hikari-os-hooks` `cap_arenas(2)` + `trim_freed_memory()`** for C/vcpkg/glibc allocations | `origin/main:src/os-hooks/src/freed_memory.rs` | **Adopt immediately** (code already exists & is tested; handles C/FFmpeg/libass/Vulkan/fontconfig heap even when Rust uses `mimalloc`) | Cuts Linux glibc multi-arena bloat across worker threads (`TaskPool`, FFmpeg, audio threads) | **Tier 1 (Do First)** |
| 4 | **Out-of-line `FxHashMap` (`#[inline(never)] write_bytes`)** on trusted internal maps | [`oven-sh/bun/src/hash/fx.rs`](https://github.com/oven-sh/bun/blob/main/src/hash/fx.rs), [`clippy.toml`](https://github.com/oven-sh/bun/blob/main/clippy.toml) | **Adopt** selectively in `hikari-document`, `hikari-ass`, `hikari-grid-core`, `hikari-fonts`, `hikari-dock`, `hikari-audio-core` (`rustc-hash` already in `Cargo.lock`) | Faster map lookups + smaller `.text` (~300 B saved per string-keyed map site) | **Tier 1 (Do First)** |
| 5 | **Workspace performance `clippy` lints + `unreachable_pub = "deny"`** | [`oven-sh/bun/Cargo.toml#L248-L300`](https://github.com/oven-sh/bun/blob/main/Cargo.toml) | **Adopt** incrementally (`redundant_clone`, `needless_collect`, `large_enum_variant`, `vec_box`, `trivially_copy_pass_by_ref`, `unreachable_pub`) | Prevents allocation/copy regressions; exposes dead code for LLVM DCE | **Tier 1 (Do First)** |
| 6 | **OS Memory Pressure hooks** (Linux PSI `EPOLLPRI`, Windows `LowMemoryResourceNotification`) | [`bun.com/blog/bun-v1.4`](https://bun.com/blog/bun-v1.4) | **Adopt** in `hikari-os-hooks` → evict cold video frames, `libass` glyph caches, peak pyramids, icon caches + purge allocator | Prevents OOM kills in long 1080p/4K + 200k-line sessions | **Tier 2 (High Value)** |
| 7 | **Linker ICF (`/OPT:SAFEICF` / `lld --icf=safe`) + per-crate `opt-level = "s"` for cold crates** | [`oven-sh/bun/scripts/build/flags.ts`](https://github.com/oven-sh/bun/blob/main/scripts/build/flags.ts) | **Adopt** `/OPT:REF /OPT:ICF` on Windows MSVC; evaluate `lld` + `--icf=safe` on AlmaLinux 9 floor; `opt-level = "s"` on cold UI/AI/settings crates | Further **−5% to −15% binary size** & better I-cache locality (note: GNU `ld` on AlmaLinux 9 lacks `--icf=safe`) | **Tier 2 (High Value)** |
| 8 | **Background scavenger / `oven-sh/mimalloc` fork** (vs upstream `microsoft/mimalloc` `v3.7.2`) | [`oven-sh/mimalloc/src/scavenger.c`](https://github.com/oven-sh/mimalloc/blob/bun-dev3-v2/src/scavenger.c) | **Evaluate after #1** — upstream `v3.7.2` does not have `scavenger.c`; desktop apps have natural idle boundaries (GPUI idle/window-blur/doc-close) where explicit `mi_collect(false)` + `purge_delay=100` may achieve 90% of the benefit without maintaining a fork | Eliminates idle RSS overhang without waiting for next alloc | **Tier 2 (Evaluate)** |
| 9 | **Compact per-line containers (`BabyVec`/16 B, `u32` indices, SoA, `SmallVec`)** | [`oven-sh/bun/src/bun_alloc/baby_vec.rs`](https://github.com/oven-sh/bun/blob/main/src/bun_alloc/baby_vec.rs), [`src/collections/`](https://github.com/oven-sh/bun/tree/main/src/collections) | **Adopt targeted** on 50k–200k-line document/grid/measure structs where DHAT/massif shows heap pressure | Saves 8 B+ per embedded vec/slice per line (~1.6–8 MB at 200k lines) & improves cache density in `grid_paint` | **Tier 2 (Measure First)** |
| 10 | **IR PGO (`-C profile-generate` / `-C profile-use`)** | [`oven-sh/bun/scripts/build/flags.ts#L675-L689`](https://github.com/oven-sh/bun/blob/main/scripts/build/flags.ts) | **Defer until post-beta.7** — Hikari's headless `blackbox-*.py` scripts are ready-made training runs, but CI build time roughly doubles | **+5% to +12% CPU speed** on hot UI/render/parse paths | **Tier 2/3 (Post-beta.7)** |
| 11 | **Zstd-compressed lazy static tables (`icu_data`)** | [`oven-sh/bun/src/icu_data/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/icu_data/lib.rs) | **Measure `.rodata` first** — Hikari bundles `icu_segmenter` (`compiled_data`) + Fluent `.ftl` + SVGs; only worthwhile if `.rodata` exceeds several MiB | **UNVERIFIED** (depends on `cargo-bloat` / `readelf -S`) | **Tier 2/3 (Measure First)** |
| 12 | **Porting Bun's pure-Rust `bun_malloc` (`src/malloc`)** | [`oven-sh/bun#50217`](https://github.com/oven-sh/bun/pull/50217), [`src/malloc/README.md`](https://github.com/oven-sh/bun/blob/main/src/malloc/README.md) | **Skip for now** — 5 days old (Dec 9, 2026; 5 bugfix PRs in 3 days), requires nightly (`#![feature(thread_local)]`), slower on tight small-block loops (`3.0 → 4.0 ns`), coupled to Bun's custom link shim | Marginal extra −4% vs `mimalloc`, high maintenance & stability risk on stable Rust `1.100.1` | **Tier 3 (Skip Now)** |
| 13 | **`panic = "abort"` + `-C force-unwind-tables=no` + `strip -R .eh_frame`** | [`oven-sh/bun/Cargo.toml#L183`](https://github.com/oven-sh/bun/blob/main/Cargo.toml), [`scripts/build/rust.ts#L594`](https://github.com/oven-sh/bun/blob/main/scripts/build/rust.ts) | **Blocked** — `hikari-lua-helper` (`mlua` + LuaJIT) **requires** `panic = "unwind"` (`docs/rewrite/spikes/lua.md:14`), and `src/app/src/main.rs:3` enforces `panic = "unwind"` (`#1884`) | Would break LuaJIT error unwinding / `catch_unwind` unless split onto separate profiles & audited | **Tier 3 (Do Not Copy)** |
| 14 | **Cross-language C++/Rust ThinLTO (`-C linker-plugin-lto`), `-Z build-std`, `bun_highway`, `bun_threading::Mutex`, `bun_pod`** | [`scripts/build/rust.ts`](https://github.com/oven-sh/bun/blob/main/scripts/build/rust.ts), [`src/highway/`](https://github.com/oven-sh/bun/tree/main/src/highway), [`src/threading/Mutex.rs`](https://github.com/oven-sh/bun/blob/main/src/threading/Mutex.rs), [`src/pod/README.md`](https://github.com/oven-sh/bun/blob/main/src/pod/README.md) | **Skip** — `-Z build-std` / `bun_pod` require nightly; vcpkg C libs are GCC-built on AlmaLinux 9 & MSVC-built on Windows (incompatible with Clang ThinLTO bitcode); `std::sync::Mutex`/`parking_lot`/`bytemuck`/`memchr` already cover the rest | High build complexity for minimal gain in HikariSub | **Tier 3 (Skip)** |
| 15 | **Cold-field splitting + inline/omitted lexemes on hot per-item structs** (`Message 232→160 B`, `Chunk`/`ChunkOutput`, `bool_cluster`) | [`oven-sh/bun#50596`](https://github.com/oven-sh/bun/pull/50596), [`#50666`](https://github.com/oven-sh/bun/pull/50666), [`#50550`](https://github.com/oven-sh/bun/pull/50550) | **Adopt on `hikari_subtitle::Line` & `export::flat::Flat`** (`Line` today is ~500 B with 16 `Vec` fields and ~8 heap allocs/line!) | **~3–4× smaller `Line` (~100 → ~25 MiB at 200k lines)** + **~1.2M fewer `malloc`s** in `app.open.200k` | **Tier 1 (Huge RAM + Speed Win)** |
| 16 | **SIMD byte search instead of scalar `.iter().position/any` loops** (`byte-search.test.ts`) | [`oven-sh/bun/test/internal/source-lints/byte-search.test.ts`](https://github.com/oven-sh/bun/blob/main/test/internal/source-lints/byte-search.test.ts) | **Adopt via `memchr` (`=2.8.4` already in `Cargo.toml`)** — HikariSub has **115 scalar byte-literal `.iter().position/any/all` sites** in `src/*/src/` | Faster ASS/SRT parsing, override-tag scanning, `blackbox.search.plain.50k`, `blackbox.export.srt.50k` | **Tier 1 (Zero New Deps)** |
| 17 | **Reusable thread-local `Spare` scratch buffers + `free_spare_memory()` / `HiveArray` pools** | [`src/deflate/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/deflate/lib.rs), [`src/zstd/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/zstd/lib.rs), [`src/collections/hive_array.rs`](https://github.com/oven-sh/bun/blob/main/src/collections/hive_array.rs) | **Adopt on per-frame & per-export hot paths** (`video_source.rs` 8.3 MB/frame `Vec<u8>`, `export/flat.rs`, `find_replace.rs`) | Directly pushes `blackbox.video.playback.1080p`, `export.srt.50k`, and `search.*` past floor/aim | **Tier 1 (Targeted Hotspots)** |
| 18 | **De-monomorphization: shared non-generic `bun_sort` + de-genericizing printers + `#[inline(never)]` on cold wrappers** | [`oven-sh/bun#50282`](https://github.com/oven-sh/bun/pull/50282), [`#50296`](https://github.com/oven-sh/bun/pull/50296), [`#50620`](https://github.com/oven-sh/bun/pull/50620) | **Adopt selectively** — HikariSub has **191 `sort*` call sites** and **239 `#[inline]` attrs** in `src/*/src/` | **−0.8 to −2 MB `.text`**, faster compile times, tighter I-cache | **Tier 2 (Binary Size + I-Cache)** |
| 19 | **`mordant` whole-workspace MIR analyzer** (monomorphization bloat, `bool_cluster`, duplicate bodies) | [`oven-sh/bun#50560`](https://github.com/oven-sh/bun/pull/50560), [`#50615`](https://github.com/oven-sh/bun/pull/50615) | **Evaluate as offline audit tool** (MIT, designed for external workspaces via `mordant.toml`, zero Bun-specific names in source) | Automatically pinpoints oversized structs, bool clusters, and generic code bloat across all 107 crates | **Tier 2 (Audit Tool)** |
| 20 | **Const `.rodata` lookup tables & `comptime_string_map`** (O(1) tag/keyword dispatch) | [`src/bun_core/comptime_string_map.rs`](https://github.com/oven-sh/bun/blob/main/src/bun_core/comptime_string_map.rs), [`src/base64/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/base64/lib.rs) | **Adopt on ASS tag tables** (e.g., `src/export/src/flat.rs:64` 53-element `TAGS` table, `hikari-override-tags`) | Eliminates linear scans on every override tag during export/parsing/rendering | **Tier 1/2 (Easy Win)** |
| 21 | **Fallible allocation on untrusted inputs (`try_reserve_exact`, `refusable-memory.test.ts`) + removing infallible panics** | [`refusable-memory.test.ts`](https://github.com/oven-sh/bun/blob/main/test/internal/source-lints/refusable-memory.test.ts), [`#50607`](https://github.com/oven-sh/bun/pull/50607), [`#50609`](https://github.com/oven-sh/bun/pull/50609) | **Adopt in file/attachment/subtitle parsers** (`hikari-ass`, `hikari-subtitle` attachments, `hikari-media-protocol`) | Prevents OOM-abort on malformed/huge user files; trims panic branch/string bloat | **Tier 2 (Safety + Size)** |
| 22 | **Bit-parallel Myers diff (`src/text_diff`), subsequence pre-filter for spelling (`#50594`), `n/2n/4n` O(n²) sweeps (`#50600`), syscall audits (`#50610`)** | [`src/text_diff/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/text_diff/lib.rs), [`#50594`](https://github.com/oven-sh/bun/pull/50594), [`#50600`](https://github.com/oven-sh/bun/pull/50600), [`#50610`](https://github.com/oven-sh/bun/pull/50610) | **Adopt pattern-by-pattern** in `hikari-vcs::ass_diff`, `hikari-tools::subtitle_comparison`, `hikari-spelling`, and `hikari-document` save/IPC paths | Prevents O(n²) cliffs on 50k–200k-line diffs/edits; faster spell-check suggestions (`−26.8%` in Bun) | **Tier 2 (Targeted Speedups)** |
| 23 | **Replacing C codecs (`zlib`/`brotli`/`zstd`/`png`/`jpeg`) with safe-Rust + Highway kernels** | [`#49187`](https://github.com/oven-sh/bun/pull/49187), [`#49035`](https://github.com/oven-sh/bun/pull/49035), [`#49024`](https://github.com/oven-sh/bun/pull/49024), [`#49603`](https://github.com/oven-sh/bun/pull/49603) | **Skip** — HikariSub is not bottlenecked on gzip/brotli/zstd/JPEG compression (its codecs are FFmpeg video/audio + `flate2` for small archives) | Not on HikariSub's critical path | **Tier 3 (Skip)** |

---

## 1. Bun's Allocator Evolution: `oven-sh/mimalloc` → `bun_malloc`

Bun's allocator work happened in **two distinct phases** during 2026. Separating them is essential because **Phase 1's wins are immediately adoptable in HikariSub on stable Rust `1.100.1`**, whereas **Phase 2 (`bun_malloc`) is brand new, nightly-dependent, and trades small-alloc latency for hardened bitmap metadata**.

### 1.1 Phase 1 (Bun 1.4, Aug 2026): Unified `oven-sh/mimalloc` v3 + Scavenger

Before Bun 1.4, Bun split allocations between JavaScriptCore's `libpas` and `mimalloc`. In Bun 1.4 ([`bun.com/blog/bun-v1.4`](https://bun.com/blog/bun-v1.4)), Bun moved JSC onto its patched `mimalloc v3` fork ([`oven-sh/mimalloc`](https://github.com/oven-sh/mimalloc), branch `bun-dev3-v2`, synced with upstream `v3.6.0` on 2026-10-29) and added five key patches (verified in `oven-sh/mimalloc` commit log and PR `#63`):

- **Demand-driven background scavenger thread ([`src/scavenger.c`](https://github.com/oven-sh/mimalloc/blob/bun-dev3-v2/src/scavenger.c)):** Waits on a futex word (`SYS_futex` on Linux, `__ulock_wait` on macOS, `WaitOnAddress` on Windows) woken by `mi_arena_schedule_purge`, and runs `_mi_arenas_try_purge` and `_mi_theap_sweep_parked` asynchronously. Freed memory returns to the OS on a timer without waiting for the next allocation on an active thread.
- **Idle-thread handoff/sweep (`mi_on_thread_idle_start`):** Before an event loop blocks, the thread marks itself parked so the scavenger can sweep its empty pages and purge free sub-pages while it sleeps.
- **Aggressive purge delay (`MIMALLOC_PURGE_DELAY = 100` ms vs upstream `1000` ms):** Safe to lower because purging happens off the hot path in the scavenger.
- **Partial page clearing, lazy zeroing, lazy abandoned-page bitmaps, and leaving large-range purges to the scavenger** (`916b51e52`, `c6261659e`).
- **Exclusive arena bin utilization fix** (`oven-sh/mimalloc#63`, raising 64 MiB arena utilization from 50% to 99%), **`MI_GETENV_ALLOWED`** env isolation, and `_mi_os_guard()`.

**Measured Bun 1.4 impact** ([`bun.com/blog/bun-v1.4`](https://bun.com/blog/bun-v1.4), AMD EPYC 9R14 Linux x64):
- Peak RSS under HTTP load dropped **−13% to −48%** (Fastify `233 → 120 MB`, Express `169 → 92 MB`, `node:http` `135 → 81 MB`, Next.js `397 → 285 MB`, `Bun.serve` `45 → 36 MB`).
- Startup `hello.js` peak RAM dropped from `33.0 → 14.6 MB` on Linux (and `46.5 → 16.8 MB` on Windows), with startup latency `2×–2.5×` faster (combined with the Rust rewrite and binary shrinkage).

### 1.2 Phase 2 (Dec 9–12, 2026): Pure-Rust `bun_malloc` (`src/malloc`)

On **2026-12-09**, Bun merged [`oven-sh/bun#50217`](https://github.com/oven-sh/bun/pull/50217) (`d29298974`), **replacing `mimalloc` entirely with `bun_malloc`** ([`src/malloc/README.md`](https://github.com/oven-sh/bun/blob/main/src/malloc/README.md)):

- **Architecture:** ~8,000 lines of `#![no_std]` Rust (`#![deny(unsafe_code)]`, ~120 `unsafe` blocks across 7 modules), exposing `mimalloc`'s C ABI (`mi_*`) and `MIMALLOC_*` env vars so JavaScriptCore links unchanged. [`src/global_allocator/c_library.rs`](https://github.com/oven-sh/bun/blob/main/src/global_allocator/c_library.rs) overrides Linux `malloc`/`calloc`/`realloc`/`free`/`operator new`/`operator delete` (`free_unless_foreign` safely forwards pointers allocated by system shared libraries).
- **Out-of-band bitmaps (no free lists):** Block liveness lives in a separate mapping rather than inside freed blocks. Consequently:
  - Release builds detect double-free and invalid-free immediately.
  - Buffer overflows or use-after-free writes cannot corrupt allocator metadata.
  - Free memory is never touched, so any free slice or sub-page can be purged (`MADV_DONTNEED` on Linux; recommit on Windows ≥ 16 MiB) and reads back as zero without resident faults on `calloc`.
- **Scavenger + idle sweep retained:** Same `mi_on_thread_idle_start` + background scavenger (`src/malloc/scavenger.rs`, `sweep.rs`, `PurgeDelay = 100 ms` in `src/malloc/options.rs`).
- **Hardened memory domains ([`oven-sh/bun#50367`](https://github.com/oven-sh/bun/pull/50367), Dec 12, 2026):** Optional `--hardened-malloc` on Linux segregates allocations across 12 2-TiB virtual address domains (e.g., raw peer/untrusted bytes vs Rust objects vs parser arenas) so a UAF cannot type-confuse across domains.
- **Measured benchmarks vs `oven-sh/mimalloc`** ([`oven-sh/bun#50217`](https://github.com/oven-sh/bun/pull/50217), Linux x64, 16 workloads):
  - Geometric mean: **−4% time, −4% peak RSS** (Workers `−24%` time / `−19%` RSS; `readFile` `−10%` / `−19%`; React SSR `−8%` RSS; large HTTP responses `74.8 → 65.3 MiB`).
  - **Trade-offs explicitly documented by Bun:** Small-block hot loop regressed (`16 B` malloc/free pair `3.0 → 4.0 ns`, and `+8%` slower again after moving the 4 MiB page table out of `.bss` in `#50361`); Transpiler RSS `+3%` (`+9%` page faults); Web APIs `+2%` time.
  - **Maturity & toolchain constraints:** Required 5 follow-up fix PRs within 72 hours (`#50355`, `#50361`, `#50363`, `#50406`, `#50550`), including critical idle-CPU (16% → 1.3%) and RSS retention bugs (`257 → 19 MB`, `743 → 114 MB` in `#50363`). Depends on nightly Rust (`nightly-2026-11-14`, `#![feature(thread_local)]`, `#![feature(rustc_attrs)]` for `__rust_no_alloc_shim_is_unstable_v2`).

### 1.3 What HikariSub Should Do for Memory Allocation

**Recommendation: Do NOT port `bun_malloc`. Adopt `microsoft/mimalloc` `v3.7.2` (MIT) as Rust's `#[global_allocator]` AND wire Hikari's existing `hikari-os-hooks` glibc helpers.**

Primary-source verification of why this fits HikariSub cleanly:
1. **Official Rust crate on stable `1.100.1`:** Upstream [`microsoft/mimalloc` `v3.7.2`](https://github.com/microsoft/mimalloc/releases/tag/v3.7.2) (Dec 1, 2026, MIT — already allowed in `origin/main:deny.toml`!) ships first-party `mimalloc` + `mimalloc-sys` crates in [`contrib/rust/`](https://github.com/microsoft/mimalloc/tree/v3.7.2/contrib/rust) supporting Rust `1.65+` and automatically implementing stable `core::alloc::Allocator` on **Rust `1.100+`** — HikariSub's exact toolchain (`origin/main:rust-toolchain.toml` = `1.100.1`). Note: crates.io's `mimalloc` crate is still `0.1.52` (`purpleprotocol/mimalloc_rust`); upstream `v3.7.2` is consumed via git tag (`mimalloc = { git = "https://github.com/microsoft/mimalloc", tag = "v3.7.2" }`), matching how `origin/main:Cargo.toml` already pins `gpui` and `gpui-component`.
2. **GPUI / Zed precedent:** [`zed-industries/zed`](https://github.com/zed-industries/zed/blob/main/crates/zed/src/main.rs) (author of GPUI) wires `#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;` **without** C-library `override` by default.
3. **Why NOT enable `override` on Day 1 in HikariSub:**
   - On Linux, `hikarisub` dynamically loads `libhikari_webview.so` (WebKitGTK / GTK3), Vulkan drivers (NVIDIA/Mesa), Wayland/X11, Fontconfig, and PulseAudio/ALSA. Overriding global `malloc`/`free` across dynamically loaded system `.so`s risks mismatched frees or TLS slot issues on older distros (AlmaLinux 9 glibc 2.34 floor, `package-linux.yml`).
   - On Windows, `mimalloc`'s `override` requires `mimalloc-redirect.dll` patching `ucrtbase` (extra packaging surface).
   - Keeping `override` OFF on Day 1 gives **100% of Rust/GPUI/document/grid/undo/audio-peaks/automation-protocol allocations** to `mimalloc v3` with zero FFI ABI risk, while **wiring Hikari's already-implemented `hikari_os_hooks::cap_arenas(2)` at startup + `trim_freed_memory()`** handles glibc `ptmalloc2` memory held by FFmpeg/ffms2, `libass`, HarfBuzz, FreeType, and Vulkan on Linux!
4. **Replacing Bun's scavenger without a fork (Step 1) — and when to reconsider `oven-sh/mimalloc` (Step 2):**
   - Verified: upstream `microsoft/mimalloc` `v3.7.2` does **not** contain `src/scavenger.c` (HTTP 404 on `v3.7.2`).
   - However, HikariSub is an interactive desktop app with explicit idle and lifecycle boundaries (document close, video close, tab switch, undo clear, window blur / GPUI idle timer). Setting `mi_option_purge_delay` to `100` ms at startup (`mimalloc::option_set(Option::PurgeDelay, 100)`) and calling `mimalloc::collect(false)` + `hikari_os_hooks::trim_freed_memory()` on document/video unload and after ~2 s of UI idle directly attacks `blackbox.memory.steady_idle` and `app.memory_cycle.G_V` (*inference*, **UNVERIFIED** until measured).
   - If post-QW8 DHAT/PSS measurements show long-lived background worker threads still retaining unpurged `mimalloc` pages between idle ticks, evaluate switching the git dependency to `oven-sh/mimalloc` (`bun-dev3-v2`, also MIT) for `src/scavenger.c` — or testing Linux `override` once `libhikari_webview.so` isolation is verified.
5. **Note on `#![forbid(unsafe_code)]` and `#[global_allocator]` tests:**
   - `origin/main:src/app/src/main.rs:1` has `#![forbid(unsafe_code)]`. `#[global_allocator]` on a safe `static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;` requires **zero `unsafe`**!
   - Existing `#[global_allocator]` counting tests (`src/a11y-core/tests/inactive_zero_alloc.rs`, `src/audio-output/tests/no_alloc.rs`, `src/seams/tests/hot_path_alloc.rs`, `src/theme/tests/icon_hit_alloc.rs`) live in separate library test binaries, not `hikari-app`, so placing `#[global_allocator]` solely in `src/app/src/main.rs` (and optionally `src/lua-helper/src/main.rs` / `src/media-helper` — note LuaJIT manages its own GC64/mmap heap independently) causes zero conflicts.
   - Do **not** enable `mimalloc` under `dhat` profiling builds (`cfg(not(feature = "dhat-heap"))`).

---

## 2. Compiler, LTO, Linker & Profile Optimizations

### 2.1 ThinLTO + `codegen-units = 1` (Biggest Immediate CPU + Binary Size Win)

**What Bun does ([`oven-sh/bun/Cargo.toml#L163-L183`](https://github.com/oven-sh/bun/blob/main/Cargo.toml)):**
> "Cargo's defaults (`lto=false`, `codegen-units=16`) leave us at ~105 crates × 16 CGUs ≈ 1680 separately-optimized units with NO cross-crate inlining beyond `#[inline]`-annotated leaf fns."

Bun sets `codegen-units = 1` per crate and runs ThinLTO across the entire crate graph (plus C/C++ via `-C linker-plugin-lto` + `-flto=thin` in [`scripts/build/rust.ts#L562-L573`](https://github.com/oven-sh/bun/blob/main/scripts/build/rust.ts)), documenting **+2% to +5%** throughput gains from cross-language LTO alone ([`bun.com/blog/bun-in-rust`](https://bun.com/blog/bun-in-rust)).

**What Zed (GPUI) does ([`zed-industries/zed/Cargo.toml`](https://github.com/zed-industries/zed/blob/main/Cargo.toml)):**
- `[profile.release]` sets `lto = "thin"` and `codegen-units = 1`, with `[profile.release.package.zed] codegen-units = 16` to keep final binary relinks fast while still optimizing all library crates with ThinLTO.

**What HikariSub does today (`origin/main:Cargo.toml:139-144`):**
```toml
[profile.release]
panic = "unwind"

[profile.dist]
inherits = "release"
debug = "line-tables-only"
```
With **107 workspace crates**, HikariSub currently compiles into **~1,712 isolated codegen units with `lto = false`**. Every call across crate boundaries (`hikari-panel-grid` → `hikari-grid-core` → `hikari-document` → `hikari-ass` → `hikari-override-tags` → `gpui`) cannot be inlined unless explicitly marked `#[inline]`, and dead monomorphizations across crates are never eliminated before link.

**Recommendation for HikariSub:**
- Set `lto = "thin"` and `codegen-units = 1` in **`[profile.dist]`** first (and consider `lto = "thin"` in `[profile.release]` too, optionally keeping `codegen-units = 16` only on `hikari-app` for local dev release speed, matching Zed).
- **Check CI constraints:**
  - Peak link RAM in `package-linux.yml` (AlmaLinux 9, `ubuntu-26.04` runner) and `package-windows.yml` (`windows-2025` runner): ThinLTO parallelizes cleanly and uses far less RAM than fat LTO (`lto = true`), unlike fat LTO which can OOM 7–16 GB runners.
  - Debug symbols: `[profile.dist]` already uses `debug = "line-tables-only"` (identical to Bun's `Cargo.toml:181`), and `packaging/linux/make-packages.sh:86` compresses separated `.debug` files with `objcopy --only-keep-debug --compress-debug-sections=zlib`. ThinLTO typically *reduces* `.debug` and binary size by deduplicating/DCE'ing functions.
- **Skip `-C linker-plugin-lto` (cross-language C++/Rust LTO):** HikariSub builds vcpkg C/C++ libraries with `gcc-toolset-14` on AlmaLinux 9 (`packaging/linux/floor/almalinux9.sh:21`) and MSVC on Windows (`package-windows.yml`). Cross-language LTO requires matching Clang + LLVM bitcode across every C dependency (`ffmpeg`, `libass`, `freetype`, `harfbuzz`, `luajit`, `mecab`, `hunspell`), which would break the AlmaLinux 9 `gcc-toolset-14` floor and `vcpkg` binary cache for very little gain because media/rendering boundaries are coarse frame-level calls, not per-byte callbacks like Bun↔JSC.

### 2.2 Linker Optimizations: ICF, `--gc-sections`, `lld`, and Cold-Crate `opt-level = "s"`

**What Bun does ([`scripts/build/flags.ts`](https://github.com/oven-sh/bun/blob/main/scripts/build/flags.ts)):**
- Uses **`lld` / `lld-link`** everywhere, with `--gc-sections` + **`--icf=safe`** (ELF/Mach-O, paired with `-faddrsig`) and **`/OPT:SAFEICF`** (Windows). Combined with the Rust rewrite and ICU compression, Bun shrank Linux x64 binaries by **~20%** (`88.5 → 70–77 MB`) and Windows x64 (`93.9 → 76–84.8 MB`).
- Sets `--lto-O3` / `--lto-CGO3` and caps cold-call-site inlining.
- Compiles large, non-hot crates (`bun_react_compiler`, conformance runners) at `opt-level = "s"` / `"z"` in release, and compiles hot primitives (`bun_malloc`) at `opt-level = 2` in `dev` (`Cargo.toml:196`).

**What applies to HikariSub:**
- **Windows (`package-windows.yml`):** MSVC `link.exe` supports `/OPT:REF` and `/OPT:ICF` natively (already enabled by rustc in release unless overridden, though verifying `/OPT:REF` + `/OPT:ICF` in `dist` build flags is free). Note `/OPT:SAFEICF` is `lld-link`-specific; MSVC's `/OPT:ICF` folds identical COMDATs (safe unless code relies on distinct function pointer addresses — verify with tests).
- **Linux (`package-linux.yml`):** AlmaLinux 9 floor installs `gcc-toolset-14-binutils` (GNU `ld`, which supports `--gc-sections` — already passed by rustc — but **does not support `--icf=safe`**). Switching `package-linux.yml` to `lld` (`dnf install lld` from EL9 AppStream + `-C link-arg=-fuse-ld=lld -C link-arg=-Wl,--icf=safe`) is a clean Tier 2 experiment that also speeds up ThinLTO linking substantially (*inference*; verify `readelf -V` glibc `≤ 2.34` + `Build ID` + `objcopy --add-gnu-debuglink` in `make-packages.sh`).
- **Per-crate `opt-level = "s"` in `[profile.dist]`:** Large cold crates in `hikarisub` (e.g., `wasmtime` / `cranelift` for plugins if linked in `hikari-plugin-host`, `hikari-settings-ui`, `hikari-ai`, `hikari-ai-ui`, `hikari-fonts-ui`, `hikari-plugins-ui`, `gpui-component`) are never CPU-bound per-frame. Compiling them at `opt-level = "s"` shrinks binary size and keeps hot `.text` (`hikari-panel-grid`, `hikari-document`, `hikari-ass`, `hikari-video`, `gpui`) tighter in the CPU instruction cache (*inference*, **UNVERIFIED** — profile with `cargo-bloat` first).
- **Dev build speedups:** Adding `[profile.dev.package.<hot>] opt-level = 2` for `taffy`, `resvg`, `realfft`, `rustfft`, `hikari-ass`, `hikari-override-tags` (as both Bun and Zed do) makes local debug runs much snappier with zero release impact.

### 2.3 Why HikariSub CANNOT Copy `panic = "abort"` / `-fno-unwind-tables`

Bun sets `panic = "abort"`, `-C force-unwind-tables=no`, `--no-eh-frame-hdr`, and `strip -R .eh_frame` (`Cargo.toml:183`, `scripts/build/rust.ts:594`, `scripts/build/flags.ts:526-533,1896`).

**Hard constraint in HikariSub (`origin/main`):**
- `docs/rewrite/spikes/lua.md:14`: `hikari-lua-helper` (`mlua = "=0.12.3"` + patched vcpkg LuaJIT) **requires `panic = "unwind"`** on both Linux x64 (DWARF `.eh_frame`) and Windows x64 MSVC (Win64 SEH); under `panic = "abort"`, any Lua error through `mlua` callbacks immediately aborts (`SIGABRT` / `0xC0000409`).
- `src/app/src/main.rs:3`: `#[cfg(not(panic = "unwind"))] compile_error!("hikarisub must be built with panic = \"unwind\" (#1884)");`.
- Because `hikarisub` and `hikari-lua-helper` share `[profile.release]` and `[profile.dist]` in the workspace root `Cargo.toml`, **never set `panic = "abort"` globally**. Even splitting `hikarisub` onto its own abort profile would require auditing all `std::panic::catch_unwind` boundaries in `gpui`, `wasmtime`, and `hikari-os-hooks` crash handling first — low ROI for the risk.

### 2.4 IR PGO (`-C profile-generate` / `-C profile-use`)

Bun wires full LLVM IR PGO in [`scripts/build/flags.ts#L675-L689`](https://github.com/oven-sh/bun/blob/main/scripts/build/flags.ts). For HikariSub, this is unusually practical **post-beta.7** because the repo already has deterministic headless blackbox drivers (`tools/perf/blackbox-app.py`, `blackbox-search-export.py`, `blackbox-video-playback.py`, `blackbox-audio.py`) that exercise startup, 50k–200k file open, grid scroll, search/replace, export, video playback, and audio waveform rendering. Defer to Tier 2/3 because it adds a two-pass build step to `package-linux.yml` / `package-windows.yml`.

---

## 3. Data Structures, Hashing, Memory Pressure & Hygiene Optimizations

### 3.1 Out-of-Line `FxHasher` + Eliminating SipHash 1-3 on Internal Hot Maps

**What Bun does:**
- [`clippy.toml`](https://github.com/oven-sh/bun/blob/main/clippy.toml) bans `std::collections::HashMap` and `HashSet` workspace-wide (SipHash 1-3 is cryptographic DoS protection meant for untrusted HTTP keys, unnecessarily slow for internal maps).
- [`src/hash/fx.rs`](https://github.com/oven-sh/bun/blob/main/src/hash/fx.rs) wraps `rustc_hash::FxHasher` with one tiny trick:
  ```rust
  #[inline(never)]
  fn write_bytes(mut hasher: rustc_hash::FxHasher, bytes: &[u8]) -> rustc_hash::FxHasher {
      hasher.write(bytes);
      hasher
  }
  ```
  Bun's doc comment explains why: *"Inlined, it's 300 bytes of code for every map whose keys are strings."* Integer keys stay `#[inline]` (1–2 instructions), while byte/string hashing stays out-of-line so binary size and I-cache don't bloat across hundreds of string-keyed maps!

**HikariSub fit (Tier 1):**
- `origin/main:Cargo.lock` **already contains `rustc-hash`, `foldhash`, `ahash`, and `hashbrown`** (zero new crates to audit or license-check!).
- Yet `origin/main` still uses `std::collections::HashMap` across performance-sensitive internal crates: `src/document/src/store.rs`, `src/document/src/groups.rs`, `src/grid-core/src/minimap.rs`, `src/fonts/src/faces.rs`, `src/ass/src/clipboard_rows.rs`, `src/dock/`, `src/api/src/registry.rs`, `src/audio-core/` (`spectrum.rs`, `karaoke_split.rs`, `vocal_onsets.rs`).
- Replacing `std::collections::HashMap` with a tiny `FxHashMap` alias (using Bun's `#[inline(never)] write_bytes` wrapper for `&str`/`String` keys, or `foldhash::fast::FixedState` for non-adversarial maps) speeds up hot lookups and shrinks binary size. Keep randomized `HashMap` only for untrusted external inputs (e.g., network/MCP/HTTP headers in `hikari-ai`).

### 3.2 OS Memory Pressure Notifications (`process.on("memoryPressure")`)

**What Bun 1.4 does ([`bun.com/blog/bun-v1.4`](https://bun.com/blog/bun-v1.4)):**
Listens directly to OS low-memory signals on all three desktop platforms:
- **Linux:** Writes a PSI trigger to `/proc/pressure/memory` (or cgroup `memory.pressure`) and watches it with `epoll` for `EPOLLPRI`.
- **Windows:** `CreateMemoryResourceNotification(LowMemoryResourceNotification)` waited via `RegisterWaitForSingleObject`.
- **macOS:** `kqueue` with `EVFILT_MEMORYSTATUS`.

**HikariSub fit (Tier 2 — very strong desktop UX win):**
HikariSub keeps several large, pure-cache, safely reconstructible memory pools: decoded video frame LRU cache (`hikari-video`), `libass` glyph/bitmap cache (`hikari-libass`), waveform peak pyramid (`hikari-peak-pyramid`), SVG/icon cache (`hikari-icon-cache`), and font catalogs (`hikari-fonts`). Adding a lightweight `MemoryPressureWatcher` in `hikari-os-hooks` (Linux PSI + Windows `CreateMemoryResourceNotification`) that triggers cache eviction + `mimalloc::collect(false)` + `trim_freed_memory()` protects users on 8–16 GB laptops from OOM kills when editing heavy 1080p/4K scripts.

### 3.3 Compact Containers (`BabyVec`, `SmallVec`, `u32` Indices, SoA)

**What Bun does:**
- [`src/bun_alloc/baby_vec.rs`](https://github.com/oven-sh/bun/blob/main/src/bun_alloc/baby_vec.rs): `BabyVec<T>` stores `(NonNull<T>, u32, u32)` = **16 bytes** instead of `Vec<T>`'s **24 bytes**, saving 8 bytes on every embedded list inside AST/column nodes.
- [`src/collections/multi_array_list.rs`](https://github.com/oven-sh/bun/blob/main/src/collections/multi_array_list.rs) & [`src/bun_alloc/stack_fallback.rs`](https://github.com/oven-sh/bun/blob/main/src/bun_alloc/stack_fallback.rs): Structure-of-Arrays (SoA) storage for hot columnar scans and stack-first scratch buffers to avoid heap trips on small temporary strings/slices.

**HikariSub fit (Tier 2 — measure with DHAT first):**
- For 50k–200k-line subtitle files (`app.open.200k`, `blackbox.memory.*`, `ui.grid_paint.50k`), per-line metadata structs (`hikari-document`, `hikari-ass`, `hikari-line-measures`, `hikari-grid-core`) dominate working-set RAM and L2/L3 cache footprint.
- `smallvec` is already in `origin/main:Cargo.toml`! Auditing per-line structs with DHAT (`perf-heap.yml`) for oversized `Vec`/`String`/`Option<Box<...>>` fields, using `u32` line indices / compact `SmallVec` / `Box<str>` (16 B vs `String`'s 24 B!) for immutable fields, and using stack scratch buffers inside `blackbox.search.*` and `blackbox.export.srt` directly shrinks both peak RSS and per-line allocation counts.

### 3.4 Performance-Enforcing `clippy` Lints & `unreachable_pub = "deny"`

**What Bun does ([`oven-sh/bun/Cargo.toml#L247-L300`](https://github.com/oven-sh/bun/blob/main/Cargo.toml)):**
- `unreachable_pub = "deny"` across internal workspace crates: *"Every crate in this workspace is an internal implementation detail of one binary, so `pub` is a claim that another crate imports the item. If it doesn't, write `pub(crate)` — that keeps the item under `dead_code` analysis."*
- Denies 18 performance & heap-bloat Clippy lints workspace-wide: `redundant_clone`, `unnecessary_to_owned`, `needless_collect`, `or_fun_call`, `assigning_clones`, `implicit_clone`, `iter_overeager_cloned`, `map_clone`, `trivially_copy_pass_by_ref`, `large_types_passed_by_value`, `large_enum_variant`, `large_unopt_stack_frames`, `vec_init_then_push`, `format_collect`, `manual_memcpy`, `needless_pass_by_value`, `vec_box`, `boxed_local` (with thresholds in `clippy.toml`: `enum-variant-size-threshold = 128`, `pass-by-value-size-limit = 64`).

**HikariSub fit (Tier 1):**
`origin/main:Cargo.toml:146-148` currently only sets `clippy::all = "deny"` and `undocumented_unsafe_blocks = "deny"`. Enabling a curated subset of `clippy::perf` + `redundant_clone` + `needless_collect` + `large_enum_variant` + `vec_box` + `unreachable_pub` catches accidental clones, extra `Vec` allocations, and enum bloat at PR time with zero runtime cost.

### 3.5 Lazy Zstd-Compressed Static Data (`src/icu_data`) & SIMD (`src/highway`)

- **Compressed static data ([`src/icu_data/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/icu_data/lib.rs)):** Bun zstd-compresses ICU data tables with a shared dictionary and decompresses small items on demand, shrinking binary size and cold startup RSS. HikariSub embeds `icu_segmenter = { version = "=2.4.0", features = ["compiled_data"] }` (`origin/main:Cargo.toml:30`), Fluent `.ftl` bundles, and icon assets. **Measure `.rodata` first** (`readelf -S target/dist/hikarisub` / `cargo-bloat`) before adding decompression machinery — if `icu_segmenter`'s compiled data is only a few hundred KiB, it isn't worth the complexity; if it's multi-MiB, lazy loading or trimming unused scripts pays off.
- **SIMD ([`src/highway/`](https://github.com/oven-sh/bun/tree/main/src/highway)):** Bun bridges Google's C++ Highway library for runtime AVX2/AVX-512/NEON dispatch on compression and JSON/XML/JS scanning, and sets `-march=nehalem` (SSE4.2) on x86_64. For HikariSub, heavy codecs/rasterizers (`FFmpeg`, `libass`, `PCRE2`) already carry hand-tuned runtime SIMD, and `memchr` (already in `origin/main:Cargo.toml`) already dispatches AVX2/SSE2/NEON in pure Rust. Do **not** pull in C++ Highway; focus pure-Rust slice/SIMD improvements on measured hotspots (`video_source.rs` pixel packing, `peak-pyramid`, `find_replace.rs`, `srt.rs`).

### 3.6 Beyond Malloc: Bun's Other Custom Rust Optimization Systems (Nov–Dec 2026)

Inspecting `oven-sh/bun`'s crates, source lints (`test/internal/source-lints/`), and November–December 2026 PRs reveals a systematic **seven-part Rust optimization architecture** completely independent of `bun_malloc`:

#### A. Hot-Struct Shrinking, Cold-Field Splitting & Bit-Packing (Biggest RAM + Load-Time Win for HikariSub!)

**What Bun does:**
- [`oven-sh/bun#50596`](https://github.com/oven-sh/bun/pull/50596) (2026-12-13): Shrinking a hot diagnostic struct `Message` from **232 → 160 bytes** + borrowing static strings + replacing a per-variable struct with 1 bit cut peak memory from **2,737 → 118 MB** and **505 → 406 MB**.
- [`oven-sh/bun#50666`](https://github.com/oven-sh/bun/pull/50666) (2026-12-14): Split cold/output fields (`ChunkOutput`) out of the hot `Chunk` struct so read-only passes share compact `&[Chunk]`.
- [`oven-sh/bun#50550`](https://github.com/oven-sh/bun/pull/50550)–`#50588`: Replaced `bool` clusters and paired `Option`s with compact enums across the entire workspace.

**Direct HikariSub discovery (`origin/main:src/subtitle/src/line.rs:28-59` + `time.rs:233-243`):**
Every single subtitle line (`hikari_subtitle::Line`) currently carries **16 `Vec` fields** (each 24 bytes inline), **4 rare `Option` fields**, **6 `bool`s**, and **6 `IntField`/`TimeField` structs** (each `{ lexeme: Vec<u8>, value: i64/DocumentTime }` = **32 bytes + a separate heap allocation**):
- **Inline struct size (*inference*):** `size_of::<Line>()` is roughly **~496–512 bytes per line** (~100 MiB just for struct bodies at 200k lines!).
- **Per-line heap allocations (*inference*):** Up to **8 separate `malloc` calls per line** (`layer.lexeme`, `start.lexeme`, `end.lexeme`, `margin_left.lexeme`, `margin_right.lexeme`, `margin_vertical.lexeme`, `style`, `text` — plus `Arc<Line>` = `SharedLine`) = **up to ~1.6 million heap allocations** when loading a 200k-line file (`app.open.200k`)!
- **Applying Bun's pattern to `Line` (*inference*, **UNVERIFIED**):**
  1. **Cold-field split (`Option<Box<LineRare>>` = 8 B):** Move the 9 rarely-populated fields (`outer_groups`, `cue_number`, `start_frame`, `end_frame`, `original_span`, `translation`, `generated_from`, `extradata_ids`, `extra` — ~208 B, empty/`None` on >95% of ASS dialogue lines) into `Option<Box<LineRare>>`.
  2. **Canonical-lexeme omission or inline tiny buffer for `IntField`/`TimeField`:** If a parsed integer (`"0"`, `"10"`) or timestamp (`"0:01:23.45"`) matches canonical ASCII formatting of `value`, store **zero heap allocation** (`Option<Box<[u8]>>` = `None`, only allocating a lexeme when the authored bytes are non-canonical like `"00"` or whitespace-padded!). That alone eliminates **6 of 8 `malloc`s per line** (~1.2 million fewer allocations in `app.open.200k`) while preserving 100% byte-exact saves!
  3. **Intern/share `style` (`Arc<[u8]>` or `u32` style symbol ID) & `Box<[u8]>` (16 B vs `Vec<u8>` 24 B) for immutable `text`/`actor`/`effect`:** `"Default"` is repeated across tens of thousands of lines; sharing it eliminates another 200k heap allocations.
  4. **Bit-pack the 6 `bool`s + 2 small enums** into a single `u16` flag word.
  - Expected result (*inference*): `size_of::<Line>()` drops **~500 B → ~96–128 B (~4× smaller)**, cutting 200k-line memory by **~80–120 MiB** and slashing `app.open.50k`/`200k` load time, undo footprint, and L2/L3 cache misses in `ui.grid_paint` & `find_replace`.

#### B. De-Monomorphization: Shared Non-Generic Sorts, Printers & Cold `#[inline(never)]`

**What Bun does:**
- **Compile sorts once ([`src/sort/`](https://github.com/oven-sh/bun/tree/main/src/sort), [`oven-sh/bun#50282`](https://github.com/oven-sh/bun/pull/50282)):** Every distinct `slice::sort*` element/comparator pair instantiates **5–17 KB** of `driftsort`. Across 296 sort sites, Bun had **1.9 MB of duplicated sort code**. Moving every crate onto `bun_sort` (`SortByNumber` for integer/bit-packed keys with zero indirect calls, `SortByText` using 11-byte packed `TextPart` prefixes, and `SharedSort` sorting `u32` indices via a single `dyn Compare` + in-place permutation) cut binary size by **1.1–1.4 MB** with **0.00% to −0.32% instructions** (slightly *faster* on multi-threaded `bun check` from I-cache relief!), enforced permanently by [`shared-sorts.test.ts`](https://github.com/oven-sh/bun/blob/main/test/internal/source-lints/shared-sorts.test.ts).
- **Compile printers/writers once ([`oven-sh/bun#50296`](https://github.com/oven-sh/bun/pull/50296)):** De-monomorphizing the JS printer (compiled 1× instead of 5× across generic config/writer modes) saved **~1 MB** and cut instructions **2.5%–6.4%**.
- **Un-inline cold functions ([`oven-sh/bun#50620`](https://github.com/oven-sh/bun/pull/50620)):** Adding `#[inline(never)]` to just 27 non-hot functions (wrappers around syscalls/allocations copied into dozens/hundreds of callers) cut **159 KB** of `.text` with `< 0.09%` impact.
- **Shared bounds-check failure path ([`oven-sh/bun#50289`](https://github.com/oven-sh/bun/pull/50289)):** Routing repeated panic/bounds-check failure blocks to a single cold helper trims `.text` and `.rodata`.

**HikariSub audit (`origin/main`):**
- `origin/main` currently has **191 `sort*` call sites** and **239 `#[inline]` / `#[inline(always)]` attributes** in `src/*/src/`.
- A tiny shared `sort_indices_by` helper (zero `unsafe` required!) for non-hot UI/model sorts (`explorer`, `quick_pick`, `style_manager_panel`, `problems_panel`, `vcs`, `updates`) plus auditing `#[inline]` on cold I/O/error wrappers with `cargo-bloat` can reclaim **~0.8–2 MB** of `.text` and speed up incremental builds (*inference*).

#### C. `mordant` — Bun's Open-Source Whole-Workspace Rust MIR Analyzer

**What Bun built ([`oven-sh/bun#50560`](https://github.com/oven-sh/bun/pull/50560), [`#50615`](https://github.com/oven-sh/bun/pull/50615), Dec 13, 2026):**
Bun built an MIT-licensed, whole-workspace Rust MIR analyzer (`tools/mordant` in `oven-sh/bun`, explicitly decoupled from Bun via `mordant.toml` so external projects can run it!) that inspects every crate together and flags:
- `generic_body_not_generic` — monomorphized generic code weighed by total copies across all crates.
- `const_param_copies_code` — const generics duplicating large bodies to decide little.
- `duplicate_body` / `reimplemented_helper` — identical functions copied across crates.
- `bool_cluster`, `bool_beside_option`, `options_as_enum`, `derived_field`, `field_valid_only_when` — struct/state bloat that turns invalid states into extra bytes.

**HikariSub fit (Tier 2 audit tool):** Running `mordant` offline once against HikariSub's 107-crate workspace (`closed-workspace = true` since `publish = false`) would automatically produce a ranked list of generic code bloat and struct-packing wins across `hikari-*` without adding any dependency to HikariSub.

#### D. Banning Scalar Byte-Search Loops (`byte-search.test.ts`) + Const `.rodata` Lookup Tables

**What Bun does:**
- [`test/internal/source-lints/byte-search.test.ts`](https://github.com/oven-sh/bun/blob/main/test/internal/source-lints/byte-search.test.ts): Bans `&[u8]` scalar searches like `.iter().position(|&b| b == b'x')`, `.contains(&b'x')`, `.split(|&b| b == b'x')`, `.iter().any(|&b| b == b'x')` because libcore compiles them to 1-byte scalar loops instead of SIMD.
- [`src/bun_core/comptime_string_map.rs`](https://github.com/oven-sh/bun/blob/main/src/bun_core/comptime_string_map.rs) & [`src/base64/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/base64/lib.rs): Builds compile-time `.rodata` lookup tables so hot token/tag dispatch has zero runtime initialization (`OnceLock`) and zero linear scans.

**Direct HikariSub findings (`origin/main`):**
- `origin/main` has **115 scalar byte-literal `.iter().position/rposition/any/all` loops** in `src/*/src/` — even though **`memchr = "=2.8.4"` (runtime-dispatched AVX2/SSE2/NEON) is ALREADY in `Cargo.toml`**!
- `src/export/src/flat.rs:64` stores `const TAGS: [&[u8]; 53]` (53 ASS override tag names) and `type StyleMap = BTreeMap<Vec<u8>, StyleValues>` alongside nested `Vec<Vec<Piece>>` (`Piece { text: Vec<u8>, ... }`) — directly contributing to `blackbox.export.srt.50k` running at **67.88 ms** vs **10.35 ms** for ASS export in QW8! Replacing `StyleMap` with `FxHashMap<&[u8], &StyleValues>`, indexing `TAGS` by first byte/const table, using `memchr`/`memchr2`/`memmem::Finder` in `ass`, `override-tags`, `find_replace.rs`, and `export/flat.rs`, and reusing scratch buffers targets all three QW8 under-floor search/export rows at once (*inference*).

#### E. Thread-Local `Spare` Scratch Pools & Fixed Bitset Object Pools (`HiveArray`)

**What Bun does:**
- [`src/deflate/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/deflate/lib.rs), [`src/zstd/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/zstd/lib.rs), [`src/brotli/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/brotli/lib.rs): Every hot encoder/decoder reuses a bounded thread-local `Spare` / `SpareTables` scratch buffer (e.g., `< 500 KiB` in `bun_deflate`) with an explicit `free_spare_memory()` hook called on idle/memory pressure — eliminating repeated large `Vec` allocations/page-faults on every invocation.
- [`src/collections/hive_array.rs`](https://github.com/oven-sh/bun/blob/main/src/collections/hive_array.rs): Fixed-capacity slab pools backed by a compact `HiveBitSet` (`[Cell<usize>; 32]` up to 2048 slots) so hot transient objects never hit `Box::new`.

**Direct HikariSub fit (Tier 1 hotspot fix):**
- `src/app/src/video_source.rs` currently allocates fresh **8.3 MB `Vec<u8>`** buffers on every 1080p frame during `blackbox.video.playback.1080p` (where QW8 measured `5.54 ms/frame`, only `0.71 ms` above the `4.83 ms` floor!). Reusing a bounded 2–3 slot frame-buffer pool (released on video close / memory pressure) eliminates both the allocation and Linux page-fault/zero-fill cost on every frame.
- Same pattern applies to `find_replace.rs` (reusing UTF-16/scratch `Vec`s across 50k lines instead of allocating per line) and `export/flat.rs` (single flat `Vec<u8>` arena + `(offset, len)` spans instead of per-`Piece` `Vec<u8>`).

#### F. Fallible Allocation on Untrusted Inputs (`refusable-memory.test.ts`) + Removing Infallible Panics

**What Bun does:**
- [`test/internal/source-lints/refusable-memory.test.ts`](https://github.com/oven-sh/bun/blob/main/test/internal/source-lints/refusable-memory.test.ts): In every crate that parses untrusted files/images/archives (`png`, `jpeg`, `webp`, `zip`, `zlib`, `brotli`, `deflate`, `icu`), Bun bans abort-on-OOM methods (`Vec::with_capacity`, `reserve`, `to_vec`, `clone`, `collect`, `vec![]`, `format!`) and requires `try_reserve()` / `try_reserve_exact()`, plus `#![deny(clippy::indexing_slicing, clippy::unwrap_used, clippy::expect_used, clippy::panic)]` (`src/deflate/lib.rs:5-11`, `src/png/lib.rs:5-11`).
- [`oven-sh/bun#50607`](https://github.com/oven-sh/bun/pull/50607) & [`#50609`](https://github.com/oven-sh/bun/pull/50609) (2026-12-13): Removed **857 infallible `unwrap`/`expect`/`unreachable!`** calls (introducing `PushFmt` for infallible `write!` into `Vec`/`String`, `bytes_at`, and `LosslessFrom`), trimming `.text` and removing panic-edge interference with LLVM optimization.

**HikariSub fit (Tier 2):**
HikariSub opens untrusted `.ass`, `.srt`, `.sup`, embedded font attachment, and media files directly. Using `try_reserve_exact` on header-driven sizes in `hikari-ass`, `hikari-subtitle::attachments`, and `hikari-media-protocol` prevents a corrupt/malicious file from aborting the editor and losing unsaved work.

#### G. Algorithmic, Diff, Spelling & Syscall Disciplines (`text_diff`, `#50594`, `#50600`, `#50610`, `src/sys/`)

Four concrete patterns from Bun's December 2026 optimization PRs map directly onto HikariSub subsystems:
1. **Bit-parallel Myers + skeleton diff ([`src/text_diff/lib.rs`](https://github.com/oven-sh/bun/blob/main/src/text_diff/lib.rs)):** Work-bounded linear-space Myers that switches to bit-vector search (`bit_rows.rs` / `bits.rs`) and unique-line skeleton cuts when edit distance is large — never hits quadratic cliffs. Directly relevant to `src/vcs/src/ass_diff.rs` and `src/tools/src/subtitle_comparison.rs` on large scripts.
2. **Subsequence pre-filtering for spell-check suggestions ([`oven-sh/bun#50594`](https://github.com/oven-sh/bun/pull/50594)):** Pre-filtering edit-distance candidates by common subsequence cut suggestion instructions by **−26.8%** with identical output across 2.1M pairs. Directly applicable if `hikari-spelling` / `hikari-spelling-ui` runs fuzzy/edit-distance ranking.
3. **Systematic `n / 2n / 4n` quadratic-time sweeps ([`oven-sh/bun#50600`](https://github.com/oven-sh/bun/pull/50600)):** Bun found and eliminated 15 hidden O(n²) loops (`0.14s → 0.44s → 1.85s` at `n/2n/4n`) by testing scaling curves; running a `10k / 20k / 40k` scaling check across HikariSub's `tools`, `export`, and `grid-core` operations catches quadratic regressions early.
4. **Syscall minimization ([`oven-sh/bun#50610`](https://github.com/oven-sh/bun/pull/50610), [`src/sys/copy_file.rs`](https://github.com/oven-sh/bun/blob/main/src/sys/copy_file.rs), [`src/sys/memory_limit.rs`](https://github.com/oven-sh/bun/blob/main/src/sys/memory_limit.rs)):** Removing 2 redundant socket syscalls per request saved **14% CPU** in `#50610`. In HikariSub, auditing hot IPC framing (`hikari-helper-framing`, `hikari-media-protocol`, `hikari-lua-protocol`) for batched `writev`/buffered writes and using `copy_file_range`/`clonefile` for backup/atomic save copies avoids unnecessary kernel crossings and memory copies.
5. **Safe-Rust + SIMD compression/image codecs ([`#49187`](https://github.com/oven-sh/bun/pull/49187), [`#49035`](https://github.com/oven-sh/bun/pull/49035), [`#49024`](https://github.com/oven-sh/bun/pull/49024), [`#49603`](https://github.com/oven-sh/bun/pull/49603), [`#49979`](https://github.com/oven-sh/bun/pull/49979)):** Bun replaced `zlib-ng`, `brotli`, `libzstd`, `libspng`, and `libjpeg-turbo` with `#![forbid(unsafe_code)]` Rust + Highway SIMD kernels (`2×–7.8×` faster compression). **Skip for HikariSub:** HikariSub's media codecs are FFmpeg (`ffms2`), not gzip/brotli/JPEG throughput.

### 3.7 What to Explicitly Skip

- **`bun_threading::Mutex`** ([`src/threading/Mutex.rs`](https://github.com/oven-sh/bun/blob/main/src/threading/Mutex.rs)): A non-RAII Zig-port compatibility mutex over futex/SRWLOCK. Rust's `std::sync::Mutex` (already futex-based on Linux since Rust 1.62 and SRWLOCK-based on Windows) and `parking_lot` (already in `Cargo.lock`) are safer and equally fast.
- **`bun_pod`** ([`src/pod/README.md`](https://github.com/oven-sh/bun/blob/main/src/pod/README.md)): Zero-dep `bytemuck` replacement relying on nightly `#![feature(type_info)]`. HikariSub already has `bytemuck` and `zerocopy` in `Cargo.lock`.
- **`-Z build-std`, `-C panic=immediate-abort`, and `no-std-stdio` ([`scripts/build/rust.ts#L689-L733`](https://github.com/oven-sh/bun/blob/main/scripts/build/rust.ts), [`no-std-stdio.test.ts`](https://github.com/oven-sh/bun/blob/main/test/internal/source-lints/no-std-stdio.test.ts)):** Requires nightly Rust (`rust-src`), incompatible with HikariSub's pinned stable `1.100.1` toolchain (and HikariSub already links `libgcc_s`/unwinding for `#1884`).

---

## 4. Recommended Implementation Sequence for HikariSub

All changes should be staged as small, independently benchmarked PRs **after Quiet Window 8 closes**, measured against the existing `docs/rewrite/perf.md` blackbox + microbenchmark + DHAT (`perf-heap.yml`) + packaging (`package-linux.yml`, `package-windows.yml`) gates:

1. **PR 1 — Build profile ThinLTO + `codegen-units = 1`:**
   - Update `[profile.dist]` (and evaluate `[profile.release]` with `hikari-app` override) in `Cargo.toml` to `lto = "thin"`, `codegen-units = 1`.
   - Measure: stripped & unstripped `hikarisub` size, `package-linux.yml` Cymbal `.debug` size (must stay under 512 MiB cap) and build time, plus QW8 blackbox suite (`app.startup.warm`, `ui.grid_paint.50k`, `blackbox.search.*`, `blackbox.export.*`, `blackbox.video.playback.1080p`).
2. **PR 2 — `microsoft/mimalloc` `v3.7.2` `#[global_allocator]` + idle/close purge + `hikari-os-hooks` wiring:**
   - Add `mimalloc = { git = "https://github.com/microsoft/mimalloc", tag = "v3.7.2" }` (default features, NO `override`) to `src/app/Cargo.toml` (gated off under `dhat-heap`), set `#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;` in `src/app/src/main.rs`.
   - At startup in `main()`: call `hikari_os_hooks::cap_arenas(2)` (Linux glibc C-heap cap) and `mimalloc::option_set(Option::PurgeDelay, 100)`.
   - On document close, video unload, and UI idle timer (~2 s after activity): call `mimalloc::collect(false)` + `hikari_os_hooks::trim_freed_memory()`.
   - Verify: `deny.toml` license check (MIT), AlmaLinux 9 `glibc <= 2.34` check (`package-linux.yml`), Windows MSVC build (`package-windows.yml`), `blackbox.memory.first_frame`, `blackbox.memory.steady_idle`, `app.memory_cycle.G_V`, and `app.open.200k`.
3. **PR 3 — Hot-path scratch pooling, `memchr` SIMD scanning & out-of-line `FxHashMap` (directly targets QW8 under-floor rows):**
   - Reuse frame buffers in `src/app/src/video_source.rs` (eliminates 8.3 MB/frame `Vec<u8>` churn in `blackbox.video.playback.1080p`).
   - Replace `BTreeMap<Vec<u8>, _>` + per-`Piece` `Vec<u8>` + linear `TAGS` scan in `src/export/src/flat.rs` (`blackbox.export.srt.50k`), and reuse scratch buffers + `memchr`/`memmem::Finder` in `src/tools/src/find_replace.rs` (`blackbox.search.{plain,regex}.50k`).
   - Add a shared out-of-line `FxHashMap`/`FxHashSet` (`#[inline(never)] write_bytes`) and swap hot internal `std::collections::HashMap` sites in `document`, `ass`, `grid-core`, `fonts`, `dock`, `audio-core`; replace hot scalar byte-literal `.iter().position/any` loops with `memchr`.
4. **PR 4 — Shrink `hikari_subtitle::Line` (cold-field `Option<Box<LineRare>>` + canonical-lexeme omission + shared style + packed flags):**
   - Cut `size_of::<Line>()` from ~500 B to ~96–128 B and eliminate ~6 of 8 per-line heap allocations (~1.2M fewer `malloc`s on `app.open.200k`) while preserving 100% byte-exact ASS/SRT round-trip tests.
5. **PR 5 (Tier 2, after measuring PR 1–4) — Binary-size & hygiene pass + OS Memory Pressure:**
   - Enable curated `clippy::perf` lints + `redundant_clone` + `large_enum_variant` + `vec_box` + `unreachable_pub`.
   - Run `cargo-bloat` and optionally `mordant` offline to guide shared `sort_indices_by` (191 `sort*` sites), `#[inline(never)]` on cold wrappers (239 `#[inline]` sites), cold-crate `opt-level = "s"`, and linker ICF (`lld --icf=safe` / MSVC `/OPT:ICF`).
   - Add Linux PSI + Windows `CreateMemoryResourceNotification` cache-eviction hooks in `hikari-os-hooks` and `try_reserve_exact` hardening on untrusted subtitle/attachment inputs.
   - Only evaluate `oven-sh/mimalloc` (`scavenger.c`) or Linux `mimalloc` `override` if PR 2 still leaves measurable idle RSS retention.
