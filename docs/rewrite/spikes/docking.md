# Spike: docking with floating panels (#1878)

Phase 0 spike for owner decision Q1141: evaluate `gpui-component`'s dock (`gpui-base::dock` + `gpui-component::dock`) paired with a HikariSub-built floating panel window host on GPUI `0.3.0`, and size Phase 1 work for per-tab layouts ([ADR 0020](../../adr/0020-per-document-tab-layouts.md)) and side bars ([ADR 0032](../../adr/0032-side-bars.md)).

Spiked 2026-12-10. Sections 1–6 record facts, primary-source findings, and measured results. Section 7 holds Phase 1 recommendations and effort sizing.

## Summary

| Platform | Verdict | Basis |
|---|---|---|
| Linux X11 | **GO** | Built and run on hardware NVIDIA Vulkan via `vx11` (4/4 scripted passes + 6/6 `#[gpui::test]` passes). Live entity tear-out, dock-back, `subscribe_in` window migration, exact floating bounds, and layout save/restore all work. |
| Linux Wayland | **GO (source audit; compositor gate in Phase 1)** | `WindowKind::Floating` creates an `xdg_toplevel` with `set_parent` to the active window (`wayland/window.rs:270-271`). Size restores; origin is compositor-chosen, matching [ADR 0017](../../adr/0017-owned-native-docking.md). Not run live on Hyprland/KWin/mutter yet. |
| Windows | **PENDING VM WINDOW (conditional GO by audit)** | `x86_64-pc-windows-msvc` resolves cleanly to single `gpui 0.3.0` + `gpui_renderer_d3d11`. Audit found one gap: `gpui_platform_windows` ignores `WindowKind::Floating` (independent top-level `HWND`, no owner z-order); a 4-line GPUI patch is proposed in §5. Live D3D11 two-window verification waits for the next Windows VM window. |

## 1. Sources, pins, and crates

- **Spike branch (not merged):** `spike/docking` commit `e5167b732`, standalone workspace in `spikes/docking/`.
- **GPUI:** `gpui = "=0.3.0"`, `gpui_platform = "=0.3.0"` from crates.io (`v0.3.0`, commit `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`, features `wayland`, `x11`).
- **gpui-component:** `https://github.com/longbridge/gpui-component` `main` at approved commit `38686fcff7d9c1224bfe327c2cf4c4c9d9bd337f` (2026-12-10, already migrated to official `gpui = "=0.3.0"`).
- **Runtime check (`cargo tree -i gpui`):** one single `gpui v0.3.0` runtime shared across `gpui-base`, `gpui-component`, `gpui-kit-assets`, `gpui_platform`, `gpui_platform_linux` (and `gpui_platform_windows` for `x86_64-pc-windows-msvc`), and the spike crate. Zero `gpui-pre`, zero active `gpui-fast`.
- **Resolved graph & licences (`cargo metadata --locked`):** 819 packages in `Cargo.lock` across all targets (533 active on `x86_64-unknown-linux-gnu`; 67 crate names with >1 version in the lockfile, driven by GPUI's graph). Every resolved package has a GPL-3.0-or-later-compatible licence (MIT, Apache-2.0, BSD-2/3, ISC, Zlib, Unicode-3.0, CC0-1.0, 0BSD, BSL-1.0, MPL-2.0, Unlicense; one `Apache-2.0 OR GPL-2.0-only` taken under Apache-2.0).

Direct crates added in `spikes/docking/Cargo.toml`:

| Crate | Resolved version | Source | Licence |
|---|---|---|---|
| `gpui` | `0.3.0` | crates.io | `Apache-2.0` |
| `gpui_platform` | `0.3.0` | crates.io | `Apache-2.0` |
| `gpui-base` | `0.13.0` | git `longbridge/gpui-component@38686fcf` | `Apache-2.0` |
| `gpui-component` | `0.13.0` | git `longbridge/gpui-component@38686fcf` | `Apache-2.0` |
| `serde` | `1.0.230` | crates.io | `MIT OR Apache-2.0` |
| `serde_json` | `1.0.157` | crates.io | `MIT OR Apache-2.0` |
| `anyhow` | `1.0.105` | crates.io | `MIT OR Apache-2.0` |

## 2. What was tried

1. **`DockArea` + `DockSkin` baseline (`spikes/docking/src/{panel,tabs,workspace}.rs`):**
   - Built a workspace with Center vertical+horizontal splits (`Video`, `Audio`, `Grid`) plus `Left` (`Styles`), `Right` (`QC notes`), and `Bottom` (`Line editor`) collapsible docks, using `gpui_component::dock::DockArea` and `DockSkin`.
   - Verified `DockArea::dump()` → JSON → `DockArea::load()` through `PanelRegistry`, preserving dock open/closed state, split structure, and per-panel JSON state (`PanelInfo::Panel`).
   - Verified corrupt JSON and empty-center layouts reject cleanly, fall back to the default Editing preset, and retain the rejected text for diagnosis ([ADR 0020](../../adr/0020-per-document-tab-layouts.md)).
2. **Floating panel host (`spikes/docking/src/{floating,envelope}.rs`):**
   - Built `FloatingHost` over `DockArea` with `WorkspaceEnvelope { version, preset, dock: DockAreaState, floating: Vec<FloatingPanelState> }`.
   - **Tear out:** locates the panel's current `DockPlacement` via `DockArea::layout(p).find_panel_node(id)`, removes the live `Entity<SpikePanel>` via `DockArea::remove_panel`, and opens a `WindowKind::Floating` GPUI window (`cx.open_window`, async `Task` in GPUI 0.3.0) hosting that **same live entity** inside `gpui_component::Root`, with a header "Dock back" button and `window.on_window_should_close` auto-dock-back.
   - **Dock back:** captures `window.window_bounds()`, re-inserts the **same live entity** into `DockArea` via `DockArea::add_panel_view(panel_handle(entity), last_placement, ...)`, and closes the floating window.
   - **Live-entity proof:** `SpikePanel` holds a live counter, note, and a `cx.subscribe_in::<_, PanelPing>` subscription recording `window.window_handle().window_id()`. Across main → tear-out → floating → dock-back → main, `EntityId` and counter stayed identical and `subscribe_in` delivered `[main_win_id, floating_win_id, main_win_id]`.
3. **ADR 0020 per-tab layouts (`spikes/docking/src/tabs.rs`):**
   - `DocumentTabWorkspace` keeps a `WorkspaceEnvelope` per Document tab, opens `TLMode` tabs with the Translation preset and non-`TLMode` tabs with a copy of the active arrangement, skips `DockArea::load()` when `target == live`, swaps `DockArea` + floating windows in place when arrangements differ without changing main window bounds, and reuses live panel entities through `PanelStore` inside `PanelRegistry`.
4. **ADR 0032 per-window side bars (`spikes/docking/src/sidebars.rs`):**
   - `SideBarFrameState` frames `DockArea` on left and right outside `DockAreaState` (so tab switches never move side bars), implementing top icon strip, active-icon collapse, 320 px default / 240 px minimum / 2140 px narrow-window auto-hide, swap, empty state, and live `Entity<SpikePanel>` moves between a side bar and `DockArea`.

## 3. Measurements

### Machine and adapter

- **Host:** Linux `7.3.6-16-omarchy` `x86_64`, AMD Ryzen 5 5600 (6 cores / 12 threads), 31.3 GiB RAM.
- **Rust:** `1.100.1` (`rust-toolchain.toml`).
- **Display (X11 run):** private `Xvfb` `:100` via `vx11` (`WAYLAND_DISPLAY=None`).
- **GPU adapter (`window.gpu_specs()`, both main and floating windows):** `GpuSpecs { is_software_emulated: false, device_name: "NVIDIA GeForce GTX 1070 Ti", driver_name: "NVIDIA", driver_info: "580.196.11" }` (**hardware**, not software).

### Build and test numbers

- **Offline build (`--frozen`, `CARGO_BUILD_JOBS=2`, `MemoryMax=6G` then `4G`):**
  - Dependency compile (`hk-qw-dock-test` + `hk-qw-dock-test2`): 3m 42s total wall across two units (first hit global desktop OOM at 3.0 GiB; second finished 533 crates in 2m 16s, peak 5.1 GiB).
  - Incremental `cargo test` (`hk-qw-dock-test6`): 13.4s build, peak 3.0 GiB; **6/6 tests passed in 0.20s**, zero warnings.
  - Dev binary (`hk-qw-dock-bin`): 1m 40s, peak 4.0 GiB; `out/cargo/qw` total size **7.3 GB** (dev + test artifacts).
- **Scripted real-window X11 run (`hikari-docking-spike --scripted` under `vx11`, debug binary, 4 runs):**

| Metric | Run 1 | Run 2 | Run 3 | Run 4 |
|---|---|---|---|---|
| `tear_out` (`remove_panel` + `open_window`) | 354.43 ms | 333.03 ms | 260.53 ms | 260.76 ms |
| `dock_back` (`add_panel_view` + defer close) | 7.41 ms | 6.46 ms | 6.02 ms | 6.72 ms |
| `restore_envelope` (`load` + reopen floating) | 313.63 ms | 280.26 ms | 311.03 ms | 284.28 ms |
| `tab_swaps` (identical skip + TL preset swap) | 59.69 ms | 53.68 ms | 53.68 ms | 6.67 ms |
| Floating `window_bounds()` | `160,120 480×360` | `160,120 480×360` | `160,120 480×360` | `160,120 480×360` |
| Live `EntityId` + `subscribe_in` migration | pass | pass | pass | pass |

- Peak RSS across two live Vulkan GPUI windows: **403.4 MiB** (initial run; 85.0 MiB in steady loop).

## 4. Technical findings from implementation

1. **GPUI re-entrant window borrow:** While a window callback executes (`window: &mut Window`), GPUI temporarily removes that window from `App::windows`. Calling `main_window.update(cx, ...)` from inside a `main_window` button or tab click fails with `Err("window not found")`. Operations invoked from `main_window` (`tear_out`, `switch_tab`, `dock_back_in_window`) must take `&mut Window` directly (or `cx.defer`), whereas actions invoked from a *floating* window ("Dock back", `on_window_should_close`) safely call `main_window.update(cx, ...)`.
2. **`App::open_window` is async in GPUI 0.3.0:** `cx.open_window(...)` returns `Task<anyhow::Result<WindowHandle<V>>>` (`gpui/src/app.rs:1768-1772`). Restoring a layout with floating windows therefore completes asynchronously after `DockArea::load()` updates the main window synchronously.
3. **`DockArea` API encapsulation is clean:** `placement_of_panel` and `remove_panel_id` are private in `gpui-base`, but `DockArea::layout(placement)` + `PaneTree::find_panel_node(panel_id)`, `remove_panel`, `add_panel_view`, and `set_locked` are all public. `DockArea::move_panel` rejects panels not owned by that `DockArea` (`dock_area.rs:490`), giving [ADR 0025](../../adr/0025-multiple-windows.md) cross-window affinity refusal for free.
4. **Live entity reuse across `DockArea::load()`:** Returning the existing live `Entity<P>` from `PanelRegistry` (backed by a per-window `PanelStore`) preserves `PanelId` (`EntityId`) across `DockArea::load()`, so surviving panels are not torn down or told `on_removed` during ADR 0020 tab switches.
5. **Drag-out-of-window vs explicit tear-out:** `gpui_base::dock::DragPanel` is in-window GPUI drag state (`cx.active_drag`). On X11/Windows, out-of-bounds pointer delivery during a mouse grab can detect drag-past-edge tear-out, but Wayland `xdg-shell` does not report global pointer coordinates outside surfaces. Explicit tear-out (panel `⋯` menu, double-click header, command) works identically on all platforms; cross-window drag-to-dock back needs either a custom drag coordinator over `ExternalDragPayload` or hide-during-drag on Wayland (matching the existing `docs/docking.md` Hyprland rule).

## 5. Platform audit & proposed Windows GPUI patch

- **Wayland (`gpui_platform_linux/src/linux/wayland/window.rs:267-271, 1765-1770`):**
  - `WindowKind::Floating` creates an `xdg_toplevel` and calls `toplevel.set_parent(xdg_parent.as_ref())` using the active parent window.
  - `window_bounds()` preserves size and maximized/fullscreen state; origin is compositor-placed (already accepted in [ADR 0017](../../adr/0017-owned-native-docking.md)).
- **X11 (`gpui_platform_linux/src/linux/x11/window.rs:633-647`):**
  - `WindowKind::Floating` sets `WM_TRANSIENT_FOR` to the parent X window without `_NET_WM_STATE_MODAL`. Origin and size round-trip accurately (verified under `vx11`).
- **Windows (`gpui_platform_windows/src/window.rs:473-516` and `events.rs:341-346`):**
  - `WindowBounds` saves and restores exact desktop coordinates via `GetWindowPlacement` (`window.rs:218-246`).
  - **Gap:** `window.rs:473` only resolves `parent_hwnd` for `WindowKind::Dialog` (where it also calls `EnableWindow(parent_window, false)` for modality and `events.rs:341` re-enables on destroy). `WindowKind::Floating` falls through to `WindowKind::Normal` with `parent_hwnd = None` and `WS_EX_APPWINDOW`, so floating panels do not stay above their owner window and appear as separate taskbar entries.
  - **Proposed GPUI patch (4 logic lines in `crates/gpui_platform_windows/src/window.rs`):** keep `parent_hwnd` for modal `Dialog` re-enable in `events.rs`, pass `owner_hwnd` to `CreateWindowExW` for both `Dialog` and `Floating` (giving Win32 owner z-order without disabling the owner), and use `WS_EX_TOOLWINDOW` for `Floating`:

```rust
let owner_hwnd = matches!(params.kind, WindowKind::Dialog | WindowKind::Floating)
    .then(|| unsafe { GetActiveWindow() })
    .filter(|hwnd| !hwnd.is_invalid());
let parent_hwnd = owner_hwnd.filter(|_| params.kind == WindowKind::Dialog);
if let Some(parent) = parent_hwnd {
    unsafe { EnableWindow(parent, false) };
}
// Pass `owner_hwnd` to `CreateWindowExW` (line 568) and use `WS_EX_TOOLWINDOW` for `WindowKind::Floating`.
```

  This is small enough to offer upstream to `zed-industries/gpui` (and carry in `altqx/gpui` only if we already fork for video or IME). Without it, floating panels still work on Windows as independent top-level windows.

## 6. Not checked

- **Windows live run:** pending the next Windows VM window (will sync `spike/docking`, build with MSVC, run `cargo test` and `--scripted`, and update §3 and Summary).
- **Live Wayland compositors:** Hyprland, KWin, and mutter were not run (audit only, per coordinator instruction).
- **Multi-group floating windows:** the spike floated a single panel per window; multi-panel floating groups (hosting a nested `DockArea` inside a floating window) were sized from `gpui-base::dock` but not coded.
- **Drag-to-dock back across windows:** tested button/menu/close dock-back; live drag from a floating header onto a main window drop zone was not coded.
- **Screen-reader announcements on tabs/floating windows:** tracked under #1881.

## 7. Recommendations and Phase 1 sizing

**Recommendation: GO with `gpui-base::dock` + HikariSub `DockSkin` + `FloatingHost` + HikariSub `SideBarFrame`.** Do not write a custom split/tab docking engine; `gpui-base::dock`'s entity-free `PaneTree`, stable `NodeId`/`PanelId`, renderer seam, and `PanelRegistry` fit HikariSub's ownership model cleanly.

### Phase 1 work breakdown

| Work item | Scope | Estimated size |
|---|---|---|
| **1. HikariSub `DockSkin` & core docking** | Quiet / MuseScore-4 chrome over `DockAreaRenderer` + `TabGroupRenderer` (one header row per group, `⋯` menu, no close/float buttons, 1 px separators, 30 % accent drop highlight), DK4 `Lock layout` (`set_locked` + menu greying + blocked while floating), DK2 "column right of the Grid" first-placement helper (`split_at`). | ~800–1,100 LOC (~1 week) |
| **2. `FloatingHost` (ADR 0017 parity)** | Lone-panel & multi-group floating windows (nested `DockArea` when >1 panel floats), tear-out/dock-back (`⋯`, double-click, command, close-docks-back), borderless shadow/resize (`WindowDecorations::Client` + `Transparent`), cross-window drag-to-dock back (X11/Windows pointer bounds + Wayland `ExternalDragPayload` / hide-during-drag), mixed-DPI & monitor-loss clamp, optional 4-line GPUI Windows owner-HWND patch. | ~900–1,300 LOC (~1.5 weeks) |
| **3. Per-tab layouts & persistence (ADR 0020)** | `WorkspaceEnvelope` (version, preset, saved layout name, `locked`, `DockAreaState`, floating list), per-window `PanelStore` entity reuse in `PanelRegistry`, identical-arrangement skip on tab switch, atomic `layout.json` / `layouts.json` (WS3), Session `Layout:` line (WS1), `[Hikari]` base64 section (WS2), corrupt-layout recovery (`*.unrestored`). | ~700–1,000 LOC (~1 week) |
| **4. Per-window side bars (ADR 0032)** | HikariSub-owned left/right frame outside `DockArea` (never `DockArea`'s left/right docks), 35 px top icon strip + overflow chevron, active-icon hide, drag inner edge with 240 px min / 2140 px narrow-window auto-hide, swap, RTL mirror, empty strip, live entity move to/from `DockArea` & float, `workspace.sideBars` + Session persistence, first-start migration. | ~700–1,000 LOC (~1 week) |
| **5. Keyboard, focus, multi-window & polish** | `Move panel…` keyboard placement dialog, F6 / Shift+F6 cycle across side bars + dock groups + floating windows, focus-follows-pointer (`audio.autoFocus`), ADR 0025 per-window `DockArea` + `FloatingHost` affinity, main-window minimum-size follow, optional T/+ separator junction drag (if kept — `gpui-base` resizes one split at a time). | ~600–900 LOC (~1 week) |

**Total Phase 1 docking estimate:** ~3,700–5,300 LOC (~5–6 weeks, parallelizable across chrome, floating host, persistence/tabs, and side bars once the `WorkspaceLayout` boundary and `PanelStore` trait are fixed).
