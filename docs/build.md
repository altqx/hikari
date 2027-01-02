# Build

HikariSub is a Cargo workspace ([ADR 0040](adr/0040-the-app-is-rust-on-gpui.md)). The native C and C++ libraries come from vcpkg and are linked with the `vcpkg` feature.

```sh
python3 tools/sdk/provision-vcpkg.py --sdk-dir out/sdk --install
cargo build --release -p hikari-app --features vcpkg
```

`provision-vcpkg.py` checks out the vcpkg revision that `tools/sdk/vcpkg.lock.json` pins, installs [`vcpkg.json`](../vcpkg.json) with the repository's `ports/` and `triplets/`, and prints the installed prefix. The crates find the default prefix under `out/sdk`; `HIKARI_VCPKG_INSTALLED` names another.

## Toolchain and host tools

- **Rust:** `rust-toolchain.toml` pins the stable toolchain and `fuzz/rust-toolchain.toml` the nightly that only `cargo fuzz` uses. `tools/rust/install-rustup.sh` (`.ps1` on Windows) installs a pinned rustup when none is there, then the toolchain. `python3 tools/rust/fetch-tools.py <dir>` fetches the pinned cargo-nextest and cargo-deny.
- **Crates:** `Cargo.lock` pins every crate. Run `cargo fetch --locked` once, and later builds can run `--frozen`. [ADR 0038](adr/0038-new-and-reworked-code-is-rust.md) has the rule for adding one.
- **Linux tools:** git, a C/C++ compiler, make, ninja, pkg-config, autoconf, autoconf-archive, automake, libtool, nasm (x86-64), python3, perl, curl, tar, zip and unzip.
- **Linux development files:** XCB, X11, xkbcommon (with its X11 part), Wayland, Fontconfig, FreeType, EGL, GL and ALSA, plus GTK 3 and WebKitGTK 4.1 for web view panels. The Linux jobs in `.github/workflows/rust.yml` name the packages, and `packaging/linux/floor/almalinux9.sh` sets up the AlmaLinux 9 floor.
- **Windows:** the newest Visual Studio with its C++ tools and a Windows SDK, git and Python 3. vcpkg downloads its own CMake, 7-Zip and MSYS2 tools.

## Check the tree before pushing

From the repository root, run the checks the pre-push hook runs.

```sh
cargo fmt --all --check
python3 tools/rust/check-unsafe.py
python3 tools/rust/check-layers.py
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

For narrower local feedback, run `cargo test -p <crate>` on its own. It never replaces CI qualification.

### Opt in to the pre-push hook

The tracked [pre-push hook](../.githooks/pre-push) runs those checks and stops the push at the first failure. It always runs all of them.

```sh
git config --show-origin --get core.hooksPath
git rev-parse --git-path hooks/pre-push
```

Inspect your active hook directory before installing. If you already use a hook manager or a pre-push hook, add this call to it and preserve its existing checks and stdin handling.

```sh
sh "$(git rev-parse --show-toplevel)/.githooks/pre-push" "$@" || exit $?
```

If you have no existing hooks or hook manager, opt in with `git config --local core.hooksPath .githooks`. Do not replace an existing `core.hooksPath` value blindly. On Unix, the tracked hook is executable. Git for Windows runs it through `sh`; Cargo, Python 3 and the native compiler must be available in the push environment.

For an intentional one-push bypass, set `HIKARI_SKIP_LOCAL_CHECK=1` in that push's environment. The hook prints a warning. This bypass does not affect CI requirements. No hook is enabled by cloning.

## vcpkg caches and sources

- **vcpkg binary cache:** `out/sdk/vcpkg-archives`, on every platform, so one directory makes a run warm.
- **vcpkg source downloads** go through [`tools/sdk/asset-source.py`](../tools/sdk/asset-source.py), on every platform ([#1354](https://github.com/altqx/hikari/issues/1354)). It tries the port's own URL first; for gnu.org it then tries mirrors of the GNU tree. Last comes our copy on the [`vcpkg-assets`](https://github.com/altqx/hikari/releases/tag/vcpkg-assets) pre-release, an asset named by the file's SHA512. Every candidate is checked against the SHA512 vcpkg expects, so a mirror can't change what is built. The release holds only sources whose host has failed CI. The update checker and the AUR job skip it, since `vcpkg-assets` is not a version tag.
  - **Adding a source** when its host fails: take the file from a vcpkg `downloads` folder that has it, and check it against the port's `SHA512`. Then run `tools/sdk/fill-asset-mirror.sh <file>...` with a `gh` login that can upload to the release. The script skips files the release already holds.

## Phase 3 native inputs (B4, 2026-10-03)

- **MeCab and UniDic** (KA4, #279, owner decision on the card) give the furigana reading suggestions. Both are GPL / LGPL / BSD at the user's choice, and HikariSub takes the **BSD** licence of each.
  - MeCab comes from the owned overlay `ports/mecab`: vcpkg's port at the baseline (the 2019-09-25 snapshot `3a07c4ee`, which vcpkg's own CI skips on every triplet), static, libmecab only, built with Ninja. On Linux it memory-maps the dictionary; the upstream port left `HAVE_MMAP` out and read `sys.dic` into the heap. On Windows every file opens through a wide path (UTF-8 to UTF-16), so a dictionary under a non-ASCII user folder loads, and a static build has neither `dllimport` nor `<windows.h>` inside `extern "C"`. Only `hikari-mecab` links it.
  - The dictionary is UniDic 2.1.2, the files unidic-lite packages, from NINJAL's `unidic-mecab-2.1.2_bin.zip` (46 MB, SHA-512 pinned) through the overlay `ports/hikari-unidic-lite`. Only what MeCab reads at run time is installed (`sys.dic`, `matrix.bin`, `char.bin`, `unk.dic`, `dicrc`, 248 MB), with an empty `mecabrc` and the licence texts. The compiled files are the same on every platform. `HIKARI_UNIDIC_DIR` is that folder; the packages ship it as `Dictionary/unidic-lite`, and MeCab gets `-d` and `-r` for it, so a system `mecabrc` is never read.
  - The readings are UniDic's kana form (feature 17, エイエン), not its pronunciation (エーエン). IPADIC read 一人 and 二人 as counters, and full UniDic 3.1.0 is 775 MB for about the same readings on lyrics, so neither was taken (comparison on #279).
  - The runner without network needs both source archives in its `vcpkg/downloads`: `taku910-mecab-3a07c4eefaffb4e7a0690a7f4e5e0263d3ddb8a3.tar.gz` and `unidic-mecab-2.1.2_bin.zip`.
- **PCRE2** comes from vcpkg's `pcre2` port at the baseline: 10.47, BSD-3-Clause, static. `hikari-pcre2` links the 8-bit library for UTF-8 text.
- **Fontconfig** (Linux only; libass's provider) comes from the owned overlay `ports/fontconfig`: vcpkg's port at the baseline, moved to 2.18.3 (MIT, static), because the baseline's 2.17.1 drops the generic-family rules a 2.18 host ships in `/etc/fonts/conf.d` (48-guessfamily, 49-sansserif) with 45 warnings on every load, and libass's fallback then differs from the host's. `meson-1.9.patch` accepts the baseline's meson 1.9 in place of 2.18's 1.11; it goes once the baseline's `vcpkg-tool-meson` reaches 1.11. The port drops vcpkg's Windows, wasm and libintl patches, its `nls` and `tools` features and its CMake wrapper. The runner without network needs `fontconfig-fontconfig-2.18.3.tar.gz` in its `vcpkg/downloads`.
- **Hardware decoding** on Linux uses FFmpeg's `nvcodec` and `vaapi` features; on Windows FFmpeg's recipe always has D3D11VA. NVIDIA's driver library is opened at run time by FFmpeg itself. For VA-API the owned overlay `ports/libva` (MIT) replaces vcpkg's static libva: it installs upstream's headers and a small loader that opens the system's `libva.so.2` on first use, so the app starts without it. The loader covers the 41 functions FFmpeg 7.1.2 calls; a newer FFmpeg that needs another one fails to link.
- **dav1d** (FFmpeg's AV1 decoder) comes from the owned overlay `ports/dav1d`: vcpkg's port at the baseline (1.5.4, BSD-2-Clause) plus `msvc-has-include-next.patch`, upstream commit `a34e0685b` ([#1341](https://github.com/altqx/hikari/issues/1341)). Newer MSVC (Visual Studio 18) rejects `__has_include_next` in an `#if` of dav1d's MSVC `stdatomic.h` compat header, so a fresh Windows build failed. The patch defines it as 0 when the compiler lacks it; other compilers never use that header. Drop the overlay once the baseline has dav1d 1.5.5 or later.
- **LuaJIT** comes from vcpkg's port at the baseline (2026-09-08 snapshot, static, with FFI). Its link flags export the executable's symbols (`-Wl,-E`), which Lua native modules need, so `hikari-luajit` is for the Lua helper only, never the application.

## Lua helper native modules (L6, 2026-10-03)

The Lua helper preloads the legacy native modules. lpeg 0.10 (`src/luajit/c/AutomationLPeg.c`) and luabins (`Thirdparty/luabins`) build from the legacy sources. `aegisub.__re_impl` uses PCRE2, `aegisub.__unicode_impl` the `unicode-segmentation` crate and Rust's case mapping, and `aegisub.__lfs_impl` is the legacy function set over `std::fs`.

**ILL's clipper2 wrapper** (AU5, [#840](https://github.com/altqx/hikari/issues/840)) builds from `Thirdparty/ILL-clipper2` (MIT, unchanged) as `libclipper2.so` / `clipper2.dll`, staged at `Include/clipper2/clipper2/`, where ILL's `requireffi "clipper2.clipper2.clipper2"` finds it. It links Clipper2 (BSL-1.0) from the owned overlay `ports/clipper2`, static, pinned at the commit ILL builds against (`866e40201476`, reported as 1.2.2), with upstream's `-Werror`/`/WX` dropped because GCC 16 warns on its headers. The notices ship as `licenses/clipper2/LICENSE` and `licenses/ill-clipper2/LICENSE`. The runner without network needs `AngusJohnson-Clipper2-866e40201476b9af9fec5ce80de16bf0b03eff7a.tar.gz` in its `vcpkg/downloads`.

## Spell checker (F3, R2-hunspell, 2026-10-04)

**Hunspell** 1.7.3 comes from vcpkg's port at the baseline (static, `HUNSPELL_STATIC`). `hikari-hunspell` links it and converts dictionary encodings with `encoding_rs`; `hikari-spelling` finds the words with `unicode-segmentation` and `icu_segmenter`. The application reads the user folder's `dictionaries`, then `<executable dir>/Dictionary`, and no system dictionaries. Since DK1 (#473) every package bundles the same dictionaries, pinned in `packaging/language-data.lock` by commit and SHA-256: en_US from Aegisub's dictionary repository, and pl, th_TH, ko_KR (built from spellcheck-ko's hunspell-dict-ko, GPL-3.0-or-later) and ta_IN (ThamiZha! Solthiruthi, MPL-1.1) from LibreOffice's. LibreOffice's `ta_IN.aff` declares one entry too few for its SFX D and SFX v tables, so Hunspell stopped parsing it at SFX D and lost every later suffix table; `packaging/dictionaries/ta_IN.aff` is that file with the two counts fixed and a comment saying so, pinned by its own hash (owner, 2026-10-29). `packaging/language_data.py <platform> <out-dir>` fetches them with each one's notice (`--cache` names the download folder; one that already holds them works offline). Both payload staging scripts put them in `Dictionary/` and the notices in `licenses/dictionaries/<name>/`, and stop when one is missing. With `HIKARI_BUNDLED_DICTIONARIES` naming that folder, `hikari-hunspell`'s `bundled_dictionaries` test checks a word in each and a misspelling each rejects.

## Grammar check (GR1, 2026-10-27)

**harper-ls** 3.1.0, Automattic's Harper as a language server, is upstream's release build pinned in `packaging/language-data.lock`: the archive and Harper's `LICENSE` at the tag, each by SHA-256. Linux takes the static musl build, so it needs no host library and passes the packages' glibc ceiling; Windows takes the MSVC build, whose VCRUNTIME140 the package already ships. `packaging/language_data.py` fetches them with the dictionaries, and the payload staging scripts put `harper-ls` (`harper-ls.exe`) beside the application, with `licenses/harper/LICENSE` and `licenses/harper/THIRD-PARTY.txt`, the cargo-about list of the licences of the crates built into it. The application starts it only while Settings › Spelling & grammar has an English chosen, and talks LSP to it over stdio. Its rule groups (`src/grammar/src/rules_table.rs`) are generated from the pinned tag; `tools/harper/README.md` lists what moves with the pin. The client opens every text it checks at once; 3.1.0 is the first harper-ls that doesn't deadlock on that (Automattic/harper#4711), so the pin must not go below it.

## AI sidecar (SC1, 2026-11-02)

**Bun** is pinned in `tools/release/bun.json`: upstream's archive for each platform, and the binary in it, by SHA-256. The x86-64 archives are the baseline builds, which run on CPUs without AVX2. `python3 tools/release/fetch-bun.py <dir> <platform>` fetches one and prints the binary's path; a folder that already holds the archives works offline.

**The build.** `tools/release/build-ai-sidecar.sh <version> <out>` builds `src/ai-sidecar` in three steps:

1. `bun ci --ignore-scripts` installs the locked packages. It is frozen, runs no lifecycle scripts and has no `trustedDependencies`. `bunfig.toml` sets `minimumReleaseAge` to 7 days for any lock change.
2. `bun tools/build.ts` builds the two parts ([ADR 0031](adr/0031-the-ai-sidecar-updates-on-its-own.md)):
   - the runtime, `hikari-ai-runtime[.exe]`: `src/runtime.ts` built with `bun build --compile --bytecode --no-compile-autoload-dotenv --no-compile-autoload-bunfig --target=bun-<platform> --compile-executable-path=<pinned bun>`;
   - the bundle, `hikari-ai.js` and `hikari-ai.js.jsc`, and each provider SDK as `hikari-ai-<sdk>.js` with its `.jsc`, which the bundle loads on first use: `bun build --target=bun --format=cjs --bytecode`, with the build id (`<version>+<commit>`), HA1's version, the sidecar's version and its package versions defined in;
   - `build.json`, what the channel manifest says about the build. `--single` also builds today's single executable, for the startup check.
3. It then checks the bundle's metafile: no input from `@anthropic-ai/claude-agent-sdk`, and `NOTICES.txt` current.

Without the two `--no-compile-autoload-*` flags, a `.env` or `bunfig.toml` in the working directory would reach the binary; `test/compile.test.ts` proves both ways, and that the runtime reads neither when it runs a bundle.

**Tests and the local sidecar.**

- `bun test` in `src/ai-sidecar` runs the tests; the `AI sidecar` workflow runs them on each merge that changes the sidecar.
- `HIKARI_AI_LOCAL_RUNTIME` and `HIKARI_AI_LOCAL_BUNDLE`, set to the two files' paths when `hikari-app` is compiled, make the app run them instead of downloading a sidecar, with no update checks. Packages leave them unset.
- `tools/release/build-ai-sidecar.sh` also makes the release assets ([distribution](distribution.md#the-ai-sidecar)) and runs `tools/startup.ts`, the startup check.
- `bun tools/compat.ts --runtime <runtime> --bundle <bundle> --app <name>=<api.json>...` runs `initialize` against each app's API reference.

## libass fork

Every build (Windows, Ubuntu, Fedora, the Linux floor packages and the Windows packages) links the [altqx/libass](https://github.com/altqx/libass) fork, built statically by `ports/libass` with `vcpkg_from_git` at master `93d1796b3e271d9e01ff6a80102acf1b7c80a0e5` (version string `0.17.5-altqx-93d1796b`). The user chose to pin the master commit, not a tag (2026-10-15). The port carries no patches: the fork has what used to be this overlay's two patches (the arm64 Windows assembly with clang and the font diagnostics below). The port keeps its options explicit: no libunibreak, no Core Text, DirectWrite on Windows and Fontconfig elsewhere, and `-Dlarge-tiles=false` (the rasterizer's 16x16 tiles, upstream's default).

The fork is upstream libass (0.17.5 plus upstream's later commits) with a performance batch: the event-time index (`ass_track_events_modified`), the frame atlas (`ass_frame_pack_atlas`) and the font diagnostics. On Yoru at 1080p (34,692 frames) its render CPU was 10.8-11.3 s against 17.4-19.9 s for upstream `4a05d81`, with every frame hash identical. The [event-index contract and threading rule](backends.md) apply to any code that touches an `ASS_Track`.

The Rust build probes libass through pkg-config inside the vcpkg prefix. Both `tools/sdk/provision-vcpkg.py` and `src/libass/libass_shim.c` require `LIBASS_HAS_TRACK_EVENTS_MODIFIED`, `LIBASS_HAS_FRAME_ATLAS`, `LIBASS_HAS_FONT_DIAGNOSTICS`, `LIBASS_HAS_FRAME_DISPATCH`, `LIBASS_HAS_FRAME_THREADS` and `LIBASS_HAS_ADD_FONT_REF`; the shim also requires `LIBASS_HAS_ATLAS_DIRTY_REGIONS` and `LIBASS_VERSION >= 0x01705050`. The feature checks matter because upstream can use the same version number.

`hikari-libass` registers a synchronous frame dispatcher with `ass_set_frame_dispatch`. Independent bitmap composites and vector clip masks share the overlay worker pool (one thread less than the machine has, up to eight), and so do the whole events that `ass_set_frame_threads` draws at once. Each job writes its own bitmap. All jobs finish before collision placement or blending. The renderer keeps font callbacks and cache updates on the calling thread and runs small batches serially. If the pool is unavailable or a dispatch fails, libass runs the batch serially.

### Font diagnostics (N4, 2026-10-03)

The fork's font diagnostics API (`ass_set_font_diagnostics`, `ASS_FontDiagnostics` version `ASS_FONT_DIAGNOSTICS_VERSION` 1, `LIBASS_HAS_FONT_DIAGNOSTICS`) is what the font collector uses to verify identity (F47-abi). Until 2026-10-15 it was this overlay's `hikari-font-diagnostics.patch` under `ass_hikari_*` names. The user chose plain libass-style names when it moved into the fork. Per library it reports:

- every selection, with its stage (`ASS_FONT_STAGE_REQUESTED`, `_DEFAULT_FAMILY`, `_FALLBACK` or `_DEFAULT_PATH`) and a reader for stream bytes;
- each opened face's actual index, face count and variation coordinates (with FreeType 2.9 or newer);
- glyphs libass emboldens or slants synthetically;
- characters no face covers.

Rendering is unchanged; the hooks only observe. A fork update must keep the API and pass `hikari-font-sys`'s tests. On Linux those tests set `FONTCONFIG_FILE` to a generated configuration that lists only the fonts they generate. On Windows they use DirectWrite and the installed fonts.

## Exact maths and table order in LuaJIT (2026-12-24)

Generated Lines in a `.hss` must be the same bytes on every system ([hss.md](formats/hss.md#the-maths-library)), and the C library's `sin` or `pow` isn't.

- **`ports/hikari-cmath`** holds 17 functions of CORE-MATH (MIT) as `hk_sin`, `hk_pow` and so on. Each is built twice, with and without fused multiply-add, and the processor picks one when the program runs; both give the correctly rounded result. A processor without it uses musl's exact `fma` (MIT), which is slower. `portfile.cmake` lists our changes to the sources.
- **Compilers:** GCC or Clang on Linux. On Windows clang-cl, from Visual Studio's "C++ Clang tools" or `Program Files\LLVM`; without either, vcpkg downloads its pinned LLVM.
- **`hikari-cmath-sys`** is the Rust crate. With the `vcpkg` feature it links the port, otherwise it compiles the same files. Its test compares a million results per function with fixed fingerprints on every system.
- **`ports/luajit`** adds `hikari-exact-maths.patch`, which routes `math.*` and `^` there in the interpreter, the compiler and constant folding, and `hikari-table-order.patch`, which places string keys by their text instead of a random number for each process. A LuaJIT update must re-apply both and pass `luajit_runtime`.

## LuaJIT fusion patch (2026-10-03)

The owned LuaJIT overlay (`ports/luajit`, the vcpkg port at the 2026-09-08 snapshot) adds `hikari-xload-fusion-across-calls.patch`. On x86/x64 the stock backend fuses an FFI memory load (XLOAD) into a later instruction's operand without checking for a C call (CALLXS) in between, so the load can run after that call. An older `aegisub/re.moon` read a search result and then called `ffi.C.free` on it (`first, last = res[0], res[1]`). Once traced, the read of `res[1]` could land after the free and return glibc's tcache link word. `re.split` and `re.find` then lost matches in streaks. This was the intermittent `LuaHelper.NativePreloadsMatchTheLegacyModules` failure (about 4% of runs; 60% with the `RegexTraced` loop). The patch treats a CALLXS as a fusion conflict for XLOAD and changes nothing else; other fusion and the other backends are untouched. A LuaJIT update must re-apply it, or confirm that upstream fixed it, and `#re.split("a,b,,c", ",")` must still be 4 on every pass of a loop of 3,000.
