# AUTO: automation and plugins, performance and memory audit

Source: origin/main at c0a3032e0, read-only. Card #1671.

Scope: the Lua automation host and its bridge, the macro snapshot codec, the karaoke templater, DependencyControl and script loading, the plugin host (helper, program plugins, sandbox, installer, marketplace), the Hikari API as plugins call it, and the AI sidecar IPC with its host side.

Words used as in `CONTEXT.md` (Document, Line, macro, plugin) and the codebase-design vocabulary (module, interface, depth, seam, adapter, leverage, locality).

No timings below are measured. Where a size depends on input, the formula is given. "Proves" is what the cited code shows. "Infers" is my reading of what follows.

Shared formula used below. One dialogue Line on the Lua wire (`writeLists`, `src/backends/lua_protocol.cpp:211-235`) costs

`B_line = 74 + |style| + |actor| + |effect| + |text| + |translation| + Σextra(8 + |key| + |value|)`, plus `4 + |raw|` when the Line carries a `[bookmark]`, `[hidden]`, `[visible]` or group marker.

A Document of `n` Lines sends about `Σ B_line` bytes, and the result comes back at about the same size again.

---

## AUTO-1: Every macro run converts and copies the whole Document about five times

**Where**
- `src/application/macro_transaction.cpp:38-63` (`macroLineOf`), `:182-212` (`macroSnapshotOf`), `:240-301`, `:303-332` (`applyMacroResult`)
- `src/backends/lua_protocol.cpp:196-209` (`rebuiltRaw`), `:227`, `:282`
- `src/backends/lua_script_host.cpp:187-221` (`send`)
- `src/backends/helper_host.cpp:64-82`
- `src/helpers/lua/lua_helper.cpp:2669-2764` (`run`), `:2486-2495` (`sendResult`)
- `src/app/automation_shell.cpp:1628`, `:1639`, `:1672-1686` (`startStep`), `:1800`

**What happens**
- Proves. `snapshotForMacro` builds a `MacroSnapshot` of every Line. Each Line gets `d.raw = narrow(core::legacy::assLineText(l))` (`macro_transaction.cpp:59`), which is a full ASS serialization of the Line, and every text field is copied from `u8string` to `std::string`.
- Proves. `encodeSnapshot` then calls `rebuiltRaw(d)` for every Line (`lua_protocol.cpp:227`) only to decide whether `raw` must be sent. That is a second serialization of the Line.
- Proves. The bytes are copied again: `body` is appended into `payload` (`lua_script_host.cpp:199-202`), `encode(frame)` copies into a new vector (`helper_protocol.cpp:29-41`), `m_outgoing.append` copies into a `QByteArray` (`helper_host.cpp:67`), and `QProcess::write` copies into Qt's write buffer (`:80`). `Writer` never reserves, so the body also grows by reallocation.
- Proves. The helper decodes and computes `rebuiltRaw(d)` again for each rebuilt Line (`lua_protocol.cpp:282`). The result is encoded with `rebuiltRaw` per Line once more (`:227`), and the host decodes it with `rebuiltRaw` per Line again (`:282`).
- Proves. `applyMacroResult` copies the snapshot (`MacroSnapshot from = snapshot;`, `:310`), builds a `std::map` and a `std::set` of all ids (`:244-256`), and inserts every Line id into `command.touches` (`:265-266`). After each applied step it rebuilds a full snapshot (`:327`).
- Proves. DependencyControl validation steps send the same full snapshot once per dependency macro that has a validation function (`automation_shell.cpp:1639`, `:1684`), before the macro itself runs.
- Proves. When a run asked for the script resolution, `finished` builds a third full snapshot only to read `.info` (`automation_shell.cpp:1800`).
- Proves. The host never reads `raw` of a result Line. `assign` and `lineOfMacro` ignore it (`macro_transaction.cpp:67-92`).
- How often: once per macro run, per filter run, per filter config, and per validation step. The snapshot, encode, decode and apply all run on the GUI thread.
- What the user sees (infers): a pause before the progress card appears and a second pause when the result applies. Both grow linearly with `n`. Peak RSS during a run holds the Document, the snapshot, about four byte copies of `Σ B_line`, the decoded result and the new Document step.

**Evidence**
- Proves: the call chain and the copies above.
- Infers: the serialization and the small string allocations dominate, not the pipe. `assLineText` builds about 15 temporary strings per Line (`src/core/ass_save.cpp:43-71`), and `rebuiltRaw` about the same.

**Impact:** high. Every macro on every Document pays it on the GUI thread, and it scales with Document size.

**Measure**
- New Qt-free benchmark next to `tests/perf/core_perf.cpp`. Reuse its `generateScript(50'000)`, load it into an `EditSession`, and time `snapshotForMacro` + `encodeSnapshot` + `decodeMacroResult(encodeMacroResult(identity result))` + `applyMacroResult`. Report p95 per stage and heaptrack peak.
- End to end: run `strip-tags.lua` on a 50k-Line file with all Lines selected. Measure the GUI thread's busy time from the menu click to `macroStarted`, and from the Terminal frame to `runCompleted`.
- No benchmark in `tests/perf` covers automation today.

**Fix sketch**
- Local, in order of payoff:
  1. Decide `rebuilt` from the `LineRecord` without serializing. Today `raw` differs from `rebuiltRaw` exactly when `assLineText` adds a marker to the actor (`ass_save.cpp:52-64`). Write the Line straight from the `LineRecord` to the `Writer` and build `raw` text only for marked Lines.
  2. On the host, decode a result Line's `raw` only on demand. Nothing reads it.
  3. Reserve the `Writer` once (the size is known from the sum above). Encode the command header into the same buffer instead of `payload.insert`.
  4. Reuse the run's encoded lists for the DependencyControl validation steps.
  5. Replace the `.info`-only snapshot at `:1800` with a header-only helper (see AUTO-5).
- Deeper module: see the Design section, "Macro wire".
- Lua behaviour stays byte for byte: the wire bytes, the `raw` values Lua sees, and the applied Document are unchanged. Lua protocol version stays 1.

**Risk**
- `raw` must stay identical for marked Lines, including the order of group markers. A golden test over the `legacy-cases` fixtures, comparing old and new encoded bytes, covers it.
- Collides with #1664 (big files load in the background), which touches the same Document copies. Coordinate.

**Rust:** later. The codec is bytes in, bytes out and easy to check against a byte oracle, but the cost is in building `MacroSnapshot` from Qt-free C++ types. Fix it in C++ first. Move it with the Lua helper (#1311 Q793 track A step 5).

---

## AUTO-2: Opening the Automation menu or the command palette snapshots and re-sends the whole Document

**Where**
- `src/app/automation_shell.cpp:1056-1065` (`menuOpened`), `:1067-1112` (`startChecks`), `:1166-1179` (`commandCheck`)
- `src/backends/lua_script_host.cpp:224-242` (`check`)
- `src/helpers/lua/lua_helper.cpp:2585-2661` (`check` in the helper)
- `src/ui/Main.qml:4628`, `src/ui/QuickOpen.qml:143-169`

**What happens**
- Proves. `startChecks` calls `macroSnapshotOf(s->document(), s->selection())` first (`:1073`), before it knows whether any check is stale. The `same` test at `:1093-1096` only then skips the send. So every menu open pays AUTO-1's snapshot cost even when nothing changed.
- Proves. When the revision or selection changed, each script with a `validate` or `isactive` function gets its own `check()` call, and each one runs `encodeSnapshot` again (`lua_script_host.cpp:231`).
- Proves. In the helper, every checkable macro copies the whole snapshot: `staged.lists = *snapshot;` (`lua_helper.cpp:2610`), a copy, not a move.
- Proves. The helper flushes all compiled LuaJIT traces of that script on every check: `luaJIT_setmode(L, 0, LUAJIT_MODE_ENGINE | LUAJIT_MODE_FLUSH)` (`:2597`). The next real macro run starts cold.
- Proves. `menuOpened` stats every loaded script file through `modifiedSinceLoad` (`:1061-1062`, `automation_manager.cpp:174-181`) on the GUI thread.
- Proves. The command palette calls `menuOpened()` and then `commandCheck` once per macro row (`QuickOpen.qml:144`, `:168`). Each `commandCheck` copies every `ScriptStatus`, including each script's `ScriptInfo` and `loadedFiles` (`automation_manager.cpp:58-73`), and builds a `"macro:<file>:"` string per script.
- How often: every Automation menu open, every command palette open. The selection usually changed since the last open, so the sends usually happen.
- What the user sees (infers): the menu or palette opens late on big Documents. CPU stays busy in helpers after it opens. The first macro after a menu open runs slower because its traces were flushed.

**Evidence**
- Proves: the order of snapshot and `same` test, the per-script encode, the per-macro copy, the JIT flush.
- Infers: with `S` checkable scripts and `M` checkable macros, one open costs one snapshot, `S` encodes, `S` decodes and `M` copies, each `O(n)`. The palette rows cost `O(macros × scripts)` `ScriptStatus` copies.

**Impact:** high. It runs on a plain menu click, on the GUI thread, and grows with Document size.

**Measure**
- Open the Automation menu on the 50k-Line file with the bundled autoload set plus the built-in Karaoke Templater loaded. Time `aboutToShow` to the first frame of the menu (QML profiler, or a `QElapsedTimer` around `menuOpened`). Count `Check` requests in the helper log.
- For the palette: 60 user scripts, about 180 macros. Time `buildCommands`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. Compute the `same` key (serial, revision, generation, selection) first. Build the snapshot only when one script needs a new check.
  2. Encode once and send the same bytes to every checkable script. Bytes are identical per script because `canModify` and the lists don't differ.
  3. In the helper, give the macro a fresh `Staged` built from one decoded snapshot without copying the unchanged lists. For example keep the decoded snapshot const and copy on first write (see AUTO-3's staged module).
  4. Turn the JIT off for the check without `LUAJIT_MODE_FLUSH`. Count hooks only need the JIT off for the check itself.
  5. `commandCheck`: look up by a prebuilt `command → (path, ordinal)` map refreshed on `changed`, not by copying `scripts()`.
- Lua behaviour stays byte for byte: validation and `isactive` see the same lists. Dropping the flush only keeps compiled traces. It does not change results. Lua protocol version stays 1.

**Risk**
- The JIT flush may have been added on purpose so hooks fire in code that was already compiled. `luaJIT_setmode(…OFF)` alone stops new traces but existing root traces still run without hooks. If the budget relies on the flush, keep it but do it only when a check actually runs a slow function (TooSlow seen before). Check `git log -S LUAJIT_MODE_FLUSH`.
- Collides with #1649 (Automation panel rows) only in QML. No card touches `startChecks`.

**Rust:** no. It is Qt controller code and the LuaJIT host.

---

## AUTO-3: The Lua `subtitles` object inserts and deletes by moving whole Line structs

**Where**
- `src/helpers/lua/lua_helper.cpp:1318-1337` (`insertAt`, `removeIndex`), `:1339-1369` (`subsDelete`), `:1371-1386` (`subsDeleteRange`), `:1413-1444` (`subsInsert`), `:1492-1548` (`subsNewIndex`)
- `src/application/include/hikari/application/automation.h:113-131` (`MacroDialogueLine`)

**What happens**
- Proves. The staged Lines are a `std::vector<MacroDialogueLine>`. One element holds nine `std::string`s, a `std::vector` of pairs and several integers. `subs.insert(i, …)` calls `list.insert(list.begin() + at, …)` and `subs.delete(i)` calls `erase` for each index, one at a time (`removeIndex`).
- Proves. `subsDelete` with many indices sorts them and then erases one by one from the back. `subsDeleteRange` loops `removeIndex` per index.
- Proves. `subsInsert` with many values (`subs.insert(i, a, b, c, …)`) still calls `insertAt` once per value (`:1423-1442`), so a batch insert is as slow as single ones.
- How often: per `subs.insert`, `subs[-i] = line`, `subs.delete` and `subs.deleterange` call.
- What the user sees (infers): scripts that split or duplicate Lines in place, or delete selected Lines in a loop, run in `O(k × n)` element moves. On large files this is minutes instead of seconds. Examples in the bundled set: `a-mo` inserts each tracked Line with its own `@sub.insert line.number, line` and the rest in chunks of 1000 (`Include/a-mo/LineCollection.moon:221-245`), and deletes with one `@sub.delete` of a list (`:208`). The common `for i = #sel, 1, -1 do subs.delete(sel[i]) end` idiom has the same shape.

**Evidence**
- Proves: the container and the per-index erase and insert.
- Infers: a move of `MacroDialogueLine` costs about ten pointer swaps plus the size fields, so roughly 10 to 20 times a pointer move. The quadratic shape exists in Aegisub too, where the list holds pointers, so the constant here is worse than Aegisub's, not the order.

**Impact:** high for the scripts that do it, none for the others. These are popular typesetting scripts.

**Measure**
- A Lua test script in `tests/fixtures/automation-thirdparty`-style: on a 20k-Line Document, insert one Line after each Line, then delete every other Line one call at a time. Time the helper's `Run` from `Started` to `Terminal` and record helper RSS.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: store staged Lines as `std::vector<std::unique_ptr<MacroDialogueLine>>`, or keep a vector of indices into stable storage. Inserts and deletes then move 8-byte pointers.
- Better: batch `subsDelete` of many indices into one `std::erase_if` pass over a marked set. Indices are already sorted. Batch a multi-value `subsInsert` into one range insert per list once the values are converted (conversion order and errors stay per value).
- Deeper module: "Staged subtitles" in the Design section.
- Lua behaviour stays byte for byte: index semantics, clamping in `insertAt` and the error texts are unchanged.

**Risk**
- `insertAt` clamps the index (`std::clamp(at, 0, size)`). Keep that.
- `hikari::lua_helper::staged()` hands out `const MacroSnapshot &` to the templater and karaskel (`lua_helper.cpp:2868-2871`). They read `lists.dialogues` directly, so the storage change needs an accessor.
- No open card collides.

**Rust:** no. It lives inside the LuaJIT host.

---

## AUTO-4: `aegisub.set_undo_point` copies every list, and the usual end-of-macro call copies them for nothing

**Where**
- `src/helpers/lua/lua_helper.cpp:1680-1693` (`setUndoPoint`), `:2735-2745` (`run` result)
- `src/helpers/lua/kara_templater.cpp:453-458`, `:1823`, `:2123`
- `src/application/macro_transaction.cpp:303-332`
- `src/application/edit_session.cpp:505-531` (`EditSession::run` copies the Document per step)

**What happens**
- Proves. `setUndoPoint` pushes `{description, l.info, l.styles, l.dialogues}`, which copies all three lists, whenever something was modified since the last point.
- Proves. Almost every Aegisub script calls `aegisub.set_undo_point(script_name)` once as its last statement (bundled: `cleantags-autoload.lua:56`, `strip-tags.lua:28`, `macro-1-edgeblur.lua:18`, `macro-2-mkfullwitdh.lua:77`, `karaoke-auto-leadin.lua:68`, `fsp-to-pos.lua:243`, `gradient-factory.lua:840`, `karaskel-auto4.lua:656`, `:752`). The built-in templater does the same after generating every Line (`kara_templater.cpp:1823`, `:2123`).
- Proves. `run` then pops that last step and only keeps its description (`:2737-2740`). The full copy made a moment earlier is thrown away.
- Proves. A macro with `K` real undo points sends `K + 1` full list sets back (`encodeMacroResult` writes each step, `lua_protocol.cpp:327-331`). The host applies each as its own command, which copies the whole Document (`edit_session.cpp:521`) and rebuilds a full snapshot after each step (`macro_transaction.cpp:327`).
- How often: at the end of nearly every macro run, and per real undo point.
- What the user sees (infers): a peak of one extra copy of all staged Lines in the helper at the end of every run. With the templater that copy holds all generated Lines too. Scripts with many undo points multiply wire size, decode time and history memory by `K`.

**Evidence**
- Proves: the copy, the pop, the per-step apply.
- Infers: the extra helper peak is about the decoded size of `Σ B_line` plus string overhead.

**Impact:** medium-high. The wasted copy happens on almost every run. The `K`-step cost is rarer.

**Measure**
- Helper RSS high-water mark (`/proc/<pid>/status` VmHWM) after running `strip-tags.lua` on the 50k-Line file, with and without the final `set_undo_point`.
- A test script with 10 undo points: wire bytes of the Terminal payload, and `EditSession::historySize()` growth.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: make the undo point lazy. `setUndoPoint` records the description and marks "a point is pending". The first `checkAllowModify` after it copies the lists as they were, before the change. If no change follows, `run` uses the description without any copy. Result bytes are identical.
- Deeper: COW lists in the "Staged subtitles" module (Design section) make each step share the unchanged Lines.
- Lua behaviour stays byte for byte: the undo steps, their descriptions and contents, and the "makes no sense" error are unchanged.

**Risk**
- `modifiedSinceUndoPoint` semantics must stay exact: a point after no change is still a no-op.
- The per-step Document copy in `EditSession` belongs to the core editing area. Flag it to that audit: macro undo points multiply it.

**Rust:** no.

---

## AUTO-5: The template editor preview converts the whole Document, then throws most of it away

**Where**
- `src/application/template_preview.cpp:105-118` (`templateOwnersSnapshot`), `:162-190` (`templatePreviewSnapshot`)
- `src/ui/template_editor_controller.cpp:461-463` (150 ms preview timer), `:1855`, `:1902-1903`, `:2040`
- `src/app/automation_shell.cpp:1800`

**What happens**
- Proves. `templatePreviewSnapshot` starts with `MacroSnapshot s = macroSnapshotOf(doc, Selection{});` and then `s.dialogues.clear();` (`:165-166`). Every Line was serialized with `assLineText` and copied, only to be dropped. Only `info` and `styles` are kept.
- Proves. It then adds one `templatePlaceholder()` per non-template Line before the source (`:186-187`). Each placeholder builds a `LineRecord` and serializes it (`:155-160`).
- Proves. `templateOwnersSnapshot` copies the whole `core::Document` (`core::Document plain = doc;`, `:107`) and then snapshots it.
- Proves. `runChain` snapshots the whole Document with a selection (`template_editor_controller.cpp:1902`) and captures the snapshot by value in the reply lambda (`:1903`), a second copy.
- How often: after each edit in the template editor, debounced by 150 ms, while the template editor is open.
- What the user sees (infers): typing in a template on a long karaoke file stalls about every 150 ms in proportion to the file's Line count, not the template's size.

**Evidence**
- Proves: the build-then-clear.
- Infers: the wasted part is the `O(n)` Line conversion. The kept part is only the header lists.

**Impact:** medium-high. It is per keystroke (debounced) in an interactive editor.

**Measure**
- Open a 5k-Line karaoke file with templates. Type 20 characters in a template Line. Measure GUI thread time inside `runPreview` per tick, and count `macroLineOf` calls (perf or a counter).
- Not covered in `tests/perf`.

**Fix sketch**
- Local: add `macroHeaderOf(const core::Document &)` returning only `info` and `styles` (the loop at `macro_transaction.cpp:185-201`). Use it here and at `automation_shell.cpp:1800`.
- Build one placeholder once and copy it.
- Move the snapshot into the lambda, or capture only the id set it needs (`:1914-1918` reads only `whole.dialogues[*].id`).
- `templateOwnersSnapshot`: build the snapshot from `doc` while skipping generated Lines, instead of copying the Document and removing them.
- Lua behaviour stays byte for byte: the preview snapshot sent to the helper is identical.

**Risk**
- The karaoke and template editor area may cover the same code. #1294 (the earlier hang in `documentMode`) is closed, but this is the same pattern. No open beta.8 card collides.

**Rust:** no. Application-layer glue.

---

## AUTO-6: Every automation progress event refreshes the template editor

**Where**
- `src/app/application.cpp:2382`
- `src/app/automation_shell.cpp:490-520` (`runLogged`, `runProgress`, `runTaskText`), `:438`
- `src/ui/template_editor_controller.cpp:640-723` (`refresh`), `:562-571` (`line`), `:724-760` (`updateSource`)

**What happens**
- Proves. `connect(m_automation.get(), &AutomationShell::progressChanged, editor, [editor] { editor->refresh(); });`
- Proves. `progressChanged` is emitted for every `aegisub.debug.out` line, every `progress.task` and `progress.title` call, every whole-percent step, and every manager change (`automation_shell.cpp:438`, `:503`, `:512`, `:520`, `:471`).
- Proves. `refresh` scans the Document several times: `line(id)` builds `doc->lines()` and searches linearly on each call (`:562-571`). It is called for the active Line, for `m_current`, and once per entry of `m_replaced` (`:696-697`). `updateSource` calls `templatePreviewSource` and scans `lines()` again. With a draft it builds `pendingDocument()`, a full Document copy (`:550-560`). It ends with `emit changed()`.
- Proves. `progressChanged` is also the single NOTIFY signal of about 15 QML properties on `AutomationShell` (`automation_shell.h:47-58`), so every bound property re-reads.
- How often: per log line or task update during any macro run, not only templater runs.
- What the user sees (infers): scripts that log per Line (common while debugging, and DependencyControl's trace output) make the GUI thread do `O(n)` work per log line. The UI lags during the run.

**Evidence**
- Proves: the connection and the scans.
- Infers: the debug log volume decides the cost. `kMaxChars` is 4,000,000 and `kMaxLines` caps the panel, but not the refreshes.

**Impact:** medium. Only some scripts log a lot, but then the cost is per log line on the GUI thread.

**Measure**
- A script that calls `aegisub.debug.out` 10,000 times on a 20k-Line file. Count `TemplateEditorController::refresh` calls and their total time.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: connect the template editor to the signals it needs (run started, run ended, `running` changed), not to `progressChanged`.
- Split `progressChanged` into `logChanged`, `progressValueChanged` and `stateChanged`. Coalesce log and task updates to one per frame.
- In `TemplateEditorController`, build an id-to-Line map once per refresh instead of `line(id)` scans.
- Lua behaviour unaffected. Nothing crosses the process boundary.

**Risk**
- Some QML bindings may rely on `progressChanged` for `running`. Check every `NOTIFY progressChanged` consumer before splitting.
- Overlaps with the UI and karaoke areas. Flag to them.

**Rust:** no.

---

## AUTO-7: A plugin's `hikari.document.edit` reads the whole Document through JSON, about eight passes per Line

**Where**
- `src/helpers/plugin/document.lua:9-63` (`lines`, `snapshot`), `:107-137` (`edit`)
- `src/api/document_operations.cpp:121-133` (`lineJson`), `:186-201` (`linesList`), `:203-216` (`linesGet`)
- `src/api/api.cpp:115-161` (`Api::call`), `src/api/schema.cpp:50-53`, `:74-160` (`Validator::check`)
- `src/app/plugin_runtime.cpp:877-887`
- `src/helpers/plugin/plugin_helper.cpp:81-92` (`envelope`), `src/helpers/plugin/plugin_state.cpp:136-276` (`tableToJson`, `pushJson`)

**What happens**
- Proves. Each `hikari.document.edit` call takes the edit lock and then reads the full Document: `lines.list` in pages of 5000, then `styles.list` and `info.list`, retrying up to three times if the revision moved (`document.lua:31-63`).
- Proves. Per page on the host: `document().lines()` builds a new vector of every Line pointer (`core/ass_load.cpp:19-27`). `lineJson` builds a `Json` object of 16 members per Line. With a `fields` filter it compares each field name by constructing `Json(field)` per comparison (`:124-127`).
- Proves. The reply is dumped to text (`envelope`, then `Writer::str`), framed, parsed in the helper, then `return *result;` deep-copies the `result` subtree (`plugin_helper.cpp:90`), then `pushJson` builds Lua tables.
- Proves. The edit goes the other way: `tableToJson` collects and sorts keys per table, `out[key]` is a linear insert (`plugin_state.cpp:186-197`), `dump`, frame, `Json::parse` on the host (`plugin_runtime.cpp:878`), then `Api::call` deep-copies the params: `const Json given = params.isNull() ? Json::object() : params;` (`api.cpp:124`).
- Proves. `Validator::check` builds a path string for every array item and every object member even when nothing fails (`schema.cpp:127`, `:139`), and compiles any `pattern` regex per value (`:50-53`, `:116`).
- Proves. `linesGet` searches all Lines linearly per requested id (`document_operations.cpp:209-212`), `O(ids × n)`.
- How often: per `hikari.document.edit` call, per plugin command or event handler that edits. Bytes per Line on each pass are about the JSON form of 16 fields.
- What the user sees (infers): plugin commands that change one Line on a large Document take time proportional to the whole Document. Plugins that edit on `document.changed` or `selection.changed` multiply it.

**Evidence**
- Proves: the read-everything design and each copy.
- Infers: the JSON `Json` tree is a `std::variant` per node with a `std::string` key per member, so one 16-member Line object is about 17 heap nodes plus strings, made and freed about six times per edit.

**Impact:** medium-high. Plugins are the extension path for new features ("Plugin first", ADR 0022), so this cost reaches many users.

**Measure**
- Existing harness: `src/app/plugin_test_harness.cpp`. Drive a plugin that runs `hikari.document.edit` setting one Line's text on a 50k-Line Document. Time the call in Lua with `hikari` clock and record host GUI-thread time per `Service::Call`.
- Micro: time `Api::call("lines.list", {limit: 5000})` and `Json::dump`/`parse` of its result in a Qt-free bench next to `core_perf`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local, no API change:
  1. `api.cpp:124`: take `params` by value and move, or keep a pointer when it is not null. No deep copy.
  2. `plugin_helper.cpp:90`: move the `result` member out of the parsed object.
  3. `Validator::check`: build the path only when a failure is returned (pass a lazy path, or a parent pointer chain). Cache compiled patterns per schema node.
  4. `linesGet`: build an id-to-row map once per call.
  5. `lineJson`: hoist the `fields` set into a bitmask once per call.
  6. `linesList`: walk the sections once with an offset instead of `lines()` per page.
- Deeper: a per-revision page cache in the API (Design section, "API line pages").
- Plugin behaviour stays byte for byte: the tables `prepare(doc, change)` receives, the page size, and every reply JSON are unchanged. API version stays 1.

**Risk**
- `Json` member order is part of the reply bytes. Any cache must store the exact dump.
- Lazy Line tables in Lua would change `pairs` and `#` semantics. Don't do it in API 1.
- Collides with #1657 (plugins panel) only in UI, and with #1459 (Vale plugin through problems), which will be a heavy `document.*` user. Good benchmark case.

**Rust:** later. `src/json` is #1311 track A step 1, and a Rust JSON with a byte oracle on `dump` could replace parse and dump here. The API itself is step 6.

---

## AUTO-8: Start-up spawns every Lua helper and every plugin helper at once, and each Lua helper loads the MoonScript compiler

**Where**
- `src/app/composition.cpp:410-416` (autoload runs `whenFirstShown`)
- `src/app/automation_shell.cpp:807-816` (`autoload`), `:688-706` (`autoloadPlan` runs twice per `autoload`)
- `src/backends/automation_manager.cpp:118-123` (`fileSha256` on the GUI thread)
- `src/helpers/lua/lua_helper.cpp:923-943` (`install`), `:112-121` (`moonCache`), `:869-907` (`moduleFile`), `:945-1040` (`load`)
- `Automation/automation/Include/l0/DependencyControl.moon:51-80`, `Automation/automation/Autoload/l0.DependencyControl.Toolbox.moon:634-656`, `:1146`
- `src/app/plugin_runtime.cpp:478-484`

**What happens**
- Proves. After the first frame, `autoload()` starts the built-in templater and every enabled autoload script, one helper process each (ADR 0006). The shipped set is 13 scripts plus the templater, so 14 processes before any user script.
- Proves. `autoload()` calls `autoloadPlan()` and then `autoloadScripts()`, which calls `autoloadPlan()` again. Each lists every autoload folder on disk.
- Proves. Every Lua helper runs `require('moonscript').to_lua, require('moonscript.line_tables')` in `install` (`:935`), even for plain `.lua` scripts and the built-in templater. `moonscript.lua` is 188,601 bytes of Lua source.
- Proves. On the first `.moon` load the helper reads the whole MoonScript compiler file again to hash it for the compile cache id (`:117`).
- Proves. `moduleFile` probes `std::filesystem::exists` up to twice per `package.path` entry per `require` (`:897-904`). DependencyControl alone requires about 30 modules at load (`DependencyControl.moon:51-80`). The Toolbox also force-loads every installed DependencyControl module at start (`Toolbox.moon:637-640`).
- Proves. When each script finishes loading, the host reads and hashes the whole script file on the GUI thread (`automation_manager.cpp:121`).
- Proves. `PluginRuntime::refresh` starts every installed plugin with code right away (`plugin_runtime.cpp:483`), each its own helper process with its own LuaJIT state, which runs the plugin's main file.
- How often: once per start, and again for each reload.
- What the user sees (infers): the first seconds after the window shows compete with 14+ process starts and their Lua start-up, most on other cores. Total RSS grows by one LuaJIT state with MoonScript loaded per script and per plugin. On Windows each process start is also slower and may be scanned.

**Evidence**
- Proves: the counts, the eager `require`, the duplicate plan and the eager plugin starts.
- Infers: the per-helper RSS and start CPU. I could not run anything to measure them.

**Impact:** medium. It is after the first frame, so it delays "usable", not "visible". The memory cost stays for the whole session.

**Measure**
- Cold start with the shipped autoload set. Sum RSS (PSS on Linux) of all `hikari-lua-helper` and `hikari-plugin-helper` processes once loaded. Time from `frameSwapped` of the first frame to the last `loaded()` signal.
- Repeat with one plain `.lua` script, MoonScript `require` removed, to isolate its cost.
- `tests/perf` has no start-up benchmark for automation. ADR 0011's performance contract would be the place.

**Fix sketch**
- Local:
  1. Call `autoloadPlan()` once in `autoload()`.
  2. Hash the script file in the helper's load reply or on a worker thread, not on the GUI thread.
  3. Stagger helper starts (a small queue, a few at a time) so the first seconds stay responsive. The load order and results stay the same.
  4. Load MoonScript lazily: install a `package.preload` that runs the current `require` on first use, and call it from `loadMoon` and `moduleFile`'s `.moon` branch.
  5. Hash the compiler once in the host and pass the id with the compile cache directory.
- Plugins: start helpers after the first frame and staggered, not inside `refresh`.
- Byte for byte: items 1 to 3 change only timing. Item 4 changes when `package.loaded.moonscript` appears: a `.lua` script that inspects it at top level would see `nil` until something requires it. Item 5 adds a field to `Load`, so it changes the Lua helper wire. Either keep the hash in the helper or treat it as a Lua protocol change, and the brief keeps that at 1. Plugin start order and the events a plugin sees before its main file runs could change with deferral. Flag both.

**Risk**
- ADR 0006 chose one helper per script and ADR 0022 one per running plugin. A shared helper would save the most memory but needs an owner decision. This finding does not propose it.
- #1640 (DependencyControl screenshots) touches the Toolbox. #1657 and #1665 touch plugin listing and manifests.

**Rust:** no for the Lua helper (LuaJIT parity). Later for the plugin helper (#1311 Q793 step 5).

---

## AUTO-9: Linux and macOS text measuring rebuilds a font and metrics for every text, on the GUI thread

**Where**
- `src/ui/automation_services_qt.cpp:129-245` (`QtTextMeasurePort::measure`, non-Windows branch from `:197`)
- `src/helpers/lua/lua_host_cache.h:42-50` (`beginRun` resets the run's caches), `src/helpers/lua/lua_helper.cpp:2133-2161`, `:2192-2238`

**What happens**
- Proves. On non-Windows, each `measure` call allocates `QImage device(1, 1, …)`, builds a `QFont`, a `QFontInfo` (a font match) and a `QFontMetrics`. Only the point size is cached in `m_points` (`:215-225`).
- Proves. With `\fsp` spacing it measures each `QChar` separately (`:228-232`).
- Proves. The helper's extents cache lives for one run: `beginRun` starts it afresh (`lua_host_cache.h:47-50`), so the template preview (AUTO-5) re-measures every syllable on every preview.
- Proves. In the helper, `text_extents` converts the style table with `luaToLine` for each call (`:2144`), which formats 23 style fields as strings (`:1281-1306`), even on a cache hit.
- How often: per distinct (style, text) per run. The templater batches with `TextExtentsMany`, but the host still measures each text separately.
- What the user sees (infers): karaoke templater runs and previews on Linux and macOS keep the GUI thread busy for each batch. The UI stutters during a run and while typing in the template editor.

**Evidence**
- Proves: the per-call objects and the per-run cache reset.
- Infers: `QFontInfo` and the first `QFontMetrics` for a font are the costly parts (font database match). Windows caches `HFONT`s and does not have this cost.

**Impact:** medium. Karaoke users on Linux and macOS, during runs and previews.

**Measure**
- Run the built-in templater on `tests/fixtures/karaoke/song.ass` scaled to 1000 Lines. Count `HostService::TextExtentsMany` texts and total GUI-thread time inside `QtTextMeasurePort::measure`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: cache a `QFontMetricsF`-equivalent (the `QFont` with resolved point size plus its `QFontMetrics`) keyed by the style fields used (`Fontname`, `Bold`, `Italic`, `Underline`, `StrikeOut`, pixel height). Keep one shared 1×1 `QImage`.
- Keep the helper cache across runs of the same helper, keyed as now, and drop it when the host says fonts changed (the Windows branch already has `g_gdiFontsChanged`).
- Lua behaviour stays byte for byte if the cached metrics come from the same `QFont` settings. Keeping the cache across runs is safe only with a font-change signal. Without it a newly installed font would not be picked up until the helper reloads.

**Risk**
- Attached fonts and fonts installed while running change results. The cross-run cache needs the invalidation above.
- The text-measure code may also be reviewed by the UI or rendering area.

**Rust:** no. It is Qt font code.

---

## AUTO-10: The last macro result stays in memory per script, and the run log is kept twice

**Where**
- `src/backends/lua_script_host.cpp:195`, `:368`, `src/backends/include/hikari/backends/lua_script_host.h:77`, `:147`
- `src/backends/karaoke_preview_runner.cpp:128-130`
- `src/app/automation_shell.cpp:490-501` (`runLogged`), `src/ui/automation_runs.cpp:132-170`, `src/ui/automation_runs.h:25-27`

**What happens**
- Proves. `m_lastResult` holds the decoded `MacroResult`, every Line of the Document as the macro left it plus every undo step. It is reset only when that host sends its next request (`:195`). After `finished` applies it, nothing frees it.
- Proves. `KaraokePreviewRunner::finished` copies `*m_host->lastResult()` into the preview (`:128`), so the preview path holds two copies.
- Proves. `runLogged` appends every log line to `m_log` (up to 4,000,000 characters) and also to `AutomationRuns` (up to `kMaxChars` per run). The same text is held twice in UTF-16.
- How often: one retained result per script that ran at least once in the session.
- What the user sees (infers): RSS grows by about one Document copy per distinct script used, and stays.

**Evidence**
- Proves: the lifetimes.
- Infers: the retained size per script is about the decoded `Σ B_line` plus string overhead, times `K + 1` with undo steps.

**Impact:** medium. Pure memory, grows with the number of scripts used and the Document size.

**Measure**
- heaptrack on a session that opens the 50k-Line file and runs five different bundled macros once each. Compare live heap after each run is applied.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: add `LuaScriptHost::takeResult()` returning the optional by move. `AutomationShell::finished` and `KaraokePreviewRunner::finished` take it instead of reading it. Callers that only need `report` keep a copy of that string.
- Keep the run log in one place. `AutomationRuns` already has it, so derive `m_log` on demand, or cap `m_log` to the tail the card shows.
- Lua behaviour unaffected.

**Risk**
- `api::LuaRun` reports `m_log` (`automation_shell.cpp:1870`). Keep its text identical.
- No card collides.

**Rust:** no.

---

## AUTO-11: The agent panel re-dumps the whole thread on every streamed token

**Where**
- `src/backends/ai_agent.cpp:1320-1342` (`AgentThreads::sessionUpdate`, `agent_message_chunk`)
- `src/app/agent_controller.cpp:298-303`, `:345-397` (`refreshThread`), `:634-670` (`threads`)

**What happens**
- Proves. For each `agent_message_chunk`, the host appends with `items.back()["text"] = stringAt(items.back(), "text") + text;`, which copies the whole answer text so far, then emits `threadChanged`.
- Proves. `threadChanged` emits `threadsChanged`, which rebuilds the `QVariantList` of every thread, with a model lookup per thread, the next time QML reads it. Then `refreshThread` calls `item.dump()` on every item of the open thread and on every open child item (`:363-385`). `AgentItemsModel::update` then compares the dumps to update rows in place.
- How often: per streamed chunk, often a few characters each.
- What the user sees (infers): long threads get slower to stream, and the GUI thread load grows with thread length × answer length. A long answer in a long session stutters.

**Evidence**
- Proves: the per-chunk dump of all items and the string re-concatenation.
- Infers: the cost per chunk is `O(total JSON size of the thread)`, so one answer costs `O(chunks × thread size)`.

**Impact:** medium. It hits every AI agent user in long sessions.

**Measure**
- Replay a recorded session with 200 items and a 20,000-character answer through the fake sidecar in `src/ai-sidecar/test/fixtures`. Measure GUI-thread time per `sessionUpdate` and dropped frames in the agent panel.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. Append in place: `items.back()["text"]` as a mutable `std::string&` and `+= text`.
  2. On a text chunk, update only the last row: `AgentItemsModel` gets `updateLast(std::string dump)`.
  3. Coalesce `threadsChanged` and `threadChanged` to once per frame while streaming.
- Behaviour: the panel shows the same text. The sidecar protocol is unchanged.

**Risk**
- `answerStart` reads `utf16Size` of the old text (`:1336-1337`). Keep the order.
- Overlaps the AI UI area. Flag to it.

**Rust:** no. Qt controller code. The sidecar is TypeScript (ADR 0026).

---

## AUTO-12: JSON-lines peers rescan their whole buffer for each line

**Where**
- `src/backends/program_plugin_link.cpp:315-333` (`onOutput`), `:600-614` (`onErrorOutput`)
- `src/backends/ai_sidecar_host.cpp:326-345` (`readOutput`)
- `src/backends/helper_protocol.cpp:45-53` (`Decoder::feed`)

**What happens**
- Proves. `ProgramPluginLink::onOutput` loops `m_buffer.indexOf('\n')` from position 0 and then `m_buffer.remove(0, end + 1)` for each line. With `L` lines in one read, that is `L` scans and `L` front erases of the remaining buffer, `O(L × buffer)`.
- Proves. A long line that arrives over many reads is rescanned from its start on every read, in both `ProgramPluginLink` and `AiSidecarHost` (`indexOf('\n')` at offset 0 on each call). For a message of size `m` read in chunks of `c`, that is about `m² / (2c)` bytes scanned. The limit is 96 MiB per program-plugin line.
- Proves. `Decoder::feed` only compacts its buffer when every byte was consumed (`:48-51`). If a read always ends inside a frame, the consumed prefix is never dropped while frames keep coming.
- How often: per stdout read of a program plugin, the AI sidecar and every helper.
- What the user sees (infers): a program plugin that exports or imports a large file, or answers with a big JSON, stalls the GUI thread in `memchr` and `memmove`. The sidecar is usually small lines, except tool results.

**Evidence**
- Proves: the scan and erase pattern.
- Infers: realistic stalls start at messages of several MB.

**Impact:** medium for program plugins with big payloads, low for the sidecar.

**Measure**
- Unit-level: feed `ProgramPluginLink::onOutput` a 32 MiB single-line JSON in 64 KiB chunks and 100,000 short lines in one chunk. Time each. The existing `plugin_process` tests have the fixtures to drive it.
- Not covered in `tests/perf`.

**Fix sketch**
- Deeper module, small: one `LineFramer` with `feed(bytes) → lines` that remembers where it stopped scanning and compacts once per feed. Use it in `ProgramPluginLink`, `AiSidecarHost`, and the stderr line splitters. `Decoder::feed` compacts when `m_offset` passes half the buffer.
- Byte for byte: the same lines in the same order. Plugin and sidecar protocols unchanged.

**Risk**
- The 96 MiB check must still fire at the same point.
- `lsp_connection.cpp` and `harper_client.cpp` may have the same pattern. They belong to other areas.

**Rust:** yes for the framing (#1311 Q793 track A step 1 already lists `HKRI`). The line framer could move with it. The QProcess side stays C++.

---

## AUTO-13: `selection.changed` is built for every selection change, even with no subscriber

**Where**
- `src/app/application.cpp:3987` (select path calls `observe`), `src/app/api_host.cpp:134-169` (`observe`)
- `src/api/events.cpp:152-167` (`publish`), `:205-215` (`selectionChanged`)
- `src/api/document_operations.cpp:54-62` (`selectionJson`)

**What happens**
- Proves. Every selection change calls `ApiHost::observe`, which copies each Document's `Selection` and compares it. On a change, `Api::selectionChanged` builds the event by walking `session.document().lines()` (a fresh vector of all Line pointers) and testing each Line against the selection set.
- Proves. `publish` copies the whole `m_subscriptions` vector, including each `std::function` and event list, per event (`:156`). It does this before it knows whether anyone listens to this event.
- Proves. Each subscribed plugin gets `event.data.dump()` (`plugin_runtime.cpp:912-918`).
- How often: per arrow key or click in the grid.
- What the user sees (infers): a small `O(n)` cost per selection change on big files, larger with "select all". With plugins subscribed, one JSON array of all selected ids per plugin per change crosses the pipe.

**Evidence**
- Proves: the unconditional build.
- Infers: small per event but on the most frequent interaction.

**Impact:** low-medium.

**Measure**
- On the 50k-Line file, hold the down arrow for 5 seconds. Count `selectionChanged` calls and their time. Repeat with Ctrl+A, then one arrow key, with one plugin subscribed to `selection.changed`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: `Api::hasListener(name)` checked before building any event. Build `selected` by iterating the selection set and sorting by row, or walk sections once without `lines()`.
- Iterate `m_subscriptions` by index with a generation counter instead of copying.
- Plugin behaviour stays byte for byte: the event JSON is identical. API version stays 1.

**Risk**
- `selected` must stay in Document order. Sorting by row needs the row map.
- No card collides.

**Rust:** later, with the API (#1311 step 6).

---

## AUTO-14: The plugin registry and manifests are read from disk again and again on the GUI thread

**Where**
- `src/plugins/installer.cpp:123-147` (`registry`, `overridden`), `:448-461` (`manifestIn`)
- `src/app/plugin_runtime.cpp:335-345` (`settingsOf`, per plugin launch), `:354-365` (`missingIn`), `:406-434`
- `src/app/plugin_manager.cpp:469-500` (`refresh`), and 13 more `m_installer->registry()` call sites
- `src/app/plugin_files.cpp:212`

**What happens**
- Proves. `Installer::registry()` loads and parses `plugins.json` from disk on every call. `overridden()` does it again. There are 22 call sites in `src/app`.
- Proves. At start, `PluginManager::refresh` reads the registry twice and reads and parses every manifest. `PluginRuntime::refresh` reads the registry and every manifest again, plus the catalog. Each plugin's `load` lambda calls `settingsOf`, which reads the registry once more per plugin.
- Proves. `missingIn` runs for the project view (`application_projects.cpp:337`) and reads the registry each time.
- How often: start-up, every refresh, every plugin launch, each folder-grant lookup, each project-view rebuild.
- What the user sees (infers): with `P` plugins, start-up parses the registry about `P + 4` times and each manifest two or three times on the GUI thread. With a slow or network home folder this is visible.

**Evidence**
- Proves: the re-reads.
- Infers: the registry is small, so the cost is mostly file I/O latency.

**Impact:** low-medium.

**Measure**
- `strace -c -e openat` during start with 20 plugins installed: count opens of `plugins.json` and `hikari-plugin.json`.
- Not covered in `tests/perf`.

**Fix sketch**
- Deeper module: the `Installer` keeps the parsed registry and invalidates it on its own writes (`change`, `edit`, `install`, `uninstall`, `setSetting`, `setGrant`) and when the file's mtime or size changed. Manifests the same, keyed by folder and mtime. Callers keep calling `registry()`.
- Plugin behaviour unchanged. Manifest and registry formats unchanged.

**Risk**
- External edits to `plugins.json` (dev installs) must still be seen. The mtime check covers it.
- Collides with #1665 (minimum HikariSub version in manifests) and #1668 (accounts sync plugins), both of which change how manifests and the registry are read. Do this first or with them.

**Rust:** yes, later. Installer and manifest are #1311 track A step 2. Build the cache into the Rust interface.

---

## AUTO-15: Small per-access costs in the Lua bridge

**Where**
- `src/helpers/lua/lua_helper.cpp:1111-1190` (`lineToLua`), `:1465-1490` (`subsIndex`), `:1228-1249` (`extraOf`)

**What happens**
- Proves. `lineToLua` makes each Line table with `lua_newtable` and then sets 15 to 30 fields, so the table rehashes as it grows.
- Proves. A style Line builds its `raw` with `(k ? "," : "") + s.fields[k]` per field, one temporary string per field.
- Proves. `subsIndex` copies the key to `std::string` for every string lookup (`subs.insert`, `subs.n`), and the templater looks up `append` that way for every generated Line (`kara_templater.cpp:932`).
- Proves. `extraOf` goes through a `std::map` for every Line written back.
- How often: per `subs[i]` read, per method lookup, per Line written.
- What the user sees (infers): a constant-factor tax on every script that walks all Lines. Not visible alone.

**Impact:** low.

**Measure**
- Lua script reading every Line of a 50k-Line Document three times. Helper CPU time.

**Fix sketch**
- `lua_createtable(L, 0, 20)` for dialogue Lines and `(0, 28)` for styles. `raw.reserve` and `+= ','`. Compare the key as `std::string_view` from `lua_tolstring`. Skip the map in `extraOf` when the Lua table is empty.
- Byte for byte: mostly yes. **Presizing the table can change the order `pairs()` visits fields.** A script that serializes a Line table with `pairs` (some do, for debug output or config) could print a different order. Keep `lua_newtable` unless a test over the bundled and third-party fixture scripts shows no order dependence. The other three changes are safe.

**Risk**
- The `pairs` order risk above.

**Rust:** no.

---

## AUTO-16: The AI sidecar host serializes each request twice

**Where**
- `src/backends/ai_sidecar_host.cpp:159-191` (`request`), `:296-303` (`send`), `:363-366`

**What happens**
- Proves. `request` calls `message.dump()` only to measure its size (`:166`), keeps the `Json`, and `send` dumps it again (`:300`).
- Proves. Each notification copies its params `Json` before calling the handler (`:366`).
- How often: per request and per notification. Translation runs send whole episodes as params.
- What the user sees (infers): extra GUI-thread time proportional to request size. Small for chat, larger for translation of a full file.

**Impact:** low.

**Measure**
- Start an AI translation of a 2,000-Line file with the fake provider. Time `AiSidecarHost::request` per call.

**Fix sketch**
- Keep the dumped text from `:166` in `m_queuedMessages` instead of the `Json`, and write it. Pass params by `const Json&` to the handler.
- Sidecar wire unchanged byte for byte.

**Risk:** none known.

**Rust:** no.

---

## AUTO-17: Unloading or quitting waits for helpers one at a time

**Where**
- `src/backends/helper_host.cpp:28-39` (`~HelperHost`), `:201-212` (`stop`)
- `src/backends/automation_manager.cpp:183-192` (`unload`), `:300-316` (`shutdown`)

**What happens**
- Proves. Destroying a `HelperHost` closes stdin and then `waitForFinished(2000)`, then kills and waits up to 2 s more. Unloading a script destroys its host on the GUI thread.
- Proves. At quit, every remaining host is destroyed in turn.
- How often: per unload, per project change that unloads project scripts (`automation_shell.cpp:721-724`), and at quit.
- What the user sees (infers): usually a few milliseconds per helper. A helper stuck in a Lua loop that doesn't read stdin holds the GUI thread up to 4 s per helper.

**Impact:** low.

**Measure**
- Quit with 30 scripts loaded. Time from the quit command to process exit.

**Fix sketch**
- Close every helper's stdin first, then wait for all together with one deadline. Or move the wait to a detached reaper.
- Lua behaviour unaffected.

**Risk:** the "no automatic termination before 5 s at quit" rule of ADR 0006's addendum applies to running macros. Keep `shutdown`'s deadline.

**Rust:** no.

---

## AUTO-18: Script dialogs filter long drop-downs in a binding

**Where**
- `src/ui/ScriptDialogControls.qml:636-665`

**What happens**
- Proves. `matches` lower-cases every item on each filter change, and `currentIndex` uses `spec.items.indexOf`.
- How often: per keystroke in a drop-down filter. Scripts sometimes list every font or style.
- What the user sees (infers): typing lag only with thousands of items.

**Impact:** low.

**Measure:** a dialog with a 5,000-item drop-down; type a filter; QML profiler.

**Fix sketch:** lower-case the items once per `spec`. Lua behaviour unaffected; the value read back is unchanged.

**Risk:** collides with #1642 (the drop-down is buggy). Do it inside that card.

**Rust:** no.

---

## Design: shallow modules whose cost spreads, and deeper ones that would hold the fix

### Macro wire (fixes AUTO-1, AUTO-2, AUTO-5)

Today `MacroSnapshot` plus `macroSnapshotOf` plus `encodeSnapshot` is a shallow module. Its interface is almost as big as its implementation: every caller builds the whole value, then encodes it. Eight call sites pay the full cost each: `AutomationShell::run`, `startChecks`, `startStep`, `finished`, `KaraokePreviewRunner`, `TemplateEditorController` (two), `export_steps.cpp:375`, `karaoke_operations.cpp:421`.

Proposed interface, in `application`, behind a seam the backends adapter uses:

```cpp
class MacroWire {
public:
    // Protocol-1 bytes of the info, style and dialogue lists, built once per Document content.
    std::shared_ptr<const std::vector<std::byte>> lists(const EditSession &session);
    // revision + lists + selected + active + canModify, exactly as encodeSnapshot writes it.
    std::vector<std::byte> snapshot(const EditSession &session, bool canModify);
    // The header lists only, for previews and the script resolution step.
    MacroHeader header(const core::Document &doc);
};
```

What moves behind it: the `rebuilt` rule (from marker flags, not serialization), the per-`ContentId` cache, header-only reads, and lazy `raw` on decode. `LuaScriptHost::send` takes bytes instead of a `MacroSnapshot` (the adapter). `applyMacroResult` keeps a decoded `MacroSnapshot` only for the ids and fields it compares.

Leverage: one change speeds every macro, check, filter, preview and export step. Locality: the byte-format rules live in one place, next to the golden test. The wire stays protocol 1.

### Staged subtitles (fixes AUTO-3, AUTO-4, part of AUTO-2)

The helper's `Staged` struct is a bag of public vectors that ten Lua C functions edit directly. Every function repeats the index arithmetic across `info`, `styles` and `dialogues`.

Proposed interface, helper-only:

```cpp
class StagedSubtitles {
public:
    int size() const;
    Entry get(int index) const;          // for lineToLua
    void set(int index, Entry);          // keeps id, generatedFrom, raw as today
    void insert(int at, Entry);          // clamped as today
    void erase(std::vector<int> sorted); // one pass
    void undoPoint(std::string description); // lazy, copy on next write
    MacroResult take();                  // the steps and the final lists
};
```

What moves behind it: pointer storage, one-pass deletes, copy-on-write undo steps, and a const shared base for checks. `hikari::lua_helper::staged()` becomes a read accessor on it. Lua sees the same values.

### API line pages (part of AUTO-7)

`linesList` is shallow: each page rebuilds `lines()`, every `Json` Line, and the caller dumps it. A module keyed by `(document, revision, fields)` could keep the dumped page text and hand it to `envelope`. The seam is between `Api::call` and `PluginRuntime::serve`: a reply that is already text skips the `Json` round trip. Reply bytes must stay identical.

### Installer cache (AUTO-14)

`Installer` already is the right module. Its `registry()` is just shallow: it re-reads on every call. Adding the cache inside it gives all 22 callers the fix with no interface change.

### Line framer (AUTO-12)

Three classes repeat the same newline splitting with the same quadratic shape. One `LineFramer` module with `feed` and a line callback concentrates the fix.

---

## Area map

| Module | Files read | Notes |
|---|---|---|
| Lua helper `src/helpers/lua` | 19 files, about 10.0k lines | `lua_helper.cpp` and `kara_templater.cpp` read in their hot paths; LPeg, luabins (vendored C) skimmed |
| Lua host, backends side | `lua_protocol`, `lua_script_host`, `automation_manager`, `karaoke_preview_runner`, `lua_node_helper` (skimmed), `helper_host`, `helper_protocol`, `helper_endpoint` | 9 files |
| Macro application layer | `macro_transaction`, `macro_validation`, `template_preview`, `dependency_control`, `automation_services`, `automation_registry` | 6 of the 12 `src/application` automation files read; the rest skimmed by name |
| Automation shell and UI | `automation_shell.cpp`, `automation_services_qt.cpp`, `automation_runs.cpp`, `script_dialog_memory.cpp`, `ScriptDialogControls.qml` (drop-down), `QuickOpen.qml`, `Main.qml` automation menu | 23 UI files by name, 7 read |
| Shipped scripts `Automation/automation` | 13 autoload scripts, 217 include files | `set_undo_point` and `subs` use counted; DependencyControl entry and Toolbox start read; `moonscript.lua` parser entry read |
| Plugin helper `src/helpers/plugin` | 10 files, about 2.1k lines | `plugin_state.cpp` JSON bridge, `plugin_helper.cpp`, `document.lua` read |
| Plugin host | `plugin_process`, `plugin_protocol`, `program_process`, `program_plugin_link`, `sandbox_windows`, `sandbox_linux` (skimmed) | 6 files |
| Plugin app layer `src/app/plugin_*` | 16 files, about 7.2k lines | `plugin_runtime`, `plugin_manager`, `plugin_marketplace`, `plugin_secrets`, `plugin_files` read in part |
| `src/plugins` | 29 files, about 5.1k lines | `installer.cpp` read in part; `marketplace`, `archive`, `manifest` skimmed |
| Hikari API `src/api` | 46 files, about 10.8k lines | `api.cpp`, `schema.cpp`, `events.cpp`, `document_operations.cpp` read in part |
| `src/json` | 2 files | header read |
| AI sidecar IPC | `ai_sidecar_host.cpp`, `ai_agent.cpp` (session updates), `agent_controller.cpp` (thread refresh), `src/ai-sidecar/src/rpc.ts` | 4 read; 57 sidecar source files, about 10.5k lines, not read beyond `rpc.ts` and the notify call sites |

## Only skimmed

- `src/helpers/lua/AutomationLPeg.c`, `Thirdparty/luabins` (vendored, preloaded lazily, no finding).
- `src/backends/lua_node_helper.cpp` and `src/helpers/lua/lua_nodes.cpp` (node effects Lua nodes; the node area should cover them).
- `src/helpers/lua/karaskel_tables.cpp`, `shape_tables.cpp`, `util_impl.cpp`.
- `src/backends/sandbox_linux.cpp`. `sandbox_windows.cpp` was read for `grant` only; it already skips rewriting an ACL that covers the access (`:88-122`).
- `src/plugins/marketplace.cpp`, `archive.cpp`, `manifest.cpp`, `package.cpp`; `src/app/plugin_marketplace.cpp` media cache (bounded by `kMaxMediaCacheBytes`, no finding).
- `src/backends/ai_*` other than the host and agent session code; `src/ai-sidecar/src` other than `rpc.ts`.
- `src/app/plugin_ui.cpp`, `plugin_popups.cpp`, `plugin_qml_panels.cpp` (panel UI belongs with #1657).
- DependencyControl's `Updater` and `FeedManager` (behaviour is fixed by compatibility; start cost is counted in AUTO-8).

## Top 5

1. AUTO-1: every macro run converts and copies the whole Document about five times, mostly on the GUI thread.
2. AUTO-2: opening the Automation menu or the palette snapshots the whole Document every time, re-sends it per checkable script, and flushes the JIT.
3. AUTO-3: `subs.insert` and `subs.delete` move whole Line structs, quadratic for scripts that edit in place.
4. AUTO-5: the template editor preview serializes every Line every 150 ms while typing, then drops them.
5. AUTO-7: a plugin edit reads the whole Document through JSON with about eight full passes.

## Rust verdict for the area

- **Lua helper, templater, karaskel, LPeg, luabins:** no. ADR 0006 and the earlier audit hold today: LuaJIT parity, Lua errors unwinding through native frames, and Boost.Regex and ICU behaviour make the risk high and the gain low. The code has not changed shape since 2026-11-18 (`kara_templater.cpp` 2,207 lines then 2,202).
- **Lua wire codec (`lua_protocol`):** later. Good byte-oracle candidate, but fix the C++ first (AUTO-1). Move it with the Lua helper at #1311 track A step 5.
- **`HKRI` framing and a line framer:** yes. It is #1311's pilot. Fold AUTO-12's compaction fix into the port.
- **`src/json` and the schema validator:** yes for JSON (track A step 1), with a byte oracle on `dump` because member order and number text are part of API 1. The validator moves with the API.
- **Plugin package, manifest, installer, marketplace, archive:** yes (track A step 2), for safety more than speed. Design the registry cache (AUTO-14) into the Rust interface.
- **Plugin helper:** later (step 5). Its cost is the LuaJIT C API bridge.
- **Plugin host, program link, sidecar host, automation shell, agent controller:** no. They are QObject and QProcess code; track B if ever.
- **AI sidecar:** not C++ (TypeScript on Bun, ADR 0026). Out of scope.

#1311 is now a Future card with no milestone (owner, 2026-12-01). The Q775–Q797 decisions still stand. None of the findings above needs Rust to fix.

## Fixes that keep API, plugin and Lua behaviour byte for byte

All fixes in AUTO-1 to AUTO-7 and AUTO-9 to AUTO-18 keep Lua-visible values, plugin-visible JSON and the API 1 reply bytes unchanged, with these flagged exceptions:
- AUTO-8 lazy MoonScript changes when `package.loaded.moonscript` exists; passing the compiler hash in `Load` changes the Lua helper wire.
- AUTO-8 deferred plugin starts change which early events a plugin sees.
- AUTO-9 cross-run extents cache needs font-change invalidation, or results can go stale.
- AUTO-15 table presizing can change `pairs()` order.
- AUTO-2 dropping the JIT flush needs a check that the time budget still fires.
