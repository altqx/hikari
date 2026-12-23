---
status: accepted
supersedes: 0001, 0002, 0004, 0008, 0010, 0017
amends: 0003, 0013, 0015, 0022, 0029, 0034, 0038, 0039
---

# The application is Rust on GPUI

On 2026-12-10 altqx decided to rewrite HikariSub's UI in Rust on GPUI, remove our C++, QML, C++ tests, CMake build and Qt, and ship a Rust application whose crates live under `src/` ([#1886](https://github.com/altqx/hikari/issues/1886), Q1108–Q1150). This follows the [GPUI research note](../research/gpui-rewrite.md) and supersedes the Qt/C++ hybrid plan recorded in [ADR 0038](0038-new-and-reworked-code-is-rust.md) once the Qt app is removed ([#1873](https://github.com/altqx/hikari/issues/1873)).

## Scope and cutover

- **Replace the Qt app now** (Q1110). There is no parallel Qt application on `main`. `release/0.1.0-beta.6` stays on maintenance for crash and data-loss fixes only (Q1121).
- **Full parity is the release gate** (Q1111, Q1119). `docs/rewrite/parity.md`, generated from the C++ test suites before deletion ([#1869](https://github.com/altqx/hikari/issues/1869)), is the checklist. Drops happen only from an owner-approved list, which starts empty. Open user-visible cards from the Qt app carry over as requirements of the new app (Q1128). The gate was met in `v0.1.0-beta.7` (7,049 / 7,049); the checklist, its tooling and the `// parity:` test tags were removed in [#2339](https://github.com/altqx/hikari/issues/2339).
- **One cutover commit** (Q1117, Q1118). After the parity checklist, the `.ts` → `.ftl` conversion ([#1870](https://github.com/altqx/hikari/issues/1870)) and the Rust harvest ([#1871](https://github.com/altqx/hikari/issues/1871)) land on `main`, the last Qt commit is tagged `qt-final`. One PR ([#1873](https://github.com/altqx/hikari/issues/1873)) then deletes our C++, QML, C++ tests, CMake files, Qt-only dependencies and CMake CI jobs, and moves `rust/` to `src/` with the Cargo workspace at the repository root. `main` has no editor until the rebuild brings it back.
- **Tests and data** (Q1112). Behavioural tests move to Rust (`cargo nextest`, GPUI `#[gpui::test]`, `VisualTestContext` and headless renderers). Goldens, fixtures and benchmarks stay as data.
- **User data migration** (Q1113). All existing user data (settings, layouts, profiles, keys, history) is imported one way on first start.

## UI framework, styling and platform integration

- **GPUI and widgets** (Q1139, Q1140). `gpui = "=0.3.0"` and `gpui_platform = "=0.3.0"` come from crates.io. `gpui-component` comes from our fork `altqx/gpui-kit`, a tagged `hikari` release of `longbridge/gpui-kit` (formerly `longbridge/gpui-component`) at the approved commit plus our patches.
- **Theme layer** (Q1114). We build our own theme layer over GPUI implementing HikariSub's Quiet visual language ([ADR 0033](0033-quiet-visual-language.md)) and colour/icon theme schemas.
- **Subtitle grid** (Q1148). The Grid is drawn directly on GPUI rather than through a stock table widget, keeping the custom-painted direction of [ADR 0003](0003-painted-subtitle-grid.md).
- **Docking** (Q1141). Built on `gpui-component`'s dock plus floating and torn-out panels that we own, keeping per-tab layouts ([ADR 0020](0020-per-document-tab-layouts.md)), multiple windows ([ADR 0025](0025-multiple-windows.md)) and side bars ([ADR 0032](0032-side-bars.md)).
- **Video presentation** (Q1138). Phase 0 compares (a) CPU YUV conversion with the `yuv` crate and one `RenderImage` per frame (dropping the previous image) against (b) a GPU YUV primitive. We fork `altqx/gpui` only if (a) misses the frame-time or CPU budget, and offer the primitive upstream.
- **Text and IME** (Q1142). Verify Japanese, Korean and complex scripts on Microsoft IME, Mozc and fcitx5. Add Windows TSF support in `altqx/gpui` only if IMM32 fails Microsoft IME; no direct IBus or Fcitx D-Bus client.
- **OS integration** (Q1144). Single instance runs on `interprocess`; file associations and URL schemes come from the installer / `.desktop` file and `argv`; the menu bar is drawn in the window; there is no system tray.
- **Localisation** (Q1115). Interface translations use Fluent (`.ftl`). Existing `.ts` catalogs are converted once with an automated check; plugins keep JSON string tables.

## Build, C libraries, replacements and CI

- **Cargo-only build** (Q1125). CMake, Corrosion and the Qt provisioning workflow are removed. The kept third-party C libraries come from the SDK's vcpkg ports through `-sys` / thin C-layer crates and `pkg-config`. Our own C++ stays only as thin shims where no Rust binding exists (Q1109). Packaging is rebuilt for the Rust binaries.
- **Dependency decisions** (Q1126, Q1149):
  - **Kept C libraries:** our `altqx/libass` fork, FFmpeg + FFMS2, LuaJIT, MeCab + UniDic, fontconfig, PCRE2.
  - **Hunspell:** try pure-Rust `spellbook` first ([#1885](https://github.com/altqx/hikari/issues/1885)); keep Hunspell behind a thin C layer only if `spellbook` fails parity or performance.
  - **Replaced with Rust crates:** PortAudio → `cpal`, Boost / Abseil / ICU → `std` + `icu4x`, `uchardet` → `chardetng`, `toml++` → `toml`, `libsodium` → `minisign-verify`, `curl` → `ureq` (not `reqwest`, keeping Tokio out of GPUI's executor), `zlib` → `flate2`, `QtKeychain` → `keyring` / GPUI credentials.
  - **Dropped:** Qt, KDDockWidgets, Spix, GoogleTest.
- **Crash reports** (Q1149). Out-of-process crash handling with `crash-handler` and `minidumper`, uploading to our error tracker with Rust symbolication.
- **CI platforms** (Q1129). Linux and Windows only; no macOS CI for now. Linux floor builds stay on AlmaLinux 9.
- **Dependency policy** (Q1143). `cargo-deny` keeps GPL-3.0-compatible licences and `multiple-versions = "deny"` with a reviewed exception list for GPUI's transitive duplicates only (amended in [ADR 0038](0038-new-and-reworked-code-is-rust.md)).

## Helpers, AI sidecar and plugins

- **Separate Rust helpers** (Q1122, Q1131). The media helper (already Rust under [ADR 0039](0039-the-media-helper-is-rust-behind-a-c-layer-over-ffms2.md)), the Lua Automation helper (`mlua` + LuaJIT, with a Windows x64 unwind check in [#1884](https://github.com/altqx/hikari/issues/1884)) and the plugin host stay separate processes.
  - **Who reads a media file** (amended 2026-12-22, [#2340](https://github.com/altqx/hikari/issues/2340)). The media helper reads and indexes every file first, in a process of its own, and decodes the audio. The app decodes the frames of a video whose index is finished, because sending 4K frames between processes is too slow. A file that ends the helper is not opened in the app.
- **AI sidecar** (Q1123). `src/ai-sidecar` stays TypeScript on Bun ([ADR 0026](0026-hikari-ai-runs-in-a-typescript-sidecar-on-bun.md)), still run inside the OS sandbox ([ADR 0029](0029-the-ai-sidecar-runs-in-an-os-sandbox.md)) with keys and network relay now owned by the Rust app instead of Qt.
- **WASM plugins** (Q1130–Q1137). Plugins move from LuaJIT to Rust compiled to `wasm32-wasip2` running on `wasmtime` 48 LTS, in one sandboxed host process per plugin (a shared host only if measured). The interface is WIT `hikari:plugin@1.0.0`: typed host services plus JSON `api.call` over the frozen `api.json` (API stays v1), and a flat widget tree capped at 2,000 widgets, 24 levels and 10,000 canvas operations.
  - Automation scripts and plugin nodes stay Lua (Q1133).
  - Program-as-plugin is dropped; bundled programs stay (Q1134).
  - Full trust grants web view panels and wider permissions while remaining WASM (Q1135).
  - The AI agent writes data-only plugins (Q1136); TypeScript plugins are deferred ([#1868](https://github.com/altqx/hikari/issues/1868)).
  - `hikari_plugin_api`, `hikarisub plugin build`, the plugin template and `--test-plugin` stay. Official plugins port in order: `ass-tags` → `glossary` → `ebu-stl` → `git-line-marks` → `keyframe-generator` → `macro-chains` (Q1137).
- **Web view panels** (Q1145–Q1147). Built on `wry` (WebView2 on Windows, WebKitGTK on Linux). Native Wayland shows a "needs X11" notice with a one-click restart on XWayland; web view panels are disabled on AlmaLinux 9. Enforces the `hikari-plugin` scheme, CSP, navigation blocks, grant-checked JSON-RPC and snapshot rendering under GPUI overlays. Pages get no network, downloads or devices; where the web view can’t apply these limits, the panel shows its error instead.

## Phase 0 spike order

Time-boxed spikes gate Phase 1 (Q1150, [#1874](https://github.com/altqx/hikari/issues/1874)–[#1885](https://github.com/altqx/hikari/issues/1885)):

1. Video frames in GPUI (CPU `yuv` vs GPU YUV primitive).
2. Subtitles (libass) over video.
3. Subtitle Grid at 100,000 lines.
4. IME and complex scripts (Microsoft IME, Mozc, fcitx5; Arabic, Thai, Tamil, Japanese, Korean).
5. Docking with one floating panel.
6. Audio waveform and playback with `cpal`.
7. Build rules, licences, offline floor builds and binary size.
8. Screen readers (AT-SPI / Orca and UIA / Narrator).

The web view spike ([#1882](https://github.com/altqx/hikari/issues/1882)) and the WASM plugin host spike ([#1883](https://github.com/altqx/hikari/issues/1883)), along with the `mlua` unwind check ([#1884](https://github.com/altqx/hikari/issues/1884)) and `spellbook` check ([#1885](https://github.com/altqx/hikari/issues/1885)), run alongside.

## What this supersedes and amends

- **Superseded:** [ADR 0001](0001-hikari-owned-qt-layer.md) (Qt application layer), [ADR 0002](0002-ts-localisation.md) (TS/QM localisation), [ADR 0004](0004-qt-baseline-and-platform-support.md) (Qt baseline and Qt's Windows 10 schedule), [ADR 0008](0008-stateless-cmake-workflow.md) (CMake + Qt + Corrosion build), [ADR 0010](0010-portaudio-editor-output.md) (PortAudio + QSG audio views) and [ADR 0017](0017-owned-native-docking.md) (KDDockWidgets QtQuick docking).
- **Amended:** [ADR 0003](0003-painted-subtitle-grid.md) (painted Grid moves from Qt to GPUI), [ADR 0013](0013-source-preserving-document-model.md) (no external Qt adapters), [ADR 0015](0015-behavioral-and-native-test-evidence.md) (Cargo + GPUI tests replace CTest/QtTest/Spix; `docs/rewrite/parity.md` is the release gate), [ADR 0022](0022-hikarisub-plugins.md) and [ADR 0034](0034-plugins-grow-into-an-extension-system.md) (WASM plugins on wasmtime, program-as-plugin dropped, `wry` web view panels), [ADR 0029](0029-the-ai-sidecar-runs-in-an-os-sandbox.md) (keys and network relay stay in the Rust app instead of Qt), [ADR 0038](0038-new-and-reworked-code-is-rust.md) (hybrid C++/Qt/cxx-qt rules retired; git dependency and `cargo-deny` duplicate exceptions updated) and [ADR 0039](0039-the-media-helper-is-rust-behind-a-c-layer-over-ffms2.md) (host side and build move to pure Rust/Cargo).

## What it costs

- **A long beta.7** with no editor on `main` between the cutover PR (#1873) and the Phase 1 rebuild.
- **Pre-1.0 UI churn.** Standalone GPUI (`0.3.0`) has no MSRV promise and breaks APIs between releases; `gpui-component` moves weekly until a stable release ships on official GPUI.
- **Platform gaps we own.** Floating/torn-out dock panels, single instance, URL/file associations, window-drawn menus, and a possible `altqx/gpui` fork for video frames or Windows TSF IME.
