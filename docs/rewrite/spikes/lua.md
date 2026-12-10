# Spike: Automation Lua helper on `mlua` + LuaJIT (#1884)

Phase 0 check for Q1122 / Q1133: can the Automation Lua helper move to Rust on `mlua` + LuaJIT without Lua errors corrupting or aborting Rust frames on Linux x64 and Windows x64 MSVC, and can it load and run HikariSub's bundled macros and Lua libraries unchanged?

Measured 2026-12-10. Sections 1–5 are observed facts from running the standalone spike workspace (`spikes/lua/` on branch `spike/lua`, head `ce0837c`, draft CI PR #1899). Section 6 holds the per-platform go/no-go verdict and Phase 1 recommendation.

## Summary

| Platform | Verdict | Recommended route | Why |
|---|---|---|---|
| Linux x64 | **Go** | `mlua = "=0.12.3"` (`luajit52`, non-vendored) linked to HikariSub's patched vcpkg LuaJIT, `panic = "unwind"` | 10/10 unwind/drop/panic/coroutine/hook/C-module cases pass with every Rust `Drop` guard firing; 6/6 bundled-macro and Lua-library suites pass (12/12 Autoload scripts load, `BezierToText` and `fsp-to-pos` match goldens byte-for-byte, `natives.lua` 9/9 pass). |
| Windows x64 MSVC | **Go** | `mlua = "=0.12.3"` (`luajit52`, non-vendored) linked to HikariSub's patched vcpkg LuaJIT, `panic = "unwind"` | 10/10 unwind/drop/panic/coroutine/hook/C-module cases and 6/6 bundled-macro/library suites pass on `windows-2025` latest MSVC (including loading the shipped `SubInspector.dll` via LuaJIT FFI). **Caveat:** CI used `mlua/vendored`, which hides three differences from `ports/luajit/` (Section 4); Phase 1 must link the vcpkg port and verify once on Windows. |

Both platforms **require `panic = "unwind"`** for the `hikari-lua-helper` binary. Under `panic = "abort"`, Lua errors through `mlua` callbacks or metamethods immediately abort (`SIGABRT` / `exit(1)` on Linux; `0xC0000409` `__fastfail` on Windows MSVC).

## 1. Environment, versions, and build setup

- **Local Linux machine:** AMD Ryzen 5 5600 (6 cores / 12 threads), Linux `7.3.6-16-omarchy` x86_64, CPU-only (no GPU adapter involved).
  - Toolchain: `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`.
  - LuaJIT: HikariSub's patched vcpkg port (`ports/luajit/`, LuaJIT ref `c6ffc141a8`, `LUAJIT_ENABLE_LUA52COMPAT`, `LUAJIT_DISABLE_BUFFER`, `hikari-xload-fusion-across-calls.patch`), linked via `pkg-config` (`libluajit-5.1.a`).
  - Build footprint: `out/cargo/n2` = `412 MiB` (debug + `release-abort` + clippy); peak RSS during `release-abort` build = `418 MiB`, test run peak RSS = `95.6 MiB`, full test runtime = `1.75 s`.
- **GitHub Actions Linux x64** (PR #1899, head `ce0837c`, job `149331597093`):
  - Runner: `ubuntu-26.04`, `Linux 7.0.0-1020-azure x86_64`, `rustc 1.100.1`, `mlua/vendored` (`luajit-src 210.7.5+63c8f1a`).
  - `cargo fmt --check`, `cargo clippy --features vendored --all-targets -- -D warnings`, `cargo test --features vendored` (`1.70 s`), `unwind_probe`, and per-case `release-abort` matrix all ran.
- **GitHub Actions Windows x64 MSVC** (PR #1899, head `ce0837c`, job `149331596212`):
  - Runner: `windows-2025`, latest Visual Studio x64 MSVC (`vcvars64.bat`), `rustc 1.100.1`, `mlua/vendored` (`luajit-src 210.7.5+63c8f1a`).
  - `cargo clippy --features vendored --all-targets -- -D warnings`, `cargo test --features vendored`, `unwind_probe`, and per-case `release-abort` matrix all ran and passed.

## 2. Unwind and drop safety (`panic = "unwind"` vs `panic = "abort"`)

### Mechanism verified in `mlua 0.12.3` + LuaJIT

LuaJIT on both x86_64 Linux (`_Unwind_RaiseException` over DWARF `.eh_frame`) and x64 Windows MSVC (`RaiseException(0xE24C4A00)` over Win64 SEH) uses external unwinding rather than `setjmp`/`longjmp`.

In `mlua 0.12.3` (`mlua-sys 0.14.0`):
- Every Lua C API function and `lua_CFunction` callback is declared `extern "C-unwind"`.
- Rust callbacks run through `callback_error` (`mlua/src/util/error.rs`), which executes the user closure inside `std::panic::catch_unwind`, drops every user Rust local on error or panic, writes `WrappedFailure::Error` or `WrappedFailure::Panic` into a pre-allocated userdata slot, and only then calls `ffi::lua_error(state)` from a frame with zero live `Drop` locals.
- Lua API operations that can invoke metamethods or allocate (e.g., `Table::get`, `Table::set`, `Table::len`) execute inside `protect_lua_call` / `protect_lua_closure`, which pushes a Rust `extern "C-unwind" fn do_call` behind `lua_pcall`.
- When a Rust callback panics, `mlua` carries `WrappedFailure::Panic` past Lua's `pcall` and calls `std::panic::resume_unwind` inside `pop_error` on the Rust side; catching that panic leaves the `Lua` state intact and usable.

For comparison against `mlua`'s `extern "C-unwind"` boundary, the spike also built a thin C error trampoline (`spikes/lua/c/trampoline.c`): Rust returns a `#[repr(C)] HikariTrampolineResult` normally and exits its stack frame before C calls `lua_error(L)`, so zero Rust frames sit on the Lua unwind path.

### Observed 10-case matrix

Every Rust callback and outer test scope holds `DropGuard` counters verified against exact expected drop counts after errors, `pcall`, `xpcall`, `coroutine.resume`, and `debug.sethook` cancellation.

| Case | Linux patched (`unwind`) | Linux CI `vendored` (`unwind`) | Windows MSVC `vendored` (`unwind`) | Linux (`panic = "abort"`) | Windows MSVC (`panic = "abort"`) |
|---|---|---|---|---|---|
| `direct_lua_errors` (`error()`, syntax error, stack overflow) | PASS (Drop=1/1) | PASS | PASS | PASS (`rc=0`) | PASS (`rc=0`) |
| `metamethod_errors_through_mlua_table` (`__index`/`__newindex`/`__len`) | PASS (Drop=1/1) | PASS | PASS | **ABORT (`rc=134`, `SIGABRT`)** | **ABORT (`0xC0000409`)** |
| `rust_callback_err_drops` (`pcall` + uncaught + post-error call) | PASS (Drop=6/6) | PASS | PASS | **EXIT (`rc=1`)** | **ABORT (`0xC0000409`)** |
| `reentrant_rust_lua_rust_lua_error` (7 frames + `xpcall`) | PASS (Drop=12/12) | PASS | PASS | **EXIT (`rc=1`)** | **ABORT (`0xC0000409`)** |
| `rust_panic_in_callback` (`pcall` bypass + `catch_unwind` + reuse) | PASS (Drop=1/1) | PASS | PASS | N/A | N/A |
| `coroutine_yield_and_error` (yield then Rust `Err`) | PASS (Drop=2/2) | PASS | PASS | **EXIT (`rc=1`)** | **ABORT (`0xC0000409`)** |
| `debug_sethook_cancel` (instruction hook returning `Err`) | PASS (Drop=hits) | PASS | PASS | **EXIT (`rc=1`)** | **ABORT (`0xC0000409`)** |
| `direct_c_lua_error` (C function calling `lua_error`) | PASS | PASS | PASS | PASS (`rc=0`) | PASS (`rc=0`) |
| `thin_c_trampoline` (C returns `lua_error` after Rust returns) | PASS (Drop=4/4) | PASS | PASS | PASS (`rc=0`, Drop=3/3) | PASS (`rc=0`) |
| `c_module_errors_lpeg_luabins` (`lpeg.P()` + corrupt `luabins`) | PASS | PASS | PASS | PASS (`rc=0`) | PASS (`rc=0`) |

### Named finding: metamethod errors through `mlua::Table::get` abort under `panic = "abort"`

This is the failure mode a Phase 1 author can trigger by accident even if they never raise errors from their own Rust callbacks. Reading a field from any script-supplied table (`tbl.get("x")`, `tbl.set(...)`, `tbl.len()`) invokes Lua metamethods on this exact call path:

```text
Table::get::<i64>("x")
  -> <mlua::table::Table>::get_impl::<i64, &str>
    -> mlua::util::error::protect_lua_call
      -> lua_pcall
        -> lj_BC_FUNCC
          -> <mlua::table::Table>::get_impl::do_call   (extern "C-unwind", Rust)
            -> Lua __index metamethod calls error("mm-index-boom")
              -> LuaJIT external unwinder hits Rust landing pad
                -> core::panicking::panic_cannot_unwind
                  -> Linux: SIGABRT (rc=134)
                  -> Windows MSVC: __fastfail (0xC0000409, rc=-1073740791)
```

Under `panic = "abort"`:
- On Linux, `do_call` hits `panic_cannot_unwind` (`rc=134`), while `mlua::callback_error` frames lack unwind tables so `_Unwind_RaiseException` returns `_URC_END_OF_STACK` and LuaJIT's default panic handler silently terminates the process with `exit(1)`.
- On Windows x64 MSVC, all five `mlua` Rust-frame paths (`metamethod_errors_through_mlua_table`, `rust_callback_err_drops`, `reentrant_rust_lua_rust_lua_error`, `coroutine_yield_and_error`, `debug_sethook_cancel`) hit `core::panicking::panic_cannot_unwind` and terminate with `0xC0000409` (`STATUS_STACK_BUFFER_OVERRUN` / `__fastfail`).
- The thin C trampoline (`c/trampoline.c`) passes cleanly under `panic = "abort"` on both Linux and Windows MSVC (`rc=0`) because Rust returns normally before C calls `lua_error(L)`. However, a C trampoline only protects explicit callbacks; protecting table/value access under `panic = "abort"` would require bypassing `mlua`'s `Table`/`Function` wrappers and writing a raw Lua C API layer.

### Current workspace and release-build panic strategy

An audit of `rust/Cargo.toml`, every `rust/**` crate manifest, `cmake/`, and `.github/workflows/` (`rust.yml`, `release.yml`, `package-linux.yml`, `package-windows.yml`) shows **no `panic = "abort"` or `-C panic=abort` setting anywhere**. Every profile today uses Rust's default `panic = "unwind"` (which `rust/crates/bridge-guard` also requires for `catch_unwind`).

**Rule for Phase 1:** `hikari-lua-helper` is a separate process and **must be built with `panic = "unwind"`**. Put a compile-time guard at the top of the helper crate so a future workspace-wide profile edit can never silently break Lua error handling:

```rust
#[cfg(panic = "abort")]
compile_error!("hikari-lua-helper requires panic = \"unwind\" because mlua unwinds LuaJIT errors across extern \"C-unwind\" frames");
```

If the main GPUI binary ever adopts `panic = "abort"`, keep `hikari-lua-helper` on `panic = "unwind"` (either via a separate profile/workspace or binary build config). Only if `hikari-lua-helper` itself were ever forced onto `panic = "abort"` would the thin C trampoline + raw C API route be necessary.

## 3. Bundled macros and Lua library parity

`spikes/lua/src/host.rs` implements an `mlua` Automation 4 host over `hikari-ass` (`load_ass`, `encode_ass`) and `hikari-subtitle` (`Document`), with `subs` userdata (`__index`, `__newindex`, `__len`, `__ipairs`, `delete`, `deleterange`, `insert`, `append`, `lengths`, `script_resolution`), `aegisub.*` (`register_macro`, `cancel`, `log` with trace-level filtering, `dialog.display`, `progress.*`, `decode_path`, `text_extents`, `parse_karaoke_data`), MoonScript module loader (`moonscript.to_lua` + `line_tables`), and native preloads (`aegisub.__re_impl` on `pcre2`, `aegisub.__unicode_impl` with `unicode-segmentation` `grapheme_end`, `aegisub.__lfs_impl`, and C-compiled `AutomationLPeg.c` + `Thirdparty/luabins`).

All 6 integration tests pass on Linux (patched vcpkg LuaJIT), Linux CI (`vendored`), and Windows x64 MSVC CI (`vendored`):

| Test suite | Coverage | Linux (patched) | Linux CI (`vendored`) | Windows MSVC (`vendored`) |
|---|---|---:|---:|---:|
| `bundled_scripts_load_unchanged` | Loads all 12 first-party Autoload scripts (`macro-1-edgeblur.lua`, `macro-2-mkfullwitdh.lua`, `strip-tags.lua`, `cleantags-autoload.lua`, `karaoke-auto-leadin.lua`, `select-overlaps.moon`, `BezierToText.lua`, `gradient-factory.lua`, `skew gradient.lua`, `fsp-to-pos.lua`, `a-mo.Aegisub-Motion.moon`, `l0.DependencyControl.Toolbox.moon`) | PASS | PASS | PASS |
| `bundled_macro_bezier_latin_and_thai_match_goldens` | Runs `BezierToText.lua` on `bezier-latin.ass` and `bezier-thai.ass`; compares full `.ass` output byte-for-byte against `bezier-latin.out.ass` and `bezier-thai.out.ass` | PASS | PASS | PASS |
| `bundled_macro_fsp_matches_goldens_and_cancel` | Runs `fsp-to-pos.lua` on `fsp.ass` (from-line -> `fsp.out.ass`, from-dialog `12.5` -> `fsp-value.out.ass`, cancel button -> `RunOutcome::Cancelled`) | PASS | PASS | PASS |
| `bundled_macros_edgeblur_strip_cleantags_overlaps_and_skew` | Runs `macro-1-edgeblur.lua`, `strip-tags.lua`, `cleantags-autoload.lua`, `select-overlaps.moon`, and `skew gradient.lua` end-to-end | PASS | PASS | PASS |
| `lua_library_natives_fixture` | Runs `tests/backends/lua-fixtures/natives.lua`: `Regex`, `RegexTraced` (`3000 × re.split`), `Unicode`, `Graphemes`, `GraphemesFallback`, `Lpeg`, `Luabins`, `Lfs`, `Util` | PASS (9/9) | PASS (9/9) | PASS (9/9) |
| `lua_library_luajit_build_and_moonscript_and_assfoundation` | Runs `luajit-build.lua`, `moon-macro.moon` (execution + error), `assf-default-tags.lua` (1280×720 and 640×360 in the same helper via `l0.ASSFoundation` + `DependencyControl`), plus `json`, `cleantags`, `Yutils`, and `aegisub.util` | PASS | PASS | PASS |

Two implementation details surfaced by running real macros over `hikari-ass` / `hikari-subtitle`:
1. `hikari_ass::load_ass` stores raw comma-split style fields in `StyleRecord.fields` (so `fields[0]` retains a leading space after `Style:`), while `StyleRecord.name` is trimmed. Trimming `fields` when staging styles fixed `karaskel.collect_head` lookup of named styles like `Spaced` and achieved byte-for-byte golden parity on `BezierToText` and `fsp-to-pos`.
2. `Document::arrange_lines` rejects an arrangement if any live line in the `Document` is omitted; deleted lines must be removed via `Document::remove_lines_if` before calling `arrange_lines`.

On Windows x64 MSVC, `Automation/automation/Include/SubInspector/Inspector/SubInspector.dll` already ships in-tree and loaded cleanly via LuaJIT FFI inside `l0.ASSFoundation` without any stub. On Linux, CMake previously compiled `Thirdparty/SubInspector/src/SubInspector.c` into `libSubInspector.so`; the spike used a Linux-only `package.preload["SubInspector.Inspector"]` stub when `libSubInspector.so` was not staged.

## 4. What CI `vendored` LuaJIT hides vs HikariSub's patched port

Both CI jobs built with `--features vendored` (`luajit-src 210.7.5+63c8f1a`), whereas HikariSub ships its patched vcpkg port (`ports/luajit/`, tested locally on Linux). That gap hides four things that Phase 1 must close:

1. **Missing `hikari-xload-fusion-across-calls.patch` (`lj_asm_x86.h`):** HikariSub's port prevents LuaJIT's x86/x64 JIT backend from fusing an `XLOAD` memory operand across an `IR_CALLXS` FFI call (such as `re.moon` reading `res[0], res[1]` right before `ffi.C.free(res)`). `RegexTraced` (`3000 × re.split`) passed on `vendored` in this CI run, so the unpatched build did not happen to miscompile that trace, but CI did **not** exercise our patched JIT codegen.
2. **Missing `-DLUAJIT_DISABLE_BUFFER`:** `ports/luajit/` disables `string.buffer` on both Linux and Windows (`pcall(require, "string.buffer") == false`, verified locally in `luajit-build.lua`). `vendored` leaves `string.buffer` enabled (`true`).
3. **Windows MSVC CRT mismatch (`LNK4098`):** In the Windows CI log, `luajit-src`'s `msvcbuild.bat static` built `lua51.lib` against static `/MT` (`LIBCMT`), producing:
   ```text
   LINK : warning LNK4098: defaultlib 'LIBCMT' conflicts with use of other libs; use /NODEFAULTLIB:library
   ```
   against Rust's default `/MD` (`MSVCRT`). Mixing CRTs is hazardous whenever LuaJIT FFI calls `ffi.C.free` on pointers returned by Rust `libc::malloc` (as `aegisub/re.moon`, `aegisub/unicode.moon`, and `aegisub/lfs.moon` do). HikariSub's vcpkg port (`ports/luajit/msvcbuild.patch`) aligns CRT linkage with the vcpkg triplet and avoids `LNK4098`.
4. **LuaJIT upstream commit drift:** `luajit-src 210.7.5` builds commit `63c8f1a`, while `ports/luajit/portfile.cmake` pins `c6ffc141a8762b41703f9287d63d93622a13dd8f` (2026-09-08).

## 5. New crates and licence audit

All crates evaluated in `spikes/lua/` (none added to the main workspace yet) carry GPL-3.0-compatible licences:

| Crate | Version | Licence | Role |
|---|---|---|---|
| `mlua` | `=0.12.3` | `MIT` | Safe Rust LuaJIT binding (`features = ["luajit52"]`, no `vendored` in Phase 1) |
| `mlua-sys` | `=0.14.0` | `MIT` | FFI declarations (`extern "C-unwind"`) and `pkg-config` / `LUA_LIB` linkage |
| `pcre2` | `=0.2.11` | `Unlicense OR MIT` | `aegisub.__re_impl` backend (replaces `Boost::regex` + ICU `u32regex`) |
| `pcre2-sys` | `=0.2.10` | `Unlicense OR MIT` | Native PCRE2 build / linkage |
| `unicode-segmentation` | `=1.14.0` | `MIT OR Apache-2.0` | UAX #29 extended grapheme clusters for `aegisub.__unicode_impl.grapheme_end` |
| `bstr` | `1.14.0` | `MIT OR Apache-2.0` | Transitive (`mlua`) |
| `parking_lot` | `0.12.5` | `MIT OR Apache-2.0` | Transitive (`mlua`) |
| `rustc-hash` | `2.1.4` | `Apache-2.0 OR MIT` | Transitive (`mlua`) |
| `either` | `1.19.0` | `MIT OR Apache-2.0` | Transitive (`mlua`) |
| `maybe-dangling` | `0.1.2` | `Zlib OR MIT OR Apache-2.0` | Transitive (`mlua`) |

Note: `pcre2` replaces `Boost::regex` cleanly for `aegisub.re`; Phase 1 should check whether `pcre2-sys` should link the SDK's vcpkg `pcre2` port (Q1126 keeps PCRE2) rather than building bundled PCRE2.

## 6. Verdict and Phase 1 recommendation

**Verdict: Go on both Linux x64 and Windows x64 MSVC.**

Recommended route on **both** platforms: **`mlua = "=0.12.3"` (`default-features = false, features = ["luajit52"]`, never `vendored`) linked against HikariSub's patched vcpkg LuaJIT port, built with `panic = "unwind"`**.

### What Phase 1 should build

1. **Helper binary (`hikari-lua-helper`) on `mlua` + `hikari-helper-endpoint`:**
   - Add `#[cfg(panic = "abort")] compile_error!(...);` at the crate root so `panic = "unwind"` is permanently enforced.
   - Link HikariSub's patched vcpkg LuaJIT port: `pkg-config` on Linux, `LUA_LIB` / `LUA_LIB_NAME` / `LUA_LINK` (matching `/MD` CRT) on Windows MSVC. Run the full unwind suite (`tests/unwind.rs`) against the vcpkg LuaJIT port on Windows (CI or VM) once wired up to close the `vendored` gap from Section 4.
   - Compile `AutomationLPeg.c` and `Thirdparty/luabins/src/*.c` via `cc` against the vcpkg LuaJIT include path (`extern "C-unwind"` for `luaopen_lpeg` / `luaopen_luabins`).
2. **Native preloads in pure Rust (dropping Boost and ICU from the Lua helper):**
   - `aegisub.__re_impl` on PCRE2 (`pcre2` crate or SDK vcpkg `pcre2`), matching Boost `u32regex` flags and `match`/`search`/`replace` semantics.
   - `aegisub.__unicode_impl` using Rust UTF-8 case mapping (with full case-folding for `ß`/`ẞ` and Unicode special-casing via `icu4x` if full locale-independent folding parity is needed) + `unicode-segmentation` for `grapheme_end`.
   - `aegisub.__lfs_impl` on `std::fs` (using UTF-8 paths cleanly on Windows too).
   - Port `util_impl`, `karaskel_tables`, `shape_tables` (FreeType/libass outline shim), `kara_templater`, `lua_host_cache`, and `lua_nodes` (`aegisub.hikari.*`) cleanly into Rust.
   - On Windows, verify that `ffi.C.free` inside `aegisub/{re,unicode,lfs}.moon` resolves to the exact same CRT heap as Rust's `libc::malloc` once linked against vcpkg LuaJIT (matching `/MD`, zero `LNK4098`).
3. **Automation native FFI staging (preserving `src/helpers/lua/CMakeLists.txt` layout under Cargo/packaging):**
   - Keep building and staging the five `requireffi`-loaded shared libraries alongside `Automation/automation/Include/`: `BM/BadMutex`, `PT/PreciseTimer`, `DM/DownloadManager`, `clipper2/clipper2`, and Linux `SubInspector/Inspector/libSubInspector.so` (Windows already ships `SubInspector.dll`).
4. **Small repo hygiene note:** root `.gitignore:36` ignores `[Bb]in/`, which silently hides `src/bin/*.rs` unless explicitly unignored (e.g., `!**/src/bin/`).
