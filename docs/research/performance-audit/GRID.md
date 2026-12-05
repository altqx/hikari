# GRID: performance and memory audit

Area: the Grid (model, proxy, painted view, scroll bars), the edit box and its highlighter, spell check, find and replace, the Styles panel and the History list.

Source: origin/main at c0a3032e0. All paths are relative to it. Nothing was built or run. No timings are invented. Where a cost depends on input, the formula is given.

Symbols used in formulas:
- `n`: Lines in the target Document.
- `n_ref`: Lines in the reference Document.
- `v`: visible Grid rows, about viewport height / row height (about 35 at 720 px).
- `c`: shown columns (up to 14).
- `s`: selected Lines.
- `r`: contiguous runs of changed rows in one selection change.
- `L`: characters in one Line.
- `K`: `record()` / `sessionRecord()` calls made by one pass over the edit box's properties.

---

## GRID-1: every commit resets the whole Grid model, and the reference model too

- **Where:**
  - `src/ui/line_editor_controller.cpp:2218-2227`, `committed()` calls `m_onCommitted`.
  - `src/app/application.cpp:2119`, `v.editor->setCommittedListener([this] { refreshViews(); });`
  - `src/app/application.cpp:2793`, `refreshViews()`. It has 69 call sites in `application.cpp` alone.
  - `src/app/application.cpp:2826-2829` calls `shell().refresh(target, reference, …)`.
  - `src/ui/shell_controller.cpp:61-83`: `m_lines.setDocument(...)`, then `m_referenceLines.setDocument(...)`, plus an O(n) translated-count loop.
  - `src/ui/line_table_model.cpp:375-471`: `beginResetModel()`, `m_rows.clear()`, then `m_rows.push_back(Row{*line, …})` for every Line, then `endResetModel()`.
  - `src/app/application.cpp:5694-5695` and `:5796-5800`: each background dictionary load calls `spellingRefresh()`, which calls `refreshViews()`.
  - `src/ui/Main.qml:5266-5277`: in the Karaoke layout, typing commits every 300 ms of idle, through `commitTyping`, `sendDraft` and `committed`.
- **What happens:**
  - Committing one Line rebuilds the model from scratch. That covers Enter, moving to another Line, any Grid command, a Karaoke typing pause and a dictionary finishing its load. The model:
    - deep-copies every `LineRecord`, including `text`, `translation`, `style`, `actor`, `effect`, `outerGroups` and `extra`;
    - recomputes `m_rowById`, hidden blocks, groups, `generatedRuns` and comparison marks;
    - drops every cached `measures`, `spellMarks`, `shownText` and `reviewMarks`.
  - The reference model is reset the same way, even when the reference did not change.
  - `endResetModel` makes `LineFilterModel` re-run `filterAcceptsRow` for all `n` rows. If Grid filter text is set, that includes the regex in GRID-5.
  - `LineGrid` then relayouts (`line_grid.cpp:95-101`) and repaints, and the visible rows spell-check again.
- **How often:** once per commit or command. In the Karaoke layout, once per typing pause.
- **What the user sees:** a stall after Enter or a Line change that grows with file size. On #1664's 200 000-line file, every Enter press pays a full copy of the Document's Lines.
- **Evidence:**
  - Proved: the reset path, the deep copy (`Row{*line, …}` copies the `LineRecord`), the unconditional reference reset, and the wiring from commit to `refreshViews` to `setDocument`.
  - Inferred: this is the largest per-commit cost inside this area. Two costs outside the area add to it. `EditSession` copies the whole Document per command (`edit_session.cpp:378`, `:424`, `:522`), and the renderer re-encodes the script (earlier Rust audit, §2.2).
  - Cost per commit: `O(n + n_ref)` deep copies, plus `O(n)` proxy filtering, plus `v` spell checks. Heap churn per commit is about the size of all Line fields in both Documents.
- **Impact:** high. It is on the most common edit path, and it scales with file size.
- **Measure:**
  - Not covered today: `tests/perf/ui_perf.cpp` calls `setDocument` once, outside the timed loop.
  - New case `ui.grid_model.commit_one_line.{50k,200k}`: load a generated file, edit one Line's text through `EditSession`, then time `ShellController::refresh` + `setDraft` + `setSelection`. Report p95 and heaptrack allocations per commit.
  - In the app: open the #1664 test file and press Enter on one Line. Time from key to next frame, with a `QElapsedTimer` around `refreshViews`.
- **Fix sketch:**
  - Local, now: skip `m_referenceLines.setDocument` when the reference session's revision is unchanged. The model already gets revisions via `refreshInactiveViews`.
  - Local, now: route the dictionary-loaded handler to a spelling-only invalidation: reset `spellMarks` and emit `dataChanged(TextColumn, {SpellMarksRole})`. Today it does a full `refreshViews`.
  - Deeper module: see Design. `EditSession` already knows what a command touched (`Command::touches`, `recordTouched` at `edit_session.cpp:333`, `:340`). Pass a `DocumentDelta` (changed ids, inserted, removed, moved) to the model. It then emits `dataChanged` for changed rows and `rowsInserted`/`rowsRemoved` for structure. A reset stays only for tab switches and loads.
- **Risk:**
  - Hidden blocks, groups and generated runs are derived from neighbours. A delta must recompute them locally, or fall back to a reset when a structural marker changes.
  - Collides with #859, the typed row kinds of the `.hss` Grid (ADR 0036), and #1667's minimap. Both are beta.8 and will read the same rows. Do it before or with them.
  - No plugin API impact.
- **Rust:** no. It is a Qt model; it moves only with cxx-qt Track B, and #1311 is in Future.

## GRID-2: the painted Grid repaints the whole item into an image on every change, and per-cell text layout is never cached

- **Where:**
  - `src/ui/line_grid.h:39`: `class LineGrid : public QQuickPaintedItem`. There is no `setRenderTarget` anywhere in `src/ui`, so the target is the default Image.
  - `src/ui/line_grid.cpp:99-118`: every `dataChanged` calls `update()` on the whole item, whatever the range.
  - `src/ui/line_grid.cpp:895-904`: each `setContentY` (every wheel step) calls `update()`.
  - `src/ui/line_grid.cpp:1198-1397`, `paint()`:
    - `:1207` calls `layoutWidths()`. That goes to `widthsFor` (`:911-952`), which builds a `QFontMetricsF` and makes about `c` `horizontalAdvance` calls plus `c` translated `headerData` lookups.
    - `:1219` elides every header title on each paint.
    - `:1228-1231` builds two `QVariantList`s from `headerData` on each paint.
    - `:1233` calls `QFontDatabase::systemFont(FixedFont)` on each paint.
    - `:1240-1390` makes about 20 `idx.data(role)` `QVariant` reads per row, through the `QSortFilterProxyModel`.
    - `:1300` reads `m_model->index(row, mc).data().toString()` per cell.
    - `:1355-1356` calls `QFontMetricsF(painter->font()).elidedText(text, …)` per cell. That shapes the full string.
    - `:1123-1149`, `:1174-1196` and `:1084-1109` measure `horizontalAdvance(text.left(start))` once per spell, review or comparison mark. That shapes the prefix again for every mark.
  - Hover: `:733-768`. Each mouse move calls `dividerAt`, then `columnAt`, then maybe `cellRect`. Each of those calls `layoutWidths()` again.
- **What happens:**
  - Any change repaints the whole item: one-pixel scroll, selection, the draft row per keystroke, on-frame changes during playback. The repaint goes into a full-size `QImage`, which is then uploaded as a texture.
  - Each paint redoes text shaping for every visible cell. Nothing is cached between frames.
- **How often:** per frame while scrolling, per keystroke (the draft row's `dataChanged`), per selection change, and per on-frame change during playback (GRID-11).
- **What the user sees:** scroll jank on long or tag-heavy Lines, and at HiDPI. Typing latency also grows, because each keystroke repaints the whole Grid. This blocks #1667's goal: "a 200 000-line file scrolls without dropped frames".
- **Evidence:**
  - Proved: the default Image target, the whole-item `update()`, and every per-row and per-cell call listed above.
  - Inferred: shaping is the dominant cost for long karaoke or drawing Lines. Upload size is `width × height × DPR² × 4` bytes per update.
  - Work per paint is `v × (≈20 QVariant role reads + c × (1 data read + 1 elide + 1 drawText)) + Σ marks × prefix shaping + c × (header elide + widths)`. Shaping scales with `L`.
- **Impact:** high. It is the frame cost of the main view, and it is a gate for #1667.
- **Measure:**
  - Partly covered: `ui.grid_paint.50k_lines.1280x720` in `tests/perf/ui_perf.cpp`. That benchmark paints the raw model, not the proxy. Its Lines are about 30 characters, with no spell, review or comparison marks, and it skips the texture upload.
  - Add variants:
    - through `LineFilterModel`;
    - with 300-character tagged Lines;
    - with spell marks on, using a fake `TagSpelling` that marks every third word.
  - In the app: QML profiler scene graph timings while wheel-scrolling the #1664 file at 1× and 2× DPR.
- **Fix sketch:**
  - Local, now:
    - cache `layoutWidths()`, recomputing it on `headerDataChanged`, resize and `columnWidths` changes;
    - cache the header colour lists and the mono font;
    - repaint only the changed rows' rectangles when the range is small. `QQuickPaintedItem::update(rect)` with an FBO target keeps the old pixels.
  - Local, next: a per-row text cache. Use `QCache<(LineId, column, width, font), QStaticText or QTextLayout>`, cleared on `dataChanged` for that row. Mark positions can then be read from the cached layout's `cursorToX` instead of reshaping prefixes.
  - Deeper: the `GridRows` module in Design gives the painter one plain struct per row instead of 20 `QVariant` reads. Later, a scene graph item: row background rects plus cached glyph nodes, scrolled by moving a transform node rather than re-rasterising.
- **Risk:**
  - Visual parity: theme colours, high contrast, elision and the label dot snapping (`:1018-1022`).
  - Accessibility reads `cellText`, which is unchanged.
  - #1667 must not copy this per-paint path for the minimap. Its card already asks for a cached image.
- **Rust:** later. The painting is Qt Quick, and it only moves through the cxx-qt fork (Track B, Q793).

## GRID-3: the spell-check walk is quadratic in the number of Lines

- **Where:**
  - `src/application/spell_checker.cpp:586-592`: `lineText()` calls `document.lines()` and `spellsTranslation(document)` on every call.
  - `src/application/spell_checker.cpp:594-632`: `findNextMisspell` loops `for (std::size_t i = m_lastLine; i < lines.size(); ++i)` and calls `lineText(document, i)` once per Line.
  - `src/core/ass_load.cpp:19-27`: `Document::lines()` builds a new vector of all `n` pointers by walking every section's records.
  - `src/application/spell_checker.cpp:109-119`: `activeRow()` is a linear scan.
- **What happens:** "Next" in the Spell checker panel scans forward from the active Line. Each Line visited rebuilds the full `lines()` vector and re-reads Script Info for TLMode. A walk over `m` clean Lines costs `m × n` pointer pushes plus `m` allocations of `8n` bytes.
- **How often:** per "Next", "Ignore" and "Replace", and on restart.
- **What the user sees:** on a large file with few misspellings, one "Next" freezes the app. At `n = 200 000` and `m ≈ n`, that is on the order of 4×10¹⁰ pointer pushes (inferred from the formula).
- **Evidence:**
  - Proved: the loop calls `lineText` per row, and `lineText` calls `lines()`.
  - Inferred: the freeze length. Not measured.
- **Impact:** high on large files, and the fix is trivial.
- **Measure:** not covered (`spelling_perf.cpp` calls `checkTextAndBrackets` directly). Add `spelling.walk_next.{5k,50k}`: build an `EditSession` with clean Lines and one misspelling at the end, then time one `SpellCheckWalk::next`.
- **Fix sketch:** local. Hoist `lines` and `spellsTranslation(document)` out of the loop. Pass `const LineRecord &` into a `lineText` overload. Same for `next()`, which calls `lineText` again at `:648-649`.
- **Risk:** none to behaviour. Collides with no open card.
- **Rust:** no. It is a small loop over the Document; it moves with the application layer.

## GRID-4: a selection change costs O(n) or worse, and sparse selections are quadratic

- **Where:**
  - `src/ui/line_table_model.cpp:473-486` and `:536-549`: `setSelection` emits one `dataChanged` per contiguous run of changed rows.
  - `src/ui/line_grid.cpp:111-118`: each `dataChanged` carrying `SelectedRole` or `ActiveRole` calls `stateChanged()`.
  - `src/ui/line_grid.cpp:823-863`: `stateChanged` calls `announceState`, which always calls `hiddenSelectedCount()` (`:851`). It runs even when no screen reader is on.
  - `src/ui/line_table_model.cpp:1071-1082`: `hiddenSelectedCount` calls `rowOf` plus `passes(row)` for each selected id. `passes` runs the predicate `std::function` and, when filter text is set, `matchesText` with the regex from GRID-5.
  - `src/ui/shell_controller.cpp:197-216`, `:220-228` and `:259-271`: `ShellController::setSelection` scans every folded run, then `countSelection` calls `actionLines()`. That walks all proxy rows, then builds a `std::set` of them.
  - `src/app/application.cpp:3959-3969`: `gridSelection()` builds a vector of every LineId plus `displayedLines()` (all proxy rows) for each arrow key, click and drag step.
  - `src/application/grid_selection.cpp:12-22`: `documentIndex` and `displayedIndex` are linear finds. `:34-57`: `displayedFrom` with a hidden origin calls `documentIndex` inside a loop over displayed rows, which is `O(n²)`.
  - `src/app/application.cpp:3971-3989`: `applySelection` also calls `templateEditor().refresh()`, `refreshVideo()` and `followEditingLine()`.
- **What happens:**
  - Even a plain arrow key builds two `n`-long id vectors, walks the proxy twice and builds a `std::set` of `n` ids.
  - A sparse selection makes `r` runs. Each run triggers `hiddenSelectedCount`, which is `O(s)`, so the change costs `O(r × s)`. Select Lines by style or actor, Ctrl+A over a sparse selection, or clearing one all produce many runs.
- **How often:** per arrow key, per click, per drag step and per select command.
- **What the user sees:** lag when holding an arrow key on big files. A hang after selecting every Line of a style that alternates with others.
- **Evidence:**
  - Proved: the call chain and the unconditional `hiddenSelectedCount`.
  - Inferred: at `n = 50 000`, alternating rows give `r ≈ s ≈ 25 000`, so about 6×10⁸ predicate calls per change. With filter text, each of those runs a regex.
- **Impact:** high. It runs on every navigation, and the worst case is a hang.
- **Measure:**
  - `ui.grid_filter.select_all_toggle.50k_lines` exists but misses this. Its grid is attached to the raw model, not `LineFilterModel` (`hiddenSelectedCount` returns 0 there), and its selection is contiguous.
  - Add `ui.grid_select.alternate_rows.50k_lines`: a `LineGrid` on a `LineFilterModel`, toggling between one Line and every other Line.
  - Add `ui.shell.arrow_key.{50k,200k}`, timing `Application::selectLine` without media.
- **Fix sketch:**
  - Local: only compute `hiddenSelectedCount` in `announceState` when `QAccessible::isActive()`.
  - Local: have `setSelection` emit a single `dataChanged(minRow, maxRow, roles)`. The Grid repaints everything anyway (GRID-2).
  - Local: cache `actionLines()` and `displayedLines()` until the next proxy `layoutChanged` or `modelReset`, or keep a row→id vector in the proxy.
  - Local: give `GridSelection` an `absl::flat_hash_map<LineId, int>` index, built once per Document revision.
  - Deeper: the selection as a row bitset in `GridRows` (Design).
- **Risk:** the accessibility announcement must still fire with the right counts. `grid.changeActiveOnSelection` behaviour stays.
- **Rust:** no.

## GRID-5: the Grid filter re-filters every row on each keystroke, with a regex and five string conversions per row

- **Where:**
  - `src/ui/GridFilterField.qml:24`: `onTextEdited: bar.shell.gridFilterText = text`, with no debounce.
  - `src/ui/shell_controller.cpp:33-41`: `setGridFilterText` calls `m_shown.setText`, then `countSelection` (GRID-4).
  - `src/ui/line_table_model.cpp:1011-1019`: `setText` runs a full `beginFilterChange`/`endFilterChange` pass.
  - `src/ui/line_table_model.cpp:572-583`: `matchesText` makes up to five `QString::fromUtf8` copies (text, translation, actor, effect, style). It also runs `swapTags`.
  - `src/ui/line_table_model.cpp:37-44`: `swapTags` converts `QString` to `std::u16string`, runs a PCRE2 `replaceAll`, then converts back to `QString`.
- **What happens:** each typed character re-tests all `n` Lines. Each test allocates up to 5 `QString`s plus 2 `u16string`s, runs a regex replace and does case-insensitive `contains`. The same pass runs again on every model reset (GRID-1) while the filter is set.
- **How often:** per keystroke in the filter field, and per commit while a filter is active.
- **What the user sees:** typing lag in the filter field on large files, and slower commits while filtered.
- **Evidence:**
  - Proved: the call chain, the lack of a debounce and the per-row conversions.
  - Inferred: per-keystroke cost is linear in total text size, `Σ L` over all Lines.
- **Impact:** medium to high. It is a direct typing path, and it scales with file size.
- **Measure:** not covered. Add `ui.grid_filter.type_query.50k_lines`, which calls `LineFilterModel::setText` with "l", "li", "lin", "line" on tagged Lines.
- **Fix sketch:**
  - Local: debounce the field by 100–150 ms.
  - Local: replace the regex with a plain brace or angle-bracket skipper. The pattern is `{[^{]*}`, which a hand loop matches exactly.
  - Local: cache a per-row lowercase search key, with tags removed and fields joined. Build it lazily and drop it with the row's other caches.
  - Local: search the cached key with `QStringView::contains`.
- **Risk:**
  - Matching must stay the same, including SRT `<…>` tags and TLMode translation search.
  - The active Line pin (`pinActive`) stays.
  - Low risk otherwise.
- **Rust:** no.

## GRID-6: each keystroke in the edit box re-reads about 70 properties, and many of them rescan the whole Document

- **Where:**
  - `src/ui/line_editor_controller.cpp:977-1105` calls `editDraft`, then `refresh()` (`:844-862`), which emits `changed`.
  - `src/ui/line_editor_controller.h:39-110`: 60+ `Q_PROPERTY`s share `NOTIFY changed`.
  - `src/ui/line_editor_controller.cpp:96-102`, `:669-680` and `:2441-2450`: `record()`, `sessionRecord()` and `committedRecord()` call `document().lines()` (an `O(n)` vector), then do a linear find and copy a `LineRecord`. The file has 104 call sites of these.
  - `src/application/edit_session.cpp:30-36` and `:308-318`: `findLine` and `draftRecord` do the same `lines()` scan.
  - `src/ui/line_editor_controller.cpp:2516-2550`:
    - `styleNames()` calls `decodeStyles`, then sorts with a `QCollator`;
    - `styleIndex()` calls `styleNames()` again;
    - `styleMargins()` calls `decodeStyles` again.
    - `LineInspector.qml:424-544` binds them, so one keystroke makes 5 `decodeStyles` calls.
  - `src/core/style.cpp:256-279`: `decodeStyles` walks every record of every section, Lines included.
  - `src/ui/line_editor_controller.cpp:2307-2321`: `historySteps()` builds one `QVariantMap` per undo step, up to 500. `HistoryPanel.qml:83` uses it as a `ListView` model, so the delegates are rebuilt.
  - `src/app/application.cpp:2153-2165`: the app's `changed` handler calls:
    - `shell().setDraft(session->draftRecord())`, another `lines()` scan;
    - `m_editRefresh`, then `refreshVideo`, which is outside this area;
    - `refreshAudio()`.
  - `src/app/application.cpp:1900-1930`: when audio is open, `refreshAudio` calls `shownLines()` (`:4120-4125`). That is `actionLines()` over all proxy rows plus a `std::set`, then a span for every Line.
- **What happens:** one character costs about `K × n` pointer pushes, `K` `LineRecord` copies, `5 × (records)` style-decode steps, a sorted style list, a history list rebuild and, with audio open, `O(n log n)` for the audio spans. `K` is the number of `record()` calls made by the re-read getters. It is not counted exactly here; it is in the tens.
- **How often:** per keystroke in the text, translation, actor, effect, time or margin fields.
- **What the user sees:** typing latency that grows with file size. It is worse with the Line inspector, the History panel or audio open.
- **Evidence:**
  - Proved: each getter's scan, the shared `NOTIFY`, the QML bindings, and the app handler's calls.
  - Inferred: `K` is in the tens. Total latency is not measured.
- **Impact:** medium. It is the main typing path, though each scan is cheap per element.
- **Measure:** not covered. Add `ui.editor.keystroke.{5k,50k,200k}`: drive `LineEditorController::textEdited` in a QtQuick test with `LineInspector` and `HistoryPanel` loaded. Count `Document::lines()` calls with a test hook, and time the frame.
- **Fix sketch:**
  - Deeper module: see Design, the active Line snapshot. It caches the active record, the committed record and the draft record, keyed on session serial, revision and draft version. The 104 call sites then read a reference.
  - Local: a `LineId → index` map in `EditSession`, rebuilt per revision, so `findLine` is `O(1)`. This is outside the area, in the edit session module; coordinate.
  - Local: cache `styleNames` and `styleMargins` per revision.
  - Local: split `changed` into `fieldsChanged`, `listsChanged` and `historyChanged`, so typing does not rebuild the style, actor, effect and history models.
  - Local: have `refreshAudio` skip rebuilding all spans when only the draft text changed. It only needs `setActiveText`.
- **Risk:**
  - Property names stay; QML is unchanged.
  - The split signals must still cover every case the single `changed` did. Tests in `tests/ui` read many of these properties.
- **Rust:** no.

## GRID-7: find and replace in files runs serially on the GUI thread

- **Where:**
  - `src/app/application.cpp:6420` and `:6428` call `find.findInFiles(s)` and `find.replaceInFiles(s)` directly.
  - `src/application/find_replace.cpp:1429-1483`: the "threads" loop (`:1463-1477`) only slices the list. It calls `findReplaceInFile(paths[at], find)` one file at a time on the caller's thread.
  - `src/app/application.cpp:498`: the host's `readFile` reads synchronously.
- **What happens:** every matching file under the folder is read, decoded, searched and, for Replace, written before control returns. That optionally includes subfolders.
- **How often:** per Find or Replace with Scope = Folder.
- **What the user sees:** the app freezes for the whole search, which can be long on a big subtitle folder or a slow drive. It also feeds APP_HANG.
- **Evidence:**
  - Proved: the call is synchronous and serial.
  - Inferred: freeze length is `Σ file size` read and decode time.
- **Impact:** medium. The feature is used less often, but the freeze is total.
- **Measure:** not covered. Create a folder with 500 generated `.ass` files and time `FindReplace::findInFiles` with a fake host that reads from disk.
- **Fix sketch:**
  - Local: run `findReplaceInFile` for each path on a worker pool. `FindReplaceHost::readFile` must be thread-safe, or the bytes can be read on the worker.
  - Post results and questions back to the GUI thread, and offer Cancel. The `MUST KILL` total bug at `:1460` should be fixed in the same change.
  - Small extra: `nextIn` (`:724-753`) lowercases the needle and the whole Line on every call. `findPrevious` rebuilds `places()` for the whole Document on each press (`:764-788`). Both are linear and only matter on very large files.
- **Risk:**
  - Replace in files writes user files. The write order, the per-file outcome and "Replaced N times" must stay the same.
  - The `FindQuestion` prompts must be ordered on the GUI thread.
- **Rust:** later. The file pass is Qt-free and reads untrusted bytes, and replaced output can be checked against a byte oracle. But it depends on PCRE2 (Q783 keeps it in C) and on the subtitle readers. Move it with the application layer.

## GRID-8 (memory): the Grid model holds a second copy of every Line, and the reference a third

- **Where:** `src/ui/line_table_model.h:217-231` defines `Row { core::LineRecord line; … }`. `src/ui/line_table_model.cpp:396-404` copies each `LineRecord`. `src/ui/shell_controller.cpp:65` and `:77` do it for the target and the reference.
- **What happens:**
  - The `EditSession` owns the Document. The Grid model keeps its own deep copy of every `LineRecord`, with all its strings and vectors.
  - Rows that have been painted add lazily filled caches: `shownText` is UTF-16, about `2 × L` bytes, plus `QVariantList` marks.
  - Every reset (GRID-1) frees all of this and allocates it again.
- **How often:** resident for the document's life. Re-allocated per commit.
- **What the user sees:** higher RSS on big files, and heap churn on each commit.
- **Evidence:**
  - Proved: the copy.
  - The extra memory is `n × sizeof(Row) + Σ heap(text, translation, style, actor, effect, outerGroups, extradataIds, extra)` per model. The same applies to the reference with `n_ref`.
- **Impact:** medium. It is one more copy of the document on top of others. Undo is the much larger holder; see "Outside this area".
- **Measure:** heaptrack on opening the #1664 file. Compare peak RSS with and without the Grid shown. Not covered by `tests/perf`.
- **Fix sketch:**
  - Deeper: `GridRows` stores `const LineRecord *` plus row-local derived data. Pointers into the session's current state are repointed in `O(n)` (no copies) when the revision changes, or patched by the delta from GRID-1.
  - The draft row keeps its own copy, as now (`setDraft`).
  - Needs a lifetime rule: the model must refresh before any session state it points into is freed. `EditSession` drops old states in `pushState` (`edit_session.cpp:336-340`).
- **Risk:** a dangling pointer if refresh ordering slips. Guard with the session serial and revision checked in `data()`.
- **Rust:** no.

## GRID-9: the spell checker starts and loads dictionaries on the GUI thread, and each background load resets the Grid

- **Where:**
  - `src/app/application.cpp:2803`: `refreshViews` calls `spellChecker(window)` for every window.
  - `src/app/application.cpp:5698-5735`: `spellChecker()` calls `initialize()` on first use.
  - `src/application/spell_checker.cpp:278-306`, `initialize`:
    - loads the primary Hunspell dictionary and the user and project words synchronously;
    - lists every dictionary folder;
    - reads the `.aff` of each other dictionary that is not in the scripts table (`scriptsOf`, `:66-90`).
  - `src/application/spell_checker.cpp:329-343`: `poll(…, wait=true)` blocks on a background load.
  - `wait=true` is used by:
    - the walk (`:605`, `wordCheck(true)`);
    - `editorMisspellAt` (`application.cpp:5937`);
    - `suggestions()`.
  - `src/app/application.cpp:5694-5695`: every finished background load runs `spellingRefresh()`, which runs a full `refreshViews()` (GRID-1).
- **What happens:**
  - The first `refreshViews` after opening a file blocks while Hunspell loads the primary dictionary.
  - A right-click on a word in another script can block until that script's dictionary loads.
  - Each secondary dictionary that finishes loading triggers a full refresh of every view.
- **How often:** once per start, language change or user dictionary change. Then once per secondary dictionary loaded, and per right-click while one is loading.
- **What the user sees:** a pause on first open or language change. A short re-layout of everything as each dictionary arrives.
- **Evidence:**
  - Proved: the call sites and the `wait=true` uses.
  - Load times are measured by `perf.spelling` (`spelling.load.*`, `spelling.start`); this audit has no numbers from it.
- **Impact:** medium. It is a startup and open-path stall that #1664 lists, under "spellcheck after first paint".
- **Measure:** already covered by `spelling.load.<symbol>` and `spelling.start` in `tests/perf/spelling_perf.cpp`. Also time `refreshViews` on the first open with spell check on versus off.
- **Fix sketch:**
  - Local: start the primary load on a worker, the way secondaries already load (`startLoad`). Until it is ready, `ready()` is false and the Grid shows no marks.
  - Local: on load, drop only the spell caches (`SpellMarksRole` over `TextColumn`) and re-mark the edit box. Do not call `refreshViews`.
  - Local: `editorMisspellAt` can use `wait=false` and offer "loading…" instead of blocking.
- **Risk:**
  - A user who types before the dictionary loads sees marks appear late. That is the same as secondaries today.
  - `SpellChecker` is used from one thread; keep it that way, with only the loader on the worker.
- **Rust:** no. Hunspell stays C behind its interface (Q783). The checker is a small cache around it.

## GRID-10: the Styles panel rebuilds its whole list after every commit

- **Where:**
  - `src/app/application.cpp:2856`: `refreshViews` calls `m_styleManager->documentEdited()`, which emits `documentChanged`.
  - `src/ui/StylesPanel.qml:44-72`: `reload()` calls `styles.panelRows(shellWindow)`, then JS `map` and `Object.assign` over every row, then replaces `rows`. That replaces the `ListView` model at `:155`, so all delegates are recreated. It also re-derives `StyleFontCheck.families` (`:74-77`).
  - `src/app/style_manager_controller.cpp:319-345`: `panelRows` walks every Line, hashing its style name, and builds one `QVariantMap` per Style.
- **What happens:** with the panel live, every commit costs `O(n)` hashing plus one delegate per Style, and a font check per family.
- **How often:** per commit (GRID-1), while the panel is live.
- **What the user sees:** extra commit latency, and the list can flicker or lose its scroll position on big style lists.
- **Evidence:**
  - Proved: the call chain.
  - Inferred: the cost is small next to GRID-1 until `n` is large.
- **Impact:** low to medium.
- **Measure:** QML profiler on Enter with the Styles panel open on a 200-Style, 50k-Line file.
- **Fix sketch:**
  - Local: skip `reload` when the rows are unchanged (a cheap compare in C++, returning a revision).
  - Local: count Lines per Style only when a style name or the Line set changed, using the GRID-1 delta.
  - Local: move the rows to a `QAbstractListModel` with `dataChanged`.
- **Risk:** the chosen-row behaviour (`reloading` guard) must stay. Coordinate with #1663 (panel padding and empty state).
- **Rust:** no.

## GRID-11: on-frame marks during playback repaint the whole Grid and rebuild all tick items

- **Where:**
  - `src/ui/line_table_model.cpp:773-789`: `setLinesOnFrame` calls `emitLinesChanged(changed, {OnFrameRole})`.
  - `src/ui/line_grid.cpp:111-118`: that triggers a whole-item `update()` and `updateOnFrameTicks()` (`:137-154`). The latter does a proxy `mapFromSource` per on-frame Line, then sorts.
  - `src/ui/GridScrollBars.qml:50-61`: a `Repeater` over `onFrameTicks`. A new list destroys and recreates every tick `Rectangle`.
- **What happens:** whenever the set of Lines on the current video frame changes during playback, the Grid fully repaints (GRID-2) and the tick items are rebuilt.
- **How often:** per subtitle boundary during playback. Dense typesetting can change the set on most frames.
- **What the user sees:** extra GUI-thread work during playback, competing with video presentation.
- **Evidence:**
  - Proved: the call chain.
  - Inferred: the cost per boundary is one full Grid paint.
- **Impact:** low to medium. It is bounded by GRID-2's per-paint cost.
- **Measure:** play a dense typeset file with the Grid visible. Use the QML profiler, and count `LineGrid::paint` calls per second.
- **Fix sketch:** this falls out of GRID-2's per-row repaint. The ticks should move into #1667's cached minimap image, which the card already lists as "on-frame lines".
- **Risk:** none beyond GRID-2. Fold into #1667.
- **Rust:** no.

## GRID-12: the edit box highlighter re-highlights up to three times per keystroke, and underlines one character at a time

- **Where:**
  - `src/ui/editor_highlighter.cpp:21-42`, `highlightBlock`: wave-underline ranges are applied per character, with `format(i)` and `setFormat(i, 1, …)`.
  - `:64-71`: `setRanges` calls `rehighlight()` immediately.
  - `:82-89` and `:106-118`: `setRuns` calls `rehighlightLater()`.
  - `src/ui/Main.qml:5409-5413` and `:5618-5629`: per keystroke, `refreshMarks()` sets `ranges`, and the `runs` binding calls `colourRuns(role, text)`. `QSyntaxHighlighter` also re-highlights on its own on `contentsChange`.
- **What happens:**
  - One keystroke can highlight the field's block three times: the automatic pass, the `setRanges` pass and the queued `setRuns` pass.
  - Each pass re-lays out the block.
  - The underline loop is `O(misspelled characters)` `setFormat` calls.
- **How often:** per keystroke.
- **What the user sees:** nothing on normal Lines. Lag on very long Lines, such as `\p` drawings or template Lines of thousands of characters.
- **Evidence:**
  - Proved: the three triggers and the per-character loop.
  - Cost per keystroke is about `3 × O(L)` layout plus `O(misspelled chars)`.
- **Impact:** low. It only matters on long Lines.
- **Measure:** a QtQuick test typing into a 5 000-character drawing Line. Count `highlightBlock` calls per keystroke.
- **Fix sketch:**
  - Local: make `setRanges` use `rehighlightLater()` too, so one queued pass covers both.
  - Local: apply each range as one `setFormat` per span between run boundaries.
- **Risk:** the comment at `:104` says formatting re-notifies the field's text. Keep the queued path. `appliedRanges()` and `appliedColours()` are test hooks and must still match.
- **Rust:** no.

## GRID-13: fitting a column measures every row on the GUI thread

- **Where:** `src/ui/line_grid.cpp:383-402`. `fitColumn` loops over all rows. Each row reads `data()`, `FoldRole` and `GroupDepthRole` through the proxy, then calls `horizontalAdvance(text)`.
- **What happens:** double-clicking a column divider shapes the text of all `n` rows.
- **How often:** per double-click on a divider.
- **What the user sees:** a freeze on big files, mostly for the Text column. It is `O(Σ L)` shaping.
- **Evidence:** proved by the loop.
- **Impact:** low. It is rare, but it is a full freeze.
- **Measure:** time `fitColumn(textColumn)` on the 50k-Line `ui_perf` document.
- **Fix sketch:** local. Pre-select candidate rows by character count, for example the top 200 by `L`, and measure only those. Or cap the scan and stay inside the visible window plus the longest rows.
- **Risk:** the fitted width can differ slightly with proportional fonts. Accept, or measure the top candidates exactly.
- **Rust:** no.

## GRID-14: a screen reader reading the selection after Select all creates one accessible cell per selected cell

- **Where:** `src/ui/line_grid_accessible.cpp:328-335`. `selectedCells()` loops rows × columns and calls `cellAt` for each. The cache is an LRU (`:142-170`), so `s × c` cells are registered and then evicted.
- **What happens:** with a screen reader active, a select-all on `n` Lines creates and deletes up to `n × c` `QAccessibleInterface`s.
- **How often:** when assistive technology asks for selected cells.
- **What the user sees:** a long stall for screen-reader users on large files.
- **Evidence:**
  - Proved: the loop.
  - Inferred: AT-SPI and UIA do query this after selection events.
- **Impact:** low. It only happens with assistive technology on, but then it is severe.
- **Measure:** a QtTest with `QAccessible::setActive(true)` that calls `selectedCells()` after select-all on 50k Lines.
- **Fix sketch:** local. Cap `selectedCells` at the visible rows, or return the active row's cells plus the count through `selectedCellCount`. Qt's own views cap similar lists.
- **Risk:** accessibility behaviour. Check with Orca and NVDA.
- **Rust:** no.

---

## Outside this area (flagged for the coordinator)

- **Undo holds whole Document copies, including the source bytes.**
  - `EditSession` keeps up to 500 `State`s, each a full `core::Document` (`edit_session.h:89`, `:224-231`, `:242`).
  - Every command starts from `core::Document next = document();` (`edit_session.cpp:378`, `:424`, `:522`).
  - `Document` holds `SourceText m_source` (`document.h:306`), and `SourceText` owns `std::vector<std::byte> bytes` (`:32-35`).
  - So every commit copies the original file bytes. Peak history memory is about `min(steps, 500) × (source bytes + Σ record heap)`.
  - For #1664's 100 MB file, each committed Line edit adds about 100 MB plus the records. This is in the earlier Rust audit (§2.2, "No incident yet"). It becomes the top memory risk once #1664 makes 100 MB files openable. It also makes every commit pay a deep copy before GRID-1's reset.
  - Suggest: share `SourceText` with a `shared_ptr<const>` now. It is immutable by its own comment. Structural sharing of records can come later.
- **`Document::lines()` allocates a fresh vector per call** (`src/core/ass_load.cpp:19-27`). It is called hundreds of times per user action across the app, including inside loops (GRID-3 and GRID-6). A cached, revision-keyed line index on `Document` or `EditSession` would remove a whole class of `O(n)` and `O(n²)` costs.
- **Renderer re-encode per keystroke:** `m_editRefresh` calls `refreshVideo` on each `changed` (`application.cpp:1480-1483`, `:2158`). That is the VIDEO area.

## Design: deeper modules

The Grid's cost spreads because two modules are shallow:
- `LineTableModel` exposes 30 magic-int and `QVariantList` roles and is rebuilt from scratch.
- `LineEditorController` exposes 60+ properties, each re-deriving the active Line from the Document.

Callers pay the cost again and again: `LineGrid`, `LineFilterModel`, `ShellController`, `Application` and QML.

1. **`GridRows`: one row store behind the Grid.**
   - Interface:
     - `reset(const Document&, revision)`;
     - `apply(const DocumentDelta&)`;
     - `rowCount()`;
     - `const RowView &row(int)`;
     - `selection()` as a row bitset plus an active row;
     - `searchKey(int)`;
     - `spellMarks(int)`.
   - `RowView` is a plain struct:
     - id, row kind (the `RowKind` that #1667 and #859 ask for);
     - the flags and colour slot;
     - the shown strings;
     - the measures.
   - Seam: `EditSession` produces `DocumentDelta`. The data already exists in `Command::touches` and `recordTouched`. `LineTableModel` becomes a thin adapter for QML and accessibility. `LineGrid` and the #1667 minimap read `RowView` directly.
   - What moves behind it:
     - the copies (GRID-8);
     - the derived per-row caches;
     - the filter keys (GRID-5);
     - the selection bookkeeping and the hidden counts (GRID-4);
     - the folded runs.
   - Leverage: GRID-1, 2, 4, 5, 8 and 11 are fixed in one module. Locality: the minimap, the accessible table and the painter stop re-querying roles.
2. **`ActiveLine`: a snapshot of the edited Line.**
   - Interface: `committed()`, `shown()` (with the draft applied), `styles()`, `revision()`. It is invalidated by session serial, revision and draft version.
   - Seam: between `LineEditorController` and `EditSession`. The controller's 104 `record()` call sites read the snapshot.
   - What moves behind it: the `lines()` scans, `decodeStyles`, and the style name sort (GRID-6).
3. **A line index on the session:** `LineId → row`, kept per revision. It sits at the `EditSession` interface, outside this area, and is used by `findLine`, `rowOf` and `GridSelection`.

## Area map

| Module | Files read | Notes |
| --- | ---: | --- |
| Grid model and proxy: `src/ui/line_table_model.{h,cpp}` | 2 | read fully |
| Grid view: `src/ui/line_grid.{h,cpp}` | 2 | read fully |
| Grid accessibility: `src/ui/line_grid_accessible.{h,cpp}` | 2 | cache and selection paths |
| Shell wiring: `src/ui/shell_controller.cpp` (grid parts) | 1 | `refresh`, `setSelection`, `countSelection`, `actionLines` |
| Grid QML: `GridScrollBars.qml`, `GridFilterField.qml`, `GridToolTip.qml`, the `HikariGrid` blocks in `Main.qml` and `ReferenceTray.qml` | 5 | |
| Line measures: `src/ui/line_measures.cpp` | 1 | skimmed; lazy per row, fine |
| Edit box: `src/ui/line_editor_controller.{h,cpp}` (getters, edit, commit), `editor_highlighter.{h,cpp}`, the edit box blocks in `Main.qml` (5150–5640) | 4 | |
| Edit box panels: `LineInspector.qml`, `HistoryPanel.qml` (bindings only) | 2 | |
| Spell check: `src/application/spell_checker.{h,cpp}`, `src/core/spelling.cpp` (outline), `src/backends/legacy_spelling.cpp` (segmenter outline), app spelling wiring | 4 | |
| Find and replace: `src/application/find_replace.cpp` (search, places, replace all, in files) | 1 | |
| Grid selection and filtering: `grid_selection.cpp`, `grid_filtering.cpp` (`isFiltered`), `generated_runs.cpp` | 3 | |
| Styles panel: `StylesPanel.qml`, `style_manager_controller.cpp` (`panelRows`, `documentEdited`) | 2 | |
| App paths: `application.cpp` (`refreshViews`, editor handlers, `applySelection`, `gridSelection`, `refreshAudio`, spell slots, find dispatch) | 1 | grid-related parts |
| Benchmarks: `tests/perf/ui_perf.cpp`, `spelling_perf.cpp`, `CMakeLists.txt` | 3 | |

## Skimmed only

- `src/application/grid_commands.cpp`, `grid_split.cpp` (1 867 lines), `grid_clipboard.cpp`, `grid_groups.cpp` and `grid_translation.cpp`, plus `select_lines.cpp` and `text_commands.cpp`. Only their `lines()` use was counted: 29 calls in the grid files.
- `src/core/spelling.cpp` body (`checkTextAndBrackets`) and the Boost.Locale segmenter (`legacy_spelling.cpp:167-251`). The segmenter builds a `wssegment_index` per Line. `perf.spelling` (`spelling.cached_line`) covers it.
- `SpellCheckerPanel.qml` (678 lines), `SearchTool.qml` and `SelectLinesDialog.qml`, which are UI only.
- The Problems and QC notes lists (`problems_controller.cpp`, `qc_notes_controller.cpp`), which are likely another area. Both expose whole `QVariantList`s on `changed`.
- `line_editor_controller.cpp` beyond the getters and edit and commit paths, which is about 2 000 lines.

## Top 5

1. **GRID-1:** every commit (and each dictionary load) resets and deep-copies the whole Grid model, and the unchanged reference too.
2. **GRID-2:** the painted Grid repaints the whole item into an image on every change, and reshapes every cell's text each frame. This blocks #1667's smooth-scroll goal.
3. **GRID-4:** selection changes are `O(n)` per arrow key and `O(runs × selected)` for sparse selections. The cause is an unconditional `hiddenSelectedCount` per `dataChanged` run.
4. **GRID-3:** the spell-check walk calls `Document::lines()` once per Line it visits, which makes it quadratic.
5. **GRID-5:** the Grid filter runs a regex plus five string copies per row on every keystroke, with no debounce.

## Rust verdict for the area

Not now.
- The Grid model, view, QML wiring and highlighter are Qt Quick. They move only through the cxx-qt fork (Track B, Q777 and Q788), and #1311 is in Future.
- The costs found here are algorithmic: resets, rescans, quadratic loops and missing caches. They are cheaper to fix in place, and a port would carry them over unchanged.
- `find_replace` (the folder pass) and the spelling text scan are Qt-free. They are candidates **later**, together with the application layer:
  - the folder pass reads untrusted files, and its replaced output can be checked against a byte oracle;
  - the spelling text scan's offsets can be compared one to one.
  - Both depend on C libraries that stay in C (PCRE2 and Hunspell, Q783). The scan also depends on ICU-backed word segmentation; a Rust segmenter would need parity tests first.
- The cxx seam would be:
  - `fn find_in_text(text: &[u16], pattern: &Compiled) -> Vec<Span>`;
  - `fn check_text(text: &[u16], format: u8, words: &dyn WordCheck) -> SpellMarks`, with Hunspell staying behind a C callback.
