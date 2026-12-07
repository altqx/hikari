# Rust migration audit: src/ and tests/ (#1311)

Card: [#1311](https://github.com/altqx/hikari/issues/1311), wave 10, v0.1.0-beta.7. A read-only audit. It does not cover interop crates or build tools; a separate research note covers those.

Checkout: main detached at `b79059df4` (2026-11-18 06:23 +07). Since then, main has gained one commit, `003032e0e` (#1282, timing parity). It does not change any conclusion here.

Method: line counts, `#include <Q…>` and `Q_OBJECT` greps, the CMake module rules, test registration counts, `git log`, and GitHub issues and PRs (open, merged and closed). All file:line references are to that checkout.

---

## Summary

- **Most of the C++ is already Qt-free, and CMake enforces it.** `core`, `application`, `api`, `plugins`, `json`, `minisign`, `regex`, `themes` and every helper process have no Qt include. `hikari_module(... ALLOW ...)` rejects a Qt link at configure time (`cmake/HikariModules.cmake:7-54`, `src/core/CMakeLists.txt:13`, `src/application/CMakeLists.txt:56`, `src/api/CMakeLists.txt:8`, `src/plugins/CMakeLists.txt:13`). That covers about 148,000 lines out of about 265,000 lines of C++.
- **Qt lives in three places:** `src/ui` (41k lines of C++ plus 71.5k lines of QML), `src/app` (55.7k lines: the composition root and the QObject controllers) and parts of `src/backends` (30k lines: Qt Multimedia, QProcess, Qt Network, QtKeychain).
- **Process boundaries already exist.** The Lua helper, the plugin helper, the media (FFMS2) helper and `confine` are separate Qt-free executables. They speak one binary framing (`HKRI`, `src/backends/include/hikari/backends/helper_protocol.h:3-5`). A Rust helper can replace a C++ one without touching Qt, as long as the wire format stays at version 1.
- **Wave 9's headline incidents would not have been prevented by Rust.** #1294 is an algorithm in Qt-free C++, called too often from QML bindings. #1290 and #1297 are fsyncs on the GUI thread in Qt code. #1304 is two squash merges that each added the same function, which a Rust compiler also rejects. #1260 is inside Qt Quick's render thread. Rust would have prevented a different class of bug: #1266 (a null `default`), #1122 (a pointer into a freed temporary), `f5faedb74` (reading past a macro snapshot) and `aa91ef4df` (a dangling view of a Line's text).
- **Most crashes come from Qt Quick, not from our logic.** Those are #1260, #781, #1026, #1051, #883, #967, #1164, #1175, #1265 and #524. Moving logic to Rust won't touch them.
- **There is no fuzzing and no sanitizer build**, although `docs/testing.md:38` asks for ASan and UBSan nightly. Every parser of untrusted bytes is fuzz-free: ASS/SRT, JSON, plugin manifests, helper frames, zip and tar.gz, srv3 and TTML XML, and KRC. Rust plus fuzz targets is the clearest gain on offer.
- **Recommended first moves:** (1) the helper framing and minisign verification as a small pilot; (2) the plugin package, manifest, installer and archive checks; (3) the subtitle codec (ASS and the text formats, with the time types) behind a bytes-in, bytes-out boundary; (4) one durable file writer for documents, recovery, sessions, layouts and settings; (5) the media helper.
- **Keep in C++:** the Qt Quick UI, the composition root, the QObject controllers, the Qt Multimedia and PortAudio paths, the libass renderer, DirectShow and CSRI, and the AI bridge. Move the LuaJIT hosts last, or never: Aegisub compatibility depends on exact LuaJIT, Boost.Regex and ICU behaviour.
- **The tests split three ways.**
  - About 2,850 pure-logic GoogleTest cases (core, application, api, plugins) port easily when their code moves.
  - About 900 backend cases need native libraries or spawn helpers. The helper-driven ones can move to Rust early, as black-box process tests.
  - About 2,100 QtTest functions and 21 Spix workflows (110k lines) drive the QML UI. Moving those to `cargo test` is by far the largest and riskiest part of #1311.
- **Collisions:** the plugin layer is the hottest area in wave 9. Six open PRs and nine open cards change `src/plugins`, `src/api` and the plugin protocol. The document write path is changed by #1272 and #1214. The codec is changed by #1214 (encodings) and #1229/#1272 (format registry). The media helper and the helper framing are free today.
- **Hard constraints:**
  - The API, sidecar, Lua, plugin and media protocol versions stay at 1, and `tests/api/reference-v1.json` is frozen.
  - The `HKRI` framing must stay byte-compatible.
  - The output must stay byte-exact against the legacy observations.
  - FMA must stay off for srv3 and HSL.
  - Legacy matching needs PCRE2-16.
  - Lua errors unwind through native frames.
  - AGENTS.md's comment rules clash with Rust's `// SAFETY:` convention.
  - ADR 0008, ADR 0013 (with `docs/document-model.md:48`), ADR 0015 (with `docs/testing.md`) and the `docs/architecture.md:9` module table would need superseding.

---

## 1. How the code is layered today

| Module | C++ lines | Qt coupling | Enforced by |
| --- | ---: | --- | --- |
| `src/core` | 24,141 | None | `hikari_module(hikari_core ALLOW PCRE2::16BIT Boost::dynamic_bitset)` |
| `src/application` | 90,979 | None | `ALLOW hikari_core hikari_json hikari_minisign Hikari::clipper2` |
| `src/api` | 8,644 | None | `ALLOW hikari_json hikari_application hikari_core hikari_regex` |
| `src/plugins` | 3,215 | None | `ALLOW hikari_api hikari_minisign` |
| `src/json`, `regex`, `minisign`, `themes` | 1,570 | None | Their own `hikari_module` lines |
| `src/helpers` (lua, plugin, media, confine) | 9,896 C++ + 2,389 C (LPeg) + 471 Lua | None (separate executables) | `src/helpers/*/CMakeLists.txt` |
| `src/backends` | 30,160 | 85 of 155 files include Qt; 24 are QObjects | `ALLOW ... "Qt6::*"` |
| `src/app` | 55,690 | 148 of 167 files; 47 QObjects | Composition root |
| `src/ui` | 41,140 C++ + 71,558 QML | 137 of 147 files; 57 QObjects | `ALLOW "Qt6::*" "KDAB::*"` |
| `src/ai-sidecar` | 16,898 TypeScript | Not C++ (ADR 0026) | Out of scope |

Rust is already in the repo:
- `tools/crash/dwarf_reduce` is a cargo crate that the release job builds and tests (`.github/workflows/release.yml:317,521`; owner Q762 on #1209).
- harper-ls is a Rust binary shipped in the packages (`docs/build.md:209`).

The coupling that matters for a boundary is the Document type, not Qt:

| Who uses `core::Document` / `LineRecord` | Files | Uses `EditSession` |
| --- | ---: | ---: |
| `src/application` | 117 | 95 |
| `src/app` | 24 | 28 |
| `src/ui` | 14 | 7 |
| `src/api` | 9 | 10 |

So moving the Document model itself means moving the whole application layer. Moving the codec (bytes ↔ Document) does not: outside core, only 12 files call `loadAss`/`loadSubtitle`/`encodeAss`/`encodeSubtitle`.

---

## 2. Area by area

"Tests" counts GoogleTest `TEST`/`TEST_F`/`TEST_P` cases, or QtTest functions where marked. A TEST_P counts once, however many instances it expands to. Where a Qt-free test suite uses Qt at all, it is QtCore for reading fixtures: 18 files use `QFile` and 12 use `QJson*`. Each is trivial to replace.

### 2.1 Subtitle core (`src/core`, 24.1k lines, Qt-free)

| Area | Files | Lines | What it does | Crucial? | History | Tests | External deps → Rust needs |
| --- | --- | ---: | --- | --- | --- | --- | --- |
| ASS parse and save, Document records | `ass_load`, `ass_save`, `document.h`, `extradata`, `aegisub_folds`, `ass_attachments`, `subtitle_load`, `style` | 3,364 | Byte-preserving load and save. An unchanged Document encodes to its input bytes (`ass_save.h`). Covers `[Aegisub Extradata]`, `[Hikari]` and Project Garbage. | **Highest impact.** A bug silently corrupts every saved file and every autosave. | Few recorded bugs. 22 commits since 10-18, none fix-like. | About 142 cases: `ass_load` 15, `ass_save` 23, `extradata` 25, `hikari_section` 16, `style` 9, `srt` 8, `time` 17, and others. Byte-exact legacy observations under `tests/fixtures/legacy-observations`. Port directly. | None beyond std → pure Rust |
| Time and frame | `time`, `checked`, `frame_timeline`, `frame_shrink` | 805 | Microsecond DocumentTime, checked arithmetic, rational rates, frame lookups (`docs/time-semantics.md`) | Foundation for everything timed | Stable (4 commits) | `time_tests` 17, with approved-departure and legacy fixtures | None → pure Rust. Needed by any Rust codec. |
| Other formats | `srt`, `line_formats`, `export*`, `srv3_*`, `lyrics_*`, `matroska` | 11,167 | SRT, MicroDVD, MPL2, TMPlayer, plain text; export to TTML/IMSC, srv3, flat text; lyrics import (TTML, KRC) | Import parses untrusted third-party files; export writes delivery files | 59 commits | About 101 cases: `export` 30, `srv3` 14, `lyrics_import` 42, `matroska` 15 | srv3 needs FMA off (`src/core/CMakeLists.txt:7`). Rust never contracts on its own, but must not use `mul_add`. |
| Tags, text, spelling, grammar | `tag_*`, `text_projection`, `clipboard_rows`, `editor_*`, `colour_space`, `graphemes`, `legacy_regex`, `lua_pattern`, `spelling*`, `grammar*`, `karaoke_checks`, `line_groups` | 9,787 | Override-tag parsing and transfer, clipboard rows, legacy regex on UTF-16 | Medium: wrong edits are undoable | 73 commits | About 210 cases (`tag_transfer` 84) | PCRE2 16-bit for legacy regex parity (`src/core/CMakeLists.txt:11`). A Rust port must keep PCRE2 through its C API. |

### 2.2 Application layer (`src/application`, 91k lines, Qt-free)

| Area | Lines | What it does | Crucial? | History | Tests |
| --- | ---: | --- | --- | --- | --- |
| Document editing, undo, macros (`edit_session`, `macro_transaction`, `macro_validation`, `grid_*`, `find_replace`, `text_commands`, `select_lines`, `translation_mode` and others) | 12,243 | Drafts, commands, the 500-step history, group invariants, applying Lua macro results | **High.** Every edit goes through `EditSession::run`. | `f5faedb74` "Don't read past the macro snapshot's end" (`macro_transaction.cpp`). C06–C08 compatibility decisions. Branch `w9-pm-1216b` changes it now. | About 400 cases: `edit_session` 35, `macro_transaction` 23, `grid_*` 110, `find_replace` 48 |
| Files, recovery, sessions, settings (`document_files`, `write_coordinator`, `owned_file`, `recovery_store`, `session_file`, `legacy_autosaves`, `project`, `tiers`, `settings*`, `font_catalogs`, `timecodes_file` and others) | 9,004 | Save permits and destination ownership (`write_coordinator.h:61-68`: a `FilePort` adapter writes), recovery generations, sessions, settings import | **High: data loss** | 141 commits, the most churned Qt-free area. #583 (a Windows replace lost a save; fixed in `1a8ddbed7`, `win_file_port.cpp`). #1062 (an empty session replaced a real one; app side). #387, #397 (portable upgrade lost settings). | About 211 cases. Plus `posix_file_port` 7 and `win_file_port` 8 in backends. |
| Timing (`shift_times`, `timing_helpers`, `video_timing`, `legacy_timebase`, `aegisub_frame_times`, `audio_timing` and others) | 3,184 | Shift times, postprocessor, frame snaps | Medium. Changes are visible and undoable. | #1212 parity work just merged (#1270, #1282, #1293) | About 124 cases |
| Karaoke (`karaoke_*`, `kanji_timer`, `furigana`, `audio_karaoke`, `template_preview`, `generated_runs`) | 7,753 | Syllables, splitting, templater mode, previews | **Hang:** #1294. `documentMode` copies every Line on each binding read (`karaoke_templates.cpp:452-465`, called from `template_editor_controller.cpp:1468-1478`). | 88 commits. #1174, #1176. | About 219 cases (`kanji_timer` 69) |
| Typesetting and visual tools (`visual_*`, `motion_*`, `perspective_tracking`, `frame_bake`, `gradient*`, `shape_*`, `resample`, `interpolate` and others) | 31,830 | The largest area: geometry, drawings, motion data, perspective | Medium. Changes are previewed and undoable. **Hang risk:** `26eeb1204` bounded curve measuring on hostile drawings ("Codex security"). | #1122 (dangling pointer, in the test). `aa91ef4df` (dangling text view in `visual_perspective.cpp`). `986d57452` (overflow to inf). | About 462 cases (`visual_perspective` 107) |
| Node effects (`node_*`) | 5,479 | Graph evaluation that generates `fx` Lines | Medium | 19 commits | About 70 cases |
| Media controllers (`audio_*`, `video_*`, `playback_pipeline`, `subtitle_render`, `yuv_bgra`) | 10,268 | Qt-free state machines behind ports; the frame conversion pipeline | Medium. Hangs and stalls (#241, #1076). | #1295 changes `video_session` now | About 260 cases |
| Automation registry (`automation_*`, `document_scripts`, `dependency_control`, `compile_cache`) | 1,812 | Script registry and hotkeys for the Lua host | Medium | | About 45 cases |
| AI policy, update check (`ai_*`, `update_*`) | 3,450 | Provider config, review staging, update manifest checks | Security for the update path (minisign, ADR 0027) | | About 85 cases |

A memory note on undo: `EditSession` keeps up to 500 full Document copies (`edit_session.h:89`, `:219-234`). Each copy includes the original source bytes (`document.h:31-34`); every command starts from `core::Document next = document();` (`edit_session.cpp:299`). No incident yet. A redesign with structural sharing is natural in Rust, but only once Document moves.

Autosave encodes the whole Document on the GUI thread every 20 s while it is dirty (`app/application.cpp:4124-4129`, `application.h:1558`). Each edit also re-encodes the renderer copy for libass (`app/application.cpp:2039` → `rendererScript`, `application_translation.cpp:40-43`). So the ASS encoder is on the hot path, and an FFI boundary must not add a full Document copy per edit.

### 2.3 Hikari API (`src/api`, 8.6k lines, Qt-free)

- **What it does:** typed operations with JSON in and JSON out: `Api::call(caller, operation, params, reply)` (`api/include/hikari/api/api.h:170-180`). The composition root implements its host ports (`app/api_host.cpp`).
- **How crucial:** the gate between plugins, AI and MCP on one side and Documents on the other. It decides read and write marks and grants.
- **History:**
  - #1002 and #1129 were Main CI reds: write operations without an AI classification.
  - #1012: an accidental API v2 bump.
  - #1273: the reference has been stale since HA1.
- **Tests:** about 195 cases, including the frozen `tests/api/reference-v1.json` and the Markdown reference check (`docs/api.md:600-606`). They port easily.
- **Collisions:** churned by #1272, #1275, #1277, #1284 and #1285 right now.
- **Rust needs:** a JSON value and a JSON Schema check (`schema.cpp`) that match today's.

### 2.4 Plugins (`src/plugins`, 3.2k lines, Qt-free; plus the zip code in `src/app`)

- **What it does:**
  - Parses the manifest and checks it against its schema (`manifest.cpp`).
  - Checks the package: limits, paths, media and QML imports (`package.h:14-15`, `:44-50`).
  - Installs, with minisign key pinning (`installer.cpp`).
  - Reads the marketplace index (`marketplace.cpp`).
  - Keeps the registry (`registry.cpp`).
- **Untrusted input:**
  - The zip itself is read in `src/app/plugin_manager.cpp:50-91` with the private Qt `QZipReader` (`src/app/CMakeLists.txt:57`). The size bound trusts the sizes the zip directory declares (`:65-80`), then inflates each entry and only afterwards checks its size (`:86-88`).
  - Open PR #1275 adds a hand-written tar.gz and zip unpacker for downloaded programs (`src/plugins/archive.cpp`, zlib, up to 1 GiB and 16,384 files).
- **How crucial:** **security** (untrusted packages, signatures, key pinning, path traversal) and **crashes**.
- **History:**
  - #1266: a missing `default` was dereferenced (`manifest.cpp:241`, `:383` today).
  - #1304: main failed to build after two squash merges each added `strings()` to `manifest.cpp`.
- **Tests:** 133 cases in `tests/plugins` (`installer` 28, `manifest` 24, `marketplace` 18, `package` 16, `plugin_state` 32 and others), 37 in `tests/api`, 25 in `plugin_process`, and the UI's `plugin_*` QtTest suites.
- **Rust needs:** Ed25519 and BLAKE2b, today libsodium through vcpkg (ADR 0027:35); a zip reader and a gzip/tar reader; and the JSON value.

### 2.5 JSON, minisign, helper framing (Qt-free, small)

| Area | Lines | Role | Tests |
| --- | ---: | --- | --- |
| `src/json` | 617 | Parses every manifest, marketplace index, `plugins.json` and sidecar JSON-RPC message (`hikari::api::Json` is the same type) | `api/json_tests` (7 cases: thin) |
| `src/minisign` | 222 | Verifies update manifests and plugin signatures | `minisign_tests` 14 |
| `helper_protocol` and `helper_endpoint` (in backends, Qt-free) | 556 | `HKRI` framing, 64 MiB cap, incremental decoder (`helper_protocol.h:14`, `:52-64`). It reads frames from plugin helpers, which run untrusted Lua. | `helper_host_tests` 17, plus every helper suite indirectly |
| `lua_protocol`, `plugin_protocol`, `media_protocol` | 907 | Payload codecs for each helper (each protocol at version 1) | Through the helper suites |

### 2.6 Lua host (`src/helpers/lua` 9.7k, `src/backends` Lua host 1.3k)

- **What it does:** runs Aegisub automation macros, the native karaoke templater (`kara_templater.cpp`, 2,202 lines, built in by TH5b #833), karaskel, and LPeg and luabins (C), with one process per script (ADR 0006).
- **How crucial:** a crash only takes down one script's helper, by design. But macros write into Documents through `macro_transaction`.
- **History:**
  - A LuaJIT backend bug lost regex matches (patched in `ports/luajit`, `docs/build.md:269`).
  - #1298 (`set_undo_point`).
  - `w9-pm-1216b` and #1216 change it now.
- **Tests:** about 205 cases (`lua_helper` 73, `karaoke_templater` 58, `lua_node_helper` 13, `automation_manager` 14, `automation_thirdparty` 6, `motion_parity` 2 and others). They spawn the real helper, which suits black-box porting.
- **Native dependencies:**
  - Patched LuaJIT.
  - Boost.Regex, Boost.Locale and ICU.
  - FMA off for HSL (`helpers/lua/CMakeLists.txt:21`).
  - Lua errors unwind through C++ frames (`/EHc-`, `:29`).
- **Rust would need:** the same patched LuaJIT, a rule that no Lua error ever crosses a Rust frame, and the same regex and locale engines to keep unchanged scripts unchanged. That makes the parity risk high and the safety gain low.

### 2.7 Plugin helper and sandbox

- **Plugin helper** (`src/helpers/plugin`, 1.7k lines): a restricted LuaJIT with no `ffi`, `io`, `os` or `debug` (ADR 0022:28). #1272, #1275, #1277 and #1285 are changing it now.
- **Sandbox** (`sandbox_linux.cpp` 355, `sandbox_windows.cpp` 451, `confine.cpp` 158, `user_alone_*`):
  - Landlock and seccomp on Linux, AppContainer on Windows.
  - Links QtCore (`backends/CMakeLists.txt:85`) for QProcess.
  - **Security-critical.**
  - History: `04f429ba4` (an AppContainer profile race), #1038, #1163, #1120.
  - Tests: `sandbox_tests` 24. They need real kernel and OS features.

### 2.8 Media helper and media backends

| Area | Lines | Qt | Crucial | Tests | Native deps |
| --- | ---: | --- | --- | --- | --- |
| `src/helpers/media` (FFMS2 helper) | 1,203 | None (own process, ADR 0016) | Crash or hang while decoding; already contained by the process | `indexed_source_tests` 55, through the protocol | FFMS2 fork, FFmpeg 7.1.2, dav1d, zlib. Rust needs FFI to the FFMS2 C API. |
| libass renderer and font service, FreeType outlines, overlay blending, BGRA conversion | about 2,600 | Partly | Rendering correctness; `d8d90b078` (parse outside the renderer lock) | `libass_renderer` 27, `font_service` 18, `font_collection` 19, `overlay_blend` 8 | libass fork, FreeType, Fontconfig, DirectWrite |
| Qt general player, transport, DirectShow, CSRI | about 3,800 | Yes, plus COM | Playback | `general_player`, `transport`, `directshow` (QtTest), `csri` 23 | Qt Multimedia, DirectShow, VSFilterMod |
| PortAudio output, audio ring, audio box player | about 2,000 | Partly | Real-time callback; device loss | `audio_box_player` 26, `audio_engine` 14, `portaudio` 10 | PortAudio, SoundTouch |

### 2.9 AI bridge (`src/backends/ai_*` 13k, `src/app/ai_*` and others 7.2k, `src/application/ai_*` 2.2k)

- **What it does:** starts the sidecar with an environment allowlist, relays HTTP with key masking (`HttpRelay`), brokers external agents, runs MCP clients and the MCP server, and updates the sidecar (`docs/architecture.md:41-52`).
- **How crucial:** **security**: keys, sandbox and allowed hosts.
- **History:** 72 commits; #1038, #1107, #1220.
- **Tests:** about 304 backend cases with fake servers and sidecars.
- **Coupling:** 36 of 42 backend files are Qt (Qt Network, QProcess, QtKeychain, QZipReader). ADR 0026:210 keeps the key store and config "in C++ as the Settings model".

### 2.10 UI, controllers and composition (`src/ui`, `src/app`)

- **What it does:**
  - The QML shell, the painted Grid (ADR 0003) and docking (KDDockWidgets).
  - The controllers: `line_editor_controller`, `template_editor_controller`, `visual_tools_controller` and others.
  - `Application`, a 7,896-line `application.cpp` with a 1,865-line header.
  - Persistence written with `QSaveFile`: 56 call sites in 35 files, among them `workspace_layout.cpp`, `settings_files.cpp`, `list_files.cpp`, `session_json.cpp`, `project_file.cpp`, `analytics.cpp` and `crash_record.cpp`.
- **How crucial:** this is where the app's own crashes and freezes happened:
  - #1260 (beta.4 start crash in `QSGBatchRenderer`).
  - #781, #1026, #1051, #883, #967, #1164, #1175, #1265 and #524 (a dangling video presenter).
  - The #1290 and #1297 GUI-thread fsyncs.
  - #548 (a startup freeze).
- **Tests:** 98 UI test targets link the whole composition; 38 link only `hikari_ui` (section 6).
- **Coupling:** stays C++. #1311 itself says "The Qt Quick UI stays".

---

## 3. What the incident history says

| Incident | Layer | Kind | Would Rust have prevented it? |
| --- | --- | --- | --- |
| #1294 karaoke `documentMode` copies (25–42 s) | Qt-free application, called from QML bindings | Hang | No. It is an algorithm and caching problem; open fix #1301. |
| #1290 layout save fsync; #1297 catalog autosave | `src/ui` and `src/app` (Qt) | Hang | No. It needs writes off the GUI thread, which a shared writer service gives in any language. |
| #1304 duplicate `strings()` after two squash merges | `src/plugins` | Build break | No. A Rust compiler also rejects the duplicate. The fix is merge-queue CI. |
| #1260 beta.4 start crash | Qt Quick render thread | Crash | No |
| #781, #1026, #1051, #883, #967, #1164, #1175, #1265 | Qt Quick, QML teardown | Crash | No |
| #524 dangling video presenter | `src/ui` | Crash | Not unless the controller moved, which it won't |
| #1266 manifest `default` null deref | `src/plugins` | Crash | **Yes.** `Option` forces the missing case. |
| #1122 pointer into a freed temporary | Application test | Memory corruption (MSVC) | **Yes.** The borrow checker rejects it. |
| `f5faedb74` read past the macro snapshot's end | `application/macro_transaction.cpp` | Out-of-bounds read | **Yes.** It would be a bounds-checked panic, not undefined behaviour. |
| `aa91ef4df` (#382) dangling text view | `application/visual_perspective.cpp` | Use after free | **Yes** |
| #583 Windows save replace lost a write | `backends/win_file_port.cpp` | Data loss | No. It needed a retry policy. |
| #1062 empty session replaced a real one | `src/app` | Data loss | No. It was a policy bug. |
| `26eeb1204` unbounded curve measuring | `application/visual_*` | Hang (hostile input) | No, but fuzzing would have found it |
| LuaJIT XLOAD fusion lost regex matches | LuaJIT itself | Use after free inside a JIT trace | No |

What Rust buys:
- Memory safety in Qt-free code that parses untrusted bytes or keeps pointers into containers.
- A natural place to add fuzzing.
- Exhaustive `match` over the many outcome enums (`WriteOutcome`, `PermitRefusal`, `PackageProblem::Kind` and others).

What Rust does not buy: protection from Qt Quick crashes, GUI-thread blocking, algorithmic hangs or merge breaks. Those need their own fixes: a write service, performance tests on large documents (#1294's 20,000-line test), and merge-queue CI.

A Rust panic that reaches an FFI boundary must be caught and turned into an error, or the process aborts. That is no worse than today's undefined behaviour, but the boundary has to be designed for it.

---

## 4. Ranked candidates to move first

The order weighs risk (corruption, crash, hang, security) × how Qt-free the code is × how well tests cover it × how narrow its boundary is. "Earliest start" comes from section 7.

| # | Path | Size | Why | Boundary | Tests that move with it | Earliest start |
| --- | --- | ---: | --- | --- | --- | --- |
| 1 | **Pilot: `HKRI` helper framing + minisign verify** (`backends/helper_protocol.*`, `helper_endpoint.*`, `src/minisign`) | about 780 | Parses frames from untrusted plugin helpers and verifies every signature. Qt-free, no shared types: bytes in, frames or verdicts out. Proves the toolchain on all three CI platforms, the AlmaLinux 9 floor and MSVC. A Rust framing also lets Rust tests drive the existing C++ helpers (section 6). | A C ABI over byte buffers. The wire format and protocol version 1 stay. | `helper_host` 17, `minisign` 14, new fuzz targets | Now. Nothing in wave 9 touches these files. |
| 1b | **JSON parser** (`src/json`) | 617 | Parses all untrusted JSON. Thin tests (7 cases). | Rust parses and calls a C++ builder for `hikari::json::Json`. The type is used in about 100 files, so it stays C++ until `api`/`plugins` move. | `json_tests`, plus fuzzing | Now |
| 2 | **Plugin package, manifest, installer, marketplace, archive** (`src/plugins`, the zip code in `app/plugin_manager.cpp:50-91` and `app/ai_plugins.cpp:67`, #1275's `archive.cpp`) | about 3.5k (+ about 0.6k in flight) | The security boundary for untrusted packages and downloaded programs. Crash and build history (#1266, #1304). Qt-free except the zip reader, which moves in too. Good tests. | Value API: `openPackage(files)` → `Package` or `PackageProblem` (`package.h:44-50`), installer operations, manifest JSON in. | 133 in `tests/plugins`, plus archive tests from #1275, plus fuzzing of the zip, tar.gz and manifest readers | After the API 1 manifest freezes: #1222–#1231, #1239, and PRs #1272, #1275, #1277, #1280, #1285, #1309 |
| 3 | **Subtitle codec + time types** (ASS/SSA load and save, extradata, folds, attachments, SRT, MicroDVD, MPL2, TMPlayer, plain text, `subtitle_load`, `core/time*`) | about 5.5k | Corrupts every file if wrong. Parses untrusted files. Qt-free. About 145 byte-exact cases against legacy observations. No fuzzing today. | `loadSubtitle(bytes, ext)` → records; `encodeSubtitle(document, options)` → bytes. 12 call files. `core::Document` stays C++ for now, built from a flat record list. Encoding must work from a borrowed view, without an extra copy per edit (`application.cpp:2039`). | Core codec and time tests (section 2.1), `open_save_reopen` 3, `legacy_text_file` 11 | After #1214 (legacy encodings, `document.h:27`) and #1272/#1229 (the `SubtitleFormat` registry) |
| 4 | **Durable writes, recovery, sessions** (`posix_file_port`, `win_file_port`, `owned_file`, `recovery_store`, `session_file`, `legacy_autosaves`, plus one writer for the 56 `QSaveFile` sites, including `workspace_layout`, `list_files`, `session_json` and `project_file`) | about 1.3k Qt-free + about 1k Qt call sites | Data loss and hang history (#583, #1062, #1290, #1297, #397). Today one write policy (atomic replace, fsync, Windows retry, off the GUI thread) is copied across 35 files. | The existing `FilePort` (`write_coordinator.h:61-68`), plus one C ABI writer: `write(path, bytes, durability)` returns a ticket, and the completion is delivered on the caller's thread. `RecoveryStore` keeps its value API. | `write_coordinator` 10, `document_files` 25, `recovery_store` 7, `session_file` 9, `legacy_autosaves` 4, `posix`/`win_file_port` 15; `file_write_queue`, `recovery` and `open_reload` UI suites stay QtTest | After #1308/#1297, #1272, #1214 (backups on save, autosave interval) and #1238 (settings file watching) |
| 5 | **Media helper** (`src/helpers/media`) | 1.2k | Its own process already, so a Rust replacement is drop-in behind `media_protocol` v1. Decoding untrusted video and parallel `FrameBatch` threads benefit from Rust. | The helper executable and its wire protocol | `indexed_source_tests` 55, as black-box process tests | Now. No open PR touches it. |
| 6 | **Other format importers and exporters** (srv3, TTML/IMSC, KRC, lyrics, Matroska text, export) | about 11k | Untrusted XML and binary input. Qt-free. About 100 cases. | Bytes ↔ records, the same as #3 | Core format tests | After #3, and after #1229 makes export formats a registry |
| 7 | **Edit session, undo, macro transaction, Document model** | about 1.5k + `document.h` | Central correctness. One out-of-bounds read in history. 500 full copies of the history. | Moving `core::Document` forces all of `src/application` to follow (117 files). Only do this as part of a decision to move the application layer. | `edit_session` 35, `changed_lines` 15, `macro_transaction` 23, plus the rest of the application tests | After `w9-pm-1216b`/#1216, #1213 and #1292 |
| 8 | **The rest of the Qt-free application logic and the API** (typesetting 31.8k, docedit 12.2k, media controllers 10.3k, karaoke 7.8k, nodes 5.5k, timing 3.2k, api 8.6k) | about 80k | Qt-free, and about 1,900 cases port easily. The gain is mostly hygiene and one test runner; the incident risk here is low. | Follows #7, because it all speaks `core::Document`/`EditSession`. The API's JSON-in, JSON-out shape is a clean outer boundary. | All of `tests/application` and `tests/api` | After #7. The API waits for #1273 and the plugin cards. |

Why the plugin layer ranks above the codec: it has the stronger evidence (an actual crash, a build break, untrusted input from strangers, and new C++ archive code arriving now). It also has the stronger reason to wait, so the codec or the media helper may be the first real port in calendar time.

---

## 5. Paths that should stay C++, or move last

| Path | Why |
| --- | --- |
| `src/ui` (C++ and QML) and `src/app` controllers and composition | QObject, QML and scene-graph code; #1311 keeps the Qt Quick UI. Most crashes are in Qt itself. Wrapping QObjects from Rust adds a second object model without fixing those crashes. |
| Qt general player, transport, presenter, DirectShow, CSRI | Built on Qt Multimedia, the Qt render thread and Windows COM. Little logic is ours. |
| PortAudio output and audio box player | Real-time callback, device recovery, SoundTouch (C++). Stable (8 commits since 10-18). |
| libass renderer and font service | Thin adapters over C libraries we already pin. Rendering parity is image-tested. |
| AI bridge (`backends/ai_*`, `app/ai_*`) | Qt Network, QProcess and QtKeychain; ADR 0026:210 keeps the settings model in C++; heavy wave 9 churn (#1280, #1283). |
| Lua helper (`src/helpers/lua`) and plugin helper | Already isolated per process. Unchanged-script parity rests on the patched LuaJIT, Boost.Regex, Boost.Locale, ICU and C-level unwinding (`helpers/lua/CMakeLists.txt:21,29`, `docs/build.md:269`). High risk, low safety gain. Move last, if ever. |
| Sandbox (`sandbox_*`, `confine`) | Rust suits it, but it is OS-specific, it is being extended right now (#1267 merged; #1275, #1277 and #1280 open), and it can only be tested on real kernels. Mid-to-late, after the program-plugin cards. |
| `src/ai-sidecar` | TypeScript (ADR 0026). Not in scope. |
| Vendored C (`AutomationLPeg.c`, luabins, Thirdparty) | Not ours. |

---

## 6. The test picture

| Group | Where | Registered as | Count | Test code |
| --- | --- | --- | ---: | ---: |
| A. Pure logic | `tests/core`, `application`, `api`, `plugins`, `minisign`, `regex`, `themes`, `i18n`, `perf` | `hikari_add_gtest` (`cmake/HikariTesting.cmake:8`) | About 150 targets, about 2,850 cases | about 67k lines |
| B. Native backends | `tests/backends` | 66 gtest + 5 QtTest targets | About 911 cases: AI about 304, Lua and helpers about 230, media and render about 256, files and text about 121 | 32.4k lines |
| C. UI-driven | `tests/ui` | 111 QtTest targets (`:101`), 22 Spix (`:179`), 3 gtest | About 2,100 QtTest functions (`shell_tests.cpp` alone: 39,915 lines, about 430 functions in 21 parts) and 21 Spix workflows | 109.7k lines |
| Tooling | `tests/modules`, `tests/tools`, runners, a11y, image, packaging | CMake scripts, Python, image runners | About 20 | — |

In total: 226 gtest targets, 120 QtTest, 24 Spix and 2 Quick Test (runner controls only).

**What "move the tests entirely to Rust" means for each group:**

- **A (pure logic):** each suite moves when its code moves. Calling C++ from Rust tests in the meantime adds nothing. The fixtures are data and are reused unchanged: legacy observations JSON, goldens, `approved-departures` and `reference-v1.json`. The Qt uses are QFile and QJson for reading fixtures. This is the easy part.
- **B (helper-driven):** this is the early win.
  - Five native suites speak only the helper protocol: `lua_helper`, `karaoke_templater`, `lua_node_helper`, `indexed_source` and `motion_parity`. `plugin_process` is a sixth, but it drives its helper through the Qt `PluginProcess` host.
  - Once candidate #1 gives Rust the `HKRI` framing, the five can become `cargo test` black-box tests that spawn today's C++ helpers. They then keep working, unchanged, when a helper is rewritten.
  - The in-process native suites need either FFI or to stay: `libass_renderer`, `audio_box_player`, `portaudio`, `sandbox` and the AI host with Qt.
- **C (UI-driven):** the cost is very large. These tests read about 5,700 QML properties, make about 2,600 `invokeMethod` calls, use about 6,900 `QTRY_*` waits, about 1,100 `QTest` key and mouse events, 384 `QAccessible` checks and 210 `grabWindow` image checks. They also rely on `QSignalSpy`, `findChild` and a fixed xvfb list (`HikariTesting.cmake:20-58`).
  - A Rust port needs a driver into the running Qt app: either a test-only control channel inside the app, or Rust that hosts the Qt event loop.
  - `docs/testing.md` says the Spix RPC endpoint must not ship.
  - This is the riskiest item in #1311, and it should not block the logic moves.
  - **One option** gets "one runner" without the rewrite: run every CTest suite as a `cargo test` case first, then port suites one by one. That is an owner decision.
- **What is missing everywhere:** fuzz targets and sanitizer builds (`docs/testing.md:38` asks for ASan and UBSan; no workflow has them). A Rust port should add `cargo fuzz`-style targets for each parser it moves.

---

## 7. Collisions with open wave 9 work

Sources: `wave9-open-cards.txt`, open PRs and `w9-*` branches on 2026-11-18.

| Candidate path | Changed now by | Start after |
| --- | --- | --- |
| Helper framing (`helper_protocol`, `helper_endpoint`), `src/minisign`, `src/json` | Nothing. (`plugin_protocol.h`, not the framing, changes in #1272, #1275, #1277 and #1285.) | Free now |
| `src/plugins` (manifest, package, installer, marketplace, registry, new `archive.cpp` and `conditions.cpp`), `src/helpers/plugin`, `plugin_protocol` | PRs #1272 (#1229 formats), #1275 and #1277 (#1226 programs; adds `archive.cpp`), #1280 (#1228 MCP), #1285 (#1224 menus; adds `conditions.cpp`), #1309 (#1223 dictionaries). Cards #1222, #1223, #1227, #1230, #1231 (#1284), #1239, #1218 (blocked on #1229). | All ADR 0034 cards merged and the manifest frozen for API 1 |
| `src/api` | #1272, #1275, #1277, #1284, #1285; #1273 (regenerating `reference-v1.json`); #1236 and #1238 (`settings.open`), #1230 | #1273 merged, after the plugin cards |
| Subtitle codec and Document records | #1214 (legacy encodings change `TextEncoding` at `document.h:27`; the plain text import dialog changes `line_formats.cpp:203-237`; attachments writing), #1272 and #1229 (`SubtitleFormat`/`ExportFormat` become registries; `document_files`), #1215 (colour conversion in Styles and `\c` tags), #1213 (tag hiding, split at the cursor, join as karaoke) | #1214 and #1272 |
| Durable writes, recovery, sessions, settings files | #1308 (#1297 `list_files`), #1272 (`document_files`, `write_coordinator`, `recent_files`), #1214 (backup copies on save; the autosave interval at `application.cpp:4083`), #1238 (a new **C++** settings catalogue, settings file watching), #1161 and #1310 (layouts) | #1308, #1272, #1214 and #1238 |
| Edit session and macro transaction | Branch `w9-pm-1216b` (`macro_transaction.cpp`, `lua_protocol.cpp`, `lua_helper.cpp`, `automation.h`), #1216, #1292 (Before export recipes), #1213 (moving lines, split and join) | #1216 and #1213 |
| Karaoke templates | #1301 (#1294 fix: `karaoke_templates.*`, `template_editor_controller.*`), #1213 | #1301 |
| Lua helper | `w9-pm-1216b`, #1216 | #1216 |
| Media helper (`src/helpers/media`) | Nothing. #1295 (#1207), #1206 and #1208 change `video_session`, `video_fullscreen` and the UI, not the helper. | Free now |
| Typesetting and motion | Branch `w9-pm-1216` (`motion_tags.cpp`), #1208 (typesetting mode), #1215 (resample) | #1208 and #1216 |
| Timing | #1212 is still open, but its PRs are merged (#1270, #1282, #1293) | Free once #1212 closes |
| Spell checker, AI inline, settings import | #1309, #1283, #1261 | Those merged |
| UI-driven tests | #1205, #1206, #1207, #1208, #1161, #1287, #1236, #1238, #1253, #1233 and #1310 all change QML and the shell tests | End of wave 9 |

So wave 10 can begin with candidate #1 (framing, minisign, JSON) and candidate #5 (media helper) without waiting. Everything else waits for specific wave 9 cards.

---

## 8. Hard constraints found in the repo

**Versions and wire formats**
- `kApiVersion = 1` (`src/api/include/hikari/api/api.h:17`). It stays 1 until the first public release (`docs/api.md:5`). The frozen reference is `tests/api/reference-v1.json` (`docs/api.md:600-602`).
- The protocols are at 1: media `kProtocolVersion` (`media_protocol.h:114`), Lua (`lua_protocol.h:38`), plugin (`plugin_protocol.h:34`), sidecar (`ai_sidecar_host.h:27`; `src/ai-sidecar/src/protocol.ts:6,8`), and ACP (`acp.ts:11`).
- Every wave 9 card repeats this rule, and so does memory "versions stay at 1".
- Any Rust helper or codec must be byte-compatible with the `HKRI` framing (`helper_protocol.h:3-5`) and the payload codecs.

**Behaviour parity**
- Byte-exact ASS round trips: "An unchanged Document encodes to exactly its input" (`ass_save.h`).
- The legacy observations and the approved-departure ledger (`docs/compatibility-decisions.md`; ADR 0005).
- FMA off: srv3 must match YTSubConverter (`src/core/CMakeLists.txt:5-8`), and the HSL code must match the LuaJIT interpreter (`src/helpers/lua/CMakeLists.txt:19-22`). Rust doesn't fuse on its own; ban `mul_add` in those paths.
- Regex engines: PCRE2-16 for legacy matching on UTF-16 (`src/core/CMakeLists.txt:9-11`), PCRE2-8 in `hikari_regex`, and Boost.Regex in the Lua helper. `std::regex` is banned by a module check. A Rust port keeps these engines through their C APIs, or each difference needs a named approval.
- LuaJIT: the patched port (`docs/build.md:269`), and Lua errors that unwind through native frames (`src/helpers/lua/CMakeLists.txt:28-30`).

**Build and platforms**
- The Linux floor is AlmaLinux 9 with gcc-toolset-14 and glibc 2.34 (`.github/workflows/package-linux.yml:3,60-67`). The Windows build uses MSVC, and packages are NSIS, AppImage, deb and rpm (`docs/distribution.md:57`).
- Dependency direction is enforced per module (`cmake/HikariModules.cmake`, the `modules.direction-*` tests). Rust crates need the same check.

**Performance**
- The renderer copy is encoded on every edit (`app/application.cpp:2039`), and autosave encodes on the GUI thread. The codec boundary must not add a Document copy.
- ADR 0011 sets the performance reference contract.

**AGENTS.md comment rules apply to Rust too**
- Allowed: a licence header, external-dependency constraints, public API doc comments, and issue links. Surprises get `// MUST KILL: …`.
- Tool directives such as `#[allow(...)]` stay, but one that hides a safety problem needs `MUST KILL`.
- **Conflict:** Rust's convention, and Clippy's `undocumented_unsafe_blocks`, asks for a `// SAFETY:` comment on every `unsafe` block. Many of those would justify FFI invariants, which the rules allow as "forced by an external dependency", but not all. **This needs an owner ruling.**

**Testing policy**
- Test hooks and servers are not shipped (`docs/testing.md`: "Do not ship its RPC endpoint").
- The xvfb suite list is checked against registered tests (`HikariTesting.cmake:60-69`).

**ADRs and docs that would need superseding or amending**

| Document | What it fixes today | What changes |
| --- | --- | --- |
| ADR 0008 and `docs/build.md` | vcpkg and Qt through a CMake workflow | Add cargo (and how vcpkg-built C libraries reach it) |
| ADR 0013, `docs/document-model.md:48`, `docs/architecture.md:9`, `src/core/CMakeLists.txt:1` | "Standard C++ value records, std::u8string" for core | Core records in Rust (codec first, then the model) |
| ADR 0015 and `docs/testing.md` | CTest + GoogleTest, QtTest, Qt Quick Test and Spix | `cargo test` as the runner; how UI tests are driven |
| ADR 0027 | libsodium from vcpkg, "No new dependency is added" (line 35) | Only if minisign verification stops using libsodium. Keeping libsodium through FFI avoids this. |
| ADR 0026 | The C++ host keeps the keys and config (line 210) | Only if the AI bridge moves (not recommended) |
| ADR 0006, ADR 0022, ADR 0016 | Process isolation, LuaJIT and the FFMS2 helper | Unchanged by a Rust helper. Only the implementation language changes. |
| ADR 0001 | Hikari-owned Qt application layer | Unchanged |

---

## 9. Questions for the grilling

These come straight out of the findings.

1. Should Document ownership stay in C++ with a Rust codec (candidate #3), or should Rust own the Document? The second choice commits wave 10 to moving all 91k lines of `src/application`.
2. Does "tests entirely to Rust" include rewriting the 110k lines of UI tests in wave 10? Or may `cargo test` first run the existing QtTest and Spix binaries, and port them suite by suite?
3. Should the native C libraries stay vcpkg-built and be reached through FFI (libsodium, PCRE2, FFMS2, LuaJIT)? That keeps ADR 0027 and parity intact.
4. How should `// SAFETY:` comments fit AGENTS.md's comment rules?
5. Should fuzz targets and a sanitizer job become part of the merge bar for every moved parser?
6. Do the Lua helper and the plugin helper stay C++ for 0.1.0?
7. Should a Rust panic at the FFI boundary be caught and reported (as a crash report or an error), or abort?

---

## Appendix: numbers and method

- **Line counts** come from `find src -name '*.cpp' -o -name '*.h'`. Areas were grouped by file prefix: `/tmp/w10audit/areas.py`.
- **Recent churn** (commits since 2026-10-18 touching each area): `src/ui` 486, app composition 661, `app.other` 181, `app.files` 141, `typeset` 89, `karaoke` 88, `core.text` 73, `backends.ai` 72, `core.formats` 59, `docedit` 54, `api` 46, `helpers.lua` 39, `plugins` 25, `core.ass` 22, `core.time` 4, `helpers.media` 6, `json`/`minisign`/`regex`/`themes` 5. Fix-like subjects are rare under the repo's commit style, so the evidence above comes from issues instead.
- **Qt coupling** was checked with `grep -l '#include <Q[A-Za-z]'` and `Q_OBJECT|Q_GADGET`. It is zero for every Qt-free module listed in section 1.
- **Test counts** grep `TEST(`, `TEST_F(` and `TEST_P(` per file (TEST_P counted once). QtTest functions are counted from `private slots:` bodies, which is approximate (±10%).
- **Issues read:** #1311, #1294, #1290, #1297, #1304, #1260, #1266, #1122, #583, #1062, plus title searches for crash, hang, freeze, data loss, corrupt, Main CI, sandbox, save, undo and recovery.
- **PRs and branches read:** open PRs #1272, #1275, #1277, #1280, #1283, #1284, #1285, #1292, #1295, #1301, #1308, #1309, #1310; branches `w9-pm-1216`, `w9-pm-1216b`.
