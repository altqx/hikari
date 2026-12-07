# Moving crucial C++ paths and the tests to Rust: research for #1311

Card: [altqx/hikari#1311](https://github.com/altqx/hikari/issues/1311) (wave 10, beta.7).
Checked on 2026-11-18 against `main` at `b79059df4`.
Web claims come from primary sources and are cited inline. **UNVERIFIED** marks what I could not confirm. Lines marked *inference* are my own reasoning, not a source's.

## Summary

- **The code is already split in a way that suits Rust.** About half of `src/` has no Qt include at all: `core`, `application`, `api`, `plugins` and the helper processes, about 137 k of 265 k lines. These layers need only the plain C++ bridge `cxx`, not Qt bindings.
- **cxx-qt (KDAB) is the only maintained option that defines QObjects, properties, signals and QML elements in Rust.** It builds through CMake with Corrosion. Its docs say nothing about Qt 6.12, and its CI stops at Qt 6.10.1.
- **autocxx is archived.** Google stopped maintaining it in September 2026. Do not start on it.
- **The build constraints fit.**
  - Rust needs glibc 2.17 and Windows 10, both below our floor.
  - Rust's MSVC target uses the dynamic CRT, like our `/MD` triplets.
  - Corrosion needs CMake 3.22.
  - We already link with LLD, which cxx-qt asks for.
  - Cross-language LTO is out with GCC and MSVC, but we use no LTO today.
- **Real projects moved leaf code first, behind the existing API, and kept the old tests running on both sides until the switch.** Leaf code here means parsers, codecs and fonts. The projects are Firefox, Chromium, librsvg and fish. fish's full port of 57 k lines took about 14 months and about 7 main people.
- **"All tests in Rust" holds for Qt-free logic, not for most UI tests.**
  - The 226 GoogleTest targets can follow their code into Rust.
  - The 24 Spix workflows can become Rust clients over Spix's RPC in a test build.
  - The 120 QtTest targets and the Qt Quick tests need a Qt application on the main thread. A Rust rewrite would add bindings that exist only for tests. cxx-qt itself keeps such tests in C++ QtTest.
- **The evidence supports a narrow payoff.** Safe Rust rules out memory errors and data races. It does not rule out hangs, slow algorithms, deadlocks or Qt object-lifetime bugs inside the QML layer.
  - Of the wave 9 bugs the card names, none would have been prevented by Rust in the Qt-free layers: #1294 is an algorithm, #1290 is an fsync on the GUI thread, #1304 is a merge, and #1260 is inside Qt Quick.
  - #1266 (a null `*find()` in plugin manifest parsing) is the kind of bug Rust removes.

## The repo today

Counted in the checkout (`grep '#include <Q'`; line counts include headers):

| Layer | Files | Lines | Files with Qt includes | Tests |
|---|---|---|---|---|
| `src/core` (ASS/SRT/SRV3/TTML/KRC/Matroska parsing, time, text) | 93 | 24 k | 0 | 32 GoogleTest files |
| `src/application` (document model, commands, services) | 328 | 91 k | 0 | 117 GoogleTest files |
| `src/api` | 39 | 8.6 k | 0 | 17 GoogleTest files |
| `src/plugins` (manifests) | 18 | 3.2 k | 0 | 8 files |
| `src/helpers` (lua 7.3 k, media 1.2 k, plugin 1.2 k, confine 0.2 k) | 25 | 9.9 k | 0 | in `tests/backends` |
| `src/backends` (FFMS2, libass, audio, AI host, sandbox) | 155 | 30 k | 85 | 66 GoogleTest + 5 QtTest files |
| `src/app` (QObject controllers, models) | 167 | 56 k | 148 | mostly in `tests/ui` |
| `src/ui` (C++ Qt Quick items) + 270 QML files | 147 | 41 k | 138 | 109 QtTest files, 2 `tst_*.qml` |

- **Test registrations** (`cmake/HikariTesting.cmake`): 226 `hikari_add_gtest`, 120 `hikari_add_qttest`, 2 `hikari_add_quicktest`, 24 `hikari_add_spix_test`. In all: 435 `.cpp` files and about 215 k lines under `tests/`.
- **Spix runs in-process today.** Tests subclass `spix::TestServer` (`tests/ui/editor_workflow.cpp:27`), and `docs/testing.md:14` says not to ship the RPC endpoint.
- **Build constraints** that bear on Rust:
  - CMake ≥ 3.29 and Ninja. Every configure preset is Release.
  - vcpkg triplets `x64-hikari-{linux,windows}-release`: static libraries with the dynamic CRT (`triplets/*.cmake`).
  - LLD on Linux (`CMakeLists.txt:11`).
  - The Linux floor is AlmaLinux 9 (glibc 2.34) with gcc-toolset-14 (`packaging/linux/floor/almalinux9.sh`).
  - Windows uses the latest MSVC through vcvars64 (`.github/workflows/windows.yml:58`).
  - No LTO and no ccache or sccache setting were found in CMake.
  - ADR 0008 asks for pinned inputs and no floating dependencies.
- **Rust today** lives only in `tools/crash/dwarf_reduce`.
  - It is run by `cargo` from a CTest script that skips (exit 77) when crates.io is unreachable (`tools/crash/dwarf_reduce/ctest.sh`).
  - It is built with `--locked` in `release.yml:317`.
  - It is not linked into the app.
- **Process boundaries already exist.**
  - Lua runs in one helper process per script (ADR 0006).
  - FFMS2 runs in a media helper (ADR 0016).
  - Plugins run in a plugin helper.
  - The card keeps the API, plugin, Lua and media protocol versions at 1.

## 1. Interop between Rust and C++/Qt 6

| Option | Latest | MSRV | Qt / QML | C++ types | CMake | MSVC | Health |
|---|---|---|---|---|---|---|---|
| **cxx** | 1.0.205, 2026-10-11 | 1.88 | none | `String`, `Vec`, slices, `CxxString`/`CxxVector` by reference, `unique_ptr`, `shared_ptr`; `Result` ↔ exceptions on returns | community setups only | works | active, one main maintainer |
| **cxx-qt** 0.10 | 0.10.0, 2026-08-24 | 1.85 (1.88 through cxx) | QObject, properties, signals, invokables, QML elements, `QAbstractListModel` base, about 80 Qt types | cxx's set | official, via Corrosion | CI on MSVC 2022; needs `/MD` | active, KDAB |
| **autocxx** | 0.31.0 on a fork, 2026-11-15 | 1.88 | none | generated from headers through cxx | own generator | UNVERIFIED | Google repo **archived** |
| **bindgen + cbindgen** (C ABI) | 0.73.2 / 0.29.4 | 1.71 / 1.74 | none | C types only | by hand | bindgen mis-binds non-trivial returns on MSVC | active |
| **crubit** | no releases | nightly tool | none | string, vector, smart pointers | Rust→C++ only, Clang only | in progress | active, Google |
| **zngur** | 0.11.0, 2026-08-25 | 1.85–1.87 | none | any Rust type from C++ | by hand | NMake examples | small |
| **qmetaobject-rs** | 0.2.10, 2023-11 | — | QObject/QML, Cargo-only | none | no | UNVERIFIED | "passively maintained" |
| **ritual / rust-qt** | — | — | — | — | — | — | dead since 2021 |
| **Qt Bridges (Rust)** | public beta | — | QML backends for Rust-first apps, "without writing any C++ code" | — | — | — | Qt Group, beta |

### cxx

- **Types:** `std::string` and `std::vector` cross only by reference. `Option`, `HashMap`, `std::map` and `std::unordered_map` are still listed as pending. Templates are not supported in general. Exceptions map to `Result`, but only as return values ([bindings](https://cxx.rs/bindings.html)).
- **Async:** not implemented; the docs suggest a oneshot channel ([async](https://cxx.rs/async.html)).
- **Build:** "There is not an officially endorsed CMake setup for CXX" ([cmake](https://cxx.rs/build/cmake.html)). Corrosion's `corrosion_add_cxxbridge` fills the gap but is marked experimental ([Corrosion.cmake](https://github.com/corrosion-rs/corrosion/blob/master/cmake/Corrosion.cmake)).
- **Release and requirements:** 1.0.205 on 2026-10-11; rustc 1.88 and C++11 ([repo](https://github.com/dtolnay/cxx)).
- **Chromium** uses cxx as its standard interop tool ([ffi.md](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/ffi.md)).
- **Fit here:** cxx alone covers the Qt-free layers. Their interfaces use `std` types, abseil and boost. Abseil and boost types would need wrapping or replacing at the bridge (*inference*).

### cxx-qt

- **Bridge features:** `#[qobject]`, `#[qml_element]`, `#[qml_singleton]`, `#[qproperty]` (READ, WRITE, NOTIFY, CONSTANT, REQUIRED, FINAL, RESET), `#[qsignal]` with `connect_*`/`on_*`, `#[qinvokable]`, and C++ virtual overrides ([extern RustQt](https://kdab.github.io/cxx-qt/book/bridge/extern_rustqt.html)).
- **Qt types:** cxx-qt-lib binds QString, QVariant, QList, QMap, QHash, QDateTime, QUrl, QColor, QByteArray, QImage, QJson*, QModelIndex, QQmlApplicationEngine and more ([docs.rs](https://docs.rs/cxx-qt-lib/latest/cxx_qt_lib/)).
- **Threading:** `CxxQtThread::queue` runs a closure on the QObject's thread. No async or futures support is documented ([CxxQtThread](https://docs.rs/cxx-qt/latest/cxx_qt/struct.CxxQtThread.html)).
- **Stability and CMake:**
  - The bridge macro was declared stable in 0.7 (2024-10-31), which also added the CMake module on top of Corrosion ([KDAB 0.7](https://www.kdab.com/cxx-qt-0-7/)).
  - 0.8 stabilised the build API and added dynamic QML plugins in CMake ([v0.8.0](https://github.com/KDAB/cxx-qt/releases/tag/v0.8.0)).
  - The CMake entry points are `cxx_qt_import_crate(... QT_MODULES ...)` and `cxx_qt_import_qml_module(...)`. The QML module is declared in `build.rs`, and Qt is found through qmake ([CMake integration](https://kdab.github.io/cxx-qt/book/getting-started/5-cmake-integration.html)).
- **Qt versions:** the README claims "All versions of Qt 6" ([repo](https://github.com/KDAB/cxx-qt)).
  - CI tests up to Qt 6.10.1, with MSVC 2022 in Debug, plus 6.7.3 on MSVC 2019 and 5.15.2 ([workflow](https://github.com/KDAB/cxx-qt/blob/main/.github/workflows/github-cxx-qt-tests.yml)).
  - **Qt 6.12: UNVERIFIED.** Only two November 2026 issues mention it (#1507, #1508).
- **Caveats:**
  - Use `/MD` for the whole program, and map Qt's Debug config to Release ([CMake integration](https://kdab.github.io/cxx-qt/book/getting-started/5-cmake-integration.html)).
  - Use lld or mold, because gold gives `cxx_qt_init_*` link errors ([common issues](https://kdab.github.io/cxx-qt/book/common-issues.html)).
  - Fixes on `main` that are not yet released: qmltyperegistrar now runs before qmlcachegen (stale qmltypes could make compiled QML call the wrong method), `QT_NO_DEBUG` in release builds, and reproducible rcc output ([CHANGELOG](https://github.com/KDAB/cxx-qt/blob/main/CHANGELOG.md)). We compile QML ahead of time, so we need a release after 0.10.0 (*inference*).
- **Unknowns:** nothing is stated about C++23 or gcc 14 (UNVERIFIED). The book has no testing chapter.
- **Real KDE use is thin.**
  - KDE has a Rust + Kirigami tutorial on cxx-qt ([KDE](https://develop.kde.org/docs/getting-started/rust/rust-app/)) and a slowly growing `cxx-kde-frameworks` crate ([goal #33](https://invent.kde.org/teams/goals/streamlined-application-development-experience/-/work_items/33)).
  - The KDE wiki lists only Angelfish's ad blocker as shipped Rust, and doesn't say which binding it uses ([KDE wiki](https://community.kde.org/Rust)).
  - Kdenlive or Itinerary on cxx-qt: UNVERIFIED, no evidence found.

### autocxx

- The repo was archived on 2026-09-21. Its README says "Autocxx is no longer maintained by Google", points to a fork, and suggests cxx or crubit instead ([repo](https://github.com/google/autocxx)).
- The `autocxx` crate on crates.io now comes from that fork: 0.31.0 on 2026-11-15, with 15 stars ([crates.io](https://crates.io/crates/autocxx), [fork](https://github.com/Choochmeque/autocxx)).
- fish used autocxx during its port, had to fork it for `wstring`, and found rust-analyzer "extremely slow" ([fish blog](https://fishshell.com/blog/rustport/)).

### C ABI (bindgen + cbindgen)

- **bindgen's C++ support:** no inline functions, templates or specialisations. An exception crossing into Rust is undefined behaviour. On MSVC, interfaces that return non-trivial types "are currently invalid" ([bindgen C++](https://rust-lang.github.io/rust-bindgen/cpp.html)).
- **cbindgen** generates C headers from Rust: 0.29.4, MSRV 1.74 ([crates.io](https://crates.io/crates/cbindgen)).
- **Fit here:** this is the right tool where the other side is already C. FFMS2's `ffms.h`, libass, PortAudio and LuaJIT all expose C APIs (*inference from the libraries' public headers; not re-read for this note*).
- **Lua:** `mlua` supports LuaJIT through feature flags, both vendored and system-linked. It turns Rust panics into Lua errors. Its README warns: "This library contains a huge amount of unsafe code" ([mlua](https://github.com/mlua-rs/mlua)). MSVC is not named there (UNVERIFIED).

### Qt Bridges

- Qt Group's Rust bridge exposes Rust structs as QML elements "without writing any C++ code". It was in public beta as of 2026-07-01, updated 2026-10-25 ([qt.io](https://www.qt.io/blog/qt-bridges-public-beta-for-rust)).
- It targets apps whose backend is all Rust. This app's backend is C++ (*inference*). Supported Qt versions are not stated.

## 2. Build integration

- **Corrosion** (v0.6.1, 2026-01-17):
  - Needs CMake ≥ 3.22 ([releases](https://github.com/corrosion-rs/corrosion/releases), [CMakeLists](https://github.com/corrosion-rs/corrosion/blob/master/CMakeLists.txt)).
  - `corrosion_import_crate(MANIFEST_PATH … CRATE_TYPES staticlib PROFILE release LOCKED|FROZEN …)` creates a target you link to. `Rust_TOOLCHAIN` and `Rust_CARGO_TARGET` pin the toolchain ([usage](https://corrosion-rs.github.io/corrosion/usage.html)).
  - It adds rustc's `--print=native-static-libs` to the link and drops `/defaultlib:msvcrt` on Windows ([FindRust.cmake](https://github.com/corrosion-rs/corrosion/blob/master/cmake/FindRust.cmake)).
  - `CORROSION_CARGO_TARGET_DIR` sets one shared target directory for CI caching ([advanced](https://corrosion-rs.github.io/corrosion/advanced.html)).
- **One staticlib per binary.**
  - Rust says "multiple Rust staticlib files are likely to conflict" ([linkage](https://doc.rust-lang.org/reference/linkage.html)), and the upstream issue is still open ([rust#104707](https://github.com/rust-lang/rust/issues/104707)). The workaround is one umbrella staticlib that depends on rlib crates ([corrosion#398](https://github.com/corrosion-rs/corrosion/issues/398)).
  - Firefox does the same: one `gkrust` per binary ([Firefox build docs](https://firefox-source-docs.mozilla.org/build/buildsystem/rust.html)).
  - Here that means one Rust staticlib for `HikariSubApp`, plus one per helper executable that uses Rust (*inference*).
- **Calling cargo by hand** (ExternalProject or `add_custom_command`) works, but you redo Corrosion's work yourself: profile mapping, native libraries, CRT filtering ([linkage](https://doc.rust-lang.org/reference/linkage.html); *inference* from FindRust.cmake).
- **vcpkg has no cargo support.**
  - There is no cargo helper in `scripts/cmake` ([vcpkg](https://github.com/microsoft/vcpkg/tree/master/scripts/cmake)).
  - The librsvg port is stuck at 2.40.23 with the comment "port update requires rust/cargo" ([portfile](https://github.com/microsoft/vcpkg/blob/master/ports/librsvg/portfile.cmake)).
  - Crates can find vcpkg-built libraries through the `vcpkg` crate (`VCPKGRS_TRIPLET`); manifest-mode support is UNVERIFIED ([docs.rs](https://docs.rs/vcpkg/latest/vcpkg/)). They can also take paths from CMake through environment variables.
  - Rust code should stay in our tree, built by Corrosion, not in vcpkg ports (*inference*).
- **Pinned inputs (ADR 0008):**
  - `cargo vendor` copies all dependencies and prints the source-replacement config ([cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html)).
  - `--locked`, `--offline` and `--frozen` refuse lockfile changes or network use ([cargo build](https://doc.rust-lang.org/cargo/commands/cargo-build.html)).
  - Pin the compiler with `rust-toolchain.toml` and `Rust_TOOLCHAIN`.
  - The `dwarf_reduce` skip-on-offline precedent is not acceptable for app code (*inference*).
- **The Linux floor:**
  - `x86_64-unknown-linux-gnu` is Tier 1 and needs glibc 2.17+ and kernel 3.2+ ([platform support](https://doc.rust-lang.org/nightly/rustc/platform-support.html)). That floor dates from Rust 1.64 ([blog](https://blog.rust-lang.org/2022/08/01/Increasing-glibc-kernel-requirements/)).
  - AlmaLinux 9.9 ships Rust Toolset 1.97.1 ([release notes](https://wiki.almalinux.org/release-notes/9.9.html)). Upstream stable is 1.100.0 (2026-11-12, [releases](https://github.com/rust-lang/rust/releases)).
  - Use rustup with a pinned version in the floor container, not AppStream (*inference*; cxx needs 1.88, so either would work today).
- **Windows:**
  - `x86_64-pc-windows-msvc` is Tier 1 on Windows 10+. VS 2017 is the minimum and the latest is recommended ([windows-msvc](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html)).
  - The CRT is dynamic by default, and `+crt-static` is opt-in ([linkage](https://doc.rust-lang.org/reference/linkage.html)). That matches our `/MD` triplets.
  - rustc always links the release CRT, so `/MDd` C++ fails with LNK2038 ([Corrosion common issues](https://corrosion-rs.github.io/corrosion/common_issues.html)). We have no Debug presets, so this is fine.
  - ADR 0004 keeps Windows 10 first-class, which Rust still supports.
- **Panics across FFI:**
  - Since Rust 1.81, a panic that escapes `extern "C"` aborts ([1.81](https://blog.rust-lang.org/2024/09/05/Rust-1.81.0/)). `C-unwind` has been stable since 1.71 ([RFC 2945](https://rust-lang.github.io/rfcs/2945-c-unwind-abi.html)).
  - With a foreign linker, rustc no longer checks that panic settings are consistent ([linkage](https://doc.rust-lang.org/reference/linkage.html)).
  - Choose one panic policy: `panic = "abort"`, or catch at every bridge entry (*inference*).
- **Cross-language LTO** needs LLVM on both sides (clang plus lld, with matching LLVM versions). On Windows that means clang-cl, lld-link and llvm-lib, and the page notes vcpkg "doesn't work very well with clang-cl" ([linker-plugin LTO](https://doc.rust-lang.org/rustc/linker-plugin-lto.html)).
  - With gcc-toolset and MSVC it is not available.
  - We use no LTO now, so we lose nothing. The FFI calls simply won't be inlined (*inference*).
- **Caching:**
  - ccache does not cover rustc ([ccache manual](https://ccache.dev/manual/latest.html)).
  - sccache v0.19.0 covers gcc, clang, MSVC and rustc through `RUSTC_WRAPPER`. It cannot cache incremental builds or crates that run the linker. MSVC needs `/Z7` ([sccache](https://github.com/mozilla/sccache), [Rust.md](https://github.com/mozilla/sccache/blob/main/docs/Rust.md)). We already use `/Z7` for package symbols (`CMakeLists.txt:39`).
  - Release profiles default to `incremental = false` ([profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)).
  - Caching the shared cargo target directory in Actions is the simple option.
- **CI time:** I found no primary numbers (UNVERIFIED).
  - Mozilla calls slow compilation a Rust weakness ([Oxidation](https://wiki.mozilla.org/Oxidation)). fish found LTO slow ([fish blog](https://fishshell.com/blog/rustport/)).
  - Linux CI allows 180 min and Windows 240 min today (`.github/workflows/linux.yml:49`, `windows.yml:48`). Measure the cost in a spike; don't assume it.
- **Packaging:**
  - A staticlib has no runtime Rust dependency ([linkage](https://doc.rust-lang.org/reference/linkage.html)).
  - On Windows the default target needs the same MSVC CRT DLLs we already ship (`vcruntime140.dll` is in `package-windows.yml:136`). The exact list is UNVERIFIED; check with `dumpbin /dependents`.
  - Nothing Rust-specific is needed for AppImage, deb, rpm or NSIS (*inference*). The payload check in `check-payload.sh` must still pass the glibc ceiling.
- **Release cadence:**
  - A new stable ships every six weeks, and only the latest is supported ([book](https://doc.rust-lang.org/book/appendix-07-nightly-rust.html)).
  - Edition 2024 needs rustc 1.85 ([1.85](https://blog.rust-lang.org/2025/02/20/Rust-1.85.0/)).
  - `rust-version` is enforced ([rust-version](https://doc.rust-lang.org/cargo/reference/rust-version.html)).

## 3. How real C++ projects moved parts to Rust

- **Firefox (Oxidation):**
  - New components should lean strongly to Rust. For old code each team decides. The best fits are small-API, untrusted-input and parallel code. Named weaknesses: slow compiles, a hard C++/Rust boundary, and uneven Rust skill among reviewers ([wiki](https://wiki.mozilla.org/Oxidation)).
  - mp4parse replaced libstagefright, a library "with a history of security vulnerabilities". Mozilla reported "zero issues in over a billion uses" and "identical results to the original C++ component" ([hacks 2016](https://hacks.mozilla.org/2016/07/shipping-rust-in-firefox/)).
  - The SDP parser "run in parallel with the C parser in Nightly" ([wiki](https://wiki.mozilla.org/Oxidation)). Stylo had to pass every enabled reftest and mochitest and run as a pref-switched experiment ([Stylo](https://wiki.mozilla.org/Quantum/Stylo)).
  - **What went wrong:** the Stylo port lost an old check and brought back a security-high history leak. The tests that would have caught it were disabled: "tests aren't particularly useful if they aren't run." Of 69 security bugs in the old style code, 73.9% would not have been possible in Rust ([hacks 2019](https://hacks.mozilla.org/2019/02/rewriting-a-browser-component-in-rust/)).
- **Chromium:**
  - It started with third-party Rust only and one-way interop (C++ calls Rust), because "C++ is much like unsafe Rust" ([Google Security 2023](https://security.googleblog.com/2023/01/supporting-use-of-rust-in-chromium.html)).
  - Today Rust needs no approval. cxx is the standard tool and Crubit is planned. Unsafe Rust is "strongly discouraged". Rust tests run inside gtest through `rust_gtest_interop` ([README](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/README.md), [unsafe.md](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/unsafe.md), [rust_gtest_interop](https://chromium.googlesource.com/chromium/src/+/main/testing/rust_gtest_interop/README.md)).
  - Font parsing moved from FreeType to Skrifa, checked by pixel comparison ([Chrome blog](https://developer.chrome.com/blog/memory-safety-fonts)). The PNG decoder rolled out from 1% of Stable, starting with favicons ([image-png #562](https://github.com/image-rs/image-png/discussions/562)).
  - The docs warn that cxx does not parse the headers it includes, so missing build dependencies "can cause flaky builds" ([ffi.md](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/ffi.md)).
- **fish shell (full port):**
  - "Fish of Theseus": fish was a working shell at every step. Self-contained builtins moved first, and the tangled reader came late. They exposed C++ to Rust, moved callees, or kept duplicate versions until one had no callers.
  - The structure was kept unchanged so before and after could be compared. The end-to-end tests ran throughout; a big-bang rewrite "would also have precluded us from using most of our test suite" ([fish blog](https://fishshell.com/blog/rustport/)).
  - **Cost:** estimated at half a year, it took about 14 months with 7 main people. 57 k lines of C++ became 75 k lines of Rust. 4.0.0 shipped on 2025-02-27 ([release notes](https://fishshell.com/docs/current/relnotes.html)).
  - **What went wrong:** forked autocxx, extra copies that hurt performance, `unwrap()` panics from mistranslation, Cygwin dropped, slow LTO builds, a printf port for translations. CMake stayed.
- **librsvg:**
  - Ported internals behind the unchanged C API. Rust was built as a static library inside the `.so`. For each piece: refactor the C, add tests, port, test, then tidy the Rust, all backed by black-box render tests.
  - The advice: "easier to start porting computation-only code first" ([GUADEC 2017](https://viruta.org/docs/fmq-porting-c-to-rust.pdf), [2018](https://viruta.org/docs/fmq-refactoring-c-to-rust.pdf)).
- **curl's hyper backend (removed December 2024):**
  - It got "perhaps 95% of the way" with the test suite passing on both backends. But "there were no users asking for it", and the C glue needed people fluent in both languages: "The overlap in the Venn diagram… is not big enough" ([blog](https://daniel.haxx.se/blog/2024/12/21/dropping-hyper/)).
- **Tor (Arti):** chose a from-scratch rewrite, because Rust's guarantees need Rust-to-Rust code and the important C parts were too intertwined ([Arti 1.0](https://blog.torproject.org/arti_100_released/)).
- **Android:** wrote new code in Rust and did not rewrite the old code. "Interoperability is the new rewrite" ([Google Security 2024](https://security.googleblog.com/2024/09/eliminating-memory-safety-vulnerabilities-Android.html)).
- **Linux kernel:** Rust stopped being experimental in December 2025. The Rust toolchain must match Debian stable ([LWN](https://lwn.net/Articles/1050174/)). Maintainer conflicts are documented only in press reports (UNVERIFIED as primary).

**Patterns across these projects:**

1. Start with leaf code that reads untrusted input.
2. Keep the existing API, and port behind it.
3. Run old and new on the same tests or traffic before switching.
4. Keep interop narrow, one-way at first.
5. Prefer new code in Rust over rewriting stable code.
6. A glue layer that needs bilingual maintainers is where projects fail.

## 4. Testing from Rust

### Pure-logic tests

- **libtest:** `cargo test` runs `#[test]` functions through it. Each file in `tests/` becomes its own crate, and `harness = false` lets you write your own `main` ([cargo targets](https://doc.rust-lang.org/cargo/reference/cargo-targets.html)).
- **No timeouts in libtest.** Stable JSON output is not available ([tests](https://doc.rust-lang.org/rustc/tests/index.html)).
- **cargo-nextest** (0.9.152, 2026-11-13) adds what CTest gives us today:
  - process-per-test ([how it works](https://nexte.st/docs/design/how-it-works/));
  - `slow-timeout` with terminate ([slow tests](https://nexte.st/docs/features/slow-tests/));
  - retries ([retries](https://nexte.st/docs/features/retries/));
  - JUnit output ([JUnit](https://nexte.st/docs/machine-readable/junit/));
  - partitioning ([partitioning](https://nexte.st/docs/ci-features/partitioning/)).
- **Keep CTest at the top** and call `cargo nextest run` from `add_test`, the way cxx-qt's own `CMakeLists.txt` calls cargo ([cxx-qt](https://github.com/KDAB/cxx-qt/blob/main/CMakeLists.txt)). Corrosion has no CTest helper ([usage](https://corrosion-rs.github.io/corrosion/usage.html)).
- **The 226 GoogleTest targets** cover Qt-free code. They can move to Rust when their code moves. Before that, a Rust test of C++ code goes through a cxx bridge built only for the test. No project documents that as a pattern (UNVERIFIED). Chromium does the reverse: Rust tests registered inside gtest ([rust_gtest_interop](https://chromium.googlesource.com/chromium/src/+/main/testing/rust_gtest_interop/README.md)).

### Tests that need Qt

- **Qt's threading rules:** "precisely one" QGuiApplication per process ([QGuiApplication](https://doc.qt.io/qt-6/qguiapplication.html)). GUI classes only on the main thread, and `exec()` on that thread ([threads](https://doc.qt.io/qt-6/threads-qobject.html)).
- **libtest breaks them.** It runs every test on a spawned thread, even with `--test-threads=1` ([libtest source](https://github.com/rust-lang/rust/blob/main/library/test/src/lib.rs)).
- **So a Rust Qt test needs a custom harness** (`harness = false`). libtest-mimic with one thread runs tests on the main thread ([libtest-mimic](https://github.com/LukasKalbertodt/libtest-mimic/blob/master/src/lib.rs)). nextest accepts such harnesses ([custom harnesses](https://nexte.st/docs/design/custom-test-harnesses/)).
- **cxx-qt doesn't test its own Qt code from Rust.** Its `#[test]`s use only value types. Tests needing an application object are C++ QtTest executables run offscreen ([tests](https://github.com/KDAB/cxx-qt/tree/main/tests)). cxx-qt-lib binds QGuiApplication and QQmlApplicationEngine, but not QApplication or QQuickView ([docs.rs](https://docs.rs/cxx-qt-lib/latest/cxx_qt_lib/)).
- **The 109 QtTest files in `tests/ui`** build C++ controllers and Qt Quick items directly. Porting them means a cxx-qt binding for each type they touch, which exists only for tests (*inference*).

### Driving the whole UI

- **Spix** (MIT, Qt 6, v0.14 on 2026-01-05) has an XML-RPC API: clicks, drags, text input, properties, `invokeMethod`, `waitForItem`, screenshots ([repo](https://github.com/faaxm/spix), [RPC API](https://github.com/faaxm/spix/blob/master/docs/rpc-api.md)).
  - A Rust client over `dxr` ([crates.io](https://crates.io/crates/dxr)), run by nextest, can replace the 24 in-process `spix::TestServer` workflows (*inference*).
  - The RPC server must stay in a test-only build (`docs/testing.md:14`).
  - Test code would lose direct C++ access to the document model and use only RPC-visible properties and invokables (*inference*).
- **Accessibility drivers:**
  - Qt enables AT-SPI when the a11y bus says so, or with `QT_LINUX_ACCESSIBILITY_ALWAYS_ON` ([QAccessible](https://doc.qt.io/qt-6/qaccessible.html)).
  - The xcb plugin creates the AT-SPI bridge ([qxcbintegration](https://codebrowser.dev/qt6/qtbase/src/plugins/platforms/xcb/qxcbintegration.cpp.html)). The offscreen plugin does not override `accessibility()` ([qoffscreenintegration.h](https://codebrowser.dev/qt6/qtbase/src/plugins/platforms/offscreen/qoffscreenintegration.h.html)). So there is **no AT-SPI offscreen**.
  - Under Xvfb it should work with a session bus and the registry (UNVERIFIED at run time).
  - Rust clients exist: `atspi` 0.30 ([odilia](https://github.com/odilia-app/atspi)) and `uiautomation` 0.25.1 for Windows ([docs.rs](https://docs.rs/uiautomation/latest/uiautomation/)).
  - Qt Quick exposes `Accessible.name`/`role`, not `objectName` ([accessible-qtquick](https://doc.qt.io/qt-6/accessible-qtquick.html)). These drivers fit the existing accessibility checks, not general UI tests.
  - AccessKit is a provider for toolkits, not a test driver ([AccessKit](https://github.com/AccessKit/accesskit)).
- **Qt's own tools** stay C++/QML:
  - QtTest: junitxml output, `-platform offscreen`, a 5-minute default function timeout ([QtTest](https://doc.qt.io/qt-6/qtest-overview.html)).
  - Qt Quick Test: `tst_*.qml` files ([Quick Test](https://doc.qt.io/qt-6/qtquicktest-index.html)).
  - Squish is commercial ([Squish](https://www.qt.io/product/quality-assurance/squish)).
- **Offscreen and Xvfb stay as they are.** A Rust harness or Spix client starts the app with the same `QT_QPA_PLATFORM` and the same `cmake/run_on_own_xvfb.sh` (*inference*).

### What "tests entirely in Rust" can and can't cover

| Suite | Count | Realistic in Rust? |
|---|---|---|
| GoogleTest on Qt-free layers | 226 targets | Yes, as each module moves; port with the code, golden files shared |
| Spix whole-app workflows | 24 | Yes, as Rust RPC clients in a test build |
| QtTest on backends | about 5 files | Only if the backend moves |
| QtTest on `app` and `ui` | about 109 files, 115 targets | No, unless the code under test moves to cxx-qt; otherwise bindings exist only for tests |
| Qt Quick Test (`tst_*.qml`) | 2 | No: they are QML by design |
| Native accessibility checks | planned | Possible with `atspi`/`uiautomation`, on Xvfb or Windows, not offscreen |

**Cost:**

- The test tree is 435 files and about 215 k lines. By line count that is about 3.8 times fish's whole C++ codebase, which took about 7 people 14 months ([fish blog](https://fishshell.com/blog/rustport/)). This is a size comparison, not a measured rate (*inference*).
- The bigger cost is losing the oracle. Firefox and fish both relied on the old tests staying green during the move ([hacks 2019](https://hacks.mozilla.org/2019/02/rewriting-a-browser-component-in-rust/), [fish blog](https://fishshell.com/blog/rustport/)). Rewriting code and tests at once leaves nothing that checks the port.

## 5. Payoffs and risks

### Payoffs the evidence supports

- **Memory safety:**
  - Android: memory-safety bugs fell from 76% to under 20% of vulnerabilities as new code went to Rust. About 0.2 memory-safety vulnerabilities per million lines of Rust against about 1,000 for C/C++. Rust changes were rolled back about 4 times less often ([Google 2025](https://blog.google/security/rust-in-android-move-fast-fix-things/), [2022](https://security.googleblog.com/2022/12/memory-safe-languages-in-android-13.html)). Google itself flags caveats on the density figure.
  - Microsoft: about 70% of its CVEs are memory safety ([MSRC 2019](https://www.microsoft.com/en-us/msrc/blog/2019/07/we-need-a-safer-systems-programming-language)).
  - CISA and NSA recommend memory-safe languages ([CISA 2025](https://www.cisa.gov/resources-tools/resources/memory-safe-languages-reducing-vulnerabilities-modern-software-development)).
- **Data races:** "Safe Rust guarantees an absence of data races." It "does not prevent general race conditions", and deadlocks count as "safe" ([Nomicon](https://doc.rust-lang.org/nomicon/races.html)).
- **Parsers:** mp4parse, Skrifa and PNG show that parsers of untrusted files are where ports pay off first ([Oxidation](https://wiki.mozilla.org/Oxidation), [fonts](https://developer.chrome.com/blog/memory-safety-fonts)).
  - Here that is `src/core`: ASS, SRT, SRV3/YTT XML, TTML, KRC, Matroska. Also `src/plugins` manifests and helper protocols (*inference*).

### Checked against our own recent bugs

| Bug | Cause | Would safe Rust have prevented it? |
|---|---|---|
| [#1266](https://github.com/altqx/hikari/issues/1266) | `*d.find("default")` on a missing key in plugin manifest parsing | **Yes**: an `Option` must be handled |
| [#1260](https://github.com/altqx/hikari/issues/1260) | null node matrix in Qt Quick's batch renderer on first frame | No: inside Qt's scene graph, which stays C++ |
| [#1026](https://github.com/altqx/hikari/issues/1026) | object reached after its window and engine closed (Windows) | No, unless the QObject ownership moves too; a QML lifetime bug |
| [#1290](https://github.com/altqx/hikari/issues/1290) | fsync on the GUI thread | No: a design bug |
| [#1294](https://github.com/altqx/hikari/issues/1294) | copying every line per binding | No: an algorithm bug |
| [#1304](https://github.com/altqx/hikari/pull/1304) | duplicate code after a merge broke the build | No |

So the wave 9 crash and hang list is mostly Qt-boundary and design bugs. The memory-safety payoff is real, but mainly in the Qt-free parsing and model code (*inference*).

### Risks the sources document

- **FFI is unsafe by definition.**
  - "All FFI code is unsafe by definition" ([ffi.md](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/ffi.md)).
  - Android's one near-miss was in unsafe Rust: CrabbyAVIF, CVE-2025-48530 ([Google 2025](https://blog.google/security/rust-in-android-move-fast-fix-things/)).
  - mlua warns of "a huge amount of unsafe code" ([mlua](https://github.com/mlua-rs/mlua)).
- **The port itself causes regressions.** Stylo's lost check ([hacks 2019](https://hacks.mozilla.org/2019/02/rewriting-a-browser-component-in-rust/)); fish's `unwrap()` panics ([fish blog](https://fishshell.com/blog/rustport/)). A panic crossing FFI aborts the app ([1.81](https://blog.rust-lang.org/2024/09/05/Rust-1.81.0/)), so a crash risk remains.
- **Build costs:**
  - slow compiles ([Oxidation](https://wiki.mozilla.org/Oxidation));
  - one staticlib per binary ([linkage](https://doc.rust-lang.org/reference/linkage.html));
  - flaky builds from cxx dependencies ([ffi.md](https://chromium.googlesource.com/chromium/src/+/main/docs/rust/ffi.md));
  - no ccache for rustc ([ccache](https://ccache.dev/manual/latest.html));
  - a second toolchain to pin on Fedora, the AlmaLinux floor and Windows.
- **People:** curl dropped hyper because the bilingual overlap was too small ([curl](https://daniel.haxx.se/blog/2024/12/21/dropping-hyper/)). Mozilla names uneven reviewer skill ([Oxidation](https://wiki.mozilla.org/Oxidation)).
- **Dependency health:** autocxx was archived mid-2026 ([repo](https://github.com/google/autocxx)). cxx has one main maintainer, and cxx-qt is backed by one company ([cxx](https://github.com/dtolnay/cxx), [cxx-qt](https://github.com/KDAB/cxx-qt)).
- **Binary size:** I found no primary data (UNVERIFIED). Measure it in the spike.
- **Platform reach:** fish lost Cygwin ([fish blog](https://fishshell.com/blog/rustport/)). Our two targets are both Tier 1 ([platform support](https://doc.rust-lang.org/nightly/rustc/platform-support.html)).

## Open decisions for the owner

1. **Interop tool.**
   - Options: cxx only / cxx + cxx-qt / C ABI only / autocxx.
   - **Recommend cxx for the Qt-free layers and C ABI for wrapping C libraries.** Add cxx-qt only when a QObject or QML model moves.
   - Reject autocxx: it is archived.
2. **Qt 6.12 qualification for cxx-qt.**
   - **Recommend a spike** before any cxx-qt card: one QObject plus one QML element, built with Corrosion on Ubuntu, the AlmaLinux floor and MSVC, with qmlcachegen on.
   - Wait for the cxx-qt release that carries the qmltyperegistrar ordering fix.
3. **Where the boundary sits and what moves first.**
   - Options: `src/core` parsers / plugin manifests / helper processes / `src/application` model / Qt layers.
   - **Recommend: plugin manifest parsing (small; #1266 class) → one `src/core` format parser (SRV3 or KRC: untrusted input, golden-tested) → a helper process (plugin or media) as an all-Rust binary keeping protocol version 1.**
   - Leave `src/app`, `src/ui` and the QML layer in C++.
   - The audit card should confirm this order against crash history.
4. **Rewrite or new-code-first.**
   - **Recommend Android's rule:** new Qt-free modules in Rust; port existing ones only where the audit shows untrusted input or a crash history.
5. **Meaning of "tests entirely in Rust".**
   - **Recommend:** tests of Rust code are Rust; GoogleTest suites move with their code; the 24 Spix workflows become Rust RPC clients in a test build.
   - QtTest and Qt Quick suites stay until their code moves.
   - CTest stays the top runner and calls `cargo nextest`.
   - Keep each old C++ test until its Rust replacement passes on the same fixtures.
6. **Panic policy at the bridge.**
   - Options: `panic = "abort"` everywhere / unwind and catch at every bridge entry.
   - **Recommend `catch_unwind` at each bridge entry**, turning a panic into an error value the C++ side must handle, with abort as the fallback. Release crash reports keep working either way.
7. **Toolchain pinning.**
   - **Recommend rustup with a pinned version** (`rust-toolchain.toml`) on every runner, including the floor container.
   - Vendored crates (`cargo vendor`) and `--locked --offline`, per ADR 0008.
   - No AppStream Rust. No skip-when-offline for app code.
8. **CMake integration.**
   - Options: Corrosion / hand-written cargo calls.
   - **Recommend Corrosion, pinned by tag:** one umbrella staticlib for the app and one per helper, with `CORROSION_CARGO_TARGET_DIR` cached in CI.
9. **Caching.**
   - Options: sccache for rustc only / sccache for everything / just cache the target directory.
   - **Recommend caching the cargo target directory first**, and measure. Adopt sccache only if Rust build time shows up in CI.
10. **Unsafe policy.**
    - **Recommend Chromium's rule:** `unsafe` only in bridge crates, each block with a safety comment. This is one of the comment kinds AGENTS.md allows, since the constraint is external.
    - Turn on `#![forbid(unsafe_code)]` in logic crates.
11. **Exit criteria for the spike.**
    - **Recommend measuring:**
      - added CI minutes on Linux, Fedora, floor and Windows;
      - package size delta;
      - one ported parser passing the existing goldens;
      - no new runtime DLL beyond the MSVC CRT.
    - If a gate fails, stop at the spike.
