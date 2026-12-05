# QMLKIT: performance and memory audit (beta.7, #1671)

Source: origin/main at c0a3032e0, read-only. Paths are relative to it.

Scope: the 185 QML files in `gaps/QMLKIT.txt`. They cover the component kit and style controls, the docking QML, menus, Home cards, Fullscreen, and the remaining dialogs, panels and popups. SHELL.md is not repeated here:
- SHELL-1 covers eager panel bodies.
- SHELL-2 covers the cost of one `Icon`.
- SHELL-7 covers `var` and qmlsc in general.
- SHELL-11 covers Settings building every page.
- SHELL-13 covers eager dialogs and lazy loaders that never release.
- SHELL-14 covers `FocusFrame` and `StateOverlay`.

The findings below are what those leave out: per-instance costs inside the kit, and work inside the dialogs and panels themselves.

Instance counts come from `rg -c '^\s*(\w+\.)?<Control>\s*\{'` over `src/ui/**/*.qml`. They count declarations. A declaration inside a Repeater or delegate counts once, so real instance counts are higher.

| Control | Declarations | Files |
|---|---|---|
| ShellMenuItem | 540 | (286 in Main.qml) |
| IconToolButton | 216 | |
| IconTextButton | 152 | 54 |
| TextField | 131 | 70 |
| CheckBox | 129 | 52 |
| PrimaryButton | 100 | 78 |
| SettingsRow | 90 | 4 (all Settings pages) |
| ComboBox | 80 | 46 |
| SegmentedButtons | 40 | 27 |
| LinkButton | 38 | 14 |
| SpinBox | 36 | 20 |
| FileChooser | 34 | 16 (15 in Main.qml) |
| Popover (uses PopoverBackground) | 23 | |
| SettingsSection | 23 | 4 |
| TextArea | 21 | 16 |
| InlineBar | 20 | 7 |
| FocusRing | 19 | 16 |
| DangerButton | 14 | 13 |
| MenuRadioItem | 13 | 3 |
| Keycap | 12 | 5 |
| FormSection | 11 | 5 |
| RadioButton | 11 | 6 |
| TabButton | 10 | 6 |
| FilterChip | 8 | 2 |
| FontFamilyBox | 5 | 5 |

KDDW loads the Dock* files from `docking.cpp:181-197`: one `DockGroup` with a `DockTitleBar` and a `DockTabBar` per dock group, one `DockSeparator` per splitter, and one `DockFloatingWindow` per floating window. `IconTabButton` and `IconDialogHeader` have no users (`rg` finds only `src/ui/CMakeLists.txt:100`).

## Findings

### QMLKIT-1: the Style manager renders its preview with libass on the GUI thread on every keystroke, every hovered font and every resize step

- **Where:**
  - `src/ui/StyleManager.qml:700-709` (`updatePreview`), `:631-639` (`edited`), `:1734` (`onWidthChanged: manager.updatePreview()`), `:1892` (preview text `onTextChanged`), `:1928-1931` (font box `onTextChanged`, `onBrowsedFamilyChanged`);
  - `src/ui/FontFamilyBox.qml:14` (`browsedFamily`), `:174` (`onHoveredChanged: if (hovered) popup.highlight(index)`);
  - `src/app/style_manager_controller.cpp:991-1011` (`renderPreview`), `:1066-1094` (`renderStylePreview`), `:1096-1150` (`renderStyleOnFrame`).
- **What happens:**
  - `updatePreview()` calls `editor.values()`, then `styles.renderPreview(...)` synchronously. That builds an ASS script, runs `renderer.prepare` (`ass_read_memory`) and renders one frame through libass.
  - Without video, the controller paints a checkerboard pixel by pixel into a new `QImage` (`:1078-1085`).
  - With video, `renderStyleOnFrame` copies the whole video frame into a new `QImage`, darkening each channel with `(from * 4 + 2) / 5` (`:1106-1115`). It composites the overlay, then draws a crop into a third `QImage` with `QPainter`.
  - `++m_previewKey` changes the `image://stylepreview/` URL. The `Image` has `cache: false`, so each render is a new texture upload.
  - Triggers:
    - each of 13 field handlers (`edited()` 11×, plus the colour hooks);
    - each keystroke in the sample text;
    - each `width` change of the preview, which is every step of a window resize;
    - each row highlighted in the font list, including on pointer hover, because `browsedFamily` changes;
    - a 100 ms timer after each video frame change (`:695-699`).
  - Picking a font renders twice: `onTextChanged`, then `onPicked → edited()`. `edited()` also calls `refreshChanges()`, which reads `editor.values()` a second time.
  - Once the window has been opened, its loader stays active (SHELL-13). Then each `StyleManagerController::changed` runs `reloadRows()` → `styleRows(true)` and `styleRows(false)`, even while hidden (`StyleManager.qml:193-196`). `styleRows(false)` counts styles over every line of the document (`style_manager_controller.cpp:502-505`).
  - What the user sees: lag while typing a style name or size, stutter when moving the pointer down the font list, and a slow live resize of the Style manager, worst with video open.
- **Evidence:**
  - Proved: the call chain, the synchronous render, the per-pixel loops, `cache: false`, and the triggers above.
  - Inferred: the time per call. It is about `W × H` for the frame copy (2.07 M pixels × 3 channels at 1080p) plus one libass parse and render, plus a `w × h × dpr²` checkerboard. The libass engine is reused while the font set stays the same (`libass_renderer.cpp:195-200`), so fonts are not reloaded on each call.
- **Impact:** medium. The cost lands on typing and hovering, but only in one dialog.
- **Measure:**
  - Open a 1080p video and the Style manager, then edit a style.
  - Time `StyleManagerController::renderPreview` per call with `QElapsedTimer` logging in a local build.
  - Count calls while typing a 10-character name, hovering 20 fonts and resizing for 2 s.
  - `tests/perf` has no case. Add `ui.style_preview.render.1080p_frame`, which calls `renderPreview` with a fixed frame.
- **Fix sketch:**
  - Local changes:
    - coalesce `updatePreview()` with a 0-30 ms `Timer`, so a burst renders once;
    - do not render on hover-highlight, only on keyboard browse or pick;
    - keep the darkened video frame cached per `still->time` and re-crop only;
    - fill the checkerboard once per size.
  - A deeper change: move the render to a worker. `renderPreview` posts a job, and the provider serves the last finished image. The libass renderer already sits behind one member.
- **Risk:** tests read the preview right after an edit (`stylePreview`). They would need to wait for `previewChanged`. No format or Lua impact. #1660 (MKV fonts) changes the font set this render uses.
- **Rust:** no. The cost is libass and image copies on the wrong thread.

### QMLKIT-2: each read of `hotkeys.keys` rebuilds a map of every hotkey, and every menu row with a command reads it

- **Where:**
  - `src/ui/MenuKeys.qml:20-22` (`hotkeys && command.length > 0 && hotkeys.keys ? hotkeys.accelOf(command, window) : ""`);
  - `src/ui/ShellMenuItem.qml:26`, `:32-36` (`keysText` calls `MenuKeys.text(command, commandWindow)`);
  - `src/app/hotkeys_controller.cpp:372-386` (`keys()`), `:460-465` (`accelOf`);
  - `src/app/include/hikari/app/hotkeys_controller.h:25` (`Q_PROPERTY(QVariantMap keys READ keys NOTIFY installedChanged)`);
  - the same pattern in `src/ui/Main.qml:12075` (`boundKeys`), used by `RunStrip` tooltips and `LineEditorStrip` `shortcutText`.
- **What happens:**
  - `hotkeys.keys` is read only as a truth test and a dependency, so that the binding re-runs on `installedChanged`.
  - Each read runs `keys()`. That walks every installed hotkey, runs `qtKeysOfAccel` on each, and builds six nested `QVariantMap`s. The engine then converts them to JS objects.
  - After that, `accelOf` does the real lookup.
  - 307 QML menu rows set `command:` (223 in Main.qml, 27 in VideoContextMenu, 18 in NodeCanvasMenus). Each row pays one full map build when it is created, and another every time any hotkey changes, in every shell window.
  - What the user sees: a slower first open of large menus (Grid context menu, title-bar menus, video menu), and a hitch after changing a shortcut in Settings.
- **Evidence:**
  - Proved: the read, the builder, the NOTIFY and the row counts.
  - Inferred: the cost. It is `rows × H` accel conversions plus `rows × (6 + H)` variant-to-JS conversions per build or change, for `H` installed hotkeys. `application/hotkeys.cpp` names 444 symbols. The exact installed `H` was not measured.
- **Impact:** medium. It multiplies across every command row and every window.
- **Measure:**
  - In a local build, count `HotkeysController::keys()` calls and time them during the first open of the Grid context menu and the title-bar Edit menu.
  - Repeat with one shortcut changed in Settings › Shortcuts, with 2 windows open.
  - Not covered in `tests/perf`.
- **Fix sketch:**
  - Local: add `Q_PROPERTY(int revision READ revision NOTIFY installedChanged)` to `HotkeysController`, and have `MenuKeys.text` and `boundKeys` compare `hotkeys.revision >= 0` instead of reading `keys`. That is the pattern `Docking.headerRevision` already uses.
  - Better: give `HotkeysController` an `accelText(symbol, window)` that also does the `Ctrl-` to `Ctrl+` rewrite, so `ShellMenuItem` stops running a regex per row.
- **Risk:** the `keys` map has other readers (Settings › Shortcuts), so keep it. #1576 (Shortcuts groups) touches the same controller. No Lua API impact.
- **Rust:** no.

### QMLKIT-3: with AI review on, every commit rebuilds the review list over the lines of every open document, and the panel recreates all its rows

- **Where:**
  - `src/ui/ReviewPanel.qml:13-27` (`turns`, `here`, `elsewhere`), `:160-161`, `:197-198`, `:252-253`, `:311-312`, `:470-471` (nested Repeaters on JS arrays);
  - `src/app/review_controller.cpp:118-171` (`refreshed`, which ends with `emit changed()`), `:255-300` (`turns()`), `:93-100` (`rowsOf`);
  - `src/app/application.cpp:2819-2820` (`m_review->refreshed()` in `refreshViews`);
  - `src/ui/Main.qml:9273-9278` (the `reviewLoader` is active whenever `root.review.on`).
- **What happens:**
  - Every `refreshViews()`, which is every commit, calls `refreshed()`, which emits `changed`. `turns` is `NOTIFY changed`.
  - `turns()` runs `rowsOf()` for every open document, which hashes every line id. Then it builds a `QVariantMap` per turn, change and item.
  - `ReviewPanel` then:
    - deep-copies it with `turns.map(t => Object.assign({}, t, { changes: t.changes.filter(...) }))`;
    - walks it again for `elsewhere`;
    - hands JS arrays to 5 levels of Repeaters, so every turn, change, item and file block is destroyed and recreated.
  - The body exists whenever review mode is on, whether or not the Review panel is shown.
  - `ReviewStrip.change` reads `review.current` on each `currentChanged`, which is one map per call. That is small.
  - What the user sees: a per-edit cost that grows with the total lines of all open files and with review history. It shows on long files with AI review on.
- **Evidence:**
  - Proved: the emit on every refresh, the per-read builders and the array models.
  - Inferred: the cost per commit. It is `Σ lines(all documents)` hash inserts, plus `turns × changes × items` maps, plus the delegate rebuild.
  - APP-3 names `refreshed()` rebuilding marks. This finding is the QML side and the separate `turns()` builder.
- **Impact:** medium. It runs per edit while review is on, and scales with all open documents.
- **Measure:**
  - Open 3 files of 20,000 lines each, run one AI turn that changes 50 lines, and keep review on.
  - Profile 100 commits with the QML profiler, with the Review panel shown and hidden. Count `ReviewController::turns` calls.
  - Not covered in `tests/perf`.
- **Fix sketch:**
  - Local:
    - emit `changed` from `refreshed()` only when marks, pending items or turns differ;
    - cache `turns()` until then;
    - make `here` and `elsewhere` C++ properties;
    - gate the Loader on the panel being open (SHELL-1).
  - Deeper: a `ReviewTurnsModel : QAbstractItemModel` (turn → change → item) with row signals. Then the panel uses one ListView with sections instead of nested Repeaters.
- **Risk:** keep the restore and undo wiring (`restoreRequested`, `undo(change, item)`). #1663 (panel empty states) edits this panel. No Lua API impact.
- **Rust:** no.

### QMLKIT-4: the font box rebuilds its whole list on every keystroke, and each box keeps its own folded copy of every font family

- **Where:**
  - `src/ui/FontFamilyBox.qml:48-56` (`onTextEdited` sets `filter.text`), `:62` and `:20` (`filter.row(...)`), `:92-95` (one `FontFamilyFilter` per box);
  - `src/ui/font_family_filter.cpp:9-20` (`setFamilies` folds every family), `:31-55` (`refilter` ends in `beginResetModel()`/`endResetModel()`), `:57-64` (`row()` case-folds every match on each call);
  - `src/ui/FontFamilyRow.qml:11` (`FontFaces.face(family)` per delegate);
  - `src/ui/font_faces.cpp:41-71` (`QRawFont::fromFont`, `supportsCharacter` per character, cached in an unbounded `QHash`);
  - callers: `SettingsDialog.qml:801-804`, `AppearancePage.qml:255-258`, `NodeFieldEditor.qml:550-557`, `NodeTagListEditor.qml:311-318` (all `families: Qt.fontFamilies()`) and `StyleManager.qml:1918-1921` (catalogue fonts).
- **What happens:**
  - Each keystroke in a font box:
    - re-runs `refilter()` over all `F` families;
    - resets the model, which destroys and recreates the visible delegates (up to 12 rows);
    - calls `positionViewAtBeginning`.
  - Each new delegate calls `FontFaces.face()`. For a family not seen before, that opens the font with `QRawFont` on the GUI thread and tests each character of the name. While the user scrolls, every newly seen family pays this once.
  - `filter.row(text)` re-folds every match on each call (on open and on focus loss).
  - Each box instance holds `families` plus `m_folded`, which is `2 × F` strings. The Settings window alone has 2 boxes, and the node editor has one per font field and per font tag row.
  - `FontFaces` keeps one `QVariantMap` per family ever shown until `forget()`. `StyleManager` calls `forget()` on every `catalogs.fontsChanged` (`:1932-1935`), which throws the whole cache away.
  - What the user sees: lag per keystroke on systems with thousands of fonts, and stutter on the first scroll through the list.
- **Evidence:**
  - Proved: the reset, the per-box filter, the per-call folding and the cache.
  - Inferred: the time. It is `O(F)` string compares plus about 12 delegate creations per keystroke, and one `QRawFont` load per newly shown family. FX-16 covers building the family list itself and is not repeated.
- **Impact:** medium. Fonts are a core typesetting path, and `F` is often 1,000-5,000.
- **Measure:**
  - On a system with 3,000+ families, type "noto sans" into Settings › Appearance › font and into the Style manager font field. Use the QML profiler for per-keystroke time.
  - Scroll the open list end to end and count `FontFaces::face` misses.
  - Add a `tests/perf/ui_perf.cpp` case, `ui.font_filter.type.3000_families`.
- **Fix sketch:**
  - Local:
    - emit row removes and inserts, or `layoutChanged`, instead of a reset;
    - when the new query extends the old one, filter the previous matches only;
    - keep a folded copy of the matches so `row()` doesn't re-fold.
  - Deeper: one shared `FontFamilies` model (a singleton) holding the family list, the folded index and the face and sample data as roles, computed on the font scan thread. Each `FontFamilyBox` becomes a thin proxy over it. `FontPicker` can use the same module.
- **Risk:** the ordering rule (exact, then prefix, then contains) and the tests that read `fontFamilyBoxList` rows. #1660 (MKV fonts) adds families at runtime.
- **Rust:** no.

### QMLKIT-5: the styled ComboBox forces its popup to be built as soon as the box is created

- **Where:** `src/ui/style/ComboBox.qml:53` (`open: control.popup.visible`), `:83` (`onTextEdited() { control.popup.close() }`), `:91-105` (three `Binding`s targeting `control.popup` and `control.popup.background`).
- **What happens:**
  - Qt declares `popup` a deferred property of `ComboBox` (`Q_CLASSINFO("DeferredPropertyNames", "background,contentItem,indicator,popup")` in Qt 6.12's `qquickcombobox_p.h:65`).
  - Our style reads `control.popup` in a background binding and in three `Binding` elements. So every ComboBox creates Fusion's `T.Popup` at once, with its `ListView`, `ScrollBar`, background and shadow `Rectangle`.
  - Each instance also has:
    - a `Connections` on `control.Window` (`onActiveFocusItemChanged`), so every ComboBox in a window runs a handler on every focus change in that window;
    - a `Chevron`, which is an `Item` plus a `Repeater` plus 2 `Rectangle`s;
    - a `FieldBackground` with `FocusFrame`, a `StateOverlay` and `TextMenus.adopt(...)`.
  - There are 80 declarations in 46 files: 16 in the Settings pages, 3 in StyleManager, and more in delegates. That is about 80 popups × (popup + popup item + ListView + ScrollBar + 2 Rectangles) built without being opened.
  - What the user sees: slower dialog opens (Settings, Style manager, export, script dialogs) and more retained memory per dialog.
- **Evidence:**
  - Proved: our popup reads, and the deferred property in Qt's header.
  - Inferred: that the first read creates the popup. That is how Qt Quick Controls' deferred execution works, but this audit did not read Qt's `.cpp`.
- **Impact:** medium. It multiplies by every ComboBox, but costs only creation time and memory.
- **Measure:**
  - Count `QQuickPopup` objects (`findChildren<QQuickPopup *>()`) after opening Settings, before and after a local change that moves the styling into a `popup:` override.
  - Time the Settings first open with SHELL-11's scenario.
  - The object count in `cold_start_tests` covers the 3 ComboBoxes in Main.qml.
- **Fix sketch:**
  - Local:
    - override `popup: T.Popup { … closePolicy …; background: Rectangle { radius: 6; border.color: … } }` in `style/ComboBox.qml`, so nothing reads `control.popup` before it opens;
    - bind `FieldBackground.open` to `control.down || control.pressed`, or to a property the popup sets;
    - move the `Window.activeFocusItem` handler behind `enabled: control.editable` (55 `editable: true` uses);
    - draw `Chevron` without a Repeater.
- **Risk:** #801 and #1642 (the automation drop-down is buggy) touch the same file. Its popup behaviour and Escape handling must stay. Screenshot tests cover the look.
- **Rust:** no.

### QMLKIT-6: kit controls carry hidden menus and popups from creation, and some are inside Repeaters

- **Where:**
  - `src/ui/SettingsRow.qml:145-172` (a `ShellMenu` with 4 `ShellMenuItem`s per row) and `:139-144` (`focusWithin`);
  - `src/ui/DockTitleBar.qml:54-71` (a `ShellMenu` with 2 rows; KDDW loads a title bar into every dock group, `:19`);
  - `src/ui/LineEditorStrip.qml:284-289` (`TagButtonEditor`), `:290`, `:372`, `:520` (3 `ShellMenu`s), and `src/ui/TagButtonEditor.qml:110-125` (a `Repeater` of 28 `IconToolButton`s from `TagButtonsController::iconRoles()`, `tag_buttons_controller.cpp:70-80`);
  - `src/ui/SettingsDialog.qml:1538` (a second `TagButtonEditor`);
  - `src/ui/VisualToolOption.qml:160-195` (a `ShellMenu` and an `Instantiator` of rows per choice option);
  - `src/ui/EditorTagList.qml:131` (`TagListPopup`).
- **What happens:**
  - `ShellMenu` builds its rows' visuals lazily (`ShellMenuItem.qml:100-103`). The menu, its rows, their `keysText`/`icon.source`/`shownHelp` bindings and `takeHoverOnlyFromMotion` still exist from creation, unless the caller uses `lazyContent`. None of the files above do.
  - `Popup`'s `contentItem` is deferred but completes with the popup. So `TagButtonEditor`'s 28 icon buttons, each a `TintedSvg` with its own SVG parse (SHELL-2), are built at startup inside `LineEditorStrip`, which is eager in Main.qml (`:8340`).
    - SHELL-1's static walk skipped Repeater delegates, so these 28 are not in its 351-icon count.
    - Settings builds another 28.
  - `SettingsRow`:
    - 90 declarations (more through Repeaters) give at least 90 menus and 360 menu rows, built when Settings first opens.
    - Each row's `focusWithin` walks the parent chain from `Window.activeFocusItem` on every focus change in the Settings window. That is `rows × depth` per focus move.
    - Each row's `changed` binding calls `host.isChanged`, which runs `changedIds.includes` (`SettingsDialog.qml:232-236`), and `elsewhere` builds a new object per row.
  - What the user sees: a slower start and a slower Settings first open, and memory held for menus that most users never open.
- **Evidence:**
  - Proved: the declarations, the absence of `lazyContent`, and the Repeater of 28.
  - Inferred: the object counts. They are `90 × (1 menu + 4 rows)` in Settings, `groups × (1 menu + 2 rows)` for docking, and 28 + 28 icon buttons.
- **Impact:** low-medium. It is creation cost and memory, not a hot path.
- **Measure:** object counts (`cold_start_tests` "N objects at start") and a Settings first-open time, before and after wrapping these menus in `lazyContent: MenuContent { … }` and the `TagButtonEditor` body in a `Loader { active: popover.visible }`.
- **Fix sketch:**
  - Local, file by file: use `lazyContent` for each menu above, put a `Loader` in `TagButtonEditor`'s `contentItem`, and create `TagListPopup` on first open.
  - For `focusWithin`, use one `activeFocusItem` watcher in `SettingsDialog` that sets `focusedRow`. Each row then compares itself to it.
  - Deeper: make `ShellMenu` lazy by default, so a declared child list is turned into `lazyContent` automatically. One fix then covers every menu in the kit.
- **Risk:** tests find menu rows by `objectName` (`settingMenuReset`, `dockWindowClose`, `tagButtonMenu` rows) without opening them. They need a `build()` call first, as #1529 did. Collides with #1658 (Settings sidebar and hover rows), #1648 (menu rows) and #1666 (dock tabs).
- **Rust:** no.

### QMLKIT-7: dock headers re-evaluate on every panel header or tip change, in every group

- **Where:**
  - `src/ui/DockTabBar.qml:20`, `:24`, `:109`, `:199`, `:278` (bindings on `Docking.headerRevision`), `:113-132` (`naturalTabsWidth` and `othersLeastWidth` loop over `itemAt`), `:152`, `:167` (`onWidthChanged: Qt.callLater(tabRow.forceLayout)`);
  - `src/ui/docking.cpp:1199-1220` (`setPanelHeader` and `setPanelTip` each run `++m_revision; emit headersChanged()`);
  - `src/ui/Main.qml:9634-9646` (13 `setPanelHeader` calls at startup) and `:1133-1134` (each plugin dock sets its tip on completion and on every change);
  - `src/ui/DockSeparator.qml:65-67` (`separatorsNear` on every hover move).
- **What happens:**
  - One global revision covers every panel's header and tip. Each bump re-runs, in every `DockTabBar`:
    - `currentName`, then `titleMode` (`Docking.isHorizontal`) and `toolbar()`;
    - one `panelTip()` per tab label;
    - the title tooltip.
  - Startup makes 13+ bumps in a row, plus one per plugin panel.
  - Each tab's width reads `naturalTabsWidth`, which loops over all tabs. So a width change is `O(tabs²)` per bar, plus a deferred `forceLayout`.
  - `DockSeparator` builds a new array of nearby separators on every pointer move while the pointer is over it, not only while dragging.
  - Per floating window, `DockFloatingWindow` adds 8 shadow rectangles and 12 `ResizeEdge` `MouseArea`s (`:44-55`, `:114-125`).
  - What the user sees: a little extra work at start and on layout changes. No visible lag is expected.
- **Evidence:**
  - Proved: the shared revision, the call sites and the loops.
  - Inferred: the cost. It is `bumps × groups × tabs` small C++ lookups.
- **Impact:** low.
- **Measure:** count `DockTabBar` binding evaluations during start with the QML profiler, before and after batching the 13 calls.
- **Fix sketch:**
  - Local:
    - add `Docking.setPanelHeaders([...])`, which bumps once;
    - give tips their own revision;
    - compute `naturalTabsWidth` once per change into a property that the tabs read;
    - run `separatorsNear` only on press, or at most once per frame.
- **Risk:** the `MUST KILL` layout workaround at `:166-167` must keep working. Collides with #1666 (panel icons on dock tabs) and #1657.
- **Rust:** no.

### QMLKIT-8: the Log panel makes a rich-text document per row and finds rows by linear scan

- **Where:** `src/ui/LogPanel.qml:26-32` (`showMarked` → `entries.rowOf`), `:198-227` (two `TextEdit`s per row, the first with `textFormat: TextEdit.RichText`), `:209-210` (`Qt.escapeHtml(...).replace(/\n/g, "<br>")` in the binding); `src/ui/log_controller.cpp` (`LogEntries::rowOf`, a loop over `rowCount()` with `data(...)` per row).
- **What happens:**
  - Each visible row creates two `TextEdit`s, each with its own `QTextDocument`. The first parses HTML built in JS.
  - `rowOf(id)` scans every shown row through the proxy on each `markedChanged` and `revealRequested`.
  - Filter text and severity toggles call `invalidateRowsFilter()` over all entries. The log is unbounded (APP-19).
  - The panel is created at start (SHELL-1).
  - What the user sees: slower scrolling in a long log and a pause when revealing an entry. It is small for normal logs.
- **Evidence:**
  - Proved: the delegates and the scan.
  - Inferred: the per-row cost. It is two `QTextDocument`s plus an HTML parse per created delegate, and `O(entries)` per reveal.
- **Impact:** low.
- **Measure:** fill the log with 20,000 entries (an automation script that logs in a loop), then time a reveal and a filter keystroke, and scroll with the QML profiler.
- **Fix sketch:** local.
  - Use a `Text` with `StyledText` for the title and text, and switch to a selectable `TextEdit` only for the current row.
  - Keep an id-to-source-row hash in `LogController` and map it through the proxy.
- **Risk:** text selection in rows is a feature (`selectByMouse`). Keep it for the current row. #1663 edits this panel.
- **Rust:** no.

### QMLKIT-9: the node Add popup is built with the canvas, and rebuilds its whole row list on every keystroke

- **Where:**
  - `src/ui/NodeGraphCanvas.qml:1773` (an eager `NodeAddPopup`);
  - `src/ui/NodeAddPopup.qml:31` (`hasPluginNodes: controller.catalogue.some(...)`), `:47` (`query`), `:83-87` (`nodes`), `:105-166` (`rows`), `:166` (`resultCount` filters again), `:327` (a ListView on the JS array);
  - `src/ui/node_effects_controller.h:68` (`catalogue … CONSTANT`) and `node_effects_controller.cpp:876-888` (it builds the list on every read).
- **What happens:**
  - `catalogue` is `CONSTANT`, but its getter rebuilds every node spec plus plugin nodes, with translated titles, on each read. It is read twice at creation, so the popup's bindings build it at startup with the eager canvas (SHELL-1), even if the node editor is never used.
  - Each keystroke rebuilds `rows`: it lowercases every node's title and summary and creates new objects, and then the ListView recreates all its delegates.
  - The recent list is `recent.map(r => nodes.find(...))`, which is `O(R × N)`.
  - What the user sees: nothing at small `N`. The cost grows with plugin nodes and #1623's new node types.
- **Evidence:**
  - Proved: the eager declaration, the per-read builder and the per-keystroke rebuild.
  - Inferred: `N` is tens to low hundreds of nodes today.
- **Impact:** low.
- **Measure:** count `NodeEffectsController::catalogue` calls during start, and time typing in the Add popup with 20 plugin nodes installed.
- **Fix sketch:** local.
  - Cache `catalogue()` in the controller and rebuild it when plugins or language change.
  - Pre-lowercase titles once in `nodes`.
  - Create the popup on first open.
- **Risk:** keep the `fits` filtering for wires. Collides with #1623 and #1621.
- **Rust:** no.

### QMLKIT-10: export steps and srv3 styles deep-copy through JSON and recreate every row per edit

- **Where:** `src/ui/BeforeExportSteps.qml:32` (`JSON.stringify(steps) !== JSON.stringify(saved)`), `:58` (`clone` = `JSON.parse(JSON.stringify(...))`), `:127-163` (`assign`, `edit`, `move`), `:425-427` (a Repeater on `block.steps`); `src/ui/ExportDialog.qml:142-147` (`srv3Set` bumps `srv3Revision`; `srv3Changed` stringifies twice), `:372-377`.
- **What happens:**
  - Each toggle or setting change in Before export steps clones all steps through JSON and assigns a new array. The Repeater then destroys and recreates every step row, including the open settings `Loader`. The `changed` binding stringifies both lists again.
  - In the srv3 table, every spin step bumps `srv3Revision`. That re-evaluates `row`, `value` (an `Object.assign` copy) and `changed` (two stringifies) for every style row.
  - What the user sees: nothing at normal sizes, at most a flicker of the open settings block.
- **Evidence:** proved by the code. The cost is `O(steps)` or `O(styles)` per edit, with small `N`.
- **Impact:** low.
- **Measure:** a recipe with 15 steps, then toggle each step, using the QML profiler.
- **Fix sketch:** local. Edit with `steps[i] = …` plus `stepsChanged()`, or use a `ListModel` updated with `setProperty`, as `StyleManager.qml:1101-1118` already does. Keep a `dirty` flag instead of stringifying.
- **Risk:** Lua step settings are kept through `luaValues` across rebuilds (`:127-136`). That must still work.
- **Rust:** no.

### QMLKIT-11: small per-instance and per-image costs

- **Where and what:**
  - **Stacked shadow rectangles.** `PopoverBackground.qml:9-20` adds 8 full-size rounded border rectangles behind every `Popover` (23 declarations, plus ToastStack, AutomationProgress and PluginJobCards). `DockFloatingWindow.qml:44-55` does the same with `shadow` = 8 (`docking.cpp:542-545`). That is 8 extra scene-graph nodes per popup while it is open. It is cheap but not free on llvmpipe (`vx11-llvmpipe`).
  - **Canvas for a chevron.** `FormSection.qml:47-66` uses a `Canvas` for a 16 px arrow, giving each of 11 sections its own `Canvas` texture. `Chevron` or an `Icon` would do.
  - **Hidden measuring labels and `var` choices.** `SegmentedButtons.qml:93-99` keeps a hidden bold `Label` per cell to measure width, and `:14-22` loops over `itemAt` for `implicitWidth`. `KeycapSentence.qml:14` runs a regex split, map and filter in its model binding. `SegmentedButtons.choices` and `modelData` are `var`, and `style/ComboBox.qml:15-16` makes every ComboBox popup row's `model` and `modelData` `var`. None of the `style/*.qml` files, `SettingsRow` or `SegmentedButtons` use `pragma ComponentBehavior: Bound`. Only 69 of the 185 files do, and the 185 files have 443 `property var`. SHELL-7's aotstats measurement should include these kit files, since their bindings repeat per instance.
  - **Full-frame stills.** `AlignToVideoDialog.qml:88-96` and `VideoPointPicker.qml:37-45` show `image://alignframe` and `image://analysisframe` with `cache: false`. The providers return the full frame and ignore `requestedSize` (`align_to_video_controller.cpp:31-37`), so each still is a `W × H × 4` byte texture (8.3 MB at 1080p). The dialogs zoom into pixels, so full resolution is probably needed. Release them on close.
  - **What's new picture.** `WhatsNewCard.qml:80-84` decodes a 600×216 JPEG (`whats-new/0.1.0-beta.6.jpg`) at full size for a 108 px card, without `sourceSize`. That is about 0.5 MB. The other `Image`s in scope set `sourceSize` (About, Discord, SearchSuggestions).
  - **Dropper grid.** `ScreenDropperView.qml:32-41` has 49 cell `Rectangle`s. Each allocates an object in `cellAt` on every `cells` change, which is every pointer move while dropping. That is fine at 49.
  - **Unused files.** `IconTabButton` and `IconDialogHeader` have no users (only `CMakeLists.txt:100`). They cost compile time only.
- **Impact:** low.
- **Fix sketch:**
  - Local: one `BorderImage` or nine-patch shadow texture shared by every popover and floating window, `Chevron` in `FormSection`, `sourceSize` on the What's new picture, and dropping the 2 unused files.
- **Risk:** screenshot tests for popover and floating-window shadows.
- **Rust:** no.

## Checked and found fine

- **Behaviors, layers and effects.** There are no `Behavior`, `layer.*`, `MultiEffect` or `ShaderEffect` uses in the 185 files.
- **Infinite animations.** All 3 are gated on visibility: `AutomationProgress.qml:109`, `:122` and `InputBox.qml:204`.
- **Timers.** All are one-shot debounces: StyleManager video redraw, BlurAndGlow preview 100 ms, ProjectSettings typing 500 ms, AlignmentChoice hover.
- **ShiftPreview, ShiftLines, ShiftPresetBar.** The plan rows are capped at `kRows` in C++ (`application.cpp:5258-5263`), the refresh is debounced through `refreshTimer`, and nothing runs while the panel is hidden (`ShiftTimesPanel.qml:41-43`).
- **VideoStreamsMenu, VideoChaptersMenu.** Rows are built in `onAboutToShow`, so they cost nothing at start.
- **LayoutMenu** in the View menu is inside `lazyContent`. `LayoutSwitcher` keeps a second, eager `LayoutMenu` (SHELL-13 territory). `savedLayouts` is a `QVariantList` built per read, and both menus and ManageLayoutsDialog read it. This matters only when layouts change.
- **Home cards.** `HomePluginsCard` filters `rows` three times per `pluginsChanged`, over a few rows. `WhatsNewCard`'s fitting loop runs over 2-6 items. `ReleaseNotesView` is inside the What's new dialog only.
- **DatePicker** uses `MonthGrid` with 42 cells and builds them only when open.
- **ColourSwatchGrid** uses a Repeater over a few dozen swatches. A ListView would not help.
- **Fullscreen.** `FullscreenTypesetting` is behind a `Loader` (`VideoFullscreen.qml:164-171`). `FullscreenLineBox`'s `colourRuns` binding is the same per-keystroke pattern GRID already names for the main editor. It runs only while full-screen typesetting is open. `FullscreenStripButton` is a plain button with one Icon.
- **TextField and TextArea context menus** are created on first right-click and kept as a child (`style/text_menus.cpp:31-52`). That is lazy, and they are freed with the field.
- **NumberField, TimeField.** Drag and wheel go through C++ helpers (`NumberFieldMouse`, `TimeFieldMask`). There is no per-frame work.
- **FileChooser and FolderChooser** are Qt `FileDialog`s (34 declarations, 15 in Main.qml). They are SHELL-13 territory, and the fallback dialog builds its UI on open.
- **StyleStepper, TypeRoles, FontWeights, MenuHeading, MenuRadioItem, PhantomMenu, TextMenu.** Each is a few bindings, or menu rows that are already lazy.

## Area map

185 of 185 gap files are covered.

| Module | Files | How covered |
|---|---|---|
| Style controls (`src/ui/style`) | 11 | All read in full. |
| Component kit (`src/ui`) | 42 | 30 read in full, 12 scanned (see below). |
| Docking and layouts | 13 | 11 read in full; ManageLayoutsDialog and SaveLayoutDialog structure only. |
| Menus | 20 | 10 read in full; NodeLibraryMenu and NodePresetMenu in part; 8 scanned. |
| Home cards | 5 | All read in full. |
| Fullscreen | 4 | FullscreenStripButton in full; FullscreenLineBox and FullscreenTypesetting in part; FullscreenToolDialog scanned. |
| Node editor popups | 6 | NodeAddPopup, NodeCanvasFrames, NodeCanvasReroutes and NodeTagListEditor in part; NodeAddPreview and NodeLibraryDialog scanned. |
| Panels and editor strips | 18 | LogPanel and ReviewStrip in full; ReviewPanel, ExplorerPanel, LineEditorStrip, RunStrip and TagButtonEditor in part; 11 scanned. |
| Visual tools and typesetting dialogs | 17 | VisualToolOption, VisualTagPicker, VisualToolDialogs, AllTagsEditionPane, AlignToVideoDialog and BlurAndGlowLayersDialog in part; 11 scanned. |
| Video widgets and dialogs | 11 | VideoTimeField in full, VideoPointPicker in part, 9 scanned. |
| Dialogs and pages | 38 | StyleManager, ExportDialog, BeforeExportSteps, ExportReport, ShiftPreview, ShiftLines, ShiftPresetBar, InterpolateLinesWindow, ProjectSettingsPages, AutomationProgress, InputBox, SpellingAddedWords, CreditsDialog, StylePickerPopover, ChooseStyles and FormSection in part; 22 scanned. |
| C++ backing read | 14 files | `style/text_menus.cpp`, `docking.cpp` (headers, tips, view factory, shadow), `icon_theme.cpp` (`image`, provider, `rebuild`), `font_family_filter.*`, `font_faces.*`, `log_controller.cpp`, `app/style_manager_controller.cpp` (rows, preview), `app/review_controller.cpp` (`refreshed`, `turns`), `app/hotkeys_controller.cpp` (`keys`, `accelOf`), `node_effects_controller.cpp` (`catalogue`), `tag_buttons_controller.cpp`, `app/align_to_video_controller.cpp` (provider), `app/application.cpp` (`shiftPreview`), `backends/libass_renderer.cpp` (`prepare`). |

"Scanned" means a pattern scan over the whole file, with no full read. The scan covered Repeater/ListView/Instantiator models, Loader, Timer, Canvas, Image and `sourceSize`, animations, `property var`, `ComponentBehavior`, `onCompleted`, JSON round trips and array-building bindings. Every hit was then read in context.

### Only skimmed (pattern scan, no full read)

AboutDialog, AlignDistributeMenu, AlignmentChoice, AllTagsEditionDialog, AppQuickInput, AspectRatioDialog, AutomationFilePicker, AutomationNotices, AutomationResetDialog, ChangeAlignmentMenu, ChangeCaseMenu, ClashReview, ColumnsWindow, CycleValuesPage, DialogTitleBar, DiscordSettingsSection, DummyVideoDialog, EditionUndoRedo, EditorTagList, ExtendTrackingWindow, FieldError, FindFadeDialog, FontResolutionNote, FooterButton, FullscreenBarMenu, FullscreenToolDialog, HidableQuestion, IconDialogHeader, InlineBar, LineBreaksMenu, LineCounters, ListChooser, LyricsImportDialog, MacroMenuEntries, MatroskaSubtitles, MessageHost, NodeAddPreview, NodeLibraryDialog, OriginalTextTools, PerspectiveTrackingWindow, QcNoteEditor, RemoveTagsDialog, ResampleWindow, RunCard, RunLogLine, SaveLayoutDialog, ScriptInfoOnSaveDialog, ScriptPropertiesDialog, SearchSuggestions, SetNewFpsWindow, ShapeDrawing, ShapesEditionDialog, ShapesEditionPane, ShiftNeed, SplitEveryDialog, StatusHelp, SubtitleComparisonMenu, TagButton, TagListPopup, TextImportDialog, TitleBarButton, TitleBarMenuItem, TitleBarMoveArea, TrackColourDialog, TrackingDataField, TranslationModeOffConfirm, TranslationModeQuestion, TranslationShiftWindow, TranslationToggles, VectorSegmentMenu, VideoDetailsDialog, VideoFileQuestion, VideoFollowChoices, VideoIndexingProgress, VideoRenderCost, VideoTemplateBadge, VideoVolumeSlider, VideoZoomFrame, VideoZoomReadout, VisualToolGuide, VisualToolTexts, WindowFooter (82 files).

Most are behind a `Loader` in Main.qml or are small dialogs. The ones that are eager in Main.qml (LineBreaksMenu, ChangeCaseMenu, ChangeAlignmentMenu, AlignDistributeMenu, OriginalTextTools, VideoFollowChoices, LineCounters, StatusHelp) were checked for timers, repeaters and per-change builders, and none was found.

## Top 5

1. QMLKIT-1: the Style manager renders its libass preview synchronously on every keystroke, every hovered font row and every resize step. With video, it copies the full frame each time.
2. QMLKIT-2: `hotkeys.keys` rebuilds a map of every hotkey on each read. All 307 command menu rows read it on creation and on every shortcut change.
3. QMLKIT-3: with AI review on, every commit runs `turns()` over the lines of every open document, and the Review panel recreates all its nested rows.
4. QMLKIT-4: the font box resets its model on every keystroke, keeps a folded copy of all families per box, and loads a `QRawFont` on the GUI thread per newly shown family.
5. QMLKIT-5: the styled ComboBox reads `control.popup`, so all 80+ ComboBoxes build their popups at creation. Each one also watches window focus changes.

## Rust verdict for the area

No. QML stays QML under #1311 (Q788). The costs here come from object counts, eager menus and popups, JS arrays used as models, and bindings that rebuild C++ lists on every read. None of them depends on the language.

The C++ backing types the findings touch:
- `StyleManagerController`;
- `FontFamilyFilter` and `FontFaces`;
- `HotkeysController`;
- `ReviewController`;
- `Docking`;
- `LogEntries`;
- `NodeEffectsController`;
- `TagButtonsController`;
- `IconTheme`/`TintedSvg` (via SHELL-2);
- the still-image providers in `AlignToVideoController` and `VideoAnalysisController`.

The fixes are C++ list models, caches and revision properties in those types. Only the style preview render (libass behind `LibassRenderer`) is CPU-heavy. It needs a worker thread, not a new language.

## Design: shallow modules whose cost spreads to callers

- **`MenuKeys`** is a shallow pass-through that uses a whole-map property as its change signal. Every command row pays for that.
  - Deepen `HotkeysController`: give it `revision` and `accelText(symbol, window)`, with the display formatting inside.
  - Then `ShellMenuItem`, `boundKeys` and the tooltips read one cheap call. That fixes QMLKIT-2 in one place.
- **Font family choosing** is split across `FontFamilyBox` (one filter per box), `FontFamilyFilter` (folding, reset) and `FontFaces` (a QRawFont cache). `FontPicker` and `FontCatalogBar` each feed it differently.
  - Make a single `FontFamilies` module that owns the list, the folded index and the face and sample roles, computed off the GUI thread. Its interface is a shared model plus a light filter proxy per box.
  - QMLKIT-4 and FX-16's UI-thread work then move behind one seam.
- **`ShellMenu`** is lazy only when the caller opts in with `lazyContent`. Kit components that embed menus (SettingsRow, DockTitleBar, LineEditorStrip, VisualToolOption) did not opt in.
  - Make deferred rows the default, by converting declared children into `lazyContent` inside `ShellMenu`. QMLKIT-6 then becomes one change instead of one change per caller.
- **The style `ComboBox`** customises the popup from outside, through `Binding`s. That pulls a deferred object forward.
  - Own the whole `popup:` in the style file. Then the popup stays inside the control's interface and is built on first open (QMLKIT-5).
- **`ReviewController` as seen from QML** is a `QVariantList` tree rebuilt per read on a signal that fires per commit.
  - A `ReviewTurnsModel` with row signals, and a `changed` that fires only on real change, concentrates QMLKIT-3. The same shape as SHELL's `HistoryModel` and `TabsModel`.

## Open cards checked for collisions

- beta.7: #1656 (Layout menu order), #1658 (Settings sidebar and hover rows), #1663 (panel padding and empty states: LogPanel, ExplorerPanel, ReviewPanel).
- beta.8: #1642 (automation drop-down, `style/ComboBox.qml`), #1648 (disabled menu rows, `ShellMenuItem`), #1666 and #1657 (dock tabs, plugin panels), #1660 (MKV fonts, the font list and preview fonts), #1576 (Shortcuts groups, `HotkeysController`), #1623 and #1621 (node catalogue and fields), #1579 (32 px icons).
- beta.9: #1668 (accounts). No direct overlap.
