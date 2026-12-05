# SHELL: performance and memory audit (beta.7, #1671)

Source: origin/main at c0a3032e0, read-only. Paths below are relative to it.

Scope: the QML shell and the UI framework layer in `src/ui`. That means the main window and frame, docking and `workspace_layout`, side bars, dialogs, Settings, Home, What's new, the command palette and Quick Open, menus, the theme and controls style, icons, and the QML module setup. Startup is covered from `runWindow` to the first usable window. The Grid, video, audio, node editor and template editor internals belong to other areas. They show up here only where the shell creates them or wires them.

## What earlier work already did

Read this first, so nothing below repeats it.
- #971 and #1334: the title-bar menus create their rows on first open (`lazyContent: MenuContent`).
- #1352 part 1 (PR #1529): four context menus are lazy, and Getting started opens after the first frame.
  - The PR measured "Loading Main" at 1167 ms on xcb and 1108 ms offscreen (medians of 5, empty QML cache).
  - It says the panels' content is the rest of that block.
  - It measured the eager dialogs and popups at about 40 ms together, and left them alone on purpose.
- #1352 part 2 (PR #1602): Main is built in 8 ms incubator slices and shown only once it is complete (`src/app/main_incubation.cpp:15`, `:97-110`).
  - The longest main-thread block went from 1298 to 383 ms on xcb.
  - It does **not** reduce the total work. The window still appears only after the whole tree exists.
- #1545: KDDockWidgets' QML is precompiled now.
- qmlcachegen runs on every module (`qt_add_qml_module` in `src/ui/CMakeLists.txt:19`, `src/ui/style/CMakeLists.txt:4`, `qt_standard_project_setup(REQUIRES 6.12)` in `CMakeLists.txt:73`). No module opts out. No `.qmllint.ini` exists and AOT statistics are not generated.
- There are no `layer.enabled`, `MultiEffect` or `ShaderEffect` uses in the shell's QML. Every infinite animation is gated on `visible`. No problem there.

## Findings

### SHELL-1: every panel's body is built at startup, whatever the layout shows

- **Where:**
  - `src/ui/Main.qml:6349-9640` (the `KDDW.DockingArea` with 22 `PanelDock`s);
  - `src/ui/Main.qml:404-425` (`defaultLayout()`);
  - `src/app/main_incubation.cpp:97-110` (the window is shown only when incubation is Ready).
- **What happens:**
  - Each `PanelDock` declares its `Panel` and the tool inside it directly. Examples: `AutomationManager {` at `Main.qml:9386`, `TemplateEditor {` at `:9488`, `NodeGraphCanvas {` at `:9523`, `SearchTool {` at `:9362`, `SpellCheckerPanel {` at `:9426`, `QcNotesPanel {` at `:9247`, `HistoryPanel {` at `:9217`.
  - Only Review, Agent and part of Styles and NodeGraph sit behind a `Loader`.
  - The default Editing layout opens Grid, Video, Editor, Audio and, with a project, Explorer. It closes Original, Postprocessor, Reference, Styles and Template (`Main.qml:411-424`). Timing, History, Problems, Search, Automation, Spellchecker, Node graph, Node inspector, Node sources and Log are never added.
  - So about 15 of 22 panel bodies are built and never shown in the default layout. Those bodies are roughly 11,000 lines of QML (`wc -l` of the panel files).
  - It runs once per start and once per new shell window (SHELL-3).
  - What the user sees: a slower start. Because #1602 shows the window only when the tree is complete, the time to the first window is the whole build.
- **Evidence:**
  - Proved:
    - the panel bodies are not in Loaders (the lines above);
    - the window is shown in `MainIncubation::finish()` only (`main_incubation.cpp:97-110`);
    - #1529 measured Loading Main at about 1.1-1.2 s on Linux and named the panels' content as the remainder;
    - #1352's body reports 7-8 s of CPU for the same block in the loaded Windows VM.
  - Inferred:
    - A static brace walk of `Main.qml` and the files it names, skipping `Component`, `sourceComponent`, `delegate` and `lazyContent` subtrees, finds about 12,400 declared objects in the eager tree. About 2,900 of them are project QML components, including 351 `Icon`s and 467 `FocusFrame`s.
    - The walk leaves out Repeater and ListView delegates, Qt Quick Controls internals and KDDW objects, so the real QObject count is higher.
    - The share of the build that the hidden panels take is not measured yet.
- **Impact:** high. It is the largest remaining part of time-to-window, and it repeats for every new window.
- **Measure:**
  - Run `hikari_ui_cold_start_tests`:
    - `theLongestStartBlockIsReported` prints "loading Main took N ms";
    - `menuRowsDrawOnTheirMenusFirstOpen` prints "N objects at start".
  - Take medians of 5 starts under vx11 with an empty QML cache, then repeat on the Windows VM.
  - Attribute time per subtree with the QML profiler, using a local build with QML debugging on. Shipped presets must not enable it (`tests/modules/check_qml_debug.cmake`).
  - Take heaptrack peak and RSS after the first frame.
  - `tests/perf` has no startup benchmark. Only the report-only cold start tests exist.
- **Fix sketch:**
  - A deeper `PanelDock` module. Its interface: `PanelDock { body: Component { … } }`, plus a read-only `bodyItem`, plus a static `minimumBodyHint`.
  - The dock creates the body the first time KDDW opens it, or when a layout restore or a test asks for it. It keeps the body after closing.
  - Main.qml reaches into panel internals by id about 82 times. Examples: `spellTool.` 20, `qcNotesTool.` 10, `nodeGraphTool.` 9, `postprocessorTool.` 8, `searchTool.` 8. These become `dock.bodyItem?.…` or move into the panel.
  - The `Docking.setPanelHeader(…, tool.toolbar)` calls in `Main.qml:9633-9647` move to the body's `Component.onCompleted`.
  - This is a deeper module, not a local change. The seam is the `PanelDock` interface. The panel's wiring moves behind it.
- **Risk:**
  - Tests read closed panels by `objectName`. #1352 required "anything a test reads on a closed window must still answer", so give tests a `Docking.ensureBody(name)` hook.
  - The layout restore must create bodies before KDDW asks their minimum size (`reportMinimumSize`, `Main.qml:9657`).
  - Collides with #1663 (one padding and empty state for every panel), #1657 (plugins become a right-side-bar panel), #1666 (panel icons) and #1595 (dock … menu). Main.qml is shared, so send the coordinator the subtree list first, as #1352 did.
  - No Lua or plugin API change.
- **Rust:** no. The cost is QML object creation, not language.

### SHELL-2: every icon is its own painted item, with its own SVG parse, renderer and texture

- **Where:**
  - `src/ui/icon_theme.h:117-155` (`class TintedSvg : public QQuickPaintedItem`);
  - `src/ui/icon_theme.cpp:363-427` (setters, `rebuild()`, `paint()`);
  - `src/ui/Icon.qml:4-12`;
  - the second path: `src/ui/icon_theme.cpp:251-262` (`render`), `:294-300` (`IconTheme::image`) and `:340-361` (`requestImage`).
- **What happens:**
  - `Icon` is a `TintedSvg`. Its `setIconRole`, `setColor` and `setAccentColor` each call `rebuild()`, which runs `m_renderer = std::make_unique<QSvgRenderer>(icons::tint(svg, m_colour, m_accent))`.
  - That is a byte copy, two `replace` passes and a full SVG parse, per setter, per instance.
  - `Icon.qml` binds `color: enabled ? IconTheme.normal : IconTheme.disabled` and the same for `accentColor`. So:
    - a newly created icon parses its SVG up to 3 times;
    - each `enabled` flip parses it twice;
    - a theme change parses every live icon twice.
  - Each instance keeps its own parsed SVG document, a QImage backing store and its own scene-graph texture. QQuickPaintedItem paints during the sync, while the GUI thread waits.
  - 624 icon uses across 105 QML files. 351 are in the eager startup tree. 148 `IconToolButton`s are eager.
  - Menus use the second path, `IconTheme.image()` and the `image://` provider. Qt's pixmap cache shares those by URL.
  - What the user sees: slower start and theme switches. When a toolbar's enabled state flips, every icon in it re-parses. There are many small separate draw calls.
- **Evidence:**
  - Proved:
    - the setters call `rebuild()` (`icon_theme.cpp:370-404`);
    - `rebuild()` constructs a new `QSvgRenderer` (`:406-414`);
    - `TintedSvg` is a `QQuickPaintedItem`;
    - the counts above come from `rg`.
  - Inferred:
    - Whether creation costs 1 or 3 parses depends on the order the bindings are applied. If the role arrives first, the first two parses use the wrong colours.
    - Each painted item has its own texture and is drawn in its own batch, while small `Image`s go into the shared atlas.
    - Memory per icon is the parsed SVG document plus `w × h × dpr² × 4` bytes of QImage plus the same again in GPU memory. That is 1 KiB at 16 px and 1×, and 4 KiB at 2×.
- **Impact:** high. It touches every panel and toolbar, at startup and on every theme or enabled change.
- **Measure:**
  - Count `QSvgRenderer` constructions during start, with a breakpoint or a counter in a local build.
  - Time `incubateFor` slices before and after.
  - Count batches with `QSG_RENDERER_DEBUG=render` on the default layout.
  - Time a theme switch (Settings › Appearance) with the QML profiler.
  - No benchmark covers it.
- **Fix sketch:**
  - Make `IconTheme` the deep module.
  - It keeps one rasterised image per (role, colour, accent, pixel size, dpr, mirrored), held in a bounded LRU. Its `QSGTexture`s come from the window's atlas.
  - `Icon` becomes a `QQuickItem` with a `QSGImageNode` from that cache. A simpler first step: an `Image` whose `source` is `IconTheme.image(...)`, the path menus already use.
  - Colour setters must not parse. They only change the cache key.
  - This is a deeper module. The seam is `IconTheme`'s cache. The `TintedSvg` interface (`iconRole`, `color`, `accentColor`, `mirrored`) stays.
- **Risk:**
  - Pixel output must match. Compare screenshots with the existing UI screenshot tests.
  - Plugin icon themes (`installTheme`, #1222) and `icons::generation()` must still invalidate the cache.
  - Collides with #1579 (dedicated 32 px drawings) and #1666 (plugin panel icons). Plugin API v1 is not affected.
- **Rust:** later. resvg could replace QtSvg for rasterising once the cache exists. Its output is pixels, not bytes, so the oracle is a pixel tolerance. The cache gives the win, not the language.

### SHELL-3: a new shell window is built in one synchronous block

- **Where:** `src/app/application.cpp:7569-7570` (`QQmlComponent component(&engine, "Hikari.Ui", "Main"); … component.createWithInitialProperties(qmlProperties(id))`).
- **What happens:**
  - Every later window, such as a new window or a tab moved to a new window, creates a whole `Main.qml` synchronously. That includes all of SHELL-1's panels and SHELL-13's dialogs.
  - #1602 says so itself: "Later shell windows are still created synchronously".
  - It runs per new window. What the user sees: the app freezes before the new window appears. The hang watchdog may report it.
- **Evidence:**
  - Proved: the call above, and the PR text.
  - Inferred: the block is close to "Loading Main" (about 1.1 s on fast Linux) minus type compilation, which is already cached.
- **Impact:** medium-high. It is a visible freeze on a common action.
- **Measure:** time `createShellWindow` with a heartbeat like `cold_start_tests`' `Heartbeat`, opening a second window after start. Read the watchdog's freeze record.
- **Fix sketch:** reuse `MainIncubation` for later windows (a local change), then SHELL-1 shrinks what is built.
- **Risk:** callers expect a window pointer back at once, so `createShellWindow` becomes asynchronous. Tab moves and `SessionWindows` need a "window ready" callback.
- **Rust:** no.

### SHELL-4: the hidden History panel rebuilds its whole list on every editor refresh

- **Where:**
  - `src/ui/HistoryPanel.qml:66-68`, `:83` (`model: history.editor.historySteps`);
  - `src/ui/line_editor_controller.h:64`, `:159` (`void selectionChanged() { emit changed(); }`);
  - `src/ui/line_editor_controller.cpp:2307-2320`;
  - `src/app/application.cpp:2793-2876` (`refreshViews`).
- **What happens:**
  - `LineEditorController` has 63 properties on one `changed` signal (`rg -c 'NOTIFY changed'`).
  - `historySteps()` builds a `QVariantList` of one `QVariantMap` per step. There are up to 500 steps (`edit_session.h:89`, `kHistoryCapacity = 500`).
  - HistoryPanel reads it 3 times per `changed`: twice for `.length` and once as the model. A JS array model makes the ListView drop and recreate its delegates.
  - The panel exists at startup (SHELL-1) and is not in the default layout, but bindings run whether or not it is visible.
  - It runs on every `refreshViews()`, which calls `editor().selectionChanged()`, and on every `LineEditorController::refresh()` and `commit()`. That is each commit, tab switch and document change.
  - What the user sees: extra work per edit that grows with undo depth, while the panel is not even shown.
- **Evidence:**
  - Proved: the binding, the NOTIFY and the emit sites.
  - Inferred:
    - The cost per refresh is about `3 × steps × (QVariantMap of 2 keys → JS object)`, plus delegate recreation for the visible rows.
    - The same `changed` also re-runs every other editor binding. For example, `styleNames()` decodes every style and runs a collator sort per read (`line_editor_controller.cpp:2516-2527`, read by `LineInspector.qml`). The EDITOR area should own that part.
- **Impact:** medium. It runs per edit and scales with history.
- **Measure:**
  - Open a large fixture and make 500 edits so history is full.
  - Then time 100 Grid selection changes with the QML profiler. Compare History closed, History open, and HistoryPanel removed.
  - Not covered in `tests/perf`.
- **Fix sketch:**
  - Locally: a `HistoryModel : QAbstractListModel` that inserts and removes rows from the session's history, and an `editor.historyCount` property.
  - Deeper: split `changed` into a few signals by concern (fields, timing, lists, history). Also gate the panel on SHELL-1's lazy body.
- **Risk:** keep `historyCursor` highlighting and the review AI-step marks (`HistoryPanel.qml:95-97`). No Lua API impact.
- **Rust:** no.

### SHELL-5: the saved layout is applied only after the first frame

- **Where:**
  - `src/ui/Main.qml:9651-9676` (`settleArrangement()` from `onFrameSwapped`);
  - `src/ui/workspace_layout.cpp:1077-1079` (`captureDefault`), `:1112-1172` (`restoreSaved`, `restoreSavedFile`);
  - `src/app/composition.cpp:385-404` (the `startupMs` fact is taken at the first `frameSwapped`).
- **What happens:**
  - The window first lays out and draws the default arrangement (`defaultLayout()` from `Component.onCompleted`).
  - On the first frame, `settleArrangement()` does the following, all on the GUI thread:
    - `captureDefault()` serialises the layout;
    - `restoreSaved()` reads `layout.json` from disk;
    - `restorePayload()` parses it and calls KDDW `restoreLayout`;
    - it calls `serialiseWindow()` twice more (`m_lastSaved`, `mainWindowPosition`).
  - A user with a saved layout gets two full layout passes and two paints, and the panels visibly jump.
  - The analytics `startupMs` stops at the first frame, so it does not include the restore.
  - It runs once per start and once per window.
- **Evidence:**
  - Proved: the call order above.
  - Inferred: how long the second pass takes. #1602 explains why the restore must wait for the show: KDDW's `deserializeWindowGeometry` calls `setVisible`.
- **Impact:** medium. It is a visible jump and a later usable window for everyone with a saved layout, which is almost every returning user.
- **Measure:**
  - With a saved `layout.json` that differs from Editing, record frames from the show until `arrangementSettled` and count frames with layout changes.
  - Time `settleArrangement()` with `QElapsedTimer` logging in a local build.
  - Compare with `startupMs`.
- **Fix sketch:**
  - Restore while `building` is still true, right after `complete` but before `setVisible(true)`. Strip or ignore the main window's `isVisible` in the payload, since `rewritten()` already edits it (`workspace_layout.cpp`).
  - Failing that, keep the window content hidden until the restore is done.
  - Also stop the analytics clock at `arrangementSettled`, not at the first frame.
  - This is a local change in `WorkspaceLayoutController` plus the incubation hook.
- **Risk:**
  - Wayland and floating windows need real sizes. `fitFloatingLayouts()` runs after the restore for that reason.
  - Collides with #1661 (Wayland panel drag) and #1656 (Layout menu).
- **Rust:** no.

### SHELL-6: the layout autosave re-serialises every 5 seconds while idle

- **Where:**
  - `src/ui/Main.qml:9677-9681` (`Timer { interval: 5000; running: true; repeat: true; onTriggered: root.workspaceLayout.save() }`);
  - `src/ui/workspace_layout.cpp:1174-1185`, `:1063-1068`, `:1325-1328`, and `rewritten()` at about `:225-250`.
- **What happens:**
  - Every 5 s, per shell window, `save()` calls `tabPayload()`, which calls `serialiseWindow()`:
    - KDDW `LayoutSaver::serializeLayout()` builds the JSON;
    - `ShellWindowNames::toStored` → `rewritten()` parses it back (`QJsonDocument::fromJson`), renames it recursively and serialises it again.
  - Only then does `writable()` compare it with `m_lastSaved` and skip the write.
  - So an idle app does three JSON passes over the whole layout every 5 s on the GUI thread, forever.
  - What the user sees: idle CPU wakeups and battery use. It is small but constant, and grows with windows and floating panels.
- **Evidence:**
  - Proved: the timer and the call chain.
  - Inferred: the cost per tick is `O(size of layout JSON)`, about three times over. Not measured.
- **Impact:** medium on laptops, low otherwise.
- **Measure:** run the app idle for 10 minutes with `perf stat -e task-clock` or `powertop`, then repeat with the timer removed in a local build. Count wakeups per minute.
- **Fix sketch:** save on change, not on a clock. Start a debounce timer from KDDW's layout-change signals and from `Docking` events (`LayoutMinimumKeeper` already settles on them), plus the existing quit save. Keep the 5 s timer only as a fallback while a change is pending.
- **Risk:** don't lose a layout on a crash. The debounce must stay short.
- **Rust:** no. A Rust JSON rename would still run every 5 s.

### SHELL-7: the shell's own objects are `var`, so qmlcachegen can't compile most of Main.qml's bindings

- **Where:**
  - `src/ui/Main.qml:51-99` (`required property var app`, `automation`, `updates`, `whatsNew` and about 30 others);
  - `src/app/application.cpp:7880-7900` (`qmlProperties`);
  - `src/ui/Main.qml:1` (no `pragma ComponentBehavior: Bound`).
- **What happens:**
  - `Application` lives in `hikari_composition`, above `hikari_ui`, so Main.qml can't name its type and declares it `var`.
  - Main.qml has 577 `root.app.` reads. The whole QML tree has 1,300 `property var` declarations against 2,881 typed ones.
  - Only 117 of 316 QML files use `ComponentBehavior: Bound`. Main.qml does not.
  - qmlcachegen can't compile a binding to C++ when it reads through `var` or needs an outer-context lookup, so those bindings run in the QML engine's interpreter or JIT. Each `root.app.x` is a dynamic lookup.
  - Many `app` reads return a `QVariantList` or `QVariantMap` that is converted to JS on every read (see SHELL-8).
  - It runs at every binding evaluation, at creation and on every notify.
- **Evidence:**
  - Proved: the declarations and counts.
  - Inferred: the share of bindings and functions that compiled. No AOT statistics are generated today.
- **Impact:** medium. It raises the cost of every binding in the largest file and of SHELL-1's build.
- **Measure:**
  - Configure a scratch build with `QT_QML_GENERATE_AOTSTATS=ON` and build the `all_aotstats` target. That gives the per-file share of compiled bindings and functions.
  - Or run `qmllint --compiler warning` on Main.qml.
  - Then time "loading Main" before and after a typing change.
- **Fix sketch:**
  - Add a seam: an abstract `ShellHost` QObject interface declared in `hikari_ui`, with typed properties and invokables for what the shell reads. `Application` provides an adapter for it.
  - Type the other `var`s with their existing `QML_ELEMENT` classes where they exist.
  - Add `pragma ComponentBehavior: Bound` to Main.qml.
  - Later, try `qmltc` (Qt's QML type compiler) for the static Main tree.
  - This is a deeper module, because the interface concentrates the shell's reads.
- **Risk:** a large and mechanical Main.qml diff that collides with every open Main.qml card. Do it file by file, behind the aotstats numbers. No plugin API change.
- **Rust:** no, but the same `ShellHost` interface is the seam cxx-qt would implement later (#1311 Q788: QML stays QML).

### SHELL-8: the tab list is rebuilt as maps on every commit, and read many times

- **Where:**
  - `src/app/application_tabs.cpp:107-136` (`windowTabs`);
  - `src/app/include/hikari/app/application.h:1170`, `:1177`;
  - `src/app/application.cpp:2876` (`emit tabsChanged()` at the end of `refreshViews`);
  - `src/ui/DocumentTabBar.qml:112-160`;
  - `src/ui/Main.qml:10015-10018` (`currentTab()`) and `:11776-11777`.
- **What happens:**
  - `tabs` is a `QVariantList` of one 10-key `QVariantMap` per tab, rebuilt on every read. Each map includes a `QFileInfo(...).fileName()` for the video.
  - `refreshViews()` emits `tabsChanged` on every commit.
  - Then, per shell window:
    - `DocumentTabBar.syncTabs()` calls `windowTabs` again, runs an O(n²) id match in JS and calls `tabModel.set` on every row. Each `set` updates every role of the delegate.
    - The hidden `FontsFromSubtitlesDialog` reads `root.app.tabs` three times in two bindings (`Main.qml:11776-11777`).
    - `currentTab()` is called from 15 places in Main.qml, and each call rebuilds the full list.
  - It runs per commit, per window.
  - What the user sees: small extra work per edit. It grows with open tabs and windows.
- **Evidence:**
  - Proved: the emit in `refreshViews`, the builder, and the consumers.
  - Inferred: the cost per commit is `windows × (reads × tabs × 10 keys)` of variant-to-JS conversion. Small for under 10 tabs.
- **Impact:** medium-low.
- **Measure:** with 20 tabs open, profile 100 commits in the QML profiler and count `windowTabs` calls. Not covered in `tests/perf`.
- **Fix sketch:**
  - A `TabsModel : QAbstractListModel` per window, with `dataChanged` on only the tab that changed, plus `currentTabId` and `currentTitle` properties.
  - Emit `tabsChanged` only when the tab set, order, labels or modified state change, not on every `refreshViews`.
  - This is a deeper module. The seam is the tabs model, and the label and dirty logic moves behind it.
- **Risk:** tab drag relies on ListModel moves keeping the pointer grab (`DocumentTabBar.qml:101`). The new model must move rows too.
- **Rust:** no.

### SHELL-9: the Explorer loads folders on the GUI thread, quadratic in folder size, even when its panel is closed

- **Where:**
  - `src/ui/Main.qml:206-221` (a window-level `ExplorerModel { folder: root.projectRoot }`);
  - `src/ui/explorer_model.cpp:108-118`, `:327-341`, `:343-360`.
- **What happens:**
  - `setFolder` → `reload()` → `load(*m_tree)` runs `QDir::entryInfoList` on the GUI thread.
  - For each entry, it runs `std::ranges::find_if(folder.children, … c->name == name)`, which is O(n²) per folder.
  - The same runs for every expanded folder and on watcher-triggered rescans.
  - The model is created with Main, whether or not the Explorer panel is open, so a project opened at start pays this before or around the first frame.
  - The full-tree file scan (`scanFiles`) is already on a `std::jthread`. Only the tree view's per-folder loads are not.
  - It runs per project open, per folder expand, and per folder change on disk.
  - What the user sees: a hang when the project root, or an expanded folder, holds thousands of files, such as image sequences or frame dumps.
- **Evidence:**
  - Proved: the GUI-thread call and the linear lookup.
  - Inferred: the time is `n²/2` string compares plus `n` stats, for `n` entries in one folder.
- **Impact:** medium. Rare, but a freeze when it hits.
- **Measure:** set the project root to a folder with 20,000 files and time `setFolder` and the first expand with the heartbeat. Not covered.
- **Fix sketch:**
  - Index children by name (a `QHash`) for the reuse lookup.
  - Run `entryInfoList` on the scan thread and post the nodes back.
  - Create the model with the Explorer panel's body (SHELL-1).
  - Local changes.
- **Risk:** keep expansion state and `currentPath` across reloads.
- **Rust:** later. A Qt-free folder walker is easy to port and test, but the gain is threading, not language.

### SHELL-10: on Linux, the theme reads the colour-scheme portal with a blocking D-Bus call at startup

- **Where:** `src/ui/theme.cpp:654-659`; `src/ui/portal_colour_scheme.cpp:21`, `:53-58`.
- **What happens:**
  - The theme hub is created early in start, before the QML engine. On xcb and Wayland it constructs `PortalColourScheme`, which calls `m_bus.call(request(), QDBus::Block, kReadTimeoutMs)`.
  - The timeout is 1000 ms. Old portals without `ReadOne` get a second call.
  - It does this even when the user's theme doesn't follow the system.
  - It runs once per start.
  - What the user sees: up to 1-2 s added to start when `xdg-desktop-portal` must be activated or is slow. That is common right after login and on minimal Wayland desktops, where Qt reports `Unknown`.
- **Evidence:**
  - Proved: the blocking call and the timeout.
  - Inferred: how often it is slow. The fast path is a local D-Bus round trip.
- **Impact:** medium on affected Linux desktops, none elsewhere.
- **Measure:** start with the portal stopped (`systemctl --user stop xdg-desktop-portal`) and time `runWindow` to the first frame. Then check `startupMs` in analytics by platform.
- **Fix sketch:**
  - Use only the existing `asyncCall` path (`portal_colour_scheme.cpp:68`).
  - Start from the last scheme saved on disk, the way `keepStartupLook` already does on Windows (`src/app/startup_look.cpp`).
  - Skip the portal when the theme setting is not "follow system".
  - Local change.
- **Risk:** a wrong first frame if the scheme changed while the app was closed. It is corrected when the async reply arrives.
- **Rust:** no.

### SHELL-11: Settings builds every page on first open, and each change copies and re-commits all settings

- **Where:**
  - `src/ui/Main.qml:11546-11572` (`settingsLoader`);
  - `src/ui/SettingsDialog.qml:202-206` (`pageShown`), `:296-300` (`put`), `:358-368` (`reloadValues`), `:620-641` (`SettingsPage`), `:2593` (`SettingsAiPage`);
  - `src/app/application.cpp:8332-8390` (`applySettings`).
- **What happens:**
  - With no search, `pageShown()` returns true for every page. The dialog is one long column, so the first open creates and lays out every page. That includes `SettingsAiPage` (3,075 lines) and the 3,108-line dialog itself.
  - Each control change runs `put()`:
    - `Object.assign({}, values)` copies all settings;
    - `app.applySettings(values, false)` converts the whole map to `QVariantMap`;
    - it walks the appearance settings, runs `commitOptionsDialog` over everything, and calls `m_hotkeys->commitOptions()`.
  - The settings store then fires `reloadValues`. That calls `currentSettings()` (a full map back to JS) and `JSON.stringify` on both maps to compare them.
  - `root.lazy()` never sets `active = false`, so the dialog's tree stays in memory for the rest of the session.
  - It runs per first open, and per checkbox, field edit or choice.
  - What the user sees: a slow first open and a small lag on each toggle.
- **Evidence:**
  - Proved: the code paths.
  - Inferred: the timings. The work per change is `O(all settings)` several times over.
- **Impact:** low-medium.
- **Measure:** time the first open of Settings › General and of a deep link to AI. Time 50 checkbox toggles with the QML profiler. Not covered.
- **Fix sketch:**
  - A `Loader` per page that is active while the page is near the viewport, or found by a search. The catalogue already knows pages and sections.
  - `put()` calls a C++ `setSetting(id, value)` that commits only that key.
  - `reloadValues` compares only the changed keys.
  - Release the dialog a while after it closes.
  - The first two are local changes. A typed settings model would be the deeper module.
- **Risk:**
  - Search and `land(setting)` scroll to rows that must exist, so a deep link creates its page first.
  - Collides with #1658 (Settings sidebar) and #1576 (Shortcuts groups).
- **Rust:** no.

### SHELL-12: Quick Open and the command palette allocate per item per keystroke and reset the model

- **Where:** `src/ui/quick_pick_model.cpp:60-115` (`fuzzyMatch`), `:235-242` (`setFilter`), `:284-336` (`rebuild`).
- **What happens:**
  - Each keystroke runs `rebuild()` over every item.
  - Per item, it:
    - case-folds the query again;
    - allocates `std::vector<QChar> t(m)` and `std::vector<int> bonus(m)`;
    - allocates two `n × m` `std::vector<std::vector<int>>` tables (`2n + 2` heap blocks);
    - may run the same DP again on the description and the detail.
  - Then `beginResetModel()`/`endResetModel()` recreate the visible delegates.
  - It runs per keystroke × items. Items are about all commands, or every file of a project in Quick Open.
  - What the user sees: typing lags in big projects.
- **Evidence:**
  - Proved: the allocations and the reset.
  - Inferred: the cost is `items × (2n + 4)` allocations plus `items × n × m` DP cells per keystroke.
- **Impact:** low, medium for projects with tens of thousands of files.
- **Measure:** add a `tests/perf/ui_perf.cpp` case, `ui.quick_pick.filter.20k_items`, that sets 20,000 file items and types a 6-letter query one key at a time, with p95 per keystroke.
- **Fix sketch:**
  - One reusable flat score buffer.
  - A cheap subsequence check before the DP.
  - Fold the query once.
  - When the new query extends the old one, filter only the previous hits.
  - Replace the reset with row inserts and removes, or `layoutChanged`.
  - A local change behind the same interface.
- **Risk:** the ranking must stay the same. The existing `quick_pick` tests are the oracle.
- **Rust:** later. `fuzzyMatch` is a pure, Qt-free-able function with a score and positions you can check exactly, so it is a good small cxx candidate, but the allocation fix gives the speed.

### SHELL-13: eager dialogs, popups and context-menu rows, and lazy ones that are never released

- **Where:**
  - In `src/ui/Main.qml`:
    - `PluginManagerDialog` `:10175`, `AutomationDialog` `:10473`, `ScriptResolutionDialog` `:10487`, `VideoFullscreen` `:10642`;
    - two inline `DialogWindow`s at `:10769` and `:10892`;
    - `CrashReportWindow` `:11229`, `FontPicker` `:11757`, `FontCatalogWindow` `:11764`, `FontsFromSubtitlesDialog` `:11771`, `ColourPopover` `:11780`, `MessageBox` `:11891`, `VideoContextMenu` `:6562`;
  - `src/ui/DialogWindow.qml:22` (`default property alias content: body.data`, an eager body);
  - `src/ui/Main.qml:11316-11319` (`lazy()` never deactivates).
- **What happens:**
  - These are created with Main. Several are `Window`s with a full content tree.
  - About 107 `ShellMenuItem`s sit outside the title-bar menus. Some are lazy since #1529, but the rest are eager.
  - `PluginManagerDialog` binds JS-array ListView models (`shown`, `found`, `PluginManagerDialog.qml:41-62`). When marketplace listings arrive after start, it recomputes the filters and recreates delegates while the dialog is hidden.
  - Every `root.lazy(loader)` dialog stays alive after it closes. That includes Getting started (1,366 lines) and Settings.
  - It runs at every start and new window. The retained memory stays for the session.
- **Evidence:**
  - Proved: the declarations, and #1529's measurement of about 40 ms together for the eager windows.
  - Inferred: the RSS held by them and by released-never loaders. Not measured.
- **Impact:** low for speed (measured). Unknown for memory.
- **Measure:** heaptrack after start, and again after opening and closing Settings, Getting started and Plugins. Compare `findChildren<QObject *>()` counts.
- **Fix sketch:**
  - Generalise `LazyMessageBox` into a `LazyWindow { component; keepFor: ms }` that creates on open and destroys some time after close.
  - Move the eager windows behind it.
  - Make the plugin lists C++ models.
  - A local pattern, applied file by file.
- **Risk:**
  - Tests and `FontWindows.catalogWindow` hold references (`Main.qml:11769`, `:11778`).
  - #1657 moves the plugin manager into a side-bar panel anyway, so do that one there.
- **Rust:** no.

### SHELL-14: every control carries its focus frame and hover overlays from creation

- **Where:** `src/ui/style/Button.qml:23-44`, `src/ui/style/FocusFrame.qml`, `src/ui/style/StateOverlay.qml`.
- **What happens:**
  - Each styled control builds a background `Rectangle`, a hover `Rectangle`, a `FocusFrame`, and often a `StateOverlay`. Each carries 3-6 bindings and is invisible almost all the time.
  - The eager tree has 467 `FocusFrame`s and 220 `StateOverlay`s (static count).
  - It runs per control creation.
- **Evidence:** proved by the style files and the static count. The cost per object is not measured.
- **Impact:** low. It is a few percent of the object count, not a hot path.
- **Measure:** the object count from `cold_start_tests`, before and after.
- **Fix sketch:** one focus indicator per window that follows `activeFocusItem` when `visualFocus` is set, the way Qt's macOS style does. Hover overlays as `Rectangle.color` changes on the background instead of a second item.
- **Risk:** focus-ring screenshots and accessibility tests.
- **Rust:** no.

### SHELL-15: app-wide event filters run on every event in the process

- **Where:**
  - `src/ui/key_router.cpp:79`, `:262-280`;
  - `src/ui/wheel_scroll.cpp:56`, `:65-75`;
  - `src/ui/window_frame.cpp:341`, `:421-430`;
  - `src/ui/menu_key.cpp:76`, `:93-97`;
  - `src/ui/docking.cpp:399`, `:485`;
  - `src/ui/theme.cpp:666`, `src/ui/settings_catalogue.cpp:398`, `src/ui/whats_new_content.cpp:72`, `src/ui/video_fullscreen_controller.cpp:421`.
- **What happens:**
  - Ten filters are installed on `QCoreApplication`. `KeyRouter`, `WheelScroll` and `MainWindowFrame` install one each per shell window.
  - Every event to every object passes through all of them: timers, meta-calls, paints and input. Most return after a type check, but `MenuKeyFilter` runs `qobject_cast<QQuickWindow *>` before checking the type.
  - On each mouse move, `KeyRouter` maps the point into each of 22 panels (`panelAt`).
  - It runs per event, and per mouse move.
- **Evidence:** proved by the installs and early exits. Inferred to be small.
- **Impact:** low.
- **Measure:** `perf record` during fast pointer movement over the main window, then look at `QCoreApplicationPrivate::sendThroughApplicationEventFilters`.
- **Fix sketch:**
  - Install on the shell windows, not the application, where the filter only needs window events.
  - Check `event->type()` before any cast.
  - Use one router per process, not per window.
  - Local changes.
- **Risk:** `ShortcutOverride` is delivered to items, which is why some filters are app-wide. Keep those.
- **Rust:** no.

## Area map

| Module | Files | Read |
|---|---|---|
| `src/ui` QML, shell and framework | 296 QML | Read: Main.qml (structure, startup, panels, dialogs, menus, timers), DialogWindow, LazyMessageBox, ShellMenu, ShellMenuItem, MenuContent, Icon, IconButton, HomePage, SettingsDialog (structure), PluginManagerDialog (models), FontPicker (head), HistoryPanel, DocumentTabBar, ShiftTimesPanel, TimingPostprocessorPanel. Counted by script: Loaders, Repeaters, timers, animations, icon uses, `var` properties. |
| `src/ui/style` | 25 (20 QML, 2 C++) | Read Button, FocusFrame, StateOverlay, BusyIndicator. Not read: `style_colours.cpp`, `text_menus.cpp`. |
| `src/ui` C++, shell and framework | about 30 of 81 `.cpp` | Read: `docking.cpp` (filters, engine config), `panel_dock.cpp`, `workspace_layout.cpp` (save, restore, rename, focus), `icon_theme.cpp`, `theme.cpp` (hub, filter), `portal_colour_scheme.cpp`, `key_router.cpp`, `wheel_scroll.cpp`, `window_frame.cpp` (filter), `menu_key.cpp`, `settings_catalogue.cpp` (filter), `whats_new_content.cpp`, `quick_pick_model.cpp`, `explorer_model.cpp`, `status_bar_controller.cpp`, `screen_sampler.cpp` (portal route), `line_editor_controller` (historySteps, styleNames, changed). |
| `src/ui/icons` | 540 (539 SVG + manifest) | Size and count only (2.3 MB). |
| `src/ui/themes`, `whats-new`, `wayland`, `plugin_api`, `hyphenation`, `shaders` | 5, 2, 2, 3, 2, 2 | Build wiring only. The shaders belong to VIDEO. |
| `src/app` startup | 4 files | `main.cpp`, `main_incubation.cpp`, `composition.cpp` (`runWindow`), `startup_look.cpp`. |
| `src/app` shell wiring | 3 files, in part | `application.cpp` (`qmlProperties`, `createShellWindow`, `refreshViews`, `homeRecent`, `applySettings`), `application_tabs.cpp`, `project_windows.cpp` (`recentPathMissing`). |
| Build | 4 files | `CMakeLists.txt`, `src/ui/CMakeLists.txt`, `src/ui/style/CMakeLists.txt`, `cmake/HikariCommandLines.cmake`. |

### Only skimmed or not read

- Skimmed: `SideBar.qml`/`WindowSideBar`, `side_bar_model.cpp`, `TitleBarMenus.qml`, `MainTitleBar.qml`, `ToastStack.qml`, `QuickOpen.qml`, `QuickPick.qml`, `WhatsNewDialog.qml`, `GettingStartedDialog.qml` (size only), `AppearancePage.qml`, `SettingsAiPage.qml` (timers and animations only), `font_faces.cpp`, `font_family_filter.h`.
- Not read: `title_bars.cpp`, `window_decorations.cpp`, `window_frame_win.cpp`, `window_frame_native.h`, `dialog_placement.cpp`, `shown_objects.cpp`, `settings_store.cpp`, `settings_files.cpp`, `user_guide.cpp`, `command_names.cpp`, `style_colours.cpp`, `text_menus.cpp`, `SessionWindows.qml`, `MainWindowEdges.qml`.
- Out of area: the Grid, video, audio, automation, node, template and agent internals.

### Startup path, QML side

1. `main` → `run` → `runWindow` (`composition.cpp:229`): `QGuiApplication` is created, then folders and single-instance setup run.
2. `Application(options)` is constructed. Its internals belong to the APP area.
3. `theme::chooseControlsStyle()` creates the theme hub, which makes the blocking portal read (SHELL-10).
4. `QQmlApplicationEngine` is created and the image providers are attached.
5. `MainIncubation::start()` loads `qrc:/qt/qml/Hikari/Ui/Main.qml` asynchronously, then incubates it in 8 ms slices on a 0 ms timer while the window stays hidden. The whole eager tree is built here (SHELL-1, 2, 7, 13, 14).
6. `finish()` runs the `complete` hook, sets `building = false` and calls `setVisible(true)`.
7. The first `frameSwapped` records analytics `startupMs`, then `settleArrangement()` restores the saved layout (SHELL-5).
8. `whenFirstShown` runs automation autoload. The update check, What's new and marketplace start on a 0 ms timer.

## Top 5

1. SHELL-1: every panel body (about 15 hidden in the default layout, about 11k lines of QML) is built before the window shows. Loading Main is still about 1.1 s on fast Linux.
2. SHELL-2: each of 624 icon uses is a QQuickPaintedItem with its own SVG parse (up to 3 at creation, 2 per enabled flip), renderer and texture.
3. SHELL-3: a new shell window builds the whole Main tree in one synchronous block.
4. SHELL-4: the hidden History panel rebuilds up to 500 steps 3× and resets its list on every editor refresh.
5. SHELL-5: the saved layout is restored only after the first frame. That means a second layout pass, a visible jump, and a `startupMs` that leaves it out.

## Rust verdict for the area

Mostly no. The shell's costs are object counts, eager creation, binding fan-out, var typing and polling. None of them is language-bound, and #1311 Q788 keeps QML as QML.
- Later, behind a cxx seam, two small Qt-free pieces fit #1311's rules:
  - `fuzzyMatch`: a pure function with an exact score-and-positions oracle.
  - SVG rasterising through resvg, once SHELL-2's icon cache exists. The oracle is a pixel tolerance, not bytes.
- The `ShellHost` interface from SHELL-7 is the seam a cxx-qt port of `Application` would implement.
- Nothing in this area should move before SHELL-1, 2 and 7 land.

## Design: shallow modules whose cost spreads to callers

- **`PanelDock`** is a shallow wrapper today. Every panel's body, wiring and toolbar registration lives in Main.qml.
  - Deepen it: `PanelDock { body: Component }`, `bodyItem`, `minimumBodyHint`. Creation, header registration and the "closed panel does no work" rule move behind it.
  - One fix then covers SHELL-1, SHELL-4's gating and part of SHELL-9.
- **`IconTheme`/`Icon`** splits tinting and rasterising across every instance.
  - Deepen it into a keyed, bounded raster and texture cache. `Icon` becomes a thin view.
  - That fixes SHELL-2 in one place and gives plugin icon themes one invalidation point.
- **`Application` as seen from QML** is a `var` with about 580 call sites in Main.qml and per-read `QVariantList` builders (`tabs`, `homeRecent`, `projectName(...)` with revision counters).
  - A typed `ShellHost` interface plus small list models (`TabsModel`, `HistoryModel`) concentrates SHELL-7 and SHELL-8. Callers bind to typed properties and row signals instead of rebuilding lists.
- **`LineEditorController.changed`** is one notify for 63 properties, so every reader pays for every change. Splitting it by concern is the EDITOR area's call. The shell side needs only `historyCount` and `HistoryModel`.

## Open cards checked for collisions

- beta.8: #1657, #1663, #1666, #1579, #1658, #1576, #1656, #1661, #1595, #1662, #1664.
- beta.9: #1668 (accounts: settings sync touches `applySettings`; no direct overlap).
