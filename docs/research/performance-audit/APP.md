# APP: application layer and controllers (`src/app`)

Card: #1671. Source: origin/main at c0a3032e0, read-only. I built nothing and ran nothing. Each **Evidence** line marks what the code **proves** and what I **infer**. I don't give timings. Where a cost depends on input, I give the formula.

Symbols used in the formulas:

- `L`: lines in a document.
- `D`: open documents (tabs).
- `B`: the size of a document's file in bytes.
- `P`: problems held for a document (up to `kMostPerDocument` = 20,000).
- `N`: QC notes in a document.

## Startup ordering

From `main()` to the first usable window. Paths are under `src/app/` unless stated.

1. `main.cpp:28` On Linux, `reexecFromRealPath` may `execv` once when the program was started through a symlink. Then `run()`.
2. `composition.cpp:462` `run()` sets the log filter and the message handler, and parses arguments. `--version`, `--mcp`, `--export-docs` and `--test-plugin` leave here. On Windows it also creates the running mutex.
3. `composition.cpp:229` `runWindow()`:
   1. Calls `avoidQtRendererCrashes()`, then constructs `QGuiApplication`.
   2. `UpdateEnvironment::current()`, `UserFolder::locate`, `OldFolders::of`. These are path work only.
   3. `launchFiles` and `takeHandedOn`. These read one small file from the cache folder.
   4. Linux: `UpdateInstaller::installAppImageAtStart`.
   5. `SingleInstance::claim` (`single_instance.cpp:399`). The primary takes an `flock` and listens. A second launch blocks in `handOver` for up to 5 s (`timeoutMs = 5000`), polling every 50 ms. If it ends up `Alone`, a 1 s `reclaim` timer polls for the rest of the session (`composition.cpp:262-269`).
   6. `userFolder.moveIn` (only on the first start after an upgrade), `automationResetDue`, then `userFolder.seed(bundledFolder())` (`user_folder.cpp:215`). Seeding reads the bundle manifest and hashes it with SHA-256. It then runs one `QFileInfo::exists` per seeded entry on every start, and hashes files only when the bundle changed.
   7. `QDir().mkpath(cache)` and the analytics and crash-report paths.
4. `Application::Application` (`application.cpp:627-1556`). Everything below runs on the GUI thread before any window exists:
   1. File reader, port, `WriteCoordinator`, `DocumentFiles`, `LogController`.
   2. `makeVideo`. Constructs the FFMS helper adapter; it starts no process here.
   3. `AutomationShell`. Autoload is not run here (`options.autoload` is false); it is deferred to step 9.
   4. `rememberStartSession()` (`application_tabs.cpp:836`). Converts `LastSession.txt` once, then reads and parses `last-session.json`.
   5. `SettingsStore` (`src/ui/settings_store.cpp:27`). Reads and parses `settings.toml`, and adds a `QFileSystemWatcher` on the **user folder** and on `settings.toml`.
   6. `SettingsImportStore::recover()`.
   7. Theme and icon settings, `ui::theme::loadProblems()`, the tag, colour and shift-times controllers, and export recipes.
   8. `WorkspaceLayoutController`, which reads `layout.json` and `layouts.json`.
   9. `makeViews(m_mainViews, 0)`: shell, editor, visual tools and the rest for window 0.
   10. Hotkeys, AI scripts, AI karaoke, AI plugins, `GitReader`, `PluginPrograms`, `DiscordPresence`, `ApiHost`.
   11. `AiFeatures`, `AiMcp` (held until the main window), `AiMcpServers`, `AiSettings`, `ReviewController`, `AgentController`, `SkillsSettings`, `InlineAiController`.
   12. `PluginSecrets`. `PluginManager` (`plugin_manager.cpp:440`) reads `plugins.json` and every installed plugin's `hikari-plugin.json`. `PluginMarketplace`. `PluginRuntime` and its `sync()` are held until the main window. Two queued calls follow: `readPluginDictionaries` and `showPluginContent`.
   13. `Analytics` (`analytics.cpp:381`). Reads `analytics-queue.json`. Arms a first flush at 60 s and then a flush every 5 min.
   14. `CrashReports` (`crash_reports.cpp:102`). Runs `collect()`, which reads the crash record, the hang record, the log tail and `windows.json`.
   15. `UpdateChecker`, `WhatsNew` and `StarPrompt`. The star prompt starts a 60 s timer and installs an application-wide event filter.
   16. Style manager, align-to-video, video analysis, lyrics import, text import, QC notes, problems, font collector and Matroska controllers. These only construct objects.
   17. `FontCatalogsController` (`font_catalogs_controller.cpp:138-140`). Runs `loadExternalFonts()`, which **reads every font file in `fonts.externalDirectory` into memory**, then `watchFolders()`.
   18. `RecoveryStore::prune` (`application.cpp:1451`). **Reads every generation of every autosave bundle in full.**
   19. Recovery session lock, grammar, spelling slot, recent lists, `ProjectWindows`, audio controllers.
   20. `startLocalisation()` (`application_language.cpp:11`). `translationsOf` **loads all 9 language catalogues** to reserve layout preset names, then `switchLanguage()` loads the chosen one.
   21. `setupTabMenu`, `wireMedia`, `reportUserFolder`, `reportSettingsFiles`, `convertListFiles` (reads `shapes.toml` and `tags.toml`), `wirePresence`, then `refreshViews()`.
5. Back in `runWindow`, still before QML:
   1. `crash::install` and `HangWatchdog`: a 1 s heartbeat timer plus a watcher thread.
   2. `ForwardedLaunches`.
   3. **If the start file is subtitles, `openStartFile` reads and parses it now** (`composition.cpp:345-350` → `Application::openFile` → `DocumentFiles::stageOpen`).
6. `QQmlApplicationEngine` and the image providers (`composition.cpp:355-363`).
7. `MainIncubation::start()` (`main_incubation.cpp:112`) loads `Main.qml` asynchronously. The incubator works in 8 ms slices on a 0 ms timer, so the event loop stays live while the window is built. The window shows when incubation finishes (`finish()`).
8. When the window completes (`composition.cpp:375`), a 0 ms timer runs `updates().startUp()` (reads installer marker files), `checkOnStartup()` (network, async), `whatsNew().start()` (reads its cache file) and `pluginMarketplace()->start()` (network if due). `shellWindowLoaded` then queues `PluginRuntime::sync` (starts plugin helpers) and `AiMcp::start`.
9. On the first frame, `whenFirstShown` runs `keepStartupLook` (Windows writes `startup-look.txt`) and `automation().autoload()`, which loads every autoload Lua script. Analytics `appStarted` is queued from the first `frameSwapped`.
10. QML `StartupOffer.begin` calls `app.startupOffer()` and `app.recoveryBundles()`. **Each of these reads every autosave generation again** (APP-7).

## Findings

Ranked by what the user sees, worst first.

### APP-1: Typing with video open re-encodes the whole script on every keystroke

- **Where:**
  - `src/app/application.cpp:1480-1483` (`m_editRefresh`, 0 ms single shot).
  - `application.cpp:2153-2165` (`LineEditorController::changed` → `m_editRefresh->start()`).
  - `application.cpp:3103-3117` (`refreshVideo` → `showVideoSubtitles`).
  - `application.cpp:2952-2997`.
  - `application_translation.cpp:40-44` (`rendererScript` = `core::encodeAss`).
  - `src/ui/line_editor_controller.cpp:2753-2763` (`draftDocument`).
- **What happens:**
  - The editor's `changed` signal fires on each keystroke. It starts a 0 ms timer, so `refreshVideo()` runs once per event-loop turn.
  - `showVideoSubtitles()` then:
    - copies the whole Document: `draft = editor().draftDocument();`, which does `core::Document document = s->document();`;
    - re-encodes the whole script: `auto script = visualTools().subtitles(... [this](const core::Document &d) { return rendererScript(d); })`;
    - compares it byte for byte: `if (script != activeMedia().videoScript)`;
    - hands the new bytes to the video session: `setSubtitles(std::move(script))`. Libass then parses the whole script again (inferred; that happens in the render code).
  - This needs live editing on (the default, `video.disableLiveEditing` false), video open, and an active draft.
  - How often: once per keystroke in the edit box. It also runs per drag step of a visual tool through `setPreview`/`refresh`.
  - What the user sees: typing lag that grows with the script size. Karaoke and typesetting files are the worst case.
- **Evidence:**
  - Proven: the copy, the full encode and the full compare on the GUI thread, once per `changed`.
  - Proven: `core::Document` holds `SourceText m_source` with `std::vector<std::byte> bytes; // immutable original input` (`src/core/include/hikari/core/document.h:32-34`, `:306`). Each copy therefore also copies the original file bytes.
  - Per keystroke, the GUI thread does about: one Document copy (`B` source bytes plus every line), one ASS encode (`O(B)`), one compare (`O(B)`), and allocations of about `2B`.
  - Inferred: libass's reparse of `O(B)` on the render side.
- **Impact:** high. This is the hottest loop in the editor, and it scales with the whole file, not with the line being edited.
- **Measure:**
  - Open a 20,000-line karaoke `.ass` (generate it like `core.ass_load.50k_lines` in `tests/perf/core_perf.cpp`) with a video.
  - Type 50 characters into one line.
  - Metrics: the time per `refreshVideo` call (QElapsedTimer or a perf case driving `LineEditorController`), and heaptrack allocations per keystroke.
  - No case in `tests/perf` covers this. Add `app.live_edit.keystroke.20k_lines`.
- **Fix sketch:**
  - Local first step: debounce `m_editRefresh` to one frame (16 ms) while typing. That caps the encode rate but keeps the cost per encode.
  - The deeper fix is a **render script module** that owns the renderer bytes for a document. Its interface would be `setDocument(revision)`, `setDraftLine(id, record)` and `bytes()`. It keeps the encoded header and the event lines, and swaps only the draft line's event text.
  - The seam goes between `Application::showVideoSubtitles` and `VideoSession::setSubtitles`. If the renderer adapter can take events one at a time (libass `ass_process_chunk` or a re-made track), that seam can carry line-level changes.
- **Risk:** the renderer must still see exactly what saving would write. A byte oracle against `encodeAss` of the full draft Document covers that. Collides with #1667 (the grid minimap reads the same document) only through shared refresh paths. No Lua or plugin API change.
- **Rust:** later. The ASS writer is Track A step 3 in #1311. A Rust writer with an incremental "replace one event" call would serve this module, but the change that pays off is the incremental design, not the language.

### APP-2: Every log entry scrubs against the text of every line in every open document

- **Where:**
  - `src/app/application.cpp:1079-1104` (`setKnown`, the texts closure).
  - `src/app/crash_report.cpp:78-87` (`Scrubber::scrub`).
  - `src/app/crash_reports.cpp:435-446` (`entryAdded`).
  - `src/ui/log_controller.cpp:135-142` (`emit added` for every entry).
- **What happens:**
  - `LogController::add` emits `added` for every entry, and `CrashReports::entryAdded` runs `m_scrubber.scrub()` on the text, the title and every detail line.
  - Each `scrub()` call:
    - runs `m_texts()`. That closure walks every line of every open document. It converts `text` and `translation` to `QString` and also adds a copy with `{...}` tags removed by regex (`QString(text).remove(tags)`);
    - drops short strings and `std::sort`s the rest by length;
    - runs `text.replace(t, …)` once per kept string.
  - How often: once per log entry, two or three times per entry. Entries come from notices, automation errors, karaoke run reports (`automation_shell.cpp:1762`) and about 80 other `m_log->log/notice` sites.
  - What the user sees: a freeze each time a notice or report is logged with large files open. A long karaoke report is the worst case.
- **Evidence:**
  - Proven: the mechanism, and that it runs synchronously on the GUI thread in the `added` slot.
  - Cost per scrub, with `T = 2·Σ L` strings over all documents (up to `4·Σ L` with tag-stripped copies):
    - `T` QString conversions and `T` regex removals;
    - `O(T log T)` to sort;
    - `O(T · len(text))` to replace.
  - Inferred: a karaoke report's `details` can be long, so the replace term dominates there.
- **Impact:** high for people with large or many files. Low with small files. The cost is paid even with crash reporting off, because the scrub runs before anything checks consent.
- **Measure:**
  - Open three 10,000-line files with translations, then call `m_log->notice(...)` 100 times.
  - Metrics: the time in `CrashReports::entryAdded` (perf or a QElapsedTimer probe), and the peak of temporary QStrings in heaptrack.
  - Not covered in `tests/perf`.
- **Fix sketch:**
  - Local: scrub lazily. Keep the raw tail lines in memory, bounded as today, and scrub only when a report is built or the tail is written (`writeTail` already debounces 500 ms).
  - Also: build the known-text set once per document revision. Use an Aho–Corasick matcher, or a hash set of line texts checked per token, in place of N `replace` calls.
- **Risk:** the scrubbed output must stay the same. `crash_report` tests pin the scrubber, so run them against both versions. No API change.
- **Rust:** later. A Qt-free scrubber with a byte oracle is a good small port, but the fix is "do it lazily, once", and that is a local change.

### APP-3: `refreshViews()` rebuilds every controller on every commit

- **Where:** `src/app/application.cpp:2793-2866`. `rg -c 'refreshViews\(\)' src/app` finds 110 matches: the definition plus about 109 call sites. They include every editor commit (`application.cpp:2119`, `v.editor->setCommittedListener([this] { refreshViews(); })`) and every controller's `refresh` hook.
- **What happens:** one call runs all of the following in order, for the active document, without checking which part changed:
  - `noteCrashWindows`, `protectReference`, `showTabArrangement`, `spellChecker(window)` per window, `scheduleAutosave`;
  - `m_styleManager->targetRefreshed()`, `m_fontCatalogs->projectChanged()`, project roots for shift times and export recipes;
  - `refreshComparison()`;
  - `m_review->refreshed()`, which clears and rebuilds every mark for every reviewed document (`review_controller.cpp:118-160`);
  - `m_agent->refreshed()`, `m_inlineAi->refreshed()`;
  - `shell().refresh(...)`;
  - `templateEditor().refresh()`, `nodeEffects().refresh()`;
  - `syncBuiltInProblems()` (APP-4);
  - `m_languageServers->sync()`;
  - `shell().setRowMarks(rowMarksOf(target))`, which walks all problems and marks;
  - `refreshFrameMarks()`;
  - `m_styleManager->documentEdited()` (APP-6), `kanjiTimer().documentEdited()`, `m_qcNotes->documentEdited()` (APP-9), `m_problemsList->documentEdited()` (APP-5);
  - `refreshVideo()` (APP-1), `refreshAudio()`, `statusBar().refresh()`;
  - `refreshInactiveViews` for every other window;
  - `emit tabsChanged()`, which drives `MatroskaController::refresh`;
  - `m_apiHost->observe()`.
  - How often: once per commit (Enter, leaving a line, any grid command, any macro, any tool apply).
  - What the user sees: a hitch on each Enter that grows with `L` once several panels are open.
- **Evidence:**
  - Proven: the fan-out and the call count.
  - Proven: several consumers are gated on `revision()` but redo whole-document work when the revision moves, which every commit does. APP-4 to APP-9 cost each one.
  - Inferred: the sum is several `O(L)` passes plus `O(P)` QVariant work per commit.
- **Impact:** high. This is the shallow module whose cost spreads to every caller.
- **Measure:**
  - 20,000-line file, Problems, Styles and QC panels open. Press Enter 50 times.
  - Metric: the time per `refreshViews` call, split per callee with a sampling profiler.
  - Not covered.
- **Fix sketch:** this is a deeper module, not a local change.
  - Put a **document change feed** behind one interface: `changed(DocumentId, ChangeSet{revision, lines touched, styles touched, scriptInfo touched, selectionOnly})`. `EditSession` already knows which lines a command touched (`Command{..., lines, ...}` in `line_editor_controller.cpp`).
  - Controllers subscribe and decide locally. The style manager acts only on `styles touched`, reading problems only on `lines touched`, QC notes only on `scriptInfo touched`.
  - `refreshViews()` shrinks to "views of the active window". The seam goes between `EditSession::run` (the source of truth) and the controllers. Everything now reached through `refreshViews` moves behind it. That gives leverage, because one place decides what changed, and locality, because each controller's update rule sits with that controller.
- **Risk:**
  - Ordering: the `// MUST KILL: must run after editor().setDocument above` at `:2850` shows ordering is load-bearing today.
  - The plugin API's `documentChanged` and `problemsChanged` events must keep their timing (API 1).
  - Collides with #1572 and #859, which add consumers.
- **Rust:** later. The change feed lives with `EditSession`. Under #1311 Track A step 6 that moves with the Document. Doing it in C++ first makes the later port smaller.

### APP-4: Reading-limit problems re-measure the whole document on every commit (on by default)

- **Where:**
  - `src/app/reading_problems.cpp:34-77` (`readingProblems`) and `:92-118` (`sync`).
  - `src/app/application.cpp:5879-5892` (`syncBuiltInProblems`, called from `refreshViews`).
  - `src/application/settings.cpp:438`: `{"problems.reading", ..., true}`.
- **What happens:**
  - When `session->revision()` changes, `sync` reruns `readingProblems` over **every** line.
  - Per line it does `ui::measureLine(qs(line->text), ...)` (a QString conversion), `measured.wraps.split('/')`, and a `QCoreApplication::translate(...).arg(...).toStdString()` for each problem found.
  - It then compares the new vector with `seen.problems` and keeps a full copy (`seen.problems = problems`) besides the copy it hands to `m_problems.set`.
  - Every problem stores `problem.against = line.text`, a copy of the line.
  - How often: once per commit.
  - What the user sees: part of the Enter hitch, and extra RSS.
- **Evidence:**
  - Proven: one `O(L)` measure per commit.
  - Proven: problems held twice (in `ReadingProblems::m_seen` and in `Problems`), each with a copy of the line text.
  - Memory ≈ `2 · P · (message + line text)`.
  - Proven: `effects_problems.cpp:78-113` in the same folder already caches per line (`seen.lines` by `LineId` and text), so the pattern exists.
- **Impact:** high on long files, because the default is on and CPS warnings are common, so `P` is large.
- **Measure:** a 20,000-line file with `problems.reading` on. Time `ReadingProblems::sync` per commit, and count the heaptrack bytes held by `m_seen` and `Problems`. Not covered.
- **Fix sketch:**
  - Local: cache per line as `EffectsProblems` does. Key on `LineId` and `text`, plus `start`, `end` and the limits. Re-measure only the lines whose key changed.
  - Drop the `seen.problems` copy; compare per line.
  - Store `against` as a hash or a revision, not a copy, if `Problems::current()` allows it.
  - Better: take touched lines from the APP-3 change feed.
- **Risk:** problem ids today are regenerated (`p` + counter) on every `set`. Plugins that hold ids across commits would see them stay stable instead, which is better but is a behaviour change. API 1 already says nothing about id stability (check `docs/`).
- **Rust:** no. It is UI measuring code (`ui::measureLine`) tied to Qt text.

### APP-5: The Problems panel rebuilds up to 20,000 `QVariantMap`s twice per commit and replaces the whole model

- **Where:**
  - `src/app/problems_controller.cpp:267-288` (`documentEdited`, `problemsChanged`), `:290-305` (`read`), `:307-401` (`rebuild`).
  - `src/application/problems.cpp:153-161` (`Problems::of` returns a copy).
  - `src/ui/QcNotesPanel.qml:19,480` (`entries: problems.entries`, `model: panel.entries`).
- **What happens:**
  - A commit changes reading problems. `m_problems.set` fires the observer and runs `m_problemsList->problemsChanged(document)`, which does `read(); rebuild(); emit changed();`.
  - Later in the same `refreshViews`, `m_problemsList->documentEdited()` sees a new revision and does `read(); rebuild(); emit changed();` again.
  - `read()` copies every `HeldProblem`, including the `against` text, through `Problems::of`, and builds `rowsOf` (`O(L)`).
  - `rebuild()` makes a `QVariantMap` of 12 entries per problem, with `groupOf(row)` calling `QCoreApplication::translate` and `preview()`, then a `stable_sort`.
  - In QML, the `QVariantList` is the `ListView` model, so each `changed` replaces the model and recreates the delegates.
  - This runs whether or not the panel is shown.
  - How often: twice per commit.
- **Evidence:**
  - Proven: the double rebuild and the work per entry, `O(P)` maps of 12 keys each.
  - Proven: that `ListView` gets a JS array model. Qt documents that replacing such a model resets the view.
  - Inferred: the visible delegate churn.
- **Impact:** medium to high. It is `O(P)` per commit with `P` up to 20,000, plus QML churn when the panel is open.
- **Measure:** a 20,000-line file with 5,000 CPS warnings, the QC/Problems panel open. Time 50 commits; count delegate creations with `QML_DEBUG` or a counter on `Component.onCompleted`. Not covered.
- **Fix sketch:**
  - Local: coalesce. Mark the controller dirty and rebuild once on a 0 ms timer, or skip `problemsChanged` when `documentEdited` will follow.
  - Skip `rebuild()` when no panel is live.
  - Deeper: turn `entries` into a `QAbstractListModel` with row inserts and removes, keyed by problem id, as `ExplorerModel::apply` does (`src/ui/explorer_model.cpp:492`).
- **Risk:** the QML uses `panel.entries[...]` as an array (`QcNotesPanel.qml:504`), so a model needs a small QML change. No API change.
- **Rust:** no.

### APP-6: The style manager decodes all styles, and the Styles panel recounts every line, on every commit

- **Where:**
  - `src/app/style_manager_controller.cpp:347-351` (`available`), `:359-368` (`documentEdited`), `:319-345` (`panelRows`), `:550-557` (`targetRefreshed`).
  - `src/application/style_manager.cpp:298-311` (`documentStyles` = `core::decodeStyles`).
  - `src/ui/StylesPanel.qml:47,70`.
- **What happens:**
  - `documentEdited()` calls `available()`, which returns `application::documentStyles(*session).has_value()`. That decodes every style into a `StyleList` just to test whether styles exist.
  - It then emits `documentChanged`. The live Styles panel reloads: `styles.panelRows(shellWindow)` decodes the styles again, counts lines per style over all `L` lines (`++lines[line->style]`), builds a `QVariantMap` per style, JS-maps them into new objects, and assigns `rows`. That re-runs `StyleFontCheck.families`.
  - How often: once per commit, plus once per `changed`.
- **Evidence:** proven: `O(styles)` decode plus `O(L)` count per commit with the panel live, and the decode alone per commit with the panel closed.
- **Impact:** medium. `L` dominates on long files; files with many styles (typesetting) pay the decode.
- **Measure:** a 20,000-line file with 200 styles and the Styles panel open. Time `panelRows` and `documentEdited` per commit. Not covered.
- **Fix sketch:**
  - Local: `available()` should only scan sections (the first half of `documentStyles` already does). Don't decode.
  - Emit `documentChanged` only when styles or style use changed. With the APP-3 feed, that is "styles touched, or the style field of a touched line".
  - Keep the per-style counts updated by delta.
- **Risk:** low.
- **Rust:** no.

### APP-7: Autosave encodes the whole document on the GUI thread every 20 seconds

- **Where:** `src/app/application.cpp:4470-4488` (`scheduleAutosave`) and `:4505-4555` (`autosave`). `src/application/settings.cpp:533`: `autosave.intervalSeconds` default 20.
- **What happens:**
  - While a document is dirty, a 20 s single-shot timer fires `autosave(id, false)`. On the GUI thread that does:
    - `application::withActiveLine(session->document(), activeLine)`, a full Document copy (with source bytes, see APP-1);
    - `applyProjectGarbage(...)`;
    - `core::encodeSubtitle(saved, ...)`, a full encode;
    - a scan of every line to find the draft row.
  - Only the file write goes to `m_recoveryWrites` (a `FileWriteQueue`).
  - It also captures `[store = *m_recovery, ...]`, a copy of the store object (small).
  - How often: every 20 s while editing.
  - What the user sees: a periodic stall while typing on big files.
- **Evidence:** proven: about `B` bytes copied, plus an `O(B)` encode on the GUI thread per autosave. Inferred: the size of the stall.
- **Impact:** medium to high. It is periodic and hits during typing.
- **Measure:** a 20,000-line karaoke file, `autosave.intervalSeconds=20`. Record a 2-minute typing session. Metric: the longest GUI-thread stall, via the hang watchdog (`HIKARISUB_HANG_WATCHDOG_MS=50`) or a frame-time trace. Not covered.
- **Fix sketch:**
  - Local: take a cheap snapshot (`EditSession` revision plus a shared `Document`, once lines are shared), then encode on the `FileWriteQueue` worker.
  - `Document` copies being deep is the core problem. #1311 Q-decisions already plan shared unchanged lines in undo; this caller would benefit from the same.
  - Smaller step: skip the autosave when the revision has not changed since the last write.
- **Risk:** the encode must see a consistent document. Test with a byte oracle against today's output.
- **Rust:** later. It rides on #1311 Track A step 4 (one file writer) and the codec port.

### APP-8: At startup the recovery store reads every autosave file in full, three times

- **Where:**
  - `src/app/application.cpp:1451` (`m_recovery->prune`), `:4600-4606` (`recoveryBundles`), `:4573-4595` (`bundleRows`).
  - `src/application/recovery_store.cpp:146-171` (`contentOf`), `:291-312` (`bundles`), `:326-350` (`prune`).
  - `src/ui/StartupOffer.qml:17-19`.
- **What happens:**
  - `prune()` calls `contentOf` for every generation of every bundle, only to read `writtenMs`.
  - `contentOf` reads `meta` and the **full `content` file**, copies it byte by byte into `std::vector<std::byte>` (`std::transform`), and hashes it with FNV.
  - Then QML runs `app.startupOffer()`, which calls `recoveryBundles()`, and then `app.recoveryBundles()` again.
  - Each `recoveryBundles()` runs `bundles()` (reads the newest generation in full per bundle) and `bundleRows()`, which `store.read`s **every** generation in full, again to show `writtenMs`.
  - How often: once per start, before and just after the first window.
  - What the user sees: slow start after a crash or with many leftover autosaves. Up to `autosave.maxFiles` (default 3) generations × bundles × `B`.
- **Evidence:** proven: read bytes ≈ `3 · Σ_bundles Σ_generations B`, plus one extra copy of each. The data needed is in `meta` only.
- **Impact:** medium. The cost is at startup, and it is worst exactly after a crash.
- **Measure:** seed `recovery/` with 20 bundles × 3 generations of a 5 MB `.ass`. Metric: the time from process start to the first `frameSwapped` (the `startupMs` analytics already measure this), plus `strace -c` read bytes. Not covered.
- **Fix sketch:**
  - Local: add `RecoveryStore::metaOf(generation)`, which reads `meta` only. Use it in `prune`, `bundles` and `bundleRows`. Read `content` only when restoring.
  - Cache the bundle list for the session, and call it once from QML.
- **Risk:** `prune` drops generations whose content hash fails today. Keep that check at restore time, or run it lazily.
- **Rust:** yes, later, with #1311 Track A step 4. `recovery_store` is Qt-free, writes bytes and has 7 tests. Fix the reads in C++ first.

### APP-9: The external font folder is read into memory on the GUI thread at startup, and again on any change

- **Where:**
  - `src/app/font_catalogs_controller.cpp:133-140` (ctor), `:921-943` (`loadExternalFonts`), `:977-990` (`watchFolders`).
  - `src/application/font_families.cpp:282-315` (`loadExternalFonts`).
  - `src/app/application_projects.cpp:269-292` (`loadProjectFonts`).
- **What happens:**
  - The constructor calls `loadExternalFonts()`, which reads every `.ttf/.otf/.ttc/.pfb` in `fonts.externalDirectory` through `std::istreambuf_iterator<char>` into a `std::string`, then copies it into a `shared_ptr<vector<byte>>`.
  - The bytes stay resident for the whole session (`environment.externalFonts`).
  - `QFileSystemWatcher` on the system font folders and the external folder: any change waits 1 s, then reruns `loadExternalFonts()` and `relist()` on the GUI thread.
  - Opening a project with font folders does the same through `folderFontLeases` in `loadProjectFonts`.
- **Evidence:**
  - Proven: startup reads `Σ font file sizes` on the GUI thread before the window exists. Resident memory is the same sum. The peak during the read is about 2× the largest file.
  - Proven: reading through a stream iterator goes char by char.
  - Inferred: typesetters commonly point this at folders of hundreds of MB.
- **Impact:** high for those users (slow start, high RSS). Zero for users without the setting.
- **Measure:** set `fonts.externalDirectory` to a folder of 500 fonts (about 300 MB). Metrics: the time to the first frame, and RSS after start. Not covered.
- **Fix sketch:**
  - Local: list the files at startup and read them lazily. Libass can take font files by path through the fontconfig or directory provider, and `FontLease` could carry a path with a lazy byte loader.
  - Move the read to a worker as `startScan` already does.
  - Read with `QFile::readAll` or `mmap`, not a stream iterator.
- **Risk:** the font environment generation and `setVideoFonts` equality (`a.bytes == b.bytes`) depend on the shared pointers being stable. Collides with #1660 (MKV fonts load when video opens).
- **Rust:** no. It is file I/O; the fix is lazy loading.

### APP-10: The star prompt rewrites `settings.toml` every minute, and the settings watcher then re-parses it

- **Where:**
  - `src/app/star_prompt.cpp:36-38` (60 s timer), `:58-68` (`tick` → `m_settings.set(kEditingSeconds, …)`).
  - `src/application/settings.cpp:388-393` (`starPrompt.*` are Profile settings, so they go to `settings.toml`, not the State file; see `src/ui/settings_files.cpp:46-56,682-692`).
  - `src/ui/settings_files.cpp:1047-1130`.
  - `src/ui/settings_store.cpp:41-50`.
- **What happens:**
  - While the app is active and the prompt is not finished, each tick sets `starPrompt.editingSeconds`.
  - `SettingsFiles::changed` queues `flush()`, and `writeFile(Settings)`:
    - takes a `QLockFile` in the user folder;
    - runs `mergeFromDisk` (reads and parses `settings.toml`);
    - runs `formatTomlFile` (formats all settings) and writes the file.
  - The watcher on the user folder and on `settings.toml` fires. `reloadFile()` runs 150 ms later and reads, parses and compares every setting definition again (`reloadSettings`).
  - `SettingsStore::changed` is emitted to all listeners (`Application::settingChanged`, `FontCatalogsController::settingChanged`, Analytics, the marketplace and others).
  - How often: every 60 s for most of a user's first sessions (until `maxShows` is reached or they star).
- **Evidence:**
  - Proven: two parses and one format of `settings.toml` per minute on the GUI thread, plus a lock-file create and delete and an atomic replace in the user folder.
  - Inferred: the cost is small per tick, but it is the only steady polling timer that touches the disk.
- **Impact:** medium.
  - It is a timer that polls the disk, and it churns a user-visible file. That shows up in dotfile git repos and in sync tools.
  - It will fight #1668 (sync settings with an account).
- **Measure:** run idle for 10 minutes with `inotifywait -m` on the user folder. Count writes to `settings.toml` and calls to `SettingsStore::reloadFile`. Not covered.
- **Fix sketch:** local.
  - Add the `starPrompt.*` ids to `rememberedByTheApp` so they go to the State file.
  - Keep the counter in memory and persist it on quit and every 10 minutes.
  - Separately: `SettingsStore` should ignore its own writes (compare mtime and size after `writeFile`) before `reloadFile`.
- **Risk:** moving keys between files needs a one-time migration from `settings.toml` to the state file. #1668 collides here, and #1668 is on HOLD.
- **Rust:** no.

### APP-11: Opening a file, the start file and a restored session parse on the GUI thread

- **Where:**
  - `src/app/composition.cpp:345-350` (`openStartFile`, before `QQmlApplicationEngine` exists).
  - `src/app/application.cpp:2591-2600` (`open` → `DocumentFiles::stageOpen`).
  - `src/app/application_tabs.cpp:916-930` (`stageSession`, one `stageOpen` per tab) and `:947-985` (`applySession`, which re-stats and may re-stage).
  - `src/application/document_files.cpp:49-66`.
- **What happens:**
  - `stage()` runs `m_reader.read(destination)` and then `core::loadSubtitle`, both synchronous.
  - At startup with a subtitles argument, this runs before the QML engine is created, so the window can't start building until the parse ends.
  - Restoring a session parses every tab's file before the first tab appears.
  - How often: per open, and per session restore.
  - What the user sees: a frozen app (the #1664 report). With a start file, a late first window.
- **Evidence:** proven: sync read plus parse, `O(Σ B)` for a session. The parse cost itself belongs to the core area (`core.ass_load.50k_lines`).
- **Impact:** high, but already carded as #1664.
- **Measure:** `tests/perf` `core.ass_load.50k_lines` covers the parse. Add an app case for the time from `openFile` until the event loop is free.
- **Fix sketch:** the #1664 design.
  - `DocumentFiles::stageOpen` is already split into stage and `activate`/`publish`. Stage on a worker, then publish on the GUI thread.
  - At startup, build the window first and open the start file into it.
- **Risk:** the ordering of `forwarded.take`, `openStartVideo` and the startup offer (`m_startupSessionPending`). Collides with #1664 directly; leave this to that card.
- **Rust:** later, with the codec (#1311 Track A step 3).

### APP-12: QC notes re-read and re-map every note on every commit

- **Where:** `src/app/qc_notes_controller.cpp:379-420`, and `src/application/qc_notes.cpp:311-320` (`documentQcNotes`) and `:387-407` (`qcNoteLine`).
- **What happens:**
  - When the revision changes, `read()` builds a `LineId → row` hash over `L` lines and parses every note from Script Info.
  - For each note, `qcNoteLine(lines, note.ms)` scans all `L` lines.
  - `publishMarks()` and `emit changed()` follow.
  - `problems.cpp:14-19` (`openNotes`) parses the notes again for problems.
  - How often: once per commit.
- **Evidence:** proven: `O(L + N·L)` per commit.
- **Impact:** low to medium. It is large only during a QC pass with hundreds of notes on long files.
- **Measure:** 20,000 lines and 300 notes. Time `QcNotesController::documentEdited`. Not covered.
- **Fix sketch:** local.
  - Re-read only when Script Info changed (APP-3 feed), or when start and end times changed.
  - Map notes to lines with one sorted pass: sort notes by ms and sweep lines by start, which is `O((L + N) log L)`.
- **Risk:** low. Ties between lines must stay the same ("the latest start wins").
- **Rust:** no.

### APP-13: Font hooks deep-copy every open document to read one field

- **Where:**
  - `src/app/application.cpp:1322-1338` (`FontCollectorController` `hooks.tabs` copies `std::make_shared<core::Document>(session->document())` for every tab).
  - `application.cpp:1406-1415` (`FontCatalogsController` `hooks.documents`).
  - Callers: `src/app/font_collector_controller.cpp:362-368` (`currentVideo()` copies every document to find one path), `:396`, `:853`; and `font_catalogs_controller.cpp:765`.
- **What happens:**
  - Opening the font collector, changing its options (`open`, `changeOptions` → `currentVideo`) or listing attachments copies all `D` documents, with their source bytes, then throws them away.
  - How often: per collector open, per option change, and per catalogue "used fonts" query.
- **Evidence:** proven: `Σ_D (B + lines)` of copies per call.
- **Impact:** low to medium. It is on demand, but `currentVideo()` needs none of the copied data.
- **Measure:** five 10,000-line tabs. Time `FontCollectorController::open`. Not covered.
- **Fix sketch:** local.
  - Split the hook into `tabIds()`, `tabVideo(id)`, `tabPath(id)` and `document(id)`, where the last returns a `const core::Document *`.
  - Copy only on the worker hand-off in `start()`, and only for the tabs being collected.
- **Risk:** the worker in `start()` must still own its copy. No API change.
- **Rust:** no.

### APP-14: Folder mode: matching each entry against the old children is O(n²) per folder, and every save in the project rescans the folder

- **Where:** `src/ui/explorer_model.cpp:343-378` (`load`), `:400-424` (`watchedFolderChanged`, `rescanPending`), and `:426-436` (`rebuild`). It is in `src/ui`, but it is the open-a-folder mode in this area's scope.
- **What happens:**
  - Loading a folder runs `std::ranges::find_if(folder.children, … c->name == name)` for each entry. That is `O(n²)` for `n` entries.
  - It also calls `m_watcher.directories()`, which copies the watched list, on every load.
  - Each `directoryChanged` (for example the atomic save of an `.ass` in the project) waits 100 ms, then reloads the folder (`O(n²)`) and runs `rebuild()`.
  - `rebuild()` walks every expanded folder and converts `relative(path)` and the name to UTF-8 per child.
  - Good: loading is lazy (only expanded folders are scanned and watched), and `apply` diffs rows instead of resetting the model.
- **Evidence:** proven: `O(n²)` per folder load, and one rescan plus a full rebuild per save in a watched folder.
- **Impact:** low to medium. It matters for folders with thousands of files (frame dumps, font folders) inside a project.
- **Measure:** a project with one folder of 5,000 files, expanded. Time `ExplorerModel::load` and a save. Not covered.
- **Fix sketch:** local. Build a `QHash<QString, unique_ptr<Node>>` of the old children before the loop. Keep a `QSet` of watched paths.
- **Risk:** low. Collides with #1562 (source control adds Git state per row and more watchers). Do this before #1562 lands.
- **Rust:** no.

### APP-15: Resolution preview copies and smooth-scales the full video frame once per preview image, on the GUI thread

- **Where:**
  - `src/app/resolution_preview.cpp:44-70` and `:84-92`.
  - `src/app/application.cpp:6681-6689` (`shownFrame()` returns `QImage(...).copy()`).
  - `src/ui/ResolutionQuestion.qml:136,182` (five `Image`s without `asynchronous`).
- **What happens:**
  - Each `requestImage` runs `m_frame()`, a full copy of the frame, then `frame.scaled(..., SmoothTransformation)` and `convertToFormat`, then a libass render.
  - The provider is of type `Image`, and the `Image` items are synchronous, so this runs on the GUI thread.
  - How often: about 5 times when the resolution question opens, and again when `previewKey` changes.
- **Evidence:** proven: 5 × (`w·h·4` bytes copied plus a smooth scale) per show.
- **Impact:** low. It is a one-off dialog.
- **Measure:** open a 4K video into a 1080p-layout file. Time from the dialog opening to its first paint.
- **Fix sketch:** local. Copy and scale the frame once to the widest preview width and cache it by `previewKey`. Set `asynchronous: true`, but only after the libass renderer is per thread or locked, because `m_renderer` is shared.
- **Risk:** thread safety if made asynchronous: `shownFrame()` reads `activeMedia()`.
- **Rust:** no.

### APP-16: Small startup costs that add up

- **Where and what:**
  - `src/app/application_language.cpp:14-15` and `src/app/localisation.cpp:166-180`: `translationsOf` loads **every** `hikarisub_*.qm` (9 languages) with `QTranslator::load` to reserve layout preset names. Then `switchLanguage` loads the chosen one again.
  - `src/app/plugin_manager.cpp:440-452,454-460`: the `PluginManager` constructor reads `plugins.json` and every plugin's manifest. `setLanguage` (from localisation) then reruns `refresh()` and reads them all again.
  - `src/app/user_folder.cpp:215-290`: one `QFileInfo::exists` per seeded entry on every start. The comment at `:42` says a first start seeds "hundreds".
  - `src/app/composition.cpp:345` with `:350`: `openKindOf` is evaluated twice for the start file. Trivial.
- **Evidence:** proven: the extra loads. Inferred: each is small.
- **Impact:** low each. Together they are a few ms to tens of ms of disk and parse before the window, which matters on cold caches and Windows Defender scans.
- **Measure:** `strace -f -e trace=openat -c` from process start to the first `frameSwapped`. Compare open counts.
- **Fix sketch:** local.
  - Ship the reserved preset names as a generated list at build time, or load the catalogues after the first frame.
  - Construct `PluginManager` with the locale, or defer `refresh` until the locale is known.
  - Seed only when the manifest digest changed. The record already stores it, so `sameBundle` could short-circuit before the per-file `exists`. But that skips re-seeding deleted files, which is a behaviour choice for the owner.
- **Risk:** the seed change alters behaviour: a user who deleted a seeded file would not get it back. Needs the owner.
- **Rust:** no.

### APP-17: Analytics serializes the whole queue on every event

- **Where:** `src/app/analytics.cpp:528-546` (`enqueue`, `trim`).
- **What happens:** `trim()` runs `QJsonDocument(m_queue).toJson(...)` on each `enqueue`, and again on each loop pass while the queue is over `kMaxBytes`.
- **Evidence:**
  - Proven: `O(queue bytes)` per event, and `O(k · queue bytes)` when `k` events must be dropped.
  - Proven: events are rare (once-per-session guards such as `m_once`), and `frameRendered` uses atomics, not `enqueue`.
- **Impact:** low.
- **Measure:** none needed unless profiling shows it.
- **Fix sketch:** keep a running byte count.
- **Risk:** none.
- **Rust:** no.

### APP-18: Single-instance hand-off can block a second launch for 5 s, and an `Alone` instance polls every second

- **Where:** `src/app/single_instance.cpp:399-418`, and `src/app/composition.cpp:262-269`.
- **What happens:**
  - If the lock is held but the primary does not answer, `claim()` loops `handOver` (each `waitForConnected` up to 1 s) plus `msleep(50)` for up to 5 s before the second launch shows anything.
  - If it then runs `Alone`, a 1 s `QTimer` calls `reclaim()` for the rest of the session.
- **Evidence:** proven. This happens only when the primary is hung or exiting.
- **Impact:** low.
- **Measure:** none needed.
- **Fix sketch:** none needed now. Optionally back off the reclaim timer to 5 s, then 30 s.
- **Risk:** the hand-off semantics are tested in `single_instance` tests. Leave them alone.
- **Rust:** no.

### APP-19 (memory): the log keeps every entry for the whole session

- **Where:** `src/ui/log_controller.cpp:49-54` (`entries.push_back` with no cap) and `:135-142`. The crash tail is bounded separately (`report::boundLog`).
- **What happens:** every notice and log line is kept as an `Entry` of 5 QStrings until quit. Automation errors and karaoke reports can be long.
- **Evidence:** proven: there is no cap. Inferred: growth is slow in normal use.
- **Impact:** low.
- **Measure:** heaptrack after a long session with many automation runs.
- **Fix sketch:** cap the entries (for example 5,000) and drop the oldest with `beginRemoveRows`.
- **Risk:** "Copy all" of the log would lose old lines. Owner call.
- **Rust:** no.

### Checked and found fine

- **Update checker** (`update_checker.cpp:335-470`): async `QNetworkReply` with a deadline. No polling timer. `UpdateInstaller::start` reads two small marker files.
- **What's new** (`whats_new.cpp:452`): reads one cache file after the window. Network goes through the update checker's release list.
- **Hang watchdog** (`hang_watchdog.cpp:170-172,238-280`): a 1 s heartbeat on the GUI thread (an atomic store). Sampling `/proc` and the stack capture happen on its own thread. Cheap.
- **Analytics frame counting** (`analytics.cpp:741`): relaxed atomics. The 5 min flush is async.
- **Discord presence:** timers run only when presence is on. `flush` waits only at quit.
- **`ApiHost::observe`** (`api_host.cpp:134`): gated by revision and selection. Cheap.
- **`CrashReports::setWindows`** (`crash_reports.cpp:181`): writes only when the window list changed.
- **Font catalogues:** loaded lazily (`ensureLoaded`), system font scan on a `std::thread`.
- **Attached fonts:** cached per generation and key (`application.cpp:3000-3018`). The key walk is `O([Fonts] records)` per call.
- **Selection changes** (`applySelection`, `application.cpp:3971`): do not call `refreshViews`.
- **Session saves** (`saveLastSession`): run on discrete actions only (tab open, close or move), not per edit.
- **Settings import, text import, script packages and skills settings:** all on demand when their dialog opens. Their scans are bounded by small folders.
- **Main window build:** asynchronous incubation in 8 ms slices (`main_incubation.cpp:49-68`). This is a good pattern; keep it.

## Design: shallow modules that spread cost

- **`Application::refreshViews()`** is the main one. It is a long, shallow procedure with no interface of its own. Every caller pays for every subsystem. The deeper module is the **document change feed** described in APP-3:
  - Interface: `subscribe(DocumentId, callback(ChangeSet))`.
  - Seam: at `EditSession::run` and the selection setters.
  - What moves behind it: change detection for style, problems, QC, review, row marks, video script and language servers.
  - Leverage: one place computes the `ChangeSet`. Locality: each controller's rule stays with that controller.
  - APP-4, APP-5, APP-6, APP-9's project path, APP-12 and part of APP-1 become one-line filters.
- **The video script path** (`showVideoSubtitles` + `rendererScript` + `visualTools().subtitles`) is three shallow steps that each take a whole Document. A **render script module** with `setBase(revision)`, `setDraft(line)`, `setOverlay(templated lines)` and `bytes()` concentrates the APP-1 fix. The seam goes at `VideoSession::setSubtitles`.
- **`Controller::Hooks` structs that return whole Documents** (`hooks.tabs`, `hooks.documents`, `hooks.target`) are adapters that are too shallow: the caller can't ask a cheap question. Give them narrow interfaces (`tabVideo(id)`, `const Document *`), as in APP-13.
- **Crash scrubber inputs:** `setKnown` takes closures that rebuild their data on each call. A **known-text index** owned by `CrashReports`, rebuilt per document revision, gives the scrubber an interface that is cheap per call (APP-2).
- **`RecoveryStore`'s read interface** offers only "the full content". Adding `metaOf` deepens it, and APP-8 disappears.

## Area map

| Module (src/app) | Files | Covered |
|---|---|---|
| Startup and composition: `main.cpp`, `composition.cpp`, `main_incubation.cpp`, `startup_look.cpp`, `qt_workarounds.cpp`, `forwarded_launches.cpp`, `single_instance.cpp`, `user_folder.cpp`, `automation_reset*.cpp`, `windows/launcher.cpp`, `windows/app_library.cpp` | 12 | read |
| `Application` core: `application.cpp` and 28 `application_*.cpp` (tabs, tab menu, tab moves, projects, project keys, video, video timing, timecodes, audio, language, grammar, translation, reference, export, formats, encodings, attachments, comparison, karaoke, interpolate, layers, motion, tracking, tag removal, timing helpers, window media, presence, directshow) | 29 | read: constructor, `refreshViews`, open, session, autosave, recovery, fonts, video script, problems sync. Skimmed: export, formats, encodings, comparison, karaoke, interpolate, motion, tracking, tag removal, directshow |
| Sessions and windows: `session_json.cpp`, `project_windows.cpp`, `window_settings.cpp` | 3 | read |
| Settings import: `settings_import_controller.cpp`, `settings_import_store.cpp` | 2 | read ctor, recover, candidates |
| Controllers named in the brief: `review_controller.cpp`, `qc_notes_controller.cpp`, `style_manager_controller.cpp`, `text_import_controller.cpp`, `video_analysis_controller.cpp`, `resolution_preview.cpp`, `reading_problems.cpp`, `effects_problems.cpp`, `problems_controller.cpp`, `script_packages.cpp`, `skills_settings.cpp` | 11 | read |
| Other controllers: `font_catalogs_controller.cpp`, `font_collector_controller.cpp`, `matroska_controller.cpp`, `kanji_timer_controller.cpp`, `lyrics_import_controller.cpp`, `align_to_video_controller.cpp`, `hotkeys_controller.cpp`, `automation_hotkeys_controller.cpp`, `docs_export.cpp`, `lua_export_filters.cpp`, `localisation.cpp`, `package_kind.cpp` | 12 | read: fonts, localisation. Skimmed: the rest |
| Telemetry and crash: `analytics.cpp`, `analytics_key.cpp`, `crash_record.cpp`, `crash_report.cpp`, `crash_reports.cpp`, `hang_watchdog.cpp`, `star_prompt.cpp`, `local_only_network.cpp` | 8 | read |
| Updates: `update_checker.cpp`, `update_installer.cpp`, `update_apply.cpp`, `whats_new.cpp` | 4 | read startup paths. Skimmed: the install flow |
| Discord: `discord_activity.cpp`, `discord_ipc.cpp`, `discord_presence.cpp` | 3 | skimmed |
| Automation shell: `automation_shell.cpp` | 1 | skimmed (log routing only) |
| Plugins: `plugin_*.cpp` (16), `api_host.cpp`, `language_providers.cpp`, `language_servers.cpp` | 19 | `plugin_manager` ctor and refresh, `plugin_marketplace` timers, `api_host::observe`. The rest is skimmed (likely a separate PLUGINS area) |
| AI: `ai_*.cpp` (8), `agent_controller.cpp`, `inline_ai_controller.cpp`, `model_picker.cpp` | 11 | skimmed (constructor wiring only) |
| Headers `include/hikari/app/*.h` | 84 | consulted as needed |
| Out of folder but on these paths: `src/ui/settings_store.cpp`, `src/ui/settings_files.cpp`, `src/ui/log_controller.cpp`, `src/ui/explorer_model.cpp`, `src/application/recovery_store.cpp`, `src/application/font_families.cpp`, `src/application/problems.cpp`, `src/application/qc_notes.cpp`, `src/application/style_manager.cpp` | 9 | read the relevant functions |

`src/app` holds 115 top-level files (113 `.cpp`, plus `CMakeLists.txt` and `plugin_variant.h`), 84 headers under `include/` and 11 files under `windows/`. Every `.cpp` is in a row above.

## Skimmed only

- `src/app/automation_shell.cpp`, except log routing.
- `src/app/plugin_runtime.cpp`, `plugin_popups.cpp`, `plugin_ui.cpp`, `plugin_qml_panels.cpp` (its `QDirIterator` scan at `:57`), `plugin_programs.cpp`, `plugin_program_downloads.cpp`, `plugin_network.cpp`, `plugin_test_harness.cpp`, and `plugin_manager.cpp:803` (dev watcher over a plugin's tree with `QDirIterator::Subdirectories`, which applies to dev plugins only).
- `src/app/language_servers.cpp`, `language_providers.cpp`.
- `src/app/ai_*.cpp`, `agent_controller.cpp`, `inline_ai_controller.cpp`.
- `src/app/application_export.cpp`, `application_formats.cpp`, `application_motion.cpp`, `application_tracking.cpp`, `application_karaoke.cpp`.
- `src/app/update_installer.cpp` install flow: `QEventLoop` and `msleep` at `:255,673,813,842` run only during install and exit.
- `src/app/kanji_timer_controller.cpp`, `matroska_controller.cpp`, `hotkeys_controller.cpp`.

## Top 5

1. **APP-1:** with video open, every keystroke copies the Document, re-encodes the whole ASS script and compares it, all on the GUI thread.
2. **APP-3:** `refreshViews()` fans every commit out to about 30 subsystems with no change set. It is the root of APP-4, APP-5, APP-6 and APP-12.
3. **APP-2:** each log entry scrubs against every line of every open document (`O(lines · text)`, 2–3 times per entry).
4. **APP-4 with APP-5:** reading problems (on by default) re-measure all lines, then the Problems panel rebuilds up to 20,000 `QVariantMap`s twice per commit and resets its QML model.
5. **APP-9:** the external font folder is read fully into RAM on the GUI thread before the first window, and re-read on any change.

Close behind: APP-7 (autosave encodes on the GUI thread every 20 s), APP-8 (startup reads every autosave three times) and APP-10 (`settings.toml` rewritten every minute).

## Rust verdict for the area

**No for `src/app` itself, now.**

- `src/app` is the Qt composition root and QObject controllers. #1311 places it in Track B (cxx-qt), after the fork is qualified. The earlier audit (`wave10/research/rust-migration-audit.md:183-215,254`) reached the same view, and it still holds at c0a3032e0.
- Every finding above is an algorithm or threading fault: whole-document work per event, sync I/O on the GUI thread, or polling. A language port fixes none of them. Fix them in C++ now. Each fix shrinks what a later cxx-qt port must carry.

**Pieces that will pay off when their Track A step comes:**

- **`recovery_store` (APP-8, APP-7)** belongs in the "one file writer" step.
  - Qt-free, writes bytes, 7 tests. A byte oracle on `meta` and `content` applies.
  - cxx seam: `RecoveryStore::{write, metaOf, read, prune, bundles}` over `rust::Slice<const u8>` and plain structs.
- **The ASS writer used by `rendererScript` and autosave (APP-1, APP-7)** belongs in the codec step.
  - The win comes from adding an incremental "replace one event" call, not from Rust itself.
  - cxx seam: `encode(&Document) -> Vec<u8>` plus `patch_event(&mut Encoded, line, bytes)`. The oracle is the current `encodeAss`.
- **The crash scrubber (APP-2)** is Qt-free in spirit but uses `QRegularExpression` and `QString`.
  - A small, self-contained port with a byte-exact oracle against the C++ output.
  - Do the lazy and indexed fix first; port it only if the crash pipeline moves as a whole.
