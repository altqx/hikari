---
status: accepted
amends: 0008, 0013, 0015
---

# New and reworked code is Rust; C++ only where necessary

On 2026-12-05 altqx decided that from 0.1.0-beta.7 on, new code is written in Rust, and old C++ code is rewritten in Rust when it is reworked ([#1311](https://github.com/altqx/hikari/issues/1311), Q1070–Q1084). C++ stays only where it is really needed. The earlier decisions Q775–Q797 on #1311 still hold where this rule doesn't replace them. Q790 stays reversed by Q828: 0.1.0 stable doesn't wait for the whole migration. The research is in [Rust migration research](../research/rust-migration-research.md) and the [Rust migration audit](../research/rust-migration-audit.md). The build is in [build.md › Rust](../build.md#rust-1690-2026-12-05).

**Amended by [ADR 0040](0040-the-app-is-rust-on-gpui.md) (2026-12-10, Q1108–Q1150):** HikariSub is rewritten in Rust on GPUI; our own C++, QML, C++ tests, CMake, Corrosion and Qt are removed in [#1873](https://github.com/altqx/hikari/issues/1873) and the Cargo workspace moves to the repo root under `src/`. The transitional C++/Qt rules below (cxx-qt, `altqx/cxx-qt`, QML, Qt Quick scene-graph items, the CMake/Corrosion build, and `hikari-app-rs` as a single static library linked into a C++ `main`) are retired with the Qt app; our own C++ stays only as thin shims where no Rust binding exists (Q1109). The Rust engineering rules below stay in force, with two dependency-policy amendments:

- **Git dependencies:** `altqx/cxx-qt` is retired. Git dependencies are allowed only from our own forks, tagged releases of `altqx/gpui` (Q1138, Q1142) and `altqx/gpui-kit`. The second forks `longbridge/gpui-kit`, formerly `longbridge/gpui-component`, at the approved commit (Q1140; owner decision for beta.8). All other crates come from crates.io, pinned by `Cargo.lock`, fetched `--locked` and built `--frozen`.
- **`cargo-deny` duplicates (Q1143):** `multiple-versions = "deny"` stays in force with a reviewed exception list for GPUI's transitive duplicates only. Every exception names the crate, version and reason.

## The rule

- **The unit is a module, behind its existing seam** (Q1070). A module moves to Rust when a change adds behaviour or reworks its interface. A small bug fix that changes no interface stays in C++ (Q1082), unless the module is rewritten in the same release.
- **The foundation lands first** (Q1079, [#1690](https://github.com/altqx/hikari/issues/1690)). Until it passes on every OS, only C++ bug fixes and measurement baselines go ahead.
- **Code that talks to Qt or QML stays C++** until our cxx-qt fork, `altqx/cxx-qt`, passes its Qt 6.12 test (Q1071, Q786). That test is one QObject, one QML element and one list model, built with qmlcachegen on Ubuntu, Fedora, the AlmaLinux 9 floor and MSVC, and driven by our UI tests. The fork moves to an upstream release once one carries the cxx-qt #1508 fix.
- **Rust returns typed results, never sentences** (Q1072). User-facing text stays in QML (`qsTr`) or in the thin cxx-qt layer (`QCoreApplication::translate` with translator comments).
- **Versions stay 1.** The Hikari API and the plugin, Lua and media protocols don't change because a module moved.

## What stays C or C++

- **The thin C layers** over FFMS2, libass, LuaJIT, PCRE2, libsodium, Hunspell and PortAudio (Q783, Q794). The libraries stay on vcpkg. LuaJIT stays behind C, so a Lua error never unwinds through Rust (Q789).
- **The code cxx-qt generates.**
- **Qt Quick items that draw through the scene graph** (Q1081), because cxx-qt has no bindings for it: the Grid drawing, the audio display, the video tool overlay, the icon item and the node canvas. They stay thin and only draw. Their data, layout maths and caches are Rust.
- **QML** (Q788). Only the C++ types behind it move, with the same QML names and properties.

The AI sidecar (`src/ai-sidecar`) stays TypeScript on Bun under [ADR 0026](0026-hikari-ai-runs-in-a-typescript-sidecar-on-bun.md). The Rust rule covers our C++ only.

## How a port is checked

The byte-for-byte safety net (Q789, Q1077):

1. Golden outputs are recorded from the C++ before the port, from our own test inputs only.
2. While both versions exist, a test runs them side by side and compares the output byte for byte. The app ships the Rust version.
3. The C++ is deleted after one beta ships with zero differences. The goldens stay.
4. A port that produces no bytes must first pass the old C++ tests unchanged.

Every parser that moves gets a `cargo fuzz` target, with a short run in its merge bar (Q782).

## Rules for Rust code

Q1075, Q780, Q781, Q792. AGENTS.md carries the working copy.

- `rustfmt` defaults, and `clippy` with warnings as errors.
- The AGENTS.md comment rules, plus a `// SAFETY:` comment on every `unsafe` block.
- `unsafe` only in bridge crates (`rust/bridges/`). Logic crates have `#![forbid(unsafe_code)]`.
- Every bridge entry catches panics and turns them into an error that C++ must handle.
- One Rust static library per final binary, and one in the repo: `hikari-app-rs` re-exports every bridge (2026-12-07). Each static library carries its own copy of Rust's standard library, so two in one binary clash. A helper that would need its own static library would need every bridge its C++ libraries call, so it would become a copy of `hikari-app-rs`. The linker takes only the members a binary uses, so the one library costs nothing in binaries that don't call Rust. ctest `rust.one-staticlib` enforces this. The cxx-qt qualification crate is the one exception, and ctest `rust.test-only-staticlib-stays-in-tests` proves that only test binaries that link no other Rust static library reach it.
- cxx for our Qt-free C++, a plain C interface for C libraries, and cxx-qt for Qt objects and QML models. No autocxx (Q777).
- **A C library sits behind a C layer of our own, and Rust never reads a foreign struct field** (2026-12-08, [ADR 0039](0039-the-media-helper-is-rust-behind-a-c-layer-over-ffms2.md)).
  - Only opaque handles, integers, pointer-and-length pairs and our own fixed-width structs cross the layer. Those structs' sizes and offsets are asserted in C and in Rust, so a library bump that moves a field can't break Rust silently.
  - The C file sits in its bridge's folder, beside the Rust declarations.
  - Every Rust callback that C calls runs under `catch_unwind`.
- **A program we ship that runs Rust is a C++ `main` that calls `hikari_app_rs`, never a cargo-built binary** (2026-12-08, ADR 0039).
  - cargo builds only test and fuzz binaries.
  - CMake keeps the link line, the vcpkg static libraries, the licence locks, symbol upload and the MSVC runtime.
  - A cargo-built binary would carry its own standard library, so it couldn't link any C++ library that links `hikari_app_rs`.
  - The entry is a cxx export from a bridge, so no logic crate needs `unsafe`.
- A new crate needs the coordinator's sign-off in its PR, and must pass `cargo-deny`: GPL-3.0-compatible licences only, no duplicate versions (outside the reviewed exception list for GPUI's duplicates, Q1143), and crates.io only (outside the allowed git sources named in the 2026-12-10 amendment above).

## What this changes in earlier records

- **[ADR 0008](0008-stateless-cmake-workflow.md), the CMake workflow.**
  - CMake still drives the whole build. It builds the Rust workspace through Corrosion, a git submodule pinned to its release tag.
  - rustup is a declared host prerequisite, like the compiler. `rust-toolchain.toml` pins the stable toolchain, which moves at most once per beta, and a separate nightly for fuzzing only (Q1074).
  - **Nothing is vendored** (owner, 2026-12-05, replacing Q779's "vendored crates"). Crates come from crates.io, pinned by `Cargo.lock`, which names each version and checksum. Configure fetches them with `--locked`, as provisioning downloads vcpkg's sources, and the build runs `--frozen`, so it never fetches. Rust stays out of the vcpkg triplets.
  - The cxx-qt fork is a cargo git dependency on `altqx/cxx-qt`, pinned by `rev`.
  - Each binary links at most one Rust static library, `hikari-app-rs` (see the rules above).
- **[ADR 0013](0013-source-preserving-document-model.md), the Document model.**
  - The source-preserving model is unchanged. Its value records move from standard C++ to Rust types behind cxx seams, starting with the ASS reader and writer (Q785, #1676).
  - The Document then moves in one step with `EditSession` and the commands. From that step on, undo shares unchanged Lines between history steps instead of copying the whole Document.
  - Qt object ownership stays outside the core, now on the cxx-qt side.
- **[ADR 0015](0015-behavioral-and-native-test-evidence.md), test evidence.**
  - CTest stays the top runner. It calls `cargo nextest` for the Rust tests (Q776).
  - Tests of Rust code are written in Rust. Each C++ suite moves with the code it covers, and keeps running until its Rust replacement passes on the same test files.
  - Qt UI tests stay C++ until their controllers move. They then move to a single-threaded libtest-mimic harness with one QGuiApplication (Q791). No Rust bindings are written only for tests.
  - The byte-for-byte safety net and the fuzz targets above are part of a port's required evidence.

## What it costs

- **A second toolchain** on every build machine, and a second compiler in every CI job. The Q778 gates hold whenever Rust enters a shipped binary: CI minutes, package size, the existing tests unchanged, and no new runtime DLL. If a gate fails, the work stops and goes back to the owner.
- **A fork to carry.** `altqx/cxx-qt` holds our Qt 6.12 patches until upstream releases them. The patches stay small and are rebased onto each upstream release. They aren't sent upstream for now (Q787).
- **Two versions of each port** for one beta, and the side-by-side tests that compare them.
