# API: the plugin API and the operations behind it, performance and memory audit

Source: origin/main at c0a3032e0, read-only. Card #1671.

Scope: the 48 files in `gaps/API.txt`. These are the `src/api/*_operations.cpp` handlers, `base64`, `folder_skills`, `skill_*`, `reference_*`, `src/plugins` (conditions, manifest_text, project_plugins, qml_imports), `src/app/plugin_*` (content, nodes, panel API, themes), the plugin QML hosts, and the Lua and plugin helper internal headers. I followed calls out of these files into their host ports (`ApiHost`, `AiPlugins`, `PluginRuntime`, `PluginUi`, `ui::theme`) where the cost lands.

AUTO.md already covers the Lua host, the wire protocol, AUTO-7 (a `hikari.document.edit` reads the whole Document through JSON), AUTO-13 (`selection.changed` built with no subscriber), AUTO-14 (registry and manifests re-read) and the plugin start-up order. I don't repeat them. Where a finding here extends one, it says so.

Words are used as in `CONTEXT.md` (Document, Line, plugin, macro) and in the codebase-design vocabulary (module, interface, depth, seam, adapter, leverage, locality).

No timings below are measured. "Proves" is what the cited code shows. "Infers" is my reading of what follows. Where a size depends on input, the formula is given. `n` is the number of Lines in the Document.

The IDs follow the order I audited, not strict impact order. The rank, most user-visible first:

| Rank | ID | Impact | One line |
|---|---|---|---|
| 1 | API-1 | high | `findLine` copies every Line pointer per id; `marks.set` is `O(k × n)` |
| 2 | API-5 | medium-high | plugin sync resets the palette once per plugin theme, on every plugin setting change |
| 3 | API-4 | medium-high | drawing one Line copies the whole Document, up to 100 times per `typeset.apply` |
| 4 | API-2 | medium-high | `problems.list` with `lines` is quadratic and copies all held problems |
| 5 | API-15 | medium | a panel re-render rebuilds every widget; lists reset rows and scroll |
| 6 | API-14 | medium | plugin node code is re-read and leaked on every plugin sync |
| 7 | API-3 | medium | `commands.list` makes about 490 QML JS calls, each building a 152-entry object |
| 8 | API-8 | low-medium | every selection-count change re-evaluates every plugin menu entry's `when` |
| 9 | API-9 | low-medium | events dumped once per subscriber; `document.changed` copies the undo history |
| 10 | API-10 | low-medium | big binary replies copied about six times; byte-at-a-time base64 |
| 11 | API-7 | low-medium | QML panel load re-scans the whole plugin folder and recompiles |
| 12 | API-16 | low-medium | unthrottled job progress rebuilds the job list per call |
| 13 | API-11 | low-medium | file grants grow all session and are copied per API call |
| 14 | API-6 | low-medium | catalog and skill reads allocate and zero-fill 1 MiB / 256 KiB |
| 15 | API-12 | low | settings, plugins and macros lists rebuilt per id |
| 16 | API-13 | low | skills re-listed from disk per read |
| 17 | API-17 | low | a dock and body per named plugin panel at start |

---

## API-1: Finding a Line by id copies every Line pointer, once per id; `marks.set` makes it quadratic

**Where**
- `src/api/media_operations.cpp:110-116` (`findLine`, shared by the API)
- `src/core/ass_load.cpp:19-27` (`Document::lines()`)
- `src/api/marks_operations.cpp:50-57` (`marksSet`), `:84-88` (`marksList`)
- `src/api/typeset_operations.cpp:280-291` (`linesOf`), `:221-231` (`Sandbox::changed`), `:114`, `:154`, `:182`, `:214`, `:500`
- `src/api/media_operations.cpp:151`, `:208`, `:254`
- Same pattern outside my file list: `src/api/write_operations.cpp:206-211`, `src/api/karaoke_operations.cpp` (2 calls).

**What happens**
- Proves. `findLine` is `for (const core::LineRecord *line : document.lines()) if (line->id.value == id.value) return line;`. `Document::lines()` builds a fresh `std::vector<const LineRecord *>` of every Line in every section each time. So one lookup allocates `8n` bytes and scans up to `n`.
- Proves. `marksSet` calls `findLine` once per mark. The schema allows up to 20,000 marks (`marks_operations.cpp:59`, "at most 20000 Lines"). `marksList` calls it once per held mark.
- Proves. `typeset.shift` and `typeset.hydra` call `linesOf`, which runs `findLine` per id (up to 1,000, `typeset_operations.cpp:691`, `:701`) and then `std::find` over the ids already kept. `Sandbox::changed` calls `findLine` twice per Line, once on the original Document and once on the sandbox copy.
- Proves. The `problems.*` operations in the same folder already do it right: `indexLines` builds one `absl::flat_hash_map` per call (`problem_operations.cpp:57-63`).
- How often: per `marks.set`, `marks.list`, `typeset.*`, `video.frame` with `line`, `video.ink_bounds`, and every `document.apply` edit that names a Line.
- What the user sees (infers): a plugin that marks rows from a check (a QC or lint plugin, the way #1459's Vale plugin would) freezes the GUI thread. With 20,000 marks on a 50k-Line Document, one call builds 20,000 vectors of 50,000 pointers: about 8 GB of allocation churn and up to 10⁹ pointer comparisons.

**Evidence**
- Proves: the per-call `lines()` and the per-id loop.
- Infers: the allocation total is `k × 8n` bytes for `k` ids. Real time depends on the allocator, but the shape is `O(k × n)`.

**Impact:** high. It is quadratic on a documented API limit and runs on the GUI thread. It also costs every single-Line API call `O(n)`.

**Measure**
- Qt-free bench next to `tests/perf/core_perf.cpp`: `generateScript(50'000)` into an `EditSession`, then `Api::call("marks.set", 20,000 marks)` through a fake `MarkHost`. Time and heaptrack the allocation count.
- Also `typeset.shift` with 1,000 ids on the same Document.
- Not covered in `tests/perf`.

**Fix sketch**
- Local: a `LineLookup` built once per call (id → `const LineRecord *`, plus the row if needed), as `problem_operations.cpp` does. Use it in `marksSet`, `marksList`, `linesOf`, `Sandbox::changed` and `write_operations.cpp`.
- Deeper, see "Line index" in the Design section: `core::Document` (or `EditSession`) keeps an id-to-position index that is valid for its current content. `findLine` becomes `O(1)` for every caller with no interface change.
- Plugin behaviour stays byte for byte. Error order stays the same if the loop still stops at the first missing id. API version stays 1.

**Risk**
- `linesOf` keeps the first-seen order and drops duplicates. Keep that.
- A Document-level index touches the CORE area. Flag it there. #1664 (big files load in the background) changes Document ownership, so coordinate.

**Rust:** later. It goes with the Document (#1311 track A step 6).

---

## API-2: `problems.list` with a `lines` filter is quadratic, and every call copies all held problems

**Where**
- `src/api/problem_operations.cpp:315-363` (`problemsList`), `:220-235` (`qcProblems`)
- `src/application/problems.cpp:153` (`Problems::of` returns `std::vector<HeldProblem>` by value)

**What happens**
- Proves. The filter is `!only || (line && std::ranges::contains(*only, line->value))` with `only` a `std::vector`. The schema allows 20,000 `lines` and a plugin may hold 20,000 problems per Document. That is up to 4 × 10⁸ comparisons per call.
- Proves. One call walks `document.lines()` three times: `indexLines` (`:321`), the `rows` map (`:323-324`), and `qcProblems` (`:222`). It builds two hash maps of `n` entries.
- Proves. `context.host.problems->of(t->id)` returns every held problem of every source by value. Each copy includes `against` (the whole field text at set time), the message, the code and every fix with its edits.
- Proves. Then `current(held, lines)` compares each problem's `against` with the Line's field, a full string compare per problem.
- How often: per `problems.list` call. A lint plugin or the AI can call it after each change.
- What the user sees (infers): a short stall per call on big files. A long stall when a caller passes a large `lines` list.

**Evidence**
- Proves: the vector `contains`, the three walks and the by-value copy.
- Infers: the copy is about `Σ(|against| + |message| + fixes)` per call, up to 20,000 problems per source.

**Impact:** medium-high. It is quadratic on a documented limit. #1459 (Vale through problems) will make this a hot path.

**Measure**
- On a 50k-Line Document, set 20,000 problems from one fake plugin, then call `problems.list` with 20,000 `lines`. Time the call and count allocations.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. Put `only` in an `absl::flat_hash_set`.
  2. Build `lines` and `rows` in one walk, as one map of id → (record, row).
  3. Add a visitor or a `const` span to `Problems` (for example `forEach(document, fn)`) so `problemsList` doesn't copy.
  4. Reuse the same map in `qcProblems` through `application::qcNoteLine`.
- Plugin behaviour stays byte for byte: same order (stable sort by row, then `from`), same JSON. API version stays 1.

**Risk**
- `rows.at(...)` throws if a held problem's Line was removed without `refresh`. Today `current` filters first. Keep that order.
- Collides with #1459. Do it before or with that card.

**Rust:** later, with the API (step 6).

---

## API-3: `commands.list` calls into QML JavaScript about 490 times, and each call builds a 152-entry object

**Where**
- `src/api/application_operations.cpp:38-108` (`commandsList`)
- `src/app/api_host.cpp:172-186` (`ApiHost::state`)
- `src/ui/Main.qml:11944-11959` (`apiCommand`), `:12265-12373` (`globalActions`)
- `src/application/hotkeys.cpp:16-513` (`kActions`, 493 symbols)
- `src/app/ai_plugins.cpp:125-155` (`AiPlugins::plugins`)

**What happens**
- Proves. `commandsList` loops over every `hotkeyActions()` entry. For each one that passes the window and query filters it calls `context.host.commands->state(action.symbol)`.
- Proves. `ApiHost::state` copies the `QJSValue` handler and calls it: `QJSValue(m_commandHandler).call({QJSValue(qs(command)), QJSValue(false)})`. Then it reads two properties and calls `m_wiring.keys(command)`.
- Proves. In QML, `apiCommand` starts with `root.globalActions()[symbol]`. `globalActions()` is an object literal with about 152 `Action` references, built anew on every call.
- Proves. Per action, the C++ side also makes `hotkeyName(action.id)`, a lower-case copy of the window name, and, with a query, lower-case copies of the symbol and name.
- Proves. Plugin commands come from `AiPlugins::plugins()`. It builds `manager->plugins()` (a `QVariantList` of large `QVariantMap` rows) and `runtime->commands()`, then for each plugin loops over every command row with `toMap()` copies and calls `disabledReason` per command. That is `O(plugins × commands)`.
- How often: per `commands.list` call. The AI agent uses it to find commands. Plugins can call it too.
- What the user sees (infers): a GUI-thread stall per call. About 490 JS calls, each allocating a 152-property object and a result object, plus garbage for the collector.

**Evidence**
- Proves: the loop, the JS call per action and the object literal per JS call.
- Infers: the 493 count is the number of symbol strings in `kActions` (`hotkeys.cpp:16-513`). Retired and unnamed ones are skipped, so slightly fewer reach `state`.

**Impact:** medium. It is per call, not per frame, but the cost has a large constant and lands on the GUI thread while the AI waits.

**Measure**
- QML profiler with the app open: run the AI tool `commands.list` with no filter. Count `apiCommand` calls and the JS time. Or time `Api::call("commands.list")` from `plugin_test_harness`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. In QML, build the `globalActions` map once (a `readonly property var`, rebuilt only when the actions change).
  2. Add a batch call: `ApiHost::states(std::span<std::string_view>)` that makes one JS call and returns every state. `commandsList` asks for all the symbols that passed the filters at once.
  3. `AiPlugins::plugins()`: group `runtime->commands()` by plugin once (one pass) instead of per plugin.
- Plugin and AI behaviour stays byte for byte: the same entries in the same order. API version stays 1.

**Risk**
- `apiCommand` returns `enabled: true` for symbols QML doesn't map. A batch call must keep that default.
- QML-side change; it may overlap the SHELL area's work on `Main.qml`.

**Rust:** no. QML and Qt glue.

---

## API-4: Drawing one Line for the API copies the whole Document, re-encodes it and re-reads it in libass, per Line

**Where**
- `src/application/document_overlay.cpp:13-37` (`DocumentOverlay::render`, `withOnlyLine`)
- `src/app/api_host.cpp:319-338` (`ApiHost::render`)
- `src/api/media_operations.cpp:177-187` (`drawLines`), `:189-241` (`videoFrame`), `:243-262` (`inkBounds`)
- `src/api/typeset_operations.cpp:496-526` (`check`), `:542-595` (`checkOperation`, `apply`)
- `src/backends/libass_renderer.cpp:192-233` (`prepare`)

**What happens**
- Proves. `withOnlyLine` copies the whole `core::Document` (`core::Document only = document;`) and then removes every other Line.
- Proves. `DocumentOverlay::render` always calls `m_encode(document)` to build the ASS bytes. Then it compares the result with the last script (`*m_script != script`). When the Line changes, it calls `m_renderer.prepare`, which runs `ass_read_memory` on the new script.
- Proves. `typeset.apply` runs `check` for every item (up to 100, `typeset_operations.cpp:734`). Each one makes a Document copy, an encode, a libass read and a render at the full video size (`size->width × size->height`). Then `inkBounds` scans the whole overlay for alpha (`document_overlay.cpp:39-68`).
- Proves. `video.ink_bounds` without `line` encodes the whole Document per call even if nothing changed. The compare skips `prepare` but not the encode.
- How often: per `video.frame` with `line`, per `video.ink_bounds`, per `typeset.check`, and 100 times per `typeset.apply`.
- What the user sees (infers): the AI typesetting loop (check, then apply) stalls the GUI thread for `100 × (copy n Lines + encode n Lines' header + libass parse + full-frame render + full-frame scan)`. The copy is the whole Document even though one Line is drawn.

**Evidence**
- Proves: the copy, the encode on every call and the per-item loop.
- Infers: with one Line left, the encode and libass parse are small. The cost that grows with the Document is the copy in `withOnlyLine`, `O(n)` per item. The full-frame overlay is `4 × W × H` bytes per item, 8.3 MB at 1080p.

**Impact:** medium-high. It is the AI typesetting path (`typeset.apply` checks before it writes) and it repeats per Line.

**Measure**
- 50k-Line Document, 1080p video. Call `typeset.apply` with 100 Lines through `plugin_test_harness` or the AI fake provider. Time per item and heaptrack the peak.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. `withOnlyLine`: build a new Document from the header sections (Script Info, styles, attachments) plus the one Line, without copying the other Lines.
  2. Better: encode the header once per `typeset.apply`, and append each Line's event row. The encoder already has a Document-level form; a header-plus-one-Line form keeps the bytes identical.
  3. Let `inkBounds` use the renderer's `overlay.bounds` (already used to clip the scan) and render only the target's bounds when the backend allows it.
- Plugin behaviour stays byte for byte: the same frame, the same `bounds` and the same `checks`.

**Risk**
- The ASS bytes sent to libass must stay identical, or ink can move by a pixel. A byte-oracle test over the karaoke and typesetting fixtures covers it.
- Overlaps the VIDEO area (renderer) and #1664.

**Rust:** later. The ASS writer is #1311 track A ("reader and writer move first"). A Rust writer with a byte oracle could produce the header-plus-one-Line bytes.

---

## API-5: Plugin theme sync resets the application palette once per plugin theme, on every plugin change

**Where**
- `src/app/plugin_themes.cpp:76-106` (`syncPluginThemes`), `:46-61` (`addPluginIcons`)
- `src/app/plugin_runtime.cpp:385-500` (`PluginRuntime::sync`), `:367-383` (`projectsChanged`)
- `src/app/application.cpp:1036` (`pluginsChanged` → `sync`)
- `src/app/plugin_manager.cpp:469-536` (`refresh` emits `pluginsChanged`), `:710-725` (`setSetting` calls `refresh`)
- `src/ui/theme.cpp:691-701` (`install`), `:715-724` (`uninstall`), `:520-556` (`Hub::refresh`)

**What happens**
- Proves. `PluginManager::refresh` ends with `emit pluginsChanged()`. It runs on install, uninstall, enable, roll back, reload, language change, and on every plugin setting the user keeps in Settings (`setSetting`, `:723`).
- Proves. `pluginsChanged` is connected to `PluginRuntime::sync`. `sync` reads the registry and every manifest again (AUTO-14). For each shown plugin it also calls `addPluginIcons`, which tries to open one SVG per icon role per icon theme (`for (const QString &role : ui::icons::roles())`), and `pluginThemesOf`.
- Proves. `syncPluginThemes` reads and parses every shown plugin theme's JSON (`themes::load`), then calls `ui::theme::install` for each, whether or not it changed.
- Proves. `install` sets `Hub::get().themeListChanged = true` and calls `Hub::refresh()`. In `refresh`, `same` is false whenever `themeListChanged` is set. So it calls `QGuiApplication::setPalette(...)` and `emit changed()` once per installed plugin theme.
- Proves. Icon themes are deduplicated (`installTheme` returns early when nothing changed, `icon_theme.cpp:109`). Colour themes are not.
- How often: once per plugin theme per `sync`. With `T` plugin themes shown, one plugin setting change causes `T` palette changes and `T` theme `changed` signals.
- What the user sees (infers): with theme plugins installed, changing any plugin setting, toggling a plugin or switching windows between Projects makes the whole UI restyle `T` times in a row. Each `setPalette` sends a palette-change event to every window, and every QML binding on theme colours re-evaluates.

**Evidence**
- Proves: the chain from `setSetting` to `install` to `setPalette`.
- Infers: the visible cost depends on how many theme bindings the UI has. It is the same cost as switching themes, multiplied by `T`.
- Infers: the SVG probes are `roles() × icon themes` failed or successful `open` calls per sync. `src/ui/icons` holds 540 files; the role count is a little lower.

**Impact:** medium-high for users with theme plugins (the official theme plugins and the marketplace make this common). It is a UI-wide restyle on unrelated actions.

**Measure**
- Install three theme plugins. In Settings, change one plugin's boolean setting. Count `Hub::changed` emissions and `ApplicationPaletteChange` events, and take a QML profiler trace of the frame.
- `strace -c -e openat` across the same action for the SVG probes.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. `ui::theme::install`: return early when an entry with the same id and equal content exists, as `installTheme` does for icons.
  2. Batch: `syncPluginThemes` sets the list, then calls `Hub::refresh()` once at the end.
  3. Skip `themes::load` when the theme file's mtime and size match the last load (cache in `PluginRuntime`).
  4. `addPluginIcons`: list the theme folder once and pick the role files that exist, instead of one `open` per role.
- Deeper: a "Plugin contributions" module (Design section) that diffs the old and new contribution sets and applies only what changed.
- Plugin behaviour unchanged. Theme files and the theme list are the same.

**Risk**
- `themeListChanged` also tells the Settings theme picker to rebuild. Keep the signal when the list really changed.
- Collides with #1657 (plugins to the right-sidebar panel, beta.8) only in QML.

**Rust:** no. Qt palette code. `themes::load` (JSON) could move with `src/json` later.

---

## API-6: Each catalog and skill read allocates and zero-fills its maximum size

**Where**
- `src/plugins/manifest_text.cpp:182-196` (`catalogIn`, `std::string text(kMaxCatalogBytes + 1, '\0')`, 1 MiB + 1)
- `src/plugins/manifest_text.cpp:146-152` (`localizeIn` reads two catalog sets), `src/plugins/text.cpp:9-21` (up to three files per set)
- `src/plugins/installer.cpp:459` (`installedManifest` calls `localizeIn`)
- `src/api/folder_skills.cpp:169-183` (`FolderSkills::read`, `std::string bytes(atMost, '\0')`)

**What happens**
- Proves. `catalogIn` makes a 1 MiB + 1 byte string filled with zeros for each catalog file it opens, then shrinks it to the bytes read. `localizeIn` calls `catalogIn` for the locale and for English, so up to five reads (`en`, the language, the locale; then `en` again).
- Proves. `installedManifest` calls `localizeIn`. AUTO-14 counted 22 `registry()` call sites and two or three manifest reads per plugin at start; each manifest read now also costs up to 5 MiB of zeroed allocation.
- Proves. `FolderSkills::read` does the same with `atMost`. `SkillTiers::read` first calls `offers` (reads SKILL.md with 256 KiB + 1), then `read`, and `skills.read` passes 256 KiB + 1.
- How often: per manifest read (start, every `sync`, see API-5), per `skills.list`/`skills.read`.
- What the user sees (infers): extra memory traffic and page faults on the GUI thread. A small cost alone, but `sync` multiplies it by the number of plugins.

**Impact:** low-medium. It is wasted work on a path that runs often.

**Measure**
- heaptrack on start with 20 plugins that each ship `i18n/`: count allocations of exactly 1,048,577 bytes.

**Fix sketch**
- Local: read with the file size. Use `std::filesystem::file_size` (or `seekg`/`tellg`), refuse above the limit, and allocate only that. Or read in 64 KiB chunks up to the limit.
- Behaviour unchanged: the same limit and the same text.

**Risk:** none known. The "larger than the limit" checks must still see `limit + 1` bytes.

**Rust:** yes, with the manifest and installer port (track A step 2). The catalog merge is Qt-free JSON.

---

## API-7: Plugin panels re-scan and re-tokenize every QML file of the plugin on every load, and each load compiles from scratch

**Where**
- `src/app/plugin_qml_panels.cpp:55-71` (`importProblem`), `:196-292` (`loadQml`)
- `src/plugins/qml_imports.cpp:24-62` (`tokenise`), `:183-188`

**What happens**
- Proves. `loadQml` calls `importProblem(root)` every time. It walks the plugin folder with `QDirIterator(..., QDirIterator::Subdirectories)`, reads every `.qml`, `.js` and `.mjs` file, and tokenizes it. Each token is a `std::string`.
- Proves. The package is already checked at install (`plugins/package.cpp:30-33`). The load-time check repeats it.
- Proves. The component URL gets a fresh query each load: `url.setQuery(QStringLiteral("v=%1.%2").arg(...).arg(++m_loads))`. The QML engine treats it as a new type, so it compiles the file again. The load is `QQmlComponent::PreferSynchronous` on the GUI thread.
- Proves. `loadQml` runs when a panel host is set (`setQmlHost`), when the panel is shown, on `loadAgain`, and again after the item is destroyed (queued `loadQml`).
- How often: per panel show or re-dock, per reload, per plugin restart.
- What the user sees (infers): opening or re-docking a plugin panel stalls in proportion to the size of the plugin's whole folder, not just its panel files. A plugin with bundled JS libraries pays for all of them.

**Impact:** low-medium. Only Full trust plugins ship QML panels, but each open is synchronous.

**Measure**
- A Full trust test plugin with a 200 KB `.js` library and a small panel. Time `loadQml` per open, and count files read (`strace -e openat`).

**Fix sketch**
- Local: cache the import result per plugin root, keyed by the plugin version and the newest mtime of its QML sources. Recheck only when the plugin reloads or its files change (dev installs already have a watcher in `PluginManager`).
- Bump the `v=` counter only when the files changed. Otherwise reuse the compiled type.
- Plugin-visible behaviour: a panel that relies on a fresh QML instance state on every re-dock still gets one (a new object is created). A panel whose files changed on disk without a reload would keep the old compiled code until reload. **Decision for the owner:** today any re-dock picks up edited files; with the cache only a reload or a watched change does.

**Risk**
- `trimComponentCache` after destroy (`:276-277`) exists because old types pile up. Reusing the URL makes that cheaper too.
- Collides with #1657 (plugins panel) and #1666 (plugin panel icons) only in UI.

**Rust:** yes for the import checker. It is Qt-free, parses untrusted text and returns a byte-comparable answer (track A step 2, with the package checks). The QML loading stays C++.

---

## API-8: `when` conditions re-evaluate every plugin menu entry on every selection-count change

**Where**
- `src/ui/Main.qml:577-585` (`pluginConditions`, `onPluginConditionsChanged`)
- `src/app/plugin_runtime.cpp:1241-1278` (`setConditions`, `disabledReason`)
- `src/plugins/conditions.cpp:28-36` (`failingCondition`)
- `src/ui/PluginMenuEntries.qml:28-35`, `src/ui/Main.qml:4721-4724`

**What happens**
- Proves. `pluginConditions` is a JS object literal bound to `root.shell.selectedCount`, `root.editor.text` (a regex test on the whole Line text) and four booleans. Any change makes a new object, so `onPluginConditionsChanged` fires and calls `setConditions`.
- Proves. `setConditions` copies the `QVariantMap` into `ConditionFacts` and compares field by field, including `selectedLines` as an exact count. Only `> 0` and `> 1` matter to `holds()`, but every count change (2 → 3 → 4 while extending a selection) bumps `m_conditionsRevision` and emits `conditionsChanged`.
- Proves. Every menu entry for a plugin command binds `reason` to `conditionsRevision` and calls `disabledReason(id, window)`. That parses the id, finds the plugin, and searches the plugin's declared commands linearly. The revision is global, so a change in one window re-evaluates entries in every window.
- Proves. The `karaoke` fact runs `/\\(?:kf|ko|k|K)\d/.test(root.editor.text)` on every keystroke in the editor.
- How often: per keystroke (the regex) and per selection change (the revision, often).
- What the user sees (infers): with many plugin commands and placed menus, Shift+arrow selection pays for every entry's binding each step. Small per entry, but it is on the most frequent interaction.

**Evidence**
- Proves: the exact-count compare and the global revision.
- Infers: menus are built lazily (`lazyItems?.placed`), so the entry cost only exists after the menu was opened once in the session.

**Impact:** low-medium.

**Measure**
- Ten plugins with five `when` commands each, Automation and Grid menus opened once. Hold Shift+Down for 5 s on a 5k-Line file. Count `conditionsChanged` emissions and `disabledReason` calls.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. Clamp before compare: `selectedLines = std::min(count, 2)`. The facts plugins see don't change, because `holds()` only tests `> 0` and `> 1`.
  2. Keep a revision per window and let entries read their own window's revision.
  3. Compute the `karaoke` fact in C++ from the parsed Line (the editor already knows its karaoke tags) instead of a regex on each keystroke.
- Plugin behaviour stays byte for byte: the same enabled state and the same reasons.

**Risk**
- If a future condition needs the exact count (for example `selection > 5`), the clamp must widen. The manifest schema decides that.
- No open card collides.

**Rust:** no. QML and Qt glue.

---

## API-9: Event delivery dumps the same event once per subscriber, and `document.changed` copies the whole undo history

**Where** (extends AUTO-13)
- `src/api/events.cpp:152-167` (`publish`), `:180-192` (`documentChanged`)
- `src/app/plugin_runtime.cpp:908-919` (subscription listener)
- `src/application/include/hikari/application/edit_session.h:168-178` (`history()` by value)
- `src/application/problems.cpp:113-151` (`Problems::refresh`)

**What happens**
- Proves. Each plugin's listener calls `event.data.dump()` itself (`plugin_runtime.cpp:914`, `:916`). With `S` subscribers, the same JSON is dumped `S` times. For `selection.changed` after Ctrl+A that is the array of every selected id, `S` times.
- Proves. `documentChanged` runs after every edit. It calls `session->history()`, which returns `std::vector<HistoryStep>` by value, to read one step's name. Each `HistoryStep` holds a `std::string` name and a `ContentId`.
- Proves. It then calls `Problems::refresh`, which always runs `openNotes(document)`: it parses every QC note in Script Info and sorts them, even when no QC note exists or changed.
- How often: per edit (every committed keystroke in the editor), per selection change.
- What the user sees (infers): a per-edit cost that grows with the undo depth. Small each time, but on the typing path.

**Impact:** low-medium.

**Measure**
- 500 undo steps, three plugins subscribed to `document.changed` and `selection.changed`. Type 50 characters. Count `history()` copies and `dump()` calls.

**Fix sketch**
- Local:
  1. Dump once in `publish` (lazily, on the first listener that needs text) and hand the text to each listener. `Api::Event` gets an optional cached dump.
  2. Add `EditSession::historyName(std::size_t)` or a `const` span accessor, and use it in `documentChanged`.
  3. `Problems::refresh`: skip `openNotes` when the Script Info section's content id didn't change since the last refresh.
- Plugin behaviour stays byte for byte: the same event text, the same order. API version stays 1.

**Risk**
- Listeners must not modify `event.data`. Today they take it `const`.
- `history()` belongs to CORE. Flag it there.

**Rust:** later, with the API (step 6).

---

## API-10: Big binary replies are copied about six times, and base64 runs one byte at a time

**Where**
- `src/api/base64.cpp:11-50`
- `src/api/media_operations.cpp:94-106` (`scaled`), `:234-239` (`video.frame`), `:338-411` (`video.frames`)
- `src/api/file_operations.cpp:195-257` (`filesRead`, `filesWrite`)
- `src/api/program_operations.cpp:52-64` (`bytesOf`)
- `src/helpers/plugin/plugin_state.cpp:932`, `:957` (the plugin side)

**What happens**
- Proves. `video.frame` builds the scaled BGRA bytes in a `std::string` (`4 × w × h`), then `base64` makes a second string of `4/3` that size, then it goes into a `Json`. Then (AUTO-7) `envelope` dumps it with JSON escaping, the frame is written, the helper parses it, `return *result` deep-copies it, and Lua gets a string. A plugin that wants bytes then runs `fromBase64` in the helper.
- Proves. `video.frames` holds up to 16 MiB of pixels (`kMostFrameBytes`), so the reply `Json` holds about 21.3 MiB of base64 before the dump makes another.
- Proves. `filesRead` copies a staged file into a new optional (`std::optional(*staged)`), then copies the bytes into `Json(*bytes)`. With base64, 16 MiB becomes 21.3 MiB.
- Proves. `filesWrite` copies the whole `data` string into `std::optional(data)` even for UTF-8. `bytesOf` returns `*bytes` by copy instead of moving.
- Proves. `base64` appends one character per step with a branch (`out += k <= n ? ... : '='`). `fromBase64` rebuilds its 256-entry table on every call and appends one byte at a time. Both reserve first, so there is no reallocation.
- How often: per `video.frame`, `video.frames`, `files.read`/`write`, `programs.run` with base64.
- What the user sees (infers): a peak of about six copies of the payload on the GUI thread per call, about 130 MB for a full `video.frames` reply. The AI vision tools call `video.frame` once per look.

**Evidence**
- Proves: each copy above.
- Infers: the copy count includes AUTO-7's envelope and helper copies. The formula per reply is about `raw + 4/3 raw × 5`.

**Impact:** low-medium. Large but rare payloads.

**Measure**
- `video.frames` with 256 frames, `maxEdge` 512, `format: bgra` (about 16 MiB). heaptrack peak on the host and the helper, and GUI-thread time for the call.

**Fix sketch**
- Local:
  1. Move instead of copy: `filesWrite` keeps a pointer to `data` when not base64. `bytesOf` returns `std::move(*bytes)`. `filesRead` moves the bytes it read.
  2. `base64`: encode three bytes to four per step with no branch in the loop, and the tail once. Make the decode table `constexpr`.
  3. `video.frame`: scale straight into the base64 output in rows, skipping the raw `scaled` string.
  4. Dump `video.frames` frames straight into the reply text (with the API line pages seam from AUTO-7) instead of building a `Json` of 256 strings.
- Plugin behaviour stays byte for byte: the same base64 text. API version stays 1.

**Risk:** the base64 output must stay identical (standard alphabet, `=` padding). A round-trip test over random sizes covers it.

**Rust:** yes for `base64` as a leaf. It is a natural first port with a byte oracle (track A step 1, with JSON). The copies are fixed in C++.

---

## API-11: File grants grow for the whole session, and every API call copies them

**Where**
- `src/api/api.cpp:131-141` (`Api::call` builds `files` and `folders`), `:164-178` (`grantFile`)
- `src/api/file_operations.cpp:100-130` (`named` grants each path read through a folder)
- `src/app/plugin_files.cpp:328` (the only `revokeFiles` caller)

**What happens**
- Proves. `named()` turns each `folder` + `path` read into a file grant: `context.grantFile(resolved, ...)`. `grantFile` adds one entry to `m_grants` per new path, searching the list linearly first.
- Proves. `Api::call` copies every grant of the caller (each a `GrantedFile` with three strings) into `Context`, for every call of any operation, including `api.version`.
- Proves. `revokeFiles` is called only from `plugin_files.cpp:328`.
- How often: per call.
- What the user sees (infers): an AI agent or plugin that reads many files through a granted folder (a translation project, a skills folder) makes every later API call slower, `O(grants)`, and the list never shrinks in the session unless the plugin's files are revoked.

**Evidence**
- Proves: the growth and the copy.
- Infers: whether AI callers ever get `revokeFiles`. I found no other caller.

**Impact:** low-medium. It grows with use and has no limit.

**Measure**
- Read 5,000 files through one granted folder with `files.read`, then time 1,000 `api.version` calls. Record `m_grants.size()`.

**Fix sketch**
- Local: keep grants per caller in a map (`caller → vector`), and give `Context` a `std::span` or pointer to them instead of a copy. Index files by path for `grantFile`.
- Decide whether a folder read should mint a permanent file handle. Returning the same handle is plugin-visible, so keep it.
- Plugin behaviour unchanged: the same handles.

**Risk:** `Context` holds the grants by value today. Handlers may keep a reference past a `grantFile` call that adds to the vector. A per-caller map with stable storage avoids invalidation.

**Rust:** later, with the API.

---

## API-12: The lists behind `settings.*`, `plugins.*` and `automation.macros` are rebuilt per call and per id

**Where**
- `src/api/application_operations.cpp:173-186` (`pluginSettings`, `findPluginSetting`), `:233-254` (`settingsGet`), `:378-404` (`settingsSet`)
- `src/app/ai_plugins.cpp:125-155` (`plugins()`), `:166-175` (`manifest` calls `plugins()` to check membership)
- `src/api/plugin_operations.cpp:21-29` (`disabled`)
- `src/app/automation_shell.cpp:1547-1567` (`macros()`), `src/api/application_operations.cpp:282-299` (`commandsRun` macro path)

**What happens**
- Proves. `findPluginSetting` calls `pluginSettings(context)`, which builds the whole vector of every plugin's settings (with values as `Json`), and builds a string id per entry. `settings.get` does this once per requested id. `settings.set` does it twice.
- Proves. `AiPlugins::manifest` builds the full `plugins()` list (API-3's `O(plugins × commands)` loop) only to check that the id is installed.
- Proves. `disabled` walks every plugin's commands for one command.
- Proves. `commandsRun` for `macro:` builds `macros()` (a vector of every macro, with a `translate` call per hidden one) and a `macroCommand` string per macro.
- How often: per call.

**Impact:** low. Each is small, but they add up for an AI agent that calls these in loops.

**Fix sketch**
- Local: build the list once per call and look up in it. `manifest` asks the runtime for "is installed" directly. `PluginHost` gets `command(std::string_view)` for `disabled`.
- Plugin behaviour unchanged.

**Risk:** none known.

**Rust:** no.

---

## API-13: Skills are re-listed from disk for each read

**Where**
- `src/api/folder_skills.cpp:32-42` (`sortedEntries`), `:102-118` (`folder`), `:120-125` (`offers`), `:169-183` (`read`), `:206-227` (`SkillTiers`)

**What happens**
- Proves. `SkillTiers::read` calls `projectSkills` (two `directory_entry` stats), then `tier->offers(skill)`, which reads SKILL.md and runs `checkSkill`, then `read`, which calls `folder()`. `folder()` walks the skill folder recursively (up to 100 files, depth 4) only to check that the asked file is listed.
- Proves. `skills.list` walks every skill folder (up to 100 skills × 100 files), and for the project tier also reads and checks each SKILL.md.
- Proves. `sortedEntries` converts both file names to UTF-8 strings in every sort comparison.
- How often: per `skills.list`/`skills.read`, on the GUI thread (synchronous `SyncHandler`).

**Impact:** low. Disk-bound, only when the AI uses skills.

**Fix sketch:** convert names once before sorting. In `read`, check the path with `pathInside` and `is_regular_file` instead of listing the folder, keeping the same depth, symlink and count rules. Behaviour unchanged.

**Rust:** later. Qt-free and file-bound, it can move with the skills checker.

---

## API-14: Every plugin sync keeps another copy of every plugin node's code, never freed

**Where**
- `src/app/plugin_nodes.cpp:44-58` (`readCode`), `:69-94` (`pluginNodesOf`)
- `src/app/plugin_runtime.cpp:436-446` (in `sync`), `:492` (`setPluginNodes`)
- `src/application/node_catalogue.cpp:563-611` (`PluginNodes`, `setPluginNodes`)

**What happens**
- Proves. `sync` calls `pluginNodesOf` for every enabled plugin with nodes. It reads each node's Lua file from disk (up to 1 MiB, `kMaxCodeBytes`) into `PluginNode::code`.
- Proves. `setPluginNodes` clears `byType` but appends every node to `kept`, a `std::deque<PluginNode>`, and never removes anything. The code says why: `// MUST KILL: replaced plugin nodes are never freed, so NodeSpec pointers a run holds stay valid.`
- Proves. `sync` runs on every `pluginsChanged`: install, uninstall, enable, every plugin setting kept in Settings, language change, reload (API-5 lists the triggers). It runs even when no node changed.
- Proves. `pluginNodes()` returns a copy of every live `PluginNode`, code included, to each of its four UI callers (`node_effects_controller.cpp:881`, `:1585`, `node_effects_controller_library.cpp:48`, `node_catalogue_text.cpp:445`).
- How often: per `sync`, so per plugin setting change.
- What the user sees (infers): RSS grows by `Σ node code size` plus the specs on every plugin change, for the whole session. A node-pack plugin with 50 nodes of 20 KB each adds about 1 MB per settings change. Changing a slider-like plugin setting ten times leaks 10 MB.

**Evidence**
- Proves: the append-only deque and the unconditional re-read.
- Infers: the per-sync leak is `Σ_nodes (|code| + spec size)`.

**Impact:** medium. It is an unbounded leak on a common action, not a speed cost.

**Measure**
- Install a plugin with 20 nodes of 50 KB each. Change one of its settings 100 times. heaptrack: the live heap after each change, and `PluginNodes::kept.size()`.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. In `setPluginNodes`, skip a node whose type, code and spec equal the live one (keep the old pointer). Only real changes then append.
  2. Then free safely: give each `PluginNode` a `std::shared_ptr` and let a run hold a `shared_ptr` to the nodes it uses (the `t_held` snapshot at `:628-630` already copies `byType` per run). Drop `kept` entries nobody holds.
  3. `pluginNodes()`: return `shared_ptr<const PluginNode>`s, or a view without `code` for the UI callers that only list specs.
- Behaviour unchanged: the same nodes, the same code runs.

**Risk**
- The MUST KILL flag marks the lifetime rule. Any change must keep running graphs safe when a plugin is replaced mid-run. The node area should own this fix.
- Collides with the beta.8 node cards #1623 (procedural textures as nodes) and #1641 (round generated tag values) only if they touch the plugin node registry.

**Rust:** no. Ownership is the issue, not the language.

---

## API-15: A plugin panel re-render rebuilds its whole widget tree, and lists are flattened in JS per change

**Where**
- `src/app/plugin_ui.cpp:355-381` (`panels.render` handler), `:118-123` (`setTree`)
- `src/ui/PluginPanelBody.qml:77-83`, `src/ui/PluginWidget.qml:6-22`, `:75-86` (`Child`), `:211-297` (containers)
- `src/ui/PluginList.qml:17-29` (`flat`), `:54` (`currentIndex`)
- `src/ui/PluginCanvas.qml:36`, `:48-106`

**What happens**
- Proves. Each `hikari.panels.render` call converts the whole tree `Json` to a `QVariant` (`toVariant(body)`) and sets it with one `treeChanged`. Before that it copies the tree (`Json body = *tree;`) and walks it twice (`panelTreeProblem`, `inputValues`).
- Proves. In QML, the root `PluginWidget.node` gets a brand new JS object. Every container binds `childNodes` and uses `Repeater { model: widget.childNodes.length }` with a `Child` that binds `nodes[index]`. A new tree gives every child a new `node`, so every binding in every widget re-evaluates. Where the count changes, the `Repeater` destroys and re-creates delegates. Each `Child` is a `Loader` with `source: Qt.resolvedUrl("PluginWidget.qml")`, so each nested level loads a component.
- Proves. `sourceComponent` is an object literal of 25 entries, rebuilt on every `kind` evaluation.
- Proves. `PluginList.flat` rebuilds the flat row array with nested spreads (`out.push(...list.flatten(...))`) on every `rows` change, and `currentIndex` runs `findIndex` over it. The `ListView` model is a JS array, so every change resets the view: all delegates are rebuilt and the scroll position resets.
- Proves. `PluginCanvas` repaints the whole Canvas on every `node` change and on every theme change. The Canvas uses the default image render target (software painting).
- How often: per `panels.render`. Plugins re-render on events such as `selection.changed` and `document.changed`, and canvas plugins on pointer moves (`hover: true`, `:128`).
- What the user sees (infers): a panel with a long list (a problems or search plugin) jumps to the top and rebuilds every row on each update. A canvas plugin that redraws on hover paints in software per mouse move.

**Evidence**
- Proves: the whole-tree replace and the JS-array model.
- Infers: the cost per render is `O(nodes)` bindings plus `O(rows)` delegates. `kMaxCount` is 100,000 (`plugins/surface.cpp:28`), so lists can be long.

**Impact:** medium. It sits on the interactive plugin UI path, and #1657 makes plugin panels more visible.

**Measure**
- A test plugin that renders a list of 5,000 rows and re-renders on `selection.changed`. Hold the down arrow in the grid for 5 s. QML profiler: binding and creation time per render, and dropped frames.
- A canvas plugin with `hover: true` that redraws on each move: paint time per frame.
- Not covered in `tests/perf`.

**Fix sketch**
- Local:
  1. `PluginList`: use a C++ `QAbstractListModel` (or a `ListModel` synced by id, as `PluginJobCards.sync` does) and diff rows by `id`. Only changed rows emit `dataChanged`. The scroll position stays.
  2. `PluginWidget`: hoist the `sourceComponent` map to a `readonly property`. In `Child`, use `sourceComponent` of an inline component instead of a URL per level.
  3. `PluginCanvas`: `renderTarget: Canvas.FramebufferObject` and `renderStrategy: Canvas.Cooperative`, and repaint on theme change only when the draw list uses theme roles.
- Deeper: a "panel tree diff" module (C++, Qt-free JSON) that compares the old and new tree by node id and kind and emits the changed subtrees. QML binds per node to a model instead of one big `QVariant`. That is a larger change; keep the plugin-visible tree format unchanged.
- Plugin behaviour: the same widgets and the same events. Keeping the list scroll position and the focused widget across a re-render is visible. Today a re-render resets both. **Decision for the owner:** treat keeping scroll and focus as a fix (likely wanted) or keep today's reset.

**Risk**
- Widgets without `id` can't be matched across renders. Fall back to position.
- Collides with #1657 (plugins → right-sidebar panel, beta.8), #1666 (plugin panel icons, beta.8) and #1663 (panel padding and empty state, beta.7). Do it inside or after them.

**Rust:** later for the tree diff and checks (`plugins/surface.cpp` is Qt-free JSON). The QML stays.

---

## API-16: Job progress updates rebuild the job list and every card's bindings, unthrottled

**Where**
- `src/app/plugin_runtime.cpp:796-802` (`jobProgress` handler), `:1007-1019` (`jobs()`)
- `src/ui/PluginJobCards.qml:13-44`
- `src/helpers/plugin/job.lua:18-25`, `src/backends/plugin_process.cpp:497`

**What happens**
- Proves. Each `hikari.job.progress(fraction, text)` emits `jobsChanged`. `jobs()` builds a new `QVariantList` of `QVariantMap`s for every job. In QML, `onJobsChanged` runs `sync()`, which is `O(jobs²)`, and each card's `job` binding runs `cards.jobs.find(...)`.
- Proves. Nothing throttles it, neither in the helper nor on the host.
- How often: per progress call. A plugin that reports per Line on a 50k-Line Document sends 50,000 updates.
- What the user sees (infers): the GUI thread spends time per update on lists and bindings, and the plugin's job runs slower because every progress call is a round trip (`refused(job(...))` waits for the reply).

**Impact:** low-medium.

**Measure:** a plugin job that calls `hikari.job.progress` 50,000 times. Count `jobsChanged` emissions and total GUI-thread time.

**Fix sketch**
- Local: coalesce `jobsChanged` to once per frame (a 16 ms single-shot timer) when only fraction or text changed. Keep job begin and end immediate.
- Plugin behaviour: the progress call still answers at once. The card shows the latest value, at most one frame late.

**Risk:** none known.

**Rust:** no.

---

## API-17: Plugin panel docks are created for every plugin panel the layout or side bars name

**Where**
- `src/ui/Main.qml:1045-1057` (`pluginDock`), `:795-799` (`loadSideBars`), `:1085-1090` (`onPluginDocksNeeded`)
- `src/ui/PluginPanelBody.qml:54-59`

**What happens**
- Proves. `loadSideBars` creates a dock for every plugin panel listed in either side bar. `onPluginDocksNeeded` does the same for the saved layout. Each dock builds a `Panel` with a `PluginPanelBody` (placeholder column, trouble column, `ScrollView`, `DropArea`) even when it is closed or hidden in a side bar.
- Proves. The costly parts are already lazy. The widget tree is built only when the plugin is running and has rendered (`node: body.drawn ? ... : null`). A QML panel is loaded only when shown (`m_shown.contains(dock)` in `loadQml`).
- How often: once per start, per window.

**Impact:** low. A fixed number of items per declared panel.

**Measure:** start with 10 plugin panels kept in side bars. Count the QML objects created per dock (QML profiler) and the start-up time spent in `loadSideBars`.

**Fix sketch:** wrap the body in a `Loader` that is `active` once the dock was shown at least once. Keep the dock itself, because KDDW needs it for the layout.

**Risk:** KDDW deletes dock children itself (the comment at `Main.qml:1162`). A `Loader` must keep that order. #1657 moves plugins to a right-sidebar panel and may change all of this.

**Rust:** no.

---

## Smaller notes (no separate finding)

- `api/presence_operations.cpp`, `api/project_operations.cpp`, `api/format_operations.cpp`, `api/translation_operations.cpp`, `api/vcs_operations.cpp`, `api/automation_operations.cpp`: per-call costs are small and bounded. `vcs.*` runs git asynchronously through `VcsHost`. `translation.project` reads up to four files of up to 16 MiB each on the GUI thread (synchronous `now(...)` handler), which is file I/O on the GUI thread but rare.
- `automation.run_macro` and `automation.run` inherit AUTO-1's whole-Document snapshot. `automation.macros` copies `ScriptStatus` per script (AUTO-2's `commandCheck` pattern).
- `plugins.manifest` (`plugin_operations.cpp:60-72`) builds the full `plugins()` list to check membership (API-12), then reads and parses the manifest file again (AUTO-14).
- `reference_markdown.cpp`, `reference_types.cpp`: run only for `--export-docs` and once per AI sidecar start (`ai_sidecar_host.cpp:121`, which also builds `nodesJson()` and then erases it). They rebuild sets in `requiredOf` and `typeNames` several times per schema node, but they're off the interactive path. One fix is worth it: skip `nodesJson()` when the caller erases `nodes` anyway.
- `api/base64.cpp`: see API-10.
- `api/skill_check.cpp`: `parseSkill` splits SKILL.md into `string_view` lines once and is linear. No finding.
- `plugins/project_plugins.cpp`: `pluginOn` does linear `find`s over the Project's enabled and disabled lists. `sync` calls it `plugins × windows` times. Fine at real sizes.
- `plugins/conditions.cpp`: `failingCondition` is cheap. The cost is in how often it runs (API-8).
- `app/plugin_content.cpp`: `contentFileChecks` copies all icon roles to `std::string` once per `PluginManager` start. `addPluginContent` is per `sync` (API-5).
- `app/plugin_panel_api.cpp`: `call()` compiles a JS snippet with `m_engine->evaluate(...)` per API call from a QML panel to make a deferred promise. Caching the factory function once per engine removes a parse per call. `theme()` builds a `QVariantMap` per read; QML panels that bind many colours to `api.theme.x` call it once per binding. Both are low.
- `helpers/lua/lua_helper_internal.h`, `helpers/plugin/preludes.h`: interfaces only. `staged()` handing out `const MacroSnapshot &` is the accessor AUTO-3's risk section names.
- `PluginDialog.qml`, `PluginQuickInput.qml`, `PluginFilePicker.qml`, `LuaTrustBar.qml`, `PluginMenuEntries.qml`: thin hosts. `PluginQuickInput` delegates filtering to the C++ `QuickPickModel` (not in my file list). `PluginMenuEntries.rebuild` destroys and re-creates every entry when `items` changes, and `items` is a `filter` result that becomes a new array on every `windowsRevision` change, so a Project switch rebuilds the plugin menu entries. Low.

---

## Design: shallow modules whose cost spreads, and deeper ones that would hold the fix

### Line index (API-1, API-2, part of API-4)

`findLine` is a shallow module: a one-line interface over an `O(n)` copy. Twenty-two call sites in `src/api` pay it, and `problem_operations.cpp` and `Problems::refresh` each build their own map to avoid it.

Proposed interface, on the Document side of the seam:

```cpp
class LineIndex {
public:
    explicit LineIndex(const core::Document &document);
    const core::LineRecord *find(core::LineId id) const;
    std::optional<std::size_t> row(core::LineId id) const;
};
```

Where it lives: first as a per-call value in `src/api` (local fix). Later inside `EditSession`, cached per `ContentId`, so every caller shares one. Leverage: every API operation that names a Line. Locality: one place decides how Lines are found.

### Plugin contributions (API-5, API-6, AUTO-14)

`PluginRuntime::sync` is a long function that rebuilds every contribution (content, icons, themes, nodes, downloads, processes) from disk and pushes all of them out. Each sink (`ui::theme`, `ui::icons`, `setPluginContent`) then has to guess whether anything changed, and `ui::theme` doesn't.

Proposed: a `PluginContributions` value built from the installer's cached manifests (AUTO-14), with `diff(const PluginContributions &old)` returning what was added, changed and removed per kind. `sync` applies only the diff. The seam sits between `PluginRuntime` and the UI registries.

### Batched host ports (API-3, API-12)

`CommandHost::state(command)`, `PluginHost::plugins()` and `SettingsWindowHost::pluginSettings()` are per-item or whole-list interfaces where callers need "many by id". A batch call per port (`states(span)`, `plugin(id)`, `pluginSetting(id)`) moves the loop behind the adapter, where it can make one JS call or one lookup.

### Binary replies (API-10, AUTO-7)

The API's `Result` is a `Json` tree, so a binary reply must be base64 text inside a tree that is then dumped. A reply type that can carry already-encoded text for one member (the "API line pages" seam AUTO-7 proposed) lets `video.frames` and `files.read` write the base64 straight into the envelope once.

---

### Panel tree model (API-15)

Today the panel tree crosses into QML as one `QVariant` and every widget is a `Loader` bound to a slice of it. The interface is wide (any change anywhere rebuilds everything) and shallow. A `PluginPanelModel` in C++ holding the checked tree, with `update(Json tree)` that diffs by node id and kind, gives QML stable per-node objects and list models. The seam sits between `PluginUi::panels.render` and `PluginPanelBody`. What moves behind it: the checks (`panelTreeProblem`), `inputValues`, the diff, and the list row models.

---

## Area map

| Module | Files in gaps/API.txt | Lines | Read |
|---|---|---|---|
| API operations `src/api/*_operations.cpp` | 15 (application, automation, file, format, marks, media, plugin, presence, problem, program, project, skill, translation, typeset, vcs) | about 4,330 | all read; `typeset_operations.cpp:600-748` (schema text) skimmed |
| API helpers `src/api` | `base64.cpp`, `folder_skills.cpp`, `skill_check.cpp`, `reference_markdown.cpp`, `reference_types.cpp` | about 1,930 | base64, folder_skills read; skill_check read to `:60` then skimmed; reference_* skimmed (export-only) |
| API headers `src/api/include/hikari/api` | `base64.h`, `file_names.h`, `folder_skills.h`, `skill_check.h` | 142 | all read |
| `src/plugins` | `conditions.cpp/.h`, `manifest_text.cpp/.h`, `project_plugins.cpp/.h`, `qml_imports.cpp/.h` | about 570 | all read |
| `src/app/plugin_*` | `plugin_content.cpp`, `plugin_nodes.cpp`, `plugin_panel_api.cpp`, `plugin_themes.cpp` | 435 | all read |
| Helper internal headers | `helpers/lua/lua_helper_internal.h`, `helpers/plugin/preludes.h` | 68 | all read |
| Plugin QML hosts `src/ui` | `PluginCanvas`, `PluginDialog`, `PluginFilePicker`, `PluginJobCards`, `PluginList`, `PluginMenuEntries`, `PluginPanelBody`, `PluginQuickInput`, `PluginWidget`, `LuaTrustBar` | about 1,880 | PluginWidget, PluginList, PluginCanvas, PluginPanelBody, PluginMenuEntries, PluginJobCards (to `:124`) read; PluginDialog, PluginQuickInput, PluginFilePicker, LuaTrustBar skimmed |
| Total | 48 files | about 9,190 | |

Followed outside the list, where the cost lands: `api.cpp` (`call`, grants), `events.cpp` (`publish`, `documentChanged`), `app/api_host.cpp` (`state`, `render`), `app/ai_plugins.cpp` (`plugins`, `manifest`), `application/document_overlay.cpp`, `application/problems.cpp` (`refresh`), `application/node_catalogue.cpp` (`setPluginNodes`), `app/plugin_runtime.cpp` (`sync`, conditions, jobs, subscriptions), `app/plugin_manager.cpp` (`refresh`, `setSetting`), `app/plugin_qml_panels.cpp` (`loadQml`), `app/plugin_ui.cpp` (`panels.render`), `ui/theme.cpp` (`install`, `Hub::refresh`), `ui/icon_theme.cpp`, `ui/Main.qml` (`apiCommand`, `globalActions`, `pluginConditions`, `pluginDock`).

## Only skimmed

- `src/api/reference_markdown.cpp` and `src/api/reference_types.cpp`: generators for `--export-docs` and the sidecar's reference. Read the entry points and the helper shapes, not every schema branch.
- `src/api/skill_check.cpp` after `:60` (the YAML block parser).
- `src/api/typeset_operations.cpp:600-748` (schema strings and registration).
- `src/ui/PluginDialog.qml`, `PluginQuickInput.qml`, `PluginFilePicker.qml`, `LuaTrustBar.qml`: grepped for models, repeaters, loaders and timers; none hold heavy work. `QuickPickModel` (C++) is outside the list and not read.
- `src/ui/PluginWidget.qml:340-470` (dropdown, colour, slider, progress): read for bindings only.

## Top 5

1. API-1: finding a Line by id copies every Line pointer per id. `marks.set` with 20,000 marks on a 50k-Line Document is `O(k × n)` on the GUI thread.
2. API-5: each plugin sync re-installs every plugin colour theme, and each install resets the application palette. Changing one plugin setting restyles the UI once per theme plugin.
3. API-4: drawing one Line for `typeset.check`/`apply` and `video.frame` copies the whole Document, per Line, up to 100 times per `typeset.apply`.
4. API-2: `problems.list` with `lines` is quadratic and copies every held problem per call.
5. API-15: a plugin panel re-render rebuilds the whole widget tree, and a list resets all rows and its scroll position.

Also worth calling out: API-14 (plugin node code leaks on every plugin change) and API-3 (`commands.list` makes about 490 JS calls).

## Rust verdict for the area

The Rust-first rule (#1311, #1690 foundation first, Q1054 picks for beta.7) applies to reworked code. Per module:

- **`src/api` operations and `Api::call`:** later (#1311 track A step 6, with the Document and `EditSession`). They read `core::Document` and host ports. Fix the C++ now; none of the findings needs Rust.
- **`base64`:** yes, a small leaf with a byte oracle, alongside the JSON port (track A step 1). The seam is `std::string base64(std::string_view)` and `std::optional<std::string> fromBase64(std::string_view)` over a cxx bridge, with a round-trip test on random sizes.
- **`folder_skills`, `skill_check`:** later. Qt-free and parse untrusted text, but small and file-bound. `skill_check` already has a shared case file (`tests/api/scripts/skill_texts.jsonl`), which makes a good oracle when it moves.
- **`reference_*`:** later. Bytes out (`api.md`, `hikari.lua`, `hikari.d.ts`) are easy to check byte for byte, but they're off the hot path. Move them with the API.
- **`src/plugins` (`qml_imports`, `manifest_text`, `conditions`, `project_plugins`):** yes, with track A step 2 (package, manifest, installer). `qml_imports` parses untrusted text and returns a byte-comparable answer. `manifest_text` is JSON text rewriting. Build the API-6 read-to-size fix and the AUTO-14 cache into the Rust interface.
- **`src/app/plugin_*`:** no. They connect Qt registries (themes, icons, nodes, QML engine). API-14's ownership fix is C++.
- **Plugin QML hosts:** no (QML stays, Q1072). The panel tree checks and a tree diff (`plugins/surface.cpp`, API-15) could move with step 2.
- **Helper internal headers:** follow AUTO's verdict: plugin helper later (step 5), Lua helper no.

## Fixes that keep API, plugin and Lua behaviour byte for byte

All fixes in API-1 to API-17 keep the API 1 reply bytes, event bytes and plugin-visible values unchanged, with these flagged exceptions:
- API-7: caching the import check and reusing the compiled panel means a panel whose files changed on disk without a reload keeps its old code until reload. Decision for the owner.
- API-15: keeping a list's scroll position and the focused widget across a re-render changes what users see (today both reset). Decision for the owner.
- API-16: job cards may show a progress value up to one frame late.
- API-8: clamping `selectedLines` is safe while no condition needs the exact count. A future condition would need the clamp widened.
