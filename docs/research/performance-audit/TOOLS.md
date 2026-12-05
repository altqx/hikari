# TOOLS: editing and typesetting tools, and the controllers behind their dialogs

Audit for #1671. Source: `beta7-perf-src` at c0a3032e0, read only. Nothing was built or run. No timing here comes from a run. Sizes are formulas.

"Proves" means the code shows it. "Infers" means a reading that a measurement must confirm.

Symbols:

- **N**: Lines in the Document. **R**: all records (R ≥ N).
- **S**: selected Lines. **k**: Lines a command changes or inserts.
- **K**: keyframes in the open video.
- **F**: frames in the video timebase.
- **G**: Lines a layer build adds (at most `kMaxBuiltLines = 20000`).

Already covered elsewhere, and not repeated here: the Document copy and full encode on each preview (CORE-2, T2), `lines()` allocating (CORE-5, T4), `editLine` scanning from the top (CORE-4, T8), the commit fan-out (T3), and the node form and canvas rebuilds (FX-1, FX-3). This file reports only the tool-side costs on top of those, and the PERF-2 gaps: loops that call `editLine` or `insertLineBefore` per Line but are **missing** from PERF-2's file list (#1677).

## Findings

### TOOLS-1: The Shift Times and Timing postprocessor previews re-plan the whole Document after every pause in typing, and the keyframe snap is O(S × K)

- **Where:**
  - `src/ui/Main.qml:9187-9198`: `editor.onChanged`, `video.onChanged`, `video.onTextsChanged` and `audio.onMarkChanged` each call `shiftTimesPanel.schedule(); postprocessorTool.schedule()`.
  - `src/ui/ShiftTimesPanel.qml:38-45`, `:91-101`: `schedule()` restarts a 120 ms timer, and `refresh()` calls `app.shiftPreview("shift", shellWindow)` when the panel is visible. `TimingPostprocessorPanel.qml` does the same.
  - `src/app/application.cpp:5218-5300` (`shiftPreview`), `:5140-5160` (`shiftContext` copies `video.legacyTimebase()` and `video.keyframes()`).
  - `src/application/shift_times.cpp:154-450` (`planShift`): `:187` `doc.lines()`; `:249-251` a `Shifted` per chosen Line with a copy of its text and `core::toUtf16(line->text)` only for its length; `:244` `u8"," + line->style + u8","` per Line when filtering by style; `:322-331` copies every keyframe into `keyStarts`; `:361` `for (const int key : keyStarts)` inside the per-Line loop.
- **What happens:**
  - Each refresh runs `planShift` over every chosen Line. It copies each Line's text, converts it to UTF-16 to count it, and builds a style key string.
  - With the postprocessor's keyframe snap on (`pp & 8`), every Line walks every keyframe. That is O(S × K) per preview.
  - The 120 ms timer is a debounce. So the preview runs once after each pause in typing in the line editor, once after a seek or a playback stop, and once per audio mark move.
  - Both panels refresh, if both are visible.
  - `shiftPreview` then calls `lines()` again (`application.cpp:5243`) to read up to 8 row texts.
  - What the user sees: a hitch about 120 ms after each typing pause while a timing panel is open on a big file, and a longer one with keyframe snapping on.
- **Evidence:**
  - **Proves:** the triggers, the debounce, the full plan and the nested keyframe loop.
  - **Infers:** the panel counts as `visible` while it sits in a docked tab group behind another tab. Confirm whether KDDW hides the item. If it doesn't, the cost is paid with the panel out of sight.
  - Work per preview ≈ S × (one text copy + one UTF-16 conversion + one style key) + S × K compares with snap on. S = N when the scope is "all Lines".
- **Impact:** high. It is whole-Document work tied to ordinary typing, and the keyframe term is quadratic in practice (50k Lines × 3k keyframes = 150 M compares per preview).
- **Measure:** 50k Lines, a video with K ≥ 2,000 keyframes, the postprocessor panel open with the keyframe snap on and "all Lines". Type 10 characters with pauses. Measure GUI-thread time inside `Application::shiftPreview` per call, with a `QElapsedTimer` probe or `perf record`. No benchmark covers it.
- **Fix sketch:** local.
  - Keyframes are sorted. Replace the inner loop with `std::lower_bound` on `keyStarts` for the start window and for the end window. That is O(S log K), with the same choice rules.
  - Compute `textLength` only when `correctEndTimes > 1`. Build the style filter once as a hash set.
  - The preview should not refresh on `editor.onChanged` unless the active Line or the selection changed. The draft text does not change the plan unless "tag times" is on.
  - Deeper: a `ShiftPlanner` that keeps the plan per (revision, settings, keyframes) and re-plans only the Lines a `ChangeSet` (T3) names.
- **Risk:** the snap tie-break (`std::abs(startResult - cur.start) > std::abs(key - cur.start)`, first wins) must keep its order over a binary search. The 124 timing test cases are the oracle. No format or API change.
- **Rust:** yes, when PERF-2 rewrites `shift_times.cpp`. `planShift` is Qt-free and pure (Document view, settings, timebase, keyframes in; a plan out), and its plan is a value oracle.

### TOOLS-2: Blur and glow layers re-plans every selected Line on each option change, the overlap check is O(sources × N), and the preview copies every Line into a map

- **Where:**
  - `src/ui/BlurAndGlowLayersDialog.qml:24`: `readonly property var status: visible ? (tick, app.checkLayerBuilders(options())) : ({})`. It re-evaluates when any field `options()` reads changes, and on every active-Line change (`:38`, `tick++`). `:121` then restarts a 100 ms timer that calls `setLayerPreview`.
  - `src/app/application_layers.cpp:288-309` (`checkLayerBuilders`), `:311-321` (`layerPreviewDocument`), `:336-360` (`applyLayerBuilders` plans once, then `buildLayerStacks` plans again at `layer_builders.cpp:599`).
  - `src/application/layer_builders.cpp:504-558` (`planLayers`): `:513` `decodeStyles(doc)` over all R records; `:517` a pass over all N Lines; `buildLayers` per selected Line; `:545-557` for each source, a second pass over all N Lines to find covered Lines.
  - `layer_builders.cpp:561-594` (`applyLayerPlan`): `:563-565` `originals.emplace(line->id, *line)` copies **every** Line of the Document into a `std::map`; `:583` one `insertLineBefore` per built layer; `:587` one `editLine` per source.
  - `src/app/application.cpp:2967-2968`: while the preview is on, every `showVideoSubtitles` (each draft keystroke, each commit) calls `layerPreviewDocument` again.
- **What happens:**
  - Each option keystroke runs `planLayers`: a full Style decode, a full Line walk, the layer build for every selected Line, then an S × N overlap scan.
  - 100 ms later, the preview plans again, copies the Document (T2), copies all N Lines a second time into `originals`, and makes G inserts. Each insert scans from the top (CORE-4), so the inserts cost O(G × N).
  - With the preview on, each keystroke in the line editor repeats the whole preview.
  - Apply plans twice.
  - What the user sees: the dialog lags while typing a blur or alpha value on a big selection, and video previews trail behind.
- **Evidence:**
  - **Proves:** the bindings, the double plan, the S × N loop, the map of all Lines and the per-layer inserts.
  - **Infers:** the cost per preview ≈ R (style decode) + N + S × (parse + up to 74 layer copies) + S × N + N × sizeof(LineRecord) (map) + G × N (inserts), plus T2's copy, encode and libass parse.
- **Impact:** high. On a 2,000-Line selection in a 50k-Line file the overlap scan alone is 100 M Line visits per keystroke, and the preview repeats it on every editor keystroke.
- **Measure:** 50k Lines, select 2,000 Lines, open Blur and glow layers with Preview on and one glow plus shadow. Type a blur value digit by digit. Measure `checkLayerBuilders` and `layerPreviewDocument` time per call and the heaptrack peak. No benchmark covers it.
- **Fix sketch:**
  - Local:
    - `applyLayerPlan` reads the sources through `doc.line(id)` (T4) or a map of the S source ids only, not all N.
    - The overlap check sorts the non-source Lines by start once and sweeps: O((N + S) log N).
    - `applyLayerBuilders` passes its plan into `buildLayerStacks` instead of planning again.
    - The dialog binds `status` to a 100 ms debounced call, not to every field change.
  - With PERF-2: `insertLines(anchor, span)` for the built layers, which makes Apply O(N + G).
- **Risk:** the order of built Lines and `covered` rows must stay the same. The layer tests are the oracle. Collides with PERF-3 (the preview feed) and PERF-2. **PERF-2 gap:** `layer_builders.cpp` is not in PERF-2's file list.
- **Rust:** yes, when PERF-2 or PERF-3 reworks it. `buildLayers` is text in, text out over the override-block parser (TOOLS-11), and it fits a byte oracle.

### TOOLS-3: Subtitle comparison re-runs in full on every commit, the Line matching can be O(N₁ × N₂), and each differing pair builds a full LCS table

- **Where:**
  - `src/app/application.cpp:2818`: `refreshViews` calls `refreshComparison()`. `src/app/application_comparison.cpp:50-69` recompares both whole Documents when either revision moved.
  - `src/application/subtitle_comparison.cpp:56-104` (`compareSubtitles`): for each Line i, `for (std::size_t j = lastJ; j < lines2.size(); ++j)` skips Lines that fail the Times, Styles or Selections filters. It advances `lastJ` only on a match.
  - `:91-96`: `comparedText` converts both texts to UTF-16, and `codePoints` makes a UTF-32 copy of each.
  - `:160-181`: `compareElements` allocates a `(l1 + 1) × (l2 + 1)` table of `std::size_t` for every matched pair whose texts differ.
- **What happens:**
  - Every commit in either compared Document recompares everything: both `lines()` vectors, the matching and the diffs.
  - When a Line of the first Document has no partner (for example "compare by times" after one file was shifted), the inner loop scans every remaining Line of the second Document. Many unmatched Lines make it O(N₁ × N₂).
  - Each differing pair costs O(l1 × l2) time and 8 × (l1 + 1) × (l2 + 1) bytes. Two 300-character Lines take about 720 KB.
  - What the user sees: Enter and every edit lag while a comparison is on, worst with "compare by times" on files that drift apart.
- **Evidence:**
  - **Proves:** the full recompare per revision, the scan without a bound, and the table per pair.
  - **Infers:** how many Lines go unmatched in real comparisons. Two translations of one episode with retimed Lines are the common case.
- **Impact:** high while a comparison is on. It is per commit, and the matching is quadratic in the bad case.
- **Measure:** two 20k-Line files, the second shifted by 1 s on every tenth Line. Compare by times. Time `Application::refreshComparison` after one commit. No benchmark covers it.
- **Fix sketch:**
  - Local:
    - With Times on, index the second Document by (start, end) once per revision. Each i then looks up its candidates in O(1) instead of scanning, with the same "first j ≥ lastJ" rule.
    - Use a two-row LCS for the length and Hirschberg (or Myers with a trace) for the marks. That cuts memory from O(l1 × l2) to O(l1 + l2).
    - Cache each pair's marks by both Lines' `changeVersion`, so a commit re-diffs only the edited Lines.
  - Deeper: the comparison listens to T3's `ChangeSet` and re-matches only the touched range.
- **Risk:** the matching order is legacy behaviour (`lastJ` advances only on a match). The marks must stay identical; the comparison tests are the oracle. CORE-14b (`wordDiff`) has the same table shape, so one shared diff kernel fixes both.
- **Rust:** yes. It is Qt-free, CPU-bound, and outputs plain marks that a value oracle can check. A shared Rust diff crate could also take `word_diff` (CORE-14b) and `file_diff` (TOOLS-5).

### TOOLS-4: Interpolate lines re-plans per keystroke, numbers rows with a map of all N Lines, and its preview edits Lines one by one into a full copy

- **Where:**
  - `src/ui/InterpolateLinesWindow.qml:26-29`, `:65-66`, `:206-221`: `replan()` runs on each `textEdited` of the acceleration field, on each toggle, and on each active-Line or target change.
  - `src/app/application_interpolate.cpp:82-134` (`interpolationPlan`): `selectedRun` (`interpolate.cpp:698-720`: `decodeStyles` plus a pass over all Lines), `plan`, then `:93-96` `std::map<core::LineId, int> rows` with one node per Line in the Document, only to print the first, last and changed row numbers. Then `showVideoSubtitles()`.
  - `src/app/application.cpp:2979-2982`: while the preview holds texts, `templated = *session->document()` is a full copy, and each previewed text goes in by `editLine` (O(k × N)).
- **What happens:** per keystroke in the dialog: a Style decode, a full walk, N map inserts (one heap node each), then a Document copy, k scans from the top, a full encode and a libass parse. While the dialog stays open with a plan, every editor keystroke repeats the copy and the k × N edits.
- **Evidence:** **proves** the triggers, the map and the per-Line edits. **Infers** the share of the time each part takes.
- **Impact:** medium. Interpolation runs on small selections, but the map and the copy scale with N, not with the selection.
- **Measure:** 50k Lines, select 30 Lines, open Interpolate with video. Type an acceleration value. Time `interpolationPlan` and `showVideoSubtitles` per keystroke. No benchmark.
- **Fix sketch:** local. Number rows with T4's `row(id)`, or with one pass that stops after the last run id. Feed the preview through PERF-3's overlay (`previewChanged`) instead of a copy plus `editLine`. Debounce `replan` by 100 ms, as the layers dialog does.
- **Risk:** none for formats. Collides with PERF-3.
- **Rust:** later. The planner (`interpolate.cpp`, `tag_lerp.cpp`) is Qt-free and has a byte oracle, but it is not on a PERF card's rework list today.

### TOOLS-5: The AI Review list re-reads every pending file from disk and diffs it on each refresh, on the GUI thread, and the Myers trace can reach tens of MB

- **Where:**
  - `src/app/application.cpp:2819-2820`: every `refreshViews` calls `m_review->refreshed()`, which ends with `emit changed()` (`review_controller.cpp:170`). `turns` is `NOTIFY changed` and `ReviewPanel.qml:13` binds it.
  - `src/app/review_controller.cpp:256-340` (`turns`): for each pending file, `application::fileDiff(file->before, file->after)` (`:329`) and `m_wiring.review.changedOnDisk(*file, m_wiring.disk)` (`:330`), which is `disk.read(change.path) != change.before` (`ai_review_files.cpp:59-62`).
  - `src/application/file_diff.cpp:32-73`: Myers with `trace.emplace_back(...)` per step `d`, up to `kMaxEdits = 4000`. `:92-105` copies every line, unchanged ones included, into `std::string` before picking the shown ones.
- **What happens:**
  - Each commit, while any AI file change waits for review, reads each pending file from disk and diffs it on the GUI thread.
  - Trace memory is Σ (2d + 1) ints = (D + 1)² × 4 bytes. At the cap D = 4000 that is about 64 MB per diff, freed at once.
  - What the user sees: Enter lags while a review has file changes waiting; worse on slow or network disks.
- **Evidence:** **proves** the per-refresh read and diff, and the trace growth. **Infers** how many files a review holds at once.
- **Impact:** medium. It needs pending AI file changes, but then it hits every commit.
- **Measure:** an agent turn that changes 10 text files of 200 KB each. With the Review panel open, commit 20 times. Count `read` syscalls with `strace -c` and time `ReviewController::turns`. No benchmark.
- **Fix sketch:** local.
  - Cache the diff summary per file change (`before` and `after` don't change once recorded).
  - Check `changedOnDisk` from a file watcher or (size, mtime), off the GUI thread, not by a full read per refresh.
  - `refreshed()` emits `changed` only when the review state changed.
  - In `fileDiff`, keep the shown lines as views and copy only those, and use linear-space Myers.
- **Risk:** the "changed on disk" warning must still appear. Collides with #1562 (source control), which reuses `fileDiff`.
- **Rust:** yes, with TOOLS-3's diff crate. `fileDiff` is Qt-free bytes in, a value out.

### TOOLS-6: Change resolution (resample) is O(N²): it copies every Line, edits each one with a scan from the top, and "keep shapes" rescans the Document for each rotated Line

- **Where:**
  - `src/application/resample.cpp:256-356` (`resizeSubtitles`): `core::LineRecord changed = *line` for every Line, a UTF-16 conversion and a tag parse, then `document.editLine(line->id, …)` at `:355`.
  - `:453-473` (`keepShapes`): `for (const auto *l : d.lines()) if (l->id == line.id) now = l;` per rotated Line, which allocates and scans N each time, then `editLine` again.
  - `:497-498`: `touches` is a `std::set` of every Line id.
  - `:87-158` (`parseTags`): each tag tries a list of 16 names by prefix.
- **What happens:** resampling changes almost every Line, so the command makes N scans from the top (O(N²) record visits), plus T × (N + N) for T rotated Lines with "adjust rotations" on.
- **Evidence:** **proves** the loops. **Infers:** about N²/2 visits, so 1.25 G at 50k Lines.
- **Impact:** high on big files. Unlike a selection command, Resample always touches the whole file, so every use hangs on a large script.
- **Measure:** 50k Lines with `\pos` and `\fs` tags. Resample 1280×720 → 1920×1080 with and without "adjust rotations". Time `changeResolution`. No benchmark.
- **Fix sketch:** local. Use `Document::editLines` (already linear, and `matrix_conversion.cpp:146` already uses it in the same command) with a per-Line function that returns the new text and margins. In `keepShapes`, build an id → record map once, or use T4's `line(id)`.
- **Risk:** byte output must stay the same; the resample tests are the oracle. **PERF-2 gap:** `resample.cpp` is not in PERF-2's file list. Collides with nothing open.
- **Rust:** yes, when PERF-2 rewrites it. It is Qt-free text rewriting with a byte oracle, and the earlier audit's "typesetting" area already counted it.

### TOOLS-7: Other per-Line `editLine` and `insertLineBefore` loops that PERF-2 doesn't list

- **Where:**
  - Fold conversion: `src/application/fold_groups.cpp:88-113`: one `editLine` per member Line, two more per fold, and one `insertLineBefore` per fold. `touched` holds every Line (`:84-85`).
  - Position commands: `src/application/position_commands.cpp:328-345` (`commit`): one `editLine` per changed Line. `eachSelected` (`:360-374`) copies each selected Line. `align` (`:763-765`) scans for the active Line. Align, Distribute, Change alignment and Position to margins all go through `commit`.
  - Tag removal: `src/application/tag_removal.cpp:53` is already in CORE-4's list, so it is listed here only for the preview (TOOLS-8).
  - Not a finding: lyrics insert (`src/application/lyrics_insert.cpp:13-31`) uses `appendLine`, which pushes onto the last Events section in O(1) (`ass_load.cpp:545-558`).
- **What happens:** each is O(k × N) on a large selection or a large fold set.
- **Evidence:** **proves** the loops.
- **Impact:** medium. Each is a one-shot command, but select-all Align or a folded Aegisub file hangs the same way as CORE-4's list.
- **Measure:** 50k Lines, select all, Align left edges. Then a 20k-Line file with 2,000 Aegisub folds, "Convert folds to line groups". Time inside `EditSession::run`.
- **Fix sketch:** local. Fold these into PERF-2: `editLines` keyed by an id set, and `insertLines` for the fold descriptions and lyrics.
- **Risk:** insert order (descriptions before their opener) must stay. **PERF-2 gap:** add `fold_groups.cpp`, `position_commands.cpp`, `resample.cpp`, `layer_builders.cpp` and `video_timing.cpp` (TOOLS-17) to #1677's file list.
- **Rust:** with PERF-2 (they move with the commands per Q785).

### TOOLS-8: The Remove tags preview runs the cleanup over the whole file on each option toggle and keeps a full copy of every changed Line

- **Where:** `src/ui/RemoveTagsDialog.qml:65` (`preview: visible ? app.tagRemovalPreview(options) : ({})`, re-evaluated on every option change); `src/app/application_tag_removal.cpp:306-327`; `src/application/tag_removal.cpp:10-29` (`tagRemovalChanges`: `tc::apply` per in-scope Line, and each change keeps `before` and `after` copies).
- **What happens:** with "Whole file" chosen, each toggle runs the tag cleanup on all N Lines and stores two copies of every changed text, though only 200 rows are shown. Remove then runs the same scan again (`:33`).
- **Evidence:** **proves** the binding and the copies.
- **Impact:** medium. Toggles are rare, but each costs a full cleanup pass and up to 2 × (bytes of changed text).
- **Measure:** 50k tagged Lines, Whole file, toggle five tag families. Time `tagRemovalPreview` and its heap peak.
- **Fix sketch:** local. The preview counts every change but stores text for the first 200 only. Debounce the binding. Apply reuses the plan if the revision hasn't moved.
- **Risk:** none.
- **Rust:** no on its own. `core::tagcleanup` moves with the tag helpers (TOOLS-11).

### TOOLS-9: The grammar walk scans the whole Document for the current row on every check reply

- **Where:** `src/app/application_grammar.cpp:681-690` (`grammarWalkState`: `lines()` and a linear search for the current finding's row), called from `SpellCheckerPanel.qml:229` on each `grammarWalkChanged`. `pumpGrammarWalk` emits it after every reply (`:678`). `pumpGrammarWalk` also rebuilds a `std::set` of open finding lines and walks all kept checks on each reply (`:609-621`).
- **What happens:** once the walk has a current finding, each harper-ls reply costs an N-pointer allocation, an O(N) scan, and O(findings + checks) bookkeeping. A full walk of N Lines makes N replies, so the walk costs O(N²) on the GUI thread in total.
- **Evidence:** **proves** the calls. **Infers** the reply rate (up to 4 in flight, 256 Lines per turn).
- **Impact:** medium. It only applies during a grammar walk, but the walk is meant for whole files.
- **Measure:** 20k Lines with a few grammar findings early in the file. Start the walk and measure total GUI-thread time until done, and `grammarWalkState` time per call.
- **Fix sketch:** local. Store the row with the finding when it arrives, or use the walk's existing `rows` hash (`grammarWalkLine`, `:583-597`), which already maps id → Line per revision. Keep the open-line set incrementally.
- **Risk:** none.
- **Rust:** no. It is Qt glue around harper-ls.

### TOOLS-10: Plugin registries hand out deep copies, read per keystroke and per popup row

- **Where:**
  - `src/application/plugin_content.cpp:36-41`: `pluginContent()` returns the whole `PluginContent` by value under a mutex: style catalogues, karaoke presets, dictionaries, graphs, layouts and snippets, each with strings and paths.
  - `src/ui/tag_list_controller.cpp:250-264`: `matchSnippets` calls it on every key typed inside an override block, to read only `snippets`.
  - `src/application/node_catalogue.cpp:613-621`: `pluginNodes()` copies every plugin `NodeSpec`. `src/ui/node_catalogue_text.cpp:443-450` (`nodeCategoryTitle`) calls it per category title. `src/ui/node_effects_controller_library.cpp:45-51` (`everySpec`) copies the built-in catalogue too, once per `inputsTaking` and `outputsFeeding` call from `NodeAddPopup.qml:72-76`.
  - Ten more call sites copy `pluginContent()` to read one member (grep `pluginContent()`).
- **What happens:** many small deep copies on hot UI paths: each tag-block keystroke, each palette category, each add-node popup filter.
- **Evidence:** **proves** the copies. **Infers** the size, which grows with the number of turned-on plugins.
- **Impact:** low today, medium with many plugins. The fix is small.
- **Measure:** 10 plugins with snippets and nodes. Type 100 characters inside `{\…}` and count allocations in `matchSnippets` with heaptrack.
- **Fix sketch:** a deeper registry module. `pluginContent()` returns `std::shared_ptr<const PluginContent>`, swapped atomically on `setPluginContent`. `pluginNodes()` returns a `std::span` over the held list, or a snapshot pointer, the same way. The callers don't change beyond `->`.
- **Risk:** plugin turn-off must still drop content at once. A shared snapshot keeps old content alive only while a reader holds it.
- **Rust:** later, with the plugin package step (Track A step 2).

### TOOLS-11: Override tags have about 25 separate parsers, and the one in `override_blocks` allocates per tag

- **Where:**
  - `src/application/override_blocks.cpp:91-133` (`parseTags`): each tag tries 51 names with `starts_with`, then builds a `Tag` with two `std::u8string`s inside an `Item` with another string. `:172-179` `canonical()` returns a new string on every call, and `layer_builders.cpp:79-85` (`named`) calls it for each item in each filter pass. `:86-89` `number()` builds a `std::string` per number. `:216-223` `hexValue` builds one too.
  - `layer_builders.cpp:299-317`, `:471-483`: each layer takes the parsed text **by value**. One source Line makes up to 8 glows + 64 shadow steps + 2 borders = 74 copies, and each pass (`drop`, `mapValues`, `headTag`) walks every item again.
  - Separate tag readers with their own rules exist in at least: `resample.cpp:87`, `position_commands.cpp:117`, `tag_lerp.cpp`, `node_source_tags.cpp`, `frame_bake.cpp`, `shape_presets.cpp`, `grid_split.cpp`, `font_collector.cpp`, `font_catalogs.cpp`, the eleven `visual_*.cpp` tools, and `core/tag_cleanup.cpp`, `tag_transfer.cpp`, `tag_commands.cpp`, `editor_font_colour.cpp`, `spelling_scripts.cpp` (grep `parseTags\|allTags(\|findTag(`).
- **What happens:** per Line the cost is bounded, but the tools above multiply it by selection size and by preview count (TOOLS-2, TOOLS-6). Each tool also pays its own parse of the same Line, and tag rules (names, parentheses, `\t`) can drift between them.
- **Evidence:** **proves** the shapes and the count of parsers. **Infers** allocation counts. Most names fit the 15-byte SSO, so `canonical` costs a copy rather than a heap block.
- **Impact:** low alone. It is the shared root of the per-Line constant in the tools here and in the visual tools.
- **Measure:** a micro-benchmark: `buildLayers` on 1,000 tagged Lines with 8 glows and 10 shadow steps, counting allocations with heaptrack. Add it to `core_perf` (or the new `iai-callgrind` suite, Q1078).
- **Fix sketch:** a deeper module, **`OverrideTags`**:
  - *Interface:* `tokens(text) -> Vec<Token>` where a `Token` is a span (block start/end, tag name span, value span, `\t` nesting), with no owned strings; `rewrite(text, edits) -> String` applies a sorted edit list in one pass.
  - *Inside:* one tag-name table (the 51 names), the parenthesis rule and the `\t` split, written once.
  - *Seam:* `blocks::parse`/`serialize` and `lerp::parse` keep their signatures as adapters at first, then callers move over one tool at a time.
  - *Locality:* tag-rule fixes land in one place, and layer builders apply all their edits to one token list instead of 74 copies.
- **Risk:** each parser has edge cases tests pin (unclosed `{`, `\t` without `)`, unknown names). Port one caller at a time with its tests as the oracle.
- **Rust:** **yes, the best Rust candidate in this area.** It is Qt-free, it parses untrusted text from every subtitle file, it is called per Line by many tools, and a byte oracle (`serialize(parse(x)) == x`, plus each tool's output) checks it. cxx seam: `tokens(&str) -> Vec<TokenSpan>` with plain integer spans, so no strings cross per token.

### TOOLS-12: Rendering one Line for the API copies the whole Document, then deletes every other Line

- **Where:** `src/application/document_overlay.cpp:32-37` (`withOnlyLine`: `core::Document only = document;` then `removeLinesIf`). Callers: `src/api/media_operations.cpp:186` (`drawLines` for one Line) and `src/api/typeset_operations.cpp:503` (`check`). `DocumentOverlay::render` (`:13-29`) then encodes it and compares the bytes with the last script it kept.
- **What happens:** each per-Line render or typeset check from a plugin costs one full Document copy (B + R × ρ + H, see CORE) and a removal pass, to keep one Line.
- **Evidence:** **proves** the copy.
- **Impact:** low to medium. It depends on how often plugins call it; a typeset-check loop over many Lines pays it per Line.
- **Measure:** `perf.api` (PERF-0) with 100 `typeset.check` calls on a 50k-Line file.
- **Fix sketch:** local. Build the one-Line Document from the header records, the Styles and that one Line (a small `DocumentBuilder` helper, `Document::slice(LineId)`), not from a full copy.
- **Risk:** attachments and Script Info must stay, since they change rendering. API v1 unchanged.
- **Rust:** no. It moves with the Document.

### TOOLS-13: Node library and add-node popup read the disk from QML bindings

- **Where:** `src/ui/node_effects_controller_library.cpp:36-43` (`namesIn` → `NodeGraphLibrary::names`, a `directory_iterator`), `:77-97` (`library` and `snippets` getters, `NOTIFY libraryChanged`); `NodeLibraryMenu.qml:17-18` reads `controller.library` twice; `NodeAddPopup.qml:88` reads `snippets`; `NodeAddPopup.qml:385` calls `snippetNodeCount` for the current row, which loads and parses a graph file from disk (`:156-176`) on each move of the current item.
- **What happens:** every read lists both library folders on the GUI thread. Arrowing through snippet rows parses one file per row.
- **Evidence:** **proves** the reads.
- **Impact:** low. Folders are small, but a network or synced home folder makes each read slow.
- **Measure:** a library of 200 graphs on a slow disk; open the add popup and arrow through 50 snippets; `strace -c` the GUI thread.
- **Fix sketch:** local. Cache the names per folder and refresh on `libraryChanged` or a `QFileSystemWatcher`. Cache node counts by (path, mtime).
- **Risk:** none. Collides with #1623 and #1621 (same controller); land after PERF-13's `GraphView`.
- **Rust:** with PERF-13 (#1688), which already moves the node evaluator.

### TOOLS-14: The timing assistant splits the style list again for every Line

- **Where:** `src/app/application_timing_helpers.cpp:38-48` (`styleChosen` builds a `QString` from the styles setting, splits it and trims each part, per call); `:167-178` (`timingSuggestion`) and `:248-254` (`skipTimingSuggestion`) call it for every Line. `TimingAssistantView.qml:22-23` calls `timingSuggestion` per accept and skip.
- **What happens:** with "chosen styles", each step costs N × (one QString conversion + one split) plus `shiftContext`'s timebase copy (F ints).
- **Evidence:** **proves** the per-Line split.
- **Impact:** low. It is per user step, not per frame.
- **Measure:** 50k Lines, the assistant on chosen styles, 20 accepts. Time `timingSuggestion`.
- **Fix sketch:** local. Split the styles once into a hash set per call. Count the index with one pass. Use the cached timebase (PERF-6).
- **Risk:** none.
- **Rust:** no.

### TOOLS-15: Clip-edge gradients compute up to 512 insets from scratch, each with an O(E²) crossing split, on every tool refresh

- **Where:**
  - `src/application/gradient.cpp:245-251` (`edgeShapes`): `for (std::size_t k = 0; k < 512; ++k) { auto s = inset(region.shape, k * spec.strip); … }`. Each inset starts again from the original clip.
  - `src/application/gradient_geometry.cpp:380-399` (`inset`): two `positiveRegion` calls. `:331-378` (`positiveRegion`): `splitAtCrossings` (`:113-162`) tests **every pair** of segments, O(E²). Then, for each split piece, `winding(raw, …)` twice (`:339`), and `winding` (`:289-302`) walks every edge. That is O(P × E) more, where P is the piece count.
  - `:401-416` (`insetBands`) has the same shape, also with a cap of 512.
  - `src/application/visual_gradient.cpp:200-232` (`GradientTool::refresh`) recomputes the strips for every target Line on each refresh. OVERLAY.md (`visual_gradient.cpp:435-477`) shows that a handle drag refreshes per pointer move.
- **What happens:**
  - Clip-edge mode with strip width w on a clip of size D does up to min(512, D / 2w) insets.
  - Each costs about 2 × (E² + P × E), where E is the segment count of the clip polygon. Curved vector clips are flattened, so E is often in the hundreds.
  - A drag repeats all of it per pointer move, for each target Line.
  - What the user sees: dragging a clip-edge gradient with a thin strip on a curved clip stutters or stalls. Apply pays it once per Line.
- **Evidence:**
  - **Proves:** the loop with a cap of 512, the all-pairs split, the winding per piece and the refresh per drag.
  - **Infers:** typical E and strip counts. Example arithmetic: E = 200 and 100 strips gives 100 × 2 × 40,000 = 8 M pair tests per Line per pointer move, before the winding term.
- **Impact:** medium. It only hits clip-edge gradients, but then it lags on every drag step and scales with clip detail.
- **Measure:** a Line with a 64-point Bézier `\clip` (flattened to a few hundred segments), clip-edge mode, strip width 2 px. Time `gradient::stripTexts` once, and the pointer-to-overlay frame interval while dragging. No benchmark covers it.
- **Fix sketch:**
  - Local: cache the strip result per (clip text, spec) in `GradientTool`, so a drag that moves only the colour or accel handle does not re-inset. Inset k + 1 from inset k at a step of w, not from the original each time: the work then shrinks as the shape shrinks.
  - Swap the all-pairs crossing test for a sweep (sort segments by min y) or a uniform grid: O((E + I) log E).
  - Deeper: hand the offsetting to Clipper2 (`ClipperOffset` with `JoinType::Miter`), already linked for the shape kernel (FX Rust note, Q783). It must match today's strips within the 4-decimal rounding (`round4`, `:269`), so it needs a golden comparison first.
- **Risk:** strip shapes are byte-pinned by the gradient tests. A sweep must give the same cut points; Clipper2 would not be bit-identical and needs an owner call (it changes output).
- **Rust:** yes, later. `gradient_geometry.cpp` is pure geometry with text out (`formatShape`), so it fits a byte oracle and a fuzz target, and it belongs with FX's drawing kernel crate.

### TOOLS-16: Row marks rebuild a full map with translated notes on every refresh, and the model repaints the whole number column

- **Where:** `src/app/application.cpp:2850` (`refreshViews` → `shell().setRowMarks(rowMarksOf(target))`), `:2926-2941` (`rowMarksOf`: `addProblemMarks`, then `m_rowMarks.shown(document)` builds a fresh `std::map` with an `OwnedMark` copy per mark, then one `QCoreApplication::translate` and two `QString::fromStdString` per mark); `src/application/row_marks.cpp:82-90`; `src/ui/line_table_model.cpp:791-801` (`setRowMarks` compares the whole map, then `dataChanged` over every row).
- **What happens:** each commit rebuilds up to 20,000 marks per owner (`kMostPerDocument`) and compares the maps. When anything differs, the whole number column is invalidated, which repaints the Grid (GRID-2).
- **Evidence:** **proves** the per-refresh rebuild and the full-range `dataChanged`.
- **Impact:** low, medium with a plugin that marks thousands of rows (a QC or lint plugin, #1459).
- **Measure:** a plugin marking 10k rows; commit 20 times; time `rowMarksOf` and count `dataChanged` emits.
- **Fix sketch:** local. Keep a revision counter in `RowMarks` and in the problem set; `rowMarksOf` returns the cached map when neither moved. `setRowMarks` emits `dataChanged` only for rows whose marks changed.
- **Risk:** none. Part of PERF-4 phase 1 (T3).
- **Rust:** no.

### TOOLS-17: Retiming and timing helpers edit Lines one by one

- **Where:** `src/application/line_retime.h:21-22`, its body in `src/application/video_timing.cpp:52-82` (`retime`: one `editLine` per id in a `std::map`). Callers: `timing_helpers.cpp` and `video_timing.cpp` (snap to keyframes, change lead, nudge, extend, accept timing). The app glue (`application_timing_helpers.cpp:79-153`) runs `reloadFromSession` and `refreshViews` after each.
- **What happens:** with many Lines selected, a snap or lead change is O(k × N) (CORE-4's pattern).
- **Evidence:** **proves** the loop.
- **Impact:** low. Most timing helpers act on one Line or a few.
- **Fix sketch:** local. `editLines` with the id map. Add `video_timing.cpp` to PERF-2's list.
- **Risk:** none.
- **Rust:** with PERF-2.

### TOOLS-18: Small costs in the dialog controllers and helpers

- **Tag list popup width** (`tag_list_controller.cpp:464-480`, bound in `TagListPopup.qml:25` to `controller.rows`): each `changed` measures all ~80 tag rows with `QFontMetricsF::horizontalAdvance`, and the binding re-runs per key while the popup is open. Fix: cache per (font, options, translator). Low.
- **Shift Times settings map** (`shift_times_controller.cpp:193-222`): each field change builds the 25-entry `QVariantMap` twice, then `save()` writes 19 settings and the presets. `Settings::set` skips unchanged values (`settings.cpp:821-832`), so the disk cost is bounded. Low.
- **All-tags editor** (`all_tags_editor.cpp:45`, `:48-61`): `changed` also fires `previewChanged`, and `items` rebuilds the whole list with section names for any change, including a selection change. The list is small. Low.
- **Node form** (`node_effects_controller_form.cpp:394-440`): each `inspectorChanged` copies the graph view, walks every record for `styles()` (`node_effects_controller.cpp:589-598`), and looks up field summaries twice per field by linear scans of the text tables. FX-3 already owns the rebuild; add the `styles()` walk to PERF-13's scope. Low.
- **Motion data window** (`MotionDataWindow.qml:20` → `checkMotionData`, `application_motion.cpp:141-185`): FX-10 owns the parse per keystroke. On top of it, when the data is shorter than the selection, `extendTrack` → `extendValues` (`motion_fit.cpp:121-149`) refits 5 series with k-fold cross-validation (k = 4n/5 folds, each a least-squares fit, so O(n²) per series) and halves the data until the fit is good. Add to FX-10's cache: key the extension by (track text, before, after). Low to medium on long tracks.
- **Node export runtimes** (`node_export_build_runtime.lua:794-856`, `node_export_runtime.lua`): `hk_format_built` joins the output with `out = out .. …` per piece (O(pieces²) string building in LuaJIT), and `hk_compile_path` is compiled once per helper, which is right. These run inside the exported karaoke template, so the cost lands on templater runs (AUTO area). Use a parts table and `table.concat`. Low. Byte output must stay identical, so the KE3 goldens are the oracle.
- **Subtitle boundary, video controls, aegisub frame times, timecodes file, jump target, script properties, script resolution, reading limits, translation mode and project, editor fields, typesetting line, node tags, node graph library, furigana, kana, shape presets, matrix conversion:** linear parsers or per-Line helpers on small input, called once per command or per Line. `timecodes_file.cpp:285-330` fills F frame times, which is linear and once per load. `matrix_conversion.cpp:146` already uses the linear `editLines`. `kana.cpp:127-165` scans its kana table per character (constant size). No finding.
- **srv3 karaoke, model and options** (`srv3_karaoke.cpp:422-493`): `emulatedKaraokeLines` clones the Line per karaoke step and `animatorExpand` clones per 2 frames of an animation. That is required output (YTSubConverter emulates by frames), linear in output size. CORE-11 already owns the export's O(K × N) overlap scan. No new finding.
- **KRC/QRC lyrics, lyrics text, spelling scripts, simulated output, automation reset notice, search suggestions:** linear passes with budgets (`lyricsBudget`), one-shot conversions through ICU, or tests-only paths (`simulated_output.cpp`). `search_suggestions.cpp:160-181` rescans for the closing tag per open tag, but the input is one small HTML chip strip per AI reply. No finding.
- **Colour picker, grid filter controller, time field mask, number field mouse, snippet walk, node field values, script resolution prompt, search suggestions view, export recipes, automation dialog and manager controllers:** per-call conversions on small values only. `automation_dialog_controller.cpp:91-180` rebuilds its control rows only when a dialog opens. No finding.

## Design

1. **`OverrideTags` (TOOLS-11).** The shallowest spot in this area: about 25 tag readers, each with its own string handling. One token-span module concentrates parsing cost and tag rules. It is also this area's Rust module.
2. **Tool previews are each their own Document pipeline.** Shift Times, layers, interpolation and tag removal each re-plan over the whole Document from QML bindings, and the layer and interpolation previews then copy the Document for the video. Proposal: a small `ToolPreview` interface per tool, `plan(view, settings, ChangeSet) -> Plan`, cached by (revision, settings hash). The video side becomes PERF-3's `previewChanged(PreviewOverlay)`. The seam is between the dialog's Q_INVOKABLE and the planner, so QML doesn't change.
3. **Diff kernels.** `subtitle_comparison`, `word_diff` (CORE-14b) and `file_diff` are three diff implementations, two with O(l1 × l2) tables. One linear-space diff module (`diff(a, b, eq) -> Vec<Edit>`) serves all three.
4. **Registries by value (TOOLS-10).** `pluginContent()` and `pluginNodes()` return copies; a snapshot pointer makes reads free.

## Area map

All 142 files in `gaps/TOOLS.txt` were opened. "Read" means the whole body was read; "grepped" means it was scanned for loops, Document walks, regexes and conversions, and the hot functions were read.

| Module | Files | Lines | Covered |
|---|---|---|---|
| Timing: Shift Times controller, timing helpers glue, line retime, timecodes, aegisub frame times, jump target, editor fields, subtitle boundary, video controls | 15 (`shift_times_controller.{cpp,h}`, `application_timing_helpers.cpp`, `line_retime.h`, `timecodes_file.{cpp,h}`, `aegisub_frame_times.{cpp,h}`, `jump_target.{cpp,h}`, `editor_fields.{cpp,h}`, `subtitle_boundary.{cpp,h}`, `video_controls.{cpp,h}`) | 2,467 | Read: Shift Times controller, timing helpers glue, `line_retime.h` and its body. Grepped: the rest. Also read the callee `shift_times.cpp:154-450` and `Application::shiftPreview` |
| Layers and lines: interpolate, layers, tag lerp, tag removal, position commands, resample, fold groups | 14 (`application_{interpolate,layers,tag_removal}.cpp`, `layer_builders.{cpp,h}`, `tag_lerp.{cpp,h}`, `position_commands.{cpp,h}`, `resample.{cpp,h}`, `fold_groups.{cpp,h}`, `application_tag_removal.cpp` callee `tag_removal.cpp`) | 3,739 | Read: layers glue and builder, interpolate glue, tag lerp, tag removal glue. Read the loops of position commands, resample and fold groups |
| Tags and text: override blocks, matrix conversion, motion fit, gradient geometry, shape presets, typesetting line, node tags | 14 | 2,604 | Read: `override_blocks`, gradient geometry's split, region and inset paths, motion fit. Grepped: matrix conversion, shape presets, typesetting line, node tags |
| Lyrics and translation: furigana, kana, KRC, lyrics insert, lyrics text, lyrics lines, translation mode and project, comparison, file diff, diff HTML | 19 (`furigana.{cpp,h}`, `kana.{cpp,h}`, `lyrics_krc.cpp`, `lyrics_lines.h`, `lyrics_insert.{cpp,h}`, `lyrics_text.{cpp,h}`, `translation_mode.{cpp,h}`, `translation_project.{cpp,h}`, `subtitle_comparison.{cpp,h}`, `application_comparison.cpp`, `file_diff.{cpp,h}`, `diff_html.{cpp,h}`) | 2,357 | Read: comparison (glue and core), file diff, diff HTML, KRC line scan, lyrics text. Grepped: furigana, kana, translation mode, lyrics insert |
| Script: script properties and resolution, resolution prompt, reading limits, row marks, jump target, reference navigation, search suggestions and view | 16 | 1,413 | Read: row marks, reading limits apply, reference navigation's scan and its callers, search suggestions' element scan. Grepped: the rest |
| Grammar and spelling: grammar glue, spelling scripts | 3 (`application_grammar.cpp`, `spelling_scripts.{cpp,h}`) | 1,225 | Read: grammar glue in full. Grepped: spelling scripts |
| Editor controllers: all-tags editor, `colour_picker_controller.{cpp,h}`, `grid_filter_controller.{cpp,h}`, tag list, snippet walk, time field mask, number field mouse, tag buttons, controls style, shell menus | 20 | 2,571 | Read: tag list, all-tags editor, colour picker, grid filter. Grepped: tag buttons, snippet walk, time field mask, number field mouse, `shell_menus.h`, `controls_style.h` |
| Node controllers: catalogue text, field values, form, library, graph library, plugin nodes header | 9 (`node_catalogue_text.{cpp,h}`, `node_field_values.{cpp,h}`, `node_effects_controller_form.cpp`, `node_effects_controller_library.cpp`, `node_graph_library.{cpp,h}`, `plugin_nodes.h`) | 1,623 | Read: library, the form's `form()` and `fieldRow`, catalogue lookups. Grepped: field values, graph library |
| Exports: export recipes, srv3 karaoke, model and options, export format ids | 8 (`export_recipes.{cpp,h}`, `srv3_karaoke.{cpp,h}`, `srv3_model.{cpp,h}`, `srv3_options.cpp`, `export_format_ids.h`) | 1,427 | Read: srv3 karaoke step and animator loops. Grepped: model, options, recipes |
| Automation dialogs and plugin headers: automation dialog and manager controllers, `automation_reset_notice.{cpp,h}`, plugin content, `plugin_panel_api.h`, `plugin_themes.h`, `plugin_content.h` (app), `attachment_files.h`, `clash_choice.h`, `vcs.h`, `video_extensions.h`, `FileTypeIcons.h`, `libass_log.h` | 18 | 1,355 | Read: plugin content, reset notice. Grepped: the dialog and manager controllers. Headers checked for inline bodies (none with loops) |
| Overlay and output helpers: document overlay, simulated output, `text_util.h` | 5 (`document_overlay.{cpp,h}`, `simulated_output.{cpp,h}`, `text_util.h`) | 395 | Read |
| Node export Lua runtimes | 2 (`node_export_runtime.lua`, `node_export_build_runtime.lua`) | 1,119 | Grepped for loops and string building; read `hk_format_built` and `hk_compile_path` |
| **Total** | **142** (some rows group a `.cpp` with headers listed elsewhere; every path in the gap list appears in one row) | **21,309** | |

## Paths only skimmed

- `src/application/{furigana,kana,shape_presets,typesetting_line,node_tags,script_properties,script_resolution,translation_mode,translation_project,editor_fields,jump_target,timecodes_file,aegisub_frame_times,video_controls,subtitle_boundary,node_graph_library,lyrics_insert,matrix_conversion}.cpp`: grepped for loops, walks and conversions, function heads read, hot loops read where one showed.
- `src/core/{srv3_model,srv3_options,spelling_scripts}.cpp` and `src/core/lyrics_krc.cpp` beyond its line scan and QRC content.
- `src/ui/{tag_buttons_controller,snippet_walk,time_field_mask,number_field_mouse,node_field_values,export_recipes,automation_dialog_controller,automation_manager_controller,script_resolution_prompt,search_suggestions_view}.cpp`.
- `src/application/node_export_build_runtime.lua` and `node_export_runtime.lua` beyond the formatter and path compiler.
- The headers in the gap list: checked for inline bodies with loops (only `text_util.h`, `lyrics_lines.h` and `shell_menus.h` have any, all small).
- `src/application/position_commands.cpp` beyond its loops and `commit`.

## Top 5

1. **TOOLS-1:** the Shift Times and postprocessor previews re-plan the whole Document after each typing pause, seek or audio mark, and the keyframe snap is O(S × K).
2. **TOOLS-2:** Blur and glow layers re-plans on every option keystroke with an O(S × N) overlap check, and its preview copies every Line into a map and makes G inserts that each scan from the top, again on every editor keystroke.
3. **TOOLS-6:** Change resolution is O(N²): one `editLine` scan per Line, plus a full `lines()` scan per rotated Line.
4. **TOOLS-3:** subtitle comparison recompares both Documents on every commit; matching can be O(N₁ × N₂), and each differing pair allocates an l1 × l2 table.
5. **TOOLS-11:** about 25 separate override-tag parsers, with the `override_blocks` one copying strings per tag and the layer builder copying the parsed Line up to 74 times. It is the shared constant under TOOLS-2 and TOOLS-6 and the visual tools.

Close behind: TOOLS-5 (the AI Review list re-reads and diffs pending files on every commit), TOOLS-15 (clip-edge gradient insets on every drag), TOOLS-7 (PERF-2's missing loops).

## Rust verdict for TOOLS

The rule (#1311, Q1070): a module moves when a card reworks its interface or adds behaviour. Most modules here are Qt-free, but the costs are design costs (whole-Document re-planning from bindings, per-Line `editLine`, no caching by revision). Porting alone fixes none of them.

| Module | Qt-free | Verdict | Why, and the seam |
|---|---|---|---|
| **`OverrideTags`** (new; replaces `override_blocks` and the tag readers of TOOLS-11) | yes | **Yes, now, as a new module (Q1083: new code is Rust).** | The best candidate here. It parses untrusted text, runs per Line in many tools, and has a byte oracle (`serialize(parse(x)) == x` plus every caller's output). cxx seam: `tokens(&str) -> Vec<TokenSpan>` (integer spans only, no strings per token) and `rewrite(&str, &[Edit]) -> String`. Port callers one at a time. Fuzz target from day one. |
| `shift_times` planner (`planShift`) | yes | **Yes, with PERF-2 (#1677)**, which rewrites `shift_times.cpp`. | Pure function, value oracle (the plan), 124 timing cases. Seam: `plan_shift(lines: &[LineView], settings, timebase, keyframes) -> ShiftPlan`. Fix TOOLS-1's binary search in the port. |
| `resample`, `position_commands`, `fold_groups`, `layer_builders`, line retime (`video_timing.cpp`) | yes | **Yes, with PERF-2**, once those files join #1677's list. | They become batch edits over the Rust Document (Q785, #1676). Byte oracle on the Document after each command. |
| Diff kernel (`subtitle_comparison`, `file_diff`, plus CORE-14b's `word_diff`) | yes | **Yes, if a PERF card takes TOOLS-3/5.** None does today; propose adding them to PERF-4 (comparison on the commit fan-out). | One linear-space diff crate behind `diff(a, b) -> Vec<Edit>`; value oracle on marks and edit scripts. |
| `gradient_geometry`, `gradient` | yes | **Later**, with FX's drawing kernel crate after the codec. | Pure geometry with text out. A byte oracle and a fuzz target fit. Fix the O(E²) split in C++ first only if a card takes TOOLS-15 before the crate exists. |
| `tag_lerp`, `interpolate`, `matrix_conversion`, `motion_fit` | yes | **Later.** | Small and pure, but not on a rework card. They move when `OverrideTags` reaches them, or with FX-10's motion parser crate (motion_fit fits there). |
| `srv3_karaoke`, `srv3_model`, `srv3_options`, `lyrics_krc`, `lyrics_lines`, `text_util.h` | yes | **Later, with Track A step 3** (srv3, TTML, KRC). | Untrusted input, byte-checked output. CORE already lists them. FMA stays off for srv3 (no `mul_add`). |
| `furigana`, `kana`, `spelling_scripts`, `search_suggestions`, `timecodes_file`, `aegisub_frame_times`, `jump_target`, `editor_fields`, `reading_limits`, `script_properties`, `script_resolution`, `translation_mode`, `row_marks`, `reference_navigation`, `node_tags`, `node_graph_library`, `typesetting_line`, `shape_presets`, `subtitle_boundary`, `video_controls`, `document_overlay` | yes | **Later.** | No PERF card reworks them; Q1082 keeps small fixes in C++. `timecodes_file` and `jump_target` parse user input and are good fuzz targets when their layer moves. `typesetting_line` and `node_tags` move with PERF-13's evaluator (#1688). |
| `plugin_content` registry | yes | **Later**, with Track A step 2 (plugin package). TOOLS-10's snapshot pointer is a small C++ fix now. | |
| App glue (`application_*.cpp`), the `src/ui` controllers, `diff_html`, `search_suggestions_view` | no | **No for beta.7.** They wait for the cxx-qt fork (Q1071). The fixes are bindings and caching. | |
| Node export Lua runtimes | n/a | **No.** They are Lua written into user templates; they stay Lua. | |

Cards that would rework a module here and so move it to Rust: **PERF-2 (#1677)**: `shift_times` planner, `resample`, `position_commands`, `fold_groups`, `layer_builders`, retime. **PERF-3 (#1678)**: the layer and interpolation preview feed, which moves into the Rust `SubtitleFeed` but leaves the planners where they are. **PERF-13 (#1688)**: `typesetting_line`, `node_tags`, and the node library's disk reads (TOOLS-13). Everything else stays C++ until its Track A step.
