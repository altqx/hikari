# Screen readers on GPUI: accessibility bridge and live verification report

Spike and Phase 1b accessibility report for [#1881](https://github.com/altqx/hikari/issues/1881), [#1965](https://github.com/altqx/hikari/issues/1965), and [#2119](https://github.com/altqx/hikari/issues/2119) (tracker [#1886](https://github.com/altqx/hikari/issues/1886), pack N3): verify that screen readers can use the GPUI subtitle Grid, edit box, docks, menus, overlays, and live announcements through AccessKit on Linux (AT-SPI2 / Orca) and Windows (UIA / Narrator), with zero per-frame allocation when accessibility is inactive.

Measured and verified 2026-12-11 – 2026-12-14. Sections 1–5 record observed architecture, live Linux AT-SPI2 and Windows 11 UIA / Narrator transcripts, and measurements; Section 6 lists observed caveats and filed `v0.1.0-beta.8` follow-ups.

## 1. Verdict

| Platform | Status | Summary |
| --- | --- | --- |
| Linux (X11 / AT-SPI2 / Orca 51.2, AT-SPI2 2.62.2) | **Go** | Verified live over an isolated private AT-SPI2 D-Bus (`xvfb-run` + `dbus-run-session`, no PipeWire/audio, no owner session bus, no Hyprland) against both the shipping `hikarisub` `ShellWindow` and the live Grid + Dock probe window (`episode.ass`, 20 lines with folded generated run). Window frame, `menu bar`, `menu item`, dock `panel` (with localized `Editing: episode.ass` / `No document open` description), `title bar`, `More options` button, `table` (`Subtitle lines`, `multiselectable`), all 13 `column header` nodes, bounded `table cell` nodes (`selectable`/`selected`, formatted descriptions), `status bar`, and live-region `1 selected` announcements all traverse cleanly over AT-SPI2. |
| Cross-platform headless GPUI AccessKit tree (Linux x64 + Windows x64 MSVC CI) | **Go** | All 17 B17 parity tests (`3` dock/shell in `#2013` + `14` Grid/dock in `#2060`), plus `hikari-a11y-core` and `hikari-a11y` zero-allocation inactive fast-path tests (`0` heap allocations across 1,000 inactive GPUI frames), pass on Linux x64 and Windows x64 MSVC CI. B2 (`#2027`) wired `TextRunsA11y` and `ControlA11yExt` into `hikari-editor` and owns `LineEditorA11y::metadataControlsAreNamed`. |
| Windows (Windows 11 build 26200 / UIA / Narrator) | **Go** *(3 follow-ups in `v0.1.0-beta.8`)* | Verified live in the Winix Windows 11 VM (`audio: none`) against the shipping `HikariSub.exe` build (`70c12c6fa`, Actions run `49211490753`), both empty and with `episode.ass` loaded. Single HWND (`Zed::Window`), `MenuBar` (8 `MenuItem`s), `Line editor` (24 metadata controls + `Line text` edit box with live Narrator character cursor tracking via `TextRunsA11y`), `Grid` dock pane (`FullDescription = 'Editing: episode.ass'`), `Table` (`Subtitle lines`, 9 visible column headers, 126 bounded `gridcell` nodes with `SelectionItem` + `ScrollItem`), dock `More options` popup menu (`Escape` focus return), `StatusBar`, and `LiveSetting = Polite` / `Assertive` focus-before-count speech (`line 3, selected, Item 3,` → `2 selected,`) all work live in Windows 11 Narrator. Three real Windows UIA polish/stability gaps were uncovered and filed for `v0.1.0-beta.8` ([#2331](https://github.com/altqx/hikari/issues/2331), [#2332](https://github.com/altqx/hikari/issues/2332), [#2333](https://github.com/altqx/hikari/issues/2333)). |

## 2. Architecture landed

Accessibility was split into an L0 pure-Rust core and a leaf L2 GPUI bridge so every L2 shell/dock crate and every L3 panel depends on it without cycles or new external crates:

| PR | Commit | Scope |
| --- | --- | --- |
| `#1971` | `cd474f341` | `hikari-a11y-core` (`src/a11y-core`, L0, `#![forbid(unsafe_code)]`): `VirtualTableSource`, `ViewportWindow` (excluding rows under the horizontal scrollbar), `FoldState`, bounded 256-entry O(1) LRU `VirtualTableCache` pinning the active cell across filtering, `GridAnnouncementTracker`, `nearest_shown_row`, `A11yTreeSnapshot`, 100k-row `a11y_core_perf` bench, and thread-local `inactive_zero_alloc` test. |
| `#1991` | `e73e8a7de` | `hikari-a11y` (`src/a11y`, leaf L2, `#![forbid(unsafe_code)]`): `VirtualTableA11yElement`, `attach_virtual_table_a11y` (zero-alloc when `!window.is_a11y_active()`), `VirtualTableA11yState`, `TableA11yAction`, `LiveRegion`, `AnnouncementHost`, `TextRunsA11y` (<= 255-grapheme runs), `ControlA11yExt`, and `capture_tree_from_window`. |
| `#2013` | `31a9f78c2` | Dock, shell, and app integration: `AccessibleDockRenderer`/`AccessibleTabGroupRenderer` wrapping `DockSkin` with zero-alloc passthrough when inactive, `FloatingWindowView`, `SideBarFrameState`, `MenuBarHost`, `DialogHost`, `SheetHost`, `ToastHost`, keyboard-navigable `ContextMenuHost` + submenus, `StatusBarHost`, `EmptyStateView`, and `AnnouncementHost::render_regions()` in `ShellWindow` (3 parity rows closed). |
| `#2023` | `6ed83646b` | Thread-local `CountingAllocator` hardening in `src/a11y-core/tests/inactive_zero_alloc.rs` (200/200 flake-free local passes under concurrent allocation noise). |
| `#2060` | `4ea02c179` | `hikari-panel-grid` accessibility (`GridTableSource`, `attach_virtual_table_a11y`, `TableA11yAction`, `GridActiveLineEvent`, hidden-active fallback, `AnnouncementHostHandle`, localized Fluent labels, and `GridPanelView::accessible_description`; 14 parity rows closed). |
| `#2111` | `424de00ff` | Wires `AnnouncementHostHandle` and live `ActiveDocumentChanged`/`LocaleChanged` Grid pane descriptions in `hikari-app` (`ShellWindow`), localizes `StatusBarHost`'s `aria_label` via `status-bar-status-bar`, and records the Linux AT-SPI2 verification report. |
| `#2119` | *(this PR)* | Live Windows 11 UIA3 + Narrator verification against shipping `HikariSub.exe` (`70c12c6fa`), Speech Recap transcript, and `v0.1.0-beta.8` follow-ups (`#2331`, `#2332`, `#2333`). |

## 3. Live Linux AT-SPI2 / Orca verification

### Environment and isolation

- **Host:** `sapphire` (Linux `x86_64`, `NVIDIA GeForce GTX 1070 Ti`, driver `580.196.11`, `is_software_emulated = false`).
- **Installed screen reader stack:** `Orca version 51.2 (rev 41ae4a543)`, `AT-SPI2 version 2.62.2`, `accesskit 0.24.1`, `accesskit_unix 0.22.1`, `atspi 0.29.0`.
- **Isolation (zero impact on desktop session or audio):**
  - Ran inside a capped `systemd-run --user` unit (`MemoryMax=4G`, `OOMScoreAdjust=800`).
  - Unset `WAYLAND_DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE`, `DBUS_SESSION_BUS_ADDRESS`, `AT_SPI_BUS_ADDRESS`, `PULSE_SERVER`, `PIPEWIRE_REMOTE`, `PIPEWIRE_RUNTIME_DIR`, `PULSE_RUNTIME_PATH`, `GTK_IM_MODULE`, `QT_IM_MODULE`, and `XMODIFIERS`.
  - Pointed `XDG_RUNTIME_DIR`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`, and `HIKARISUB_USER_FOLDER` to a fresh temporary directory removed on exit.
  - Started `xvfb-run -a -s "-screen 0 1280x800x24"` + `dbus-run-session`, a private `dbus-daemon --config-file=/usr/share/defaults/at-spi2/accessibility.conf`, `/usr/lib/at-spi2-registryd`, and a minimal `org.a11y.Bus` / `org.a11y.Status` (`IsEnabled = true`, `ScreenReaderEnabled = true`) service on the private session bus.
  - Confirmed in logs: `Failed to connect to PipeWire` (no audio output) and `Couldn't connect to a wayland compositor` (no Hyprland access).

### Probe 1: live shipping `hikarisub` `ShellWindow`

Command: `./out/cargo/n3/debug/hikarisub --no-single-instance --idle-ms 8000` (inspected over the private AT-SPI2 bus with `gi.repository.Atspi`):

```text
FOUND app='hikarisub' pid=1524992 win='HikariSub'
[frame] 'HikariSub' states=['focusable']
  [menu bar] 'Menu bar'
    [menu item] 'File'
    [menu item] 'Edit'
    [menu item] 'Subtitles'
    [menu item] 'Video'
    [menu item] 'Audio'
    [menu item] 'Automation'
    [menu item] 'View'
    [menu item] 'Help'
  [panel] 'Grid' desc='No document open' states=['focusable']
    [title bar] 'Grid'
      [button] 'More options' desc='Grid' actions=['click']
  [status bar] 'Status bar'
  [status bar] ''
  [notification] ''
  [status bar] ''
  [notification] ''
```

First-frame diagnostics under Xvfb: `gpu_specs: device="NVIDIA GeForce GTX 1070 Ti" software=false`, `first_frame_ms: 1684.922`, `rss=313,520,128`, `pss=257,043,456`.

### Probe 2: live Grid + Dock window (`episode.ass`, 20 lines + folded generated run)

Command: `HIKARI_A11Y_PROBE_MS=8000 grid_a11y_tests live_grid_dock_window_for_screen_reader_probe --ignored --nocapture` (real X11 GPUI window with `DockWorkspace`, `GridPanelView` bound to `episode.ass` with line 2 active/selected and lines 4–8 folded, `Audio` panel, and `AnnouncementHost`):

```text
FOUND app='grid_a11y_tests-6e1a518d9b29f36d' pid=1554168 win='HikariSub A11y Probe'
[frame] 'HikariSub A11y Probe'
  [panel] 'Audio' states=['focusable']
    [title bar] 'Audio'
      [button] 'More options' desc='Audio' actions=['click']
  [panel] 'Grid' desc='Editing: episode.ass' states=['focusable']
    [title bar] 'Grid'
      [button] 'Collapse' actions=['click'] states=['focusable']
      [button] 'More options' desc='Grid' actions=['click']
    [table] 'Subtitle lines' states=['focusable', 'multiselectable']
      [column header] '#'
      [column header] 'L.'
      [column header] 'Start'
      [column header] 'End'
      [column header] 'Style'
      [column header] 'Actor'
      [column header] 'Left'
      [column header] 'Right'
      [column header] 'Vert.'
      [column header] 'Effect'
      [column header] 'CPS'
      [column header] 'Wraps'
      [column header] 'Text'
      [table cell] '1' desc='1, #' states=['focusable', 'selectable']
      ...
      [table cell] 'line 1' desc='1, Text' states=['focusable', 'selectable']
      [table cell] '2' desc='2, #' states=['focusable', 'selectable', 'selected']
      ...
      [table cell] 'line 2' desc='2, Text' states=['focusable', 'selectable', 'selected']
  [status bar] '1 selected'
  [notification] ''
TOTAL_TABLE_CELLS_SEEN=208
```

Observed live AT-SPI2 properties:
- `Audio` and `Grid` dock panes expose `panel` → `title bar` → `More options` (`desc='<panel>'`, `actions=['click']`), with no separate per-panel `Float`/`Close` chrome buttons.
- `Grid` pane exposes `desc='Editing: episode.ass'` (live from `grid-editing` Fluent key) and contains `table` `'Subtitle lines'` (`multiselectable`) with all 13 `column header` nodes and `208` emitted `table cell` nodes (`16` visible rows × `13` columns, strictly under the `256`-entry LRU bound).
- Selected row 2 exposes `states=['focusable', 'selectable', 'selected']` on every cell and triggers the deferred polite live region `[status bar] '1 selected'`.

## 3b. Live Windows 11 UIA / Narrator verification

### Environment

- **Guest:** Winix `dev` VM, Windows 11 x64 (`OsBuildNumber 26200`), `Microsoft Basic Render Driver` (`10.0.26100.9818`), `vm: { audio: none, displays: 2 }` (silent QEMU audio backend; zero host audio).
- **Binary under test:** Shipping `HikariSub.exe` (`50.2 MB`) from GitHub Actions `Windows packages` run [`49211490753`](https://github.com/altqx/hikari/actions/runs/49211490753) (`main` commit `70c12c6fa4a046649259b085a71c63e2bdc6c766`), launched with `--no-single-instance` and isolated `HIKARISUB_USER_FOLDER`.
- **Inspection stack:** `winix ui tree` / `winix ui windows`, native COM `IUIAutomation` (UIA v3: `FullDescription`, `LiveSetting`, `AriaRole`, `LocalizedControlType`, `BoundingRectangle`), `.NET` `UIAutomationClient` pattern queries (`SelectionItemPattern`, `ScrollItemPattern`, `ExpandCollapsePattern`, `SelectionPattern`, `TogglePattern`, `ValuePattern`, `TextPattern`), and live Windows 11 Narrator started via `AtBroker.exe /start narrator` with verbatim **Speech recap** (`CapsLock+Alt+X`).

### Probe 1: live shipping `HikariSub.exe` (empty `ShellWindow`)

Command: `HikariSub.exe --no-single-instance` (single HWND `Zed::Window`, `1216x791`, `first_frame_ms: 180.249`):

```text
FOUND pid=1868 windows=1
[Window] 'HikariSub' lct='region' states=[focusable] patterns=[Window, Transform]
  [MenuBar] 'Menu bar' lct='menu bar' patterns=[Selection(multi=False)]
    [MenuItem] 'File' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'Edit' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'Subtitles' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'Video' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'Audio' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'Automation' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'View' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
    [MenuItem] 'Help' lct='menu item' patterns=[ExpandCollapse(Collapsed)]
  [Pane] 'Line editor' lct='region' states=[focusable]
    [Pane] 'Line editor'
      [Button] '' states=[focusable]
      [Button] 'More options' patterns=[ExpandCollapse(Collapsed)]
  [Pane] 'Grid' lct='region' states=[focusable]
    [Pane] 'Grid'
      [Button] '' states=[focusable]
      [Button] 'More options' patterns=[ExpandCollapse(Collapsed)]
  [StatusBar] 'Status bar' lct='status'
  [StatusBar] '' lct='status' patterns=[Value('')]
  [Text] '' lct='alert' patterns=[Value('')]
  [StatusBar] '' lct='status' patterns=[Value('')]
  [Text] '' lct='alert' patterns=[Value('')]
```

### Probe 2: live `HikariSub.exe` with `episode.ass` loaded (20 lines, row 4 active/selected)

Command: `HikariSub.exe --no-single-instance C:\Users\winix\n3-2119\episode.ass` (UIA3 + pattern inspection after selecting row 4):

```text
FOUND pid=1776 windows=1
[Window] 'HikariSub' rect=1216x791 lct='region' aria='region' patterns=[Window, Transform]
  [MenuBar] 'Menu bar' rect=1200x30 lct='menu bar' aria='menubar' patterns=[Selection(multi=False)]
    [MenuItem] 'File' .. 'Help' (8 items, ExpandCollapse(Collapsed))
  [Pane] 'Line editor' rect=1200x349 lct='region' aria='region' states=[focusable]
    [Pane] 'Line editor' rect=1200x30 aria='group'
      [Button] '' rect=20x20 aria='button' states=[focusable]
      [Button] 'More options' rect=empty desc='Line editor' aria='button' patterns=[ExpandCollapse(Collapsed)]
    [CheckBox] 'Comment' rect=86x30 lct='check box' aria='checkbox' patterns=[Toggle]
    [Edit] 'Layer' rect=23x23 aria='textbox' patterns=[Value('0')]
    [Edit] 'Start' rect=70x23 aria='textbox' patterns=[Value('0:00:04.00')]
    [Edit] 'End' rect=70x23 aria='textbox' patterns=[Value('0:00:05.00')]
    [Edit] 'Duration' rect=70x23 aria='textbox' patterns=[Value('0:00:01.00')]
    [ComboBox] 'Style' rect=57x25 lct='combo box' aria='combobox' patterns=[Selection(multi=False), Value('Default'), ExpandCollapse(Collapsed)]
    [Button] 'Edit style' rect=80x30 aria='button'
    [ComboBox] 'Actor' rect=29x23 lct='combo box' aria='combobox' patterns=[Selection(multi=False), Value('FX'), ExpandCollapse(Collapsed)]
    [Edit] 'Left margin' rect=23x23 aria='textbox' patterns=[Value('0')]
    [Edit] 'Right margin' rect=23x23 aria='textbox' patterns=[Value('0')]
    [Edit] 'Vertical margin' rect=23x23 aria='textbox' patterns=[Value('0')]
    [ComboBox] 'Effect' rect=26x23 lct='combo box' aria='combobox' patterns=[Selection(multi=False), Value('fx'), ExpandCollapse(Collapsed)]
    [Button] 'Text position' rect=23x23 aria='button'
    [Button] 'B', 'I', 'U', 'S', '1c', '2c', '3c', '4c', 'Add a tag button…'
    [Edit] 'Line text' rect=1176x88 aria='textbox' states=[focusable] patterns=[Value('line 4'), Text]
  [Pane] 'Grid' rect=1200x349 lct='region' desc='Editing: episode.ass' aria='region' states=[focusable]
    [Pane] 'Grid' rect=1200x30 aria='group'
      [Button] '' rect=20x20 aria='button' states=[focusable]
      [Button] 'More options' rect=empty desc='Grid' aria='button' patterns=[ExpandCollapse(Collapsed)]
    [Table] 'Subtitle lines' rect=1200x319 aria='table' states=[focusable]
      [DataItem] '#' .. 'Text' (9 visible headers: lct='column header', aria='columnheader', rect=empty)
      [DataItem] '1' rect=52x22 desc='1, #' aria='gridcell' states=[focusable] patterns=[SelectionItem(selected=False), ScrollItem]
      ...
      [DataItem] 'line 1' rect=570x22 desc='1, Text' aria='gridcell' states=[focusable] patterns=[SelectionItem(selected=False), ScrollItem]
      [DataItem] '4' rect=52x22 desc='4, #' aria='gridcell' states=[focusable] patterns=[SelectionItem(selected=True), ScrollItem]
      ...
      [DataItem] 'line 4' rect=570x22 desc='4, Text' aria='gridcell' states=[focusable] patterns=[SelectionItem(selected=True), ScrollItem]
      ... (14 visible rows × 9 visible columns = 126 bounded cell nodes; 9 selected)
  [StatusBar] 'Status bar' rect=1200x24 lct='status' aria='status'
  [StatusBar] '' rect=empty lct='status' live=Polite aria='status' patterns=[Value('')]
  [Text] '' rect=empty lct='alert' live=Assertive aria='alert' patterns=[Value('')]
  [StatusBar] '1 selected' rect=empty lct='status' live=Polite aria='status' patterns=[Value('1 selected')]
  [Text] '' rect=empty lct='alert' live=Assertive aria='alert' patterns=[Value('')]
```

### Probe 3: live Windows 11 Narrator (`Speech recap`)

Verbatim Windows 11 Narrator Speech Recap (`CapsLock+Alt+X`) recorded while navigating `Line text` (pressing `Left`), clicking row 2 in `Subtitle lines`, pressing `Shift+Down` and `Down` across rows 2–7, opening the Grid dock `More options` menu (`Down`), and dismissing with `Escape`:

```text
HikariSub region, Line editor region, Line text, edit, line 4,
HikariSub region, Line editor region, Line text, edit, line 4,
space
Subtitle lines table, line 2, selected, Item 2,
line 3, selected, Item 3,
2 selected,
HikariSub region,
Subtitle lines table, line 4, selected, Item 4,
1 selected,
HikariSub region,
HikariSub region, Subtitle lines table, line 5, selected, Item 5,
line 6, non-selected, Item 6,
line 7, selected, Item 7,
menu,
Close, menu item, Item 2,
HikariSub region, Subtitle lines table, line 7, selected, Item 7,
```

Observed live Windows 11 Narrator behavior:
- `Line text` edit box announces region, role, and full value (`HikariSub region, Line editor region, Line text, edit, line 4,`), tracks character bounds visually with the blue Narrator cursor box, and reads individual characters (`space`) on `Left`/`Right` movement via `TextRunsA11y`.
- `Subtitle lines` announces the table, line text, selected/non-selected state, and row index (`Subtitle lines table, line 2, selected, Item 2,`, `line 6, non-selected, Item 6,`), and delivers focus-before-count live-region announcements in order (`line 3, selected, Item 3,` followed by `2 selected,`; `line 4, selected, Item 4,` followed by `1 selected,`).
- Opening the Grid dock header `More options` menu announces `menu,` and `Close, menu item, Item 2,`, and pressing `Escape` returns focus cleanly to `Subtitle lines table, line 7, selected, Item 7,`.
- Two pairs of live regions appear under `HikariSub`: `ToastHost`'s polite/assertive pair (`src/shell/src/overlays.rs`) and `AnnouncementHost`'s polite/assertive pair (`src/app/src/main.rs`).

## 4. Performance and zero-allocation inactive fast path

| Measurement | Result | Source |
| --- | --- | --- |
| 100k-row `VirtualTableCache::sync_frame` (warm, active) | `44.11 µs` p50 | `src/a11y-core/benches/a11y_core_perf.rs` (`#1971`) |
| 100k-row `VirtualTableCache::sync_frame` (cold scroll, active) | `55.65 µs` p50 | `src/a11y-core/benches/a11y_core_perf.rs` (`#1971`) |
| Inactive fast path (`sync_frame_if_active(false, ...)`) | `0.02 µs` p50, **0 heap allocs** | `src/a11y-core/tests/inactive_zero_alloc.rs` (`#1971`, `#2023`) |
| Inactive GPUI bridge (`attach_virtual_table_a11y`, 1,000 frames) | **0 heap allocs** | `src/a11y/tests/inactive_zero_alloc.rs` (`#1991`) |
| Inactive `GridView` (5 rendered GPUI frames) | `0` cache builds, `0` emitted cells, no Fluent string table initialized | `src/panel-grid/tests/grid_a11y_tests.rs::inactive_a11y_skips_virtual_table_sync_and_strings` (`#2060`) |

## 5. Parity coverage

All 17 B17 parity rows are implemented and green on Linux x64 and Windows x64 CI (the 18th accessibility row, `LineEditorA11y::metadataControlsAreNamed`, is owned by B2 `#1949` in `hikari-editor`):

- **Dock & shell (`#2013`, 3 rows):** `DockingQualification::headersAreAccessible`, `ShellWindowsTest::aTabMovesToANewWindowAfterAnotherWindowClosedWithAccessibilityOn`, `ShellWindowsTest::theMoveCommandsAreReachableByKeyboardWithAccessibleNames`.
- **Grid & shell docking (`#2060`, 14 rows):** `LineGridA11yTest::isATableOfAllLines`, `cellsAndTableAreFragmentsOfTheWindow`, `viewportReportsTheShownRows`, `viewportLeavesOutTheRowsUnderTheHorizontalBar`, `foldedRunsAreExpandableTextCells`, `hiddenColumnsLeaveTheTable`, `cellsKeepLineIdentityThroughFiltering`, `selectionIncludesOnlyShownRowsAndCountsHidden`, `cellCacheIsBounded`, `theCurrentCellOutlivesTheCache`, `announcesTheCellFirstAndCountsOnlyWhenTheyChange`, `keyboardNavigationRequestsActiveLines`, `hiddenCurrentLineMovesToTheNearestShownRow`, and `ShellTest::dockingControlsAndTheGridAreAccessible`.

## 6. Observed caveats and `v0.1.0-beta.8` follow-up issues

1. **AT-SPI2 `AddAccessible` cache signature warning:** `accesskit_unix 0.22.1` + `atspi 0.29.0` emit `AddAccessible` with signature `(so)(so)(so)iiassusau`, which logs a warning on AT-SPI2 `2.62.2` cache listeners (`AT-SPI: AddAccessible with unknown signature`). Direct AT-SPI2 tree traversal (`Atspi.get_desktop(0)`, `get_child_at_index`, roles, names, descriptions, states, actions) works cleanly. Upgrading `accesskit_unix`/`atspi` when GPUI bumps AccessKit will clear the warning.
2. **Folded-run state redundancy for AT-SPI2 vs UIA:** `Role::GridCell` sets `expanded` and `Expand`/`Collapse` actions for UIA `IExpandCollapseProvider`. Because some AT-SPI2/Orca versions do not announce `EXPANDABLE`/`EXPANDED` on `TableCell`, `GridTableSource` also includes localized `grid-folded` / `grid-unfolded` in `row_state_text` (`"4, Text, unfolded"`), ensuring Orca speaks fold state via cell description.
3. **Focus-before-count announcement order:** `GridView` attaches `active_descendant` during `render()` and defers `AnnouncementHost::announce_polite` via `cx.defer`, guaranteeing the focused cell commits to AccessKit before the polite live region updates and suppressing announcements when `(shown_selected, hidden_selected)` is unchanged. Verified live on both Linux AT-SPI2 and Windows 11 Narrator.
4. **Cross-platform live-region text:** `LiveRegion` writes the message to both `label` (AT-SPI2 and Windows UIA) and `value` (macOS VoiceOver) on persistent `Role::Status` / `Role::Alert` nodes.
5. **Cached dock panel AccessKit subtrees drop on deferred `AnnouncementHost` repaints ([#2331](https://github.com/altqx/hikari/issues/2331), `v0.1.0-beta.8`):** On Windows 11, when `AnnouncementHost` triggers its deferred polite repaint (`2 selected`, `1 selected`), cached child panel entities (`EditorPanel`, `GridPanelView`) are omitted from the updated AccessKit/UIA frame (`TOTAL_NODES_SEEN` drops from `190` to `29`, `TOTAL_CELLS_SEEN=0`) until the panel repaints, causing UIA focus to fall back to `[Window] 'HikariSub'` and Narrator to speak a spurious `HikariSub region,` after the count.
6. **Dock pane header `"More options"` split into two buttons ([#2332](https://github.com/altqx/hikari/issues/2332), `v0.1.0-beta.8`):** `AccessibleDockRenderer` (`src/dock/src/chrome.rs`) emits a synthetic zero-bounds `[Button] 'More options'` (`rect=empty`, not focusable) alongside `gpui-component`'s real focusable `20x20` `...` button (`[Button] ''`, unnamed).
7. **`Subtitle lines` column-header bounds and UIA `ITableProvider`/`IGridProvider` structure ([#2333](https://github.com/altqx/hikari/issues/2333), `v0.1.0-beta.8`):** `Role::ColumnHeader` nodes are emitted with `rect=empty`, and `[Table] 'Subtitle lines'` / `DataItem` cells do not yet expose Windows UIA `ITableProvider`/`IGridProvider`/`ITableItemProvider`/`IGridItemProvider` needed for Narrator `Ctrl+Alt+Arrow` cell navigation.
