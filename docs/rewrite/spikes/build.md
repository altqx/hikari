# Spike: GPUI build rules, licences and size

Phase 0 spike for `#1880` (tracker `#1886`, owner decisions Q1139 and Q1143). Researched and measured on 2026-12-10 and 2026-12-11 against branch `spike/build` (`fe707b9a9`, workspace `spikes/build/`).

## Verdict per platform

| Platform / check | Verdict | Summary |
| --- | --- | --- |
| Linux floor (AlmaLinux 9.8, glibc 2.34) | **go** | Offline (`--network=none`) `cargo build --release --frozen` succeeds in 6 m 17 s (`CARGO_BUILD_JOBS=2`, 6 GiB container cap). Binary is 37.07 MiB unstripped / 27.17 MiB stripped; `readelf -V` maxes out at `GLIBC_2.34`, `GCC_4.2.0`, zero `GLIBCXX_*`. |
| Linux host (Arch/Omarchy, sapphire) | **go** | Offline `--frozen` build succeeds in ~6 m (`out/cargo/ph` = 1.6 GiB). Under `vx11` (hardware Vulkan, GTX 1070 Ti), 20 fresh startups hit p50 170.42 ms / p95 180.59 ms (Xvfb-bound) and first-frame Pss 124.99 MiB vs today's `hikarisub` 786.24 ms and 219.38 MiB. |
| `cargo-deny` (licences, bans, sources, advisories) | **go with reviewed skip list** | All licences are GPL-3.0-or-later compatible (`+Unicode-3.0`, `+CC0-1.0` for GPUI alone; `+0BSD`, `+BSL-1.0` with `gpui-kit`). `advisories ok` on both graphs. Duplicate skip list: 18 crates (19 entries) for `gpui =0.3.0` alone; +16 crates (+16 entries, 34 crates / 35 entries total) with `gpui-kit @ 38686fcff`. |
| Windows x64 (latest MSVC) | **go** | Offline `--frozen --offline` release build succeeds on Winix `windows-dev` (Visual Studio `18.10.3`, MSVC `14.51.36231`, SDK `10.0.26100.0`, `fxc.exe` on PATH) in 4 m 15 s (`CARGO_BUILD_JOBS=3`). Binary is **11.67 MiB** (`.pdb` 5.83 MiB), `out/cargo/ph-win` = 1.06 GiB, 33 OS/CRT DLLs (0 Qt, 0 `MSVCP140.dll`). Launches cleanly on WARP (**software/WARP**): `first_frame_ms` p50 108.10 ms, 2 s idle median `WorkingSet64` 36.60 MiB / `PrivateMemorySize64` 18.37 MiB. |

## Setup and pins

- **Toolchain:** Rust `1.100.1` (`rust-toolchain.toml`, `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`), `cargo-deny 0.22.2`.
- **Spike workspaces (unmerged, on `origin/spike/build` `fe707b9a9`):**
  - `spikes/build/`: `gpui = "=0.3.0"`, `gpui_platform = "=0.3.0"` from crates.io (`features = ["wayland", "x11"]` on Linux, default D3D11 on Windows). `#![forbid(unsafe_code)]`, zero extra dependencies. Opens an 800×600 window, logs `window.gpu_specs()`, writes `HIKARISUB_PERF_TRACE` (`process_start`, `first_frame`, `memory.first_frame`, `idle`, `memory.idle`) and supports `--quit-after-first-frame` and `--idle-ms N`.
  - `spikes/build/with-kit/`: adds `gpui-kit` from `https://github.com/longbridge/gpui-component` pinned to approved commit `38686fcff7d9c1224bfe327c2cf4c4c9d9bd337f` (lockfile + `cargo-deny` audit only).
- **Machines and adapters:**
  - **sapphire:** AMD Ryzen 5 5600 (6C/12T), 31.25 GiB RAM, Omarchy (kernel `7.3.6-11-omarchy` x86_64), NVIDIA GeForce GTX 1070 Ti (`NVIDIA` Vulkan driver `580.196.11`, `is_software_emulated = false`).
  - **AlmaLinux 9 floor container:** pinned `almalinux:9@sha256:9819dc675b67b595c2b59e42be7763fca1a8bb217fa5944e04daa22e9a64db16` (`AlmaLinux 9.8 (Olive Jaguar)`, glibc `2.34`, `gcc-toolset-14` `14.2.1 20250110`), run under `podman --memory=6g --network=none`.
  - **Windows VM (Winix `windows-dev`):** Windows 11 Build `26200` (`x86_64-pc-windows-msvc`), 6 vCPUs, 12 GiB RAM, Visual Studio `18.10.3` (MSVC `14.51.36231`), Windows SDK `10.0.26100.0`, Rust `1.100.1`. Adapter: `Microsoft Basic Render Driver` (`Unknown Vendor (ID: 0x1414)`, driver `10.0.26100.9818`, **software/WARP**; note GPUI D3D11 reports `is_software_emulated = false` even for Microsoft WARP).

## Offline `--frozen` builds

### AlmaLinux 9.8 floor (`podman --memory=6g --network=none`)

`cargo fetch --locked` populated the host's `~/.cargo/registry` and `~/.cargo/git` ahead of time. The build container then mounted only `~/.cargo/registry`, `~/.cargo/git`, the `1.100.1` toolchain and `spikes/build/` **read-only**, with a fresh writable `CARGO_HOME=/cargo-home` (no `config.toml`, `RUSTC_WRAPPER=`) and `--network=none`.

- **Minimal AlmaLinux 9 dnf package list** (with `dnf-plugins-core`, `epel-release`, and `crb` enabled):
  `gcc-toolset-14-gcc`, `gcc-toolset-14-gcc-c++`, `gcc-toolset-14-binutils`, `pkgconf-pkg-config`, `libxcb-devel`, `libX11-devel`, `libxkbcommon-devel`, `libxkbcommon-x11-devel`, `wayland-devel`, `mesa-libEGL-devel`, `mesa-libGL-devel`, `fontconfig-devel`, `freetype-devel`.
  (Phase 1 adds the kept C libraries — libass, FFmpeg/FFMS2, LuaJIT, MeCab, PCRE2, fontconfig — from the SDK's vcpkg ports or floor script per Q1125/Q1126.)
- **Result:** `cargo build --release --frozen` finished in **6 m 17 s** (`377 s`, `CARGO_BUILD_JOBS=2`), target dir **1.6 GiB**.
- **Binary:** **38,870,392 B (37.07 MiB)** unstripped, **28,488,560 B (27.17 MiB)** stripped.
- **Dynamic library closure (`ldd`, 9 libraries):** `libxcb.so.1`, `libxkbcommon.so.0`, `libxkbcommon-x11.so.0`, `libxcb-xkb.so.1`, `libXau.so.6`, `libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2`. Vulkan, EGL and Wayland are loaded via `dlopen` at runtime. No Qt and no `libstdc++`.
- **Symbol floor (`readelf -V`):** max `GLIBC_2.34`, max `GCC_4.2.0`, zero `GLIBCXX_*`.

### Host Linux (sapphire)

`CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=2 cargo build --release --frozen` in a capped unit (`MemoryMax=6G`, `CARGO_TARGET_DIR=out/cargo/ph`):

- **Clean build time:** ~6 m; incremental relink of `src/main.rs`: 3.18 s.
- **Target dir:** `out/cargo/ph` = **1.6 GiB**.
- **Binary:** **38,873,240 B (37.07 MiB)** unstripped, **28,494,792 B (27.17 MiB)** stripped (`ldd` adds `libXdmcp.so.6` via Arch's `libxcb`, 10 libs total).

### Windows x64 (MSVC)

Run in Winix VM window 6 via `spikes/build/winix-build.ps1` (`job-bffe52eab2b5423d997d3348a8a95571`, exit 0, 337 s total; guest workspace cleaned in `job-589ade4e0dc74a11a500263e403b5c9a`):

- **Toolchain & shader compiler:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cl.exe` (`MSVC 14.51.36231`), `fxc.exe` found via Visual Studio env at `Windows Kits\10\bin\10.0.26100.0\x64\fxc.exe`.
- **Two-phase offline build:** `cargo fetch --locked` took **67.7 s**; `cargo build --release --frozen --offline` (`CARGO_BUILD_JOBS=3`, `RUSTC_WRAPPER=`) succeeded in **4 m 15 s (255.3 s)**.
- **Binary & target size:** **12,237,312 B (11.67 MiB)** `.exe` (`hikari-gpui-build-spike.exe`) + **6,115,328 B (5.83 MiB)** separate `.pdb`. Target dir `out/cargo/ph-win` = **1.06 GiB** (`1,135,401,215` B).
- **DLL closure (`dumpbin /dependents`, 33 DLLs):** standard Windows OS + UCRT/VCRT DLLs only (`d3d11.dll`, `dxgi.dll`, `dcomp.dll`, `dwrite.dll`, `dwmapi.dll`, `uiautomationcore.dll`, `icuuc.dll` inbox system ICU, `VCRUNTIME140.dll`, `api-ms-win-crt-*`, `kernel32`/`user32`/`gdi32`/`ole32`/`combase`/`imm32`/`shell32`/`winmm`/etc.). Zero Qt DLLs, zero `MSVCP140.dll`, zero bundled third-party DLLs.
- **Startup & idle (**software/WARP** — `Microsoft Basic Render Driver`, PCI `0x1414`):**
  - 10 fresh `--quit-after-first-frame` runs (0/10 failures): `process_start → first_frame` (`first_frame_ms`) p50 **108.10 ms** (p95 / max **151.86 ms**); full `spawn → exit` wall time p50 **165.65 ms**, max **411.05 ms** (sample 1 cold; samples 2–10 range 144.76–210.28 ms).
  - 5 fresh `--idle-ms 2000` runs (0/5 failures, sampled externally at 1.5 s via `Get-Process`): median `WorkingSet64` **36.60 MiB** (max 46.31 MiB), median `PeakWorkingSet64` **38.43 MiB** (max 48.04 MiB), median `PrivateMemorySize64` **18.37 MiB** (max 19.32 MiB).

## `cargo-deny` audit: licences, duplicates, sources and advisories

Checked with `cargo-deny 0.22.2` against the four targets in `rust/deny.toml` (`x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`, `aarch64-unknown-linux-gnu`, `aarch64-pc-windows-msvc`), with `multiple-versions = "deny"`, `multiple-versions-include-dev = true`, `include-dev = true`, and `yanked = "deny"`.

The ready-to-adopt draft configuration is in [`build-deny.toml`](build-deny.toml) (leaving `rust/deny.toml` untouched until cutover). The old `cxx-qt` git source (`altqx/cxx-qt`) and its three `cxx-qt` skips (`codespan-reporting@0.11.1`, `unicode-width@0.1.14`; `syn@2.0.119` stays for GPUI) drop out when Qt/cxx-qt is removed.

### 1. `gpui = "=0.3.0"` + `gpui_platform = "=0.3.0"` alone (637 packages)

- **Sources:** crates.io only (`allow-git = []`).
- **Advisories:** `advisories ok` (0 alerts, 0 yanked).
- **Licences added over `rust/deny.toml`** (all FSF-listed GPL-3.0-or-later compatible):
  - `Unicode-3.0` — 22 ICU4X / `zerovec` / `yoke` / `litemap` / `tinystr` / `writeable` crates (already allowed via per-crate exception for `unicode-ident` today, and ICU4X is adopted by Q1126/Q1149).
  - `CC0-1.0` — `tiny-keccak@2.0.2`.
- **Duplicate-version exception list (18 crates, 19 skip entries):**

| Skipped crate | Pulled by | Newer version in graph |
| --- | --- | --- |
| `ashpd@0.13.13` | `gpui_platform_linux@0.3.0` | `0.14.3` (`oo7@0.7.3`) |
| `font-types@0.11.3` | `read-fonts@0.37.0` (`cosmic-text@0.19.0`) | `0.12.7` (`read-fonts@0.41.0`) |
| `fontdb@0.23.0` | `cosmic-text@0.19.0` | `0.24.0` (`usvg@0.49.0`) |
| `getrandom@0.3.4` | `rand_core@0.9.5` | `0.4.4` (`ashpd`, `oo7`, `tempfile`, `uuid`) |
| `harfrust@0.5.2` | `cosmic-text@0.19.0` | `0.12.0` (`usvg@0.49.0`) |
| `hashbrown@0.14.5` | `zed-xim@0.3.0` | `0.17.2` (`indexmap`, `wgpu`, `naga`) |
| `hashbrown@0.16.1` | `accesskit_consumer`, `accesskit_windows`, `gpu-allocator` | `0.17.2` (`indexmap`, `wgpu`, `naga`) |
| `miniz_oxide@0.8.9` | `exr@1.74.3`, `png@0.18.1` | `0.9.1` (`backtrace`, `flate2`) |
| `read-fonts@0.37.0` | `harfrust@0.5.2`, `skrifa@0.40.0` (`cosmic-text@0.19.0`) | `0.41.0` (`harfrust@0.12.0`, `skrifa@0.44.0`) |
| `rustc-hash@1.1.0` | `naga@31.0.1`, `wgpu-core@31.0.1` | `2.1.4` (`gpui_util`, `cosmic-text`, `taffy`) |
| `skrifa@0.40.0` | `cosmic-text@0.19.0` | `0.44.0` (`swash@0.2.10`, `usvg@0.49.0`) |
| `spin@0.9.9` | `flume@0.12.0` | `0.10.1` (`gpui@0.3.0`) |
| `syn@2.0.119` | `gpui-macros`, `derive_more-impl`, `enumflags2_derive`, `enumn` | `3.0.10` (`serde_derive`, `thiserror-impl`, `zbus_macros`, `yoke-derive`) |
| `thiserror@1.0.69` | `filedescriptor@0.8.3` | `2.0.21` (`gpui`, `wgpu-core`, `wgpu-hal`, `naga`) |
| `thiserror-impl@1.0.69` | `thiserror@1.0.69` | `2.0.21` (`thiserror@2.0.21`) |
| `windows-link@0.2.1` | `windows-sys@0.61.2`, `windows-core@0.62.2`, `jiff`, `backtrace` | `0.101.0` (`windows-sys@0.101.0`) |
| `windows-sys@0.61.2` | `async-io`, `rustix`, `socket2`, `tempfile`, `zbus` | `0.101.0` (`polling`, `async-signal`, `dirs-sys`) |
| `zbus@5.19.0` | `accesskit_unix`, `atspi`, `ashpd@0.13.13` | `6.6.0` (`ashpd@0.14.3`, `oo7`, `notify-rust`) |
| `zbus_macros@5.19.0` | `zbus@5.19.0` | `6.6.0` (`zbus@6.6.0`) |

Result with `spikes/build/deny.toml`: `bans ok, licenses ok, sources ok, advisories ok`.

### 2. Additional entries with `gpui-kit @ 38686fcff7d9c1224bfe327c2cf4c4c9d9bd337f` (840 packages total)

- **Additional source:** `allow-git = ["https://github.com/longbridge/gpui-component"]` (5 crates: `gpui-kit`, `gpui-component`, `gpui-base`, `gpui-component-macros`, `gpui-kit-assets`, until a crates.io release pins official `gpui = "=0.3.0"`). Note: `Cargo.lock` also records `gpui-fast-*` / `gpui-pre-*` optional entries from `gpui-kit`'s manifest, but none are active in the resolved target graph when using default features.
- **Advisories:** `advisories ok` (0 alerts, 0 yanked).
- **Additional licences** (FSF-listed GPL-3.0-or-later compatible):
  - `0BSD` — `enum-iterator@2.3.0`, `enum-iterator-derive@1.5.0`.
  - `BSL-1.0` — `xxhash-rust@0.8.21`.
  - (`notify@9.0.0` uses `CC0-1.0`, already listed above.)
- **Additional duplicate-version exceptions (+16 crates, +16 skip entries; 34 crates / 35 entries combined):**

| Skipped crate | Pulled by | Newer version in graph |
| --- | --- | --- |
| `bitflags@1.3.2` | `fluent-uri@0.1.4`, `globwalk@0.8.1`, `lsp-types@0.97.0` | `2.13.2` (`gpui`, `wgpu`, `wayland-client`, `calloop`) |
| `itertools@0.11.0` | `rust-i18n-support@4.2.4` (`gpui-component`) | `0.14.0` (`gpui`, `gpui-base`, `gpui-component`) |
| `jiff@0.2.46` | `gpui@0.3.0` | `1.1.1` (`gpui-base`, `gpui-component`) |
| `jiff-core@0.1.8` | `jiff@0.2.46` | `1.1.1` (`jiff@1.1.1`) |
| `jiff-tzdb@0.1.10` | `jiff-tzdb-platform@0.1.3` | `1.0.0` (`jiff-tzdb-platform@1.0.0`) |
| `jiff-tzdb-platform@0.1.3` | `jiff@0.2.46` | `1.0.0` (`jiff@1.1.1`) |
| `phf@0.11.3` | `markup5ever@0.12.1` (`gpui-component`) | `0.13.1` (`accesskit_atspi_common@0.19.1`) |
| `phf_generator@0.11.3` | `phf_codegen@0.11.3`, `string_cache_codegen@0.5.4` | `0.13.1` (`phf_macros@0.13.1`) |
| `phf_shared@0.11.3` | `phf@0.11.3`, `phf_codegen@0.11.3`, `string_cache@0.8.9` | `0.13.1` (`phf@0.13.1`, `phf_macros@0.13.1`) |
| `rand@0.8.8` | `phf_generator@0.11.3` | `0.9.5` (`gpui`, `gpui_scheduler`) |
| `rand_core@0.6.4` | `rand@0.8.8` | `0.9.5` (`rand@0.9.5`) |
| `serde_spanned@0.6.9` | `toml@0.8.23`, `toml_edit@0.22.27` (`rust-i18n-support`) | `1.1.3` (`toml@1.2.3+spec-1.1.0`) |
| `toml@0.8.23` | `rust-i18n-support@4.2.4` | `1.2.3+spec-1.1.0` (`embed-resource@3.0.12`) |
| `toml_datetime@0.6.11` | `toml@0.8.23`, `toml_edit@0.22.27` | `1.1.3+spec-1.1.0` (`toml@1.2.3`, `toml_edit@0.25.21`) |
| `toml_edit@0.22.27` | `toml@0.8.23` | `0.25.21+spec-1.1.0` (`proc-macro-crate@3.5.0`) |
| `winnow@0.7.15` | `toml_edit@0.22.27` | `1.0.5` (`zbus`, `toml@1.2.3`, `toml_edit@0.25.21`) |

Result with `spikes/build/with-kit/deny.toml`: `bans ok, licenses ok, sources ok, advisories ok`.

## Size, start-up time and idle memory vs today's `hikarisub`

Measured on **sapphire** (uncalibrated, warm page cache). The GPUI spike ran under `vx11` (private Xvfb + D-Bus) in a capped 4 GiB unit (`hk-ph-gpui-pss-m`, 0 failures across 20 startup + 5 idle runs). Even under Xvfb, wgpu selected the hardware Vulkan adapter:

- **Adapter (`window.gpu_specs()`):** `device="NVIDIA GeForce GTX 1070 Ti"`, `driver="NVIDIA"`, `info="580.196.11"`, `is_software_emulated=false`.
- **Caveats:**
  - Under `vx11`, frame presentation is Xvfb-bound (`MESA-EGL: warning: DRI3 error: Could not get DRI3 device`), so startup-to-first-frame is labelled **Xvfb-bound**.
  - The GPUI binary is an empty 800×600 window (no panels, video, subtitle engine or plugins yet), whereas `hikarisub` is the full Qt/QML shell (`docs/perf/observations/2026-12-08/beta7-sapphire/raw/perf.app-report.json`, run with `QT_QPA_PLATFORM=offscreen` under `vx11`). The numbers establish the framework floor, not the finished app.
  - `hikarisub`'s `privateMiB` reads `Pss:` from `/proc/self/smaps_rollup` (`src/backends/process_metrics.cpp`), so GPUI's `Pss:` column is the direct apples-to-apples comparison; `RssAnon` is also listed to separate app heap from shared Vulkan driver mappings (~127 MiB of GPUI's RSS is shared driver/library mappings).

| Metric | Today's `hikarisub` (Qt 6.12.1, sapphire) | GPUI `=0.3.0` spike (sapphire, `vx11`, GTX 1070 Ti Vulkan) | AlmaLinux 9.8 floor (`hikari-gpui-build-spike`) |
| --- | ---: | ---: | ---: |
| Binary size, unstripped | 134.84 MiB (`141,392,808` B) + Qt libs | 37.07 MiB (`38,873,240` B) | 37.07 MiB (`38,870,392` B) |
| Binary size, stripped | 107.40 MiB (`112,621,128` B) + Qt libs | 27.17 MiB (`28,494,792` B) | 27.17 MiB (`28,488,560` B) |
| `ldd` shared libraries | Qt6 + ICU + desktop + audio libs | 10 libs (0 Qt, 0 `libstdc++`) | 9 libs (max `GLIBC_2.34`) |
| Startup `spawn → first_frame` p50 / p95 / max (20 fresh) | 786.24 / 848.84 / 886.86 ms | 170.42 / 180.59 / 184.73 ms *(Xvfb-bound)* | — |
| Startup `process_start → first_frame` p50 / p95 (20 fresh) | 765.41 / 828.01 ms | 168.30 / 178.54 ms *(Xvfb-bound)* | — |
| First-frame RSS p50 / p95 | 240.18 / 240.36 MiB | 165.33 / 165.63 MiB | — |
| First-frame `Pss` p50 / p95 *(apples-to-apples)* | 219.38 / 219.59 MiB | 124.99 / 125.24 MiB | — |
| First-frame `RssAnon` p50 / p95 | — | 38.12 / 38.17 MiB | — |
| Idle 2 s RSS / `Pss` / `RssAnon` p50 (5 fresh) | — | 165.96 / 125.56 / 38.60 MiB | — |
| Windows `.exe` size (MSVC, release) | — | 11.67 MiB (`12,237,312` B) + 5.83 MiB `.pdb` (33 OS/CRT DLLs, 0 Qt, 0 `MSVCP140.dll`) | — |
| Windows startup `process_start → first_frame` p50 / p95 *(software/WARP, 10 fresh)* | — | 108.10 / 151.86 ms *(wall p50 165.65 ms)* | — |
| Windows idle 2 s `WorkingSet` / `PeakWS` / `Private` median *(software/WARP, 5 fresh)* | — | 36.60 / 38.43 / 18.37 MiB | — |

## What Phase 1 should build

1. **Adopt `docs/rewrite/spikes/build-deny.toml` at cutover:** move `rust/deny.toml` to the root workspace with the GPUI-only skip list (19 entries) or the GPUI + `gpui-kit` list (35 entries) depending on the docking spike's verdict, dropping the `altqx/cxx-qt` git source and its two non-`syn` skips. Re-audit whenever `gpui` or `gpui-kit` bumps so obsolete skips are removed rather than left stale.
2. **Simplify the AlmaLinux 9 floor container (`packaging/linux/floor/almalinux9.sh`):** drop Qt, CMake, and Qt-only XCB/GL/Wayland packages; keep `gcc-toolset-14`, `pkgconf-pkg-config`, `libxcb-devel`, `libX11-devel`, `libxkbcommon{,-x11}-devel`, `wayland-devel`, `mesa-lib{EGL,GL}-devel`, `fontconfig-devel`, `freetype-devel`, plus only what the kept C libraries (FFmpeg/FFMS2, libass, LuaJIT, MeCab, PCRE2) need.
3. **Keep strict two-phase offline CI:** run `cargo fetch --locked` once with network, then build with `CARGO_NET_OFFLINE=true cargo build --release --frozen` (and `--network=none` in the floor container). Keep `RUSTC_WRAPPER=` in local build units and mount only `registry/` + `git/` into containers so the host's `config.toml` cannot inject `kache`.
4. **Watch `.gitignore` for `build/`:** root `.gitignore` line 247 ignores any folder named `build/`, which silently ignores `spikes/build/` (and would hide any `src/**/build/` directory) unless anchored to `/build/`. Anchor it at cutover.
5. **Carry over the heap-peak gate to Rust:** replace CMake/C++ binaries in `.github/workflows/perf-heap.yml` and `tools/perf/heap-pass.sh` with Cargo bench/perf binaries using a Rust `#[global_allocator]` peak counter (or DHAT) while keeping `tools/perf/heap-compare.py` (+10 % and 64 KiB gate) and `rust/bench` (Callgrind +3 % gate).
6. **Windows build & software-adapter detection:** load the Visual Studio x64 environment (`fxc.exe` comes from Windows SDK `10.0.26100.0` via `vcvars64.bat`) and prepend `%USERPROFILE%\.cargo\bin` on Winix jobs. In perf/startup harnesses, treat `Microsoft Basic Render Driver` (PCI vendor `0x1414`) as software/WARP even though GPUI `=0.3.0`'s D3D11 backend currently reports `is_software_emulated = false` for it.
