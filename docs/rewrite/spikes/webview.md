# Spike: web view panels for full-trust plugins (`#1882`)

Phase 0 check of embedding `wry 0.58` inside a docked GPUI `0.3.0` panel for full-trust plugins (owner decisions Q1145–Q1147). Spike code lives on branch `spike/webview` (`d30a12843`) in `spikes/webview/` and is not merged; this report records what was built, measured and verified on both Linux X11 and Windows.

Tested 2026-12-10. Sections 1 to 6 report facts and measurements from the spike. Section 7 states the platform verdicts and what Phase 1 should build.

## 1. Machine, pins and licences

- **Linux host:** Linux `7.3.6-16-omarchy` x86_64, AMD Ryzen 5 5600 (6 cores), 31 GiB RAM, `webkit2gtk-4.1` `2.54.4`, `gtk+-3.0` `3.24.52`, Rust `1.100.1`.
- **Linux display & GPU adapter:** run under `/home/altq/Work/hikari-wt/bin/vx11` (private Xvfb + private D-Bus + browser-launch recorder). `window.gpu_specs()` reported **`NVIDIA GeForce GTX 1070 Ti`**, **`is_software=false`**, driver `NVIDIA 580.196.11` (hardware GPU, not software).
- **Windows guest (Winix VM, offline):** Windows 11 x64 (`6` vCPUs, `12 GiB` RAM, `1280×800` at 100% DPI), Microsoft Edge WebView2 Runtime **`158.0.4370.61`** pre-installed, Rust `1.100.1-x86_64-pc-windows-msvc`. `window.gpu_specs()` reported **`Microsoft Basic Render Driver`** (`driver=Unknown Vendor (ID: 0x1414)`, `info=10.0.26100.9818`; note GPUI reports `is_software=false` for WARP). All Windows timings below are **software/WARP**.
- **Linux build footprint (`out/cargo/n8`, debug + tests + clippy):** `9.1 GiB` on disk, peak build memory `4.4 GiB` (`CARGO_BUILD_JOBS=2`), spike binary runtime peak `169–506 MiB` (WebKitGTK child processes included in cgroup).

### Direct crates and licences (all GPL-3.0 compatible)

| Crate | Version | Scope | Licence | Notes |
|---|---|---|---|---|
| `gpui` | `=0.3.0` | all | Apache-2.0 | Pinned per Q1139. |
| `gpui_platform` | `=0.3.0` | all | Apache-2.0 | **Must** enable `features = ["x11", "wayland"]`; default is headless-only on Linux. |
| `wry` | `0.58.2` | all | Apache-2.0 OR MIT | `default-features = false, features = ["os-webview", "x11", "linux-body"]`. Custom protocols are built in (no `protocol` feature). |
| `dpi` | `0.1.2` | all | Apache-2.0 | Matches `wry::Rect`. |
| `http` | `1.x` | all | MIT OR Apache-2.0 | Custom protocol request/response types. |
| `image` | `0.25.10` | all | MIT OR Apache-2.0 | `default-features = false, features = ["png"]`; wraps BGRA frames for `gpui::RenderImage` and decodes WebView2 PNG snapshots. |
| `raw-window-handle` | `0.6.2` | all | MIT OR Apache-2.0 OR Zlib | Bridges GPUI window handle to `wry`. |
| `serde` / `serde_json` | `1.x` | all | MIT OR Apache-2.0 | JSON-RPC 2.0 and init payload. |
| `smallvec` | `1.16.6` | all | MIT OR Apache-2.0 | Required by `gpui::RenderImage::new`. |
| `gtk` | `0.19.0` | Linux | MIT | Must match `wry 0.58.2`'s `gtk-sys 0.19.0` (`gtk 0.18` conflicts on `links = "gtk-3"`). Re-exports `cairo`, `gio`, `glib`. |
| `webkit2gtk` | `3.1.0` | Linux | MIT | Matches `wry 0.58.2`; provides `WebViewExt::snapshot`. |
| `x11rb` | `0.13.2` | Linux | MIT OR Apache-2.0 | Used by the spike's X11 pixel flicker probe (`get_image`). |
| `webview2-com` | `0.39.1` | Windows | MIT | Matches `wry 0.58.2`; provides `CapturePreviewCompletedHandler`. |
| `windows` | `0.62.x` | Windows | MIT OR Apache-2.0 | Matches `wry 0.58.2`; `IStream` / `SHCreateMemStream` for `CapturePreview`. |

## 2. Child embedding & integration surprises found

Eight concrete platform details surfaced during build and live testing on Linux and Windows:

1. **GPUI `XcbWindowHandle` vs `wry` `XlibWindowHandle`:** `gpui_platform_linux 0.3.0`'s `X11Window::window_handle()` returns `RawWindowHandle::Xcb`, while `wry 0.58.2`'s `InnerWebView::new_x11` matches only `RawWindowHandle::Xlib` and returns `Err(Error::UnsupportedWindowHandle)` otherwise. Wrapping the 32-bit X11 XID in a 6-line `XlibParentHandle` (`RawWindowHandle::Xlib(XlibWindowHandle::new(xcb.window.get() as c_ulong))`) bridges them cleanly with zero X11 errors.
2. **Disambiguating `HasWindowHandle::window_handle`:** `gpui::Window` has an inherent `window_handle(&self) -> AnyWindowHandle` that shadows `raw_window_handle::HasWindowHandle::window_handle`. Callers must qualify `HasWindowHandle::window_handle(window)`.
3. **`gpui_platform` Linux features:** `gpui_platform = "=0.3.0"` defaults to `["multithreaded"]` only. Without `features = ["x11", "wayland"]`, `gpui_platform::application()` falls back silently to `HeadlessConnection` with no `RawWindowHandle` and `gpu_specs() == None`.
4. **GTK main-loop pumping on GPUI's thread:** `wry`'s X11 backend creates a `gtk::Window` bound to the foreign X11 child window via `gdk_x11_window_foreign_new_for_display`. Calling `gtk::init()` once before `build_as_child` and draining `while gtk::events_pending() { gtk::main_iteration_do(false); }` on an 8 ms GPUI main-thread timer drove WebKitGTK IPC, navigation, custom protocols, rendering and snapshots cleanly without blocking GPUI.
5. **Custom protocol origin difference (Linux vs Windows):** `wry` serves `hikari-plugin://<plugin-id>/<path>` on Linux WebKitGTK and `https://hikari-plugin.<plugin-id>/<path>` on Windows WebView2 (with `with_https_scheme(true)`). Both `plugin_url()` and `allow_navigation()` handle both forms, and `serve_plugin_request()` checks `uri.host()` against both `<plugin-id>` and `hikari-plugin.<plugin-id>`.
6. **WebView2 init-script timing vs WebKitGTK:** on WebKitGTK (`WKUserScriptInjectionTimeAtDocumentStart`), `document.documentElement` already exists when the init script runs. On Windows WebView2 (`AddScriptToExecuteOnDocumentCreated`), the init script runs **before** the HTML parser creates `<html>` (`document.documentElement === null`), while `<script src="/panel.js">` runs before `DOMContentLoaded`. Observing `document` with a `MutationObserver` (`childList: true`) applies `--hikari-*` CSS custom properties and `data-hikari-theme` as soon as `<html>` is inserted, before any page script executes on either engine.
7. **Windows teardown order (`Chrome_WidgetWin_0` `Error = 1412`):** if `WebViewHost` is left to drop after GPUI destroys the parent Win32 `HWND` (or skipped on `std::process::exit`), WebView2 logs `Failed to unregister class Chrome_WidgetWin_0. Error = 1412` (`ERROR_CLASS_HAS_WINDOWS`). Explicitly dropping `WebViewHost` in `window.on_window_should_close` and before `cx.quit()` runs `ICoreWebView2Controller::Close()` and `DestroyWindow` cleanly while the parent `HWND` is still alive, eliminating the error completely.
8. **DWM pixel sampling on Windows:** because GPUI uses a D3D11/DirectComposition swapchain and WebView2 hosts a DirectComposition child `HWND`, `GetPixel(GetDC(hwnd), ...)` returns `CLR_INVALID`. Reading on-screen composited pixels requires `ClientToScreen` + `GetDC(None)` + `BitBlt` into a 32-bit DIB section.

## 3. Docked layout, resize and platform gating

- **Layout (`set_bounds` from `paint`):** `WebViewHost::sync_bounds` runs from a `gpui::canvas` `paint` closure using GPUI's logical `Bounds<Pixels>` converted to `wry::Rect` (`dpi::LogicalPosition` / `dpi::LogicalSize`), deduplicated so static frames perform zero X11 calls.
- **Resize sweep (20 dock-width steps, `320 px` to `482 px`, under `vx11`):** median `20–24 µs`, max `29–32 µs` per step, zero X11 errors or clipping drift.
- **Native Wayland gating:** `detect_support` inspects `HasWindowHandle::window_handle(window)` for `RawWindowHandle::Wayland`. Tested both in unit tests and live via `--simulate-wayland` under `vx11`: GTK/WebKitGTK is never initialized, GPUI renders `"This panel needs X11"` with a `"Restart on XWayland"` button, and `xwayland_relaunch_command` strips `WAYLAND_DISPLAY`/`WAYLAND_SOCKET` and sets `GDK_BACKEND=x11` and `XDG_SESSION_TYPE=x11`.
- **AlmaLinux 9 gating:** `parse_almalinux9` parses `/etc/os-release` (`ID=almalinux` + `VERSION_ID=9*`). Tested in unit tests and live via `--simulate-almalinux9` under `vx11`: web view creation is skipped and GPUI renders the disabled notice.

## 4. Sandboxing, hostile test page, bridge and shortcuts

All 8 unit tests (`cargo test`) and all 11 live end-to-end checks (`--self-test` under `vx11`) passed, with `cargo clippy --all-targets -- -D warnings` clean and `VX11_OPENED_BYTES=0` (zero external browser launches):

| Check | Mechanism | Result |
|---|---|---|
| Pre-load theme & locale | `with_initialization_script` injects frozen `window.hikari` + CSS vars before `<script src="/panel.js">` runs | **PASS** (`locale=en-US`, `theme=dark` present on first JS line) |
| Live theme push | `evaluate_script("window.__hikariTheme(...)")` updates CSS vars & fires `onTheme` | **PASS** (`dark=false`, `accent=#2563eb`) |
| JSON-RPC granted call | `with_ipc_handler` checks `GrantSet` before dispatch; replies via `window.__hikariReply` | **PASS** (`api.version=1`, `document.line_count=42`) |
| JSON-RPC ungranted call | `files.read_secret` not in `GrantSet` | **PASS** (`code=-32001`, `kind=permission_denied`) |
| Shortcut forwarding | `keydown` capture forwards `Ctrl+S`, `Ctrl+Shift+P`, `Escape` always, and `Ctrl+Z` only outside `<input>`/`<textarea>`/`contentEditable` | **PASS** (`["Ctrl+s", "Escape"]` forwarded; `Ctrl+z` inside `<input>` stayed local) |
| Hostile inline `<script>` | CSP `script-src 'self'` (no `'unsafe-inline'`) | **PASS** (`ran=false`) |
| Hostile `fetch("https://example.com/exfil")` | CSP `connect-src 'none'` | **PASS** (`TypeError: Load failed`) |
| Hostile remote `<img>` | CSP `img-src 'self' data: blob:` | **PASS** (`naturalWidth=0`) |
| Hostile `window.open` + `<a target="_blank">` | WebKitGTK default blocks scripted popups (`popup=null`) + `with_new_window_req_handler` returns `NewWindowResponse::Deny` | **PASS** (`popup=null`, `VX11_OPENED_BYTES=0`) |
| Hostile traversal `/%2e%2e/secret.txt` | Percent-decode + `Component::ParentDir` + `canonicalize().starts_with(root)` returns `403` | **PASS** (blocked in unit test `403` and live `fetch`) |
| Hostile external navigation `location.href = "https://example.com/escape"` | `with_navigation_handler` allows only plugin origin | **PASS** (`blocked_navigations=1`, `href` stayed on `hikari-plugin://demo-panel/hostile.html`) |

## 5. Overlay snapshot & menu open/close flicker measurement

On Linux WebKitGTK, `WebViewExt::snapshot(SnapshotRegion::Visible, SnapshotOptions::NONE, ...)` renders into a Cairo `ARgb32` surface (already BGRA on little-endian x86_64 — zero channel swap into `gpui::RenderImage`). Every captured snapshot matched the test page's center `#224466` (`rgb(34, 68, 102)`) exactly (`20/20` non-blank).

To measure flicker objectively rather than by eye, the spike sampled an `8×8` pixel patch at the center of the web view rect directly from the X11 window via `x11rb::get_image` right after every menu open and menu close across **20 consecutive cycles**, counting any frame whose pixels dropped to GPUI background (`#181920`), black (`#000000`) or white (`#ffffff`):

| Swap strategy (20 open/close cycles, X11/`Xvfb`, GTX 1070 Ti) | Non-blank snapshots | Median / max capture | GPUI `gap_frames` | Open flicker | Close flicker | Failure mode observed |
|---|---:|---:|---:|---:|---:|---|
| `naive-unmap` (`set_visible(false)` before GPUI paints + `set_visible(true)` on close, immediate GTK pump) | 20/20 | 26.2 ms / 31.7 ms | 0 | **1/20** | **3/20** | Exposed unpresented GPUI frame on open; `XMapWindow` painted black on close. |
| `present-before-unmap` (paint snapshot 2 frames before `set_visible(false)`, `set_visible(true)` on close without immediate GTK pump) | 20/20 | 21.8 ms / 37.3 ms | 0 | **0/20** | **20/20** | `wry`'s `XCreateSimpleWindow(..., background_pixel=0)` clears to `(0, 0, 0)` black on `XMapWindow` until GTK services `Expose`. |
| **`present-before-park`** (paint snapshot 2 frames before moving X11 child to `(-20000, -20000)`, move back to panel bounds on close, clear snapshot 2 frames later) | **20/20** | **30.3 ms / 31.7 ms** | **0** | **0/20** | **0/20** | **None.** Child stays mapped so X11 never paints `background_pixel=0` on restore. |

**Key finding:** Using `wry::WebView::set_visible(false/true)` on X11 causes deterministic black close-flicker because `wry` creates its X11 container with `background_pixel = 0` (`wry-0.58.2/src/webkitgtk/mod.rs:219`) and maps/unmaps it. Parking the child window offscreen (`set_bounds` at `(-20000, -20000)`) after presenting the GPUI snapshot eliminates **both** open and close flicker (`0/20` open, `0/20` close) at ~30 ms capture latency on open.

## 6. Windows (WebView2) verification (software/WARP)

Verified live in the offline Windows 11 Winix VM (WebView2 Runtime `158.0.4370.61`, Rust `1.100.1-x86_64-pc-windows-msvc`, GPUI D3D11 on `Microsoft Basic Render Driver` — **all timings below are software/WARP**):

- **Unit tests:** `cargo test --manifest-path spikes/webview/Cargo.toml --locked --offline` passed **8/8** (`0.01 s`).
- **End-to-end self-test (`--self-test`):** **11/11 PASS** across all four modes (`--park-offscreen`, default `present-before-unmap`, `--naive-swap`, `--no-hide-menu`), exit `0`, **empty stderr** after adding explicit `WebViewHost` teardown before `cx.quit()`:
  - Normal page: `preload_theme_and_locale` (`locale=en-US`, `theme=dark` via `MutationObserver`), `rpc_granted`, `rpc_ungranted_denied` (`-32001 permission_denied`), `live_theme_push` (`dark=false`, `accent=#2563eb`).
  - Hostile page: all 7 checks passed (`hostile_inline_script_blocked`, `hostile_fetch_blocked`, `hostile_remote_img_blocked`, `hostile_window_open_blocked`, `hostile_traversal_blocked`, `hostile_ungranted_rpc_blocked`, `hostile_navigation_blocked`; `blocked_navigations=1`, `blocked_popups=2`, URL remained `https://hikari-plugin.demo-panel/hostile.html`).
  - Shortcuts: `["Ctrl+s", "Escape"]` forwarded; `Ctrl+z` inside `<input>` stayed local.
  - Focus roundtrip: `webview.focus()` (`MoveFocus(PROGRAMMATIC)`) = `true`, `webview.focus_parent()` (`SetFocus(parent_hwnd)`) = `true`.
- **Resize sweep (20 dock-width steps, `320 px` to `482 px`, software/WARP):** median `25–32 µs`, max `42–59 µs` per step, with clean alignment on live visual inspection.

### Overlay flicker & Z-order (20 cycles, software/WARP, DWM 8×8 `BitBlt` probe)

| Swap strategy (20 open/close cycles, Windows 11 WebView2, software/WARP) | Non-blank snapshots | Median / max capture (software/WARP) | GPUI `gap_frames` | Open flicker | Close flicker | Menu popover Z-order RGB |
|---|---:|---:|---:|---:|---:|---|
| `naive-unmap` (`set_visible(false)` before GPUI paints) | 20/20 | 22.7 ms / 32.9 ms | 0 | **20/20** (`#181920` GPUI bg exposed) | **0/20** | `(40, 43, 54)` (`#282b36`, visible) |
| `present-before-unmap` (2 GPUI frames before `ShowWindow(SW_HIDE)` + `SetIsVisible(false)`) | 20/20 | 35.5 ms / 42.9 ms | 0 | **0/20** | **0/20** | `(40, 43, 54)` (`#282b36`, visible) |
| **`present-before-park`** (2 GPUI frames before `SetWindowPos` to `(-20000, -20000)`) | **20/20** | **31.9 ms / 48.2 ms** | **0** | **0/20** | **0/20** | **`(40, 43, 54)` (`#282b36`, visible)** |
| Control: `--no-hide-menu` (live child HWND left in place) | 20/20 | 16.5 ms / 28.9 ms | 0 | 0/20 | 0/20 | **`(255, 255, 255)` (occluded by WebView2)** |

**Key Windows findings:**
1. **Z-order requires the swap on Windows too:** leaving the WebView2 child `HWND` visible (`--no-hide-menu`) punches straight through GPUI's D3D11 overlay (`rgb(255, 255, 255)` from the light-themed WebView2 card instead of GPUI's `#282b36` popover).
2. **`present-before-park` is flicker-free on both platforms:** unlike Linux X11 (`20/20` close flicker on `XMapWindow`), WebView2 retains its DirectComposition surface across `ShowWindow`/`SetIsVisible`, so both `present-before-unmap` and `present-before-park` achieve **`0/20` open and `0/20` close flicker** (while `naive-unmap` flashes GPUI's `#181920` background on `20/20` opens). Using **`present-before-park`** everywhere gives one unified, zero-flicker swap protocol across Linux X11 and Windows.
3. **Interactive desktop focus, popover, theme push and close:** verified live on the Winix desktop with `--park-offscreen` via real OS pointer/keyboard input and desktop screenshots:
   - Clicking `<input id="editor">` inside WebView2 moved focus into the input (visible focus ring), and pressing real OS `Ctrl+S` forwarded through JS IPC back to GPUI (`Shortcuts: ["Ctrl+s", "Escape", "Ctrl+s"]`).
   - Clicking GPUI `"Open Menu"` called `focus_parent()`, captured a `19.9 ms` (software/WARP) snapshot with `0/1` open flicker, parked WebView2 offscreen, and rendered the GPUI popover cleanly above the frozen panel.
   - Clicking `"Close Menu"` then `"Toggle Theme"` restored the live WebView2 panel and pushed light theme live (`Theme: light (#2563eb)`).
   - Closing via `WM_CLOSE` (`winix ui close`) triggered `on_window_should_close` -> `WebViewHost` drop, exiting cleanly with empty stderr and zero WER crash dumps (`C:\Winix\dumps\crash` empty).
4. **Remaining Windows items for Phase 1:** test dynamic `100% <-> 150%` DPI transitions (`WM_DPICHANGED`) and capture hardware-GPU (non-WARP) `CapturePreview` latency on a physical Windows machine.

## 7. Verdicts and Phase 1 recommendations

| Platform | Verdict | Notes |
|---|---|---|
| **Linux X11 / XWayland (WebKitGTK 4.1)** | **GO** | Verified live on hardware GPU (`GTX 1070 Ti`) under `vx11`: embedding, resize, CSP/sandbox, hostile page, JSON-RPC grants, theme/locale pre-load, shortcut forwarding and `0/20` open + `0/20` close flicker (`present-before-park`) all pass. |
| **Linux native Wayland** | **GO (with fallback)** | `"This panel needs X11"` + `"Restart on XWayland"` relaunch works cleanly without touching GTK/WebKitGTK. |
| **AlmaLinux 9** | **OFF (as planned)** | Disabled via `/etc/os-release` check; Phase 1 should also gate `wry`/`webkit2gtk` behind a Cargo feature (`webview-panel`, default on for Arch/Ubuntu/Windows, off for AlmaLinux 9 builds) so AlmaLinux 9 packages have zero `libwebkit2gtk-4.1` link dependency. |
| **Windows (WebView2)** | **GO** | Verified live in the Winix VM (WebView2 `158.0.4370.61`, GPUI D3D11 on software/WARP): 8/8 unit tests, 11/11 live self-tests (normal + hostile), `0/20` open & `0/20` close flicker with `present-before-park`, popover z-order verified by DWM probe and screenshot, real click/keyboard focus + `Ctrl+S` forwarding, and clean `WM_CLOSE` with zero stderr/dumps. |

### What Phase 1 should build

1. **Crate boundary:** a dedicated `src/crates/webview-panel/` crate (behind a Cargo feature `webview-panel` on Linux so AlmaLinux 9 drops `webkit2gtk` at link time) with `#![forbid(unsafe_code)]` everywhere except a tiny platform-handle shim module (`XlibParentHandle` on Linux X11; COM `IStream`/`CapturePreview` on Windows) with one-line `// SAFETY:` comments.
2. **Unified overlay swap protocol:** use **present-before-park** on both Linux X11 and Windows WebView2 (capture snapshot -> paint `RenderImage` for 2 frames -> call `focus_parent()`, park child at `(-20000, -20000)` and open GPUI overlay; on close, restore bounds -> keep snapshot painted 2 frames -> drop snapshot). Achieves `0/20` open and `0/20` close flicker on both platforms.
3. **Pre-load theme & teardown lifecycle:** keep the `MutationObserver` on `document` in the initialization script so CSS variables and `data-hikari-theme` exist before page scripts run on WebView2 as well as WebKitGTK; always drop `WebViewHost` explicitly in `window.on_window_should_close` and before `cx.quit()` so WebView2 unregisters `Chrome_WidgetWin_0` cleanly.
4. **Security defaults:** keep `PLUGIN_CSP` with `script-src 'self'` (no `'unsafe-inline'`), `connect-src 'none'`, `img-src 'self' data: blob:`, canonical root containment on `hikari-plugin`, same-origin navigation allowlist (handling both `hikari-plugin://<id>/` and `https://hikari-plugin.<id>/`), `NewWindowResponse::Deny`, and per-plugin grant checks on every JSON-RPC method before dispatch.
5. **Menu / overlay integration:** connect the GPUI menu/modal/popover open & close hooks to a shared `WebViewOverlayCoordinator` so any GPUI overlay overlapping a docked web view panel triggers the snapshot swap automatically.
6. **Licensing & `cargo-deny`:** all direct crates (`wry`, `gtk`, `webkit2gtk`, `webview2-com`, `windows`, `dpi`, `http`, `image`, `raw-window-handle`, `smallvec`) are MIT or Apache-2.0 (GPL-3.0 compatible). Note that pulling `gtk 0.19` + `gpui 0.3.0` introduces transitive version duplicates already in GPUI's dependency graph (`hashbrown`, `thiserror`, `zbus`, `ashpd`, `getrandom`), which fit under Q1143's reviewed exception list.
