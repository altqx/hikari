# FILES: files, projects, sessions and platform odds and ends

Card: #1671. Source: origin/main at c0a3032e0, read-only. I built nothing and ran nothing. Each **Evidence** line marks what the code **proves** and what I **infer**. I give no timings. Where a cost depends on input, I give the formula.

I read APP.md, XCUT.md and TABS.md first and did not score what they own. Overlaps:
- APP-8 (recovery reads)
- APP-9 (external font folder)
- APP-10 (`settings.toml` rewrite)
- APP-3 (`refreshViews`)
- XCUT-8 (reads without a size hint)
- XCUT-10 (one thread per write)
- XCUT-14 (Windows ACL grants)

Where one of my findings extends one of theirs, I say so. The settings audit owns the question of whether a setting applies. This file looks only at the I/O cost of the settings files.

Symbols used in the formulas:

- `E`: total bytes of the fonts in the collector's folder fonts (the `folderFonts` hook: external and Project font folders).
- `Fam`, `Var`, `D`: font families, family × bold × italic variants, and documents in one font collector run.
- `S`: total bytes of the system font files that libass selects in one `collect` call.
- `B_t`: bytes of a TOML file (`project.toml`, `shapes.toml`, `credentials.toml` and the others).
- `K`: settings changed in one Settings-window commit.
- `P`: AI providers listed.
- `n`: entries in a folder.

## Findings

Ranked by what the user sees, worst first.

### FILES-1: each font collector probe copies and hashes every folder font again, and re-reads and re-hashes every system font it selects

- **Where:**
  - `src/application/font_collector.cpp:500-515` (one `collect` per family), `:591-592` (one per variant), `:531` (one per document).
  - `src/backends/libass_font_service.cpp:670-708` (`collect`), `:693-698` (copy and SHA-256 of every external font), `:625-640` (`renderDocument`: `ass_add_font` for every external font into a **new** `ASS_Library`), `:196-213` (`onSelected`: reads the whole selected font through `s->read`, or `QFile::readAll` of `s->path`, then `sha256(bytes)` and `readNames`), `:150-155` (`collectFace` copies the bytes once more into a `shared_ptr`).
  - `src/app/font_collector_controller.cpp:531-533` (`folderFonts` taken from the hook for each run).
- **What happens:**
  - `prepare` calls `m_fonts.collect(...)` `C = Fam + Var + D` times.
  - Each call builds a new libass library. It copies every folder font into a `std::vector<unsigned char>` (`std::vector<unsigned char> copy(...)`) and hashes it with SHA-256. Then `ass_add_font` hands the same bytes to libass again. Nothing carries over between calls, because `state` and `library` are local.
  - For every face libass selects, `onSelected` reads the whole font file (or the provider's stream) into memory and hashes it. The same system font is read and hashed once per call that selects it.
  - It runs on the collector's `std::thread` (`font_collector_controller.cpp:545`), so the GUI stays live. What the user sees is a long "Checking fonts" stage that grows with the font folder, not with the script.
  - The brief's guess ("copies every font for every Line") is not what the code does. Per Line, `collector::scan` converts the text (`toU32(toU16(...))`), parses the tags and inserts each character into a `std::set`. `prepare` runs that scan twice (`:499` and `:520`). The font copies happen per probe, not per Line.
- **Evidence:**
  - **Proves:** the per-call copy, hash and `ass_add_font` of every folder font; the per-selection read and hash; and that the call count is `Fam + Var + D`.
  - Bytes handled per run ≈ `C · (2E + SHA-256 over E) + Σ_calls (S + SHA-256 over S)`. The `ass_add_font` copy inside libass is **inferred** from libass's API; it keeps its own copy of the font data.
  - **Infers:** `ass_set_fonts(..., update=1)` with `ASS_FONTPROVIDER_AUTODETECT` sets up the system font provider again on each new renderer. I can't size that without a run.
- **Impact:** high for typesetters with a large external or Project font folder (APP-9 users) and many fonts. A 30-family script with 200 MB of folder fonts handles about `60 × 400 MB` before counting system fonts. Low without folder fonts.
- **Measure:** set `fonts.externalDirectory` to a folder of 300 fonts (about 300 MB). Run Check on a typesetting `.ass` that uses 30 families in regular and bold. Metrics: wall time of `FontCollector::prepare`, `perf record` share in `sha256` and `memcpy`, and the heaptrack total allocated. Not covered in `tests/perf`. Add `fonts.collector.prepare.30_families`.
- **Fix sketch:** a deeper module.
  - A **font bytes index** owned by one `prepare` run: `struct Indexed { shared_ptr<const bytes>; std::string sha256; }`, built once for the folder fonts. `collect` takes the precomputed hashes in `FontEnvironment` and stops copying.
  - Keep a hash cache keyed by `(path, size, mtime)` for selected system fonts, shared by all `collect` calls in the run.
  - Reuse one `ASS_Library` per run, with the fonts added once, and make a fresh `ASS_Renderer` per probe. That keeps the "fresh renderer per request" rule in `resolve` (`:357`).
  - Seam: `application::FontService::collect(script, env, cancel)` grows an optional `CollectSession&`. The two adapters (libass, and DirectWrite on Windows) implement it.
- **Risk:** the collector's file naming matches installed files by byte equality (`nameFile`, `font_collector.cpp:446-449`), so the hashes must stay exact. Collides with #1572 (the MKV wizard collects fonts) and #1660 (MKV fonts). Do this before #1572 lands. No Lua or plugin API change.
- **Rust:** later. The hashing is CPU-bound and Qt-free, but the cost is repeated work, not the language.

### FILES-2: every Project-tier and list-file write re-reads the file, parses the TOML two or three times, and rewrites it on the GUI thread, with up to 2 s of lock wait

- **Where:**
  - `src/ui/project_file.cpp:382-415` (`store`), `:253-280` (`storeNode`), `:282-315` (`setPluginSetting`), `:33-41` (`withCurrentExportFormat` parses once).
  - `src/ui/toml_file.cpp:356-391` (`patchToml`: `scanToml`, then `toml::parse(out)` to check the result).
  - `src/ui/project_credentials.cpp:82-100` (`put`).
  - `src/ui/presets_file.cpp:242-265` (`set`: copies the table, formats the whole file and writes it).
  - `src/ui/list_files.cpp:585-593` (`lockFolder`: `tryLock(2000)`), `:726-767` (`attempt`: lock, `loadOwnedFile`, parse, merge, format, write).
  - `src/ui/visual_tools_controller.cpp:472-478`, `:510-516`, `:583`, `:640`, `:790` (`saveShapes` and `saveAllTags` call `ListFile::write`).
  - `src/app/application.cpp:8466` (`commitOptionsDialog` into `ProjectWrites`), and `src/app/window_settings.cpp:35-49`.
  - `src/application/owned_file.cpp:447-476` (`writeFileAtomically`).
- **What happens:**
  - `ProjectFile::store` handles one key. It reads `project.toml` (`readOwnedFile`), parses it (`withCurrentExportFormat`), scans it, patches it, parses the patched text to check it, writes it atomically, then parses it a third time into `m_tables[Shared]`. The parsed table is already in memory before any of this.
  - Committing the Settings window in Project scope runs `store` once per changed key, so `K` keys cost `K` reads, `3K` parses and `K` atomic file replaces.
  - `ListFile` writes for `shapes.toml` and `tags.toml` have no queue: `writeInBackground` is only set for font catalogue autosaves (`font_catalogs_controller.cpp:119`). Each write runs on the GUI thread. It takes `.settings.lock` with up to a 2 s wait, reads and parses the file to merge unknown keys, formats it and replaces it. The Hydra placing change (`:790`) saves on every change of the drop-down.
  - None of these writers skip a write whose bytes match the file. `ignoreInGit` does (`project_credentials.cpp:127`); the rest don't.
  - What the user sees: hitches when committing Project settings or changing Hydra (All tags) options. Up to 2 s while another HikariSub process holds the folder lock. Files under git or sync tools churn.
- **Evidence:**
  - **Proves:** per `ProjectFile::store`: 1 read of `B_t`, 3 full TOML parses, 1 scan and 1 atomic replace, on the calling thread (the GUI). For a Project commit, multiply by `K`.
  - **Proves:** per `ListFile::write` without a queue: a `QLockFile` (create and delete), 1 read, 1 parse, 1 merge, 1 format and 1 replace on the GUI thread.
  - **Infers:** each call is small for normal files (`B_t` of a few KB). The lock wait is the part a user can feel.
- **Impact:** medium. Writes are discrete actions, but they are synchronous, scale with `K`, and can stall on the lock.
- **Measure:**
  - Project with `project.toml` of 200 keys: change 20 settings in Project scope, then commit. Metrics: `strace -c -e trace=openat,rename,read` counts, and the time in `Application::applyProjectSettings`.
  - Hold `.settings.lock` from a second process, then toggle a Hydra option. Measure the GUI stall with `HIKARISUB_HANG_WATCHDOG_MS=50`.
  - Not covered.
- **Fix sketch:** a deeper module, a **TOML store** for one file. Interface:
  - `const toml::table &table()`;
  - `set(path, node|null)`;
  - `flush()`.
  - It keeps the bytes and the parsed table. A write patches the bytes in memory, checks them once and queues the write on a `FileWriteQueue`. It skips the write when the bytes are unchanged. It re-reads only when the file's `(mtime, size)` differ from its last write.
  - Batch per commit: `commitOptionsDialog` into Project writes should produce one write.
  - What moves behind the seam: `ProjectFile::store`, `storeNode`, `setPluginSetting`, `ProjectCredentials::put`, `PresetsFile::set` and `ListFile::Disk::merged`. The locking and merge rules sit in one place (locality), and every writer gets the queue (leverage).
  - Local step first: pass `withCurrentExportFormat`'s parsed table on instead of parsing again, and give `shapes` and `tags` the existing `writeInBackground(queue)` (as font catalogues already use).
- **Risk:**
  - Comment-preserving patches (`patchTomlSetting`) must stay byte-exact. Pin them with a golden test of the patched output.
  - The merge from disk exists so two HikariSub processes don't lose each other's keys. The store must keep "re-read when the file changed".
  - Collides with #1668 (settings sync, beta.9), #1562 (source control: Project files in git) and #859.
- **Rust:** later. This is the strongest Rust case in the area: `toml_edit` keeps comments and formatting natively. It would replace the hand-written `scanToml` and `patchToml` (about 250 lines) with a library that round-trips. It is Qt-free in substance (the Qt use is `QString` paths and `QLockFile`). It fits #1311 Track A step 4 with a byte oracle on patched outputs.

### FILES-3: opening or changing a Project rebuilds every Project reader from disk on the GUI thread, and small key edits rebuild it all again

- **Where:**
  - `src/app/application_projects.cpp:104-162` (`applyWindowProject`), `:261-267`, `:269-292` (`loadProjectFonts`).
  - `src/app/window_settings.cpp:11-16` (`std::make_shared<ui::ProjectFile>(root)` on every call).
  - `src/ui/project_file.cpp:128-157` (constructor: two `loadOwnedFile`, `collectRefused`, `collectCredentials`).
  - `src/ui/shift_times_controller.cpp:294-301`, `src/ui/export_recipes.cpp:54-60` and `src/ui/script_dialog_memory.cpp:118`: three `PresetsFile(root)`, each reading `presets.toml`.
  - `src/app/automation_shell.cpp:688-731` (`autoloadPlan` lists every autoload folder again, then loads or unloads scripts).
  - Re-run from `src/app/application_project_keys.cpp:169,206`, `src/app/application.cpp:6038,8474`.
- **What happens:**
  - `applyWindowProject` runs:
    - on a Project open or switch;
    - after `applyProjectAiKeys`, `moveProjectKeysToCredentials`, `chooseDictionaryLanguage` and `applyProjectSettings`.
  - Each run:
    - constructs a new `ProjectFile`, which reads and parses `project.toml` and `project.local.toml`;
    - re-lists every base and Project autoload folder (`scriptNames`) and may load or unload Lua scripts;
    - re-reads `presets.toml` when the root changed (once per reader, three readers);
    - creates new `ListFile`s for the Project's shapes and tags;
    - logs every Project problem again;
    - runs `spellingRefresh()` and `applyGrammarSettings()`.
  - After `store` has just updated `m_tables[Shared]` in memory (FILES-2), this throws that `ProjectFile` away and reads the file again.
  - `loadProjectFonts` reads every font in the Project font folders on the GUI thread when the folder list changed. It is the same pattern as APP-9.
  - What the user sees: a slow Project open, a hitch after editing Project AI keys or the dictionary, and repeated warnings in the Log.
- **Evidence:**
  - **Proves:** per `applyWindowProject`: 2 TOML reads and parses, `Σ autoload folders` directory listings and the controller refreshes listed above. Per root change: 3 reads of `presets.toml`.
  - **Proves:** the repeated `m_log->notice` calls. `refused()` and `credentials()` are re-collected per `ProjectFile`, so each re-run notices the same problems again.
  - **Infers:** the font folder read dominates when a Project sets `fonts = [...]`.
- **Impact:** medium. It happens per Project action, not per keystroke. The font part is high for Projects with font folders.
- **Measure:** a Project with `project.toml`, `presets.toml`, a 50-font `fonts` folder and 20 autoload scripts. Metrics: the time from `ProjectWindows::changed` to idle, and the time of `applyProjectAiKeys` with 3 providers. `strace -c` open counts. Not covered.
- **Fix sketch:**
  - Local: in `WindowSettings::setProject`, keep the `ProjectFile` when the root is unchanged and only the trust changed. Make `applyProjectAiKeys` and `chooseDictionaryLanguage` refresh the readers they touch (keys, spelling) instead of the whole project.
  - Read `presets.toml` once per root and share it between the three readers.
  - Deeper: a **Project context** per root, holding `ProjectFile`, `PresetsFile`, `ListFile`s and credentials (FILES-4), invalidated by a watcher on `.hikari/` or by its own writes. `applyWindowProject` becomes "attach this window to context X".
  - Move `folderFontLeases` to a worker, as APP-9 proposes.
- **Risk:** Project problems are logged once per open today, and the repeat looks unintended; check with the owner. Automation load order matters (`planAutoload`). Collides with #1562 and #1657 (plugin panels react to Project plugin settings).
- **Rust:** no. It is orchestration across Qt controllers.

### FILES-4: `credentials.toml` is read and parsed once per provider, from a QML binding and from every Project-scoped AI request

- **Where:**
  - `src/app/application_project_keys.cpp:39-49` (`foundKey`: `ui::ProjectCredentials(window.root()).keys()`), `:51-60` (`hasFoundKeys`: loops over providers), `:88-100` (`projectTrustReasons`), `:102-140` (`projectAiKeys`: `foundKey` per row, then `credentials.exists()`), `:77-86` (`projectAiKey`).
  - `src/ui/project_credentials.cpp:43-60` (`keys` reads and parses the file).
  - `src/ui/Main.qml:9756-9759` (binding on `root.projectRevision`).
  - `src/app/application.cpp:926-928` (`m_ai->setProjectKeys`), and `src/backends/ai_requests.cpp:212`, `:443` (called per request).
- **What happens:**
  - The trust bar's `reasons` binding calls `projectTrustReasons`. That calls `hasFoundKeys`, which calls `foundKey` for every named provider. Each call reads and parses `credentials.toml`, and `aiKeyNames()` re-walks the TOML tables. The project-keys page does the same per row.
  - Every AI request in a Project window calls `projectAiKey` through `wireProvider` and the relay. That reads and parses the file again on the GUI thread (`AiRequests` is GUI-side: inferred from `QUrl`/`Json` use and the controller wiring).
  - There is no keychain call here: QtKeychain jobs in `ai_keychain.cpp` are asynchronous (`ReadPasswordJob` + `finished`). The blocking credential cost is this TOML file.
- **Evidence:**
  - **Proves:** per binding evaluation: `P` reads + `P` parses of `credentials.toml` (stops at the first found key). Per keys page open: `P` reads + `P` parses. Per Project AI request: 1–2 reads + parses.
  - **Infers:** the file is small (`B_t` under 1 KB), so each read is cheap on a local disk and a real cost on a network share or a synced folder.
- **Impact:** low to medium. It is cheap per call, but it sits on the AI request path and a binding.
- **Measure:** a Project on a network share with 5 providers. Count `openat` on `credentials.toml` during 10 inline-AI requests (`strace -e trace=openat -f`).
- **Fix sketch:** local. Cache `Keys` in the Project context (FILES-3), keyed by the file's `(mtime, size)`, and drop it on `put`/`create`. Compute `aiKeyNames()` once per `ProjectFile` load.
- **Risk:** a key edited outside the app must still apply. The mtime check covers that. No API change.
- **Rust:** no.

### FILES-5: the Autosaves window reads every earlier save in full, waits for the write queue, and lists the legacy folder on each reload

- **Where:**
  - `src/ui/Autosaves.qml:55-73` (`reload`, run by `show`, `showDeleting`, after a delete and after a dismiss: `:76,82,99,102`).
  - `src/app/application.cpp:4625-4631` (`earlierSaves`: `m_recoveryWrites.finishWrites()` then `bundleRows(*m_earlierSaves, ...)`), `:4746-4775` (`legacyAutosaves`).
  - `src/application/legacy_autosaves.cpp:46-95`.
  - `src/application/legacy_dir.cpp:171-197`.
  - `src/app/settings_import_store.cpp:310-345` (`inspectRoot`, `discoverRoots`).
- **What happens:**
  - `reload` calls `app.recoveryBundles()` (APP-8: every generation read in full) and `app.earlierSaves()`. The latter blocks the GUI thread until the recovery queue drains (`finishWrites` waits on a condition variable), then `bundleRows` reads every generation of every earlier save in full to show its time. Earlier saves are backups kept on each save, so there can be many.
  - `legacyAutosaves` then runs `discoverRoots` over the default legacy folders (a stat per known file, plus two `entryList` scans per root). `listLegacyAutosaves` stats each file twice (`file_size`, `last_write_time`). It finds the name group with `std::ranges::find` (`O(groups)` per file) and inserts versions in sorted order (`O(v)` per insert).
  - All of it runs on the GUI thread before the window opens, and again after each delete.
- **Evidence:**
  - **Proves:** bytes read per reload ≈ `Σ_bundles Σ_generations B` (recovery, APP-8) + `Σ_earlier Σ_generations B`. Stats ≈ `2 · legacy files` + `known sources × roots`. Plus a wait on any pending autosave write.
  - **Infers:** the earlier-saves part outgrows APP-8 for heavy savers, because it grows with saves, not with crashes.
- **Impact:** medium. The window freezes on open, and again after each delete.
- **Measure:** seed 30 earlier-save bundles × 3 generations of a 5 MB `.ass`, plus a legacy `Subs` folder of 500 files. Time from the File › Autosaves click to the first paint. Count read bytes with `strace -c`. Not covered.
- **Fix sketch:** local. Use APP-8's `RecoveryStore::metaOf` for `bundleRows` here too. Drop the `finishWrites` wait, or have the store report in-flight generations from memory. Move `legacyAutosaves` to a worker and return the rows through a signal. Use a `std::unordered_map` for the name groups.
- **Risk:** the list must still show a generation that is being written. Collides with nothing open.
- **Rust:** later, with `recovery_store` (APP-8). `legacy_autosaves` is Qt-free and small.

### FILES-6: the font collector dialog rebuilds and resets its whole list once per checked face

- **Where:** `src/app/font_collector_controller.cpp:536-543` (`faceDone` appends one face, then `emit rowsChanged()`), `:250-271` (`rows()` builds a `QVariantMap` of 9 keys per face), `:48` of the header (`Q_PROPERTY(QVariantList rows ...)`); `src/ui/FontCollectorDialog.qml:341` (`model: dialog.collector.rows`) and the `// MUST KILL: ListView makes row 0 current on every model change` at `:345`.
- **What happens:**
  - While the collector runs, each face found posts `rowsChanged`. QML re-reads `rows`, which builds the full list of maps again, then replaces the ListView model and recreates every delegate.
  - How often: once per face, so a run with `F` used faces builds `F(F+1)/2` maps and resets the view `F` times.
- **Evidence:**
  - **Proves:** `O(F²)` `QVariantMap` work and `F` model resets per run, on the GUI thread.
  - **Infers:** `F` is tens to a few hundred for typesetting scripts, which makes the dialog stutter while it fills.
- **Impact:** low to medium.
- **Measure:** a script with 150 font faces. Count `Component.onCompleted` of the row delegate during one Check run, and the total GUI time in `FontCollectorController::rows`. Not covered.
- **Fix sketch:** local. Turn `rows` into a `QAbstractListModel` with `beginInsertRows` per face, or coalesce `faceDone` on a 50 ms timer. The `MUST KILL` comment at `:345` goes away with a real model.
- **Risk:** QML reads `rows[i]` in places; check `FontCollectorDialog.qml` before switching. Collides with #1572 (the MKV wizard reuses the collector rows).
- **Rust:** no.

### FILES-7: recent lists stat every entry on the GUI thread at each menu open and each Home refresh

- **Where:**
  - `src/app/application.cpp:3786-3834` (`recentMissing`, `recentSubtitles`, `homeRecent`), `:2072-2085` (`recentAudio`).
  - `src/app/application_video.cpp:22-35,126-148` (`recentRows`: `prune`, then a settings write when anything was dropped).
  - `src/app/project_windows.cpp:23-35,110-123`.
  - `src/application/recent_files.cpp:186-194` (`isMissingLocalFile`).
  - `src/ui/HomePage.qml:58,108` (`onRecentChanged` calls `homeRecent()`), `src/ui/QuickOpen.qml:118`, `src/ui/RecentFilesMenu.qml:12`, `src/ui/Main.qml:3405`.
- **What happens:**
  - Each recent menu open runs `QFileInfo::isFile()` per entry (up to `kCapacity` = 20). That covers subtitles, video, audio, keyframes and timecodes.
  - `homeRecent` stats each entry once for `QFileInfo` and once more in `recentMissing`. It runs on every `recentChanged`, which fires on every file open (`storeRecent`). Quick Open calls it on open.
  - Only UNC paths and Windows mapped network drives skip the check. A sleeping USB disk, an `sshfs` or NFS mount, or a `subst` drive on Windows is stat-ed on the GUI thread, and that can block for the mount's timeout.
  - `recentRows` writes the setting when it drops a missing entry, which rewrites the State file. That is the settings audit's cost to count, not mine.
- **Evidence:**
  - **Proves:** about 20 stats per menu open, and 40 stats + 20 maps per Home refresh, on the GUI thread.
  - **Infers:** on local disks this is negligible. The risk is a hang on an unreachable mount.
- **Impact:** low to medium. Normally invisible; a multi-second freeze when a recent file sits on a sleeping or gone mount.
- **Measure:** add a recent file on an `sshfs` mount, kill the network, and open File › Recent. Measure the GUI stall with the hang watchdog. Not covered.
- **Fix sketch:** local. Compute `missing` on a worker after the menu shows, and update the rows when it returns. Stat once per entry in `homeRecent`. Treat any path outside the local fixed drives as present, as the remote-drive branch already does.
- **Risk:** the "missing" marker shows a moment late. No API change.
- **Rust:** no.

### FILES-8: opening a file or a video lists and stats the whole folder to find a same-named partner

- **Where:**
  - `src/application/associated_files.cpp:236-248` (`findSameNamedFile` with spec `"<stem>.*"`).
  - `src/application/legacy_dir.cpp:171-197` (POSIX `entries`: `readdir`, then `::stat` for every entry through `isFolder`, then `decodeName` to UTF-32 and `matchWild`).
  - Callers: `src/app/application_tab_menu.cpp:209-211` (`offerAssociations`, per opened subtitle file) and `:397` (`openVideoFile`, from `TabCommands.qml:28`).
- **What happens:**
  - On Linux and macOS, `entries` stats every entry in the folder before it applies the pattern, and decodes every name to UTF-32. Opening a subtitle in a folder of `n` files costs `n` stats.
  - On Windows, `FindFirstFileW` filters by the spec first, so only matches cost anything.
  - How often: per subtitle open (including each tab of a restored session) and per video open.
- **Evidence:**
  - **Proves:** `n` `stat` calls plus `n` UTF-32 decodes per call on POSIX.
  - **Infers:** release folders with frame dumps or episode batches hold thousands of files, which makes this visible on slow disks and network shares.
- **Impact:** low to medium. It sits on the open path that #1664 is making faster.
- **Measure:** a folder with 5,000 files on an NFS mount; open one `.ass` from it. `strace -c -e trace=newfstatat,statx` from the open to idle. Not covered.
- **Fix sketch:** local. In `entries`, match the name first and stat only the matches. Use `dirent::d_type` when it isn't `DT_UNKNOWN`. Compare ASCII names directly and decode only non-ASCII names.
- **Risk:** the legacy match semantics (`matchWild`, the dot rule) are pinned by tests; keep the matcher and only reorder the checks. Collides with #1664 (move it to the background stage there).
- **Rust:** later. `legacy_dir` is Qt-free and platform-thin. `std::fs::read_dir` with a ported `matchWild` and a byte oracle on listings would be small, but there is no speed case beyond the reorder.

### FILES-9: the DirectShow path converts on the CPU every frame it receives, including frames that the newest-only hand-off then drops

- **Where:**
  - `src/backends/directshow/directshow_renderer.cpp:104-129` (`deliver`: `pool->acquire()`, `toYcbcr` or `toBgra`, then `m_bridge->deliver`).
  - `src/backends/directshow/directshow_frames.cpp:75-153` (`toBgra`), `:155-198` (`toYcbcr`).
  - `src/backends/directshow/directshow_player.cpp:402-420` (the deliver lambda keeps only the newest delivery: `waiting->delivery = std::move(delivery); if (std::exchange(waiting->queued, true)) return;`).
  - `src/app/application_directshow.cpp:99-105` (`setYcbcrFrames(session.presenterConvertsYcbcr())` on every frame).
- **What happens:**
  - On DirectShow's streaming thread, each sample is converted into a pooled `IndexedFrame` before the hand-off:
    - YV12 and NV12 with a YCbCr-capable presenter: one full plane copy, `1.5·w·h` bytes. That is the floor, because the sample buffer goes back to DirectShow after `Render`.
    - YV12 and NV12 without one: a CPU Y'CbCr→BGRA conversion, writing `4·w·h` bytes.
    - YUY2: always the CPU BGRA path, with three row splits and a conversion.
    - RGB32: a full `memcpy` plus a per-pixel loop that writes alpha 255.
  - When the GUI thread is slower than the video, the newest-only hand-off replaces the waiting delivery. The replaced frame was already converted and is wasted.
  - Good: the work is off the GUI thread, the pool reuses buffers, and `thread_local` row buffers avoid allocation.
- **Evidence:**
  - **Proves:** per received sample: one conversion of `1.5·w·h` (copy) to `4·w·h` (BGRA) output bytes, whether or not the frame is shown. `setYcbcrFrames` stores an atomic per shown frame (cheap).
  - **Infers:** at 4K60, the BGRA path is about 2 GB/s of writes on one streaming thread. YUY2 and RGB32 sources never reach the GPU conversion path.
- **Impact:** medium for Windows users who pick the DirectShow player (`video.playbackPlayer` = 1) with 4K or high-frame-rate files. Zero for others.
- **Measure:** Windows, DirectShow player, a 4K60 H.264 file through LAV (NV12) and one through a YUY2 decoder. Metrics: dropped-frame count from the delivery serials, CPU time of the streaming thread (ETW), with and without the GPU presenter. Not covered; `tests/perf` has no Windows playback case.
- **Fix sketch:** local.
  - Count frames dropped by the hand-off.
  - When `waiting->queued` is already true and the frame is not the one a seek asked for, skip the conversion for the waiting delivery's predecessor by converting into the pending frame in place (reuse `waiting->delivery->frame`).
  - Add a packed 4:2:2 layout to `ycbcrLayout` so YUY2 goes to the GPU path.
  - For RGB32, let the presenter ignore alpha and drop the alpha loop.
- **Risk:** `toYcbcr` must still match `ycbcrToBgra` byte for byte (the header comment says tests pin this). Seek serials must stay correct. Collides with nothing open.
- **Rust:** no. DirectShow is COM and stays C++ until Track B step 4. The per-row conversion already lives in `application::yuv`, which is a separate Qt-free module.

### FILES-10: Report issue zips the subtitle file (up to 64 MB) on the GUI thread

- **Where:** `src/app/crash_reports.cpp:551-582` (`zipSubtitleFile`: `in.readAll()` then `QZipWriter::addFile` with `AutoCompress`); `src/ui/ReportIssueWindow.qml:59-60`.
- **What happens:** ticking "include the subtitle file" on a bug report reads the whole file and deflates it on the GUI thread. The cap is `kMaxZip = 64 * 1024 * 1024`.
- **Evidence:** **proves** one read of `B` plus one deflate of `B` on the GUI thread, with `B ≤ 64 MiB`. **Infers:** a stall of noticeable length for large karaoke files.
- **Impact:** low. It is a one-off user action.
- **Measure:** a 50 MB `.ass`; tick the box. Use the hang watchdog. Not covered.
- **Fix sketch:** local. Run the zip on a worker and set `subtitleZip` when it returns.
- **Risk:** the file-identity check (`st_dev`/`st_ino`) must run on the same handle; keep the open on the caller and pass the `QFile` over.
- **Rust:** no.

### FILES-11: the Attachments dialog rebuilds every attachment's encoded text to list sizes, and reads dropped files twice

- **Where:**
  - `src/app/application_attachments.cpp:88-100` (`attachmentRows`), `:102-112` (`attachmentWarnings`: `attachmentRows()` again, then `readFile` for every chosen file), `:114-129` (`attachFiles` reads them again), `:23-34` (`readFile`: `QByteArray` then a copy into `std::vector<std::byte>`).
  - `src/core/ass_attachments.cpp:124-150` (`eachAttachment` concatenates every line: `data += line`), `:219-226`.
  - `src/ui/Attachments.qml:20,47`.
- **What happens:**
  - Listing attachments walks the `[Fonts]`/`[Graphics]` sections and builds each attachment's full encoded `std::string` just to compute `decodedSize(data.size())`.
  - Choosing files runs `attachmentWarnings`, which lists the attachments again and reads every chosen file into memory twice (the `QByteArray` and the vector). Then `attachFiles` reads them all again to attach.
  - Everything runs on the GUI thread.
- **Evidence:** **proves** per list: `Σ encoded attachment bytes` copied. Per attach: `3 × Σ chosen file bytes` read or copied before the edit, plus the encode inside `addAttachment`.
- **Impact:** low. It is a dialog action, but attached font sets of 50–100 MB are common in typesetting.
- **Measure:** a script with 60 MB of attached fonts; open Attachments, then attach 20 MB of fonts. Time both, and record the heaptrack peak.
- **Fix sketch:** local. Add a `core::attachmentSizes` that sums line lengths without building the string. Keep the bytes read for the warnings and pass them to `attach`. Read with `QFile::map` or straight into the vector.
- **Risk:** sizes must match today's `decodedSize` rule (`% 4 == 1 → 0`). No API change.
- **Rust:** no.

### FILES-12: small file-store costs that are cheap today

- **Where and what:**
  - `src/application/owned_file.cpp:374-387`: the POSIX `readBytes` goes through `std::istreambuf_iterator<char>` with no size hint (the XCUT-8 pattern). `writeFileAtomically` (`:447-476`) has no `fsync` before `rename`. That is a durability gap, not a speed cost, but #1311 step 4's one-writer design should settle it. It also always writes to `<path>.writing`, so two writers of one path on two threads share a temporary name. That is not reachable today: `ListFile` serialises through `m_inFlight`.
  - `src/ui/file_write_queue.cpp:75-88`: `put` finds an existing key with a linear `std::ranges::find` over the queue. That is fine at queue sizes seen today. One worker per queue, made lazily, is good.
  - `src/application/compile_cache.cpp:102-124`: `find` reads the whole entry through a stream iterator and compares the full stored source with the current source. Each entry stores the source as well as the code, so the cache holds about twice the scripts' size. It runs in the Lua helper process, not the GUI.
  - `src/application/include/hikari/application/tiers.h:84-92`: `markHidden` is `O(n²)` with a case-insensitive compare per pair. `src/ui/tiered_presets.cpp:109-115,175-180`: `find` and `rows` convert every name to UTF-8 on each call. Lists hold tens of items.
  - `src/application/session_file.cpp:128-159,214-228`: decoding holds up to three copies of the session text (`raw`, `folded`, and `normalized` in `sessionClosed`). Session files are small.
  - `src/application/project_automation.cpp:155-159`: `addToLoad` is `O(s²)` over scripts. Script counts are small.
  - `src/backends/external_aligner.cpp:142-162`: per run on the GUI thread, `QStandardPaths::findExecutable` walks `PATH`, the line's audio is read and a WAV is written. The clip is one line long. The destructor waits up to 2 s per running job at quit (`:129`).
- **Impact:** low each.
- **Fix sketch:** read `owned_file` into a sized buffer. Store a source hash in compile-cache entries instead of the full source (the file format changes from `hikari compile cache 1` to `2`, and old entries just miss). Leave the rest.
- **Risk:** the compile cache format change is harmless (a miss recompiles). Adding `fsync` costs write latency; put it inside the step-4 writer, off the GUI thread.
- **Rust:** see the verdicts below.

## Checked and found fine

- **`update_signature`** (`src/application/update_signature.cpp`): a thin wrapper over minisign, called from `update_checker.cpp:559` and `ai_sidecar_updater.cpp:391` on small manifests. `releaseKeys()` parses 1–2 key lines per check. Running it on the GUI thread is fine at manifest sizes. Package verification belongs to the installer and plugins areas.
- **Update QML** (`UpdateAvailable.qml`, `UpdateReadyBar.qml`, `UpdateInstallingWindow.qml`): no polling. A 2 s one-shot `Timer` for the "copied" label, and a `BusyIndicator` only while the install window shows.
- **Settings import** (`settings_import_aegisub.cpp`, `settings_import_tables.cpp`, `SettingsImportDialog.qml`, `SettingsImportReview.qml`): static tables, a linear `keyOfAegisubName` over 27 names, and a small `hotkey.json` parse. Runs only on demand. The QML filters a few hundred rows in JS bindings, which is fine.
- **Getting started and guide links** (`getting_started.cpp`, `guide_links.cpp`): constant tables. `gettingStartedState` copies 22 settings into a memory store once per open.
- **`options_dialog`**: about 200 bindings, linear loops, one `settings.set` per changed key. The user-tier write cost is the settings audit's. The Project tier is FILES-2. `findOptionsBinding` is a linear search used at autosave scheduling, which is fine.
- **`setting_link`, `hotkey_order`, `side_bars`**: pure functions. `hotkeyOrder` builds its lists once (`static`). The 35 `SideBarModel.*` calls in `Main.qml` each parse a small JSON string. During a drag, the width lives in `liveWidth` and is saved only on release (`Main.qml:963-968`).
- **`HotkeyCapture.qml`**: `keyParts` runs when the keys change. No timers.
- **`legacy_timebase`**: `frameAt` uses `lower_bound` with timecodes and corrects an estimate by single steps without. That is `O(1)` amortised.
- **`media_association`, `associated_files` (except FILES-8), `document_scripts`, `recent_files`, `legacy_dir::matchWild`**: linear over small inputs.
- **Tabs and windows:**
  - `application_tab_moves.cpp`: each move runs `refreshViews()` (APP-3) and `saveLastSession()`. The session write is a small JSON on the GUI thread with `QSaveFile` (fsync on commit). That happens once per user action, so it is fine.
  - `application_window_media.cpp`: pause loops over windows.
  - `application_presence.cpp`: `refreshPresence` runs on each `tabsChanged`, so once per commit through APP-3. It only does string work (`QFileInfo::fileName` does not stat), and `DiscordPresence::update` is rate-limited and off unless presence is on.
- **Tab QML** (`DocumentTabMenu.qml`, `MoveTabMenu.qml`, `TabCommands.qml`, `TierChip.qml`, `TierSaveButton.qml`, `TierSaveMenu.qml`): menus build their rows on open. `TabCommands` reaches FILES-8 through `openVideoFile`.
- **`UnsavedChanges.qml`**: `saveDialogValuesFor` runs per pick, and `closeKind` once per close.
- **`user_alone_posix.cpp`, `user_alone_windows.cpp`, `integrity_label_windows.cpp`**: one stat or one ACL read per call, on demand (AI sign-in folders, sandbox setup). `setIntegrityLabel` with `OICI` inherits down a folder tree. XCUT-14 already covers that cost for the sandbox grants.
- **`font_collector_output`**: the folder output writes each font once. The zip output deflates each font with `qCompress(data, 9)` and runs `crc32` byte by byte. It runs on the collector worker (`font_collector_controller.cpp:941,1139`). `put` copies the bytes once into a `QByteArray`. That is acceptable for an export.
- **QtKeychain** (`ai_keychain.cpp`): jobs are asynchronous (`ReadPasswordJob` + `finished`). No blocking keychain call was found in this area.
- **Watchers:** none of the files in this area own a `QFileSystemWatcher`. The settings watcher is APP-10's. The project-folder watchers are in the explorer (APP-14).

## Design: shallow modules that spread cost

- **The TOML file writers** (`ProjectFile::store`/`storeNode`/`setPluginSetting`, `ProjectCredentials::put`, `PresetsFile::set`, `ListFile::attempt`, and `settings_files` for the user tier) each repeat "read, parse, patch, check, write" with small variations. A **TOML store** per file (FILES-2) is the deeper module:
  - Interface: `table()`, `set(path, node|null)`, `flush()`, plus "changed on disk" from `(mtime, size)`.
  - Seam: between the readers (`ProjectFile`, `PresetsFile`, `ListFile`, `ProjectCredentials`) and `owned_file`.
  - What moves behind it: the bytes, the parsed table, the comment-preserving patch, the lock, the merge from disk, the skip when unchanged, and the hand-off to `FileWriteQueue`.
  - Leverage: every writer gets the queue and the skip. Locality: one place owns the merge rule that two processes depend on.
- **The Project readers** are rebuilt independently per window action (FILES-3, FILES-4). A **Project context** per root would be deeper:
  - It holds the `ProjectFile`, one shared `presets.toml` store, the `ListFile`s and the credentials, built once and invalidated by its own writes or a watcher on `.hikari/`.
  - `applyWindowProject` shrinks to attaching a window to a context, and FILES-4's per-call reads disappear.
- **`FontService::collect`** takes only `(script, env, cancel)`, so each call has to rebuild everything (FILES-1). A **collect session** (the font bytes index plus one `ASS_Library`) passed through that seam concentrates the fix in the two adapters.
- **`FontCollectorController::rows`** is a `QVariantList` property, which forces a full rebuild and reset per change (FILES-6). A list model is the deeper interface.

## Area map

| Module | Files | Depth |
|---|---|---|
| Sessions and projects: `session_file` (2), `project_file` (2), `project_credentials` (2), `application_project_keys.cpp`, `associated_files` (2), `media_association` (2), `document_scripts` (2), `project_automation` (2), `owned_file` (2), `compile_cache` (2), `tiers` (2), `tiered_presets` (2) | 23 | read in full |
| File stores: `legacy_autosaves` (2), `legacy_dir` (2), `legacy_timebase` (2), `recent_files` (2), `file_write_queue` (2), `presets_file` (2), `toml_file` (2), `list_files` (2), `Autosaves.qml`, `UnsavedChanges.qml`, `RecentFilesMenu.qml`, `RecentList.qml` | 20 | C++ read in full; QML read for data calls and models |
| Update and import: `update_signature` (2), `settings_import_aegisub.cpp`, `settings_import_tables.cpp`, `getting_started` (2), `guide_links` (2), `UpdateAvailable.qml`, `UpdateInstallingWindow.qml`, `UpdateReadyBar.qml`, `SettingsImportDialog.qml`, `SettingsImportReview.qml` | 13 | read; tables skimmed |
| Settings plumbing: `setting_link` (2), `options_dialog` (2), `hotkey_order` (2), `side_bars` (2), `HotkeyCapture.qml` | 9 | read; the `kBindings` table skimmed |
| Tabs and windows: `application_tab_moves.cpp`, `application_attachments.cpp`, `application_window_media.cpp`, `application_presence.cpp`, `DocumentTabMenu.qml`, `MoveTabMenu.qml`, `TabCommands.qml`, `TierChip.qml`, `TierSaveButton.qml`, `TierSaveMenu.qml` | 10 | read |
| Platform: `directshow_frames` (2), `directshow_renderer` (2), `directshow_probe.cpp`, `external_aligner` (2), `font_collector_output` (2), `integrity_label_windows` (2), `user_alone_posix.cpp`, `user_alone_windows.cpp`, `FontCollectorDialog.qml`, `ReportIssueWindow.qml` | 15 | read; probe skimmed |
| **Total** | **90** | every file in `gaps/FILES.txt` |

Out-of-list code read to follow the paths: `src/backends/libass_font_service.cpp` (`resolve`, `collect`, `onSelected`, `collectFace`, `renderDocument`), `src/application/font_collector.cpp` (`scan`, `prepare`), `src/app/font_collector_controller.cpp`, `src/backends/directshow/directshow_player.cpp` (deliver), `src/app/application_directshow.cpp`, `src/app/application_projects.cpp`, `src/app/window_settings.cpp`, `src/app/automation_shell.cpp` (`autoloadPlan`), `src/ui/visual_tools_controller.cpp` (tier saves), `src/app/crash_reports.cpp` (`zipSubtitleFile`), `src/app/settings_import_store.cpp` (`inspectRoot`), `src/core/ass_attachments.cpp`, `src/app/application_tabs.cpp` (`saveLastSession`), `src/backends/ai_requests.cpp` (project keys), `src/backends/ai_keychain.cpp`.

## Skimmed only

- `src/backends/directshow/directshow_probe.cpp`: a developer executable (`add_executable(hikari_directshow_probe ...)`), not shipped on the user path. Its `Sleep(2)` message loop is tool-only.
- `src/application/settings_import_tables.cpp`: alias tables only (`configAliases`, `colourAliases`, `hotkeyAliases`, key lists).
- `src/application/options_dialog.cpp:16-300`: the binding table. I read `openOptionsDialog`, `commitOptionsDialog` and the lookups.
- `src/application/side_bars.cpp` and `guide_links.cpp`: pure functions over small inputs; I read the signatures and loops.
- `src/ui/SettingsImportDialog.qml`, `SettingsImportReview.qml`, `HotkeyCapture.qml`, `ReportIssueWindow.qml`: read for timers, data calls, models and effects, not line by line.

## Top 5

1. **FILES-1:** each font collector probe (`Fam + Var + D` per run) copies and SHA-256-hashes every folder font into a new libass library, and re-reads and re-hashes every system font it selects.
2. **FILES-2:** each Project-tier and list-file write re-reads the file, parses the TOML 2–3 times and replaces it on the GUI thread, once per changed key, with up to 2 s of lock wait.
3. **FILES-3:** Project open and every Project key or dictionary edit rebuild all Project readers from disk, re-list the autoload folders, re-read `presets.toml` three times and re-log the same problems.
4. **FILES-5:** the Autosaves window waits for the recovery write queue, reads every earlier save in full and lists the legacy folder on every reload.
5. **FILES-9:** the DirectShow path converts every received frame on the CPU, including frames that the newest-only hand-off then drops, and YUY2 and RGB32 never reach the GPU path.

Close behind: FILES-4 (credentials read per provider and per AI request), FILES-6 (collector list reset per face) and FILES-8 (a folder-wide stat per subtitle open).

## Rust verdict for the area

#1311 is a future card with no milestone since 2026-12-01, but its Q775–Q797 decisions stand. Today's code still matches the earlier audit (`rust-migration-audit.md:88,240`): the file stores are Track A step 4 ("one file writer for the 56 save sites").

**Not now for the area.** Every finding above is repeated work or I/O on the GUI thread, and C++ fixes remove it. Fix them first; that shrinks what step 4 must carry.

Per module:

- **Yes, when step 4 is scheduled:**
  - `owned_file`, `session_file`, `legacy_autosaves` and `recent_files`: Qt-free, bytes in and out, existing tests (`session_file` 9, `legacy_autosaves` 4). cxx seam: `read_owned(path) -> Option<Vec<u8>>`, `write_atomically(path, &[u8], perms_of) -> bool`, `decode_session(&[u8]) -> Option<String>`, `parse_session(&str) -> Option<Session>` with plain structs. Byte oracle on decoded text and written files.
  - The **TOML stack** (`toml_file`, `presets_file`, `project_file`, `list_files`, `project_credentials`): it lives in `src/ui` but uses Qt only for `QString` paths and `QLockFile`. `toml_edit` would replace the hand-written comment-preserving patcher, which is the best payoff in the area. Seam: the TOML store interface from FILES-2 (`table()`, `set`, `flush`) over cxx, with paths as UTF-8 and the lock in the bridge crate. Byte oracle on `patchTomlSetting` outputs over the existing test inputs.
  - `update_signature`: moves with minisign (Track A step 1). It is a 70-line wrapper.
- **Later, low value:** `compile_cache` (Qt-free binary format; fix the stored source first), `legacy_dir` (platform listing plus `matchWild`, with a byte oracle on listings), `tiers`, `media_association`, `associated_files`, `document_scripts`, `project_automation`, `setting_link`, `hotkey_order`, `side_bars`, `getting_started`, `guide_links`, `legacy_timebase` and `options_dialog`. All are Qt-free and small. They move with the application layer (step 6), not alone.
- **Later:** `settings_import_aegisub` parses an untrusted JSON file, so it moves with the JSON port and gets a fuzz target (Q782). `font_collector_output`'s zip writer could use the `zip` crate with a byte oracle, but there is no speed case.
- **No:** `file_write_queue` (a QObject; the step-4 writer replaces it), the DirectShow backend (COM; Track B step 4), `external_aligner` (`QProcess`), `user_alone_*` and `integrity_label_windows` (OS ACL calls), the `src/app` files (Track B), and the QML, which stays QML (Q788).
