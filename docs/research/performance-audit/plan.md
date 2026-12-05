# beta.7 performance and memory: synthesis (#1671)

Inputs: the nine area files in this folder (CORE, VIDEO, AUDIO, GRID, SHELL, APP, AUTO, FX, XCUT), the shared audit brief, `../performance-and-memory.md`, #1311 with its comments, and the open cards in v0.1.0-beta.8 and v0.1.0-beta.9. Source: origin/main at `c0a3032e0`, read only. Nothing was built or run.

How to read this file:
- **Proven** means the code shows it, or a past run measured it. **Inferred** means a reading that the harness must confirm.
- No new timings are given. The few numbers quoted come from past runs, and each one names its source.
- Words follow the codebase-design vocabulary: module, interface, depth, seam, adapter, leverage, locality.
- Finding IDs are the area IDs (`CORE-1`, `VIDEO-7`, …). Ranked items are `R01`…, themes are `T1`…, cards are `PERF-0`…, decisions are `D1`….

## 0. What was checked against the code

I re-read the code that the top findings cite. Every claim below held at `c0a3032e0`.

| Finding(s) | What I confirmed | File:line |
|---|---|---|
| CORE-1 | `kHistoryCapacity = 500`. `State` holds a whole `core::Document`. `commit` and `run` copy the Document. `SourceText` is a plain `std::vector<std::byte>` held by value in the Document. | `edit_session.h:89`, `:224-242`; `edit_session.cpp:378`, `:522`; `document.h:31-34`, `:306` |
| CORE-2 = VIDEO-1 = APP-1 | `draftDocument` copies the Document. `showVideoSubtitles` encodes the whole script, compares bytes and calls `setSubtitles`. The revision branch has **no** `hasVideo()` check, so a commit with no video still encodes and calls `prepare`. `prepare` calls `ass_read_memory` on the whole script. | `line_editor_controller.cpp:2753-2765`; `application.cpp:2952-2998`; `video_session.cpp:202-215`; `libass_renderer.cpp:229` |
| VIDEO-1 (fork API) | The fork's `ass_track_events_modified` exists and is documented. The app requires its macro at compile time and never calls it. | `libass_renderer.cpp:11`; fork `ass.h:1086-1110` (read from an akarisub build of the fork) |
| CORE-3 | `history()` builds `lines()` for every step that has an active Line. | `edit_session.cpp:597-612` |
| CORE-4 | `editLine` scans every section from the top. Shift Times calls it once per shifted Line. | `ass_load.cpp:464-477`; `shift_times.cpp:460-474` |
| CORE-5 = VIDEO-9 = FX-18 | `lines()` allocates and fills a fresh vector on every call. | `ass_load.cpp:19-27` |
| GRID-1 | `ShellController::refresh` always calls `setDocument` on both the target and the reference model. `setDocument` resets the model and copies each `LineRecord` into a `Row`. | `shell_controller.cpp:61-83`; `line_table_model.cpp:375-400` |
| GRID-2 | `LineGrid` is a `QQuickPaintedItem`. No `setRenderTarget` call exists in `src/ui`. Every `dataChanged` calls `update()` on the whole item. | `line_grid.h:39`; `line_grid.cpp:99-118` |
| GRID-3 | `lineText` calls `document.lines()` on each call, and the walk calls it per row. | `spell_checker.cpp:586-600` |
| GRID-4 | `hiddenSelectedCount()` runs before the `QAccessible::isActive()` test. | `line_grid.cpp:851-855` |
| SHELL-1 | `AutomationManager`, `TemplateEditor` and `NodeGraphCanvas` sit directly inside their docks, not in Loaders. `Main.qml` has 23 `PanelDock {` blocks (SHELL says 22; one may be a declaration). | `Main.qml:9386`, `:9488`, `:9523` |
| SHELL-2 | `TintedSvg` is a `QQuickPaintedItem`. Each colour or role setter calls `rebuild()`, which makes a new `QSvgRenderer`. `Icon.qml` binds both colours to `enabled`. | `icon_theme.h:117`; `icon_theme.cpp:366-416`; `Icon.qml` |
| APP-2 | `Scrubber::scrub` calls the texts closure, sorts, then runs one `replace` per text. `entryAdded` calls it for the text, the title and the details. | `crash_report.cpp:78-87`; `crash_reports.cpp:435-446` |
| APP-3 | 109 `refreshViews()` matches in `src/app/*.cpp`. | grep |
| APP-4 | `problems.reading` defaults to true. | `settings.cpp:438` |
| APP-9 | The constructor calls `loadExternalFonts()`. A watcher re-runs it after 1 s. | `font_catalogs_controller.cpp:133-140` |
| APP-10 | The star prompt ticks every 60 s (`tickMs = 60 * 1000`) and writes `starPrompt.editingSeconds`. That key is a Profile setting and is not in `rememberedByTheApp`, so it goes to `settings.toml`. | `star_prompt.h:26`; `star_prompt.cpp:61-68`; `settings.cpp:388-393`; `settings_files.cpp:46-56` |
| VIDEO-2 | `notify()` runs after every shown frame. `video_controller.h` has 13 `NOTIFY changed` properties. | `video_session.cpp:604-614` |
| VIDEO-7 | The media helper opens video with `Threads = 1`. It sends BGRA frames with no size check. The host `Decoder` sets `m_failed` for good when a frame is over 64 MiB. | `media_helper.cpp:215-219`, `:277-300`; `helper_protocol.h:15`; `helper_protocol.cpp:55-80` |
| AUDIO-1 | The spectrum key includes `position × samples`. A cache fill makes a new `std::jthread` pool. | `audio_controller.cpp:810-830`; `audio_spectrum.cpp:288-297` |
| AUDIO-2 | Every tick in tap mode emits `tapSpansChanged`. | `audio_controller.cpp:1028-1036` |
| AUDIO-4 | The reselect key includes `session->revision()`. | `application.cpp:1900-1930` |
| AUTO-1 | `encodeSnapshot` calls `rebuiltRaw(d)` for every Line. | `lua_protocol.cpp:225-229` |
| AUTO-2 | `startChecks` builds the snapshot before the `same` test. The helper flushes LuaJIT traces on each check. | `automation_shell.cpp:1073`, `:1091-1093`; `lua_helper.cpp:2595-2598` |
| AUTO-3 | `insertAt` inserts a whole struct into a `std::vector`. | `lua_helper.cpp:1318-1322` |
| AUTO-4 | `setUndoPoint` copies all three lists. `run` then pops the last step and keeps only its description. | `lua_helper.cpp:1680-1693`, `:2735-2742` |
| FX-1 | `nodes` is a getter property. `nodeById` loops over `controller.nodes`. | `node_effects_controller.h:59-60`; `NodeGraphCanvas.qml:70-75` |
| FX-2 | `refresh()` has no `m_shown` test. | `node_effects_controller.cpp:373-399` |
| XCUT-1 | Only the xvfb tests set `MALLOC_ARENA_MAX=2`. No `mallopt`, `malloc_trim` or other allocator exists in `src`, `cmake` or `packaging`. | `HikariTesting.cmake:96` |
| XCUT-2 | No workflow runs a `*-perf` preset; `tests/perf` appears only as a path trigger. `reference-hosts.json` is `[]`. | `.github/workflows/{linux,windows,fedora}.yml` |
| XCUT-3 | On Qt 6.12.0 the app sets both batch thresholds to `INT_MAX` unless the user set them. | `qt_workarounds.cpp:12-19` |
| XCUT-10 | Each write starts its own `std::thread`. The job stays in `m_jobs`. | `posix_file_port.cpp:71-83` |

That is 30 findings confirmed, which covers the top 15 merged items in §2 and more.

Small differences between areas, none of which changes a ranking:
- CORE-5 counts 67 `record()` calls; GRID-6 counts 104. GRID-6 also counts `sessionRecord` and `committedRecord`.
- VIDEO-2's "about 20 listeners" was not recounted.

One prior measurement exists in the brain (`notes/hikari-libass-fork-opportunities-2026-10-14`, on the Yoru ep05 file with 90k events, on the October build):
- each keystroke cost 330–400 ms on the GUI thread: Document copy 69–111 ms, `encodeAss` 26–32 ms, hash 5 ms, `ass_read_memory` 217–272 ms;
- a splice API made a one-line edit go from 249 ms to about 15 µs. It was pixel-identical to a fresh parse on 200 of 200 frames, but only with a collision-state reset;
- the fork's event index cut libass render CPU by 38–43% during playback, with identical frame hashes on 41,568 frames.

The code has changed since October, so these numbers set the order of magnitude, not a baseline.

---

## 1. Themes

Each theme merges findings that share one root cause. The proposed deep module puts the fix in one place.

### T1. Undo snapshots copy the whole Document

- **Merges:** CORE-1, CORE-7, CORE-9 (the grid's copy), APP-13, AUTO-4 (the host side), FX-4 (step 1), APP-7 and CORE-8 (the snapshot part), and GRID's "outside this area" note.
- **Symptom:**
  - RSS grows with every edit, up to 500 steps.
  - Each step holds the original file bytes, every record and every string.
  - Each commit, command, macro step and API write pays one full copy.
  - Big files and embedded fonts make it worse. CORE-7 shows each record costs about the size of a full Line.
- **Deep module:** keep the `EditSession` interface as it is. Change what a `State` holds.
  - *Step 1:* `SourceText` holds `std::shared_ptr<const std::vector<std::byte>>`. Copies share it. `DocumentBuilder` stays the only writer.
  - *Step 2:* Lines become `std::shared_ptr<const LineRecord>`, or a chunked persistent vector, with copy-on-write in `editLine`. A copied Document then copies pointers, not records.
  - *Step 3:* `touched` comes from the mutation calls, not from diffing two Documents.
  - *Seam:* the `State` member inside `EditSession`. No caller changes.
  - *Leverage:* autosave, save, node previews, the font hooks and macro undo steps all get cheap snapshots through the same Document value type.
- **Gain:**
  - Proven: the copies exist, and step 1 removes B bytes per step at once.
  - Inferred: RSS ≈ (S + 1) × (B + R × ρ + H) today. After step 2 it is about one Document plus the changed Lines.
  - Owner decision Q785 already asks for "undo shares unchanged lines".
- **Risk:**
  - `stepDocument(step)` and the History panel read old steps. Sharing keeps them working.
  - Copy-on-write must catch every write path (`editLine`, `arrangeLines`, the loaders).
  - Collides with #859 (it adds generated Lines to the Document) and #1664 (it builds the first step).

### T2. The whole script goes to libass again on each keystroke

- **Merges:** CORE-2, VIDEO-1, APP-1, VIDEO-6 (drag previews), VIDEO-14, CORE-12, FX-4 (the video part), and the preview branches of `showVideoSubtitles`.
- **Symptom:** with video open and live editing on (the default), each keystroke:
  - copies the Document;
  - encodes the whole renderer script;
  - compares it byte for byte;
  - makes libass parse it again.
  With no video, each commit still encodes and calls `prepare`. Visual-tool drags pay the same per pointer move.
- **Deep module:** a `SubtitleFeed` (render script) module between `EditSession` and `SubtitleRendererPort`.
  - *Interface:*
    - `documentChanged(revision, ChangeSet)`;
    - `draftChanged(const LineRecord &)`;
    - `previewChanged(PreviewOverlay)` for the template, node, layer, interpolation and visual-tool previews;
    - `bytes()` for callers that need the full script (export, tests).
  - *Inside:*
    - encoded event text cached per Line by `changeVersion`;
    - one live `ASS_Track`, edited in place and announced with the fork's `ass_track_events_modified`;
    - a full parse only when styles or Script Info change.
  - *Seam:* between `Application::showVideoSubtitles` and `VideoSession::setSubtitles`. The six branches of `showVideoSubtitles` become one call each.
- **Gain:**
  - Proven, October build: about 330–400 ms per keystroke on a 90k-event file. A splice took the libass part from 249 ms to about 15 µs.
  - Inferred: after the change the cost scales with the one changed Line, not with the file.
- **Risk:**
  - The renderer must stay pixel-identical to a full parse. The October run needed a collision-state reset to get there.
  - The oracle is two-sided: `encodeAss` of the full draft Document for the bytes, and `ass_render_frame` output for a full parse against an incremental update.
  - Collides with #1660 (`setVideoFonts`), #1623 and #1626 (node previews feed this path), and #859.

### T3. "Something changed" fans out with no delta

- **Merges:** APP-3, GRID-1, GRID-8, GRID-9, GRID-10 = APP-6, APP-4, APP-5, APP-12, FX-2, SHELL-4, SHELL-8, AUDIO-4, AUTO-13, CORE-3 (its `Api::documentChanged` caller), AUTO-6, GRID-6 (the 63-property `changed`), and AUDIO-16.
- **Symptom:**
  - Every commit runs `refreshViews()` (109 call sites). It rebuilds about 30 subsystems.
  - The Grid model is reset and deep-copied, and the reference model too.
  - Reading problems re-measure every Line. They are on by default.
  - The Problems list rebuilds up to 20,000 maps twice.
  - Hidden panels rebuild too: Styles, History, node docks and tabs.
  - Enter lags more as the file grows and as more panels open.
- **Deep module:** a document change feed.
  - *Interface:* `subscribe(DocumentId, fn(const ChangeSet &))`. A `ChangeSet` holds:
    - revision;
    - Lines changed, inserted, removed and moved;
    - styles touched;
    - Script Info touched;
    - selection only.
  - *Source:* `EditSession::run` and `commit`, which already know `Command::touches` and `recordTouched`.
  - *Seam:* `EditSession` on one side, the controllers on the other. `refreshViews()` shrinks to "the views of the active window".
  - *Grid side:* a `GridRows` module (GRID Design §1) applies the `ChangeSet` as `dataChanged`, `rowsInserted` and `rowsRemoved`, not a reset. It holds a `RowKind` per row, which #1667 and #859 both need.
  - *Locality:* each controller keeps its own "do I care" rule next to its own code.
- **Gain:**
  - Proven: the work is O(L) or O(P) per commit in each of a dozen consumers, whether or not their panel shows.
  - Inferred: commit cost drops to O(changed Lines) plus the visible rows.
- **Risk:**
  - Ordering matters today (`// MUST KILL: must run after editor().setDocument above`, `application.cpp:2850`).
  - Plugin events `document.changed`, `selection.changed` and `problems.changed` must keep their timing and payloads (API v1).
  - Hidden blocks, groups and generated runs depend on neighbouring rows. `GridRows` must update them locally or fall back to a reset.
  - Collides with #1667, #859, #1572 and #1663.

### T4. `Document::lines()` copies, and the Document has no index

- **Merges:** CORE-5, VIDEO-9, FX-18, GRID-3, GRID-6, CORE-10, GRID-4 (`GridSelection` part), VIDEO-3 (`currentWarning`), FX-6, APP-12 (`qcNoteLine`), AUTO-6 (`line(id)`), AUTO-7 = XCUT-7 (`linesGet`), CORE-14d.
- **Symptom:**
  - 299 call sites call an allocating `lines()`; 43 write their own id search.
  - Typing, arrow keys, playback with a visual tool, the spell-check walk and selection all scan the whole Document.
  - The spell-check walk is O(n²) and can freeze on 200k Lines.
- **Deep module:** a deeper Document read interface:
  - `const LineRecord *line(LineId) const`;
  - `std::optional<std::size_t> row(LineId) const`;
  - `LineView lines() const`, with no allocation;
  - `const StyleTable &styles() const`, cached by revision.

  Behind it sit an id → (section, index) map, kept by the mutations or rebuilt lazily after a structural edit, and the T1 shared storage.

  On the editor side, an `ActiveLine` snapshot caches the committed, shown and draft records and the sorted style names. It is keyed by session serial, revision and draft version.
  - *Seam:* the `core::Document` interface, which every caller already crosses.
- **Gain:**
  - Proven: the scans.
  - Inferred: per-keystroke and per-frame work stops growing with N.
- **Risk:**
  - The index must stay right across `arrangeLines`, `moveLine` and the loaders.
  - `LineId` is unique only within one Document.
  - Collides with #1664 (Document build) and #859.

### T5. Full repaints: `QQuickPaintedItem`, JS `Canvas` and whole-scene rebuilds

- **Merges:** GRID-2, GRID-11, SHELL-2, VIDEO-3, VIDEO-5, VIDEO-10, FX-13, AUDIO-1, AUDIO-2 (the Canvas part), AUDIO-3, AUDIO-14, GRID-13 (shaping without a cache).
- **Symptom:**
  - The Grid repaints its whole image on every change: a scroll step, a keystroke on the draft row, a selection change, a playback boundary. It reshapes every cell's text each time.
  - Every icon parses its own SVG and has its own texture.
  - The visual overlay, node grid, node wires and tap lane are JS Canvases, repainted in full.
  - The audio display rebuilds its whole scene graph and lays out all its text again on every redraw. The spectrum is re-rendered and re-uploaded on every scroll.
- **Deep modules, one per surface:**
  - **Grid:** `GridRows` (T3) hands the painter plain row structs. A per-row text-layout cache sits behind it. Later, a scene-graph item replaces the painted one.
  - **Icons:** `IconTheme` becomes a keyed, bounded raster and texture cache. `Icon` keeps its interface (`iconRole`, `color`, `accentColor`, `mirrored`) and becomes a thin view.
  - **Visual overlay:** a C++ `VisualOverlayItem::setOverlay(const visual::Overlay &)` that owns a `QSGNode` tree.
  - **Audio:** `AudioDisplayLayers` gives one revision per layer (waveform or spectrum tiles, marks, karaoke, timescale, cursor). `SpectrumTiles` render on a worker. The QSG and software adapters sit behind the same seam.
- **Gain:**
  - Proven: Qt says "Using scene graph API directly is always significantly faster" (research §1.4). The painted item uploads w × h × DPR² × 4 bytes per update.
  - Inferred: scroll and playback frame times. The harness must measure them.
- **Risk:**
  - Pixel parity: theme colours, elision, high contrast, outline text, the legacy spectrum column rule (ADR 0005), and the approved node mockups (ADR 0033).
  - UI tests that find items by `objectName`.
  - Collides with #1667 (minimap: must read `GridRows`, not copy the per-paint path), #1579 and #1666 (icons), and #1659 (crosshair toolbar QML).

### T6. Eager creation of panels, windows and dialogs

- **Merges:** SHELL-1, SHELL-3, SHELL-13, SHELL-14, SHELL-11, SHELL-9 (the Explorer model lives at window level), FX-2 (node docks), SHELL-4 (History is built though hidden), SHELL-7 (`var` typing raises the build cost).
- **Symptom:**
  - About 15 of 22 panel bodies, roughly 11k lines of QML, are built before the window shows.
  - Since #1602, the window appears only once the whole tree exists.
  - Each new window builds the same tree in one synchronous block.
- **Deep module:** `PanelDock { body: Component }`, with a read-only `bodyItem` and a static `minimumBodyHint`.
  - The dock creates its body when it first opens, when a layout restore needs it, or when a test asks (`Docking.ensureBody(name)`).
  - Header and toolbar registration move into the body.
  - `LazyWindow { component; keepFor }` covers the eager dialogs.
  - *Seam:* the `PanelDock` interface. About 82 id references from `Main.qml` into panels move behind it.
- **Gain:**
  - Proven: #1529 measured "Loading Main" at 1167 ms (xcb) and named the panel content as the rest of it. #1352 saw 7–8 s of CPU in the loaded Windows VM.
  - Inferred: the share the hidden panels take. The QML profiler attributes it.
- **Risk:**
  - Layout restore asks KDDW for minimum sizes (D5).
  - Tests read closed panels.
  - Large `Main.qml` diffs collide with #1663, #1657, #1666, #1595, #1656 and #1661.

### T7. Per-frame signal fan-out

- **Merges:** VIDEO-2, VIDEO-3, VIDEO-4, VIDEO-5, FX-6, FX-17 (`videoPreview` per frame), GRID-11, AUDIO-2 (60 Hz).
- **Symptom:**
  - During playback, `VideoController::changed` fires each frame. It reaches about 20 C++ listeners and every QML binding on its 13 properties, plus 15 more on `VideoViewController`.
  - Listeners build an F-sized timebase, scan all Lines (twice for visual-tool warnings), re-create fullscreen keyframe ticks and repaint the overlay Canvas.
  - The user sees dropped frames and high GUI-thread CPU while playing.
- **Deep module:** `VideoController` with two signals: `stateChanged` (open, ready, playing, frame count, streams) and `positionChanged` (time, frame, keyframe shown). `VideoSession` builds `LegacyTimebase` once per frame-times change and hands out a const reference.
  - *Seam:* the controller's NOTIFY signals. Half of it exists already, since `textsChanged` is timer-batched.
- **Gain:**
  - Proven: the per-frame emit and the listeners that allocate.
  - Inferred: GUI-thread time per frame.
- **Risk:** QML bindings must move to the signal that matches when the value really changes. Collides with #1659 in the same QML.

### T8. One-at-a-time inserts and edits

- **Merges:** CORE-4, FX-5, FX-7, AUTO-3, CORE-11 (the karaoke overlap scan), CORE-14c.
- **Symptom:** select-all Shift Times, Delete, Replace all, Paste, multi-Line field edits, node Apply, motion Apply and Lua `subs.insert`/`subs.delete` loops are O(k × N). They hang for seconds or more on big files.
- **Deep module:** batch mutations on the Document interface:
  - `editLines(const flat_hash_map<LineId, Fn> &)`;
  - `insertLines(anchor, std::span<LineRecord>)`;
  - the existing `removeLinesIf` and `arrangeLines`, which are already linear.

  In the Lua helper, a `StagedSubtitles` module stores Lines by pointer, erases in one pass and makes lazy undo points.
- **Gain:**
  - Proven: the nested loops, and that linear bulk operations already exist but only macros use them.
  - Inferred: commands become O(N + k).
- **Risk:**
  - Insert order and `ChangeMark` rules.
  - The Lua index semantics and error texts.
  - Collides with #1664, #859 and #1641.

### T9. No measurement harness

- **Merges:** XCUT-2, XCUT-13, plus the "Measure" line of every finding.
- **Symptom:**
  - No benchmark covers startup, end-to-end open, a keystroke, step or seek, playback, audio zoom, save or memory.
  - CI never runs `perf`.
  - The last observations predate Qt 6.12.0.
  - #1671 says a change with no measurement doesn't ship, so everything waits on this.
- **Deep module:** `hikari_perf_app`, which:
  - drives the real app through `run(…, ExitAfterWindowCreated)`;
  - adds `perf::runFresh` for fresh-process samples;
  - adds `processMemory(pid) → {rss, peak, pss | privateBytes}`, which replaces the unused `process_metrics`;
  - writes environment-gated trace probes (`HIKARISUB_PERF_TRACE`): `process_start`, `first_frame`, `open_staged`, `grid_first_paint`, `key_in`, `frame_swapped`.
  - *Seam:* the probe sink. When it is unset, a probe is a single branch.
- **Gain:** it is the enabler, not a speed gain.
- **Risk:** CI minutes, and noise on shared runners (D2). Collides with nothing.

### T10. glibc arenas and allocator policy

- **Merges:** XCUT-1, plus the allocation churn that T1–T5 cause, and XCUT-10 (each finished writer thread keeps its stack).
- **Symptom:** RSS stays at its peak after closing a big file, a video or a heavy panel. Software rendering (llvmpipe) makes it worse.
- **Module:** a small Linux allocator policy at process start in `main`: `mallopt(M_ARENA_MAX, n)`, then `malloc_trim(0)` after a tab, video or audio closes. mimalloc only if the harness says so (D3).
- **Gain:** proven in tests. #1055 measured 5.2–6.4 GB held by one test process, and `MALLOC_ARENA_MAX=2` fixed it. The effect on the shipped app is inferred.
- **Risk:** a lower arena cap adds lock contention, so re-measure playback and node Apply. Windows arm64 needs its own mimalloc redirect if mimalloc ships.

### T11. Lists handed to QML as `QVariantList` and replaced whole

- **Merges:** GRID-10, APP-5, SHELL-4, SHELL-8, AUDIO-2, AUDIO-16, FX-1, FX-3, AUTO-11, SHELL-12, SHELL-13 (plugin lists), AUTO-18.
- **Symptom:**
  - Each notify gives QML a new array, which resets the view and re-creates its delegates.
  - Getters rebuild the list on every read, even inside JS loops: FX-1 reads `nodes` 1 + 2W times per mouse move.
  - Lists flicker and lose their scroll position.
- **Module:** a small family of `QAbstractListModel`s, each with stable rows and `dataChanged` on the changed row: `HistoryModel`, `TabsModel`, `ProblemsModel`, `StyleRowsModel`, `TapSpansModel`, `AgentItemsModel::updateLast`, and `GraphView` for nodes and wires.
  - *Seam:* the Q_PROPERTY each panel binds to. Property names stay.
- **Gain:** proven: the rebuild per read and per notify. Inferred: delegate churn.
- **Risk:** QML that indexes the array (`panel.entries[...]`) needs a small change. Collides with #1663 and #1621/#1623 (node controller).

### T12. Whole-Document snapshots across the Lua wire

- **Merges:** AUTO-1, AUTO-2, AUTO-4, AUTO-5, AUTO-10, AUTO-15.
- **Symptom:**
  - Every macro run, check and preview converts and copies the Document about five times.
  - Opening the Automation menu or the palette snapshots the Document, sends it once per checkable script and flushes LuaJIT's compiled traces.
  - Template previews serialize every Line and then drop them.
- **Deep module:** `MacroWire`:
  - `lists(session) -> shared_ptr<const bytes>`, cached per content id;
  - `snapshot(session, canModify)`;
  - `header(doc)`.
  - The `rebuilt` rule is decided from marker flags, not by serializing.
  - In the helper, `StagedSubtitles` (T8).
  - *Seam:* `LuaScriptHost::send` takes bytes.
- **Gain:** proven: the copies. Inferred: per-run GUI-thread time drops to about one encode.
- **Risk:** the Lua-visible bytes must not change. A golden test over the `legacy-cases` fixtures covers that. Lua protocol stays v1.

### T13. Copies through the helper framing and IPC

- **Merges:** VIDEO-7, XCUT-4, AUDIO-6, AUTO-12, AUTO-16, AUTO-7, XCUT-7, XCUT-12.
- **Symptom:**
  - A paused seek copies each frame about eight times, partly on the GUI thread, and decodes on one thread.
  - Audio blocks are copied five times.
  - The decode buffer keeps a whole burst while reads end mid-frame.
  - JSON-lines peers rescan their buffer for each line.
  - API calls deep-copy their parameters.
- **Deep modules:**
  - a frame-transport seam inside `helper_protocol`, with move-out `Reader::take`, compaction in `feed`, and `reserve` in `Writer`. Later, an optional shared-memory ring inside protocol v1 (D13);
  - one `LineFramer`;
  - a `Json` interface that moves its members.
- **Gain:** proven: about 8 × frame bytes per seek (66 MB at 1080p). Inferred: the share of seek time.
- **Risk:** the framing is shared by the media, Lua and plugin helpers, so byte output must stay the same. The 64 MiB rule is a bug today (§5).

### T14. Text measuring with no cache

- **Merges:** FX-9 = AUTO-9, FX-8, FX-4 (an `ExtentsCache` per run), FX-12, AUDIO-3 (a `QFontMetrics` per string), GRID-2 (cell shaping), GRID-13.
- **Symptom:**
  - On Linux and macOS, each measure builds a `QImage`, a `QFont`, a `QFontInfo` match and a `QFontMetrics`.
  - Caches live for one run only.
  - Text on path re-measures every glyph on every pointer move.
  - Node previews measure every syllable twice.
- **Deep module:** a shared `TextMeasure` behind the existing `TextMeasurePort`. It holds a bounded LRU keyed by (style key, text), one `QFont` and `QFontMetricsF` per style, and one paint device. It is thread-safe and is cleared on `subtitleFontsChanged`.
- **Gain:** inferred.
- **Risk:** widths must stay bit-identical, because the karaoke goldens depend on them. Collides with #1641.

### T15. Blocking I/O on the GUI thread at start and open

- **Merges:** APP-8, APP-9, APP-11, APP-16, SHELL-5, SHELL-10, AUTO-8, AUTO-14, XCUT-8, XCUT-9, CORE-13, GRID-9, GRID-7, SHELL-9 = APP-14, AUDIO-5, AUDIO-11, AUDIO-15, XCUT-14, FX-16, AUTO-17, APP-15, VIDEO-15 (keyframe file).
- **Symptom:** slow start after a crash, or with an external font folder. A visible layout jump at start. Freezes when opening files, folders or the font picker filter.
- **Modules:** no single module. These are local fixes, plus three small deepenings:
  - `RecoveryStore::metaOf`;
  - an `Installer` registry cache;
  - lazy font leases (a path plus a loader).
- **Gain:** proven: the reads and their counts. Inferred: the times.
- **Risk:** #1664 owns the open path (APP-11, CORE-13, XCUT-8). #1660 owns font loading on video open.

### T16. Caches with no limit, and buffers that are never released

- **Merges:** AUDIO-7, AUDIO-8, FX-11, AUTO-10, APP-19 = XCUT-11, CORE-14a, VIDEO-8, VIDEO-14, FX-12 (faces), SHELL-13 (lazy loaders never released), XCUT-4 (decode buffer), AUDIO-17.
- **Symptom:** RSS climbs during a session and doesn't come down.
- **Module:** each cache gets a byte budget at its own interface (spectrum, node cache, libass tracks, overlay buffers). There is no shared module; the policy is "every cache states its bound".
- **Gain:** inferred. AUDIO-7's upper bound is about 3.2 GiB (formula).
- **Risk:** low. The caches don't change output.

### T17. Threads made by hand, and fan-outs that take every core

- **Merges:** XCUT-6, XCUT-10, AUDIO-1 (a pool per fill), AUDIO-12, FX-12 (one lock for all outlines), FX-15 (one Lua node forces a single thread), VIDEO-7 (decode threads).
- **Symptom:** stutter when two fan-outs overlap, idle cores during playback, threads that leak until quit.
- **Deep module:** a `TaskPool` with `submit(fn) → future`, `parallelFor(n, fn)` and one process-wide width.
  - *Seam:* inside `application/`, Qt-free, injected like a port.
- **Gain:** inferred.
- **Risk:** keep the node `stable_sort` order and the Lua single-thread rule. Collides with #1623 and #1626, so land the pool first.

### T18. Save and autosave on the GUI thread

- **Merges:** CORE-8, APP-7, CORE-9 (`knownBytes`), CORE-13 (the copy kept for the check), XCUT-10, CORE-14a.
- **Symptom:** a stall on Ctrl+S, and a hitch every 20 s while typing in a big file.
- **Deep module:** one durable writer (`#1311` Track A step 4). It takes `(DocumentId, immutable snapshot, destination kind)` and returns a ticket. Inside: encode on a worker, a hash-based external-change check, the atomic write, recovery generations and one writer thread.
- **Gain:** inferred. It needs T1 step 2 first, so the snapshot is cheap.
- **Risk:** the external-change refusal must still fire (#1562 relies on it). The order of `markSaved` and `amendActiveLine` must stay.

### T19. Polling timers and idle work

- **Merges:** APP-10, SHELL-6, APP-17, APP-18, SHELL-15.
- **Symptom:**
  - `settings.toml` is rewritten every minute, and the watcher then parses it again.
  - The layout is serialized three times every 5 s.
  - Ten app-wide event filters see every event.
  - Laptops wake up while the app is idle.
- **Module:** none. Use save-on-change with a debounce.
- **Gain:** proven: the timers. Inferred: wakeups.
- **Risk:** #1668 (settings sync) collides with APP-10.

---

## 2. Ranked list

Rank = user-visible impact ÷ effort. The harness is first because every other item needs it. Impact: H, M or L. Effort: S (≤ 2 days, one or two files), M (a module, a week), L (several modules or a new deep module). Rust: now, later or no. Every finding ID from the nine area files appears here or in the tail table (CORE-14 as its parts a–d).

| # | ID(s) | Summary | Impact | Effort | Depends on | Card collisions | Rust |
|---|---|---|---|---|---|---|---|
| R01 | XCUT-2, XCUT-13 | Harness: startup, open, keystroke, seek, playback, memory; nightly observation; Callgrind and heaptrack gates | H (enabler) | M | — | none | no |
| R02 | VIDEO-1 (fix 1) | Skip the encode and libass `prepare` on commit when no video is open | H | S | R01 | #1660 | no |
| R03 | CORE-3 | `history()` is O(S × N) on every commit and keystroke; add `stepName` and store `activeRow` at push | H | S | R01 | none | no |
| R04 | GRID-3 | The spell-check walk is O(n²); hoist `lines()` out of the loop | H | S | — | none | no |
| R05 | CORE-1 (step 1), APP-13 | Share `SourceText` bytes between undo steps; font hooks stop copying every Document | H | S | R01 | #1664, #859 | later |
| R06 | GRID-1 (reference skip), FX-2, APP-5 (coalesce), APP-6 (`available`), GRID-9 (spell-only), SHELL-8 (emit), AUDIO-4 (key), SHELL-4 (local) | Quick gates on the commit fan-out: skip work that didn't change or isn't shown | H | S | R01 | #1663, #1667 | no |
| R07 | GRID-4, CORE-10 (local) | Selection: count hidden rows only when accessibility is on; one `dataChanged`; cache displayed rows | H | S | — | #1667 | no |
| R08 | AUDIO-2 | Tap lane: emit only when spans change; stable list model; no Canvas per span | H | S | — | none | no |
| R09 | AUTO-2 (local) | Automation menu: snapshot only when a check is stale; one encode for all scripts; no JIT flush (D6.1) | H | S | — | #1649 (QML only) | no |
| R10 | XCUT-1 | Linux arena cap plus `malloc_trim` on close (D3) | H | S | R01 | none | no |
| R11 | APP-2 | Scrub the crash log lazily; index known texts per revision | H | S | — | none | later |
| R12 | GRID-2 (local), GRID-11 (local) | Grid paint: cache widths, headers and mono font; repaint changed rows only | H | S | R01 | #1667 | no |
| R13 | APP-10 | Star prompt: state file, persist on quit or every 10 min; settings store ignores its own writes (D10) | M | S | — | #1668 | no |
| R14 | GRID-5 | Grid filter: debounce, hand-written tag skipper, cached search key per row | M | S | — | none | no |
| R15 | APP-8 | Recovery store reads `meta` only at start; call it once from QML | M | S | — | none | later |
| R16 | CORE-2 (local), APP-1, VIDEO-14, CORE-12 | Draft overlay in the encoder instead of a Document copy; a revision key instead of `videoScript` bytes; encoder per-record fixes | H | M | R05 | #1660, #1623 | later |
| R17 | CORE-5, VIDEO-9, FX-18, GRID-6, CORE-10 (index) | Document index (`line`, `row`, `LineView`, cached `styles`), plus `ActiveLine` in the editor | H | M | R05 | #1664, #859 | no |
| R18 | CORE-4, FX-5, FX-7 | Batch mutations (`editLines`, `insertLines`); rewrite the command loops, node Apply and motion Apply | H | M | R17 | #1664, #859, #1641 | no |
| R19 | VIDEO-2, VIDEO-3, VIDEO-4, VIDEO-5, FX-6, FX-17 | Split `VideoController` into state and position; cached timebase; no per-frame Line scans | H | M | R01 | #1659 | no |
| R20 | VIDEO-7 (local), XCUT-4 | Seek path: move instead of copy, compact the decoder, decode threads per use (D12), paused overlay on the worker | H | M | R01 | none | later |
| R21 | AUTO-1, AUTO-5 | `MacroWire`: cached lists, `rebuilt` from flags, header-only snapshots | H | M | R09 | #1664 | later |
| R22 | AUTO-3, AUTO-4 | `StagedSubtitles` in the Lua helper: pointer storage, one-pass erase, lazy undo points | H | M | — | none | no |
| R23 | FX-1, FX-3, FX-17, FX-13 | Node `GraphView` snapshot, list models, split signals, no preview on layout-only edits, Shapes for wires | H | M | — | #1623, #1621 | no |
| R24 | FX-4, FX-8, FX-9, AUTO-9, FX-12 | Shared `TextMeasure` cache, `PreviewSession`, one run per preview, outline cache in the port | H | M | — | #1641, #1660 | no |
| R25 | SHELL-2 | `IconTheme` raster and texture cache; colour setters stop parsing | H | M | R01 | #1579, #1666 | later |
| R26 | CORE-1 (step 2–3), CORE-7 | Lines shared copy-on-write between steps; `touched` from mutations; smaller records | H | L | R05, R17 | #859, #1664 | later |
| R27 | APP-3, GRID-1 (delta), GRID-8, APP-4, APP-12, GRID-10, AUTO-13 | Document change feed and `GridRows` with `RowKind`; no model reset on commit | H | L | R17, R06 | #1667, #859, #1572 | later |
| R28 | SHELL-1, SHELL-3, SHELL-13 | Lazy `PanelDock` bodies; incubated later windows; `LazyWindow` for dialogs (D5) | H | L | R01 | #1663, #1657, #1666, #1595, #1656, #1661 | no |
| R29 | VIDEO-1 (fix 3), CORE-2 (deep) | `SubtitleFeed`: one live `ASS_Track` edited in place through `ass_track_events_modified` | H | L | R16 | #1660, #1623, #1626 | later |
| R30 | AUDIO-1, AUDIO-3, AUDIO-7, AUDIO-14 | `AudioDisplayLayers` plus `SpectrumTiles`; spectrum byte budget | H | L | R01 | none | later |
| R31 | GRID-2 (deep), GRID-11 (ticks) | Grid as a scene-graph item with cached glyph nodes | H | L | R27 | #1667 | no |
| R32 | XCUT-3 | Measure the #1265 batch-root workaround; drop it on a fixed Qt patch release (D4) | M | S | R01 | #1655 | no |
| R33 | APP-7, CORE-8, CORE-9 (`knownBytes`), XCUT-10, CORE-14a | Durable writer: skip unchanged autosaves now; encode on a worker; one writer thread | M | M | R26 | #1562 | later |
| R34 | APP-9 | External fonts: list at start, read lazily on a worker | M | M | — | #1660 | no |
| R35 | AUTO-7, XCUT-7, XCUT-12, AUTO-13 (listener check) | API: no parameter copy, moved JSON members, id map in `linesGet`, cached schema patterns | M | S | — | #1459 | later |
| R36 | AUTO-8, AUTO-14 | Stagger helper starts; one autoload plan; lazy MoonScript (D6.2); registry and manifest cache | M | M | — | #1665, #1668, #1640 | later |
| R37 | VIDEO-6 | Visual-tool `ToolContext` cache; build the trimmed preview Document directly | M | M | R17, R16 | #1659 | later |
| R38 | SHELL-5 | Restore the saved layout before the show; stop `startupMs` after the restore | M | M | R28 | #1661, #1656 | no |
| R39 | VIDEO-8 | Screen-size overlay: clip to the visible area; throttle resizes; size-class buffers | M | M | — | none | no |
| R40 | AUDIO-5, AUDIO-17 | `PeakPyramid` saved beside the cache; reuse audio across tabs and windows (D15) | M | M | — | none | later |
| R41 | AUDIO-6, AUDIO-15 | Audio load: two or three reads in flight; vectorised peaks; `appendFrames` off the GUI thread | M | M | R20 | none | later |
| R42 | AUDIO-10 | Lock chain: `pread`, no disk I/O under the display lock, lock-free `position()` | M | M | — | none | later |
| R43 | XCUT-6, AUDIO-12 (threads), FX-15 (parallel part) | `TaskPool` with one thread budget | M | M | — | #1623, #1626 | no |
| R44 | SHELL-6 | Save the layout on change, not every 5 s | M | S | — | #1656 | no |
| R45 | AUTO-11 | Agent streaming: append in place; update the last row only | M | S | — | none | no |
| R46 | AUTO-6 | Template editor listens only to run start and end, not to every log line | M | S | — | none | no |
| R47 | GRID-7 | Find and replace in folders on a worker, with Cancel; fix the total (D22) | M | M | — | none | later |
| R48 | SHELL-10 | Colour-scheme portal: async only; skip it unless "follow system" | M | S | — | none | no |
| R49 | FX-11 | Cap the node cache by bytes; Apply doesn't fill it | M | S | — | #1623 | no |
| R50 | AUTO-10 | `takeResult()`; keep the run log once | M | S | — | none | no |
| R51 | AUTO-12 | One `LineFramer` for program plugins, the sidecar and stderr | M | S | — | none | now (with framing) |
| R52 | SHELL-9, APP-14 | Explorer: children hashed by name; folder loads on the scan thread | M | S | R28 | #1562 | no |
| R53 | FX-15 | Lua node: one state per run and code hash, batched Lines (D6.8) | M | M | R43 | none | no |
| R54 | FX-14 | Drawings as contours between shape nodes; serialize once | M | M | — | #1623, #1626 | later |
| R55 | FX-16 | Font family list: hash set; Windows coverage index built at scan time | M | M | — | #1660 | no |
| R56 | FX-10 | Motion window: cache the parsed track; debounce the binding | M | S | — | none | now (parser) |
| R57 | CORE-6 | Extradata lookups by hash map at load and save | M | S | — | #859 | later |
| R58 | CORE-13, XCUT-8, APP-11 | Open path: take ownership of bytes, size hint, split only 9 commas, worker staging | M | S | #1664 | #1664 | later |
| R59 | SHELL-11 | Settings: lazy pages; `setSetting(id, value)` commits one key | M | M | — | #1658, #1576, #1668 | no |
| R60 | AUDIO-12 | Vocal onsets: one `OnsetService`, split across a pool | M | M | R43 | none | later (pilot option) |
| R61 | VIDEO-10 | Skip the overlay upload when libass reports no change | M | S | — | none | no |
| R62 | AUDIO-9 | Dummy audio: flat or constant peaks instead of w × samples reads | M | S | — | none | no |
| R63 | SHELL-7 | `ShellHost` typed interface; `ComponentBehavior: Bound`; AOT stats in CI | M | L | R28 | every `Main.qml` card | no |
| R64 | XCUT-5 | LTO on package presets; Linux needs Clang, or BFD or mold (D17) | M | M | R01 | #1655, #1526 | no |

### Tail: low impact, kept so nothing is dropped

| ID | Summary | Impact | Effort | Depends on | Card collisions | Rust |
|---|---|---|---|---|---|---|
| CORE-11 | srv3 export: sort-and-sweep overlap check; fewer copies | L | S | — | none | now-able (with srv3 port, later) |
| CORE-14b | `wordDiff` table of up to 8 MB; Myers or Hirschberg | L | S | — | none | no |
| CORE-14c | `applyProjectGarbage` rescans sections about 14 times per save | L | S | — | #859 | no |
| CORE-14d | `loadSubtitle` calls `lines()` per attempt | L | S | — | #1664 | no |
| VIDEO-11 | VSFilter: fill the white buffer once per size; SIMD premultiply | L–M (Windows) | S | — | none | no |
| VIDEO-12 | Player frames: SIMD narrowing; later a GPU frame lease | L–M | M | R01 | none | later |
| VIDEO-13 | CPU Y'CbCr fallback: reuse one converted frame | L | S | — | none | later |
| VIDEO-15 | Dummy frame shared; keyframes parsed from views; SIMD composite | L | S | — | none | now (keyframe parser) |
| AUDIO-8 | Display scratch buffer keeps its largest read; downmix in chunks | M (memory) | S | — | none | later |
| AUDIO-11 | PortAudio re-initialises on each stream open; rescan only on device change | L–M | S | — | none | no |
| AUDIO-13 | Lua `FrequencyPeaks` makes a new spectrum per call | L–M | M | R30 | none | later |
| AUDIO-16 | Kanji timer pairs rebuilt twice per change | L | S | — | none | later |
| GRID-12 | Highlighter re-highlights up to three times per keystroke | L | S | — | none | no |
| GRID-13 | Fit column measures every row (D21) | L | S | — | none | no |
| GRID-14 | Accessible `selectedCells` makes n × c cells after Select all | L | S | — | none | no |
| SHELL-12 | Quick pick: flat score buffer, subsequence pre-check, no reset | L | S | — | none | later |
| SHELL-14 | One focus ring per window instead of one per control | L | M | R28 | #1663 | no |
| SHELL-15 | App-wide event filters: per window, type check first | L | S | — | none | no |
| APP-15 | Resolution preview copies and scales the frame per image | L | S | — | none | no |
| APP-16 | All 9 catalogues loaded at start; plugin manifests read twice; seeding stat per entry (D18) | L | S | — | #1665 | no |
| APP-17 | Analytics serializes the queue per event | L | S | — | none | no |
| APP-18 | Single-instance hand-off waits up to 5 s; 1 s reclaim timer. No change needed | L | — | — | none | no |
| APP-19, XCUT-11 | Log keeps every entry; `logLibass` formats before the category check (D19) | L | S | — | none | no |
| AUTO-15 | Lua bridge per-access costs; table presizing changes `pairs()` order (D6.6) | L | S | — | none | no |
| AUTO-16 | Sidecar request dumped twice | L | S | — | none | no |
| AUTO-17 | Unload and quit wait for helpers one at a time | L | S | — | none | no |
| AUTO-18 | Script drop-down filter lower-cases every item per keystroke | L | S | — | #1642 | no |
| XCUT-9 | Packaged Linux starts re-exec through `/usr/bin` | L | S | — | none | no |
| XCUT-14 | First sandboxed Windows start rewrites ACLs on the calling thread | L | S | — | none | no |

---

## 3. Proposed cards

Fifteen cards. PERF-0 goes first. Each card takes its "before" numbers from PERF-0 on `main`, then the same numbers after.

**Files shared by many cards.** `src/app/application.cpp` (PERF-2, 3, 5, 6, 8, 14 each touch different functions), `src/ui/Main.qml` (PERF-4, 8, 10, 11, 13) and `src/ui/line_editor_controller.cpp` (PERF-1, 3). Merge these one at a time, and syntax-check the merge-tree result for duplicate definitions before merging (memory: #1267 over #1279).

### PERF-0: Harness and baselines

- **Scope:** `hikari_perf_app` with `runFresh`, `processMemory` and trace probes. Add `perf.subtitles` and `perf.spelling` to `run-observations.sh`. A nightly `*-perf` observation workflow. Callgrind and heaptrack gates on the Qt-free benchmarks (D2). New workloads, each named by the finding that needs it:
  - `core.edit_session.commit.50k`, `core.ass_save.*`, `perf.api`;
  - `app.live_edit.keystroke`, `ui.grid_model.commit_one_line`, `ui.grid_select.alternate_rows`, `ui.editor.keystroke`;
  - `subtitles.prepare.G`, seek and step, playback, audio zoom;
  - the memory cycle.
- **Findings:** XCUT-2, XCUT-13, plus every "Measure" line.
- **Order:** first. It has no dependencies. Take the beta.7 baseline on sapphire and ruby, and inventory sapphire again first, since its record says Qt 6.11.2.
- **Measure:** this card produces the "before" numbers for every other card.
- **Files:** `tests/perf/*`, `tests/support/perf/*`, `tools/perf/*`, `src/backends/process_metrics.cpp`, probe calls in `src/app/main.cpp` and `composition.cpp`, a new `.github/workflows/perf-nightly.yml`, `CMakePresets.json` (test presets only).
- **Collisions:** #1526 and #1655 touch presets. Keep to test presets.

### PERF-1: Document storage, index and history

- **Scope:**
  - Shared `SourceText`.
  - Lines shared copy-on-write.
  - `touched` from mutations.
  - The read interface: `line`, `row`, `LineView`, cached `styles`.
  - `history()` fix.
  - `ActiveLine` in the editor.
  - The font hooks hand out `const Document *`.
  - Smaller records, by holding large variant members by pointer.
- **Findings:** CORE-1, CORE-3, CORE-5, CORE-7, VIDEO-9, FX-18, GRID-6 (scans and style caches), APP-13.
- **Order:** right after PERF-0. PERF-2, 3, 6 and 14 (the writer) build on it. Land the shared source and the `history()` fix first as one small PR, then the index, then copy-on-write.
- **Measure:**
  - Per-commit p50 and p95, and heaptrack peak, after 100 and 500 commits on 50k Lines plus a 5 MB font variant.
  - `ui.editor.keystroke.{5k,50k,200k}`.
  - `Document::lines()` call count per keystroke.
- **Files:** `src/core/include/hikari/core/document.h`, `src/core/ass_load.cpp`, `src/core/style.cpp`, `src/application/edit_session.*`, `src/api/events.cpp`, `src/api/undo_groups.cpp`, `src/ui/line_editor_controller.*`, and the hooks in `src/app/application.cpp:1322-1415`.
- **Collisions:** #1664 (Document build and undo baseline) and #859 (generated Lines, codec). Land the storage change before #859 part 1 and before #1664 step 2 (D11).

### PERF-2: Batch mutations and the callers that loop

- **Scope:** `editLines` and `insertLines` in core. Rewrite the per-id loops: Shift Times, Replace all, Delete, Duplicate, Paste, multi-Line field edits, visual tools, node Apply, motion Apply, and the rest of the CORE-4 list. Selection by index. The spell-check walk. Extradata hash maps.
- **Findings:** CORE-4, CORE-6, CORE-10, GRID-3, GRID-4 (`GridSelection`), FX-5, FX-7, CORE-11.
- **Order:** after PERF-1's index. GRID-3 can go ahead at once.
- **Measure:**
  - Select-all Shift Times, Delete, Replace all and Paste on 50k Lines: wall time in `EditSession::run`.
  - Node Apply on 2,000 Lines with a per-character preset.
  - Motion Apply on 5 Lines × a long track.
  - One spell-check `next` on 50k clean Lines.
- **Files:** `src/core/ass_load.cpp` (mutations), `src/core/extradata.cpp`, `src/core/export_srv3.cpp`, `src/core/srv3_ass.cpp`, `src/application/{shift_times,find_replace,grid_commands,grid_clipboard,text_commands,visual_tools,grid_selection,spell_checker,motion_data,node_effects}.cpp`.
- **Collisions:** #1641 (`node_effects.cpp`), #1664 and #859.

### PERF-3: Render script and SubtitleFeed

- **Scope:**
  - Step 1: no encode when no video is open.
  - Step 2: a draft overlay in the encoder, a revision key instead of `videoScript`, and the encoder's per-record fixes.
  - Step 3: the `SubtitleFeed` module with one live track, `ass_track_events_modified` and a parity test (D8).
  - The visual-tool `ToolContext` and direct trimmed previews.
  - Skip uploads on unchanged overlays.
- **Findings:** CORE-2, VIDEO-1, APP-1, VIDEO-14, CORE-12, VIDEO-6, VIDEO-10, FX-4 (the video part).
- **Order:** step 1 right after PERF-0. Step 2 after PERF-1's shared storage. Step 3 behind its parity test. VIDEO-6 after PERF-1's index.
- **Measure:**
  - E (keystroke → presented frame) p95 on G + V.
  - Commit → idle with no video.
  - `prepare` time.
  - Pointer → frame p95 while dragging Scale.
  - `overlayUploads` per second.
- **Files:** `src/app/application.cpp` (`showVideoSubtitles`, `refreshVideo`), `src/app/application_translation.cpp`, `src/core/ass_save.cpp`, `src/application/video_session.cpp`, `src/backends/libass_renderer.cpp`, `src/application/visual_tools.cpp`, `src/application/visual_transform.cpp`, `src/ui/visual_tools_controller.cpp`, `src/ui/video_presenter.cpp`.
- **Collisions:** #1660 (`setVideoFonts`), #1623 and #1626 (node previews), #1659 (visual toolbar QML).

### PERF-4: Change feed and the commit fan-out

- **Scope:**
  - *Phase 1, quick gates:*
    - skip the reference reset;
    - skip node reloads while node mode is hidden;
    - rebuild the Problems list once;
    - `available()` without decoding;
    - spell-only invalidation when a dictionary loads;
    - emit `tabsChanged` only when tabs change;
    - leave the revision out of the audio reselect key (D14);
    - check for listeners before building API events.
  - *Phase 2:* `ChangeSet` from `EditSession`; `GridRows` with `RowKind`; per-line reading-problem caches; a QC note sweep; list models for Problems, Styles, History and Tabs.
- **Findings:** APP-3, APP-4, APP-5, APP-6, APP-12, GRID-1, GRID-8, GRID-9, GRID-10, FX-2, SHELL-4, SHELL-8, AUDIO-4, AUTO-13, AUDIO-16.
- **Order:** phase 1 after PERF-0. Phase 2 after PERF-1 and before #1667 (D11).
- **Measure:**
  - `refreshViews` per commit, split by callee, with Problems, Styles and QC open on 20k Lines.
  - `ui.grid_model.commit_one_line.{50k,200k}`.
  - Delegate creations per commit.
- **Files:** `src/app/application.cpp` (`refreshViews`, the spelling slots, `refreshAudio`), `src/app/{reading_problems,problems_controller,style_manager_controller,qc_notes_controller,application_tabs,api_host}.cpp`, `src/ui/{shell_controller,line_table_model,node_effects_controller}.cpp`, `HistoryPanel.qml`, `StylesPanel.qml`, `QcNotesPanel.qml`, `DocumentTabBar.qml`, `src/api/events.cpp`.
- **Collisions:** #1667, #859 (Grid row kinds), #1572 (new consumers), #1663 (panel empty states), #1459 (problems).

### PERF-5: Grid painting

- **Scope:**
  - Cache widths, headers and the mono font.
  - Repaint only changed rows.
  - A per-row text-layout cache, with mark positions read from the layout.
  - The filter debounce and search key.
  - Highlighter: one pass.
  - Fit column on candidate rows only.
  - Cap accessible `selectedCells`.
  - Later: a scene-graph item that reads `GridRows`.
- **Findings:** GRID-2, GRID-5, GRID-11, GRID-12, GRID-13, GRID-14.
- **Order:** after PERF-4 phase 1. The scene-graph step comes after `GridRows` (PERF-4 phase 2).
- **Measure:**
  - `ui.grid_paint` through `LineFilterModel` with 300-character tagged Lines and spell marks.
  - The scroll frame interval at 1× and 2× DPR on the #1664 file.
  - `ui.grid_filter.type_query.50k_lines`.
- **Files:** `src/ui/line_grid.*`, `src/ui/line_table_model.cpp` (filter part only), `src/ui/line_grid_accessible.cpp`, `src/ui/editor_highlighter.cpp`, `GridFilterField.qml`, `GridScrollBars.qml`.
- **Collisions:** #1667 (same files; D11), #859 (the `.hss` Grid).

### PERF-6: Video per-frame fan-out

- **Scope:**
  - Split `VideoController` into `stateChanged` and `positionChanged`.
  - A cached `LegacyTimebase`.
  - Visual-tool overlay: emit only when shapes change; a cached warning; later a scene-graph overlay item (D16).
  - Fullscreen ticks refresh only on a real change.
  - Node-mode sources searched by time.
- **Findings:** VIDEO-2, VIDEO-3, VIDEO-4, VIDEO-5, FX-6, FX-17.
- **Order:** after PERF-0. The overlay lookup uses PERF-1's index.
- **Measure:**
  - 60 s of V playback: GUI-thread time per frame, dropped presentations and binding evaluations.
  - With Position and 1 or 200 targets.
  - Fullscreen item creations per second.
- **Files:** `src/ui/video_controller.*`, `src/ui/video_view_controller.cpp`, `src/ui/video_fullscreen_controller.cpp`, `VideoFullscreen.qml`, `VisualOverlay.qml`, `src/ui/visual_tools_controller.cpp` (the frame handler), `src/application/video_session.cpp` (timebase), `src/application/visual_position.cpp`, `src/ui/node_effects_controller.cpp` (`videoTimeChanged`), and `application.cpp` signal wiring.
- **Collisions:** #1659 (crosshair toolbar QML).

### PERF-7: Frame transport and seek

- **Scope:**
  - Framing: move instead of copy, compaction, `reserve`.
  - Decode thread count per use (D12).
  - The paused overlay rendered on the `PlaybackPipeline` worker.
  - The 64 MiB fix (§5 BUG-1).
  - Screen-size overlay clipping and throttling.
  - Player frame narrowing, the CPU fallback buffer, the shared dummy frame, and the keyframe parse.
  - The shared-memory ring is a later step (D13).
- **Findings:** VIDEO-7, XCUT-4, VIDEO-8, VIDEO-12, VIDEO-13, VIDEO-15, VIDEO-11.
- **Order:** after PERF-0. The framing copy fix lands **before** the Rust framing trial (§4), so the oracle pins the better behaviour.
- **Measure:**
  - 1,000 seeded seeks: p95 and p99 against the contract (500 ms warm).
  - Step-key hold: presented frames per 10 s.
  - Allocations per step.
  - The zoom and resize memory cycle with screen-size overlays on.
- **Files:** `src/backends/helper_protocol.*`, `src/backends/helper_host.cpp`, `src/backends/ffms_indexed_source.cpp`, `src/helpers/media/{media_helper,frame_batch}.cpp`, `src/application/{video_session,subtitle_render,video_sources,keyframe_files}.cpp`, `src/backends/{overlay_blend,video_frame_bgra,csri_renderer}.cpp`, `src/ui/video_presenter.cpp`.
- **Collisions:** #1572 and #1660 add media helper commands but don't touch the framing. Rebase on them if they land first.

### PERF-8: Audio display

- **Scope:**
  - `AudioDisplayLayers` and `SpectrumTiles`.
  - A long-lived pool.
  - The spectrum byte budget.
  - The scratch buffer in chunks.
  - Dummy-audio peaks.
  - The tap lane model.
  - The software-path cursor node.
- **Findings:** AUDIO-1, AUDIO-2, AUDIO-3, AUDIO-7, AUDIO-8, AUDIO-9, AUDIO-14.
- **Order:** AUDIO-2, AUDIO-9 and the AUDIO-7 budget first, since they are S. Layers and tiles next, behind a byte oracle against today's `render()` output.
- **Measure:**
  - 100 wheel scrolls and 100 boundary drags with the spectrum on in a 2000 × 300 panel: sync time and frame times.
  - Tap mode: delegate creations.
  - `cacheBytes()` after a zoom sweep.
- **Files:** `src/ui/audio_controller.*`, `src/ui/audio_display_item.*`, `src/application/{audio_spectrum,audio_display}.cpp`, `src/application/audio_karaoke.cpp` (measuring), the tap lane in `Main.qml` (`:6793-6855`).
- **Collisions:** none open.

### PERF-9: Audio load, I/O and sharing

- **Scope:**
  - Two or three reads in flight.
  - Vectorised peaks.
  - `appendFrames` and the cache-writer wait off the GUI thread.
  - `pread` and no I/O under the lock.
  - Lock-free `position()`.
  - PortAudio rescans only on device change.
  - `PeakPyramid`.
  - `AudioLibrary` (D15).
  - `OnsetService`.
  - `FrequencyPeaks` reuse.
- **Findings:** AUDIO-5, AUDIO-6, AUDIO-10, AUDIO-11, AUDIO-12, AUDIO-13, AUDIO-15, AUDIO-17.
- **Order:** after PERF-7's framing change (they share `helper_host`). `OnsetService` after PERF-14's `TaskPool`.
- **Measure:**
  - 2-hour file: open → Ready, GUI busy time.
  - Tab switch → first waveform paint.
  - Underflow count with the spectrum on during playback.
  - `detectVocalOnsets` on 24 minutes.
- **Files:** `src/application/{audio_box,audio_display,vocal_onsets,automation_services}.cpp`, `src/backends/{audio_box_player,portaudio_output}.cpp`, `src/app/{ai_karaoke,application_tabs}.cpp` (audio parts), `src/app/include/hikari/app/application.h` (`WindowMedia`).
- **Collisions:** none open.

### PERF-10: Lazy shell build

- **Scope:**
  - `PanelDock { body: Component }` and `Docking.ensureBody`.
  - Incubation for later windows.
  - `LazyWindow` for eager dialogs, and release after close.
  - Restore the layout before the show (D5).
  - Explorer model created with its panel.
  - One focus ring per window.
- **Findings:** SHELL-1, SHELL-3, SHELL-5, SHELL-9, SHELL-13, SHELL-14, APP-14.
- **Order:** after PERF-0. Send the coordinator the subtree list first, as #1352 did.
- **Measure:**
  - "Loading Main" median of 5 under vx11 with an empty QML cache.
  - The object count from `cold_start_tests`.
  - Time to `arrangementSettled`.
  - `createShellWindow` block length.
  - RSS after the first frame.
- **Files:** `src/ui/Main.qml` (the docking area and dialogs), `src/ui/panel_dock.cpp`, `src/ui/docking.cpp`, `src/ui/workspace_layout.cpp`, `src/app/main_incubation.cpp`, `src/app/application.cpp` (`createShellWindow`), `src/ui/explorer_model.cpp`, `src/ui/style/{Button,FocusFrame}.qml`, `DialogWindow.qml`.
- **Collisions:** #1663, #1657, #1666, #1595, #1656, #1661, #1658. This is the hardest card to keep parallel (D11).

### PERF-11: Icons and start-up I/O

- **Scope:**
  - The `IconTheme` cache.
  - The async portal read.
  - Recovery `metaOf`.
  - Lazy external fonts.
  - Generated preset names instead of loading every catalogue.
  - One `PluginManager` refresh.
  - The re-exec skip for packages.
  - Async settings put (`setSetting`) and lazy Settings pages.
- **Findings:** SHELL-2, SHELL-10, SHELL-11, APP-8, APP-9, APP-16, XCUT-9.
- **Order:** after PERF-0. Do icons before #1579 if possible.
- **Measure:**
  - `QSvgRenderer` constructions at start.
  - A theme switch.
  - `process_start` → `first_frame` p95 with 20 recovery bundles and a 300 MB font folder.
  - `strace -c` open counts.
- **Files:** `src/ui/icon_theme.*`, `Icon.qml`, `src/ui/{theme,portal_colour_scheme}.cpp`, `src/application/recovery_store.cpp`, `src/app/application.cpp` (recovery rows), `StartupOffer.qml`, `src/app/font_catalogs_controller.cpp`, `src/application/font_families.cpp`, `src/app/{application_language,localisation,plugin_manager,user_folder}.cpp`, `cmake/DesktopIntegration.cmake`, `SettingsDialog.qml`.
- **Collisions:** #1579 and #1666 (icons), #1660 (fonts), #1658 and #1576 (Settings), #1665 (manifests).

### PERF-12: Automation and plugins

- **Scope:**
  - `MacroWire` and `StagedSubtitles`.
  - Menu checks only when stale, without the JIT flush (D6.1).
  - Header-only previews.
  - `takeResult`.
  - Template editor signals.
  - Agent streaming.
  - `LineFramer`.
  - API JSON moves and the `linesGet` map.
  - Schema pattern cache.
  - Registry cache.
  - Staggered helper starts and lazy MoonScript (D6.2–D6.4).
  - Small bridge costs (D6.6).
  - Sidecar single dump.
  - Parallel shutdown waits.
  - Drop-down filter.
- **Findings:** AUTO-1 to AUTO-18 (except AUTO-9, which is in PERF-13), XCUT-7, XCUT-12.
- **Order:** after PERF-0. `MacroWire` benefits from PERF-1's shared lines but doesn't need them.
- **Measure:**
  - Snapshot + encode + decode + apply on 50k Lines.
  - Automation menu open → first frame.
  - Helper VmHWM.
  - A 20k-Line insert and delete script.
  - `perf.api` calls.
  - Summed PSS of all helpers at start.
- **Files:** `src/application/{macro_transaction,template_preview}.cpp`, `src/backends/{lua_protocol,lua_script_host,program_plugin_link,ai_sidecar_host,helper_host}.cpp`, `src/helpers/lua/lua_helper.cpp`, `src/helpers/plugin/{plugin_helper,plugin_state}.cpp`, `src/app/{automation_shell,plugin_runtime,agent_controller}.cpp`, `src/backends/ai_agent.cpp`, `src/api/{api,schema,document_operations,events}.cpp`, `src/json/json.cpp`, `src/regex/regex.cpp`, `src/plugins/installer.cpp`, `src/ui/template_editor_controller.cpp`, `ScriptDialogControls.qml`.
- **Collisions:** #1642 (drop-down), #1649 (Automation panel QML), #1665 and #1668 (registry), #1640 (DependencyControl screenshots), #1459 (a heavy API user and a good benchmark). PERF-7 also touches `helper_host.cpp`, so land PERF-7's framing change first.

### PERF-13: Node effects

- **Scope:**
  - `GraphView` and list models.
  - Split signals; no preview on layout-only edits.
  - Wires as Shapes; tiled grid.
  - `PreviewSession`: one run per preview, a shared `TextMeasure`, and `ExtentsCache` kept across runs.
  - Node cache cap.
  - Outline cache, negative font cache, and a lock limited to the FreeType work.
  - Lua node state reuse (D6.8).
  - Contours between shape nodes.
  - Font family hashing.
  - Motion window caching.
  - Text on path caching.
- **Findings:** FX-1, FX-3, FX-4, FX-8, FX-9, FX-10, FX-11, FX-12, FX-13, FX-14, FX-15, FX-16, AUTO-9.
- **Order:** after PERF-0. Ideally before #1623 and #1626 add more nodes.
- **Measure:**
  - Hover and drag on 40 nodes and 60 wires: `nodes()` calls per move.
  - Scrubbing 100 steps.
  - Edit → overlay on a 5 MB karaoke file.
  - `measure` calls per preview.
  - Apply with and without one Lua node.
  - Node cache bytes after 5 Applies.
- **Files:** `src/ui/node_effects_controller*.cpp`, `NodeGraphCanvas.qml`, `NodeMinimap.qml`, `ScrubField.qml`, `MotionDataWindow.qml`, `src/application/{node_effects,node_effects_build,shape_geometry,text_on_path,visual_text_on_path,font_families,extents_cache}.cpp`, `src/ui/automation_services_qt.cpp`, `src/backends/{freetype_glyph_outlines,libass_font_service,lua_node_helper}.cpp`, `src/helpers/lua/lua_nodes.cpp`, `src/app/{application_motion,font_catalogs_controller}.cpp`.
- **Collisions:** #1623, #1621, #1641 and #1626 (the same controller and evaluator files), #1660 (font service).

### PERF-14: Platform policy, threads, writes and housekeeping

- **Scope:**
  - Linux arena cap and trim (D3).
  - Measure the #1265 workaround (D4).
  - `TaskPool`.
  - The durable writer: skip unchanged autosaves, encode on a worker, one writer thread, erase permits, a hash instead of `knownBytes` (D20).
  - Lazy crash-log scrub.
  - Star prompt to the state file (D10).
  - Layout save on change.
  - Log cap (D19).
  - Small app costs: analytics, event filters, ACL grants on a worker, `logLibass`.
  - The LTO trial (D17).
  - `ShellHost` and AOT stats, as a measured trial only.
- **Findings:** XCUT-1, XCUT-3, XCUT-5, XCUT-6, XCUT-10, XCUT-11, XCUT-14, CORE-8, CORE-9 (`knownBytes`, `videoScript` via PERF-3), CORE-13 (the copy kept for the check), CORE-14a, CORE-14b, CORE-14c, APP-2, APP-7, APP-10, APP-15, APP-17, APP-18, APP-19, SHELL-6, SHELL-7, SHELL-12, SHELL-15.
- **Order:**
  - Arenas, the workaround measurement, the crash-log scrub, the star prompt and the layout save right after PERF-0.
  - The off-thread writer after PERF-1's copy-on-write.
  - `TaskPool` before PERF-9's onsets and before #1623.
  - LTO after #1530 lands.
- **Measure:**
  - The contract memory cycle (5 + 30): PSS per cycle in each allocator mode.
  - Scroll frame interval with and without the workaround.
  - Longest GUI stall during 2 minutes of typing with autosave.
  - `inotifywait` writes per 10 idle minutes.
  - `perf stat` wakeups when idle.
  - Notice time with three 10k-Line files open.
- **Files:** `src/app/{main,composition,qt_workarounds,star_prompt,crash_report,crash_reports,analytics,resolution_preview}.cpp`, `src/application/{document_files,recovery_store,write_coordinator,word_diff,settings}.cpp`, `src/backends/{posix_file_port,win_file_port,sandbox_windows,libass_renderer}.cpp` (the log hook only), `src/ui/{settings_files,settings_store,log_controller,quick_pick_model,key_router,menu_key,wheel_scroll}.cpp`, `src/ui/workspace_layout.cpp` (save only), `CMakePresets.json` (package presets), `packaging/linux/*`.
- **Collisions:** #1668 (settings sync), #1562 (external-change check), #1526 and #1655 (presets), #1664 (the open path for CORE-13).

---

## 4. Rust now

### Where the toolchain stands

- **In the tree:** the only Rust is `tools/crash/dwarf_reduce`, which `release.yml` builds. There is no `rust-toolchain.toml`, no Corrosion, no cxx, no `cargo-deny` and no fuzzing.
- **cxx:** 1.0.205. The bridge itself costs close to nothing. The real cost is conversion: `QString` to UTF-8, no `Option` or maps, and no cross-language inlining without Clang + LLD LTO on both sides (research §6.1).
- **cxx-qt:** 0.10.0. Its CI stops at Qt **6.10.1**. The fix for #1508 (qmlcachegen ordering, "wrong method indices → crash") is closed on `main` but not released.
  - Q786 bases our fork on "the first upstream release with the qmltyperegistrar ordering fix". That release doesn't exist yet.
  - So **Track B (anything Qt-bound) cannot start in beta.7.** The Grid model, controllers, QML items and `Application` stay C++.
- **Corrosion:** v0.6.1 (2026-01-17), the latest. It needs CMake ≥ 3.22, and `corrosion_add_cxxbridge` exists.
- **autocxx:** archived. Q777 ruled it out anyway.

### Build plumbing needed (from #1311 Q776–Q782 and Q792)

1. A pinned `rust-toolchain.toml` (rustup), with targets for x86_64 Linux GNU, x86_64 Windows MSVC, and aarch64 Linux and Windows for #1655 at rc.1.
2. Provisioning installs rustup on the AlmaLinux 9 floor, the Ubuntu and Fedora runners, Winix and the akari and krapau hosts.
3. Corrosion pinned by tag. ADR 0008 needs offline builds, so vendor its source or carry it as a vcpkg port. No network `FetchContent`.
4. One workspace with `cargo vendor` and `.cargo/config.toml` source replacement, built `--locked --offline`.
5. One Rust staticlib per binary (Q779). The framing links into the app **and** the media, Lua and plugin helpers. So there are four thin staticlib crates, each re-exporting one shared logic crate.
6. `#![forbid(unsafe_code)]` in logic crates. `unsafe` only in bridge crates, each block with `// SAFETY:` (Q780). AGENTS.md gets the line that allows it.
7. Panics caught at every bridge entry with `catch_unwind` and turned into errors (Q781).
8. `cargo-deny` for licences (GPL-3 compatible only), advisories and duplicate versions (Q792).
9. `cargo fuzz` per parser, with a short run in the merge bar (Q782). cargo-fuzz needs a **nightly** toolchain, so pin a second, fuzz-only toolchain.
10. CTest calls `cargo nextest` (Q776).
11. The Windows CRT: Rust on MSVC links the dynamic CRT by default, which matches our `/MD` triplets. Check that no new runtime DLL appears (Q778 gate).
12. vcpkg ABI: keep Rust out of the triplets, so #1526 and #1530 are unaffected.
13. The Q778 gates for the trial: CI minutes, package size, existing tests byte for byte, no new runtime DLL. If a gate fails, the trial stops and the owner decides.

Effort: L for the plumbing alone. It is one thread's work, and it fits Q797's "harnesses and CI" thread.

### The short list for beta.7

All three are Qt-free, small, and have a byte or value oracle. None is a speed win. The gains are memory safety on untrusted input, fuzzing, and proving the plumbing. Every speed cost in this audit is a design cost that a port would carry over, so the C++ design fixes come first (§1).

| Part | cxx seam | Byte oracle | Size | Risk |
|---|---|---|---|---|
| **Helper framing `HKRI`** (Q778 trial; XCUT-4, AUTO-12) | An opaque `Decoder` with `feed(&[u8])` and `next() -> Result<FrameView>`. `FrameView` hands the payload out as a `rust::Vec<u8>` moved to C++, with no copy. `encode(header, &[u8]) -> Vec<u8>`. The `LineFramer` goes in the same crate. | Golden frames recorded from today's C++ `encode`. A differential fuzz target feeds random byte chunkings to the C++ and Rust decoders and compares the frames, failures and offsets. `helper_host_tests`, `lua_helper_tests` and `lua_node_helper_tests` must pass unchanged. | About 280 C++ lines (178 + 104 header). About 400 Rust lines with tests. | Every helper message crosses it, so one defect breaks media, Lua and plugins. It links into four binaries. **Order:** fix the C++ copies and BUG-1 (§5) first in PERF-7, so the oracle pins the better behaviour. Media protocol stays v1. |
| **Keyframe file parser** (VIDEO-15) | `parse_keyframes(&[u8]) -> Result<Vec<i32>>`. The caller hands bytes from a worker read, not from `QFile::readAll` on the GUI thread. | The vector of ints over every keyframe fixture and format (x264 stats, XviD, Aegisub keyframes). Plus a fuzz target. | `keyframe_files.cpp` is 77 lines. | Low. Format detection order must stay the same. |
| **AE motion data parser** (FX-10) | `parse_motion_data(&str) -> Option<MotionTrack>`, with `MotionTrack` as a shared cxx struct of `f64` vectors. `write_motion_data` ports too, so the round trip is the oracle. | `writeMotionData(parseMotionData(x)) == x` on the fixtures. `motion_data_tests` and `motion_parity_tests` pass unchanged. Plus a fuzz target. | `motion_data.cpp:170-228` plus the writer, about 120 lines of 809. | Low. Float formatting must match C++'s two-decimal rules byte for byte. |

Not in beta.7, and why:
- **JSON** (Q793 step 1): XCUT-7 shows the copies are in the interface. Fix `Json`'s interface in C++ in PERF-12 first, then port with a byte oracle on `dump()`.
- **minisign** (Q793 step 1): a security case with no speed case, and 169 lines. It could join the trial if the owner wants a second crate to prove the plumbing (D9 option C+).
- **ASS/SRT loader** (CORE-13's "yes"): the best codec candidate. But #1664 and #859 are rewriting the open path and the codec in beta.8, and Q796 freezes a layer while its port is open. Do it after #859 part 1.
- **Vocal onsets** (AUDIO-12): a CPU pilot. Outputs must stay exact, which rules out `realfft` (it changes the floats). The gain would come from threading, which C++ can do. Later.
- **Spectrum, PeakPyramid, drawing kernel, srv3, recovery store, crash scrubber:** later, each with its Track A step.
- **Anything Qt-bound:** blocked until cxx-qt releases the #1508 fix and qualifies on 6.12 (Q786).

---

## 5. Bugs found

These are correctness bugs, not costs. Each needs its own bug card. None was run, so each card's first step is a failing test.

| Bug | Where | What breaks | Proven or inferred | Proposed card |
|---|---|---|---|---|
| **BUG-1: a frame over 64 MiB breaks the media helper protocol for good** | `media_helper.cpp:277-300` sends BGRA with no size check. `helper_protocol.cpp:65-67` sets `m_failed` and never recovers. `kMaxPayload = 64u << 20`. | Any video frame over about 16.7 Mpixel (8K, 7680 × 4320 = 132.7 MB BGRA, or a large still) fails, and so does **every later request** on that helper. | Proven from the code. | "Media helper: frames over 64 MiB break every later request." Fix: the helper refuses or splits oversized frames with a clear `Outcome`, and the host fails that request only. Protocol stays v1. Test with a fake helper that sends 65 MiB. |
| **BUG-2: macro checks are refused silently above 64 MiB** | `lua_script_host.cpp:233-234` returns false. `automation_shell.cpp:1102` stores `pending = false` and never retries. Runs are refused at `:203` with `m_refusedSize`. | On big documents, which #1664 will make openable, `validate` and `isactive` never run. The menu state of those macros is undefined, and nothing says why. | Proven refusal. Inferred menu effect. | "Automation: macro checks fail silently on documents over 64 MiB." Fix: surface the refusal like runs do. PERF-12's `MacroWire` shrinks the payload anyway. |
| **BUG-3: the helper decode buffer can grow without bound** | `helper_protocol.cpp:44-53` compacts only when every byte was consumed. | During a long burst whose reads end mid-frame (frame batches, audio reads, big Lua results), the buffer keeps every byte of the burst. | Proven rule. Inferred sizes. | "Helper framing: compact the decode buffer." This is part of PERF-7, but file it as a bug so it can ship alone. |
| **BUG-4: writer threads and permits leak until quit** | `posix_file_port.cpp:71-83` and `win_file_port.cpp:77` (thread per write, joined only at quit); `write_coordinator.cpp:53`, `:103-115` (permits never erased). | Each save leaves a joinable thread (its stack is kept on glibc) and one permit. `hasActivePermit` scans every permit ever granted. | Proven. | "File writes: reap finished writer threads and completed permits." |
| **BUG-5: find and replace in folders reports the wrong total** | `find_replace.cpp:1460`, `// MUST KILL: the total re-adds each slice's running total per written file`. | "Replaced N times" overcounts in folder scope. | Proven by the flag. Whether it copies legacy is unknown (D22). | "Find in folders: the replacement total double-counts." |
| **BUG-6: the startup analytic leaves out the layout restore** | `composition.cpp:385-404` stops `startupMs` at the first `frameSwapped`. `settleArrangement()` runs after it (`Main.qml:9651-9676`). | The field startup metric under-reports for every user with a saved layout. | Proven. | "Analytics: `startupMs` should stop at `arrangementSettled`." Small, and it changes a reported metric, so note it in the release notes. |
| **BUG-7: the font fallback cache is never cleared when fonts change** | `freetype_glyph_outlines.cpp:138-221` (`choices`, `faces`); `libass_font_service.cpp:325-391`. | After fonts are installed, removed or attached, Text to drawing can keep using a stale choice, or keep re-resolving a miss. Faces stay open for the life of the port. | Proven: no invalidation. Inferred: wrong output after a font change. | "Text to drawing: drop cached font choices when fonts change." |

Suspected, not proven: AUDIO-10 can cause audio dropouts when a large display read holds the lock during playback. It needs a run before it gets a card.

---

## 6. Decisions for the owner

30 decisions: D1–D5, D6.1–D6.8 (one per observable AUTO change), and D7–D23.

**D1. beta.7 scope: everything, or a cut line?**
- Options:
  - A: all 15 cards.
  - B: a cut line. Must-have: PERF-0, the S items in R02–R15, PERF-1 (storage, index, history), PERF-3 steps 1–2, PERF-4 phase 1, PERF-6, PERF-7 local, PERF-12 local, PERF-14 quick items. Should-have, each with its own gate: copy-on-write Lines, `SubtitleFeed`, `GridRows`, lazy panels, the icon cache, audio layers, the node `GraphView`. Later: the grid scene graph, `ShellHost`, LTO, the shared-memory ring.
  - C: only the S items.
- Recommendation: **B.**
- Why: the must-haves are most of the user-visible gain at S or M effort, and they unblock beta.8's #1664 and #1667. The L items each change a deep module and need a parity test, so they should ship only when measured. Q797 also caps parallel threads.

**D2. Harness and CI gating**
- Options:
  - A: wall time on GitHub runners as a gate.
  - B: Callgrind instruction counts and heaptrack peaks as **per-PR gates** for the Qt-free benchmarks; wall time only as a nightly observation; contract endpoints on the bound hosts.
  - C: observation only, no gates.
- Recommendation: **B**, with gates at +3% instructions or +10% heap peak per benchmark, and a nightly fail only on a p95 more than 25% worse on the same runner image.
- Why: Cachegrind counts "are highly reproducible", and wall time on shared runners is not (research §2). Wall time is what users feel, so the bound hosts keep it.

**D3. mimalloc, or a glibc cap and trim? Ship one?**
- Options:
  - A: nothing.
  - B: on Linux, `mallopt(M_ARENA_MAX, small n)` at start plus `malloc_trim(0)` after a document, video or audio closes.
  - C: mimalloc v3, static on Linux and dynamic redirect on Windows.
  - D: an environment variable in `AppRun` only.
- Recommendation: **B in beta.7. Measure C** with `LD_PRELOAD` in the harness memory cycle. Decide C in beta.8, and check the Windows arm64 redirect before rc.1 (#1655).
- Why: B is about 10 lines and proven in tests (#1055). C changes the Windows link and packaging. D misses the .deb, .rpm and AUR packages.

**D4. The #1265 scene-graph workaround**
- Options:
  - A: keep it as is.
  - B: keep it, but measure its cost (an A/B with Qt's default thresholds, no code change) and state the cost in #1671.
  - C: qualify a Qt 6.12.x patch release that carries qtdeclarative `c3c6897213`, then delete the workaround.
  - D: narrow the workaround to the text that crashes (the What's new card) and restore the defaults elsewhere.
- Recommendation: **B now, then C.** The research cites the 6.12.1 docs, but whether 6.12.1 carries the fix is unverified, so check it.
- Why: every scroll frame pays it. Removing it without the fix brings back the #1260 start crash. D depends on Qt internals.

**D5. Lazy panels, and what they do to layout restore**
- Options:
  - A: eager, as today.
  - B: a body is created on first open and kept after close.
  - C: created on open and destroyed some time after close.
  - D: B plus asynchronous incubation of bodies.
- Layout restore: KDDW asks the minimum size of every dock in the saved layout. With B, docks that the restored layout shows build during incubation, before the show (SHELL-5). Closed docks report a static `minimumBodyHint` and are not built.
- Recommendation: **B**, with `minimumBodyHint` and `Docking.ensureBody` for tests, and the layout restored before the show.
- Why: B gets most of the start-up gain. C risks losing panel state and re-paying creation. D adds ordering bugs with KDDW.

**D6. Automation changes that scripts or plugins can see** (from AUTO.md, APP-4 and FX-15). Each one is a decision.
- **D6.1 Drop the LuaJIT trace flush on menu checks** (AUTO-2).
  - Options: keep the flush; drop it; flush only when a check ran slow before.
  - Recommendation: **flush only after a TooSlow check.**
  - Why: existing root traces run without hooks, so the time budget could miss a slow `validate`. Check `git log -S LUAJIT_MODE_FLUSH` first.
- **D6.2 Load MoonScript lazily** (AUTO-8).
  - Options: eager; lazy through `package.preload`.
  - Recommendation: **lazy.**
  - Why: a top-level read of `package.loaded.moonscript` in a `.lua` script would see `nil` until something requires it. That is rare. Run the third-party fixture scripts first.
- **D6.3 Pass the MoonScript compiler hash in the `Load` request** (AUTO-8).
  - Options: change the Lua helper wire; keep hashing in the helper.
  - Recommendation: **keep it in the helper.**
  - Why: the brief keeps the Lua protocol at v1 with unchanged bytes.
- **D6.4 Start plugins after the first frame, a few at a time** (AUTO-8).
  - Options: as today; deferred and staggered.
  - Recommendation: **deferred**, with events queued until each plugin's main file has run.
  - Why: today a plugin can see early events that it would then miss.
- **D6.5 Keep the text-extents cache across runs** (AUTO-9).
  - Options: per run (today); across runs, cleared on a font-change signal.
  - Recommendation: **across runs, with the signal.**
  - Why: without the signal, a newly installed font is ignored until the helper reloads.
- **D6.6 Presize Lua Line tables** (AUTO-15).
  - Options: presize; keep `lua_newtable`.
  - Recommendation: **keep `lua_newtable`** unless a test over every bundled and third-party fixture shows no dependence on `pairs()` order.
  - Why: presizing can change the order `pairs()` visits fields.
- **D6.7 Stable problem ids across commits** (APP-4).
  - Options: regenerate ids on every set (today); keep each id while its Line and kind stay the same.
  - Recommendation: **stable ids.** Document it as a clarification of API v1.
  - Why: per-Line caching makes it free, and it is what plugins expect. A plugin that relied on ids changing would break, which is unlikely.
- **D6.8 Reuse one Lua state per run in Lua nodes** (FX-15).
  - Options: a fresh state per Line (today); one state per run, with a fresh environment per Line.
  - Recommendation: **one state, fresh environment.**
  - Why: a fresh environment keeps globals from leaking between Lines. A script that stores state in a library table (`string.x = …`) would still leak, so document the rule.

**D7. Undo memory**
- Options:
  - A: 500 steps, as today.
  - B: a byte budget instead of a step count.
  - C: share Lines first (PERF-1), then cap by **unique** bytes, default 512 MiB, but always keep at least 20 steps. The History panel shows when old steps were dropped.
  - D: a fraction of RAM.
- Recommendation: **C.**
- Why: after sharing, a step costs only its changed Lines, so 500 steps is cheap for typing. A byte cap protects against the large cases: a select-all edit on a 100 MB file, and macros with many undo points.

**D8. Live-edit behaviour**
- Options:
  - A: as today, a full encode and parse per keystroke.
  - B: a 16 ms debounce (APP-1's first step), which keeps the full cost per update.
  - C: no visible change, but incremental: the draft overlay now, the `SubtitleFeed` splice behind a parity test.
  - D: turn live editing off by default above a size.
- Recommendation: **C**, live editing stays on by default. Add B only if the harness shows E over 50 ms on G before `SubtitleFeed` lands.
- Why: C removes the cost without changing behaviour. D hides it from the users who need it most.

**D9. Which Rust parts move in beta.7?**
- Options:
  - A: none.
  - B: the plumbing plus the framing trial (Q778).
  - C: B plus the keyframe and motion-data parsers.
  - C+: C plus minisign.
  - D: C plus the ASS/SRT loader.
- Recommendation: **C.**
- Why: Track B is blocked on cxx-qt (§4). The loader collides with #1664 and #859. C proves the plumbing on three small, fuzzable, byte-checked parts without taking threads from the design fixes. Q790 stays reversed by Q828: stable doesn't wait for any of it.

**D10. The star prompt rewrites `settings.toml` every minute**
- Options:
  - A: move `starPrompt.*` to the state file (`rememberedByTheApp`), with a one-time migration; keep the counter in memory; persist on quit and every 10 minutes.
  - B: keep the keys in `settings.toml` but write every 10 minutes.
  - C: stop counting editing seconds.
- Also: `SettingsStore` ignores its own writes.
- Recommendation: **A.**
- Why: it stops churning a user-visible file that people keep in dotfile repos and sync tools, and it stays out of the way of #1668's settings sync, which is on hold.

**D11. How beta.7 interleaves with the beta.8 cards on the same files**
- Options:
  - A: beta.7 lands first, and beta.8 rebases.
  - B: beta.8 cards absorb the related perf items.
  - C: freeze the shared files.
- Recommendation: per card.
  - **#1664 (big-file open):** absorbs CORE-13, XCUT-8 and APP-11, which it already plans. PERF-1's shared storage lands before #1664 step 2.
  - **#1667 (minimap):** builds on `GridRows` and `RowKind`. PERF-4 phase 2 lands first. Until then, #1667 keeps its cached image and doesn't copy the per-paint path (GRID-2). GRID-11's ticks move into the minimap.
  - **#859 (.hss):** PERF-1 (storage, index, batch mutations) lands before part 1 (reader and writer), and `GridRows` before part 4 (the `.hss` Grid). The Rust loader waits until after part 1.
  - **`Main.qml` panel cards (#1663, #1657, #1666, #1595, #1656, #1661):** PERF-10 lands first. Then each card edits one `PanelDock { body: … }` instead of the docking area. #1657 does SHELL-13's plugin manager inside its own move.
  - **#1660 (MKV fonts):** PERF-3 keeps `setVideoFonts` as it is. APP-9 and FX-16 rebase on #1660 if it lands first.
  - **Node cards (#1623, #1626, #1621, #1641):** PERF-13's `GraphView` and PERF-14's `TaskPool` first, so the new nodes use them.
  - **Others:** #1642 owns AUTO-18. #1562 lands after APP-14 and the hash-based check (D20). #1665 and #1668 come after the registry cache. #1526/#1530 come before the LTO preset change.
- Why: each of these is cheaper to build on the deeper module than to rebuild after it.

**D12. Video decode thread count**
- Options:
  - A: 1 everywhere (today).
  - B: one count for all uses, for example the ideal count capped at 8.
  - C: per use: 1 for seek and scrub, N for playback and batch.
- Recommendation: **C, after measuring.**
- Why: FFmpeg frame threads add one frame of delay per thread (research §5), which hurts seeks. Playback and batch gain throughput.

**D13. Shared-memory frame transport inside media protocol v1**
- Options:
  - A: not in beta.7.
  - B: an optional capability that both sides advertise, with bytes over the pipe as the fallback.
- Recommendation: **A for beta.7.** Revisit after the PERF-7 local fixes are measured.
- Why: the local fixes remove most of the copies with no protocol work. Shared memory adds platform code on three OSes.

**D14. Audio selection re-grab on text edits** (AUDIO-4)
- Options:
  - A: as today, every edit re-grabs the selection from the Line.
  - B: re-grab only when the active Line, the target or its times change.
- Recommendation: **B**, if legacy re-grabs only on a Line change. Check that first.
- Why: it removes an O(n log n) pass and a full audio redraw per keystroke.

**D15. Share decoded audio across tabs and windows** (AUDIO-17, AUDIO-5)
- Options:
  - A: each window owns its audio (ADR 0025, today).
  - B: an app-wide `AudioLibrary` shares the read-only data. Views and players stay per window.
- Recommendation: **B**, with an ADR 0025 note.
- Why: tab switches stop rescanning, and a second window stops doubling RSS. Window independence stays where users see it.

**D16. Small pixel changes from moving to the scene graph** (VIDEO-3, GRID-2, SHELL-2, FX-13)
- Options:
  - A: pixel-identical or nothing.
  - B: allow antialiasing and text-rendering differences within a screenshot tolerance, but keep layout, colours and sizes.
- Recommendation: **B**, with the approved mockups (ADR 0033) re-checked once per surface.
- Why: QPainter and the scene graph rasterise differently, so A would block every T5 fix.

**D17. LTO for packages** (XCUT-5)
- Options:
  - A: none.
  - B: MSVC `/GL /LTCG` only.
  - C: B, plus Clang ThinLTO, or BFD or mold, for Linux packages.
- Recommendation: **trial B in beta.7, and decide C after measuring.**
- Why: on Linux, GCC with LLD can't do LTO. A compiler change has to be qualified on the AlmaLinux 9 floor and checked against `symbolize.py` and `dwarf_reduce`.

**D18. Skip the user-folder seeding check when the bundle didn't change** (APP-16)
- Options:
  - A: stat every seeded file on each start (today).
  - B: short-circuit on the manifest digest.
- Recommendation: **A** (keep), unless start-up traces show it matters.
- Why: B stops restoring a seeded file the user deleted, which is a behaviour change for a few milliseconds.

**D19. Cap the Log panel** (APP-19, XCUT-11)
- Options:
  - A: unbounded (today).
  - B: the last 10,000 rows, the same bound as the crash tail.
- Recommendation: **B.**
- Why: "Copy all" loses only very old rows, and long automation sessions stop growing RSS.

**D20. External-change check by hash instead of the kept bytes** (CORE-8, CORE-9)
- Options:
  - A: keep `knownBytes` (B bytes per open Document).
  - B: size, mtime and a 64-bit streamed hash.
- Recommendation: **B.**
- Why: it frees a whole file copy per tab. A collision is negligible. #1562's reload check keeps working because it compares on the same path.

**D21. Approximate "fit column"** (GRID-13)
- Options:
  - A: measure every row.
  - B: measure the visible rows plus the 200 longest by character count.
- Recommendation: **B.**
- Why: on proportional fonts the width can differ slightly from a full measure, and only on a rare action.

**D22. The find-in-folders total** (BUG-5)
- Options:
  - A: fix the count.
  - B: keep it, if legacy counts the same way.
- Recommendation: **A.**
- Why: a wrong count is a bug users read. Legacy parity matters for files, not for this message.

**D23. Float parity for the spectrum and onsets** (AUDIO-1 tiles, AUDIO-12, future Rust)
- Options:
  - A: keep bit-exact output (our own FFT code, `fp_contract` off).
  - B: allow `realfft`/`rustfft` and small float differences.
- Recommendation: **A.**
- Why: legacy pixel parity for the spectrum is an ADR (0005). Exact onset lists make the byte oracle possible. Speed comes from tiling and threads, not from the FFT library.
